//! The search box: what is typed, what is chosen and what happens then.

use crate::apps::{self, App, Category, Habits};
use crate::files::{self, Files, Found, Kind};
use crate::installed;
use crate::keys;
use crate::page::{self, Act, Filter, Metrics, Page, Picture, Row};
use crate::rank::{Query, matches};
use crate::talk::{self, Hit, Talk};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use velora_core::agents::{self, Agent, Order, State, Task};
use velora_core::shortcuts::now;
use velora_core::anim::{Clock, Glide};
use velora_core::fade;
use velora_core::backdrop::{self, Monitor};
use velora_core::config::Config;
use velora_core::dialog::{self, Question};
use velora_core::field::{Field, Look};
use velora_core::flyout::Flyout;
use velora_core::gfx::{self, Bitmap, Canvas, Font, Gfx, RectF, Surface, bitmap_size, contains, measure, rect};
use velora_core::i18n::{spanish, tr};
use velora_core::ipc::{self, Command, SearchMode};
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::shell::images::ImageLoader;
use velora_core::tasks::take_foreground;
use velora_core::theme::{self, Color, Theme};
use velora_core::win::*;
use velora_core::{clipboard, config, log, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE;
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

const MSG_IMAGE: u32 = WM_APP + 1;
const MSG_APPS: u32 = WM_APP + 2;
const MSG_FILES: u32 = WM_APP + 3;

const TIMER_CARET: usize = 1;
const TIMER_WATCH: usize = 2;
const TIMER_REBUILD: usize = 3;
const TIMER_SPIN: usize = 4;

/// Modes with a button, from left to right.
const MODES: [(SearchMode, char); 3] =
    [(SearchMode::Apps, '\u{F0E2}'), (SearchMode::Files, '\u{E8B7}'), (SearchMode::Ai, '\u{F4A5}')];

/// How hard an agent thinks, with its names in English and Spanish.
const EFFORTS: [(&str, &str, &str); 5] = [
    ("low", "Low", "Bajo"),
    ("medium", "Medium", "Medio"),
    ("high", "High", "Alto"),
    ("xhigh", "Very high", "Muy alto"),
    ("max", "Greatest", "Máximo"),
];

struct Fonts {
    field: Font,
    title: Font,
    text: Font,
    small: Font,
    label: Font,
    heading: Font,
    glyph: Font,
    big_glyph: Font,
    talk: talk::Look,
}

struct View {
    gfx: Rc<Gfx>,
    theme: Theme,
    config: Config,
    monitor: Monitor,
    surface: Surface,
    material: Material,
    applied: Applied,
    fonts: Fonts,
    size: Cell<(i32, i32)>,
}

/// Something that reacts to the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    Field,
    Mode(SearchMode),
    /// `None` shows everything.
    Chip(Option<Filter>),
    Options,
    Agent,
    Model,
    Folder,
    /// Leaves the conversation.
    Back,
    Stop,
    Talk,
    Row(usize),
    Scrollbar,
}

/// The application, or none for a file; the name and size of its picture; and whether only the icon will do.
type Missing = (Option<usize>, (String, u32), bool);

pub struct Window {
    pub hwnd: HWND,
    /// Started by Velora Desktop, and closes with it.
    attached: bool,
    view: RefCell<Option<View>>,
    field: RefCell<Field>,
    mode: Cell<SearchMode>,
    /// The dock knows that the launcher is here.
    told: Cell<bool>,
    filter: Cell<Option<Filter>>,
    open: Cell<bool>,
    /// A menu or a question of ours has the keyboard.
    busy: Cell<bool>,
    before: Cell<HWND>,
    apps: RefCell<Vec<App>>,
    /// When they were last read, and whether Windows tells when they change.
    listed: Cell<Instant>,
    watched: Cell<bool>,
    habits: Habits,
    files: Files,
    turn: Cell<u64>,
    found: RefCell<Vec<Found>>,
    kinds: RefCell<HashSet<Kind>>,
    tasks: RefCell<Vec<Task>>,
    agents: RefCell<Vec<Agent>>,
    /// Chosen for the next task only.
    agent: RefCell<Option<String>>,
    folder: RefCell<Option<String>>,
    page: RefCell<Page>,
    /// The conversation on screen.
    talk: RefCell<Option<Talk>>,
    over: RefCell<Option<Hit>>,
    selected: Cell<Option<usize>>,
    zones: RefCell<Vec<(RectF, Zone)>>,
    hover: Cell<Option<Zone>>,
    pointer: Cell<POINT>,
    pressed: Cell<Option<Zone>>,
    scroll: Cell<f32>,
    goal: Cell<f32>,
    glide: Glide,
    clock: Clock,
    images: RefCell<HashMap<(String, u32), Bitmap>>,
    /// Pictures missing in this frame, in reading order.
    missing: RefCell<Vec<Missing>>,
    requested: RefCell<HashSet<(String, u32)>>,
    loader: ImageLoader,
    lit: Cell<bool>,
    history: RefCell<Vec<String>>,
}

fn web_address(engine: &str, text: &str) -> Option<(&'static str, String)> {
    let (name, base) = match engine {
        "google" => ("Google", "https://www.google.com/search?q="),
        "bing" => ("Bing", "https://www.bing.com/search?q="),
        "duckduckgo" => ("DuckDuckGo", "https://duckduckgo.com/?q="),
        _ => return None,
    };
    let encoded: String = text
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect();
    Some((name, base.to_owned() + &encoded))
}

