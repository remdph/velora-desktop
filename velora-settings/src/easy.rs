//! The simple way of a page: a few settings that change many options at once. See [`velora_core::theme::simple`].

use crate::pages::{Action, Builder};
use velora_core::gfx::{RectF, rect};
use velora_core::i18n::tr;
use velora_core::settings::{self, SIMPLE};
use velora_core::theme::schema::localized;
use velora_core::theme::color::{Paint, parse_paint};
use velora_core::theme::simple::{Block, Simple, Way};
use velora_core::ui::{Align, id, inset};

/// The accent is also the only colour that can be any other.
const OWN_COLOR: &str = "colors.accent";

impl Builder<'_, '_> {
    /// Whether the page shows what matters the most, or everything.
    pub fn is_simple(&self) -> bool {
        self.local.view.unwrap_or(self.data.config["settings"]["mode"] != "advanced")
    }

    /// At the right of the title: how much the page shows.
    pub fn mode_switch(&mut self, top: f32) {
        let s = self.ui.s;
        let labels = [tr("Simple", "Simple"), tr("Advanced", "Avanzado")];
        let w = self.segments_width(&labels);
        let r = rect(self.x + self.w - w, top, w, 32.0 * s);
        let now = !self.is_simple() as usize;
        if let Some(which) = self.segments("mode", &labels, Some(now), r).filter(|w| *w != now) {
            self.actions.push(Action::ShowEverything(which == 1));
        }
    }

    pub fn easy(&mut self, blocks: &'static [Block]) {
        if !self.ui.t.transparency {
            self.note(tr("Windows has its transparency effects off, so nothing is transparent.", "Windows tiene apagados los efectos de transparencia, así que nada se verá transparente."));
        }
        for block in blocks {
            self.subheading(localized(block.title));
            for one in block.items {
                match one.item() {
                    Some((scope, item)) => self.row(scope, &item, None),
                    None => self.easy_row(one, None),
                }
            }
            self.y += 10.0 * self.ui.s;
        }
    }

    pub fn easy_row(&mut self, one: &'static Simple, place: Option<&str>) {
        let s = self.ui.s;
        let detail = place.unwrap_or(localized(one.detail));
        let choices = one.choices();
        let tint = matches!(one.way, Way::Tint { .. });
        let taken = match one.way {
            Way::Tint { paths, .. } => 34.0 * (choices.len() + (paths == [OWN_COLOR]) as usize) as f32,
            Way::Font(_) => 230.0,
            _ if choices.is_empty() => 272.0,
            _ => (self.segments_width(&choices) / s).min(460.0),
        };
        // What does not fit beside its name goes below.
        let below = self.w / s - taken < 300.0;
        let tall = if detail.is_empty() { 50.0 } else { 60.0 };
        let r = self.card(if below { tall + 40.0 } else { tall });
        self.mark(|| format!("{SIMPLE}{}", one.id), r);
        if !self.ui.visible(&r) {
            return;
        }
        let head = RectF { bottom: r.top + tall * s, ..r };
        let label = RectF { left: r.left + 18.0 * s, right: if below { r.right - 60.0 * s } else { r.right - (taken + 60.0) * s }, ..head };
        if detail.is_empty() {
            self.ui.text(one.title(), &self.ui.fonts.text, label, self.ui.t.colors.text, Align::Left);
        } else {
            let first = RectF { top: r.top + 9.0 * s, bottom: r.top + 31.0 * s, ..label };
            let second = RectF { top: r.top + 31.0 * s, bottom: r.top + 50.0 * s, ..label };
            self.ui.text(one.title(), &self.ui.fonts.text, first, self.ui.t.colors.text, Align::Left);
            self.ui.text(detail, &self.ui.fonts.small, second, self.ui.t.colors.text_secondary, Align::Left);
        }
        let right = r.right - 16.0 * s;
        let middle = if below { r.bottom - 26.0 * s } else { (r.top + r.bottom) / 2.0 };
        let key = |part: &str| id(("easy", one.id, part, place.is_some()));
        let values = self.data.values();

        if tint {
            self.tints(one, &choices, right - taken * s, middle);
        } else if let Way::Font(paths) = one.way {
            let at = rect(right - 230.0 * s, middle - 16.0 * s, 230.0 * s, 32.0 * s);
            let now = velora_core::config::at(&self.data.theme, paths[0]).as_str().unwrap_or_default();
            if self.ui.dropdown(key("font"), now, at) {
                self.actions.push(Action::ChooseFont { paths: paths.iter().map(|p| p.to_string()).collect(), at });
            }
        } else if choices.is_empty() {
            let at = one.position(&values).unwrap_or(0.5);
            let track = rect(right - 270.0 * s, middle - 15.0 * s, 204.0 * s, 30.0 * s);
            // Where things are as the theme has them.
            if !matches!(one.way, Way::Terminal) {
                let x = (track.left + track.right) / 2.0;
                self.ui.fill(rect(x - s.floor(), middle - 7.0 * s, 2.0 * s.floor(), 14.0 * s), 1.0, self.ui.t.colors.text_disabled);
            }
            if let Some(to) = self.ui.slider(key("slider"), at as f32, track) {
                let changes = one.slide(to as f64, &values);
                self.actions.push(Action::Change(changes));
            }
            let reading = rect(right - 64.0 * s, middle - 11.0 * s, 64.0 * s, 22.0 * s);
            self.ui.text(&one.reading(at), &self.ui.fonts.text, reading, self.ui.t.colors.text_secondary, Align::Right);
        } else {
            let now = one.choice(&values);
            let needed = self.segments_width(&choices);
            if needed <= 461.0 * s {
                let at = rect(right - needed, middle - 16.0 * s, needed, 32.0 * s);
                if let Some(which) = self.segments(one.id, &choices, now, at).filter(|w| Some(*w) != now) {
                    self.actions.push(Action::Change(one.choose(which, &values)));
                }
            } else {
                let at = rect(right - 230.0 * s, middle - 16.0 * s, 230.0 * s, 32.0 * s);
                let label = now.map_or(tr("My own", "A mi manera"), |i| choices[i]);
                if self.ui.dropdown(key("look"), label, at) {
                    self.actions.push(Action::ChooseLook { one, at });
                }
            }
        }
        if one.is_changed(&values) && !matches!(one.way, Way::Mode) {
            let undo = rect(if below { right - 30.0 * s } else { right - (taken + 34.0) * s }, (head.top + head.bottom) / 2.0 - 14.0 * s, 28.0 * s, 28.0 * s);
            if self.ui.icon_button(key("undo"), '\u{E7A7}', undo) {
                self.actions.push(Action::Change(one.reset()));
            }
        }
        if one.way_is_accent() && self.local.expanded.as_deref() == Some(OWN_COLOR) {
            let now = velora_core::config::at(&self.data.theme, OWN_COLOR).as_str().unwrap_or_default().to_owned();
            self.picker(velora_core::theme::schema::Scope::Theme, OWN_COLOR, &now);
        }
    }

