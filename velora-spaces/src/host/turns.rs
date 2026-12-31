//! Stage mode: what windows do decides who is in the middle, and what the user asks for at the side.

use super::*;
use crate::hand::Hand;
use crate::host::hold::Hold;
use crate::host::room::{Room, narrowed};
use crate::scene::{Scenes, Seen};
use crate::sheet::{Pose, Poses};
use crate::side::{Act, Face, Seat, Side, column, seats};
use crate::tiling::{before_zoom, can_change_size, work_area};
use crate::windows_now::is_pressed;
use velora_core::backdrop::Monitor;
use velora_core::config;
use velora_core::gfx::Gfx;
use velora_core::tasks::{Identifier, Identity, is_filled};
use velora_core::win::{cursor, is_out_of_reach, visible_frame, width};

/// How often it looks whether the side is covered, or the mouse calls it. In milliseconds.
const WATCH: u32 = 120;
/// How long the sides stay when stage mode begins, for the user to see where the windows have gone.
const PEEK: Duration = Duration::from_millis(1700);
/// How long a window has to be near a side that has another monitor beside it, for that to be where it goes.
pub(super) const NEIGHBOUR: Duration = Duration::from_millis(180);

/// The mouse has gone to the edge of a monitor to see its side.
#[derive(Clone, Copy, Default)]
pub(super) struct Call {
    pub(super) on: bool,
    /// How many times in a row it has been seen where it changes.
    pub(super) times: u32,
}

/// A window that the user is dragging.
#[derive(Clone, Copy)]
pub(super) struct Grab {
    pub(super) id: Id,
    /// Where it was, and where it goes when it comes back from the side.
    pub(super) before: RECT,
    pub(super) home: RECT,
    /// What point of it the mouse has, from its corner. Its program goes a little behind, so it is only known for sure
    /// when both are still, and as long as the window keeps its size.
    pub(super) point: Option<POINT>,
    size: (i32, i32),
    mouse: (POINT, u32),
    /// The monitor where the mouse is, how far from its left it has been, and since when it goes to the side.
    pub(super) monitor: usize,
    pub(super) far: f32,
    pub(super) since: Option<Instant>,
}

#[derive(Default)]
pub struct Turns {
    pub(super) scenes: RefCell<Option<Scenes>>,
    pub(super) sides: RefCell<Vec<Rc<Side>>>,
    pub(super) calls: RefCell<Vec<Call>>,
    /// What was at each side the last time, and what was in the middle.
    seats: RefCell<Vec<Vec<Seat>>>,
    pub(super) centers: RefCell<Vec<Vec<Id>>>,
    pub(super) poses: RefCell<Poses>,
    /// Those that the stage, or the user, is taking to the side now.
    pub(super) flying: RefCell<Vec<Id>>,
    /// The windows in the middle that are narrower while the side is there.
    pub(super) room: Room,
    /// Until when the sides are there whatever happens.
    peek: Cell<Option<Instant>>,
    names: RefCell<Identifier>,
    apps: RefCell<Vec<(Identity, Face)>>,
    pub(super) grabbed: Cell<Option<Grab>>,
    /// The one that the user has in the hand as a picture, and who shows it.
    pub(super) hold: RefCell<Option<Hold>>,
    pub(super) hand: RefCell<Option<Rc<Hand>>>,
    /// The monitor whose side it is near, and its size there.
    pub(super) reached: Cell<Option<usize>>,
    pub(super) small: Cell<Option<(f32, f32)>>,
    /// What Desktop was told.
    told: Cell<Option<usize>>,
    /// Finding out what each window is may attend messages, and one of them may ask for the same.
    looking: Cell<bool>,
    /// How many times in a row a window that is away has been seen on screen.
    astray: Cell<i32>,
    /// It is going to look at the windows in a moment.
    pub(super) soon: Cell<bool>,
    /// Those that tell when a window is seen, has a name or stops being kept hidden.
    births: Cell<[HWINEVENTHOOK; 3]>,
}

/// Where a window is when it is not minimized.
fn normal_rect(hwnd: HWND) -> RECT {
    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    if tasks::is_minimized(hwnd) && unsafe { GetWindowPlacement(hwnd, &mut placement) }.is_ok() { placement.rcNormalPosition } else { rect_of(hwnd) }
}

/// The monitor where there is more of a window.
pub(super) fn monitor_of(list: &[Monitor], r: &RECT) -> usize {
    let shared = |m: &Monitor| {
        let (w, h) = (r.right.min(m.rect.right) - r.left.max(m.rect.left), r.bottom.min(m.rect.bottom) - r.top.max(m.rect.top));
        w.max(0) as i64 * h.max(0) as i64
    };
    (0..list.len()).max_by_key(|i| (shared(&list[*i]), std::cmp::Reverse(*i))).unwrap_or(0)
}

