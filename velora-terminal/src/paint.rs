//! Draws the text of a terminal, cell by cell.

use crate::boxes;
use crate::session::State;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell as Square, Flags};
use alacritty_terminal::term::search::Match;
use alacritty_terminal::vte::ansi::{Color as Paint, CursorShape, NamedColor, Rgb};
use std::cell::RefCell;
use std::collections::HashMap;
use velora_core::config::TerminalOptions;
use velora_core::gfx::{self, Canvas, Font, Gfx, RectF, TextLayout, rect};
use velora_core::theme::{Color, TerminalStyle};
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::Result;

/// A character on its own, and its width.
type Measured = (TextLayout, f32);

/// The font and the colours, measured.
pub struct Look {
    /// Regular, bold, italic, and both.
    faces: [Option<IDWriteFontFace>; 4],
    glyphs: RefCell<HashMap<(char, usize), u16>>,
    /// Characters the font does not have, such as emoji, and their width.
    others: RefCell<HashMap<(char, bool), Option<Measured>>>,
    fallback: [Font; 2],
    /// Pixels per em, and of each cell.
    size: f32,
    pub cell: (f32, f32),
    baseline: f32,
    /// Thickness of a thin line.
    line: f32,
    pub scale: f32,
    pub style: TerminalStyle,
}

const BOLD: usize = 1;
const ITALIC: usize = 2;

impl Look {
    pub fn new(gfx: &Gfx, options: &TerminalOptions, style: TerminalStyle, scale: f32, zoom: f32) -> Result<Self> {
        let family = [options.font.as_str(), "Cascadia Mono", "Consolas"]
            .into_iter()
            .find(|f| gfx.face(f, gfx::REGULAR, false).is_some())
            .unwrap_or("Courier New");
        let faces = [(false, false), (true, false), (false, true), (true, true)]
            .map(|(bold, italic)| gfx.face(family, if bold { gfx::SEMIBOLD } else { gfx::REGULAR }, italic));
        let size = (options.font_size * zoom * scale).max(4.0);
        let (mut width, mut ascent, mut descent) = (size * 0.6, size * 0.9, size * 0.25);
        if let Some(face) = &faces[0] {
            unsafe {
                let mut m = DWRITE_FONT_METRICS::default();
                face.GetMetrics(&mut m);
                let em = m.designUnitsPerEm as f32;
                (ascent, descent) = (m.ascent as f32 / em * size, m.descent as f32 / em * size);
                let mut glyph = 0u16;
                let mut g = DWRITE_GLYPH_METRICS::default();
                if face.GetGlyphIndices(&('0' as u32), 1, &mut glyph).is_ok()
                    && face.GetDesignGlyphMetrics(&glyph, 1, &mut g, false).is_ok()
                {
                    width = g.advanceWidth as f32 / em * size;
                }
            }
        }
        // Whole pixels: the text stays sharp, and lines meet.
        let height = ((ascent + descent) * options.line_height.max(1.0)).round().max(4.0);
        let baseline = ((height - ascent - descent) / 2.0 + ascent).round();
        Ok(Self {
            faces,
            glyphs: RefCell::default(),
            others: RefCell::default(),
            fallback: [gfx.font(family, size, gfx::REGULAR)?, gfx.font(family, size, gfx::SEMIBOLD)?],
            size,
            cell: (width.round().max(2.0), height),
            baseline,
            line: (size / 14.0).round().max(1.0),
            scale,
            style,
        })
    }

    /// The glyph of a character, or 0 when the font does not have it.
    fn glyph(&self, c: char, face: usize) -> u16 {
        *self.glyphs.borrow_mut().entry((c, face)).or_insert_with(|| {
            let mut glyph = 0;
            if let Some(face) = &self.faces[face] {
                let _ = unsafe { face.GetGlyphIndices(&(c as u32), 1, &mut glyph) };
            }
            glyph
        })
    }

