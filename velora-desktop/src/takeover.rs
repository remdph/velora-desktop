//! Replacing Windows Explorer as the running shell, and putting it back.
//!
//! Nothing here is persistent. What Windows opens when the user signs in is in [`velora_core::integration`].

use std::sync::Mutex;
use std::time::{Duration, Instant};
use velora_core::win::{windows_build, DESKTOP_LEFT, Handle, class_name, from_wide, process_path, window_pid};
use velora_core::ipc::{self, Command};
use velora_core::{integration, log, process, reports};
use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCSTR, s, w};

/// Posted to the taskbar by its own hidden "Exit Explorer" command.
const TRAY_EXIT_EXPLORER: u32 = WM_USER + 436;

fn is_explorer(pid: u32) -> bool {
    process_path(pid).is_some_and(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe")))
}

/// Explorer's taskbar window. Velora's own notification area uses the same class, so check the owner.
fn explorer_taskbar() -> Option<HWND> {
    let mut previous = None;
    loop {
        let hwnd = unsafe { FindWindowExW(None, previous, w!("Shell_TrayWnd"), None) }.ok()?;
        if is_explorer(window_pid(hwnd)) {
            return Some(hwnd);
        }
        previous = Some(hwnd);
    }
}

/// The Explorer process acting as the shell. Processes that only show folder windows do not count.
pub fn explorer_shell() -> Option<u32> {
    let desktop = unsafe { GetShellWindow() };
    explorer_taskbar()
        .or((!desktop.is_invalid() && class_name(desktop) == "Progman").then_some(desktop))
        .map(window_pid)
        .filter(|pid| is_explorer(*pid))
}

/// Waits for `process` while keeping this thread's windows responsive.
fn wait_exit(process: HANDLE, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
        let event =
            unsafe { MsgWaitForMultipleObjectsEx(Some(&[process]), left, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if event == WAIT_OBJECT_0 {
            return true;
        }
        if event.0 != WAIT_OBJECT_0.0 + 1 {
            return false;
        }
        crate::pump_pending();
    }
}

/// Closes the Explorer shell so that Windows does not start it again.
pub fn stop_explorer() -> Result<(), String> {
    let Some(pid) = explorer_shell() else { return Ok(()) };
    let access = PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
    let process = Handle(unsafe { OpenProcess(access, false, pid) }.map_err(|e| format!("open explorer {pid}: {e}"))?);

    // A clean exit lets Explorer save its state first.
    if let Some(taskbar) = explorer_taskbar() {
        let _ = unsafe { PostMessageW(Some(taskbar), TRAY_EXIT_EXPLORER, WPARAM(0), LPARAM(0)) };
        if wait_exit(process.0, Duration::from_secs(4)) {
            log!("explorer {pid} exited cleanly");
            return Ok(());
        }
    }
    // A slow computer may still be closing it. Windows then refuses to end it, but it goes all the same.
    let ended = unsafe { TerminateProcess(process.0, DESKTOP_LEFT) };
    if !wait_exit(process.0, Duration::from_secs(if ended.is_ok() { 5 } else { 15 })) {
        let reason = ended.err().map(|e| format!(": {e}")).unwrap_or_default();
        return Err(format!("explorer {pid} did not exit{reason}"));
    }
    log!("explorer {pid} {}", if ended.is_ok() { "terminated" } else { "exited slowly" });
    Ok(())
}

/// Panels of Windows' own desktop that run apart from Explorer: search, Start and the quick settings. Search has
/// had other names in Windows 10.
const PANELS: [&str; 5] =
    ["SearchHost.exe", "SearchApp.exe", "SearchUI.exe", "StartMenuExperienceHost.exe", "ShellExperienceHost.exe"];

/// Closes the panels Explorer leaves behind. Without it nobody hides them, and one that was about to open
/// stays above everything, invisible and taking every click. Windows starts them again when it needs them.
pub fn close_panels() {
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Handle) else { return };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list.0, &mut entry).is_ok();
        while more {
            let name = from_wide(&entry.szExeFile);
            if PANELS.iter().any(|p| p.eq_ignore_ascii_case(&name)) {
                let pid = entry.th32ProcessID;
                let ended = OpenProcess(PROCESS_TERMINATE, false, pid).map(Handle).and_then(|p| TerminateProcess(p.0, 0));
                log!("closed {name} {pid}, left by explorer{}", ended.err().map(|e| format!(": {e}")).unwrap_or_default());
            }
            more = Process32NextW(list.0, &mut entry).is_ok();
        }
    }
}

/// Starts Explorer. It becomes the shell because no shell window is registered at this point.
pub fn start_explorer() -> bool {
    match process::spawn(&process::windows_explorer(), "") {
        Ok(pid) => {
            log!("explorer {pid} started");
            true
        }
        Err(e) => {
            log!("start explorer: {e}");
            false
        }
    }
}

fn user32_window_call(name: PCSTR, hwnd: HWND) -> bool {
    unsafe {
        let Some(call) = GetModuleHandleW(w!("user32.dll")).ok().and_then(|m| GetProcAddress(m, name)) else {
            return false;
        };
        let call: unsafe extern "system" fn(HWND) -> BOOL = std::mem::transmute(call);
        call(hwnd).as_bool()
    }
}

/// Registers `hwnd` as the shell window. While it exists and has the class `Progman`, any new explorer.exe
/// opens as a plain folder window instead of taking over the desktop. Destroying the window undoes this.
pub fn set_shell_window(hwnd: HWND) -> bool {
    (unsafe { GetShellWindow() } == hwnd) || user32_window_call(s!("SetShellWindow"), hwnd)
}

