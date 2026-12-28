//! The window of a document: what is open, what is done with the mouse and the keys, and how it all goes together. What
//! is around the pages is in [`crate::bars`], and what is done with files in [`crate::files`].

use crate::cards::Card;
use crate::engine::{self, Engine, Key, Shows, Want};
use crate::geometry::{Affine, Point, inside, size, span};
use crate::marks::{Form, Mark, NOTE, Side as Align, Tint};
use crate::orders::{Order, Side, Tool, pressed};
use crate::pdf::{About, Change, Content, Entry, Target, Touch};
use crate::picture::{self, Shape};
use crate::sheet::{BLANK, Leaf, Page, Story, moved};
use crate::skin::Skin;
use crate::stage::Stage;
use crate::store::{Store, Style};
use crate::text::{self, Selection};
use crate::view::{Mode, Zoom};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use velora_core::anim::{Clock, Glide};
use velora_core::backdrop::{Monitor, monitors};
use velora_core::config::{Config, PreviewOptions};
use velora_core::field::Field;
use velora_core::gfx::{self, Canvas, Pixels, RectF, contains, rect};
use velora_core::i18n::{spanish, tr};
use velora_core::theme::Color;
use velora_core::ui::{Event, Ui};
use velora_core::win::*;
use velora_core::{clipboard, frame, ipc, log, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

/// Must not start with "Velora.", which marks shell surfaces that are not applications.
pub const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("VeloraPreviewDev") } else { w!("VeloraPreview") };
/// On each window, a number that stands for its file.
const FILE_MARK: PCWSTR = w!("Velora.Preview.File");

const TIMER_REBUILD: usize = 1;
const TIMER_BLINK: usize = 2;
const TIMER_FIND: usize = 3;
const TIMER_READ: usize = 4;
const TIMER_PLAY: usize = 5;
const TIMER_SLIDES: usize = 6;
const TIMER_HINT: usize = 7;

/// Device-independent pixels.
pub const TITLE: f32 = 52.0;
pub const MARKUP: f32 = 46.0;
pub const PANEL: f32 = 290.0;

pub enum Kind {
    Pdf,
    Picture(Shape),
}

/// A file that pages come from.
pub struct Source {
    pub path: PathBuf,
    pub kind: Kind,
}

/// A text being written.
pub struct Typing {
    pub page: usize,
    pub index: usize,
    pub field: Field,
}

/// What is being looked for.
#[derive(Default)]
pub struct Found {
    pub what: Vec<char>,
    /// Page, and from which letter to which.
    pub list: Vec<(usize, usize, usize)>,
    pub at: Option<usize>,
    /// Pages looked at so far.
    pub seen: HashSet<usize>,
}

/// What the button that is held is doing.
#[derive(Clone, Debug, Default)]
pub enum Press {
    #[default]
    None,
    /// Something of the bars.
    Bars,
    Text { by: u8, from: (usize, usize) },
    Area { page: usize, from: Point },
    MoveArea { page: usize, before: RectF, from: Point },
    PullArea { page: usize, fixed: Point, across: bool, down: bool },
    Draw { page: usize, from: Point },
    Pen { page: usize, points: Vec<Point> },
    MoveMark { page: usize, index: usize, before: Box<Mark>, from: Point },
    Pull { page: usize, index: usize, handle: usize, before: Box<Mark> },
    Pan { from: Point, scroll: Point },
    Form { page: usize },
    Link(Target),
    Thumb { index: usize, from: Point, only: bool },
    Drag { to: usize },
    SideEdge,
    /// The colour from which others are measured, and how far they may be.
    Alpha { page: usize, from: Point, mask: Option<Arc<Vec<bool>>> },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Panel {
    #[default]
    None,
    Inspector,
    Colours,
}

/// A GIF that is moving.
pub struct Playing {
    pub frames: Vec<(Arc<Pixels>, u32)>,
    pub at: usize,
    pub on: bool,
}

/// The parts of the window, in its pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct Areas {
    pub title: RectF,
    pub markup: Option<RectF>,
    pub side: Option<RectF>,
    pub stage: RectF,
    pub panel: Option<RectF>,
}

/// How the window was before filling the screen.
#[derive(Clone, Copy)]
struct Windowed {
    style: isize,
    place: WINDOWPLACEMENT,
    page: usize,
    mode: Mode,
    wish: Zoom,
    scroll: Point,
}

pub struct Window {
    pub hwnd: HWND,
    pub buttons: frame::Buttons,
    pub skin: RefCell<Option<Rc<Skin>>>,
    pub engine: Engine<Window>,
    pub stage: Stage,
    pub options: RefCell<PreviewOptions>,
    pub store: RefCell<Store>,
    pub sources: RefCell<Vec<Source>>,
    pub story: RefCell<Story>,
    pub contents: RefCell<HashMap<Leaf, Rc<Content>>>,
    asked: RefCell<HashSet<Leaf>>,
    /// Pictures and scanned pages whose text was read, or tried.
    reading: RefCell<HashSet<Leaf>>,
    decoding: RefCell<HashSet<Leaf>>,
    /// Why a page cannot be seen.
    pub trouble: RefCell<HashMap<Leaf, String>>,
    pub outline: RefCell<Vec<Entry>>,
    pub labels: RefCell<Vec<Option<String>>>,
    pub about: RefCell<About>,
    pub facts: RefCell<Vec<(String, String)>>,

    pub side: Cell<Side>,
    side_before: Cell<Side>,
    pub side_width: Cell<f32>,
    pub side_scroll: Cell<f32>,
    pub side_goal: Cell<f32>,
    side_glide: Glide,
    pub side_length: Cell<f32>,
    /// Pages chosen at the side, by what they are and not by where they are.
    pub picked: RefCell<BTreeSet<u32>>,
    pub panel: Cell<Panel>,
    pub card: RefCell<Option<Card>>,
    pub markup: Cell<bool>,
    pub tool: Cell<Tool>,
    pub style: RefCell<Style>,

    /// A mark: the page and which one of it.
    pub chosen: Cell<Option<(usize, usize)>>,
    /// The same for what others wrote.
    pub remark: Cell<Option<(usize, usize)>>,
    pub typing: RefCell<Option<Typing>>,
    pub selection: Cell<Option<Selection>>,
    /// In the page as it is seen.
    pub area: Cell<Option<(usize, RectF)>>,
    /// What is being drawn.
    pub draft: RefCell<Option<(usize, Mark)>>,
    form: Cell<Option<usize>>,
    form_leaf: Cell<Option<Leaf>>,
    pub press: RefCell<Press>,
    clicks: Cell<(u8, Point)>,
    clicked: Cell<Option<Instant>>,

    pub search: RefCell<Field>,
    pub searching: Cell<bool>,
    pub found: RefCell<Found>,
    back: RefCell<Vec<(usize, Point)>>,
    forward: RefCell<Vec<(usize, Point)>>,

    pub pointer: Cell<Point>,
    pub active: Cell<Option<u64>>,
    pub lit: Cell<bool>,
    pub clock: Clock,
    /// What the pointer rests on, and since when.
    pub hint: RefCell<Option<(String, RectF)>>,
    pub hint_since: Cell<Option<Instant>>,
    asked_for: RefCell<(Vec<Key>, usize)>,
    pub loupe: Cell<bool>,
    /// Style and place it had, while it fills the screen.
    full: Cell<Option<Windowed>>,
    pub slides: Cell<bool>,
    pub playing: RefCell<Option<Playing>>,
    pub busy: RefCell<Option<&'static str>>,
    pub stamp: Cell<Option<std::time::SystemTime>>,
    ready: Cell<bool>,
    /// What opens below a button, and which one.
    pub pop: Cell<Option<(crate::bars::Pop, RectF)>>,
    /// Buttons of the bar above, which do not move the window.
    pub spots: RefCell<Vec<RectF>>,
    pub picked_last: Cell<Option<usize>>,
    /// Pictures of the same folder, and how many there are to go through.
    pub siblings: RefCell<Vec<PathBuf>>,
    pub neighbours: Cell<usize>,
    /// What to do once the changes are saved, or let go.
    pub after: RefCell<Option<crate::files::After>>,
    pub kept: RefCell<Option<Mark>>,
    pub histograms: RefCell<HashMap<(Leaf, usize), Rc<crate::tone::Histogram>>>,
    pub stain: RefCell<Option<(usize, gfx::Bitmap)>>,
    /// Of the document, to open it again.
    pub password: RefCell<Option<String>>,
    /// As it was when it began to be saved.
    saving: RefCell<Option<crate::sheet::State>>,
}

fn middle(r: &RectF) -> Point {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}

impl Shows for Window {
    fn drawn(&self, key: Key, pixels: Pixels) {
        if let Some(skin) = self.skin() {
            self.stage.drawn(&skin.gfx, key, &pixels);
            self.invalidate();
        }
    }

    fn form_changed(&self, written: bool) {
        let Some(leaf) = self.form_leaf.get() else { return };
        self.stage.outdated(leaf);
        if written {
            self.story.borrow_mut().wrote();
        }
        self.invalidate();
    }
}

