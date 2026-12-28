//! The document as the user has left it: which pages, in which order, how each one is seen and what is written on it.
//!
//! Nothing of the original is touched: this is only a description of it. That makes going back as easy as keeping the
//! description there was before.

use crate::geometry::{Affine, Point, size};
use crate::marks::Mark;
use crate::pdf::Change;
use crate::tone::Tone;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use velora_core::gfx::{Pixels, RectF};

/// A page of a file, or a picture of one: which file, and which one of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Leaf {
    pub source: u32,
    pub index: u32,
}

/// Has nothing in it.
pub const BLANK: Leaf = Leaf { source: u32::MAX, index: 0 };

#[derive(Clone)]
pub struct Page {
    /// Its own as long as the document is open, wherever it goes.
    pub id: u32,
    pub leaf: Leaf,
    /// In points, or in pixels of a picture, before anything is done to it.
    pub size: Point,
    pub picture: bool,
    pub turn: u8,
    /// Seen as in a mirror, before it is turned.
    pub mirror: bool,
    pub crop: Option<RectF>,
    pub tone: Tone,
    /// What a picture is to measure when it is saved.
    pub target: Option<(u32, u32)>,
    /// Instead of those of the file, when some were erased.
    pub pixels: Option<Arc<Pixels>>,
    /// `None` while they are the ones the file had.
    pub marks: Option<Arc<Vec<Mark>>>,
    pub changes: Arc<HashMap<usize, Change>>,
}

impl PartialEq for Page {
    fn eq(&self, o: &Self) -> bool {
        let same_pixels = match (&self.pixels, &o.pixels) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() == b.is_none(),
        };
        let crop = |c: &Option<RectF>| c.map(|r| [r.left, r.top, r.right, r.bottom]);
        same_pixels
            && (self.id, self.leaf, self.turn, self.mirror, self.target) == (o.id, o.leaf, o.turn, o.mirror, o.target)
            && crop(&self.crop) == crop(&o.crop)
            && self.tone == o.tone
            && self.marks == o.marks
            && self.changes == o.changes
    }
}

impl Page {
    pub fn new(id: u32, leaf: Leaf, size: Point, picture: bool) -> Self {
        Self {
            id, leaf, size, picture, turn: 0, mirror: false, crop: None, tone: Tone::default(), target: None, pixels: None, marks: None,
            changes: Arc::default(),
        }
    }

    /// The part that is seen.
    pub fn part(&self) -> RectF {
        self.crop.unwrap_or(RectF { left: 0.0, top: 0.0, right: self.size.0, bottom: self.size.1 })
    }

