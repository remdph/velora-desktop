//! Lines, corners and blocks, drawn instead of taken from the font: only that way do they touch the next cell.

use velora_core::gfx::{Canvas, RectF, rect};
use velora_core::theme::Color;

/// From U+2500 on: the weight of the arms (up, right, down, left; two bits each from bit 12, 10, 8 and 6) and
/// what is special about it in the lowest bits. Generated from the names of the characters.
#[rustfmt::skip]
const LINES: [u16; 128] = [
    0x0440, 0x0880, 0x1100, 0x2200, 0x0443, 0x0883, 0x1103, 0x2203,
    0x0444, 0x0884, 0x1104, 0x2204, 0x0500, 0x0900, 0x0600, 0x0A00,
    0x0140, 0x0180, 0x0240, 0x0280, 0x1400, 0x1800, 0x2400, 0x2800,
    0x1040, 0x1080, 0x2040, 0x2080, 0x1500, 0x1900, 0x2500, 0x1600,
    0x2600, 0x2900, 0x1A00, 0x2A00, 0x1140, 0x1180, 0x2140, 0x1240,
    0x2240, 0x2180, 0x1280, 0x2280, 0x0540, 0x0580, 0x0940, 0x0980,
    0x0640, 0x0680, 0x0A40, 0x0A80, 0x1440, 0x1480, 0x1840, 0x1880,
    0x2440, 0x2480, 0x2840, 0x2880, 0x1540, 0x1580, 0x1940, 0x1980,
    0x2540, 0x1640, 0x2640, 0x2580, 0x2940, 0x1680, 0x1A40, 0x2980,
    0x1A80, 0x2680, 0x2A40, 0x2A80, 0x0442, 0x0882, 0x1102, 0x2202,
    0x0CC0, 0x3300, 0x0D00, 0x0700, 0x0F00, 0x01C0, 0x0340, 0x03C0,
    0x1C00, 0x3400, 0x3C00, 0x10C0, 0x3040, 0x30C0, 0x1D00, 0x3700,
    0x3F00, 0x11C0, 0x3340, 0x33C0, 0x0DC0, 0x0740, 0x0FC0, 0x1CC0,
    0x3440, 0x3CC0, 0x1DC0, 0x3740, 0x3FC0, 0x0505, 0x0145, 0x1045,
    0x1405, 0x0006, 0x0007, 0x0008, 0x0040, 0x1000, 0x0400, 0x0100,
    0x0080, 0x2000, 0x0800, 0x0200, 0x0840, 0x1200, 0x0480, 0x2100,
];

const ROUND: u16 = 5;
const RISING: u16 = 6;
const FALLING: u16 = 7;

/// Whether [`draw`] knows a character.
pub fn is_ours(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259F}' | '\u{E0B0}' | '\u{E0B2}')
}

/// Fills the cell with one of the characters of [`is_ours`]. `line` is the width of a thin line.
pub fn draw(c: &Canvas, character: char, cell: RectF, color: Color, line: f32) {
    let (x, y) = (cell.left, cell.top);
    let (w, h) = (cell.right - cell.left, cell.bottom - cell.top);
    let part = |l: f32, t: f32, r: f32, b: f32| {
        let (l, t, r, b) = ((x + w * l).round(), (y + h * t).round(), (x + w * r).round(), (y + h * b).round());
        c.fill(RectF { left: l, top: t, right: r, bottom: b }, color);
    };
    let code = character as u32;
    match code {
        0x2500..=0x257F => lines(c, LINES[code as usize - 0x2500], cell, color, line),
        0x2580 => part(0.0, 0.0, 1.0, 0.5),
        0x2581..=0x2588 => part(0.0, 1.0 - (code - 0x2580) as f32 / 8.0, 1.0, 1.0),
        0x2589..=0x258F => part(0.0, 0.0, (0x2590 - code) as f32 / 8.0, 1.0),
        0x2590 => part(0.5, 0.0, 1.0, 1.0),
        0x2591..=0x2593 => c.fill(cell, color.faded((code - 0x2590) as f32 * 0.25)),
        0x2594 => part(0.0, 0.0, 1.0, 0.125),
        0x2595 => part(0.875, 0.0, 1.0, 1.0),
        0x2596..=0x259F => {
            // Which quarters: upper left, upper right, lower left, lower right.
            const QUARTERS: [u8; 10] = [0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111];
            let on = QUARTERS[code as usize - 0x2596];
            for (bit, l, t) in [(8, 0.0, 0.0), (4, 0.5, 0.0), (2, 0.0, 0.5), (1, 0.5, 0.5)] {
                if on & bit != 0 {
                    part(l, t, l + 0.5, t + 0.5);
                }
            }
        }
        // The arrows of fancy prompts, one row of pixels at a time.
        0xE0B0 | 0xE0B2 => {
            for row in 0..h as i32 {
                let at = (row as f32 + 0.5) / h;
                let reach = w * (1.0 - (2.0 * at - 1.0).abs());
                let left = if code == 0xE0B0 { x } else { x + w - reach };
                c.fill(rect(left, y + row as f32, reach, 1.0), color);
            }
        }
        _ => {}
    }
}

