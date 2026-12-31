//! The note on its paper: how much each thing takes, how it is drawn, and what is under the mouse.

use crate::document::{Block, Document, Line, Place, Style};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use velora_core::gfx::{self, Bitmap, Canvas, Font, Gfx, RectF, TextLayout, rect};
use velora_core::theme::{Color, Theme};
use velora_core::ui::inset;
use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{BOOL, Interface, Result};

/// The colours of the highlighter, as they are seen over the paper.
pub const MARKS: [(u8, u8, u8); 5] = [(0xF6, 0xC3, 0x44), (0xF5, 0x8F, 0xB4), (0xF2, 0x9A, 0x4A), (0x5C, 0xD6, 0xB0), (0x6F, 0xB2, 0xFF)];

pub fn mark_color(mark: u8) -> Color {
    let (r, g, b) = MARKS[(mark.max(1) as usize - 1) % MARKS.len()];
    Color::rgb(r, g, b)
}

struct Laid {
    layout: TextLayout,
    height: f32,
}

/// Where a block is, from the top of the paper.
#[derive(Clone, Debug, Default)]
struct Seat {
    top: f32,
    height: f32,
    /// Of the rows of a table, from its own top, with where the last one ends.
    rows: Vec<f32>,
}

struct Kinds {
    title: Font,
    heading: Font,
    subheading: Font,
    body: Font,
    mono: Font,
    symbols: Font,
}

pub struct Paper {
    fonts: RefCell<Option<Kinds>>,
    laid: RefCell<HashMap<(u64, u32), Rc<Laid>>>,
    seats: RefCell<Vec<Seat>>,
    /// Of the text, in pixels, and the scale of the screen.
    size: std::cell::Cell<(f32, f32)>,
    width: std::cell::Cell<f32>,
}

impl Default for Paper {
    fn default() -> Self {
        Self { fonts: RefCell::default(), laid: RefCell::default(), seats: RefCell::default(), size: (15.0, 1.0).into(), width: 0.0.into() }
    }
}

/// What the paper shows besides the note.
pub struct Ink<'a> {
    pub theme: &'a Theme,
    pub focused: bool,
    /// The cursor is seen now.
    pub lit: bool,
    /// Places that were looked for, and which one is the current.
    pub found: &'a [(Place, usize)],
    pub current: Option<usize>,
    pub pictures: &'a dyn Fn(&str) -> Option<Bitmap>,
    /// Name, size and icon of a file.
    pub file: &'a dyn Fn(&str) -> (String, Option<Bitmap>),
    /// The part of the paper that is seen.
    pub seen: Range<f32>,
}

const CELL: (f32, f32) = (9.0, 6.0);
const FILE: (f32, f32) = (320.0, 56.0);

/// The pieces of the screen that a part of a text takes.
fn pieces(layout: &TextLayout, part: Range<usize>) -> Vec<RectF> {
    let mut out = vec![DWRITE_HIT_TEST_METRICS::default(); 16];
    let mut count = 0;
    unsafe {
        let ask = |out: &mut Vec<DWRITE_HIT_TEST_METRICS>, count: &mut u32| layout.HitTestTextRange(part.start as u32, part.len() as u32, 0.0, 0.0, Some(out), count);
        if ask(&mut out, &mut count).is_err() && count as usize > out.len() {
            out.resize(count as usize, Default::default());
            let _ = ask(&mut out, &mut count);
        }
    }
    out.into_iter().take(count as usize).map(|m| rect(m.left, m.top, m.width, m.height)).collect()
}

impl Paper {
    pub fn dress(&self, gfx: &Gfx, theme: &Theme, size: f32, scale: f32) -> Result<()> {
        let px = size * scale;
        let text = &theme.fonts.text;
        let make = |px: f32, weight, spacing| gfx.reading_font(text, px, weight, spacing);
        let mono = ["Cascadia Mono", "Consolas"].into_iter().find(|f| gfx.face(f, gfx::REGULAR, false).is_some()).unwrap_or("Consolas");
        self.fonts.replace(Some(Kinds {
            title: make(px * 1.8, gfx::SEMIBOLD, 1.3)?,
            heading: make(px * 1.42, gfx::SEMIBOLD, 1.35)?,
            subheading: make(px * 1.16, gfx::SEMIBOLD, 1.4)?,
            body: make(px, gfx::REGULAR, 1.5)?,
            mono: gfx.reading_font(mono, px * 0.92, gfx::REGULAR, 1.5)?,
            symbols: gfx.font(&theme.fonts.icons, px * 0.72, gfx::SEMIBOLD)?,
        }));
        self.laid.borrow_mut().clear();
        self.size.set((px, scale));
        Ok(())
    }

