//! Makes unrelated icons look like one family: same colour, same weight, same size.
//!
//! Painting an icon in a single colour would turn anything with a filled background into a blob. Instead the
//! colour around the icon's outline is taken as its background, and the more a pixel differs from it the
//! stronger it is drawn. A white dragon on a red disc becomes a solid blue dragon on a faint blue disc.

use crate::gfx::Pixels;
use crate::theme::{BarIcons, Color, IconStyle};

/// Below this the icon has no visible drawing inside.
const FLAT: f32 = 0.10;
/// Share of the picture that filled shapes give up, because they look bigger than line drawings.
const FILLED_MARGIN: f32 = 0.05;

#[derive(Clone, Copy, Default)]
struct Rgba {
    c: [f32; 3],
    a: f32,
}

fn straight(p: &Pixels) -> Vec<Rgba> {
    p.data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[b, g, r, a]| {
            let a = a as f32 / 255.0;
            let un = |v: u8| if a > 0.0 { (v as f32 / 255.0 / a).min(1.0) } else { 0.0 };
            Rgba { c: [un(r), un(g), un(b)], a }
        })
        .collect()
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    // Weighted like the eye does, so that blue on black counts less than yellow on black.
    let w = [0.35, 0.5, 0.15];
    (0..3).map(|i| w[i] * (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

struct Picture {
    w: usize,
    h: usize,
    px: Vec<Rgba>,
}

impl Picture {
    fn at(&self, x: isize, y: isize) -> Rgba {
        let inside = x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h;
        if inside { self.px[y as usize * self.w + x as usize] } else { Rgba::default() }
    }

    /// Left, top, right and bottom of what is visible.
    fn bounds(&self) -> Option<(usize, usize, usize, usize)> {
        let mut out: Option<(usize, usize, usize, usize)> = None;
        for y in 0..self.h {
            for x in 0..self.w {
                if self.px[y * self.w + x].a > 0.08 {
                    let (l, t, r, b) = out.unwrap_or((x, y, x + 1, y + 1));
                    out = Some((l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)));
                }
            }
        }
        out
    }

    /// Average colour along the outline.
    fn outline(&self) -> [f32; 3] {
        let (mut sum, mut n) = ([0.0; 3], 0.0f32);
        for y in 0..self.h as isize {
            for x in 0..self.w as isize {
                let p = self.at(x, y);
                let border = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| self.at(x + dx, y + dy).a < 0.5);
                if p.a >= 0.5 && border {
                    (0..3).for_each(|i| sum[i] += p.c[i]);
                    n += 1.0;
                }
            }
        }
        sum.map(|v| v / n.max(1.0))
    }
}

