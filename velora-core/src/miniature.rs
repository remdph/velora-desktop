//! Live miniatures of windows, with clean edges at any size and while they move.
//!
//! The pictures come from a function of DWM without public description, the one behind the previews of Windows itself:
//! they are visuals, so they can be cut, turned and have something between them. Where it is missing there are only the
//! plain ones of [`crate::thumbnail`].
//!
//! Windows makes a picture smaller by skipping points: under half its size, thin lines and letters come out in pieces.
//! Here a filter of Direct2D does it, which looks at all of them. A filter cannot be turned, so for those that are at an
//! angle Windows makes a small picture first, and there is little left to skip.

use crate::gfx::{Gfx, RectF, Surface, rect};
use crate::log;
use crate::shadow::{self, Cast};
use crate::thumbnail::Thumbnail;
use crate::win::is_windows_11;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_2DAFFINETRANSFORM_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_2DAFFINETRANSFORM_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR, D2D1_BORDER_MODE_HARD};
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
use windows::core::{Error, HRESULT, Interface, PCSTR, Result, w};
use windows_numerics::Matrix3x2;

/// This computer cannot keep up with the good filter.
static HURRIED: AtomicBool = AtomicBool::new(false);

/// How long something with miniatures took to move. If it was not smooth, from then on they are made with a filter that
/// looks at fewer points.
pub fn keep_pace(frames: u32, time: Duration) {
    if is_slow(frames, time) && !HURRIED.swap(true, Relaxed) {
        log!("{frames} frames in {} ms: miniatures with a simpler filter", time.as_millis());
    }
}

/// A single slow frame says nothing: something else may have been the reason.
fn is_slow(frames: u32, time: Duration) -> bool {
    frames >= 12 && time / frames > Duration::from_millis(26)
}

/// The curve of the corners of a miniature that is not on its way from its window, in device-independent pixels.
pub const ROUND: f32 = 6.0;

type CreatePicture = unsafe extern "system" fn(
    HWND,
    HWND,
    u32,
    *const DWM_THUMBNAIL_PROPERTIES,
    *mut core::ffi::c_void,
    *mut *mut core::ffi::c_void,
    *mut isize,
) -> HRESULT;

pub fn placed(across: f32, down: f32, (x, y): (f32, f32)) -> Matrix3x2 {
    Matrix3x2 { m11: across, m12: 0.0, m21: 0.0, m22: down, m31: x, m32: y }
}

pub fn on_top(parent: &IDCompositionVisual2, child: &IDCompositionVisual2) -> Result<()> {
    // Without a reference it is the other way round: "above" is behind all the others.
    unsafe { parent.AddVisual(child, false, None) }
}

/// The live picture of a window.
pub struct Picture {
    pub visual: IDCompositionVisual2,
    id: isize,
    /// What is seen of the window, in its pixels.
    pub size: (i32, i32),
}

impl Drop for Picture {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.id) };
    }
}

/// Makes them for one window, where they are seen.
pub struct Maker {
    glass: HWND,
    device: IDCompositionDesktopDevice,
    create: CreatePicture,
}

impl Maker {
    /// Fails where Windows cannot do it.
    pub fn new(gfx: &Gfx, glass: HWND) -> Result<Self> {
        const CREATE_PICTURE: usize = 147;
        let maker = unsafe {
            let found = GetProcAddress(GetModuleHandleW(w!("dwmapi.dll"))?, PCSTR(CREATE_PICTURE as *const u8)).ok_or_else(Error::from_thread)?;
            Self { glass, device: gfx.stage()?, create: std::mem::transmute::<unsafe extern "system" fn() -> isize, CreatePicture>(found) }
        };
        maker.picture(unsafe { GetShellWindow() }, None, None)?;
        Ok(maker)
    }

    pub fn device(&self) -> &IDCompositionDesktopDevice {
        &self.device
    }

