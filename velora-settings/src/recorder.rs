//! Waits for the user to press the new keys of a shortcut.
//!
//! Meanwhile no key does anything else, in any program: otherwise `Win+E` would open a window, and with the shortcuts of
//! macOS `Cmd+Q` would close this one. Keys are taken where they come from, while the layer that changes them rests, and
//! what they stand for is worked out here.

use std::cell::{Cell, RefCell};
use velora_core::log;
use velora_core::shortcuts::{ALT, CTRL, Chord, SHIFT, WIN};
use velora_keyboard::router::{Habits, stands_for};
use velora_keyboard::{devices, remote};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What `wParam` has in the message. `lParam`: what is held, and above it the key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heard {
    /// What is held has changed.
    Held(u8),
    Chord(Chord),
    /// Escape on its own leaves things as they were.
    Nothing,
    /// Every key is up again.
    Over,
}

impl Heard {
    fn send(self, to: HWND, message: u32) {
        let (what, mods, key) = match self {
            Self::Held(mods) => (0, mods, 0),
            Self::Chord(c) => (1, c.mods, c.key),
            Self::Nothing => (2, 0, 0),
            Self::Over => (3, 0, 0),
        };
        let _ = unsafe { PostMessageW(Some(to), message, WPARAM(what), LPARAM(mods as isize | (key as isize) << 16)) };
    }

    pub fn read(w: WPARAM, l: LPARAM) -> Self {
        let mods = l.0 as u8;
        match w.0 {
            0 => Self::Held(mods),
            1 => Self::Chord(Chord { mods, key: (l.0 >> 16) as u16 }),
            2 => Self::Nothing,
            _ => Self::Over,
        }
    }
}

/// How the keys are read.
#[derive(Clone, Copy, Default)]
struct Reading {
    keyboard: Habits,
    /// The shortcut is one of those of macOS, so Cmd is Cmd and not Ctrl.
    for_mac: bool,
}

impl Reading {
    /// What a key adds to the others, if it is one of those that are held.
    fn bit(self, key: u16) -> Option<u8> {
        let Habits { swap, mac, served } = self.keyboard;
        let key = if served { stands_for(swap, mac, key) } else { key };
        Some(match VIRTUAL_KEY(key) {
            VK_LCONTROL | VK_RCONTROL | VK_CONTROL => CTRL,
            VK_LSHIFT | VK_RSHIFT | VK_SHIFT => SHIFT,
            VK_LMENU | VK_RMENU | VK_MENU => ALT,
            // For the programs, Cmd is Ctrl.
            VK_LWIN | VK_RWIN if served && mac && !self.for_mac => CTRL,
            VK_LWIN | VK_RWIN => WIN,
            _ => return None,
        })
    }

    fn held(self, down: &[u16]) -> u8 {
        down.iter().filter_map(|k| self.bit(*k)).fold(0, |all, one| all | one)
    }
}

thread_local! {
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    static TARGET: Cell<(isize, u32)> = const { Cell::new((0, 0)) };
    static READING: Cell<Reading> = Cell::default();
    static DOWN: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
    /// There is an answer, and only the end of the press is missing.
    static DONE: Cell<bool> = const { Cell::new(false) };
}

/// Begins to listen, and tells `hwnd` with `message`.
pub fn start(hwnd: HWND, message: u32, for_mac: bool) {
    stop();
    TARGET.set((hwnd.0 as isize, message));
    READING.set(Reading { keyboard: remote::rest(), for_mac });
    devices::ignore();
    match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) } {
        Ok(hook) => HOOK.set(Some(hook)),
        Err(e) => {
            log!("keys of a shortcut: {e}");
            remote::wake();
            devices::listen(hwnd);
        }
    }
}

pub fn stop() {
    if let Some(hook) = HOOK.take() {
        let _ = unsafe { UnhookWindowsHookEx(hook) };
        remote::wake();
        devices::listen(HWND(TARGET.get().0 as *mut _));
    }
    DOWN.take();
    DONE.set(false);
}

