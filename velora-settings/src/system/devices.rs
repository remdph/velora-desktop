//! What is connected to the computer: by Bluetooth, the mouse, the touchpad and the printers.

use super::{Answer, Button, Change, Control, Done, Group, Panel, Row, Shown, bluetooth, buttons, part, spi};
use velora_core::i18n::tr;
use velora_core::process;
use velora_core::reg::{self, HKCU};
use velora_core::win::from_wide;
use windows::Win32::Graphics::Printing::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Input::{GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RID_DEVICE_INFO, RIDI_DEVICEINFO, RIM_TYPEHID};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

pub const PANEL: Panel = Panel {
    name: "devices",
    title: ("Bluetooth and devices", "Bluetooth y dispositivos"),
    glyph: '\u{E702}',
    words: "bluetooth mouse pointer wheel touchpad printer usb scroll ratón puntero rueda panel táctil impresora desplazamiento",
    read,
    change,
};

const TOUCHPAD: &str = r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad";

fn mouse() -> Group {
    let speed = spi::get::<i32>(SPI_GETMOUSESPEED, 0).clamp(1, 20);
    let [_, _, faster] = spi::get::<[i32; 3]>(SPI_GETMOUSE, 0);
    let lines = spi::get::<u32>(SPI_GETWHEELSCROLLLINES, 0);
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let wheel = [1u32, 2, 3, 5, 7, 10, 15];
    let mut options: Vec<String> = wheel.iter().map(|n| super::text::count(*n as usize, tr("line", "línea"), tr("lines", "líneas"))).collect();
    options.push(tr("A whole page", "Una página entera").into());
    let at = if lines == u32::MAX { Some(wheel.len()) } else { wheel.iter().position(|n| *n == lines) };
    let double = unsafe { GetDoubleClickTime() };
    Group::new(tr("Mouse", "Ratón"), vec![
        Row::new("mouse-speed", tr("Pointer speed", "Velocidad del puntero"), Control::Slider { at: (speed - 1) as f32 / 19.0, label: speed.to_string() }),
        Row::new("mouse-faster", tr("Go faster when moved quickly", "Ir más rápido al moverlo deprisa"), Control::Switch(faster != 0))
            .detail(tr("Windows calls it enhance pointer precision. In games it is better off.", "Windows lo llama mejorar la precisión del puntero. En juegos es mejor apagarlo.")),
        Row::new("mouse-swap", tr("The main button is the right one", "El botón principal es el derecho"), Control::Switch(swapped)),
        Row::new("mouse-wheel", tr("Each turn of the wheel moves", "Cada giro de la rueda mueve"), Control::Choice { options, at }),
        Row::new("mouse-under", tr("The wheel moves the window under the pointer", "La rueda mueve la ventana bajo el puntero"), Control::Switch(spi::get::<u32>(SPI_GETMOUSEWHEELROUTING, 0) != 0))
            .detail(tr("Even if another one is in use.", "Aunque se esté usando otra.")),
        Row::new("mouse-double", tr("Time for a double click", "Tiempo para el doble clic"), Control::Slider { at: (double.clamp(200, 900) - 200) as f32 / 700.0, label: format!("{double} ms") }),
    ])
}

/// Only where there is one of those Windows knows how to set up.
fn touchpad() -> Option<Group> {
    if reg::dword(HKCU, &format!(r"{TOUCHPAD}\Status"), "Enabled").is_none() || !has_touchpad() {
        return None;
    }
    let on = |name: &str, other: bool| Control::Switch(reg::dword(HKCU, TOUCHPAD, name).map_or(other, |v| v != 0));
    Some(Group::new(tr("Touchpad", "Panel táctil"), vec![
        Row::new("touch:TapsEnabled", tr("Tap to click", "Tocar para hacer clic"), on("TapsEnabled", true)),
        Row::new("touch:TwoFingerTapEnabled", tr("Tap with two fingers for the other button", "Tocar con dos dedos para el otro botón"), on("TwoFingerTapEnabled", true)),
        Row::new("touch:PanEnabled", tr("Scroll with two fingers", "Desplazar con dos dedos"), on("PanEnabled", true)),
        Row::new("touch:ScrollDirection", tr("Scroll the other way", "Desplazar al revés"), on("ScrollDirection", false)),
        Row::new("touch:ZoomEnabled", tr("Pinch to zoom", "Pellizcar para ampliar"), on("ZoomEnabled", true)),
        Row::new("touch:LeaveOnWithMouse", tr("Leave it on with a mouse", "Dejarlo activo con un ratón"), on("LeaveOnWithMouse", true)),
    ]))
}

/// The registry has those settings even in a computer without one.
fn has_touchpad() -> bool {
    const DIGITIZERS: (u16, u16) = (0x0D, 0x05);
    unsafe {
        let (mut count, size) = (0, size_of::<RAWINPUTDEVICELIST>() as u32);
        GetRawInputDeviceList(None, &mut count, size);
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, size);
        list.iter().take(if got == u32::MAX { 0 } else { got as usize }).any(|device| {
            let mut info = RID_DEVICE_INFO { cbSize: size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
            let mut length = info.cbSize;
            let read = GetRawInputDeviceInfoW(Some(device.hDevice), RIDI_DEVICEINFO, Some((&raw mut info).cast()), &mut length);
            read != u32::MAX && info.dwType == RIM_TYPEHID && (info.Anonymous.hid.usUsagePage, info.Anonymous.hid.usUsage) == DIGITIZERS
        })
    }
}

