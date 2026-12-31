//! The terms of use, which have to be accepted before Velora takes the place of the desktop for the first time.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::config::{self, Config};
use velora_core::gfx::{self, Font, RectF, rect};
use velora_core::i18n::tr;
use velora_core::ui::{Align, Ui, height, id, on, width};
use velora_core::window::{self, App, Kind, TITLE, View, Window};
use velora_core::{ipc, log, win};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, PostMessageW, SetForegroundWindow, WM_CLOSE};
use windows::core::{PCWSTR, Result, w};

/// What has to be accepted. The same text is in the repository.
const TEXT: &str = include_str!("../../TERMS.md");
/// Goes up when what is accepted is not the same any more, and then everybody is asked again.
const VERSION: u64 = 1;
const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("VeloraTermsDev") } else { w!("VeloraTerms") };

#[derive(Clone, Copy, PartialEq)]
pub enum Answer {
    Accepted,
    Refused,
    /// They are already on screen, opened by another Velora.
    Elsewhere,
}

fn note() -> std::path::PathBuf {
    log::data_dir().join("terms.json")
}

/// Whether what is written down says that the terms of today were accepted, and what to do with the reports of failures.
fn says_yes(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| v["accepted"].as_u64() == Some(VERSION) && v["reports"].is_boolean())
}

pub fn are_accepted() -> bool {
    std::fs::read_to_string(note()).is_ok_and(|text| says_yes(&text))
}

/// Shows them, and waits for the answer. Closing them is a no.
pub fn ask() -> Answer {
    if let Some(open) = ipc::find(CLASS) {
        unsafe {
            let _ = AllowSetForegroundWindow(win::window_pid(open));
            let _ = SetForegroundWindow(open);
        }
        return Answer::Elsewhere;
    }
    let yes = Rc::new(Cell::new(false));
    let before = Config::load().reports.ask;
    // Marked beforehand, unless they had already said that they want none.
    let reports = Rc::new(Cell::new(before != "never"));
    let kind = Kind { class: CLASS, title: tr("Terms of use", "Condiciones de uso"), size: (720.0, 740.0), least: (560.0, 500.0), own_buttons: false };
    let (answer, about) = (yes.clone(), reports.clone());
    window::run(kind, move |_| Rc::new(Terms { yes: answer, reports: about, blocks: read(TEXT), ..Terms::default() }));
    if !yes.get() {
        return Answer::Refused;
    }
    let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let what = serde_json::json!({ "accepted": VERSION, "reports": reports.get(), "velora": velora_core::releases::version(), "when": when });
    match (reports.get(), before.as_str()) {
        (true, "auto") | (false, "ask" | "never") => {}
        (send, _) => config::set("reports.ask", if send { "auto" } else { "ask" }.into()),
    }
    if let Err(e) = config::write_json(&note(), &what) {
        log!("terms: {e}");
    }
    Answer::Accepted
}

#[derive(Clone, Debug, PartialEq)]
enum Block {
    Heading(String),
    Text(String),
}

/// The title goes apart, at the top of the window.
fn read(text: &str) -> Vec<Block> {
    let text = text.replace("\r\n", "\n");
    let parts = text.split("\n\n").map(str::trim).filter(|p| !p.is_empty() && !p.starts_with("# "));
    parts.map(|p| p.strip_prefix("## ").map_or_else(|| Block::Text(p.to_owned()), |h| Block::Heading(h.to_owned()))).collect()
}

struct Looks {
    text: Font,
    strong: Font,
}

#[derive(Default)]
struct Terms {
    yes: Rc<Cell<bool>>,
    blocks: Vec<Block>,
    looks: RefCell<Option<Looks>>,
    ticked: Cell<bool>,
    /// Whether the reports of failures are sent without asking.
    reports: Rc<Cell<bool>>,
    /// The box that the space bar changes, once somebody goes from one to the other with the keyboard.
    at: Cell<Option<bool>>,
    scroll: Cell<f32>,
    /// How much there is to read, and how much of it is seen at once.
    length: Cell<f32>,
    room: Cell<f32>,
    wanted: Cell<Option<bool>>,
}

impl Terms {
    fn go_to(&self, scroll: f32) {
        self.scroll.set(scroll.clamp(0.0, (self.length.get() - self.room.get()).max(0.0)));
    }