fn lines(c: &Canvas, shape: u16, cell: RectF, color: Color, thin: f32) {
    let [up, right, down, left] = [12, 10, 8, 6].map(|bit| shape >> bit & 3);
    let special = shape & 0x3F;
    let (cx, cy) = (((cell.left + cell.right) / 2.0).floor(), ((cell.top + cell.bottom) / 2.0).floor());
    let half = thin / 2.0;
    if special >= RISING {
        if special != FALLING {
            c.line((cell.left, cell.bottom), (cell.right, cell.top), thin, color);
        }
        if special != RISING {
            c.line((cell.left, cell.top), (cell.right, cell.bottom), thin, color);
        }
        return;
    }
    if special == ROUND {
        let radius = ((cell.right - cell.left) / 2.0).min((cell.bottom - cell.top) / 2.0);
        // The straight parts, and a corner made of short lines between them.
        let (sx, sy) = (if right > 0 { 1.0 } else { -1.0 }, if down > 0 { 1.0 } else { -1.0 });
        let (x, y) = (cx + half, cy + half);
        let far = |s: f32, a: f32, b: f32| if s > 0.0 { b } else { a };
        c.line((x, y + sy * radius), (x, far(sy, cell.top, cell.bottom)), thin, color);
        c.line((x + sx * radius, y), (far(sx, cell.left, cell.right), y), thin, color);
        let at = |i: i32| {
            let angle = i as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
            (x + sx * radius * (1.0 - angle.cos()), y + sy * radius * (1.0 - angle.sin()))
        };
        (0..8).for_each(|i| c.line(at(i), at(i + 1), thin, color));
        return;
    }
    let dashes = special as f32;
    let horizontal = |weight: u16, from: f32, to: f32| match weight {
        0 => {}
        3 => {
            c.fill(rect(from, cy - thin, to - from, thin), color);
            c.fill(rect(from, cy + thin, to - from, thin), color);
        }
        _ => c.fill(rect(from, cy - if weight == 2 { half.ceil() } else { 0.0 }, to - from, thin * weight as f32), color),
    };
    let vertical = |weight: u16, from: f32, to: f32| match weight {
        0 => {}
        3 => {
            c.fill(rect(cx - thin, from, thin, to - from), color);
            c.fill(rect(cx + thin, from, thin, to - from), color);
        }
        _ => c.fill(rect(cx - if weight == 2 { half.ceil() } else { 0.0 }, from, thin * weight as f32, to - from), color),
    };
    if dashes > 0.0 {
        for i in 0..special {
            let piece = |a: f32, b: f32| {
                let step = (b - a) / dashes;
                (a + step * i as f32 + step * 0.2, a + step * (i as f32 + 1.0) - step * 0.2)
            };
            let ((l, r), (t, b)) = (piece(cell.left, cell.right), piece(cell.top, cell.bottom));
            if right > 0 { horizontal(right, l, r) } else { vertical(up, t, b) }
        }
        return;
    }
    // Each arm goes a little past the middle, to fill the corner.
    let reach = |a: u16, b: u16| if a.max(b) == 3 { 2.0 * thin } else { thin * a.max(b).max(1) as f32 };
    horizontal(left, cell.left, cx + reach(up, down));
    horizontal(right, cx - if up.max(down) == 3 { thin } else { 0.0 }, cell.right);
    vertical(up, cell.top, cy + reach(left, right));
    vertical(down, cy - if left.max(right) == 3 { thin } else { 0.0 }, cell.bottom);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arms_go_where_the_name_says() {
        let arms = |c: char| {
            let shape = LINES[c as usize - 0x2500];
            [12, 10, 8, 6].map(|bit| shape >> bit & 3)
        };
        assert_eq!(arms('─'), [0, 1, 0, 1]);
        assert_eq!(arms('┌'), [0, 1, 1, 0]);
        assert_eq!(arms('╬'), [3, 3, 3, 3]);
        assert_eq!(arms('┨'), [2, 0, 2, 1]);
        assert_eq!(arms('╼'), [0, 2, 0, 1]);
        assert_eq!(arms('╰'), [1, 1, 0, 0]);
        assert_eq!(LINES['╱' as usize - 0x2500], RISING);
        assert!(LINES['╳' as usize - 0x2500] > FALLING);
    }
}
