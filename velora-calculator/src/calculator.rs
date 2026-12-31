//! The window: which page is seen, what is on each one, and what happens with the mouse and the keyboard.

use crate::engine::{Base, Engine, Key, Mode, Op, Shift, Word};
use crate::graph::{self, Line, Mark};
use crate::keys::{self, Cap, Look as KeyLook, Press};
use crate::money::{self, COINS, Rates};
use crate::number::{Angle, Num, Style, Trouble};
use crate::units::{self, KINDS};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use velora_core::anim::Glide;
use velora_core::shortcuts::now;
use velora_core::dates::{self, Day};
use velora_core::field::{Change, Field, Look};
use velora_core::flyout::Flyout;
use velora_core::gfx::{self, Font, RectF, rect};
use velora_core::i18n::{locale, tr};
use velora_core::theme::Color;
use velora_core::ui::{Align, Ui, height, id, inset, on, width};
use velora_core::win::{from_wide, key_down};
use velora_core::window::{App, Kind, TITLE, View, Window};
use velora_core::{clipboard, config, log};
use windows::Win32::Foundation::{LPARAM, LRESULT, SYSTEMTIME, WPARAM};
use windows::Win32::Globalization::{DATE_LONGDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK, LOCALE_SDECIMAL, LOCALE_SGROUPING, LOCALE_SINTLSYMBOL, LOCALE_SSHORTESTDAYNAME1, LOCALE_STHOUSAND};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_IBEAM, IDC_SIZEALL, PostMessageW, WM_APP};
use windows::core::{HSTRING, PCWSTR, Result, w};

pub const KIND: Kind = Kind {
    class: if cfg!(debug_assertions) { w!("VeloraCalculatorDev") } else { w!("VeloraCalculator") },
    title: "Calculator",
    size: (340.0, 560.0),
    least: (320.0, 500.0),
    own_buttons: false,
};

const MSG_RATES: u32 = WM_APP + 1;

/// Device-independent pixels.
const HEAD: f32 = 44.0;
/// From here on there is room for what was worked out before, at the right.
const WIDE: f32 = 580.0;
const ASIDE: f32 = 280.0;
const MENU: f32 = 260.0;
const ROW: f32 = 40.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Keys(Mode),
    Graph,
    Dates,
    Money,
    Units(usize),
}

impl Page {
    fn all() -> Vec<Self> {
        let first = [Self::Keys(Mode::Standard), Self::Keys(Mode::Scientific), Self::Graph, Self::Keys(Mode::Programmer), Self::Dates, Self::Money];
        first.into_iter().chain((0..KINDS.len()).map(Self::Units)).collect()
    }

    fn title(self) -> &'static str {
        match self {
            Self::Keys(Mode::Standard) => tr("Standard", "Estándar"),
            Self::Keys(Mode::Scientific) => tr("Scientific", "Científica"),
            Self::Keys(Mode::Programmer) => tr("Programmer", "Programador"),
            Self::Graph => tr("Graphing", "Gráficos"),
            Self::Dates => tr("Date calculation", "Cálculo de fechas"),
            Self::Money => tr("Currency", "Moneda"),
            Self::Units(i) => tr(KINDS[i].name.0, KINDS[i].name.1),
        }
    }

    fn glyph(self) -> char {
        match self {
            Self::Keys(Mode::Standard) => '\u{E8EF}',
            Self::Keys(Mode::Scientific) => '\u{E94D}',
            Self::Keys(Mode::Programmer) => '\u{E943}',
            Self::Graph => '\u{E9D2}',
            Self::Dates => '\u{E787}',
            Self::Money => '\u{E8C7}',
            Self::Units(i) => KINDS[i].glyph,
        }
    }

    /// What it is called in the file.
    fn name(self) -> String {
        match self {
            Self::Keys(Mode::Standard) => "standard".into(),
            Self::Keys(Mode::Scientific) => "scientific".into(),
            Self::Keys(Mode::Programmer) => "programmer".into(),
            Self::Graph => "graph".into(),
            Self::Dates => "dates".into(),
            Self::Money => "money".into(),
            Self::Units(i) => KINDS[i].name.0.to_lowercase(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Go(Page),
    Menu(bool),
    Press(Key),
    Second,
    Angle,
    Powers,
    Trig,
    Functions,
    Bitwise,
    Shifts,
    Word,
    Base(Base),
    Bits(bool),
    Flip(u32),
    Store,
    Recall(usize),
    Change(usize, bool),
    Forget(Option<usize>),
    Take(usize),
    ForgetPast,
    Aside(bool),
    Tab(bool),
    Above,
    /// Conversions: writing, which of the two is written, and choosing a unit.
    Write(Key),
    Side(usize),
    Choose(usize),
    Bring,
    // Dates.
    Way,
    Calendar(Option<usize>),
    Month(i32),
    Day(Day),
    Subtract(bool),
    Amount(usize, i32),
    // Graphs.
    Edit(usize),
    AddLine,
    RemoveLine(usize),
    HideLine(usize),
    Letter(usize, f64),
    Zoom(f64),
    Centre,
    Insert(&'static str),
}

/// Two quantities that are the same.
struct Pair {
    units: [usize; 2],
    typed: String,
    /// Which one is written. The other one follows.
    side: usize,
    /// Nobody has written it: the first digit takes its place.
    fresh: bool,
}

struct Curve {
    text: Field,
    line: Option<Line>,
    seen: bool,
}

struct Graph {
    curves: Vec<Curve>,
    at: usize,
    letters: [f64; 26],
    /// The middle of the paper, and how much of it there is in a hundred pixels.
    middle: (f64, f64),
    zoom: f64,
    grip: Option<(f32, f32)>,
}

pub struct Calculator {
    page: Cell<Page>,
    engine: RefCell<Engine>,
    second: Cell<bool>,
    inverse: Cell<bool>,
    hyperbolic: Cell<bool>,
    bits: Cell<bool>,
    menu: Cell<bool>,
    menu_seen: Cell<f32>,
    menu_glide: Glide,
    menu_scroll: Cell<f32>,
    aside: Cell<bool>,
    /// The memory is seen, instead of what was worked out.
    memory_tab: Cell<bool>,
    aside_scroll: Cell<f32>,
    above: Cell<bool>,
    actions: RefCell<Vec<Action>>,
    /// The key that was pressed on the keyboard, for its picture to say so.
    flash: Cell<Option<(Key, Instant)>>,
    pairs: RefCell<Vec<Pair>>,
    rates: RefCell<Option<Rates>>,
    bringing: Cell<bool>,
    /// Two days, whether the second is worked out, and what is added: years, months and days.
    days: Cell<[Day; 2]>,
    adding: Cell<bool>,
    subtract: Cell<bool>,
    amounts: Cell<[i32; 3]>,
    calendar: Cell<Option<usize>>,
    month: Cell<i32>,
    graph: RefCell<Graph>,
    fonts: RefCell<Option<Fonts>>,
}

struct Fonts {
    /// From the largest to the smallest.
    display: Vec<Font>,
    key: Font,
    digit: Font,
    glyph: Font,
    symbol: Font,
}

fn today() -> Day {
    let t = unsafe { GetLocalTime() };
    dates::day(t.wYear as i32, t.wMonth as i32, t.wDay as i32)
}

/// The shortest name of a day of the week, counted from Monday.
fn day_name(day: i32) -> String {
    information(LOCALE_SSHORTESTDAYNAME1 + day.rem_euclid(7) as u32).unwrap_or_default()
}

fn information(what: u32) -> Option<String> {
    let mut text = [0u16; 80];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), what, Some(&mut text)) };
    (n > 0).then(|| from_wide(&text))
}

/// How the user writes numbers, as Windows knows.
pub fn style() -> Style {
    let default = Style::default();
    let sizes = information(LOCALE_SGROUPING).map(|g| g.split(';').filter_map(|n| n.parse().ok()).filter(|n| *n > 0).collect::<Vec<usize>>());
    Style {
        point: information(LOCALE_SDECIMAL).filter(|p| !p.is_empty()).unwrap_or(default.point),
        group: information(LOCALE_STHOUSAND).unwrap_or(default.group),
        sizes: sizes.unwrap_or(default.sizes),
    }
}

fn written_day(day: Day) -> String {
    let (y, m, d) = dates::parts(day);
    let t = SYSTEMTIME { wYear: y.clamp(1601, 9999) as u16, wMonth: m as u16, wDay: d as u16, ..Default::default() };
    let mut text = [0u16; 160];
    unsafe { GetDateFormatEx(&locale(), DATE_LONGDATE, Some(&t), None, Some(&mut text), None) };
    from_wide(&text)
}

fn written_month(month: i32) -> String {
    let t = SYSTEMTIME { wYear: month.div_euclid(12).clamp(1601, 9999) as u16, wMonth: month.rem_euclid(12) as u16 + 1, wDay: 1, ..Default::default() };
    let mut text = [0u16; 120];
    unsafe { GetDateFormatEx(&locale(), ENUM_DATE_FORMATS_FLAGS(0), Some(&t), &HSTRING::from("MMMM yyyy"), Some(&mut text), None) };
    from_wide(&text)
}

/// `n` years, months, weeks and days between two days, as they are counted on a calendar.
fn between(from: Day, to: Day) -> [i32; 4] {
    let (from, to) = (from.min(to), from.max(to));
    let mut months = dates::month(to) - dates::month(from);
    if dates::shifted(from, months) > to {
        months -= 1;
    }
    let rest = to - dates::shifted(from, months);
    [months / 12, months % 12, rest / 7, rest % 7]
}

fn several(n: i32, one: (&str, &str), many: (&str, &str)) -> String {
    let name = if n == 1 { one } else { many };
    format!("{n} {}", if velora_core::i18n::spanish() { name.1 } else { name.0 })
}

fn file() -> std::path::PathBuf {
    log::data_dir().join("calculator.json")
}

const LETTERS: [&str; 8] = ["x", "^", "(", ")", "sin", "cos", "sqrt", "pi"];
const COLORS: [(u8, u8, u8); 7] = [(76, 194, 255), (255, 105, 97), (95, 214, 164), (245, 183, 91), (183, 156, 255), (255, 143, 177), (120, 220, 232)];

impl Calculator {
    pub fn new(window: &Rc<Window>) -> Self {
        let saved: Value = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let name = saved["page"].as_str().unwrap_or("standard");
        let page = Page::all().into_iter().find(|p| p.name() == name).unwrap_or(Page::Keys(Mode::Standard));
        let mode = if let Page::Keys(mode) = page { mode } else { Mode::Standard };
        let mut engine = Engine::new(mode, style());
        engine.angle = match saved["angle"].as_str() {
            Some("rad") => Angle::Radians,
            Some("grad") => Angle::Gradians,
            _ => Angle::Degrees,
        };
        let mut pairs: Vec<Pair> = KINDS.iter().map(|k| Pair { units: [k.first.0, k.first.1], typed: "1".into(), side: 0, fresh: true }).collect();
        for (i, pair) in pairs.iter_mut().enumerate() {
            let kept = &saved["units"][KINDS[i].name.0];
            for side in 0..2 {
                if let Some(u) = kept[side].as_str().and_then(|s| KINDS[i].units.iter().position(|u| u.short == s)) {
                    pair.units[side] = u;
                }
            }
        }
        // The money of the country of the user, against the dollar.
        let own = information(LOCALE_SINTLSYMBOL).and_then(|c| money::position(&c)).filter(|c| COINS[*c].0 != "USD").or(money::position("EUR")).unwrap_or(0);
        let coin = |side: usize, other: usize| saved["money"][side].as_str().and_then(money::position).unwrap_or(other);
        let dollar = money::position("USD").unwrap_or(0);
        pairs.push(Pair { units: [coin(0, dollar), coin(1, own)], typed: "1".into(), side: 0, fresh: true });
        let _ = window;
        Self {
            page: Cell::new(page),
            engine: RefCell::new(engine),
            second: Cell::default(),
            inverse: Cell::default(),
            hyperbolic: Cell::default(),
            bits: Cell::default(),
            menu: Cell::default(),
            menu_seen: Cell::default(),
            menu_glide: Glide::default(),
            menu_scroll: Cell::default(),
            aside: Cell::default(),
            memory_tab: Cell::default(),
            aside_scroll: Cell::default(),
            above: Cell::default(),
            actions: RefCell::default(),
            flash: Cell::default(),
            pairs: RefCell::new(pairs),
            rates: RefCell::new(money::kept()),
            bringing: Cell::default(),
            days: Cell::new([today(); 2]),
            adding: Cell::default(),
            subtract: Cell::default(),
            amounts: Cell::default(),
            calendar: Cell::default(),
            month: Cell::new(dates::month(today())),
            graph: RefCell::new(Graph {
                curves: vec![Curve { text: Field::default(), line: None, seen: true }],
                at: 0,
                letters: [1.0; 26],
                middle: (0.0, 0.0),
                zoom: 4.0,
                grip: None,
            }),
            fonts: RefCell::default(),
        }
    }

