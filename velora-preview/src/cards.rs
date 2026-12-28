//! Questions in the middle of the window: a password, how to export, a new size, a signature.

use crate::bars::Action;
use crate::files::After;
use crate::geometry::{Point, inside};
use crate::marks::{Form, Mark};
use crate::output::Kind;
use crate::picture;
use crate::store::Store;
use crate::window::Window;
use std::path::PathBuf;
use velora_core::field::{Field, Look};
use velora_core::gfx::{self, RectF, rect};
use velora_core::i18n::tr;
use velora_core::theme::Color;
use velora_core::ui::{Align, Event, Ui, height, id, inset, width};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub enum Card {
    Password { path: PathBuf, field: Field, wrong: bool },
    Export { kinds: Vec<Kind>, kind: Kind, quality: f32, dpi: f32, all: bool, many: bool },
    Size { fields: [Field; 2], focus: usize, percent: bool, keep: bool, before: (u32, u32) },
    GoTo { field: Field, count: usize },
    Sign { strokes: Vec<Vec<Point>> },
    /// There are changes that are not saved.
    Leaving,
    Sure { title: String, text: String, accept: String },
    Message { title: String, text: String },
}

#[derive(Clone, Debug)]
pub enum Press {
    Cancel,
    Accept,
    /// Go without saving.
    Drop,
    Kind(Kind),
    Quality(f32),
    Dpi(f32),
    All(bool),
    Focus(usize),
    Percent(bool),
    Keep(bool),
    Clear,
    Ink(Point, bool),
}

/// Pixels per inch that make sense for a page.
const DPIS: [f32; 5] = [72.0, 96.0, 150.0, 200.0, 300.0];

impl Window {
    // Opening them.

    pub fn show_password(&self, path: PathBuf, wrong: bool) {
        self.card.replace(Some(Card::Password { path, field: Field::hidden(), wrong }));
        self.invalidate();
    }

    pub fn show_export(&self) {
        let pdf = self.is_pdf();
        let mut kinds: Vec<Kind> = picture::FORMATS.into_iter().filter(|f| f.is_there()).map(Kind::Picture).collect();
        kinds.insert(0, Kind::Pdf);
        let many = self.story.borrow().count() > 1;
        let kind = if pdf { Kind::Pdf } else { kinds[1] };
        self.card.replace(Some(Card::Export { kinds, kind, quality: self.options.borrow().quality / 100.0, dpi: 150.0, all: pdf || self.target_pages().len() > 1, many }));
        self.invalidate();
    }

    pub fn show_size(&self) {
        let Some(page) = self.page(self.stage.current()) else { return };
        let before = page.pixels_wanted();
        let field = |v: u32| {
            let mut f = Field::default();
            f.set(&v.to_string());
            f.select_all();
            f
        };
        self.card.replace(Some(Card::Size { fields: [field(before.0), field(before.1)], focus: 0, percent: false, keep: true, before }));
        self.invalidate();
    }

    pub fn show_go_to(&self) {
        self.card.replace(Some(Card::GoTo { field: Field::default(), count: self.story.borrow().count() }));
        self.invalidate();
    }

    pub fn show_sign(&self) {
        self.card.replace(Some(Card::Sign { strokes: Vec::new() }));
        self.invalidate();
    }

    pub fn show_leaving(&self) {
        self.after.borrow_mut().get_or_insert(After::Close);
        self.card.replace(Some(Card::Leaving));
        self.invalidate();
    }

    pub fn show_message(&self, title: &str, text: &str) {
        velora_core::log!("{title}: {text}");
        self.card.replace(Some(Card::Message { title: title.to_owned(), text: text.to_owned() }));
        self.invalidate();
    }

    // Painting them.

