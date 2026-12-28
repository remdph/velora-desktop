//! Pictures fixed over everything, to look at them while working on something else.

use crate::editor::View;
use crate::host;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::flyout::Flyout;
use velora_core::gfx::{Bitmap, Pixels, Surface, rect};
use velora_core::i18n::tr;
use velora_core::win::*;
use velora_core::{backdrop, log};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Capture.Pin");

pub struct Pin {
    hwnd: HWND,
    view: Rc<View>,
    pixels: RefCell<Rc<Pixels>>,
    bitmap: RefCell<Bitmap>,
    surface: Surface,
    zoom: Cell<f32>,
    opacity: Cell<f32>,
}

thread_local!(static PINS: RefCell<Vec<Rc<Pin>>> = const { RefCell::new(Vec::new()) });

pub fn any() -> bool {
    PINS.with_borrow(|p| !p.is_empty())
}

/// Turned a quarter to the right.
fn turned(p: &Pixels) -> Pixels {
    let (w, h) = (p.width as usize, p.height as usize);
    let mut data = Vec::with_capacity(p.data.len());
    for x in 0..w {
        for y in (0..h).rev() {
            data.extend_from_slice(&p.data[(y * w + x) * 4..][..4]);
        }
    }
    Pixels { width: p.height, height: p.width, data }
}

/// The size of a side at some zoom, and the zoom after a wheel notch: never too small to be found, nor larger than
/// what a card can paint.
fn zoomed(zoom: f32, notches: f32, long: f32) -> f32 {
    (zoom * 1.1f32.powf(notches)).clamp((24.0 / long).min(1.0), (12_000.0 / long).clamp(1.0, 8.0))
}

