//! What programs open from their icon in the status bar goes right below it.
//!
//! Most of them were only tried with the taskbar at the bottom. Their menus grow upwards from the mouse, go to the
//! corner where the taskbar would be, or to where it was before anybody told them. Whatever they do, the first window
//! they show after a click on their icon ends under it.

use crate::app;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use velora_core::win::{class_name, height, process_path, width, window_pid};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

/// How long after the click a window is still what the click was for. Some programs load it then.
const WAIT: Duration = Duration::from_millis(2500);
/// How many times it is put in its place. A program that insists wins.
const TRIES: u32 = 4;
const MENU: &str = "#32768";
/// They are on screen for something else.
const NEVER: [&str; 4] = ["SysShadow", "tooltips_class32", "MSCTFIME UI", "IME"];

/// Where a click was, and what was clicked.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub icon: RECT,
    /// The part of the monitor under the bar.
    pub area: RECT,
    pub scale: f32,
}

struct Opening {
    pid: u32,
    /// Its folder, when it is only of that program: some show their menu from another process.
    folder: Option<PathBuf>,
    spot: Spot,
    since: Instant,
    /// The window that it has opened, and how many times it has been moved.
    window: HWND,
    tries: u32,
}

#[derive(Default)]
pub struct Popups {
    opening: RefCell<Option<Opening>>,
    hooks: Cell<[HWINEVENTHOOK; 2]>,
}

/// Where a window goes to be right under its icon, or nothing if it already is. `margin` is what it may have around that
/// nobody sees.
fn under(r: &RECT, spot: &Spot, margin: i32) -> Option<(i32, i32)> {
    let far = |v: f32| (v * spot.scale) as i32;
    let (icon, area) = (&spot.icon, &spot.area);
    let across = r.right > icon.left - far(16.0) && r.left < icon.right + far(16.0) && r.left >= area.left - margin && r.right <= area.right + margin;
    let down = r.top >= area.top - margin && r.top <= area.top + far(48.0);
    if across && down {
        return None;
    }
    let edge = far(6.0);
    let x = icon.left.min(area.right - edge - width(r)).max(area.left + edge);
    let y = (area.top + far(4.0)).min(area.bottom - height(r)).max(area.top);
    Some((x, y))
}

/// Whether a window is one of those that come out of an icon, and not the main one of its program.
fn is_popup(hwnd: HWND, class: &str, r: &RECT, area: &RECT) -> bool {
    if class == MENU {
        return true;
    }
    let (style, ex) = unsafe { (GetWindowLongPtrW(hwnd, GWL_STYLE) as u32, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32) };
    let (style, ex) = (WINDOW_STYLE(style), WINDOW_EX_STYLE(ex));
    let bare = !style.contains(WS_CAPTION) && !style.contains(WS_THICKFRAME) && !style.contains(WS_CHILD);
    let light = (ex & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)).0 != 0;
    bare && light && width(r) >= 60 && height(r) >= 24 && width(r) * 2 <= width(area) && height(r) * 10 <= height(area) * 9
}

