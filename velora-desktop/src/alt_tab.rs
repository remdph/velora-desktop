//! The application switcher behind Alt+Tab. It works like the one in macOS: one icon per application, most
//! recent first, and the choice is made by letting go of Alt. The arrow down shows the windows of one.
//!
//! The keys are ordinary hotkeys. Explorer owns them while it is the shell; without it nobody does, and unlike
//! a keyboard hook they also arrive while a program run as administrator is in front.

use crate::app;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use velora_core::tiles::tile;
use velora_core::backdrop::Monitor;
use velora_core::gfx::{self, Bitmap, Canvas, Font, Gfx, Pixels, RectF, Surface, contains, measure, rect};
use velora_core::ipc::SpacesOrder;
use velora_core::process;
use velora_core::log;
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::shell::images::app_icon;
use velora_core::thumbnail::Thumbnail;
use velora_core::tasks::{Identifier, Identity, app_windows, bring_forward, focus, is_minimized, take_foreground};
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Switcher");

const TIMER_SHOW: usize = 1;
const TIMER_WATCH: usize = 2;

/// A quick Alt+Tab goes straight to the previous application, without a panel flashing by.
const SHOW_AFTER: u32 = 110;

/// The key above Tab, held this long, shows the windows to choose from. A tap goes to the next one.
const HELD: Duration = Duration::from_millis(380);

/// Hotkeys, as given to `RegisterHotKey`. The last two only exist while the panel is open.
const NEXT: i32 = 20;
const PREVIOUS: i32 = 21;
const NEXT_WINDOW: i32 = 22;
const PREVIOUS_WINDOW: i32 = 23;
const CANCEL: i32 = 24;
const CANCEL_SHIFT: i32 = 25;
/// The same with the Windows key: Cmd on an Apple keyboard, when a window of administrator is in front and the
/// keyboard layer cannot turn it into Alt.
const WITH_WINDOWS: i32 = 10;

/// An application with windows, most recently used first.
#[derive(Clone)]
struct Entry {
    identity: Identity,
    name: String,
    icon: String,
    windows: Vec<HWND>,
}

struct IconRequest {
    source: String,
    exe: String,
    window: isize,
    size: u32,
}

struct LoadedIcon {
    source: String,
    size: u32,
    pixels: Pixels,
}

pub struct AltTab {
    owner: HWND,
    names: RefCell<Identifier>,
    /// Windows by how recently they were used.
    recent: RefCell<Vec<isize>>,
    icons: RefCell<HashMap<String, Bitmap>>,
    requested: RefCell<HashSet<String>>,
    icon_size: Cell<u32>,
    loader: Sender<IconRequest>,
    session: RefCell<Option<Rc<Session>>>,
    /// The last one, while it fades.
    leaving: RefCell<Option<Rc<Session>>>,
    started: Cell<bool>,
    /// The key above Tab in the layout in use, whatever it types: it goes through the windows of one application.
    above_tab: Cell<u16>,
    /// The modifier of this session is the Windows key and not Alt.
    windows_key: Cell<bool>,
    /// When that key was pressed, until it is released. Windows repeats the hotkey meanwhile.
    holding: Cell<Option<Instant>>,
    /// Windows in the order they were first seen, which does not change with use, to go through all of them.
    order: RefCell<Vec<isize>>,
}

/// How a session ends.
#[derive(Clone, Copy, PartialEq)]
enum End {
    /// Goes to what is selected.
    Accept,
    /// Goes back to where the user was.
    Cancel,
    /// Another window took the keyboard; leaves it there.
    Yield,
}