    /// `part` is what is shown of it, in its own pixels, and `seen` the size it is made with, if not that one. None of them
    /// can change later.
    pub fn picture(&self, source: HWND, part: Option<RECT>, seen: Option<(i32, i32)>) -> Result<Picture> {
        // Asks for its depth to be respected inside the tree.
        const ENABLE_3D: u32 = 0x0400_0000;
        const FLAGS: u32 = 2;
        let whole = Thumbnail::new(self.glass, source).and_then(|t| t.size()).ok_or_else(Error::empty)?;
        let size = part.map_or(whole, |p| (p.right - p.left, p.bottom - p.top));
        let (wide, tall) = seen.unwrap_or(size);
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | ENABLE_3D | if part.is_some() { DWM_TNP_RECTSOURCE } else { 0 },
            rcSource: part.unwrap_or_default(),
            fVisible: true.into(),
            opacity: 255,
            rcDestination: RECT { left: 0, top: 0, right: wide, bottom: tall },
            ..Default::default()
        };
        let (mut raw, mut id) = (std::ptr::null_mut(), 0);
        unsafe {
            (self.create)(self.glass, source, FLAGS, &properties, self.device.as_raw(), &mut raw, &mut id).ok()?;
            if raw.is_null() {
                return Err(Error::empty());
            }
            Ok(Picture { visual: IDCompositionVisual2::from_raw(raw), id, size })
        }
    }

    /// Makes the small picture that takes the place of the other while it is turned, when it is about that size.
    fn small(&self, source: HWND, part: Option<RECT>, size: (f32, f32)) -> Result<Small> {
        const MORE: f32 = 2.0;
        let seen = ((size.0 * MORE).round().max(1.0), (size.1 * MORE).round().max(1.0));
        let picture = self.picture(source, part, Some((seen.0 as i32, seen.1 as i32)))?;
        let holder = unsafe { self.device.CreateVisual()? };
        on_top(&holder, &picture.visual)?;
        Ok(Small { holder, picture, seen })
    }

    /// For a miniature that will be turned, and then is of that size.
    pub fn refine(&self, miniature: &mut Miniature, source: HWND, part: Option<RECT>, size: (f32, f32)) -> Result<()> {
        if miniature.small.is_none() {
            let small = self.small(source, part, size)?;
            on_top(&miniature.inside, &small.holder)?;
            miniature.small = Some(small);
            miniature.seen.take();
        }
        Ok(())
    }

    /// One that is always turned, or small, only needs the picture of that size.
    pub fn miniature(&self, source: HWND, part: Option<RECT>, always: Option<(f32, f32)>) -> Result<Miniature> {
        let small = always.map(|size| self.small(source, part, size)).transpose()?;
        let picture = if small.is_none() { Some(self.picture(source, part, None)?) } else { None };
        unsafe {
            let (frame, inside, lens) = (self.device.CreateVisual()?, self.device.CreateVisual()?, self.device.CreateVisual()?);
            frame.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT)?;
            frame.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            let filter = || -> Result<IDCompositionAffineTransform2DEffect> {
                let filter = self.device.cast::<IDCompositionDevice3>()?.CreateAffineTransform2DEffect()?;
                // With more there is a halo around what stands out.
                filter.SetSharpness2(0.0)?;
                filter.SetBorderMode(D2D1_BORDER_MODE_HARD)?;
                Ok(filter)
            };
            let filter = filter().inspect_err(|e| log!("miniatures without a filter: {e}")).ok();
            let clip = self.device.CreateRectangleClip()?;
            if let Some(picture) = &picture {
                on_top(&lens, &picture.visual)?;
            }
            on_top(&inside, &lens)?;
            if let Some(small) = &small {
                on_top(&inside, &small.holder)?;
            }
            on_top(&frame, &inside)?;
            let size = small.as_ref().map(|s| &s.picture).or(picture.as_ref()).map_or((1, 1), |p| p.size);
            Ok(Miniature { frame, clip, inside, lens, filter, size, picture, small, filtered: Cell::new(false), seen: Cell::default() })
        }
    }

    /// Puts under a window of that size its shadow. It is only around it, because the window may be seen through.
    pub fn cast(&self, gfx: &Gfx, under: &IDCompositionVisual2, (w, h): (f32, f32), shadow: &Cast) -> Result<()> {
        let soft = gfx.still(&self.device, shadow.size, &shadow.pixels)?;
        let (z, (x, y)) = (shadow.zoom, shadow.corner);
        let far = (x + shadow.size.0 as f32 * z, y + shadow.size.1 as f32 * z);
        // Above, below and to the sides, in pixels of the screen.
        for part in [
            RectF { left: x, top: y, right: far.0, bottom: 0.0 },
            RectF { left: x, top: h, right: far.0, bottom: far.1 },
            RectF { left: x, top: 0.0, right: 0.0, bottom: h },
            RectF { left: w, top: 0.0, right: far.0, bottom: h },
        ] {
            unsafe {
                // The frame cuts in whole pixels, and what is inside grows.
                let (frame, inside) = (self.device.CreateVisual()?, self.device.CreateVisual()?);
                frame.SetClip2(&part)?;
                inside.SetContent(&soft)?;
                inside.SetTransform2(&placed(z, z, (x, y)))?;
                on_top(&frame, &inside)?;
                on_top(under, &frame)?;
            }
        }
        if shadow.bend > 0 {
            let side = shadow.bend as f32;
            for (pixels, at) in shadow.bends.iter().zip([(0.0, 0.0), (w - side, 0.0), (w - side, h - side), (0.0, h - side)]) {
                let bend = gfx.still(&self.device, (shadow.bend, shadow.bend), pixels)?;
                unsafe {
                    let visual = self.device.CreateVisual()?;
                    visual.SetContent(&bend)?;
                    visual.SetOffsetX2(at.0)?;
                    visual.SetOffsetY2(at.1)?;
                    on_top(under, &visual)?;
                }
            }
        }
        Ok(())
    }
}

