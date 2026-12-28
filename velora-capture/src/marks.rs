//! What can be written on a picture: where each mark is, and what is under the pointer. How it looks is in
//! [`crate::draw`].

use serde::{Deserialize, Serialize};
use std::rc::Rc;
use velora_core::gfx::RectF;
use velora_core::i18n::tr;
use velora_core::theme::Color;

pub use velora_core::ink::Point;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    /// Moves the area and what is written on it.
    Move,
    Pencil,
    Line,
    Arrow,
    Frame,
    Block,
    Ellipse,
    Marker,
    Text,
    Counter,
    Hide,
    Invert,
}

pub const TOOLS: [Tool; 12] = [
    Tool::Move, Tool::Pencil, Tool::Line, Tool::Arrow, Tool::Frame, Tool::Block, Tool::Ellipse, Tool::Marker, Tool::Text, Tool::Counter,
    Tool::Hide, Tool::Invert,
];

impl Tool {
    /// The keys of Flameshot, and one for the counter, which has none there.
    pub fn key(self) -> char {
        match self {
            Self::Move => 'V',
            Self::Pencil => 'P',
            Self::Line => 'D',
            Self::Arrow => 'A',
            Self::Frame => 'S',
            Self::Block => 'R',
            Self::Ellipse => 'C',
            Self::Marker => 'M',
            Self::Text => 'T',
            Self::Counter => 'N',
            Self::Hide => 'B',
            Self::Invert => 'I',
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Move => tr("Move", "Mover"),
            Self::Pencil => tr("Pencil", "Lápiz"),
            Self::Line => tr("Line", "Línea"),
            Self::Arrow => tr("Arrow", "Flecha"),
            Self::Frame => tr("Frame", "Marco"),
            Self::Block => tr("Filled rectangle", "Rectángulo relleno"),
            Self::Ellipse => tr("Circle", "Círculo"),
            Self::Marker => tr("Highlighter", "Marcador"),
            Self::Text => tr("Text", "Texto"),
            Self::Counter => tr("Numbers", "Números"),
            Self::Hide => tr("Pixelate or blur", "Pixelar o desenfocar"),
            Self::Invert => tr("Invert colours", "Invertir colores"),
        }
    }

    /// Goes from one point to another, and can only go straight with Ctrl.
    pub fn is_line(self) -> bool {
        matches!(self, Self::Line | Self::Arrow | Self::Marker)
    }

    pub fn has_color(self) -> bool {
        !matches!(self, Self::Move | Self::Hide | Self::Invert)
    }

    pub fn has_size(self) -> bool {
        !matches!(self, Self::Move | Self::Block | Self::Invert)
    }

    /// The one it starts with, in device-independent pixels.
    pub fn usual_size(self) -> f32 {
        match self {
            Self::Marker => 20.0,
            Self::Text => 6.0,
            Self::Counter => 6.0,
            Self::Hide => 10.0,
            _ => 4.0,
        }
    }
}

/// How a text is written, and how something is hidden.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manner {
    pub bold: bool,
    pub italic: bool,
    /// The text goes on a plate of its colour.
    pub plate: bool,
    /// Blurred instead of pixelated.
    pub blur: bool,
}