impl AltTab {
    /// Icons arrive at `owner` as `message`, for [`AltTab::set_icon`].
    pub fn new(owner: HWND, message: u32) -> Self {
        let (loader, requests) = channel::<IconRequest>();
        let target = owner.0 as isize;
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let Ok(wic) = gfx::wic_factory() else { return };
            for r in requests {
                match app_icon(&wic, &r.source, &r.exe, HWND(r.window as *mut _), r.size) {
                    Ok(pixels) => unsafe {
                        let raw = Box::into_raw(Box::new(LoadedIcon { source: r.source, size: r.size, pixels }));
                        let hwnd = Some(HWND(target as *mut _));
                        if PostMessageW(hwnd, message, WPARAM(0), LPARAM(raw as isize)).is_err() {
                            drop(Box::from_raw(raw));
                        }
                    },
                    Err(e) => log!("switcher icon for {}: {e}", r.source),
                }
            }
        });
        Self {
            owner,
            names: RefCell::default(),
            recent: RefCell::default(),
            icons: RefCell::default(),
            requested: RefCell::default(),
            icon_size: Cell::default(),
            loader,
            session: RefCell::default(),
            leaving: RefCell::default(),
            started: Cell::default(),
            above_tab: Cell::default(),
            windows_key: Cell::default(),
            holding: Cell::default(),
            order: RefCell::default(),
        }
    }

    pub fn start(&self) {
        self.register_both(NEXT, HOT_KEY_MODIFIERS(0), VK_TAB);
        self.register_both(PREVIOUS, MOD_SHIFT, VK_TAB);
        self.started.set(true);
        self.above_tab.set(0);
        self.follow_layout(0);
    }

    /// The key above Tab has another code in each layout. 0 stands for that of this program.
    pub fn follow_layout(&self, layout: isize) {
        const ABOVE_TAB: u32 = 0x29;
        if !self.started.get() {
            return;
        }
        let layout = if layout == 0 { unsafe { GetKeyboardLayout(0) } } else { HKL(layout as *mut _) };
        let key = unsafe { MapVirtualKeyExW(ABOVE_TAB, MAPVK_VSC_TO_VK, Some(layout)) } as u16;
        if key == 0 || self.above_tab.replace(key) == key {
            return;
        }
        self.unregister(&[NEXT_WINDOW, PREVIOUS_WINDOW, NEXT_WINDOW + WITH_WINDOWS, PREVIOUS_WINDOW + WITH_WINDOWS]);
        self.register_both(NEXT_WINDOW, HOT_KEY_MODIFIERS(0), VIRTUAL_KEY(key));
        self.register_both(PREVIOUS_WINDOW, MOD_SHIFT, VIRTUAL_KEY(key));
    }

    pub fn stop(&self) {
        self.finish(End::Yield);
        self.started.set(false);
        for id in [NEXT, PREVIOUS, NEXT_WINDOW, PREVIOUS_WINDOW] {
            self.unregister(&[id, id + WITH_WINDOWS]);
        }
    }

    /// With Alt, and with the Windows key.
    fn register_both(&self, id: i32, more: HOT_KEY_MODIFIERS, key: VIRTUAL_KEY) {
        self.register(id, MOD_ALT | more, key);
        self.register(id + WITH_WINDOWS, MOD_WIN | more, key);
    }

    /// Whether the modifier that keeps the switcher open is still down.
    fn is_held(&self) -> bool {
        let down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0 as i32) } < 0;
        if self.windows_key.get() { down(VK_LWIN) || down(VK_RWIN) } else { down(VK_MENU) }
    }

    fn register(&self, id: i32, modifiers: HOT_KEY_MODIFIERS, key: VIRTUAL_KEY) {
        if let Err(e) = unsafe { RegisterHotKey(Some(self.owner), id, modifiers, key.0 as u32) } {
            log!("switcher hotkey {id}: {e}");
        }
    }

    fn unregister(&self, ids: &[i32]) {
        for id in ids {
            let _ = unsafe { UnregisterHotKey(Some(self.owner), *id) };
        }
    }

    /// Notes that a window was used, and gets its icon ready.
    pub fn touch(&self, hwnd: HWND, scene: &app::Scene) {
        let root = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
        let mut recent = self.recent.borrow_mut();
        for used in [root, hwnd] {
            let key = used.0 as isize;
            recent.retain(|h| *h != key);
            recent.insert(0, key);
        }
        drop(recent);
        let mut names = self.names.borrow_mut();
        let identity = names.identify(root);
        let (_, launch) = names.describe(&identity, root);
        self.request_icon(&identity.icon_source(&launch), &identity.exe, root, scene);
    }

    /// The bitmaps belong to a graphics device that is gone.
    pub fn forget_icons(&self) {
        self.finish(End::Cancel);
        self.icons.borrow_mut().clear();
        self.requested.borrow_mut().clear();
    }

    fn request_icon(&self, source: &str, exe: &str, window: HWND, scene: &app::Scene) {
        let scale = scene.monitors.iter().map(|m| m.scale).fold(1.0, f32::max);
        let size = (scene.theme.switcher.icon_size * scale).round().min(256.0) as u32;
        if self.icon_size.replace(size) != size {
            self.icons.borrow_mut().clear();
            self.requested.borrow_mut().clear();
        }
        if self.requested.borrow_mut().insert(source.to_owned()) {
            let (source, exe) = (source.to_owned(), exe.to_owned());
            let _ = self.loader.send(IconRequest { source, exe, window: window.0 as isize, size });
        }
    }

    /// # Safety
    /// `l` must come from the message given to [`AltTab::new`], used only once.
    pub unsafe fn set_icon(&self, l: LPARAM, gfx: &Gfx) {
        let icon = *unsafe { Box::from_raw(l.0 as *mut LoadedIcon) };
        if icon.size != self.icon_size.get() {
            return;
        }
        if let Ok(bitmap) = gfx.bitmap(&icon.pixels) {
            self.icons.borrow_mut().insert(icon.source, bitmap);
            if let Some(session) = self.session() {
                session.invalidate();
            }
        }
    }

    fn session(&self) -> Option<Rc<Session>> {
        self.session.borrow().clone()
    }

    /// Applications with windows, by how recently they were used.
    fn entries(&self, scene: &app::Scene) -> Vec<Entry> {
        let open = app_windows();
        self.recent.borrow_mut().retain(|h| unsafe { IsWindow(Some(HWND(*h as *mut _))) }.as_bool());
        let mut names = self.names.borrow_mut();
        names.forget_closed(&open);
        let mut entries: Vec<Entry> = Vec::new();
        for hwnd in by_use(&open, &self.recent.borrow()) {
            let identity = names.identify(hwnd);
            if let Some(entry) = entries.iter_mut().find(|e| e.identity.owns(&identity)) {
                entry.windows.push(hwnd);
                continue;
            }
            let (name, launch) = names.describe(&identity, hwnd);
            let icon = identity.icon_source(&launch);
            self.request_icon(&icon, &identity.exe, hwnd, scene);
            entries.push(Entry { identity, name, icon, windows: vec![hwnd] });
        }
        entries
    }

    /// Handles a hotkey. Returns whether it was one of ours.
    pub fn on_hotkey(&self, id: i32, scene: &Rc<app::Scene>) -> bool {
        let with_windows = (NEXT + WITH_WINDOWS..=PREVIOUS_WINDOW + WITH_WINDOWS).contains(&id);
        // On a Windows keyboard those keys show everything that is open. In front of a window of administrator they may be
        // Cmd+Tab on one of Apple, which nobody has translated.
        let of_windows = || scene.config.keyboard.shortcuts != "macos" && !is_out_of_reach(unsafe { GetForegroundWindow() });
        if with_windows && id == NEXT + WITH_WINDOWS && self.session().is_none() && of_windows() && process::ask_spaces(SpacesOrder::Overview) {
            return true;
        }
        let id = if with_windows { id - WITH_WINDOWS } else { id };
        if (NEXT..=PREVIOUS_WINDOW).contains(&id) && self.session().is_none() {
            self.windows_key.set(with_windows);
        }
        match id {
            NEXT_WINDOW | PREVIOUS_WINDOW if self.holding.get().is_some() => {}
            NEXT_WINDOW | PREVIOUS_WINDOW if self.session().is_none() => {
                self.press_window_key();
                self.next_window(id == NEXT_WINDOW);
            }
            NEXT | PREVIOUS | NEXT_WINDOW | PREVIOUS_WINDOW => {
                if matches!(id, NEXT_WINDOW | PREVIOUS_WINDOW) {
                    self.press_window_key();
                }
                let (forward, windows) = (id == NEXT || id == NEXT_WINDOW, id == NEXT_WINDOW || id == PREVIOUS_WINDOW);
                match self.session() {
                    // As on a Mac, the key above Tab walks backwards through the applications.
                    Some(s) if windows && s.window.get().is_none() => s.step(false),
                    Some(s) => s.step(forward),
                    None => {
                        if let Err(e) = self.open(scene, forward, false) {
                            log!("switcher: {e}");
                            self.finish(End::Cancel);
                        }
                    }
                }
            }
            CANCEL | CANCEL_SHIFT => self.finish(End::Cancel),
            _ => return false,
        }
        true
    }

    fn press_window_key(&self) {
        self.holding.set(Some(Instant::now()));
        unsafe { SetTimer(Some(self.owner), app::TIMER_WINDOW_KEY, 15, None) };
    }

    /// Looks at the key above Tab while it is down.
    pub fn watch_window_key(&self, scene: &Rc<app::Scene>) {
        let down = |key: u16| unsafe { GetAsyncKeyState(key as i32) } < 0;
        let Some(since) = self.holding.get().filter(|_| down(self.above_tab.get())) else {
            self.holding.set(None);
            let _ = unsafe { KillTimer(Some(self.owner), app::TIMER_WINDOW_KEY) };
            return;
        };
        if since.elapsed() >= HELD
            && self.session().is_none()
            && self.is_held()
            && let Err(e) = self.open(scene, true, true)
        {
            log!("switcher: {e}");
            self.finish(End::Cancel);
        }
    }

    /// Goes straight to another window of the application in front.
    fn next_window(&self, forward: bool) {
        let front = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
        let open = app_windows();
        if !open.contains(&front) {
            return;
        }
        let mine: Vec<HWND> = {
            let mut names = self.names.borrow_mut();
            let own = names.identify(front);
            open.iter().copied().filter(|h| own.owns(&names.identify(*h))).collect()
        };
        // Those put away stay so, unless there is nowhere else to go.
        let shown: Vec<HWND> = mine.iter().copied().filter(|h| !is_minimized(*h)).collect();
        let list = if shown.len() > 1 { shown } else { mine };
        let next = {
            let mut order = self.order.borrow_mut();
            order.retain(|h| open.iter().any(|o| o.0 as isize == *h));
            // Bottom to top: what was opened earlier usually comes first.
            for hwnd in open.iter().rev().map(|h| h.0 as isize) {
                if !order.contains(&hwnd) {
                    order.push(hwnd);
                }
            }
            let ring: Vec<isize> = order.iter().copied().filter(|h| list.iter().any(|l| l.0 as isize == *h)).collect();
            after(&ring, front.0 as isize, forward)
        };
        if let Some(next) = next {
            // The release of the modifier must not open a menu in the new window.
            velora_keyboard::mask();
            focus(HWND(next as *mut _));
        }
    }

    /// `held`: shows the windows of the application in front, beginning with that one.
    fn open(&self, scene: &Rc<app::Scene>, forward: bool, held: bool) -> Result<()> {
        let before = unsafe { GetForegroundWindow() };
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let m = scene.monitors.first().map_or(RECT::default(), |m| m.rect);
        let area = RECT { right: m.left + 1, bottom: m.top + 1, ..m };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, "Velora", ex, WS_POPUP, area, None)?;
        // It takes the keyboard before anything else, to notice Alt being released however quick the tap is,
        // but is only seen a little later.
        cloak(hwnd, true);
        let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
        take_foreground(hwnd);

        let entries = self.entries(scene);
        if entries.is_empty() {
            unsafe {
                let _ = SetForegroundWindow(before);
                return DestroyWindow(hwnd);
            }
        }
        let root = unsafe { GetAncestor(before, GA_ROOTOWNER) };
        // With the desktop in front, the first application is already somewhere to go.
        let inside = entries[0].windows.iter().any(|h| *h == root || *h == before);
        let monitor = monitor_of(scene, if inside { before } else { HWND::default() });
        let session = Rc::new(Session {
            hwnd,
            before,
            scene: scene.clone(),
            monitor,
            selected: Cell::new(first(entries.len(), inside && !held, forward || held)),
            window: Cell::default(),
            entries: RefCell::new(entries),
            view: OnceCell::new(),
            layout: RefCell::default(),
            thumbnails: RefCell::default(),
            pointer: Cell::new(cursor()),
            pressed: Cell::new(Instant::now()),
            stepped: Cell::new(Instant::now()),
            ticks: Cell::default(),
        });
        if held {
            session.window.set(Some(0));
        }
        self.session.replace(Some(session));
        self.register(CANCEL, MOD_ALT, VK_ESCAPE);
        self.register(CANCEL_SHIFT, MOD_ALT | MOD_SHIFT, VK_ESCAPE);
        unsafe {
            SetTimer(Some(hwnd), TIMER_SHOW, if held { 1 } else { SHOW_AFTER }, None);
            SetTimer(Some(hwnd), TIMER_WATCH, 15, None);
        }
        Ok(())
    }

    fn finish(&self, end: End) {
        // Taken out first: everything below sends messages that would end it again.
        let Some(session) = self.session.take() else { return };
        self.unregister(&[CANCEL, CANCEL_SHIFT]);
        let target = if end == End::Accept { session.target() } else { Vec::new() };
        // While the panel still has the keyboard, Windows lets it hand it over.
        if let Some(&first) = target.first() {
            bring_forward(&target);
            let mut recent = self.recent.borrow_mut();
            recent.retain(|h| *h != first.0 as isize);
            recent.insert(0, first.0 as isize);
        } else if end != End::Yield && !session.before.is_invalid() {
            let _ = unsafe { SetForegroundWindow(session.before) };
        }
        // It goes on being seen while it fades.
        let hwnd = session.hwnd;
        self.leaving.replace(Some(session));
        velora_core::fade::vanish(hwnd);
    }

    /// Drops what was closed meanwhile, for instance with Q.
    fn prune(&self, session: &Session) {
        let gone = |h: &HWND| !unsafe { IsWindowVisible(*h) }.as_bool();
        if !session.entries.borrow().iter().flat_map(|e| &e.windows).any(gone) {
            return;
        }
        let mut entries = session.entries.borrow_mut();
        entries.iter_mut().for_each(|e| e.windows.retain(|h| !gone(h)));
        let before = entries[..session.selected.get()].iter().filter(|e| e.windows.is_empty()).count();
        entries.retain(|e| !e.windows.is_empty());
        if entries.is_empty() {
            drop(entries);
            return self.finish(End::Cancel);
        }
        session.selected.set((session.selected.get() - before).min(entries.len() - 1));
        let windows = entries[session.selected.get()].windows.len();
        session.window.set(session.window.get().map(|w| w.min(windows - 1)));
        drop(entries);
        session.arrange();
    }
}

