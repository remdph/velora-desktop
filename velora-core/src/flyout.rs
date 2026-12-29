//! Velora's own menu: larger rows with icons, submenus and full keyboard control, on the theme's material.

use crate::anim::{Clock, Glide};
use crate::backdrop::Monitor;
use crate::gfx::{self, Bitmap, Canvas, Font, Gfx, Pixels, RectF, Surface, contains, rect};
use crate::material::{self, Applied, Material, Shape};
use crate::shell::Pidl;
use crate::shell::images::ImageLoader;
use crate::theme::Theme;
use crate::win::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Menu");
const MSG_IMAGE: u32 = WM_APP + 1;
/// Looks for clicks outside, which other programs' windows receive.
const TIMER_OUTSIDE: usize = 1;
/// Opens or closes submenus once the pointer rests.
const TIMER_REST: usize = 2;

/// How much of the height of the screen a menu may take. A longer one scrolls.
const TALLEST: f32 = 0.7;
/// How fast it scrolls.
const PULL: f32 = 24.0;
/// The bar at its side, in device-independent pixels: how wide it is seen, how wide with the mouse on it, and how much
/// room it has to take it.
const BAR: f32 = 3.0;
const BAR_TAKEN: f32 = 6.0;
const BAR_ROOM: f32 = 12.0;

/// A submenu that is made when it is opened.
#[derive(Clone)]
pub(crate) struct Later(pub Rc<dyn Fn() -> Flyout>);

impl std::fmt::Debug for Later {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("later")
    }
}

impl PartialEq for Later {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Command(u32),
    Submenu(Flyout),
    Later(Later),
    Separator,
    Heading,
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub kind: Kind,
    pub label: String,
    pub glyph: Option<char>,
    /// Path or shell name to take the icon from.
    pub image: Option<String>,
    /// The icon itself.
    pub picture: Option<Rc<Pixels>>,
    /// All of the option, as its program draws it.
    pub drawn: Option<Rc<Pixels>>,
    pub hint: String,
    pub enabled: bool,
    pub checked: bool,
    /// What a double click would do.
    pub strong: bool,
    /// The letter that chooses it.
    pub key: Option<char>,
}

impl Item {
    pub fn new(kind: Kind, label: &str) -> Self {
        Self {
            kind,
            label: label.to_owned(),
            glyph: None,
            image: None,
            picture: None,
            drawn: None,
            hint: String::new(),
            enabled: true,
            checked: false,
            strong: false,
            key: None,
        }
    }
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        (&self.kind, &self.label, self.glyph, &self.image, &self.hint, self.enabled, self.checked)
            == (&other.kind, &other.label, other.glyph, &other.image, &other.hint, other.enabled, other.checked)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flyout {
    items: Vec<Item>,
    /// With lower rows, for menus with many options.
    compact: bool,
}

/// Where a menu goes from the point it is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Place {
    /// Its corner is there.
    Corner,
    /// It opens from the mouse, to the side where there is room.
    Pointer,
    /// Centred over it.
    Above,
}

