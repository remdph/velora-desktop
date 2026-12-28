//! The window of the editor: the screen as it was, over everything.

use crate::editor::{Editor, Held, Kind, Outcome, Screen, View};
use crate::{grab, host};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::gfx::{Surface, rect};
use velora_core::theme::Theme;
use velora_core::win::*;
use velora_core::{backdrop, flyout, log, tasks};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Capture.Overlay");
const TIMER_ALIVE: usize = 1;

pub struct Overlay {
    pub hwnd: HWND,
    pub editor: Editor,
    surface: Surface,
    /// Where the picture starts on the screen.
    origin: POINT,
    /// What had the keyboard before.
    before: HWND,
    /// The first half of a character that comes in two.
    half: Cell<Option<u16>>,
    /// A dialog of its own is open.
    pub asking: Cell<bool>,
}

thread_local!(static OPEN: RefCell<Option<Rc<Overlay>>> = const { RefCell::new(None) });

pub fn current() -> Option<Rc<Overlay>> {
    OPEN.with_borrow(|o| o.clone())
}

fn held() -> Held {
    Held { ctrl: key_down(VK_CONTROL.0), shift: key_down(VK_SHIFT.0) }
}

impl Overlay {
    pub fn open(view: &Rc<View>, kind: Kind, at_once: bool) -> Result<()> {
        let all = grab::everything();
        let base = grab::whole(kind == Kind::Picture && view.config.capture.pointer)?;
        let inside = |r: RECT| {
            let part = RECT { left: r.left.max(all.left), top: r.top.max(all.top), right: r.right.min(all.right), bottom: r.bottom.min(all.bottom) };
            (part.right > part.left && part.bottom > part.top)
                .then(|| rect((part.left - all.left) as f32, (part.top - all.top) as f32, width(&part) as f32, height(&part) as f32))
        };
        let monitors = backdrop::monitors().into_iter().filter_map(|m| Some((inside(m.rect)?, m.scale))).collect();
        let windows = tasks::app_windows().into_iter().filter(|h| !tasks::is_minimized(*h)).filter_map(visible_frame).filter_map(inside).collect();
        let before = unsafe { GetForegroundWindow() };
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, "Capture", ex, WS_POPUP, all, None)?;
        let surface = Surface::new(&view.gfx, hwnd, base.width, base.height, false)?;
        let at = cursor();
        let pointer = ((at.x - all.left) as f32, (at.y - all.top) as f32);
        let editor = Editor::new(view.clone(), Screen { picture: base, monitors, windows, pointer }, kind, at_once, host::memory())?;
        let overlay = Rc::new(Self {
            hwnd,
            editor,
            surface,
            origin: POINT { x: all.left, y: all.top },
            before,
            half: Cell::default(),
            asking: Cell::default(),
        });
        overlay.surface.draw(|c| overlay.editor.draw(c))?;
        OPEN.set(Some(overlay));
        let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
        tasks::take_foreground(hwnd);
        Ok(())
    }

    /// The chosen area on the screen, or everything.
    pub fn area(&self) -> RECT {
        let Some(a) = self.editor.area.get() else { return grab::everything() };
        RECT {
            left: a.left as i32 + self.origin.x,
            top: a.top as i32 + self.origin.y,
            right: a.right as i32 + self.origin.x,
            bottom: a.bottom as i32 + self.origin.y,
        }
    }

    /// From the picture to the screen.
    pub fn on_screen(&self, p: (f32, f32)) -> POINT {
        POINT { x: p.0 as i32 + self.origin.x, y: p.1 as i32 + self.origin.y }
    }

    pub fn repaint(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn close(&self) {
        if current().is_none_or(|o| o.hwnd != self.hwnd) {
            return;
        }
        self.editor.finish_typing();
        host::remember(self.editor.memory.borrow().clone());
        // Kept until it is over: closing the window sends it messages.
        let own = OPEN.take();
        let front = unsafe { GetForegroundWindow() } == self.hwnd;
        let _ = unsafe { DestroyWindow(self.hwnd) };
        if front && !self.before.is_invalid() {
            let _ = unsafe { SetForegroundWindow(self.before) };
        }
        drop(own);
        host::settle();
    }

    fn message(self: &Rc<Self>, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let e = &self.editor;
        let at = |l| {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        let outcome = match msg {
            WM_PAINT => {
                let _ = unsafe { ValidateRect(Some(self.hwnd), None) };
                if let Err(e) = self.surface.draw(|c| self.editor.draw(c)) {
                    log!("overlay: {e}");
                    // Without this the user would be left in front of a screen that does not answer.
                    self.close();
                } else if e.is_alive() {
                    unsafe { SetTimer(Some(self.hwnd), TIMER_ALIVE, 120, None) };
                }
                return Some(LRESULT(0));
            }
            WM_TIMER => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_ALIVE) };
                None
            }
            WM_SETCURSOR => {
                let _ = unsafe { SetCursor(LoadCursorW(None, e.cursor()).ok()) };
                return Some(LRESULT(1));
            }
            WM_MOUSEMOVE => e.moved(at(l), held()),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                unsafe { SetCapture(self.hwnd) };
                e.pressed(at(l), held(), msg == WM_LBUTTONDBLCLK)
            }
            WM_LBUTTONUP => {
                let outcome = e.released(at(l));
                let _ = unsafe { ReleaseCapture() };
                outcome
            }
            WM_RBUTTONDOWN => {
                e.right_pressed(at(l));
                None
            }
            WM_RBUTTONUP => e.right_released(at(l)),
            WM_MOUSEWHEEL => {
                let mut p = point_from(l);
                let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
                e.moved((p.x as f32, p.y as f32), held());
                e.wheel(hiword(w) as f32 / WHEEL_DELTA as f32);
                None
            }
            WM_KEYDOWN => e.key(VIRTUAL_KEY(w.0 as u16), held()),
            WM_CHAR if e.is_typing() => {
                let unit = w.0 as u16;
                let units: Vec<u16> = match (self.half.take(), unit) {
                    (_, 0xD800..=0xDBFF) => {
                        self.half.set(Some(unit));
                        return Some(LRESULT(0));
                    }
                    (Some(high), 0xDC00..=0xDFFF) => vec![high, unit],
                    _ => vec![unit],
                };
                let text = String::from_utf16_lossy(&units);
                // Enter comes as a key.
                if !text.chars().any(char::is_control) {
                    e.typed(&text);
                }
                None
            }
            // Another program came to the front before anything was chosen.
            WM_ACTIVATE if w.0 & 0xFFFF == 0 => {
                let ours = self.asking.get() || flyout::is_open();
                (!ours && e.marks.borrow().is_empty() && e.area.get().is_none()).then_some(Outcome::Close)
            }
            WM_CLOSE => Some(Outcome::Close),
            _ => return None,
        };
        self.repaint();
        if let Some(outcome) = outcome {
            // Not from inside the message: it may end up closing the window.
            let own = self.clone();
            host::soon(move || host::carry_out(&own, outcome));
        }
        Some(LRESULT(0))
    }

    pub fn theme(&self) -> Theme {
        self.editor.view.borrow().theme.clone()
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let answer = current().filter(|o| o.hwnd == hwnd).and_then(|o| o.message(msg, w, l));
    answer.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) })
}
