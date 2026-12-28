//! Win+Space, from anywhere.
//!
//! Windows gives it to the keyboard language switcher when there is more than one layout, and then it cannot
//! be registered. In that case it is caught on its way there.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use velora_core::ipc::{self, SearchMode};
use velora_core::log;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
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

/// Listens on a thread of its own: Windows waits for the answer to every key press.
pub fn listen(target: HWND) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    std::thread::spawn(|| unsafe {
        let registered = RegisterHotKey(None, 1, MOD_WIN | MOD_NOREPEAT, VK_SPACE.0 as u32).is_ok();
        if !registered && let Err(e) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) {
            return log!("Win+Space: {e}");
        }
        log!("Win+Space {}", if registered { "registered" } else { "caught before the language switcher" });
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_HOTKEY {
                ask();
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
