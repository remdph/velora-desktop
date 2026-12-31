//! The window: folders, the list of notes and the note that is open, and what happens with the mouse and the keyboard.

use crate::document::{Block, Document, Line, Look as TextLook, Place, Span, Style, Table};
use crate::library::{self, Card, DAY, Library, Moment, now};
use crate::paper::{Ink, MARKS, Paper};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;
use velora_core::anim::Glide;
use velora_core::shortcuts;
use velora_core::config::{self, Config, NotesOptions};
use velora_core::dialog::Question;
use velora_core::field::{Change, Field, Look};
use velora_core::flyout::Flyout;
use velora_core::formula;
use velora_core::gfx::{self, Bitmap, Pixels, RectF, rect};
use velora_core::i18n::{locale, spanish, tr};
use velora_core::shell::{self, images};
use velora_core::ui::{Align, Event, Tips, Ui, height, id, inset, on, width};
use velora_core::wallpapers;
use velora_core::win::{from_wide, key_down};
use velora_core::window::{self, App, Kind, TITLE, View, Window};
use velora_core::{clipboard, log, process};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, LRESULT, SYSTEMTIME, WPARAM};
use windows::Win32::Globalization::{DATE_LONGDATE, DATE_SHORTDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{IDC_HAND, IDC_IBEAM, IDC_SIZENWSE, PostMessageW, WM_APP, WM_DROPFILES};
use windows::core::{HSTRING, PCWSTR, Result, w};

pub const KIND: Kind = Kind {
    class: if cfg!(debug_assertions) { w!("VeloraNotesDev") } else { w!("VeloraNotes") },
    title: "Notes",
    size: (1140.0, 760.0),
    least: (640.0, 420.0),
    own_buttons: true,
};

const MSG_NEWS: u32 = WM_APP + 1;
const TIMER_SAVE: usize = 1;
const TIMER_SEARCH: usize = 2;
const TIMER_TIP: usize = 3;

/// Device-independent pixels.
const SIDE: f32 = 214.0;
const LIST: f32 = 286.0;
const ROW: f32 = 34.0;
const NOTE: f32 = 72.0;
const HEAD: f32 = 26.0;
const MARGIN: f32 = 44.0;
/// Text is easier to read when lines are not too long.
const LONGEST: f32 = 860.0;

/// Which notes are in the list.
#[derive(Clone, Debug, PartialEq)]
enum Shelf {
    All,
    /// Without a name, the first one: notes that are in no other.
    Folder(Option<String>),
    Tag(String),
    Deleted,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Focus {
    Paper,
    List,
    Search,
    /// One of the fields that are open over the note.
    Panel(usize),
    /// The new name of a folder.
    Name,
}

/// Something that is open over the note.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Panel {
    Find,
    Link,
    /// A password for the first time, or the one there is.
    NewPassword,
    Password,
}

#[derive(Clone, Debug)]
enum Entry {
    Heading(String),
    /// Which note, and what of it was looked for.
    Note(String, Option<String>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Export {
    Markdown,
    Html,
    Text,
    Pdf,
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Shelf(Shelf),
    Open(String),
    New,
    NewFolder,
    Sidebar,
    Gallery,
    Sort,
    Formats,
    Check,
    Table,
    Attach,
    Link,
    Lock,
    More,
    Undo,
    Redo,
    /// The mouse on the paper: pressed, taken and let go.
    Press(f32, f32),
    Drag(f32, f32),
    Release(f32, f32),
    Focus(Focus),
    FindNext(bool),
    ReplaceAll,
    ClosePanel,
    AcceptPanel,
    ChooseNote,
    Carry(String),
}

struct Open {
    id: String,
    document: Document,
    /// The version that is on the disk.
    saved: u64,
}

struct Renaming {
    id: String,
    text: Field,
}

struct Carry {
    id: String,
    from: (f32, f32),
    moved: bool,
}

enum News {
    Picture(PathBuf, Option<Pixels>),
}

pub struct Notes {
    library: RefCell<Library>,
    options: RefCell<NotesOptions>,
    shelf: RefCell<Shelf>,
    list: RefCell<Vec<Entry>>,
    open: RefCell<Option<Open>>,
    paper: Paper,
    focus: Cell<Focus>,
    has_keyboard: Cell<bool>,
    sidebar: Cell<bool>,
    search: RefCell<Field>,
    /// What notes say, to look for things in them.
    texts: RefCell<HashMap<String, Vec<u16>>>,
    panel: Cell<Option<Panel>>,
    fields: RefCell<[Field; 3]>,
    trouble: RefCell<String>,
    found: RefCell<Vec<(Place, usize)>>,
    current: Cell<Option<usize>>,
    renaming: RefCell<Option<Renaming>>,
    carry: RefCell<Option<Carry>>,
    actions: RefCell<Vec<Action>>,
    /// How far each part is, and where it goes.
    scroll: [Cell<f32>; 3],
    goal: [Cell<f32>; 3],
    length: [Cell<f32>; 3],
    glides: [Glide; 3],
    /// The paper, where it was drawn: its left, its top without scrolling, and its width.
    sheet: Cell<(f32, f32, f32)>,
    /// The column the cursor wants to be in while it goes up and down.
    column: Cell<Option<f32>>,
    clicks: Cell<(Instant, (f32, f32), u32)>,
    link_pressed: RefCell<Option<String>>,
    resizing: Cell<Option<usize>>,
    pictures: RefCell<HashMap<PathBuf, Option<Bitmap>>>,
    icons: RefCell<HashMap<String, Option<Bitmap>>>,
    /// What can be clicked in the title, where the window is not taken by.
    hot: RefCell<Vec<RectF>>,
    tips: Tips,
    window: Cell<HWND>,
}

const LISTS: usize = 0;
const PAPER: usize = 1;
const FOLDERS: usize = 2;

fn local(moment: Moment) -> SYSTEMTIME {
    let ticks = (moment + 11_644_473_600) * 10_000_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&file, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut here);
    }
    here
}

fn day_of(moment: Moment) -> i32 {
    let t = local(moment);
    velora_core::dates::day(t.wYear as i32, t.wMonth as i32, t.wDay as i32)
}

fn date(t: &SYSTEMTIME, long: bool) -> String {
    let mut text = [0u16; 160];
    unsafe { GetDateFormatEx(&locale(), if long { DATE_LONGDATE } else { DATE_SHORTDATE }, Some(t), None, Some(&mut text), None) };
    from_wide(&text)
}

fn month(t: &SYSTEMTIME) -> String {
    let mut text = [0u16; 80];
    unsafe { GetDateFormatEx(&locale(), ENUM_DATE_FORMATS_FLAGS(0), Some(t), &HSTRING::from("MMMM"), Some(&mut text), None) };
    let text = from_wide(&text);
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

fn hour(t: &SYSTEMTIME) -> String {
    let mut text = [0u16; 40];
    unsafe { GetTimeFormatEx(None, TIME_NOSECONDS, Some(t), None, Some(&mut text)) };
    from_wide(&text)
}

/// The group of the list a day belongs to.
fn group(moment: Moment, today: i32) -> String {
    let day = day_of(moment);
    match today - day {
        ..=0 => tr("Today", "Hoy").into(),
        1 => tr("Yesterday", "Ayer").into(),
        2..=7 => tr("Previous 7 days", "7 días anteriores").into(),
        8..=30 => tr("Previous 30 days", "30 días anteriores").into(),
        _ => {
            let t = local(moment);
            if t.wYear == local(now()).wYear { month(&t) } else { t.wYear.to_string() }
        }
    }
}

fn weight(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{:.0} KB", (bytes as f64 / 1e3).max(1.0)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

fn is_picture(path: &Path) -> bool {
    let end = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    ["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "heic", "ico"].contains(&end.as_str())
}

/// What a sum that has just got its equals sign is worth.
fn sum(line: &str) -> Option<String> {
    let text = line.strip_suffix('=')?.trim_end();
    // From the last thing that cannot be part of a sum.
    let start = text.char_indices().rev().find(|(_, c)| !(c.is_ascii_digit() || " .,+-*/^()%×÷−√²³π".contains(*c))).map_or(0, |(i, c)| i + c.len_utf8());
    // A letter right before it is part of it, and nobody has said what it is worth.
    if text[..start].ends_with(char::is_alphanumeric) && !text[start..].starts_with(' ') {
        return None;
    }
    let text = text[start..].trim();
    let signs = text.trim_start_matches(['-', '−']).chars().any(|c| "+-*/^×÷−√²³%".contains(c));
    if !signs || !text.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    // A comma between three digits separates thousands only when there is a point too.
    let clean = if text.contains('.') { text.replace(',', "") } else { text.to_owned() };
    let Some(formula::Line::Height(tree)) = formula::read(&clean) else { return None };
    let n = tree.at(f64::NAN, &[f64::NAN; 26]);
    if !n.is_finite() {
        return None;
    }
    let n = format!("{:.10}", n);
    let n = if n.contains('.') { n.trim_end_matches('0').trim_end_matches('.') } else { &n };
    let n = if n == "-0" { "0" } else { n };
    Some(if text.contains(',') && !text.contains('.') { n.replace('.', ",") } else { n.to_owned() })
}

impl Notes {
    pub fn new(w: &Rc<Window>) -> Self {
        let options = Config::load().notes;
        let library = Library::open(library::default_place());
        unsafe { DragAcceptFiles(w.hwnd, true) };
        let first = library.cards.is_empty() && library.folders.is_empty();
        let notes = Self {
            library: RefCell::new(library),
            options: RefCell::new(options),
            shelf: RefCell::new(Shelf::All),
            list: RefCell::default(),
            open: RefCell::default(),
            paper: Paper::default(),
            focus: Cell::new(Focus::List),
            has_keyboard: Cell::new(true),
            sidebar: Cell::new(true),
            search: RefCell::default(),
            texts: RefCell::default(),
            panel: Cell::default(),
            fields: RefCell::new([Field::default(), Field::default(), Field::default()]),
            trouble: RefCell::default(),
            found: RefCell::default(),
            current: Cell::default(),
            renaming: RefCell::default(),
            carry: RefCell::default(),
            actions: RefCell::default(),
            scroll: Default::default(),
            goal: Default::default(),
            length: Default::default(),
            glides: Default::default(),
            sheet: Cell::default(),
            column: Cell::default(),
            clicks: Cell::new((Instant::now(), (-100.0, -100.0), 0)),
            link_pressed: RefCell::default(),
            resizing: Cell::default(),
            pictures: RefCell::default(),
            icons: RefCell::default(),
            hot: RefCell::default(),
            tips: Tips::default(),
            window: Cell::new(w.hwnd),
        };
        if first {
            notes.library.borrow_mut().create(None, &welcome());
        }
        notes.refresh();
        let last = notes.list.borrow().iter().find_map(|e| if let Entry::Note(id, _) = e { Some(id.clone()) } else { None });
        if let Some(id) = last {
            notes.show(&id);
        }
        notes
    }

    fn want(&self, action: Action) {
        self.actions.borrow_mut().push(action);
    }

    // The list.

    /// Works out again what is in the list.
    fn refresh(&self) {
        let library = self.library.borrow();
        let options = self.options.borrow();
        let shelf = self.shelf.borrow().clone();
        let words = crate::document::plain(&self.search.borrow().text().trim().encode_utf16().collect::<Vec<_>>());
        let looking = !words.is_empty();
        let mut found: Vec<(&Card, Option<String>)> = Vec::new();
        for card in &library.cards {
            let here = match &shelf {
                Shelf::Deleted => card.deleted.is_some(),
                _ if card.deleted.is_some() => false,
                // Looking for something is looking everywhere.
                _ if looking => true,
                Shelf::All => true,
                Shelf::Folder(folder) => card.folder == *folder,
                Shelf::Tag(tag) => card.tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase()),
            };
            if !here {
                continue;
            }
            let mut piece = None;
            if looking {
                let mut texts = self.texts.borrow_mut();
                let text = texts.entry(card.id.clone()).or_insert_with(|| {
                    let text = if card.locked { card.title.clone() } else { library.load(&card.id).map(|d| d.to_text()).unwrap_or_default() };
                    text.encode_utf16().collect()
                });
                let plain = crate::document::plain(text);
                let Some(at) = plain.windows(words.len()).position(|w| w == words) else { continue };
                // Some of what is around, unless it is in the title, which is seen anyway.
                if at >= card.title.encode_utf16().count() {
                    let from = at.saturating_sub(24);
                    let to = (at + 120).min(text.len());
                    let around = String::from_utf16_lossy(&text[from..to]).replace(['\n', '\t'], " ");
                    piece = Some(format!("{}{around}", if from > 0 { "…" } else { "" }));
                }
            }
            found.push((card, piece));
        }
        let time = |c: &Card| if options.sort == "created" { c.created } else { c.changed };
        if options.sort == "title" {
            found.sort_by_key(|(c, _)| c.title.to_lowercase());
        } else {
            found.sort_by_key(|(c, _)| std::cmp::Reverse(time(c)));
        }
        let mut out = Vec::new();
        let pinned: Vec<_> = found.iter().filter(|(c, _)| c.pinned).collect();
        let note = |(c, p): &(&Card, Option<String>)| Entry::Note(c.id.clone(), p.clone());
        let groups = options.groups && options.sort != "title" && !looking;
        if !pinned.is_empty() {
            out.push(Entry::Heading(tr("Pinned", "Fijadas").into()));
            out.extend(pinned.into_iter().map(note));
            if !groups && found.iter().any(|(c, _)| !c.pinned) {
                out.push(Entry::Heading(tr("Notes", "Notas").into()));
            }
        }
        let today = day_of(now());
        let mut last = String::new();
        for one in found.iter().filter(|(c, _)| !c.pinned) {
            if groups {
                let name = group(time(one.0), today);
                if name != last {
                    out.push(Entry::Heading(name.clone()));
                    last = name;
                }
            }
            out.push(note(one));
        }
        self.list.replace(out);
    }

    /// Writes what has changed in the open note.
    fn save(&self) {
        let mut open = self.open.borrow_mut();
        let Some(open) = open.as_mut().filter(|o| o.document.version != o.saved) else { return };
        self.library.borrow_mut().save(&open.id, &open.document);
        self.texts.borrow_mut().remove(&open.id);
        open.saved = open.document.version;
        self.refresh();
    }

    fn show(&self, id: &str) {
        if self.open.borrow().as_ref().is_some_and(|o| o.id == id) {
            return;
        }
        self.leave();
        self.panel.set(None);
        self.found.borrow_mut().clear();
        let loaded = self.library.borrow().load(id);
        let locked = loaded.is_none();
        self.open.replace(Some(Open { id: id.to_owned(), document: loaded.unwrap_or_default(), saved: 0 }));
        if locked && self.library.borrow().find(id).is_some_and(|c| c.locked) {
            self.open_panel(Panel::Password);
        }
        for cell in [&self.scroll[PAPER], &self.goal[PAPER]] {
            cell.set(0.0);
        }
        self.column.set(None);
    }

    /// The open note is written, or forgotten if there is nothing in it.
    fn leave(&self) {
        self.save();
        let last = self.open.take();
        if let Some(open) = last
            && self.library.borrow_mut().forget_empty(&open.id)
        {
            self.refresh();
        }
    }

    fn create(&self, w: &Window) {
        let folder = match &*self.shelf.borrow() {
            Shelf::Folder(folder) => folder.clone(),
            _ => None,
        };
        self.leave();
        let mut document = Document::default();
        if let Shelf::Tag(tag) = &*self.shelf.borrow() {
            // For it to be among those that are seen.
            document = Document::from_text(&format!("\n#{tag}"), false);
        }
        if *self.shelf.borrow() == Shelf::Deleted {
            self.shelf.replace(Shelf::All);
        }
        self.search.borrow_mut().clear();
        let id = self.library.borrow_mut().create(folder, &document);
        self.refresh();
        self.show(&id);
        self.focus.set(Focus::Paper);
        self.goal[LISTS].set(0.0);
        w.light();
    }

    fn open_panel(&self, panel: Panel) {
        self.panel.set(Some(panel));
        self.trouble.borrow_mut().clear();
        let hidden = matches!(panel, Panel::NewPassword | Panel::Password);
        let mut fields = self.fields.borrow_mut();
        for (i, field) in fields.iter_mut().enumerate() {
            field.clear();
            field.secret = hidden && i < 2;
        }
        self.focus.set(Focus::Panel(0));
        if panel == Panel::Find
            && let Some(open) = &*self.open.borrow()
        {
            // What is chosen is what is looked for.
            let (a, b) = open.document.span.ends();
            if a != b && (a.block, a.cell) == (b.block, b.cell)
                && let Some(line) = open.document.line(a)
            {
                fields[0].set(&String::from_utf16_lossy(&line.units()[a.at..b.at]));
                fields[0].select_all();
            }
        }
    }

    fn is_locked_out(&self) -> bool {
        self.panel.get() == Some(Panel::Password)
    }

    // What is asked for.

    fn edit<R>(&self, w: &Window, change: impl FnOnce(&mut Document) -> R) {
        if self.is_locked_out() || *self.shelf.borrow() == Shelf::Deleted {
            return;
        }
        if let Some(open) = self.open.borrow_mut().as_mut() {
            change(&mut open.document);
        }
        self.after_edit(w);
    }

    fn after_edit(&self, w: &Window) {
        self.column.set(None);
        w.set_timer(TIMER_SAVE, 800);
        if self.panel.get() == Some(Panel::Find) {
            self.look_for(false);
        }
        self.keep_seen(w);
        w.light();
    }

    /// The cursor is always in sight.
    fn keep_seen(&self, w: &Window) {
        let view = w.view();
        let (Some(view), Some(open)) = (view.as_ref(), &*self.open.borrow()) else { return };
        let (_, _, wide) = self.sheet.get();
        if wide <= 0.0 {
            return;
        }
        let long = self.paper.arrange(&view.gfx, &open.document, wide);
        self.length[PAPER].set(long + PAPER_AIR * view.scale);
        let r = self.paper.caret(&view.gfx, &open.document, open.document.span.head);
        let s = view.scale;
        let (top, room) = (self.goal[PAPER].get(), self.paper_height(w));
        let head = PAPER_TOP * s;
        if r.top + head < top + 8.0 * s {
            self.goal[PAPER].set((r.top + head - 30.0 * s).max(0.0));
        } else if r.bottom + head > top + room - 24.0 * s {
            self.goal[PAPER].set(r.bottom + head - room + 40.0 * s);
        }
        w.wake();
    }

    fn paper_height(&self, w: &Window) -> f32 {
        w.client().1 - TITLE * w.scale() - if matches!(self.panel.get(), Some(Panel::Find | Panel::Link)) { 48.0 * w.scale() } else { 0.0 }
    }

    fn style(&self, w: &Window, style: Style) {
        self.edit(w, |d| d.set_style(style));
        self.focus.set(Focus::Paper);
    }

    fn formats(&self, w: &Rc<Window>, at: (f32, f32)) {
        let mut menu = Flyout::new();
        self.format_menu(&mut menu);
        if let Some(chosen) = w.show_menu(&menu, at) {
            self.do_format(w, chosen);
        }
    }

    fn format_menu(&self, menu: &mut Flyout) {
        let (style, look) = match &*self.open.borrow() {
            Some(open) => (open.document.style_here(), open.document.look_here()),
            None => return,
        };
        for (i, (kind, en, es, hint)) in STYLES.iter().enumerate() {
            let same = std::mem::discriminant(kind) == std::mem::discriminant(&style);
            menu.item(STYLE_FIRST + i as u32, if same { '\u{E73E}' } else { ' ' }, tr(en, es)).hint(&shortcuts::now("notes", hint));
            if i == 4 || i == 8 {
                menu.separator();
            }
        }
        menu.separator();
        for (i, (glyph, en, es, hint, on)) in [
            ('\u{E8DD}', "Bold", "Negrita", "Ctrl+B", look.bold),
            ('\u{E8DB}', "Italic", "Cursiva", "Ctrl+I", look.italic),
            ('\u{E8DC}', "Underline", "Subrayado", "Ctrl+U", look.underline),
            ('\u{EDE0}', "Strikethrough", "Tachado", "Ctrl+Shift+X", look.strike),
        ]
        .into_iter()
        .enumerate()
        {
            menu.item(LOOKS + i as u32, if on { '\u{E73E}' } else { glyph }, tr(en, es)).hint(&shortcuts::now("notes", hint));
        }
        let mut marks = Flyout::new();
        let names = [("Yellow", "Amarillo"), ("Pink", "Rosa"), ("Orange", "Naranja"), ("Mint", "Menta"), ("Blue", "Azul")];
        for (i, (en, es)) in names.into_iter().enumerate().take(MARKS.len()) {
            marks.item(COLORS + i as u32 + 1, if look.mark == i as u8 + 1 { '\u{E73E}' } else { ' ' }, tr(en, es));
        }
        marks.separator().item(COLORS, '\u{E711}', tr("None", "Ninguno"));
        menu.submenu('\u{E7E6}', tr("Highlight", "Resaltar"), marks);
    }

    fn do_format(&self, w: &Window, chosen: u32) {
        match chosen {
            COLORS..LOOKS => self.edit(w, |d| {
                let mark = (chosen - COLORS) as u8;
                d.set_look(|l| l.mark = mark);
            }),
            LOOKS..NOTES => self.look(w, chosen - LOOKS),
            n => {
                if let Some((style, ..)) = n.checked_sub(STYLE_FIRST).and_then(|n| STYLES.get(n as usize)) {
                    self.style(w, *style);
                }
            }
        }
        self.focus.set(Focus::Paper);
    }

    fn look(&self, w: &Window, which: u32) {
        self.edit(w, |d| {
            let has = move |l: &TextLook| [l.bold, l.italic, l.underline, l.strike][which as usize];
            let on = !d.all_look(has);
            d.set_look(|l| *[&mut l.bold, &mut l.italic, &mut l.underline, &mut l.strike][which as usize] = on);
        });
    }

    /// The first notes, to choose one.
    fn choose_note(&self, w: &Rc<Window>, at: (f32, f32)) -> Option<(String, String)> {
        let own = self.open.borrow().as_ref().map(|o| o.id.clone());
        let mut all: Vec<Card> = self.library.borrow().cards.iter().filter(|c| c.deleted.is_none() && Some(&c.id) != own.as_ref() && !c.title.is_empty()).cloned().collect();
        all.sort_by_key(|c| std::cmp::Reverse(c.changed));
        all.truncate(14);
        if all.is_empty() {
            return None;
        }
        let mut menu = Flyout::new();
        menu.heading(tr("Link to a note", "Enlazar con una nota"));
        for (i, card) in all.iter().enumerate() {
            menu.item(i as u32 + 1, '\u{E70B}', &card.title.chars().take(48).collect::<String>());
        }
        let card = &all[w.show_menu(&menu, at)? as usize - 1];
        Some((format!("note:{}", card.id), card.title.clone()))
    }

    fn follow_link(&self, w: &Rc<Window>, address: &str) {
        if let Some(id) = address.strip_prefix("note:") {
            let there = self.library.borrow().find(id).is_some_and(|c| c.deleted.is_none());
            if there {
                self.show(id);
                w.invalidate();
            } else {
                w.ask(&Question {
                    glyph: '\u{E70B}',
                    title: tr("That note is not there any more", "Esa nota ya no está"),
                    text: tr("It may be among those recently deleted.", "Puede que esté entre las eliminadas recientemente."),
                    accept: tr("Accept", "Aceptar"),
                    danger: false,
                });
            }
            return;
        }
        // Only what a browser or the mail opens: a note may come from somebody else.
        let lower = address.to_lowercase();
        if ["http://", "https://", "mailto:"].iter().any(|p| lower.starts_with(p)) {
            process::open(None, address, "");
        }
    }

    // Files.

    fn bring_files(&self, w: &Rc<Window>, files: &[PathBuf]) {
        let Some(id) = self.open.borrow().as_ref().map(|o| o.id.clone()) else { return };
        let locked = self.library.borrow().find(&id).is_some_and(|c| c.locked);
        if locked {
            self.say_no_files(w);
            return;
        }
        for path in files.iter().filter(|p| p.is_file()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            const MOST: u64 = 500 << 20;
            if std::fs::metadata(path).is_ok_and(|m| m.len() > MOST) {
                continue;
            }
            let Ok(data) = std::fs::read(path) else { continue };
            self.attach(w, &id, &name, &data, is_picture(path));
        }
    }

    fn say_no_files(&self, w: &Rc<Window>) {
        w.ask(&Question {
            glyph: '\u{E72E}',
            title: tr("Locked notes only have text", "Las notas bloqueadas solo llevan texto"),
            text: tr("Pictures and files would be left where anybody can open them.", "Las imágenes y los archivos quedarían donde cualquiera puede abrirlos."),
            accept: tr("Accept", "Aceptar"),
            danger: false,
        });
    }

    fn attach(&self, w: &Rc<Window>, id: &str, name: &str, data: &[u8], picture: bool) {
        let size = picture.then(|| gfx::wic_factory().and_then(|wic| gfx::pixels_from_memory(&wic, data)).ok().map(|p| (p.width, p.height))).flatten();
        let Some(file) = self.library.borrow().bring(id, name, data) else { return };
        self.edit(w, |d| {
            d.insert_block(match size {
                Some(size) => Block::Picture(file, size, 1.0),
                None => Block::File(file),
            })
        });
    }

    fn paste(&self, w: &Rc<Window>, plain: bool) {
        let own = clipboard::format(OWN);
        if !plain {
            if let Some(data) = clipboard::read(w.hwnd, own)
                && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&data[..data.iter().position(|b| *b == 0).unwrap_or(data.len())])
            {
                let part = Document::from_json(&v);
                // Pictures come from the note they were copied in.
                let from = v["note"].as_str().unwrap_or_default().to_owned();
                let here = self.open.borrow().as_ref().map(|o| o.id.clone()).unwrap_or_default();
                let mut ready = part.files().is_empty() || from == here;
                if !ready {
                    let library = self.library.borrow();
                    let to = library.files(&here);
                    let _ = std::fs::create_dir_all(&to);
                    ready = part.files().iter().filter(|f| library::is_file(f)).all(|f| to.join(f).exists() || std::fs::copy(library.files(&from).join(f), to.join(f)).is_ok());
                }
                if ready {
                    return self.edit(w, |d| d.insert_part(&part));
                }
            }
            if let Some(files) = dropped(w.hwnd) {
                return self.bring_files(w, &files);
            }
            if clipboard::text(w.hwnd).is_none()
                && let Some(picture) = clipboard::picture(w.hwnd)
            {
                let Some(id) = self.open.borrow().as_ref().map(|o| o.id.clone()) else { return };
                if self.library.borrow().find(&id).is_some_and(|c| c.locked) {
                    return self.say_no_files(w);
                }
                // As a PNG, whatever it was.
                let png = gfx::wic_factory().and_then(|wic| gfx::png(&wic, &gfx::pixels_from_memory(&wic, &picture)?));
                if let Ok(png) = png {
                    self.attach(w, &id, "picture.png", &png, true);
                }
                return;
            }
        }
        let Some(text) = clipboard::text(w.hwnd) else { return };
        // An address over a text makes a link of it.
        let address = text.trim();
        let is_address = !plain && !address.contains(char::is_whitespace) && (address.starts_with("https://") || address.starts_with("http://"));
        self.edit(w, |d| {
            if is_address && !d.span.is_empty() { d.set_link(address, "") } else { d.write(&text) }
        });
    }

    fn copy(&self, w: &Window) -> bool {
        let open = self.open.borrow();
        let Some(open) = open.as_ref().filter(|o| !o.document.span.is_empty()) else { return false };
        let part = open.document.chosen_part();
        let mut own = part.to_json();
        own["note"] = open.id.as_str().into();
        let wide = |t: &str| t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let folder = self.library.borrow().files(&open.id);
        let html = part.to_html(|f| format!("file:///{}", folder.join(f).display().to_string().replace('\\', "/")));
        let all = [
            (clipboard::format(OWN), format!("{own}\0").into_bytes()),
            (clipboard::format("HTML Format"), clip_html(&html)),
            (windows::Win32::System::Ole::CF_UNICODETEXT.0 as u32, wide(&part.to_text().replace('\n', "\r\n"))),
        ];
        clipboard::set(w.hwnd, &all).is_ok()
    }

    fn export(&self, w: &Rc<Window>, id: &str, what: Export) {
        self.save();
        let library = self.library.borrow();
        let (Some(card), Some(document)) = (library.find(id).cloned(), library.load(id)) else { return };
        let files = library.files(id);
        drop(library);
        let clean: String = card.title.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).take(80).collect();
        let name = if clean.trim().is_empty() { tr("Note", "Nota").to_owned() } else { clean.trim().to_owned() };
        let (kind, ends) = match what {
            Export::Markdown => ("Markdown", "md"),
            Export::Html => (tr("Web page", "Página web"), "html"),
            Export::Text => (tr("Text", "Texto"), "txt"),
            Export::Pdf => ("PDF", "pdf"),
        };
        let Some(to) = shell::choose_name(w.hwnd, &name, kind, ends) else { return };
        // Pictures go in a folder beside it.
        let beside = format!("{} files", to.file_stem().unwrap_or_default().to_string_lossy());
        let bring = |document: &Document| {
            let folder = to.with_file_name(&beside);
            for file in document.files().iter().filter(|f| library::is_file(f)) {
                let _ = std::fs::create_dir_all(&folder);
                let _ = std::fs::copy(files.join(file), folder.join(file));
            }
        };
        let result = match what {
            Export::Text => std::fs::write(&to, document.to_text()),
            Export::Markdown => {
                bring(&document);
                std::fs::write(&to, document.to_markdown(&format!("{}/", beside.replace(' ', "%20"))))
            }
            Export::Html => {
                bring(&document);
                std::fs::write(&to, page(&name, &document.to_html(|f| format!("{beside}/{f}"))))
            }
            Export::Pdf => make_pdf(&name, &document.to_html(|f| format!("file:///{}", files.join(f).display().to_string().replace('\\', "/"))), &to),
        };
        match result {
            Ok(()) => drop(process::reveal(&to.to_string_lossy())),
            Err(e) => {
                log!("export: {e}");
                w.ask(&Question { glyph: '\u{E7BA}', title: tr("It could not be exported", "No se pudo exportar"), text: &e.to_string(), accept: tr("Accept", "Aceptar"), danger: false });
            }
        }
    }

    // Menus.

    fn note_menu(&self, w: &Rc<Window>, id: &str, at: (f32, f32)) {
        const PIN: u32 = 1;
        const DUPLICATE: u32 = 2;
        const LOCK: u32 = 3;
        const DELETE: u32 = 4;
        const RESTORE: u32 = 5;
        const DESTROY: u32 = 6;
        const EXPORT: u32 = 10;
        const MOVE: u32 = 100;
        self.save();
        let Some(card) = self.library.borrow().find(id).cloned() else { return };
        let folders: Vec<(Option<String>, String)> = {
            let library = self.library.borrow();
            let first = (None, tr("Notes", "Notas").to_owned());
            [first].into_iter().chain(library.tree().into_iter().map(|(f, deep)| (Some(f.id.clone()), format!("{}{}", "    ".repeat(deep), f.name)))).collect()
        };
        let mut menu = Flyout::new();
        if card.deleted.is_some() {
            menu.item(RESTORE, '\u{E72C}', tr("Recover", "Recuperar")).separator().item(DESTROY, '\u{E74D}', tr("Delete for ever", "Eliminar para siempre"));
        } else {
            menu.item(PIN, if card.pinned { '\u{E77A}' } else { '\u{E840}' }, if card.pinned { tr("Unpin", "Dejar de fijar") } else { tr("Pin", "Fijar") });
            let mut places = Flyout::new();
            for (i, (folder, name)) in folders.iter().enumerate() {
                places.item(MOVE + i as u32, if *folder == card.folder { '\u{E73E}' } else { '\u{E8B7}' }, name);
            }
            menu.submenu('\u{E8DE}', tr("Move to", "Mover a"), places)
                .item(DUPLICATE, '\u{E8C8}', tr("Duplicate", "Duplicar"))
                .item(LOCK, if card.locked { '\u{E785}' } else { '\u{E72E}' }, if card.locked { tr("Take the lock out", "Quitar el bloqueo") } else { tr("Lock with a password", "Bloquear con contraseña") });
            let mut out = Flyout::new();
            for (i, name) in ["PDF", "Markdown", tr("Web page", "Página web"), tr("Text", "Texto")].into_iter().enumerate() {
                out.item(EXPORT + i as u32, ' ', name);
            }
            menu.submenu('\u{EDE1}', tr("Export as", "Exportar como"), out).separator().item(DELETE, '\u{E74D}', tr("Delete", "Eliminar")).hint(&shortcuts::now("notes", "Del"));
        }
        let Some(chosen) = w.show_menu(&menu, at) else { return };
        match chosen {
            PIN => self.library.borrow_mut().change(id, |c| c.pinned = !c.pinned),
            DUPLICATE => {
                let new = self.library.borrow_mut().duplicate(id);
                self.refresh();
                if let Some(new) = new {
                    self.show(&new);
                }
            }
            LOCK => {
                self.show(id);
                self.lock(w);
            }
            DELETE => self.delete(w, id),
            RESTORE => self.library.borrow_mut().change(id, |c| c.deleted = None),
            DESTROY => self.destroy(w, id),
            EXPORT..MOVE => self.export(w, id, [Export::Pdf, Export::Markdown, Export::Html, Export::Text][(chosen - EXPORT) as usize]),
            n => {
                if let Some((folder, _)) = folders.get((n - MOVE) as usize) {
                    self.library.borrow_mut().change(id, |c| c.folder = folder.clone());
                }
            }
        }
        self.refresh();
        w.invalidate();
    }

    fn delete(&self, w: &Rc<Window>, id: &str) {
        self.save();
        if self.library.borrow().find(id).is_some_and(|c| c.deleted.is_some()) {
            return self.destroy(w, id);
        }
        let next = self.neighbour(id);
        self.library.borrow_mut().delete(id);
        self.after_gone(id, next);
        w.invalidate();
    }

    fn destroy(&self, w: &Rc<Window>, id: &str) {
        let yes = w.ask(&Question {
            glyph: '\u{E74D}',
            title: tr("Delete this note for ever?", "¿Eliminar esta nota para siempre?"),
            text: tr("It cannot be recovered afterwards.", "Después no se podrá recuperar."),
            accept: tr("Delete", "Eliminar"),
            danger: true,
        });
        if yes {
            let next = self.neighbour(id);
            self.library.borrow_mut().destroy(id);
            self.after_gone(id, next);
        }
    }

    fn after_gone(&self, id: &str, next: Option<String>) {
        if self.open.borrow().as_ref().is_some_and(|o| o.id == id) {
            // Without writing it: it is not here any more.
            self.open.replace(None);
            self.panel.set(None);
        }
        self.texts.borrow_mut().remove(id);
        self.refresh();
        if self.open.borrow().is_none()
            && let Some(next) = next
        {
            self.show(&next);
        }
    }

    /// The note that takes the place of another in the list.
    fn neighbour(&self, id: &str) -> Option<String> {
        let list = self.list.borrow();
        let notes: Vec<&String> = list.iter().filter_map(|e| if let Entry::Note(id, _) = e { Some(id) } else { None }).collect();
        let at = notes.iter().position(|n| *n == id)?;
        notes.get(at + 1).or(at.checked_sub(1).and_then(|i| notes.get(i))).map(|n| (*n).clone())
    }

    fn folder_menu(&self, w: &Rc<Window>, id: &str, at: (f32, f32)) {
        const RENAME: u32 = 1;
        const INSIDE: u32 = 2;
        const DELETE: u32 = 3;
        const OUT: u32 = 4;
        let Some(folder) = self.library.borrow().folders.iter().find(|f| f.id == id).cloned() else { return };
        let mut menu = Flyout::new();
        menu.item(RENAME, '\u{E8AC}', tr("Rename", "Cambiar nombre")).item(INSIDE, '\u{E8F4}', tr("New folder inside", "Nueva carpeta dentro"));
        if folder.parent.is_some() {
            menu.item(OUT, '\u{E74A}', tr("Take it out", "Sacarla"));
        }
        menu.separator().item(DELETE, '\u{E74D}', tr("Delete", "Eliminar"));
        match w.show_menu(&menu, at) {
            Some(RENAME) => self.rename(w, id),
            Some(INSIDE) => {
                let new = self.library.borrow_mut().add_folder(tr("New folder", "Carpeta nueva"), Some(id.to_owned()));
                self.rename(w, &new);
            }
            Some(OUT) => self.library.borrow_mut().move_folder(id, None),
            Some(DELETE) => {
                let count = self.library.borrow().cards.iter().filter(|c| c.folder.as_deref() == Some(id) && c.deleted.is_none()).count();
                let title = if spanish() { format!("¿Eliminar la carpeta «{}»?", folder.name) } else { format!("Delete the folder “{}”?", folder.name) };
                let yes = count == 0
                    || w.ask(&Question {
                        glyph: '\u{E74D}',
                        title: &title,
                        text: tr("Its notes go with those recently deleted, where they stay for 30 days.", "Sus notas pasan a las eliminadas recientemente, donde se quedan 30 días."),
                        accept: tr("Delete", "Eliminar"),
                        danger: true,
                    });
                if yes {
                    self.leave();
                    self.library.borrow_mut().remove_folder(id);
                    self.shelf.replace(Shelf::All);
                    self.refresh();
                }
            }
            _ => {}
        }
        w.invalidate();
    }

    fn rename(&self, w: &Window, id: &str) {
        let name = self.library.borrow().folders.iter().find(|f| f.id == id).map(|f| f.name.clone()).unwrap_or_default();
        let mut text = Field::default();
        text.set(&name);
        text.select_all();
        self.renaming.replace(Some(Renaming { id: id.to_owned(), text }));
        self.focus.set(Focus::Name);
        w.light();
    }

    fn end_rename(&self, accept: bool) {
        if let Some(done) = self.renaming.take()
            && accept
        {
            let name = done.text.text().trim().to_owned();
            if !name.is_empty() {
                self.library.borrow_mut().rename_folder(&done.id, &name);
            }
        }
        if self.focus.get() == Focus::Name {
            self.focus.set(Focus::List);
        }
    }

    fn lock(&self, w: &Rc<Window>) {
        let Some((id, locked)) = self.open.borrow().as_ref().and_then(|o| Some((o.id.clone(), self.library.borrow().find(&o.id)?.locked))) else { return };
        self.save();
        if locked {
            if self.library.borrow().is_open() {
                // Close again all of them, or this one for good.
                const CLOSE: u32 = 1;
                const FREE: u32 = 2;
                let mut menu = Flyout::new();
                menu.item(CLOSE, '\u{E72E}', tr("Close the locked notes", "Cerrar las notas bloqueadas")).item(FREE, '\u{E785}', tr("Take the lock out of this one", "Quitar el bloqueo de esta"));
                match w.show_menu(&menu, w.pointer.get()) {
                    Some(CLOSE) => {
                        self.library.borrow_mut().close();
                        self.open.replace(None);
                        self.show(&id);
                    }
                    Some(FREE) => drop(self.library.borrow_mut().set_locked(&id, false)),
                    _ => {}
                }
                self.refresh();
            } else {
                self.open_panel(Panel::Password);
            }
            return;
        }
        if self.open.borrow().as_ref().is_some_and(|o| !o.document.files().is_empty()) {
            return self.say_no_files(w);
        }
        let (has, is_open) = (self.library.borrow().has_password(), self.library.borrow().is_open());
        if is_open {
            self.library.borrow_mut().set_locked(&id, true);
            self.refresh();
        } else {
            self.open_panel(if has { Panel::Password } else { Panel::NewPassword });
        }
        w.light();
    }

    fn accept_panel(&self, w: &Rc<Window>) {
        let words = |i: usize| self.fields.borrow()[i].text().to_owned();
        match self.panel.get() {
            Some(Panel::Find) => self.find_next(w, true),
            Some(Panel::Link) => {
                let address = words(0).trim().to_owned();
                let known = ["http://", "https://", "mailto:", "note:"].iter().any(|p| address.to_lowercase().starts_with(p));
                let whole = if address.is_empty() || known { address.clone() } else if address.contains('@') { format!("mailto:{address}") } else { format!("https://{address}") };
                self.panel.set(None);
                self.focus.set(Focus::Paper);
                self.edit(w, |d| d.set_link(&whole, &address));
            }
            Some(Panel::Password) => {
                let good = self.library.borrow_mut().unlock(&words(0));
                if !good {
                    self.trouble.replace(tr("That is not the password.", "Esa no es la contraseña.").into());
                    self.fields.borrow_mut()[0].select_all();
                    return;
                }
                self.panel.set(None);
                let id = self.open.borrow().as_ref().map(|o| o.id.clone());
                if let Some(id) = id {
                    let locked = self.library.borrow().find(&id).is_some_and(|c| c.locked);
                    if locked {
                        self.open.replace(None);
                        self.show(&id);
                    } else {
                        // It was asked for to lock this one.
                        self.library.borrow_mut().set_locked(&id, true);
                    }
                }
                self.focus.set(Focus::Paper);
                self.refresh();
            }
            Some(Panel::NewPassword) => {
                let (one, two) = (words(0), words(1));
                let trouble = if one.chars().count() < 4 {
                    tr("It needs at least four characters.", "Necesita al menos cuatro caracteres.")
                } else if one != two {
                    tr("They are not the same.", "No son iguales.")
                } else {
                    ""
                };
                if !trouble.is_empty() {
                    self.trouble.replace(trouble.into());
                    return;
                }
                let made = self.library.borrow_mut().set_password(&one, words(2).trim());
                let id = self.open.borrow().as_ref().map(|o| o.id.clone());
                if let Some(id) = id.filter(|_| made) {
                    self.library.borrow_mut().set_locked(&id, true);
                }
                self.panel.set(None);
                self.focus.set(Focus::Paper);
                self.refresh();
            }
            None => {}
        }
        w.light();
    }

    fn look_for(&self, go: bool) {
        let words = self.fields.borrow()[0].text().to_owned();
        let open = self.open.borrow();
        let Some(open) = open.as_ref() else { return };
        let found = open.document.find(&words);
        let head = open.document.span.ends().0;
        let near = found.iter().position(|(p, _)| *p >= head).or((!found.is_empty()).then_some(0));
        self.current.set(if go { near } else { near.filter(|_| self.current.get().is_some()) });
        self.found.replace(found);
    }

    fn find_next(&self, w: &Window, forward: bool) {
        let found = self.found.borrow();
        if found.is_empty() {
            return;
        }
        let count = found.len();
        let next = match self.current.get() {
            Some(i) if forward => (i + 1) % count,
            Some(i) => (i + count - 1) % count,
            None => 0,
        };
        self.current.set(Some(next));
        let (p, long) = found[next];
        drop(found);
        if let Some(open) = self.open.borrow_mut().as_mut() {
            open.document.span = Span { anchor: p, head: Place { at: p.at + long, ..p } };
        }
        self.keep_seen(w);
    }

    // The mouse on the paper.

    fn paper_point(&self, x: f32, y: f32) -> (f32, f32) {
        let (left, top, _) = self.sheet.get();
        (x - left, y - top + self.scroll[PAPER].get())
    }

    fn press(&self, w: &Rc<Window>, x: f32, y: f32) {
        self.focus.set(Focus::Paper);
        self.end_rename(true);
        let (px, py) = self.paper_point(x, y);
        let deleted = *self.shelf.borrow() == Shelf::Deleted;
        let view = w.view();
        let mut open = self.open.borrow_mut();
        let (Some(view), Some(open)) = (view.as_ref(), open.as_mut()) else { return };
        let document = &mut open.document;
        self.column.set(None);
        if !deleted && let Some(block) = self.paper.check_at(document, px, py) {
            document.check(block);
            w.set_timer(TIMER_SAVE, 800);
            return;
        }
        if !deleted && let Some(block) = self.paper.grip_at(document, px, py) {
            document.resize_picture(block, current_size(document, block), true);
            self.resizing.set(Some(block));
            return;
        }
        // Several clicks in the same place take more and more.
        let (when, at, count) = self.clicks.get();
        let again = when.elapsed().as_millis() < unsafe { GetDoubleClickTime() } as u128 && (x - at.0).hypot(y - at.1) < 6.0 * view.scale;
        let count = if again { count + 1 } else { 1 };
        self.clicks.set((Instant::now(), (x, y), count));
        if let Some(block) = self.paper.object_at(document, px, py) {
            document.span = Span { anchor: Place::new(block, 0), head: Place::new(block, 1) };
            if count == 2 {
                let file = document.blocks().get(block).and_then(|b| match &**b {
                    Block::Picture(f, ..) | Block::File(f) => Some(f.clone()),
                    _ => None,
                });
                if let Some(file) = file.filter(|f| library::is_file(f)) {
                    process::open(None, &self.library.borrow().files(&open.id).join(file).to_string_lossy(), "");
                }
            }
            return;
        }
        let link = self.paper.is_over_text(&view.gfx, document, px, py).and_then(|p| document.link_at(p)).map(|l| l.1);
        self.link_pressed.replace(link.filter(|_| count == 1 && !key_down(VK_SHIFT.0)));
        let p = self.paper.hit(&view.gfx, document, px, py);
        match count {
            1 => document.go(p, key_down(VK_SHIFT.0)),
            2 => {
                if let Some(line) = document.line(p) {
                    let word = line.word_at(p.at);
                    document.span = Span { anchor: Place { at: word.start, ..p }, head: Place { at: word.end, ..p } };
                }
            }
            _ => {
                let long = document.line(p).map_or(0, Line::len);
                document.span = Span { anchor: Place { at: 0, ..p }, head: Place { at: long, ..p } };
            }
        }
    }

    fn drag(&self, w: &Rc<Window>, x: f32, y: f32) {
        let (px, py) = self.paper_point(x, y);
        let view = w.view();
        let mut open = self.open.borrow_mut();
        let (Some(view), Some(open)) = (view.as_ref(), open.as_mut()) else { return };
        if let Some(block) = self.resizing.get() {
            let (_, _, wide) = self.sheet.get();
            open.document.resize_picture(block, px / wide.max(1.0), false);
            w.set_timer(TIMER_SAVE, 800);
            return;
        }
        let (_, at, count) = self.clicks.get();
        if (x - at.0).hypot(y - at.1) > 5.0 * view.scale {
            self.link_pressed.replace(None);
        } else {
            return;
        }
        if count > 1 {
            return;
        }
        let p = self.paper.hit(&view.gfx, &open.document, px, py);
        open.document.go(p, true);
        // Beyond the edges the paper moves.
        let (top, bottom) = (TITLE * view.scale, w.client().1);
        let step = if y < top { y - top } else if y > bottom { y - bottom } else { 0.0 };
        if step != 0.0 {
            self.goal[PAPER].set((self.goal[PAPER].get() + step).max(0.0));
            w.clock.wake();
        }
    }

    fn paper_menu(&self, w: &Rc<Window>, at: (f32, f32)) {
        const CUT: u32 = 1;
        const COPY: u32 = 2;
        const PASTE: u32 = 3;
        const PLAIN: u32 = 4;
        const ALL: u32 = 5;
        const LINK: u32 = 6;
        const OPEN_LINK: u32 = 7;
        const NO_LINK: u32 = 8;
        const COPY_LINK: u32 = 9;
        const SORT: u32 = 10;
        const OPEN_FILE: u32 = 11;
        const SHOW_FILE: u32 = 12;
        const SAVE_FILE: u32 = 13;
        const SIZES: u32 = 20;
        const TABLE: u32 = 30;
        let (px, py) = self.paper_point(at.0, at.1);
        let mut menu = Flyout::new();
        let (mut link, mut file) = (None, None);
        {
            let view = w.view();
            let mut open = self.open.borrow_mut();
            let (Some(view), Some(open)) = (view.as_ref(), open.as_mut()) else { return };
            let document = &mut open.document;
            if let Some(block) = self.paper.object_at(document, px, py) {
                document.span = Span { anchor: Place::new(block, 0), head: Place::new(block, 1) };
                file = match &*document.blocks()[block] {
                    Block::Picture(f, ..) => Some((f.clone(), Some(block))),
                    Block::File(f) => Some((f.clone(), None)),
                    _ => None,
                };
            } else {
                let p = self.paper.hit(&view.gfx, document, px, py);
                let (a, b) = document.span.ends();
                // Inside what is chosen, the menu is for all of it.
                if document.span.is_empty() || p < a || p > b {
                    document.go(p, false);
                }
                link = document.link_at(p).map(|l| l.1);
            }
        }
        let (chosen, table, checks) = {
            let open = self.open.borrow();
            let Some(open) = open.as_ref() else { return };
            let d = &open.document;
            (!d.span.is_empty(), d.table(d.span.head).is_some(), matches!(d.style_here(), Style::Check(_)))
        };
        if link.is_some() {
            menu.item(OPEN_LINK, '\u{E8A7}', tr("Open the link", "Abrir el enlace")).item(COPY_LINK, '\u{E8C8}', tr("Copy the link", "Copiar el enlace")).item(NO_LINK, '\u{E711}', tr("Take the link out", "Quitar el enlace")).separator();
        }
        if let Some((_, picture)) = &file {
            menu.item(OPEN_FILE, '\u{E8A7}', tr("Open", "Abrir")).item(SHOW_FILE, '\u{E8B7}', tr("Show in its folder", "Mostrar en su carpeta")).item(SAVE_FILE, '\u{E74E}', tr("Save as…", "Guardar como…"));
            if picture.is_some() {
                let mut sizes = Flyout::new();
                for (i, name) in [tr("Small", "Pequeña"), tr("Medium", "Mediana"), tr("Large", "Grande")].into_iter().enumerate() {
                    sizes.item(SIZES + i as u32, ' ', name);
                }
                menu.submenu('\u{E740}', tr("Size", "Tamaño"), sizes);
            }
            menu.separator();
        }
        menu.item(CUT, '\u{E8C6}', tr("Cut", "Cortar"))
            .hint(&shortcuts::now("notes", "Ctrl+X"))
            .when(chosen)
            .item(COPY, '\u{E8C8}', tr("Copy", "Copiar"))
            .hint(&shortcuts::now("notes", "Ctrl+C"))
            .when(chosen)
            .item(PASTE, '\u{E77F}', tr("Paste", "Pegar"))
            .hint(&shortcuts::now("notes", "Ctrl+V"))
            .item(PLAIN, ' ', tr("Paste without format", "Pegar sin formato"))
            .hint(&shortcuts::now("notes", "Ctrl+Shift+V"))
            .separator();
        if table {
            let mut cells = Flyout::new();
            for (i, name) in [
                tr("Row above", "Fila encima"), tr("Row below", "Fila debajo"), tr("Column at the left", "Columna a la izquierda"), tr("Column at the right", "Columna a la derecha"),
                tr("Delete the row", "Eliminar la fila"), tr("Delete the column", "Eliminar la columna"), tr("Turn into text", "Convertir en texto"),
            ]
            .into_iter()
            .enumerate()
            {
                if i == 4 || i == 6 {
                    cells.separator();
                }
                cells.item(TABLE + i as u32, ' ', name);
            }
            menu.submenu('\u{E80A}', tr("Table", "Tabla"), cells);
        }
        if file.is_none() {
            let mut formats = Flyout::new();
            self.format_menu(&mut formats);
            menu.submenu('\u{E8D2}', tr("Format", "Formato"), formats);
            menu.item(LINK, '\u{E71B}', tr("Link…", "Enlace…")).hint(&shortcuts::now("notes", "Ctrl+K"));
        }
        if checks {
            menu.item(SORT, '\u{E8CB}', tr("Move those done to the end", "Mover las hechas al final"));
        }
        menu.separator().item(ALL, '\u{E8B3}', tr("Select all", "Seleccionar todo")).hint(&shortcuts::now("notes", "Ctrl+A"));
        let Some(done) = w.show_menu(&menu, at) else { return };
        match done {
            CUT => {
                if self.copy(w) {
                    self.edit(w, |d| d.delete_chosen());
                }
            }
            COPY => drop(self.copy(w)),
            PASTE => self.paste(w, false),
            PLAIN => self.paste(w, true),
            ALL => self.edit(w, Document::select_all),
            LINK => self.open_panel(Panel::Link),
            OPEN_LINK => self.follow_link(w, &link.unwrap_or_default()),
            COPY_LINK => drop(clipboard::set_text(w.hwnd, &link.unwrap_or_default())),
            NO_LINK => self.edit(w, |d| {
                if let Some((r, _)) = d.link_at(d.span.head) {
                    let p = d.span.head;
                    d.span = Span { anchor: Place { at: r.start, ..p }, head: Place { at: r.end, ..p } };
                    d.set_link("", "");
                    d.go(Place { at: r.end, ..p }, false);
                }
            }),
            SORT => self.edit(w, Document::sort_checks),
            OPEN_FILE | SHOW_FILE | SAVE_FILE => {
                let Some((name, _)) = file.filter(|f| library::is_file(&f.0)) else { return };
                let Some(path) = self.open.borrow().as_ref().map(|o| self.library.borrow().files(&o.id).join(&name)) else { return };
                match done {
                    OPEN_FILE => drop(process::open(None, &path.to_string_lossy(), "")),
                    SHOW_FILE => drop(process::reveal(&path.to_string_lossy())),
                    _ => {
                        let ends = path.extension().unwrap_or_default().to_string_lossy().into_owned();
                        if let Some(to) = shell::choose_name(w.hwnd, &name, &ends.to_uppercase(), &ends)
                            && let Err(e) = std::fs::copy(&path, to)
                        {
                            log!("save as: {e}");
                        }
                    }
                }
            }
            SIZES..TABLE => {
                if let Some((_, Some(block))) = file {
                    self.edit(w, |d| d.resize_picture(block, [0.33, 0.6, 1.0][(done - SIZES) as usize], true));
                }
            }
            TABLE..STYLE_FIRST => self.edit(w, |d| match done - TABLE {
                0 => d.add_to_table(true, false),
                1 => d.add_to_table(true, true),
                2 => d.add_to_table(false, false),
                3 => d.add_to_table(false, true),
                4 => d.remove_from_table(true),
                5 => d.remove_from_table(false),
                _ => d.table_to_text(),
            }),
            n => self.do_format(w, n),
        }
    }

    fn run(&self, w: &Rc<Window>, action: Action) {
        match action {
            Action::Shelf(shelf) => {
                self.end_rename(true);
                self.leave();
                let same = *self.shelf.borrow() == shelf;
                self.shelf.replace(shelf);
                if !same {
                    self.search.borrow_mut().clear();
                    self.goal[LISTS].set(0.0);
                    self.scroll[LISTS].set(0.0);
                }
                self.refresh();
                self.focus.set(Focus::List);
                let first = self.list.borrow().iter().find_map(|e| if let Entry::Note(id, _) = e { Some(id.clone()) } else { None });
                if let Some(id) = first {
                    self.show(&id);
                }
            }
            Action::Open(id) => {
                self.end_rename(true);
                self.show(&id);
                self.focus.set(if self.is_locked_out() { Focus::Panel(0) } else { Focus::List });
                if !self.search.borrow().is_empty() && !self.is_locked_out() {
                    // What was looked for is seen in it.
                    let words = self.search.borrow().text().to_owned();
                    self.fields.borrow_mut()[0].set(&words);
                    self.look_for(true);
                    let first = self.found.borrow().first().copied();
                    if let Some((p, _)) = first
                        && let Some(open) = self.open.borrow_mut().as_mut()
                    {
                        open.document.go(p, false);
                    }
                    self.keep_seen(w);
                }
            }
            Action::New => self.create(w),
            Action::NewFolder => {
                let new = self.library.borrow_mut().add_folder(tr("New folder", "Carpeta nueva"), None);
                self.sidebar.set(true);
                self.rename(w, &new);
            }
            Action::Sidebar => self.sidebar.set(!self.sidebar.get()),
            Action::Gallery => config::set("notes.gallery", (!self.options.borrow().gallery).into()),
            Action::Sort => self.sort_menu(w),
            Action::Formats => self.formats(w, w.pointer.get()),
            Action::Check => {
                self.style(w, Style::Check(false));
                w.light();
            }
            Action::Table => self.edit(w, |d| d.insert_block(Block::Table(Table::new(2, 2)))),
            Action::Attach => {
                let files: Vec<PathBuf> = shell::choose_files(w.hwnd).into_iter().map(PathBuf::from).collect();
                self.bring_files(w, &files);
            }
            Action::Link => {
                self.open_panel(Panel::Link);
                let known = self.open.borrow().as_ref().and_then(|o| o.document.link_at(o.document.span.ends().0)).map(|l| l.1);
                if let Some(address) = known {
                    let mut fields = self.fields.borrow_mut();
                    fields[0].set(&address);
                    fields[0].select_all();
                }
                w.light();
            }
            Action::Lock => self.lock(w),
            Action::More => {
                let id = self.open.borrow().as_ref().map(|o| o.id.clone());
                if let Some(id) = id {
                    self.note_menu(w, &id, w.pointer.get());
                }
            }
            Action::Undo => self.edit(w, |d| d.undo()),
            Action::Redo => self.edit(w, |d| d.redo()),
            Action::Press(x, y) => {
                self.press(w, x, y);
                w.light();
            }
            Action::Drag(x, y) => self.drag(w, x, y),
            Action::Release(..) => {
                self.resizing.set(None);
                let link = self.link_pressed.take();
                if let Some(link) = link {
                    self.follow_link(w, &link);
                }
            }
            Action::Focus(focus) => {
                self.focus.set(focus);
                w.light();
            }
            Action::FindNext(forward) => self.find_next(w, forward),
            Action::ReplaceAll => {
                let found = self.found.borrow().clone();
                let with = self.fields.borrow()[1].text().to_owned();
                self.edit(w, |d| d.replace(&found, &with));
                self.look_for(false);
            }
            Action::ClosePanel => self.close_panel(),
            Action::AcceptPanel => self.accept_panel(w),
            Action::ChooseNote => {
                if let Some((address, title)) = self.choose_note(w, w.pointer.get()) {
                    self.panel.set(None);
                    self.focus.set(Focus::Paper);
                    self.edit(w, |d| d.set_link(&address, &title));
                }
            }
            Action::Carry(id) => drop(self.carry.replace(Some(Carry { id, from: w.pointer.get(), moved: false }))),
        }
        w.wake();
    }

    fn close_panel(&self) {
        let was = self.panel.take();
        self.found.borrow_mut().clear();
        self.current.set(None);
        self.focus.set(Focus::Paper);
        // Without the password the note is still not seen.
        if was == Some(Panel::Password) {
            let locked = self.open.borrow().as_ref().is_some_and(|o| self.library.borrow().find(&o.id).is_some_and(|c| c.locked));
            if locked {
                self.panel.set(was);
                self.focus.set(Focus::List);
            }
        }
    }

    fn sort_menu(&self, w: &Rc<Window>) {
        const GROUPS: u32 = 10;
        let mut menu = Flyout::new();
        let options = self.options.borrow().clone();
        let all = [("changed", tr("By when they changed", "Por fecha de cambio")), ("created", tr("By when they were written", "Por fecha de creación")), ("title", tr("By their title", "Por título"))];
        for (i, (name, label)) in all.iter().enumerate() {
            menu.item(i as u32 + 1, if options.sort == *name { '\u{E73E}' } else { ' ' }, label);
        }
        menu.separator().item(GROUPS, if options.groups { '\u{E73E}' } else { ' ' }, tr("In groups by date", "Agrupar por fecha"));
        match w.show_menu(&menu, w.pointer.get()) {
            Some(GROUPS) => config::set("notes.groups", (!options.groups).into()),
            Some(i) => config::set("notes.sort", all[i as usize - 1].0.into()),
            None => {}
        }
    }

    // What is seen.

    /// A symbol that can be clicked, with its name for who does not know it.
    fn icon(&self, ui: &Ui, glyph: &str, label: &str, at: RectF, lit: bool, works: bool) -> bool {
        let touch = ui.touch(id(("icon", label)), at);
        if touch.hover && works {
            ui.fill(at, ui.t.shape.radius, ui.t.window.item_hover);
            if ui.canvas.is_some() {
                self.tips.note(self.window.get(), TIMER_TIP, label, at);
            }
        }
        let c = &ui.t.colors;
        let color = if !works { c.text_disabled } else if lit { c.accent } else { c.text };
        if glyph.chars().all(|c| ('\u{E000}'..'\u{F900}').contains(&c)) {
            ui.text(glyph, &ui.fonts.glyphs, at, color, Align::Center);
        } else {
            ui.text(glyph, &ui.fonts.strong, at, color, Align::Center);
        }
        if ui.canvas.is_none() {
            self.hot.borrow_mut().push(at);
        }
        touch.clicked && works
    }

    #[allow(clippy::too_many_arguments)]
    fn field(&self, ui: &Ui, view: &View, field: &mut Field, r: RectF, hint: &str, focus: Focus, w: &Window) {
        let s = ui.s;
        let touch = ui.touch(id(("field", format!("{focus:?}"))), r);
        ui.fill(r, ui.t.shape.radius, ui.t.window.control);
        let here = self.focus.get() == focus;
        ui.stroke(r, ui.t.shape.radius, if here { ui.t.colors.accent } else { ui.t.colors.stroke });
        let text = inset(r, 10.0 * s, 0.0);
        if touch.moved {
            field.click(&view.gfx, &view.fonts.text, text, ui.pointer.0, ui.event == Event::Drag);
            self.want(Action::Focus(focus));
        }
        if let Some(c) = ui.canvas {
            let colors = &ui.t.colors;
            let look = Look { font: &view.fonts.text, text: colors.text, hint: colors.text_disabled, selection: colors.accent.alpha(0.45), caret: colors.text };
            let _ = field.draw(c, &view.gfx, text, &look, hint, here && w.is_lit() && self.has_keyboard.get());
        }
        if ui.canvas.is_none() {
            self.hot.borrow_mut().push(r);
        }
    }

    fn folders(&self, ui: &mut Ui, view: &View, w: &Window, r: RectF) {
        let s = ui.s;
        let colors = ui.t.colors.clone();
        let library = self.library.borrow();
        let shelf = self.shelf.borrow().clone();
        let count = |f: &dyn Fn(&Card) -> bool| library.cards.iter().filter(|c| f(c)).count();
        let mut rows: Vec<(Shelf, char, String, usize, usize)> = vec![
            (Shelf::All, '\u{E70B}', tr("All notes", "Todas las notas").into(), count(&|c| c.deleted.is_none()), 0),
            (Shelf::Folder(None), '\u{E8B7}', tr("Notes", "Notas").into(), count(&|c| c.deleted.is_none() && c.folder.is_none()), 0),
        ];
        for (folder, deep) in library.tree() {
            rows.push((Shelf::Folder(Some(folder.id.clone())), '\u{E8B7}', folder.name.clone(), count(&|c| c.deleted.is_none() && c.folder.as_ref() == Some(&folder.id)), deep));
        }
        let deleted = count(&|c| c.deleted.is_some());
        if deleted > 0 {
            rows.push((Shelf::Deleted, '\u{E74D}', tr("Recently deleted", "Eliminadas recientemente").into(), deleted, 0));
        }
        let list = RectF { top: r.top, bottom: r.bottom - 44.0 * s, ..r };
        let before = std::mem::replace(&mut ui.clip, list);
        let mut y = list.top + 4.0 * s - self.scroll[FOLDERS].get();
        let start = y;
        let carrying = self.carry.borrow().as_ref().is_some_and(|c| c.moved);
        let mut draw = |ui: &Ui| {
            for (place, glyph, name, count, deep) in &rows {
                let at = inset(rect(r.left, y, width(&r), ROW * s), 8.0 * s, s);
                y += ROW * s;
                let here = *place == shelf && self.search.borrow().is_empty();
                let touch = ui.touch(id(("shelf", format!("{place:?}"))), at);
                let over = carrying && matches!(place, Shelf::Folder(_)) && gfx::contains(&at, ui.pointer.0, ui.pointer.1);
                if here || touch.hover {
                    ui.fill(at, 5.0, ui.t.window.item_hover);
                }
                if over {
                    ui.fill(at, 5.0, colors.accent.faded(0.3));
                    ui.stroke(at, 5.0, colors.accent);
                }
                if here {
                    ui.fill(rect(at.left, at.top + 8.0 * s, 3.0 * s, height(&at) - 16.0 * s), 1.5, colors.accent);
                }
                let left = at.left + (8.0 + 14.0 * *deep as f32) * s;
                ui.text(&glyph.to_string(), &ui.fonts.glyphs, rect(left, at.top, 24.0 * s, height(&at)), if here { colors.accent } else { colors.text }, Align::Center);
                let text = RectF { left: left + 32.0 * s, right: at.right - 40.0 * s, ..at };
                let renamed = matches!(place, Shelf::Folder(Some(id)) if self.renaming.borrow().as_ref().is_some_and(|r| r.id == *id));
                if renamed {
                    if let Some(renaming) = self.renaming.borrow_mut().as_mut() {
                        self.field(ui, view, &mut renaming.text, RectF { left: text.left - 8.0 * s, right: at.right - 4.0 * s, top: at.top + 2.0 * s, bottom: at.bottom - 2.0 * s }, "", Focus::Name, w);
                    }
                    continue;
                }
                ui.text(name, &ui.fonts.text, text, colors.text, Align::Left);
                ui.text(&count.to_string(), &ui.fonts.small, RectF { left: at.right - 40.0 * s, right: at.right - 10.0 * s, ..at }, colors.text_secondary, Align::Right);
                if touch.clicked && !carrying {
                    self.want(Action::Shelf(place.clone()));
                }
            }
            let tags = library.tags();
            if !tags.is_empty() {
                y += 10.0 * s;
                ui.text(tr("Tags", "Etiquetas"), &ui.fonts.small, rect(r.left + 18.0 * s, y, width(&r), 26.0 * s), colors.text_secondary, Align::Left);
                y += 28.0 * s;
                let mut x = r.left + 12.0 * s;
                for (tag, _) in tags {
                    let label = format!("#{tag}");
                    let wide = (ui.measure(&label, &ui.fonts.small) + 18.0 * s).min(width(&r) - 24.0 * s);
                    if x + wide > r.right - 10.0 * s {
                        x = r.left + 12.0 * s;
                        y += 30.0 * s;
                    }
                    let at = rect(x, y, wide, 26.0 * s);
                    let place = Shelf::Tag(tag);
                    let here = place == shelf;
                    let touch = ui.touch(id(("tag", &label)), at);
                    ui.fill(at, 13.0, if here { colors.accent } else if touch.hover { ui.t.window.item_hover } else { colors.text.faded(0.06) });
                    ui.text(&label, &ui.fonts.small, inset(at, 6.0 * s, 0.0), if here { on(colors.accent) } else { colors.text }, Align::Center);
                    if touch.clicked {
                        self.want(Action::Shelf(if here { Shelf::All } else { place }));
                    }
                    x += wide + 6.0 * s;
                }
                y += 36.0 * s;
            }
        };
        match ui.canvas {
            Some(c) => c.clipped(list, || draw(ui)),
            None => draw(ui),
        }
        self.length[FOLDERS].set(y - start);
        ui.clip = before;
        let label = tr("New folder", "Carpeta nueva");
        let at = rect(r.left + 8.0 * s, r.bottom - 40.0 * s, width(&r) - 16.0 * s, 34.0 * s);
        let touch = ui.touch(id("new folder"), at);
        if touch.hover {
            ui.fill(at, 5.0, ui.t.window.item_hover);
        }
        ui.text("\u{E710}", &ui.fonts.small_glyphs, RectF { right: at.left + 36.0 * s, ..at }, colors.text_secondary, Align::Center);
        ui.text(label, &ui.fonts.text, RectF { left: at.left + 40.0 * s, ..at }, colors.text_secondary, Align::Left);
        if touch.clicked {
            self.want(Action::NewFolder);
        }
    }

    fn shelf_name(&self) -> String {
        if !self.search.borrow().is_empty() {
            return tr("Search", "Búsqueda").into();
        }
        match &*self.shelf.borrow() {
            Shelf::All => tr("All notes", "Todas las notas").into(),
            Shelf::Folder(None) => tr("Notes", "Notas").into(),
            Shelf::Folder(Some(id)) => self.library.borrow().folders.iter().find(|f| f.id == *id).map(|f| f.name.clone()).unwrap_or_default(),
            Shelf::Tag(tag) => format!("#{tag}"),
            Shelf::Deleted => tr("Recently deleted", "Eliminadas recientemente").into(),
        }
    }

    fn notes(&self, ui: &mut Ui, view: &View, w: &Window, r: RectF) {
        let s = ui.s;
        let colors = ui.t.colors.clone();
        let list = self.list.borrow();
        let library = self.library.borrow();
        let options = self.options.borrow();
        let search = rect(r.left + 12.0 * s, r.top + 4.0 * s, width(&r) - 24.0 * s, 34.0 * s);
        self.field(ui, view, &mut self.search.borrow_mut(), search, tr("Search", "Buscar"), Focus::Search, w);
        let area = RectF { top: search.bottom + 8.0 * s, ..r };
        let count = list.iter().filter(|e| matches!(e, Entry::Note(..))).count();
        if count == 0 {
            let text = if !self.search.borrow().is_empty() { tr("Nothing was found.", "No se encontró nada.") } else { tr("There are no notes here.", "Aquí no hay notas.") };
            ui.text(text, &ui.fonts.text, rect(area.left, area.top + 20.0 * s, width(&area), 30.0 * s), colors.text_secondary, Align::Center);
            return;
        }
        let chosen = self.open.borrow().as_ref().map(|o| o.id.clone());
        let before = std::mem::replace(&mut ui.clip, area);
        let mut y = area.top - self.scroll[LISTS].get();
        let start = y;
        let several = !self.search.borrow().is_empty() || matches!(*self.shelf.borrow(), Shelf::All | Shelf::Tag(_));
        let today = day_of(now());
        let focused = self.focus.get() == Focus::List && self.has_keyboard.get();
        let columns = if options.gallery { ((width(&area) - 8.0 * s) / (130.0 * s)).floor().max(1.0) as usize } else { 1 };
        let mut column = 0;
        let mut draw = |ui: &Ui| {
            for entry in list.iter() {
                let (note, piece) = match entry {
                    Entry::Heading(name) => {
                        if column > 0 {
                            y += GALLERY * s;
                            column = 0;
                        }
                        let at = rect(area.left + 20.0 * s, y, width(&area) - 30.0 * s, HEAD * s);
                        ui.text(name, &ui.fonts.strong, at, colors.text_secondary, Align::Left);
                        y += HEAD * s;
                        continue;
                    }
                    Entry::Note(note, piece) => (note, piece),
                };
                let Some(card) = library.find(note) else { continue };
                let here = chosen.as_ref() == Some(note);
                let time = if options.sort == "created" { card.created } else { card.changed };
                let t = local(time);
                let when = match today - day_of(time) {
                    0 => hour(&t),
                    1 => tr("Yesterday", "Ayer").into(),
                    _ => date(&t, false),
                };
                let name = if card.title.is_empty() { tr("New note", "Nota nueva") } else { &card.title };
                let at = if options.gallery {
                    let wide = (width(&area) - 16.0 * s) / columns as f32;
                    let at = rect(area.left + 8.0 * s + column as f32 * wide, y, wide, GALLERY * s);
                    column += 1;
                    if column == columns {
                        column = 0;
                        y += GALLERY * s;
                    }
                    inset(at, 4.0 * s, 4.0 * s)
                } else {
                    let at = inset(rect(area.left, y, width(&area), NOTE * s), 8.0 * s, 2.0 * s);
                    y += NOTE * s;
                    at
                };
                if !ui.visible(&at) {
                    continue;
                }
                let touch = ui.touch(id(("note", note)), at);
                if here {
                    ui.fill(at, 6.0, if focused { colors.accent.faded(0.26) } else { colors.text.faded(0.1) });
                } else if touch.hover {
                    ui.fill(at, 6.0, ui.t.window.item_hover);
                }
                let picture = card.picture.as_ref().and_then(|p| self.picture(&library.files(note).join(p)));
                if options.gallery {
                    let sheet = RectF { bottom: at.bottom - 40.0 * s, ..inset(at, 6.0 * s, 6.0 * s) };
                    ui.fill(sheet, 6.0, ui.t.window.control);
                    if let (Some(c), Some(picture)) = (ui.canvas, &picture) {
                        c.image_round(picture, filled(picture, sheet), 6.0 * s);
                    } else {
                        let inside = inset(sheet, 8.0 * s, 6.0 * s);
                        ui.text(name, &ui.fonts.small, RectF { bottom: inside.top + 18.0 * s, ..inside }, colors.text, Align::Left);
                        ui.text(&card.preview, &ui.fonts.small, RectF { top: inside.top + 18.0 * s, bottom: inside.top + 36.0 * s, ..inside }, colors.text_secondary, Align::Left);
                    }
                    ui.stroke(sheet, 6.0, colors.stroke);
                    ui.text(name, &ui.fonts.small, RectF { top: sheet.bottom + 2.0 * s, bottom: sheet.bottom + 20.0 * s, left: at.left + 4.0 * s, right: at.right - 4.0 * s }, colors.text, Align::Center);
                    ui.text(&when, &ui.fonts.small, RectF { top: sheet.bottom + 18.0 * s, bottom: at.bottom, ..at }, colors.text_secondary, Align::Center);
                } else {
                    let mut text = RectF { left: at.left + 14.0 * s, right: at.right - 12.0 * s, ..at };
                    if let (Some(c), Some(picture)) = (ui.canvas, &picture) {
                        let side = 44.0 * s;
                        let place = rect(at.right - side - 10.0 * s, at.top + (height(&at) - side) / 2.0, side, side);
                        c.clipped(place, || c.image_round(picture, filled(picture, place), 4.0 * s));
                        text.right = place.left - 10.0 * s;
                    }
                    let line = |from: f32, to: f32| RectF { top: at.top + from * s, bottom: at.top + to * s, ..text };
                    let mut title = line(6.0, 27.0);
                    if card.locked {
                        ui.text("\u{E72E}", &ui.fonts.small_glyphs, RectF { left: title.right - 18.0 * s, ..title }, colors.text_secondary, Align::Right);
                        title.right -= 20.0 * s;
                    }
                    ui.text(name, &ui.fonts.strong, title, colors.text, Align::Left);
                    let wide = ui.measure(&when, &ui.fonts.small);
                    ui.text(&when, &ui.fonts.small, line(26.0, 46.0), colors.text, Align::Left);
                    let nothing = if card.locked { tr("Locked", "Bloqueada") } else { tr("No additional text", "Sin texto adicional") };
                    let rest = piece.as_deref().unwrap_or(if card.preview.is_empty() { nothing } else { &card.preview });
                    ui.text(rest, &ui.fonts.small, RectF { left: text.left + wide + 10.0 * s, ..line(26.0, 46.0) }, colors.text_secondary, Align::Left);
                    if several || card.deleted.is_some() {
                        let place = match (&card.deleted, &card.folder) {
                            (Some(when), _) => {
                                let left = ((library::KEPT - (now() - when)) / DAY).max(0) + 1;
                                if spanish() { format!("Quedan {left} días") } else { format!("{left} days left") }
                            }
                            (_, Some(f)) => library.folders.iter().find(|x| x.id == *f).map(|f| f.name.clone()).unwrap_or_default(),
                            _ => tr("Notes", "Notas").into(),
                        };
                        ui.text(&format!("{}  {place}", '\u{200B}'), &ui.fonts.small, line(45.0, 65.0), colors.text_secondary.faded(0.8), Align::Left);
                    }
                }
                if touch.moved && ui.event == Event::Press {
                    self.want(Action::Carry(note.clone()));
                }
                if touch.clicked && self.carry.borrow().as_ref().is_none_or(|c| !c.moved) {
                    self.want(Action::Open(note.clone()));
                }
            }
        };
        match ui.canvas {
            Some(c) => c.clipped(area, || draw(ui)),
            None => draw(ui),
        }
        if column > 0 {
            y += GALLERY * s;
        }
        self.length[LISTS].set(y - start + 10.0 * s);
        ui.clip = before;
        self.scrollbar(ui, area, LISTS);
    }

    /// Something that is brought by another thread.
    fn picture(&self, path: &Path) -> Option<Bitmap> {
        if let Some(known) = self.pictures.borrow().get(path) {
            return known.clone();
        }
        self.pictures.borrow_mut().insert(path.to_owned(), None);
        let (path, window) = (path.to_owned(), self.window.get().0 as isize);
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            const LARGEST: u32 = 1800;
            let pixels = gfx::wic_factory().and_then(|wic| gfx::pixels_from_picture(&wic, &wallpapers::Picture::File(path.to_string_lossy().into_owned()), LARGEST)).ok();
            let raw = Box::into_raw(Box::new(News::Picture(path, pixels)));
            if unsafe { PostMessageW(Some(HWND(window as *mut _)), MSG_NEWS, WPARAM(0), LPARAM(raw as isize)) }.is_err() {
                drop(unsafe { Box::from_raw(raw) });
            }
        });
        None
    }

    fn scrollbar(&self, ui: &Ui, area: RectF, which: usize) {
        let s = ui.s;
        let (visible, total) = (height(&area), self.length[which].get());
        if total <= visible {
            return;
        }
        let track = RectF { left: area.right - 12.0 * s, ..area };
        let touch = ui.touch(id(("scrollbar", which)), track);
        let long = (visible * visible / total).max(36.0 * s);
        if touch.moved {
            let at = ((ui.pointer.1 - area.top - long / 2.0) / (visible - long)).clamp(0.0, 1.0);
            self.goal[which].set(at * (total - visible));
            self.scroll[which].set(self.goal[which].get());
        }
        let y = area.top + self.scroll[which].get() / (total - visible) * (visible - long);
        let thick = if touch.hover || touch.held { 6.0 * s } else { 3.0 * s };
        ui.fill(rect(area.right - 3.0 * s - thick, y, thick, long), 3.0, ui.t.colors.text_disabled);
    }

    fn toolbar(&self, ui: &Ui, r: RectF, room: f32) {
        let s = ui.s;
        let open = self.open.borrow();
        let deleted = *self.shelf.borrow() == Shelf::Deleted;
        let writes = open.is_some() && !self.is_locked_out() && !deleted;
        let locked = open.as_ref().is_some_and(|o| self.library.borrow().find(&o.id).is_some_and(|c| c.locked));
        let (undo, redo, style) = open.as_ref().map_or((false, false, Style::Body), |o| (o.document.can_undo(), o.document.can_redo(), o.document.style_here()));
        let mut x = r.left + 8.0 * s;
        let mut button = |glyph: &str, label: &str, lit: bool, works: bool| {
            let at = rect(x, r.top + 5.0 * s, 36.0 * s, 34.0 * s);
            if at.right > room {
                return false;
            }
            x += 38.0 * s;
            self.icon(ui, glyph, label, at, lit, works)
        };
        let all = [
            ("\u{E70F}", tr("New note", "Nota nueva"), false, true, Action::New),
            ("Aa", tr("Format", "Formato"), false, writes, Action::Formats),
            ("\u{E9D5}", tr("Checklist", "Lista de tareas"), matches!(style, Style::Check(_)) && writes, writes, Action::Check),
            ("\u{E80A}", tr("Table", "Tabla"), false, writes, Action::Table),
            ("\u{E723}", tr("Picture or file", "Imagen o archivo"), false, writes, Action::Attach),
            ("\u{E71B}", tr("Link", "Enlace"), false, writes, Action::Link),
            ("\u{E72E}", tr("Lock", "Bloquear"), locked, open.is_some() && !deleted, Action::Lock),
            ("\u{E7A7}", tr("Undo", "Deshacer"), false, writes && undo, Action::Undo),
            ("\u{E7A6}", tr("Redo", "Rehacer"), false, writes && redo, Action::Redo),
            ("\u{E712}", tr("More", "Más"), false, open.is_some(), Action::More),
        ];
        for (glyph, label, lit, works, action) in all {
            if button(glyph, label, lit, works) {
                self.want(action);
            }
        }
    }

    fn panel(&self, ui: &Ui, view: &View, w: &Window, r: RectF, panel: Panel) {
        let s = ui.s;
        let colors = &ui.t.colors;
        let mut fields = self.fields.borrow_mut();
        match panel {
            Panel::Find | Panel::Link => {
                let r = rect(r.left, r.top, width(&r), 48.0 * s);
                ui.fill(RectF { top: r.bottom - s.max(1.0), ..r }, 0.0, colors.stroke);
                let row = inset(r, 12.0 * s, 7.0 * s);
                let small = |x: f32| rect(x, row.top + s, 32.0 * s, 32.0 * s);
                if self.icon(ui, "\u{E711}", tr("Close", "Cerrar"), small(row.right - 32.0 * s), false, true) {
                    self.want(Action::ClosePanel);
                }
                if panel == Panel::Link {
                    let label = tr("A note…", "Una nota…");
                    let wide = ui.button_width(label);
                    let b = rect(row.right - 40.0 * s - wide, row.top + s, wide, 32.0 * s);
                    if ui.button(id("a note"), label, b, false) {
                        self.want(Action::ChooseNote);
                    }
                    let accept = tr("Accept", "Aceptar");
                    let wide = ui.button_width(accept);
                    let a = rect(b.left - wide - 8.0 * s, b.top, wide, 32.0 * s);
                    if ui.button(id("accept"), accept, a, true) {
                        self.want(Action::AcceptPanel);
                    }
                    self.field(ui, view, &mut fields[0], RectF { left: row.left, right: a.left - 8.0 * s, top: row.top + s, bottom: row.top + 33.0 * s }, tr("Address of the link", "Dirección del enlace"), Focus::Panel(0), w);
                    return;
                }
                let found = self.found.borrow().len();
                let say = if fields[0].is_empty() { String::new() } else { format!("{} / {found}", self.current.get().map_or(0, |c| c + 1)) };
                let mut x = row.right - 40.0 * s;
                for (glyph, label, forward) in [("\u{E70D}", tr("Next", "Siguiente"), true), ("\u{E70E}", tr("Previous", "Anterior"), false)] {
                    x -= 34.0 * s;
                    if self.icon(ui, glyph, label, small(x), false, found > 0) {
                        self.want(Action::FindNext(forward));
                    }
                }
                x -= 60.0 * s;
                ui.text(&say, &ui.fonts.small, rect(x, row.top, 54.0 * s, height(&row)), colors.text_secondary, Align::Center);
                let label = tr("Replace all", "Reemplazar todo");
                let wide = ui.button_width(label);
                let half = (x - row.left - wide - 24.0 * s) / 2.0;
                let place = |i: f32| rect(row.left + i * (half + 8.0 * s), row.top + s, half, 32.0 * s);
                self.field(ui, view, &mut fields[0], place(0.0), tr("Find in the note", "Buscar en la nota"), Focus::Panel(0), w);
                self.field(ui, view, &mut fields[1], place(1.0), tr("Replace with", "Reemplazar por"), Focus::Panel(1), w);
                if ui.button(id("replace"), label, rect(x - wide - 4.0 * s, row.top + s, wide, 32.0 * s), false) && found > 0 {
                    self.want(Action::ReplaceAll);
                }
            }
            Panel::Password | Panel::NewPassword => {
                let new = panel == Panel::NewPassword;
                let wide = 340.0 * s;
                let left = ((r.left + r.right - wide) / 2.0).round();
                let mut y = r.top + (height(&r) * 0.2).round();
                ui.text("\u{E72E}", &ui.fonts.title, rect(left, y, wide, 44.0 * s), colors.text_secondary, Align::Center);
                y += 50.0 * s;
                let title = if new { tr("A password for your locked notes", "Una contraseña para tus notas bloqueadas") } else { tr("This note is locked", "Esta nota está bloqueada") };
                ui.text(title, &ui.fonts.strong, rect(left - 60.0 * s, y, wide + 120.0 * s, 26.0 * s), colors.text, Align::Center);
                y += 26.0 * s;
                let hint = self.library.borrow().hint();
                let say = if new { tr("It is the same for all. If you forget it, nobody can open them.", "Es la misma para todas. Si la olvidas, nadie podrá abrirlas.").to_owned() } else if hint.is_empty() { String::new() } else { format!("{} {hint}", tr("Hint:", "Pista:")) };
                ui.text(&say, &ui.fonts.small, rect(left - 100.0 * s, y, wide + 200.0 * s, 22.0 * s), colors.text_secondary, Align::Center);
                y += 32.0 * s;
                let hints: &[&str] = if new { &[tr("Password", "Contraseña"), tr("The same again", "Otra vez la misma"), tr("Hint, if you want one", "Pista, si quieres")] } else { &[tr("Password", "Contraseña")] };
                for (i, hint) in hints.iter().enumerate() {
                    self.field(ui, view, &mut fields[i], rect(left, y, wide, 36.0 * s), hint, Focus::Panel(i), w);
                    y += 44.0 * s;
                }
                let trouble = self.trouble.borrow();
                if !trouble.is_empty() {
                    ui.text(&trouble, &ui.fonts.small, rect(left, y, wide, 22.0 * s), velora_core::theme::Color::rgb(0xE8, 0x6A, 0x5E), Align::Center);
                    y += 26.0 * s;
                }
                let label = if new { tr("Lock", "Bloquear") } else { tr("Open", "Abrir") };
                let b = if new { rect(left + wide / 2.0 + 4.0 * s, y, wide / 2.0 - 4.0 * s, 34.0 * s) } else { rect(left, y, wide, 34.0 * s) };
                if ui.button(id("open lock"), label, b, true) {
                    self.want(Action::AcceptPanel);
                }
                if new && ui.button(id("cancel lock"), tr("Cancel", "Cancelar"), rect(left, y, wide / 2.0 - 4.0 * s, 34.0 * s), false) {
                    self.want(Action::ClosePanel);
                }
            }
        }
    }

    fn editor(&self, ui: &mut Ui, view: &View, w: &Window, r: RectF) {
        let s = ui.s;
        let colors = ui.t.colors.clone();
        let mut r = r;
        if let Some(panel) = self.panel.get() {
            self.panel(ui, view, w, r, panel);
            if matches!(panel, Panel::Password | Panel::NewPassword) {
                return;
            }
            r.top += 48.0 * s;
        }
        let open = self.open.borrow();
        let Some(open) = open.as_ref() else {
            ui.text("\u{E70B}", &ui.fonts.glyphs, rect(r.left, r.top + height(&r) * 0.38, width(&r), 40.0 * s), colors.text_disabled, Align::Center);
            ui.text(tr("Choose a note, or write a new one.", "Elige una nota o escribe una nueva."), &ui.fonts.text, rect(r.left, r.top + height(&r) * 0.38 + 40.0 * s, width(&r), 30.0 * s), colors.text_secondary, Align::Center);
            return;
        };
        let margin = (MARGIN * s).min(width(&r) * 0.08);
        let wide = (width(&r) - 2.0 * margin).min(LONGEST * s).floor();
        let long = self.paper.arrange(&view.gfx, &open.document, wide);
        self.length[PAPER].set(long + PAPER_AIR * s);
        let left = (r.left + margin).round();
        let top = r.top + PAPER_TOP * s;
        self.sheet.set((left, top, wide));
        let scroll = self.scroll[PAPER].get().round();
        // The bar goes first, so that a click on it is not for the text.
        self.scrollbar(ui, r, PAPER);
        let touch = ui.touch(id("paper"), r);
        match ui.event {
            Event::Press if touch.moved => self.want(Action::Press(ui.pointer.0, ui.pointer.1)),
            Event::Drag if touch.held => self.want(Action::Drag(ui.pointer.0, ui.pointer.1)),
            Event::Release if touch.held => self.want(Action::Release(ui.pointer.0, ui.pointer.1)),
            _ => {}
        }
        let Some(c) = ui.canvas else { return };
        let library = self.library.borrow();
        let folder = library.files(&open.id);
        let when = library.find(&open.id).map(|card| {
            let t = local(card.changed);
            format!("{} · {}", date(&t, true), hour(&t))
        });
        let pictures = |file: &str| if library::is_file(file) { self.picture(&folder.join(file)) } else { None };
        let file = |name: &str| {
            let path = folder.join(name);
            let size = std::fs::metadata(&path).map(|m| weight(m.len())).unwrap_or_else(|_| tr("It is not there", "No está").into());
            let end = Path::new(name).extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let icon = self.icons.borrow().get(&end).cloned();
            let icon = icon.unwrap_or_else(|| {
                let made = images::named_icon(&view.gfx.wic, &path.to_string_lossy(), (32.0 * s) as u32).ok().and_then(|p| view.gfx.bitmap(&p).ok());
                self.icons.borrow_mut().insert(end, made.clone());
                made
            });
            (size, icon)
        };
        let found = self.found.borrow();
        let ink = Ink {
            theme: ui.t,
            focused: self.focus.get() == Focus::Paper && self.has_keyboard.get(),
            lit: w.is_lit(),
            found: &found,
            current: self.current.get(),
            pictures: &pictures,
            file: &file,
            seen: scroll - PAPER_TOP * s..scroll + height(&r),
        };
        c.clipped(r, || {
            if let Some(when) = when {
                ui.text(&when, &ui.fonts.small, rect(left, r.top + 8.0 * s - scroll, wide, 20.0 * s), colors.text_secondary, Align::Center);
            }
            self.paper.draw(&view.gfx, c, &open.document, (left, top - scroll), &ink);
            // How large a picture is can be changed by its corner.
            let (px, py) = self.paper_point(ui.pointer.0, ui.pointer.1);
            if let Some(block) = self.paper.object_at(&open.document, px, py)
                && matches!(&*open.document.blocks()[block], Block::Picture(..))
                && let Some(p) = self.paper.object_rect(&open.document, block)
            {
                let (x, y) = (left + p.right, top - scroll + p.bottom);
                for i in 1..=2 {
                    let d = 5.0 * i as f32 * s;
                    c.line((x - 3.0 * s - d, y - 3.0 * s), (x - 3.0 * s, y - 3.0 * s - d), 1.6 * s, colors.accent);
                }
            }
        });
        // Drawn again over the text.
        self.scrollbar(ui, r, PAPER);
    }

    fn columns(&self, w: &Window) -> (f32, f32) {
        let s = w.scale();
        let wide = w.client().0;
        let side = if self.sidebar.get() && wide > 760.0 * s { SIDE * s } else { 0.0 };
        (side, side + LIST * s)
    }

    fn move_list(&self, w: &Window, down: bool) {
        let next = {
            let list = self.list.borrow();
            let notes: Vec<&String> = list.iter().filter_map(|e| if let Entry::Note(id, _) = e { Some(id) } else { None }).collect();
            let now = self.open.borrow().as_ref().and_then(|o| notes.iter().position(|n| **n == o.id));
            let to = match now {
                Some(i) if down => (i + 1).min(notes.len().saturating_sub(1)),
                Some(i) => i.saturating_sub(1),
                None => 0,
            };
            notes.get(to).map(|n| (*n).clone())
        };
        if let Some(id) = next {
            self.show(&id);
            if !self.is_locked_out() {
                self.focus.set(Focus::List);
            }
            // Kept in sight.
            let s = w.scale();
            let mut y = 0.0;
            for entry in self.list.borrow().iter() {
                match entry {
                    Entry::Heading(_) => y += HEAD * s,
                    Entry::Note(n, _) if *n == id => break,
                    Entry::Note(..) => y += NOTE * s,
                }
            }
            let room = w.client().1 - (TITLE + 46.0) * s;
            let goal = self.goal[LISTS].get();
            if y < goal + HEAD * s {
                self.goal[LISTS].set((y - HEAD * s).max(0.0));
            } else if y + NOTE * s > goal + room {
                self.goal[LISTS].set(y + NOTE * s - room);
            }
        }
        w.wake();
    }

    fn paper_key(&self, w: &Rc<Window>, key: VIRTUAL_KEY) -> bool {
        let (ctrl, shift, alt) = (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0), key_down(VK_MENU.0));
        let deleted = *self.shelf.borrow() == Shelf::Deleted;
        if alt && !ctrl && matches!(key, VK_UP | VK_DOWN) {
            self.edit(w, |d| d.move_lines(key == VK_DOWN));
            return true;
        }
        match key {
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT => {
                let view = w.view();
                let Some(view) = view.as_ref() else { return false };
                let mut open = self.open.borrow_mut();
                let Some(open) = open.as_mut() else { return false };
                let d = &mut open.document;
                let head = d.span.head;
                let x = self.column.get().unwrap_or_else(|| self.paper.caret(&view.gfx, d, head).left);
                let (a, b) = d.span.ends();
                let to = match key {
                    // Without going on, what was chosen is left by its end.
                    VK_LEFT if !shift && a != b => a,
                    VK_RIGHT if !shift && a != b => b,
                    VK_LEFT => d.left(head, ctrl),
                    VK_RIGHT => d.right(head, ctrl),
                    VK_HOME if ctrl => Place::default(),
                    VK_END if ctrl => d.end(),
                    VK_HOME | VK_END => self.paper.edge(&view.gfx, d, head, key == VK_END),
                    VK_UP | VK_DOWN => self.paper.vertical(&view.gfx, d, head, x, key == VK_DOWN),
                    _ => {
                        let r = self.paper.caret(&view.gfx, d, head);
                        let by = self.paper_height(w) * 0.85;
                        self.paper.hit(&view.gfx, d, x, if key == VK_NEXT { r.top + by } else { r.top - by })
                    }
                };
                d.go(to, shift);
                self.column.set(matches!(key, VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT).then_some(x));
            }
            _ if deleted => return false,
            VK_BACK => self.edit(w, |d| d.back(ctrl)),
            VK_DELETE => self.edit(w, |d| d.forward(ctrl)),
            VK_RETURN if ctrl => {
                // Marks the line as done.
                self.edit(w, |d| d.check(d.span.head.block));
            }
            VK_RETURN if shift => self.edit(w, |d| if d.table(d.span.head).is_some() { d.write("\n") } else { d.enter() }),
            VK_RETURN => self.edit(w, Document::enter),
            VK_TAB if !ctrl => self.edit(w, |d| d.tab(shift)),
            _ => return false,
        }
        self.keep_seen(w);
        w.light();
        true
    }
}

