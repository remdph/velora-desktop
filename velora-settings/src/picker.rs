//! Colour picker: shade square, hue and opacity sliders, a code box and ready-made colours.

use velora_core::ui::{Align, Ui, height, id, width};
use velora_core::gfx::{Pixels, RectF, rect};
use velora_core::i18n::tr;
use velora_core::theme::Color;

/// Device-independent height of the whole panel.
pub const HEIGHT: f32 = 204.0;

pub enum Change {
    Color(Color),
    /// Use the accent colour, or that of Windows for the accent itself.
    Follow,
    Unfollow,
}

/// Remembers hue and saturation, which greys and blacks cannot.
pub struct Picker {
    h: f32,
    s: f32,
    v: f32,
    a: f32,
    last: Color,
}

const PALETTE: [Color; 14] = [
    Color::rgb(0x00, 0x78, 0xD4),
    Color::rgb(0x4C, 0xC2, 0xFF),
    Color::rgb(0x00, 0xB7, 0xC3),
    Color::rgb(0x10, 0x89, 0x3E),
    Color::rgb(0x8C, 0xBD, 0x18),
    Color::rgb(0xFF, 0xB9, 0x00),
    Color::rgb(0xF7, 0x63, 0x0C),
    Color::rgb(0xE8, 0x11, 0x23),
    Color::rgb(0xE3, 0x00, 0x8C),
    Color::rgb(0x88, 0x17, 0x98),
    Color::rgb(0x6B, 0x69, 0xD6),
    Color::rgb(0x7A, 0x75, 0x74),
    Color::rgb(0xFF, 0xFF, 0xFF),
    Color::rgb(0x00, 0x00, 0x00),
];

impl Picker {
    pub fn new(color: Color) -> Self {
        let (h, s, v) = color.hsv();
        Self { h, s, v, a: color.a, last: color }
    }

    fn color(&self) -> Color {
        Color::from_hsv(self.h, self.s, self.v, self.a)
    }

    /// Follows changes made elsewhere, such as typing a code.
    pub fn sync(&mut self, color: Color) {
        if color.hex() != self.last.hex() && color.hex() != self.color().hex() {
            *self = Self::new(color);
        }
        self.last = color;
    }

    pub fn only_alpha_changed(&self, color: Color) -> bool {
        color.alpha(1.0).hex() == self.last.alpha(1.0).hex()
    }

    fn bitmap(&self, ui: &Ui, w: u32, h: u32, r: RectF, pixel: impl Fn(f32, f32) -> Color) {
        let Some(c) = ui.canvas else { return };
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let p = pixel(x as f32 / (w - 1) as f32, y as f32 / (h - 1).max(1) as f32);
                let byte = |v: f32| (v * p.a * 255.0).round() as u8;
                data.extend([byte(p.b), byte(p.g), byte(p.r), (p.a * 255.0).round() as u8]);
            }
        }
        if let Ok(bitmap) = ui.gfx.bitmap(&Pixels { width: w, height: h, data }) {
            c.image(&bitmap, r, 1.0);
        }
    }

    pub fn show(&mut self, ui: &Ui, r: RectF, following: bool, own_accent: bool) -> Option<Change> {
        let s = ui.s;
        let mut change = None;

        let square = rect(r.left, r.top, 250.0 * s, height(&r));
        let hue = self.h;
        self.bitmap(ui, 48, 32, square, |x, y| Color::from_hsv(hue, x, 1.0 - y, 1.0));
        ui.stroke(square, 0.0, ui.t.colors.stroke);
        let touch = ui.touch(id("picker square"), square);
        if touch.moved {
            self.s = ((ui.pointer.0 - square.left) / width(&square)).clamp(0.0, 1.0);
            self.v = 1.0 - ((ui.pointer.1 - square.top) / height(&square)).clamp(0.0, 1.0);
            change = Some(Change::Color(self.color()));
        }
        let (x, y) = (square.left + self.s * width(&square), square.top + (1.0 - self.v) * height(&square));
        for (size, color) in [(16.0, Color::rgb(0, 0, 0)), (14.0, Color::rgb(255, 255, 255)), (10.0, self.color().alpha(1.0))] {
            ui.fill(rect(x - size / 2.0 * s, y - size / 2.0 * s, size * s, size * s), 10.0, color);
        }

        let left = square.right + 22.0 * s;
        let room = (r.right - left).min(380.0 * s);
        let track = |top: f32| rect(left, r.top + top * s, room, 14.0 * s);
        let slide = |key: &str, track: RectF, at: f32| {
            let touch = ui.touch(id(key), RectF { top: track.top - 6.0 * s, bottom: track.bottom + 6.0 * s, ..track });
            ui.stroke(track, 0.0, ui.t.colors.stroke);
            let x = track.left + at * width(&track);
            ui.knob(x, (track.top + track.bottom) / 2.0, touch);
            touch.moved.then(|| ((ui.pointer.0 - track.left) / width(&track)).clamp(0.0, 1.0))
        };
        let bar = track(4.0);
        self.bitmap(ui, 97, 1, bar, |x, _| Color::from_hsv(x * 360.0, 1.0, 1.0, 1.0));
        if let Some(at) = slide("picker hue", bar, self.h / 360.0) {
            self.h = (at * 360.0).min(359.9);
            // Changing the hue of a grey would show nothing.
            if self.s < 0.02 {
                self.s = 1.0;
                self.v = self.v.max(0.8);
            }
            change = Some(Change::Color(self.color()));
        }
        let bar = track(38.0);
        ui.swatch(bar, 0.0, Color::rgba(0, 0, 0, 0));
        let solid = self.color().alpha(1.0);
        self.bitmap(ui, 32, 1, bar, |x, _| solid.alpha(x));
        if let Some(at) = slide("picker alpha", bar, self.a) {
            self.a = (at * 100.0).round() / 100.0;
            change = Some(Change::Color(self.color()));
        }

        let step = (room + 6.0 * s) / 7.0;
        for (i, color) in PALETTE.iter().enumerate() {
            let at = rect(left + (i % 7) as f32 * step, r.top + (68.0 + 30.0 * (i / 7) as f32) * s, step - 6.0 * s, 24.0 * s);
            let touch = ui.touch(id(("palette", i)), at);
            ui.swatch(at, 4.0, *color);
            if touch.hover {
                ui.stroke(at, 4.0, ui.t.colors.text);
            }
            if touch.clicked {
                let a = self.a;
                *self = Self::new(color.alpha(a));
                change = Some(Change::Color(self.color()));
            }
        }

        let label = if own_accent {
            tr("Use the Windows accent", "Usar el énfasis de Windows")
        } else {
            tr("Follow the accent colour", "Seguir el color de énfasis")
        };
        let row = rect(left, r.bottom - 34.0 * s, room, 30.0 * s);
        ui.text(label, &ui.fonts.text, row, ui.t.colors.text, Align::Left);
        if let Some(on) = ui.switch(id("picker follow"), following, row.right, (row.top + row.bottom) / 2.0) {
            change = Some(if on { Change::Follow } else { Change::Unfollow });
        }
        change
    }
}
