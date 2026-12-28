//! Where every entry goes in the content area. Pure arithmetic, so folders of any size cost the same.

use std::ops::Range;
use velora_core::gfx::{RectF, contains, rect};
use velora_core::theme::FilesStyle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    /// One row per entry, with columns.
    Details,
    /// Icon of the given size (in device-independent pixels) above the name.
    Icons(f32),
    /// Icon beside the name and a second line.
    Tiles,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub title: Option<String>,
    pub style: Style,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub section: Section,
    pub first: usize,
    /// Top of the title, when there is one.
    pub title_y: f32,
    /// Top of the column headers, for details.
    pub header_y: f32,
    pub items_y: f32,
    columns: usize,
    cell: (f32, f32),
}

impl Block {
    fn rows(&self) -> usize {
        self.section.count.div_ceil(self.columns)
    }
    /// Bottom of the last row.
    pub fn end(&self) -> f32 {
        self.items_y + self.rows() as f32 * self.cell.1
    }
    fn range(&self) -> Range<usize> {
        self.first..self.first + self.section.count
    }
}

/// Content coordinates: the origin is the top-left corner of the area before scrolling.
#[derive(Clone, Debug, Default)]
pub struct Geometry {
    pub blocks: Vec<Block>,
    pub height: f32,
    left: f32,
}

pub const HEADER: f32 = 32.0;
const TITLE: f32 = 40.0;
const MARGIN: f32 = 12.0;

impl Geometry {
    pub fn new(sections: Vec<Section>, width: f32, s: f32, look: &FilesStyle) -> Self {
        let left = MARGIN * s;
        let room = (width - 2.0 * left).max(1.0);
        let mut y = 0.0;
        let mut first = 0;
        let mut blocks = Vec::new();
        for section in sections.into_iter().filter(|x| x.count > 0) {
            let title_y = y;
            if section.title.is_some() {
                y += TITLE * s;
            }
            let header_y = y;
            let cell = match section.style {
                Style::Details => (room, look.row_height * s),
                Style::Icons(size) => ((size.max(56.0) + look.icon_spacing) * s, (size + 20.0 + look.icon_spacing) * s),
                Style::Tiles => (look.tile_width * s, look.tile_height * s),
            };
            y += if section.style == Style::Details { HEADER * s } else { 6.0 * s };
            let columns = ((room / cell.0) as usize).max(1);
            let block = Block { first, title_y, header_y, items_y: y, columns, cell, section };
            y += block.rows() as f32 * cell.1 + 8.0 * s;
            first += block.section.count;
            blocks.push(block);
        }
        Self { blocks, height: y, left }
    }

    fn block_of(&self, index: usize) -> Option<&Block> {
        self.blocks.iter().find(|b| b.range().contains(&index))
    }

    fn rect_in(&self, block: &Block, index: usize) -> RectF {
        let i = index - block.first;
        let (w, h) = block.cell;
        rect(
            self.left + (i % block.columns) as f32 * w,
            block.items_y + (i / block.columns) as f32 * h,
            w,
            h,
        )
    }

    pub fn rect(&self, index: usize) -> Option<RectF> {
        self.block_of(index).map(|b| self.rect_in(b, index))
    }

