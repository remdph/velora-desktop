//! The panel of the clock: a classic face, a calendar to go through, and the time in other cities.

use crate::app;
use velora_core::dates::{self, Day};
use crate::notices::Notices;
use crate::panel::{Content, Pass};
use crate::world::{self, Place};
use std::cell::{Cell, RefCell};
use std::f32::consts::TAU;
use velora_core::anim::{Clock, Glide};
use velora_core::config;
use velora_core::gfx::{self, Canvas, Font, Gfx, RectF, rect};
use velora_core::i18n::{fill, locale, plural, tr};
use velora_core::process;
use velora_core::theme::{Color, Theme};
use velora_core::ui::{Align, Event, id};
use velora_core::win::from_wide;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::PCWSTR;

const COLUMNS: i32 = 7;
const ROWS: i32 = 6;
const CELL: f32 = 38.0;
/// Cities at most, so that the panel fits on any screen.
const PLACES: usize = 6;

/// How far away the calendar is seen from.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Zoom {
    Days,
    Months,
    Years,
}

impl Zoom {
    /// Months in each page.
    fn page(self) -> i32 {
        match self {
            Self::Days => 1,
            Self::Months => 12,
            Self::Years => 144,
        }
    }
}

pub struct Calendar {
    chosen: Cell<Day>,
    zoom: Cell<Zoom>,
    /// Page on show, counting from the year 0, and the one it is going to.
    at: Cell<f32>,
    goal: Cell<i32>,
    clock: Clock,
    /// Where the mouse was pressed on the pages, where the page was then, and whether it has moved since.
    grip: Cell<Option<(f32, f32, bool)>>,
    /// Top and bottom of the calendar, where the wheel turns its pages.
    pages: Cell<(f32, f32)>,
    /// Turns of the wheel that do not make a page yet.
    wheel: Cell<f32>,
    /// Appears when the zoom changes, from 0 to 1.
    fade: Cell<f32>,
    turning: Glide,
    fading: Glide,
    places: RefCell<Vec<Place>>,
    adding: Cell<bool>,
    options: config::CalendarOptions,
    /// 0 is Monday.
    first: i32,
    names: Vec<String>,
    /// `None` when the user does not want them here.
    notices: Option<Notices>,
}

fn today() -> Day {
    let t = unsafe { GetLocalTime() };
    dates::day(t.wYear as i32, t.wMonth as i32, t.wDay as i32)
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// A date in the user's language.
fn written(day: Day, format: &str) -> String {
    let (y, m, d) = dates::parts(day);
    let date = SYSTEMTIME { wYear: y.clamp(1601, 9999) as u16, wMonth: m as u16, wDay: d as u16, ..Default::default() };
    let mut buf = [0u16; 160];
    let format = windows::core::HSTRING::from(format);
    unsafe { GetDateFormatEx(&locale(), ENUM_DATE_FORMATS_FLAGS(0), Some(&date), &format, Some(&mut buf), None) };
    from_wide(&buf)
}

/// The time as Windows writes it.
fn time(t: &SYSTEMTIME, seconds: bool) -> String {
    let mut buf = [0u16; 80];
    let flags = if seconds { TIME_FORMAT_FLAGS(0) } else { TIME_NOSECONDS };
    unsafe { GetTimeFormatEx(PCWSTR::null(), flags, Some(t), None, Some(&mut buf)) };
    from_wide(&buf)
}

/// The day the user's region starts weeks with. 0 is Monday.
fn first_weekday(choice: &str) -> i32 {
    match choice {
        "monday" => 0,
        "saturday" => 5,
        "sunday" => 6,
        _ => {
            let mut buf = [0u16; 8];
            unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buf)) };
            from_wide(&buf).parse().unwrap_or(0)
        }
    }
}

impl Calendar {
    pub fn new() -> Self {
        let today = today();
        let options = app::app().scene().config.calendar.clone();
        let first = first_weekday(&options.first_day);
        // Any week will do: this one began on a Monday.
        let monday = dates::day(2024, 1, 1);
        let names = (0..7).map(|i| capital(&written(monday + (first + i) % 7, "ddd")).chars().take(2).collect()).collect();
        Self {
            chosen: Cell::new(today),
            zoom: Cell::new(Zoom::Days),
            at: Cell::new(dates::month(today) as f32),
            goal: Cell::new(dates::month(today)),
            clock: Clock::default(),
            grip: Cell::default(),
            pages: Cell::default(),
            wheel: Cell::default(),
            fade: Cell::new(1.0),
            turning: Glide::default(),
            fading: Glide::default(),
            places: RefCell::new(options.cities.split(',').filter_map(world::find).filter_map(Place::new).take(PLACES).collect()),
            adding: Cell::default(),
            notices: options.notifications.then(Notices::new),
            options,
            first,
            names,
        }
    }

