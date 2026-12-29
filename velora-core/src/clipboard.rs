//! Clipboard helpers.

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::{CFSTR_PREFERREDDROPEFFECT, DragQueryFileW, HDROP};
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

/// The number of a kind of data by its name.
pub fn format(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&windows::core::HSTRING::from(name)) }
}

/// Puts the same thing in several kinds, for each program to take the one it knows.
pub fn set(owner: HWND, all: &[(u32, Vec<u8>)]) -> Result<()> {
    unsafe {
        OpenClipboard(Some(owner))?;
        let put = |(format, data): &(u32, Vec<u8>)| -> Result<()> {
            let memory = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1))?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(memory).cast(), data.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(*format, Some(HANDLE(memory.0))).map(|_| ())
        };
        let result = EmptyClipboard().and_then(|()| all.iter().try_for_each(put));
        let _ = CloseClipboard();
        result
    }
}

/// What there is of one kind.
pub fn read(owner: HWND, format: u32) -> Option<Vec<u8>> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let data = GetClipboardData(format).ok().and_then(|data| {
            let memory = windows::Win32::Foundation::HGLOBAL(data.0);
            let start = GlobalLock(memory) as *const u8;
            if start.is_null() {
                return None;
            }
            let data = std::slice::from_raw_parts(start, GlobalSize(memory)).to_vec();
            let _ = GlobalUnlock(memory);
            Some(data)
        });
        let _ = CloseClipboard();
        data.filter(|d| !d.is_empty())
    }
}

/// A picture as the bytes of a file, whatever the program that copied it.
pub fn picture(owner: HWND) -> Option<Vec<u8>> {
    if let Some(png) = read(owner, format("PNG")).filter(|d| d.starts_with(b"\x89PNG")) {
        return Some(png);
    }
    // One without its header, which is what files begin with.
    let bitmap = read(owner, CF_DIB.0 as u32)?;
    let number = |at: usize| Some(u32::from_le_bytes(bitmap.get(at..at + 4)?.try_into().ok()?));
    let (header, bits, squeezed, used) = (number(0)?, number(12)? >> 16, number(16)?, number(32)?);
    let colors = if used > 0 { used } else if bits <= 8 { 1 << bits } else { 0 };
    let masks = if squeezed == 3 && header == 40 { 12 } else { 0 };
    let start = 14 + header + masks + colors * 4;
    let mut file = Vec::with_capacity(bitmap.len() + 14);
    file.extend_from_slice(b"BM");
    for part in [bitmap.len() as u32 + 14, 0, start] {
        file.extend_from_slice(&part.to_le_bytes());
    }
    file.extend_from_slice(&bitmap);
    Some(file)
}

/// The files that were copied, if there are any.
pub fn files(owner: HWND) -> Vec<String> {
    let mut found = Vec::new();
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return found;
        }
        if let Ok(data) = GetClipboardData(CF_HDROP.0 as u32) {
            let list = HDROP(data.0);
            for i in 0..DragQueryFileW(list, u32::MAX, None) {
                let mut name = vec![0u16; DragQueryFileW(list, i, None) as usize + 1];
                DragQueryFileW(list, i, Some(&mut name));
                found.push(crate::win::from_wide(&name));
            }
        }
        let _ = CloseClipboard();
    }
    found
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
