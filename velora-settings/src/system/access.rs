//! For seeing, hearing and typing in other ways.

use super::{Answer, Change, Control, Done, Group, Panel, Row, Shown, buttons, spi};
use velora_core::i18n::tr;
use velora_core::process;
use velora_core::reg::{self, HKCU};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PWSTR;

pub const PANEL: Panel = Panel {
    name: "access",
    title: ("Accessibility", "Accesibilidad"),
    glyph: '\u{E776}',
    words: "contrast animation magnifier narrator sticky keys cursor pointer size mono contraste animación lupa narrador teclas especiales puntero tamaño",
    read,
    change,
};

const CURSORS: &str = r"Control Panel\Cursors";
const POINTERS: &str = r"Software\Microsoft\Accessibility";
const SOUND: &str = r"Software\Microsoft\Multimedia\Audio";
/// Has no public name: the size of the pointer, from 32 to 256.
const SPI_SETCURSORSIZE: spi::What = SYSTEM_PARAMETERS_INFO_ACTION(0x2029);

fn contrast() -> HIGHCONTRASTW {
    let mut now = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    spi::read(SPI_GETHIGHCONTRAST, &mut now);
    now
}

fn sticky() -> STICKYKEYS {
    let mut now = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, ..Default::default() };
    spi::read(SPI_GETSTICKYKEYS, &mut now);
    now
}

fn filter() -> FILTERKEYS {
    let mut now = FILTERKEYS { cbSize: size_of::<FILTERKEYS>() as u32, ..Default::default() };
    spi::read(SPI_GETFILTERKEYS, &mut now);
    now
}

fn toggle() -> TOGGLEKEYS {
    let mut now = TOGGLEKEYS { cbSize: size_of::<TOGGLEKEYS>() as u32, ..Default::default() };
    spi::read(SPI_GETTOGGLEKEYS, &mut now);
    now
}

fn is_on(what: spi::What) -> bool {
    spi::get::<i32>(what, 0) != 0
}

/// From 1 to 15, as Windows counts it.
fn pointer_size() -> u32 {
    reg::dword(HKCU, POINTERS, "CursorSize").unwrap_or(1).clamp(1, 15)
}

fn read() -> Shown {
    let caret = spi::get::<u32>(SPI_GETCARETWIDTH, 0).clamp(1, 20);
    let size = pointer_size();
    let tools = |key: &str, en: &'static str, es: &'static str, detail: &str| Row::new(key, tr(en, es), buttons([tr("Open", "Abrir")])).detail(detail);
    vec![
        Group::new(tr("Seeing", "Vista"), vec![
            Row::new("contrast", tr("High contrast", "Contraste alto"), Control::Switch(contrast().dwFlags.contains(HCF_HIGHCONTRASTON)))
                .detail(tr("Few colours, very different from each other. It takes a moment.", "Pocos colores, muy distintos entre sí. Tarda un momento.")),
            Row::new("animation", tr("Animations of windows", "Animaciones de las ventanas"), Control::Switch(is_on(SPI_GETCLIENTAREAANIMATION))),
            Row::new("pointer", tr("Size of the pointer", "Tamaño del puntero"), Control::Slider { at: (size - 1) as f32 / 14.0, label: size.to_string() }),
            Row::new("caret", tr("Width of the text cursor", "Grosor del cursor de texto"), Control::Slider { at: (caret - 1) as f32 / 19.0, label: caret.to_string() }),
            Row::new("shadow", tr("Shadow under the pointer", "Sombra bajo el puntero"), Control::Switch(is_on(SPI_GETCURSORSHADOW))),
            tools("magnify", "Magnifier", "Lupa", tr("Windows key and + opens it too.", "La tecla Windows y + también la abre.")),
            tools("narrator", "Narrator", "Narrador", tr("Reads aloud what is on screen.", "Lee en voz alta lo que hay en pantalla.")),
        ]),
        Group::new(tr("Hearing", "Oído"), vec![
            Row::new("mono", tr("The same sound on both sides", "El mismo sonido por los dos lados"), Control::Switch(reg::dword(HKCU, SOUND, "AccessibilityMonoMixState") == Some(1)))
                .detail(tr("Programs that are open take it when they open again.", "Los programas abiertos lo toman al volver a abrirse.")),
            Row::new("sentry", tr("Flash the window when there is a warning sound", "Hacer parpadear la ventana cuando suena un aviso"), Control::Switch(is_on(SPI_GETSHOWSOUNDS))),
        ]),
        Group::new(tr("Typing", "Escritura"), vec![
            Row::new("sticky", tr("Sticky keys", "Teclas especiales"), Control::Switch(sticky().dwFlags.contains(SKF_STICKYKEYSON)))
                .detail(tr("Press the keys of a shortcut one after another.", "Pulsar las teclas de un atajo una tras otra.")),
            Row::new("sticky-shortcut", tr("Offer them when Shift is pressed five times", "Ofrecerlas al pulsar Mayús cinco veces"), Control::Switch(sticky().dwFlags.contains(SKF_HOTKEYACTIVE))),
            Row::new("filter", tr("Filter keys", "Teclas filtro"), Control::Switch(filter().dwFlags & FILTER_ON != 0))
                .detail(tr("Ignore keys pressed too briefly or repeated.", "Ignorar pulsaciones muy breves o repetidas.")),
            Row::new("toggle", tr("Beep with Caps Lock and Num Lock", "Pitido con Bloq Mayús y Bloq Num"), Control::Switch(toggle().dwFlags & TOGGLE_ON != 0)),
            tools("keyboard", "Keyboard on screen", "Teclado en pantalla", tr("For typing with the mouse or by touch.", "Para escribir con el ratón o tocando.")),
        ]),
    ]
    .into()
}