/// How much of the small picture is seen over the true one, when it is `stretch` times as large as it was made. It takes
/// its place little by little, and never when it would have to be stretched much: it would be blurred.
fn share_of_small(stretch: f32) -> f32 {
    ((1.5 - stretch) / 0.5).clamp(0.0, 1.0)
}

/// How one is seen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub size: (f32, f32),
    /// The curve of its corners.
    pub round: f32,
    /// How much of the line that Windows draws around a window is left out, from 0 to 1. In a small one it would be seen
    /// in pieces.
    pub trim: f32,
    /// It is at an angle.
    pub turned: bool,
}

struct Small {
    holder: IDCompositionVisual2,
    picture: Picture,
    /// The size it was made with.
    seen: (f32, f32),
}

/// A window made small, from the corner of [`Miniature::frame`].
pub struct Miniature {
    /// What cuts the corners.
    pub frame: IDCompositionVisual2,
    clip: IDCompositionRectangleClip,
    inside: IDCompositionVisual2,
    lens: IDCompositionVisual2,
    filter: Option<IDCompositionAffineTransform2DEffect>,
    /// Of the window, in pixels.
    size: (i32, i32),
    picture: Option<Picture>,
    small: Option<Small>,
    filtered: Cell<bool>,
    seen: Cell<Shape>,
}

impl Miniature {
    /// Of the window, in pixels.
    pub fn full(&self) -> (f32, f32) {
        (self.size.0 as f32, self.size.1 as f32)
    }

    /// Shows another picture of the same window. One keeps the size it was made with, and stretches what it shows.
    pub fn renew(&mut self, picture: Picture) -> Result<()> {
        on_top(&self.lens, &picture.visual)?;
        self.size = picture.size;
        if let Some(old) = self.picture.replace(picture) {
            unsafe { self.lens.RemoveVisual(&old.visual)? };
        }
        if let Some(small) = self.small.take() {
            unsafe { self.inside.RemoveVisual(&small.holder)? };
        }
        self.seen.take();
        Ok(())
    }

    pub fn shape(&self, shape: Shape) {
        if self.seen.replace(shape) != shape
            && let Err(e) = self.set(&shape)
        {
            log!("miniature: {e}");
        }
    }

