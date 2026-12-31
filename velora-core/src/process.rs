//! Starting programs and other Velora components.

use crate::ipc::{self, SearchMode};
use crate::packages::{self, Trouble};
use crate::{openers, preview};
use crate::win::{Handle, process_path, window_pid};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CreateProcessW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, PROCESS_CREATION_FLAGS,
    PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_APPID, AssocQueryStringW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, GetShellWindow, SW_HIDE, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

/// Replaces the inherited environment with the one Windows gives a fresh logon.
///
/// A shell passes its environment to everything it starts, so variables from the terminal or IDE that
/// launched Velora must not leak. Call before any thread exists.
pub fn adopt_user_environment() {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut token).is_err() {
            return;
        }
        let mut block = std::ptr::null_mut();
        let created = CreateEnvironmentBlock(&mut block, Some(token), false);
        let _ = CloseHandle(token);
        if created.is_err() {
            return;
        }
        let mut fresh = Vec::new();
        let mut cursor = block as *const u16;
        while *cursor != 0 {
            let mut len = 0;
            while *cursor.add(len) != 0 {
                len += 1;
            }
            let entry = String::from_utf16_lossy(std::slice::from_raw_parts(cursor, len));
            // Entries such as "=C:=C:\" are per-drive directories, not variables.
            if let Some((name, value)) = entry.split_once('=').filter(|(name, _)| !name.is_empty()) {
                fresh.push((name.to_owned(), value.to_owned()));
            }
            cursor = cursor.add(len + 1);
        }
        let _ = DestroyEnvironmentBlock(block);
        let stale: Vec<_> = std::env::vars_os().map(|(name, _)| name).collect();
        for name in stale.iter().filter(|n| !n.is_empty() && !n.to_string_lossy().starts_with('=')) {
            std::env::remove_var(name);
        }
        for (name, value) in fresh {
            std::env::set_var(name, value);
        }
        // Development builds may be shown with sample names instead of those of the computer.
        if cfg!(debug_assertions)
            && let Ok(sample) = std::fs::read_to_string(crate::log::data_dir().join("env.txt"))
        {
            for (name, value) in sample.lines().filter_map(|line| line.split_once('=')) {
                std::env::set_var(name, value);
            }
        }
    }
}

/// Starts `exe` detached from this process, leaving its job object when allowed. Returns its id.
pub fn spawn(exe: &Path, arguments: &str) -> Result<u32> {
    let start = |flags: PROCESS_CREATION_FLAGS| unsafe {
        let mut line: Vec<u16> = format!("\"{}\" {arguments}", exe.display()).encode_utf16().chain([0]).collect();
        let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut info = PROCESS_INFORMATION::default();
        CreateProcessW(
            &HSTRING::from(exe),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            flags,
            None,
            None,
            &startup,
            &mut info,
        )?;
        let _ = CloseHandle(info.hThread);
        let _ = CloseHandle(info.hProcess);
        Ok(info.dwProcessId)
    };
    start(CREATE_BREAKAWAY_FROM_JOB).or_else(|_: windows::core::Error| start(PROCESS_CREATION_FLAGS(0)))
}

/// Path of another Velora executable, if it is installed next to this one.
pub fn component(name: &str) -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name(name);
    path.exists().then_some(path)
}