/// Orders the open windows by use; the ones never seen in use keep their order, after the rest.
fn by_use(open: &[HWND], recent: &[isize]) -> Vec<HWND> {
    let mut out = open.to_vec();
    out.sort_by_key(|h| recent.iter().position(|r| *r == h.0 as isize).unwrap_or(usize::MAX));
    out
}

/// The one that follows in a ring. `None` when there is no other.
fn after(ring: &[isize], now: isize, forward: bool) -> Option<isize> {
    let at = ring.iter().position(|h| *h == now)?;
    let step = if forward { 1 } else { ring.len() - 1 };
    Some(ring[(at + step) % ring.len()]).filter(|h| *h != now)
}

/// What is selected at first among `count`. `inside`: the user is already in the first one.
fn first(count: usize, inside: bool, forward: bool) -> usize {
    match (forward, inside) {
        (true, true) => 1 % count,
        (true, false) => 0,
        (false, _) => count - 1,
    }
}

fn monitor_of(scene: &app::Scene, hwnd: HWND) -> Monitor {
    let p = if hwnd.is_invalid() {
        cursor()
    } else {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut r) };
        POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }
    };
    let holds = |m: &&Monitor| (m.rect.left..m.rect.right).contains(&p.x) && (m.rect.top..m.rect.bottom).contains(&p.y);
    let primary = || scene.monitors.iter().find(|m| m.primary).or(scene.monitors.first());
    *scene.monitors.iter().find(holds).or_else(primary).expect("there is always a monitor")
}

