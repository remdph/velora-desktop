//! When a window that moves draws its next frame.
//!
//! Left to itself, Windows lets a program draw several frames ahead of the screen: with everything that follows the
//! mouse, what is seen was drawn five frames ago. Here each frame waits for the one before to be on screen, and is drawn
//! with what there is at that moment.

use std::cell::Cell;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain1, IDXGISwapChain2};
use windows::Win32::System::Performance::QueryPerformanceFrequency;
use windows::Win32::System::Threading::WaitForSingleObjectEx;
use windows::core::{Interface, Result};

/// Two frames this near belong to a movement. A single one, as when a key is pressed, waits for nothing.
const STEADY: Duration = Duration::from_millis(40);
/// Windows does not show the frames of a window that nobody sees, and there is no use in waiting for them.
const MOST: u32 = 50;
/// While the user drags a border there is one size after another, each with a single frame. Waiting for each would leave
/// the window behind the mouse.
const RESIZING: Duration = Duration::from_millis(100);
/// How many frames in a row have to come late for it to be the computer, and not something that happened once.
const LATE: u32 = 10;

thread_local! {
    /// The last surface of this thread that drew, and when. Two that move at once would wait for each other.
    static LAST: Cell<Option<(usize, Instant)>> = const { Cell::new(None) };
}

pub struct Pace {
    /// Windows signals it once for each frame that has been on screen.
    ready: HANDLE,
    /// How many frames have not been on screen yet, as far as it knows.
    ahead: Cell<u32>,
    /// How many there may be when another one begins: more than none only if this computer needs more than the time of a
    /// frame to draw one.
    room: Cell<u32>,
    begun: Cell<Option<Instant>>,
    resized: Cell<Option<Instant>>,
    late: Cell<u32>,
}

impl Pace {
    /// The swap chain has to be made with `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT`.
    pub fn new(swap: &IDXGISwapChain1) -> Result<Self> {
        let swap: IDXGISwapChain2 = swap.cast()?;
        unsafe { swap.SetMaximumFrameLatency(1)? };
        let ready = unsafe { swap.GetFrameLatencyWaitableObject() };
        // It begins signalled, as if there had been one.
        Ok(Self { ready, ahead: Cell::new(1), room: Cell::default(), begun: Cell::default(), resized: Cell::default(), late: Cell::default() })
    }

    fn is_signalled(&self, wait: u32) -> bool {
        unsafe { WaitForSingleObjectEx(self.ready, wait, false) == WAIT_OBJECT_0 }
    }

    fn is_resizing(&self) -> bool {
        self.resized.get().is_some_and(|when| when.elapsed() < RESIZING)
    }

    /// Lets one more be on screen, if there are too many on their way.
    fn wait(&self) {
        while self.ahead.get() > 0 && self.is_signalled(0) {
            self.ahead.set(self.ahead.get() - 1);
        }
        if self.ahead.get() > self.room.get() && !self.is_resizing() {
            // When it does not come it never will: that frame was lost.
            self.ahead.set(if self.is_signalled(MOST) { self.ahead.get() - 1 } else { 0 });
        }
    }

    /// A frame is about to be drawn.
    pub fn begin(&self) {
        self.wait();
        let now = Instant::now();
        let before = self.begun.replace(Some(now)).map(|b| now - b);
        if let Some(gap) = before.filter(|gap| *gap < STEADY) {
            self.late.set(late_after(self.late.get(), gap, refresh()));
            if self.late.get() >= LATE {
                self.room.set(1);
            }
        }
    }

    /// The frame is on its way to the screen. In a movement it waits for it here, so that whoever draws the next one
    /// looks at the mouse after waiting, and not before.
    pub fn end(&self) {
        let (now, me) = (Instant::now(), self as *const Self as usize);
        self.ahead.set(self.ahead.get() + 1);
        let before = LAST.replace(Some((me, now)));
        if before.is_some_and(|(who, when)| who == me && now - when < STEADY) {
            self.wait();
        }
    }

    /// Without waiting: something else keeps the pace.
    pub fn skip(&self) {
        self.ahead.set(self.ahead.get() + 1);
    }

    /// The surface has another size.
    pub fn resize(&self) {
        self.resized.set(Some(Instant::now()));
        self.begun.set(None);
    }

    /// Whether it has seen that this computer needs to draw a frame ahead.
    pub fn is_ahead(&self) -> bool {
        self.room.get() > 0
    }
}

impl Drop for Pace {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.ready) };
    }
}

/// How many frames have come late, after one that came `gap` after the one before.
fn late_after(late: u32, gap: Duration, refresh: Duration) -> u32 {
    if gap > refresh.mul_f32(1.5) { late + 1 } else { late.saturating_sub(1) }
}

/// The time of a frame of the screen.
fn refresh() -> Duration {
    thread_local!(static KNOWN: Cell<Option<(Instant, Duration)>> = const { Cell::new(None) });
    if let Some((_, known)) = KNOWN.get().filter(|(when, _)| when.elapsed() < Duration::from_secs(5)) {
        return known;
    }
    let mut info = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    let mut second = 0;
    let read = unsafe { DwmGetCompositionTimingInfo(Default::default(), &mut info).is_ok() && QueryPerformanceFrequency(&mut second).is_ok() };
    let found = if read && second > 0 { Duration::from_secs_f64(info.qpcRefreshPeriod as f64 / second as f64) } else { Duration::ZERO };
    let found = if (2..60).contains(&found.as_millis()) { found } else { Duration::from_millis(17) };
    KNOWN.set(Some((Instant::now(), found)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_computer_that_is_always_late_draws_ahead() {
        let (frame, twice) = (Duration::from_micros(16_667), Duration::from_micros(33_333));
        let after = |gaps: &[Duration]| gaps.iter().fold(0, |late, gap| late_after(late, *gap, frame));
        assert!(after(&[twice; 12]) >= LATE);
        // One now and then is nothing.
        let sometimes: Vec<Duration> = (0..200).map(|i| if i % 5 == 0 { twice } else { frame }).collect();
        assert!(after(&sometimes) < 3);
        assert_eq!(after(&[frame; 50]), 0);
        // A faster screen has less time.
        assert_eq!(late_after(0, frame, Duration::from_micros(6_944)), 1);
    }

    #[test]
    fn the_time_of_a_frame_makes_sense() {
        assert!((2..60).contains(&refresh().as_millis()));
    }
}
