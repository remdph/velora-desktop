//! The shadow of floating windows, where Windows does not draw one: on Windows 10, and around corners that are not
//! its own.
//!
//! It is another window, hollow and deaf to the mouse, that belongs to the first and follows it. Its two layers were
//! fitted to what Windows 11 draws, and differ from it by two levels in a hundred at most.

use crate::win::{create_window, height, is_windows_11, register_class, width};
use std::cell::{Cell, RefCell};
use std::sync::Mutex;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("Velora.Shadow");
const ID: usize = 0x5653;

/// In device-independent pixels: how far down it falls, how soft it is, and how much it grows.
struct Layer {
    fall: f32,
    blur: f32,
    grow: f32,
    dark: f32,
    light: f32,
}

const LAYERS: [Layer; 2] = [
    Layer { fall: 33.4, blur: 20.4, grow: 0.4, dark: 0.29, light: 0.15 },
    Layer { fall: 1.9, blur: 6.35, grow: 1.6, dark: 0.29, light: 0.10 },
];

/// Each one: how far down it falls, how soft it is, how much it grows, and how dark it is.
type Layers = [[f32; 4]; 2];

/// The one Windows itself gives to windows with a frame, measured in each system.
fn of_windows(dark: bool) -> Layers {
    match (is_windows_11(), dark) {
        (true, true) => [[36.4, 20.1, -2.3, 0.29], [1.9, 5.7, 3.1, 0.23]],
        (true, false) => [[36.6, 20.2, -2.2, 0.15], [2.0, 5.5, 3.7, 0.08]],
        // Windows 10 has a single one, whatever the colours.
        (false, _) => [[0.9, 3.7, 0.0, 0.25], [0.0, 1.0, 0.0, 0.0]],
    }
}

/// That of the window in use, which is darker. `None` in Windows 10, where it was not measured.
fn of_the_one_in_use(dark: bool) -> Option<Layers> {
    let layers = if dark { [[34.1, 20.5, -1.7, 0.46], [0.8, 10.3, 6.8, 0.28]] } else { [[35.6, 20.5, -2.6, 0.22], [1.5, 10.1, 8.3, 0.11]] };
    is_windows_11().then_some(layers)
}

/// How much of the shadow there is at a height of a window. Windows 11 makes that of a small one and stretches it, so
/// that at the sides it is lighter above and darker below, however tall the window is. In device-independent pixels.
fn stretch(y: f32, height: f32) -> f32 {
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    if !is_windows_11() {
        return 1.0;
    }
    // One that is small is as Windows makes it.
    let tall = smooth((height - 230.0) / 350.0);
    let away = smooth(y / 75.0) * smooth((height - y) / 60.0);
    1.0 - tall * away * (0.31 - 0.38 * y / height.max(1.0))
}

/// The shadow of a window, to be drawn under it by whoever shows a picture of the window. It is smaller than it has
/// to be seen, because nothing in it is sharp.
pub struct Cast {
    /// Premultiplied black.
    pub pixels: Vec<u32>,
    pub size: (u32, u32),
    /// How many times larger it is seen.
    pub zoom: f32,
    /// Its corner, from that of the window, in pixels of the screen.
    pub corner: (f32, f32),
    /// What is seen of it in the four corners of the window, which are round: squares in its true size, from the top
    /// left one and clockwise.
    pub bends: [Vec<u32>; 4],
    /// Side of those squares. Zero when the corners are square.
    pub bend: u32,
}

/// `size` is that of the visible part of the window, in pixels.
pub fn of_window(size: (f32, f32), scale: f32, dark: bool) -> Cast {
    cast(size, scale, of_windows(dark), None)
}

/// What the window in use has over the shadow of the others: with both, it is the one that Windows gives it. So it can
/// come or go little by little when another window is the one in use.
pub fn more_in_use(size: (f32, f32), scale: f32, dark: bool) -> Option<Cast> {
    of_the_one_in_use(dark).map(|layers| cast(size, scale, layers, Some(of_windows(dark))))
}