impl Default for Manner {
    fn default() -> Self {
        Self { bold: true, italic: false, plate: false, blur: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub tool: Tool,
    pub from: Point,
    pub to: Point,
    /// Of the pencil.
    pub path: Rc<Vec<Point>>,
    pub color: Color,
    /// In pixels.
    pub size: f32,
    pub text: String,
    pub number: u32,
    pub manner: Manner,
    /// Of a text, once it is known.
    pub extent: Point,
}

pub fn around(a: Point, b: Point) -> RectF {
    RectF { left: a.0.min(b.0), top: a.1.min(b.1), right: a.0.max(b.0), bottom: a.1.max(b.1) }
}

pub fn grown(r: &RectF, by: f32) -> RectF {
    RectF { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

fn inside(r: &RectF, p: Point) -> bool {
    p.0 >= r.left && p.0 <= r.right && p.1 >= r.top && p.1 <= r.bottom
}

/// From a point to a stretch of line.
fn distance(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx * dx + dy * dy;
    let t = if long == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / long).clamp(0.0, 1.0) };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// With Ctrl, lines go at one of eight angles, and the rest keep both sides the same.
pub fn straight(tool: Tool, from: Point, to: Point) -> Point {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if tool.is_line() {
        let step = std::f32::consts::FRAC_PI_4;
        let angle = (dy.atan2(dx) / step).round() * step;
        let long = dx * angle.cos() + dy * angle.sin();
        return (from.0 + long * angle.cos(), from.1 + long * angle.sin());
    }
    let side = dx.abs().max(dy.abs());
    (from.0 + side.copysign(dx), from.1 + side.copysign(dy))
}

impl Mark {
    pub fn new(tool: Tool, at: Point, color: Color, size: f32, manner: Manner) -> Self {
        Self { tool, from: at, to: at, path: Rc::new(vec![at]), color, size, text: String::new(), number: 0, manner, extent: (0.0, 0.0) }
    }

    /// Radius of the circle of a number.
    pub fn radius(&self) -> f32 {
        self.size * 1.6 + self.size.sqrt() * 2.5
    }

    /// Height of the letters.
    pub fn letters(&self) -> f32 {
        self.size * 3.0
    }

    /// Whether it is too small to be anything but a slip.
    pub fn is_nothing(&self) -> bool {
        match self.tool {
            Tool::Text => self.text.trim().is_empty(),
            Tool::Counter | Tool::Pencil => false,
            _ => (self.from.0 - self.to.0).hypot(self.from.1 - self.to.1) < 3.0,
        }
    }

    pub fn bounds(&self) -> RectF {
        let half = self.size / 2.0;
        match self.tool {
            Tool::Pencil => {
                let first = self.path.first().copied().unwrap_or(self.from);
                let all = self.path.iter().fold(around(first, first), |r, p| RectF {
                    left: r.left.min(p.0),
                    top: r.top.min(p.1),
                    right: r.right.max(p.0),
                    bottom: r.bottom.max(p.1),
                });
                grown(&all, half)
            }
            Tool::Arrow => grown(&around(self.from, self.to), self.size * 1.6 + 3.0),
            Tool::Line | Tool::Marker | Tool::Frame | Tool::Ellipse => grown(&around(self.from, self.to), half),
            Tool::Text => around(self.from, (self.from.0 + self.extent.0, self.from.1 + self.extent.1)),
            Tool::Counter => {
                let r = self.radius();
                let circle = grown(&around(self.from, self.from), r);
                let all = around((circle.left.min(self.to.0), circle.top.min(self.to.1)), (circle.right.max(self.to.0), circle.bottom.max(self.to.1)));
                if self.points() { all } else { circle }
            }
            Tool::Block | Tool::Hide | Tool::Invert | Tool::Move => around(self.from, self.to),
        }
    }

    /// Whether a number points at something, which it does when it is dragged away from it.
    pub fn points(&self) -> bool {
        self.tool == Tool::Counter && (self.from.0 - self.to.0).hypot(self.from.1 - self.to.1) > self.radius() * 1.15
    }

    /// Whether the pointer is on it, with some room to spare.
    pub fn is_at(&self, p: Point, room: f32) -> bool {
        let near = self.size / 2.0 + room;
        let r = around(self.from, self.to);
        match self.tool {
            Tool::Pencil if self.path.len() == 1 => distance(p, self.from, self.from) <= near,
            Tool::Pencil => self.path.windows(2).any(|w| distance(p, w[0], w[1]) <= near),
            Tool::Line | Tool::Marker | Tool::Arrow => distance(p, self.from, self.to) <= near,
            Tool::Frame => inside(&grown(&r, near), p) && !inside(&grown(&r, -near), p),
            Tool::Ellipse => {
                let (rx, ry) = ((r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0);
                let (x, y) = (p.0 - (r.left + rx), p.1 - (r.top + ry));
                let within = |by: f32| {
                    let (a, b) = (rx + by, ry + by);
                    a > 0.0 && b > 0.0 && (x / a).powi(2) + (y / b).powi(2) <= 1.0
                };
                within(near) && !within(-near)
            }
            _ => inside(&grown(&self.bounds(), room), p),
        }
    }

    pub fn shift(&mut self, dx: f32, dy: f32) {
        let go = |p: Point| (p.0 + dx, p.1 + dy);
        (self.from, self.to) = (go(self.from), go(self.to));
        if self.tool == Tool::Pencil {
            self.path = Rc::new(self.path.iter().map(|p| go(*p)).collect());
        }
    }

    /// The ends that can be dragged on their own.
    pub fn ends(&self) -> Vec<Point> {
        match self.tool {
            Tool::Pencil | Tool::Text | Tool::Move => Vec::new(),
            Tool::Counter if !self.points() => Vec::new(),
            _ => vec![self.from, self.to],
        }
    }

    /// The outline of an arrow, from its tail to its tip and back.
    pub fn arrow(&self) -> [Point; 7] {
        velora_core::ink::arrow(self.from, self.to, self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(tool: Tool, from: Point, to: Point, size: f32) -> Mark {
        Mark { to, ..Mark::new(tool, from, Color::rgb(255, 0, 0), size, Manner::default()) }
    }

    #[test]
    fn every_tool_has_its_own_key() {
        let mut keys: Vec<char> = TOOLS.iter().map(|t| t.key()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), TOOLS.len());
        // Asks for a colour from the screen.
        assert!(!keys.contains(&'G'));
    }

    #[test]
    fn ctrl_makes_lines_straight_and_shapes_even() {
        let (x, y) = straight(Tool::Line, (0.0, 0.0), (100.0, 9.0));
        assert!((x - 100.0).abs() < 0.01 && y.abs() < 0.01);
        let (x, y) = straight(Tool::Arrow, (10.0, 10.0), (60.0, 52.0));
        assert!((x - y).abs() < 0.01 && x > 50.0);
        assert_eq!(straight(Tool::Frame, (10.0, 10.0), (-30.0, 20.0)), (-30.0, 50.0));
    }

    #[test]
    fn hollow_shapes_are_only_caught_by_their_edge() {
        for tool in [Tool::Frame, Tool::Ellipse] {
            let m = mark(tool, (0.0, 0.0), (100.0, 100.0), 4.0);
            assert!(m.is_at((50.0, 1.0), 3.0) && !m.is_at((50.0, 50.0), 3.0) && !m.is_at((50.0, -20.0), 3.0), "{tool:?}");
        }
        assert!(mark(Tool::Block, (0.0, 0.0), (100.0, 100.0), 4.0).is_at((50.0, 50.0), 0.0));
        // Drawn from the bottom to the top.
        assert!(mark(Tool::Line, (100.0, 100.0), (0.0, 0.0), 2.0).is_at((50.0, 51.0), 3.0));
    }

    #[test]
    fn a_stroke_moves_whole() {
        let mut m = Mark::new(Tool::Pencil, (5.0, 5.0), Color::rgb(0, 0, 0), 2.0, Manner::default());
        Rc::make_mut(&mut m.path).push((15.0, 25.0));
        let before = m.bounds();
        m.shift(10.0, -5.0);
        let after = m.bounds();
        assert_eq!((after.left - before.left, after.bottom - before.bottom), (10.0, -5.0));
        assert!(m.is_at((25.0, 20.0), 1.0));
    }

    #[test]
    fn an_arrow_ends_where_it_points() {
        let m = mark(Tool::Arrow, (0.0, 0.0), (100.0, 0.0), 6.0);
        let shape = m.arrow();
        assert_eq!(shape[3], (100.0, 0.0));
        assert!(shape.iter().all(|p| m.bounds().left <= p.0 && p.0 <= m.bounds().right && p.1.abs() <= m.bounds().bottom));
        // One that is just starting does not turn over.
        let short = mark(Tool::Arrow, (0.0, 0.0), (5.0, 0.0), 6.0).arrow();
        assert!(short.iter().all(|p| p.0 >= -0.01 || p.1.abs() < 3.0) && short[3] == (5.0, 0.0));
    }

    #[test]
    fn a_number_points_only_when_it_is_dragged_out() {
        let near = mark(Tool::Counter, (50.0, 50.0), (53.0, 50.0), 6.0);
        let far = mark(Tool::Counter, (50.0, 50.0), (150.0, 90.0), 6.0);
        assert!(!near.points() && near.ends().is_empty());
        assert!(far.points() && far.bounds().right == 150.0 && far.bounds().left < 40.0);
    }
}