    fn em(&self) -> f32 {
        self.size.get().0
    }

    fn scale(&self) -> f32 {
        self.size.get().1
    }

    /// From the left of the paper to the text of a line.
    fn aside(&self, style: Style, level: u8) -> f32 {
        let em = self.em();
        match style {
            Style::Quote => em * 1.1,
            Style::Mono => em * 0.8,
            s if s.is_list() => em * (1.75 + 1.6 * level as f32),
            _ => 0.0,
        }
        .round()
    }

    fn above(&self, style: Style) -> f32 {
        let em = self.em();
        (match style {
            Style::Title => 0.2,
            Style::Heading => 0.9,
            Style::Subheading => 0.6,
            Style::Mono | Style::Quote => 0.0,
            _ => 0.12,
        } * em)
            .round()
    }

    fn lay(&self, gfx: &Gfx, line: &Line, width: f32) -> Option<Rc<Laid>> {
        let key = (line.stamp, width.max(1.0) as u32);
        if let Some(known) = self.laid.borrow().get(&key) {
            return Some(known.clone());
        }
        let fonts = self.fonts.borrow();
        let fonts = fonts.as_ref()?;
        let font = match line.style {
            Style::Title => &fonts.title,
            Style::Heading => &fonts.heading,
            Style::Subheading => &fonts.subheading,
            Style::Mono => &fonts.mono,
            _ => &fonts.body,
        };
        // Without anything it is still as tall as a line.
        let empty = [b' ' as u16];
        let units = if line.is_empty() { &empty[..] } else { line.units() };
        let layout = unsafe { gfx.dwrite.CreateTextLayout(units, font, width.max(1.0), 1.0e6).ok()? };
        for (r, look) in line.runs() {
            let range = DWRITE_TEXT_RANGE { startPosition: r.start as u32, length: r.len() as u32 };
            unsafe {
                if look.bold {
                    let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
                }
                if look.italic {
                    let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                }
                if look.underline || look.link > 0 {
                    let _ = layout.SetUnderline(true, range);
                }
                if look.strike {
                    let _ = layout.SetStrikethrough(true, range);
                }
            }
        }
        for (r, _) in line.addresses() {
            let _ = unsafe { layout.SetUnderline(true, DWRITE_TEXT_RANGE { startPosition: r.start as u32, length: r.len() as u32 }) };
        }
        let height = gfx::measure(&layout).1.ceil();
        let laid = Rc::new(Laid { layout, height });
        let mut all = self.laid.borrow_mut();
        // Those of what has been changed since are not needed any more.
        if all.len() > 4000 {
            all.clear();
        }
        all.insert(key, laid.clone());
        Some(laid)
    }

    fn picture_size(&self, (w, h): (u32, u32), much: f32) -> (f32, f32) {
        let natural = w as f32 * self.scale();
        let wide = (self.width.get() * much).min(natural.max(self.width.get() * 0.1)).max(24.0);
        (wide.round(), (wide * h as f32 / w.max(1) as f32).round())
    }

