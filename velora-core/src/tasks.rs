//! The windows and programs the user is working with.

use crate::{process, resolver};
use crate::win::{
    Handle, class_name, file_description, from_wide, fullscreen, overlap, process_path, take_pwstr, visible_frame, window_pid,
    window_text,
};
use std::collections::HashMap;
use std::path::PathBuf;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Result};

pub const FILES: &str = "velora-files.exe";

/// AppUserModelID of a packaged process.
pub fn package_aumid(pid: u32) -> Option<String> {
    windows_core::link!("kernel32.dll" "system" fn GetApplicationUserModelId(process: HANDLE, length: *mut u32, id: *mut u16) -> i32);
    unsafe {
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        (GetApplicationUserModelId(process.0, &mut len, buf.as_mut_ptr()) == 0).then(|| from_wide(&buf))
    }
}

/// Whether Windows would give this window a taskbar button.
pub fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        if !ex.contains(WS_EX_APPWINDOW) {
            let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid());
            if owned || ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) {
                return false;
            }
        }
        // Suspended Store apps and windows on other virtual desktops are "cloaked".
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        cloaked == 0 && GetWindowTextLengthW(hwnd) > 0 && !class_name(hwnd).starts_with("Velora.")
    }
}

/// Whether an application window is seen on top of `area`.
pub fn is_covered(area: &RECT) -> bool {
    // The position rules out nearly all of them, and is much cheaper to ask for than the rest.
    unsafe extern "system" fn check(hwnd: HWND, data: LPARAM) -> BOOL {
        let (area, found) = unsafe { &mut *(data.0 as *mut (RECT, bool)) };
        let near = || {
            let mut r = RECT::default();
            unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() && overlap(&r, area)
        };
        *found = unsafe { IsWindowVisible(hwnd) }.as_bool()
            && !is_minimized(hwnd)
            && near()
            && is_app_window(hwnd)
            && visible_frame(hwnd).is_some_and(|frame| overlap(&frame, area));
        (!*found).into()
    }
    let mut data = (*area, false);
    let _ = unsafe { EnumWindows(Some(check), LPARAM(&raw mut data as isize)) };
    data.1
}

/// Whether what is seen of a monitor is a window that fills it: a game without borders, a video. As in Windows, it does
/// not have to be the one in use: the user may be working in another monitor, and some games take a while to come
/// forward.
pub fn is_filled(monitor: &RECT) -> bool {
    let front = unsafe { GetForegroundWindow() };
    let class = class_name(front);
    // The desktop fills the screen too, but it is what is seen when there is nothing else.
    let ours = class.starts_with("Velora.") || class == "Progman" || class == "WorkerW";
    if !front.is_invalid() && !ours && fullscreen(front) == Some(*monitor) {
        return true;
    }
    first_there(monitor).is_some_and(|h| fullscreen(h) == Some(*monitor))
}

/// The application window that is in front of the others in a monitor. The ones that are always on top do not count:
/// a small video over a game does not take anybody out of it.
fn first_there(monitor: &RECT) -> Option<HWND> {
    unsafe extern "system" fn check(hwnd: HWND, data: LPARAM) -> BOOL {
        let (inner, found) = unsafe { &mut *(data.0 as *mut (RECT, Option<HWND>)) };
        let over = || WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32).0 & (WS_EX_TOPMOST | WS_EX_TRANSPARENT).0 != 0;
        let seen = unsafe { IsWindowVisible(hwnd) }.as_bool()
            && !is_minimized(hwnd)
            && !over()
            && visible_frame(hwnd).is_some_and(|frame| overlap(&frame, inner))
            && is_app_window(hwnd);
        if seen {
            *found = Some(hwnd);
        }
        (!seen).into()
    }
    // Windows of the next monitor may come in by a few pixels.
    let edge = 16;
    let inner = RECT { left: monitor.left + edge, top: monitor.top + edge, right: monitor.right - edge, bottom: monitor.bottom - edge };
    let mut data = (inner, None);
    let _ = unsafe { EnumWindows(Some(check), LPARAM(&raw mut data as isize)) };
    data.1
}

/// Every application window, topmost first.
pub fn app_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut all as isize)) };
    all.retain(|h| is_app_window(*h));
    all
}

/// How an application is recognised: by its AppUserModelID, or by its program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub aumid: String,
    pub exe: String,
    /// The Start menu knows that identifier: it is an application of its own, even if it shares its program with
    /// others, as web applications do.
    pub listed: bool,
}