    fn turn(&self, pages: i32) {
        self.go(self.goal.get() + pages);
    }

    fn go(&self, page: i32) {
        // As far as Windows can write dates.
        let per = self.zoom.get().page();
        let page = page.clamp(1601 * 12 / per, (9999 * 12 + 11) / per);
        self.goal.set(page);
        // From far away only the last stretch is seen.
        let at = self.at.get();
        self.at.set(at.clamp(page as f32 - 1.0, page as f32 + 1.0));
        self.clock.wake();
    }

    fn choose(&self, day: Day) {
        self.chosen.set(day);
        if self.zoom.get() == Zoom::Days {
            self.go(dates::month(day));
        }
    }

    fn see(&self, zoom: Zoom, month: i32) {
        self.zoom.set(zoom);
        let page = month.div_euclid(zoom.page());
        self.goal.set(page);
        self.at.set(page as f32);
        self.fade.set(0.0);
        self.clock.wake();
    }

    fn back_to_today(&self) {
        let today = today();
        if self.zoom.get() != Zoom::Days {
            self.see(Zoom::Days, dates::month(today));
        }
        self.choose(today);
    }

    /// The month in the middle of what is seen.
    fn month(&self) -> i32 {
        self.goal.get() * self.zoom.get().page()
    }

    fn save_places(&self) {
        let ids: Vec<&str> = self.places.borrow().iter().map(|p| p.city.id).collect();
        config::set("calendar.cities", ids.join(", ").into());
    }

    // What is seen.

    fn now(&self, p: &mut Pass) {
        let s = p.s();
        let now = unsafe { GetLocalTime() };
        let r = p.row(156.0);
        let side = 148.0 * s;
        let t = p.ui.t;
        if let Some(c) = p.ui.canvas {
            let look = Face::new(t);
            face(c, Some((p.ui.gfx, &p.ui.fonts.strong)), rect(r.left, r.top + 4.0 * s, side, side), &now, &look, true);
        }
        let today = today();
        let left = r.left + side + 20.0 * s;
        let line = |top: f32, height: f32| RectF { left, right: r.right, top: r.top + top * s, bottom: r.top + (top + height) * s };
        let text = |text: &str, font: &Font, at: RectF, color: Color| p.ui.text(text, font, at, color, Align::Left);
        text(&capital(&written(today, "dddd")), &p.ui.fonts.text, line(8.0, 22.0), t.colors.accent);
        text(&dates::parts(today).2.to_string(), &p.ui.fonts.title, line(28.0, 38.0), t.colors.text);
        text(&capital(&written(today, tr("MMMM yyyy", "MMMM 'de' yyyy"))), &p.ui.fonts.strong, line(66.0, 24.0), t.colors.text);
        text(&time(&now, true), &p.ui.fonts.text, line(96.0, 22.0), t.colors.text);
        let (year, _, _) = dates::parts(today);
        let count = today - dates::day(year, 1, 1) + 1;
        let week = dates::week(today, self.first);
        let detail = fill(tr("Week {} · day {}", "Semana {} · día {}"), &[&week.to_string(), &count.to_string()]);
        text(&detail, &p.ui.fonts.small, line(118.0, 22.0), t.colors.text_secondary);
    }

