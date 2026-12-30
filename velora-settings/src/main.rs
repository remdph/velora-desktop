//! Velora Settings: themes and options of every component.

#![windows_subsystem = "windows"]

mod easy;
mod intro;
mod pages;
mod recorder;
mod pc;
mod picker;
mod reports;
mod rows;
mod system;
mod window;

use velora_core::reports as failures;
use velora_core::{ipc, log, process};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SW_RESTORE, SendMessageTimeoutW, SetForegroundWindow, ShowWindowAsync, WM_COPYDATA};

fn main() {
    log::init("settings");
    velora_core::shortcuts::serve("settings");
    if std::env::args().nth(1).as_deref() == Some(system::helper::FLAG) {
        return system::helper::serve(std::env::args().skip(2));
    }
    if let Some(how) = std::env::args().nth(1).filter(|a| [failures::FAULT, failures::HANG, failures::ASK].contains(&a.as_str())) {
        let number = |i: usize| std::env::args().nth(i).and_then(|a| a.parse::<u64>().ok()).unwrap_or_default();
        let (first, second, third) = (number(2), number(3), number(4));
        let new = match how.as_str() {
            failures::FAULT => failures::look_at_fault(first as u32, second as u32, third),
            failures::HANG => failures::look_at_hang(first as u32),
            _ => true,
        };
        if new {
            reports::run();
        }
        velora_core::win::end();
    }
    // What a report says, with the names and the lines of each place: `--explain <report> <folder of symbols>`.
    #[cfg(debug_assertions)]
    if std::env::args().nth(1).as_deref() == Some("--explain") {
        let argument = |i: usize| std::path::PathBuf::from(std::env::args().nth(i).unwrap_or_default());
        let text = std::fs::read_to_string(argument(2)).unwrap_or_default();
        let Ok(report) = serde_json::from_str::<failures::Report>(&text) else { return println!("not a report") };
        println!("{} {}: {} {}", report.component, report.version, report.what, report.place);
        return failures::explain(&report, &argument(3)).iter().for_each(|line| println!("  {line}"));
    }
    #[cfg(debug_assertions)]
    if std::env::args().nth(1).as_deref() == Some("--try") {
        return system::try_out(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some(process::INTRODUCTION) {
        if let Some(open) = ipc::find(intro::CLASS) {
            let _ = unsafe { SetForegroundWindow(open) };
            return;
        }
        process::adopt_user_environment();
        // For the icons of the applications.
        let _ = unsafe { OleInitialize(None) };
        intro::run();
        velora_core::win::end();
    }
    let wanted = std::env::args().skip(1).find(|a| !a.starts_with("--"));
    let page = wanted.as_ref().and_then(|name| pages::PAGES.iter().position(|p| p.name == *name));
    let target = std::env::args().find_map(|a| a.strip_prefix(process::AT).map(str::to_owned)).unwrap_or_default();
    if let Some(hwnd) = ipc::find(window::CLASS) {
        // One window is enough; bring it forward.
        unsafe {
            if let Some(page) = page {
                let text: Vec<u16> = format!("{}\0{target}", pages::PAGES[page].name).encode_utf16().collect();
                let data = COPYDATASTRUCT { dwData: window::SHOW, cbData: text.len() as u32 * 2, lpData: text.as_ptr() as *mut _ };
                SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&raw const data as isize), SMTO_ABORTIFHUNG, 2000, None);
            }
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) } {
        return log!("OleInitialize: {e}");
    }
    let window = match window::Window::open(page.unwrap_or(0)) {
        Ok(window) => window,
        Err(e) => return log!("start: {e}"),
    };
    if let Some(page) = page {
        window.show_target(page, &target);
    }
    velora_core::win::run_message_loop();
    drop(window);
    velora_core::win::end();
}
