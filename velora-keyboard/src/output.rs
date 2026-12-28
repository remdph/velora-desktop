//! Escribe teclas con `SendInput`.

use crate::engine::{Out, vk};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

fn is_extended(v: u16) -> bool {
    const INSERT: u16 = 0x2D;
    const APPS: u16 = 0x5D;
    const DIVIDE: u16 = 0x6F;
    const NUMLOCK: u16 = 0x90;
    matches!(
        v,
        vk::PRIOR | vk::NEXT | vk::END | vk::HOME | vk::LEFT | vk::UP | vk::RIGHT | vk::DOWN | INSERT | vk::DELETE
            | vk::LWIN | vk::RWIN | APPS | vk::RMENU | vk::RCONTROL | DIVIDE | NUMLOCK | vk::SNAPSHOT
    ) || (0xA6..=0xB7).contains(&v) // navegador, volumen, multimedia
}

fn scan_for(v: u16) -> (u16, bool) {
    match v {
        vk::MASK => (0, false),
        vk::SNAPSHOT => (0x37, true),
        _ => {
            let code = unsafe { MapVirtualKeyW(v as u32, MAPVK_VK_TO_VSC_EX) };
            let prefixed = matches!(code & 0xFF00, 0xE000 | 0xE100);
            ((code & 0xFF) as u16, prefixed || is_extended(v))
        }
    }
}

fn input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, ..Default::default() };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

pub fn send(outs: &[Out]) {
    let mut inputs = Vec::with_capacity(outs.len());
    for out in outs {
        match *out {
            Out::Key { vk, down, scan, ext } => {
                let (scan, ext) = if scan != 0 { (scan, ext) } else { scan_for(vk) };
                let mut flags = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
                if ext {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                inputs.push(input(vk, scan, flags));
            }
            Out::Char(c) => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    inputs.push(input(0, *unit, KEYEVENTF_UNICODE));
                    inputs.push(input(0, *unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                }
            }
            Out::Action(_) => {}
        }
    }
    if !inputs.is_empty() {
        unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    }
}

/// Una tecla que no hace nada. Con Alt pulsado, evita que soltarlo lleve al menú de la ventana.
pub fn mask() {
    send(&[true, false].map(|down| Out::Key { vk: vk::MASK, down, scan: 0, ext: false }));
}

/// Pulsa unas teclas a la vez y las suelta. Los modificadores que ya estén pulsados no se mezclan con ellas.
pub fn press(keys: &[u16]) {
    let key = |vk: &u16, down| Out::Key { vk: *vk, down, scan: 0, ext: false };
    let mods = [vk::LCONTROL, vk::RCONTROL, vk::LSHIFT, vk::RSHIFT, vk::LMENU, vk::RMENU];
    let held: Vec<u16> = mods.into_iter().filter(|m| unsafe { GetAsyncKeyState(*m as i32) } < 0).collect();
    let mut outs: Vec<Out> = held.iter().map(|k| key(k, false)).collect();
    outs.extend(keys.iter().map(|k| key(k, true)));
    outs.extend(keys.iter().rev().map(|k| key(k, false)));
    outs.extend(held.iter().map(|k| key(k, true)));
    send(&outs);
}