    fn header(&self, p: &mut Pass) {
        let s = p.s();
        let r = p.row(40.0);
        let (month, zoom) = (self.month(), self.zoom.get());
        let title = match zoom {
            Zoom::Days => capital(&written(dates::first_of(month), tr("MMMM yyyy", "MMMM 'de' yyyy"))),
            Zoom::Months => month.div_euclid(12).to_string(),
            Zoom::Years => format!("{} – {}", month.div_euclid(12), month.div_euclid(12) + 11),
        };
        let t = p.ui.t;
        let wide = p.ui.measure(&title, &p.ui.fonts.strong);
        let label = rect(r.left - 8.0 * s, r.top + 5.0 * s, wide + 34.0 * s, 30.0 * s);
        let touch = p.ui.touch(id("calendar title"), label);
        if touch.hover && zoom != Zoom::Years {
            p.ui.fill(label, t.shape.radius, t.colors.hover);
        }
        p.ui.text(&title, &p.ui.fonts.strong, RectF { left: r.left, ..label }, t.colors.text, Align::Left);
        if zoom != Zoom::Years {
            let arrow = RectF { left: r.left + wide + 4.0 * s, right: label.right - 4.0 * s, ..label };
            p.ui.text("\u{E70D}", &p.ui.fonts.small_glyphs, arrow, t.colors.text_secondary, Align::Center);
        }
        if touch.clicked {
            match zoom {
                Zoom::Days => self.see(Zoom::Months, month),
                Zoom::Months => self.see(Zoom::Years, month),
                Zoom::Years => {}
            }
        }
        let button = |i: f32| rect(r.right - (i * 34.0) * s + 6.0 * s, r.top + 5.0 * s, 30.0 * s, 30.0 * s);
        if p.ui.icon_button(id("next page"), '\u{E76C}', button(1.0)) {
            self.turn(1);
        }
        if p.ui.icon_button(id("previous page"), '\u{E76B}', button(2.0)) {
            self.turn(-1);
        }
        let here = dates::month(today()).div_euclid(zoom.page()) == self.goal.get() && zoom == Zoom::Days && self.chosen.get() == today();
        let label = tr("Today", "Hoy");
        let w = p.ui.measure(label, &p.ui.fonts.small) + 22.0 * s;
        let at = rect(button(2.0).left - w - 4.0 * s, r.top + 7.0 * s, w, 26.0 * s);
        if !here {
            let touch = p.ui.touch(id("today"), at);
            p.ui.fill(at, 13.0, if touch.hover { t.colors.selection_hover } else { t.colors.selection });
            p.ui.text(label, &p.ui.fonts.small, at, t.colors.text, Align::Center);
            if touch.clicked {
                self.back_to_today();
            }
        }
    }

    fn grid(&self, p: &mut Pass) {
        let (s, zoom) = (p.s(), self.zoom.get());
        let t = p.ui.t;
        let numbers = self.options.week_numbers && zoom == Zoom::Days;
        let left = p.x + if numbers { 30.0 * s } else { 0.0 };
        let wide = p.x + p.w - left;
        if zoom == Zoom::Days {
            let r = p.row(26.0);
            let each = wide / COLUMNS as f32;
            for (i, name) in self.names.iter().enumerate() {
                p.ui.text(name, &p.ui.fonts.small, rect(left + i as f32 * each, r.top, each, 26.0 * s), t.colors.text_secondary, Align::Center);
            }
        } else {
            p.space(26.0);
        }
        let r = p.row(CELL * ROWS as f32);
        let area = RectF { left, ..r };

        // Dragging turns pages, and a click without moving chooses.
        let touch = p.ui.touch(id("pages"), RectF { left: r.left, ..area });
        let x = p.ui.pointer.0;
        let mut clicked = false;
        match p.ui.event {
            Event::Press if touch.moved => self.grip.set(Some((x, self.at.get(), false))),
            Event::Drag => {
                if let Some((from, page, moved)) = self.grip.get() {
                    let moved = moved || (x - from).abs() > 6.0 * s;
                    if moved {
                        self.at.set((page - (x - from) / p.w).clamp(page - 1.0, page + 1.0));
                    }
                    self.grip.set(Some((from, page, moved)));
                }
            }
            Event::Release => {
                if let Some((from, page, moved)) = self.grip.take() {
                    let pulled = (from - x) / p.w;
                    match moved {
                        true => self.go(page.round() as i32 + if pulled.abs() > 0.18 { pulled.signum() as i32 } else { 0 }),
                        false => clicked = touch.clicked,
                    }
                    self.clock.wake();
                }
            }
            _ => {}
        }

        let at = self.at.get();
        let draw = |pass: &Pass| {
            for page in [at.floor() as i32, at.floor() as i32 + 1] {
                let shift = (page as f32 - at) * (pass.w + 16.0 * s);
                if shift.abs() < pass.w {
                    let page_area = RectF { left: area.left + shift, right: area.right + shift, ..area };
                    match zoom {
                        Zoom::Days => self.days(pass, page, page_area, clicked, numbers.then_some(r.left + shift)),
                        _ => self.blocks(pass, page, page_area, clicked),
                    }
                }
            }
        };
        match p.ui.canvas {
            Some(c) => c.clipped(r, || draw(p)),
            None => draw(p),
        }
    }

