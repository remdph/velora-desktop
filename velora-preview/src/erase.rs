//! Making part of a picture see-through, from a colour that is touched.

use std::collections::VecDeque;
use velora_core::gfx::Pixels;

/// The pixels that touch one and look like it: how different they may be goes from 0 to 441, from black to white.
pub fn alike(p: &Pixels, (x, y): (i32, i32), most: f32) -> Vec<bool> {
    let (w, h) = (p.width as i32, p.height as i32);
    let mut mask = vec![false; (w * h) as usize];
    if x < 0 || y < 0 || x >= w || y >= h {
        return mask;
    }
    let px = p.data.as_chunks::<4>().0;
    let own = px[(y * w + x) as usize];
    let most = (most * most) as i32;
    let near = |i: usize| {
        let c = px[i];
        c[3] != 0 && (0..3).map(|k| (c[k] as i32 - own[k] as i32).pow(2)).sum::<i32>() <= most
    };
    let mut line = VecDeque::from([(x, y)]);
    while let Some((x, y)) = line.pop_front() {
        let row = (y * w) as usize;
        if mask[row + x as usize] || !near(row + x as usize) {
            continue;
        }
        // The whole stretch at once, and then what is above and below it.
        let mut left = x;
        while left > 0 && !mask[row + left as usize - 1] && near(row + left as usize - 1) {
            left -= 1;
        }
        let mut right = x;
        while right + 1 < w && !mask[row + right as usize + 1] && near(row + right as usize + 1) {
            right += 1;
        }
        mask[row + left as usize..=row + right as usize].fill(true);
        for ny in [y - 1, y + 1].into_iter().filter(|ny| *ny >= 0 && *ny < h) {
            let row = (ny * w) as usize;
            let mut before = false;
            for nx in left..=right {
                let is = !mask[row + nx as usize] && near(row + nx as usize);
                if is && !before {
                    line.push_back((nx, ny));
                }
                before = is;
            }
        }
    }
    mask
}

/// The same picture without some pixels. Those at the edge stay half way, so that it is not seen cut.
pub fn without(p: &Pixels, mask: &[bool]) -> Pixels {
    let (w, h) = (p.width as usize, p.height as usize);
    let mut data = p.data.clone();
    let px = data.as_chunks_mut::<4>().0;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask[i] {
                px[i] = [0; 4];
                continue;
            }
            let gone = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)].into_iter().flatten().filter(|n| mask[*n]).count();
            if gone > 0 {
                let keep = 255 - 60 * gone as u32;
                px[i] = px[i].map(|v| (v as u32 * keep / 255) as u8);
            }
        }
    }
    Pixels { width: p.width, height: p.height, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// White, with a black ring from 2 to 7 whose inside is white too.
    fn ring() -> Pixels {
        let data = (0..100)
            .flat_map(|i| {
                let (x, y) = (i % 10, i / 10);
                let edge = (2..=7).contains(&x) && (2..=7).contains(&y) && (x == 2 || x == 7 || y == 2 || y == 7);
                if edge { [0, 0, 0, 255] } else { [250, 250, 250, 255] }
            })
            .collect();
        Pixels { width: 10, height: 10, data }
    }

    #[test]
    fn it_stops_where_the_colour_changes() {
        let p = ring();
        let mask = alike(&p, (0, 0), 20.0);
        assert_eq!(mask.iter().filter(|m| **m).count(), 100 - 36);
        assert!(mask[99] && !mask[55] && !mask[22]);
        assert_eq!(alike(&p, (4, 4), 20.0).iter().filter(|m| **m).count(), 16);
        // With enough room, everything is alike.
        assert!(alike(&p, (0, 0), 441.0).iter().all(|m| *m));
        assert!(alike(&p, (-1, 3), 441.0).iter().all(|m| !*m));
        let clear = without(&p, &mask);
        assert_eq!((clear.data[3], clear.data[55 * 4 + 3]), (0, 255));
        assert!(clear.data[22 * 4 + 3] < 255, "the edge is softened");
        // What is not there any more is not touched again.
        assert!(!alike(&clear, (0, 0), 441.0)[0]);
    }
}
