//! Choosing a part of the screen and writing on it, as Flameshot does. It knows nothing about windows: it is told what
//! the mouse and the keyboard do, and says what has to happen, so that it can be tested without taking the screen.

use crate::draw::{self, Ink};
use crate::marks::{Manner, Mark, Point, TOOLS, Tool, around, grown, straight};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use velora_core::config::Config;
use velora_core::shortcuts;
use velora_core::gfx::{self, Bitmap, Canvas, Gfx, Pixels, RectF, contains, rect};
use velora_core::i18n::tr;
use velora_core::theme::schema::{self, Kind as OptionKind};
use velora_core::theme::{Color, Theme};
use velora_core::ui::{self, Align, Event, Fonts, Ui, id, inset};
use velora_core::{clipboard, config};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result};
use windows_numerics::Matrix3x2;

pub struct View {
    pub gfx: Rc<Gfx>,
    pub theme: Theme,
    pub config: Config,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Picture,
    Video,
}

/// What the program has to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Close,
    /// Keep the picture as Enter does.
    Accept,
    Copy,
    Save,
    SaveAs,
    Pin,
    /// With a menu under this place.
    OpenWith(RectF),
    Record,
    /// Again, in some seconds.
    Later,
    Folder,
    Settings,
    /// Choose the value of an option, with a menu under this place.
    Choose(&'static str, RectF),
    /// The options changed.
    Changed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub ctrl: bool,
    pub shift: bool,
}

/// What the mouse is doing while a button is down.
#[derive(Clone, Debug, PartialEq)]
enum Doing {
    Nothing,
    /// On a button.
    Panel,
    /// Choosing the area, from this corner.
    Area(Point),
    /// Moving the area: where the pointer was, and where the area was.
    Carry(Point, RectF),
    /// Changing its size by one of the handles.
    Size(usize, RectF),
    Draw,
    /// Moving a mark, or one of its ends.
    Shift(Point),
    End(usize),
    /// Choosing among the colours around the pointer.
    Ring,
}

struct Typing {
    index: usize,
    /// In bytes.
    caret: usize,
    before: Vec<Mark>,
    since: Instant,
}

/// What stays from one time to the next.
#[derive(Clone, Debug, PartialEq)]
pub struct Memory {
    pub color: Color,
    pub sizes: HashMap<char, f32>,
    pub manner: Manner,
    pub options: bool,
    pub area: Option<[f32; 4]>,
}

impl Default for Memory {
    fn default() -> Self {
        Self { color: PALETTE[0], sizes: HashMap::new(), manner: Manner::default(), options: true, area: None }
    }
}

impl Memory {
    pub fn read(value: &Value) -> Self {
        let usual = Self::default();
        let sizes = value["sizes"].as_object().into_iter().flatten();
        Self {
            color: value["color"].as_str().and_then(Color::parse).unwrap_or(usual.color),
            sizes: sizes.filter_map(|(k, v)| Some((k.chars().next()?, v.as_f64()?.clamp(1.0, 100.0) as f32))).collect(),
            manner: serde_json::from_value(value["manner"].clone()).unwrap_or_default(),
            options: value["options"].as_bool().unwrap_or(usual.options),
            area: serde_json::from_value(value["area"].clone()).ok(),
        }
    }

    pub fn write(&self) -> Value {
        let sizes: serde_json::Map<String, Value> = self.sizes.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        json!({"color": self.color.hex(), "sizes": sizes, "manner": self.manner, "options": self.options, "area": self.area})
    }
}

pub const PALETTE: [Color; 10] = [
    Color::rgb(0xE8, 0x3B, 0x3B),
    Color::rgb(0xF7, 0x8B, 0x2D),
    Color::rgb(0xFF, 0xC8, 0x3D),
    Color::rgb(0x2F, 0xB3, 0x5A),
    Color::rgb(0x00, 0xB7, 0xC3),
    Color::rgb(0x2B, 0x88, 0xE6),
    Color::rgb(0x8E, 0x62, 0xD9),
    Color::rgb(0xE3, 0x3C, 0x9C),
    Color::rgb(0xFF, 0xFF, 0xFF),
    Color::rgb(0x14, 0x14, 0x14),
];

/// A place on a bar.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    Tool(Tool),
    /// The colour, which opens the options.
    Color,
    Gap,
    Do(Act),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Act {
    Undo,
    Redo,
    ToVideo,
    ToPicture,
    Pin,
    OpenWith,
    Copy,
    Save,
    Close,
    Everything,
    Later,
    Folder,
    Settings,
    Sound,
    Microphone,
    Pointer,
    Clicks,
    Quality,
    Fps,
    Record,
}

impl Act {
    fn glyph(self, config: &Config) -> char {
        match self {
            Self::Undo => '\u{E7A7}',
            Self::Redo => '\u{E7A6}',
            Self::ToVideo => '\u{E714}',
            Self::ToPicture => '\u{E722}',
            Self::Pin => '\u{E718}',
            Self::OpenWith => '\u{E7AC}',
            Self::Copy => '\u{E8C8}',
            Self::Save => '\u{E74E}',
            Self::Close => '\u{E711}',
            Self::Everything => '\u{E7F4}',
            Self::Later => '\u{E916}',
            Self::Folder => '\u{E8B7}',
            Self::Settings => '\u{E713}',
            Self::Sound if config.record.sound => '\u{E767}',
            Self::Sound => '\u{E74F}',
            Self::Microphone if config.record.microphone => '\u{E720}',
            Self::Microphone => '\u{EC54}',
            Self::Pointer => '\u{E8B0}',
            Self::Clicks => '\u{E815}',
            Self::Quality | Self::Fps => '\u{E70D}',
            Self::Record => '\u{E7C8}',
        }
    }

    /// What it is called, and the keys that do the same.
    fn tip(self, config: &Config) -> String {
        let on = |now: bool| if now { tr("on", "sí") } else { tr("off", "no") };
        match self {
            Self::Undo => with_keys(tr("Undo", "Deshacer"), "Ctrl+Z"),
            Self::Redo => with_keys(tr("Redo", "Rehacer"), "Ctrl+Shift+Z"),
            Self::ToVideo => tr("Record this area", "Grabar esta zona").into(),
            Self::ToPicture => tr("Take a picture instead", "Mejor una imagen").into(),
            Self::Pin => with_keys(tr("Pin over everything", "Fijar encima de todo"), "Ctrl+P"),
            Self::OpenWith => with_keys(tr("Open with…", "Abrir con…"), "Ctrl+O"),
            Self::Copy => with_keys(tr("Copy", "Copiar"), "Ctrl+C"),
            Self::Save => with_keys(tr("Save", "Guardar"), "Ctrl+S"),
            Self::Close => format!("{} · Esc", tr("Close", "Cerrar")),
            Self::Everything => with_keys(tr("The whole screen", "Toda la pantalla"), "Ctrl+A"),
            Self::Later => tr("In 3 seconds, to catch an open menu", "En 3 segundos, para capturar un menú abierto").into(),
            Self::Folder => tr("Open the folder", "Abrir la carpeta").into(),
            Self::Settings => tr("Settings", "Configuración").into(),
            Self::Sound => format!("{}: {}", tr("Sound of the computer", "Sonido del equipo"), on(config.record.sound)),
            Self::Microphone => format!("{}: {}", tr("Microphone", "Micrófono"), on(config.record.microphone)),
            Self::Pointer => format!("{}: {}", tr("Pointer", "Puntero"), on(config.record.pointer)),
            Self::Clicks => format!("{}: {}", tr("Mark the clicks", "Marcar los clics"), on(config.record.clicks)),
            Self::Quality => tr("Quality of the MP4", "Calidad del MP4").into(),
            Self::Fps => tr("Frames per second", "Fotogramas por segundo").into(),
            Self::Record => tr("Record · Enter", "Grabar · Enter").into(),
        }
    }

    /// A button with words, instead of a symbol alone.
    fn label(self, config: &Config) -> Option<String> {
        match self {
            Self::Quality => Some(format!("{} · {}", chosen("record.quality", &config.record.quality), chosen("record.codec", &config.record.codec))),
            Self::Fps => Some(format!("{} fps", config.record.fps)),
            Self::Record => Some(tr("Record", "Grabar").into()),
            _ => None,
        }
    }
}

/// The first words of what an option says about its value.
pub fn chosen(path: &str, value: &str) -> &'static str {
    let Some(OptionKind::Choice(choices)) = schema::find(schema::CONFIG, path).map(|i| i.kind) else { return "" };
    let text = choices.iter().find(|(v, _)| *v == value).map_or("", |(_, text)| schema::localized(*text));
    text.split(':').next().unwrap_or(text)
}

/// What there was on screen.
pub struct Screen {
    pub picture: Pixels,
    /// With their scales, in pixels of the picture. The first is the main one.
    pub monitors: Vec<(RectF, f32)>,
    /// From the front to the back.
    pub windows: Vec<RectF>,
    pub pointer: Point,
}

