//! Simple settings. Each one is about something that people think of as one thing, such as how large the Dock is, and
//! changes as many options of [`schema`] as it takes. They keep nothing of their own: what they show is worked out from
//! those options, so that both ways of changing them can be used at any time.

use super::color::{Paint, parse_paint};
use super::schema::{self, Kind, Scope, Text};
use crate::config;
use crate::i18n::tr;
use serde_json::{Value, json};

/// Options that change together, and how much: with 1, twice the size is twice the value; with 0.5, about 1.4 times.
type Parts = &'static [(&'static str, f64)];

#[derive(Clone, Copy, Debug)]
pub enum Fixed {
    Number(f64),
    Word(&'static str),
    On(bool),
}

/// Each choice and what it means.
type Looks = &'static [(Text, &'static [(Scope, &'static str, Fixed)])];

#[derive(Clone, Copy, Debug)]
pub enum Way {
    /// From `least` to `most` times what the theme has, which is in the middle. The first part tells how much it is now.
    Size { scope: Scope, parts: &'static [Parts], least: f64, most: f64 },
    /// How clear some materials are, each one by the beginning of its options. In the middle, as the theme has them.
    Clear { materials: &'static [&'static str], windows: bool },
    /// How much some colours are seen over what is behind them.
    Strength(&'static [&'static str]),
    /// What is left between the icons, from the room of each one and its size.
    Room { around: &'static str, inside: &'static str },
    /// How clear the terminal is.
    Terminal,
    Looks(Looks),
    /// The same colour for all. An empty one is that of the theme.
    Tint { paths: &'static [&'static str], colors: &'static [(Text, &'static str)] },
    Font(&'static [&'static str]),
    /// Light, dark, or as Windows.
    Mode,
    /// An option as it is, because it is simple already.
    Same(Scope, &'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Simple {
    pub id: &'static str,
    pub label: Text,
    /// What it does, when the name is not enough.
    pub detail: Text,
    pub way: Way,
}

#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub title: Text,
    pub items: &'static [Simple],
}

const NOTHING: Text = ("", "");