/// With another one `under` it, only what it lacks.
fn cast(size: (f32, f32), scale: f32, layers: Layers, under: Option<Layers>) -> Cast {
    const ZOOM: f32 = 4.0;
    let s = scale / ZOOM;
    let reach = |side: fn(&[f32; 4]) -> f32| (layers.iter().filter(|l| l[3] > 0.0).map(side).fold(4.0, f32::max) * s).ceil() as i32;
    let (side, up, down) = (reach(|l| 3.2 * l[1] + l[2]), reach(|l| 3.2 * l[1] + l[2] - l[0]), reach(|l| 3.2 * l[1] + l[2] + l[0]));
    let (w, h) = (size.0 / ZOOM, size.1 / ZOOM);
    let profiles = |layers: Layers| {
        layers.map(|[fall, blur, grow, much]| {
            let across = profile(w, side, side + 1, 0.0, blur * s, grow * s);
            let along: Vec<f32> = profile(h, up, down + 1, fall * s, blur * s, grow * s).into_iter().map(|v| v * much).collect();
            (across, along)
        })
    };
    let (parts, below) = (profiles(layers), under.map(profiles));
    // How dark it has to be when what is under it is already that dark.
    let lacks = |clear: f32, below: Option<f32>| (1.0 - clear / below.unwrap_or(1.0).max(0.01)).max(0.0);
    let bend = if is_windows_11() { (8.0 * scale).ceil() as u32 } else { 0 };
    let bends = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(right, down)| {
        let radius = 8.0 * scale;
        let mut out = Vec::with_capacity((bend * bend) as usize);
        for i in 0..bend * bend {
            let (x, y) = ((i % bend) as f32 + 0.5 + right * (size.0 - bend as f32), (i / bend) as f32 + 0.5 + down * (size.1 - bend as f32));
            let clear = |layers: Layers| {
                layers.iter().fold(1.0, |clear, [fall, blur, grow, much]| {
                    let within = |at: f32, length: f32| edge(at + grow * scale, blur * scale) - edge(at - length - grow * scale, blur * scale);
                    clear * (1.0 - much * within(x, size.0) * within(y - fall * scale, size.1))
                })
            };
            let (dx, dy) = (((x - size.0 / 2.0).abs() - size.0 / 2.0 + radius).max(0.0), ((y - size.1 / 2.0).abs() - size.1 / 2.0 + radius).max(0.0));
            let outside = (dx.hypot(dy) - radius + 0.5).clamp(0.0, 1.0);
            out.push(((lacks(clear(layers), under.map(clear)) * outside * 255.0 + 0.5) as u32) << 24);
        }
        out
    });
    let (row, rows) = (parts[0].0.len(), parts[0].1.len());
    let mut pixels = Vec::with_capacity(row * rows);
    for i in 0..rows {
        let much = stretch((i as i32 - up) as f32 / s, size.1 / scale);
        for j in 0..row {
            let clear = |parts: &[(Vec<f32>, Vec<f32>); 2]| (1.0 - much * parts[0].1[i] * parts[0].0[j]) * (1.0 - much * parts[1].1[i] * parts[1].0[j]);
            pixels.push(((lacks(clear(&parts), below.as_ref().map(clear)) * 255.0 + 0.5) as u32) << 24);
        }
    }
    Cast { pixels, size: (row as u32, rows as u32), zoom: ZOOM, corner: (-side as f32 * ZOOM, -up as f32 * ZOOM), bends, bend }
}

/// How far it reaches: to the sides, up and down.
const REACH: [f32; 3] = [60.0, 28.0, 94.0];

/// How much of a blurred edge covers a point `at` pixels inside it.
fn edge(at: f32, blur: f32) -> f32 {
    // Within 0.0002 of the error function, which the standard library does not have.
    let x = at / (blur * std::f32::consts::SQRT_2);
    let t = x.abs();
    let below = 1.0 + t * (0.278393 + t * (0.230389 + t * (0.000972 + t * 0.078108)));
    let erf = (1.0 - 1.0 / below.powi(4)) * x.signum();
    0.5 + 0.5 * erf
}

/// How dark the shadow is along a side of the window, from `-before` pixels to `length + after`.
fn profile(length: f32, before: i32, after: i32, fall: f32, blur: f32, grow: f32) -> Vec<f32> {
    let covered = |x: f32| edge(x + grow, blur) - edge(x - length - grow, blur);
    (-before..length as i32 + after).map(|x| covered(x as f32 + 0.5 - fall)).collect()
}

