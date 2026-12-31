//! Stage mode: on each monitor some windows are in the middle, and the others wait at the side in sets. Here is only
//! who is with whom. Nothing touches the screen.

use crate::model::Id;
use std::collections::{BTreeMap, HashMap};

/// What is known of a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub id: Id,
    /// The space it belongs to, by its name.
    pub space: u32,
    pub monitor: usize,
    /// The same number for all those of an application.
    pub app: u32,
    pub minimized: bool,
}

/// Windows that come and go together, the one used last first.
type Set = Vec<Id>;

/// What there is on a monitor in a space.
#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    /// Nothing while the desktop is what is seen.
    center: Set,
    /// From the top to the bottom.
    side: Vec<Set>,
}

/// A place at the side. It has more than one set when the windows of an application come one at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    /// The one that comes with a click goes first. Without those that are minimized.
    pub windows: Vec<Id>,
}

type Place = (u32, usize);

#[derive(Clone, Debug, Default)]
pub struct Scenes {
    rows: BTreeMap<Place, Row>,
    seen: HashMap<Id, Seen>,
    /// The windows the user has been with, the last one first.
    used: Vec<Id>,
    /// All the windows of an application come at once.
    together: bool,
}

impl Row {
    fn remove(&mut self, id: Id) {
        self.center.retain(|w| *w != id);
        self.side.iter_mut().for_each(|set| set.retain(|w| *w != id));
        self.side.retain(|set| !set.is_empty());
    }

    /// The one in the middle goes to the top of the side.
    fn step_aside(&mut self) {
        let old = std::mem::take(&mut self.center);
        if !old.is_empty() {
            self.side.insert(0, old);
        }
    }
}

impl Scenes {
    pub fn new(together: bool) -> Self {
        Self { together, ..Self::default() }
    }

    fn app(&self, id: Id) -> Option<u32> {
        self.seen.get(&id).map(|s| s.app)
    }

    /// The application of a set, if all its windows are of the same.
    fn only_app(&self, set: &[Id]) -> Option<u32> {
        let first = self.app(*set.first()?)?;
        set.iter().all(|id| self.app(*id) == Some(first)).then_some(first)
    }

    fn place(&self, id: Id) -> Option<Place> {
        self.seen.get(&id).map(|s| (s.space, s.monitor))
    }

    /// Takes the windows there are now, the topmost first. New ones find their set. `front` is the one in use.
    pub fn sync(&mut self, now: &[Seen], front: Id) {
        let fresh = self.seen.is_empty();
        let before = std::mem::replace(&mut self.seen, now.iter().map(|s| (s.id, *s)).collect());
        // Where what was in the middle has been closed.
        let mut left: Vec<Place> = Vec::new();
        for (place, row) in &mut self.rows {
            let gone: Vec<Id> = row.center.iter().chain(row.side.iter().flatten()).filter(|id| !self.seen.contains_key(id)).copied().collect();
            let closed = row.center.iter().any(|id| gone.contains(id));
            gone.into_iter().for_each(|id| row.remove(id));
            if closed && row.center.is_empty() {
                left.push(*place);
            }
        }
        self.used.retain(|id| self.seen.contains_key(id));
        if fresh {
            return self.begin(now, front);
        }
        // From the back to the front, for the last one used to end up first.
        for new in now.iter().rev() {
            let old = before.get(&new.id);
            if old.is_some_and(|old| (old.space, old.monitor) == (new.space, new.monitor)) {
                continue;
            }
            if let Some(row) = old.and_then(|old| self.rows.get_mut(&(old.space, old.monitor))) {
                row.remove(new.id);
            }
            // The user has taken it to another monitor: it goes with what is there.
            let carried = old.is_some_and(|old| old.space == new.space);
            self.add(new, carried, new.id == front);
        }
        // The user goes back to what they were doing before, unless something else has come meanwhile.
        for place in left {
            if self.rows.get(&place).is_none_or(|row| row.center.is_empty()) {
                let waits = |id: &&Id| self.place(**id) == Some(place) && self.seen.get(id).is_some_and(|s| !s.minimized);
                let last = self.used.iter().find(waits).or_else(|| self.rows.get(&place)?.side.iter().flatten().find(waits)).copied();
                if let Some(id) = last {
                    self.bring(id);
                }
            }
        }
    }