/// Asks again about the keyboard: with several, the one being used may be known only after its first key.
pub fn look_again() {
    if HOOK.get().is_some() {
        READING.set(Reading { keyboard: remote::rest(), ..READING.get() });
    }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return unsafe { CallNextHookEx(None, code, w, l) };
    }
    let key = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) }.vkCode as u16;
    let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    let (hwnd, message) = TARGET.get();
    if let Some(heard) = hear(key, down) {
        heard.send(HWND(hwnd as *mut _), message);
    }
    LRESULT(1)
}

fn hear(key: u16, down: bool) -> Option<Heard> {
    /// Keys that mean nothing, which some programs send.
    const EMPTY: [u16; 2] = [0xE8, 0xFF];
    if EMPTY.contains(&key) {
        return None;
    }
    DOWN.with_borrow_mut(|all| {
        let again = down && all.contains(&key);
        all.retain(|k| *k != key);
        if down {
            all.push(key);
        }
        if DONE.get() {
            return all.is_empty().then_some(Heard::Over);
        }
        let reading = READING.get();
        let mods = reading.held(all);
        if reading.bit(key).is_some() {
            return (!again).then_some(Heard::Held(mods));
        }
        if !down || again {
            return None;
        }
        DONE.set(true);
        Some(if key == VK_ESCAPE.0 && mods == 0 { Heard::Nothing } else { Heard::Chord(Chord { mods, key }) })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_keyboard::router::Swap;

    fn press(reading: Reading, keys: &[VIRTUAL_KEY]) -> Option<Heard> {
        DOWN.take();
        DONE.set(false);
        READING.set(reading);
        keys.iter().fold(None, |_, k| hear(k.0, true))
    }

    fn chord(text: &str) -> Option<Heard> {
        Chord::parse(text).map(Heard::Chord)
    }

    #[test]
    fn a_plain_keyboard_says_what_it_has() {
        let plain = Reading::default();
        assert_eq!(press(plain, &[VK_LCONTROL, VK_LSHIFT]), Some(Heard::Held(CTRL | SHIFT)));
        assert_eq!(press(plain, &[VK_LCONTROL, VK_LSHIFT, VK_K]), chord("Ctrl+Shift+K"));
        assert_eq!(press(plain, &[VK_LWIN, VK_E]), chord("Win+E"));
        assert_eq!(press(plain, &[VK_ESCAPE]), Some(Heard::Nothing));
        assert_eq!(press(plain, &[VK_LMENU, VK_ESCAPE]), chord("Alt+Escape"));
    }

    #[test]
    fn it_is_over_when_every_key_is_up() {
        press(Reading::default(), &[VK_LCONTROL, VK_K]);
        // It repeats while it is held.
        assert_eq!((hear(VK_K.0, true), hear(VK_K.0, false)), (None, None));
        assert_eq!(hear(VK_LCONTROL.0, false), Some(Heard::Over));
    }

    #[test]
    fn with_macos_the_key_by_the_space_bar_is_command() {
        let keyboard = Habits { swap: Swap::Both, mac: true, served: true };
        let pc = Reading { keyboard, for_mac: false };
        // For a program, Cmd+T is Ctrl+T.
        assert_eq!(press(pc, &[VK_LMENU, VK_T]), chord("Ctrl+T"));
        assert_eq!(press(pc, &[VK_LWIN, VK_T]), chord("Alt+T"));
        assert_eq!(press(Reading { for_mac: true, ..pc }, &[VK_LMENU, VK_SPACE]), chord("Cmd+Space"));
        let apple = Habits { swap: Swap::None, ..keyboard };
        assert_eq!(press(Reading { keyboard: apple, for_mac: true }, &[VK_LMENU, VK_LWIN, VK_H]), chord("Cmd+Option+H"));
    }
}
