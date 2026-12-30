//! Everything that can be asked for, with its name, its symbol and its keys. The menus, the buttons and the keyboard all
//! ask for the same things.

use crate::marks::Form;
use crate::view::Mode;
use velora_core::i18n::tr;
use velora_core::shortcuts;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// What the pointer does on the pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Selects text, and areas where there is none.
    #[default]
    Text,
    Area,
    Redact,
    Pen,
    Shape(Form),
    Words,
    Note,
    /// Marks the text that is selected, over and over.
    Marker(Form),
    /// One of the signatures that are kept.
    Sign(usize),
    /// Makes what is of a colour see-through.
    Alpha,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Hidden,
    Thumbs,
    Outline,
    Notes,
    Bookmarks,
    Found,
    /// All the pages where the page was.
    Sheet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Open,
    Save,
    SaveAs,
    Export,
    Print,
    Reveal,
    CopyFile,
    OpenWith,
    Trash,
    Close,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
    Find,
    FindNext,
    FindPrevious,
    InsertFile,
    InsertBlank,
    Extract,
    ZoomIn,
    ZoomOut,
    Actual,
    Fit,
    Width,
    ZoomArea,
    Pages(Mode),
    Side(Side),
    ToggleSide,
    FullScreen,
    Slideshow,
    Loupe,
    Next,
    Previous,
    First,
    Last,
    GoTo,
    Back,
    Forward,
    Bookmark,
    NextFile,
    PreviousFile,
    RotateLeft,
    RotateRight,
    FlipAcross,
    FlipDown,
    Crop,
    Size,
    Colours,
    Inspector,
    Markup,
    Use(Tool),
    OnText(Form),
    Settings,
}

const CTRL: u8 = 1;
const SHIFT: u8 = 2;
const ALT: u8 = 4;

