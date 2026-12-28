//! Los idiomas del teclado y sus distribuciones.

use velora_core::reg;
use velora_core::win::from_wide;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME, LOCALE_SLOCALIZEDDISPLAYNAME};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
    TF_IPPMF_FORSESSION, TF_PROFILETYPE_KEYBOARDLAYOUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, WM_INPUTLANGCHANGEREQUEST,
};
use windows::core::{BOOL, GUID, HSTRING, PCWSTR};

const LAYOUTS: &str = r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts";

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub handle: isize,
    /// Nombre completo del idioma, como "Español (España)".
    pub language: String,
    /// El idioma en dos letras.
    pub code: String,
    /// Nombre de la distribución, como "United Kingdom".
    pub name: String,
    /// Cómo la conoce Windows: idioma y distribución.
    pub id: String,
}

/// Idioma, distribución y nombre de las más habituales, para añadirlas.
pub const COMMON: &[(&str, &str)] = &[
    ("0C0A:0000040A", "Español (España)"),
    ("080A:0000080A", "Español (Latinoamérica)"),
    ("0409:00000409", "English (US)"),
    ("0409:00020409", "English (US, International)"),
    ("0809:00000809", "English (UK)"),
    ("0416:00010416", "Português (Brasil, ABNT2)"),
    ("0816:00000816", "Português (Portugal)"),
    ("040C:0000040C", "Français (AZERTY)"),
    ("0C0C:00001009", "Français (Canada)"),
    ("0407:00000407", "Deutsch (QWERTZ)"),
    ("0807:00000807", "Deutsch (Schweiz)"),
    ("0410:00000410", "Italiano"),
    ("0413:00020409", "Nederlands"),
    ("0403:0000040A", "Català"),
    ("041D:0000041D", "Svenska"),
    ("0414:00000414", "Norsk"),
    ("0406:00000406", "Dansk"),
    ("040B:0000040B", "Suomi"),
    ("0415:00000415", "Polski"),
    ("0405:00000405", "Čeština"),
    ("041F:0000041F", "Türkçe (Q)"),
    ("0419:00000419", "Русский"),
    ("0422:00020422", "Українська"),
    ("0408:00000408", "Ελληνικά"),
    ("040D:0002040D", "עברית"),
    ("0401:00000401", "العربية"),
    ("0409:00010409", "English (Dvorak)"),
];

/// Las de los teclados de Apple que se saben escribir.
pub const APPLE: &[(&str, &str)] = &[
    ("0409:00000409+apple", "Apple, English (US)"),
    ("0809:00000809+apple", "Apple, English (UK)"),
    ("0C0A:0000040A+apple", "Apple, Español"),
    ("040C:0000040C+apple", "Apple, Français"),
    ("0407:00000407+apple", "Apple, Deutsch"),
    ("0410:00000410+apple", "Apple, Italiano"),
];

/// Como la conoce Windows, sin la marca de las de Apple.
pub fn plain(id: &str) -> &str {
    id.trim_end_matches(crate::devices::APPLE)
}

fn locale(language: u32, what: u32) -> String {
    let mut buffer = [0u16; 128];
    unsafe { GetLocaleInfoW(language, what, Some(&mut buffer)) };
    from_wide(&buffer)
}

/// El número con el que Windows guarda la distribución de un identificador en uso.
fn layout_number(handle: isize) -> String {
    let high = (handle as usize >> 16) as u32 & 0xFFFF;
    if high & 0xF000 == 0xF000 {
        // Las variantes llevan un número propio, y hay que buscar de cuál es.
        let wanted = format!("{:04x}", high & 0x0FFF);
        let is = |key: &String| {
            let id = reg::string(HKEY_LOCAL_MACHINE, &format!(r"{LAYOUTS}\{key}"), "Layout Id");
            id.is_some_and(|id| id.eq_ignore_ascii_case(&wanted))
        };
        if let Some(key) = reg::keys(HKEY_LOCAL_MACHINE, LAYOUTS).into_iter().find(is) {
            return key.to_uppercase();
        }
    }
    format!("{high:08X}")
}

