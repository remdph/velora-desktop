//! What is seen while windows move: live pictures of them over the desktop, instead of the windows themselves.
//!
//! The real ones are put in their place behind, at once, so no program has to redraw or keep up.

use crate::arrange::arrange;
use crate::model::{Id, MOST, Model};
use crate::sheet::{Card, Look, Pose, Poses, Sheet, Small};
use crate::side::shadow_of;
use crate::windows_now::{hwnd as window, id, loose, parts_of, rect_of, unpack};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use velora_core::anim::{Clock, Spring};
use velora_core::backdrop::{self, Monitor, bounds, monitors};
use velora_core::config::Config;
use velora_core::gfx::{Bitmap, Canvas, Font, Gfx, RectF, Surface, contains, rect};
use velora_core::i18n::tr;
use velora_core::miniature::{self, ROUND, has_dark_title};
use velora_core::{ipc, log};
use velora_core::shadow::{self, Cast};
use velora_core::theme::{self, Color, Theme};
use velora_core::thumbnail::Thumbnail;
use velora_core::ui::{Fonts, inset};
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, FillRect, HBRUSH, HDC, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const BACK: PCWSTR = w!("Velora.Spaces.Back");
const GLASS: PCWSTR = w!("Velora.Spaces.Glass");

/// In device-independent pixels.
const TILE: f32 = 92.0;
const LABEL: f32 = 28.0;
const TOP: f32 = 14.0;
const CAPTION: f32 = 34.0;
/// Between a space and the next one while they slide.
const BETWEEN: f32 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Hidden,
    /// From one space to another.
    Sliding,
    /// Every window and every space.
    Overview,
    /// Windows go back to their places.
    Leaving,
    /// In stage mode, some go to the side and others come to the middle.
    Shifting,
    /// What to put beside a window that has just taken a side.
    Beside,
}

impl Mode {
    /// It ends by itself, with every window in its place.
    pub fn is_passing(self) -> bool {
        matches!(self, Self::Sliding | Self::Leaving | Self::Shifting)
    }
}

/// Something under the mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Window(Id),
    Space(usize),
    RemoveSpace(usize),
    AddSpace,
}

/// What the user chose, for who put this on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// Go to a window.
    Window(Id),
    Space(usize),
    AddSpace,
    RemoveSpace(usize),
    /// Take a window to a space. One past the last asks for a new one.
    Send(Id, usize),
    Close(Id),
    /// Put a window in the free side.
    Beside(Id),
    Leave,
    /// Not a choice either: another window has come to the front, which may be of another space.
    Lost,
    /// Not a choice: what the mouse had set in motion has stopped, and meanwhile the user may have gone somewhere.
    Still,
}

/// The picture of a window, on the sheet or as a plain thumbnail.
enum Picture {
    Card(Card),
    Plain(Thumbnail),
}

enum SmallPicture {
    /// It only has to last.
    Sheet(Small),
    Plain(Thumbnail),
}

struct Item {
    part: HWND,
    owner: Id,
    /// `None` for those that stay on screen whatever the space.
    space: Option<usize>,
    monitor: usize,
    /// Where the window goes on screen, and where it was the last time it was looked at.
    place: RECT,
    seen: RECT,
    /// It takes another size while everything moves.
    resizes: bool,
    /// The user is holding it, so it is wherever the mouse takes it.
    held: bool,
    /// Place of the picture on the glass when the window is at home.
    home: RectF,
    shown: RectF,
    goal: RectF,
    /// The movement of each side.
    sides: [Spring; 4],
    /// How much it is turned and how much of it is seen, which only changes in stage mode, and where both go.
    pose: [Spring; 2],
    pose_goal: [f32; 2],
    /// How much it is the window in use, whose shadow is another.
    used: Spring,
    /// Of the picture as Windows gives it, and the part of it that is shown when it is not all.
    size: (i32, i32),
    cut: Option<RECT>,
    picture: Picture,
    /// Scale of its monitor, and whether its title is dark. `None` when it has no frame, and Windows gives it no shadow.
    shadow: Option<(f32, bool)>,
    /// It is maximized: in its place it has neither shadow nor curves. They come as it becomes smaller.
    flat: bool,
    /// The one in the row of spaces.
    small: Option<SmallPicture>,
}

struct View {
    gfx: Gfx,
    theme: Theme,
    /// Of each monitor, which may have a scale of its own.
    fonts: Vec<Fonts>,
    /// Before the surface, which it shows.
    sheet: Option<Sheet>,
    surface: Surface,
    /// The wallpaper of each monitor, small.
    papers: Vec<Bitmap>,
}

impl View {
    fn font(&self, monitor: usize, strong: bool) -> &Font {
        // One that has just come has none of its own until the next time.
        let fonts = self.fonts.get(monitor).unwrap_or(&self.fonts[0]);
        if strong { &fonts.strong } else { &fonts.text }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    window: Id,
    from: (f32, f32),
    moved: bool,
    /// Which part of the window is under the mouse, from 0 to 1 across and down.
    grip: (f32, f32),
    /// How large it is now, being 1 its real size, and how large it is among the others.
    size: Spring,
    full: f32,
}

/// How a window is seen at the side at this moment, if it is there or on its way.
type AskSeat = Box<dyn Fn(Id) -> Option<Pose>>;

pub struct Stage {
    back: HWND,
    glass: HWND,
    view: RefCell<Option<View>>,
    monitors: RefCell<Vec<Monitor>>,
    whole: Cell<RECT>,
    /// Two for each monitor, when there is no sheet.
    desktop: RefCell<Vec<Thumbnail>>,
    items: RefCell<Vec<Item>>,
    titles: RefCell<Vec<(Id, String)>>,
    pub mode: Cell<Mode>,
    /// The space in the middle, and the one it goes to.
    at: Cell<Spring>,
    goal: Cell<f32>,
    count: Cell<usize>,
    /// How many of them have their place in the row at the top. It has a fraction while a new one comes.
    grown: Cell<Spring>,
    /// How much of the overview is there, from 0 to 1.
    open: Cell<f32>,
    clock: Clock,
    /// Height of the status bar, in device-independent pixels.
    bar: Cell<f32>,
    /// Room that the dock takes at the bottom, in the same.
    dock: Cell<ipc::Room>,
    /// The dock knows that the overview is here.
    told: Cell<bool>,
    running: Cell<bool>,
    pointer: Cell<(f32, f32)>,
    hover: Cell<Option<Spot>>,
    /// Chosen with the keyboard.
    selected: Cell<Option<Id>>,
    /// The glass is being put in its place among the other windows.
    rising: Cell<bool>,
    drag: Cell<Option<Drag>>,
    /// A window on its way into the picture of a space.
    dropped: Cell<Option<(Id, usize)>>,
    /// The picture of a window that has just gone to another space, where it was left. The new one of Windows takes a
    /// moment to have something in it.
    landed: RefCell<Option<(Vec<Item>, Instant, usize)>>,
    opening: Cell<Spring>,
    /// The free side, in `Mode::Beside`.
    free: Cell<RectF>,
    listener: Box<dyn Fn(Choice)>,
    seats: RefCell<Option<AskSeat>>,
}

impl Stage {
    pub fn new(listener: Box<dyn Fn(Choice)>) -> Result<Rc<Self>> {
        register_class(BACK, WNDCLASS_STYLES(0), Some(back_proc));
        register_class(GLASS, CS_DBLCLKS, Some(glass_proc));
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let back = create_window(BACK, "", ex, WS_POPUP, RECT::default(), None)?;
        let glass = create_window(GLASS, "Velora Spaces", WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, RECT::default(), None)?;
        let stage = Rc::new(Self {
            back,
            glass,
            view: RefCell::default(),
            monitors: RefCell::default(),
            whole: Cell::default(),
            desktop: RefCell::default(),
            items: RefCell::default(),
            titles: RefCell::default(),
            mode: Cell::new(Mode::Hidden),
            at: Cell::default(),
            goal: Cell::default(),
            count: Cell::new(1),
            grown: Cell::new(Spring::at(1.0)),
            open: Cell::default(),
            clock: Clock::default(),
            bar: Cell::default(),
            dock: Cell::default(),
            told: Cell::default(),
            running: Cell::default(),
            pointer: Cell::new((-1.0, -1.0)),
            hover: Cell::default(),
            selected: Cell::default(),
            rising: Cell::default(),
            drag: Cell::default(),
            dropped: Cell::default(),
            landed: RefCell::default(),
            opening: Cell::default(),
            free: Cell::default(),
            listener,
            seats: RefCell::default(),
        });
        unsafe { SetWindowLongPtrW(glass, GWLP_USERDATA, Rc::as_ptr(&stage) as isize) };
        Ok(stage)
    }

    /// Gets ready before it is needed, because the first time takes a moment.
    pub fn warm(&self) {
        if self.mode.get() == Mode::Hidden
            && let Err(e) = self.prepare()
        {
            log!("stage: {e}");
        }
    }

    /// Everything that depends on the screen, the theme or the wallpaper is made again the next time.
    pub fn forget_looks(&self) {
        if self.mode.get() == Mode::Hidden {
            self.view.replace(None);
        }
    }

    fn scale(&self) -> f32 {
        self.scale_of(0)
    }

    fn scale_of(&self, monitor: usize) -> f32 {
        self.monitors.borrow().get(monitor).map_or(1.0, |m| m.scale)
    }

    /// The monitor where a point of the glass is.
    fn monitor_at(&self, x: f32, y: f32) -> usize {
        self.places().iter().position(|r| contains(r, x, y)).unwrap_or(0)
    }

    /// The monitor where the mouse is.
    fn pointed(&self) -> usize {
        self.monitor_at(self.pointer.get().0, self.pointer.get().1)
    }

    /// The dock is on screen while the overview is.
    fn tell_dock(&self, here: bool) {
        if self.told.replace(here) != here {
            let glass = if here { self.glass.0 as usize } else { 0 };
            ipc::post(ipc::DOCK_CLASS, ipc::overview_message(), WPARAM(glass), LPARAM(0));
        }
    }

    /// From screen coordinates to those of the glass.
    fn local(&self, r: &RECT) -> RectF {
        let whole = self.whole.get();
        RectF { left: (r.left - whole.left) as f32, top: (r.top - whole.top) as f32, right: (r.right - whole.left) as f32, bottom: (r.bottom - whole.top) as f32 }
    }

