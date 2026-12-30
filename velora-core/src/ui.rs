//! Controls, in immediate mode: the same code lays out, paints and reacts, so what is seen and what is
//! clicked can never disagree. A pass without a canvas only handles the mouse.

use crate::anim::Spring;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;
use crate::gfx::{self, Canvas, Font, Gfx, RectF, contains, rect};
use crate::theme::{Color, Theme};
use crate::win::key_down;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Only painting.
    None,
    Press,
    Drag,
    Release,
}

thread_local! {
    /// What some controls are doing: they have no memory of their own.
    static MOVES: RefCell<HashMap<u64, (Spring, Instant)>> = RefCell::default();
    static RESTLESS: Cell<bool> = const { Cell::new(false) };
}

/// Where a control is on its way to `goal`, only while painting. One that was not there a moment ago is already there.
fn soften(id: u64, goal: f32) -> f32 {
    MOVES.with_borrow_mut(|moves| {
        let now = Instant::now();
        moves.retain(|_, (_, seen)| now.duration_since(*seen).as_secs() < 3);
        let (spring, seen) = moves.entry(id).or_insert((Spring::at(goal), now));
        spring.go(goal, now.duration_since(*seen).as_secs_f32().min(0.034), 30.0, 0.004);
        *seen = now;
        if *spring != Spring::at(goal) {
            RESTLESS.set(true);
        }
        spring.value
    })
}

/// Whether some control has not finished moving, and it has to be painted again. Ask after painting.
pub fn restless() -> bool {
    RESTLESS.take()
}

pub struct Fonts {
    pub text: Font,
    pub small: Font,
    pub strong: Font,
    pub title: Font,
    pub glyphs: Font,
    pub small_glyphs: Font,
}

impl Fonts {
    pub fn new(gfx: &Gfx, theme: &Theme, s: f32) -> Result<Self> {
        let (font, icons, size) = (&theme.fonts.text, &theme.fonts.icons, theme.window.font_size);
        Ok(Self {
            text: gfx.font(font, (size + 0.5) * s, gfx::REGULAR)?,
            small: gfx.font(font, (size - 1.0) * s, gfx::REGULAR)?,
            strong: gfx.font(font, (size + 0.5) * s, gfx::SEMIBOLD)?,
            title: gfx.font(font, (size + 13.0) * s, gfx::SEMIBOLD)?,
            glyphs: gfx.font(icons, 16.0 * s, gfx::REGULAR)?,
            small_glyphs: gfx.font(icons, 11.0 * s, gfx::REGULAR)?,
        })
    }
}

/// What the mouse is doing with one control.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Touch {
    pub hover: bool,
    /// The control has the mouse until the button is released.
    pub held: bool,
    /// Just pressed, or dragged while held.
    pub moved: bool,
    pub clicked: bool,
}

pub struct Ui<'a> {
    pub gfx: &'a Gfx,
    pub t: &'a Theme,
    pub fonts: &'a Fonts,
    pub s: f32,
    pub canvas: Option<&'a Canvas<'a>>,
    pub pointer: (f32, f32),
    pub event: Event,
    /// The control that has the mouse, kept between passes.
    pub active: &'a Cell<Option<u64>>,
    /// Controls outside do not react.
    pub clip: RectF,
}

/// What a symbol is for, said below it when the mouse rests on it.
#[derive(Default)]
pub struct Tips(RefCell<Option<(String, RectF, Instant)>>);

impl Tips {
    const WAIT: u128 = 600;

    /// The mouse is on something. `timer` has to paint the window again, which is when it is seen.
    pub fn note(&self, hwnd: HWND, timer: usize, label: &str, at: RectF) {
        let mut tip = self.0.borrow_mut();
        if tip.as_ref().is_none_or(|t| t.0 != label) {
            *tip = Some((label.to_owned(), at, Instant::now()));
            unsafe { SetTimer(Some(hwnd), timer, Self::WAIT as u32 + 20, None) };
        }
    }

    /// The user has already chosen it.
    pub fn forget(&self) {
        self.0.replace(None);
    }

