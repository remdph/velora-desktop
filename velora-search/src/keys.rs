//! Win+Space, or what the user prefers, from anywhere.
//!
//! Windows gives Win+Space to the keyboard language switcher when there is more than one layout, and then it cannot
//! be registered. In that case it is caught on its way there.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use velora_core::ipc::{self, SearchMode};
use velora_core::log;
use velora_core::shortcuts::{self, Chord};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static TARGET: AtomicIsize = AtomicIsize::new(0);
/// The space bar is down as part of the shortcut, so what is left of that press is ours too.
static HELD: AtomicBool = AtomicBool::new(false);

fn ask() {
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    let mode = WPARAM(SearchMode::Everything as usize);
    let _ = unsafe { PostMessageW(Some(target), ipc::search_message(), mode, LPARAM(0)) };
}

/// The thread that listens, to tell it that the keys are others.
static LISTENER: AtomicU32 = AtomicU32::new(0);
const RENEW: u32 = WM_APP;

/// Takes the keys that the user has now.
pub fn renew() {
    let thread = LISTENER.load(Ordering::Relaxed);
    if thread != 0 {
        let _ = unsafe { PostThreadMessageW(thread, RENEW, WPARAM(0), LPARAM(0)) };
    }
}

/// Listens on a thread of its own: Windows waits for the answer to every key press.
pub fn listen(target: HWND) {
    const ROOM: i32 = 8;
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    std::thread::spawn(|| unsafe {
        LISTENER.store(GetCurrentThreadId(), Ordering::Relaxed);
        let mut caught: Option<HHOOK> = None;
        // Another program of Velora may be about to let go of some.
        let mut tries = 0;
        let mut take = |tries: &mut u32| {
            (1..=ROOM).for_each(|id| drop(UnregisterHotKey(None, id)));
            caught.take().map(|hook| UnhookWindowsHookEx(hook));
            for (id, chord) in (1..=ROOM).zip(shortcuts::chords("general_search")) {
                if shortcuts::register(None, id, chord, false) {
                    log!("{} registered", chord.written(false));
                } else if chord == Chord::new(shortcuts::WIN, VK_SPACE) {
                    log!("Win+Space caught before the language switcher");
                    caught = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0).inspect_err(|e| log!("Win+Space: {e}")).ok();
                } else if *tries < 3 {
                    *tries += 1;
                    SetTimer(None, 0, 400, None);
                }
            }
        };
        take(&mut tries);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            match msg.message {
                WM_HOTKEY => ask(),
                RENEW => {
                    tries = 0;
                    take(&mut tries);
                }
                WM_TIMER => {
                    let _ = KillTimer(None, msg.wParam.0);
                    take(&mut tries);
                }
                _ => {}
            }
        }
    });
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let pass = || CallNextHookEx(None, code, w, l);
        if code != HC_ACTION as i32 {
            return pass();
        }
        let key = &*(l.0 as *const KBDLLHOOKSTRUCT);
        if key.vkCode != VK_SPACE.0 as u32 {
            return pass();
        }
        if matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP) {
            return if HELD.swap(false, Ordering::Relaxed) { LRESULT(1) } else { pass() };
        }
        let down = |key: VIRTUAL_KEY| GetAsyncKeyState(key.0 as i32) < 0;
        let others = down(VK_CONTROL) || down(VK_MENU) || down(VK_SHIFT);
        if !HELD.load(Ordering::Relaxed) && (others || !(down(VK_LWIN) || down(VK_RWIN))) {
            return pass();
        }
        if !HELD.swap(true, Ordering::Relaxed) {
            // Windows did not see the space, and would take the Windows key for a press on its own. A key
            // that means nothing tells it otherwise.
            const NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
            let press = |flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: NOTHING, dwFlags: flags, ..Default::default() } },
            };
            SendInput(&[press(KEYBD_EVENT_FLAGS(0)), press(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
            ask();
        }
        LRESULT(1)
    }
}
