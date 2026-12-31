//! Puts windows in a part of the screen: dragging them to an edge, choosing a layout at the top, or with the keys.

use crate::model::Id;
use crate::windows_now::{hwnd as window, id, rect_of};
use crate::zones::{Arrow, LAYOUTS, WHOLE, Zone, at_edge, next};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use velora_core::anim::{Clock, approach};
use velora_core::backdrop::{Monitor, monitors};
use velora_core::config::TilingOptions;
use velora_core::gfx::{Gfx, RectF, Surface, contains, rect};
use velora_core::log;
use velora_core::material::{Applied, Material, Shape, stay_active};
use velora_core::theme::{self, Color, MaterialKind, MaterialStyle, Theme};
use velora_core::ui::inset;
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const PREVIEW: PCWSTR = w!("Velora.Spaces.Preview");
const PICKER: PCWSTR = w!("Velora.Spaces.Picker");

/// In device-independent pixels.
const CELL: (f32, f32) = (84.0, 52.0);
const SPACE: f32 = 12.0;
const PAD: f32 = 14.0;

struct Drag {
    window: Id,
    /// Where the window was, and whether it filled the screen.
    from: RECT,
    zoomed: bool,
    /// It has moved without changing its size: it was taken by its title, and not by a border.
    moving: bool,
    /// The size it had before it was put in a zone, to give it back when it leaves.
    before: Option<(i32, i32)>,
    zone: Option<(Zone, RECT)>,
}

struct Picker {
    hwnd: HWND,
    surface: Surface,
    applied: Applied,
    _material: Material,
    monitor: Monitor,
    area: RECT,
    chosen: Cell<Option<(usize, usize)>>,
}

pub struct Tiling {
    gfx: RefCell<Option<Gfx>>,
    drag: RefCell<Option<Drag>>,
    picker: RefCell<Option<Picker>>,
    preview: Cell<HWND>,
    glass: RefCell<Option<Material>>,
    shown: Cell<RectF>,
    clock: Clock,
    /// Where each window was put, and what it was like before.
    placed: RefCell<HashMap<Id, (Zone, RECT)>>,
    /// The mouse has to leave the edge before it counts again.
    waits: Cell<bool>,
}

/// How near an edge the mouse has to be.
fn reach(monitor: &Monitor) -> i32 {
    (6.0 * monitor.scale) as i32
}

/// The part of a monitor for windows.
pub fn work_area(monitor: &Monitor) -> RECT {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(MonitorFromRect(&monitor.rect, MONITOR_DEFAULTTONEAREST), &mut info) };
    info.rcWork
}

fn monitor_at(p: POINT) -> Option<Monitor> {
    let holds = |m: &Monitor| (m.rect.left..m.rect.right).contains(&p.x) && (m.rect.top..m.rect.bottom).contains(&p.y);
    monitors().into_iter().find(holds)
}

fn monitor_of(hwnd: HWND) -> Option<Monitor> {
    let r = visible_frame(hwnd)?;
    let list = monitors();
    let middle = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
    monitor_at(middle).or(list.first().copied())
}

fn near(a: &RECT, b: &RECT) -> bool {
    [(a.left, b.left), (a.top, b.top), (a.right, b.right), (a.bottom, b.bottom)].iter().all(|(x, y)| (x - y).abs() <= 3)
}

