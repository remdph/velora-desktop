//! The places of the screen where a window can be put.

use velora_core::backdrop::{Monitor, monitors};
use velora_core::gfx::{RectF, rect};
use windows::Win32::Foundation::RECT;

/// A part of the screen, in fractions of it: left, top, right and bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone(pub f32, pub f32, pub f32, pub f32);

pub const WHOLE: Zone = Zone(0.0, 0.0, 1.0, 1.0);
pub const LEFT: Zone = Zone(0.0, 0.0, 0.5, 1.0);
pub const RIGHT: Zone = Zone(0.5, 0.0, 1.0, 1.0);

const THIRD: f32 = 1.0 / 3.0;
const TWO: f32 = 2.0 / 3.0;

/// Ways to share the screen, to choose from at the top.
pub const LAYOUTS: &[&[Zone]] = &[
    &[LEFT, RIGHT],
    &[Zone(0.0, 0.0, TWO, 1.0), Zone(TWO, 0.0, 1.0, 1.0)],
    &[Zone(0.0, 0.0, THIRD, 1.0), Zone(THIRD, 0.0, 1.0, 1.0)],
    &[Zone(0.0, 0.0, THIRD, 1.0), Zone(THIRD, 0.0, TWO, 1.0), Zone(TWO, 0.0, 1.0, 1.0)],
    &[LEFT, Zone(0.5, 0.0, 1.0, 0.5), Zone(0.5, 0.5, 1.0, 1.0)],
    &[Zone(0.0, 0.0, 0.5, 0.5), Zone(0.5, 0.0, 1.0, 0.5), Zone(0.0, 0.5, 0.5, 1.0), Zone(0.5, 0.5, 1.0, 1.0)],
    &[Zone(0.0, 0.0, 0.25, 1.0), Zone(0.25, 0.0, 0.75, 1.0), Zone(0.75, 0.0, 1.0, 1.0)],
];

impl Zone {
    pub fn within(&self, area: RectF) -> RectF {
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        RectF { left: area.left + self.0 * w, top: area.top + self.1 * h, right: area.left + self.2 * w, bottom: area.top + self.3 * h }
    }

    /// On screen, with `gap` pixels around it. Two neighbours share theirs.
    pub fn on(&self, work: &RECT, gap: i32) -> RECT {
        let area = rect(work.left as f32, work.top as f32, (work.right - work.left) as f32, (work.bottom - work.top) as f32);
        let r = self.within(area);
        let edge = |at: f32, outer: f32, sign: f32| {
            let space = if (at - outer).abs() < 0.5 { gap as f32 } else { gap as f32 / 2.0 };
            (at + sign * space).round() as i32
        };
        RECT {
            left: edge(r.left, area.left, 1.0),
            top: edge(r.top, area.top, 1.0),
            right: edge(r.right, area.right, -1.0),
            bottom: edge(r.bottom, area.bottom, -1.0),
        }
    }

    /// What is left of the screen beside it, when it takes one side from top to bottom.
    pub fn rest(&self) -> Option<Zone> {
        match self {
            Zone(0.0, 0.0, x, 1.0) if *x < 1.0 => Some(Zone(*x, 0.0, 1.0, 1.0)),
            Zone(x, 0.0, 1.0, 1.0) if *x > 0.0 => Some(Zone(0.0, 0.0, *x, 1.0)),
            _ => None,
        }
    }
}

/// The zone for a window dragged with the mouse at `(x, y)`, near an edge of the part of the screen for windows:
/// Windows does not let the mouse out of it meanwhile. `reach` is how near, in pixels.
pub fn at_edge(work: &RECT, (x, y): (i32, i32), reach: i32) -> Option<Zone> {
    let (w, h) = (work.right - work.left, work.bottom - work.top);
    let corner = h / 5;
    let (left, right) = (x < work.left + reach, x >= work.right - reach);
    if left || right {
        let (from, to) = if left { (0.0, 0.5) } else { (0.5, 1.0) };
        return Some(match () {
            _ if y < work.top + corner => Zone(from, 0.0, to, 0.5),
            _ if y >= work.bottom - corner => Zone(from, 0.5, to, 1.0),
            _ => Zone(from, 0.0, to, 1.0),
        });
    }
    if y < work.top + reach {
        return Some(WHOLE);
    }
    if y >= work.bottom - reach {
        let third = (x - work.left) * 3 / w.max(1);
        return Some(LAYOUTS[3][third.clamp(0, 2) as usize]);
    }
    None
}

