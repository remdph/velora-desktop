//! When the computer rests, and how much it saves.

use super::{Answer, Change, Control, Done, Group, Panel, Row, Shown, buttons};
use velora_core::i18n::tr;
use velora_core::power::{active, schemes};
use velora_core::process;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Power::*;
use windows::core::GUID;

pub const PANEL: Panel = Panel {
    name: "power",
    title: ("Power", "Energía"),
    glyph: '\u{E945}',
    words: "battery sleep hibernate screen off plan performance lid batería suspender hibernar apagar pantalla rendimiento tapa",
    read,
    change,
};

const SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const SLEEP_AFTER: GUID = GUID::from_u128(0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da);
const HIBERNATE_AFTER: GUID = GUID::from_u128(0x9d7815a6_7ee4_497e_8888_515a05f02364);
const VIDEO: GUID = GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
const SCREEN_AFTER: GUID = GUID::from_u128(0x3c0bc021_c8a8_4e07_a973_6b14cbcb2b7e);
const BUTTONS: GUID = GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347);
const LID: GUID = GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936);
const POWER_BUTTON: GUID = GUID::from_u128(0x7648efa3_dd9c_4e3e_b566_50f929386280);

/// Whether waking up asks who is there. It hangs from no group.
const NO_GROUP: GUID = GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294);
const LOCK: GUID = GUID::from_u128(0x0e796bdb_100d_47d6_a2d5_f7d2daa51f51);

/// In minutes. Zero is never.
const TIMES: [u32; 11] = [1, 3, 5, 10, 15, 20, 30, 45, 60, 120, 0];

/// The value plugged in, or on battery.
fn value(group: &GUID, setting: &GUID, battery: bool) -> Option<u32> {
    let scheme = active()?;
    let mut value = 0;
    let read = unsafe {
        if battery {
            PowerReadDCValueIndex(None, Some(&scheme), Some(group), Some(setting), &mut value)
        } else {
            PowerReadACValueIndex(None, Some(&scheme), Some(group), Some(setting), &mut value).0
        }
    };
    (read == 0).then_some(value)
}

fn set_value(group: &GUID, setting: &GUID, battery: bool, value: u32) -> Result<(), String> {
    let not = || tr("Windows did not accept it.", "Windows no lo aceptó.").to_owned();
    let scheme = active().ok_or_else(not)?;
    let done = unsafe {
        let written = if battery {
            PowerWriteDCValueIndex(None, &scheme, Some(group), Some(setting), value)
        } else {
            PowerWriteACValueIndex(None, &scheme, Some(group), Some(setting), value).0
        };
        written == 0 && PowerSetActiveScheme(None, Some(&scheme)) == ERROR_SUCCESS
    };
    if done { Ok(()) } else { Err(not()) }
}

pub fn asks_password() -> Option<bool> {
    value(&NO_GROUP, &LOCK, false).map(|v| v != 0)
}

/// With permission.
pub fn set_asks_password(on: bool) -> Result<(), String> {
    set_value(&NO_GROUP, &LOCK, false, on as u32)?;
    set_value(&NO_GROUP, &LOCK, true, on as u32)
}

fn times(seconds: Option<u32>) -> Option<Control> {
    let now = seconds?.div_ceil(60);
    let name = |m: u32| match m {
        0 => tr("Never", "Nunca").to_owned(),
        60.. if m.is_multiple_of(60) => super::text::count(m as usize / 60, tr("hour", "hora"), tr("hours", "horas")),
        _ => super::text::count(m as usize, tr("minute", "minuto"), tr("minutes", "minutos")),
    };
    let mut options: Vec<String> = TIMES.iter().map(|m| name(*m)).collect();
    let at = TIMES.iter().position(|m| *m == now).unwrap_or_else(|| {
        // Another program chose one that is not in the list.
        options.push(name(now));
        options.len() - 1
    });
    Some(Control::Choice { options, at: Some(at) })
}

const REST: [(&str, &str, &str, GUID, GUID); 3] = [
    ("screen", "Turn off the screen after", "Apagar la pantalla después de", VIDEO, SCREEN_AFTER),
    ("sleep", "Sleep after", "Suspender después de", SLEEP, SLEEP_AFTER),
    ("hibernate", "Hibernate after", "Hibernar después de", SLEEP, HIBERNATE_AFTER),
];
const PRESS: [(&str, &str, &str, GUID); 2] = [
    ("button", "The power button", "El botón de encendido", POWER_BUTTON),
    ("lid", "Closing the lid", "Al cerrar la tapa", LID),
];

