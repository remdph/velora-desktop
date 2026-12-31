//! Asks whether to send what is known about a failure, one at a time, and shows all of it before the answer. It also sends
//! it, now or when it could not be sent before.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use velora_core::gfx::{RectF, rect};
use velora_core::i18n::{fill, plural, tr};
use velora_core::reports::{self, Answer, Kind as Failure, Report};
use velora_core::ui::{Align, Ui, height, id, width};
use velora_core::window::{self, App, Kind, TITLE, View, Window};
use velora_core::{backdrop, process, tasks};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use windows::core::{PCWSTR, w};

pub const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("VeloraReportsDev") } else { w!("VeloraReports") };

const LINE: f32 = 19.0;

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Answer(Answer),
    Details,
    Folder,
    Close,
}

struct Asking {
    /// Those still to answer, the newest first.
    waiting: RefCell<Vec<Report>>,
    /// The whole of the first one, as it would be sent, line by line.
    whole: RefCell<Vec<String>>,
    details: Cell<bool>,
    scroll: Cell<f32>,
    /// The last one was accepted: there is something to say before closing.
    thanks: Cell<bool>,
    wanted: Cell<Option<Do>>,
}

/// Sends what has to be sent, and asks about the rest.
pub fn run() {
    let sending = std::thread::spawn(reports::send_accepted);
    ask();
    // The window is gone, but what was accepted in it still has to leave.
    let _ = sending.join();
    reports::send_accepted();
}

/// Waits for a moment when it does not get in the way, and asks.
fn ask() {
    // One is enough, and it looks again before it closes.
    if velora_core::ipc::find(CLASS).is_some() || reports::waiting().is_empty() {
        return;
    }
    // Nobody wants a question over a game or a film.
    while backdrop::monitors().first().is_some_and(|m| tasks::is_filled(&m.rect)) {
        std::thread::sleep(Duration::from_secs(10));
        if velora_core::ipc::find(CLASS).is_some() {
            return;
        }
    }
    // What failed is usually starting again.
    std::thread::sleep(Duration::from_millis(1200));
    let title = tr("Something failed", "Algo ha fallado");
    let kind = Kind { class: CLASS, title, size: (620.0, 500.0), least: (520.0, 420.0), own_buttons: false };
    window::run(kind, |_| {
        let asking = Rc::new(Asking {
            waiting: RefCell::new(reports::waiting()),
            whole: RefCell::default(),
            details: Cell::default(),
            scroll: Cell::default(),
            thanks: Cell::default(),
            wanted: Cell::default(),
        });
        asking.next();
        asking
    });
}

fn headline(report: &Report) -> String {
    let name = report.name();
    let what = match report.kind {
        Failure::Hang => tr("{} stopped answering", "{}: dejó de responder"),
        _ => tr("{} closed because of an error", "{}: se cerró por un error"),
    };
    fill(what, &[&name.to_string()])
}

impl Asking {
    /// Gets the first one ready to be read.
    fn next(&self) {
        let whole = self.waiting.borrow().first().map(|r| serde_json::to_string_pretty(&reports::parcel(r)).unwrap_or_default().lines().map(str::to_owned).collect());
        self.whole.replace(whole.unwrap_or_default());
        self.scroll.set(0.0);
    }

    fn paragraph(ui: &Ui, text: &str, x: f32, y: f32, w: f32) -> f32 {
        let s = ui.s;
        let lines = crate::rows::wrap(ui, text, &ui.fonts.text, w, 8);
        for (i, line) in lines.iter().enumerate() {
            ui.text(line, &ui.fonts.text, rect(x, y + i as f32 * 21.0 * s, w, 21.0 * s), ui.t.colors.text_secondary, Align::Left);
        }
        y + lines.len() as f32 * 21.0 * s
    }
}

