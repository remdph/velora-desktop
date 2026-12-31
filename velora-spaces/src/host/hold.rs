//! In stage mode the user takes a window to the side: on its way it leaves their hand as a window and goes on as a
//! picture, and where they let it go it stays, by itself, with others, or again in the middle.

use super::turns::{Call, Grab, NEIGHBOUR, has_neighbour, monitor_of};
use super::*;
use crate::hand::{Hand, Target, aim, nearness};
use crate::sheet::Poses;
use crate::scene::{Scenes, Slot};
use crate::side::{Seat, column, seats};
use crate::stage::{pump, set_the_pace};
use crate::tiling::work_area;
use crate::windows_now::{is_pressed, seen_at, stop_dragging};
use velora_core::backdrop::Monitor;
use velora_core::gfx::RectF;
use velora_core::miniature::ROUND;
use velora_core::tasks::is_filled;
use velora_core::win::{cursor, is_out_of_reach, width};
use windows::Win32::Graphics::Dwm::DwmFlush;

/// What it is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Held,
    /// It goes to the side of a monitor.
    Aside(usize),
    /// It goes back to the middle, to that place.
    Back(RECT),
}

/// The window in the hand of the user.
#[derive(Clone)]
pub struct Hold {
    pub id: Id,
    /// Where it comes back to when nobody says another place.
    home: RECT,
    /// What there is at each side without it.
    base: Rc<Vec<Vec<Seat>>>,
    /// The monitor where the mouse is, and the furthest from its side that it has been.
    monitor: usize,
    far: f32,
    target: Option<(usize, Target)>,
    phase: Phase,
}

/// The same seats without a window, which is still in the hand.
fn without(seats: Vec<Vec<Seat>>, id: Id) -> Vec<Vec<Seat>> {
    let one = |mut seat: Seat| {
        seat.windows.retain(|w| *w != id);
        seat.cards.retain(|(w, _)| *w != id);
        (!seat.windows.is_empty()).then_some(seat)
    };
    seats.into_iter().map(|row| row.into_iter().filter_map(one).collect()).collect()
}

/// The place of a window on another monitor, as far from its corner as it was.
fn moved_to(r: &RECT, list: &[Monitor], to: usize) -> RECT {
    let from = monitor_of(list, r);
    let Some((a, b)) = list.get(from).zip(list.get(to)).filter(|_| from != to) else { return *r };
    let (dx, dy) = (b.rect.left - a.rect.left, b.rect.top - a.rect.top);
    RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}

impl Host {
    /// The user goes on with a window. If they go to the side with it, it is taken from its program.
    pub(super) fn reach_side(&self) {
        let Some(mut grab) = self.turns.grabbed.get() else { return };
        if !self.turns.is_on() || !self.config.borrow().spaces.animation || self.stage.is_shown() || !self.turns.is_carrying() {
            return;
        }
        let (p, list, i) = (cursor(), monitors(), self.pointed_monitor());
        let Some(monitor) = list.get(i) else { return };
        grab.look(p);
        let x = (p.x - monitor.rect.left) as f32;
        grab.far = if grab.monitor == i { grab.far.max(x) } else { x };
        grab.monitor = i;
        let near = nearness(x, grab.far, column(monitor));
        grab.since = if near > 0.0 { grab.since.or(Some(Instant::now())) } else { None };
        self.turns.grabbed.set(Some(grab));
        // With another monitor at the left, it may only be passing by.
        let passes = has_neighbour(&list, &monitor.rect, p.y);
        let ripe = grab.since.is_some_and(|since| !passes || since.elapsed() >= NEIGHBOUR);
        if ripe && !is_filled(&monitor.rect) && !is_out_of_reach(hwnd(grab.id)) && self.turns.is_in_the_middle(grab.id) {
            self.hold(&grab);
        }
    }

