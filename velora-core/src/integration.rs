//! The few places where Velora registers itself with Windows, all under the current user and reversible.

use crate::config::Config;
use crate::reg::{self, HKCU};
use crate::{log, preview, process, theme};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
use windows::core::HSTRING;

/// What Windows opens as the desktop when this user signs in. Without it, Explorer.
const WINLOGON: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const SHELL: &str = "Shell";
/// What Explorer opens once it is the desktop. Velora takes its place then, and both are seen.
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "Velora";

/// Opening a folder, from any program that asks Windows to do it.
const FOLDER_OPEN: &str = r"Software\Classes\Folder\shell\open\command";
const FOLDER_EXPLORE: &str = r"Software\Classes\Folder\shell\explore\command";
/// What Win+E runs while Windows' own shell is active.
const WIN_E: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command";

/// Tells Velora Files that Windows, and not the user, chose it for a folder.
pub const BY_DEFAULT: &str = "--default";

/// Preview, for the "Open with" of every program.
const CLASSES: &str = r"Software\Classes";
const PREVIEW: &str = "Velora.Preview";

fn command() -> Option<(String, String)> {
    let files = process::component("velora-files.exe")?;
    Some((format!("\"{}\" {BY_DEFAULT} \"%1\"", files.display()), format!("\"{}\"", files.display())))
}

/// Whether another program's choice, not Velora's, is in one of these keys.
fn foreign(key: &str) -> bool {
    reg::string(HKCU, key, "").is_some_and(|c| !c.is_empty() && !c.to_lowercase().contains("velora-files.exe"))
}

/// Makes Velora Files open folders for every program, or gives that back to Windows.
pub fn set_default_explorer(on: bool) -> Result<(), String> {
    if !on {
        // Only what Velora wrote; Windows' own values were never modified, just covered.
        for key in [FOLDER_OPEN, FOLDER_EXPLORE, WIN_E] {
            if !foreign(key) {
                reg::delete_key(HKCU, key)?;
            }
        }
        // Empty parents would still hide nothing, but there is no reason to leave them behind.
        for key in [
            r"Software\Classes\Folder\shell\open",
            r"Software\Classes\Folder\shell\explore",
            r"Software\Classes\Folder\shell",
            r"Software\Classes\Folder",
            r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow",
            r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell",
            r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}",
        ] {
            reg::delete_if_empty(HKCU, key);
        }
        return Ok(());
    }
    let (with_folder, alone) = command().ok_or("velora-files.exe is missing")?;
    for (key, command) in [(FOLDER_OPEN, &with_folder), (FOLDER_EXPLORE, &with_folder), (WIN_E, &alone)] {
        if foreign(key) {
            return Err(format!("another program already uses HKCU\\{key}"));
        }
        reg::set_string(HKCU, key, "", command)?;
        // Covers the value that would send Windows to its own explorer.
        reg::set_string(HKCU, key, "DelegateExecute", "")?;
    }
    Ok(())
}

pub fn is_default_explorer() -> bool {
    command().is_some_and(|(with_folder, _)| reg::string(HKCU, FOLDER_OPEN, "") == Some(with_folder))
}

fn preview_open() -> String {
    format!(r"{CLASSES}\{PREVIEW}\shell\open\command")
}

/// Puts Preview among the programs Windows offers for pictures and PDFs, or takes it out. It never makes it the one
/// that opens them: that is for the user to choose.
fn offer_preview(program: Option<&Path>) -> Result<(), String> {
    let wanted = program.map(|p| format!("\"{}\" \"%1\"", p.display()));
    let offers = |ending: &str| (format!(r"{CLASSES}\.{ending}\OpenWithProgids"), PREVIEW);
    let is_offered = |ending: &str| reg::string(HKCU, &offers(ending).0, PREVIEW).is_some();
    if reg::string(HKCU, &preview_open(), "") == wanted && preview::endings().all(|e| is_offered(e) == wanted.is_some()) {
        return Ok(());
    }
    for ending in preview::endings() {
        let (key, name) = offers(ending);
        if wanted.is_some() {
            reg::set_string(HKCU, &key, name, "")?;
        } else if is_offered(ending) {
            reg::delete_value(HKCU, &key, name)?;
            // Others may have something there.
            reg::delete_if_empty(HKCU, &key);
            reg::delete_if_empty(HKCU, &format!(r"{CLASSES}\.{ending}"));
        }
    }
    let root = format!(r"{CLASSES}\{PREVIEW}");
    match (program, wanted) {
        (Some(program), Some(command)) => {
            let icon = format!("\"{}\",0", program.display());
            reg::set_string(HKCU, &format!(r"{root}\Application"), "ApplicationName", "Preview")?;
            reg::set_string(HKCU, &format!(r"{root}\Application"), "ApplicationIcon", &icon)?;
            reg::set_string(HKCU, &format!(r"{root}\DefaultIcon"), "", &icon)?;
            reg::set_string(HKCU, &preview_open(), "", &command)?;
        }
        _ => {
            for part in [r"\Application", r"\DefaultIcon", r"\shell\open\command", r"\shell\open", r"\shell", ""] {
                let key = format!("{root}{part}");
                if reg::exists(HKCU, &key) {
                    reg::delete_key(HKCU, &key)?;
                }
            }
        }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    log!("integration: Preview is {}", if program.is_some() { "offered to open files" } else { "not offered any more" });
    Ok(())
}

/// How Velora starts when the user signs in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Start {
    No,
    /// As the desktop, and Explorer never shows.
    AsDesktop,
    /// After Explorer.
    Later,
}