    /// Everything there is to read, in a sheet.
    fn read_in(&self, ui: &Ui, sheet: RectF) {
        let s = ui.s;
        ui.fill(sheet, 6.0, ui.t.window.body);
        let (left, wide) = (sheet.left + 20.0 * s, width(&sheet) - 48.0 * s);
        let looks = self.looks.borrow();
        let Some(looks) = looks.as_ref() else { return };
        let layouts: Vec<_> = self
            .blocks
            .iter()
            .filter_map(|block| {
                let (text, font, before) = match block {
                    Block::Heading(text) => (text, &looks.strong, 10.0),
                    Block::Text(text) => (text, &looks.text, 0.0),
                };
                Some((ui.gfx.kept(text, font, wide, 4000.0 * s).ok()?, before * s, matches!(block, Block::Heading(_))))
            })
            .collect();
        self.room.set(height(&sheet));
        self.length.set(layouts.iter().map(|(l, before, _)| gfx::measure(l).1 + before + 10.0 * s).sum::<f32>() + 30.0 * s);
        self.go_to(self.scroll.get());
        if let Some(c) = ui.canvas {
            c.clipped(sheet, || {
                let mut y = sheet.top + 16.0 * s - self.scroll.get();
                for (layout, before, heading) in &layouts {
                    let tall = gfx::measure(layout).1;
                    y += before;
                    if y + tall > sheet.top && y < sheet.bottom {
                        c.text(layout, left.round(), y.round(), if *heading { ui.t.colors.text } else { ui.t.colors.text_secondary });
                    }
                    y += tall + 10.0 * s;
                }
            });
        }
        let (room, length) = (self.room.get(), self.length.get());
        if length > room {
            let long = (room * room / length).max(36.0 * s);
            let touch = ui.touch(id("scroll"), RectF { left: sheet.right - 16.0 * s, ..sheet });
            if touch.moved {
                self.go_to((ui.pointer.1 - sheet.top - long / 2.0) / (room - long) * (length - room));
            }
            let thick = if touch.hover || touch.held { 6.0 * s } else { 3.0 * s };
            let y = sheet.top + self.scroll.get() / (length - room) * (room - long);
            ui.fill(rect(sheet.right - 4.0 * s - thick, y + 3.0 * s, thick, long - 6.0 * s), 3.0, ui.t.colors.text_disabled);
        }
        ui.stroke(sheet, 6.0, ui.t.colors.stroke);
    }

    /// A box with what it means, and what else has to be known about it.
    fn tick(ui: &Ui, name: &str, row: RectF, ticked: &Cell<bool>, here: bool, label: &str, more: Option<&str>) {
        let s = ui.s;
        let touch = ui.touch(id(name), row);
        if touch.clicked {
            ticked.set(!ticked.get());
        }
        let side = 20.0 * s;
        let line = RectF { bottom: row.top + 30.0 * s, ..row };
        let mark = rect(row.left + 2.0 * s, (line.top + (height(&line) - side) / 2.0).round(), side, side);
        if here {
            ui.stroke(rect(mark.left - 3.0 * s, mark.top - 3.0 * s, side + 6.0 * s, side + 6.0 * s), 6.0, ui.t.colors.text);
        }
        if ticked.get() {
            ui.fill(mark, 4.0, ui.t.colors.accent.faded(if touch.hover { 0.88 } else { 1.0 }));
            ui.text("\u{E73E}", &ui.fonts.small_glyphs, mark, on(ui.t.colors.accent), Align::Center);
        } else {
            ui.fill(mark, 4.0, if touch.hover { ui.t.window.item_hover } else { ui.t.window.control });
            ui.stroke(mark, 4.0, ui.t.colors.text_secondary);
        }
        let left = mark.right + 10.0 * s;
        ui.text(label, &ui.fonts.text, RectF { left, ..line }, ui.t.colors.text, Align::Left);
        if let Some(more) = more {
            ui.text(more, &ui.fonts.small, RectF { left, top: line.bottom - 5.0 * s, bottom: line.bottom + 15.0 * s, ..row }, ui.t.colors.text_secondary, Align::Left);
        }
    }
}

impl App for Terms {
    fn dress(&self, _: &Window, view: &View) -> Result<()> {
        let (font, px) = (&view.theme.fonts.text, (view.theme.window.font_size + 0.5) * view.scale);
        self.looks.replace(Some(Looks { text: view.gfx.paragraph_font(font, px, gfx::REGULAR)?, strong: view.gfx.paragraph_font(font, px + 1.5 * view.scale, gfx::SEMIBOLD)? }));
        Ok(())
    }

