//! The only thing that who installs Velora sees: the logo and a bar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use crate::anim::{Clock, approach};
use crate::backdrop::{Monitor, monitors};
use crate::dialog::{self, Question};
use crate::gfx::{Canvas, Gfx, Surface, rect};
use crate::i18n::tr;
use crate::log;
use crate::material::{self, Applied, Material, Shape};
use crate::theme::{self, Theme};
use crate::win::{create_window, register_class, run_message_loop, window_pid};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

/// `wParam`: the bits of how much is done, from 0 to 1.
const MSG_PROGRESS: u32 = WM_APP + 1;
const MSG_DONE: u32 = WM_APP + 2;
/// `lParam`: a `Box<String>` with the reason.
const MSG_FAILED: u32 = WM_APP + 3;
const TIMER_CLOSE: usize = 1;

type Work = Arc<dyn Fn(&dyn Fn(f32)) -> std::result::Result<(), String> + Send + Sync>;

/// What the bar is about.
#[derive(Clone, Copy)]
pub struct Bar {
    pub class: PCWSTR,
    /// The title of the message when it goes wrong.
    pub failed: &'static str,
    /// Removing: the bar empties.
    pub backwards: bool,
    /// Where it begins, when another program did what goes before.
    pub from: f32,
    /// Whether it can be closed before the end.
    pub can_stop: bool,
    /// With the look that Velora brings, whatever the user has chosen.
    pub plain: bool,
}

/// The bar of the installer, and that of who downloads it. They look the same, so that one can follow the other.
pub const SETUP: PCWSTR = w!("Velora.Setup");
pub const LAUNCHER: PCWSTR = w!("Velora.Launcher");

struct State {
    hwnd: HWND,
    bar: Bar,
    work: Work,
    gfx: Rc<Gfx>,
    theme: Theme,
    monitor: Monitor,
    size: (f32, f32),
    surface: Surface,
    applied: Applied,
    _material: Material,
    clock: Clock,
    shown: Cell<f32>,
    goal: Cell<f32>,
    done: Cell<bool>,
}

thread_local! {
    static STATE: RefCell<Option<Rc<State>>> = const { RefCell::new(None) };
}

/// A message for when there is nothing else to show it in.
pub fn tell(title: &str, text: &str) {
    log!("{title}: {text}");
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_ICONINFORMATION | MB_SETFOREGROUND) };
}

/// Does `work` on another thread while the bar follows it. Returns when it is over.
pub fn run(bar: Bar, work: impl Fn(&dyn Fn(f32)) -> std::result::Result<(), String> + Send + Sync + 'static) {
    let work: Work = Arc::new(work);
    match open(bar, work.clone()) {
        Ok(state) => {
            state.begin();
            run_message_loop();
            // Before what it shows is gone.
            let _ = unsafe { ShowWindow(state.hwnd, SW_HIDE) };
            STATE.set(None);
        }
        // Without graphics there is no bar, which is no reason not to install.
        Err(e) => {
            log!("window: {e}");
            if let Err(reason) = work(&|_| {}) {
                tell(bar.failed, &reason);
            }
        }
    }
}

/// Whether another program already shows its own.
pub fn is_shown(class: PCWSTR, pid: u32) -> bool {
    let mut hwnd = HWND::default();
    while let Ok(next) = unsafe { FindWindowExW(None, Some(hwnd), class, None) } {
        if window_pid(next) == pid && unsafe { IsWindowVisible(next) }.as_bool() {
            return true;
        }
        hwnd = next;
    }
    false
}

fn open(bar: Bar, work: Work) -> Result<Rc<State>> {
    let theme = if bar.plain {
        Theme::prepare(if theme::windows_is_dark(theme::Surface::System) { "dark" } else { "light" }, false)
    } else {
        Theme::load(theme::Surface::System)
    };
    let gfx = Rc::new(Gfx::new()?);
    let monitor = monitors().first().copied().ok_or_else(windows::core::Error::empty)?;
    let (s, m) = (monitor.scale, monitor.rect);
    let (w, h) = ((264.0 * s).round(), (148.0 * s).round());
    let (left, top) = ((m.left + m.right - w as i32) / 2, (m.top + m.bottom - h as i32) / 2);
    register_class(bar.class, WNDCLASS_STYLES(0), Some(wndproc));
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
    let hwnd = create_window(bar.class, "Velora", ex, WS_POPUP, RECT { left, top, right: left + w as i32, bottom: top + h as i32 }, None)?;
    let material = Material::new(hwnd);
    let applied = material.apply(&theme, &theme.menu.material, Shape::Floating(theme.menu.radius), s);
    material.resize(w, h);
    let surface = Surface::new(&gfx, hwnd, w as u32, h as u32, true)?;
    let (clock, done) = Default::default();
    let (shown, goal) = (Cell::new(bar.from), Cell::new(bar.from));
    let state = Rc::new(State {
        hwnd, bar, work, gfx, theme, monitor, size: (w, h), surface, applied, _material: material, clock, shown, goal, done,
    });
    STATE.set(Some(state.clone()));
    state.paint();
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(state)
}

