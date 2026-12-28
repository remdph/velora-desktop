//! What the list of applications of Windows does not know yet.
//!
//! Windows only brings that list up to date while Explorer runs, and here it does not: a program that has just been
//! installed would be missing for days, and one that is gone would still be there. So what the list is made from is
//! read too: the shortcuts of the Start menu and the packages of the Store. Windows itself tells when any of them
//! changes, and nothing runs meanwhile.

use crate::apps::App;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use velora_core::win::take_pwstr;
use velora_core::{log, resolver};
use windows::ApplicationModel::Package;
use windows::Management::Deployment::PackageManager;
use windows::Win32::Foundation::{HANDLE, WAIT_FAILED, WAIT_TIMEOUT};
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_NAME, RegNotifyChangeKeyValue, RegOpenKeyExW};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForMultipleObjects};
use windows::Win32::UI::Shell::{FOLDERID_CommonStartMenu, FOLDERID_StartMenu, IShellItem2, KF_FLAG_DEFAULT, PathCreateFromUrlW, SHCreateItemFromParsingName, SHGetKnownFolderPath, SIGDN_NORMALDISPLAY};
use windows::core::{GUID, HSTRING, PWSTR, Result, w};

/// The two Start menus: the one of the user and that of everyone. Most programs go in a folder inside, but not all.
fn menus() -> Vec<PathBuf> {
    let known = |id: &GUID| unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok().map(take_pwstr).map(PathBuf::from);
    [&FOLDERID_StartMenu, &FOLDERID_CommonStartMenu].into_iter().filter_map(known).collect()
}

fn links(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if depth < 6 {
                links(&path, depth + 1, out);
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            out.push(path);
        }
    }
}

/// Whether a program was there and is not any more. One on a drive that is not connected may come back.
fn is_gone(target: &str) -> bool {
    let path = Path::new(target);
    let local = matches!(target.as_bytes(), [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic());
    local && !path.exists() && Path::new(&target[..3]).exists()
}

/// The family of the package an identity belongs to, as in `Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`.
fn family(id: &str) -> Option<String> {
    let (family, _) = id.split_once('!')?;
    let (_, publisher) = family.rsplit_once('_')?;
    (publisher.len() == 13 && publisher.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| family.to_lowercase())
}

/// The shortcuts whose program is not in the list.
fn new_links(known: &mut HashSet<String>) -> Vec<App> {
    let mut paths = Vec::new();
    menus().iter().for_each(|menu| links(menu, 0, &mut paths));
    let mut out = Vec::new();
    for path in paths {
        let file = path.to_string_lossy().into_owned();
        // The one Windows gives it, which is the one it will have in the list.
        let id = resolver::of_shortcut(&file).filter(|id| !id.is_empty()).unwrap_or_else(|| file.clone());
        if !known.insert(id.to_lowercase()) {
            continue;
        }
        let read = || -> Result<(String, String)> {
            unsafe {
                let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None)?;
                let target = item.GetString(&PKEY_Link_TargetParsingPath).map(take_pwstr).unwrap_or_default();
                Ok((take_pwstr(item.GetDisplayName(SIGDN_NORMALDISPLAY)?), target))
            }
        };
        if let Ok((name, target)) = read()
            && !is_gone(&target)
            && let Some(app) = App::of_link(name, id, target, file)
        {
            out.push(app);
        }
    }
    out
}

/// Packages that are only there for others, or for Windows, do not count.
fn is_for_the_user(package: &Package) -> bool {
    !package.IsFramework().unwrap_or(true) && !package.IsResourcePackage().unwrap_or(true)
}

fn text(value: Result<HSTRING>) -> String {
    value.map(|v| String::from_utf16_lossy(&v)).unwrap_or_default()
}

/// The file of the picture of a package, which comes as an address.
fn picture(package: &Package) -> String {
    let address = HSTRING::from(text(package.Logo().and_then(|l| l.AbsoluteUri())));
    let mut path = [0u16; 1024];
    let mut size = path.len() as u32;
    let known = unsafe { PathCreateFromUrlW(&address, PWSTR(path.as_mut_ptr()), &mut size, 0) }.is_ok();
    if known { velora_core::win::from_wide(&path) } else { String::new() }
}

/// Whether an application of a package only runs under Explorer: those that are not a normal program inside.
fn needs_explorer(package: &Package) -> bool {
    let manifest = Path::new(&text(package.InstalledPath())).join("AppxManifest.xml");
    std::fs::read_to_string(manifest).is_ok_and(|m| !m.contains("Windows.FullTrustApplication") && !m.contains("mediumIL"))
}

