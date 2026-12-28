//! The colours of a picture: lighter, warmer, stronger. The graphics card works them out, on screen and for the file.

use velora_core::gfx::{Bitmap, Gfx, Pixels, bitmap_size};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::{GUID, Result};

/// Everything goes from -1 to 1, or from 0 to 1 where less than nothing makes no sense.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    /// What becomes black, and what becomes white.
    pub black: f32,
    pub white: f32,
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub tint: f32,
    pub sepia: f32,
    pub sharpness: f32,
}

impl Default for Tone {
    fn default() -> Self {
        Self { black: 0.0, white: 1.0, exposure: 0.0, contrast: 0.0, highlights: 0.0, shadows: 0.0, saturation: 0.0, temperature: 0.0, tint: 0.0, sepia: 0.0, sharpness: 0.0 }
    }
}

/// One of the sliders: its name, how to read it and how to change it, and whether it goes below nothing.
pub type Slider = ((&'static str, &'static str), fn(&Tone) -> f32, fn(&mut Tone, f32), bool);

pub const SLIDERS: [Slider; 9] = [
    (("Exposure", "Exposición"), |t| t.exposure, |t, v| t.exposure = v, true),
    (("Contrast", "Contraste"), |t| t.contrast, |t, v| t.contrast = v, true),
    (("Highlights", "Luces"), |t| t.highlights, |t, v| t.highlights = v, true),
    (("Shadows", "Sombras"), |t| t.shadows, |t, v| t.shadows = v, true),
    (("Saturation", "Saturación"), |t| t.saturation, |t, v| t.saturation = v, true),
    (("Temperature", "Temperatura"), |t| t.temperature, |t, v| t.temperature = v, true),
    (("Tint", "Matiz"), |t| t.tint, |t, v| t.tint = v, true),
    (("Sepia", "Sepia"), |t| t.sepia, |t, v| t.sepia = v, false),
    (("Sharpness", "Nitidez"), |t| t.sharpness, |t, v| t.sharpness = v, false),
];

/// How many pixels have each amount of red, green and blue.
pub type Histogram = [[u32; 256]; 3];

pub fn histogram(p: &Pixels) -> Histogram {
    let mut out = [[0u32; 256]; 3];
    // Of a large picture, some of them say the same.
    let step = (p.data.len() / 4 / 400_000).max(1);
    for px in p.data.as_chunks::<4>().0.iter().step_by(step).filter(|p| p[3] > 0) {
        (0..3).for_each(|i| out[i][px[2 - i] as usize] += 1);
    }
    out
}

/// The levels that make use of everything from black to white, leaving out the few pixels at the ends.
pub fn automatic(h: &Histogram) -> (f32, f32) {
    let all: Vec<u32> = (0..256).map(|i| h.iter().map(|c| c[i]).sum()).collect();
    let few = all.iter().map(|n| *n as u64).sum::<u64>() / 200;
    let enough = |sum: &mut u64, i: usize| {
        *sum += all[i] as u64;
        Some((i, *sum > few))
    };
    let black = (0..256).scan(0, enough).find(|e| e.1).map_or(0, |e| e.0);
    let white = (0..256).rev().scan(0, enough).find(|e| e.1).map_or(255, |e| e.0);
    if white < black + 8 { (0.0, 1.0) } else { (black as f32 / 255.0, white as f32 / 255.0) }
}

