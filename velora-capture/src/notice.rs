//! The result of a capture, in a corner for a few seconds: what it is, and what can be done with it.

use crate::editor::View;
use crate::glass::{self, Glass, Part};
use velora_core::record::Plan;
use crate::{host, store};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use velora_core::backdrop::{self, Monitor};
use velora_core::flyout::Flyout;
use velora_core::gfx::{Bitmap, Pixels, RectF, bitmap_size, rect};
use velora_core::i18n::tr;
use velora_core::theme::Color;
use velora_core::ui::{Align, Ui, id};
use velora_core::{log, process};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromRect};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows::core::Result;

const TIMER: usize = 1;
const WIDE: f32 = 312.0;

/// What the card is about.
#[derive(Clone)]
pub enum About {
    Picture(Rc<Pixels>),
    /// With what it was recorded with, to be able to make it smaller, and its length in seconds.
    Video(Box<Plan>, f64),
    /// Being compressed: it can be stopped.
    Work(Arc<AtomicBool>),
    Trouble,
}

pub struct Card {
    pub title: String,
    pub detail: String,
    pub path: Option<PathBuf>,
    pub about: About,
}

struct Notice {
    glass: Glass,
    card: Card,
    picture: Option<Bitmap>,
    frame: RectF,
    progress: Cell<Option<f32>>,
    hovered: Cell<bool>,
    /// Quarters of a second until it goes. None while something is going on.
    left: Cell<Option<u32>>,
}

thread_local!(static SHOWN: RefCell<Option<Rc<Notice>>> = const { RefCell::new(None) });

pub fn any() -> bool {
    SHOWN.with_borrow(Option::is_some)
}

pub fn dismiss() {
    if let Some(old) = SHOWN.take() {
        glass::close(old.glass.hwnd);
        host::settle();
    }
}

/// The part of a monitor nothing is fixed on.
pub fn work_area(m: &Monitor) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let found = unsafe { GetMonitorInfoW(MonitorFromRect(&m.rect, MONITOR_DEFAULTTOPRIMARY), &mut info) };
    if found.as_bool() { info.rcWork } else { m.rect }
}

/// Says how far the work of the card is.
pub fn progress(at: f32) {
    SHOWN.with_borrow(|s| {
        if let Some(n) = s {
            n.progress.set(Some(at));
            n.glass.repaint();
        }
    });
}

pub fn show(view: &Rc<View>, card: Card, picture: Option<&Pixels>) {
    dismiss();
    let run = || -> Result<Option<Rc<Notice>>> {
        let Some(monitor) = backdrop::monitors().into_iter().next() else { return Ok(None) };
        let s = monitor.scale;
        let (wide, pad) = (WIDE * s, 8.0 * s);
        let room = wide - 2.0 * pad;
        let bitmap = picture.map(|p| view.gfx.bitmap(p)).transpose()?;
        let tall = bitmap.as_ref().map_or(0.0, |b| {
            let (w, h) = bitmap_size(b);
            (room * h / w).clamp(56.0 * s, 176.0 * s)
        });
        let frame = rect(pad, pad, room, tall.round());
        let high = frame.bottom + if bitmap.is_some() { 8.0 * s } else { 0.0 } + 42.0 * s + pad;
        let work = work_area(&monitor);
        let gap = (14.0 * s) as i32;
        let (w, h) = (wide.round() as i32, high.round() as i32);
        let area = RECT { left: work.right - gap - w, top: work.bottom - gap - h, right: work.right - gap, bottom: work.bottom - gap };
        let is_work = matches!(card.about, About::Work(_));
        let quarters = if matches!(card.about, About::Picture(_)) { 22 } else { 36 };
        Ok(Some(Rc::new(Notice {
            glass: Glass::new(view, &card.title, area, s)?,
            card,
            picture: bitmap,
            frame,
            progress: Cell::new(is_work.then_some(0.0)),
            hovered: Cell::default(),
            left: Cell::new((!is_work).then_some(quarters)),
        })))
    };
    match run() {
        Ok(Some(notice)) => {
            unsafe { SetTimer(Some(notice.glass.hwnd), TIMER, 250, None) };
            SHOWN.set(Some(notice.clone()));
            glass::show(notice);
        }
        Ok(None) => {}
        Err(e) => log!("notice: {e}"),
    }
}

