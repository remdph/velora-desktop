//! Velora Files: a file explorer that does not need explorer.exe.

#![windows_subsystem = "windows"]

mod bar;
mod explorer;
mod images;
mod layout;
mod model;
mod paint;
mod pins;
mod settings;
mod tab;
mod window;

use model::{HOME, Location};
use velora_core::shell::{self, Pidl};
use velora_core::{integration, log, process};
use windows::Win32::System::Ole::OleInitialize;

/// Reads `[folder]`, `--select <item>` or `--home`. Returns where to start and what to select there.
fn start(args: &[String]) -> (Location, Vec<String>) {
    let parse = |name: &str| {
        // Relative paths depend on where the program was started.
        let path = std::path::Path::new(name);
        let full = if path.exists() { std::path::absolute(path).ok() } else { None };
        let name = full.map_or(name.to_owned(), |p| p.to_string_lossy().into_owned());
        Pidl::parse(&name).inspect_err(|e| log!("{name}: {e}")).ok()
    };
    let select = args.iter().position(|a| a == "--select").and_then(|i| args.get(i + 1));
    if let Some(pidl) = select.and_then(|name| parse(name))
        && let Some(parent) = pidl.parent()
    {
        return (Location::Folder(parent), vec![pidl.parsing_name(), pidl.display_name()]);
    }
    let name = args.iter().find(|a| !a.starts_with("--")).filter(|a| *a != HOME);
    match name.and_then(|n| parse(n)) {
        Some(pidl) => match (shell::as_folder(&pidl), pidl.parent()) {
            (Some(folder), _) => (Location::Folder(folder), Vec::new()),
            // A file: show it in its folder.
            (None, Some(parent)) => (Location::Folder(parent), vec![pidl.parsing_name(), pidl.display_name()]),
            _ => (Location::Home, Vec::new()),
        },
        None => (model::start_page(), Vec::new()),
    }
}

fn main() {
    log::init("files");
    velora_core::shortcuts::serve("files");
    if velora_keyboard::layer::is_helper() {
        return;
    }
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) } {
        return log!("OleInitialize: {e}");
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // For scripts, and for undoing it without Velora Settings.
    let registration = args.iter().find_map(|a| match a.as_str() {
        "--register" => Some(true),
        "--unregister" => Some(false),
        _ => None,
    });
    if let Some(on) = registration {
        if let Err(e) = integration::set_default_explorer(on) {
            log!("default explorer: {e}");
        }
        return;
    }
    let (location, reveal) = start(&args);
    // Somebody who opens Velora Files on purpose gets it, whatever is in front.
    if let (Location::Folder(folder), true) = (&location, args.iter().any(|a| a == integration::BY_DEFAULT))
        && explorer::navigate_in_place(folder)
    {
        return;
    }
    let _files = match window::Files::open(location, reveal) {
        Ok(files) => files,
        Err(e) => return log!("start: {e}"),
    };
    velora_keyboard::layer::serve_administrator();
    velora_core::win::run_message_loop();
    velora_core::win::end();
}
