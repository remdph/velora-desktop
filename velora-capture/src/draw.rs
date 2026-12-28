//! Paints what is written on a picture, the same on screen and in the file.

use crate::marks::{Mark, Point, Tool, around};
use std::cell::RefCell;
use std::collections::HashMap;
use velora_core::gfx::{self, Bitmap, Canvas, Font, Gfx, Pixels, RectF, TextLayout, rect};
pub use velora_core::ink::{ellipse, polygon, stroke};
use velora_core::theme::Color;
use velora_core::ui;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::{DWRITE_FONT_STYLE_ITALIC, DWRITE_TEXT_RANGE};
use windows::core::Result;
use windows_numerics::Matrix3x2;

/// A part of an image, as far as it goes.
pub fn cut(from: &Pixels, r: &RectF) -> Option<(Pixels, RectF)> {
    let edge = |at: f32, end: u32| at.clamp(0.0, end as f32) as usize;
    let (left, top) = (edge(r.left.floor(), from.width), edge(r.top.floor(), from.height));
    let (right, bottom) = (edge(r.right.ceil(), from.width), edge(r.bottom.ceil(), from.height));
    if right <= left || bottom <= top {
        return None;
    }
    let rows = from.data.chunks_exact(from.width as usize * 4).skip(top).take(bottom - top);
    let data = rows.flat_map(|row| &row[left * 4..right * 4]).copied().collect();
    let part = Pixels { width: (right - left) as u32, height: (bottom - top) as u32, data };
    Some((part, rect(left as f32, top as f32, (right - left) as f32, (bottom - top) as f32)))
}

/// The average colour of every square of an image.
pub fn squares(from: &Pixels, side: usize) -> Pixels {
    let (w, h) = (from.width as usize, from.height as usize);
    let (columns, rows) = (w.div_ceil(side), h.div_ceil(side));
    let mut data = Vec::with_capacity(columns * rows * 4);
    for row in 0..rows {
        for column in 0..columns {
            let (mut sum, mut count) = ([0u32; 4], 0);
            for y in row * side..((row + 1) * side).min(h) {
                for x in column * side..((column + 1) * side).min(w) {
                    let at = (y * w + x) * 4;
                    (0..4).for_each(|i| sum[i] += from.data[at + i] as u32);
                    count += 1;
                }
            }
            data.extend(sum.map(|s| (s / count) as u8));
        }
    }
    Pixels { width: columns as u32, height: rows as u32, data }
}

pub fn inverted(mut pixels: Pixels) -> Pixels {
    pixels.data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| (0..3).for_each(|i| p[i] = 255 - p[i]));
    pixels
}

/// What is needed to paint marks: the picture below, and what was already worked out from it.
pub struct Ink<'a> {
    pub gfx: &'a Gfx,
    pub base: &'a Pixels,
    pub family: &'a str,
    /// Pieces of the picture that hide or invert it, by where they are and how.
    pub pieces: &'a RefCell<HashMap<[i32; 6], (Bitmap, RectF)>>,
}

