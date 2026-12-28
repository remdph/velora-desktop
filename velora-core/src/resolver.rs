//! Which application a window or a shortcut belongs to, decided by the same part of Windows its own taskbar asks.
//!
//! Programs can say who they are in several ways: on the window, for the whole process, through the shortcut they
//! were opened with or the package they come in. This knows them all, whatever the program.

use crate::win::take_pwstr;
use std::cell::OnceCell;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};
use windows::core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, PWSTR, Result, interface};

/// Only the first calls are used. It has no public description.
#[interface("de25675a-72de-44b4-9373-05170450c140")]
unsafe trait IApplicationResolver: IUnknown {
    fn of_shortcut(&self, item: *mut std::ffi::c_void, id: *mut PWSTR) -> HRESULT;
    fn of_link(&self, link: *mut std::ffi::c_void, item: *mut std::ffi::c_void, id: *mut PWSTR) -> HRESULT;
    fn of_window(&self, window: HWND, id: *mut PWSTR, unpinnable: *mut BOOL, explicit: *mut BOOL, shortcut: *mut BOOL) -> HRESULT;
}

const RESOLVER: GUID = GUID::from_u128(0x660b90c8_73a9_4b58_8cae_355b7f55341b);

fn resolver() -> Option<IApplicationResolver> {
    thread_local!(static RESOLVED: OnceCell<Option<IApplicationResolver>> = const { OnceCell::new() });
    RESOLVED.with(|r| {
        r.get_or_init(|| {
            let made: Result<IApplicationResolver> = unsafe { CoCreateInstance(&RESOLVER, None, CLSCTX_INPROC_SERVER) };
            made.inspect_err(|e| crate::log!("application resolver: {e}")).ok()
        })
        .clone()
    })
}

fn text(id: PWSTR) -> Option<String> {
    (!id.is_null()).then(|| take_pwstr(id)).filter(|id| !id.is_empty())
}

/// Identifier of the application of a window.
pub fn of_window(hwnd: HWND) -> Option<String> {
    let mut id = PWSTR::null();
    let (mut a, mut b, mut c) = Default::default();
    unsafe { resolver()?.of_window(hwnd, &mut id, &mut a, &mut b, &mut c) }.ok().ok()?;
    text(id)
}

/// Identifier of what a shortcut, or a program, opens.
pub fn of_shortcut(path: &str) -> Option<String> {
    use windows::core::Interface;
    let mut id = PWSTR::null();
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        resolver()?.of_shortcut(item.as_raw(), &mut id).ok().ok()?;
    }
    text(id)
}