/// A program without the folder of its version. Some keep each one apart, as in `Discord\app-1.0.9275\Discord.exe`,
/// and are opened through another program one folder up.
fn without_version(exe: &str) -> String {
    let is_version = |folder: &str| {
        let number = folder.strip_prefix("app-").or(folder.strip_prefix('v')).unwrap_or(folder);
        number.contains('.') && number.starts_with(|c: char| c.is_ascii_digit()) && number.chars().all(|c| c.is_ascii_digit() || c == '.')
    };
    let lower = exe.to_lowercase();
    lower.split('\\').filter(|part| !is_version(part)).collect::<Vec<_>>().join("\\")
}

/// The program that a shortcut really opens. Installers of the same kind put themselves in between, as in
/// `Discord\Update.exe --processStart Discord.exe`.
pub fn real_program(exe: &str, arguments: &str) -> String {
    let Some(folder) = exe.to_lowercase().ends_with(r"\update.exe").then(|| &exe[..exe.len() - "Update.exe".len()]) else {
        return exe.to_owned();
    };
    let program = arguments.split_once("--processStart").map(|(_, rest)| rest.trim_start_matches([' ', '=']));
    match program.and_then(|p| p.split(['"', ' ']).find(|w| !w.is_empty())) {
        Some(program) => format!("{folder}{program}"),
        None => exe.to_owned(),
    }
}

impl Identity {
    /// Whether a window with identity `window` belongs to this application.
    pub fn owns(&self, window: &Identity) -> bool {
        let same_exe = !self.exe.is_empty() && without_version(&self.exe) == without_version(&window.exe);
        if !self.aumid.is_empty() && self.aumid.eq_ignore_ascii_case(&window.aumid) {
            return true;
        }
        // Some programs give each window, or each user profile, an identifier of its own. It is still one
        // application, and has one icon.
        same_exe && !(self.listed && window.listed)
    }

    pub fn is_files(&self) -> bool {
        self.exe.to_lowercase().ends_with(FILES)
    }

    /// Name to load the icon from. `launch` is what opens the application.
    pub fn icon_source(&self, launch: &str) -> String {
        // Velora Files looks like the explorer it replaces, straight from the user's own Windows.
        if self.is_files() {
            return process::windows_explorer().to_string_lossy().into_owned();
        }
        if launch.is_empty() { self.exe.clone() } else { launch.to_owned() }
    }
}

/// Works out which application each window belongs to, and what it is called.
#[derive(Default)]
pub struct Identifier {
    /// Resolving an identity opens the process, so remember it per window.
    windows: HashMap<isize, Identity>,
    /// Display name of each AppUserModelID known to the Start menu.
    known: HashMap<String, Option<String>>,
}

impl Identifier {
    pub fn identify(&mut self, hwnd: HWND) -> Identity {
        let key = hwnd.0 as isize;
        if let Some(identity) = self.windows.get(&key) {
            return identity.clone();
        }
        let pid = window_pid(hwnd);
        // For programs that do not say who they are, Windows answers with their path.
        let own = resolver::of_window(hwnd).filter(|id| !id.contains('\\'));
        let exe = process_path(pid).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        // Folder windows do not say who they are.
        let folder = || exe.to_lowercase().ends_with(r"\explorer.exe").then(|| "Microsoft.Windows.Explorer".to_owned());
        let aumid = own.or_else(|| package_aumid(pid)).or_else(folder);
        let aumid = aumid.unwrap_or_default();
        let identity = Identity { listed: self.is_listed(&aumid), aumid, exe };
        self.windows.insert(key, identity.clone());
        identity
    }

    /// Name of the application, and what to open to start it.
    pub fn describe(&mut self, identity: &Identity, hwnd: HWND) -> (String, String) {
        let known = if identity.listed { self.known_name(&identity.aumid) } else { None };
        match known {
            Some(name) => (name, apps_folder(&identity.aumid)),
            None => (display_program(&identity.exe).unwrap_or_else(|| window_text(hwnd)), identity.exe.clone()),
        }
    }

    /// Windows reuses the handles of closed windows.
    pub fn forget_closed(&mut self, open: &[HWND]) {
        self.windows.retain(|key, _| open.iter().any(|h| h.0 as isize == *key));
    }

    /// Whether the Start menu has an application with that identifier.
    pub fn is_listed(&mut self, aumid: &str) -> bool {
        !aumid.is_empty() && self.known_name(aumid).is_some()
    }

    fn known_name(&mut self, aumid: &str) -> Option<String> {
        self.known.entry(aumid.to_owned()).or_insert_with(|| display_name(&apps_folder(aumid)).ok()).clone()
    }
}

/// Name of an application in the shell, to open it or to get its icon.
pub fn apps_folder(aumid: &str) -> String {
    format!(r"shell:AppsFolder\{aumid}")
}