impl Notice {
    fn open(&self) {
        if let Some(path) = &self.card.path {
            process::open(None, &path.to_string_lossy(), "");
        }
    }

    /// Smaller versions of a video, for those who have to send it.
    fn smaller(&self, plan: &Plan, length: f64, at: RectF) {
        let used = velora_core::record::encoder::loss(&plan.options);
        let mut menu = Flyout::new();
        menu.heading(tr("Make a smaller copy", "Hacer una copia más ligera"));
        let choices = [
            ("small", "original", tr("Small", "Ligera").to_owned()),
            ("tiny", "original", tr("Smallest", "Mínima").to_owned()),
            ("small", "1080", format!("{} · 1080", tr("Small", "Ligera"))),
            ("tiny", "720", format!("{} · 720", tr("Smallest", "Mínima"))),
        ];
        let mut offered = Vec::new();
        for (quality, size, label) in choices {
            let mut options = plan.options.clone();
            (options.quality, options.size) = (quality.into(), size.into());
            let new = Plan { options, ..plan.clone() };
            let smaller = new.size() != plan.size();
            // What would not make it smaller is not offered.
            if smaller || size == "original" && velora_core::record::encoder::loss(&new.options) > used {
                menu.item(offered.len() as u32 + 1, '\u{E73F}', &label);
                offered.push(new);
            }
        }
        if offered.is_empty() {
            menu.item(99, '\u{E73E}', tr("It is as small as it gets", "Ya es lo más ligera posible")).when(false);
        }
        let place = self.on_screen(at);
        let Some(monitor) = backdrop::monitors().into_iter().next() else { return };
        self.left.set(None);
        let chosen = menu.show(place, &self.glass.view.gfx, &self.glass.view.theme, &monitor);
        self.left.set(Some(36));
        if let (Some(new), Some(path)) = (chosen.and_then(|c| offered.into_iter().nth(c as usize - 1)), &self.card.path) {
            host::compress(path.clone(), new, length);
        }
    }

    fn on_screen(&self, r: RectF) -> POINT {
        let mut own = RECT::default();
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(self.glass.hwnd, &mut own) };
        POINT { x: own.left + r.left as i32, y: own.top + r.top as i32 }
    }
}

impl Part for Notice {
    fn glass(&self) -> &Glass {
        &self.glass
    }

    fn hovered(&self, on: bool) {
        self.hovered.set(on);
    }

    fn timer(&self, _id: usize) {
        let Some(left) = self.left.get().filter(|_| !self.hovered.get()) else { return };
        self.left.set(Some(left.saturating_sub(1)));
        if left <= 1 {
            let _ = unsafe { KillTimer(Some(self.glass.hwnd), TIMER) };
            host::soon(dismiss);
        }
    }

