//! Animation helpers.

use std::cell::Cell;
use std::time::Instant;

/// Moves `value` towards `goal` at a speed proportional to the distance, landing exactly on it.
pub fn approach(value: f32, goal: f32, elapsed: f32, speed: f32, precision: f32) -> f32 {
    let next = goal + (value - goal) * (-speed * elapsed).exp();
    if (next - goal).abs() < precision { goal } else { next }
}

/// Moves something as a spring that never goes past its goal: it starts from rest, and a change of goal halfway does
/// not break the movement.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    speed: f32,
}

impl Spring {
    pub fn at(value: f32) -> Self {
        Self { value, speed: 0.0 }
    }

    /// The same movement, unless someone has put the value somewhere else meanwhile.
    pub fn resume(self, now: f32) -> Self {
        if self.value == now { self } else { Self::at(now) }
    }

    /// `pull` is how strong it is: at 14 it takes about half a second.
    pub fn go(&mut self, goal: f32, elapsed: f32, pull: f32, precision: f32) {
        let away = self.value - goal;
        let push = (self.speed + pull * away) * elapsed;
        let fade = (-pull * elapsed).exp();
        self.speed = (self.speed - pull * push) * fade;
        self.value = goal + (away + push) * fade;
        if (self.value - goal).abs() < precision && self.speed.abs() < precision * 20.0 {
            *self = Self::at(goal);
        }
    }
}

/// The movement of a spring from beginning to end, for who can follow it without help: Windows moves on its own what is
/// told beforehand, however busy the program is.
#[derive(Clone, Copy, Debug)]
pub struct Course {
    from: Spring,
    goal: f32,
    pull: f32,
}

/// A part of a [`Course`]: what the value is, since that moment, as a cubic of the seconds that have passed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub since: f32,
    pub cubic: [f32; 4],
}

impl Course {
    pub fn new(from: Spring, goal: f32, pull: f32) -> Self {
        Self { from, goal, pull }
    }

    /// How it goes after those seconds.
    pub fn after(&self, seconds: f32) -> Spring {
        let mut spring = self.from;
        spring.go(self.goal, seconds.max(0.0), self.pull, 0.0);
        spring
    }

    /// The seconds until it is that near of its goal, not to leave again.
    pub fn lasts(&self, near: f32) -> f32 {
        const LONGEST: usize = 100;
        let left = |seconds: f32| (self.after(seconds).value - self.goal).abs();
        // The last moment that is still far: a spring that was going the other way gets far before it comes.
        (0..LONGEST).rev().map(|i| i as f32 * PIECE).find(|t| left(*t) >= near).map_or(0.0, |t| t + PIECE)
    }

    pub fn pieces(&self, lasts: f32) -> Vec<Piece> {
        (0..(lasts / PIECE).round() as usize)
            .map(|i| {
                let since = i as f32 * PIECE;
                let (a, b) = (self.after(since), self.after(since + PIECE));
                let slope = (b.value - a.value) / PIECE;
                let square = (3.0 * slope - 2.0 * a.speed - b.speed) / PIECE;
                let cube = (a.speed + b.speed - 2.0 * slope) / (PIECE * PIECE);
                Piece { since, cubic: [a.value, a.speed, square, cube] }
            })
            .collect()
    }
}

/// How long each part of a [`Course`] is, in seconds.
pub const PIECE: f32 = 0.03;

/// The movement of a value that others also read and set: it goes on from its speed, unless someone has put the value
/// somewhere else.
#[derive(Default)]
pub struct Glide(Cell<Spring>);

impl Glide {
    /// Where the value is after a while. It is the goal itself when it has arrived.
    pub fn go(&self, now: f32, goal: f32, elapsed: f32, pull: f32, precision: f32) -> f32 {
        let mut spring = self.0.get().resume(now);
        spring.go(goal, elapsed, pull, precision);
        self.0.set(spring);
        spring.value
    }
}

/// Measures the time between the frames of an animation.
///
/// A fast wheel asks for movement hundreds of times per second, many times per frame. Only the first request
/// of an idle animation may start the clock: resetting it with each one would leave no time to move in.
pub struct Clock {
    last: Cell<Instant>,
    moving: Cell<bool>,
}

impl Default for Clock {
    fn default() -> Self {
        Self { last: Cell::new(Instant::now()), moving: Cell::new(false) }
    }
}

