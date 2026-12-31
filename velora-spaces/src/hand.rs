//! A window that the user is taking to the side in stage mode. Its picture follows the mouse, and the nearer it is the
//! more it is like those that wait there. The real one is out of the screen until it is left somewhere.

use crate::sheet::{Card, Pose, Sheet, share_of_side};
use crate::side::{Seat, icon_size, icons_at, shadow_of};
use crate::stage::{has_frame, pictured};
use crate::windows_now::{has_painted, rect_of};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::anim::{Clock, Spring};
use velora_core::gfx::{Bitmap, Gfx, RectF, Surface, rect};
use velora_core::miniature::{ROUND, has_dark_title};
use velora_core::shadow;
use velora_core::thumbnail::Thumbnail;
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Hand");
/// How fast it takes its size, and how fast it goes to its place once it is let go.
const FOLLOWS: f32 = 20.0;
const LANDS: f32 = 17.0;

/// Where a window can be left at the side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// By itself, before the set that is now in that position.
    Gap(usize),
    /// In the set of that window.
    Into(crate::model::Id),
}

/// How much like those at the side a window is, from 0 to 1, with the mouse at `x` from the left of the monitor. `far` is
/// the furthest it has been: one that was taken near the side does not begin to change until it goes towards it.
pub fn nearness(x: f32, far: f32, column: f32) -> f32 {
    let begins = (far - 0.12 * column).min(1.9 * column);
    let ends = (begins - 0.35 * column).min(0.7 * column);
    if ends < 0.08 * column { 0.0 } else { ((begins - x) / (begins - ends)).clamp(0.0, 1.0) }
}

/// What the mouse points at among some seats as they are when nobody opens a gap between them. It does not look at where
/// they are seen, which changes with the answer.
pub fn aim(seats: &[Seat], y: f32) -> Target {
    let shown = seats.iter().filter(|s| !s.hidden);
    let mut count = 0;
    for (i, seat) in shown.enumerate() {
        let (top, bottom) = (seat.place.top, seat.place.bottom);
        let middle = (top + bottom) / 2.0;
        if (y - middle).abs() < 0.32 * (bottom - top) {
            return Target::Into(seat.windows[0]);
        }
        if y < middle {
            return Target::Gap(i);
        }
        count = i + 1;
    }
    Target::Gap(count)
}

/// How a window is held.
#[derive(Clone, Copy)]
struct Grip {
    /// What is seen of the window in its true size, and the size it would have at the side.
    full: (f32, f32),
    small: (f32, f32),
    /// Where in it the mouse is, from 0 to 1.
    at: (f32, f32),
    /// The curve of its corners in each size.
    round: (f32, f32),
}

impl Grip {
    /// Where it is seen with the mouse at `p`. From its true size, where the mouse stays on the same point of it, to the
    /// small one, which has it in the middle.
    fn pose(&self, near: f32, p: (f32, f32)) -> Pose {
        let between = |a: f32, b: f32| a + (b - a) * near;
        // By the same proportion in each moment, which is what looks even.
        let size = |full: f32, small: f32| full * (small / full.max(1.0)).powf(near);
        let (w, h) = (size(self.full.0, self.small.0), size(self.full.1, self.small.1));
        let (x, y) = (p.0 - w * between(self.at.0, 0.5), p.1 - h * between(self.at.1, 0.5));
        // As large as it is, it has to be on whole pixels to look like the window.
        let r = if near == 0.0 { rect(x.round(), y.round(), w, h) } else { rect(x, y, w, h) };
        Pose { r, turn: near, opacity: 1.0, round: between(self.round.0, self.round.1) }
    }
}

struct Held {
    card: Card,
    grip: Grip,
    near: Spring,
    goal: f32,
    small: [Spring; 2],
    /// The scale of the monitor for its icon, once it has it.
    icon: Option<f32>,
    /// It has been let go: from where, to where, and how much of the way it has done.
    lands: Option<(Pose, Pose, Spring)>,
}

pub struct Hand {
    /// Over everything on every monitor. While it holds something the mouse is only for it.
    glass: HWND,
    whole: RECT,
    gfx: Rc<Gfx>,
    sheet: Sheet,
    /// The icon of its application, over it.
    surface: Surface,
    held: RefCell<Option<Held>>,
    clock: Clock,
    pointer: Cell<(f32, f32)>,
}

