//! What Velora says, in the language of the user.
//!
//! English and Spanish are in the sources, side by side. The others are files next to the programs, one for each
//! language, with a line for each text: in English, in Spanish and in that language. A program only reads that of the
//! language in use, and says in English whatever is not in it.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::Win32::Globalization::{GetUserDefaultLocaleName, GetUserDefaultUILanguage, LCIDToLocaleName};

pub struct Language {
    /// As the configuration has it.
    pub code: &'static str,
    /// As it calls itself.
    pub name: &'static str,
    /// Where it is spoken, when the region of the user is of another language.
    region: &'static str,
    /// What goes before the decimals, and between thousands.
    marks: (char, char),
}

const fn language(code: &'static str, name: &'static str, region: &'static str, marks: (char, char)) -> Language {
    Language { code, name, region, marks }
}

/// The first two are in the sources.
pub static LANGUAGES: [Language; 11] = [
    language("en", "English", "en-US", ('.', ',')),
    language("es", "Español", "es-ES", (',', '.')),
    language("fr", "Français", "fr-FR", (',', '\u{202F}')),
    language("it", "Italiano", "it-IT", (',', '.')),
    language("de", "Deutsch", "de-DE", (',', '.')),
    language("pt", "Português", "pt-BR", (',', '.')),
    language("ja", "日本語", "ja-JP", ('.', ',')),
    language("zh", "简体中文", "zh-CN", ('.', ',')),
    language("zh-hant", "繁體中文", "zh-TW", ('.', ',')),
    language("ko", "한국어", "ko-KR", ('.', ',')),
    language("ru", "Русский", "ru-RU", (',', '\u{A0}')),
];

const UNKNOWN: usize = usize::MAX;
const ENGLISH: usize = 0;
const SPANISH: usize = 1;

static NOW: AtomicUsize = AtomicUsize::new(UNKNOWN);

/// The language of a name such as `pt-BR`, if Velora speaks it.
fn of_locale(name: &str) -> Option<usize> {
    let mut parts = name.split(['-', '_']);
    let first = parts.next()?.to_ascii_lowercase();
    let traditional = first == "zh" && parts.any(|p| ["hant", "tw", "hk", "mo"].contains(&p.to_ascii_lowercase().as_str()));
    let code = if traditional { "zh-hant" } else { &first };
    LANGUAGES.iter().position(|l| l.code == code)
}

/// The display language of Windows.
fn of_windows() -> usize {
    let mut name = [0u16; 85];
    unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, Some(&mut name), 0) };
    of_locale(&crate::win::from_wide(&name)).unwrap_or(ENGLISH)
}

/// Follows the configuration: the code of a language, or anything else for that of Windows.
pub fn set(code: &str) {
    NOW.store(LANGUAGES.iter().position(|l| l.code == code).unwrap_or_else(of_windows), Ordering::Relaxed);
}

/// The place of the language in use among [`LANGUAGES`].
pub fn number() -> usize {
    if NOW.load(Ordering::Relaxed) == UNKNOWN {
        // Loading the configuration sets the language.
        crate::config::Config::load();
        let _ = NOW.compare_exchange(UNKNOWN, ENGLISH, Ordering::Relaxed, Ordering::Relaxed);
    }
    NOW.load(Ordering::Relaxed)
}

pub fn current() -> &'static Language {
    &LANGUAGES[number()]
}

/// How to write dates: as in the user's region, unless it speaks another language than Velora.
pub fn locale() -> windows::core::HSTRING {
    let mut name = [0u16; 85];
    unsafe { GetUserDefaultLocaleName(&mut name) };
    let region = crate::win::from_wide(&name);
    if of_locale(&region) == Some(number()) { region.into() } else { current().region.into() }
}

/// The language and its country, such as `pt-BR`.
pub fn tag() -> &'static str {
    current().region
}

/// The language as others know it, without the country: `es`, `zh`.
pub fn known_as() -> &'static str {
    current().region.split('-').next().unwrap_or("en")
}

/// What goes before the decimals of a number, and between its thousands.
pub fn marks() -> (char, char) {
    current().marks
}

/// The texts of a language, by both of the originals: some English words are several ones in Spanish.
type Texts = HashMap<u64, &'static str>;

fn key(en: &str, es: &str) -> u64 {
    let step = |hash: u64, byte: u8| (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3);
    en.bytes().chain([0]).chain(es.bytes()).fold(0xcbf2_9ce4_8422_2325, step)
}

/// Tabs and line breaks are written as in the sources.
fn plain(text: &str) -> String {
    text.replace("\\n", "\n").replace("\\t", "\t")
}

fn read(text: &str) -> Texts {
    let line = |line: &str| {
        let mut parts = line.split('\t');
        let (en, es, own) = (parts.next()?, parts.next()?, parts.next().filter(|own| !own.is_empty())?);
        // For as long as the program, like those in the sources.
        Some((key(&plain(en), &plain(es)), &*plain(own).leak()))
    };
    // A note has no tabs. A text may begin like one: it is Markdown.
    text.lines().filter_map(line).collect()
}

