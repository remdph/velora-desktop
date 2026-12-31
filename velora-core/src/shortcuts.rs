//! The keys that do something in Velora, which the user can change.
//!
//! Each one is an option called `shortcuts.<group>_<what>`, and its value is how it is written: `Ctrl+Shift+T`, two or more
//! with ` | ` between them, or nothing. The list is in the schema, and what they are at first, in the default configuration.
//!
//! Those that work everywhere are registered by the program they belong to, with [`chords`]. Inside an application nothing
//! else has to know about this: the message loop changes the keys of the user for those the application was written with.

use crate::config::{self, Config};
use crate::i18n::tr;
use crate::log;
use crate::theme::schema::{self, Item, Section};
use crate::win::class_name;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{LazyLock, OnceLock, RwLock};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_KEYDOWN, WM_SYSKEYDOWN};

pub const CTRL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;
pub const WIN: u8 = 8;

/// Stands for the key above Tab, which has another code in each layout.
pub const ABOVE_TAB: u16 = 0x100;

/// The start of the path of every one.
pub const PREFIX: &str = "shortcuts.";
/// What goes between two for the same thing.
const OR: &str = " | ";

/// A key with those that are held.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Chord {
    pub mods: u8,
    pub key: u16,
}

/// The name of each key in the file, and other ways to write it.
const NAMES: &[(u16, &[&str])] = &[
    (VK_LEFT.0, &["Left", "←"]),
    (VK_RIGHT.0, &["Right", "→"]),
    (VK_UP.0, &["Up", "↑"]),
    (VK_DOWN.0, &["Down", "↓"]),
    (VK_RETURN.0, &["Enter", "↵"]),
    (VK_BACK.0, &["Backspace", "Back", "⌫"]),
    (VK_DELETE.0, &["Delete", "Del"]),
    (VK_INSERT.0, &["Insert"]),
    (VK_HOME.0, &["Home"]),
    (VK_END.0, &["End"]),
    (VK_PRIOR.0, &["PageUp", "PgUp"]),
    (VK_NEXT.0, &["PageDown", "PgDn"]),
    (VK_TAB.0, &["Tab"]),
    (VK_SPACE.0, &["Space"]),
    (VK_ESCAPE.0, &["Escape", "Esc"]),
    (VK_SNAPSHOT.0, &["PrintScreen"]),
    (VK_PAUSE.0, &["Pause"]),
    (VK_SCROLL.0, &["ScrollLock"]),
    (VK_APPS.0, &["Menu"]),
    (VK_ADD.0, &["NumPlus"]),
    (VK_SUBTRACT.0, &["NumMinus"]),
    (VK_MULTIPLY.0, &["NumMultiply"]),
    (VK_DIVIDE.0, &["NumDivide"]),
    (VK_DECIMAL.0, &["NumDecimal"]),
    (VK_OEM_PLUS.0, &["Plus", "+"]),
    (VK_OEM_MINUS.0, &["Minus", "-"]),
    (VK_OEM_COMMA.0, &["Comma", ","]),
    (VK_OEM_PERIOD.0, &["Period", "."]),
    // Where a keyboard of the United States has them.
    (VK_OEM_1.0, &["Semicolon", ";"]),
    (VK_OEM_2.0, &["Slash", "/"]),
    (VK_OEM_3.0, &["Grave", "`"]),
    (VK_OEM_4.0, &["LeftBracket", "["]),
    (VK_OEM_5.0, &["Backslash", "\\"]),
    (VK_OEM_6.0, &["RightBracket", "]"]),
    (VK_OEM_7.0, &["Quote", "'"]),
    (VK_OEM_8.0, &["Oem8"]),
    (VK_OEM_102.0, &["Less", "<"]),
    (ABOVE_TAB, &["AboveTab"]),
];

impl Chord {
    pub const fn new(mods: u8, key: VIRTUAL_KEY) -> Self {
        Self { mods, key: key.0 }
    }

