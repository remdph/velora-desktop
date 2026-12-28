//! Where the pages are seen: it keeps what has been drawn of each one, moves smoothly from one place to another, and
//! says what is missing.
//!
//! While something new is drawn, what there was of that page is stretched to stand for it. A page is never empty once
//! it has been seen.

use crate::engine::{Key, Want};
use crate::geometry::{Affine, Point, inside, shared, size};
use crate::sheet::{BLANK, Leaf, Page};
use crate::skin::{Loaded, Skin, checks, shadow};
use crate::tone::{self, Tone};
use crate::view::{self, Cut, Margins, Mode, Piece, Plan, Zoom};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use velora_core::anim::Glide;
use velora_core::gfx::{Bitmap, Canvas, Gfx, Pixels, RectF, rect};
use velora_core::theme::Color;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::Result;

/// A page as it was drawn at some size.
struct Layer {
    turn: u8,
    whole: (u32, u32),
    version: u32,
    pieces: HashMap<Piece, Bitmap>,
}

impl Layer {
    fn is(&self, k: &Key) -> bool {
        (self.turn, self.whole, self.version) == (k.turn, k.whole, k.version)
    }
}

/// Something of a page that has to stay in the same place of the screen while the size changes.
#[derive(Clone, Copy)]
struct Anchor {
    page: usize,
    /// In the page as it is seen, before the zoom.
    at: Point,
    screen: Point,
}

pub struct Stage {
    pub mode: Cell<Mode>,
    pub wish: Cell<Zoom>,
    /// Where it is on the window.
    pub room: Cell<RectF>,
    pub margins: Cell<Margins>,
    zoom: Cell<f32>,
    scroll: Cell<Point>,
    goal: Cell<Point>,
    /// The movements of the size and the place.
    zooming: Glide,
    across: Glide,
    down: Glide,
    anchor: Cell<Option<Anchor>>,
    current: Cell<usize>,
    layers: RefCell<HashMap<Leaf, Vec<Layer>>>,
    thumbs: RefCell<HashMap<Leaf, (Key, Bitmap)>>,
    pictures: RefCell<HashMap<Leaf, Rc<Loaded>>>,
    toned: RefCell<HashMap<u32, (Tone, usize, Bitmap)>>,
    versions: RefCell<HashMap<Leaf, u32>>,
    /// Without shadows nor white below, as in the dark.
    pub bare: Cell<bool>,
    /// Pictures whose file is not what it was: what is here is the only copy.
    pub pinned: RefCell<HashSet<Leaf>>,
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            mode: Cell::default(),
            wish: Cell::new(Zoom::Fit),
            room: Cell::default(),
            margins: Cell::new(Margins { edge: 16.0, gap: 14.0 }),
            zoom: Cell::new(1.0),
            scroll: Cell::default(),
            goal: Cell::default(),
            zooming: Glide::default(),
            across: Glide::default(),
            down: Glide::default(),
            anchor: Cell::default(),
            current: Cell::default(),
            layers: RefCell::default(),
            thumbs: RefCell::default(),
            pictures: RefCell::default(),
            toned: RefCell::default(),
            versions: RefCell::default(),
            bare: Cell::default(),
            pinned: RefCell::default(),
        }
    }
}

type Pages = [Rc<Page>];

/// Pixels of a page per pixel of the screen from which each one is seen as a square.
const SQUARES: f32 = 3.0;

impl Stage {
    pub fn space(&self) -> Point {
        size(&self.room.get())
    }

    fn corner(&self) -> Point {
        let r = self.room.get();
        (r.left, r.top)
    }

    pub fn zoom(&self) -> f32 {
        self.zoom.get()
    }

    /// The size it is going to.
    pub fn aim(&self, pages: &Pages) -> f32 {
        let sizes: Vec<Point> = pages.iter().map(|p| p.room()).collect();
        view::factor(self.wish.get(), &sizes, self.mode.get(), self.space(), self.margins.get(), self.current.get())
    }

    pub fn plan(&self, pages: &Pages, zoom: f32) -> Plan {
        let sizes: Vec<Point> = pages.iter().map(|p| p.room()).collect();
        view::arrange(&sizes, self.mode.get(), zoom, self.space(), self.margins.get(), self.current.get())
    }

    pub fn current(&self) -> usize {
        self.current.get()
    }