    /// Puts everything in its place. Returns how long the paper is.
    pub fn arrange(&self, gfx: &Gfx, document: &Document, width: f32) -> f32 {
        self.width.set(width);
        let (s, em) = (self.scale(), self.em());
        let mut seats = Vec::with_capacity(document.blocks().len());
        let mut y = 0.0;
        for block in document.blocks() {
            let mut seat = Seat { top: y, ..Seat::default() };
            seat.height = match &**block {
                Block::Line(line) => {
                    let above = if y > 0.0 { self.above(line.style) } else { 0.0 };
                    seat.top += above;
                    y += above;
                    self.lay(gfx, line, width - self.aside(line.style, line.level)).map_or(em, |l| l.height)
                }
                Block::Table(t) => {
                    seat.top += em * 0.4;
                    y += em * 0.4;
                    let each = width / t.columns as f32;
                    let mut at = 0.0;
                    for row in t.cells.chunks(t.columns) {
                        seat.rows.push(at);
                        let tall = row.iter().filter_map(|c| Some(self.lay(gfx, c, each - 2.0 * CELL.0 * s)?.height)).fold(em, f32::max);
                        at += (tall + 2.0 * CELL.1 * s).round();
                    }
                    seat.rows.push(at);
                    y += em * 0.4;
                    at
                }
                Block::Picture(_, size, much) => {
                    seat.top += em * 0.4;
                    y += em * 0.8;
                    self.picture_size(*size, *much).1
                }
                Block::File(_) => {
                    seat.top += em * 0.3;
                    y += em * 0.6;
                    (FILE.1 * s).round()
                }
            };
            y += seat.height;
            seats.push(seat);
        }
        self.seats.replace(seats);
        y
    }

    /// Where the text of a line begins, and how wide it is.
    fn text_place(&self, document: &Document, p: Place) -> Option<(f32, f32, f32)> {
        let seats = self.seats.borrow();
        let seat = seats.get(p.block)?;
        let s = self.scale();
        match &**document.blocks().get(p.block)? {
            Block::Line(line) => {
                let aside = self.aside(line.style, line.level);
                Some((aside, seat.top, self.width.get() - aside))
            }
            Block::Table(t) => {
                let each = self.width.get() / t.columns as f32;
                let (row, column) = (p.cell / t.columns, p.cell % t.columns);
                Some((column as f32 * each + CELL.0 * s, seat.top + seat.rows.get(row)? + CELL.1 * s, each - 2.0 * CELL.0 * s))
            }
            _ => None,
        }
    }

    pub fn object_rect(&self, document: &Document, block: usize) -> Option<RectF> {
        let seats = self.seats.borrow();
        let seat = seats.get(block)?;
        match &**document.blocks().get(block)? {
            Block::Picture(_, size, much) => {
                let (w, h) = self.picture_size(*size, *much);
                Some(rect(0.0, seat.top, w, h))
            }
            Block::File(_) => Some(rect(0.0, seat.top, (FILE.0 * self.scale()).min(self.width.get()), seat.height)),
            Block::Table(_) => Some(rect(0.0, seat.top, self.width.get(), seat.height)),
            Block::Line(_) => None,
        }
    }