    /// Reads one, in the way of Windows or in that of macOS.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        // The plus sign is also what goes between two.
        let (before, last) = match text.strip_suffix("++") {
            Some(before) => (before, "+"),
            None => text.rsplit_once('+').filter(|(_, last)| !last.is_empty()).unwrap_or(("", text)),
        };
        let mut mods = 0;
        for word in before.split('+').filter(|w| !w.is_empty()) {
            mods |= match word.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => CTRL,
                "shift" => SHIFT,
                "alt" | "option" => ALT,
                "win" | "cmd" => WIN,
                _ => return None,
            };
        }
        Some(Self { mods, key: key_named(last)? })
    }

    /// How it goes in the file. `mac`: with the names of that keyboard.
    pub fn written(self, mac: bool) -> String {
        let mut text = String::new();
        self.held(mac).iter().for_each(|m| text += &format!("{m}+"));
        text + &name_of(self.key)
    }

    fn held(self, mac: bool) -> Vec<&'static str> {
        let all = if mac {
            [(CTRL, "Control"), (WIN, "Cmd"), (ALT, "Option"), (SHIFT, "Shift")]
        } else {
            [(WIN, "Win"), (CTRL, "Ctrl"), (ALT, "Alt"), (SHIFT, "Shift")]
        };
        all.into_iter().filter(|(bit, _)| self.mods & bit != 0).map(|(_, name)| name).collect()
    }

    /// How it is shown to the user.
    pub fn shown(self, mac: bool) -> String {
        format!("{}{}", shown_mods(self.mods, mac), shown_key(self.key))
    }

    /// Whether the key writes something on its own, or with Shift.
    pub fn is_text(self) -> bool {
        let writes = matches!(self.key, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2 | ABOVE_TAB);
        writes && self.mods & (CTRL | ALT | WIN) == 0
    }
}

/// Those that are held, with a plus after each.
pub fn shown_mods(mods: u8, mac: bool) -> String {
    let held = Chord { mods, key: 0 }.held(mac);
    held.iter().map(|m| format!("{}+", if *m == "Shift" { tr("Shift", "Mayús") } else { m })).collect()
}

fn key_named(text: &str) -> Option<u16> {
    let mut letters = text.chars();
    if let (Some(c), None) = (letters.next(), letters.next())
        && c.is_ascii_alphanumeric()
    {
        return Some(c.to_ascii_uppercase() as u16);
    }
    if let Some((key, _)) = NAMES.iter().find(|(_, names)| names.iter().any(|n| n.eq_ignore_ascii_case(text))) {
        return Some(*key);
    }
    let number = |start: &str| text.strip_prefix(start)?.parse::<u16>().ok();
    match (number("F"), number("Num"), number("Key")) {
        (Some(n @ 1..=24), ..) => Some(VK_F1.0 + n - 1),
        (_, Some(n @ 0..=9), _) => Some(VK_NUMPAD0.0 + n),
        (.., Some(n @ 1..=254)) => Some(n),
        _ => None,
    }
}

fn name_of(key: u16) -> String {
    if let Some((_, names)) = NAMES.iter().find(|(k, _)| *k == key) {
        return names[0].into();
    }
    match key {
        0x30..=0x39 | 0x41..=0x5A => (key as u8 as char).to_string(),
        _ if (VK_F1.0..=VK_F24.0).contains(&key) => format!("F{}", key - VK_F1.0 + 1),
        _ if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&key) => format!("Num{}", key - VK_NUMPAD0.0),
        _ => format!("Key{key}"),
    }
}

