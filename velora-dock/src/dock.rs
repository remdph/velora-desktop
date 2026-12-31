//! The dock window: layout, animation, painting and input.

use crate::apps::{App, Apps};
use crate::drop::DropTarget;
use crate::peek::Peek;
use crate::stack::Stack;
use crate::icons::{Loaded, Loader, RECYCLE_BIN, RECYCLE_ID, Request};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};
use velora_core::anim::{Glide, Spring};
use velora_core::backdrop::{Monitor, monitors};
use velora_core::gfx::{self, Bitmap, Canvas, Gfx, Pixels, RectF, Surface, rect};
use velora_core::i18n::tr;
use velora_core::ipc::{self, Command, Room};
use velora_core::tasks::{app_windows, bring_forward, focus, is_covered, is_filled, is_minimized};
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::config::{self, Config, DockOptions};
use velora_core::menu::{self, Menu};
use velora_core::theme::{self, Theme};
use velora_core::win::*;
use velora_core::{fade, log, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::Ole::{IDropTarget, RegisterDragDrop, RevokeDragDrop};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::SHEmptyRecycleBinW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, PWSTR, Result, w};

const MSG_ICON: u32 = WM_APP + 1;
const TIMER_REFRESH: usize = 1;
const TIMER_WATCH: usize = 2;
const TIMER_TOOLTIP: usize = 3;
const TIMER_REBUILD: usize = 4;
const TIMER_HIDE: usize = 5;
/// Looks at whether the mouse is still where the windows of an icon are shown.
const TIMER_PEEKING: usize = 6;
/// Looks at what Windows says that has changed.
const TIMER_FOLLOW: usize = 7;
/// Looks at which monitor the pointer is on.
const TIMER_POINTER: usize = 8;

/// How long the pointer has to be on another monitor. It may be only passing by.
const PASSING: Duration = Duration::from_millis(110);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    App(u32),
    Folder(u32),
    RecycleBin,
    Background,
}

/// Animated values of one icon.
#[derive(Clone, Copy)]
struct Motion {
    /// Left edge, relative to the monitor so that resizing the dock does not move icons.
    x: f32,
    scale: f32,
    indicator: f32,
    highlight: f32,
    moves: [Spring; 4],
}

/// More windows than these look the same.
const MOST_PARTS: usize = 5;
/// Between two parts of an indicator, and the least each one takes.
const PART_GAP: f32 = 2.5;
const PART: f32 = 4.0;

/// Width of the indicator of an application with some windows, which is `alone` when there is only one.
fn spread(alone: f32, windows: usize) -> f32 {
    let count = windows.clamp(1, MOST_PARTS) as f32;
    if count == 1.0 || alone == 0.0 { alone } else { alone.max(count * PART + (count - 1.0) * PART_GAP) }
}

/// Where what there is begins in a dock of that width.
fn lead(whole: i32, content: i32, align: &str) -> i32 {
    let spare = (whole - content).max(0);
    match align {
        "left" => 0,
        "right" => spare,
        _ => spare / 2,
    }
}

