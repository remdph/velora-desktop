//! Clipboard helpers.

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::CFSTR_PREFERREDDROPEFFECT;
use windows::core::Result;

pub fn set_text(owner: HWND, text: &str) -> Result<()> {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        OpenClipboard(Some(owner))?;
        let run = || -> Result<()> {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)?;
            std::ptr::copy_nonoverlapping(wide.as_ptr(), GlobalLock(memory).cast(), wide.len());
            let _ = GlobalUnlock(memory);
            // The clipboard owns the memory from here on.
            SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0)))?;
            Ok(())
        };
        let result = run();
        let _ = CloseClipboard();
        result
    }
}

/// Puts an image in the clipboard: as a bitmap, which everything reads, and as the PNG file it was saved to.
/// `pixels` go from top to bottom, in BGRA.
pub fn set_image(owner: HWND, width: u32, height: u32, pixels: &[u8], png: &[u8]) -> Result<()> {
    const HEADER: usize = 40;
    let stride = width as usize * 4;
    let mut bitmap = Vec::with_capacity(HEADER + pixels.len());
    for part in [HEADER as u32, width, height, 1 | 32 << 16, 0, pixels.len() as u32, 0, 0, 0, 0] {
        bitmap.extend(part.to_le_bytes());
    }
    // This format goes from bottom to top.
    pixels.chunks_exact(stride).rev().for_each(|row| bitmap.extend_from_slice(row));
    unsafe {
        OpenClipboard(Some(owner))?;
        let put = |format: u32, data: &[u8]| -> Result<()> {
            let memory = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(memory).cast(), data.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(format, Some(HANDLE(memory.0))).map(|_| ())
        };
        let result = EmptyClipboard()
            .and_then(|()| put(RegisterClipboardFormatW(windows::core::w!("PNG")), png))
            .and_then(|()| put(CF_DIB.0 as u32, &bitmap));
        let _ = CloseClipboard();
        result
    }
}

/// The text in the clipboard, if there is any.
pub fn text(owner: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|data| {
            let memory = windows::Win32::Foundation::HGLOBAL(data.0);
            let start = GlobalLock(memory) as *const u16;
            if start.is_null() {
                return None;
            }
            let room = GlobalSize(memory) / 2;
            let text = crate::win::from_wide(std::slice::from_raw_parts(start, room));
            let _ = GlobalUnlock(memory);
            Some(text)
        });
        let _ = CloseClipboard();
        text.filter(|t| !t.is_empty())
    }
}

/// Whether the clipboard holds files that were cut, rather than copied.
pub fn is_move() -> bool {
    unsafe {
        let format = RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT);
        if OpenClipboard(None).is_err() {
            return false;
        }
        let effect = GetClipboardData(format).ok().map(|data| {
            let memory = windows::Win32::Foundation::HGLOBAL(data.0);
            let value = GlobalLock(memory) as *const u32;
            let effect = if value.is_null() { 0 } else { *value };
            let _ = GlobalUnlock(memory);
            effect
        });
        let _ = CloseClipboard();
        effect.is_some_and(|e| e & DROPEFFECT_MOVE.0 != 0)
    }
}