/// The name of a key in the current language, and what it writes in the current layout.
fn shown_key(key: u16) -> String {
    let key = here(key);
    let words = match VIRTUAL_KEY(key) {
        VK_LEFT => "←",
        VK_RIGHT => "→",
        VK_UP => "↑",
        VK_DOWN => "↓",
        VK_RETURN => tr("Enter", "Intro"),
        VK_SPACE => tr("Space", "Espacio"),
        VK_BACK => tr("Backspace", "Retroceso"),
        VK_DELETE => tr("Del", "Supr"),
        VK_INSERT => "Ins",
        VK_HOME => crate::i18n::tr_as("key", "Home", "Inicio"),
        VK_END => tr("End", "Fin"),
        VK_PRIOR => tr("PgUp", "RePág"),
        VK_NEXT => tr("PgDn", "AvPág"),
        VK_ESCAPE => "Esc",
        VK_SNAPSHOT => tr("PrtSc", "ImprPant"),
        VK_PAUSE => tr("Pause", "Pausa"),
        VK_ADD => "Num +",
        VK_SUBTRACT => "Num -",
        VK_MULTIPLY => "Num *",
        VK_DIVIDE => "Num /",
        VK_DECIMAL => "Num .",
        _ => "",
    };
    if !words.is_empty() {
        return words.into();
    }
    if matches!(key, 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2) {
        const DEAD: u32 = 0x8000_0000;
        let c = unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_CHAR) } & !DEAD;
        if let Some(c) = char::from_u32(c).filter(|c| !c.is_control()) {
            return c.to_uppercase().collect();
        }
    }
    name_of(key)
}

/// The code of a key in the current layout.
pub fn here(key: u16) -> u16 {
    const PLACE: u32 = 0x29;
    if key == ABOVE_TAB { unsafe { MapVirtualKeyW(PLACE, MAPVK_VSC_TO_VK) as u16 } } else { key }
}

/// All those of a value. `None` if some makes no sense.
pub fn read(text: &str) -> Option<Vec<Chord>> {
    text.split(OR.trim()).map(str::trim).filter(|t| !t.is_empty()).map(Chord::parse).collect()
}

pub fn write(chords: &[Chord], mac: bool) -> String {
    chords.iter().map(|c| c.written(mac)).collect::<Vec<_>>().join(OR)
}

/// What the user sees of a value.
pub fn shown(text: &str, mac: bool) -> String {
    let all: Vec<String> = read(text).unwrap_or_default().iter().map(|c| c.shown(mac)).collect();
    all.join(tr("  or  ", "  o  "))
}

// What there is.

static FIRST: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let whole: serde_json::Value = serde_json::from_str(config::DEFAULT).expect("the default configuration is valid");
    serde_json::from_value(whole["shortcuts"].clone()).expect("shortcuts are text")
});
static NOW: RwLock<Option<BTreeMap<String, String>>> = RwLock::new(None);
static RULES: RwLock<Rules> = RwLock::new(Rules { changed: Vec::new(), kept: Vec::new() });
/// The group of the application that this program is.
static SERVED: OnceLock<&'static str> = OnceLock::new();

pub fn sections() -> &'static [Section] {
    schema::CONFIG_SHORTCUTS
}

pub fn items() -> impl Iterator<Item = &'static Item> {
    sections().iter().flat_map(|s| s.items)
}

/// `terminal`, from `shortcuts.terminal_new_tab`.
pub fn group(path: &str) -> &str {
    let name = path.strip_prefix(PREFIX).unwrap_or(path);
    name.split_once('_').map_or(name, |(group, _)| group)
}

/// Whether those of a group work whatever is in front.
pub fn is_everywhere(group: &str) -> bool {
    matches!(group, "general" | "windows" | "desktops" | "capture")
}

/// Whether they are of the layer that brings the shortcuts of macOS.
pub fn is_mac(group: &str) -> bool {
    group == "mac"
}

/// Takes those of a configuration that was just read.
pub fn keep(all: &BTreeMap<String, String>) {
    if NOW.read().unwrap().as_ref() == Some(all) {
        return;
    }
    *NOW.write().unwrap() = Some(all.clone());
    if let Some(group) = SERVED.get() {
        *RULES.write().unwrap() = Rules::of(group);
    }
}

/// Says which application this program is. From then on its keys are those of the user.
pub fn serve(group: &'static str) {
    let _ = SERVED.set(group);
    keep(&Config::load().shortcuts);
    *RULES.write().unwrap() = Rules::of(group);
}

/// Reads them again if the user changed them.
pub fn follow() {
    if SERVED.get().is_some() {
        Config::load();
    }
}

fn first(name: &str) -> Vec<Chord> {
    FIRST.get(name).and_then(|t| read(t)).unwrap_or_default()
}