/// `written` is what Velora put there last time, and `now` what there is.
fn how_to_start(on: bool, command: &str, written: Option<&str>, now: Option<&str>) -> Start {
    let is_velora = |c: &str| c.to_lowercase().contains("velora-desktop.exe");
    match now.filter(|c| !c.is_empty()) {
        _ if !on => Start::No,
        Some(now) if is_velora(now) => Start::AsDesktop,
        // Someone else took it out, such as an antivirus. It knows why, so this same program does not insist.
        _ if written == Some(command) => Start::Later,
        // The user has yet another desktop.
        Some(now) if !now.to_lowercase().trim_matches('"').ends_with("explorer.exe") => Start::Later,
        _ => Start::AsDesktop,
    }
}

/// Where Velora notes down that it registered itself as the desktop, and with which program.
fn note() -> PathBuf {
    log::data_dir().join("shell.txt")
}

/// A version of a program: the same file built again is another one.
fn version(program: &Path) -> String {
    let built = program.metadata().and_then(|m| m.modified()).ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok());
    format!("{} {}", program.display(), built.map_or(0, |d| d.as_secs()))
}

fn start_with_windows(on: bool) -> Result<(), String> {
    let program = process::component("velora-desktop.exe").ok_or("velora-desktop.exe is missing")?;
    let (command, version) = (format!("\"{}\"", program.display()), version(&program));
    let now = reg::string(HKCU, WINLOGON, SHELL);
    let written = std::fs::read_to_string(note()).ok();
    let start = how_to_start(on, &version, written.as_deref(), now.as_deref());
    if start == Start::AsDesktop && now.as_deref() != Some(&command) {
        reg::set_string(HKCU, WINLOGON, SHELL, &command)?;
        log!("integration: Velora is the desktop from the start");
    }
    if start == Start::AsDesktop && written.as_deref() != Some(&version) {
        std::fs::write(note(), &version).map_err(|e| e.to_string())?;
    }
    if start == Start::No {
        not_the_desktop()?;
        let _ = std::fs::remove_file(note());
    }
    match (start, reg::string(HKCU, RUN, RUN_NAME)) {
        (Start::Later, run) if run.as_deref() != Some(&command) => {
            log!("integration: Velora starts after Explorer, because something took it out as the desktop");
            reg::set_string(HKCU, RUN, RUN_NAME, &command)
        }
        (Start::AsDesktop | Start::No, Some(_)) => reg::delete_value(HKCU, RUN, RUN_NAME),
        _ => Ok(()),
    }
}

/// Leaves Explorer as the desktop Windows opens, if it is Velora now.
fn not_the_desktop() -> Result<(), String> {
    let is_ours = reg::string(HKCU, WINLOGON, SHELL).is_some_and(|c| c.to_lowercase().contains("velora-desktop.exe"));
    if is_ours { reg::delete_value(HKCU, WINLOGON, SHELL) } else { Ok(()) }
}

/// For when Velora does not manage to start, or Explorer does not want to take its place: the next time Windows opens
/// Explorer, and Velora comes later. Velora registers itself again as soon as it works.
pub fn step_back() {
    if cfg!(debug_assertions) {
        return;
    }
    let run = || {
        let program = process::component("velora-desktop.exe").ok_or("velora-desktop.exe is missing")?;
        let _ = std::fs::remove_file(note());
        if reg::string(HKCU, WINLOGON, SHELL).is_some_and(|c| c.to_lowercase().contains("velora-desktop.exe")) {
            reg::set_string(HKCU, RUN, RUN_NAME, &format!("\"{}\"", program.display()))?;
        }
        not_the_desktop()
    };
    if let Err::<(), String>(e) = run() {
        log!("integration: {e}");
    }
}