fn file(code: &str) -> Option<String> {
    let name = format!("velora-{code}-language.txt");
    let beside = std::env::current_exe().ok()?.with_file_name(&name);
    let text = std::fs::read_to_string(beside).ok();
    #[cfg(debug_assertions)]
    let text = text.or_else(|| std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("languages").join(name)).ok());
    text
}

fn texts(number: usize) -> &'static Texts {
    static ALL: [OnceLock<Texts>; LANGUAGES.len()] = [const { OnceLock::new() }; LANGUAGES.len()];
    ALL[number].get_or_init(|| {
        let code = LANGUAGES[number].code;
        let own = || OWN.get().and_then(|own| own.iter().find(|(of, _)| *of == code)).map(|(_, text)| read(text));
        file(code).map(|text| read(&text)).or_else(own).unwrap_or_else(|| {
            crate::log!("language: there is no file for {code}");
            Texts::new()
        })
    })
}

/// The texts of a program that may run where the files are not: those of each language, with its code.
pub fn bring(own: &'static [(&'static str, &'static str)]) {
    let _ = OWN.set(own);
}

static OWN: OnceLock<&'static [(&'static str, &'static str)]> = OnceLock::new();

/// For what is not written in the sources, such as the name of a theme. `None` when it is not known.
pub fn find(en: &str, es: &str) -> Option<&'static str> {
    texts(number()).get(&key(en, es)).copied()
}

pub fn tr(en: &'static str, es: &'static str) -> &'static str {
    match number() {
        ENGLISH => en,
        SPANISH => es,
        _ => find(en, es).unwrap_or_else(|| {
            #[cfg(debug_assertions)]
            note(en, es);
            en
        }),
    }
}

/// For words that other languages do not have for both things: the files have `what` it is after the English, as in
/// `Home [key]`.
pub fn tr_as(what: &str, en: &'static str, es: &'static str) -> &'static str {
    match number() {
        ENGLISH => en,
        SPANISH => es,
        _ => find(&format!("{en} [{what}]"), es).unwrap_or(en),
    }
}

/// Keeps what is still said in English in other languages, for whoever adds texts.
#[cfg(debug_assertions)]
fn note(en: &str, es: &str) {
    use std::io::Write;
    static KNOWN: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap();
    if !known.contains(&key(en, es)) {
        known.push(key(en, es));
        let file = std::fs::OpenOptions::new().create(true).append(true).open(crate::log::data_dir().join("untranslated.txt"));
        let _ = file.and_then(|mut f| writeln!(f, "{}\t{}", en.replace('\n', "\\n"), es.replace('\n', "\\n")));
    }
}

