//! Living together with Windows' own File Explorer while Velora Files is the default.
//!
//! Opening a subfolder inside a File Explorer window asks Windows to "open a folder", which now means Velora
//! Files. The user expects that window to go there instead, so it is told to.

use velora_core::shell::Pidl;
use velora_core::win::class_name;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, IServiceProvider};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, SBSP_ABSOLUTE, SBSP_SAMEBROWSER,
    SID_STopLevelBrowser, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetForegroundWindow, IsWindowVisible};
use windows::core::{Interface, Result};

/// Sends the File Explorer window in front to `folder`, if that is where the request came from. Returns
/// whether it did.
pub fn navigate_in_place(folder: &Pidl) -> bool {
    let front = unsafe { GetForegroundWindow() };
    if class_name(front) != "CabinetWClass" {
        return false;
    }
    let Some(parent) = folder.parent() else { return false };
    let find = || -> Result<bool> {
        unsafe {
            let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
            for i in 0..windows.Count()? {
                let Ok(window) = windows.Item(&VARIANT::from(i)) else { continue };
                if let Ok(browser) = showing(&window.cast()?, front, &parent) {
                    browser.BrowseObject(folder.as_ptr(), SBSP_SAMEBROWSER | SBSP_ABSOLUTE)?;
                    return Ok(true);
                }
            }
            Ok(false)
        }
    };
    find().inspect_err(|e| velora_core::log!("explorer window: {e}")).unwrap_or(false)
}

/// The browser of a File Explorer window or tab, if it is the visible one in `front` and shows `folder`.
unsafe fn showing(window: &IServiceProvider, front: HWND, folder: &Pidl) -> Result<IShellBrowser> {
    unsafe {
        let browser: IShellBrowser = window.QueryService(&SID_STopLevelBrowser)?;
        let tab = browser.GetWindow()?;
        let view: IFolderView = browser.QueryActiveShellView()?.cast()?;
        let shown: IPersistFolder2 = view.GetFolder()?;
        let shown = Pidl::from_raw(shown.GetCurFolder()?);
        let here = GetAncestor(tab, GA_ROOT) == front && IsWindowVisible(tab).as_bool();
        // The same folder can be reached by different routes, so compare names, not ids.
        if here && shown.parsing_name().eq_ignore_ascii_case(&folder.parsing_name()) {
            return Ok(browser);
        }
        Err(windows::core::Error::empty())
    }
}
