//! Los teclados conectados y cómo se trata cada uno.

use crate::engine::{Caps, Options, Print};
use crate::router::{Dev, Swap};
use std::os::windows::io::AsRawHandle;
use velora_core::config::{KeyboardChoices, KeyboardOptions};
use velora_core::win::from_wide;
use windows::Win32::Devices::HumanInterfaceDevice::{HidD_GetManufacturerString, HidD_GetProductString};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::UI::Input::*;

/// Identificador de un dispositivo tal como lo da Windows.
pub(crate) unsafe fn path(device: HANDLE) -> String {
    unsafe {
        let mut length = 0;
        GetRawInputDeviceInfoW(Some(device), RIDI_DEVICENAME, None, &mut length);
        let mut buffer = vec![0u16; length as usize + 1];
        GetRawInputDeviceInfoW(Some(device), RIDI_DEVICENAME, Some(buffer.as_mut_ptr().cast()), &mut length);
        from_wide(&buffer).to_lowercase()
    }
}

pub(crate) unsafe fn handles() -> Vec<HANDLE> {
    unsafe {
        let size = size_of::<RAWINPUTDEVICELIST>() as u32;
        let mut count = 0;
        GetRawInputDeviceList(None, &mut count, size);
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, size);
        if got == u32::MAX {
            return Vec::new();
        }
        list.truncate(got as usize);
        list.iter().filter(|d| d.dwType == RIM_TYPEKEYBOARD).map(|d| d.hDevice).collect()
    }
}

/// Fabricante y modelo, como `046d:c548`. Es lo que se guarda en la configuración.
pub fn key(path: &str) -> String {
    let path = path.to_lowercase();
    let after = |mark: &str| {
        let digits: String = path.split_once(mark)?.1.chars().take_while(char::is_ascii_hexdigit).collect();
        // Por Bluetooth, el fabricante lleva delante de dónde sale el número.
        (digits.len() >= 4).then(|| digits[digits.len() - 4..].to_owned())
    };
    match (after("vid_").or_else(|| after("vid&")), after("pid_").or_else(|| after("pid&"))) {
        (Some(vendor), Some(product)) => format!("{vendor}:{product}"),
        _ => "internal".into(),
    }
}

/// Si un teclado es de Apple, por cable (05ac) o por Bluetooth (004c).
pub fn is_apple(key: &str) -> bool {
    key.starts_with("05ac:") || key.starts_with("004c:")
}

/// Cómo se comporta un teclado.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub dev: Dev,
    /// De qué tipo es: lo detectado, si el usuario no dijo otra cosa.
    pub apple: bool,
    pub options: Options,
    pub swap: Swap,
    /// Idioma y distribución que se pone al escribir en él. Vacío, el que haya.
    pub layout: String,
}

/// Junta las dos decisiones: qué atajos se usan, y qué teclado es y cómo se quiere.
pub fn profile(settings: &KeyboardOptions, key: &str) -> Profile {
    let none = KeyboardChoices::default();
    let own = settings.devices.get(key).unwrap_or(&none);
    let apple = match own.kind.as_str() {
        "apple" => true,
        "windows" => false,
        _ => is_apple(key),
    };
    let mac = match settings.shortcuts.as_str() {
        "macos" => true,
        "windows" => false,
        _ => apple,
    };
    // Dónde está cada tecla depende de quién lo fabricó, y no de qué tipo se quiere que sea. Solo hay algo que
    // decidir cuando los atajos son del otro sistema.
    let swap = match (mac, is_apple(key), own.modifiers.as_str()) {
        (true, false, "label") => Swap::None,
        (true, false, "left") => Swap::Left,
        (true, false, _) => Swap::Both,
        (false, true, "position") => Swap::Both,
        _ => Swap::None,
    };
    let print = match own.layout.strip_suffix(APPLE).and_then(|l| l.split(':').next()) {
        Some("0809") => Print::British,
        Some("040C") => Print::French,
        Some("0407") => Print::German,
        Some("0410") => Print::Italian,
        Some("0C0A") => Print::Spanish,
        _ => Print::Same,
    };
    let caps = match settings.caps_lock.as_str() {
        "control" => Caps::Control,
        "command" => Caps::Command,
        "escape" => Caps::Escape,
        "language" => Caps::Language,
        "nothing" => Caps::Nothing,
        _ => Caps::Same,
    };
    let options = Options {
        mac,
        print,
        // Los de PC tienen su propia tecla Fn y sus teclas de música.
        fkeys_media: apple && settings.fkeys != "function",
        fn_layer: if apple { settings.right_option != "option" } else { mac },
        cmd_alone: settings.command_alone,
        text_keys: settings.text_keys,
        window_keys: settings.window_keys,
        capture_keys: settings.capture_keys,
        desktop_keys: settings.desktop_keys,
        control_keys: settings.control_keys,
        symbols: settings.symbols,
        iso_swap: own.iso,
        caps,
        keys: crate::mac::keys(),
    };
    let served = mac || apple || own.iso || print != Print::Same || caps != Caps::Same;
    Profile { dev: if served { Dev::Mac } else { Dev::Other }, apple, options, swap, layout: own.layout.clone() }
}

