//! Where sound goes and comes from.

use super::{Answer, Change, Control, Done, Group, Panel, Row, Shown, buttons, part};
use velora_core::i18n::tr;
use velora_core::sound::{self, Device};
use velora_core::process;
use windows::Win32::Media::Audio::{EDataFlow, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

pub const PANEL: Panel = Panel {
    name: "sound",
    title: ("Sound", "Sonido"),
    glyph: '\u{E767}',
    words: "audio volume speakers headphones microphone output input mute volumen altavoces auriculares micrófono salida entrada silenciar",
    read,
    change,
};

/// Those a computer usually has turned off and nobody misses are the last ones.
fn devices(flow: EDataFlow) -> Vec<Device> {
    let system: Option<IMMDeviceEnumerator> = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
    system.and_then(|s| sound::devices(&s, flow).ok()).unwrap_or_default()
}

fn group(flow: EDataFlow, prefix: &str) -> Group {
    let list = devices(flow);
    let mut rows = Vec::new();
    for device in &list {
        let control = match (device.chosen, device.enabled) {
            (true, _) => Control::Value(tr("In use", "En uso").into()),
            (_, true) => buttons([tr("Turn off", "Apagar"), tr("Use", "Usar")]),
            _ => buttons([tr("Turn on", "Encender")]),
        };
        rows.push(Row::new(format!("{prefix}:{}", device.id), &device.name, control).detail(&device.owner).glyph(device.glyph));
    }
    if let Some(device) = list.iter().find(|d| d.chosen) {
        let (level, mute) = device.level();
        let label = format!("{:.0} %", level * 100.0);
        rows.push(Row::new(format!("{prefix}-level"), tr("Volume", "Volumen"), Control::Slider { at: level, label }));
        rows.push(Row::new(format!("{prefix}-mute"), tr("Mute", "Silenciar"), Control::Switch(mute)));
        if let Some(balance) = device.balance().filter(|_| flow == eRender) {
            let label = match (balance * 100.0).round() as i32 {
                0 => tr("Centre", "Centro").to_owned(),
                left @ ..0 => format!("{} {}", tr("L", "I"), -left),
                right => format!("{} {right}", tr("R", "D")),
            };
            rows.push(Row::new(format!("{prefix}-balance"), tr("Balance", "Balance"), Control::Slider { at: (balance + 1.0) / 2.0, label }));
        }
    }
    let (title, empty) = if flow == eRender {
        (tr("Output", "Salida"), tr("There is nothing to play sound with.", "No hay por dónde sonar."))
    } else {
        (tr("Input", "Entrada"), tr("There is no microphone.", "No hay micrófono."))
    };
    Group::new(title, rows).empty(empty)
}

fn read() -> Shown {
    let more = vec![
        Row::new("panel", tr("Volume of each application", "Volumen de cada aplicación"), Control::None)
            .detail(tr("It is in the sound icon of the bar.", "Está en el icono de sonido de la barra.")),
        Row::new("classic", tr("Sounds of Windows, formats and effects", "Sonidos de Windows, formatos y efectos"), buttons([tr("Open", "Abrir")])),
    ];
    vec![group(eRender, "out"), group(eCapture, "in"), Group::new(tr("More", "Más"), more)].into()
}

fn change(key: &str, change: Change) -> Answer {
    if key == "classic" {
        process::open(None, "control.exe", "mmsys.cpl");
        return Ok(Done::Well);
    }
    let flow = if key.starts_with("out") { eRender } else { eCapture };
    let list = devices(flow);
    if let Some(id) = part(key, "out").or(part(key, "in")) {
        if let (Some(device), Change::Press(i)) = (list.iter().find(|d| d.id == id), change) {
            match (device.enabled, i) {
                (true, 1) => sound::choose(id),
                (on, _) => sound::enable(id, !on),
            }
        }
        return Ok(Done::Well);
    }
    let Some(device) = list.iter().find(|d| d.chosen) else { return Ok(Done::Well) };
    match (key.split_once('-').map_or("", |(_, what)| what), change) {
        ("level", Change::Slide(at)) => device.set_level(at),
        ("mute", Change::Switch(on)) if device.level().1 != on => device.switch_mute(),
        // The middle is hard to find by hand.
        ("balance", Change::Slide(at)) => device.set_balance(if (at - 0.5).abs() < 0.03 { 0.0 } else { at * 2.0 - 1.0 }),
        _ => {}
    }
    Ok(Done::Well)
}

