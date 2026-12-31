//! What each page shows. The same code lays out, paints and reacts.

use crate::history::{History, Trail, ceiling};
use crate::processes::{Column, Line, Order};
use crate::sample::{Computer, Sample};
use crate::words::*;
use std::collections::HashMap;
use velora_core::config::MonitorOptions;
use velora_core::gfx::{Bitmap, Font, RectF, bitmap_size, rect};
use velora_core::i18n::{fill, tr};
use velora_core::theme::{Color, MonitorStyle};
use velora_core::ui::{Align, Ui, height, id, inset, on, width};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Page {
    Summary,
    Cpu,
    Gpu,
    Memory,
    Disk,
}

impl Page {
    pub const ALL: [Self; 5] = [Self::Summary, Self::Cpu, Self::Gpu, Self::Memory, Self::Disk];

    pub fn title(self) -> &'static str {
        match self {
            Self::Summary => tr("Summary", "Resumen"),
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            Self::Memory => tr("Memory", "Memoria"),
            Self::Disk => tr("Disk", "Disco"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
            Self::Memory => "memory",
            Self::Disk => "disk",
        }
    }

    pub fn glyph(self) -> char {
        match self {
            Self::Summary => '\u{F246}',
            Self::Cpu => '\u{E950}',
            Self::Gpu => '\u{E7F4}',
            Self::Memory => '\u{E964}',
            Self::Disk => '\u{EDA2}',
        }
    }

    pub fn color(self, m: &MonitorStyle, accent: Color) -> Color {
        match self {
            Self::Summary => accent,
            Self::Cpu => m.cpu,
            Self::Gpu => m.gpu,
            Self::Memory => m.memory,
            Self::Disk => m.disk,
        }
    }

    /// What its list begins ordered by.
    pub fn order(self) -> Order {
        Order::by(match self {
            Self::Summary | Self::Cpu => Column::Cpu,
            Self::Gpu => Column::Gpu,
            Self::Memory => Column::Memory,
            Self::Disk => Column::Disk,
        })
    }

    fn columns(self) -> &'static [Column] {
        match self {
            Self::Gpu => &[Column::Gpu, Column::GpuMemory, Column::Cpu, Column::Memory, Column::Pid],
            _ => &[Column::Cpu, Column::Memory, Column::Gpu, Column::Disk, Column::Pid],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Go(Page),
    Sort(Column),
    All(bool),
    Group(bool),
    Cores(bool),
    /// Shows or hides the processes of an application.
    Open(String),
    Select(String),
    /// Asks a line to close, in the best way there is.
    Close(String),
    Search,
    ClearSearch,
    Network,
}

pub struct Data<'a> {
    pub computer: &'a Computer,
    pub sample: &'a Sample,
    pub history: &'a History,
    pub options: &'a MonitorOptions,
    pub lines: &'a [Line],
    pub order: &'a Order,
    pub selected: Option<&'a str>,
    pub filter: &'a str,
    pub images: &'a HashMap<String, Bitmap>,
    /// Samples the graphs still have to slide.
    pub shift: f32,
    /// One small graph per logical processor.
    pub cores: bool,
}

pub struct Builder<'a, 'b> {
    pub ui: &'a mut Ui<'b>,
    pub d: Data<'a>,
    pub big: &'a Font,
    pub actions: Vec<Action>,
    /// Icons that are missing.
    pub wanted: Vec<String>,
    pub x: f32,
    pub w: f32,
    pub y: f32,
    /// Where the search box of the list goes, for the window to put the caret in.
    pub field: Option<RectF>,
}

const ROW: f32 = 36.0;

/// Up to where a temperature is normal, and from where it is too much.
fn limits(page: Page) -> (f32, f32) {
    match page {
        Page::Disk => (60.0, 70.0),
        Page::Gpu => (75.0, 86.0),
        _ => (75.0, 90.0),
    }
}

impl Builder<'_, '_> {
    fn s(&self) -> f32 {
        self.ui.s
    }

    fn style(&self) -> &MonitorStyle {
        &self.ui.t.monitor
    }

    fn heat(&self, page: Page, celsius: f32) -> Color {
        let (warm, hot) = limits(page);
        if celsius >= hot { self.style().hot } else if celsius >= warm { self.style().warm } else { self.ui.t.colors.text_secondary }
    }

    fn degrees(&self, celsius: f32) -> String {
        degrees(celsius, self.d.options.degrees == "fahrenheit")
    }

    pub fn page(&mut self, page: Page) {
        match page {
            Page::Summary => self.summary(),
            Page::Cpu => self.cpu(),
            Page::Gpu => self.gpu(),
            Page::Memory => self.memory(),
            Page::Disk => self.disk(),
        }
        if page != Page::Summary {
            self.list(page);
        }
        self.y += 24.0 * self.s();
    }

    fn heading(&mut self, title: &str, detail: &str) {
        let s = self.s();
        let r = rect(self.x, self.y + 2.0 * s, self.w, 44.0 * s);
        self.ui.text(title, &self.ui.fonts.title, r, self.ui.t.colors.text, Align::Left);
        let left = self.x + self.ui.measure(title, &self.ui.fonts.title) + 20.0 * s;
        let r = RectF { left, top: r.top + 8.0 * s, ..r };
        self.ui.text(detail, &self.ui.fonts.text, r, self.ui.t.colors.text_secondary, Align::Right);
        self.y += 56.0 * s;
    }

    fn card(&mut self, h: f32) -> RectF {
        let r = rect(self.x, self.y, self.w, h * self.s());
        self.sheet(r, false);
        self.y += h * self.s() + 8.0 * self.s();
        r
    }

    fn sheet(&self, r: RectF, hot: bool) {
        self.ui.fill(r, 8.0, self.ui.t.window.layer);
        if hot {
            self.ui.fill(r, 8.0, self.ui.t.window.item_hover);
        }
        self.ui.stroke(r, 8.0, self.ui.t.colors.stroke);
    }

    /// The trail of a resource, filling a space from edge to edge.
    fn graph(&self, trail: &Trail, r: RectF, most: f32, color: Color, thick: f32) {
        let Some(c) = self.ui.canvas.filter(|_| self.ui.visible(&r)) else { return };
        let s = self.s();
        let room = 1.5 * s;
        let points = trail.points(r.left, r.top + room, width(&r), height(&r) - room, most, self.d.shift);
        c.clipped(r, || c.curve(&points, r.bottom, thick * s, color, color.faded(0.34)));
    }