impl Hand {
    pub fn new(gfx: &Rc<Gfx>, whole: RECT) -> Result<Rc<Self>> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let glass = create_window(CLASS, "", ex, WS_POPUP, whole, None)?;
        let made = || -> Result<(Surface, Sheet)> {
            unsafe { SetLayeredWindowAttributes(glass, Default::default(), 255, LWA_ALPHA)? };
            let surface = Surface::detached(gfx, 1, 1, true)?;
            let sheet = Sheet::new(gfx, glass, &surface, true, &[rect(0.0, 0.0, width(&whole) as f32, height(&whole) as f32)], 0)?;
            Ok((surface, sheet))
        };
        let (surface, sheet) = made().inspect_err(|_| {
            let _ = unsafe { DestroyWindow(glass) };
        })?;
        Ok(Rc::new(Self { glass, whole, gfx: gfx.clone(), sheet, surface, held: RefCell::default(), clock: Clock::default(), pointer: Cell::default() }))
    }

    /// Shows a window right where it is, over the real one, taken by a `point` of it from its corner. Without it, by where
    /// the mouse is now. `small` is the size it would have at the side, and `round` the
    /// curve of its corners there.
    pub fn take(&self, source: HWND, p: POINT, point: Option<POINT>, scale: f32, small: (f32, f32), round: f32) -> Result<()> {
        self.sheet.clear();
        let now = rect_of(source);
        let size = Thumbnail::new(self.glass, source).and_then(|t| t.size()).ok_or_else(Error::empty)?;
        let (seen, cut) = pictured(source, &now, &now, size, true);
        let full = (width(&seen) as f32, height(&seen) as f32);
        let mut card = self.sheet.add(source, cut, Some(0), None)?;
        self.sheet.refine(&mut card, source, cut, small)?;
        self.sheet.cast_at_side(&self.gfx, &card, small, || shadow_of(source, small, round / ROUND))?;
        let framed = has_frame(source);
        let soft = framed.then(|| shadow::of_window(full, scale, has_dark_title(source)));
        self.sheet.cast(&self.gfx, &card, full, soft.as_ref())?;
        let more = framed.then(|| shadow::more_in_use(full, scale, has_dark_title(source))).flatten();
        self.sheet.cast_more(&self.gfx, &card, more.as_ref())?;
        let point = point.unwrap_or(POINT { x: p.x - now.left, y: p.y - now.top });
        let at = ((point.x + now.left - seen.left) as f32 / full.0.max(1.0), (point.y + now.top - seen.top) as f32 / full.1.max(1.0));
        let corner = if framed && is_windows_11() && !unsafe { IsZoomed(source) }.as_bool() { 8.0 * scale } else { 0.0 };
        let grip = Grip { full, small, at, round: (corner, round) };
        self.held.replace(Some(Held { card, grip, near: Spring::default(), goal: 0.0, small: [Spring::at(small.0), Spring::at(small.1)], icon: None, lands: None }));
        self.pointer.set((p.x as f32, p.y as f32));
        self.clock.wake();
        self.step();
        self.listen(true);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        unsafe {
            SetWindowPos(self.glass, Some(HWND_TOPMOST), 0, 0, 0, 0, flags)?;
            // Until it is really on screen.
            let _ = DwmFlush();
        }
        Ok(())
    }

    pub fn lacks_icon(&self) -> bool {
        self.held.borrow().as_ref().is_some_and(|h| h.icon.is_none())
    }

    /// Takes the icon of its application. It is seen when the window is like those at the side.
    pub fn dress(&self, icon: &Bitmap, scale: f32) {
        let size = icon_size(scale);
        let drawn = self.surface.resize(size as u32, size as u32).and_then(|()| {
            self.surface.draw_at_once(|c| {
                c.image(icon, rect(0.0, 0.0, size, size), 1.0);
                Ok(())
            })
        });
        match drawn {
            Ok(()) => self.held.borrow_mut().iter_mut().for_each(|h| h.icon = Some(scale)),
            Err(e) => velora_core::log!("icon in the hand: {e}"),
        }
    }

    /// Whether the mouse is for it, or goes through. Only while it holds something: one that is hidden and takes the mouse
    /// asks to be painted all the time, and Windows does not let paint those that do not take it, like the sides.
    fn listen(&self, on: bool) {
        unsafe {
            let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(self.glass, GWL_EXSTYLE) as u32);
            let ex = if on { ex & !WS_EX_TRANSPARENT } else { ex | WS_EX_TRANSPARENT };
            SetWindowLongPtrW(self.glass, GWL_EXSTYLE, ex.0 as isize);
        }
    }

    pub fn is_busy(&self) -> bool {
        self.held.borrow().is_some()
    }

    /// Where the mouse is, how much the window has to be like those at the side, and the size of these.
    pub fn follow(&self, p: POINT, near: f32, small: (f32, f32)) {
        self.pointer.set((p.x as f32, p.y as f32));
        if let Some(held) = self.held.borrow_mut().as_mut() {
            (held.goal, held.grip.small) = (near, small);
        }
    }

    /// Where the window would be in its true size with the mouse there.
    pub fn at_full(&self, p: POINT) -> Option<RectF> {
        self.held.borrow().as_ref().map(|h| h.grip.pose(0.0, (p.x as f32, p.y as f32)).r)
    }

    /// The user lets it go, and it goes to its place. Without a curve for its corners it takes that of the window.
    pub fn land(&self, r: RectF, side: Option<Pose>) {
        self.listen(false);
        let from = self.pose();
        if let Some((held, from)) = self.held.borrow_mut().as_mut().zip(from) {
            let to = side.unwrap_or(Pose { r, turn: 0.0, opacity: 1.0, round: held.grip.round.0 });
            held.lands = Some((from, to, Spring::default()));
        }
    }

    /// The place where it goes is not where it was.
    pub fn land_at(&self, pose: Pose) {
        if let Some((_, to, _)) = self.held.borrow_mut().as_mut().and_then(|h| h.lands.as_mut()) {
            *to = pose;
        }
    }

    pub fn has_landed(&self) -> bool {
        self.held.borrow().as_ref().is_some_and(|h| h.lands.is_some_and(|(.., done)| done == Spring::at(1.0)))
    }

    /// Where it is seen now.
    fn pose(&self) -> Option<Pose> {
        let held = self.held.borrow();
        let held = held.as_ref()?;
        let Some((from, to, done)) = &held.lands else {
            let grip = Grip { small: (held.small[0].value, held.small[1].value), ..held.grip };
            return Some(grip.pose(held.near.value, self.pointer.get()));
        };
        let between = |a: f32, b: f32| a + (b - a) * done.value;
        let (a, b) = (&from.r, &to.r);
        let r = RectF { left: between(a.left, b.left), top: between(a.top, b.top), right: between(a.right, b.right), bottom: between(a.bottom, b.bottom) };
        Some(Pose { r, turn: between(from.turn, to.turn), opacity: between(from.opacity, to.opacity), round: between(from.round, to.round) })
    }

    /// Moves it a little.
    pub fn step(&self) {
        let elapsed = self.clock.frame();
        if let Some(held) = self.held.borrow_mut().as_mut() {
            held.near.go(held.goal, elapsed, FOLLOWS, 0.002);
            for (size, goal) in held.small.iter_mut().zip([held.grip.small.0, held.grip.small.1]) {
                size.go(goal, elapsed, FOLLOWS, 0.3);
            }
            if let Some((.., done)) = &mut held.lands {
                done.go(1.0, elapsed, LANDS, 0.002);
            }
        }
        if let Some((held, pose)) = self.held.borrow().as_ref().zip(self.pose()) {
            // It is the window in use, until it is one of those that wait.
            held.card.shade(1.0, 1.0 - pose.turn);
        }
        self.place();
    }

    fn place(&self) {
        let (x, y) = (self.whole.left as f32, self.whole.top as f32);
        if let Some((held, pose)) = self.held.borrow().as_ref().zip(self.pose()) {
            let r = RectF { left: pose.r.left - x, top: pose.r.top - y, right: pose.r.right - x, bottom: pose.r.bottom - y };
            held.card.pose(&Pose { r, ..pose });
            let share = share_of_side((r.right - r.left) / held.small[0].value.max(1.0), pose.turn);
            self.sheet.place_drawn(held.icon.map_or((0.0, 0.0), |scale| icons_at(&r, scale)), if held.icon.is_some() { share } else { 0.0 });
        }
        self.sheet.commit();
    }

    /// The real window is already behind, with its shadow. Two would be darker than one.
    pub fn leave_shadow(&self) {
        if let Some(held) = self.held.borrow().as_ref() {
            held.card.shade(0.0, 0.0);
        }
        self.place();
    }

    /// Whatever it had is already somewhere else.
    pub fn put_down(&self) {
        if self.held.take().is_some() {
            self.sheet.clear();
            self.sheet.place_drawn((0.0, 0.0), 0.0);
            self.sheet.commit();
            self.listen(false);
            let _ = unsafe { ShowWindow(self.glass, SW_HIDE) };
        }
    }
}