/// The keys of something, by its name without `shortcuts.`.
pub fn chords(name: &str) -> Vec<Chord> {
    let now = NOW.read().unwrap();
    match now.as_ref().and_then(|all| all.get(name)) {
        Some(text) => read(text).unwrap_or_default(),
        None => first(name),
    }
}

/// How they are shown, or nothing if it has none. Only the first one, which is enough in a menu.
pub fn hint(name: &str) -> String {
    chords(name).first().map_or_else(String::new, |c| c.shown(is_mac(group(name))))
}

/// What is shown now for what has these keys at first in a group: menus are written with those of the beginning.
pub fn now(group_name: &str, at_first: &str) -> String {
    let Some(wanted) = Chord::parse(at_first) else { return at_first.into() };
    let mine = FIRST.keys().find(|name| group(name) == group_name && first(name).contains(&wanted));
    match mine {
        // The same one if it is still good, and not another for the same thing.
        Some(name) if chords(name).contains(&wanted) => wanted.shown(false),
        Some(name) => hint(name),
        None => wanted.shown(false),
    }
}

/// The same after the text of a menu, which goes in another column.
pub fn label(group_name: &str, text: &str, at_first: &str) -> String {
    let keys = now(group_name, at_first);
    if keys.is_empty() { text.into() } else { format!("{text}\t{keys}") }
}

/// Whether something in a group has these keys at first.
pub fn is_known(group_name: &str, at_first: &str) -> bool {
    Chord::parse(at_first).is_some_and(|c| FIRST.keys().any(|name| group(name) == group_name && first(name).contains(&c)))
}

/// What a key that was pressed asks for in a group, by its name.
pub fn pressed(group_name: &str, chord: Chord) -> Option<&'static str> {
    let mine = |name: &&String| group(name) == group_name && chords(name).iter().any(|c| c.mods == chord.mods && here(c.key) == chord.key);
    FIRST.keys().find(mine).map(String::as_str)
}

// Inside an application.

struct Rule {
    first: Vec<Chord>,
    now: Vec<Chord>,
}

/// What changes for one application.
struct Rules {
    changed: Vec<Rule>,
    /// The keys of what the user left as it was.
    kept: Vec<Chord>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Meaning {
    Itself,
    /// What had this key has another one now.
    Nothing,
    Other(Chord),
}

impl Rules {
    fn of(group_name: &str) -> Self {
        let mut rules = Self { changed: Vec::new(), kept: Vec::new() };
        for name in FIRST.keys().filter(|n| group(n) == group_name) {
            let (first, now) = (first(name), chords(name));
            if first == now { rules.kept.extend(first) } else { rules.changed.push(Rule { first, now }) }
        }
        rules
    }

    fn meaning(&self, chord: Chord) -> Meaning {
        let has = |list: &[Chord]| list.iter().any(|c| c.mods == chord.mods && here(c.key) == chord.key);
        if let Some(rule) = self.changed.iter().find(|r| has(&r.now)) {
            return match rule.first.first() {
                Some(first) if !has(&rule.first) => Meaning::Other(*first),
                _ => Meaning::Itself,
            };
        }
        if self.changed.iter().any(|r| has(&r.first)) && !has(&self.kept) { Meaning::Nothing } else { Meaning::Itself }
    }
}

thread_local! {
    /// What is held as far as the application is concerned, while it answers to a key of the user.
    static HELD: Cell<Option<u8>> = const { Cell::new(None) };
}

/// Whether a key is held for the application. `None` if it is as the keyboard says.
pub fn is_held(vk: u16) -> Option<bool> {
    let bit = match VIRTUAL_KEY(vk) {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => CTRL,
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => SHIFT,
        VK_MENU | VK_LMENU | VK_RMENU => ALT,
        _ => return None,
    };
    HELD.get().map(|mods| mods & bit != 0)
}

/// Those that are held now.
pub fn held_now() -> u8 {
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) } < 0;
    let all = [(CTRL, down(VK_CONTROL)), (SHIFT, down(VK_SHIFT)), (ALT, down(VK_MENU)), (WIN, down(VK_LWIN) || down(VK_RWIN))];
    all.into_iter().filter(|(_, on)| *on).fold(0, |mods, (bit, _)| mods | bit)
}