const OWN: &str = "Velora Notes";
const GALLERY: f32 = 150.0;
/// Above the first line there is its date, and below the last some air.
const PAPER_TOP: f32 = 34.0;
const PAPER_AIR: f32 = 160.0;

const STYLES: [(Style, &str, &str, &str); 10] = [
    (Style::Title, "Title", "Título", "Ctrl+Shift+T"),
    (Style::Heading, "Heading", "Encabezado", "Ctrl+Shift+H"),
    (Style::Subheading, "Subheading", "Subtítulo", "Ctrl+Shift+J"),
    (Style::Body, "Body", "Cuerpo", "Ctrl+Shift+B"),
    (Style::Mono, "Monospaced", "Monoespaciado", "Ctrl+Shift+M"),
    (Style::Bullet, "Bulleted list", "Lista con viñetas", "Ctrl+Shift+7"),
    (Style::Dash, "Dashed list", "Lista con guiones", "Ctrl+Shift+8"),
    (Style::Number, "Numbered list", "Lista numerada", "Ctrl+Shift+9"),
    (Style::Check(false), "Checklist", "Lista de tareas", "Ctrl+Shift+L"),
    (Style::Quote, "Block quote", "Cita", "Ctrl+Shift+'"),
];
/// The numbers of the menus. Those of the styles begin at 1, and in the menu of the paper they are after its own.
const STYLE_FIRST: u32 = 200;
const COLORS: u32 = 300;
const LOOKS: u32 = 400;
const NOTES: u32 = 500;