impl Flyout {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&mut self, kind: Kind, label: &str, glyph: Option<char>) -> &mut Self {
        self.items.push(Item { glyph, ..Item::new(kind, label) });
        self
    }

    pub(crate) fn compact() -> Self {
        Self { compact: true, ..Self::default() }
    }

    pub(crate) fn add(&mut self, item: Item) {
        self.items.push(item);
    }

    /// Before all the others.
    pub(crate) fn add_first(&mut self, item: Item) {
        self.items.insert(0, item);
    }

    pub(crate) fn has(&self, label: &str) -> bool {
        self.items.iter().any(|i| i.label == label)
    }

    #[cfg(test)]
    pub(crate) fn starts_with(&self, other: &Self) -> bool {
        self.items.starts_with(&other.items)
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.items.len()
    }

    #[cfg(test)]
    pub(crate) fn inside(&self, label: &str) -> Option<Self> {
        match &self.items.iter().find(|i| i.label == label)?.kind {
            Kind::Submenu(menu) => Some(menu.clone()),
            Kind::Later(make) => Some(make.0()),
            _ => None,
        }
    }

    /// A menu does not end with a line.
    pub(crate) fn tidy(&mut self) {
        while self.items.last().is_some_and(|i| i.kind == Kind::Separator) {
            self.items.pop();
        }
    }

    pub fn item(&mut self, id: u32, glyph: char, label: &str) -> &mut Self {
        self.push(Kind::Command(id), label, Some(glyph))
    }

    /// An option with the icon of a file or program.
    pub fn file(&mut self, id: u32, source: &str, label: &str) -> &mut Self {
        self.push(Kind::Command(id), label, None);
        self.items.last_mut().unwrap().image = Some(source.to_owned());
        self
    }

    /// Text at the right of the last option, such as its shortcut.
    pub fn hint(&mut self, hint: &str) -> &mut Self {
        if let Some(last) = self.items.last_mut() {
            last.hint = hint.to_owned();
        }
        self
    }

    /// Marks the last option as the one in use.
    pub fn check(&mut self, checked: bool) -> &mut Self {
        if let Some(last) = self.items.last_mut() {
            last.checked = checked;
        }
        self
    }

    /// Disables the last option unless `enabled`.
    pub fn when(&mut self, enabled: bool) -> &mut Self {
        if let Some(last) = self.items.last_mut() {
            last.enabled = enabled;
        }
        self
    }

    pub fn submenu(&mut self, glyph: char, label: &str, menu: Flyout) -> &mut Self {
        let empty = menu.items.is_empty();
        self.push(Kind::Submenu(menu), label, Some(glyph)).when(!empty)
    }

    pub fn separator(&mut self) -> &mut Self {
        if self.items.last().is_some_and(|i| i.kind != Kind::Separator) {
            self.push(Kind::Separator, "", None);
        }
        self
    }

    pub fn heading(&mut self, label: &str) -> &mut Self {
        self.push(Kind::Heading, label, None)
    }

    /// The next option that can be chosen, going round at the ends.
    fn step(&self, from: Option<usize>, down: bool) -> Option<usize> {
        let count = self.items.len();
        let start = from.unwrap_or(if down { count.wrapping_sub(1) } else { 0 });
        (1..=count)
            .map(|n| if down { (start + n) % count } else { (start + count - n % count) % count })
            .find(|&i| self.items[i].selectable())
    }
}

impl Item {
    fn opens(&self) -> bool {
        self.enabled && matches!(self.kind, Kind::Submenu(_) | Kind::Later(_))
    }

    fn selectable(&self) -> bool {
        self.enabled && matches!(self.kind, Kind::Command(_)) || self.opens()
    }
}

struct Fonts {
    text: Font,
    strong: Font,
    small: Font,
    glyphs: Font,
    arrow: Font,
}

/// One open panel: the menu itself or a submenu.
struct Level {
    hwnd: HWND,
    items: Flyout,
    rows: Vec<RectF>,
    size: (f32, f32),
    /// Height of all the rows, which may be more than what fits.
    length: f32,
    scroll: Cell<f32>,
    /// Where it is going.
    goal: Cell<f32>,
    glide: Glide,
    clock: Clock,
    /// Where the bar was taken, from its top.
    taken: Cell<Option<f32>>,
    /// The mouse is where the bar is.
    on_bar: Cell<bool>,
    surface: Surface,
    applied: Applied,
    _material: Material,
    _loader: Option<ImageLoader>,
    images: RefCell<HashMap<usize, Bitmap>>,
    hover: Cell<Option<usize>>,
    /// Row whose submenu is open.
    opened: Cell<Option<usize>>,
}

/// Device-independent sizes.
#[derive(Clone, Copy)]
struct Measures {
    row: f32,
    text: f32,
    icon: f32,
    narrowest: f32,
}

struct Session {
    gfx: Rc<Gfx>,
    theme: Theme,
    monitor: Monitor,
    fonts: Fonts,
    measures: Measures,
    levels: RefCell<Vec<Rc<Level>>>,
    chosen: Cell<Option<u32>>,
    done: Cell<bool>,
    /// The press that opened the menu must end before a click elsewhere can close it.
    armed: Cell<bool>,
    opened_at: Instant,
}

thread_local! {
    static SESSION: RefCell<Option<Rc<Session>>> = const { RefCell::new(None) };
}

fn session() -> Option<Rc<Session>> {
    SESSION.with_borrow(|s| s.clone())
}

/// Whether a menu is on screen.
pub fn is_open() -> bool {
    session().is_some_and(|s| !s.done.get())
}

/// Closes the open menu, if any.
pub fn dismiss() {
    if let Some(session) = session() {
        session.done.set(true);
    }
}

impl Flyout {
    /// Shows the menu with its top-left corner at `at`, and returns the chosen option. Runs its own message
    /// loop. Asking for a menu while one is open closes it instead, so that its button works as a switch.
    pub fn show(&self, at: POINT, gfx: &Rc<Gfx>, theme: &Theme, monitor: &Monitor) -> Option<u32> {
        self.show_at(at, Place::Corner, gfx, theme, monitor).inspect_err(|e| crate::log!("menu: {e}")).unwrap_or_default()
    }