    /// Each monitor begins with the window that was in front of the others in the middle, and these wait in the order
    /// they were used.
    fn begin(&mut self, now: &[Seen], front: Id) {
        for new in now {
            let mut row = self.rows.remove(&(new.space, new.monitor)).unwrap_or_default();
            // Those of an application are side by side, if they are not together.
            match row.side.iter().rposition(|set| set.iter().any(|id| self.app(*id) == Some(new.app))) {
                Some(at) if self.together => row.side[at].push(new.id),
                Some(at) => row.side.insert(at + 1, vec![new.id]),
                None => row.side.push(vec![new.id]),
            }
            self.rows.insert((new.space, new.monitor), row);
        }
        self.used = now.iter().map(|s| s.id).collect();
        let first: HashMap<Place, Id> = now.iter().rev().filter(|s| !s.minimized).map(|s| ((s.space, s.monitor), s.id)).collect();
        for id in first.into_values().chain([front]) {
            self.bring(id);
        }
    }

    fn add(&mut self, new: &Seen, carried: bool, in_use: bool) {
        let place = (new.space, new.monitor);
        let mut row = self.rows.remove(&place).unwrap_or_default();
        let same = |set: &Set| set.iter().any(|id| self.app(*id) == Some(new.app));
        let family = |set: &&mut Set| same(set);
        if carried && !row.center.is_empty() || self.together && same(&row.center) {
            row.center.insert(0, new.id);
        } else if let Some(set) = row.side.iter_mut().find(family).filter(|_| self.together) {
            set.insert(0, new.id);
        } else if (in_use || carried) && !new.minimized {
            row.step_aside();
            row.center = vec![new.id];
        } else {
            row.side.insert(0, vec![new.id]);
        }
        self.rows.insert(place, row);
        if in_use {
            self.is_used(new.id);
        }
    }

    /// Whether a window is in the middle, or is none of those that take turns.
    pub fn shows(&self, id: Id) -> bool {
        self.place(id).and_then(|p| self.rows.get(&p)).is_none_or(|row| row.center.contains(&id))
    }

    pub fn knows(&self, id: Id) -> bool {
        self.seen.contains_key(&id)
    }

    /// What is in the middle, the one used last first.
    pub fn center(&self, space: u32, monitor: usize) -> &[Id] {
        self.rows.get(&(space, monitor)).map_or(&[], |row| &row.center)
    }

    pub fn slots(&self, space: u32, monitor: usize) -> Vec<Slot> {
        let Some(row) = self.rows.get(&(space, monitor)) else { return Vec::new() };
        let mut out: Vec<(Option<u32>, Slot)> = Vec::new();
        for set in &row.side {
            let windows: Vec<Id> = set.iter().filter(|id| self.seen.get(id).is_some_and(|s| !s.minimized)).copied().collect();
            if windows.is_empty() {
                continue;
            }
            let app = self.only_app(set).filter(|_| !self.together);
            match out.iter_mut().find(|(other, _)| app.is_some() && *other == app) {
                Some((_, slot)) => slot.windows.extend(windows),
                None => out.push((app, Slot { windows })),
            }
        }
        out.into_iter().map(|(_, slot)| slot).collect()
    }

    /// Puts the set of a window in the middle. The one that was there takes its place. Whether anything changed.
    pub fn bring(&mut self, id: Id) -> bool {
        let Some(place) = self.place(id) else { return false };
        let Some(mut row) = self.rows.remove(&place) else { return false };
        let at = row.side.iter().position(|set| set.contains(&id));
        if let Some(at) = at {
            let set = row.side.remove(at);
            let app = self.only_app(&set).filter(|_| !self.together);
            let old = std::mem::replace(&mut row.center, set);
            if !old.is_empty() {
                // Those of the same application go round: the one that leaves waits behind the others.
                let last = app.filter(|_| self.only_app(&old) == app).and_then(|_| row.side.iter().rposition(|set| self.only_app(set) == app));
                row.side.insert(last.map_or(at, |last| last + 1), old);
            }
        }
        self.rows.insert(place, row);
        self.touch(id);
        at.is_some()
    }

