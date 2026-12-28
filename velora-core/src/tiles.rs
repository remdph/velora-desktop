//! How several windows are seen side by side.

use crate::gfx::{RectF, rect};

/// Places windows of the given shapes in centred rows no wider than `room`, all of the same height. They
/// shrink until the rows fit in `tall`. Returns each picture and the size of the whole.
pub fn tile(aspects: &[f32], start: f32, room: f32, tall: f32, gap: f32, title: f32) -> (Vec<RectF>, (f32, f32)) {
    let mut height = start;
    loop {
        let width = |a: f32| (height * a).clamp(height * 0.6, room.min(height * 2.4)).round();
        let mut rows: Vec<Vec<f32>> = vec![Vec::new()];
        for w in aspects.iter().map(|a| width(*a)) {
            let used: f32 = rows.last().unwrap().iter().map(|w| w + gap).sum();
            if used > 0.0 && used + w > room {
                rows.push(Vec::new());
            }
            rows.last_mut().unwrap().push(w);
        }
        let total = rows.len() as f32 * (height + title + gap) - gap;
        if total > tall && height > start / 5.0 {
            height = (height * 0.9).floor();
            continue;
        }
        let span = |row: &[f32]| row.iter().sum::<f32>() + gap * (row.len() - 1) as f32;
        let widest = rows.iter().map(|r| span(r)).fold(0.0, f32::max);
        let mut out = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let mut x = ((widest - span(row)) / 2.0).round();
            for w in row {
                out.push(rect(x, i as f32 * (height + title + gap) + title, *w, height));
                x += w + gap;
            }
        }
        return (out, (widest, total));
    }
}
