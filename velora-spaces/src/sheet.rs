//! The screen as one sheet: the desktop, the shadow of each window and the window, in their order, put together by
//! the graphics card. Moving a space is moving one visual, and everything on it goes together.
//!
//! The pictures come from a function of DWM without public description, the one behind the previews of Windows
//! itself. Where it is missing, [`crate::stage`] shows plain thumbnails, which cannot have anything between them.

use velora_core::gfx::{Gfx, RectF, Surface};
use velora_core::shadow::Cast;
use velora_core::thumbnail::Thumbnail;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::core::{Error, HRESULT, Interface, PCSTR, Result, w};
use windows_numerics::Matrix3x2;

type CreatePicture = unsafe extern "system" fn(
    HWND,
    HWND,
    u32,
    *const DWM_THUMBNAIL_PROPERTIES,
    *mut core::ffi::c_void,
    *mut *mut core::ffi::c_void,
    *mut isize,
) -> HRESULT;

/// The live picture of a window, as a visual.
pub struct Picture {
    visual: IDCompositionVisual2,
    id: isize,
    /// Of the window, in pixels.
    pub size: (i32, i32),
}

impl Drop for Picture {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.id) };
    }
}

/// A window on the sheet with its shadow.
pub struct Card {
    holder: IDCompositionVisual2,
    shadow: IDCompositionVisual2,
    picture: Picture,
    layer: IDCompositionVisual2,
}

impl Card {
    /// Shows the same window as it is now. A picture keeps the size it was made with, and stretches what it shows.
    pub fn renew(&mut self, sheet: &Sheet, source: HWND, part: Option<RECT>) -> Result<()> {
        let picture = sheet.picture(source, part, None)?;
        on_top(&self.holder, &picture.visual)?;
        unsafe { self.holder.RemoveVisual(&self.picture.visual)? };
        self.picture = picture;
        Ok(())
    }

    pub fn place(&self, r: RectF, opacity: f32) {
        let (w, h) = (self.picture.size.0 as f32, self.picture.size.1 as f32);
        let matrix = placed((r.right - r.left) / w, (r.bottom - r.top) / h, (r.left, r.top));
        unsafe {
            let _ = self.holder.SetTransform2(&matrix);
            let _ = self.holder.cast::<IDCompositionVisual3>().and_then(|v| v.SetOpacity2(opacity));
        }
    }

    pub fn take_off(&self) {
        let _ = unsafe { self.layer.RemoveVisual(&self.holder) };
    }

    /// Above everything on `layer`.
    pub fn raise(&mut self, layer: Option<&IDCompositionVisual2>) {
        unsafe {
            let _ = self.layer.RemoveVisual(&self.holder);
            if let Some(layer) = layer {
                self.layer = layer.clone();
            }
            let _ = self.layer.AddVisual(&self.holder, false, None);
        }
    }
}

/// The desktop in the back of one monitor, twice: while a space goes, another comes.
struct Back {
    turns: [IDCompositionVisual2; 2],
    _pictures: [Picture; 2],
}

/// Small windows on the picture of a space.
pub struct Small {
    /// The one of the picture belongs to DWM, and does not hide.
    holder: IDCompositionVisual2,
    _picture: Picture,
}

impl Small {
    pub fn show(&self, on: bool) {
        let _ = unsafe { self.holder.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(on)) };
    }
}

pub struct Sheet {
    glass: HWND,
    device: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    root: IDCompositionVisual2,
    /// One for each monitor, that shows nothing out of it.
    backs: Vec<(IDCompositionVisual2, Option<Back>)>,
    layers: Vec<IDCompositionVisual2>,
    tiles: Vec<IDCompositionVisual2>,
    /// For what the user holds.
    top: IDCompositionVisual2,
    create: CreatePicture,
}

fn placed(across: f32, down: f32, (x, y): (f32, f32)) -> Matrix3x2 {
    Matrix3x2 { m11: across, m12: 0.0, m21: 0.0, m22: down, m31: x, m32: y }
}

fn on_top(parent: &IDCompositionVisual2, child: &IDCompositionVisual2) -> Result<()> {
    // Without a reference it is the other way round: "above" is behind all the others.
    unsafe { parent.AddVisual(child, false, None) }
}