/// How to deliver a message.
pub struct Delivery {
    /// Whether what the key writes, if anything, goes too.
    pub writes: bool,
    /// What the window gets, if anything.
    pub message: Option<MSG>,
}

/// Changes the keys of the user for those that the application knows. For the message loop.
pub fn deliver(msg: &MSG) -> Delivery {
    /// Where Windows itself, or something that has no options, takes the keys.
    const APART: [&str; 2] = ["Edit", "Velora.Pin"];
    HELD.set(None);
    let as_it_is = Delivery { writes: true, message: Some(*msg) };
    if !matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) || SERVED.get().is_none() {
        return as_it_is;
    }
    let pressed = Chord { mods: held_now(), key: msg.wParam.0 as u16 };
    let meaning = {
        let rules = RULES.read().unwrap();
        if rules.changed.is_empty() {
            return as_it_is;
        }
        rules.meaning(pressed)
    };
    // A letter that is not a shortcut any more, or that has become one, is still what it is where something is being written.
    let writes = pressed.is_text();
    match meaning {
        Meaning::Itself => as_it_is,
        _ if APART.contains(&class_name(msg.hwnd).as_str()) => as_it_is,
        Meaning::Nothing => Delivery { writes, message: None },
        Meaning::Other(chord) => {
            HELD.set(Some(chord.mods));
            let mut msg = *msg;
            msg.wParam.0 = here(chord.key) as usize;
            // As Windows does: with Alt alone it is a key of the system.
            msg.message = if chord.mods & (ALT | CTRL) == ALT { WM_SYSKEYDOWN } else { WM_KEYDOWN };
            Delivery { writes, message: Some(msg) }
        }
    }
}

/// After the window has answered.
pub fn delivered() {
    HELD.set(None);
}

// Changing them.

/// Why some keys cannot be those of `path`.
pub fn refusal(path: &str, chord: Chord) -> Option<&'static str> {
    let group = group(path);
    let word = |key: VIRTUAL_KEY| chord.key == key.0;
    if chord.mods == WIN && chord.key == b'L' as u16 && !is_mac(group) || chord.mods == CTRL | ALT && word(VK_DELETE) {
        return Some(tr("Windows keeps those keys for itself.", "Windows se reserva esas teclas."));
    }
    let alone = chord.mods & (CTRL | ALT | WIN) == 0;
    let special = (VK_F1.0..=VK_F24.0).contains(&chord.key) || word(VK_SNAPSHOT) || word(VK_PAUSE) || word(VK_SCROLL);
    if is_mac(group) {
        return alone.then(|| tr("Hold Cmd, Control or Option too.", "Mantén también Cmd, Control u Option."));
    }
    if is_everywhere(group) {
        if path == "shortcuts.general_switch" && alone {
            return Some(tr("It needs Alt, Ctrl or Windows, to hold it while choosing.", "Necesita Alt, Ctrl o Windows, para mantenerla mientras eliges."));
        }
        let missing = tr("It works everywhere, so it needs Ctrl, Alt or Windows.", "Funciona en todas partes, así que necesita Ctrl, Alt o Windows.");
        return (alone && !special).then_some(missing);
    }
    if chord.mods & WIN != 0 {
        return Some(tr("Those with the Windows key are only for what works everywhere.", "Las de la tecla Windows son solo para lo que funciona en todas partes."));
    }
    // Where nothing is written, a letter is enough.
    let writes = !matches!(group, "editor" | "camera");
    (writes && chord.is_text()).then(|| tr("That key is for writing. Hold Ctrl or Alt too.", "Esa tecla es para escribir. Mantén también Ctrl o Alt."))
}