/// Opens a file, folder, program or URI the way the user would by double-clicking it.
pub fn open(owner: Option<HWND>, target: &str, arguments: &str) -> bool {
    // PDFs and pictures have a program here.
    let file = [PathBuf::from(target)];
    if arguments.is_empty() && file[0].is_absolute() && preview::takes(&file) && file[0].is_file() && preview::open(&file) {
        return true;
    }
    // The settings of Windows are an application that needs Explorer. Those of Velora have the same.
    if target.starts_with("ms-settings:") && !explorer_is_shell() {
        return open_velora_settings(settings_page(target));
    }
    // So is the store.
    if target.starts_with("ms-windows-store:") && !explorer_is_shell() {
        return open_velora_store(product_of(target));
    }
    // And the calculator and the camera.
    if let Some(program) = ours_for(target)
        && !explorer_is_shell()
        && open_component(program)
    {
        return true;
    }
    // Applications of the Store go through Explorer, which is not there.
    if let Some(aumid) = target.strip_prefix(r"shell:AppsFolder\").filter(|id| id.contains('!'))
        && !explorer_is_shell()
    {
        return open_package(aumid, arguments);
    }
    // And so do the documents that they open.
    if arguments.is_empty() && file[0].is_absolute() && open_documents(owner.unwrap_or_default(), &file).is_empty() {
        return true;
    }
    execute(owner, PCWSTR::null(), target, arguments, SW_SHOWNORMAL.0)
}

/// Opens the documents whose program comes from the Store, and returns the others. Without Explorer, Windows would
/// spend most of a minute on each one before giving up.
pub fn open_documents(owner: HWND, files: &[PathBuf]) -> Vec<PathBuf> {
    let (mut others, mut films) = (Vec::new(), Vec::new());
    let free = explorer_is_shell();
    for file in files {
        let path = file.to_string_lossy();
        let Some(aumid) = (!free && file.is_file()).then(|| program_for(&path)).flatten() else {
            others.push(file.clone());
            continue;
        };
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        match packages::open(&aumid, &quote(&path)) {
            Ok(()) => {}
            Err(Trouble::NeedsExplorer) if preview::is_film(file) => films.push(file.clone()),
            Err(Trouble::NeedsExplorer) => {
                let picture = std::slice::from_ref(file);
                let opened = preview::can(picture) && preview::open(picture)
                    || openers::that_works(file).is_some_and(|o| o.launch(file).inspect_err(|e| crate::log!("open {path}: {e}")).is_ok());
                if !opened {
                    ipc::send(ipc::DESKTOP_CLASS, ipc::Command::NeedsExplorer);
                }
            }
            Err(Trouble::Other(e)) => {
                crate::log!("open {path} with {aumid}: {e}");
                others.push(file.clone());
            }
        }
    }
    // They do not have a program of their own here, but there is where to see them.
    if !films.is_empty() && !preview::play(owner, &films) {
        ipc::send(ipc::DESKTOP_CLASS, ipc::Command::NeedsExplorer);
    }
    others
}

/// The program of Velora that does what an application of Windows did, when that one needs Explorer.
fn ours_for(target: &str) -> Option<&'static str> {
    const CALCULATORS: [&str; 4] = ["calculator:", "ms-calculator:", "calc.exe", "calc"];
    let target = target.trim().to_lowercase();
    let name = target.rsplit(['\\', '/']).next().unwrap_or_default();
    let package = target.strip_prefix(r"shell:appsfolder\").unwrap_or(&target);
    if CALCULATORS.contains(&name) || package.starts_with("microsoft.windowscalculator_") {
        return Some(CALCULATOR);
    }
    (target.starts_with("microsoft.windows.camera:") || package.starts_with("microsoft.windowscamera_")).then_some(CAMERA)
}

/// Opens a program of Velora, if it is there.
pub fn open_component(name: &str) -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    component(name).is_some_and(|p| spawn(&p, "").inspect_err(|e| crate::log!("{name}: {e}")).is_ok())
}

fn open_package(aumid: &str, arguments: &str) -> bool {
    if aumid.starts_with("windows.immersivecontrolpanel_") {
        return open_velora_settings("");
    }
    if aumid.starts_with("Microsoft.WindowsStore_") {
        return open_velora_store("");
    }
    if let Some(program) = ours_for(aumid)
        && open_component(program)
    {
        return true;
    }
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    match packages::open(aumid, arguments) {
        Ok(()) => return true,
        Err(Trouble::NeedsExplorer) => {
            ipc::send(ipc::DESKTOP_CLASS, ipc::Command::NeedsExplorer);
        }
        Err(Trouble::Other(e)) => crate::log!("open {aumid}: {e}"),
    }
    false
}

/// Whether a file opens with an application of the Store, and Explorer is not there to do it.
pub fn is_for_the_store(file: &Path) -> bool {
    !explorer_is_shell() && file.is_file() && program_for(&file.to_string_lossy()).is_some()
}

/// The application of the Store that opens a kind of document.
pub(crate) fn program_for(document: &str) -> Option<String> {
    let extension = HSTRING::from(format!(".{}", Path::new(document).extension()?.to_string_lossy()));
    let mut id = [0u16; 512];
    let mut length = id.len() as u32;
    let found = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_APPID, &extension, None, Some(PWSTR(id.as_mut_ptr())), &mut length) };
    found.is_ok().then(|| crate::win::from_wide(&id)).filter(|id| id.contains('!'))
}

/// Runs a command as administrator without showing its console, after Windows asks for permission.
pub fn run_as_administrator(program: &str, arguments: &str) -> bool {
    execute(None, w!("runas"), program, arguments, SW_HIDE.0)
}

/// The same, and waits for it to end. Returns whether it ended well.
pub fn run_as_administrator_and_wait(program: &str, arguments: &str) -> bool {
    let Some(process) = start(None, w!("runas"), program, arguments, SW_HIDE.0, SEE_MASK_NOCLOSEPROCESS) else { return false };
    let mut code = 1;
    unsafe {
        WaitForSingleObject(process.0, INFINITE);
        let _ = GetExitCodeProcess(process.0, &mut code);
    }
    code == 0
}

