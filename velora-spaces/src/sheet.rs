//! The screen as one sheet: the desktop, the shadow of each window and the window, in their order, put together by
//! the graphics card. Moving a space is moving one visual, and everything on it goes together.
//!
//! Where Windows cannot do what [`velora_core::miniature`] asks for, [`crate::stage`] shows plain thumbnails, which
//! cannot have anything between them.

use std::cell::Cell;
use std::collections::HashMap;
use velora_core::gfx::{Gfx, RectF, Surface};
use velora_core::miniature::{Maker, Miniature, Picture, Shape, on_top, placed};
use velora_core::shadow::Cast;
use velora_core::theme::Color;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::DirectComposition::*;
use windows::core::{Error, Interface, Result};
use windows_numerics::Matrix4x4;

/// How a window is seen while it waits at the side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub r: RectF,
    /// How much it is turned towards the middle of the screen, from 0 to 1, as a picture on the wall at the left.
    pub turn: f32,
    pub opacity: f32,
    /// The curve of its corners, in pixels of the screen.
    pub round: f32,
}

/// Of each window that is at the side, by its handle and on screen. The others are in their place.
pub type Poses = HashMap<crate::model::Id, Pose>;

/// A window on the sheet with its shadow.
pub struct Card {
    holder: IDCompositionVisual2,
    shadow: IDCompositionVisual2,
    /// The size of the window that the shadow was made for.
    casts: Cell<(f32, f32)>,
    miniature: Miniature,
    layer: IDCompositionVisual2,
    /// What turns it, and whether it was turned the last time.
    depth: (IDCompositionEffectGroup, IDCompositionMatrixTransform3D),
    turned: Cell<bool>,
}

/// From the pixels of a card of that size to a pose. The side that is nearer is seen larger.
fn turned(size: (f32, f32), r: &RectF, turn: f32) -> Matrix4x4 {
    const ANGLE: f32 = 0.42;
    /// From where it is looked at, in times its width.
    const FAR: f32 = 2.6;
    let (w, h) = ((r.right - r.left).max(1.0), (r.bottom - r.top).max(1.0));
    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (sin, cos) = (ANGLE * turn).sin_cos();
    let (across, down, deep) = (w / size.0, h / size.1, sin / (FAR * w));
    let middle = 1.0 - w / 2.0 * deep;
    Matrix4x4 {
        m11: across * cos + x * across * deep,
        m12: y * across * deep,
        m13: 0.0,
        m14: across * deep,
        m21: 0.0,
        m22: down,
        m23: 0.0,
        m24: 0.0,
        m31: 0.0,
        m32: 0.0,
        m33: 1.0,
        m34: 0.0,
        m41: -w / 2.0 * cos + x * middle,
        m42: -h / 2.0 + y * middle,
        m43: 0.0,
        m44: middle,
    }
}

impl Card {
    /// Shows the same window as it is now.
    pub fn renew(&mut self, sheet: &Sheet, source: HWND, part: Option<RECT>) -> Result<()> {
        self.miniature.renew(sheet.maker.picture(source, part, None)?)
    }

    /// How much of its shadow there is.
    pub fn shade(&self, much: f32) {
        let _ = unsafe { self.shadow.cast::<IDCompositionVisual3>().and_then(|v| v.SetOpacity2(much)) };
    }

