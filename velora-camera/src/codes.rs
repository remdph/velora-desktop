//! Reading the codes in front of the camera.

use velora_core::gfx::Pixels;
use velora_core::i18n::tr;

/// Lines of the picture that is searched: more would only take longer.
const LINES: u32 = 720;

/// What a code in the picture says. The largest one, if there are several.
pub fn read(picture: &Pixels) -> Option<String> {
    let each = (picture.height.min(picture.width) / LINES).max(1);
    let (w, h) = (picture.width / each, picture.height / each);
    if w < 21 || h < 21 {
        return None;
    }
    let light = |x: usize, y: usize| {
        let at = (y * each as usize * picture.width as usize + x * each as usize) * 4;
        let [b, g, r, _] = picture.data[at..at + 4] else { return 0 };
        ((b as u32 * 29 + g as u32 * 150 + r as u32 * 77) >> 8) as u8
    };
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(w as usize, h as usize, light);
    let grids = image.detect_grids();
    let wide = |g: &rqrr::Grid<_>| {
        let xs = g.bounds.map(|p| p.x);
        xs.iter().max().unwrap_or(&0) - xs.iter().min().unwrap_or(&0)
    };
    let mut found: Vec<(i32, String)> = grids.iter().filter_map(|g| Some((wide(g), g.decode().ok()?.1))).filter(|(_, t)| !t.trim().is_empty()).collect();
    found.sort_by_key(|(wide, _)| -wide);
    found.into_iter().next().map(|(_, text)| text)
}

/// What there is in a code.
#[derive(Clone, Debug, PartialEq)]
pub enum Meaning {
    /// An address that can be opened.
    Link,
    /// The name of a wireless network, and its password.
    Network(String, String),
    Text,
}

pub fn meaning(text: &str) -> Meaning {
    let lower = text.trim().to_lowercase();
    // Only what is surely an address: a code may have any order for any program.
    if ["https://", "http://", "mailto:"].iter().any(|b| lower.starts_with(b)) && !text.trim().contains(char::is_whitespace) {
        return Meaning::Link;
    }
    if lower.starts_with("wifi:") {
        let part = |name: &str| field(&text.trim()[5..], name).unwrap_or_default();
        return Meaning::Network(part("S"), part("P"));
    }
    Meaning::Text
}

/// A part of `S:name;P:password;;`, where some signs have a bar before.
fn field(text: &str, name: &str) -> Option<String> {
    let (mut parts, mut now, mut bar) = (Vec::new(), String::new(), false);
    for c in text.chars() {
        match c {
            _ if bar => {
                now.push(c);
                bar = false;
            }
            '\\' => bar = true,
            ';' => parts.push(std::mem::take(&mut now)),
            _ => now.push(c),
        }
    }
    parts.push(now);
    parts.into_iter().find_map(|p| p.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_owned()))
}

/// What to say above what was read.
pub fn title(meaning: &Meaning) -> String {
    match meaning {
        Meaning::Link => tr("Link", "Enlace").into(),
        Meaning::Network(name, _) => format!("{} {name}", tr("Network", "Red")),
        Meaning::Text => tr("Text", "Texto").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: [&str; 29] = [
        "#######..#..####..##..#######",
        "#.....#...###..######.#.....#",
        "#.###.#.###.#..##.#...#.###.#",
        "#.###.#..###..###.#...#.###.#",
        "#.###.#...#....#...#..#.###.#",
        "#.....#..#...#####.##.#.....#",
        "#######.#.#.#.#.#.#.#.#######",
        "........###.##.###.##........",
        "###.#####.##.#..##..###...#..",
        "..#.#..#..##....#...#.#..#..#",
        "#####.####...#..#.#.###.#.###",
        "#...#..#...#.#####.....##..#.",
        "###..##.....##..###..##..#.##",
        "#.##.#.#.#.####.#...###..#..#",
        ".####.###.###.#..#....#.##.##",
        ".####..##...##.####.###..#.#.",
        ".#...###...#..####.##.##.#.##",
        "..#.#..#.#.#.....##..##..##.#",
        "#.#.#.#..#...#...#...#.##..##",
        ".#.###..####...#.#.#######.#.",
        "#..#..#...#.#...##.######....",
        "........#..###..##.##...#.###",
        "#######.#####.#.#..##.#.##.##",
        "#.....#.###.###..##.#...##.#.",
        "#.###.#.#.##..#..#..#####....",
        "#.###.#...##..#.#...#..##.###",
        "#.###.#.#.#..#.....#...###..#",
        "#.....#.####....##.###..#..#.",
        "#######.#...#..###.###.##..##",
    ];

    /// The code on a grey wall, a little turned.
    fn wall(w: u32, h: u32, side: f32, tilt: f32) -> Pixels {
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
                let (u, v) = (dx * tilt.cos() + dy * tilt.sin(), dy * tilt.cos() - dx * tilt.sin());
                let cell = |t: f32| ((t / side + 0.5) * 37.0).floor() as i32 - 4;
                let (i, j) = (cell(v), cell(u));
                let paper = (-4..33).contains(&i) && (-4..33).contains(&j);
                let dark = paper && CODE.get(i as usize).and_then(|l| l.as_bytes().get(j as usize)) == Some(&b'#');
                let c = if !paper { 120 } else if dark { 30 } else { 225 };
                data.extend([c, c, c, 255]);
            }
        }
        Pixels { width: w, height: h, data }
    }

    #[test]
    fn codes_are_read_near_far_and_turned() {
        for (w, h, side, tilt) in [(640, 480, 300.0, 0.0), (1920, 1080, 420.0, 0.35), (3840, 2160, 1500.0, -0.2)] {
            assert_eq!(read(&wall(w, h, side, tilt)).as_deref(), Some("https://github.com/remdph/velora-desktop"), "{w}x{h}");
        }
        assert_eq!(read(&Pixels { width: 640, height: 480, data: vec![90; 640 * 480 * 4] }), None);
    }

    #[test]
    fn only_addresses_are_opened() {
        assert_eq!(meaning(" https://a.b/c "), Meaning::Link);
        assert_eq!(meaning("ms-settings:privacy"), Meaning::Text);
        assert_eq!(meaning("https://a.b and more"), Meaning::Text);
        assert_eq!(meaning(r"WIFI:T:WPA;S:My\;house;P:se\\cret;;"), Meaning::Network("My;house".into(), r"se\cret".into()));
    }
}
