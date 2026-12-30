//! The sets that wait at the side of a monitor in stage mode: live pictures of their windows, turned towards the
//! middle, with the icons of their applications. One window for each monitor.

use crate::model::Id;
use crate::scene::Slot;
use crate::sheet::{Card, Pose, Poses, Sheet};
use crate::stage::{pictured, sets_the_pace};
use crate::windows_now::{hwnd as window, rect_of};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use velora_core::anim::{Clock, Spring};
use velora_core::backdrop::Monitor;
use velora_core::gfx::{Bitmap, Canvas, Gfx, RectF, Surface, contains, rect};
use velora_core::miniature::{ROUND, has_dark_title};
use velora_core::shell::images::ImageLoader;
use velora_core::theme::{self, Color, Theme};
use velora_core::thumbnail::Thumbnail;
use velora_core::ui::{Fonts, inset};
use velora_core::win::*;
use velora_core::{ipc, log, shadow};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, InvalidateRect, RGN_OR, SetWindowRgn, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Side");
const PAD: PCWSTR = w!("Velora.Side.Pad");
const MSG_ICON: u32 = WM_APP + 1;

/// More would be too small to tell one from another.
const MOST: usize = 6;
/// Windows of a set that are seen, one behind another.
const DEEP: usize = 3;
/// In device-independent pixels: around the pictures, between two sets, and between a window and the one behind.
const EDGE: f32 = 20.0;
const BETWEEN: f32 = 40.0;
const STEP: f32 = 7.0;
const ICON: f32 = 28.0;

/// Where a set goes, on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub windows: Vec<Id>,
    pub place: RectF,
    /// There is no room for it.
    pub hidden: bool,
    pub cards: Vec<(Id, Pose)>,
}

/// The width of the side of a monitor, in pixels.
pub fn column(monitor: &Monitor) -> f32 {
    (ipc::stage_column(width(&monitor.rect) as f32 / monitor.scale) * monitor.scale).round()
}

/// `work` is the part of the monitor for windows, which only counts from top to bottom. `size` is that of each window.
pub fn seats(monitor: &Monitor, work: &RECT, slots: &[Slot], size: impl Fn(Id) -> (f32, f32)) -> Vec<Seat> {
    let (s, wide) = (monitor.scale, column(monitor));
    let (w, tall) = (wide - 2.0 * EDGE * s, height(work) as f32);
    let h = (w * 0.64).round();
    let pitch = h + BETWEEN * s;
    let room = (((tall - 16.0 * s) / pitch) as usize).clamp(1, MOST);
    let shown = slots.len().min(room);
    let top = (work.top as f32 + (tall - shown as f32 * pitch + (BETWEEN - 12.0) * s) / 2.0).round();
    let seat = |(i, slot): (usize, &Slot)| {
        let place = rect(monitor.rect.left as f32 + EDGE * s, top + i.min(shown - 1) as f32 * pitch, w, h);
        let hidden = i >= shown;
        let deep = (slot.windows.len().min(DEEP) - 1) as f32 * STEP * s;
        let card = |(j, id): (usize, &Id)| {
            let (across, down) = size(*id);
            let zoom = ((w - deep) / across.max(1.0)).min((h - deep) / down.max(1.0));
            let (cw, ch) = ((across * zoom).round(), (down * zoom).round());
            let behind = j.min(DEEP - 1) as f32 * STEP * s;
            let (x, y) = (place.left + (w - cw - deep) / 2.0 + behind, place.bottom - (h - ch - deep) / 2.0 - ch - behind);
            (*id, Pose { r: rect(x.round(), y.round(), cw, ch), turn: 1.0, opacity: if hidden || j >= DEEP { 0.0 } else { 1.0 }, round: ROUND * s })
        };
        Seat { windows: slot.windows.clone(), place, hidden, cards: slot.windows.iter().enumerate().map(card).collect() }
    };
    slots.iter().enumerate().map(seat).collect()
}

/// What the user asks for with the mouse.
pub enum Act {
    /// Put the set of a window in the middle.
    Bring(Id),
    /// Add it to what there is there. It comes from where the user has left it.
    Gather(Id, Poses),
}

/// An application of a set.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub icon: String,
    pub name: String,
}

enum Picture {
    Card(Card),
    Plain(Thumbnail),
}