/// The zone that fills a part of the screen, and its monitor.
pub fn of(area: &RECT, gap: f32) -> Option<(Zone, Monitor)> {
    let middle = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
    let monitor = monitors().into_iter().find(|m| (m.rect.left..m.rect.right).contains(&middle.0) && (m.rect.top..m.rect.bottom).contains(&middle.1))?;
    let work = crate::tiling::work_area(&monitor);
    let space = (gap * monitor.scale).round() as i32;
    let sides = LAYOUTS.iter().flat_map(|l| l.iter()).copied();
    let near = |z: &Zone| {
        let r = z.on(&work, space);
        (r.left - area.left).abs() < 4 && (r.right - area.right).abs() < 4 && (r.top - area.top).abs() < 4 && (r.bottom - area.bottom).abs() < 4
    };
    sides.into_iter().find(near).map(|z| (z, monitor))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

/// Where a window goes from a zone with the arrow keys. `None` leaves the zones.
pub fn next(from: Option<Zone>, arrow: Arrow) -> Option<Zone> {
    let same = |a: f32, b: f32| (a - b).abs() < 0.01;
    let is = |a: &Zone, b: &Zone| same(a.0, b.0) && same(a.1, b.1) && same(a.2, b.2) && same(a.3, b.3);
    let Some(from) = from else {
        return match arrow {
            Arrow::Left => Some(LEFT),
            Arrow::Right => Some(RIGHT),
            Arrow::Up => Some(WHOLE),
            Arrow::Down => None,
        };
    };
    let tall = same(from.1, 0.0) && same(from.3, 1.0);
    match arrow {
        // Pressed again, it changes its width.
        Arrow::Left => {
            let widths = [LEFT, Zone(0.0, 0.0, TWO, 1.0), Zone(0.0, 0.0, THIRD, 1.0)];
            let at = widths.iter().position(|z| is(z, &from));
            Some(widths[at.map_or(0, |i| (i + 1) % 3)])
        }
        Arrow::Right => {
            let widths = [RIGHT, Zone(THIRD, 0.0, 1.0, 1.0), Zone(TWO, 0.0, 1.0, 1.0)];
            let at = widths.iter().position(|z| is(z, &from));
            Some(widths[at.map_or(0, |i| (i + 1) % 3)])
        }
        Arrow::Up if is(&from, &WHOLE) => Some(WHOLE),
        Arrow::Up if tall => Some(Zone(from.0, 0.0, from.2, 0.5)),
        Arrow::Up if same(from.1, 0.5) => Some(Zone(from.0, 0.0, from.2, 1.0)),
        Arrow::Up => Some(WHOLE),
        Arrow::Down if is(&from, &WHOLE) => None,
        Arrow::Down if tall => Some(Zone(from.0, 0.5, from.2, 1.0)),
        Arrow::Down if same(from.3, 0.5) => Some(Zone(from.0, 0.0, from.2, 1.0)),
        Arrow::Down => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: RECT = RECT { left: 0, top: 48, right: 3000, bottom: 1400 };

    #[test]
    fn neighbours_share_the_gap() {
        let (a, b) = (LEFT.on(&WORK, 12), RIGHT.on(&WORK, 12));
        assert_eq!((a.left, a.top, a.right, a.bottom), (12, 60, 1494, 1388));
        assert_eq!((b.left - a.right, b.right), (12, 2988));
        assert_eq!(WHOLE.on(&WORK, 0), WORK);
    }

    #[test]
    fn every_layout_fills_the_screen() {
        for zones in LAYOUTS {
            let area: f32 = zones.iter().map(|z| (z.2 - z.0) * (z.3 - z.1)).sum();
            assert!((area - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn edges_and_corners_have_their_zones() {
        let at = |x, y| at_edge(&WORK, (x, y), 10);
        assert_eq!(at(2, 700), Some(LEFT));
        assert_eq!(at(2, 100), Some(Zone(0.0, 0.0, 0.5, 0.5)));
        assert_eq!(at(2999, 1390), Some(Zone(0.5, 0.5, 1.0, 1.0)));
        assert_eq!(at(1500, 48), Some(WHOLE));
        assert_eq!(at(1500, 1399), Some(Zone(THIRD, 0.0, TWO, 1.0)));
        assert_eq!(at(1500, 700), None);
    }

    #[test]
    fn arrows_go_through_widths_and_quarters() {
        let left = next(None, Arrow::Left);
        assert_eq!(left, Some(LEFT));
        let wider = next(left, Arrow::Left);
        assert_eq!(wider, Some(Zone(0.0, 0.0, TWO, 1.0)));
        assert_eq!(next(next(wider, Arrow::Left), Arrow::Left), Some(LEFT));
        let corner = next(left, Arrow::Up);
        assert_eq!(corner, Some(Zone(0.0, 0.0, 0.5, 0.5)));
        assert_eq!(next(corner, Arrow::Down), Some(LEFT));
        assert_eq!(next(Some(WHOLE), Arrow::Down), None);
        assert_eq!(LEFT.rest(), Some(RIGHT));
        assert_eq!(Zone(0.0, 0.0, 0.5, 0.5).rest(), None);
    }
}