    fn prepare(&self) -> Result<()> {
        let list = monitors();
        let whole = bounds(&list);
        let same = *self.monitors.borrow() == list;
        self.monitors.replace(list);
        self.whole.set(whole);
        // Always: Windows moves windows on its own when a monitor comes or goes.
        for hwnd in [self.back, self.glass].into_iter().filter(|h| rect_of(*h) != whole) {
            unsafe { SetWindowPos(hwnd, None, whole.left, whole.top, width(&whole), height(&whole), SWP_NOZORDER | SWP_NOACTIVATE)? };
        }
        if same && self.view.borrow().is_some() {
            return Ok(());
        }
        let gfx = Gfx::new()?;
        let theme = Theme::load(theme::Surface::System);
        let config = Config::load();
        self.bar.set(theme.bar.height);
        let tall = theme.dock.height + if config.dock.full_width { 0.0 } else { 2.0 * theme.dock.margin };
        // It goes with the pointer from one to another.
        self.dock.set(ipc::Room { tall, everywhere: config.dock.follow_mouse });
        let papers = self.small_wallpapers(&gfx, &config).inspect_err(|e| log!("wallpaper: {e}")).unwrap_or_default();
        let fonts = self.monitors.borrow().iter().map(|m| Fonts::new(&gfx, &theme, m.scale)).collect::<Result<Vec<_>>>()?;
        let (w, h) = (width(&whole) as u32, height(&whole) as u32);
        // The window can only show one tree, so the one before goes first.
        self.view.replace(None);
        let mut surface = Surface::detached(&gfx, w, h, true)?;
        let made = Sheet::new(&gfx, self.glass, &surface, false, &self.places(), MOST);
        let sheet = match made {
            Ok(sheet) => Some(sheet),
            Err(e) => {
                log!("no sheet, plain thumbnails instead: {e}");
                surface = Surface::new(&gfx, self.glass, w, h, true)?;
                None
            }
        };
        self.view.replace(Some(View {
            sheet,
            surface,
            fonts,
            theme,
            papers,
            gfx,
        }));
        Ok(())
    }

    /// The monitors, in coordinates of the glass.
    fn places(&self) -> Vec<RectF> {
        self.monitors.borrow().iter().map(|m| self.local(&m.rect)).collect()
    }

    fn has_sheet(&self) -> bool {
        self.view.borrow().as_ref().is_some_and(|v| v.sheet.is_some())
    }

    fn small_wallpapers(&self, gfx: &Gfx, config: &Config) -> Result<Vec<Bitmap>> {
        let list = self.monitors.borrow();
        let large = backdrop::compose(gfx, &list, &config.desktop)?;
        let small = |(monitor, large): (&Monitor, Bitmap)| {
            let h = (TILE * monitor.scale * 1.5).round();
            let w = (h * width(&monitor.rect) as f32 / height(&monitor.rect) as f32).round();
            gfx.offscreen(w as u32, h as u32, |c| {
                c.image(&large, rect(0.0, 0.0, w, h), 1.0);
                Ok(())
            })
        };
        list.iter().zip(large).map(small).collect()
    }

    /// Takes a picture of every window of every space. The ones in `before` that are still good stay: Windows takes a
    /// moment to have something in a new one, and what is already on screen would blink.
    ///
    /// Only of those that are `wanted`, by their handle.
    fn collect(&self, model: &Model, minis: bool, held: Option<Id>, mut before: Vec<Item>, wanted: impl Fn(Id) -> bool) {
        self.items.replace(Vec::new());
        let view = self.view.borrow();
        let sheet = view.as_ref().and_then(|v| v.sheet.as_ref());
        if let Some(sheet) = sheet {
            sheet.clear();
            for item in self.landed.borrow_mut().iter_mut().flat_map(|(there, ..)| there) {
                if let Picture::Card(card) = &mut item.picture {
                    sheet.lift(card);
                }
            }
        }
        let known: Vec<(Id, u32)> = model.windows.iter().map(|(id, w)| (*id, w.pid)).collect();
        let list = self.monitors.borrow();
        let mut items: Vec<Item> = Vec::new();
        // Whether each one still needs its shadow.
        let mut bare: Vec<bool> = Vec::new();
        let parts = parts_of(&known);
        let front = unsafe { GetForegroundWindow() };
        // Those of no space only matter while everything else moves, and only Windows 10 changes to the real windows at
        // once. Here they come little by little with the rest.
        let still = if minis || is_windows_11() { Vec::new() } else { loose(&parts) };
        for (part, owner) in parts.into_iter().chain(still.into_iter().map(|h| (h, id(h)))) {
            let is_held = held == Some(owner);
            let space = model.index_of(owner).filter(|_| !is_held);
            if space.is_none() && !is_held && model.windows.contains_key(&owner) || !wanted(owner) {
                continue;
            }
            let now = rect_of(part);
            let mut place = now;
            if let Some(kept) = model.windows.get(&owner).and_then(|w| w.home.as_ref()) {
                // Out of the screen: the parts are as far from it as the window they belong to.
                let (kept, owner) = (unpack(kept), rect_of(window(owner)));
                let (dx, dy) = (kept.left - owner.left, kept.top - owner.top);
                place = RECT { left: now.left + dx, top: now.top + dy, right: now.right + dx, bottom: now.bottom + dy };
            }
            let middle = ((place.left + place.right) / 2, (place.top + place.bottom) / 2);
            let holds = |m: &Monitor| (m.rect.left..m.rect.right).contains(&middle.0) && (m.rect.top..m.rect.bottom).contains(&middle.1);
            let monitor = list.iter().position(holds).unwrap_or(0);
            let Some((thumbnail, size)) = Thumbnail::new(self.glass, part).and_then(|t| t.size().map(|s| (t, s))) else { continue };
            let (home, cut) = pictured(part, &place, &now, size, sheet.is_some());
            let home = self.local(&home);
            let scale = list.get(monitor).map_or(1.0, |m| m.scale);
            let shadow = has_frame(part).then(|| (scale, has_dark_title(part)));
            let (mut small, mut is_bare) = (None, true);
            let same = |i: &Item| i.part == part && i.size == size && i.cut == cut && matches!(i.picture, Picture::Card(_));
            let picture = match (sheet, before.iter().position(same).map(|at| before.swap_remove(at))) {
                (Some(sheet), Some(Item { picture: Picture::Card(mut card), small: old, home: was, shadow: had, .. })) => {
                    sheet.put_back(&mut card, space.map(|_| monitor));
                    is_bare = was != home || had != shadow;
                    small = old.filter(|_| was == home);
                    Some(Picture::Card(card))
                }
                (Some(sheet), _) => sheet.add(part, cut, space.map(|_| monitor), None).ok().map(Picture::Card),
                (None, _) => Some(Picture::Plain(thumbnail)),
            };
            let Some(picture) = picture else { continue };
            bare.push(is_bare);
            items.push(Item {
                part,
                owner,
                space,
                monitor,
                place,
                seen: now,
                resizes: false,
                held: is_held,
                home,
                shown: home,
                goal: home,
                sides: Default::default(),
                pose: [Spring::at(0.0), Spring::at(1.0)],
                pose_goal: [0.0, 1.0],
                used: Spring::at(if part == front { 1.0 } else { 0.0 }),
                size,
                cut,
                picture,
                shadow,
                flat: unsafe { IsZoomed(part) }.as_bool(),
                small,
            });
        }
        #[cfg(debug_assertions)]
        for i in &items {
            log!("PICTURE {:?} {:?} space {:?} shadow {:?} {}", i.part, [i.home.left, i.home.top, i.home.right, i.home.bottom].map(|v| v as i32), i.space, i.shadow, class_name(i.part));
        }
        let mut shadows: Vec<Option<Cast>> = items.iter().zip(&bare).map(|(i, bare)| bare.then(|| i.soft()).flatten()).collect();
        if let Some((view, sheet)) = view.as_ref().zip(sheet) {
            for ((item, soft), _) in items.iter().zip(&shadows).zip(&bare).filter(|(_, bare)| **bare) {
                if let Picture::Card(card) = &item.picture
                    && let Err(e) = sheet.cast(&view.gfx, card, item.size_at_home(), soft.as_ref())
                {
                    log!("shadow of a picture: {e}");
                }
            }
        }
        if minis {
            // After the others, to be on top of them.
            for (item, soft) in items.iter_mut().zip(&mut shadows) {
                let tile = tile_number(item.monitor, item.space.unwrap_or_default());
                if let (Some(sheet), Some(SmallPicture::Sheet(small))) = (sheet, &item.small) {
                    sheet.put_back_small(small, tile);
                    continue;
                }
                item.small = match view.as_ref().zip(sheet) {
                    Some((view, sheet)) => {
                        let r = self.on_tile(item.monitor, &item.home);
                        let soft = soft.take().or_else(|| item.soft());
                        let soft = soft.as_ref().map(|s| (item.size_at_home(), s));
                        sheet.add_small(&view.gfx, item.part, item.cut, tile, r, bend(item, &r), soft).ok().map(SmallPicture::Sheet)
                    }
                    None => Thumbnail::new(self.glass, item.part).map(SmallPicture::Plain),
                };
            }
            self.titles.replace(known.iter().map(|(id, _)| (*id, window_text(window(*id)))).collect());
        }
        self.items.replace(items);
        self.count.set(model.spaces.len());
    }

    /// Puts on top of the others the window that will be in use: the one asked for, or the first of a space.
    fn crown(&self, space: usize, wanted: Option<Id>) {
        let mut items = self.items.borrow_mut();
        let chosen = wanted.or_else(|| items.iter().rev().find(|i| i.space == Some(space)).map(|i| i.owner));
        for item in items.iter_mut().filter(|i| i.space.is_some() && Some(i.owner) == chosen) {
            if let Picture::Card(card) = &mut item.picture {
                card.raise(None);
            }
        }
    }

