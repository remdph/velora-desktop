//! The time of a recording, which stops while it is paused. Frames and sound follow the same one.

use std::sync::Mutex;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// In a second, in the unit Windows dates sound with.
pub const SECOND: i64 = 10_000_000;

/// Now, on the clock Windows dates sound with.
pub fn now() -> i64 {
    static PACE: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let read = |f: unsafe fn(*mut i64) -> windows::core::Result<()>| {
        let mut value = 0;
        let _ = unsafe { f(&mut value) };
        value
    };
    let pace = *PACE.get_or_init(|| read(|v| unsafe { QueryPerformanceFrequency(v) }).max(1));
    (read(|v| unsafe { QueryPerformanceCounter(v) }) as i128 * SECOND as i128 / pace as i128) as i64
}

#[derive(Default)]
struct State {
    start: Option<i64>,
    /// How long it was paused, before the current pause.
    paused: i64,
    since: Option<i64>,
}

#[derive(Default)]
pub struct Timeline(Mutex<State>);

impl Timeline {
    pub fn start(&self) {
        self.0.lock().unwrap().start.get_or_insert(now());
    }

    pub fn pause(&self, pause: bool) {
        self.pause_at(pause, now());
    }

    fn pause_at(&self, pause: bool, at: i64) {
        let mut s = self.0.lock().unwrap();
        match (pause, s.since) {
            (true, None) => s.since = Some(at),
            (false, Some(since)) => {
                // Before it starts there is nothing to take out.
                s.paused += (at - since.max(s.start.unwrap_or(at))).max(0);
                s.since = None;
            }
            _ => {}
        }
    }

    /// What had been recorded at a moment. `None` before the start.
    pub fn at(&self, moment: i64) -> Option<i64> {
        let s = self.0.lock().unwrap();
        let start = s.start?;
        Some((moment.min(s.since.unwrap_or(i64::MAX)) - start - s.paused).max(0))
    }

    pub fn recorded(&self) -> i64 {
        self.at(now()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_do_not_count() {
        let t = Timeline::default();
        assert_eq!(t.at(500), None);
        t.0.lock().unwrap().start = Some(1000);
        assert_eq!(t.at(1500), Some(500));
        t.pause_at(true, 2000);
        t.pause_at(true, 2100);
        assert_eq!((t.at(1900), t.at(9000)), (Some(900), Some(1000)));
        t.pause_at(false, 5000);
        assert_eq!(t.at(5600), Some(1600));
        t.pause_at(true, 6000);
        t.pause_at(false, 7000);
        assert_eq!(t.at(7000), Some(2000));
        // What was dated before the start is at the start.
        assert_eq!(t.at(10), Some(0));
    }
}
