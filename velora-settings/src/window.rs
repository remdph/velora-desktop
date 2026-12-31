//! The Settings window: navigation, scrolling and carrying out what the pages ask for.

use crate::easy;
use crate::pages::{Action, Builder, Data, KeyboardFacts, Local, MARKED, OTHER, PAGES, Recording, Repeat, Scope};
use crate::recorder::{self, Heard};
use crate::system::{Change, Control, Panel, Report, Undo, Worker};
use velora_core::ui::{Align, Event, Fonts, Ui, height, id};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use velora_core::anim::{Clock, Glide};
use velora_core::gfx::{self, Canvas, Gfx, Pixels, RectF, Surface, contains, rect};
use velora_core::i18n::tr;
use velora_core::menu::{self, Menu};
use velora_core::shortcuts::{self, Chord};
use velora_core::theme::schema::{self, Kind, localized};
use velora_core::theme::simple;
use velora_core::theme::{self, Theme};
use velora_core::win::*;
use velora_core::config::Config;
use velora_core::{agents, config, edit, frame, integration, ipc, log, material, process, reports, settings, wallpapers};
use velora_keyboard::{devices, everywhere, languages, magickey};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Controls::{EM_SETPASSWORDCHAR, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

/// Must not start with "Velora.", which marks shell surfaces that are not applications.
pub const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("VeloraSettingsDev") } else { w!("VeloraSettings") };

const MSG_EDITED: u32 = WM_APP + 1;
/// Another start of the program asks this window to show a page.
pub const MSG_PAGE: u32 = WM_APP + 2;
const MSG_ACCOUNTS: u32 = WM_APP + 3;
/// `lParam`: a `Box<(String, Pixels)>`, a small wallpaper and which one it is.
const MSG_PICTURE: u32 = WM_APP + 4;
/// `lParam`: a `Box<Report>` from the thread that talks to Windows.
const MSG_SYSTEM: u32 = WM_APP + 5;
/// The keys that are being pressed for a shortcut: see [`Heard`].
const MSG_KEYS: u32 = WM_APP + 6;
const TIMER_SAVE: usize = 1;
const TIMER_REBUILD: usize = 2;
const TIMER_KEYBOARD: usize = 3;
/// Looks again at a page of Windows where something is going on.
const TIMER_AGAIN: usize = 4;
/// Moves what moves on its own.
const TIMER_SPIN: usize = 5;
const TIMER_UNSURE: usize = 6;
/// Stops looking for what somebody asked to see.
const TIMER_WANTED: usize = 7;
/// Nobody presses the keys of a shortcut.
const TIMER_KEYS: usize = 8;
/// `dwData` of the message with the page to show and what to show of it, with a zero between them.
pub const SHOW: usize = 0x5653_5453;

/// To answer whether the screen can still be seen.
const PATIENCE: Duration = Duration::from_secs(15);

/// Device-independent pixels.
const TITLE: f32 = 44.0;
const SIDE: f32 = 250.0;

struct View {
    gfx: Gfx,
    surface: Surface,
    theme: Theme,
    fonts: Fonts,
    translucent: bool,
    scale: f32,
}

/// What an open text box is for.
#[derive(Clone, Debug)]
enum Editing {
    Option { scope: Scope, path: String },
    Search,
    ThemeName(String),
    Row { panel: &'static Panel, key: String },
}

pub struct Window {
    pub hwnd: HWND,
    buttons: frame::Buttons,
    view: RefCell<Option<View>>,
    data: RefCell<Data>,
    local: RefCell<Local>,
    page: Cell<usize>,
    scroll: Cell<f32>,
    scroll_goal: Cell<f32>,
    glide: Glide,
    /// How much of a page that has just been chosen is there, from 0 to 1.
    entered: Cell<f32>,
    entering: Glide,
    /// Height of the current page.
    length: Cell<f32>,
    pointer: Cell<(f32, f32)>,
    active: Cell<Option<u64>>,
    /// Latest values of what is being moved, saved at most a few times per second.
    pending: RefCell<Vec<simple::Change>>,
    /// The account of an agent may have changed.
    accounts_stale: Cell<bool>,
    /// The files changed while the user was moving something.
    stale: Cell<bool>,
    edit: RefCell<Option<(HWND, Editing)>>,
    clock: Clock,
    /// How far down the list of pages is, and its length.
    nav: Cell<f32>,
    nav_length: Cell<f32>,
    worker: Worker,
    /// How to go back from the last change, and since when.
    unsure: RefCell<Option<(Undo, Instant)>>,
}

impl Window {
    pub fn open(page: usize) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let area = velora_core::backdrop::monitors().first().map_or(RECT::default(), |m| {
            let (mw, mh) = (width(&m.rect), height_of(&m.rect));
            let w = ((1120.0 * m.scale) as i32).min(mw * 9 / 10);
            let h = ((780.0 * m.scale) as i32).min(mh * 8 / 10);
            let (left, top) = (m.rect.left + (mw - w) / 2, m.rect.top + (mh - h) / 2);
            RECT { left, top, right: left + w, bottom: top + h }
        });
        let title = tr("Settings", "Configuración");
        let hwnd = create_window(CLASS, title, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, area, None)?;
        let window = Rc::new(Self {
            buttons: frame::Buttons::default(),
            hwnd,
            view: RefCell::default(),
            data: RefCell::new(Data::load()),
            local: RefCell::default(),
            page: Cell::new(page),
            scroll: Cell::new(0.0),
            scroll_goal: Cell::new(0.0),
            glide: Glide::default(),
            entered: Cell::new(1.0),
            entering: Glide::default(),
            length: Cell::new(0.0),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            pending: RefCell::default(),
            accounts_stale: Cell::new(true),
            stale: Cell::default(),
            edit: RefCell::default(),
            clock: Clock::default(),
            nav: Cell::default(),
            nav_length: Cell::default(),
            worker: Worker::new(hwnd, MSG_SYSTEM),
            unsure: RefCell::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(window.clone()) as isize);
            devices::listen(hwnd);
            frame::apply(hwnd);
        }
        window.build()?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(window)
    }

    fn build(&self) -> Result<()> {
        self.view.replace(None);
        // They belong to the graphics device that is gone.
        self.data.borrow_mut().pictures.clear();
        let gfx = Gfx::new()?;
        let (w, h) = self.client();
        let surface = Surface::new(&gfx, self.hwnd, w as u32, h as u32, true)?;
        self.dress(gfx, surface)
    }

    fn dress(&self, gfx: Gfx, surface: Surface) -> Result<()> {
        let theme = Theme::load(theme::Surface::App);
        menu::follow(&theme);
        let scale = frame::scale(self.hwnd);
        let translucent = material::window(self.hwnd, &theme);
        let fonts = Fonts::new(&gfx, &theme, scale)?;
        self.view.replace(Some(View { gfx, surface, theme, fonts, translucent, scale }));
        self.invalidate();
        Ok(())
    }