impl Sheet {
    /// `drawn` goes between the desktop and the windows. `monitors` in coordinates of the glass.
    pub fn new(gfx: &Gfx, glass: HWND, drawn: &Surface, monitors: &[RectF], spaces: usize) -> Result<Self> {
        const CREATE_PICTURE: usize = 147;
        unsafe {
            let found = GetProcAddress(GetModuleHandleW(w!("dwmapi.dll"))?, PCSTR(CREATE_PICTURE as *const u8)).ok_or_else(Error::from_thread)?;
            let create: CreatePicture = std::mem::transmute(found);
            let device = gfx.stage()?;
            let target = device.CreateTargetForHwnd(glass, true)?;
            let root = device.CreateVisual()?;
            target.SetRoot(&root)?;
            let framed = |r: &RectF| -> Result<IDCompositionVisual2> {
                let visual = device.CreateVisual()?;
                visual.SetClip2(r)?;
                Ok(visual)
            };
            let backs = monitors.iter().map(|m| Ok((framed(m)?, None))).collect::<Result<Vec<_>>>()?;
            let layers = monitors.iter().map(framed).collect::<Result<Vec<_>>>()?;
            let tiles = (0..spaces).map(|_| device.CreateVisual()).collect::<Result<Vec<_>>>()?;
            let (middle, top) = (device.CreateVisual()?, device.CreateVisual()?);
            middle.SetContent(drawn.content())?;
            for visual in backs.iter().map(|b| &b.0).chain([&middle]).chain(&layers).chain(&tiles).chain([&top]) {
                on_top(&root, visual)?;
            }
            Ok(Self { glass, device, _target: target, root, backs, layers, tiles, top, create })
        }
    }

    /// `part` is what is shown of it, in its own pixels. `seen` is the size it is drawn with, if not its own: DWM makes
    /// it smaller better than a visual would. None of them can change later.
    fn picture(&self, source: HWND, part: Option<RECT>, seen: Option<(i32, i32)>) -> Result<Picture> {
        // Asks for its depth to be respected inside the tree.
        const ENABLE_3D: u32 = 0x0400_0000;
        const FLAGS: u32 = 2;
        let whole = Thumbnail::new(self.glass, source).and_then(|t| t.size()).ok_or_else(Error::empty)?;
        let size = part.map_or(whole, |p| (p.right - p.left, p.bottom - p.top));
        let (w, h) = seen.unwrap_or(size);
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | ENABLE_3D | if part.is_some() { DWM_TNP_RECTSOURCE } else { 0 },
            rcSource: part.unwrap_or_default(),
            fVisible: true.into(),
            opacity: 255,
            rcDestination: RECT { left: 0, top: 0, right: w, bottom: h },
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

    /// Whether it can really show pictures here.
    pub fn try_out(&self, source: HWND) -> Result<()> {
        self.picture(source, None, None).map(drop)
    }

    /// Takes every window out.
    pub fn clear(&self) {
        for parent in self.layers.iter().chain(&self.tiles).chain([&self.top]) {
            let _ = unsafe { parent.RemoveAllVisuals() };
        }
    }

    pub fn leave_desktop(&mut self) {
        for (parent, back) in &mut self.backs {
            let _ = unsafe { parent.RemoveAllVisuals() };
            *back = None;
        }
    }

    /// Puts the desktop at the back of every monitor.
    pub fn show_desktop(&mut self, desktop: HWND, monitors: &[RectF]) -> Result<()> {
        self.leave_desktop();
        for (i, monitor) in monitors.iter().enumerate() {
            let make = || -> Result<(IDCompositionVisual2, Picture)> {
                let (turn, picture) = (unsafe { self.device.CreateVisual()? }, self.picture(desktop, None, None)?);
                unsafe { turn.SetClip2(monitor)? };
                on_top(&turn, &picture.visual)?;
                on_top(&self.backs[i].0, &turn)?;
                Ok((turn, picture))
            };
            let ((a, pa), (b, pb)) = (make()?, make()?);
            self.backs[i].1 = Some(Back { turns: [a, b], _pictures: [pa, pb] });
        }
        Ok(())
    }

    /// How far to the side the two desktops of a monitor are. `None` when there is not one there.
    pub fn move_desktop(&self, monitor: usize, at: [Option<f32>; 2]) {
        let Some(Some(back)) = self.backs.get(monitor).map(|b| &b.1) else { return };
        for (turn, at) in back.turns.iter().zip(at) {
            unsafe {
                let _ = turn.SetOffsetX2(at.unwrap_or_default());
                let _ = turn.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(at.is_some()));
            }
        }
    }