    fn is_used(&mut self, id: Id) {
        self.used.retain(|w| *w != id);
        self.used.insert(0, id);
    }

    /// The user is with this window.
    pub fn touch(&mut self, id: Id) {
        if self.seen.contains_key(&id) {
            self.is_used(id);
        }
        let Some(row) = self.place(id).and_then(|p| self.rows.get_mut(&p)) else { return };
        let set = std::iter::once(&mut row.center).chain(&mut row.side).find(|set| set.contains(&id));
        if let Some(set) = set {
            set.retain(|w| *w != id);
            set.insert(0, id);
        }
    }

    /// Adds to the middle the set of a window that is at the side.
    pub fn gather(&mut self, id: Id) -> bool {
        let Some(row) = self.place(id).and_then(|p| self.rows.get_mut(&p)) else { return false };
        let Some(at) = row.side.iter().position(|set| set.contains(&id)) else { return false };
        let set = row.side.remove(at);
        row.center.splice(0..0, set);
        true
    }

    /// Takes a window out of the middle, to a set of its own.
    pub fn part(&mut self, id: Id) -> bool {
        self.leave_middle(id, |side| side.insert(0, vec![id]))
    }

    /// The user has taken a window to another monitor, where it goes with what is in the middle.
    pub fn carry(&mut self, id: Id, monitor: usize) {
        let Some(seen) = self.seen.get_mut(&id).filter(|s| s.monitor != monitor) else { return };
        let before = (seen.space, std::mem::replace(&mut seen.monitor, monitor));
        if let Some(row) = self.rows.get_mut(&before) {
            row.remove(id);
        }
        self.rows.entry((before.0, monitor)).or_default().center.insert(0, id);
    }

    /// The user has taken a window to another space, where it is the one in the middle. The one that was there waits at
    /// the side.
    pub fn send(&mut self, id: Id, space: u32) {
        let Some(old) = self.seen.get(&id).copied().filter(|s| s.space != space) else { return };
        let new = Seen { space, ..old };
        self.seen.insert(id, new);
        if let Some(row) = self.rows.get_mut(&(old.space, old.monitor)) {
            row.remove(id);
        }
        self.add(&new, false, true);
        if !new.minimized {
            self.bring(id);
        }
    }

    /// Takes a window out of the middle, to a set of its own before that of `next`, or after all of them.
    pub fn part_at(&mut self, id: Id, next: Option<Id>) -> bool {
        self.leave_middle(id, |side| {
            let at = next.and_then(|next| side.iter().position(|set| set.contains(&next))).unwrap_or(side.len());
            side.insert(at, vec![id]);
        })
    }

    /// Takes a window out of the middle, to the set of another one, where it is the first.
    pub fn join(&mut self, id: Id, other: Id) -> bool {
        self.leave_middle(id, |side| match side.iter_mut().find(|set| set.contains(&other)) {
            Some(set) => set.insert(0, id),
            None => side.insert(0, vec![id]),
        })
    }

    fn leave_middle(&mut self, id: Id, go: impl FnOnce(&mut Vec<Set>)) -> bool {
        let Some(row) = self.place(id).and_then(|p| self.rows.get_mut(&p)).filter(|row| row.center.contains(&id)) else { return false };
        row.center.retain(|w| *w != id);
        go(&mut row.side);
        true
    }

    /// Leaves the middle of a monitor empty, to see the desktop.
    pub fn clear(&mut self, space: u32, monitor: usize) -> bool {
        let Some(row) = self.rows.get_mut(&(space, monitor)).filter(|row| !row.center.is_empty()) else { return false };
        row.step_aside();
        true
    }

