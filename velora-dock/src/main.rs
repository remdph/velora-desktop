//! Velora Dock: a floating dock that behaves like the one in macOS and looks like the Windows 11 taskbar.

#![windows_subsystem = "windows"]

mod apps;
mod dock;
mod drop;
mod icons;
mod peek;
mod stack;

use velora_core::ipc::{self, Command, DOCK_CLASS};
use velora_core::{log, process};
use windows::Win32::System::Ole::OleInitialize;

fn main() {
    log::init("dock");
    if std::env::args().any(|a| a == "--quit") {
        ipc::send(DOCK_CLASS, Command::Quit);
        return;
    }
    if ipc::find(DOCK_CLASS).is_some() {
        return; // Already running.
    }
    process::adopt_user_environment();
    // Started by Velora Desktop, the dock ends together with it.
    let attached = std::env::args().any(|a| a == "--attached");
    let started = unsafe { OleInitialize(None) }.and_then(|()| dock::Dock::start(attached));
    let dock = match started {
        Ok(dock) => dock,
        Err(e) => return log!("start: {e}"),
    };
    velora_core::win::run_message_loop();
    drop(dock);
    velora_core::win::end();
}