const fn simple(id: &'static str, label: Text, detail: Text, way: Way) -> Simple {
    Simple { id, label, detail, way }
}
const fn size(id: &'static str, label: Text, detail: Text, parts: &'static [Parts], least: f64, most: f64) -> Simple {
    Simple { id, label, detail, way: Way::Size { scope: Scope::Theme, parts, least, most } }
}
const fn clear(id: &'static str, label: Text, materials: &'static [&'static str]) -> Simple {
    Simple { id, label, detail: NOTHING, way: Way::Clear { materials, windows: false } }
}
const fn looks(id: &'static str, label: Text, detail: Text, looks: Looks) -> Simple {
    Simple { id, label, detail, way: Way::Looks(looks) }
}
const fn same(path: &'static str) -> Simple {
    Simple { id: path, label: NOTHING, detail: NOTHING, way: Way::Same(Scope::Config, path) }
}
const fn same_theme(path: &'static str) -> Simple {
    Simple { id: path, label: NOTHING, detail: NOTHING, way: Way::Same(Scope::Theme, path) }
}

const C: Scope = Scope::Config;
const T: Scope = Scope::Theme;
use Fixed::{Number as N, On, Word};

const BAR: Parts = &[
    ("bar.height", 1.0),
    ("bar.padding", 1.0),
    ("bar.font_size", 0.8),
    ("bar.button_padding", 1.0),
    ("bar.button_inset", 1.0),
    ("bar.logo.size", 1.0),
    ("bar.icons.tray_size", 1.0),
    ("bar.icons.tray_spacing", 1.0),
    ("bar.icons.status_size", 1.0),
    ("bar.icons.status_spacing", 1.0),
];
const MENUS: Parts = &[("menu.row_height", 1.0), ("menu.font_size", 0.8), ("menu.icon_size", 1.0), ("menu.min_width", 0.6), ("menu.padding", 1.0)];
const DOCK: Parts = &[
    ("dock.icon_size", 1.0),
    ("dock.height", 1.0),
    ("dock.button_width", 1.0),
    ("dock.button_inset", 1.0),
    ("dock.padding", 1.0),
    ("dock.separator", 1.0),
];
const STACKS: Parts = &[("stack.icon_size", 1.0), ("stack.cell_width", 0.9), ("stack.font_size", 0.5)];
const ICONS: Parts = &[("desktop.icon_size", 1.0), ("desktop.spacing_x", 0.6), ("desktop.spacing_y", 0.5), ("desktop.font_size", 0.4)];
const APART: Parts = &[("desktop.spacing_x", 1.0), ("desktop.spacing_y", 0.6), ("desktop.margin", 1.0)];
const SWITCHER: Parts = &[("switcher.icon_size", 1.0), ("switcher.spacing", 1.0), ("switcher.padding", 1.0), ("switcher.font_size", 0.6), ("switcher.window_height", 1.0)];
const WINDOWS: Parts = &[
    ("files.row_height", 1.0),
    ("files.row_icon", 1.0),
    ("files.icon_spacing", 1.0),
    ("files.tile_width", 0.8),
    ("files.tile_height", 1.0),
    ("files.tile_icon", 1.0),
    ("window.font_size", 0.8),
    ("window.sidebar_row", 1.0),
    ("window.sidebar_icon", 1.0),
];
const SEARCH: Parts = &[
    ("search.bar_height", 1.0),
    ("search.width", 0.6),
    ("search.font_size", 1.0),
    ("search.row_height", 1.0),
    ("search.icon_size", 1.0),
    ("search.text_size", 0.8),
];
const LAUNCHER: Parts = &[("launcher.icon_size", 1.0), ("launcher.width", 0.7), ("launcher.height", 0.7), ("launcher.cell_width", 0.9), ("launcher.text_size", 0.5)];
const TEXTS: Parts = &[
    ("window.font_size", 1.0),
    ("bar.font_size", 1.0),
    ("menu.font_size", 1.0),
    ("stack.font_size", 1.0),
    ("desktop.font_size", 1.0),
    ("switcher.font_size", 1.0),
    ("search.font_size", 1.0),
    ("search.text_size", 1.0),
    ("launcher.text_size", 1.0),
    ("talk.text_size", 1.0),
];
const CORNERS: Parts = &[("menu.radius", 1.0), ("shape.radius", 1.0), ("dock.radius", 1.0), ("stack.radius", 1.0), ("switcher.radius", 1.0), ("search.radius", 1.0)];
const EVERYTHING: &[Parts] = &[BAR, DOCK, MENUS, STACKS, ICONS, SWITCHER, WINDOWS, SEARCH, LAUNCHER];

const HIGHLIGHTS: &[&str] = &[
    "colors.hover",
    "colors.pressed",
    "colors.selection",
    "colors.selection_hover",
    "menu.highlight",
    "switcher.highlight",
    "search.highlight",
    "desktop.hover",
    "desktop.selected",
    "window.item_hover",
];

const ACCENTS: &[(Text, &str)] = &[
    (("As in Windows", "Como en Windows"), "system"),
    (("Blue", "Azul"), "#2F8CFF"),
    (("Teal", "Turquesa"), "#17B8B0"),
    (("Green", "Verde"), "#3DBB5F"),
    (("Yellow", "Amarillo"), "#E9B62B"),
    (("Orange", "Naranja"), "#F3802F"),
    (("Red", "Rojo"), "#EB4D4B"),
    (("Pink", "Rosa"), "#EE5C9A"),
    (("Purple", "Morado"), "#9B6BFF"),
    (("Grey", "Gris"), "#8A94A3"),
];
const INKS: &[(Text, &str)] = &[(("That of the theme", "El del tema"), ""), (("White", "Blanco"), "#FFFFFF"), (("Black", "Negro"), "#000000"), (("Accent", "Énfasis"), "accent")];

const CORNER: Simple = size("corners", ("Corners", "Esquinas"), ("From square to very round.", "De rectas a muy redondas."), &[CORNERS], 0.0, 3.0);
const ACCENT: Simple = simple("accent", ("Accent colour", "Color de énfasis"), ("What is chosen, on or in use.", "Lo elegido, lo encendido y lo que está en uso."), Way::Tint { paths: &["colors.accent"], colors: ACCENTS });
const FONT: Simple = simple("font", ("Font", "Letra"), NOTHING, Way::Font(&["fonts.text", "fonts.desktop"]));
const TEXT: Simple = size("text", ("Size of the text", "Tamaño del texto"), ("In the whole of Velora.", "En todo Velora."), &[TEXTS], 0.7, 1.6);

pub const THEMES: &[Block] = &[
    Block {
        title: ("Look", "Aspecto"),
        items: &[
            simple("mode", ("Mode", "Modo"), NOTHING, Way::Mode),
            ACCENT,
            simple(
                "clear",
                ("Transparency", "Transparencia"),
                ("Of the bar, the Dock, the menus, the search box and the windows.", "De la barra, el Dock, los menús, el buscador y las ventanas."),
                Way::Clear { materials: &["dock.material", "bar.material", "menu.material", "switcher.material", "search.material"], windows: true },
            ),
            CORNER,
        ],
    },
    Block {
        title: ("Size", "Tamaño"),
        items: &[
            size("everything", ("Size of everything", "Tamaño de todo"), ("The bar, the Dock, icons, menus, search box and windows.", "Barra, Dock, iconos, menús, buscador y ventanas."), EVERYTHING, 0.7, 1.6),
            TEXT,
            FONT,
        ],
    },
];

pub const COLORS: &[Block] = &[
    Block {
        title: ("Colours", "Colores"),
        items: &[
            ACCENT,
            simple(
                "highlights",
                ("What is under the pointer or chosen", "Lo que está bajo el puntero o elegido"),
                ("How much it stands out.", "Cuánto se distingue."),
                Way::Strength(HIGHLIGHTS),
            ),
        ],
    },
    Block {
        title: ("Shape and text", "Forma y texto"),
        items: &[
            CORNER,
            looks("lines", ("Lines and borders", "Líneas y bordes"), NOTHING, &[
                (("None", "Sin líneas"), &[(T, "shape.line", N(0.0))]),
                (("Thin", "Finas"), &[(T, "shape.line", N(1.0))]),
                (("Thick", "Gruesas"), &[(T, "shape.line", N(2.0))]),
            ]),
            TEXT,
            FONT,
        ],
    },
];

pub const STATUS: &[Block] = &[
    Block {
        title: ("The bar", "La barra"),
        items: &[
            size("bar-size", ("Size of the bar", "Tamaño de la barra"), ("Its height, text and icons.", "Su altura, el texto y los iconos."), &[BAR], 0.7, 2.0),
            clear("bar-clear", ("Transparency", "Transparencia"), &["bar.material"]),
            simple("bar-ink", ("Colour of text and icons", "Color del texto y los iconos"), NOTHING, Way::Tint { paths: &["bar.text", "bar.icons.color", "bar.logo.color"], colors: INKS }),
            same_theme("bar.icons.style"),
            looks("bar-shows", ("What it shows", "Qué muestra"), ("Each thing on its own, in the advanced mode.", "Cada cosa por separado, en el modo avanzado."), &[
                (("Minimal", "Lo mínimo"), &[
                    (C, "bar.app_name", On(true)), (C, "bar.tray", On(false)), (C, "bar.input", On(false)), (C, "bar.network", On(true)),
                    (C, "bar.volume", On(true)), (C, "bar.bluetooth", On(false)), (C, "bar.battery", On(true)), (C, "bar.spaces", On(false)),
                ]),
                (("Without other programs", "Sin otros programas"), &[
                    (C, "bar.app_name", On(true)), (C, "bar.tray", On(false)), (C, "bar.input", On(true)), (C, "bar.network", On(true)),
                    (C, "bar.volume", On(true)), (C, "bar.bluetooth", On(true)), (C, "bar.battery", On(true)), (C, "bar.spaces", On(true)),
                ]),
                (("Everything", "Todo"), &[
                    (C, "bar.app_name", On(true)), (C, "bar.tray", On(true)), (C, "bar.input", On(true)), (C, "bar.network", On(true)),
                    (C, "bar.volume", On(true)), (C, "bar.bluetooth", On(true)), (C, "bar.battery", On(true)), (C, "bar.spaces", On(true)),
                ]),
            ]),
            same("bar.all_monitors"),
        ],
    },
    Block { title: ("Clock", "Reloj"), items: &[same("bar.clock_style"), same("bar.clock"), same("bar.seconds"), same("bar.date")] },
    Block {
        title: ("Menus", "Menús"),
        items: &[
            size("menu-size", ("Size of the menus", "Tamaño de los menús"), NOTHING, &[MENUS], 0.7, 1.8),
            clear("menu-clear", ("Transparency of the menus", "Transparencia de los menús"), &["menu.material"]),
        ],
    },
];

pub const DOCKS: &[Block] = &[
    Block {
        title: ("The Dock", "El Dock"),
        items: &[
            size("dock-size", ("Size of the Dock", "Tamaño del Dock"), ("The Dock and everything in it.", "El Dock y todo lo que tiene dentro."), &[DOCK], 0.6, 2.2),
            simple("dock-room", ("Space between the icons", "Espacio entre los iconos"), NOTHING, Way::Room { around: "dock.button_width", inside: "dock.icon_size" }),
            looks("dock-place", ("Shape", "Forma"), NOTHING, &[
                (("Floating", "Flotante"), &[(C, "dock.full_width", On(false))]),
                (("Wide, icons in the centre", "Ancho, iconos al centro"), &[(C, "dock.full_width", On(true)), (C, "dock.align", Word("center"))]),
                (("Wide, icons on the left", "Ancho, iconos a la izquierda"), &[(C, "dock.full_width", On(true)), (C, "dock.align", Word("left"))]),
                (("Wide, icons on the right", "Ancho, iconos a la derecha"), &[(C, "dock.full_width", On(true)), (C, "dock.align", Word("right"))]),
            ]),
            clear("dock-clear", ("Transparency", "Transparencia"), &["dock.material"]),
            size("dock-corners", ("Corners", "Esquinas"), NOTHING, &[&[("dock.radius", 1.0), ("stack.radius", 1.0)]], 0.0, 4.0),
            looks("dock-marks", ("Mark of the open applications", "Marca de las aplicaciones abiertas"), NOTHING, &[
                (("None", "Ninguna"), &[(T, "dock.indicator.height", N(0.0))]),
                (("Small", "Pequeña"), &[(T, "dock.indicator.height", N(2.0)), (T, "dock.indicator.active_width", N(10.0)), (T, "dock.indicator.running_width", N(4.0))]),
                (("Normal", "Normal"), &[(T, "dock.indicator.height", N(3.0)), (T, "dock.indicator.active_width", N(16.0)), (T, "dock.indicator.running_width", N(6.0))]),
                (("Large", "Grande"), &[(T, "dock.indicator.height", N(5.0)), (T, "dock.indicator.active_width", N(26.0)), (T, "dock.indicator.running_width", N(10.0))]),
            ]),
            size("dock-stacks", ("Size of its folders", "Tamaño de sus carpetas"), ("When they open.", "Cuando se abren."), &[STACKS], 0.6, 2.0),
        ],
    },
    Block { title: ("Behaviour", "Comportamiento"), items: &[same("dock.follow_mouse"), same("dock.auto_hide"), same("dock.tooltips"), same("dock.previews"), same("dock.recycle_bin")] },
];

pub const DESKTOPS: &[Block] = &[
    Block { title: ("Wallpaper", "Fondo de pantalla"), items: &[same("desktop.wallpaper"), same("desktop.fit")] },
    Block {
        title: ("Icons", "Iconos"),
        items: &[
            same("desktop.icons"),
            size("desktop-size", ("Size of the icons", "Tamaño de los iconos"), ("With their names.", "Con sus nombres."), &[ICONS], 0.5, 3.0),
            size("desktop-apart", ("Space between them", "Espacio entre ellos"), NOTHING, &[APART], 0.4, 3.0),
            looks("desktop-shadow", ("Shadow of the names", "Sombra de los nombres"), ("To read them over any wallpaper.", "Para leerlos sobre cualquier fondo."), &[
                (("None", "Ninguna"), &[(T, "desktop.shadow", N(0.0))]),
                (("Soft", "Suave"), &[(T, "desktop.shadow", N(50.0))]),
                (("Strong", "Fuerte"), &[(T, "desktop.shadow", N(100.0))]),
            ]),
            same("desktop.side"),
            same("desktop.recycle_bin"),
        ],
    },
    Block {
        title: ("Application switcher (Alt+Tab)", "Selector de aplicaciones (Alt+Tab)"),
        items: &[
            size("switcher-size", ("Size", "Tamaño"), NOTHING, &[SWITCHER], 0.5, 2.0),
            clear("switcher-clear", ("Transparency", "Transparencia"), &["switcher.material"]),
            same("system.alt_tab_all_monitors"),
        ],
    },
];

pub const SPACES: &[Block] = &[
    Block {
        title: ("Arranging windows", "Ordenar ventanas"),
        items: &[
            looks("tiling-help", ("Help to place them", "Ayuda para colocarlas"), NOTHING, &[
                (("None", "Ninguna"), &[(C, "tiling.edges", On(false)), (C, "tiling.layouts", On(false)), (C, "tiling.beside", On(false)), (C, "tiling.keys", On(false))]),
                (("Only at the edges", "Solo en los bordes"), &[(C, "tiling.edges", On(true)), (C, "tiling.layouts", On(false)), (C, "tiling.beside", On(false)), (C, "tiling.keys", On(true))]),
                (("Everything", "Toda"), &[(C, "tiling.edges", On(true)), (C, "tiling.layouts", On(true)), (C, "tiling.beside", On(true)), (C, "tiling.keys", On(true))]),
            ]),
            looks("tiling-gap", ("Space between them", "Espacio entre ellas"), NOTHING, &[
                (("None", "Ninguno"), &[(C, "tiling.gap", N(0.0))]),
                (("Small", "Poco"), &[(C, "tiling.gap", N(8.0))]),
                (("Medium", "Medio"), &[(C, "tiling.gap", N(16.0))]),
                (("Large", "Mucho"), &[(C, "tiling.gap", N(28.0))]),
            ]),
        ],
    },
    Block {
        title: ("Stage mode", "Modo escena"),
        items: &[
            same("stage.on"),
            same("stage.recent"),
            simple(
                "stage.stretch",
                NOTHING,
                ("They come back with the mouse at the left edge.", "Vuelven al llevar el ratón al borde izquierdo."),
                Way::Same(C, "stage.stretch"),
            ),
            same("stage.windows"),
            same("stage.icons"),
            same("stage.click"),
        ],
    },
    Block { title: ("Desktops", "Escritorios"), items: &[same("spaces.animation"), same("spaces.carry"), same("spaces.follow")] },
];

pub const FILES: &[Block] = &[
    Block {
        title: ("Velora windows", "Ventanas de Velora"),
        items: &[
            size("window-size", ("Size of what is in them", "Tamaño de lo que tienen dentro"), ("Text, lists, icons and the side panel.", "Texto, listas, iconos y panel lateral."), &[WINDOWS], 0.75, 1.8),
            same_theme("window.material"),
        ],
    },
    Block { title: ("Files", "Files"), items: &[same("files.default_explorer"), same("files.start"), same("files.hidden")] },
];

pub const SEARCHES: &[Block] = &[
    Block {
        title: ("Search box", "Buscador"),
        items: &[
            size("search-size", ("Size of the search box", "Tamaño del buscador"), NOTHING, &[SEARCH], 0.75, 1.6),
            clear("search-clear", ("Transparency", "Transparencia"), &["search.material"]),
            size("search-corners", ("Corners", "Esquinas"), NOTHING, &[&[("search.radius", 1.0)]], 0.0, 4.0),
            same("search.web"),
        ],
    },
    Block {
        title: ("Applications", "Aplicaciones"),
        items: &[
            size("launcher-size", ("Size of the applications", "Tamaño de las aplicaciones"), ("Their icons, their names and the window.", "Sus iconos, sus nombres y la ventana."), &[LAUNCHER], 0.6, 1.8),
            same("launcher.layout"),
            same("launcher.group"),
        ],
    },
];

pub const TERMINALS: &[Block] = &[
    Block {
        title: ("Look", "Aspecto"),
        items: &[
            same("terminal.scheme"),
            simple("terminal-clear", ("Transparency", "Transparencia"), NOTHING, Way::Terminal),
            simple("terminal-size", ("Size of the text", "Tamaño del texto"), NOTHING, Way::Size { scope: C, parts: &[&[("terminal.font_size", 1.0), ("terminal.padding", 0.5)]], least: 0.65, most: 2.5 }),
            same("terminal.font"),
            same("terminal.cursor"),
        ],
    },
    Block { title: ("Shell", "Intérprete"), items: &[same("terminal.shell"), same("terminal.prompt"), same("terminal.suggestions")] },
];

pub const ALL: &[&[Block]] = &[THEMES, COLORS, STATUS, DOCKS, DESKTOPS, SPACES, FILES, SEARCHES, TERMINALS];

/// An option and its new value. Without one it goes back to that of the theme.
pub type Change = (Scope, String, Option<Value>);

/// What there is now, and how it comes.
#[derive(Clone, Copy)]
pub struct Values<'a> {
    pub config: &'a Value,
    pub config_base: &'a Value,
    pub theme: &'a Value,
    pub theme_base: &'a Value,
}

