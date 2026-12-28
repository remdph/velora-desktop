//! A text box that floats over a window which paints itself, for renaming and typing paths.
//!
//! It is a native control, so selection, clipboard and input methods work as everywhere in Windows.

use crate::theme::Color;
use crate::win::create_window;
use std::cell::Cell;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{EM_SETMARGINS, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{
    DefSubclassProc, SHACF_AUTOSUGGEST_FORCE_ON, SHACF_FILESYS_DIRS, SHAutoComplete, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

/// `wParam` of the message posted when the user is done.
pub const CANCELLED: usize = 0;
pub const ACCEPTED: usize = 1;
/// The user clicked somewhere else.
pub const LEFT: usize = 2;

pub struct Options<'a> {
    pub text: &'a str,
    /// On screen.
    pub area: RECT,
    pub font: &'a str,
    pub px: f32,
    pub centered: bool,
    pub border: bool,
    /// Characters selected at first; an end of -1 means everything.
    pub selection: (i32, i32),
    pub background: Color,
    pub foreground: Color,
    /// Suggest folders while typing.
    pub paths: bool,
    /// Posted to the owner once, with one of the constants above. The owner then calls [`close`].
    pub message: u32,
}

thread_local! {
    static COLORS: Cell<(COLORREF, COLORREF, HBRUSH)> = Cell::default();
}

fn colorref(c: Color) -> COLORREF {
    let byte = |v: f32| (v * 255.0).round() as u32;
    COLORREF(byte(c.r) | byte(c.g) << 8 | byte(c.b) << 16)
}

pub fn open(owner: HWND, o: &Options) -> Result<HWND> {
    unsafe {
        let (background, foreground) = (colorref(o.background), colorref(o.foreground));
        let old = COLORS.replace((background, foreground, CreateSolidBrush(background)));
        if !old.2.is_invalid() {
            let _ = DeleteObject(old.2.into());
        }
        let mut style = WS_POPUP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        if o.border {
            style |= WS_BORDER;
        }
        if o.centered {
            style |= WINDOW_STYLE(ES_CENTER as u32);
        }
        let hwnd = create_window(w!("EDIT"), o.text, WS_EX_TOOLWINDOW, style, o.area, Some(owner))?;
        let font = CreateFontW(
            -o.px.round() as i32,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            Default::default(),
            &HSTRING::from(o.font),
        );
        SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(0)));
        const BOTH_MARGINS: usize = 3;
        SendMessageW(hwnd, EM_SETMARGINS, Some(WPARAM(BOTH_MARGINS)), Some(LPARAM(0)));
        let (start, end) = o.selection;
        SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(start as usize)), Some(LPARAM(end as isize)));
        if o.paths {
            let _ = SHAutoComplete(hwnd, SHACF_FILESYS_DIRS | SHACF_AUTOSUGGEST_FORCE_ON);
        }
        // The message id travels as the subclass id, and the font is freed with the window.
        let _ = SetWindowSubclass(hwnd, Some(subclass), o.message as usize, font.0 as usize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetFocus(Some(hwnd));
        Ok(hwnd)
    }
}

/// Destroys the box and returns what was typed.
pub fn close(edit: HWND) -> String {
    let text = text(edit);
    let _ = unsafe { DestroyWindow(edit) };
    text
}

pub fn text(edit: HWND) -> String {
    let mut buf = vec![0u16; unsafe { GetWindowTextLengthW(edit) } as usize + 1];
    let n = unsafe { GetWindowTextW(edit, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Answer to `WM_CTLCOLOREDIT` in the owner.
pub fn colors(w: WPARAM) -> LRESULT {
    let (background, foreground, brush) = COLORS.get();
    unsafe {
        let dc = HDC(w.0 as *mut _);
        SetBkColor(dc, background);
        SetTextColor(dc, foreground);
    }
    LRESULT(brush.0 as isize)
}

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, message: usize, font: usize) -> LRESULT {
    unsafe {
        let finish = |how: usize| {
            // Posted, because the owner destroys the window this runs in.
            if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                let _ = PostMessageW(Some(owner), message as u32, WPARAM(how), LPARAM(hwnd.0 as isize));
            }
        };
        match msg {
            WM_KEYDOWN if w.0 == VK_RETURN.0 as usize => finish(ACCEPTED),
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => finish(CANCELLED),
            // Both would beep.
            WM_CHAR if w.0 == VK_RETURN.0 as usize || w.0 == VK_ESCAPE.0 as usize => return LRESULT(0),
            WM_KILLFOCUS => finish(LEFT),
            WM_NCDESTROY => {
                let _ = DeleteObject(HGDIOBJ(font as *mut _));
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