type Key = (u8, VIRTUAL_KEY, &'static str);

/// The keys at first: those of the user get here as these. The first of each is the one that is shown.
const KEYS: &[(Order, Key)] = &[
    (Order::Open, (CTRL, VK_O, "Ctrl+O")),
    (Order::Save, (CTRL, VK_S, "Ctrl+S")),
    (Order::SaveAs, (CTRL | SHIFT, VK_S, "Ctrl+Shift+S")),
    (Order::Export, (CTRL | SHIFT, VK_E, "Ctrl+Shift+E")),
    (Order::Print, (CTRL, VK_P, "Ctrl+P")),
    (Order::Close, (CTRL, VK_W, "Ctrl+W")),
    (Order::Undo, (CTRL, VK_Z, "Ctrl+Z")),
    (Order::Redo, (CTRL | SHIFT, VK_Z, "Ctrl+Shift+Z")),
    (Order::Redo, (CTRL, VK_Y, "Ctrl+Y")),
    (Order::Cut, (CTRL, VK_X, "Ctrl+X")),
    (Order::Copy, (CTRL, VK_C, "Ctrl+C")),
    (Order::Paste, (CTRL, VK_V, "Ctrl+V")),
    (Order::Delete, (0, VK_DELETE, "Del")),
    (Order::Delete, (0, VK_BACK, "Back")),
    (Order::SelectAll, (CTRL, VK_A, "Ctrl+A")),
    (Order::Find, (CTRL, VK_F, "Ctrl+F")),
    (Order::FindNext, (CTRL, VK_G, "Ctrl+G")),
    (Order::FindNext, (0, VK_F3, "F3")),
    (Order::FindPrevious, (CTRL | SHIFT, VK_G, "Ctrl+Shift+G")),
    (Order::FindPrevious, (SHIFT, VK_F3, "Shift+F3")),
    (Order::ZoomIn, (CTRL, VK_OEM_PLUS, "Ctrl++")),
    (Order::ZoomIn, (CTRL, VK_ADD, "Ctrl++")),
    (Order::ZoomOut, (CTRL, VK_OEM_MINUS, "Ctrl+-")),
    (Order::ZoomOut, (CTRL, VK_SUBTRACT, "Ctrl+-")),
    (Order::Actual, (CTRL, VK_0, "Ctrl+0")),
    (Order::Fit, (CTRL, VK_9, "Ctrl+9")),
    (Order::Width, (CTRL, VK_8, "Ctrl+8")),
    (Order::Pages(Mode::Continuous), (CTRL, VK_1, "Ctrl+1")),
    (Order::Pages(Mode::Single), (CTRL, VK_2, "Ctrl+2")),
    (Order::Pages(Mode::Double), (CTRL, VK_3, "Ctrl+3")),
    (Order::Side(Side::Hidden), (CTRL | ALT, VK_1, "Ctrl+Alt+1")),
    (Order::Side(Side::Thumbs), (CTRL | ALT, VK_2, "Ctrl+Alt+2")),
    (Order::Side(Side::Outline), (CTRL | ALT, VK_3, "Ctrl+Alt+3")),
    (Order::Side(Side::Notes), (CTRL | ALT, VK_4, "Ctrl+Alt+4")),
    (Order::Side(Side::Bookmarks), (CTRL | ALT, VK_5, "Ctrl+Alt+5")),
    (Order::Side(Side::Sheet), (CTRL | ALT, VK_6, "Ctrl+Alt+6")),
    (Order::FullScreen, (0, VK_F11, "F11")),
    (Order::Slideshow, (CTRL | SHIFT, VK_F, "Ctrl+Shift+F")),
    (Order::Loupe, (0, VK_OEM_3, "`")),
    (Order::Next, (ALT, VK_DOWN, "Alt+↓")),
    (Order::Previous, (ALT, VK_UP, "Alt+↑")),
    (Order::First, (CTRL, VK_HOME, "Ctrl+Home")),
    (Order::Last, (CTRL, VK_END, "Ctrl+End")),
    (Order::GoTo, (CTRL | ALT, VK_G, "Ctrl+Alt+G")),
    (Order::Back, (CTRL, VK_OEM_4, "Ctrl+[")),
    (Order::Back, (ALT, VK_LEFT, "Alt+←")),
    (Order::Forward, (CTRL, VK_OEM_6, "Ctrl+]")),
    (Order::Forward, (ALT, VK_RIGHT, "Alt+→")),
    (Order::Bookmark, (CTRL, VK_D, "Ctrl+D")),
    (Order::NextFile, (ALT, VK_NEXT, "Alt+PgDn")),
    (Order::PreviousFile, (ALT, VK_PRIOR, "Alt+PgUp")),
    (Order::RotateLeft, (CTRL, VK_L, "Ctrl+L")),
    (Order::RotateRight, (CTRL, VK_R, "Ctrl+R")),
    (Order::Crop, (CTRL, VK_K, "Ctrl+K")),
    (Order::Inspector, (CTRL, VK_I, "Ctrl+I")),
    (Order::Markup, (CTRL | SHIFT, VK_A, "Ctrl+Shift+A")),
    (Order::OnText(Form::Highlight), (CTRL | SHIFT, VK_H, "Ctrl+Shift+H")),
    (Order::OnText(Form::Underline), (CTRL | SHIFT, VK_U, "Ctrl+Shift+U")),
    (Order::OnText(Form::Strike), (CTRL | SHIFT, VK_X, "Ctrl+Shift+X")),
    (Order::Use(Tool::Words), (CTRL | ALT, VK_T, "Ctrl+Alt+T")),
    (Order::Use(Tool::Note), (CTRL | ALT, VK_N, "Ctrl+Alt+N")),
    (Order::Use(Tool::Alpha), (CTRL | SHIFT, VK_K, "Ctrl+Shift+K")),
];

/// What some keys ask for.
pub fn pressed(key: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool) -> Option<Order> {
    let with = (ctrl as u8 * CTRL) | (shift as u8 * SHIFT) | (alt as u8 * ALT);
    // On most keyboards the plus is written with the shift key.
    let zoom = key == VK_OEM_PLUS && with == CTRL | SHIFT;
    KEYS.iter().find(|(_, k)| k.1 == key && (k.0 == with || zoom && k.0 == CTRL)).map(|(o, _)| *o)
}

impl Order {
    /// The keys of the user for this, as they are shown.
    pub fn keys(self) -> String {
        KEYS.iter().find(|(o, _)| *o == self).map_or_else(String::new, |(_, k)| shortcuts::now("preview", k.2))
    }

    pub fn glyph(self) -> char {
        match self {
            Self::Open => '\u{E8E5}',
            Self::Save => '\u{E74E}',
            Self::SaveAs => '\u{E792}',
            Self::Export => '\u{EDE1}',
            Self::Print => '\u{E749}',
            Self::Reveal => '\u{E8B7}',
            Self::CopyFile | Self::Copy => '\u{E8C8}',
            Self::OpenWith => '\u{E7AC}',
            Self::Trash | Self::Delete => '\u{E74D}',
            Self::Close => '\u{E711}',
            Self::Undo => '\u{E7A7}',
            Self::Redo => '\u{E7A6}',
            Self::Cut => '\u{E8C6}',
            Self::Paste => '\u{E77F}',
            Self::SelectAll => '\u{E8B3}',
            Self::Find | Self::FindNext | Self::FindPrevious => '\u{E721}',
            Self::InsertFile | Self::InsertBlank => '\u{E710}',
            Self::Extract => '\u{E8DE}',
            Self::ZoomIn => '\u{E8A3}',
            Self::ZoomOut => '\u{E71F}',
            Self::Actual => '\u{E8FF}',
            Self::Fit | Self::ZoomArea => '\u{E9A6}',
            Self::Width => '\u{E740}',
            Self::Pages(_) => '\u{E7C3}',
            Self::Side(_) | Self::ToggleSide => '\u{E8A0}',
            Self::FullScreen => '\u{E740}',
            Self::Slideshow => '\u{E786}',
            Self::Loupe => '\u{E71E}',
            Self::Next => '\u{E74B}',
            Self::Previous => '\u{E74A}',
            Self::First => '\u{E892}',
            Self::Last => '\u{E893}',
            Self::GoTo => '\u{E8AD}',
            Self::Back | Self::PreviousFile => '\u{E72B}',
            Self::Forward | Self::NextFile => '\u{E72A}',
            Self::Bookmark => '\u{E8A4}',
            Self::RotateLeft | Self::RotateRight => '\u{E7AD}',
            Self::FlipAcross | Self::FlipDown => '\u{E8AB}',
            Self::Crop => '\u{E7A8}',
            Self::Size => '\u{E744}',
            Self::Colours => '\u{E9E9}',
            Self::Inspector => '\u{E946}',
            Self::Markup => '\u{E70F}',
            Self::Settings => '\u{E713}',
            Self::OnText(Form::Underline) => '\u{E8DC}',
            Self::OnText(Form::Strike) => '\u{EDE0}',
            Self::OnText(_) => '\u{E7E6}',
            Self::Use(tool) => match tool {
                Tool::Text => '\u{E8B3}',
                Tool::Area => '\u{EF20}',
                Tool::Redact => '\u{E7B3}',
                Tool::Pen => '\u{EC87}',
                Tool::Words => '\u{E8D2}',
                Tool::Note => '\u{E70B}',
                Tool::Marker(_) => '\u{E7E6}',
                Tool::Sign(_) => '\u{E929}',
                Tool::Alpha => '\u{E75C}',
                Tool::Shape(_) => '\u{E8B9}',
            },
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Open => tr("Open…", "Abrir…"),
            Self::Save => tr("Save", "Guardar"),
            Self::SaveAs => tr("Save as…", "Guardar como…"),
            Self::Export => tr("Export…", "Exportar…"),
            Self::Print => tr("Print…", "Imprimir…"),
            Self::Reveal => tr("Show in Files", "Mostrar en Files"),
            Self::CopyFile => tr("Copy the file", "Copiar el archivo"),
            Self::OpenWith => tr("Open with", "Abrir con"),
            Self::Trash => tr("Move to the Recycle Bin", "Mover a la papelera"),
            Self::Close => tr("Close", "Cerrar"),
            Self::Undo => tr("Undo", "Deshacer"),
            Self::Redo => tr("Redo", "Rehacer"),
            Self::Cut => tr("Cut", "Cortar"),
            Self::Copy => tr("Copy", "Copiar"),
            Self::Paste => tr("Paste", "Pegar"),
            Self::Delete => tr("Delete", "Eliminar"),
            Self::SelectAll => tr("Select all", "Seleccionar todo"),
            Self::Find => tr("Find", "Buscar"),
            Self::FindNext => tr("Find next", "Buscar siguiente"),
            Self::FindPrevious => tr("Find previous", "Buscar anterior"),
            Self::InsertFile => tr("Insert pages from a file…", "Insertar páginas de un archivo…"),
            Self::InsertBlank => tr("Insert a blank page", "Insertar una página en blanco"),
            Self::Extract => tr("Save these pages in another PDF…", "Guardar estas páginas en otro PDF…"),
            Self::ZoomIn => tr("Zoom in", "Acercar"),
            Self::ZoomOut => tr("Zoom out", "Alejar"),
            Self::Actual => tr("Actual size", "Tamaño real"),
            Self::Fit => tr("Fit in the window", "Ajustar a la ventana"),
            Self::Width => tr("Fit the width", "Ajustar al ancho"),
            Self::ZoomArea => tr("Zoom to the selection", "Ampliar la selección"),
            Self::Pages(Mode::Continuous) => tr("Continuous", "Desplazamiento continuo"),
            Self::Pages(Mode::Single) => tr("Single page", "Una página"),
            Self::Pages(Mode::Double) => tr("Two pages", "Dos páginas"),
            Self::Side(Side::Hidden) => tr("Hide the side bar", "Ocultar la barra lateral"),
            Self::Side(Side::Thumbs) => tr("Pages", "Páginas"),
            Self::Side(Side::Outline) => tr("Table of contents", "Índice"),
            Self::Side(Side::Notes) => tr("Highlights and notes", "Resaltados y notas"),
            Self::Side(Side::Bookmarks) => tr("Bookmarks", "Marcadores"),
            Self::Side(Side::Found) => tr("What was found", "Lo encontrado"),
            Self::Side(Side::Sheet) => tr("Contact sheet", "Hoja de contactos"),
            Self::ToggleSide => tr("Side bar", "Barra lateral"),
            Self::FullScreen => tr("Full screen", "Pantalla completa"),
            Self::Slideshow => tr("Slideshow", "Presentación"),
            Self::Loupe => tr("Magnifier", "Lupa"),
            Self::Next => tr("Next page", "Página siguiente"),
            Self::Previous => tr("Previous page", "Página anterior"),
            Self::First => tr("First page", "Primera página"),
            Self::Last => tr("Last page", "Última página"),
            Self::GoTo => tr("Go to page…", "Ir a la página…"),
            Self::Back => tr("Back", "Atrás"),
            Self::Forward => tr("Forward", "Adelante"),
            Self::Bookmark => tr("Bookmark this page", "Poner un marcador"),
            Self::NextFile => tr("Next picture", "Imagen siguiente"),
            Self::PreviousFile => tr("Previous picture", "Imagen anterior"),
            Self::RotateLeft => tr("Rotate left", "Girar a la izquierda"),
            Self::RotateRight => tr("Rotate right", "Girar a la derecha"),
            Self::FlipAcross => tr("Flip horizontally", "Voltear en horizontal"),
            Self::FlipDown => tr("Flip vertically", "Voltear en vertical"),
            Self::Crop => tr("Crop", "Recortar"),
            Self::Size => tr("Adjust size…", "Ajustar tamaño…"),
            Self::Colours => tr("Adjust colour", "Ajustar color"),
            Self::Inspector => tr("Inspector", "Información"),
            Self::Markup => tr("Markup tools", "Herramientas de marcación"),
            Self::Settings => tr("Preview settings", "Ajustes de Preview"),
            Self::OnText(form) => match form {
                Form::Underline => tr("Underline the text", "Subrayar el texto"),
                Form::Strike => tr("Strike the text through", "Tachar el texto"),
                _ => tr("Highlight the text", "Resaltar el texto"),
            },
            Self::Use(tool) => match tool {
                Tool::Text => tr("Select text", "Seleccionar texto"),
                Tool::Area => tr("Select an area", "Seleccionar una zona"),
                Tool::Redact => tr("Redact: hide for good", "Censurar: ocultar para siempre"),
                Tool::Pen => tr("Sketch", "Dibujar"),
                Tool::Words => tr("Text", "Texto"),
                Tool::Note => tr("Note", "Nota"),
                Tool::Marker(_) => tr("Highlighter", "Resaltador"),
                Tool::Sign(_) => tr("Sign", "Firmar"),
                Tool::Alpha => tr("Make a colour see-through", "Hacer transparente un color"),
                Tool::Shape(form) => form.name(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_keys_ask_for_two_things() {
        for (i, (a, k)) in KEYS.iter().enumerate() {
            for (b, l) in &KEYS[i + 1..] {
                assert!((k.0, k.1) != (l.0, l.1), "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn keys_ask_for_what_is_shown() {
        assert_eq!(pressed(VK_S, true, false, false), Some(Order::Save));
        assert_eq!(pressed(VK_S, true, true, false), Some(Order::SaveAs));
        assert_eq!(pressed(VK_OEM_PLUS, true, true, false), Some(Order::ZoomIn));
        assert_eq!(pressed(VK_S, false, false, false), None);
        assert!(Order::Redo.keys().ends_with("+Z") && Order::Reveal.keys().is_empty());
    }

    #[test]
    fn all_of_them_can_be_changed() {
        for (order, key) in KEYS {
            assert!(shortcuts::is_known("preview", key.2), "{order:?}: {}", key.2);
        }
    }
}
