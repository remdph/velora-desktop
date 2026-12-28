//! Points, areas, and how they go from a page to the screen and back.

use velora_core::gfx::RectF;
pub use velora_core::ink::Point;
use windows_numerics::Matrix3x2;

/// What moves, turns and scales: `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    pub const SAME: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn shift(x: f32, y: f32) -> Self {
        Self { e: x, f: y, ..Self::SAME }
    }

    pub fn scale(x: f32, y: f32) -> Self {
        Self { a: x, d: y, ..Self::SAME }
    }

    /// Quarters of a turn to the right, for something of that size, that ends with its corner in the same place.
    pub fn turn(quarters: u8, (w, h): Point) -> Self {
        match quarters % 4 {
            1 => Self { a: 0.0, b: 1.0, c: -1.0, d: 0.0, e: h, f: 0.0 },
            2 => Self { a: -1.0, b: 0.0, c: 0.0, d: -1.0, e: w, f: h },
            3 => Self { a: 0.0, b: -1.0, c: 1.0, d: 0.0, e: 0.0, f: w },
            _ => Self::SAME,
        }
    }

    /// First this one, and then another.
    pub fn then(self, o: Self) -> Self {
        Self {
            a: self.a * o.a + self.b * o.c,
            b: self.a * o.b + self.b * o.d,
            c: self.c * o.a + self.d * o.c,
            d: self.c * o.b + self.d * o.d,
            e: self.e * o.a + self.f * o.c + o.e,
            f: self.e * o.b + self.f * o.d + o.f,
        }
    }

    pub fn inverse(self) -> Self {
        let det = self.a * self.d - self.b * self.c;
        let det = if det.abs() < 1e-12 { 1e-12 } else { det };
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Self { a, b, c, d, e: -(self.e * a + self.f * c), f: -(self.e * b + self.f * d) }
    }

    pub fn at(&self, (x, y): Point) -> Point {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// The area that something straight takes afterwards.
    pub fn area(&self, r: &RectF) -> RectF {
        around([(r.left, r.top), (r.right, r.top), (r.left, r.bottom), (r.right, r.bottom)].map(|p| self.at(p)))
    }

    /// How much longer everything becomes.
    pub fn factor(&self) -> f32 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    pub fn matrix(&self) -> Matrix3x2 {
        Matrix3x2 { m11: self.a, m12: self.b, m21: self.c, m22: self.d, m31: self.e, m32: self.f }
    }
}

/// The smallest area with all the points in it.
pub fn around(points: impl IntoIterator<Item = Point>) -> RectF {
    let none = RectF { left: f32::MAX, top: f32::MAX, right: f32::MIN, bottom: f32::MIN };
    let all = points.into_iter().fold(none, |r, (x, y)| RectF { left: r.left.min(x), top: r.top.min(y), right: r.right.max(x), bottom: r.bottom.max(y) });
    if all.left > all.right { RectF::default() } else { all }
}

pub fn span(a: Point, b: Point) -> RectF {
    around([a, b])
}

pub fn grown(r: &RectF, by: f32) -> RectF {
    RectF { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

pub fn joined(a: &RectF, b: &RectF) -> RectF {
    RectF { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}

/// What two areas share, if they do.
pub fn shared(a: &RectF, b: &RectF) -> Option<RectF> {
    let r = RectF { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

pub fn size(r: &RectF) -> Point {
    (r.right - r.left, r.bottom - r.top)
}

pub fn inside(r: &RectF, p: Point) -> bool {
    p.0 >= r.left && p.0 <= r.right && p.1 >= r.top && p.1 <= r.bottom
}

/// From a point to a stretch of line.
pub fn distance(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx * dx + dy * dy;
    let t = if long == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / long).clamp(0.0, 1.0) };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::gfx::rect;

    fn near(a: Point, b: Point) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn a_page_that_turns_stays_in_its_corner() {
        let page = (200.0, 300.0);
        for quarters in 0..4 {
            let t = Affine::turn(quarters, page);
            let r = t.area(&rect(0.0, 0.0, page.0, page.1));
            let expected = if quarters % 2 == 0 { page } else { (page.1, page.0) };
            assert!(near((r.left, r.top), (0.0, 0.0)) && near((r.right, r.bottom), expected), "{quarters}: {r:?}");
        }
        // The top left corner goes to the right.
        assert!(near(Affine::turn(1, page).at((0.0, 0.0)), (300.0, 0.0)));
    }

    #[test]
    fn what_goes_comes_back() {
        let t = Affine::shift(-10.0, 4.0).then(Affine::turn(3, (80.0, 50.0))).then(Affine::scale(2.5, 2.5)).then(Affine::shift(7.0, 9.0));
        let p = (13.0, 21.0);
        assert!(near(t.inverse().at(t.at(p)), p));
        assert!((t.factor() - 2.5).abs() < 1e-4);
    }

    #[test]
    fn areas_share_only_what_is_in_both() {
        let r = shared(&rect(0.0, 0.0, 10.0, 10.0), &rect(5.0, 8.0, 10.0, 10.0)).unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), (5.0, 8.0, 10.0, 10.0));
        assert!(shared(&rect(0.0, 0.0, 5.0, 5.0), &rect(5.0, 0.0, 5.0, 5.0)).is_none());
    }
}