    fn save(&self) {
        let pairs = self.pairs.borrow();
        let mut all = json!({
            "page": self.page.get().name(),
            "angle": match self.engine.borrow().angle { Angle::Degrees => "deg", Angle::Radians => "rad", Angle::Gradians => "grad" },
        });
        for (kind, pair) in KINDS.iter().zip(pairs.iter()) {
            if (pair.units[0], pair.units[1]) != kind.first {
                all["units"][kind.name.0] = json!([kind.units[pair.units[0]].short, kind.units[pair.units[1]].short]);
            }
        }
        if let Some(coins) = pairs.last() {
            all["money"] = json!([COINS[coins.units[0]].0, COINS[coins.units[1]].0]);
        }
        if let Err(e) = config::write_json(&file(), &all) {
            log!("calculator: {e}");
        }
    }

    fn want(&self, action: Action) {
        self.actions.borrow_mut().push(action);
    }

    /// Whether what was worked out before has a place of its own.
    fn is_wide(&self, w: &Window) -> bool {
        matches!(self.page.get(), Page::Keys(_)) && w.client().0 >= WIDE * w.scale()
    }

    fn go(&self, w: &Rc<Window>, page: Page) {
        self.page.set(page);
        self.menu.set(false);
        self.aside.set(false);
        self.calendar.set(None);
        if let Page::Keys(mode) = page {
            self.engine.borrow_mut().set_mode(mode);
        }
        if page == Page::Money {
            self.bring(w);
        }
        self.save();
        w.set_title(&format!("{} - {}", page.title(), tr("Calculator", "Calculadora")));
        w.wake();
    }

    /// The rates of today, unless they are here.
    fn bring(&self, w: &Rc<Window>) {
        let (y, m, d) = dates::parts(today());
        let fresh = self.rates.borrow().as_ref().is_some_and(|r| r.day >= format!("{y:04}-{m:02}-{d:02}"));
        if fresh || self.bringing.replace(true) {
            return;
        }
        let window = w.hwnd.0 as isize;
        std::thread::spawn(move || {
            let raw = Box::into_raw(Box::new(money::bring()));
            let hwnd = windows::Win32::Foundation::HWND(window as *mut _);
            if unsafe { PostMessageW(Some(hwnd), MSG_RATES, WPARAM(0), LPARAM(raw as isize)) }.is_err() {
                drop(unsafe { Box::from_raw(raw) });
            }
        });
    }

    fn press(&self, w: &Rc<Window>, key: Key) {
        self.engine.borrow_mut().press(key);
        if key == Key::Equals {
            self.aside_scroll.set(0.0);
        }
        w.invalidate();
    }

    // What is seen.

    fn header(&self, ui: &Ui, view: &View, area: RectF) {
        let s = ui.s;
        let colors = &ui.t.colors;
        let _ = view;
        let r = RectF { top: area.top, bottom: area.top + HEAD * s, ..area };
        let button = |i: f32, right: bool| {
            let x = if right { r.right - (6.0 + 40.0 * (i + 1.0)) * s } else { r.left + 6.0 * s + 40.0 * i * s };
            rect(x, r.top + 3.0 * s, 38.0 * s, 38.0 * s)
        };
        let icon = |key: &str, glyph: char, at: RectF, on_now: bool| {
            let touch = ui.touch(id(("head", key)), at);
            if touch.hover {
                ui.fill(at, ui.t.shape.radius, ui.t.window.item_hover);
            }
            ui.glyph(glyph, at, if on_now { colors.accent } else { colors.text });
            touch.clicked
        };
        if icon("menu", '\u{E700}', button(0.0, false), false) {
            self.want(Action::Menu(true));
        }
        let title = RectF { left: r.left + 54.0 * s, right: r.right - 90.0 * s, ..r };
        ui.text(self.page.get().title(), &self.fonts.borrow().as_ref().map_or(ui.fonts.strong.clone(), |f| f.symbol.clone()), title, colors.text, Align::Left);
        if matches!(self.page.get(), Page::Keys(_)) {
            let mut i = 0.0;
            if !self.is_wide_ui(ui) {
                if icon("past", '\u{E81C}', button(0.0, true), self.aside.get()) {
                    self.want(Action::Aside(!self.aside.get()));
                }
                i = 1.0;
            }
            if self.page.get() == Page::Keys(Mode::Standard) && icon("above", if self.above.get() { '\u{EE47}' } else { '\u{EE49}' }, button(i, true), self.above.get()) {
                self.want(Action::Above);
            }
        }
    }

    fn is_wide_ui(&self, ui: &Ui) -> bool {
        width(&ui.clip) >= WIDE * ui.s
    }

    /// A number as large as it fits.
    fn large(&self, ui: &Ui, text: &str, r: RectF, color: Color) {
        let fonts = self.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else { return };
        let font = fonts.display.iter().find(|f| ui.measure(text, f) <= width(&r)).or(fonts.display.last());
        if let Some(font) = font {
            ui.text(text, font, r, color, Align::Right);
        }
    }

    fn display(&self, ui: &Ui, r: RectF) {
        let s = ui.s;
        let engine = self.engine.borrow();
        let colors = &ui.t.colors;
        let line = RectF { left: r.left + 16.0 * s, right: r.right - 16.0 * s, top: r.top, bottom: r.top + 26.0 * s };
        // The end of it is what matters.
        let mut text = engine.expression();
        while ui.measure(&text, &ui.fonts.text) > width(&line) && text.chars().count() > 4 {
            text = format!("…{}", text.chars().skip(4).collect::<String>());
        }
        ui.text(&text, &ui.fonts.text, line, colors.text_secondary, Align::Right);
        let below = RectF { left: r.left + 12.0 * s, right: r.right - 16.0 * s, top: line.bottom, bottom: r.bottom };
        match engine.display() {
            Ok(text) => self.large(ui, &text, below, colors.text),
            Err(trouble) => {
                let text = match trouble {
                    Trouble::Zero => tr("Cannot divide by zero", "No se puede dividir entre cero"),
                    Trouble::Undefined => tr("Result is undefined", "Resultado indefinido"),
                    Trouble::Invalid => tr("Invalid input", "Entrada no válida"),
                    Trouble::Overflow => tr("Overflow", "Desbordamiento"),
                };
                self.large(ui, text, below, colors.text);
            }
        }
    }

    fn grid(&self, ui: &Ui, rows: &[Vec<Cap>], r: RectF, press: impl Fn(Press) -> Action) {
        let s = ui.s;
        let fonts = self.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else { return };
        let engine = self.engine.borrow();
        let failed = engine.display().is_err();
        let gap = 2.0 * s;
        let (columns, count) = (rows[0].len() as f32, rows.len() as f32);
        let (cw, ch) = ((width(&r) - gap * (columns - 1.0)) / columns, (height(&r) - gap * (count - 1.0)) / count);
        let flash = self.flash.get().filter(|(_, t)| t.elapsed().as_millis() < 110).map(|f| f.0);
        for (y, row) in rows.iter().enumerate() {
            for (x, cap) in row.iter().enumerate() {
                if cap.label.is_empty() {
                    continue;
                }
                let at = |i: f32, size: f32, from: f32| (from + i * (size + gap)).round();
                let r = RectF { left: at(x as f32, cw, r.left), top: at(y as f32, ch, r.top), right: at(x as f32 + 1.0, cw, r.left) - gap.round(), bottom: at(y as f32 + 1.0, ch, r.top) - gap.round() };
                let touch = ui.touch(id(("key", y, x)), r);
                let works = match cap.press {
                    Press::Key(Key::Digit(d)) if engine.mode == Mode::Programmer => (d as u32) < engine.base.radix(),
                    Press::Key(Key::Point) if engine.mode == Mode::Programmer => false,
                    Press::Key(Key::Digit(_) | Key::Point | Key::Clear | Key::ClearEntry | Key::Back) => true,
                    Press::Key(Key::Close) => engine.open_parentheses() > 0,
                    _ => !failed,
                };
                let lit = matches!(cap.press, Press::Key(k) if flash == Some(k));
                let held = touch.held && touch.hover || lit;
                let c = &ui.t.colors;
                let chosen = cap.press == Press::Second && self.second.get();
                let (back, ink) = match cap.look {
                    KeyLook::Equals => (c.accent.faded(if held { 0.7 } else if touch.hover { 0.88 } else { 1.0 }), on(c.accent)),
                    _ if chosen => (c.accent.faded(if touch.hover { 0.88 } else { 1.0 }), on(c.accent)),
                    look => {
                        // Digits stand out over the rest, as on the keys of a real one.
                        let rest = if look == KeyLook::Digit { ui.t.window.control } else { ui.t.window.control.faded(0.55) };
                        (rest, c.text.faded(if held { 0.7 } else { 1.0 }))
                    }
                };
                ui.fill(r, 4.0, back);
                if cap.look != KeyLook::Equals && !chosen && works && (touch.hover || lit) {
                    ui.fill(r, 4.0, ui.t.window.item_hover.faded(if held { 0.5 } else { 1.0 }));
                }
                let ink = if works { ink } else { c.text_disabled };
                let label = match cap.press {
                    Press::Key(Key::Point) => engine.style.point.clone(),
                    Press::Key(Key::Open) if engine.open_parentheses() > 0 => format!("({}", subscript(engine.open_parentheses())),
                    _ => cap.label.to_owned(),
                };
                let font = if cap.glyph { &fonts.glyph } else if cap.look == KeyLook::Digit { &fonts.digit } else { &fonts.key };
                ui.text(&label, font, r, ink, Align::Center);
                if touch.clicked && works {
                    self.want(press(cap.press));
                }
            }
        }
    }

    /// A row of words that can be pressed. Those that do not work are faint.
    fn words(&self, ui: &Ui, r: RectF, all: &[(&str, Action, bool)]) {
        let each = width(&r) / all.len() as f32;
        for (i, (name, action, works)) in all.iter().enumerate() {
            let at = inset(rect(r.left + i as f32 * each, r.top, each, height(&r)), ui.s, ui.s);
            let touch = ui.touch(id(("word", *name)), at);
            if touch.hover && *works {
                ui.fill(at, 4.0, ui.t.window.item_hover);
            }
            ui.text(name, &ui.fonts.small, at, if *works { ui.t.colors.text } else { ui.t.colors.text_disabled }, Align::Center);
            if touch.clicked && *works {
                self.want(action.clone());
            }
        }
    }

