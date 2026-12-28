//! Puts all the windows aside to see the desktop, and brings them back as they were.

use std::cell::RefCell;
use std::collections::HashMap;
use velora_core::backdrop::{bounds, monitors};
use velora_core::tasks::{app_windows, focus, is_minimized, take_foreground};
use velora_core::win::{overlap, visible_frame};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Default)]
pub struct Aside {
    /// Those put aside in each space, the one in front first.
    away: RefCell<HashMap<usize, Vec<isize>>>,
}

fn window(raw: isize) -> HWND {
    HWND(raw as *mut _)
}

/// The windows put aside now go before those that already were. One is not twice.
fn joined(open: Vec<isize>, before: Vec<isize>) -> Vec<isize> {
    let more: Vec<isize> = before.into_iter().filter(|w| !open.contains(w)).collect();
    open.into_iter().chain(more).collect()
}

impl Aside {
    /// `space` is the one on screen: those of the others are not seen, and stay as they are.
    pub fn toggle(&self, space: usize) {
        let screen = bounds(&monitors());
        let seen = |h: &HWND| !is_minimized(*h) && visible_frame(*h).is_some_and(|f| overlap(&f, &screen));
        let open: Vec<isize> = app_windows().into_iter().filter(seen).map(|h| h.0 as isize).collect();
        // Some may have been opened by the user, or closed, in the meantime.
        let still = |w: &isize| unsafe { IsWindow(Some(window(*w))) }.as_bool() && is_minimized(window(*w));
        let before: Vec<isize> = self.away.borrow_mut().remove(&space).unwrap_or_default().into_iter().filter(still).collect();
        if open.is_empty() {
            // From the back to the front, so that they end up as they were.
            for w in before.iter().rev() {
                let _ = unsafe { ShowWindowAsync(window(*w), SW_RESTORE) };
            }
            if let Some(front) = before.first() {
                focus(window(*front));
            }
            return;
        }
        for w in &open {
            let _ = unsafe { ShowWindowAsync(window(*w), SW_MINIMIZE) };
        }
        self.away.borrow_mut().insert(space, joined(open, before));
        take_foreground(unsafe { GetShellWindow() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_opened_meanwhile_goes_in_front() {
        assert_eq!(joined(vec![9], vec![1, 2, 3]), [9, 1, 2, 3]);
        assert_eq!(joined(vec![2, 9], vec![1, 2, 3]), [2, 9, 1, 3]);
        assert_eq!(joined(vec![1], Vec::new()), [1]);
    }
}
