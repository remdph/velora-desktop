//! What is around the pages: the bar above, the tools to write, the pages at the side and the panel of details. And what
//! is painted over the pages while they are worked on.

use crate::geometry::{Affine, Point, grown, inside, size};
use crate::marks::{Form, Mark, PALETTE, PENS, SHAPES, Side as Align, Tint, color, paint_all};
use crate::orders::{Order, Side, Tool};
use crate::pdf::Change;
use crate::sheet::Page;
use crate::skin::Skin;
use crate::text;
use crate::tone::{self, SLIDERS, Tone};
use crate::view::Mode;
use crate::window::{MARKUP, Panel, Press, Window, aligned, counted};
use std::rc::Rc;
use velora_core::field::Look;
use velora_core::flyout::Flyout;
use velora_core::frame;
use velora_core::gfx::{self, Canvas, RectF, TextLayout, contains, rect};
use velora_core::i18n::{fill, tr};
use velora_core::theme::Color;
use velora_core::ui::{Align as Lean, Event, Ui, height, id, inset, on, width};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::core::Result;

/// Something small that opens below a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pop {
    Line,
    Fill,
    Width,
    Letters,
    Pens,
    Signs,
    Shapes,
}

/// What the user asked for with the mouse. Carried out once the pass is over.
#[derive(Clone, Debug)]
pub enum Action {
    Run(Order),
    Pop(Pop, RectF),
    ClosePop,
    SideMenu(RectF),
    MoreMenu(RectF),
    FontMenu(RectF),
    Search,
    ClearSearch,
    Line(Option<Tint>),
    Fill(Option<Tint>),
    Ink(Tint),
    Pen(Tint),
    Width(f32),
    Dashed(bool),
    LetterSize(f32),
    Bold,
    Italic,
    Underlined,
    Align(Align),
    ForgetSign(usize),
    NewSign,
    Outline(usize),
    Found(usize),
    Note(usize, usize, bool),
    Page(usize),
    ForgetBookmark(usize),
    Tone(usize, f32),
    Levels(f32, f32),
    AutoLevels,
    ResetTone,
    NoteTint(Tint),
    Play,
    Card(crate::cards::Press),
}

const ROW: f32 = 34.0;

/// Room of a title over a list.
const HEAD: f32 = 40.0;

impl Window {
    // Laying it out.

    pub fn bars(&self, mut ui: Ui) -> Vec<Action> {
        let mut out = Vec::new();
        let real = ui.pointer;
        let event = ui.event;
        // What is on top gets the mouse, and what is below does not notice it.
        let covered = self.card.borrow().is_some();
        let pop = self.pop.get().filter(|_| !covered).map(|(p, at)| (p, self.pop_area(p, at, ui.s)));
        let over_pop = pop.is_some_and(|(_, r)| contains(&r, real.0, real.1));
        if covered || over_pop {
            ui.pointer = (-1.0, -1.0);
            if ui.active.get().is_some() && event == Event::Drag {
                ui.event = Event::None;
            }
        }
        self.spots.borrow_mut().clear();
        let areas = self.areas();
        if self.is_empty() {
            self.welcome(&ui, &mut out);
        }
        if let Some(r) = areas.side {
            self.side_bar(&mut ui, r, &mut out);
        }
        if self.side.get() == Side::Sheet && !self.is_full() && !self.is_empty() {
            self.contact_sheet(&mut ui, areas.stage);
        }
        if let Some(r) = areas.panel {
            self.panel_bar(&ui, r, &mut out);
        }
        if let Some(r) = areas.markup {
            self.markup_bar(&ui, r, &mut out);
        }
        if !self.is_empty() && !self.is_full() && self.side.get() != Side::Sheet {
            self.over_stage(&ui, areas.stage, &mut out);
        }
        self.title_bar(&ui, areas.title, &mut out);
        ui.pointer = real;
        ui.event = event;
        if let Some((kind, r)) = pop {
            if event == Event::Press && !over_pop {
                // The button that opened it closes it too.
                out.retain(|a| !matches!(a, Action::Pop(..)));
                out.insert(0, Action::ClosePop);
            }
            self.pop_card(&ui, kind, r, &mut out);
        }
        if covered {
            self.paint_card(&ui, &mut out);
        } else {
            self.paint_hint(&ui);
        }
        out
    }

    /// Whether something of the bar above is under a point.
    pub fn is_button(&self, p: Point) -> bool {
        self.spots.borrow().iter().any(|r| contains(r, p.0, p.1)) || self.pop.get().is_some()
    }

    /// Says what a button is for, once the pointer rests on it.
    fn tell(&self, ui: &Ui, r: RectF, text: &str) {
        if ui.canvas.is_none() || !contains(&r, ui.pointer.0, ui.pointer.1) || text.is_empty() {
            return;
        }
        let same = self.hint.borrow().as_ref().is_some_and(|(t, _)| t == text);
        if !same {
            self.hint.replace(Some((text.to_owned(), r)));
            self.hint_since.set(Some(std::time::Instant::now()));
            self.hint_soon();
        }
    }

    fn paint_hint(&self, ui: &Ui) {
        let (Some(c), s) = (ui.canvas, ui.s) else { return };
        let Some((text, r)) = self.hint.borrow().clone() else { return };
        if !contains(&r, ui.pointer.0, ui.pointer.1) {
            self.hint.replace(None);
            return;
        }
        if self.hint_since.get().is_none_or(|t| t.elapsed().as_millis() < 500) || self.pop.get().is_some() {
            return;
        }
        let w = ui.measure(&text, &ui.fonts.small) + 20.0 * s;
        let x = ((r.left + r.right - w) / 2.0).clamp(6.0 * s, (ui.clip.right - w - 6.0 * s).max(6.0 * s));
        let area = rect(x.round(), (r.bottom + 6.0 * s).round(), w, 28.0 * s);
        self.card_back(c, ui, area, 5.0);
        ui.text(&text, &ui.fonts.small, inset(area, 10.0 * s, 0.0), ui.t.colors.text, Lean::Left);
    }

    /// A surface over everything else.
    pub fn card_back(&self, c: &Canvas, ui: &Ui, r: RectF, radius: f32) {
        let s = ui.s;
        for (by, a) in [(10.0, 8u8), (6.0, 12), (3.0, 18), (1.0, 26)] {
            let by = by * s;
            c.fill_round(RectF { left: r.left - by, top: r.top - by / 2.0, right: r.right + by, bottom: r.bottom + by * 1.4 }, radius * s + by, Color::rgba(0, 0, 0, a));
        }
        let back = if ui.t.dark { Color::rgb(0x2C, 0x2C, 0x2E) } else { Color::rgb(0xFB, 0xFB, 0xFC) };
        c.fill_round(r, radius * s, back);
        c.stroke_round(r, radius * s, s.floor().max(1.0), ui.t.colors.stroke);
    }

    /// A button with a symbol. Returns whether it was clicked.
    fn button(&self, ui: &Ui, order: Order, r: RectF, on_now: bool) -> bool {
        let can = self.can(order);
        self.symbol(ui, id(("order", format!("{order:?}"))), order.glyph(), r, on_now, can, &hint_of(order)) && can
    }

    #[allow(clippy::too_many_arguments)]
    fn symbol(&self, ui: &Ui, key: u64, glyph: char, r: RectF, on_now: bool, can: bool, hint: &str) -> bool {
        let touch = ui.touch(key, r);
        if on_now {
            ui.fill(r, ui.t.shape.radius, ui.t.colors.accent.faded(if touch.hover { 0.34 } else { 0.26 }));
        } else if touch.hover && can {
            ui.fill(r, ui.t.shape.radius, ui.t.window.item_hover);
        }
        ui.glyph(glyph, r, if can { ui.t.colors.text } else { ui.t.colors.text_disabled });
        self.tell(ui, r, hint);
        touch.clicked
    }

    /// The small arrow beside a button, that opens something.
    fn arrow(&self, ui: &Ui, key: &str, r: RectF, hint: &str) -> bool {
        let touch = ui.touch(id(("arrow", key)), r);
        if touch.hover {
            ui.fill(r, ui.t.shape.radius, ui.t.window.item_hover);
        }
        ui.text("\u{E70D}", &ui.fonts.small_glyphs, r, ui.t.colors.text_secondary, Lean::Center);
        self.tell(ui, r, hint);
        touch.clicked
    }

    fn spot(&self, r: RectF) -> RectF {
        self.spots.borrow_mut().push(r);
        r
    }