    /// From a page as it is seen to the window.
    pub fn place(&self, pages: &Pages, index: usize) -> Affine {
        let plan = self.plan(pages, self.zoom.get());
        plan.places.get(index).map_or(Affine::SAME, |r| view::placed(r, self.rounded(), self.corner(), self.zoom.get()))
    }

    /// Letters are only sharp on whole pixels.
    fn rounded(&self) -> Point {
        let (x, y) = self.scroll.get();
        (x.round(), y.round())
    }

    /// The page under a point of the window, and where in it, as it is seen. Outside of all, the nearest.
    pub fn at(&self, pages: &Pages, p: Point) -> Option<(usize, Point)> {
        let plan = self.plan(pages, self.zoom.get());
        let ((left, top), (sx, sy)) = (self.corner(), self.rounded());
        let index = plan.nearest((p.0 - left + sx, p.1 - top + sy))?;
        Some((index, self.place(pages, index).inverse().at(p)))
    }

    pub fn is_on_page(&self, pages: &Pages, p: Point) -> bool {
        self.at(pages, p).is_some_and(|(i, at)| {
            let (w, h) = pages[i].room();
            inside(&rect(0.0, 0.0, w, h), at)
        })
    }

    // Moving.

    /// Changes the size, keeping what is at a point of the window where it is.
    pub fn zoom_to(&self, pages: &Pages, wish: Zoom, around: Option<Point>) {
        let r = self.room.get();
        let screen = around.filter(|p| inside(&r, *p)).unwrap_or(((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0));
        let anchor = self.at(pages, screen).map(|(page, at)| Anchor { page, at, screen });
        self.wish.set(wish);
        self.anchor.set(anchor);
    }

    pub fn zoom_by(&self, pages: &Pages, factor: f32, around: Option<Point>) {
        let to = (self.aim(pages) * factor).clamp(view::LEAST, view::MOST);
        self.zoom_to(pages, Zoom::Free(to), around);
    }

    pub fn scroll_by(&self, pages: &Pages, dx: f32, dy: f32) {
        self.anchor.set(None);
        let (x, y) = self.goal.get();
        self.scroll_to(pages, (x + dx, y + dy), true);
    }

    pub fn scroll_to(&self, pages: &Pages, to: Point, smoothly: bool) {
        let to = view::within(to, self.plan(pages, self.zoom.get()).size, self.space());
        self.goal.set(to);
        if !smoothly {
            self.scroll.set(to);
        }
    }

    pub fn scrolled(&self) -> Point {
        self.goal.get()
    }

    /// Goes to a page, and to a height of it if there is one.
    pub fn go(&self, pages: &Pages, index: usize, height: Option<f32>, smoothly: bool) {
        let index = index.min(pages.len().saturating_sub(1));
        if self.mode.get() == Mode::Single && self.current.get() != index {
            self.current.set(index);
            self.anchor.set(None);
            self.scroll.set((0.0, 0.0));
            self.goal.set((0.0, 0.0));
            self.settle(pages);
        }
        let plan = self.plan(pages, self.zoom.get());
        let Some(r) = plan.places.get(index) else { return };
        let gap = self.margins.get().edge;
        let y = match height {
            Some(h) => r.top + pages[index].seen().at((0.0, h)).1.max(0.0) * self.zoom.get() - self.space().1 * 0.18,
            None => r.top - gap,
        };
        let x = if r.right - r.left <= self.space().0 { (plan.size.0 - self.space().0) / 2.0 } else { self.goal.get().0.clamp(r.left - gap, r.right) };
        self.scroll_to(pages, (x, y), smoothly);
    }

    /// Brings an area of a page to where it can be seen, if it is not.
    pub fn reveal(&self, pages: &Pages, index: usize, area: &RectF) {
        if self.mode.get() == Mode::Single && self.current.get() != index {
            self.go(pages, index, None, false);
        }
        let plan = self.plan(pages, self.zoom.get());
        let Some(place) = plan.places.get(index) else { return };
        let r = view::placed(place, (0.0, 0.0), (0.0, 0.0), self.zoom.get()).area(area);
        let ((x, y), (w, h)) = (self.goal.get(), self.space());
        let edge = 40.0;
        let ny = if r.top < y + edge || r.bottom > y + h - edge { (r.top + r.bottom - h) / 2.0 } else { y };
        let nx = if r.left < x + edge || r.right > x + w - edge { (r.left + r.right - w) / 2.0 } else { x };
        self.scroll_to(pages, (nx, ny), true);
    }

    /// Puts everything where it is going, without the way there.
    pub fn settle(&self, pages: &Pages) {
        self.zoom.set(self.aim(pages));
        self.follow_anchor(pages);
        let to = view::within(self.goal.get(), self.plan(pages, self.zoom.get()).size, self.space());
        self.goal.set(to);
        self.scroll.set(to);
    }

    fn follow_anchor(&self, pages: &Pages) {
        let Some(a) = self.anchor.get().filter(|a| a.page < pages.len()) else { return };
        let zoom = self.zoom.get();
        let plan = self.plan(pages, zoom);
        let (r, (left, top)) = (plan.places[a.page], self.corner());
        let to = (r.left + a.at.0 * zoom - (a.screen.0 - left), r.top + a.at.1 * zoom - (a.screen.1 - top));
        let to = view::within(to, plan.size, self.space());
        self.scroll.set(to);
        self.goal.set(to);
    }

    /// A moment passes. Returns whether something is still moving.
    pub fn step(&self, pages: &Pages, elapsed: f32) -> bool {
        let aim = self.aim(pages);
        let mut moving = false;
        if self.zoom.get() != aim {
            if self.anchor.get().is_none() {
                // The window changed its size, or the page did: there is nothing to look at on the way.
                let r = self.room.get();
                let middle = ((r.left + r.right) / 2.0, r.top);
                let anchor = self.at(pages, middle).map(|(page, at)| Anchor { page, at, screen: middle });
                self.zoom.set(aim);
                self.anchor.set(anchor);
                self.follow_anchor(pages);
                self.anchor.set(None);
            } else {
                // Each step is a part of what is left, as the eye measures sizes.
                self.zoom.set(self.zooming.go(self.zoom.get().ln(), aim.ln(), elapsed, 32.0, 0.002).exp());
                if (self.zoom.get() / aim - 1.0).abs() < 0.0021 {
                    self.zoom.set(aim);
                }
                self.follow_anchor(pages);
                moving = self.zoom.get() != aim;
            }
        }
        if !moving {
            self.anchor.set(None);
            let goal = view::within(self.goal.get(), self.plan(pages, self.zoom.get()).size, self.space());
            self.goal.set(goal);
            let (x, y) = self.scroll.get();
            let now = (self.across.go(x, goal.0, elapsed, 30.0, 0.5), self.down.go(y, goal.1, elapsed, 30.0, 0.5));
            self.scroll.set(now);
            moving = now != goal;
        }
        if self.mode.get() != Mode::Single {
            self.current.set(self.plan(pages, self.zoom.get()).current(self.scroll.get(), self.space()));
        } else {
            self.current.set(self.current.get().min(pages.len().saturating_sub(1)));
        }
        moving
    }

    // What has been drawn.

    fn version(&self, leaf: Leaf) -> u32 {
        self.versions.borrow().get(&leaf).copied().unwrap_or(0)
    }

    /// A page is not what it was: it has to be drawn again.
    pub fn outdated(&self, leaf: Leaf) {
        *self.versions.borrow_mut().entry(leaf).or_default() += 1;
    }

    pub fn drawn(&self, gfx: &Gfx, key: Key, pixels: &Pixels) {
        let Ok(bitmap) = gfx.bitmap(pixels) else { return };
        if key.small {
            self.thumbs.borrow_mut().insert(key.leaf, (key, bitmap));
            return;
        }
        let mut layers = self.layers.borrow_mut();
        let own = layers.entry(key.leaf).or_default();
        let at = own.iter().position(|l| l.is(&key)).unwrap_or_else(|| {
            own.push(Layer { turn: key.turn, whole: key.whole, version: key.version, pieces: HashMap::new() });
            own.len() - 1
        });
        own[at].pieces.insert(key.piece, bitmap);
        let count = own.len();
        if count > 3 {
            own.remove(0);
        }
    }

    pub fn loaded(&self, gfx: &Gfx, leaf: Leaf, pixels: Arc<Pixels>) {
        // What does not fit in the graphics card is seen smaller. The file is always made from all of it.
        let small = (pixels.width.max(pixels.height) > crate::picture::LIMIT).then(|| {
            let f = crate::picture::LIMIT as f32 / pixels.width.max(pixels.height) as f32;
            crate::picture::resized(&pixels, ((pixels.width as f32 * f) as u32, (pixels.height as f32 * f) as u32)).ok()
        });
        let shown = small.flatten();
        let Ok(bitmap) = gfx.bitmap(shown.as_ref().unwrap_or(&pixels)) else { return };
        let clear = pixels.data.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
        self.pictures.borrow_mut().insert(leaf, Rc::new(Loaded { pixels, bitmap, clear }));
    }

    pub fn picture(&self, leaf: Leaf) -> Option<Rc<Loaded>> {
        self.pictures.borrow().get(&leaf).cloned()
    }

    /// The graphics card is another: nothing of what was in it is there.
    pub fn forget_bitmaps(&self, gfx: &Gfx) {
        self.layers.borrow_mut().clear();
        self.thumbs.borrow_mut().clear();
        self.toned.borrow_mut().clear();
        let old = std::mem::take(&mut *self.pictures.borrow_mut());
        old.into_iter().for_each(|(leaf, p)| self.loaded(gfx, leaf, p.pixels.clone()));
    }

    /// Another document.
    pub fn forget_all(&self, gfx: &Gfx) {
        self.pictures.borrow_mut().clear();
        self.pinned.borrow_mut().clear();
        self.forget_bitmaps(gfx);
        // Numbers do not go back: something of the last one may still be on its way.
        self.versions.borrow_mut().values_mut().for_each(|v| *v += 1);
        self.anchor.set(None);
        self.current.set(0);
        self.scroll.set((0.0, 0.0));
        self.goal.set((0.0, 0.0));
    }

    fn key(&self, page: &Page, zoom: f32) -> (Key, Cut) {
        // The part that was cut out is a part of the whole, which is what gets drawn.
        let (w, h) = if page.turn % 2 == 1 { (page.size.1, page.size.0) } else { page.size };
        let cut = Cut::of((w * zoom, h * zoom));
        (Key { leaf: page.leaf, turn: page.turn, whole: cut.whole, piece: (0, 0), version: self.version(page.leaf), small: false }, cut)
    }

    /// Where the whole page would be, if a part of it was cut out, from the part that is seen.
    fn whole_place(page: &Page, zoom: f32) -> RectF {
        let part = page.part();
        let full = Affine::shift(-part.left, -part.top).then(Affine::turn(page.turn, size(&part)));
        let r = full.area(&rect(0.0, 0.0, page.size.0, page.size.1));
        RectF { left: r.left * zoom, top: r.top * zoom, right: r.right * zoom, bottom: r.bottom * zoom }
    }

    /// What has to be drawn, the most urgent first, and the pictures that have to be read.
    pub fn missing(&self, pages: &Pages, thumbs: &[usize], thumb: f32) -> (Vec<Want>, Vec<Leaf>) {
        let zoom = self.aim(pages);
        let plan = self.plan(pages, self.zoom.get());
        let scroll = self.scroll.get();
        let mut seen: Vec<usize> = plan.visible(scroll, self.space()).collect();
        let current = self.current.get();
        seen.sort_by_key(|i| i.abs_diff(current));
        // The next ones, so that they are ready when they come.
        let last = seen.iter().copied().max().unwrap_or(0);
        let first = seen.iter().copied().min().unwrap_or(0);
        let near = [last + 1, first.wrapping_sub(1), last + 2];
        let mut wants = Vec::new();
        let mut pictures = Vec::new();
        let layers = self.layers.borrow();
        let window = rect(scroll.0, scroll.1, self.space().0, self.space().1);
        let mut add = |i: usize, all: bool| {
            let Some(page) = pages.get(i).filter(|p| p.leaf != BLANK) else { return };
            if page.picture {
                if !self.pictures.borrow().contains_key(&page.leaf) && !pictures.contains(&page.leaf) {
                    pictures.push(page.leaf);
                }
                return;
            }
            let (key, cut) = self.key(page, zoom);
            // Which part of the whole page is on the window.
            let place = plan.places[i];
            let whole = Self::whole_place(page, self.zoom.get());
            let (w, h) = size(&whole);
            let part = if all {
                shared(&rect(-whole.left / w, -whole.top / h, size(&place).0 / w, size(&place).1 / h), &rect(0.0, 0.0, 1.0, 1.0))
            } else {
                shared(&place, &window).map(|r| RectF {
                    left: (r.left - place.left - whole.left) / w,
                    top: (r.top - place.top - whole.top) / h,
                    right: (r.right - place.left - whole.left) / w,
                    bottom: (r.bottom - place.top - whole.top) / h,
                })
            };
            let Some(part) = part else { return };
            let there = layers.get(&page.leaf).and_then(|l| l.iter().find(|l| l.is(&key)));
            for piece in cut.touching(&part).into_iter().filter(|p| there.is_none_or(|l| !l.pieces.contains_key(p))) {
                let (from, size) = cut.piece(piece);
                wants.push(Want { key: Key { piece, ..key }, from, part: size });
            }
        };
        seen.iter().for_each(|i| add(*i, false));
        // Only when they are drawn in one go: of large ones, who knows which part will be seen.
        let small = |i: &usize| pages.get(*i).is_some_and(|p| Cut::of((p.size.0 * zoom, p.size.1 * zoom)).touching(&rect(0.0, 0.0, 1.0, 1.0)).len() == 1);
        let near: Vec<usize> = near.into_iter().filter(|i| *i < pages.len() && small(i)).collect();
        let (mut after, mut later) = (Vec::new(), Vec::new());
        for i in thumbs {
            let Some(page) = pages.get(*i).filter(|p| p.leaf != BLANK) else { continue };
            if page.picture {
                later.push(page.leaf);
                continue;
            }
            let key = self.thumb_key(page, thumb);
            if self.thumbs.borrow().get(&page.leaf).is_none_or(|(k, _)| *k != key) {
                after.push(Want { key, from: (0, 0), part: key.whole });
            }
        }
        near.iter().for_each(|i| add(*i, true));
        // Thumbnails go after what is seen and before what is not.
        let shown = wants.iter().take_while(|w| seen.iter().any(|i| pages[*i].leaf == w.key.leaf)).count();
        wants.splice(shown..shown, after);
        for leaf in later {
            if !self.pictures.borrow().contains_key(&leaf) && !pictures.contains(&leaf) {
                pictures.push(leaf);
            }
        }
        (wants, pictures)
    }

    fn thumb_key(&self, page: &Page, side: f32) -> Key {
        let f = side / page.size.0.max(page.size.1).max(1.0);
        let whole = ((page.size.0 * f).round().max(1.0) as u32, (page.size.1 * f).round().max(1.0) as u32);
        Key { leaf: page.leaf, turn: 0, whole, piece: (0, 0), version: self.version(page.leaf), small: true }
    }

    /// Lets go of what is far from what is seen.
    pub fn tidy(&self, pages: &Pages, keep: &[usize]) {
        let plan = self.plan(pages, self.zoom.get());
        let seen: Vec<usize> = plan.visible(self.scroll.get(), self.space()).collect();
        let (first, last) = (seen.iter().min().copied().unwrap_or(0), seen.iter().max().copied().unwrap_or(0));
        let near: HashSet<Leaf> = pages.iter().enumerate().filter(|(i, _)| i + 3 >= first && *i <= last + 3).map(|(_, p)| p.leaf).collect();
        self.layers.borrow_mut().retain(|leaf, _| near.contains(leaf));
        // Pictures take more, and reading them again takes longer.
        let kept: HashSet<Leaf> = keep.iter().filter_map(|i| pages.get(*i)).map(|p| p.leaf).collect();
        let mut pictures = self.pictures.borrow_mut();
        let bytes: usize = pictures.values().map(|p| p.pixels.data.len()).sum();
        if bytes > 900_000_000 {
            let pinned = self.pinned.borrow();
            pictures.retain(|leaf, _| near.contains(leaf) || kept.contains(leaf) || pinned.contains(leaf));
        }
    }

    // Painting.

    /// The picture of a page with its own colours, or the ones it was given.
    fn dressed(&self, gfx: &Gfx, page: &Page) -> Option<(Bitmap, bool)> {
        let loaded = self.pictures.borrow().get(&page.leaf).cloned();
        let own = page.pixels.as_ref();
        let identity = own.map_or(0, |p| Arc::as_ptr(p) as usize);
        if page.tone == Tone::default() && own.is_none() {
            return loaded.map(|l| (l.bitmap.clone(), l.clear));
        }
        let mut toned = self.toned.borrow_mut();
        if let Some((tone, id, bitmap)) = toned.get(&page.id)
            && *tone == page.tone
            && *id == identity
        {
            return Some((bitmap.clone(), true));
        }
        let base = match own {
            Some(p) => gfx.bitmap(p).ok()?,
            None => loaded?.bitmap.clone(),
        };
        let made = if page.tone == Tone::default() { base } else { tone::apply(gfx, &base, &page.tone).ok()? };
        toned.insert(page.id, (page.tone, identity, made.clone()));
        Some((made, true))
    }

    /// Draws what there is of a page inside `r`, which it fills.
    fn sheet(&self, c: &Canvas, skin: &Skin, page: &Page, r: RectF, small: bool) {
        let (w, _) = page.room();
        let zoom = (r.right - r.left) / w.max(0.01);
        if page.picture {
            let there = page.seen().then(Affine::scale(zoom, zoom)).then(Affine::shift(r.left, r.top));
            if let Some((bitmap, clear)) = self.dressed(&skin.gfx, page) {
                if clear {
                    checks(c, r, (8.0 * skin.s).round());
                }
                let filter = if zoom >= SQUARES { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
                c.clipped(r, || unsafe {
                    c.dc.SetTransform(&there.matrix());
                    c.dc.DrawBitmap(&bitmap, Some(&rect(0.0, 0.0, page.size.0, page.size.1)), 1.0, filter, None, None);
                    c.dc.SetTransform(&Affine::SAME.matrix());
                });
            } else {
                c.fill(r, Color::rgba(127, 127, 127, 40));
            }
            return;
        }
        c.fill(r, Color::rgb(255, 255, 255));
        if page.leaf == BLANK {
            return;
        }
        let whole = Self::whole_place(page, zoom);
        let place = RectF { left: r.left + whole.left, top: r.top + whole.top, right: r.left + whole.right, bottom: r.top + whole.bottom };
        c.clipped(r, || {
            let exact = self.key(page, zoom).0;
            let layers = self.layers.borrow();
            let own = layers.get(&page.leaf);
            // For the side, the small one is enough, and looks better than a large one made small.
            let ready = !small && own.is_some_and(|l| l.iter().any(|l| l.turn == page.turn));
            if !ready && let Some((_, bitmap)) = self.thumbs.borrow().get(&page.leaf) {
                // It was drawn without turning.
                let (pw, ph) = page.size;
                let there = Affine::turn(page.turn, (pw, ph)).then(Affine::scale(zoom, zoom)).then(Affine::shift(place.left, place.top));
                unsafe {
                    c.dc.SetTransform(&there.matrix());
                    c.dc.DrawBitmap(bitmap, Some(&rect(0.0, 0.0, pw, ph)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                    c.dc.SetTransform(&Affine::SAME.matrix());
                }
            }
            if small && self.thumbs.borrow().contains_key(&page.leaf) {
                return;
            }
            let Some(own) = own else { return };
            let mut order: Vec<&Layer> = own.iter().filter(|l| l.turn == page.turn).collect();
            order.sort_by_key(|l| l.is(&exact));
            for layer in order {
                let (fx, fy) = ((place.right - place.left) / layer.whole.0 as f32, (place.bottom - place.top) / layer.whole.1 as f32);
                let cut = Cut::of((layer.whole.0 as f32, layer.whole.1 as f32));
                let same = layer.is(&exact);
                for (piece, bitmap) in &layer.pieces {
                    let (from, part) = cut.piece(*piece);
                    if same {
                        c.blit(bitmap, (place.left + from.0 as f32).round(), (place.top + from.1 as f32).round());
                    } else {
                        let to = rect(place.left + from.0 as f32 * fx, place.top + from.1 as f32 * fy, part.0 as f32 * fx, part.1 as f32 * fy);
                        c.image(bitmap, to, 1.0);
                    }
                }
            }
        });
    }

    /// Paints everything that is seen. `over` paints on each page, given how to go from it to the window.
    pub fn paint(&self, c: &Canvas, skin: &Skin, pages: &Pages, over: &dyn Fn(&Canvas, usize, Affine) -> Result<()>) -> Result<()> {
        let plan = self.plan(pages, self.zoom.get());
        let mut result = Ok(());
        let (scroll, corner) = (self.rounded(), self.corner());
        c.clipped(self.room.get(), || {
            for i in plan.visible(scroll, self.space()) {
                let place = plan.places[i];
                let r = RectF { left: corner.0 + place.left - scroll.0, top: corner.1 + place.top - scroll.1, right: corner.0 + place.right - scroll.0, bottom: corner.1 + place.bottom - scroll.1 };
                let r = RectF { left: r.left.round(), top: r.top.round(), right: r.right.round(), bottom: r.bottom.round() };
                if !self.bare.get() {
                    shadow(c, r, skin.s, 1.0);
                }
                self.sheet(c, skin, &pages[i], r, false);
                c.clipped(r, || {
                    if let Err(e) = over(c, i, pages[i].seen().then(view::placed(&place, scroll, corner, self.zoom.get()))) {
                        result = Err(e);
                    }
                });
            }
        });
        result
    }

    /// The pieces that the magnifier needs to be sharp.
    pub fn missing_in_loupe(&self, pages: &Pages, p: Point, radius: f32, power: f32) -> Vec<Want> {
        let zoom = self.zoom.get() * power;
        let Some((index, at)) = self.at(pages, p) else { return Vec::new() };
        let Some(page) = pages.get(index).filter(|p| !p.picture && p.leaf != BLANK) else { return Vec::new() };
        let (key, cut) = self.key(page, zoom);
        let whole = Self::whole_place(page, zoom);
        let (w, h) = size(&whole);
        let (x, y) = ((at.0 * zoom - whole.left) / w, (at.1 * zoom - whole.top) / h);
        let part = RectF { left: x - radius / w, top: y - radius / h, right: x + radius / w, bottom: y + radius / h };
        let layers = self.layers.borrow();
        let there = layers.get(&page.leaf).and_then(|l| l.iter().find(|l| l.is(&key)));
        let missing = cut.touching(&part).into_iter().filter(|p| there.is_none_or(|l| !l.pieces.contains_key(p)));
        missing.map(|piece| Want { key: Key { piece, ..key }, from: cut.piece(piece).0, part: cut.piece(piece).1 }).collect()
    }

    /// The same as [`Self::paint`], larger, in a circle around a point.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_loupe(&self, c: &Canvas, skin: &Skin, pages: &Pages, p: Point, radius: f32, power: f32, over: &dyn Fn(&Canvas, usize, Affine) -> Result<()>) -> Result<()> {
        let plan = self.plan(pages, self.zoom.get());
        let (scroll, corner) = (self.rounded(), self.corner());
        let circle = D2D1_ELLIPSE { point: windows_numerics::Vector2 { x: p.0, y: p.1 }, radiusX: radius, radiusY: radius };
        unsafe {
            let shape: ID2D1Geometry = windows::core::Interface::cast(&c.dc.GetFactory()?.CreateEllipseGeometry(&circle)?)?;
            c.fill_round(rect(p.0 - radius - 3.0, p.1 - radius, 2.0 * radius + 6.0, 2.0 * radius + 8.0), radius + 3.0, Color::rgba(0, 0, 0, 70));
            let around = rect(p.0 - radius, p.1 - radius, 2.0 * radius, 2.0 * radius);
            let layer = D2D1_LAYER_PARAMETERS1 {
                contentBounds: around,
                geometricMask: std::mem::ManuallyDrop::new(Some(shape)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Affine::SAME.matrix(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            c.dc.PushLayer(&layer, None);
            c.fill(around, skin.desk());
            let mut result = Ok(());
            for i in plan.visible(scroll, self.space()) {
                let place = plan.places[i];
                let there = view::placed(&place, scroll, corner, self.zoom.get());
                let large = there.then(Affine::shift(-p.0, -p.1)).then(Affine::scale(power, power)).then(Affine::shift(p.0, p.1));
                let (w, h) = pages[i].room();
                let r = large.area(&rect(0.0, 0.0, w, h));
                if shared(&r, &around).is_some() {
                    self.sheet(c, skin, &pages[i], r, false);
                    result = result.and(over(c, i, pages[i].seen().then(large)));
                }
            }
            c.dc.PopLayer();
            drop(std::mem::ManuallyDrop::into_inner(layer.geometricMask));
            c.stroke_round(around, radius, 3.0 * skin.s, Color::rgb(0xF2, 0xF2, 0xF2));
            c.stroke_round(around, radius, 1.0 * skin.s, Color::rgba(0, 0, 0, 90));
            result
        }
    }

    /// Paints a page small, somewhere else.
    pub fn paint_thumb(&self, c: &Canvas, skin: &Skin, page: &Page, r: RectF) {
        self.sheet(c, skin, page, r, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(sizes: &[Point]) -> Vec<Rc<Page>> {
        sizes.iter().enumerate().map(|(i, s)| Rc::new(Page::new(i as u32, Leaf { source: 0, index: i as u32 }, *s, false))).collect()
    }

    fn stage() -> Stage {
        let s = Stage::default();
        s.room.set(rect(200.0, 50.0, 800.0, 600.0));
        s.margins.set(Margins { edge: 10.0, gap: 10.0 });
        s
    }

    fn end(s: &Stage, p: &Pages) -> u32 {
        let mut steps = 0;
        while s.step(p, 1.0 / 60.0) {
            steps += 1;
            assert!(steps < 600, "it never arrives");
        }
        steps
    }

    #[test]
    fn what_is_under_the_pointer_stays_there_while_it_grows() {
        let (s, p) = (stage(), pages(&[(600.0, 800.0); 5]));
        s.wish.set(Zoom::Width);
        s.settle(&p);
        s.scroll_to(&p, (0.0, 900.0), false);
        let pointer = (500.0, 300.0);
        let before = s.at(&p, pointer).unwrap();
        s.zoom_by(&p, 2.0, Some(pointer));
        assert!(end(&s, &p) > 5, "it is seen growing");
        let after = s.at(&p, pointer).unwrap();
        assert_eq!(before.0, after.0);
        assert!((before.1.0 - after.1.0).abs() < 1.0 && (before.1.1 - after.1.1).abs() < 1.0, "{before:?} {after:?}");
    }

    #[test]
    fn going_to_a_page_gets_there_and_says_so() {
        let (s, p) = (stage(), pages(&[(600.0, 800.0); 9]));
        s.wish.set(Zoom::Width);
        s.settle(&p);
        s.go(&p, 6, None, true);
        end(&s, &p);
        assert_eq!(s.current(), 6);
        assert!((s.place(&p, 6).at((0.0, 0.0)).1 - 60.0).abs() < 1.5);
        s.mode.set(Mode::Single);
        s.go(&p, 2, None, true);
        end(&s, &p);
        assert_eq!((s.current(), s.at(&p, (600.0, 300.0)).unwrap().0), (2, 2));
        // What does not exist is the last one.
        s.go(&p, 99, None, true);
        assert_eq!(s.current(), 8);
    }

    #[test]
    fn only_what_is_seen_is_asked_for_and_only_once() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let (s, p) = (stage(), pages(&[(600.0, 800.0); 40]));
        s.wish.set(Zoom::Width);
        s.settle(&p);
        let (wants, _) = s.missing(&p, &[0, 1], 100.0);
        let leaves: Vec<(u32, bool)> = wants.iter().map(|w| (w.key.leaf.index, w.key.small)).collect();
        assert_eq!(leaves, [(0, false), (0, true), (1, true), (1, false), (2, false)]);
        let gfx = Gfx::new().unwrap();
        for w in &wants {
            s.drawn(&gfx, w.key, &Pixels { width: 1, height: 1, data: vec![255; 4] });
        }
        assert!(s.missing(&p, &[0, 1], 100.0).0.is_empty());
        s.outdated(p[0].leaf);
        assert_eq!(s.missing(&p, &[0], 100.0).0.len(), 2, "the page and its thumbnail");
        // Of a page as large as a wall, the piece that is on the window.
        s.zoom_to(&p, Zoom::Free(20.0), None);
        s.settle(&p);
        let (wants, _) = s.missing(&p, &[], 100.0);
        assert!((1..=4).contains(&wants.len()), "{}", wants.len());
    }

    #[test]
    fn a_page_that_was_cut_asks_for_the_whole_at_its_size() {
        let s = stage();
        let mut one = Page::new(0, Leaf { source: 0, index: 0 }, (600.0, 800.0), false);
        one.cut(&rect(300.0, 400.0, 300.0, 400.0));
        one.rotate(1);
        let p = [Rc::new(one)];
        s.settle(&p);
        // 400 by 300 seen, in 780 by 580.
        let zoom = s.zoom();
        assert!((zoom - 580.0 / 300.0).abs() < 1e-3 || (zoom - 780.0 / 400.0).abs() < 1e-3, "{zoom}");
        let whole = Stage::whole_place(&p[0], 1.0);
        // The lower right corner of the page, once turned, is on the left.
        assert_eq!((whole.left, whole.top, whole.right, whole.bottom), (0.0, -300.0, 800.0, 300.0));
        assert_eq!(s.missing(&p, &[], 100.0).0[0].key.whole, ((800.0 * zoom).round() as u32, (600.0 * zoom).round() as u32));
    }
}
