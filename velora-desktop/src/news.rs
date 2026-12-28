//! Looks for new versions of Velora from time to time, and puts them in place when nobody is using the computer.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use velora_core::config::Config;
use velora_core::log;
use velora_core::releases::{self, REPOSITORY, Release};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// The version there is and this one is not.
static FOUND: Mutex<Option<String>> = Mutex::new(None);
/// Something is going on that a new version would interrupt.
static BUSY: AtomicBool = AtomicBool::new(false);

const FIRST: Duration = Duration::from_secs(3 * 60);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// Nobody has touched the computer for this long.
const ALONE: Duration = Duration::from_secs(10 * 60);

pub fn found() -> Option<String> {
    FOUND.lock().unwrap().clone()
}

pub fn set_busy(busy: bool) {
    BUSY.store(busy, Ordering::Relaxed);
}

fn quiet_for() -> Duration {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let known = unsafe { GetLastInputInfo(&mut last) }.as_bool();
    // Both turn over every forty-nine days.
    let elapsed = unsafe { GetTickCount() }.wrapping_sub(last.dwTime);
    if known { Duration::from_millis(elapsed as u64) } else { Duration::ZERO }
}

/// Waits a while in steps, because the computer may sleep meanwhile.
fn wait(long: Duration) {
    let until = Instant::now() + long;
    while Instant::now() < until {
        std::thread::sleep(Duration::from_secs(30));
    }
}

/// Starts looking. `message` arrives at `window` when there is something new.
pub fn start(window: HWND, message: u32) {
    if REPOSITORY.is_empty() || cfg!(debug_assertions) {
        return;
    }
    let window = window.0 as isize;
    std::thread::spawn(move || {
        wait(FIRST);
        let mut ready: Option<(Release, PathBuf)> = None;
        let mut looked: Option<Instant> = None;
        loop {
            let mode = Config::load().updates.velora;
            if mode != "off" && looked.is_none_or(|l| l.elapsed() >= EVERY) {
                looked = Some(Instant::now());
                match releases::newer() {
                    Ok(Some(new)) if FOUND.lock().unwrap().as_ref() != Some(&new.version) => {
                        log!("there is a new version, {}", new.version);
                        *FOUND.lock().unwrap() = Some(new.version.clone());
                        let _ = unsafe { PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(0)) };
                        ready = None;
                        if mode == "auto" {
                            match releases::download(&new, |_| {}) {
                                Ok(file) => ready = Some((new, file)),
                                Err(e) => log!("new version: {e}"),
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => log!("new version: {e}"),
                }
            }
            if mode == "auto"
                && quiet_for() >= ALONE
                && !BUSY.load(Ordering::Relaxed)
                && let Some((release, file)) = ready.take()
            {
                log!("installing {}", release.version);
                if let Err(e) = releases::install(&file, &release.version) {
                    log!("new version: {e}");
                }
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}