    fn set(&self, shape: &Shape) -> Result<()> {
        let (full, size) = (self.full(), (shape.size.0.max(1.0), shape.size.1.max(1.0)));
        let out = shape.trim;
        let (wide, tall) = (size.0 + 2.0 * out, size.1 + 2.0 * out);
        let (across, down) = (wide / full.0, tall / full.1);
        unsafe {
            self.inside.SetTransform2(&placed(1.0, 1.0, (-out, -out)))?;
            if let Some(small) = &self.small {
                let much = match () {
                    _ if self.picture.is_none() => 1.0,
                    _ if shape.turned => share_of_small(wide / small.seen.0),
                    _ => 0.0,
                };
                small.holder.SetTransform2(&placed(wide / small.seen.0, tall / small.seen.1, (0.0, 0.0)))?;
                small.holder.cast::<IDCompositionVisual3>()?.SetOpacity2(much)?;
            }
            // In its true size there is nothing to choose.
            let filter = self.filter.as_ref().filter(|_| !shape.turned && self.picture.is_some() && (across < 0.98 || down < 0.98));
            if let Some(filter) = filter {
                filter.SetInterpolationMode(if HURRIED.load(Relaxed) {
                    D2D1_2DAFFINETRANSFORM_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR
                } else {
                    D2D1_2DAFFINETRANSFORM_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
                })?;
                filter.SetTransformMatrix(&placed(across, down, (0.0, 0.0)))?;
            }
            if self.filtered.replace(filter.is_some()) != filter.is_some() {
                match filter {
                    Some(filter) => self.lens.SetEffect(filter)?,
                    None => self.lens.SetEffect(None)?,
                }
            }
            self.lens.SetTransform2(&if filter.is_some() { placed(1.0, 1.0, (0.0, 0.0)) } else { placed(across, down, (0.0, 0.0)) })?;
            if out <= 0.0 && shape.round <= 0.0 {
                return self.frame.SetClip(None);
            }
            let (c, round) = (&self.clip, shape.round.min(size.0 / 2.0).min(size.1 / 2.0));
            c.SetLeft2(0.0)?;
            c.SetTop2(0.0)?;
            c.SetRight2(size.0)?;
            c.SetBottom2(size.1)?;
            c.SetTopLeftRadiusX2(round)?;
            c.SetTopLeftRadiusY2(round)?;
            c.SetTopRightRadiusX2(round)?;
            c.SetTopRightRadiusY2(round)?;
            c.SetBottomLeftRadiusX2(round)?;
            c.SetBottomLeftRadiusY2(round)?;
            c.SetBottomRightRadiusX2(round)?;
            c.SetBottomRightRadiusY2(round)?;
            self.frame.SetClip(c)
        }
    }
}

/// Windows makes the shadow of windows with a dark title darker.
pub fn has_dark_title(hwnd: HWND) -> bool {
    let mut dark = 0i32;
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw mut dark).cast(), 4) }.is_ok() && dark != 0
}

/// The largest one with the shape of a window that fits in `r`, in whole pixels.
fn fitted(full: (f32, f32), r: RectF) -> RectF {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let zoom = (w / full.0.max(1.0)).min(h / full.1.max(1.0));
    let near = |seen: f32, room: f32| if (room - seen).abs() < 1.5 { room } else { seen }.round().max(1.0);
    let (wide, tall) = (near(full.0 * zoom, w), near(full.1 * zoom, h));
    rect((r.left + (w - wide) / 2.0).round(), (r.top + (h - tall) / 2.0).round(), wide, tall)
}

struct Shown {
    source: HWND,
    r: RectF,
    holder: IDCompositionVisual2,
    miniature: Miniature,
}

/// What a small window draws, with miniatures of others over it.
pub struct Stand {
    pub surface: Surface,
    hwnd: HWND,
    tree: Option<(Maker, IDCompositionTarget, IDCompositionVisual2)>,
    shown: RefCell<Vec<Shown>>,
    plain: RefCell<Vec<Thumbnail>>,
}

impl Stand {
    /// The window needs `WS_EX_NOREDIRECTIONBITMAP`.
    pub fn new(gfx: &Gfx, hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        let detached = Surface::detached(gfx, width, height, true)?;
        let make = || -> Result<_> {
            let maker = Maker::new(gfx, hwnd)?;
            unsafe {
                let target = maker.device.CreateTargetForHwnd(hwnd, true)?;
                let (root, drawn) = (maker.device.CreateVisual()?, maker.device.CreateVisual()?);
                drawn.SetContent(detached.content())?;
                on_top(&root, &drawn)?;
                target.SetRoot(&root)?;
                maker.device.Commit()?;
                Ok((maker, target, root))
            }
        };
        let (surface, tree) = match make() {
            Ok(tree) => (detached, Some(tree)),
            Err(e) => {
                log!("plain miniatures: {e}");
                (Surface::new(gfx, hwnd, width, height, true)?, None)
            }
        };
        Ok(Self { surface, hwnd, tree, shown: RefCell::default(), plain: RefCell::default() })
    }

