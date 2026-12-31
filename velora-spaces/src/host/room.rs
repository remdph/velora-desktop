//! In stage mode windows may take the whole screen. While the user looks at the sets that wait at the side, those in the
//! middle are narrower, and then they get back what they had. This only knows who has given room, and how much.

use crate::model::Id;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use velora_core::win::width;
use windows::Win32::Foundation::RECT;

/// How long a program has to take the size it was asked for.
const SETTLES: Duration = Duration::from_millis(350);

/// A window that has given room.
struct Narrow {
    /// Where it was, and where it goes back to.
    full: RECT,
    asked: RECT,
    /// What it took, which is not always the same: some programs only have certain sizes.
    took: Option<RECT>,
    /// Whether it was maximized then. If that changes, its user has given it another size.
    zoomed: bool,
    since: Instant,
}

#[derive(Default)]
pub struct Room(RefCell<HashMap<Id, Narrow>>);

impl Room {
    /// Where a window was before it gave room, if it did.
    pub fn full(&self, id: Id) -> Option<RECT> {
        self.0.borrow().get(&id).map(|n| n.full)
    }

    pub fn has(&self, id: Id) -> bool {
        self.0.borrow().contains_key(&id)
    }

    pub fn all(&self) -> Vec<(Id, RECT)> {
        self.0.borrow().iter().map(|(id, n)| (*id, n.full)).collect()
    }

    pub fn ask(&self, id: Id, full: RECT, asked: RECT, zoomed: bool) {
        self.0.borrow_mut().insert(id, Narrow { full, asked, took: None, zoomed, since: Instant::now() });
    }

    /// It is not narrow any more. Returns where it goes back to.
    pub fn forget(&self, id: Id) -> Option<RECT> {
        self.0.borrow_mut().remove(&id).map(|n| n.full)
    }

    /// Leaves out those that somebody has put elsewhere since: they already have the size that their user wants. `now` is
    /// where a window is and whether it is maximized, or nothing if it cannot be known yet.
    pub fn check(&self, now: impl Fn(Id) -> Option<(RECT, bool)>) {
        self.0.borrow_mut().retain(|id, narrow| {
            let Some((now, zoomed)) = now(*id) else { return true };
            if zoomed != narrow.zoomed {
                return false;
            }
            if narrow.took.is_none() && narrow.since.elapsed() > SETTLES {
                narrow.took = Some(now);
            }
            now == narrow.asked || narrow.took.is_none_or(|took| took == now)
        });
    }
}

/// How a window at `r` leaves free what is at the left of `edge`. `seen` is what is seen of it, and `slack` how much of it
/// may be there. Nothing if it does not reach there, or if too little of it would be left.
pub fn narrowed(r: &RECT, seen: &RECT, edge: i32, slack: i32) -> Option<RECT> {
    let over = edge - seen.left;
    let left = width(seen) - over;
    (over > slack && left * 5 >= width(seen) * 3).then(|| RECT { left: r.left + over, ..*r })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(left: i32, right: i32) -> RECT {
        RECT { left, top: 48, right, bottom: 2064 }
    }

    #[test]
    fn a_window_leaves_the_side_free_and_does_not_move_its_other_side() {
        // Maximized, with its border out of the screen.
        assert_eq!(narrowed(&r(-12, 3852), &r(0, 3840), 324, 12), Some(r(312, 3852)));
        // On the left half.
        assert_eq!(narrowed(&r(0, 1920), &r(11, 1909), 324, 12), Some(r(313, 1920)));
        // It hardly reaches the side, or does not.
        assert_eq!(narrowed(&r(302, 1920), &r(313, 1909), 324, 12), None);
        assert_eq!(narrowed(&r(900, 1920), &r(911, 1909), 324, 12), None);
        // It would be left without half of it.
        assert_eq!(narrowed(&r(0, 700), &r(11, 689), 324, 12), None);
    }

    #[test]
    fn whoever_moves_a_narrow_window_keeps_it_there() {
        let room = Room::default();
        let (full, asked) = (r(0, 3840), r(324, 3840));
        room.ask(1, full, asked, true);
        // Its program has not answered yet.
        room.check(|_| Some((full, true)));
        assert_eq!(room.full(1), Some(full));
        room.check(|_| Some((asked, true)));
        room.check(|_| None);
        assert!(room.has(1));
        // Later it has another size, that only its user can have given it.
        room.0.borrow_mut().get_mut(&1).unwrap().since -= SETTLES * 2;
        room.check(|_| Some((asked, true)));
        room.check(|_| Some((r(500, 1500), true)));
        assert!(!room.has(1) && room.forget(1).is_none());
    }

    #[test]
    fn whoever_maximizes_a_narrow_window_has_it_maximized() {
        let room = Room::default();
        room.ask(1, r(100, 1500), r(324, 1500), false);
        // Nobody had looked at it since, and it is not taken for the size that its program likes.
        room.0.borrow_mut().get_mut(&1).unwrap().since -= SETTLES * 2;
        room.check(|_| Some((r(-12, 3852), true)));
        assert!(!room.has(1));
        // The other way round, too.
        room.ask(1, r(-12, 3852), r(312, 3852), true);
        room.check(|_| Some((r(100, 1500), false)));
        assert!(!room.has(1));
    }

    #[test]
    fn a_program_that_takes_another_size_still_gets_its_own_back() {
        let room = Room::default();
        room.ask(1, r(0, 3840), r(324, 3840), false);
        room.0.borrow_mut().get_mut(&1).unwrap().since -= SETTLES * 2;
        // It only has whole columns of text.
        room.check(|_| Some((r(330, 3840), false)));
        room.check(|_| Some((r(330, 3840), false)));
        assert_eq!(room.forget(1), Some(r(0, 3840)));
    }
}
