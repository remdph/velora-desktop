//! What is written on a page: shapes, sketches, texts, signatures and notes. They are measured in points of the page, or
//! in pixels of the picture, so that they go with it wherever it goes.
//!
//! The outline of each one is worked out once, here. The screen, the files of pictures and the PDF all draw that same
//! outline, and cannot disagree.

use crate::geometry::{Affine, Point, around, distance, grown, inside, joined, size, span};
use serde::{Deserialize, Serialize};
use velora_core::gfx::{self, Canvas, Gfx, RectF, TextLayout, rect};
use velora_core::i18n::tr;
use velora_core::ink;
use velora_core::theme::Color;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::Result;
use windows_numerics::Vector2;

/// Red, green, blue and how opaque it is.
pub type Tint = [u8; 4];

pub const RED: Tint = [0xE5, 0x39, 0x35, 255];
pub const BLACK: Tint = [0, 0, 0, 255];
pub const YELLOW: Tint = [0xFF, 0xE1, 0x4D, 255];

/// To choose from, for lines and fills.
pub const PALETTE: [Tint; 12] = [
    BLACK, [0x75, 0x75, 0x75, 255], [255, 255, 255, 255], RED, [0xFB, 0x8C, 0, 255], [0xFD, 0xD8, 0x35, 255],
    [0x43, 0xA0, 0x47, 255], [0, 0xAC, 0xC1, 255], [0x1E, 0x88, 0xE5, 255], [0x3F, 0x51, 0xB5, 255], [0x8E, 0x24, 0xAA, 255], [0xD8, 0x1B, 0x60, 255],
];

/// Those of a highlighter, with their names.
pub const PENS: [(Tint, (&str, &str)); 5] = [
    (YELLOW, ("Yellow", "Amarillo")),
    ([0xA5, 0xE8, 0x7A, 255], ("Green", "Verde")),
    ([0x8F, 0xD3, 0xFF, 255], ("Blue", "Azul")),
    ([0xFF, 0xA9, 0xCB, 255], ("Pink", "Rosa")),
    ([0xD3, 0xB2, 0xFF, 255], ("Purple", "Morado")),
];

pub fn color(t: Tint) -> Color {
    Color::rgba(t[0], t[1], t[2], t[3])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    #[default]
    Sketch,
    Line,
    Arrow,
    Box,
    Round,
    Oval,
    Star,
    Hexagon,
    Bubble,
    Text,
    Sign,
    Highlight,
    Underline,
    Strike,
    Note,
    /// Hides what is below for good when it is saved.
    Redact,
}

pub const SHAPES: [Form; 8] = [Form::Line, Form::Arrow, Form::Box, Form::Round, Form::Oval, Form::Star, Form::Hexagon, Form::Bubble];

impl Form {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sketch => tr("Sketch", "Dibujo"),
            Self::Line => tr("Line", "Línea"),
            Self::Arrow => tr("Arrow", "Flecha"),
            Self::Box => tr("Rectangle", "Rectángulo"),
            Self::Round => tr("Rounded rectangle", "Rectángulo redondeado"),
            Self::Oval => tr("Oval", "Óvalo"),
            Self::Star => tr("Star", "Estrella"),
            Self::Hexagon => tr("Hexagon", "Hexágono"),
            Self::Bubble => tr("Speech bubble", "Bocadillo"),
            Self::Text => tr("Text", "Texto"),
            Self::Sign => tr("Signature", "Firma"),
            Self::Highlight => tr("Highlight", "Resaltado"),
            Self::Underline => tr("Underline", "Subrayado"),
            Self::Strike => tr("Strikethrough", "Tachado"),
            Self::Note => tr("Note", "Nota"),
            Self::Redact => tr("Redaction", "Censura"),
        }
    }

    /// Goes from one point to another, instead of filling the area between them.
    pub fn is_line(self) -> bool {
        matches!(self, Self::Line | Self::Arrow)
    }

    /// Goes on the letters of a text.
    pub fn is_on_text(self) -> bool {
        matches!(self, Self::Highlight | Self::Underline | Self::Strike)
    }

    pub fn has_fill(self) -> bool {
        matches!(self, Self::Box | Self::Round | Self::Oval | Self::Star | Self::Hexagon | Self::Bubble | Self::Text)
    }

    pub fn has_width(self) -> bool {
        !self.is_on_text() && !matches!(self, Self::Text | Self::Note | Self::Redact)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Left,
    Center,
    Right,
}