    fn keys(&self, ui: &Ui, mode: Mode, r: RectF) {
        let s = ui.s;
        let tall = height(&r);
        let mut y = r.top;
        let mut take = |h: f32| {
            let at = RectF { top: y, bottom: y + h, ..r };
            y += h;
            at
        };
        let memory = !self.engine.borrow().memory.is_empty();
        let inside = |r: RectF| inset(r, 4.0 * s, 0.0);
        self.display(ui, take((tall * 0.2).clamp(84.0 * s, 170.0 * s)));
        match mode {
            Mode::Standard => {}
            Mode::Scientific => {
                let engine = self.engine.borrow();
                let angle = match engine.angle {
                    Angle::Degrees => "DEG",
                    Angle::Radians => "RAD",
                    Angle::Gradians => "GRAD",
                };
                let row = inside(take(32.0 * s));
                self.words(ui, RectF { right: row.left + 128.0 * s, ..row }, &[(angle, Action::Angle, true), ("F-E", Action::Powers, true)]);
                if engine.powers {
                    ui.fill(rect(row.left + 80.0 * s, row.bottom - 4.0 * s, 32.0 * s, 2.0 * s), 1.0, ui.t.colors.accent);
                }
            }
            Mode::Programmer => self.bases(ui, inside(take(4.0 * 30.0 * s))),
        }
        let row = inside(take(34.0 * s));
        if mode == Mode::Programmer {
            let word = Word::ALL.iter().find(|(w, _)| *w == self.engine.borrow().word).map_or("", |w| w.1);
            let half = rect(row.left, row.top, 88.0 * s, height(&row));
            for (i, (glyph, bits)) in [('\u{E75F}', false), ('\u{E9F5}', true)].into_iter().enumerate() {
                let at = inset(rect(half.left + i as f32 * 44.0 * s, half.top, 44.0 * s, height(&half)), 2.0 * s, s);
                let touch = ui.touch(id(("half", i)), at);
                if touch.hover {
                    ui.fill(at, 4.0, ui.t.window.item_hover);
                }
                let here = self.bits.get() == bits;
                ui.glyph(glyph, at, if here { ui.t.colors.accent } else { ui.t.colors.text });
                if here {
                    ui.fill(rect(at.left + 12.0 * s, at.bottom - 2.0 * s, 16.0 * s, 2.0 * s), 1.0, ui.t.colors.accent);
                }
                if touch.clicked {
                    self.want(Action::Bits(bits));
                }
            }
            self.words(ui, RectF { left: half.right, ..row }, &[(word, Action::Word, true), ("MS", Action::Store, true), ("MR", Action::Recall(0), memory)]);
        } else {
            self.words(
                ui,
                row,
                &[
                    ("MC", Action::Forget(None), memory),
                    ("MR", Action::Recall(0), memory),
                    ("M+", Action::Change(0, true), true),
                    ("M−", Action::Change(0, false), true),
                    ("MS", Action::Store, true),
                ],
            );
        }
        if mode != Mode::Standard {
            let row = inside(take(34.0 * s));
            let menus: &[(&str, char, Action)] = if mode == Mode::Scientific {
                &[(tr("Trigonometry", "Trigonometría"), '\u{E7AD}', Action::Trig), (tr("Functions", "Funciones"), '\u{E9D2}', Action::Functions)]
            } else {
                &[(tr("Bitwise", "Bit a bit"), '\u{E943}', Action::Bitwise), (tr("Bit shift", "Desplazar bits"), '\u{E8AB}', Action::Shifts)]
            };
            let mut x = row.left;
            for (name, glyph, action) in menus {
                let w = ui.measure(name, &ui.fonts.text) + 64.0 * s;
                let at = inset(rect(x, row.top, w, height(&row)), 2.0 * s, s);
                let touch = ui.touch(id(("list", *name)), at);
                if touch.hover {
                    ui.fill(at, 4.0, ui.t.window.item_hover);
                }
                ui.text(&glyph.to_string(), &ui.fonts.small_glyphs, RectF { right: at.left + 26.0 * s, ..at }, ui.t.colors.text, Align::Center);
                ui.text(name, &ui.fonts.text, RectF { left: at.left + 28.0 * s, ..at }, ui.t.colors.text, Align::Left);
                ui.text("\u{E70D}", &ui.fonts.small_glyphs, RectF { left: at.right - 26.0 * s, ..at }, ui.t.colors.text_secondary, Align::Center);
                if touch.clicked {
                    self.want(action.clone());
                }
                x += w;
            }
        }
        let rest = RectF { top: y + 2.0 * s, left: r.left + 4.0 * s, right: r.right - 4.0 * s, bottom: r.bottom - 4.0 * s };
        if mode == Mode::Programmer && self.bits.get() {
            return self.bit_keys(ui, rest);
        }
        self.grid(ui, &keys::rows(mode, self.second.get()), rest, |press| match press {
            Press::Key(key) => Action::Press(key),
            Press::Second => Action::Second,
        });
    }

    fn bases(&self, ui: &Ui, r: RectF) {
        let s = ui.s;
        let engine = self.engine.borrow();
        let value = engine.value();
        let each = height(&r) / 4.0;
        for (i, (base, name)) in Base::ALL.into_iter().enumerate() {
            let at = rect(r.left, r.top + i as f32 * each, width(&r), each - s);
            let touch = ui.touch(id(("base", name)), at);
            if touch.hover {
                ui.fill(at, 4.0, ui.t.window.item_hover);
            }
            let here = engine.base == base;
            if here {
                ui.fill(rect(at.left, at.top + 6.0 * s, 3.0 * s, height(&at) - 12.0 * s), 1.5, ui.t.colors.accent);
            }
            let color = if here { ui.t.colors.text } else { ui.t.colors.text_secondary };
            ui.text(name, &ui.fonts.small, RectF { left: at.left + 14.0 * s, ..at }, color, Align::Left);
            // The end of a long one matters most.
            let line = RectF { left: at.left + 60.0 * s, right: at.right - 8.0 * s, ..at };
            let mut text = engine.write_in(&value, base);
            while ui.measure(&text, &ui.fonts.text) > width(&line) && text.len() > 8 {
                text = format!("…{}", text.trim_start_matches('…').split_once(' ').map_or("", |t| t.1));
            }
            ui.text(&text, &ui.fonts.text, line, color, Align::Left);
            if touch.clicked {
                self.want(Action::Base(base));
            }
        }
    }

    fn bit_keys(&self, ui: &Ui, r: RectF) {
        let s = ui.s;
        let engine = self.engine.borrow();
        let bits = engine.bits();
        let (rows, columns) = (4, 16);
        let (cw, ch) = (width(&r) / columns as f32, (height(&r) / rows as f32).min(76.0 * s));
        for i in 0..64u32 {
            let place = 63 - i;
            let (x, y) = ((i % columns) as f32, (i / columns) as f32);
            // A little air between each four.
            let air = ((i % columns) / 4) as f32 * 4.0 * s - 6.0 * s;
            let at = rect(r.left + x * cw + air, r.top + y * ch, cw, ch);
            let works = place < engine.word.bits();
            let touch = ui.touch(id(("bit", place)), at);
            if touch.hover && works {
                ui.fill(at, 4.0, ui.t.window.item_hover);
            }
            let set = bits >> place & 1 == 1;
            let color = if !works { ui.t.colors.text_disabled } else if set { ui.t.colors.accent } else { ui.t.colors.text };
            let digit = RectF { bottom: at.bottom - 18.0 * s, ..at };
            ui.text(if set { "1" } else { "0" }, if set { &ui.fonts.strong } else { &ui.fonts.text }, digit, color, Align::Center);
            if place % 4 == 0 {
                ui.text(&place.to_string(), &ui.fonts.small, RectF { top: at.bottom - 26.0 * s, ..at }, ui.t.colors.text_secondary, Align::Center);
            }
            if touch.clicked && works {
                self.want(Action::Flip(place));
            }
        }
    }

    /// What was worked out before, and what is in the memory.
    fn past(&self, ui: &mut Ui, r: RectF, own_place: bool) {
        let s = ui.s;
        let engine = self.engine.borrow();
        let colors = &ui.t.colors;
        if !own_place {
            ui.fill(r, 8.0, ui.t.window.solid());
            ui.stroke(r, 8.0, colors.stroke);
        }
        let mut x = r.left + 12.0 * s;
        for (name, memory) in [(tr("History", "Historial"), false), (tr("Memory", "Memoria"), true)] {
            let w = ui.measure(name, &ui.fonts.strong) + 20.0 * s;
            let at = rect(x, r.top + 6.0 * s, w, 34.0 * s);
            let touch = ui.touch(id(("tab", name)), at);
            let here = self.memory_tab.get() == memory;
            ui.text(name, &ui.fonts.strong, at, if here || touch.hover { colors.text } else { colors.text_secondary }, Align::Center);
            if here {
                ui.fill(rect(at.left + 14.0 * s, at.bottom - 3.0 * s, w - 28.0 * s, 3.0 * s), 1.5, colors.accent);
            }
            if touch.clicked {
                self.want(Action::Tab(memory));
            }
            x += w;
        }
        let list = RectF { top: r.top + 48.0 * s, bottom: r.bottom - 44.0 * s, ..r };
        let before = std::mem::replace(&mut ui.clip, list);
        let mut y = list.top - self.aside_scroll.get();
        let count = if self.memory_tab.get() { engine.memory.len() } else { engine.history.len() };
        let mut draw = |ui: &Ui| {
            for i in 0..count {
                let tall = if self.memory_tab.get() { 78.0 } else { 68.0 } * s;
                let at = inset(rect(r.left, y, width(&r), tall), 6.0 * s, 2.0 * s);
                y += tall;
                if !ui.visible(&at) {
                    continue;
                }
                let line = RectF { left: at.left + 10.0 * s, right: at.right - 12.0 * s, ..at };
                if self.memory_tab.get() {
                    // The small buttons go first, so that a click on them is not for the number.
                    let mut taken = false;
                    let over = gfx::contains(&at, ui.pointer.0, ui.pointer.1);
                    for (k, (name, action)) in [("MC", Action::Forget(Some(i))), ("M+", Action::Change(i, true)), ("M−", Action::Change(i, false))].into_iter().enumerate() {
                        let b = rect(at.right - (3 - k) as f32 * 40.0 * s - 6.0 * s, at.bottom - 32.0 * s, 38.0 * s, 26.0 * s);
                        let touch = ui.touch(id(("memory", i, name)), b);
                        taken |= touch.clicked;
                        if touch.clicked {
                            self.want(action);
                        }
                    }
                    let touch = ui.touch(id(("kept", i)), at);
                    if touch.hover {
                        ui.fill(at, 4.0, ui.t.window.item_hover);
                    }
                    self.large_in(ui, &engine.write(&engine.memory[i]), RectF { bottom: at.top + 42.0 * s, ..line });
                    if over {
                        for (k, name) in ["MC", "M+", "M−"].into_iter().enumerate() {
                            let b = rect(at.right - (3 - k) as f32 * 40.0 * s - 6.0 * s, at.bottom - 32.0 * s, 38.0 * s, 26.0 * s);
                            ui.control(b, ui.touch(id(("memory", i, name)), b));
                            ui.text(name, &ui.fonts.small, b, colors.text, Align::Center);
                        }
                    }
                    if touch.clicked && !taken {
                        self.want(Action::Recall(i));
                    }
                } else {
                    let past = &engine.history[i];
                    let touch = ui.touch(id(("past", i)), at);
                    if touch.hover {
                        ui.fill(at, 4.0, ui.t.window.item_hover);
                    }
                    ui.text(&past.text, &ui.fonts.small, RectF { top: at.top + 4.0 * s, bottom: at.top + 24.0 * s, ..line }, colors.text_secondary, Align::Right);
                    self.large_in(ui, &engine.write(&past.value), RectF { top: at.top + 24.0 * s, bottom: at.bottom - 2.0 * s, ..line });
                    if touch.clicked {
                        self.want(Action::Take(i));
                    }
                }
            }
        };
        match ui.canvas {
            Some(c) => c.clipped(list, || draw(ui)),
            None => draw(ui),
        }
        ui.clip = before;
        if count == 0 {
            let text = if self.memory_tab.get() { tr("There is nothing in the memory.", "No hay nada en la memoria.") } else { tr("There is nothing here yet.", "Todavía no hay nada aquí.") };
            ui.text(text, &ui.fonts.text, RectF { left: r.left + 18.0 * s, top: list.top, bottom: list.top + 30.0 * s, right: r.right }, colors.text_secondary, Align::Left);
        } else {
            let bin = rect(r.right - 44.0 * s, r.bottom - 42.0 * s, 36.0 * s, 36.0 * s);
            let touch = ui.touch(id("bin"), bin);
            if touch.hover {
                ui.fill(bin, 4.0, ui.t.window.item_hover);
            }
            ui.glyph('\u{E74D}', bin, colors.text);
            if touch.clicked {
                self.want(if self.memory_tab.get() { Action::Forget(None) } else { Action::ForgetPast });
            }
        }
    }

