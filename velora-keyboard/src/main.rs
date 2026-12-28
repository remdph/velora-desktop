//! El proceso que escucha el teclado. Lo abre Velora Desktop, y se cierra con él.

#![windows_subsystem = "windows"]

use velora_core::log;
use velora_keyboard::{everywhere, layer};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut ok = true;
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--serve", parent] => {
            log::init("keys");
            if let Ok(parent) = parent.parse() {
                layer::serve(parent);
            }
        }
        // Como administrador: nada de esto escribe en las carpetas del usuario.
        ["--everywhere"] => ok = everywhere::begin().is_ok(),
        ["--install"] => ok = everywhere::install().is_ok(),
        ["--remove"] => ok = everywhere::remove().is_ok(),
        _ => {}
    }
    velora_core::win::end_with(!ok as u32);
}