/// How a text is written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Letters {
    pub family: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub side: Side,
}

impl Default for Letters {
    fn default() -> Self {
        Self { family: "Segoe UI".into(), size: 14.0, bold: false, italic: false, underline: false, side: Side::Left }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub form: Form,
    pub from: Point,
    pub to: Point,
    /// Of what was drawn by hand, from 0 to 1 inside its area.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<Vec<Point>>,
    /// The lines of text it is on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<[f32; 4]>,
    /// Of the line, or of the letters.
    pub line: Option<Tint>,
    pub fill: Option<Tint>,
    pub width: f32,
    pub dashed: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "is_usual")]
    pub letters: Letters,
}

fn is_usual(letters: &Letters) -> bool {
    *letters == Letters::default()
}

/// A stretch of an outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Move(Point),
    Line(Point),
    Curve(Point, Point, Point),
    Close,
}

/// Side of the square of a note.
pub const NOTE: f32 = 20.0;

impl Mark {
    pub fn new(form: Form, at: Point) -> Self {
        Self { form, from: at, to: at, line: Some(RED), width: 2.0, ..Self::default() }
    }

    /// One on some lines of text.
    pub fn on(form: Form, lines: &[RectF], tint: Tint) -> Self {
        let all = lines.iter().skip(1).fold(lines.first().copied().unwrap_or_default(), |a, b| joined(&a, b));
        Self {
            from: (all.left, all.top),
            to: (all.right, all.bottom),
            lines: lines.iter().map(|r| [r.left, r.top, r.right, r.bottom]).collect(),
            line: Some(tint),
            ..Self::new(form, (0.0, 0.0))
        }
    }

    /// What was drawn by hand, in points of the page.
    pub fn drawn(form: Form, strokes: &[Vec<Point>]) -> Self {
        let r = around(strokes.iter().flatten().copied());
        // A dot, or a line that is perfectly straight, still needs an area to be inside of.
        let r = RectF { right: r.right.max(r.left + 0.1), bottom: r.bottom.max(r.top + 0.1), ..r };
        let (w, h) = size(&r);
        let part = |p: &Point| ((p.0 - r.left) / w, (p.1 - r.top) / h);
        Self { to: (r.right, r.bottom), strokes: strokes.iter().map(|s| s.iter().map(part).collect()).collect(), ..Self::new(form, (r.left, r.top)) }
    }

    /// The area between its corners.
    pub fn frame(&self) -> RectF {
        span(self.from, self.to)
    }

    pub fn boxes(&self) -> impl Iterator<Item = RectF> {
        self.lines.iter().map(|l| RectF { left: l[0], top: l[1], right: l[2], bottom: l[3] })
    }

    /// Everything it paints.
    pub fn bounds(&self) -> RectF {
        match self.form {
            Form::Arrow => grown(&around(ink::arrow(self.from, self.to, self.width)), 0.5),
            Form::Bubble => grown(&around(self.outline().iter().flat_map(ends)), self.width / 2.0),
            Form::Star => grown(&self.frame(), self.width * 1.6),
            f if f.has_width() => grown(&self.frame(), self.width / 2.0),
            _ => self.frame(),
        }
    }

    fn placed(&self, stroke: &[Point]) -> Vec<Point> {
        let r = self.frame();
        let (w, h) = size(&r);
        stroke.iter().map(|p| (r.left + p.0 * w, r.top + p.1 * h)).collect()
    }

