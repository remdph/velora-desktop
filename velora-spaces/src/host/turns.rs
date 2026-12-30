//! Stage mode: what windows do decides who is in the middle, and what the user asks for at the side.

use super::*;
use crate::scene::{Scenes, Seen};
use crate::sheet::Poses;
use crate::side::{Act, Face, Seat, Side, column, seats};
use crate::tiling::work_area;
use velora_core::backdrop::Monitor;
use velora_core::config;
use velora_core::gfx::Gfx;
use velora_core::tasks::{Identifier, Identity, is_filled};
use velora_core::win::{cursor, visible_frame, width};

/// How often it looks whether the side is covered, or the mouse calls it. In milliseconds.
const WATCH: u32 = 120;

/// The mouse has gone to the edge of a monitor to see its side.
#[derive(Clone, Copy, Default)]
struct Call {
    on: bool,
    /// How many times in a row it has been seen where it changes.
    times: u32,
}

#[derive(Default)]
pub struct Turns {
    scenes: RefCell<Option<Scenes>>,
    sides: RefCell<Vec<Rc<Side>>>,
    calls: RefCell<Vec<Call>>,
    /// What was at each side the last time, and what was in the middle.
    seats: RefCell<Vec<Vec<Seat>>>,
    centers: RefCell<Vec<Vec<Id>>>,
    poses: RefCell<Poses>,
    /// Those that the stage is taking to the side now.
    flying: RefCell<Vec<Id>>,
    names: RefCell<Identifier>,
    apps: RefCell<Vec<(Identity, Face)>>,
    /// A window that the user is dragging, and where it was.
    grabbed: Cell<Option<(Id, RECT)>>,
    /// What Desktop was told.
    told: Cell<Option<usize>>,
    /// Finding out what each window is may attend messages, and one of them may ask for the same.
    looking: Cell<bool>,
}

/// Where a window is when it is not minimized.
fn normal_rect(hwnd: HWND) -> RECT {
    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    if tasks::is_minimized(hwnd) && unsafe { GetWindowPlacement(hwnd, &mut placement) }.is_ok() { placement.rcNormalPosition } else { rect_of(hwnd) }
}

/// The monitor where there is more of a window.
fn monitor_of(list: &[Monitor], r: &RECT) -> usize {
    let shared = |m: &Monitor| {
        let (w, h) = (r.right.min(m.rect.right) - r.left.max(m.rect.left), r.bottom.min(m.rect.bottom) - r.top.max(m.rect.top));
        w.max(0) as i64 * h.max(0) as i64
    };
    (0..list.len()).max_by_key(|i| (shared(&list[*i]), std::cmp::Reverse(*i))).unwrap_or(0)
}

/// The size that is seen of a window.
fn size_of_window(id: Id) -> (f32, f32) {
    visible_frame(hwnd(id)).map_or((16.0, 10.0), |r| (width(&r).max(1) as f32, height(&r).max(1) as f32))
}

impl Turns {
    pub fn is_on(&self) -> bool {
        self.scenes.borrow().is_some()
    }