    pub(crate) fn show_at(&self, at: POINT, place: Place, gfx: &Rc<Gfx>, theme: &Theme, monitor: &Monitor) -> Result<Option<u32>> {
        if session().is_some() {
            dismiss();
            return Ok(None);
        }
        let before = unsafe { GetForegroundWindow() };
        let run = || -> Result<Rc<Session>> {
            let (s, look) = (monitor.scale, &theme.menu);
            let measures = if self.compact {
                Measures { row: (look.row_height * 0.82).max(24.0), text: (look.font_size - 0.5).max(9.0), icon: look.icon_size * 0.9, narrowest: 200.0 }
            } else {
                Measures { row: look.row_height, text: look.font_size, icon: look.icon_size, narrowest: look.min_width }
            };
            let (font, icons) = (&theme.fonts.text, &theme.fonts.icons);
            let session = Rc::new(Session {
                gfx: gfx.clone(),
                theme: theme.clone(),
                monitor: *monitor,
                fonts: Fonts {
                    text: gfx.font(font, measures.text * s, gfx::REGULAR)?,
                    strong: gfx.font(font, measures.text * s, gfx::SEMIBOLD)?,
                    small: gfx.font(font, (measures.text - 1.5) * s, gfx::REGULAR)?,
                    glyphs: gfx.font(icons, measures.icon * s, gfx::REGULAR)?,
                    arrow: gfx.font(icons, 11.0 * s, gfx::REGULAR)?,
                },
                measures,
                levels: RefCell::default(),
                chosen: Cell::default(),
                done: Cell::default(),
                armed: Cell::default(),
                opened_at: Instant::now(),
            });
            SESSION.set(Some(session.clone()));
            let root = session.open(self.clone(), at, place, None)?;
            unsafe {
                let _ = SetForegroundWindow(root.hwnd);
                SetTimer(Some(root.hwnd), TIMER_OUTSIDE, 25, None);
            }
            pump_until(&session.done);
            Ok(session)
        };
        let result = run();
        let session = session();
        SESSION.set(None);
        if let Some(session) = session {
            let ours = session.levels.borrow().first().is_some_and(|l| unsafe { GetForegroundWindow() } == l.hwnd);
            session.close_from(0);
            // The user goes back to the window they were working in.
            if ours && !before.is_invalid() {
                let _ = unsafe { SetForegroundWindow(before) };
            }
        }
        result.map(|s| s.chosen.get())
    }
}