    fn named(&self, index: usize) -> Color {
        let colors = self.style.colors();
        match index {
            0..=15 => colors[index],
            16..=231 => {
                let level = |v: usize| if v == 0 { 0 } else { 55 + 40 * v as u8 };
                let i = index - 16;
                Color::rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
            }
            232..=255 => {
                let v = 8 + 10 * (index - 232) as u8;
                Color::rgb(v, v, v)
            }
            _ => self.style.text,
        }
    }

    fn resolve(&self, state: &State, color: Paint, bold: bool) -> Color {
        let changed = |i: usize| state.term.colors()[i].map(from_rgb);
        match color {
            Paint::Spec(c) => from_rgb(c),
            Paint::Indexed(i) => changed(i as usize).unwrap_or_else(|| self.named(i as usize)),
            Paint::Named(name) => {
                let index = name as usize;
                match name {
                    NamedColor::Foreground | NamedColor::BrightForeground => changed(NamedColor::Foreground as usize).unwrap_or(self.style.text),
                    NamedColor::DimForeground => self.style.text.faded(0.66),
                    NamedColor::Background => changed(NamedColor::Background as usize).unwrap_or(self.style.background.alpha(1.0)),
                    NamedColor::Cursor => self.style.cursor,
                    // Bold has always meant bright for the first eight.
                    _ if index < 8 => changed(index).unwrap_or_else(|| self.named(index + 8 * bold as usize)),
                    _ if index < 16 => changed(index).unwrap_or_else(|| self.named(index)),
                    _ => self.named(index - NamedColor::DimBlack as usize).faded(0.66),
                }
            }
        }
    }

    /// Text and background of a cell. The background is `None` when it is that of the window.
    fn colors(&self, state: &State, cell: &Square) -> (Color, Option<Color>) {
        let bold = cell.flags.contains(Flags::BOLD);
        let mut text = self.resolve(state, cell.fg, bold);
        let mut back = (cell.bg != Paint::Named(NamedColor::Background)).then(|| self.resolve(state, cell.bg, false));
        if cell.flags.contains(Flags::INVERSE) {
            let below = back.unwrap_or(self.style.background.alpha(1.0));
            (text, back) = (below, Some(text));
        }
        if cell.flags.contains(Flags::DIM) {
            text = text.faded(0.66);
        }
        (text, back)
    }
}

pub fn from_rgb(c: Rgb) -> Color {
    Color::rgb(c.r, c.g, c.b)
}

pub fn to_rgb(c: Color) -> Rgb {
    let byte = |v: f32| (v * 255.0).round() as u8;
    Rgb { r: byte(c.r), g: byte(c.g), b: byte(c.b) }
}

pub struct Scene<'a> {
    pub gfx: &'a Gfx,
    pub look: &'a Look,
    pub state: &'a State,
    /// Where the first cell goes, and where the text must not go past.
    pub area: RectF,
    /// Lines scrolled back. Has a fraction while it moves.
    pub offset: f32,
    pub focused: bool,
    /// Where the cursor is seen, which while it moves is not where it is.
    pub cursor: Option<(f32, f32)>,
    pub lit: bool,
    /// The rest of a command from the history.
    pub ghost: Option<&'a str>,
    pub matches: &'a [Match],
    pub current: Option<usize>,
    pub link: Option<&'a (Point, Point)>,
    /// Whether to show how each command ended.
    pub marks: bool,
}

struct Run {
    glyphs: Vec<u16>,
    advances: Vec<f32>,
    x: f32,
    face: usize,
    color: Color,
}

