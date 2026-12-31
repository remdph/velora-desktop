//! Small Win32 conveniences used by every component.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_ELEVATION, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenElevation, TokenIntegrityLevel,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcessToken, 
    GetCurrentProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    TerminateProcess,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetClassNameW, GetCursorPos, GetMessageW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IDC_ARROW, LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassExW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_PAINT, WM_QUERYENDSESSION, WM_QUIT, WM_TIMER, WNDCLASSEXW, WNDCLASS_STYLES, WNDPROC,
};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

/// Whether a program runs as administrator.
fn is_raised(pid: u32) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map(Handle) else { return false };
        let mut token = HANDLE::default();
        if OpenProcessToken(process.0, TOKEN_QUERY, &mut token).is_err() {
            // Only those with more rights hide it.
            return true;
        }
        let token = Handle(token);
        let (mut raised, mut size) = (TOKEN_ELEVATION::default(), 0);
        let room = size_of::<TOKEN_ELEVATION>() as u32;
        let known = GetTokenInformation(token.0, TokenElevation, Some((&raw mut raised).cast()), room, &mut size);
        known.is_ok() && raised.TokenIsElevated != 0
    }
}

pub fn is_administrator() -> bool {
    static RAISED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *RAISED.get_or_init(|| is_raised(std::process::id()))
}

/// The integrity Windows gives to programs of an administrator, which is what decides on keys and messages.
pub const HIGH_INTEGRITY: u32 = 0x3000;

/// The integrity of a program. Zero when it cannot be known.
pub fn integrity(pid: u32) -> u32 {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map(Handle) else { return 0 };
        let mut token = HANDLE::default();
        if OpenProcessToken(process.0, TOKEN_QUERY, &mut token).is_err() {
            return 0;
        }
        let token = Handle(token);
        // The label, followed by the identifier it points to. Aligned for the first.
        let (mut buffer, mut size) = ([0u64; 16], 0);
        let room = size_of_val(&buffer) as u32;
        if GetTokenInformation(token.0, TokenIntegrityLevel, Some(buffer.as_mut_ptr().cast()), room, &mut size).is_err() {
            return 0;
        }
        let sid = (*(buffer.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        *GetSidSubAuthority(sid, *GetSidSubAuthorityCount(sid) as u32 - 1)
    }
}

/// Whether this program reaches the windows of administrator, even if it is not one itself.
pub fn reaches_everything() -> bool {
    static REACHES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *REACHES.get_or_init(|| integrity(std::process::id()) >= HIGH_INTEGRITY)
}

/// Whether a window belongs to a program with more rights than this one. Windows hides its keys from this
/// program, and ignores those this program writes.
pub fn is_out_of_reach(hwnd: HWND) -> bool {
    !reaches_everything() && is_administrator_window(hwnd)
}

pub fn is_administrator_window(hwnd: HWND) -> bool {
    let pid = window_pid(hwnd);
    pid != 0 && is_raised(pid)
}

/// Number of the build of Windows. The first Windows 11 is 22000.
pub fn windows_build() -> u32 {
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        crate::reg::string(crate::reg::HKLM, key, "CurrentBuildNumber").and_then(|b| b.parse().ok()).unwrap_or(22000)
    })
}

/// Windows 10 has neither the corners, nor the materials, nor the fonts of Windows 11.
pub fn is_windows_11() -> bool {
    windows_build() >= 22000 && !pretends_windows_10()
}

/// To see on Windows 11 what is drawn on Windows 10: a file with this name in the folder of development builds.
pub fn pretends_windows_10() -> bool {
    static PRETENDS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(debug_assertions) && *PRETENDS.get_or_init(|| crate::log::data_dir().join("as-windows-10").exists())
}

pub fn from_wide(wide: &[u16]) -> String {
    let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

/// Takes ownership of a string allocated by COM.
pub fn take_pwstr(s: PWSTR) -> String {
    unsafe {
        let text = s.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(s.as_ptr().cast()));
        text
    }
}

pub fn point_from(lparam: LPARAM) -> POINT {
    POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 }
}

pub fn lparam_from(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16 as u32) << 16) | x as u16 as u32) as i32 as isize)
}