/// One of the ways a tool can work: its symbol, its name, whether it is on, and how to choose it.
type Way = (char, &'static str, bool, fn(&mut Manner));

pub struct Editor {
    pub view: RefCell<Rc<View>>,
    pub base: Pixels,
    pub bitmap: Bitmap,
    /// The same, blurred and small, for what is behind the bars.
    haze: Bitmap,
    /// With their scales, in pixels of the picture. The first is the main one.
    monitors: Vec<(RectF, f32)>,
    /// Windows from the front to the back.
    windows: Vec<RectF>,
    fonts: RefCell<Vec<(f32, Rc<Fonts>)>>,
    pub kind: Cell<Kind>,
    /// Whether the picture is kept as soon as the area is chosen.
    at_once: bool,
    pub area: Cell<Option<RectF>>,
    tool: Cell<Tool>,
    pub marks: RefCell<Vec<Mark>>,
    undone: RefCell<Vec<Vec<Mark>>>,
    done: RefCell<Vec<Vec<Mark>>>,
    /// The marks before the mouse was pressed.
    before: RefCell<Vec<Mark>>,
    selected: Cell<Option<usize>>,
    doing: RefCell<Doing>,
    typing: RefCell<Option<Typing>>,
    pub memory: RefCell<Memory>,
    ring: Cell<Option<Point>>,
    spectrum: Cell<bool>,
    dropper: Cell<bool>,
    pointer: Cell<Point>,
    active: Cell<Option<u64>>,
    /// Where bars were painted, which take the mouse.
    panels: RefCell<Vec<RectF>>,
    tip: RefCell<Option<(String, RectF)>>,
    /// The thickness, for a moment after it changes.
    note: Cell<Option<Instant>>,
    pieces: RefCell<HashMap<[i32; 6], (Bitmap, RectF)>>,
}

const ROW: f32 = 34.0;
/// Stands for a symbol that is drawn.
const PLATE: char = '\u{0}';

fn middle(r: &RectF) -> Point {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}

/// The corners and sides of the area, from the top left and round to the right.
fn handles(r: &RectF) -> [Point; 8] {
    let (x, y) = middle(r);
    [
        (r.left, r.top), (x, r.top), (r.right, r.top), (r.right, y), (r.right, r.bottom), (x, r.bottom), (r.left, r.bottom), (r.left, y),
    ]
}

/// The area after dragging one of its handles. `mirror` does the same on the other side.
fn resized(r: &RectF, handle: usize, to: Point, mirror: bool) -> RectF {
    let mut new = *r;
    if matches!(handle, 0 | 6 | 7) {
        new.left = to.0;
        if mirror {
            new.right = r.right + (r.left - to.0);
        }
    }
    if matches!(handle, 2..=4) {
        new.right = to.0;
        if mirror {
            new.left = r.left - (to.0 - r.right);
        }
    }
    if matches!(handle, 0..=2) {
        new.top = to.1;
        if mirror {
            new.bottom = r.bottom + (r.top - to.1);
        }
    }
    if matches!(handle, 4..=6) {
        new.bottom = to.1;
        if mirror {
            new.top = r.top - (to.1 - r.bottom);
        }
    }
    new
}

/// Where the bars go, for an area: under it, above it, or inside when it leaves no room. Also says whether they grow
/// upwards. `size` is that of all of them together.
fn beside(area: &RectF, monitor: &RectF, size: Point, gap: f32) -> (Point, bool) {
    let (w, h) = size;
    let x = ((area.left + area.right - w) / 2.0).max(monitor.left + gap).min(monitor.right - gap - w).max(monitor.left);
    let below = area.bottom + gap;
    let above = area.top - gap - h;
    if below + h + gap <= monitor.bottom {
        ((x.round(), below.round()), false)
    } else if above >= monitor.top + gap {
        ((x.round(), above.round()), true)
    } else {
        ((x.round(), (area.bottom.min(monitor.bottom) - gap - h).round()), true)
    }
}

impl Editor {
    pub fn new(view: Rc<View>, screen: Screen, kind: Kind, at_once: bool, memory: Memory) -> Result<Self> {
        let Screen { picture: base, monitors, windows, pointer } = screen;
        let bitmap = view.gfx.bitmap(&base)?;
        // At a quarter of its size nobody can tell, and it costs a sixteenth.
        let haze = view.gfx.blurred(&bitmap, 0.25, 9.0)?;
        let whole = rect(0.0, 0.0, base.width as f32, base.height as f32);
        let area = memory.area.filter(|_| view.config.capture.last_area && !at_once).map(|[left, top, right, bottom]| RectF { left, top, right, bottom });
        let area = area.filter(|a| a.left >= 0.0 && a.top >= 0.0 && a.right <= whole.right && a.bottom <= whole.bottom && a.right - a.left > 8.0 && a.bottom - a.top > 8.0);
        Ok(Self {
            view: RefCell::new(view),
            base,
            bitmap,
            haze,
            monitors,
            windows,
            fonts: RefCell::default(),
            kind: Cell::new(kind),
            at_once,
            area: Cell::new(area),
            tool: Cell::new(Tool::Move),
            marks: RefCell::default(),
            undone: RefCell::default(),
            done: RefCell::default(),
            before: RefCell::default(),
            selected: Cell::default(),
            doing: RefCell::new(Doing::Nothing),
            typing: RefCell::default(),
            memory: RefCell::new(memory),
            ring: Cell::default(),
            spectrum: Cell::default(),
            dropper: Cell::default(),
            pointer: Cell::new(pointer),
            active: Cell::default(),
            panels: RefCell::default(),
            tip: RefCell::default(),
            note: Cell::default(),
            pieces: RefCell::default(),
        })
    }

    fn view(&self) -> Rc<View> {
        self.view.borrow().clone()
    }

    fn whole(&self) -> RectF {
        rect(0.0, 0.0, self.base.width as f32, self.base.height as f32)
    }

    fn monitor_at(&self, p: Point) -> (RectF, f32) {
        let whole = (self.whole(), 1.0);
        *self.monitors.iter().find(|(r, _)| contains(r, p.0, p.1)).or(self.monitors.first()).unwrap_or(&whole)
    }

    /// The monitor where the bars are.
    pub fn monitor(&self) -> (RectF, f32) {
        self.monitor_at(self.area.get().map_or(self.pointer.get(), |a| middle(&a)))
    }

    fn fonts(&self, s: f32) -> Result<Rc<Fonts>> {
        if let Some((_, fonts)) = self.fonts.borrow().iter().find(|(scale, _)| *scale == s) {
            return Ok(fonts.clone());
        }
        let view = self.view();
        let fonts = Rc::new(Fonts::new(&view.gfx, &view.theme, s)?);
        self.fonts.borrow_mut().push((s, fonts.clone()));
        Ok(fonts)
    }

    fn ink<R>(&self, f: impl FnOnce(&Ink) -> R) -> R {
        let view = self.view();
        f(&Ink { gfx: &view.gfx, base: &self.base, family: &view.theme.fonts.text, pieces: &self.pieces })
    }

    /// The chosen area with everything on it.
    pub fn picture(&self) -> Result<Pixels> {
        self.finish_typing();
        let area = self.area.get().unwrap_or(self.whole());
        self.ink(|ink| draw::finish(ink, &self.bitmap, &area, &self.marks.borrow()))
    }

    // History.

    fn remember(&self, before: Vec<Mark>) {
        if *self.marks.borrow() != before {
            self.done.borrow_mut().push(before);
            self.undone.borrow_mut().clear();
        }
    }

    fn step(&self, from: &RefCell<Vec<Vec<Mark>>>, to: &RefCell<Vec<Vec<Mark>>>) {
        self.finish_typing();
        let Some(marks) = from.borrow_mut().pop() else { return };
        to.borrow_mut().push(self.marks.replace(marks));
        self.selected.set(None);
    }

    fn undo(&self) {
        self.step(&self.done, &self.undone);
    }

    fn redo(&self) {
        self.step(&self.undone, &self.done);
    }

    // Tools.

    pub fn choose_tool(&self, tool: Tool) {
        self.finish_typing();
        self.selected.set(None);
        self.spectrum.set(false);
        // Choosing it again leaves it.
        self.tool.set(if self.tool.get() == tool { Tool::Move } else { tool });
    }

    /// The tool the options are about: that of the chosen mark, or the one in the hand.
    fn subject(&self) -> Tool {
        self.selected.get().and_then(|i| self.marks.borrow().get(i).map(|m| m.tool)).unwrap_or(self.tool.get())
    }

    fn size(&self, tool: Tool) -> f32 {
        self.memory.borrow().sizes.get(&tool.key()).copied().unwrap_or(tool.usual_size())
    }

    fn set_size(&self, size: f32) {
        let (tool, s) = (self.subject(), self.monitor().1);
        if !tool.has_size() {
            return;
        }
        let size = size.clamp(1.0, 100.0);
        self.memory.borrow_mut().sizes.insert(tool.key(), size);
        self.change_selected(|m| m.size = size * s);
        self.note.set(Some(Instant::now()));
    }

    fn set_color(&self, color: Color) {
        self.memory.borrow_mut().color = color;
        self.change_selected(|m| m.color = color);
    }

    fn set_manner(&self, change: impl Fn(&mut Manner)) {
        change(&mut self.memory.borrow_mut().manner);
        self.change_selected(|m| change(&mut m.manner));
    }

    /// Also counts for the text that is being written.
    fn change_selected(&self, change: impl Fn(&mut Mark)) {
        let typing = self.typing.borrow().as_ref().map(|t| t.index);
        let Some(index) = typing.or(self.selected.get()) else { return };
        let before = self.marks.borrow().clone();
        if let Some(mark) = self.marks.borrow_mut().get_mut(index) {
            change(mark);
        }
        self.measure(index);
        if typing.is_none() {
            // A slider moves many times; undoing goes back to where it was.
            let mut done = self.done.borrow_mut();
            let same = self.active.get().is_some() && done.last().is_some_and(|b| b.len() == before.len());
            if !same && *self.marks.borrow() != before {
                done.push(before);
                self.undone.borrow_mut().clear();
            }
        }
    }

    fn measure(&self, index: usize) {
        let Some(mark) = self.marks.borrow().get(index).filter(|m| m.tool == Tool::Text).cloned() else { return };
        let extent = self.ink(|ink| ink.extent(&mark));
        self.marks.borrow_mut()[index].extent = extent;
    }

    fn mark_at(&self, p: Point) -> Option<usize> {
        let room = 5.0 * self.monitor().1;
        self.marks.borrow().iter().rposition(|m| m.is_at(p, room))
    }

    fn handle_at(&self, p: Point) -> Option<usize> {
        let (area, reach) = (self.area.get()?, 9.0 * self.monitor().1);
        // Corners first: on a small area they are on top of the sides.
        [0, 2, 4, 6, 1, 3, 5, 7].into_iter().find(|i| {
            let h = handles(&area)[*i];
            (h.0 - p.0).abs() <= reach && (h.1 - p.1).abs() <= reach
        })
    }

    fn window_at(&self, p: Point) -> Option<RectF> {
        self.windows.iter().find(|r| contains(r, p.0, p.1)).copied()
    }

    fn on_panel(&self, p: Point) -> bool {
        self.panels.borrow().iter().any(|r| contains(r, p.0, p.1))
    }

    /// The area being chosen, or the window a click would choose.
    fn preview(&self) -> Option<RectF> {
        let p = self.pointer.get();
        if let Doing::Area(start) = &*self.doing.borrow()
            && self.is_dragged(*start, p)
        {
            return Some(self.fit(around(*start, (p.0 + 1.0, p.1 + 1.0))));
        }
        self.area.get().or_else(|| self.window_at(p).filter(|_| !self.on_panel(p)))
    }

    fn is_dragged(&self, from: Point, to: Point) -> bool {
        let slip = 4.0 * self.monitor_at(from).1;
        (from.0 - to.0).abs() > slip || (from.1 - to.1).abs() > slip
    }

    /// In whole pixels, inside the picture, and never empty.
    fn fit(&self, r: RectF) -> RectF {
        let (w, h) = (self.base.width as f32, self.base.height as f32);
        let r = around((r.left.round(), r.top.round()), (r.right.round(), r.bottom.round()));
        let (left, top) = (r.left.clamp(0.0, w - 1.0), r.top.clamp(0.0, h - 1.0));
        RectF { left, top, right: r.right.clamp(left + 1.0, w), bottom: r.bottom.clamp(top + 1.0, h) }
    }

    /// The same size, moved until it is inside.
    fn carried(&self, r: RectF, dx: f32, dy: f32) -> RectF {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let left = (r.left + dx).round().clamp(0.0, (self.base.width as f32 - w).max(0.0));
        let top = (r.top + dy).round().clamp(0.0, (self.base.height as f32 - h).max(0.0));
        rect(left, top, w, h)
    }

    fn set_area(&self, area: RectF) {
        self.area.set(Some(area));
        self.memory.borrow_mut().area = Some([area.left, area.top, area.right, area.bottom]);
    }

    fn chosen_area(&self, area: RectF) -> Option<Outcome> {
        self.set_area(self.fit(area));
        (self.at_once && self.kind.get() == Kind::Picture).then_some(Outcome::Accept)
    }

    fn everything(&self) -> Option<Outcome> {
        let all = if self.kind.get() == Kind::Video { self.monitor_at(self.pointer.get()).0 } else { self.whole() };
        self.chosen_area(all)
    }

    // Mouse.

    /// Where the pointer is. Returns what to do, when a control was being dragged.
    pub fn moved(&self, p: Point, held: Held) -> Option<Outcome> {
        let last = self.pointer.replace(p);
        let doing = self.doing.borrow().clone();
        match doing {
            Doing::Panel => return self.panels(None, Event::Drag),
            Doing::Carry(from, area) => self.set_area(self.carried(area, p.0 - from.0, p.1 - from.1)),
            Doing::Size(handle, area) => {
                let to = (p.0.round(), p.1.round());
                self.set_area(self.fit(resized(&area, handle, to, held.shift)));
            }
            Doing::Draw => {
                if let Some(mark) = self.marks.borrow_mut().last_mut() {
                    if mark.tool == Tool::Pencil {
                        // Points that are too close only make the line shake.
                        if mark.path.last().is_none_or(|l| (l.0 - p.0).hypot(l.1 - p.1) >= 1.5) {
                            Rc::make_mut(&mut mark.path).push(p);
                        }
                    } else {
                        mark.to = if held.ctrl { straight(mark.tool, mark.from, p) } else { p };
                    }
                }
            }
            Doing::Shift(_) => {
                if let Some(mark) = self.selected.get().and_then(|i| std::cell::RefMut::filter_map(self.marks.borrow_mut(), |m| m.get_mut(i)).ok()).as_deref_mut() {
                    mark.shift(p.0 - last.0, p.1 - last.1);
                }
            }
            Doing::End(end) => {
                let mut marks = self.marks.borrow_mut();
                if let Some(mark) = self.selected.get().and_then(|i| marks.get_mut(i)) {
                    let other = if end == 0 { mark.to } else { mark.from };
                    let to = if held.ctrl { straight(mark.tool, other, p) } else { p };
                    if end == 0 { mark.from = to } else { mark.to = to }
                }
            }
            Doing::Nothing | Doing::Area(_) | Doing::Ring => {}
        }
        None
    }

    pub fn pressed(&self, p: Point, held: Held, twice: bool) -> Option<Outcome> {
        self.pointer.set(p);
        if self.ring.get().is_some() {
            self.pick_from_ring();
            return None;
        }
        if self.on_panel(p) {
            self.doing.replace(Doing::Panel);
            return self.panels(None, Event::Press);
        }
        self.spectrum.set(false);
        if self.dropper.replace(false) {
            if let Some(color) = self.color_at(p) {
                self.set_color(color);
            }
            return None;
        }
        self.before.replace(self.marks.borrow().clone());
        let Some(area) = self.area.get() else {
            self.doing.replace(Doing::Area(p));
            return None;
        };
        // A click on the text being written moves the caret; anywhere else ends it.
        let writing = self.typing.borrow().as_ref().map(|t| t.index);
        if let Some(index) = writing {
            if self.marks.borrow().get(index).is_some_and(|m| contains(&grown(&m.bounds(), 4.0), p.0, p.1)) {
                self.place_caret(p);
                return None;
            }
            self.finish_typing();
        }
        if let Some(handle) = self.handle_at(p) {
            self.doing.replace(Doing::Size(handle, area));
            return None;
        }
        if self.kind.get() == Kind::Video {
            let inside = contains(&area, p.0, p.1);
            if twice && inside {
                return Some(Outcome::Record);
            }
            self.doing.replace(if inside { Doing::Carry(p, area) } else { Doing::Area(p) });
            if !inside {
                self.area.set(None);
            }
            return None;
        }
        let tool = self.tool.get();
        if tool == Tool::Move {
            if let Some(end) = self.end_at(p) {
                self.doing.replace(Doing::End(end));
                return None;
            }
            let found = self.mark_at(p);
            if twice {
                match found {
                    Some(index) if self.marks.borrow()[index].tool == Tool::Text => {
                        self.write_on(index);
                        self.place_caret(p);
                        return None;
                    }
                    None if contains(&area, p.0, p.1) => return Some(Outcome::Accept),
                    _ => {}
                }
            }
            self.selected.set(found);
            if found.is_some() {
                self.doing.replace(Doing::Shift(p));
            } else if contains(&area, p.0, p.1) {
                self.doing.replace(Doing::Carry(p, area));
            } else if self.marks.borrow().is_empty() {
                // Outside, another one starts; not when there is something to lose.
                self.area.set(None);
                self.doing.replace(Doing::Area(p));
            }
            return None;
        }
        if !contains(&area, p.0, p.1) {
            return None;
        }
        if tool == Tool::Text {
            let found = self.marks.borrow().iter().rposition(|m| m.tool == Tool::Text && m.is_at(p, 2.0));
            match found {
                Some(index) => {
                    self.write_on(index);
                    self.place_caret(p);
                }
                None => {
                    let mut mark = self.new_mark(tool, p);
                    // The pointer is where the letters go, not at their corner.
                    mark.from.1 -= mark.letters() * 0.65 + draw::margin(&mark).1;
                    self.marks.borrow_mut().push(mark);
                    let last = self.marks.borrow().len() - 1;
                    self.write_on(last);
                }
            }
            return None;
        }
        let mut mark = self.new_mark(tool, p);
        if tool == Tool::Counter {
            mark.number = self.marks.borrow().iter().filter(|m| m.tool == Tool::Counter).map(|m| m.number).max().unwrap_or(0) + 1;
        }
        self.marks.borrow_mut().push(mark);
        self.doing.replace(Doing::Draw);
        let _ = held;
        None
    }

    fn new_mark(&self, tool: Tool, at: Point) -> Mark {
        let memory = self.memory.borrow();
        let size = memory.sizes.get(&tool.key()).copied().unwrap_or(tool.usual_size());
        Mark::new(tool, at, memory.color, size * self.monitor().1, memory.manner)
    }

    pub fn released(&self, p: Point) -> Option<Outcome> {
        self.pointer.set(p);
        let doing = self.doing.replace(Doing::Nothing);
        match doing {
            Doing::Panel => {
                let outcome = self.panels(None, Event::Release);
                self.active.set(None);
                return outcome;
            }
            Doing::Area(start) if self.is_dragged(start, p) => return self.chosen_area(around(start, (p.0 + 1.0, p.1 + 1.0))),
            Doing::Area(_) => return self.window_at(p).and_then(|r| self.chosen_area(r)),
            Doing::Draw => {
                let slip = self.marks.borrow().last().is_some_and(Mark::is_nothing);
                if slip {
                    self.marks.borrow_mut().pop();
                }
                self.remember(self.before.take());
            }
            Doing::Shift(_) | Doing::End(_) => self.remember(self.before.take()),
            _ => {}
        }
        None
    }

    /// The right button shows the colours around the pointer. One is chosen by letting it go there, or with a click.
    pub fn right_pressed(&self, p: Point) {
        self.pointer.set(p);
        self.finish_typing();
        if self.area.get().is_some() && self.kind.get() == Kind::Picture && !self.on_panel(p) {
            self.ring.set(if self.ring.get().is_some() { None } else { Some(p) });
            self.doing.replace(Doing::Ring);
        }
    }

    pub fn right_released(&self, p: Point) -> Option<Outcome> {
        self.pointer.set(p);
        if self.doing.replace(Doing::Nothing) == Doing::Ring && self.ring_choice().is_some() {
            self.pick_from_ring();
        }
        // Before choosing anything, it leaves.
        (self.area.get().is_none() && !self.on_panel(p)).then_some(Outcome::Close)
    }

    fn ring_place(&self, i: usize) -> Option<RectF> {
        let (x, y) = self.ring.get()?;
        let s = self.monitor().1;
        let angle = (i as f32 / PALETTE.len() as f32 - 0.25) * std::f32::consts::TAU;
        let (cx, cy, r) = (x + angle.cos() * 58.0 * s, y + angle.sin() * 58.0 * s, 14.0 * s);
        Some(rect(cx - r, cy - r, 2.0 * r, 2.0 * r))
    }

    fn ring_choice(&self) -> Option<Color> {
        let p = self.pointer.get();
        (0..PALETTE.len()).find(|i| self.ring_place(*i).is_some_and(|r| contains(&grown(&r, 3.0), p.0, p.1))).map(|i| PALETTE[i])
    }

    fn pick_from_ring(&self) {
        if let Some(color) = self.ring_choice() {
            self.set_color(color);
        }
        self.ring.set(None);
    }

    fn end_at(&self, p: Point) -> Option<usize> {
        let marks = self.marks.borrow();
        let reach = 8.0 * self.monitor().1;
        marks.get(self.selected.get()?)?.ends().iter().position(|e| (e.0 - p.0).hypot(e.1 - p.1) <= reach)
    }

    pub fn wheel(&self, notches: f32) {
        let tool = self.subject();
        if self.area.get().is_some() && self.kind.get() == Kind::Picture && tool.has_size() {
            self.set_size(self.size(tool) + notches);
        }
    }

    fn color_at(&self, p: Point) -> Option<Color> {
        let (x, y) = (p.0 as usize, p.1 as usize);
        let at = (y * self.base.width as usize + x) * 4;
        let pixel = self.base.data.get(at..at + 4).filter(|_| p.0 >= 0.0 && p.1 >= 0.0 && x < self.base.width as usize)?;
        Some(Color::rgb(pixel[2], pixel[1], pixel[0]))
    }

    pub fn cursor(&self) -> PCWSTR {
        let p = self.pointer.get();
        let doing = self.doing.borrow().clone();
        let by_handle = |i: usize| match i {
            0 | 4 => IDC_SIZENWSE,
            2 | 6 => IDC_SIZENESW,
            1 | 5 => IDC_SIZENS,
            _ => IDC_SIZEWE,
        };
        match doing {
            Doing::Size(i, _) => return by_handle(i),
            Doing::Carry(..) | Doing::Shift(_) => return IDC_SIZEALL,
            Doing::Panel => return IDC_ARROW,
            _ => {}
        }
        if self.ring.get().is_some() || self.on_panel(p) {
            return IDC_ARROW;
        }
        let Some(area) = self.area.get().filter(|_| !self.dropper.get()) else { return IDC_CROSS };
        if let Some(i) = self.handle_at(p) {
            return by_handle(i);
        }
        let inside = contains(&area, p.0, p.1);
        match self.tool.get() {
            _ if self.kind.get() == Kind::Video => if inside { IDC_SIZEALL } else { IDC_CROSS },
            Tool::Move if self.end_at(p).is_some() => IDC_CROSS,
            Tool::Move if inside || self.mark_at(p).is_some() => IDC_SIZEALL,
            Tool::Text if inside => IDC_IBEAM,
            _ if inside || self.marks.borrow().is_empty() => IDC_CROSS,
            _ => IDC_ARROW,
        }
    }

    // Writing.

    fn write_on(&self, index: usize) {
        let before = self.before.borrow().clone();
        let caret = self.marks.borrow()[index].text.len();
        self.selected.set(None);
        self.measure(index);
        self.typing.replace(Some(Typing { index, caret, before, since: Instant::now() }));
    }

    pub fn is_typing(&self) -> bool {
        self.typing.borrow().is_some()
    }

    pub fn finish_typing(&self) {
        let Some(typing) = self.typing.take() else { return };
        if self.marks.borrow().get(typing.index).is_some_and(Mark::is_nothing) {
            self.marks.borrow_mut().remove(typing.index);
        }
        self.remember(typing.before);
    }

    fn edit(&self, change: impl FnOnce(&mut String, &mut usize)) {
        let mut typing = self.typing.borrow_mut();
        let Some(typing) = typing.as_mut() else { return };
        if let Some(mark) = self.marks.borrow_mut().get_mut(typing.index) {
            change(&mut mark.text, &mut typing.caret);
        }
        typing.since = Instant::now();
        let index = typing.index;
        self.measure(index);
    }

    /// Characters arrive already put together, accents included.
    pub fn typed(&self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control() || *c == '\n').collect();
        self.edit(|text, caret| {
            text.insert_str(*caret, &clean);
            *caret += clean.len();
        });
    }

    /// Where the caret is, from the corner of the text: x, y and height.
    fn caret(&self, mark: &Mark, caret: usize) -> Option<(f32, f32, f32)> {
        let text = format!("{} ", mark.text);
        let units = mark.text[..caret].encode_utf16().count() as u32;
        let layout = self.ink(|ink| ink.layout(mark, &text)).ok()?;
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe { layout.HitTestTextPosition(units, false, &mut x, &mut y, &mut m).ok()? };
        Some((x, y, m.height))
    }

    fn place_caret(&self, p: Point) {
        let index = self.typing.borrow().as_ref().map(|t| t.index);
        let Some(mark) = index.and_then(|i| self.marks.borrow().get(i).cloned()) else { return };
        let edge = draw::margin(&mark);
        let at = self.offset_at(&mark, (p.0 - mark.from.0 - edge.0, p.1 - mark.from.1 - edge.1));
        self.edit(|_, caret| *caret = at);
    }

    fn offset_at(&self, mark: &Mark, p: Point) -> usize {
        let Ok(layout) = self.ink(|ink| ink.layout(mark, &mark.text)) else { return 0 };
        let (mut trailing, mut inside, mut m) = (Default::default(), Default::default(), DWRITE_HIT_TEST_METRICS::default());
        if unsafe { layout.HitTestPoint(p.0, p.1, &mut trailing, &mut inside, &mut m) }.is_err() {
            return mark.text.len();
        }
        let units = m.textPosition as usize + if trailing.as_bool() { m.length as usize } else { 0 };
        let mut count = 0;
        let found = mark.text.char_indices().find(|(_, c)| {
            let here = count >= units;
            count += c.len_utf16();
            here
        });
        found.map_or(mark.text.len(), |(i, _)| i)
    }

    fn typing_key(&self, key: VIRTUAL_KEY, held: Held) {
        let before = |text: &str, at: usize| text[..at].char_indices().next_back().map_or(0, |(i, _)| i);
        let after = |text: &str, at: usize| text[at..].chars().next().map_or(at, |c| at + c.len_utf8());
        match key {
            VK_ESCAPE => self.finish_typing(),
            VK_RETURN if held.ctrl => self.finish_typing(),
            VK_RETURN => self.typed("\n"),
            VK_LEFT => self.edit(|text, caret| *caret = before(text, *caret)),
            VK_RIGHT => self.edit(|text, caret| *caret = after(text, *caret)),
            VK_HOME => self.edit(|text, caret| *caret = text[..*caret].rfind('\n').map_or(0, |i| i + 1)),
            VK_END => self.edit(|text, caret| *caret = text[*caret..].find('\n').map_or(text.len(), |i| *caret + i)),
            VK_UP | VK_DOWN => {
                let now = self.typing.borrow().as_ref().map(|t| (t.index, t.caret));
                let Some((mark, caret)) = now.and_then(|(i, c)| Some((self.marks.borrow().get(i)?.clone(), c))) else { return };
                if let Some((x, y, h)) = self.caret(&mark, caret) {
                    let to = self.offset_at(&mark, (x, y + if key == VK_UP { -h * 0.5 } else { h * 1.5 }));
                    self.edit(|_, caret| *caret = to);
                }
            }
            VK_BACK => self.edit(|text, caret| {
                let from = before(text, *caret);
                text.replace_range(from..*caret, "");
                *caret = from;
            }),
            VK_DELETE => self.edit(|text, caret| {
                let to = after(text, *caret);
                text.replace_range(*caret..to, "");
            }),
            VK_V if held.ctrl => {
                if let Some(text) = clipboard::text(HWND::default()) {
                    self.typed(&text.replace("\r\n", "\n"));
                }
            }
            _ => {}
        }
    }

    // Keyboard.

    pub fn key(&self, key: VIRTUAL_KEY, held: Held) -> Option<Outcome> {
        if self.is_typing() {
            // These end the text and go on.
            let leaves = held.ctrl && matches!(key, VK_S | VK_P | VK_O | VK_Z | VK_Q);
            if !leaves {
                self.typing_key(key, held);
                return None;
            }
            self.finish_typing();
        }
        let picture = self.kind.get() == Kind::Picture;
        let area = self.area.get();
        match key {
            VK_ESCAPE if self.ring.take().is_some() | self.dropper.replace(false) | self.spectrum.replace(false) => {}
            VK_ESCAPE => return Some(Outcome::Close),
            VK_RETURN if picture => return Some(Outcome::Accept),
            VK_RETURN => {
                if area.is_none() {
                    self.everything();
                }
                return Some(Outcome::Record);
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => self.arrow(key, held),
            VK_DELETE | VK_BACK if self.selected.get().is_some() && !held.ctrl => {
                let before = self.marks.borrow().clone();
                self.marks.borrow_mut().remove(self.selected.take()?);
                self.remember(before);
            }
            VK_SPACE if picture => {
                let mut memory = self.memory.borrow_mut();
                memory.options = !memory.options;
            }
            _ if held.ctrl => match key {
                VK_C if picture => return Some(Outcome::Copy),
                VK_S if picture && held.shift => return Some(Outcome::SaveAs),
                VK_S if picture => return Some(Outcome::Save),
                VK_P if picture && area.is_some() => return Some(Outcome::Pin),
                VK_O if picture => return Some(Outcome::OpenWith(self.place_for_menu())),
                VK_Q => return Some(Outcome::Close),
                VK_A => return self.everything(),
                VK_Z if held.shift => self.redo(),
                VK_Z => self.undo(),
                VK_Y => self.redo(),
                VK_M => self.tool.set(Tool::Move),
                VK_BACK => {
                    self.area.set(None);
                    self.selected.set(None);
                    self.tool.set(Tool::Move);
                }
                _ => {}
            },
            VK_G if picture && area.is_some() => self.dropper.set(true),
            _ if picture && area.is_some() && !held.shift => {
                if let Some(tool) = TOOLS.into_iter().find(|t| t.key() as u16 == key.0) {
                    self.choose_tool(tool);
                }
            }
            _ => {}
        }
        None
    }

    fn arrow(&self, key: VIRTUAL_KEY, held: Held) {
        let (dx, dy) = match key {
            VK_LEFT => (-1.0, 0.0),
            VK_RIGHT => (1.0, 0.0),
            VK_UP => (0.0, -1.0),
            _ => (0.0, 1.0),
        };
        if let Some(index) = self.selected.get().filter(|_| !held.shift) {
            let before = self.marks.borrow().clone();
            let step = if held.ctrl { 10.0 } else { 1.0 };
            self.marks.borrow_mut()[index].shift(dx * step, dy * step);
            return self.remember(before);
        }
        let Some(area) = self.area.get() else { return };
        let new = match (held.shift, held.ctrl) {
            (false, _) => self.carried(area, dx, dy),
            // Both sides at a time.
            (true, true) => {
                let (gx, gy) = (dx, -dy);
                self.fit(RectF { left: area.left - gx, right: area.right + gx, top: area.top - gy, bottom: area.bottom + gy })
            }
            (true, false) => self.fit(RectF { right: area.right + dx, bottom: area.bottom + dy, ..area }),
        };
        if new.right - new.left >= 2.0 && new.bottom - new.top >= 2.0 {
            self.set_area(new);
        }
    }

    fn place_for_menu(&self) -> RectF {
        self.panels.borrow().first().copied().unwrap_or(self.area.get().unwrap_or(self.whole()))
    }

    /// Whether something changes on its own, and has to be painted again soon.
    pub fn is_alive(&self) -> bool {
        self.is_typing() || self.note.get().is_some()
    }

    // Bars.

    fn items(&self) -> Vec<Item> {
        use Item::*;
        match (self.area.get().is_some(), self.kind.get()) {
            (false, _) => vec![
                Do(Act::ToPicture), Do(Act::ToVideo), Gap, Do(Act::Everything), Do(Act::Later), Gap, Do(Act::Folder), Do(Act::Settings), Gap, Do(Act::Close),
            ],
            (true, Kind::Picture) => {
                let mut items: Vec<Item> = TOOLS.into_iter().map(Tool).collect();
                items.extend([
                    Color, Gap, Do(Act::Undo), Do(Act::Redo), Gap, Do(Act::ToVideo), Do(Act::Pin), Do(Act::OpenWith), Do(Act::Copy), Do(Act::Save), Gap, Do(Act::Close),
                ]);
                items
            }
            (true, Kind::Video) => vec![
                Do(Act::Record), Gap, Do(Act::Sound), Do(Act::Microphone), Do(Act::Pointer), Do(Act::Clicks), Gap, Do(Act::Quality), Do(Act::Fps), Gap,
                Do(Act::ToPicture), Do(Act::Settings), Do(Act::Close),
            ],
        }
    }

    fn item_width(&self, ui: &Ui, item: Item, config: &Config) -> f32 {
        let s = ui.s;
        match item {
            Item::Gap => 11.0 * s,
            Item::Do(act) => match act.label(config) {
                Some(label) => (ui.measure(&label, &ui.fonts.text) + if act == Act::Record { 42.0 } else { 38.0 } * s).round(),
                None => ROW * s,
            },
            _ => ROW * s,
        }
    }

    /// The background of a bar: what is behind it out of focus, with the colour of the menus.
    fn glass(&self, c: &Canvas, view: &View, r: RectF, s: f32) {
        let style = &view.theme.menu.material;
        let radius = view.theme.menu.radius * s;
        // A soft shadow, in a few steps.
        for i in (1..=6).rev() {
            let by = i as f32 * 1.8 * s;
            let r = RectF { left: r.left - by, top: r.top - by + 3.0 * s, right: r.right + by, bottom: r.bottom + by + 3.0 * s };
            c.fill_round(r, radius + by, Color::rgba(0, 0, 0, 14));
        }
        let look = || -> Result<()> {
            let (w, _) = gfx::bitmap_size(&self.haze);
            let zoom = self.base.width as f32 / w;
            unsafe {
                let brush = c.dc.CreateBitmapBrush(&self.haze, None, None)?;
                brush.SetInterpolationMode1(D2D1_INTERPOLATION_MODE_LINEAR);
                brush.SetTransform(&Matrix3x2::scale(zoom, zoom));
                c.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &brush);
            }
            Ok(())
        };
        let clear = view.theme.transparency && look().is_ok();
        c.fill_round(r, radius, style.tint.alpha(if clear { 0.82 } else { 1.0 }));
        c.stroke_round(r, radius, s.floor().max(1.0), view.theme.colors.stroke);
    }

    /// Lays out the bars. With a canvas it paints them; with an event it answers to it.
    fn panels(&self, canvas: Option<&Canvas>, event: Event) -> Option<Outcome> {
        let view = self.view();
        let (monitor, s) = self.monitor();
        let fonts = self.fonts(s).ok()?;
        let ui = Ui {
            gfx: &view.gfx,
            t: &view.theme,
            fonts: &fonts,
            s,
            canvas,
            pointer: self.pointer.get(),
            event,
            active: &self.active,
            clip: self.whole(),
        };
        let mut found = Vec::new();
        self.tip.take();
        // Out of the way while the area is being chosen or carried.
        let busy = matches!(&*self.doing.borrow(), Doing::Area(p) if self.is_dragged(*p, self.pointer.get()))
            || matches!(*self.doing.borrow(), Doing::Carry(..) | Doing::Size(..) | Doing::Draw);
        if busy || (self.at_once && self.area.get().is_some()) {
            self.panels.replace(found);
            return None;
        }
        let items = self.items();
        let pad = 5.0 * s;
        let widths: Vec<f32> = items.iter().map(|i| self.item_width(&ui, *i, &view.config)).collect();
        let long = widths.iter().sum::<f32>() + 2.0 * pad;
        // On a narrow screen it goes on two lines, at the gap that leaves them most alike.
        let split = if long <= monitor.right - monitor.left - 16.0 * s {
            items.len()
        } else {
            let gaps = items.iter().enumerate().filter(|(_, i)| **i == Item::Gap).map(|(i, _)| i);
            gaps.min_by_key(|i| (widths[..*i].iter().sum::<f32>() * 2.0 - long).abs() as i32).unwrap_or(items.len())
        };
        let lines = [&items[..split], &items[(split + 1).min(items.len())..]];
        let line_width = |line: &[Item]| line.iter().map(|i| self.item_width(&ui, *i, &view.config)).sum::<f32>() + 2.0 * pad;
        let rows = lines.iter().filter(|l| !l.is_empty()).count() as f32;
        let bar = (lines.iter().map(|l| line_width(l)).fold(0.0, f32::max), rows * ROW * s + 2.0 * pad);

        let subject = self.subject();
        let options = self.area.get().is_some() && self.kind.get() == Kind::Picture && self.memory.borrow().options && subject != Tool::Move && subject != Tool::Invert;
        let extra = if options { self.options_size(&ui, subject) } else { (0.0, 0.0) };
        let between = 6.0 * s;
        let size = (bar.0.max(extra.0), bar.1 + if options { extra.1 + between } else { 0.0 });
        let ((x, y), up) = match self.area.get() {
            Some(area) => beside(&area, &monitor, size, 10.0 * s),
            None => (((monitor.left + (monitor.right - monitor.left - bar.0) / 2.0).round(), (monitor.top + 14.0 * s).round()), false),
        };
        let place = rect(x + ((size.0 - bar.0) / 2.0).round(), if up { y + size.1 - bar.1 } else { y }, bar.0, bar.1);
        found.push(place);
        if let Some(c) = canvas {
            self.glass(c, &view, place, s);
        }
        let mut outcome = None;
        for (row, line) in lines.iter().enumerate() {
            let mut left = place.left + pad;
            for item in line.iter() {
                let wide = self.item_width(&ui, *item, &view.config);
                let r = rect(left, place.top + pad + row as f32 * ROW * s, wide, ROW * s);
                left += wide;
                outcome = self.item(&ui, *item, r, &view).or(outcome);
            }
        }
        if options {
            let top = if up { y } else { y + bar.1 + between };
            let r = rect(x + ((size.0 - extra.0) / 2.0).round(), top, extra.0, extra.1);
            found.push(r);
            if let Some(c) = canvas {
                self.glass(c, &view, r, s);
            }
            if let Some(more) = self.options(&ui, subject, r, up, &view) {
                found.push(more);
            }
        }
        self.panels.replace(found);
        if let Some(c) = canvas
            && event == Event::None
            && let Some((text, by)) = self.tip.borrow().as_ref()
        {
            self.plate(c, &ui, &view, text, by, &monitor);
        }
        if canvas.is_some() && self.area.get().is_none() {
            self.hint(&ui, &view, &place);
        }
        outcome
    }

    /// The name of a button, on the side of it that has room.
    fn plate(&self, c: &Canvas, ui: &Ui, view: &View, text: &str, by: &RectF, monitor: &RectF) {
        let s = ui.s;
        let (w, h) = (ui.measure(text, &ui.fonts.small) + 18.0 * s, 26.0 * s);
        let x = (middle(by).0 - w / 2.0).clamp(monitor.left + 4.0 * s, (monitor.right - w - 4.0 * s).max(monitor.left)).round();
        let below = self.panels.borrow().iter().map(|r| r.bottom).fold(by.bottom, f32::max) + 6.0 * s;
        let above = self.panels.borrow().iter().map(|r| r.top).fold(by.top, f32::min) - h - 6.0 * s;
        let r = rect(x, if below + h < monitor.bottom { below } else { above }.round(), w.round(), h.round());
        self.glass(c, view, r, s);
        ui.text(text, &ui.fonts.small, r, view.theme.colors.text, Align::Center);
    }

    fn hint(&self, ui: &Ui, view: &View, bar: &RectF) {
        let Some(c) = ui.canvas.filter(|_| self.doing.borrow().clone() == Doing::Nothing) else { return };
        let s = ui.s;
        let text = match self.kind.get() {
            Kind::Picture => tr("Drag to choose an area · Click a window · Enter for the whole screen", "Arrastra para elegir una zona · Clic en una ventana · Enter para toda la pantalla"),
            Kind::Video => tr("Choose what to record: drag, click a window, or Enter for the whole screen", "Elige qué grabar: arrastra, clic en una ventana, o Enter para toda la pantalla"),
        };
        let (w, h) = ((ui.measure(text, &ui.fonts.small) + 24.0 * s).round(), (28.0 * s).round());
        let r = rect((middle(bar).0 - w / 2.0).round(), (bar.bottom + 8.0 * s).round(), w, h);
        // The name of a button takes its place.
        if self.tip.borrow().is_none() {
            self.glass(c, view, r, s);
            ui.text(text, &ui.fonts.small, r, view.theme.colors.text_secondary, Align::Center);
        }
    }

    fn item(&self, ui: &Ui, item: Item, r: RectF, view: &View) -> Option<Outcome> {
        let (s, t, config) = (ui.s, &view.theme, &view.config);
        let cell = inset(r, 1.0 * s, 1.0 * s);
        let lit = |on: bool, touch: &ui::Touch| {
            if on {
                ui.fill(cell, t.shape.radius, t.colors.accent);
            } else if touch.held || touch.hover {
                ui.fill(cell, t.shape.radius, t.menu.highlight);
            }
        };
        let tell = |text: String, touch: &ui::Touch| {
            if touch.hover {
                self.tip.replace(Some((text, r)));
            }
        };
        match item {
            Item::Gap => {
                let x = middle(&r).0.round();
                ui.fill(rect(x, r.top + 8.0 * s, s.floor().max(1.0), r.bottom - r.top - 16.0 * s), 0.0, t.colors.stroke);
            }
            Item::Tool(tool) => {
                let touch = ui.touch(id(tool), r);
                let on = self.tool.get() == tool;
                lit(on, &touch);
                if let Some(c) = ui.canvas {
                    draw::symbol(c, ui.gfx, tool, &ui.fonts.glyphs, r, s, if on { ui::on(t.colors.accent) } else { t.colors.text });
                }
                tell(with_keys(tool.name(), &tool.key().to_string()), &touch);
                if touch.clicked {
                    self.choose_tool(tool);
                }
            }
            Item::Color => {
                let touch = ui.touch(id("color"), r);
                lit(false, &touch);
                let (x, y) = middle(&r);
                let color = self.memory.borrow().color;
                ui.fill(rect(x - 9.0 * s, y - 9.0 * s, 18.0 * s, 18.0 * s), 9.0, color);
                ui.stroke(rect(x - 9.0 * s, y - 9.0 * s, 18.0 * s, 18.0 * s), 9.0, t.colors.text_secondary);
                tell(tr("Colour and thickness · Space", "Color y grosor · Espacio").into(), &touch);
                if touch.clicked {
                    if self.tool.get() == Tool::Move && self.selected.get().is_none() {
                        self.tool.set(Tool::Pencil);
                        self.memory.borrow_mut().options = true;
                    } else {
                        let mut memory = self.memory.borrow_mut();
                        memory.options = !memory.options;
                    }
                }
            }
            Item::Do(act) => return self.act_item(ui, act, r, cell, view, config),
        }
        None
    }

    fn act_item(&self, ui: &Ui, act: Act, r: RectF, cell: RectF, view: &View, config: &Config) -> Option<Outcome> {
        let (s, t) = (ui.s, &view.theme);
        let touch = ui.touch(id(act), r);
        let kind = self.kind.get();
        let choosing = self.area.get().is_none();
        let on = match act {
            Act::ToPicture => choosing && kind == Kind::Picture,
            Act::ToVideo => choosing && kind == Kind::Video,
            _ => false,
        };
        let able = match act {
            Act::Undo => !self.done.borrow().is_empty(),
            Act::Redo => !self.undone.borrow().is_empty(),
            _ => true,
        };
        let mut color = match act {
            _ if on => ui::on(t.colors.accent),
            _ if !able => t.colors.text_disabled,
            Act::Pointer if !config.record.pointer => t.colors.text_disabled,
            Act::Clicks if !config.record.clicks => t.colors.text_disabled,
            Act::Sound if !config.record.sound => t.colors.text_disabled,
            Act::Microphone if !config.record.microphone => t.colors.text_disabled,
            _ => t.colors.text,
        };
        if on {
            ui.fill(cell, t.shape.radius, t.colors.accent);
        } else if act == Act::Record {
            ui.fill(cell, t.shape.radius, RED.faded(if touch.held { 0.75 } else if touch.hover { 0.88 } else { 1.0 }));
            color = Color::rgb(255, 255, 255);
        } else if able && (touch.hover || touch.held) {
            ui.fill(cell, t.shape.radius, t.menu.highlight);
        }
        match act.label(config) {
            Some(label) if act == Act::Record => {
                ui.fill(rect(r.left + 13.0 * s, middle(&r).1 - 5.0 * s, 10.0 * s, 10.0 * s), 5.0, color);
                ui.text(&label, &ui.fonts.text, RectF { left: r.left + 30.0 * s, ..r }, color, Align::Left);
            }
            Some(label) => {
                ui.text(&label, &ui.fonts.text, RectF { left: r.left + 11.0 * s, ..r }, color, Align::Left);
                let arrow = RectF { left: r.right - 25.0 * s, right: r.right - 5.0 * s, ..r };
                ui.text(&act.glyph(config).to_string(), &ui.fonts.small_glyphs, arrow, t.colors.text_secondary, Align::Center);
            }
            None => ui.glyph(act.glyph(config), r, color),
        }
        if touch.hover {
            let text = match act {
                Act::ToPicture if choosing => tr("Picture", "Imagen").to_owned(),
                Act::ToVideo if choosing => tr("Video", "Vídeo").to_owned(),
                _ => act.tip(config),
            };
            self.tip.replace(Some((text, r)));
        }
        if !touch.clicked || !able {
            return None;
        }
        let switch = |path: &'static str, now: bool| {
            config::set(path, (!now).into());
            Some(Outcome::Changed)
        };
        match act {
            Act::Undo => self.undo(),
            Act::Redo => self.redo(),
            Act::ToVideo | Act::ToPicture => {
                self.finish_typing();
                self.selected.set(None);
                self.tool.set(Tool::Move);
                self.kind.set(if act == Act::ToVideo { Kind::Video } else { Kind::Picture });
            }
            Act::Pin => return Some(Outcome::Pin),
            Act::OpenWith => return Some(Outcome::OpenWith(r)),
            Act::Copy => return Some(Outcome::Copy),
            Act::Save => return Some(Outcome::Save),
            Act::Close => return Some(Outcome::Close),
            Act::Everything => return self.everything(),
            Act::Later => return Some(Outcome::Later),
            Act::Folder => return Some(Outcome::Folder),
            Act::Settings => return Some(Outcome::Settings),
            Act::Sound => return switch("record.sound", config.record.sound),
            Act::Microphone => return switch("record.microphone", config.record.microphone),
            Act::Pointer => return switch("record.pointer", config.record.pointer),
            Act::Clicks => return switch("record.clicks", config.record.clicks),
            Act::Quality => return Some(Outcome::Choose("record.quality", r)),
            Act::Fps => return Some(Outcome::Choose("record.fps", r)),
            Act::Record => return Some(Outcome::Record),
        }
        None
    }

    /// The options of a tool, in a line: how thick, which colour, and its own.
    fn options_size(&self, ui: &Ui, tool: Tool) -> Point {
        let s = ui.s;
        let mut w = 10.0;
        if tool.has_size() {
            w += 170.0;
        }
        if tool.has_color() {
            w += (PALETTE.len() + 2) as f32 * 26.0 + 12.0;
        }
        w += self.manners(tool).len() as f32 * 34.0;
        ((w * s).round(), (42.0 * s).round())
    }

    fn manners(&self, tool: Tool) -> Vec<Way> {
        let m = self.selected.get().and_then(|i| self.marks.borrow().get(i).map(|m| m.manner)).unwrap_or(self.memory.borrow().manner);
        match tool {
            Tool::Text => vec![
                ('\u{E8DD}', tr("Bold", "Negrita"), m.bold, |m| m.bold = !m.bold),
                ('\u{E8DB}', tr("Italic", "Cursiva"), m.italic, |m| m.italic = !m.italic),
                (PLATE, tr("On a background", "Sobre un fondo"), m.plate, |m| m.plate = !m.plate),
            ],
            Tool::Hide => vec![
                ('\u{E80A}', tr("Pixelate", "Pixelar"), !m.blur, |m| m.blur = false),
                ('\u{EB42}', tr("Blur", "Desenfocar"), m.blur, |m| m.blur = true),
            ],
            _ => Vec::new(),
        }
    }

    /// Returns the place of the spectrum, when it is open.
    fn options(&self, ui: &Ui, tool: Tool, r: RectF, up: bool, view: &View) -> Option<RectF> {
        let (s, t) = (ui.s, &view.theme);
        let mut left = r.left + 6.0 * s;
        let mut more = None;
        if tool.has_size() {
            let size = self.size(tool);
            // Small ones are chosen more often: they take more of the slider.
            let at = ((size - 1.0) / 99.0).sqrt();
            let slider = rect(left, r.top, 126.0 * s, r.bottom - r.top);
            if let Some(at) = ui.slider(id("size"), at, slider) {
                self.set_size((1.0 + at * at * 99.0).round());
            }
            if ui.touch(id("size"), slider).hover {
                self.tip.replace(Some((tr("Thickness · Wheel", "Grosor · Rueda").into(), slider)));
            }
            ui.text(&format!("{size:.0}"), &ui.fonts.text, rect(slider.right, r.top, 30.0 * s, r.bottom - r.top), t.colors.text, Align::Center);
            left += 164.0 * s;
        }
        if tool.has_color() {
            let color = self.memory.borrow().color;
            let own = !PALETTE.iter().any(|c| c.hex() == color.hex());
            // Those of the palette, any other, and the one of some point of the screen.
            for (i, ready) in PALETTE.iter().map(Some).chain([None, None]).enumerate() {
                let cell = rect(left, r.top, 26.0 * s, r.bottom - r.top);
                left += 26.0 * s;
                let (x, y) = middle(&cell);
                let touch = ui.touch(id(("swatch", i)), cell);
                let dot = |size: f32| rect(x - size / 2.0 * s, y - size / 2.0 * s, size * s, size * s);
                match ready {
                    Some(ready) => {
                        let chosen = ready.hex() == color.hex();
                        if chosen || touch.hover {
                            ui.stroke(dot(24.0), 12.0, if chosen { t.colors.accent } else { t.colors.text_secondary });
                        }
                        ui.fill(dot(17.0), 9.0, *ready);
                        ui.stroke(dot(17.0), 9.0, t.colors.stroke);
                        if touch.clicked {
                            self.set_color(*ready);
                        }
                    }
                    None if i == PALETTE.len() => {
                        if own || touch.hover || self.spectrum.get() {
                            ui.stroke(dot(24.0), 12.0, if own { t.colors.accent } else { t.colors.text_secondary });
                        }
                        self.rainbow(ui, dot(17.0));
                        if own {
                            ui.fill(dot(11.0), 6.0, color);
                        }
                        if touch.hover {
                            self.tip.replace(Some((tr("Another colour", "Otro color").into(), cell)));
                        }
                        if touch.clicked {
                            self.spectrum.set(!self.spectrum.get());
                        }
                        if self.spectrum.get() {
                            more = Some(self.spectrum(ui, view, &cell, up));
                        }
                    }
                    None => {
                        if touch.hover {
                            ui.fill(dot(26.0), t.shape.radius, t.menu.highlight);
                            self.tip.replace(Some((tr("Take it from the screen · G", "Tomarlo de la pantalla · G").into(), cell)));
                        }
                        ui.glyph('\u{EF3C}', cell, if self.dropper.get() { t.colors.accent } else { t.colors.text });
                        if touch.clicked {
                            self.dropper.set(true);
                            self.spectrum.set(false);
                        }
                    }
                }
            }
            left += 12.0 * s;
        }
        for (i, (glyph, name, on, change)) in self.manners(tool).into_iter().enumerate() {
            let cell = inset(rect(left, r.top + 4.0 * s, 34.0 * s, 34.0 * s), s, s);
            left += 34.0 * s;
            let touch = ui.touch(id(("manner", i)), cell);
            if on {
                ui.fill(cell, t.shape.radius, t.colors.accent);
            } else if touch.hover {
                ui.fill(cell, t.shape.radius, t.menu.highlight);
            }
            let color = if on { ui::on(t.colors.accent) } else { t.colors.text };
            if glyph == PLATE {
                // A letter on a plate, as it will be.
                let (x, y) = middle(&cell);
                ui.fill(rect(x - 9.0 * s, y - 8.0 * s, 18.0 * s, 16.0 * s), 3.0, color);
                ui.text("A", &ui.fonts.strong, cell, ui::on(color), Align::Center);
            } else {
                ui.glyph(glyph, cell, color);
            }
            if touch.hover {
                self.tip.replace(Some((name.into(), cell)));
            }
            if touch.clicked {
                self.set_manner(change);
            }
        }
        more
    }

    fn rainbow(&self, ui: &Ui, r: RectF) {
        for i in 0..12 {
            let part = (r.right - r.left) / 12.0;
            // Slices of a circle, by their height at each place.
            let across = ((i as f32 + 0.5) / 6.0 - 1.0).abs();
            let tall = (1.0 - across * across).sqrt() * (r.bottom - r.top) / 2.0;
            let y = middle(&r).1;
            ui.fill(rect(r.left + i as f32 * part, y - tall, part + 0.5, 2.0 * tall), 0.0, Color::from_hsv(i as f32 * 30.0, 0.8, 1.0, 1.0));
        }
    }

    /// Every hue, from white at the top to black at the bottom.
    fn spectrum(&self, ui: &Ui, view: &View, by: &RectF, up: bool) -> RectF {
        let s = ui.s;
        let (w, h) = (264.0 * s, 150.0 * s);
        let monitor = self.monitor().0;
        let x = (middle(by).0 - w / 2.0).min(monitor.right - w).max(monitor.left);
        let up = up || by.bottom + h + 6.0 * s > monitor.bottom;
        let r = rect(x.round(), if up { by.top - h - 6.0 * s } else { by.bottom + 6.0 * s }.round(), w.round(), h.round());
        let field = inset(r, 8.0 * s, 8.0 * s);
        let color = |x: f32, y: f32| {
            let hue = (x * 372.0 - 12.0).max(0.0);
            // A strip of greys at the left.
            let full = if x < 0.032 { 0.0 } else { 1.0 };
            if full == 0.0 {
                return Color::from_hsv(0.0, 0.0, 1.0 - y, 1.0);
            }
            if y < 0.5 { Color::from_hsv(hue, y * 2.0, 1.0, 1.0) } else { Color::from_hsv(hue, 1.0, 2.0 - y * 2.0, 1.0) }
        };
        if let Some(c) = ui.canvas {
            self.glass(c, view, r, s);
            let (columns, rows) = (93, 33);
            let mut data = Vec::with_capacity(columns * rows * 4);
            for y in 0..rows {
                for x in 0..columns {
                    let c = color(x as f32 / (columns - 1) as f32, y as f32 / (rows - 1) as f32);
                    data.extend([c.b, c.g, c.r, 1.0].map(|v| (v * 255.0).round() as u8));
                }
            }
            if let Ok(bitmap) = ui.gfx.bitmap(&Pixels { width: columns as u32, height: rows as u32, data }) {
                c.image(&bitmap, field, 1.0);
            }
        }
        if ui.touch(id("spectrum"), field).moved {
            let at = |v: f32, from: f32, to: f32| ((v - from) / (to - from)).clamp(0.0, 1.0);
            self.set_color(color(at(ui.pointer.0, field.left, field.right), at(ui.pointer.1, field.top, field.bottom)));
        }
        r
    }

    // Painting.

    pub fn draw(&self, c: &Canvas) -> Result<()> {
        let view = self.view();
        let (monitor, s) = self.monitor();
        let accent = view.theme.colors.accent;
        c.blit(&self.bitmap, 0.0, 0.0);
        self.ink(|ink| self.marks.borrow().iter().try_for_each(|m| ink.paint(c, m)))?;

        let whole = self.whole();
        let shade = Color::rgb(0, 0, 0).alpha((view.config.capture.shade / 100.0).clamp(0.0, 0.95));
        let area = self.preview();
        match &area {
            None => c.fill(whole, shade),
            Some(r) => {
                c.fill(RectF { bottom: r.top, ..whole }, shade);
                c.fill(RectF { top: r.bottom, ..whole }, shade);
                c.fill(RectF { top: r.top, bottom: r.bottom, right: r.left, ..whole }, shade);
                c.fill(RectF { top: r.top, bottom: r.bottom, left: r.right, ..whole }, shade);
            }
        }
        let fonts = self.fonts(s)?;
        if let Some(r) = &area {
            let line = (1.5 * s).round();
            let color = if self.kind.get() == Kind::Video { RED } else { accent };
            c.stroke_round(grown(r, line), 0.0, line, color);
            if self.area.get().is_some() {
                let small = (r.right - r.left).min(r.bottom - r.top) < 48.0 * s;
                for (i, (x, y)) in handles(r).into_iter().enumerate().filter(|(i, _)| i % 2 == 0 || !small) {
                    let size = if i % 2 == 0 { 5.0 } else { 4.0 } * s;
                    let dot = rect(x - size, y - size, 2.0 * size, 2.0 * size);
                    draw::ellipse(c, grown(&dot, 1.2 * s), 0.0, Color::rgb(255, 255, 255));
                    draw::ellipse(c, dot, 0.0, color);
                }
            }
            self.measures(c, &view, &fonts, r, &monitor, s)?;
        }
        self.outline(c, s, accent)?;
        self.panels(Some(c), Event::None);
        self.ring_paint(c, s);
        self.lens(c, &view, &fonts, s)?;
        if self.note.get().is_some_and(|n| n.elapsed() > Duration::from_millis(900)) {
            self.note.set(None);
        }
        if self.note.get().is_some() && self.active.get().is_none() {
            // As big as it will be.
            let (size, (x, y)) = (self.size(self.subject()) * s, self.pointer.get());
            draw::ellipse(c, rect(x - size / 2.0, y - size / 2.0, size, size), 0.0, self.memory.borrow().color.alpha(0.85));
        }
        Ok(())
    }

    /// The size of the area, on its corner.
    fn measures(&self, c: &Canvas, view: &View, fonts: &Fonts, r: &RectF, monitor: &RectF, s: f32) -> Result<()> {
        let text = view.gfx.layout(&format!("{:.0} × {:.0}", r.right - r.left, r.bottom - r.top), &fonts.small, 300.0 * s, 22.0 * s)?;
        let w = (gfx::measure(&text).0 + 16.0 * s).round();
        let inside = r.top - 30.0 * s < monitor.top;
        let (x, y) = ((r.left + if inside { 8.0 * s } else { 0.0 }).min(monitor.right - w).round(), (r.top + if inside { 8.0 } else { -30.0 } * s).round());
        c.fill_round(rect(x, y, w, 22.0 * s), 4.0 * s, Color::rgba(20, 20, 20, 205));
        c.text(&text, x + 8.0 * s, y, Color::rgb(255, 255, 255));
        Ok(())
    }

    /// The chosen mark, and the caret of a text.
    fn outline(&self, c: &Canvas, s: f32, accent: Color) -> Result<()> {
        let marks = self.marks.borrow();
        if let Some(mark) = self.selected.get().and_then(|i| marks.get(i)) {
            c.stroke_round(grown(&mark.bounds(), 4.0 * s), 3.0 * s, s.round().max(1.0), accent.faded(0.8));
            for (x, y) in mark.ends() {
                let dot = rect(x - 4.5 * s, y - 4.5 * s, 9.0 * s, 9.0 * s);
                draw::ellipse(c, grown(&dot, 1.2 * s), 0.0, accent);
                draw::ellipse(c, dot, 0.0, Color::rgb(255, 255, 255));
            }
        }
        let typing = self.typing.borrow();
        if let Some((typing, mark)) = typing.as_ref().and_then(|t| Some((t, marks.get(t.index)?))) {
            c.stroke_round(grown(&mark.bounds(), 5.0 * s), 3.0 * s, s.round().max(1.0), accent.faded(0.7));
            let lit = typing.since.elapsed().as_millis() % 1060 < 530;
            if let Some((x, y, h)) = self.caret(mark, typing.caret).filter(|_| lit) {
                let edge = draw::margin(mark);
                let color = if mark.manner.plate { ui::on(mark.color) } else { mark.color };
                c.fill(rect((mark.from.0 + edge.0 + x).round(), mark.from.1 + edge.1 + y, (h / 14.0).round().max(1.0), h), color);
            }
        }
        Ok(())
    }

    fn ring_paint(&self, c: &Canvas, s: f32) {
        let Some((x, y)) = self.ring.get() else { return };
        let current = self.ring_choice();
        draw::ellipse(c, rect(x - 9.0 * s, y - 9.0 * s, 18.0 * s, 18.0 * s), 0.0, current.unwrap_or(self.memory.borrow().color));
        for (i, color) in PALETTE.iter().enumerate() {
            let Some(r) = self.ring_place(i) else { continue };
            let near = current.is_some_and(|c| c.hex() == color.hex());
            let r = grown(&r, if near { 4.0 * s } else { 0.0 });
            draw::ellipse(c, grown(&r, 2.0 * s), 0.0, Color::rgba(0, 0, 0, 70));
            draw::ellipse(c, r, 0.0, Color::rgb(255, 255, 255));
            draw::ellipse(c, grown(&r, -2.0 * s), 0.0, *color);
        }
    }

    /// The pixels around the pointer, big enough to count them.
    fn lens(&self, c: &Canvas, view: &View, fonts: &Fonts, s: f32) -> Result<()> {
        let choosing = matches!(*self.doing.borrow(), Doing::Area(_) | Doing::Size(..)) || self.area.get().is_none();
        let p = self.pointer.get();
        if !(self.dropper.get() || choosing && view.config.capture.magnifier) || self.on_panel(p) {
            return Ok(());
        }
        const SEEN: f32 = 17.0;
        let zoom = (8.0 * s).round();
        let (side, foot) = (SEEN * zoom, 24.0 * s);
        let (monitor, _) = self.monitor_at(p);
        let away = 22.0 * s;
        let x = if p.0 + away + side > monitor.right { p.0 - away - side } else { p.0 + away };
        let y = if p.1 + away + side + foot > monitor.bottom { p.1 - away - side - foot } else { p.1 + away };
        let r = rect(x.round(), y.round(), side, side);
        let whole = RectF { bottom: r.bottom + foot, ..r };
        c.fill_round(grown(&whole, 2.0 * s), 6.0 * s, Color::rgb(24, 24, 24));
        let (px, py) = (p.0.floor(), p.1.floor());
        let from = rect(px - (SEEN - 1.0) / 2.0, py - (SEEN - 1.0) / 2.0, SEEN, SEEN);
        unsafe { c.dc.DrawBitmap(&self.bitmap, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&from), None) };
        let (cx, cy) = (r.left + (SEEN - 1.0) / 2.0 * zoom, r.top + (SEEN - 1.0) / 2.0 * zoom);
        let accent = view.theme.colors.accent;
        for bar in [
            RectF { left: r.left, right: cx, top: cy, bottom: cy + zoom },
            RectF { left: cx + zoom, right: r.right, top: cy, bottom: cy + zoom },
            RectF { left: cx, right: cx + zoom, top: r.top, bottom: cy },
            RectF { left: cx, right: cx + zoom, top: cy + zoom, bottom: r.bottom },
        ] {
            c.fill(bar, accent.faded(0.28));
        }
        c.stroke_round(rect(cx - s, cy - s, zoom + 2.0 * s, zoom + 2.0 * s), 0.0, s.max(1.0), Color::rgb(255, 255, 255));
        if let Some(color) = self.color_at(p) {
            let row = RectF { top: r.bottom, ..whole };
            c.fill_round(rect(row.left + 6.0 * s, row.top + 6.0 * s, 12.0 * s, 12.0 * s), 2.0 * s, color);
            let text = view.gfx.layout(&format!("{}  {px:.0}, {py:.0}", color.hex()), &fonts.small, side, foot)?;
            c.text(&text, row.left + 24.0 * s, row.top, Color::rgb(235, 235, 235));
        }
        Ok(())
    }
}

/// Of what is recorded.
pub const RED: Color = Color::rgb(0xE0, 0x35, 0x35);

/// What something is called, with the keys that do the same.
fn with_keys(name: &str, at_first: &str) -> String {
    let keys = shortcuts::now("editor", at_first);
    if keys.is_empty() { name.into() } else { format!("{name} · {keys}") }
}

#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;