fn read() -> Shown {
    let mut state = SYSTEM_POWER_STATUS::default();
    let _ = unsafe { GetSystemPowerStatus(&mut state) };
    let battery = state.BatteryFlag != 128 && state.BatteryFlag != 255;
    let mut able = SYSTEM_POWER_CAPABILITIES::default();
    let _ = unsafe { GetPwrCapabilities(&mut able) };
    let mut groups = Vec::new();
    if battery {
        let left = state.BatteryLifePercent.min(100);
        let how = match (state.ACLineStatus, state.BatteryLifeTime) {
            (1, _) => tr("Plugged in", "Enchufado").to_owned(),
            (_, u32::MAX) => tr("On battery", "Con batería").to_owned(),
            (_, seconds) => format!("{} {} h {:02} min", tr("Left:", "Quedan:"), seconds / 3600, seconds / 60 % 60),
        };
        groups.push(Group::new(tr("Battery", "Batería"), vec![Row::new("battery", format!("{left} %"), Control::Value(how)).bar(left as f32 / 100.0 * 0.92).glyph('\u{E83F}')]));
    }
    let schemes = schemes();
    if !schemes.is_empty() {
        let now = active();
        let at = schemes.iter().position(|(id, _)| Some(*id) == now);
        let row = Row::new("plan", tr("Plan", "Plan"), Control::Choice { options: schemes.into_iter().map(|(_, n)| n).collect(), at });
        groups.push(Group::new(tr("Performance", "Rendimiento"), vec![row.detail(tr("How much it uses, against how fast it goes.", "Cuánto gasta frente a lo rápido que va."))]));
    }
    for on_battery in [false, true].into_iter().filter(|b| !b || battery) {
        let suffix = if on_battery { "battery" } else { "plugged" };
        let mut rows: Vec<Row> = Vec::new();
        for (key, en, es, group, setting) in &REST {
            if *key == "hibernate" && able.HiberFilePresent == 0 || *key == "sleep" && able.SystemS3 == 0 && able.AoAc == 0 {
                continue;
            }
            if let Some(control) = times(value(group, setting, on_battery)) {
                rows.push(Row::new(format!("{key}-{suffix}"), tr(en, es), control));
            }
        }
        for (key, en, es, setting) in &PRESS {
            if *key == "lid" && able.LidPresent == 0 {
                continue;
            }
            let options = [tr("Does nothing", "No hace nada"), tr("Puts it to sleep", "Lo suspende"), tr("Hibernates it", "Lo hiberna"), tr("Shuts it down", "Lo apaga")];
            if let Some(now) = value(&BUTTONS, setting, on_battery) {
                rows.push(Row::new(format!("{key}-{suffix}"), tr(en, es), Control::Choice { options: options.map(str::to_owned).to_vec(), at: Some(now.min(3) as usize) }));
            }
        }
        let title = match (battery, on_battery) {
            (false, _) => tr("When nobody uses it", "Cuando nadie lo usa"),
            (_, false) => tr("Plugged in", "Enchufado"),
            _ => tr("On battery", "Con batería"),
        };
        groups.push(Group::new(title, rows));
    }
    let more = Row::new("more", tr("Everything a plan has", "Todo lo que tiene un plan"), buttons([tr("Open", "Abrir")]));
    groups.push(Group::new(tr("More", "Más"), vec![more.detail(tr("Disks, USB, processor and the rest.", "Discos, USB, procesador y lo demás."))]));
    groups.into()
}

fn change(key: &str, change: Change) -> Answer {
    match (key, &change) {
        ("plan", Change::Choose(i)) => {
            if let Some((id, _)) = schemes().get(*i)
                && unsafe { PowerSetActiveScheme(None, Some(id)) } != ERROR_SUCCESS
            {
                return Err(tr("Windows did not accept it.", "Windows no lo aceptó.").into());
            }
        }
        ("more", _) => {
            process::open(None, "control.exe", "powercfg.cpl,,3");
        }
        (_, Change::Choose(i)) => {
            let Some((what, suffix)) = key.split_once('-') else { return Ok(Done::Well) };
            let battery = suffix == "battery";
            if let Some((.., group, setting)) = REST.iter().find(|r| r.0 == what)
                && let Some(minutes) = TIMES.get(*i)
            {
                set_value(group, setting, battery, minutes * 60)?;
            } else if let Some((.., setting)) = PRESS.iter().find(|r| r.0 == what) {
                set_value(&BUTTONS, setting, battery, *i as u32)?;
            }
        }
        _ => {}
    }
    Ok(Done::Well)
}