impl Ink<'_> {
    pub fn font(&self, mark: &Mark) -> Result<Font> {
        let weight = if mark.manner.bold { gfx::SEMIBOLD } else { gfx::REGULAR };
        self.gfx.reading_font(self.family, mark.letters(), weight, 1.3)
    }

    pub fn layout(&self, mark: &Mark, text: &str) -> Result<TextLayout> {
        let layout = self.gfx.layout(text, &self.font(mark)?, 1e5, 1e5)?;
        if mark.manner.italic {
            let all = DWRITE_TEXT_RANGE { startPosition: 0, length: text.encode_utf16().count() as u32 };
            unsafe { layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, all)? };
        }
        Ok(layout)
    }

    /// Room a text takes with its plate.
    pub fn extent(&self, mark: &Mark) -> Point {
        // A line that is still empty takes a line all the same.
        let text = if mark.text.is_empty() || mark.text.ends_with('\n') { format!("{} ", mark.text) } else { mark.text.clone() };
        let (w, h) = self.layout(mark, &text).map_or((0.0, mark.letters()), |l| gfx::measure(&l));
        let edge = margin(mark);
        (w + 2.0 * edge.0, h + 2.0 * edge.1)
    }

    fn piece(&self, mark: &Mark, r: &RectF) -> Result<Option<(Bitmap, RectF)>> {
        let how = if mark.tool == Tool::Invert { 0 } else if mark.manner.blur { 1 } else { 2 };
        let side = (mark.size.round() as i32).max(2);
        let key = [r.left as i32, r.top as i32, r.right.ceil() as i32, r.bottom.ceil() as i32, how, side];
        if let Some(found) = self.pieces.borrow().get(&key) {
            return Ok(Some(found.clone()));
        }
        let made: Option<Result<(Bitmap, RectF)>> = match how {
            0 => cut(self.base, r).map(|(part, at)| Ok((self.gfx.bitmap(&inverted(part))?, at))),
            1 => {
                // With what is around, which also shows through.
                let wide = side as f32 * 3.0;
                let more = RectF { left: r.left - wide, top: r.top - wide, right: r.right + wide, bottom: r.bottom + wide };
                cut(self.base, &more).map(|(part, at)| {
                    let scale = (3.0 / side as f32).min(1.0);
                    Ok((self.gfx.blurred(&self.gfx.bitmap(&part)?, scale, side as f32 * scale)?, at))
                })
            }
            _ => cut(self.base, r).map(|(part, at)| {
                let small = squares(&part, side as usize);
                let whole = rect(at.left, at.top, small.width as f32 * side as f32, small.height as f32 * side as f32);
                Ok((self.gfx.bitmap(&small)?, whole))
            }),
        };
        let Some(made) = made.transpose()? else { return Ok(None) };
        let mut pieces = self.pieces.borrow_mut();
        // While one is being drawn, each movement makes another.
        if pieces.len() > 24 {
            pieces.clear();
        }
        pieces.insert(key, made.clone());
        Ok(Some(made))
    }

    pub fn paint(&self, c: &Canvas, mark: &Mark) -> Result<()> {
        let r = around(mark.from, mark.to);
        let color = mark.color;
        match mark.tool {
            Tool::Move => {}
            Tool::Pencil => stroke(c, &mark.path, mark.size, color)?,
            Tool::Line => stroke(c, &[mark.from, mark.to], mark.size, color)?,
            Tool::Arrow => polygon(c, &mark.arrow(), color)?,
            Tool::Marker => c.line(mark.from, mark.to, mark.size, color.faded(0.38)),
            Tool::Block => c.fill(r, color),
            Tool::Frame => {
                let half = mark.size / 2.0;
                let outside = RectF { left: r.left - half, top: r.top - half, right: r.right + half, bottom: r.bottom + half };
                c.stroke_round(outside, (mark.size * 0.9).max(half), mark.size, color);
            }
            Tool::Ellipse => ellipse(c, r, mark.size, color),
            Tool::Text => self.write(c, mark)?,
            Tool::Counter => self.number(c, mark)?,
            Tool::Hide | Tool::Invert => {
                if let Some((bitmap, at)) = self.piece(mark, &r)? {
                    let filter = if mark.manner.blur && mark.tool == Tool::Hide { D2D1_INTERPOLATION_MODE_LINEAR } else { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR };
                    let whole = rect(0.0, 0.0, self.base.width as f32, self.base.height as f32);
                    let seen = RectF { left: r.left.max(whole.left), top: r.top.max(whole.top), right: r.right.min(whole.right), bottom: r.bottom.min(whole.bottom) };
                    c.clipped(seen, || unsafe { c.dc.DrawBitmap(&bitmap, Some(&at), 1.0, filter, None, None) });
                }
            }
        }
        Ok(())
    }

    fn write(&self, c: &Canvas, mark: &Mark) -> Result<()> {
        let edge = margin(mark);
        let mut color = mark.color;
        if mark.manner.plate {
            c.fill_round(mark.bounds(), mark.letters() * 0.25, color);
            color = ui::on(color);
        }
        c.text(&self.layout(mark, &mark.text)?, mark.from.0 + edge.0, mark.from.1 + edge.1, color);
        Ok(())
    }

    fn number(&self, c: &Canvas, mark: &Mark) -> Result<()> {
        let ((x, y), radius) = (mark.from, mark.radius());
        if mark.points() {
            // As wide as the circle where it leaves it.
            let (dx, dy) = (mark.to.0 - x, mark.to.1 - y);
            let long = dx.hypot(dy);
            let (px, py) = (-dy / long * radius * 0.62, dx / long * radius * 0.62);
            polygon(c, &[(x + px, y + py), mark.to, (x - px, y - py)], mark.color)?;
        }
        let circle = rect(x - radius, y - radius, 2.0 * radius, 2.0 * radius);
        ellipse(c, circle, 0.0, mark.color);
        let digits = mark.number.to_string();
        let font = self.gfx.font(self.family, radius * if digits.len() > 2 { 0.8 } else { 1.15 }, gfx::SEMIBOLD)?;
        let layout = self.gfx.layout(&digits, &font, 8.0 * radius, 2.0 * radius)?;
        c.text(&layout, x - gfx::measure(&layout).0 / 2.0, circle.top, ui::on(mark.color));
        Ok(())
    }
}