    pub fn pose(&self, pose: &Pose) {
        /// With less than this nobody sees that it is turned, and one that is straight can have the good filter.
        const STRAIGHT: f32 = 0.02;
        let (r, turn) = (&pose.r, if pose.turn < STRAIGHT { 0.0 } else { pose.turn });
        let size = ((r.right - r.left).max(1.0), (r.bottom - r.top).max(1.0));
        let full = self.miniature.full();
        // In its true size it has to be like the window, and also while it only gets narrower or wider.
        let zoom = (size.0 / full.0).max(size.1 / full.1);
        let trim = ((1.0 - zoom) / 0.2).clamp(0.0, 1.0);
        self.miniature.shape(Shape { size, round: pose.round, trim, turned: turn > 0.0 });
        let casts = self.casts.get();
        let place = || -> Result<()> {
            let holder: IDCompositionVisual3 = self.holder.cast()?;
            unsafe {
                self.shadow.SetTransform2(&placed(size.0 / casts.0, size.1 / casts.1, (0.0, 0.0)))?;
                // The two ways to place a visual add up.
                if turn <= 0.0 {
                    if self.turned.replace(false) {
                        self.holder.SetEffect(None)?;
                    }
                    self.holder.SetTransform2(&placed(1.0, 1.0, (r.left, r.top)))?;
                    return holder.SetOpacity2(pose.opacity);
                }
                let (group, matrix) = &self.depth;
                matrix.SetMatrix(&turned(size, r, turn))?;
                group.SetOpacity2(pose.opacity)?;
                if !self.turned.replace(true) {
                    self.holder.SetTransform2(&placed(1.0, 1.0, (0.0, 0.0)))?;
                    holder.SetOpacity2(1.0)?;
                    self.holder.SetEffect(group)?;
                }
                Ok(())
            }
        };
        if let Err(e) = place() {
            velora_core::log!("card: {e}");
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
    holder: IDCompositionVisual2,
    _miniature: Miniature,
}

impl Small {
    pub fn show(&self, on: bool) {
        let _ = unsafe { self.holder.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(on)) };
    }
}

/// The line around the window that is chosen. It goes over the windows and their shadows, and always has the same
/// thickness: four corners with their curve, and four sides that stretch.
struct Ring {
    holder: IDCompositionVisual2,
    corners: [IDCompositionVisual2; 4],
    sides: [IDCompositionVisual2; 4],
    /// What the corners were made for.
    look: Cell<Option<Look>>,
}

/// How the line around a window is.
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    /// Of the corners of the window, as it is seen.
    pub radius: f32,
    /// In whole pixels.
    pub thick: f32,
    pub color: Color,
}

/// Pixels of the line that are over the window, so that nothing is seen between them.
const OVER: f32 = 2.0;

impl Look {
    fn outer(&self) -> f32 {
        (self.radius - OVER).max(0.0) + self.thick
    }

    /// Side of the squares of the corners.
    fn side(&self) -> u32 {
        self.outer().ceil() as u32
    }

    /// How much of the line there is in a pixel of the top left corner.
    fn covers(&self, x: u32, y: u32) -> f32 {
        let outer = self.outer();
        let away = |at: u32| (outer - at as f32 - 0.5).max(0.0);
        let far = away(x).hypot(away(y));
        let inner = outer - self.thick;
        let inside = if inner > 0.0 { (far - inner + 0.5).clamp(0.0, 1.0) } else { 1.0 };
        (outer - far + 0.5).clamp(0.0, 1.0) * inside
    }

    fn pixel(&self, much: f32) -> u32 {
        let c = self.color;
        let byte = |v: f32| (v * c.a * much * 255.0).round() as u32;
        byte(1.0) << 24 | byte(c.r) << 16 | byte(c.g) << 8 | byte(c.b)
    }

    /// The four corners, from the top left one and clockwise.
    fn corners(&self) -> [Vec<u32>; 4] {
        let side = self.side();
        let last = side - 1;
        [(false, false), (true, false), (true, true), (false, true)].map(|(right, below)| {
            let turned = |at: u32, turn: bool| if turn { last - at } else { at };
            (0..side * side).map(|i| self.pixel(self.covers(turned(i % side, right), turned(i / side, below)))).collect()
        })
    }
}