    fn pass(&self, w: &Window, _: &View, ui: &mut Ui) {
        let s = ui.s;
        let (cw, ch) = w.client();
        let (left, room) = (28.0 * s, cw - 56.0 * s);
        ui.text("Velora Desktop", &ui.fonts.small, rect(18.0 * s, 0.0, 300.0 * s, TITLE * s), ui.t.colors.text_secondary, Align::Left);
        let mut y = (TITLE + 2.0) * s;
        ui.text(tr("Terms of use", "Condiciones de uso"), &ui.fonts.title, rect(left, y, room, 42.0 * s), ui.t.colors.text, Align::Left);
        y += 44.0 * s;
        let why = tr("Velora has not changed anything yet. It begins once you accept them.", "Velora todavía no ha cambiado nada. Empezará cuando las aceptes. El texto está en inglés.");
        ui.text(why, &ui.fonts.text, rect(left, y, room, 24.0 * s), ui.t.colors.text_secondary, Align::Left);
        y += 36.0 * s;
        let foot = ch - 56.0 * s;
        self.read_in(ui, RectF { left, top: y, right: left + room, bottom: foot - 106.0 * s });
        let row = |up: f32, tall: f32| RectF { left, top: foot - up * s, right: left + room, bottom: foot - (up - tall) * s };
        let label = tr("I have read the terms of use and I accept them", "He leído las condiciones de uso y las acepto");
        Self::tick(ui, "tick", row(98.0, 30.0), &self.ticked, self.at.get() == Some(false), label, None);
        let label = tr("Send a report on its own when something fails", "Enviar un informe automáticamente cuando algo falle");
        let more = tr(
            "Only to diagnose the failure, and deleted when it is no longer needed. Without it, Velora asks each time.",
            "Solo para diagnosticar el fallo, y se borra cuando ya no hace falta. Si no, Velora pregunta cada vez.",
        );
        Self::tick(ui, "reports", row(66.0, 48.0), &self.reports, self.at.get() == Some(true), label, Some(more));

        let (yes, no) = (tr("Accept and continue", "Aceptar y continuar"), tr("Do not accept", "No aceptar"));
        let (a, b) = (ui.button_width(yes), ui.button_width(no));
        let place = rect(left + room - a, foot, a, 34.0 * s);
        if self.ticked.get() {
            if ui.button(id("yes"), yes, place, true) {
                self.wanted.set(Some(true));
            }
        } else {
            // There is nothing to press until the box is ticked.
            ui.fill(place, ui.t.shape.radius, ui.t.window.control);
            ui.text(yes, &ui.fonts.text, place, ui.t.colors.text_disabled, Align::Center);
        }
        if ui.button(id("no"), no, rect(place.left - 8.0 * s - b, foot, b, 34.0 * s), false) {
            self.wanted.set(Some(false));
        }
    }

    fn act(&self, w: &Rc<Window>) {
        if let Some(yes) = self.wanted.take() {
            self.yes.set(yes);
            close(w.hwnd);
        }
    }

    fn key(&self, w: &Rc<Window>, key: VIRTUAL_KEY) -> bool {
        let page = self.room.get() * 0.9;
        match key {
            VK_ESCAPE => close(w.hwnd),
            VK_TAB => self.at.set(Some(!self.at.get().unwrap_or(false))),
            VK_SPACE => {
                let which: &Cell<bool> = if self.at.get() == Some(true) { &self.reports } else { &self.ticked };
                which.set(!which.get());
            }
            VK_RETURN if self.ticked.get() => {
                self.yes.set(true);
                close(w.hwnd);
            }
            VK_DOWN => self.go_to(self.scroll.get() + 40.0 * w.scale()),
            VK_UP => self.go_to(self.scroll.get() - 40.0 * w.scale()),
            VK_NEXT => self.go_to(self.scroll.get() + page),
            VK_PRIOR => self.go_to(self.scroll.get() - page),
            VK_END => self.go_to(f32::MAX),
            VK_HOME => self.go_to(0.0),
            _ => return false,
        }
        true
    }

    fn wheel(&self, w: &Rc<Window>, turns: f32, _: bool) {
        self.go_to(self.scroll.get() - turns * 60.0 * w.scale());
        w.invalidate();
    }
}

fn close(hwnd: HWND) {
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_text_is_shown() {
        let blocks = read(TEXT);
        let headings = blocks.iter().filter(|b| matches!(b, Block::Heading(_))).count();
        assert_eq!((headings, TEXT.matches("\n## ").count()), (9, 9));
        assert!(matches!(&blocks[0], Block::Text(t) if t.starts_with(&format!("Version {VERSION} "))));
        // Nothing of how it is written is left in it.
        assert!(blocks.iter().all(|b| matches!(b, Block::Heading(t) | Block::Text(t) if !t.contains(['#', '*', '\n']))));
    }

    #[test]
    fn only_those_of_today_count() {
        assert!(says_yes(r#"{"accepted":1,"reports":true}"#) && says_yes(r#"{"accepted":1,"reports":false}"#));
        // The reports were not asked about.
        assert!(!says_yes(r#"{"accepted":1}"#));
        assert!(!says_yes(r#"{"accepted":0}"#) && !says_yes("") && !says_yes("{}") && !says_yes(r#"{"accepted":"1"}"#));
    }
}
