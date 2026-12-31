//! What is connected without cables, and how to add something else.

use super::{Answer, Button, Change, Control, Done, Group, Row, buttons, careful, part};
use velora_core::bluetooth::{self, Bluetooth, Device};
use velora_core::i18n::{fill, tr};

pub fn is_busy() -> bool {
    bluetooth::adding().is_busy()
}

pub fn group() -> Option<Group> {
    let Bluetooth { on, devices } = bluetooth::read()?;
    let mut rows = vec![Row::new("bluetooth", "Bluetooth", Control::Switch(on)).glyph('\u{E702}')];
    if !on {
        return Some(Group::new("Bluetooth", rows));
    }
    for device in &devices {
        let name = &device.name;
        let Control::Buttons(mut both) = careful(tr("Remove", "Quitar"), fill(tr("Remove “{}”?", "¿Quitar «{}»?"), &[name])) else { continue };
        if device.kind.has_sound() {
            let label = if device.connected { tr("Disconnect", "Desconectar") } else { tr("Connect", "Conectar") };
            both.push(Button { label: label.into(), primary: false, question: None });
        }
        rows.push(Row::new(format!("paired:{}", device.ids[0]), name, Control::Buttons(both)).detail(device.describe()).glyph(device.kind.glyph()));
    }
    let state = bluetooth::adding();
    if !state.trouble.is_empty() {
        rows.push(Row::new("bluetooth-trouble", tr("It could not be added", "No se pudo añadir"), Control::None).detail(state.trouble).glyph('\u{E7BA}'));
    }
    if !state.name.is_empty() {
        let row = if state.asks {
            let both = [(tr("No", "No"), false), (tr("Yes", "Sí"), true)].map(|(l, primary)| Button { label: l.into(), primary, question: None });
            Row::new("code", fill(tr("Does the device show {}?", "¿El dispositivo muestra {}?"), &[&state.code]), Control::Buttons(both.to_vec()))
        } else if state.code.is_empty() {
            Row::new("code", fill(tr("Adding {}…", "Añadiendo {}…"), &[&state.name]), Control::Progress(None))
        } else {
            Row::new("code", format!("{} {}", tr("Write this on the device:", "Escribe esto en el dispositivo:"), state.code), Control::Progress(None))
        };
        rows.push(row.glyph('\u{E710}'));
    } else {
        let hint = tr("Put it first in pairing mode.", "Ponlo antes en modo de emparejamiento.");
        rows.push(if state.looking {
            Row::new("look", tr("Looking for devices nearby…", "Buscando dispositivos cerca…"), Control::Progress(None)).glyph('\u{E721}')
        } else {
            Row::new("look", tr("Add a device", "Añadir un dispositivo"), buttons([tr("Look for it", "Buscarlo")])).detail(hint).glyph('\u{E710}')
        });
        for near in state.near.iter().flatten() {
            rows.push(Row::new(format!("near:{}", near.id), &near.name, buttons([tr("Add", "Añadir")])).glyph(near.kind.glyph()));
        }
        if !state.looking && state.near.is_some_and(|n| n.is_empty()) {
            rows.push(Row::new("nothing", tr("There is nothing nearby", "No hay nada cerca"), Control::None));
        }
    }
    Some(Group::new("Bluetooth", rows))
}

/// `None` when the row is not of these.
pub fn change(key: &str, change: &Change) -> Option<Answer> {
    let result = match (key, change) {
        ("bluetooth", Change::Switch(on)) => bluetooth::turn(*on),
        ("look", _) => {
            bluetooth::look();
            Ok(())
        }
        ("code", Change::Press(i)) => {
            bluetooth::answer(*i == 1);
            Ok(())
        }
        _ => {
            if let Some(id) = part(key, "near") {
                bluetooth::add(id);
                return Some(Ok(Done::Well));
            }
            let id = part(key, "paired")?;
            let is_it = |d: &Device| d.ids.iter().any(|i| i == id);
            let device = bluetooth::read().and_then(|b| b.devices.into_iter().find(is_it))?;
            match change {
                Change::Press(0) => bluetooth::remove(&device),
                _ => bluetooth::connect(&device, !device.connected),
            }
        }
    };
    Some(match result {
        Ok(()) => Ok(Done::Well),
        Err(e) => Err(e.message()),
    })
}