    /// Whether a window is not waiting at the side.
    pub fn stays(&self, id: Id) -> bool {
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

    /// Whether it was at the side.
    pub fn gather(&self, id: Id) -> bool {
        self.scenes.borrow_mut().as_mut().is_some_and(|s| s.gather(id))
    }

    /// Before leaving: every window goes back to its place.
    pub fn clear(&self) {
        self.scenes.replace(None);
        self.sides.replace(Vec::new());
    }

    pub fn poses(&self) -> Poses {
        self.poses.borrow().clone()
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
        // The windows that fill the screen make room before anything moves.
        self.tell_desktop();
        self.sync();
        self.notice();
        let front = id(root(unsafe { GetForegroundWindow() }));
        self.rearrange(Some(front).filter(|f| self.on_screen(*f) && self.model.borrow().windows.contains_key(f)), Poses::new());
        unsafe { SetTimer(Some(self.hwnd), TIMER_WATCH, WATCH, None) };
        log!("stage mode on");
    }

    fn end_turns(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WATCH) };
        self.turns.scenes.replace(None);
        self.rearrange(None, Poses::new());
        self.turns.sides.replace(Vec::new());
        self.turns.seats.replace(Vec::new());
        self.turns.centers.replace(Vec::new());
        self.turns.poses.replace(Poses::new());
        self.tell_desktop();
        log!("stage mode off");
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
            let one = |m: &Monitor| {
                let listener = Box::new(|act| {
                    with(|h| h.act(act));
                });
                Side::new(&gfx, *m, listener)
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
    fn seated(&self, space: usize) -> (Vec<Vec<Seat>>, Vec<Vec<Id>>) {
        let scenes = self.turns.scenes.borrow();
        let Some((scenes, space)) = scenes.as_ref().zip(self.model.borrow().spaces.get(space).copied()) else {
            // Nobody waits anywhere.
            let count = monitors().len();
            return (vec![Vec::new(); count], vec![Vec::new(); count]);
        };
        let one = |(i, m): (usize, &Monitor)| (seats(m, &work_area(m), &scenes.slots(space, i), size_of_window), scenes.center(space, i).to_vec());
        monitors().iter().enumerate().map(one).unzip()
    }

    fn poses_of(seats: &[Vec<Seat>]) -> Poses {
        seats.iter().flatten().flat_map(|seat| seat.cards.iter().copied()).collect()
    }

    /// The sides show what they have in a space. Returns where each window goes.
    pub(super) fn reseat(&self, space: usize) -> Poses {
        if !self.turns.is_on() {
            return Poses::new();
        }
        let (seats, centers) = self.seated(space);
        let poses = Self::poses_of(&seats);
        self.turns.poses.replace(poses.clone());
        self.turns.centers.replace(centers);
        self.show_seats(seats);
        poses
    }

    fn show_seats(&self, seats: Vec<Vec<Seat>>) {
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
        if from.is_empty() && *self.turns.seats.borrow() == seats && *self.turns.centers.borrow() == centers {
            return self.hand_over(front);
        }
        let (mut before, after) = (self.turns.poses(), Self::poses_of(&seats));
        before.extend(from.iter().map(|(id, pose)| (*id, *pose)));
        let moves = |id: Id| before.contains_key(&id) != after.contains_key(&id);
        let here: Vec<Id> = {
            let model = self.model.borrow();
            model.windows.keys().filter(|id| model.is_here(**id) && !tasks::is_minimized(hwnd(**id))).copied().collect()
        };
        self.turns.poses.replace(after.clone());
        self.turns.centers.replace(centers);
        let game = monitors().iter().any(|m| is_filled(&m.rect));
        let animated = self.config.borrow().spaces.animation && !game && here.iter().any(|id| moves(*id));
        if animated {
            let mut order: Vec<Id> = front.into_iter().chain(self.in_the_middle()).collect();
            order.dedup();
            let shifted = self.stage.swap(&self.model.borrow(), &before, &after, &order, |id| moves(id) || !after.contains_key(&id));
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
        self.hand_over(front);
        self.tell_desktop();
        self.watch_sides();
        self.play();
        if !self.stage.is_shown() {
            self.land();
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
            state = ipc::STAGE_ON | if options.recent { ipc::STAGE_SIDE } else { 0 } | if bare { ipc::STAGE_DESKTOP } else { 0 };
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
        if self.stage.is_shown() || unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0 {
            return self.look_soon();
        }
        self.sync();
        self.notice();
        self.rearrange(None, Poses::new());
        self.tell_desktop();
    }

    pub(super) fn look_soon(&self) {
        if self.turns.is_on() {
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

    pub(super) fn pointed_monitor(&self) -> usize {
        let p = cursor();
        monitors().iter().position(|m| (m.rect.left..m.rect.right).contains(&p.x) && (m.rect.top..m.rect.bottom).contains(&p.y)).unwrap_or(0)
    }

    pub(super) fn grab(&self, window: HWND) {
        let owner = id(root(window));
        self.turns.grabbed.set(self.turns.is_on().then(|| (owner, rect_of(hwnd(owner)))));
    }

    /// The user is taking a window over the side, where it can be left.
    pub(super) fn is_over_side(&self) -> bool {
        self.turns.is_on() && self.turns.is_over_side()
    }

    /// A window was left at the side. Returns whether it was.
    pub(super) fn leave_aside(&self) -> bool {
        let Some((owner, before)) = self.turns.grabbed.take() else { return false };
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
                placed.home = Some(pack(&before));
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
        let r = monitor.rect;
        let area = RECT { left: r.left, right: r.left + column(monitor) as i32 - (8.0 * monitor.scale) as i32, top: r.top + (40.0 * monitor.scale) as i32, bottom: r.bottom };
        let covers = |id: &Id| visible_frame(hwnd(*id)).is_some_and(|f| velora_core::win::overlap(&f, &area));
        let called = self.turns.calls.borrow().get(i).is_some_and(|c| c.on);
        called || side.is_held() || self.config.borrow().stage.recent && (self.turns.grabbed.get().is_some() || !self.in_the_middle().iter().any(covers))
    }

    pub(super) fn watch_sides(&self) {
        if self.stage.is_shown() && self.stage.mode.get() != Mode::Shifting {
            return;
        }
        let (p, pressed) = (cursor(), unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0);
        for (i, side) in self.turns.sides.borrow().iter().enumerate() {
            let r = side.monitor().rect;
            if let Some(call) = self.turns.calls.borrow_mut().get_mut(i) {
                let at_edge = (r.left..=r.left + 1).contains(&p.x) && (r.top..r.bottom).contains(&p.y) && !pressed;
                let turns = if call.on { !side.is_in_column(p) && !side.is_held() } else { at_edge && side.is_out() };
                call.times = if turns { call.times + 1 } else { 0 };
                if call.times >= if call.on { 3 } else { 2 } {
                    *call = Call { on: !call.on, times: 0 };
                }
            }
            side.leave(!self.is_side_wanted(i, side));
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