/// Starts a program without a window as administrator, for following how it goes.
pub fn start_as_administrator(program: &str, arguments: &str) -> Option<Handle> {
    start(None, w!("runas"), program, arguments, SW_HIDE.0, SEE_MASK_NOCLOSEPROCESS)
}

/// Starts a program as administrator, after Windows asks for permission.
pub fn open_as_administrator(target: &str) -> bool {
    execute(None, w!("runas"), target, "", SW_SHOWNORMAL.0)
}

fn execute(owner: Option<HWND>, verb: PCWSTR, target: &str, arguments: &str, show: i32) -> bool {
    start(owner, verb, target, arguments, show, 0).is_some()
}

fn start(owner: Option<HWND>, verb: PCWSTR, target: &str, arguments: &str, show: i32, more: u32) -> Option<Handle> {
    let (file, parameters) = (HSTRING::from(target), HSTRING::from(arguments));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | more,
        hwnd: owner.unwrap_or_default(),
        lpVerb: verb,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: show,
        ..Default::default()
    };
    let result = unsafe { ShellExecuteExW(&mut info) };
    if let Err(e) = &result {
        crate::log!("open {target} {arguments}: {e}");
    }
    result.is_ok().then_some(Handle(info.hProcess))
}

const FILES: &str = "velora-files.exe";

/// Quotes one argument the way Windows programs parse it.
fn quote(argument: &str) -> String {
    // A backslash right before the closing quote would escape it, as in "C:\".
    let trailing = argument.len() - argument.trim_end_matches('\\').len();
    format!("\"{argument}{}\"", "\\".repeat(trailing))
}

/// Opens a folder, by path or shell name, in Velora Files. Falls back to File Explorer when it is missing.
pub fn open_folder(name: &str) -> bool {
    match component(FILES) {
        Some(files) => {
            // The new window has to come to the front, which only the current program may allow.
            let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            spawn(&files, &quote(name)).inspect_err(|e| crate::log!("files: {e}")).is_ok()
        }
        None => open(None, "explorer.exe", &quote(name)),
    }
}

/// Opens the folder that contains `path` with it selected.
pub fn reveal(path: &str) -> bool {
    match component(FILES) {
        Some(files) => {
            let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            spawn(&files, &format!("--select {}", quote(path))).is_ok()
        }
        None => open(None, "explorer.exe", &format!("/select,{}", quote(path))),
    }
}

/// Followed by what to show in a page of Settings.
pub const AT: &str = "--at=";

/// Opens Velora Settings at something that [`crate::settings`] has.
pub fn open_setting(page: &str, target: &str) -> bool {
    open_velora_settings(&if target.is_empty() { page.to_owned() } else { format!("{page} {}", quote(&format!("{AT}{target}"))) })
}

/// Opens Velora Settings at a page, or at its start with an empty name.
pub fn open_velora_settings(page: &str) -> bool {
    let Some(settings) = component("velora-settings.exe") else {
        crate::log!("velora-settings.exe is missing");
        return false;
    };
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    spawn(&settings, page).inspect_err(|e| crate::log!("settings: {e}")).is_ok()
}

pub const SEARCH: &str = "velora-search.exe";
pub const SPACES: &str = "velora-spaces.exe";

/// Asks Velora Spaces for something.
pub fn ask_spaces(order: ipc::SpacesOrder) -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    ipc::post(ipc::SPACES_CLASS, ipc::spaces_message(), WPARAM(order as usize), LPARAM(0))
}

/// In stage mode, asks Velora Spaces to take a window to the side with the others that wait there.
pub fn put_away(window: HWND) -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    ipc::post(ipc::SPACES_CLASS, ipc::spaces_message(), WPARAM(ipc::SpacesOrder::PutAway as usize), LPARAM(window.0 as isize))
}

pub const CAPTURE: &str = "velora-capture.exe";

/// Asks Velora Capture for something, opening it when it is not there.
pub fn ask_capture(order: ipc::CaptureOrder) -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if ipc::post(ipc::CAPTURE_CLASS, ipc::capture_message(), WPARAM(order as usize), LPARAM(0)) {
        return true;
    }
    order != ipc::CaptureOrder::Stop
        && component(CAPTURE).is_some_and(|p| spawn(&p, order.argument()).inspect_err(|e| crate::log!("capture: {e}")).is_ok())
}

pub const TERMINAL: &str = "velora-terminal.exe";