    /// Reads everything again after a change, by this window or by anybody else.
    fn reload(&self) {
        if self.active.get().is_some() {
            return self.stale.set(true);
        }
        self.stale.set(false);
        let before = self.data.replace(Data::load());
        // It may be another language.
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(tr("Settings", "Configuración"))) };
        {
            let mut data = self.data.borrow_mut();
            (data.accounts, data.keyboard, data.pictures) = (before.accounts, before.keyboard, before.pictures);
            (data.system, data.trouble, data.unsure, data.started) = (before.system, before.trouble, before.unsure, before.started);
        }
        let theme = Theme::load(theme::Surface::App);
        let changed = self.view.borrow().as_ref().is_some_and(|v| v.theme != theme);
        if changed
            && let Some(view) = self.view.take()
            && let Err(e) = self.dress(view.gfx, view.surface)
        {
            log!("theme: {e}");
            self.rebuild_in(200);
        }
        self.invalidate();
    }

    fn client(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        (width(&r), height_of(&r))
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn content(&self) -> RectF {
        let (w, h) = self.client();
        let s = frame::scale(self.hwnd);
        RectF { left: SIDE * s, top: TITLE * s, right: w as f32, bottom: h as f32 }
    }

    fn search_field(&self) -> RectF {
        let s = frame::scale(self.hwnd);
        rect(14.0 * s, (TITLE + 4.0) * s, (SIDE - 28.0) * s, 32.0 * s)
    }

    /// On their page, finds out who the agents work for if it is not known or may have changed.
    /// Reads again what the page shows that is not in the configuration.
    fn look_outside(&self) {
        self.data.borrow_mut().failures = reports::all();
        self.ask_accounts();
        self.find_pictures();
        if let Some(panel) = PAGES[self.page.get()].panel {
            self.worker.read(panel);
        }
        if PAGES[self.page.get()].name == "keyboard" {
            let mut data = self.data.borrow_mut();
            let typing = data.keyboard.typing.take();
            data.keyboard = KeyboardFacts { typing, ..KeyboardFacts::read() };
            drop(data);
            self.invalidate();
        }
    }

    /// Windows takes a moment to carry out changes to the languages.
    fn look_at_keyboard_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_KEYBOARD, 400, None) };
    }

    fn ask_accounts(&self) {
        if PAGES[self.page.get()].name == "ai" && self.accounts_stale.replace(false) {
            self.find_accounts();
        }
    }

    /// Gets the small versions of the wallpapers ready, on another thread, when their page shows.
    fn find_pictures(&self) {
        if PAGES[self.page.get()].name != "desktop" {
            return;
        }
        let missing: Vec<String> = {
            let data = self.data.borrow();
            let chosen = data.config["desktop"]["wallpaper"].as_str().unwrap_or_default().to_owned();
            let all = wallpapers::INCLUDED.iter().map(|i| i.id.to_owned()).chain(data.added.iter().cloned()).chain([chosen]);
            // That of Windows may be another one since the last time.
            all.filter(|id| !data.pictures.contains_key(id)).chain([wallpapers::WINDOWS.to_owned()]).collect()
        };
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            const SMALL: u32 = 640;
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let Ok(wic) = gfx::wic_factory() else { return };
            for choice in missing {
                let Some(picture) = wallpapers::find(&choice) else { continue };
                match gfx::pixels_from_picture(&wic, &picture, SMALL) {
                    Ok(pixels) => {
                        let raw = Box::into_raw(Box::new((choice, pixels)));
                        if unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), MSG_PICTURE, WPARAM(0), LPARAM(raw as isize)) }.is_err() {
                            drop(unsafe { Box::from_raw(raw) });
                        }
                    }
                    Err(e) => log!("wallpaper {choice}: {e}"),
                }
            }
        });
    }

    fn add_wallpaper(&self) {
        let open = || -> Result<Option<String>> {
            let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)? };
            let (name, types) = (HSTRING::from(tr("Pictures", "Imágenes")), HSTRING::from(wallpapers::TYPES));
            let filter = COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(types.as_ptr()) };
            unsafe {
                dialog.SetFileTypes(&[filter])?;
                if dialog.Show(Some(self.hwnd)).is_err() {
                    return Ok(None);
                }
                Ok(Some(take_pwstr(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)))
            }
        };
        let added = match open() {
            Ok(Some(path)) => self.use_wallpaper(&path),
            Ok(None) => return,
            Err(e) => Err(e.message()),
        };
        if let Err(e) = added {
            self.complain(&format!("{} {e}", tr("This picture cannot be used.", "No se puede usar esta imagen.")));
        }
    }

    fn use_wallpaper(&self, path: &str) -> std::result::Result<(), String> {
        // Read first, so that what is not a picture is not kept.
        let picture = wallpapers::Picture::File(path.to_owned());
        gfx::wic_factory().and_then(|wic| gfx::pixels_from_picture(&wic, &picture, 64)).map_err(|e| e.message())?;
        let copy = wallpapers::add(std::path::Path::new(path)).map_err(|e| e.to_string())?;
        self.save(Scope::Config, "desktop.wallpaper", Some(json!(copy.to_string_lossy())));
        self.reload();
        self.find_pictures();
        Ok(())
    }

    fn remove_wallpaper(&self, path: &str) {
        if self.data.borrow().config["desktop"]["wallpaper"] == path {
            self.save(Scope::Config, "desktop.wallpaper", None);
        }
        wallpapers::remove(std::path::Path::new(path));
        self.data.borrow_mut().pictures.remove(path);
        self.reload();
    }

    /// Asks each agent, on another thread.
    fn find_accounts(&self) {
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let options = Config::load().ai;
            agents::find_models(&options);
            let raw = Box::into_raw(Box::new(agents::accounts(&options)));
            let sent = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), MSG_ACCOUNTS, WPARAM(0), LPARAM(raw as isize)) };
            if sent.is_err() {
                drop(unsafe { Box::from_raw(raw) });
            }
        });
    }

    /// Opens a page at something of it, as [`velora_core::settings::Entry`] says.
    pub fn show_target(&self, page: usize, target: &str) {
        self.show_page(page);
        if target.is_empty() {
            return;
        }
        let page = &PAGES[self.page.get()];
        let target = match target.strip_prefix(settings::ROW).and_then(|name| settings::row_title(page.name, name)) {
            Some(title) => format!("{}{title}", settings::ROW),
            None => target.to_owned(),
        };
        let mut local = self.local.borrow_mut();
        local.view = easy::view_with(page.about, &target);
        local.wanted = Some(target);
        drop(local);
        // A page of Windows may take a moment to have it.
        unsafe { SetTimer(Some(self.hwnd), TIMER_WANTED, 8000, None) };
        self.entered.set(1.0);
        self.invalidate();
    }

    pub fn show_page(&self, page: usize) {
        self.end_edit();
        recorder::stop();
        self.page.set(page.min(PAGES.len() - 1));
        self.local.replace(Local::default());
        self.scroll.set(0.0);
        self.scroll_goal.set(0.0);
        if velora_core::fade::wanted() {
            self.entered.set(0.0);
            self.clock.wake();
        }
        self.data.borrow_mut().trouble = None;
        self.show_in_nav();
        self.look_outside();
        self.invalidate();
    }

    /// Where each page is in the list, without counting how far down it is, and the titles between them.
    fn nav_places(&self) -> (Vec<f32>, Vec<(f32, &'static str)>, f32) {
        let (mut y, mut places, mut titles) = (4.0, Vec::new(), Vec::new());
        let mut before = None;
        for page in PAGES.iter() {
            let windows = page.panel.is_some();
            if before != Some(windows) {
                titles.push((y, if windows { "Windows" } else { "Velora" }));
                y += 28.0;
                before = Some(windows);
            }
            places.push(y);
            y += 38.0;
        }
        (places, titles, y + 10.0)
    }

    fn nav_area(&self) -> RectF {
        let (_, h) = self.client();
        RectF { left: 0.0, top: self.search_field().bottom + 8.0 * frame::scale(self.hwnd), right: SIDE * frame::scale(self.hwnd), bottom: h as f32 }
    }

    fn scroll_nav(&self, to: f32) {
        let limit = (self.nav_length.get() - height(&self.nav_area())).max(0.0);
        self.nav.set(to.clamp(0.0, limit));
    }

    /// Brings the current page to where it can be seen in the list.
    fn show_in_nav(&self) {
        let (s, area) = (frame::scale(self.hwnd), self.nav_area());
        let (places, _, length) = self.nav_places();
        self.nav_length.set(length * s);
        let (top, room) = (places[self.page.get()] * s, height(&area));
        self.scroll_nav(self.nav.get().clamp(top + 44.0 * s - room, (top - 34.0 * s).max(0.0)).max(0.0));
    }

    // Passes.

    /// Lays everything out once: painting when there is a canvas, reacting to the mouse otherwise.
    fn pass(&self, view: &View, canvas: Option<&Canvas>, event: Event) -> Vec<Action> {
        let s = view.scale;
        let content = self.content();
        let (w, h) = self.client();
        let whole = rect(0.0, 0.0, w as f32, h as f32);
        let mut ui = Ui {
            gfx: &view.gfx,
            t: &view.theme,
            fonts: &view.fonts,
            s,
            canvas,
            pointer: self.pointer.get(),
            event,
            active: &self.active,
            clip: whole,
        };
        self.navigation(&ui, whole);
        if let Some(c) = canvas {
            unsafe {
                let mode = windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
                c.dc.PushAxisAlignedClip(&content, mode);
            }
            // The content sits on its own sheet, with a rounded corner towards the navigation.
            let sheet = RectF { right: content.right + 20.0 * s, bottom: content.bottom + 20.0 * s, ..content };
            c.fill_round(sheet, 8.0 * s, view.theme.window.body);
            c.stroke_round(sheet, 8.0 * s, s.floor().max(1.0), view.theme.colors.stroke);
        }
        ui.clip = content;
        let data = self.data.borrow();
        let mut local = self.local.borrow_mut();
        let margin = 36.0 * s;
        let room = (content.right - content.left - 2.0 * margin).min(960.0 * s);
        // A page that has just been chosen comes from a little below.
        let late = 1.0 - self.entered.get();
        let top = content.top + 18.0 * s - self.scroll.get().round() + if canvas.is_some() { (late * 16.0 * s).round() } else { 0.0 };
        let mut builder = Builder {
            ui: &mut ui,
            data: &data,
            local: &mut local,
            actions: Vec::new(),
            x: content.left + margin,
            w: room,
            y: top,
        };
        builder.page(self.page.get());
        let actions = std::mem::take(&mut builder.actions);
        self.length.set(builder.y - top + 18.0 * s);
        if let (Some(spot), Some(_)) = (local.spot.take(), canvas) {
            // Where the eye goes first, and not right at the edge.
            let goal = self.scroll_goal.get() + spot.top - content.top - (content.bottom - content.top) * 0.28;
            self.scroll_goal.set(goal.max(0.0));
            local.shown = local.wanted.take().map(|name| (name, Instant::now()));
            self.clock.wake();
        }
        let ended = local.shown.as_ref().is_some_and(|(_, since)| since.elapsed().as_secs_f32() > MARKED);
        if ended {
            local.shown = None;
        }
        if let Some(c) = canvas.filter(|_| late > 0.0) {
            c.fill(RectF { left: content.left + 1.0 * s, top: content.top + 1.0 * s, ..content }, view.theme.window.body.faded(late));
        }
        self.scrollbar(&ui, content);
        if let Some(c) = canvas {
            unsafe { c.dc.PopAxisAlignedClip() };
        }
        actions
    }

    fn navigation(&self, ui: &Ui, whole: RectF) {
        let s = ui.s;
        let colors = &ui.t.colors;
        let title = rect(18.0 * s, 0.0, 400.0 * s, TITLE * s);
        ui.text(tr("Settings", "Configuración"), &ui.fonts.small, title, colors.text_secondary, Align::Left);
        let field = self.search_field();
        let query = self.local.borrow().search.clone();
        let hint = tr("Find a setting", "Buscar un ajuste");
        if ui.field(id("search"), if query.is_empty() { hint } else { &query }, field, Align::Left) {
            // Opened after the pass, like every other text box.
            let _ = unsafe { PostMessageW(Some(self.hwnd), MSG_PAGE, WPARAM(usize::MAX), LPARAM(0)) };
        }
        let glass = RectF { left: field.right - 32.0 * s, ..field };
        ui.text("\u{E721}", &ui.fonts.small_glyphs, glass, colors.text_secondary, Align::Center);
        let area = self.nav_area();
        let (places, titles, length) = self.nav_places();
        self.nav_length.set(length * s);
        self.scroll_nav(self.nav.get());
        let from = area.top - self.nav.get();
        if let Some(c) = ui.canvas {
            unsafe { c.dc.PushAxisAlignedClip(&area, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED) };
        }
        for (y, title) in titles {
            let at = rect(20.0 * s, from + (y + 5.0) * s, (SIDE - 30.0) * s, 20.0 * s);
            ui.text(title, &ui.fonts.small, at, colors.text_secondary, Align::Left);
        }
        for (i, page) in PAGES.iter().enumerate() {
            let r = rect(10.0 * s, from + places[i] * s, (SIDE - 20.0) * s, 36.0 * s);
            if r.bottom < area.top || r.top > whole.bottom || ui.pointer.1 < area.top && ui.canvas.is_none() {
                continue;
            }
            let touch = ui.touch(id(("page", i)), r);
            let current = self.page.get() == i && query.is_empty();
            if current || touch.hover {
                ui.fill(r, ui.t.shape.radius, ui.t.window.item_hover);
            }
            if current {
                ui.fill(rect(r.left, r.top + 10.0 * s, 3.0 * s, 16.0 * s), 1.5, colors.accent);
            }
            ui.glyph(page.glyph, rect(r.left + 8.0 * s, r.top, 32.0 * s, height(&r)), colors.text);
            let label = RectF { left: r.left + 48.0 * s, ..r };
            ui.text(localized(page.title), &ui.fonts.text, label, colors.text, Align::Left);
            if touch.clicked {
                let _ = unsafe { PostMessageW(Some(self.hwnd), MSG_PAGE, WPARAM(i), LPARAM(0)) };
            }
        }
        if let Some(c) = ui.canvas {
            unsafe { c.dc.PopAxisAlignedClip() };
        }
    }

    // The pages of Windows.

    fn report(&self, report: Report) {
        match report {
            Report::Shown(name, shown) => {
                // What the user is moving now is more recent.
                if self.active.get().is_none() {
                    let again = shown.again;
                    let moves = shown.groups.iter().flat_map(|g| &g.rows).any(|r| r.control == Control::Progress(None));
                    self.data.borrow_mut().system.insert(name, shown);
                    if PAGES[self.page.get()].name == name {
                        unsafe {
                            if let Some(ms) = again {
                                SetTimer(Some(self.hwnd), TIMER_AGAIN, ms, None);
                            }
                            if moves {
                                SetTimer(Some(self.hwnd), TIMER_SPIN, 30, None);
                            }
                        }
                    }
                }
            }
            Report::Trouble(trouble) => self.data.borrow_mut().trouble = Some((PAGES[self.page.get()].name, trouble)),
            Report::Unsure(undo) => {
                // Going back leads to how it was before the first of them.
                let mut unsure = self.unsure.borrow_mut();
                let undo = unsure.take().map_or(undo, |(first, _)| first);
                *unsure = Some((undo, Instant::now()));
                drop(unsure);
                self.count_down();
            }
        }
        self.invalidate();
    }

    fn count_down(&self) {
        let left = self.unsure.borrow().as_ref().map(|(_, since)| PATIENCE.saturating_sub(since.elapsed()));
        let left = match left {
            Some(left) if left.is_zero() => return self.confirm(false),
            left => left.map(|l| l.as_secs_f32().ceil() as u64),
        };
        self.data.borrow_mut().unsure = left;
        if left.is_some() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_UNSURE, 250, None) };
        }
        self.invalidate();
    }

    fn confirm(&self, keep: bool) {
        let undo = self.unsure.take();
        self.data.borrow_mut().unsure = None;
        if let Some((undo, _)) = undo.filter(|_| !keep) {
            self.worker.undo(undo);
        }
        self.look_outside();
        self.invalidate();
    }

    /// Carries out a change, and shows it as done meanwhile.
    fn change(&self, panel: &'static Panel, key: String, change: Change) {
        {
            let mut data = self.data.borrow_mut();
            data.trouble = None;
            let shown = data.system.get_mut(panel.name);
            let row = shown.and_then(|s| s.groups.iter_mut().flat_map(|g| &mut g.rows).find(|r| r.key == key));
            if let Some(row) = row {
                match (&mut row.control, &change) {
                    (Control::Switch(now), Change::Switch(new)) => *now = *new,
                    (Control::Choice { at, .. }, Change::Choose(new)) => *at = Some(*new),
                    (Control::Slider { at, .. }, Change::Slide(new)) => *at = *new,
                    (Control::Field { text, .. }, Change::Write(new)) => text.clone_from(new),
                    _ => {}
                }
            }
        }
        self.worker.change(panel, key, change);
        self.invalidate();
    }

    /// Whether the user says yes.
    fn sure(&self, question: &str) -> bool {
        let title = tr("Settings", "Configuración");
        let flags = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2;
        unsafe { MessageBoxW(Some(self.hwnd), &HSTRING::from(question), &HSTRING::from(title), flags) == IDYES }
    }

    fn scrollbar(&self, ui: &Ui, content: RectF) {
        let s = ui.s;
        let visible = height(&content);
        let total = self.length.get();
        if total <= visible {
            return;
        }
        let track = RectF { left: content.right - 14.0 * s, ..content };
        let touch = ui.touch(id("scrollbar"), track);
        let length = (visible * visible / total).max(36.0 * s);
        if touch.moved {
            let at = ((ui.pointer.1 - content.top - length / 2.0) / (visible - length)).clamp(0.0, 1.0);
            self.scroll_goal.set(at * (total - visible));
            self.scroll.set(self.scroll_goal.get());
        }
        let y = content.top + self.scroll.get() / (total - visible) * (visible - length);
        let thick = if touch.hover || touch.held { 6.0 * s } else { 3.0 * s };
        ui.fill(rect(content.right - 4.0 * s - thick, y, thick, length), 3.0, ui.t.colors.text_disabled);
    }

    fn paint(&self) {
        self.clamp_scroll();
        let elapsed = self.clock.frame();
        self.scroll.set(self.glide.go(self.scroll.get(), self.scroll_goal.get(), elapsed, 30.0, 0.5));
        self.entered.set(self.entering.go(self.entered.get(), 1.0, elapsed, 24.0, 0.005));
        let moving = self.scroll.get() != self.scroll_goal.get() || self.entered.get() != 1.0;
        self.clock.keep(moving);
        let result = match &*self.view.borrow() {
            Some(view) => view.surface.draw(|c| {
                if let Some(color) = view.theme.window.backdrop(view.translucent) {
                    let (w, h) = self.client();
                    c.fill(rect(0.0, 0.0, w as f32, h as f32), color);
                }
                self.pass(view, Some(c), Event::None);
                self.buttons.draw(self.hwnd, c, &view.gfx, &view.theme, self.client().0 as f32, view.translucent)
            }),
            None => return,
        };
        if let Err(e) = result {
            log!("paint: {e}");
            self.rebuild_in(200);
        } else if velora_core::ui::restless() || moving || self.local.borrow().shown.is_some() {
            self.invalidate();
        }
    }

    fn clamp_scroll(&self) {
        let limit = (self.length.get() - height(&self.content())).max(0.0);
        self.scroll_goal.set(self.scroll_goal.get().clamp(0.0, limit));
        self.scroll.set(self.scroll.get().clamp(0.0, limit));
    }

    fn rebuild_in(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, ms, None) };
    }

    // Input.

    fn react(&self, event: Event) {
        let actions = match &*self.view.borrow() {
            Some(view) => self.pass(view, None, event),
            None => return,
        };
        if event == Event::Release {
            self.active.set(None);
            self.save_pending();
            if self.stale.get() {
                self.reload();
            }
        }
        // By now nothing is borrowed, so menus and dialogs may run their own message loops.
        actions.into_iter().for_each(|a| self.run(a));
        self.invalidate();
    }

    // Shortcuts.

    fn record(&self, path: String, more: bool) {
        recorder::start(self.hwnd, MSG_KEYS, shortcuts::is_mac(shortcuts::group(&path)));
        let mut local = self.local.borrow_mut();
        local.refused = None;
        local.recording = Some(Recording { path, more, held: 0 });
        self.give_up_later();
    }

    /// Nobody can type anywhere meanwhile, so it does not wait for ever.
    fn give_up_later(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_KEYS, 20_000, None) };
    }

    fn stop_recording(&self) {
        if self.local.borrow_mut().recording.take().is_some() {
            recorder::stop();
            self.invalidate();
        }
    }

    fn heard(&self, heard: Heard) {
        match heard {
            Heard::Held(held) => {
                recorder::look_again();
                self.give_up_later();
                if let Some(recording) = &mut self.local.borrow_mut().recording {
                    recording.held = held;
                }
            }
            Heard::Chord(chord) => {
                unsafe { SetTimer(Some(self.hwnd), TIMER_KEYS, 3_000, None) };
                let recording = self.local.borrow_mut().recording.take();
                if let Some(recording) = recording {
                    self.take(&recording, chord);
                }
            }
            Heard::Nothing => self.local.borrow_mut().recording = None,
            // Unless another one has begun meanwhile.
            Heard::Over if self.local.borrow().recording.is_none() => recorder::stop(),
            Heard::Over => {}
        }
        self.invalidate();
    }

    /// Gives some keys to a shortcut, taking them away from another one if the user agrees.
    fn take(&self, recording: &Recording, chord: Chord) {
        let path = &recording.path;
        let refuse = |why| self.local.borrow_mut().refused = Some((path.clone(), why));
        if let Some(why) = shortcuts::refusal(path, chord) {
            return refuse(why);
        }
        let read = |path: &str| shortcuts::read(config::at(&self.data.borrow().config, path).as_str().unwrap_or_default()).unwrap_or_default();
        let write = |path: &str, all: &[Chord]| {
            let text = shortcuts::write(all, shortcuts::is_mac(shortcuts::group(path)));
            (Scope::Config, path.to_owned(), Some(json!(text)))
        };
        let other = shortcuts::owner(path, chord, |path| config::at(&self.data.borrow().config, path).as_str().map(|t| t.to_owned()));
        let mut changes = Vec::new();
        if let Some(other) = other {
            let same = |c: &Chord| c.mods == chord.mods && shortcuts::here(c.key) == shortcuts::here(chord.key);
            let left: Vec<Chord> = read(other.path).into_iter().filter(|c| !same(c)).collect();
            if left.is_empty() && !shortcuts::can_be_empty(other.path) {
                return refuse(tr("Those keys bring Velora back. Choose others for that first.", "Esas teclas sirven para volver a Velora. Elige antes otras para eso."));
            }
            let place = shortcuts::sections().iter().find(|s| s.items.iter().any(|i| i.path == other.path)).map_or("", |s| localized(s.title));
            let keys = chord.shown(shortcuts::is_mac(shortcuts::group(path)));
            let name = localized(other.label);
            let question = tr(
                "{} already belongs to “{}” ({}).\n\nUse it here and take it away from there?",
                "{} ya es de «{}» ({}).\n\n¿Usarla aquí y quitarla de allí?",
            );
            let question = velora_core::i18n::fill(question, &[&keys, name, place]);
            if !self.sure(&question) {
                return;
            }
            changes.push(write(other.path, &left));
        }
        let mut mine = if recording.more { read(path) } else { Vec::new() };
        if !mine.contains(&chord) {
            mine.push(chord);
        }
        changes.push(write(path, &mine));
        self.save_all(&changes);
    }

    fn save_pending(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SAVE) };
        let pending = self.pending.take();
        if !pending.is_empty() {
            self.save_all(&pending);
        }
    }

    fn save(&self, scope: Scope, path: &str, value: Option<Value>) {
        self.save_all(&[(scope, path.to_owned(), value)]);
    }

    fn save_all(&self, changes: &[simple::Change]) {
        let theme_id = self.data.borrow().theme_id.clone();
        // What goes back to how it comes is written all the same: another version could come in another way.
        let whole: Vec<simple::Change> = changes
            .iter()
            .map(|(scope, path, value)| {
                let value = value.clone().or_else(|| (*scope == Scope::Config).then(|| config::at(&self.data.borrow().config_base, path).clone()));
                (*scope, path.clone(), value)
            })
            .collect();
        config::change(&theme_id, &whole);
        if whole.iter().any(|(scope, ..)| *scope == Scope::Config) {
            // Desktop may not be running, so this does not wait for it.
            integration::sync(&config::Config::load());
        }
    }

    /// Shows some changes now, and saves them soon.
    fn put(&self, changes: Vec<simple::Change>) {
        self.data.borrow_mut().apply(&changes);
        let mut pending = self.pending.borrow_mut();
        for change in changes {
            pending.retain(|(scope, path, _)| (*scope, path) != (change.0, &change.1));
            pending.push(change);
        }
        drop(pending);
        if self.active.get().is_none() {
            self.save_pending();
        } else {
            // Not restarted by further movement, so the desktop follows along.
            unsafe { SetTimer(Some(self.hwnd), TIMER_SAVE, 70, None) };
        }
    }

    fn to_screen(&self, r: RectF) -> RECT {
        let mut p = POINT { x: r.left as i32, y: r.top as i32 };
        let _ = unsafe { ClientToScreen(self.hwnd, &mut p) };
        RECT { left: p.x, top: p.y, right: p.x + (r.right - r.left) as i32, bottom: p.y + height(&r) as i32 }
    }

    fn popup(&self, menu: &Menu, at: RectF) -> u32 {
        let r = self.to_screen(at);
        menu.popup(self.hwnd, r.left, r.bottom + 2, TPM_LEFTALIGN)
    }

    fn run(&self, action: Action) {
        match action {
            Action::Set { scope, path, value } => self.put(vec![(scope, path, Some(value))]),
            Action::Change(changes) => self.put(changes),
            Action::ChooseLook { one, at } => {
                let now = one.choice(&self.data.borrow().values());
                let menu = Menu::new();
                for (i, name) in one.choices().iter().enumerate() {
                    menu.check(now == Some(i), i as u32 + 1, name);
                }
                if let Some(which) = (self.popup(&menu, at) as usize).checked_sub(1) {
                    let changes = one.choose(which, &self.data.borrow().values());
                    self.put(changes);
                }
            }
            Action::AnswerReports => reports::offer(),
            Action::OpenReports => drop(process::open_folder(&reports::folder().to_string_lossy())),
            Action::DeleteReports => {
                if self.sure(tr("Delete every report of a failure?", "¿Borrar todos los informes de fallos?")) {
                    reports::remove_all();
                    self.reload();
                }
            }
            Action::ShowEverything(everything) => {
                self.local.borrow_mut().view = None;
                self.scroll.set(0.0);
                self.scroll_goal.set(0.0);
                self.put(vec![(Scope::Config, "settings.mode".into(), Some(json!(if everything { "advanced" } else { "simple" })))]);
            }
            Action::Reset { scope, path } => self.save(scope, &path, None),
            Action::Choose { scope, path, options, at } => {
                let current = {
                    let data = self.data.borrow();
                    let root = if scope == Scope::Config { &data.config } else { &data.theme };
                    config::at(root, &path).as_str().unwrap_or_default().to_owned()
                };
                let menu = Menu::new();
                for (i, (option, label)) in options.iter().enumerate() {
                    menu.check(*option == current, i as u32 + 1, label);
                }
                if let Some((option, _)) = (self.popup(&menu, at) as usize).checked_sub(1).and_then(|i| options.get(i)) {
                    if option == OTHER {
                        return self.open_edit(Editing::Option { scope, path }, at, &current, false);
                    }
                    // A keyboard can only use a layout that Windows has.
                    if path.starts_with("keyboard.devices.") && path.ends_with(".layout") && !option.is_empty() {
                        let id = languages::plain(option);
                        if !self.data.borrow().keyboard.layouts.iter().any(|l| l.id == id) {
                            log!("add {id}: {}", languages::add(id));
                            self.look_at_keyboard_soon();
                        }
                    }
                    self.save(scope, &path, Some(json!(option)));
                }
            }
            Action::ChooseFont { paths, at } => self.choose_font(&paths, at),
            Action::Group(group) => {
                let mut local = self.local.borrow_mut();
                (local.group, local.refused) = (Some(group), None);
            }
            Action::Record { path, more } => self.record(path, more),
            Action::ResetKeys => {
                if self.sure(tr("Put every shortcut back to its first keys?", "¿Devolver todos los atajos a sus teclas de fábrica?")) {
                    let all: Vec<simple::Change> = shortcuts::items().map(|i| (Scope::Config, i.path.to_owned(), None)).collect();
                    self.save_all(&all);
                }
            }
            Action::Edit { scope, path, text, at } => {
                let centered = !matches!(kind(scope, &path), Some(Kind::Text | Kind::Model(_)));
                self.open_edit(Editing::Option { scope, path }, at, &text, centered);
            }
            Action::Expand(path) => {
                let mut local = self.local.borrow_mut();
                local.picker = None;
                local.expanded = if local.expanded.as_ref() == Some(&path) { None } else { Some(path) };
            }
            Action::UseTheme(theme_id) => self.save(Scope::Config, "appearance.theme", Some(json!(theme_id))),
            Action::ThemeMenu { id, name_at } => self.theme_menu(&id, name_at),
            Action::NewTheme => {
                let current = self.data.borrow().theme_id.clone();
                self.create_theme(&current);
            }
            Action::KeepChanges => {
                let current = self.data.borrow().theme_id.clone();
                if self.create_theme(&current) {
                    config::clear_custom();
                }
            }
            Action::DiscardChanges => config::clear_custom(),
            Action::Import => self.import(),
            Action::AddWallpaper => self.add_wallpaper(),
            Action::RemoveWallpaper(path) => self.remove_wallpaper(&path),
            Action::OpenThemes => {
                process::open_folder(&theme::folder().to_string_lossy());
            }
            Action::Licences => {
                let file = std::env::current_exe().map(|p| p.with_file_name("velora-libraries-license.txt")).unwrap_or_default();
                process::open(None, &file.to_string_lossy(), "");
            }
            Action::OpenData => {
                process::open_folder(&log::data_dir().to_string_lossy());
            }
            Action::OpenConfig => {
                if !config::path().exists() {
                    // Something to edit: the defaults.
                    let _ = config::write_json(&config::path(), &config::complete());
                }
                open_text(&config::path());
            }
            Action::SignIn(id) => {
                if let Some(agent) = agents::installed().into_iter().find(|a| a.id == id) {
                    agents::sign_in(&agent, &Config::load().ai);
                    // Asked again when the user comes back from it.
                    self.accounts_stale.set(true);
                }
            }
            Action::Introduction => {
                if let Some(own) = process::component(process::SETTINGS)
                    && let Err(e) = process::spawn(&own, process::INTRODUCTION)
                {
                    log!("introduction: {e}");
                }
            }
            Action::UseExplorer => {
                ipc::send(ipc::DESKTOP_CLASS, ipc::Command::UseExplorer);
            }
            Action::AddLanguage(at) => {
                let here: Vec<String> = self.data.borrow().keyboard.layouts.iter().map(|l| l.id.clone()).collect();
                let menu = Menu::new();
                let new: Vec<_> = languages::COMMON.iter().filter(|(id, _)| !here.iter().any(|h| h == id)).collect();
                for (i, (_, name)) in new.iter().enumerate() {
                    menu.check_in_column(false, i > 0 && i % 14 == 0, i as u32 + 1, name);
                }
                if let Some((id, name)) = (self.popup(&menu, at) as usize).checked_sub(1).and_then(|i| new.get(i)) {
                    log!("add {name}: {}", languages::add(id));
                    self.look_at_keyboard_soon();
                }
            }
            Action::RemoveLanguage(id) => {
                log!("remove {id}: {}", languages::remove(&id));
                self.look_at_keyboard_soon();
            }
            Action::RetireMagicKey => {
                magickey::retire();
                self.look_at_keyboard_soon();
            }
            Action::ReachEverything(on) => {
                let window = self.hwnd.0 as isize;
                everywhere::ask(on, move || {
                    let _ = unsafe { PostMessageW(Some(HWND(window as *mut _)), WM_TIMER, WPARAM(TIMER_KEYBOARD), LPARAM(0)) };
                });
            }
            Action::Panel { panel, key, change, question } => {
                if question.is_none_or(|q| self.sure(&q)) {
                    self.change(panel, key, change);
                }
            }
            Action::PanelChoose { panel, key, options, now, at } => {
                let menu = Menu::new();
                // As many as fit comfortably in one column of a small screen.
                const PER_COLUMN: usize = 30;
                for (i, label) in options.iter().enumerate() {
                    menu.check_in_column(now == Some(i), i > 0 && i % PER_COLUMN == 0, i as u32 + 1, label);
                }
                if let Some(i) = (self.popup(&menu, at) as usize).checked_sub(1).filter(|i| now != Some(*i)) {
                    self.change(panel, key, Change::Choose(i));
                }
            }
            Action::PanelEdit { panel, key, text, at, secret } => {
                self.open_edit(Editing::Row { panel, key }, at, &text, false);
                if secret && let Some((edit, _)) = &*self.edit.borrow() {
                    unsafe { SendMessageW(*edit, EM_SETPASSWORDCHAR, Some(WPARAM('●' as usize)), None) };
                }
            }
            Action::Confirm(keep) => self.confirm(keep),
            Action::Go(name, target) => {
                if let Some(page) = PAGES.iter().position(|p| p.name == name) {
                    self.show_target(page, &target);
                }
            }
            Action::Repeat(change) => {
                let (what, value) = {
                    let keyboard = &mut self.data.borrow_mut().keyboard;
                    match change {
                        Repeat::Delay(delay) => {
                            keyboard.delay = delay;
                            (SPI_SETKEYBOARDDELAY, delay)
                        }
                        Repeat::Speed(speed) => {
                            keyboard.speed = speed;
                            (SPI_SETKEYBOARDSPEED, speed)
                        }
                    }
                };
                if let Err(e) = unsafe { SystemParametersInfoW(what, value, None, SPIF_UPDATEINIFILE) } {
                    log!("key repetition: {e}");
                }
            }
        }
    }

    // Themes.

    /// Copies a theme, uses it, and lets the user name it.
    fn create_theme(&self, from: &str) -> bool {
        let base = tr("My theme", "Mi tema");
        let taken: Vec<String> = self.data.borrow().themes.iter().map(|(_, name)| name.clone()).collect();
        let name = (1..)
            .map(|n| if n == 1 { base.to_owned() } else { format!("{base} {n}") })
            .find(|n| !taken.contains(n))
            .unwrap();
        match theme::duplicate(from, &name) {
            Ok(new) => {
                self.save(Scope::Config, "appearance.theme", Some(json!(new)));
                true
            }
            Err(e) => {
                self.complain(&e);
                false
            }
        }
    }

    fn theme_menu(&self, theme_id: &str, name_at: RectF) {
        const USE: u32 = 1;
        const COPY: u32 = 2;
        const RENAME: u32 = 3;
        const EXPORT: u32 = 4;
        const EDIT: u32 = 5;
        const DELETE: u32 = 6;
        const PROBLEMS: u32 = 7;
        let own = !theme::is_built_in(theme_id);
        let problems = Theme::prepare(theme_id, false).problems;
        let menu = Menu::new();
        menu.item(USE, tr("Use this theme", "Usar este tema"))
            .glyph('\u{E771}')
            .item(COPY, tr("Duplicate", "Duplicar"))
            .glyph('\u{E8C8}')
            .item_if(own, RENAME, tr("Rename", "Cambiar nombre"))
            .glyph('\u{E8AC}')
            .separator()
            .item(EXPORT, tr("Export…", "Exportar…"))
            .glyph('\u{EDE1}')
            .item_if(own, EDIT, tr("Edit JSON", "Editar JSON"))
            .glyph('\u{E70F}');
        if !problems.is_empty() {
            menu.item(PROBLEMS, tr("Show problems", "Ver los problemas"));
        }
        menu.separator().item_if(own, DELETE, tr("Delete", "Eliminar")).glyph('\u{E74D}');
        match self.popup(&menu, name_at) {
            USE => self.save(Scope::Config, "appearance.theme", Some(json!(theme_id))),
            COPY => {
                self.create_theme(theme_id);
            }
            RENAME => {
                let name = self.data.borrow().theme_name(theme_id);
                let middle = (name_at.top + name_at.bottom) / 2.0;
                let s = frame::scale(self.hwnd);
                let at = RectF { top: middle - 15.0 * s, bottom: middle + 15.0 * s, ..name_at };
                self.open_edit(Editing::ThemeName(theme_id.to_owned()), at, &name, false);
            }
            EXPORT => self.export(theme_id),
            EDIT => open_text(&theme::file(theme_id)),
            PROBLEMS => self.complain(&problems.join("\n")),
            DELETE => {
                let name = self.data.borrow().theme_name(theme_id);
                let question = velora_core::i18n::fill(tr("Delete the theme “{}”?", "¿Eliminar el tema «{}»?"), &[&name]);
                let flags = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2;
                let title = tr("Settings", "Configuración");
                let answer = unsafe { MessageBoxW(Some(self.hwnd), &HSTRING::from(question), &HSTRING::from(title), flags) };
                if answer == IDYES {
                    self.delete_theme(theme_id);
                }
            }
            _ => {}
        }
    }

    fn delete_theme(&self, theme_id: &str) {
        if let Err(e) = std::fs::remove_file(theme::file(theme_id)) {
            return self.complain(&e.to_string());
        }
        // Whatever used it goes back to what Velora comes with.
        let chosen = config::Config::load().appearance;
        for (path, value, fallback) in [
            ("appearance.theme", chosen.theme, theme::AUTO),
            ("appearance.light", chosen.light, "light"),
            ("appearance.dark", chosen.dark, "dark"),
        ] {
            if value == theme_id {
                config::set(path, json!(fallback));
            }
        }
        ipc::announce_config();
    }

    fn export(&self, theme_id: &str) {
        let whole = theme::complete(theme_id, &mut Vec::new());
        let save = || -> Result<Option<String>> {
            let dialog: IFileSaveDialog = unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)? };
            unsafe { dialog.SetFileName(&HSTRING::from(theme::file_name(theme_id)))? };
            self.ask(&dialog.cast()?)
        };
        match save() {
            Ok(Some(path)) => {
                if let Err(e) = config::write_json(std::path::Path::new(&path), &whole) {
                    self.complain(&e.to_string());
                }
            }
            Ok(None) => {}
            Err(e) => self.complain(&e.message()),
        }
    }

    fn import(&self) {
        let open = || -> Result<Option<String>> {
            let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)? };
            self.ask(&dialog.cast()?)
        };
        let path = match open() {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(e) => return self.complain(&e.message()),
        };
        let read = || -> std::result::Result<String, String> {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let value: Value = serde_json::from_str(text.trim_start_matches('\u{FEFF}')).map_err(|e| e.to_string())?;
            if !value.is_object() {
                return Err(tr("This is not a theme.", "Esto no es un tema.").into());
            }
            let stem = std::path::Path::new(&path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let name = value["name"].as_str().unwrap_or(&stem).to_owned();
            theme::save_new(&value, &name)
        };
        match read() {
            Ok(new) => {
                self.save(Scope::Config, "appearance.theme", Some(json!(new)));
                let problems = Theme::prepare(&new, false).problems;
                if !problems.is_empty() {
                    let intro = tr(
                        "The theme works, but some options were ignored:",
                        "El tema funciona, pero se ignoraron algunas opciones:",
                    );
                    self.complain(&format!("{intro}\n\n{}", problems.join("\n")));
                }
            }
            Err(e) => self.complain(&e),
        }
    }

    /// Shows a file dialog. `None` when the user cancels.
    fn ask(&self, dialog: &IFileDialog) -> Result<Option<String>> {
        unsafe {
            let name = HSTRING::from(tr("Velora theme (*.json)", "Tema de Velora (*.json)"));
            let filter = COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: w!("*.json") };
            dialog.SetFileTypes(&[filter])?;
            dialog.SetDefaultExtension(w!("json"))?;
            if dialog.Show(Some(self.hwnd)).is_err() {
                return Ok(None);
            }
            Ok(Some(take_pwstr(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)))
        }
    }

    fn complain(&self, message: &str) {
        log!("{message}");
        let title = tr("Settings", "Configuración");
        unsafe { MessageBoxW(Some(self.hwnd), &HSTRING::from(message), &HSTRING::from(title), MB_ICONWARNING) };
    }

    fn choose_font(&self, paths: &[String], at: RectF) {
        let fonts = match &*self.view.borrow() {
            Some(view) => view.gfx.font_families(),
            None => return,
        };
        let current = config::at(&self.data.borrow().theme, &paths[0]).as_str().unwrap_or_default().to_owned();
        let menu = Menu::new();
        // As many as fit comfortably in one column of a small screen.
        const PER_COLUMN: usize = 32;
        for (i, name) in fonts.iter().enumerate() {
            menu.check_in_column(*name == current, i > 0 && i % PER_COLUMN == 0, i as u32 + 1, name);
        }
        if let Some(name) = (self.popup(&menu, at) as usize).checked_sub(1).and_then(|i| fonts.get(i)) {
            self.put(paths.iter().map(|p| (Scope::Theme, p.clone(), Some(json!(name)))).collect());
        }
    }

    // Text boxes.

    fn open_edit(&self, what: Editing, at: RectF, text: &str, centered: bool) {
        self.end_edit();
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return };
        let s = view.scale;
        let px = (view.theme.window.font_size + 0.5) * s;
        let line = (px * 1.45).round();
        let top = ((at.top + at.bottom - line) / 2.0).round();
        let inner = RectF { left: at.left + 9.0 * s, right: at.right - 9.0 * s, top, bottom: top + line };
        let options = edit::Options {
            text,
            area: self.to_screen(inner),
            font: &view.theme.fonts.text,
            px,
            centered,
            border: false,
            selection: (0, -1),
            background: view.theme.window.control,
            foreground: view.theme.colors.text.alpha(1.0),
            paths: false,
            message: MSG_EDITED,
        };
        match edit::open(self.hwnd, &options) {
            Ok(edit) => {
                self.edit.replace(Some((edit, what)));
            }
            Err(e) => log!("text box: {e}"),
        }
    }

    fn end_edit(&self) {
        let open = self.edit.take();
        if let Some((edit, _)) = open {
            edit::close(edit);
            self.invalidate();
        }
    }

    fn edit_search(&self) {
        let field = self.search_field();
        let s = frame::scale(self.hwnd);
        let query = self.local.borrow().search.clone();
        self.open_edit(Editing::Search, RectF { right: field.right - 26.0 * s, ..field }, &query, false);
    }

    fn edited(&self, how: usize, handle: isize) {
        let ours = self.edit.borrow().as_ref().is_some_and(|(e, _)| e.0 as isize == handle);
        if !ours {
            return;
        }
        let Some((edit, what)) = self.edit.take() else { return };
        let text = edit::close(edit).trim().to_owned();
        self.invalidate();
        match what {
            Editing::Search if how == edit::CANCELLED => self.local.borrow_mut().search.clear(),
            Editing::Search => {}
            Editing::Row { panel, key } if how != edit::CANCELLED => self.change(panel, key, Change::Write(text)),
            _ if how == edit::CANCELLED || text.is_empty() => {}
            Editing::Row { .. } => {}
            Editing::ThemeName(theme_id) => theme::edit(&theme_id, "name", Some(json!(text))),
            Editing::Option { scope, path } => {
                let Some(kind) = kind(scope, &path) else { return };
                let value = match kind {
                    Kind::Number { .. } => {
                        let digits = text.trim_end_matches(|c: char| !c.is_ascii_digit()).replace(',', ".");
                        digits.parse::<f64>().map(|n| json!(n)).unwrap_or(json!(text))
                    }
                    _ => json!(text),
                };
                // The same check a theme file goes through.
                match kind.check(&value) {
                    Ok(value) => self.save(scope, &path, Some(value)),
                    Err(_) => unsafe {
                        let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONWARNING);
                    },
                }
            }
        }
    }

    fn search_changed(&self) {
        let text = match &*self.edit.borrow() {
            Some((edit, Editing::Search)) => edit::text(*edit).trim().to_owned(),
            _ => return,
        };
        let mut local = self.local.borrow_mut();
        if local.search != text {
            *local = Local { search: text, ..Local::default() };
            drop(local);
            self.scroll.set(0.0);
            self.scroll_goal.set(0.0);
            self.invalidate();
        }
    }

    fn is_caption(&self, p: POINT) -> bool {
        (p.y as f32) < TITLE * frame::scale(self.hwnd)
    }
}