/// Whether there is another monitor at the left of one, at that height.
pub(super) fn has_neighbour(list: &[Monitor], monitor: &RECT, y: i32) -> bool {
    list.iter().any(|m| m.rect.right == monitor.left && (m.rect.top..m.rect.bottom).contains(&y))
}

/// A window in the middle that has to go to another place.
struct NewPlace {
    id: Id,
    place: RECT,
    /// Where it goes back to, if it is to give room to the side.
    gives: Option<RECT>,
}

/// How far to the left the sets of a monitor are when its side is out of the screen.
fn away(monitor: &Monitor) -> f32 {
    -(column(monitor) * 1.15).round()
}

impl Grab {
    /// The mouse is there now.
    pub(super) fn look(&mut self, p: POINT) {
        /// How many times in a row it has to be in the same place for the window to have got there too.
        const STILL: u32 = 6;
        let (last, times) = self.mouse;
        self.mouse = (p, if last == p { times + 1 } else { 0 });
        let now = rect_of(hwnd(self.id));
        let size = |r: &RECT| (width(r), height(r));
        if self.mouse.1 >= STILL {
            self.point = Some(POINT { x: p.x - now.left, y: p.y - now.top });
            self.size = size(&now);
        } else if size(&now) != self.size {
            self.point = None;
        }
    }
}

impl Turns {
    pub fn is_on(&self) -> bool {
        self.scenes.borrow().is_some()
    }

    /// Whether a window is not waiting at the side, nor in the hand of the user.
    pub fn stays(&self, id: Id) -> bool {
        self.hold.borrow().as_ref().is_none_or(|h| h.id != id) && self.is_in_the_middle(id)
    }

    pub fn is_in_the_middle(&self, id: Id) -> bool {
        self.scenes.borrow().as_ref().is_none_or(|s| s.shows(id))
    }

    pub fn knows(&self, id: Id) -> bool {
        self.scenes.borrow().as_ref().is_some_and(|s| s.knows(id))
    }

    pub fn touch(&self, id: Id) {
        self.scenes.borrow_mut().iter_mut().for_each(|s| s.touch(id));
    }

    pub fn bring(&self, id: Id) {
        if let Some(scenes) = self.scenes.borrow_mut().as_mut() {
            scenes.bring(id);
        }
    }

    /// The user has taken a window to another space, by its name. Whether stage mode is on.
    pub fn send(&self, id: Id, space: u32) -> bool {
        self.scenes.borrow_mut().as_mut().map(|s| s.send(id, space)).is_some()
    }

    /// Whether it was at the side.
    pub fn gather(&self, id: Id) -> bool {
        self.scenes.borrow_mut().as_mut().is_some_and(|s| s.gather(id))
    }

    /// The size that is seen of a window when nobody asks it for room.
    pub(super) fn size_of(&self, id: Id) -> (f32, f32) {
        let Some(r) = visible_frame(hwnd(id)) else { return (16.0, 10.0) };
        let more = self.room.full(id).map_or(0, |full| width(&full) - width(&rect_of(hwnd(id))));
        ((width(&r) + more).max(1) as f32, height(&r).max(1) as f32)
    }

    /// Before leaving: every window goes back to its place.
    pub fn clear(&self) {
        for (id, full) in self.room.all() {
            self.room.forget(id);
            resize_to(hwnd(id), &full, false);
        }
        self.scenes.replace(None);
        self.sides.replace(Vec::new());
        self.hand.replace(None);
    }

    /// Where those at the side are seen. A side that is not `there` has them out of the screen.
    pub fn seen(&self, mut poses: Poses, there: impl Fn(usize, &Side) -> bool) -> Poses {
        for (_, side) in self.sides.borrow().iter().enumerate().filter(|(i, side)| !there(*i, side)) {
            let (r, dx) = (side.monitor().rect, away(side.monitor()));
            let here = |p: &&mut Pose| {
                let middle = (((p.r.left + p.r.right) / 2.0) as i32, ((p.r.top + p.r.bottom) / 2.0) as i32);
                (r.left..r.right).contains(&middle.0) && (r.top..r.bottom).contains(&middle.1)
            };
            for pose in poses.values_mut().filter(here) {
                (pose.r.left, pose.r.right) = (pose.r.left + dx, pose.r.right + dx);
            }
        }
        poses
    }

    /// Where they are seen now.
    pub fn poses(&self) -> Poses {
        let mut poses = self.seen(self.poses.borrow().clone(), |_, side| !side.is_out());
        for (id, pose) in &mut poses {
            *pose = self.pose_of(*id).unwrap_or(*pose);
        }
        poses
    }

    /// How a window that is at a side, or on its way there, is seen in it at this moment.
    pub fn pose_of(&self, id: Id) -> Option<Pose> {
        self.sides.borrow().iter().find_map(|side| side.pose_of(id))
    }