    /// Puts both windows above everything but the bar and the dock.
    fn raise(&self, with_desktop: bool) {
        unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> windows::core::BOOL {
            unsafe {
                if WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32).contains(WS_EX_TOPMOST) && IsWindowVisible(hwnd).as_bool() {
                    (*(list.0 as *mut Vec<HWND>)).push(hwnd);
                }
            }
            true.into()
        }
        let mut top: Vec<HWND> = Vec::new();
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut top as isize)) };
        let is_part = |h: &&HWND| {
            let class = class_name(**h);
            ["Velora.Bar", "Velora.Dock", "Velora.Shadow", "Velora.Side"].iter().any(|own| class.starts_with(own))
        };
        let after = top.iter().rev().find(is_part).copied().unwrap_or(HWND_TOPMOST);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        self.rising.set(true);
        unsafe {
            let _ = SetWindowPos(self.glass, Some(after), 0, 0, 0, 0, flags);
            if with_desktop {
                let _ = SetWindowPos(self.back, Some(self.glass), 0, 0, 0, 0, flags);
            }
        }
        self.rising.set(false);
    }

    /// Covers the screen with a picture of it, so that the real windows can move behind.
    fn cover(&self) {
        let shell = unsafe { GetShellWindow() };
        if let Some(sheet) = self.view.borrow_mut().as_mut().and_then(|v| v.sheet.as_mut()) {
            if let Err(e) = sheet.show_desktop(shell, &self.places()) {
                log!("desktop on the sheet: {e}");
            }
            sheet.fade(1.0);
        } else {
            let two = self.monitors.borrow().len() * 2;
            self.desktop.replace((0..two).filter_map(|_| Thumbnail::new(self.back, shell)).collect());
        }
        self.place_pictures();
        self.paint();
        self.raise(true);
        // Until it is really on screen.
        unsafe {
            let _ = DwmFlush();
            let _ = DwmFlush();
        }
    }

    // The ways to use it.

    /// Gets ready to go from the current space to another. The caller then moves the real windows, and calls
    /// [`Stage::run`]. `held` is a window that comes along, and `seen` says which ones are not at the side in stage mode.
    pub fn slide(&self, model: &Model, to: usize, held: Option<Id>, seen: impl Fn(Id) -> bool) -> Result<()> {
        if self.mode.get() == Mode::Hidden {
            self.prepare()?;
            self.collect(model, false, held, Vec::new(), seen);
            self.at.set(Spring::at(model.current as f32));
            self.mode.set(Mode::Sliding);
            self.open.set(0.0);
            self.cover();
        }
        self.goal.set(to as f32);
        self.clock.wake();
        Ok(())
    }

    /// In stage mode, sets change places: each window goes from its pose in `from`, or from its place if it has none, to
    /// that in `to`. `front` are those that will be over the others, the first one over all, and `places` those that get
    /// another place. `involved` are those that move, and those that are seen in the middle.
    pub fn swap(&self, model: &Model, from: &Poses, to: &Poses, front: &[Id], places: &[(Id, RECT)], involved: impl Fn(Id) -> bool) -> Result<()> {
        let begins = self.mode.get() == Mode::Hidden;
        if !begins && self.mode.get() != Mode::Shifting {
            return Ok(()); // Whatever is on screen ends with every window in its place.
        }
        let before = self.items.take();
        let kept: Vec<Moving> = before.iter().map(Item::moving).collect();
        if begins {
            self.prepare()?;
        }
        self.collect(model, false, None, before, |id| involved(id) || kept.iter().any(|k| k.part == window(id)));
        self.at.set(Spring::at(model.current as f32));
        self.goal.set(model.current as f32);
        self.open.set(0.0);
        self.rest(from, true);
        for item in self.items.borrow_mut().iter_mut().filter(|i| i.part == window(i.owner)) {
            if let Some((_, place)) = places.iter().find(|(id, _)| *id == item.owner) {
                item.place = *place;
                item.home = self.local(&pictured(item.part, place, &item.seen, item.size, true).0);
            }
        }
        self.rest(to, false);
        for item in self.items.borrow_mut().iter_mut() {
            if let Some(k) = kept.iter().find(|k| k.part == item.part) {
                (item.shown, item.sides, item.pose, item.used) = (k.shown, k.sides, k.pose, k.used);
            }
        }
        front.iter().rev().for_each(|id| self.crown(model.current, Some(*id)));
        self.mode.set(Mode::Shifting);
        if begins {
            self.cover();
        }
        self.clock.wake();
        Ok(())
    }

    /// Where windows are when nothing else moves them: in their place, or at the side in stage mode. It is where they are
    /// seen from now on if `at_once`, and where they go if not.
    fn rest(&self, poses: &Poses, at_once: bool) {
        let view = self.view.borrow();
        let sheet = view.as_ref().and_then(|v| Some((&v.gfx, v.sheet.as_ref()?)));
        let mut items = self.items.borrow_mut();
        let homes: Vec<(Id, RectF)> = items.iter().filter(|i| i.part == window(i.owner)).map(|i| (i.owner, i.home)).collect();
        for item in items.iter_mut().filter(|i| !i.held) {
            let main = homes.iter().find(|(id, _)| *id == item.owner).map_or(item.home, |(_, home)| *home);
            let (r, turn, seen) = match poses.get(&item.owner) {
                Some(pose) => (self.seated(item, &main, pose), pose.turn, pose.opacity),
                None => (item.home, 0.0, 1.0),
            };
            if let (Some(pose), Picture::Card(card), Some((gfx, sheet))) = (poses.get(&item.owner), &mut item.picture, sheet)
                && item.part == window(item.owner)
            {
                let (size, scale) = ((pose.r.right - pose.r.left, pose.r.bottom - pose.r.top), self.scale_of(item.monitor));
                let made = sheet.refine(card, item.part, item.cut, size).and_then(|()| sheet.cast_at_side(gfx, card, size, || shadow_of(item.part, size, scale)));
                if let Err(e) = made {
                    log!("small picture: {e}");
                }
            }
            if at_once {
                item.shown = r;
                item.pose = [Spring::at(turn), Spring::at(seen)];
            } else {
                item.goal = r;
                item.pose_goal = [turn, seen];
            }
        }
    }

    /// Who knows how a window that goes to the side is seen there at each moment.
    pub fn follow_seats(&self, ask: AskSeat) {
        self.seats.replace(Some(ask));
    }

    /// The sides have just begun to show those that were on their way to them. Right after it, for both to be in the same
    /// frame of the screen.
    pub fn give_way(&self) {
        let view = self.view.borrow();
        let Some(sheet) = view.as_ref().and_then(|v| v.sheet.as_ref()) else { return };
        for item in self.items.borrow().iter().filter(|i| i.pose_goal[0] > 0.0) {
            if let Picture::Card(card) = &item.picture {
                card.give_way();
            }
        }
        sheet.commit();
    }

    /// How a window is seen now on screen, while sets change places.
    pub fn pose_of(&self, id: Id) -> Option<Pose> {
        if self.mode.get() != Mode::Shifting {
            return None;
        }
        let items = self.items.borrow();
        let item = items.iter().find(|i| i.owner == id && i.part == window(id))?;
        let (x, y, r) = (self.whole.get().left as f32, self.whole.get().top as f32, &item.shown);
        let [turn, opacity] = item.pose.map(|s| s.value);
        Some(Pose { r: RectF { left: r.left + x, top: r.top + y, right: r.right + x, bottom: r.bottom + y }, turn, opacity, round: 0.0 })
    }

    /// Those that go to the side go to where their place is now, and as it is: the others may be making room, or the mouse
    /// may be over it. So nothing changes when the side begins to show them itself.
    fn aim_at_seats(&self) {
        let seats = self.seats.borrow();
        let Some(ask) = seats.as_ref().filter(|_| matches!(self.mode.get(), Mode::Shifting | Mode::Leaving)) else { return };
        let mut items = self.items.borrow_mut();
        let homes: Vec<(Id, RectF)> = items.iter().filter(|i| i.part == window(i.owner)).map(|i| (i.owner, i.home)).collect();
        for item in items.iter_mut().filter(|i| i.pose_goal[0] > 0.0 && !i.held) {
            let Some(pose) = ask(item.owner) else { continue };
            let main = homes.iter().find(|(id, _)| *id == item.owner).map_or(item.home, |(_, home)| *home);
            item.goal = self.seated(item, &main, &pose);
            item.pose_goal = [pose.turn, pose.opacity];
        }
    }

    /// Where a part of a window is when the window, which is at `main` in its place, is seen like that at the side.
    fn seated(&self, item: &Item, main: &RectF, pose: &Pose) -> RectF {
        let r = self.local_f(&pose.r);
        let size = (r.right - r.left) / (main.right - main.left).max(1.0);
        if item.part == window(item.owner) { r } else { laid(&item.home, main, (r.left, r.top), size) }
    }

    fn local_f(&self, r: &RectF) -> RectF {
        let (x, y) = (self.whole.get().left as f32, self.whole.get().top as f32);
        RectF { left: r.left - x, top: r.top - y, right: r.right - x, bottom: r.bottom - y }
    }

    /// `poses` are those of the windows that are at the side in stage mode.
    pub fn overview(&self, model: &Model, poses: &Poses) -> Result<()> {
        self.prepare()?;
        self.collect(model, true, None, Vec::new(), |_| true);
        self.rest(poses, true);
        self.at.set(Spring::at(model.current as f32));
        self.goal.set(model.current as f32);
        self.grown.set(Spring::at(model.spaces.len() as f32));
        self.open.set(0.0);
        self.hover.set(None);
        self.selected.set(None);
        self.drag.set(None);
        self.mode.set(Mode::Overview);
        self.arrange_all();
        self.cover();
        self.tell_dock(true);
        velora_core::tasks::take_foreground(self.glass);
        self.clock.wake();
        Ok(())
    }

    /// The other windows, to fill the side that one has left free.
    pub fn beside(&self, model: &Model, taken: Id, free: RECT) -> Result<bool> {
        self.prepare()?;
        self.collect(model, false, None, Vec::new(), |_| true);
        self.items.borrow_mut().retain(|i| i.space == Some(model.current) && i.owner != taken && i.part == window(i.owner));
        if self.items.borrow().is_empty() {
            return Ok(false);
        }
        self.titles.replace(self.items.borrow().iter().map(|i| (i.owner, window_text(i.part))).collect());
        self.at.set(Spring::at(model.current as f32));
        self.goal.set(model.current as f32);
        self.open.set(0.0);
        self.hover.set(None);
        self.selected.set(None);
        self.free.set(self.local(&free));
        self.mode.set(Mode::Beside);
        let s = self.scale_of(self.free_monitor());
        {
            let mut items = self.items.borrow_mut();
            let sizes: Vec<RectF> = items.iter().map(|i| i.home).collect();
            let area = inset(self.free.get(), 28.0 * s, 28.0 * s);
            for (item, r) in items.iter_mut().zip(arrange(&sizes, area, 24.0 * s, CAPTION * s, 0.7)) {
                item.goal = r;
                // They grow where they are: from their places they would cross the whole screen.
                item.shown = inset(r, (r.right - r.left) * 0.06, (r.bottom - r.top) * 0.06);
            }
        }
        self.place_pictures();
        self.paint();
        self.raise(false);
        velora_core::tasks::take_foreground(self.glass);
        self.clock.wake();
        Ok(true)
    }

    /// Takes the windows back to their places, in the space where it is going. `front` is the one that will be in use, and
    /// `poses` are those of the windows that go to the side in stage mode.
    pub fn leave(&self, to: usize, front: Option<Id>, poses: &Poses) {
        self.crown(to, front);
        self.goal.set(to as f32);
        self.mode.set(Mode::Leaving);
        self.tell_dock(false);
        self.hover.set(None);
        self.rest(poses, false);
        self.clock.wake();
    }

    /// The model changed while the overview is on screen.
    pub fn follow(&self, model: &Model) {
        let before = self.items.take();
        let kept: Vec<(HWND, RectF, [Spring; 4])> = before.iter().map(|i| (i.part, i.shown, i.sides)).collect();
        self.collect(model, true, None, before, |_| true);
        for item in self.items.borrow_mut().iter_mut() {
            // From where it was seen, if it was, and without stopping.
            if let Some((_, shown, sides)) = kept.iter().find(|(part, ..)| *part == item.part) {
                (item.shown, item.sides) = (*shown, *sides);
            }
        }
        self.goal.set(model.current as f32);
        self.at.set(Spring::at(self.at.get().value.clamp(0.0, model.spaces.len() as f32 - 1.0)));
        self.arrange_all();
        self.clock.wake();
    }

    /// The overview goes to another space without leaving.
    pub fn turn(&self, to: usize) {
        self.goal.set(to as f32);
        self.selected.set(None);
        self.hover.set(None);
        self.clock.wake();
    }

    /// Whether nothing is moving. False from inside the movement.
    pub fn is_still(&self) -> bool {
        !self.running.get()
    }

    pub fn glass(&self) -> HWND {
        self.glass
    }

    /// The side offered in `Mode::Beside`, on screen.
    pub fn free_side(&self) -> RECT {
        let (r, whole) = (self.free.get(), self.whole.get());
        RECT { left: r.left as i32 + whole.left, top: r.top as i32 + whole.top, right: r.right as i32 + whole.left, bottom: r.bottom as i32 + whole.top }
    }

    fn free_monitor(&self) -> usize {
        let r = self.free.get();
        self.monitor_at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
    }

    pub fn is_shown(&self) -> bool {
        self.mode.get() != Mode::Hidden
    }

    fn arrange_all(&self) {
        let list = self.monitors.borrow();
        let mut items = self.items.borrow_mut();
        for space in 0..self.count.get() {
            for (m, monitor) in list.iter().enumerate() {
                let (s, whole) = (monitor.scale, self.local(&monitor.rect));
                let room = self.dock.get();
                let dock = if m == 0 || room.everywhere { room.tall + 12.0 } else { 0.0 };
                let area = RectF { left: whole.left + 56.0 * s, top: self.strip_bottom(m) + 20.0 * s, right: whole.right - 56.0 * s, bottom: whole.bottom - dock.max(96.0) * s };
                // Dialogs go with their window.
                let main: Vec<usize> = (0..items.len()).filter(|i| self.dropped.get().is_none_or(|(id, _)| id != items[*i].owner) && items[*i].space == Some(space) && items[*i].monitor == m && items[*i].part == window(items[*i].owner)).collect();
                let sizes: Vec<RectF> = main.iter().map(|i| items[*i].home).collect();
                for (i, r) in main.iter().zip(arrange(&sizes, area, 32.0 * s, CAPTION * s, 0.86)) {
                    let (home, owner) = (items[*i].home, items[*i].owner);
                    let scale = (r.right - r.left) / (home.right - home.left).max(1.0);
                    for item in items.iter_mut().filter(|o| o.owner == owner) {
                        let own = item.home;
                        let goal = rect(r.left + (own.left - home.left) * scale, r.top + (own.top - home.top) * scale, (own.right - own.left) * scale, (own.bottom - own.top) * scale);
                        // In whole pixels, for its edges to be sharp and what goes around them even.
                        item.goal = RectF { left: goal.left.round(), top: goal.top.round(), right: goal.right.round(), bottom: goal.bottom.round() };
                    }
                }
            }
        }
    }

    // Movement.

    /// Moves everything until it stops. Messages are still attended, so that another key can change the way.
    pub fn run(&self) {
        if self.running.replace(true) {
            return;
        }
        MOVING.set(true);
        let (start, mut frames) = (Instant::now(), 0);
        #[cfg(debug_assertions)]
        let (mut worst, mut last) = (0u128, Instant::now());
        loop {
            frames += 1;
            #[cfg(debug_assertions)]
            {
                worst = worst.max(last.elapsed().as_millis());
                last = Instant::now();
            }
            let moving = self.step() | self.deliver() | self.let_go();
            self.keep_up();
            self.place_pictures();
            // Both wait for the screen, and one is enough.
            if self.open.get() > 0.0 || !matches!(self.mode.get(), Mode::Sliding | Mode::Shifting) {
                self.paint();
            } else {
                let _ = unsafe { DwmFlush() };
            }
            if !moving || self.mode.get() == Mode::Hidden || !pump() {
                break;
            }
        }
        #[cfg(debug_assertions)]
        log!("FRAMES {frames} in {} ms, the longest {worst} ms, {:?}", start.elapsed().as_millis(), self.mode.get());
        miniature::keep_pace(frames, start.elapsed());
        self.running.set(false);
        MOVING.set(false);
    }

    /// For what begins here and not in who owns this. If the user goes to a space before it stops, whoever answers
    /// finds everything already moving and leaves: without this, the picture would stay in front of the real windows.
    fn run_and_tell(&self) {
        let own = self.is_still();
        self.run();
        if own {
            (self.listener)(Choice::Still);
        }
    }

    /// Looks at the windows that have just come to the screen, before anything moves.
    pub fn begin(&self) {
        // Until they are really there for those who draw them.
        let _ = unsafe { DwmFlush() };
        self.keep_up();
        self.place_pictures();
        // The wait does not count as part of the movement.
        self.clock.frame();
    }

    /// The real windows move behind, and Windows does not cut a maximized one in the same way when it is out of the
    /// screen. Its picture has to be made again as soon as it comes or goes, or it would be seen a little off.
    fn keep_up(&self) {
        let view = self.view.borrow();
        let sheet = view.as_ref().and_then(|v| v.sheet.as_ref());
        for item in self.items.borrow_mut().iter_mut() {
            let (now, zoomed) = (rect_of(item.part), unsafe { IsZoomed(item.part) }.as_bool());
            item.resizes |= self.mode.get() == Mode::Shifting && (width(&now), height(&now)) != (width(&item.seen), height(&item.seen));
            // Windows 11 cuts the others always in the same way.
            if is_windows_11() && !item.held && !zoomed && !item.resizes {
                continue;
            }
            // What Windows says of a maximized one, or of one that takes another size, may come later than its place.
            if now == item.seen && !zoomed && !item.resizes {
                continue;
            }
            item.seen = now;
            if item.held {
                item.place = now;
                item.home = self.local(&pictured(item.part, &now, &now, item.size, false).0);
                (item.shown, item.goal) = (item.home, item.home);
            }
            let Some(size) = Thumbnail::new(self.glass, item.part).and_then(|t| t.size()).filter(|s| *s != item.size) else { continue };
            let (home, cut) = pictured(item.part, &item.place, &now, size, sheet.is_some() && !item.held);
            if let (Picture::Card(card), Some(sheet)) = (&mut item.picture, sheet)
                && let Err(e) = card.renew(sheet, item.part, cut)
            {
                log!("picture: {e}");
                continue;
            }
            (item.size, item.cut) = (size, cut);
            item.home = self.local(&home);
            match self.mode.get() {
                Mode::Sliding => (item.shown, item.goal) = (item.home, item.home),
                // Those that go to the side do not go to their place.
                Mode::Leaving | Mode::Shifting if item.pose_goal[0] == 0.0 => item.goal = item.home,
                _ => {}
            }
        }
    }

    fn step(&self) -> bool {
        self.aim_at_seats();
        let elapsed = self.clock.frame();
        let mut at = self.at.get();
        at.go(self.goal.get(), elapsed, 14.0, 0.0005);
        self.at.set(at);
        let wanted = if matches!(self.mode.get(), Mode::Overview | Mode::Beside) { 1.0 } else { 0.0 };
        let mut opening = self.opening.get().resume(self.open.get());
        opening.go(wanted, elapsed, SOFT, 0.002);
        self.opening.set(opening);
        self.open.set(opening.value);
        let count = self.count.get() as f32;
        let mut grown = self.grown.get();
        if grown.value > count {
            // One has gone.
            grown = Spring::at(count);
        }
        grown.go(count, elapsed, SOFT, 0.002);
        self.grown.set(grown);
        let mut moving = at != Spring::at(self.goal.get()) || opening != Spring::at(wanted) || grown != Spring::at(count);
        let drag = self.drag.get().filter(|d| d.moved);
        if let Some(mut drag) = drag {
            let size = self.held_size(&drag);
            drag.size.go(size, elapsed, 24.0, 0.0004);
            moving |= drag.size != Spring::at(size);
            self.drag.set(Some(drag));
            self.hold(&drag);
        }
        // Whoever takes the keyboard meanwhile gets its shadow on the way, and is already like the real one at the end.
        let front = unsafe { GetForegroundWindow() };
        for item in self.items.borrow_mut().iter_mut() {
            let used = if item.part == front { 1.0 } else { 0.0 };
            item.used.go(used, elapsed, SOFT, 0.004);
            moving |= item.used != Spring::at(used);
            if drag.is_some_and(|d| d.window == item.owner) {
                continue;
            }
            let all = [
                (&mut item.shown.left, item.goal.left),
                (&mut item.shown.top, item.goal.top),
                (&mut item.shown.right, item.goal.right),
                (&mut item.shown.bottom, item.goal.bottom),
            ];
            for ((now, goal), side) in all.into_iter().zip(&mut item.sides) {
                *side = side.resume(*now);
                side.go(goal, elapsed, SOFT, 0.3);
                *now = side.value;
                moving |= *side != Spring::at(goal);
            }
            for (pose, goal) in item.pose.iter_mut().zip(item.pose_goal) {
                pose.go(goal, elapsed, SOFT, 0.002);
                moving |= *pose != Spring::at(goal);
            }
        }
        self.clock.keep(moving);
        moving
    }

    /// How large a window is while the user holds it: the nearer to the row of spaces the smaller, and over one of them
    /// as it will be in it.
    fn held_size(&self, drag: &Drag) -> f32 {
        let monitor = self.pointed();
        let tile = self.tile_scale(monitor);
        if matches!(self.hover.get(), Some(Spot::Space(_) | Spot::RemoveSpace(_) | Spot::AddSpace)) {
            return tile;
        }
        let near = self.strip_bottom(monitor);
        let top = self.items.borrow().iter().find(|i| i.owner == drag.window && i.part == window(i.owner)).map_or(near, |i| i.goal.top);
        let far = ((self.pointer.get().1 - near) / (top.max(near + 1.0) - near)).clamp(0.0, 1.0);
        let least = (tile * 1.8).min(drag.full);
        // Slow at both ends.
        least + (drag.full - least) * far * far * (3.0 - 2.0 * far)
    }

    /// Puts what the user holds under the mouse, by the same part all the time.
    fn hold(&self, drag: &Drag) {
        let (x, y) = self.pointer.get();
        let mut items = self.items.borrow_mut();
        let Some(home) = items.iter().find(|i| i.owner == drag.window && i.part == window(drag.window)).map(|i| i.home) else { return };
        let size = drag.size.value;
        let (left, top) = (x - drag.grip.0 * (home.right - home.left) * size, y - drag.grip.1 * (home.bottom - home.top) * size);
        for item in items.iter_mut().filter(|i| i.owner == drag.window) {
            item.shown = laid(&item.home, &home, (left, top), size);
        }
    }

    /// The window goes into the picture of a space, to the very place it will have there. The others make room.
    ///
    /// It stays on its monitor, so it always goes to the row of that one.
    fn drop_in(&self, id: Id, space: usize) {
        for item in self.items.borrow_mut().iter_mut().filter(|i| i.owner == id) {
            let (tiles, plus) = self.tiles(item.monitor);
            // A space that does not exist yet begins in the middle of its button.
            let corner = tiles.get(space).map(|t| (t.left, t.top)).unwrap_or_else(|| {
                let wide = tiles.first().map_or(plus.right - plus.left, |t| t.right - t.left);
                ((plus.left + plus.right - wide) / 2.0, plus.top)
            });
            let r = self.on_tile(item.monitor, &item.home);
            item.goal = RectF { left: corner.0 + r.left, top: corner.1 + r.top, right: corner.0 + r.right, bottom: corner.1 + r.bottom };
        }
        self.dropped.set(Some((id, space)));
        self.arrange_all();
    }

    /// The window that is still on its way into a space, and the space. It is not any more.
    pub fn take_dropped(&self) -> Option<(Id, usize)> {
        self.dropped.take()
    }

    /// Once the window is in its place, it really goes to that space. Returns whether it has just happened.
    fn deliver(&self) -> bool {
        let Some((id, space)) = self.dropped.get() else { return false };
        let there = |i: &Item| [(i.shown.left, i.goal.left), (i.shown.top, i.goal.top), (i.shown.right, i.goal.right), (i.shown.bottom, i.goal.bottom)].iter().all(|(a, b)| (a - b).abs() < 1.0);
        if !self.items.borrow().iter().filter(|i| i.owner == id).all(there) {
            return false;
        }
        self.dropped.set(None);
        let (there, others) = self.items.take().into_iter().partition(|i| i.owner == id);
        self.items.replace(others);
        self.landed.replace(Some((there, Instant::now(), space)));
        (self.listener)(Choice::Send(id, space));
        true
    }

    /// Takes out the picture of a window that has just gone, when the new one is there. Whether it is still waiting.
    fn let_go(&self) -> bool {
        const PATIENCE: Duration = Duration::from_millis(260);
        let mut landed = self.landed.borrow_mut();
        let Some((there, since, _)) = &*landed else { return false };
        if since.elapsed() < PATIENCE {
            return true;
        }
        for item in there {
            if let Picture::Card(card) = &item.picture {
                card.take_off();
            }
        }
        *landed = None;
        true
    }

    // Every monitor has its row of spaces, with its own windows in it.

    fn strip_top(&self, monitor: usize) -> f32 {
        let list = self.monitors.borrow();
        let Some(monitor) = list.get(monitor) else { return 0.0 };
        let s = monitor.scale;
        let bar = self.bar.get() * s;
        self.local(&monitor.rect).top + bar + TOP * s
    }

    fn strip_bottom(&self, monitor: usize) -> f32 {
        self.strip_top(monitor) + (TILE + LABEL) * self.scale_of(monitor)
    }

    /// Where the picture of each space goes in the row at the top of a monitor, and the button to add one.
    fn tiles(&self, monitor: usize) -> (Vec<RectF>, RectF) {
        let list = self.monitors.borrow();
        let Some(own) = list.get(monitor) else { return Default::default() };
        let (s, whole) = (own.scale, self.local(&own.rect));
        let (w, h) = tile_size(own);
        let (gap, plus) = (16.0 * s, h * 0.6);
        let top = (self.strip_top(monitor) - (1.0 - self.open.get()) * (TILE + LABEL + TOP + 60.0) * s).round();
        row(self.count.get(), self.grown.get().value, (whole.left + whole.right) / 2.0, top, (w, h), gap, plus)
    }

    /// The corner of the picture of a space as if it had all its size already. What is in it does not grow: the picture
    /// opens around it.
    fn corner(&self, monitor: usize, tile: &RectF) -> (f32, f32) {
        let (w, h) = self.monitors.borrow().get(monitor).map_or((0.0, 0.0), tile_size);
        ((tile.left + tile.right - w) / 2.0, (tile.top + tile.bottom - h) / 2.0)
    }

    /// How much of a space there is in the row at the top, from 0 to 1.
    fn presence(&self, space: usize) -> f32 {
        (self.grown.get().value - space as f32).clamp(0.0, 1.0)
    }

    /// How much smaller the picture of a space is.
    fn tile_scale(&self, monitor: usize) -> f32 {
        let list = self.monitors.borrow();
        list.get(monitor).map_or(0.1, |m| (TILE * m.scale).round() / height(&m.rect) as f32)
    }

    /// Where something of a monitor is on the picture of its space.
    fn on_tile(&self, monitor: usize, r: &RectF) -> RectF {
        let scale = self.tile_scale(monitor);
        let own = self.monitors.borrow().get(monitor).map_or(RectF::default(), |m| self.local(&m.rect));
        // In whole pixels, for its edges to be sharp.
        let (left, top) = (((r.left - own.left) * scale).round(), ((r.top - own.top) * scale).round());
        RectF { left, top, right: ((r.right - own.left) * scale).round().max(left + 1.0), bottom: ((r.bottom - own.top) * scale).round().max(top + 1.0) }
    }

    /// How far to one side the windows of a space are now, on a monitor.
    fn shift(&self, space: Option<usize>, monitor: &RectF) -> f32 {
        let Some(space) = space else { return 0.0 };
        (space as f32 - self.at.get().value) * (monitor.right - monitor.left + BETWEEN * self.scale())
    }

    fn place_pictures(&self) {
        let list = self.monitors.borrow();
        let rows: Vec<Vec<RectF>> = (0..list.len()).map(|m| self.tiles(m).0).collect();
        let drag = self.drag.get().filter(|d| d.moved);
        let beside = self.mode.get() == Mode::Beside;
        let (whole, open) = (self.local(&self.whole.get()), self.open.get());
        self.place_desktop();
        self.shade_those_in_use();
        for item in self.items.borrow().iter() {
            let Some(monitor) = list.get(item.monitor).map(|m| self.local(&m.rect)) else { continue };
            let held = drag.is_some_and(|d| d.window == item.owner);
            let dx = if held { 0.0 } else { self.shift(item.space, &monitor) };
            let r = RectF { left: item.shown.left + dx, right: item.shown.right + dx, ..item.shown };
            let dropped = self.dropped.get().is_some_and(|(id, _)| id == item.owner);
            if let Some(SmallPicture::Sheet(small)) = &item.small {
                // It is not there while the user has it.
                small.show(!held && !dropped);
            }
            let held = held || dropped;
            let opacity = match () {
                _ if held && !dropped => 0.92,
                _ if beside => open,
                _ => 1.0,
            };
            match &item.picture {
                Picture::Card(card) => {
                    let turn = item.pose[0].value;
                    let (straight, turned) = (bend(item, &r), ROUND * self.scale_of(item.monitor));
                    card.shade(if item.flat { item.smallness(&r) } else { 1.0 }, item.used.value);
                    card.pose(&Pose { r, turn, opacity: opacity * item.pose[1].value, round: straight + (turned - straight) * turn.clamp(0.0, 1.0) });
                }
                Picture::Plain(picture) => picture.show_within(r, if held { whole } else { monitor }, item.size, opacity),
            }
            // On the sheet they go with the picture of their space.
            if let (Some(SmallPicture::Plain(small)), Some(tile)) = (&item.small, item.space.and_then(|s| rows[item.monitor].get(s))) {
                let place = self.on_tile(item.monitor, &item.home);
                let (x, y) = self.corner(item.monitor, tile);
                let place = RectF { left: place.left + x, top: place.top + y, right: place.right + x, bottom: place.bottom + y };
                small.show_within(place, *tile, item.size, if open > 0.02 { 1.0 } else { 0.0 });
            }
        }
        if let Some(view) = &*self.view.borrow()
            && let Some(sheet) = &view.sheet
        {
            let shown = open > 0.02 && !beside;
            let window = if open > 0.0 { self.chosen(&view.theme, &list) } else { None };
            sheet.surround(&view.gfx, window, open);
            for (m, tiles) in rows.iter().enumerate() {
                (0..MOST).for_each(|i| sheet.place_tile(tile_number(m, i), tiles.get(i).filter(|_| shown).map(|t| (*t, self.corner(m, t)))));
            }
            // A window that has just gone into a space goes with the picture of it, which may still be on its way.
            if let Some((there, _, space)) = &*self.landed.borrow() {
                for item in there {
                    if let (Picture::Card(card), Some(tile)) = (&item.picture, rows.get(item.monitor).and_then(|t| t.get(*space))) {
                        let (x, y) = self.corner(item.monitor, tile);
                        let r = self.on_tile(item.monitor, &item.home);
                        let r = RectF { left: x + r.left, top: y + r.top, right: x + r.right, bottom: y + r.bottom };
                        card.pose(&Pose { r, turn: 0.0, opacity: 1.0, round: bend(item, &r) });
                    }
                }
            }
            sheet.commit();
        }
    }

    /// Makes the shadow of the window in use for those that begin to need it.
    fn shade_those_in_use(&self) {
        let view = self.view.borrow();
        let Some((view, sheet)) = view.as_ref().and_then(|v| Some((v, v.sheet.as_ref()?))) else { return };
        for item in self.items.borrow().iter().filter(|i| i.used.value > 0.0) {
            if let (Picture::Card(card), Some((scale, dark))) = (&item.picture, item.shadow)
                && !card.has_more()
                && let Err(e) = sheet.cast_more(&view.gfx, card, shadow::more_in_use(item.size_at_home(), scale, dark).as_ref())
            {
                log!("shadow of the window in use: {e}");
            }
        }
    }

    fn is_chosen(&self, item: &Item) -> bool {
        self.hover.get() == Some(Spot::Window(item.owner)) || self.selected.get() == Some(item.owner)
    }

    /// Where the window that is chosen is seen, and how the line around it is.
    fn chosen(&self, theme: &Theme, list: &[Monitor]) -> Option<(RectF, Look)> {
        let items = self.items.borrow();
        let item = items.iter().find(|i| i.part == window(i.owner) && self.is_chosen(i))?;
        let monitor = self.local(&list.get(item.monitor)?.rect);
        let dx = self.shift(item.space, &monitor);
        let r = RectF { left: item.shown.left + dx, right: item.shown.right + dx, ..item.shown };
        let look = Look { radius: bend(item, &r), thick: (LINE * self.scale_of(item.monitor)).round().max(2.0), color: theme.colors.accent.alpha(1.0) };
        (dx.abs() < monitor.right - monitor.left).then_some((r, look))
    }

    /// The desktop goes with its space, and the next one comes with its own.
    fn place_desktop(&self) {
        if self.mode.get() == Mode::Beside {
            return;
        }
        let first = self.at.get().value.floor() as i32;
        let view = self.view.borrow();
        let sheet = view.as_ref().and_then(|v| v.sheet.as_ref());
        let plain = self.desktop.borrow();
        let whole = self.whole.get();
        let size = (width(&whole), height(&whole));
        for (m, place) in self.places().iter().enumerate() {
            let at = [first, first + 1].map(|space| {
                let there = (0..self.count.get() as i32).contains(&space);
                there.then(|| self.shift(Some(space as usize), place)).filter(|dx| dx.abs() < place.right - place.left)
            });
            if let Some(sheet) = sheet {
                sheet.move_desktop(m, at);
                continue;
            }
            for (picture, dx) in plain.iter().skip(m * 2).zip(at) {
                let Some(dx) = dx else {
                    picture.hide();
                    continue;
                };
                // Only the part of this monitor, wherever it is now.
                let clip = RectF { left: place.left.max(place.left + dx), right: place.right.min(place.right + dx), ..*place };
                picture.show_within(RectF { left: dx, top: 0.0, right: dx + size.0 as f32, bottom: size.1 as f32 }, clip, size, 1.0);
            }
        }
    }

    // Painting: what is under the pictures.

    fn paint(&self) {
        let mut failed = false;
        if let Some(view) = &*self.view.borrow() {
            let drawn = view.surface.draw(|c| {
                match self.mode.get() {
                    Mode::Beside => self.draw_beside(c, view),
                    _ if self.open.get() > 0.0 => self.draw_overview(c, view),
                    _ => {}
                }
                Ok(())
            });
            if let Err(e) = drawn {
                log!("stage: {e}");
                failed = true;
            }
        }
        if failed {
            self.hide();
            self.view.replace(None);
        }
    }

    /// In the middle of a place.
    fn write(&self, c: &Canvas, gfx: &Gfx, font: &Font, text: &str, r: RectF, color: Color) {
        let Ok(layout) = gfx.layout(text, font, (r.right - r.left).max(1.0), r.bottom - r.top) else { return };
        let used = velora_core::gfx::measure(&layout).0.min(r.right - r.left);
        c.text(&layout, (r.left + (r.right - r.left - used) / 2.0).round(), r.top, color);
    }

    fn draw_window(&self, c: &Canvas, view: &View, item: &Item, r: RectF) {
        let (s, open) = (self.scale_of(item.monitor), self.open.get());
        let white = Color::rgb(255, 255, 255);
        let chosen = self.is_chosen(item);
        if self.has_sheet() {
            // The line around it goes over the windows.
        } else if chosen {
            let edge = (LINE * s).round();
            c.fill_round(inset(r, -edge, -edge), bend(item, &r) + edge, view.theme.colors.accent.alpha(1.0).faded(open));
        } else {
            // A soft edge, so that dark windows are seen on a dark desktop. On the sheet they have their shadow.
            for (out, much) in [(5.0, 0.05), (3.0, 0.08), (1.0, 0.16)] {
                c.fill_round(inset(r, -out * s, -out * s), (out + 6.0) * s, Color::rgb(0, 0, 0).alpha(much * open));
            }
        }
        if self.drag.get().is_some_and(|d| d.moved && d.window == item.owner) || self.dropped.get().is_some_and(|(id, _)| id == item.owner) {
            return; // It would be read over the name of a space.
        }
        let titles = self.titles.borrow();
        let title = titles.iter().find(|(id, _)| *id == item.owner).map_or("", |(_, t)| t.as_str());
        let line = RectF { left: r.left, right: r.right, top: r.bottom + 6.0 * s, bottom: r.bottom + CAPTION * s };
        self.write(c, &view.gfx, view.font(item.monitor, chosen), title, line, white.faded(open * if chosen { 1.0 } else { 0.78 }));
    }

    fn draw_overview(&self, c: &Canvas, view: &View) {
        let open = self.open.get();
        let whole = self.local(&self.whole.get());
        let white = Color::rgb(255, 255, 255);
        c.fill(whole, Color::rgb(8, 12, 18).alpha(0.58 * open));
        let list = self.monitors.borrow();
        for item in self.items.borrow().iter().filter(|i| i.part == window(i.owner)) {
            let Some(monitor) = list.get(item.monitor).map(|m| self.local(&m.rect)) else { continue };
            let dx = if self.drag.get().is_some_and(|d| d.moved && d.window == item.owner) { 0.0 } else { self.shift(item.space, &monitor) };
            if dx.abs() < monitor.right - monitor.left {
                self.draw_window(c, view, item, RectF { left: item.shown.left + dx, right: item.shown.right + dx, ..item.shown });
            }
        }
        (0..list.len()).for_each(|m| self.draw_row(c, view, m));
        let current = self.goal.get().round() as usize;
        for (m, monitor) in list.iter().enumerate() {
            if !self.items.borrow().iter().any(|i| i.space == Some(current) && i.monitor == m) {
                self.write(c, &view.gfx, view.font(m, false), tr("Nothing is open here", "Aquí no hay nada abierto"), self.local(&monitor.rect), white.faded(0.7 * open));
            }
        }
    }

    /// The spaces, at the top of a monitor.
    fn draw_row(&self, c: &Canvas, view: &View, m: usize) {
        let Some(fonts) = view.fonts.get(m) else { return };
        let (s, white) = (self.scale_of(m), Color::rgb(255, 255, 255));
        // The others show the same spaces, but the mouse is only on one.
        let hover = self.hover.get().filter(|_| self.pointed() == m);
        let (tiles, plus) = self.tiles(m);
        let current = self.goal.get().round() as usize;
        for (i, tile) in tiles.iter().enumerate() {
            let hot = matches!(hover, Some(Spot::Space(n) | Spot::RemoveSpace(n)) if n == i);
            let edge = (if i == current || hot { 3.0 * s } else { s }).round();
            let there = self.presence(i);
            let color = if i == current { view.theme.colors.accent.alpha(1.0) } else { white.faded(if hot { 0.9 } else { 0.35 }) };
            c.fill(inset(*tile, -edge, -edge), color.faded(there));
            match view.papers.get(m) {
                Some(paper) => c.image(paper, *tile, there),
                None => c.fill(*tile, Color::rgb(24, 32, 44).faded(there)),
            }
            let name = format!("{} {}", tr("Desktop", "Escritorio"), i + 1);
            let line = RectF { left: tile.left, right: tile.right, top: tile.bottom + 5.0 * s, bottom: tile.bottom + LABEL * s };
            self.write(c, &view.gfx, view.font(m, i == current), &name, line, white.faded(there * if i == current || hot { 1.0 } else { 0.75 }));
            if hot && tiles.len() > 1 {
                let r = remove_button(tile, s);
                if hover == Some(Spot::RemoveSpace(i)) {
                    c.fill_round(r, 4.0 * s, white.faded(0.22));
                }
                c.text_centred(&view.gfx, "\u{E711}", &fonts.small_glyphs, r, white);
            }
        }
        if tiles.len() < MOST {
            let hot = hover == Some(Spot::AddSpace);
            c.fill(plus, white.faded(if hot { 0.26 } else { 0.12 }));
            c.text_centred(&view.gfx, "\u{E710}", &fonts.glyphs, plus, white);
        }
    }

    fn draw_beside(&self, c: &Canvas, view: &View) {
        let monitor = self.free_monitor();
        let (s, open, t) = (self.scale_of(monitor), self.open.get(), &view.theme);
        let back = if t.dark { Color::rgb(28, 30, 34) } else { Color::rgb(238, 240, 243) };
        c.fill_round(self.free.get(), 10.0 * s, back.alpha(0.82 * open));
        c.stroke_round(self.free.get(), 10.0 * s, s.round().max(1.0), t.colors.text.alpha(0.14 * open));
        for item in self.items.borrow().iter() {
            let chosen = self.is_chosen(item);
            if chosen && !self.has_sheet() {
                let edge = (LINE * s).round();
                c.fill_round(inset(item.shown, -edge, -edge), bend(item, &item.shown) + edge, t.colors.accent.alpha(1.0).faded(open));
            }
            let titles = self.titles.borrow();
            let title = titles.iter().find(|(id, _)| *id == item.owner).map_or("", |(_, t)| t.as_str());
            let line = RectF { left: item.shown.left, right: item.shown.right, top: item.shown.bottom + 6.0 * s, bottom: item.shown.bottom + CAPTION * s };
            self.write(c, &view.gfx, view.font(monitor, chosen), title, line, t.colors.text.faded(open));
        }
    }

    pub fn hide(&self) {
        let mode = self.mode.get();
        self.drag.set(None);
        // One that the user is holding goes on moving, and its picture would be left behind.
        let at_once = !is_windows_11() || self.items.borrow().iter().any(|i| i.held);
        if mode.is_passing() && at_once {
            // Windows 10 fades each picture on its own, and the desktop would be seen through every window. So they give
            // way at once, when what is behind is exactly the same.
            self.keep_up();
            self.place_pictures();
            for _ in 0..2 {
                let _ = unsafe { DwmFlush() };
            }
        }
        self.dropped.set(None);
        self.mode.set(Mode::Hidden);
        self.tell_dock(false);
        if mode.is_passing()
            && !at_once
            && let Some(sheet) = self.view.borrow().as_ref().and_then(|v| v.sheet.as_ref())
        {
            // The real windows are already behind, in the same place. What little is different, such as a shadow that
            // Windows draws in its own way, comes little by little.
            const STEPS: i32 = 6;
            unsafe {
                let _ = ShowWindow(self.back, SW_HIDE);
                // Until it has really gone: it is black, and the whole screen would be darker for a moment.
                let _ = DwmFlush();
            }
            for step in 1..=STEPS {
                sheet.fade(1.0 - step as f32 / STEPS as f32);
                sheet.commit();
                let _ = unsafe { DwmFlush() };
            }
        }
        unsafe {
            let _ = ShowWindow(self.glass, SW_HIDE);
            let _ = ShowWindow(self.back, SW_HIDE);
        }
        self.items.replace(Vec::new());
        self.landed.replace(None);
        self.desktop.replace(Vec::new());
        self.open.set(0.0);
        if let Some(sheet) = self.view.borrow_mut().as_mut().and_then(|v| v.sheet.as_mut()) {
            sheet.clear();
            sheet.leave_desktop();
            sheet.fade(1.0);
            sheet.commit();
        }
    }

    // The mouse and the keyboard.

    fn hit(&self, x: f32, y: f32) -> Option<Spot> {
        if self.mode.get() == Mode::Overview {
            let monitor = self.monitor_at(x, y);
            let (tiles, plus) = self.tiles(monitor);
            let s = self.scale_of(monitor);
            for (i, tile) in tiles.iter().enumerate() {
                if tiles.len() > 1 && contains(&remove_button(tile, s), x, y) {
                    return Some(Spot::RemoveSpace(i));
                }
                if contains(&RectF { bottom: tile.bottom + LABEL * s, ..*tile }, x, y) {
                    return Some(Spot::Space(i));
                }
            }
            if contains(&plus, x, y) && tiles.len() < MOST {
                return Some(Spot::AddSpace);
            }
        }
        let current = self.goal.get().round() as usize;
        let items = self.items.borrow();
        let found = items.iter().rev().find(|i| i.space == Some(current) && contains(&i.shown, x, y));
        found.map(|i| Spot::Window(i.owner))
    }

    fn on_move(&self, x: f32, y: f32) {
        self.pointer.set((x, y));
        if let Some(mut drag) = self.drag.get() {
            let s = self.scale();
            if !drag.moved && (x - drag.from.0).hypot(y - drag.from.1) > 6.0 * s {
                drag.moved = true;
                let main = self.items.borrow().iter().find(|i| i.owner == drag.window && i.part == window(i.owner)).map(|i| (i.shown, i.home));
                let Some((r, home)) = main else { return self.drag.set(None) };
                let part = |at: f32, from: f32, to: f32| ((at - from) / (to - from).max(1.0)).clamp(0.0, 1.0);
                drag.grip = (part(drag.from.0, r.left, r.right), part(drag.from.1, r.top, r.bottom));
                drag.full = (r.right - r.left) / (home.right - home.left).max(1.0);
                drag.size = Spring::at(drag.full);
                self.lift(drag.window);
            }
            self.drag.set(Some(drag));
            if drag.moved {
                self.hover.set(self.hit_space(x, y));
                self.clock.wake();
                self.run_and_tell();
            }
            return;
        }
        let hover = self.hit(x, y);
        if self.hover.replace(hover) != hover {
            self.selected.set(None);
            self.refresh();
        }
    }

    fn hit_space(&self, x: f32, y: f32) -> Option<Spot> {
        self.hit(x, y).and_then(|spot| match spot {
            Spot::RemoveSpace(i) => Some(Spot::Space(i)),
            Spot::Window(_) => None,
            other => Some(other),
        })
    }

    /// Its picture has to be above the others and the row of spaces.
    fn lift(&self, id: Id) {
        let view = self.view.borrow();
        for item in self.items.borrow_mut().iter_mut().filter(|i| i.owner == id) {
            match (&mut item.picture, view.as_ref().and_then(|v| v.sheet.as_ref())) {
                (Picture::Card(card), Some(sheet)) => sheet.lift(card),
                (picture, _) => {
                    if let Some(new) = Thumbnail::new(self.glass, item.part) {
                        *picture = Picture::Plain(new);
                    }
                }
            }
        }
    }

    fn on_press(&self, x: f32, y: f32) {
        self.pointer.set((x, y));
        if self.mode.get() == Mode::Overview
            && let Some(Spot::Window(id)) = self.hit(x, y)
        {
            self.drag.set(Some(Drag { window: id, from: (x, y), moved: false, grip: (0.5, 0.5), size: Spring::at(1.0), full: 1.0 }));
        }
    }

    fn on_release(&self, x: f32, y: f32) {
        if let Some(drag) = self.drag.take().filter(|d| d.moved) {
            match self.hit_space(x, y) {
                Some(Spot::Space(i)) => self.drop_in(drag.window, i),
                Some(Spot::AddSpace) => self.drop_in(drag.window, self.count.get()),
                _ => {}
            }
            self.clock.wake();
            return self.run_and_tell();
        }
        let choice = match (self.hit(x, y), self.mode.get()) {
            (Some(Spot::Window(id)), Mode::Beside) => Choice::Beside(id),
            (Some(Spot::Window(id)), _) => Choice::Window(id),
            (Some(Spot::Space(i)), _) => Choice::Space(i),
            (Some(Spot::RemoveSpace(i)), _) => Choice::RemoveSpace(i),
            (Some(Spot::AddSpace), _) => Choice::AddSpace,
            (None, _) => Choice::Leave,
        };
        (self.listener)(choice);
    }

    fn refresh(&self) {
        if !self.running.get() {
            self.place_pictures();
            self.paint();
        }
    }

    fn on_key(&self, key: VIRTUAL_KEY) {
        match key {
            VK_ESCAPE => (self.listener)(Choice::Leave),
            VK_RETURN | VK_SPACE => {
                let beside = self.mode.get() == Mode::Beside;
                match self.selected.get() {
                    Some(id) if beside => (self.listener)(Choice::Beside(id)),
                    Some(id) => (self.listener)(Choice::Window(id)),
                    None => (self.listener)(Choice::Leave),
                }
            }
            VK_DELETE => {
                if let Some(id) = self.selected.get() {
                    (self.listener)(Choice::Close(id));
                }
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_TAB => self.select(key),
            VIRTUAL_KEY(n @ 0x31..=0x39) if self.mode.get() == Mode::Overview => {
                let i = (n - 0x31) as usize;
                if i < self.count.get() {
                    (self.listener)(Choice::Space(i));
                }
            }
            _ => {}
        }
    }

    /// The nearest window in a direction.
    fn select(&self, key: VIRTUAL_KEY) {
        let current = self.goal.get().round() as usize;
        let list: Vec<(Id, (f32, f32))> = {
            let items = self.items.borrow();
            let mine = items.iter().filter(|i| i.space == Some(current) && i.part == window(i.owner));
            mine.map(|i| (i.owner, ((i.goal.left + i.goal.right) / 2.0, (i.goal.top + i.goal.bottom) / 2.0))).collect()
        };
        let mut order = list.clone();
        order.sort_by_key(|(_, (x, y))| (*y as i32 / 40, *x as i32));
        let now = self.selected.get().and_then(|id| list.iter().find(|(i, _)| *i == id)).copied();
        let next = match now {
            None => order.first().map(|(id, _)| *id),
            Some((id, _)) if key == VK_TAB => {
                let at = order.iter().position(|(i, _)| *i == id).unwrap_or(0);
                order.get((at + 1) % order.len()).map(|(id, _)| *id)
            }
            Some((id, (x, y))) => {
                let ahead = |(px, py): (f32, f32)| match key {
                    VK_LEFT => (x - px, (y - py).abs()),
                    VK_RIGHT => (px - x, (y - py).abs()),
                    VK_UP => (y - py, (x - px).abs()),
                    _ => (py - y, (x - px).abs()),
                };
                let far = |p: (f32, f32)| ahead(p).0 + 2.0 * ahead(p).1;
                let best = list.iter().filter(|(i, p)| *i != id && ahead(*p).0 > 1.0).min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
                best.map(|(i, _)| *i).or(Some(id))
            }
        };
        self.selected.set(next);
        self.hover.set(None);
        self.refresh();
    }

    #[cfg(debug_assertions)]
    pub fn describe(&self) -> String {
        let items: Vec<String> = self.items.borrow().iter().map(|i| format!("{}@{:?}{:?}", i.owner, i.space, crate::windows_now::pack(&RECT { left: i.shown.left as i32, top: i.shown.top as i32, right: i.shown.right as i32, bottom: i.shown.bottom as i32 }))).collect();
        format!("mode={:?} at={:.2} open={:.2} items={items:?}", self.mode.get(), self.at.get().value, self.open.get())
    }
}

