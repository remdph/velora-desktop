//! Where the pages go on screen: how they are arranged, how large they are, and what of them is seen.

use crate::geometry::{Affine, Point, shared, size};
use velora_core::gfx::{RectF, rect};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// One below the other.
    #[default]
    Continuous,
    Single,
    /// Two beside each other, and the rest below.
    Double,
}

/// How the size is decided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// The whole page is seen.
    Fit,
    /// As wide as there is room for.
    Width,
    /// Pixels for each point of the page.
    Free(f32),
}

pub const LEAST: f32 = 0.02;
pub const MOST: f32 = 40.0;

/// Where every page is, with the sizes already on screen. The corner is that of the whole, wherever it is scrolled to.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub places: Vec<RectF>,
    pub size: Point,
}

/// What does not change with the zoom, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Margins {
    pub edge: f32,
    pub gap: f32,
}

pub fn rows(count: usize, mode: Mode) -> Vec<(usize, usize)> {
    let each = if mode == Mode::Double { 2 } else { 1 };
    (0..count.div_ceil(each)).map(|i| (i * each, ((i + 1) * each).min(count))).collect()
}

/// Puts pages of those sizes in a window. In the mode of one page, only the `current` one has a place.
pub fn arrange(sizes: &[Point], mode: Mode, zoom: f32, room: Point, margins: Margins, current: usize) -> Plan {
    let rows = rows(sizes.len(), mode);
    let of = |i: usize| (sizes[i].0 * zoom, sizes[i].1 * zoom);
    let wide = |(a, b): (usize, usize)| (a..b).map(|i| of(i).0).sum::<f32>() + margins.gap * (b - a).saturating_sub(1) as f32;
    let high = |(a, b): (usize, usize)| (a..b).map(|i| of(i).1).fold(0.0, f32::max);
    let shown: Vec<(usize, usize)> = match mode {
        Mode::Single => rows.iter().copied().filter(|r| (r.0..r.1).contains(&current)).collect(),
        _ => rows.clone(),
    };
    let width = shown.iter().map(|r| wide(*r)).fold(0.0, f32::max) + 2.0 * margins.edge;
    let height = shown.iter().map(|r| high(*r)).sum::<f32>() + margins.gap * shown.len().saturating_sub(1) as f32 + 2.0 * margins.edge;
    let all = (width.max(room.0), height.max(room.1));
    let mut places = vec![RectF::default(); sizes.len()];
    // What is smaller than the window goes in the middle of it.
    let mut y = ((all.1 - (height - 2.0 * margins.edge)) / 2.0).max(margins.edge);
    for row in shown {
        let (mut x, h) = ((all.0 - wide(row)) / 2.0, high(row));
        for (i, place) in places.iter_mut().enumerate().take(row.1).skip(row.0) {
            let (w, own) = of(i);
            *place = rect(x.round(), (y + (h - own) / 2.0).round(), w, own);
            x += w + margins.gap;
        }
        y += h + margins.gap;
    }
    Plan { places, size: all }
}

/// Pixels per point that a way of deciding comes to.
pub fn factor(zoom: Zoom, sizes: &[Point], mode: Mode, room: Point, margins: Margins, current: usize) -> f32 {
    let free = (room.0 - 2.0 * margins.edge, room.1 - 2.0 * margins.edge);
    let row = rows(sizes.len(), mode).into_iter().find(|r| (r.0..r.1).contains(&current)).unwrap_or((0, 0));
    let own = &sizes[row.0..row.1];
    if own.is_empty() {
        return 1.0;
    }
    let gaps = margins.gap * (own.len() - 1) as f32;
    let (w, h) = (own.iter().map(|s| s.0).sum::<f32>(), own.iter().map(|s| s.1).fold(0.0, f32::max));
    let across = (free.0 - gaps).max(10.0) / w.max(0.1);
    let down = free.1.max(10.0) / h.max(0.1);
    match zoom {
        Zoom::Fit => across.min(down),
        Zoom::Width => across,
        Zoom::Free(z) => z,
    }
    .clamp(LEAST, MOST)
}