impl<'a> Values<'a> {
    fn now(&self, scope: Scope, path: &str) -> &'a Value {
        config::at(if scope == Scope::Config { self.config } else { self.theme }, path)
    }

    fn base(&self, scope: Scope, path: &str) -> &'a Value {
        config::at(if scope == Scope::Config { self.config_base } else { self.theme_base }, path)
    }

    fn numbers(&self, scope: Scope, path: &str) -> (f64, f64) {
        (self.now(scope, path).as_f64().unwrap_or_default(), self.base(scope, path).as_f64().unwrap_or_default())
    }
}

fn kind(scope: Scope, path: &str) -> Option<Kind> {
    schema::find(if scope == Scope::Config { schema::CONFIG } else { schema::THEME }, path).map(|i| i.kind)
}

fn alike(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() < 1e-6,
        _ => a == b,
    }
}

/// A number as its option takes it.
fn number(scope: Scope, path: &str, value: f64) -> Option<Value> {
    let Some(Kind::Number { min, max, step, .. }) = kind(scope, path) else { return None };
    Some(json!(((value / step).round() * step).clamp(min, max)))
}

/// From 0 to 1 with 1 in the middle, whatever is at the ends.
fn position(factor: f64, least: f64, most: f64) -> f64 {
    let at = if factor < 1.0 { 0.5 * (factor - least) / (1.0 - least) } else { 0.5 + 0.5 * (factor - 1.0) / (most - 1.0) };
    at.clamp(0.0, 1.0)
}

