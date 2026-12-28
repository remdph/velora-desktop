//! A short question in the middle of the screen, in the look of the theme.

use crate::backdrop::Monitor;
use crate::flyout::pump_until;
use crate::gfx::{self, Canvas, Gfx, RectF, Surface, contains, rect};
use crate::i18n::tr;
use crate::material::{self, Applied, Material, Shape};
use crate::theme::{Color, Theme};
use crate::win::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Dialog");
const CANCEL: usize = 0;
const ACCEPT: usize = 1;

pub struct Question<'a> {
    pub glyph: char,
    pub title: &'a str,
    pub text: &'a str,
    /// Label of the button that says yes.
    pub accept: &'a str,
    /// Paints that button as a warning.
    pub danger: bool,
}

struct State {
    glyph: char,
    title: String,
    text: String,
    accept: String,
    danger: bool,
    /// Room for the text.
    room: f32,
    gfx: Rc<Gfx>,
    theme: Theme,
    s: f32,
    size: (f32, f32),
    surface: Surface,
    applied: Applied,
    _material: Material,
    hover: Cell<Option<usize>>,
    /// Button the Enter key presses.
    focus: Cell<usize>,
    accepted: Cell<bool>,
    done: Cell<bool>,
}

thread_local! {
    static OPEN: RefCell<Option<Rc<State>>> = const { RefCell::new(None) };
}

/// Asks and waits for the answer. Closing it in any other way means no.
pub fn ask(question: &Question, gfx: &Rc<Gfx>, theme: &Theme, monitor: &Monitor) -> bool {
    if OPEN.with_borrow(|o| o.is_some()) {
        return false;
    }
    let before = unsafe { GetForegroundWindow() };
    let run = || -> Result<bool> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let s = monitor.scale;
        // As tall as what it has to say.
        let body = gfx.label_font(&theme.fonts.text, (theme.menu.font_size - 0.5) * s)?;
        let needed = gfx::measure(&gfx.layout(question.text, &body, (400.0 - 48.0) * s, 400.0 * s)?).1;
        let room = needed.max(56.0 * s).ceil();
        let (w, h) = ((400.0 * s).round(), (162.0 * s + room).round());
        let m = monitor.rect;
        let left = (m.left + m.right - w as i32) / 2;
        // A little above the middle, where the eye expects it.
        let top = m.top + (height(&m) - h as i32) * 2 / 5;
        let area = RECT { left, top, right: left + w as i32, bottom: top + h as i32 };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, question.title, ex, WS_POPUP, area, None)?;
        let material = Material::new(hwnd);
        let applied = material.apply(theme, &theme.menu.material, Shape::Floating(theme.menu.radius), s);
        material.resize(w, h);
        let state = Rc::new(State {
            glyph: question.glyph,
            title: question.title.to_owned(),
            text: question.text.to_owned(),
            accept: question.accept.to_owned(),
            room,
            danger: question.danger,
            gfx: gfx.clone(),
            theme: theme.clone(),
            s,
            size: (w, h),
            surface: Surface::new(gfx, hwnd, w as u32, h as u32, true)?,
            applied,
            _material: material,
            hover: Cell::default(),
            focus: Cell::new(ACCEPT),
            accepted: Cell::default(),
            done: Cell::default(),
        });
        OPEN.set(Some(state.clone()));
        unsafe {
            crate::fade::appear(hwnd, (0, 0));
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        pump_until(&state.done);
        let ours = unsafe { GetForegroundWindow() } == hwnd;
        OPEN.set(None);
        unsafe {
            let _ = DestroyWindow(hwnd);
            if ours && !before.is_invalid() {
                let _ = SetForegroundWindow(before);
            }
        }
        Ok(state.accepted.get())
    };
    run().unwrap_or_else(|e| {
        OPEN.set(None);
        crate::log!("dialog: {e}");
        false
    })
}

impl State {
    fn button(&self, which: usize) -> RectF {
        let s = self.s;
        let w = (self.size.0 - 48.0 * s - 10.0 * s) / 2.0;
        rect(24.0 * s + which as f32 * (w + 10.0 * s), self.size.1 - 58.0 * s, w, 36.0 * s)
    }

