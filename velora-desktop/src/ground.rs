//! What is under the icons: the wallpaper, and the room for programs that put one of their own there.
//!
//! Wallpaper Engine, Lively and others like them were made for the desktop of Explorer. They look for its window by
//! name, ask it to make room with a message that was never documented, and put their own window between the wallpaper
//! and the icons. This has the same windows with the same names:
//!
//! ```text
//! Progman                 this one: the wallpaper
//!   SHELLDLL_DefView      the icons, which let see what is under them
//!   (their window)
//!   WorkerW               room, since they ask for it
//! WorkerW                 where they look before Windows 11 24H2: outside, and out of sight
//! ```

use crate::app::{self, Scene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::backdrop::bounds;
use velora_core::gfx::{Bitmap, Canvas, Still, rect};
use velora_core::log;
use velora_core::theme::BLACK;
use velora_core::win::*;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, Result, w};

/// Explorer only accepts that another shell is running when its desktop window has this class. With any other
/// name, starting explorer.exe puts a second desktop and taskbar on top of Velora.
const CLASS: PCWSTR = w!("Progman");
const PREVIEW_CLASS: PCWSTR = w!("Velora.Desktop");
const ROOM_CLASS: PCWSTR = w!("WorkerW");

/// What those programs send to ask for room.
const MAKE_ROOM: u32 = 0x052C;
/// Waits for a window that has just come to end placing itself.
const TIMER_ARRANGE: usize = 1;
/// The first Windows that has the room inside.
const INSIDE_ONLY: u32 = 26100;

pub struct Ground {
    pub hwnd: HWND,
    icons: Cell<HWND>,
    still: RefCell<Option<Still>>,
    /// The wallpapers that are drawn.
    shown: RefCell<Vec<Bitmap>>,
    inside: Cell<HWND>,
    outside: Cell<HWND>,
    hook: Cell<HWINEVENTHOOK>,
    /// The windows of other programs that there were the last time.
    guests: RefCell<Vec<HWND>>,
}