/// Brings the list up to date: adds what is missing and takes out what is not there any more.
pub fn complete(apps: &mut Vec<App>) {
    let mut known: HashSet<String> = apps.iter().map(|a| a.id.to_lowercase()).collect();
    let packages = || -> Result<Vec<Package>> { Ok(PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())?.into_iter().collect()) };
    let packages = packages().inspect_err(|e| log!("packages: {e}")).unwrap_or_default();
    let families: HashSet<String> = packages.iter().filter_map(|p| Some(text(p.Id().ok()?.FamilyName()).to_lowercase())).collect();
    let before = apps.len();
    apps.retain(|a| !is_gone(&a.target) && (families.is_empty() || family(&a.id).is_none_or(|f| families.contains(&f))));
    let gone = before - apps.len();

    let listed: HashSet<String> = apps.iter().filter_map(|a| family(&a.id)).collect();
    let mut new = new_links(&mut known);
    for package in packages.iter().filter(|p| is_for_the_user(p)) {
        let family = package.Id().map(|i| text(i.FamilyName()).to_lowercase()).unwrap_or_default();
        if listed.contains(&family) {
            continue;
        }
        for entry in package.GetAppListEntries().into_iter().flatten() {
            let (name, id) = (text(entry.DisplayInfo().and_then(|d| d.DisplayName())), text(entry.AppUserModelId()));
            if known.insert(id.to_lowercase()) {
                new.extend(App::of_package(name, id, &picture(package), needs_explorer(package)));
            }
        }
    }
    if gone + new.len() > 0 {
        log!("applications: {} that Windows does not list, {gone} that are gone", new.len());
    }
    apps.extend(new);
}

/// How long everything has to be quiet, because an installer writes many times.
const QUIET: Duration = Duration::from_millis(1500);
/// For those that never stop.
const LONGEST: Duration = Duration::from_secs(20);

/// Calls `changed` when something may have been installed or removed. `false` if Windows will not tell.
pub fn watch(changed: impl Fn() + Send + 'static) -> bool {
    let folders = menus();
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let watched: Vec<isize> = folders.iter().filter_map(|f| unsafe { FindFirstChangeNotificationW(&HSTRING::from(f.as_path()), true, filter) }.ok()).map(|h| h.0 as isize).collect();
    if watched.is_empty() {
        return false;
    }
    std::thread::spawn(move || unsafe {
        // Each package has a key here.
        const PACKAGES: windows::core::PCWSTR =
            w!(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages");
        let mut key = HKEY::default();
        let event = CreateEventW(None, false, false, None).ok();
        let event = event.filter(|_| RegOpenKeyExW(HKEY_CURRENT_USER, PACKAGES, None, KEY_NOTIFY, &mut key).is_ok());
        let folders: Vec<HANDLE> = watched.iter().map(|h| HANDLE(*h as *mut _)).collect();
        let arm_packages = || event.is_some_and(|e| RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_NAME, Some(e), true).is_ok());
        let mut all = folders.clone();
        if arm_packages() {
            all.extend(event);
        }
        loop {
            let mut wait = INFINITE;
            let mut since: Option<Instant> = None;
            loop {
                let which = WaitForMultipleObjects(&all, false, wait);
                if which == WAIT_FAILED {
                    return log!("applications: nobody will tell about new ones");
                }
                if which == WAIT_TIMEOUT {
                    break;
                }
                match folders.get(which.0 as usize) {
                    Some(folder) => drop(FindNextChangeNotification(*folder)),
                    None => drop(arm_packages()),
                }
                if since.get_or_insert_with(Instant::now).elapsed() > LONGEST {
                    break;
                }
                wait = QUIET.as_millis() as u32;
            }
            changed();
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_are_told_from_other_identities() {
        assert_eq!(family("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").as_deref(), Some("microsoft.windowscalculator_8wekyb3d8bbwe"));
        for id in ["Chrome", r"{6D809377-6AF0-444B-8957-A3773F02200E}\7-Zip\7zFM.exe", "Some_Thing!x", "a!b"] {
            assert_eq!(family(id), None, "{id}");
        }
    }

    #[test]
    fn only_what_was_on_a_drive_that_is_here_is_gone() {
        assert!(is_gone(r"C:\Program Files\No such thing\x.exe"));
        assert!(!is_gone(r"C:\Windows\explorer.exe") && !is_gone("") && !is_gone(r"\\server\x.exe") && !is_gone("https://example.com"));
        // Nobody has it.
        assert!(Path::new(r"B:\").exists() || !is_gone(r"B:\x.exe"));
    }
}
