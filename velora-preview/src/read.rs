//! Reads the text of a picture with the recogniser that comes with Windows, so that it can be selected and looked for.

use crate::pdf::Letter;
use velora_core::gfx::{Pixels, RectF};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::Result;

/// The letters of a picture, each one where it is, in its pixels.
pub fn letters(p: &Pixels) -> Result<Vec<Letter>> {
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
    let most = OcrEngine::MaxImageDimension()?.min(4000);
    let long = p.width.max(p.height);
    // It misses small letters, and does not take very large pictures.
    let factor = if long > most { most as f32 / long as f32 } else if long < 1000 { (1600.0 / long as f32).min(2.0) } else { 1.0 };
    let changed = (factor != 1.0).then(|| crate::picture::resized(p, ((p.width as f32 * factor) as u32, (p.height as f32 * factor) as u32))).transpose()?;
    let p = changed.as_ref().unwrap_or(p);
    let writer = DataWriter::new()?;
    writer.WriteBytes(&p.data)?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, p.width as i32, p.height as i32, BitmapAlphaMode::Premultiplied)?;
    let found = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut out = Vec::new();
    for line in found.Lines()? {
        if !out.is_empty() {
            out.push(Letter { letter: '\n', area: RectF::default() });
        }
        let words: Vec<(String, RectF)> = line
            .Words()?
            .into_iter()
            .map(|w| {
                let r = w.BoundingRect()?;
                let area = RectF { left: r.X, top: r.Y, right: r.X + r.Width, bottom: r.Y + r.Height };
                Ok((String::from_utf16_lossy(&w.Text()?), area))
            })
            .collect::<Result<_>>()?;
        // All the words of a line are as high as the line, so that the selection is even.
        let (top, bottom) = words.iter().fold((f32::MAX, f32::MIN), |(t, b), w| (t.min(w.1.top), b.max(w.1.bottom)));
        for (i, (text, area)) in words.iter().enumerate() {
            if i > 0 {
                let before = words[i - 1].1.right;
                out.push(Letter { letter: ' ', area: scaled(RectF { left: before, top, right: area.left.max(before), bottom }, factor) });
            }
            let count = text.chars().count().max(1) as f32;
            let each = (area.right - area.left) / count;
            out.extend(text.chars().enumerate().map(|(n, letter)| {
                let left = area.left + each * n as f32;
                Letter { letter, area: scaled(RectF { left, top, right: left + each, bottom }, factor) }
            }));
        }
    }
    Ok(out)
}

fn scaled(r: RectF, factor: f32) -> RectF {
    RectF { left: r.left / factor, top: r.top / factor, right: r.right / factor, bottom: r.bottom / factor }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::gfx::{self, Gfx};
    use velora_core::theme::Color;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    #[test]
    fn text_in_a_picture_is_read_where_it_is() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if OcrEngine::TryCreateFromUserProfileLanguages().is_err() {
            return eprintln!("no language to read in");
        }
        let gfx = Gfx::new().unwrap();
        let drawn = gfx
            .offscreen(800, 300, |c| {
                c.fill(gfx::rect(0.0, 0.0, 800.0, 300.0), Color::rgb(255, 255, 255));
                let font = gfx.font("Segoe UI", 48.0, gfx::REGULAR)?;
                c.text(&gfx.layout("Total 1250", &font, 700.0, 80.0)?, 60.0, 150.0, Color::rgb(0, 0, 0));
                Ok(())
            })
            .unwrap();
        let letters = letters(&gfx.read(&drawn).unwrap()).unwrap();
        let said: String = letters.iter().map(|l| l.letter).collect();
        assert_eq!(said.trim(), "Total 1250");
        let r = crate::text::lines(&letters);
        assert_eq!(r.len(), 1);
        assert!((55.0..75.0).contains(&r[0].left) && r[0].right > 230.0 && (150.0..185.0).contains(&r[0].top) && r[0].bottom < 235.0, "{:?}", r[0]);
    }
}