fn describe(handle: isize) -> Layout {
    let language = handle as u32 & 0xFFFF;
    let number = layout_number(handle);
    Layout {
        handle,
        language: locale(language, LOCALE_SLOCALIZEDDISPLAYNAME),
        code: locale(language, LOCALE_SISO639LANGNAME).to_uppercase(),
        name: reg::string(HKEY_LOCAL_MACHINE, &format!(r"{LAYOUTS}\{number}"), "Layout Text").unwrap_or_default(),
        id: format!("{language:04X}:{number}"),
    }
}

/// Los que se pueden usar ahora.
pub fn installed() -> Vec<Layout> {
    let mut handles = [HKL::default(); 32];
    let count = unsafe { GetKeyboardLayoutList(Some(&mut handles)) };
    handles[..count.max(0) as usize].iter().map(|h| describe(h.0 as isize)).collect()
}

/// El de la ventana en primer plano.
pub fn current() -> isize {
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)).0 as isize }
}

/// Lo que cabe en la barra: el idioma, y la distribución si hay dos del mismo.
pub fn short(layouts: &[Layout], handle: isize) -> String {
    let Some(this) = layouts.iter().find(|l| l.handle == handle) else { return describe(handle).code };
    let same = layouts.iter().filter(|l| l.code == this.code).count() > 1;
    if same { brief(&this.name) } else { this.code.clone() }
}

fn brief(name: &str) -> String {
    match name {
        "United Kingdom" => "UK".into(),
        "United States-International" => "INTL".into(),
        "Latin American" => "LAT".into(),
        name if name.chars().count() <= 4 => name.to_uppercase(),
        name => name.chars().filter(|c| c.is_alphabetic()).take(3).collect::<String>().to_uppercase(),
    }
}

/// Cambia el idioma en una ventana y en las que se abran.
pub fn activate(front: HWND, handle: isize) {
    unsafe {
        let _ = PostMessageW(Some(front), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(handle));
        let everywhere = || -> windows::core::Result<()> {
            let profiles: ITfInputProcessorProfileMgr =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let (language, none) = (handle as u16, GUID::zeroed());
            let flags = TF_IPPMF_FORSESSION | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE;
            profiles.ActivateProfile(TF_PROFILETYPE_KEYBOARDLAYOUT, language, &none, &none, HKL(handle as *mut _), flags)
        };
        let _ = everywhere();
    }
}

/// Pasa al siguiente de la lista.
pub fn next(front: HWND) {
    let layouts = installed();
    let at = layouts.iter().position(|l| l.handle == current()).unwrap_or(0);
    if let Some(layout) = layouts.get((at + 1) % layouts.len().max(1)) {
        activate(front, layout.handle);
    }
}

fn change(id: &str, flags: u32) -> bool {
    windows::core::link!("input.dll" "system" fn InstallLayoutOrTip(id: PCWSTR, flags: u32) -> BOOL);
    let id = HSTRING::from(id);
    unsafe { InstallLayoutOrTip(PCWSTR(id.as_ptr()), flags) }.as_bool()
}

/// Añade un idioma con su distribución a los del usuario.
pub fn add(id: &str) -> bool {
    change(id, 0)
}

/// Lo quita. El último no se puede quitar.
pub fn remove(id: &str) -> bool {
    const UNINSTALL: u32 = 1;
    installed().len() > 1 && change(id, UNINSTALL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(handle: isize, code: &str, name: &str) -> Layout {
        Layout { handle, language: String::new(), code: code.into(), name: name.into(), id: String::new() }
    }

    #[test]
    fn two_of_the_same_language_are_told_apart() {
        let all = [layout(1, "EN", "US"), layout(2, "EN", "United Kingdom"), layout(3, "ES", "Spanish")];
        assert_eq!([1, 2, 3].map(|h| short(&all, h)), ["US", "UK", "ES"]);
    }

    #[test]
    fn the_ones_in_use_have_a_name() {
        for l in installed() {
            assert!(l.id.len() == 13 && l.code.len() >= 2 && !l.name.is_empty(), "{l:?}");
        }
    }

    #[test]
    fn common_ones_exist_in_windows() {
        for (id, name) in COMMON {
            let number = &id[5..];
            assert!(reg::string(HKEY_LOCAL_MACHINE, &format!(r"{LAYOUTS}\{number}"), "Layout Text").is_some(), "{name}");
        }
    }
}
