//! Two-language UI strings.

use std::sync::atomic::{AtomicU8, Ordering};
use windows::Win32::Globalization::{GetUserDefaultLocaleName, GetUserDefaultUILanguage};

const UNKNOWN: u8 = 0;
const ENGLISH: u8 = 1;
const SPANISH: u8 = 2;

static LANGUAGE: AtomicU8 = AtomicU8::new(UNKNOWN);

/// Follows the configuration: `es`, `en`, or anything else for the display language of Windows.
pub fn set(language: &str) {
    const LANG_SPANISH: u16 = 0x0A;
    let windows = unsafe { GetUserDefaultUILanguage() } & 0x3FF;
    let spanish = match language {
        "es" => true,
        "en" => false,
        _ => windows == LANG_SPANISH,
    };
    LANGUAGE.store(if spanish { SPANISH } else { ENGLISH }, Ordering::Relaxed);
}

pub fn spanish() -> bool {
    if LANGUAGE.load(Ordering::Relaxed) == UNKNOWN {
        // Loading the configuration sets the language.
        crate::config::Config::load();
    }
    LANGUAGE.load(Ordering::Relaxed) == SPANISH
}

/// How to write dates: as in the user's region, unless it speaks another language than Velora.
pub fn locale() -> windows::core::HSTRING {
    let mut name = [0u16; 85];
    unsafe { GetUserDefaultLocaleName(&mut name) };
    let region = crate::win::from_wide(&name);
    let wanted = if spanish() { "es" } else { "en" };
    if region.split('-').next() == Some(wanted) {
        return region.into();
    }
    if spanish() { "es-ES" } else { "en-US" }.into()
}

pub fn tr(en: &'static str, es: &'static str) -> &'static str {
    if spanish() { es } else { en }
}