    pub fn paint_card(&self, ui: &Ui, out: &mut Vec<Action>) {
        let (s, colors) = (ui.s, &ui.t.colors);
        let mut card = self.card.borrow_mut();
        let Some(card) = card.as_mut() else { return };
        let (cw, ch) = self.client();
        if let Some(c) = ui.canvas {
            c.fill(rect(0.0, 0.0, cw as f32, ch as f32), Color::rgba(0, 0, 0, 90));
        }
        let (w, h) = match card {
            Card::Password { .. } => (380.0, 206.0),
            Card::Export { kind, many, .. } => (420.0, 232.0 + if matches!(kind, Kind::Picture(_)) { 60.0 } else { 0.0 } + if *many { 44.0 } else { 0.0 }),
            Card::Size { .. } => (380.0, 296.0),
            Card::GoTo { .. } => (320.0, 176.0),
            Card::Sign { .. } => (560.0, 350.0),
            Card::Leaving => (440.0, 190.0),
            Card::Sure { .. } => (440.0, 236.0),
            Card::Message { .. } => (420.0, 196.0),
        };
        let (w, h) = ((w * s).min(cw as f32 - 20.0), (h * s).min(ch as f32 - 20.0));
        let r = rect(((cw as f32 - w) / 2.0).round(), ((ch as f32 - h) / 2.2).round(), w, h);
        if let Some(c) = ui.canvas {
            self.card_back(c, ui, r, 9.0);
        }
        let inner = inset(r, 22.0 * s, 18.0 * s);
        let head = |text: &str| ui.text(text, &ui.fonts.strong, rect(inner.left, inner.top, width(&inner), 26.0 * s), colors.text, Align::Left);
        let words = |text: &str, y: f32| {
            if let (Some(c), Ok(font)) = (ui.canvas, ui.gfx.reading_font(&ui.t.fonts.text, ui.t.window.font_size * s, gfx::REGULAR, 1.4))
                && let Ok(layout) = ui.gfx.layout(text, &font, width(&inner), 200.0 * s)
            {
                c.text(&layout, inner.left, y, colors.text_secondary);
            }
        };
        let press = |p: Press| Action::Card(p);
        // From the right: what is most likely wanted goes last.
        let mut right = inner.right;
        let mut button = |text: &str, primary: bool, p: Press, out: &mut Vec<Action>| {
            let w = ui.button_width(text).max(88.0 * s);
            let b = rect(right - w, inner.bottom - 32.0 * s, w, 32.0 * s);
            right = b.left - 8.0 * s;
            if ui.button(id(("card", text)), text, b, primary) {
                out.push(press(p));
            }
        };
        let look = Look { font: &ui.fonts.text, text: colors.text, hint: colors.text_secondary, selection: colors.selection, caret: colors.accent };
        let entry = |field: &mut Field, r: RectF, focused: bool, hint: &str, key: usize, out: &mut Vec<Action>| {
            let touch = ui.touch(id(("entry", key)), r);
            ui.control(r, touch);
            if focused {
                ui.fill(rect(r.left + 3.0 * s, r.bottom - 2.0 * s, width(&r) - 6.0 * s, 2.0 * s), 1.0, colors.accent);
            }
            let area = inset(r, 10.0 * s, 0.0);
            if ui.event == Event::Press && touch.held {
                field.click(ui.gfx, &ui.fonts.text, area, ui.pointer.0, false);
                out.push(press(Press::Focus(key)));
            }
            if let Some(c) = ui.canvas {
                let _ = field.draw(c, ui.gfx, area, &look, hint, focused && self.lit.get());
            }
        };
        match card {
            Card::Password { path, field, wrong } => {
                head(tr("This document has a password", "Este documento tiene contraseña"));
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                ui.text(&name, &ui.fonts.small, rect(inner.left, inner.top + 28.0 * s, width(&inner), 20.0 * s), colors.text_secondary, Align::Left);
                entry(field, rect(inner.left, inner.top + 58.0 * s, width(&inner), 36.0 * s), true, tr("Password", "Contraseña"), 0, out);
                if *wrong {
                    ui.text(tr("That is not it.", "No es esa."), &ui.fonts.small, rect(inner.left, inner.top + 98.0 * s, width(&inner), 20.0 * s), colors.danger, Align::Left);
                }
                button(tr("Open", "Abrir"), true, Press::Accept, out);
                button(tr("Cancel", "Cancelar"), false, Press::Cancel, out);
            }
            Card::Export { kinds, kind, quality, dpi, all, many } => {
                head(tr("Export", "Exportar"));
                let each = ((width(&inner) + 6.0 * s) / kinds.len() as f32 - 6.0 * s).min(80.0 * s);
                for (i, k) in kinds.iter().enumerate() {
                    let b = rect(inner.left + i as f32 * (each + 6.0 * s), inner.top + 38.0 * s, each, 34.0 * s);
                    let touch = ui.touch(id(("kind", i)), b);
                    if k == kind {
                        ui.fill(b, ui.t.shape.radius, colors.accent.faded(0.3));
                        ui.stroke(b, ui.t.shape.radius, colors.accent);
                    } else {
                        ui.control(b, touch);
                    }
                    ui.text(k.name(), &ui.fonts.small, b, colors.text, Align::Center);
                    if touch.clicked {
                        out.push(press(Press::Kind(*k)));
                    }
                }
                let mut y = inner.top + 88.0 * s;
                let line = |y: f32| rect(inner.left, y, width(&inner), 34.0 * s);
                let label = |text: &str, y: f32| ui.text(text, &ui.fonts.text, line(y), colors.text, Align::Left);
                match kind {
                    Kind::Pdf => {
                        words(tr("What is written on the pages can still be changed later.", "Lo que está escrito en las páginas se podrá cambiar después."), y + 6.0 * s);
                        y += 46.0 * s;
                    }
                    Kind::Picture(f) => {
                        if self.is_pdf() {
                            label(tr("Resolution", "Resolución"), y);
                            for (i, d) in DPIS.into_iter().enumerate() {
                                let b = rect(inner.right - (DPIS.len() - i) as f32 * 52.0 * s + 4.0 * s, y + 2.0 * s, 48.0 * s, 30.0 * s);
                                let touch = ui.touch(id(("dpi", i)), b);
                                if *dpi == d { ui.fill(b, ui.t.shape.radius, colors.accent.faded(0.3)) } else { ui.control(b, touch) }
                                ui.text(&format!("{d:.0}"), &ui.fonts.small, b, colors.text, Align::Center);
                                if touch.clicked {
                                    out.push(press(Press::Dpi(d)));
                                }
                            }
                            y += 46.0 * s;
                        }
                        if f.has_quality() {
                            label(tr("Quality", "Calidad"), y);
                            let bar = rect(inner.left + 110.0 * s, y, width(&inner) - 160.0 * s, 34.0 * s);
                            if let Some(v) = ui.slider(id("quality"), (*quality - 0.2) / 0.8, bar) {
                                out.push(press(Press::Quality(0.2 + v * 0.8)));
                            }
                            ui.text(&format!("{:.0} %", *quality * 100.0), &ui.fonts.text, line(y), colors.text, Align::Right);
                            y += 46.0 * s;
                        }
                    }
                }
                if *many {
                    label(tr("All the pages", "Todas las páginas"), y);
                    if let Some(on) = ui.switch(id("all"), *all, inner.right, y + 17.0 * s) {
                        out.push(press(Press::All(on)));
                    }
                }
                button(tr("Export…", "Exportar…"), true, Press::Accept, out);
                button(tr("Cancel", "Cancelar"), false, Press::Cancel, out);
            }
            Card::Size { fields, focus, percent, keep, before } => {
                head(tr("Adjust size", "Ajustar tamaño"));
                ui.text(&format!("{} {} × {}", tr("Now:", "Ahora:"), before.0, before.1), &ui.fonts.small, rect(inner.left, inner.top + 28.0 * s, width(&inner), 20.0 * s), colors.text_secondary, Align::Left);
                for (i, (field, name)) in fields.iter_mut().zip([tr("Width", "Ancho"), tr("Height", "Alto")]).enumerate() {
                    let y = inner.top + (58.0 + i as f32 * 42.0) * s;
                    ui.text(name, &ui.fonts.text, rect(inner.left, y, 90.0 * s, 34.0 * s), colors.text, Align::Left);
                    entry(field, rect(inner.left + 100.0 * s, y, 120.0 * s, 34.0 * s), *focus == i, "", i, out);
                    ui.text(if *percent { "%" } else { tr("pixels", "píxeles") }, &ui.fonts.text, rect(inner.left + 230.0 * s, y, 80.0 * s, 34.0 * s), colors.text_secondary, Align::Left);
                }
                let y = inner.top + 146.0 * s;
                for (i, (text, on)) in [(tr("In percentage", "En porcentaje"), *percent), (tr("Keep the proportions", "Mantener las proporciones"), *keep)].into_iter().enumerate() {
                    let y = y + i as f32 * 34.0 * s;
                    ui.text(text, &ui.fonts.text, rect(inner.left, y, width(&inner), 32.0 * s), colors.text, Align::Left);
                    if let Some(on) = ui.switch(id(("size", i)), on, inner.right, y + 16.0 * s) {
                        out.push(press(if i == 0 { Press::Percent(on) } else { Press::Keep(on) }));
                    }
                }
                button(tr("Adjust", "Ajustar"), true, Press::Accept, out);
                button(tr("Cancel", "Cancelar"), false, Press::Cancel, out);
            }
            Card::GoTo { field, count } => {
                head(tr("Go to page", "Ir a la página"));
                entry(field, rect(inner.left, inner.top + 42.0 * s, width(&inner), 36.0 * s), true, &format!("1 – {count}"), 0, out);
                button(tr("Go", "Ir"), true, Press::Accept, out);
                button(tr("Cancel", "Cancelar"), false, Press::Cancel, out);
            }
            Card::Sign { strokes } => {
                head(tr("Draw your signature", "Dibuja tu firma"));
                let pad = self.sign_pad(inner, s);
                let touch = ui.touch(id("pad"), pad);
                ui.fill(pad, 6.0, Color::rgb(255, 255, 255));
                ui.stroke(pad, 6.0, colors.stroke);
                ui.fill(rect(pad.left + 24.0 * s, pad.bottom - 46.0 * s, width(&pad) - 48.0 * s, 1.0), 0.0, Color::rgb(0xC8, 0xC8, 0xC8));
                if touch.moved && inside(&pad, ui.pointer) {
                    let p = ((ui.pointer.0 - pad.left) / s, (ui.pointer.1 - pad.top) / s);
                    out.push(press(Press::Ink(p, ui.event == Event::Press)));
                }
                if let Some(c) = ui.canvas {
                    for stroke in strokes.iter().filter(|s| !s.is_empty()) {
                        let points: Vec<Point> = stroke.iter().map(|p| (pad.left + p.0 * s, pad.top + p.1 * s)).collect();
                        let mark = Mark { width: 2.6 * s, line: Some([15, 15, 40, 255]), ..Mark::drawn(Form::Sign, &[points]) };
                        let _ = mark.paint(c, ui.gfx);
                    }
                }
                let ready = !strokes.is_empty();
                button(tr("Done", "Listo"), ready, Press::Accept, out);
                button(tr("Cancel", "Cancelar"), false, Press::Cancel, out);
                button(tr("Clear", "Borrar"), false, Press::Clear, out);
            }
            Card::Leaving => {
                let name = self.file().and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
                head(tr("Save the changes?", "¿Guardar los cambios?"));
                words(&format!("{name}\n{}", tr("If you do not save them, they will be lost.", "Si no los guardas, se perderán.")), inner.top + 36.0 * s);
                button(tr("Save", "Guardar"), true, Press::Accept, out);
                button(tr("Do not save", "No guardar"), false, Press::Drop, out);
                button(tr("Cancel", "Cancelar"), false, Press::Cancel, out);
            }
            Card::Sure { title, text, accept } => {
                head(title);
                words(text, inner.top + 36.0 * s);
                button(accept, true, Press::Accept, out);
                button(tr("Cancel", "Cancelar"), false, Press::Cancel, out);
            }
            Card::Message { title, text } => {
                head(title);
                words(text, inner.top + 36.0 * s);
                button(tr("OK", "Aceptar"), true, Press::Cancel, out);
            }
        }
        let _ = height(&r);
    }