fn cloak(hwnd: HWND, on: bool) {
    let on = BOOL::from(on);
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&raw const on).cast(), size_of::<BOOL>() as u32) };
}

/// What it takes to paint, created once the panel is really going to be seen.
struct View {
    surface: Surface,
    material: Material,
    applied: Applied,
    label: Font,
    small: Font,
}

#[derive(Default)]
struct Layout {
    size: (f32, f32),
    /// Whole cell of each application.
    cells: Vec<RectF>,
    icon: f32,
    /// Top of the name under the icons.
    label: f32,
    /// Cell and picture of each window, while they are shown.
    windows: Vec<(RectF, RectF)>,
}

struct Session {
    hwnd: HWND,
    /// Window the user was in.
    before: HWND,
    scene: Rc<app::Scene>,
    monitor: Monitor,
    entries: RefCell<Vec<Entry>>,
    selected: Cell<usize>,
    /// Selected window of that application, while its windows are shown.
    window: Cell<Option<usize>>,
    view: OnceCell<View>,
    layout: RefCell<Layout>,
    thumbnails: RefCell<Vec<Option<Thumbnail>>>,
    /// Where the pointer was; until it moves it does not select anything.
    pointer: Cell<POINT>,
    /// When the hotkey last arrived, and when it last moved the selection.
    pressed: Cell<Instant>,
    stepped: Cell<Instant>,
    ticks: Cell<u32>,
}

