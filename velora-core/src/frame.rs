//! Frame of application windows whose contents reach the top edge, with Windows' own caption buttons.

use crate::gfx::{self, Canvas, Gfx, rect};
use crate::theme::{Color, Theme};
use crate::win::point_from;
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmDefWindowProc;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

/// Device-independent width taken by the minimize, maximize and close buttons.
pub const BUTTONS: f32 = 146.0;

/// Pixels per device-independent pixel.
pub fn scale(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0
}

fn thickness(hwnd: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// Makes Windows recalculate the frame. Call once the window procedure uses [`handle`].
pub fn apply(hwnd: HWND) {
    let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    let _ = unsafe { SetWindowPos(hwnd, None, 0, 0, 0, 0, flags) };
}

thread_local! {
    /// The button pressed in a window that fills the screen, until the mouse lets go of it.
    static PRESSED: Cell<u32> = const { Cell::new(0) };
}

/// The caption button at a position of the client area, as a hit test code.
fn button_at(p: POINT, width: i32, s: f32, tall: f32) -> Option<u32> {
    let from_right = (width - p.x) as f32;
    if p.y < 0 || p.y as f32 >= tall * s || from_right <= 0.0 {
        return None;
    }
    [HTCLOSE, HTMAXBUTTON, HTMINBUTTON].get((from_right / (EACH * s)).ceil() as usize - 1).copied()
}

fn is_button(code: usize) -> bool {
    [HTMINBUTTON, HTMAXBUTTON, HTCLOSE].contains(&(code as u32))
}

/// What Windows stops doing with its caption buttons while a window fills the screen: it draws them, but it does not
/// say that the mouse is over them, and the click would be for the title. It never does it for those of the window.
unsafe fn handle_buttons(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, tall: f32) -> Option<LRESULT> {
    unsafe {
        match msg {
            WM_NCHITTEST => {
                let (mut p, mut r) = (point_from(l), RECT::default());
                let _ = ScreenToClient(hwnd, &mut p);
                GetClientRect(hwnd, &mut r).ok()?;
                button_at(p, r.right, scale(hwnd), tall).map(|code| LRESULT(code as isize))
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
                PRESSED.set(if is_button(w.0) { w.0 as u32 } else { 0 });
                is_button(w.0).then_some(LRESULT(0))
            }
            WM_NCLBUTTONUP if is_button(w.0) => {
                if PRESSED.take() == w.0 as u32 {
                    let order = match w.0 as u32 {
                        HTCLOSE => SC_CLOSE,
                        HTMINBUTTON => SC_MINIMIZE,
                        _ if IsZoomed(hwnd).as_bool() => SC_RESTORE,
                        _ => SC_MAXIMIZE,
                    };
                    // Later, once this message is over: the window may be gone after it.
                    let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(order as usize), l);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

/// Handles the messages of the frame. `caption` says whether a client position moves the window.
///
/// # Safety
/// The arguments must come unchanged from the window procedure.
pub unsafe fn handle(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, caption: impl Fn(POINT) -> bool) -> Option<LRESULT> {
    unsafe {
        if IsZoomed(hwnd).as_bool()
            && let Some(result) = handle_buttons(hwnd, msg, w, l, TALL)
        {
            return Some(result);
        }
        // Windows draws the caption buttons and handles them, including snap layouts.
        let mut handled = LRESULT(0);
        if DwmDefWindowProc(hwnd, msg, w, l, &mut handled).as_bool() {
            return Some(handled);
        }
        handle_edges(hwnd, msg, w, l, caption)
    }
}

/// The frame itself, without the buttons.
unsafe fn handle_edges(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, caption: impl Fn(POINT) -> bool) -> Option<LRESULT> {
    unsafe {
        match msg {
            WM_NCCALCSIZE if w.0 != 0 => {
                // The whole top belongs to the window; the other borders stay as Windows sets them.
                let params = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                let top = params.rgrc[0].top;
                DefWindowProcW(hwnd, msg, w, l);
                params.rgrc[0].top = top + if IsZoomed(hwnd).as_bool() { thickness(hwnd) } else { 0 };
                Some(LRESULT(0))
            }
            WM_NCHITTEST => {
                let result = DefWindowProcW(hwnd, msg, w, l);
                if result.0 != HTCLIENT as isize {
                    return Some(result);
                }
                let mut p = point_from(l);
                let _ = ScreenToClient(hwnd, &mut p);
                if p.y < thickness(hwnd) / 2 && !IsZoomed(hwnd).as_bool() {
                    return Some(LRESULT(HTTOP as isize));
                }
                Some(LRESULT(if caption(p) { HTCAPTION } else { HTCLIENT } as isize))
            }
            _ => None,
        }
    }
}

/// The caption buttons, for windows whose background hides those of Windows: it is opaque, or there is no
/// translucent one. Windows still places and presses them.
///
/// The others need them too: Windows does not light up the one under the mouse while a window fills the screen.
#[derive(Default)]
pub struct Buttons {
    /// The one under the mouse, as a hit test code.
    hot: Cell<u32>,
    /// Their height, when they are of the window and not those of Windows, which are always as tall.
    own: Option<f32>,
}

/// Size of each one, in device-independent pixels.
const EACH: f32 = 46.0;
const TALL: f32 = 32.0;

impl Buttons {
    /// Buttons that fill a title of that height, in device-independent pixels. The window has to use
    /// [`crate::material::window_without_buttons`] or [`crate::material::leave_out_buttons`], and [`Buttons::handle`].
    pub fn as_tall_as(title: f32) -> Self {
        Self { own: Some(title), ..Self::default() }
    }

    /// The same as [`handle`], with the buttons where they are.
    ///
    /// # Safety
    /// The arguments must come unchanged from the window procedure.
    pub unsafe fn handle(&self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, caption: impl Fn(POINT) -> bool) -> Option<LRESULT> {
        unsafe {
            let Some(tall) = self.own else { return handle(hwnd, msg, w, l, caption) };
            if msg != WM_NCHITTEST {
                return handle_buttons(hwnd, msg, w, l, tall).or_else(|| handle_edges(hwnd, msg, w, l, caption));
            }
            // The edge comes first: it changes the size of the window over the buttons too.
            let result = handle_edges(hwnd, msg, w, l, caption)?;
            let inside = [HTCLIENT, HTCAPTION].contains(&(result.0 as u32));
            handle_buttons(hwnd, msg, w, l, tall).filter(|_| inside).or(Some(result))
        }
    }

    /// Give it every message, before [`handle`]. Returns whether the window has to be painted again.
    pub fn watch(&self, hwnd: HWND, msg: u32, w: WPARAM) -> bool {
        match msg {
            WM_NCMOUSEMOVE => {
                let flags = TME_LEAVE | TME_NONCLIENT;
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = unsafe { TrackMouseEvent(&mut track) };
                let hot = Some(w.0 as u32).filter(|code| [HTMINBUTTON, HTMAXBUTTON, HTCLOSE].contains(code)).unwrap_or(0);
                self.hot.replace(hot) != hot
            }
            WM_NCMOUSELEAVE | WM_MOUSEMOVE => self.hot.take() != 0,
            // They are paler while another window is in use.
            WM_NCACTIVATE => true,
            _ => false,
        }
    }

    /// To be painted over everything else.
    pub fn draw(&self, hwnd: HWND, c: &Canvas, gfx: &Gfx, theme: &Theme, width: f32, translucent: bool) -> Result<()> {
        // Those of Windows are under the material, and the colour of a theme would leave them pale.
        let seen = self.own.is_none() && translucent && theme.window.tint.a == 0.0;
        if seen && (!unsafe { IsZoomed(hwnd) }.as_bool() || self.hot.get() == 0) {
            return Ok(());
        }
        self.draw_all(hwnd, c, gfx, theme, theme.colors.text, width, seen)
    }

    /// The same in the colour of the text of the window, when it is not that of the theme.
    pub fn draw_in(&self, text: Color, hwnd: HWND, c: &Canvas, gfx: &Gfx, theme: &Theme, width: f32) -> Result<()> {
        self.draw_all(hwnd, c, gfx, theme, text, width, false)
    }

    /// `seen`: whether those of Windows are, and only the one under the mouse is missing.
    #[allow(clippy::too_many_arguments)]
    fn draw_all(&self, hwnd: HWND, c: &Canvas, gfx: &Gfx, theme: &Theme, text: Color, width: f32, seen: bool) -> Result<()> {
        // Without a frame it fills the screen too, and the same button takes it back.
        let framed = WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32).contains(WS_THICKFRAME);
        let zoomed = !framed || unsafe { IsZoomed(hwnd) }.as_bool();
        let tall = self.own.unwrap_or(TALL);
        let s = scale(hwnd);
        let font = gfx.font(&theme.fonts.icons, 10.0 * s, gfx::REGULAR)?;
        let text = text.alpha(1.0);
        let active = unsafe { GetForegroundWindow() } == hwnd;
        let middle = if zoomed { "\u{E923}" } else { "\u{E922}" };
        let mut right = width;
        for (code, glyph) in [(HTCLOSE, "\u{E8BB}"), (HTMAXBUTTON, middle), (HTMINBUTTON, "\u{E921}")] {
            right -= EACH * s;
            let r = rect(right, 0.0, EACH * s, (tall * s).round());
            let hot = self.hot.get() == code;
            if seen && !hot {
                continue;
            }
            let color = match code {
                HTCLOSE if hot => {
                    c.fill(r, Color::rgb(0xC4, 0x2B, 0x1C));
                    Color::rgb(255, 255, 255)
                }
                _ if hot => {
                    c.fill(r, text.faded(0.09));
                    if seen {
                        continue; // The sign is already there, below.
                    }
                    text
                }
                _ => text.faded(if active { 0.85 } else { 0.45 }),
            };
            let layout = gfx.layout(glyph, &font, EACH * s, tall * s)?;
            c.text(&layout, (right + (EACH * s - gfx::measure(&layout).0) / 2.0).round(), 0.0, color);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_are_found_up_to_the_corner_of_the_screen() {
        // A window of 3840 pixels at 150 %: each button is 69 wide and 48 tall.
        let at = |x: i32, y: i32| button_at(POINT { x, y }, 3840, 1.5, TALL);
        assert_eq!([at(3839, 0), at(3772, 47), at(3770, 10), at(3702, 0), at(3701, 20), at(3633, 47)], [
            Some(HTCLOSE), Some(HTCLOSE), Some(HTMAXBUTTON), Some(HTMAXBUTTON), Some(HTMINBUTTON), Some(HTMINBUTTON),
        ]);
        assert_eq!([at(3632, 10), at(3800, 48), at(3800, -1), at(3840, 5), at(0, 0)], [None; 5]);
    }
}