/// Takes out of Windows whatever leads to `folder`, where Velora is not going to be any more. Another copy of
/// Velora keeps its place.
pub fn forget(folder: &Path) {
    let folder = format!("{}\\", folder.to_string_lossy().trim_end_matches('\\').to_lowercase());
    let leads_there = |key: &str, name: &str| reg::string(HKCU, key, name).is_some_and(|v| v.to_lowercase().contains(&folder));
    let results = [
        [FOLDER_OPEN, FOLDER_EXPLORE, WIN_E].iter().any(|key| leads_there(key, "")).then(|| set_default_explorer(false)),
        leads_there(RUN, RUN_NAME).then(|| reg::delete_value(HKCU, RUN, RUN_NAME)),
        leads_there(WINLOGON, SHELL).then(|| reg::delete_value(HKCU, WINLOGON, SHELL)),
        leads_there(&preview_open(), "").then(|| offer_preview(None)),
    ];
    for error in results.into_iter().flatten().filter_map(Result::err) {
        log!("integration: {error}");
    }
}

/// What has to be written for Windows to be like a theme: 1 is light and 0 is dark. `None` when Velora is the one that
/// follows Windows, or they already agree.
fn windows_theme(follows: bool, dark: bool, now: [Option<u32>; 2]) -> Option<u32> {
    let wanted = !dark as u32;
    (!follows && now.iter().any(|n| n.unwrap_or(1) != wanted)).then_some(wanted)
}

/// Makes Windows light or dark as the theme the user chose, and with it every program that asks Windows.
fn share_theme(config: &Config) -> Result<(), String> {
    const NAMES: [&str; 2] = ["AppsUseLightTheme", "SystemUsesLightTheme"];
    let chosen = &config.appearance.theme;
    let follows = chosen == theme::AUTO;
    let dark = !follows && theme::Theme::prepare(chosen, false).dark;
    let now = NAMES.map(|name| reg::dword(HKCU, theme::PERSONALIZE, name));
    let Some(value) = windows_theme(follows, dark, now) else { return Ok(()) };
    for name in NAMES {
        reg::set_dword(HKCU, theme::PERSONALIZE, name, value)?;
    }
    log!("integration: Windows is now {}", if dark { "dark" } else { "light" });
    // A program that does not answer would hold back whoever tells it.
    std::thread::spawn(|| {
        let what = HSTRING::from("ImmersiveColorSet");
        let text = LPARAM(what.as_ptr() as isize);
        unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), text, SMTO_ABORTIFHUNG, 1000, None) };
    });
    Ok(())
}

/// Brings Windows in line with the configuration. Debug builds leave the registry alone.
pub fn sync(config: &Config) {
    if cfg!(debug_assertions) {
        return;
    }
    let explorer = config.files.default_explorer;
    let results = [
        (is_default_explorer() != explorer).then(|| set_default_explorer(explorer)),
        Some(start_with_windows(config.system.start_with_windows)),
        Some(share_theme(config)),
        preview::program().map(|p| offer_preview(Some(&p))),
    ];
    for error in results.into_iter().flatten().filter_map(Result::err) {
        log!("integration: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_takes_the_side_of_the_theme() {
        assert_eq!(windows_theme(false, true, [Some(1), Some(1)]), Some(0));
        assert_eq!(windows_theme(false, false, [Some(0), Some(0)]), Some(1));
        // Only one of them is different, and a computer where nobody has ever chosen is light.
        assert_eq!(windows_theme(false, true, [Some(0), Some(1)]), Some(0));
        assert_eq!(windows_theme(false, true, [None, None]), Some(0));
        assert_eq!(windows_theme(false, false, [None, None]), None);
        assert_eq!(windows_theme(false, true, [Some(0), Some(0)]), None);
        // With "same as Windows" there is nothing to tell it.
        assert_eq!(windows_theme(true, true, [Some(1), Some(1)]), None);
    }

    #[test]
    fn velora_starts_as_the_desktop_unless_something_else_decided() {
        const OWN: &str = r#""C:\Apps\Velora\velora-desktop.exe""#;
        let how = |written, now| how_to_start(true, "v2", written, now);
        assert_eq!(how(None, None), Start::AsDesktop);
        assert_eq!(how(None, Some("Explorer.exe")), Start::AsDesktop);
        assert_eq!(how(Some("v2"), Some(OWN)), Start::AsDesktop);
        // Velora moved to another folder.
        assert_eq!(how(None, Some(r"D:\old\velora-desktop.exe")), Start::AsDesktop);
        // An antivirus took it out: not again with the same program, but yes with the next one.
        assert_eq!(how(Some("v2"), Some("Explorer.exe")), Start::Later);
        assert_eq!(how(Some("v2"), None), Start::Later);
        assert_eq!(how(Some("v1"), None), Start::AsDesktop);
        // Another desktop.
        assert_eq!(how(None, Some(r"C:\Cairo\cairo.exe")), Start::Later);
        assert_eq!(how_to_start(false, "v2", None, Some(OWN)), Start::No);
    }
}
