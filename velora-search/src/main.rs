//! Velora Search: one box for applications, files and tasks for AI agents, opened with Win+Space.

#![windows_subsystem = "windows"]

mod apps;
mod calc;
mod files;
mod installed;
mod keys;
mod markdown;
mod page;
mod rank;
mod talk;
mod window;

use velora_core::ipc::{self, Command, SEARCH_CLASS, SearchMode};
use velora_core::{log, process};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Ole::OleInitialize;

fn main() {
    log::init("search");
    velora_core::shortcuts::serve("search");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    if has("--quit") {
        ipc::send(SEARCH_CLASS, Command::Quit);
        return;
    }
    let modes = [
        ("--open", SearchMode::Everything),
        ("--apps", SearchMode::Apps),
        ("--files", SearchMode::Files),
        ("--ai", SearchMode::Ai),
    ];
    let mode = modes.into_iter().find(|(name, _)| has(name)).map(|(_, mode)| mode);
    if ipc::find(SEARCH_CLASS).is_some() {
        // Already running: started again without saying what for, it is to search.
        if !has("--attached") {
            process::open_search(mode.unwrap_or(SearchMode::Everything));
        }
        return;
    }
    process::adopt_user_environment();
    // Started by Velora Desktop, it ends together with it.
    let started = unsafe { OleInitialize(None) }.and_then(|()| window::Window::start(has("--attached")));
    let window = match started {
        Ok(window) => window,
        Err(e) => return log!("start: {e}"),
    };
    if let Some(mode) = mode {
        ipc::post(SEARCH_CLASS, ipc::search_message(), WPARAM(mode as usize), LPARAM(0));
    }
    velora_core::win::run_message_loop();
    drop(window);
    velora_core::win::end();
}
