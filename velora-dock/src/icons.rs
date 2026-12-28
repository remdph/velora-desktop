//! Loads application icons and watches the Recycle Bin, off the UI thread.

use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;
use velora_core::gfx::{self, Pixels};
use velora_core::log;
use velora_core::shell::images::{app_icon, named_icon};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const RECYCLE_BIN: &str = "shell:RecycleBinFolder";
/// Id used for the Recycle Bin in [`Loaded`]; applications start at 1.
pub const RECYCLE_ID: u32 = 0;

pub struct Loaded {
    pub id: u32,
    pub pixels: Pixels,
    /// Only meaningful for the Recycle Bin.
    pub empty: bool,
}

pub enum Request {
    App { id: u32, source: String, exe: String, window: isize, size: u32 },
    RecycleBin { size: u32 },
}

pub struct Loader(Sender<Request>);

impl Loader {
    /// Posts `message` to `target` with a `Box<Loaded>` in `lParam`.
    pub fn new(target: HWND, message: u32) -> Self {
        let (tx, rx) = channel();
        let target = target.0 as isize;
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let Ok(wic) = gfx::wic_factory() else { return };
            let post = |loaded: Loaded| unsafe {
                let raw = Box::into_raw(Box::new(loaded));
                if PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(raw as isize)).is_err() {
                    drop(Box::from_raw(raw));
                }
            };
            let mut bin_size = 0;
            let mut bin_empty = None;
            loop {
                let request = match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(request) => Some(request),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                match request {
                    Some(Request::App { id, source, exe, window, size }) => {
                        match app_icon(&wic, &source, &exe, HWND(window as *mut _), size) {
                            Ok(pixels) => post(Loaded { id, pixels, empty: false }),
                            Err(e) => log!("icon for {source}: {e}"),
                        }
                        continue;
                    }
                    Some(Request::RecycleBin { size }) => {
                        bin_size = size;
                        bin_empty = None;
                    }
                    None => {}
                }
                if bin_size > 0 {
                    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
                    let empty = unsafe { SHQueryRecycleBinW(None, &mut info) }.is_err() || info.i64NumItems == 0;
                    if bin_empty != Some(empty) {
                        bin_empty = Some(empty);
                        match named_icon(&wic, RECYCLE_BIN, bin_size) {
                            Ok(pixels) => post(Loaded { id: RECYCLE_ID, pixels, empty }),
                            Err(e) => log!("recycle bin icon: {e}"),
                        }
                    }
                }
            }
        });
        Self(tx)
    }

    pub fn request(&self, request: Request) {
        let _ = self.0.send(request);
    }
}
