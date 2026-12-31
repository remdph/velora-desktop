//! How the pages of Windows are drawn: groups of rows, each with its control.

use crate::pages::{Action, Builder};
use crate::system::{Button, Change, Control, Group, Panel, Row};
use std::cell::RefCell;
use std::collections::HashMap;
use velora_core::gfx::{Font, RectF, rect};
use velora_core::i18n::tr;
use velora_core::settings::ROW;
use velora_core::theme::schema::localized;
use velora_core::ui::{Align, Ui, id, on};
use windows::core::Interface;

thread_local! {
    /// Lines already worked out: a page has hundreds of texts, and it is laid out with every movement of the mouse.
    static KNOWN: RefCell<HashMap<u64, Vec<String>>> = RefCell::default();
}

/// Breaks a text into lines of a width.
pub fn wrap(ui: &Ui, text: &str, font: &Font, width: f32, most: usize) -> Vec<String> {
    let key = id((text, font.as_raw() as usize, width as i32, most));
    if let Some(lines) = KNOWN.with_borrow(|k| k.get(&key).cloned()) {
        return lines;
    }
    let lines = if ui.measure(text, font) <= width { text.lines().take(1).map(str::to_owned).collect() } else { broken(ui, text, font, width, most) };
    KNOWN.with_borrow_mut(|k| {
        if k.len() > 6000 {
            k.clear();
        }
        k.insert(key, lines.clone());
    });
    lines
}