/// Puts each value where it goes in a text: `{}` stands for the next one, and `{1}` for the first. Each language has them
/// in its own order.
pub fn fill(text: &str, values: &[&str]) -> String {
    let (mut out, mut rest, mut next) = (String::new(), text, 0);
    while let Some(at) = rest.find('{') {
        let Some(end) = rest[at..].find('}').map(|end| at + end) else { break };
        let which = match &rest[at + 1..end] {
            "" => {
                next += 1;
                Some(next - 1)
            }
            number => number.parse::<usize>().ok().and_then(|n| n.checked_sub(1)),
        };
        out.push_str(&rest[..at]);
        match which.and_then(|i| values.get(i)) {
            Some(value) => out.push_str(value),
            None => out.push_str(&rest[at..=end]),
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

/// The words for an amount. Some languages have others for a few: they are in the same text, before a bar.
pub fn plural(n: u64, one: (&'static str, &'static str), many: (&'static str, &'static str)) -> &'static str {
    of_amount(LANGUAGES[number()].code, n, tr(one.0, one.1), tr(many.0, many.1))
}

fn of_amount(code: &str, n: u64, one: &'static str, many: &'static str) -> &'static str {
    let (few, many) = many.split_once('|').unwrap_or((many, many));
    match (code, n % 10, n % 100) {
        ("ru", 1, tens) if tens != 11 => one,
        ("ru", 2..=4, tens) if !(12..=14).contains(&tens) => few,
        ("ru", ..) => many,
        // Nothing is one of nothing, in French.
        ("fr", ..) if n == 0 => one,
        _ if n == 1 => one,
        _ => many,
    }
}

/// An amount and what it is of, such as `3 days`.
pub fn counted(n: u64, one: (&'static str, &'static str), many: (&'static str, &'static str)) -> String {
    // The languages of the east do not leave a space.
    let gap = if ["ja", "zh", "zh-hant"].contains(&current().code) { "" } else { " " };
    format!("{n}{gap}{}", plural(n, one, many))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_windows_finds_its_language() {
        let code = |name: &str| of_locale(name).map(|i| LANGUAGES[i].code);
        assert_eq!(["es-MX", "en-GB", "pt-PT", "de", "fr-CA", "ja-JP"].map(code), [Some("es"), Some("en"), Some("pt"), Some("de"), Some("fr"), Some("ja")]);
        assert_eq!(["zh-CN", "zh-Hans-SG", "zh-TW", "zh-Hant-HK", "zh-HK"].map(code), [Some("zh"), Some("zh"), Some("zh-hant"), Some("zh-hant"), Some("zh-hant")]);
        assert_eq!([code("sv-SE"), code("")], [None, None]);
    }

    #[test]
    fn values_go_where_each_language_wants() {
        assert_eq!(fill("Close {}", &["Notes"]), "Close Notes");
        assert_eq!(fill("{} of {}", &["1 GB", "2 GB"]), "1 GB of 2 GB");
        assert_eq!(fill("{2}中の{1}", &["1 GB", "2 GB"]), "2 GB中の1 GB");
        // What a value has is not looked at, and what is not for a value stays.
        assert_eq!(fill("“{}” {} {x} {", &["{}", "b"]), "“{}” b {x} {");
        assert_eq!(fill("{} {}", &["a"]), "a {}");
    }

    #[test]
    fn amounts_have_their_words() {
        let ru = |n| of_amount("ru", n, "день", "дня|дней");
        assert_eq!([1, 2, 4, 5, 11, 12, 21, 22, 25, 111].map(ru), ["день", "дня", "дня", "дней", "дней", "дней", "день", "дня", "дней", "дней"]);
        assert_eq!([0, 1, 2].map(|n| of_amount("fr", n, "jour", "jours")), ["jour", "jour", "jours"]);
        assert_eq!([0, 1, 2].map(|n| of_amount("de", n, "Tag", "Tage")), ["Tage", "Tag", "Tage"]);
    }

    #[test]
    fn a_file_is_read_line_by_line() {
        let texts = read("# A note\nSave\tGuardar\tSpeichern\r\n# Hi\t# Hola\t# Hallo\nView\tVer\tAnzeigen\nView\tVista\tAnsicht\na\\nb\ta\\nb\tx\\ny\nOpen\tAbrir\t\nbroken\n");
        let get = |en: &str, es: &str| texts.get(&key(en, es)).copied();
        assert_eq!((get("Save", "Guardar"), get("View", "Ver"), get("View", "Vista")), (Some("Speichern"), Some("Anzeigen"), Some("Ansicht")));
        assert_eq!((get("a\nb", "a\nb"), get("Open", "Abrir"), texts.len()), (Some("x\ny"), None, 5));
    }

    fn folder() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("languages")
    }

    /// The text between quotes right at the beginning, as it is written, and what comes after it.
    fn quoted(source: &str) -> Option<(String, &str)> {
        let rest = source.trim_start().strip_prefix('"')?;
        let mut end = 0;
        while !rest[end..].starts_with('"') {
            end += if rest[end..].starts_with('\\') { 2 } else { rest[end..].chars().next()?.len_utf8() };
        }
        Some((rest[..end].replace("\\\"", "\""), &rest[end + 1..]))
    }

    #[test]
    fn every_language_has_every_text() {
        let mut said = Vec::new();
        for component in std::fs::read_dir(folder().join("../..")).unwrap().flatten() {
            let mut folders = vec![component.path().join("src")];
            while let Some(folder) = folders.pop() {
                for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                    if entry.path().is_dir() {
                        folders.push(entry.path());
                    } else if entry.path().extension().is_some_and(|e| e == "rs") && component.file_name().to_string_lossy().starts_with("velora-") {
                        let source = std::fs::read_to_string(entry.path()).unwrap();
                        // Those of the tests are only for them.
                        let source = source.split("mod tests {").next().unwrap();
                        for after in source.split(" tr(").skip(1).chain(source.split("(tr(").skip(1)) {
                            let Some((en, rest)) = quoted(after) else { continue };
                            let Some((es, _)) = rest.trim_start().strip_prefix(',').and_then(quoted) else { continue };
                            // Those that go on in the next line are checked when they are used.
                            if !en.contains("\\\n") && !es.contains("\\\n") && !en.contains("\\u") {
                                said.push((plain(&en), plain(&es)));
                            }
                        }
                    }
                }
            }
        }
        assert!(said.len() > 1000, "{}", said.len());
        for language in &LANGUAGES[2..] {
            let text = std::fs::read_to_string(folder().join(format!("velora-{}-language.txt", language.code))).unwrap();
            let own = read(&text);
            let missing: Vec<_> = said.iter().filter(|(en, es)| en != es && !own.contains_key(&key(en, es))).map(|(en, _)| en).collect();
            // A name that is the same everywhere does not have to be there.
            assert!(missing.is_empty(), "{}: {missing:?}", language.code);
            for line in text.lines().filter(|l| l.contains('\t')) {
                let parts: Vec<_> = line.split('\t').collect();
                let [en, _, own] = parts[..] else { panic!("{}: {line}", language.code) };
                // The two forms of some amounts have the values twice.
                let holes = |text: &str| text.split('{').skip(1).filter(|p| p.starts_with('}') || p.as_bytes().get(1) == Some(&b'}')).count();
                assert!(own.split('|').all(|own| holes(own) == holes(en)), "{}: {line}", language.code);
            }
        }
    }
}