/// Size of the cells and icons that fit in `room`, made smaller when there are many applications.
fn fit(count: usize, icon: f32, spacing: f32, room: f32) -> (f32, f32) {
    let cell = icon + spacing;
    let fitting = (room / count as f32).min(cell);
    (fitting.floor(), (icon * fitting / cell).floor())
}

impl Session {
    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Windows to bring forward, the one to focus first.
    fn target(&self) -> Vec<HWND> {
        let entries = self.entries.borrow();
        let Some(entry) = entries.get(self.selected.get()) else { return Vec::new() };
        if let Some(window) = self.window.get() {
            return entry.windows.get(window).copied().into_iter().collect();
        }
        if self.scene.config.system.alt_tab_all_windows {
            return entry.windows.clone();
        }
        entry.windows.iter().find(|h| !is_minimized(**h)).or(entry.windows.first()).copied().into_iter().collect()
    }

    fn step(&self, forward: bool) {
        // Holding the key repeats much faster than anyone taps it. It then walks at a readable pace and stops
        // at the end, as on a Mac.
        let held = self.pressed.replace(Instant::now()).elapsed() < Duration::from_millis(55);
        if held && (self.stepped.get().elapsed() < Duration::from_millis(90) || self.at_end(forward)) {
            return;
        }
        self.stepped.set(Instant::now());
        self.walk(forward);
    }

    fn at_end(&self, forward: bool) -> bool {
        let entries = self.entries.borrow();
        let (at, count) = match self.window.get() {
            Some(window) => (window, entries[self.selected.get()].windows.len()),
            None => (self.selected.get(), entries.len()),
        };
        at == if forward { count - 1 } else { 0 }
    }

    fn walk(&self, forward: bool) {
        let entries = self.entries.borrow();
        let turn = |at: usize, count: usize| (at + if forward { 1 } else { count - 1 }) % count;
        match self.window.get() {
            Some(window) => {
                self.window.set(Some(turn(window, entries[self.selected.get()].windows.len())));
            }
            None => self.selected.set(turn(self.selected.get(), entries.len())),
        }
        self.invalidate();
    }