    fn days(&self, p: &Pass, month: i32, area: RectF, clicked: bool, weeks: Option<f32>) {
        let (s, t, today) = (p.s(), p.ui.t, today());
        let first = dates::first_of(month);
        let start = first - (dates::weekday(first) - self.first).rem_euclid(7);
        let each = (area.right - area.left) / COLUMNS as f32;
        let dragging = self.grip.get().is_some_and(|g| g.2);
        let fade = self.fade.get();
        for row in 0..ROWS {
            let top = area.top + row as f32 * CELL * s;
            if let Some(x) = weeks {
                let number = dates::week(start + row * 7, self.first).to_string();
                p.ui.text(&number, &p.ui.fonts.small, rect(x, top, 26.0 * s, CELL * s), t.colors.text_disabled.faded(fade), Align::Center);
            }
            for column in 0..COLUMNS {
                let day = start + row * 7 + column;
                let cell = rect(area.left + column as f32 * each, top, each, CELL * s);
                let side = 32.0 * s;
                let mark = rect((cell.left + cell.right - side) / 2.0, top + (CELL * s - side) / 2.0, side, side);
                let hover = !dragging && gfx::contains(&cell, p.ui.pointer.0, p.ui.pointer.1);
                let inside = dates::month(day) == month;
                let weekend = dates::weekday(day) >= 5;
                let mut color = match (inside, weekend) {
                    (false, _) => t.colors.text_disabled,
                    (_, true) => t.colors.text_secondary,
                    _ => t.colors.text,
                };
                if day == today {
                    p.ui.fill(mark, 16.0, t.colors.accent.faded(fade * if inside { 1.0 } else { 0.4 }));
                    color = velora_core::ui::on(t.colors.accent);
                } else if hover {
                    p.ui.fill(mark, 16.0, t.colors.hover);
                }
                if day == self.chosen.get() && day != today && inside {
                    p.ui.fill(mark, 16.0, t.colors.selection.faded(fade));
                    p.ui.stroke(mark, 16.0, t.colors.accent.faded(fade));
                }
                let font = if day == today { &p.ui.fonts.strong } else { &p.ui.fonts.text };
                p.ui.text(&dates::parts(day).2.to_string(), font, cell, color.faded(fade), Align::Center);
                if hover && clicked {
                    self.choose(day);
                }
            }
        }
    }

    /// Months of a year, or years.
    fn blocks(&self, p: &Pass, page: i32, area: RectF, clicked: bool) {
        let (s, t, zoom) = (p.s(), p.ui.t, self.zoom.get());
        let (wide, tall) = ((area.right - area.left) / 3.0, (area.bottom - area.top) / 4.0);
        let dragging = self.grip.get().is_some_and(|g| g.2);
        let fade = self.fade.get();
        let step = zoom.page() / 12;
        let now = dates::month(today()).div_euclid(step);
        for i in 0..12 {
            let block = page * 12 + i;
            let cell = rect(area.left + (i % 3) as f32 * wide, area.top + (i / 3) as f32 * tall, wide, tall);
            let mark = velora_core::ui::inset(cell, 4.0 * s, 6.0 * s);
            let hover = !dragging && gfx::contains(&cell, p.ui.pointer.0, p.ui.pointer.1);
            let mut color = t.colors.text;
            if block == now {
                p.ui.fill(mark, 8.0, t.colors.accent.faded(fade));
                color = velora_core::ui::on(t.colors.accent);
            } else if hover {
                p.ui.fill(mark, 8.0, t.colors.hover);
            }
            let name = if zoom == Zoom::Months { capital(&written(dates::first_of(block), "MMMM")) } else { block.to_string() };
            p.ui.text(&name, &p.ui.fonts.text, cell, color.faded(fade), Align::Center);
            if hover && clicked {
                self.see(if zoom == Zoom::Months { Zoom::Days } else { Zoom::Months }, block * step);
            }
        }
    }