    fn sign_pad(&self, inner: RectF, s: f32) -> RectF {
        RectF { top: inner.top + 38.0 * s, bottom: inner.bottom - 46.0 * s, ..inner }
    }

    // Answering them.

    pub fn card_press(&self, press: Press) {
        let mut card = self.card.borrow_mut();
        match (press, card.as_mut()) {
            (Press::Cancel, _) => {
                let password = matches!(*card, Some(Card::Password { .. }));
                *card = None;
                drop(card);
                self.after.replace(None);
                if password && self.is_empty() {
                    self.leave();
                }
            }
            (Press::Accept, _) => {
                drop(card);
                self.accept_card();
            }
            (Press::Drop, _) => {
                *card = None;
                drop(card);
                let after = self.after.take().unwrap_or(After::Close);
                self.go_on(after);
            }
            (Press::Kind(k), Some(Card::Export { kind, .. })) => *kind = k,
            (Press::Quality(q), Some(Card::Export { quality, .. })) => *quality = q,
            (Press::Dpi(d), Some(Card::Export { dpi, .. })) => *dpi = d,
            (Press::All(a), Some(Card::Export { all, .. })) => *all = a,
            (Press::Focus(i), Some(Card::Size { focus, .. })) => *focus = i,
            (Press::Percent(on), Some(Card::Size { fields, percent, before, .. })) => {
                let sizes = [before.0, before.1];
                for (f, whole) in fields.iter_mut().zip(sizes) {
                    let v: f32 = f.text().trim().replace(',', ".").parse().unwrap_or(0.0);
                    let new = if on { v / whole as f32 * 100.0 } else { v / 100.0 * whole as f32 };
                    f.set(&format!("{:.0}", new));
                }
                *percent = on;
            }
            (Press::Keep(on), Some(Card::Size { keep, .. })) => *keep = on,
            (Press::Clear, Some(Card::Sign { strokes })) => strokes.clear(),
            (Press::Ink(p, first), Some(Card::Sign { strokes })) => {
                if first || strokes.is_empty() {
                    strokes.push(Vec::new());
                }
                let last = strokes.last_mut().expect("there is one");
                if last.last().is_none_or(|l: &Point| (l.0 - p.0).hypot(l.1 - p.1) > 1.5) {
                    last.push(p);
                }
            }
            _ => {}
        }
    }

