//! Lo que los atajos hacen con las ventanas: cerrarlas, minimizarlas y ocultarlas.

use crate::engine::Action;
use velora_core::tasks::{Identifier, app_windows, is_minimized};
use velora_core::win::window_pid;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongPtrW, PostMessageW, SC_CLOSE, SW_MINIMIZE, ShowWindowAsync, WINDOW_STYLE, WM_SYSCOMMAND, WS_MINIMIZEBOX, WS_SYSMENU,
};

/// Las ventanas a la vista del programa de una, y las de los demás.
fn siblings(front: HWND) -> (Vec<HWND>, Vec<HWND>) {
    let mut identifier = Identifier::default();
    let windows = app_windows();
    if !windows.contains(&front) {
        return Default::default();
    }
    let own = identifier.identify(front);
    windows.into_iter().filter(|h| !is_minimized(*h)).partition(|h| own.owns(&identifier.identify(*h)))
}

fn minimize(windows: Vec<HWND>) {
    for hwnd in windows {
        let _ = unsafe { ShowWindowAsync(hwnd, SW_MINIMIZE) };
    }
}

/// Si una acción es de estas, y por tanto la tiene que hacer quien pueda tocar la ventana.
pub fn is_about_windows(action: Action) -> bool {
    matches!(action, Action::Minimize | Action::Hide | Action::HideOthers | Action::Quit)
}

/// Hace una de esas acciones con la ventana que está delante.
pub fn perform(action: Action, front: HWND) {
    let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(front, GWL_STYLE) } as u32);
    match action {
        // También los diálogos que se pueden minimizar, aunque no estén en el Dock.
        Action::Minimize if style.contains(WS_MINIMIZEBOX) => minimize(vec![front]),
        Action::Hide => minimize(siblings(front).0),
        Action::HideOthers => minimize(siblings(front).1),
        Action::Quit => {
            let mut windows = siblings(front).0;
            // Un diálogo que no está en el Dock se cierra solo. El escritorio, nunca.
            if windows.is_empty() && style.contains(WS_SYSMENU) && window_pid(front) != std::process::id() {
                windows.push(front);
            }
            for hwnd in windows {
                let _ = unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
            }
        }
        _ => {}
    }
}