    /// Shows or hides the windows of the selected application.
    fn show_windows(&self, on: bool) {
        if self.window.get().is_some() != on {
            self.window.set(on.then_some(0));
            self.arrange();
        }
    }

    fn select(&self, spot: Spot) {
        match spot {
            Spot::App(i) if self.selected.get() != i || self.window.get().is_some() => {
                // Moving over another application leaves the windows of the first one.
                let had_windows = self.window.replace(None).is_some();
                self.selected.set(i);
                if had_windows { self.arrange() } else { self.invalidate() }
            }
            Spot::Window(i) if self.window.get() != Some(i) => {
                self.window.set(Some(i));
                self.invalidate();
            }
            _ => {}
        }
    }

    fn hit(&self, p: POINT) -> Option<Spot> {
        let layout = self.layout.borrow();
        let (x, y) = (p.x as f32, p.y as f32);
        let window = layout.windows.iter().position(|(cell, _)| contains(cell, x, y)).map(Spot::Window);
        window.or_else(|| layout.cells.iter().position(|c| contains(c, x, y)).map(Spot::App))
    }

    /// Creates what is needed to paint, and uncovers the window.
    fn show(&self) -> Result<()> {
        let (theme, s) = (&self.scene.theme, self.monitor.scale);
        let look = &theme.switcher;
        let material = Material::new(self.hwnd);
        let applied = material.apply(theme, &look.material, Shape::Floating(look.radius), s);
        let gfx = &self.scene.gfx;
        let view = View {
            surface: Surface::new(gfx, self.hwnd, 1, 1, true)?,
            material,
            applied,
            label: gfx.font(&theme.fonts.text, look.font_size * s, gfx::SEMIBOLD)?,
            small: gfx.font(&theme.fonts.text, (look.font_size - 2.0).max(8.0) * s, gfx::REGULAR)?,
        };
        let _ = self.view.set(view);
        self.arrange();
        self.paint()?;
        cloak(self.hwnd, false);
        Ok(())
    }

    /// Lays out the panel and gives the window its size, centred on the monitor.
    fn arrange(&self) {
        let Some(view) = self.view.get() else { return };
        let (look, s) = (&self.scene.theme.switcher, self.monitor.scale);
        let (wide, tall) = (width(&self.monitor.rect) as f32, height(&self.monitor.rect) as f32);
        let padding = (look.padding * s).round();
        let room = wide * 0.92 - 2.0 * padding;
        let entries = self.entries.borrow();
        let entry = &entries[self.selected.get()];
        let (cell, icon) = fit(entries.len(), look.icon_size * s, look.spacing * s, room);

        let mut thumbnails = self.thumbnails.borrow_mut();
        thumbnails.clear();
        let (mut tiles, mut below) = (Vec::new(), (0.0, 0.0));
        let title = (26.0 * s).round();
        let edge = (8.0 * s).round();
        if self.window.get().is_some() {
            thumbnails.extend(entry.windows.iter().map(|h| Thumbnail::new(self.hwnd, *h)));
            let shapes: Vec<f32> = thumbnails.iter().map(|t| t.as_ref().and_then(Thumbnail::aspect).unwrap_or(1.6)).collect();
            let gap = 2.0 * edge + (6.0 * s).round();
            (tiles, below) = tile(&shapes, look.window_height * s, room - 2.0 * edge, tall * 0.6, gap, title);
        }

        let name = (look.font_size * 1.5 * s).round();
        let row = cell * entries.len() as f32;
        let inner = row.max(below.0 + 2.0 * edge).max(180.0 * s).round();
        let mut size = (inner + 2.0 * padding, padding + cell + (4.0 * s).round() + name + (padding * 0.8).round());
        let left = ((size.0 - row) / 2.0).round();
        let mut layout = Layout {
            cells: (0..entries.len()).map(|i| rect(left + i as f32 * cell, padding, cell, cell)).collect(),
            icon,
            label: padding + cell + (4.0 * s).round(),
            ..Default::default()
        };
        if !tiles.is_empty() {
            let (x, y) = (((size.0 - below.0) / 2.0).round(), size.1 + edge);
            for (tile, thumbnail) in tiles.iter().zip(thumbnails.iter()) {
                let picture = RectF { left: tile.left + x, top: tile.top + y, right: tile.right + x, bottom: tile.bottom + y };
                let cell = RectF {
                    left: picture.left - edge,
                    top: picture.top - title - edge / 2.0,
                    right: picture.right + edge,
                    bottom: picture.bottom + edge,
                };
                if let Some(t) = thumbnail {
                    t.place(picture);
                }
                layout.windows.push((cell, picture));
            }
            size.1 = y + below.1 + edge + padding;
        }
        layout.size = size;
        self.layout.replace(layout);
        drop(entries);

        let m = self.monitor.rect;
        let (w, h) = (size.0 as i32, size.1 as i32);
        if let Err(e) = view.surface.resize(w as u32, h as u32) {
            log!("switcher: {e}");
        }
        view.material.resize(size.0, size.1);
        let (x, y) = ((m.left + m.right - w) / 2, (m.top + m.bottom - h) / 2);
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
        self.invalidate();
    }

