//! What each page contains. Options come from the schema in `velora_core::theme`, so a new one only needs to
//! be described there to appear here.

use crate::pc;
use crate::picker::{self, Picker};
use velora_core::ui::{Align, Ui, height, id, inset, on, width};
use velora_core::shortcuts;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use velora_core::agents::{self, Account};
use velora_core::config::{self, KeyboardOptions};
use velora_core::backdrop;
use velora_core::gfx::{self, Bitmap, RectF, rect};
use velora_core::i18n::{fill, plural, tr};
use velora_core::theme::color::{Paint, parse_paint};
pub use velora_core::theme::schema::Scope;
use velora_core::theme::schema::{self, Item, Kind, Section, localized};
use velora_core::theme::simple::{self, Simple};
use velora_core::settings::{self, SECTION, target_of};
use velora_core::reports::{self, Answer, Report};
use velora_core::theme::{self, AUTO, Color, MaterialKind, Theme};
use velora_core::wallpapers;
use velora_keyboard::devices::{self, Keyboard};
use velora_keyboard::languages::{self, Layout};
use velora_keyboard::{everywhere, magickey};
use crate::system::{Change, PANELS, Panel, Shown};
use std::sync::LazyLock;
use std::time::Instant;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETKEYBOARDDELAY, SPI_GETKEYBOARDSPEED, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

pub struct Page {
    pub about: &'static settings::Page,
    /// The settings of Windows it is about, instead of those of Velora.
    pub panel: Option<&'static Panel>,
}

impl std::ops::Deref for Page {
    type Target = settings::Page;
    fn deref(&self) -> &settings::Page {
        self.about
    }
}

pub static PAGES: LazyLock<Vec<Page>> =
    LazyLock::new(|| settings::PAGES.iter().map(|about| Page { about, panel: PANELS.iter().find(|p| p.name == about.name) }).collect());

/// Stands for writing a model that is not in the list.
pub const OTHER: &str = "\u{0}";