/// How fast everything goes to its place: it starts slowly, and arrives slowly.
const SOFT: f32 = 17.0;

/// Thickness of the line around the window that is chosen, in device-independent pixels.
const LINE: f32 = 2.5;

/// Where a window was on its way, for it to go on from there.
struct Moving {
    part: HWND,
    shown: RectF,
    sides: [Spring; 4],
    pose: [Spring; 2],
    used: Spring,
}

impl Item {
    fn moving(&self) -> Moving {
        Moving { part: self.part, shown: self.shown, sides: self.sides, pose: self.pose, used: self.used }
    }

    fn size_at_home(&self) -> (f32, f32) {
        (self.home.right - self.home.left, self.home.bottom - self.home.top)
    }

    fn soft(&self) -> Option<Cast> {
        self.shadow.map(|(scale, dark)| shadow::of_window(self.size_at_home(), scale, dark))
    }

    fn zoom(&self, r: &RectF) -> f32 {
        (r.right - r.left) / (self.home.right - self.home.left).max(1.0)
    }

    /// From 0, in its true size, to 1, when it is clearly a miniature. One that is only narrower is not.
    fn smallness(&self, r: &RectF) -> f32 {
        let down = (r.bottom - r.top) / (self.home.bottom - self.home.top).max(1.0);
        ((1.0 - self.zoom(r).max(down)) / 0.2).clamp(0.0, 1.0)
    }
}