/// Marca de las distribuciones con lo que imprime Apple.
pub const APPLE: &str = "+apple";

/// Pide a Windows que diga a una ventana, mientras está delante, en qué teclado se escribe.
pub fn listen(hwnd: HWND) {
    let keyboards = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: Default::default(), hwndTarget: hwnd };
    if let Err(e) = unsafe { RegisterRawInputDevices(&[keyboards], size_of::<RAWINPUTDEVICE>() as u32) } {
        velora_core::log!("raw input: {e}");
    }
}

/// Deja de pedirlo. Un gancho no recibe las teclas de las ventanas de su propio programa mientras este lo tenga pedido.
pub fn ignore() {
    let keyboards = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default() };
    if let Err(e) = unsafe { RegisterRawInputDevices(&[keyboards], size_of::<RAWINPUTDEVICE>() as u32) } {
        velora_core::log!("raw input: {e}");
    }
}

/// El teclado de un `WM_INPUT`.
///
/// # Safety
/// `l` viene de ese mensaje.
pub unsafe fn of_input(l: LPARAM) -> Option<String> {
    let mut header = RAWINPUTHEADER::default();
    let mut size = size_of::<RAWINPUTHEADER>() as u32;
    unsafe {
        let input = HRAWINPUT(l.0 as *mut _);
        let got = GetRawInputData(input, RID_HEADER, Some((&raw mut header).cast()), &mut size, size);
        if got == u32::MAX || header.dwType != RIM_TYPEKEYBOARD.0 || header.hDevice.is_invalid() {
            return None;
        }
        Some(key(&path(header.hDevice)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Keyboard {
    pub key: String,
    /// Lo que dice de sí mismo. Vacío si no dice nada.
    pub name: String,
}

fn product(path: &str) -> Option<String> {
    use std::os::windows::fs::OpenOptionsExt;
    // Sin pedir acceso, porque Windows tiene los teclados para él solo.
    let file = std::fs::OpenOptions::new().access_mode(0).share_mode(3).open(path).ok()?;
    let device = HANDLE(file.as_raw_handle());
    let (mut name, mut maker) = ([0u16; 127], [0u16; 127]);
    let size = size_of_val(&name) as u32;
    if unsafe { HidD_GetProductString(device, name.as_mut_ptr().cast(), size) } == 0 {
        return None;
    }
    let name = from_wide(&name).trim().to_owned();
    let told = unsafe { HidD_GetManufacturerString(device, maker.as_mut_ptr().cast(), size) } != 0;
    // "USB Receiver" no dice mucho sin saber de quién.
    let maker = from_wide(&maker).trim().to_owned();
    if !told || maker.is_empty() || name.contains(&maker) || is_apple(&key(path)) {
        return Some(name);
    }
    Some(format!("{maker} {name}"))
}

/// Los conectados, cada modelo una vez.
pub fn connected() -> Vec<Keyboard> {
    let mut all: Vec<Keyboard> = Vec::new();
    for path in unsafe { handles().into_iter().map(|h| path(h)).filter(|p| !p.is_empty()).collect::<Vec<_>>() } {
        let key = key(&path);
        let name = product(&path).unwrap_or_default();
        match all.iter_mut().find(|k| k.key == key) {
            Some(known) if known.name.is_empty() => known.name = name,
            Some(_) => {}
            None => all.push(Keyboard { key, name }),
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::config::Config;

    const BLUETOOTH: &str = r"\\?\HID#{00001124-0000-1000-8000-00805f9b34fb}_VID&0001004c_PID&029a&Col01#b&39227055";
    const CABLE: &str = r"\\?\HID#VID_05AC&PID_029A&MI_00#8&1b2c3d4e&0&0000";
    const LOGITECH: &str = r"\\?\HID#VID_046D&PID_C548&MI_00#a&29426d20&0&0000";
    const LAPTOP: &str = r"\\?\ACPI#PNP0303#4&2f94427b&0";

    #[test]
    fn keyboards_are_told_apart() {
        assert_eq!([BLUETOOTH, CABLE, LOGITECH, LAPTOP].map(key), ["004c:029a", "05ac:029a", "046d:c548", "internal"]);
    }

    #[test]
    fn shortcuts_and_keyboards_are_separate_choices() {
        let mut settings = Config::default().keyboard;
        let mut of = |shortcuts: &str, key: &str, own: KeyboardChoices| {
            settings.shortcuts = shortcuts.into();
            settings.devices = [(key.to_owned(), own)].into();
            let p = profile(&settings, key);
            (p.dev, p.options.mac, p.swap)
        };
        let own = |kind: &str, modifiers: &str| KeyboardChoices { kind: kind.into(), modifiers: modifiers.into(), ..Default::default() };
        let (apple, pc) = ("004c:029a", "046d:c548");
        use Dev::*;
        // Sin elegir nada, cada uno como el sistema para el que se hizo.
        assert_eq!(of("auto", apple, own("", "")), (Mac, true, Swap::None));
        assert_eq!(of("auto", pc, own("", "")), (Other, false, Swap::None));
        // Los atajos de un sistema valen en los teclados del otro.
        assert_eq!(of("macos", pc, own("", "")), (Mac, true, Swap::Both));
        assert_eq!(of("macos", pc, own("", "left")), (Mac, true, Swap::Left));
        assert_eq!(of("macos", pc, own("", "label")), (Mac, true, Swap::None));
        assert_eq!(of("windows", apple, own("", "")), (Mac, false, Swap::None));
        assert_eq!(of("windows", apple, own("", "position")), (Mac, false, Swap::Both));
        // Lo que diga el usuario pesa más que lo detectado.
        // Que se porte como uno de Apple pone sus teclas en el sitio de las de un Mac.
        assert_eq!(of("auto", pc, own("apple", "")), (Mac, true, Swap::Both));
        assert_eq!(of("auto", pc, own("apple", "label")), (Mac, true, Swap::None));
        assert_eq!(of("auto", apple, own("windows", "")), (Other, false, Swap::None));
        assert_eq!(of("macos", apple, own("", "position")), (Mac, true, Swap::None));
    }

    #[test]
    fn every_keyboard_can_have_its_layout() {
        let mut settings = Config::default().keyboard;
        settings.shortcuts = "windows".into();
        let layout = |l: &str| KeyboardChoices { layout: l.into(), ..Default::default() };
        settings.devices.insert("004c:029a".into(), layout("0809:00000809+apple"));
        settings.devices.insert("046d:c548".into(), layout("0C0A:0000040A"));
        let (apple, pc) = (profile(&settings, "004c:029a"), profile(&settings, "046d:c548"));
        assert_eq!((apple.options.print, pc.options.print), (Print::British, Print::Same));
        assert_eq!((pc.dev, pc.layout.as_str()), (Dev::Other, "0C0A:0000040A"));
        assert!(apple.options.fkeys_media && !pc.options.fkeys_media);
    }

}
