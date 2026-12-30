//! Velora's icon in Explorer's notification area, plus a few shell services without a better home.

use velora_core::gfx::Pixels;
use velora_core::i18n::tr;
use velora_core::ipc::Command;
use velora_core::log;
use velora_core::menu::Menu;
use velora_core::win::cursor;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCSTR, PCWSTR, Result, w};

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

/// Adds the icon that switches back to Velora.
pub fn show(hwnd: HWND) {
    let mut icon = data(hwnd);
    icon.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    icon.uCallbackMessage = crate::app::MSG_SWITCHER;
    icon.hIcon = logo().unwrap_or_default();
    let tip = tr("Velora Desktop: click to switch back", "Velora Desktop: clic para volver");
    for (to, from) in icon.szTip.iter_mut().zip(tip.encode_utf16()) {
        *to = from;
    }
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &icon).as_bool() {
            log!("switcher icon was not added");
        }
        let _ = DestroyIcon(icon.hIcon);
    }
}

pub fn hide(hwnd: HWND) {
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data(hwnd)) };
}

pub fn on_event(hwnd: HWND, event: u32) {
    const BACK: u32 = 1;
    const QUIT: u32 = 2;
    match event {
        WM_LBUTTONUP => crate::app::request(Command::UseVelora),
        WM_RBUTTONUP => {
            let menu = Menu::new();
            menu.item(BACK, &velora_core::shortcuts::way_back(tr("Switch to Velora\tCtrl+Alt+Shift+V", "Cambiar a Velora\tCtrl+Alt+Mayús+V")))
                .separator()
                .item(QUIT, tr("Quit Velora", "Salir de Velora"));
            let at = cursor();
            match menu.popup(hwnd, at.x, at.y, TPM_BOTTOMALIGN) {
                BACK => crate::app::request(Command::UseVelora),
                QUIT => crate::app::request(Command::Quit),
                _ => {}
            }
        }
        _ => {}
    }
}

/// Four rounded tiles, the same mark as in the status bar.
fn logo() -> Result<HICON> {
    const SIZE: i32 = 32;
    let mut pixels = Pixels { width: SIZE as u32, height: SIZE as u32, data: vec![0; (SIZE * SIZE * 4) as usize] };
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (tx, ty) = ((x - 3) % 14, (y - 3) % 14);
            let inside = (3..29).contains(&x) && (3..29).contains(&y) && tx < 12 && ty < 12;
            let corner = (tx == 0 || tx == 11) && (ty == 0 || ty == 11);
            if inside && !corner {
                let at = ((y * SIZE + x) * 4) as usize;
                pixels.data[at..at + 4].copy_from_slice(&[0xFF, 0xC2, 0x4C, 0xFF]); // BGRA
            }
        }
    }
    unsafe {
        let color = CreateBitmap(SIZE, SIZE, 1, 32, Some(pixels.data.as_ptr().cast()));
        let mask = CreateBitmap(SIZE, SIZE, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

/// The Windows "Run" dialog, which normally belongs to Explorer.
pub fn run_dialog(owner: HWND) {
    const RUN_FILE_DLG: usize = 61;
    type RunFileDlg = unsafe extern "system" fn(HWND, HICON, PCWSTR, PCWSTR, PCWSTR, u32);
    unsafe {
        let Ok(shell32) = LoadLibraryExW(w!("shell32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        if let Some(run) = GetProcAddress(shell32, PCSTR(RUN_FILE_DLG as *const u8)) {
            let run: RunFileDlg = std::mem::transmute(run);
            let _ = SetForegroundWindow(owner);
            run(owner, HICON::default(), PCWSTR::null(), PCWSTR::null(), PCWSTR::null(), 0);
        }
    }
}