impl Window {
    pub fn start(attached: bool) -> Result<Rc<Self>> {
        register_class(ipc::SEARCH_CLASS, WNDCLASS_STYLES(CS_DBLCLKS.0), Some(wndproc));
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let area = RECT { left: 0, top: 0, right: 1, bottom: 1 };
        let hwnd = create_window(ipc::SEARCH_CLASS, "Search", ex, WS_POPUP, area, None)?;
        let window = Rc::new(Self {
            hwnd,
            attached,
            view: RefCell::default(),
            field: RefCell::default(),
            mode: Cell::new(SearchMode::Everything),
            told: Cell::default(),
            filter: Cell::default(),
            open: Cell::default(),
            busy: Cell::default(),
            before: Cell::default(),
            apps: RefCell::default(),
            listed: Cell::new(Instant::now()),
            watched: Cell::default(),
            habits: Habits::load(),
            files: Files::new(hwnd, MSG_FILES),
            turn: Cell::default(),
            found: RefCell::default(),
            kinds: RefCell::default(),
            tasks: RefCell::default(),
            agents: RefCell::default(),
            agent: RefCell::default(),
            folder: RefCell::default(),
            page: RefCell::default(),
            talk: RefCell::default(),
            over: RefCell::default(),
            selected: Cell::default(),
            zones: RefCell::default(),
            hover: Cell::default(),
            pointer: Cell::default(),
            pressed: Cell::default(),
            scroll: Cell::default(),
            goal: Cell::default(),
            glide: Glide::default(),
            clock: Clock::default(),
            images: RefCell::default(),
            missing: RefCell::default(),
            requested: RefCell::default(),
            loader: ImageLoader::new(hwnd, MSG_IMAGE, 2),
            lit: Cell::new(true),
            history: RefCell::default(),
        });
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&window) as isize) };
        // Everything slow happens now, so that the first time opens as fast as the rest.
        window.dress(backdrop::monitors()[0])?;
        apps::load(hwnd, MSG_APPS);
        let target = hwnd.0 as isize;
        window.watched.set(installed::watch(move || apps::load(HWND(target as *mut _), MSG_APPS)));
        window.files.refresh(&window.config(|c| c.search.folders.clone()));
        if attached {
            unsafe { SetTimer(Some(hwnd), TIMER_WATCH, 2000, None) };
        }
        keys::listen(hwnd);
        Ok(window)
    }

    fn config<T: Default>(&self, read: impl Fn(&Config) -> T) -> T {
        self.view.borrow().as_ref().map(|v| read(&v.config)).unwrap_or_default()
    }

    /// Creates everything that depends on the theme and the monitor.
    fn dress(&self, monitor: Monitor) -> Result<()> {
        let old = self.view.take();
        let gfx = match old {
            Some(old) => old.gfx.clone(),
            None => Rc::new(Gfx::new()?),
        };
        let (theme, config) = (Theme::load(theme::Surface::System), Config::load());
        velora_core::menu::follow(&theme);
        let (s, look) = (monitor.scale, &theme.search);
        let material = Material::new(self.hwnd);
        let applied = material.apply(&theme, &look.material, Shape::Floating(look.radius), s);
        let (font, icons) = (&theme.fonts.text, &theme.fonts.icons);
        let fonts = Fonts {
            field: gfx.font(font, look.font_size * s, gfx::REGULAR)?,
            title: gfx.font(font, (look.text_size + 2.0) * s, gfx::REGULAR)?,
            text: gfx.font(font, look.text_size * s, gfx::REGULAR)?,
            small: gfx.font(font, (look.text_size - 1.5) * s, gfx::REGULAR)?,
            label: gfx.label_font(font, theme.launcher.text_size * s)?,
            heading: gfx.font(font, (look.text_size - 1.0) * s, gfx::SEMIBOLD)?,
            glyph: gfx.font(icons, (look.text_size + 3.0) * s, gfx::REGULAR)?,
            big_glyph: gfx.font(icons, (look.font_size + 1.0) * s, gfx::REGULAR)?,
            talk: talk::Look::new(&gfx, &theme, s)?,
        };
        let surface = Surface::new(&gfx, self.hwnd, 1, 1, true)?;
        let view = View { gfx, theme, config, monitor, surface, material, applied, fonts, size: Cell::default() };
        self.view.replace(Some(view));
        // Laid out with the old fonts.
        if let Some(talk) = &mut *self.talk.borrow_mut() {
            *talk = Talk::new(talk.id);
        }
        Ok(())
    }

    fn redress(&self, new_device: bool) {
        let monitor = self.view.borrow().as_ref().map(|v| v.monitor).unwrap_or_else(|| backdrop::monitors()[0]);
        if new_device {
            self.view.take();
            self.images.borrow_mut().clear();
            self.requested.borrow_mut().clear();
        }
        if let Err(e) = self.dress(monitor) {
            log!("search: {e}");
            unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, 500, None) };
            return;
        }
        self.rebuild();
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    // Opening and closing.

    fn toggle(&self, mode: SearchMode) {
        if self.open.get() && !self.busy.get() && (self.mode.get() == mode || mode == SearchMode::Everything) {
            return self.hide(true);
        }
        self.show(mode);
    }

    fn show(&self, mode: SearchMode) {
        let was_open = self.open.replace(true);
        if !was_open {
            self.before.set(unsafe { GetForegroundWindow() });
            self.field.borrow_mut().clear();
            let p = cursor();
            let monitors = backdrop::monitors();
            let holds = |m: &&Monitor| (m.rect.left..m.rect.right).contains(&p.x) && (m.rect.top..m.rect.bottom).contains(&p.y);
            let monitor = *monitors.iter().find(holds).unwrap_or(&monitors[0]);
            if self.view.borrow().as_ref().is_none_or(|v| v.monitor != monitor)
                && let Err(e) = self.dress(monitor)
            {
                log!("search: {e}");
            }
            self.tasks.replace(agents::tasks());
            self.agents.replace(agents::installed());
            self.agent.take();
            self.folder.take();
            self.talk.take();
            self.found.borrow_mut().clear();
            self.kinds.borrow_mut().clear();
            // What was saved since the last time is noticed without making anyone wait. The applications are already
            // up to date, unless something moved without a trace in the Start menu.
            if !self.watched.get() || self.listed.get().elapsed() > Duration::from_secs(1800) {
                apps::load(self.hwnd, MSG_APPS);
            }
            self.files.refresh(&self.config(|c| c.search.folders.clone()));
        }
        self.pointer.set(cursor());
        self.enter(mode);
        unsafe {
            if !was_open {
                self.paint();
                fade::appear(self.hwnd, (0, 0));
                let _ = ShowWindow(self.hwnd, SW_SHOW);
                SetTimer(Some(self.hwnd), TIMER_CARET, GetCaretBlinkTime().clamp(200, 2000), None);
                SetTimer(Some(self.hwnd), TIMER_SPIN, 60, None);
            }
        }
        self.tell_dock();
        take_foreground(self.hwnd);
    }

    /// The dock is on screen while the launcher is.
    fn tell_dock(&self) {
        // Its window has to be there by then: the dock looks at it.
        let here = self.open.get() && self.mode.get() == SearchMode::Apps && unsafe { IsWindowVisible(self.hwnd) }.as_bool();
        if self.told.replace(here) != here {
            let window = if here { self.hwnd.0 as usize } else { 0 };
            ipc::post(ipc::DOCK_CLASS, ipc::launcher_message(), WPARAM(window), LPARAM(0));
        }
    }

    /// `back`: gives the keyboard back to the window the user was in.
    fn hide(&self, back: bool) {
        if !self.open.replace(false) {
            return;
        }
        let text = self.field.borrow().text().trim().to_owned();
        if !text.is_empty() {
            let mut history = self.history.borrow_mut();
            history.retain(|t| *t != text);
            history.push(text);
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_CARET);
            let _ = KillTimer(Some(self.hwnd), TIMER_SPIN);
            if back && !self.before.get().is_invalid() {
                let _ = SetForegroundWindow(self.before.get());
            }
            fade::recede(self.hwnd);
        }
        self.tell_dock();
        // A month of thumbnails is not worth keeping.
        if self.images.borrow().len() > 700 {
            self.images.borrow_mut().clear();
            self.requested.borrow_mut().clear();
        }
    }

    fn enter(&self, mode: SearchMode) {
        self.mode.set(mode);
        self.filter.set(None);
        self.talk.take();
        if mode == SearchMode::Ai {
            self.prepare();
        }
        self.changed();
        self.tell_dock();
    }

    /// Gets the agent ready while the user is still writing.
    fn prepare(&self) {
        if let Some(agent) = self.preferred() {
            agents::send(&Order::Prepare { agent: agent.id.to_owned(), folder: self.work_folder() });
        }
    }

    // Conversations.

    fn task(&self, id: u64) -> Option<Task> {
        self.tasks.borrow().iter().find(|t| t.id == id).cloned()
    }

    fn agent_name(&self, id: &str) -> String {
        self.agents.borrow().iter().find(|a| a.id == id).map_or(id.to_owned(), |a| a.name.to_owned())
    }

    /// Opens a conversation, showing what the user has just said if it is a new one.
    fn open_talk(&self, id: u64, said: Option<&str>) {
        let mut talk = Talk::new(id);
        if let Some(text) = said {
            talk.say(text);
        }
        self.mode.set(SearchMode::Ai);
        self.filter.set(None);
        self.field.borrow_mut().clear();
        self.talk.replace(Some(talk));
        self.scroll.set(0.0);
        self.goal.set(0.0);
        self.selected.set(None);
        self.rebuild();
        // It begins where it was left: at the end.
        self.to_bottom();
        self.scroll.set(self.goal.get());
        self.noticed();
        self.tell_dock();
    }

    /// The user is looking at how it ended.
    fn noticed(&self) {
        let Some(id) = self.talk.borrow().as_ref().map(|t| t.id) else { return };
        if self.open.get() && self.task(id).is_some_and(|t| !t.state.is_open() && !t.seen) {
            agents::send(&Order::Seen { id });
        }
    }

    fn say(&self, text: &str) {
        let Some(id) = self.talk.borrow().as_ref().map(|t| t.id) else { return };
        agents::send(&Order::Say { id, text: text.to_owned() });
        if let Some(talk) = &mut *self.talk.borrow_mut() {
            talk.say(text);
        }
        self.field.borrow_mut().clear();
        self.rebuild();
        self.to_bottom();
    }

    /// The conversation grew, or its task changed.
    fn follow(&self) {
        if self.talk.borrow().is_none() {
            return;
        }
        let bottom = self.at_bottom();
        if let Some(talk) = &mut *self.talk.borrow_mut() {
            talk.follow();
        }
        self.rebuild();
        // Whoever went back to read something is not dragged down again.
        if bottom {
            self.to_bottom();
        }
        self.noticed();
    }

    /// Height of the list and of what of it can be seen.
    fn extent(&self) -> (f32, f32) {
        let view = self.view.borrow();
        let room = view.as_ref().map_or(0.0, |v| v.size.get().1 as f32 - self.top(v));
        (self.length(), room)
    }

    fn length(&self) -> f32 {
        self.talk.borrow().as_ref().map_or_else(|| self.page.borrow().height, |t| t.height)
    }

    fn at_bottom(&self) -> bool {
        let (length, room) = self.extent();
        self.goal.get() >= length - room - 4.0
    }

    fn to_bottom(&self) {
        let (length, room) = self.extent();
        self.goal.set((length - room).max(0.0));
        self.clock.wake();
        self.invalidate();
    }

    fn act(&self, hit: Hit) {
        let Some(id) = self.talk.borrow().as_ref().map(|t| t.id) else { return };
        match hit {
            Hit::Steps(item) => {
                if let Some(talk) = &mut *self.talk.borrow_mut() {
                    talk.toggle(item);
                }
                self.rebuild();
            }
            Hit::Decide { ask, allow, always } => {
                agents::send(&Order::Decide { id, ask, allow, always });
            }
            Hit::Copy(text) => {
                let _ = clipboard::set_text(self.hwnd, &text);
            }
            Hit::Link(address) => {
                self.hide(false);
                process::open(None, &address, "");
            }
        }
    }

    // Contents.

    /// The text, the mode or the filter changed.
    fn changed(&self) {
        self.lit.set(true);
        if self.talk.borrow().is_some() {
            return self.invalidate();
        }
        self.scroll.set(0.0);
        self.goal.set(0.0);
        let text = self.field.borrow().text().to_owned();
        let query = Query::new(&text);
        let mode = self.mode.get();
        let wanted = mode == SearchMode::Files || (mode == SearchMode::Everything && !query.is_empty());
        if wanted {
            let kind = match self.filter.get() {
                Some(Filter::Kind(kind)) => Some(kind),
                _ => None,
            };
            // Shown together with the applications when it answers, a few milliseconds from now.
            self.turn.set(self.turn.get() + 1);
            self.files.request(self.turn.get(), query, kind);
        } else {
            self.rebuild();
        }
    }

    fn metrics(&self, view: &View) -> Metrics {
        let s = view.monitor.scale;
        let (look, launcher) = (&view.theme.search, &view.theme.launcher);
        let apps = self.mode.get() == SearchMode::Apps;
        Metrics {
            width: ((if apps { launcher.width } else { look.width }) * s).round(),
            row: (look.row_height * s).round(),
            big: ((look.row_height + 16.0) * s).round(),
            heading: (34.0 * s).round(),
            cell: ((launcher.cell_width * s).round(), ((launcher.icon_size + launcher.text_size * 2.9 + 28.0) * s).round()),
            edge: (8.0 * s).round(),
        }
    }

    fn preferred(&self) -> Option<Agent> {
        let agents = self.agents.borrow();
        let chosen = self.agent.borrow().clone();
        let chosen = chosen.and_then(|id| agents.iter().find(|a| a.id == id).cloned());
        chosen.or_else(|| agents::preferred(&self.view.borrow().as_ref()?.config.ai, &agents))
    }

    fn work_folder(&self) -> String {
        let chosen = self.folder.borrow().clone();
        chosen.unwrap_or_else(|| self.view.borrow().as_ref().map_or(String::new(), |v| agents::default_folder(&v.config.ai)))
    }

    fn rebuild(&self) {
        let selected = self.selected.get();
        let agent = self.preferred();
        let text = self.field.borrow().text().to_owned();
        let view = self.view.borrow();
        let Some(v) = view.as_ref() else { return };
        let metrics = self.metrics(v);
        let (apps, found, tasks) = (self.apps.borrow(), self.found.borrow(), self.tasks.borrow());
        let agent = agent.as_ref().map(|a| a.name);
        let name = |id: &str| self.agent_name(id);
        let sections = match self.mode.get() {
            SearchMode::Everything if Query::new(&text).is_empty() => page::open_tasks(&tasks, name),
            mode @ (SearchMode::Everything | SearchMode::Files) => {
                let everything = mode == SearchMode::Everything;
                let web = web_address(&v.config.search.web, "").map(|(name, _)| name);
                if !everything && Query::new(&text).is_empty() {
                    let rows = found.iter().map(page::file_row).collect();
                    let recent = page::Section { title: tr("Recent", "Recientes").into(), grid: false, rows };
                    if found.is_empty() { Vec::new() } else { vec![recent] }
                } else {
                    {
                        let (habits, with_apps) = (&self.habits, everything);
                        let from = page::Sources { apps: &apps, habits, found: &found, with_apps, agent, web };
                        page::results(&text, &from, self.filter.get())
                    }
                }
            }
            SearchMode::Apps => {
                let options = &v.config.launcher;
                let grid = options.layout != "list";
                page::launcher(&text, &apps, &self.habits, self.filter.get(), grid, options.group != "name", metrics.columns())
            }
            SearchMode::Ai => page::assistant(&text, &tasks, agent, name),
        };
        let page = Page::new(sections, &metrics);
        // Looking at everything there is, nothing is chosen until the user does.
        if self.talk.borrow().is_some() {
            self.lay_talk(v);
            drop((apps, found, tasks));
            self.fit(v);
            return self.invalidate();
        }
        let browsing = text.trim().is_empty();
        let count = page.placed.len();
        self.selected.set(if browsing { selected.filter(|i| *i < count && self.scroll.get() > 0.0) } else { (count > 0).then_some(0) });
        self.page.replace(page);
        drop((apps, found, tasks));
        self.fit(v);
        self.invalidate();
    }

    fn lay_talk(&self, v: &View) {
        let Some(talk) = &mut *self.talk.borrow_mut() else { return };
        let s = v.monitor.scale;
        let task = self.tasks.borrow().iter().find(|t| t.id == talk.id).cloned();
        let agent = task.as_ref().map(|t| self.agent_name(&t.agent)).or(self.preferred().map(|a| a.name.to_owned()));
        let width = self.metrics(v).width - 2.0 * (22.0 * s).round();
        if let Err(e) = talk.arrange(&v.gfx, &v.fonts.talk, width, task.as_ref(), &agent.unwrap_or_default()) {
            log!("conversation: {e}");
        }
    }

    fn chips_shown(&self) -> bool {
        let text = self.field.borrow();
        match self.mode.get() {
            SearchMode::Apps => !self.apps.borrow().is_empty(),
            SearchMode::Ai => true,
            SearchMode::Files => !self.kinds.borrow().is_empty(),
            SearchMode::Everything => !Query::new(text.text()).is_empty() && !self.kinds.borrow().is_empty(),
        }
    }

    /// Top of the list, in pixels.
    fn top(&self, view: &View) -> f32 {
        let s = view.monitor.scale;
        let bar = (view.theme.search.bar_height * s).round();
        bar + if self.chips_shown() { (44.0 * s).round() } else { 0.0 }
    }

    /// Gives the window the size of its contents.
    fn fit(&self, view: &View) {
        let s = view.monitor.scale;
        let m = view.monitor.rect;
        let w = self.metrics(view).width.min(width(&m) as f32 * 0.96);
        let tall = height(&m) as f32;
        let top = self.top(view);
        let length = self.length();
        let most = if self.talk.borrow().is_some() { view.theme.talk.height } else { view.theme.launcher.height };
        let limit = (most * s).min(tall * 0.8);
        let h = if self.mode.get() == SearchMode::Apps { limit } else { (top + length).min(limit) }.round();
        // The box stays where it is whatever there is under it.
        let y = m.top + (tall * 0.2).min((tall - limit) / 2.0) as i32;
        let x = (m.left + m.right - w as i32) / 2;
        let size = (w as i32, h as i32);
        if view.size.replace(size) != size {
            if let Err(e) = view.surface.resize(size.0 as u32, size.1 as u32) {
                log!("search: {e}");
            }
            view.material.resize(w, h);
        }
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, size.0, size.1, SWP_NOZORDER | SWP_NOACTIVATE) };
        let last = (length - (h - top)).max(0.0);
        self.goal.set(self.goal.get().clamp(0.0, last));
        self.scroll.set(self.scroll.get().clamp(0.0, last));
    }

    fn select(&self, index: Option<usize>) {
        self.selected.set(index);
        let view = self.view.borrow();
        let page = self.page.borrow();
        if let (Some(view), Some((r, ..))) = (view.as_ref(), index.and_then(|i| page.placed.get(i))) {
            let room = view.size.get().1 as f32 - self.top(view);
            let heading = self.metrics(view).heading;
            // The first line brings its title along.
            let above = if r.top <= heading + 1.0 { 0.0 } else { r.top };
            let goal = self.goal.get().min(above).max(r.bottom + 8.0 * view.monitor.scale - room);
            self.goal.set(goal.clamp(0.0, (page.height - room).max(0.0)));
            self.clock.wake();
        }
        self.invalidate();
    }

    fn step(&self, key: VIRTUAL_KEY) {
        let page = self.page.borrow();
        let count = page.placed.len();
        if count == 0 {
            return;
        }
        let next = match (self.selected.get(), key) {
            (None, VK_UP) => None,
            (None, _) => Some(0),
            (Some(i), VK_DOWN) => Some(page.vertical(i, true)),
            (Some(i), VK_UP) => {
                let up = page.vertical(i, false);
                if up == i && self.field.borrow().is_empty() { None } else { Some(up) }
            }
            (Some(i), VK_LEFT) => Some(i.saturating_sub(1)),
            (Some(i), VK_RIGHT) => Some((i + 1).min(count - 1)),
            (Some(i), VK_NEXT) => Some((0..6).fold(i, |i, _| page.vertical(i, true))),
            (Some(i), VK_PRIOR) => Some((0..6).fold(i, |i, _| page.vertical(i, false))),
            (at, _) => at,
        };
        drop(page);
        self.select(next);
    }

    // Actions.

    fn row(&self, index: usize) -> Option<Row> {
        self.page.borrow().row(index).cloned()
    }

    /// `quiet`: starts a task without opening its conversation.
    fn run(&self, act: Act, quiet: bool) {
        match act {
            Act::App(i) => {
                let Some(app) = self.apps.borrow().get(i).cloned() else { return };
                if app.store && !process::explorer_is_shell() {
                    return self.needs_windows(&app);
                }
                self.hide(false);
                apps::open(&app);
                self.habits.opened(&app);
            }
            Act::File(found) => {
                self.hide(false);
                if found.kind == Kind::Folder {
                    process::open_folder(&found.path);
                } else {
                    process::open(None, &found.path, "");
                }
            }
            Act::Answer(text) => {
                let _ = clipboard::set_text(self.hwnd, &text);
                self.hide(true);
            }
            Act::Web(text) => {
                if let Some((_, address)) = web_address(&self.config(|c| c.search.web.clone()), text.trim()) {
                    self.hide(false);
                    process::open(None, &address, "");
                }
            }
            Act::Ask(text) => {
                let Some(agent) = self.preferred() else { return };
                let (id, agent, folder) = (agents::now(), agent.id.to_owned(), self.work_folder());
                agents::send(&Order::New { id, agent, prompt: text.trim().to_owned(), folder });
                if quiet {
                    // It shows up in the list as soon as it starts.
                    self.field.borrow_mut().clear();
                    self.enter(SearchMode::Ai);
                } else {
                    self.open_talk(id, Some(text.trim()));
                }
            }
            Act::Task(task) => self.open_talk(task.id, None),
            Act::Setting(i) => {
                let entry = &velora_core::settings::entries()[i];
                self.hide(false);
                process::open_setting(entry.page, &entry.target);
            }
        }
    }

    /// Asks with a window of ours, without closing the box because of it.
    fn held<T>(&self, ask: impl FnOnce() -> T) -> T {
        self.busy.set(true);
        let answer = ask();
        self.busy.set(false);
        answer
    }

    fn scene(&self) -> Option<(Rc<Gfx>, Theme, Monitor)> {
        self.view.borrow().as_ref().map(|v| (v.gfx.clone(), v.theme.clone(), v.monitor))
    }

    fn needs_windows(&self, app: &App) {
        let Some((gfx, theme, monitor)) = self.scene() else { return };
        let title = if spanish() { format!("{} necesita el escritorio de Windows", app.name) } else { format!("{} needs the Windows desktop", app.name) };
        let question = Question {
            glyph: '\u{E7F4}',
            title: &title,
            text: &velora_core::shortcuts::way_back(tr("You can switch now and come back with Ctrl+Alt+Shift+V.", "Puedes cambiar ahora y volver con Ctrl+Alt+Mayús+V.")),
            accept: tr("Switch", "Cambiar"),
            danger: false,
        };
        if self.held(|| dialog::ask(&question, &gfx, &theme, &monitor)) {
            self.hide(false);
            ipc::send(ipc::DESKTOP_CLASS, Command::UseExplorer);
        } else {
            take_foreground(self.hwnd);
        }
    }

    fn reveal(&self, row: &Row) {
        let path = match &row.act {
            Act::File(found) => found.path.clone(),
            Act::App(i) => self.apps.borrow()[*i].target.clone(),
            _ => return,
        };
        if !path.is_empty() {
            self.hide(false);
            process::reveal(&path);
        }
    }

    fn copy(&self, row: &Row) -> bool {
        let text = match &row.act {
            Act::File(found) => found.path.clone(),
            Act::Answer(text) => text.clone(),
            Act::App(i) => self.apps.borrow()[*i].name.clone(),
            _ => return false,
        };
        clipboard::set_text(self.hwnd, &text).is_ok()
    }

    fn menu(&self, menu: &Flyout, at: POINT) -> Option<u32> {
        let (gfx, theme, monitor) = self.scene()?;
        self.held(|| menu.show(at, &gfx, &theme, &monitor))
    }

    fn row_menu(&self, index: usize, at: POINT) {
        const OPEN: u32 = 1;
        const REVEAL: u32 = 2;
        const COPY: u32 = 3;
        const ADMIN: u32 = 4;
        const PIN: u32 = 5;
        const STOP: u32 = 6;
        const FORGET: u32 = 7;
        const CATEGORY: u32 = 100;
        let Some(row) = self.row(index) else { return };
        self.select(Some(index));
        let mut menu = Flyout::new();
        menu.item(OPEN, '\u{E8A7}', tr("Open", "Abrir"));
        let mut app = None;
        match &row.act {
            Act::App(i) => {
                let found = self.apps.borrow()[*i].clone();
                let mut categories = Flyout::new();
                for (n, category) in Category::ALL.into_iter().enumerate() {
                    let mark = if category == found.category { '\u{E73E}' } else { ' ' };
                    categories.item(CATEGORY + n as u32, mark, category.name());
                }
                menu.item(ADMIN, '\u{E7EF}', tr("Run as administrator", "Ejecutar como administrador"))
                    .when(!found.target.is_empty())
                    .item(REVEAL, '\u{E8B7}', tr("Open file location", "Abrir ubicación del archivo"))
                    .when(!found.target.is_empty())
                    .separator()
                    .item(PIN, '\u{E840}', tr("Keep in Dock", "Mantener en el Dock"))
                    // What is part of this box has its button there already.
                    .when(found.own().is_none_or(|c| c.mode.is_none()))
                    .submenu('\u{E8FD}', tr("Category", "Categoría"), categories);
                app = Some(found);
            }
            Act::File(_) => {
                menu.item(REVEAL, '\u{E8B7}', tr("Show in Files", "Mostrar en Files"))
                    .hint(&now("search", "Ctrl+Enter"))
                    .separator()
                    .item(COPY, '\u{E8C8}', tr("Copy path", "Copiar ruta"))
                    .hint(&now("search", "Ctrl+C"));
            }
            Act::Task(task) => {
                menu.separator();
                if !task.state.is_open() {
                    menu.item(FORGET, '\u{E74D}', tr("Remove from the list", "Quitar de la lista"));
                } else {
                    menu.item(STOP, '\u{E71A}', tr("Stop", "Detener"));
                }
            }
            Act::Answer(_) => {
                menu.item(COPY, '\u{E8C8}', tr("Copy", "Copiar")).hint(&now("search", "Ctrl+C"));
            }
            _ => {}
        }
        let task = match &row.act {
            Act::Task(task) => task.id,
            _ => 0,
        };
        match self.menu(&menu, at) {
            Some(OPEN) => self.run(row.act, false),
            Some(REVEAL) => self.reveal(&row),
            Some(COPY) => {
                self.copy(&row);
            }
            Some(ADMIN) => {
                if let Some(app) = app {
                    self.hide(false);
                    process::open_as_administrator(&app.launch());
                    self.habits.opened(&app);
                }
            }
            Some(PIN) => {
                if let Some(app) = app {
                    ipc::pin_to_dock(&app.name, app.pin(), &app.target);
                }
            }
            Some(STOP) => {
                agents::send(&Order::Stop { id: task });
            }
            Some(FORGET) => {
                agents::send(&Order::Forget { id: task });
            }
            Some(id) if id >= CATEGORY => {
                if let (Some(app), Some(category)) = (app, Category::ALL.get((id - CATEGORY) as usize)) {
                    self.habits.classify(&app, *category);
                    self.habits.apply(&mut self.apps.borrow_mut());
                    self.rebuild();
                }
            }
            _ => {}
        }
    }

    fn to_screen(&self, r: RectF) -> POINT {
        let mut p = POINT { x: r.left as i32, y: r.bottom as i32 + 4 };
        let _ = unsafe { ClientToScreen(self.hwnd, &mut p) };
        p
    }

    fn agent_menu(&self, at: RectF) {
        let agents = self.agents.borrow().clone();
        let current = self.preferred();
        let mut menu = Flyout::new();
        for (i, agent) in agents.iter().enumerate() {
            let mark = if current.as_ref() == Some(agent) { '\u{E73E}' } else { ' ' };
            menu.item(i as u32 + 1, mark, agent.name);
        }
        if let Some(agent) = self.menu(&menu, self.to_screen(at)).and_then(|id| agents.get(id as usize - 1)) {
            self.agent.replace(Some(agent.id.to_owned()));
            self.prepare();
            self.rebuild();
        }
    }

    /// Model and effort in a few words.
    fn model_name(&self, agent: &str) -> String {
        let options = self.config(|c| Some(c.ai.clone()));
        let Some(options) = options else { return String::new() };
        let model = options.model(agent).map(|id| {
            agents::models(agent).into_iter().find(|(m, _)| m == id).map_or(id.to_owned(), |(_, name)| name)
        });
        let effort = EFFORTS.iter().find(|(id, ..)| *id == options.effort).map(|(_, en, es)| tr(en, es));
        match (model, effort) {
            (Some(model), Some(effort)) => format!("{model} · {effort}"),
            (Some(model), None) => model,
            (None, Some(effort)) => effort.to_owned(),
            (None, None) => tr("Its model", "Su modelo").to_owned(),
        }
    }

    fn model_menu(&self, at: RectF) {
        const OWN: u32 = 1;
        const EFFORT: u32 = 500;
        const SETTINGS: u32 = 900;
        let (Some(agent), Some(options)) = (self.preferred(), self.config(|c| Some(c.ai.clone()))) else { return };
        let models = agents::models(agent.id);
        let mark = |on: bool| if on { '\u{E73E}' } else { ' ' };
        let mut menu = Flyout::new();
        menu.heading(tr("Model", "Modelo"));
        menu.item(OWN, mark(options.model(agent.id).is_none()), tr("The one it has set", "El que tenga puesto"));
        for (i, (id, name)) in models.iter().take(24).enumerate() {
            menu.item(OWN + 1 + i as u32, mark(options.model(agent.id) == Some(id)), name);
        }
        let mut efforts = Flyout::new();
        efforts.item(EFFORT, mark(options.effort == "own"), tr("As it is set", "El que tenga puesto"));
        for (i, (id, en, es)) in EFFORTS.iter().enumerate() {
            efforts.item(EFFORT + 1 + i as u32, mark(options.effort == *id), tr(en, es));
        }
        menu.separator().submenu('\u{EC4A}', tr("Effort", "Esfuerzo"), efforts);
        menu.separator().item(SETTINGS, '\u{E713}', tr("Settings…", "Configuración…"));
        let path = velora_core::config::AiOptions::model_path(agent.id);
        match self.menu(&menu, self.to_screen(at)) {
            Some(OWN) => config::set(&path, "".into()),
            Some(SETTINGS) => {
                self.hide(false);
                process::open_velora_settings("ai");
                return;
            }
            Some(EFFORT) => config::set("ai.effort", "own".into()),
            Some(id) if id > EFFORT => config::set("ai.effort", EFFORTS[(id - EFFORT - 1) as usize].0.into()),
            Some(id) => config::set(&path, models[(id - OWN - 1) as usize].0.as_str().into()),
            None => {}
        }
        take_foreground(self.hwnd);
    }

    fn folder_menu(&self, at: RectF) {
        const CHOOSE: u32 = 1000;
        let own = self.view.borrow().as_ref().map_or(String::new(), |v| agents::default_folder(&v.config.ai));
        let mut folders = vec![own];
        for task in self.tasks.borrow().iter() {
            if folders.len() < 7 && !folders.contains(&task.folder) && PathBuf::from(&task.folder).is_dir() {
                folders.push(task.folder.clone());
            }
        }
        let current = self.work_folder();
        let mut menu = Flyout::new();
        for (i, folder) in folders.iter().enumerate() {
            let mark = if *folder == current { '\u{E73E}' } else { '\u{E8B7}' };
            menu.item(i as u32 + 1, mark, &files::shorten(folder));
        }
        menu.separator().item(CHOOSE, '\u{E838}', tr("Another folder…", "Otra carpeta…"));
        let chosen = match self.menu(&menu, self.to_screen(at)) {
            Some(CHOOSE) => self.held(|| velora_core::shell::choose_folder(self.hwnd)),
            Some(id) => folders.get(id as usize - 1).cloned(),
            None => None,
        };
        if chosen.is_some() {
            self.folder.replace(chosen);
            self.prepare();
        }
        take_foreground(self.hwnd);
        self.rebuild();
    }

    fn options_menu(&self, at: RectF) {
        let (grid, category) = self.config(|c| (c.launcher.layout != "list", c.launcher.group != "name"));
        let mark = |on: bool| if on { '\u{E73E}' } else { ' ' };
        let mut menu = Flyout::new();
        menu.item(1, mark(grid), tr("Grid", "Cuadrícula"))
            .item(2, mark(!grid), tr("List", "Lista"))
            .separator()
            .item(3, mark(category), tr("By category", "Por categoría"))
            .item(4, mark(!category), tr("By name", "Por nombre"))
            .separator()
            .item(5, '\u{E713}', tr("Settings…", "Configuración…"));
        let change = match self.menu(&menu, self.to_screen(at)) {
            Some(1) => ("launcher.layout", "grid"),
            Some(2) => ("launcher.layout", "list"),
            Some(3) => ("launcher.group", "category"),
            Some(4) => ("launcher.group", "name"),
            Some(5) => {
                self.hide(false);
                process::open_velora_settings("search");
                return;
            }
            _ => return,
        };
        config::set(change.0, change.1.into());
    }

    // Input.

    fn on_key(&self, key: VIRTUAL_KEY) -> bool {
        let (control, shift) = (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0));
        let mode = self.mode.get();
        let grid = mode == SearchMode::Apps && self.selected.get().is_some();
        let empty = self.field.borrow().is_empty();
        let talking = self.talk.borrow().is_some();
        let chosen = self.selected.get().filter(|_| !talking).and_then(|i| self.row(i));
        if talking && self.talk_key(key, control, shift, empty) {
            return true;
        }
        match key {
            VK_ESCAPE => {
                if !empty {
                    self.field.borrow_mut().clear();
                    self.changed();
                } else if mode != SearchMode::Everything {
                    self.enter(SearchMode::Everything);
                } else {
                    self.hide(true);
                }
            }
            VK_1 | VK_2 | VK_3 if control => {
                let wanted = MODES[(key.0 - VK_1.0) as usize].0;
                self.enter(if wanted == mode { SearchMode::Everything } else { wanted });
            }
            VK_TAB if control => self.next_filter(!shift),
            // The question already typed goes along.
            VK_TAB => self.enter(if mode == SearchMode::Ai { SearchMode::Everything } else { SearchMode::Ai }),
            VK_BACK if empty && mode != SearchMode::Everything => self.enter(SearchMode::Everything),
            VK_UP if empty && self.selected.get().is_none() && mode == SearchMode::Everything => self.recall(),
            VK_DOWN | VK_UP | VK_NEXT | VK_PRIOR => self.step(key),
            VK_LEFT | VK_RIGHT if grid && !shift && !control => self.step(key),
            VK_RETURN => {
                if let Some(row) = chosen {
                    match (&row.act, control) {
                        (Act::App(i), true) if shift => {
                            let app = self.apps.borrow()[*i].clone();
                            self.hide(false);
                            process::open_as_administrator(&app.launch());
                        }
                        (_, true) => self.reveal(&row),
                        _ => self.run(row.act, shift),
                    }
                }
            }
            VK_C if control && !self.field.borrow().has_selection() => {
                if chosen.is_some_and(|row| self.copy(&row)) {
                    self.hide(true);
                }
            }
            VK_APPS | VK_F10 => {
                if let Some(i) = self.selected.get() {
                    let zone = self.zones.borrow().iter().find(|(_, z)| *z == Zone::Row(i)).map(|(r, _)| *r);
                    if let Some(r) = zone {
                        self.row_menu(i, self.to_screen(RectF { left: r.left + 40.0, ..r }));
                    }
                }
            }
            _ => {
                let change = self.field.borrow_mut().key(key, self.hwnd);
                match change {
                    Some(velora_core::field::Change::Edited) => self.changed(),
                    Some(_) => {
                        self.lit.set(true);
                        self.invalidate();
                    }
                    None => return false,
                }
            }
        }
        true
    }

    /// The keys that mean something else in a conversation.
    fn talk_key(&self, key: VIRTUAL_KEY, control: bool, shift: bool, empty: bool) -> bool {
        let line = 60.0 * self.view.borrow().as_ref().map_or(1.0, |v| v.monitor.scale);
        let page = self.extent().1 * 0.8;
        let question = self.talk.borrow().as_ref().and_then(Talk::question);
        match (key, question) {
            // The task stays under the box while it goes on.
            (VK_ESCAPE, _) if empty => self.enter(SearchMode::Everything),
            (VK_BACK, _) if empty => self.enter(SearchMode::Ai),
            (VK_RETURN, Some(ask)) if control => self.act(Hit::Decide { ask, allow: true, always: shift }),
            (VK_RETURN, _) => {
                let text = self.field.borrow().text().trim().to_owned();
                if !text.is_empty() {
                    self.say(&text);
                }
            }
            (VK_UP, _) => self.roll(-line),
            (VK_DOWN, _) => self.roll(line),
            (VK_PRIOR, _) => self.roll(-page),
            (VK_NEXT, _) => self.roll(page),
            (VK_C, _) if control && !self.field.borrow().has_selection() => {
                let answer = self.talk.borrow().as_ref().and_then(|t| t.answer().map(str::to_owned));
                if let Some(text) = answer {
                    let _ = clipboard::set_text(self.hwnd, text.trim());
                }
            }
            _ => return false,
        }
        true
    }

    fn roll(&self, distance: f32) {
        let (length, room) = self.extent();
        self.goal.set((self.goal.get() + distance).clamp(0.0, (length - room).max(0.0)));
        self.clock.wake();
        self.invalidate();
    }

    /// Goes through what was searched before.
    fn recall(&self) {
        if let Some(text) = self.history.borrow_mut().pop() {
            let mut field = self.field.borrow_mut();
            field.set(&text);
            field.select_all();
            drop(field);
            self.changed();
        }
    }

    fn filters(&self) -> Vec<Filter> {
        match self.mode.get() {
            SearchMode::Apps => {
                let apps = self.apps.borrow();
                Category::ALL.into_iter().filter(|c| apps.iter().any(|a| a.category == *c)).map(Filter::Category).collect()
            }
            SearchMode::Files => page::filters(false, &self.kinds.borrow()),
            SearchMode::Everything => page::filters(true, &self.kinds.borrow()),
            SearchMode::Ai => Vec::new(),
        }
    }

    fn next_filter(&self, forward: bool) {
        let all: Vec<Option<Filter>> = std::iter::once(None).chain(self.filters().into_iter().map(Some)).collect();
        let at = all.iter().position(|f| *f == self.filter.get()).unwrap_or(0);
        self.filter.set(all[(at + if forward { 1 } else { all.len() - 1 }) % all.len()]);
        self.changed();
    }

    fn zone_at(&self, p: POINT) -> Option<Zone> {
        let (x, y) = (p.x as f32, p.y as f32);
        self.zones.borrow().iter().find(|(r, _)| contains(r, x, y)).map(|(_, z)| *z)
    }

    fn on_move(&self, p: POINT, held: bool) {
        if held && self.pressed.get() == Some(Zone::Field) {
            return self.click_field(p, true);
        }
        if held && self.pressed.get() == Some(Zone::Scrollbar) {
            return self.drag_scroll(p);
        }
        // The window may open under the pointer, which then has not chosen anything.
        let screen = cursor();
        if self.pointer.replace(screen) == screen {
            return;
        }
        let zone = self.zone_at(p);
        let over = if zone == Some(Zone::Talk) { self.talk_at(p) } else { None };
        if *self.over.borrow() != over {
            self.over.replace(over);
            self.invalidate();
        }
        if self.hover.replace(zone) != zone {
            if let Some(Zone::Row(i)) = zone {
                self.selected.set(Some(i));
            }
            self.invalidate();
        }
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    /// What of the conversation is under the pointer.
    fn talk_at(&self, p: POINT) -> Option<Hit> {
        let view = self.view.borrow();
        let v = view.as_ref()?;
        let s = v.monitor.scale;
        let (x, y) = (p.x as f32 - (22.0 * s).round(), p.y as f32 - self.top(v) + self.scroll.get().round());
        self.talk.borrow().as_ref()?.hit(s, x, y)
    }

    fn click_field(&self, p: POINT, extend: bool) {
        let view = self.view.borrow();
        let zone = self.zones.borrow().iter().find(|(_, z)| *z == Zone::Field).map(|(r, _)| *r);
        if let (Some(v), Some(r)) = (view.as_ref(), zone) {
            self.field.borrow_mut().click(&v.gfx, &v.fonts.field, r, p.x as f32, extend);
            self.lit.set(true);
            self.invalidate();
        }
    }

    fn drag_scroll(&self, p: POINT) {
        let view = self.view.borrow();
        let Some(v) = view.as_ref() else { return };
        let top = self.top(v);
        let room = v.size.get().1 as f32 - top;
        let total = self.length();
        let along = ((p.y as f32 - top) / room - room / total / 2.0) * total;
        self.goal.set(along.clamp(0.0, (total - room).max(0.0)));
        self.scroll.set(self.goal.get());
        self.invalidate();
    }

    fn on_press(&self, p: POINT) {
        let zone = self.zone_at(p);
        self.pressed.set(zone);
        match zone {
            Some(Zone::Field) => {
                unsafe { SetCapture(self.hwnd) };
                self.click_field(p, key_down(VK_SHIFT.0));
            }
            Some(Zone::Scrollbar) => {
                unsafe { SetCapture(self.hwnd) };
                self.drag_scroll(p);
            }
            _ => {}
        }
    }

    fn on_release(&self, p: POINT) {
        let _ = unsafe { ReleaseCapture() };
        let zone = self.zone_at(p);
        if self.pressed.take() != zone {
            return;
        }
        let area = |wanted: Zone| self.zones.borrow().iter().find(|(_, z)| *z == wanted).map(|(r, _)| *r).unwrap_or_default();
        match zone {
            Some(Zone::Mode(mode)) => self.enter(if self.mode.get() == mode { SearchMode::Everything } else { mode }),
            Some(Zone::Chip(filter)) => {
                self.filter.set(filter);
                self.changed();
            }
            Some(Zone::Options) => self.options_menu(area(Zone::Options)),
            Some(Zone::Agent) => self.agent_menu(area(Zone::Agent)),
            Some(Zone::Model) => self.model_menu(area(Zone::Model)),
            Some(Zone::Folder) => self.folder_menu(area(Zone::Folder)),
            Some(Zone::Back) => self.enter(SearchMode::Ai),
            Some(Zone::Stop) => {
                if let Some(id) = self.talk.borrow().as_ref().map(|t| t.id) {
                    agents::send(&Order::Stop { id });
                }
            }
            Some(Zone::Talk) => {
                if let Some(hit) = self.talk_at(p) {
                    self.act(hit);
                }
            }
            Some(Zone::Row(i)) => {
                if let Some(row) = self.row(i) {
                    self.run(row.act, false);
                }
            }
            _ => {}
        }
    }

    fn on_wheel(&self, delta: i16) {
        let scale = self.view.borrow().as_ref().map_or(1.0, |v| v.monitor.scale);
        self.roll(-(delta as f32) / WHEEL_DELTA as f32 * 96.0 * scale);
    }

    // Painting.

    fn image(&self, picture: &Picture, side: f32) -> Option<Bitmap> {
        let size = side.round() as u32;
        let (key, app, thumbnail) = match picture {
            Picture::App(i) => (self.apps.borrow().get(*i)?.key(), Some(*i), false),
            Picture::File(path, thumbnail) => (path.clone(), None, *thumbnail),
            Picture::Glyph(_) => return None,
        };
        let full = (key, size);
        if let Some(bitmap) = self.images.borrow().get(&full) {
            return Some(bitmap.clone());
        }
        // The program of this box has the icon of the launcher.
        let is_box = app.and_then(|i| self.apps.borrow().get(i)?.own()).is_some_and(|c| c.mode == Some(SearchMode::Everything));
        if is_box {
            let view = self.view.borrow();
            let gfx = &view.as_ref()?.gfx;
            let pixels = gfx::pixels_from_memory(&gfx.wic, include_bytes!("../assets/search.png")).ok()?;
            let bitmap = gfx.bitmap(&pixels).ok()?;
            self.images.borrow_mut().insert(full, bitmap.clone());
            return Some(bitmap);
        }
        if self.requested.borrow_mut().insert(full.clone()) {
            self.missing.borrow_mut().push((app, full, !thumbnail));
        }
        None
    }

    /// Asks for what was missing. The last one asked for is loaded first, so they go from the bottom up.
    fn request_missing(&self) {
        for (app, (key, size), icon_only) in self.missing.take().into_iter().rev() {
            match app.and_then(|i| self.apps.borrow().get(i).map(|a| a.item.clone())) {
                Some(item) => self.loader.request(item, key, size, true),
                None => self.loader.request_name(&key, size, icon_only),
            }
        }
    }

    fn paint(&self) {
        let view = self.view.borrow();
        let Some(v) = view.as_ref() else { return };
        self.scroll.set(self.glide.go(self.scroll.get(), self.goal.get(), self.clock.frame(), 30.0, 0.5));
        let moving = self.scroll.get() != self.goal.get();
        self.clock.keep(moving);
        let mut zones = Vec::new();
        let drawn = v.surface.draw(|c| self.draw(c, v, &mut zones));
        self.zones.replace(zones);
        self.request_missing();
        if let Err(e) = drawn {
            log!("search: {e}");
            unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, 200, None) };
        } else if moving {
            self.invalidate();
        }
    }

    fn glyph(&self, c: &Canvas, v: &View, glyph: char, font: &Font, r: RectF, color: Color) -> Result<()> {
        let text = v.gfx.layout(&glyph.to_string(), font, r.right - r.left, r.bottom - r.top)?;
        let w = measure(&text).0;
        c.text(&text, ((r.left + r.right - w) / 2.0).round(), r.top, color);
        Ok(())
    }

    fn draw(&self, c: &Canvas, v: &View, zones: &mut Vec<(RectF, Zone)>) -> Result<()> {
        let (t, s) = (&v.theme, v.monitor.scale);
        let (look, size) = (&t.search, v.size.get());
        let (w, h) = (size.0 as f32, size.1 as f32);
        v.applied.draw(c, w, h);
        let bar = (look.bar_height * s).round();
        let mode = self.mode.get();
        let line = s.round().max(1.0);

        // The box.
        let glyph = MODES.iter().find(|(m, _)| *m == mode).map_or('\u{E721}', |(_, g)| *g);
        let tone = if mode == SearchMode::Everything { t.colors.text_secondary } else { t.colors.accent };
        self.glyph(c, v, glyph, &v.fonts.big_glyph, rect(8.0 * s, 0.0, 44.0 * s, bar), tone)?;
        let side = (36.0 * s).round();
        let mut x = w - 12.0 * s - side;
        for (button, glyph) in MODES.iter().rev() {
            let r = rect(x.round(), ((bar - side) / 2.0).round(), side, side);
            let on = *button == mode;
            if on {
                c.fill_round(r, t.shape.radius * s, t.colors.selection);
            } else if self.hover.get() == Some(Zone::Mode(*button)) {
                c.fill_round(r, t.shape.radius * s, t.colors.hover);
            }
            self.glyph(c, v, *glyph, &v.fonts.glyph, r, if on { t.colors.accent } else { t.colors.text_secondary })?;
            zones.push((r, Zone::Mode(*button)));
            x -= side + 4.0 * s;
        }
        let field = RectF { left: 56.0 * s, top: 0.0, right: x + side - 8.0 * s, bottom: bar };
        let agent = self.preferred();
        let partner = self.talk.borrow().as_ref().map(|t| self.task(t.id).map_or(String::new(), |t| self.agent_name(&t.agent)));
        let hint = match (mode, &agent) {
            (SearchMode::Ai, _) if partner.is_some() => {
                let name = partner.filter(|n| !n.is_empty()).or(agent.as_ref().map(|a| a.name.to_owned())).unwrap_or_default();
                if spanish() { format!("Dile algo más a {name}") } else { format!("Tell {name} more") }
            }
            (SearchMode::Apps, _) => tr("Search applications", "Buscar aplicaciones").to_owned(),
            (SearchMode::Files, _) => tr("Search files and folders", "Buscar archivos y carpetas").to_owned(),
            (SearchMode::Ai, Some(agent)) if spanish() => format!("Pregunta o encarga algo a {}", agent.name),
            (SearchMode::Ai, Some(agent)) => format!("Ask {} or give it a task", agent.name),
            (SearchMode::Ai, None) => tr("No agent is installed", "No hay ningún agente instalado").to_owned(),
            _ => tr("Search", "Buscar").to_owned(),
        };
        let colors = Look {
            font: &v.fonts.field,
            text: t.colors.text,
            hint: t.colors.text_disabled,
            selection: t.colors.accent.alpha(0.45),
            caret: t.colors.text,
        };
        self.field.borrow_mut().draw(c, &v.gfx, field, &colors, &hint, self.lit.get())?;
        zones.push((field, Zone::Field));
        if h > bar + 1.0 {
            c.fill(rect(0.0, bar - line, w, line), t.colors.stroke);
        }
        let top = self.top(v);
        if top > bar && h > bar {
            self.chips(c, v, rect(0.0, bar, w, top - bar), zones)?;
        }
        if h > top {
            let area = RectF { left: 0.0, top, right: w, bottom: h };
            if self.talk.borrow().is_some() { self.draw_talk(c, v, area, zones)? } else { self.list(c, v, area, zones)? }
        }
        Ok(())
    }

    /// A button with text. Returns its right edge.
    #[allow(clippy::too_many_arguments)]
    fn pill(&self, c: &Canvas, v: &View, x: f32, area: RectF, glyph: Option<char>, text: &str, on: bool, zone: Zone, zones: &mut Vec<(RectF, Zone)>) -> Result<f32> {
        let (t, s) = (&v.theme, v.monitor.scale);
        let h = (28.0 * s).round();
        let label = v.gfx.layout(text, &v.fonts.small, 420.0 * s, h)?;
        let extra = if glyph.is_some() { 24.0 * s } else { 0.0 };
        let r = rect(x.round(), ((area.top + area.bottom - h) / 2.0).round(), (measure(&label).0 + 24.0 * s + extra).round(), h);
        let fill = if on { t.colors.selection } else if self.hover.get() == Some(zone) { t.colors.hover } else { t.colors.pressed };
        c.fill_round(r, h / 2.0, fill);
        c.stroke_round(r, h / 2.0, s.floor().max(1.0), if on { t.colors.accent } else { t.colors.stroke });
        if let Some(glyph) = glyph {
            self.glyph(c, v, glyph, &v.fonts.glyph, rect(r.left + 8.0 * s, r.top, 24.0 * s, h), t.colors.accent)?;
        }
        c.text(&label, (r.left + 12.0 * s + extra).round(), r.top, t.colors.text);
        zones.push((r, zone));
        Ok(r.right)
    }

    fn chips(&self, c: &Canvas, v: &View, area: RectF, zones: &mut Vec<(RectF, Zone)>) -> Result<()> {
        let (t, s) = (&v.theme, v.monitor.scale);
        let mut x = area.left + 14.0 * s;
        let gap = 6.0 * s;
        let task = self.talk.borrow().as_ref().map(|t| self.task(t.id));
        if let Some(task) = task {
            let side = (30.0 * s).round();
            let r = rect((area.left + 12.0 * s).round(), ((area.top + area.bottom - side) / 2.0).round(), side, side);
            if self.hover.get() == Some(Zone::Back) {
                c.fill_round(r, t.shape.radius * s, t.colors.hover);
            }
            self.glyph(c, v, '\u{E72B}', &v.fonts.glyph, r, t.colors.text_secondary)?;
            zones.push((r, Zone::Back));
            let Some(task) = task else { return Ok(()) };
            let mut right = area.right - 16.0 * s;
            if task.state.is_open() {
                let label = tr("Stop", "Detener");
                let w = measure(&v.gfx.layout(label, &v.fonts.small, 300.0 * s, area.bottom)?).0 + 48.0 * s;
                self.pill(c, v, right - w, area, Some('\u{E71A}'), label, false, Zone::Stop, zones)?;
                right -= w + 12.0 * s;
            }
            let row = RectF { left: r.right, right, ..area };
            let left = self.state(c, v, right, row, &task)?;
            let title = v.gfx.layout(&task.title, &v.fonts.heading, left - r.right - 16.0 * s, area.bottom - area.top)?;
            c.text(&title, r.right + 8.0 * s, area.top, t.colors.text);
            return Ok(());
        }
        if self.mode.get() == SearchMode::Ai {
            if let Some(agent) = self.preferred() {
                x = self.pill(c, v, x, area, Some('\u{F4A5}'), agent.name, false, Zone::Agent, zones)? + gap;
                x = self.pill(c, v, x, area, Some('\u{E950}'), &self.model_name(agent.id), false, Zone::Model, zones)? + gap;
                let folder = files::shorten(&self.work_folder());
                x = self.pill(c, v, x, area, Some('\u{E8B7}'), &folder, false, Zone::Folder, zones)?;
                // Worth knowing before asking for anything.
                let free = match v.config.ai.permissions.as_str() {
                    "all" => Some((tr("Without asking", "Sin preguntar"), t.colors.danger)),
                    "admin" => Some((tr("Only asks for administrator", "Solo pregunta si es de administrador"), t.colors.text_secondary)),
                    _ => None,
                };
                if let Some((words, color)) = free {
                    let text = v.gfx.layout(words, &v.fonts.small, 320.0 * s, area.bottom - area.top)?;
                    c.text(&text, (x + 14.0 * s).round(), area.top, color);
                }
            }
            return Ok(());
        }
        let options = self.mode.get() == SearchMode::Apps;
        let side = (30.0 * s).round();
        let edge = area.right - 14.0 * s - if options { side + gap } else { 0.0 };
        let all = std::iter::once((None, tr("All", "Todo"))).chain(self.filters().into_iter().map(|f| (Some(f), f.name())));
        for (filter, name) in all {
            // One that does not fit whole is left out; Ctrl+Tab still reaches it.
            let needed = measure(&v.gfx.layout(name, &v.fonts.small, 400.0 * s, 20.0 * s)?).0 + 24.0 * s;
            if x + needed > edge {
                break;
            }
            x = self.pill(c, v, x, area, None, name, self.filter.get() == filter, Zone::Chip(filter), zones)? + gap;
        }
        if options {
            let r = rect((area.right - 14.0 * s - side).round(), ((area.top + area.bottom - side) / 2.0).round(), side, side);
            if self.hover.get() == Some(Zone::Options) {
                c.fill_round(r, t.shape.radius * s, t.colors.hover);
            }
            self.glyph(c, v, '\u{E712}', &v.fonts.glyph, r, t.colors.text_secondary)?;
            zones.push((r, Zone::Options));
        }
        Ok(())
    }

    fn draw_talk(&self, c: &Canvas, v: &View, area: RectF, zones: &mut Vec<(RectF, Zone)>) -> Result<()> {
        let s = v.monitor.scale;
        let at = ((22.0 * s).round(), area.top - self.scroll.get().round());
        let turn = START.with(|t| t.elapsed().as_secs_f32()) * 1.4;
        let mut drawn = Ok(());
        if let Some(talk) = &*self.talk.borrow() {
            let over = self.over.borrow();
            c.clipped(area, || drawn = talk.draw(c, &v.gfx, &v.fonts.talk, &v.theme, at, area, over.as_ref(), turn));
        }
        drawn?;
        self.scrollbar(c, v, area, zones);
        zones.push((area, Zone::Talk));
        Ok(())
    }

    fn scrollbar(&self, c: &Canvas, v: &View, area: RectF, zones: &mut Vec<(RectF, Zone)>) {
        let (s, total, room) = (v.monitor.scale, self.length(), area.bottom - area.top);
        if total <= room {
            return;
        }
        let length = (room / total * room).max(30.0 * s);
        let y = area.top + self.scroll.get() / (total - room) * (room - length);
        let hot = self.hover.get() == Some(Zone::Scrollbar) || self.pressed.get() == Some(Zone::Scrollbar);
        let thick = if hot { 6.0 * s } else { 3.0 * s };
        c.fill_round(rect(area.right - thick - 3.0 * s, y, thick, length), thick / 2.0, v.theme.colors.text_disabled);
        zones.insert(0, (RectF { left: area.right - 10.0 * s, ..area }, Zone::Scrollbar));
    }

    fn list(&self, c: &Canvas, v: &View, area: RectF, zones: &mut Vec<(RectF, Zone)>) -> Result<()> {
        let (t, s) = (&v.theme, v.monitor.scale);
        let page = self.page.borrow();
        if page.placed.is_empty() {
            let text = if self.files.ready() || self.mode.get() == SearchMode::Apps {
                tr("Nothing matches.", "Nada coincide.")
            } else {
                tr("Reading your files for the first time…", "Leyendo tus archivos por primera vez…")
            };
            let text = v.gfx.layout(text, &v.fonts.text, area.right - 36.0 * s, 40.0 * s)?;
            c.text(&text, 18.0 * s, area.top + 8.0 * s, t.colors.text_secondary);
            return Ok(());
        }
        let scroll = self.scroll.get().round();
        let mut result: Result<()> = Ok(());
        c.clipped(area, || {
            result = (|| {
                for (y, section) in &page.headings {
                    let y = area.top + y - scroll;
                    let h = self.metrics(v).heading;
                    if y < area.bottom && y + h > area.top {
                        let text = v.gfx.layout(&page.sections[*section].title, &v.fonts.heading, area.right, h)?;
                        c.text(&text, 20.0 * s, y + 2.0 * s, t.colors.text_secondary);
                    }
                }
                for (i, (r, section, row)) in page.placed.iter().enumerate() {
                    let r = RectF { top: area.top + r.top - scroll, bottom: area.top + r.bottom - scroll, ..*r };
                    if r.top >= area.bottom || r.bottom <= area.top {
                        continue;
                    }
                    let section = &page.sections[*section];
                    if section.grid {
                        self.cell(c, v, r, &section.rows[*row], self.selected.get() == Some(i))?;
                    } else {
                        self.line(c, v, r, &section.rows[*row], self.selected.get() == Some(i))?;
                    }
                    zones.push((RectF { top: r.top.max(area.top), bottom: r.bottom.min(area.bottom), ..r }, Zone::Row(i)));
                }
                Ok(())
            })();
        });
        result?;
        self.scrollbar(c, v, area, zones);
        Ok(())
    }

    fn picture(&self, c: &Canvas, v: &View, r: RectF, row: &Row) -> Result<()> {
        if let Picture::Glyph(glyph) = row.picture {
            return self.glyph(c, v, glyph, &v.fonts.big_glyph, r, v.theme.colors.accent);
        }
        let side = r.right - r.left;
        if let Some(bitmap) = self.image(&row.picture, side) {
            let (w, h) = bitmap_size(&bitmap);
            let fit = (side / w.max(h)).min(1.0);
            let (w, h) = ((w * fit).round(), (h * fit).round());
            c.image(&bitmap, rect((r.left + (side - w) / 2.0).round(), (r.top + (side - h) / 2.0).round(), w, h), 1.0);
        }
        Ok(())
    }

    fn mark(&self, c: &Canvas, v: &View, r: RectF) {
        let s = v.monitor.scale;
        let i = (2.0 * s).round();
        let r = RectF { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i };
        c.fill_round(r, v.theme.shape.radius * s, v.theme.search.highlight);
    }

    fn cell(&self, c: &Canvas, v: &View, r: RectF, row: &Row, on: bool) -> Result<()> {
        let (t, s) = (&v.theme, v.monitor.scale);
        if on {
            self.mark(c, v, r);
        }
        let side = (t.launcher.icon_size * s).round();
        let top = r.top + (12.0 * s).round();
        self.picture(c, v, rect(((r.left + r.right - side) / 2.0).round(), top, side, side), row)?;
        let pad = 6.0 * s;
        let height = (t.launcher.text_size * 2.8 * s).round();
        let text = v.gfx.layout(&row.title, &v.fonts.label, r.right - r.left - 2.0 * pad, height)?;
        c.text(&text, r.left + pad, top + side + (6.0 * s).round(), t.colors.text);
        Ok(())
    }

    fn line(&self, c: &Canvas, v: &View, r: RectF, row: &Row, on: bool) -> Result<()> {
        let (t, s) = (&v.theme, v.monitor.scale);
        if on {
            self.mark(c, v, r);
        }
        let h = r.bottom - r.top;
        let side = ((if row.big { t.search.icon_size + 12.0 } else { t.search.icon_size }) * s).round();
        // Pictures of both sizes share their centre.
        let middle = r.left + (12.0 + (t.search.icon_size + 12.0) / 2.0) * s;
        self.picture(c, v, rect((middle - side / 2.0).round(), (r.top + (h - side) / 2.0).round(), side, side), row)?;
        let left = middle + ((t.search.icon_size + 12.0) / 2.0 + 12.0) * s;
        let mut right = r.right - 14.0 * s;
        if let Act::Task(task) = &row.act {
            right = self.state(c, v, right, r, task)? - 12.0 * s;
        }
        let words = Query::new(self.field.borrow().text()).words;
        let bold = |text: &gfx::TextLayout| {
            if !matches!(row.act, Act::App(_) | Act::File(_) | Act::Setting(_)) {
                return;
            }
            let mut at = 0;
            for (c, hit) in row.title.chars().zip(matches(&words, &row.title)) {
                let length = c.len_utf16() as u32;
                if hit {
                    let _ = unsafe { text.SetFontWeight(gfx::SEMIBOLD, DWRITE_TEXT_RANGE { startPosition: at, length }) };
                }
                at += length;
            }
        };
        if row.big {
            let half = (h * 0.36).round();
            let top = r.top + ((h - 2.0 * half) / 2.0).round();
            let title = v.gfx.layout(&row.title, &v.fonts.title, right - left, half)?;
            bold(&title);
            c.text(&title, left, top, t.colors.text);
            let detail = v.gfx.layout(&row.detail, &v.fonts.small, right - left, half)?;
            c.text(&detail, left, top + half, t.colors.text_secondary);
        } else {
            let detail = v.gfx.layout(&row.detail, &v.fonts.small, (right - left) * 0.5, h)?;
            let w = measure(&detail).0.min((right - left) * 0.5);
            c.text(&detail, (right - w).round(), r.top, t.colors.text_secondary);
            let title = v.gfx.layout(&row.title, &v.fonts.text, right - left - w - 16.0 * s, h)?;
            bold(&title);
            c.text(&title, left, r.top, t.colors.text);
        }
        Ok(())
    }

    /// Says how a task is going, at the right. Returns where it begins.
    fn state(&self, c: &Canvas, v: &View, right: f32, r: RectF, task: &Task) -> Result<f32> {
        let (t, s) = (&v.theme, v.monitor.scale);
        let (text, color) = match task.state {
            State::Working => (tr("Working", "Trabajando"), t.colors.accent),
            State::Asking => (tr("Waiting for you", "Te espera"), t.colors.attention),
            State::Failed => (tr("Failed", "Falló"), t.colors.danger),
            State::Done if !task.seen && self.talk.borrow().is_none() => (tr("Ready", "Lista"), t.colors.accent),
            // Nothing worth saying about it.
            State::Done | State::Stopped => return Ok(right),
        };
        let label = v.gfx.layout(text, &v.fonts.small, 200.0 * s, r.bottom - r.top)?;
        let x = (right - measure(&label).0).round();
        c.text(&label, x, r.top, color);
        let (cx, cy) = (x - 14.0 * s, (r.top + r.bottom) / 2.0);
        if task.state == State::Working {
            talk::spinner(c, cx, cy, s, color, START.with(|t| t.elapsed().as_secs_f32()) * 1.4);
        } else {
            let dot = 3.5 * s;
            c.fill_round(rect(cx - dot, cy - dot, dot * 2.0, dot * 2.0), dot, color);
        }
        Ok(cx - 10.0 * s)
    }

    fn shows_work(&self) -> bool {
        if let Some(id) = self.talk.borrow().as_ref().map(|t| t.id) {
            return self.task(id).is_none_or(|t| t.state == State::Working);
        }
        let page = self.page.borrow();
        page.sections.iter().flat_map(|s| &s.rows).any(|r| matches!(&r.act, Act::Task(t) if t.state == State::Working))
    }

    /// For tests: what is on screen, in the log.
    fn describe(&self) {
        let page = self.page.borrow();
        let titles: Vec<String> = page.placed.iter().take(14).filter_map(|p| Some(page.sections[p.1].rows.get(p.2)?.title.clone())).collect();
        let sections: Vec<String> = page.sections.iter().map(|s| format!("{}:{}", s.title, s.rows.len())).collect();
        if let Some(talk) = &*self.talk.borrow() {
            log!("TALK {:?} question={:?} answer={:?} height={:.0}", self.task(talk.id).map(|t| t.state), talk.question(), talk.answer(), talk.height);
        }
        log!(
            "STATE open={} mode={:?} text={:?} filter={:?} selected={:?} scroll={:.0}/{:.0} sections={sections:?} rows={titles:?}",
            self.open.get(), self.mode.get(), self.field.borrow().text(), self.filter.get(), self.selected.get(), self.scroll.get(), page.height
        );
    }
}