    fn large_in(&self, ui: &Ui, text: &str, r: RectF) {
        let fonts = self.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else { return };
        let font = [&fonts.symbol, &ui.fonts.strong].into_iter().find(|f| ui.measure(text, f) <= width(&r)).unwrap_or(&ui.fonts.small);
        ui.text(text, font, r, ui.t.colors.text, Align::Right);
    }

    fn side_menu(&self, ui: &mut Ui, w: &Window) {
        let seen = self.menu_seen.get();
        if seen <= 0.0 {
            return;
        }
        let s = ui.s;
        let (cw, ch) = w.client();
        let whole = rect(0.0, 0.0, cw, ch);
        ui.fill(whole, 0.0, Color::rgb(0, 0, 0).alpha(0.28 * seen));
        let r = rect(((seen - 1.0) * MENU * s).round(), 0.0, (MENU * s).min(cw), ch);
        ui.fill(r, 0.0, ui.t.window.solid());
        ui.fill(RectF { left: r.right - s.max(1.0), ..r }, 0.0, ui.t.colors.stroke);
        let close = rect(r.left + 6.0 * s, TITLE * s + 3.0 * s, 38.0 * s, 38.0 * s);
        let touch = ui.touch(id("close menu"), close);
        if touch.hover {
            ui.fill(close, ui.t.shape.radius, ui.t.window.item_hover);
        }
        ui.glyph('\u{E700}', close, ui.t.colors.text);
        if touch.clicked {
            self.want(Action::Menu(false));
        }
        let list = RectF { top: (TITLE + HEAD) * s, ..r };
        let before = std::mem::replace(&mut ui.clip, list);
        let mut y = list.top - self.menu_scroll.get();
        let mut draw = |ui: &Ui| {
            for (i, page) in Page::all().into_iter().enumerate() {
                if i == 0 || page == Page::Money {
                    let name = if i == 0 { tr("Calculator", "Calculadora") } else { tr("Converter", "Convertidor") };
                    ui.text(name, &ui.fonts.strong, rect(r.left + 16.0 * s, y, width(&r) - 20.0 * s, 36.0 * s), ui.t.colors.text, Align::Left);
                    y += 36.0 * s;
                }
                let at = inset(rect(r.left, y, width(&r), ROW * s), 6.0 * s, 2.0 * s);
                y += ROW * s;
                let touch = ui.touch(id(("mode", i)), at);
                let here = self.page.get() == page;
                if here || touch.hover {
                    ui.fill(at, 4.0, ui.t.window.item_hover);
                }
                if here {
                    ui.fill(rect(at.left, at.top + 10.0 * s, 3.0 * s, height(&at) - 20.0 * s), 1.5, ui.t.colors.accent);
                }
                ui.glyph(page.glyph(), rect(at.left + 6.0 * s, at.top, 32.0 * s, height(&at)), ui.t.colors.text);
                ui.text(page.title(), &ui.fonts.text, RectF { left: at.left + 48.0 * s, ..at }, ui.t.colors.text, Align::Left);
                if touch.clicked {
                    self.want(Action::Go(page));
                }
            }
        };
        match ui.canvas {
            Some(c) => c.clipped(list, || draw(ui)),
            None => draw(ui),
        }
        ui.clip = before;
        // Anywhere else closes it.
        if ui.touch(id("outside menu"), RectF { left: r.right, ..whole }).clicked {
            self.want(Action::Menu(false));
        }
    }

    fn menu_length() -> f32 {
        Page::all().len() as f32 * ROW + 2.0 * 36.0 + 8.0
    }

    // Conversions.

    fn pair(&self) -> usize {
        match self.page.get() {
            Page::Units(i) => i,
            _ => KINDS.len(),
        }
    }

    /// The number that is written, and what it is on the other side.
    fn both(&self, i: usize) -> [Option<Num>; 2] {
        let pairs = self.pairs.borrow();
        let pair = &pairs[i];
        let typed = Num::parse(pair.typed.trim_end_matches('.')).unwrap_or_default();
        let (from, to) = (pair.units[pair.side], pair.units[1 - pair.side]);
        let other = if i < KINDS.len() {
            units::convert(i, &typed, from, to)
        } else {
            let rate = self.rates.borrow().as_ref().and_then(|r| r.between(COINS[from].0, COINS[to].0));
            rate.and_then(|r| typed.mul(&Num::from_f64(r)).ok())
        };
        if pair.side == 0 { [Some(typed), other] } else { [other, Some(typed)] }
    }

    fn convert(&self, ui: &Ui, r: RectF) {
        let s = ui.s;
        let i = self.pair();
        let money = i == KINDS.len();
        let both = self.both(i);
        let pairs = self.pairs.borrow();
        let pair = &pairs[i];
        let colors = &ui.t.colors;
        let style = &self.engine.borrow().style;
        // In a wide window the keys go at the right.
        let wide = width(&r) > 560.0 * s;
        let top = if wide { RectF { right: r.left + width(&r) * 0.5, ..r } } else { RectF { bottom: r.top + (height(&r) * 0.52).max(230.0 * s), ..r } };
        let pad = if wide { RectF { left: top.right, ..r } } else { RectF { top: top.bottom, ..r } };
        let mut y = top.top + 4.0 * s;
        for side in 0..2 {
            let unit = pair.units[side];
            let text = if pair.side == side {
                style.typed(&pair.typed)
            } else {
                match &both[side] {
                    Some(n) if money => {
                        // Money has cents, unless it is worth less than one.
                        let n = n.to_f64();
                        let digits = if n != 0.0 && n.abs() < 0.01 { 6 } else { 2 };
                        style.typed(&format!("{n:.digits$}"))
                    }
                    Some(n) => style.write(n, 12, false),
                    None => "–".into(),
                }
            };
            let sign = if money { format!("{} ", COINS[unit].1) } else { String::new() };
            let line = rect(top.left + 16.0 * s, y, width(&top) - 32.0 * s, 56.0 * s);
            let touch = ui.touch(id(("side", side)), line);
            let color = if pair.side == side { colors.text } else { colors.text.faded(if touch.hover { 0.9 } else { 0.72 }) };
            let fonts = self.fonts.borrow();
            if let Some(fonts) = fonts.as_ref() {
                let text = format!("{sign}{text}");
                let font = fonts.display.iter().skip(if pair.side == side { 0 } else { 1 }).find(|f| ui.measure(&text, f) <= width(&line)).or(fonts.display.last());
                if let Some(font) = font {
                    ui.text(&text, font, line, color, Align::Left);
                }
            }
            if touch.clicked {
                self.want(Action::Side(side));
            }
            let name = if money { tr(COINS[unit].2.0, COINS[unit].2.1) } else { tr(KINDS[i].units[unit].name.0, KINDS[i].units[unit].name.1) };
            let wanted = ui.measure(name, &ui.fonts.text) + 40.0 * s;
            let box_of = rect(top.left + 12.0 * s, line.bottom, wanted.min(width(&top) - 24.0 * s), 32.0 * s);
            let touch = ui.touch(id(("unit", side)), box_of);
            if touch.hover {
                ui.fill(box_of, 4.0, ui.t.window.item_hover);
            }
            ui.text(name, &ui.fonts.text, RectF { left: box_of.left + 6.0 * s, right: box_of.right - 26.0 * s, ..box_of }, colors.text, Align::Left);
            ui.text("\u{E70D}", &ui.fonts.small_glyphs, RectF { left: box_of.right - 26.0 * s, ..box_of }, colors.text_secondary, Align::Center);
            if touch.clicked {
                self.want(Action::Choose(side));
            }
            y = box_of.bottom + 8.0 * s;
        }
        let note = |text: &str, y: f32, color: Color| ui.text(text, &ui.fonts.small, rect(top.left + 18.0 * s, y, width(&top) - 30.0 * s, 20.0 * s), color, Align::Left);
        if money {
            let rates = self.rates.borrow();
            match rates.as_ref() {
                Some(rates) => {
                    let (a, b) = (COINS[pair.units[0]].0, COINS[pair.units[1]].0);
                    let rate = rates.between(a, b).unwrap_or(0.0);
                    let digits = if rate < 0.1 { 6 } else { 4 };
                    note(&format!("1 {a} = {} {b}", style.typed(&format!("{rate:.digits$}"))), y, colors.text_secondary);
                    note(&format!("{} {}", tr("Rates of", "Tasas del"), rates.day), y + 19.0 * s, colors.text_secondary);
                }
                None => note(if self.bringing.get() { tr("Bringing the rates of today…", "Trayendo las tasas de hoy…") } else { tr("The rates could not be brought.", "No se pudieron traer las tasas.") }, y, colors.text_secondary),
            }
            if !self.bringing.get() {
                let at = rect(top.left + 12.0 * s, y + 40.0 * s, ui.measure(tr("Update the rates", "Actualizar las tasas"), &ui.fonts.small) + 14.0 * s, 24.0 * s);
                let touch = ui.touch(id("bring"), at);
                if touch.hover {
                    ui.fill(at, 4.0, ui.t.window.item_hover);
                }
                ui.text(tr("Update the rates", "Actualizar las tasas"), &ui.fonts.small, at, colors.accent, Align::Center);
                if touch.clicked {
                    self.want(Action::Bring);
                }
            }
        } else if let Some(n) = &both[pair.side] {
            let about = units::about(i, n, pair.units[pair.side], pair.units[1 - pair.side]);
            if !about.is_empty() && y + 38.0 * s < top.bottom + if wide { 0.0 } else { 6.0 * s } {
                note(tr("About equal to", "Es más o menos"), y, colors.text_secondary);
                note(&about.join("   ·   "), y + 18.0 * s, colors.text);
            }
        }
        let keys = keys::plain(!money && KINDS[i].below);
        let pad = RectF { left: pad.left + 4.0 * s, right: pad.right - 4.0 * s, top: pad.top + 4.0 * s, bottom: pad.bottom - 4.0 * s };
        self.grid(ui, &keys, pad, |press| match press {
            Press::Key(key) => Action::Write(key),
            Press::Second => Action::Second,
        });
    }

    fn write(&self, key: Key) {
        let i = self.pair();
        let below = i < KINDS.len() && KINDS[i].below;
        let mut pairs = self.pairs.borrow_mut();
        let fresh = std::mem::take(&mut pairs[i].fresh);
        let typed = &mut pairs[i].typed;
        if fresh && matches!(key, Key::Digit(_) | Key::Point) {
            *typed = "0".into();
        }
        const MOST: usize = 15;
        match key {
            Key::Digit(d) if d < 10 => {
                if typed.chars().filter(char::is_ascii_digit).count() < MOST {
                    if typed == "0" || typed == "-0" {
                        typed.pop();
                    }
                    typed.push((b'0' + d) as char);
                }
            }
            Key::Point if !typed.contains('.') => typed.push('.'),
            Key::Back => {
                typed.pop();
                if typed.is_empty() || typed == "-" {
                    *typed = "0".into();
                }
            }
            Key::Negate if below && typed != "0" => {
                if typed.starts_with('-') {
                    typed.remove(0);
                } else {
                    typed.insert(0, '-');
                }
            }
            Key::Clear | Key::ClearEntry => *typed = "0".into(),
            _ => {}
        }
    }