/// Draws an icon in the style the theme asks for. The result is square and may differ in size.
pub fn unify(icon: &Pixels, style: &BarIcons) -> Pixels {
    let whole = Picture { w: icon.width as usize, h: icon.height as usize, px: straight(icon) };
    let Some((l, t, r, b)) = whole.bounds() else { return icon.clone() };
    let area = ((r - l) * (b - t)) as f32;
    let filled = whole.px.iter().map(|p| p.a).sum::<f32>() / area;

    // How strongly each pixel is drawn, from its difference with the outline.
    let outline = whole.outline();
    let mut differences: Vec<f32> = whole.px.iter().filter(|p| p.a > 0.5).map(|p| distance(p.c, outline)).collect();
    differences.sort_by(f32::total_cmp);
    let far = differences.get(differences.len() * 95 / 100).copied().unwrap_or(0.0);
    // Line drawings are recognised by their shape; only filled ones need their inside.
    let need = ((filled - 0.35) / 0.35).clamp(0.0, 1.0);
    let contrast = if far < FLAT { 0.0 } else { style.contrast / 100.0 * need };

    let (left, top, side) = if style.same_size {
        let longest = (r - l).max(b - t);
        let margin = if filled > 0.7 { (longest as f32 * FILLED_MARGIN).round() as usize } else { 0 };
        let side = longest + 2 * margin;
        (l as isize - ((side - (r - l)) / 2) as isize, t as isize - ((side - (b - t)) / 2) as isize, side)
    } else {
        let side = whole.w.max(whole.h);
        (-(((side - whole.w) / 2) as isize), -(((side - whole.h) / 2) as isize), side)
    };

    let opacity = style.opacity / 100.0;
    let Color { r: tr, g: tg, b: tb, a: ta } = style.color;
    let mut data = Vec::with_capacity(side * side * 4);
    for y in 0..side as isize {
        for x in 0..side as isize {
            let p = whole.at(left + x, top + y);
            let (c, a) = match style.style {
                IconStyle::Original => (p.c, p.a),
                IconStyle::Gray => ([0.2126 * p.c[0] + 0.7152 * p.c[1] + 0.0722 * p.c[2]; 3], p.a),
                IconStyle::Tint => {
                    let d = if far > 0.0 { (distance(p.c, outline) / far).min(1.0) } else { 1.0 };
                    let strength = d * d * (3.0 - 2.0 * d);
                    ([tr, tg, tb], p.a * ta * (1.0 - contrast * (1.0 - strength)))
                }
            };
            let a = (a * opacity).clamp(0.0, 1.0);
            let byte = |v: f32| (v * a * 255.0).round() as u8;
            data.extend([byte(c[2]), byte(c[1]), byte(c[0]), (a * 255.0).round() as u8]);
        }
    }
    Pixels { width: side as u32, height: side as u32, data }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    fn style() -> BarIcons {
        Theme::prepare("dark", false).bar.icons
    }

    /// `size` square with a colour chosen for each pixel, as red, green, blue and opacity.
    fn icon(size: i32, color: impl Fn(i32, i32) -> Option<[u8; 3]>) -> Pixels {
        let mut data = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let [r, g, b] = color(x, y).unwrap_or_default();
                data.extend([b, g, r, if color(x, y).is_some() { 255 } else { 0 }]);
            }
        }
        Pixels { width: size as u32, height: size as u32, data }
    }

    fn alpha(p: &Pixels, x: u32, y: u32) -> u8 {
        p.data[((y * p.width + x) * 4 + 3) as usize]
    }

    /// Red disc with a white square in the middle.
    fn badge() -> Pixels {
        icon(32, |x, y| {
            let (dx, dy) = (x - 16, y - 16);
            if dx.abs() < 5 && dy.abs() < 5 { Some([255; 3]) } else { (dx * dx + dy * dy < 225).then_some([180, 20, 20]) }
        })
    }

    #[test]
    fn the_drawing_stands_out_from_its_background() {
        let out = unify(&badge(), &style());
        let m = out.width / 2;
        let (inside, around) = (alpha(&out, m, m), alpha(&out, m, m - 10));
        assert!(inside as f32 > 2.0 * around as f32 && around > 40, "{inside} {around}");
    }

    #[test]
    fn dark_drawings_on_light_backgrounds_work_too() {
        let out = unify(&icon(32, |x, y| Some(if (10..22).contains(&x) && (10..22).contains(&y) { [20; 3] } else { [250; 3] })), &style());
        assert!(alpha(&out, out.width / 2, out.width / 2) > 2 * alpha(&out, 4, 4));
    }

    #[test]
    fn everything_ends_up_in_the_same_colour() {
        let (style, out) = (style(), unify(&badge(), &style()));
        for p in out.data.as_chunks::<4>().0.iter().filter(|p| p[3] > 60) {
            let back = |v: u8| v as f32 / p[3] as f32;
            assert!((back(p[2]) - style.color.r).abs() < 0.03 && (back(p[0]) - style.color.b).abs() < 0.03);
        }
        let strongest = out.data.as_chunks::<4>().0.iter().map(|p| p[3]).max().unwrap();
        let limit = 255.0 * style.opacity / 100.0;
        assert!((strongest as f32 - limit).abs() <= 1.0, "{strongest} instead of {limit}");
    }

    #[test]
    fn plain_shapes_are_uniform() {
        let out = unify(&icon(24, |x, y| (x + y > 20 && x < 20).then_some([240, 240, 240])), &style());
        let strong: Vec<u8> = out.data.as_chunks::<4>().0.iter().map(|p| p[3]).filter(|a| *a > 0).collect();
        assert!(strong.iter().all(|a| *a == strong[0]));
    }

    #[test]
    fn margins_are_trimmed_so_that_sizes_match() {
        let small = unify(&icon(32, |x, y| ((12..20).contains(&x) && (14..18).contains(&y)).then_some([255; 3])), &style());
        assert!((8..=10).contains(&small.width), "{}", small.width);
        let kept = unify(&icon(32, |x, _| (x == 16).then_some([255; 3])), &BarIcons { same_size: false, ..style() });
        assert_eq!(kept.width, 32);
    }

    #[test]
    fn an_empty_icon_stays_empty() {
        assert!(unify(&icon(16, |_, _| None), &style()).data.iter().all(|b| *b == 0));
    }
}