    fn title_bar(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) {
        let (s, colors) = (ui.s, &ui.t.colors);
        if r.bottom <= 0.0 {
            return;
        }
        if let (Some(c), true) = (ui.canvas, self.is_full()) {
            c.fill(r, if ui.t.dark { Color::rgba(0x20, 0x20, 0x22, 240) } else { Color::rgba(0xF6, 0xF6, 0xF8, 240) });
        }
        let (side, y) = (36.0 * s, r.top + (r.bottom - r.top - 36.0 * s) / 2.0);
        let empty = self.is_empty();
        let mut left = r.left + 10.0 * s;
        if !empty {
            let b = self.spot(rect(left, y, side, side));
            if self.symbol(ui, id("side"), '\u{E8A0}', b, self.side.get() != Side::Hidden, true, Order::ToggleSide.name()) {
                out.push(Action::Run(Order::ToggleSide));
            }
            let a = self.spot(rect(b.right, y, 20.0 * s, side));
            if self.arrow(ui, "side", a, tr("What the side bar shows", "Qué muestra la barra lateral")) {
                out.push(Action::SideMenu(RectF { left: b.left, ..a }));
            }
            left = a.right + 10.0 * s;
        }
        let mut right = r.right - if self.is_full() { 12.0 * s } else { (frame::BUTTONS + 8.0) * s };
        if self.is_full() {
            let b = self.spot(rect(right - side, y, side, side));
            if self.button(ui, Order::FullScreen, b, true) {
                out.push(Action::Run(Order::FullScreen));
            }
            right = b.left - 6.0 * s;
        }
        if !empty {
            // What fits, from the least to the most needed.
            let room = right - left;
            if room > 620.0 * s || self.searching.get() {
                let field = self.spot(rect(right - 200.0 * s, y + 2.0 * s, 200.0 * s, 32.0 * s));
                self.search_box(ui, field, out);
                right = field.left - 10.0 * s;
            } else {
                let b = self.spot(rect(right - side, y, side, side));
                if self.button(ui, Order::Find, b, false) {
                    out.push(Action::Run(Order::Find));
                }
                right = b.left - 2.0 * s;
            }
            let b = self.spot(rect(right - side, y, side, side));
            if self.symbol(ui, id("more"), '\u{E712}', b, false, true, tr("More", "Más")) {
                out.push(Action::MoreMenu(b));
            }
            right = b.left - 2.0 * s;
            let place = |right: &mut f32, w: f32| {
                *right -= w;
                self.spot(rect(*right, y, w, side))
            };
            let b = place(&mut right, side);
            if self.button(ui, Order::Markup, b, self.markup.get()) {
                out.push(Action::Run(Order::Markup));
            }
            if room > 420.0 * s {
                let b = place(&mut right, side);
                if self.button(ui, Order::RotateRight, b, false) {
                    out.push(Action::Run(if velora_core::win::key_down(0x12) { Order::RotateLeft } else { Order::RotateRight }));
                }
                let a = place(&mut right, 18.0 * s);
                if self.arrow(ui, "pens", a, tr("Colour of the highlighter", "Color del resaltador")) {
                    out.push(Action::Pop(Pop::Pens, a));
                }
                let b = place(&mut right, side);
                let marker = matches!(self.tool.get(), Tool::Marker(_));
                let pen = self.style.borrow().pen;
                if self.symbol(ui, id("marker"), '\u{E7E6}', b, marker, true, Order::OnText(Form::Highlight).name()) {
                    // What is selected, at once. With nothing selected, everything that is from now on.
                    let selected = self.selection.get().is_some_and(|s| !s.is_empty());
                    out.push(Action::Run(if selected { Order::OnText(Form::Highlight) } else { Order::Use(Tool::Marker(Form::Highlight)) }));
                }
                ui.fill(rect(b.left + 10.0 * s, b.bottom - 7.0 * s, side - 20.0 * s, 3.0 * s), 1.5, color(pen));
                right -= 8.0 * s;
                for order in [Order::ZoomIn, Order::ZoomOut] {
                    let b = place(&mut right, side);
                    if self.button(ui, order, b, false) {
                        out.push(Action::Run(order));
                    }
                }
                let b = place(&mut right, side);
                if self.button(ui, Order::Inspector, b, self.panel.get() == Panel::Inspector) {
                    out.push(Action::Run(Order::Inspector));
                }
            }
        }
        // The name goes in what is left.
        let name = self.file().and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "Preview".into());
        let text = RectF { left, right: right - 12.0 * s, ..r };
        let about = self.subtitle();
        if about.is_empty() {
            return ui.text(&name, &ui.fonts.text, text, colors.text_secondary, Lean::Left);
        }
        let middle = (r.top + r.bottom) / 2.0;
        ui.text(&name, &ui.fonts.strong, RectF { top: middle - 20.0 * s, bottom: middle + 2.0 * s, ..text }, colors.text, Lean::Left);
        ui.text(&about, &ui.fonts.small, RectF { top: middle, bottom: middle + 19.0 * s, ..text }, colors.text_secondary, Lean::Left);
    }

    fn subtitle(&self) -> String {
        if let Some(busy) = *self.busy.borrow() {
            return busy.to_owned();
        }
        let current = self.stage.current();
        let count = self.story.borrow().count();
        let Some(page) = self.page(current) else { return String::new() };
        let mut parts = Vec::new();
        if self.is_pdf() || count > 1 {
            let label = self.labels.borrow().get(page.leaf.index as usize).cloned().flatten().filter(|_| page.leaf.source == 0 && self.is_pdf());
            let number = label.map_or_else(|| (current + 1).to_string(), |l| format!("{l} ({})", current + 1));
            let what = if self.is_pdf() { tr("Page {} of {}", "Página {} de {}") } else { tr("Picture {} of {}", "Imagen {} de {}") };
            parts.push(fill(what, &[&number, &count.to_string()]));
        }
        if !self.is_pdf() {
            let (w, h) = page.pixels_wanted();
            parts.push(format!("{w} × {h}"));
        }
        parts.push(format!("{:.0} %", self.stage.aim(&self.pages()) / self.actual() * 100.0));
        if self.is_changed() {
            parts.push(tr("Edited", "Editado").into());
        }
        parts.join("  ·  ")
    }

    fn search_box(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) {
        let (s, colors) = (ui.s, &ui.t.colors);
        let touch = ui.touch(id("search"), r);
        ui.control(r, touch);
        if self.searching.get() {
            ui.fill(rect(r.left + 3.0 * s, r.bottom - 2.0 * s, width(&r) - 6.0 * s, 2.0 * s), 1.0, colors.accent);
        }
        ui.text("\u{E721}", &ui.fonts.small_glyphs, rect(r.left + 8.0 * s, r.top, 18.0 * s, height(&r)), colors.text_secondary, Lean::Center);
        let mut right = r.right - 8.0 * s;
        let some = !self.search.borrow().is_empty();
        if some {
            let clear = rect(right - 20.0 * s, r.top + 6.0 * s, 20.0 * s, 20.0 * s);
            if ui.icon_button(id("clear search"), '\u{E711}', clear) {
                return out.push(Action::ClearSearch);
            }
            right = clear.left - 4.0 * s;
            let found = self.found.borrow();
            let count = found.list.len();
            let text = match found.at {
                Some(at) => format!("{}/{count}", at + 1),
                None => count.to_string(),
            };
            let w = ui.measure(&text, &ui.fonts.small);
            ui.text(&text, &ui.fonts.small, rect(right - w, r.top, w + 2.0, height(&r)), if count == 0 { colors.danger } else { colors.text_secondary }, Lean::Right);
            right -= w + 6.0 * s;
        }
        let field = RectF { left: r.left + 32.0 * s, right, ..r };
        if let Some(c) = ui.canvas {
            let look = Look { font: &ui.fonts.text, text: colors.text, hint: colors.text_secondary, selection: colors.selection, caret: colors.accent };
            let _ = self.search.borrow_mut().draw(c, ui.gfx, field, &look, tr("Find", "Buscar"), self.searching.get() && self.lit.get());
        }
        if touch.clicked || ui.event == Event::Press && touch.held {
            if ui.event == Event::Press {
                self.search.borrow_mut().click(ui.gfx, &ui.fonts.text, field, ui.pointer.0, false);
            }
            out.push(Action::Search);
        }
    }

    fn markup_bar(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) {
        let (s, side) = (ui.s, 36.0 * ui.s);
        let line = ui.t.colors.stroke;
        ui.fill(rect(r.left, r.bottom - s.floor().max(1.0), width(&r), s.floor().max(1.0)), 0.0, line);
        let y = r.top + (MARKUP * s - side) / 2.0 - 2.0 * s;
        let mut x = r.left + 10.0 * s;
        let mut place = |w: f32| {
            let b = rect(x, y, w, side);
            x += w + 1.0 * s;
            b
        };
        let gap = |b: RectF| ui.fill(rect(b.left + 5.0 * s, y + 8.0 * s, s.floor().max(1.0), side - 16.0 * s), 0.0, line);
        let tool = self.tool.get();
        let picture = self.page(self.stage.current()).is_some_and(|p| p.picture);
        let button = |b: RectF, t: Tool, out: &mut Vec<Action>| {
            let own = matches!(t, Tool::Text | Tool::Redact);
            let glyph = if own { ' ' } else { Order::Use(t).glyph() };
            if self.symbol(ui, id(("tool", format!("{t:?}"))), glyph, b, tool == t, self.can(Order::Use(t)), &hint_of(Order::Use(t))) {
                out.push(Action::Run(Order::Use(t)));
            }
            let ink = ui.t.colors.text;
            let (x, y) = ((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0);
            // Fonts have no symbol that says these two.
            if t == Tool::Text {
                ui.text("A", &ui.fonts.text, rect(x - 11.0 * s, b.top, 14.0 * s, side), ink, Lean::Center);
                ui.fill(rect(x + 6.0 * s, y - 8.0 * s, 1.5 * s, 16.0 * s), 0.0, ink);
                [-8.5, 7.0].into_iter().for_each(|d| ui.fill(rect(x + 3.6 * s, y + d * s, 6.3 * s, 1.5 * s), 0.0, ink));
            } else if t == Tool::Redact {
                ui.fill(rect(x - 8.0 * s, y - 7.0 * s, 16.0 * s, 1.6 * s), 0.8, ink);
                ui.fill(rect(x - 8.0 * s, y - 2.8 * s, 11.0 * s, 5.6 * s), 1.0, ink);
                ui.fill(rect(x + 4.6 * s, y - 0.8 * s, 3.4 * s, 1.6 * s), 0.8, ink);
                ui.fill(rect(x - 8.0 * s, y + 5.4 * s, 12.0 * s, 1.6 * s), 0.8, ink);
            }
        };
        for t in [Tool::Text, Tool::Area] {
            button(place(side), t, out);
        }
        button(place(side), Tool::Redact, out);
        gap(place(10.0 * s));
        button(place(side), Tool::Pen, out);
        let b = place(side + 18.0 * s);
        let shape = matches!(tool, Tool::Shape(_));
        let touch = ui.touch(id("shapes"), b);
        if shape {
            ui.fill(b, ui.t.shape.radius, ui.t.colors.accent.faded(0.28));
        } else if touch.hover {
            ui.fill(b, ui.t.shape.radius, ui.t.window.item_hover);
        }
        let kind = if let Tool::Shape(f) = tool { f } else { Form::Box };
        if let Some(c) = ui.canvas {
            shape_symbol(c, ui, kind, rect(b.left, b.top, side, side), ui.t.colors.text);
        }
        ui.text("\u{E70D}", &ui.fonts.small_glyphs, rect(b.right - 20.0 * s, y, 18.0 * s, side), ui.t.colors.text_secondary, Lean::Center);
        self.tell(ui, b, tr("Shapes", "Formas"));
        if touch.clicked {
            out.push(Action::Pop(Pop::Shapes, b));
        }
        button(place(side), Tool::Words, out);
        let b = place(side);
        if self.symbol(ui, id("sign"), '\u{E929}', b, matches!(tool, Tool::Sign(_)), true, tr("Sign", "Firmar")) {
            out.push(Action::Pop(Pop::Signs, b));
        }
        button(place(side), Tool::Note, out);
        if picture {
            gap(place(10.0 * s));
            button(place(side), Tool::Alpha, out);
            let b = place(side);
            if self.button(ui, Order::Colours, b, self.panel.get() == Panel::Colours) {
                out.push(Action::Run(Order::Colours));
            }
            let b = place(side);
            if self.button(ui, Order::Size, b, false) {
                out.push(Action::Run(Order::Size));
            }
        }
        gap(place(10.0 * s));
        let style = self.style.borrow().clone();
        let own = self.chosen_mark();
        let (line_now, fill_now, width_now) = own.as_ref().map_or((style.line, style.fill, style.width), |m| (m.line, m.fill, m.width / self.unit()));
        // The thickness of lines, as lines.
        let b = place(side + 14.0 * s);
        let touch = ui.touch(id("width"), b);
        if touch.hover {
            ui.fill(b, ui.t.shape.radius, ui.t.window.item_hover);
        }
        for (i, h) in [1.2, 2.4, 3.8].into_iter().enumerate() {
            ui.fill(rect(b.left + 9.0 * s, b.top + (9.5 + i as f32 * 6.6) * s, 17.0 * s, h * s), h / 2.0, ui.t.colors.text);
        }
        ui.text("\u{E70D}", &ui.fonts.small_glyphs, rect(b.right - 20.0 * s, y, 18.0 * s, side), ui.t.colors.text_secondary, Lean::Center);
        self.tell(ui, b, &format!("{} ({:.0})", tr("Thickness of lines", "Grosor de las líneas"), width_now));
        if touch.clicked {
            out.push(Action::Pop(Pop::Width, b));
        }
        for (kind, now, hollow, hint) in [(Pop::Line, line_now, true, tr("Colour of lines", "Color de las líneas")), (Pop::Fill, fill_now, false, tr("Colour inside", "Color de relleno"))] {
            let b = place(side + 14.0 * s);
            let touch = ui.touch(id(("colour", kind)), b);
            if touch.hover {
                ui.fill(b, ui.t.shape.radius, ui.t.window.item_hover);
            }
            let dot = rect(b.left + 8.0 * s, b.top + 9.0 * s, 18.0 * s, 18.0 * s);
            self.dot(ui, dot, now, hollow);
            ui.text("\u{E70D}", &ui.fonts.small_glyphs, rect(b.right - 20.0 * s, y, 18.0 * s, side), ui.t.colors.text_secondary, Lean::Center);
            self.tell(ui, b, hint);
            if touch.clicked {
                out.push(Action::Pop(kind, b));
            }
        }
        let b = place(side + 14.0 * s);
        let touch = ui.touch(id("letters"), b);
        if touch.hover {
            ui.fill(b, ui.t.shape.radius, ui.t.window.item_hover);
        }
        ui.text("Aa", &ui.fonts.strong, rect(b.left, b.top, side, side), ui.t.colors.text, Lean::Center);
        ui.text("\u{E70D}", &ui.fonts.small_glyphs, rect(b.right - 20.0 * s, y, 18.0 * s, side), ui.t.colors.text_secondary, Lean::Center);
        self.tell(ui, b, tr("How text is written", "Cómo se escribe el texto"));
        if touch.clicked {
            out.push(Action::Pop(Pop::Letters, b));
        }
        gap(place(10.0 * s));
        let b = place(side);
        if self.button(ui, Order::Crop, b, false) {
            out.push(Action::Run(Order::Crop));
        }
        if matches!(tool, Tool::Alpha) {
            let r = RectF { left: place(1.0).right + 8.0 * s, ..rect(0.0, y, width(&r), side) };
            ui.text(tr("Press on a colour and drag to take more of what looks like it", "Pulsa sobre un color y arrastra para abarcar más parecidos"), &ui.fonts.small, r, ui.t.colors.text_secondary, Lean::Left);
        }
    }

    /// A colour as a round button, or the lack of it.
    fn dot(&self, ui: &Ui, r: RectF, tint: Option<Tint>, hollow: bool) {
        let radius = width(&r) / 2.0 / ui.s;
        match tint {
            Some(t) if hollow => {
                if let Some(c) = ui.canvas {
                    c.stroke_round(r, width(&r) / 2.0, 4.5 * ui.s, color(t));
                    c.stroke_round(inset(r, -1.0, -1.0), width(&r) / 2.0, 1.0, ui.t.colors.text_disabled);
                }
            }
            Some(t) => {
                ui.fill(r, radius, color(t));
                ui.stroke(r, radius, ui.t.colors.stroke);
            }
            None => {
                ui.fill(r, radius, Color::rgb(255, 255, 255));
                ui.stroke(r, radius, ui.t.colors.text_disabled);
                if let Some(c) = ui.canvas {
                    let i = 4.0 * ui.s;
                    c.line((r.left + i, r.bottom - i), (r.right - i, r.top + i), 1.6 * ui.s, Color::rgb(0xE5, 0x39, 0x35));
                }
            }
        }
    }

    fn pop_area(&self, kind: Pop, at: RectF, s: f32) -> RectF {
        let signs = self.store.borrow().signatures.len();
        let (w, h) = match kind {
            Pop::Line | Pop::Fill => (212.0, 176.0),
            Pop::Pens => (212.0, 128.0),
            Pop::Width => (232.0, 106.0),
            Pop::Letters => (264.0, 200.0),
            Pop::Shapes => (196.0, 104.0),
            Pop::Signs => (264.0, 52.0 + 66.0 * signs as f32),
        };
        let (cw, _) = self.client();
        let x = at.left.min(cw as f32 - (w + 10.0) * s).max(6.0 * s);
        rect(x.round(), (at.bottom + 6.0 * s).round(), w * s, h * s)
    }

    fn pop_card(&self, ui: &Ui, kind: Pop, r: RectF, out: &mut Vec<Action>) {
        let (s, colors) = (ui.s, &ui.t.colors);
        if let Some(c) = ui.canvas {
            self.card_back(c, ui, r, 8.0);
        }
        // A press inside that is on nothing does not reach what is below.
        ui.touch(id("pop"), r);
        let pad = 14.0 * s;
        let style = self.style.borrow().clone();
        let mark = self.chosen_mark();
        let ring = |b: RectF, on_now: bool| {
            if on_now {
                ui.stroke(inset(b, -3.0 * s, -3.0 * s), 14.0, colors.accent);
            }
        };
        match kind {
            Pop::Line | Pop::Fill => {
                let line = kind == Pop::Line;
                let now = mark.as_ref().map_or(if line { style.line } else { style.fill }, |m| if line { m.line } else { m.fill });
                for (i, tint) in PALETTE.into_iter().map(Some).chain([None]).enumerate() {
                    let b = rect(r.left + pad + (i % 5) as f32 * 38.0 * s, r.top + pad + (i / 5) as f32 * 38.0 * s, 26.0 * s, 26.0 * s);
                    let touch = ui.touch(id(("tint", i)), b);
                    self.dot(ui, if touch.hover { inset(b, -1.5 * s, -1.5 * s) } else { b }, tint, false);
                    ring(b, now == tint);
                    if touch.clicked {
                        out.push(if line { Action::Line(tint) } else { Action::Fill(tint) });
                    }
                }
                // How much of what is below can be seen.
                let y = r.bottom - 46.0 * s;
                ui.text(tr("Opacity", "Opacidad"), &ui.fonts.small, rect(r.left + pad, y, 70.0 * s, 32.0 * s), colors.text_secondary, Lean::Left);
                let alpha = now.map_or(1.0, |t| t[3] as f32 / 255.0);
                if let Some(v) = ui.slider(id("opacity"), alpha, rect(r.left + 78.0 * s, y, r.right - r.left - 78.0 * s - pad + 8.0 * s, 32.0 * s))
                    && let Some(t) = now
                {
                    let t = Some([t[0], t[1], t[2], (v.max(0.05) * 255.0).round() as u8]);
                    out.push(if line { Action::Line(t) } else { Action::Fill(t) });
                }
            }
            Pop::Pens => {
                for (i, (tint, name)) in PENS.into_iter().enumerate() {
                    let b = rect(r.left + pad + i as f32 * 38.0 * s, r.top + pad, 26.0 * s, 26.0 * s);
                    let touch = ui.touch(id(("pen", i)), b);
                    self.dot(ui, if touch.hover { inset(b, -1.5 * s, -1.5 * s) } else { b }, Some(tint), false);
                    ring(b, style.pen == tint);
                    self.tell(ui, b, tr(name.0, name.1));
                    if touch.clicked {
                        out.push(Action::Pen(tint));
                    }
                }
                for (i, form) in [Form::Underline, Form::Strike].into_iter().enumerate() {
                    let b = rect(r.left + 6.0 * s, r.top + (52.0 + i as f32 * 34.0) * s, width(&r) - 12.0 * s, 32.0 * s);
                    let order = if self.selection.get().is_some_and(|s| !s.is_empty()) { Order::OnText(form) } else { Order::Use(Tool::Marker(form)) };
                    let on_now = self.tool.get() == Tool::Marker(form);
                    if self.line_button(ui, id(("on text", i)), if i == 0 { '\u{E8DC}' } else { '\u{EDE0}' }, form.name(), b, on_now) {
                        out.push(Action::Run(order));
                        out.push(Action::ClosePop);
                    }
                }
            }
            Pop::Width => {
                let now = mark.as_ref().map_or(style.width, |m| m.width / self.unit());
                let line = rect(r.left + pad, r.top + 6.0 * s, width(&r) - 2.0 * pad, 40.0 * s);
                if let Some(v) = ui.slider(id("thickness"), ((now - 0.5) / 23.5).max(0.0).sqrt(), RectF { right: line.right - 34.0 * s, ..line }) {
                    out.push(Action::Width(((v * v * 23.5 + 0.5) * 2.0).round() / 2.0));
                }
                ui.text(&format!("{now:.1}").replace(".0", ""), &ui.fonts.text, line, colors.text, Lean::Right);
                let dashed = mark.as_ref().map_or(style.dashed, |m| m.dashed);
                let line = rect(r.left + pad, r.top + 54.0 * s, width(&r) - 2.0 * pad, 40.0 * s);
                ui.text(tr("Dashed", "Discontinua"), &ui.fonts.text, line, colors.text, Lean::Left);
                if let Some(v) = ui.switch(id("dashed"), dashed, line.right, (line.top + line.bottom) / 2.0) {
                    out.push(Action::Dashed(v));
                }
            }
            Pop::Shapes => {
                for (i, form) in SHAPES.into_iter().enumerate() {
                    let b = rect(r.left + 10.0 * s + (i % 4) as f32 * 44.0 * s, r.top + 10.0 * s + (i / 4) as f32 * 42.0 * s, 42.0 * s, 40.0 * s);
                    let touch = ui.touch(id(("shape", i)), b);
                    if self.tool.get() == Tool::Shape(form) {
                        ui.fill(b, 5.0, colors.accent.faded(0.28));
                    } else if touch.hover {
                        ui.fill(b, 5.0, ui.t.window.item_hover);
                    }
                    if let Some(c) = ui.canvas {
                        shape_symbol(c, ui, form, b, colors.text);
                    }
                    self.tell(ui, b, form.name());
                    if touch.clicked {
                        out.push(Action::Run(Order::Use(Tool::Shape(form))));
                        out.push(Action::ClosePop);
                    }
                }
            }
            Pop::Letters => {
                let own = mark.as_ref().filter(|m| m.form == Form::Text);
                let letters = own.map_or(style.letters.clone(), |m| m.letters.clone());
                let points = if own.is_some() { letters.size / self.unit() } else { letters.size };
                let font = rect(r.left + pad, r.top + pad, width(&r) - 2.0 * pad, 34.0 * s);
                if ui.dropdown(id("font"), &letters.family, font) {
                    out.push(Action::FontMenu(font));
                }
                let y = font.bottom + 10.0 * s;
                let toggles = [('\u{E8DD}', letters.bold, Action::Bold), ('\u{E8DB}', letters.italic, Action::Italic), ('\u{E8DC}', letters.underline, Action::Underlined)];
                for (i, (glyph, on_now, action)) in toggles.into_iter().enumerate() {
                    if self.symbol(ui, id(("letter", i)), glyph, rect(r.left + pad + i as f32 * 37.0 * s, y, 35.0 * s, 34.0 * s), on_now, true, "") {
                        out.push(action);
                    }
                }
                for (i, side) in [Align::Left, Align::Center, Align::Right].into_iter().enumerate() {
                    let b = rect(r.left + pad + (i as f32 * 37.0 + 124.0) * s, y, 35.0 * s, 34.0 * s);
                    if self.symbol(ui, id(("align", i)), aligned(side), b, letters.side == side, true, "") {
                        out.push(Action::Align(side));
                    }
                }
                let y = y + 42.0 * s;
                let line = rect(r.left + pad, y, width(&r) - 2.0 * pad, 34.0 * s);
                if let Some(v) = ui.slider(id("letter size"), ((points - 6.0) / 90.0).max(0.0).sqrt(), RectF { right: line.right - 36.0 * s, ..line }) {
                    out.push(Action::LetterSize((v * v * 90.0 + 6.0).round()));
                }
                ui.text(&format!("{points:.0}"), &ui.fonts.text, line, colors.text, Lean::Right);
                let y = y + 40.0 * s;
                let ink = own.and_then(|m| m.line).unwrap_or(style.ink);
                for (i, n) in [0usize, 1, 3, 4, 6, 8, 10].into_iter().enumerate() {
                    let b = rect(r.left + pad + 2.0 * s + i as f32 * 34.0 * s, y, 22.0 * s, 22.0 * s);
                    let touch = ui.touch(id(("ink", i)), b);
                    self.dot(ui, b, Some(PALETTE[n]), false);
                    ring(b, ink == PALETTE[n]);
                    if touch.clicked {
                        out.push(Action::Ink(PALETTE[n]));
                    }
                }
            }
            Pop::Signs => {
                let store = self.store.borrow();
                for (i, sign) in store.signatures.iter().enumerate() {
                    let b = rect(r.left + 6.0 * s, r.top + 6.0 * s + i as f32 * 66.0 * s, width(&r) - 12.0 * s, 62.0 * s);
                    let bin = rect(b.right - 34.0 * s, b.top + 17.0 * s, 28.0 * s, 28.0 * s);
                    if ui.icon_button(id(("forget sign", i)), '\u{E74D}', bin) {
                        out.push(Action::ForgetSign(i));
                        continue;
                    }
                    let touch = ui.touch(id(("sign", i)), RectF { right: bin.left - 4.0 * s, ..b });
                    if touch.hover {
                        ui.fill(b, 5.0, ui.t.window.item_hover);
                    }
                    if let Some(c) = ui.canvas {
                        let mut mark = Mark::drawn(Form::Sign, sign);
                        let (w, h) = size(&mark.frame());
                        let k = ((width(&b) - 70.0 * s) / w.max(1.0)).min(46.0 * s / h.max(1.0));
                        mark.from = (b.left + 14.0 * s, (b.top + b.bottom - h * k) / 2.0);
                        mark.to = (mark.from.0 + w * k, mark.from.1 + h * k);
                        (mark.width, mark.line) = (1.7 * s, Some(if ui.t.dark { [235, 235, 235, 255] } else { [20, 20, 20, 255] }));
                        let _ = mark.paint(c, ui.gfx);
                    }
                    if touch.clicked {
                        out.push(Action::Run(Order::Use(Tool::Sign(i))));
                        out.push(Action::ClosePop);
                    }
                }
                let b = rect(r.left + 6.0 * s, r.bottom - 42.0 * s, width(&r) - 12.0 * s, 36.0 * s);
                if self.line_button(ui, id("new sign"), '\u{E710}', tr("Create a signature…", "Crear una firma…"), b, false) {
                    out.push(Action::NewSign);
                    out.push(Action::ClosePop);
                }
            }
        }
    }

    /// A row with a symbol and some words.
    pub fn line_button(&self, ui: &Ui, key: u64, glyph: char, text: &str, r: RectF, on_now: bool) -> bool {
        let s = ui.s;
        let touch = ui.touch(key, r);
        if on_now {
            ui.fill(r, 5.0, ui.t.colors.accent.faded(0.28));
        } else if touch.hover {
            ui.fill(r, 5.0, ui.t.window.item_hover);
        }
        ui.glyph(glyph, rect(r.left + 6.0 * s, r.top, 28.0 * s, height(&r)), ui.t.colors.text);
        ui.text(text, &ui.fonts.text, RectF { left: r.left + 42.0 * s, right: r.right - 8.0 * s, ..r }, ui.t.colors.text, Lean::Left);
        touch.clicked
    }

    fn welcome(&self, ui: &Ui, out: &mut Vec<Action>) {
        let (s, colors) = (ui.s, &ui.t.colors);
        let r = self.areas().stage;
        let middle = (r.top + r.bottom) / 2.0;
        let line = |y: f32, h: f32| RectF { top: middle + y * s, bottom: middle + (y + h) * s, ..r };
        let trouble = self.trouble.borrow().values().next().cloned();
        if let Ok(large) = ui.gfx.font(&ui.t.fonts.icons, 40.0 * s, gfx::REGULAR) {
            ui.text("\u{E8A5}", &large, line(-90.0, 50.0), colors.text_secondary, Lean::Center);
        }
        let text = trouble.unwrap_or_else(|| tr("Drop a PDF or some pictures here", "Suelta aquí un PDF o unas imágenes").into());
        ui.text(&text, &ui.fonts.text, line(-34.0, 26.0), colors.text_secondary, Lean::Center);
        let w = ui.button_width(tr("Open…", "Abrir…")) + 20.0 * s;
        if ui.button(id("open"), tr("Open…", "Abrir…"), rect((r.left + r.right - w) / 2.0, middle + 8.0 * s, w, 34.0 * s), true) {
            out.push(Action::Run(Order::Open));
        }
    }

    /// Buttons that float on the pages.
    fn over_stage(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) {
        let s = ui.s;
        let near = |x: f32| contains(&r, ui.pointer.0, ui.pointer.1) && (ui.pointer.0 - x).abs() < 110.0 * s;
        let float = |b: RectF, glyph: char, key: &str| {
            let touch = ui.touch(id(("float", key)), b);
            if let Some(c) = ui.canvas {
                c.fill_round(b, height(&b) / 2.0, Color::rgba(20, 20, 22, if touch.hover { 210 } else { 150 }));
            }
            ui.text(&glyph.to_string(), &ui.fonts.glyphs, b, Color::rgb(255, 255, 255), Lean::Center);
            touch.clicked
        };
        if !self.is_pdf() && self.tool.get() == Tool::Text && !self.markup.get() && self.neighbours.get() > 1 {
            let y = (r.top + r.bottom) / 2.0 - 22.0 * s;
            for (x, glyph, by) in [(r.left + 14.0 * s, '\u{E76B}', -1), (r.right - 58.0 * s, '\u{E76C}', 1)] {
                if (near(x + 22.0 * s) || ui.active.get().is_some()) && float(rect(x, y, 44.0 * s, 44.0 * s), glyph, if by > 0 { "next" } else { "previous" }) {
                    let several = self.story.borrow().count() > 1;
                    out.push(Action::Run(match (several, by > 0) {
                        (true, true) => Order::Next,
                        (true, false) => Order::Previous,
                        (false, true) => Order::NextFile,
                        (false, false) => Order::PreviousFile,
                    }));
                }
            }
        }
        if let Some(on_now) = self.playing.borrow().as_ref().map(|p| p.on)
            && (contains(&r, ui.pointer.0, ui.pointer.1) || !on_now)
        {
            let b = rect((r.left + r.right) / 2.0 - 22.0 * s, r.bottom - 62.0 * s, 44.0 * s, 44.0 * s);
            if float(b, if on_now { '\u{E769}' } else { '\u{E768}' }, "play") {
                out.push(Action::Play);
            }
        }
    }

    // The side.

    fn side_bar(&self, ui: &mut Ui, r: RectF, out: &mut Vec<Action>) {
        let s = ui.s;
        ui.fill(rect(r.right - s.floor().max(1.0), r.top, s.floor().max(1.0), height(&r)), 0.0, ui.t.colors.stroke);
        let before = ui.clip;
        ui.clip = RectF { right: r.right - 2.0 * s, ..r };
        if let Some(c) = ui.canvas {
            unsafe { c.dc.PushAxisAlignedClip(&ui.clip, D2D1_ANTIALIAS_MODE_ALIASED) };
        }
        let length = match self.side.get() {
            Side::Thumbs => {
                self.thumbs(ui, r);
                None
            }
            Side::Outline => Some(self.outline_list(ui, r, out)),
            Side::Notes => Some(self.notes_list(ui, r, out)),
            Side::Bookmarks => Some(self.bookmarks_list(ui, r, out)),
            Side::Found => Some(self.found_list(ui, r, out)),
            _ => None,
        };
        if let Some(length) = length {
            self.side_length.set(length);
        }
        self.side_scrollbar(ui, r);
        if let Some(c) = ui.canvas {
            unsafe { c.dc.PopAxisAlignedClip() };
        }
        ui.clip = before;
    }

    fn side_scrollbar(&self, ui: &Ui, r: RectF) {
        let (s, total, visible) = (ui.s, self.side_length.get(), height(&r));
        if total <= visible || !contains(&r, ui.pointer.0, ui.pointer.1) {
            return;
        }
        let length = (visible * visible / total).max(36.0 * s);
        let y = r.top + self.side_scroll.get() / (total - visible) * (visible - length);
        ui.fill(rect(r.right - 8.0 * s, y, 4.0 * s, length), 2.0, ui.t.colors.text_disabled);
    }

    /// The place of each page at the side, without scrolling, and how much they take.
    fn cells(&self) -> (Vec<RectF>, f32) {
        let (s, areas) = (self.s(), self.areas());
        let pages = self.pages();
        let label = 24.0 * s;
        if self.side.get() == Side::Sheet {
            let w = areas.stage.right - areas.stage.left - 32.0 * s;
            let columns = ((w / (190.0 * s)) as usize).max(1);
            let each = w / columns as f32;
            let high = each * 1.12 + label;
            let cell = |i: usize| rect(areas.stage.left + 16.0 * s + (i % columns) as f32 * each, areas.stage.top + 16.0 * s + (i / columns) as f32 * high, each, high);
            return ((0..pages.len()).map(cell).collect(), pages.len().div_ceil(columns) as f32 * high + 32.0 * s);
        }
        let Some(r) = areas.side.filter(|_| self.side.get() == Side::Thumbs) else { return (Vec::new(), 0.0) };
        let w = r.right - r.left;
        let mut y = r.top + 12.0 * s;
        let start = y;
        let mut out = Vec::new();
        for page in &pages {
            let (pw, ph) = page.room();
            let wide = w - 44.0 * s;
            let h = (wide * ph / pw.max(0.1)).min(wide * 1.42) + label + 14.0 * s;
            out.push(rect(r.left, y, w, h));
            y += h;
        }
        (out, y - start + 24.0 * s)
    }

    /// The picture of a page inside its place.
    fn thumb_in(&self, cell: RectF, page: &Page) -> RectF {
        let s = self.s();
        let (w, h) = page.room();
        let room = (width(&cell) - 44.0 * s, height(&cell) - 38.0 * s);
        let k = (room.0 / w.max(0.1)).min(room.1 / h.max(0.1));
        let (tw, th) = ((w * k).round(), (h * k).round());
        rect((cell.left + (width(&cell) - tw) / 2.0).round(), (cell.top + 7.0 * s + (room.1 - th) / 2.0).round(), tw, th)
    }

    /// Pages whose small picture is on the window.
    pub fn thumbs_seen(&self) -> Vec<usize> {
        if self.is_full() || !matches!(self.side.get(), Side::Thumbs | Side::Sheet) {
            return Vec::new();
        }
        let areas = self.areas();
        let r = areas.side.unwrap_or(areas.stage);
        let scroll = self.side_scroll.get();
        self.cells().0.iter().enumerate().filter(|(_, c)| c.bottom - scroll > r.top - 100.0 && c.top - scroll < r.bottom + 100.0).map(|(i, _)| i).collect()
    }

    fn thumbs(&self, ui: &Ui, area: RectF) {
        let (cells, length) = self.cells();
        self.side_length.set(length);
        let Some(c) = ui.canvas else { return };
        let Some(skin) = self.skin() else { return };
        let (s, colors, scroll) = (ui.s, &ui.t.colors, self.side_scroll.get().round());
        let pages = self.pages();
        let picked = self.picked.borrow();
        let current = self.stage.current();
        let bookmarks = self.bookmarks();
        for (i, cell) in cells.iter().enumerate() {
            let cell = RectF { top: cell.top - scroll, bottom: cell.bottom - scroll, ..*cell };
            if cell.bottom < area.top || cell.top > area.bottom {
                continue;
            }
            let page = &pages[i];
            let r = self.thumb_in(cell, page);
            let chosen = picked.contains(&page.id);
            let seen = i == current && self.side.get() == Side::Thumbs;
            if chosen || seen {
                let around = inset(r, -6.0 * s, -6.0 * s);
                c.fill_round(around, 6.0 * s, if chosen { colors.accent.faded(0.42) } else { ui.t.window.item_hover });
            }
            crate::skin::shadow(c, r, s, 0.7);
            self.stage.paint_thumb(c, &skin, page, r);
            let marks = self.marks(page);
            if !marks.is_empty() {
                let k = width(&r) / page.room().0;
                let there = page.seen().then(Affine::scale(k, k)).then(Affine::shift(r.left, r.top));
                c.clipped(r, || drop(paint_all(c, ui.gfx, there, marks.iter())));
            }
            if bookmarks.contains(&i) {
                ribbon(c, RectF { left: r.right - 14.0 * s, top: r.top, right: r.right - 5.0 * s, bottom: r.top + 15.0 * s });
            }
            let label = RectF { top: cell.bottom - 27.0 * s, bottom: cell.bottom - 5.0 * s, ..cell };
            let name = if self.is_pdf() {
                self.labels.borrow().get(page.leaf.index as usize).cloned().flatten().filter(|_| page.leaf.source == 0).unwrap_or_else(|| (i + 1).to_string())
            } else {
                self.sources.borrow().get(page.leaf.source as usize).and_then(|f| f.path.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            };
            let text = inset(label, 10.0 * s, 0.0);
            ui.text(&name, &ui.fonts.small, text, if chosen || seen { colors.text } else { colors.text_secondary }, Lean::Center);
        }
        if let Press::Drag { to } = *self.press.borrow() {
            let sheet = self.side.get() == Side::Sheet;
            let r = match (cells.get(to), cells.last()) {
                (Some(c), _) if sheet => rect(c.left - 1.5 * s, c.top - scroll + 8.0 * s, 3.0 * s, height(c) - 30.0 * s),
                (None, Some(c)) if sheet => rect(c.right - 1.5 * s, c.top - scroll + 8.0 * s, 3.0 * s, height(c) - 30.0 * s),
                (Some(c), _) => rect(c.left + 14.0 * s, c.top - scroll - 1.0 * s, width(c) - 28.0 * s, 3.0 * s),
                (None, Some(c)) => rect(c.left + 14.0 * s, c.bottom - scroll - 1.0 * s, width(c) - 28.0 * s, 3.0 * s),
                _ => return,
            };
            c.fill_round(r, 1.5 * s, colors.accent);
        }
    }

    fn contact_sheet(&self, ui: &mut Ui, r: RectF) {
        let before = ui.clip;
        ui.clip = r;
        if let Some(c) = ui.canvas {
            unsafe { c.dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
        }
        self.thumbs(ui, r);
        self.side_scrollbar(ui, r);
        if let Some(c) = ui.canvas {
            unsafe { c.dc.PopAxisAlignedClip() };
        }
        ui.clip = before;
    }

    /// Between which pages a point is: before that one.
    pub fn thumb_gap(&self, p: Point) -> usize {
        let y = p.1 + self.side_scroll.get();
        let (cells, _) = self.cells();
        if self.side.get() == Side::Sheet {
            let row = |c: &RectF| y >= c.top && y < c.bottom;
            let in_row: Vec<usize> = cells.iter().enumerate().filter(|(_, c)| row(c)).map(|(i, _)| i).collect();
            return match in_row.iter().find(|i| p.0 < (cells[**i].left + cells[**i].right) / 2.0) {
                Some(i) => *i,
                None => in_row.last().map_or(if cells.first().is_some_and(|c| y < c.top) { 0 } else { cells.len() }, |i| i + 1),
            };
        }
        cells.iter().position(|c| y < (c.top + c.bottom) / 2.0).unwrap_or(cells.len())
    }

    fn thumb_at(&self, p: Point) -> Option<usize> {
        let y = p.1 + self.side_scroll.get();
        let pages = self.pages();
        self.cells().0.iter().enumerate().find(|(i, c)| contains(&inset(self.thumb_in(**c, &pages[*i]), -8.0, -26.0), p.0, y)).map(|(i, _)| i)
    }

    /// Something was pressed at the side. Returns whether it was there.
    pub fn press_side(&self, p: Point) -> bool {
        let areas = self.areas();
        let s = self.s();
        if areas.side.is_some_and(|r| (p.0 - r.right).abs() < 5.0 * s && p.1 > r.top) {
            self.press.replace(Press::SideEdge);
            return true;
        }
        let r = match (areas.side, self.side.get()) {
            (Some(r), _) => r,
            (None, Side::Sheet) if !self.is_empty() => areas.stage,
            _ => return false,
        };
        if !contains(&r, p.0, p.1) {
            return false;
        }
        if !matches!(self.side.get(), Side::Thumbs | Side::Sheet) {
            return true;
        }
        self.end_typing();
        let Some(index) = self.thumb_at(p) else {
            self.picked.borrow_mut().clear();
            return true;
        };
        let page = self.page(index).map_or(0, |p| p.id);
        let (ctrl, shift) = (velora_core::win::key_down(0x11), velora_core::win::key_down(0x10));
        let mut only = false;
        {
            let mut picked = self.picked.borrow_mut();
            if ctrl {
                if !picked.remove(&page) {
                    picked.insert(page);
                }
            } else if shift && !picked.is_empty() {
                let story = self.story.borrow();
                let places: Vec<usize> = picked.iter().filter_map(|id| story.place_of(*id)).collect();
                let (a, b) = (places.iter().min().copied().unwrap_or(index).min(index), places.iter().max().copied().unwrap_or(index).max(index));
                picked.extend(story.now().pages[a..=b].iter().map(|p| p.id));
            } else if picked.contains(&page) {
                // Maybe all of them are about to be moved.
                only = true;
            } else {
                *picked = [page].into();
            }
        }
        self.clear();
        self.picked_last.set(Some(index));
        let twice = self.side.get() == Side::Sheet && self.is_second_click(p);
        if twice {
            self.show_side(Side::Hidden);
            self.go(index, None, false);
            return true;
        }
        if self.side.get() == Side::Thumbs && !ctrl {
            self.go(index, None, false);
        }
        self.press.replace(Press::Thumb { index, from: p, only });
        true
    }

    pub fn drag_side(&self, p: Point) {
        let press = self.press.borrow().clone();
        match press {
            Press::SideEdge => {
                self.side_width.set((p.0 / self.s()).clamp(130.0, 420.0));
                self.arrange();
                self.stage.settle(&self.pages());
            }
            Press::Thumb { from, .. } if (p.0 - from.0).hypot(p.1 - from.1) > 6.0 * self.s() && self.story.borrow().count() > 1 => {
                self.press.replace(Press::Drag { to: self.thumb_gap(p) });
            }
            Press::Drag { .. } => {
                let r = self.areas().side.unwrap_or(self.areas().stage);
                let edge = 40.0 * self.s();
                if p.1 < r.top + edge {
                    self.side_goal.set(self.side_goal.get() - 24.0 * self.s());
                } else if p.1 > r.bottom - edge {
                    self.side_goal.set(self.side_goal.get() + 24.0 * self.s());
                }
                self.press.replace(Press::Drag { to: self.thumb_gap(p) });
                self.wake();
            }
            _ => {}
        }
        self.invalidate();
    }

    pub fn release_side(&self, _p: Point) {
        match self.press.take() {
            Press::Drag { to } => {
                let story = self.story.borrow();
                let chosen: Vec<usize> = self.picked.borrow().iter().filter_map(|id| story.place_of(*id)).collect();
                drop(story);
                self.move_pages(&chosen, to);
            }
            Press::Thumb { index, only: true, .. } => {
                let id = self.page(index).map(|p| p.id);
                self.picked.replace(id.into_iter().collect());
            }
            _ => {}
        }
        self.invalidate();
    }

    /// The next page at the side, with the keyboard.
    pub fn pick_step(&self, by: isize, extend: bool) {
        let count = self.story.borrow().count() as isize;
        let from = self.picked_last.get().unwrap_or(self.stage.current()) as isize;
        let to = (from + by).clamp(0, count - 1) as usize;
        let id = self.page(to).map_or(0, |p| p.id);
        if extend {
            self.picked.borrow_mut().insert(id);
        } else {
            self.picked.replace([id].into());
        }
        self.picked_last.set(Some(to));
        if self.side.get() == Side::Thumbs {
            self.go(to, None, false);
        }
        self.show_thumb(to);
    }

    fn show_thumb(&self, index: usize) {
        let areas = self.areas();
        let r = areas.side.unwrap_or(areas.stage);
        let Some(cell) = self.cells().0.get(index).copied() else { return };
        let goal = self.side_goal.get();
        if cell.top - goal < r.top {
            self.side_goal.set(cell.top - r.top - 10.0);
        } else if cell.bottom - goal > r.bottom {
            self.side_goal.set(cell.bottom - r.bottom + 10.0);
        }
        self.wake();
    }

    /// Keeps the page that is seen in sight at the side too.
    pub fn follow_side(&self) {
        if self.side.get() == Side::Thumbs {
            self.show_thumb(self.stage.current());
        }
    }

    fn head(&self, ui: &Ui, r: RectF, text: &str) -> f32 {
        let s = ui.s;
        let y = r.top - self.side_scroll.get().round();
        ui.text(text, &ui.fonts.strong, rect(r.left + 16.0 * s, y, width(&r) - 28.0 * s, HEAD * s), ui.t.colors.text, Lean::Left);
        y + HEAD * s
    }

    fn nothing(&self, ui: &Ui, r: RectF, y: f32, text: &str) {
        let s = ui.s;
        if let (Some(c), Ok(font)) = (ui.canvas, ui.gfx.reading_font(&ui.t.fonts.text, (ui.t.window.font_size - 0.5) * s, gfx::REGULAR, 1.4))
            && let Ok(layout) = ui.gfx.layout(text, &font, width(&r) - 32.0 * s, 200.0 * s)
        {
            c.text(&layout, r.left + 16.0 * s, y + 4.0 * s, ui.t.colors.text_secondary);
        }
    }

    fn outline_list(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) -> f32 {
        let (s, colors) = (ui.s, &ui.t.colors);
        let mut y = self.head(ui, r, Order::Side(Side::Outline).name());
        let top = y;
        let outline = self.outline.borrow();
        // The last entry that starts before what is seen.
        let current = self.page(self.stage.current()).filter(|p| p.leaf.source == 0).map_or(0, |p| p.leaf.index as usize);
        let place = |e: &crate::pdf::Entry| if let Some(crate::pdf::Target::Page(i, _)) = e.to { Some(i) } else { None };
        let now = outline.iter().enumerate().filter(|(_, e)| place(e).is_some_and(|i| i <= current)).map(|(i, _)| i).next_back();
        for (i, entry) in outline.iter().enumerate() {
            let row = rect(r.left + 6.0 * s, y, width(&r) - 12.0 * s, 30.0 * s);
            y += 30.0 * s;
            if row.bottom < r.top || row.top > r.bottom {
                continue;
            }
            let touch = ui.touch(id(("outline", i)), row);
            if now == Some(i) {
                ui.fill(row, 5.0, colors.accent.faded(0.24));
            } else if touch.hover {
                ui.fill(row, 5.0, ui.t.window.item_hover);
            }
            let number = place(entry).map_or(String::new(), |i| self.labels.borrow().get(i).cloned().flatten().unwrap_or_else(|| (i + 1).to_string()));
            let w = ui.measure(&number, &ui.fonts.small);
            ui.text(&number, &ui.fonts.small, RectF { left: row.right - w - 10.0 * s, right: row.right - 8.0 * s, ..row }, colors.text_secondary, Lean::Right);
            let left = row.left + (10.0 + entry.depth.min(6) as f32 * 14.0) * s;
            let font = if entry.depth == 0 { &ui.fonts.text } else { &ui.fonts.small };
            ui.text(&entry.title, font, RectF { left, right: row.right - w - 18.0 * s, ..row }, if entry.depth == 0 { colors.text } else { colors.text_secondary }, Lean::Left);
            if touch.hover {
                self.tell(ui, row, if ui.measure(&entry.title, font) > row.right - w - 18.0 * s - left { &entry.title } else { "" });
            }
            if touch.clicked {
                out.push(Action::Outline(i));
            }
        }
        y - top + (HEAD + 12.0) * s
    }

    /// Everything written on the pages, of others and of ours, in order.
    pub fn notes(&self) -> Vec<(usize, usize, bool, Form, Option<Tint>, String)> {
        let mut out = Vec::new();
        for (i, page) in self.pages().iter().enumerate() {
            let content = self.content(page);
            let said = |lines: &mut dyn Iterator<Item = RectF>| {
                let letters = content.as_ref().map_or(&[][..], |c| &c.letters);
                let areas: Vec<RectF> = lines.collect();
                let inside_of = |l: &&crate::pdf::Letter| areas.iter().any(|a| contains(a, (l.area.left + l.area.right) / 2.0, (l.area.top + l.area.bottom) / 2.0));
                letters.iter().filter(inside_of).map(|l| if l.letter.is_control() { ' ' } else { l.letter }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
            };
            if let Some(content) = &content {
                for r in &content.remarks {
                    let Some(form) = r.form() else { continue };
                    if page.changes.get(&r.index) == Some(&Change::Gone) {
                        continue;
                    }
                    let tint = if let Some(Change::Tint(t)) = page.changes.get(&r.index) { Some(*t) } else { r.tint };
                    let text = if r.text.trim().is_empty() { said(&mut r.lines.iter().copied()) } else { r.text.clone() };
                    out.push((i, r.index, false, form, tint, text));
                }
            }
            for (n, m) in self.marks(page).iter().enumerate() {
                let text = match m.form {
                    f if f.is_on_text() => said(&mut m.boxes()),
                    Form::Note | Form::Text => m.text.clone(),
                    _ => continue,
                };
                out.push((i, n, true, m.form, m.line, text));
            }
        }
        out
    }

    fn notes_list(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) -> f32 {
        let (s, colors) = (ui.s, &ui.t.colors);
        let mut y = self.head(ui, r, Order::Side(Side::Notes).name());
        let top = y;
        let notes = self.notes();
        if notes.is_empty() {
            self.nothing(ui, r, y, tr("What you highlight and the notes you write will be here.", "Aquí estará lo que resaltes y las notas que escribas."));
        }
        let font = ui.gfx.reading_font(&ui.t.fonts.text, (ui.t.window.font_size - 0.5) * s, gfx::REGULAR, 1.32).ok();
        for (page, index, ours, form, tint, text) in notes {
            let text = if text.trim().is_empty() { form.name().to_owned() } else { text };
            let Some(layout) = font.as_ref().and_then(|f| ui.gfx.layout(&text, f, width(&r) - 46.0 * s, 74.0 * s).ok()) else { continue };
            let h = gfx::measure(&layout).1.min(74.0 * s);
            let row = rect(r.left + 6.0 * s, y, width(&r) - 12.0 * s, h + 34.0 * s);
            y += height(&row) + 4.0 * s;
            if row.bottom < r.top || row.top > r.bottom {
                continue;
            }
            let touch = ui.touch(id(("note", page, index, ours)), row);
            let chosen = if ours { self.chosen.get() } else { self.remark.get() } == Some((page, index));
            if chosen {
                ui.fill(row, 5.0, colors.accent.faded(0.24));
            } else if touch.hover {
                ui.fill(row, 5.0, ui.t.window.item_hover);
            }
            ui.fill(rect(row.left + 8.0 * s, row.top + 8.0 * s, 4.0 * s, height(&row) - 16.0 * s), 2.0, tint.map_or(color(crate::marks::YELLOW), color));
            let head = format!("{} · {}", form.name(), fill(tr("page {}", "página {}"), &[&(page + 1).to_string()]));
            ui.text(&head, &ui.fonts.small, rect(row.left + 20.0 * s, row.top + 4.0 * s, width(&row) - 26.0 * s, 20.0 * s), colors.text_secondary, Lean::Left);
            if let Some(c) = ui.canvas {
                c.clipped(RectF { bottom: row.bottom - 4.0 * s, ..row }, || c.text(&layout, row.left + 20.0 * s, row.top + 24.0 * s, colors.text));
            }
            if touch.clicked {
                out.push(Action::Note(page, index, ours));
            }
        }
        y - top + (HEAD + 12.0) * s
    }

    fn bookmarks_list(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) -> f32 {
        let (s, colors) = (ui.s, &ui.t.colors);
        let mut y = self.head(ui, r, Order::Side(Side::Bookmarks).name());
        let top = y;
        let add = rect(r.right - 40.0 * s, top - (HEAD - 6.0) * s, 28.0 * s, 28.0 * s);
        if ui.icon_button(id("add bookmark"), '\u{E710}', add) {
            out.push(Action::Run(Order::Bookmark));
        }
        let list = self.bookmarks();
        if list.is_empty() {
            let keys = Order::Bookmark.keys();
            if !keys.is_empty() {
                self.nothing(ui, r, y, &fill(tr("{} puts a bookmark on the page that is seen.", "{} pone un marcador en la página que se ve."), &[&keys]));
            }
        }
        for index in list {
            let row = rect(r.left + 6.0 * s, y, width(&r) - 12.0 * s, ROW * s);
            y += ROW * s;
            let bin = rect(row.right - 30.0 * s, row.top + 4.0 * s, 26.0 * s, 26.0 * s);
            if contains(&row, ui.pointer.0, ui.pointer.1) && ui.icon_button(id(("forget bookmark", index)), '\u{E711}', bin) {
                out.push(Action::ForgetBookmark(index));
                continue;
            }
            let text = fill(tr("Page {}", "Página {}"), &[&(index + 1).to_string()]);
            if self.line_button(ui, id(("bookmark", index)), '\u{E8A4}', &text, row, self.stage.current() == index) {
                out.push(Action::Page(index));
            }
        }
        let _ = colors;
        y - top + (HEAD + 12.0) * s
    }

    fn found_list(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) -> f32 {
        let (s, colors) = (ui.s, &ui.t.colors);
        let found = self.found.borrow();
        let count = self.story.borrow().count();
        let title = if found.seen.len() < count && found.list.is_empty() {
            format!("{} {}/{count}", tr("Looking…", "Buscando…"), found.seen.len())
        } else {
            counted(found.list.len(), ("result", "resultado"), ("results", "resultados"))
        };
        let mut y = self.head(ui, r, &title);
        let top = y;
        let row_height = 46.0 * s;
        for (i, (page, a, b)) in found.list.iter().enumerate() {
            let row = rect(r.left + 6.0 * s, y, width(&r) - 12.0 * s, row_height - 2.0 * s);
            y += row_height;
            if row.bottom < r.top || row.top > r.bottom {
                continue;
            }
            let touch = ui.touch(id(("found", i)), row);
            if found.at == Some(i) {
                ui.fill(row, 5.0, colors.accent.faded(0.24));
            } else if touch.hover {
                ui.fill(row, 5.0, ui.t.window.item_hover);
            }
            let text = self.page(*page).and_then(|p| self.content(&p)).map(|c| around_words(&c.letters, *a, *b)).unwrap_or_default();
            let line = rect(row.left + 10.0 * s, row.top + 3.0 * s, width(&row) - 18.0 * s, 20.0 * s);
            ui.text(&text, &ui.fonts.text, line, colors.text, Lean::Left);
            ui.text(&fill(tr("Page {}", "Página {}"), &[&(page + 1).to_string()]), &ui.fonts.small, RectF { top: line.bottom - 1.0 * s, bottom: line.bottom + 18.0 * s, ..line }, colors.text_secondary, Lean::Left);
            if touch.clicked {
                out.push(Action::Found(i));
            }
        }
        y - top + (HEAD + 12.0) * s
    }

    // The panel.

    fn panel_bar(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) {
        let s = ui.s;
        ui.fill(rect(r.left, r.top, s.floor().max(1.0), height(&r)), 0.0, ui.t.colors.stroke);
        let close = rect(r.right - 38.0 * s, r.top + 6.0 * s, 28.0 * s, 28.0 * s);
        let order = if self.panel.get() == Panel::Colours { Order::Colours } else { Order::Inspector };
        if ui.icon_button(id("close panel"), '\u{E711}', close) {
            out.push(Action::Run(order));
        }
        ui.text(order.name(), &ui.fonts.strong, rect(r.left + 18.0 * s, r.top, width(&r) - 60.0 * s, HEAD * s), ui.t.colors.text, Lean::Left);
        let area = RectF { left: r.left + 18.0 * s, top: r.top + HEAD * s, right: r.right - 16.0 * s, bottom: r.bottom };
        match self.panel.get() {
            Panel::Colours => self.colours(ui, area, out),
            Panel::Inspector => self.inspector(ui, area),
            Panel::None => {}
        }
    }

    fn colours(&self, ui: &Ui, r: RectF, out: &mut Vec<Action>) {
        let (s, colors) = (ui.s, &ui.t.colors);
        let Some(page) = self.page(self.stage.current()).filter(|p| p.picture) else {
            return ui.text(tr("Only for pictures", "Solo para imágenes"), &ui.fonts.text, rect(r.left, r.top, width(&r), 30.0 * s), colors.text_secondary, Lean::Left);
        };
        let t = page.tone;
        // How much there is of each light, with the levels below.
        let graph = rect(r.left, r.top + 4.0 * s, width(&r), 90.0 * s);
        ui.fill(graph, 5.0, Color::rgb(0x18, 0x18, 0x1A));
        if let (Some(c), Some(h)) = (ui.canvas, self.histogram(&page)) {
            let most = h.iter().flat_map(|c| c[2..254].iter()).copied().max().unwrap_or(1).max(1) as f32;
            for (i, tint) in [Color::rgb(235, 70, 70), Color::rgb(80, 210, 90), Color::rgb(80, 130, 250)].into_iter().enumerate() {
                let points: Vec<(f32, f32)> = (0..64)
                    .map(|x| {
                        let v = h[i][x * 4..x * 4 + 4].iter().sum::<u32>() as f32 / 4.0;
                        (graph.left + x as f32 / 63.0 * width(&graph), graph.bottom - (v / most).sqrt().min(1.0) * (height(&graph) - 6.0 * s))
                    })
                    .collect();
                c.clipped(graph, || c.curve(&points, graph.bottom, 1.2 * s, tint, tint.faded(0.25)));
            }
        }
        let levels = rect(r.left, graph.bottom, width(&r), 26.0 * s);
        let (black, white) = (levels.left + t.black * width(&levels), levels.left + t.white * width(&levels));
        for (which, x) in [(0, black), (1, white)] {
            let touch = ui.touch(id(("level", which)), rect(x - 9.0 * s, levels.top, 18.0 * s, 24.0 * s));
            ui.fill(rect(x - 1.0 * s, graph.top, 2.0 * s, height(&graph) + 6.0 * s), 1.0, Color::rgba(255, 255, 255, 110));
            let b = rect(x - 6.0 * s, levels.top + 5.0 * s, 12.0 * s, 12.0 * s);
            ui.fill(b, 6.0, if which == 0 { Color::rgb(0, 0, 0) } else { Color::rgb(255, 255, 255) });
            ui.stroke(b, 6.0, if touch.hover || touch.held { colors.accent } else { colors.text_secondary });
            if touch.moved {
                let v = ((ui.pointer.0 - levels.left) / width(&levels)).clamp(0.0, 1.0);
                out.push(if which == 0 { Action::Levels(v.min(t.white - 0.03), t.white) } else { Action::Levels(t.black, v.max(t.black + 0.03)) });
            }
        }
        let mut y = levels.bottom + 6.0 * s;
        let w = ui.button_width(tr("Auto levels", "Niveles automáticos")).min(width(&r));
        if ui.button(id("auto levels"), tr("Auto levels", "Niveles automáticos"), rect(r.left, y, w, 30.0 * s), false) {
            out.push(Action::AutoLevels);
        }
        y += 40.0 * s;
        for (i, (name, get, _, both)) in SLIDERS.into_iter().enumerate() {
            let v = get(&t);
            ui.text(tr(name.0, name.1), &ui.fonts.small, rect(r.left, y, width(&r), 18.0 * s), colors.text_secondary, Lean::Left);
            ui.text(&format!("{:.0}", v * 100.0), &ui.fonts.small, rect(r.left, y, width(&r), 18.0 * s), colors.text_secondary, Lean::Right);
            let bar = rect(r.left - 8.0 * s, y + 16.0 * s, width(&r) + 16.0 * s, 24.0 * s);
            if let Some(at) = ui.slider(id(("tone", i)), if both { (v + 1.0) / 2.0 } else { v }, bar) {
                let to = if both { at * 2.0 - 1.0 } else { at };
                // Nothing is easy to find again.
                out.push(Action::Tone(i, if to.abs() < 0.035 { 0.0 } else { to }));
            }
            y += 42.0 * s;
        }
        if ui.button(id("reset tone"), tr("Reset all", "Restablecer todo"), rect(r.left, y + 4.0 * s, width(&r), 32.0 * s), false) {
            out.push(Action::ResetTone);
        }
    }

    fn inspector(&self, ui: &Ui, r: RectF) {
        let (s, colors) = (ui.s, &ui.t.colors);
        let mut y = r.top + 4.0 * s;
        let Ok(font) = ui.gfx.reading_font(&ui.t.fonts.text, ui.t.window.font_size * s, gfx::REGULAR, 1.35) else { return };
        for (name, value) in self.inspected() {
            if name.is_empty() {
                y += 6.0 * s;
                ui.fill(rect(r.left, y, width(&r), 1.0), 0.0, colors.stroke);
                y += 8.0 * s;
                continue;
            }
            ui.text(&name, &ui.fonts.small, rect(r.left, y, width(&r), 18.0 * s), colors.text_secondary, Lean::Left);
            y += 17.0 * s;
            let Ok(layout) = ui.gfx.layout(&value, &font, width(&r), 200.0 * s) else { continue };
            if let Some(c) = ui.canvas {
                c.text(&layout, r.left, y, colors.text);
            }
            y += gfx::measure(&layout).1 + 8.0 * s;
        }
    }

    // Over the pages.

    /// What is painted on a page, given how to go from it to the window.
    pub fn paint_over(&self, c: &Canvas, skin: &Skin, pages: &[Rc<Page>], index: usize, there: Affine) -> Result<()> {
        let page = &pages[index];
        let s = skin.s;
        let content = self.content(page);
        paint_all(c, &skin.gfx, there, self.marks(page).iter())?;
        if let Some((i, mark)) = &*self.draft.borrow()
            && *i == index
        {
            paint_all(c, &skin.gfx, there, [mark])?;
        }
        if let Some(content) = &content {
            let found = self.found.borrow();
            let from = found.list.partition_point(|f| f.0 < index);
            for (n, (_, a, b)) in found.list[from..].iter().take_while(|f| f.0 == index).enumerate() {
                let now = found.at == Some(from + n);
                for r in text::lines(content.letters.get(*a..*b).unwrap_or_default()) {
                    let r = grown(&there.area(&r), 1.5 * s);
                    c.fill_round(r, 3.0 * s, if now { Color::rgba(255, 140, 0, 120) } else { Color::rgba(255, 220, 0, 90) });
                    if now {
                        c.stroke_round(grown(&r, s), 4.0 * s, 1.5 * s, Color::rgb(0xE6, 0x7A, 0));
                    }
                }
            }
            if let Some(range) = self.selection.get().and_then(|s| s.on(index, content.letters.len())) {
                let accent = skin.theme.colors.accent.alpha(0.34);
                text::lines(&content.letters[range]).iter().for_each(|r| c.fill(there.area(r), accent));
            }
            if let Some((_, n)) = self.remark.get().filter(|r| r.0 == index)
                && let Some(r) = content.remarks.iter().find(|r| r.index == n)
            {
                c.stroke_round(grown(&there.area(&r.area), 3.0 * s), 4.0 * s, 1.5 * s, skin.theme.colors.accent.alpha(1.0));
            }
        }
        if let Press::Alpha { page: i, mask: Some(mask), .. } = &*self.press.borrow()
            && *i == index
            && let Some(bitmap) = self.mask_bitmap(skin, page, mask)
        {
            unsafe {
                c.dc.SetTransform(&there.matrix());
                c.dc.DrawBitmap(&bitmap, Some(&rect(0.0, 0.0, page.size.0, page.size.1)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                c.dc.SetTransform(&Affine::SAME.matrix());
            }
        }
        if let Some(why) = self.trouble.borrow().get(&page.leaf) {
            let r = there.area(&page.part());
            c.text_centred(&skin.gfx, why, &skin.fonts.text, r, skin.theme.colors.text_secondary);
        }
        if self.is_pdf() && self.bookmarks().contains(&index) {
            let (w, _) = page.room();
            let corner = page.seen().inverse().then(there).at((w, 0.0));
            ribbon(c, rect(corner.0 - 34.0 * s, corner.1, 16.0 * s, 26.0 * s));
        }
        Ok(())
    }

    /// Where a note is written: beside it, and always at the same size.
    fn note_place(&self, page: usize, mark: &Mark) -> RectF {
        let s = self.s();
        let r = self.there(page).area(&mark.frame());
        let stage = self.stage.room.get();
        let (w, h) = (250.0 * s, 160.0 * s);
        let x = if r.right + 10.0 * s + w < stage.right { r.right + 10.0 * s } else { (r.left - 10.0 * s - w).max(stage.left + 6.0) };
        rect(x.round(), r.top.clamp(stage.top + 6.0, (stage.bottom - h - 6.0).max(stage.top + 6.0)).round(), w, h)
    }

    /// The text that is being written, how to go from it to the window, and the room it takes there.
    pub fn script(&self) -> Option<(TextLayout, Affine, RectF)> {
        let (page, index) = self.typing.borrow().as_ref().map(|t| (t.page, t.index))?;
        let skin = self.skin()?;
        let mark = self.page(page).and_then(|p| self.marks(&p).get(index).cloned())?;
        if mark.form == Form::Note {
            let r = self.note_place(page, &mark);
            return Some((self.note_layout(&skin, &mark, r)?, Affine::shift(r.left + 12.0 * skin.s, r.top + 34.0 * skin.s), r));
        }
        let there = Affine::shift(mark.from.0, mark.from.1).then(self.there(page));
        let room = self.there(page).area(&grown(&mark.frame(), mark.letters.size * 0.3));
        Some((mark.layout(&skin.gfx).ok()?, there, room))
    }

    fn note_layout(&self, skin: &Skin, mark: &Mark, r: RectF) -> Option<TextLayout> {
        let font = skin.gfx.reading_font(&skin.theme.fonts.text, 13.5 * skin.s, gfx::REGULAR, 1.35).ok()?;
        let text = if mark.text.is_empty() || mark.text.ends_with('\n') { format!("{} ", mark.text) } else { mark.text.clone() };
        skin.gfx.layout(&text, &font, width(&r) - 24.0 * skin.s, 1e5).ok()
    }

    /// What shows what can be taken: the mark that is chosen, the area, the caret.
    pub fn paint_handles(&self, c: &Canvas, skin: &Skin, pages: &[Rc<Page>]) -> Result<()> {
        let (s, accent) = (skin.s, skin.theme.colors.accent.alpha(1.0));
        let white = Color::rgb(255, 255, 255);
        let knob = |p: Point| {
            let r = rect(p.0 - 4.5 * s, p.1 - 4.5 * s, 9.0 * s, 9.0 * s);
            c.fill_round(r, 4.5 * s, white);
            c.stroke_round(r, 4.5 * s, 1.5 * s, accent);
        };
        if let Some((page, r)) = self.area_shown() {
            let shade = Color::rgba(0, 0, 0, 70);
            let sheet = self.stage.place(pages, page).area(&rect(0.0, 0.0, pages[page].room().0, pages[page].room().1));
            // What stays out is darker, as it is what a crop would take away.
            for out in [
                RectF { bottom: r.top, ..sheet },
                RectF { top: r.bottom, ..sheet },
                RectF { right: r.left, top: r.top, bottom: r.bottom, ..sheet },
                RectF { left: r.right, top: r.top, bottom: r.bottom, ..sheet },
            ] {
                c.clipped(self.stage.room.get(), || c.fill(out, shade));
            }
            c.stroke_round(grown(&r, 0.5), 0.0, 1.0, white);
            c.stroke_round(grown(&r, 1.5), 0.0, 1.0, accent);
            let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
            [(r.left, r.top), (r.right, r.top), (r.right, r.bottom), (r.left, r.bottom), (x, r.top), (r.right, y), (x, r.bottom), (r.left, y)].into_iter().for_each(knob);
            let own = self.area.get().map_or((0.0, 0.0), |a| size(&a.1));
            let label = if self.is_pdf() {
                format!("{:.1} × {:.1} cm", own.0 / 72.0 * 2.54, own.1 / 72.0 * 2.54)
            } else {
                format!("{:.0} × {:.0}", own.0, own.1)
            };
            let layout = skin.gfx.layout(&label, &skin.fonts.small, 300.0 * s, 24.0 * s)?;
            let w = gfx::measure(&layout).0;
            let top = if r.top - 32.0 * s > self.stage.room.get().top { r.top - 32.0 * s } else { r.top + 8.0 * s };
            c.fill_round(rect(r.left, top, w + 16.0 * s, 24.0 * s), 5.0 * s, Color::rgba(20, 20, 22, 215));
            c.text(&layout, r.left + 8.0 * s, top, white);
        }
        if let (Some((page, _)), Some(mark)) = (self.chosen.get(), self.chosen_mark()) {
            let there = self.there(page);
            if mark.form.is_on_text() {
                mark.boxes().for_each(|r| c.stroke_round(grown(&there.area(&r), 1.5 * s), 3.0 * s, 1.2 * s, accent));
            } else if mark.form == Form::Note {
                self.paint_note(c, skin, page, &mark)?;
            } else {
                if !mark.form.is_line() {
                    c.stroke_round(grown(&there.area(&mark.frame()), 1.0), 0.0, s.floor().max(1.0), accent.faded(0.7));
                }
                mark.handles().into_iter().for_each(|h| knob(there.at(h)));
            }
        } else if let Some((page, index)) = self.remark.get() {
            // What another program wrote in a note can be read, not changed.
            let remark = self.page(page).and_then(|p| self.content(&p)).and_then(|c| c.remarks.iter().find(|r| r.index == index).cloned());
            if let Some(r) = remark.filter(|r| !r.text.trim().is_empty()) {
                let mark = Mark { to: (r.area.right, r.area.bottom), text: r.text.clone(), line: r.tint, ..Mark::new(Form::Note, (r.area.left, r.area.top)) };
                self.paint_note(c, skin, page, &mark)?;
            }
        }
        self.paint_typing(c, skin)
    }

    fn paint_note(&self, c: &Canvas, skin: &Skin, page: usize, mark: &Mark) -> Result<()> {
        let s = skin.s;
        let r = self.note_place(page, mark);
        let tint = color(mark.line.unwrap_or(crate::marks::YELLOW));
        for (by, a) in [(8.0, 10u8), (4.0, 18), (1.0, 30)] {
            let by = by * s;
            c.fill_round(RectF { left: r.left - by, top: r.top - by / 2.0, right: r.right + by, bottom: r.bottom + by * 1.3 }, 8.0 * s + by, Color::rgba(0, 0, 0, a));
        }
        let paper = Color { r: 0.62 + tint.r * 0.38, g: 0.62 + tint.g * 0.38, b: 0.62 + tint.b * 0.38, a: 1.0 };
        c.fill_round(r, 8.0 * s, paper);
        c.clipped(RectF { bottom: r.top + 26.0 * s, ..r }, || c.fill_round(r, 8.0 * s, tint));
        c.text(&skin.gfx.layout(tr("Note", "Nota"), &skin.fonts.small, 200.0 * s, 26.0 * s)?, r.left + 12.0 * s, r.top, on(tint).faded(0.7));
        if let Some(layout) = self.note_layout(skin, mark, r) {
            c.clipped(RectF { top: r.top + 28.0 * s, bottom: r.bottom - 6.0 * s, ..r }, || c.text(&layout, r.left + 12.0 * s, r.top + 34.0 * s, Color::rgb(0x20, 0x20, 0x20)));
        }
        Ok(())
    }

    fn paint_typing(&self, c: &Canvas, skin: &Skin) -> Result<()> {
        let Some((layout, there, _)) = self.script() else { return Ok(()) };
        let typing = self.typing.borrow();
        let Some(t) = typing.as_ref() else { return Ok(()) };
        let units = |at: usize| t.field.text()[..at].encode_utf16().count() as u32;
        unsafe {
            c.dc.SetTransform(&there.matrix());
            let range = t.field.selected();
            if !range.is_empty() {
                let (from, to) = (units(range.start), units(range.end));
                let mut count = 0;
                let _ = layout.HitTestTextRange(from, to - from, 0.0, 0.0, None, &mut count);
                let mut areas = vec![Default::default(); count as usize];
                layout.HitTestTextRange(from, to - from, 0.0, 0.0, Some(&mut areas), &mut count)?;
                areas.iter().for_each(|m| c.fill(rect(m.left, m.top, m.width, m.height), skin.theme.colors.accent.alpha(0.35)));
            } else if self.lit.get() {
                let (mut x, mut y, mut m) = (0.0, 0.0, Default::default());
                layout.HitTestTextPosition(units(t.field.caret()), false, &mut x, &mut y, &mut m)?;
                let thick = 1.6 * skin.s / there.factor().max(0.01);
                c.fill(rect(x - thick / 2.0, y, thick, m.height), skin.theme.colors.accent.alpha(1.0));
            }
            c.dc.SetTransform(&Affine::SAME.matrix());
        }
        Ok(())
    }

    // Doing what was asked.

    pub fn act(&self, action: Action) {
        let points = self.unit();
        match action {
            Action::Run(order) => self.run(order),
            Action::Pop(pop, at) => self.pop.set(Some((pop, at))),
            Action::ClosePop => self.pop.set(None),
            Action::SideMenu(at) => self.side_menu(at),
            Action::MoreMenu(at) => self.more_menu(at),
            Action::FontMenu(at) => self.font_menu(at),
            Action::Search => self.searching.set(true),
            Action::ClearSearch => {
                self.search.borrow_mut().clear();
                self.found.replace(Default::default());
                self.searching.set(false);
                self.end_search();
            }
            Action::Line(t) => self.restyle(|m| m.line = t, |s| s.line = t),
            Action::Fill(t) => self.restyle(|m| m.fill = t.filter(|_| m.form.has_fill()), |s| s.fill = t),
            Action::Ink(t) => self.restyle(|m| if matches!(m.form, Form::Text | Form::Sign) { m.line = Some(t) }, |s| s.ink = t),
            Action::Pen(t) => self.restyle(|m| if m.form == Form::Highlight || m.form == Form::Note { m.line = Some(t) }, |s| s.pen = t),
            Action::Width(w) => self.restyle(|m| if m.form.has_width() { m.width = w * points }, |s| s.width = w),
            Action::Dashed(d) => self.restyle(|m| m.dashed = d, |s| s.dashed = d),
            Action::LetterSize(v) => self.restyle(|m| m.letters.size = v * points, |s| s.letters.size = v),
            Action::Bold => {
                let on = !self.letters_now().bold;
                self.restyle(|m| m.letters.bold = on, |s| s.letters.bold = on);
            }
            Action::Italic => {
                let on = !self.letters_now().italic;
                self.restyle(|m| m.letters.italic = on, |s| s.letters.italic = on);
            }
            Action::Underlined => {
                let on = !self.letters_now().underline;
                self.restyle(|m| m.letters.underline = on, |s| s.letters.underline = on);
            }
            Action::Align(side) => self.restyle(|m| m.letters.side = side, |s| s.letters.side = side),
            Action::NoteTint(t) => self.restyle(|m| m.line = Some(t), |s| s.pen = t),
            Action::NewSign => self.show_sign(),
            Action::ForgetSign(i) => {
                let store = crate::store::Store::change(|s| {
                    if i < s.signatures.len() {
                        s.signatures.remove(i);
                    }
                });
                self.store.borrow_mut().signatures = store.signatures;
                self.tool.set(Tool::Text);
            }
            Action::Outline(i) => {
                let to = self.outline.borrow().get(i).and_then(|e| e.to.clone());
                if let Some(to) = to {
                    self.follow(&to);
                }
            }
            Action::Found(i) => self.show_found(i),
            Action::Note(page, index, ours) => {
                self.clear();
                if ours { self.chosen.set(Some((page, index))) } else { self.remark.set(Some((page, index))) }
                let area = self.page(page).and_then(|p| {
                    let r = if ours { self.marks(&p).get(index)?.bounds() } else { self.content(&p)?.remarks.iter().find(|r| r.index == index)?.area };
                    Some(p.seen().area(&r))
                });
                if let Some(area) = area {
                    self.stage.reveal(&self.pages(), page, &area);
                    self.wake();
                }
            }
            Action::Page(i) => self.go(i, None, true),
            Action::ForgetBookmark(i) => self.toggle_bookmark(i),
            Action::Tone(i, v) => self.change_tone(true, |t| (SLIDERS[i].2)(t, v)),
            Action::Levels(black, white) => self.change_tone(true, |t| (t.black, t.white) = (black, white)),
            Action::AutoLevels => {
                let levels = self.page(self.stage.current()).and_then(|p| self.histogram(&p)).map(|h| tone::automatic(&h));
                if let Some((black, white)) = levels {
                    self.change_tone(false, |t| (t.black, t.white) = (black, white));
                }
            }
            Action::ResetTone => self.change_tone(false, |t| *t = Tone::default()),
            Action::Play => self.toggle_play(),
            Action::Card(press) => self.card_press(press),
        }
        self.invalidate();
    }

    fn letters_now(&self) -> crate::marks::Letters {
        self.chosen_mark().filter(|m| m.form == Form::Text).map_or_else(|| self.style.borrow().letters.clone(), |m| m.letters)
    }

    fn change_tone(&self, together: bool, change: impl Fn(&mut Tone)) {
        let index = self.stage.current();
        if self.page(index).is_some_and(|p| p.picture) {
            self.story.borrow_mut().change_page(index, tr("the colour", "el color"), together, |p| change(&mut p.tone));
        }
    }

    // Menus.

    fn show_menu(&self, menu: &Menu, at: POINT) {
        let Some(skin) = self.skin() else { return };
        self.pop.set(None);
        let chosen = menu.flyout.show(at, &skin.gfx, &skin.theme, &self.monitor());
        self.pointer.set((-1.0, -1.0));
        if let Some(what) = chosen.and_then(|i| menu.list.get(i as usize - 1)).cloned() {
            match what {
                Choice::Do(order) => self.run(order),
                Choice::Act(action) => self.act(action),
                Choice::With(path, n) => self.open_with(&path, n),
                Choice::Family(name) => self.restyle(|m| m.letters.family = name.clone(), |s| s.letters.family = name.clone()),
                Choice::Remark(page, index, change) => self.change_remark(page, index, change),
                Choice::Text(text) => crate::window::copy_text(self.hwnd, &text),
                Choice::Address(address) => drop(velora_core::process::open(None, &address, "")),
            }
        }
    }

    fn below(&self, r: RectF) -> POINT {
        let mut at = POINT { x: r.left as i32, y: (r.bottom + 4.0 * self.s()) as i32 };
        let _ = unsafe { ClientToScreen(self.hwnd, &mut at) };
        at
    }

    fn side_menu(&self, at: RectF) {
        let mut m = Menu::default();
        for side in [Side::Hidden, Side::Thumbs, Side::Outline, Side::Notes, Side::Bookmarks, Side::Sheet] {
            let glyph = if self.side.get() == side { '\u{E73E}' } else { ' ' };
            m.order_with(self, Order::Side(side), glyph);
        }
        m.flyout.separator();
        for mode in [Mode::Continuous, Mode::Single, Mode::Double] {
            let glyph = if self.stage.mode.get() == mode { '\u{E73E}' } else { ' ' };
            m.order_with(self, Order::Pages(mode), glyph);
        }
        self.show_menu(&m, self.below(at));
    }

    fn font_menu(&self, at: RectF) {
        let Some(skin) = self.skin() else { return };
        let there = skin.gfx.font_families();
        let mut m = Menu::default();
        // Those that are asked for the most. All of them would not fit on the screen.
        for name in ["Segoe UI", "Arial", "Calibri", "Cambria", "Consolas", "Courier New", "Georgia", "Segoe Print", "Segoe Script", "Tahoma", "Times New Roman", "Trebuchet MS", "Verdana"] {
            if there.iter().any(|f| f == name) {
                m.add(Choice::Family(name.into()), if self.letters_now().family == name { '\u{E73E}' } else { ' ' }, name);
            }
        }
        let pop = self.pop.get();
        self.show_menu(&m, self.below(at));
        self.pop.set(pop);
    }

    fn open_with_menu(&self, m: &mut Menu) {
        let Some(path) = self.file() else { return };
        let mut inner = Flyout::new();
        for (n, o) in velora_core::openers::of(&path).iter().enumerate().filter(|(_, o)| o.name != "Preview") {
            m.list.push(Choice::With(path.clone(), n));
            inner.item(m.list.len() as u32, '\u{E7AC}', &o.name);
        }
        m.flyout.submenu(Order::OpenWith.glyph(), Order::OpenWith.name(), inner);
    }

    fn more_menu(&self, at: RectF) {
        let mut m = Menu::default();
        m.orders(self, &[Order::Open, Order::Save, Order::SaveAs, Order::Export, Order::Print]);
        m.flyout.separator();
        self.open_with_menu(&mut m);
        m.orders(self, &[Order::Reveal, Order::CopyFile, Order::Trash]);
        m.flyout.separator();
        let undo = |order: Order, what: Option<&'static str>| what.map_or(order.name().to_owned(), |w| format!("{} {w}", order.name()));
        let (undoes, redoes) = {
            let story = self.story.borrow();
            (story.undoes(), story.redoes())
        };
        m.named(self, Order::Undo, &undo(Order::Undo, undoes));
        m.named(self, Order::Redo, &undo(Order::Redo, redoes));
        m.sub(self, '\u{E7C3}', tr("View", "Ver"), &[
            Order::Actual, Order::Fit, Order::Width, Order::ZoomArea, Order::Loupe, Order::FullScreen, Order::Slideshow, Order::Side(Side::Sheet),
        ]);
        m.sub(self, '\u{E8AD}', tr("Go", "Ir"), &[Order::Next, Order::Previous, Order::First, Order::Last, Order::GoTo, Order::Back, Order::Forward, Order::Bookmark]);
        if self.is_pdf() {
            m.sub(self, '\u{E7C3}', tr("Pages", "Páginas"), &[Order::InsertFile, Order::InsertBlank, Order::Extract, Order::RotateLeft, Order::RotateRight, Order::Crop, Order::Delete]);
        } else {
            m.sub(self, '\u{E91B}', tr("Picture", "Imagen"), &[Order::RotateLeft, Order::RotateRight, Order::FlipAcross, Order::FlipDown, Order::Crop, Order::Size, Order::Colours, Order::Use(Tool::Alpha)]);
        }
        m.flyout.separator();
        m.orders(self, &[Order::Inspector, Order::Settings, Order::Close]);
        self.show_menu(&m, self.below(RectF { left: at.left - 160.0 * self.s(), ..at }));
    }

    pub fn context_menu(&self, p: Point, at: POINT) {
        if self.card.borrow().is_some() || self.is_empty() {
            return;
        }
        self.pop.set(None);
        let mut m = Menu::default();
        let areas = self.areas();
        let on_side = areas.side.filter(|_| self.side.get() == Side::Thumbs).is_some_and(|r| contains(&r, p.0, p.1)) || self.side.get() == Side::Sheet && contains(&areas.stage, p.0, p.1);
        if on_side {
            let Some(index) = self.thumb_at(p) else { return };
            let page = self.page(index).map_or(0, |p| p.id);
            if !self.picked.borrow().contains(&page) {
                self.picked.replace([page].into());
                self.picked_last.set(Some(index));
            }
            m.orders(self, &[Order::RotateLeft, Order::RotateRight]);
            if self.is_pdf() {
                m.flyout.separator();
                m.orders(self, &[Order::InsertFile, Order::InsertBlank, Order::Extract]);
            }
            m.flyout.separator();
            m.orders(self, &[Order::Delete]);
            return self.show_menu(&m, at);
        }
        if !contains(&areas.stage, p.0, p.1) {
            return;
        }
        let Some((page, base)) = self.base_at(p) else { return };
        // As with the left button, what is under the pointer is chosen first.
        let sheet = self.page(page);
        let reach = 5.0 * self.s() / self.stage.zoom().max(0.01);
        let mark = sheet.as_ref().and_then(|s| self.marks(s).iter().rposition(|m| m.is_at(base, reach)));
        if let Some(index) = mark {
            self.end_typing();
            self.clear();
            self.chosen.set(Some((page, index)));
            m.orders(self, &[Order::Copy, Order::Delete]);
            if self.chosen_mark().is_some_and(|m| matches!(m.form, Form::Highlight | Form::Note)) {
                m.flyout.separator();
                PENS.into_iter().for_each(|(t, name)| m.add(Choice::Act(Action::NoteTint(t)), '\u{E91F}', tr(name.0, name.1)));
            }
            return self.show_menu(&m, at);
        }
        if let Some(index) = self.remark_at(page, base) {
            self.clear();
            self.remark.set(Some((page, index)));
            m.orders(self, &[Order::Delete]);
            m.flyout.separator();
            PENS.into_iter().for_each(|(t, name)| m.add(Choice::Remark(page, index, Change::Tint(t)), '\u{E91F}', tr(name.0, name.1)));
            return self.show_menu(&m, at);
        }
        let link = sheet.as_ref().and_then(|s| self.content(s)).and_then(|c| c.links.iter().rfind(|l| inside(&l.area, base)).map(|l| l.to.clone()));
        if let Some(crate::pdf::Target::Address(address)) = link {
            m.add(Choice::Address(address.clone()), '\u{E774}', tr("Open the link", "Abrir el enlace"));
            m.add(Choice::Text(address), '\u{E71B}', tr("Copy the address", "Copiar la dirección"));
            m.flyout.separator();
        }
        let selected = self.selected_text();
        if let Some(text) = selected.filter(|t| !t.is_empty()) {
            m.orders(self, &[Order::Copy, Order::OnText(Form::Highlight), Order::OnText(Form::Underline), Order::OnText(Form::Strike)]);
            let short: String = text.split_whitespace().take(12).collect::<Vec<_>>().join(" ");
            let query: String = short.chars().map(|c| if c.is_alphanumeric() { c } else { '+' }).collect();
            m.add(Choice::Address(format!("https://www.google.com/search?q={query}")), '\u{E774}', tr("Search the web", "Buscar en la web"));
        } else if self.area.get().is_some() {
            m.orders(self, &[Order::Copy, Order::Crop, Order::ZoomArea]);
        } else {
            m.orders(self, &[Order::Copy, Order::Paste, Order::SelectAll]);
            m.flyout.separator();
            m.orders(self, &[Order::RotateLeft, Order::RotateRight, Order::Actual, Order::Fit]);
            m.flyout.separator();
            if self.is_pdf() {
                m.orders(self, &[Order::Bookmark]);
            }
            m.orders(self, &[Order::Reveal, Order::Inspector]);
        }
        self.show_menu(&m, at);
    }
}

#[derive(Clone)]
enum Choice {
    Do(Order),
    Act(Action),
    With(std::path::PathBuf, usize),
    Family(String),
    Remark(usize, usize, Change),
    Text(String),
    Address(String),
}

/// A menu, with what each of its options does.
#[derive(Default)]
struct Menu {
    flyout: Flyout,
    list: Vec<Choice>,
}

impl Menu {
    fn add(&mut self, choice: Choice, glyph: char, name: &str) {
        self.list.push(choice);
        self.flyout.item(self.list.len() as u32, glyph, name);
    }

    fn order_with(&mut self, w: &Window, order: Order, glyph: char) {
        self.add(Choice::Do(order), glyph, order.name());
        self.flyout.hint(&order.keys()).when(w.can(order));
    }

    fn orders(&mut self, w: &Window, list: &[Order]) {
        list.iter().for_each(|o| self.order_with(w, *o, o.glyph()));
    }

    fn named(&mut self, w: &Window, order: Order, name: &str) {
        self.add(Choice::Do(order), order.glyph(), name);
        self.flyout.hint(&order.keys()).when(w.can(order));
    }

    fn sub(&mut self, w: &Window, glyph: char, name: &str, list: &[Order]) {
        let mut inner = Flyout::new();
        for o in list {
            self.list.push(Choice::Do(*o));
            inner.item(self.list.len() as u32, o.glyph(), o.name()).hint(&o.keys()).when(w.can(*o));
        }
        self.flyout.submenu(glyph, name, inner);
    }
}

fn hint_of(order: Order) -> String {
    let keys = order.keys();
    if keys.is_empty() { order.name().to_owned() } else { format!("{} ({keys})", order.name()) }
}

/// A shape as its own symbol.
fn shape_symbol(c: &Canvas, ui: &Ui, form: Form, r: RectF, tint: Color) {
    let s = ui.s;
    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (w, h) = if matches!(form, Form::Star | Form::Line | Form::Arrow) { (15.0 * s, 15.0 * s) } else { (18.0 * s, 14.0 * s) };
    let byte = |v: f32| (v * 255.0).round() as u8;
    let mut mark = Mark { to: (x + w / 2.0, y + h / 2.0), width: 1.4 * s, line: Some([byte(tint.r), byte(tint.g), byte(tint.b), byte(tint.a)]), ..Mark::new(form, (x - w / 2.0, y - h / 2.0)) };
    if form.is_line() {
        (mark.from, mark.to) = ((x - w / 2.0, y + h / 2.0), (x + w / 2.0, y - h / 2.0));
    }
    if form == Form::Arrow {
        mark.width = 1.2 * s;
    }
    let _ = mark.paint(c, ui.gfx);
}

/// The mark of a page that wants to be found again.
fn ribbon(c: &Canvas, r: RectF) {
    let x = (r.left + r.right) / 2.0;
    let points = [(r.left, r.top), (r.right, r.top), (r.right, r.bottom), (x, r.bottom - (r.right - r.left) * 0.42), (r.left, r.bottom)];
    let _ = velora_core::ink::polygon(c, &points, Color::rgb(0xE5, 0x39, 0x35));
}

/// Something that was found with what is said around it.
fn around_words(letters: &[crate::pdf::Letter], a: usize, b: usize) -> String {
    let from = a.saturating_sub(18);
    // From the start of a word.
    let from = if from == 0 { 0 } else { letters[from..a].iter().position(|l| l.letter.is_whitespace()).map_or(a, |i| from + i + 1) };
    let to = (b + 40).min(letters.len());
    let text: String = letters[from..to].iter().map(|l| if l.letter.is_control() { ' ' } else { l.letter }).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if from > 0 { format!("…{text}") } else { text }
}

/// A mask of what will be erased, in red.
pub fn stained(mask: &[bool], w: u32, h: u32) -> gfx::Pixels {
    let data = mask.iter().flat_map(|m| if *m { [40, 20, 130, 140] } else { [0; 4] }).collect();
    gfx::Pixels { width: w, height: h, data }
}

/// The title and the words of a language, for lists that Windows does not translate.
pub fn fact_name(tag: &str) -> &'static str {
    match tag {
        "Title" => tr("Title", "Título"),
        "Author" => tr("Author", "Autor"),
        "Subject" => tr("Subject", "Asunto"),
        "Keywords" => tr("Keywords", "Palabras clave"),
        "Creator" => tr("Made with", "Creado con"),
        "Producer" => tr("PDF made by", "PDF hecho por"),
        "CreationDate" => tr("Created", "Creado"),
        "ModDate" => tr("Changed", "Modificado"),
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::written;

    #[test]
    fn what_is_found_is_shown_with_whole_words() {
        let l = written("una frase bastante larga para que haya algo antes y despues de lo que se busca aqui");
        let at = "una frase bastante larga para que haya ".len();
        let text = around_words(&l, at, at + 4);
        assert!(text.starts_with("…para que haya algo antes") || text.starts_with("…que haya algo antes"), "{text}");
        assert_eq!(around_words(&written("algo"), 0, 4), "algo");
    }

    #[test]
    fn only_what_will_be_erased_is_stained() {
        assert_eq!(stained(&[true, false], 2, 1).data[7], 0);
    }
}
