//! How to show many windows at once without covering any, each one as large as possible.

use velora_core::gfx::{RectF, rect};

/// Where each window goes inside `area`, in the same order. `gap` separates them, and `caption` is the room left
/// under each one.
pub fn arrange(windows: &[RectF], area: RectF, gap: f32, caption: f32, largest: f32) -> Vec<RectF> {
    if windows.is_empty() {
        return Vec::new();
    }
    let size = |r: &RectF| ((r.right - r.left).max(1.0), (r.bottom - r.top).max(1.0));
    // By rows as they are on screen, so that each one goes near where it was.
    let mut order: Vec<usize> = (0..windows.len()).collect();
    let middle = |i: &usize| ((windows[*i].left + windows[*i].right) / 2.0, (windows[*i].top + windows[*i].bottom) / 2.0);
    order.sort_by(|a, b| middle(a).1.total_cmp(&middle(b).1));
    let (wide, tall) = (area.right - area.left, area.bottom - area.top);
    let mut best: Option<(f32, Vec<Vec<usize>>)> = None;
    for rows in 1..=windows.len() {
        // Rows as equal as possible in width once all windows have the same height.
        let share: f32 = windows.iter().map(|r| size(r).0 / size(r).1).sum::<f32>() / rows as f32;
        let mut split: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0.0;
        for (n, &i) in order.iter().enumerate() {
            let shape = size(&windows[i]).0 / size(&windows[i]).1;
            let left = order.len() - n;
            let full = used + shape / 2.0 > share && split.len() < rows;
            if !split.last().unwrap().is_empty() && (full || left <= rows - split.len()) {
                split.push(Vec::new());
                used = 0.0;
            }
            used += shape;
            split.last_mut().unwrap().push(i);
        }
        for row in &mut split {
            row.sort_by(|a, b| middle(a).0.total_cmp(&middle(b).0));
        }
        let scale = scale_of(&split, windows, wide, tall, gap, caption).min(largest);
        if best.as_ref().is_none_or(|(s, _)| scale > *s * 1.02) {
            best = Some((scale, split));
        }
    }
    let (scale, rows) = best.unwrap();
    let height = |row: &[usize]| row.iter().map(|i| size(&windows[*i]).1).fold(0.0, f32::max) * scale;
    let total: f32 = rows.iter().map(|r| height(r) + caption).sum::<f32>() + gap * (rows.len() - 1) as f32;
    let mut out = vec![RectF::default(); windows.len()];
    let mut y = area.top + (tall - total).max(0.0) / 2.0;
    for row in &rows {
        let length: f32 = row.iter().map(|i| size(&windows[*i]).0 * scale).sum::<f32>() + gap * (row.len() - 1) as f32;
        let mut x = area.left + (wide - length).max(0.0) / 2.0;
        let h = height(row);
        for &i in row {
            let (w, own) = (size(&windows[i]).0 * scale, size(&windows[i]).1 * scale);
            out[i] = rect(x, y + (h - own) / 2.0, w, own);
            x += w + gap;
        }
        y += h + caption + gap;
    }
    out
}

/// The largest scale at which these rows fit.
fn scale_of(rows: &[Vec<usize>], windows: &[RectF], wide: f32, tall: f32, gap: f32, caption: f32) -> f32 {
    let width = |i: &usize| windows[*i].right - windows[*i].left;
    let height = |i: &usize| windows[*i].bottom - windows[*i].top;
    let across = rows.iter().map(|row| (wide - gap * (row.len() - 1) as f32) / row.iter().map(width).sum::<f32>().max(1.0));
    let down = (tall - gap * (rows.len() - 1) as f32 - caption * rows.len() as f32) / rows.iter().map(|r| r.iter().map(height).fold(1.0, f32::max)).sum::<f32>();
    across.fold(down, f32::min).max(0.02)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: &RectF, b: &RectF) -> bool {
        a.left < b.right - 0.5 && b.left < a.right - 0.5 && a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5
    }

    #[test]
    fn nothing_overlaps_and_everything_fits() {
        let area = rect(40.0, 200.0, 1840.0, 800.0);
        for n in 1..=14 {
            let windows: Vec<RectF> = (0..n).map(|i| rect((i * 137 % 900) as f32, (i * 89 % 500) as f32, 400.0 + (i * 211 % 1200) as f32, 300.0 + (i * 97 % 700) as f32)).collect();
            let out = arrange(&windows, area, 24.0, 30.0, 0.9);
            for (i, r) in out.iter().enumerate() {
                assert!(r.left >= area.left - 0.5 && r.right <= area.right + 0.5 && r.top >= area.top - 0.5 && r.bottom + 30.0 <= area.bottom + 0.5, "{n}: {i} {r:?}");
                assert!(out[i + 1..].iter().all(|o| !overlap(r, o)), "{n}: {i}");
                // With their own shape.
                let (a, b) = ((r.right - r.left) / (r.bottom - r.top), (windows[i].right - windows[i].left) / (windows[i].bottom - windows[i].top));
                assert!((a - b).abs() < 0.01);
            }
        }
    }

    #[test]
    fn one_window_stays_large_and_two_go_side_by_side() {
        let area = rect(0.0, 0.0, 1900.0, 900.0);
        let one = arrange(&[rect(0.0, 0.0, 800.0, 600.0)], area, 20.0, 30.0, 0.9);
        assert_eq!(one[0].right - one[0].left, 720.0);
        let two = arrange(&[rect(900.0, 0.0, 900.0, 900.0), rect(0.0, 0.0, 900.0, 900.0)], area, 20.0, 30.0, 0.9);
        assert!(two[1].right < two[0].left && (two[0].top - two[1].top).abs() < 0.1);
    }
}