    /// How far the chosen day is.
    fn distance(&self, p: &mut Pass) {
        let (day, today) = (self.chosen.get(), today());
        let text = match day - today {
            0 => tr("Turn pages with the wheel, or drag them", "Pasa las hojas con la rueda, o arrástralas").to_owned(),
            1 => tr("Tomorrow", "Mañana").to_owned(),
            -1 => tr("Yesterday", "Ayer").to_owned(),
            n if n > 0 => fill(plural(n as u64, ("In {} day", "Dentro de {} día"), ("In {} days", "Dentro de {} días")), &[&n.to_string()]),
            n => fill(plural(-n as u64, ("{} day ago", "Hace {} día"), ("{} days ago", "Hace {} días")), &[&(-n).to_string()]),
        };
        let text = if day == today { text } else { {
            let week = fill(tr("week {}", "semana {}"), &[&dates::week(day, self.first).to_string()]);
            format!("{} · {text} · {week}", capital(&written(day, tr("dddd, MMMM d", "dddd d 'de' MMMM"))))
        } };
        p.note(&text);
    }

    fn cities(&self, p: &mut Pass) {
        let s = p.s();
        let r = p.row(34.0);
        let t = p.ui.t;
        p.ui.text(tr("World clock", "Hora mundial"), &p.ui.fonts.strong, r, t.colors.text, Align::Left);
        let button = rect(r.right - 28.0 * s, r.top + 2.0 * s, 30.0 * s, 30.0 * s);
        let glyph = if self.adding.get() { '\u{E711}' } else { '\u{E710}' };
        let full = self.places.borrow().len() >= PLACES;
        if (!full || self.adding.get()) && p.ui.icon_button(id("add city"), glyph, button) {
            self.adding.set(!self.adding.get());
            p.set_text(id("city"), "");
            if self.adding.get() {
                p.focus(id("city"));
            }
        }
        if self.adding.get() {
            self.search(p);
        }
        let here = unsafe { GetLocalTime() };
        let mut gone = None;
        for (i, place) in self.places.borrow().iter().enumerate() {
            let now = place.now();
            let r = p.row(52.0);
            let hover = gfx::contains(&r, p.ui.pointer.0, p.ui.pointer.1);
            if let Some(c) = p.ui.canvas {
                // White by day and black by night, whatever the theme.
                let look = Face::at(&now);
                face(c, None, rect(r.left, r.top + 6.0 * s, 40.0 * s, 40.0 * s), &now, &look, false);
            }
            let text = RectF { left: r.left + 52.0 * s, ..r };
            let (first, second) = (RectF { top: r.top + 6.0 * s, bottom: r.top + 28.0 * s, ..text }, RectF { top: r.top + 27.0 * s, bottom: r.top + 46.0 * s, ..text });
            p.ui.text(place.city.name(), &p.ui.fonts.text, first, t.colors.text, Align::Left);
            p.ui.text(&difference(&here, &now), &p.ui.fonts.small, second, t.colors.text_secondary, Align::Left);
            if hover {
                let at = rect(r.right - 28.0 * s, r.top + 11.0 * s, 30.0 * s, 30.0 * s);
                if p.ui.icon_button(id(("remove city", i)), '\u{E711}', at) {
                    gone = Some(i);
                }
            } else {
                p.ui.text(&time(&now, false), &p.ui.fonts.strong, r, t.colors.text, Align::Right);
            }
        }
        if let Some(i) = gone {
            self.places.borrow_mut().remove(i);
            self.save_places();
        }
        if self.places.borrow().is_empty() && !self.adding.get() {
            p.note(tr("Add a city to see what time it is there.", "Añade una ciudad para ver qué hora es allí."));
        }
    }

    fn search(&self, p: &mut Pass) {
        let key = id("city");
        let entered = p.field(key, tr("City", "Ciudad"), false);
        let text = p.text_of(key);
        let here = |c: &world::City| self.places.borrow().iter().any(|p| p.city.id == c.id);
        let found: Vec<_> = if text.trim().is_empty() { Vec::new() } else { world::search(&text).filter(|c| !here(c)).take(5).collect() };
        let mut chosen = found.first().copied().filter(|_| entered);
        for city in &found {
            let (_, clicked) = p.option(id(("found", city.id)), crate::panel::Sign::Glyph('\u{E909}'), city.name(), "", false);
            if clicked {
                chosen = Some(city);
            }
        }
        if found.is_empty() && !text.trim().is_empty() {
            p.note(tr("No city with that name.", "Ninguna ciudad con ese nombre."));
        }
        if let Some(place) = chosen.and_then(Place::new) {
            self.places.borrow_mut().push(place);
            self.save_places();
            self.adding.set(false);
        }
    }
}