/// What the user asked for. Carried out by the window once the pass is over.
#[derive(Clone, Debug)]
pub enum Action {
    /// The value changes with every movement; saved a few times per second.
    Set { scope: Scope, path: String, value: Value },
    Reset { scope: Scope, path: String },
    /// Opens a menu below the control.
    Choose { scope: Scope, path: String, options: Vec<(String, String)>, at: RectF },
    ChooseFont { paths: Vec<String>, at: RectF },
    /// Several options at once, from a simple setting.
    Change(Vec<simple::Change>),
    ChooseLook { one: &'static Simple, at: RectF },
    /// Whether pages have every option, or only what matters the most.
    ShowEverything(bool),
    AnswerReports,
    OpenReports,
    DeleteReports,
    /// Waits for the new keys of a shortcut.
    Record { path: String, more: bool },
    Group(&'static str),
    /// Every shortcut goes back to its first keys.
    ResetKeys,
    /// Opens a text box over the control.
    Edit { scope: Scope, path: String, text: String, at: RectF },
    /// Shows or hides the colour picker of an option.
    Expand(String),
    UseTheme(String),
    ThemeMenu { id: String, name_at: RectF },
    NewTheme,
    Import,
    OpenThemes,
    /// Looks for a picture for the desktop.
    AddWallpaper,
    RemoveWallpaper(String),
    /// Turns the changes to a built-in theme into a theme of its own.
    KeepChanges,
    DiscardChanges,
    OpenData,
    Licences,
    OpenConfig,
    /// Changes the account of an agent.
    SignIn(String),
    /// Gives the desktop back to Explorer.
    UseExplorer,
    Introduction,
    /// Opens the list of languages to add.
    AddLanguage(RectF),
    RemoveLanguage(String),
    /// Closes MagicKey, whose work Velora does now.
    RetireMagicKey,
    /// Lets the shortcuts reach the programs of an administrator, or stops it.
    ReachEverything(bool),
    /// Settings of Windows itself, changed at once.
    Repeat(Repeat),
    /// Something in a page of Windows, asking first if there is a question.
    Panel { panel: &'static Panel, key: String, change: Change, question: Option<String> },
    PanelChoose { panel: &'static Panel, key: String, options: Vec<String>, now: Option<usize>, at: RectF },
    PanelEdit { panel: &'static Panel, key: String, text: String, at: RectF, secret: bool },
    /// Whether to keep what may have left the screen black.
    Confirm(bool),
    /// A page, and what to show in it.
    Go(&'static str, String),
}

/// Seconds that what somebody came looking for stands out.
pub const MARKED: f32 = 2.6;

/// How a key held down repeats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repeat {
    /// From 0, the shortest wait, to 3.
    Delay(u32),
    /// From 0 to 31, the fastest.
    Speed(u32),
}

/// Everything the pages show, read once and refreshed when something changes.
pub struct Data {
    pub config: Value,
    /// Defaults, to tell what was changed.
    pub config_base: Value,
    /// Theme being edited: the one in use.
    pub theme_id: String,
    pub theme: Value,
    pub theme_base: Value,
    pub themes: Vec<(String, String)>,
    previews: RefCell<HashMap<String, Rc<Theme>>>,
    pub changes: usize,
    /// Who each agent works for, once they have said it.
    pub accounts: Option<Vec<Account>>,
    pub keyboard: KeyboardFacts,
    /// Small versions of the wallpapers, as they become ready.
    pub pictures: HashMap<String, Bitmap>,
    /// The wallpapers the user added.
    pub added: Vec<String>,
    /// What each page of Windows has, once it has answered.
    pub system: HashMap<&'static str, Shown>,
    /// What went wrong the last time, and in which page.
    pub trouble: Option<(&'static str, String)>,
    /// Seconds left to say whether a change is good.
    pub unsure: Option<u64>,
    /// For what moves on its own.
    pub started: Instant,
    /// What was answered about each report of a failure.
    pub failures: Vec<Report>,
}

/// Whether the shortcuts reach the programs that run as administrator.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Reach {
    /// Not from this account.
    #[default]
    Impossible,
    Possible,
    /// The part that does it is of another version.
    Older,
    Complete,
}

impl Reach {
    fn read() -> Self {
        match () {
            _ if everywhere::is_installed() && everywhere::is_older() => Self::Older,
            _ if everywhere::is_installed() => Self::Complete,
            _ if everywhere::can_ask() => Self::Possible,
            _ => Self::Impossible,
        }
    }
}

/// What Windows knows about keyboards.
#[derive(Default)]
pub struct KeyboardFacts {
    pub connected: Vec<Keyboard>,
    /// The one a key was last pressed on.
    pub typing: Option<String>,
    pub layouts: Vec<Layout>,
    pub magickey: bool,
    /// Whether shortcuts work in programs of an administrator, or how they could.
    pub reach: Reach,
    pub delay: u32,
    pub speed: u32,
}

impl KeyboardFacts {
    pub fn read() -> Self {
        let (mut delay, mut speed) = (1u32, 31u32);
        let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        unsafe {
            let _ = SystemParametersInfoW(SPI_GETKEYBOARDDELAY, 0, Some((&raw mut delay).cast()), none);
            let _ = SystemParametersInfoW(SPI_GETKEYBOARDSPEED, 0, Some((&raw mut speed).cast()), none);
        }
        Self {
            connected: devices::connected(),
            typing: None,
            layouts: languages::installed(),
            magickey: magickey::is_running() || magickey::starts_with_windows(),
            reach: Reach::read(),
            delay,
            speed,
        }
    }
}

fn leaves(v: &Value) -> usize {
    v.as_object().map_or(1, |m| m.values().map(leaves).sum())
}

impl Data {
    pub fn load() -> Self {
        let current = Theme::load(theme::Surface::System);
        let theme_id = current.id.clone();
        let custom = config::custom();
        let mut quiet = Vec::new();
        let mut whole = theme::complete(&theme_id, &mut quiet);
        let theme_base = if theme::is_built_in(&theme_id) {
            whole.clone()
        } else {
            theme::source(theme::base_of(&whole)).unwrap_or_default()
        };
        let mut changes = 0;
        if theme::is_built_in(&theme_id) {
            for layer in ["all", theme_id.as_str()] {
                if custom[layer].is_object() {
                    changes += leaves(&custom[layer]);
                    theme::merge(&mut whole, &custom[layer], schema::THEME, &mut quiet);
                }
            }
        }
        Self {
            config: config::complete(),
            config_base: serde_json::from_str(config::DEFAULT).unwrap_or_default(),
            theme_id,
            theme: whole,
            theme_base,
            themes: theme::list(),
            previews: RefCell::default(),
            changes,
            accounts: None,
            keyboard: KeyboardFacts::default(),
            pictures: HashMap::new(),
            added: wallpapers::added().iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            system: HashMap::new(),
            trouble: None,
            unsure: None,
            started: Instant::now(),
            failures: reports::all(),
        }
    }

    /// How a theme looks, which is only worked out once.
    fn look_of(&self, theme_id: &str) -> Rc<Theme> {
        let mut previews = self.previews.borrow_mut();
        previews.entry(theme_id.to_owned()).or_insert_with(|| Rc::new(Theme::prepare(theme_id, true))).clone()
    }

    fn value(&self, scope: Scope, path: &str) -> (&Value, &Value) {
        match scope {
            Scope::Config => (config::at(&self.config, path), config::at(&self.config_base, path)),
            Scope::Theme => (config::at(&self.theme, path), config::at(&self.theme_base, path)),
        }
    }

    pub fn values(&self) -> simple::Values<'_> {
        simple::Values { config: &self.config, config_base: &self.config_base, theme: &self.theme, theme_base: &self.theme_base }
    }

    pub fn apply(&mut self, changes: &[simple::Change]) {
        for (scope, path, value) in changes {
            let value = value.clone().unwrap_or_else(|| self.value(*scope, path).1.clone());
            self.set(*scope, path, value);
        }
    }

    pub fn set(&mut self, scope: Scope, path: &str, value: Value) {
        let root = if scope == Scope::Config { &mut self.config } else { &mut self.theme };
        config::put(root, path, Some(value));
    }

    pub fn theme_name(&self, id: &str) -> String {
        self.themes.iter().find(|(i, _)| i == id).map_or(id.to_owned(), |(_, name)| name.clone())
    }

    fn auto(&self) -> bool {
        self.config["appearance"]["theme"] == AUTO
    }
}

/// State of the page that is not saved anywhere.
#[derive(Default)]
pub struct Local {
    pub expanded: Option<String>,
    pub picker: Option<Picker>,
    pub search: String,
    /// The simple view or the whole one, only while this page is open.
    pub view: Option<bool>,
    /// What somebody came looking for, until it is found.
    pub wanted: Option<String>,
    /// Where it is.
    pub spot: Option<RectF>,
    /// What stands out now, and since when.
    pub shown: Option<(String, Instant)>,
    /// What to say about what is under the mouse.
    pub hint: Option<(&'static str, RectF)>,
    /// The group of shortcuts that is seen.
    pub group: Option<&'static str>,
    pub recording: Option<Recording>,
    /// Why some keys were not good, and for what.
    pub refused: Option<(String, &'static str)>,
}

/// A shortcut whose new keys are about to be pressed.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub path: String,
    /// Besides those it has, and not instead of them.
    pub more: bool,
    /// What is held by now.
    pub held: u8,
}

fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() < 1e-6,
        _ => a == b,
    }
}

fn number(value: f64, step: f64) -> String {
    let text = if step < 1.0 { format!("{value:.1}") } else { format!("{value:.0}") };
    text.trim_end_matches(".0").to_owned()
}

/// Lays out one page from `y` down, and returns where it ends.
pub struct Builder<'a, 'b> {
    pub ui: &'a mut Ui<'b>,
    pub data: &'a Data,
    pub local: &'a mut Local,
    pub actions: Vec<Action>,
    pub x: f32,
    pub w: f32,
    pub y: f32,
}

impl Builder<'_, '_> {
    fn s(&self) -> f32 {
        self.ui.s
    }

    pub fn page(&mut self, index: usize) {
        let page = &PAGES[index];
        let query = self.local.search.to_lowercase();
        if !query.is_empty() {
            return self.results(&query);
        }
        let top = self.y;
        self.heading(localized(page.title));
        if !page.simple.is_empty() {
            self.mode_switch(top + 12.0 * self.s());
            if self.is_simple() {
                self.easy(page.simple);
                if page.name == "themes" {
                    self.own_changes();
                    self.gallery();
                }
                self.y += 30.0 * self.s();
                return self.hint();
            }
        }
        if let Some(panel) = page.panel {
            self.panel(panel);
            self.y += 30.0 * self.s();
            return;
        }
        match page.name {
            "themes" => self.themes(),
            "about" => self.about(),
            "shortcuts" => self.shortcuts(page.config, top),
            _ => {
                if page.name == "ai" { self.accounts() }
                for (i, section) in page.config.iter().enumerate() {
                    self.section(Scope::Config, section);
                    if i == 0 && page.name == "keyboard" {
                        self.shortcuts_note();
                        self.reach();
                        self.keyboards();
                    }
                }
                if page.name == "ai" && self.data.config["ai"]["permissions"] == "all" {
                    let warning = tr(
                        "It can delete files and run any command without asking you. Undo is not always possible.",
                        "Puede borrar archivos y ejecutar cualquier comando sin preguntarte. No siempre se podrá deshacer.",
                    );
                    self.warning(warning);
                }
                if page.name == "ai" && self.data.config["ai"]["permissions"] == "admin" {
                    self.note(tr(
                        "It looks, writes and runs things without asking, and only asks for what needs an administrator.",
                        "Busca, escribe y ejecuta sin preguntar, y solo pide permiso para lo que necesita administrador.",
                    ));
                }
                match page.name {
                    "keyboard" => self.repeat(),
                    "system" => {
                        self.failures();
                        self.windows_links();
                    }
                    _ => {}
                }
                if !page.theme.is_empty() {
                    self.editing_note();
                    for section in page.theme {
                        self.section(Scope::Theme, section);
                    }
                }
            }
        }
        self.y += 30.0 * self.s();
    }

    fn heading(&mut self, text: &str) {
        let s = self.s();
        let r = rect(self.x, self.y + 6.0 * s, self.w, 44.0 * s);
        self.ui.text(text, &self.ui.fonts.title, r, self.ui.t.colors.text, Align::Left);
        self.y += 62.0 * s;
    }

    pub fn subheading(&mut self, text: &str) {
        let s = self.s();
        let r = rect(self.x + 2.0 * s, self.y + 6.0 * s, self.w, 30.0 * s);
        self.ui.text(text, &self.ui.fonts.strong, r, self.ui.t.colors.text, Align::Left);
        self.y += 38.0 * s;
    }

    pub fn note(&mut self, text: &str) {
        let s = self.s();
        let r = rect(self.x + 2.0 * s, self.y, self.w, 22.0 * s);
        self.ui.text(text, &self.ui.fonts.small, r, self.ui.t.colors.text_secondary, Align::Left);
        self.y += 26.0 * s;
    }

    /// Says which theme the options below belong to.
    fn editing_note(&mut self) {
        let s = self.s();
        self.y += 8.0 * s;
        let name = self.data.theme_name(&self.data.theme_id);
        self.note(&format!("{} {name}", tr("Appearance in the theme", "Apariencia en el tema")));
    }

    pub fn card(&mut self, h: f32) -> RectF {
        let s = self.s();
        let r = rect(self.x, self.y, self.w, h * s);
        self.ui.fill(r, 6.0, self.ui.t.window.layer);
        self.ui.stroke(r, 6.0, self.ui.t.colors.stroke);
        self.y += h * s + 4.0 * s;
        r
    }

    /// Some options only matter with others.
    fn hidden(&self, path: &str) -> bool {
        match path {
            "appearance.light" | "appearance.dark" => !self.data.auto(),
            // Windows places its own as it is told to.
            "desktop.fit" => self.data.config["desktop"]["wallpaper"] == wallpapers::WINDOWS,
            "dock.align" => self.data.config["dock"]["full_width"] == false,
            "bar.date_format" => self.data.config["bar"]["date"] == false,
            "terminal.command" => self.data.config["terminal"]["shell"] != "custom",
            "terminal.opacity" => self.data.config["terminal"]["material"] == "solid",
            // It has a card for each keyboard.
            "keyboard.devices" => true,
            "keyboard.command_alone" | "keyboard.text_keys" | "keyboard.window_keys" | "keyboard.capture_keys"
            | "keyboard.desktop_keys" | "keyboard.control_keys" | "keyboard.symbols" => self.data.config["keyboard"]["shortcuts"] == "windows",
            _ => false,
        }
    }

    /// What there is to choose from: the pictures that come with Velora, that of Windows and those of the user.
    fn wallpapers(&mut self) {
        let s = self.s();
        let chosen = self.data.config["desktop"]["wallpaper"].as_str().unwrap_or_default().to_owned();
        let mut all: Vec<(String, String)> = wallpapers::INCLUDED.iter().map(|i| (i.id.to_owned(), tr(i.name.0, i.name.1).to_owned())).collect();
        all.push((wallpapers::WINDOWS.into(), tr("The one of Windows", "El de Windows").into()));
        let name = |path: &str| std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        all.extend(self.data.added.iter().map(|path| (path.clone(), name(path))));
        if !all.iter().any(|(id, _)| *id == chosen) {
            all.push((chosen.clone(), name(&chosen)));
        }

        let gap = 14.0 * s;
        let columns = ((self.w + gap) / (210.0 * s + gap)).floor().max(1.0);
        let cw = ((self.w + gap) / columns - gap).floor();
        let ch = (cw * 0.5625 + 36.0 * s).round();
        let start = self.y;
        for (i, (choice, name)) in all.iter().enumerate() {
            let (column, row) = (i as f32 % columns, (i as f32 / columns).floor());
            let r = rect(self.x + column * (cw + gap), start + row * (ch + gap), cw, ch);
            if self.ui.visible(&r) {
                self.wallpaper_card(choice, name, r, *choice == chosen);
            }
        }
        self.y = start + (all.len() as f32 / columns).ceil() * (ch + gap);
        let label = tr("Choose a picture…", "Elegir una imagen…");
        let w = self.ui.button_width(label);
        if self.ui.button(id("add-wallpaper"), label, rect(self.x, self.y, w, 34.0 * s), true) {
            self.actions.push(Action::AddWallpaper);
        }
        self.y += 48.0 * s;
    }

    fn wallpaper_card(&mut self, choice: &str, name: &str, r: RectF, current: bool) {
        let s = self.s();
        let colors = &self.ui.t.colors;
        let picture = RectF { bottom: r.bottom - 36.0 * s, ..r };
        let removable = self.data.added.iter().any(|path| path == choice);
        let cross = rect(r.right - 32.0 * s, r.bottom - 32.0 * s, 28.0 * s, 28.0 * s);
        let removed = removable && self.ui.icon_button(id((choice, "remove")), '\u{E711}', cross);
        let touch = self.ui.touch(id((choice, "wallpaper")), if removable { RectF { bottom: picture.bottom, ..r } } else { r });
        self.ui.fill(r, 8.0, self.ui.t.window.layer);
        if let Some(c) = self.ui.canvas {
            let inside = inset(picture, 5.0 * s, 5.0 * s);
            c.fill(inside, backdrop::background_color());
            if let Some(bitmap) = self.data.pictures.get(choice) {
                let (w, h) = gfx::bitmap_size(bitmap);
                let k = (width(&inside) / w).max(height(&inside) / h);
                let (x, y) = ((inside.left + inside.right - w * k) / 2.0, (inside.top + inside.bottom - h * k) / 2.0);
                c.clipped(inside, || c.image(bitmap, rect(x, y, w * k, h * k), 1.0));
            }
        }
        if current {
            for i in 0..2 {
                self.ui.stroke(inset(r, i as f32, i as f32), 8.0, colors.accent);
            }
        } else {
            self.ui.stroke(r, 8.0, if touch.hover { colors.text_secondary } else { colors.stroke });
        }
        let right = if removable { cross.left } else { r.right - 10.0 * s };
        let label = RectF { left: r.left + 12.0 * s, right, top: picture.bottom - 2.0 * s, bottom: r.bottom - 2.0 * s };
        self.ui.text(name, if current { &self.ui.fonts.strong } else { &self.ui.fonts.text }, label, colors.text, Align::Left);
        if removable {
            // Painted again, now over the card.
            self.ui.icon_button(id((choice, "remove")), '\u{E711}', cross);
        }
        if removed {
            self.actions.push(Action::RemoveWallpaper(choice.to_owned()));
        } else if touch.clicked && !current {
            self.actions.push(Action::Set { scope: Scope::Config, path: "desktop.wallpaper".into(), value: choice.into() });
        }
    }

    fn section(&mut self, scope: Scope, section: &Section) {
        if section.items.iter().all(|i| self.hidden(i.path)) {
            return;
        }
        let title = rect(self.x, self.y, self.w, 34.0 * self.s());
        self.mark(|| format!("{SECTION}{}", section.title.0), title);
        self.subheading(localized(section.title));
        for item in section.items {
            self.row(scope, item, None);
        }
        self.y += 10.0 * self.s();
    }

    fn results(&mut self, query: &str) {
        self.heading(tr("Search results", "Resultados de la búsqueda"));
        let mut found = self.panel_results(query);
        let has = |text: &str| query.split_whitespace().all(|word| text.contains(word));
        for page in PAGES.iter() {
            for block in page.simple {
                for one in block.items.iter().filter(|one| one.item().is_none()) {
                    let place = format!("{} › {}", localized(page.title), localized(block.title));
                    if has(&format!("{} {} {} {} {place}", one.label.0, one.label.1, one.detail.0, one.detail.1).to_lowercase()) {
                        found += 1;
                        self.easy_row(one, Some(&place));
                    }
                }
            }
            for (scope, sections) in [(Scope::Config, page.config), (Scope::Theme, page.theme)] {
                for section in sections {
                    for item in section.items {
                        let place = format!("{} › {}", localized(page.title), localized(section.title));
                        let text = format!("{} {} {} {place}", item.label.0, item.label.1, item.path).to_lowercase();
                        if has(&text) {
                            found += 1;
                            self.row(scope, item, Some(&place));
                        }
                    }
                }
            }
        }
        if found == 0 {
            self.note(tr("Nothing matches.", "Nada coincide."));
        }
        self.hint();
    }

    pub fn row(&mut self, scope: Scope, item: &Item, place: Option<&str>) {
        if self.hidden(item.path) {
            return;
        }
        if item.kind == Kind::Wallpaper {
            return self.wallpapers();
        }
        let s = self.s();
        let (value, base) = self.data.value(scope, item.path);
        let (value, changed) = (value.clone(), !same(value, base));
        let r = self.card(if place.is_some() { 60.0 } else { 50.0 });
        self.mark(|| target_of(scope, item.path), r);
        let middle = (r.top + r.bottom) / 2.0;
        // What each control takes, with the arrow that goes back to what it was.
        let room = match item.kind {
            Kind::Switch => 112.0,
            Kind::Color => 240.0,
            Kind::Choice(_) => 296.0,
            Kind::Keys => 366.0,
            _ => 330.0,
        };
        let text = RectF { left: r.left + 18.0 * s, right: r.right - room * s, ..r };
        match place {
            Some(place) => {
                let first = RectF { top: r.top + 9.0 * s, bottom: r.top + 31.0 * s, ..text };
                let second = RectF { top: r.top + 31.0 * s, bottom: r.top + 50.0 * s, ..text };
                self.ui.text(localized(item.label), &self.ui.fonts.text, first, self.ui.t.colors.text, Align::Left);
                self.ui.text(place, &self.ui.fonts.small, second, self.ui.t.colors.text_secondary, Align::Left);
            }
            None => self.ui.text(localized(item.label), &self.ui.fonts.text, text, self.ui.t.colors.text, Align::Left),
        }
        let path = item.path.to_owned();
        let right = r.right - 16.0 * s;
        let key = |part: &str| id((scope as u8, item.path, part));
        let undo = |width: f32| rect(right - (width + 34.0) * s, middle - 14.0 * s, 28.0 * s, 28.0 * s);
        let control;
        match item.kind {
            Kind::Switch => {
                control = 48.0;
                if let Some(on) = self.ui.switch(key("switch"), value == true, right, middle) {
                    self.actions.push(Action::Set { scope, path: path.clone(), value: json!(on) });
                }
            }
            Kind::Number { min, max, step, unit } => {
                control = 272.0;
                let now = value.as_f64().unwrap_or(min);
                let field = rect(right - 74.0 * s, middle - 15.0 * s, 74.0 * s, 30.0 * s);
                let track = rect(right - 270.0 * s, middle - 15.0 * s, 188.0 * s, 30.0 * s);
                let at = ((now - min) / (max - min)) as f32;
                if let Some(at) = self.ui.slider(key("slider"), at, track) {
                    let wanted = ((min + at as f64 * (max - min)) / step).round() * step;
                    if !same(&json!(wanted), &json!(now)) {
                        self.actions.push(Action::Set { scope, path: path.clone(), value: json!(wanted) });
                    }
                }
                let shown = number(now, step);
                let label = if unit.is_empty() { shown.clone() } else { format!("{shown} {unit}") };
                if self.ui.field(key("field"), &label, field, Align::Center) {
                    self.actions.push(Action::Edit { scope, path: path.clone(), text: shown, at: field });
                }
            }
            Kind::Color => {
                control = 176.0;
                let text = value.as_str().unwrap_or_default().to_owned();
                let field = rect(right - 176.0 * s, middle - 15.0 * s, 124.0 * s, 30.0 * s);
                let swatch = rect(right - 44.0 * s, middle - 14.0 * s, 44.0 * s, 28.0 * s);
                let touch = self.ui.touch(key("swatch"), swatch);
                self.ui.swatch(swatch, 5.0, self.color(&text));
                let label = match parse_paint(&text) {
                    Some(Paint::System) => tr("Windows", "Windows").to_owned(),
                    Some(Paint::Accent(1.0)) => tr("Accent", "Énfasis").to_owned(),
                    Some(Paint::Accent(a)) => format!("{} {:.0} %", tr("Accent", "Énfasis"), a * 100.0),
                    _ => text.clone(),
                };
                let clicked = self.ui.field(key("field"), &label, field, Align::Center);
                if touch.clicked || clicked {
                    self.actions.push(Action::Expand(path.clone()));
                }
            }
            Kind::Choice(options) => {
                control = 230.0;
                let current = value.as_str().unwrap_or_default();
                let label = options.iter().find(|(id, _)| *id == current).map_or(current, |(_, l)| localized(*l));
                let at = rect(right - 230.0 * s, middle - 16.0 * s, 230.0 * s, 32.0 * s);
                if self.ui.dropdown(key("choice"), label, at) {
                    let options = options.iter().map(|(id, l)| (id.to_string(), localized(*l).to_owned())).collect();
                    self.actions.push(Action::Choose { scope, path: path.clone(), options, at });
                }
            }
            Kind::Theme => {
                control = 230.0;
                let current = value.as_str().unwrap_or_default();
                let auto = tr("Same as Windows", "Igual que Windows");
                let label = if current == AUTO { auto.to_owned() } else { self.data.theme_name(current) };
                let at = rect(right - 230.0 * s, middle - 16.0 * s, 230.0 * s, 32.0 * s);
                if self.ui.dropdown(key("theme"), &label, at) {
                    let mut options = self.data.themes.clone();
                    if item.path == "appearance.theme" {
                        options.insert(0, (AUTO.to_owned(), auto.to_owned()));
                    }
                    self.actions.push(Action::Choose { scope, path: path.clone(), options, at });
                }
            }
            Kind::Font => {
                control = 230.0;
                let at = rect(right - 230.0 * s, middle - 16.0 * s, 230.0 * s, 32.0 * s);
                if self.ui.dropdown(key("font"), value.as_str().unwrap_or_default(), at) {
                    self.actions.push(Action::ChooseFont { paths: vec![path.clone()], at });
                }
            }
            Kind::Model(agent) => {
                control = 230.0;
                let current = value.as_str().unwrap_or_default();
                let own = tr("The one it has set", "El que tenga puesto");
                let mut options = vec![(String::new(), own.to_owned())];
                options.extend(agents::models(agent));
                if !options.iter().any(|(id, _)| id == current) {
                    options.push((current.to_owned(), current.to_owned()));
                }
                let label = options.iter().find(|(id, _)| id == current).map_or(current, |(_, name)| name).to_owned();
                options.push((OTHER.to_owned(), tr("Another…", "Otro…").to_owned()));
                let at = rect(right - 230.0 * s, middle - 16.0 * s, 230.0 * s, 32.0 * s);
                if self.ui.dropdown(key("model"), &label, at) {
                    self.actions.push(Action::Choose { scope, path: path.clone(), options, at });
                }
            }
            Kind::Keyboards | Kind::Wallpaper => control = 0.0,
            Kind::Keys => {
                control = 304.0;
                self.keys(item.path, value.as_str().unwrap_or_default(), right, middle);
            }
            Kind::Text => {
                control = 230.0;
                let text = value.as_str().unwrap_or_default().to_owned();
                let at = rect(right - 230.0 * s, middle - 16.0 * s, 230.0 * s, 32.0 * s);
                if self.ui.field(key("text"), &text, at, Align::Left) {
                    self.actions.push(Action::Edit { scope, path: path.clone(), text, at });
                }
            }
        }
        if changed && self.ui.icon_button(key("undo"), '\u{E7A7}', undo(control)) {
            self.actions.push(Action::Reset { scope, path: path.clone() });
        }
        if let Some((_, why)) = self.local.refused.clone().filter(|(path, _)| path == item.path) {
            self.note(why);
        }
        if item.kind == Kind::Color && self.local.expanded.as_deref() == Some(item.path) {
            self.picker(scope, item.path, value.as_str().unwrap_or_default());
        }
    }

    /// The keys of a shortcut, which are changed by pressing others.
    fn keys(&mut self, path: &'static str, now: &str, right: f32, middle: f32) {
        let s = self.s();
        let mac = shortcuts::is_mac(shortcuts::group(path));
        let recording = self.local.recording.clone().filter(|r| r.path == path);
        let field = rect(right - 304.0 * s, middle - 16.0 * s, 240.0 * s, 32.0 * s);
        let label = match &recording {
            Some(r) if r.held == 0 => tr("Press the keys…", "Pulsa las teclas…").to_owned(),
            Some(r) => format!("{}…", shortcuts::shown_mods(r.held, mac)),
            None if now.is_empty() => tr("None", "Ninguna").to_owned(),
            None => shortcuts::shown(now, mac),
        };
        let clicked = self.ui.field(id((path, "keys")), &label, field, Align::Center);
        if recording.is_some() {
            self.ui.stroke(field, self.ui.t.shape.radius, self.ui.t.colors.accent);
        }
        if clicked {
            self.actions.push(Action::Record { path: path.into(), more: false });
        }
        if now.is_empty() {
            return;
        }
        let small = |from_right: f32| rect(right - from_right * s, middle - 14.0 * s, 28.0 * s, 28.0 * s);
        if self.ui.icon_button(id((path, "more")), '\u{E710}', small(60.0)) {
            self.actions.push(Action::Record { path: path.into(), more: true });
        }
        if shortcuts::can_be_empty(path) && self.ui.icon_button(id((path, "none")), '\u{E711}', small(28.0)) {
            self.actions.push(Action::Set { scope: Scope::Config, path: path.into(), value: json!("") });
        }
    }

    /// Every shortcut, one group at a time.
    fn shortcuts(&mut self, sections: &'static [Section], top: f32) {
        let s = self.s();
        let of = |section: &Section| shortcuts::group(section.items[0].path);
        // Somebody may have come looking for one.
        if let Some(wanted) = &self.local.wanted {
            let looked_for = sections.iter().find(|sec| {
                *wanted == format!("{SECTION}{}", sec.title.0) || sec.items.iter().any(|i| *wanted == target_of(Scope::Config, i.path))
            });
            if let Some(section) = looked_for {
                self.local.group = Some(of(section));
            }
        }
        if shortcuts::items().any(|i| { let (now, first) = self.data.value(Scope::Config, i.path); now != first }) {
            let label = tr("Put them all back", "Restablecer todos");
            let w = self.ui.button_width(label);
            if self.ui.button(id("reset keys"), label, rect(self.x + self.w - w, top + 12.0 * s, w, 32.0 * s), false) {
                self.actions.push(Action::ResetKeys);
            }
        }
        self.note(tr(
            "Click on some keys and press the new ones. The plus adds others for the same thing, and Esc leaves it as it was.",
            "Haz clic en unas teclas y pulsa las nuevas. El más añade otras para lo mismo, y Esc lo deja como estaba.",
        ));
        self.y += 6.0 * s;
        let shown = self.local.group.unwrap_or(of(&sections[0]));
        let (mut x, tall) = (self.x, 32.0 * s);
        for section in sections {
            let (group, label) = (of(section), localized(section.title));
            let w = self.ui.button_width(label);
            if x > self.x && x + w > self.x + self.w {
                (x, self.y) = (self.x, self.y + tall + 8.0 * s);
            }
            if self.ui.button(id(("group", group)), label, rect(x, self.y, w, tall), group == shown) {
                self.actions.push(Action::Group(group));
            }
            x += w + 8.0 * s;
        }
        self.y += tall + 14.0 * s;
        let Some(section) = sections.iter().find(|sec| of(sec) == shown) else { return };
        let off = |path: &str| *self.data.value(Scope::Config, path).0 == false;
        let about = match shown {
            "general" if off("terminal.hotkey") => tr("That of the terminal is off, in its own page.", "El de la terminal está apagado, en su propia página."),
            "general" => tr("What the Windows key does on its own is in System.", "Lo que hace la tecla Windows sola se elige en Sistema."),
            "windows" if off("tiling.keys") => tr("Those that move windows are off, in Desktops and windows.", "Los que mueven ventanas están apagados, en Escritorios y ventanas."),
            "capture" if off("capture.print_screen") => tr("The Print Screen key on its own is off, in Captures and videos.", "La tecla Imprimir pantalla sola está apagada, en Capturas y vídeos."),
            "mac" if self.data.config["keyboard"]["shortcuts"] == "windows" => tr("They are off: Keyboard has the shortcuts of Windows on.", "Están apagados: en Teclado están elegidos los de Windows."),
            "mac" => tr("On the keyboards that work like those of a Mac. Cmd is the key next to the space bar.", "En los teclados que funcionan como los de Mac. Cmd es la tecla que está junto al espacio."),
            _ => "",
        };
        self.section(Scope::Config, section);
        if !about.is_empty() {
            self.note(about);
        }
    }

    /// The colour a theme text stands for.
    pub fn color(&self, text: &str) -> Color {
        let accent = || match self.data.theme["colors"]["accent"].as_str().and_then(parse_paint) {
            Some(Paint::Fixed(c)) => c,
            // The window already knows the accent of Windows.
            _ => self.ui.t.colors.accent,
        };
        match parse_paint(text) {
            Some(Paint::Fixed(c)) => c,
            Some(Paint::Accent(a)) => accent().alpha(a),
            _ => accent(),
        }
    }

    pub fn picker(&mut self, scope: Scope, path: &str, text: &str) {
        let s = self.s();
        self.y -= 4.0 * s;
        let r = self.card(picker::HEIGHT);
        let color = self.color(text);
        let following = matches!(parse_paint(text), Some(Paint::Accent(_) | Paint::System));
        // The accent itself can only follow Windows; the rest can follow the accent.
        let own_accent = path == "colors.accent";
        let state = self.local.picker.get_or_insert_with(|| Picker::new(color));
        if self.ui.active.get().is_none() {
            state.sync(color);
        }
        if let Some(change) = state.show(self.ui, inset(r, 18.0 * s, 16.0 * s), following, own_accent) {
            let value = match change {
                picker::Change::Color(color) if following && !own_accent && state.only_alpha_changed(color) => {
                    format!("accent/{:.0}", color.a * 100.0)
                }
                picker::Change::Color(color) => color.hex(),
                picker::Change::Follow if own_accent => "system".to_owned(),
                picker::Change::Follow if color.a >= 0.995 => "accent".to_owned(),
                picker::Change::Follow => format!("accent/{:.0}", color.a * 100.0),
                picker::Change::Unfollow => color.hex(),
            };
            self.actions.push(Action::Set { scope, path: path.to_owned(), value: json!(value) });
        }
    }

    // Themes.

    fn themes(&mut self) {
        for section in schema::CONFIG_APPEARANCE {
            for item in section.items {
                self.row(Scope::Config, item, None);
            }
        }
        self.own_changes();
        self.gallery();
        let s = self.s();
        let mut x = self.x;
        for (label, action, primary) in [
            (tr("New theme", "Tema nuevo"), Action::NewTheme, true),
            (tr("Import…", "Importar…"), Action::Import, false),
            (tr("Open themes folder", "Abrir la carpeta de temas"), Action::OpenThemes, false),
        ] {
            let w = self.ui.button_width(label);
            if self.ui.button(id(label), label, rect(x, self.y, w, 34.0 * s), primary) {
                self.actions.push(action);
            }
            x += w + 8.0 * s;
        }
        self.y += 48.0 * s;
        self.note(tr(
            "A theme is a JSON file. Velora applies your edits as soon as you save it.",
            "Un tema es un archivo JSON. Velora aplica tus cambios en cuanto lo guardas.",
        ));
    }

    /// What the user changed in the themes of Velora, to keep it as another one or to forget it.
    fn own_changes(&mut self) {
        let s = self.s();
        self.y += 6.0 * s;
        if self.data.changes > 0 && theme::is_built_in(&self.data.theme_id) {
            let r = self.card(60.0);
            let n = self.data.changes;
            let one = ("You changed {} option of the built-in themes.", "Has cambiado {} opción de los temas incluidos.");
            let many = ("You changed {} options of the built-in themes.", "Has cambiado {} opciones de los temas incluidos.");
            let text = fill(plural(n as u64, one, many), &[&n.to_string()]);
            let (keep, discard) = (tr("Save as a theme", "Guardar como tema"), tr("Discard", "Descartar"));
            let (kw, dw) = (self.ui.button_width(keep), self.ui.button_width(discard));
            let label = RectF { left: r.left + 18.0 * s, right: r.right - kw - dw - 40.0 * s, ..r };
            self.ui.text(&text, &self.ui.fonts.text, label, self.ui.t.colors.text, Align::Left);
            let top = (r.top + r.bottom) / 2.0 - 16.0 * s;
            if self.ui.button(id("keep"), keep, rect(r.right - 16.0 * s - kw, top, kw, 32.0 * s), true) {
                self.actions.push(Action::KeepChanges);
            }
            if self.ui.button(id("discard"), discard, rect(r.right - 24.0 * s - kw - dw, top, dw, 32.0 * s), false) {
                self.actions.push(Action::DiscardChanges);
            }
        }
    }

    fn gallery(&mut self) {
        let (mut dark, mut light, mut own) = (Vec::new(), Vec::new(), Vec::new());
        for one in &self.data.themes {
            match self.data.look_of(&one.0) {
                _ if !theme::is_built_in(&one.0) => own.push(one),
                look if look.dark => dark.push(one),
                _ => light.push(one),
            }
        }
        for (title, themes) in [(tr("Dark", "Oscuros"), dark), (tr("Light", "Claros"), light), (tr("Your themes", "Tus temas"), own)] {
            if !themes.is_empty() {
                self.subheading(title);
                self.theme_cards(&themes);
            }
        }
    }

    fn theme_cards(&mut self, themes: &[&(String, String)]) {
        let s = self.s();
        let gap = 14.0 * s;
        let columns = ((self.w + gap) / (250.0 * s + gap)).floor().max(1.0);
        let cw = ((self.w + gap) / columns - gap).floor();
        let ch = (cw * 0.56 + 46.0 * s).round();
        let start = self.y;
        for (i, (theme_id, name)) in themes.iter().enumerate() {
            let (column, row) = (i as f32 % columns, (i as f32 / columns).floor());
            let r = rect(self.x + column * (cw + gap), start + row * (ch + gap), cw, ch);
            if self.ui.visible(&r) {
                self.theme_card(theme_id, name, r);
            }
        }
        let rows = (themes.len() as f32 / columns).ceil();
        self.y = start + rows * (ch + gap) + 6.0 * s;
    }

    fn theme_card(&mut self, theme_id: &str, name: &str, r: RectF) {
        let s = self.s();
        let theme = self.data.look_of(theme_id);
        let colors = &self.ui.t.colors;
        let current = theme_id == self.data.theme_id;
        let menu = rect(r.right - 36.0 * s, r.bottom - 38.0 * s, 28.0 * s, 28.0 * s);
        let over_menu = self.ui.icon_button(id((theme_id, "menu")), '\u{E712}', menu);
        let touch = self.ui.touch(id((theme_id, "card")), RectF { bottom: menu.top, ..r });
        self.ui.fill(r, 8.0, self.ui.t.window.layer);
        let picture = RectF { bottom: r.bottom - 46.0 * s, ..r };
        theme_picture(self.ui, &theme, inset(picture, 6.0 * s, 6.0 * s));
        if current {
            for i in 0..2 {
                self.ui.stroke(inset(r, i as f32, i as f32), 8.0, colors.accent);
            }
        } else {
            self.ui.stroke(r, 8.0, if touch.hover { colors.text_secondary } else { colors.stroke });
        }
        // Painted again, now over the card.
        self.ui.icon_button(id((theme_id, "menu")), '\u{E712}', menu);
        let label = RectF { left: r.left + 14.0 * s, right: menu.left - 6.0 * s, top: r.bottom - 44.0 * s, bottom: r.bottom - 4.0 * s };
        self.ui.text(name, if current { &self.ui.fonts.strong } else { &self.ui.fonts.text }, label, colors.text, Align::Left);
        if !theme.problems.is_empty() {
            let badge = rect(r.right - 34.0 * s, r.top + 12.0 * s, 22.0 * s, 22.0 * s);
            self.ui.fill(badge, 11.0, colors.danger);
            self.ui.text("!", &self.ui.fonts.strong, badge, on(colors.danger), Align::Center);
        }
        if over_menu {
            self.actions.push(Action::ThemeMenu { id: theme_id.to_owned(), name_at: label });
        } else if touch.clicked && !current {
            self.actions.push(Action::UseTheme(theme_id.to_owned()));
        }
    }

    fn about(&mut self) {
        let s = self.s();
        let gfx = self.ui.gfx;
        let pc = pc::details(|| gfx.adapter_name());
        self.subheading(&pc.name);
        for (label, value) in &pc.details {
            self.fact(label, value);
        }
        self.y += 10.0 * s;
        self.subheading("Velora Desktop");
        self.fact(tr("Version", "Versión"), velora_core::releases::version());
        self.fact(tr("Licence", "Licencia"), tr("GNU GPL 3.0 or later, without any warranty", "GNU GPL 3.0 o posterior, sin ninguna garantía"));
        self.y += 8.0 * s;
        self.buttons(&[
            (tr("See the introduction", "Ver la introducción"), Action::Introduction),
            (tr("Open settings folder", "Abrir la carpeta de ajustes"), Action::OpenData),
            (tr("Edit config.json", "Editar config.json"), Action::OpenConfig),
            (tr("Licences", "Licencias"), Action::Licences),
        ]);
    }

    /// Something to read, not to change.
    fn fact(&mut self, label: &str, value: &str) {
        let s = self.s();
        let r = self.card(44.0);
        let (left, middle) = (r.left + 18.0 * s, r.left + 200.0 * s);
        let (name, text) = (RectF { left, right: middle, ..r }, RectF { left: middle, right: r.right - 18.0 * s, ..r });
        self.ui.text(label, &self.ui.fonts.text, name, self.ui.t.colors.text_secondary, Align::Left);
        self.ui.text(value, &self.ui.fonts.text, text, self.ui.t.colors.text, Align::Left);
    }

    fn warning(&mut self, text: &str) {
        let s = self.s();
        let r = self.card(44.0);
        let mark = rect(r.left + 14.0 * s, r.top + 11.0 * s, 22.0 * s, 22.0 * s);
        self.ui.fill(mark, 11.0, self.ui.t.colors.danger);
        self.ui.text("!", &self.ui.fonts.strong, mark, on(self.ui.t.colors.danger), Align::Center);
        let area = RectF { left: r.left + 48.0 * s, right: r.right - 14.0 * s, ..r };
        self.ui.text(text, &self.ui.fonts.text, area, self.ui.t.colors.text, Align::Left);
        self.y += 10.0 * s;
    }

    /// The agents there are and who they work for.
    fn accounts(&mut self) {
        let s = self.s();
        self.subheading(tr("Installed", "Instalados"));
        let Some(accounts) = &self.data.accounts else {
            return self.note(tr("Asking each agent for its account…", "Preguntando a cada agente por su cuenta…"));
        };
        if accounts.is_empty() {
            self.note(tr("There is none. Install Claude Code, Codex, Gemini or Antigravity.", "No hay ninguno. Instala Claude Code, Codex, Gemini o Antigravity."));
        }
        let chosen = self.data.config["ai"]["agent"].as_str().unwrap_or_default();
        let used = accounts.iter().find(|a| a.agent.id == chosen).or(accounts.first()).map(|a| a.agent.id);
        for account in accounts {
            let r = self.card(60.0);
            let id_of = |part: &str| id((account.agent.id, part));
            let name = format!("{} {}", account.agent.name, account.version);
            let who = match &account.who {
                None => tr("Not signed in", "Sin iniciar sesión").to_owned(),
                Some(who) if who.is_empty() => tr("It only says its account in its own window", "Solo dice su cuenta en su propia ventana").to_owned(),
                Some(who) => who.clone(),
            };
            let area = |top: f32| rect(r.left + 18.0 * s, r.top + top * s, self.w - 420.0 * s, 22.0 * s);
            self.ui.text(&name, &self.ui.fonts.text, area(9.0), self.ui.t.colors.text, Align::Left);
            self.ui.text(&who, &self.ui.fonts.small, area(31.0), self.ui.t.colors.text_secondary, Align::Left);
            let label = if account.who.is_none() { tr("Sign in", "Iniciar sesión") } else { tr("Change account", "Cambiar de cuenta") };
            let w = self.ui.button_width(label);
            let mut right = r.right - 14.0 * s - w;
            if self.ui.button(id_of("sign"), label, rect(right, r.top + 14.0 * s, w, 32.0 * s), account.who.is_none()) {
                self.actions.push(Action::SignIn(account.agent.id.to_owned()));
            }
            right -= 8.0 * s;
            if used == Some(account.agent.id) {
                let area = rect(right - 120.0 * s, r.top, 112.0 * s, r.bottom - r.top);
                self.ui.text(tr("In use", "En uso"), &self.ui.fonts.small, area, self.ui.t.colors.accent, Align::Right);
            } else {
                let label = tr("Use", "Usar");
                let w = self.ui.button_width(label);
                if self.ui.button(id_of("use"), label, rect(right - w, r.top + 14.0 * s, w, 32.0 * s), false) {
                    let value = json!(account.agent.id);
                    self.actions.push(Action::Set { scope: Scope::Config, path: "ai.agent".into(), value });
                }
            }
        }
        self.y += 10.0 * s;
    }

    /// What the chosen shortcuts mean.
    fn shortcuts_note(&mut self) {
        self.y -= 8.0 * self.s();
        self.note(match self.data.config["keyboard"]["shortcuts"].as_str() {
            Some("windows") => tr(
                "On every keyboard: Ctrl+C copies, Alt+Tab changes application, Alt+F4 closes.",
                "En todos los teclados: Ctrl+C copia, Alt+Tab cambia de aplicación, Alt+F4 cierra.",
            ),
            Some("macos") => tr(
                "On every keyboard. On Windows ones, Alt is Command: Alt+C copies, Alt+Space searches.",
                "En todos los teclados. En los de Windows, Alt es Cmd: Alt+C copia, Alt+Espacio busca.",
            ),
            _ => tr(
                "Those of macOS on Apple keyboards, and those of Windows on the rest.",
                "Los de macOS en los teclados de Apple, y los de Windows en los demás.",
            ),
        });
        self.y += 8.0 * self.s();
    }

    /// Whether they work in programs that run as administrator.
    fn reach(&mut self) {
        let (s, reach) = (self.s(), self.data.keyboard.reach);
        if self.data.config["keyboard"]["shortcuts"] == "windows" || reach == Reach::Impossible {
            return;
        }
        let r = self.card(60.0);
        let title = tr("In programs that run as administrator", "En los programas que se ejecutan como administrador");
        let (note, label) = match reach {
            Reach::Complete => (tr("Your shortcuts work in every program.", "Tus atajos funcionan en todos los programas."), tr("Remove", "Quitar")),
            Reach::Older => (tr("There is a newer version of this part.", "Hay una versión más nueva de esta parte."), tr("Update", "Actualizar")),
            _ => (tr("Windows asks for permission once.", "Windows pide permiso una sola vez."), tr("Allow", "Permitir")),
        };
        let w = self.ui.button_width(label);
        let area = |top: f32| rect(r.left + 18.0 * s, r.top + top * s, self.w - w - 50.0 * s, 22.0 * s);
        self.ui.text(title, &self.ui.fonts.text, area(9.0), self.ui.t.colors.text, Align::Left);
        self.ui.text(note, &self.ui.fonts.small, area(31.0), self.ui.t.colors.text_secondary, Align::Left);
        let on = reach != Reach::Complete;
        if self.ui.button(id("reach"), label, rect(r.right - 14.0 * s - w, r.top + 14.0 * s, w, 32.0 * s), on) {
            self.actions.push(Action::ReachEverything(on));
        }
        self.y += 10.0 * s;
    }

    /// The keyboards there are, and the languages to write in.
    fn keyboards(&mut self) {
        let s = self.s();
        let facts = &self.data.keyboard;
        if facts.magickey {
            let r = self.card(60.0);
            let label = tr("Close MagicKey", "Cerrar MagicKey");
            let w = self.ui.button_width(label);
            let area = |top: f32| rect(r.left + 18.0 * s, r.top + top * s, self.w - w - 50.0 * s, 22.0 * s);
            let title = tr("Velora already does what MagicKey did", "Velora ya hace lo que hacía MagicKey");
            let note = tr("Only one can run at a time. It will no longer start with Windows.", "Solo puede haber uno en marcha. Dejará de abrirse con Windows.");
            self.ui.text(title, &self.ui.fonts.text, area(9.0), self.ui.t.colors.text, Align::Left);
            self.ui.text(note, &self.ui.fonts.small, area(31.0), self.ui.t.colors.text_secondary, Align::Left);
            if self.ui.button(id("magickey"), label, rect(r.right - 14.0 * s - w, r.top + 14.0 * s, w, 32.0 * s), true) {
                self.actions.push(Action::RetireMagicKey);
            }
        }
        self.subheading(tr("Connected keyboards", "Teclados conectados"));
        self.note(tr(
            "Press any key and the one you are typing on lights up. Each one keeps its own choices.",
            "Pulsa una tecla y se marca en cuál escribes. Cada uno guarda lo que elijas para él.",
        ));
        let settings: KeyboardOptions = serde_json::from_value(self.data.config["keyboard"].clone())
            .unwrap_or_else(|_| config::Config::default().keyboard);
        for keyboard in &facts.connected {
            self.keyboard(&settings, keyboard);
        }
        self.y += 10.0 * s;

        self.subheading(tr("Languages and layouts", "Idiomas y distribuciones"));
        for layout in &facts.layouts {
            let r = self.card(60.0);
            let area = |top: f32| rect(r.left + 18.0 * s, r.top + top * s, self.w - 200.0 * s, 22.0 * s);
            self.ui.text(&layout.language, &self.ui.fonts.text, area(9.0), self.ui.t.colors.text, Align::Left);
            self.ui.text(&layout.name, &self.ui.fonts.small, area(31.0), self.ui.t.colors.text_secondary, Align::Left);
            let label = tr("Remove", "Quitar");
            let w = self.ui.button_width(label);
            let at = rect(r.right - 14.0 * s - w, r.top + 14.0 * s, w, 32.0 * s);
            if facts.layouts.len() > 1 && self.ui.button(id((&layout.id, "remove")), label, at, false) {
                self.actions.push(Action::RemoveLanguage(layout.id.clone()));
            }
        }
        self.y += 4.0 * s;
        let label = tr("Add a language…", "Añadir un idioma…");
        let at = rect(self.x, self.y, self.ui.button_width(label), 34.0 * s);
        if self.ui.button(id("add language"), label, at, false) {
            self.actions.push(Action::AddLanguage(at));
        }
        self.y += 52.0 * s;
    }

    /// One keyboard: what it is, and when open, how it should work.
    fn keyboard(&mut self, settings: &KeyboardOptions, keyboard: &Keyboard) {
        let s = self.s();
        let key = keyboard.key.as_str();
        let profile = devices::profile(settings, key);
        let own = settings.devices.get(key).cloned().unwrap_or_default();
        let path = |what: &str| format!("keyboard.devices.{key}.{what}");
        let open = self.local.expanded.as_deref() == Some(key);
        let typing = self.data.keyboard.typing.as_deref() == Some(key);

        let r = self.card(60.0);
        if typing {
            self.ui.stroke(r, 6.0, self.ui.t.colors.accent);
        }
        let kind = |apple: bool| if apple { tr("Apple keyboard", "Teclado de Apple") } else { tr("Windows keyboard", "Teclado de Windows") };
        let name = match keyboard.name.as_str() {
            "" if key == "internal" => tr("Built-in keyboard", "Teclado integrado"),
            "" => kind(profile.apple),
            name => name,
        };
        let style = if profile.options.mac { tr("macOS shortcuts", "atajos de macOS") } else { tr("Windows shortcuts", "atajos de Windows") };
        let layout = self.layout_name(&own.layout);
        let detail = format!("{} · {style} · {layout}", kind(profile.apple));
        let area = |top: f32| rect(r.left + 18.0 * s, r.top + top * s, self.w - 170.0 * s, 22.0 * s);
        self.ui.text(name, &self.ui.fonts.text, area(9.0), self.ui.t.colors.text, Align::Left);
        self.ui.text(&detail, &self.ui.fonts.small, area(31.0), self.ui.t.colors.text_secondary, Align::Left);
        let label = if open { tr("Done", "Listo") } else { tr("Configure", "Configurar") };
        let w = self.ui.button_width(label);
        if self.ui.button(id((key, "open")), label, rect(r.right - 14.0 * s - w, r.top + 14.0 * s, w, 32.0 * s), false) {
            self.actions.push(Action::Expand(key.to_owned()));
        }
        if !open {
            return;
        }

        let text = |t: &str| t.to_owned();
        let found = format!("{}: {}", tr("Detected", "Detectado"), kind(devices::is_apple(key)));
        let options = vec![(String::new(), found), (text("apple"), text(kind(true))), (text("windows"), text(kind(false)))];
        self.pick(tr("Type", "Tipo"), path("type"), options, &own.kind, "");

        // Where the keys are depends on who made it. There is something to decide with the shortcuts of the other system.
        let made_by_apple = devices::is_apple(key);
        if profile.options.mac != made_by_apple {
            let (options, usual) = if profile.options.mac {
                let options = vec![
                    (text("position"), text(tr("As on a Mac: Alt is Command", "Como en un Mac: Alt es Cmd"))),
                    (text("left"), text(tr("Only on the left; AltGr stays", "Solo a la izquierda; AltGr sigue"))),
                    (text("label"), text(tr("As printed: Windows is Command", "Lo impreso: Windows es Cmd"))),
                ];
                (options, "position")
            } else {
                let options = vec![
                    (text("position"), text(tr("Command is Alt, Option is Windows", "Cmd es Alt, Option es Windows"))),
                    (text("label"), text(tr("Command is Windows, Option is Alt", "Cmd es Windows, Option es Alt"))),
                ];
                (options, "label")
            };
            self.pick(tr("Keys beside the space bar", "Teclas junto a la barra espaciadora"), path("modifiers"), options, &own.modifiers, usual);
            if profile.options.mac {
                (self.x, self.w) = (self.x + 24.0 * s, self.w - 24.0 * s);
                self.note(match own.modifiers.as_str() {
                    "label" => tr("Ctrl · Command · Option · space", "Ctrl · Cmd · Option · espacio"),
                    "left" => tr("Ctrl · Option · Command · space · AltGr", "Ctrl · Option · Cmd · espacio · AltGr"),
                    _ => tr(
                        "Ctrl · Option · Command · space · Command · Option. What AltGr typed, Option types.",
                        "Ctrl · Option · Cmd · espacio · Cmd · Option. Lo que escribía AltGr lo escribe Option.",
                    ),
                });
                (self.x, self.w) = (self.x - 24.0 * s, self.w + 24.0 * s);
            }
        }

        let mut options = vec![(String::new(), text(tr("The language in use", "La del idioma en uso")))];
        for l in &self.data.keyboard.layouts {
            options.push((l.id.clone(), format!("{} — {}", l.language, l.name)));
        }
        if profile.apple {
            options.extend(languages::APPLE.iter().map(|(id, name)| (text(id), text(name))));
        }
        if !options.iter().any(|(id, _)| *id == own.layout) {
            options.push((own.layout.clone(), layout));
        }
        self.pick(tr("Layout of its keys", "Distribución de sus teclas"), path("layout"), options, &own.layout, "");

        if profile.apple {
            let r = self.sub_card();
            let label = tr("The keys above Tab and beside Z are swapped", "Las teclas sobre Tab y junto a la Z salen cambiadas");
            self.ui.text(label, &self.ui.fonts.text, RectF { left: r.left + 18.0 * s, right: r.right - 80.0 * s, ..r }, self.ui.t.colors.text, Align::Left);
            if let Some(on) = self.ui.switch(id((key, "iso")), own.iso, r.right - 16.0 * s, (r.top + r.bottom) / 2.0) {
                self.actions.push(Action::Set { scope: Scope::Config, path: path("iso"), value: json!(on) });
            }
        }
        self.y += 6.0 * s;
    }

    fn layout_name(&self, layout: &str) -> String {
        if layout.is_empty() {
            return tr("the language in use", "el idioma en uso").to_owned();
        }
        let known = languages::APPLE.iter().chain(languages::COMMON).find(|(id, _)| *id == layout).map(|(_, name)| name.to_string());
        let own = || self.data.keyboard.layouts.iter().find(|l| l.id == layout).map(|l| format!("{} — {}", l.language, l.name));
        known.or_else(own).unwrap_or_else(|| layout.to_owned())
    }

    /// A card that belongs to the one above.
    fn sub_card(&mut self) -> RectF {
        let inset = 22.0 * self.s();
        (self.x, self.w) = (self.x + inset, self.w - inset);
        let r = self.card(46.0);
        (self.x, self.w) = (self.x - inset, self.w + inset);
        r
    }

    /// A choice of something that is not one of the options every page has. `usual` is what an empty one means.
    fn pick(&mut self, label: &str, path: String, options: Vec<(String, String)>, current: &str, usual: &str) {
        let s = self.s();
        let r = self.sub_card();
        let current = if current.is_empty() { usual } else { current };
        let shown = options.iter().find(|(id, _)| id == current).map_or(current, |(_, l)| l).to_owned();
        let text = RectF { left: r.left + 18.0 * s, right: r.right - 336.0 * s, ..r };
        self.ui.text(label, &self.ui.fonts.text, text, self.ui.t.colors.text, Align::Left);
        let at = rect(r.right - 326.0 * s, r.top + 7.0 * s, 310.0 * s, 32.0 * s);
        if self.ui.dropdown(id(&path), &shown, at) {
            self.actions.push(Action::Choose { scope: Scope::Config, path, options, at });
        }
    }

    /// Repetition belongs to Windows, and is the same for every program and account.
    fn repeat(&mut self) {
        let facts = &self.data.keyboard;
        let (delay, speed) = (facts.delay.min(3), facts.speed.min(31));
        self.subheading(tr("Keys held down", "Teclas mantenidas"));
        let wait = format!("{} ms", (delay + 1) * 250);
        if let Some(at) = self.slide(tr("Wait before repeating", "Espera antes de repetir"), &wait, delay as f32 / 3.0) {
            let wanted = (at * 3.0).round() as u32;
            if wanted != delay {
                self.actions.push(Action::Repeat(Repeat::Delay(wanted)));
            }
        }
        let rate = format!("{:.0}/s", 2.5 + speed as f32 * 27.5 / 31.0);
        if let Some(at) = self.slide(tr("Repeating speed", "Velocidad de repetición"), &rate, speed as f32 / 31.0) {
            let wanted = (at * 31.0).round() as u32;
            if wanted != speed {
                self.actions.push(Action::Repeat(Repeat::Speed(wanted)));
            }
        }
        self.y += 10.0 * self.s();
    }

    /// A row with a slider for something that is not in the configuration.
    fn slide(&mut self, label: &str, value: &str, at: f32) -> Option<f32> {
        let s = self.s();
        let r = self.card(50.0);
        let (right, middle) = (r.right - 16.0 * s, (r.top + r.bottom) / 2.0);
        let text = RectF { left: r.left + 18.0 * s, right: r.right - 330.0 * s, ..r };
        self.ui.text(label, &self.ui.fonts.text, text, self.ui.t.colors.text, Align::Left);
        let shown = rect(right - 74.0 * s, middle - 15.0 * s, 74.0 * s, 30.0 * s);
        self.ui.text(value, &self.ui.fonts.text, shown, self.ui.t.colors.text_secondary, Align::Right);
        self.ui.slider(id(label), at, rect(right - 270.0 * s, middle - 15.0 * s, 188.0 * s, 30.0 * s))
    }

    /// What Windows itself still takes care of.
    /// What is known about what failed, for whoever wants to look at it or to hand it over.
    fn failures(&mut self) {
        let all = &self.data.failures;
        let waiting = all.iter().filter(|r| r.answer == Answer::Waiting).count();
        let sent = all.iter().filter(|r| !r.sent.is_empty()).count();
        let kept = tr(
            "Reports kept in this computer: {}. Sent: {}. Not answered: {}. They are used only to correct failures.",
            "Informes guardados en este equipo: {}. Enviados: {}. Sin contestar: {}. Solo se usan para corregir fallos.",
        );
        let text = match all.len() {
            0 => tr("There are no reports: nothing has failed.", "No hay ningún informe: nada ha fallado.").to_owned(),
            n => fill(kept, &[&n.to_string(), &sent.to_string(), &waiting.to_string()]),
        };
        self.note(&text);
        if !all.is_empty() {
            let mut buttons = vec![(tr("Open their folder", "Abrir su carpeta"), Action::OpenReports), (tr("Delete them", "Borrarlos"), Action::DeleteReports)];
            if waiting > 0 {
                buttons.insert(0, (tr("Answer now", "Contestar ahora"), Action::AnswerReports));
            }
            self.buttons(&buttons);
        }
        self.y += 6.0 * self.s();
    }

    fn windows_links(&mut self) {
        let s = self.s();
        self.subheading("Windows");
        self.note(&shortcuts::way_back(tr(
            "Ctrl+Alt+Shift+V switches between Velora and the Windows desktop at any time.",
            "Ctrl+Alt+Mayús+V cambia entre Velora y el escritorio de Windows en cualquier momento.",
        )));
        self.y += 4.0 * s;
        self.buttons(&[
            (tr("Switch to the Windows desktop", "Cambiar al escritorio de Windows"), Action::UseExplorer),
        ]);
    }

    fn buttons(&mut self, buttons: &[(&str, Action)]) {
        let s = self.s();
        let mut x = self.x;
        for (label, action) in buttons {
            let w = self.ui.button_width(label);
            if self.ui.button(id(label), label, rect(x, self.y, w, 34.0 * s), false) {
                self.actions.push(action.clone());
            }
            x += w + 8.0 * s;
        }
        self.y += 44.0 * s;
    }
}

/// A tiny desktop drawn with the theme's own colours and proportions.
pub fn theme_picture(ui: &Ui, t: &Theme, r: RectF) {
    if ui.canvas.is_none() {
        return;
    }
    // The picture stands for a 1000 pixel wide screen.
    let k = width(&r) / 1000.0;
    let px = |v: f32| v * k * 1.9;
    let (top, bottom) = if t.dark {
        (Color::rgb(0x1B, 0x3A, 0x5C), Color::rgb(0x0C, 0x16, 0x28))
    } else {
        (Color::rgb(0x9C, 0xCB, 0xEE), Color::rgb(0xD9, 0xEA, 0xF7))
    };
    const BANDS: usize = 24;
    for i in 0..BANDS {
        let mix = |a: f32, b: f32| a + (b - a) * i as f32 / (BANDS - 1) as f32;
        let color = Color { r: mix(top.r, bottom.r), g: mix(top.g, bottom.g), b: mix(top.b, bottom.b), a: 1.0 };
        let band = height(&r) / BANDS as f32;
        if let Some(c) = ui.canvas {
            c.fill(rect(r.left, r.top + i as f32 * band, width(&r), band + 1.0), color);
        }
    }
    let surface = |m: &theme::MaterialStyle| match m.kind {
        MaterialKind::Transparent => m.tint.alpha(m.tint_opacity / 100.0),
        MaterialKind::Solid => m.tint.alpha(1.0),
        MaterialKind::Acrylic => m.tint.alpha(0.55 + 0.4 * m.luminosity.max(m.tint_opacity) / 100.0),
    };
    let flat = |r: RectF, color: Color| ui.fill(r, 0.0, color);
    let round = |r: RectF, radius: f32, color: Color| ui.fill(r, radius / ui.s, color);

    // Window with a side panel and a few rows.
    let win = rect(r.left + 250.0 * k, r.top + 110.0 * k, 500.0 * k, 270.0 * k);
    round(win, 12.0 * k, t.window.body);
    let bar = RectF { bottom: win.top + 60.0 * k, ..win };
    flat(inset(bar, 1.0, 1.0), t.window.control);
    for i in 0..4 {
        let row = rect(win.left + 30.0 * k, win.top + (90.0 + 42.0 * i as f32) * k, 440.0 * k, 32.0 * k);
        if i == 1 {
            round(row, px(t.shape.radius), t.colors.selection);
        }
        round(rect(row.left + 10.0 * k, row.top + 8.0 * k, 16.0 * k, 16.0 * k), 3.0 * k, t.colors.accent);
        let text = [210.0, 160.0, 250.0, 130.0][i] * k;
        round(rect(row.left + 40.0 * k, row.top + 11.0 * k, text, 10.0 * k), 5.0 * k, t.colors.text_secondary);
    }

    // Status bar.
    let bh = px(t.bar.height).min(height(&r) * 0.3);
    flat(rect(r.left, r.top, width(&r), bh), surface(&t.bar.material));
    let middle = r.top + bh / 2.0;
    if t.bar.logo.visible {
        let side = px(t.bar.logo.size).min(bh);
        round(rect(r.left + 14.0 * k, middle - side / 2.0, side, side), 3.0 * k, t.bar.logo.color);
    }
    round(rect(r.left + 60.0 * k, middle - 5.0 * k, 120.0 * k, 10.0 * k), 5.0 * k, t.bar.text);
    round(rect(r.right - 120.0 * k, middle - 5.0 * k, 104.0 * k, 10.0 * k), 5.0 * k, t.bar.text);
    for (i, sample) in SAMPLE.into_iter().take(5).enumerate() {
        let side = px(t.bar.icons.tray_size).min(bh * 0.8);
        let color = match t.bar.icons.style {
            theme::IconStyle::Tint => t.bar.icons.color.faded(t.bar.icons.opacity / 100.0),
            theme::IconStyle::Gray => Color::rgb(0x90, 0x90, 0x90),
            theme::IconStyle::Original => sample,
        };
        let x = r.right - 150.0 * k - (i as f32 + 0.5) * px(t.bar.icons.tray_spacing) * 0.75;
        round(rect(x - side / 2.0, middle - side / 2.0, side, side), 6.0 * k, color);
    }

    // Dock.
    let look = &t.dock;
    let (dh, bw) = (px(look.height), px(look.button_width));
    let dw = bw * 6.0 + px(2.0 * look.padding + look.separator);
    let squeeze = (width(&r) * 0.92 / dw).min(height(&r) * 0.4 / dh).min(1.0);
    let (dh, bw, dw) = (dh * squeeze, bw * squeeze, dw * squeeze);
    let dock = rect(
        (r.left + r.right - dw) / 2.0,
        r.bottom - dh - (px(look.margin) * squeeze).min(height(&r) * 0.2),
        dw,
        dh,
    );
    let radius = (px(look.radius) * squeeze).min(dh / 2.0);
    round(dock, radius, surface(&look.material));
    ui.stroke(dock, radius / ui.s, t.colors.stroke);
    let side = (px(look.icon_size) * squeeze).min(bw);
    for (i, sample) in SAMPLE.into_iter().enumerate() {
        let mut x = dock.left + px(look.padding) * squeeze + (i as f32 + 0.5) * bw;
        if i == 5 {
            x += px(look.separator) * squeeze;
        }
        round(rect(x - side / 2.0, dock.top + (dh - side) / 2.0 - k, side, side), side * 0.2, sample);
        let (w, color) = match i {
            1 => (look.indicator.active_width, look.indicator.active),
            2 | 3 => (look.indicator.running_width, look.indicator.running),
            _ => continue,
        };
        let (w, h) = (px(w) * squeeze, (px(look.indicator.height) * squeeze).max(1.0));
        round(rect(x - w / 2.0, dock.bottom - px(look.button_inset) * squeeze - h, w, h), h / 2.0, color);
    }
}

/// Stand-ins for application icons.
const SAMPLE: [Color; 6] = [
    Color::rgb(0xFF, 0xC8, 0x3D),
    Color::rgb(0x2D, 0x8C, 0xF0),
    Color::rgb(0xE8, 0x4B, 0x3C),
    Color::rgb(0x6A, 0x5A, 0xE0),
    Color::rgb(0x22, 0xA5, 0x6B),
    Color::rgb(0xB8, 0xC4, 0xCE),
];
