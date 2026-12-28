//! What the window remembers between runs.

use crate::layout::Style;
use crate::model::{Column, Sort};
use crate::tab::default_sort;
use velora_core::log;
use windows::Win32::Foundation::RECT;

pub struct Settings {
    pub window: RECT,
    pub maximized: bool,
    pub style: Style,
    pub sort: Sort,
    pub widths: [f32; 4],
    pub side_width: f32,
}

const COLUMNS: [(Column, &str); 5] = [
    (Column::Name, "name"),
    (Column::Place, "place"),
    (Column::Modified, "modified"),
    (Column::Kind, "kind"),
    (Column::Size, "size"),
];

impl Settings {
    fn path() -> std::path::PathBuf {
        log::data_dir().join("files.tsv")
    }

    /// Centred on the primary monitor, about two thirds of its size.
    fn default_window() -> RECT {
        let Some(monitor) = velora_core::backdrop::monitors().first().copied() else {
            return RECT { left: 100, top: 100, right: 1300, bottom: 850 };
        };
        let m = monitor.rect;
        let (mw, mh) = (m.right - m.left, m.bottom - m.top);
        let w = ((1180.0 * monitor.scale) as i32).min(mw * 9 / 10);
        let h = ((740.0 * monitor.scale) as i32).min(mh * 8 / 10);
        let (left, top) = (m.left + (mw - w) / 2, m.top + (mh - h) / 2);
        RECT { left, top, right: left + w, bottom: top + h }
    }

    pub fn load() -> Self {
        let mut out = Self {
            window: Self::default_window(),
            maximized: false,
            style: Style::Details,
            sort: default_sort(),
            widths: [220.0, 150.0, 160.0, 100.0],
            side_width: 210.0,
        };
        for line in std::fs::read_to_string(Self::path()).unwrap_or_default().lines() {
            let mut fields = line.split('\t');
            let key = fields.next().unwrap_or_default();
            let values: Vec<&str> = fields.collect();
            let numbers: Vec<f32> = values.iter().filter_map(|v| v.parse().ok()).collect();
            match (key, &numbers[..]) {
                ("window", &[left, top, right, bottom]) => {
                    let r = RECT { left: left as i32, top: top as i32, right: right as i32, bottom: bottom as i32 };
                    // The monitor it was on may be gone.
                    let visible = velora_core::backdrop::monitors().iter().any(|m| {
                        r.left < m.rect.right - 100 && r.right > m.rect.left + 100 && r.top >= m.rect.top && r.top < m.rect.bottom - 100
                    });
                    if visible && r.right - r.left > 300 && r.bottom - r.top > 200 {
                        out.window = r;
                    }
                }
                ("maximized", &[v]) => out.maximized = v != 0.0,
                ("icons", &[size]) => out.style = if size > 0.0 { Style::Icons(size) } else { Style::Details },
                ("widths", &[a, b, c, d]) => out.widths = [a, b, c, d],
                ("side", &[w]) => out.side_width = w.clamp(120.0, 480.0),
                ("sort", &[descending]) => {
                    if let Some((column, _)) = COLUMNS.iter().find(|(_, name)| values.first() == Some(name)) {
                        out.sort = Sort { column: *column, descending: descending != 0.0 };
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub fn save(&self) {
        let r = self.window;
        let icons = if let Style::Icons(size) = self.style { size } else { 0.0 };
        let column = COLUMNS.iter().find(|(c, _)| *c == self.sort.column).map_or("name", |(_, n)| n);
        let [a, b, c, d] = self.widths;
        let text = format!(
            "window\t{}\t{}\t{}\t{}\nmaximized\t{}\nicons\t{icons}\nwidths\t{a}\t{b}\t{c}\t{d}\nside\t{}\nsort\t{column}\t{}\n",
            r.left, r.top, r.right, r.bottom, self.maximized as u8, self.side_width, self.sort.descending as u8
        );
        if let Err(e) = std::fs::write(Self::path(), text) {
            log!("save settings: {e}");
        }
    }
}
