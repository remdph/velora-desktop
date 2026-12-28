//! Velora Settings: themes and options of every component.

#![windows_subsystem = "windows"]

mod intro;
mod pages;
mod pc;
mod picker;
mod rows;
mod system;
mod window;

use velora_core::{ipc, log, process};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_RESTORE, SetForegroundWindow, ShowWindowAsync};

fn main() {
    log::init("settings");
    if std::env::args().nth(1).as_deref() == Some(system::helper::FLAG) {
        return system::helper::serve(std::env::args().skip(2));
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
    let page = wanted.and_then(|name| pages::PAGES.iter().position(|p| p.name == name));
    if let Some(hwnd) = ipc::find(window::CLASS) {
        // One window is enough; bring it forward.
        unsafe {
            if let Some(page) = page {
                let _ = PostMessageW(Some(hwnd), window::MSG_PAGE, WPARAM(page), LPARAM(0));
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
    velora_core::win::run_message_loop();
    drop(window);
    velora_core::win::end();
}
