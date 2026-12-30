//! Velora Terminal: a modern terminal, with PowerShell that looks and feels like Linux.

#![windows_subsystem = "windows"]

mod actions;
mod boxes;
mod early;
mod keys;
mod links;
mod marks;
mod paint;
mod panes;
mod pty;
mod session;
mod shell;
mod window;

use velora_core::{log, process};
use windows::Win32::System::Ole::OleInitialize;

fn main() {
    log::init("terminal");
    // It has its own table: what is not a shortcut goes to the shell.
    velora_core::shortcuts::keep(&velora_core::config::Config::load().shortcuts);
    if velora_keyboard::layer::is_helper() {
        return;
    }
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) } {
        return log!("OleInitialize: {e}");
    }
    // `[folder]`, and `--shell <name>` to begin with another one.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shell = args.iter().position(|a| a == "--shell").and_then(|i| args.get(i + 1));
    let folder = args.iter().find(|a| !a.starts_with("--") && Some(*a) != shell);
    let _window = match window::Window::open(folder.map(String::as_str), shell.map(String::as_str)) {
        Ok(window) => window,
        Err(e) => return log!("start: {e}"),
    };
    velora_keyboard::layer::serve_administrator();
    velora_core::win::run_message_loop();
    // The threads that read the consoles would wait for each other.
    velora_core::win::end();
}