/// Lets Windows put windows on the edges by itself, or not. Only until the user logs out.
pub fn let_windows_dock(on: bool) {
    let value = on as usize as *mut core::ffi::c_void;
    let _ = unsafe { SystemParametersInfoW(SPI_SETDOCKMOVING, on as u32, Some(value), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
}

impl Tiling {
    pub fn new() -> Self {
        register_class(PREVIEW, WNDCLASS_STYLES(0), Some(wndproc));
        register_class(PICKER, WNDCLASS_STYLES(0), Some(wndproc));
        Self {
            gfx: RefCell::default(),
            drag: RefCell::default(),
            picker: RefCell::default(),
            preview: Cell::default(),
            glass: RefCell::default(),
            shown: Cell::default(),
            clock: Clock::default(),
            placed: RefCell::default(),
            waits: Cell::default(),
        }
    }

    pub fn forget_looks(&self) {
        self.gfx.replace(None);
    }

    /// The zone a window is in, if it has not been moved from there since.
    pub fn zone_of(&self, hwnd: HWND, options: &TilingOptions) -> Option<Zone> {
        if unsafe { IsZoomed(hwnd) }.as_bool() {
            return Some(WHOLE);
        }
        let (zone, _) = *self.placed.borrow().get(&id(hwnd))?;
        let monitor = monitor_of(hwnd)?;
        let work = work_area(&monitor);
        near(&visible_frame(hwnd)?, &zone.on(&work, gap(options, &monitor))).then_some(zone)
    }

    /// Puts a window in a zone of the monitor it is on, or of another. Returns the free side beside it, if any.
    pub fn put(&self, hwnd: HWND, zone: Zone, monitor: Option<Monitor>, options: &TilingOptions) -> Option<RECT> {
        let monitor = monitor.or_else(|| monitor_of(hwnd))?;
        if is_out_of_reach(hwnd) || !can_change_size(hwnd) {
            return None;
        }
        let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
        if !zoomed && self.zone_of(hwnd, options).is_none() {
            self.placed.borrow_mut().insert(id(hwnd), (zone, rect_of(hwnd)));
        } else {
            self.placed.borrow_mut().entry(id(hwnd)).and_modify(|p| p.0 = zone).or_insert_with(|| (zone, before_zoom(hwnd)));
        }
        let work = work_area(&monitor);
        unsafe {
            if zone == WHOLE {
                let _ = ShowWindowAsync(hwnd, SW_MAXIMIZE);
                return None;
            }
            if zoomed {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        }
        let space = gap(options, &monitor);
        // The second time it already has the size of the text of that monitor, if it came from another.
        for _ in 0..2 {
            let target = with_border(hwnd, &zone.on(&work, space));
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            let _ = unsafe { SetWindowPos(hwnd, None, target.left, target.top, width(&target), height(&target), flags) };
        }
        let free = zone.rest()?.on(&work, space);
        let taken = self.placed.borrow().iter().any(|(other, _)| {
            let other = window(*other);
            other != hwnd && unsafe { IsWindowVisible(other) }.as_bool() && visible_frame(other).is_some_and(|f| near(&f, &free))
        });
        (!taken).then_some(free)
    }

    /// Moves a window with the arrow keys. Returns whether it did.
    pub fn arrow(&self, hwnd: HWND, arrow: Arrow, options: &TilingOptions) {
        match next(self.zone_of(hwnd, options), arrow) {
            Some(zone) => {
                self.put(hwnd, zone, None, options);
            }
            None => self.restore(hwnd),
        }
    }

    /// Gives a window the place and size it had.
    pub fn restore(&self, hwnd: HWND) {
        let before = self.placed.borrow_mut().remove(&id(hwnd));
        unsafe {
            if IsZoomed(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if let Some((_, r)) = before.filter(|(_, r)| width(r) > 0) {
                let _ = SetWindowPos(hwnd, None, r.left, r.top, width(&r), height(&r), SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
            }
        }
    }

    // Dragging.

    /// The user has taken a window, by its title or by a border.
    pub fn begin(&self, hwnd: HWND, options: &TilingOptions) -> bool {
        self.placed.borrow_mut().retain(|w, _| unsafe { IsWindow(Some(window(*w))) }.as_bool());
        // With the keyboard there is no edge to reach.
        if is_out_of_reach(hwnd) || !can_change_size(hwnd) || unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } >= 0 {
            return false;
        }
        let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
        let zoned = !zoomed && self.zone_of(hwnd, options).is_some();
        let before = self.placed.borrow().get(&id(hwnd)).filter(|_| zoned).map(|(_, r)| (width(r), height(r)));
        self.waits.set(false);
        self.drag.replace(Some(Drag { window: id(hwnd), from: rect_of(hwnd), zoomed, moving: false, before, zone: None }));
        true
    }

    /// The mouse goes on with it. Called many times per second.
    pub fn go_on(&self, options: &TilingOptions) {
        let mut dragging = self.drag.borrow_mut();
        let Some(drag) = dragging.as_mut() else { return };
        let (p, hwnd) = (cursor(), window(drag.window));
        if !drag.moving {
            let now = rect_of(hwnd);
            let same = |a: i32, b: i32| (a - b).abs() <= 1;
            // One that filled the screen takes its own size when it is dragged.
            if !drag.zoomed && !(same(width(&now), width(&drag.from)) && same(height(&now), height(&drag.from))) {
                *dragging = None;
                return;
            }
            if (now.left - drag.from.left).abs() + (now.top - drag.from.top).abs() < 6 {
                return;
            }
            drag.moving = true;
            if let Some((w, h)) = drag.before {
                // Out of its zone, it is itself again.
                self.placed.borrow_mut().remove(&drag.window);
                give_size(hwnd, p, w, h);
            }
        }
        let Some(monitor) = monitor_at(p) else { return };
        let work = work_area(&monitor);
        let mut zone = if options.edges { at_edge(&work, (p.x, p.y), reach(&monitor)) } else { None };
        if zone.is_none() {
            self.waits.set(false);
        } else if self.waits.get() {
            zone = None;
        }
        if options.layouts
            && let Some(chosen) = self.pick(p, &monitor, &work)
        {
            zone = chosen;
        }
        let target = zone.map(|z| (z, if z == WHOLE { work } else { z.on(&work, gap(options, &monitor)) }));
        if target != drag.zone {
            if drag.zone.is_none() {
                // It grows from the window.
                let r = visible_frame(hwnd).unwrap_or(work);
                self.shown.set(RectF { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 });
                self.clock.wake();
            }
            drag.zone = target;
        }
        self.preview(drag, &monitor);
    }

    /// Whether the window being dragged filled the screen.
    pub fn was_zoomed(&self) -> bool {
        self.drag.borrow().as_ref().is_some_and(|d| d.zoomed)
    }

    /// The window has just come to another space with the mouse still at the side. Until it leaves it, letting go of the
    /// window only leaves it there.
    pub fn let_go_of_edge(&self) {
        self.waits.set(true);
        if let Some(drag) = self.drag.borrow_mut().as_mut() {
            drag.zone = None;
        }
        self.hide_preview();
    }

    /// The user let go of it. Returns the window, its zone and its monitor.
    pub fn end(&self) -> Option<(HWND, Zone, Option<Monitor>)> {
        let drag = self.drag.take()?;
        self.picker.replace(None).inspect(|p| {
            let _ = unsafe { DestroyWindow(p.hwnd) };
        });
        self.hide_preview();
        // Escape leaves the window where it was, and the button is still pressed.
        let given_up = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0 || GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 };
        let hwnd = window(drag.window);
        let Some((zone, _)) = drag.zone.filter(|_| !given_up) else {
            // While it is dragged Windows may keep the size it had at the start.
            if let Some((w, h)) = drag.before.filter(|(w, h)| drag.moving && !given_up && (width(&rect_of(hwnd)), height(&rect_of(hwnd))) != (*w, *h)) {
                give_size(hwnd, cursor(), w, h);
            }
            return None;
        };
        Some((hwnd, zone, monitor_at(cursor())))
    }

    /// The window goes somewhere else, and not to an edge.
    pub fn forget(&self) {
        self.drag.replace(None);
        if let Some(old) = self.picker.take() {
            let _ = unsafe { DestroyWindow(old.hwnd) };
        }
        self.hide_preview();
    }

    fn hide_preview(&self) {
        let hwnd = self.preview.take();
        self.glass.replace(None);
        if !hwnd.is_invalid() {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }

    /// Shows where the window would go, right under it.
    fn preview(&self, drag: &Drag, monitor: &Monitor) {
        let Some((_, target)) = drag.zone else { return self.hide_preview() };
        let elapsed = self.clock.frame();
        let mut r = self.shown.get();
        for (now, goal) in [(&mut r.left, target.left), (&mut r.top, target.top), (&mut r.right, target.right), (&mut r.bottom, target.bottom)] {
            *now = approach(*now, goal as f32, elapsed, 20.0, 0.6);
        }
        self.shown.set(r);
        self.clock.wake();
        let area = RECT { left: r.left.round() as i32, top: r.top.round() as i32, right: r.right.round() as i32, bottom: r.bottom.round() as i32 };
        if self.preview.get().is_invalid() {
            let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT | WS_EX_LAYERED;
            let Ok(hwnd) = create_window(PREVIEW, "", ex, WS_POPUP, area, None) else { return };
            let _ = unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA) };
            let theme = Theme::load(theme::Surface::System);
            let material = Material::new(hwnd);
            let style = MaterialStyle {
                kind: MaterialKind::Acrylic,
                tint: theme.colors.accent.alpha(1.0),
                tint_opacity: 34.0,
                luminosity: if theme.dark { 42.0 } else { 58.0 },
            };
            material.apply(&theme, &style, Shape::Bare(8.0), monitor.scale);
            self.glass.replace(Some(material));
            self.preview.set(hwnd);
        }
        let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
        let _ = unsafe { SetWindowPos(self.preview.get(), Some(window(drag.window)), area.left, area.top, width(&area), height(&area), flags) };
        if let Some(material) = &*self.glass.borrow() {
            material.resize(width(&area) as f32, height(&area) as f32);
        }
    }

    // The layouts at the top.

    /// Shows the layouts while the mouse is near the middle of the top. `None` when they are not there, and
    /// otherwise the zone under the mouse, if any.
    fn pick(&self, p: POINT, monitor: &Monitor, work: &RECT) -> Option<Option<Zone>> {
        let s = monitor.scale;
        let count = LAYOUTS.len() as f32;
        let (w, h) = (count * CELL.0 + (count - 1.0) * SPACE + 2.0 * PAD, CELL.1 + 2.0 * PAD);
        let middle = (monitor.rect.left + monitor.rect.right) / 2;
        let half = (w * s / 2.0) as i32;
        let area = RECT { left: middle - half, top: work.top + (8.0 * s) as i32, right: middle + half, bottom: work.top + ((8.0 + h) * s) as i32 };
        let shown = self.picker.borrow().as_ref().is_some_and(|k| k.monitor == *monitor);
        let room = (if shown { 28.0 } else { 0.0 } * s) as i32;
        let across = (area.left - room..area.right + room).contains(&p.x);
        let inside = across && p.y < if shown { area.bottom + room } else { work.top + (14.0 * s) as i32 };
        if !inside {
            if let Some(old) = self.picker.take() {
                let _ = unsafe { DestroyWindow(old.hwnd) };
            }
            return None;
        }
        if !shown {
            if let Some(old) = self.picker.take() {
                let _ = unsafe { DestroyWindow(old.hwnd) };
            }
            match self.open_picker(monitor, area) {
                Ok(picker) => drop(self.picker.replace(Some(picker))),
                Err(e) => {
                    log!("layouts: {e}");
                    return None;
                }
            }
        }
        let picker = self.picker.borrow();
        let picker = picker.as_ref()?;
        let at = ((p.x - area.left) as f32, (p.y - area.top) as f32);
        let chosen = LAYOUTS.iter().enumerate().find_map(|(i, zones)| {
            let zone = zones.iter().position(|z| contains(&z.within(layout_at(i, s)), at.0, at.1))?;
            Some((i, zone))
        });
        if picker.chosen.replace(chosen) != chosen {
            self.draw_picker(picker);
        }
        // At the very top it is still the whole screen.
        if chosen.is_none() && p.y < work.top + reach(monitor) {
            return None;
        }
        Some(chosen.map(|(i, z)| LAYOUTS[i][z]))
    }

    fn open_picker(&self, monitor: &Monitor, area: RECT) -> Result<Picker> {
        if self.gfx.borrow().is_none() {
            self.gfx.replace(Some(Gfx::new()?));
        }
        let gfx = self.gfx.borrow();
        let gfx = gfx.as_ref().expect("just made");
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(PICKER, "", ex, WS_POPUP, area, None)?;
        let theme = Theme::load(theme::Surface::System);
        let material = Material::new(hwnd);
        let applied = material.apply(&theme, &theme.menu.material, Shape::Floating(theme.menu.radius), monitor.scale);
        material.resize(width(&area) as f32, height(&area) as f32);
        let surface = Surface::new(gfx, hwnd, width(&area) as u32, height(&area) as u32, true)?;
        let picker = Picker { hwnd, surface, applied, _material: material, monitor: *monitor, area, chosen: Cell::default() };
        self.draw_picker(&picker);
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Ok(picker)
    }

    fn draw_picker(&self, picker: &Picker) {
        let theme = Theme::load(theme::Surface::System);
        let s = picker.monitor.scale;
        let drawn = picker.surface.draw(|c| {
            picker.applied.draw(c, width(&picker.area) as f32, height(&picker.area) as f32);
            for (i, zones) in LAYOUTS.iter().enumerate() {
                for (z, zone) in zones.iter().enumerate() {
                    let r = inset(zone.within(layout_at(i, s)), 1.5 * s, 1.5 * s);
                    let hot = picker.chosen.get() == Some((i, z));
                    let color = if hot { theme.colors.accent.alpha(1.0) } else { theme.colors.text.alpha(0.16) };
                    c.fill_round(r, 3.0 * s, color);
                    c.stroke_round(r, 3.0 * s, s.floor().max(1.0), if hot { Color::rgb(255, 255, 255).alpha(0.35) } else { theme.colors.text.alpha(0.22) });
                }
            }
            Ok(())
        });
        if let Err(e) = drawn {
            log!("layouts: {e}");
        }
    }
}

/// Where a layout is drawn in the picker.
fn layout_at(index: usize, s: f32) -> RectF {
    rect((PAD + index as f32 * (CELL.0 + SPACE)) * s, PAD * s, CELL.0 * s, CELL.1 * s)
}

fn gap(options: &TilingOptions, monitor: &Monitor) -> i32 {
    (options.gap * monitor.scale).round() as i32
}

/// Changes the size of a window with the mouse at the same point of its title.
fn give_size(hwnd: HWND, p: POINT, w: i32, h: i32) {
    let r = rect_of(hwnd);
    let along = (p.x - r.left) as f32 / width(&r).max(1) as f32;
    let left = p.x - (w as f32 * along).round() as i32;
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    let _ = unsafe { SetWindowPos(hwnd, None, left, r.top, w, h, flags) };
}

pub fn can_change_size(hwnd: HWND) -> bool {
    WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32).contains(WS_THICKFRAME)
}

/// The rectangle that leaves the visible part of a window at `r`: it has an invisible border to resize it.
fn with_border(hwnd: HWND, r: &RECT) -> RECT {
    let (outer, seen) = (rect_of(hwnd), visible_frame(hwnd).unwrap_or(*r));
    RECT {
        left: r.left - (seen.left - outer.left),
        top: r.top - (seen.top - outer.top),
        right: r.right + (outer.right - seen.right),
        bottom: r.bottom + (outer.bottom - seen.bottom),
    }
}

/// Where a maximized window goes back to.
pub fn before_zoom(hwnd: HWND) -> RECT {
    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let known = unsafe { GetWindowPlacement(hwnd, &mut placement) }.is_ok();
    if known { placement.rcNormalPosition } else { RECT::default() }
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCACTIVATE => stay_active(hwnd, l),
            // The window under the mouse is the one being dragged.
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