pub fn hiword(w: WPARAM) -> i16 {
    (w.0 >> 16) as i16
}

pub fn cursor() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

/// Whether a key is held, or stands for one that is: see `crate::shortcuts`.
pub fn key_down(vk: u16) -> bool {
    crate::shortcuts::is_held(vk).unwrap_or_else(|| unsafe { GetKeyState(vk as i32) < 0 })
}

pub fn width(r: &RECT) -> i32 {
    r.right - r.left
}

pub fn height(r: &RECT) -> i32 {
    r.bottom - r.top
}

pub fn window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

/// Whether it is maximized with its title and everything, which is not the same as filling the screen, even when it has all
/// of it: that is what it had if nothing was reserved when it was maximized.
pub fn is_maximized(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongPtrW, IsZoomed, WINDOW_STYLE, WS_CAPTION};
    WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32).contains(WS_CAPTION) && unsafe { IsZoomed(hwnd) }.as_bool()
}

/// Where a maximized window that is at `r` goes when the part of its monitor for windows is `work`. Their borders are out of
/// sight. One that has given room at its left stays where it is.
pub fn maximized_in(r: &RECT, whole: &RECT, work: &RECT) -> RECT {
    let border = whole.left - r.left;
    if !(0..=40).contains(&border) {
        return *r;
    }
    RECT { left: work.left - border, top: work.top - border, right: work.right + border, bottom: work.bottom + border }
}

/// The monitor a window covers completely, if any. A game without borders does, or a video.
pub fn fullscreen(hwnd: HWND) -> Option<RECT> {
    if is_maximized(hwnd) {
        return None;
    }
    unsafe {
        let mut r = RECT::default();
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetWindowRect(hwnd, &mut r).ok()?;
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            return None;
        }
        let m = info.rcMonitor;
        (r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom).then_some(m)
    }
}

/// What is seen of a window, without the invisible border around it that only serves to resize it.
pub fn visible_frame(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    let size = size_of::<RECT>() as u32;
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size)
            .or_else(|_| GetWindowRect(hwnd, &mut r))
            .ok()?;
    }
    Some(r)
}

pub fn overlap(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// One of the texts a program has about itself.
fn file_text(path: &Path, name: &str) -> Option<String> {
    unsafe {
        let file = HSTRING::from(path);
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr().cast()).ok()?;
        let mut value = std::ptr::null_mut();
        let mut len = 0;
        VerQueryValueW(data.as_ptr().cast(), w!(r"\VarFileInfo\Translation"), &mut value, &mut len)
            .as_bool()
            .then_some(())?;
        if len < 4 {
            return None;
        }
        let language = std::slice::from_raw_parts(value as *const u16, 2);
        let query = format!(r"\StringFileInfo\{:04x}{:04x}\{name}", language[0], language[1]);
        VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(query), &mut value, &mut len).as_bool().then_some(())?;
        let text = from_wide(std::slice::from_raw_parts(value as *const u16, len as usize));
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

/// The product name Windows shows in Task Manager.
pub fn file_description(path: &Path) -> Option<String> {
    file_text(path, "FileDescription")
}

pub fn file_version(path: &Path) -> Option<String> {
    file_text(path, "ProductVersion")
}

/// A kernel handle closed on drop.
pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub fn register_class(name: PCWSTR, style: WNDCLASS_STYLES, proc: WNDPROC) {
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style,
            lpfnWndProc: proc,
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: name,
            ..Default::default()
        };
        // Registering twice (after a shell switch) fails harmlessly.
        RegisterClassExW(&class);
    }
}

pub fn create_window(
    class: PCWSTR,
    title: &str,
    ex_style: WINDOW_EX_STYLE,
    style: WINDOW_STYLE,
    rect: RECT,
    parent: Option<HWND>,
) -> Result<HWND> {
    unsafe {
        CreateWindowExW(
            ex_style,
            class,
            &HSTRING::from(title),
            style,
            rect.left,
            rect.top,
            width(&rect),
            height(&rect),
            parent,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )
    }
}

/// A value that only the thread that created it may touch, for COM objects living in a single-threaded
/// apartment. COM delivers their calls on that thread; anything else is a bug and panics.
pub struct ThreadBound<T> {
    value: std::mem::ManuallyDrop<T>,
    thread: std::thread::ThreadId,
}

