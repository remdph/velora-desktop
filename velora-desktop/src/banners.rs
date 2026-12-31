//! What a program has just told, over the other windows for a moment: at the top right, under the bar.
//!
//! Windows would show it with Explorer. Here each one is a window that comes from the side, waits while the mouse is
//! over any of them, and goes. What nobody looks at stays in the panel of the clock.

use crate::app::{self, Scene};
use crate::notices::{self, Told};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::anim::{Clock, Glide};
use velora_core::backdrop::Monitor;
use velora_core::flyout::Flyout;
use velora_core::gfx::{self, Bitmap, Canvas, Font, Gfx, Pixels, RectF, Surface, rect};
use velora_core::i18n::tr;
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::theme::Theme;
use velora_core::ui::{Align, Event, Fonts, Ui, id};
use velora_core::win::*;
use velora_core::{config, fade, log, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Banner");

const WIDTH: f32 = 364.0;
/// Between them, and to the edge of the screen.
const GAP: f32 = 10.0;
/// Those that fit at once. With another one, the first of them goes.
const MOST: usize = 3;
/// Lines of the text that are seen.
const LINES: f32 = 4.0;
const LINE: f32 = 18.0;

const TIMER: usize = 1;
const STEP: u32 = 100;

#[derive(Default)]
pub struct Banners {
    /// The last one at the end, which is the one on top.
    all: RefCell<Vec<Rc<Banner>>>,
}

struct View {
    gfx: Rc<Gfx>,
    theme: Theme,
    surface: Surface,
    fonts: Fonts,
    note: Font,
    applied: Applied,
    scale: f32,
}

struct Banner {
    hwnd: HWND,
    view: View,
    _material: Material,
    told: Told,
    icon: Option<Bitmap>,
    monitor: Monitor,
    size: (i32, i32),
    /// Where it stays, and where it is now.
    place: (i32, Cell<f32>),
    top: Cell<f32>,
    /// How much of it is seen, from 0 to 1, and how much has to be.
    seen: Cell<f32>,
    wanted: Cell<f32>,
    glides: [Glide; 2],
    clock: Clock,
    pointer: Cell<(f32, f32)>,
    active: Cell<Option<u64>>,
    /// Milliseconds until it goes.
    left: Cell<u32>,
    /// Its menu is open.
    asked: Cell<bool>,
}

/// How long one stays, as the user has told Windows.
fn patience() -> u32 {
    let mut seconds = 0u32;
    let asked = unsafe { SystemParametersInfoW(SPI_GETMESSAGEDURATION, 0, Some((&raw mut seconds).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if asked.is_ok() && seconds > 0 { seconds.clamp(3, 300) * 1000 + 1000 } else { 6000 }
}

/// How high each one goes, from their heights, with the last one on top.
fn places(heights: &[i32], gap: i32) -> Vec<i32> {
    let next = |at: &mut i32, height: &i32| {
        let top = *at;
        *at += height + gap;
        Some(top)
    };
    let mut tops: Vec<i32> = heights.iter().rev().scan(0, next).collect();
    tops.reverse();
    tops
}

impl Banners {
    pub fn show(&self, told: Told, picture: Option<&Pixels>, scene: &Scene, monitor: Monitor) {
        // The same thing told twice is seen once.
        let repeated = self.all.borrow().iter().find(|b| b.told.says_the_same(&told) && b.stays()).cloned();
        if let Some(old) = repeated {
            return old.left.set(patience());
        }
        let icon = picture.and_then(|p| scene.gfx.bitmap(p).ok());
        match Banner::open(told, icon, scene, monitor) {
            Ok(new) => self.all.borrow_mut().push(new),
            Err(e) => return log!("notification: {e}"),
        }
        let all = self.all.borrow().clone();
        let staying: Vec<_> = all.iter().filter(|b| b.stays()).collect();
        for old in &staying[..staying.len().saturating_sub(MOST)] {
            old.leave();
        }
        self.arrange();
        if let Some(new) = all.last() {
            new.top.set(new.place.1.get());
            new.clock.wake();
            new.paint();
            let _ = unsafe { ShowWindow(new.hwnd, SW_SHOWNOACTIVATE) };
        }
    }

    /// All of them go.
    pub fn clear(&self) {
        let all = self.all.borrow().clone();
        all.iter().for_each(|b| b.leave());
    }

    /// Those that have to be somewhere else go there.
    fn arrange(&self) {
        let all = self.all.borrow();
        let staying: Vec<_> = all.iter().filter(|b| b.stays()).collect();
        let Some(any) = staying.first() else { return };
        let gap = (GAP * any.view.scale).round() as i32;
        let heights: Vec<i32> = staying.iter().map(|b| b.size.1).collect();
        for (banner, down) in staying.iter().zip(places(&heights, gap)) {
            let first = banner.monitor.rect.top + crate::bar::height_px(&banner.view.theme, banner.view.scale) + gap;
            banner.place.1.set((first + down) as f32);
            banner.clock.wake();
            banner.invalidate();
        }
    }

    /// Moves all of them one step. The one that paints takes the others along: Windows would not let them paint until it
    /// stopped. Returns whether there is more to come.
    fn go_on(&self) -> bool {
        let all = self.all.borrow().clone();
        all.iter().fold(false, |moving, b| b.go_on() | moving)
    }

    /// The mouse is over one of them, or a menu is open.
    fn is_held(&self) -> bool {
        self.all.borrow().iter().any(|b| b.pointer.get().0 >= 0.0 || b.asked.get())
    }

    fn gone(&self, hwnd: HWND) {
        // Dropped outside: it may be the last one that has it.
        let gone: Vec<_> = self.all.borrow_mut().extract_if(.., |b| b.hwnd == hwnd).collect();
        drop(gone);
    }
}

impl Banner {
    fn open(told: Told, icon: Option<Bitmap>, scene: &Scene, monitor: Monitor) -> Result<Rc<Self>> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let s = monitor.scale;
        let theme = scene.theme.clone();
        let gfx = scene.gfx.clone();
        let fonts = Fonts::new(&gfx, &theme, s)?;
        let note = gfx.note_font(&theme.fonts.text, (theme.window.font_size - 0.5) * s, LINE * s)?;
        let w = (WIDTH * s).round();
        let lines = if told.text.is_empty() {
            0.0
        } else {
            let tall = gfx.layout(&told.text, &note, w - 74.0 * s, 1000.0 * s).map_or(LINE * s, |l| gfx::measure(&l).1);
            (tall / (LINE * s)).round().clamp(1.0, LINES)
        };
        let title = if told.title.is_empty() { 0.0 } else { 21.0 };
        let h = ((12.0 + 20.0 + title + lines * LINE + 14.0) * s).round();
        let size = (w as i32, h as i32);
        let left = monitor.rect.right - size.0 - (GAP * s).round() as i32;
        let area = RECT { left, top: monitor.rect.top, right: left + size.0, bottom: monitor.rect.top + size.1 };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        // Its name is what someone who does not see it hears.
        let name = [told.app.as_str(), &told.title, &told.text].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(". ");
        let hwnd = create_window(CLASS, &name, ex, WS_POPUP, area, None)?;
        let material = Material::new(hwnd);
        let applied = material.apply(&theme, &theme.menu.material, Shape::Floating(theme.menu.radius), s);
        material.resize(w, h);
        let view = View { surface: Surface::new(&gfx, hwnd, size.0 as u32, size.1 as u32, true)?, fonts, note, gfx, theme, applied, scale: s };
        let banner = Rc::new(Self {
            hwnd,
            view,
            _material: material,
            told,
            icon,
            monitor,
            size,
            place: (left, Cell::default()),
            top: Cell::default(),
            seen: Cell::default(),
            wanted: Cell::new(1.0),
            glides: Default::default(),
            clock: Clock::default(),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            left: Cell::new(patience()),
            asked: Cell::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(banner.clone()) as isize);
            SetTimer(Some(hwnd), TIMER, STEP, None);
        }
        Ok(banner)
    }

    fn stays(&self) -> bool {
        self.wanted.get() > 0.0
    }

    fn leave(&self) {
        if self.wanted.replace(0.0) > 0.0 {
            self.clock.wake();
            self.invalidate();
        }
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// One step more towards where it has to be. Returns whether there are others left.
    fn go_on(&self) -> bool {
        let before = (self.seen.get(), self.top.get());
        if before == (self.wanted.get(), self.place.1.get()) && self.stays() {
            return false;
        }
        let elapsed = self.clock.frame();
        let (seen, top) = if fade::wanted() {
            // It leaves a little faster than it comes.
            let pull = if self.stays() { 20.0 } else { 28.0 };
            (
                self.glides[0].go(self.seen.get(), self.wanted.get(), elapsed, pull, 0.004),
                self.glides[1].go(self.top.get(), self.place.1.get(), elapsed, 18.0, 0.3),
            )
        } else {
            (self.wanted.get(), self.place.1.get())
        };
        self.seen.set(seen);
        self.top.set(top);
        let moving = seen != self.wanted.get() || top != self.place.1.get();
        self.clock.keep(moving);
        let aside = ((1.0 - seen) * 40.0 * self.view.scale).round() as i32;
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(self.hwnd, None, self.place.0 + aside, top.round() as i32, 0, 0, flags) };
        // It makes the window paint again, so only when it changes.
        if before.0 != seen {
            fade::hold(self.hwnd, seen);
        }
        if !moving && !self.stays() {
            let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        moving
    }

    fn paint(&self) {
        let moving = app::app().banners.go_on();
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let drawn = self.view.surface.draw(|c| {
            self.view.applied.draw(c, w, h);
            self.pass(Some(c), Event::None);
            Ok(())
        });
        if let Err(e) = drawn {
            log!("notification: {e}");
            app::app().device_lost();
            return self.leave();
        }
        if moving || velora_core::ui::restless() {
            app::app().catch_up();
            self.invalidate();
        }
    }

    fn pass(&self, canvas: Option<&Canvas>, event: Event) {
        let v = &self.view;
        let (s, t) = (v.scale, &v.theme);
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let whole = rect(0.0, 0.0, w, h);
        let ui = Ui { gfx: &v.gfx, t, fonts: &v.fonts, s, canvas, pointer: self.pointer.get(), event, active: &self.active, clip: whole };
        let over = gfx::contains(&whole, ui.pointer.0, ui.pointer.1);
        let cross = rect(w - 34.0 * s, 7.0 * s, 26.0 * s, 26.0 * s);
        // It goes first, so that a click on it is not for what is under it.
        let closed = over && ui.touch(id("close"), cross).clicked;
        let touch = ui.touch(id("banner"), whole);
        if touch.hover {
            let inside = velora_core::ui::inset(whole, 4.0 * s, 4.0 * s);
            ui.fill(inside, (t.menu.radius - 3.0).max(0.0), t.colors.hover.faded(if touch.held { 1.0 } else { 0.6 }));
        }
        let mark = rect(14.0 * s, 14.0 * s, 32.0 * s, 32.0 * s);
        match (&self.icon, canvas) {
            (Some(icon), Some(c)) => c.image(icon, mark, 1.0),
            _ => ui.glyph('\u{EA8F}', mark, t.colors.text_secondary),
        }
        let left = 58.0 * s;
        let inside = w - 74.0 * s;
        let mut y = 11.0 * s;
        let line = rect(left, y, inside, 20.0 * s);
        ui.text(&self.told.app, &v.fonts.small, RectF { right: line.right - 60.0 * s, ..line }, t.colors.text_secondary, Align::Left);
        if over {
            ui.icon_button(id("close"), '\u{E711}', cross);
        } else {
            ui.text(tr("now", "ahora"), &v.fonts.small, line, t.colors.text_secondary, Align::Right);
        }
        y += 20.0 * s;
        if !self.told.title.is_empty() {
            ui.text(&self.told.title, &v.fonts.strong, rect(left, y, inside, 21.0 * s), t.colors.text, Align::Left);
            y += 21.0 * s;
        }
        if !self.told.text.is_empty()
            && let Some(c) = canvas
            && let Ok(layout) = v.gfx.layout(&self.told.text, &v.note, inside, LINES * LINE * s)
        {
            c.clipped(rect(left, y, inside, h - y - 10.0 * s), || c.text(&layout, left, y, t.colors.text_secondary));
        }
        if closed {
            self.leave();
        } else if touch.clicked {
            self.leave();
            app::app().saw_one();
            notices::open(&self.told);
        }
    }

    fn react(&self, event: Event) {
        self.pass(None, event);
        if event == Event::Release {
            self.active.set(None);
        }
        self.invalidate();
    }

    fn menu(&self, at: POINT) {
        const SILENCE: u32 = 1;
        const HOUR: u32 = 2;
        const MUTE: u32 = 3;
        const SETTINGS: u32 = 4;
        let app = app::app();
        let mut menu = Flyout::new();
        if !self.told.app.is_empty() {
            menu.item(SILENCE, '\u{E7ED}', &velora_core::i18n::fill(tr("Do not show those of {}", "No mostrar los de {}"), &[&self.told.app]));
        }
        menu.item(HOUR, '\u{E823}', tr("Do not disturb for an hour", "No molestar durante una hora"))
            .item(MUTE, '\u{E708}', tr("Do not disturb until I say so", "No molestar hasta que lo quite"))
            .separator()
            .item(SETTINGS, '\u{E713}', tr("Notification settings", "Ajustes de notificaciones"));
        self.asked.set(true);
        let scene = app.scene();
        let chosen = menu.show(at, &scene.gfx, &scene.theme, &self.monitor);
        self.asked.set(false);
        match chosen {
            Some(SILENCE) => {
                let old = scene.config.notifications.silent.trim().trim_end_matches(',').to_owned();
                // A comma would make two names of it.
                let name = self.told.app.replace(',', " ");
                let all = if old.is_empty() { name } else { format!("{old}, {name}") };
                config::set("notifications.silent", all.into());
                self.leave();
            }
            Some(HOUR) => app.mute_for(60),
            Some(MUTE) => app.mute(true),
            Some(SETTINGS) => {
                process::open_velora_settings("notifications");
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Banner;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            app::app().banners.gone(hwnd);
            drop(Rc::from_raw(raw));
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps it alive while it closes itself.
        Rc::increment_strong_count(raw);
        let banner = Rc::from_raw(raw);
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                banner.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                if banner.pointer.replace(point()) != point() {
                    banner.invalidate();
                }
                let mut track =
                    TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE => {
                banner.pointer.set((-1.0, -1.0));
                banner.active.set(None);
                banner.invalidate();
            }
            WM_LBUTTONDOWN => {
                banner.pointer.set(point());
                banner.react(Event::Press);
            }
            WM_LBUTTONUP => {
                banner.pointer.set(point());
                banner.react(Event::Release);
            }
            WM_RBUTTONUP => banner.menu(cursor()),
            WM_TIMER if banner.stays() && !app::app().banners.is_held() => {
                let left = banner.left.get().saturating_sub(STEP);
                banner.left.set(left);
                if left == 0 {
                    banner.leave();
                    app::app().banners.arrange();
                }
            }
            WM_TIMER => {}
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::places;

    #[test]
    fn the_last_one_goes_on_top() {
        assert_eq!(places(&[50, 80, 60], 10), [160, 70, 0]);
        assert!(places(&[], 10).is_empty());
    }
}