fn height_of(r: &RECT) -> i32 {
    velora_core::win::height(r)
}

fn kind(scope: Scope, path: &str) -> Option<Kind> {
    let pages = if scope == Scope::Config { schema::CONFIG } else { schema::THEME };
    schema::find(pages, path).map(|i| i.kind)
}

/// Opens a JSON file for editing, whatever program the user has for it.
fn open_text(path: &std::path::Path) {
    if !process::open(None, &path.to_string_lossy(), "") {
        process::open(None, "notepad.exe", &format!("\"{}\"", path.display()));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let window = Rc::from_raw(raw);
        if window.buttons.watch(hwnd, msg, w) {
            window.invalidate();
        }
        if let Some(result) = frame::handle(hwnd, msg, w, l, |p| window.is_caption(p)) {
            return result;
        }
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                window.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => {
                let active = w.0 != 0 || window.edit.borrow().is_some();
                return DefWindowProcW(hwnd, msg, WPARAM(active as usize), l);
            }
            WM_SIZE => {
                let (w, h) = window.client();
                if w == 0 || h == 0 {
                    return LRESULT(0); // Minimized.
                }
                window.end_edit();
                let failed = match &*window.view.borrow() {
                    Some(view) => view.surface.resize(w as u32, h as u32).is_err(),
                    None => return LRESULT(0),
                };
                if failed {
                    window.rebuild_in(200);
                } else {
                    window.paint();
                }
            }
            WM_ENTERSIZEMOVE => window.end_edit(),
            WM_GETMINMAXINFO => {
                let s = frame::scale(hwnd);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (860.0 * s) as i32, y: (480.0 * s) as i32 };
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                let _ = SetWindowPos(hwnd, None, r.left, r.top, width(r), height_of(r), flags);
                window.rebuild_in(10);
            }
            WM_SETTINGCHANGE => window.reload(),
            MSG_KEYS => window.heard(Heard::read(w, l)),
            WM_ACTIVATE => {
                const INACTIVE: usize = 0;
                if w.0 & 0xFFFF == INACTIVE {
                    window.stop_recording();
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                window.stop_recording();
                let _ = SetFocus(Some(hwnd));
                window.pointer.set(point());
                SetCapture(hwnd);
                window.react(Event::Press);
            }
            WM_MOUSEMOVE => {
                window.pointer.set(point());
                if window.active.get().is_some() {
                    window.react(Event::Drag);
                } else {
                    window.invalidate();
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
                window.pointer.set((-1.0, -1.0));
                window.invalidate();
            }
            WM_LBUTTONUP => {
                window.pointer.set(point());
                window.react(Event::Release);
                let _ = ReleaseCapture();
            }
            WM_CAPTURECHANGED => {
                if window.active.take().is_some() {
                    window.save_pending();
                    window.reload();
                }
            }
            WM_MOUSEWHEEL => {
                let mut p = point_from(l);
                let _ = ScreenToClient(hwnd, &mut p);
                if contains(&window.content(), p.x as f32, p.y as f32) {
                    window.end_edit();
                    let step = -(hiword(w) as f32) / WHEEL_DELTA as f32 * 110.0 * frame::scale(hwnd);
                    window.scroll_goal.set(window.scroll_goal.get() + step);
                    window.clamp_scroll();
                    window.clock.wake();
                    window.invalidate();
                } else if contains(&window.nav_area(), p.x as f32, p.y as f32) {
                    let step = -(hiword(w) as f32) / WHEEL_DELTA as f32 * 76.0 * frame::scale(hwnd);
                    window.scroll_nav(window.nav.get() + step);
                    window.invalidate();
                }
            }
            WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
                VK_ESCAPE => {
                    let group = window.local.borrow().group;
                    window.local.replace(Local { group, ..Local::default() });
                    window.invalidate();
                }
                VK_F if key_down(VK_CONTROL.0) => window.edit_search(),
                VK_TAB if key_down(VK_CONTROL.0) => {
                    let step = if key_down(VK_SHIFT.0) { PAGES.len() - 1 } else { 1 };
                    window.show_page((window.page.get() + step) % PAGES.len());
                }
                _ => {}
            },
            WM_SETFOCUS => {
                window.look_outside();
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_INPUT => {
                if PAGES[window.page.get()].name == "keyboard"
                    && let Some(key) = devices::of_input(l)
                    && window.data.borrow().keyboard.typing.as_ref() != Some(&key)
                {
                    window.data.borrow_mut().keyboard.typing = Some(key);
                    window.invalidate();
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            MSG_PICTURE => {
                let (choice, pixels) = *Box::from_raw(l.0 as *mut (String, Pixels));
                let bitmap = window.view.borrow().as_ref().and_then(|v| v.gfx.bitmap(&pixels).ok());
                if let Some(bitmap) = bitmap {
                    window.data.borrow_mut().pictures.insert(choice, bitmap);
                    window.invalidate();
                }
            }
            MSG_SYSTEM => window.report(*Box::from_raw(l.0 as *mut Report)),
            MSG_ACCOUNTS => {
                window.data.borrow_mut().accounts = Some(*Box::from_raw(l.0 as *mut Vec<agents::Account>));
                window.invalidate();
            }
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), w.0);
                match w.0 {
                    TIMER_SAVE => window.save_pending(),
                    TIMER_WANTED => window.local.borrow_mut().wanted = None,
                    TIMER_KEYS => {
                        let _ = KillTimer(Some(hwnd), TIMER_KEYS);
                        window.stop_recording();
                        // Also if the end of the last press was missed.
                        recorder::stop();
                    }
                    TIMER_KEYBOARD => window.look_outside(),
                    TIMER_AGAIN => {
                        if let Some(panel) = PAGES[window.page.get()].panel {
                            window.worker.read(panel);
                        }
                    }
                    TIMER_SPIN => {
                        let moves = window.data.borrow().system.get(PAGES[window.page.get()].name).is_some_and(|s| {
                            s.groups.iter().flat_map(|g| &g.rows).any(|r| r.control == Control::Progress(None))
                        });
                        if moves {
                            window.invalidate();
                            SetTimer(Some(hwnd), TIMER_SPIN, 30, None);
                        }
                    }
                    TIMER_UNSURE => window.count_down(),
                    TIMER_REBUILD => {
                        if let Err(e) = window.build() {
                            log!("rebuild: {e}");
                            window.rebuild_in(1000);
                        }
                    }
                    _ => {}
                }
            }
            WM_CTLCOLOREDIT => return edit::colors(w),
            WM_COMMAND if (w.0 >> 16) as u32 == EN_CHANGE => window.search_changed(),
            MSG_EDITED => window.edited(w.0, l.0),
            MSG_PAGE if w.0 == usize::MAX => window.edit_search(),
            MSG_PAGE => window.show_page(w.0),
            WM_COPYDATA => {
                let data = &*(l.0 as *const COPYDATASTRUCT);
                if data.dwData != SHOW || data.lpData.is_null() {
                    return LRESULT(0);
                }
                let text = std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2);
                let text = String::from_utf16_lossy(text);
                let (page, target) = text.split_once('\0').unwrap_or((&text, ""));
                if let Some(page) = PAGES.iter().position(|p| p.name == page) {
                    window.show_target(page, target);
                }
                return LRESULT(1);
            }
            m if m == ipc::config_message() => window.reload(),
            WM_NCDESTROY => {
                // Without its window nobody could say that it is good.
                window.confirm(false);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(raw));
                PostQuitMessage(0);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