fn factor(at: f64, least: f64, most: f64) -> f64 {
    let exact = if at < 0.5 { least + (1.0 - least) * at / 0.5 } else { 1.0 + (most - 1.0) * (at - 0.5) / 0.5 };
    // In steps, and with the middle easy to find.
    if (at - 0.5).abs() < 0.03 { 1.0 } else { (exact * 20.0).round() / 20.0 }
}

/// The most a colour is seen, from what the theme has.
fn strongest(base: f64) -> f64 {
    (base * 3.0).min(1.0).max(base + 0.01)
}

const ROOM: (f64, f64) = (0.1, 3.5);

/// Opacity of a colour as it is written, without knowing which one it is.
fn opacity(paint: &Value) -> Option<f64> {
    match parse_paint(paint.as_str()?)? {
        Paint::Fixed(c) => Some(c.a as f64),
        Paint::Accent(a) => Some(a as f64),
        Paint::System => Some(1.0),
    }
}

fn with_opacity(paint: &Value, opacity: f64) -> Option<Value> {
    let a = opacity.clamp(0.0, 1.0) as f32;
    match parse_paint(paint.as_str()?)? {
        Paint::Fixed(c) => Some(json!(c.alpha(a).hex())),
        Paint::Accent(_) if a >= 0.995 => Some(json!("accent")),
        Paint::Accent(_) => Some(json!(format!("accent/{:.0}", a * 100.0))),
        Paint::System => None,
    }
}

