//! The Xbox button of a controller.
//!
//! In Windows it opens the game bar, which cannot live without Explorer, and neither can the Xbox application. Here it
//! offers to change to Explorer and open Xbox there. Windows says when the button is pressed: nobody has to be asking
//! the controller.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::Duration;
use velora_core::log;
use velora_core::reg::{self, HKCU};
use windows::Win32::Foundation::{ERROR_SUCCESS, HMODULE, HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HRESULT, IUnknown, Interface, PCSTR, interface, s, w};

/// What to open.
pub const XBOX: &str = "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App";

const GUIDE: u32 = 1;

type Pressed = unsafe extern "system" fn(token: u64, context: *mut c_void, device: *mut c_void, time: u64, now: u32, before: u32);

/// The part of Windows for controllers. Only what is used is described; the rest is there for the order.
#[interface("11be2a7e-4254-445a-9c09-ffc40f006918")]
unsafe trait IGameInput: IUnknown {
    fn now(&self) -> u64;
    fn current(&self) -> HRESULT;
    fn next(&self) -> HRESULT;
    fn previous(&self) -> HRESULT;
    fn temporal(&self) -> HRESULT;
    fn on_reading(&self) -> HRESULT;
    fn on_device(&self) -> HRESULT;
    fn on_button(&self, device: *mut c_void, which: u32, context: *mut c_void, pressed: Pressed, token: *mut u64) -> HRESULT;
    fn on_layout(&self) -> HRESULT;
    fn stop(&self, token: u64);
    fn forget(&self, token: u64, wait: u64) -> bool;
}

/// Who hears about it, and the message.
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicIsize = AtomicIsize::new(0);
/// The thread that listens, and what tells it to stop.
static WORK: Mutex<Option<(Thread, Arc<AtomicBool>)>> = Mutex::new(None);

fn tell() {
    let target = TARGET.load(Relaxed);
    if target != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), MESSAGE.load(Relaxed) as u32, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn pressed(_: u64, _: *mut c_void, _: *mut c_void, _: u64, now: u32, before: u32) {
    if now & GUIDE != 0 && before & GUIDE == 0 {
        tell();
    }
}

fn library(name: windows::core::PCWSTR) -> Option<HMODULE> {
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
}

fn listen() -> Option<(IGameInput, u64)> {
    unsafe {
        let create = GetProcAddress(library(w!("GameInput.dll"))?, s!("GameInputCreate"))?;
        let create: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT = std::mem::transmute(create);
        let mut raw = std::ptr::null_mut();
        create(&mut raw).ok().inspect_err(|e| log!("controllers: {e}")).ok()?;
        // Later versions hand over something else, and answer for this one when asked.
        let input: IGameInput = IUnknown::from_raw(raw).cast().inspect_err(|e| log!("controllers: {e}")).ok()?;
        let mut token = 0;
        input.on_button(std::ptr::null_mut(), GUIDE, std::ptr::null_mut(), pressed, &mut token).ok().inspect_err(|e| log!("controllers: {e}")).ok()?;
        Some((input, token))
    }
}

/// For a Windows without the other: the controller is asked, and only while there is one.
fn ask(stop: &AtomicBool) {
    #[repr(C)]
    #[derive(Default)]
    struct State {
        packet: u32,
        buttons: u16,
        rest: [u8; 10],
        more: u32,
    }
    const BUTTON: u16 = 0x400;
    // The one that knows about this button has a number and no name.
    const NUMBER: usize = 100;
    let Some(read) = library(w!("XInput1_4.dll")).and_then(|l| unsafe { GetProcAddress(l, PCSTR(NUMBER as *const u8)) }) else { return };
    let read: unsafe extern "system" fn(u32, *mut State) -> u32 = unsafe { std::mem::transmute(read) };
    let mut before = false;
    while !stop.load(Relaxed) {
        let (mut any, mut down) = (false, false);
        for i in 0..4 {
            let mut state = State::default();
            if unsafe { read(i, &mut state) } == ERROR_SUCCESS.0 {
                any = true;
                down |= state.buttons & BUTTON != 0;
            }
        }
        if down && !before {
            tell();
        }
        before = down;
        std::thread::park_timeout(Duration::from_millis(if any { 60 } else { 4000 }));
    }
}

/// `message` arrives to the window each time the button is pressed. It listens in a thread of its own: Windows has to start
/// a service for it, and the desktop does not wait.
pub fn start(target: HWND, message: u32) {
    TARGET.store(target.0 as isize, Relaxed);
    MESSAGE.store(message as isize, Relaxed);
    let mut work = WORK.lock().unwrap();
    if work.is_some() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let seen = stop.clone();
    let thread = std::thread::spawn(move || match listen() {
        Some((input, token)) => {
            while !seen.load(Relaxed) {
                std::thread::park();
            }
            unsafe { input.forget(token, 500) };
        }
        None => ask(&seen),
    });
    *work = Some((thread.thread().clone(), stop));
}

pub fn stop() {
    TARGET.store(0, Relaxed);
    if let Some((thread, stop)) = WORK.lock().unwrap().take() {
        stop.store(true, Relaxed);
        thread.unpark();
    }
}

/// Whether the user has told Windows that this button is for something else, such as Steam.
pub fn is_taken() -> bool {
    reg::dword(HKCU, r"Software\Microsoft\GameBar", "UseNexusForGameBarEnabled") == Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "asks the service for controllers"]
    fn windows_says_when_the_button_is_pressed() {
        let (input, token) = listen().expect("this Windows has it");
        assert!(token != 0 && unsafe { input.now() } > 0);
        assert!(unsafe { input.forget(token, 500) });
        // And it can be started and stopped as many times as the user likes.
        for _ in 0..3 {
            start(HWND::default(), 1);
            start(HWND::default(), 1);
            stop();
        }
        assert!(WORK.lock().unwrap().is_none());
    }
}