fn display_name(parsing_name: &str) -> Result<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None)?;
        Ok(take_pwstr(item.GetDisplayName(SIGDN_NORMALDISPLAY)?))
    }
}

/// AppUserModelID stored in a shortcut.
pub fn string_property(store: &IPropertyStore) -> Option<String> {
    unsafe {
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = take_pwstr(PropVariantToStringAlloc(&value).ok()?);
        (!text.is_empty()).then_some(text)
    }
}

/// Description from the program's version information, as Task Manager shows it.
fn display_program(exe: &str) -> Option<String> {
    let path = PathBuf::from(exe);
    file_description(&path)
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .filter(|name| !name.is_empty())
}

pub fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) }.as_bool()
}

/// Gives a window the keyboard, restoring it if it was minimized.
pub fn focus(hwnd: HWND) {
    unsafe {
        // Programs run as administrator do not take the request, only the switch Windows itself uses.
        if is_minimized(hwnd) && !ShowWindowAsync(hwnd, SW_RESTORE).as_bool() {
            SwitchToThisWindow(hwnd, true);
        }
        // A window blocked by a dialog hands the focus to that dialog.
        take_foreground(GetLastActivePopup(hwnd));
    }
}

/// Puts a window in front. Windows only allows it to the program that got the last key or click, which may
/// have gone elsewhere a moment ago; an empty input event makes it this one.
pub fn take_foreground(hwnd: HWND) {
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Brings every window of an application to the front, given topmost first, and focuses the first one that is
/// not minimized. When all of them are, only the first one comes back.
pub fn bring_forward(windows: &[HWND]) {
    let shown: Vec<HWND> = windows.iter().copied().filter(|h| !is_minimized(*h)).collect();
    for &hwnd in shown.iter().skip(1).rev() {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, flags) };
    }
    if let Some(&first) = shown.first().or(windows.first()) {
        focus(first);
    }
}

#[cfg(test)]
mod tests {
    use super::{Identity, real_program};

    fn id(aumid: &str, exe: &str) -> Identity {
        Identity { aumid: aumid.into(), exe: exe.into(), listed: !aumid.is_empty() && !aumid.contains("Profile") }
    }

    #[test]
    fn programs_that_keep_each_version_apart_are_one() {
        let pin = id("com.squirrel.Discord.Discord", r"C:\Users\yo\AppData\Local\Discord\Discord.exe");
        assert!(pin.owns(&id("", r"C:\Users\yo\AppData\Local\Discord\app-1.0.9275\Discord.exe")));
        // An update does not turn it into another one.
        let old = id("", r"C:\Users\yo\AppData\Local\Discord\app-1.0.9188\Discord.exe");
        assert!(old.owns(&id("", r"C:\Users\yo\AppData\Local\Discord\app-1.0.9275\Discord.exe")));
        assert!(!pin.owns(&id("", r"C:\Users\yo\AppData\Local\Postman\app-1.0.9275\Postman.exe")));
        assert!(!id("", r"C:\a\python3.12\p.exe").owns(&id("", r"C:\a\p.exe")));
        assert_eq!(real_program(r"C:\D\Update.exe", r#"--processStart "Discord.exe" --x"#), r"C:\D\Discord.exe");
        assert_eq!(real_program(r"C:\D\Update.exe", "--check"), r"C:\D\Update.exe");
        assert_eq!(real_program(r"C:\D\D.exe", "--processStart a.exe"), r"C:\D\D.exe");
    }

    #[test]
    fn web_apps_do_not_merge_with_their_browser() {
        let chrome = id("Chrome", r"C:\chrome.exe");
        assert!(chrome.owns(&id("chrome", r"C:\chrome.exe")));
        assert!(!chrome.owns(&id("Chrome._crx_mail", r"C:\chrome.exe")));
    }

    #[test]
    fn every_window_of_a_program_shares_its_icon() {
        // Another profile of the browser is not another application.
        let chrome = id("Chrome", r"C:\chrome.exe");
        let profile = id("Chrome.UserData.Profile1", r"C:\chrome.exe");
        assert!(chrome.owns(&profile) && profile.owns(&chrome));
        assert!(profile.owns(&id("Chrome.UserData.Profile2", r"C:\chrome.exe")));
        assert!(id("", r"C:\a.exe").owns(&id("", r"C:\a.exe")));
    }

    #[test]
    fn falls_back_to_the_program_when_one_side_has_no_id() {
        let code = id("Microsoft.VisualStudioCode", r"C:\Code.exe");
        assert!(code.owns(&id("", r"c:\code.EXE")));
        assert!(!code.owns(&id("", r"C:\other.exe")));
        // Unknown programs must not all collapse into one entry.
        assert!(!id("", "").owns(&id("", "")));
    }
}