    /// Colours to choose from, as round samples.
    fn tints(&mut self, one: &'static Simple, names: &[&'static str], left: f32, middle: f32) {
        let Way::Tint { paths, colors } = one.way else { return };
        let s = self.ui.s;
        let values = self.data.values();
        let now = one.choice(&values);
        let sample = |i: usize| rect(left + (34.0 * i as f32 + 4.0) * s, middle - 13.0 * s, 26.0 * s, 26.0 * s);
        for (i, (_, color)) in colors.iter().enumerate() {
            let r = sample(i);
            let touch = self.ui.touch(id(("tint", one.id, i)), r);
            let shown = if color.is_empty() { velora_core::config::at(&self.data.theme_base, paths[0]).as_str().unwrap_or_default() } else { color };
            let paint = match parse_paint(shown) {
                Some(Paint::System) => velora_core::theme::windows_accent(self.ui.t.dark),
                _ => self.color(shown),
            };
            if now == Some(i) || touch.hover {
                let ring = if now == Some(i) { self.ui.t.colors.text } else { self.ui.t.colors.text_disabled };
                self.ui.stroke(inset(r, -3.0 * s, -3.0 * s), 16.0, ring);
            }
            self.ui.fill(r, 13.0, paint);
            self.ui.stroke(r, 13.0, self.ui.t.colors.stroke);
            // Those that follow something else say so.
            if *color == "system" || color.is_empty() || *color == "accent" {
                let glyph = if *color == "system" { '\u{E770}' } else if color.is_empty() { '\u{E771}' } else { '\u{E790}' };
                self.ui.text(&glyph.to_string(), &self.ui.fonts.small_glyphs, r, velora_core::ui::on(paint), Align::Center);
            }
            if touch.hover {
                self.local.hint = Some((names[i], r));
            }
            if touch.clicked && now != Some(i) {
                self.actions.push(Action::Change(one.choose(i, &values)));
            }
        }
        if paths == [OWN_COLOR] {
            let r = sample(colors.len());
            if now.is_none() {
                self.ui.stroke(inset(r, -3.0 * s, -3.0 * s), 16.0, self.ui.t.colors.text);
                let text = velora_core::config::at(&self.data.theme, OWN_COLOR).as_str().unwrap_or_default().to_owned();
                self.ui.fill(r, 13.0, self.color(&text));
            }
            if self.ui.icon_button(id(("tint", "other")), '\u{E70F}', r) {
                self.actions.push(Action::Expand(OWN_COLOR.into()));
            }
        }
    }

    /// Says what is under the mouse, over everything else.
    pub fn hint(&mut self) {
        let Some((text, at)) = self.local.hint.take() else { return };
        let s = self.ui.s;
        let w = self.ui.measure(text, &self.ui.fonts.small) + 18.0 * s;
        let x = ((at.left + at.right - w) / 2.0).min(self.x + self.w - w);
        let r = rect(x, at.top - 34.0 * s, w, 26.0 * s);
        self.ui.fill(r, 5.0, self.ui.t.window.control);
        self.ui.stroke(r, 5.0, self.ui.t.colors.stroke);
        self.ui.text(text, &self.ui.fonts.small, r, self.ui.t.colors.text, Align::Center);
    }

    fn segments_width(&self, labels: &[&str]) -> f32 {
        labels.iter().map(|l| (self.ui.measure(l, &self.ui.fonts.text) + 26.0 * self.ui.s).round()).sum::<f32>() + 6.0 * self.ui.s
    }

    /// A few choices side by side. Returns the one that was clicked.
    fn segments(&mut self, name: &str, labels: &[&str], now: Option<usize>, r: RectF) -> Option<usize> {
        let s = self.ui.s;
        self.ui.fill(r, self.ui.t.shape.radius + 2.0, self.ui.t.window.control);
        self.ui.stroke(r, self.ui.t.shape.radius + 2.0, self.ui.t.colors.stroke);
        let (mut x, mut clicked) = (r.left + 3.0 * s, None);
        for (i, label) in labels.iter().enumerate() {
            let w = (self.ui.measure(label, &self.ui.fonts.text) + 26.0 * s).round();
            let part = rect(x, r.top + 3.0 * s, w, r.bottom - r.top - 6.0 * s);
            let touch = self.ui.touch(id(("segment", name, i)), part);
            let mut color = self.ui.t.colors.text;
            if now == Some(i) {
                self.ui.fill(part, self.ui.t.shape.radius, self.ui.t.colors.accent);
                color = velora_core::ui::on(self.ui.t.colors.accent);
            } else if touch.hover {
                self.ui.fill(part, self.ui.t.shape.radius, self.ui.t.window.item_hover);
            }
            self.ui.text(label, &self.ui.fonts.text, part, color, Align::Center);
            if touch.clicked {
                clicked = Some(i);
            }
            x += w;
        }
        clicked
    }

    /// Notes where something is when somebody came looking for it, and makes it stand out for a moment.
    pub fn mark(&mut self, name: impl FnOnce() -> String, r: RectF) {
        if self.local.wanted.is_none() && self.local.shown.is_none() {
            return;
        }
        let name = name();
        if self.local.wanted.as_ref() == Some(&name) && self.local.spot.is_none() {
            self.local.spot = Some(r);
        }
        if let Some((shown, since)) = &self.local.shown
            && *shown == name
        {
            let left = 1.0 - since.elapsed().as_secs_f32() / crate::pages::MARKED;
            if left > 0.0 {
                let s = self.ui.s;
                let color = self.ui.t.colors.accent.faded(left.min(0.35) / 0.35);
                self.ui.fill(r, 6.0, color.faded(0.14));
                self.ui.stroke(r, 6.0, color);
                self.ui.stroke(inset(r, s, s), 6.0, color);
            }
        }
    }
}

trait Accent {
    fn way_is_accent(&self) -> bool;
}

impl Accent for Simple {
    fn way_is_accent(&self) -> bool {
        matches!(self.way, Way::Tint { paths, .. } if paths == [OWN_COLOR])
    }
}

/// Which way of a page has what somebody came looking for, when it is only in one of them.
pub fn view_with(page: &settings::Page, target: &str) -> Option<bool> {
    if page.simple.is_empty() || target.is_empty() {
        return None;
    }
    if target.starts_with(SIMPLE) {
        return Some(true);
    }
    let both = page.simple.iter().flat_map(|b| b.items).filter_map(Simple::item).any(|(scope, item)| settings::target_of(scope, item.path) == target);
    if both { None } else { Some(false) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_that_is_found_is_in_some_view() {
        let page = |name: &str| settings::PAGES.iter().find(|p| p.name == name).unwrap();
        assert_eq!(view_with(page("dock"), "simple:dock-size"), Some(true));
        assert_eq!(view_with(page("dock"), "look:dock.height"), Some(false));
        assert_eq!(view_with(page("dock"), "option:dock.auto_hide"), None);
        assert_eq!(view_with(page("dock"), ""), None);
        assert_eq!(view_with(page("system"), "option:system.language"), None);
    }
}