impl Scene<'_> {
    fn line_top(&self, line: i32) -> f32 {
        let y = self.area.top + (line as f32 + self.offset) * self.look.cell.1;
        if self.offset.fract() == 0.0 { y.round() } else { y }
    }

    pub fn draw(&self, c: &Canvas) {
        let term = &self.state.term;
        let (cw, ch) = self.look.cell;
        let (top, bottom) = (term.topmost_line().0, term.bottommost_line().0);
        let first = ((-self.offset).floor() as i32).max(top);
        let last = (((self.area.bottom - self.area.top) / ch - self.offset).ceil() as i32).min(bottom);
        let selection = term.selection.as_ref().and_then(|s| s.to_range(term));
        let columns = term.columns();
        let outside = RectF { left: self.area.left - 14.0 * self.look.scale, ..self.area };
        c.clipped(outside, || {
            for line in first..=last {
                let y = self.line_top(line);
                let row = &term.grid()[Line(line)];
                // Backgrounds first, in as few pieces as possible.
                let mut piece: Option<(usize, Color)> = None;
                for column in 0..=columns {
                    let back = if column < columns { self.look.colors(self.state, &row[Column(column)]).1 } else { None };
                    if piece.map(|(_, color)| color) == back {
                        continue;
                    }
                    if let Some((from, color)) = piece {
                        c.fill(rect(self.area.left + from as f32 * cw, y, (column - from) as f32 * cw, ch), color);
                    }
                    piece = back.map(|color| (column, color));
                }
                if let Some(range) = &selection {
                    let inside = |column: usize| range.contains(Point::new(Line(line), Column(column)));
                    self.band(c, y, (0..columns).filter(|i| inside(*i)), self.look.style.selection);
                }
                self.words(c, row, y);
                if self.marks
                    && let Some(id) = self.state.prompt_in(Line(line))
                {
                    self.mark(c, id, y);
                }
            }
            for (i, found) in self.matches.iter().enumerate() {
                let (start, end) = (found.start(), found.end());
                if end.line.0 < first || start.line.0 > last {
                    continue;
                }
                let color = self.look.style.yellow.alpha(if self.current == Some(i) { 0.55 } else { 0.24 });
                for line in start.line.0.max(first)..=end.line.0.min(last) {
                    let from = if line == start.line.0 { start.column.0 } else { 0 };
                    let to = if line == end.line.0 { end.column.0 + 1 } else { columns };
                    self.band(c, self.line_top(line), from..to, color);
                }
            }
            if let Some((start, end)) = self.link {
                for line in start.line.0.max(first)..=end.line.0.min(last) {
                    let from = if line == start.line.0 { start.column.0 } else { 0 };
                    let to = if line == end.line.0 { end.column.0 + 1 } else { columns };
                    let y = self.line_top(line) + self.look.baseline + 2.0 * self.look.line;
                    c.fill(rect(self.area.left + from as f32 * cw, y, (to - from) as f32 * cw, self.look.line), self.look.style.text);
                }
            }
            self.caret(c);
        });
    }

    /// Fills the cells of a line that are next to each other.
    fn band(&self, c: &Canvas, y: f32, columns: impl Iterator<Item = usize>, color: Color) {
        let (cw, ch) = self.look.cell;
        let mut piece: Option<(usize, usize)> = None;
        let fill = |(from, to): (usize, usize)| {
            c.fill_round(rect(self.area.left + from as f32 * cw, y, (to - from + 1) as f32 * cw, ch), 2.0 * self.look.scale, color)
        };
        for column in columns {
            match &mut piece {
                Some((_, to)) if *to + 1 == column => *to = column,
                _ => {
                    if let Some(done) = piece.replace((column, column)) {
                        fill(done);
                    }
                }
            }
        }
        if let Some(done) = piece {
            fill(done);
        }
    }

    fn words(&self, c: &Canvas, row: &alacritty_terminal::grid::Row<Square>, y: f32) {
        let (cw, ch) = self.look.cell;
        let mut run = Run { glyphs: Vec::new(), advances: Vec::new(), x: 0.0, face: 0, color: self.look.style.text };
        let flush = |run: &mut Run| {
            if let (Some(face), false) = (&self.look.faces[run.face], run.glyphs.is_empty()) {
                c.glyphs(face, self.look.size, &run.glyphs, &run.advances, (run.x, y + self.look.baseline), run.color);
            }
            run.glyphs.clear();
            run.advances.clear();
        };
        let columns = self.state.term.columns();
        for column in 0..columns {
            let cell = &row[Column(column)];
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let x = self.area.left + column as f32 * cw;
            let wide = if cell.flags.contains(Flags::WIDE_CHAR) { 2.0 * cw } else { cw };
            let hidden = cell.flags.contains(Flags::HIDDEN);
            let blank = hidden || matches!(cell.c, ' ' | '\t' | '\0');
            if blank && !cell.flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) {
                flush(&mut run);
                continue;
            }
            let (color, _) = self.look.colors(self.state, cell);
            let face = BOLD * cell.flags.contains(Flags::BOLD) as usize + ITALIC * cell.flags.contains(Flags::ITALIC) as usize;
            if !blank {
                self.character(c, &mut run, &flush, cell.c, (x, y, wide), face, color);
            }
            if cell.flags.intersects(Flags::ALL_UNDERLINES) {
                let color = cell.underline_color().map_or(color, |p| self.look.resolve(self.state, p, false));
                self.underline(c, cell.flags, x, y, wide, color);
            }
            if cell.flags.contains(Flags::STRIKEOUT) {
                c.fill(rect(x, (y + self.look.baseline - self.look.size * 0.28).round(), wide, self.look.line), color);
            }
        }
        flush(&mut run);
        let _ = ch;
    }

    #[allow(clippy::too_many_arguments)]
    fn character(&self, c: &Canvas, run: &mut Run, flush: &impl Fn(&mut Run), character: char, (x, y, wide): (f32, f32, f32), face: usize, color: Color) {
        if boxes::is_ours(character) {
            flush(run);
            return boxes::draw(c, character, rect(x, y, wide, self.look.cell.1), color, self.look.line);
        }
        let glyph = self.look.glyph(character, face);
        if glyph == 0 {
            flush(run);
            return self.other(c, character, (x, y, wide), face & BOLD != 0, color);
        }
        let expected = run.x + run.advances.iter().sum::<f32>();
        if run.face != face || run.color != color || (expected - x).abs() > 0.5 {
            flush(run);
        }
        if run.glyphs.is_empty() {
            (run.x, run.face, run.color) = (x, face, color);
        }
        run.glyphs.push(glyph);
        run.advances.push(wide);
    }

    /// A character of another font, centred in its cells.
    fn other(&self, c: &Canvas, character: char, (x, y, wide): (f32, f32, f32), bold: bool, color: Color) {
        let mut others = self.look.others.borrow_mut();
        let made = others.entry((character, bold)).or_insert_with(|| {
            let layout = self.gfx.layout(&character.to_string(), &self.look.fallback[bold as usize], 1e4, self.look.cell.1).ok()?;
            let width = gfx::measure(&layout).0;
            Some((layout, width))
        });
        if let Some((layout, width)) = made {
            c.text(layout, (x + (wide - *width) / 2.0).round(), y.round(), color);
        }
    }

    fn underline(&self, c: &Canvas, flags: Flags, x: f32, y: f32, wide: f32, color: Color) {
        let (line, at) = (self.look.line, (y + self.look.baseline + 2.0 * self.look.line).round());
        if flags.contains(Flags::UNDERCURL) {
            let (steps, tall) = (8, 1.5 * line);
            let point = |i: i32| {
                let along = i as f32 / steps as f32;
                (x + wide * along, at + tall * (along * std::f32::consts::TAU).sin())
            };
            (0..steps).for_each(|i| c.line(point(i), point(i + 1), line, color));
        } else if flags.intersects(Flags::DOTTED_UNDERLINE | Flags::DASHED_UNDERLINE) {
            let step = if flags.contains(Flags::DOTTED_UNDERLINE) { 2.0 * line } else { wide / 2.0 };
            let count = (wide / step).round() as i32;
            (0..count).for_each(|i| c.fill(rect(x + i as f32 * step, at, step * 0.55, line), color));
        } else {
            c.fill(rect(x, at, wide, line), color);
            if flags.contains(Flags::DOUBLE_UNDERLINE) {
                c.fill(rect(x, at + 2.0 * line, wide, line), color);
            }
        }
    }

    /// A small dot beside a prompt says how its command went.
    fn mark(&self, c: &Canvas, id: usize, y: f32) {
        let Some(command) = self.state.commands.get(id).filter(|c| c.started.is_some()) else { return };
        let s = self.look.scale;
        let size = (5.0 * s).round();
        let color = match command.ok {
            Some(true) => self.look.style.green.faded(0.75),
            Some(false) => self.look.style.red,
            None if self.state.running && id + 1 == self.state.commands.len() => self.look.style.cursor,
            None => return,
        };
        let at = rect((self.area.left - 11.0 * s).round(), (y + (self.look.cell.1 - size) / 2.0).round(), size, size);
        c.fill_round(at, size / 2.0, color);
    }

    fn caret(&self, c: &Canvas) {
        let Some((x, y)) = self.cursor else { return };
        let (cw, ch) = self.look.cell;
        velora_core::ime::follow(x, y, ch);
        let term = &self.state.term;
        let point = term.grid().cursor.point;
        if let Some(ghost) = self.ghost {
            let mut left = self.area.left + point.column.0 as f32 * cw;
            let mut run = Run { glyphs: Vec::new(), advances: Vec::new(), x: left, face: 0, color: self.look.style.text.faded(0.36) };
            let top = self.line_top(point.line.0);
            for character in ghost.chars() {
                if left + cw > self.area.right {
                    break;
                }
                match self.look.glyph(character, 0) {
                    0 => self.other(c, character, (left, top, cw), false, run.color),
                    glyph => {
                        if run.glyphs.is_empty() {
                            run.x = left;
                        }
                        run.glyphs.push(glyph);
                        run.advances.push(cw);
                    }
                }
                left += cw;
            }
            if let (Some(face), false) = (&self.look.faces[0], run.glyphs.is_empty()) {
                c.glyphs(face, self.look.size, &run.glyphs, &run.advances, (run.x, top + self.look.baseline), run.color);
            }
        }
        let color = self.look.style.cursor.alpha(1.0);
        let whole = rect(x.round(), y.round(), cw, ch);
        if !self.focused {
            c.stroke_round(whole, self.look.scale, self.look.line, color.faded(0.6));
            return;
        }
        if !self.lit {
            return;
        }
        match term.cursor_style().shape {
            CursorShape::Beam => c.fill_round(rect(whole.left, whole.top, (1.6 * self.look.scale).round().max(1.0), ch), 1.0, color),
            CursorShape::Underline => {
                let thick = (2.0 * self.look.scale).round();
                c.fill(rect(whole.left, whole.bottom - thick, cw, thick), color);
            }
            CursorShape::HollowBlock => c.stroke_round(whole, self.look.scale, self.look.line, color),
            CursorShape::Hidden => {}
            CursorShape::Block => {
                c.fill_round(whole, self.look.scale, color);
                let cell = &term.grid()[point.line][point.column];
                let arrived = (whole.left - (self.area.left + point.column.0 as f32 * cw)).abs() < 1.0;
                if arrived && !matches!(cell.c, ' ' | '\t') {
                    let mut run = Run { glyphs: Vec::new(), advances: Vec::new(), x: whole.left, face: 0, color: self.look.style.background.alpha(1.0) };
                    let glyph = self.look.glyph(cell.c, 0);
                    if let (Some(face), true) = (&self.look.faces[0], glyph != 0) {
                        run.glyphs.push(glyph);
                        run.advances.push(cw);
                        c.glyphs(face, self.look.size, &run.glyphs, &run.advances, (run.x, whole.top + self.look.baseline), run.color);
                    }
                }
            }
        }
    }
}