    fn content(&self, ui: &Ui) {
        let (s, t) = (ui.s, ui.t);
        let (w, h) = self.glass.size();
        let pad = 8.0 * s;
        // Last, so that the buttons take the click before.
        let row = rect(pad, h - pad - 42.0 * s, w - 2.0 * pad, 42.0 * s);
        let mut right = row.right;
        let mut button = |name: &str, glyph: char| {
            right -= 32.0 * s;
            let r = rect(right, row.top + 5.0 * s, 32.0 * s, 32.0 * s);
            let touch = ui.touch(id(name), r);
            if touch.hover {
                ui.fill(r, t.shape.radius, t.menu.highlight);
            }
            ui.glyph(glyph, r, t.colors.text);
            touch.clicked.then_some(r)
        };
        let act = |f: fn(&Notice)| {
            host::soon(move || {
                if let Some(n) = SHOWN.with_borrow(|s| s.clone()) {
                    f(&n);
                }
            });
        };
        match &self.card.about {
            About::Work(stop) => {
                if button("stop", '\u{E711}').is_some() {
                    stop.store(true, Relaxed);
                }
            }
            About::Trouble => {
                if button("close", '\u{E711}').is_some() {
                    host::soon(dismiss);
                }
            }
            _ => {
                if button("delete", '\u{E74D}').is_some() {
                    act(|n| {
                        if let Some(path) = &n.card.path {
                            velora_core::openers::recycle(path);
                        }
                        dismiss();
                    });
                }
                if self.card.path.is_some() && button("folder", '\u{E8B7}').is_some() {
                    act(|n| {
                        if let Some(path) = &n.card.path {
                            process::reveal(&path.to_string_lossy());
                        }
                        dismiss();
                    });
                }
                match &self.card.about {
                    About::Picture(_) => {
                        if button("pin", '\u{E718}').is_some() {
                            act(|n| {
                                if let About::Picture(p) = &n.card.about {
                                    host::pin(Pixels::clone(p), None);
                                }
                                dismiss();
                            });
                        }
                    }
                    About::Video(plan, length) => {
                        if let Some(at) = button("smaller", '\u{E73F}') {
                            let (plan, length) = (plan.clone(), *length);
                            host::soon(move || {
                                if let Some(n) = SHOWN.with_borrow(|s| s.clone()) {
                                    n.smaller(&plan, length, at);
                                }
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        let words = RectF { left: row.left + 4.0 * s, right: right - 4.0 * s, ..row };
        ui.text(&self.card.title, &ui.fonts.strong, RectF { bottom: row.top + 22.0 * s, ..words }, t.colors.text, Align::Left);
        let detail = RectF { top: row.top + 21.0 * s, ..words };
        match self.progress.get() {
            Some(at) => {
                ui.text(&format!("{:.0} %", at * 100.0), &ui.fonts.small, detail, t.colors.text_secondary, Align::Left);
                let track = rect(detail.left + 44.0 * s, detail.top + 9.0 * s, detail.right - detail.left - 52.0 * s, 4.0 * s);
                ui.fill(track, 2.0, t.colors.text_disabled);
                ui.fill(RectF { right: track.left + (track.right - track.left) * at, ..track }, 2.0, t.colors.accent);
            }
            None => ui.text(&self.card.detail, &ui.fonts.small, detail, t.colors.text_secondary, Align::Left),
        }
        let Some(picture) = &self.picture else { return };
        if let Some(c) = ui.canvas {
            let f = self.frame;
            ui.fill(f, t.shape.radius, Color::rgba(0, 0, 0, 90));
            let ((pw, ph), (fw, fh)) = (bitmap_size(picture), (f.right - f.left, f.bottom - f.top));
            let zoom = (fw / pw).min(fh / ph).min(1.0);
            let (dw, dh) = ((pw * zoom).round(), (ph * zoom).round());
            c.image(picture, rect((f.left + (fw - dw) / 2.0).round(), (f.top + (fh - dh) / 2.0).round(), dw, dh), 1.0);
            if let About::Video(_, length) = &self.card.about {
                // What it is, and how long.
                let (x, y) = ((f.left + f.right) / 2.0, (f.top + f.bottom) / 2.0);
                ui.fill(rect(x - 22.0 * s, y - 22.0 * s, 44.0 * s, 44.0 * s), 22.0, Color::rgba(0, 0, 0, 150));
                ui.glyph('\u{E768}', rect(x - 21.0 * s, y - 22.0 * s, 44.0 * s, 44.0 * s), Color::rgb(255, 255, 255));
                let text = store::length(length.round() as u64);
                let wide = ui.measure(&text, &ui.fonts.small) + 12.0 * s;
                let plate = rect(f.right - wide - 6.0 * s, f.bottom - 26.0 * s, wide, 20.0 * s);
                ui.fill(plate, 4.0, Color::rgba(0, 0, 0, 170));
                ui.text(&text, &ui.fonts.small, plate, Color::rgb(255, 255, 255), Align::Center);
            }
        }
        let touch = ui.touch(id("picture"), self.frame);
        if touch.hover && self.card.path.is_some() {
            ui.stroke(self.frame, t.shape.radius, t.colors.accent);
        }
        if touch.clicked && self.card.path.is_some() {
            act(|n| {
                n.open();
                dismiss();
            });
        }
    }
}

/// What the card shows.
pub fn picture() -> Option<Pixels> {
    SHOWN.with_borrow(|s| s.as_ref().and_then(|n| n.glass.view.gfx.read(n.picture.as_ref()?).ok()))
}