/// Between a text and the edge of its plate.
pub fn margin(mark: &Mark) -> Point {
    let em = mark.letters();
    if mark.manner.plate { (em * 0.45, em * 0.2) } else { (0.0, 0.0) }
}

/// Paints everything on an area of the picture, at its real size.
pub fn finish(ink: &Ink, picture: &Bitmap, area: &RectF, marks: &[Mark]) -> Result<Pixels> {
    let (w, h) = ((area.right - area.left) as u32, (area.bottom - area.top) as u32);
    let drawn = ink.gfx.offscreen(w, h, |c| {
        let there = Matrix3x2::translation(-area.left, -area.top);
        unsafe { c.dc.SetTransform(&there) };
        c.blit(picture, 0.0, 0.0);
        let result = marks.iter().try_for_each(|m| ink.paint(c, m));
        unsafe { c.dc.SetTransform(&Matrix3x2::identity()) };
        result
    })?;
    let mut pixels = ink.gfx.read(&drawn)?;
    pixels.data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    Ok(pixels)
}

/// The symbol of a tool. Those that are a shape are drawn as that shape.
pub fn symbol(c: &Canvas, gfx: &Gfx, tool: Tool, glyphs: &Font, r: RectF, s: f32, color: Color) {
    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let line = (1.35 * s).max(1.0);
    let half = 6.5 * s;
    let square = |by: f32| rect((x - half * by).round(), (y - half * by).round(), (2.0 * half * by).round(), (2.0 * half * by).round());
    let glyph = |g: &str| c.text_centred(gfx, g, glyphs, r, color);
    match tool {
        // Windows 10 has no symbol for it.
        Tool::Move => {
            let far = half * 1.1;
            for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let tip = (x + dx * far, y + dy * far);
                let _ = stroke(c, &[(x, y), tip], line, color);
                for side in [-1.0, 1.0] {
                    let back = 2.6 * s;
                    let barb = (tip.0 - dx * back + dy * side * back, tip.1 - dy * back + dx * side * back);
                    let _ = stroke(c, &[barb, tip], line, color);
                }
            }
        }
        Tool::Pencil => glyph("\u{E70F}"),
        Tool::Marker => glyph("\u{E7E6}"),
        Tool::Text => glyph("\u{E8D2}"),
        Tool::Line => drop(stroke(c, &[(x - half * 0.9, y + half * 0.9), (x + half * 0.9, y - half * 0.9)], line, color)),
        Tool::Arrow => {
            let (from, to) = ((x - half * 0.9, y + half * 0.9), (x + half * 0.85, y - half * 0.85));
            let _ = stroke(c, &[from, to], line, color);
            for corner in [(to.0 - half * 1.05, to.1), (to.0, to.1 + half * 1.05)] {
                let _ = stroke(c, &[corner, to], line, color);
            }
        }
        Tool::Frame => c.stroke_round(square(1.0), 2.0 * s, line, color),
        Tool::Block => c.fill_round(square(1.0), 2.0 * s, color),
        Tool::Ellipse => ellipse(c, ui::inset(square(1.0), line / 2.0, line / 2.0), line, color),
        Tool::Counter => {
            ellipse(c, ui::inset(square(1.12), line / 2.0, line / 2.0), line, color);
            let _ = stroke(c, &[(x - 1.8 * s, y - 1.7 * s), (x + 0.4 * s, y - 3.4 * s)], line, color);
            let _ = stroke(c, &[(x + 0.4 * s, y - 3.4 * s), (x + 0.4 * s, y + 3.4 * s)], line, color);
        }
        Tool::Hide => {
            let whole = square(1.0);
            let side = (whole.right - whole.left) / 4.0;
            for i in 0..16 {
                let (column, row) = (i % 4, i / 4);
                let strength = if (column + row) % 2 == 0 { 1.0 } else { 0.3 };
                c.fill(rect(whole.left + column as f32 * side, whole.top + row as f32 * side, side, side), color.faded(strength));
            }
        }
        Tool::Invert => {
            let whole = ui::inset(square(1.05), line / 2.0, line / 2.0);
            ellipse(c, whole, line, color);
            c.clipped(RectF { left: x, ..whole }, || ellipse(c, whole, 0.0, color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marks::Manner;

    fn picture() -> Pixels {
        // Left half black, right half white.
        let data = (0..40 * 20).flat_map(|i| if i % 40 < 20 { [0, 0, 0, 255] } else { [255, 255, 255, 255] }).collect();
        Pixels { width: 40, height: 20, data }
    }

    fn at(p: &Pixels, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * p.width + x) * 4) as usize;
        [p.data[i], p.data[i + 1], p.data[i + 2]]
    }

    #[test]
    fn a_part_is_cut_where_it_was_and_never_outside() {
        let (part, r) = cut(&picture(), &rect(18.0, 5.0, 4.0, 2.0)).unwrap();
        assert_eq!((part.width, part.height, r.left), (4, 2, 18.0));
        assert_eq!((at(&part, 1, 0), at(&part, 2, 1)), ([0; 3], [255; 3]));
        let (part, r) = cut(&picture(), &rect(-10.0, 15.0, 20.0, 50.0)).unwrap();
        assert_eq!((part.width, part.height, r.left, r.top), (10, 5, 0.0, 15.0));
        assert!(cut(&picture(), &rect(50.0, 0.0, 10.0, 10.0)).is_none());
    }

    #[test]
    fn squares_are_the_average_of_what_they_hide() {
        let small = squares(&picture(), 8);
        assert_eq!((small.width, small.height), (5, 3));
        assert_eq!(at(&small, 0, 0), [0; 3]);
        // From 16 to 24: half of each.
        assert_eq!(at(&small, 2, 1), [127; 3]);
        assert_eq!(at(&inverted(picture()), 0, 0), [255; 3]);
    }

    /// What is saved has the marks in their place, and only the chosen area.
    #[test]
    fn the_file_is_what_is_seen() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let gfx = Gfx::new().unwrap();
        let base = picture();
        let pieces = RefCell::default();
        let ink = Ink { gfx: &gfx, base: &base, family: "Segoe UI", pieces: &pieces };
        let red = Color::rgb(255, 0, 0);
        let mark = |tool, from, to| Mark { to, ..Mark::new(tool, from, red, 4.0, Manner::default()) };
        let marks = [mark(Tool::Block, (12.0, 2.0), (16.0, 6.0)), mark(Tool::Invert, (24.0, 10.0), (40.0, 20.0)), Mark { size: 8.0, ..mark(Tool::Hide, (16.0, 12.0), (24.0, 20.0)) }];
        let done = finish(&ink, &gfx.bitmap(&base).unwrap(), &rect(10.0, 0.0, 30.0, 20.0), &marks).unwrap();
        assert_eq!((done.width, done.height), (30, 20));
        assert_eq!(at(&done, 3, 3), [0, 0, 255], "the block");
        assert_eq!(at(&done, 20, 15), [0; 3], "inverted");
        assert_eq!(at(&done, 20, 5), [255; 3], "nothing on it");
        let hidden = at(&done, 8, 15)[0];
        assert!((90..170).contains(&hidden), "hidden: {hidden}");
        assert!(done.data.chunks(4).all(|p| p[3] == 255));
    }
}