/// Premultiplied black pixels, empty where the window is. The size includes the margins.
fn picture(size: (i32, i32), margins: [i32; 3], radius: f32, scale: f32, dark: bool, out: &mut [u32]) {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let [side, up, down] = margins;
    let parts = LAYERS.each_ref().map(|l| {
        let (blur, grow) = (l.blur * scale, l.grow * scale);
        let strength = if dark { l.dark } else { l.light };
        let across = profile(w, side, side, 0.0, blur, grow);
        let along: Vec<f32> = profile(h, up, down, l.fall * scale, blur, grow).into_iter().map(|v| v * strength).collect();
        (across, along)
    });
    let row = (size.0 + 2 * side) as usize;
    let half = (w / 2.0, h / 2.0);
    for (i, line) in out.chunks_exact_mut(row).enumerate() {
        let y = i as f32 + 0.5 - up as f32;
        let (first, second) = (parts[0].1[i], parts[1].1[i]);
        for (j, pixel) in line.iter_mut().enumerate() {
            let x = j as f32 + 0.5 - side as f32;
            // Distance to the shape of the window, negative inside.
            let (dx, dy) = ((x - half.0).abs() - half.0 + radius, (y - half.1).abs() - half.1 + radius);
            let far = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
            let outside = (far + 0.5).clamp(0.0, 1.0);
            let clear = (1.0 - first * parts[0].0[j]) * (1.0 - second * parts[1].0[j]);
            *pixel = (((1.0 - clear) * outside * 255.0 + 0.5) as u32) << 24;
        }
    }
}

/// Each window with its shadow, and how much of it is seen, from 0 to 255. Windows fade in a thread of their own.
static ALL: Mutex<Vec<(isize, isize, u8)>> = Mutex::new(Vec::new());

fn blend(alpha: u8) -> BLENDFUNCTION {
    BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() }
}

/// Makes the shadow of a window as visible as the window. Otherwise its outline would be left behind while it fades.
pub fn fade(owner: HWND, much: f32) {
    let alpha = (much.clamp(0.0, 1.0) * 255.0).round() as u8;
    let window = ALL.lock().unwrap().iter_mut().find(|(o, ..)| *o == owner.0 as isize).map(|(_, window, now)| {
        *now = alpha;
        HWND(*window as *mut _)
    });
    if let Some(window) = window {
        // Without a picture, it keeps the one it has.
        let _ = unsafe { UpdateLayeredWindow(window, None, None, None, None, None, COLORREF(0), Some(&blend(alpha)), ULW_ALPHA) };
    }
}

struct State {
    owner: HWND,
    window: HWND,
    radius: f32,
    scale: f32,
    dark: bool,
    /// Size of the window it was drawn for.
    drawn: Cell<(i32, i32)>,
    place: Cell<(i32, i32)>,
    pixels: RefCell<Vec<u32>>,
}