    // Dates.

    fn dates(&self, ui: &mut Ui, r: RectF) {
        let s = ui.s;
        let colors = ui.t.colors.clone();
        let r = inset(r, 18.0 * s, 6.0 * s);
        let (days, adding) = (self.days.get(), self.adding.get());
        let mut y = r.top;
        let row = |y: &mut f32, h: f32| {
            let at = rect(r.left, *y, width(&r), h * s);
            *y += h * s;
            at
        };
        let way = if adding { tr("Add or subtract days", "Sumar o restar días") } else { tr("Difference between dates", "Diferencia entre fechas") };
        let at = row(&mut y, 34.0);
        if ui.dropdown(id("way"), way, RectF { right: at.left + (ui.measure(way, &ui.fonts.text) + 56.0 * s).min(width(&at)), ..at }) {
            self.want(Action::Way);
        }
        y += 14.0 * s;
        let mut buttons = Vec::new();
        for (i, name) in [tr("From", "Desde"), tr("To", "Hasta")].into_iter().enumerate().take(if adding { 1 } else { 2 }) {
            ui.text(name, &ui.fonts.text, row(&mut y, 26.0), colors.text_secondary, Align::Left);
            let at = row(&mut y, 34.0);
            let at = RectF { right: at.left + (340.0 * s).min(width(&at)), ..at };
            let touch = ui.touch(id(("day", i)), at);
            ui.control(at, touch);
            ui.text(&written_day(days[i]), &ui.fonts.text, RectF { left: at.left + 12.0 * s, right: at.right - 36.0 * s, ..at }, colors.text, Align::Left);
            ui.glyph('\u{E787}', RectF { left: at.right - 36.0 * s, ..at }, colors.text_secondary);
            if touch.clicked {
                self.want(Action::Calendar(if self.calendar.get() == Some(i) { None } else { Some(i) }));
            }
            buttons.push(at);
            y += 12.0 * s;
        }
        if adding {
            let at = row(&mut y, 34.0);
            let mut x = at.left;
            for (name, less) in [(tr("Add", "Sumar"), false), (tr("Subtract", "Restar"), true)] {
                let w = ui.measure(name, &ui.fonts.text) + 44.0 * s;
                let b = rect(x, at.top, w, height(&at));
                let touch = ui.touch(id(("less", less)), b);
                let dot = rect(b.left + 2.0 * s, b.top + 8.0 * s, 18.0 * s, 18.0 * s);
                let here = self.subtract.get() == less;
                ui.fill(dot, 9.0, if here { colors.accent } else { ui.t.window.control });
                ui.stroke(dot, 9.0, if here { colors.accent } else { colors.text_secondary });
                if here {
                    ui.fill(inset(dot, 5.5 * s, 5.5 * s), 9.0, on(colors.accent));
                }
                ui.text(name, &ui.fonts.text, RectF { left: b.left + 28.0 * s, ..b }, colors.text, Align::Left);
                if touch.clicked {
                    self.want(Action::Subtract(less));
                }
                x += w + 10.0 * s;
            }
            y += 10.0 * s;
            let at = row(&mut y, 64.0);
            let each = (width(&at) / 3.0).min(130.0 * s);
            for (i, name) in [tr("Years", "Años"), tr("Months", "Meses"), tr("Days", "Días")].into_iter().enumerate() {
                let b = rect(at.left + i as f32 * each, at.top, each - 10.0 * s, height(&at));
                ui.text(name, &ui.fonts.small, RectF { bottom: b.top + 22.0 * s, ..b }, colors.text_secondary, Align::Left);
                let n = self.amounts.get()[i];
                let f = RectF { top: b.top + 24.0 * s, bottom: b.top + 58.0 * s, ..b };
                ui.fill(f, ui.t.shape.radius, ui.t.window.control);
                ui.stroke(f, ui.t.shape.radius, colors.stroke);
                ui.text(&n.to_string(), &ui.fonts.text, f, colors.text, Align::Center);
                for (glyph, by, x) in [('\u{E738}', -1, f.left), ('\u{E710}', 1, f.right - 30.0 * s)] {
                    if ui.icon_button(id(("amount", i, by)), glyph, inset(rect(x, f.top, 30.0 * s, height(&f)), 2.0 * s, 3.0 * s)) {
                        self.want(Action::Amount(i, by));
                    }
                }
            }
            y += 14.0 * s;
        }
        y += 6.0 * s;
        ui.text(if adding { tr("Date", "Fecha") } else { tr("Difference", "Diferencia") }, &ui.fonts.text, row(&mut y, 26.0), colors.text_secondary, Align::Left);
        let fonts = self.fonts.borrow();
        let big = fonts.as_ref().map_or(ui.fonts.strong.clone(), |f| f.symbol.clone());
        if adding {
            ui.text(&written_day(self.added()), &big, row(&mut y, 34.0), colors.text, Align::Left);
        } else {
            let total = (days[1] - days[0]).abs();
            let all = between(days[0], days[1]);
            let names = [
                (("year", "año"), ("years", "años")),
                (("month", "mes"), ("months", "meses")),
                (("week", "semana"), ("weeks", "semanas")),
                (("day", "día"), ("days", "días")),
            ];
            let parts: Vec<String> = all.iter().zip(names).filter(|(n, _)| **n > 0).map(|(n, (one, many))| several(*n, one, many)).collect();
            let first = if total == 0 { tr("Same dates", "Las mismas fechas").to_owned() } else { parts.join(", ") };
            let font = if ui.measure(&first, &big) <= width(&r) { &big } else { &ui.fonts.strong };
            ui.text(&first, font, row(&mut y, 34.0), colors.text, Align::Left);
            if total >= 7 {
                ui.text(&several(total, ("day", "día"), ("days", "días")), &ui.fonts.text, row(&mut y, 26.0), colors.text_secondary, Align::Left);
            }
        }
        if let Some(i) = self.calendar.get()
            && let Some(button) = buttons.get(i)
        {
            self.pick_day(ui, rect(button.left, button.bottom + 4.0 * s, 300.0 * s, 316.0 * s), days[i]);
        }
    }

    fn added(&self) -> Day {
        let [years, months, days] = self.amounts.get();
        let sign = if self.subtract.get() { -1 } else { 1 };
        dates::shifted(self.days.get()[0], sign * (years * 12 + months)) + sign * days
    }

    fn pick_day(&self, ui: &mut Ui, r: RectF, chosen: Day) {
        let s = ui.s;
        let colors = &ui.t.colors;
        // What is under it was laid out before, so it has already heard the mouse: only what is drawn matters here.
        ui.fill(r, 8.0, ui.t.window.solid());
        ui.stroke(r, 8.0, colors.stroke);
        let month = self.month.get();
        let head = rect(r.left + 12.0 * s, r.top + 6.0 * s, width(&r) - 24.0 * s, 36.0 * s);
        ui.text(&written_month(month), &ui.fonts.strong, head, colors.text, Align::Left);
        for (glyph, by, x) in [('\u{E70E}', -1, head.right - 64.0 * s), ('\u{E70D}', 1, head.right - 32.0 * s)] {
            if ui.icon_button(id(("month", by)), glyph, rect(x, head.top + 3.0 * s, 30.0 * s, 30.0 * s)) {
                self.want(Action::Month(by));
            }
        }
        // As the country of the user begins its weeks: 0 is Monday there too.
        let first = information(LOCALE_IFIRSTDAYOFWEEK).and_then(|n| n.parse::<i32>().ok()).unwrap_or(0);
        let start = dates::first_of(month);
        let start = start - (dates::weekday(start) - first).rem_euclid(7);
        let (cw, ch) = ((width(&r) - 16.0 * s) / 7.0, 34.0 * s);
        for i in 0..7 {
            let name = day_name(first + i);
            let at = rect(r.left + 8.0 * s + i as f32 * cw, head.bottom, cw, 28.0 * s);
            ui.text(&name, &ui.fonts.small, at, colors.text_secondary, Align::Center);
        }
        for i in 0..42 {
            let day = start + i;
            let at = rect(r.left + 8.0 * s + (i % 7) as f32 * cw, head.bottom + 28.0 * s + (i / 7) as f32 * ch, cw, ch);
            let ball = rect((at.left + at.right) / 2.0 - 15.0 * s, at.top + 2.0 * s, 30.0 * s, 30.0 * s);
            let touch = ui.touch(id(("pick", i)), at);
            let mut ink = if dates::month(day) == month { colors.text } else { colors.text_disabled };
            if day == chosen {
                ui.fill(ball, 15.0, colors.accent);
                ink = on(colors.accent);
            } else if touch.hover {
                ui.fill(ball, 15.0, ui.t.window.item_hover);
            }
            if day == today() && day != chosen {
                ui.stroke(ball, 15.0, colors.accent);
            }
            ui.text(&dates::parts(day).2.to_string(), &ui.fonts.text, at, ink, Align::Center);
            if touch.clicked {
                self.want(Action::Day(day));
            }
        }
    }

    // Graphs.

    /// Where the paper is, and where the functions are written.
    fn graph_places(r: RectF, s: f32) -> (RectF, RectF) {
        if width(&r) > 620.0 * s {
            let side = (width(&r) * 0.36).clamp(280.0 * s, 380.0 * s);
            (RectF { right: r.right - side, ..r }, RectF { left: r.right - side, ..r })
        } else {
            let at = r.top + height(&r) * 0.52;
            (RectF { bottom: at, ..r }, RectF { top: at, ..r })
        }
    }

    fn color(i: usize) -> Color {
        let (r, g, b) = COLORS[i % COLORS.len()];
        Color::rgb(r, g, b)
    }

    fn graph(&self, ui: &mut Ui, view: &View, w: &Window, r: RectF) {
        let s = ui.s;
        let (paper, panel) = Self::graph_places(r, s);
        let paper = inset(paper, 8.0 * s, 6.0 * s);
        self.paper(ui, view, paper);
        let mut graph = self.graph.borrow_mut();
        let colors = ui.t.colors.clone();
        let panel = inset(panel, 8.0 * s, 6.0 * s);
        let mut y = panel.top;
        let graph = &mut *graph;
        let count = graph.curves.len();
        for (i, curve) in graph.curves.iter_mut().enumerate() {
            let at = rect(panel.left, y, width(&panel), 42.0 * s);
            y += 46.0 * s;
            let color = Self::color(i);
            let mark = rect(at.left, at.top, 40.0 * s, height(&at));
            let touch = ui.touch(id(("show", i)), mark);
            ui.fill(mark, 4.0, if curve.seen { color } else { color.faded(0.25) });
            ui.text(&format!("ƒ{}", subscript(i + 1)), &ui.fonts.strong, mark, Color::rgb(20, 20, 20).faded(if touch.hover { 0.7 } else { 1.0 }), Align::Center);
            if touch.clicked {
                self.want(Action::HideLine(i));
            }
            let cross = rect(at.right - 34.0 * s, at.top + 6.0 * s, 30.0 * s, 30.0 * s);
            if (count > 1 || !curve.text.is_empty()) && ui.icon_button(id(("remove", i)), '\u{E711}', cross) {
                self.want(Action::RemoveLine(i));
            }
            let field = RectF { left: mark.right + 4.0 * s, right: cross.left - 2.0 * s, ..at };
            let touch = ui.touch(id(("line", i)), field);
            ui.fill(field, 4.0, ui.t.window.control);
            let here = graph.at == i;
            if here {
                ui.fill(rect(field.left, field.bottom - 2.0 * s, width(&field), 2.0 * s), 1.0, color);
            }
            let text = inset(field, 10.0 * s, 0.0);
            if touch.moved {
                curve.text.click(&view.gfx, &view.fonts.text, text, ui.pointer.0, ui.event == velora_core::ui::Event::Drag);
                self.want(Action::Edit(i));
            }
            if let Some(c) = ui.canvas {
                // What does not mean anything yet is said with its colour.
                let bad = !curve.text.is_empty() && curve.line.is_none();
                let look = Look { font: &view.fonts.text, text: if bad { Color::rgb(0xE8, 0x6A, 0x5E) } else { colors.text }, hint: colors.text_disabled, selection: colors.accent.alpha(0.45), caret: colors.text };
                let _ = curve.text.draw(c, &view.gfx, text, &look, tr("y = x^2", "y = x^2"), here && w.is_lit());
            }
        }
        if count < COLORS.len() {
            let label = tr("Another function", "Otra función");
            if ui.button(id("another"), label, rect(panel.left, y, ui.button_width(label) + 10.0 * s, 32.0 * s), false) {
                self.want(Action::AddLine);
            }
            y += 40.0 * s;
        }
        // The letters that can be moved.
        let mut letters: Vec<char> = graph.curves.iter().filter(|c| c.seen).filter_map(|c| c.line.as_ref()).flat_map(Line::letters).collect();
        letters.sort();
        letters.dedup();
        for letter in letters {
            let i = letter as usize - 'a' as usize;
            let at = rect(panel.left, y, width(&panel), 32.0 * s);
            y += 32.0 * s;
            let value = graph.letters[i];
            ui.text(&format!("{letter} = {value:.2}"), &ui.fonts.text, RectF { right: at.left + 92.0 * s, ..at }, colors.text, Align::Left);
            if let Some(to) = ui.slider(id(("letter", i)), ((value + 10.0) / 20.0) as f32, RectF { left: at.left + 92.0 * s, ..at }) {
                self.want(Action::Letter(i, (to as f64 * 20.0 - 10.0) * 20.0));
            }
        }
        if y + 40.0 * s < panel.bottom {
            let each = (width(&panel) / LETTERS.len() as f32).min(58.0 * s);
            for (i, text) in LETTERS.into_iter().enumerate() {
                let at = inset(rect(panel.left + i as f32 * each, panel.bottom - 40.0 * s, each, 38.0 * s), s, s);
                let touch = ui.touch(id(("insert", i)), at);
                ui.control(at, touch);
                ui.text(match text { "sqrt" => "√", "pi" => "π", "^" => "xʸ", t => t }, &ui.fonts.text, at, colors.text, Align::Center);
                if touch.clicked {
                    self.want(Action::Insert(text));
                }
            }
        }
    }