struct Entry {
    seat: Seat,
    faces: Vec<Face>,
    pictures: Vec<(Id, Picture)>,
    top: Spring,
    /// How much of it there is, and how much the mouse calls it.
    there: Spring,
    near: Spring,
    /// How much of their shadow there is: the one they had on their way was another.
    shade: Spring,
    /// Its windows are still on their way, and someone else shows them.
    waits: bool,
}

struct View {
    gfx: Rc<Gfx>,
    sheet: Option<Sheet>,
    surface: Surface,
    fonts: Fonts,
}

#[derive(Clone, Copy)]
struct Press {
    entry: usize,
    from: (f32, f32),
    moved: bool,
}

pub struct Side {
    /// What is seen, which the mouse goes through.
    hwnd: HWND,
    /// Over it, without anything to be seen, and only where there is a set: it answers to the mouse.
    pad: HWND,
    monitor: Monitor,
    view: RefCell<View>,
    entries: RefCell<Vec<Entry>>,
    loader: ImageLoader,
    icons: RefCell<HashMap<String, Option<Bitmap>>>,
    /// How far it is out of the screen, from 0 to 1, and where it goes.
    out: Cell<Spring>,
    leaves: Cell<bool>,
    clock: Clock,
    pointer: Cell<(f32, f32)>,
    press: Cell<Option<Press>>,
    listener: Box<dyn Fn(Act)>,
}

