//! Velora Desktop: the shell host. Draws the desktop and the status bar, and switches between Velora and
//! Windows Explorer.

#![windows_subsystem = "windows"]

mod active;
mod alt_tab;
mod app;
mod aside;
mod audio;
mod bar;
mod battery;
mod bluetooth;
mod calendar;
mod desktop;
mod gamepad;
mod input;
mod items;
mod network;
mod ground;
mod news;
mod banners;
mod notices;
mod panel;
mod place;
mod popup;
mod recent;
mod startup;
mod status;
mod switcher;
mod sysmenu;
mod takeover;
mod terms;
mod tray;
mod watch;
mod world;

use velora_core::backdrop::Monitor;
use velora_core::ipc::{self, Command, DESKTOP_CLASS};
use velora_core::{log, process};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;

/// Dispatches queued messages without blocking.
pub fn pump_pending() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                return;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn fail(message: &str) {
    log!("{message}");
    unsafe { MessageBoxW(None, &HSTRING::from(message), &HSTRING::from("Velora Desktop"), MB_ICONERROR) };
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(String::as_str);
    if first == Some("--guard") {
        log::init("desktop");
        if let Some(pid) = args.get(1).and_then(|p| p.parse().ok()) {
            takeover::guard(pid);
        }
        return;
    }
    // To look at them on a computer in use.
    #[cfg(debug_assertions)]
    if first == Some("--terms") {
        log::init("desktop-preview");
        return println!("accepted: {}", terms::ask() == terms::Answer::Accepted);
    }
    let preview = first == Some("--preview");
    let command = match first {
        None => Some(Command::UseVelora),
        Some("--velora") => Some(Command::UseVelora),
        Some("--explorer") => Some(Command::UseExplorer),
        Some("--toggle") => Some(Command::Toggle),
        Some("--quit") => Some(Command::Quit),
        Some("--preview") => None,
        Some(other) => {
            let usage = "velora-desktop [--velora | --explorer | --toggle | --quit | --preview]";
            return fail(&format!("Unknown option {other}\n\n{usage}"));
        }
    };
    log::init(if preview { "desktop-preview" } else { "desktop" });
    velora_core::shortcuts::serve("desktop");
    if first.is_none() {
        takeover::replace_older_instance();
    }
    if let Some(command) = command {
        if ipc::send(DESKTOP_CLASS, command) {
            return; // Already running.
        }
        if matches!(command, Command::UseExplorer | Command::Quit) {
            // Also works as a rescue command when no shell is running at all.
            if takeover::explorer_shell().is_none() {
                takeover::start_explorer();
            }
            return;
        }
    }
    process::adopt_user_environment();
    if !preview && !terms::are_accepted() {
        // Until then nothing changes: they are read over the desktop of Windows, which may not be there yet.
        if takeover::explorer_shell().is_none() {
            takeover::start_explorer();
        }
        match terms::ask() {
            terms::Answer::Accepted => {}
            terms::Answer::Elsewhere => return,
            terms::Answer::Refused => {
                log!("the terms of use were not accepted");
                velora_core::integration::step_back();
                velora_core::win::end_with(velora_core::win::DESKTOP_LEFT);
            }
        }
    }
    let alone = !preview && takeover::explorer_shell().is_none();
    if alone {
        // Windows opened it as the desktop. If it does not manage, someone has to bring Explorer.
        if let Err(e) = takeover::start_guard() {
            log!("{e}");
        }
        // What it opens starts where it is, and Windows opens it in a folder of its own.
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let _ = std::env::set_current_dir(home);
        }
    }
    if let Err(e) = unsafe { OleInitialize(None) } {
        return fail(&format!("OleInitialize: {e}"));
    }
    let monitor = preview.then_some(Monitor {
        rect: RECT { left: 100, top: 100, right: 100 + 1920, bottom: 100 + 1200 },
        scale: 1.5,
        primary: true,
    });
    if let Err(e) = app::start(monitor, alone) {
        if alone && takeover::explorer_shell().is_none() {
            velora_core::integration::step_back();
            takeover::start_explorer();
        }
        fail(&e);
        // Not a plain return: the guard would take a crash on the way out for one of the desktop.
        velora_core::win::end_with(velora_core::win::DESKTOP_LEFT);
    }
    velora_core::win::run_message_loop();
    velora_core::win::end_with(velora_core::win::DESKTOP_LEFT);
}