    /// A graph with its lines, and what its top is worth.
    fn chart(&mut self, r: RectF, trails: &[(&Trail, Color)], most: f32, top: &str) {
        let s = self.s();
        let line = s.floor().max(1.0);
        for i in 1..4 {
            let y = (r.top + height(&r) * i as f32 / 4.0).round();
            self.ui.fill(rect(r.left, y, width(&r), line), 0.0, self.ui.t.colors.stroke.faded(0.7));
        }
        for (trail, color) in trails {
            self.graph(trail, r, most, *color, 1.8);
        }
        let small = &self.ui.fonts.small;
        let label = rect(r.left + 12.0 * s, r.top + 8.0 * s, width(&r) - 24.0 * s, 18.0 * s);
        self.ui.text(top, small, label, self.ui.t.colors.text_disabled, Align::Right);
    }

    fn chip(&self, text: &str, right: f32, middle: f32, color: Color) -> f32 {
        let s = self.s();
        let w = self.ui.measure(text, &self.ui.fonts.small) + 18.0 * s;
        let r = rect(right - w, middle - 12.0 * s, w, 24.0 * s);
        self.ui.fill(r, 12.0, color.faded(0.16));
        self.ui.text(text, &self.ui.fonts.small, r, color, Align::Center);
        r.left
    }

    // The summary.

    fn summary(&mut self) {
        self.heading(Page::Summary.title(), &std::env::var("COMPUTERNAME").unwrap_or_default());
        let (s, m) = (self.s(), self.style().clone());
        let gap = 12.0 * s;
        let columns = if self.w > 700.0 * s { 2 } else { 1 };
        let wide = (self.w - gap * (columns - 1) as f32) / columns as f32;
        let tall = 158.0 * s;
        let (top, x) = (self.y, self.x);
        let place = move |i: usize| rect(x + (i % columns) as f32 * (wide + gap), top + (i / columns) as f32 * (tall + gap), wide, tall);

        let sample = self.d.sample;
        let cpu = format!("{} · {}", self.d.computer.processor.name, gigahertz(sample.speed));
        self.resource(place(0), Page::Cpu, &percent(sample.cpu), &cpu, sample.cpu_temperature.map(|t| t.0), &[(&self.d.history.cpu, m.cpu)], 1.0);
        let mut next = 1;
        for (i, (card, (name, memory))) in sample.cards.iter().zip(&self.d.computer.cards).enumerate() {
            let detail = format!("{} · {} / {}", name.trim_start_matches("NVIDIA ").trim_start_matches("AMD "), bytes(card.memory), bytes(*memory));
            if let Some(trails) = self.d.history.cards.get(i) {
                self.resource(place(next), Page::Gpu, &percent(card.busy), &detail, card.temperature, &[(&trails.busy, m.gpu)], 1.0);
                next += 1;
            }
        }
        let memory = &sample.memory;
        let detail = format!("{} / {}", bytes(memory.used), bytes(memory.total));
        self.resource(place(next), Page::Memory, &percent(memory.used as f32 / memory.total.max(1) as f32), &detail, None, &[(&self.d.history.memory, m.memory)], 1.0);
        next += 1;
        for (i, (disk, about)) in sample.disks.iter().zip(&self.d.computer.disks).enumerate() {
            let detail = format!("{} · {}", about.name, per_second(disk.activity.read + disk.activity.written));
            if let Some(trails) = self.d.history.disks.get(i) {
                self.resource(place(next), Page::Disk, &percent(disk.activity.busy), &detail, disk.temperature, &[(&trails.busy, m.disk)], 1.0);
                next += 1;
            }
        }
        self.network(place(next));
        self.temperatures(place(next + 1));
        let rows = (next + 2).div_ceil(columns);
        self.y = top + rows as f32 * (tall + gap) + 10.0 * s;
        self.hungriest();
    }

    #[allow(clippy::too_many_arguments)]
    fn resource(&mut self, r: RectF, page: Page, value: &str, detail: &str, temperature: Option<f32>, trails: &[(&Trail, Color)], most: f32) {
        let touch = self.ui.touch(id(("card", page, detail.split('·').next())), r);
        self.sheet(r, touch.hover);
        let color = page.color(self.style(), self.ui.t.colors.accent);
        self.face(r, page.glyph(), page.title(), value, detail, color);
        if let Some(t) = temperature {
            self.chip(&self.degrees(t), r.right - 14.0 * self.s(), r.top + 26.0 * self.s(), self.heat(page, t));
        }
        self.low_graph(r, trails, most);
        if touch.clicked {
            self.actions.push(Action::Go(page));
        }
    }

    /// The top of a card: what it is and how much.
    fn face(&self, r: RectF, glyph: char, title: &str, value: &str, detail: &str, color: Color) {
        let s = self.s();
        let colors = &self.ui.t.colors;
        self.ui.glyph(glyph, rect(r.left + 14.0 * s, r.top + 14.0 * s, 24.0 * s, 24.0 * s), color);
        self.ui.text(title, &self.ui.fonts.strong, rect(r.left + 46.0 * s, r.top + 14.0 * s, width(&r) - 140.0 * s, 24.0 * s), colors.text, Align::Left);
        self.ui.text(value, self.big, rect(r.left + 16.0 * s, r.top + 42.0 * s, width(&r) - 32.0 * s, 38.0 * s), colors.text, Align::Left);
        self.ui.text(detail, &self.ui.fonts.small, rect(r.left + 16.0 * s, r.top + 79.0 * s, width(&r) - 32.0 * s, 20.0 * s), colors.text_secondary, Align::Left);
    }

    fn low_graph(&self, r: RectF, trails: &[(&Trail, Color)], most: f32) {
        let s = self.s();
        let area = RectF { left: r.left + s, right: r.right - s, top: r.bottom - 52.0 * s, bottom: r.bottom - 6.0 * s };
        for (trail, color) in trails {
            self.graph(trail, area, most, *color, 1.6);
        }
    }