/// The curve of the corners of a window that is seen at `r`: as large as they are seen, but never so small that they
/// would look like broken ones.
fn bend(item: &Item, r: &RectF) -> f32 {
    match item.shadow {
        Some((scale, _)) if is_windows_11() => 8.0 * scale * item.zoom(r).max(0.25) * if item.flat { item.smallness(r) } else { 1.0 },
        _ => 0.0,
    }
}

/// The picture of a space among all those of the sheet.
fn tile_number(monitor: usize, space: usize) -> usize {
    monitor * MOST + space
}

/// How large the picture of a space is in the row at the top.
fn tile_size(monitor: &Monitor) -> (f32, f32) {
    let h = (TILE * monitor.scale).round();
    ((h * width(&monitor.rect) as f32 / height(&monitor.rect) as f32).round(), h)
}

/// The row of spaces around `middle`, and the button at its end. `grown` is how many of the `count` have their place:
/// the last one begins as large as half of it, where the button was, and the others make room for it.
fn row(count: usize, grown: f32, middle: f32, top: f32, (w, h): (f32, f32), gap: f32, plus: f32) -> (Vec<RectF>, RectF) {
    let left = (middle - (grown * (w + gap) + plus) / 2.0).round();
    let place = |i: usize| {
        let there = (grown - i as f32).clamp(0.0, 1.0);
        let x = left + i as f32 * (w + gap);
        if there == 1.0 {
            return rect(x, top, w, h);
        }
        // From the middle of the button to the middle of its place.
        let (x, size) = (x + (plus + (w - plus) * there) / 2.0, 0.5 + 0.5 * there);
        rect(x - w * size / 2.0, top + h * (1.0 - size) / 2.0, w * size, h * size)
    };
    ((0..count).map(place).collect(), rect(left + grown * (w + gap), top, plus, h))
}

