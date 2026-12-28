//! The windows of an application, seen over its icon while the mouse rests on it.

use crate::apps::App;
use std::cell::Cell;
use std::rc::Rc;
use velora_core::backdrop::Monitor;
use velora_core::fade;
use velora_core::gfx::{Bitmap, Canvas, Font, Gfx, RectF, Surface, contains, rect};
use velora_core::log;
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::tasks::{focus, is_minimized};
use velora_core::theme::{Color, Theme};
use velora_core::thumbnail::Thumbnail;
use velora_core::tiles::tile;
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Peek");
/// Device-independent pixels.
const HEIGHT: f32 = 132.0;
const TITLE: f32 = 30.0;
const EDGE: f32 = 8.0;
const RISE: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Window(usize),
    Close(usize),
}

struct Shown {
    window: HWND,
    title: String,
    /// The whole card, and the picture in it.
    card: RectF,
    picture: RectF,
    thumbnail: Option<Thumbnail>,
}

pub struct Peek {
    pub hwnd: HWND,
    /// Of the application in the dock.
    pub id: u32,
    gfx: Rc<Gfx>,
    theme: Theme,
    scale: f32,
    surface: Surface,
    text: Font,
    glyphs: Font,
    applied: Applied,
    _material: Material,
    icon: Option<Bitmap>,
    shown: Vec<Shown>,
    size: (f32, f32),
    /// Where it stays once it has come up.
    place: POINT,
    hover: Cell<Option<Spot>>,
    pressed: Cell<Option<Spot>>,
    closed: Cell<bool>,
}