impl Side {
    pub fn new(gfx: &Rc<Gfx>, monitor: Monitor, listener: Box<dyn Fn(Act)>) -> Result<Rc<Self>> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        register_class(PAD, WNDCLASS_STYLES(0), Some(wndproc));
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, "Velora Side", ex | WS_EX_LAYERED | WS_EX_TRANSPARENT, WS_POPUP, monitor.rect, None)?;
        unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)? };
        let pad = create_window(PAD, "", ex, WS_POPUP, monitor.rect, None)?;
        let theme = Theme::load(theme::Surface::System);
        let (wide, tall) = (column(&monitor) as u32, height(&monitor.rect) as u32);
        let mut surface = Surface::detached(gfx, wide, tall, true)?;
        let whole = rect(0.0, 0.0, width(&monitor.rect) as f32, tall as f32);
        let made = Sheet::new(gfx, hwnd, &surface, true, &[whole], 0);
        let sheet = match made {
            Ok(sheet) => Some(sheet),
            Err(e) => {
                log!("side: plain pictures: {e}");
                surface = Surface::new(gfx, hwnd, wide, tall, true)?;
                None
            }
        };
        let side = Rc::new(Self {
            hwnd,
            pad,
            monitor,
            view: RefCell::new(View { sheet, surface, fonts: Fonts::new(gfx, &theme, monitor.scale)?, gfx: gfx.clone() }),
            entries: RefCell::default(),
            loader: ImageLoader::new(hwnd, MSG_ICON, 1),
            icons: RefCell::default(),
            out: Cell::new(Spring::at(1.0)),
            leaves: Cell::new(true),
            clock: Clock::default(),
            pointer: Cell::new((-1.0, -1.0)),
            press: Cell::default(),
            listener,
        });
        for hwnd in [hwnd, pad] {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&side) as isize) };
        }
        Ok(side)
    }

    /// Takes the sets there are now. Those with a window in `flying` are not seen until [`Side::land`].
    pub fn update(&self, seats: Vec<Seat>, faces: impl Fn(&Seat) -> Vec<Face>, flying: &[Id]) {
        let view = self.view.borrow();
        let mut before = self.entries.take();
        let mut entries = Vec::new();
        for seat in seats {
            let old = before.iter().position(|e| e.seat.windows.iter().any(|w| seat.windows.contains(w))).map(|at| before.swap_remove(at));
            let waits = seat.windows.iter().any(|w| flying.contains(w));
            let (mut pictures, top, there, near, shade) = match old {
                Some(old) => (old.pictures, old.top, old.there, old.near, old.shade),
                None => (Vec::new(), Spring::at(seat.place.top), Spring::at(if waits { 1.0 } else { 0.0 }), Spring::default(), Spring::default()),
            };
            pictures.retain(|(id, picture)| {
                let stays = seat.windows.contains(id);
                if let (false, Picture::Card(card)) = (stays, picture) {
                    card.take_off();
                }
                stays
            });
            for id in seat.windows.iter().filter(|id| !pictures.iter().any(|(p, _)| p == *id)).collect::<Vec<_>>() {
                let size = seat.cards.iter().find(|(c, _)| c == id).map_or((16.0, 10.0), |(_, p)| (p.r.right - p.r.left, p.r.bottom - p.r.top));
                pictures.extend(self.picture(&view, *id, size).map(|p| (*id, p)));
            }
            let faces = faces(&seat);
            for face in &faces {
                self.icons.borrow_mut().entry(face.icon.clone()).or_insert_with(|| {
                    self.loader.request_name(&face.icon, (ICON * self.monitor.scale).round() as u32, true);
                    None
                });
            }
            entries.push(Entry { seat, faces, pictures, top, there, near, shade: if waits { Spring::default() } else { shade }, waits });
        }
        for (_, picture) in before.iter().flat_map(|e| &e.pictures) {
            if let Picture::Card(card) = picture {
                card.take_off();
            }
        }
        // The first window of each set goes over the others.
        for entry in &mut entries {
            for id in entry.seat.windows.iter().rev() {
                if let Some((_, Picture::Card(card))) = entry.pictures.iter_mut().find(|(p, _)| p == id) {
                    card.raise(None);
                }
            }
        }
        drop(view);
        self.entries.replace(entries);
        self.press.set(None);
        self.shape();
        self.clock.wake();
        // At once: whoever takes them from here is already showing them, and they would be seen twice.
        self.paint();
    }

    /// `size` is that of the picture.
    fn picture(&self, view: &View, id: Id, size: (f32, f32)) -> Option<Picture> {
        let hwnd = window(id);
        let thumbnail = Thumbnail::new(self.hwnd, hwnd)?;
        let Some(sheet) = &view.sheet else { return Some(Picture::Plain(thumbnail)) };
        let now = rect_of(hwnd);
        let (_, cut) = pictured(hwnd, &now, &now, thumbnail.size()?, true);
        let card = sheet.add(hwnd, cut, Some(0), Some(size)).inspect_err(|e| log!("side: picture: {e}")).ok()?;
        // As if it was a window of that size, with corners like those of the picture.
        let soft = shadow::of_window(size, self.monitor.scale * ROUND / 8.0, has_dark_title(hwnd));
        if let Err(e) = sheet.cast(&view.gfx, &card, size, Some(&soft)) {
            log!("side: shadow: {e}");
        }
        Some(Picture::Card(card))
    }

    /// The windows that were on their way are at the side, and it shows them itself.
    pub fn land(&self) {
        let waited = self.entries.borrow_mut().iter_mut().fold(false, |any, e| std::mem::take(&mut e.waits) | any);
        if waited {
            self.paint();
            self.wake();
        }
    }

    /// Goes out of the screen, or comes back.
    pub fn leave(&self, leaves: bool) {
        if self.leaves.replace(leaves) == leaves {
            return;
        }
        if leaves {
            let _ = unsafe { ShowWindow(self.pad, SW_HIDE) };
        } else {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            for hwnd in [self.hwnd, self.pad] {
                let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
            }
        }
        self.wake();
    }

    /// Without moving, because something else takes its place.
    pub fn show_now(&self, on: bool) {
        self.leaves.set(!on);
        self.out.set(Spring::at(if on { 0.0 } else { 1.0 }));
        if on {
            self.paint();
        }
        for hwnd in [self.hwnd, self.pad] {
            let _ = unsafe { ShowWindow(hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
        }
    }

    pub fn is_out(&self) -> bool {
        self.leaves.get()
    }

    /// The user has something of it in the hand.
    pub fn is_held(&self) -> bool {
        self.press.get().is_some()
    }

    /// Whether a point of the screen is over the sets, if they are there.
    pub fn is_over(&self, p: POINT) -> bool {
        !self.leaves.get() && self.is_in_column(p)
    }

    pub fn is_in_column(&self, p: POINT) -> bool {
        let r = self.monitor.rect;
        (r.left..r.left + column(&self.monitor) as i32).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
    }

    pub fn monitor(&self) -> &Monitor {
        &self.monitor
    }

    fn wake(&self) {
        self.clock.wake();
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Only the sets answer to the mouse. The rest is of the desktop, or of the window that is there.
    fn shape(&self) {
        unsafe {
            let whole = CreateRectRgn(0, 0, 0, 0);
            let more = 14.0 * self.monitor.scale;
            for entry in self.entries.borrow().iter().filter(|e| !e.seat.hidden) {
                let r = inset(self.local(&entry.seat.place), -more, -more);
                let one = CreateRectRgn(r.left as i32, r.top as i32, r.right as i32, (r.bottom + 4.0 * self.monitor.scale) as i32);
                CombineRgn(Some(whole), Some(whole), Some(one), RGN_OR);
                let _ = DeleteObject(one.into());
            }
            SetWindowRgn(self.pad, Some(whole), false);
        }
    }

    fn local(&self, r: &RectF) -> RectF {
        let (x, y) = (self.monitor.rect.left as f32, self.monitor.rect.top as f32);
        RectF { left: r.left - x, top: r.top - y, right: r.right - x, bottom: r.bottom - y }
    }

    /// Moves everything a little. Whether there is more to come.
    fn step(&self) -> bool {
        const PULL: f32 = 17.0;
        let elapsed = self.clock.frame();
        let mut out = self.out.get();
        let goal = if self.leaves.get() { 1.0 } else { 0.0 };
        out.go(goal, elapsed, PULL, 0.002);
        self.out.set(out);
        let mut moving = out != Spring::at(goal);
        let over = self.hit(self.pointer.get());
        for (i, entry) in self.entries.borrow_mut().iter_mut().enumerate() {
            let near = if over == Some(i) && self.press.get().is_none_or(|p| !p.moved) { 1.0 } else { 0.0 };
            for (spring, goal, least) in [(&mut entry.top, entry.seat.place.top, 0.3), (&mut entry.there, if entry.seat.hidden { 0.0 } else { 1.0 }, 0.004), (&mut entry.near, near, 0.004), (&mut entry.shade, if entry.waits { 0.0 } else { 1.0 }, 0.004)] {
                spring.go(goal, elapsed, PULL, least);
                moving |= *spring != Spring::at(goal);
            }
        }
        moving
    }

    /// Where a window of a set is seen now, from the corner of the monitor.
    fn pose_now(&self, i: usize, entry: &Entry, pose: &Pose) -> Pose {
        let place = self.local(&entry.seat.place);
        let down = entry.top.value - entry.seat.place.top;
        let mut middle = ((place.left + place.right) / 2.0, (place.top + place.bottom) / 2.0 + down);
        let (mut size, mut turn) = (1.0 + 0.06 * entry.near.value, 1.0 - 0.5 * entry.near.value);
        if let Some(press) = self.press.get().filter(|p| p.moved && p.entry == i) {
            // The further from the side, the larger and the straighter.
            let (x, y) = self.pointer.get();
            let wide = column(&self.monitor);
            let far = ((x - wide * 0.6) / (wide * 1.6)).clamp(0.0, 1.0);
            (size, turn) = (1.0 + 1.1 * far, 1.0 - far);
            middle = (middle.0 + x - press.from.0, middle.1 + y - press.from.1);
        }
        let r = self.local(&pose.r);
        let old = ((place.left + place.right) / 2.0, (place.top + place.bottom) / 2.0);
        let around = |v: f32, old: f32, new: f32| new + (v - old) * size;
        let r = RectF { left: around(r.left, old.0, middle.0), top: around(r.top, old.1, middle.1), right: around(r.right, old.0, middle.0), bottom: around(r.bottom, old.1, middle.1) };
        Pose { r, turn: turn * pose.turn, opacity: pose.opacity * entry.there.value, round: pose.round * size }
    }

    fn paint(&self) {
        let moving = self.step();
        self.clock.keep(moving);
        let away = -(self.out.get().value * column(&self.monitor) * 1.15).round();
        let view = self.view.borrow();
        let entries = self.entries.borrow();
        for (i, entry) in entries.iter().enumerate() {
            for (id, picture) in &entry.pictures {
                let Some((_, pose)) = entry.seat.cards.iter().find(|(c, _)| c == id) else { continue };
                let mut now = self.pose_now(i, entry, pose);
                if entry.waits {
                    now.opacity = 0.0;
                }
                match picture {
                    Picture::Card(card) => {
                        card.shade(entry.shade.value);
                        card.pose(&now);
                    }
                    Picture::Plain(plain) if now.opacity > 0.0 => plain.show(RectF { left: now.r.left + away, right: now.r.right + away, ..now.r }, now.opacity),
                    Picture::Plain(plain) => plain.hide(),
                }
            }
        }
        let s = self.monitor.scale;
        let drawn = view.surface.draw_at_once(|c| {
            for (i, entry) in entries.iter().enumerate().filter(|(_, e)| !e.waits) {
                self.draw_faces(c, &view, i, entry, if view.sheet.is_some() { 0.0 } else { away }, s);
            }
            Ok(())
        });
        if let Err(e) = drawn {
            log!("side: {e}");
        }
        if let Some(sheet) = &view.sheet {
            sheet.slide(away);
            sheet.commit();
        }
        if self.leaves.get() && !moving {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        } else if moving {
            if !sets_the_pace() {
                let _ = unsafe { DwmFlush() };
            }
            let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        }
    }

    /// The icons of the applications, at the foot of the first window, and their names when the mouse is there.
    fn draw_faces(&self, c: &Canvas, view: &View, i: usize, entry: &Entry, dx: f32, s: f32) {
        let Some((_, first)) = entry.seat.cards.first() else { return };
        let now = self.pose_now(i, entry, first);
        let held = self.press.get().is_some_and(|p| p.moved && p.entry == i);
        if now.opacity <= 0.01 || held {
            return;
        }
        let (size, lap) = ((ICON * s).round(), if view.sheet.is_some() { 0.6 } else { 0.0 });
        let (mut x, y) = ((now.r.left + dx - 5.0 * s).round(), (now.r.bottom - size * lap).round());
        let icons = self.icons.borrow();
        for face in entry.faces.iter().take(DEEP) {
            if let Some(Some(icon)) = icons.get(&face.icon) {
                c.image(icon, rect(x, y, size, size), now.opacity);
            }
            x += size * 0.82;
        }
        let near = entry.near.value * now.opacity;
        let names: Vec<&str> = entry.faces.iter().map(|f| f.name.as_str()).collect();
        let right = column(&self.monitor) - 6.0 * s;
        let Ok(layout) = view.gfx.layout(&names.join(", "), &view.fonts.small, (right - x - 22.0 * s).max(1.0), 20.0 * s) else { return };
        if near > 0.01 {
            let (left, wide) = (x + 6.0 * s, velora_core::gfx::measure(&layout).0.min(right - x - 22.0 * s));
            let pill = rect(left, y + size - 21.0 * s, wide + 14.0 * s, 20.0 * s);
            c.fill_round(pill, 5.0 * s, Color::rgb(20, 22, 26).alpha(0.78 * near));
            c.text(&layout, (left + 7.0 * s).round(), pill.top, Color::rgb(255, 255, 255).faded(near));
        }
    }

    // The mouse.

    fn hit(&self, (x, y): (f32, f32)) -> Option<usize> {
        let more = 10.0 * self.monitor.scale;
        self.entries.borrow().iter().position(|e| !e.seat.hidden && contains(&inset(self.local(&e.seat.place), -more, -more), x, y))
    }

    fn on_move(&self, at: (f32, f32)) {
        self.pointer.set(at);
        if let Some(mut press) = self.press.get().filter(|p| !p.moved) {
            let far = unsafe { GetSystemMetrics(SM_CXDRAG) } as f32 * 1.5;
            if (at.0 - press.from.0).abs() > far || (at.1 - press.from.1).abs() > far {
                press.moved = true;
                self.press.set(Some(press));
            }
        }
        let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.pad, dwHoverTime: 0 };
        let _ = unsafe { TrackMouseEvent(&mut track) };
        self.wake();
    }

    fn on_press(&self, at: (f32, f32)) {
        self.pointer.set(at);
        if let Some(entry) = self.hit(at) {
            self.press.set(Some(Press { entry, from: at, moved: false }));
            unsafe { SetCapture(self.pad) };
        }
    }

    fn on_release(&self, at: (f32, f32)) {
        self.pointer.set(at);
        let Some(press) = self.press.get() else { return };
        let act = {
            let entries = self.entries.borrow();
            let Some(entry) = entries.get(press.entry) else { return self.let_go() };
            let first = entry.seat.windows[0];
            let (x, y) = (self.monitor.rect.left as f32, self.monitor.rect.top as f32);
            let here = || -> Poses {
                let seen = |(id, pose): &(Id, Pose)| {
                    let now = self.pose_now(press.entry, entry, pose);
                    (*id, Pose { r: RectF { left: now.r.left + x, top: now.r.top + y, right: now.r.right + x, bottom: now.r.bottom + y }, ..now })
                };
                entry.seat.cards.iter().map(seen).collect()
            };
            match press.moved {
                true if at.0 > column(&self.monitor) => Some(Act::Gather(first, here())),
                true => None,
                false if self.hit(at) != Some(press.entry) => None,
                false if key_down(VK_SHIFT.0) => Some(Act::Gather(first, Poses::new())),
                false => Some(Act::Bring(first)),
            }
        };
        self.let_go();
        if let Some(act) = act {
            (self.listener)(act);
        }
    }

    fn let_go(&self) {
        self.press.set(None);
        let _ = unsafe { ReleaseCapture() };
        self.wake();
    }

    #[cfg(debug_assertions)]
    pub fn describe(&self) -> String {
        let seats: Vec<_> = self.entries.borrow().iter().map(|e| (e.seat.windows.clone(), e.faces.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), e.waits)).collect();
        format!("{:?} out={:.2} {seats:?}", self.hwnd, self.out.get().value)
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        unsafe {
            for hwnd in [self.pad, self.hwnd] {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Side;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // What the user asks for may take this one away.
        Rc::increment_strong_count(raw);
        let side = Rc::from_raw(raw);
        let at = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                if hwnd == side.hwnd {
                    side.paint();
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => side.on_move(at()),
            WM_MOUSELEAVE => {
                side.pointer.set((-1.0, -1.0));
                side.wake();
            }
            WM_LBUTTONDOWN => side.on_press(at()),
            WM_LBUTTONUP => side.on_release(at()),
            WM_CAPTURECHANGED if side.press.get().is_some() => {
                side.press.set(None);
                side.wake();
            }
            MSG_ICON => {
                let image = ImageLoader::receive(l);
                let bitmap = side.view.borrow().gfx.bitmap(&image.pixels).ok();
                side.icons.borrow_mut().insert(image.key, bitmap);
                side.wake();
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(w: i32, h: i32, scale: f32) -> (Monitor, RECT) {
        let rect = RECT { left: 0, top: 0, right: w, bottom: h };
        let work = RECT { top: (32.0 * scale) as i32, bottom: h - (64.0 * scale) as i32, ..rect };
        (Monitor { rect, scale, primary: true }, work)
    }

    fn slots(sizes: &[usize]) -> Vec<Slot> {
        let mut next = 0;
        sizes.iter().map(|n| Slot { windows: (0..*n).map(|_| { next += 1; next }).collect() }).collect()
    }

    #[test]
    fn sets_are_in_the_middle_of_the_side_and_do_not_touch() {
        for (w, h, scale) in [(3840, 2160, 1.5), (1920, 1080, 1.0), (1366, 768, 1.0), (2880, 1800, 2.0)] {
            let (m, work) = monitor(w, h, scale);
            for n in 1..9 {
                let seats = seats(&m, &work, &slots(&vec![1; n]), |_| (1600.0, 1000.0));
                let shown: Vec<&Seat> = seats.iter().filter(|s| !s.hidden).collect();
                assert!(!shown.is_empty() && shown.len() <= MOST, "{w}: {}", shown.len());
                assert!(shown.windows(2).all(|p| p[0].place.bottom + 20.0 * scale < p[1].place.top));
                let (first, last) = (shown[0].place.top - work.top as f32, work.bottom as f32 - shown[shown.len() - 1].place.bottom);
                assert!(first > 0.0 && last > 0.0 && (first - last).abs() < 20.0 * scale, "{w}x{h} {n}: {first} {last}");
                assert!(shown.iter().all(|s| s.place.left > 0.0 && s.place.right < column(&m)));
                // The others are there, without being seen.
                assert!(seats.len() == n && seats.iter().filter(|s| s.hidden).all(|s| s.cards[0].1.opacity == 0.0));
            }
        }
    }

    #[test]
    fn windows_keep_their_shape_and_go_one_behind_another() {
        let (m, work) = monitor(3840, 2160, 1.5);
        let size = |id: Id| if id == 1 { (2000.0, 1000.0) } else { (600.0, 1200.0) };
        let seat = seats(&m, &work, &slots(&[5]), size).remove(0);
        for (id, pose) in &seat.cards {
            let (w, h) = (pose.r.right - pose.r.left, pose.r.bottom - pose.r.top);
            assert!((w / h - size(*id).0 / size(*id).1).abs() < 0.05, "{id}");
            assert!(pose.r.left >= seat.place.left - 1.0 && pose.r.right <= seat.place.right + 1.0 && pose.r.top >= seat.place.top - 1.0 && pose.r.bottom <= seat.place.bottom + 1.0, "{id}: {pose:?}");
        }
        let seen: Vec<f32> = seat.cards.iter().map(|(_, p)| p.opacity).collect();
        assert_eq!(seen, [1.0, 1.0, 1.0, 0.0, 0.0]);
        assert!(seat.cards[2].1.r.left > seat.cards[1].1.r.left && seat.cards[2].1.r.top < seat.cards[1].1.r.top);
    }
}
