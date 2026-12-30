//! What a person downloads to have Velora: it brings the last version and leaves the rest to the installer of that version.
//!
//! It is published once and stays the same from then on, so it knows as little as it can. What may change is not here: which
//! files there are is in the list of each version, and how they are put in place is in its `velora-setup.exe`.

#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::time::{Duration, Instant};
use velora_core::i18n::tr;
use velora_core::progress::{self, Bar};
use velora_core::win::Handle;
use velora_core::{log, releases};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{CreateMutexW, GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::w;

/// Windows 10 version 2004. The later ones of Windows 10 are the same underneath.
const OLDEST_WINDOWS: u32 = 19041;
/// How much of the bar is the download. The rest is for the installer.
const SHARE: f32 = 0.7;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    log::init("launcher");
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // Lives as long as the program.
    let _only = unsafe { CreateMutexW(None, false, w!("Velora.Launcher")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }
    let failed = tr("Velora could not be installed", "No se pudo instalar Velora");
    if velora_core::win::windows_build() < OLDEST_WINDOWS {
        let needed = tr("Velora needs Windows 11, or an up to date Windows 10.", "Velora necesita Windows 11, o Windows 10 actualizado.");
        return progress::tell(failed, needed);
    }
    let bar = Bar { class: progress::LAUNCHER, failed, backwards: false, from: 0.0, can_stop: true, plain: true };
    progress::run(bar, move |progress| install(&args, progress));
    velora_core::win::end();
}

fn install(args: &[String], progress: &dyn Fn(f32)) -> Result<(), String> {
    let chosen = args.iter().position(|a| a == "--folder").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let (folder, waiting) = (chosen.unwrap_or_else(releases::folder), releases::waiting());
    progress(0.02);
    let list = releases::latest_list()?;
    log!("the last version is {}", list.version);
    progress(0.05);
    releases::fetch(&list, &folder, &waiting, |done| progress(0.05 + (SHARE - 0.05) * done))?;
    // Everything this one was told is for the installer too, even what it does not know about.
    let more = [releases::AT.to_owned(), SHARE.to_string()].into_iter().chain(args.iter().cloned()).collect::<Vec<_>>();
    let pid = releases::begin(&folder, &waiting, &more)?;
    let _ = unsafe { AllowSetForegroundWindow(pid) };
    hand_over(pid)
}

/// Waits until the bar of the installer is there, which looks the same and is in the same place.
fn hand_over(pid: u32) -> Result<(), String> {
    const PATIENCE: Duration = Duration::from_secs(20);
    let Ok(setup) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map(Handle) else { return Ok(()) };
    let began = Instant::now();
    while began.elapsed() < PATIENCE && !progress::is_shown(progress::SETUP, pid) {
        if unsafe { WaitForSingleObject(setup.0, 20) } == WAIT_OBJECT_0 {
            let mut code = 0;
            let _ = unsafe { GetExitCodeProcess(setup.0, &mut code) };
            log!("the installer closed with {code}");
            let blocked = tr("Something in Windows did not let the installer open.", "Algo en Windows no dejó abrirse al instalador.");
            return if code == 0 { Ok(()) } else { Err(blocked.into()) };
        }
    }
    Ok(())
}