    fn paper(&self, ui: &Ui, view: &View, r: RectF) {
        let s = ui.s;
        let graph = self.graph.borrow();
        let colors = &ui.t.colors;
        ui.fill(r, 6.0, ui.t.window.control.faded(0.6));
        ui.stroke(r, 6.0, colors.stroke);
        let per = graph.zoom / (100.0 * s) as f64;
        let (w, h) = (width(&r), height(&r));
        let across = (graph.middle.0 - per * w as f64 / 2.0, graph.middle.0 + per * w as f64 / 2.0);
        let up = (graph.middle.1 - per * h as f64 / 2.0, graph.middle.1 + per * h as f64 / 2.0);
        let to_x = |x: f64| r.left + ((x - across.0) / per) as f32;
        let to_y = |y: f64| r.bottom - ((y - up.0) / per) as f32;
        let inside = gfx::contains(&r, ui.pointer.0, ui.pointer.1);
        if let Some(c) = ui.canvas {
            c.clipped(inset(r, s, s), || {
                let step = graph::step(across.1 - across.0, (w / (84.0 * s)) as f64);
                let digits = (-step.log10().floor()).max(0.0) as usize;
                let faint = colors.text.faded(0.1);
                let name = |v: f64| self.engine.borrow().style.typed(&format!("{v:.digits$}"));
                let axis = (to_x(0.0).clamp(r.left + 4.0 * s, r.right - 34.0 * s), to_y(0.0).clamp(r.top + 2.0 * s, r.bottom - 20.0 * s));
                let mut i = (across.0 / step).ceil() as i64;
                while i as f64 * step <= across.1 {
                    let x = to_x(i as f64 * step).round();
                    c.fill(rect(x, r.top, s.max(1.0).floor(), h), if i == 0 { colors.text.faded(0.6) } else { faint });
                    if i != 0 {
                        ui.text(&name(i as f64 * step), &ui.fonts.small, rect(x - 40.0 * s, axis.1, 80.0 * s, 18.0 * s), colors.text_secondary, Align::Center);
                    }
                    i += 1;
                }
                let mut i = (up.0 / step).ceil() as i64;
                while i as f64 * step <= up.1 {
                    let y = to_y(i as f64 * step).round();
                    c.fill(rect(r.left, y, w, s.max(1.0).floor()), if i == 0 { colors.text.faded(0.6) } else { faint });
                    if i != 0 {
                        ui.text(&name(i as f64 * step), &ui.fonts.small, rect(axis.0 + 4.0 * s, y - 9.0 * s, 70.0 * s, 18.0 * s), colors.text_secondary, Align::Left);
                    }
                    i += 1;
                }
                for (n, curve) in graph.curves.iter().enumerate().filter(|(_, c)| c.seen) {
                    let color = Self::color(n);
                    match &curve.line {
                        Some(Line::Height(tree)) => {
                            for piece in graph::follow(tree, &graph.letters, across, up, (w, h)) {
                                let points: Vec<_> = piece.iter().map(|(x, y)| (r.left + x, r.top + y)).collect();
                                let _ = velora_core::ink::stroke(c, &points, 2.2 * s, color);
                            }
                        }
                        Some(Line::Upright(tree)) => {
                            let x = tree.at(0.0, &graph.letters);
                            if x.is_finite() {
                                c.fill(rect(to_x(x) - 1.1 * s, r.top, 2.2 * s, h), color);
                            }
                        }
                        None => {}
                    }
                }
                if !inside {
                    return;
                }
                // The nearest place that matters or, without one, the point of the line under the mouse.
                let mut best: Option<(f32, f32, f32, String, Color)> = None;
                for (n, curve) in graph.curves.iter().enumerate().filter(|(_, c)| c.seen) {
                    let Some(Line::Height(tree)) = &curve.line else { continue };
                    let (px, py) = ui.pointer;
                    let short = |v: f64| self.engine.borrow().style.write(&Num::from_f64(format!("{v:.4}").parse().unwrap_or(v)), 12, false);
                    for (mark, x, y) in graph::marks(tree, &graph.letters, across) {
                        let (sx, sy) = (to_x(x), to_y(y));
                        let far = (sx - px).hypot(sy - py);
                        if far < 14.0 * s && best.as_ref().is_none_or(|b| far < b.0) {
                            let what = match mark {
                                Mark::Zero => tr("Zero", "Corte con X"),
                                Mark::Start => tr("Y axis", "Corte con Y"),
                                Mark::High => tr("Maximum", "Máximo"),
                                Mark::Low => tr("Minimum", "Mínimo"),
                            };
                            best = Some((far, sx, sy, format!("{what} ({}; {})", short(x), short(y)), Self::color(n)));
                        }
                    }
                    if best.is_none() {
                        let x = across.0 + (px - r.left) as f64 * per;
                        let y = tree.at(x, &graph.letters);
                        let sy = to_y(y);
                        if y.is_finite() && (sy - py).abs() < 26.0 * s {
                            best = Some((f32::MAX, px, sy, format!("({}; {})", short(x), short(y)), Self::color(n)));
                        }
                    }
                }
                if let Some((_, x, y, text, color)) = best {
                    c.fill_round(rect(x - 5.0 * s, y - 5.0 * s, 10.0 * s, 10.0 * s), 5.0 * s, color);
                    let wide = ui.measure(&text, &ui.fonts.small) + 18.0 * s;
                    let tip = rect((x + 10.0 * s).min(r.right - wide - 6.0 * s), (y - 34.0 * s).max(r.top + 6.0 * s), wide, 26.0 * s);
                    c.fill_round(tip, 5.0 * s, ui.t.window.solid());
                    c.stroke_round(tip, 5.0 * s, s.max(1.0), colors.stroke);
                    ui.text(&text, &ui.fonts.small, tip, colors.text, Align::Center);
                }
            });
        }
        let _ = view;
        drop(graph);
        // Above the paper, so a click on them does not take it.
        for (i, (glyph, action)) in [('\u{E710}', Action::Zoom(0.8)), ('\u{E738}', Action::Zoom(1.25)), ('\u{E80F}', Action::Centre)].into_iter().enumerate() {
            let at = rect(r.right - 40.0 * s, r.top + 8.0 * s + i as f32 * 36.0 * s, 32.0 * s, 32.0 * s);
            let touch = ui.touch(id(("zoom", i)), at);
            ui.fill(at, 4.0, ui.t.window.solid());
            ui.control(at, touch);
            ui.text(&glyph.to_string(), &ui.fonts.small_glyphs, at, colors.text, Align::Center);
            if touch.clicked {
                self.want(action);
            }
        }
    }

    fn paper_place(&self, w: &Window) -> RectF {
        let s = w.scale();
        let (cw, ch) = w.client();
        inset(Self::graph_places(rect(0.0, (TITLE + HEAD) * s, cw, ch - (TITLE + HEAD) * s), s).0, 8.0 * s, 6.0 * s)
    }

