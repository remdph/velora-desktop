//! MagicKey, el programa del que viene esta capa. Los dos a la vez cambiarían cada tecla dos veces.

use velora_core::reg::{self, HKCU};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
use windows::core::w;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn is_running() -> bool {
    unsafe { FindWindowW(w!("MagicKeyWnd"), None) }.is_ok_and(|h| !h.is_invalid())
}

/// Si se abre al iniciar sesión.
pub fn starts_with_windows() -> bool {
    reg::string(HKCU, RUN, "MagicKey").is_some()
}

/// Lo cierra y deja de abrirlo al iniciar sesión. El programa y su configuración se quedan donde están.
pub fn retire() {
    if let Ok(hwnd) = unsafe { FindWindowW(w!("MagicKeyWnd"), None) } {
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    if let Err(e) = reg::delete_value(HKCU, RUN, "MagicKey") {
        velora_core::log!("MagicKey: {e}");
    }
}