    fn hold(&self, grab: &Grab) {
        let Grab { id: owner, home, monitor, far, .. } = *grab;
        let Some(hand) = self.turns.hand.borrow().clone() else { return };
        self.sync();
        self.notice();
        let current = self.model.borrow().current;
        let base = Rc::new(self.seated(current).0);
        let (small, round) = self.alone(owner, monitor);
        let list = monitors();
        let scale = list.get(monitor_of(&list, &rect_of(hwnd(owner)))).map_or(1.0, |m| m.scale);
        let taken = hand.take(hwnd(owner), cursor(), grab.point, scale, small, round);
        // Whatever happens, it is not tried again until the user takes a window again.
        self.turns.grabbed.set(None);
        if let Err(e) = taken {
            log!("window in the hand: {e}");
            hand.put_down();
            // Without its picture it can be left at the side all the same.
            return self.grab(hwnd(owner));
        }
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DRAG) };
        self.carry.set(None);
        self.tiling.forget();
        self.turns.room.forget(owner);
        self.turns.hold.replace(Some(Hold { id: owner, home, base, monitor, far, target: None, phase: Phase::Held }));
        // Its program stops moving it, and it goes out of the screen.
        stop_dragging(hwnd(owner), cursor());
        // It may insist on being maximized.
        let home = if unsafe { IsZoomed(hwnd(owner)) }.as_bool() { grab.before } else { home };
        if let Some(hold) = self.turns.hold.borrow_mut().as_mut() {
            hold.home = home;
        }
        self.commit(current);
        self.keep_home(owner, &home);
        self.play_hand(&hand);
    }

    /// The size of a window at the side of a monitor, and the curve of its corners, when it is alone.
    fn alone(&self, owner: Id, monitor: usize) -> ((f32, f32), f32) {
        let list = monitors();
        let Some(m) = list.get(monitor) else { return ((160.0, 100.0), ROUND) };
        let seats = seats(m, &work_area(m), &[Slot { windows: vec![owner] }], |id| self.turns.size_of(id));
        let r = seats[0].cards[0].1.r;
        ((r.right - r.left, r.bottom - r.top), ROUND * m.scale)
    }

    /// Where a window that is out of the screen will come back to.
    fn keep_home(&self, owner: Id, home: &RECT) {
        if let Some(placed) = self.model.borrow_mut().windows.get_mut(&owner).filter(|w| w.home.is_some()) {
            placed.home = Some(pack(home));
        }
        self.save();
    }

    /// Goes on until the window is somewhere.
    fn play_hand(&self, hand: &Hand) {
        set_the_pace(true);
        #[cfg(debug_assertions)]
        let (start, mut frames, mut worst, mut last) = (Instant::now(), 0, 0, Instant::now());
        while hand.is_busy() {
            self.follow_hand(hand);
            hand.step();
            let _ = unsafe { DwmFlush() };
            #[cfg(debug_assertions)]
            {
                (frames, worst) = (frames + 1, worst.max(last.elapsed().as_millis()));
                last = Instant::now();
            }
            if !pump() {
                break;
            }
        }
        #[cfg(debug_assertions)]
        log!("FRAMES {frames} in {} ms, the longest {worst} ms, in the hand", start.elapsed().as_millis());
        set_the_pace(false);
        self.look_soon();
    }

    fn follow_hand(&self, hand: &Hand) {
        let Some(mut hold) = self.turns.hold.borrow().clone() else { return hand.put_down() };
        let main = hwnd(hold.id);
        if !unsafe { IsWindow(Some(main)) }.as_bool() {
            return self.open_hand(hand);
        }
        if hand.lacks_icon()
            && let Some(side) = self.turns.sides.borrow().get(hold.monitor)
            && let Some(icon) = side.icon_of(&self.turns.face(hold.id))
        {
            hand.dress(&icon, side.monitor().scale);
        }
        match hold.phase {
            Phase::Held => {}
            Phase::Aside(i) if hand.has_landed() => return self.stay_aside(hand, i),
            // Its place may be still moving, or have the mouse over it.
            Phase::Aside(_) => return self.turns.pose_of(hold.id).into_iter().for_each(|pose| hand.land_at(pose)),
            Phase::Back(place) if hand.has_landed() => return self.stay_in_the_middle(hand, hold.id, &place),
            _ => return,
        }
        // Its program may have put it back when it was taken from it.
        let (now, screen) = (rect_of(main), bounds(&monitors()));
        if overlap(&now, &screen) {
            move_to(main, now.left, now.top + height(&screen) + 600);
        }
        let (p, list, i) = (cursor(), monitors(), self.pointed_monitor());
        let Some(monitor) = list.get(i) else { return };
        let (wide, x) = (column(monitor), (p.x - monitor.rect.left) as f32);
        hold.far = if hold.monitor == i { hold.far.max(x) } else { x };
        hold.monitor = i;
        let near = nearness(x, hold.far, wide);
        let target = (near > 0.0 && x <= wide).then(|| (i, aim(&hold.base[i], p.y as f32)));
        let turned = target != hold.target;
        hold.target = target;
        self.turns.hold.replace(Some(hold.clone()));
        self.turns.reached.set((near > 0.0).then_some(i));
        if turned {
            self.make_room_for(&hold);
        }
        self.place_sides();
        let small = self.turns.small.get().filter(|_| target.is_some()).unwrap_or_else(|| self.alone(hold.id, i).0);
        // Over the side it is already one of them.
        hand.follow(p, if target.is_some() { 1.0 } else { near }, small);
        if unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } < 0 {
            return self.send_back(hand, hold.id, hold.home);
        }
        if is_pressed() {
            return;
        }
        match target {
            Some((i, target)) => self.leave_at(hand, &hold, i, target),
            None => {
                let (now, seen) = (rect_of(main), seen_at(main, &rect_of(main)));
                let Some(r) = hand.at_full(p) else { return self.open_hand(hand) };
                // Its title always within reach.
                let (left, top) = (r.left as i32, (r.top as i32).max(work_area(monitor).top));
                let (left, top) = (left - (seen.left - now.left), top - (seen.top - now.top));
                self.send_back(hand, hold.id, RECT { left, top, right: left + width(&now), bottom: top + height(&now) });
            }
        }
    }

    /// The sides show where the window would go: a gap for it, or a set that waits for it.
    fn make_room_for(&self, hold: &Hold) {
        let seats = match hold.target {
            Some((i, target)) => {
                let mut scenes = self.turns.scenes.borrow().clone();
                if let Some(scenes) = scenes.as_mut() {
                    Self::leave_in(scenes, hold, i, target);
                }
                self.seated_in(scenes.as_ref(), self.model.borrow().current).0
            }
            None => hold.base.to_vec(),
        };
        let size = |r: &RectF| (r.right - r.left, r.bottom - r.top);
        self.turns.small.set(Self::poses_of(&seats).get(&hold.id).map(|pose| size(&pose.r)));
        let others = without(seats, hold.id);
        self.turns.poses.replace(Self::poses_of(&others));
        self.show_seats(others);
        for (i, side) in self.turns.sides.borrow().iter().enumerate() {
            side.call(hold.target.and_then(|(at, target)| match target {
                Target::Into(id) if at == i => Some(id),
                _ => None,
            }));
        }
    }

    fn leave_in(scenes: &mut Scenes, hold: &Hold, monitor: usize, target: Target) -> bool {
        scenes.carry(hold.id, monitor);
        match target {
            Target::Gap(k) => scenes.part_at(hold.id, hold.base[monitor].get(k).map(|seat| seat.windows[0])),
            Target::Into(other) => scenes.join(hold.id, other),
        }
    }

    /// The user lets the window go at a side.
    fn leave_at(&self, hand: &Hand, hold: &Hold, monitor: usize, target: Target) {
        self.turns.hold.replace(Some(Hold { phase: Phase::Aside(monitor), ..hold.clone() }));
        self.keep_home(hold.id, &moved_to(&hold.home, &monitors(), monitor));
        let left = self.turns.scenes.borrow_mut().as_mut().is_some_and(|scenes| Self::leave_in(scenes, hold, monitor, target));
        let (seats, centers) = self.seated(self.model.borrow().current);
        let poses: Poses = Self::poses_of(&seats);
        let Some(to) = poses.get(&hold.id).copied().filter(|_| left) else { return self.send_back(hand, hold.id, hold.home) };
        self.turns.poses.replace(poses);
        self.turns.centers.replace(centers);
        self.turns.flying.replace(vec![hold.id]);
        self.show_seats(seats);
        self.turns.sides.borrow().iter().for_each(|side| side.call(None));
        self.tell_desktop();
        hand.land(to.r, Some(to));
        if !self.on_screen(id(root(unsafe { GetForegroundWindow() }))) {
            self.focus(None);
        }
    }

    /// The side shows it itself from now on.
    fn stay_aside(&self, hand: &Hand, monitor: usize) {
        self.turns.hold.take();
        self.turns.reached.set(None);
        self.land();
        hand.put_down();
        // The mouse is still there: the side does not go until it leaves.
        if let Some(call) = self.turns.calls.borrow_mut().get_mut(monitor) {
            *call = Call { on: true, times: 0 };
        }
    }

    /// The window goes to the middle.
    fn send_back(&self, hand: &Hand, owner: Id, place: RECT) {
        let Some(hold) = self.turns.hold.borrow().clone() else { return };
        let hold = Hold { phase: Phase::Back(place), target: None, ..hold };
        self.turns.hold.replace(Some(hold.clone()));
        self.turns.reached.set(None);
        self.make_room_for(&hold);
        self.place_sides();
        let seen = seen_at(hwnd(owner), &place);
        hand.land(RectF { left: seen.left as f32, top: seen.top as f32, right: seen.right as f32, bottom: seen.bottom as f32 }, None);
    }

    fn stay_in_the_middle(&self, hand: &Hand, owner: Id, place: &RECT) {
        self.keep_home(owner, place);
        self.turns.hold.take();
        let current = self.model.borrow().current;
        self.commit(current);
        self.turns.touch(owner);
        self.front.set(owner);
        let there = || (rect_of(hwnd(owner)).left, rect_of(hwnd(owner)).top) == (place.left, place.top);
        let deadline = Instant::now() + Duration::from_millis(250);
        while !there() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        hand.leave_shadow();
        // Its program paints it, and Windows shows it, before its picture goes.
        for _ in 0..2 {
            let _ = unsafe { DwmFlush() };
        }
        hand.put_down();
    }

    /// The window has gone while it was in the hand.
    fn open_hand(&self, hand: &Hand) {
        self.turns.hold.take();
        self.turns.reached.set(None);
        self.turns.sides.borrow().iter().for_each(|side| side.call(None));
        self.land();
        hand.put_down();
    }

    /// Something else begins: whatever was in the hand is at once where it goes.
    pub(super) fn drop_hand(&self) {
        let Some((hold, hand)) = self.turns.hold.borrow().clone().zip(self.turns.hand.borrow().clone()) else { return };
        match hold.phase {
            Phase::Aside(i) => self.stay_aside(&hand, i),
            Phase::Back(place) => self.stay_in_the_middle(&hand, hold.id, &place),
            Phase::Held => {
                self.turns.reached.set(None);
                self.make_room_for(&Hold { target: None, ..hold.clone() });
                self.stay_in_the_middle(&hand, hold.id, &hold.home);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::gfx::rect;

    #[test]
    fn it_keeps_its_corner_when_it_goes_to_another_monitor() {
        let one = |left: i32, top: i32| Monitor { rect: RECT { left, top, right: left + 1920, bottom: top + 1080 }, scale: 1.0, primary: left == 0 };
        let list = [one(0, 0), one(1920, 200)];
        let r = RECT { left: 100, top: 80, right: 900, bottom: 700 };
        assert_eq!(moved_to(&r, &list, 0), r);
        assert_eq!(moved_to(&r, &list, 1), RECT { left: 2020, top: 280, right: 2820, bottom: 900 });
        assert_eq!(moved_to(&r, &list, 5), r);
    }

    #[test]
    fn a_monitor_at_the_left_only_counts_where_it_is() {
        let one = |left: i32, top: i32, bottom: i32| Monitor { rect: RECT { left, top, right: left + 1920, bottom }, scale: 1.0, primary: false };
        let list = [one(0, 200, 1280), one(1920, 0, 1440)];
        assert!(has_neighbour(&list, &list[1].rect, 600) && !has_neighbour(&list, &list[1].rect, 100));
        assert!(!has_neighbour(&list, &list[0].rect, 600));
    }

    #[test]
    fn the_seats_without_it_are_where_they_were() {
        let seat = |windows: Vec<Id>, top: f32| Seat { windows, place: rect(20.0, top, 300.0, 200.0), hidden: false, cards: Vec::new() };
        let left = without(vec![vec![seat(vec![1, 2], 100.0), seat(vec![3], 400.0), seat(vec![4], 700.0)]], 3);
        assert_eq!(left, [vec![seat(vec![1, 2], 100.0), seat(vec![4], 700.0)]]);
        assert_eq!(without(vec![vec![seat(vec![1, 2], 100.0)]], 1), [vec![seat(vec![2], 100.0)]]);
    }
}
