//! What each key sends to the console.
//!
//! Text goes as it is. The rest goes the way Windows' own terminal does it, saying the key and its modifiers,
//! so that programs can tell Shift+Enter from Enter. The console translates it for those that expect Linux.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub fn now() -> Self {
        let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) } < 0;
        Self { ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), alt: down(VK_MENU) }
    }

    pub fn none(self) -> bool {
        self == Self::default()
    }
}

/// The key as a console event, pressed and released.
fn event(key: VIRTUAL_KEY, character: u32, mods: Mods) -> String {
    let scan = unsafe { MapVirtualKeyW(key.0 as u32, MAPVK_VK_TO_VSC) };
    let far = matches!(
        key,
        VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_INSERT | VK_DELETE
    );
    let state = 0x10 * mods.shift as u32 + 0x08 * mods.ctrl as u32 + 0x02 * mods.alt as u32 + 0x100 * far as u32;
    let key = key.0;
    format!("\x1b[{key};{scan};{character};1;{state};1_\x1b[{key};{scan};{character};0;{state};1_")
}

/// What to send for a key that does not write text, if it is one.
pub fn special(key: VIRTUAL_KEY, mods: Mods) -> Option<String> {
    Some(match key {
        VK_RETURN if mods.none() => "\r".into(),
        VK_BACK if mods.none() => "\x7f".into(),
        VK_TAB if mods.none() => "\t".into(),
        VK_RETURN => event(key, if mods.ctrl { 10 } else { 13 }, mods),
        VK_BACK => event(key, if mods.ctrl { 0x7F } else { 8 }, mods),
        VK_TAB => event(key, 9, mods),
        VK_ESCAPE => event(key, 27, mods),
        VK_SPACE if mods.ctrl => event(key, 32, mods),
        VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_INSERT | VK_DELETE => event(key, 0, mods),
        _ if (VK_F1.0..=VK_F12.0).contains(&key.0) => event(key, 0, mods),
        _ => return None,
    })
}

/// What a mouse button, or the wheel, sends to a program that asked for it. The cell counts from 0.
pub fn mouse(button: u8, pressed: bool, (column, line): (usize, usize), mods: Mods) -> String {
    let code = button as u32 + 4 * mods.shift as u32 + 8 * mods.alt as u32 + 16 * mods.ctrl as u32;
    format!("\x1b[<{code};{};{}{}", column + 1, line + 1, if pressed { 'M' } else { 'm' })
}

/// A file as a program in that shell can read it: with quotes when it needs them, and where Linux has it.
pub fn path(file: &str, shell: &str) -> String {
    let drive = file.as_bytes().first().filter(|c| c.is_ascii_alphabetic() && file[1..].starts_with(":\\"));
    let file = match drive {
        Some(drive) if shell == "wsl" => format!("/mnt/{}{}", (*drive as char).to_ascii_lowercase(), file[2..].replace('\\', "/")),
        _ => file.to_owned(),
    };
    // Shells of Linux take each backslash away.
    let quoted = file.contains([' ', '(', '&', '$', '\'']) || shell == "bash" && file.contains('\\');
    let inside = if shell == "wsl" || shell == "bash" { file.replace('\'', r"'\''") } else { file.replace('\'', "''") };
    if quoted { format!("'{inside}'") } else { file }
}

/// Text ready to be pasted: lines end the way keys do, and nothing in it can pass for a key.
pub fn paste(text: &str, bracketed: bool) -> String {
    let clean: String = text.replace("\r\n", "\r").replace('\n', "\r").chars().filter(|c| !c.is_control() || matches!(c, '\r' | '\t')).collect();
    if bracketed { format!("\x1b[200~{clean}\x1b[201~") } else { clean }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_keys_are_plain_and_the_rest_say_their_modifiers() {
        let none = Mods::default();
        assert_eq!(special(VK_RETURN, none).unwrap(), "\r");
        assert_eq!(special(VK_BACK, none).unwrap(), "\x7f");
        assert!(special(VK_RETURN, Mods { shift: true, ..none }).unwrap().starts_with("\x1b[13;28;13;1;16;1_"));
        assert!(special(VK_LEFT, Mods { ctrl: true, ..none }).unwrap().contains(";0;1;264;1_"));
        assert_eq!(special(VK_A, none), None);
    }

    #[test]
    fn files_are_written_as_each_shell_reads_them() {
        assert_eq!(path(r"C:\a\b.png", "auto"), r"C:\a\b.png");
        assert_eq!(path(r"C:\my photos\it's.png", "powershell"), r"'C:\my photos\it''s.png'");
        assert_eq!(path(r"C:\my photos\b.png", "wsl"), "'/mnt/c/my photos/b.png'");
        assert_eq!(path(r"D:\b.png", "wsl"), "/mnt/d/b.png");
        assert_eq!(path(r"C:\a\b.png", "bash"), r"'C:\a\b.png'");
        assert_eq!(path(r"\\nas\b.png", "wsl"), r"\\nas\b.png");
    }

    #[test]
    fn pasted_text_cannot_hide_keys() {
        assert_eq!(paste("a\r\nb\nc\x1b[31m\x03", false), "a\rb\rc[31m");
        assert_eq!(paste("a", true), "\x1b[200~a\x1b[201~");
    }

    #[test]
    fn the_mouse_counts_from_one() {
        assert_eq!(mouse(0, true, (4, 2), Mods::default()), "\x1b[<0;5;3M");
        assert_eq!(mouse(64, true, (0, 0), Mods { ctrl: true, ..Default::default() }), "\x1b[<80;1;1M");
    }
}