/// Who has some keys already, where they would get in the way of `path`. `value`: that of another one, by its path.
pub fn owner(path: &str, chord: Chord, value: impl Fn(&str) -> Option<String>) -> Option<&'static Item> {
    let mine = group(path);
    items().find(|item| {
        let other = group(item.path);
        let meet = other == mine || is_everywhere(mine) && is_everywhere(other) || !is_mac(mine) && !is_mac(other) && is_everywhere(mine) != is_everywhere(other);
        item.path != path
            && meet
            && value(item.path).and_then(|t| read(&t)).is_some_and(|all| all.iter().any(|c| c.mods == chord.mods && here(c.key) == here(chord.key)))
    })
}

/// Whether something can be left without keys. The way back from Explorer has to be there always.
pub fn can_be_empty(path: &str) -> bool {
    path != "shortcuts.general_explorer"
}

/// Whether some of those that work everywhere, other than `but`, has these keys.
pub fn is_taken(chord: Chord, but: &str) -> bool {
    let name = |i: &Item| i.path.strip_prefix(PREFIX).unwrap_or_default();
    items().filter(|i| is_everywhere(group(i.path)) && name(i) != but).any(|i| chords(name(i)).contains(&chord))
}

/// A text that says how to come back from Explorer, with the keys there are now.
pub fn way_back(text: &str) -> String {
    let now = hint("general_explorer");
    text.replace("Ctrl+Alt+Shift+V", &now).replace("Ctrl+Alt+Mayús+V", &now)
}

/// What is held, as Windows wants it.
pub fn modifiers(mods: u8) -> HOT_KEY_MODIFIERS {
    let all = [(CTRL, MOD_CONTROL), (SHIFT, MOD_SHIFT), (ALT, MOD_ALT), (WIN, MOD_WIN)];
    all.into_iter().filter(|(bit, _)| mods & bit != 0).fold(HOT_KEY_MODIFIERS(0), |sum, (_, one)| sum | one)
}