impl Clock {
    /// Something has to move. Harmless while it already does.
    pub fn wake(&self) {
        if !self.moving.replace(true) {
            self.last.set(Instant::now());
        }
    }

    /// Seconds since the previous frame. Long pauses count as a short one, so that nothing jumps.
    pub fn frame(&self) -> f32 {
        let now = Instant::now();
        now.duration_since(self.last.replace(now)).as_secs_f32().min(0.05)
    }

    /// Says after a frame whether there is more to come.
    pub fn keep(&self, moving: bool) {
        self.moving.set(moving);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_glide_starts_slowly_and_keeps_its_speed() {
        let glide = Glide::default();
        let mut at = 0.0;
        let mut steps = Vec::new();
        for i in 0..400 {
            // The goal goes further halfway, as with a wheel that keeps turning.
            let next = glide.go(at, if i < 6 { 100.0 } else { 200.0 }, 0.016, 18.0, 0.1);
            steps.push(next - at);
            at = next;
        }
        assert!(steps[0] < steps[1] && steps[1] < steps[2], "{:?}", &steps[..4]);
        assert!((steps[6] - steps[5]).abs() < steps[5], "{:?}", &steps[4..8]);
        assert!(steps.iter().all(|s| *s >= 0.0) && at == 200.0);
        // Dragged by hand somewhere else, it begins again.
        assert!((glide.go(50.0, 60.0, 0.016, 18.0, 0.1) - 50.0) < 1.0);
    }

    #[test]
    fn a_wheel_faster_than_the_screen_does_not_stop_the_movement() {
        let (clock, mut value, start) = (Clock::default(), 0.0, Instant::now());
        while start.elapsed() < Duration::from_millis(160) {
            // Many requests per frame, the last one right before painting.
            for _ in 0..8 {
                std::thread::sleep(Duration::from_millis(1));
                clock.wake();
            }
            value = approach(value, 1000.0, clock.frame(), 18.0, 0.5);
            clock.keep(value != 1000.0);
        }
        assert!(value > 800.0, "only moved to {value}");
    }

    #[test]
    fn a_spring_starts_slowly_arrives_and_does_not_go_past() {
        let mut s = Spring::at(0.0);
        s.go(1.0, 0.016, 14.0, 0.0005);
        let first = s.value;
        s.go(1.0, 0.016, 14.0, 0.0005);
        assert!(first < 0.03 && s.value - first > first, "{first} {}", s.value);
        let mut time = 0.032;
        while s.value != 1.0 {
            s.go(1.0, 0.016, 14.0, 0.0005);
            time += 0.016;
            assert!(s.value <= 1.0 && time < 1.2);
        }
        assert!(time > 0.4);
        // Halfway back it goes on a little before it turns.
        let mut s = Spring::at(0.0);
        (0..8).for_each(|_| s.go(1.0, 0.016, 14.0, 0.0005));
        let there = s.value;
        s.go(0.0, 0.004, 14.0, 0.0005);
        assert!(s.value > there);
    }

    #[test]
    fn a_course_is_the_same_movement_told_beforehand() {
        let mut half = Spring::at(0.0);
        half.go(200.0, 0.1, 9.0, 0.0);
        // From rest, and turning back halfway.
        for (from, goal) in [(Spring::at(0.0), 200.0), (half, 0.0)] {
            let course = Course::new(from, goal, 9.0);
            let lasts = course.lasts(0.5);
            assert!(lasts > 0.3 && lasts < 1.5, "{lasts}");
            assert!((course.after(lasts).value - goal).abs() < 0.5);
            let pieces = course.pieces(lasts);
            for i in 0..(lasts / 0.007) as usize {
                let t = i as f32 * 0.007;
                let piece = pieces.iter().rfind(|p| p.since <= t).unwrap();
                let (u, [a, b, c, d]) = (t - piece.since, piece.cubic);
                let told = a + u * (b + u * (c + u * d));
                assert!((told - course.after(t).value).abs() < 0.05, "{t}: {told}");
            }
        }
        assert_eq!(Course::new(Spring::at(3.0), 3.0, 9.0).lasts(0.5), 0.0);
    }

    #[test]
    fn waking_up_does_not_count_the_time_asleep() {
        let clock = Clock::default();
        std::thread::sleep(Duration::from_millis(30));
        clock.wake();
        assert!(clock.frame() < 0.02);
    }
}