/// The same picture with other colours.
pub fn apply(gfx: &Gfx, bitmap: &Bitmap, t: &Tone) -> Result<Bitmap> {
    let (w, h) = bitmap_size(bitmap);
    gfx.offscreen(w as u32, h as u32, |c| unsafe {
        let mut last: Option<ID2D1Effect> = None;
        let mut add = |kind: &GUID, values: &[(u32, f32)]| -> Result<()> {
            let effect = c.dc.CreateEffect(kind)?;
            match &last {
                Some(before) => effect.SetInput(0, &before.GetOutput()?, true),
                None => effect.SetInput(0, bitmap, true),
            }
            for (name, value) in values {
                effect.SetValue(*name, D2D1_PROPERTY_TYPE_FLOAT, &value.to_ne_bytes())?;
            }
            last = Some(effect);
            Ok(())
        };
        if t.black > 0.0 || t.white < 1.0 {
            let slope = 1.0 / (t.white - t.black).max(0.02);
            let start = -t.black * slope;
            let p = |v: D2D1_LINEARTRANSFER_PROP| v.0 as u32;
            add(&CLSID_D2D1LinearTransfer, &[
                (p(D2D1_LINEARTRANSFER_PROP_RED_SLOPE), slope),
                (p(D2D1_LINEARTRANSFER_PROP_GREEN_SLOPE), slope),
                (p(D2D1_LINEARTRANSFER_PROP_BLUE_SLOPE), slope),
                (p(D2D1_LINEARTRANSFER_PROP_RED_Y_INTERCEPT), start),
                (p(D2D1_LINEARTRANSFER_PROP_GREEN_Y_INTERCEPT), start),
                (p(D2D1_LINEARTRANSFER_PROP_BLUE_Y_INTERCEPT), start),
            ])?;
        }
        if t.exposure != 0.0 {
            add(&CLSID_D2D1Exposure, &[(D2D1_EXPOSURE_PROP_EXPOSURE_VALUE.0 as u32, t.exposure * 2.0)])?;
        }
        if t.contrast != 0.0 {
            add(&CLSID_D2D1Contrast, &[(D2D1_CONTRAST_PROP_CONTRAST.0 as u32, t.contrast)])?;
        }
        if t.highlights != 0.0 || t.shadows != 0.0 {
            add(&CLSID_D2D1HighlightsShadows, &[
                (D2D1_HIGHLIGHTSANDSHADOWS_PROP_HIGHLIGHTS.0 as u32, t.highlights),
                (D2D1_HIGHLIGHTSANDSHADOWS_PROP_SHADOWS.0 as u32, t.shadows),
            ])?;
        }
        if t.saturation != 0.0 {
            let amount = (1.0 + t.saturation).clamp(0.0, 2.0);
            add(&CLSID_D2D1Saturation, &[(D2D1_SATURATION_PROP_SATURATION.0 as u32, amount)])?;
        }
        if t.temperature != 0.0 || t.tint != 0.0 {
            add(&CLSID_D2D1TemperatureTint, &[
                (D2D1_TEMPERATUREANDTINT_PROP_TEMPERATURE.0 as u32, t.temperature),
                (D2D1_TEMPERATUREANDTINT_PROP_TINT.0 as u32, t.tint),
            ])?;
        }
        if t.sepia > 0.0 {
            add(&CLSID_D2D1Sepia, &[(D2D1_SEPIA_PROP_INTENSITY.0 as u32, t.sepia)])?;
        }
        if t.sharpness > 0.0 {
            add(&CLSID_D2D1Sharpen, &[(D2D1_SHARPEN_PROP_SHARPNESS.0 as u32, t.sharpness * 10.0), (D2D1_SHARPEN_PROP_THRESHOLD.0 as u32, 0.0)])?;
        }
        match last {
            Some(effect) => c.dc.DrawImage(&effect.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_COPY),
            None => c.blit(bitmap, 0.0, 0.0),
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    fn flat(c: [u8; 4]) -> Pixels {
        Pixels { width: 16, height: 16, data: c.repeat(256) }
    }

    fn with(t: Tone, c: [u8; 4]) -> [u8; 4] {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let gfx = Gfx::new().unwrap();
        let out = gfx.read(&apply(&gfx, &gfx.bitmap(&flat(c)).unwrap(), &t).unwrap()).unwrap();
        let i = (8 * 16 + 8) * 4;
        [out.data[i], out.data[i + 1], out.data[i + 2], out.data[i + 3]]
    }

    #[test]
    fn each_slider_does_what_it_says() {
        // Blue, green, red.
        let grey = [100, 100, 100, 255];
        let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near(with(Tone::default(), [10, 200, 90, 255]), [10, 200, 90, 255]));
        assert!(with(Tone { exposure: 0.5, ..Tone::default() }, grey)[0] > 120);
        assert!(with(Tone { exposure: -0.5, ..Tone::default() }, grey)[0] < 85);
        let c = with(Tone { saturation: -1.0, ..Tone::default() }, [10, 60, 200, 255]);
        assert!(c[0].abs_diff(c[2]) <= 2, "without colour: {c:?}");
        let warm = with(Tone { temperature: 0.6, ..Tone::default() }, grey);
        assert!(warm[2] > warm[0] + 10, "warm: {warm:?}");
        let sepia = with(Tone { sepia: 1.0, ..Tone::default() }, grey);
        assert!(sepia[2] > sepia[0], "{sepia:?}");
        let levels = with(Tone { black: 50.0 / 255.0, white: 150.0 / 255.0, ..Tone::default() }, grey);
        assert!(levels[1].abs_diff(128) <= 2, "{levels:?}");
        // What is clear stays clear.
        assert_eq!(with(Tone { exposure: 0.3, contrast: 0.3, ..Tone::default() }, [0, 0, 0, 0])[3], 0);
        for (name, get, set, _) in SLIDERS {
            let mut t = Tone::default();
            set(&mut t, 0.25);
            assert!(get(&t) == 0.25 && t != Tone::default(), "{name:?}");
        }
    }

    #[test]
    fn levels_are_found_where_the_picture_begins_and_ends() {
        let mut p = flat([60, 60, 60, 255]);
        p.data.as_chunks_mut::<4>().0.iter_mut().skip(100).for_each(|p| *p = [180, 180, 180, 255]);
        // One stray pixel does not count.
        p.data[..4].copy_from_slice(&[0, 0, 0, 255]);
        let (black, white) = automatic(&histogram(&p));
        assert_eq!(((black * 255.0).round(), (white * 255.0).round()), (60.0, 180.0));
        assert_eq!(automatic(&histogram(&flat([90, 90, 90, 255]))), (0.0, 1.0));
    }
}