impl State {
    fn follow(&self) {
        unsafe {
            if !IsWindowVisible(self.owner).as_bool() || IsIconic(self.owner).as_bool() {
                let _ = ShowWindow(self.window, SW_HIDE);
                return;
            }
            let mut r = RECT::default();
            let _ = GetWindowRect(self.owner, &mut r);
            let size = (width(&r), height(&r));
            if size.0 <= 0 || size.1 <= 0 {
                return;
            }
            let [side, up, down] = REACH.map(|v| (v * self.scale).ceil() as i32);
            let at = (r.left - side, r.top - up);
            if self.drawn.replace(size) != size {
                self.draw(size, [side, up, down], at);
            } else if self.place.get() != at {
                let _ = SetWindowPos(self.window, None, at.0, at.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
            self.place.set(at);
            if !IsWindowVisible(self.window).as_bool() {
                let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
        }
    }

    unsafe fn draw(&self, size: (i32, i32), margins: [i32; 3], at: (i32, i32)) {
        let whole = SIZE { cx: size.0 + 2 * margins[0], cy: size.1 + margins[1] + margins[2] };
        let mut pixels = self.pixels.borrow_mut();
        pixels.resize((whole.cx * whole.cy) as usize, 0);
        let radius = self.radius.min(size.0.min(size.1) as f32 / 2.0);
        picture(size, margins, radius, self.scale, self.dark, &mut pixels);
        unsafe {
            let dc = CreateCompatibleDC(None);
            let header = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: whole.cx,
                biHeight: -whole.cy,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            };
            let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            if let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
                let old = SelectObject(dc, bitmap.into());
                let alpha = ALL.lock().unwrap().iter().find(|(_, window, _)| *window == self.window.0 as isize).map_or(255, |s| s.2);
                let (to, from) = (POINT { x: at.0, y: at.1 }, POINT::default());
                if let Err(e) = UpdateLayeredWindow(self.window, None, Some(&to), Some(&whole), Some(dc), Some(&from), COLORREF(0), Some(&blend(alpha)), ULW_ALPHA) {
                    crate::log!("shadow: {e}");
                }
                SelectObject(dc, old);
                let _ = DeleteObject(bitmap.into());
            }
            let _ = DeleteDC(dc);
        }
    }
}

/// Lasts for as long as this does, or until the window is gone.
pub struct Shadow(Box<State>);

impl Shadow {
    /// `radius` is that of the window, in pixels.
    pub fn new(owner: HWND, radius: f32, scale: f32, dark: bool) -> Option<Self> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let over = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(owner, GWL_EXSTYLE) } as u32) & WS_EX_TOPMOST;
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | over;
        // Owned, so that it goes wherever the window goes: above others, behind them, or away.
        let window = create_window(CLASS, "", style, WS_POPUP, RECT::default(), Some(owner)).ok()?;
        // A window that is kept out of pictures of the screen would leave its shadow in them.
        let mut seen = 0;
        let kept_out = unsafe { GetWindowDisplayAffinity(owner, &mut seen) }.is_ok() && seen != WDA_NONE.0;
        if kept_out && unsafe { SetWindowDisplayAffinity(window, WINDOW_DISPLAY_AFFINITY(seen)) }.is_err() {
            // Windows 10 cannot do that with windows that let see through them: better none.
            let _ = unsafe { DestroyWindow(window) };
            return None;
        }
        let state = Box::new(State {
            owner,
            window,
            radius,
            scale,
            dark,
            drawn: Cell::default(),
            place: Cell::default(),
            pixels: RefCell::default(),
        });
        ALL.lock().unwrap().push((owner.0 as isize, window.0 as isize, 255));
        let _ = unsafe { SetWindowSubclass(owner, Some(watch), ID, &raw const *state as usize) };
        state.follow();
        Some(Self(state))
    }

    pub fn is_like(&self, radius: f32, scale: f32, dark: bool) -> bool {
        (self.0.radius, self.0.scale, self.0.dark) == (radius, scale, dark)
    }
}

impl Drop for Shadow {
    fn drop(&mut self) {
        ALL.lock().unwrap().retain(|(_, window, _)| *window != self.0.window.0 as isize);
        unsafe {
            let _ = RemoveWindowSubclass(self.0.owner, Some(watch), ID);
            let _ = DestroyWindow(self.0.window);
        }
    }
}