/// Where a part of a window goes when the window, which is at `home`, has its corner at a point and another size.
fn laid(part: &RectF, home: &RectF, (left, top): (f32, f32), size: f32) -> RectF {
    rect(left + (part.left - home.left) * size, top + (part.top - home.top) * size, (part.right - part.left) * size, (part.bottom - part.top) * size)
}

/// How much of a window its picture leaves out at the beginning and at the end, in one direction. It is as long as `all`,
/// with a border of `first` and `last` that is not always seen, and its picture as `picture`.
///
/// Most windows go without both. A maximized one that draws its own frame keeps the first one where it has something in
/// it: at the top, and at the left once it does not touch the edge of the screen.
fn left_out(all: i32, picture: i32, first: i32, last: i32) -> (i32, i32) {
    match all - picture {
        0 => (0, 0),
        less if less == last && first != 0 => (0, last),
        _ => (first, last),
    }
}

/// What the picture of a window that goes to `place` covers there. `now` is where it is, and `size` that of the picture.
///
/// A maximized window is larger than its place, with its border out of it. Windows cuts some of it while it is on
/// screen, and nothing when it is away, so the picture has to be cut here if `cuts`: that is the second result.
pub fn pictured(part: HWND, place: &RECT, now: &RECT, size: (i32, i32), cuts: bool) -> (RECT, Option<RECT>) {
    let frame = visible_frame(part).unwrap_or(*now);
    let (left, right) = left_out(width(now), size.0, frame.left - now.left, now.right - frame.right);
    let (top, bottom) = left_out(height(now), size.1, frame.top - now.top, now.bottom - frame.bottom);
    let whole = RECT { left: place.left + left, top: place.top + top, right: place.right - right, bottom: place.bottom - bottom };
    if !cuts || !unsafe { IsZoomed(part) }.as_bool() {
        return (whole, None);
    }
    let list = monitors();
    let most = list.iter().max_by_key(|m| shared(&m.rect, &whole).map_or(0, |s| width(&s) as i64 * height(&s) as i64));
    // Some fill the monitor, and not only its part for windows.
    let areas = most.map(|m| [crate::tiling::work_area(m), m.rect]).into_iter().flatten();
    let (seen, cut) = areas.map(|area| cut_to(&whole, size, &area)).find(|(_, cut)| cut.is_some()).unwrap_or((whole, None));
    // Windows counts it from the corner of the window, and not from that of what it shows.
    (seen, cut.map(|c| RECT { left: c.left + left, top: c.top + top, right: c.right + left, bottom: c.bottom + top }))
}