impl Fixed {
    fn value(self) -> Value {
        match self {
            Self::Number(n) => json!(n),
            Self::Word(w) => json!(w),
            Self::On(on) => json!(on),
        }
    }
}

impl Simple {
    /// Every option it changes.
    pub fn options(&self) -> Vec<(Scope, String)> {
        let theme = |paths: &[&str]| paths.iter().map(|p| (Scope::Theme, p.to_string())).collect::<Vec<_>>();
        match self.way {
            Way::Size { scope, parts, .. } => parts.iter().flat_map(|p| p.iter()).map(|(p, _)| (scope, p.to_string())).collect(),
            Way::Clear { materials, windows } => {
                let parts = ["kind", "tint_opacity", "luminosity"];
                let mut all: Vec<_> = materials.iter().flat_map(|m| parts.map(|p| (Scope::Theme, format!("{m}.{p}")))).collect();
                if windows {
                    all.push((Scope::Theme, "window.material".into()));
                }
                all
            }
            Way::Strength(paths) | Way::Font(paths) | Way::Tint { paths, .. } => theme(paths),
            Way::Room { around, .. } => theme(&[around]),
            Way::Terminal => ["terminal.material", "terminal.opacity"].map(|p| (Scope::Config, p.to_owned())).to_vec(),
            Way::Looks(looks) => {
                let mut all: Vec<(Scope, String)> = Vec::new();
                for (scope, path, _) in looks.iter().flat_map(|(_, parts)| parts.iter()) {
                    if !all.iter().any(|(s, p)| s == scope && p == path) {
                        all.push((*scope, path.to_string()));
                    }
                }
                all
            }
            Way::Mode => vec![(Scope::Config, "appearance.theme".into())],
            Way::Same(scope, path) => vec![(scope, path.into())],
        }
    }

