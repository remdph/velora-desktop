//! Velora installer. It shows a bar, and nothing else unless something goes wrong.

#![windows_subsystem = "windows"]
// This is the last version, and it only leads to the next one. What put Velora in place has nothing to do any more.
#![allow(dead_code)]

mod install;
mod moves;
mod payload;
mod release;

use install::Options;
use std::path::{Path, PathBuf};
use velora_core::i18n::tr;
use velora_core::log;
use velora_core::progress::{self, Bar};
use velora_core::releases;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

/// Windows 10 version 2004. The later ones of Windows 10 are the same underneath.
const OLDEST_WINDOWS: u32 = 19041;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let prepared = match words[..] {
        ["--gather", folder, store, programs, version] => Some(release::gather(Path::new(folder), Path::new(store), Path::new(programs), version)),
        ["--publish", folder, store, programs, out, version] => Some(release::publish(Path::new(folder), Path::new(store), Path::new(programs), Path::new(out), version)),
        ["--last", setup, out, version] => Some(release::last(Path::new(setup), Path::new(out), version)),
        ["--lead", out, version] => Some(release::lead(Path::new(out), version)),
        ["--mark", folder, version] => Some(release::mark(Path::new(folder), version)),
        _ => None,
    };
    if let Some(prepared) = prepared {
        if let Err(e) = prepared {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    log::init("setup");
    velora_core::i18n::bring(include!(concat!(env!("OUT_DIR"), "/languages.rs")));
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };

    if args.first().is_some_and(|a| a == "--uninstall") {
        let own = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_owned()));
        let Some(folder) = value("--uninstall").or(own) else { return };
        // A program cannot delete itself, so a copy does the work.
        if install::continue_outside(&folder) {
            return;
        }
        let failed = tr("Velora could not be removed", "No se pudo quitar Velora");
        let bar = Bar { class: progress::SETUP, failed, backwards: true, from: 0.0, can_stop: false, plain: false };
        progress::run(bar, move |progress| {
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
        return progress::tell(failed, needed);
    }
    // Who downloaded it did a part, and its bar was there.
    let done = value(releases::AT).and_then(|v| v.to_str()?.parse().ok()).unwrap_or(0.0f32).clamp(0.0, 0.95);
    let options = Options {
        folder: value("--folder").unwrap_or_else(releases::folder),
        from: value(releases::FROM),
        start: !args.iter().any(|a| a == "--no-start"),
    };
    let made = value("--made");
    let bar = Bar { class: progress::SETUP, failed, backwards: false, from: done, can_stop: false, plain: done > 0.0 };
    progress::run(bar, move |progress| moves::to_rustwin(&options, made.clone(), &|at| progress(done + (1.0 - done) * at)));
    velora_core::win::end();
}