impl Window {
    pub fn open(files: Vec<PathBuf>) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let area = RECT { left: 100, top: 100, right: 1000, bottom: 700 };
        let hwnd = create_window(CLASS, "Preview", WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, area, None)?;
        let store = Store::load();
        let options = Config::load().preview;
        let window = Rc::new(Self {
            hwnd,
            buttons: frame::Buttons::default(),
            skin: RefCell::default(),
            engine: Engine::new(hwnd),
            stage: Stage::default(),
            side_width: Cell::new(store.side_width.unwrap_or(200.0)),
            style: RefCell::new(store.style.clone()),
            options: RefCell::new(options),
            store: RefCell::new(store),
            sources: RefCell::default(),
            story: RefCell::default(),
            contents: RefCell::default(),
            asked: RefCell::default(),
            reading: RefCell::default(),
            decoding: RefCell::default(),
            trouble: RefCell::default(),
            outline: RefCell::default(),
            labels: RefCell::default(),
            about: RefCell::default(),
            facts: RefCell::default(),
            side: Cell::default(),
            side_before: Cell::default(),
            side_scroll: Cell::default(),
            side_goal: Cell::default(),
            side_glide: Glide::default(),
            side_length: Cell::default(),
            picked: RefCell::default(),
            panel: Cell::default(),
            card: RefCell::default(),
            markup: Cell::default(),
            tool: Cell::default(),
            chosen: Cell::default(),
            remark: Cell::default(),
            typing: RefCell::default(),
            selection: Cell::default(),
            area: Cell::default(),
            draft: RefCell::default(),
            form: Cell::default(),
            form_leaf: Cell::default(),
            press: RefCell::default(),
            clicks: Cell::default(),
            clicked: Cell::default(),
            search: RefCell::default(),
            searching: Cell::default(),
            found: RefCell::default(),
            back: RefCell::default(),
            forward: RefCell::default(),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            lit: Cell::new(true),
            clock: Clock::default(),
            hint: RefCell::default(),
            hint_since: Cell::default(),
            asked_for: RefCell::default(),
            loupe: Cell::default(),
            full: Cell::default(),
            slides: Cell::default(),
            playing: RefCell::default(),
            busy: RefCell::default(),
            stamp: Cell::default(),
            ready: Cell::default(),
            pop: Cell::default(),
            spots: RefCell::default(),
            picked_last: Cell::default(),
            siblings: RefCell::default(),
            neighbours: Cell::default(),
            after: RefCell::default(),
            kept: RefCell::default(),
            histograms: RefCell::default(),
            stain: RefCell::default(),
            password: RefCell::default(),
            saving: RefCell::default(),
        });
        window.stage.mode.set(match window.options.borrow().pages.as_str() {
            "single" => Mode::Single,
            "double" => Mode::Double,
            _ => Mode::Continuous,
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(window.clone()) as isize);
            frame::apply(hwnd);
            DragAcceptFiles(hwnd, true);
        }
        window.build()?;
        window.first_size();
        window.arrange();
        if !files.is_empty() {
            window.load(files);
        }
        unsafe {
            let how = if window.store.borrow().maximized { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL };
            let _ = ShowWindow(hwnd, how);
            let _ = SetForegroundWindow(hwnd);
            SetTimer(Some(hwnd), TIMER_BLINK, 530, None);
        }
        Ok(window)
    }

    fn first_size(&self) {
        let monitor = self.monitor();
        let (m, s) = (monitor.rect, monitor.scale);
        let kept = self.store.borrow().window.filter(|k| {
            let r = RECT { left: k[0], top: k[1], right: k[0] + k[2], bottom: k[1] + k[3] };
            k[2] > 300 && k[3] > 200 && monitors().iter().any(|m| overlap(&m.rect, &r))
        });
        let (w, h) = (((1120.0 * s) as i32).min(width(&m) * 9 / 10), ((900.0 * s) as i32).min(height(&m) * 85 / 100));
        let mut place = kept.unwrap_or([m.left + (width(&m) - w) / 2, m.top + (height(&m) - h) / 2, w, h]);
        // Later windows do not cover earlier ones exactly.
        let others = windows_open().len().saturating_sub(1) as i32;
        let step = (28.0 * s) as i32 * (others % 6);
        place[0] += step;
        place[1] += step;
        let _ = unsafe { SetWindowPos(self.hwnd, None, place[0], place[1], place[2], place[3], SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    pub fn monitor(&self) -> Monitor {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let all = monitors();
        let inside = |m: &&Monitor| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom;
        all.iter().find(inside).or(all.first()).copied().unwrap_or(Monitor { rect: r, scale: 1.0, primary: true })
    }

    pub fn client(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        (r.right, r.bottom)
    }

    pub fn skin(&self) -> Option<Rc<Skin>> {
        self.skin.borrow().clone()
    }

    pub fn s(&self) -> f32 {
        frame::scale(self.hwnd)
    }

    pub fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Something will move.
    pub fn wake(&self) {
        self.clock.wake();
        self.invalidate();
    }

    fn rebuild_in(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, ms, None) };
    }

    fn build(&self) -> Result<()> {
        self.skin.replace(None);
        let skin = Skin::new(self.hwnd, self.client())?;
        self.stage.forget_bitmaps(&skin.gfx);
        self.asked_for.replace(Default::default());
        self.skin.replace(Some(Rc::new(skin)));
        self.arrange();
        self.invalidate();
        Ok(())
    }

    fn reload(&self) {
        self.options.replace(Config::load().preview);
        let theme = velora_core::theme::Theme::load(velora_core::theme::Surface::App);
        if self.skin().is_some_and(|s| s.theme != theme) {
            self.rebuild_in(50);
        }
        self.invalidate();
    }

    // What there is.

    pub fn pages(&self) -> Vec<Rc<Page>> {
        self.story.borrow().now().pages.clone()
    }

    pub fn page(&self, index: usize) -> Option<Rc<Page>> {
        self.story.borrow().page(index).cloned()
    }

    pub fn is_pdf(&self) -> bool {
        self.sources.borrow().first().is_some_and(|s| matches!(s.kind, Kind::Pdf))
    }

    pub fn is_empty(&self) -> bool {
        self.sources.borrow().is_empty()
    }

    /// The file that is saved: that of the document, or that of the picture that is seen.
    pub fn file(&self) -> Option<PathBuf> {
        let sources = self.sources.borrow();
        let index = if self.is_pdf() { 0 } else { self.page(self.stage.current())?.leaf.source as usize };
        sources.get(index).map(|s| s.path.clone())
    }

    pub fn content(&self, page: &Page) -> Option<Rc<Content>> {
        self.contents.borrow().get(&page.leaf).cloned()
    }

    /// What is written on a page by Velora.
    pub fn marks(&self, page: &Page) -> Arc<Vec<Mark>> {
        page.marks.clone().unwrap_or_else(|| self.content(page).map_or_else(Arc::default, |c| Arc::new(c.marks.clone())))
    }

    pub fn change_marks(&self, index: usize, name: &'static str, together: bool, change: impl FnOnce(&mut Vec<Mark>)) {
        let Some(page) = self.page(index) else { return };
        let mut marks = (*self.marks(&page)).clone();
        change(&mut marks);
        self.story.borrow_mut().change_page(index, name, together, |p| p.marks = Some(Arc::new(marks)));
        self.invalidate();
    }

    pub fn chosen_mark(&self) -> Option<Mark> {
        let (page, index) = self.chosen.get()?;
        self.marks(&*self.page(page)?).get(index).cloned()
    }

    /// Changes the chosen mark, and remembers how for the next one.
    pub fn restyle(&self, change: impl Fn(&mut Mark), style: impl FnOnce(&mut Style)) {
        style(&mut self.style.borrow_mut());
        let kept = self.style.borrow().clone();
        Store::change(|s| s.style = kept);
        if let Some((page, index)) = self.chosen.get() {
            let gfx = self.skin().map(|s| s.gfx.clone());
            self.change_marks(page, tr("the style", "el estilo"), true, |m| {
                if let Some(mark) = m.get_mut(index) {
                    change(mark);
                    if let (Form::Text, Some(gfx)) = (mark.form, &gfx) {
                        mark.fit(gfx);
                    }
                }
            });
        }
        self.invalidate();
    }

    /// Asks what a page says, unless it is known.
    pub fn need_content(&self, index: usize) {
        let Some(page) = self.page(index) else { return };
        let leaf = page.leaf;
        if page.picture || leaf == BLANK || self.contents.borrow().contains_key(&leaf) || !self.asked.borrow_mut().insert(leaf) {
            return;
        }
        self.engine.run(
            move |books| books.open.get(&leaf.source).map(|b| b.content(leaf.index as usize)),
            move |w: &Self, content| {
                if let Some(content) = content {
                    w.know(leaf, content);
                }
            },
        );
    }

    fn know(&self, leaf: Leaf, content: Content) {
        self.contents.borrow_mut().insert(leaf, Rc::new(content));
        let pages = self.pages();
        for (i, _) in pages.iter().enumerate().filter(|(_, p)| p.leaf == leaf) {
            self.find_in(i);
        }
        self.read_soon();
        self.invalidate();
    }

    /// Reads the text of a picture once the user has stopped at it.
    fn read_soon(&self) {
        if self.options.borrow().read {
            unsafe { SetTimer(Some(self.hwnd), TIMER_READ, 450, None) };
        }
    }

    fn read_now(&self) {
        let Some(page) = self.page(self.stage.current()) else { return };
        let leaf = page.leaf;
        let known = self.content(&page);
        if leaf == BLANK || known.as_ref().is_some_and(|c| !c.letters.is_empty()) || self.reading.borrow().contains(&leaf) || self.playing.borrow().is_some() {
            return;
        }
        let page_size = page.size;
        let done = move |w: &Self, letters: Vec<crate::pdf::Letter>, from: Point| {
            let (fx, fy) = (page_size.0 / from.0, page_size.1 / from.1);
            let there = Affine::scale(fx, fy);
            let letters = letters.into_iter().map(|l| crate::pdf::Letter { area: there.area(&l.area), ..l }).collect();
            let mut content = w.contents.borrow().get(&leaf).map_or_else(Content::default, |c| (**c).clone());
            content.letters = letters;
            w.know(leaf, content);
        };
        let read = |p: Arc<Pixels>| (crate::read::letters(&p).inspect_err(|e| log!("read: {e}")).unwrap_or_default(), (p.width as f32, p.height as f32));
        if page.picture {
            let Some(p) = self.stage.picture(leaf) else { return };
            self.reading.borrow_mut().insert(leaf);
            let pixels = p.pixels.clone();
            self.engine.aside(false, move || read(pixels), move |w: &Self, (l, size)| done(w, l, size));
        } else if known.is_some() {
            self.reading.borrow_mut().insert(leaf);
            // A scanned page: at the size letters are best read.
            let k = (2400.0 / page_size.0.max(page_size.1)).min(3.0);
            let whole = ((page_size.0 * k) as i32, (page_size.1 * k) as i32);
            self.engine.run(
                move |books| books.open.get(&leaf.source).and_then(|b| b.draw(leaf.index as usize, 0, whole, (0, 0), (whole.0 as u32, whole.1 as u32), false, &|| false)),
                move |w: &Self, pixels| {
                    if let Some(p) = pixels {
                        w.engine.aside(false, move || read(Arc::new(p)), move |w: &Self, (l, size)| done(w, l, size));
                    }
                },
            );
        }
    }

    fn need_picture(&self, leaf: Leaf) {
        let Some(path) = self.sources.borrow().get(leaf.source as usize).map(|s| s.path.clone()) else { return };
        if self.trouble.borrow().contains_key(&leaf) || !self.decoding.borrow_mut().insert(leaf) {
            return;
        }
        self.engine.aside(
            true,
            move || picture::decode(&path, leaf.index, u32::MAX).map(Arc::new).map_err(|e| picture::trouble(&e)),
            move |w: &Self, pixels| {
                w.decoding.borrow_mut().remove(&leaf);
                match pixels {
                    Ok(pixels) => {
                        if let Some(skin) = w.skin() {
                            w.stage.loaded(&skin.gfx, leaf, pixels);
                        }
                    }
                    Err(e) => drop(w.trouble.borrow_mut().insert(leaf, e)),
                }
                w.read_soon();
                w.invalidate();
            },
        );
    }

    // Where everything goes.

    pub fn is_full(&self) -> bool {
        self.full.get().is_some()
    }

    /// Whether the bars are seen: always, but in full screen only when the pointer goes for them.
    fn bars_shown(&self) -> bool {
        !self.is_full() || self.pointer.get().1 >= 0.0 && self.pointer.get().1 < (TITLE + 8.0) * self.s() || self.card.borrow().is_some() || self.searching.get()
    }

    pub fn areas(&self) -> Areas {
        let (w, h) = self.client();
        let (w, h, s) = (w as f32, h as f32, self.s());
        let title = rect(0.0, if self.bars_shown() { 0.0 } else { -TITLE * s }, w, (TITLE * s).round());
        if self.is_full() {
            return Areas { title, stage: rect(0.0, 0.0, w, h), ..Areas::default() };
        }
        let markup = self.markup.get().then(|| rect(0.0, title.bottom, w, (MARKUP * s).round()));
        let top = markup.map_or(title.bottom, |m| m.bottom);
        let side = (!matches!(self.side.get(), Side::Hidden | Side::Sheet) && !self.is_empty()).then(|| rect(0.0, top, (self.side_width.get() * s).round().min(w * 0.6), h - top));
        let panel = (self.panel.get() != Panel::None && !self.is_empty()).then(|| rect(w - PANEL * s, top, PANEL * s, h - top));
        let left = side.map_or(0.0, |r| r.right);
        let right = panel.map_or(w, |r| r.left);
        Areas { title, markup, side, panel, stage: RectF { left, top, right: right.max(left + 40.0), bottom: h } }
    }

    /// Tells the pages where they go.
    pub fn arrange(&self) {
        let s = self.s();
        let areas = self.areas();
        self.stage.room.set(areas.stage);
        let edge = if self.is_full() { 0.0 } else { 18.0 * s };
        self.stage.margins.set(crate::view::Margins { edge, gap: 14.0 * s });
        self.stage.bare.set(self.is_full());
    }

    /// The size it starts with.
    pub fn first_zoom(&self) {
        let pdf = self.is_pdf();
        let kind = self.options.borrow().zoom.clone();
        let wish = match kind.as_str() {
            "fit" => Zoom::Fit,
            "width" => Zoom::Width,
            "actual" => Zoom::Free(self.actual()),
            _ if pdf => {
                // As wide as the window, unless letters would be huge.
                let widest = self.pages().iter().map(|p| p.room().0).fold(1.0, f32::max);
                let room = self.stage.space().0 - 2.0 * self.stage.margins.get().edge;
                let most = self.actual() * 1.5;
                if room / widest > most { Zoom::Free(most) } else { Zoom::Width }
            }
            _ => {
                // Pictures are not made larger than they are.
                let fits = self.pages().first().is_none_or(|p| p.room().0 * self.actual() > self.stage.space().0 || p.room().1 * self.actual() > self.stage.space().1 - 36.0 * self.s());
                if fits { Zoom::Fit } else { Zoom::Free(self.actual()) }
            }
        };
        self.stage.wish.set(wish);
        self.stage.settle(&self.pages());
    }

    /// Pixels per point of the page at which it measures what it says: an inch of paper, or a pixel of the picture.
    pub fn actual(&self) -> f32 {
        if self.is_pdf() { 96.0 / 72.0 * self.s() } else { 1.0 }
    }

    // Painting.

    fn paint(&self) {
        let elapsed = self.clock.frame();
        let Some(skin) = self.skin() else { return };
        let pages = self.pages();
        self.arrange();
        let mut moving = self.stage.step(&pages, elapsed);
        let limit = (self.side_length.get() - self.areas().side.or(Some(self.areas().stage)).map_or(0.0, |r| r.bottom - r.top)).max(0.0);
        self.side_goal.set(self.side_goal.get().clamp(0.0, limit));
        self.side_scroll.set(self.side_glide.go(self.side_scroll.get(), self.side_goal.get(), elapsed, 30.0, 0.5));
        moving |= self.side_scroll.get() != self.side_goal.get();
        self.clock.keep(moving);
        self.want(&pages);
        let result = skin.surface.draw(|c| {
            let (w, h) = self.client();
            if let Some(color) = skin.theme.window.backdrop(skin.translucent) {
                c.fill(rect(0.0, 0.0, w as f32, h as f32), color);
            }
            let areas = self.areas();
            c.fill(areas.stage, if self.is_full() { Color::rgb(0, 0, 0) } else { skin.desk() });
            if self.side.get() != Side::Sheet || self.is_full() {
                self.stage.paint(c, &skin, &pages, &|c, i, there| self.paint_over(c, &skin, &pages, i, there))?;
                self.paint_handles(c, &skin, &pages)?;
                if self.loupe.get() {
                    self.paint_loupe(c, &skin, &pages)?;
                }
            }
            self.pass(&skin, Some(c), Event::None);
            if !self.is_full() {
                self.buttons.draw(self.hwnd, c, &skin.gfx, &skin.theme, w as f32, skin.translucent)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            log!("paint: {e}");
            self.rebuild_in(200);
        } else if velora_core::ui::restless() || moving {
            self.invalidate();
        }
    }

    /// Asks for what is missing, if it is not what was asked for already.
    fn want(&self, pages: &[Rc<Page>]) {
        if pages.is_empty() {
            return;
        }
        let thumbs = self.thumbs_seen();
        let (mut wants, pictures) = self.stage.missing(pages, &thumbs, (240.0 * self.s()).round());
        if self.loupe.get() {
            wants.splice(0..0, self.stage.missing_in_loupe(pages, self.pointer.get(), self.loupe_radius(), LOUPE));
        }
        let keys = (wants.iter().map(|w: &Want| w.key).collect::<Vec<_>>(), 0);
        if *self.asked_for.borrow() != keys {
            self.asked_for.replace(keys);
            self.engine.want(wants);
        }
        // Not all at once: the ones that are seen may change before they are read.
        let busy = self.decoding.borrow().len();
        for leaf in pictures.into_iter().take(6usize.saturating_sub(busy)) {
            self.need_picture(leaf);
        }
        let current = self.stage.current();
        for i in [current, current + 1, current.wrapping_sub(1)] {
            self.need_content(i);
        }
        self.stage.tidy(pages, &thumbs);
    }

    pub fn loupe_radius(&self) -> f32 {
        110.0 * self.s()
    }

    fn paint_loupe(&self, c: &Canvas, skin: &Skin, pages: &[Rc<Page>]) -> Result<()> {
        let p = self.pointer.get();
        if !contains(&self.stage.room.get(), p.0, p.1) {
            return Ok(());
        }
        self.stage.paint_loupe(c, skin, pages, p, self.loupe_radius(), LOUPE, &|c, i, there| self.paint_over(c, skin, pages, i, there))
    }

    /// Lays the bars out once: painting when there is a canvas, reacting to the mouse otherwise.
    pub fn pass(&self, skin: &Rc<Skin>, canvas: Option<&Canvas>, event: Event) -> Vec<crate::bars::Action> {
        let (w, h) = self.client();
        let ui = Ui {
            gfx: &skin.gfx,
            t: &skin.theme,
            fonts: &skin.fonts,
            s: skin.s,
            canvas,
            pointer: self.pointer.get(),
            event,
            active: &self.active,
            clip: rect(0.0, 0.0, w as f32, h as f32),
        };
        self.bars(ui)
    }

    fn react(&self, event: Event) {
        let Some(skin) = self.skin() else { return };
        let actions = self.pass(&skin, None, event);
        if event == Event::Release {
            self.active.set(None);
        }
        // By now nothing is borrowed, so menus and dialogs may run their own message loops.
        actions.into_iter().for_each(|a| self.act(a));
        self.invalidate();
    }

    // Going from one place to another.

    pub fn go(&self, index: usize, height: Option<f32>, remember: bool) {
        if remember {
            self.back.borrow_mut().push((self.stage.current(), self.stage.scrolled()));
            self.forward.borrow_mut().clear();
        }
        self.stage.go(&self.pages(), index, height, true);
        self.wake();
    }

    fn return_to(&self, back: bool) {
        let (from, to) = if back { (&self.back, &self.forward) } else { (&self.forward, &self.back) };
        let Some((page, scroll)) = from.borrow_mut().pop() else { return };
        to.borrow_mut().push((self.stage.current(), self.stage.scrolled()));
        let pages = self.pages();
        self.stage.go(&pages, page, None, true);
        self.stage.scroll_to(&pages, scroll, true);
        self.wake();
    }

    pub fn follow(&self, target: &Target) {
        match target {
            Target::Page(index, height) => {
                // The page may be somewhere else by now.
                let place = self.pages().iter().position(|p| p.leaf == Leaf { source: 0, index: *index as u32 });
                if let Some(place) = place {
                    self.go(place, *height, true);
                }
            }
            Target::Address(address) => {
                process::open(None, address, "");
            }
        }
    }

    /// To the next page of what is seen: two at a time if two are seen.
    pub fn turn_page(&self, by: isize) {
        let each = if self.stage.mode.get() == Mode::Double { 2 } else { 1 };
        let to = self.stage.current() as isize + by * each;
        if (0..self.story.borrow().count() as isize).contains(&to) {
            self.go(to as usize, None, false);
        }
    }

    // Looking for something.

    fn find_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_FIND, 140, None) };
    }

    fn find_now(&self) {
        let what = text::wanted(self.search.borrow().text());
        if self.found.borrow().what == what {
            return;
        }
        self.found.replace(Found { what: what.clone(), ..Found::default() });
        if what.is_empty() {
            self.end_search();
            return self.invalidate();
        }
        if self.side.get() != Side::Found && !self.is_full() {
            self.side_before.set(self.side.replace(Side::Found));
            self.side_goal.set(0.0);
            self.side_scroll.set(0.0);
        }
        let count = self.story.borrow().count();
        // From the page that is seen on, which is where it is expected.
        let current = self.stage.current();
        for i in (current..count).chain(0..current) {
            if self.page(i).is_some_and(|p| self.contents.borrow().contains_key(&p.leaf)) { self.find_in(i) } else { self.need_content(i) }
        }
        self.invalidate();
    }

    /// The side goes back to what it was before looking for something.
    pub fn end_search(&self) {
        if self.side.get() == Side::Found {
            self.show_side(self.side_before.get());
        }
    }

    fn find_in(&self, index: usize) {
        let Some(page) = self.page(index) else { return };
        let Some(content) = self.content(&page) else { return };
        let first = {
            let mut found = self.found.borrow_mut();
            if found.what.is_empty() {
                return;
            }
            // Again if what it says has changed, as when it was read from a picture.
            found.list.retain(|f| f.0 != index);
            let new: Vec<(usize, usize, usize)> = text::find(&content.letters, &found.what).into_iter().map(|(a, b)| (index, a, b)).collect();
            let at = found.list.partition_point(|f| f.0 < index);
            if let Some(now) = found.at.as_mut().filter(|now| **now >= at) {
                *now += new.len();
            }
            found.list.splice(at..at, new);
            found.seen.insert(index);
            found.at.is_none() && !found.list.is_empty()
        };
        if first {
            let current = self.stage.current();
            let at = self.found.borrow().list.iter().position(|f| f.0 >= current).unwrap_or(0);
            self.show_found(at);
        }
        self.invalidate();
    }

    pub fn show_found(&self, at: usize) {
        let Some((page, a, b)) = self.found.borrow().list.get(at).copied() else { return };
        self.found.borrow_mut().at = Some(at);
        let pages = self.pages();
        let area = self.page(page).and_then(|p| {
            let content = self.content(&p)?;
            let r = text::lines(content.letters.get(a..b)?).first().copied()?;
            Some(p.seen().area(&r))
        });
        if let Some(area) = area {
            self.stage.reveal(&pages, page, &area);
        }
        self.wake();
    }

    fn find_step(&self, by: isize) {
        let (count, at) = {
            let f = self.found.borrow();
            (f.list.len() as isize, f.at)
        };
        if count == 0 {
            return;
        }
        let to = at.map_or(0, |a| (a as isize + by).rem_euclid(count));
        self.show_found(to as usize);
    }

    // The mouse.

    /// The page under a point, and where in it as it is in its file.
    pub fn base_at(&self, p: Point) -> Option<(usize, Point)> {
        let pages = self.pages();
        let (index, at) = self.stage.at(&pages, p)?;
        Some((index, pages[index].seen().inverse().at(at)))
    }

    /// Room to spare around what can be taken, in points of the page.
    fn reach(&self) -> f32 {
        5.0 * self.s() / self.stage.zoom().max(0.01)
    }

    fn mark_at(&self, index: usize, at: Point) -> Option<usize> {
        let page = self.page(index)?;
        let reach = self.reach();
        self.marks(&page).iter().rposition(|m| m.is_at(at, reach))
    }

    pub fn remark_at(&self, index: usize, at: Point) -> Option<usize> {
        let page = self.page(index)?;
        let content = self.content(&page)?;
        let gone = |i: usize| page.changes.get(&i) == Some(&Change::Gone);
        let hit = |r: &crate::pdf::Remark| if r.lines.is_empty() { inside(&r.area, at) } else { r.lines.iter().any(|l| inside(l, at)) };
        content.remarks.iter().rfind(|r| !gone(r.index) && hit(r)).map(|r| r.index)
    }

    fn link_at(&self, index: usize, at: Point) -> Option<Target> {
        let page = self.page(index)?;
        self.content(&page)?.links.iter().rfind(|l| inside(&l.area, at)).map(|l| l.to.clone())
    }

    fn field_at(&self, index: usize, at: Point) -> bool {
        self.page(index).and_then(|p| self.content(&p)).is_some_and(|c| c.fields.iter().any(|f| inside(f, at)))
    }

    fn handle_at(&self, p: Point) -> Option<(usize, usize, usize)> {
        let (page, index) = self.chosen.get()?;
        let mark = self.chosen_mark()?;
        let there = self.there(page);
        let near = 8.0 * self.s();
        mark.handles().iter().position(|h| {
            let (x, y) = there.at(*h);
            (x - p.0).hypot(y - p.1) <= near
        }).map(|h| (page, index, h))
    }

    /// From a page as it is in its file to the window.
    pub fn there(&self, index: usize) -> Affine {
        let pages = self.pages();
        pages.get(index).map_or(Affine::SAME, |p| p.seen().then(self.stage.place(&pages, index)))
    }

    /// The area that is selected, on the window.
    pub fn area_shown(&self) -> Option<(usize, RectF)> {
        let (page, r) = self.area.get()?;
        Some((page, self.stage.place(&self.pages(), page).area(&r)))
    }

    fn area_handle(&self, p: Point) -> Option<Press> {
        let (page, r) = self.area_shown()?;
        let near = 7.0 * self.s();
        let (x, y) = middle(&r);
        let spots = [(r.left, r.top), (r.right, r.top), (r.right, r.bottom), (r.left, r.bottom), (x, r.top), (r.right, y), (x, r.bottom), (r.left, y)];
        let i = spots.iter().position(|s| (s.0 - p.0).abs() <= near && (s.1 - p.1).abs() <= near)?;
        let own = self.area.get()?.1;
        let fixed = (if matches!(i, 0 | 3 | 7) { own.right } else { own.left }, if matches!(i, 0 | 1 | 4) { own.bottom } else { own.top });
        Some(Press::PullArea { page, fixed, across: !matches!(i, 4 | 6), down: !matches!(i, 5 | 7) })
    }

    pub fn clear(&self) {
        self.selection.set(None);
        self.area.set(None);
        self.chosen.set(None);
        self.remark.set(None);
    }

    fn leave_form(&self) {
        if let Some(page) = self.form.take()
            && let Some(leaf) = self.page(page).map(|p| p.leaf)
        {
            self.touch(leaf, Touch::Leave);
        }
    }

    fn touch(&self, leaf: Leaf, touch: Touch) {
        self.form_leaf.set(Some(leaf));
        self.engine.run(
            move |books| {
                if let Some(b) = books.open.get(&leaf.source) {
                    b.touch(leaf.index as usize, &touch);
                }
            },
            |_: &Self, ()| {},
        );
    }

    fn press_stage(&self, p: Point, ctrl: bool) {
        let now = Instant::now();
        let quick = self.clicked.get().is_some_and(|t| now.duration_since(t).as_millis() < unsafe { GetDoubleClickTime() } as u128);
        let (count, last) = self.clicks.get();
        let count = if quick && (last.0 - p.0).hypot(last.1 - p.1) < 5.0 * self.s() { count % 3 + 1 } else { 1 };
        self.clicks.set((count, p));
        self.clicked.set(Some(now));

        if self.typing.borrow().is_some() {
            if self.type_click(p, count) {
                return;
            }
            self.end_typing();
        }
        if ctrl {
            self.press.replace(Press::Pan { from: p, scroll: self.stage.scrolled() });
            return;
        }
        if let Some((page, index, handle)) = self.handle_at(p) {
            let before = Box::new(self.chosen_mark().expect("it has handles"));
            self.press.replace(Press::Pull { page, index, handle, before });
            return;
        }
        if let Some(press) = self.area_handle(p) {
            self.press.replace(press);
            return;
        }
        let pages = self.pages();
        let on_page = self.stage.is_on_page(&pages, p);
        let Some((page, at)) = self.base_at(p) else { return };
        let seen = self.stage.at(&pages, p).expect("there are pages").1;
        let tool = self.tool.get();
        if tool != Tool::Pen && let Some(index) = self.mark_at(page, at).filter(|_| !matches!(tool, Tool::Marker(_) | Tool::Redact | Tool::Alpha)) {
            self.leave_form();
            self.clear();
            self.chosen.set(Some((page, index)));
            let mark = self.chosen_mark().expect("it was just found");
            if count == 2 && matches!(mark.form, Form::Text | Form::Note) || mark.form == Form::Note && count == 1 {
                self.begin_typing(page, index);
                if mark.form == Form::Text {
                    return;
                }
            }
            if !mark.form.is_on_text() {
                self.press.replace(Press::MoveMark { page, index, before: Box::new(mark), from: at });
            }
            return;
        }
        match tool {
            Tool::Text | Tool::Area | Tool::Marker(_) | Tool::Redact => {
                if tool == Tool::Text && self.field_at(page, at) {
                    self.clear();
                    self.form.set(Some(page));
                    let leaf = pages[page].leaf;
                    // Buttons and boxes only listen once the pointer has been over them.
                    self.touch(leaf, Touch::Move(at));
                    self.touch(leaf, if count == 2 { Touch::Double(at) } else { Touch::Down(at) });
                    self.press.replace(Press::Form { page });
                    return;
                }
                self.leave_form();
                if let Some(index) = self.remark_at(page, at).filter(|_| matches!(tool, Tool::Text)) {
                    self.clear();
                    self.remark.set(Some((page, index)));
                }
                if let Some(target) = self.link_at(page, at).filter(|_| tool == Tool::Text) {
                    self.clear();
                    self.press.replace(Press::Link(target));
                    return;
                }
                if let Some((p0, r)) = self.area.get().filter(|(i, r)| *i == page && inside(r, seen) && tool != Tool::Redact) {
                    self.press.replace(Press::MoveArea { page: p0, before: r, from: seen });
                    return;
                }
                let content = self.content(&pages[page]);
                let on_text = content.as_ref().is_some_and(|c| text::is_on(&c.letters, at));
                // In a document, text is selected from anywhere near it. In a picture, only from it.
                let by_text = tool != Tool::Area && content.as_ref().is_some_and(|c| !c.letters.is_empty()) && (on_text || !pages[page].picture && !matches!(tool, Tool::Redact));
                let shift = key_down(VK_SHIFT.0);
                if by_text && let Some(content) = content {
                    let place = text::nearest(&content.letters, at);
                    let before = self.selection.get().filter(|_| shift && count == 1);
                    self.area.set(None);
                    self.chosen.set(None);
                    let from = match (count, before) {
                        (_, Some(s)) => s.from,
                        _ => (page, place),
                    };
                    self.selection.set(Some(match count {
                        2 | 3 => {
                            let (a, b) = if count == 2 { text::word(&content.letters, place) } else { text::line(&content.letters, place) };
                            Selection { from: (page, a), to: (page, b) }
                        }
                        _ => Selection { from, to: (page, place) },
                    }));
                    self.press.replace(Press::Text { by: count, from });
                } else {
                    let kept = self.remark.get();
                    self.clear();
                    self.remark.set(kept);
                    if on_page {
                        self.press.replace(Press::Area { page, from: seen });
                    }
                }
            }
            Tool::Pen => {
                self.clear();
                self.press.replace(Press::Pen { page, points: vec![at] });
                self.draft.replace(Some((page, self.pen_mark(&[at]))));
            }
            Tool::Shape(_) => {
                self.clear();
                self.press.replace(Press::Draw { page, from: at });
            }
            Tool::Words => {
                self.clear();
                self.add_words(page, at);
            }
            Tool::Note => {
                self.clear();
                self.add_note(page, at);
            }
            Tool::Sign(which) => {
                self.clear();
                self.add_signature(page, at, which);
            }
            Tool::Alpha => {
                self.clear();
                if on_page && pages[page].picture {
                    self.press.replace(Press::Alpha { page, from: at, mask: None });
                    self.alpha_to(page, at, 0.0);
                }
            }
        }
    }

    fn drag_stage(&self, p: Point) {
        let press = self.press.borrow().clone();
        let pages = self.pages();
        let shift = key_down(VK_SHIFT.0);
        // Near the edge, what is selected goes on beyond it.
        if matches!(press, Press::Text { .. } | Press::Area { .. }) {
            let r = self.stage.room.get();
            let over = |v: f32, a: f32, b: f32| if v < a { v - a } else if v > b { v - b } else { 0.0 };
            let (dx, dy) = (over(p.0, r.left, r.right), over(p.1, r.top, r.bottom));
            if dx != 0.0 || dy != 0.0 {
                self.stage.scroll_by(&pages, dx * 0.4, dy * 0.4);
                self.wake();
            }
        }
        let base_on = |page: usize| self.there(page).inverse().at(p);
        let seen_on = |page: usize| {
            let at = self.stage.place(&pages, page).inverse().at(p);
            let (w, h) = pages[page].room();
            (at.0.clamp(0.0, w), at.1.clamp(0.0, h))
        };
        match press {
            Press::Text { by, from } => {
                let Some((page, at)) = self.base_at(p) else { return };
                let Some(content) = self.content(&pages[page]) else { return };
                let place = (page, text::nearest(&content.letters, at));
                let whole = |i: usize, c: &Content| if by == 2 { text::word(&c.letters, i) } else { text::line(&c.letters, i) };
                let new = if by == 1 {
                    Selection { from, to: place }
                } else {
                    let start = self.content(&pages[from.0]).map_or((from.1, from.1), |c| whole(from.1, &c));
                    let end = whole(place.1, &content);
                    if place >= from { Selection { from: (from.0, start.0), to: (page, end.1) } } else { Selection { from: (from.0, start.1), to: (page, end.0) } }
                };
                self.selection.set(Some(new));
            }
            Press::Area { page, from } => {
                let mut to = seen_on(page);
                if shift {
                    to = crate::marks::evened(Form::Box, from, to);
                }
                self.area.set(Some((page, self.on_pixels(page, span(from, to)))));
            }
            Press::MoveArea { page, before, from } => {
                let at = self.stage.place(&pages, page).inverse().at(p);
                let (w, h) = pages[page].room();
                let (aw, ah) = size(&before);
                let (x, y) = ((before.left + at.0 - from.0).clamp(0.0, (w - aw).max(0.0)), (before.top + at.1 - from.1).clamp(0.0, (h - ah).max(0.0)));
                self.area.set(Some((page, self.on_pixels(page, rect(x, y, aw, ah)))));
            }
            Press::PullArea { page, fixed, across, down } => {
                let to = seen_on(page);
                let now = self.area.get().map_or_else(RectF::default, |a| a.1);
                let mut r = span(fixed, to);
                if !across {
                    (r.left, r.right) = (now.left, now.right);
                }
                if !down {
                    (r.top, r.bottom) = (now.top, now.bottom);
                }
                self.area.set(Some((page, self.on_pixels(page, r))));
            }
            Press::Draw { page, from } => {
                let Tool::Shape(form) = self.tool.get() else { return };
                let mut to = base_on(page);
                if shift {
                    to = crate::marks::evened(form, from, to);
                }
                self.draft.replace(Some((page, self.styled(Mark { to, ..Mark::new(form, from) }))));
            }
            Press::Pen { page, mut points } => {
                let at = base_on(page);
                let far = points.last().is_none_or(|l| (l.0 - at.0).hypot(l.1 - at.1) * self.stage.zoom() > 2.0);
                if far {
                    points.push(at);
                    self.draft.replace(Some((page, self.pen_mark(&points))));
                    self.press.replace(Press::Pen { page, points });
                }
            }
            Press::MoveMark { page, index, before, from } => {
                let at = base_on(page);
                let (dx, dy) = (at.0 - from.0, at.1 - from.1);
                if (dx.hypot(dy)) * self.stage.zoom() < 3.0 * self.s() && self.chosen_mark().as_ref() == Some(&before) {
                    return;
                }
                let mut mark = *before;
                mark.shift(dx, dy);
                self.change_marks(page, tr("the move", "el movimiento"), true, |m| m[index] = mark);
            }
            Press::Pull { page, index, handle, before } => {
                let mut mark = (*before).clone();
                mark.pull(&before, handle, base_on(page), shift);
                if let (Form::Text, Some(skin)) = (mark.form, self.skin()) {
                    mark.fit(&skin.gfx);
                }
                self.change_marks(page, tr("the size", "el tamaño"), true, |m| m[index] = mark);
            }
            Press::Pan { from, scroll } => self.stage.scroll_to(&pages, (scroll.0 - (p.0 - from.0), scroll.1 - (p.1 - from.1)), false),
            Press::Form { page } => self.touch(pages[page].leaf, Touch::Move(base_on(page))),
            Press::Alpha { page, from, .. } => {
                let at = base_on(page);
                self.alpha_to(page, from, (at.0 - from.0).hypot(at.1 - from.1) * self.stage.zoom());
            }
            _ => {}
        }
        self.invalidate();
    }

    /// Areas of a picture start and end between its pixels.
    fn on_pixels(&self, page: usize, r: RectF) -> RectF {
        if self.page(page).is_some_and(|p| p.picture) && !self.is_pdf() {
            RectF { left: r.left.round(), top: r.top.round(), right: r.right.round(), bottom: r.bottom.round() }
        } else {
            r
        }
    }

    fn release_stage(&self, p: Point) {
        let press = self.press.take();
        self.story.borrow_mut().close_step();
        let tiny = |r: &RectF| size(r).0 * self.stage.zoom() < 4.0 || size(r).1 * self.stage.zoom() < 4.0;
        match press {
            Press::Text { .. } => {
                if self.selection.get().is_some_and(|s| s.is_empty()) {
                    self.selection.set(None);
                } else {
                    match self.tool.get() {
                        Tool::Marker(form) => self.mark_text(form),
                        Tool::Redact => self.mark_text(Form::Redact),
                        _ => {}
                    }
                }
            }
            Press::Area { page, .. } => {
                if self.area.get().is_none_or(|(_, r)| tiny(&r)) {
                    self.area.set(None);
                } else if self.tool.get() == Tool::Redact
                    && let (Some((_, r)), Some(sheet)) = (self.area.take(), self.page(page))
                {
                    let r = sheet.seen().inverse().area(&r);
                    self.add_mark(page, Mark { to: (r.right, r.bottom), ..Mark::new(Form::Redact, (r.left, r.top)) }, false);
                }
            }
            Press::Draw { page, from } => {
                let Tool::Shape(form) = self.tool.get() else { return };
                let drawn = self.draft.take().map(|d| d.1).filter(|m| !m.is_nothing() && size(&m.frame()).0.max(size(&m.frame()).1) * self.stage.zoom() > 8.0);
                // Only a click: one of a usual size, there.
                let mark = drawn.unwrap_or_else(|| {
                    let k = 1.0 / self.stage.zoom() * self.s();
                    let (w, h) = if form.is_line() { (90.0 * k, 0.0) } else { (120.0 * k, 80.0 * k) };
                    self.styled(Mark { to: (from.0 + w / 2.0, from.1 + h / 2.0), ..Mark::new(form, (from.0 - w / 2.0, from.1 - h / 2.0)) })
                });
                self.add_mark(page, mark, true);
                self.tool.set(Tool::Text);
            }
            Press::Pen { page, points } => {
                self.draft.take();
                self.add_mark(page, self.pen_mark(&points), false);
            }
            Press::Form { page } => {
                if let Some(sheet) = self.page(page) {
                    self.touch(sheet.leaf, Touch::Up(self.there(page).inverse().at(p)));
                }
            }
            Press::Link(target) => {
                let same = self.base_at(p).and_then(|(i, at)| self.link_at(i, at)) == Some(target.clone());
                if same {
                    self.follow(&target);
                }
            }
            Press::Alpha { page, mask: Some(mask), .. } => self.erase(page, &mask),
            _ => {}
        }
        self.invalidate();
    }

    // Writing on the pages.

    /// A mark as the user draws them now.
    fn styled(&self, mut mark: Mark) -> Mark {
        let style = self.style.borrow();
        // In pixels of the picture, or in points of the page.
        let unit = self.unit();
        mark.line = style.line;
        mark.fill = style.fill.filter(|_| mark.form.has_fill());
        mark.width = style.width * unit;
        mark.dashed = style.dashed;
        mark.letters = style.letters.clone();
        mark.letters.size *= unit;
        if mark.line.is_none() && mark.fill.is_none() {
            mark.line = Some(crate::marks::RED);
        }
        mark
    }

    /// What one point of a line or of a letter measures: on a large picture it would not be seen.
    pub fn unit(&self) -> f32 {
        if self.is_pdf() {
            return 1.0;
        }
        let (w, h) = self.page(self.stage.current()).map_or((800.0, 600.0), |p| p.size);
        (w.max(h) / 900.0).max(1.0)
    }

    fn pen_mark(&self, points: &[Point]) -> Mark {
        let mark = Mark::drawn(Form::Sketch, &[points.to_vec()]);
        Mark { fill: None, ..self.styled(mark) }
    }

    pub fn add_mark(&self, page: usize, mark: Mark, choose: bool) {
        if mark.is_nothing() {
            return;
        }
        let name = mark.form.name();
        self.change_marks(page, name, false, |m| m.push(mark));
        let count = self.page(page).map_or(0, |p| self.marks(&p).len());
        if choose && count > 0 {
            self.chosen.set(Some((page, count - 1)));
        }
    }

    pub fn add_words(&self, page: usize, at: Point) {
        let Some(skin) = self.skin() else { return };
        let mut mark = self.styled(Mark::new(Form::Text, at));
        let ink = self.style.borrow().ink;
        (mark.line, mark.fill, mark.width) = (Some(ink), None, 0.0);
        let room = self.page(page).map_or(400.0, |p| p.size.0);
        mark.to = ((at.0 + mark.letters.size * 14.0).min(room - 4.0).max(at.0 + mark.letters.size * 4.0), at.1);
        mark.fit(&skin.gfx);
        // Empty for now: it only stays if something is written.
        self.change_marks(page, Form::Text.name(), true, |m| m.push(mark));
        let index = self.page(page).map_or(0, |p| self.marks(&p).len()).saturating_sub(1);
        self.chosen.set(Some((page, index)));
        self.tool.set(Tool::Text);
        self.begin_typing(page, index);
    }

    fn add_note(&self, page: usize, at: Point) {
        let k = self.unit();
        let mark = Mark { to: (at.0 + NOTE * k, at.1 + NOTE * k), line: Some(self.style.borrow().pen), width: 0.0, ..Mark::new(Form::Note, at) };
        self.change_marks(page, Form::Note.name(), true, |m| m.push(mark));
        let index = self.page(page).map_or(0, |p| self.marks(&p).len()).saturating_sub(1);
        self.chosen.set(Some((page, index)));
        self.tool.set(Tool::Text);
        self.begin_typing(page, index);
    }

    fn add_signature(&self, page: usize, at: Point, which: usize) {
        let Some(strokes) = self.store.borrow().signatures.get(which).cloned() else { return };
        let mut mark = Mark::drawn(Form::Sign, &strokes);
        let (w, h) = size(&mark.frame());
        let wide = 150.0 * self.unit();
        let factor = (wide / w.max(1.0)).min(70.0 * self.unit() / h.max(1.0));
        let (w, h) = (w * factor, h * factor);
        (mark.from, mark.to) = ((at.0 - w / 2.0, at.1 - h / 2.0), (at.0 + w / 2.0, at.1 + h / 2.0));
        (mark.line, mark.fill) = (Some(self.style.borrow().ink), None);
        mark.width = 1.6 * self.unit();
        self.add_mark(page, mark, true);
        self.tool.set(Tool::Text);
    }

    /// Marks the text that is selected.
    pub fn mark_text(&self, form: Form) {
        let Some(selection) = self.selection.take().filter(|s| !s.is_empty()) else { return };
        let (a, b) = selection.ordered();
        let tint: Tint = if form == Form::Highlight { self.style.borrow().pen } else { crate::marks::RED };
        for page in a.0..=b.0 {
            let Some(sheet) = self.page(page) else { continue };
            let Some(content) = self.content(&sheet) else { continue };
            let Some(range) = selection.on(page, content.letters.len()) else { continue };
            let lines = text::lines(&content.letters[range]);
            if lines.is_empty() {
                continue;
            }
            if form == Form::Redact {
                self.change_marks(page, form.name(), page > a.0, |m| {
                    m.extend(lines.iter().map(|r| Mark { to: (r.right + 1.0, r.bottom), ..Mark::new(Form::Redact, (r.left - 1.0, r.top)) }));
                });
            } else {
                self.change_marks(page, form.name(), page > a.0, |m| m.push(Mark::on(form, &lines, tint)));
            }
        }
        self.story.borrow_mut().close_step();
        self.invalidate();
    }

    pub fn begin_typing(&self, page: usize, index: usize) {
        let Some(mark) = self.page(page).and_then(|p| self.marks(&p).get(index).cloned()) else { return };
        let mut field = Field::with_lines();
        field.set(&mark.text);
        self.typing.replace(Some(Typing { page, index, field }));
        self.lit.set(true);
        self.invalidate();
    }

    pub fn end_typing(&self) {
        let Some(t) = self.typing.take() else { return };
        self.story.borrow_mut().close_step();
        let mark = self.page(t.page).and_then(|p| self.marks(&p).get(t.index).cloned());
        if mark.is_some_and(|m| m.form == Form::Text && m.is_nothing()) {
            self.change_marks(t.page, Form::Text.name(), true, |m| drop(m.remove(t.index)));
            self.chosen.set(None);
            self.story.borrow_mut().close_step();
        }
        self.invalidate();
    }

    pub fn write_down(&self) {
        self.typed();
    }

    pub fn keep_state(&self, state: crate::sheet::State) {
        self.saving.replace(Some(state));
    }

    pub fn state_kept(&self) -> Option<crate::sheet::State> {
        self.saving.take()
    }

    pub fn form_page(&self) -> Option<Rc<Page>> {
        self.page(self.form.get()?)
    }

    pub fn forget_asked(&self) {
        self.asked.borrow_mut().clear();
        self.reading.borrow_mut().clear();
        self.decoding.borrow_mut().clear();
        self.asked_for.replace(Default::default());
        self.form.set(None);
        self.form_leaf.set(None);
        self.back.borrow_mut().clear();
        self.forward.borrow_mut().clear();
    }

    /// Whether this press follows another in the same place.
    pub fn is_second_click(&self, p: Point) -> bool {
        let (_, last) = self.clicks.get();
        let quick = self.clicked.get().is_some_and(|t| t.elapsed().as_millis() < unsafe { GetDoubleClickTime() } as u128);
        self.clicks.set((1, p));
        self.clicked.set(Some(Instant::now()));
        quick && (last.0 - p.0).hypot(last.1 - p.1) < 6.0 * self.s()
    }

    /// Writes down what the field says now.
    fn typed(&self) {
        let Some((page, index, text)) = self.typing.borrow().as_ref().map(|t| (t.page, t.index, t.field.text().to_owned())) else { return };
        let gfx = self.skin().map(|s| s.gfx.clone());
        self.change_marks(page, tr("the typing", "lo escrito"), true, |m| {
            if let Some(mark) = m.get_mut(index) {
                mark.text = text;
                if let (Form::Text, Some(gfx)) = (mark.form, &gfx) {
                    mark.fit(gfx);
                }
            }
        });
        self.lit.set(true);
    }

    fn type_click(&self, p: Point, count: u8) -> bool {
        let Some((layout, there, room)) = self.script() else { return false };
        if !inside(&room, p) {
            return false;
        }
        let (x, y) = there.inverse().at(p);
        let (mut trailing, mut within, mut m) = (Default::default(), Default::default(), Default::default());
        if unsafe { layout.HitTestPoint(x, y, &mut trailing, &mut within, &mut m) }.is_ok()
            && let Some(t) = self.typing.borrow_mut().as_mut()
        {
            let units = m.textPosition + if trailing.as_bool() { m.length } else { 0 };
            t.field.go_to(byte_at(t.field.text(), units as usize), key_down(VK_SHIFT.0));
            match count {
                2 => t.field.select_word(),
                3 => t.field.select_all(),
                _ => {}
            }
        }
        self.lit.set(true);
        self.invalidate();
        true
    }

    /// Up or down in a text of many lines.
    fn type_line(&self, down: bool, extend: bool) {
        let Some((layout, ..)) = self.script() else { return };
        let mut typing = self.typing.borrow_mut();
        let Some(t) = typing.as_mut() else { return };
        let units = t.field.text()[..t.field.caret()].encode_utf16().count() as u32;
        let (mut x, mut y, mut m) = (0.0, 0.0, Default::default());
        unsafe {
            if layout.HitTestTextPosition(units, false, &mut x, &mut y, &mut m).is_err() {
                return;
            }
            let to = if down { y + m.height * 1.5 } else { y - m.height * 0.5 };
            if to < 0.0 {
                return t.field.go_to(0, extend);
            }
            let (mut trailing, mut within, mut hit) = (Default::default(), Default::default(), Default::default());
            if layout.HitTestPoint(x, to, &mut trailing, &mut within, &mut hit).is_ok() {
                let units = hit.textPosition + if trailing.as_bool() { hit.length } else { 0 };
                let at = byte_at(t.field.text(), units as usize);
                t.field.go_to(at, extend);
            }
        }
    }

    // Making a colour see-through.

    fn alpha_to(&self, page: usize, from: Point, far: f32) {
        let Some(sheet) = self.page(page) else { return };
        let Some(pixels) = sheet.pixels.clone().or_else(|| self.stage.picture(sheet.leaf).map(|p| p.pixels.clone())) else { return };
        let (fx, fy) = (pixels.width as f32 / sheet.size.0, pixels.height as f32 / sheet.size.1);
        let mask = crate::erase::alike(&pixels, ((from.0 * fx) as i32, (from.1 * fy) as i32), 12.0 + far * 0.6);
        self.press.replace(Press::Alpha { page, from, mask: Some(Arc::new(mask)) });
        self.invalidate();
    }

    fn erase(&self, page: usize, mask: &[bool]) {
        let Some(sheet) = self.page(page) else { return };
        let Some(pixels) = sheet.pixels.clone().or_else(|| self.stage.picture(sheet.leaf).map(|p| p.pixels.clone())) else { return };
        let done = Arc::new(crate::erase::without(&pixels, mask));
        self.story.borrow_mut().change_page(page, tr("the erasing", "el borrado"), false, |p| p.pixels = Some(done));
        self.invalidate();
    }

    // Orders.

    pub fn can(&self, order: Order) -> bool {
        let empty = self.is_empty();
        let pdf = self.is_pdf();
        let story = self.story.borrow();
        let page = story.page(self.stage.current());
        let picture = page.is_some_and(|p| p.picture);
        match order {
            Order::Open | Order::Close | Order::Settings | Order::FullScreen => true,
            Order::Undo => story.undoes().is_some(),
            Order::Redo => story.redoes().is_some(),
            _ if empty => false,
            Order::Save => self.is_changed() && self.busy.borrow().is_none(),
            Order::SaveAs | Order::Export | Order::Print => self.busy.borrow().is_none(),
            Order::Trash => !pdf || self.sources.borrow().len() == 1,
            Order::Back => !self.back.borrow().is_empty(),
            Order::Forward => !self.forward.borrow().is_empty(),
            Order::Copy | Order::Cut => self.selection.get().is_some() || self.area.get().is_some() || self.chosen.get().is_some() || self.form.get().is_some() || !pdf,
            Order::Delete => self.chosen.get().is_some() || self.remark.get().is_some() || !self.picked.borrow().is_empty() && story.count() > self.picked.borrow().len(),
            Order::OnText(_) => self.selection.get().is_some_and(|s| !s.is_empty()),
            Order::ZoomArea => self.area.get().is_some(),
            Order::Crop => self.area.get().is_some(),
            Order::Size | Order::Colours | Order::FlipAcross | Order::FlipDown | Order::Use(Tool::Alpha) => picture,
            Order::InsertFile | Order::InsertBlank | Order::Extract => pdf,
            Order::Side(Side::Outline) => !self.outline.borrow().is_empty(),
            Order::FindNext | Order::FindPrevious => !self.found.borrow().list.is_empty(),
            Order::NextFile | Order::PreviousFile => !pdf,
            _ => true,
        }
    }

    /// Pages that an order is for: those chosen at the side, or the one that is seen.
    pub fn target_pages(&self) -> Vec<usize> {
        let story = self.story.borrow();
        let picked = self.picked.borrow();
        let list: Vec<usize> = story.now().pages.iter().enumerate().filter(|(_, p)| picked.contains(&p.id)).map(|(i, _)| i).collect();
        let shown = matches!(self.side.get(), Side::Thumbs | Side::Sheet);
        if list.is_empty() || !shown { vec![self.stage.current().min(story.count().saturating_sub(1))] } else { list }
    }

    fn change_pages(&self, name: &'static str, change: impl Fn(&mut Page)) {
        let targets = self.target_pages();
        self.story.borrow_mut().change(name, false, |s| {
            for i in &targets {
                if let Some(p) = s.pages.get_mut(*i) {
                    change(Rc::make_mut(p));
                }
            }
        });
        self.area.set(None);
        self.invalidate();
    }

    pub fn run(&self, order: Order) {
        if !self.can(order) {
            return;
        }
        if !matches!(order, Order::Copy | Order::Cut | Order::Paste | Order::SelectAll | Order::Undo | Order::Redo) {
            self.end_typing();
        }
        let pages = self.pages();
        let stage = &self.stage;
        match order {
            Order::Open => self.ask_open(),
            Order::Save => self.save(false),
            Order::SaveAs => self.save_as(),
            Order::Export => self.show_export(),
            Order::Print => self.print(),
            Order::Reveal => {
                if let Some(f) = self.file() {
                    process::reveal(&f.to_string_lossy());
                }
            }
            Order::CopyFile => self.copy_file(),
            Order::OpenWith => {}
            Order::Trash => self.trash(),
            Order::Close => drop(unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }),
            Order::Undo | Order::Redo => {
                self.end_typing();
                let done = if order == Order::Undo { self.story.borrow_mut().undo() } else { self.story.borrow_mut().redo() };
                if done {
                    self.clear();
                    self.follow_changes(&pages);
                    self.wake();
                }
            }
            Order::Cut | Order::Copy => self.copy(order == Order::Cut),
            Order::Paste => self.paste(),
            Order::Delete => self.delete(),
            Order::SelectAll => self.select_all(),
            Order::Find => {
                self.searching.set(true);
                self.search.borrow_mut().select_all();
            }
            Order::FindNext => self.find_step(1),
            Order::FindPrevious => self.find_step(-1),
            Order::InsertFile => self.ask_insert(),
            Order::InsertBlank => {
                let at = self.target_pages().last().map_or(0, |i| i + 1);
                let size = pages.get(at.saturating_sub(1)).map_or((595.0, 842.0), |p| p.room());
                let id = self.story.borrow_mut().new_id();
                self.story.borrow_mut().change(tr("the insertion", "la inserción"), false, |s| s.pages.insert(at, Rc::new(Page::new(id, BLANK, size, false))));
                self.go(at, None, false);
            }
            Order::Extract => self.extract(),
            Order::ZoomIn | Order::ZoomOut => {
                stage.zoom_by(&pages, if order == Order::ZoomIn { 1.25 } else { 0.8 }, None);
                self.wake();
            }
            Order::Actual | Order::Fit | Order::Width => {
                let wish = match order {
                    Order::Fit => Zoom::Fit,
                    Order::Width => Zoom::Width,
                    _ => Zoom::Free(self.actual()),
                };
                stage.zoom_to(&pages, wish, None);
                self.wake();
            }
            Order::ZoomArea => {
                if let Some((page, r)) = self.area.take() {
                    let ((w, h), (rw, rh)) = (size(&r), stage.space());
                    let zoom = (rw / w.max(0.1)).min(rh / h.max(0.1)) * 0.95;
                    stage.wish.set(Zoom::Free(zoom.clamp(crate::view::LEAST, crate::view::MOST)));
                    stage.settle(&pages);
                    stage.reveal(&pages, page, &r);
                    let place = stage.plan(&pages, stage.zoom()).places[page];
                    let k = stage.zoom();
                    stage.scroll_to(&pages, (place.left + (r.left + w / 2.0) * k - rw / 2.0, place.top + (r.top + h / 2.0) * k - rh / 2.0), false);
                }
            }
            Order::Pages(mode) => {
                let current = stage.current();
                stage.mode.set(mode);
                stage.settle(&pages);
                stage.go(&pages, current, None, false);
            }
            Order::Side(side) => self.show_side(side),
            Order::ToggleSide => {
                let to = if self.side.get() != Side::Hidden { Side::Hidden } else { Side::Thumbs };
                self.show_side(to);
            }
            Order::FullScreen => self.toggle_full(),
            Order::Slideshow => {
                if !self.is_full() {
                    self.toggle_full();
                }
                // Nothing of what is being worked on is for those who watch.
                self.end_typing();
                self.chosen.set(None);
                self.remark.set(None);
                self.selection.set(None);
                self.area.set(None);
                self.slides.set(true);
                let current = stage.current();
                stage.mode.set(Mode::Single);
                stage.zoom_to(&pages, Zoom::Fit, None);
                stage.settle(&pages);
                stage.go(&pages, current, None, false);
                unsafe { SetTimer(Some(self.hwnd), TIMER_SLIDES, (self.options.borrow().slideshow.max(1.0) * 1000.0) as u32, None) };
            }
            Order::Loupe => self.loupe.set(!self.loupe.get()),
            Order::Next => self.turn_page(1),
            Order::Previous => self.turn_page(-1),
            Order::First => self.go(0, None, true),
            Order::Last => self.go(usize::MAX, None, true),
            Order::GoTo => self.show_go_to(),
            Order::Back => self.return_to(true),
            Order::Forward => self.return_to(false),
            Order::Bookmark => self.toggle_bookmark(stage.current()),
            Order::NextFile => self.next_picture(1),
            Order::PreviousFile => self.next_picture(-1),
            Order::RotateLeft => self.change_pages(tr("the turn", "el giro"), |p| p.rotate(3)),
            Order::RotateRight => self.change_pages(tr("the turn", "el giro"), |p| p.rotate(1)),
            Order::FlipAcross => self.change_pages(tr("the flip", "el volteo"), |p| p.flip(true)),
            Order::FlipDown => self.change_pages(tr("the flip", "el volteo"), |p| p.flip(false)),
            Order::Crop => {
                if let Some((page, r)) = self.area.take() {
                    let several = self.is_pdf() && self.target_pages().len() > 1;
                    let targets = if several { self.target_pages() } else { vec![page] };
                    self.story.borrow_mut().change(tr("the crop", "el recorte"), false, |s| targets.iter().for_each(|i| Rc::make_mut(&mut s.pages[*i]).cut(&r)));
                    self.wake();
                }
            }
            Order::Size => self.show_size(),
            Order::Colours => {
                self.panel.set(if self.panel.get() == Panel::Colours { Panel::None } else { Panel::Colours });
            }
            Order::Inspector => {
                self.panel.set(if self.panel.get() == Panel::Inspector { Panel::None } else { Panel::Inspector });
                self.read_facts();
            }
            Order::Markup => {
                self.markup.set(!self.markup.get());
                if !self.markup.get() {
                    self.tool.set(Tool::Text);
                    self.chosen.set(None);
                }
            }
            Order::Use(tool) => {
                if tool != Tool::Text {
                    self.markup.set(true);
                }
                self.clear();
                // Pressed again, it is put down.
                self.tool.set(if self.tool.get() == tool { Tool::Text } else { tool });
            }
            Order::OnText(form) => self.mark_text(form),
            Order::Settings => drop(process::open_velora_settings("preview")),
        }
        self.invalidate();
    }

    pub fn show_side(&self, side: Side) {
        self.side.set(side);
        self.side_goal.set(0.0);
        self.side_scroll.set(0.0);
        if side == Side::Notes {
            // All of them, to know what is written on each.
            (0..self.story.borrow().count()).for_each(|i| self.need_content(i));
        }
        self.arrange();
        self.stage.settle(&self.pages());
        self.follow_side();
        self.invalidate();
    }

    /// What others wrote is hidden and coloured by the engine, which has to be told what changed.
    pub fn follow_changes(&self, before: &[Rc<Page>]) {
        let was: HashMap<u32, &Rc<Page>> = before.iter().map(|p| (p.id, p)).collect();
        for page in self.pages() {
            let differs = was.get(&page.id).map_or(!page.changes.is_empty(), |b| b.changes != page.changes);
            if differs {
                self.dress(&page);
            }
        }
    }

    pub fn dress(&self, page: &Page) {
        let (leaf, changes) = (page.leaf, page.changes.clone());
        self.engine.run(
            move |books| {
                if let Some(b) = books.open.get(&leaf.source) {
                    b.dress(leaf.index as usize, &changes);
                }
            },
            move |w: &Self, ()| {
                w.stage.outdated(leaf);
                w.invalidate();
            },
        );
    }

    pub fn change_remark(&self, page: usize, index: usize, change: Change) {
        let gone = change == Change::Gone;
        self.story.borrow_mut().change_page(page, if gone { tr("the deletion", "la eliminación") } else { tr("the colour", "el color") }, false, |p| {
            Arc::make_mut(&mut p.changes).insert(index, change);
        });
        if let Some(p) = self.page(page) {
            self.dress(&p);
        }
        if gone {
            self.remark.set(None);
        }
        self.invalidate();
    }

    fn delete(&self) {
        if let Some((page, index)) = self.chosen.take() {
            self.change_marks(page, tr("the deletion", "la eliminación"), false, |m| {
                if index < m.len() {
                    m.remove(index);
                }
            });
        } else if let Some((page, index)) = self.remark.get() {
            self.change_remark(page, index, Change::Gone);
        } else {
            let targets = self.target_pages();
            if targets.len() >= self.story.borrow().count() || self.picked.borrow().is_empty() {
                return;
            }
            self.story.borrow_mut().change(tr("the deletion", "la eliminación"), false, |s| {
                let mut i = 0;
                s.pages.retain(|_| {
                    i += 1;
                    !targets.contains(&(i - 1))
                });
            });
            self.picked.borrow_mut().clear();
            self.clear();
            let to = targets[0].min(self.story.borrow().count() - 1);
            if let Some(p) = self.page(to) {
                self.picked.borrow_mut().insert(p.id);
            }
            self.go(to, None, false);
        }
    }

    fn select_all(&self) {
        if let Some(t) = self.typing.borrow_mut().as_mut() {
            return t.field.select_all();
        }
        if let Some(leaf) = self.form.get().and_then(|i| self.page(i)).map(|p| p.leaf) {
            return self.engine.run(move |b| b.open.get(&leaf.source).map(|b| b.select_field(leaf.index as usize)), |_: &Self, _| {});
        }
        if matches!(self.side.get(), Side::Thumbs | Side::Sheet) && !self.picked.borrow().is_empty() && self.selection.get().is_none() {
            self.picked.replace(self.pages().iter().map(|p| p.id).collect());
            return;
        }
        let pages = self.pages();
        let current = self.stage.current();
        self.clear();
        if self.is_pdf() && self.tool.get() != Tool::Area {
            let last = pages.len().saturating_sub(1);
            (0..pages.len()).for_each(|i| self.need_content(i));
            self.selection.set(Some(Selection { from: (0, 0), to: (last, usize::MAX) }));
        } else if let Some(p) = pages.get(current) {
            let (w, h) = p.room();
            self.area.set(Some((current, rect(0.0, 0.0, w, h))));
        }
    }

    /// What is selected, as text.
    pub fn selected_text(&self) -> Option<String> {
        let s = self.selection.get().filter(|s| !s.is_empty())?;
        let (a, b) = s.ordered();
        let parts: Vec<String> = (a.0..=b.0)
            .filter_map(|i| {
                let content = self.content(&*self.page(i)?)?;
                Some(text::copied(&content.letters[s.on(i, content.letters.len())?]))
            })
            .collect();
        Some(parts.join("\r\n"))
    }

    fn toggle_full(&self) {
        // A window of another size sees more of the page above, or less: the page that is read is the one of before.
        let current = self.stage.current();
        let before = self.full.take();
        unsafe {
            if let Some(before) = before {
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, before.style);
                let _ = SetWindowPlacement(self.hwnd, &before.place);
                let _ = SetWindowPos(self.hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
                self.slides.set(false);
                let _ = KillTimer(Some(self.hwnd), TIMER_SLIDES);
            } else {
                let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                let _ = GetWindowPlacement(self.hwnd, &mut place);
                let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE);
                self.full.set(Some(Windowed {
                    style,
                    place,
                    page: current,
                    mode: self.stage.mode.get(),
                    wish: self.stage.wish.get(),
                    scroll: self.stage.scrolled(),
                }));
                let m = self.monitor().rect;
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), m.left, m.top, width(&m), height(&m), SWP_FRAMECHANGED);
            }
        }
        self.arrange();
        let pages = self.pages();
        match before {
            Some(before) => {
                self.stage.mode.set(before.mode);
                self.stage.wish.set(before.wish);
            }
            None => self.stage.wish.set(Zoom::Fit),
        }
        self.stage.settle(&pages);
        self.stage.go(&pages, current, None, false);
        if let Some(before) = before.filter(|b| b.page == current) {
            self.stage.scroll_to(&pages, before.scroll, false);
        }
        self.invalidate();
    }

    // The keys.

    fn on_key(&self, key: VIRTUAL_KEY, alt: bool) -> bool {
        let (ctrl, shift) = (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0));
        self.lit.set(true);
        if self.card.borrow().is_some() {
            self.card_key(key);
            return true;
        }
        if self.typing.borrow().is_some() && !alt {
            if key == VK_ESCAPE {
                self.end_typing();
                return true;
            }
            if matches!(key, VK_UP | VK_DOWN) {
                self.type_line(key == VK_DOWN, shift);
                self.invalidate();
                return true;
            }
            let change = self.typing.borrow_mut().as_mut().and_then(|t| t.field.key(key, self.hwnd));
            match change {
                Some(velora_core::field::Change::Edited) => self.typed(),
                Some(_) => self.invalidate(),
                None if !ctrl => return false,
                None => {}
            }
            if change.is_some() {
                return true;
            }
        }
        if self.searching.get() && !alt {
            match key {
                VK_ESCAPE => {
                    self.searching.set(false);
                    self.search.borrow_mut().clear();
                    self.find_now();
                    return true;
                }
                VK_RETURN => {
                    self.find_now();
                    self.find_step(if shift { -1 } else { 1 });
                    return true;
                }
                _ => {}
            }
            let change = self.search.borrow_mut().key(key, self.hwnd);
            if change.is_some() {
                self.find_soon();
                self.invalidate();
                return true;
            }
            if !ctrl {
                return false;
            }
        }
        if let Some(page) = self.form.get().filter(|_| !alt)
            && let Some(leaf) = self.page(page).map(|p| p.leaf)
        {
            match key {
                VK_ESCAPE => self.leave_form(),
                VK_A if ctrl => self.select_all(),
                VK_C if ctrl => self.copy(false),
                VK_X if ctrl => self.copy(true),
                VK_V if ctrl => self.paste(),
                _ if ctrl && pressed(key, ctrl, shift, alt).is_some() => return self.keys(key, ctrl, shift, alt),
                _ => self.touch(leaf, Touch::Key(key.0 as i32, shift as i32 | (ctrl as i32) << 1)),
            }
            return true;
        }
        self.keys(key, ctrl, shift, alt)
    }

    fn keys(&self, key: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool) -> bool {
        let pages = self.pages();
        if let Some(order) = pressed(key, ctrl, shift, alt) {
            self.run(order);
            return true;
        }
        if ctrl || alt {
            return false;
        }
        let s = self.s();
        // A mark that is chosen goes where the arrows say.
        let step = |x: f32, y: f32| if shift { (x * 10.0, y * 10.0) } else { (x, y) };
        let arrow = match key {
            VK_LEFT => Some(step(-1.0, 0.0)),
            VK_RIGHT => Some(step(1.0, 0.0)),
            VK_UP => Some(step(0.0, -1.0)),
            VK_DOWN => Some(step(0.0, 1.0)),
            _ => None,
        };
        if let (Some((dx, dy)), Some((page, index))) = (arrow, self.chosen.get()) {
            if self.chosen_mark().is_some_and(|m| !m.form.is_on_text()) {
                self.change_marks(page, tr("the move", "el movimiento"), true, |m| m[index].shift(dx, dy));
            }
            return true;
        }
        let gallery = !self.is_pdf();
        let fits = {
            let plan = self.stage.plan(&pages, self.stage.zoom());
            plan.size.0 <= self.stage.space().0 + 1.0
        };
        match key {
            VK_ESCAPE => {
                if self.loupe.get() {
                    self.loupe.set(false);
                } else if self.slides.get() || self.is_full() {
                    self.toggle_full();
                } else if self.tool.get() != Tool::Text {
                    self.tool.set(Tool::Text);
                } else {
                    self.clear();
                    self.picked.borrow_mut().clear();
                }
            }
            VK_LEFT | VK_RIGHT if gallery && fits => {
                let by = if key == VK_RIGHT { 1 } else { -1 };
                if pages.len() > 1 { self.turn_page(by) } else { self.next_picture(by) }
            }
            VK_UP | VK_DOWN if matches!(self.side.get(), Side::Thumbs | Side::Sheet) && !self.picked.borrow().is_empty() => {
                self.pick_step(if key == VK_DOWN { 1 } else { -1 }, shift);
            }
            VK_LEFT | VK_RIGHT if self.stage.mode.get() == Mode::Single || self.is_full() => self.turn_page(if key == VK_RIGHT { 1 } else { -1 }),
            VK_LEFT => self.stage.scroll_by(&pages, -60.0 * s, 0.0),
            VK_RIGHT => self.stage.scroll_by(&pages, 60.0 * s, 0.0),
            VK_UP => self.scroll_pages(-60.0 * s),
            VK_DOWN => self.scroll_pages(60.0 * s),
            VK_PRIOR | VK_NEXT => {
                let by = if key == VK_NEXT { 1.0 } else { -1.0 };
                if gallery && fits && pages.len() > 1 { self.turn_page(by as isize) } else { self.scroll_pages(by * self.stage.space().1 * 0.9) }
            }
            VK_SPACE => {
                if self.playing.borrow().is_some() { self.toggle_play() } else { self.scroll_pages(self.stage.space().1 * if shift { -0.9 } else { 0.9 }) }
            }
            VK_HOME => self.go(0, None, false),
            VK_END => self.go(usize::MAX, None, false),
            VK_RETURN if self.chosen_mark().is_some_and(|m| matches!(m.form, Form::Text | Form::Note)) => {
                let (page, index) = self.chosen.get().expect("there is a mark");
                self.begin_typing(page, index);
            }
            _ => return false,
        }
        self.wake();
        true
    }

    /// Down or up. When only one page is seen and it ends, the next one comes.
    fn scroll_pages(&self, by: f32) {
        let pages = self.pages();
        if self.stage.mode.get() == Mode::Single {
            let (whole, room, at) = (self.stage.plan(&pages, self.stage.zoom()).size.1, self.stage.space().1, self.stage.scrolled().1);
            if by > 0.0 && at >= whole - room - 1.0 {
                return self.turn_page(1);
            }
            if by < 0.0 && at <= 1.0 {
                if self.stage.current() > 0 {
                    self.turn_page(-1);
                    self.stage.scroll_to(&pages, (0.0, f32::MAX), false);
                }
                return;
            }
        }
        self.stage.scroll_by(&pages, 0.0, by);
    }

    fn on_char(&self, unit: u16) {
        if self.card.borrow().is_some() {
            return self.card_char(unit);
        }
        if key_down(VK_CONTROL.0) && !key_down(VK_MENU.0) {
            return;
        }
        let typed = self.typing.borrow_mut().as_mut().map(|t| t.field.typed(unit));
        if let Some(changed) = typed {
            if changed {
                self.typed();
            }
            return;
        }
        if self.searching.get() {
            if self.search.borrow_mut().typed(unit) {
                self.find_soon();
                self.lit.set(true);
                self.invalidate();
            }
            return;
        }
        if let Some(leaf) = self.form.get().and_then(|i| self.page(i)).map(|p| p.leaf) {
            self.touch(leaf, Touch::Letter(unit as u32));
        }
    }

    fn on_wheel(&self, delta: i16, p: Point, sideways: bool) {
        let (ctrl, shift) = (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0));
        let notches = delta as f32 / WHEEL_DELTA as f32;
        if self.card.borrow().is_some() {
            return;
        }
        let mut lines = 3u32;
        let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&raw mut lines).cast()), none) };
        let step = notches * lines.clamp(1, 20) as f32 * 34.0 * self.s();
        let areas = self.areas();
        let on_side = areas.side.is_some_and(|r| contains(&r, p.0, p.1)) || self.side.get() == Side::Sheet && contains(&areas.stage, p.0, p.1);
        if on_side && !ctrl {
            self.side_goal.set(self.side_goal.get() - step);
        } else if ctrl {
            self.stage.zoom_by(&self.pages(), 1.18f32.powf(notches), Some(p));
        } else if shift || sideways {
            self.stage.scroll_by(&self.pages(), if sideways { step } else { -step }, 0.0);
        } else {
            self.scroll_pages(-step);
        }
        self.wake();
    }

    fn pointer_shape(&self) -> PCWSTR {
        let p = self.pointer.get();
        if self.card.borrow().is_some() || !contains(&self.stage.room.get(), p.0, p.1) || p.1 < self.areas().title.bottom {
            let edge = self.areas().side.map(|r| (p.0 - r.right).abs() < 5.0 * self.s() && p.1 > r.top);
            return if edge == Some(true) || matches!(*self.press.borrow(), Press::SideEdge) { IDC_SIZEWE } else { IDC_ARROW };
        }
        if self.side.get() == Side::Sheet {
            return IDC_ARROW;
        }
        match &*self.press.borrow() {
            Press::Pan { .. } => return IDC_SIZEALL,
            Press::Text { .. } => return IDC_IBEAM,
            Press::MoveMark { .. } | Press::MoveArea { .. } => return IDC_SIZEALL,
            _ => {}
        }
        if let Some((_, _, handle)) = self.handle_at(p) {
            let line = self.chosen_mark().is_some_and(|m| m.form.is_line());
            let text = self.chosen_mark().is_some_and(|m| m.form == Form::Text);
            return match handle {
                _ if line => IDC_CROSS,
                _ if text => IDC_SIZEWE,
                0 | 2 => IDC_SIZENWSE,
                1 | 3 => IDC_SIZENESW,
                4 | 6 => IDC_SIZENS,
                _ => IDC_SIZEWE,
            };
        }
        if let Some(Press::PullArea { across, down, fixed, .. }) = self.area_handle(p) {
            let r = self.area.get().map_or_else(RectF::default, |a| a.1);
            let same = (fixed.0 == r.left) == (fixed.1 == r.top);
            return match (across, down) {
                (true, true) => if same { IDC_SIZENWSE } else { IDC_SIZENESW },
                (true, false) => IDC_SIZEWE,
                _ => IDC_SIZENS,
            };
        }
        let Some((page, at)) = self.base_at(p) else { return IDC_ARROW };
        if self.typing.borrow().is_some() && self.script().is_some_and(|(_, _, r)| inside(&r, p)) {
            return IDC_IBEAM;
        }
        let tool = self.tool.get();
        match tool {
            Tool::Pen | Tool::Shape(_) | Tool::Alpha | Tool::Area => return IDC_CROSS,
            Tool::Words => return IDC_IBEAM,
            Tool::Note | Tool::Sign(_) => return IDC_CROSS,
            _ => {}
        }
        if tool == Tool::Text {
            if self.mark_at(page, at).is_some() {
                return IDC_SIZEALL;
            }
            if self.link_at(page, at).is_some() {
                return IDC_HAND;
            }
        }
        let on_text = self.page(page).and_then(|p| self.content(&p)).is_some_and(|c| text::is_on(&c.letters, at));
        if on_text { IDC_IBEAM } else if tool == Tool::Redact { IDC_CROSS } else { IDC_ARROW }
    }

    fn is_caption(&self, p: POINT) -> bool {
        // The buttons of the bar are not: whatever answers to the mouse there says so.
        !self.is_full() && self.card.borrow().is_none() && (p.y as f32) < TITLE * self.s() && !self.is_button((p.x as f32, p.y as f32))
    }

    fn on_down(&self, p: Point) {
        self.pointer.set(p);
        self.hint_since.set(None);
        unsafe { SetCapture(self.hwnd) };
        let typing_in_bar = self.searching.get();
        self.react(Event::Press);
        if self.active.get().is_some() {
            self.press.replace(Press::Bars);
            return;
        }
        if self.card.borrow().is_some() {
            return;
        }
        if typing_in_bar {
            self.searching.set(false);
        }
        if self.press_side(p) {
            return self.invalidate();
        }
        if contains(&self.stage.room.get(), p.0, p.1) && self.side.get() != Side::Sheet && !self.is_empty() {
            self.picked.borrow_mut().clear();
            self.press_stage(p, false);
        }
        self.invalidate();
    }

    fn on_move(&self, p: Point) {
        self.pointer.set(p);
        let press = self.press.borrow().clone();
        match press {
            Press::None => self.invalidate(),
            Press::Bars => self.react(Event::Drag),
            Press::Thumb { .. } | Press::Drag { .. } | Press::SideEdge => self.drag_side(p),
            _ => self.drag_stage(p),
        }
    }

    fn on_up(&self, p: Point) {
        self.pointer.set(p);
        let press = self.press.borrow().clone();
        match press {
            Press::Bars => {
                self.press.replace(Press::None);
                self.react(Event::Release);
                self.story.borrow_mut().close_step();
            }
            Press::Thumb { .. } | Press::Drag { .. } | Press::SideEdge => self.release_side(p),
            _ => self.release_stage(p),
        }
        self.active.set(None);
        // Last: Windows says at once that the mouse is not ours, and that lets go of what is half done.
        let _ = unsafe { ReleaseCapture() };
    }

    fn on_timer(&self, id: usize) {
        match id {
            TIMER_REBUILD => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_REBUILD) };
                if let Err(e) = self.build() {
                    log!("rebuild: {e}");
                    self.rebuild_in(1000);
                }
            }
            TIMER_BLINK => {
                if self.typing.borrow().is_some() || self.searching.get() || self.card.borrow().is_some() {
                    self.lit.set(!self.lit.get());
                    self.invalidate();
                }
            }
            TIMER_FIND => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FIND) };
                self.find_now();
            }
            TIMER_READ => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_READ) };
                self.read_now();
            }
            TIMER_HINT => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_HINT) };
                self.invalidate();
            }
            TIMER_PLAY => self.play_next(),
            TIMER_SLIDES => {
                let next = self.stage.current() + 1;
                self.stage.go(&self.pages(), if next < self.story.borrow().count() { next } else { 0 }, None, false);
                self.invalidate();
            }
            _ => {}
        }
    }

    pub fn hint_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_HINT, 520, None) };
    }

    // GIFs.

    pub fn play(&self, frames: Vec<(Arc<Pixels>, u32)>) {
        self.playing.replace(Some(Playing { frames, at: 0, on: true }));
        unsafe { SetTimer(Some(self.hwnd), TIMER_PLAY, 10, None) };
    }

    pub fn toggle_play(&self) {
        let on = self.playing.borrow_mut().as_mut().map(|p| {
            p.on = !p.on;
            p.on
        });
        if on == Some(true) {
            unsafe { SetTimer(Some(self.hwnd), TIMER_PLAY, 10, None) };
        }
        self.invalidate();
    }

    fn play_next(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_PLAY) };
        let next = {
            let mut playing = self.playing.borrow_mut();
            let Some(p) = playing.as_mut().filter(|p| p.on) else { return };
            p.at = (p.at + 1) % p.frames.len();
            p.frames[p.at].clone()
        };
        if let (Some(skin), Some(page)) = (self.skin(), self.page(0)) {
            self.stage.loaded(&skin.gfx, page.leaf, next.0);
        }
        unsafe { SetTimer(Some(self.hwnd), TIMER_PLAY, next.1.max(10), None) };
        self.invalidate();
    }

    fn on_close(&self) {
        self.end_typing();
        self.leave_form();
        if self.busy.borrow().is_some() {
            return;
        }
        if self.is_changed() {
            return self.show_leaving();
        }
        self.leave();
    }

    pub fn leave(&self) {
        self.remember();
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }

    fn remember(&self) {
        let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let _ = unsafe { GetWindowPlacement(self.hwnd, &mut place) };
        if let Some(Windowed { place: before, .. }) = self.full.get() {
            place = before;
        }
        let r = place.rcNormalPosition;
        let maximized = place.showCmd == SW_SHOWMAXIMIZED.0 as u32;
        let (side, current) = (self.side_width.get(), self.stage.current());
        let document = self.is_pdf().then(|| self.file()).flatten();
        Store::change(|s| {
            s.window = Some([r.left, r.top, width(&r), height(&r)]);
            s.maximized = maximized;
            s.side_width = Some(side);
            if let Some(path) = document {
                let place = s.place_mut(&path);
                place.page = current;
                place.last = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            }
        });
    }

    fn on_drop(&self, drop: HDROP) {
        let files: Vec<PathBuf> = unsafe {
            let count = DragQueryFileW(drop, u32::MAX, None);
            (0..count)
                .map(|i| {
                    let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                    DragQueryFileW(drop, i, Some(&mut name));
                    PathBuf::from(from_wide(&name))
                })
                .collect()
        };
        let mut at = POINT::default();
        let _ = unsafe { DragQueryPoint(drop, &mut at) };
        unsafe { DragFinish(drop) };
        let p = (at.x as f32, at.y as f32);
        let on_side = self.areas().side.is_some_and(|r| contains(&r, p.0, p.1)) || self.side.get() == Side::Sheet;
        if self.is_empty() {
            self.load(files);
        } else if self.is_pdf() && on_side && matches!(self.side.get(), Side::Thumbs | Side::Sheet) {
            let to = self.thumb_gap(p);
            self.insert_files(files, to);
        } else {
            open_elsewhere(&files);
        }
    }

    pub fn move_pages(&self, chosen: &[usize], to: usize) {
        self.story.borrow_mut().change(tr("the move", "el movimiento"), false, |s| {
            let order = moved(s.pages.len(), chosen, to);
            s.pages = order.iter().map(|i| s.pages[*i].clone()).collect();
        });
        self.clear();
        self.wake();
    }

    #[cfg(debug_assertions)]
    fn log_state(&self) {
        let pages = self.pages();
        let place = self.stage.place(&pages, self.stage.current());
        log!(
            "STATE loupe={} at={:?} press={:?} pop={:?} draft={} file={:?} pages={} current={} zoom={:.3} aim={:.3} scroll={:?} side={:?} tool={:?} chosen={:?} remark={:?} selected={:?} area={:?} found={}/{:?} changed={} undo={:?} place=[{:.0},{:.0}] marks={} letters={} busy={:?} card={} trouble={:?}",
            self.loupe.get(), self.pointer.get(), self.press.borrow(), self.pop.get().map(|p| p.0), self.draft.borrow().is_some(), self.file().and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned())), pages.len(), self.stage.current(), self.stage.zoom(), self.stage.aim(&pages), self.stage.scrolled(), self.side.get(), self.tool.get(), self.chosen.get(), self.remark.get(),
            self.selected_text().map(|t| t.chars().take(60).collect::<String>()), self.area.get().map(|(i, r)| (i, r.left, r.top, r.right, r.bottom)), self.found.borrow().list.len(), self.found.borrow().at,
            self.is_changed(), self.story.borrow().undoes(), place.e, place.f, pages.get(self.stage.current()).map_or(0, |p| self.marks(p).len()),
            pages.get(self.stage.current()).and_then(|p| self.content(p)).map_or(0, |c| c.letters.len()), self.busy.borrow(), self.card.borrow().is_some(), self.trouble.borrow().values().next(),
        );
    }
}