    /// Nearer or further, keeping still what is under the mouse.
    fn zoom(&self, w: &Window, by: f64, at: Option<(f32, f32)>) {
        let r = self.paper_place(w);
        let mut graph = self.graph.borrow_mut();
        let per = graph.zoom / (100.0 * w.scale()) as f64;
        let at = at.filter(|(x, y)| gfx::contains(&r, *x, *y)).unwrap_or(((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0));
        let from = ((at.0 - (r.left + r.right) / 2.0) as f64 * per, ((r.top + r.bottom) / 2.0 - at.1) as f64 * per);
        let by = (graph.zoom * by).clamp(1e-6, 1e9) / graph.zoom;
        graph.middle = (graph.middle.0 + from.0 * (1.0 - by), graph.middle.1 + from.1 * (1.0 - by));
        graph.zoom *= by;
    }

    fn read_line(&self) {
        let mut graph = self.graph.borrow_mut();
        let at = graph.at;
        if let Some(curve) = graph.curves.get_mut(at) {
            curve.line = graph::read(curve.text.text());
        }
    }

    // Menus.

    fn list(&self, w: &Rc<Window>, all: &[(String, Action)], chosen: Option<usize>) {
        let mut menu = Flyout::new();
        for (i, (name, _)) in all.iter().enumerate() {
            menu.item(i as u32 + 1, if chosen == Some(i) { '\u{E73E}' } else { ' ' }, name);
        }
        let at = w.pointer.get();
        if let Some(i) = w.show_menu(&menu, at)
            && let Some((_, action)) = all.get(i as usize - 1)
        {
            self.run(w, action.clone());
        }
    }

    fn run(&self, w: &Rc<Window>, action: Action) {
        match action {
            Action::Go(page) => self.go(w, page),
            Action::Menu(on) => {
                self.menu.set(on);
                w.wake();
            }
            Action::Press(key) => self.press(w, key),
            Action::Second => self.second.set(!self.second.get()),
            Action::Angle => {
                {
                    let mut engine = self.engine.borrow_mut();
                    engine.angle = match engine.angle {
                        Angle::Degrees => Angle::Radians,
                        Angle::Radians => Angle::Gradians,
                        Angle::Gradians => Angle::Degrees,
                    };
                }
                self.save();
            }
            Action::Powers => {
                let mut engine = self.engine.borrow_mut();
                engine.powers = !engine.powers;
            }
            Action::Trig => self.trig_menu(w),
            Action::Functions => self.list(w, &keys::FUNCTIONS.map(|(n, k)| (n.to_owned(), Action::Press(k))), None),
            Action::Bitwise => self.list(w, &keys::BITWISE.map(|(n, k)| (n.to_owned(), Action::Press(k))), None),
            Action::Shifts => {
                let all = [
                    (Shift::Arithmetic, tr("Arithmetic shift", "Desplazamiento aritmético")),
                    (Shift::Logical, tr("Logical shift", "Desplazamiento lógico")),
                    (Shift::Rotate, tr("Rotate circular shift", "Rotación circular")),
                    (Shift::Carry, tr("Rotate through carry", "Rotación con acarreo")),
                ];
                let mut menu = Flyout::new();
                let now = self.engine.borrow().shift;
                for (i, (shift, name)) in all.iter().enumerate() {
                    menu.item(i as u32 + 1, if *shift == now { '\u{E73E}' } else { ' ' }, name);
                }
                if let Some(i) = w.show_menu(&menu, w.pointer.get()) {
                    self.engine.borrow_mut().shift = all[i as usize - 1].0;
                }
            }
            Action::Word => {
                let mut engine = self.engine.borrow_mut();
                let at = Word::ALL.iter().position(|(w, _)| *w == engine.word).unwrap_or(0);
                engine.set_word(Word::ALL[(at + 1) % 4].0);
            }
            Action::Base(base) => self.engine.borrow_mut().set_base(base),
            Action::Bits(on) => self.bits.set(on),
            Action::Flip(bit) => self.engine.borrow_mut().flip(bit),
            Action::Store => {
                self.engine.borrow_mut().store();
                if self.is_wide(w) {
                    self.memory_tab.set(true);
                }
            }
            Action::Recall(i) => {
                let mut engine = self.engine.borrow_mut();
                if let Some(n) = engine.memory.get(i).cloned() {
                    engine.take(n);
                }
                self.aside.set(false);
            }
            Action::Change(i, add) => self.engine.borrow_mut().change_memory(i, add),
            Action::Forget(None) => self.engine.borrow_mut().memory.clear(),
            Action::Forget(Some(i)) => {
                let mut engine = self.engine.borrow_mut();
                if i < engine.memory.len() {
                    engine.memory.remove(i);
                }
            }
            Action::Take(i) => {
                let mut engine = self.engine.borrow_mut();
                if let Some(n) = engine.history.get(i).map(|p| p.value.clone()) {
                    engine.take(n);
                }
                self.aside.set(false);
            }
            Action::ForgetPast => self.engine.borrow_mut().history.clear(),
            Action::Aside(on) => self.aside.set(on),
            Action::Tab(memory) => {
                self.memory_tab.set(memory);
                self.aside_scroll.set(0.0);
            }
            Action::Above => {
                self.above.set(!self.above.get());
                w.keep_above(self.above.get());
            }
            Action::Write(key) => self.write(key),
            Action::Side(side) => {
                let i = self.pair();
                let other = self.both(i)[side].clone();
                let mut pairs = self.pairs.borrow_mut();
                if pairs[i].side != side {
                    // What was worked out is now what is written.
                    let digits = if i == KINDS.len() { 8 } else { 12 };
                    pairs[i].typed = other.map_or("0".into(), |n| {
                        let plain = Style { point: ".".into(), group: String::new(), sizes: vec![0] };
                        let text = plain.write(&n, digits, false);
                        if text.contains('e') { "0".into() } else { text }
                    });
                    pairs[i].side = side;
                    pairs[i].fresh = true;
                }
            }
            Action::Choose(side) => self.choose(w, side),
            Action::Bring => {
                *self.rates.borrow_mut() = self.rates.borrow_mut().take().map(|r| Rates { day: String::new(), ..r });
                self.bring(w);
            }
            Action::Way => {
                let all = [(tr("Difference between dates", "Diferencia entre fechas"), false), (tr("Add or subtract days", "Sumar o restar días"), true)];
                let mut menu = Flyout::new();
                for (i, (name, adding)) in all.iter().enumerate() {
                    menu.item(i as u32 + 1, if *adding == self.adding.get() { '\u{E73E}' } else { ' ' }, name);
                }
                if let Some(i) = w.show_menu(&menu, w.pointer.get()) {
                    self.adding.set(all[i as usize - 1].1);
                    self.calendar.set(None);
                }
            }
            Action::Calendar(which) => {
                self.calendar.set(which);
                if let Some(i) = which {
                    self.month.set(dates::month(self.days.get()[i]));
                }
            }
            Action::Month(by) => self.month.set(self.month.get() + by),
            Action::Day(day) => {
                if let Some(i) = self.calendar.take() {
                    let mut days = self.days.get();
                    days[i] = day;
                    self.days.set(days);
                }
            }
            Action::Subtract(on) => self.subtract.set(on),
            Action::Amount(i, by) => {
                let mut all = self.amounts.get();
                all[i] = (all[i] + by * if key_down(VK_SHIFT.0) { 10 } else { 1 }).clamp(0, 999);
                self.amounts.set(all);
            }
            Action::Edit(i) => {
                self.graph.borrow_mut().at = i;
                w.light();
            }
            Action::AddLine => {
                let mut graph = self.graph.borrow_mut();
                graph.curves.push(Curve { text: Field::default(), line: None, seen: true });
                graph.at = graph.curves.len() - 1;
                w.light();
            }
            Action::RemoveLine(i) => {
                let mut graph = self.graph.borrow_mut();
                if graph.curves.len() > 1 {
                    graph.curves.remove(i);
                } else {
                    graph.curves[0] = Curve { text: Field::default(), line: None, seen: true };
                }
                graph.at = graph.at.min(graph.curves.len() - 1);
            }
            Action::HideLine(i) => {
                let mut graph = self.graph.borrow_mut();
                graph.curves[i].seen = !graph.curves[i].seen;
            }
            Action::Letter(i, twenty) => self.graph.borrow_mut().letters[i] = (twenty / 20.0 * 20.0).round() / 20.0,
            Action::Zoom(by) => self.zoom(w, by, None),
            Action::Centre => {
                let mut graph = self.graph.borrow_mut();
                (graph.middle, graph.zoom) = ((0.0, 0.0), 4.0);
            }
            Action::Insert(text) => {
                {
                    let mut graph = self.graph.borrow_mut();
                    let at = graph.at;
                    let field = &mut graph.curves[at].text;
                    let call = matches!(text, "sin" | "cos" | "sqrt");
                    field.insert(&if call { format!("{text}(") } else { text.to_owned() });
                }
                self.read_line();
                w.light();
            }
        }
        w.invalidate();
    }

    fn trig_menu(&self, w: &Rc<Window>) {
        const INVERSE: u32 = 100;
        const HYPERBOLIC: u32 = 101;
        loop {
            let all = keys::trig(self.inverse.get(), self.hyperbolic.get());
            let mut menu = Flyout::new();
            for (id, name, on) in [(INVERSE, tr("Inverse", "Inversa"), self.inverse.get()), (HYPERBOLIC, tr("Hyperbolic", "Hiperbólica"), self.hyperbolic.get())] {
                menu.item(id, if on { '\u{E73E}' } else { ' ' }, name);
            }
            menu.separator();
            for (i, (name, _)) in all.iter().enumerate() {
                menu.item(i as u32 + 1, ' ', name);
            }
            match w.show_menu(&menu, w.pointer.get()) {
                Some(INVERSE) => self.inverse.set(!self.inverse.get()),
                Some(HYPERBOLIC) => self.hyperbolic.set(!self.hyperbolic.get()),
                Some(i) => return self.press(w, Key::One(all[i as usize - 1].1)),
                None => return,
            }
        }
    }

    fn choose(&self, w: &Rc<Window>, side: usize) {
        let i = self.pair();
        let names: Vec<&str> = if i < KINDS.len() { KINDS[i].units.iter().map(|u| tr(u.name.0, u.name.1)).collect() } else { COINS.iter().map(|c| tr(c.2.0, c.2.1)).collect() };
        let now = self.pairs.borrow()[i].units[side];
        let mut menu = Flyout::new();
        for (n, name) in names.iter().enumerate() {
            menu.item(n as u32 + 1, if n == now { '\u{E73E}' } else { ' ' }, name);
        }
        if let Some(n) = w.show_menu(&menu, w.pointer.get()) {
            let mut pairs = self.pairs.borrow_mut();
            let n = n as usize - 1;
            // Choosing the one of the other side changes them over.
            if pairs[i].units[1 - side] == n {
                pairs[i].units.swap(0, 1);
            } else {
                pairs[i].units[side] = n;
            }
            drop(pairs);
            self.save();
        }
    }

    fn copy(&self, w: &Rc<Window>) {
        let text = match self.page.get() {
            Page::Keys(_) => self.engine.borrow().display().unwrap_or_default(),
            Page::Units(_) | Page::Money => {
                let i = self.pair();
                let side = 1 - self.pairs.borrow()[i].side;
                self.both(i)[side].as_ref().map_or(String::new(), |n| self.engine.borrow().style.write(n, 12, false))
            }
            Page::Dates if self.adding.get() => written_day(self.added()),
            Page::Dates => (self.days.get()[1] - self.days.get()[0]).abs().to_string(),
            Page::Graph => return,
        };
        let _ = clipboard::set_text(w.hwnd, &text);
    }

    fn paste(&self, w: &Rc<Window>) {
        let Some(text) = clipboard::text(w.hwnd) else { return };
        match self.page.get() {
            Page::Keys(mode) => {
                let mut engine = self.engine.borrow_mut();
                if let Some(n) = engine.style.read(&text).and_then(|t| Num::parse(&t)) {
                    return engine.take(n);
                }
                // A whole operation, as if it were written.
                let text = text.trim();
                let point = engine.style.point.clone();
                if text.chars().count() < 400 && text.chars().all(|c| c.is_whitespace() || point.starts_with(c) || keys::written(c, mode).is_some() || "×÷−".contains(c)) {
                    for c in text.chars().filter(|c| !c.is_whitespace()) {
                        let key = match c {
                            '×' => Some(Key::Op(Op::Mul)),
                            '÷' => Some(Key::Op(Op::Div)),
                            '−' => Some(Key::Op(Op::Sub)),
                            c => keys::written(c, mode),
                        };
                        if let Some(key) = key {
                            engine.press(key);
                        }
                    }
                }
            }
            Page::Units(_) | Page::Money => {
                if let Some(text) = self.engine.borrow().style.read(&text).filter(|t| !t.contains('e')) {
                    let i = self.pair();
                    self.pairs.borrow_mut()[i].typed = text;
                }
            }
            _ => {}
        }
    }
}

fn subscript(n: usize) -> String {
    n.to_string().chars().filter_map(|c| char::from_u32(0x2080 + c.to_digit(10)?)).collect()
}

impl App for Calculator {
    fn dress(&self, _: &Window, view: &View) -> Result<()> {
        let (gfx, s) = (&view.gfx, view.scale);
        let (text, icons) = (&view.theme.fonts.text, &view.theme.fonts.icons);
        let display = [46.0, 38.0, 32.0, 27.0, 23.0, 19.0, 16.0, 13.0].into_iter().map(|px| gfx.font(text, px * s, gfx::SEMIBOLD)).collect::<Result<Vec<_>>>()?;
        self.fonts.replace(Some(Fonts {
            display,
            key: gfx.font(text, 15.0 * s, gfx::REGULAR)?,
            digit: gfx.font(text, 18.0 * s, gfx::SEMIBOLD)?,
            glyph: gfx.font(icons, 15.0 * s, gfx::REGULAR)?,
            symbol: gfx.font(text, 20.0 * s, gfx::SEMIBOLD)?,
        }));
        self.engine.borrow_mut().style = style();
        Ok(())
    }

    fn moving(&self, _: &Window, elapsed: f32) -> bool {
        let goal = self.menu.get() as u8 as f32;
        self.menu_seen.set(self.menu_glide.go(self.menu_seen.get(), goal, elapsed, 24.0, 0.004));
        let flashing = self.flash.get().is_some_and(|(_, t)| t.elapsed().as_millis() < 160);
        if !flashing {
            self.flash.set(None);
        }
        self.menu_seen.get() != goal || flashing
    }