    /// Its outline, and whether it is a line that is left open.
    pub fn outline(&self) -> Vec<Step> {
        let r = self.frame();
        let (w, h) = size(&r);
        let polygon = |points: &[Point]| {
            let mut steps: Vec<Step> = vec![Step::Move(points[0])];
            steps.extend(points[1..].iter().map(|p| Step::Line(*p)));
            steps.push(Step::Close);
            steps
        };
        let at = |x: f32, y: f32| (r.left + x * w, r.top + y * h);
        match self.form {
            Form::Sketch | Form::Sign => self.strokes.iter().flat_map(|s| smooth(&self.placed(s))).collect(),
            Form::Line => vec![Step::Move(self.from), Step::Line(self.to)],
            Form::Arrow => polygon(&ink::arrow(self.from, self.to, self.width)),
            Form::Box | Form::Redact => polygon(&[at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)]),
            Form::Round => rounded(&r, (w.min(h) * 0.18).min(18.0)),
            Form::Oval => {
                let (x, y, rx, ry) = (r.left + w / 2.0, r.top + h / 2.0, w / 2.0, h / 2.0);
                // How far the handles of four curves go to look like a circle.
                let (kx, ky) = (rx * 0.552_285, ry * 0.552_285);
                vec![
                    Step::Move((x + rx, y)),
                    Step::Curve((x + rx, y + ky), (x + kx, y + ry), (x, y + ry)),
                    Step::Curve((x - kx, y + ry), (x - rx, y + ky), (x - rx, y)),
                    Step::Curve((x - rx, y - ky), (x - kx, y - ry), (x, y - ry)),
                    Step::Curve((x + kx, y - ry), (x + rx, y - ky), (x + rx, y)),
                    Step::Close,
                ]
            }
            Form::Star => {
                let points: Vec<Point> = (0..10)
                    .map(|i| {
                        let (angle, far) = (std::f32::consts::PI * (i as f32 / 5.0 - 0.5), if i % 2 == 0 { 0.5 } else { 0.205 });
                        // Five points do not reach the sides or the bottom: it is stretched to fill its area.
                        at(0.5 + angle.cos() * far / 0.951, (0.5 + angle.sin() * far) / 0.9045)
                    })
                    .collect();
                polygon(&points)
            }
            Form::Hexagon => polygon(&[at(0.25, 0.0), at(0.75, 0.0), at(1.0, 0.5), at(0.75, 1.0), at(0.25, 1.0), at(0.0, 0.5)]),
            Form::Bubble => {
                let tail = (h * 0.24).min(28.0);
                let body = RectF { bottom: r.bottom - tail, ..r };
                let radius = (w.min(h) * 0.16).min(16.0);
                let mut steps = rounded(&body, radius);
                // Just before the lower left corner, where the edge comes from the right.
                let (a, b) = (r.left + radius + w * 0.22, r.left + radius + w * 0.06);
                let place = steps.iter().position(|s| *s == Step::Line((r.left + radius, body.bottom))).unwrap_or(1);
                steps.splice(place..place, [Step::Line((a, body.bottom)), Step::Line((r.left + radius * 0.8, r.bottom)), Step::Line((b, body.bottom))]);
                steps
            }
            _ => Vec::new(),
        }
    }

    /// Whether the pointer is on it, with some room to spare.
    pub fn is_at(&self, p: Point, room: f32) -> bool {
        let near = self.width / 2.0 + room;
        match self.form {
            Form::Sketch | Form::Sign => self.strokes.iter().any(|s| {
                let s = self.placed(s);
                s.len() == 1 && distance(p, s[0], s[0]) <= near || s.windows(2).any(|w| distance(p, w[0], w[1]) <= near)
            }),
            Form::Line | Form::Arrow => distance(p, self.from, self.to) <= near,
            f if f.is_on_text() => self.boxes().any(|r| inside(&grown(&r, room / 2.0), p)),
            // What is hollow is only caught by its edge.
            f if f.has_fill() && self.fill.is_none() && f != Form::Text => {
                let flat = flattened(&self.outline());
                flat.windows(2).any(|w| distance(p, w[0], w[1]) <= near) || inside(&grown(&self.frame(), room), p) && f == Form::Text
            }
            _ => inside(&grown(&self.bounds(), room), p),
        }
    }

    pub fn shift(&mut self, dx: f32, dy: f32) {
        for p in [&mut self.from, &mut self.to] {
            *p = (p.0 + dx, p.1 + dy);
        }
        for l in &mut self.lines {
            *l = [l[0] + dx, l[1] + dy, l[2] + dx, l[3] + dy];
        }
    }

    /// Where it can be taken to change its size: the two ends of a line, or the corners and sides of an area.
    pub fn handles(&self) -> Vec<Point> {
        match self.form {
            f if f.is_line() => vec![self.from, self.to],
            f if f.is_on_text() || f == Form::Note => Vec::new(),
            _ => {
                let r = self.frame();
                let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                let corners = [(r.left, r.top), (r.right, r.top), (r.right, r.bottom), (r.left, r.bottom)];
                let sides = [(x, r.top), (r.right, y), (x, r.bottom), (r.left, y)];
                // The height of a text is the one it needs.
                if self.form == Form::Text { vec![sides[3], sides[1]] } else { [corners, sides].concat() }
            }
        }
    }

    /// Takes one of the handles somewhere. `even` keeps the proportions, as signatures always do.
    pub fn pull(&mut self, before: &Mark, handle: usize, to: Point, even: bool) {
        if self.form.is_line() {
            let (fixed, moved) = if handle == 0 { (before.to, &mut self.from) } else { (before.from, &mut self.to) };
            *moved = if even { evened(self.form, fixed, to) } else { to };
            return;
        }
        let r = before.frame();
        if self.form == Form::Text {
            let least = self.letters.size * 2.0;
            if handle == 0 { self.from.0 = to.0.min(r.right - least) } else { self.to.0 = to.0.max(r.left + least) }
            return;
        }
        let (left, top) = (matches!(handle, 0 | 3 | 7), matches!(handle, 0 | 1 | 4));
        let (right, bottom) = (matches!(handle, 1 | 2 | 5), matches!(handle, 2 | 3 | 6));
        let mut new = r;
        if left { new.left = to.0 }
        if right { new.right = to.0 }
        if top { new.top = to.1 }
        if bottom { new.bottom = to.1 }
        let (w, h) = size(&r);
        if (even || self.form == Form::Sign) && w > 0.0 && h > 0.0 {
            let (nw, nh) = size(&new);
            let factor = if handle < 4 { (nw / w).abs().max((nh / h).abs()) } else if left || right { (nw / w).abs() } else { (nh / h).abs() };
            let (nw, nh) = (w * factor, h * factor);
            if left { new.left = r.right - nw } else { new.right = new.left + nw }
            if top { new.top = r.bottom - nh } else { new.bottom = new.top + nh }
        }
        (self.from, self.to) = ((new.left.min(new.right), new.top.min(new.bottom)), (new.left.max(new.right), new.top.max(new.bottom)));
    }

    /// Whether it is too small to be anything but a slip.
    pub fn is_nothing(&self) -> bool {
        match self.form {
            Form::Sketch | Form::Sign => self.strokes.iter().all(|s| s.is_empty()),
            Form::Text => self.text.trim().is_empty(),
            Form::Note => false,
            f if f.is_on_text() => self.lines.is_empty(),
            _ => (self.from.0 - self.to.0).hypot(self.from.1 - self.to.1) < 3.0,
        }
    }

    // Texts.

    pub fn layout(&self, gfx: &Gfx) -> Result<TextLayout> {
        let l = &self.letters;
        let weight = if l.bold { gfx::SEMIBOLD } else { gfx::REGULAR };
        let font = gfx.reading_font(&l.family, l.size.max(1.0), weight, 1.35)?;
        // A line that is still empty takes a line all the same.
        let text = if self.text.is_empty() || self.text.ends_with('\n') { format!("{} ", self.text) } else { self.text.clone() };
        let layout = gfx.layout(&text, &font, (self.to.0 - self.from.0).abs().max(l.size), 1e6)?;
        let all = DWRITE_TEXT_RANGE { startPosition: 0, length: text.encode_utf16().count() as u32 };
        unsafe {
            if l.italic {
                layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, all)?;
            }
            if l.underline {
                layout.SetUnderline(true, all)?;
            }
            layout.SetTextAlignment(match l.side {
                Side::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Side::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Side::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
        }
        Ok(layout)
    }

    /// Makes room for what it says.
    pub fn fit(&mut self, gfx: &Gfx) {
        if let Ok(layout) = self.layout(gfx) {
            self.to.1 = self.from.1 + gfx::measure(&layout).1;
        }
    }

    /// Each line of a text with where it starts, on its baseline.
    pub fn written(&self, gfx: &Gfx) -> Result<Vec<(String, Point)>> {
        let layout = self.layout(gfx)?;
        let mut count = 0;
        let mut metrics = Vec::new();
        unsafe {
            let _ = layout.GetLineMetrics(None, &mut count);
            metrics.resize(count as usize, DWRITE_LINE_METRICS::default());
            layout.GetLineMetrics(Some(&mut metrics), &mut count)?;
        }
        let units: Vec<u16> = self.text.encode_utf16().collect();
        let (mut start, mut top) = (0usize, 0.0);
        let mut lines = Vec::new();
        for m in &metrics {
            let end = (start + m.length as usize).min(units.len());
            let text = String::from_utf16_lossy(&units[start.min(end)..end]).trim_end().to_owned();
            let (mut x, mut y, mut hit) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
            let _ = unsafe { layout.HitTestTextPosition(start as u32, false, &mut x, &mut y, &mut hit) };
            if !text.is_empty() {
                lines.push((text, (self.from.0 + x, self.from.1 + top + m.baseline)));
            }
            start += m.length as usize;
            top += m.height;
        }
        Ok(lines)
    }

    // Painting.

    /// Paints it, on a canvas that already measures as the page does.
    pub fn paint(&self, c: &Canvas, gfx: &Gfx) -> Result<()> {
        match self.form {
            Form::Text => {
                if let Some(fill) = self.fill {
                    c.fill(grown(&self.frame(), self.letters.size * 0.25), color(fill));
                }
                c.text(&self.layout(gfx)?, self.from.0, self.from.1, color(self.line.unwrap_or(BLACK)));
            }
            Form::Highlight => {
                let tint = color(self.line.unwrap_or(YELLOW));
                // As ink on paper: letters stay as dark as they are.
                unsafe { c.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_MIN) };
                self.boxes().for_each(|r| c.fill(r, tint));
                unsafe { c.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER) };
            }
            Form::Underline | Form::Strike => {
                let tint = color(self.line.unwrap_or(RED));
                for r in self.boxes() {
                    let (y, thick) = self.rule(&r);
                    c.fill(rect(r.left, y - thick / 2.0, r.right - r.left, thick), tint);
                }
            }
            Form::Note => self.paint_note(c)?,
            _ => {
                let shape = path(c, &self.outline())?;
                let round = round_ends(c, self.dashed && self.form != Form::Arrow)?;
                let solid = matches!(self.form, Form::Arrow | Form::Redact);
                let fill = if self.form == Form::Redact { Some(BLACK) } else if solid { self.line } else { self.fill };
                unsafe {
                    if let Some(fill) = fill {
                        c.dc.FillGeometry(&shape, c.brush(color(fill)), None);
                    }
                    if let Some(line) = self.line.filter(|_| !solid && self.width > 0.0) {
                        c.dc.DrawGeometry(&shape, c.brush(color(line)), self.width, &round);
                    }
                }
            }
        }
        Ok(())
    }

    /// Where the line of an underline or a strikethrough goes, and how thick it is.
    pub fn rule(&self, r: &RectF) -> (f32, f32) {
        let h = r.bottom - r.top;
        (if self.form == Form::Strike { r.top + h * 0.56 } else { r.bottom - h * 0.08 }, (h * 0.07).max(0.6))
    }

    fn paint_note(&self, c: &Canvas) -> Result<()> {
        let r = self.frame();
        let tint = color(self.line.unwrap_or(YELLOW));
        let dark = Color::rgba(0, 0, 0, 120);
        c.fill_round(rect(r.left + 0.7, r.top + 1.0, NOTE, NOTE), 3.0, Color::rgba(0, 0, 0, 45));
        c.fill_round(r, 3.0, tint);
        for i in 0..3 {
            let w = if i == 2 { 7.0 } else { 11.0 };
            c.fill(rect(r.left + 4.5, r.top + 5.6 + i as f32 * 3.8, w, 1.2), dark);
        }
        Ok(())
    }
}