impl App for Asking {
    fn pass(&self, w: &Window, _: &View, ui: &mut Ui) {
        let s = ui.s;
        let (cw, ch) = w.client();
        let (left, room) = (28.0 * s, cw - 56.0 * s);
        ui.text("Velora", &ui.fonts.small, rect(18.0 * s, 0.0, 300.0 * s, TITLE * s), ui.t.colors.text_secondary, Align::Left);
        let mut y = (TITLE + 6.0) * s;
        let foot = ch - 58.0 * s;
        if self.thanks.get() {
            ui.text(tr("Thank you", "Gracias"), &ui.fonts.title, rect(left, y, room, 44.0 * s), ui.t.colors.text, Align::Left);
            y += 56.0 * s;
            Self::paragraph(
                ui,
                tr(
                    "The report leaves when you close this window, and it helps to correct what failed. If there is no connection, it is sent the next time Velora starts. A copy stays in this folder.",
                    "El informe sale al cerrar esta ventana, y ayuda a corregir lo que falló. Si no hay conexión, se envía la próxima vez que arranque Velora. En esta carpeta queda una copia.",
                ),
                left,
                y,
                room,
            );
            let (close, open) = (tr("Close", "Cerrar"), tr("Open the folder", "Abrir la carpeta"));
            let (a, b) = (ui.button_width(close), ui.button_width(open));
            if ui.button(id("close"), close, rect(cw - 28.0 * s - a, foot, a, 34.0 * s), true) {
                self.wanted.set(Some(Do::Close));
            }
            if ui.button(id("folder"), open, rect(cw - 36.0 * s - a - b, foot, b, 34.0 * s), false) {
                self.wanted.set(Some(Do::Folder));
            }
            return;
        }
        let waiting = self.waiting.borrow();
        let Some(report) = waiting.first() else { return };
        ui.text(&headline(report), &ui.fonts.title, rect(left, y, room, 44.0 * s), ui.t.colors.text, Align::Left);
        y += 54.0 * s;
        y = Self::paragraph(
            ui,
            tr(
                "Do you want to send a report so that it can be fixed? It says what failed and where, the version of Velora and of Windows, the graphics card, the screens and the last lines of its log.",
                "¿Quieres enviar un informe para que se pueda arreglar? Dice qué falló y dónde, la versión de Velora y la de Windows, la tarjeta gráfica, las pantallas y las últimas líneas de su registro.",
            ),
            left,
            y,
            room,
        ) + 6.0 * s;
        y = Self::paragraph(
            ui,
            tr(
                "Names of files, of people and of this computer are taken out. It is used only to correct the failure, and it is deleted within 90 days. Nothing is sent unless you say so.",
                "Se quitan los nombres de archivos, de personas y de este equipo. Solo se usa para corregir el fallo, y se borra antes de 90 días. No se envía nada si no lo dices tú.",
            ),
            left,
            y,
            room,
        ) + 12.0 * s;

        let details = self.details.get();
        let label = if details { tr("Hide the report", "Ocultar el informe") } else { tr("See the whole report", "Ver el informe entero") };
        let bw = ui.button_width(label);
        if ui.button(id("details"), label, rect(left, y, bw, 32.0 * s), false) {
            self.wanted.set(Some(Do::Details));
        }
        if waiting.len() > 1 {
            let more = waiting.len() - 1;
            let text = fill(plural(more as u64, ("There is another one after this", "Hay otro después de este"), ("There are {} more after this", "Hay {} más después de este")), &[&more.to_string()]);
            ui.text(&text, &ui.fonts.small, rect(left + bw + 14.0 * s, y, room - bw - 14.0 * s, 32.0 * s), ui.t.colors.text_secondary, Align::Left);
        }
        y += 42.0 * s;
        let sheet = RectF { left, top: y, right: left + room, bottom: foot - 16.0 * s };
        if details && height(&sheet) > 40.0 * s {
            ui.fill(sheet, 6.0, ui.t.window.body);
            ui.stroke(sheet, 6.0, ui.t.colors.stroke);
            let whole = self.whole.borrow();
            let most = (whole.len() as f32 * LINE * s + 20.0 * s - height(&sheet)).max(0.0);
            self.scroll.set(self.scroll.get().clamp(0.0, most));
            if let Some(c) = ui.canvas {
                c.clipped(sheet, || {
                    for (i, line) in whole.iter().enumerate() {
                        let top = sheet.top + 10.0 * s + i as f32 * LINE * s - self.scroll.get();
                        if top + LINE * s > sheet.top && top < sheet.bottom {
                            let kept = line.replace("  ", "    ");
                            let shown: String = kept.chars().take(160).collect();
                            ui.text(&shown, &ui.fonts.small, rect(sheet.left + 14.0 * s, top, width(&sheet) - 28.0 * s, LINE * s), ui.t.colors.text, Align::Left);
                        }
                    }
                });
            }
        } else {
            let what = if report.place.is_empty() { report.stack.first().cloned().unwrap_or_default() } else { report.place.clone() };
            for (i, (name, text)) in [(tr("What", "Qué"), &report.what), (tr("Where", "Dónde"), &what), (tr("Version", "Versión"), &report.version)].into_iter().enumerate() {
                let top = y + i as f32 * 26.0 * s;
                if top + 26.0 * s < foot {
                    ui.text(name, &ui.fonts.small, rect(left, top, 90.0 * s, 24.0 * s), ui.t.colors.text_secondary, Align::Left);
                    ui.text(text, &ui.fonts.small, rect(left + 90.0 * s, top, room - 90.0 * s, 24.0 * s), ui.t.colors.text, Align::Left);
                }
            }
        }

        let (yes, no) = (tr("Send the report", "Enviar el informe"), tr("Do not send", "No enviar"));
        let (a, b) = (ui.button_width(yes), ui.button_width(no));
        if ui.button(id("yes"), yes, rect(cw - 28.0 * s - a, foot, a, 34.0 * s), true) {
            self.wanted.set(Some(Do::Answer(Answer::Accepted)));
        }
        if ui.button(id("no"), no, rect(cw - 36.0 * s - a - b, foot, b, 34.0 * s), false) {
            self.wanted.set(Some(Do::Answer(Answer::Refused)));
        }
    }

    fn act(&self, w: &Rc<Window>) {
        match self.wanted.take() {
            Some(Do::Answer(answer)) => {
                let answered = self.waiting.borrow_mut().remove(0);
                reports::answer(&answered.id, answer);
                // Others may have come meanwhile.
                self.waiting.replace(reports::waiting());
                self.next();
                if self.waiting.borrow().is_empty() {
                    if answer == Answer::Accepted {
                        self.thanks.set(true);
                    } else {
                        close(w);
                    }
                }
            }
            Some(Do::Details) => self.details.set(!self.details.get()),
            Some(Do::Folder) => {
                process::open_folder(&reports::folder().to_string_lossy());
                close(w);
            }
            Some(Do::Close) => close(w),
            None => {}
        }
        w.invalidate();
    }

    fn key(&self, w: &Rc<Window>, key: VIRTUAL_KEY) -> bool {
        // Closing it without an answer leaves the question for another time.
        if key == VK_ESCAPE {
            close(w);
        }
        key == VK_ESCAPE
    }

    fn wheel(&self, w: &Rc<Window>, turns: f32, _: bool) {
        self.scroll.set(self.scroll.get() - turns * 3.0 * LINE * w.scale());
        w.invalidate();
    }
}

fn close(w: &Window) {
    let _ = unsafe { PostMessageW(Some(w.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}