#[cfg(debug_assertions)]
static HOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How much larger things are under the magnifier.
const LOUPE: f32 = 2.5;

/// Where a letter starts, in bytes, from its place in the units of Windows.
pub fn byte_at(text: &str, units: usize) -> usize {
    let mut count = 0;
    for (i, c) in text.char_indices() {
        if count >= units {
            return i;
        }
        count += c.len_utf16();
    }
    text.len()
}

/// The windows of documents there are.
pub fn windows_open() -> Vec<HWND> {
    let mut out = Vec::new();
    let mut last = None;
    while let Ok(hwnd) = unsafe { FindWindowExW(None, last, CLASS, PCWSTR::null()) } {
        if hwnd.is_invalid() {
            break;
        }
        out.push(hwnd);
        last = Some(hwnd);
    }
    out
}

fn file_number(path: &Path) -> isize {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    path.to_string_lossy().to_lowercase().hash(&mut h);
    (h.finish() as isize) | 1
}

impl Window {
    /// Lets other starts of the program find the file that is open here.
    pub fn sign(&self, path: &Path) {
        let mark = windows::Win32::Foundation::HANDLE(file_number(path) as *mut _);
        let _ = unsafe { SetPropW(self.hwnd, FILE_MARK, Some(mark)) };
    }
}

