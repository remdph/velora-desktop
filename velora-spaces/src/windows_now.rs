//! The windows on screen as they are now, and how to move them out of it and back.

use crate::model::{Id, Rect4};
use velora_core::backdrop::{bounds, monitors};
use velora_core::ipc;
use velora_core::tasks::{self, app_windows, is_minimized};
use velora_core::win::{HIGH_INTEGRITY, class_name, integrity, is_out_of_reach, overlap, visible_frame, window_pid};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

pub fn id(hwnd: HWND) -> Id {
    hwnd.0 as Id
}

pub fn hwnd(id: Id) -> HWND {
    HWND(id as *mut _)
}

pub fn root(hwnd: HWND) -> HWND {
    unsafe { GetAncestor(hwnd, GA_ROOTOWNER) }
}

pub fn rect_of(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    r
}

pub fn pack(r: &RECT) -> Rect4 {
    [r.left, r.top, r.right, r.bottom]
}

pub fn unpack(r: &Rect4) -> RECT {
    RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] }
}

/// Whether a program is moving a window because the user drags it.
fn is_dragged(hwnd: HWND) -> bool {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
    unsafe { GetGUIThreadInfo(thread, &mut info) }.is_ok() && info.flags.contains(GUI_INMOVESIZE) && info.hwndMoveSize == hwnd
}

/// Makes the program of a window stop moving it, as if the user had let it go with the mouse at `p`. If it was only
/// cancelled, Windows would undo everything, and one that was maximized would be so again.
pub fn stop_dragging(hwnd: HWND, p: POINT) {
    if !is_dragged(hwnd) {
        return;
    }
    // While Windows moves a window it takes where the mouse is on the screen, and not in the window.
    let at = (p.y as i16 as u16 as isize) << 16 | p.x as i16 as u16 as isize;
    let _ = unsafe { PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), LPARAM(at)) };
    let deadline = Instant::now() + Duration::from_millis(120);
    while is_dragged(hwnd) {
        if Instant::now() > deadline {
            let mut answer = 0;
            unsafe { SendMessageTimeoutW(hwnd, WM_CANCELMODE, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 150, Some(&mut answer)) };
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Answers `WM_PAINT` for a window that shows its content in another way. Saying that it is valid is not enough for one that
/// is hidden and lets the mouse through: Windows asks again at once, for ever. That takes a whole processor, and timers
/// only come when nothing is left to paint.
pub fn has_painted(hwnd: HWND) {
    let mut paint = PAINTSTRUCT::default();
    unsafe {
        BeginPaint(hwnd, &mut paint);
        let _ = EndPaint(hwnd, &paint);
    }
}

/// Whether the button of the mouse is down, whoever listens to it.
pub fn is_pressed() -> bool {
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 }
}

/// Whether a window is one of [`applications`] by now. Many are not at first: they have no title yet, or Windows keeps them
/// hidden until their program has something to show.
pub fn is_application(hwnd: HWND) -> bool {
    tasks::is_app_window(hwnd)
}

/// Every application window, topmost first, with its process.
pub fn applications() -> Vec<(Id, u32)> {
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut all = app_windows();
    // To try it on a computer in use without touching what its user has open: only those with this in their title.
    #[cfg(debug_assertions)]
    if let Ok(only) = std::fs::read_to_string(velora_core::log::data_dir().join("only.txt")) {
        all.retain(|h| velora_core::win::window_text(*h).contains(only.trim()));
    }
    all.into_iter().map(|h| (id(h), window_pid(h))).collect()
}

/// Those that go with an application window, itself included, from the lowest to the highest: dialogs and
/// palettes do not follow the window they belong to.
pub fn parts_of(windows: &[(Id, u32)]) -> Vec<(HWND, Id)> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut all as isize)) };
    all.reverse();
    let belongs = |h: &HWND| {
        let own = id(*h);
        if windows.iter().any(|(w, _)| *w == own) {
            return Some(own);
        }
        let root = id(root(*h));
        let seen = || unsafe { IsWindowVisible(*h) }.as_bool() && !is_cloaked(*h) && !class_name(*h).starts_with("Velora.");
        (windows.iter().any(|(w, _)| *w == root) && seen()).then_some(root)
    };
    all.iter().filter_map(|h| Some((*h, belongs(h)?))).filter(|(h, _)| !is_minimized(*h)).collect()
}

/// Whether a window that is not of an application is one the user sees, such as a message.
///
/// Many programs keep invisible ones over the whole screen, like those that draw on top of games. A picture of them is
/// black, so only what has a title and is really painted counts.
fn is_message(style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, r: &RECT, screen: &RECT) -> bool {
    let hidden = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
    let fills = r.right - r.left >= screen.right - screen.left && r.bottom - r.top >= screen.bottom - screen.top;
    style.contains(WS_CAPTION) && (ex & hidden).0 == 0 && !fills
}