pub struct Sheet {
    maker: Maker,
    _target: IDCompositionTarget,
    root: IDCompositionVisual2,
    /// One for each monitor, that shows nothing out of it.
    backs: Vec<(IDCompositionVisual2, Option<Back>)>,
    layers: Vec<IDCompositionVisual2>,
    ring: Ring,
    /// The pictures of the spaces: all those of a monitor, and then all those of the next one.
    tiles: Vec<IDCompositionVisual2>,
    /// For what the user holds.
    top: IDCompositionVisual2,
}

impl Sheet {
    /// `drawn` goes between the desktop and the windows, or over everything if `over`. `monitors` in coordinates of the glass, each one with the
    /// pictures of `spaces`.
    pub fn new(gfx: &Gfx, glass: HWND, drawn: &Surface, over: bool, monitors: &[RectF], spaces: usize) -> Result<Self> {
        let maker = Maker::new(gfx, glass)?;
        unsafe {
            let device = maker.device();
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
            let tiles = (0..monitors.len() * spaces).map(|_| device.CreateVisual()).collect::<Result<Vec<_>>>()?;
            let (middle, top) = (device.CreateVisual()?, device.CreateVisual()?);
            middle.SetContent(drawn.content())?;
            let four = || -> Result<[IDCompositionVisual2; 4]> {
                Ok([device.CreateVisual()?, device.CreateVisual()?, device.CreateVisual()?, device.CreateVisual()?])
            };
            let ring = Ring { holder: device.CreateVisual()?, corners: four()?, sides: four()?, look: Cell::default() };
            for visual in ring.sides.iter().chain(&ring.corners) {
                on_top(&ring.holder, visual)?;
            }
            let (below, above) = if over { (None, Some(&middle)) } else { (Some(&middle), None) };
            for visual in backs.iter().map(|b| &b.0).chain(below).chain(&layers).chain([&ring.holder]).chain(&tiles).chain([&top]).chain(above) {
                on_top(&root, visual)?;
            }
            Ok(Self { _target: target, root, backs, layers, ring, tiles, top, maker })
        }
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
                let (turn, picture) = (unsafe { self.maker.device().CreateVisual()? }, self.maker.picture(desktop, None, None)?);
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

    /// Puts a window on top of those already on its monitor, or above everything without one. `small` is how large it is
    /// when it will never be seen in its true size.
    pub fn add(&self, source: HWND, part: Option<RECT>, monitor: Option<usize>, small: Option<(f32, f32)>) -> Result<Card> {
        let layer = monitor.map_or(Some(&self.top), |m| self.layers.get(m).or(self.layers.first())).ok_or_else(Error::empty)?.clone();
        let miniature = self.maker.miniature(source, part, small)?;
        let device = self.maker.device();
        unsafe {
            let (holder, shadow) = (device.CreateVisual()?, device.CreateVisual()?);
            on_top(&holder, &shadow)?;
            on_top(&holder, &miniature.frame)?;
            on_top(&layer, &holder)?;
            let depth = (device.CreateEffectGroup()?, device.CreateMatrixTransform3D()?);
            depth.0.SetTransform3D(&depth.1)?;
            Ok(Card { holder, shadow, casts: Cell::new(miniature.full()), miniature, layer, depth, turned: Cell::new(false) })
        }
    }

    /// For a card that is on its way to the side, or comes from it, where it is of that size.
    pub fn refine(&self, card: &mut Card, source: HWND, part: Option<RECT>, size: (f32, f32)) -> Result<()> {
        self.maker.refine(&mut card.miniature, source, part, size)
    }

    /// Puts a card that [`Sheet::clear`] took out on top of those already on a monitor, with the picture it had.
    pub fn put_back(&self, card: &mut Card, monitor: Option<usize>) {
        card.raise(monitor.map_or(Some(&self.top), |m| self.layers.get(m).or(self.layers.first())));
    }

    /// The same with a small one, on the picture of a space.
    pub fn put_back_small(&self, small: &Small, tile: usize) {
        if let Some(tile) = self.tiles.get(tile) {
            let _ = on_top(tile, &small.holder);
        }
    }

    /// Gives a card its shadow, or another one, made for a window of that size.
    pub fn cast(&self, gfx: &Gfx, card: &Card, size: (f32, f32), shadow: Option<&Cast>) -> Result<()> {
        unsafe { card.shadow.RemoveAllVisuals()? };
        card.casts.set(size);
        shadow.map_or(Ok(()), |shadow| self.maker.cast(gfx, &card.shadow, size, shadow))
    }

    /// Where the user holds it, above everything.
    pub fn lift(&self, card: &mut Card) {
        card.raise(Some(&self.top));
    }

    /// `r` is its place, from the corner of the picture of its space, and `shadow` that of the window in its true size,
    /// which comes with it.
    #[allow(clippy::too_many_arguments)]
    pub fn add_small(&self, gfx: &Gfx, source: HWND, part: Option<RECT>, tile: usize, r: RectF, round: f32, shadow: Option<((f32, f32), &Cast)>) -> Result<Small> {
        let tile = self.tiles.get(tile).ok_or_else(Error::empty)?;
        let miniature = self.maker.miniature(source, part, None)?;
        miniature.shape(Shape { size: (r.right - r.left, r.bottom - r.top), round, trim: 1.0, turned: false });
        let holder = unsafe { self.maker.device().CreateVisual()? };
        unsafe {
            holder.SetOffsetX2(r.left)?;
            holder.SetOffsetY2(r.top)?;
        }
        if let Some((size, shadow)) = shadow {
            let under = unsafe { self.maker.device().CreateVisual()? };
            self.maker.cast(gfx, &under, size, shadow)?;
            unsafe { under.SetTransform2(&placed((r.right - r.left) / size.0, (r.bottom - r.top) / size.1, (0.0, 0.0)))? };
            on_top(&holder, &under)?;
        }
        on_top(&holder, &miniature.frame)?;
        on_top(tile, &holder)?;
        Ok(Small { holder, _miniature: miniature })
    }

    /// Where the picture of a space is, or nowhere, and the corner its windows are counted from.
    pub fn place_tile(&self, tile: usize, place: Option<(RectF, (f32, f32))>) {
        let Some(tile) = self.tiles.get(tile) else { return };
        unsafe {
            if let Some((r, (x, y))) = place {
                let _ = tile.SetClip2(&RectF { left: r.left - x, top: r.top - y, right: r.right - x, bottom: r.bottom - y });
                let _ = tile.SetOffsetX2(x);
                let _ = tile.SetOffsetY2(y);
            }
            let _ = tile.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(place.is_some()));
        }
    }

