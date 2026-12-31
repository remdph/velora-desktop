//! Which application is in front, for the left side of the status bar.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use velora_core::i18n::tr;
use velora_core::win::{class_name, file_description, fullscreen, process_path, window_pid, window_text};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Default, PartialEq)]
pub struct Active {
    /// Invalid when the desktop itself is in front.
    pub hwnd: HWND,
    pub app: String,
    /// Monitor covered by the window, when it is full screen.
    pub fullscreen: Option<RECT>,
}

pub struct Tracker {
    foreground: Cell<HWINEVENTHOOK>,
    window: Cell<HWINEVENTHOOK>,
    current: RefCell<Active>,
    names: RefCell<HashMap<PathBuf, String>>,
}

impl Tracker {
    pub fn new() -> Self {
        Self {
            foreground: Cell::default(),
            window: Cell::default(),
            current: RefCell::default(),
            names: RefCell::default(),
        }
    }

    pub fn start(&self) {
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        self.foreground.set(hook);
        self.update(unsafe { GetForegroundWindow() });
    }

    pub fn stop(&self) {
        for hook in [self.foreground.take(), self.window.take()] {
            if !hook.is_invalid() {
                let _ = unsafe { UnhookWinEvent(hook) };
            }
        }
    }

    pub fn get(&self) -> Active {
        self.current.borrow().clone()
    }

    /// Returns whether anything visible changed.
    pub fn update(&self, hwnd: HWND) -> bool {
        let next = if hwnd.is_invalid() || crate::app::is_desktop(hwnd) {
            Active { app: tr("Desktop", "Escritorio").into(), ..Default::default() }
        } else if window_pid(hwnd) == std::process::id() || class_name(hwnd).starts_with("Velora.") {
            return false; // The bar and its menus never count as the active application.
        } else {
            let title = window_text(hwnd);
            let app = self.app_name(hwnd, &title);
            Active { hwnd, app, fullscreen: fullscreen(hwnd) }
        };
        if self.current.borrow().hwnd != next.hwnd {
            self.watch_window(next.hwnd);
        }
        let changed = *self.current.borrow() != next;
        self.current.replace(next);
        changed
    }

    /// Follows title and position changes of the active program only; a global hook would fire on every mouse move.
    fn watch_window(&self, hwnd: HWND) {
        let old = self.window.take();
        if !old.is_invalid() {
            let _ = unsafe { UnhookWinEvent(old) };
        }
        if !hwnd.is_invalid() {
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_NAMECHANGE,
                    None,
                    Some(on_event),
                    window_pid(hwnd),
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            self.window.set(hook);
        }
    }

    fn app_name(&self, hwnd: HWND, title: &str) -> String {
        let Some(path) = process_path(window_pid(hwnd)) else { return title.to_owned() };
        // Store apps share one host process, so only the title identifies them.
        if path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("ApplicationFrameHost.exe")) {
            return title.to_owned();
        }
        if let Some(own) = velora_core::components::of_program(&path) {
            return own.title().to_owned();
        }
        if let Some(name) = self.names.borrow().get(&path) {
            return name.clone();
        }
        let name = file_description(&path)
            .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        self.names.borrow_mut().insert(path, name.clone());
        name
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && hwnd == unsafe { GetForegroundWindow() } {
        crate::app::active_window_event(hwnd);
    }
}
