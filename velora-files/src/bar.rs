//! Where each thing goes in the bar under the tabs. Pure arithmetic: everything shares one line, so what matters
//! least gives way when the window is narrow.

use crate::window::{Button, Command};
use velora_core::gfx::{RectF, rect};

/// Height of the strip with the tabs, in device-independent pixels. The caption buttons fill it.
pub const STRIP: f32 = 36.0;
pub const BAR: f32 = 44.0;

/// Side of a button, and the distance between the starts of two.
const SIDE: f32 = 32.0;
const STEP: f32 = 34.0;
/// Between two groups of buttons, with a line in the middle.
const BREAK: f32 = 13.0;
const EDGE: f32 = 8.0;
/// The path is of no use with less than this.
const LEAST_PATH: f32 = 170.0;
/// Room to write a path in.
const WRITING: f32 = 380.0;

/// What the user is writing in the bar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Writing {
    #[default]
    Nothing,
    Path,
    Search,
}

#[derive(Debug)]
pub struct Bar {
    /// Back, forward, up and refresh.
    pub travel: [RectF; 4],
    pub path: Option<RectF>,
    pub actions: Vec<(Button, RectF)>,
    /// The lines between groups of actions.
    pub lines: Vec<f32>,
    /// What needs a selection went into the menu of the last button.
    pub folded: bool,
    pub search: RectF,
    /// Otherwise there is only its symbol.
    pub search_open: bool,
}

/// What goes into the menu when there is no room for it.
pub fn folds(command: Command) -> bool {
    matches!(command, Command::Cut | Command::Copy | Command::Paste | Command::Rename | Command::Delete)
}

/// Whether another group starts after one.
fn ends_group(command: Command) -> bool {
    matches!(command, Command::New | Command::Delete)
}

/// `labels`: the width of the text beside each symbol, in pixels, or nothing.
pub fn arrange(area: RectF, s: f32, buttons: &[Button], labels: &[f32], writing: Writing) -> Bar {
    let wide = area.right - area.left;
    let top = area.top + (BAR - SIDE) / 2.0 * s;
    let square = |x: f32| rect(x, top, SIDE * s, SIDE * s);
    let travel = std::array::from_fn(|i| square(area.left + (EDGE + STEP * i as f32) * s));
    let start = travel[3].right + EDGE * s;

    let length = |folded: bool| {
        let shown = buttons.iter().zip(labels).filter(|(b, _)| !(folded && folds(b.0)));
        shown.map(|(b, label)| STEP * s + if folded { 0.0 } else { *label } + if ends_group(b.0) && !folded { BREAK * s } else { 0.0 }).sum::<f32>()
    };
    let field = (wide * 0.2).clamp(180.0 * s, 280.0 * s);
    // From what is left of the path: first the box becomes a symbol, then the actions go into the menu.
    let room = |folded: bool, search: f32| wide - (start - area.left) - length(folded) - search - 3.0 * EDGE * s;
    let search_open = writing == Writing::Search || room(false, field) >= LEAST_PATH * s;
    let taken = if search_open { field } else { SIDE * s };
    let folded = room(false, taken) < LEAST_PATH * s;

    let search = rect(area.right - EDGE * s - taken, top, taken, SIDE * s);
    let mut x = search.left - EDGE * s - length(folded);
    let end = x - EDGE * s;
    let mut path = Some(RectF { left: start, top, right: end, bottom: top + SIDE * s }).filter(|r| r.right - r.left >= 60.0 * s);
    let mut bar = Bar { travel, path, actions: Vec::new(), lines: Vec::new(), folded, search, search_open };
    if writing == Writing::Path && end - start < WRITING * s {
        // Over the actions, which are of no use meanwhile.
        path = Some(RectF { left: start, top, right: search.left - EDGE * s, bottom: top + SIDE * s });
        return Bar { path, ..bar };
    }
    for (button, label) in buttons.iter().zip(labels).filter(|(b, _)| !(folded && folds(b.0))) {
        let r = rect(x, top, SIDE * s + if folded { 0.0 } else { *label }, SIDE * s);
        x = r.right + (STEP - SIDE) * s;
        if ends_group(button.0) && !folded {
            bar.lines.push((x + (BREAK - (STEP - SIDE)) / 2.0 * s).round());
            x += BREAK * s;
        }
        bar.actions.push((*button, r));
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::toolbar;

    fn bar(wide: f32, s: f32, writing: Writing) -> Bar {
        let buttons = toolbar(false);
        arrange(rect(0.0, STRIP * s, wide * s, BAR * s), s, buttons, &vec![0.0; buttons.len()], writing)
    }

    /// Everything in order, without touching what is next to it nor leaving the window.
    fn check(bar: &Bar, wide: f32) {
        let mut row: Vec<RectF> = bar.travel.to_vec();
        row.extend(bar.path);
        row.extend(bar.actions.iter().map(|(_, r)| *r));
        row.push(bar.search);
        for pair in row.windows(2) {
            assert!(pair[0].right <= pair[1].left + 0.01, "{:?} over {:?} at {wide}", pair[0], pair[1]);
        }
        assert!(row[0].left >= 0.0 && row.last().unwrap().right <= wide, "{wide}");
        assert!(row.iter().all(|r| r.right > r.left));
    }

    #[test]
    fn everything_fits_in_one_line_at_any_width() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            for wide in (560..2600).step_by(7) {
                for writing in [Writing::Nothing, Writing::Path, Writing::Search] {
                    check(&bar(wide as f32, s, writing), wide as f32 * s);
                }
            }
        }
    }

    #[test]
    fn a_narrow_window_gives_up_the_box_and_then_the_actions() {
        let seen = |wide| {
            let bar = bar(wide, 1.0, Writing::Nothing);
            (bar.search_open, bar.folded, bar.actions.len())
        };
        assert_eq!(seen(1180.0), (true, false, 9));
        assert_eq!(seen(760.0), (false, false, 9));
        assert_eq!(seen(560.0), (false, true, 4));
        // The path is always there, except perhaps while searching.
        assert!((560..1200).all(|w| bar(w as f32, 1.0, Writing::Nothing).path.is_some_and(|r| r.right - r.left >= LEAST_PATH)));
    }

    #[test]
    fn there_is_room_to_write() {
        for wide in [560.0, 760.0, 1000.0, 1600.0] {
            let path = bar(wide, 1.0, Writing::Path).path.unwrap();
            assert!(path.right - path.left > 340.0, "{wide}: {path:?}");
            let search = bar(wide, 1.0, Writing::Search);
            assert!(search.search_open && search.search.right - search.search.left >= 180.0);
        }
    }
}
