//! What is on the screen now, as a picture.

use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use velora_core::fade;
use velora_core::gfx::Pixels;
use velora_core::win::{height, width};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

/// Every monitor together.
pub fn everything() -> RECT {
    let get = |index| unsafe { GetSystemMetrics(index) };
    let (left, top) = (get(SM_XVIRTUALSCREEN), get(SM_YVIRTUALSCREEN));
    RECT { left, top, right: left + get(SM_CXVIRTUALSCREEN), bottom: top + get(SM_CYVIRTUALSCREEN) }
}

/// The screen as it was when the program started.
static EARLY: Mutex<Option<(Instant, JoinHandle<Result<Pixels>>)>> = Mutex::new(None);

/// Starts looking at the screen before anything else: getting ready to show it takes longer than that, and what was
/// there when the key was pressed may be gone.
pub fn look_now() {
    let look = std::thread::spawn(|| {
        // The search, the launcher or the menu it was opened from.
        fade::wait_for_those_leaving();
        screen(&everything(), velora_core::config::Config::load().capture.pointer)
    });
    EARLY.lock().unwrap().replace((Instant::now(), look));
}

/// The whole screen: the one that was seen at the start, if it has just been, or what there is now.
pub fn whole(pointer: bool) -> Result<Pixels> {
    let early = EARLY.lock().unwrap().take().filter(|(when, _)| when.elapsed() < Duration::from_secs(2));
    match early.and_then(|(_, look)| look.join().ok()) {
        Some(Ok(seen)) => Ok(seen),
        _ => {
            fade::wait_for_those_leaving();
            screen(&everything(), pointer)
        }
    }
}

/// Draws with GDI on an image of its own, and gives back its pixels.
fn canvas(w: i32, h: i32, draw: impl FnOnce(HDC) -> Result<()>) -> Result<Vec<u8>> {
    unsafe {
        let memory = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // From top to bottom.
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let drawn = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0).and_then(|bitmap| {
            let old = SelectObject(memory, bitmap.into());
            let result = draw(memory);
            let _ = GdiFlush();
            let data = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap.into());
            result.map(|()| data)
        });
        let _ = DeleteDC(memory);
        drawn
    }
}

/// A part of the screen, with the pointer on it when it is wanted.
pub fn screen(area: &RECT, pointer: bool) -> Result<Pixels> {
    let (w, h) = (width(area), height(area));
    let mut data = canvas(w, h, |memory| unsafe {
        let screen = GetDC(None);
        let result = BitBlt(memory, 0, 0, w, h, Some(screen), area.left, area.top, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, screen);
        if pointer && let Some((cursor, at)) = shown_pointer() {
            let hot = hot_spot(cursor);
            let _ = DrawIconEx(memory, at.x - hot.x - area.left, at.y - hot.y - area.top, cursor.into(), 0, 0, 0, None, DI_NORMAL);
        }
        result
    })?;
    data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    Ok(Pixels { width: w as u32, height: h as u32, data })
}

/// The pointer and where it is, unless a program hides it.
pub fn shown_pointer() -> Option<(HCURSOR, POINT)> {
    let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut info).ok()? };
    (info.flags == CURSOR_SHOWING && !info.hCursor.is_invalid()).then_some((info.hCursor, info.ptScreenPos))
}

fn hot_spot(cursor: HCURSOR) -> POINT {
    look(cursor).map_or(POINT::default(), |(hot, _)| hot)
}

/// The point of a pointer that points, and its size.
fn look(cursor: HCURSOR) -> Option<(POINT, (i32, i32))> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(cursor.into(), &mut info).ok()?;
        let mut bitmap = BITMAP::default();
        let has_color = !info.hbmColor.is_invalid();
        let source = if has_color { info.hbmColor } else { info.hbmMask };
        GetObjectW(source.into(), size_of::<BITMAP>() as i32, Some((&raw mut bitmap).cast()));
        for handle in [info.hbmColor, info.hbmMask] {
            if !handle.is_invalid() {
                let _ = DeleteObject(handle.into());
            }
        }
        // Without colours, the two halves of the picture are one above the other.
        let tall = if has_color { bitmap.bmHeight } else { bitmap.bmHeight / 2 };
        (bitmap.bmWidth > 0 && tall > 0).then_some((POINT { x: info.xHotspot as i32, y: info.yHotspot as i32 }, (bitmap.bmWidth, tall)))
    }
}

