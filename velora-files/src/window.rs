//! The window: frame, layout, input and commands.

use crate::bar::{self, Bar, Writing};
use crate::images::Images;
use crate::layout::{HEADER, Style};
use crate::model::{self, Batch, Column, Location, RECYCLE_BIN, Sort, THIS_PC};
use crate::paint::{Painter, scroll_thumb};
use crate::pins;
use crate::settings::Settings;
use crate::tab::{Tab, Visit};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::Instant;
use velora_core::anim::{Clock, Glide};
use velora_core::shortcuts;
use velora_core::gfx::{self, Bitmap, Font, Gfx, RectF, Surface, contains, rect};
use velora_core::i18n::tr;
use velora_core::menu::{self, Menu};
use velora_core::shell::drop::{DropHost, DropTarget, Spot};
use velora_core::shell::images::ImageLoader;
use velora_core::shell::menu::{self as shellmenu, Choice, OWN_IDS};
use velora_core::shell::{self, Pidl};
use velora_core::theme::{self, Theme};
use velora_core::ui::{Fonts, Tips};
use velora_core::win::*;
use velora_core::{edit, frame, ipc, log, material, preview, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, IDataObject};
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, IsClipboardFormatAvailable, RegisterClipboardFormatW};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, IDropTarget, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, SFGAO_DROPTARGET};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

/// Must not start with "Velora.", which marks shell surfaces that are not applications.
const CLASS: PCWSTR = w!("VeloraFiles");

const MSG_LISTED: u32 = WM_APP + 1;
const MSG_IMAGE: u32 = WM_APP + 2;
const MSG_CHANGED: u32 = WM_APP + 3;
const MSG_EDITED: u32 = WM_APP + 4;

const TIMER_REFRESH: usize = 1;
const TIMER_SEARCH: usize = 2;
const TIMER_REBUILD: usize = 3;
const TIMER_AUTOSCROLL: usize = 4;
pub const TIMER_TIP: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    Sort,
    View,
    More,
    Restore,
    EmptyBin,
}

/// Symbol, and name in English and Spanish.
pub type Button = (Command, char, (&'static str, &'static str));

const TOOLBAR: [Button; 9] = [
    (Command::New, '\u{E8F4}', ("New", "Nuevo")),
    (Command::Cut, '\u{E8C6}', ("Cut", "Cortar")),
    (Command::Copy, '\u{E8C8}', ("Copy", "Copiar")),
    (Command::Paste, '\u{E77F}', ("Paste", "Pegar")),
    (Command::Rename, '\u{E8AC}', ("Rename", "Cambiar nombre")),
    (Command::Delete, '\u{E74D}', ("Delete", "Eliminar")),
    (Command::Sort, '\u{E8CB}', ("Sort", "Ordenar")),
    (Command::View, '\u{ECA5}', ("View", "Ver")),
    (Command::More, '\u{E712}', ("More", "Más")),
];

/// What makes sense in the Recycle Bin.
const BIN_TOOLBAR: [Button; 6] = [
    (Command::EmptyBin, '\u{E74D}', ("Empty Recycle Bin", "Vaciar papelera")),
    (Command::Restore, '\u{E7A7}', ("Restore", "Restaurar")),
    (Command::Delete, '\u{E711}', ("Delete", "Eliminar")),
    (Command::Sort, '\u{E8CB}', ("Sort", "Ordenar")),
    (Command::View, '\u{ECA5}', ("View", "Ver")),
    (Command::More, '\u{E712}', ("More", "Más")),
];

impl Command {
    /// Its name goes beside the symbol, which does not say enough.
    pub fn is_named(self) -> bool {
        matches!(self, Self::EmptyBin | Self::Restore)
    }

    /// The name of its keys, if it can have any.
    pub fn keys(self) -> &'static str {
        match self {
            Self::Cut => "files_cut",
            Self::Copy => "files_copy",
            Self::Paste => "files_paste",
            Self::Rename => "files_rename",
            Self::Delete => "files_delete",
            _ => "",
        }
    }
}

pub fn toolbar(recycle_bin: bool) -> &'static [Button] {
    if recycle_bin { &BIN_TOOLBAR } else { &TOOLBAR }
}

/// Everything that reacts to the mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Tab(usize),
    TabClose(usize),
    NewTab,
    Back,
    Forward,
    Up,
    Refresh,
    Address,
    Crumb(usize),
    /// The folders that the short path leaves out.
    Above,
    Search,
    SearchClear,
    Command(Command),
    Side(usize),
    SideEdge,
    Header(Column),
    HeaderEdge(Column),
    Item(usize),
    Scrollbar,
    Style(Style),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Address,
    Search,
    Rename(usize),
}

pub enum SideItem {
    /// `pinned`: the user can take it out.
    Place { name: String, location: Location, id: String, pinned: bool },
    Separator,
}

impl SideItem {
    fn new(location: Location) -> Self {
        Self::Place { name: location.title(), id: location.name(), location, pinned: false }
    }

    pub fn is_pinned(&self) -> bool {
        matches!(self, Self::Place { pinned: true, .. })
    }

    pub fn name_id(&self) -> &str {
        match self {
            Self::Place { id, .. } => id,
            Self::Separator => "",
        }
    }
}

enum Press {
    None,
    Button(Zone),
    Item { index: usize, at: POINT, collapse: bool },
    /// Corners in content coordinates, and what was selected before.
    Marquee { from: (f32, f32), to: (f32, f32), base: Vec<usize> },
    Scroll { grab: f32 },
    SideEdge,
    HeaderEdge { column: Column, x: i32, width: f32 },
}

pub struct View {
    pub gfx: Gfx,
    pub theme: Theme,
    pub text: Font,
    pub small: Font,
    pub strong: Font,
    pub label: Font,
    pub glyphs: Font,
    pub small_glyphs: Font,
    pub tiny_glyphs: Font,
    /// For what is drawn by the common controls.
    pub fonts: Fonts,
    /// Overlay for shortcuts.
    pub arrow: Option<Bitmap>,
    pub translucent: bool,
    surface: Surface,
    scale: f32,
}

/// The parts of the window, in client pixels.
pub struct Areas {
    pub window: RectF,
    pub tabs: RectF,
    pub bar: RectF,
    pub side: RectF,
    pub content: RectF,
    pub status: RectF,
}

pub struct Files {
    pub hwnd: HWND,
    pub buttons: frame::Buttons,
    pub tips: Tips,
    pub pointer: Cell<(f32, f32)>,
    glide: Glide,
    view: RefCell<Option<View>>,
    tabs: RefCell<Vec<Tab>>,
    current: Cell<usize>,
    generation: Cell<u32>,
    pub side: RefCell<Vec<SideItem>>,
    pub side_scroll: Cell<f32>,
    pub style: Cell<Style>,
    pub sort: Cell<Sort>,
    /// Device-independent widths of every column but the name.
    widths: Cell<[f32; 4]>,
    side_width: Cell<f32>,
    pub images: RefCell<Images>,
    pub cut: RefCell<HashSet<String>>,
    can_paste: Cell<bool>,
    zones: RefCell<Vec<(Zone, RectF)>>,
    pub hover: Cell<Option<Zone>>,
    press: RefCell<Press>,
    drop: Cell<Option<Zone>>,
    /// The folders that are being dragged over the window, if there is nothing else among them.
    carried: RefCell<Vec<Pidl>>,
    /// Where they would be pinned: before the pinned folder with this number.
    pub gap: Cell<Option<usize>>,
    edit: Cell<Option<(HWND, Field)>>,
    crumbs: RefCell<(String, Vec<(String, Location)>)>,
    clock: Clock,
    /// The focus rectangle only appears once the keyboard is used.
    keyboard: Cell<bool>,
    dragging: Cell<bool>,
    typed: RefCell<(String, Instant)>,
}

