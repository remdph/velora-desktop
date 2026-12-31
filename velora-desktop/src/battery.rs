//! The battery panel: how much is left and for how long, and what makes it last.

use crate::panel::{Content, Pass, Sign};
use std::cell::{Cell, RefCell};
use velora_core::gfx::RectF;
use velora_core::i18n::tr;
use velora_core::power::{self, Battery, Mode};
use velora_core::process;
use velora_core::ui::{Align, id};
use windows::core::GUID;

pub struct Charge {
    battery: Cell<Option<Battery>>,
    light: Cell<Option<f32>>,
    mode: Cell<Option<Mode>>,
    /// The plans of the computer and which one is in use, for when it has no modes.
    plans: RefCell<Vec<(GUID, String)>>,
    active: Cell<Option<GUID>>,
}

/// Hours and minutes, as short as they can be said.
fn time(seconds: u32) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// What is going on with it, in one line.
pub fn describe(b: &Battery) -> String {
    let left = b.seconds.map(time);
    match (b.plugged, b.charging, left) {
        (_, true, Some(left)) => velora_core::i18n::fill(tr("Charging · full in {}", "Cargando · llena en {}"), &[&left]),
        (_, true, None) => tr("Charging", "Cargando").into(),
        (true, ..) if b.percent >= 99 => tr("Plugged in · Full", "Enchufada · Llena").into(),
        // Many computers stop before the end, so that it lasts more years.
        (true, ..) => tr("Plugged in · Not charging", "Enchufada · Sin cargar").into(),
        (_, _, Some(left)) => velora_core::i18n::fill(tr("On battery · about {} left", "Con batería · quedan unas {}"), &[&left]),
        _ => tr("On battery", "Con batería").into(),
    }
}

impl Charge {
    pub fn new() -> Self {
        let charge = Self { battery: Cell::default(), light: Cell::default(), mode: Cell::default(), plans: RefCell::default(), active: Cell::default() };
        charge.read();
        charge
    }

    fn read(&self) {
        self.battery.set(power::battery());
        self.light.set(power::screen_light());
        self.mode.set(power::mode());
        self.plans.replace(power::schemes());
        self.active.set(power::active());
    }
}

impl Content for Charge {
    fn draw(&self, p: &mut Pass) {
        let r = p.title(tr("Battery", "Batería"));
        let s = p.s();
        let colors = &p.ui.t.colors;
        if let Some(b) = self.battery.get() {
            p.ui.text(&format!("{} %", b.percent), &p.ui.fonts.strong, r, colors.text, Align::Right);
            let bar = p.row(16.0);
            let track = RectF { top: bar.top + 4.0 * s, bottom: bar.top + 12.0 * s, ..bar };
            p.ui.fill(track, 4.0, colors.hover);
            let low = b.percent <= 20 && !b.plugged;
            let full = (track.right - track.left) * b.percent.min(100) as f32 / 100.0;
            // Narrower than its own corners it would not look like the rest.
            let right = track.left + full.max(8.0 * s);
            p.ui.fill(RectF { right, ..track }, 4.0, if low { colors.danger } else { colors.accent });
            let line = p.row(26.0);
            p.ui.text(&describe(&b), &p.ui.fonts.small, line, colors.text_secondary, Align::Left);
            if let Some(rate) = b.rate {
                p.ui.text(&format!("{:.1} W", rate as f32 / 1000.0), &p.ui.fonts.small, line, colors.text_secondary, Align::Right);
            }
        }
        if let Some(light) = self.light.get() {
            p.line();
            p.heading(tr("Brightness", "Brillo"));
            if let (Some(to), _) = p.level(id("light"), Sign::Glyph('\u{E706}'), light, false) {
                self.light.set(Some(to));
                power::set_screen_light(to);
            }
        }
        if let Some(now) = self.mode.get() {
            p.line();
            p.heading(tr("Mode", "Modo"));
            for mode in Mode::ALL {
                let (glyph, name, detail) = match mode {
                    Mode::Saving => ('\u{EC0A}', tr("Save battery", "Ahorrar batería"), tr("Lasts longer", "Dura más")),
                    Mode::Balanced => ('\u{E9E9}', tr("Balanced", "Equilibrado"), tr("What Windows recommends", "Lo que recomienda Windows")),
                    Mode::Fast => ('\u{E945}', tr("Best performance", "Máximo rendimiento"), tr("Faster, and lasts less", "Más rápido, y dura menos")),
                };
                let (_, clicked) = p.option(id(("mode", mode as u8)), Sign::Glyph(glyph), name, detail, mode == now);
                if clicked && mode != now && power::set_mode(mode) {
                    self.mode.set(Some(mode));
                }
            }
        }
        let plans = self.plans.borrow().clone();
        if self.mode.get().is_none() && plans.len() > 1 {
            p.line();
            p.heading(tr("Plan", "Plan"));
            for (plan, name) in &plans {
                let (_, clicked) = p.option(id(("plan", plan.to_u128() as u64)), Sign::Glyph('\u{E945}'), name, "", self.active.get() == Some(*plan));
                if clicked && power::set_active(plan) {
                    self.read();
                }
            }
        }
        p.space(8.0);
        if p.buttons(id("settings"), &[(tr("Power settings", "Configuración de energía"), false)]).is_some() {
            process::open_velora_settings("power");
        }
    }

    fn tick(&self, count: u32) -> bool {
        // The user may be moving the light right now, and Windows takes a moment to say it.
        if !count.is_multiple_of(40) {
            return false;
        }
        let before = (self.battery.get(), self.mode.get());
        self.battery.set(power::battery());
        self.mode.set(power::mode());
        before != (self.battery.get(), self.mode.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short() {
        assert_eq!([600, 3600, 15_720].map(time), ["10 min", "1 h", "4 h 22 min"]);
    }

    #[test]
    fn each_state_says_what_happens() {
        let b = Battery { percent: 60, ..Default::default() };
        let said = [
            describe(&Battery { seconds: Some(7200), ..b }),
            describe(&Battery { plugged: true, charging: true, seconds: Some(1800), ..b }),
            describe(&Battery { plugged: true, ..b }),
            describe(&Battery { plugged: true, percent: 100, ..b }),
        ];
        assert!(said[0].contains("2 h") && said[1].contains("30 min"), "{said:?}");
        assert!(said[2] != said[3], "{said:?}");
    }
}
