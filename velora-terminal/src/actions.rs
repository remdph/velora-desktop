//! Everything the terminal can do, with its shortcut, and the box to look it up.

use crate::keys::Mods;
use crate::shell;
use velora_core::field::Field;
use velora_core::i18n::tr;
use velora_core::theme::schema::{self, Kind, localized};
use velora_core::schemes;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Palette,
    NewTab,
    NewTabWith(&'static str),
    NewWindow,
    CloseTab,
    NextTab,
    PreviousTab,
    SplitRight,
    SplitDown,
    ClosePane,
    NextPane,
    Copy,
    Paste,
    SelectAll,
    Find,
    Clear,
    Bigger,
    Smaller,
    NormalSize,
    PreviousCommand,
    NextCommand,
    CopyOutput,
    OpenFolder,
    MoreOpaque,
    LessOpaque,
    FullScreen,
    Settings,
    Scheme(&'static str),
}

/// The action of a key, if it has one. The rest goes to the shell.
pub fn shortcut(key: VIRTUAL_KEY, mods: Mods) -> Option<Action> {
    let Mods { ctrl, shift, alt } = mods;
    Some(match (ctrl, shift, alt, key) {
        (true, true, false, VK_P) => Action::Palette,
        (true, true, false, VK_T) => Action::NewTab,
        (true, true, false, VK_N) => Action::NewWindow,
        (true, true, false, VK_W) => Action::ClosePane,
        (true, false, false, VK_TAB) => Action::NextTab,
        (true, true, false, VK_TAB) => Action::PreviousTab,
        (true, true, false, VK_D) => Action::SplitRight,
        (true, true, false, VK_E) => Action::SplitDown,
        (true, true, false, VK_O) => Action::NextPane,
        (true, true, false, VK_C) | (true, false, false, VK_INSERT) => Action::Copy,
        (true, _, false, VK_V) | (false, true, false, VK_INSERT) => Action::Paste,
        (true, true, false, VK_A) => Action::SelectAll,
        (true, true, false, VK_F) => Action::Find,
        (true, true, false, VK_K) => Action::Clear,
        (true, _, false, VK_OEM_PLUS | VK_ADD) => Action::Bigger,
        (true, _, false, VK_OEM_MINUS | VK_SUBTRACT) => Action::Smaller,
        (true, false, false, VK_0 | VK_NUMPAD0) => Action::NormalSize,
        (true, false, false, VK_UP) => Action::PreviousCommand,
        (true, false, false, VK_DOWN) => Action::NextCommand,
        (true, false, false, VK_OEM_COMMA) => Action::Settings,
        (false, false, false, VK_F11) => Action::FullScreen,
        _ => return None,
    })
}

pub struct Entry {
    pub action: Action,
    pub glyph: char,
    pub label: String,
    pub keys: &'static str,
}

fn entries() -> Vec<Entry> {
    let mut all = Vec::new();
    let mut add = |action, glyph, label: &str, keys| all.push(Entry { action, glyph, label: label.to_owned(), keys });
    add(Action::NewTab, '\u{E710}', tr("New tab", "Pestaña nueva"), "Ctrl+Shift+T");
    for (id, name) in shell::installed() {
        add(Action::NewTabWith(id), '\u{E756}', &format!("{} {name}", tr("New tab with", "Pestaña nueva con")), "");
    }
    add(Action::SplitRight, '\u{F57E}', tr("Split to the right", "Dividir a la derecha"), "Ctrl+Shift+D");
    add(Action::SplitDown, '\u{F583}', tr("Split downwards", "Dividir hacia abajo"), "Ctrl+Shift+E");
    add(Action::NextPane, '\u{E8AB}', tr("Go to the next pane", "Ir al panel siguiente"), "Ctrl+Shift+O");
    add(Action::ClosePane, '\u{E711}', tr("Close this pane", "Cerrar este panel"), "Ctrl+Shift+W");
    add(Action::CloseTab, '\u{E711}', tr("Close the tab", "Cerrar la pestaña"), "");
    add(Action::Find, '\u{E721}', tr("Find", "Buscar"), "Ctrl+Shift+F");
    add(Action::Clear, '\u{E894}', tr("Clear", "Limpiar"), "Ctrl+Shift+K");
    add(Action::Copy, '\u{E8C8}', tr("Copy", "Copiar"), "Ctrl+Shift+C");
    add(Action::Paste, '\u{E77F}', tr("Paste", "Pegar"), "Ctrl+Shift+V");
    add(Action::SelectAll, '\u{E8B3}', tr("Select all", "Seleccionar todo"), "Ctrl+Shift+A");
    add(Action::CopyOutput, '\u{E8C8}', tr("Copy what the last command wrote", "Copiar lo que escribió el último comando"), "");
    add(Action::PreviousCommand, '\u{E70E}', tr("Go to the previous command", "Ir al comando anterior"), "Ctrl+↑");
    add(Action::NextCommand, '\u{E70D}', tr("Go to the next command", "Ir al comando siguiente"), "Ctrl+↓");
    add(Action::OpenFolder, '\u{E8B7}', tr("Open this folder in Files", "Abrir esta carpeta en Files"), "");
    add(Action::Bigger, '\u{E8A3}', tr("Bigger text", "Texto más grande"), "Ctrl++");
    add(Action::Smaller, '\u{E71F}', tr("Smaller text", "Texto más pequeño"), "Ctrl+-");
    add(Action::NormalSize, '\u{E8E9}', tr("Normal text size", "Tamaño normal del texto"), "Ctrl+0");
    add(Action::LessOpaque, '\u{E7B3}', tr("More transparent", "Más transparente"), "");
    add(Action::MoreOpaque, '\u{E7B3}', tr("More opaque", "Más opaco"), "");
    add(Action::FullScreen, '\u{E740}', tr("Full screen", "Pantalla completa"), "F11");
    add(Action::NewWindow, '\u{E78B}', tr("New window", "Ventana nueva"), "Ctrl+Shift+N");
    add(Action::Settings, '\u{E713}', tr("Terminal settings", "Configuración de la terminal"), "Ctrl+,");
    let named = match schema::find(schema::CONFIG, "terminal.scheme").map(|i| i.kind) {
        Some(Kind::Choice(options)) => options,
        _ => &[],
    };
    for (id, name) in named {
        let id = schemes::all().find(|s| s == id).unwrap_or("theme");
        add(Action::Scheme(id), '\u{E790}', &format!("{}: {}", tr("Colours", "Colores"), localized(*name)), "");
    }
    all
}

/// The box with every action.
pub struct Palette {
    pub field: Field,
    all: Vec<Entry>,
    /// Those that match, as positions in the whole list.
    shown: Vec<usize>,
    pub selected: usize,
    pub first: usize,
}

/// Rows seen at once.
pub const ROWS: usize = 9;

impl Palette {
    pub fn new() -> Self {
        let mut palette = Self { field: Field::default(), all: entries(), shown: Vec::new(), selected: 0, first: 0 };
        palette.filter();
        palette
    }

    pub fn filter(&mut self) {
        let wanted = plain(self.field.text());
        let words: Vec<&str> = wanted.split_whitespace().collect();
        self.shown = (0..self.all.len()).filter(|i| {
            let label = plain(&self.all[*i].label);
            words.iter().all(|w| label.contains(w))
        }).collect();
        (self.selected, self.first) = (0, 0);
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn get(&self, index: usize) -> Option<&Entry> {
        self.shown.get(index).map(|i| &self.all[*i])
    }

    pub fn step(&mut self, by: isize) {
        let count = self.shown.len() as isize;
        if count > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(count) as usize;
            self.first = self.first.clamp((self.selected + 1).saturating_sub(ROWS), self.selected);
        }
    }

    pub fn scroll(&mut self, by: isize) {
        self.first = (self.first as isize + by).clamp(0, self.shown.len().saturating_sub(ROWS) as isize) as usize;
    }
}

/// Without capitals or accents, so that "mas" finds "Más".
fn plain(text: &str) -> String {
    let base = |c: char| match c {
        'á' | 'à' => 'a',
        'é' | 'è' => 'e',
        'í' => 'i',
        'ó' => 'o',
        'ú' | 'ü' => 'u',
        'ñ' => 'n',
        c => c,
    };
    text.to_lowercase().chars().map(base).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_keeps_its_keys() {
        let ctrl = Mods { ctrl: true, ..Default::default() };
        for key in [VK_C, VK_D, VK_Z, VK_A, VK_E, VK_K, VK_R, VK_L, VK_W, VK_T, VK_LEFT] {
            assert_eq!(shortcut(key, ctrl), None, "{key:?}");
        }
        assert_eq!(shortcut(VK_UP, Mods::default()), None);
        assert_eq!(shortcut(VK_T, Mods { shift: true, ..ctrl }), Some(Action::NewTab));
        // AltGr is Ctrl and Alt together, and writes.
        assert_eq!(shortcut(VK_V, Mods { alt: true, ..ctrl }), None);
    }

    #[test]
    fn everything_can_be_looked_up() {
        let mut palette = Palette::new();
        let all = palette.len();
        palette.field.insert("dracula");
        palette.filter();
        assert_eq!(palette.get(0).map(|e| e.action), Some(Action::Scheme("dracula")));
        palette.field.clear();
        palette.filter();
        palette.step(-1);
        assert_eq!((palette.len(), palette.selected, palette.first), (all, all - 1, all - ROWS));
        assert_eq!(plain("Más Tamaño"), "mas tamano");
    }
}