    /// The user is taking a window somewhere, and not changing its size.
    pub(super) fn is_carrying(&self) -> bool {
        self.hold.borrow().is_some() || self.grabbed.get().is_some_and(|Grab { id, before, .. }| {
            let now = rect_of(hwnd(id));
            let alive = unsafe { IsWindow(Some(hwnd(id))) }.as_bool();
            alive && (now.left != before.left && now.right != before.right || now.top != before.top && now.bottom != before.bottom)
        })
    }

    /// The mouse has called the side of a monitor.
    fn is_called(&self, i: usize) -> bool {
        self.calls.borrow().get(i).is_some_and(|c| c.on)
    }

    /// The number of the application of a window.
    fn app(&self, id: Id) -> u32 {
        let mut names = self.names.borrow_mut();
        let identity = names.identify(hwnd(id));
        let mut apps = self.apps.borrow_mut();
        if let Some(at) = apps.iter().position(|(other, _)| other.owns(&identity) || identity.owns(other)) {
            return at as u32;
        }
        let (name, launch) = names.describe(&identity, hwnd(id));
        let face = Face { icon: identity.icon_source(&launch), name };
        apps.push((identity, face));
        apps.len() as u32 - 1
    }

    /// The application of a window, as it is shown at the side.
    pub(super) fn face(&self, id: Id) -> Face {
        let app = self.app(id);
        self.apps.borrow()[app as usize].1.clone()
    }

    fn faces(&self, seat: &Seat) -> Vec<Face> {
        let mut seen: Vec<u32> = Vec::new();
        for id in &seat.windows {
            let app = self.app(*id);
            if !seen.contains(&app) {
                seen.push(app);
            }
        }
        let apps = self.apps.borrow();
        seen.into_iter().map(|app| apps[app as usize].1.clone()).collect()
    }

    /// Whether the mouse has a window over one of the sides.
    fn is_over_side(&self) -> bool {
        self.sides.borrow().iter().any(|s| s.is_over(cursor()))
    }
}

impl Host {
    /// Whether a window is on screen: in this space, and not at the side.
    pub(super) fn on_screen(&self, id: Id) -> bool {
        self.model.borrow().is_here(id) && self.turns.stays(id)
    }

    /// Does what the settings say about stage mode.
    pub(super) fn follow_stage(&self) {
        let options = self.config.borrow().stage.clone();
        match (options.on, self.turns.is_on()) {
            (true, false) => self.begin_turns(),
            (false, true) => self.end_turns(),
            (true, true) => {
                let changed = self.turns.scenes.borrow_mut().as_mut().map(|s| s.set_together(options.windows != "one"));
                if changed.is_some() {
                    self.rearrange(None, Poses::new());
                    self.tell_desktop();
                }
            }
            (false, false) => {}
        }
    }

    fn begin_turns(&self) {
        self.turns.scenes.replace(Some(Scenes::new(self.config.borrow().stage.windows != "one")));
        self.build_sides();
        self.turns.peek.set(Some(Instant::now() + PEEK));
        // The windows that fill the screen make room before anything moves.
        self.tell_desktop();
        self.sync();
        self.notice();
        let front = id(root(unsafe { GetForegroundWindow() }));
        self.rearrange(Some(front).filter(|f| self.on_screen(*f) && self.model.borrow().windows.contains_key(f)), Poses::new());
        unsafe { SetTimer(Some(self.hwnd), TIMER_WATCH, WATCH, None) };
        self.hear_births(true);
        log!("stage mode on");
    }