/// The points a stretch goes through.
fn ends(step: &Step) -> Vec<Point> {
    match *step {
        Step::Move(p) | Step::Line(p) => vec![p],
        Step::Curve(a, b, p) => vec![a, b, p],
        Step::Close => Vec::new(),
    }
}

/// Straight pieces that hardly differ from the outline.
fn flattened(steps: &[Step]) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::new();
    for step in steps {
        match *step {
            Step::Move(p) | Step::Line(p) => out.push(p),
            Step::Curve(a, b, p) => {
                let from = out.last().copied().unwrap_or(p);
                out.extend((1..=12).map(|i| {
                    let t = i as f32 / 12.0;
                    let u = 1.0 - t;
                    let mix = |f: f32, a: f32, b: f32, p: f32| u * u * u * f + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * p;
                    (mix(from.0, a.0, b.0, p.0), mix(from.1, a.1, b.1, p.1))
                }));
            }
            Step::Close => out.extend(out.first().copied()),
        }
    }
    out
}

/// A hand does not draw corners: through the middle of each stretch, bending at the points.
fn smooth(points: &[Point]) -> Vec<Step> {
    let Some(first) = points.first() else { return Vec::new() };
    let mut steps = vec![Step::Move(*first)];
    if points.len() == 1 {
        steps.push(Step::Line((first.0 + 0.01, first.1)));
        return steps;
    }
    let mut from = *first;
    for pair in points[1..].windows(2) {
        let (bend, to) = (pair[0], ((pair[0].0 + pair[1].0) / 2.0, (pair[0].1 + pair[1].1) / 2.0));
        let towards = |p: Point| (p.0 + (bend.0 - p.0) * 2.0 / 3.0, p.1 + (bend.1 - p.1) * 2.0 / 3.0);
        steps.push(Step::Curve(towards(from), towards(to), to));
        from = to;
    }
    steps.push(Step::Line(*points.last().unwrap_or(first)));
    steps
}