    /// Puts a window on top of those already on its monitor, or above everything without one.
    pub fn add(&self, source: HWND, part: Option<RECT>, monitor: Option<usize>) -> Result<Card> {
        let layer = monitor.map_or(Some(&self.top), |m| self.layers.get(m).or(self.layers.first())).ok_or_else(Error::empty)?.clone();
        unsafe {
            let (holder, shadow) = (self.device.CreateVisual()?, self.device.CreateVisual()?);
            let picture = self.picture(source, part, None)?;
            on_top(&holder, &shadow)?;
            on_top(&holder, &picture.visual)?;
            on_top(&layer, &holder)?;
            Ok(Card { holder, shadow, picture, layer })
        }
    }

    /// Puts a card that [`Sheet::clear`] took out on top of those already on a monitor, with the picture it had.
    pub fn put_back(&self, card: &mut Card, monitor: Option<usize>) {
        card.raise(monitor.map_or(Some(&self.top), |m| self.layers.get(m).or(self.layers.first())));
    }

    /// The same with a small one, on the picture of a space.
    pub fn put_back_small(&self, small: &Small, space: usize) {
        if let Some(tile) = self.tiles.get(space) {
            let _ = on_top(tile, &small.holder);
        }
    }

    /// Gives a card its shadow, or another one. It is only around the window, which may be seen through.
    pub fn cast(&self, gfx: &Gfx, card: &Card, shadow: Option<&Cast>) -> Result<()> {
        unsafe { card.shadow.RemoveAllVisuals()? };
        let Some(shadow) = shadow else { return Ok(()) };
        let (w, h) = (card.picture.size.0 as f32, card.picture.size.1 as f32);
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
                on_top(&card.shadow, &frame)?;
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
                    on_top(&card.shadow, &visual)?;
                }
            }
        }
        Ok(())
    }

    /// Where the user holds it, above everything.
    pub fn lift(&self, card: &mut Card) {
        card.raise(Some(&self.top));
    }

    /// `r` is its place, from the corner of the picture of its space.
    pub fn add_small(&self, source: HWND, part: Option<RECT>, space: usize, r: RectF) -> Result<Small> {
        let tile = self.tiles.get(space).ok_or_else(Error::empty)?;
        let size = (((r.right - r.left).round() as i32).max(1), ((r.bottom - r.top).round() as i32).max(1));
        let picture = self.picture(source, part, Some(size))?;
        let holder = unsafe { self.device.CreateVisual()? };
        unsafe {
            holder.SetOffsetX2(r.left)?;
            holder.SetOffsetY2(r.top)?;
        }
        on_top(&holder, &picture.visual)?;
        on_top(tile, &holder)?;
        Ok(Small { holder, _picture: picture })
    }

    /// Where the picture of a space is, or nowhere.
    pub fn place_tile(&self, space: usize, r: Option<RectF>) {
        let Some(tile) = self.tiles.get(space) else { return };
        unsafe {
            if let Some(r) = r {
                let _ = tile.SetClip2(&RectF { left: 0.0, top: 0.0, right: r.right - r.left, bottom: r.bottom - r.top });
                let _ = tile.SetOffsetX2(r.left);
                let _ = tile.SetOffsetY2(r.top);
            }
            let _ = tile.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(r.is_some()));
        }
    }

    /// Everything as one, to let what is behind be seen.
    pub fn fade(&self, opacity: f32) {
        let _ = unsafe { self.root.cast::<IDCompositionVisual3>().and_then(|v| v.SetOpacity2(opacity)) };
    }

    pub fn commit(&self) {
        if let Err(e) = unsafe { self.device.Commit() } {
            velora_core::log!("sheet: {e}");
        }
    }
}