unsafe extern "system" fn watch(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, state: usize) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(watch), ID);
            return DefSubclassProc(hwnd, msg, w, l);
        }
        if msg == WM_WINDOWPOSCHANGED {
            // Before the window hears about it: it could answer by throwing this away.
            (*(state as *const State)).follow();
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_not_in_the_pictures_its_window_is_kept_out_of() {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        for kept in [WDA_NONE, WDA_EXCLUDEFROMCAPTURE] {
            unsafe {
                let owner = create_window(CLASS, "", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None).unwrap();
                SetWindowDisplayAffinity(owner, kept).unwrap();
                let shadow = Shadow::new(owner, 8.0, 1.0, true).unwrap();
                let mut seen = u32::MAX;
                GetWindowDisplayAffinity(shadow.0.window, &mut seen).unwrap();
                assert_eq!(seen, kept.0);
                drop(shadow);
                let _ = DestroyWindow(owner);
            }
        }
    }


    #[test]
    fn windows_have_theirs_only_around_them() {
        let cast = of_window((1500.0, 1200.0), 1.5, true);
        assert_eq!(cast.pixels.len(), (cast.size.0 * cast.size.1) as usize);
        assert!(cast.corner.0 < 0.0 && cast.corner.1 < 0.0);
        let at = |x: f32, y: f32| {
            let (i, j) = (((x - cast.corner.0) / cast.zoom) as u32, ((y - cast.corner.1) / cast.zoom) as u32);
            cast.pixels[(j * cast.size.0 + i) as usize] >> 24
        };
        // Darker below than above, and nothing where it ends.
        assert!(at(750.0, 1210.0) > at(750.0, -10.0) && at(750.0, -10.0) > 10);
        assert!(cast.pixels[0] >> 24 <= 2);
        if is_windows_11() {
            // In the round corners it is outside of the curve, and not inside.
            let side = cast.bend as usize;
            assert!(cast.bends[0][0] >> 24 > 20 && cast.bends[0][side * side - 1] == 0);
            assert!(cast.bends[2][side * side - 1] >> 24 > cast.bends[0][0] >> 24);
        }
    }

    /// What Windows 11 draws at 150 % around a window in use of 1480 by 991 pixels: opacity by distance, from where the line around it ends.
    #[test]
    fn both_together_are_that_of_the_window_in_use() {
        if !is_windows_11() {
            return;
        }
        let size = (1480.0, 991.0);
        for (dark, left, below, above) in [
            (true, [0.196, 0.082], [0.431, 0.263, 0.129], [0.137, 0.055]),
            (false, [0.090, 0.039], [0.216, 0.133, 0.067], [0.059, 0.020]),
        ] {
            let (one, more) = (of_window(size, 1.5, dark), more_in_use(size, 1.5, dark).unwrap());
            let at = |x: f32, y: f32| {
                let clear = [&one, &more].map(|c| {
                    let (i, j) = (((x - c.corner.0) / c.zoom) as usize, ((y - c.corner.1) / c.zoom) as usize);
                    1.0 - (c.pixels[j * c.size.0 as usize + i] >> 24) as f32 / 255.0
                });
                1.0 - clear[0] * clear[1]
            };
            let near = |value: f32, expected: f32| assert!((value - expected).abs() < 0.03, "{value} instead of {expected}");
            left.into_iter().enumerate().for_each(|(i, e)| near(at(-16.5 - 15.0 * i as f32, size.1 / 2.0), e));
            below.into_iter().enumerate().for_each(|(i, e)| near(at(size.0 / 2.0, size.1 + 23.5 + 22.0 * i as f32), e));
            above.into_iter().enumerate().for_each(|(i, e)| near(at(size.0 / 2.0, -13.5 - 12.0 * i as f32), e));
        }
    }

    /// What Windows 11 draws at 150 % under a dark window of 400 by 160 pixels, as opacity by distance.
    #[test]
    fn it_looks_like_that_of_windows_11() {
        let scale = 1.5;
        let [side, up, down] = REACH.map(|v| (v * scale).ceil() as i32);
        let row = (400 + 2 * side) as usize;
        let mut pixels = vec![0; row * (160 + up + down) as usize];
        picture((400, 160), [side, up, down], 12.0, scale, true, &mut pixels);
        let at = |x: i32, y: i32| (pixels[(y + up) as usize * row + (x + side) as usize] >> 24) as f32 / 255.0;
        let near = |value: f32, expected: f32| assert!((value - expected).abs() < 0.021, "{value} instead of {expected}");
        for (away, expected) in [(1, 0.25), (9, 0.146), (17, 0.078), (33, 0.026)] {
            near(at(-away, 80), expected);
        }
        for (away, expected) in [(1, 0.151), (9, 0.062), (21, 0.01)] {
            near(at(200, -away), expected);
        }
        for (away, expected) in [(1, 0.438), (17, 0.292), (37, 0.203), (61, 0.109)] {
            near(at(200, 159 + away), expected);
        }
        // Nothing on the window itself, nor beyond its reach.
        assert_eq!((at(200, 80), at(20, 5), at(-side, -up)), (0.0, 0.0, 0.0));
        assert!(at(200, 159 + down) < 0.02);
    }
}