/// The window where a file is open already.
fn window_of(path: &Path) -> Option<HWND> {
    windows_open().into_iter().find(|h| unsafe { GetPropW(*h, FILE_MARK) }.0 as isize == file_number(path))
}

/// Opens files in other windows: each document in its own, and all the pictures together.
pub fn open_elsewhere(files: &[PathBuf]) {
    let Ok(own) = std::env::current_exe() else { return };
    let (pictures, others): (Vec<_>, Vec<_>) = files.iter().partition(|f| picture::is_picture(f));
    let quoted = |list: &[&PathBuf]| list.iter().map(|f| format!("\"{}\"", f.display())).collect::<Vec<_>>().join(" ");
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let open = |list: &[&PathBuf]| {
        if let Err(e) = process::spawn(&own, &quoted(list)) {
            log!("another window: {e}");
        }
    };
    if !pictures.is_empty() {
        open(&pictures);
    }
    others.iter().for_each(|f| open(&[f]));
}

pub fn title(hwnd: HWND, name: &str) {
    let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(name)) };
}

/// Says how many there are of something.
pub fn counted(n: usize, one: (&str, &str), many: (&str, &str)) -> String {
    let word = if n == 1 { one } else { many };
    format!("{n} {}", if spanish() { word.1 } else { word.0 })
}