    fn paint(&self) -> Result<()> {
        let Some(view) = self.view.get() else { return Ok(()) };
        view.surface.draw(|c| self.draw(c, view))
    }

    fn draw(&self, c: &Canvas, view: &View) -> Result<()> {
        let (t, s) = (&self.scene.theme, self.monitor.scale);
        let (look, gfx) = (&t.switcher, &self.scene.gfx);
        let layout = self.layout.borrow();
        let entries = self.entries.borrow();
        view.applied.draw(c, layout.size.0, layout.size.1);
        let inner = (look.radius * 0.75).max(2.0) * s;
        let mark = |r: RectF, framed: bool| {
            c.fill_round(r, inner, look.highlight);
            if framed {
                c.stroke_round(r, inner, (2.0 * s).round(), look.border);
            }
        };

        let app = &app::app().alt_tab;
        let icons = app.icons.borrow();
        for (i, (entry, cell)) in entries.iter().zip(&layout.cells).enumerate() {
            if i == self.selected.get() {
                let i = (3.0 * s).round();
                let r = RectF { left: cell.left + i, top: cell.top + i, right: cell.right - i, bottom: cell.bottom - i };
                mark(r, self.window.get().is_none());
            }
            if let Some(icon) = icons.get(&entry.icon) {
                let edge = ((cell.right - cell.left - layout.icon) / 2.0).round();
                c.image(icon, rect(cell.left + edge, cell.top + edge, layout.icon, layout.icon), 1.0);
            }
        }

        let (Some(entry), Some(cell)) = (entries.get(self.selected.get()), layout.cells.get(self.selected.get())) else {
            return Ok(());
        };
        let padding = (look.padding * s).round();
        let tall = (look.font_size * 1.5 * s).round();
        let name = gfx.layout(&entry.name, &view.label, layout.size.0 - 2.0 * padding, tall)?;
        let w = measure(&name).0;
        // Under its icon, unless that would leave the panel.
        let x = ((cell.left + cell.right - w) / 2.0).clamp(padding, (layout.size.0 - padding - w).max(padding));
        c.text(&name, x.round(), layout.label, t.colors.text);

        for (i, ((cell, picture), hwnd)) in layout.windows.iter().zip(&entry.windows).enumerate() {
            if self.window.get() == Some(i) {
                mark(*cell, true);
            }
            let title = window_text(*hwnd);
            let top = cell.top + (4.0 * s).round();
            let text = gfx.layout(&title, &view.small, picture.right - picture.left, picture.top - top)?;
            c.text(&text, picture.left, top, t.colors.text);
            // Seen when Windows has no picture of it.
            c.fill(*picture, t.colors.hover);
            if let Some(icon) = icons.get(&entry.icon) {
                let side = ((picture.bottom - picture.top) * 0.4).min(48.0 * s).round();
                let (x, y) = ((picture.left + picture.right - side) / 2.0, (picture.top + picture.bottom - side) / 2.0);
                c.image(icon, rect(x.round(), y.round(), side, side), 1.0);
            }
        }
        Ok(())
    }