impl Files {
    pub fn open(location: Location, reveal: Vec<String>) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let settings = Settings::load();
        let mut area = settings.window;
        // Later windows do not cover earlier ones exactly.
        if ipc::find(CLASS).is_some() {
            let step = 32;
            area = RECT {
                left: area.left + step,
                top: area.top + step,
                right: area.right + step,
                bottom: area.bottom + step,
            };
        }
        let ex = WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, "Files", ex, WS_OVERLAPPEDWINDOW, area, None)?;
        let files = Rc::new(Self {
            buttons: frame::Buttons::as_tall_as(bar::STRIP),
            tips: Tips::default(),
            pointer: Cell::new((-1.0, -1.0)),
            glide: Glide::default(),
            hwnd,
            view: RefCell::default(),
            tabs: RefCell::default(),
            current: Cell::new(0),
            generation: Cell::new(0),
            side: RefCell::default(),
            side_scroll: Cell::new(0.0),
            style: Cell::new(settings.style),
            sort: Cell::new(settings.sort),
            widths: Cell::new(settings.widths),
            side_width: Cell::new(settings.side_width),
            images: RefCell::new(Images::new(ImageLoader::new(hwnd, MSG_IMAGE, 3))),
            cut: RefCell::default(),
            can_paste: Cell::new(false),
            zones: RefCell::default(),
            hover: Cell::default(),
            press: RefCell::new(Press::None),
            drop: Cell::default(),
            carried: RefCell::default(),
            gap: Cell::default(),
            edit: Cell::default(),
            crumbs: RefCell::default(),
            clock: Clock::default(),
            keyboard: Cell::new(false),
            dragging: Cell::new(false),
            typed: RefCell::new((String::new(), Instant::now())),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(files.clone()) as isize);
            frame::apply(hwnd);
            borrow_icon(hwnd);
            let host: Weak<Self> = Rc::downgrade(&files);
            let target: IDropTarget = DropTarget::new(host).into();
            let _ = RegisterDragDrop(hwnd, &target);
            let _ = AddClipboardFormatListener(hwnd);
        }
        files.clipboard_changed();
        files.build()?;
        files.build_side();
        files.add_tab(location, reveal);
        unsafe {
            let _ = ShowWindow(hwnd, if settings.maximized { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(files)
    }

    fn build(&self) -> Result<()> {
        self.view.replace(None);
        self.images.borrow_mut().clear();
        let gfx = Gfx::new()?;
        let (w, h) = self.client();
        let surface = Surface::new(&gfx, self.hwnd, w as u32, h as u32, true)?;
        self.dress(gfx, surface)
    }

    /// Follows changes in the theme, keeping everything else.
    fn restyle(&self) {
        let unchanged = self.view.borrow().as_ref().is_some_and(|v| v.theme == Theme::load(theme::Surface::App));
        if unchanged {
            return;
        }
        self.end_edit();
        let Some(view) = self.view.take() else { return };
        if let Err(e) = self.dress(view.gfx, view.surface) {
            log!("theme: {e}");
            self.rebuild_in(200);
        }
    }

    fn dress(&self, gfx: Gfx, surface: Surface) -> Result<()> {
        let theme = Theme::load(theme::Surface::App);
        menu::follow(&theme);
        let translucent = material::window_without_buttons(self.hwnd, &theme);
        let s = frame::scale(self.hwnd);
        let (font, icons, size) = (&theme.fonts.text, &theme.fonts.icons, theme.window.font_size);
        let view = View {
            text: gfx.font(font, size * s, gfx::REGULAR)?,
            small: gfx.font(font, (size - 1.0) * s, gfx::REGULAR)?,
            strong: gfx.font(font, (size + 0.5) * s, gfx::SEMIBOLD)?,
            label: gfx.label_font(font, (size - 1.0) * s)?,
            glyphs: gfx.font(icons, 16.0 * s, gfx::REGULAR)?,
            small_glyphs: gfx.font(icons, 12.0 * s, gfx::REGULAR)?,
            tiny_glyphs: gfx.font(icons, 9.0 * s, gfx::REGULAR)?,
            fonts: Fonts::new(&gfx, &theme, s)?,
            arrow: shell::images::shortcut_arrow(&gfx),
            surface,
            gfx,
            theme,
            translucent,
            scale: s,
        };
        self.view.replace(Some(view));
        self.relayout();
        Ok(())
    }

    fn build_side(&self) {
        let known = |id: &windows::core::GUID| Pidl::known(id).ok().map(Location::Folder).map(SideItem::new);
        let named = |name| Location::parse(name).ok().map(SideItem::new);
        let mut items = vec![SideItem::new(Location::Home), SideItem::Separator];
        items.extend(pins::names().into_iter().filter_map(|id| {
            let pidl = Pidl::parse(&id).ok()?;
            Some(SideItem::Place { name: pidl.display_name(), id: pidl.parsing_name(), location: Location::Folder(pidl), pinned: true })
        }));
        items.push(SideItem::Separator);
        items.extend(named(THIS_PC));
        items.extend(known(&FOLDERID_NetworkFolder));
        items.extend(named(RECYCLE_BIN));
        self.side.replace(items);
    }

    /// Puts folders in the navigation pane, before another or at the end.
    fn pin(&self, folders: &[Pidl], before: Option<&str>) {
        let names: Vec<String> = folders.iter().map(Pidl::parsing_name).filter(|n| !n.is_empty()).collect();
        pins::add(&names, before);
        pins::announce(CLASS);
    }

    fn unpin(&self, folders: &[Pidl]) {
        pins::remove(&folders.iter().map(Pidl::parsing_name).collect::<Vec<_>>());
        pins::announce(CLASS);
    }

    /// Pins what is not pinned yet, or takes it all out if everything is.
    fn toggle_pin(&self, folders: &[Pidl]) {
        if all_pinned(folders) { self.unpin(folders) } else { self.pin(folders, None) }
    }

    /// Between which pinned folders a point is. In the middle of one, what is dropped goes into it instead.
    fn gap_at(&self, p: POINT) -> Option<usize> {
        let side = self.areas().side;
        let (x, y) = (p.x as f32, p.y as f32);
        if !contains(&side, x, y) {
            return None;
        }
        let (items, zones) = (self.side.borrow(), self.zones.borrow());
        let rows: Vec<(bool, RectF)> = zones.iter().filter_map(|(z, r)| if let Zone::Side(i) = z { Some((items.get(*i)?.is_pinned(), *r)) } else { None }).collect();
        gap_in(&rows, y)
    }

    // Geometry.

    fn client(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        (width(&r), height(&r))
    }

    fn areas(&self) -> Areas {
        let s = frame::scale(self.hwnd);
        let (w, h) = self.client();
        let (w, h) = (w as f32, h as f32);
        let strip = (bar::STRIP * s).round();
        let tabs = rect(0.0, 0.0, w - frame::BUTTONS * s, strip);
        let bar = rect(0.0, strip, w, (bar::BAR * s).round());
        let status = rect(0.0, h - 28.0 * s, w, 28.0 * s);
        let side_width = (self.side_width.get() * s).min(w * 0.5).round();
        let side = RectF { left: 0.0, top: bar.bottom + s, right: side_width, bottom: status.top };
        let content = RectF { left: side.right + s, right: w, ..side };
        Areas { window: rect(0.0, 0.0, w, h), tabs, bar, side, content, status }
    }

    /// The bar under the tabs, while something is written in it or not.
    pub fn bar(&self, tab: &Tab, writing: Writing) -> Bar {
        let buttons = toolbar(tab.is_recycle_bin());
        let s = frame::scale(self.hwnd);
        let view = self.view.borrow();
        let label = |b: &Button| {
            let view = view.as_ref().filter(|_| b.0.is_named())?;
            let layout = view.gfx.layout(tr(b.2.0, b.2.1), &view.text, 240.0 * s, 32.0 * s).ok()?;
            Some(gfx::measure(&layout).0 + 10.0 * s)
        };
        let labels: Vec<f32> = buttons.iter().map(|b| label(b).unwrap_or(0.0)).collect();
        // What was searched stays in sight.
        let writing = if writing == Writing::Nothing && matches!(tab.location, Location::Search { .. }) { Writing::Search } else { writing };
        bar::arrange(self.areas().bar, s, buttons, &labels, writing)
    }

    pub fn writing(&self) -> Writing {
        match self.editing() {
            Some(Field::Address) => Writing::Path,
            Some(Field::Search) => Writing::Search,
            _ => Writing::Nothing,
        }
    }

    fn relayout(&self) {
        let r = self.areas().content;
        let s = frame::scale(self.hwnd);
        let current = self.current.get();
        if let Some(tab) = self.tabs.borrow_mut().get_mut(current) {
            let look = self.view.borrow().as_ref().map(|v| v.theme.files.clone());
            let Some(look) = look else { return };
            tab.relayout(r.right - r.left, s, self.style.get(), &look);
            tab.clamp(r.bottom - r.top);
        }
        self.invalidate();
    }

    pub fn columns(&self, tab: &Tab, r: &RectF, s: f32) -> Vec<(Column, RectF)> {
        let widths = self.widths.get();
        let mut shown = vec![(Column::Modified, widths[1]), (Column::Kind, widths[2]), (Column::Size, widths[3])];
        if tab.shows_place() {
            shown.insert(0, (Column::Place, widths[0]));
        }
        let room = |shown: &[(Column, f32)]| {
            r.right - r.left - 24.0 * s - shown.iter().map(|(_, w)| w * s).sum::<f32>()
        };
        // In a narrow window the name matters most.
        for least in [Column::Kind, Column::Size, Column::Place, Column::Modified] {
            if room(&shown) < 180.0 * s {
                shown.retain(|(c, _)| *c != least);
            }
        }
        let name = room(&shown).max(60.0 * s);
        let mut x = r.left + 12.0 * s;
        let mut out = vec![(Column::Name, RectF { left: x, right: x + name, ..*r })];
        x += name;
        for (column, w) in shown {
            out.push((column, RectF { left: x, right: x + w * s, ..*r }));
            x += w * s;
        }
        out
    }

    /// Content coordinates of a client position.
    fn to_content(&self, p: POINT) -> (f32, f32) {
        let r = self.areas().content;
        let scroll = self.with_tab(|t| t.scroll.round());
        (p.x as f32 - r.left, p.y as f32 - r.top + scroll)
    }

    // State queries for painting.

    pub fn hovered(&self, zone: Zone) -> bool {
        self.hover.get() == Some(zone)
    }

    pub fn pressed(&self, zone: Zone) -> bool {
        match &*self.press.borrow() {
            Press::Button(z) => *z == zone,
            Press::Scroll { .. } => zone == Zone::Scrollbar,
            _ => false,
        }
    }

    pub fn dropping(&self, zone: Zone) -> bool {
        self.drop.get() == Some(zone)
    }

    pub fn editing(&self) -> Option<Field> {
        self.edit.get().map(|(_, field)| field)
    }

    pub fn renaming(&self) -> Option<usize> {
        match self.editing() {
            Some(Field::Rename(index)) => Some(index),
            _ => None,
        }
    }

    pub fn shows_focus(&self) -> bool {
        self.keyboard.get()
    }

    /// Selection rectangle in content coordinates.
    pub fn marquee(&self) -> Option<RectF> {
        match &*self.press.borrow() {
            Press::Marquee { from, to, .. } => Some(RectF {
                left: from.0.min(to.0),
                top: from.1.min(to.1),
                right: from.0.max(to.0),
                bottom: from.1.max(to.1),
            }),
            _ => None,
        }
    }

    /// Names and locations from the root to a location.
    pub fn crumbs(&self, location: &Location) -> Vec<(String, Location)> {
        let key = location.name();
        if self.crumbs.borrow().0 != key {
            let mut list = Vec::new();
            let mut next = location.folder().cloned();
            while let Some(pidl) = next {
                next = pidl.parent().filter(|p| !is_root(p));
                list.push((pidl.display_name(), Location::Folder(pidl)));
            }
            if list.is_empty() {
                list.push((Location::Home.title(), Location::Home));
            }
            list.reverse();
            self.crumbs.replace((key, list));
        }
        self.crumbs.borrow().1.clone()
    }

    pub fn parent_of(&self, location: &Location) -> Option<Location> {
        match location {
            Location::Home => None,
            Location::Search { folder, .. } => Some(Location::Folder(folder.clone())),
            Location::Folder(pidl) => match pidl.parent() {
                Some(parent) if !is_root(&parent) => Some(Location::Folder(parent)),
                _ => Some(Location::Home),
            },
        }
    }

    pub fn enabled(&self, command: Command, tab: &Tab) -> bool {
        let selected = tab.selection().take(2).count();
        let writable = matches!(&tab.location, Location::Folder(p) if p.path().is_some());
        match command {
            Command::New => writable,
            Command::Paste => writable && self.can_paste.get(),
            Command::Cut | Command::Copy | Command::Delete => selected > 0,
            Command::Rename => selected == 1,
            Command::Sort | Command::View | Command::More => true,
            Command::Restore | Command::EmptyBin => !tab.entries.is_empty(),
        }
    }

    fn with_tab<R>(&self, f: impl FnOnce(&mut Tab) -> R) -> R {
        f(&mut self.tabs.borrow_mut()[self.current.get()])
    }

    fn selection(&self) -> Vec<Pidl> {
        self.with_tab(|t| t.selection().map(|e| e.pidl.clone()).collect())
    }

    pub fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    // Tabs and navigation.

    fn next_generation(&self) -> u32 {
        self.generation.set(self.generation.get() + 1);
        self.generation.get()
    }

    fn add_tab(&self, location: Location, reveal: Vec<String>) {
        let mut tab = Tab::new(location);
        tab.reveal = reveal;
        let at = if self.tabs.borrow().is_empty() { 0 } else { self.current.get() + 1 };
        self.tabs.borrow_mut().insert(at, tab);
        self.current.set(at);
        self.load();
    }

    fn close_tab(&self, index: usize) {
        if self.tabs.borrow().len() == 1 {
            let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            return;
        }
        self.end_edit();
        let closed = self.tabs.borrow_mut().remove(index);
        drop(closed);
        let current = self.current.get();
        if index < current || current == self.tabs.borrow().len() {
            self.current.set(current - 1);
        }
        self.tab_shown();
    }

    fn switch_tab(&self, index: usize) {
        if index < self.tabs.borrow().len() && index != self.current.get() {
            self.end_edit();
            self.current.set(index);
            self.tab_shown();
        }
    }

    fn tab_shown(&self) {
        let title = self.with_tab(|t| t.title.clone());
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(title)) };
        self.hover.set(None);
        self.relayout();
    }

    fn load(&self) {
        self.images.borrow_mut().cancel_pending();
        let generation = self.next_generation();
        self.with_tab(|t| t.load(self.hwnd, MSG_LISTED, MSG_CHANGED, generation));
        self.tab_shown();
    }

    pub fn navigate(&self, location: Location) {
        let same = self.with_tab(|t| t.location.same_as(&location));
        if same {
            return self.refresh();
        }
        self.with_tab(|t| {
            let visit = t.visit();
            // Refining a search is not a new place to come back to.
            let refining = matches!((&t.location, &location), (Location::Search { .. }, Location::Search { .. }));
            if !refining {
                t.back.push(visit);
                t.forward.clear();
            }
            t.location = location;
        });
        self.load();
    }

    fn travel(&self, forward: bool) {
        self.end_edit();
        let moved = self.with_tab(|t| {
            let here = t.visit();
            let (from, to) = if forward { (&mut t.forward, &mut t.back) } else { (&mut t.back, &mut t.forward) };
            let Visit { location, scroll, focus } = from.pop()?;
            to.push(here);
            t.location = location;
            t.reveal = focus.into_iter().collect();
            Some(scroll)
        });
        if let Some(scroll) = moved {
            let reveal = self.with_tab(|t| std::mem::take(&mut t.reveal));
            self.load();
            self.with_tab(|t| {
                t.reveal = reveal;
                t.restore_scroll = Some(scroll);
            });
        }
    }

    fn go_up(&self) {
        let (parent, here) = self.with_tab(|t| (self.parent_of(&t.location), t.location.name()));
        if let Some(parent) = parent {
            self.navigate(parent);
            // Shows where the user came from.
            self.with_tab(|t| t.reveal = vec![here]);
        }
    }

    fn refresh(&self) {
        let generation = self.next_generation();
        self.images.borrow_mut().forget_files();
        let search = self.with_tab(|t| matches!(t.location, Location::Search { .. }));
        if search {
            return self.load();
        }
        self.with_tab(|t| t.refresh(self.hwnd, MSG_LISTED, generation));
        self.invalidate();
    }

    fn refresh_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REFRESH, 250, None) };
    }

    fn listed(&self, batch: Batch) {
        let current = self.current.get();
        let sort = self.sort.get();
        let (index, done) = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(index) = tabs.iter().position(|t| t.generation == batch.generation) else { return };
            (index, tabs[index].receive(batch, sort))
        };
        if index != current {
            return;
        }
        self.relayout();
        if !done {
            return;
        }
        let r = self.areas().content;
        let rename = self.with_tab(|t| {
            if let Some(scroll) = t.restore_scroll.take() {
                t.scroll_goal = scroll;
                t.clamp(r.bottom - r.top);
                t.scroll = t.scroll_goal;
            } else if let Some(focus) = t.focus.filter(|_| t.scroll_goal == 0.0) {
                t.show(focus, r.bottom - r.top, HEADER * frame::scale(self.hwnd));
                t.scroll = t.scroll_goal;
            }
            let name = t.rename.take()?;
            t.focus.filter(|&i| t.entries[i].name == name || t.entries[i].id.ends_with(&name))
        });
        if rename.is_some() {
            self.begin_rename();
        }
    }

    // Opening.

    fn open_selection(&self, new_tab: bool) {
        let (folders, files): (Vec<_>, Vec<_>) =
            self.selection().into_iter().map(|p| (shell::as_folder(&p), p)).partition(|(folder, _)| folder.is_some());
        let files: Vec<Pidl> = files.into_iter().map(|(_, p)| p).collect();
        if !files.is_empty() {
            let directory = self.with_tab(|t| t.location.folder().and_then(Pidl::path));
            shellmenu::set_directory(directory.as_deref());
            shellmenu::open(self.hwnd, &files);
        }
        let single = folders.len() == 1 && files.is_empty() && !new_tab;
        for folder in folders.into_iter().filter_map(|(folder, _)| folder) {
            if single {
                self.navigate(Location::Folder(folder));
            } else {
                self.add_tab(Location::Folder(folder), Vec::new());
            }
        }
    }

    fn new_window(&self, name: &str) {
        process::open_folder(name);
    }

    // Commands.

    fn run(&self, command: Command) {
        match command {
            Command::Cut => self.copy(true),
            Command::Copy => self.copy(false),
            Command::Paste => self.paste(),
            Command::Rename => self.begin_rename(),
            Command::Delete => self.delete(),
            Command::New => self.new_menu(),
            Command::Sort => self.sort_menu(),
            Command::View => self.view_menu(),
            Command::More => self.more_menu(),
            Command::Restore => self.restore(),
            Command::EmptyBin => {
                // Windows asks for confirmation.
                let _ = unsafe { SHEmptyRecycleBinW(Some(self.hwnd), None, 0) };
                self.refresh_soon();
            }
        }
    }

    fn copy(&self, cut: bool) {
        let selection = self.selection();
        if !selection.is_empty() {
            shellmenu::run_verb(self.hwnd, &selection, if cut { "cut" } else { "copy" });
            let ids = if cut { self.with_tab(|t| t.selection().map(|e| e.id.clone()).collect()) } else { HashSet::new() };
            self.cut.replace(ids);
            self.invalidate();
        }
    }

    fn folder_verb(&self, verb: &str) {
        let folder = self.with_tab(|t| t.location.folder().and_then(|p| p.folder().ok()));
        if let Some(folder) = folder {
            shellmenu::run_folder_verb(self.hwnd, &folder, verb);
            self.refresh_soon();
        }
    }

    fn paste(&self) {
        self.folder_verb("paste");
    }

    fn delete(&self) {
        let selection = self.selection();
        if !selection.is_empty() {
            // The shell checks Shift itself to delete permanently.
            shellmenu::run_verb(self.hwnd, &selection, "delete");
            self.refresh_soon();
        }
    }

    /// Puts deleted items back where they were: the selected ones, or all of them.
    fn restore(&self) {
        let mut items = self.selection();
        if items.is_empty() {
            items = self.with_tab(|t| t.entries.iter().map(|e| e.pidl.clone()).collect());
        }
        shellmenu::run_verb(self.hwnd, &items, "undelete");
        self.refresh_soon();
    }

    fn properties(&self) {
        let selection = self.selection();
        if selection.is_empty() {
            self.folder_verb("properties");
        } else {
            shellmenu::run_verb(self.hwnd, &selection, "properties");
        }
    }

    fn below(&self, zone: Zone) -> POINT {
        let zones = self.zones.borrow();
        let r = zones.iter().find(|(z, _)| *z == zone).map(|(_, r)| *r).unwrap_or_default();
        self.to_screen(r.left as i32, r.bottom as i32 + 2)
    }

    fn to_screen(&self, x: i32, y: i32) -> POINT {
        let mut p = POINT { x, y };
        let _ = unsafe { ClientToScreen(self.hwnd, &mut p) };
        p
    }

    fn popup(&self, menu: &Menu, command: Command) -> u32 {
        let at = self.below(Zone::Command(command));
        menu.popup(self.hwnd, at.x, at.y, TPM_LEFTALIGN)
    }

    fn new_menu(&self) {
        let menu = Menu::new();
        menu.item(1, &shortcuts::label("files", tr("Folder", "Carpeta"), "Ctrl+Shift+N"))
            .glyph('\u{E8B7}')
            .item(2, tr("Text document", "Documento de texto"))
            .glyph('\u{E8A5}');
        match self.popup(&menu, Command::New) {
            1 => self.create(true),
            2 => self.create(false),
            _ => {}
        }
    }

    /// Creates a folder or an empty text file and lets the user name it.
    fn create(&self, folder: bool) {
        let Some(place) = self.with_tab(|t| t.location.folder().cloned()) else { return };
        let Some(path) = place.path() else { return };
        let (stem, extension) = if folder {
            (tr("New folder", "Nueva carpeta"), "")
        } else {
            (tr("New text document", "Nuevo documento de texto"), ".txt")
        };
        let name = (1..)
            .map(|n| if n == 1 { format!("{stem}{extension}") } else { format!("{stem} ({n}){extension}") })
            .find(|name| !std::path::Path::new(&path).join(name).exists())
            .unwrap();
        let run = || -> Result<()> {
            unsafe {
                // Asks for administrator permission by itself where needed.
                let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
                operation.SetOwnerWindow(self.hwnd)?;
                let kind = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
                operation.NewItem(&place.item()?, kind.0, &HSTRING::from(&name), None, None)?;
                operation.PerformOperations()
            }
        };
        match run() {
            Ok(()) => {
                self.with_tab(|t| {
                    t.reveal = vec![name.clone(), format!(r"{}\{name}", path.trim_end_matches('\\'))];
                    t.rename = Some(name);
                });
                self.refresh();
            }
            Err(e) => log!("create {name}: {e}"),
        }
    }

    fn set_sort(&self, sort: Sort) {
        self.sort.set(sort);
        self.with_tab(|t| t.sort(sort));
        self.relayout();
    }

    fn sort_menu_items(&self) -> Menu {
        let sort = self.sort.get();
        let menu = Menu::new();
        let columns = [
            (Column::Name, tr("Name", "Nombre")),
            (Column::Modified, tr("Date modified", "Fecha de modificación")),
            (Column::Kind, tr("Type", "Tipo")),
            (Column::Size, tr("Size", "Tamaño")),
        ];
        for (i, (column, label)) in columns.into_iter().enumerate() {
            menu.check(sort.column == column, ID_SORT + i as u32, label);
        }
        menu.separator()
            .check(!sort.descending, ID_ASCENDING, tr("Ascending", "Ascendente"))
            .check(sort.descending, ID_DESCENDING, tr("Descending", "Descendente"));
        menu
    }

    fn view_menu_items(&self) -> Menu {
        let style = self.style.get();
        let menu = Menu::new();
        for (i, (option, label)) in STYLES.into_iter().enumerate() {
            menu.check(style == option, ID_VIEW + i as u32, tr(label.0, label.1));
        }
        menu
    }

    /// Runs a command shared by the toolbar and context menus.
    fn own_command(&self, id: u32) {
        const COLUMNS: [Column; 4] = [Column::Name, Column::Modified, Column::Kind, Column::Size];
        let sort = self.sort.get();
        match id {
            ID_ASCENDING => self.set_sort(Sort { descending: false, ..sort }),
            ID_DESCENDING => self.set_sort(Sort { descending: true, ..sort }),
            ID_REFRESH => self.refresh(),
            ID_COPY_PATH => self.copy_path(),
            ID_TERMINAL => {
                let folder = self.with_tab(|t| t.location.folder().and_then(Pidl::path));
                process::open_terminal(folder.as_deref());
            }
            ID_PROPERTIES => self.properties(),
            ID_PIN => {
                if let Some(folder) = self.with_tab(|t| t.location.folder().cloned()) {
                    self.toggle_pin(&[folder]);
                }
            }
            ID_SELECT_ALL => self.select_all(),
            ID_EXPLORER => {
                let folder = self.with_tab(|t| t.location.folder().map(Pidl::parsing_name));
                process::open_windows_explorer(folder.as_deref());
            }
            id if (ID_SORT..ID_SORT + 4).contains(&id) => {
                self.set_sort(Sort { column: COLUMNS[(id - ID_SORT) as usize], ..sort });
            }
            id if (ID_VIEW..ID_VIEW + STYLES.len() as u32).contains(&id) => {
                self.set_style(STYLES[(id - ID_VIEW) as usize].0);
            }
            _ => {}
        }
    }

    fn set_style(&self, style: Style) {
        self.style.set(style);
        self.relayout();
        let focus = self.with_tab(|t| t.focus);
        if let Some(focus) = focus {
            self.show(focus);
        }
    }

    fn sort_menu(&self) {
        let menu = self.sort_menu_items();
        self.own_command(self.popup(&menu, Command::Sort));
    }

    fn view_menu(&self) {
        let menu = self.view_menu_items();
        self.own_command(self.popup(&menu, Command::View));
    }

    fn more_menu(&self) {
        let on_disk = self.with_tab(|t| t.location.folder().is_some_and(|p| p.path().is_some()));
        let menu = Menu::new();
        let folded: Vec<(Button, bool)> = self.with_tab(|t| {
            let all = if self.bar(t, Writing::Nothing).folded { toolbar(t.is_recycle_bin()) } else { &[] };
            all.iter().filter(|b| bar::folds(b.0)).map(|b| (*b, self.enabled(b.0, t))).collect()
        });
        for (i, ((command, glyph, name), enabled)) in folded.iter().enumerate() {
            let (name, keys) = (tr(name.0, name.1), shortcuts::hint(command.keys()));
            let text = if keys.is_empty() { name.to_owned() } else { format!("{name}\t{keys}") };
            menu.item_if(*enabled, ID_FOLDED + i as u32, &text).glyph(*glyph);
        }
        if !folded.is_empty() {
            menu.separator();
        }
        menu.item(ID_SELECT_ALL, &shortcuts::label("files", tr("Select all", "Seleccionar todo"), "Ctrl+A"))
            .glyph('\u{E8B3}')
            .item(ID_COPY_PATH, &shortcuts::label("files", tr("Copy path", "Copiar ruta"), "Ctrl+Shift+C"))
            .glyph('\u{E8E4}')
            .item_if(on_disk, ID_TERMINAL, tr("Open in Terminal", "Abrir en Terminal"))
            .glyph('\u{E756}')
            .separator()
            .item(ID_EXPLORER, tr("Open in Windows File Explorer", "Abrir en el Explorador de Windows"))
            .glyph('\u{EC50}')
            .separator()
            .item(ID_PROPERTIES, &shortcuts::label("files", tr("Properties", "Propiedades"), "Alt+Enter"))
            .glyph('\u{E90F}');
        let chosen = self.popup(&menu, Command::More);
        match chosen.checked_sub(ID_FOLDED).and_then(|i| folded.get(i as usize)) {
            Some(((command, ..), _)) => self.run(*command),
            None => self.own_command(chosen),
        }
    }

    /// The folders above that the short path leaves out, the nearest one first.
    fn above_menu(&self) {
        let here = self.with_tab(|t| t.location.clone());
        let mut above = self.crumbs(&here);
        above.truncate(above.len().saturating_sub(SHORT_PATH));
        above.reverse();
        let menu = Menu::new();
        for (i, (name, _)) in above.iter().enumerate() {
            menu.item(1 + i as u32, &name.replace('&', "&&")).glyph('\u{E8B7}');
        }
        let at = self.below(Zone::Above);
        let chosen = menu.popup(self.hwnd, at.x, at.y, TPM_LEFTALIGN);
        if let Some((_, location)) = chosen.checked_sub(1).and_then(|i| above.get(i as usize)) {
            self.navigate(location.clone());
        }
    }

    fn copy_path(&self) {
        let paths = self.with_tab(|t| {
            let selected: Vec<String> = t.selection().map(|e| format!("\"{}\"", e.id)).collect();
            if selected.is_empty() { t.location.name() } else { selected.join("\r\n") }
        });
        if let Err(e) = velora_core::clipboard::set_text(self.hwnd, &paths) {
            log!("copy path: {e}");
        }
    }

    fn select_all(&self) {
        self.with_tab(|t| t.entries.iter_mut().for_each(|e| e.selected = true));
        self.invalidate();
    }

    fn clipboard_changed(&self) {
        // Text and pictures cannot be pasted into a folder.
        let format = unsafe { RegisterClipboardFormatW(CFSTR_SHELLIDLIST) };
        let has = |f: u32| unsafe { IsClipboardFormatAvailable(f) }.is_ok();
        self.can_paste.set(has(CF_HDROP.0 as u32) || has(format));
        self.invalidate();
    }

    // Context menus.

    fn item_menu(&self, at: POINT) {
        let selection = self.selection();
        let directory = self.with_tab(|t| t.location.folder().and_then(Pidl::path));
        shellmenu::set_directory(directory.as_deref());
        // Folders open here, not in Windows' own explorer.
        let intercept = |verb: &str| {
            let all_folders = || selection.iter().all(|p| shell::as_folder(p).is_some());
            match verb {
                "open" | "explore" if all_folders() => self.open_selection(false),
                "opennewtab" => self.open_selection(true),
                "opennewwindow" if all_folders() => {
                    selection.iter().filter_map(shell::as_folder).for_each(|p| self.new_window(&p.parsing_name()));
                }
                "copyaspath" => self.copy_path(),
                "cut" => self.copy(true),
                "copy" => self.copy(false),
                _ => return false,
            }
            true
        };
        let folders = self.with_tab(|t| t.selection().all(|e| e.folder));
        let own = folders.then(|| pin_option(&selection));
        match shellmenu::for_items_with(self.hwnd, &selection, at, own, &intercept) {
            Choice::Rename => self.begin_rename(),
            Choice::Own(ID_PIN) => self.toggle_pin(&selection),
            _ => {}
        }
        self.after_menu();
    }

    fn folder_menu(&self, at: POINT) {
        let folder = self.with_tab(|t| t.location.folder().and_then(|p| p.folder().ok()));
        let (view, sort) = (self.view_menu_items(), self.sort_menu_items());
        let before = |menu: &Menu| {
            menu.submenu(tr("View", "Ver"), view)
                .glyph('\u{E8A9}')
                .submenu(tr("Sort by", "Ordenar por"), sort)
                .glyph('\u{E8CB}')
                .item(ID_REFRESH, tr("Refresh", "Actualizar"))
                .glyph('\u{E72C}');
        };
        let Some(folder) = folder else {
            let menu = Menu::new();
            before(&menu);
            return self.own_command(menu.popup(self.hwnd, at.x, at.y, TPM_LEFTALIGN));
        };
        let on_disk = self.with_tab(|t| t.location.folder().is_some_and(|p| p.path().is_some()));
        let here = self.with_tab(|t| t.location.folder().cloned());
        let after = |menu: &Menu| {
            if let Some(here) = &here {
                let pin = pin_option(std::slice::from_ref(here));
                menu.item(pin.id, pin.label).glyph(pin.glyph);
            }
            menu.item_if(on_disk, ID_TERMINAL, tr("Open in Terminal", "Abrir en Terminal")).glyph('\u{E756}');
            menu.item(ID_EXPLORER, tr("Open in Windows File Explorer", "Abrir en el Explorador de Windows")).glyph('\u{EC50}');
        };
        if let Choice::Own(id) = shellmenu::for_background(self.hwnd, &folder, at, before, after) {
            self.own_command(id);
        }
        self.after_menu();
    }

    fn after_menu(&self) {
        // Folders on disk announce their changes; the rest do not.
        if self.with_tab(|t| t.location.folder().is_none_or(|p| p.path().is_none())) {
            self.refresh_soon();
        }
    }

    // Text boxes.

    fn open_field(&self, field: Field, area: RectF, text: &str, selection: (i32, i32)) {
        self.end_edit();
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return };
        let (from, to) = (
            self.to_screen(area.left as i32, area.top as i32),
            self.to_screen(area.right as i32, area.bottom as i32),
        );
        let rename = matches!(field, Field::Rename(_));
        let options = edit::Options {
            text,
            area: RECT { left: from.x, top: from.y, right: to.x, bottom: to.y },
            font: &view.theme.fonts.text,
            px: view.theme.window.font_size * view.scale,
            centered: rename && matches!(self.style.get(), Style::Icons(_)),
            border: rename,
            selection,
            background: view.theme.window.control,
            foreground: view.theme.colors.text.alpha(1.0),
            paths: field == Field::Address,
            message: MSG_EDITED,
        };
        match edit::open(self.hwnd, &options) {
            Ok(hwnd) => self.edit.set(Some((hwnd, field))),
            Err(e) => log!("text box: {e}"),
        }
        self.invalidate();
    }

    /// Text area inside a rounded field, one line high.
    fn field_text(&self, r: RectF, left: f32, right: f32) -> RectF {
        let s = frame::scale(self.hwnd);
        let line = 20.0 * s;
        let top = ((r.top + r.bottom - line) / 2.0).round();
        RectF { left: r.left + left * s, right: r.right - right * s, top, bottom: top + line }
    }

    fn edit_address(&self) {
        let text = self.with_tab(|t| {
            t.location.folder().map_or(String::new(), |p| p.path().unwrap_or_else(|| p.display_name()))
        });
        let Some(path) = self.with_tab(|t| self.bar(t, Writing::Path).path) else { return };
        let area = self.field_text(path, 12.0, 8.0);
        self.open_field(Field::Address, area, &text, (0, -1));
    }

    fn edit_search(&self) {
        let text = self.with_tab(|t| match &t.location {
            Location::Search { query, .. } => query.clone(),
            _ => String::new(),
        });
        let area = self.field_text(self.with_tab(|t| self.bar(t, Writing::Search).search), 12.0, 34.0);
        self.open_field(Field::Search, area, &text, (0, -1));
    }

    fn begin_rename(&self) {
        let s = frame::scale(self.hwnd);
        let content = self.areas().content;
        let style = self.style.get();
        let found = self.with_tab(|t| {
            let index = t.entries.iter().position(|e| e.selected)?;
            let r = t.geometry.rect(index)?;
            let block = t.geometry.blocks.iter().rev().find(|b| b.first <= index)?.section.style;
            let (dx, dy) = (content.left, content.top - t.scroll.round());
            let at = RectF { left: r.left + dx, right: r.right + dx, top: r.top + dy, bottom: r.bottom + dy };
            Some((index, t.entries[index].pidl.clone(), t.entries[index].folder, at, block))
        });
        let Some((index, pidl, folder, at, block)) = found else { return };
        let Ok(name) = pidl.name(SIGDN_PARENTRELATIVEEDITING) else { return };
        let area = match block {
            Style::Details => {
                let columns = self.with_tab(|t| self.columns(t, &RectF { left: content.left, right: content.right, ..at }, s));
                let icon = self.view.borrow().as_ref().map_or(16.0, |v| v.theme.files.row_icon);
                let middle = (at.top + at.bottom) / 2.0;
                let (left, right) = (at.left + (17.0 + icon) * s, columns[0].1.right);
                RectF { left, right, top: middle - 11.0 * s, bottom: middle + 11.0 * s }
            }
            Style::Icons(size) => {
                let top = at.top + 8.0 * s + size * s;
                RectF { left: at.left + 2.0 * s, right: at.right - 2.0 * s, top, bottom: top + 22.0 * s }
            }
            Style::Tiles => {
                RectF { left: at.left + 64.0 * s, right: at.right - 8.0 * s, top: at.top + 12.0 * s, bottom: at.top + 34.0 * s }
            }
        };
        let _ = style;
        // Like Explorer, leave the extension out of the initial selection.
        let stem = if folder { None } else { name.rfind('.').filter(|&i| i > 0) };
        let end = stem.map_or(-1, |i| name[..i].encode_utf16().count() as i32);
        self.open_field(Field::Rename(index), area, &name, (0, end));
    }

    /// Closes the open text box, if any, without applying it.
    fn end_edit(&self) {
        if let Some((hwnd, _)) = self.edit.take() {
            edit::close(hwnd);
            self.invalidate();
        }
    }

    fn edited(&self, how: usize, hwnd: isize) {
        let Some((edit, field)) = self.edit.get().filter(|(e, _)| e.0 as isize == hwnd) else { return };
        self.edit.set(None);
        let text = edit::close(edit).trim().to_owned();
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SEARCH) };
        self.invalidate();
        match field {
            Field::Address if how == edit::ACCEPTED && !text.is_empty() => self.go_to(&text),
            Field::Search if how == edit::CANCELLED => self.clear_search(),
            Field::Search if how == edit::ACCEPTED => self.search(&text),
            Field::Rename(index) if how != edit::CANCELLED && !text.is_empty() => {
                let pidl = self.with_tab(|t| t.entries.get(index).map(|e| e.pidl.clone()));
                if let Some(pidl) = pidl {
                    self.rename(&pidl, &text);
                }
            }
            _ => {}
        }
    }

    fn rename(&self, pidl: &Pidl, name: &str) {
        if pidl.name(SIGDN_PARENTRELATIVEEDITING).is_ok_and(|old| old == name) {
            return;
        }
        let run = || -> Result<()> {
            let parent = pidl.parent().ok_or_else(windows::core::Error::empty)?;
            unsafe {
                let flags = SHGDNF(SHGDN_INFOLDER.0 | SHGDN_FOREDITING.0);
                parent.folder()?.SetNameOf(Some(self.hwnd), ILFindLastID(pidl.as_ptr()), &HSTRING::from(name), flags, None)
            }
        };
        match run() {
            Ok(()) => {
                self.with_tab(|t| t.reveal = vec![name.to_owned()]);
                self.refresh();
            }
            Err(e) => log!("rename to {name}: {e}"),
        }
    }

    /// Goes to something typed in the address bar.
    fn go_to(&self, text: &str) {
        let text = expand(text.trim_matches('"'));
        match Pidl::parse(&text) {
            Ok(pidl) => match shell::as_folder(&pidl) {
                Some(folder) => self.navigate(Location::Folder(folder)),
                None => shellmenu::open(self.hwnd, &[pidl]),
            },
            Err(e) => {
                log!("go to {text}: {e}");
                let message = format!("{text}\n\n{}", e.message());
                unsafe { MessageBoxW(Some(self.hwnd), &HSTRING::from(message), w!("Files"), MB_ICONWARNING) };
            }
        }
    }

    fn search(&self, query: &str) {
        let folder = self.with_tab(|t| t.location.folder().cloned());
        // From the start page, search the user's own files.
        let folder = folder.or_else(|| Pidl::known(&FOLDERID_Profile).ok());
        match folder {
            _ if query.is_empty() => self.clear_search(),
            Some(folder) => {
                let next = Location::Search { folder, query: query.to_owned() };
                if !self.with_tab(|t| t.location.same_as(&next)) {
                    self.navigate(next);
                }
            }
            None => {}
        }
    }

    fn clear_search(&self) {
        if self.with_tab(|t| matches!(t.location, Location::Search { .. })) {
            self.travel(false);
        }
    }

    // Mouse.

    fn hit(&self, p: POINT) -> Option<Zone> {
        let (x, y) = (p.x as f32, p.y as f32);
        // Later zones were painted on top.
        let zone = self.zones.borrow().iter().rev().find(|(_, r)| contains(r, x, y)).map(|(z, _)| *z);
        if zone.is_some() || !contains(&self.areas().content, x, y) {
            return zone;
        }
        let (x, y) = self.to_content(p);
        self.with_tab(|t| t.geometry.hit(x, y)).map(Zone::Item)
    }

    /// Whether a point in the tab strip moves the window.
    fn is_caption(&self, p: POINT) -> bool {
        (p.y as f32) < self.areas().tabs.bottom && self.hit(p).is_none()
    }

    fn on_left_down(&self, p: POINT) {
        let _ = unsafe { SetFocus(Some(self.hwnd)) };
        self.keyboard.set(false);
        self.tips.forget();
        let zone = self.hit(p);
        let (ctrl, shift) = (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0));
        let press = match zone {
            Some(Zone::Item(index)) => {
                let was = self.with_tab(|t| t.entries[index].selected);
                self.with_tab(|t| match (shift, ctrl) {
                    (true, _) => t.select_range(index, ctrl),
                    (false, true) => t.toggle(index),
                    (false, false) if !was => t.select_only(Some(index)),
                    _ => t.focus = Some(index),
                });
                // Clicking one of several selected entries only collapses the selection if no drag follows.
                Press::Item { index, at: p, collapse: was && !ctrl && !shift }
            }
            Some(Zone::Scrollbar) => {
                let r = self.areas().content;
                let visible = r.bottom - r.top;
                let thumb = self.with_tab(|t| scroll_thumb(t, visible, frame::scale(self.hwnd)));
                let Some((top, length)) = thumb else { return };
                let y = p.y as f32 - r.top;
                // Clicking the track jumps there; dragging the thumb keeps the grip.
                let grab = if (top..top + length).contains(&y) { y - top } else { length / 2.0 };
                Press::Scroll { grab }
            }
            Some(Zone::SideEdge) => Press::SideEdge,
            Some(Zone::HeaderEdge(column)) => {
                Press::HeaderEdge { column, x: p.x, width: self.widths.get()[column_index(column)] }
            }
            // Tabs and menus react right away.
            Some(Zone::Tab(i)) => return self.switch_tab(i),
            Some(Zone::Address | Zone::Crumb(_)) => return self.edit_address(),
            Some(Zone::Above) => return self.above_menu(),
            Some(Zone::Search) => return self.edit_search(),
            Some(Zone::Command(c)) if matches!(c, Command::New | Command::Sort | Command::View | Command::More) => {
                return self.run(c);
            }
            Some(zone) => Press::Button(zone),
            None if contains(&self.areas().content, p.x as f32, p.y as f32) => {
                if !ctrl && !shift {
                    self.with_tab(|t| t.select_only(None));
                }
                let base = self.with_tab(|t| (0..t.entries.len()).filter(|&i| t.entries[i].selected).collect());
                let at = self.to_content(p);
                unsafe { SetTimer(Some(self.hwnd), TIMER_AUTOSCROLL, 16, None) };
                Press::Marquee { from: at, to: at, base }
            }
            None => return,
        };
        let scrolling = matches!(press, Press::Scroll { .. });
        self.press.replace(press);
        unsafe { SetCapture(self.hwnd) };
        if scrolling {
            self.on_drag(p);
        }
        self.invalidate();
    }

    /// Mouse movement while something is pressed.
    fn on_drag(&self, p: POINT) {
        let mut drag = false;
        let s = frame::scale(self.hwnd);
        match &mut *self.press.borrow_mut() {
            Press::Item { at, .. } => {
                let (dx, dy) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
                drag = (p.x - at.x).abs() > dx || (p.y - at.y).abs() > dy;
            }
            Press::Marquee { from, to, base } => {
                *to = self.to_content(p);
                let area = RectF {
                    left: from.0.min(to.0),
                    top: from.1.min(to.1),
                    right: from.0.max(to.0),
                    bottom: from.1.max(to.1),
                };
                self.with_tab(|t| {
                    t.entries.iter_mut().for_each(|e| e.selected = false);
                    for i in t.geometry.touching(&area).into_iter().chain(base.iter().copied()) {
                        t.entries[i].selected = true;
                    }
                });
            }
            Press::Scroll { grab } => {
                let r = self.areas().content;
                let visible = r.bottom - r.top;
                self.with_tab(|t| {
                    if let Some((_, length)) = scroll_thumb(t, visible, s) {
                        let along = (p.y as f32 - r.top - *grab) / (visible - length).max(1.0);
                        t.scroll_goal = along * (t.geometry.height - visible);
                        t.clamp(visible);
                        t.scroll = t.scroll_goal;
                    }
                });
            }
            Press::SideEdge => self.side_width.set((p.x as f32 / s).clamp(120.0, 480.0)),
            Press::HeaderEdge { column, x, width } => {
                let mut widths = self.widths.get();
                widths[column_index(*column)] = (*width - (p.x - *x) as f32 / s).clamp(60.0, 600.0);
                self.widths.set(widths);
            }
            Press::Button(_) | Press::None => {}
        }
        if drag {
            self.begin_drag();
        } else if matches!(*self.press.borrow(), Press::SideEdge) {
            self.relayout();
        }
        self.invalidate();
    }

    fn on_move(&self, p: POINT, button_down: bool) {
        if !matches!(*self.press.borrow(), Press::None) {
            if button_down {
                self.on_drag(p);
            } else {
                // The button was released where this window could not see it.
                self.press.replace(Press::None);
                self.invalidate();
            }
            return;
        }
        self.pointer.set((p.x as f32, p.y as f32));
        let hit = self.hit(p);
        if self.hover.replace(hit) != hit {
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

    fn on_left_up(&self, p: POINT) {
        let press = self.press.replace(Press::None);
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_AUTOSCROLL) };
        let _ = unsafe { ReleaseCapture() };
        self.invalidate();
        match press {
            Press::Item { index, collapse: true, .. } => self.with_tab(|t| t.select_only(Some(index))),
            Press::Button(zone) if self.hit(p) == Some(zone) => self.click(zone),
            _ => {}
        }
    }

    fn click(&self, zone: Zone) {
        match zone {
            Zone::TabClose(i) => self.close_tab(i),
            Zone::NewTab => self.add_tab(model::start_page(), Vec::new()),
            Zone::Back => self.travel(false),
            Zone::Forward => self.travel(true),
            Zone::Up => self.go_up(),
            Zone::Refresh => self.refresh(),
            Zone::SearchClear => self.clear_search(),
            Zone::Side(_) => {
                if let Some(location) = self.place(zone) {
                    self.navigate(location);
                }
            }
            Zone::Command(command) => self.run(command),
            Zone::Header(column) => {
                let sort = self.sort.get();
                let descending = sort.column == column && !sort.descending;
                self.set_sort(Sort { column, descending });
            }
            Zone::Style(style) => self.set_style(style),
            _ => {}
        }
    }

    /// Where a breadcrumb or navigation pane entry leads.
    fn place(&self, zone: Zone) -> Option<Location> {
        match zone {
            Zone::Crumb(i) => {
                let here = self.with_tab(|t| t.location.clone());
                self.crumbs(&here).get(i).map(|(_, l)| l.clone())
            }
            Zone::Side(i) => match self.side.borrow().get(i) {
                Some(SideItem::Place { location, .. }) => Some(location.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    fn on_middle_click(&self, p: POINT) {
        match self.hit(p) {
            Some(Zone::Tab(i) | Zone::TabClose(i)) => self.close_tab(i),
            Some(Zone::Item(index)) => {
                self.with_tab(|t| t.select_only(Some(index)));
                self.open_selection(true);
            }
            Some(zone) => {
                if let Some(location) = self.place(zone) {
                    self.add_tab(location, Vec::new());
                }
            }
            None => {}
        }
    }

    fn on_context_menu(&self, l: LPARAM) {
        self.end_edit();
        if shellmenu::keyboard_position(l) {
            let content = self.areas().content;
            let at = self.with_tab(|t| {
                let r = t.entries.iter().position(|e| e.selected).and_then(|i| t.geometry.rect(i));
                r.map(|r| (content.left + r.left + 40.0, content.top + r.bottom - t.scroll))
            });
            return match at {
                Some((x, y)) => self.item_menu(self.to_screen(x as i32, y as i32)),
                None => self.folder_menu(self.to_screen(content.left as i32 + 20, content.top as i32 + 20)),
            };
        }
        let at = point_from(l);
        let mut p = at;
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        match self.hit(p) {
            Some(Zone::Item(index)) => {
                self.with_tab(|t| {
                    if !t.entries[index].selected {
                        t.select_only(Some(index));
                    }
                });
                self.invalidate();
                self.item_menu(at);
            }
            Some(zone @ (Zone::Side(_) | Zone::Crumb(_))) => {
                let Some(location) = self.place(zone) else { return };
                let menu = Menu::new();
                menu.item(1, tr("Open", "Abrir"))
                    .item(2, tr("Open in new tab", "Abrir en una pestaña nueva"))
                    .item(3, tr("Open in new window", "Abrir en una ventana nueva"));
                // What is always in the pane cannot be taken out, nor put there twice.
                let fixed = matches!(zone, Zone::Side(i) if !self.side.borrow().get(i).is_some_and(SideItem::is_pinned));
                let folder = location.folder().filter(|_| !fixed).cloned();
                if let Some(folder) = &folder {
                    let pin = pin_option(std::slice::from_ref(folder));
                    menu.separator().item(pin.id, pin.label).glyph(pin.glyph);
                }
                match menu.popup(self.hwnd, at.x, at.y, TPM_LEFTALIGN) {
                    1 => self.navigate(location),
                    2 => self.add_tab(location, Vec::new()),
                    3 => self.new_window(&location.name()),
                    ID_PIN => folder.iter().for_each(|f| self.toggle_pin(std::slice::from_ref(f))),
                    _ => {}
                }
            }
            _ if contains(&self.areas().content, p.x as f32, p.y as f32) => {
                self.with_tab(|t| t.select_only(None));
                self.invalidate();
                self.folder_menu(at);
            }
            _ => {}
        }
    }

    fn on_wheel(&self, delta: i16, screen: POINT) {
        let mut p = screen;
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        let s = frame::scale(self.hwnd);
        let areas = self.areas();
        let distance = -(delta as f32) / WHEEL_DELTA as f32 * 96.0 * s;
        if key_down(VK_CONTROL.0) {
            // Bigger or smaller icons, as in Explorer.
            let at = STYLES.iter().position(|(style, _)| *style == self.style.get()).unwrap_or(0);
            let next = if delta > 0 { at.saturating_sub(1) } else { (at + 1).min(STYLES.len() - 1) };
            return self.set_style(STYLES[next].0);
        }
        if contains(&areas.side, p.x as f32, p.y as f32) {
            let row = self.view.borrow().as_ref().map_or(32.0, |v| v.theme.window.sidebar_row);
            let rows = self.side.borrow().len() as f32 * row * s;
            let limit = (rows - (areas.side.bottom - areas.side.top)).max(0.0);
            self.side_scroll.set((self.side_scroll.get() + distance).clamp(0.0, limit));
        } else {
            self.with_tab(|t| {
                t.scroll_goal += distance;
                t.clamp(areas.content.bottom - areas.content.top);
            });
        }
        self.clock.wake();
        self.invalidate();
    }

    /// Keeps scrolling while a selection rectangle is held past the edge.
    fn autoscroll(&self) {
        let r = self.areas().content;
        let mut p = cursor();
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        let y = p.y as f32;
        let past = if y < r.top { y - r.top } else { (y - r.bottom).max(0.0) };
        if past != 0.0 && matches!(*self.press.borrow(), Press::Marquee { .. }) {
            self.with_tab(|t| {
                t.scroll_goal += past * 0.3;
                t.clamp(r.bottom - r.top);
                t.scroll = t.scroll_goal;
            });
            self.on_drag(p);
        }
    }

    fn begin_drag(&self) {
        self.press.replace(Press::None);
        let _ = unsafe { ReleaseCapture() };
        let pidls = self.selection();
        if pidls.is_empty() {
            return;
        }
        self.dragging.set(true);
        let result = shell::data_object(&pidls).and_then(|data| unsafe {
            SHDoDragDrop(Some(self.hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)
        });
        if let Err(e) = result {
            log!("drag: {e}");
        }
        self.dragging.set(false);
        self.drop.set(None);
        self.refresh_soon();
    }

    fn on_cursor(&self) -> bool {
        let shape = match self.hover.get() {
            Some(Zone::SideEdge | Zone::HeaderEdge(_)) => IDC_SIZEWE,
            Some(Zone::Address | Zone::Crumb(_) | Zone::Search) => IDC_IBEAM,
            _ => return false,
        };
        unsafe { SetCursor(LoadCursorW(None, shape).ok()) };
        true
    }

    // Keyboard.

    fn show(&self, index: usize) {
        let r = self.areas().content;
        let s = frame::scale(self.hwnd);
        self.with_tab(|t| t.show(index, r.bottom - r.top, HEADER * s));
        self.clock.wake();
        self.invalidate();
    }

    /// Returns whether the key did something.
    fn on_key(&self, key: VIRTUAL_KEY) -> bool {
        let (ctrl, shift, alt) = (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0), key_down(VK_MENU.0));
        let count = self.tabs.borrow().len();
        match key {
            VK_LEFT if alt => self.travel(false),
            VK_RIGHT if alt => self.travel(true),
            VK_UP if alt => self.go_up(),
            VK_RETURN if alt => self.properties(),
            VK_D if alt => self.edit_address(),
            _ if alt => return false,
            VK_BACK => self.travel(false),
            VK_TAB if ctrl => {
                let step = if shift { count - 1 } else { 1 };
                self.switch_tab((self.current.get() + step) % count);
            }
            VK_T if ctrl => self.add_tab(model::start_page(), Vec::new()),
            VK_W if ctrl => self.close_tab(self.current.get()),
            VK_N if ctrl && shift => self.create(true),
            VK_N if ctrl => {
                let name = self.with_tab(|t| t.location.name());
                self.new_window(&name);
            }
            VK_L if ctrl => self.edit_address(),
            VK_F4 => self.edit_address(),
            VK_F if ctrl => self.edit_search(),
            VK_F3 => self.edit_search(),
            VK_C if ctrl && shift => self.copy_path(),
            VK_C if ctrl => self.copy(false),
            VK_X if ctrl => self.copy(true),
            VK_V if ctrl => self.paste(),
            VK_A if ctrl => self.select_all(),
            VK_F2 => self.begin_rename(),
            VK_F5 => self.refresh(),
            VK_DELETE => self.delete(),
            VK_RETURN => self.open_selection(ctrl),
            VK_ESCAPE => {
                self.with_tab(|t| t.select_only(None));
                self.clear_search();
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT => {
                self.move_focus(key, shift, ctrl);
                // What is being shown changes with what is chosen.
                if preview::is_looking() {
                    self.look();
                }
            }
            VK_SPACE if ctrl => {
                if let Some(focus) = self.with_tab(|t| t.focus) {
                    self.with_tab(|t| t.toggle(focus));
                }
            }
            // In the middle of a name, it is one more letter.
            VK_SPACE if self.typed.borrow().1.elapsed().as_millis() > 900 || self.typed.borrow().0.is_empty() => self.look(),
            _ => return false,
        }
        self.keyboard.set(true);
        self.invalidate();
        true
    }

    /// Shows what is chosen without opening it.
    fn look(&self) {
        let paths: Vec<String> = self.selection().iter().filter_map(Pidl::path).collect();
        preview::look(self.hwnd, &paths);
    }

    fn move_focus(&self, key: VIRTUAL_KEY, shift: bool, ctrl: bool) {
        let r = self.areas().content;
        let row = self.view.borrow().as_ref().map_or(32.0, |v| v.theme.files.row_height);
        let page = ((r.bottom - r.top) / (row * frame::scale(self.hwnd))) as i32 - 1;
        let next = self.with_tab(|t| {
            let last = t.entries.len().checked_sub(1)?;
            let Some(from) = t.focus.filter(|f| *f <= last) else { return Some(0) };
            let repeat = |dy: i32| (0..page.max(1)).fold(from, |i, _| t.geometry.neighbor(i, 0, dy));
            Some(match key {
                VK_LEFT => t.geometry.neighbor(from, -1, 0),
                VK_RIGHT => t.geometry.neighbor(from, 1, 0),
                VK_UP => t.geometry.neighbor(from, 0, -1),
                VK_DOWN => t.geometry.neighbor(from, 0, 1),
                VK_PRIOR => repeat(-1),
                VK_NEXT => repeat(1),
                VK_HOME => 0,
                _ => last,
            })
        });
        let Some(next) = next else { return };
        self.with_tab(|t| match (shift, ctrl) {
            (true, _) => t.select_range(next, ctrl),
            (false, true) => t.focus = Some(next),
            _ => t.select_only(Some(next)),
        });
        self.show(next);
    }

    /// Jumps to the entry whose name starts with what is being typed.
    fn on_char(&self, c: char) {
        if c.is_control() || key_down(VK_CONTROL.0) {
            return;
        }
        let mut typed = self.typed.borrow_mut();
        if typed.1.elapsed().as_millis() > 900 {
            typed.0.clear();
            // No name starts with a space: it was for something else.
            if c == ' ' {
                return;
            }
        }
        typed.0.extend(c.to_lowercase());
        typed.1 = Instant::now();
        let prefix = typed.0.clone();
        drop(typed);
        let found = self.with_tab(|t| {
            let count = t.entries.len();
            // A single letter moves on to the next match; more letters refine the current one.
            let start = t.focus.map_or(0, |f| if prefix.chars().count() == 1 { f + 1 } else { f });
            (0..count).map(|i| (start + i) % count).find(|&i| t.entries[i].name.to_lowercase().starts_with(&prefix))
        });
        if let Some(index) = found {
            self.with_tab(|t| t.select_only(Some(index)));
            self.show(index);
        }
    }

    // Painting.

    fn paint(&self) {
        let elapsed = self.clock.frame();
        let areas = self.areas();
        let mut zones = None;
        let moving;
        let result = match &*self.view.borrow() {
            Some(view) => {
                let mut tabs = self.tabs.borrow_mut();
                let current = self.current.get();
                let Some(tab) = tabs.get_mut(current) else { return };
                tab.scroll = self.glide.go(tab.scroll, tab.scroll_goal, elapsed, 30.0, 0.5);
                moving = tab.scroll != tab.scroll_goal;
                self.clock.keep(moving);
                view.surface.draw(|c| {
                    let mut painter =
                        Painter { c, view, t: &view.theme, s: view.scale, files: self, zones: Vec::new() };
                    let drawn = painter.window(&areas, &mut tabs, current);
                    zones = Some(painter.zones);
                    drawn
                })
            }
            None => return,
        };
        if let Some(zones) = zones {
            self.zones.replace(zones);
        }
        if let Err(e) = result {
            log!("paint: {e}");
            self.rebuild_in(200);
        } else if moving {
            self.invalidate();
        }
    }

    fn rebuild_in(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, ms, None) };
    }

    fn resized(&self) {
        let (w, h) = self.client();
        if w == 0 || h == 0 {
            return; // Minimized.
        }
        self.end_edit();
        let failed = match &*self.view.borrow() {
            Some(view) => view.surface.resize(w as u32, h as u32).inspect_err(|e| log!("resize: {e}")).is_err(),
            None => return,
        };
        if failed {
            return self.rebuild_in(200);
        }
        self.relayout();
        // Drawn right away, so that the contents keep up with the border.
        self.paint();
    }

    fn on_timer(&self, id: usize) {
        if id == TIMER_AUTOSCROLL {
            return self.autoscroll();
        }
        let _ = unsafe { KillTimer(Some(self.hwnd), id) };
        match id {
            TIMER_TIP => self.invalidate(),
            // Refreshing now would pull the entry from under the user.
            TIMER_REFRESH if self.dragging.get() || self.renaming().is_some() => self.refresh_soon(),
            TIMER_REFRESH => self.refresh(),
            TIMER_SEARCH => {
                if let Some((edit, Field::Search)) = self.edit.get() {
                    self.search(edit::text(edit).trim());
                }
            }
            TIMER_REBUILD => {
                if let Err(e) = self.build() {
                    log!("rebuild: {e}");
                    self.rebuild_in(1000);
                }
            }
            _ => {}
        }
    }

    fn save_settings(&self) {
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let _ = unsafe { GetWindowPlacement(self.hwnd, &mut placement) };
        Settings {
            window: placement.rcNormalPosition,
            maximized: placement.showCmd == SW_SHOWMAXIMIZED.0 as u32,
            style: self.style.get(),
            sort: self.sort.get(),
            widths: self.widths.get(),
            side_width: self.side_width.get(),
        }
        .save();
    }
}

const ID_SORT: u32 = OWN_IDS + 10;
const ID_ASCENDING: u32 = OWN_IDS + 14;
const ID_DESCENDING: u32 = OWN_IDS + 15;
const ID_VIEW: u32 = OWN_IDS + 20;
const ID_REFRESH: u32 = OWN_IDS + 30;
const ID_COPY_PATH: u32 = OWN_IDS + 31;
const ID_TERMINAL: u32 = OWN_IDS + 32;
const ID_PROPERTIES: u32 = OWN_IDS + 33;
const ID_SELECT_ALL: u32 = OWN_IDS + 34;
const ID_EXPLORER: u32 = OWN_IDS + 35;
const ID_PIN: u32 = OWN_IDS + 36;
/// What the bar has no room for.
const ID_FOLDED: u32 = OWN_IDS + 40;

/// How many folders the path shows, counting the current one.
pub const SHORT_PATH: usize = 2;

fn all_pinned(folders: &[Pidl]) -> bool {
    pins::has_all(&folders.iter().map(Pidl::parsing_name).collect::<Vec<_>>())
}

/// Pins folders in the navigation pane, or takes them out. The same option of Windows is about its own list.
fn pin_option(folders: &[Pidl]) -> shellmenu::Own {
    let there = all_pinned(folders);
    shellmenu::Own {
        id: ID_PIN,
        label: if there { tr("Unpin from the sidebar", "Desanclar del menú lateral") } else { tr("Pin to the sidebar", "Anclar al menú lateral") },
        glyph: if there { '\u{E77A}' } else { '\u{E718}' },
        instead_of: &["pintohome", "unpinfromhome"],
    }
}

/// `rows` are those of the pane from top to bottom, and whether each one is a pinned folder.
fn gap_in(rows: &[(bool, RectF)], y: f32) -> Option<usize> {
    let pinned: Vec<RectF> = rows.iter().filter(|r| r.0).map(|r| r.1).collect();
    if let Some(i) = pinned.iter().position(|r| (r.top..r.bottom).contains(&y)) {
        let r = pinned[i];
        let part = (y - r.top) / (r.bottom - r.top).max(1.0);
        return if part < 0.28 { Some(i) } else if part > 0.72 { Some(i + 1) } else { None };
    }
    if rows.iter().any(|(_, r)| (r.top..r.bottom).contains(&y)) {
        return None; // One of those that are always there.
    }
    let above = pinned.iter().filter(|r| r.bottom <= y).count();
    // Below everything there is room, and it is easier to reach than the last gap.
    Some(if rows.last().is_none_or(|r| y >= r.1.bottom) { pinned.len() } else { above })
}

const STYLES: [(Style, (&str, &str)); 4] = [
    (Style::Icons(192.0), ("Extra large icons", "Iconos muy grandes")),
    (Style::Icons(96.0), ("Large icons", "Iconos grandes")),
    (Style::Icons(48.0), ("Medium icons", "Iconos medianos")),
    (Style::Details, ("Details", "Detalles")),
];

fn column_index(column: Column) -> usize {
    match column {
        Column::Place => 0,
        Column::Modified | Column::Name => 1,
        Column::Kind => 2,
        Column::Size => 3,
    }
}

/// The top of the namespace, which Velora replaces with its own start page.
fn is_root(pidl: &Pidl) -> bool {
    const EMPTY: u32 = 2;
    let size = unsafe { ILGetSize(Some(pidl.as_ptr())) };
    size <= EMPTY
}

/// Shows the icon of the explorer this replaces, straight from the user's own Windows.
fn borrow_icon(hwnd: HWND) {
    let explorer = HSTRING::from(process::windows_explorer().as_path());
    let (mut large, mut small) = (HICON::default(), HICON::default());
    unsafe {
        ExtractIconExW(&explorer, 0, Some(&mut large), Some(&mut small), 1);
        for (which, icon) in [(ICON_BIG, large), (ICON_SMALL, small)] {
            if !icon.is_invalid() {
                SendMessageW(hwnd, WM_SETICON, Some(WPARAM(which as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

/// Replaces variables such as `%APPDATA%`.
fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('%') {
        out += before;
        match after.split_once('%').and_then(|(name, tail)| Some((std::env::var(name).ok()?, tail))) {
            Some((value, tail)) => {
                out += &value;
                rest = tail;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

/// Drop spots: the folder being shown, its entries, and places in the navigation pane.
const HERE: Spot = Spot::MAX;
const SIDE: Spot = 1 << 40;
/// Between two pinned folders of the pane.
const GAP: Spot = 1 << 41;

impl DropHost for Files {
    fn hwnd(&self) -> HWND {
        self.hwnd
    }
    fn spot_at(&self, screen: POINT) -> Option<Spot> {
        let mut p = screen;
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        if let Some(gap) = self.gap_at(p).filter(|_| !self.carried.borrow().is_empty()) {
            return Some(GAP | gap as Spot);
        }
        match self.hit(p) {
            Some(Zone::Side(i)) => Some(SIDE | i as Spot),
            Some(Zone::Item(index)) => {
                let accepts = self.with_tab(|t| {
                    let e = &t.entries[index];
                    let itself = self.dragging.get() && e.selected;
                    !itself && (e.folder || e.pidl.attributes(SFGAO_DROPTARGET).contains(SFGAO_DROPTARGET))
                });
                Some(if accepts { index as Spot } else { HERE })
            }
            _ => contains(&self.areas().content, p.x as f32, p.y as f32).then_some(HERE),
        }
    }
    fn target(&self, spot: Spot) -> Option<IDropTarget> {
        if spot == HERE {
            let folder = self.with_tab(|t| t.location.folder().cloned())?;
            return unsafe { folder.folder().ok()?.CreateViewObject(self.hwnd) }.ok();
        }
        if spot & GAP != 0 {
            return None;
        }
        let pidl = if spot & SIDE != 0 {
            self.place(Zone::Side((spot & !SIDE) as usize))?.folder()?.clone()
        } else {
            self.with_tab(|t| t.entries.get(spot as usize).map(|e| e.pidl.clone()))?
        };
        shell::drop_target(&pidl).ok()
    }
    fn entering(&self, data: &IDataObject) {
        let items = shell::items_in(data).unwrap_or_default();
        let folders: Option<Vec<Pidl>> = items.iter().map(shell::as_folder).collect();
        self.carried.replace(folders.unwrap_or_default());
    }
    fn accepts(&self, spot: Spot) -> bool {
        spot != HERE && spot & GAP != 0 && !self.carried.borrow().is_empty()
    }
    fn effect(&self) -> DROPEFFECT {
        DROPEFFECT_LINK
    }
    fn drop_here(&self, spot: Spot, _screen: POINT) {
        let before = self.side.borrow().iter().filter(|i| i.is_pinned()).nth((spot & !GAP) as usize).map(|i| i.name_id().to_owned());
        let folders = self.carried.take();
        self.pin(&folders, before.as_deref());
    }
    fn highlight(&self, spot: Option<Spot>) {
        let gap = spot.filter(|s| *s != HERE && s & GAP != 0).map(|s| (s & !GAP) as usize);
        if self.gap.replace(gap) != gap {
            self.invalidate();
        }
        let zone = spot.filter(|s| *s != HERE && s & GAP == 0).map(|s| {
            if s & SIDE != 0 { Zone::Side((s & !SIDE) as usize) } else { Zone::Item(s as usize) }
        });
        if self.drop.replace(zone) != zone {
            self.invalidate();
        }
    }
    fn hovering(&self, screen: POINT) {
        let mut p = screen;
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        let r = self.areas().content;
        let (y, edge) = (p.y as f32, 40.0 * frame::scale(self.hwnd));
        let step = if y < r.top + edge { -12.0 } else if y > r.bottom - edge { 12.0 } else { return };
        if contains(&r, p.x as f32, y) {
            self.with_tab(|t| {
                t.scroll_goal += step;
                t.clamp(r.bottom - r.top);
            });
            self.invalidate();
        }
    }
    fn dropped(&self) {
        self.refresh_soon();
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let default = || DefWindowProcW(hwnd, msg, w, l);
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Files;
        if raw.is_null() {
            return default();
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let files = Rc::from_raw(raw);
        if files.buttons.watch(hwnd, msg, w) {
            files.invalidate();
        }
        if let Some(result) = files.buttons.handle(hwnd, msg, w, l, |p| files.is_caption(p)) {
            return result;
        }
        if let Some(result) = shellmenu::forward(msg, w, l) {
            return result;
        }
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                files.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => {
                // The window keeps looking active while the user types in one of its own text boxes.
                let active = w.0 != 0 || files.edit.get().is_some();
                return DefWindowProcW(hwnd, msg, WPARAM(active as usize), l);
            }
            WM_SIZE => files.resized(),
            WM_ENTERSIZEMOVE => files.end_edit(),
            WM_GETMINMAXINFO => {
                let s = frame::scale(hwnd);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (560.0 * s) as i32, y: (360.0 * s) as i32 };
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                let _ = SetWindowPos(hwnd, None, r.left, r.top, width(r), height(r), flags);
                files.rebuild_in(10);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if w.0 as u32 != SPI_SETWORKAREA.0 {
                    files.rebuild_in(200);
                }
            }
            WM_DEVICECHANGE => {
                if files.with_tab(|t| t.is_this_pc() || matches!(t.location, Location::Home)) {
                    files.refresh_soon();
                }
            }
            WM_MOUSEMOVE => files.on_move(point_from(l), w.0 as u32 & MK_LBUTTON.0 != 0),
            WM_MOUSELEAVE => {
                files.hover.set(None);
                files.pointer.set((-1.0, -1.0));
                files.invalidate();
            }
            WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT && files.on_cursor() => return LRESULT(1),
            WM_LBUTTONDOWN => files.on_left_down(point_from(l)),
            WM_LBUTTONUP => files.on_left_up(point_from(l)),
            WM_LBUTTONDBLCLK => match files.hit(point_from(l)) {
                Some(Zone::Item(_)) => files.open_selection(key_down(VK_CONTROL.0)),
                _ => files.on_left_down(point_from(l)),
            },
            WM_MBUTTONUP => files.on_middle_click(point_from(l)),
            WM_XBUTTONUP => {
                files.travel(hiword(w) as u16 == XBUTTON2);
                return LRESULT(1);
            }
            WM_CAPTURECHANGED => {
                files.press.replace(Press::None);
                files.invalidate();
            }
            WM_CONTEXTMENU => files.on_context_menu(l),
            WM_MOUSEWHEEL => files.on_wheel(hiword(w), point_from(l)),
            WM_KEYDOWN => {
                files.on_key(VIRTUAL_KEY(w.0 as u16));
            }
            WM_SYSKEYDOWN => {
                if !files.on_key(VIRTUAL_KEY(w.0 as u16)) {
                    return default();
                }
            }
            // Would beep for the Alt combinations handled above.
            WM_SYSCHAR if w.0 != VK_SPACE.0 as usize => {}
            WM_CHAR => files.on_char(char::from_u32(w.0 as u32).unwrap_or('\0')),
            WM_TIMER => files.on_timer(w.0),
            WM_CLIPBOARDUPDATE => {
                files.clipboard_changed();
                files.forget_cut();
            }
            m if m == ipc::config_message() => files.restyle(),
            m if m == pins::changed_message() => {
                files.build_side();
                files.invalidate();
                if files.with_tab(|t| matches!(t.location, Location::Home)) {
                    files.refresh_soon();
                }
            }
            WM_CTLCOLOREDIT => return edit::colors(w),
            WM_COMMAND if (w.0 >> 16) as u32 == EN_CHANGE => {
                if let Some(Field::Search) = files.editing() {
                    SetTimer(Some(hwnd), TIMER_SEARCH, 300, None);
                }
            }
            MSG_EDITED => files.edited(w.0, l.0),
            MSG_LISTED => files.listed(*Box::from_raw(l.0 as *mut Batch)),
            MSG_CHANGED => {
                let current = files.with_tab(|t| t.generation as usize == w.0);
                if current {
                    files.refresh_soon();
                }
            }
            MSG_IMAGE => {
                let image = ImageLoader::receive(l);
                if let Some(view) = &*files.view.borrow() {
                    files.images.borrow_mut().receive(&view.gfx, image);
                }
                files.invalidate();
            }
            #[cfg(debug_assertions)]
            m if m == RegisterWindowMessageW(w!("Velora.Files.State")) => files.log_state(),
            WM_CLOSE => {
                files.save_settings();
                let _ = DestroyWindow(hwnd);
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = RevokeDragDrop(hwnd);
                drop(Rc::from_raw(raw));
                PostQuitMessage(0);
                return default();
            }
            _ => return default(),
        }
        LRESULT(0)
    }
}

impl Files {
    /// Lets automated tests see what the window shows.
    #[cfg(debug_assertions)]
    fn log_state(&self) {
        let tabs = self.tabs.borrow().len();
        let field = self.editing();
        self.with_tab(|t| {
            let selected: Vec<&str> = t.selection().map(|e| e.name.as_str()).collect();
            let shown: Vec<&str> = t.entries.iter().take(12).map(|e| e.name.as_str()).collect();
            log!(
                "STATE title={} tabs={tabs} count={} loading={} scroll={:.0} selected={selected:?} edit={field:?} shown={shown:?} error={:?}",
                t.title, t.entries.len(), t.loading, t.scroll, t.error
            );
        });
    }

    /// Cut files stop looking faded once the clipboard holds something else.
    fn forget_cut(&self) {
        let ours = velora_core::clipboard::is_move();
        if !ours && !self.cut.borrow().is_empty() {
            self.cut.borrow_mut().clear();
            self.invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RectF, gap_in, rect};

    #[test]
    fn folders_are_pinned_between_others() {
        // Home, a line, three pinned folders, another line and what is always there.
        let row = |y: f32| rect(0.0, y, 200.0, 30.0);
        let rows: Vec<(bool, RectF)> = [(false, 0.0), (true, 43.0), (true, 75.0), (true, 107.0), (false, 150.0), (false, 182.0)].map(|(p, y)| (p, row(y))).to_vec();
        let at = |y| gap_in(&rows, y);
        assert_eq!((at(36.0), at(45.0), at(70.0), at(74.0), at(78.0)), (Some(0), Some(0), Some(1), Some(1), Some(1)));
        assert_eq!((at(135.0), at(143.0), at(400.0)), (Some(3), Some(3), Some(3)));
        // Into a folder, and on those that do not move.
        assert_eq!((at(58.0), at(10.0), at(160.0)), (None, None, None));
        // Nothing is pinned.
        let bare = [(false, row(0.0)), (false, row(52.0))];
        assert_eq!((gap_in(&bare, 40.0), gap_in(&bare, 300.0), gap_in(&bare, 60.0)), (Some(0), Some(0), None));
    }

    #[test]
    fn variables_expand_and_lone_percent_signs_survive() {
        unsafe { std::env::set_var("VELORA_TEST", r"C:\x") };
        assert_eq!(super::expand(r"%VELORA_TEST%\a"), r"C:\x\a");
        assert_eq!(super::expand("100% real"), "100% real");
        assert_eq!(super::expand("%NO_SUCH_VARIABLE%"), "%NO_SUCH_VARIABLE%");
    }
}
