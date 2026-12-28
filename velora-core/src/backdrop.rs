//! Monitors and the wallpaper as Windows would paint it on each of them.

use crate::gfx::{Bitmap, Gfx, bitmap_size, rect};
use crate::config::DesktopOptions;
use crate::reg::{self, HKCU};
use crate::wallpapers;
use crate::theme::Color;
use crate::win::{height, width};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    MONITORINFOF_PRIMARY,
};
use windows::core::{BOOL, Result};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub rect: RECT,
    pub scale: f32,
    pub primary: bool,
}

/// Every monitor, primary first.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        unsafe {
            let list = &mut *(list.0 as *mut Vec<Monitor>);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let (mut dpi, mut _dpi_y) = (96, 96);
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut _dpi_y);
                list.push(Monitor {
                    rect: info.rcMonitor,
                    scale: dpi as f32 / 96.0,
                    primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
                });
            }
            true.into()
        }
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut list as isize));
    }
    list.sort_by_key(|m| (!m.primary, m.rect.left, m.rect.top));
    list
}

pub fn bounds(monitors: &[Monitor]) -> RECT {
    monitors.iter().map(|m| m.rect).reduce(|a, b| RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }).unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq)]
enum Fit {
    Center,
    Tile,
    Stretch,
    Contain,
    Cover,
    Span,
}

/// The plain colour of Windows, behind any picture that does not cover everything.
pub fn background_color() -> Color {
    let value = reg::string(HKCU, r"Control Panel\Colors", "Background").unwrap_or_default();
    let mut parts = value.split_whitespace().filter_map(|p| p.parse::<u8>().ok());
    match (parts.next(), parts.next(), parts.next()) {
        (Some(r), Some(g), Some(b)) => Color::rgb(r, g, b),
        _ => Color::rgb(0, 0, 0),
    }
}

fn fit(options: &DesktopOptions) -> Fit {
    if options.wallpaper != wallpapers::WINDOWS {
        return match options.fit.as_str() {
            "center" => Fit::Center,
            "tile" => Fit::Tile,
            "stretch" => Fit::Stretch,
            "contain" => Fit::Contain,
            "span" => Fit::Span,
            _ => Fit::Cover,
        };
    }
    let read = |name| reg::string(HKCU, r"Control Panel\Desktop", name);
    if read("TileWallpaper").as_deref() == Some("1") {
        return Fit::Tile;
    }
    match read("WallpaperStyle").as_deref() {
        Some("0") => Fit::Center,
        Some("2") => Fit::Stretch,
        Some("6") => Fit::Contain,
        Some("22") => Fit::Span,
        _ => Fit::Cover,
    }
}

/// One wallpaper bitmap per monitor, already at native resolution.
pub fn compose(gfx: &Gfx, monitors: &[Monitor], options: &DesktopOptions) -> Result<Vec<Bitmap>> {
    let color = background_color();
    let read = |choice: &str| {
        wallpapers::find(choice).map(|picture| gfx.picture(&picture).inspect_err(|e| crate::log!("wallpaper {choice}: {e}")))
    };
    let image = match read(&options.wallpaper) {
        // Not a picture after all.
        Some(Err(_)) => read(wallpapers::INCLUDED[0].id).and_then(Result::ok),
        read => read.and_then(Result::ok),
    };
    let fit = fit(options);
    let all = bounds(monitors);
    monitors
        .iter()
        .map(|m| {
            let (w, h) = (width(&m.rect) as f32, height(&m.rect) as f32);
            gfx.offscreen(w as u32, h as u32, |canvas| {
                canvas.fill(rect(0.0, 0.0, w, h), color);
                let Some(image) = &image else { return Ok(()) };
                let (iw, ih) = bitmap_size(image);
                let covering = |w: f32, h: f32, k: f32| rect((w - iw * k) / 2.0, (h - ih * k) / 2.0, iw * k, ih * k);
                match fit {
                    Fit::Stretch => canvas.image(image, rect(0.0, 0.0, w, h), 1.0),
                    Fit::Contain => canvas.image(image, covering(w, h, (w / iw).min(h / ih)), 1.0),
                    Fit::Cover => canvas.image(image, covering(w, h, (w / iw).max(h / ih)), 1.0),
                    Fit::Center => canvas.image(image, covering(w, h, 1.0), 1.0),
                    Fit::Span => {
                        let (aw, ah) = (width(&all) as f32, height(&all) as f32);
                        let mut r = covering(aw, ah, (aw / iw).max(ah / ih));
                        let (dx, dy) = ((m.rect.left - all.left) as f32, (m.rect.top - all.top) as f32);
                        r = rect(r.left - dx, r.top - dy, r.right - r.left, r.bottom - r.top);
                        canvas.image(image, r, 1.0);
                    }
                    Fit::Tile => {
                        let mut y = 0.0;
                        while y < h {
                            let mut x = 0.0;
                            while x < w {
                                canvas.blit(image, x, y);
                                x += iw;
                            }
                            y += ih;
                        }
                    }
                }
                Ok(())
            })
        })
        .collect()
}