fn holds(monitor: &Monitor, p: POINT) -> bool {
    let r = monitor.rect;
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

/// The monitor for the dock: the one where the pointer is if it follows it, or the main one, which is the first. `now`: the
/// one it is on, where it stays if the pointer is nowhere.
fn choose(all: &[Monitor], follow: bool, p: POINT, now: Option<Monitor>) -> Option<Monitor> {
    let pointed = || all.iter().find(|m| holds(m, p));
    let same = || all.iter().find(|m| now == Some(**m));
    follow.then(|| pointed().or_else(same)).flatten().or(all.first()).copied()
}

/// Where to put what is hidden if there is another monitor right under `monitor`, where it would be seen on its way out.
fn aside(all: &[Monitor], monitor: &Monitor) -> Option<i32> {
    let r = monitor.rect;
    let is_under = |m: &Monitor| m.rect.top >= r.bottom && m.rect.left < r.right && m.rect.right > r.left;
    all.iter().any(is_under).then(|| all.iter().map(|m| m.rect.bottom).max().unwrap_or(r.bottom) + 2)
}

fn screen(monitor: &Monitor) -> String {
    format!("{}x{} at {:.0} %", width(&monitor.rect), height(&monitor.rect), monitor.scale * 100.0)
}

/// Splits an indicator in one part per window: where each begins, and its width. While it grows or shrinks
/// there may be no room for all of them, and then it is whole.
fn parts(whole: f32, windows: usize, gap: f32) -> Vec<(f32, f32)> {
    let count = windows.clamp(1, MOST_PARTS);
    let each = (whole - gap * (count - 1) as f32) / count as f32;
    if each < 1.0 {
        return vec![(0.0, whole)];
    }
    (0..count).map(|i| (i as f32 * (each + gap), each)).collect()
}

struct Drag {
    id: u32,
    start: POINT,
    /// Distance from the cursor to the left edge of the button.
    grab: f32,
    cursor: f32,
    moving: bool,
    /// Pulled far enough away to be removed.
    detached: bool,
}

struct View {
    gfx: Rc<Gfx>,
    surface: Surface,
    theme: Theme,
    options: DockOptions,
    monitor: Monitor,
    /// How far down is out of sight, when under this monitor there is another one.
    aside: Option<i32>,
    size: Cell<(i32, i32)>,
    applied: Applied,
}

struct Image {
    pixels: Pixels,
    bitmap: Option<Bitmap>,
}

pub struct Dock {
    pub hwnd: HWND,
    tooltip: HWND,
    attached: bool,
    /// Stage mode is on.
    staged: Cell<bool>,
    material: Material,
    /// The open folder panel.
    stack: RefCell<Option<Rc<Stack>>>,
    /// The windows of an application, over its icon.
    peek: RefCell<Option<Rc<Peek>>>,
    /// Since when the mouse has been away from it.
    peek_left: Cell<Option<Instant>>,
    /// The application whose windows were on screen when the mouse was pressed, which put them away.
    put_away: Cell<Option<u32>>,
    /// Where Velora Spaces shows every window, while it does.
    overview: Cell<HWND>,
    /// The window of the launcher, while it is on screen.
    launcher: Cell<HWND>,
    view: RefCell<Option<View>>,
    apps: RefCell<Apps>,
    images: RefCell<HashMap<u32, Image>>,
    requested: RefCell<HashSet<u32>>,
    loader: Loader,
    motion: RefCell<HashMap<u32, Motion>>,
    last_frame: Cell<Instant>,
    hover: Cell<Option<Target>>,
    pressed: Cell<Option<Target>>,
    drag: RefCell<Option<Drag>>,
    launching: RefCell<HashMap<u32, Instant>>,
    attention: RefCell<HashSet<isize>>,
    /// Application window in front.
    active: Cell<HWND>,
    bin_empty: Cell<bool>,
    drop_gap: Cell<Option<usize>>,
    drop_over: Cell<Option<Target>>,
    menu_open: Cell<bool>,
    tooltip_shown: Cell<bool>,
    fullscreen: Cell<bool>,
    /// 0 when visible, 1 when completely below the screen edge.
    hidden: Cell<f32>,
    hide: Cell<bool>,
    hiding: Glide,
    left_at: Cell<Option<Instant>>,
    /// The monitor it is going to, while it leaves the one it is on.
    going: Cell<Option<Monitor>>,
    /// Since when the pointer is on another monitor.
    away: Cell<Option<Instant>>,
    /// It is half transparent, or completely.
    faded: Cell<bool>,
    /// Lines written so far about how it goes.
    notes: Cell<u32>,
    shell_hook: u32,
}

impl Dock {
    pub fn start(attached: bool) -> Result<Rc<Self>> {
        register_class(ipc::DOCK_CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(ipc::DOCK_CLASS, "Velora Dock", ex, WS_POPUP, RECT::default(), None)?;
        let tooltip = create_window(
            TOOLTIPS_CLASSW,
            "",
            WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            WS_POPUP | WINDOW_STYLE(TTS_NOPREFIX | TTS_ALWAYSTIP),
            RECT::default(),
            Some(hwnd),
        )?;
        let dock = Rc::new(Self {
            hwnd,
            tooltip,
            attached,
            staged: Cell::default(),
            material: Material::new(hwnd),
            stack: RefCell::default(),
            peek: RefCell::default(),
            peek_left: Cell::default(),
            put_away: Cell::default(),
            overview: Cell::default(),
            launcher: Cell::default(),
            view: RefCell::default(),
            apps: RefCell::new(Apps::load()),
            images: RefCell::default(),
            requested: RefCell::default(),
            loader: Loader::new(hwnd, MSG_ICON),
            motion: RefCell::default(),
            last_frame: Cell::new(Instant::now()),
            hover: Cell::default(),
            pressed: Cell::default(),
            drag: RefCell::default(),
            launching: RefCell::default(),
            attention: RefCell::default(),
            active: Cell::default(),
            bin_empty: Cell::new(true),
            drop_gap: Cell::default(),
            drop_over: Cell::default(),
            menu_open: Cell::default(),
            tooltip_shown: Cell::default(),
            fullscreen: Cell::default(),
            hidden: Cell::new(0.0),
            hide: Cell::default(),
            hiding: Glide::default(),
            left_at: Cell::default(),
            going: Cell::default(),
            away: Cell::default(),
            faded: Cell::default(),
            notes: Cell::default(),
            shell_hook: unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) },
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&dock) as isize);
            let target: IDropTarget = DropTarget::new(Rc::downgrade(&dock)).into();
            if let Err(e) = RegisterDragDrop(hwnd, &target) {
                log!("drop target: {e}");
            }
            let _ = RegisterShellHookWindow(hwnd);
        }
        dock.tooltip_message(TTM_ADDTOOLW, "", 0);
        dock.build()?;
        dock.refresh();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(Some(hwnd), TIMER_WATCH, 2000, None);
        }
        dock.update_auto_hide();
        dock.update_pointer();
        Ok(dock)
    }

    /// Writes down what may explain that it blinks, on a computer nobody can look at. Whatever repeats without end
    /// does not fill the disk.
    fn note(&self, what: impl FnOnce() -> String) {
        const MOST: u32 = 500;
        let count = self.notes.get() + 1;
        self.notes.set(count.min(MOST + 1));
        if count <= MOST {
            log!("{}", what());
        } else if count == MOST + 1 {
            log!("no more notes until it starts again");
        }
    }

    /// Creates everything that depends on the monitor or the GPU.
    fn build(&self) -> Result<()> {
        let since = Instant::now();
        let now = self.view.borrow().as_ref().map(|v| v.monitor);
        let monitor = choose(&monitors(), Config::load().dock.follow_mouse, cursor(), now).ok_or_else(windows::core::Error::empty)?;
        // This may take a third of a second, and what was drawn stays in sight until it is there.
        let gfx = Rc::new(Gfx::new()?);
        // A window only takes one at a time.
        self.view.replace(None);
        self.images.borrow_mut().values_mut().for_each(|i| i.bitmap = None);
        let surface = Surface::new(&gfx, self.hwnd, 1, 1, true)?;
        let (adapter, took) = (gfx.adapter_name(), since.elapsed().as_millis());
        self.dress(gfx, surface, monitor);
        self.note(|| format!("drawing with {adapter}, ready in {took} ms, on {}", screen(&monitor)));
        Ok(())
    }

    /// Follows the theme, the options and the screen, keeping the window and the GPU device. Some programs tell every
    /// window that something changed again and again, so what is in sight is only touched when it is about the dock.
    fn restyle(&self) {
        let config = Config::load();
        self.staged.set(config.stage.on);
        let (theme, options) = (Theme::load(theme::Surface::System), config.dock);
        // While Windows changes the screens there may be none.
        let all = monitors();
        let now = self.view.borrow().as_ref().map(|v| v.monitor);
        // A change is no reason to go to another one, unless it is about them.
        let stays = now.filter(|m| options.follow_mouse && all.contains(m));
        let monitor = stays.or_else(|| choose(&all, options.follow_mouse, cursor(), now));
        let unchanged = |v: &View| v.theme == theme && v.options == options && monitor.is_none_or(|m| v.monitor == m && v.aside == aside(&all, &m));
        if self.view.borrow().as_ref().is_some_and(unchanged) {
            // Windows may have moved it, and there may be more monitors, or less.
            self.update_pointer();
            return self.place();
        }
        self.going.set(None);
        self.close_stack();
        self.close_peek();
        if let Some(view) = self.view.take() {
            let monitor = monitor.unwrap_or(view.monitor);
            self.note(|| format!("dressed again: theme {}, options {}, {}", view.theme != theme, view.options != options, screen(&monitor)));
            self.dress(view.gfx, view.surface, monitor);
        }
        self.update_auto_hide();
        self.update_pointer();
    }

    fn dress(&self, gfx: Rc<Gfx>, surface: Surface, monitor: Monitor) {
        let theme = Theme::load(theme::Surface::System);
        menu::follow(&theme);
        let config = Config::load();
        self.staged.set(config.stage.on);
        let options = config.dock;
        let shape = if options.full_width { Shape::Flat } else { Shape::Floating(theme.dock.radius) };
        let applied = self.material.apply(&theme, &theme.dock.material, shape, monitor.scale);
        let _ = unsafe { SetWindowTheme(self.tooltip, theme.tooltip_class(), None) };
        let aside = aside(&monitors(), &monitor);
        self.view.replace(Some(View { gfx, surface, theme, options, monitor, aside, size: Cell::new((0, 0)), applied }));
        // Icons are loaded at the exact size they are shown.
        self.requested.borrow_mut().clear();
        self.place();
        self.request_icons();
        self.reserve();
        self.invalidate();
    }

    pub fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    // Geometry.

    /// How many buttons there are, and whether the right side has any.
    fn count(&self, view: &View) -> (usize, bool) {
        let apps = self.apps.borrow();
        let right = apps.folders.len() + view.options.recycle_bin as usize;
        (apps.list.len() + self.drop_gap.get().is_some() as usize + right, right > 0)
    }

    /// Everything along the dock that is not a button.
    fn extra(&self, view: &View) -> f32 {
        let look = &view.theme.dock;
        (2.0 * look.padding + if self.count(view).1 { look.separator } else { 0.0 }) * view.monitor.scale
    }

    /// Width of one button, reduced when there are too many to fit.
    fn cell(&self, view: &View) -> f32 {
        let most = if view.options.full_width { 1.0 } else { 0.94 };
        let room = width(&view.monitor.rect) as f32 * most - self.extra(view);
        (view.theme.dock.button_width * view.monitor.scale).min(room / self.count(view).0.max(1) as f32).floor()
    }

    /// Width of everything there is in it.
    fn content(&self, view: &View) -> i32 {
        (self.cell(view) * self.count(view).0.max(1) as f32 + self.extra(view)).round() as i32
    }

    fn desired_size(&self, view: &View) -> (i32, i32) {
        let w = if view.options.full_width { width(&view.monitor.rect) } else { self.content(view) };
        (w, (view.theme.dock.height * view.monitor.scale).round() as i32)
    }

    /// What is left empty before the first button and its margin.
    fn lead(&self, view: &View) -> i32 {
        lead(view.size.get().0, self.content(view), &view.options.align)
    }

    /// Distance to the edge of the screen, in pixels.
    fn margin(view: &View) -> i32 {
        if view.options.full_width { 0 } else { (view.theme.dock.margin * view.monitor.scale).round() as i32 }
    }

    /// Window rectangle on screen, ignoring auto-hide.
    fn home(&self, view: &View) -> RECT {
        let (w, h) = view.size.get();
        let m = view.monitor.rect;
        let left = m.left + (width(&m) - w) / 2;
        let bottom = m.bottom - Self::margin(view);
        RECT { left, top: bottom - h, right: left + w, bottom }
    }

    /// Left edge of each button relative to the monitor, in display order.
    fn targets(&self, view: &View) -> Vec<(Target, f32)> {
        let s = view.monitor.scale;
        let cell = self.cell(view);
        let look = &view.theme.dock;
        let mut x = (self.home(view).left - view.monitor.rect.left + self.lead(view)) as f32 + look.padding * s;
        let mut out = Vec::new();
        for (index, app) in self.apps.borrow().list.iter().enumerate() {
            if self.drop_gap.get() == Some(index) {
                x += cell;
            }
            out.push((Target::App(app.id), x));
            x += cell;
        }
        if self.drop_gap.get() == Some(out.len()) {
            x += cell;
        }
        x += look.separator * s;
        for folder in &self.apps.borrow().folders {
            out.push((Target::Folder(folder.id), x));
            x += cell;
        }
        if view.options.recycle_bin {
            out.push((Target::RecycleBin, x));
        }
        out
    }

    /// Moves and resizes the window to fit its contents.
    fn place(&self) {
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return };
        let size = self.desired_size(view);
        let before = view.size.replace(size);
        if before != size {
            self.note(|| format!("size {before:?} to {size:?}, with {} buttons", self.count(view).0));
            if let Err(e) = view.surface.resize(size.0 as u32, size.1 as u32) {
                log!("resize: {e}");
                self.rebuild_in(200);
            }
        }
        self.material.resize(size.0 as f32, size.1 as f32);
        let home = self.home(view);
        let below = (view.monitor.rect.bottom - home.top) as f32 + 2.0;
        let hidden = self.hidden.get();
        // Over another monitor it does not slide, but fades where it is, and only then goes out of sight.
        let y = match view.aside {
            Some(out) if hidden >= 1.0 => out,
            Some(_) => home.top,
            None => home.top + (hidden * below).round() as i32,
        };
        let much = if view.aside.is_some() { 1.0 - hidden } else { 1.0 };
        if self.faded.replace(much < 1.0) || much < 1.0 {
            fade::hold(self.hwnd, much);
        }
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(self.hwnd, None, home.left, y, size.0, size.1, flags) };
    }

    /// Asks Velora Desktop to keep maximized windows clear of the dock.
    fn reserve(&self) {
        let room = match &*self.view.borrow() {
            // The same on every monitor it may go to: if it were only where it is, their windows would change size with every
            // step of the pointer from one to another.
            Some(view) if !view.options.auto_hide => {
                let margin = if view.options.full_width { 0.0 } else { view.theme.dock.margin };
                Room { tall: view.theme.dock.height + 2.0 * margin, everywhere: view.options.follow_mouse }
            }
            _ => Room::default(),
        };
        ipc::post(ipc::DESKTOP_CLASS, ipc::reserve_message(), WPARAM(self.hwnd.0 as usize), room.pack());
    }

    fn hit(&self, p: POINT) -> Option<Target> {
        let view = self.view.borrow();
        let view = view.as_ref()?;
        let (w, h) = view.size.get();
        if !(0..w).contains(&p.x) || !(0..h).contains(&p.y) {
            return None;
        }
        let x = (p.x + self.home(view).left - view.monitor.rect.left) as f32;
        let cell = self.cell(view);
        let found = self.targets(view).into_iter().find(|(_, left)| x >= *left && x < left + cell);
        Some(found.map_or(Target::Background, |(target, _)| target))
    }

    /// Centre of a button's top edge, on screen.
    fn anchor(&self, target: Target) -> POINT {
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return cursor() };
        let home = self.home(view);
        let x = match self.targets(view).iter().find(|(t, _)| *t == target) {
            Some((_, left)) => view.monitor.rect.left + (left + self.cell(view) / 2.0) as i32,
            None => cursor().x,
        };
        POINT { x, y: home.top - (6.0 * view.monitor.scale) as i32 }
    }

    // Model.

    fn refresh_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REFRESH, 30, None) };
    }

    fn refresh(&self) {
        let front = unsafe { GetForegroundWindow() };
        let class = class_name(front);
        if !class.starts_with("Velora.") && class != "#32768" {
            let root = unsafe { GetAncestor(front, GA_ROOTOWNER) };
            self.active.set(root);
            self.attention.borrow_mut().remove(&(root.0 as isize));
        }
        let covered = !class.starts_with("Velora.") && !self.is_called() && self.view.borrow().as_ref().is_some_and(|v| is_filled(&v.monitor.rect));
        if self.fullscreen.replace(covered) != covered {
            self.note(|| format!("{} by something that fills the screen", if covered { "covered" } else { "no longer covered" }));
            let _ = unsafe { ShowWindow(self.hwnd, if covered { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
        }
        // The order must not change under the user's cursor.
        if !self.drag.borrow().as_ref().is_some_and(|d| d.moving) && self.apps.borrow_mut().refresh() {
            let apps = self.apps.borrow();
            self.launching.borrow_mut().retain(|id, _| apps.by_id(*id).is_some_and(|a| a.windows.is_empty()));
            self.motion.borrow_mut().retain(|id, _| *id == RECYCLE_ID || apps.by_id(*id).is_some() || apps.folder(*id).is_some());
            drop(apps);
            self.place();
            self.request_icons();
        }
        self.invalidate();
    }

    fn request_icons(&self) {
        let size = self.icon_size();
        let mut requested = self.requested.borrow_mut();
        for app in &self.apps.borrow().list {
            if requested.insert(app.id) {
                self.loader.request(Request::App {
                    id: app.id,
                    source: app.icon_source(),
                    exe: app.identity.exe.clone(),
                    window: app.windows.first().map_or(0, |h| h.0 as isize),
                    size,
                });
            }
        }
        for folder in &self.apps.borrow().folders {
            if requested.insert(folder.id) {
                if folder.is_downloads() && self.show_own_icon(folder.id) {
                    continue;
                }
                let source = folder.path.clone();
                self.loader.request(Request::App { id: folder.id, exe: source.clone(), source, window: 0, size });
            }
        }
        if requested.insert(RECYCLE_ID) {
            self.loader.request(Request::RecycleBin { size });
        }
    }

    /// Velora's drawing of the Downloads folder, with the shape of the explorer's icon. Returns whether it worked.
    fn show_own_icon(&self, id: u32) -> bool {
        const DOWNLOADS: &[u8] = include_bytes!("../assets/downloads.png");
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return false };
        match gfx::pixels_from_memory(&view.gfx.wic, DOWNLOADS) {
            Ok(pixels) => {
                self.images.borrow_mut().insert(id, Image { pixels, bitmap: None });
                true
            }
            Err(e) => {
                log!("downloads icon: {e}");
                false
            }
        }
    }

    /// In pixels.
    fn icon_size(&self) -> u32 {
        self.view.borrow().as_ref().map_or(24, |v| (v.theme.dock.icon_size * v.monitor.scale).round() as u32)
    }

    fn app(&self, id: u32) -> Option<App> {
        self.apps.borrow().by_id(id).cloned()
    }

    fn is_active(&self, app: &App) -> bool {
        app.windows.contains(&self.active.get())
    }

    // Painting.

    fn paint(&self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_frame.replace(now)).as_secs_f32().min(0.05);
        let result = match &*self.view.borrow() {
            Some(view) => {
                let moving = self.animate(view, elapsed);
                let drawn = view.surface.draw(|c| self.draw(c, view));
                let took = now.elapsed().as_millis();
                if took > 100 {
                    self.note(|| format!("one frame took {took} ms"));
                }
                // Present waits for the display, which paces the animation.
                if moving {
                    self.invalidate();
                }
                drawn
            }
            None => return,
        };
        if let Err(e) = result {
            log!("paint: {e}");
            self.rebuild_in(200);
        }
        let leaves = self.going.get().is_some();
        let goal = (leaves || self.hide.get()) as u8 as f32;
        if self.hidden.get() != goal {
            // On its way to another monitor it does not keep anybody waiting: what is left of it at the end is hardly seen.
            let (pull, precision) = if leaves { (42.0, 0.04) } else { (19.0, 0.002) };
            let next = self.hiding.go(self.hidden.get(), goal, elapsed, pull, precision);
            self.hidden.set(next);
            self.place();
            self.invalidate();
        }
        if self.hidden.get() >= 1.0
            && let Some(monitor) = self.going.take()
        {
            self.arrive(monitor);
        }
    }

    /// Advances every animated value. Returns whether another frame is needed.
    fn animate(&self, view: &View, elapsed: f32) -> bool {
        let s = view.monitor.scale;
        let apps = self.apps.borrow();
        let drag = self.drag.borrow();
        let mut motions = self.motion.borrow_mut();
        let mut moving = !self.launching.borrow().is_empty();
        self.launching.borrow_mut().retain(|_, since| since.elapsed() < Duration::from_secs(8));
        for (target, x) in self.targets(view) {
            let id = match target {
                Target::App(id) | Target::Folder(id) => id,
                _ => RECYCLE_ID,
            };
            let app = apps.by_id(id);
            let active = app.is_some_and(|a| self.is_active(a));
            let goal = Motion {
                x,
                scale: if self.pressed.get() == Some(target) { 0.84 } else { 1.0 },
                indicator: match app.map_or(0, |a| a.windows.len()) {
                    0 => 0.0,
                    count => {
                        let look = &view.theme.dock.indicator;
                        spread(if active { look.active_width } else { look.running_width }, count) * s
                    }
                },
                highlight: active as u8 as f32,
                moves: Default::default(),
            };
            let m = motions.entry(id).or_insert(Motion { scale: 0.4, indicator: 0.0, highlight: 0.0, ..goal });
            let mut go = |i: usize, now: f32, goal: f32, pull: f32, precision: f32| {
                m.moves[i] = m.moves[i].resume(now);
                m.moves[i].go(goal, elapsed, pull, precision);
                m.moves[i].value
            };
            let x = match drag.as_ref().filter(|d| d.moving && d.id == id) {
                Some(d) => d.cursor - d.grab,
                None => go(0, m.x, goal.x, 22.0, 0.3),
            };
            let scale = go(1, m.scale, goal.scale, 34.0, 0.004);
            let indicator = go(2, m.indicator, goal.indicator, 24.0, 0.2);
            let highlight = go(3, m.highlight, goal.highlight, 24.0, 0.01);
            (m.x, m.scale, m.indicator, m.highlight) = (x, scale, indicator, highlight);
            moving |= m.scale != goal.scale || m.indicator != goal.indicator || m.highlight != goal.highlight;
            moving |= m.x != goal.x && !drag.as_ref().is_some_and(|d| d.moving && d.id == id);
        }
        moving
    }

    fn draw(&self, c: &Canvas, view: &View) -> Result<()> {
        let theme = &view.theme;
        let s = view.monitor.scale;
        let (w, h) = view.size.get();
        let (w, h) = (w as f32, h as f32);
        let look = &theme.dock;
        let line = (theme.shape.line * s).round();
        view.applied.draw(c, w, h);
        if view.options.full_width {
            c.fill(rect(0.0, 0.0, w, line), theme.colors.stroke);
        }
        let corner = theme.shape.radius * s;
        let origin = (self.home(view).left - view.monitor.rect.left) as f32;
        let cell = self.cell(view);
        let icon = (look.icon_size * s).round();
        let motions = self.motion.borrow();
        let apps = self.apps.borrow();
        let attention = self.attention.borrow();
        let launching = self.launching.borrow();
        let drag = self.drag.borrow();
        let mut images = self.images.borrow_mut();
        let targets = self.targets(view);

        let apps_end = targets.iter().filter(|(t, _)| matches!(t, Target::App(_))).count();
        let right_side = targets.get(apps_end).map(|(_, x)| *x - origin);
        if let Some(x) = right_side {
            let x = (x - look.separator * s / 2.0).round();
            c.fill(rect(x, h * 0.29, line, h * 0.42), theme.colors.stroke);
        }

        // The dragged icon floats above the rest.
        let dragged = drag.as_ref().filter(|d| d.moving).map(|d| d.id);
        let mut order: Vec<Target> = targets.iter().map(|(t, _)| *t).collect();
        order.sort_by_key(|t| dragged.is_some_and(|id| *t == Target::App(id)));
        for target in order {
            let id = match target {
                Target::App(id) | Target::Folder(id) => id,
                _ => RECYCLE_ID,
            };
            let Some(m) = motions.get(&id) else { continue };
            let left = (m.x - origin).round();
            let button = rect(left + 2.0 * s, look.button_inset * s, cell - 4.0 * s, h - 2.0 * look.button_inset * s);
            let app = apps.by_id(id);
            let wants_attention = app.is_some_and(|a| a.windows.iter().any(|h| attention.contains(&(h.0 as isize))));

            if wants_attention {
                c.fill_round(button, corner, theme.colors.attention.alpha(0.3));
            }
            if m.highlight > 0.0 {
                let fill = theme.colors.hover;
                c.fill_round(button, corner, fill.alpha(fill.a * m.highlight));
                let stroke = theme.colors.stroke;
                c.stroke_round(button, corner, line, stroke.alpha(stroke.a * m.highlight));
            }
            if self.pressed.get() == Some(target) {
                c.fill_round(button, corner, theme.colors.pressed);
            } else if self.hover.get() == Some(target) || self.drop_over.get() == Some(target) {
                c.fill_round(button, corner, theme.colors.hover);
            }

            if let Some(image) = images.get_mut(&id) {
                if image.bitmap.is_none() {
                    image.bitmap = view.gfx.bitmap(&image.pixels).ok();
                }
                if let Some(bitmap) = &image.bitmap {
                    let size = icon * m.scale;
                    let mut opacity = match launching.get(&id) {
                        Some(since) => 0.7 + 0.3 * (since.elapsed().as_secs_f32() * 6.0).cos(),
                        None => 1.0,
                    };
                    if dragged == Some(id) && drag.as_ref().is_some_and(|d| d.detached) {
                        opacity = 0.35;
                    }
                    let at = snap(left + (cell - size) / 2.0, (h - size) / 2.0 - s, size, m.scale == 1.0);
                    c.image(bitmap, at, opacity);
                }
            }

            if m.indicator > 0.5 {
                let thickness = (look.indicator.height * s).round();
                let start = left + (cell - m.indicator) / 2.0;
                let top = h - look.button_inset * s - thickness - line;
                let color = if wants_attention {
                    theme.colors.attention
                } else if app.is_some_and(|a| self.is_active(a)) {
                    look.indicator.active
                } else {
                    look.indicator.running
                };
                let count = app.map_or(1, |a| a.windows.len());
                for (at, wide) in parts(m.indicator, count, PART_GAP * s) {
                    c.fill_round(rect(start + at, top, wide, thickness), thickness / 2.0, color);
                }
            }
        }
        if let Some(gap) = self.drop_gap.get() {
            let x = match targets.get(gap) {
                Some((Target::App(_), x)) => x - cell - origin,
                _ => right_side.map_or(w - look.padding * s, |x| x - look.separator * s) - cell,
            };
            let slot = rect(x + 6.0 * s, 8.0 * s, cell - 12.0 * s, h - 16.0 * s);
            c.stroke_round(slot, corner, 1.5 * s, theme.colors.accent);
        }
        Ok(())
    }

    // Pointer.

    fn on_move(&self, p: POINT, button_down: bool) {
        self.left_at.set(None);
        if self.drag.borrow().is_some() {
            if button_down {
                self.drag_to(p);
            } else {
                self.on_left_up(p);
            }
            return;
        }
        let hit = self.hit(p).filter(|t| *t != Target::Background);
        if self.hover.replace(hit) != hit {
            self.invalidate();
            if self.tooltip_shown.get() {
                self.show_tooltip(); // Slides along without a new delay.
            } else {
                unsafe { SetTimer(Some(self.hwnd), TIMER_TOOLTIP, 250, None) };
            }
            self.show_peek();
        }
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    fn on_leave(&self) {
        self.hover.set(None);
        self.left_at.set(Some(Instant::now()));
        self.hide_tooltip();
        self.invalidate();
    }

    fn on_left_down(&self, p: POINT) {
        self.hide_tooltip();
        self.put_away.set(self.peek.borrow().as_ref().filter(|p| p.is_open()).map(|p| p.id));
        self.close_peek();
        let target = self.hit(p).filter(|t| *t != Target::Background);
        self.pressed.set(target);
        if let Some(Target::App(id)) = target {
            let view = self.view.borrow();
            let Some(view) = view.as_ref() else { return };
            let cursor = (p.x + self.home(view).left - view.monitor.rect.left) as f32;
            let left = self.targets(view).iter().find(|(t, _)| *t == Target::App(id)).map_or(cursor, |(_, x)| *x);
            let drag = Drag { id, start: p, grab: cursor - left, cursor, moving: false, detached: false };
            self.drag.replace(Some(drag));
        }
        unsafe { SetCapture(self.hwnd) };
        self.invalidate();
    }

    fn drag_to(&self, p: POINT) {
        let (cell, h, x) = {
            let view = self.view.borrow();
            let Some(view) = view.as_ref() else { return };
            let x = (p.x + self.home(view).left - view.monitor.rect.left) as f32;
            (self.cell(view), view.size.get().1, x)
        };
        let moved = {
            let mut drag = self.drag.borrow_mut();
            let Some(drag) = drag.as_mut() else { return };
            let threshold = unsafe { GetSystemMetrics(SM_CXDRAG) } * 2;
            if !drag.moving && (p.x - drag.start.x).abs() <= threshold && (p.y - drag.start.y).abs() <= threshold {
                return;
            }
            drag.moving = true;
            drag.cursor = x;
            drag.detached = p.y < -h || p.y > 2 * h;
            (drag.id, drag.detached)
        };
        self.pressed.set(None);
        self.hover.set(None);
        let (id, detached) = moved;
        if !detached {
            let first = {
                let view = self.view.borrow();
                view.as_ref().and_then(|v| self.targets(v).first().map(|(_, x)| *x)).unwrap_or(0.0)
            };
            let last = self.apps.borrow().list.len().saturating_sub(1);
            let index = (((x - first) / cell).floor().max(0.0) as usize).min(last);
            self.apps.borrow_mut().move_to(id, index);
        }
        let removable = detached && self.app(id).is_some_and(|a| a.pinned);
        let shape = if removable { IDC_NO } else { IDC_ARROW };
        unsafe { SetCursor(LoadCursorW(None, shape).ok()) };
        self.invalidate();
    }

    fn on_left_up(&self, p: POINT) {
        let pressed = self.pressed.take();
        let drag = self.drag.take();
        if pressed.is_some() && !matches!(pressed, Some(Target::Folder(_))) {
            self.close_stack();
        }
        let _ = unsafe { ReleaseCapture() };
        self.invalidate();
        if let Some(drag) = drag.filter(|d| d.moving) {
            // Reordering keeps the application in the dock; pulling it out removes it.
            self.apps.borrow_mut().set_pinned(drag.id, !drag.detached);
            self.motion.borrow_mut().retain(|id, _| *id == RECYCLE_ID || self.apps.borrow().by_id(*id).is_some());
            self.place();
            return;
        }
        if pressed.is_none() || self.hit(p) != pressed {
            return;
        }
        match pressed {
            Some(Target::App(id)) if key_down(VK_SHIFT.0) => self.launch(id),
            Some(Target::App(id)) => self.activate(id),
            Some(Target::Folder(id)) => self.toggle_stack(id),
            Some(Target::RecycleBin) => self.open_recycle_bin(),
            _ => {}
        }
    }

    // Actions.

    fn launch(&self, id: u32) {
        let Some(app) = self.app(id) else { return };
        if app.is_launcher() {
            process::open_search(ipc::SearchMode::Apps);
            return;
        }
        // A shortcut already carries its own arguments.
        let arguments = if app.launch.to_lowercase().ends_with(".lnk") { "" } else { &app.arguments };
        if process::open(None, &app.launch, arguments) && app.windows.is_empty() {
            self.launching.borrow_mut().insert(id, Instant::now());
        }
        self.invalidate();
    }

    pub fn launch_with(&self, id: u32, files: &[String]) {
        if let Some(app) = self.app(id) {
            let quoted: Vec<String> = files.iter().map(|f| format!("\"{f}\"")).collect();
            process::open(None, &app.identity.exe, &quoted.join(" "));
        }
    }

    /// Whether files can be opened by dropping them on this application.
    pub fn accepts_files(&self, id: u32) -> bool {
        self.app(id).is_some_and(|a| !a.identity.exe.is_empty() && !a.launch.starts_with("shell:"))
    }

    // Folders.

    fn close_stack(&self) {
        let open = self.stack.take();
        if let Some(stack) = open {
            stack.close();
        }
    }

    fn stack_open(&self) -> bool {
        self.stack.borrow().as_ref().is_some_and(|s| s.is_open())
    }

    fn toggle_stack(&self, id: u32) {
        let showing = self.stack.borrow().as_ref().is_some_and(|s| s.is_open() && s.id == id);
        self.close_stack();
        if showing {
            return;
        }
        let anchor = self.anchor(Target::Folder(id));
        let Some(folder) = self.apps.borrow().folder(id).cloned() else { return };
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return };
        let order = &view.options.stack_order;
        match Stack::open(&folder, anchor, view.gfx.clone(), &view.theme, &view.monitor, order) {
            Ok(stack) => {
                self.stack.replace(Some(stack));
            }
            Err(e) => log!("stack: {e}"),
        }
    }

    fn folder_menu(&self, id: u32) {
        const OPEN: u32 = 1;
        const REMOVE: u32 = 2;
        let Some(folder) = self.apps.borrow().folder(id).cloned() else { return };
        let menu = Menu::new();
        menu.item(OPEN, tr("Open in Files", "Abrir en Files"))
            .glyph('\u{E838}')
            .separator()
            .item(REMOVE, tr("Remove from Dock", "Quitar del Dock"))
            .glyph('\u{E77A}');
        match self.popup(&menu, Target::Folder(id)) {
            OPEN => {
                process::open_folder(&folder.path);
            }
            REMOVE => {
                self.apps.borrow_mut().remove_folder(id);
                self.motion.borrow_mut().remove(&id);
                self.place();
                self.invalidate();
            }
            _ => {}
        }
    }

    pub fn add_folders(&self, paths: &[String]) {
        paths.iter().for_each(|p| self.apps.borrow_mut().add_folder(p));
        self.place();
        self.request_icons();
        self.invalidate();
    }

    /// Path of a folder in the dock.
    pub fn folder_path(&self, id: u32) -> Option<String> {
        self.apps.borrow().folder(id).map(|f| f.path.clone())
    }

    fn open_recycle_bin(&self) {
        process::open_folder(RECYCLE_BIN);
    }

    fn option(&self, read: impl Fn(&DockOptions) -> bool) -> bool {
        self.view.borrow().as_ref().is_some_and(|v| read(&v.options))
    }

    /// Whether the windows of an application with several are chosen by clicking on it.
    fn click_shows_windows(&self) -> bool {
        self.option(|o| o.previews == "click")
    }

    /// Starts the application, brings it to the front, or shows its windows to choose one.
    fn activate(&self, id: u32) {
        let Some(app) = self.app(id) else { return };
        // Topmost first.
        let windows: Vec<HWND> = app_windows().into_iter().filter(|h| app.windows.contains(h)).collect();
        let Some(&top) = windows.first() else { return self.launch(id) };
        if windows.len() > 1 && self.click_shows_windows() {
            // A second click only puts them away.
            if self.put_away.take() != Some(id) {
                self.peek_at(&app);
            }
            return;
        }
        // In the overview none is in use, whichever was before.
        if self.is_active(&app) && !is_minimized(self.active.get()) && !self.in_overview() {
            match windows.iter().rev().find(|h| !is_minimized(**h) && **h != self.active.get()) {
                Some(&next) => focus(next), // Cycles through the application's windows.
                None if !self.option(|o| o.click_minimizes) => {}
                // In stage mode it goes back to the side, with the others that wait.
                None if self.staged.get() && process::put_away(top) => {}
                None => {
                    let _ = unsafe { ShowWindowAsync(top, SW_MINIMIZE) };
                }
            }
            return;
        }
        bring_forward(&windows);
    }

    fn on_right_click(&self, p: POINT) {
        self.hide_tooltip();
        self.close_peek();
        self.close_stack();
        let Some(target) = self.hit(p) else { return };
        self.menu_open.set(true);
        match target {
            Target::App(id) => self.app_menu(id),
            Target::Folder(id) => self.folder_menu(id),
            Target::RecycleBin => self.recycle_menu(),
            Target::Background => self.dock_menu(),
        }
        self.menu_open.set(false);
        self.left_at.set(Some(Instant::now()));
        self.refresh_soon();
    }

    fn popup(&self, menu: &Menu, target: Target) -> u32 {
        let at = self.anchor(target);
        menu.popup(self.hwnd, at.x, at.y, TPM_BOTTOMALIGN | TPM_CENTERALIGN)
    }

    fn app_menu(&self, id: u32) {
        const NEW: u32 = 1;
        const PIN: u32 = 2;
        const LOCATION: u32 = 3;
        const CLOSE: u32 = 4;
        const EXPLORER: u32 = 5;
        const FIRST_WINDOW: u32 = 100;
        let Some(app) = self.app(id) else { return };
        let menu = Menu::new();
        for (i, hwnd) in app.windows.iter().enumerate() {
            let mut title: String = window_text(*hwnd).replace('&', "&&").replace('\t', " ");
            if title.chars().count() > 60 {
                title = title.chars().take(59).chain(['…']).collect();
            }
            menu.check(*hwnd == self.active.get(), FIRST_WINDOW + i as u32, &title);
        }
        if !app.windows.is_empty() {
            menu.separator();
        }
        let name = app.name.replace('&', "&&");
        let open = if app.windows.is_empty() { tr("Open", "Abrir") } else { tr("New window", "Nueva ventana") };
        menu.item(NEW, open)
            .glyph(if app.windows.is_empty() { '\u{E8E5}' } else { '\u{E8A7}' })
            .check(app.pinned, PIN, tr("Keep in Dock", "Mantener en el Dock"))
            .glyph('\u{E718}')
            .item_if(!app.identity.exe.is_empty(), LOCATION, tr("Open file location", "Abrir ubicación del archivo"))
            .glyph('\u{E838}');
        if app.is_files() {
            menu.separator().item(EXPLORER, tr("Windows File Explorer", "Explorador de archivos de Windows")).glyph('\u{EC50}');
        }
        if !app.windows.is_empty() {
            menu.separator().item(CLOSE, &velora_core::i18n::fill(tr("Quit {}", "Salir de {}"), &[&name])).glyph('\u{E711}');
        }
        match self.popup(&menu, Target::App(id)) {
            NEW => self.launch(id),
            PIN => {
                self.apps.borrow_mut().set_pinned(id, !app.pinned);
                self.place();
            }
            EXPLORER => {
                process::open_windows_explorer(None);
            }
            LOCATION => {
                process::reveal(&app.identity.exe);
            }
            CLOSE => {
                for hwnd in &app.windows {
                    let close = WPARAM(SC_CLOSE as usize);
                    let _ = unsafe { PostMessageW(Some(*hwnd), WM_SYSCOMMAND, close, LPARAM(0)) };
                }
            }
            id if id >= FIRST_WINDOW => {
                if let Some(hwnd) = app.windows.get((id - FIRST_WINDOW) as usize) {
                    focus(*hwnd);
                }
            }
            _ => {}
        }
    }

    fn recycle_menu(&self) {
        const OPEN: u32 = 1;
        const EMPTY: u32 = 2;
        let menu = Menu::new();
        menu.item(OPEN, tr("Open", "Abrir"))
            .glyph('\u{E8E5}')
            .item_if(!self.bin_empty.get(), EMPTY, tr("Empty Recycle Bin", "Vaciar papelera de reciclaje"))
            .glyph('\u{E74D}');
        match self.popup(&menu, Target::RecycleBin) {
            OPEN => self.open_recycle_bin(),
            EMPTY => {
                // Windows asks for confirmation.
                let _ = unsafe { SHEmptyRecycleBinW(Some(self.hwnd), None, 0) };
                self.refresh_recycle_bin();
            }
            _ => {}
        }
    }

    pub fn refresh_recycle_bin(&self) {
        self.loader.request(Request::RecycleBin { size: self.icon_size() });
    }

    fn dock_menu(&self) {
        const AUTO_HIDE: u32 = 1;
        const TASKS: u32 = 2;
        const SETTINGS: u32 = 3;
        let menu = Menu::new();
        let hiding = self.option(|o| o.auto_hide);
        menu.check(hiding, AUTO_HIDE, tr("Hide when a window covers it", "Ocultar cuando una ventana lo tape"))
            .item(SETTINGS, tr("Dock settings", "Configuración del Dock"))
            .glyph('\u{E713}')
            .separator()
            .item(TASKS, tr("Task Manager", "Administrador de tareas"))
            .glyph('\u{E9D9}');
        match self.popup(&menu, Target::Background) {
            AUTO_HIDE => config::set("dock.auto_hide", (!hiding).into()),
            SETTINGS => {
                process::open_velora_settings("dock");
            }
            TASKS => {
                process::open_monitor();
            }
            _ => {}
        }
    }

    // Dropping files; see drop.rs.

    /// The application or Recycle Bin under a screen position.
    pub fn target_at(&self, screen: POINT) -> Option<Target> {
        let mut p = screen;
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        self.hit(p)
    }

    /// Where a new application would be inserted.
    pub fn gap_at(&self, screen: POINT) -> usize {
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return 0 };
        let x = (screen.x - view.monitor.rect.left) as f32;
        let cell = self.cell(view);
        let targets = self.targets(view);
        let pinned = self.apps.borrow().list.iter().filter(|a| a.pinned).count();
        targets.iter().filter(|(t, _)| matches!(t, Target::App(_))).take_while(|(_, left)| left + cell / 2.0 < x).count().min(pinned)
    }

    pub fn show_drop(&self, gap: Option<usize>, over: Option<Target>) {
        let changed = self.drop_gap.replace(gap) != gap;
        if changed {
            self.place();
        }
        if self.drop_over.replace(over) != over || changed {
            self.invalidate();
        }
    }

    pub fn pin(&self, files: &[String], index: usize) {
        for (offset, file) in files.iter().enumerate() {
            if let Err(e) = self.apps.borrow_mut().pin_file(Path::new(file), index + offset) {
                log!("pin {file}: {e}");
            }
        }
        self.apps.borrow().save();
        self.refresh();
        self.place();
        self.request_icons();
    }

    // Tooltip.

    fn tooltip_message(&self, message: u32, text: &str, w: usize) -> isize {
        let mut wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let info = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_IDISHWND | TTF_TRACK | TTF_ABSOLUTE,
            hwnd: self.hwnd,
            uId: self.hwnd.0 as usize,
            lpszText: PWSTR(wide.as_mut_ptr()),
            ..Default::default()
        };
        unsafe { SendMessageW(self.tooltip, message, Some(WPARAM(w)), Some(LPARAM(&raw const info as isize))) }.0
    }

    fn show_tooltip(&self) {
        let text = match self.hover.get() {
            _ if !self.option(|o| o.tooltips) || self.stack_open() || self.peeking() => None,
            Some(Target::App(id)) => self.app(id).map(|a| a.name),
            Some(Target::Folder(id)) => self.apps.borrow().folder(id).map(|f| f.name.clone()),
            Some(Target::RecycleBin) => Some(tr("Recycle Bin", "Papelera de reciclaje").to_owned()),
            _ => None,
        };
        let Some((text, target)) = text.zip(self.hover.get()) else { return self.hide_tooltip() };
        self.tooltip_message(TTM_UPDATETIPTEXTW, &text, 0);
        let size = self.tooltip_message(TTM_GETBUBBLESIZE, &text, 0);
        let (w, h) = ((size & 0xFFFF) as i32, (size >> 16 & 0xFFFF) as i32);
        let at = self.anchor(target);
        let position = lparam_from(at.x - w / 2, at.y - h);
        unsafe { SendMessageW(self.tooltip, TTM_TRACKPOSITION, None, Some(position)) };
        self.tooltip_message(TTM_TRACKACTIVATE, &text, 1);
        self.tooltip_shown.set(true);
    }

    fn hide_tooltip(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_TOOLTIP) };
        if self.tooltip_shown.replace(false) {
            self.tooltip_message(TTM_TRACKACTIVATE, "", 0);
        }
    }

    // The windows of an icon.

    fn peeking(&self) -> bool {
        self.peek.borrow().as_ref().is_some_and(|p| p.is_open())
    }

    fn close_peek(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_PEEKING) };
        let open = self.peek.take();
        if let Some(open) = open {
            open.close();
        }
    }

    /// Shows the windows of what is under the mouse, if it has any.
    fn show_peek(&self) {
        if self.click_shows_windows() {
            return;
        }
        let app = match self.hover.get() {
            Some(Target::App(id)) if !self.stack_open() && !self.menu_open.get() && self.drag.borrow().is_none() => self.app(id),
            _ => None,
        };
        let least = match self.view.borrow().as_ref().map(|v| v.options.previews.as_str()) {
            Some("always") => 1,
            Some("several") => 2,
            _ => usize::MAX,
        };
        match app.filter(|a| a.windows.len() >= least) {
            Some(app) => self.peek_at(&app),
            None if self.hover.get().is_some() => self.close_peek(),
            None => {}
        }
    }

    fn peek_at(&self, app: &App) {
        let same = self.peek.borrow().as_ref().is_some_and(|p| p.is_open() && p.id == app.id && p.windows() == app.windows);
        if same {
            return;
        }
        let anchor = self.anchor(Target::App(app.id));
        let opened = {
            let (view, mut images) = (self.view.borrow(), self.images.borrow_mut());
            let Some(view) = view.as_ref() else { return };
            let icon = images.get_mut(&app.id).and_then(|i| {
                if i.bitmap.is_none() {
                    i.bitmap = view.gfx.bitmap(&i.pixels).ok();
                }
                i.bitmap.clone()
            });
            Peek::open(app, icon, anchor, view.gfx.clone(), &view.theme, &view.monitor)
        };
        self.hide_tooltip();
        match opened {
            Ok(peek) => {
                // The new one is already there when the old one goes.
                let old = self.peek.replace(Some(peek));
                if let Some(old) = old {
                    old.close();
                }
                self.peek_left.set(None);
                unsafe { SetTimer(Some(self.hwnd), TIMER_PEEKING, 60, None) };
            }
            Err(e) => log!("peek: {e}"),
        }
    }

    /// Goes away when the mouse does, but not while it is on its way from the icon to a picture.
    fn watch_peek(&self) {
        let Some(peek) = self.peek.borrow().clone().filter(|p| p.is_open()) else { return self.close_peek() };
        let Some(app) = self.app(peek.id).filter(|a| !a.windows.is_empty()) else { return self.close_peek() };
        if peek.windows() != app.windows {
            self.peek_at(&app);
        }
        let top = self.view.borrow().as_ref().map_or(0, |v| self.home(v).top);
        let p = cursor();
        if self.hover.get() == Some(Target::App(peek.id)) || peek.is_near(p, top) {
            return self.peek_left.set(None);
        }
        let since = self.peek_left.get().unwrap_or_else(Instant::now);
        self.peek_left.set(Some(since));
        // Whoever asked for them with a click has more time to come back, but not after clicking somewhere else.
        let asked = self.click_shows_windows();
        let clicked = || unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
        if since.elapsed() > Duration::from_millis(if asked { 900 } else { 280 }) || asked && clicked() {
            self.close_peek();
        }
    }

    // Auto-hide.

    fn update_auto_hide(&self) {
        unsafe {
            if self.option(|o| o.auto_hide) {
                self.left_at.set(Some(Instant::now()));
                SetTimer(Some(self.hwnd), TIMER_HIDE, 100, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
                self.hide.set(false);
            }
        }
        self.last_frame.set(Instant::now());
        self.invalidate();
    }

    fn in_overview(&self) -> bool {
        // If who shows it fails, its window goes too.
        !self.overview.get().is_invalid() && unsafe { IsWindowVisible(self.overview.get()) }.as_bool()
    }

    /// While every window is seen, or every application, the dock is too, even if it hides or there is a game over it.
    fn is_called(&self) -> bool {
        self.in_overview() || !self.launcher.get().is_invalid() && unsafe { IsWindowVisible(self.launcher.get()) }.as_bool()
    }

    /// The overview or the launcher has come, or has gone if there is no `window`.
    fn on_called(&self, who: &Cell<HWND>, window: HWND) {
        who.set(window);
        self.refresh();
        if self.is_called() {
            // Behind a game, it was not there when the other took its place under the dock.
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = unsafe { SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
        }
        if self.option(|o| o.auto_hide) {
            // They leave together.
            self.left_at.set(Instant::now().checked_sub(Duration::from_secs(1)));
            self.check_auto_hide();
        }
    }

    /// Steps aside for the window that covers it, and stays in sight while none does.
    fn check_auto_hide(&self) {
        let (home, bottom) = match &*self.view.borrow() {
            Some(view) => (self.home(view), view.monitor.rect.bottom),
            None => return,
        };
        let p = cursor();
        // While hidden, only the edge of the screen calls it back.
        let reach = if self.hide.get() { bottom - 2 } else { home.top };
        let pointed = (home.left..home.right).contains(&p.x) && p.y >= reach;
        let hide = if pointed || self.is_called() || self.is_busy() || !is_covered(&home) {
            self.left_at.set(None);
            false
        } else {
            let since = self.left_at.get().unwrap_or_else(Instant::now);
            self.left_at.set(Some(since));
            self.hide.get() || since.elapsed() > Duration::from_millis(400)
        };
        if self.hide.replace(hide) != hide {
            self.hide_tooltip();
            self.last_frame.set(Instant::now());
            self.invalidate();
        }
    }

    /// Something that belongs to it is open, or in the hand of the user.
    fn is_busy(&self) -> bool {
        self.menu_open.get() || self.stack_open() || self.peeking() || self.drag.borrow().is_some() || self.drop_gap.get().is_some() || self.pressed.get().is_some()
    }

    // Monitors.

    /// Only with several of them there is something to follow.
    fn update_pointer(&self) {
        self.away.set(None);
        if self.option(|o| o.follow_mouse) && monitors().len() > 1 {
            unsafe { SetTimer(Some(self.hwnd), TIMER_POINTER, 60, None) };
        } else {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_POINTER) };
        }
    }

    /// Goes to the monitor where the pointer is, once it has been there for a moment.
    fn watch_pointer(&self) {
        const GAME: Duration = Duration::from_millis(1000);
        let p = cursor();
        let Some(now) = self.view.borrow().as_ref().map(|v| v.monitor) else { return };
        if holds(&now, p) {
            // It has come back before the dock was gone.
            if self.going.take().is_some() {
                self.last_frame.set(Instant::now());
                self.invalidate();
            }
            return self.away.set(None);
        }
        if let Some(monitor) = self.going.get().filter(|m| holds(m, p)) {
            // What fills the screen may have hidden it meanwhile, and what is not seen does not move.
            if self.fullscreen.get() {
                self.arrive(monitor);
            }
            return;
        }
        let since = self.away.get().unwrap_or_else(Instant::now);
        self.away.set(Some(since));
        if since.elapsed() < PASSING || self.is_busy() {
            return;
        }
        let Some(monitor) = monitors().into_iter().find(|m| holds(m, p)) else { return };
        // Over a game it would not be seen. It asks again later, and not all the time.
        if !self.is_called() && is_filled(&monitor.rect) {
            return self.away.set(Some(since + GAME));
        }
        self.hide_tooltip();
        if self.fullscreen.get() || self.hidden.get() >= 1.0 {
            return self.arrive(monitor);
        }
        self.going.set(Some(monitor));
        self.last_frame.set(Instant::now());
        self.invalidate();
    }

    /// It is out of sight, and comes up on another monitor.
    fn arrive(&self, monitor: Monitor) {
        self.going.set(None);
        self.away.set(None);
        self.hidden.set(1.0);
        let Some(mut view) = self.view.take() else { return };
        if view.monitor.scale == monitor.scale {
            (view.monitor, view.aside) = (monitor, aside(&monitors(), &monitor));
            self.view.replace(Some(view));
            self.place();
        } else {
            self.dress(view.gfx, view.surface, monitor);
        }
        self.stand_still();
        if self.option(|o| o.auto_hide) {
            // With a window over its place it stays hidden there.
            self.left_at.set(Instant::now().checked_sub(Duration::from_secs(1)));
            self.check_auto_hide();
        }
        self.refresh();
        self.last_frame.set(Instant::now());
        self.invalidate();
    }

    /// Puts each icon where it goes, without moving there.
    fn stand_still(&self) {
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return };
        let mut motions = self.motion.borrow_mut();
        for (target, x) in self.targets(view) {
            let id = match target {
                Target::App(id) | Target::Folder(id) => id,
                _ => RECYCLE_ID,
            };
            if let Some(motion) = motions.get_mut(&id) {
                motion.x = x;
            }
        }
    }

    // System.

    fn rebuild_in(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, ms, None) };
    }

    /// Waits for Windows to end, since it says the same several times.
    fn follow_soon(&self, what: String) {
        self.note(|| format!("Windows says that something changed: {what}"));
        unsafe { SetTimer(Some(self.hwnd), TIMER_FOLLOW, 300, None) };
    }

    fn on_timer(&self, id: usize) {
        let stop = |id| {
            let _ = unsafe { KillTimer(Some(self.hwnd), id) };
        };
        match id {
            TIMER_REFRESH => {
                stop(id);
                self.refresh();
            }
            TIMER_WATCH => {
                if self.attached && ipc::find(ipc::DESKTOP_CLASS).is_none() {
                    log!("desktop is gone");
                    self.close();
                } else {
                    self.refresh();
                }
            }
            TIMER_TOOLTIP => {
                stop(id);
                self.show_tooltip();
            }
            TIMER_REBUILD => {
                stop(id);
                if let Err(e) = self.build() {
                    log!("rebuild: {e}");
                    self.rebuild_in(1000);
                } else {
                    self.paint();
                }
            }
            TIMER_FOLLOW => {
                stop(id);
                self.restyle();
            }
            TIMER_HIDE => self.check_auto_hide(),
            TIMER_PEEKING => self.watch_peek(),
            TIMER_POINTER => self.watch_pointer(),
            _ => {}
        }
    }

    fn on_shell_hook(&self, code: usize, l: LPARAM) {
        const FLASH: usize = (HSHELL_REDRAW | HSHELL_HIGHBIT) as usize;
        if code == FLASH && l.0 != self.active.get().0 as isize {
            self.attention.borrow_mut().insert(l.0);
        }
        self.refresh_soon();
    }

    fn close(&self) {
        unsafe {
            let _ = DeregisterShellHookWindow(self.hwnd);
            let _ = RevokeDragDrop(self.hwnd);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// A square, aligned to whole pixels while it is not being scaled.
fn snap(x: f32, y: f32, size: f32, align: bool) -> RectF {
    if align { rect(x.round(), y.round(), size, size) } else { rect(x, y, size, size) }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if velora_core::win::is_for_an_installer(msg, l) {
            return LRESULT(0);
        }
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dock;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // `main` owns the dock until the message loop ends.
        let dock = &*raw;
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                dock.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => dock.on_move(point_from(l), w.0 & 1 != 0),
            WM_MOUSELEAVE => dock.on_leave(),
            WM_LBUTTONDOWN => dock.on_left_down(point_from(l)),
            WM_LBUTTONUP => dock.on_left_up(point_from(l)),
            WM_MBUTTONUP => {
                if let Some(Target::App(id)) = dock.hit(point_from(l)) {
                    dock.launch(id);
                }
            }
            WM_RBUTTONUP => dock.on_right_click(point_from(l)),
            WM_CAPTURECHANGED => {
                dock.pressed.set(None);
                dock.drag.replace(None);
                dock.invalidate();
            }
            WM_TIMER => dock.on_timer(w.0),
            WM_SETTINGCHANGE if w.0 as u32 != SPI_SETWORKAREA.0 => {
                // Windows only brings the name along when the other program waits for the answer.
                let named = l.0 != 0 && InSendMessage().as_bool();
                let name = if named { PCWSTR(l.0 as *const u16).to_string().unwrap_or_default() } else { String::new() };
                dock.follow_soon(format!("setting {} {name}", w.0));
            }
            WM_DISPLAYCHANGE => dock.follow_soon("screen".into()),
            // On another monitor the scale is another one, which is known before going.
            WM_DPICHANGED if dock.view.borrow().as_ref().is_some_and(|v| v.monitor.scale == (w.0 & 0xFFFF) as f32 / 96.0) => {}
            WM_DPICHANGED => dock.follow_soon("scale".into()),
            WM_CLOSE => {}
            WM_DESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
            }
            MSG_ICON => {
                let loaded = Box::from_raw(l.0 as *mut Loaded);
                if loaded.id == RECYCLE_ID {
                    dock.bin_empty.set(loaded.empty);
                }
                dock.images.borrow_mut().insert(loaded.id, Image { pixels: loaded.pixels, bitmap: None });
                dock.invalidate();
            }
            m if m == ipc::command_message() => {
                if Command::from_wparam(w) == Some(Command::Quit) {
                    dock.close();
                }
            }
            m if m == ipc::config_message() => dock.restyle(),
            m if m == ipc::overview_message() => dock.on_called(&dock.overview, HWND(w.0 as *mut _)),
            m if m == ipc::launcher_message() => dock.on_called(&dock.launcher, HWND(w.0 as *mut _)),
            WM_COPYDATA => {
                let Some([name, id, program]) = ipc::pinned(l) else { return LRESULT(0) };
                dock.apps.borrow_mut().pin_app(&name, &id, &program);
                dock.place();
                dock.request_icons();
                dock.invalidate();
                return LRESULT(1);
            }
            m if m == dock.shell_hook => dock.on_shell_hook(w.0, l),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(left: i32, top: i32, primary: bool) -> Monitor {
        Monitor { rect: RECT { left, top, right: left + 1920, bottom: top + 1080 }, scale: 1.0, primary }
    }

    #[test]
    fn it_goes_where_the_pointer_is() {
        let all = [monitor(0, 0, true), monitor(1920, 0, false)];
        let at = |x: i32, follow: bool, now: Option<usize>| choose(&all, follow, POINT { x, y: 500 }, now.map(|i| all[i])).map(|m| m.rect.left);
        assert_eq!((at(100, true, Some(1)), at(2000, true, Some(0))), (Some(0), Some(1920)));
        // Without following it, always on the main one.
        assert_eq!(at(2000, false, Some(1)), Some(0));
        // In a corner that no monitor has, where it was.
        assert_eq!((at(9000, true, Some(1)), at(9000, true, None)), (Some(1920), Some(0)));
        assert_eq!(choose(&[], true, POINT::default(), None), None);
    }

    #[test]
    fn it_only_slides_out_where_nothing_is_under_it() {
        let (above, main) = (monitor(300, -1080, false), monitor(0, 0, true));
        let beside = monitor(1920, 400, false);
        let all = [main, above, beside];
        assert_eq!(aside(&all, &above), Some(1482));
        assert_eq!((aside(&all, &main), aside(&all, &beside)), (None, None));
    }

    #[test]
    fn icons_go_to_the_side_that_was_chosen() {
        assert_eq!(["left", "center", "right"].map(|a| lead(1000, 300, a)), [0, 350, 700]);
        // Without room to spare there is no side.
        assert_eq!(["left", "center", "right"].map(|a| lead(300, 300, a)), [0, 0, 0]);
        assert_eq!(lead(299, 300, "right"), 0);
    }

    #[test]
    fn the_indicator_has_a_part_for_each_window_up_to_five() {
        let count = |windows| parts(spread(16.0, windows), windows, PART_GAP).len();
        assert_eq!([1, 2, 3, 5, 6, 40].map(count), [1, 2, 3, 5, 5, 5]);
        // One window looks as always, and the parts fill the whole width.
        assert_eq!(parts(spread(6.0, 1), 1, PART_GAP), [(0.0, 6.0)]);
        for windows in 2..=5 {
            for alone in [6.0, 16.0] {
                let whole = spread(alone, windows);
                let (at, wide) = *parts(whole, windows, PART_GAP).last().unwrap();
                assert!((at + wide - whole).abs() < 0.01 && wide >= PART - 0.01, "{windows} {alone}");
            }
        }
        // Hidden by the theme, it stays hidden.
        assert_eq!(spread(0.0, 4), 0.0);
        assert_eq!(parts(3.0, 5, PART_GAP), [(0.0, 3.0)]);
    }
}