    fn end_turns(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WATCH) };
        self.hear_births(false);
        self.turns.scenes.replace(None);
        self.rearrange(None, Poses::new());
        self.turns.sides.replace(Vec::new());
        self.turns.hand.replace(None);
        self.turns.seats.replace(Vec::new());
        self.turns.centers.replace(Vec::new());
        self.turns.poses.replace(Poses::new());
        self.tell_desktop();
        log!("stage mode off");
    }

    /// A window that opens is not always one that the user would call so from the beginning: it has no name yet, or Windows
    /// keeps it hidden until its program has something to show, which takes longer on a slow computer. So it is not enough
    /// to know that there is a new one.
    pub(super) fn hear_births(&self, on: bool) {
        for hook in self.turns.births.take().into_iter().filter(|h| !h.is_invalid()) {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        if on {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let hear = |event| unsafe { SetWinEventHook(event, event, None, Some(on_birth), 0, 0, flags) };
            self.turns.births.set([EVENT_OBJECT_SHOW, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_UNCLOAKED].map(hear));
        }
    }

    fn on_birth(&self, window: HWND) {
        // Nearly all of them are known already, or are something inside another one.
        if self.turns.knows(id(window)) || unsafe { GetAncestor(window, GA_ROOT) } != window || !is_application(window) || !is_movable(window) {
            return;
        }
        if window == root(unsafe { GetForegroundWindow() }) && !self.stage.is_shown() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_FOLLOW, 10, None) };
        } else {
            self.look_soon();
        }
    }

    /// One side for each monitor there is.
    pub(super) fn build_sides(&self) {
        if !self.turns.is_on() {
            return;
        }
        self.turns.sides.replace(Vec::new());
        self.turns.seats.replace(Vec::new());
        let list = monitors();
        self.turns.calls.replace(vec![Call::default(); list.len()]);
        let made = Gfx::new().map(Rc::new).and_then(|gfx| {
            // Without it, a window taken to the side does not change until it is there.
            let hand = Hand::new(&gfx, bounds(&list)).inspect_err(|e| log!("hand: {e}")).ok();
            self.turns.hand.replace(hand);
            let one = |m: &Monitor| {
                let listener = Box::new(|act| {
                    with(|h| h.act(act));
                });
                Side::new(&gfx, *m, listener, Box::new(|id| with(|h| h.stage.pose_of(id)).flatten()))
            };
            list.iter().map(one).collect::<Result<Vec<_>>>()
        });
        match made {
            Ok(sides) => drop(self.turns.sides.replace(sides)),
            Err(e) => log!("side: {e}"),
        }
    }

    /// Takes the windows there are now, and where each one is.
    pub(super) fn notice(&self) {
        if !self.turns.is_on() {
            return;
        }
        if self.turns.looking.replace(true) {
            return self.look_soon();
        }
        let list = monitors();
        let model = self.model.borrow().clone();
        let all = applications();
        self.turns.names.borrow_mut().forget_closed(&all.iter().map(|(id, _)| hwnd(*id)).collect::<Vec<_>>());
        let look = |(id, _): &(Id, u32)| {
            let placed = model.windows.get(id).filter(|_| is_movable(hwnd(*id)))?;
            let r = placed.home.map_or_else(|| normal_rect(hwnd(*id)), |home| unpack(&home));
            Some(Seen { id: *id, space: placed.space, monitor: monitor_of(&list, &r), app: self.turns.app(*id), minimized: tasks::is_minimized(hwnd(*id)) })
        };
        let seen: Vec<Seen> = all.iter().filter_map(look).collect();
        self.turns.looking.set(false);
        if let Some(scenes) = self.turns.scenes.borrow_mut().as_mut() {
            scenes.sync(&seen, id(root(unsafe { GetForegroundWindow() })));
        }
    }

    /// What goes at each side in a space, and in the middle.
    pub(super) fn seated(&self, space: usize) -> (Vec<Vec<Seat>>, Vec<Vec<Id>>) {
        self.seated_in(self.turns.scenes.borrow().as_ref(), space)
    }

    pub(super) fn seated_in(&self, scenes: Option<&Scenes>, space: usize) -> (Vec<Vec<Seat>>, Vec<Vec<Id>>) {
        let Some((scenes, space)) = scenes.zip(self.model.borrow().spaces.get(space).copied()) else {
            // Nobody waits anywhere.
            let count = monitors().len();
            return (vec![Vec::new(); count], vec![Vec::new(); count]);
        };
        let one = |(i, m): (usize, &Monitor)| (seats(m, &work_area(m), &scenes.slots(space, i), |id| self.turns.size_of(id)), scenes.center(space, i).to_vec());
        monitors().iter().enumerate().map(one).unzip()
    }

    pub(super) fn poses_of(seats: &[Vec<Seat>]) -> Poses {
        seats.iter().flatten().flat_map(|seat| seat.cards.iter().copied()).collect()
    }

    /// The sides show what they have in a space. Returns where each window goes, once the sides are as they have to be.
    pub(super) fn reseat(&self, space: usize) -> Poses {
        if !self.turns.is_on() {
            return Poses::new();
        }
        let (seats, centers) = self.seated(space);
        let poses = Self::poses_of(&seats);
        self.turns.poses.replace(poses.clone());
        self.turns.centers.replace(centers);
        self.show_seats(seats);
        self.turns.seen(poses, |i, side| self.is_side_wanted(i, side))
    }

    pub(super) fn show_seats(&self, seats: Vec<Vec<Seat>>) {
        let flying = self.turns.flying.borrow().clone();
        let before = self.turns.seats.replace(seats.clone());
        for (i, (side, seats)) in self.turns.sides.borrow().iter().zip(seats).enumerate() {
            if before.get(i) != Some(&seats) {
                side.update(seats, |seat| self.turns.faces(seat), &flying);
            }
        }
    }

    /// Those in the middle now that are seen, the one used last first.
    fn in_the_middle(&self) -> Vec<Id> {
        self.turns.centers.borrow().iter().flatten().filter(|id| !tasks::is_minimized(hwnd(**id))).copied().collect()
    }

    /// Who is in the middle has changed: windows go to the side and others come. `front` is the one that will be in use,
    /// and `from` where some of them are seen now, if it is not where they were.
    pub(super) fn rearrange(&self, front: Option<Id>, from: Poses) {
        let current = self.model.borrow().current;
        let (seats, centers) = self.seated(current);
        let same = from.is_empty() && *self.turns.seats.borrow() == seats && *self.turns.centers.borrow() == centers;
        let (mut before, after) = (self.turns.poses(), Self::poses_of(&seats));
        before.extend(from.iter().map(|(id, pose)| (*id, *pose)));
        self.turns.poses.replace(after.clone());
        self.turns.centers.replace(centers);
        self.place_sides();
        let note = |new: NewPlace| {
            match new.gives {
                Some(full) => self.turns.room.ask(new.id, full, new.place, unsafe { IsZoomed(hwnd(new.id)) }.as_bool()),
                None => drop(self.turns.room.forget(new.id)),
            }
            (new.id, new.place)
        };
        let places: Vec<(Id, RECT)> = self.new_places().into_iter().map(note).collect();
        if same && places.is_empty() {
            return self.hand_over(front);
        }
        let moves = |id: Id| before.contains_key(&id) != after.contains_key(&id);
        let here: Vec<Id> = {
            let model = self.model.borrow();
            model.windows.keys().filter(|id| model.is_here(**id) && !tasks::is_minimized(hwnd(**id))).copied().collect()
        };
        let game = monitors().iter().any(|m| is_filled(&m.rect));
        let animated = self.config.borrow().spaces.animation && !game && (!places.is_empty() || here.iter().any(|id| moves(*id)));
        if animated {
            let mut order: Vec<Id> = front.into_iter().chain(self.in_the_middle()).collect();
            order.dedup();
            let goes = self.turns.seen(after.clone(), |_, side| !side.is_out());
            let shifted = self.stage.swap(&self.model.borrow(), &before, &goes, &order, &places, |id| moves(id) || !after.contains_key(&id));
            match shifted {
                Ok(()) => drop(self.turns.flying.replace(after.keys().filter(|id| moves(**id)).copied().collect())),
                Err(e) => {
                    log!("shift: {e}");
                    self.stage.hide();
                }
            }
        }
        self.show_seats(seats);
        self.commit(current);
        for (id, place) in &places {
            resize_to(hwnd(*id), place, false);
        }
        self.hand_over(front);
        self.tell_desktop();
        self.play();
        if !self.stage.is_shown() {
            self.land();
        }
    }

    /// The windows in the middle that have to go to another place without leaving it: those that give room to a side that
    /// the mouse has called, and those that get back what they gave.
    fn new_places(&self) -> Vec<NewPlace> {
        let room = &self.turns.room;
        room.check(|id| {
            let exists = unsafe { IsWindow(Some(hwnd(id))) }.as_bool();
            (!exists || !tasks::is_minimized(hwnd(id))).then(|| (rect_of(hwnd(id)), unsafe { IsZoomed(hwnd(id)) }.as_bool()))
        });
        // Nothing changes under the hand of the user.
        if self.turns.is_carrying() {
            return Vec::new();
        }
        let stretch = self.config.borrow().stage.stretch;
        let (mut places, mut narrow) = (Vec::new(), Vec::new());
        for (i, side) in self.turns.sides.borrow().iter().enumerate() {
            if !stretch || !self.turns.is_on() || side.is_out() || !self.turns.is_called(i) {
                continue;
            }
            let (whole, scale) = (side.monitor().rect, side.monitor().scale);
            let edge = whole.left + column(side.monitor()) as i32;
            for id in self.turns.centers.borrow().get(i).into_iter().flatten().filter(|id| !tasks::is_minimized(hwnd(**id))) {
                narrow.push(*id);
                if room.has(*id) || is_out_of_reach(hwnd(*id)) || !can_change_size(hwnd(*id)) {
                    continue;
                }
                let full = self.place_of(*id);
                // The border of a maximized one is out of the screen, and nobody sees it.
                let seen = seen_at(hwnd(*id), &full);
                let seen = RECT { left: seen.left.max(whole.left), right: seen.right.min(whole.right), ..seen };
                places.extend(narrowed(&full, &seen, edge, (8.0 * scale) as i32).map(|place| NewPlace { id: *id, place, gives: Some(full) }));
            }
        }
        let back = room.all().into_iter().filter(|(id, _)| !narrow.contains(id) && self.on_screen(*id) && !tasks::is_minimized(hwnd(*id)));
        places.extend(back.map(|(id, place)| NewPlace { id, place, gives: None }));
        places
    }

    /// Where a window goes when it is on screen, although it may be away.
    fn place_of(&self, id: Id) -> RECT {
        let home = self.model.borrow().windows.get(&id).and_then(|w| w.home);
        home.map_or_else(|| rect_of(hwnd(id)), |home| unpack(&home))
    }

    /// A window that had given room gets it back at once, before something else is done with it.
    pub(super) fn give_back(&self, id: Id, wait: bool) {
        if let Some(full) = self.turns.room.forget(id) {
            resize_to(hwnd(id), &full, wait);
        }
    }

    /// Gives the keyboard to a window that does not have it.
    fn hand_over(&self, front: Option<Id>) {
        if front.is_some_and(|f| f != id(root(unsafe { GetForegroundWindow() }))) {
            self.focus(front);
        }
    }

    /// Whatever was on its way to the side is there.
    pub(super) fn land(&self) {
        self.turns.flying.replace(Vec::new());
        self.turns.sides.borrow().iter().for_each(|s| s.land());
    }

    /// The sides are not seen while the overview is, because it shows everything.
    pub(super) fn show_sides(&self, on: bool) {
        self.turns.calls.borrow_mut().iter_mut().for_each(|c| *c = Call::default());
        for (i, side) in self.turns.sides.borrow().iter().enumerate() {
            side.show_now(on && self.is_side_wanted(i, side));
        }
    }

    /// Tells Desktop what it has to do with its icons, and with the room for windows.
    pub(super) fn tell_desktop(&self) {
        let options = self.config.borrow().stage.clone();
        let mut state = 0;
        if self.turns.is_on() {
            let bare = self.turns.centers.borrow().iter().any(|c| c.iter().all(|id| tasks::is_minimized(hwnd(*id))));
            let some = |on: bool, what: usize| if on { what } else { 0 };
            state = ipc::STAGE_ON | some(options.recent, ipc::STAGE_SIDE) | some(options.stretch, ipc::STAGE_WHOLE) | some(bare, ipc::STAGE_DESKTOP);
        }
        if self.turns.told.replace(Some(state)) != Some(state) {
            ipc::post(ipc::DESKTOP_CLASS, ipc::stage_state_message(), WPARAM(state), LPARAM(0));
        }
    }

    // What windows and the user do.

    fn act(&self, act: Act) {
        if self.stage.is_shown() && self.stage.mode.get() != Mode::Shifting {
            return;
        }
        self.drop_hand();
        self.sync();
        self.notice();
        let (id, from) = {
            let mut scenes = self.turns.scenes.borrow_mut();
            let Some(scenes) = scenes.as_mut() else { return };
            match act {
                Act::Bring(id) => {
                    scenes.bring(id);
                    (id, Poses::new())
                }
                Act::Gather(id, from) => {
                    scenes.gather(id);
                    (id, from)
                }
            }
        };
        self.rearrange(Some(id), from);
    }

    /// A window has come to the front: the one in use, one that has just opened, or one that was at the side.
    pub(super) fn turn_to(&self, owner: Id, left: bool) {
        let known = self.turns.knows(owner);
        self.notice();
        if !self.model.borrow().windows.contains_key(&owner) {
            return self.rearrange(None, Poses::new());
        }
        // Windows gives the front to any other when the one that had it goes. Nobody has asked for that one.
        if known && left && !self.turns.stays(owner) {
            self.rearrange(None, Poses::new());
            return self.focus(None);
        }
        if let Some(scenes) = self.turns.scenes.borrow_mut().as_mut() {
            scenes.bring(owner);
        }
        self.front.set(owner);
        self.rearrange(Some(owner), Poses::new());
    }

    /// Windows have come, gone or been minimized without anybody going to another one.
    pub(super) fn look_again(&self) {
        if !self.turns.is_on() {
            return;
        }
        if self.stage.is_shown() || self.turns.hold.borrow().is_some() || is_pressed() {
            return self.look_soon();
        }
        self.sync();
        self.notice();
        // If the one in use has been closed, the one that comes back in its place is.
        let before = self.front.get();
        let (now, shell) = unsafe { (GetForegroundWindow(), GetShellWindow()) };
        let nobody = now.is_invalid() || now == shell || class_name(now).starts_with("Velora.");
        let closed = nobody && before != id(shell) && !self.turns.knows(before);
        let next = closed.then(|| {
            let current = { let model = self.model.borrow(); model.spaces[model.current] };
            let scenes = self.turns.scenes.borrow();
            scenes.as_ref().and_then(|s| (0..monitors().len()).find_map(|m| s.center(current, m).iter().find(|id| !tasks::is_minimized(hwnd(**id))).copied()))
        });
        self.rearrange(next.flatten(), Poses::new());
        self.tell_desktop();
    }

    pub(super) fn look_soon(&self) {
        // When a lot happens it does not wait for all of it to end.
        if self.turns.is_on() && !self.turns.soon.replace(true) {
            unsafe { SetTimer(Some(self.hwnd), TIMER_NOTICE, 130, None) };
        }
    }

    /// Leaves empty the middle of a monitor, or of all of them. When they already are, `back` brings what was there.
    pub(super) fn see_desktop(&self, monitor: Option<usize>, back: bool) {
        if self.stage.is_shown() {
            return;
        }
        self.sync();
        self.notice();
        let current = { let model = self.model.borrow(); model.spaces[model.current] };
        let mut front = None;
        if let Some(scenes) = self.turns.scenes.borrow_mut().as_mut() {
            let those: Vec<usize> = monitor.map_or_else(|| (0..monitors().len()).collect(), |m| vec![m]);
            let cleared = those.iter().fold(false, |any, m| scenes.clear(current, *m) | any);
            if !cleared && back {
                for m in those.iter().rev() {
                    front = scenes.slots(current, *m).first().map(|slot| slot.windows[0]).or(front);
                    if let Some(id) = front {
                        scenes.bring(id);
                    }
                }
            }
        }
        // Before anything moves: what is written meanwhile is not for a window that has gone.
        if front.is_none() && !self.on_screen(id(root(unsafe { GetForegroundWindow() }))) {
            self.front.set(id(unsafe { GetShellWindow() }));
            tasks::take_foreground(unsafe { GetShellWindow() });
        }
        self.rearrange(front, Poses::new());
    }

    /// The user is done with a window: it goes to the side with the others, instead of being minimized.
    pub(super) fn put_away(&self, window: HWND) {
        if self.stage.is_shown() && self.stage.mode.get() != Mode::Shifting {
            return;
        }
        self.drop_hand();
        self.sync();
        self.notice();
        let owner = id(root(window));
        let parted = self.turns.scenes.borrow_mut().as_mut().is_some_and(|s| s.part(owner));
        if !parted {
            // It is none of those that take turns, or stage mode has just been turned off.
            let _ = unsafe { ShowWindowAsync(window, SW_MINIMIZE) };
            return;
        }
        // Before anything moves: what is written meanwhile is not for a window that has gone.
        if !self.on_screen(id(root(unsafe { GetForegroundWindow() }))) {
            self.focus(None);
        }
        self.rearrange(None, Poses::new());
    }

    pub(super) fn pointed_monitor(&self) -> usize {
        let p = cursor();
        monitors().iter().position(|m| (m.rect.left..m.rect.right).contains(&p.x) && (m.rect.top..m.rect.bottom).contains(&p.y)).unwrap_or(0)
    }

    pub(super) fn grab(&self, window: HWND) {
        let (owner, main) = (id(root(window)), root(window));
        let before = rect_of(main);
        // One that fills the screen takes its own size as soon as it is dragged.
        let home = self.turns.room.full(owner).unwrap_or(if unsafe { IsZoomed(main) }.as_bool() { before_zoom(main) } else { before });
        let (monitor, p) = (self.pointed_monitor(), cursor());
        let far = monitors().get(monitor).map_or(0.0, |m| (p.x - m.rect.left) as f32);
        self.turns.grabbed.set(self.turns.is_on().then_some(Grab { id: owner, before, home, point: Some(POINT { x: p.x - before.left, y: p.y - before.top }), size: (width(&before), height(&before)), mouse: (p, 0), monitor, far, since: None }));
    }

    /// The user is taking a window over the side, where it can be left.
    pub(super) fn is_over_side(&self) -> bool {
        self.turns.is_on() && self.turns.is_over_side()
    }

    /// A window was left at the side. Returns whether it was.
    pub(super) fn leave_aside(&self) -> bool {
        let Some(Grab { id: owner, before, home, .. }) = self.turns.grabbed.take() else { return false };
        let now = rect_of(hwnd(owner));
        let moved = (now.left, now.top) != (before.left, before.top);
        if !moved || !self.is_over_side() {
            self.look_soon();
            return false;
        }
        self.sync();
        self.notice();
        let parted = self.turns.scenes.borrow_mut().as_mut().is_some_and(|s| s.part(owner));
        if parted {
            self.rearrange(None, Poses::new());
            // It comes back to where it was before the user took it, and not over the side.
            if let Some(placed) = self.model.borrow_mut().windows.get_mut(&owner).filter(|w| w.home.is_some()) {
                placed.home = Some(pack(&home));
            }
            self.save();
            if !self.on_screen(id(root(unsafe { GetForegroundWindow() }))) {
                self.focus(None);
            }
        }
        parted
    }

    // The sides come and go.

    /// Whether a side has to be on screen: nothing covers it, or the mouse has called it. While the user is taking a
    /// window somewhere it is always there, to leave it in it.
    fn is_side_wanted(&self, i: usize, side: &Side) -> bool {
        let monitor = side.monitor();
        if is_filled(&monitor.rect) {
            return false;
        }
        if self.turns.reached.get() == Some(i) {
            return true;
        }
        let r = monitor.rect;
        let area = RECT { left: r.left, right: r.left + column(monitor) as i32 - (8.0 * monitor.scale) as i32, top: r.top + (40.0 * monitor.scale) as i32, bottom: r.bottom };
        // One that has given room would be over it if nobody had called the side.
        let covers = |id: &Id| self.turns.room.has(*id) || overlap(&seen_at(hwnd(*id), &self.place_of(*id)), &area);
        let carrying = self.turns.is_carrying();
        // With nobody waiting there is nothing to see, but a window can be left there.
        let called = self.turns.is_called(i) && (carrying || self.turns.seats.borrow().get(i).is_none_or(|s| !s.is_empty()));
        let peeks = self.turns.peek.get().is_some_and(|until| Instant::now() < until);
        called || peeks || side.is_held() || self.config.borrow().stage.recent && (carrying || !self.in_the_middle().iter().any(covers))
    }

    /// Each side comes or goes, if it has to.
    pub(super) fn place_sides(&self) {
        for (i, side) in self.turns.sides.borrow().iter().enumerate() {
            side.leave(!self.is_side_wanted(i, side));
        }
    }

    /// Something else may put on screen a window that waits out of it: its own program, or Windows when there is another room
    /// for windows. It would be seen twice, there and at the side.
    fn mend(&self) {
        const TIMES: i32 = 3;
        let screen = bounds(&monitors());
        let lost: Vec<Id> = {
            let model = self.model.borrow();
            let on_screen = |id: Id| !tasks::is_minimized(hwnd(id)) && overlap(&rect_of(hwnd(id)), &screen);
            model.windows.iter().filter(|(id, w)| w.home.is_some() && on_screen(**id)).map(|(id, _)| *id).collect()
        };
        if lost.is_empty() || self.stage.is_shown() {
            return self.turns.astray.set(self.turns.astray.get().min(0));
        }
        // It may be on its way.
        let times = self.turns.astray.get() + 1;
        self.turns.astray.set(times);
        if times < TIMES {
            return;
        }
        // Whoever insists is not told all the time.
        self.turns.astray.set(-8 * TIMES);
        if lost.contains(&id(root(unsafe { GetForegroundWindow() }))) {
            unsafe { SetTimer(Some(self.hwnd), TIMER_FOLLOW, 10, None) };
            return;
        }
        let parts = parts_of(&applications());
        lost.into_iter().for_each(|id| self.send_out(&parts, id, height(&screen) + 600));
    }

    pub(super) fn watch_sides(&self) {
        if self.stage.is_shown() && self.stage.mode.get() != Mode::Shifting || self.turns.hold.borrow().is_some() {
            return;
        }
        self.mend();
        let carrying = self.turns.is_carrying();
        let (p, pressed) = (cursor(), is_pressed());
        let (list, near) = (monitors(), self.config.borrow().stage.near);
        for (i, side) in self.turns.sides.borrow().iter().enumerate() {
            let r = side.monitor().rect;
            if let Some(call) = self.turns.calls.borrow_mut().get_mut(i) {
                // With a window in the hand it does not have to be at the very edge, nor where the mouse goes on to another
                // monitor instead of stopping.
                let reach = match carrying {
                    true => (column(side.monitor()) * 0.4) as i32,
                    false if has_neighbour(&list, &r, p.y) => ((near * side.monitor().scale) as i32).max(1),
                    false => 1,
                };
                let at_edge = (r.left..=r.left + reach).contains(&p.x) && (r.top..r.bottom).contains(&p.y) && pressed == carrying;
                let turns = if call.on { !side.is_in_column(p) && !side.is_held() } else { at_edge && side.is_out() };
                call.times = if turns { call.times + 1 } else { 0 };
                if call.times >= if call.on { 3 } else { 2 } {
                    *call = Call { on: !call.on, times: 0 };
                }
            }
        }
        self.place_sides();
        // The windows in the middle follow the side.
        if self.turns.is_on() && !self.new_places().is_empty() {
            self.rearrange(None, Poses::new());
        }
    }

    pub(super) fn toggle_stage(&self) {
        let on = !self.config.borrow().stage.on;
        config::set("stage.on", on.into());
    }

    #[cfg(debug_assertions)]
    pub(super) fn describe_turns(&self) -> String {
        let sides: Vec<String> = self.turns.sides.borrow().iter().map(|s| s.describe()).collect();
        format!("on={} middle={:?} sides={sides:?}", self.turns.is_on(), self.turns.centers.borrow())
    }
}

unsafe extern "system" fn on_birth(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && child == 0 && !hwnd.is_invalid() {
        with(|h| h.on_birth(hwnd));
    }
}