    /// Shows these windows, each one in its place, and no others. Those that were already here stay: a new one takes a
    /// moment to have something in it. Says which ones there is a picture of.
    pub fn show(&self, gfx: &Gfx, scale: f32, windows: &[(HWND, RectF)]) -> Vec<bool> {
        let Some((maker, _, root)) = &self.tree else {
            let made: Vec<Option<Thumbnail>> = windows.iter().map(|(source, _)| Thumbnail::new(self.hwnd, *source)).collect();
            made.iter().zip(windows).for_each(|(t, (_, r))| t.iter().for_each(|t| t.place(*r)));
            let there = made.iter().map(Option::is_some).collect();
            self.plain.replace(made.into_iter().flatten().collect());
            return there;
        };
        let mut before = self.shown.take();
        let mut now = Vec::new();
        let there = windows.iter().map(|(source, r)| {
            let old = before.iter().position(|s| s.source == *source && s.r.right - s.r.left == r.right - r.left && s.r.bottom - s.r.top == r.bottom - r.top);
            let one = match old.map(|at| before.swap_remove(at)) {
                Some(old) => old.moved(*r),
                None => Shown::new(maker, gfx, root, *source, *r, scale),
            };
            one.inspect_err(|e| log!("miniature: {e}")).map(|one| now.push(one)).is_ok()
        });
        let there: Vec<bool> = there.collect();
        for gone in &before {
            let _ = unsafe { root.RemoveVisual(&gone.holder) };
        }
        self.shown.replace(now);
        if let Err(e) = unsafe { maker.device.Commit() } {
            log!("miniatures: {e}");
        }
        there
    }
}

impl Shown {
    fn new(maker: &Maker, gfx: &Gfx, root: &IDCompositionVisual2, source: HWND, r: RectF, scale: f32) -> Result<Self> {
        let miniature = maker.miniature(source, None, None)?;
        let place = fitted(miniature.full(), r);
        let size = (place.right - place.left, place.bottom - place.top);
        // Windows 10 leaves the corners of its windows square.
        let round = if is_windows_11() { ROUND * scale } else { 0.0 };
        miniature.shape(Shape { size, round, trim: 1.0, turned: false });
        let (holder, under) = unsafe { (maker.device.CreateVisual()?, maker.device.CreateVisual()?) };
        // As if it was a window of that size, with corners like those of the miniature.
        maker.cast(gfx, &under, size, &shadow::of_window(size, scale * ROUND / 8.0, has_dark_title(source)))?;
        on_top(&holder, &under)?;
        on_top(&holder, &miniature.frame)?;
        let shown = Self { source, r, holder, miniature }.moved(r)?;
        on_top(root, &shown.holder)?;
        Ok(shown)
    }

    fn moved(self, r: RectF) -> Result<Self> {
        let place = fitted(self.miniature.full(), r);
        unsafe {
            self.holder.SetOffsetX2(place.left)?;
            self.holder.SetOffsetY2(place.top)?;
        }
        Ok(Self { r, ..self })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_movement_that_is_really_slow_changes_the_filter() {
        let time = Duration::from_millis;
        assert!(!is_slow(42, time(637)) && !is_slow(5, time(500)) && !is_slow(20, time(20 * 17 + 150)));
        assert!(is_slow(20, time(700)));
    }

    #[test]
    fn a_small_picture_is_not_stretched_over_the_good_one() {
        // At the side it is seen at half of what it was made with.
        assert_eq!((share_of_small(0.5), share_of_small(1.0)), (1.0, 1.0));
        // In the overview the same window is much larger.
        assert_eq!((share_of_small(1.5), share_of_small(2.4)), (0.0, 0.0));
        assert!((0.4..0.6).contains(&share_of_small(1.25)));
    }

    #[test]
    fn a_miniature_keeps_the_shape_of_its_window() {
        // A place made for it is filled, whatever the decimals.
        assert_eq!(fitted((1920.0, 1080.0), rect(10.0, 20.0, 235.0, 132.0)), rect(10.0, 20.0, 235.0, 132.0));
        // One that is too tall or too wide stays in the middle, without being stretched.
        assert_eq!(fitted((400.0, 1600.0), rect(0.0, 0.0, 120.0, 200.0)), rect(35.0, 0.0, 50.0, 200.0));
        assert_eq!(fitted((3000.0, 300.0), rect(0.0, 0.0, 480.0, 200.0)), rect(0.0, 76.0, 480.0, 48.0));
    }
}