/// Registers some keys for a window, or for a thread without one, under a number. Tells in the log if they are taken.
pub fn register(hwnd: Option<windows::Win32::Foundation::HWND>, id: i32, chord: Chord, repeats: bool) -> bool {
    let mods = modifiers(chord.mods) | if repeats { HOT_KEY_MODIFIERS(0) } else { MOD_NOREPEAT };
    unsafe { RegisterHotKey(hwnd, id, mods, here(chord.key) as u32) }.inspect_err(|e| log!("{}: {e}", chord.written(false))).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    #[test]
    fn they_are_read_and_written() {
        assert_eq!(chord("Ctrl+Shift+T"), Chord { mods: CTRL | SHIFT, key: b'T' as u16 });
        assert_eq!(chord("Cmd+Option+Escape"), Chord { mods: WIN | ALT, key: VK_ESCAPE.0 });
        // As they are written in menus.
        for (menu, file) in [("Ctrl++", "Ctrl+Plus"), ("Ctrl+-", "Ctrl+Minus"), ("Alt+↓", "Alt+Down"), ("Del", "Delete"), ("`", "Grave"), ("Ctrl+[", "Ctrl+LeftBracket")] {
            assert_eq!(chord(menu).written(false), file);
        }
        for text in ["F11", "Win+Ctrl+Alt+Left", "Num5", "Ctrl+NumPlus", "Alt+AboveTab", "Key255"] {
            if text == "Key255" { assert_eq!(Chord::parse(text), None) } else { assert_eq!(chord(text).written(false), text) }
        }
        assert_eq!(chord("Shift+Control+Cmd+3").written(true), "Control+Cmd+Shift+3");
        assert_eq!((Chord::parse("Ctrl+"), Chord::parse("Hyper+A"), Chord::parse("F25")), (None, None, None));
        assert_eq!(read("Ctrl+C | Ctrl+Insert").unwrap().len(), 2);
        assert_eq!((read(""), read("Ctrl+C | nothing")), (Some(vec![]), None));
    }

    #[test]
    fn each_one_has_its_first_keys() {
        let named: Vec<&str> = items().map(|i| i.path.strip_prefix(PREFIX).expect(i.path)).collect();
        for name in &named {
            let text = FIRST.get(*name).unwrap_or_else(|| panic!("{name} is not in the default configuration"));
            let all = read(text).unwrap_or_else(|| panic!("{name}: {text}"));
            assert_eq!(&write(&all, is_mac(group(name))), text, "{name} is written in another way");
        }
        assert_eq!(FIRST.len(), named.len());
    }

    /// Two that are for different moments of an application can share a key.
    #[test]
    fn at_first_no_two_have_the_same_keys() {
        const SHARED: [(&str, &str); 1] = [("calculator_gradians", "calculator_hexadecimal")];
        let all: Vec<(&String, Chord)> = FIRST.keys().flat_map(|n| first(n).into_iter().map(move |c| (n, c))).collect();
        for (i, (a, keys)) in all.iter().enumerate() {
            for (b, _) in all[i + 1..].iter().filter(|(b, other)| other == keys && (group(a) == group(b) || is_everywhere(group(a)) && is_everywhere(group(b)))) {
                assert!(SHARED.contains(&(a.as_str(), b.as_str())), "{a} and {b} have {}", keys.written(false));
            }
        }
    }

    #[test]
    fn an_application_sees_the_keys_it_knows() {
        let rules = Rules {
            changed: vec![
                Rule { first: vec![chord("Ctrl+T")], now: vec![chord("Ctrl+Shift+N"), chord("F6")] },
                Rule { first: vec![chord("Ctrl+W")], now: vec![] },
                Rule { first: vec![chord("Ctrl+C"), chord("Ctrl+Insert")], now: vec![chord("Ctrl+Insert"), chord("Ctrl+W")] },
            ],
            kept: vec![chord("Ctrl+F")],
        };
        assert_eq!(rules.meaning(chord("F6")), Meaning::Other(chord("Ctrl+T")));
        assert_eq!(rules.meaning(chord("Ctrl+Shift+N")), Meaning::Other(chord("Ctrl+T")));
        assert_eq!(rules.meaning(chord("Ctrl+T")), Meaning::Nothing);
        // One that was of something else, and has been given away.
        assert_eq!(rules.meaning(chord("Ctrl+W")), Meaning::Other(chord("Ctrl+C")));
        assert_eq!(rules.meaning(chord("Ctrl+Insert")), Meaning::Itself);
        assert_eq!(rules.meaning(chord("Ctrl+F")), Meaning::Itself);
        assert_eq!(rules.meaning(chord("A")), Meaning::Itself);
    }

    #[test]
    fn some_keys_are_not_for_everything() {
        let no = |path: &str, keys: &str| refusal(path, chord(keys)).is_some();
        assert!(no("shortcuts.general_terminal", "T") && no("shortcuts.general_terminal", "Shift+T"));
        assert!(!no("shortcuts.general_terminal", "F9") && !no("shortcuts.general_terminal", "Win+T"));
        assert!(no("shortcuts.files_new_tab", "T") && no("shortcuts.files_new_tab", "Win+T") && !no("shortcuts.files_new_tab", "F6"));
        assert!(!no("shortcuts.editor_arrow", "F"));
        assert!(no("shortcuts.mac_search", "Shift+F3") && !no("shortcuts.mac_search", "Cmd+L"));
        assert!(no("shortcuts.general_switch", "F2") && no("shortcuts.general_run", "Win+L"));
    }

    #[test]
    fn it_knows_who_has_them() {
        let value = |path: &str| FIRST.get(path.strip_prefix(PREFIX)?).cloned();
        let has = |path: &str, keys: &str| owner(path, chord(keys), value).map(|i| i.path);
        assert_eq!(has("shortcuts.files_refresh", "Ctrl+T"), Some("shortcuts.files_new_tab"));
        assert_eq!(has("shortcuts.files_refresh", "Win+E"), Some("shortcuts.general_files"));
        // Those of two applications do not get in the way of each other.
        assert_eq!(has("shortcuts.files_refresh", "Ctrl+Shift+K"), None);
        assert_eq!(has("shortcuts.files_new_tab", "Ctrl+T"), None);
        assert_eq!(has("shortcuts.mac_search", "Cmd+Q"), Some("shortcuts.mac_quit"));
    }
}