/// Which day it is there, and how many hours away.
fn difference(here: &SYSTEMTIME, there: &SYSTEMTIME) -> String {
    let minutes = |t: &SYSTEMTIME| dates::day(t.wYear as i32, t.wMonth as i32, t.wDay as i32) * 1440 + t.wHour as i32 * 60 + t.wMinute as i32;
    let day = |t: &SYSTEMTIME| minutes(t).div_euclid(1440);
    // The two were read a moment apart.
    let away = ((minutes(there) - minutes(here)) as f32 / 15.0).round() as i32 * 15;
    let when = match day(there) - day(here) {
        0 => tr("Today", "Hoy"),
        1 => tr("Tomorrow", "Mañana"),
        _ => tr("Yesterday", "Ayer"),
    };
    if away == 0 {
        return format!("{when}, {}", tr("same time", "misma hora"));
    }
    let sign = if away > 0 { '+' } else { '−' };
    let (h, m) = (away.abs() / 60, away.abs() % 60);
    if m == 0 { format!("{when}, {sign}{h} h") } else { format!("{when}, {sign}{h}:{m:02} h") }
}

impl Content for Calendar {
    fn draw(&self, p: &mut Pass) {
        self.now(p);
        p.line();
        let top = p.y;
        self.header(p);
        self.grid(p);
        self.distance(p);
        self.pages.set((top, p.y));
        p.line();
        if let Some(notices) = &self.notices {
            notices.draw(p);
            p.line();
        }
        self.cities(p);
        p.space(6.0);
        if p.buttons(id("date and time"), &[(tr("Set date and time…", "Ajustar fecha y hora…"), false)]).is_some() {
            process::open(None, "control.exe", "timedate.cpl");
        }
    }

    fn tick(&self, count: u32) -> bool {
        // The rest moves all the time.
        self.notices.as_ref().is_some_and(|n| n.tick(count))
    }

    fn hurry(&self) {
        if let Some(notices) = &self.notices {
            notices.hurry();
        }
    }

    /// The second hand never stops, and pages slide.
    fn moving(&self) -> bool {
        let elapsed = self.clock.frame();
        if self.grip.get().is_none_or(|g| !g.2) {
            self.at.set(self.turning.go(self.at.get(), self.goal.get() as f32, elapsed, 22.0, 0.001));
        }
        self.fade.set(self.fading.go(self.fade.get(), 1.0, elapsed, 22.0, 0.005));
        true
    }

    fn wheel(&self, turns: f32, at: (f32, f32)) -> bool {
        // Only over the calendar: the rest may need to scroll.
        let (top, bottom) = self.pages.get();
        if !(top..bottom).contains(&at.1) {
            return false;
        }
        let total = self.wheel.get() - turns;
        let pages = total.trunc();
        self.wheel.set(total - pages);
        if pages != 0.0 {
            // A fast wheel must not go through years.
            self.turn(pages.clamp(-3.0, 3.0) as i32);
        }
        true
    }

    fn key(&self, key: VIRTUAL_KEY) -> bool {
        let (day, zoom) = (self.chosen.get(), self.zoom.get());
        match key {
            VK_LEFT if zoom == Zoom::Days => self.choose(day - 1),
            VK_RIGHT if zoom == Zoom::Days => self.choose(day + 1),
            VK_UP if zoom == Zoom::Days => self.choose(day - 7),
            VK_DOWN if zoom == Zoom::Days => self.choose(day + 7),
            VK_LEFT | VK_UP => self.turn(-1),
            VK_RIGHT | VK_DOWN => self.turn(1),
            VK_PRIOR if zoom == Zoom::Days => self.choose(dates::shifted(day, -1)),
            VK_NEXT if zoom == Zoom::Days => self.choose(dates::shifted(day, 1)),
            VK_HOME => self.back_to_today(),
            _ => return false,
        }
        true
    }
}

/// The colours of a clock face.
pub struct Face {
    back: Color,
    edge: Color,
    ink: Color,
    faint: Color,
    second: Color,
}

impl Face {
    pub fn new(theme: &Theme) -> Self {
        let text = theme.colors.text.alpha(1.0);
        Self { back: text.faded(0.06), edge: text.faded(0.14), ink: text, faint: text.faded(0.45), second: theme.colors.accent.alpha(1.0) }
    }