thread_local! {
    static START: Instant = Instant::now();
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if velora_core::win::is_for_an_installer(msg, l) {
            return LRESULT(0);
        }
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // `main` owns the window until the message loop ends.
        let window = &*raw;
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                window.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_ACTIVATE => {
                const INACTIVE: usize = 0;
                if w.0 & 0xFFFF == INACTIVE && !window.busy.get() {
                    window.hide(false);
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if !window.on_key(VIRTUAL_KEY(w.0 as u16)) {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
            }
            WM_CHAR => {
                if !key_down(VK_CONTROL.0) || key_down(VK_MENU.0) {
                    let changed = window.field.borrow_mut().typed(w.0 as u16);
                    if changed {
                        window.changed();
                    }
                }
            }
            WM_MOUSEMOVE => window.on_move(point_from(l), w.0 as u32 & MK_LBUTTON.0 != 0),
            WM_MOUSELEAVE => {
                window.hover.set(None);
                window.invalidate();
            }
            WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT => {
                let mut p = cursor();
                let _ = ScreenToClient(hwnd, &mut p);
                let shape = match window.zone_at(p) {
                    Some(Zone::Field) => IDC_IBEAM,
                    Some(Zone::Talk) if matches!(&*window.over.borrow(), Some(Hit::Link(_))) => IDC_HAND,
                    _ => IDC_ARROW,
                };
                SetCursor(LoadCursorW(None, shape).ok());
                return LRESULT(1);
            }
            WM_LBUTTONDOWN => window.on_press(point_from(l)),
            WM_LBUTTONDBLCLK => {
                if window.zone_at(point_from(l)) == Some(Zone::Field) {
                    window.field.borrow_mut().select_all();
                    window.invalidate();
                } else {
                    window.on_press(point_from(l));
                }
            }
            WM_LBUTTONUP => window.on_release(point_from(l)),
            WM_RBUTTONUP => {
                if let Some(Zone::Row(i)) = window.zone_at(point_from(l)) {
                    window.row_menu(i, cursor());
                }
            }
            WM_MOUSEWHEEL => window.on_wheel(hiword(w)),
            WM_TIMER => match w.0 {
                TIMER_CARET => {
                    window.lit.set(!window.lit.get());
                    window.invalidate();
                }
                TIMER_SPIN => {
                    if window.shows_work() {
                        window.invalidate();
                    }
                }
                TIMER_WATCH => {
                    if window.attached && ipc::find(ipc::DESKTOP_CLASS).is_none() {
                        log!("desktop is gone");
                        let _ = DestroyWindow(hwnd);
                    }
                }
                TIMER_REBUILD => {
                    let _ = KillTimer(Some(hwnd), TIMER_REBUILD);
                    window.redress(true);
                }
                _ => {}
            },
            MSG_IMAGE => {
                let image = ImageLoader::receive(l);
                let bitmap = window.view.borrow().as_ref().and_then(|v| v.gfx.bitmap(&image.pixels).ok());
                if let Some(bitmap) = bitmap {
                    window.images.borrow_mut().insert((image.key, image.size), bitmap);
                    window.invalidate();
                }
            }
            MSG_APPS => {
                let mut apps = *Box::from_raw(l.0 as *mut Vec<App>);
                window.listed.set(Instant::now());
                window.habits.apply(&mut apps);
                let same = |a: &[App], b: &[App]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.id == b.id);
                if !same(&apps, &window.apps.borrow()) {
                    window.apps.replace(apps);
                    window.rebuild();
                }
            }
            MSG_FILES if w.0 == 0 => {
                let answer = *Box::from_raw(l.0 as *mut files::Answer);
                if answer.turn == window.turn.get() {
                    window.found.replace(answer.found);
                    window.kinds.replace(answer.kinds);
                    window.rebuild();
                }
            }
            MSG_FILES => {
                drop(Box::from_raw(l.0 as *mut ()));
                // Newer files may match what is on screen; the selection only moves if nobody touched it.
                if window.open.get() && window.selected.get().unwrap_or(0) == 0 && window.scroll.get() == 0.0 {
                    window.changed();
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_THEMECHANGED => {
                SetTimer(Some(hwnd), TIMER_REBUILD, 300, None);
            }
            WM_CLOSE => window.hide(false),
            WM_DESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
            }
            m if m == ipc::search_message() => {
                if let Some(mode) = SearchMode::from_wparam(w) {
                    window.toggle(mode);
                }
            }
            m if m == ipc::command_message() => {
                if Command::from_wparam(w) == Some(Command::Quit) {
                    let _ = DestroyWindow(hwnd);
                }
            }
            m if m == ipc::config_message() => {
                window.redress(false);
                keys::renew();
                // Made ready with the options of before.
                if window.open.get() && window.mode.get() == SearchMode::Ai && window.talk.borrow().is_none() {
                    window.prepare();
                }
            }
            m if m == ipc::agents_message() => {
                const GREW: usize = 1;
                if w.0 != GREW {
                    window.tasks.replace(agents::tasks());
                }
                if window.open.get() && window.talk.borrow().is_some() {
                    window.follow();
                } else if w.0 != GREW && window.open.get() && matches!(window.mode.get(), SearchMode::Everything | SearchMode::Ai) {
                    window.rebuild();
                }
            }
            m if cfg!(debug_assertions) && m == RegisterWindowMessageW(windows::core::w!("Velora.Search.State")) => {
                window.describe();
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::web_address;

    #[test]
    fn web_searches_are_escaped() {
        let (_, address) = web_address("google", "qué es c++ & más").unwrap();
        assert_eq!(address, "https://www.google.com/search?q=qu%C3%A9%20es%20c%2B%2B%20%26%20m%C3%A1s");
        assert!(web_address("off", "x").is_none());
    }
}