impl State {
    fn begin(&self) {
        let (work, target) = (self.work.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || {
            let post = |message, w, l| unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(w), LPARAM(l)) };
            let result = work(&|done| drop(post(MSG_PROGRESS, done.to_bits() as usize, 0)));
            let _ = match result {
                Ok(()) => post(MSG_DONE, 0, 0),
                Err(reason) => post(MSG_FAILED, 0, Box::into_raw(Box::new(reason)) as isize),
            };
        });
    }

    fn move_to(&self, goal: f32) {
        self.goal.set(goal);
        self.clock.wake();
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn paint(&self) {
        let elapsed = self.clock.frame();
        self.shown.set(approach(self.shown.get(), self.goal.get(), elapsed, 9.0, 0.002));
        let moving = self.shown.get() != self.goal.get();
        self.clock.keep(moving);
        if let Err(e) = self.surface.draw(|c| {
            self.draw(c);
            Ok(())
        }) {
            // Nobody sees the bar any more, but the work goes on.
            log!("paint: {e}");
            self.shown.set(self.goal.get());
        } else if moving {
            let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        }
        if self.done.get() && self.shown.get() == self.goal.get() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_CLOSE, 260, None) };
        }
    }

    fn draw(&self, c: &Canvas) {
        let (t, s, (w, h)) = (&self.theme, self.monitor.scale, self.size);
        self.applied.draw(c, w, h);
        let gap = (4.0 * s).round();
        let tile = (20.0 * s).round();
        let (left, top) = (((w - 2.0 * tile - gap) / 2.0).round(), (38.0 * s).round());
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            c.fill_round(rect(left + x * (tile + gap), top + y * (tile + gap), tile, tile), tile * 0.12, t.colors.accent);
        }
        let (length, thick) = ((168.0 * s).round(), (4.0 * s).round());
        let (x, y) = (((w - length) / 2.0).round(), h - (34.0 * s).round());
        c.fill_round(rect(x, y, length, thick), thick / 2.0, t.colors.text.faded(0.14));
        let part = if self.bar.backwards { 1.0 - self.shown.get() } else { self.shown.get() };
        if part > 0.0 {
            c.fill_round(rect(x, y, (length * part).max(thick), thick), thick / 2.0, t.colors.accent);
        }
    }

    fn fail(&self, reason: &str) {
        log!("{}: {reason}", self.bar.failed);
        let question = Question {
            glyph: '\u{E7BA}',
            title: self.bar.failed,
            text: reason,
            accept: tr("Try again", "Reintentar"),
            danger: false,
        };
        let show = |how| {
            let _ = unsafe { ShowWindow(self.hwnd, how) };
        };
        show(SW_HIDE);
        if dialog::ask(&question, &self.gfx, &self.theme, &self.monitor) {
            self.shown.set(self.bar.from);
            show(SW_SHOW);
            self.move_to(self.bar.from);
            self.begin();
        } else {
            unsafe { PostQuitMessage(0) };
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(state) = STATE.with_borrow(|s| s.clone()) else { return DefWindowProcW(hwnd, msg, w, l) };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                state.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize && state.bar.can_stop => PostQuitMessage(0),
            WM_CLOSE if state.bar.can_stop => PostQuitMessage(0),
            // Halfway is the one place not to stop.
            WM_CLOSE => {}
            MSG_PROGRESS => state.move_to(f32::from_bits(w.0 as u32)),
            MSG_DONE => {
                state.done.set(true);
                state.move_to(1.0);
            }
            MSG_FAILED => state.fail(&Box::from_raw(l.0 as *mut String)),
            WM_TIMER if w.0 == TIMER_CLOSE => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