    fn accept_card(&self) {
        let Some(card) = self.card.take() else { return };
        match card {
            Card::Password { path, field, .. } => self.load_pdf(path, Some(field.text().to_owned())),
            Card::Export { kind, quality, dpi, all, many, .. } => self.export(kind, quality, dpi, all || !many),
            Card::Size { fields, percent, before, .. } => {
                let [w, h] = size_wanted(&fields, percent, before);
                if w > 0 && h > 0 && w <= picture::LIMIT && h <= picture::LIMIT {
                    let index = self.stage.current();
                    self.story.borrow_mut().change_page(index, tr("the size", "el tamaño"), false, |p| p.target = Some((w, h)));
                } else {
                    self.show_message(tr("That size cannot be", "Ese tamaño no es posible"), tr("From 1 to 16384 pixels on each side.", "De 1 a 16384 píxeles por cada lado."));
                }
            }
            Card::GoTo { field, count } => {
                if let Some(n) = field.text().trim().parse::<usize>().ok().filter(|n| (1..=count).contains(n)) {
                    self.go(n - 1, None, true);
                }
            }
            Card::Sign { strokes } => {
                let strokes: Vec<_> = strokes.into_iter().filter(|s| !s.is_empty()).collect();
                if strokes.is_empty() {
                    return;
                }
                let store = Store::change(|s| s.signatures.push(strokes));
                let last = store.signatures.len() - 1;
                self.store.borrow_mut().signatures = store.signatures;
                self.run(crate::orders::Order::Use(crate::orders::Tool::Sign(last)));
            }
            Card::Leaving => self.save(false),
            Card::Sure { .. } => self.save(true),
            Card::Message { .. } => {}
        }
        self.invalidate();
    }