impl Pin {
    pub fn open(view: &Rc<View>, pixels: Pixels, at: POINT) -> Result<()> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let area = RECT { left: at.x, top: at.y, right: at.x + pixels.width as i32, bottom: at.y + pixels.height as i32 };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, tr("Pinned picture", "Imagen fijada"), ex, WS_POPUP, area, None)?;
        let pin = Rc::new(Self {
            hwnd,
            surface: Surface::new(&view.gfx, hwnd, pixels.width, pixels.height, true)?,
            bitmap: RefCell::new(view.gfx.bitmap(&pixels)?),
            pixels: RefCell::new(Rc::new(pixels)),
            view: view.clone(),
            zoom: Cell::new(1.0),
            opacity: Cell::new(1.0),
        });
        pin.paint()?;
        PINS.with_borrow_mut(|p| p.push(pin));
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Ok(())
    }

    fn size(&self) -> (f32, f32) {
        let pixels = self.pixels.borrow();
        let zoom = self.zoom.get();
        ((pixels.width as f32 * zoom).round().max(1.0), (pixels.height as f32 * zoom).round().max(1.0))
    }

    fn paint(&self) -> Result<()> {
        let (w, h) = self.size();
        let focused = unsafe { GetForegroundWindow() } == self.hwnd;
        self.surface.draw(|c| {
            if self.zoom.get() == 1.0 && self.opacity.get() == 1.0 {
                c.blit(&self.bitmap.borrow(), 0.0, 0.0);
            } else {
                c.image(&self.bitmap.borrow(), rect(0.0, 0.0, w, h), self.opacity.get());
            }
            let t = &self.view.theme;
            // Without an edge, it would be lost over a window like the one it was taken from.
            c.stroke_round(rect(0.0, 0.0, w, h), 0.0, if focused { 2.0 } else { 1.0 }, if focused { t.colors.accent } else { t.colors.accent.faded(0.55) });
            Ok(())
        })
    }

    /// Changes the size around the pointer, or around the middle.
    fn fit(&self, by: impl FnOnce(), around: POINT) {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let part = |at: i32, from: i32, long: i32| (at - from) as f32 / long.max(1) as f32;
        let (px, py) = (part(around.x, r.left, width(&r)), part(around.y, r.top, height(&r)));
        by();
        let (w, h) = self.size();
        if self.surface.resize(w as u32, h as u32).is_err() {
            return;
        }
        let _ = self.paint();
        let (x, y) = (around.x - (px * w).round() as i32, around.y - (py * h).round() as i32);
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, w as i32, h as i32, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn middle(&self) -> POINT {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }
    }

    fn close(&self) {
        let own = PINS.with_borrow_mut(|p| p.iter().position(|p| p.hwnd == self.hwnd).map(|i| p.remove(i)));
        let _ = unsafe { DestroyWindow(self.hwnd) };
        drop(own);
        host::settle();
    }

    fn turn(&self) {
        let new = Rc::new(turned(&self.pixels.borrow()));
        let Ok(bitmap) = self.view.gfx.bitmap(&new) else { return };
        let middle = self.middle();
        self.fit(
            || {
                self.bitmap.replace(bitmap);
                self.pixels.replace(new);
            },
            middle,
        );
    }

    fn see_through(&self, by: f32) {
        self.opacity.set((self.opacity.get() + by).clamp(0.15, 1.0));
        let _ = self.paint();
    }

    fn menu(&self) {
        let mut menu = Flyout::new();
        menu.item(1, '\u{E8C8}', tr("Copy", "Copiar")).hint("Ctrl+C");
        menu.item(2, '\u{E74E}', tr("Save", "Guardar")).hint("Ctrl+S");
        menu.separator();
        menu.item(3, '\u{E7AD}', tr("Turn", "Girar")).hint("R");
        menu.item(4, '\u{E71E}', tr("Real size", "Tamaño real")).hint("0").when(self.zoom.get() != 1.0);
        menu.item(5, '\u{E890}', if self.opacity.get() < 1.0 { tr("Opaque", "Opaca") } else { tr("See-through", "Traslúcida") });
        menu.separator();
        menu.item(6, '\u{E711}', tr("Close", "Cerrar")).hint("Esc");
        let at = cursor();
        let monitors = backdrop::monitors();
        let here = |m: &&backdrop::Monitor| at.x >= m.rect.left && at.x < m.rect.right && at.y >= m.rect.top && at.y < m.rect.bottom;
        let Some(monitor) = monitors.iter().find(here).or(monitors.first()) else { return };
        match menu.show(at, &self.view.gfx, &self.view.theme, monitor) {
            Some(1) => self.keep(true),
            Some(2) => self.keep(false),
            Some(3) => self.turn(),
            Some(4) => self.fit(|| self.zoom.set(1.0), self.middle()),
            Some(5) => self.see_through(if self.opacity.get() < 1.0 { 1.0 } else { -0.45 }),
            Some(6) => self.close(),
            _ => {}
        }
    }

    fn keep(&self, copy: bool) {
        let pixels = Pixels::clone(&self.pixels.borrow());
        host::keep(pixels, copy, (!copy).then(host::picture_file));
    }

    fn message(self: &Rc<Self>, msg: u32, w: WPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                let _ = unsafe { ValidateRect(Some(self.hwnd), None) };
                if let Err(e) = self.paint() {
                    log!("pin: {e}");
                }
            }
            // It moves by any of its points.
            WM_NCHITTEST => return Some(LRESULT(HTCAPTION as isize)),
            WM_NCLBUTTONDBLCLK => self.close(),
            WM_NCRBUTTONUP => {
                let own = self.clone();
                host::soon(move || own.menu());
            }
            WM_MOUSEWHEEL => {
                let notches = hiword(w) as f32 / WHEEL_DELTA as f32;
                if key_down(VK_CONTROL.0) {
                    self.see_through(notches * 0.08);
                } else {
                    let pixels = self.pixels.borrow().clone();
                    let new = zoomed(self.zoom.get(), notches, pixels.width.max(pixels.height) as f32);
                    self.fit(|| self.zoom.set(new), cursor());
                }
            }
            WM_KEYDOWN => match (VIRTUAL_KEY(w.0 as u16), key_down(VK_CONTROL.0)) {
                (VK_ESCAPE, _) => self.close(),
                (VK_C, true) => self.keep(true),
                (VK_S, true) => self.keep(false),
                (VK_R, false) => self.turn(),
                (VK_0 | VK_NUMPAD0, _) => self.fit(|| self.zoom.set(1.0), self.middle()),
                _ => return None,
            },
            WM_ACTIVATE => {
                let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
                return None;
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let pin = PINS.with_borrow(|p| p.iter().find(|p| p.hwnd == hwnd).cloned());
    pin.and_then(|p| p.message(msg, w)).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_four_times_leaves_it_as_it_was() {
        let first = Pixels { width: 3, height: 2, data: (0..6u8).flat_map(|n| [n; 4]).collect() };
        let once = turned(&first);
        assert_eq!((once.width, once.height), (2, 3));
        assert_eq!(once.data.chunks(4).map(|p| p[0]).collect::<Vec<_>>(), [3, 0, 4, 1, 5, 2]);
        assert_eq!(turned(&turned(&turned(&once))).data, first.data);
    }

    #[test]
    fn a_pin_can_always_be_seen() {
        let mut zoom = 1.0;
        (0..100).for_each(|_| zoom = zoomed(zoom, -1.0, 500.0));
        assert!(500.0 * zoom >= 23.9);
        (0..200).for_each(|_| zoom = zoomed(zoom, 1.0, 4000.0));
        assert!(4000.0 * zoom <= 12_001.0 && zoom > 1.0);
        // One smaller than that stays as it is.
        assert_eq!(zoomed(1.0, -3.0, 10.0), 1.0);
    }
}