/// Windows does not tell capital letters from small ones.
fn plain(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

/// The folder of a program, unless it is one that many others share.
fn own_folder(program: &Path) -> Option<PathBuf> {
    let program = plain(program);
    let folder = program.parent()?;
    let windows = std::env::var_os("SystemRoot").map(|w| plain(Path::new(&w)))?;
    (!folder.starts_with(windows) && folder.components().count() > 3).then(|| folder.to_owned())
}

impl Popups {
    /// The user has clicked on the icon of a program.
    pub fn expect(&self, owner: HWND, spot: Spot) {
        self.stop();
        let pid = window_pid(owner);
        let folder = process_path(pid).and_then(|p| own_folder(&p));
        self.opening.replace(Some(Opening { pid, folder, spot, since: Instant::now(), window: HWND::default(), tries: 0 }));
        let how = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let hook = unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_event), 0, 0, how) };
        self.hooks.set([hook, HWINEVENTHOOK::default()]);
    }

    /// Whether it still waits for something.
    pub fn is_waiting(&self) -> bool {
        self.opening.borrow().as_ref().is_some_and(|o| o.since.elapsed() < WAIT)
    }

    pub fn stop(&self) {
        self.opening.take();
        for hook in self.hooks.take().into_iter().filter(|h| !h.is_invalid()) {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
    }

    fn on_event(&self, hwnd: HWND) {
        if !self.is_waiting() {
            return self.stop();
        }
        let mut opening = self.opening.borrow_mut();
        let Some(opening) = opening.as_mut() else { return };
        let first = opening.window.is_invalid();
        if !first && opening.window != hwnd || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return;
        }
        let mut r = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() {
            return;
        }
        let class = class_name(hwnd);
        if first {
            if NEVER.contains(&class.as_str()) || !is_popup(hwnd, &class, &r, &opening.spot.area) {
                return;
            }
            let pid = window_pid(hwnd);
            let family = || opening.folder.as_ref().zip(process_path(pid)).is_some_and(|(folder, program)| plain(&program).starts_with(folder));
            if pid != opening.pid && !family() {
                return;
            }
            opening.window = hwnd;
            // Some place it once it is on screen.
            let mut process = 0;
            let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
            let (event, how) = (EVENT_OBJECT_LOCATIONCHANGE, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            let [shown, _] = self.hooks.get();
            self.hooks.set([shown, unsafe { SetWinEventHook(event, event, None, Some(on_event), process, thread, how) }]);
        }
        let margin = if class == MENU { 0 } else { (14.0 * opening.spot.scale) as i32 };
        if opening.tries < TRIES
            && let Some((x, y)) = under(&r, &opening.spot, margin)
        {
            opening.tries += 1;
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
            let _ = unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, flags) };
        }
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && child == 0 && !hwnd.is_invalid()
        && let Some(tray) = app::app().tray()
    {
        tray.popups.on_event(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(left: i32) -> Spot {
        Spot { icon: RECT { left, top: 0, right: left + 40, bottom: 48 }, area: RECT { left: 0, top: 48, right: 3840, bottom: 2160 }, scale: 1.5 }
    }

    fn window(left: i32, top: i32, w: i32, h: i32) -> RECT {
        RECT { left, top, right: left + w, bottom: top + h }
    }

    #[test]
    fn a_menu_out_of_place_goes_under_its_icon() {
        let icon = spot(3000);
        // Grown from the mouse and over the bar, in the corner of the screen, and by the taskbar that there is not.
        for r in [window(3010, 20, 300, 400), window(0, 0, 300, 400), window(3500, 1700, 300, 400), window(2700, -380, 300, 400)] {
            assert_eq!(under(&r, &icon, 0), Some((3000, 54)), "{r:?}");
        }
        // By the edge there is no room for all of it.
        assert_eq!(under(&window(0, 0, 500, 400), &spot(3700), 0), Some((3840 - 9 - 500, 54)));
        // One that is taller than the screen begins at the top.
        assert_eq!(under(&window(0, 0, 300, 4000), &icon, 0), Some((3000, 48)));
    }

    #[test]
    fn one_that_is_already_under_it_is_left_alone() {
        let icon = spot(3000);
        for r in [window(3000, 48, 300, 400), window(2750, 60, 300, 400), window(3020, 100, 700, 900)] {
            assert_eq!(under(&r, &icon, 0), None, "{r:?}");
        }
        // The shadow that some draw around themselves may be over the bar.
        let shadowed = window(2900, 36, 400, 500);
        assert_eq!((under(&shadowed, &icon, 21), under(&shadowed, &icon, 0)), (None, Some((3000, 54))));
        // And once moved, it is in its place.
        let (x, y) = under(&window(0, 0, 300, 400), &icon, 0).unwrap();
        assert_eq!(under(&window(x, y, 300, 400), &icon, 0), None);
    }

    #[test]
    fn only_the_folder_of_a_program_makes_a_family() {
        let steam = own_folder(Path::new(r"C:\Program Files (x86)\Steam\steam.exe")).unwrap();
        assert!(plain(Path::new(r"c:\Program Files (x86)\steam\bin\cef\steamwebhelper.exe")).starts_with(&steam));
        assert_eq!(own_folder(Path::new(r"C:\Windows\System32\something.exe")), None);
        assert_eq!(own_folder(Path::new(r"C:\Tools\a.exe")), None);
        assert!(own_folder(Path::new(r"C:\Users\someone\AppData\Local\Discord\Discord.exe")).is_some());
    }
}