    pub fn card_key(&self, key: VIRTUAL_KEY) {
        match key {
            VK_ESCAPE => return self.card_press(Press::Cancel),
            VK_RETURN => {
                let message = matches!(*self.card.borrow(), Some(Card::Message { .. }));
                return self.card_press(if message { Press::Cancel } else { Press::Accept });
            }
            _ => {}
        }
        let changed = {
            let mut card = self.card.borrow_mut();
            match card.as_mut() {
                Some(Card::Password { field, .. } | Card::GoTo { field, .. }) => field.key(key, self.hwnd).is_some(),
                Some(Card::Size { fields, focus, .. }) => {
                    if key == VK_TAB {
                        *focus = 1 - *focus;
                        fields[*focus].select_all();
                        true
                    } else {
                        fields[*focus].key(key, self.hwnd).is_some()
                    }
                }
                _ => false,
            }
        };
        if changed {
            self.even_size();
            self.invalidate();
        }
    }

    pub fn card_char(&self, unit: u16) {
        {
            let mut card = self.card.borrow_mut();
            match card.as_mut() {
                Some(Card::Password { field, wrong, .. }) => {
                    *wrong = false;
                    field.typed(unit);
                }
                Some(Card::GoTo { field, .. }) if (0x30..0x3A).contains(&unit) => drop(field.typed(unit)),
                Some(Card::Size { fields, focus, .. }) if (0x30..0x3A).contains(&unit) || unit == 0x2C || unit == 0x2E => drop(fields[*focus].typed(unit)),
                _ => {}
            }
        }
        self.even_size();
        self.lit.set(true);
        self.invalidate();
    }