impl Session {
    /// Lays out a panel and shows it. `beside` is the row of the parent it belongs to, on screen.
    fn open(&self, items: Flyout, at: POINT, place: Place, beside: Option<RECT>) -> Result<Rc<Level>> {
        // The shadow of Windows 10 is square, and shows behind the round corners.
        let shadow = if crate::win::is_windows_11() { CS_DROPSHADOW } else { WNDCLASS_STYLES(0) };
        register_class(CLASS, shadow, Some(wndproc));
        let s = self.monitor.scale;
        let (look, sizes) = (&self.theme.menu, self.measures);
        let measure = |text: &str, font: &Font| {
            self.gfx.layout(text, font, 900.0 * s, 40.0 * s).map_or(0.0, |l| gfx::measure(&l).0)
        };
        let pad = look.padding * s;
        let mut widest = sizes.narrowest * s;
        for item in &items.items {
            let hint = if item.hint.is_empty() { 0.0 } else { measure(&item.hint, &self.fonts.small) + 36.0 * s };
            let side = self.text_left() + if matches!(item.kind, Kind::Submenu(_) | Kind::Later(_)) { 44.0 * s } else { 18.0 * s };
            let label = item.drawn.as_ref().map_or_else(|| measure(&item.label, if item.strong { &self.fonts.strong } else { &self.fonts.text }), |d| d.width as f32);
            widest = widest.max(side + label + hint + 2.0 * pad);
        }
        let w = widest.min(560.0 * s).round();
        let mut y = pad;
        let mut rows = Vec::new();
        for item in &items.items {
            let h = match item.kind {
                Kind::Separator => 9.0 * s,
                Kind::Heading => sizes.row * 0.8 * s,
                _ => item.drawn.as_ref().map_or(0.0, |d| d.height as f32).max(sizes.row * s),
            };
            rows.push(rect(pad, y, w - 2.0 * pad, h.round()));
            y += h.round();
        }
        let length = (y + pad).round();

        let m = self.monitor.rect;
        let gap = (6.0 * s) as i32;
        // What does not fit is reached with the wheel, the bar or the keyboard.
        let h = tall(&rows, length, (m.bottom - m.top) as f32 * TALLEST);
        let (iw, ih) = (w as i32, h as i32);
        let left = match beside {
            // Submenus open to the right, or to the left where there is no room.
            Some(row) if row.right + iw - gap / 2 > m.right => row.left - iw + gap / 2,
            Some(row) => row.right - gap / 2,
            None if place == Place::Above => at.x - iw / 2,
            None if place == Place::Pointer && at.x + iw + gap > m.right => at.x - iw,
            None => at.x,
        };
        let left = left.clamp(m.left + gap, (m.right - iw - gap).max(m.left + gap));
        let top = match place {
            Place::Above => at.y - ih,
            Place::Pointer if at.y + ih + gap > m.bottom && at.y - ih >= m.top => at.y - ih,
            _ => at.y,
        };
        let top = top.clamp(m.top, (m.bottom - ih - gap).max(m.top));
        let area = RECT { left, top, right: left + iw, bottom: top + ih };
        let mut ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        if beside.is_some() {
            // The keyboard stays with the first panel.
            ex |= WS_EX_NOACTIVATE;
        }
        let hwnd = create_window(CLASS, "", ex, WS_POPUP, area, None)?;
        let material = Material::new(hwnd);
        let applied = material.apply(&self.theme, &look.material, Shape::Floating(look.radius), s);
        material.resize(w, h);
        let sources: Vec<(usize, &String)> =
            items.items.iter().enumerate().filter_map(|(i, item)| Some((i, item.image.as_ref()?))).collect();
        let loader = (!sources.is_empty()).then(|| ImageLoader::new(hwnd, MSG_IMAGE, 2));
        if let Some(loader) = &loader {
            for (i, source) in sources.iter().rev() {
                if let Ok(pidl) = Pidl::parse(source) {
                    loader.request(pidl, i.to_string(), (sizes.icon * 1.15 * s).round() as u32, true);
                }
            }
        }
        let mut images = HashMap::new();
        for (i, item) in items.items.iter().enumerate() {
            if let Some(pixels) = item.drawn.as_ref().or(item.picture.as_ref()) {
                images.insert(i, self.gfx.bitmap(pixels)?);
            }
        }
        let level = Rc::new(Level {
            hwnd,
            surface: Surface::new(&self.gfx, hwnd, w as u32, h as u32, true)?,
            items,
            rows,
            size: (w, h),
            length,
            scroll: Cell::default(),
            goal: Cell::default(),
            glide: Glide::default(),
            clock: Clock::default(),
            taken: Cell::default(),
            on_bar: Cell::default(),
            applied,
            _material: material,
            _loader: loader,
            images: RefCell::new(images),
            hover: Cell::default(),
            opened: Cell::default(),
        });
        if let Some(chosen) = level.items.items.iter().position(|i| i.checked) {
            level.reveal(chosen);
            level.scroll.set(level.goal.get());
        }
        self.levels.borrow_mut().push(level.clone());
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(level.clone()) as isize);
            crate::fade::appear(hwnd, (0, 0));
            let show = if beside.is_some() { SW_SHOWNOACTIVATE } else { SW_SHOW };
            let _ = ShowWindow(hwnd, show);
        }
        Ok(level)
    }

    /// Where labels start, inside a row.
    fn text_left(&self) -> f32 {
        (if self.theme.menu.icons { self.measures.icon + 26.0 } else { 14.0 }) * self.monitor.scale
    }

    fn level_of(&self, hwnd: HWND) -> Option<usize> {
        self.levels.borrow().iter().position(|l| l.hwnd == hwnd)
    }

    fn level(&self, index: usize) -> Option<Rc<Level>> {
        self.levels.borrow().get(index).cloned()
    }

    fn deepest(&self) -> usize {
        self.levels.borrow().len().saturating_sub(1)
    }

    fn close_from(&self, index: usize) {
        loop {
            let last = {
                let mut levels = self.levels.borrow_mut();
                if levels.len() <= index { None } else { levels.pop() }
            };
            let Some(level) = last else { break };
            crate::fade::vanish(level.hwnd);
        }
        if let Some(parent) = index.checked_sub(1).and_then(|i| self.level(i)) {
            parent.opened.set(None);
            parent.invalidate();
        }
    }

    /// Opens the submenu of a row, closing any other.
    fn open_submenu(&self, index: usize, row: usize, with_keyboard: bool) {
        let Some(level) = self.level(index) else { return };
        if level.opened.get() != Some(row) {
            self.close_from(index + 1);
            if !level.items.items[row].enabled {
                return;
            }
            let menu = match &level.items.items[row].kind {
                Kind::Submenu(menu) => menu.clone(),
                Kind::Later(make) => make.0(),
                _ => return,
            };
            if menu.items.is_empty() {
                return;
            }
            let on_screen = level.row_on_screen(row);
            let pad = (self.theme.menu.padding * self.monitor.scale) as i32;
            let at = POINT { x: on_screen.right, y: on_screen.top - pad };
            if let Err(e) = self.open(menu, at, Place::Corner, Some(on_screen)) {
                return crate::log!("submenu: {e}");
            }
            level.opened.set(Some(row));
            level.hover.set(Some(row));
            level.invalidate();
        }
        if with_keyboard && let Some(child) = self.level(index + 1) {
            child.hover.set(child.items.step(None, true));
            child.invalidate();
        }
    }

    fn choose(&self, index: usize, row: usize) {
        let Some(level) = self.level(index) else { return };
        let item = &level.items.items[row];
        if !item.enabled {
            return;
        }
        match item.kind {
            Kind::Command(id) => {
                self.chosen.set(Some(id));
                self.done.set(true);
            }
            Kind::Submenu(_) | Kind::Later(_) => self.open_submenu(index, row, false),
            _ => {}
        }
    }

    /// Reacts to the pointer having rested on a row.
    fn rested(&self, index: usize) {
        let Some(level) = self.level(index) else { return };
        let Some(row) = level.hover.get() else { return };
        match level.items.items[row].kind {
            Kind::Submenu(_) | Kind::Later(_) => self.open_submenu(index, row, false),
            _ if level.opened.get().is_some() => self.close_from(index + 1),
            _ => {}
        }
    }

    fn check_outside(&self) {
        let down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0 as i32) } < 0;
        let pressed = down(VK_LBUTTON) || down(VK_RBUTTON) || down(VK_MBUTTON);
        if !pressed {
            return self.armed.set(true);
        }
        let p = cursor();
        let inside = self.levels.borrow().iter().any(|l| l.is_under(p));
        if self.armed.get() && !inside {
            self.done.set(true);
        }
    }

    fn on_key(&self, key: VIRTUAL_KEY) {
        // The panel being used is the deepest one with a highlighted row.
        let deepest = self.deepest();
        let index = (0..=deepest).rev().find(|&i| self.level(i).is_some_and(|l| l.hover.get().is_some())).unwrap_or(0);
        let Some(level) = self.level(index) else { return };
        let hover = level.hover.get();
        match key {
            VK_DOWN | VK_UP => {
                self.close_from(index + 1);
                level.hover.set(level.items.step(hover, key == VK_DOWN));
            }
            VK_HOME => level.hover.set(level.items.step(None, true)),
            VK_END => level.hover.set(level.items.step(None, false)),
            VK_RIGHT => {
                if let Some(row) = hover {
                    self.open_submenu(index, row, true);
                }
            }
            VK_LEFT if index > 0 => self.close_from(index),
            VK_ESCAPE if index > 0 => self.close_from(index),
            VK_ESCAPE | VK_MENU | VK_LWIN | VK_RWIN => self.done.set(true),
            VK_RETURN | VK_SPACE => {
                if let Some(row) = hover {
                    match level.items.items[row].kind {
                        Kind::Submenu(_) | Kind::Later(_) => self.open_submenu(index, row, true),
                        _ => self.choose(index, row),
                    }
                }
            }
            _ => {}
        }
        if let Some(row) = level.hover.get() {
            level.reveal(row);
        }
        level.invalidate();
    }

    /// Chooses the option with that letter, or jumps to the next one starting with it.
    fn on_char(&self, c: char) {
        let index = self.deepest();
        let Some(level) = self.level(index) else { return };
        let wanted = c.to_lowercase().next();
        let with_key: Vec<usize> = (0..level.items.items.len()).filter(|&i| level.items.items[i].selectable() && wanted.is_some() && level.items.items[i].key == wanted).collect();
        if let [only] = with_key[..] {
            level.hover.set(Some(only));
            return if level.items.items[only].opens() { self.open_submenu(index, only, true) } else { self.choose(index, only) };
        }
        let count = level.items.items.len();
        let start = level.hover.get().map_or(0, |i| i + 1);
        let found = (0..count).map(|n| (start + n) % count).find(|&i| {
            let item = &level.items.items[i];
            item.selectable() && item.label.chars().next().and_then(|n| n.to_lowercase().next()) == wanted
        });
        if found.is_some() && !c.is_control() {
            level.hover.set(found);
            level.reveal(found.unwrap_or_default());
            level.invalidate();
        }
    }
}