impl Plan {
    /// The page that is seen the most, looking from there.
    pub fn current(&self, scroll: Point, room: Point) -> usize {
        let window = rect(scroll.0, scroll.1, room.0, room.1);
        let seen = |r: &RectF| shared(r, &window).map_or(0.0, |s| size(&s).1 / size(r).1.min(room.1).max(1.0));
        let best = self.places.iter().map(seen).enumerate().fold((0, 0.0), |best, (i, s)| if s > best.1 + 0.001 { (i, s) } else { best });
        best.0
    }

    /// The page under a point of the plan, or the nearest one.
    pub fn nearest(&self, p: Point) -> Option<usize> {
        let far = |r: &RectF| {
            let (dx, dy) = ((r.left - p.0).max(p.0 - r.right).max(0.0), (r.top - p.1).max(p.1 - r.bottom).max(0.0));
            dx.hypot(dy)
        };
        let known = self.places.iter().enumerate().filter(|(_, r)| r.right > r.left);
        known.min_by(|a, b| far(a.1).total_cmp(&far(b.1))).map(|(i, _)| i)
    }

    pub fn visible(&self, scroll: Point, room: Point) -> impl Iterator<Item = usize> {
        let window = rect(scroll.0, scroll.1, room.0, room.1);
        self.places.iter().enumerate().filter(move |(_, r)| shared(r, &window).is_some()).map(|(i, _)| i)
    }
}

/// Keeps a scroll where there is something to see.
pub fn within(scroll: Point, whole: Point, room: Point) -> Point {
    (scroll.0.clamp(0.0, (whole.0 - room.0).max(0.0)), scroll.1.clamp(0.0, (whole.1 - room.1).max(0.0)))
}

// Pages are drawn in pieces, so that a large one does not take a huge image of which only a part is seen.

/// Up to these pixels a page is drawn in one go.
const WHOLE: f32 = 9.0e6;
const PIECE: u32 = 1536;

/// A piece of a page: its column and row.
pub type Piece = (u16, u16);

/// How a page of that size on screen is cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    pub whole: (u32, u32),
    pub side: u32,
}

impl Cut {
    pub fn of(size: Point) -> Self {
        let whole = ((size.0.round() as u32).max(1), (size.1.round() as u32).max(1));
        Self { whole, side: if size.0 * size.1 <= WHOLE { whole.0.max(whole.1) } else { PIECE } }
    }

    pub fn piece(&self, (column, row): Piece) -> ((u32, u32), (u32, u32)) {
        let from = (column as u32 * self.side, row as u32 * self.side);
        (from, (self.side.min(self.whole.0 - from.0), self.side.min(self.whole.1 - from.1)))
    }

    /// Those that touch an area, given from 0 to 1.
    pub fn touching(&self, part: &RectF) -> Vec<Piece> {
        let count = |n: u32| n.div_ceil(self.side);
        let range = |from: f32, to: f32, whole: u32| {
            let (a, b) = (from.clamp(0.0, 1.0) * whole as f32 / self.side as f32, to.clamp(0.0, 1.0) * whole as f32 / self.side as f32);
            a.floor() as u32..(b.ceil() as u32).min(count(whole))
        };
        let rows = range(part.top, part.bottom, self.whole.1);
        rows.flat_map(|r| range(part.left, part.right, self.whole.0).map(move |c| (c as u16, r as u16))).collect()
    }
}

