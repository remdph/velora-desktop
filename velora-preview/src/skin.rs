//! What a window is painted with.

use std::rc::Rc;
use velora_core::gfx::{Bitmap, Canvas, Gfx, RectF, Surface, rect};
use velora_core::theme::{self, Color, Theme};
use velora_core::ui::Fonts;
use velora_core::{frame, material};
use windows::Win32::Foundation::HWND;
use windows::core::Result;

pub struct Skin {
    pub gfx: Rc<Gfx>,
    pub surface: Surface,
    pub theme: Theme,
    pub fonts: Fonts,
    pub translucent: bool,
    pub s: f32,
}

impl Skin {
    pub fn new(hwnd: HWND, (w, h): (i32, i32)) -> Result<Self> {
        let gfx = Rc::new(Gfx::new()?);
        let surface = Surface::new(&gfx, hwnd, w as u32, h as u32, true)?;
        Self::dressed(hwnd, gfx, surface)
    }

    /// The same window with what the theme says now.
    pub fn dressed(hwnd: HWND, gfx: Rc<Gfx>, surface: Surface) -> Result<Self> {
        let theme = Theme::load(theme::Surface::App);
        let s = frame::scale(hwnd);
        let translucent = material::window(hwnd, &theme);
        Ok(Self { fonts: Fonts::new(&gfx, &theme, s)?, gfx, surface, translucent, s, theme })
    }

    /// Behind the pages.
    pub fn desk(&self) -> Color {
        if self.theme.dark { Color::rgb(0x26, 0x26, 0x28) } else { Color::rgb(0xE3, 0xE4, 0xE6) }
    }
}

/// Squares that show that there is nothing there.
pub fn checks(c: &Canvas, r: RectF, side: f32) {
    c.fill(r, Color::rgb(255, 255, 255));
    let (columns, rows) = (((r.right - r.left) / side).ceil() as i32, ((r.bottom - r.top) / side).ceil() as i32);
    if columns.saturating_mul(rows) > 40_000 {
        return;
    }
    c.clipped(r, || {
        for i in (0..columns * rows).filter(|i| (i % columns + i / columns) % 2 == 1) {
            c.fill(rect(r.left + (i % columns) as f32 * side, r.top + (i / columns) as f32 * side, side, side), Color::rgb(0xDD, 0xDD, 0xDD));
        }
    });
}

/// A soft shadow around something square.
pub fn shadow(c: &Canvas, r: RectF, s: f32, strength: f32) {
    for (i, a) in [(4.0, 10.0), (3.0, 14.0), (2.0, 18.0), (1.0, 26.0)] {
        let by = i * s;
        let around = RectF { left: r.left - by, top: r.top - by + s, right: r.right + by, bottom: r.bottom + by + s };
        c.fill_round(around, by, Color::rgba(0, 0, 0, (a * strength) as u8));
    }
}

/// Whether anything of a bitmap is see-through is known from its pixels, not from here: it is kept beside it.
pub struct Loaded {
    pub pixels: std::sync::Arc<velora_core::gfx::Pixels>,
    pub bitmap: Bitmap,
    pub clear: bool,
}