const FILTER_ON: u32 = 1;
const TOGGLE_ON: u32 = 1;

fn change(key: &str, change: Change) -> Answer {
    match (key, change) {
        ("contrast", Change::Switch(on)) => {
            let mut new = contrast();
            new.dwFlags = if on { new.dwFlags | HCF_HIGHCONTRASTON } else { new.dwFlags & !HCF_HIGHCONTRASTON };
            // Windows keeps the one it had.
            new.lpszDefaultScheme = PWSTR::null();
            spi::write(SPI_SETHIGHCONTRAST, &new)?;
        }
        ("animation", Change::Switch(on)) => spi::set_wide(SPI_SETCLIENTAREAANIMATION, on as u32)?,
        ("shadow", Change::Switch(on)) => spi::set_wide(SPI_SETCURSORSHADOW, on as u32)?,
        ("pointer", Change::Slide(at)) => {
            let size = 1 + (at * 14.0).round() as u32;
            reg::set_dword(HKCU, POINTERS, "CursorSize", size)?;
            let pixels = 32 + (size - 1) * 16;
            reg::set_dword(HKCU, CURSORS, "CursorBaseSize", pixels)?;
            spi::set_wide(SPI_SETCURSORSIZE, pixels)?;
        }
        ("caret", Change::Slide(at)) => spi::set_wide(SPI_SETCARETWIDTH, 1 + (at * 19.0).round() as u32)?,
        ("mono", Change::Switch(on)) => reg::set_dword(HKCU, SOUND, "AccessibilityMonoMixState", on as u32)?,
        ("sentry", Change::Switch(on)) => spi::set(SPI_SETSHOWSOUNDS, on as u32)?,
        ("sticky" | "sticky-shortcut", Change::Switch(on)) => {
            let mut new = sticky();
            let flag = if key == "sticky" { SKF_STICKYKEYSON } else { SKF_HOTKEYACTIVE };
            new.dwFlags = if on { new.dwFlags | flag } else { new.dwFlags & !flag };
            spi::write(SPI_SETSTICKYKEYS, &new)?;
        }
        ("filter", Change::Switch(on)) => {
            let mut new = filter();
            new.dwFlags = if on { new.dwFlags | FILTER_ON } else { new.dwFlags & !FILTER_ON };
            spi::write(SPI_SETFILTERKEYS, &new)?;
        }
        ("toggle", Change::Switch(on)) => {
            let mut new = toggle();
            new.dwFlags = if on { new.dwFlags | TOGGLE_ON } else { new.dwFlags & !TOGGLE_ON };
            spi::write(SPI_SETTOGGLEKEYS, &new)?;
        }
        ("magnify", _) => drop(process::open(None, "magnify.exe", "")),
        ("narrator", _) => drop(process::open(None, "narrator.exe", "")),
        ("keyboard", _) => drop(process::open(None, "osk.exe", "")),
        _ => {}
    }
    Ok(Done::Well)
}