fn current_size(document: &Document, block: usize) -> f32 {
    match document.blocks().get(block).map(|b| &**b) {
        Some(Block::Picture(_, _, much)) => *much,
        _ => 1.0,
    }
}

/// The place where a picture fills another, whatever its shape. What is left over is for the clip.
fn filled(picture: &Bitmap, r: RectF) -> RectF {
    let (w, h) = gfx::bitmap_size(picture);
    let scale = (width(&r) / w).min(height(&r) / h);
    let (w, h) = (w * scale, h * scale);
    rect(r.left + (width(&r) - w) / 2.0, r.top + (height(&r) - h) / 2.0, w, h)
}

/// The files that were copied in a file manager.
fn dropped(owner: HWND) -> Option<Vec<PathBuf>> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let files = GetClipboardData(windows::Win32::System::Ole::CF_HDROP.0 as u32).ok().map(|h| files_of(HDROP(h.0)));
        let _ = CloseClipboard();
        files.filter(|f| !f.is_empty())
    }
}

unsafe fn files_of(drop: HDROP) -> Vec<PathBuf> {
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None);
        (0..count)
            .map(|i| {
                let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                DragQueryFileW(drop, i, Some(&mut name));
                PathBuf::from(from_wide(&name))
            })
            .collect()
    }
}