fn default_printer() -> String {
    let mut length = 512u32;
    let mut name = [0u16; 512];
    let found = unsafe { GetDefaultPrinterW(Some(PWSTR(name.as_mut_ptr())), &mut length) };
    if found.as_bool() { from_wide(&name) } else { String::new() }
}

fn printers() -> Vec<(String, u32)> {
    unsafe {
        let (mut needed, mut count) = (0, 0);
        let kinds = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let _ = EnumPrintersW(kinds, PCWSTR::null(), 2, None, &mut needed, &mut count);
        // Aligned as what it holds.
        let mut memory = vec![0u64; needed as usize / 8 + 1];
        let bytes = std::slice::from_raw_parts_mut(memory.as_mut_ptr().cast::<u8>(), needed as usize);
        if needed == 0 || EnumPrintersW(kinds, PCWSTR::null(), 2, Some(bytes), &mut needed, &mut count).is_err() {
            return Vec::new();
        }
        let list = std::slice::from_raw_parts(memory.as_ptr().cast::<PRINTER_INFO_2W>(), count as usize);
        list.iter().map(|p| (p.pPrinterName.to_string().unwrap_or_default(), p.cJobs)).collect()
    }
}

fn printing() -> Group {
    let chosen = default_printer();
    let mut rows: Vec<Row> = Vec::new();
    for (name, jobs) in printers() {
        let is_chosen = name == chosen;
        let mut both = vec![Button { label: tr("Queue", "Cola").into(), primary: false, question: None }];
        if !is_chosen {
            both.push(Button { label: tr("Use by default", "Usar siempre").into(), primary: false, question: None });
        }
        let state = if is_chosen { tr("The one used by default", "La que se usa si no eliges otra").to_owned() } else { String::new() };
        let waiting = (jobs > 0).then(|| super::text::count(jobs as usize, tr("document waiting", "documento en espera"), tr("documents waiting", "documentos en espera")));
        let detail: Vec<String> = [Some(state), waiting].into_iter().flatten().filter(|t| !t.is_empty()).collect();
        rows.push(Row::new(format!("printer:{name}"), &name, Control::Buttons(both)).detail(detail.join(" · ")).glyph('\u{E749}'));
    }
    rows.push(Row::new("printer-add", tr("Add a printer", "Añadir una impresora"), buttons([tr("Add…", "Añadir…")])).glyph('\u{E710}'));
    Group::new(tr("Printers", "Impresoras"), rows)
}

fn read() -> Shown {
    let mut groups: Vec<Group> = bluetooth::group().into_iter().collect();
    groups.push(mouse());
    groups.extend(touchpad());
    groups.push(printing());
    Shown { groups, again: bluetooth::is_busy().then_some(700) }
}

fn change(key: &str, change: Change) -> Answer {
    if let Some(answer) = bluetooth::change(key, &change) {
        return answer;
    }
    if let (Some(name), Change::Switch(on)) = (part(key, "touch"), &change) {
        reg::set_dword(HKCU, TOUCHPAD, name, if *on { u32::MAX } else { 0 })?;
        super::tell_everyone("PrecisionTouchPad");
        return Ok(Done::Well);
    }
    if let (Some(name), Change::Press(i)) = (part(key, "printer"), &change) {
        if *i == 0 {
            process::open(None, "rundll32.exe", &format!("printui.dll,PrintUIEntry /o /n \"{}\"", name.replace('"', "")));
        } else if !unsafe { SetDefaultPrinterW(&HSTRING::from(name)) }.as_bool() {
            return Err(tr("Windows did not accept it.", "Windows no lo aceptó.").into());
        }
        return Ok(Done::Well);
    }
    match (key, change) {
        ("mouse-speed", Change::Slide(at)) => spi::set_wide(SPI_SETMOUSESPEED, (1.0 + at * 19.0).round() as u32)?,
        ("mouse-faster", Change::Switch(on)) => spi::write(SPI_SETMOUSE, &if on { [6i32, 10, 1] } else { [0, 0, 0] })?,
        ("mouse-swap", Change::Switch(on)) => spi::set(SPI_SETMOUSEBUTTONSWAP, on as u32)?,
        ("mouse-wheel", Change::Choose(i)) => spi::set(SPI_SETWHEELSCROLLLINES, [1, 2, 3, 5, 7, 10, 15].get(i).copied().unwrap_or(u32::MAX))?,
        ("mouse-under", Change::Switch(on)) => spi::set_wide(SPI_SETMOUSEWHEELROUTING, if on { 2 } else { 0 })?,
        ("mouse-double", Change::Slide(at)) => spi::set(SPI_SETDOUBLECLICKTIME, (200.0 + at * 700.0).round() as u32)?,
        ("printer-add", _) => {
            process::open(None, "rundll32.exe", "printui.dll,PrintUIEntry /il");
        }
        _ => {}
    }
    Ok(Done::Well)
}