fn rounded(r: &RectF, radius: f32) -> Vec<Step> {
    let k = radius * (1.0 - 0.552_285);
    vec![
        Step::Move((r.left + radius, r.top)),
        Step::Line((r.right - radius, r.top)),
        Step::Curve((r.right - k, r.top), (r.right, r.top + k), (r.right, r.top + radius)),
        Step::Line((r.right, r.bottom - radius)),
        Step::Curve((r.right, r.bottom - k), (r.right - k, r.bottom), (r.right - radius, r.bottom)),
        Step::Line((r.left + radius, r.bottom)),
        Step::Curve((r.left + k, r.bottom), (r.left, r.bottom - k), (r.left, r.bottom - radius)),
        Step::Line((r.left, r.top + radius)),
        Step::Curve((r.left, r.top + k), (r.left + k, r.top), (r.left + radius, r.top)),
        Step::Close,
    ]
}

/// Lines at one of eight angles, and areas with both sides the same.
pub fn evened(form: Form, from: Point, to: Point) -> Point {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if form.is_line() {
        let step = std::f32::consts::FRAC_PI_4;
        let angle = (dy.atan2(dx) / step).round() * step;
        let long = dx * angle.cos() + dy * angle.sin();
        return (from.0 + long * angle.cos(), from.1 + long * angle.sin());
    }
    let side = dx.abs().max(dy.abs());
    (from.0 + side.copysign(dx), from.1 + side.copysign(dy))
}

