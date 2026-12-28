//! Velora installer. It shows a bar, and nothing else unless something goes wrong.

#![windows_subsystem = "windows"]

mod install;
mod payload;
mod window;

use install::Options;
use std::path::{Path, PathBuf};
use velora_core::i18n::tr;
use velora_core::log;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

/// Windows 10 version 2004. The later ones of Windows 10 are the same underneath.
const OLDEST_WINDOWS: u32 = 19041;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(PathBuf::from);
    if let (Some("--pack"), Some(programs), Some(output)) = (args.first().map(String::as_str), args.get(1), args.get(2)) {
        if let Err(e) = payload::pack(Path::new(programs), Path::new(output)) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    log::init("setup");
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };

    if args.first().is_some_and(|a| a == "--uninstall") {
        let own = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_owned()));
        let Some(folder) = value("--uninstall").or(own) else { return };
        // A program cannot delete itself, so a copy does the work.
        if install::continue_outside(&folder) {
            return;
        }
        window::run(tr("Velora could not be removed", "No se pudo quitar Velora"), true, move |progress| {
            install::uninstall(&folder, progress)
        });
        install::forget_this_copy();
        velora_core::win::end();
    }

    // Lives as long as the program.
    let _only = unsafe { CreateMutexW(None, false, w!("Velora.Setup")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }
    let failed = tr("Velora could not be installed", "No se pudo instalar Velora");
    if velora_core::win::windows_build() < OLDEST_WINDOWS {
        let needed = tr("Velora needs Windows 11, or an up to date Windows 10.", "Velora necesita Windows 11, o Windows 10 actualizado.");
        return window::tell(failed, needed);
    }
    let options = Options {
        folder: value("--folder").unwrap_or_else(install::default_folder),
        start: !args.iter().any(|a| a == "--no-start"),
    };
    window::run(failed, false, move |progress| install::install(&options, progress));
    velora_core::win::end();
}