impl Level {
    fn is_under(&self, p: POINT) -> bool {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn scrolls(&self) -> bool {
        self.length > self.size.1
    }

    /// The bar, as (top, length).
    fn bar(&self) -> (f32, f32) {
        let (h, narrow) = (self.size.1, self.rows.first().map_or(0.0, |r| r.top));
        let room = h - 2.0 * narrow;
        let long = (h / self.length * room).max(6.0 * narrow).min(room);
        (narrow + self.scroll.get() / (self.length - h).max(1.0) * (room - long), long)
    }

    fn is_on_bar(&self, p: POINT, scale: f32) -> bool {
        self.scrolls() && p.x as f32 >= self.size.0 - BAR_ROOM * scale
    }

    /// Takes the bar, or brings it to the mouse first.
    fn take_bar(&self, y: f32) {
        let (top, long) = self.bar();
        let inside = (top..top + long).contains(&y);
        self.taken.set(Some(if inside { y - top } else { long / 2.0 }));
        self.drag_bar(y);
        unsafe { SetCapture(self.hwnd) };
    }

    fn drag_bar(&self, y: f32) {
        let Some(from) = self.taken.get() else { return };
        let (h, narrow) = (self.size.1, self.rows.first().map_or(0.0, |r| r.top));
        let room = (h - 2.0 * narrow - self.bar().1).max(1.0);
        self.scroll_to((y - from - narrow) / room * (self.length - h));
        // By hand it does not lag behind.
        self.scroll.set(self.goal.get());
    }

    fn hit(&self, p: POINT) -> Option<usize> {
        let y = p.y as f32 + self.scroll.get();
        self.rows.iter().position(|r| contains(r, p.x as f32, y)).filter(|&i| self.items.items[i].selectable())
    }

    fn scroll_to(&self, to: f32) {
        self.goal.set(to.clamp(0.0, (self.length - self.size.1).max(0.0)).round());
        self.clock.wake();
        self.invalidate();
    }

    /// Brings a row to where it is seen, when there are more than fit.
    fn reveal(&self, row: usize) {
        let (r, at) = (&self.rows[row], self.goal.get());
        let edge = self.rows[0].top;
        if r.top - edge < at {
            self.scroll_to(r.top - edge);
        } else if r.bottom + edge > at + self.size.1 {
            self.scroll_to(r.bottom + edge - self.size.1);
        }
    }

    fn row_on_screen(&self, row: usize) -> RECT {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let (row, up) = (&self.rows[row], self.scroll.get());
        RECT { left: r.left, right: r.right, top: r.top + (row.top - up) as i32, bottom: r.top + (row.bottom - up) as i32 }
    }

    fn draw(&self, c: &Canvas, session: &Session) -> Result<()> {
        let (t, s) = (&session.theme, session.monitor.scale);
        let colors = &t.colors;
        let (w, h) = self.size;
        let elapsed = self.clock.frame();
        if self.scroll.get() != self.goal.get() {
            self.scroll.set(self.glide.go(self.scroll.get(), self.goal.get(), elapsed, PULL, 0.5));
        }
        let moving = self.scroll.get() != self.goal.get();
        self.clock.keep(moving);
        if moving {
            self.invalidate();
        }
        self.applied.draw(c, w, h);
        let up = self.scroll.get().round();
        unsafe { c.dc.PushAxisAlignedClip(&rect(0.0, 0.0, w, h), D2D1_ANTIALIAS_MODE_ALIASED) };
        let drawn = self.draw_rows(c, session, up);
        unsafe { c.dc.PopAxisAlignedClip() };
        if self.scrolls() {
            let (top, long) = self.bar();
            let taken = self.on_bar.get() || self.taken.get().is_some();
            let thick = (if taken { BAR_TAKEN } else { BAR } * s).round();
            let color = if taken { colors.text_secondary } else { colors.text_disabled };
            c.fill_round(rect(w - thick - (2.0 * s).round(), top.round(), thick, long.round()), thick / 2.0, color);
        }
        drawn
    }

    fn draw_rows(&self, c: &Canvas, session: &Session, up: f32) -> Result<()> {
        let (t, s) = (&session.theme, session.monitor.scale);
        let (look, colors, sizes) = (&t.menu, &t.colors, session.measures);
        let (w, h) = self.size;
        let line = (t.shape.line * s).max(1.0).floor();
        let images = self.images.borrow();
        let text_left = session.text_left();
        for (i, (item, r)) in self.items.items.iter().zip(&self.rows).enumerate() {
            let height = r.bottom - r.top;
            let r = &RectF { top: r.top - up, bottom: r.bottom - up, ..*r };
            if r.bottom < 0.0 || r.top > h {
                continue;
            }
            match item.kind {
                Kind::Separator => {
                    let y = ((r.top + r.bottom) / 2.0).round();
                    c.fill(rect(r.left + 10.0 * s, y, r.right - r.left - 20.0 * s, line), colors.stroke);
                    continue;
                }
                Kind::Heading => {
                    let label = session.gfx.layout(&item.label, &session.fonts.small, w, height)?;
                    c.text(&label, r.left + 14.0 * s, r.top, colors.text_secondary);
                    continue;
                }
                _ => {}
            }
            if self.hover.get() == Some(i) || self.opened.get() == Some(i) {
                c.fill_round(*r, (t.shape.radius + 1.0) * s, look.highlight);
            }
            let color = if item.enabled { colors.text } else { colors.text_disabled };
            if item.drawn.is_some() {
                if let Some(image) = images.get(&i) {
                    let (iw, ih) = gfx::bitmap_size(image);
                    c.image(image, rect((r.left + 6.0 * s).round(), ((r.top + r.bottom - ih) / 2.0).round(), iw, ih), 1.0);
                }
                continue;
            }
            let marked_left = item.checked && item.glyph.is_none();
            let glyph = if marked_left { Some('\u{E73E}') } else { item.glyph };
            if look.icons || marked_left {
                let side = (sizes.icon * 1.15 * s).round();
                let at = rect((r.left + 12.0 * s).round(), ((r.top + r.bottom - side) / 2.0).round(), side, side);
                if let Some(glyph) = glyph {
                    let glyph = session.gfx.layout(&glyph.to_string(), &session.fonts.glyphs, 3.0 * side, height)?;
                    let x = at.left + (side - gfx::measure(&glyph).0) / 2.0;
                    c.text(&glyph, x.round(), r.top, color);
                } else if let Some(image) = images.get(&i) {
                    let (iw, ih) = gfx::bitmap_size(image);
                    let k = side / iw.max(ih);
                    let (iw, ih) = (iw * k, ih * k);
                    c.image(image, rect(at.left + (side - iw) / 2.0, at.top + (side - ih) / 2.0, iw, ih), if item.enabled { 1.0 } else { 0.4 });
                }
            }
            let mut right = r.right - 14.0 * s;
            if matches!(item.kind, Kind::Submenu(_) | Kind::Later(_)) {
                let arrow = session.gfx.layout("\u{E76C}", &session.fonts.arrow, 40.0 * s, height)?;
                right -= gfx::measure(&arrow).0;
                c.text(&arrow, right, r.top, if item.enabled { colors.text_secondary } else { color });
                right -= 10.0 * s;
            } else if item.checked && !marked_left {
                let mark = session.gfx.layout("\u{E73E}", &session.fonts.arrow, 40.0 * s, height)?;
                right -= gfx::measure(&mark).0;
                c.text(&mark, right.round(), r.top, colors.accent);
                right -= 12.0 * s;
            } else if !item.hint.is_empty() {
                let hint = session.gfx.layout(&item.hint, &session.fonts.small, 300.0 * s, height)?;
                right -= gfx::measure(&hint).0;
                c.text(&hint, right.round(), r.top, colors.text_secondary);
                right -= 16.0 * s;
            }
            let left = r.left + text_left;
            let font = if item.strong { &session.fonts.strong } else { &session.fonts.text };
            let label = session.gfx.layout(&item.label, font, right - left, height)?;
            c.text(&label, left.round(), r.top, color);
        }
        Ok(())
    }
}

/// How tall a menu is when it may not be taller than `most`. One that scrolls ends in the middle of a row, so that it is
/// clear that there is more.
fn tall(rows: &[RectF], length: f32, most: f32) -> f32 {
    if length <= most {
        return length;
    }
    let last = rows.iter().rev().find(|r| (r.top + r.bottom) / 2.0 <= most);
    last.map_or(most, |r| (r.top + r.bottom) / 2.0).round()
}

/// Runs the message loop until `done`. Shared by menus and dialogs.
pub(crate) fn pump_until(done: &Cell<bool>) {
    let mut msg = MSG::default();
    unsafe {
        // Whoever opened it while a button was being released still has the mouse, and nothing else would get it.
        let _ = ReleaseCapture();
        while !done.get() && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if msg.message == WM_QUIT {
            // Meant for the main loop.
            PostQuitMessage(msg.wParam.0 as i32);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Level;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Rc::from_raw(raw));
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps the level alive while it closes itself.
        Rc::increment_strong_count(raw);
        let level = Rc::from_raw(raw);
        let Some(session) = session() else { return DefWindowProcW(hwnd, msg, w, l) };
        // One that is fading away has nothing to say in the menu that is open now.
        let Some(index) = session.level_of(hwnd) else { return DefWindowProcW(hwnd, msg, w, l) };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                if let Err(e) = level.surface.draw(|c| level.draw(c, &session)) {
                    crate::log!("menu: {e}");
                    session.done.set(true);
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_MOUSEACTIVATE if index > 0 => return LRESULT(MA_NOACTIVATE as isize),
            WM_ACTIVATE => {
                const INACTIVE: usize = 0;
                if index == 0 && w.0 & 0xFFFF == INACTIVE {
                    session.done.set(true);
                }
            }
            WM_LBUTTONDOWN if level.is_on_bar(point_from(l), session.monitor.scale) => level.take_bar(point_from(l).y as f32),
            WM_MOUSEMOVE if level.taken.get().is_some() => level.drag_bar(point_from(l).y as f32),
            WM_LBUTTONUP if level.taken.take().is_some() => {
                let _ = ReleaseCapture();
                level.on_bar.set(level.is_on_bar(point_from(l), session.monitor.scale));
                level.invalidate();
            }
            WM_CAPTURECHANGED => {
                level.taken.set(None);
                level.invalidate();
            }
            WM_MOUSEMOVE => {
                let on_bar = level.is_on_bar(point_from(l), session.monitor.scale);
                if level.on_bar.replace(on_bar) != on_bar {
                    level.invalidate();
                }
                let hit = level.hit(point_from(l)).filter(|_| !on_bar);
                if hit.is_some() && level.hover.replace(hit) != hit {
                    level.invalidate();
                    SetTimer(Some(hwnd), TIMER_REST, 130, None);
                }
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE => {
                let mut p = cursor();
                let _ = ScreenToClient(hwnd, &mut p);
                if level.on_bar.replace(false) {
                    level.invalidate();
                }
                // Moving into the submenu keeps its row highlighted.
                if level.hit(p).is_none() {
                    level.hover.set(level.opened.get());
                    level.invalidate();
                }
            }
            // Also completes press, drag and release in one gesture, as on a Mac.
            WM_LBUTTONUP | WM_RBUTTONUP => {
                let settled = session.opened_at.elapsed().as_millis() > 200;
                let on_bar = level.is_on_bar(point_from(l), session.monitor.scale);
                if let Some(row) = level.hit(point_from(l)).filter(|_| settled && !on_bar) {
                    session.choose(index, row);
                }
            }
            WM_MOUSEWHEEL => {
                // The one under the mouse, although the first one has the keyboard.
                let p = cursor();
                let under = session.levels.borrow().iter().rev().find(|l| l.is_under(p)).cloned();
                if let Some(under) = under {
                    let turns = hiword(w) as f32 / WHEEL_DELTA as f32;
                    under.scroll_to(under.goal.get() - turns * 3.0 * session.measures.row * session.monitor.scale);
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => session.on_key(VIRTUAL_KEY(w.0 as u16)),
            WM_CHAR => session.on_char(char::from_u32(w.0 as u32).unwrap_or('\0')),
            WM_TIMER if w.0 == TIMER_OUTSIDE => session.check_outside(),
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), w.0);
                session.rested(index);
            }
            MSG_IMAGE => {
                let image = ImageLoader::receive(l);
                if let (Ok(row), Ok(bitmap)) = (image.key.parse(), session.gfx.bitmap(&image.pixels)) {
                    level.images.borrow_mut().insert(row, bitmap);
                    level.invalidate();
                }
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Flyout {
        let mut menu = Flyout::new();
        menu.heading("h").item(1, 'a', "One").separator().item(2, 'b', "Two").when(false).item(3, 'c', "Three");
        menu
    }

    #[test]
    fn a_long_menu_ends_in_the_middle_of_a_row() {
        let rows: Vec<RectF> = (0..40).map(|i| rect(5.0, 5.0 + 30.0 * i as f32, 200.0, 30.0)).collect();
        assert_eq!(tall(&rows, 1210.0, 1300.0), 1210.0);
        let h = tall(&rows, 1210.0, 700.0);
        assert!(h <= 700.0 && h > 660.0 && (h - 5.0) % 30.0 == 15.0, "{h}");
    }

    #[test]
    fn arrows_skip_what_cannot_be_chosen_and_go_round() {
        let menu = sample();
        assert_eq!(menu.step(None, true), Some(1));
        assert_eq!(menu.step(Some(1), true), Some(4));
        assert_eq!(menu.step(Some(4), true), Some(1));
        assert_eq!(menu.step(Some(1), false), Some(4));
        assert_eq!(menu.step(None, false), Some(4));
        assert_eq!(Flyout::new().step(None, true), None);
    }

    #[test]
    fn separators_never_repeat_or_come_first() {
        let mut menu = Flyout::new();
        menu.separator().item(1, 'a', "One").separator().separator();
        assert_eq!(menu.items.len(), 2);
    }

    #[test]
    fn a_menu_without_contents_cannot_be_opened() {
        let mut menu = Flyout::new();
        menu.submenu('a', "Empty", Flyout::new()).submenu('b', "Full", sample());
        assert_eq!(menu.step(None, true), Some(1));
    }
}