    fn answer(&self, which: usize) {
        self.accepted.set(which == ACCEPT);
        self.done.set(true);
    }

    fn draw(&self, c: &Canvas) -> Result<()> {
        let (t, s) = (&self.theme, self.s);
        let (w, h) = self.size;
        self.applied.draw(c, w, h);
        let (font, size) = (&t.fonts.text, t.menu.font_size);
        let glyphs = self.gfx.font(&t.fonts.icons, 30.0 * s, gfx::REGULAR)?;
        let title = self.gfx.font(font, (size + 3.0) * s, gfx::SEMIBOLD)?;
        let body = self.gfx.label_font(font, (size - 0.5) * s)?;
        let label = self.gfx.font(font, size * s, gfx::REGULAR)?;
        let centered = |text: &str, font: &gfx::Font, top: f32, height: f32, color: Color| -> Result<()> {
            let layout = self.gfx.layout(text, font, w - 40.0 * s, height)?;
            c.text(&layout, ((w - gfx::measure(&layout).0) / 2.0).round(), top, color);
            Ok(())
        };
        let accent = if self.danger { t.colors.danger } else { t.colors.accent };
        centered(&self.glyph.to_string(), &glyphs, 18.0 * s, 40.0 * s, accent)?;
        centered(&self.title, &title, 62.0 * s, 28.0 * s, t.colors.text)?;
        let text = self.gfx.layout(&self.text, &body, w - 48.0 * s, self.room)?;
        c.text(&text, 24.0 * s, 96.0 * s, t.colors.text_secondary);

        for (which, text) in [(CANCEL, tr("Cancel", "Cancelar")), (ACCEPT, self.accept.as_str())] {
            let r = self.button(which);
            let radius = (t.shape.radius + 1.0) * s;
            let hover = self.hover.get() == Some(which);
            let mut color = t.colors.text;
            if which == ACCEPT {
                c.fill_round(r, radius, accent.faded(if hover { 0.88 } else { 1.0 }));
                color = if accent.luminance() > 0.45 { crate::theme::BLACK } else { crate::theme::WHITE };
            } else {
                c.fill_round(r, radius, t.menu.highlight.faded(if hover { 1.6 } else { 1.0 }));
                c.stroke_round(r, radius, s.floor().max(1.0), t.colors.stroke);
            }
            if self.focus.get() == which {
                let ring = RectF { left: r.left - 3.0 * s, top: r.top - 3.0 * s, right: r.right + 3.0 * s, bottom: r.bottom + 3.0 * s };
                c.stroke_round(ring, radius + 3.0 * s, (1.5 * s).round(), t.colors.text_secondary);
            }
            let layout = self.gfx.layout(text, &label, r.right - r.left, r.bottom - r.top)?;
            c.text(&layout, (r.left + (r.right - r.left - gfx::measure(&layout).0) / 2.0).round(), r.top, color);
        }
        Ok(())
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(state) = OPEN.with_borrow(|o| o.clone()) else { return DefWindowProcW(hwnd, msg, w, l) };
        let hit = || {
            let p = point_from(l);
            [CANCEL, ACCEPT].into_iter().find(|&b| contains(&state.button(b), p.x as f32, p.y as f32))
        };
        let repaint = || {
            let _ = InvalidateRect(Some(hwnd), None, false);
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                if let Err(e) = state.surface.draw(|c| state.draw(c)) {
                    crate::log!("dialog: {e}");
                    state.done.set(true);
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_MOUSEMOVE => {
                let now = hit();
                if state.hover.replace(now) != now {
                    repaint();
                }
            }
            WM_LBUTTONUP => {
                if let Some(which) = hit() {
                    state.answer(which);
                }
            }
            WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
                VK_ESCAPE => state.answer(CANCEL),
                VK_RETURN => state.answer(state.focus.get()),
                VK_TAB | VK_LEFT | VK_RIGHT => {
                    state.focus.set(1 - state.focus.get());
                    repaint();
                }
                _ => {}
            },
            WM_CLOSE => state.answer(CANCEL),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