    /// The line around a window that is seen at `r`, or none.
    pub fn surround(&self, gfx: &Gfx, window: Option<(RectF, Look)>, opacity: f32) {
        let ring = &self.ring;
        let place = || -> Result<()> {
            let holder: IDCompositionVisual3 = ring.holder.cast()?;
            unsafe { holder.SetVisible(window.is_some())? };
            let Some((r, look)) = window else { return Ok(()) };
            let side = look.side();
            if ring.look.replace(None) != Some(look) {
                for (visual, pixels) in ring.corners.iter().zip(look.corners()) {
                    unsafe { visual.SetContent(&gfx.still(self.maker.device(), (side, side), &pixels)?)? };
                }
                let plain = gfx.still(self.maker.device(), (4, 4), &[look.pixel(1.0); 16])?;
                for visual in &ring.sides {
                    unsafe { visual.SetContent(&plain)? };
                }
            }
            ring.look.set(Some(look));
            let (thick, out, side) = (look.thick, look.thick - OVER, side as f32);
            let (left, top, right, bottom) = (r.left.round() - out, r.top.round() - out, r.right.round() + out, r.bottom.round() + out);
            unsafe {
                holder.SetOpacity2(opacity)?;
                for (visual, (x, y)) in ring.corners.iter().zip([(left, top), (right - side, top), (right - side, bottom - side), (left, bottom - side)]) {
                    visual.SetOffsetX2(x)?;
                    visual.SetOffsetY2(y)?;
                }
                let (across, down) = ((right - left - 2.0 * side).max(0.0), (bottom - top - 2.0 * side).max(0.0));
                for (visual, (x, y, w, h)) in ring.sides.iter().zip([
                    (left + side, top, across, thick),
                    (left + side, bottom - thick, across, thick),
                    (left, top + side, thick, down),
                    (right - thick, top + side, thick, down),
                ]) {
                    visual.SetTransform2(&placed(w / 4.0, h / 4.0, (x, y)))?;
                }
            }
            Ok(())
        };
        if let Err(e) = place() {
            velora_core::log!("line around a window: {e}");
        }
    }

