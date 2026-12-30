//! La capa vista desde el escritorio, que la pone en marcha y hace lo que pide.
//!
//! Es otro proceso, [`crate::everywhere::PROGRAM`], por dos motivos: un gancho no recibe las teclas de las ventanas de
//! su propio programa si este usa también Raw Input, y así dejaban de funcionar los atajos sobre el escritorio; y ese
//! proceso puede tener permiso para atender a las ventanas de administrador sin que lo tenga el escritorio.

use crate::everywhere;
use crate::engine::Action;
use crate::router::Habits;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use velora_core::ipc::{self, KeysOrder};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{GlobalDeleteAtom, GlobalGetAtomNameW};
use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW};

static STATE: AtomicUsize = AtomicUsize::new(0);

pub fn start() {
    everywhere::open();
}

fn order(order: KeysOrder) -> bool {
    ipc::post(ipc::KEYS_CLASS, ipc::keys_order_message(), WPARAM(order as usize), LPARAM(0))
}

/// Vuelve a leer la configuración.
pub fn reload() {
    order(KeysOrder::Reload);
}

/// Deja de tocar las teclas hasta que se llame otra vez.
pub fn toggle_pause() {
    order(KeysOrder::TogglePause);
}

/// Deja las teclas como vienen, para quien va a leerlas todas, y dice cómo es el teclado en el que se escribe. Se acaba con
/// [`wake`], o al rato sola. Vale desde cualquier programa.
pub fn rest() -> Habits {
    let Some(hwnd) = ipc::find(ipc::KEYS_CLASS) else { return Habits::default() };
    let (order, mut answer) = (WPARAM(KeysOrder::Rest as usize), 0);
    unsafe { SendMessageTimeoutW(hwnd, ipc::keys_order_message(), order, LPARAM(0), SMTO_ABORTIFHUNG, 300, Some(&mut answer)) };
    Habits::unpack(answer)
}

pub fn wake() {
    order(KeysOrder::Wake);
}

/// Suelta lo que tenga pulsado y se cierra. Para antes de cerrar el programa.
pub fn stop() {
    STATE.store(0, Relaxed);
    if let Some(hwnd) = ipc::find(ipc::KEYS_CLASS) {
        let stop = WPARAM(KeysOrder::Stop as usize);
        unsafe { SendMessageTimeoutW(hwnd, ipc::keys_order_message(), stop, LPARAM(0), SMTO_ABORTIFHUNG, 800, None) };
    }
}

/// Lo que la capa cuenta de sí misma, en `ipc::keys_state_message`. Devuelve si cambió algo.
pub fn note(w: WPARAM) -> bool {
    STATE.swap(w.0, Relaxed) != w.0
}

fn is(bit: usize) -> bool {
    STATE.load(Relaxed) & bit != 0
}

/// Si hay algún teclado al que atender.
pub fn is_on() -> bool {
    is(ipc::KEYS_ON)
}

pub fn is_paused() -> bool {
    is(ipc::KEYS_PAUSED)
}

/// Si llega también a las ventanas de administrador.
pub fn is_everywhere() -> bool {
    is(ipc::KEYS_EVERYWHERE)
}

/// La acción que pide un `ipc::keyboard_message`.
pub fn action(w: WPARAM) -> Option<Action> {
    crate::layer::ACTIONS.get(w.0).copied()
}

/// La distribución que pide un `ipc::keys_layout_message`. Vacía, la que hubiera antes. Se lee una sola vez.
pub fn layout(w: WPARAM) -> String {
    let Ok(atom) = u16::try_from(w.0) else { return String::new() };
    if atom == 0 {
        return String::new();
    }
    let mut name = [0u16; 256];
    unsafe {
        let length = GlobalGetAtomNameW(atom, &mut name) as usize;
        GlobalDeleteAtom(atom);
        String::from_utf16_lossy(&name[..length])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_survives_the_trip() {
        for (i, expected) in crate::layer::ACTIONS.iter().enumerate() {
            assert_eq!(action(WPARAM(i)), Some(*expected));
        }
        assert_eq!(action(WPARAM(crate::layer::ACTIONS.len())), None);
    }

    #[test]
    fn a_layout_survives_the_trip() {
        let sent = crate::layer::pack("0C0A:0000040A");
        assert!(sent.0 != 0);
        assert_eq!(layout(sent), "0C0A:0000040A");
        assert_eq!(layout(crate::layer::pack("")), "");
    }
}