/// From a page as it is shown, turned and all, to the screen.
pub fn placed(place: &RectF, scroll: Point, corner: Point, zoom: f32) -> Affine {
    Affine::scale(zoom, zoom).then(Affine::shift(corner.0 + place.left - scroll.0, corner.1 + place.top - scroll.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Margins = Margins { edge: 10.0, gap: 5.0 };

    #[test]
    fn pages_go_down_the_middle() {
        let sizes = [(100.0, 200.0), (50.0, 100.0), (100.0, 200.0)];
        let plan = arrange(&sizes, Mode::Continuous, 2.0, (400.0, 300.0), M, 0);
        assert_eq!((plan.places[0].left, plan.places[0].top), (100.0, 10.0));
        assert_eq!((plan.places[1].left, plan.places[1].top), (150.0, 415.0));
        assert_eq!(plan.size, (400.0, 10.0 + 400.0 + 5.0 + 200.0 + 5.0 + 400.0 + 10.0));
        assert_eq!(plan.current((0.0, 0.0), (400.0, 300.0)), 0);
        assert_eq!(plan.current((0.0, 420.0), (400.0, 300.0)), 1);
        assert_eq!(plan.visible((0.0, 380.0), (400.0, 300.0)).collect::<Vec<_>>(), [0, 1, 2]);
        // A small one stays in the middle of the window.
        let small = arrange(&sizes[1..2], Mode::Continuous, 1.0, (400.0, 300.0), M, 0);
        assert_eq!((small.places[0].left, small.places[0].top, small.size), (175.0, 100.0, (400.0, 300.0)));
    }

    #[test]
    fn two_pages_go_beside_each_other() {
        let sizes = [(100.0, 200.0); 3];
        let plan = arrange(&sizes, Mode::Double, 1.0, (400.0, 300.0), M, 0);
        assert_eq!(rows(3, Mode::Double), [(0, 2), (2, 3)]);
        assert_eq!(plan.places[1].left - plan.places[0].right, 5.0);
        assert_eq!((plan.places[2].left, plan.places[2].top > plan.places[0].bottom), (150.0, true));
        // On its own, only the one that is seen has a place.
        let one = arrange(&sizes, Mode::Single, 1.0, (400.0, 300.0), M, 1);
        assert_eq!((size(&one.places[0]), size(&one.places[1])), ((0.0, 0.0), (100.0, 200.0)));
        assert_eq!(one.visible((0.0, 0.0), (400.0, 300.0)).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn a_page_fits_in_the_window() {
        let sizes = [(100.0, 200.0), (300.0, 100.0)];
        let room = (420.0, 220.0);
        assert_eq!(factor(Zoom::Fit, &sizes, Mode::Continuous, room, M, 0), 1.0);
        assert_eq!(factor(Zoom::Width, &sizes, Mode::Continuous, room, M, 0), 4.0);
        assert!((factor(Zoom::Fit, &sizes, Mode::Continuous, room, M, 1) - 4.0 / 3.0).abs() < 1e-3);
        assert_eq!(factor(Zoom::Free(900.0), &sizes, Mode::Continuous, room, M, 0), MOST);
        assert_eq!(factor(Zoom::Fit, &[], Mode::Double, room, M, 0), 1.0);
        let tiny = factor(Zoom::Fit, &sizes, Mode::Double, (1.0, 1.0), M, 0);
        assert!(tiny > 0.0);
    }

    #[test]
    fn large_pages_are_cut_and_only_what_is_seen_is_drawn() {
        let small = Cut::of((1000.0, 1400.0));
        assert_eq!(small.touching(&rect(0.4, 0.4, 0.1, 0.1)), [(0, 0)]);
        assert_eq!(small.piece((0, 0)), ((0, 0), (1000, 1400)));
        let large = Cut::of((5000.0, 7000.0));
        assert_eq!(large.touching(&rect(0.0, 0.0, 1.0, 1.0)).len(), 4 * 5);
        assert_eq!(large.touching(&rect(0.0, 0.0, 0.2, 0.1)), [(0, 0)]);
        assert_eq!(large.piece((3, 4)), ((4608, 6144), (392, 856)));
        // Together they are the whole page.
        let all: u32 = large.touching(&rect(0.0, 0.0, 1.0, 1.0)).iter().map(|p| large.piece(*p).1).map(|(w, h)| w * h).sum();
        assert_eq!(all, 5000 * 7000);
    }
}