// SAFETY: every access, including dropping, checks that it happens on the owning thread.
unsafe impl<T> Send for ThreadBound<T> {}
unsafe impl<T> Sync for ThreadBound<T> {}

impl<T> ThreadBound<T> {
    pub fn new(value: T) -> Self {
        Self { value: std::mem::ManuallyDrop::new(value), thread: std::thread::current().id() }
    }

    fn check(&self) {
        assert_eq!(self.thread, std::thread::current().id(), "used outside its thread");
    }
}

impl<T> std::ops::Deref for ThreadBound<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.check();
        &self.value
    }
}

impl<T> Drop for ThreadBound<T> {
    fn drop(&mut self) {
        self.check();
        unsafe { std::mem::ManuallyDrop::drop(&mut self.value) };
    }
}

/// Ends the program here, after everything that had to be saved was.
///
/// What is left alive belongs to libraries that are taken down in an order nobody controls: graphics released
/// after Direct3D is already gone end in a crash that nobody sees, except whoever waits for the program.
pub fn end() -> ! {
    end_with(0)
}

pub fn end_with(code: u32) -> ! {
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::exit(code as i32)
}

/// The desktop ends with this code when it means to. Windows starts Explorer when a desktop ends with any other,
/// even if there is already another desktop.
pub const DESKTOP_LEFT: u32 = 1;

/// Whether a message asks the program to close so that an installer can replace files, rather than because
/// Windows is shutting down. A desktop has to refuse: the user would be left without one.
pub fn is_for_an_installer(msg: u32, l: LPARAM) -> bool {
    const ENDSESSION_CLOSEAPP: isize = 1;
    msg == WM_QUERYENDSESSION && l.0 & ENDSESSION_CLOSEAPP != 0
}

/// Runs the program until its window closes.
///
/// Windows only delivers timers when there is nothing to paint, and an animation always has something to
/// paint. They are served after every frame, or anything on a timer would wait for the animation to end.
///
/// The keys of the user get to the windows as those that the application knows.
pub fn run_message_loop() {
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == crate::ipc::config_message() {
                crate::shortcuts::follow();
            }
            let delivery = crate::shortcuts::deliver(&msg);
            if delivery.writes {
                let _ = TranslateMessage(&msg);
            }
            if let Some(msg) = delivery.message {
                DispatchMessageW(&msg);
                crate::shortcuts::delivered();
            }
            if msg.message == WM_PAINT {
                let mut timer = MSG::default();
                while PeekMessageW(&mut timer, None, WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                    // WM_QUIT ignores the filter, and has to end the loop outside.
                    if timer.message == WM_QUIT {
                        PostQuitMessage(timer.wParam.0 as i32);
                        break;
                    }
                    DispatchMessageW(&timer);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, DestroyWindow, SetTimer, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
    };
    use windows::core::w;

    /// Repaints without pause, like an animation, and gives up after two seconds.
    unsafe extern "system" fn busy(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> windows::Win32::Foundation::LRESULT {
        thread_local!(static START: Instant = Instant::now());
        unsafe {
            match msg {
                WM_PAINT => {
                    let _ = ValidateRect(Some(hwnd), None);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    if START.with(|s| s.elapsed()) > Duration::from_secs(2) {
                        PostQuitMessage(1);
                    }
                }
                WM_TIMER => PostQuitMessage(0),
                _ => return DefWindowProcW(hwnd, msg, w, l),
            }
            LRESULT(0)
        }
    }

    #[test]
    fn timers_fire_during_animations() {
        register_class(w!("VeloraLoopTest"), WNDCLASS_STYLES(0), Some(busy));
        let area = RECT { left: 0, top: 0, right: 2, bottom: 2 };
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = create_window(w!("VeloraLoopTest"), "", ex, WS_POPUP | WS_VISIBLE, area, None).unwrap();
        unsafe { SetTimer(Some(hwnd), 1, 30, None) };
        let start = Instant::now();
        run_message_loop();
        let _ = unsafe { DestroyWindow(hwnd) };
        assert!(start.elapsed() < Duration::from_millis(500), "the timer waited {:?}", start.elapsed());
    }
}
