//! Velora Capture: pictures of the screen to write on, and videos of it.

#![windows_subsystem = "windows"]

mod draw;
mod editor;
mod glass;
mod grab;
mod host;
mod image;
mod live;
mod marks;
mod notice;
mod overlay;
mod pin;
mod store;

use velora_core::ipc::{self, CAPTURE_CLASS, CaptureOrder, Command};
use velora_core::{log, process};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

fn main() {
    log::init("capture");
    velora_core::shortcuts::serve("editor");
    let first = std::env::args().nth(1).unwrap_or_default();
    if first == "--quit" {
        ipc::send(CAPTURE_CLASS, Command::Quit);
        return;
    }
    // Opened as an application, it lets the user choose.
    let order = CaptureOrder::from_argument(&first).unwrap_or(CaptureOrder::Area);
    if ipc::find(CAPTURE_CLASS).is_some() {
        process::ask_capture(order);
        return;
    }
    if order == CaptureOrder::Stop {
        return;
    }
    if order != CaptureOrder::Later {
        grab::look_now();
    }
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if let Err(e) = host::start(order) {
        return log!("start: {e}");
    }
    velora_core::win::run_message_loop();
    velora_core::win::end();
}
