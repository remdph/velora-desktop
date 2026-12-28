//! Live pictures of other windows, drawn by Windows on top of one of ours.

use crate::gfx::RectF;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::*;

pub struct Thumbnail(isize);

impl Thumbnail {
    /// The later it is created, the higher it is drawn.
    pub fn new(panel: HWND, source: HWND) -> Option<Self> {
        unsafe { DwmRegisterThumbnail(panel, source) }.ok().map(Self)
    }

    /// Width and height of the window, in pixels.
    pub fn size(&self) -> Option<(i32, i32)> {
        let size = unsafe { DwmQueryThumbnailSourceSize(self.0) }.ok()?;
        (size.cx > 0 && size.cy > 0).then_some((size.cx, size.cy))
    }

    /// Width divided by height.
    pub fn aspect(&self) -> Option<f32> {
        self.size().map(|(w, h)| w as f32 / h as f32)
    }

    pub fn place(&self, r: RectF) {
        self.show(r, 1.0);
    }

    pub fn show(&self, r: RectF, opacity: f32) {
        self.update(DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: RECT {
                left: r.left.round() as i32,
                top: r.top.round() as i32,
                right: r.right.round() as i32,
                bottom: r.bottom.round() as i32,
            },
            opacity: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
            fVisible: true.into(),
            ..Default::default()
        });
    }

    /// Only the part inside `clip`, such as a monitor. `size` is that of the window, in pixels.
    pub fn show_within(&self, r: RectF, clip: RectF, size: (i32, i32), opacity: f32) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let seen = RectF { left: r.left.max(clip.left), top: r.top.max(clip.top), right: r.right.min(clip.right), bottom: r.bottom.min(clip.bottom) };
        if w < 1.0 || h < 1.0 || seen.right - seen.left < 1.0 || seen.bottom - seen.top < 1.0 || opacity <= 0.0 {
            return self.hide();
        }
        let pixels = |r: RectF| RECT { left: r.left.round() as i32, top: r.top.round() as i32, right: r.right.round() as i32, bottom: r.bottom.round() as i32 };
        let (across, down) = (size.0 as f32 / w, size.1 as f32 / h);
        let source = RectF {
            left: (seen.left - r.left) * across,
            top: (seen.top - r.top) * down,
            right: (seen.right - r.left) * across,
            bottom: (seen.bottom - r.top) * down,
        };
        self.update(DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: pixels(seen),
            rcSource: pixels(source),
            opacity: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
            fVisible: true.into(),
            ..Default::default()
        });
    }

    pub fn hide(&self) {
        self.update(DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE, ..Default::default() });
    }

    fn update(&self, properties: DWM_THUMBNAIL_PROPERTIES) {
        let _ = unsafe { DwmUpdateThumbnailProperties(self.0, &properties) };
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.0) };
    }
}