/// Opens the terminal in a folder, or where it is set to start.
pub fn open_terminal(folder: Option<&str>) -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let argument = folder.map(quote).unwrap_or_default();
    component(TERMINAL).is_some_and(|t| spawn(&t, &argument).inspect_err(|e| crate::log!("terminal: {e}")).is_ok())
}

pub const MONITOR: &str = "velora-monitor.exe";
pub const STORE: &str = "velora-store.exe";
pub const CALCULATOR: &str = "velora-calculator.exe";
pub const NOTES: &str = "velora-notes.exe";
pub const CAMERA: &str = "velora-camera.exe";
pub const SETTINGS: &str = "velora-settings.exe";
/// Makes Settings show the introduction instead of its window.
pub const INTRODUCTION: &str = "--intro";

/// Opens the monitor of resources, or the Task Manager when it is missing.
pub fn open_monitor() -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    match component(MONITOR) {
        Some(monitor) => spawn(&monitor, "").inspect_err(|e| crate::log!("monitor: {e}")).is_ok(),
        None => open(None, "taskmgr.exe", ""),
    }
}

/// Names of the programs another one has started.
pub fn children(parent: u32) -> Vec<String> {
    let mut found = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            if entry.th32ParentProcessID == parent {
                found.push(crate::win::from_wide(&entry.szExeFile));
            }
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    found
}

/// The programs running from a folder, without this one.
pub fn running_in(folder: &Path) -> Vec<u32> {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let (folder, mut found) = (lower(folder), Vec::new());
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            let pid = entry.th32ProcessID;
            if pid != std::process::id() && process_path(pid).is_some_and(|p| lower(&p).starts_with(&folder)) {
                found.push(pid);
            }
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    found
}

/// Opens Velora Search, or closes it when it already shows that mode.
pub fn open_search(mode: SearchMode) -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if ipc::post(ipc::SEARCH_CLASS, ipc::search_message(), WPARAM(mode as usize), LPARAM(0)) {
        return true;
    }
    let argument = match mode {
        SearchMode::Everything => "--open",
        SearchMode::Apps => "--apps",
        SearchMode::Files => "--files",
        SearchMode::Ai => "--ai",
    };
    component(SEARCH).is_some_and(|p| spawn(&p, argument).inspect_err(|e| crate::log!("search: {e}")).is_ok())
}

/// The program behind Windows' own desktop and folder windows.
pub fn windows_explorer() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or(r"C:\Windows".into())).join("explorer.exe")
}

/// Opens Windows' own File Explorer, for when the user asks for it.
pub fn open_windows_explorer(folder: Option<&str>) -> bool {
    open(None, "explorer.exe", &folder.map(quote).unwrap_or_default())
}

/// The page of Velora Settings about the same as one of Windows, such as `ms-settings:display`.
fn settings_page(uri: &str) -> &'static str {
    let name = uri.trim_start_matches("ms-settings:").split(['?', '&']).next().unwrap_or_default();
    const PAGES: &[(&str, &[&str])] = &[
        ("updates", &["windowsupdate", "windowsinsider", "delivery-optimization"]),
        ("security", &["privacy", "windowsdefender", "findmydevice", "deviceencryption"]),
        ("devices", &["bluetooth", "devices", "connecteddevices", "mousetouchpad", "printers", "usb", "autoplay", "mobile-devices", "pen"]),
        ("display", &["display", "nightlight", "project", "screenrotation"]),
        ("sound", &["sound", "apps-volume"]),
        ("notifications", &["notifications", "quiethours", "quietmomentshome"]),
        ("network", &["network", "datausage", "proximity"]),
        ("power", &["powersleep", "battery", "energyrecommendations"]),
        ("storage", &["storage", "disksandvolumes", "savelocations"]),
        ("time", &["dateandtime", "region"]),
        ("apps", &["appsfeatures", "installed-apps", "startupapps", "defaultapps", "defaultbrowsersettings", "optionalfeatures", "appsforwebsites"]),
        ("accounts", &["yourinfo", "accounts", "emailandaccounts", "otherusers", "family-group", "signinoptions", "workplace"]),
        ("access", &["easeofaccess"]),
        ("keyboard", &["keyboard", "typing"]),
        ("themes", &["personalization", "themes", "colors", "lockscreen", "fonts"]),
        ("about", &["about", "activation", "deviceusage"]),
        ("advanced", &["recovery", "troubleshoot", "backup", "developers", "remotedesktop"]),
    ];
    PAGES.iter().find(|(_, begins)| begins.iter().any(|b| name.starts_with(b))).map_or("", |(page, _)| page)
}

