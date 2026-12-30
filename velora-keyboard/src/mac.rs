//! Los atajos de macOS que se pueden cambiar en Configuración, como los usa el motor.

use crate::engine::{Action, CTRL, Does, MacKey, Part, WIN};
use std::sync::Mutex;
use velora_core::shortcuts::{self, Chord};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_LEFT, VK_RIGHT};

const TABLE: [(&str, Action, Part); 30] = [
    ("mac_search", Action::Search, Part::Always),
    ("mac_find_files", Action::FindFiles, Part::Always),
    ("mac_apps", Action::Apps, Part::Always),
    ("mac_quit", Action::Quit, Part::Windows),
    ("mac_minimize", Action::Minimize, Part::Windows),
    ("mac_hide", Action::Hide, Part::Windows),
    ("mac_hide_others", Action::HideOthers, Part::Windows),
    ("mac_show_desktop", Action::ShowDesktop, Part::Always),
    ("mac_overview", Action::Overview, Part::Desktops),
    ("mac_previous_desktop", Action::PreviousDesktop, Part::Desktops),
    ("mac_next_desktop", Action::NextDesktop, Part::Desktops),
    ("mac_desktop_1", Action::Desktop(0), Part::Desktops),
    ("mac_desktop_2", Action::Desktop(1), Part::Desktops),
    ("mac_desktop_3", Action::Desktop(2), Part::Desktops),
    ("mac_desktop_4", Action::Desktop(3), Part::Desktops),
    ("mac_desktop_5", Action::Desktop(4), Part::Desktops),
    ("mac_desktop_6", Action::Desktop(5), Part::Desktops),
    ("mac_dock", Action::ToggleDock, Part::Always),
    ("mac_monitor", Action::Monitor, Part::Always),
    ("mac_lock", Action::Lock, Part::Always),
    ("mac_log_out", Action::LogOut, Part::Windows),
    ("mac_capture_screen", Action::CaptureScreen, Part::Captures),
    ("mac_capture_area", Action::CaptureArea, Part::Captures),
    ("mac_copy_screen", Action::CopyScreen, Part::Captures),
    ("mac_copy_area", Action::CopyArea, Part::Captures),
    ("mac_capture_video", Action::CaptureVideo, Part::Captures),
    ("mac_stop_capture", Action::StopCapture, Part::Captures),
    ("mac_language", Action::NextLanguage, Part::Always),
    ("mac_pause", Action::TogglePause, Part::Always),
    ("mac_function_keys", Action::ToggleFkeys, Part::Always),
];

/// Las teclas de Windows que hacen lo mismo que una acción, si siguen siendo esas: así vale también con el Explorador.
pub fn of_windows(action: Action) -> Option<(&'static str, VIRTUAL_KEY)> {
    const NAMES: [&str; 6] = ["desktops_1", "desktops_2", "desktops_3", "desktops_4", "desktops_5", "desktops_6"];
    match action {
        Action::PreviousDesktop => Some(("desktops_previous", VK_LEFT)),
        Action::NextDesktop => Some(("desktops_next", VK_RIGHT)),
        Action::Desktop(n) => NAMES.get(n as usize).map(|name| (*name, VIRTUAL_KEY(b'1' as u16 + n as u16))),
        _ => None,
    }
}

/// Los que hay ahora. Cambian pocas veces, y el motor los mira con cada tecla: por eso no se liberan.
pub fn keys() -> &'static [MacKey] {
    static KEPT: Mutex<Vec<&'static [MacKey]>> = Mutex::new(Vec::new());
    let now: Vec<MacKey> = TABLE
        .iter()
        .flat_map(|(name, action, part)| {
            let does = match of_windows(*action) {
                Some((theirs, key)) if shortcuts::chords(theirs).contains(&Chord::new(shortcuts::WIN | shortcuts::CTRL, key)) => Does::Keys(WIN | CTRL, key.0),
                _ => Does::Action(*action),
            };
            shortcuts::chords(name).into_iter().map(move |c| MacKey { mods: c.mods, key: shortcuts::here(c.key), does, part: *part })
        })
        .collect();
    let mut kept = KEPT.lock().unwrap();
    if let Some(same) = kept.iter().find(|k| ***k == now[..]) {
        return same;
    }
    let new: &'static [MacKey] = Box::leak(now.into_boxed_slice());
    kept.push(new);
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shortcut_of_macos_does_something() {
        for item in shortcuts::items().filter(|i| shortcuts::is_mac(shortcuts::group(i.path))) {
            let name = item.path.strip_prefix(shortcuts::PREFIX).unwrap();
            assert!(TABLE.iter().any(|(n, ..)| *n == name), "{name}");
        }
        // Lo mismo dos veces no ocupa más.
        assert!(std::ptr::eq(keys(), keys()));
    }
}