impl Ground {
    pub fn new(scene: &Scene, preview: bool) -> Result<Rc<Self>> {
        let class = if preview { PREVIEW_CLASS } else { CLASS };
        register_class(class, WNDCLASS_STYLES(0), Some(wndproc));
        register_class(ROOM_CLASS, WNDCLASS_STYLES(0), Some(room));
        // The second style also tells those programs how the windows are arranged.
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(class, "Velora Desktop", ex, WS_POPUP, bounds(&scene.monitors), None)?;
        let ground = Rc::new(Self {
            hwnd,
            icons: Cell::default(),
            still: RefCell::default(),
            shown: RefCell::default(),
            inside: Cell::default(),
            outside: Cell::default(),
            hook: Cell::default(),
            guests: RefCell::default(),
        });
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(ground.clone()) as isize) };
        Ok(ground)
    }

    /// Whoever takes the keys and the mouse.
    pub fn set_icons(&self, icons: HWND) {
        self.icons.set(icons);
    }

    pub fn close(&self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }

    /// Releases GPU resources before the device is replaced.
    pub fn detach(&self) {
        self.still.replace(None);
        self.shown.borrow_mut().clear();
    }

    /// Adapts to new monitors or GPU device. Returns its size.
    pub fn attach(&self, scene: &Scene) -> Result<(i32, i32)> {
        self.detach();
        let all = bounds(&scene.monitors);
        let (w, h) = (width(&all), height(&all));
        unsafe {
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(self.hwnd, None, all.left, all.top, w, h, flags);
            for (room, x, y) in [(self.inside.get(), 0, 0), (self.outside.get(), all.left, all.top)] {
                if !room.is_invalid() {
                    let _ = SetWindowPos(room, None, x, y, w, h, flags);
                }
            }
        }
        self.still.replace(Some(Still::new(&scene.gfx, self.hwnd, w as u32, h as u32, false)?));
        self.follow(scene);
        Ok((w, h))
    }

    /// Paints the wallpapers again if they are others. Windows never asks for it: the icons are in front of everything.
    pub fn follow(&self, scene: &Scene) {
        let same = self.shown.borrow().iter().map(Interface::as_raw).eq(scene.wallpapers.iter().map(Interface::as_raw));
        if same {
            return;
        }
        let all = bounds(&scene.monitors);
        let whole = RECT { left: 0, top: 0, right: width(&all), bottom: height(&all) };
        let result = match &*self.still.borrow() {
            Some(still) => still.draw(&whole, |c| self.draw(c, scene)),
            None => return,
        };
        self.shown.replace(scene.wallpapers.clone());
        if let Err(e) = result {
            log!("paint wallpaper: {e}");
            app::app().device_lost();
        }
    }

    fn draw(&self, c: &Canvas, scene: &Scene) -> Result<()> {
        let all = bounds(&scene.monitors);
        c.fill(rect(0.0, 0.0, width(&all) as f32, height(&all) as f32), BLACK);
        for (monitor, wallpaper) in scene.monitors.iter().zip(&scene.wallpapers) {
            c.blit(wallpaper, (monitor.rect.left - all.left) as f32, (monitor.rect.top - all.top) as f32);
        }
        Ok(())
    }

    // Programs with a wallpaper of their own.

    fn make_room(&self) {
        if self.inside.get().is_invalid() {
            let mut r = RECT::default();
            let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
            let size = RECT { left: 0, top: 0, right: width(&r), bottom: height(&r) };
            // It has where to draw for those that only know how to draw in the window they are in.
            match create_window(ROOM_CLASS, "", WS_EX_LAYERED, WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN, size, Some(self.hwnd)) {
                Ok(inside) => unsafe {
                    let _ = SetLayeredWindowAttributes(inside, COLORREF(0), 255, LWA_ALPHA);
                    let _ = SetWindowPos(inside, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    self.inside.set(inside);
                },
                Err(e) => return log!("room for a wallpaper: {e}"),
            }
            if (windows_build() < INSIDE_ONLY || pretends_windows_10())
                && let Ok(outside) = create_window(ROOM_CLASS, "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, r, None)
            {
                self.outside.set(outside);
            }
            // Only for when a window goes into another, which is rare.
            let (event, how) = (EVENT_OBJECT_PARENTCHANGE, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            self.hook.set(unsafe { SetWinEventHook(event, event, None, Some(on_parent_change), 0, 0, how) });
            log!("room for a wallpaper of another program");
        }
        if !self.outside.get().is_invalid() {
            // They take the first one there is behind the desktop.
            let _ = unsafe { SetWindowPos(self.outside.get(), Some(self.hwnd), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
        self.arrange();
    }

    pub fn arrange_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_ARRANGE, 250, None) };
    }

    /// Keeps each window where it goes, whatever order they came in.
    pub fn arrange(&self) {
        let (inside, outside) = (self.inside.get(), self.outside.get());
        if inside.is_invalid() {
            return;
        }
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        unsafe {
            if !outside.is_invalid() {
                for guest in children(outside) {
                    if let Err(e) = SetParent(guest, Some(inside)) {
                        log!("a wallpaper stays out: {e}");
                    }
                }
            }
            let mut guests = children(inside);
            let used = !guests.is_empty();
            let show = if used { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
            if IsWindowVisible(inside).as_bool() != used {
                let _ = SetWindowPos(inside, Some(HWND_BOTTOM), 0, 0, 0, 0, keep | show);
            }
            if GetWindow(self.hwnd, GW_CHILD).is_ok_and(|top| top != self.icons.get()) {
                let _ = SetWindowPos(self.icons.get(), Some(HWND_TOP), 0, 0, 0, 0, keep);
            }
            for guest in children(self.hwnd).into_iter().filter(|h| *h != inside && *h != self.icons.get()) {
                if !self.guests.borrow().contains(&guest) {
                    make_layer(guest);
                }
                guests.push(guest);
            }
            if *self.guests.borrow() != guests {
                log!("windows of other programs under the icons: {}", guests.iter().map(|h| class_name(*h)).collect::<Vec<_>>().join(", "));
                self.guests.replace(guests);
            }
        }
    }
}

/// The desktop has nowhere to draw for the windows in it, so each one needs to be a layer. What was drawn in one that
/// already was before it came is lost, unless it becomes one again.
fn make_layer(guest: HWND) {
    let (mut key, mut alpha, mut how) = (COLORREF(0), 255, LWA_ALPHA);
    unsafe {
        let style = GetWindowLongPtrW(guest, GWL_EXSTYLE);
        let layer = WS_EX_LAYERED.0 as isize;
        // It draws in some way of its own, that needs nothing.
        if style & layer != 0 && GetLayeredWindowAttributes(guest, Some(&mut key), Some(&mut alpha), Some(&mut how)).is_err() {
            return;
        }
        SetWindowLongPtrW(guest, GWL_EXSTYLE, style & !layer);
        SetWindowLongPtrW(guest, GWL_EXSTYLE, style | layer);
        if let Err(e) = SetLayeredWindowAttributes(guest, key, alpha, how) {
            log!("a wallpaper may not be seen: {e}");
        }
    }
}

/// Those directly in it, topmost first.
fn children(parent: HWND) -> Vec<HWND> {
    let next = |before: Option<HWND>| unsafe { FindWindowExW(Some(parent), before, None, None) }.ok();
    std::iter::successors(next(None), |h| next(Some(*h))).take(64).collect()
}

unsafe extern "system" fn on_parent_change(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    app::wallpaper_event();
}

unsafe extern "system" fn room(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Nobody but the desktop closes it.
    if msg == WM_CLOSE { LRESULT(0) } else { unsafe { DefWindowProcW(hwnd, msg, w, l) } }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if is_for_an_installer(msg, l) {
            return LRESULT(0);
        }
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Ground;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let ground = Rc::from_raw(raw);
        match msg {
            WM_PAINT => drop(ValidateRect(Some(hwnd), None)),
            WM_ERASEBKGND => return LRESULT(1),
            WM_WINDOWPOSCHANGING if !app::app().preview() => {
                // The desktop never rises above other windows.
                let pos = &mut *(l.0 as *mut WINDOWPOS);
                pos.hwndInsertAfter = HWND_BOTTOM;
                pos.flags &= !SWP_NOZORDER;
            }
            // The Windows key, on Windows 10: it goes to the window of the shell.
            WM_SYSCOMMAND if w.0 as u32 & 0xFFF0 == SC_TASKLIST => app::app().on_windows_key(),
            WM_SETFOCUS => drop(SetFocus(Some(ground.icons.get()))),
            // Preview and the box to rename talk to the window that is not inside any other.
            WM_KEYDOWN | WM_CHAR | WM_CTLCOLOREDIT | crate::desktop::RENAME_DONE => return SendMessageW(ground.icons.get(), msg, Some(w), Some(l)),
            MAKE_ROOM => ground.make_room(),
            WM_TIMER if w.0 == TIMER_ARRANGE => {
                let _ = KillTimer(Some(hwnd), TIMER_ARRANGE);
                ground.arrange();
            }
            WM_CLOSE => {} // Alt+F4 must not close the desktop.
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let hook = ground.hook.take();
                if !hook.is_invalid() {
                    let _ = UnhookWinEvent(hook);
                }
                let outside = ground.outside.take();
                if !outside.is_invalid() {
                    let _ = DestroyWindow(outside);
                }
                ground.inside.take();
                ground.detach();
                drop(Rc::from_raw(raw));
                return DefWindowProcW(hwnd, msg, w, l);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