    /// Entries that may intersect the band between two heights, one range per block.
    pub fn visible(&self, top: f32, bottom: f32) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        for b in &self.blocks {
            let row = |y: f32| ((y - b.items_y) / b.cell.1).floor().clamp(0.0, b.rows() as f32) as usize;
            let (from, to) = (row(top), (row(bottom) + 1).min(b.rows()));
            let end = b.first + b.section.count;
            let range = (b.first + from * b.columns).min(end)..(b.first + to * b.columns).min(end);
            if bottom > b.items_y && !range.is_empty() {
                out.push(range);
            }
        }
        out
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.visible(y, y).into_iter().flatten().find(|&i| self.rect(i).is_some_and(|r| contains(&r, x, y)))
    }

    /// Entries touched by a selection rectangle.
    pub fn touching(&self, area: &RectF) -> Vec<usize> {
        let touches = |r: RectF| r.left < area.right && r.right > area.left && r.top < area.bottom && r.bottom > area.top;
        self.visible(area.top, area.bottom)
            .into_iter()
            .flatten()
            .filter(|&i| self.rect(i).is_some_and(touches))
            .collect()
    }

    /// The entry reached with an arrow key.
    pub fn neighbor(&self, index: usize, dx: i32, dy: i32) -> usize {
        let total = self.blocks.last().map_or(0, |b| b.first + b.section.count);
        let Some(block) = self.block_of(index) else { return 0 };
        if dx != 0 {
            if block.columns == 1 {
                return index;
            }
            return index.saturating_add_signed(dx as isize).min(total - 1);
        }
        let column = (index - block.first) % block.columns;
        let target = index as isize + dy as isize * block.columns as isize;
        if target >= block.first as isize && (target as usize) < block.first + block.section.count {
            return target as usize;
        }
        // Into the next or previous block, keeping the horizontal position when possible.
        let at = self.blocks.iter().position(|b| b.first == block.first).unwrap_or(0);
        if dy > 0 {
            let last_row = (index - block.first) / block.columns + 1 == block.rows();
            return match self.blocks.get(at + 1) {
                _ if !last_row => block.first + block.section.count - 1,
                Some(next) => next.first + column.min(next.columns - 1).min(next.section.count - 1),
                None => index,
            };
        }
        match at.checked_sub(1).map(|i| &self.blocks[i]) {
            Some(previous) => {
                let row = previous.first + (previous.rows() - 1) * previous.columns;
                (row + column).min(previous.first + previous.section.count - 1)
            }
            None => index,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(style: Style, count: usize) -> Section {
        Section { title: Some("t".into()), style, count }
    }

    fn look() -> FilesStyle {
        velora_core::theme::Theme::prepare("dark", false).files
    }

    /// Tiles in three columns, followed by a list.
    fn mixed() -> Geometry {
        Geometry::new(vec![section(Style::Tiles, 5), section(Style::Details, 100)], 24.0 + 3.0 * 260.0 + 10.0, 1.0, &look())
    }

    #[test]
    fn every_entry_is_found_at_its_own_centre() {
        let g = mixed();
        for i in 0..105 {
            let r = g.rect(i).unwrap();
            assert_eq!(g.hit((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(i));
        }
        assert_eq!(g.hit(5.0, 5.0), None);
        assert!(g.rect(105).is_none());
    }

    #[test]
    fn only_visible_rows_are_listed() {
        let g = mixed();
        let r = g.rect(50).unwrap();
        let seen: usize = g.visible(r.top, r.top + 320.0).into_iter().map(|r| r.len()).sum();
        assert!((10..=12).contains(&seen), "{seen}");
        assert_eq!(g.visible(0.0, g.height).into_iter().map(|r| r.len()).sum::<usize>(), 105);
    }

    #[test]
    fn arrows_cross_between_blocks() {
        let g = mixed();
        assert_eq!(g.neighbor(0, 0, 1), 3);
        assert_eq!(g.neighbor(2, 0, 1), 4); // Shorter last row.
        assert_eq!(g.neighbor(4, 0, 1), 5);
        assert_eq!(g.neighbor(5, 0, -1), 3);
        assert_eq!(g.neighbor(104, 0, 1), 104);
        assert_eq!(g.neighbor(0, 0, -1), 0);
        assert_eq!(g.neighbor(5, 1, 0), 5); // A list has nothing to its right.
    }

    #[test]
    fn marquee_selects_what_it_touches() {
        let g = mixed();
        let (a, b) = (g.rect(0).unwrap(), g.rect(4).unwrap());
        let area = RectF { left: a.left + 5.0, top: a.top + 5.0, right: b.left + 5.0, bottom: b.top + 5.0 };
        assert_eq!(g.touching(&area), [0, 1, 3, 4]);
    }

    #[test]
    fn empty_folders_have_no_geometry() {
        let g = Geometry::new(vec![section(Style::Details, 0)], 500.0, 1.0, &look());
        assert_eq!((g.hit(20.0, 50.0), g.height), (None, 0.0));
    }
}