pub fn aligned(side: Align) -> char {
    match side {
        Align::Left => '\u{E8E4}',
        Align::Center => '\u{E8E3}',
        Align::Right => '\u{E8E2}',
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let default = || DefWindowProcW(hwnd, msg, w, l);
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window;
        if raw.is_null() {
            return default();
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let window = Rc::from_raw(raw);
        if window.buttons.watch(hwnd, msg, w) {
            window.invalidate();
        }
        if !window.is_full()
            && let Some(result) = frame::handle(hwnd, msg, w, l, |p| window.is_caption(p))
        {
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
            WM_SIZE => {
                let (w, h) = window.client();
                if w == 0 || h == 0 {
                    return LRESULT(0); // Minimized.
                }
                let Some(skin) = window.skin() else { return LRESULT(0) };
                if skin.surface.resize(w as u32, h as u32).is_err() {
                    window.rebuild_in(200);
                } else {
                    window.arrange();
                    if !window.ready.replace(true) || window.stage.wish.get() == Zoom::Fit {
                        window.stage.settle(&window.pages());
                    }
                    window.paint();
                }
            }
            WM_GETMINMAXINFO => {
                let s = frame::scale(hwnd);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (560.0 * s) as i32, y: (360.0 * s) as i32 };
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                window.rebuild_in(10);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if w.0 as u32 != SPI_SETWORKAREA.0 {
                    window.rebuild_in(200);
                }
            }
            WM_ACTIVATE if w.0 & 0xFFFF != 0 => {
                window.look_at_file();
                return default();
            }
            WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT => {
                SetCursor(LoadCursorW(None, window.pointer_shape()).ok());
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                let p = point();
                if window.pointer.get() == p {
                    return LRESULT(0);
                }
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                window.on_move(p);
            }
            // To look at what depends on where the pointer is, without touching that of the user.
            #[cfg(debug_assertions)]
            WM_MOUSELEAVE if HOLD.load(std::sync::atomic::Ordering::Relaxed) => {}
            WM_MOUSELEAVE => {
                if matches!(*window.press.borrow(), Press::None) {
                    window.pointer.set((-1.0, -1.0));
                }
                window.invalidate();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => window.on_down(point()),
            WM_LBUTTONUP => window.on_up(point()),
            WM_MBUTTONDOWN => {
                let p = point();
                if contains(&window.stage.room.get(), p.0, p.1) {
                    SetCapture(hwnd);
                    window.press_stage(p, true);
                }
            }
            WM_MBUTTONUP => window.on_up(point()),
            WM_XBUTTONUP => window.run(if (w.0 >> 16) & 0xFFFF == 1 { Order::Back } else { Order::Forward }),
            WM_RBUTTONUP => {
                window.pointer.set(point());
                window.context_menu(point(), cursor());
            }
            WM_CAPTURECHANGED => {
                if HWND(l.0 as *mut _) != hwnd && !matches!(*window.press.borrow(), Press::None | Press::Bars) {
                    window.press.replace(Press::None);
                    window.draft.replace(None);
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let mut p = point_from(l);
                let _ = ScreenToClient(hwnd, &mut p);
                window.on_wheel(hiword(w), (p.x as f32, p.y as f32), msg == WM_MOUSEHWHEEL);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let alt = key_down(VK_MENU.0);
                if !window.on_key(VIRTUAL_KEY(w.0 as u16), alt) {
                    return default();
                }
            }
            WM_CHAR => window.on_char(w.0 as u16),
            WM_SYSCHAR => {}
            WM_TIMER => window.on_timer(w.0),
            WM_DROPFILES => window.on_drop(HDROP(w.0 as *mut _)),
            engine::MSG_DONE => engine::receive(&*window, l),
            WM_QUERYENDSESSION => return LRESULT(!window.is_changed() as isize),
            WM_CLOSE => window.on_close(),
            m if m == ipc::config_message() => window.reload(),
            #[cfg(debug_assertions)]
            m if m == RegisterWindowMessageW(w!("Velora.Preview.State")) => window.log_state(),
            // A key with its modifiers, which nobody is pressing.
            #[cfg(debug_assertions)]
            m if m == RegisterWindowMessageW(w!("Velora.Preview.Keys")) => {
                let with = |bit: usize| w.0 & bit != 0;
                window.keys(VIRTUAL_KEY(w.0 as u16 & 0xFF), with(0x100), with(0x200), with(0x400));
            }
            WM_NCDESTROY => {
                let _ = RemovePropW(hwnd, FILE_MARK);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(raw));
                PostQuitMessage(0);
                return default();
            }
            _ => return default(),
        }
        LRESULT(0)
    }
}

/// Opens files in a window of their own, or brings forward the one where they are.
pub fn run(files: Vec<PathBuf>) {
    if let [file] = &files[..]
        && let Some(hwnd) = window_of(file)
    {
        unsafe {
            let _ = ShowWindowAsync(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    #[cfg(debug_assertions)]
    HOLD.store(std::env::var_os("VELORA_HOLD").is_some(), std::sync::atomic::Ordering::Relaxed);
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) } {
        return log!("OleInitialize: {e}");
    }
    let _window = match Window::open(files) {
        Ok(window) => window,
        Err(e) => return log!("start: {e}"),
    };
    run_message_loop();
}

/// A square of letters for the clipboard and other places that want text.
pub fn copy_text(hwnd: HWND, text: &str) {
    if let Err(e) = clipboard::set_text(hwnd, text) {
        log!("copy: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_found_from_the_units_of_windows() {
        assert_eq!([0, 1, 2, 4, 9].map(|u| byte_at("aé😀b", u)), [0, 1, 3, 7, 8]);
    }

    #[test]
    fn a_file_has_the_same_number_however_it_is_written() {
        assert_eq!(file_number(Path::new(r"C:\A\b.PDF")), file_number(Path::new(r"c:\a\B.pdf")));
        assert_ne!(file_number(Path::new(r"C:\A\b.PDF")), file_number(Path::new(r"C:\A\c.PDF")));
    }
}
