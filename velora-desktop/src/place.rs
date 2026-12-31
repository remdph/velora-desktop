//! Keeps windows where the user can reach them.

use velora_core::backdrop::Monitor;
use velora_core::tasks::{app_windows, is_minimized};
use velora_core::win::{fullscreen, is_maximized, maximized_in, visible_frame};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

/// How far down a window has to go for its title to leave the bar.
fn below(frame: &RECT, whole: &RECT, work: &RECT) -> i32 {
    let middle = (frame.left + frame.right) / 2;
    let here = (whole.left..whole.right).contains(&middle) && frame.bottom > work.top && frame.top < work.top;
    // One that comes from the monitor above does not have its title here.
    if here && frame.top > whole.top - (work.top - whole.top) { work.top - frame.top } else { 0 }
}

/// Takes the title of a window out from under the bar. Programs that remember their place, or are already open when
/// Velora takes over, put it at the very top, where it could neither be seen nor pressed.
pub fn uncover(hwnd: HWND, monitors: &[Monitor], work_area: impl Fn(&Monitor) -> RECT) {
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
        if !style.contains(WS_CAPTION) || IsZoomed(hwnd).as_bool() || is_minimized(hwnd) || fullscreen(hwnd).is_some() {
            return;
        }
        let Some(frame) = visible_frame(hwnd) else { return };
        let down = monitors.iter().map(|m| below(&frame, &m.rect, &work_area(m))).max().unwrap_or(0);
        let mut r = RECT::default();
        if down > 0 && GetWindowRect(hwnd, &mut r).is_ok() {
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            let _ = SetWindowPos(hwnd, None, r.left, r.top + down, 0, 0, flags);
        }
    }
}

/// Gives maximized windows the part of the screen there is for them now. Windows 11 does it when that part changes, but on
/// Windows 10 they stay as they were: under the bar, or with a gap below.
pub fn fit_all(monitors: &[Monitor], work_area: impl Fn(&Monitor) -> RECT) {
    for hwnd in app_windows().into_iter().filter(|h| is_maximized(*h) && !is_minimized(*h)) {
        let mut r = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() {
            continue;
        }
        let middle = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let holds = |m: &&Monitor| (m.rect.left..m.rect.right).contains(&middle.0) && (m.rect.top..m.rect.bottom).contains(&middle.1);
        // Those that are out of the screen are of Velora Spaces, which does the same when it brings them.
        let Some(monitor) = monitors.iter().find(holds) else { continue };
        let to = maximized_in(&r, &monitor.rect, &work_area(monitor));
        if to != r {
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            let _ = unsafe { SetWindowPos(hwnd, None, to.left, to.top, to.right - to.left, to.bottom - to.top, flags) };
        }
    }
}

pub fn uncover_all(monitors: &[Monitor], work_area: impl Fn(&Monitor) -> RECT) {
    for hwnd in app_windows() {
        uncover(hwnd, monitors, &work_area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_maximized_window_takes_what_there_is_for_it() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let (whole, work) = (r(0, 0, 1920, 1080), r(0, 32, 1920, 1080));
        // The taskbar of Explorer was below, or nothing was reserved.
        for before in [r(-8, -8, 1928, 1048), r(-8, -8, 1928, 1088), r(-8, 24, 1928, 1088)] {
            assert_eq!(maximized_in(&before, &whole, &work), r(-8, 24, 1928, 1088));
        }
        // Without borders of its own, and one that has given room to the sets of stage mode.
        assert_eq!(maximized_in(&r(0, 0, 1920, 1040), &whole, &work), r(0, 32, 1920, 1080));
        assert_eq!(maximized_in(&r(184, 24, 1928, 1088), &whole, &work), r(184, 24, 1928, 1088));
    }

    #[test]
    fn only_titles_under_the_bar_move() {
        let (whole, work) = (RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, RECT { left: 0, top: 48, right: 1920, bottom: 980 });
        let at = |left, top| RECT { left, top, right: left + 400, bottom: top + 300 };
        assert_eq!(below(&at(100, 0), &whole, &work), 48);
        assert_eq!(below(&at(100, 40), &whole, &work), 8);
        assert_eq!(below(&at(100, 48), &whole, &work), 0);
        assert_eq!(below(&at(100, 500), &whole, &work), 0);
        // On another monitor, beside this one or above it.
        assert_eq!(below(&at(2000, 0), &whole, &work), 0);
        assert_eq!(below(&at(100, -200), &whole, &work), 0);
    }
}