    /// Over everything else, and inside `room`.
    pub fn draw(&self, ui: &Ui, room: RectF) {
        let Some((label, at, since)) = self.0.borrow().clone() else { return };
        if !contains(&at, ui.pointer.0, ui.pointer.1) {
            self.0.replace(None);
        } else if since.elapsed().as_millis() >= Self::WAIT && !key_down(VK_LBUTTON.0) {
            let s = ui.s;
            let (wide, tall) = (ui.measure(&label, &ui.fonts.small) + 18.0 * s, 26.0 * s);
            let top = if at.bottom + 6.0 * s + tall > room.bottom { at.top - 6.0 * s - tall } else { at.bottom + 6.0 * s };
            let r = rect(at.left.min(room.right - wide - 6.0 * s).max(room.left + 6.0 * s), top, wide, tall);
            ui.fill(r, ui.t.shape.radius, ui.t.window.solid());
            ui.stroke(r, ui.t.shape.radius, ui.t.colors.stroke);
            ui.text(&label, &ui.fonts.small, r, ui.t.colors.text, Align::Center);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub fn id(parts: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

pub fn inset(r: RectF, x: f32, y: f32) -> RectF {
    RectF { left: r.left + x, top: r.top + y, right: r.right - x, bottom: r.bottom - y }
}

pub fn width(r: &RectF) -> f32 {
    r.right - r.left
}

pub fn height(r: &RectF) -> f32 {
    r.bottom - r.top
}

impl Ui<'_> {
    /// Whether any of this would be seen or clicked.
    pub fn visible(&self, r: &RectF) -> bool {
        r.bottom > self.clip.top && r.top < self.clip.bottom
    }

    pub fn touch(&self, id: u64, r: RectF) -> Touch {
        let (x, y) = self.pointer;
        let hover = contains(&r, x, y) && contains(&self.clip, x, y);
        if self.event == Event::Press && hover {
            self.active.set(Some(id));
        }
        let held = self.active.get() == Some(id);
        Touch {
            hover: hover && (held || self.active.get().is_none()),
            held,
            moved: held && matches!(self.event, Event::Press | Event::Drag),
            clicked: held && hover && self.event == Event::Release,
        }
    }

    pub fn fill(&self, r: RectF, radius: f32, color: Color) {
        if let Some(c) = self.canvas {
            c.fill_round(r, radius * self.s, color);
        }
    }

    pub fn stroke(&self, r: RectF, radius: f32, color: Color) {
        if let Some(c) = self.canvas {
            c.stroke_round(r, radius * self.s, self.s.floor().max(1.0), color);
        }
    }

    pub fn measure(&self, text: &str, font: &Font) -> f32 {
        self.gfx.layout(text, font, 2000.0 * self.s, 40.0 * self.s).map_or(0.0, |l| gfx::measure(&l).0)
    }

    pub fn text(&self, text: &str, font: &Font, r: RectF, color: Color, align: Align) {
        let Some(c) = self.canvas else { return };
        if text.is_empty() || width(&r) <= 0.0 || !self.visible(&r) {
            return;
        }
        let Ok(layout) = self.gfx.layout(text, font, width(&r), height(&r)) else { return };
        let used = gfx::measure(&layout).0.min(width(&r));
        let x = match align {
            Align::Left => r.left,
            Align::Right => r.right - used,
            Align::Center => r.left + (width(&r) - used) / 2.0,
        };
        c.text(&layout, x.round(), r.top, color);
    }

    pub fn glyph(&self, glyph: char, r: RectF, color: Color) {
        self.text(&glyph.to_string(), &self.fonts.glyphs, r, color, Align::Center);
    }

    /// Background of a control that can be clicked.
    pub fn control(&self, r: RectF, touch: Touch) {
        let radius = self.t.shape.radius;
        self.fill(r, radius, self.t.window.control);
        if touch.held {
            self.fill(r, radius, self.t.window.item_hover.faded(0.5));
        } else if touch.hover {
            self.fill(r, radius, self.t.window.item_hover);
        }
        self.stroke(r, radius, self.t.colors.stroke);
    }

    pub fn button(&self, id: u64, label: &str, r: RectF, primary: bool) -> bool {
        let touch = self.touch(id, r);
        let mut color = self.t.colors.text;
        if primary {
            let accent = self.t.colors.accent;
            self.fill(r, self.t.shape.radius, accent.faded(if touch.held { 0.75 } else if touch.hover { 0.88 } else { 1.0 }));
            color = on(accent);
        } else {
            self.control(r, touch);
        }
        self.text(label, &self.fonts.text, inset(r, 6.0 * self.s, 0.0), color, Align::Center);
        touch.clicked
    }

    /// Width a button needs for its label.
    pub fn button_width(&self, label: &str) -> f32 {
        self.measure(label, &self.fonts.text) + 28.0 * self.s
    }

    /// A symbol that only shows its shape under the pointer.
    pub fn icon_button(&self, id: u64, glyph: char, r: RectF) -> bool {
        let touch = self.touch(id, r);
        if touch.hover {
            self.fill(r, self.t.shape.radius, self.t.window.item_hover);
        }
        self.text(&glyph.to_string(), &self.fonts.small_glyphs, r, self.t.colors.text_secondary, Align::Center);
        touch.clicked
    }

    /// Returns the new state when switched.
    pub fn switch(&self, id: u64, on_now: bool, right: f32, middle: f32) -> Option<bool> {
        let s = self.s;
        let r = rect(right - 40.0 * s, middle - 10.0 * s, 40.0 * s, 20.0 * s);
        // The label's side also counts, like in Windows.
        let touch = self.touch(id, inset(r, -8.0 * s, -8.0 * s));
        let size = if touch.held || touch.hover { 14.0 * s } else { 12.0 * s };
        let accent = self.t.colors.accent;
        let at = if self.canvas.is_some() { soften(id, on_now as u8 as f32) } else { on_now as u8 as f32 };
        if at < 1.0 {
            self.fill(r, 10.0, self.t.window.item_hover.faded(1.0 - at));
            self.stroke(r, 10.0, self.t.colors.text_secondary.faded(1.0 - at));
        }
        self.fill(r, 10.0, accent.faded(at * if touch.hover { 0.9 } else { 1.0 }));
        let x = r.left + 10.0 * s + 20.0 * s * at;
        let color = if at > 0.5 { on(accent) } else { self.t.colors.text_secondary };
        self.fill(rect(x - size / 2.0, middle - size / 2.0, size, size), 10.0, color);
        touch.clicked.then_some(!on_now)
    }

    /// Returns the new position, from 0 to 1, while it is moved.
    pub fn slider(&self, id: u64, at: f32, r: RectF) -> Option<f32> {
        let s = self.s;
        let middle = (r.top + r.bottom) / 2.0;
        let touch = self.touch(id, r);
        let (left, right) = (r.left + 10.0 * s, r.right - 10.0 * s);
        let track = rect(left, middle - 2.0 * s, right - left, 4.0 * s);
        self.fill(track, 2.0, self.t.colors.text_disabled);
        let x = left + (right - left) * at.clamp(0.0, 1.0);
        self.fill(RectF { right: x, ..track }, 2.0, self.t.colors.accent);
        self.knob(x, middle, touch);
        touch.moved.then(|| ((self.pointer.0 - left) / (right - left)).clamp(0.0, 1.0))
    }

    pub fn knob(&self, x: f32, y: f32, touch: Touch) {
        let s = self.s;
        self.fill(rect(x - 10.0 * s, y - 10.0 * s, 20.0 * s, 20.0 * s), 10.0, self.t.window.control);
        self.stroke(rect(x - 10.0 * s, y - 10.0 * s, 20.0 * s, 20.0 * s), 10.0, self.t.colors.stroke);
        let size = if touch.held { 10.0 } else if touch.hover { 14.0 } else { 12.0 } * s;
        self.fill(rect(x - size / 2.0, y - size / 2.0, size, size), 10.0, self.t.colors.accent);
    }

    /// A box with the current choice and an arrow. Returns whether it was clicked.
    pub fn dropdown(&self, id: u64, label: &str, r: RectF) -> bool {
        let s = self.s;
        let touch = self.touch(id, r);
        self.control(r, touch);
        let text = RectF { left: r.left + 11.0 * s, right: r.right - 30.0 * s, ..r };
        self.text(label, &self.fonts.text, text, self.t.colors.text, Align::Left);
        let arrow = RectF { left: r.right - 28.0 * s, right: r.right - 6.0 * s, ..r };
        self.text("\u{E70D}", &self.fonts.small_glyphs, arrow, self.t.colors.text_secondary, Align::Center);
        touch.clicked
    }

    /// Looks like a text box; the real one opens on top when clicked.
    pub fn field(&self, id: u64, text: &str, r: RectF, align: Align) -> bool {
        let touch = self.touch(id, r);
        self.control(r, touch);
        self.text(text, &self.fonts.text, inset(r, 10.0 * self.s, 0.0), self.t.colors.text, align);
        touch.clicked
    }

    /// A colour over a chequered background, so that transparency shows.
    pub fn swatch(&self, r: RectF, radius: f32, color: Color) {
        let Some(c) = self.canvas else { return };
        if !self.visible(&r) {
            return;
        }
        if color.a < 1.0 {
            self.fill(r, radius, Color::rgb(255, 255, 255));
            let step = 6.0 * self.s;
            c.clipped(inset(r, 1.0, 1.0), || {
                let (columns, rows) = ((width(&r) / step).ceil() as i32, (height(&r) / step).ceil() as i32);
                for i in (0..columns * rows).filter(|i| (i % columns + i / columns) % 2 == 0) {
                    let at = rect(r.left + (i % columns) as f32 * step, r.top + (i / columns) as f32 * step, step, step);
                    c.fill(at, Color::rgb(0xC8, 0xC8, 0xC8));
                }
            });
        }
        self.fill(r, radius, color);
        self.stroke(r, radius, self.t.colors.stroke);
    }
}

/// Readable text colour on a background.
pub fn on(background: Color) -> Color {
    if background.luminance() > 0.45 { Color::rgb(0, 0, 0) } else { Color::rgb(255, 255, 255) }
}