    fn network(&mut self, r: RectF) {
        let touch = self.ui.touch(id("network"), r);
        self.sheet(r, touch.hover);
        let (down, up) = self.d.sample.network;
        let color = self.style().network;
        self.face(r, '\u{E839}', tr("Network", "Red"), &format!("↓ {}", per_second(down)), &format!("↑ {}", per_second(up)), color);
        let history = self.d.history;
        let most = ceiling(history.received.most().max(history.sent.most()));
        self.low_graph(r, &[(&history.received, color), (&history.sent, color.faded(0.45))], most);
        if touch.clicked {
            self.actions.push(Action::Network);
        }
    }

    fn temperatures(&mut self, r: RectF) {
        let s = self.s();
        let colors = &self.ui.t.colors;
        self.sheet(r, false);
        self.ui.glyph('\u{E9CA}', rect(r.left + 14.0 * s, r.top + 14.0 * s, 24.0 * s, 24.0 * s), self.style().warm);
        self.ui.text(tr("Temperatures", "Temperaturas"), &self.ui.fonts.strong, rect(r.left + 46.0 * s, r.top + 14.0 * s, 300.0 * s, 24.0 * s), colors.text, Align::Left);
        let sample = self.d.sample;
        let mut all = vec![("CPU".to_owned(), Page::Cpu, sample.cpu_temperature.map(|t| t.0))];
        all.extend(sample.cards.iter().map(|c| ("GPU".to_owned(), Page::Gpu, c.temperature)));
        all.extend(sample.disks.iter().zip(&self.d.computer.disks).map(|(d, about)| {
            (about.name.split_whitespace().take(3).collect::<Vec<_>>().join(" "), Page::Disk, d.temperature)
        }));
        let step = (100.0 / all.len().max(1) as f32).min(34.0) * s;
        for (i, (name, page, celsius)) in all.into_iter().enumerate() {
            let y = r.top + 46.0 * s + i as f32 * step;
            let line = rect(r.left + 16.0 * s, y, width(&r) - 32.0 * s, step);
            let (left, right) = (line.left + 110.0 * s, line.right - 64.0 * s);
            self.ui.text(&name, &self.ui.fonts.small, RectF { right: left - 6.0 * s, ..line }, colors.text_secondary, Align::Left);
            let Some(celsius) = celsius else {
                // Said plainly: a dash looks like a fault.
                let why = tr("Windows does not give it", "Windows no la da");
                self.ui.text(why, &self.ui.fonts.small, RectF { left, ..line }, colors.text_disabled, Align::Left);
                continue;
            };
            let heat = self.heat(page, celsius);
            let bar = rect(left, y + step / 2.0 - 3.0 * s, right - left, 6.0 * s);
            self.ui.fill(bar, 3.0, colors.stroke);
            let color = if heat == colors.text_secondary { page.color(self.style(), colors.accent) } else { heat };
            self.ui.fill(RectF { right: bar.left + width(&bar) * (celsius / 100.0).clamp(0.02, 1.0), ..bar }, 3.0, color);
            self.ui.text(&self.degrees(celsius), &self.ui.fonts.text, line, if heat == colors.text_secondary { colors.text } else { heat }, Align::Right);
        }
    }