/// HTML as the clipboard wants it, which says where each part begins.
fn clip_html(body: &str) -> Vec<u8> {
    let head = |a: usize, b: usize, c: usize, d: usize| format!("Version:0.9\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n");
    let (before, after) = ("<html><body><!--StartFragment-->", "<!--EndFragment--></body></html>");
    let start = head(0, 0, 0, 0).len();
    let fragment = start + before.len();
    let end = fragment + body.len();
    let mut out = format!("{}{before}{body}{after}", head(start, end + after.len(), fragment, end)).into_bytes();
    out.push(0);
    out
}

fn page(title: &str, body: &str) -> String {
    let safe = title.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{safe}</title><style>\n\
        body{{font:15px/1.5 'Segoe UI',sans-serif;max-width:48em;margin:2.5em auto;padding:0 1.5em;color:#1b1b1b}}\n\
        h1{{font-size:1.8em;margin:.3em 0}}h2{{font-size:1.4em;margin:1em 0 .2em}}h3{{font-size:1.15em;margin:.8em 0 .2em}}p{{margin:.1em 0}}\n\
        .l{{padding-left:1.7em;text-indent:-1.7em}}.l span{{display:inline-block;width:1.7em;text-indent:0}}.d{{color:#777}}\n\
        table{{border-collapse:collapse;width:100%;margin:.6em 0}}td{{border:1px solid #bbb;padding:.4em .6em;vertical-align:top}}\n\
        blockquote{{border-left:3px solid #0067c0;margin:.3em 0;padding-left:1em;color:#555}}pre{{background:#f3f3f3;margin:0;padding:.1em .8em;font:.92em/1.5 'Cascadia Mono',Consolas,monospace;white-space:pre-wrap}}\n\
        mark{{background:#fbe3a1}}img{{border-radius:6px}}.f{{border:1px solid #ccc;border-radius:8px;padding:.6em 1em;margin:.4em 0}}\n\
        </style></head><body>\n{body}</body></html>\n"
    )
}

/// Through Edge, which every Windows has and makes PDFs with text that can be selected.
fn make_pdf(title: &str, body: &str, to: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let missing = || std::io::Error::other(tr("Microsoft Edge is needed to make a PDF.", "Hace falta Microsoft Edge para crear un PDF."));
    let edge = ["ProgramFiles(x86)", "ProgramFiles"]
        .into_iter()
        .filter_map(|v| Some(PathBuf::from(std::env::var_os(v)?).join(r"Microsoft\Edge\Application\msedge.exe")))
        .find(|p| p.exists())
        .ok_or_else(missing)?;
    let folder = std::env::temp_dir().join(format!("velora-notes-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    let source = folder.join("note.html");
    std::fs::write(&source, page(title, body))?;
    let _ = std::fs::remove_file(to);
    // A profile of its own: with that of the user it would hand the work to a window that is open.
    let done = std::process::Command::new(edge)
        .args(["--headless", "--disable-gpu", "--no-first-run", "--no-pdf-header-footer", "--allow-file-access-from-files"])
        .arg(format!("--user-data-dir={}", folder.join("edge").display()))
        .arg(format!("--print-to-pdf={}", to.display()))
        .arg(format!("file:///{}", source.display().to_string().replace('\\', "/")))
        .creation_flags(NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let _ = std::fs::remove_dir_all(&folder);
    done?;
    if to.exists() { Ok(()) } else { Err(missing()) }
}

/// The first note, for who opens it for the first time.
fn welcome() -> Document {
    Document::from_text(
        tr(
            "# Welcome to Notes\n\nThe first line is the title. Everything is saved as you write.\n\n## Try it\n\n- [x] Open Notes\n- [ ] Write `[]` and a space for a list like this one\n- [ ] Write #something to give a note a tag\n- [ ] Paste a picture, or drop a file here\n- [ ] Write 12*3= and see what happens\n\n> The Aa button has titles, lists, quotes and the highlighter.",
            "# Te damos la bienvenida a Notes\n\nLa primera línea es el título. Todo se guarda mientras escribes.\n\n## Pruébalo\n\n- [x] Abrir Notes\n- [ ] Escribir `[]` y un espacio para una lista como esta\n- [ ] Escribir #algo para ponerle una etiqueta a una nota\n- [ ] Pegar una imagen o soltar aquí un archivo\n- [ ] Escribir 12*3= y ver qué pasa\n\n> El botón Aa tiene títulos, listas, citas y el resaltador.",
        ),
        true,
    )
}

impl App for Notes {
    fn dress(&self, _: &Window, view: &View) -> Result<()> {
        self.pictures.borrow_mut().clear();
        self.icons.borrow_mut().clear();
        self.paper.dress(&view.gfx, &view.theme, self.options.borrow().size.clamp(10.0, 32.0), view.scale)
    }

    fn moving(&self, w: &Window, elapsed: f32) -> bool {
        let s = w.scale();
        let h = w.client().1;
        let rooms = [h - (TITLE + 46.0) * s, self.paper_height(w), h - (TITLE + 44.0) * s];
        let mut moving = false;
        for (i, room) in rooms.into_iter().enumerate() {
            let limit = (self.length[i].get() - room).max(0.0);
            self.goal[i].set(self.goal[i].get().clamp(0.0, limit));
            self.scroll[i].set(self.glides[i].go(self.scroll[i].get().min(limit.max(0.0)), self.goal[i].get(), elapsed, 30.0, 0.5));
            moving |= self.scroll[i].get() != self.goal[i].get();
        }
        moving
    }

    fn pass(&self, w: &Window, view: &View, ui: &mut Ui) {
        let s = ui.s;
        let (cw, ch) = w.client();
        let whole = rect(0.0, 0.0, cw, ch);
        let colors = ui.t.colors.clone();
        let (side, list) = self.columns(w);
        self.hot.borrow_mut().clear();
        let sheet = RectF { left: side, top: 0.0, right: cw, bottom: ch };
        if side > 0.0 {
            self.folders(ui, view, w, RectF { top: TITLE * s, right: side, ..whole });
        }
        window::sheet(ui, sheet);
        // The names of the columns, in the title.
        let toggle = rect(if side > 0.0 { 8.0 * s } else { side + 8.0 * s }, 5.0 * s, 36.0 * s, 34.0 * s);
        window::leave_sheet(ui, whole);
        if self.icon(ui, "\u{E90C}", tr("Folders", "Carpetas"), toggle, false, true) {
            self.want(Action::Sidebar);
        }
        if side > 0.0 {
            ui.text(tr("Notes", "Notas"), &ui.fonts.small, rect(50.0 * s, 0.0, side - 50.0 * s, TITLE * s), colors.text_secondary, Align::Left);
        }
        let left = side + if side > 0.0 { 20.0 * s } else { 52.0 * s };
        ui.text(&self.shelf_name(), &ui.fonts.strong, rect(left, 0.0, list - left - 84.0 * s, TITLE * s), colors.text, Align::Left);
        let gallery = self.options.borrow().gallery;
        if self.icon(ui, if gallery { "\u{E8FD}" } else { "\u{ECA5}" }, if gallery { tr("As a list", "Como lista") } else { tr("As pages", "Como páginas") }, rect(list - 80.0 * s, 5.0 * s, 34.0 * s, 34.0 * s), false, true) {
            self.want(Action::Gallery);
        }
        if self.icon(ui, "\u{E8CB}", tr("Order", "Orden"), rect(list - 44.0 * s, 5.0 * s, 34.0 * s, 34.0 * s), false, true) {
            self.want(Action::Sort);
        }
        self.notes(ui, view, w, RectF { left: side, top: TITLE * s, right: list, bottom: ch });
        ui.fill(rect(list, 0.0, s.floor().max(1.0), ch), 0.0, colors.stroke);
        let editor = RectF { left: list, ..whole };
        self.toolbar(ui, editor, cw - velora_core::frame::BUTTONS * s);
        ui.fill(rect(list, TITLE * s - s.floor().max(1.0), cw - list, s.floor().max(1.0)), 0.0, colors.stroke);
        self.editor(ui, view, w, RectF { top: TITLE * s, ..editor });
        // The note that is being carried.
        if let Some(carry) = self.carry.borrow().as_ref().filter(|c| c.moved) {
            let title = self.library.borrow().find(&carry.id).map(|c| c.title.clone()).unwrap_or_default();
            let wide = (ui.measure(&title, &ui.fonts.text) + 28.0 * s).clamp(80.0 * s, 240.0 * s);
            let at = rect(ui.pointer.0 + 10.0 * s, ui.pointer.1 + 8.0 * s, wide, 32.0 * s);
            ui.fill(at, 6.0, ui.t.window.solid());
            ui.stroke(at, 6.0, colors.accent);
            ui.text(&title, &ui.fonts.text, inset(at, 10.0 * s, 0.0), colors.text, Align::Left);
        }
        // What the symbol under the mouse is called.
        self.tips.draw(ui, whole);
    }

    fn act(&self, w: &Rc<Window>) {
        // Carrying a note begins when the mouse really moves.
        let held = key_down(VK_LBUTTON.0) && w.active.get().is_some();
        let now = w.pointer.get();
        let mut let_go = None;
        if let Some(carry) = self.carry.borrow_mut().as_mut() {
            if (now.0 - carry.from.0).hypot(now.1 - carry.from.1) > 8.0 * w.scale() {
                carry.moved = true;
            }
            if !held {
                let_go = Some((carry.id.clone(), carry.moved));
            }
        }
        for action in self.actions.take() {
            self.run(w, action);
        }
        if let Some((note, moved)) = let_go {
            self.carry.replace(None);
            let (side, _) = self.columns(w);
            if moved && now.0 < side {
                let s = w.scale();
                let row = ((now.1 - (TITLE + 4.0) * s + self.scroll[FOLDERS].get()) / (ROW * s)).floor() as isize;
                let to = {
                    let library = self.library.borrow();
                    // The first two are all of them and those without a folder.
                    match row {
                        1 => Some(None),
                        n if n > 1 => library.tree().get(n as usize - 2).map(|(f, _)| Some(f.id.clone())),
                        _ => None,
                    }
                };
                if let Some(folder) = to {
                    self.save();
                    self.library.borrow_mut().change(&note, |c| c.folder = folder);
                    self.refresh();
                }
            }
        }
    }

    fn key(&self, w: &Rc<Window>, key: VIRTUAL_KEY) -> bool {
        let (ctrl, shift, alt) = (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0), key_down(VK_MENU.0));
        let on_paper = self.focus.get() == Focus::Paper;
        if ctrl && !alt {
            let format = |style: Style| {
                self.style(w, style);
                true
            };
            match key {
                VK_N if shift => return { self.run(w, Action::NewFolder); true },
                VK_N => return { self.create(w); true },
                VK_F if shift => return { self.run(w, Action::Focus(Focus::Search)); self.search.borrow_mut().select_all(); true },
                VK_F => return { self.open_panel(Panel::Find); self.look_for(true); w.light(); true },
                VK_S => return { self.save(); true },
                VK_T if shift => return format(Style::Title),
                VK_H if shift => return format(Style::Heading),
                VK_J if shift => return format(Style::Subheading),
                VK_B if shift => return format(Style::Body),
                VK_M if shift => return format(Style::Mono),
                VK_L if shift => return format(Style::Check(false)),
                VK_7 if shift => return format(Style::Bullet),
                VK_8 if shift => return format(Style::Dash),
                VK_9 if shift => return format(Style::Number),
                VK_OEM_7 if shift => return format(Style::Quote),
                VK_X if shift => return { self.look(w, 3); true },
                VK_B => return { self.look(w, 0); true },
                VK_I => return { self.look(w, 1); true },
                VK_U => return { self.look(w, 2); true },
                VK_K => return { self.run(w, Action::Link); true },
                VK_Z if on_paper => return { self.run(w, if shift { Action::Redo } else { Action::Undo }); true },
                VK_Y if on_paper => return { self.run(w, Action::Redo); true },
                VK_A if on_paper => return {
                    if let Some(open) = self.open.borrow_mut().as_mut() {
                        open.document.select_all();
                    }
                    true
                },
                VK_C | VK_INSERT if on_paper => return { self.copy(w); true },
                VK_X if on_paper => return {
                    if self.copy(w) {
                        self.edit(w, |d| d.delete_chosen());
                    }
                    true
                },
                VK_V if on_paper => return { self.paste(w, shift); true },
                VK_OEM_PLUS | VK_ADD | VK_OEM_MINUS | VK_SUBTRACT => {
                    let more = matches!(key, VK_OEM_PLUS | VK_ADD);
                    let size = (self.options.borrow().size + if more { 1.0 } else { -1.0 }).clamp(10.0, 32.0);
                    config::set("notes.size", size.into());
                    return true;
                }
                VK_OEM_6 if on_paper => return { self.edit(w, |d| d.tab(false)); true },
                VK_OEM_4 if on_paper => return { self.edit(w, |d| d.tab(true)); true },
                _ => {}
            }
        }
        if key == VK_F3 {
            self.find_next(w, !shift);
            return true;
        }
        match self.focus.get() {
            Focus::Paper if self.is_locked_out() => false,
            Focus::Paper => {
                if key == VK_ESCAPE && self.panel.get().is_some() {
                    self.close_panel();
                    return true;
                }
                self.paper_key(w, key)
            }
            Focus::List => match key {
                VK_UP | VK_DOWN => {
                    self.move_list(w, key == VK_DOWN);
                    true
                }
                VK_DELETE | VK_BACK => {
                    let id = self.open.borrow().as_ref().map(|o| o.id.clone());
                    if let Some(id) = id {
                        self.delete(w, &id);
                    }
                    true
                }
                VK_RETURN | VK_TAB | VK_RIGHT => {
                    self.focus.set(if self.is_locked_out() { Focus::Panel(0) } else { Focus::Paper });
                    w.light();
                    true
                }
                _ => false,
            },
            Focus::Search => match key {
                VK_ESCAPE => {
                    self.search.borrow_mut().clear();
                    self.found.borrow_mut().clear();
                    self.focus.set(Focus::List);
                    self.refresh();
                    true
                }
                VK_DOWN | VK_RETURN => {
                    self.refresh();
                    self.focus.set(Focus::List);
                    self.move_list(w, true);
                    true
                }
                _ => {
                    let change = self.search.borrow_mut().key(key, w.hwnd);
                    if change == Some(Change::Edited) {
                        w.set_timer(TIMER_SEARCH, 180);
                    }
                    w.light();
                    change.is_some()
                }
            },
            Focus::Panel(i) => {
                let count = match self.panel.get() {
                    Some(Panel::Find) => 2,
                    Some(Panel::NewPassword) => 3,
                    _ => 1,
                };
                match key {
                    VK_ESCAPE => self.close_panel(),
                    VK_TAB => self.focus.set(Focus::Panel((i + if shift { count - 1 } else { 1 }) % count)),
                    VK_RETURN if self.panel.get() == Some(Panel::Find) && i == 0 => self.find_next(w, !shift),
                    VK_RETURN if self.panel.get() == Some(Panel::Find) => self.run(w, Action::ReplaceAll),
                    VK_RETURN if i + 1 < count && self.panel.get() == Some(Panel::NewPassword) => self.focus.set(Focus::Panel(i + 1)),
                    VK_RETURN => self.accept_panel(w),
                    _ => {
                        let change = self.fields.borrow_mut()[i].key(key, w.hwnd);
                        if change == Some(Change::Edited) && self.panel.get() == Some(Panel::Find) && i == 0 {
                            self.look_for(true);
                        }
                        w.light();
                        return change.is_some();
                    }
                }
                w.light();
                true
            }
            Focus::Name => {
                match key {
                    VK_ESCAPE => self.end_rename(false),
                    VK_RETURN | VK_TAB => self.end_rename(true),
                    _ => {
                        let mut renaming = self.renaming.borrow_mut();
                        let Some(renaming) = renaming.as_mut() else { return false };
                        w.light();
                        return renaming.text.key(key, w.hwnd).is_some();
                    }
                }
                true
            }
        }
    }

    fn typed(&self, w: &Rc<Window>, unit: u16) {
        let (ctrl, alt) = (key_down(VK_CONTROL.0), key_down(VK_MENU.0));
        if (ctrl && !alt) || (unit < 32) || unit == 127 {
            return;
        }
        match self.focus.get() {
            Focus::Paper => {
                // The two halves of a picture come one after another.
                thread_local! { static HALF: Cell<u16> = const { Cell::new(0) }; }
                if (0xD800..0xDC00).contains(&unit) {
                    return HALF.set(unit);
                }
                let half = HALF.replace(0);
                let units = if (0xDC00..0xE000).contains(&unit) { vec![half, unit] } else { vec![unit] };
                let text = String::from_utf16_lossy(&units);
                self.edit(w, |d| d.write(&text));
                if text == "=" && self.options.borrow().sums {
                    self.edit(w, |d| {
                        let head = d.span.head;
                        let answer = d.line(head).and_then(|l| sum(&String::from_utf16_lossy(&l.units()[..head.at])));
                        if let Some(answer) = answer {
                            let look = d.look_here();
                            d.set_look(|l| l.mark = 3);
                            d.write(&answer);
                            d.set_look(|l| *l = look);
                        }
                    });
                }
                if text == ">" {
                    let twice = self.open.borrow().as_ref().is_some_and(|o| {
                        let head = o.document.span.head;
                        o.document.line(head).is_some_and(|l| head.at >= 2 && l.units()[head.at - 2..head.at] == [b'>' as u16; 2])
                    });
                    if twice {
                        let at = {
                            let view = w.view();
                            let open = self.open.borrow();
                            let (Some(view), Some(open)) = (view.as_ref(), open.as_ref()) else { return };
                            let r = self.paper.caret(&view.gfx, &open.document, open.document.span.head);
                            let (left, top, _) = self.sheet.get();
                            (left + r.left, top + r.bottom - self.scroll[PAPER].get() + 4.0)
                        };
                        if let Some((address, title)) = self.choose_note(w, at) {
                            self.edit(w, |d| {
                                d.back(false);
                                d.back(false);
                                d.set_link(&address, &title);
                            });
                        }
                    }
                }
            }
            Focus::List => {}
            Focus::Search => {
                if self.search.borrow_mut().typed(unit) {
                    w.set_timer(TIMER_SEARCH, 180);
                    w.light();
                }
            }
            Focus::Panel(i) => {
                let changed = self.fields.borrow_mut()[i].typed(unit);
                if changed {
                    self.trouble.borrow_mut().clear();
                    if self.panel.get() == Some(Panel::Find) && i == 0 {
                        self.look_for(true);
                    }
                    w.light();
                }
            }
            Focus::Name => {
                if let Some(renaming) = self.renaming.borrow_mut().as_mut() {
                    renaming.text.typed(unit);
                    w.light();
                }
            }
        }
    }

    fn wheel(&self, w: &Rc<Window>, turns: f32, _: bool) {
        if key_down(VK_CONTROL.0) {
            let size = (self.options.borrow().size + turns.signum()).clamp(10.0, 32.0);
            config::set("notes.size", size.into());
            return;
        }
        let (side, list) = self.columns(w);
        let x = w.pointer.get().0;
        let which = if x < side { FOLDERS } else if x < list { LISTS } else { PAPER };
        self.goal[which].set((self.goal[which].get() - turns * 96.0 * w.scale()).max(0.0));
        w.wake();
    }

    fn menu(&self, w: &Rc<Window>, at: (f32, f32)) {
        let (side, list) = self.columns(w);
        let s = w.scale();
        if at.1 < TITLE * s {
            return;
        }
        if at.0 >= list {
            if self.open.borrow().is_some() && !matches!(self.panel.get(), Some(Panel::Password | Panel::NewPassword)) && *self.shelf.borrow() != Shelf::Deleted {
                self.focus.set(Focus::Paper);
                self.paper_menu(w, at);
            }
            return;
        }
        if at.0 < side {
            let row = ((at.1 - (TITLE + 4.0) * s + self.scroll[FOLDERS].get()) / (ROW * s)).floor() as isize;
            let folder = usize::try_from(row - 2).ok().and_then(|n| self.library.borrow().tree().get(n).map(|(f, _)| f.id.clone()));
            match folder {
                Some(id) => self.folder_menu(w, &id, at),
                None => {
                    let deleted = self.library.borrow().cards.iter().filter(|c| c.deleted.is_some()).map(|c| c.id.clone()).collect::<Vec<_>>();
                    let after = 2 + self.library.borrow().tree().len() as isize;
                    if row == after && !deleted.is_empty() {
                        let mut menu = Flyout::new();
                        menu.item(1, '\u{E74D}', tr("Empty it", "Vaciar"));
                        let yes = w.show_menu(&menu, at) == Some(1)
                            && w.ask(&Question {
                                glyph: '\u{E74D}',
                                title: tr("Delete all these notes for ever?", "¿Eliminar todas estas notas para siempre?"),
                                text: tr("They cannot be recovered afterwards.", "Después no se podrán recuperar."),
                                accept: tr("Delete", "Eliminar"),
                                danger: true,
                            });
                        if yes {
                            self.leave();
                            deleted.iter().for_each(|id| self.library.borrow_mut().destroy(id));
                            self.run(w, Action::Shelf(Shelf::All));
                        }
                    }
                }
            }
            return;
        }
        // The note under the mouse, asking the list itself.
        w.pointer.set(at);
        let found = {
            let view = w.view();
            let Some(view) = view.as_ref() else { return };
            self.actions.borrow_mut().clear();
            let mut pick = None;
            for event in [Event::Press, Event::Release] {
                let mut ui = Ui { gfx: &view.gfx, t: &view.theme, fonts: &view.fonts, s, canvas: None, pointer: at, event, active: &w.active, clip: rect(0.0, 0.0, w.client().0, w.client().1) };
                self.pass(w, view, &mut ui);
                for action in self.actions.take() {
                    if let Action::Open(id) = action {
                        pick = Some(id);
                    }
                }
            }
            w.active.set(None);
            pick
        };
        self.carry.replace(None);
        if let Some(id) = found {
            self.show(&id);
            self.note_menu(w, &id, at);
        }
    }

    fn double_click(&self, _: &Rc<Window>, _: (f32, f32)) -> bool {
        // Counted by the paper itself, which also knows three.
        false
    }

    fn timer(&self, w: &Rc<Window>, id: usize) {
        w.stop_timer(id);
        match id {
            TIMER_SAVE => self.save(),
            TIMER_SEARCH => {
                self.goal[LISTS].set(0.0);
                self.refresh();
            }
            _ => {}
        }
        w.invalidate();
    }

    fn message(&self, w: &Rc<Window>, msg: u32, wp: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            MSG_NEWS => {
                let News::Picture(path, pixels) = *unsafe { Box::from_raw(l.0 as *mut News) };
                let bitmap = w.view().as_ref().zip(pixels).and_then(|(v, p)| v.gfx.bitmap(&p).ok());
                self.pictures.borrow_mut().insert(path, bitmap);
                w.invalidate();
            }
            WM_DROPFILES => {
                let drop = HDROP(wp.0 as *mut _);
                let files = unsafe { files_of(drop) };
                let mut p = Default::default();
                unsafe {
                    let _ = DragQueryPoint(drop, &mut p);
                    DragFinish(drop);
                }
                let (_, list) = self.columns(w);
                if (p.x as f32) < list {
                    self.import(w, &files);
                } else {
                    // Where they were let go.
                    let (x, y) = self.paper_point(p.x as f32, p.y as f32);
                    if let (Some(view), Some(open)) = (w.view().as_ref(), self.open.borrow_mut().as_mut()) {
                        let to = self.paper.hit(&view.gfx, &open.document, x, y);
                        open.document.go(to, false);
                    }
                    self.bring_files(w, &files);
                }
                w.invalidate();
            }
            m if m == velora_core::ipc::config_message() => return None,
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn asked(&self, w: &Rc<Window>, words: &str) {
        match words.trim() {
            "--new" => self.create(w),
            "" => {}
            path if Path::new(path).is_file() => self.import(w, &[PathBuf::from(path)]),
            _ => {}
        }
    }

    fn focused(&self, w: &Rc<Window>, on: bool) {
        self.has_keyboard.set(on);
        if !on {
            self.save();
        }
        w.invalidate();
    }

    fn may_close(&self, _: &Rc<Window>) -> bool {
        self.end_rename(true);
        self.leave();
        true
    }

    fn is_caption(&self, _: &Window, at: (f32, f32)) -> bool {
        !self.hot.borrow().iter().any(|r| gfx::contains(r, at.0, at.1))
    }

    fn pointer(&self, w: &Window) -> Option<PCWSTR> {
        let (x, y) = w.pointer.get();
        let (_, list) = self.columns(w);
        if x < list + 6.0 * w.scale() || y < TITLE * w.scale() || matches!(self.panel.get(), Some(Panel::Password | Panel::NewPassword)) || self.carry.borrow().as_ref().is_some_and(|c| c.moved) {
            return None;
        }
        let view = w.view();
        let open = self.open.borrow();
        let (view, open) = (view.as_ref()?, open.as_ref()?);
        let (px, py) = self.paper_point(x, y);
        if x > w.client().0 - 14.0 * w.scale() {
            return None;
        }
        if self.resizing.get().is_some() || self.paper.grip_at(&open.document, px, py).is_some() {
            return Some(IDC_SIZENWSE);
        }
        if self.paper.check_at(&open.document, px, py).is_some() {
            return Some(IDC_HAND);
        }
        if self.paper.object_at(&open.document, px, py).is_some() {
            return None;
        }
        let link = self.paper.is_over_text(&view.gfx, &open.document, px, py).is_some_and(|p| open.document.link_at(p).is_some());
        Some(if link { IDC_HAND } else { IDC_IBEAM })
    }

    fn configured(&self, w: &Window) {
        let new = Config::load().notes;
        let old = self.options.replace(new.clone());
        if new.folder != old.folder {
            self.leave();
            self.library.replace(Library::open(library::default_place()));
            self.texts.borrow_mut().clear();
        }
        if new.size != old.size
            && let Some(view) = &*w.view()
        {
            let _ = self.paper.dress(&view.gfx, &view.theme, new.size.clamp(10.0, 32.0), view.scale);
        }
        self.refresh();
    }
}

impl Notes {
    /// Texts from elsewhere, each one as a note.
    fn import(&self, w: &Rc<Window>, files: &[PathBuf]) {
        let folder = match &*self.shelf.borrow() {
            Shelf::Folder(folder) => folder.clone(),
            _ => None,
        };
        let mut last = None;
        for path in files {
            let end = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            const MOST: u64 = 4 << 20;
            if !["txt", "md", "markdown", "text"].contains(&end.as_str()) || std::fs::metadata(path).is_ok_and(|m| m.len() > MOST) {
                continue;
            }
            let Ok(data) = std::fs::read(path) else { continue };
            let text = String::from_utf8_lossy(&data).into_owned();
            let document = Document::from_text(&text, end.starts_with('m'));
            last = Some(self.library.borrow_mut().create(folder.clone(), &document));
        }
        self.refresh();
        if let Some(id) = last {
            self.show(&id);
        }
        w.invalidate();
    }
}

pub fn run() {
    window::run(KIND, |w| Rc::new(Notes::new(w)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_are_worked_out_when_they_are_sums() {
        for (text, answer) in [
            ("12*3=", Some("36")), ("Total: 10 + 2,5 =", Some("12,5")), ("0.1+0.2=", Some("0.3")), ("1,200.50+1=", Some("1201.5")), ("(2+3)×4=", Some("20")), ("10/4=", Some("2.5")),
            ("2^10=", Some("1024")), ("a=", None), ("5=", None), ("-5=", None), ("1/0=", None), ("x+1=", None), ("2024-12-28 a=", None), ("7-7=", Some("0")),
        ] {
            assert_eq!(sum(text).as_deref(), answer, "{text}");
        }
    }

    #[test]
    fn the_clipboard_knows_where_each_part_is() {
        let html = String::from_utf8(clip_html("<p>ñ</p>")).unwrap();
        let number = |name: &str| html.split(name).nth(1).unwrap()[..10].parse::<usize>().unwrap();
        assert_eq!(&html.as_bytes()[number("StartFragment:")..number("EndFragment:")], "<p>ñ</p>".as_bytes());
        assert!(html[number("StartHTML:")..].starts_with("<html>"));
        assert!(html[..number("EndHTML:")].ends_with("</html>"));
    }

    #[test]
    fn days_are_in_their_group() {
        let time = now();
        let today = day_of(time);
        assert_eq!(group(time, today), tr("Today", "Hoy"));
        assert_eq!(group(time - DAY, today), tr("Yesterday", "Ayer"));
        assert_eq!(group(time - 5 * DAY, today), tr("Previous 7 days", "7 días anteriores"));
        assert_eq!(group(time - 20 * DAY, today), tr("Previous 30 days", "30 días anteriores"));
        assert_eq!(group(time - 800 * DAY, today).len(), 4);
    }

    #[test]
    fn the_first_note_uses_what_it_talks_about() {
        let d = welcome();
        assert!(d.blocks().iter().filter(|b| matches!(&***b, Block::Line(l) if matches!(l.style, Style::Check(_)))).count() == 5);
        assert!(!d.tags().is_empty() && !d.summary().0.is_empty());
    }
}