fn broken(ui: &Ui, text: &str, font: &Font, width: f32, most: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let longer = lines.last().map(|l| format!("{l} {word}"));
        match longer {
            Some(longer) if ui.measure(&longer, font) <= width || lines.len() == most => *lines.last_mut().unwrap() = longer,
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

/// Width of what a row has at its right, in device-independent pixels.
fn room(ui: &Ui, control: &Control) -> f32 {
    match control {
        Control::None => 0.0,
        Control::Value(text) => (ui.measure(text, &ui.fonts.text) / ui.s + 4.0).min(340.0),
        Control::Switch(_) => 48.0,
        Control::Choice { .. } | Control::Field { .. } | Control::Secret(_) => 230.0,
        Control::Slider { .. } => 270.0,
        Control::Progress(_) => 200.0,
        Control::Buttons(list) => list.iter().map(|b| ui.button_width(&b.label) / ui.s + 8.0).sum(),
    }
}

impl Builder<'_, '_> {
    pub fn panel(&mut self, panel: &'static Panel) {
        let data = self.data;
        self.unsure();
        if let Some((_, trouble)) = data.trouble.as_ref().filter(|(name, _)| *name == panel.name) {
            self.alert(trouble);
        }
        let Some(shown) = data.system.get(panel.name) else {
            return self.note(tr("Asking Windows…", "Preguntando a Windows…"));
        };
        for group in &shown.groups {
            self.group(panel, group);
        }
    }

    /// Asks whether the screen can still be seen, and says how long is left to answer.
    fn unsure(&mut self) {
        let Some(left) = self.data.unsure else { return };
        let s = self.ui.s;
        let r = self.card(64.0);
        let keep = tr("Keep it", "Mantenerlo");
        let back = tr("Go back", "Volver");
        let (kw, bw) = (self.ui.button_width(keep), self.ui.button_width(back));
        let title = RectF { left: r.left + 18.0 * s, right: r.right - kw - bw - 50.0 * s, top: r.top + 11.0 * s, bottom: r.top + 33.0 * s };
        self.ui.text(tr("Can you see everything well?", "¿Lo ves todo bien?"), &self.ui.fonts.strong, title, self.ui.t.colors.text, Align::Left);
        let text = velora_core::i18n::fill(tr("Otherwise it goes back in {} s", "Si no contestas, vuelve a como estaba en {} s"), &[&left.to_string()]);
        self.ui.text(&text, &self.ui.fonts.small, RectF { top: r.top + 34.0 * s, bottom: r.bottom, ..title }, self.ui.t.colors.text_secondary, Align::Left);
        let top = r.top + 16.0 * s;
        if self.ui.button(id("unsure-back"), back, rect(r.right - 16.0 * s - bw, top, bw, 32.0 * s), false) {
            self.actions.push(Action::Confirm(false));
        }
        if self.ui.button(id("unsure-keep"), keep, rect(r.right - 24.0 * s - bw - kw, top, kw, 32.0 * s), true) {
            self.actions.push(Action::Confirm(true));
        }
        self.y += 8.0 * s;
    }

    fn alert(&mut self, text: &str) {
        let s = self.ui.s;
        let lines = wrap(self.ui, text, &self.ui.fonts.text, self.w - 70.0 * s, 4);
        let r = self.card(24.0 + 20.0 * lines.len() as f32);
        let mark = rect(r.left + 14.0 * s, r.top + 11.0 * s, 22.0 * s, 22.0 * s);
        self.ui.fill(mark, 11.0, self.ui.t.colors.danger);
        self.ui.text("!", &self.ui.fonts.strong, mark, on(self.ui.t.colors.danger), Align::Center);
        for (i, line) in lines.iter().enumerate() {
            let at = rect(r.left + 48.0 * s, r.top + (12.0 + 20.0 * i as f32) * s, self.w - 60.0 * s, 20.0 * s);
            self.ui.text(line, &self.ui.fonts.text, at, self.ui.t.colors.text, Align::Left);
        }
        self.y += 8.0 * s;
    }

    fn paragraph(&mut self, text: &str) {
        for line in wrap(self.ui, text, &self.ui.fonts.small, self.w - 4.0 * self.ui.s, 4) {
            self.note(&line);
            self.y -= 7.0 * self.ui.s;
        }
        self.y += 9.0 * self.ui.s;
    }

    fn group(&mut self, panel: &'static Panel, group: &Group) {
        if group.rows.is_empty() && group.empty.is_empty() {
            return;
        }
        if !group.title.is_empty() {
            let title = rect(self.x, self.y, self.w, 34.0 * self.ui.s);
            self.mark(|| format!("{ROW}{}", group.title), title);
            self.subheading(&group.title);
        }
        if !group.note.is_empty() {
            self.paragraph(&group.note);
        }
        if group.rows.is_empty() {
            self.paragraph(&group.empty);
        }
        for row in &group.rows {
            self.system_row(panel, row);
        }
        self.y += 10.0 * self.ui.s;
    }

    fn system_row(&mut self, panel: &'static Panel, row: &Row) {
        const LINE: f32 = 20.0;
        const SMALL: f32 = 18.0;
        let s = self.ui.s;
        let left = if row.glyph.is_some() { 54.0 } else { 18.0 };
        let taken = room(self.ui, &row.control);
        let width = (self.w - (left + taken + 16.0 + if taken > 0.0 { 20.0 } else { 0.0 }) * s).max(80.0 * s);
        let title = wrap(self.ui, &row.title, &self.ui.fonts.text, width, 2);
        let detail = wrap(self.ui, &row.detail, &self.ui.fonts.small, width, 3);
        let used = title.len() as f32 * LINE + detail.len() as f32 * SMALL + if row.bar.is_some() { 12.0 } else { 0.0 };
        let r = self.card((used + 22.0).max(50.0));
        self.mark(|| format!("{ROW}{}", row.title), r);
        if !self.ui.visible(&r) {
            return;
        }
        let middle = (r.top + r.bottom) / 2.0;
        if let Some(glyph) = row.glyph {
            self.ui.glyph(glyph, rect(r.left + 14.0 * s, middle - 14.0 * s, 28.0 * s, 28.0 * s), self.ui.t.colors.text);
        }
        let mut y = middle - used * s / 2.0;
        for line in &title {
            self.ui.text(line, &self.ui.fonts.text, rect(r.left + left * s, y, width, LINE * s), self.ui.t.colors.text, Align::Left);
            y += LINE * s;
        }
        for line in &detail {
            self.ui.text(line, &self.ui.fonts.small, rect(r.left + left * s, y, width, SMALL * s), self.ui.t.colors.text_secondary, Align::Left);
            y += SMALL * s;
        }
        if let Some(full) = row.bar {
            let track = rect(r.left + left * s, y + 6.0 * s, width.min(420.0 * s), 4.0 * s);
            self.ui.fill(track, 2.0, self.ui.t.colors.text_disabled);
            // Little room is something to look at.
            let color = if full > 0.92 { self.ui.t.colors.danger } else { self.ui.t.colors.accent };
            self.ui.fill(RectF { right: track.left + (track.right - track.left) * full.clamp(0.0, 1.0), ..track }, 2.0, color);
        }

        let right = r.right - 16.0 * s;
        let key = |part: usize| id((panel.name, row.key.as_str(), part));
        let mut did = |change: Change, question: Option<String>| {
            self.actions.push(Action::Panel { panel, key: row.key.clone(), change, question });
        };
        let field = rect(right - 230.0 * s, middle - 16.0 * s, 230.0 * s, 32.0 * s);
        match &row.control {
            Control::None => {}
            Control::Value(text) => {
                let at = RectF { left: right - taken * s, right, top: middle - 10.0 * s, bottom: middle + 12.0 * s };
                self.ui.text(text, &self.ui.fonts.text, at, self.ui.t.colors.text_secondary, Align::Right);
            }
            Control::Switch(now) => {
                if let Some(on) = self.ui.switch(key(0), *now, right, middle) {
                    did(Change::Switch(on), None);
                }
            }
            Control::Choice { options, at } => {
                let label = at.and_then(|i| options.get(i)).map_or("", String::as_str);
                if self.ui.dropdown(key(0), label, field) {
                    self.actions.push(Action::PanelChoose { panel, key: row.key.clone(), options: options.clone(), now: *at, at: field });
                }
            }
            Control::Slider { at, label } => {
                let track = rect(right - 270.0 * s, middle - 15.0 * s, 204.0 * s, 30.0 * s);
                if let Some(at) = self.ui.slider(key(0), *at, track) {
                    did(Change::Slide(at), None);
                }
                let at = rect(right - 62.0 * s, middle - 10.0 * s, 62.0 * s, 22.0 * s);
                self.ui.text(label, &self.ui.fonts.text, at, self.ui.t.colors.text_secondary, Align::Right);
            }
            Control::Progress(at) => {
                let track = rect(right - 200.0 * s, middle - 2.0 * s, 200.0 * s, 4.0 * s);
                self.ui.fill(track, 2.0, self.ui.t.colors.text_disabled);
                let (from, to) = match at {
                    Some(at) => (0.0, at.clamp(0.0, 1.0)),
                    None => {
                        // It goes from one side to the other.
                        let turn = (self.data.started.elapsed().as_secs_f32() / 1.6).fract() * 1.4 - 0.4;
                        (turn.max(0.0), (turn + 0.4).min(1.0))
                    }
                };
                let part = RectF { left: track.left + 200.0 * s * from, right: track.left + 200.0 * s * to, ..track };
                self.ui.fill(part, 2.0, self.ui.t.colors.accent);
            }
            Control::Field { text, hint } => {
                let empty = text.is_empty();
                if self.ui.field(key(0), if empty { hint } else { text }, field, Align::Left) {
                    self.actions.push(Action::PanelEdit { panel, key: row.key.clone(), text: text.clone(), at: field, secret: false });
                }
            }
            Control::Secret(hint) => {
                if self.ui.field(key(0), hint, field, Align::Left) {
                    self.actions.push(Action::PanelEdit { panel, key: row.key.clone(), text: String::new(), at: field, secret: true });
                }
            }
            Control::Buttons(list) => {
                let mut x = right - taken * s + 8.0 * s;
                for (i, Button { label, primary, question }) in list.iter().enumerate() {
                    let w = self.ui.button_width(label);
                    if self.ui.button(key(i), label, rect(x, middle - 16.0 * s, w, 32.0 * s), *primary) {
                        did(Change::Press(i), question.clone());
                    }
                    x += w + 8.0 * s;
                }
            }
        }
    }

    /// The pages of Windows a search leads to, and which of their rows.
    pub fn panel_results(&mut self, query: &str) -> usize {
        let mut found = 0;
        let has = |text: &str| query.split_whitespace().all(|word| text.contains(word));
        for page in crate::pages::PAGES.iter() {
            let Some(panel) = page.panel else { continue };
            let place = localized(page.title);
            let names = format!("{} {} {}", page.title.0, page.title.1, page.words).to_lowercase();
            // What it always has, and what it had the last time it was open.
            let mut rows: Vec<String> =
                page.rows.iter().filter(|r| has(&format!("{} {}", r.0, r.1).to_lowercase())).map(|r| localized(*r).to_owned()).collect();
            for group in self.data.system.get(panel.name).into_iter().flat_map(|s| &s.groups) {
                for row in &group.rows {
                    if has(&format!("{} {} {}", row.title, row.detail, group.title).to_lowercase()) && !rows.contains(&row.title) {
                        rows.push(row.title.clone());
                    }
                }
            }
            rows.truncate(4);
            if !has(&names) && rows.is_empty() {
                continue;
            }
            found += 1;
            let s = self.ui.s;
            let r = self.card(60.0);
            let touch = self.ui.touch(id(("found", panel.name)), r);
            if touch.hover {
                self.ui.fill(r, 6.0, self.ui.t.window.item_hover);
            }
            let middle = (r.top + r.bottom) / 2.0;
            self.ui.glyph(page.glyph, rect(r.left + 14.0 * s, middle - 14.0 * s, 28.0 * s, 28.0 * s), self.ui.t.colors.text);
            let text = if rows.is_empty() { tr("Settings of Windows", "Ajustes de Windows").to_owned() } else { rows.join(" · ") };
            let at = |top: f32| rect(r.left + 54.0 * s, r.top + top * s, self.w - 110.0 * s, 22.0 * s);
            self.ui.text(place, &self.ui.fonts.text, at(9.0), self.ui.t.colors.text, Align::Left);
            self.ui.text(&text, &self.ui.fonts.small, at(31.0), self.ui.t.colors.text_secondary, Align::Left);
            let arrow = rect(r.right - 40.0 * s, middle - 14.0 * s, 28.0 * s, 28.0 * s);
            self.ui.text("\u{E76C}", &self.ui.fonts.small_glyphs, arrow, self.ui.t.colors.text_secondary, Align::Center);
            if touch.clicked {
                self.actions.push(Action::Go(panel.name, rows.first().map(|r| format!("{ROW}{r}")).unwrap_or_default()));
            }
        }
        found
    }
}