fn shared(a: &RECT, b: &RECT) -> Option<RECT> {
    overlap(a, b).then(|| RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) })
}

/// The part of a picture at `whole` that is inside `area`: where it goes, and what it is in the pixels of the picture.
fn cut_to(whole: &RECT, size: (i32, i32), area: &RECT) -> (RECT, Option<RECT>) {
    const BORDER: i32 = 40;
    let Some(seen) = shared(whole, area).filter(|s| s != whole) else { return (*whole, None) };
    let near = [seen.left - whole.left, seen.top - whole.top, whole.right - seen.right, whole.bottom - seen.bottom];
    // More than a border is not one: the bar or the dock have just changed, and the window will follow.
    if near.iter().any(|n| *n > BORDER) || size != (width(whole), height(whole)) {
        return (*whole, None);
    }
    let cut = RECT { left: near[0], top: near[1], right: size.0 - near[2], bottom: size.1 - near[3] };
    (seen, Some(cut))
}

/// Windows with a frame have a shadow, unless they fill the screen.
pub fn has_frame(hwnd: HWND) -> bool {
    let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32);
    style.contains(WS_THICKFRAME) || style.contains(WS_CAPTION)
}

/// Beside the name of a space.
fn remove_button(tile: &RectF, s: f32) -> RectF {
    rect(tile.right - 24.0 * s, tile.bottom + 4.0 * s, 22.0 * s, 22.0 * s)
}