/// What else is on screen, from the lowest to the highest: windows that are not of an application, such as the
/// messages of a program without any other window. They stay where they are in every space.
pub fn loose(parts: &[(HWND, Id)]) -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut all as isize)) };
    all.reverse();
    let (screen, desktop) = (bounds(&monitors()), unsafe { GetShellWindow() });
    all.retain(|h| {
        let on_screen = || overlap(&rect_of(*h), &screen) && !is_minimized(*h) && !is_cloaked(*h);
        let is_ours = || matches!(class_name(*h).as_str(), c if c.starts_with("Velora.") || c == "Progman" || c == "WorkerW");
        let looks = || unsafe {
            let (style, ex) = (GetWindowLongPtrW(*h, GWL_STYLE) as u32, GetWindowLongPtrW(*h, GWL_EXSTYLE) as u32);
            is_message(WINDOW_STYLE(style), WINDOW_EX_STYLE(ex), &rect_of(*h), &screen)
        };
        unsafe { IsWindowVisible(*h) }.as_bool() && looks() && *h != desktop && !parts.iter().any(|(p, _)| p == h) && on_screen() && !is_ours()
    });
    all
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) };
    cloaked != 0
}

/// Whether the keyboard layer, which may be allowed to touch any window, can do it for this program.
fn someone_reaches_everything() -> bool {
    ipc::find(ipc::KEYS_CLASS).is_some_and(|k| integrity(window_pid(k)) >= HIGH_INTEGRITY)
}

/// Whether a window can be moved. If not, it is seen in every space.
pub fn is_movable(hwnd: HWND) -> bool {
    !is_out_of_reach(hwnd) || someone_reaches_everything()
}

/// Moves a window without changing anything else about it, and without waiting for its program.
pub fn move_to(hwnd: HWND, x: i32, y: i32) {
    if is_out_of_reach(hwnd) {
        let at = (y as i16 as u16 as isize) << 16 | (x as i16 as u16 as isize);
        ipc::post(ipc::KEYS_CLASS, ipc::keys_move_message(), WPARAM(hwnd.0 as usize), LPARAM(at));
        return;
    }
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
    let _ = unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, flags) };
}

/// Gives a window another place and size. If it does not `wait`, its program takes them when it can.
///
/// Chrome, Edge and all those made with the same engine do not let a maximized window have any size but that of the whole
/// screen: they put it back when Windows tells them that it is about to change. So they are only told once it has.
pub fn resize_to(hwnd: HWND, r: &RECT, wait: bool) {
    let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if !wait {
        flags |= SWP_ASYNCWINDOWPOS;
    }
    if unsafe { IsZoomed(hwnd) }.as_bool() {
        flags |= SWP_NOSENDCHANGING;
    }
    let _ = unsafe { SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, flags) };
}

/// Puts a window over the others without giving it the keyboard. One that does not answer stays where it is.
pub fn raise(hwnd: HWND) {
    if !unsafe { IsHungAppWindow(hwnd) }.as_bool() {
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

/// What is seen of a window when it is at `place`, wherever it is now.
pub fn seen_at(hwnd: HWND, place: &RECT) -> RECT {
    let (now, frame) = (rect_of(hwnd), visible_frame(hwnd).unwrap_or(*place));
    RECT {
        left: place.left + frame.left - now.left,
        top: place.top + frame.top - now.top,
        right: place.right + frame.right - now.right,
        bottom: place.bottom + frame.bottom - now.bottom,
    }
}

/// Puts a window back where it goes, whether it is seen or minimized.
pub fn bring_home(hwnd: HWND, home: &RECT) {
    if !is_minimized(hwnd) {
        return move_to(hwnd, home.left, home.top);
    }
    // It was minimized while it was away: only the place it will come back to is wrong.
    unsafe {
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if GetWindowPlacement(hwnd, &mut placement).is_ok() {
            // Those coordinates begin at the work area of the first monitor.
            let mut work = RECT::default();
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut work).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            let r = &mut placement.rcNormalPosition;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            *r = RECT { left: home.left - work.left, top: home.top - work.top, right: home.left - work.left + w, bottom: home.top - work.top + h };
            placement.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            let _ = SetWindowPlacement(hwnd, &placement);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_sees_is_not_drawn() {
        let screen = RECT { left: 0, top: 0, right: 3840, bottom: 2160 };
        let small = RECT { left: 100, top: 100, right: 900, bottom: 500 };
        let plain = WINDOW_EX_STYLE(0);
        assert!(is_message(WS_POPUP | WS_CAPTION | WS_SYSMENU, plain, &small, &screen));
        // The layer of NVIDIA: transparent, over the whole screen and without a title.
        assert!(!is_message(WS_POPUP, WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, &screen, &screen));
        for ex in [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_TOOLWINDOW, WS_EX_NOACTIVATE] {
            assert!(!is_message(WS_CAPTION, ex, &small, &screen), "{ex:?}");
        }
        assert!(!is_message(WS_CAPTION, plain, &screen, &screen) && !is_message(WS_POPUP, plain, &small, &screen));
    }

    /// Whatever is open in this computer.
    #[test]
    fn nothing_covers_the_screen_here() {
        let screen = bounds(&monitors());
        for h in loose(&parts_of(&applications())) {
            let r = rect_of(h);
            println!("{} {r:?}", class_name(h));
            assert!(r.right - r.left < screen.right - screen.left || r.bottom - r.top < screen.bottom - screen.top);
        }
    }
}