    /// The hour decides: light from six to six.
    fn at(t: &SYSTEMTIME) -> Self {
        let day = (6..18).contains(&t.wHour);
        let (back, ink) = if day { (Color::rgb(250, 250, 250), Color::rgb(20, 20, 20)) } else { (Color::rgb(28, 28, 30), Color::rgb(245, 245, 245)) };
        Self { back, edge: ink.faded(0.18), ink, faint: ink.faded(0.5), second: Color::rgb(0xFF, 0x95, 0x00) }
    }

    /// For the bar: only lines.
    pub fn plain(color: Color) -> Self {
        Self { back: color.faded(0.0), edge: color, ink: color, faint: color.faded(0.0), second: color.faded(0.0) }
    }
}

/// A classic clock. With numbers and marks when there is a font for them.
pub fn face(c: &Canvas, numbers: Option<(&Gfx, &Font)>, r: RectF, t: &SYSTEMTIME, look: &Face, seconds: bool) {
    let radius = (r.right - r.left) / 2.0;
    let (x, y) = (r.left + radius, r.top + radius);
    let point = |turn: f32, far: f32| (x + (turn * TAU).sin() * far * radius, y - (turn * TAU).cos() * far * radius);
    c.fill_round(r, radius, look.back);
    c.stroke_round(r, radius, (radius * 0.022).max(1.0), look.edge);
    if let Some((gfx, font)) = numbers {
        for i in 0..60 {
            let hour = i % 5 == 0;
            let turn = i as f32 / 60.0;
            c.line(point(turn, 0.93), point(turn, if hour { 0.86 } else { 0.90 }), radius * if hour { 0.022 } else { 0.012 }, if hour { look.ink } else { look.faint });
        }
        for hour in 1..=12 {
            let (cx, cy) = point(hour as f32 / 12.0, 0.70);
            let side = radius * 0.4;
            if let Ok(layout) = gfx.layout(&hour.to_string(), font, side, side) {
                c.text(&layout, cx - gfx::measure(&layout).0 / 2.0, cy - side / 2.0, look.ink);
            }
        }
    }
    let second = t.wSecond as f32 + if seconds { t.wMilliseconds as f32 / 1000.0 } else { 0.0 };
    let minute = t.wMinute as f32 + second / 60.0;
    let hour = (t.wHour % 12) as f32 + minute / 60.0;
    let hand = |turn: f32, back: f32, far: f32, thick: f32, color: Color| {
        let (from, to, w) = (point(turn, -back), point(turn, far), (thick * radius).max(1.0));
        c.line(from, to, w, color);
        // Round ends.
        for (x, y) in [from, to] {
            c.fill_round(rect(x - w / 2.0, y - w / 2.0, w, w), w / 2.0, color);
        }
    };
    hand(hour / 12.0, 0.0, 0.50, 0.062, look.ink);
    hand(minute / 60.0, 0.0, 0.80, 0.045, look.ink);
    let dot = |size: f32, color: Color| c.fill_round(rect(x - size, y - size, 2.0 * size, 2.0 * size), size, color);
    if numbers.is_some() || seconds {
        dot(radius * 0.06, look.ink);
        hand(second / 60.0, 0.16, 0.86, 0.016, look.second);
        dot(radius * 0.04, look.second);
        dot(radius * 0.016, look.back.alpha(1.0));
    }
}

/// The time in the bar, as a small clock.
pub fn small_face(c: &Canvas, r: RectF, color: Color) {
    face(c, None, r, &unsafe { GetLocalTime() }, &Face::plain(color), false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_cities_are_told_by_day_and_hours() {
        let at = |d: u16, h: u16, m: u16| SYSTEMTIME { wYear: 2026, wMonth: 12, wDay: d, wHour: h, wMinute: m, ..Default::default() };
        let words = |a, b| difference(&a, &b).split_once(", ").unwrap().1.to_owned();
        assert_eq!(words(at(27, 15, 0), at(27, 22, 0)), "+7 h");
        assert_eq!(words(at(27, 20, 0), at(28, 5, 0)), "+9 h");
        assert_eq!(words(at(27, 15, 0), at(28, 2, 30)), "+11:30 h");
        assert_eq!(words(at(1, 1, 0), at(1, 0, 0)), "−1 h");
        // Read on both sides of a minute.
        assert_eq!(words(at(27, 15, 0), at(27, 16, 59)), "+2 h");
    }
}