    fn pass(&self, w: &Window, view: &View, ui: &mut Ui) {
        let s = ui.s;
        let (cw, ch) = w.client();
        ui.text(tr("Calculator", "Calculadora"), &ui.fonts.small, rect(16.0 * s, 0.0, 200.0 * s, TITLE * s), ui.t.colors.text_secondary, Align::Left);
        let area = rect(0.0, TITLE * s, cw, ch - TITLE * s);
        let pointer = ui.pointer;
        let covered = self.menu_seen.get() > 0.0;
        if covered {
            // What is under the menu does not hear the mouse.
            ui.pointer = (-1.0, -1.0);
        }
        self.header(ui, view, area);
        let body = RectF { top: area.top + HEAD * s, ..area };
        match self.page.get() {
            Page::Keys(mode) => {
                let wide = self.is_wide(w);
                let place = if wide { RectF { right: body.right - ASIDE * s, ..body } } else { body };
                let open = self.aside.get() && !wide;
                let sheet = RectF { top: body.top + height(&body) * 0.24, ..body };
                if open && gfx::contains(&sheet, ui.pointer.0, ui.pointer.1) {
                    let before = std::mem::replace(&mut ui.pointer, (-1.0, -1.0));
                    self.keys(ui, mode, place);
                    ui.pointer = before;
                } else {
                    self.keys(ui, mode, place);
                }
                if wide {
                    self.past(ui, RectF { left: place.right, ..body }, true);
                } else if open {
                    self.past(ui, inset(sheet, 4.0 * s, 4.0 * s), false);
                }
            }
            Page::Units(_) | Page::Money => self.convert(ui, body),
            Page::Dates => self.dates(ui, body),
            Page::Graph => self.graph(ui, view, w, body),
        }
        ui.pointer = pointer;
        self.side_menu(ui, w);
    }

    fn act(&self, w: &Rc<Window>) {
        // Dragging the paper is not for any of its buttons.
        let r = self.paper_place(w);
        if self.page.get() == Page::Graph && self.menu_seen.get() == 0.0 {
            let now = w.pointer.get();
            let held = key_down(VK_LBUTTON.0);
            let mut graph = self.graph.borrow_mut();
            let free = w.active.get().is_none() || w.active.get() == Some(id("paper"));
            if !held {
                graph.grip = None;
            } else if let Some(from) = graph.grip {
                let per = graph.zoom / (100.0 * w.scale()) as f64;
                graph.middle.0 -= (now.0 - from.0) as f64 * per;
                graph.middle.1 += (now.1 - from.1) as f64 * per;
                graph.grip = Some(now);
            } else if free && gfx::contains(&r, now.0, now.1) {
                graph.grip = Some(now);
                w.active.set(Some(id("paper")));
            }
        }
        for action in self.actions.take() {
            self.run(w, action);
        }
    }

    fn key(&self, w: &Rc<Window>, key: VIRTUAL_KEY) -> bool {
        let (ctrl, alt) = (key_down(VK_CONTROL.0), key_down(VK_MENU.0));
        if alt && (VK_1.0..=VK_6.0).contains(&key.0) {
            self.go(w, Page::all()[(key.0 - VK_1.0) as usize]);
            return true;
        }
        if key == VK_ESCAPE && (self.menu.get() || self.aside.get() || self.calendar.get().is_some()) {
            self.menu.set(false);
            self.aside.set(false);
            self.calendar.set(None);
            w.wake();
            return true;
        }
        if self.page.get() == Page::Graph {
            let mut graph = self.graph.borrow_mut();
            let at = graph.at;
            if matches!(key, VK_UP | VK_DOWN | VK_TAB | VK_RETURN) {
                let count = graph.curves.len();
                if key == VK_RETURN && at + 1 == count && count < COLORS.len() && !graph.curves[at].text.is_empty() {
                    drop(graph);
                    self.run(w, Action::AddLine);
                    return true;
                }
                graph.at = if key == VK_UP { at.saturating_sub(1) } else { (at + 1).min(count - 1) };
                w.light();
                return true;
            }
            let change = graph.curves[at].text.key(key, w.hwnd);
            drop(graph);
            if change == Some(Change::Edited) {
                self.read_line();
            }
            if change.is_some() {
                w.light();
            }
            return change.is_some();
        }
        if ctrl && !alt {
            let action = match key {
                VK_C => return { self.copy(w); true },
                VK_V => return { self.paste(w); true },
                VK_M => Action::Store,
                VK_P => Action::Change(0, true),
                VK_Q => Action::Change(0, false),
                VK_R => Action::Recall(0),
                VK_L => Action::Forget(None),
                VK_H => Action::Aside(!self.aside.get()),
                _ => return false,
            };
            if matches!(self.page.get(), Page::Keys(_)) {
                self.run(w, action);
            }
            return true;
        }
        let programmer = self.page.get() == Page::Keys(Mode::Programmer);
        let press = match key {
            VK_DELETE => Key::ClearEntry,
            VK_F9 => Key::Negate,
            VK_F5 | VK_F6 | VK_F7 | VK_F8 if programmer => {
                self.run(w, Action::Base(Base::ALL[(key.0 - VK_F5.0) as usize].0));
                return true;
            }
            VK_F3 | VK_F4 | VK_F5 if self.page.get() == Page::Keys(Mode::Scientific) => {
                self.engine.borrow_mut().angle = [Angle::Degrees, Angle::Radians, Angle::Gradians][(key.0 - VK_F3.0) as usize];
                self.save();
                return true;
            }
            VK_LEFT | VK_UP | VK_PRIOR if self.calendar.get().is_some() => {
                self.month.set(self.month.get() - 1);
                return true;
            }
            VK_RIGHT | VK_DOWN | VK_NEXT if self.calendar.get().is_some() => {
                self.month.set(self.month.get() + 1);
                return true;
            }
            VK_TAB if matches!(self.page.get(), Page::Units(_) | Page::Money) => {
                let side = 1 - self.pairs.borrow()[self.pair()].side;
                self.run(w, Action::Side(side));
                return true;
            }
            _ => return false,
        };
        match self.page.get() {
            Page::Keys(_) => self.press(w, press),
            Page::Units(_) | Page::Money => self.write(press),
            _ => return false,
        }
        true
    }

    fn typed(&self, w: &Rc<Window>, unit: u16) {
        if key_down(VK_CONTROL.0) && !key_down(VK_MENU.0) {
            return;
        }
        match self.page.get() {
            Page::Graph => {
                let changed = {
                    let mut graph = self.graph.borrow_mut();
                    let at = graph.at;
                    graph.curves[at].text.typed(unit)
                };
                if changed {
                    self.read_line();
                    w.light();
                }
            }
            Page::Keys(mode) => {
                if let Some(key) = char::from_u32(unit as u32).and_then(|c| keys::written(c, mode)) {
                    self.press(w, key);
                    self.flash.set(Some((key, Instant::now())));
                    w.wake();
                }
            }
            Page::Units(_) | Page::Money => {
                let key = match char::from_u32(unit as u32) {
                    Some('-') => Some(Key::Negate),
                    Some(c) => keys::written(c, Mode::Standard),
                    None => None,
                };
                if let Some(key) = key {
                    self.write(key);
                    self.flash.set(Some((key, Instant::now())));
                    w.wake();
                }
            }
            Page::Dates => {}
        }
    }

    fn wheel(&self, w: &Rc<Window>, turns: f32, _: bool) {
        let s = w.scale();
        let step = turns * 96.0 * s;
        if self.menu.get() {
            let limit = (Self::menu_length() * s - (w.client().1 - (TITLE + HEAD) * s)).max(0.0);
            self.menu_scroll.set((self.menu_scroll.get() - step).clamp(0.0, limit));
        } else if self.page.get() == Page::Graph {
            self.zoom(w, 0.86f64.powf(turns as f64), Some(w.pointer.get()));
        } else if self.calendar.get().is_some() {
            self.month.set(self.month.get() - turns.signum() as i32);
        } else if self.is_wide(w) || self.aside.get() {
            let engine = self.engine.borrow();
            let long = if self.memory_tab.get() { engine.memory.len() as f32 * 78.0 } else { engine.history.len() as f32 * 68.0 } * s;
            let room = w.client().1 - (TITLE + HEAD) * s - 92.0 * s;
            let room = if self.is_wide(w) { room } else { room * 0.76 };
            self.aside_scroll.set((self.aside_scroll.get() - step).clamp(0.0, (long - room).max(0.0)));
        }
        w.invalidate();
    }

    fn menu(&self, w: &Rc<Window>, _: (f32, f32)) {
        const COPY: u32 = 1;
        const PASTE: u32 = 2;
        if self.page.get() == Page::Graph {
            return;
        }
        let mut menu = Flyout::new();
        menu.item(COPY, '\u{E8C8}', tr("Copy", "Copiar")).hint(&now("calculator", "Ctrl+C")).item(PASTE, '\u{E77F}', tr("Paste", "Pegar")).hint(&now("calculator", "Ctrl+V"));
        match w.show_menu(&menu, w.pointer.get()) {
            Some(COPY) => self.copy(w),
            Some(PASTE) => self.paste(w),
            _ => {}
        }
    }

    fn message(&self, w: &Rc<Window>, msg: u32, _: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if msg != MSG_RATES {
            return None;
        }
        let rates = *unsafe { Box::from_raw(l.0 as *mut Option<Rates>) };
        self.bringing.set(false);
        if let Some(rates) = rates {
            self.rates.replace(Some(rates));
        }
        w.invalidate();
        Some(LRESULT(0))
    }

    fn asked(&self, w: &Rc<Window>, words: &str) {
        if let Some(page) = Page::all().into_iter().find(|p| p.name() == words.trim().to_lowercase()) {
            self.go(w, page);
        }
    }

    fn pointer(&self, w: &Window) -> Option<PCWSTR> {
        if self.page.get() != Page::Graph || self.menu.get() {
            return None;
        }
        let (x, y) = w.pointer.get();
        if self.graph.borrow().grip.is_some() {
            return Some(IDC_SIZEALL);
        }
        let s = w.scale();
        let (cw, ch) = w.client();
        let panel = Self::graph_places(rect(0.0, (TITLE + HEAD) * s, cw, ch - (TITLE + HEAD) * s), s).1;
        let rows = self.graph.borrow().curves.len() as f32 * 46.0 * s;
        let field = RectF { left: panel.left + 52.0 * s, right: panel.right - 44.0 * s, bottom: panel.top + 6.0 * s + rows, ..panel };
        Some(if gfx::contains(&field, x, y) { IDC_IBEAM } else { IDC_ARROW })
    }
}

pub fn run() {
    velora_core::window::run(KIND, |w| Rc::new(Calculator::new(w)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calendar_has_the_days_of_the_week() {
        use windows::Win32::Globalization::LOCALE_SMONTHNAME1;
        let days: Vec<String> = (0..7).map(day_name).collect();
        assert!(days.iter().all(|d| !d.is_empty()) && day_name(7) == days[0] && day_name(-1) == days[6], "{days:?}");
        assert!((0..12).filter_map(|m| information(LOCALE_SMONTHNAME1 + m)).all(|m| !days.contains(&m)), "{days:?}");
    }

    #[test]
    fn the_time_between_two_days_is_counted_on_the_calendar() {
        let d = dates::day;
        assert_eq!(between(d(2026, 1, 1), d(2026, 12, 28)), [0, 11, 3, 6]);
        assert_eq!(between(d(2024, 2, 29), d(2026, 2, 28)), [2, 0, 0, 0]);
        assert_eq!(between(d(2026, 12, 28), d(2026, 12, 20)), [0, 0, 1, 1]);
        assert_eq!(between(d(2026, 5, 5), d(2026, 5, 5)), [0, 0, 0, 0]);
    }

    #[test]
    fn every_page_has_a_name_of_its_own() {
        let mut names: Vec<_> = Page::all().iter().map(|p| p.name()).collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!((names.len(), count), (18, 18));
        assert_eq!(subscript(12), "₁₂");
    }
}