    /// Whether the windows of an application come all at once. Those that are together already are put together or
    /// taken apart, but not the sets the user has made.
    pub fn set_together(&mut self, together: bool) {
        if std::mem::replace(&mut self.together, together) == together {
            return;
        }
        for (place, mut row) in std::mem::take(&mut self.rows) {
            if together {
                let mut side: Vec<Set> = Vec::new();
                let center = self.only_app(&row.center);
                for set in row.side {
                    let app = self.only_app(&set);
                    let home = if app.is_some() && app == center { Some(&mut row.center) } else { side.iter_mut().find(|other| app.is_some() && self.only_app(other) == app) };
                    match home {
                        Some(home) => home.extend(set),
                        None => side.push(set),
                    }
                }
                row.side = side;
            } else {
                let alone = |set: Set| -> Vec<Set> {
                    if self.only_app(&set).is_some() { set.into_iter().map(|id| vec![id]).collect() } else { vec![set] }
                };
                let mut center = alone(std::mem::take(&mut row.center)).into_iter();
                row.center = center.next().unwrap_or_default();
                row.side = center.chain(std::mem::take(&mut row.side).into_iter().flat_map(alone)).collect();
            }
            self.rows.insert(place, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(id: Id, app: u32) -> Seen {
        Seen { id, space: 1, monitor: 0, app, minimized: false }
    }

    /// A browser with two windows, an editor and a terminal, which was the last one used.
    fn open(together: bool) -> (Scenes, Vec<Seen>) {
        let all = vec![seen(30, 3), seen(10, 1), seen(20, 2), seen(11, 1)];
        let mut s = Scenes::new(together);
        s.sync(&all, 30);
        (s, all)
    }

    fn side(s: &Scenes) -> Vec<Vec<Id>> {
        s.slots(1, 0).into_iter().map(|s| s.windows).collect()
    }

    #[test]
    fn the_one_in_use_stays_and_the_rest_wait_by_application() {
        let (s, _) = open(true);
        assert_eq!(s.center(1, 0), [30]);
        assert_eq!(side(&s), [vec![10, 11], vec![20]]);
        assert!(s.shows(30) && !s.shows(10) && !s.shows(20) && s.shows(999));
    }

    #[test]
    fn a_click_swaps_them() {
        let (mut s, _) = open(true);
        assert!(s.bring(20));
        assert_eq!((s.center(1, 0), side(&s)), (&[20][..], vec![vec![10, 11], vec![30]]));
        // Any window of the set, which is then the one in use.
        assert!(s.bring(11));
        assert_eq!((s.center(1, 0), side(&s)), (&[11, 10][..], vec![vec![20], vec![30]]));
        assert!(!s.bring(10));
        assert_eq!(s.center(1, 0), [10, 11]);
    }

    #[test]
    fn a_new_window_begins_its_own_set_or_joins_its_application() {
        let (mut s, mut all) = open(true);
        all.insert(0, seen(40, 4));
        s.sync(&all, 40);
        assert_eq!((s.center(1, 0), side(&s)), (&[40][..], vec![vec![30], vec![10, 11], vec![20]]));
        // Another one of the editor, which waits at the side.
        all.insert(0, seen(21, 2));
        s.sync(&all, 21);
        assert_eq!((s.center(1, 0), side(&s)[2].clone()), (&[40][..], vec![21, 20]));
        // One that opens without coming to the front does not take anybody out of what they are doing.
        all.push(seen(50, 5));
        s.sync(&all, 40);
        assert_eq!((s.center(1, 0), side(&s)[0].clone()), (&[40][..], vec![50]));
    }

    #[test]
    fn sets_are_made_and_undone_by_hand() {
        let (mut s, mut all) = open(true);
        assert!(s.gather(20) && !s.gather(20));
        assert_eq!((s.center(1, 0), side(&s)), (&[20, 30][..], vec![vec![10, 11]]));
        // They come and go together from then on.
        s.bring(10);
        assert_eq!(side(&s), [vec![20, 30]]);
        s.bring(30);
        assert_eq!(s.center(1, 0), [30, 20]);
        assert!(s.part(20) && !s.part(20));
        assert_eq!((s.center(1, 0), side(&s)), (&[30][..], vec![vec![20], vec![10, 11]]));
        assert!(s.part(30));
        assert_eq!((s.center(1, 0).len(), side(&s).len()), (0, 3));
        // The last window of a set takes it along.
        all.retain(|w| w.id != 20);
        s.sync(&all, 0);
        assert_eq!(side(&s), [vec![30], vec![10, 11]]);
    }

    #[test]
    fn a_window_is_left_where_the_user_wants() {
        let (mut s, all) = open(true);
        // Between two sets, after all of them, and in one of them.
        let mut other = s.clone();
        assert!(other.part_at(30, Some(20)) && !other.part_at(30, None));
        assert_eq!((other.center(1, 0).len(), side(&other)), (0, vec![vec![10, 11], vec![30], vec![20]]));
        let mut other = s.clone();
        assert!(other.part_at(30, None));
        assert_eq!(side(&other), [vec![10, 11], vec![20], vec![30]]);
        assert!(s.join(30, 11) && !s.join(30, 20));
        assert_eq!(side(&s), [vec![30, 10, 11], vec![20]]);
        s.sync(&all, 0);
        // They come together from then on.
        s.bring(30);
        assert_eq!(s.center(1, 0), [30, 10, 11]);
        // On another monitor: with what is there, and then at its side.
        s.carry(30, 1);
        assert_eq!((s.center(1, 0), s.center(1, 1)), (&[10, 11][..], &[30][..]));
        assert!(s.part_at(30, None) && s.slots(1, 1).len() == 1);
    }

    #[test]
    fn closing_what_is_in_the_middle_goes_back_to_what_was_there_before() {
        let (mut s, mut all) = open(true);
        s.bring(20);
        s.bring(10);
        let mut close = |s: &mut Scenes, id: Id| {
            all.retain(|w| w.id != id);
            s.sync(&all, 0);
        };
        // One of two is not all of it.
        close(&mut s, 10);
        assert_eq!(s.center(1, 0), [11]);
        close(&mut s, 11);
        assert_eq!((s.center(1, 0), side(&s)), (&[20][..], vec![vec![30]]));
        close(&mut s, 20);
        assert_eq!((s.center(1, 0), side(&s).len()), (&[30][..], 0));
        // Nobody is left.
        close(&mut s, 30);
        assert_eq!((s.center(1, 0).len(), side(&s).len()), (0, 0));
    }

    #[test]
    fn nobody_comes_when_the_user_was_with_the_desktop_or_with_something_new() {
        let (mut s, mut all) = open(true);
        s.clear(1, 0);
        all.retain(|w| w.id != 20);
        s.sync(&all, 0);
        assert!(s.center(1, 0).is_empty());
        // One window takes the place of another, as when a program begins.
        s.bring(30);
        all.retain(|w| w.id != 30);
        all.insert(0, seen(40, 3));
        s.sync(&all, 40);
        assert_eq!((s.center(1, 0), side(&s)), (&[40][..], vec![vec![10, 11]]));
        // Those that are minimized stay so.
        all.iter_mut().filter(|w| w.app == 1).for_each(|w| w.minimized = true);
        all.retain(|w| w.id != 40);
        s.sync(&all, 0);
        assert!(s.center(1, 0).is_empty());
    }

    #[test]
    fn the_desktop_is_seen_until_a_set_comes_back() {
        let (mut s, _) = open(true);
        assert!(s.clear(1, 0) && !s.clear(1, 0) && !s.clear(1, 7));
        assert_eq!(side(&s)[0], [30]);
        s.bring(20);
        assert_eq!((s.center(1, 0), side(&s)), (&[20][..], vec![vec![30], vec![10, 11]]));
    }

    #[test]
    fn one_at_a_time_goes_round_the_windows_of_an_application() {
        let (mut s, _) = open(false);
        assert_eq!(side(&s), [vec![10, 11], vec![20]]);
        s.bring(10);
        // The other one is still there, with its application.
        assert_eq!((s.center(1, 0), side(&s)), (&[10][..], vec![vec![30], vec![11], vec![20]]));
        s.bring(11);
        assert_eq!((s.center(1, 0), side(&s)), (&[11][..], vec![vec![30], vec![10], vec![20]]));
        // With three of them, each click brings the next one.
        let mut s = Scenes::new(false);
        s.sync(&[seen(1, 1), seen(2, 1), seen(3, 1)], 1);
        let mut order = Vec::new();
        for _ in 0..4 {
            let next = s.slots(1, 0)[0].windows[0];
            s.bring(next);
            order.push(next);
        }
        assert_eq!(order, [2, 3, 1, 2]);
    }

    #[test]
    fn the_way_they_come_can_change_at_any_time() {
        let (mut s, _) = open(true);
        s.bring(10);
        s.set_together(false);
        assert_eq!((s.center(1, 0), side(&s)), (&[10][..], vec![vec![11], vec![30], vec![20]]));
        s.set_together(true);
        assert_eq!((s.center(1, 0), side(&s)), (&[10, 11][..], vec![vec![30], vec![20]]));
        // A set made by hand stays as it is.
        s.gather(20);
        s.set_together(false);
        assert_eq!(s.center(1, 0), [20, 10, 11]);
    }

    #[test]
    fn minimized_windows_are_not_seen_at_the_side() {
        let (mut s, mut all) = open(true);
        all[2].minimized = true;
        s.sync(&all, 30);
        assert_eq!(side(&s), [vec![10, 11]]);
        all[2].minimized = false;
        s.sync(&all, 20);
        assert_eq!(side(&s), [vec![10, 11], vec![20]]);
        // A monitor where everything is minimized begins with its desktop.
        let mut s = Scenes::new(true);
        s.sync(&[Seen { minimized: true, ..seen(1, 1) }], 0);
        assert!(s.center(1, 0).is_empty() && side(&s).is_empty());
    }

    #[test]
    fn a_window_sent_to_another_space_is_in_the_middle_there() {
        let (mut s, mut all) = open(true);
        // To an empty one, from the side and from the middle. Nobody of the space it leaves takes its place.
        s.send(20, 2);
        assert_eq!((s.center(2, 0), s.slots(2, 0).len()), (&[20][..], 0));
        assert_eq!((s.center(1, 0), side(&s)), (&[30][..], vec![vec![10, 11]]));
        s.send(30, 2);
        assert_eq!((s.center(2, 0), s.slots(2, 0)[0].windows.clone(), s.center(1, 0).len()), (&[30][..], vec![20], 0));
        // The next look at the windows finds them there, whoever is in front.
        all.iter_mut().filter(|w| [20, 30].contains(&w.id)).for_each(|w| w.space = 2);
        s.sync(&all, 999);
        assert_eq!((s.center(2, 0), s.slots(2, 0)[0].windows.clone()), (&[30][..], vec![20]));
        // Those of an application come together, wherever the first one was.
        s.send(10, 2);
        s.send(20, 1);
        s.send(20, 2);
        s.send(11, 2);
        assert_eq!((s.center(2, 0), s.slots(2, 0).len()), (&[11, 10][..], 2));
        // It is already there: nothing changes.
        s.send(30, 2);
        assert_eq!(s.center(2, 0), [11, 10]);
    }

    #[test]
    fn each_monitor_and_each_space_has_its_own() {
        let mut all = vec![seen(1, 1), Seen { monitor: 1, ..seen(2, 2) }, Seen { space: 2, ..seen(3, 3) }, seen(4, 4)];
        let mut s = Scenes::new(true);
        s.sync(&all, 1);
        assert_eq!((s.center(1, 0), s.center(1, 1), s.center(2, 0)), (&[1][..], &[2][..], &[3][..]));
        // Taken to the other monitor, it goes with what is there.
        all[0].monitor = 1;
        s.sync(&all, 1);
        assert_eq!((s.center(1, 0).len(), s.center(1, 1), side(&s)), (0, &[1, 2][..], vec![vec![4]]));
        // To another space, it is the one in use there.
        all[0] = Seen { space: 2, ..seen(1, 1) };
        s.sync(&all, 1);
        assert_eq!((s.center(1, 1), s.center(2, 0), s.slots(2, 0)[0].windows[0]), (&[2][..], &[1][..], 3));
    }
}