    /// What it measures as it is seen.
    pub fn room(&self) -> Point {
        let (w, h) = size(&self.part());
        if self.turn % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// From the page as it is in the file to how it is seen.
    pub fn seen(&self) -> Affine {
        let part = self.part();
        let (w, h) = size(&part);
        let mirror = if self.mirror { Affine { a: -1.0, e: w, ..Affine::SAME } } else { Affine::SAME };
        Affine::shift(-part.left, -part.top).then(mirror).then(Affine::turn(self.turn, (w, h)))
    }

    /// Turns it to the right, as it is seen.
    pub fn rotate(&mut self, quarters: u8) {
        self.turn = (self.turn + quarters) % 4;
        if quarters % 2 == 1 {
            self.target = self.target.map(|(w, h)| (h, w));
        }
    }

    /// Turns it over as it is seen: from side to side, or upside down.
    pub fn flip(&mut self, sideways: bool) {
        // Over after a turn is the same as over before the opposite one.
        self.turn = (4 - self.turn) % 4;
        self.mirror = !self.mirror;
        if !sideways {
            self.turn = (self.turn + 2) % 4;
        }
    }

    /// Leaves only an area, given as it is seen.
    pub fn cut(&mut self, area: &RectF) {
        let area = self.seen().inverse().area(area);
        let part = self.part();
        let (was, factor) = (size(&part), self.target.map(|t| self.scale_of(t)));
        let new = RectF { left: area.left.max(part.left), top: area.top.max(part.top), right: area.right.min(part.right), bottom: area.bottom.min(part.bottom) };
        let new = if self.picture { RectF { left: new.left.round(), top: new.top.round(), right: new.right.round(), bottom: new.bottom.round() } } else { new };
        if size(&new).0 < 1.0 || size(&new).1 < 1.0 || size(&new) == was {
            return;
        }
        self.crop = Some(new);
        // It keeps the scale it was to have.
        self.target = factor.map(|(x, y)| {
            let (w, h) = self.room();
            (((w * x).round() as u32).max(1), ((h * y).round() as u32).max(1))
        });
    }

    fn scale_of(&self, target: (u32, u32)) -> Point {
        let (w, h) = self.room();
        (target.0 as f32 / w, target.1 as f32 / h)
    }

    /// Pixels it will have when it is saved.
    pub fn pixels_wanted(&self) -> (u32, u32) {
        let (w, h) = self.room();
        self.target.unwrap_or(((w.round() as u32).max(1), (h.round() as u32).max(1)))
    }

    #[cfg(test)]
    pub fn is_as_it_was(&self) -> bool {
        *self == Self { id: self.id, ..Self::new(self.id, self.leaf, self.size, self.picture) }
    }
}

/// The pages in their order, and how many times something was written in the forms.
#[derive(Clone, Default, PartialEq)]
pub struct State {
    pub pages: Vec<Rc<Page>>,
    pub written: u64,
}

/// The document with what it was before.
#[derive(Default)]
pub struct Story {
    now: State,
    past: Vec<(&'static str, State)>,
    future: Vec<(&'static str, State)>,
    saved: State,
    next: u32,
    /// Whether the next change may join the last one.
    open: bool,
}

/// Steps that can be taken back.
const STEPS: usize = 200;

impl Story {
    pub fn start(&mut self, pages: Vec<Page>) {
        self.next = pages.iter().map(|p| p.id + 1).max().unwrap_or(0).max(self.next);
        self.now = State { pages: pages.into_iter().map(Rc::new).collect(), written: 0 };
        self.saved = self.now.clone();
        self.past.clear();
        self.future.clear();
    }

    pub fn now(&self) -> &State {
        &self.now
    }

    pub fn page(&self, index: usize) -> Option<&Rc<Page>> {
        self.now.pages.get(index)
    }

    pub fn count(&self) -> usize {
        self.now.pages.len()
    }

    pub fn place_of(&self, id: u32) -> Option<usize> {
        self.now.pages.iter().position(|p| p.id == id)
    }

    pub fn new_id(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }

    /// Changes something, with a name for it. Changes in a row of the same thing that say so are taken back together.
    pub fn change(&mut self, name: &'static str, together: bool, change: impl FnOnce(&mut State)) -> bool {
        let before = self.now.clone();
        change(&mut self.now);
        if self.now == before {
            return false;
        }
        let goes_on = together && self.open && self.future.is_empty() && self.past.last().is_some_and(|(n, _)| *n == name);
        self.open = together;
        self.future.clear();
        if !goes_on {
            self.past.push((name, before));
            if self.past.len() > STEPS {
                self.past.remove(0);
            }
        }
        true
    }

    pub fn change_page(&mut self, index: usize, name: &'static str, together: bool, change: impl FnOnce(&mut Page)) -> bool {
        self.change(name, together, |s| {
            if let Some(p) = s.pages.get_mut(index) {
                change(Rc::make_mut(p));
            }
        })
    }

    /// Keeps the last change from joining the next.
    pub fn close_step(&mut self) {
        self.open = false;
    }

    pub fn undo(&mut self) -> bool {
        let Some((name, before)) = self.past.pop() else { return false };
        self.future.push((name, std::mem::replace(&mut self.now, before)));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((name, after)) = self.future.pop() else { return false };
        self.past.push((name, std::mem::replace(&mut self.now, after)));
        true
    }

    pub fn undoes(&self) -> Option<&'static str> {
        self.past.last().map(|p| p.0)
    }

    pub fn redoes(&self) -> Option<&'static str> {
        self.future.last().map(|p| p.0)
    }

    pub fn is_changed(&self) -> bool {
        self.now != self.saved
    }

    #[cfg(test)]
    pub fn saved(&mut self) {
        self.saved = self.now.clone();
    }

    /// The document was saved as it was at some moment, which may not be this one.
    pub fn saved_as(&mut self, state: State) {
        self.saved = state;
    }

    /// Pages that are not as they are in their file.
    pub fn changed_pages(&self) -> Vec<usize> {
        let was = |p: &Page| self.saved.pages.iter().any(|s| s.id == p.id && **s == *p);
        self.now.pages.iter().enumerate().filter(|(_, p)| !was(p)).map(|(i, _)| i).collect()
    }

    /// Takes a page out for good: its file is not there any more.
    pub fn forget_page(&mut self, index: usize) {
        let Some(id) = self.page(index).map(|p| p.id) else { return };
        let states = self.past.iter_mut().chain(&mut self.future).map(|(_, s)| s);
        states.chain([&mut self.now, &mut self.saved]).for_each(|s| s.pages.retain(|p| p.id != id));
    }

    /// Something was written in a form. It has its own way of going back.
    pub fn wrote(&mut self) {
        self.now.written += 1;
        // So that taking back something else does not say that nothing was written.
        let written = self.now.written;
        self.past.iter_mut().chain(&mut self.future).for_each(|(_, s)| s.written = written);
    }
}

/// Puts some of a list before another one of it. Returns the new order.
pub fn moved(count: usize, chosen: &[usize], before: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..before).filter(|i| !chosen.contains(i)).collect();
    let mut chosen = chosen.to_vec();
    chosen.sort_unstable();
    chosen.dedup();
    order.extend(chosen.iter().filter(|i| **i < count));
    order.extend((before..count).filter(|i| !chosen.contains(i)));
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::gfx::rect;