    /// Asks the selected application to close, which lets it save first.
    fn quit(&self) {
        let entries = self.entries.borrow();
        let windows = &entries[self.selected.get()].windows;
        let chosen = self.window.get().map_or(&windows[..], |i| &windows[i..=i]);
        for hwnd in chosen {
            let _ = unsafe { PostMessageW(Some(*hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
        }
    }

    fn hide(&self) {
        for hwnd in &self.entries.borrow()[self.selected.get()].windows {
            let _ = unsafe { ShowWindowAsync(*hwnd, SW_MINIMIZE) };
        }
    }

    fn on_key(&self, key: VIRTUAL_KEY) {
        match key {
            VK_RIGHT => self.walk(true),
            VK_LEFT => self.walk(false),
            VK_DOWN => self.show_windows(true),
            VK_UP => self.show_windows(false),
            VK_HOME | VK_END => {
                let last = key == VK_END;
                let entries = self.entries.borrow();
                let end = |count: usize| if last { count - 1 } else { 0 };
                match self.window.get() {
                    Some(_) => self.window.set(Some(end(entries[self.selected.get()].windows.len()))),
                    None => self.selected.set(end(entries.len())),
                }
                self.invalidate();
            }
            VK_RETURN | VK_SPACE => app::app().alt_tab.finish(End::Accept),
            VK_ESCAPE => app::app().alt_tab.finish(End::Cancel),
            VK_Q | VK_DELETE => self.quit(),
            VK_H => self.hide(),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Spot {
    App(usize),
    Window(usize),
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let app = app::app();
    let switcher = &app.alt_tab;
    if msg == WM_NCDESTROY {
        let gone = switcher.leaving.borrow().as_ref().is_some_and(|s| s.hwnd == hwnd);
        let _gone = gone.then(|| switcher.leaving.take());
    }
    let Some(session) = switcher.session().filter(|s| s.hwnd == hwnd) else {
        return unsafe { DefWindowProcW(hwnd, msg, w, l) };
    };
    unsafe {
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                if let Err(e) = session.paint() {
                    log!("switcher: {e}");
                    app.device_lost();
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_ACTIVATE => {
                const INACTIVE: usize = 0;
                if w.0 & 0xFFFF == INACTIVE {
                    switcher.finish(End::Yield);
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => session.on_key(VIRTUAL_KEY(w.0 as u16)),
            WM_KEYUP | WM_SYSKEYUP => {
                let key = VIRTUAL_KEY(w.0 as u16);
                if if switcher.windows_key.get() { key == VK_LWIN || key == VK_RWIN } else { key == VK_MENU } {
                    switcher.finish(End::Accept);
                }
            }
            // Windows would beep, or open a window menu nobody can see.
            WM_CHAR | WM_SYSCHAR | WM_SYSCOMMAND | WM_CLOSE => {}
            WM_MOUSEMOVE => {
                let p = cursor();
                if session.pointer.replace(p) != p
                    && let Some(spot) = session.hit(point_from(l))
                {
                    session.select(spot);
                }
            }
            WM_LBUTTONUP => {
                if let Some(spot) = session.hit(point_from(l)) {
                    session.select(spot);
                    switcher.finish(End::Accept);
                }
            }
            WM_TIMER if w.0 == TIMER_SHOW => {
                let _ = KillTimer(Some(hwnd), TIMER_SHOW);
                if let Err(e) = session.show() {
                    log!("switcher: {e}");
                }
            }
            WM_TIMER => {
                // The release goes elsewhere if this window did not get the keyboard, or not in time.
                if !switcher.is_held() {
                    switcher.finish(End::Accept);
                } else if session.ticks.replace(session.ticks.get() + 1) % 10 == 9 {
                    switcher.prune(&session);
                }
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(n: isize) -> HWND {
        HWND(n as *mut _)
    }

    #[test]
    fn windows_go_by_use_and_then_by_depth() {
        let open = [window(1), window(2), window(3), window(4)];
        let order: Vec<isize> = by_use(&open, &[3, 9, 1]).iter().map(|h| h.0 as isize).collect();
        assert_eq!(order, [3, 1, 2, 4]);
    }

    #[test]
    fn taps_go_through_every_window_and_not_only_the_last_two() {
        let ring = [10, 20, 30, 40];
        let mut at = 20;
        let seen: Vec<isize> = (0..4).map(|_| { at = after(&ring, at, true).unwrap(); at }).collect();
        assert_eq!(seen, [30, 40, 10, 20]);
        assert_eq!(after(&ring, 10, false), Some(40));
        assert_eq!((after(&[10], 10, true), after(&ring, 99, true)), (None, None));
    }

    #[test]
    fn starts_at_the_previous_application() {
        assert_eq!(first(5, true, true), 1);
        assert_eq!(first(5, true, false), 4);
        // From the desktop, the last application used is one step away.
        assert_eq!(first(5, false, true), 0);
        assert_eq!(first(1, true, true), 0);
    }

    #[test]
    fn icons_shrink_only_when_they_do_not_fit() {
        assert_eq!(fit(4, 72.0, 24.0, 1000.0), (96.0, 72.0));
        let (cell, icon) = fit(20, 72.0, 24.0, 960.0);
        assert_eq!((cell, icon), (48.0, 36.0));
    }

    #[test]
    fn windows_never_leave_the_room_given() {
        for count in [1, 2, 5, 12, 40] {
            let shapes = vec![1.78; count];
            let (tiles, (w, h)) = tile(&shapes, 150.0, 1200.0, 500.0, 20.0, 26.0);
            assert_eq!(tiles.len(), count);
            assert!(w <= 1200.0 && h <= 500.0, "{count}: {w} x {h}");
            assert!(tiles.iter().all(|t| t.left >= 0.0 && t.right <= w && t.bottom <= h));
        }
        // An extreme shape is held back instead of taking the whole row.
        let (tiles, _) = tile(&[12.0], 150.0, 1200.0, 500.0, 20.0, 26.0);
        assert!(tiles[0].right - tiles[0].left <= 360.0);
    }
}