    /// Changes the other side when the proportions are kept.
    fn even_size(&self) {
        let mut card = self.card.borrow_mut();
        let Some(Card::Size { fields, focus, percent, keep: true, before }) = card.as_mut() else { return };
        let v: f32 = fields[*focus].text().trim().replace(',', ".").parse().unwrap_or(0.0);
        let (own, other) = if *focus == 0 { (before.0, before.1) } else { (before.1, before.0) };
        let new = if *percent { v } else { v * other as f32 / own.max(1) as f32 };
        let text = if new > 0.0 { format!("{:.0}", new.max(1.0)) } else { String::new() };
        fields[1 - *focus].set(&text);
    }
}

/// The pixels that were asked for, whatever they are written in.
fn size_wanted(fields: &[Field; 2], percent: bool, before: (u32, u32)) -> [u32; 2] {
    let one = |f: &Field, whole: u32| {
        let v: f32 = f.text().trim().replace(',', ".").parse().unwrap_or(0.0);
        (if percent { v / 100.0 * whole as f32 } else { v }).round().max(0.0) as u32
    };
    [one(&fields[0], before.0), one(&fields[1], before.1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_can_be_written_in_two_ways() {
        let field = |t: &str| {
            let mut f = Field::default();
            f.set(t);
            f
        };
        assert_eq!(size_wanted(&[field("50"), field("12,5")], true, (800, 400)), [400, 50]);
        assert_eq!(size_wanted(&[field("640"), field(" 480 ")], false, (800, 400)), [640, 480]);
        assert_eq!(size_wanted(&[field(""), field("x")], false, (800, 400)), [0, 0]);
    }
}