    fn page() -> Page {
        Page::new(0, Leaf { source: 0, index: 0 }, (200.0, 100.0), true)
    }

    fn corner(p: &Page) -> Point {
        let (x, y) = p.seen().at((0.0, 0.0));
        (x.round(), y.round())
    }

    #[test]
    fn turning_and_flipping_is_what_the_eye_expects() {
        let mut p = page();
        p.rotate(1);
        assert_eq!((p.room(), corner(&p)), ((100.0, 200.0), (100.0, 0.0)));
        // From side to side, what was on the right goes to the left, although it is turned.
        p.flip(true);
        assert_eq!((p.room(), corner(&p)), ((100.0, 200.0), (0.0, 0.0)));
        p.flip(true);
        assert_eq!(corner(&p), (100.0, 0.0));
        p.flip(false);
        assert_eq!(corner(&p), (100.0, 200.0));
        p.flip(false);
        p.rotate(3);
        assert!(p.is_as_it_was());
    }

    #[test]
    fn cropping_goes_by_what_is_seen() {
        let mut p = page();
        p.rotate(1);
        // The upper half of what is seen is the left half of the picture.
        p.cut(&rect(0.0, 0.0, 100.0, 100.0));
        let part = p.part();
        assert_eq!((part.left, part.top, part.right, part.bottom), (0.0, 0.0, 100.0, 100.0));
        p.cut(&rect(50.0, 0.0, 50.0, 50.0));
        assert_eq!((p.room(), p.part().top, p.part().left), ((50.0, 50.0), 0.0, 0.0));
        // Never larger than it was, nor nothing.
        let before = p.clone();
        p.cut(&rect(-500.0, -500.0, 5000.0, 5000.0));
        p.cut(&rect(10.0, 10.0, 0.2, 0.2));
        assert!(p == before);
    }

    #[test]
    fn a_picture_that_will_be_smaller_stays_so_when_it_is_cut() {
        let mut p = page();
        p.target = Some((100, 50));
        p.cut(&rect(0.0, 0.0, 100.0, 100.0));
        assert_eq!(p.pixels_wanted(), (50, 50));
        p.cut(&rect(0.0, 0.0, 100.0, 50.0));
        p.rotate(1);
        assert_eq!(p.pixels_wanted(), (25, 50));
    }

    #[test]
    fn everything_can_be_taken_back_and_done_again() {
        let mut s = Story::default();
        s.start(vec![page(), Page { id: 1, ..page() }]);
        assert!(!s.is_changed());
        assert!(s.change_page(0, "turn", false, |p| p.rotate(1)));
        assert!(!s.change_page(0, "nothing", false, |p| p.rotate(4)), "what changes nothing is not a step");
        s.saved();
        for v in [0.1, 0.2, 0.3] {
            s.change_page(1, "tone", true, |p| p.tone.exposure = v);
        }
        s.close_step();
        s.change_page(1, "tone", true, |p| p.tone.exposure = 0.9);
        assert!(s.undo(), "after letting go it is another step");
        assert!(s.is_changed() && s.undoes() == Some("tone"));
        assert!(s.undo());
        assert!(!s.is_changed(), "it is as it was saved");
        assert!(s.undo() && !s.undo());
        assert!(s.is_changed() && s.page(0).unwrap().is_as_it_was());
        assert!(s.redo() && s.redo());
        assert_eq!(s.page(1).unwrap().tone.exposure, 0.3);
        s.undo();
        s.change("delete", false, |s| drop(s.pages.remove(0)));
        assert!(s.redoes().is_none() && s.count() == 1);
    }

    #[test]
    fn what_is_written_in_forms_is_not_lost_by_taking_back_something_else() {
        let mut s = Story::default();
        s.start(vec![page()]);
        s.change_page(0, "turn", false, |p| p.rotate(1));
        s.wrote();
        s.undo();
        assert!(s.is_changed());
        s.saved();
        assert!(!s.is_changed());
    }

    #[test]
    fn pages_go_where_they_are_dropped() {
        assert_eq!(moved(5, &[0], 3), [1, 2, 0, 3, 4]);
        assert_eq!(moved(5, &[3, 1], 0), [1, 3, 0, 2, 4]);
        assert_eq!(moved(5, &[1, 4], 5), [0, 2, 3, 1, 4]);
        assert_eq!(moved(3, &[1], 1), [0, 1, 2]);
        assert_eq!(moved(3, &[1], 2), [0, 1, 2]);
    }
}
