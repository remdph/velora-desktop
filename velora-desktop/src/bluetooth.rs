//! The Bluetooth panel: what is connected, what can be, and adding something new.

use crate::app;
use crate::panel::{Content, Pass, Sign};
use std::cell::{Cell, RefCell};
use std::sync::mpsc::{Receiver, channel};
use velora_core::bluetooth::{self, Adding, Bluetooth, Device};
use velora_core::gfx::RectF;
use velora_core::i18n::{fill, tr};
use velora_core::log;
use velora_core::process;
use velora_core::ui::{Align, id};
use windows::core::Result;

pub struct Devices {
    seen: RefCell<Bluetooth>,
    adding: RefCell<Adding>,
    /// The device whose buttons are shown, and whether it is about to be removed.
    open: RefCell<Option<(String, bool)>>,
    /// Something was asked of Windows, about the device with that name.
    waiting: RefCell<Option<(String, Receiver<Result<()>>)>>,
    complaint: RefCell<String>,
    /// What the switch says while Windows gets there.
    wanted: Cell<Option<bool>>,
}

/// What the icon of the bar says about it.
pub fn describe(b: &Bluetooth) -> String {
    if !b.on {
        return tr("Bluetooth: off", "Bluetooth: apagado").into();
    }
    let one = |d: &Device| d.battery.map_or(d.name.clone(), |battery| format!("{} ({battery} %)", d.name));
    let connected: Vec<String> = b.devices.iter().filter(|d| d.connected).map(one).collect();
    if connected.is_empty() { tr("Bluetooth: nothing connected", "Bluetooth: nada conectado").into() } else { format!("Bluetooth: {}", connected.join(", ")) }
}

impl Devices {
    pub fn new() -> Self {
        let status = &app::app().status;
        status.refresh_bluetooth();
        Self {
            seen: RefCell::new(status.bluetooth().unwrap_or_default()),
            adding: RefCell::new(bluetooth::adding()),
            open: RefCell::default(),
            waiting: RefCell::default(),
            complaint: RefCell::default(),
            wanted: Cell::default(),
        }
    }

    /// Asks something of Windows, which takes its time.
    fn ask(&self, name: &str, what: impl FnOnce() -> Result<()> + Send + 'static) {
        if self.waiting.borrow().is_some() {
            return;
        }
        self.complaint.borrow_mut().clear();
        let (sender, receiver) = channel();
        std::thread::spawn(move || sender.send(what()));
        self.waiting.replace(Some((name.to_owned(), receiver)));
    }

    fn device(&self, p: &mut Pass, device: &Device) {
        let busy = self.waiting.borrow().as_ref().is_some_and(|(n, _)| *n == device.name);
        let detail = if busy { tr("A moment…", "Un momento…").to_owned() } else { device.describe() };
        let (_, clicked) = p.option(id(("device", &device.ids)), Sign::Glyph(device.kind.glyph()), &device.name, &detail, device.connected);
        let open = self.open.borrow().clone().filter(|(n, _)| *n == device.name);
        if clicked {
            self.complaint.borrow_mut().clear();
            self.open.replace(if open.is_some() { None } else { Some((device.name.clone(), false)) });
            return;
        }
        let Some((_, removing)) = open.filter(|_| !busy) else { return };
        if removing {
            p.note(tr("To use it again it will have to be added.", "Para volver a usarlo habrá que añadirlo otra vez."));
            match p.buttons(id("sure"), &[(tr("Remove", "Quitar"), true), (tr("Cancel", "Cancelar"), false)]) {
                Some(0) => {
                    let gone = device.clone();
                    self.ask(&device.name, move || bluetooth::remove(&gone));
                    self.open.replace(None);
                }
                Some(_) => drop(self.open.replace(Some((device.name.clone(), false)))),
                None => {}
            }
            return;
        }
        let remove = tr("Remove", "Quitar");
        let clicked = if device.kind.has_sound() {
            let switch = if device.connected { tr("Disconnect", "Desconectar") } else { tr("Connect", "Conectar") };
            p.buttons(id("do"), &[(switch, !device.connected), (remove, false)])
        } else {
            if !device.connected {
                p.note(tr("It connects on its own when it is used.", "Se conecta solo al usarlo."));
            }
            p.buttons(id("do"), &[(remove, false)]).map(|_| 1)
        };
        match clicked {
            Some(0) => {
                let (this, on) = (device.clone(), !device.connected);
                self.ask(&device.name, move || bluetooth::connect(&this, on));
            }
            Some(_) => drop(self.open.replace(Some((device.name.clone(), true)))),
            None => {}
        }
    }