    /// The option behind it, when it is only one shown as it is.
    pub fn item(&self) -> Option<(Scope, schema::Item)> {
        let Way::Same(scope, path) = self.way else { return None };
        schema::find(if scope == Scope::Config { schema::CONFIG } else { schema::THEME }, path).map(|i| (scope, i))
    }

    pub fn title(&self) -> &'static str {
        schema::localized(self.item().map_or(self.label, |(_, i)| i.label))
    }

    /// Whether anything of it is not as it comes.
    pub fn is_changed(&self, v: &Values) -> bool {
        self.options().iter().any(|(scope, path)| !alike(v.now(*scope, path), v.base(*scope, path)))
    }

    /// Leaves everything as it comes.
    pub fn reset(&self) -> Vec<Change> {
        self.options().into_iter().map(|(scope, path)| (scope, path, None)).collect()
    }

    /// Where the slider is, from 0 to 1, for those that have one.
    pub fn position(&self, v: &Values) -> Option<f64> {
        let ratio = |(now, base): (f64, f64)| if base == 0.0 { 1.0 } else { now / base };
        Some(match self.way {
            Way::Size { scope, parts, least, most } => position(ratio(v.numbers(scope, parts[0][0].0)), least, most),
            Way::Room { around, inside } => {
                let ((a, a0), (i, i0)) = (v.numbers(Scope::Theme, around), v.numbers(Scope::Theme, inside));
                position(ratio(((a - i) / i.max(1.0), (a0 - i0) / i0.max(1.0))), ROOM.0, ROOM.1)
            }
            Way::Strength(paths) => {
                let (now, base) = (v.now(Scope::Theme, paths[0]), v.base(Scope::Theme, paths[0]));
                let (now, base) = (opacity(now)?, opacity(base)?);
                let at = if now <= base { 0.5 * now / base.max(0.001) } else { 0.5 + 0.5 * (now - base) / (strongest(base) - base) };
                at.clamp(0.0, 1.0)
            }
            Way::Clear { materials, .. } => {
                let of = |part: &str| format!("{}.{part}", materials[0]);
                if v.now(Scope::Theme, &of("kind")) == "solid" {
                    return Some(0.0);
                }
                let ((tint, tint0), (even, even0)) = (v.numbers(Scope::Theme, &of("tint_opacity")), v.numbers(Scope::Theme, &of("luminosity")));
                // Each half is read from the number that changes the most in it.
                if even < even0 - 0.5 {
                    (0.5 + 0.5 * (1.0 - even / even0) / LESS_EVEN).clamp(0.5, 1.0)
                } else {
                    (0.5 * (100.0 - tint) / (100.0 - tint0).max(1.0)).clamp(0.02, 0.5)
                }
            }
            Way::Terminal => {
                if v.now(Scope::Config, "terminal.material") == "solid" { 0.0 } else { (1.0 - v.numbers(Scope::Config, "terminal.opacity").0 / 100.0).clamp(0.01, 1.0) }
            }
            _ => return None,
        })
    }

    /// What the options have to be for the slider to be there.
    pub fn slide(&self, at: f64, v: &Values) -> Vec<Change> {
        let mut out: Vec<Change> = Vec::new();
        match self.way {
            Way::Size { scope, parts, least, most } => {
                let factor = factor(at, least, most);
                for (path, weight) in parts.iter().flat_map(|p| p.iter()) {
                    out.push((scope, path.to_string(), number(scope, path, v.numbers(scope, path).1 * factor.powf(*weight))));
                }
            }
            Way::Room { around, inside } => {
                let ((_, a0), (i, i0)) = (v.numbers(Scope::Theme, around), v.numbers(Scope::Theme, inside));
                let between = (a0 - i0) / i0.max(1.0) * i * factor(at, ROOM.0, ROOM.1);
                out.push((Scope::Theme, around.into(), number(Scope::Theme, around, i + between)));
            }
            Way::Strength(paths) => {
                for path in paths {
                    let base = v.base(Scope::Theme, path);
                    let seen = |o: f64| if at < 0.5 { o * at / 0.5 } else { o + (strongest(o) - o) * (at - 0.5) / 0.5 };
                    let middle = (at - 0.5).abs() < 0.03;
                    out.push((Scope::Theme, path.to_string(), opacity(base).filter(|_| !middle).and_then(|o| with_opacity(base, seen(o)))));
                }
            }
            Way::Clear { materials, windows } => {
                let at = if (at - 0.5).abs() < 0.03 { 0.5 } else { at };
                let solid = at < 0.02;
                for material in materials {
                    let mut put = |part: &str, value: Option<Value>| out.push((Scope::Theme, format!("{material}.{part}"), value));
                    let base = |part: &str| v.base(Scope::Theme, &format!("{material}.{part}"));
                    let of = |part: &str| base(part).as_f64().unwrap_or_default();
                    let kind = base("kind").as_str().filter(|k| *k != "solid").unwrap_or("acrylic");
                    put("kind", Some(json!(if solid { "solid" } else { kind })));
                    let (tint, even) = (of("tint_opacity"), of("luminosity"));
                    let (tint, even) = if solid {
                        (tint, even)
                    } else if at <= 0.5 {
                        (100.0 + (tint - 100.0) * at / 0.5, 100.0 + (even - 100.0) * at / 0.5)
                    } else {
                        let more = (at - 0.5) / 0.5;
                        (tint * (1.0 - more * LESS_TINT), even * (1.0 - more * LESS_EVEN))
                    };
                    put("tint_opacity", Some(json!(tint.round())));
                    put("luminosity", Some(json!(even.round())));
                }
                if windows {
                    let kind = match at {
                        _ if solid => Some(json!("solid")),
                        0.0..0.3 => Some(json!("mica")),
                        0.3..0.7 => None,
                        _ => Some(json!("acrylic")),
                    };
                    out.push((Scope::Theme, "window.material".into(), kind));
                }
            }
            Way::Terminal => {
                let base = v.now(Scope::Config, "terminal.material").as_str().filter(|m| *m != "solid").unwrap_or("acrylic");
                let solid = at < 0.02;
                out.push((Scope::Config, "terminal.material".into(), Some(json!(if solid { "solid" } else { base }))));
                if !solid {
                    out.push((Scope::Config, "terminal.opacity".into(), Some(json!((100.0 - at * 100.0).round()))));
                }
            }
            _ => {}
        }
        out
    }

    /// How the place of the slider reads.
    pub fn reading(&self, at: f64) -> String {
        match self.way {
            Way::Clear { .. } if at < 0.02 => tr("Opaque", "Opaco").into(),
            Way::Clear { .. } | Way::Strength(_) if (at - 0.5).abs() < 0.03 => crate::i18n::tr("Normal", "Normal").into(),
            Way::Terminal if at < 0.02 => tr("Opaque", "Opaco").into(),
            Way::Clear { .. } | Way::Strength(_) | Way::Terminal => format!("{:.0} %", at * 100.0),
            Way::Size { least, most, .. } => format!("{:.0} %", factor(at, least, most) * 100.0),
            Way::Room { .. } => format!("{:.0} %", factor(at, ROOM.0, ROOM.1) * 100.0),
            _ => String::new(),
        }
    }

    /// The names of what there is to choose from.
    pub fn choices(&self) -> Vec<&'static str> {
        match self.way {
            Way::Looks(looks) => looks.iter().map(|(name, _)| schema::localized(*name)).collect(),
            Way::Mode => vec![tr("Light", "Claro"), tr("Dark", "Oscuro"), tr("As Windows", "Como Windows")],
            Way::Tint { colors, .. } => colors.iter().map(|(name, _)| schema::localized(*name)).collect(),
            _ => Vec::new(),
        }
    }

    /// Which one it is now. `None` when it is a mix that only the advanced mode can make.
    pub fn choice(&self, v: &Values) -> Option<usize> {
        match self.way {
            Way::Looks(looks) => looks.iter().position(|(_, parts)| parts.iter().all(|(scope, path, value)| alike(v.now(*scope, path), &value.value()))),
            Way::Mode if v.now(Scope::Config, "appearance.theme") == super::AUTO => Some(2),
            Way::Mode => Some((v.theme["base"] == "dark") as usize),
            Way::Tint { paths, colors } => {
                let is = |path: &str, color: &str| {
                    let wanted = if color.is_empty() { v.base(Scope::Theme, path).clone() } else { json!(color) };
                    v.now(Scope::Theme, path) == &wanted
                };
                colors.iter().position(|(_, color)| paths.iter().all(|p| is(p, color)))
            }
            _ => None,
        }
    }

    pub fn choose(&self, which: usize, v: &Values) -> Vec<Change> {
        match self.way {
            Way::Looks(looks) => looks[which].1.iter().map(|(scope, path, value)| (*scope, path.to_string(), Some(value.value()))).collect(),
            Way::Mode => {
                let theme = match which {
                    0 => v.now(Scope::Config, "appearance.light").clone(),
                    1 => v.now(Scope::Config, "appearance.dark").clone(),
                    _ => json!(super::AUTO),
                };
                vec![(Scope::Config, "appearance.theme".into(), Some(theme))]
            }
            Way::Tint { paths, colors } => {
                let color = colors[which].1;
                paths.iter().map(|p| (Scope::Theme, p.to_string(), (!color.is_empty()).then(|| json!(color)))).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// How much of the colour and of the evenness goes away when it is as clear as it can be.
const LESS_TINT: f64 = 0.9;
const LESS_EVEN: f64 = 0.8;

#[cfg(test)]
mod tests {
    use super::super::{INCLUDED, complete};
    use super::*;

    fn every() -> impl Iterator<Item = &'static Simple> {
        ALL.iter().flat_map(|p| p.iter()).flat_map(|b| b.items)
    }

    fn built_in() -> impl Iterator<Item = &'static str> {
        ["dark", "light"].into_iter().chain(INCLUDED.map(|(id, _)| id))
    }

    fn apply(config: &mut Value, theme: &mut Value, base: (&Value, &Value), changes: Vec<Change>) {
        for (scope, path, value) in changes {
            let (now, base) = if scope == Scope::Config { (&mut *config, base.0) } else { (&mut *theme, base.1) };
            config::put(now, &path, Some(value.unwrap_or_else(|| config::at(base, &path).clone())));
        }
    }

    #[test]
    fn they_are_made_of_options_that_exist() {
        for one in every() {
            let options = one.options();
            assert!(!options.is_empty(), "{}", one.id);
            for (scope, path) in options {
                assert!(kind(scope, &path).is_some(), "{}: {path}", one.id);
            }
            assert!(one.item().is_some() || !one.label.0.is_empty(), "{} has no name", one.id);
        }
    }

    #[test]
    fn they_only_write_what_an_option_takes() {
        let config: Value = serde_json::from_str(config::DEFAULT).unwrap();
        for id in built_in() {
            let theme = complete(id, &mut Vec::new());
            let v = Values { config: &config, config_base: &config, theme: &theme, theme_base: &theme };
            for one in every() {
                let slides = [0.0, 0.1, 0.33, 0.5, 0.71, 1.0].into_iter().flat_map(|at| one.slide(at, &v));
                let picks = (0..one.choices().len()).flat_map(|i| one.choose(i, &v));
                for (scope, path, value) in slides.chain(picks) {
                    let Some(value) = value else { continue };
                    let checked = kind(scope, &path).unwrap().check(&value);
                    assert!(checked.as_ref().is_ok_and(|c| alike(c, &value)), "{id} {}: {path} = {value} {checked:?}", one.id);
                }
            }
        }
    }

    /// The slider stays where it is left, and in the middle everything is as the theme has it.
    #[test]
    fn what_is_chosen_is_what_is_read() {
        let config: Value = serde_json::from_str(config::DEFAULT).unwrap();
        for id in built_in() {
            let theme = complete(id, &mut Vec::new());
            for one in every() {
                for at in [0.0, 0.2, 0.4, 0.5, 0.6, 0.8, 1.0] {
                    let (mut c, mut t) = (config.clone(), theme.clone());
                    let start = Values { config: &config, config_base: &config, theme: &theme, theme_base: &theme };
                    let changes = one.slide(at, &start);
                    if changes.is_empty() {
                        continue;
                    }
                    apply(&mut c, &mut t, (&config, &theme), changes);
                    let v = Values { config: &c, config_base: &config, theme: &t, theme_base: &theme };
                    let read = one.position(&v).unwrap();
                    assert!((read - at).abs() < 0.06, "{id} {} {at} reads as {read}", one.id);
                    if at == 0.5 && !matches!(one.way, Way::Terminal) {
                        assert!(!one.is_changed(&v), "{id} {}: the middle is not the one of the theme", one.id);
                    }
                }
                for which in 0..one.choices().len() {
                    let (mut c, mut t) = (config.clone(), theme.clone());
                    let start = Values { config: &config, config_base: &config, theme: &theme, theme_base: &theme };
                    apply(&mut c, &mut t, (&config, &theme), one.choose(which, &start));
                    if matches!(one.way, Way::Mode) {
                        t = complete(c["appearance"]["theme"].as_str().filter(|t| *t != super::super::AUTO).unwrap_or(id), &mut Vec::new());
                    }
                    let v = Values { config: &c, config_base: &config, theme: &t, theme_base: &theme };
                    assert_eq!(one.choice(&v), Some(which), "{id} {}", one.id);
                }
            }
        }
    }

    #[test]
    fn a_larger_dock_has_everything_larger() {
        let config: Value = serde_json::from_str(config::DEFAULT).unwrap();
        let theme = complete("dark", &mut Vec::new());
        let v = Values { config: &config, config_base: &config, theme: &theme, theme_base: &theme };
        let dock = every().find(|s| s.id == "dock-size").unwrap();
        for (_, path, value) in dock.slide(1.0, &v) {
            assert!(value.unwrap().as_f64() > config::at(&theme, &path).as_f64(), "{path}");
        }
        assert_eq!(dock.reading(1.0), "220 %");
        assert_eq!(dock.reading(0.51), "100 %");
    }
}