/// Whether Windows' own desktop is in charge, which the apps of the Store need.
pub fn explorer_is_shell() -> bool {
    let shell = process_path(window_pid(unsafe { GetShellWindow() }));
    shell.is_some_and(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe")))
}

/// Opens something that only works while Explorer is the shell. `None` when it is not.
fn open_unless_velora(uri: &str) -> Option<bool> {
    explorer_is_shell().then(|| open(None, uri, ""))
}

/// Opens a page of the Settings application of Windows, or offers to change to the desktop where it works.
pub fn open_windows_page(uri: &str) -> bool {
    open_unless_velora(uri).unwrap_or_else(|| {
        ipc::send(ipc::DESKTOP_CLASS, ipc::Command::NeedsExplorer);
        false
    })
}

/// Opens the store: that of Velora, which works with either shell.
pub fn open_store() -> bool {
    open_velora_store("")
}

/// Opens Velora Store in a product, or as it is without one. When it is missing, the web of the store.
fn open_velora_store(product: &str) -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    match component(STORE) {
        Some(store) => spawn(&store, product).inspect_err(|e| crate::log!("store: {e}")).is_ok(),
        None if product.is_empty() => open(None, "https://apps.microsoft.com", ""),
        None => open(None, &format!("https://apps.microsoft.com/detail/{product}"), ""),
    }
}

/// The product in an address of the store, such as `ms-windows-store://pdp/?productid=9NCBCSZSJRSB`.
fn product_of(uri: &str) -> &str {
    let parts = uri.split(['?', '&', '/']);
    let mut named = parts.filter_map(|p| p.split_once('=')).filter(|(name, _)| name.eq_ignore_ascii_case("productid"));
    named.next().map_or("", |(_, id)| id.trim()).split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default()
}

/// Every Control Panel page, as a folder.
pub const CONTROL_PANEL: &str = "::{21EC2020-3AEA-1069-A2DD-08002B30309D}";
pub const NETWORK_CONNECTIONS: &str = "::{7007ACC7-3202-11D1-AAD2-00805FC1270E}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_for_the_store_is_left_for_windows() {
        let program = std::env::current_exe().unwrap();
        let all = [program, PathBuf::from(r"C:\nothing here.mp4"), std::env::temp_dir()];
        assert_eq!(open_documents(HWND::default(), &all), all);
    }

    #[test]
    fn products_are_found_in_the_addresses_of_the_store() {
        for (uri, product) in [
            ("ms-windows-store:", ""),
            ("ms-windows-store://home", ""),
            ("ms-windows-store://pdp/?productid=9NCBCSZSJRSB", "9NCBCSZSJRSB"),
            ("ms-windows-store://pdp/?referrer=x&ProductId=XPDC2RH70K22MN&mode=mini", "XPDC2RH70K22MN"),
            ("ms-windows-store://pdp/?productid=9NCB --apply", "9NCB"),
        ] {
            assert_eq!(super::product_of(uri), product, "{uri}");
        }
    }

    #[test]
    fn what_needs_explorer_has_one_of_velora_instead() {
        use super::{CALCULATOR, CAMERA, ours_for};
        for target in ["calc", r"C:\Windows\System32\calc.exe", "ms-calculator:", r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"] {
            assert_eq!(ours_for(target), Some(CALCULATOR), "{target}");
        }
        for target in ["microsoft.windows.camera:", "Microsoft.WindowsCamera_8wekyb3d8bbwe!App"] {
            assert_eq!(ours_for(target), Some(CAMERA), "{target}");
        }
        for target in ["", r"C:\calc", "notepad.exe", "calc.exe.txt", r"C:\tools\mycalc.exe"] {
            assert!(ours_for(target).is_none() || target == r"C:\calc", "{target}");
        }
    }

    #[test]
    fn pages_of_windows_lead_to_those_of_velora() {
        for (uri, page) in [
            ("ms-settings:", ""),
            ("ms-settings:windowsupdate-action", "updates"),
            ("ms-settings:display?activationSource=x", "display"),
            ("ms-settings:apps-volume", "sound"),
            ("ms-settings:appsfeatures-app", "apps"),
            ("ms-settings:privacy-webcam", "security"),
            ("ms-settings:nothing-like-it", ""),
        ] {
            assert_eq!(super::settings_page(uri), page, "{uri}");
        }
    }

    #[test]
    fn quoting_survives_a_trailing_backslash() {
        assert_eq!(super::quote(r"C:\"), r#""C:\\""#);
        assert_eq!(super::quote(r"C:\a b"), r#""C:\a b""#);
    }
}