    /// The place of the text nearest to a point of the paper.
    pub fn hit(&self, gfx: &Gfx, document: &Document, x: f32, y: f32) -> Place {
        let seats = self.seats.borrow();
        let block = seats.iter().position(|seat| y < seat.top + seat.height + self.em() * 0.1).unwrap_or(seats.len().saturating_sub(1));
        let Some(seat) = seats.get(block) else { return Place::default() };
        let mut p = Place::new(block, 0);
        match &*document.blocks()[block] {
            Block::Table(t) => {
                let row = seat.rows.windows(2).position(|r| y < seat.top + r[1]).unwrap_or(t.rows().saturating_sub(1));
                let column = ((x / (self.width.get() / t.columns as f32)).max(0.0) as usize).min(t.columns - 1);
                p.cell = row * t.columns + column;
            }
            Block::Line(_) => {}
            _ => {
                let wide = self.object_rect(document, block).map_or(1.0, |r| r.right);
                p.at = (x > wide / 2.0) as usize;
                return p;
            }
        }
        drop(seats);
        let (Some(line), Some((left, top, width))) = (document.line(p), self.text_place(document, p)) else { return p };
        let Some(laid) = self.lay(gfx, line, width) else { return p };
        let (mut trailing, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        // Above the first line is the first line, and not what is before it.
        let y = (y - top).clamp(0.0, (laid.height - 1.0).max(0.0));
        if unsafe { laid.layout.HitTestPoint(x - left, y, &mut trailing, &mut inside, &mut m) }.is_ok() {
            p.at = m.textPosition as usize + if trailing.as_bool() { m.length as usize } else { 0 };
        }
        // At the end of a line that goes on in the next, the cursor stays in the one that was clicked.
        document.within(p)
    }

    /// Whether a point is over the text itself, and not at its side.
    pub fn is_over_text(&self, gfx: &Gfx, document: &Document, x: f32, y: f32) -> Option<Place> {
        let p = self.hit(gfx, document, x, y);
        let (left, top, width) = self.text_place(document, p)?;
        let laid = self.lay(gfx, document.line(p)?, width)?;
        let (mut trailing, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        unsafe { laid.layout.HitTestPoint(x - left, y - top, &mut trailing, &mut inside, &mut m).ok()? };
        inside.as_bool().then_some(Place { at: m.textPosition as usize, ..p })
    }

    pub fn caret(&self, gfx: &Gfx, document: &Document, p: Place) -> RectF {
        let s = self.scale();
        let wide = (1.5 * s).round().max(1.0);
        if let Some(r) = self.object_rect(document, p.block)
            && document.table(p).is_none()
        {
            return rect(if p.at == 0 { r.left - 3.0 * s } else { r.right + 2.0 * s }, r.top, wide, r.bottom - r.top);
        }
        let (Some(line), Some((left, top, width))) = (document.line(p), self.text_place(document, p)) else { return RectF::default() };
        let Some(laid) = self.lay(gfx, line, width) else { return RectF::default() };
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        let at = if line.is_empty() { 0 } else { p.at };
        let _ = unsafe { laid.layout.HitTestTextPosition(at as u32, false, &mut x, &mut y, &mut m) };
        rect((left + x).round(), top + y, wide, m.height)
    }

    /// The same column in the line above or below, which may be in another block.
    pub fn vertical(&self, gfx: &Gfx, document: &Document, p: Place, x: f32, down: bool) -> Place {
        let here = self.caret(gfx, document, p);
        let step = 4.0 * self.scale();
        let long = self.seats.borrow().last().map_or(0.0, |s| s.top + s.height);
        let mut y = if down { here.bottom + step } else { here.top - step };
        // Through the air between blocks, until something else is found.
        while y > 0.0 && y < long {
            let to = self.hit(gfx, document, x, y);
            let there = self.caret(gfx, document, to);
            if to != p && (if down { there.top > here.top + 1.0 } else { there.top < here.top - 1.0 }) {
                return to;
            }
            y += if down { step * 2.0 } else { -step * 2.0 };
        }
        if down { document.end() } else { Place::default() }
    }

    /// The beginning or the end of the line that is seen, which may be only a part of a paragraph.
    pub fn edge(&self, gfx: &Gfx, document: &Document, p: Place, end: bool) -> Place {
        if document.line(p).is_none() {
            return Place { at: end as usize, ..p };
        }
        let r = self.caret(gfx, document, p);
        let Some((left, _, width)) = self.text_place(document, p) else { return p };
        let to = self.hit(gfx, document, if end { left + width + 1000.0 } else { left - 1.0 }, (r.top + r.bottom) / 2.0);
        let to = Place { block: p.block, cell: p.cell, at: to.at };
        // The space that breaks a line belongs to it.
        let broken = end && document.line(p).is_some_and(|l| to.at < l.len() && self.caret(gfx, document, to).top > r.top + 1.0);
        if broken { Place { at: to.at.saturating_sub(1), ..to } } else { to }
    }

    /// The circle of a line that can be marked as done.
    fn circle(&self, line: &Line, top: f32) -> RectF {
        let em = self.em();
        let side = (em * 1.16).round();
        let left = self.aside(line.style, line.level) - em * 1.75 + em * 0.12;
        rect(left.round(), (top + (em * 1.5 - side) / 2.0).round(), side, side)
    }

    pub fn check_at(&self, document: &Document, x: f32, y: f32) -> Option<usize> {
        let seats = self.seats.borrow();
        let block = seats.iter().position(|seat| y >= seat.top && y < seat.top + seat.height)?;
        match &*document.blocks()[block] {
            Block::Line(line) if matches!(line.style, Style::Check(_)) => {
                let r = inset(self.circle(line, seats[block].top), -4.0 * self.scale(), -4.0 * self.scale());
                gfx::contains(&r, x, y).then_some(block)
            }
            _ => None,
        }
    }

    /// Something that is not text, under a point.
    pub fn object_at(&self, document: &Document, x: f32, y: f32) -> Option<usize> {
        (0..document.blocks().len()).find(|i| {
            matches!(*document.blocks()[*i], Block::Picture(..) | Block::File(_)) && self.object_rect(document, *i).is_some_and(|r| gfx::contains(&r, x, y))
        })
    }

    /// The corner that changes the size of a picture.
    pub fn grip_at(&self, document: &Document, x: f32, y: f32) -> Option<usize> {
        let s = self.scale();
        self.object_at(document, x, y).filter(|i| {
            matches!(*document.blocks()[*i], Block::Picture(..)) && self.object_rect(document, *i).is_some_and(|r| x > r.right - 16.0 * s && y > r.bottom - 16.0 * s)
        })
    }

    /// `at` is where the corner of the paper is.
    pub fn draw(&self, gfx: &Gfx, c: &Canvas, document: &Document, at: (f32, f32), ink: &Ink) {
        let (s, em) = (self.scale(), self.em());
        let colors = &ink.theme.colors;
        let brush = |color: Color| -> Option<ID2D1SolidColorBrush> {
            let brush = c.brush(color);
            // The canvas has a single one: these have to last.
            let value = unsafe { brush.GetColor() };
            unsafe { c.dc.CreateSolidColorBrush(&value, None).ok() }
        };
        let (accent, faint) = (brush(colors.accent), brush(colors.text_secondary));
        let seats = self.seats.borrow();
        let (first, last) = document.span.ends();
        let chosen = !document.span.is_empty();
        let selection = colors.accent.faded(if ink.focused { 0.32 } else { 0.16 });
        let text = |line: &Line, p: Place, left: f32, top: f32, width: f32, color: Color| {
            let Some(laid) = self.lay(gfx, line, width) else { return };
            for (r, look) in line.runs().into_iter().filter(|(_, l)| l.mark > 0) {
                for piece in pieces(&laid.layout, r) {
                    let r = RectF { left: left + piece.left, top: top + piece.top + piece_air(&piece, em), right: left + piece.right, bottom: top + piece.bottom - piece_air(&piece, em) };
                    c.fill_round(r, 3.0 * s, mark_color(look.mark).faded(0.42));
                }
            }
            for (i, (found, long)) in ink.found.iter().enumerate().filter(|(_, (f, _))| (f.block, f.cell) == (p.block, p.cell)) {
                for piece in pieces(&laid.layout, found.at..found.at + long) {
                    let r = RectF { left: left + piece.left, top: top + piece.top, right: left + piece.right, bottom: top + piece.bottom };
                    c.fill_round(r, 3.0 * s, Color::rgb(0xF6, 0xC3, 0x44).faded(if ink.current == Some(i) { 0.75 } else { 0.32 }));
                }
            }
            if chosen {
                let part = document.part_of(p);
                // The end of a line that goes on being chosen in the next one is seen too.
                let goes_on = (first.block, first.cell) <= (p.block, p.cell) && (p.block, p.cell) < (last.block, last.cell) && document.table(p).is_none();
                let mut all = if part.is_empty() { Vec::new() } else { pieces(&laid.layout, part.clone()) };
                if goes_on && part.end >= line.len() {
                    let end = self.caret(gfx, document, Place { at: line.len(), ..p });
                    all.push(rect(end.left - left, end.top - at_top(&seats, p), 0.45 * em, end.bottom - end.top));
                }
                for piece in all {
                    c.fill(RectF { left: left + piece.left, top: top + piece.top, right: left + piece.right, bottom: top + piece.bottom }, selection);
                }
            }
            if line.is_empty() {
                return;
            }
            let whole = DWRITE_TEXT_RANGE { startPosition: 0, length: line.len() as u32 };
            unsafe {
                let _ = laid.layout.SetDrawingEffect(None, whole);
                let paint = |r: Range<usize>, with: &Option<ID2D1SolidColorBrush>| {
                    if let Some(effect) = with.as_ref().and_then(|b| b.cast::<windows::core::IUnknown>().ok()) {
                        let _ = laid.layout.SetDrawingEffect(&effect, DWRITE_TEXT_RANGE { startPosition: r.start as u32, length: r.len() as u32 });
                    }
                };
                if line.style == Style::Check(true) {
                    paint(0..line.len(), &faint);
                }
                line.runs().into_iter().filter(|(_, l)| l.link > 0).for_each(|(r, _)| paint(r, &accent));
                line.addresses().into_iter().for_each(|(r, _)| paint(r, &accent));
                line.tags().into_iter().for_each(|(r, _)| paint(r, &accent));
            }
            c.text(&laid.layout, left, top, color);
        };
        // Lines of code go on a common ground.
        let mut i = 0;
        while i < seats.len() {
            let is_mono = |i: usize| matches!(document.blocks().get(i).map(|b| &**b), Some(Block::Line(l)) if l.style == Style::Mono);
            if is_mono(i) {
                let from = i;
                while is_mono(i + 1) {
                    i += 1;
                }
                let r = rect(at.0, at.1 + seats[from].top - 4.0 * s, self.width.get(), seats[i].top + seats[i].height - seats[from].top + 8.0 * s);
                c.fill_round(r, 6.0 * s, colors.text.faded(0.06));
            }
            i += 1;
        }
        for (i, block) in document.blocks().iter().enumerate() {
            let seat = &seats[i];
            if seat.top + seat.height < ink.seen.start || seat.top > ink.seen.end {
                continue;
            }
            let top = at.1 + seat.top;
            match &**block {
                Block::Line(line) => {
                    let aside = self.aside(line.style, line.level);
                    self.sign(gfx, c, document, i, line, (at.0, at.1), seat.top, ink);
                    let color = if line.style == Style::Quote { colors.text_secondary } else { colors.text };
                    text(line, Place::new(i, 0), at.0 + aside, top, self.width.get() - aside, color);
                }
                Block::Table(t) => {
                    let each = self.width.get() / t.columns as f32;
                    let thin = s.floor().max(1.0);
                    let line = colors.text.faded(0.2);
                    let whole = rect(at.0, top, self.width.get(), seat.height);
                    if t.rows() > 1 {
                        c.fill(RectF { bottom: top + seat.rows[1], ..whole }, colors.text.faded(0.05));
                    }
                    if chosen {
                        // Cells that are chosen whole are filled.
                        for cell in 0..t.cells.len() {
                            let p = Place { block: i, cell, at: 0 };
                            let inside = (first.block, first.cell) <= (i, cell) && (i, cell) <= (last.block, last.cell) && (first.block, first.cell) != (last.block, last.cell);
                            if inside {
                                let (row, column) = (cell / t.columns, cell % t.columns);
                                c.fill(RectF { left: at.0 + column as f32 * each, top: top + seat.rows[row], right: at.0 + (column + 1) as f32 * each, bottom: top + seat.rows[row + 1] }, selection.faded(0.6));
                            }
                            let _ = p;
                        }
                    }
                    for x in 0..=t.columns {
                        c.fill(rect((at.0 + x as f32 * each).round() - if x == t.columns { thin } else { 0.0 }, top, thin, seat.height), line);
                    }
                    for y in &seat.rows {
                        c.fill(rect(at.0, (top + y).round(), self.width.get(), thin), line);
                    }
                    for (cell, l) in t.cells.iter().enumerate() {
                        let p = Place { block: i, cell, at: 0 };
                        if let Some((x, y, width)) = self.text_place(document, p) {
                            text(l, p, at.0 + x, at.1 + y, width, colors.text);
                        }
                    }
                }
                Block::Picture(file, ..) => {
                    let Some(r) = self.object_rect(document, i) else { continue };
                    let r = RectF { left: at.0 + r.left, top: at.1 + r.top, right: at.0 + r.right, bottom: at.1 + r.bottom };
                    match (ink.pictures)(file) {
                        Some(picture) => c.image_round(&picture, r, 6.0 * s),
                        None => c.fill_round(r, 6.0 * s, colors.text.faded(0.06)),
                    }
                    if chosen && first <= Place::new(i, 0) && last >= Place::new(i, 1) {
                        c.fill_round(r, 6.0 * s, selection);
                        c.stroke_round(r, 6.0 * s, 2.0 * s, colors.accent);
                    }
                }
                Block::File(file) => {
                    let Some(r) = self.object_rect(document, i) else { continue };
                    let r = RectF { left: at.0 + r.left, top: at.1 + r.top, right: at.0 + r.right, bottom: at.1 + r.bottom };
                    c.fill_round(r, 8.0 * s, colors.text.faded(0.06));
                    let on = chosen && first <= Place::new(i, 0) && last >= Place::new(i, 1);
                    c.stroke_round(r, 8.0 * s, if on { 2.0 * s } else { s.floor().max(1.0) }, if on { colors.accent } else { colors.stroke });
                    let (detail, icon) = (ink.file)(file);
                    if let Some(icon) = icon {
                        c.image(&icon, rect(r.left + 12.0 * s, r.top + 12.0 * s, 32.0 * s, 32.0 * s), 1.0);
                    }
                    if let Some(fonts) = &*self.fonts.borrow() {
                        let wide = r.right - r.left - 66.0 * s;
                        for (words, y, color) in [(file.as_str(), 5.0, colors.text), (&detail, 28.0, colors.text_secondary)] {
                            let units: Vec<u16> = words.encode_utf16().collect();
                            if let Ok(layout) = unsafe { gfx.dwrite.CreateTextLayout(&units, &fonts.body, wide, 24.0 * s) } {
                                c.clipped(rect(r.left + 54.0 * s, r.top + y * s, wide, 24.0 * s), || c.text(&layout, r.left + 54.0 * s, r.top + y * s, color));
                            }
                        }
                    }
                }
            }
        }
        drop(seats);
        if ink.focused && ink.lit && !chosen {
            let r = self.caret(gfx, document, document.span.head);
            velora_core::ime::follow(at.0 + r.left, at.1 + r.top, r.bottom - r.top);
            c.fill(RectF { left: at.0 + r.left, top: at.1 + r.top, right: at.0 + r.right, bottom: at.1 + r.bottom }, colors.text);
        }
    }

    /// What goes before the text of a list or a quote.
    #[allow(clippy::too_many_arguments)]
    fn sign(&self, gfx: &Gfx, c: &Canvas, document: &Document, i: usize, line: &Line, at: (f32, f32), top: f32, ink: &Ink) {
        let (s, em) = (self.scale(), self.em());
        let colors = &ink.theme.colors;
        let fonts = self.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else { return };
        let left = at.0 + self.aside(line.style, line.level) - em * 1.75;
        let write = |text: &str, color: Color| {
            let units: Vec<u16> = text.encode_utf16().collect();
            if let Ok(layout) = unsafe { gfx.dwrite.CreateTextLayout(&units, &fonts.body, em * 4.0, em * 2.0) } {
                // At the right of its place, next to the text.
                let wide = gfx::measure(&layout).0;
                c.text(&layout, (left + em * 1.4 - wide).round(), at.1 + top, color);
            }
        };
        match line.style {
            Style::Bullet => {
                let side = (em * 0.34).round();
                let (x, y) = (left + em * 1.0 - side / 2.0, at.1 + top + em * 0.78 - side / 2.0);
                let r = rect(x.round(), y.round(), side, side);
                // Another shape for each level.
                match line.level % 3 {
                    0 => c.fill_round(r, side / 2.0, colors.text),
                    1 => c.stroke_round(r, side / 2.0, s.max(1.0), colors.text),
                    _ => c.fill(r, colors.text),
                }
            }
            Style::Dash => write("–", colors.text),
            Style::Number => {
                let n = document.number(i);
                let say = if line.level % 2 == 1 { format!("{}.", letters(n)) } else { format!("{n}.") };
                write(&say, colors.text_secondary);
            }
            Style::Check(done) => {
                let r = self.circle(line, top);
                let r = RectF { left: at.0 + r.left, top: at.1 + r.top, right: at.0 + r.right, bottom: at.1 + r.bottom };
                let round = (r.right - r.left) / 2.0;
                if done {
                    c.fill_round(r, round, colors.accent);
                    c.text_centred(gfx, "\u{E73E}", &fonts.symbols, r, velora_core::ui::on(colors.accent));
                } else {
                    c.stroke_round(r, round, (1.4 * s).max(1.0), colors.text_secondary);
                }
            }
            Style::Quote => {
                let tall = self.seats.borrow().get(i).map_or(em, |seat| seat.height);
                c.fill_round(rect(at.0 + 2.0 * s, at.1 + top, 3.0 * s, tall), 1.5 * s, colors.accent.faded(0.6));
            }
            _ => {}
        }
    }
}

/// The highlighter is a little lower than the line, which has air above and below.
fn piece_air(piece: &RectF, em: f32) -> f32 {
    ((piece.bottom - piece.top - em * 1.25) / 2.0).max(0.0)
}

fn at_top(seats: &[Seat], p: Place) -> f32 {
    seats.get(p.block).map_or(0.0, |s| s.top)
}

/// a, b, c… z, aa, ab…
fn letters(mut n: usize) -> String {
    let mut out = String::new();
    while n > 0 {
        n -= 1;
        out.insert(0, (b'a' + (n % 26) as u8) as char);
        n /= 26;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper(text: &str) -> (Gfx, Paper, Document) {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let gfx = Gfx::new().unwrap();
        let paper = Paper::default();
        paper.dress(&gfx, &Theme::load(velora_core::theme::Surface::App), 15.0, 1.0).unwrap();
        let document = Document::from_text(text, true);
        paper.arrange(&gfx, &document, 400.0);
        (gfx, paper, document)
    }

    #[test]
    fn the_mouse_and_the_cursor_agree() {
        let (gfx, paper, document) = paper("# Title\n\nSome text here that is long enough to need more than a single line of this paper\n\n- [ ] one\n\n| a | b |\n| --- | --- |\n| c | d |");
        for (p, line) in document.lines() {
            for at in [0, line.len() / 2, line.len()] {
                let p = Place { at, ..p };
                let r = paper.caret(&gfx, &document, p);
                assert_eq!(paper.hit(&gfx, &document, r.left + 0.5, (r.top + r.bottom) / 2.0), p, "{p:?}");
            }
        }
    }

    #[test]
    fn lines_are_walked_up_and_down() {
        let (gfx, paper, document) = paper("# T\n\nabc\n\ndef\n\n| a | b |\n| --- | --- |\n| c | d |");
        let start = Place::new(1, 1);
        let x = paper.caret(&gfx, &document, start).left;
        let down = paper.vertical(&gfx, &document, start, x, true);
        assert_eq!((down.block, down.at), (2, 1));
        assert_eq!(paper.vertical(&gfx, &document, down, x, false), start);
        let table = paper.vertical(&gfx, &document, down, x, true);
        assert_eq!((table.block, table.cell), (3, 0));
        assert_eq!(paper.vertical(&gfx, &document, table, x, true).cell, 2);
        assert_eq!(paper.vertical(&gfx, &document, Place::new(0, 0), 0.0, false), Place::default());
    }

    #[test]
    fn home_and_end_are_those_of_the_line_that_is_seen() {
        let (gfx, paper, document) = paper("one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen");
        let end = paper.edge(&gfx, &document, Place::new(0, 3), true);
        assert!(end.at > 20 && end.at < 95, "{end:?}");
        let last = paper.edge(&gfx, &document, Place::new(0, 90), true);
        assert_eq!(last, document.end());
        let start = paper.edge(&gfx, &document, Place::new(0, 90), false);
        assert!(start.at > end.at && start.at < 90, "{start:?}");
    }

    #[test]
    fn letters_follow_the_alphabet() {
        assert_eq!([1, 26, 27, 52, 53].map(letters), ["a", "z", "aa", "az", "ba"]);
    }
}