    /// Everything as one, to a side.
    pub fn slide(&self, x: f32) {
        let _ = unsafe { self.root.SetOffsetX2(x) };
    }

    /// Everything as one, to let what is behind be seen.
    pub fn fade(&self, opacity: f32) {
        let _ = unsafe { self.root.cast::<IDCompositionVisual3>().and_then(|v| v.SetOpacity2(opacity)) };
    }

    pub fn commit(&self) {
        if let Err(e) = unsafe { self.maker.device().Commit() } {
            velora_core::log!("sheet: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_picture_is_larger_on_the_side_that_is_near() {
        let r = RectF { left: 100.0, top: 200.0, right: 260.0, bottom: 300.0 };
        let at = |turn: f32, x: f32, y: f32| {
            let m = turned((1600.0, 1000.0), &r, turn);
            let w = x * m.m14 + y * m.m24 + m.m44;
            ((x * m.m11 + y * m.m21 + m.m41) / w, (x * m.m12 + y * m.m22 + m.m42) / w)
        };
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02;
        // Straight, it is where it has to be.
        assert!(near(at(0.0, 0.0, 0.0), (100.0, 200.0)) && near(at(0.0, 1600.0, 1000.0), (260.0, 300.0)));
        // Turned, its middle does not move and its left side is the tall one.
        assert!(near(at(1.0, 800.0, 500.0), (180.0, 250.0)));
        let tall = |x| at(1.0, x, 1000.0).1 - at(1.0, x, 0.0).1;
        assert!(tall(0.0) > 105.0 && tall(1600.0) < 95.0, "{} {}", tall(0.0), tall(1600.0));
        assert!(at(1.0, 1600.0, 0.0).0 < 260.0 && at(1.0, 0.0, 0.0).0 > 95.0);
    }

    #[test]
    fn the_line_has_the_same_thickness_everywhere() {
        for radius in [0.0, 3.4, 7.6, 12.0] {
            let look = Look { radius, thick: 4.0, color: Color::rgb(255, 255, 255) };
            let side = look.side();
            // Along the last row and the last column it is a straight line.
            let along: f32 = (0..side).map(|i| look.covers(side - 1, i)).sum();
            let down: f32 = (0..side).map(|i| look.covers(i, side - 1)).sum();
            assert!((along - 4.0).abs() < 0.3 && (along - down).abs() < 0.001, "{radius}: {along} {down}");
            // And across the curve, going from its centre at forty-five degrees.
            let outer = look.outer();
            let steps = 400;
            let across: f32 = (0..steps)
                .map(|i| {
                    let far = i as f32 / steps as f32 * (outer + 2.0);
                    let at = outer - far * std::f32::consts::FRAC_1_SQRT_2;
                    if at < 0.0 { 0.0 } else { look.covers(at as u32, at as u32) * (outer + 2.0) / steps as f32 }
                })
                .sum();
            assert!((across - 4.0).abs() < 0.9, "{radius}: {across}");
            let corners = look.corners();
            assert_eq!(corners[0][1], corners[1][side as usize - 2]);
            assert_eq!(corners[0][side as usize], corners[3][(side * (side - 2)) as usize]);
        }
    }
}