/// Receives the Windows key and Ctrl+Esc.
///
/// On Windows 10 this replaces the shell window instead, and leaves this one as it was. There the shell hook says
/// the same.
pub fn set_taskman_window(hwnd: HWND) -> bool {
    windows_build() >= 22000 && user32_window_call(s!("SetTaskmanWindow"), hwnd)
}

/// Starts a second copy of this executable that restores Explorer if this one dies unexpectedly.
///
/// One guard watches for as long as this process lives, however many times the user switches.
pub fn start_guard() -> Result<(), String> {
    static GUARD: Mutex<Option<u32>> = Mutex::new(None);
    let mut guard = GUARD.lock().unwrap();
    if guard.is_some_and(|pid| process_path(pid) == std::env::current_exe().ok()) {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let pid = process::spawn(&exe, &format!("--guard {}", std::process::id())).map_err(|e| format!("guard: {e}"))?;
    *guard = Some(pid);
    Ok(())
}

/// Closes a running instance that started before this executable was built, so that an update takes effect.
pub fn replace_older_instance() {
    let Some(pid) = ipc::find(ipc::DESKTOP_CLASS).map(window_pid) else { return };
    let built = std::env::current_exe().and_then(|p| p.metadata()).and_then(|m| m.modified());
    let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    let (Ok(built), Ok(process)) = (built, unsafe { OpenProcess(access, false, pid) }.map(Handle)) else { return };
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    if unsafe { GetProcessTimes(process.0, created, exited, kernel, user) }.is_err() {
        return;
    }
    // Both as 100-nanosecond ticks since 1601.
    let started = (times[0].dwHighDateTime as u64) << 32 | times[0].dwLowDateTime as u64;
    let built = built.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000);
    if started < built {
        log!("replacing older instance {pid}");
        // One that knows how leaves the desktop to this one directly. The others go through Explorer.
        ipc::send(ipc::DESKTOP_CLASS, Command::HandOver);
        if unsafe { WaitForSingleObject(process.0, 2_500) } != WAIT_OBJECT_0 {
            ipc::send(ipc::DESKTOP_CLASS, Command::Quit);
            unsafe { WaitForSingleObject(process.0, 20_000) };
        }
        // Its other components would take the new ones for copies of themselves.
        let deadline = Instant::now() + Duration::from_secs(2);
        let closing = || [ipc::DOCK_CLASS, ipc::SEARCH_CLASS, ipc::SPACES_CLASS].into_iter().any(|c| ipc::find(c).is_some());
        while closing() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Notes down a crash, and says whether there have been few enough lately to insist.
fn may_try_again() -> bool {
    let file = log::data_dir().join("crashes.txt");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let recent = recent_crashes(&text, now);
    let lines: Vec<String> = recent.iter().chain([&now]).map(u64::to_string).collect();
    let _ = std::fs::write(&file, lines.join("\n"));
    recent.len() < 2
}

/// The crashes of the last five minutes.
fn recent_crashes(text: &str, now: u64) -> Vec<u64> {
    text.lines().filter_map(|l| l.trim().parse().ok()).filter(|t| now.saturating_sub(*t) < 300).collect()
}

/// Body of the guard process.
pub fn guard(pid: u32) {
    unsafe {
        let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        let mut code = u32::MAX;
        if let Ok(process) = OpenProcess(access | PROCESS_TERMINATE, false, pid).map(Handle) {
            // Without any desktop there is nothing on screen, and nobody would know what to do.
            const PATIENCE: u32 = 90_000;
            let nobody = || GetShellWindow().is_invalid() && explorer_shell().is_none();
            if WaitForSingleObject(process.0, PATIENCE) != WAIT_OBJECT_0 && nobody() {
                log!("guard: desktop {pid} is still not there, restoring explorer");
                let _ = TerminateProcess(process.0, DESKTOP_LEFT);
                integration::step_back();
                start_explorer();
                return;
            }
            // The desktop looks after the others, and this one after the desktop.
            let mut stuck = 0;
            while WaitForSingleObject(process.0, 5_000) != WAIT_OBJECT_0 {
                let desktop = ipc::find(ipc::DESKTOP_CLASS).filter(|h| window_pid(*h) == pid);
                stuck = if desktop.is_some_and(reports::is_stuck) { stuck + 1 } else { 0 };
                if stuck == 2 {
                    log!("guard: desktop {pid} does not answer");
                    reports::hang(pid);
                }
            }
            let _ = GetExitCodeProcess(process.0, &mut code);
        }
        let ending = GetSystemMetrics(SM_SHUTTINGDOWN) != 0;
        if code == 0 || code == DESKTOP_LEFT || ending {
            return;
        }
        reports::ended("velora-desktop", pid, code);
        // Somebody else may already have brought Explorer; a new Velora takes its place again.
        if may_try_again() && std::env::current_exe().is_ok_and(|exe| process::spawn(&exe, "").is_ok()) {
            log!("guard: desktop {pid} died with {code:#x}, starting it again");
        } else if explorer_shell().is_none() {
            log!("guard: desktop {pid} died with {code:#x}, restoring explorer");
            integration::step_back();
            // The windows of the other spaces, which nobody else knows how to find.
            ipc::send(ipc::SPACES_CLASS, Command::Quit);
            std::thread::sleep(Duration::from_millis(400));
            if let Some(spaces) = process::component(process::SPACES) {
                let _ = process::spawn(&spaces, "--rescue");
            }
            start_explorer();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::recent_crashes;

    #[test]
    fn only_crashes_close_together_count() {
        assert_eq!(recent_crashes("100\n750\nx\n900\n", 1000), [750, 900]);
        assert!(recent_crashes("", 1000).is_empty());
    }
}