impl Drop for Hand {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.glass) };
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => has_painted(hwnd),
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            // It covers every monitor, whatever their scale.
            WM_DPICHANGED => {}
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLUMN: f32 = 345.0;

    /// It is hidden nearly all the time. If it asks to be painted for ever, a whole processor goes, and no timer comes.
    #[test]
    fn it_does_not_ask_for_anything_while_it_is_hidden() {
        let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
        let gfx = Rc::new(Gfx::new().unwrap());
        let hand = Hand::new(&gfx, RECT { left: 0, top: 0, right: 200, bottom: 200 }).unwrap();
        let (mut asked, mut rang) = (0, false);
        unsafe {
            SetTimer(Some(hand.glass), 1, 10, None);
            let until = std::time::Instant::now() + std::time::Duration::from_millis(120);
            let mut msg = MSG::default();
            while std::time::Instant::now() < until {
                if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    asked += (msg.message == WM_PAINT) as u32;
                    rang |= msg.message == WM_TIMER;
                    DispatchMessageW(&msg);
                }
            }
        }
        assert!(asked < 5 && rang, "{asked} {rang}");
    }

    #[test]
    fn it_changes_only_on_its_way_to_the_side() {
        assert_eq!(nearness(2000.0, 2000.0, COLUMN), 0.0);
        assert_eq!(nearness(1.9 * COLUMN, 2000.0, COLUMN), 0.0);
        assert_eq!(nearness(0.0, 2000.0, COLUMN), 1.0);
        let steps: Vec<f32> = (0..=40).map(|i| nearness(700.0 - i as f32 * 15.0, 2000.0, COLUMN)).collect();
        assert!(steps.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] < 0.08), "{steps:?}");
        // Taken right beside the side: nothing changes until it goes towards it.
        assert_eq!(nearness(400.0, 400.0, COLUMN), 0.0);
        assert!(nearness(300.0, 400.0, COLUMN) > 0.0 && nearness(120.0, 400.0, COLUMN) == 1.0);
        // Taken at the very edge, it has to leave it first.
        assert_eq!((nearness(40.0, 40.0, COLUMN), nearness(0.0, 100.0, COLUMN)), (0.0, 0.0));
        assert_eq!(nearness(60.0, 600.0, COLUMN), 1.0);
    }

    #[test]
    fn it_goes_in_a_set_or_between_two() {
        let seat = |id: isize, top: f32, hidden: bool| Seat { windows: vec![id], place: rect(20.0, top, 300.0, 200.0), hidden, cards: Vec::new() };
        let seats = [seat(1, 500.0, false), seat(2, 760.0, false), seat(3, 760.0, true)];
        let at = |y: f32| aim(&seats, y);
        assert_eq!((at(0.0), at(520.0), at(600.0)), (Target::Gap(0), Target::Gap(0), Target::Into(1)));
        assert_eq!((at(730.0), at(860.0), at(2000.0)), (Target::Gap(1), Target::Into(2), Target::Gap(2)));
        assert_eq!(aim(&[], 300.0), Target::Gap(0));
    }

    #[test]
    fn the_mouse_stays_on_the_same_point_until_it_gets_small() {
        let grip = Grip { full: (1900.0, 1500.0), small: (305.0, 241.0), at: (0.3, 0.02), round: (12.0, 9.0) };
        let whole = grip.pose(0.0, (1000.0, 400.0));
        assert_eq!((whole.r.left, whole.r.top, whole.r.right, whole.turn, whole.round), (430.0, 370.0, 2330.0, 0.0, 12.0));
        let small = grip.pose(1.0, (200.0, 900.0));
        assert!((small.r.left - 47.5).abs() < 0.1 && (small.r.right - small.r.left - 305.0).abs() < 0.1 && small.turn == 1.0);
        let half = grip.pose(0.5, (400.0, 900.0));
        assert!(half.r.right - half.r.left < 1900.0 / 2.0 && half.r.left < 400.0 && half.r.right > 400.0);
    }
}
