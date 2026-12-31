//! Notification area host.
//!
//! `Shell_NotifyIcon` sends its requests to a window of class `Shell_TrayWnd`. While Explorer is gone
//! Velora owns that window, so applications keep their status icons.

use crate::popup::{Popups, Spot};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::gfx::{self, Bitmap, Gfx, Pixels};
use velora_core::win::{create_window, file_description, from_wide, height, lparam_from, process_path, register_class, width, window_pid};
use velora_core::theme::BarIcons;
use velora_core::{log, notices, process, tint};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Shell::{
    ABE_TOP, ABM_GETTASKBARPOS, SHLockShared, SHUnlockShared,
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT,
    NIS_HIDDEN, NOTIFY_ICON_DATA_FLAGS, NOTIFY_ICON_MESSAGE,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, Result, w};

const SIGNATURE: u32 = 0x3475_3423;
/// `COPYDATASTRUCT::dwData` values used by shell32.
const REQUEST_BAR: usize = 0;
const REQUEST_ICON: usize = 1;
const REQUEST_ICON_RECT: usize = 3;

/// `NOTIFYICONDATAW` as shell32 marshals it: handles are always 32 bits wide.
#[repr(C)]
#[derive(Clone, Copy)]
struct IconData {
    size: u32,
    hwnd: u32,
    id: u32,
    flags: u32,
    callback: u32,
    icon: u32,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: GUID,
    balloon_icon: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct IconRequest {
    signature: u32,
    message: u32,
    data: IconData,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RectRequest {
    signature: u32,
    /// 1 asks for the top-left corner, 2 for the size.
    message: u32,
    size: u32,
    _padding: u32,
    hwnd: u32,
    id: u32,
    guid: GUID,
}

/// `APPBARDATA` as shell32 marshals it.
#[repr(C)]
#[derive(Clone, Copy)]
struct BarData {
    size: u32,
    hwnd: u32,
    callback: u32,
    edge: u32,
    rect: RECT,
    extra: i64,
}

/// `SHAppBarMessage`: where the taskbar is, and what programs with a bar of their own ask for.
#[repr(C)]
#[derive(Clone, Copy)]
struct BarRequest {
    data: BarData,
    message: u32,
    _padding: u32,
    /// Where the answer goes, in memory of that process.
    answer: u64,
    process: u32,
    _padding2: u32,
}

/// Something a program told through its icon, which Explorer would show in a balloon.
pub struct Balloon {
    pub key: u64,
    pub app: String,
    pub title: String,
    pub text: String,
    pub time: i64,
    pub picture: Option<Pixels>,
    hwnd: HWND,
    id: u32,
}

/// Balloons that are kept.
const BALLOONS: usize = 30;

pub struct TrayIcon {
    hwnd: HWND,
    id: u32,
    guid: Option<GUID>,
    callback: u32,
    version: u32,
    pub hidden: bool,
    pub tip: String,
    pixels: Option<Pixels>,
    bitmap: Option<Bitmap>,
    /// On screen, filled in by the bar that draws the icon.
    pub rect: RECT,
}

impl TrayIcon {
    pub fn bitmap(&mut self, gfx: &Gfx, style: &BarIcons) -> Option<Bitmap> {
        if self.bitmap.is_none() {
            self.bitmap = self.pixels.as_ref().and_then(|p| gfx.bitmap(&tint::unify(p, style)).ok());
        }
        self.bitmap.clone()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Click {
    Left,
    LeftDouble,
    Right,
    Middle,
}

pub struct Tray {
    hwnd: HWND,
    pub icons: RefCell<Vec<TrayIcon>>,
    /// The last one at the end.
    pub balloons: RefCell<Vec<Balloon>>,
    /// With the key of a balloon that has just arrived, if it is that.
    on_change: Box<dyn Fn(Option<u64>)>,
    closing: Cell<bool>,
    /// The bar with the icons, as if it was the taskbar.
    bar: Cell<RECT>,
    notify: HWND,
    pub popups: Popups,
}

impl Tray {
    pub fn new(on_change: impl Fn(Option<u64>) + 'static) -> Result<Rc<Self>> {
        const TRAY: windows::core::PCWSTR = w!("Shell_TrayWnd");
        const NOTIFY: windows::core::PCWSTR = w!("TrayNotifyWnd");
        register_class(TRAY, WNDCLASS_STYLES(0), Some(wndproc));
        register_class(NOTIFY, WNDCLASS_STYLES(0), Some(default_proc));
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = create_window(TRAY, "", ex, WS_POPUP, RECT::default(), None)?;
        // Some programs look for the child window before adding an icon.
        let notify = create_window(NOTIFY, "", WINDOW_EX_STYLE(0), WS_CHILD, RECT::default(), Some(hwnd))?;
        let tray = Rc::new(Self {
            hwnd,
            icons: RefCell::default(),
            balloons: RefCell::default(),
            on_change: Box::new(on_change),
            closing: Cell::new(false),
            bar: Cell::default(),
            notify,
            popups: Popups::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&tray) as isize);
            // Sandboxed and lower-integrity programs also have icons.
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
        }
        Ok(tray)
    }

    /// Asks every running program to add its icon again.
    pub fn announce(&self) {
        unsafe {
            let created = RegisterWindowMessageW(w!("TaskbarCreated"));
            let _ = SendNotifyMessageW(HWND_BROADCAST, created, WPARAM(0), LPARAM(0));
        }
    }

    /// Where the bar is, and its part with the icons. Programs look for the taskbar to know where to open something.
    pub fn stay_at(&self, bar: RECT, icons: RECT) {
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        unsafe {
            if self.bar.replace(bar) != bar {
                let _ = SetWindowPos(self.hwnd, None, bar.left, bar.top, width(&bar), height(&bar), flags);
            }
            let _ = SetWindowPos(self.notify, None, icons.left - bar.left, 0, width(&icons), height(&bar), flags);
        }
    }

    pub fn close(&self) {
        self.popups.stop();
        self.closing.set(true);
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }

    /// Drops icons whose program ended without removing them.
    pub fn remove_dead(&self) {
        let before = self.icons.borrow().len();
        self.icons.borrow_mut().retain(|i| unsafe { IsWindow(Some(i.hwnd)) }.as_bool());
        if self.icons.borrow().len() != before {
            (self.on_change)(None);
        }
    }

    pub fn forget_bitmaps(&self) {
        self.icons.borrow_mut().iter_mut().for_each(|i| i.bitmap = None);
    }

    fn handle(&self, request: &IconRequest) -> bool {
        let data = &request.data;
        let flags = NOTIFY_ICON_DATA_FLAGS(data.flags);
        let has_guid = flags.contains(windows::Win32::UI::Shell::NIF_GUID);
        let guid = has_guid.then_some(data.guid);
        let hwnd = HWND(data.hwnd as i32 as isize as *mut _);
        let mut icons = self.icons.borrow_mut();
        let found = icons.iter().position(|i| match guid {
            Some(_) => i.guid == guid,
            None => i.hwnd == hwnd && i.id == data.id,
        });
        let message = NOTIFY_ICON_MESSAGE(request.message);
        let index = match (message, found) {
            (NIM_ADD, None) => {
                icons.push(TrayIcon {
                    hwnd,
                    id: data.id,
                    guid,
                    callback: 0,
                    version: 0,
                    hidden: false,
                    tip: String::new(),
                    pixels: None,
                    bitmap: None,
                    rect: RECT::default(),
                });
                icons.len() - 1
            }
            // Adding twice fails, and programs rely on that to switch to NIM_MODIFY.
            (NIM_ADD, Some(_)) => return false,
            (NIM_MODIFY, Some(index)) => index,
            (NIM_DELETE, Some(index)) => {
                icons.remove(index);
                drop(icons);
                (self.on_change)(None);
                return true;
            }
            (NIM_SETVERSION, Some(index)) => {
                icons[index].version = data.version;
                return true;
            }
            (_, found) => return found.is_some(),
        };
        let icon = &mut icons[index];
        icon.hwnd = hwnd;
        icon.id = data.id;
        if flags.contains(NIF_MESSAGE) {
            icon.callback = data.callback;
        }
        if flags.contains(NIF_TIP) {
            icon.tip = from_wide(&data.tip);
        }
        if flags.contains(NIF_STATE) && data.state_mask & NIS_HIDDEN.0 != 0 {
            icon.hidden = data.state & NIS_HIDDEN.0 != 0;
        }
        if flags.contains(NIF_ICON) {
            // Copied right away: the sender may destroy its icon as soon as this returns.
            let handle = HICON(data.icon as i32 as isize as *mut _);
            icon.pixels = gfx::wic_factory().and_then(|wic| gfx::pixels_from_icon(&wic, handle)).ok();
            icon.bitmap = None;
        }
        let mut fresh = None;
        if flags.contains(NIF_INFO) {
            // Without text, it takes the balloon out.
            let text = from_wide(&data.info);
            if !text.is_empty() {
                fresh = Some(self.told(icon, from_wide(&data.info_title), text));
            }
        }
        drop(icons);
        (self.on_change)(fresh);
        true
    }

    fn told(&self, icon: &TrayIcon, title: String, text: String) -> u64 {
        let program = process_path(window_pid(icon.hwnd));
        let name = program.as_ref().and_then(|p| file_description(p).or_else(|| Some(p.file_stem()?.to_string_lossy().into_owned())));
        let mut balloons = self.balloons.borrow_mut();
        let key = balloons.last().map_or(1, |b| b.key + 1);
        balloons.push(Balloon {
            key,
            app: name.unwrap_or_else(|| icon.tip.clone()),
            title,
            text,
            time: notices::now(),
            picture: icon.pixels.clone(),
            hwnd: icon.hwnd,
            id: icon.id,
        });
        let extra = balloons.len().saturating_sub(BALLOONS);
        balloons.drain(..extra);
        key
    }

    /// Tells the program that the user has chosen its balloon.
    pub fn balloon_clicked(&self, key: u64) {
        const CLICKED: u32 = NIN_BALLOONUSERCLICK;
        let balloons = self.balloons.borrow();
        let Some(balloon) = balloons.iter().find(|b| b.key == key) else { return };
        let icons = self.icons.borrow();
        let Some(icon) = icons.iter().find(|i| i.hwnd == balloon.hwnd && i.id == balloon.id) else { return };
        let _ = unsafe { AllowSetForegroundWindow(window_pid(icon.hwnd)) };
        let (w, l) = if icon.version >= 4 {
            (WPARAM(0), lparam_from(CLICKED as i32, icon.id as i32))
        } else {
            (WPARAM(icon.id as usize), LPARAM(CLICKED as isize))
        };
        let _ = unsafe { SendNotifyMessageW(icon.hwnd, icon.callback, w, l) };
    }

    fn rect_of(&self, request: &RectRequest) -> LRESULT {
        let hwnd = HWND(request.hwnd as i32 as isize as *mut _);
        let icons = self.icons.borrow();
        let by_guid = request.guid != GUID::zeroed();
        let icon = icons.iter().find(|i| match by_guid {
            true => i.guid == Some(request.guid),
            false => i.hwnd == hwnd && i.id == request.id,
        });
        match (icon, request.message) {
            (Some(i), 1) => LRESULT(lparam_from(i.rect.left, i.rect.top).0),
            (Some(i), 2) => LRESULT(lparam_from(width(&i.rect), height(&i.rect)).0),
            _ => LRESULT(0),
        }
    }

    fn answer(&self, request: &BarRequest) -> LRESULT {
        if request.message != ABM_GETTASKBARPOS || width(&self.bar.get()) == 0 {
            return LRESULT(0);
        }
        unsafe {
            let shared = SHLockShared(HANDLE(request.answer as usize as *mut _), request.process) as *mut BarData;
            if shared.is_null() {
                return LRESULT(0);
            }
            (*shared).edge = ABE_TOP;
            (*shared).rect = self.bar.get();
            let _ = SHUnlockShared(shared.cast());
        }
        LRESULT(1)
    }

    /// Forwards a click to the program that owns the icon. What it opens goes below that spot.
    pub fn click(&self, index: usize, click: Click, spot: Spot) {
        let icons = self.icons.borrow();
        let Some(icon) = icons.get(index) else { return };
        if matches!(click, Click::Left | Click::LeftDouble)
            && let Some(page) = own_page(icon.hwnd)
        {
            // The second click of a double one has nothing else to do.
            if matches!(click, Click::Left) {
                process::open_velora_settings(page);
            }
            return;
        }
        // Lets the program open a menu or window in front of the current one.
        let _ = unsafe { AllowSetForegroundWindow(window_pid(icon.hwnd)) };
        self.popups.expect(icon.hwnd, spot);
        // For those that open it where they are told.
        let at = POINT { x: spot.icon.left, y: spot.area.top };
        let events: &[u32] = match click {
            Click::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
            Click::LeftDouble => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
            Click::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
            Click::Middle => &[WM_MBUTTONDOWN, WM_MBUTTONUP],
        };
        for &event in events {
            // These two only exist since version 3 of the protocol.
            if matches!(event, NIN_SELECT | WM_CONTEXTMENU) && icon.version < 3 {
                continue;
            }
            let (w, l) = if icon.version >= 4 {
                (WPARAM(lparam_from(at.x, at.y).0 as u32 as usize), lparam_from(event as i32, icon.id as i32))
            } else {
                (WPARAM(icon.id as usize), LPARAM(event as isize))
            };
            let _ = unsafe { SendNotifyMessageW(icon.hwnd, icon.callback, w, l) };
        }
    }
}

/// Icons of Windows that open its Settings application, which needs Explorer, and the page of Velora with the same.
fn own_page(owner: HWND) -> Option<&'static str> {
    let program = process_path(window_pid(owner))?.file_name()?.to_string_lossy().to_lowercase();
    match program.as_str() {
        "musnotifyicon.exe" | "musnotificationux.exe" | "musnotification.exe" => Some("updates"),
        "securityhealthsystray.exe" => Some("security"),
        _ => None,
    }
}

unsafe extern "system" fn default_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Reads a request that must be at least `size_of::<T>()` bytes long.
unsafe fn read<T: Copy>(copy: &COPYDATASTRUCT) -> Option<T> {
    (copy.cbData as usize >= size_of::<T>() && !copy.lpData.is_null())
        .then(|| unsafe { (copy.lpData as *const T).read_unaligned() })
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if velora_core::win::is_for_an_installer(msg, l) {
            return LRESULT(0);
        }
        let tray = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Tray;
        if msg == WM_COPYDATA && !tray.is_null() && !(*tray).closing.get() {
            let copy = &*(l.0 as *const COPYDATASTRUCT);
            match copy.dwData {
                REQUEST_BAR => {
                    if let Some(request) = read::<BarRequest>(copy).filter(|r| r.data.size as usize == size_of::<BarData>()) {
                        return (*tray).answer(&request);
                    }
                }
                REQUEST_ICON => {
                    let Some(request) = read::<IconRequest>(copy).filter(|r| r.signature == SIGNATURE) else {
                        log!("tray: unexpected request of {} bytes", copy.cbData);
                        return LRESULT(0);
                    };
                    return LRESULT((*tray).handle(&request) as isize);
                }
                REQUEST_ICON_RECT => {
                    if let Some(request) = read::<RectRequest>(copy).filter(|r| r.signature == SIGNATURE) {
                        return (*tray).rect_of(&request);
                    }
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