/// The pointer as a picture with transparency, and its hot spot.
pub fn pointer(cursor: HCURSOR) -> Option<(Pixels, POINT)> {
    let (hot, (w, h)) = look(cursor)?;
    // Over black and over white: from the difference comes how much of it can be seen through.
    let over = |white: bool| {
        canvas(w, h, |memory| unsafe {
            let all = RECT { left: 0, top: 0, right: w, bottom: h };
            FillRect(memory, &all, HBRUSH(GetStockObject(if white { WHITE_BRUSH } else { BLACK_BRUSH }).0));
            DrawIconEx(memory, 0, 0, cursor.into(), w, h, 0, None, DI_NORMAL)
        })
        .ok()
    };
    let data = unmixed(&over(false)?, &over(true)?, w as usize);
    Some((Pixels { width: w as u32, height: h as u32, data }, hot))
}

/// What was drawn over black and over white, with its own transparency. What inverts the screen, such as the beam of
/// a text, cannot be kept: it becomes black with a white edge, to be seen on anything.
fn unmixed(black: &[u8], white: &[u8], row: usize) -> Vec<u8> {
    let inverts = |i: usize| black[i * 4 + 1] > white[i * 4 + 1].saturating_add(40);
    let count = black.len() / 4;
    let mut out = Vec::with_capacity(black.len());
    for i in 0..count {
        let at = i * 4;
        if inverts(i) {
            out.extend([0, 0, 0, 255]);
            continue;
        }
        let through = white[at + 1].saturating_sub(black[at + 1]);
        let alpha = 255 - through;
        let (x, y) = (i % row, i / row);
        let rows = count / row;
        let beside = alpha == 0
            && (-1i32..=1).any(|dy| {
                (-1i32..=1).any(|dx| {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    nx >= 0 && ny >= 0 && (nx as usize) < row && (ny as usize) < rows && inverts(ny as usize * row + nx as usize)
                })
            });
        if beside {
            out.extend([255; 4]);
        } else {
            out.extend([black[at], black[at + 1], black[at + 2], alpha]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointers_keep_their_transparency() {
        // Opaque red, half white, nothing, and one that inverts.
        let black = [[0, 0, 255, 0], [128, 128, 128, 0], [0, 0, 0, 0], [0, 0, 0, 0], [255, 255, 255, 0]].concat();
        let white = [[0, 0, 255, 0], [255, 255, 255, 0], [255, 255, 255, 0], [255, 255, 255, 0], [0, 0, 0, 0]].concat();
        let out = unmixed(&black, &white, 5);
        let at = |i: usize| [out[i * 4], out[i * 4 + 1], out[i * 4 + 2], out[i * 4 + 3]];
        assert_eq!(at(0), [0, 0, 255, 255]);
        assert_eq!(at(1), [128, 128, 128, 128]);
        assert_eq!(at(2), [0; 4]);
        assert_eq!(at(3), [255; 4], "the edge of what inverts");
        assert_eq!(at(4), [0, 0, 0, 255]);
    }

    #[test]
    fn those_of_windows_can_be_read() {
        for name in [IDC_ARROW, IDC_IBEAM, IDC_SIZENWSE] {
            let (picture, hot) = pointer(unsafe { LoadCursorW(None, name) }.unwrap()).unwrap();
            assert!(picture.data.chunks(4).any(|p| p[3] == 255) && picture.data.chunks(4).any(|p| p[3] == 0));
            // Premultiplied.
            assert!(picture.data.chunks(4).all(|p| p[0] <= p[3] && p[2] <= p[3]));
            assert!(hot.x < picture.width as i32 && hot.y < picture.height as i32);
        }
    }
}