thread_local! {
    /// The stage is moving, or the user has a window in the hand, and that sets the pace of whatever moves with it.
    static MOVING: Cell<bool> = const { Cell::new(false) };
}

pub fn sets_the_pace() -> bool {
    MOVING.get()
}

pub fn set_the_pace(on: bool) {
    MOVING.set(on);
}

/// Attends what is waiting. Returns false when the program has to end.
///
/// Windows that are moving ask to be painted again as soon as they have been, so after one of them the stage goes on:
/// otherwise it would be still until the other stopped.
pub fn pump() -> bool {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if msg.message == WM_PAINT {
                break;
            }
        }
    }
    true
}

unsafe extern "system" fn back_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_DPICHANGED {
            return LRESULT(0);
        }
        if msg == WM_ERASEBKGND {
            let mut r = RECT::default();
            let _ = GetClientRect(hwnd, &mut r);
            FillRect(HDC(w.0 as *mut _), &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            return LRESULT(1);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

unsafe extern "system" fn glass_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Stage;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let stage = &*raw;
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        let listens = matches!(stage.mode.get(), Mode::Overview | Mode::Beside);
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
            }
            WM_ERASEBKGND => return LRESULT(1),
            // Windows brings to the top the window in use, and this one would hide the bar and the dock.
            WM_WINDOWPOSCHANGING if !stage.rising.get() => (*(l.0 as *mut WINDOWPOS)).flags |= SWP_NOZORDER,
            WM_MOUSEMOVE if listens => stage.on_move(point().0, point().1),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if listens => {
                SetCapture(hwnd);
                stage.on_press(point().0, point().1);
            }
            WM_LBUTTONUP if listens => {
                let _ = ReleaseCapture();
                stage.on_release(point().0, point().1);
            }
            WM_MBUTTONUP if listens => {
                if let Some(Spot::Window(id)) = stage.hit(point().0, point().1) {
                    (stage.listener)(Choice::Close(id));
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if listens => stage.on_key(VIRTUAL_KEY(w.0 as u16)),
            // Something else took the place in front.
            WM_ACTIVATE if w.0 & 0xFFFF == 0 && listens => (stage.listener)(Choice::Lost),
            // It covers monitors of different scales, and keeps its size on all of them.
            WM_DPICHANGED => {}
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Windows 11 gives them at 150 %.
    #[test]
    fn a_picture_leaves_out_what_is_not_seen_of_its_window() {
        // Any window: its border at the sides and below. One with a frame of Windows, maximized: nothing.
        assert_eq!((left_out(1622, 1600, 11, 11), left_out(1011, 1000, 0, 11)), ((11, 11), (0, 11)));
        assert_eq!((left_out(3864, 3864, 12, 12), left_out(2136, 2136, 12, 12)), ((0, 0), (0, 0)));
        // One that draws its own, maximized, and then narrower at the left.
        assert_eq!((left_out(3862, 3840, 11, 11), left_out(2182, 2171, 11, 11)), ((11, 11), (0, 11)));
        assert_eq!(left_out(3538, 3527, 11, 11), (0, 11));
        // A picture that is still of another size.
        assert_eq!(left_out(3538, 3840, 11, 11), (11, 11));
    }

    #[test]
    fn a_maximized_window_is_cut_and_not_squeezed() {
        let screen = RECT { left: 0, top: 0, right: 3840, bottom: 2160 };
        // What covers the picture of a maximized one, and of one that has given room at its left.
        let (whole, narrow) = (RECT { left: 0, top: -11, right: 3840, bottom: 2160 }, RECT { left: 313, top: -11, right: 3840, bottom: 2160 });
        assert_eq!(cut_to(&whole, (3840, 2171), &screen), (screen, Some(RECT { left: 0, top: 11, right: 3840, bottom: 2171 })));
        assert_eq!(cut_to(&narrow, (3527, 2171), &screen), (RECT { left: 313, ..screen }, Some(RECT { left: 0, top: 11, right: 3527, bottom: 2171 })));
    }

    #[test]
    fn a_new_space_comes_from_the_button_and_the_others_make_room() {
        let at = |count, grown| row(count, grown, 1000.0, 50.0, (160.0, 90.0), 16.0, 54.0);
        let middle = |r: &RectF| (r.left + r.right) / 2.0;
        let (before, button) = at(2, 2.0);
        // It begins where the button was, and nothing else moves yet.
        let (first, _) = at(3, 2.0);
        assert_eq!((first[0].left, first[1].left), (before[0].left, before[1].left));
        assert!((middle(&first[2]) - middle(&button)).abs() < 1.0 && first[2].right - first[2].left == 80.0);
        // On the way everything goes to one side only, and it grows.
        let mut last = first;
        for i in 1..=20 {
            let (now, _) = at(3, 2.0 + i as f32 / 20.0);
            assert!(now[0].left <= last[0].left && now[1].left <= last[1].left);
            assert!(now[2].right - now[2].left > last[2].right - last[2].left);
            last = now;
        }
        // And it ends as if it had always been there.
        let (after, end) = at(3, 3.0);
        assert_eq!(last[2].left, after[2].left);
        assert_eq!((after[2].right - after[2].left, after[2].left - after[1].left, end.left - after[2].left), (160.0, 176.0, 176.0));
    }

    #[test]
    fn dialogs_go_with_the_window_that_is_held() {
        let home = rect(100.0, 50.0, 800.0, 600.0);
        let held = laid(&rect(300.0, 250.0, 200.0, 100.0), &home, (1000.0, 10.0), 0.5);
        assert_eq!((held.left, held.top, held.right, held.bottom), (1100.0, 110.0, 1200.0, 160.0));
        let whole = laid(&home, &home, (0.0, 0.0), 0.25);
        assert_eq!((whole.right, whole.bottom), (200.0, 150.0));
    }

    fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    /// With the measures of a real maximized window, which goes out of the screen by its border.
    #[test]
    fn a_maximized_picture_shows_only_what_is_seen() {
        let area = r(0, 48, 3840, 2160);
        // Windows 11, away: the whole window. Then on screen, already cut.
        assert_eq!(cut_to(&r(-11, 37, 3851, 2171), (3862, 2134), &area), (area, Some(r(11, 11, 3851, 2123))));
        assert_eq!(cut_to(&area, (3840, 2112), &area), (area, None));
        // Windows 10, away: without most of the border, but not at the top.
        let area = r(0, 0, 1920, 1040);
        assert_eq!(cut_to(&r(-1, -8, 1921, 1041), (1922, 1049), &area), (area, Some(r(1, 8, 1921, 1048))));
    }

    #[test]
    fn what_is_not_a_border_is_not_cut() {
        let whole = r(0, 0, 1920, 1080);
        // A dock that has just taken its place, a window of another monitor and a picture of another size.
        for (area, size) in [(r(0, 0, 1920, 900), (1920, 1080)), (r(1920, 0, 3840, 1080), (1920, 1080)), (r(0, 32, 1920, 1080), (1900, 1080))] {
            assert_eq!(cut_to(&whole, size, &area), (whole, None));
        }
    }
}