    fn adding(&self, p: &mut Pass) {
        let state = self.adding.borrow().clone();
        p.heading(tr("Add a device", "Añadir un dispositivo"));
        if !state.trouble.is_empty() {
            self.trouble(p, &state.trouble);
        }
        if state.asks {
            p.note(&fill(tr("Does the device show {}?", "¿El dispositivo muestra {}?"), &[&state.code]));
            if let Some(i) = p.buttons(id("code"), &[(tr("Yes", "Sí"), true), (tr("No", "No"), false)]) {
                bluetooth::answer(i == 0);
            }
        } else if !state.code.is_empty() {
            p.note(&format!("{} {}", tr("Write this on the device:", "Escribe esto en el dispositivo:"), state.code));
        } else if !state.name.is_empty() {
            p.note(&fill(tr("Adding {}…", "Añadiendo {}…"), &[&state.name]));
        } else {
            for near in state.near.iter().flatten() {
                if p.option(id(("near", &near.id)), Sign::Glyph(near.kind.glyph()), &near.name, "", false).1 {
                    bluetooth::add(&near.id);
                    self.adding.replace(bluetooth::adding());
                }
            }
            if state.looking {
                return p.note(tr("Looking for devices nearby…", "Buscando dispositivos cerca…"));
            }
            p.note(match &state.near {
                Some(near) if near.is_empty() => tr("There is nothing nearby in pairing mode.", "No hay nada cerca en modo de emparejamiento."),
                _ => tr("Put it first in pairing mode.", "Ponlo antes en modo de emparejamiento."),
            });
            let label = if state.near.is_some() { tr("Look again", "Buscar otra vez") } else { tr("Look for it", "Buscarlo") };
            if p.buttons(id("look"), &[(label, false)]).is_some() {
                bluetooth::look();
                self.adding.replace(bluetooth::adding());
            }
        }
    }

    fn trouble(&self, p: &mut Pass, text: &str) {
        let r = p.row(26.0);
        p.ui.text(text, &p.ui.fonts.small, r, p.ui.t.colors.danger, Align::Left);
    }
}

impl Content for Devices {
    fn draw(&self, p: &mut Pass) {
        let RectF { right, top, bottom, .. } = p.title("Bluetooth");
        let seen = self.seen.borrow().clone();
        let on = self.wanted.get().unwrap_or(seen.on);
        if let Some(on) = p.ui.switch(id("on"), on, right, (top + bottom) / 2.0) {
            self.wanted.set(Some(on));
            self.ask("", move || bluetooth::turn(on));
        }
        let complaint = self.complaint.borrow().clone();
        if !complaint.is_empty() {
            self.trouble(p, &complaint);
        }
        if on {
            for device in &seen.devices {
                self.device(p, device);
            }
            if seen.devices.is_empty() {
                p.note(tr("There is nothing added yet.", "Todavía no hay nada añadido."));
            }
            p.line();
            self.adding(p);
        } else {
            p.note(tr("Nothing can be connected while it is off.", "Mientras esté apagado no se conecta nada."));
        }
        p.space(6.0);
        if p.buttons(id("settings"), &[(tr("Bluetooth settings", "Configuración de Bluetooth"), false)]).is_some() {
            process::open_velora_settings("devices");
        }
    }

    fn tick(&self, count: u32) -> bool {
        if !count.is_multiple_of(4) {
            return false;
        }
        let status = &app::app().status;
        let mut changed = false;
        let ended = self.waiting.borrow().as_ref().and_then(|(_, r)| r.try_recv().ok());
        if let Some(result) = ended {
            self.waiting.take();
            self.wanted.set(None);
            if let Err(e) = result {
                log!("bluetooth: {e}");
                self.complaint.replace(tr("It did not work. Is it on and nearby?", "No se pudo. ¿Está encendido y cerca?").into());
            }
            status.refresh_bluetooth();
            changed = true;
        }
        // Levels of the batteries come without a word.
        if count.is_multiple_of(200) {
            status.refresh_bluetooth();
        }
        let seen = status.bluetooth().unwrap_or_default();
        let adding = bluetooth::adding();
        if adding.near.is_none() && self.adding.borrow().near.is_some() {
            status.refresh_bluetooth();
        }
        changed |= self.seen.replace(seen.clone()) != seen;
        changed | (self.adding.replace(adding.clone()) != adding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_names_what_is_connected() {
        let one = |name: &str, connected, battery| Device { name: name.into(), connected, battery, ..Default::default() };
        let devices = vec![one("Mouse", true, Some(80)), one("Keys", true, None), one("Phone", false, Some(9))];
        assert_eq!(describe(&Bluetooth { on: true, devices: devices.clone() }), "Bluetooth: Mouse (80 %), Keys");
        assert!(!describe(&Bluetooth { on: false, devices }).contains("Mouse"));
    }
}