    /// The applications that use the most, side by side.
    fn hungriest(&mut self) {
        let s = self.s();
        let title = rect(self.x + 2.0 * s, self.y, self.w, 30.0 * s);
        self.ui.text(tr("Using the most", "Lo que más consume"), &self.ui.fonts.strong, title, self.ui.t.colors.text, Align::Left);
        self.y += 36.0 * s;
        let lines = self.d.lines;
        let lists: [(Page, &'static str, Vec<&Line>); 2] = [
            (Page::Cpu, "CPU", top(lines, |l| l.cpu as f64)),
            (Page::Memory, tr("Memory", "Memoria"), top(lines, |l| l.memory as f64)),
        ];
        let gap = 12.0 * s;
        let columns = if self.w > 700.0 * s { 2 } else { 1 };
        let wide = (self.w - gap * (columns - 1) as f32) / columns as f32;
        let tall = (44.0 + 5.0 * 34.0 + 10.0) * s;
        let start = self.y;
        for (i, (page, name, rows)) in lists.into_iter().enumerate() {
            let r = rect(self.x + (i % columns) as f32 * (wide + gap), start + (i / columns) as f32 * (tall + gap), wide, tall);
            self.sheet(r, false);
            let color = page.color(self.style(), self.ui.t.colors.accent);
            self.ui.text(name, &self.ui.fonts.small, rect(r.left + 16.0 * s, r.top + 10.0 * s, 200.0 * s, 26.0 * s), color, Align::Left);
            let most = rows.first().map_or(1.0, |l| if page == Page::Cpu { l.cpu as f64 } else { l.memory as f64 }).max(1e-6);
            for (n, line) in rows.into_iter().enumerate() {
                let row = rect(r.left + 8.0 * s, r.top + (40.0 + 34.0 * n as f32) * s, wide - 16.0 * s, 34.0 * s);
                let touch = self.ui.touch(id(("top", i, &line.key)), row);
                if touch.hover {
                    self.ui.fill(row, 5.0, self.ui.t.window.item_hover);
                }
                let (amount, value) = if page == Page::Cpu { (line.cpu as f64, fine_percent(line.cpu)) } else { (line.memory as f64, bytes(line.memory)) };
                self.icon(&line.path, rect(row.left + 8.0 * s, row.top + 8.0 * s, 18.0 * s, 18.0 * s));
                let name = RectF { left: row.left + 36.0 * s, right: row.left + width(&row) * 0.55, ..row };
                self.ui.text(&line.title, &self.ui.fonts.text, name, self.ui.t.colors.text, Align::Left);
                let bar = rect(name.right + 8.0 * s, row.top + 15.0 * s, row.right - 86.0 * s - name.right - 8.0 * s, 4.0 * s);
                self.ui.fill(bar, 2.0, self.ui.t.colors.stroke);
                self.ui.fill(RectF { right: bar.left + width(&bar) * (amount / most).clamp(0.01, 1.0) as f32, ..bar }, 2.0, color);
                self.ui.text(&value, &self.ui.fonts.small, RectF { right: row.right - 10.0 * s, ..row }, self.ui.t.colors.text_secondary, Align::Right);
                if touch.clicked {
                    self.actions.push(Action::Go(page));
                    self.actions.push(Action::Select(line.key.clone()));
                }
            }
        }
        self.y = start + 2usize.div_ceil(columns) as f32 * (tall + gap);
    }

    // One page per resource.

    /// Small facts, in as many columns as fit.
    fn facts(&mut self, facts: &[(&str, String, Option<Color>)]) {
        let s = self.s();
        let columns = ((self.w / (138.0 * s)) as usize).clamp(2, 6).min(facts.len().max(1));
        let wide = self.w / columns as f32;
        for (i, (name, value, color)) in facts.iter().enumerate() {
            let r = rect(self.x + (i % columns) as f32 * wide, self.y + (i / columns) as f32 * 54.0 * s, wide - 10.0 * s, 48.0 * s);
            self.ui.text(name, &self.ui.fonts.small, rect(r.left + 2.0 * s, r.top, width(&r), 20.0 * s), self.ui.t.colors.text_secondary, Align::Left);
            self.ui.text(value, &self.ui.fonts.strong, rect(r.left + 2.0 * s, r.top + 20.0 * s, width(&r), 24.0 * s), color.unwrap_or(self.ui.t.colors.text), Align::Left);
        }
        self.y += facts.len().div_ceil(columns) as f32 * 54.0 * s + 8.0 * s;
    }

    /// Something worth knowing, in one line or two.
    fn note(&mut self, glyph: char, text: &str, color: Color) {
        let s = self.s();
        let r = self.card(42.0);
        self.ui.glyph(glyph, rect(r.left + 10.0 * s, r.top, 28.0 * s, height(&r)), color);
        self.ui.text(text, &self.ui.fonts.small, RectF { left: r.left + 44.0 * s, right: r.right - 12.0 * s, ..r }, self.ui.t.colors.text, Align::Left);
    }

    fn cpu(&mut self) {
        let (s, color) = (self.s(), self.style().cpu);
        let processor = self.d.computer.processor.clone();
        self.heading("CPU", &processor.name);
        let r = self.card(if self.d.cores { 230.0 } else { 172.0 });
        let inside = inset(r, s, s);
        if self.d.cores && !self.d.history.cores.is_empty() {
            self.cores(inside, color);
        } else {
            self.chart(inside, &[(&self.d.history.cpu, color)], 1.0, "");
        }
        let labels = [(tr("Whole", "Total"), !self.d.cores), (tr("Each core", "Por núcleo"), self.d.cores)];
        if let Some(i) = self.choice("cores", &labels, r.right - 10.0 * s, r.top + 10.0 * s) {
            self.actions.push(Action::Cores(i == 1));
        }
        self.y += 6.0 * s;
        let sample = self.d.sample;
        let temperature = match sample.cpu_temperature {
            Some((t, _)) => (self.degrees(t), Some(self.heat(Page::Cpu, t)).filter(|c| *c != self.ui.t.colors.text_secondary)),
            None => ("—".to_owned(), Some(self.ui.t.colors.text_disabled)),
        };
        let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
        self.facts(&[
            (tr("Use", "Uso"), percent(sample.cpu), None),
            (tr("Speed", "Velocidad"), gigahertz(sample.speed), None),
            (tr("Temperature", "Temperatura"), temperature.0, temperature.1),
            (tr("Processes", "Procesos"), thousands(sample.memory.processes), None),
            (tr("Threads", "Hilos"), thousands(sample.memory.threads), None),
            (tr("Handles", "Identificadores"), thousands(sample.memory.handles), None),
            (tr("Cores", "Núcleos"), format!("{} · {} {}", processor.cores, processor.threads, tr("threads", "hilos")), None),
            (tr("Base speed", "Velocidad base"), gigahertz(processor.base as f32), None),
            (tr("L3 cache", "Caché L3"), bytes(processor.cache[3]), None),
            (tr("On for", "Encendido"), time(up), None),
        ]);
        match sample.cpu_temperature {
            Some((_, source)) if source != crate::sensors::Source::Board => {
                let text = fill(tr("The temperature comes from {}.", "La temperatura viene de {}."), &[source.name()]);
                self.note('\u{E9CA}', &text, color);
            }
            Some(_) => {}
            None => self.note(
                '\u{E946}',
                tr(
                    "Windows does not give the temperature of this processor. With HWiNFO (shared memory) or Core Temp open, it shows here.",
                    "Windows no da la temperatura de este procesador. Con HWiNFO (memoria compartida) o Core Temp abierto, aparece aquí.",
                ),
                self.ui.t.colors.text_secondary,
            ),
        }
    }

    fn cores(&self, r: RectF, color: Color) {
        let s = self.s();
        let all = &self.d.history.cores;
        let columns = (1..=all.len()).find(|c| c * c * 2 >= all.len() * 3).unwrap_or(1).max((width(&r) / (150.0 * s)) as usize).min(all.len());
        let rows = all.len().div_ceil(columns);
        let area = RectF { left: r.left + 10.0 * s, right: r.right - 10.0 * s, top: r.top + 44.0 * s, bottom: r.bottom - 10.0 * s };
        let gap = 6.0 * s;
        let (w, h) = ((width(&area) - gap * (columns - 1) as f32) / columns as f32, (height(&area) - gap * (rows - 1) as f32) / rows as f32);
        for (i, trail) in all.iter().enumerate() {
            let one = rect(area.left + (i % columns) as f32 * (w + gap), area.top + (i / columns) as f32 * (h + gap), w, h);
            self.ui.fill(one, 4.0, color.faded(0.07 + 0.16 * trail.last()));
            self.graph(trail, inset(one, s, s), 1.0, color, 1.2);
            let text = inset(one, 6.0 * s, 2.0 * s);
            if h > 26.0 * s {
                self.ui.text(&percent(trail.last()), &self.ui.fonts.small, RectF { bottom: text.top + 16.0 * s, ..text }, self.ui.t.colors.text_secondary, Align::Right);
            }
        }
    }

    fn gpu(&mut self) {
        let (s, color) = (self.s(), self.style().gpu);
        let (cards, readings) = (self.d.computer.cards.clone(), self.d.sample.cards.clone());
        if cards.is_empty() {
            self.heading("GPU", "");
            return self.note('\u{E946}', tr("There is no graphics card to look at.", "No hay ninguna tarjeta gráfica que mirar."), color);
        }
        for (i, ((name, memory), card)) in cards.iter().zip(&readings).enumerate() {
            self.heading("GPU", name);
            let Some(trails) = self.d.history.cards.get(i) else { continue };
            let r = self.card(160.0);
            self.chart(inset(r, s, s), &[(&trails.busy, color)], 1.0, "100 %");
            // Memory and temperature, side by side.
            let gap = 8.0 * s;
            let half = (self.w - gap) / 2.0;
            let dressed = [
                (tr("Memory", "Memoria"), format!("{} / {}", bytes(card.memory), bytes(*memory)), &trails.memory, 1.0, color),
                (tr("Temperature", "Temperatura"), card.temperature.map_or("—".into(), |t| self.degrees(t)), &trails.temperature, 100.0, self.style().warm),
            ];
            for (n, (title, value, trail, most, color)) in dressed.into_iter().enumerate() {
                let r = rect(self.x + n as f32 * (half + gap), self.y, half, 96.0 * s);
                self.sheet(r, false);
                self.graph(trail, RectF { top: r.top + 40.0 * s, bottom: r.bottom - s, left: r.left + s, right: r.right - s }, most, color, 1.6);
                let line = rect(r.left + 14.0 * s, r.top + 8.0 * s, half - 28.0 * s, 24.0 * s);
                self.ui.text(title, &self.ui.fonts.small, line, self.ui.t.colors.text_secondary, Align::Left);
                self.ui.text(&value, &self.ui.fonts.strong, line, self.ui.t.colors.text, Align::Right);
            }
            self.y += 110.0 * s;
            let hot = card.temperature.map(|t| self.heat(Page::Gpu, t)).filter(|c| *c != self.ui.t.colors.text_secondary);
            let mut facts = vec![(tr("Use", "Uso"), percent(card.busy), None)];
            facts.extend(card.temperature.map(|t| (tr("Temperature", "Temperatura"), self.degrees(t), hot)));
            facts.extend(card.power.map(|(now, most)| (tr("Power", "Consumo"), if most > 0.0 { format!("{now:.0} / {most:.0} W") } else { format!("{now:.0} W") }, None)));
            facts.extend(card.fan.map(|f| (tr("Fan", "Ventilador"), percent(f), None)));
            facts.extend(card.clocks.map(|(core, _)| (tr("Speed", "Velocidad"), format!("{core} MHz"), None)));
            facts.extend(card.clocks.map(|(_, memory)| (tr("Memory speed", "Velocidad de la memoria"), format!("{memory} MHz"), None)));
            facts.push((tr("Shared memory", "Memoria compartida"), bytes(card.shared), None));
            facts.extend(card.engines.iter().filter(|(_, v)| *v >= 0.001).take(4).map(|(name, v)| (engine(name), fine_percent(*v), None)));
            self.facts(&facts);
        }
    }

    fn memory(&mut self) {
        let (s, color) = (self.s(), self.style().memory);
        let m = self.d.sample.memory.clone();
        let modules = self.d.computer.modules.clone();
        self.heading(Page::Memory.title(), &bytes(m.total));
        let r = self.card(160.0);
        self.chart(inset(r, s, s), &[(&self.d.history.memory, color)], 1.0, &bytes(m.total));
        // What it is used for, as parts of the whole.
        let r = self.card(64.0);
        let bar = rect(r.left + 16.0 * s, r.top + 14.0 * s, width(&r) - 32.0 * s, 14.0 * s);
        let total = m.total.max(1) as f32;
        let cached = m.cached.min(m.total - m.used);
        let parts = [
            (tr("In use", "En uso"), m.used - self.d.sample.compressed.min(m.used), color),
            (tr("Compressed", "Comprimida"), self.d.sample.compressed, color.faded(0.65)),
            (tr("Kept in case", "Guardada por si acaso"), cached, color.faded(0.3)),
            (tr("Free", "Libre"), m.total - m.used - cached, self.ui.t.colors.stroke),
        ];
        let (mut left, mut text) = (bar.left, bar.left);
        for (name, amount, color) in parts {
            let wide = width(&bar) * amount as f32 / total;
            self.ui.fill(RectF { left, right: (left + wide - 2.0 * s).max(left), ..bar }, 3.0, color);
            left += wide;
            self.ui.fill(rect(text, r.top + 41.0 * s, 8.0 * s, 8.0 * s), 2.0, color);
            let label = format!("{name} {}", bytes(amount));
            self.ui.text(&label, &self.ui.fonts.small, rect(text + 14.0 * s, r.top + 34.0 * s, 260.0 * s, 22.0 * s), self.ui.t.colors.text_secondary, Align::Left);
            text += self.ui.measure(&label, &self.ui.fonts.small) + 34.0 * s;
        }
        self.y += 4.0 * s;
        let speed = modules.iter().map(|m| m.speed).max().unwrap_or(0);
        let mut facts = vec![
            (tr("In use", "En uso"), bytes(m.used), None),
            (tr("Available", "Disponible"), bytes(m.total - m.used), None),
            (tr("Committed", "Confirmada"), format!("{} / {}", bytes(m.committed), bytes(m.limit)), None),
            (tr("Kept by the system", "Del sistema"), bytes(m.paged + m.fixed), None),
        ];
        if speed > 0 {
            facts.push((tr("Speed", "Velocidad"), format!("{speed} MHz"), None));
            facts.push((tr("Slots used", "Ranuras usadas"), format!("{} / {}", modules.len(), self.d.computer.slots), None));
        }
        self.facts(&facts);
        // Sold as faster than they run: a very common oversight.
        let rated = modules.iter().filter_map(|m| rated_speed(&m.part)).min();
        if let Some(rated) = rated.filter(|r| speed > 0 && *r > speed + 100) {
            let text = tr(
                "Your modules are made for {} MHz and run at {}. It is turned on in the BIOS, as XMP or DOCP.",
                "Tus módulos son de {} MHz y van a {}. Se activa en la BIOS, con el nombre de XMP o DOCP.",
            );
            let text = fill(text, &[&rated.to_string(), &speed.to_string()]);
            self.note('\u{E946}', &text, self.style().warm);
        }
        // Two by two.
        let gap = 8.0 * s;
        let half = (self.w - gap) / 2.0;
        let (top, tall) = (self.y, 38.0 * s);
        for (i, module) in modules.iter().enumerate() {
            let r = rect(self.x + (i % 2) as f32 * (half + gap), top + (i / 2) as f32 * (tall + gap), half, tall);
            self.sheet(r, false);
            let line = inset(r, 16.0 * s, 0.0);
            self.ui.text(&format!("{} {}", module.maker, module.part), &self.ui.fonts.text, line, self.ui.t.colors.text, Align::Left);
            self.ui.text(&format!("{} · {}", module.slot, bytes(module.size)), &self.ui.fonts.small, line, self.ui.t.colors.text_secondary, Align::Right);
        }
        self.y = top + modules.len().div_ceil(2) as f32 * (tall + gap);
    }

    fn disk(&mut self) {
        let (s, color) = (self.s(), self.style().disk);
        let (disks, readings) = (self.d.computer.disks.clone(), self.d.sample.disks.clone());
        for (i, (about, disk)) in disks.iter().zip(&readings).enumerate() {
            self.heading(if disks.len() == 1 { Page::Disk.title() } else { "" }, &about.name);
            let Some(trails) = self.d.history.disks.get(i) else { continue };
            let gap = 8.0 * s;
            let half = (self.w - gap) / 2.0;
            let most = ceiling(trails.read.most().max(trails.written.most()));
            for (n, (title, trails, most, top)) in [
                (tr("Activity", "Actividad"), vec![(&trails.busy, color)], 1.0, "100 %".to_owned()),
                (tr("Read and written", "Lectura y escritura"), vec![(&trails.read, color), (&trails.written, color.faded(0.5))], most, per_second(most as f64)),
            ]
            .into_iter()
            .enumerate()
            {
                let r = rect(self.x + n as f32 * (half + gap), self.y, half, 180.0 * s);
                self.sheet(r, false);
                self.chart(RectF { top: r.top + 34.0 * s, bottom: r.bottom - s, left: r.left + s, right: r.right - s }, &trails, most, &top);
                self.ui.text(title, &self.ui.fonts.small, rect(r.left + 14.0 * s, r.top + 6.0 * s, half, 24.0 * s), self.ui.t.colors.text_secondary, Align::Left);
            }
            self.y += 194.0 * s;
            let hot = disk.temperature.map(|t| self.heat(Page::Disk, t)).filter(|c| *c != self.ui.t.colors.text_secondary);
            let kind = [about.bus, if about.solid { "SSD" } else { "HDD" }].join(" ");
            let mut facts = vec![(tr("Activity", "Actividad"), percent(disk.activity.busy), None)];
            facts.extend(disk.temperature.map(|t| (tr("Temperature", "Temperatura"), self.degrees(t), hot)));
            facts.push((tr("Reading", "Lectura"), per_second(disk.activity.read), None));
            facts.push((tr("Writing", "Escritura"), per_second(disk.activity.written), None));
            facts.push((tr("Kind", "Tipo"), kind.trim().to_owned(), None));
            facts.push((tr("Size", "Tamaño"), bytes(about.size), None));
            self.facts(&facts);
            for volume in &disk.volumes {
                let r = self.card(58.0);
                let used = volume.total.saturating_sub(volume.free);
                let part = used as f32 / volume.total.max(1) as f32;
                let name = if volume.label.is_empty() { volume.letter.clone() } else { format!("{} ({})", volume.label, volume.letter) };
                let line = rect(r.left + 16.0 * s, r.top + 7.0 * s, width(&r) - 32.0 * s, 24.0 * s);
                self.ui.text(&name, &self.ui.fonts.text, line, self.ui.t.colors.text, Align::Left);
                let free = fill(tr("{} free of {}", "{} libres de {}"), &[&bytes(volume.free), &bytes(volume.total)]);
                self.ui.text(&free, &self.ui.fonts.small, line, self.ui.t.colors.text_secondary, Align::Right);
                let bar = rect(line.left, r.top + 38.0 * s, width(&line), 6.0 * s);
                self.ui.fill(bar, 3.0, self.ui.t.colors.stroke);
                self.ui.fill(RectF { right: bar.left + width(&bar) * part.clamp(0.005, 1.0), ..bar }, 3.0, if part > 0.92 { self.style().hot } else { color });
            }
        }
    }

    /// A few options side by side. Returns the one clicked.
    fn choice(&self, name: &str, labels: &[(&str, bool)], right: f32, top: f32) -> Option<usize> {
        let s = self.s();
        let wide: Vec<f32> = labels.iter().map(|(l, _)| self.ui.measure(l, &self.ui.fonts.small) + 24.0 * s).collect();
        let whole = rect(right - wide.iter().sum::<f32>() - 4.0 * s, top, wide.iter().sum::<f32>() + 4.0 * s, 30.0 * s);
        self.ui.fill(whole, 6.0, self.ui.t.window.control);
        self.ui.stroke(whole, 6.0, self.ui.t.colors.stroke);
        let (mut left, mut clicked) = (whole.left + 2.0 * s, None);
        for (i, ((label, chosen), w)) in labels.iter().zip(wide).enumerate() {
            let r = rect(left, whole.top + 2.0 * s, w, 26.0 * s);
            let touch = self.ui.touch(id((name, i)), r);
            let color = if *chosen {
                self.ui.fill(r, 4.0, self.ui.t.colors.accent);
                on(self.ui.t.colors.accent)
            } else {
                if touch.hover {
                    self.ui.fill(r, 4.0, self.ui.t.window.item_hover);
                }
                self.ui.t.colors.text
            };
            self.ui.text(label, &self.ui.fonts.small, r, color, Align::Center);
            if touch.clicked && !chosen {
                clicked = Some(i);
            }
            left += w;
        }
        clicked
    }

    // Processes.

    fn icon(&mut self, path: &str, r: RectF) {
        if path.is_empty() || !self.ui.visible(&r) {
            return;
        }
        match (self.d.images.get(path), self.ui.canvas) {
            (Some(bitmap), Some(c)) => {
                let (w, h) = bitmap_size(bitmap);
                let fit = (width(&r) / w.max(h)).min(1.0);
                c.image(bitmap, rect(r.left.round(), r.top.round(), (w * fit).round(), (h * fit).round()), 1.0);
            }
            (None, _) => self.wanted.push(path.to_owned()),
            _ => {}
        }
    }

    fn list(&mut self, page: Page) {
        let s = self.s();
        self.y += 10.0 * s;
        let title = rect(self.x + 2.0 * s, self.y, self.w, 32.0 * s);
        let count: usize = self.d.lines.iter().filter(|l| !l.inner).map(|l| l.pids.len()).sum();
        self.ui.text(tr("Processes", "Procesos"), &self.ui.fonts.strong, title, self.ui.t.colors.text, Align::Left);
        let after = title.left + self.ui.measure(tr("Processes", "Procesos"), &self.ui.fonts.strong) + 10.0 * s;
        self.ui.text(&count.to_string(), &self.ui.fonts.small, RectF { left: after, ..title }, self.ui.t.colors.text_secondary, Align::Left);
        self.y += 40.0 * s;

        // Who to show, and which.
        let right = self.x + self.w;
        let mine = [(tr("Mine", "Míos"), !self.d.options.all), (tr("All", "Todos"), self.d.options.all)];
        if let Some(i) = self.choice("all", &mine, right, self.y) {
            self.actions.push(Action::All(i == 1));
        }
        let used = mine.iter().map(|(l, _)| self.ui.measure(l, &self.ui.fonts.small) + 24.0 * s).sum::<f32>() + 4.0 * s;
        let group = tr("Group by application", "Agrupar por aplicación");
        let label = self.ui.measure(group, &self.ui.fonts.small);
        let switch = right - used - 18.0 * s;
        if let Some(on) = self.ui.switch(id("group"), self.d.options.group, switch, self.y + 15.0 * s) {
            self.actions.push(Action::Group(on));
        }
        let text = rect(switch - 50.0 * s - label, self.y, label, 30.0 * s);
        self.ui.text(group, &self.ui.fonts.small, text, self.ui.t.colors.text_secondary, Align::Left);
        let field = rect(self.x, self.y, (text.left - 16.0 * s - self.x).clamp(120.0 * s, 320.0 * s), 30.0 * s);
        let touch = self.ui.touch(id("filter"), field);
        self.ui.control(field, touch);
        let glass = RectF { left: field.right - 30.0 * s, ..field };
        if self.d.filter.is_empty() {
            self.ui.text("\u{E721}", &self.ui.fonts.small_glyphs, glass, self.ui.t.colors.text_secondary, Align::Center);
        } else if self.ui.icon_button(id("clear"), '\u{E711}', inset(glass, 2.0 * s, 2.0 * s)) {
            self.actions.push(Action::ClearSearch);
        }
        if touch.clicked {
            self.actions.push(Action::Search);
        }
        self.field = Some(RectF { left: field.left + 10.0 * s, right: field.right - 32.0 * s, ..field });
        self.y += 42.0 * s;

        // Columns that do not fit are left out, from the last one.
        let widths = |c: Column| match c {
            Column::Pid => 70.0,
            Column::Memory | Column::GpuMemory => 92.0,
            Column::Disk => 96.0,
            _ => 78.0,
        } * s;
        let mut columns = page.columns().to_vec();
        while columns.len() > 2 && self.w - columns.iter().map(|c| widths(*c)).sum::<f32>() < 240.0 * s {
            columns.pop();
        }
        let top = self.y;
        let (rows, header) = (self.d.lines.len(), 36.0 * s);
        let whole = rect(self.x, top, self.w, header + rows.max(1) as f32 * ROW * s + 6.0 * s);
        self.sheet(whole, false);

        let selected = self.d.selected.map(str::to_owned);
        let ends = 34.0 * s;
        let lines = self.d.lines;
        let clip = self.ui.clip;
        // Rows do not react under the titles, which stay in sight.
        let stuck = top.max(clip.top).min(whole.bottom - header);
        self.ui.clip.top = clip.top.max(stuck + header);
        for (i, line) in lines.iter().enumerate() {
            let r = rect(self.x + 4.0 * s, top + header + i as f32 * ROW * s, self.w - 8.0 * s, ROW * s);
            if r.bottom < self.ui.clip.top || r.top > clip.bottom {
                continue;
            }
            self.row(r, line, &columns, &widths, ends, selected.as_deref() == Some(line.key.as_str()));
        }
        if rows == 0 {
            let none = rect(self.x, top + header, self.w, ROW * s);
            self.ui.text(tr("Nothing matches.", "Nada coincide."), &self.ui.fonts.text, none, self.ui.t.colors.text_secondary, Align::Center);
        }
        self.ui.clip = clip;
        self.titles(rect(self.x, stuck, self.w, header), &columns, &widths, ends, stuck > top);
        self.y = whole.bottom;
    }

    fn titles(&mut self, r: RectF, columns: &[Column], widths: &impl Fn(Column) -> f32, ends: f32, floating: bool) {
        let s = self.s();
        if floating {
            // Over the rows that pass below.
            self.ui.fill(r, 0.0, self.ui.t.window.body);
            self.ui.fill(r, 0.0, self.ui.t.window.layer);
        }
        self.ui.fill(rect(r.left, r.bottom - s.floor().max(1.0), width(&r), s.floor().max(1.0)), 0.0, self.ui.t.colors.stroke);
        let mut right = r.right - ends;
        let mut places = Vec::new();
        for column in columns.iter().rev() {
            places.push((*column, RectF { left: right - widths(*column), right, ..r }));
            right -= widths(*column);
        }
        places.push((Column::Name, RectF { left: r.left + 6.0 * s, right, ..r }));
        for (column, place) in places {
            let touch = self.ui.touch(id(("title", column)), place);
            if touch.hover {
                self.ui.fill(inset(place, 2.0 * s, 4.0 * s), 4.0, self.ui.t.window.item_hover);
            }
            let name = match column {
                Column::Name => tr("Name", "Nombre"),
                Column::Cpu => "CPU",
                Column::Memory => tr("Memory", "Memoria"),
                Column::Gpu => "GPU",
                Column::GpuMemory => tr("GPU memory", "Mem. GPU"),
                Column::Disk => tr("Disk", "Disco"),
                Column::Pid => "PID",
            };
            let chosen = self.d.order.column == column;
            let arrow = if !chosen { "" } else if self.d.order.descending { " ↓" } else { " ↑" };
            let color = if chosen { self.ui.t.colors.text } else { self.ui.t.colors.text_secondary };
            let text = inset(place, 10.0 * s, 0.0);
            let align = if column == Column::Name { Align::Left } else { Align::Right };
            self.ui.text(&format!("{name}{arrow}"), &self.ui.fonts.small, text, color, align);
            if touch.clicked {
                self.actions.push(Action::Sort(column));
            }
        }
    }

    fn row(&mut self, r: RectF, line: &Line, columns: &[Column], widths: &impl Fn(Column) -> f32, ends: f32, selected: bool) {
        let s = self.s();
        let colors = self.ui.t.colors.clone();
        let touch = self.ui.touch(id(("row", &line.key)), r);
        let back = inset(r, 0.0, s);
        if selected {
            self.ui.fill(back, 5.0, colors.selection);
        } else if touch.hover {
            self.ui.fill(back, 5.0, self.ui.t.window.item_hover);
        }
        // An application opens to show its processes.
        let indent = if line.inner { 30.0 * s } else { 0.0 };
        let arrow = rect(r.left + 2.0 * s + indent, r.top + 6.0 * s, 24.0 * s, 24.0 * s);
        let mut on_arrow = false;
        if line.pids.len() > 1 {
            let touch = self.ui.touch(id(("arrow", &line.key)), arrow);
            on_arrow = touch.hover;
            let glyph = if line.open { "\u{E70D}" } else { "\u{E76C}" };
            self.ui.text(glyph, &self.ui.fonts.small_glyphs, arrow, if touch.hover { colors.text } else { colors.text_secondary }, Align::Center);
            if touch.clicked {
                self.actions.push(Action::Open(line.key.clone()));
            }
        }
        let icon = rect(arrow.right + 4.0 * s, r.top + 8.0 * s, 20.0 * s, 20.0 * s);
        self.icon(&line.path, icon);
        let mut right = r.right + 4.0 * s - ends;
        let accent = |c: Column| match c {
            Column::Cpu => self.style().cpu,
            Column::Memory => self.style().memory,
            Column::Gpu | Column::GpuMemory => self.style().gpu,
            _ => self.style().disk,
        };
        let memory = self.d.sample.memory.total.max(1) as f32;
        for column in columns.iter().rev() {
            let cell = RectF { left: right - widths(*column), right, ..r };
            right = cell.left;
            // The more it uses, the more colour.
            let (text, strength) = match column {
                Column::Cpu => (fine_percent(line.cpu), (line.cpu * 5.0).min(1.0)),
                Column::Memory => (bytes(line.memory), (line.memory as f32 / memory * 8.0).min(1.0)),
                Column::Gpu => (fine_percent(line.gpu), (line.gpu * 3.0).min(1.0)),
                Column::GpuMemory => (bytes(line.gpu_memory), (line.gpu_memory as f32 / 4e9).min(1.0)),
                Column::Disk => (if line.disk < 1.0 { "0".into() } else { per_second(line.disk) }, (line.disk as f32 / 3e7).min(1.0)),
                _ => (if line.pids.len() > 1 { String::new() } else { line.pids[0].to_string() }, 0.0),
            };
            if strength > 0.02 {
                self.ui.fill(inset(cell, 3.0 * s, 4.0 * s), 4.0, accent(*column).faded(0.05 + 0.33 * strength.sqrt()));
            }
            let nothing = matches!(text.as_str(), "0 %" | "0" | "0 B");
            self.ui.text(&text, &self.ui.fonts.small, inset(cell, 10.0 * s, 0.0), if nothing { colors.text_disabled } else { colors.text }, Align::Right);
        }
        let name = RectF { left: icon.right + 10.0 * s, right: right - 6.0 * s, ..r };
        let title = if line.pids.len() > 1 { format!("{}  ({})", line.title, line.pids.len()) } else { line.title.clone() };
        self.ui.text(&title, &self.ui.fonts.text, name, colors.text, Align::Left);
        let used = self.ui.measure(&title, &self.ui.fonts.text) + 12.0 * s;
        let differs = !line.detail.is_empty() && line.detail.trim_end_matches(".exe").to_lowercase() != line.title.to_lowercase();
        if differs && used + 60.0 * s < width(&name) {
            self.ui.text(&line.detail, &self.ui.fonts.small, RectF { left: name.left + used, ..name }, colors.text_disabled, Align::Left);
        }
        let mut on_close = false;
        if (touch.hover || selected) && !line.critical {
            let close = rect(r.right - 30.0 * s, r.top + 6.0 * s, 24.0 * s, 24.0 * s);
            let touch = self.ui.touch(id(("close", &line.key)), close);
            on_close = touch.hover;
            if touch.hover {
                self.ui.fill(close, 4.0, self.style().hot.faded(0.85));
            }
            let color = if touch.hover { on(self.style().hot) } else { colors.text_secondary };
            self.ui.text("\u{E711}", &self.ui.fonts.small_glyphs, close, color, Align::Center);
            if touch.clicked {
                self.actions.push(Action::Close(line.key.clone()));
            }
        }
        if touch.clicked && !on_close && !on_arrow {
            self.actions.push(Action::Select(line.key.clone()));
        }
    }
}

fn engine(name: &str) -> &str {
    match name {
        "VideoDecode" => tr("Playing video", "Ver vídeo"),
        "VideoEncode" => tr("Recording video", "Grabar vídeo"),
        "Copy" => tr("Copying", "Copias"),
        "Compute_0" | "Compute_1" | "Compute" | "Cuda" => tr("Computing", "Cálculo"),
        name => name,
    }
}

/// The five greatest, leaving out the insides of applications.
fn top(lines: &[Line], amount: impl Fn(&Line) -> f64) -> Vec<&Line> {
    let mut all: Vec<&Line> = lines.iter().filter(|l| !l.inner).collect();
    all.sort_by(|a, b| amount(b).total_cmp(&amount(a)));
    all.truncate(5);
    all
}
