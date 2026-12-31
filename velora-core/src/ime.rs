//! Writing in Japanese, Chinese, Korean and others: what is being composed, and the list to choose from, are windows of
//! Windows, which has to know where the text is. Velora paints its own, so nobody else can tell it.

use std::cell::Cell;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;

thread_local! {
    static LAST: Cell<(HWND, POINT, i32)> = const { Cell::new((HWND(std::ptr::null_mut()), POINT { x: 0, y: 0 }, 0)) };
}

/// Says where the text cursor is in the window with the keyboard, and how tall. It can be said in every frame.
pub fn follow(x: f32, y: f32, tall: f32) {
    let hwnd = unsafe { GetFocus() };
    let (p, tall) = (POINT { x: x.round() as i32, y: y.round() as i32 }, tall.round() as i32);
    if hwnd.is_invalid() || LAST.replace((hwnd, p, tall)) == (hwnd, p, tall) {
        return;
    }
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return;
        }
        let _ = ImmSetCompositionWindow(context, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, rcArea: RECT::default() });
        // The list goes below the line, or above it when there is no room.
        let line = RECT { left: p.x, top: p.y, right: p.x + 1, bottom: p.y + tall };
        let _ = ImmSetCandidateWindow(context, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: p, rcArea: line });
        let _ = ImmReleaseContext(hwnd, context);
    }
}