impl Peek {
    /// `anchor` is the middle of the icon, over the dock. With `still`, it does not come up: another was there already.
    pub fn open(app: &App, icon: Option<Bitmap>, anchor: POINT, gfx: Rc<Gfx>, theme: &Theme, monitor: &Monitor, still: bool) -> Result<Rc<Self>> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let s = monitor.scale;
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, &app.name, ex, WS_POPUP, RECT::default(), None)?;
        let mut shown: Vec<Shown> = app.windows.iter().map(|h| Shown {
            window: *h,
            title: window_text(*h),
            card: RectF::default(),
            picture: RectF::default(),
            thumbnail: Thumbnail::new(hwnd, *h),
        }).collect();
        let shapes: Vec<f32> = shown.iter().map(|w| w.thumbnail.as_ref().and_then(Thumbnail::aspect).unwrap_or(1.6)).collect();
        let m = monitor.rect;
        let (edge, title) = ((EDGE * s).round(), (TITLE * s).round());
        let gap = 2.0 * edge + (4.0 * s).round();
        let room = width(&m) as f32 * 0.9 - 4.0 * edge;
        let (tiles, inner) = tile(&shapes, (HEIGHT * s).round(), room, height(&m) as f32 * 0.6, gap, title);
        for (window, r) in shown.iter_mut().zip(&tiles) {
            let picture = RectF { left: r.left + 2.0 * edge, top: r.top + 1.5 * edge, right: r.right + 2.0 * edge, bottom: r.bottom + 1.5 * edge };
            window.picture = picture;
            window.card = RectF { left: picture.left - edge, top: picture.top - title - edge * 0.25, right: picture.right + edge, bottom: picture.bottom + edge };
        }
        let size = ((inner.0 + 4.0 * edge).round(), (inner.1 + 3.5 * edge).round());
        let margin = (8.0 * s) as i32;
        let (w, h) = (size.0 as i32, size.1 as i32);
        let place = POINT { x: (anchor.x - w / 2).clamp(m.left + margin, (m.right - w - margin).max(m.left + margin)), y: (anchor.y - margin / 2 - h).max(m.top + margin) };
        let material = Material::new(hwnd);
        let applied = material.apply(theme, &theme.dock.material, Shape::Floating(theme.stack.radius), s);
        material.resize(size.0, size.1);
        let peek = Rc::new(Self {
            hwnd,
            id: app.id,
            surface: Surface::new(&gfx, hwnd, w as u32, h as u32, true)?,
            text: gfx.font(&theme.fonts.text, 12.5 * s, velora_core::gfx::REGULAR)?,
            glyphs: gfx.font(&theme.fonts.icons, 10.0 * s, velora_core::gfx::REGULAR)?,
            gfx,
            theme: theme.clone(),
            scale: s,
            applied,
            _material: material,
            icon,
            shown,
            size,
            place,
            hover: Cell::default(),
            pressed: Cell::default(),
            closed: Cell::default(),
        });
        for window in &peek.shown {
            if let Some(thumbnail) = &window.thumbnail {
                thumbnail.place(window.picture);
            }
        }
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(peek.clone()) as isize);
            let _ = SetWindowPos(hwnd, None, place.x, place.y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            peek.paint();
            if !still {
                fade::appear(hwnd, (0, (RISE * s) as i32));
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(peek)
    }

    /// The windows it shows, to know whether they are still the same.
    pub fn windows(&self) -> Vec<HWND> {
        self.shown.iter().map(|w| w.window).collect()
    }

    pub fn is_open(&self) -> bool {
        !self.closed.get()
    }

    pub fn close(&self) {
        if !self.closed.replace(true) {
            fade::vanish(self.hwnd);
        }
    }

    /// Whether the mouse is on it, or on its way from the icon below.
    pub fn is_near(&self, p: POINT, dock_top: i32) -> bool {
        let r = RECT { left: self.place.x, top: self.place.y, right: self.place.x + self.size.0 as i32, bottom: dock_top.max(self.place.y + self.size.1 as i32) };
        (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
    }

    fn cross(&self, card: &RectF) -> RectF {
        let s = self.scale;
        rect(card.right - 27.0 * s, card.top + 4.0 * s, 23.0 * s, 23.0 * s)
    }

    fn hit(&self, p: POINT) -> Option<Spot> {
        let (x, y) = (p.x as f32, p.y as f32);
        let i = self.shown.iter().position(|w| contains(&w.card, x, y))?;
        Some(if contains(&self.cross(&self.shown[i].card), x, y) { Spot::Close(i) } else { Spot::Window(i) })
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn paint(&self) {
        if let Err(e) = self.surface.draw(|c| self.draw(c)) {
            log!("peek: {e}");
            self.close();
        }
    }

    fn draw(&self, c: &Canvas) -> Result<()> {
        let (s, t) = (self.scale, &self.theme);
        self.applied.draw(c, self.size.0, self.size.1);
        let corner = (t.shape.radius + 2.0) * s;
        for (i, window) in self.shown.iter().enumerate() {
            let card = window.card;
            let over = matches!(self.hover.get(), Some(Spot::Window(n) | Spot::Close(n)) if n == i);
            if over {
                c.fill_round(card, corner, t.colors.hover);
            }
            let side = (16.0 * s).round();
            let mut left = card.left + EDGE * s;
            if let Some(icon) = &self.icon {
                c.image(icon, rect(left, (card.top + (TITLE * s - side) / 2.0).round(), side, side), 1.0);
                left += side + 7.0 * s;
            }
            let right = if over { self.cross(&card).left - 4.0 * s } else { card.right - EDGE * s };
            let title = self.gfx.layout(&window.title, &self.text, (right - left).max(1.0), TITLE * s)?;
            c.text(&title, left, card.top, if is_minimized(window.window) { t.colors.text_secondary } else { t.bar.text });
            if over {
                let r = self.cross(&card);
                let hot = self.hover.get() == Some(Spot::Close(i));
                if hot {
                    c.fill_round(r, 4.0 * s, Color::rgb(0xC4, 0x2B, 0x1C));
                }
                let color = if hot { Color::rgb(255, 255, 255) } else { t.bar.text };
                c.text_centred(&self.gfx, "\u{E711}", &self.glyphs, r, color);
            }
            if window.thumbnail.is_none() {
                c.fill_round(window.picture, 4.0 * s, t.colors.hover);
            }
        }
        Ok(())
    }

    fn on_move(&self, p: POINT) {
        let hit = self.hit(p);
        if self.hover.replace(hit) != hit {
            self.invalidate();
        }
        let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    fn act(&self, spot: Spot) {
        match spot {
            Spot::Window(i) => {
                let window = self.shown[i].window;
                self.close();
                focus(window);
            }
            // The dock finds out that it is gone, and shows the rest.
            Spot::Close(i) => {
                let _ = unsafe { PostMessageW(Some(self.shown[i].window), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Peek;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Rc::from_raw(raw));
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps it alive while it closes itself.
        Rc::increment_strong_count(raw);
        let peek = Rc::from_raw(raw);
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                peek.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => peek.on_move(point_from(l)),
            WM_MOUSELEAVE => {
                peek.hover.set(None);
                peek.invalidate();
            }
            WM_LBUTTONDOWN => peek.pressed.set(peek.hit(point_from(l))),
            WM_LBUTTONUP => {
                let hit = peek.hit(point_from(l));
                if let Some(spot) = peek.pressed.take().filter(|p| Some(*p) == hit) {
                    peek.act(spot);
                }
            }
            // As in the tabs of a browser.
            WM_MBUTTONUP => {
                if let Some(Spot::Window(i) | Spot::Close(i)) = peek.hit(point_from(l)) {
                    peek.act(Spot::Close(i));
                }
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