fn v(p: Point) -> Vector2 {
    Vector2 { x: p.0, y: p.1 }
}

fn path(c: &Canvas, steps: &[Step]) -> Result<ID2D1PathGeometry> {
    unsafe {
        let shape = c.dc.GetFactory()?.CreatePathGeometry()?;
        let sink = shape.Open()?;
        sink.SetFillMode(D2D1_FILL_MODE_WINDING);
        let mut open = false;
        for step in steps {
            match *step {
                Step::Move(p) => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(v(p), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                }
                Step::Line(p) => sink.AddLine(v(p)),
                Step::Curve(a, b, p) => sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v(a), point2: v(b), point3: v(p) }),
                Step::Close => {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()?;
        Ok(shape)
    }
}

fn round_ends(c: &Canvas, dashed: bool) -> Result<ID2D1StrokeStyle> {
    let look = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        dashStyle: if dashed { D2D1_DASH_STYLE_CUSTOM } else { D2D1_DASH_STYLE_SOLID },
        dashOffset: 0.0,
    };
    unsafe { c.dc.GetFactory()?.CreateStrokeStyle(&look, dashed.then_some(&ink::DASHES)) }
}

/// Paints several, on a canvas where the page is somewhere else and of another size.
pub fn paint_all<'a>(c: &Canvas, gfx: &Gfx, there: Affine, marks: impl IntoIterator<Item = &'a Mark>) -> Result<()> {
    unsafe {
        let mut before = Default::default();
        c.dc.GetTransform(&mut before);
        c.dc.SetTransform(&there.matrix());
        let result = marks.into_iter().try_for_each(|m| m.paint(c, gfx));
        c.dc.SetTransform(&before);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(form: Form, from: Point, to: Point) -> Mark {
        Mark { to, width: 4.0, ..Mark::new(form, from) }
    }

    #[test]
    fn every_shape_stays_inside_its_bounds() {
        for form in SHAPES {
            let m = mark(form, (10.0, 20.0), (110.0, 90.0));
            let b = grown(&m.bounds(), 0.1);
            assert!(!m.outline().is_empty(), "{form:?}");
            for p in m.outline().iter().flat_map(ends) {
                assert!(inside(&b, p), "{form:?}: {p:?} in {b:?}");
            }
        }
        // It fills the area it was given.
        let star = around(mark(Form::Star, (0.0, 0.0), (100.0, 100.0)).outline().iter().flat_map(ends));
        assert!(star.left < 1.0 && star.right > 99.0 && star.top.abs() < 1.0 && star.bottom > 99.0, "{star:?}");
    }

    #[test]
    fn hollow_shapes_are_only_caught_by_their_edge() {
        for form in [Form::Box, Form::Oval, Form::Round, Form::Hexagon] {
            let mut m = mark(form, (0.0, 0.0), (100.0, 100.0));
            assert!(m.is_at((50.0, 1.0), 3.0) && !m.is_at((50.0, 50.0), 3.0), "{form:?}");
            m.fill = Some(RED);
            assert!(m.is_at((50.0, 50.0), 3.0), "{form:?}");
        }
        assert!(mark(Form::Line, (100.0, 100.0), (0.0, 0.0)).is_at((50.0, 52.0), 3.0));
    }

    #[test]
    fn what_is_drawn_by_hand_grows_with_its_area() {
        let mut m = Mark::drawn(Form::Sign, &[vec![(10.0, 10.0), (30.0, 20.0), (50.0, 10.0)]]);
        assert_eq!((m.from, m.to), ((10.0, 10.0), (50.0, 20.0)));
        let before = m.clone();
        // A signature keeps its proportions, whatever is done to it.
        m.pull(&before, 2, (90.0, 21.0), false);
        assert_eq!((m.from, m.to), ((10.0, 10.0), (90.0, 30.0)));
        assert_eq!(m.placed(&m.strokes[0])[1], (50.0, 30.0));
        m.shift(5.0, 5.0);
        assert_eq!(m.from, (15.0, 15.0));
    }

    #[test]
    fn pulling_past_the_other_side_turns_it_over() {
        let before = mark(Form::Box, (10.0, 10.0), (50.0, 50.0));
        let mut m = before.clone();
        m.pull(&before, 0, (80.0, 30.0), false);
        assert_eq!((m.from, m.to), ((50.0, 30.0), (80.0, 50.0)));
        // Taken by a side, only that side moves.
        let mut m = before.clone();
        m.pull(&before, 5, (90.0, 200.0), false);
        assert_eq!((m.from, m.to), ((10.0, 10.0), (90.0, 50.0)));
    }

    #[test]
    fn it_is_written_down_and_read_back() {
        let marks = [
            Mark { text: "Añadir\nfirma".into(), letters: Letters { bold: true, ..Letters::default() }, ..mark(Form::Text, (1.0, 2.0), (3.0, 4.0)) },
            Mark::on(Form::Highlight, &[rect(0.0, 0.0, 10.0, 5.0), rect(0.0, 6.0, 8.0, 5.0)], YELLOW),
            Mark::drawn(Form::Sketch, &[vec![(0.0, 0.0), (5.0, 9.0)], vec![(3.0, 3.0)]]),
        ];
        for m in marks {
            let text = serde_json::to_string(&m).unwrap();
            assert_eq!(serde_json::from_str::<Mark>(&text).unwrap(), m, "{text}");
        }
    }
}
