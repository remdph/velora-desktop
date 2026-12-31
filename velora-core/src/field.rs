//! A single-line text box for windows that paint themselves, transparent over their material.

use crate::clipboard;
use crate::gfx::{Canvas, Font, Gfx, RectF, TextLayout, measure, rect};
use crate::theme::Color;
use crate::win::key_down;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// The caret or the selection moved.
    Moved,
    Edited,
}

#[derive(Default)]
pub struct Field {
    text: String,
    /// Byte positions. What is between them is selected.
    caret: usize,
    anchor: usize,
    scroll: f32,
    /// First half of a character outside the basic plane, such as an emoji.
    half: Option<u16>,
    undo: Vec<(String, usize)>,
    /// A password: shown as dots, and never copied.
    pub secret: bool,
    /// It may have more than one line. Going up and down is for whoever paints it.
    pub many_lines: bool,
}

/// Colours and font of a field.
pub struct Look<'a> {
    pub font: &'a Font,
    pub text: Color,
    pub hint: Color,
    pub selection: Color,
    pub caret: Color,
}

fn clean(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ")
}

impl Field {
    /// One that takes several lines.
    pub fn with_lines() -> Self {
        Self { many_lines: true, ..Self::default() }
    }

    /// One for a password.
    pub fn hidden() -> Self {
        Self { secret: true, ..Self::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replaces everything and leaves the caret at the end.
    pub fn set(&mut self, text: &str) {
        self.remember();
        self.text = clean(text);
        (self.caret, self.anchor) = (self.text.len(), self.text.len());
    }

    pub fn clear(&mut self) {
        *self = Self { secret: self.secret, ..Self::default() };
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    pub fn selected(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    fn remember(&mut self) {
        if self.undo.last().is_none_or(|(text, _)| *text != self.text) {
            self.undo.push((self.text.clone(), self.caret));
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        }
    }

    pub fn insert(&mut self, text: &str) {
        self.remember();
        let range = self.selected();
        let text = if self.many_lines { text.replace("\r\n", "\n").replace('\r', "\n") } else { clean(text) };
        self.text.replace_range(range.clone(), &text);
        self.caret = range.start + text.len();
        self.anchor = self.caret;
    }

    /// Where the caret is, in bytes.
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Takes the caret somewhere else, for whoever paints the text on its own.
    pub fn go_to(&mut self, at: usize, extend: bool) {
        self.go(at.min(self.text.len()), extend);
    }

    /// The word around the caret.
    pub fn select_word(&mut self) {
        self.anchor = self.previous(self.next(self.caret, false).min(self.text.len()), true);
        let end = self.text[self.anchor..].find(char::is_whitespace).unwrap_or(self.text.len() - self.anchor);
        self.caret = self.anchor + end;
    }

    fn remove(&mut self, range: std::ops::Range<usize>) {
        self.remember();
        self.text.replace_range(range.clone(), "");
        (self.caret, self.anchor) = (range.start, range.start);
    }

    fn previous(&self, from: usize, word: bool) -> usize {
        let before = &self.text[..from];
        if word {
            let trimmed = before.trim_end();
            return trimmed.rfind(char::is_whitespace).map_or(0, |i| i + trimmed[i..].chars().next().map_or(1, char::len_utf8));
        }
        before.char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn next(&self, from: usize, word: bool) -> usize {
        let after = &self.text[from..];
        if word {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            let gap = after[end..].find(|c: char| !c.is_whitespace()).unwrap_or(after.len() - end);
            return from + end + gap;
        }
        after.chars().next().map_or(from, |c| from + c.len_utf8())
    }

    fn go(&mut self, to: usize, extend: bool) -> Option<Change> {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
        Some(Change::Moved)
    }

    /// Handles an editing key. `None` when it is not one, so that the window can use it.
    pub fn key(&mut self, key: VIRTUAL_KEY, owner: HWND) -> Option<Change> {
        self.press(key, key_down(VK_CONTROL.0), key_down(VK_SHIFT.0), owner)
    }

    fn press(&mut self, key: VIRTUAL_KEY, control: bool, shift: bool, owner: HWND) -> Option<Change> {
        let selected = self.selected();
        match key {
            VK_LEFT if self.has_selection() && !shift => self.go(selected.start, false),
            VK_RIGHT if self.has_selection() && !shift => self.go(selected.end, false),
            VK_LEFT => self.go(self.previous(self.caret, control), shift),
            VK_RIGHT => self.go(self.next(self.caret, control), shift),
            VK_HOME if self.many_lines && !control => self.go(self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1), shift),
            VK_END if self.many_lines && !control => self.go(self.text[self.caret..].find('\n').map_or(self.text.len(), |i| self.caret + i), shift),
            VK_HOME => self.go(0, shift),
            VK_END => self.go(self.text.len(), shift),
            VK_RETURN if self.many_lines && !control => {
                self.insert("\n");
                Some(Change::Edited)
            }
            VK_BACK | VK_DELETE if self.has_selection() => {
                self.remove(selected);
                Some(Change::Edited)
            }
            VK_BACK if self.caret > 0 => {
                self.remove(self.previous(self.caret, control)..self.caret);
                Some(Change::Edited)
            }
            VK_DELETE if self.caret < self.text.len() => {
                self.remove(self.caret..self.next(self.caret, control));
                Some(Change::Edited)
            }
            VK_A if control => {
                self.select_all();
                Some(Change::Moved)
            }
            VK_C | VK_X if control && self.has_selection() && !self.secret => {
                let _ = clipboard::set_text(owner, &self.text[selected.clone()]);
                if key == VK_X {
                    self.remove(selected);
                    return Some(Change::Edited);
                }
                Some(Change::Moved)
            }
            VK_V if control => {
                let text = clipboard::text(owner)?;
                self.insert(text.trim_end_matches(['\r', '\n']));
                Some(Change::Edited)
            }
            VK_Z if control => {
                let (text, caret) = self.undo.pop()?;
                (self.text, self.caret, self.anchor) = (text, caret, caret);
                Some(Change::Edited)
            }
            _ => None,
        }
    }

    /// Takes a `WM_CHAR`. Returns whether the text changed.
    pub fn typed(&mut self, unit: u16) -> bool {
        let units: &[u16] = match (self.half.take(), unit) {
            (_, 0xD800..=0xDBFF) => {
                self.half = Some(unit);
                return false;
            }
            (Some(high), 0xDC00..=0xDFFF) => &[high, unit],
            _ => &[unit],
        };
        let text = String::from_utf16_lossy(units);
        if text.chars().any(char::is_control) {
            return false;
        }
        self.insert(&text);
        true
    }

    // Painting.

    fn layout(&self, gfx: &Gfx, font: &Font, height: f32) -> Result<TextLayout> {
        if self.secret {
            return gfx.layout(&"●".repeat(self.text.chars().count()), font, 1e5, height);
        }
        gfx.layout(&self.text, font, 1e5, height)
    }

    /// Horizontal position of a byte in the text.
    fn offset(&self, layout: &TextLayout, at: usize) -> f32 {
        let before = &self.text[..at];
        let units = if self.secret { before.chars().count() } else { before.encode_utf16().count() } as u32;
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        let _ = unsafe { layout.HitTestTextPosition(units, false, &mut x, &mut y, &mut m) };
        x
    }

    /// Draws the text, or `hint` while it is empty. `lit`: whether the caret shows in this moment.
    pub fn draw(&mut self, c: &Canvas, gfx: &Gfx, r: RectF, look: &Look, hint: &str, lit: bool) -> Result<()> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let layout = self.layout(gfx, look.font, h)?;
        let caret = self.offset(&layout, self.caret);
        let width = measure(&layout).0;
        // Keeps the caret in sight.
        self.scroll = self.scroll.min(caret).max(caret - w + 2.0).clamp(0.0, (width - w + 2.0).max(0.0));
        let x = r.left - self.scroll;
        let line = measure(&gfx.layout("Xg", look.font, w, h)?).1.min(h);
        let top = (r.top + (h - line) / 2.0).round();
        let clip = RectF { left: r.left - 1.0, right: r.right + 1.0, ..r };
        let hint = if self.text.is_empty() { Some(gfx.layout(hint, look.font, w, h)?) } else { None };
        let selected = self.selected();
        let (from, to) = (self.offset(&layout, selected.start), self.offset(&layout, selected.end));
        c.clipped(clip, || {
            if self.has_selection() {
                c.fill(rect((x + from).round(), top, (to - from).round(), line), look.selection);
            }
            match &hint {
                Some(hint) => c.text(hint, r.left, r.top, look.hint),
                None => c.text(&layout, x, r.top, look.text),
            }
            if lit {
                crate::ime::follow(x + caret, top, line);
            }
            if lit && !self.has_selection() {
                let thick = (line / 14.0).round().max(1.0);
                c.fill(rect((x + caret).round(), top, thick, line), look.caret);
            }
        });
        Ok(())
    }

    /// Moves the caret to a horizontal position inside the field.
    pub fn click(&mut self, gfx: &Gfx, font: &Font, r: RectF, x: f32, extend: bool) {
        let Ok(layout) = self.layout(gfx, font, r.bottom - r.top) else { return };
        let (mut trailing, mut inside) = (Default::default(), Default::default());
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        let along = x - r.left + self.scroll;
        if unsafe { layout.HitTestPoint(along, 1.0, &mut trailing, &mut inside, &mut m) }.is_ok() {
            let units = m.textPosition as usize + if trailing.as_bool() { m.length as usize } else { 0 };
            let mut count = 0;
            let at = self.text.char_indices().find(|(_, c)| {
                let here = count >= units;
                count += if self.secret { 1 } else { c.len_utf16() };
                here
            });
            self.go(at.map_or(self.text.len(), |(i, _)| i), extend);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(f: &mut Field, key: VIRTUAL_KEY, control: bool, shift: bool) -> Option<Change> {
        f.press(key, control, shift, HWND::default())
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut f = Field::default();
        f.set("abrir café");
        press(&mut f, VK_LEFT, true, true);
        assert_eq!(&f.text[f.selected()], "café");
        "té".encode_utf16().for_each(|u| assert!(f.typed(u)));
        assert_eq!(f.text(), "abrir té");
    }

    #[test]
    fn accents_and_emoji_are_whole_characters() {
        let mut f = Field::default();
        "ñ😀".encode_utf16().for_each(|u| {
            f.typed(u);
        });
        assert_eq!(f.text(), "ñ😀");
        press(&mut f, VK_BACK, false, false);
        assert_eq!(f.text(), "ñ");
        press(&mut f, VK_LEFT, false, false);
        press(&mut f, VK_DELETE, false, false);
        assert!(f.is_empty());
        // Nothing left: the key belongs to the window.
        assert_eq!(press(&mut f, VK_BACK, false, false), None);
    }

    #[test]
    fn deletes_words_and_undoes_it() {
        let mut f = Field::default();
        f.set("uno dos tres");
        press(&mut f, VK_BACK, true, false);
        assert_eq!(f.text(), "uno dos ");
        press(&mut f, VK_BACK, true, false);
        assert_eq!(f.text(), "uno ");
        press(&mut f, VK_Z, true, false);
        assert_eq!(f.text(), "uno dos ");
        press(&mut f, VK_HOME, false, false);
        press(&mut f, VK_RIGHT, true, false);
        assert_eq!(f.caret, 4);
    }

    #[test]
    fn one_of_many_lines_keeps_them() {
        let mut f = Field { many_lines: true, ..Field::default() };
        f.insert("uno\r\ndos");
        press(&mut f, VK_RETURN, false, false);
        "tres".encode_utf16().for_each(|u| assert!(f.typed(u)));
        assert_eq!(f.text(), "uno\ndos\ntres");
        press(&mut f, VK_HOME, false, true);
        assert_eq!(&f.text[f.selected()], "tres");
        press(&mut f, VK_HOME, true, false);
        press(&mut f, VK_END, false, false);
        assert_eq!(f.caret(), 3);
        f.go_to(5, false);
        f.select_word();
        assert_eq!(&f.text[f.selected()], "dos");
    }

    #[test]
    fn pasted_lines_become_one() {
        let mut f = Field::default();
        f.insert("a\r\nb\tc");
        assert_eq!((f.text(), f.caret), ("a b c", 5));
    }
}
