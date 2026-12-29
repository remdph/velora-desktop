//! Every option there is, with its name, type and limits. Validation and the Settings interface both come
//! from these tables, so an option cannot exist without a control or a check.

use super::color::parse_paint;
use crate::config::KeyboardChoices;
use crate::i18n::tr;
use serde_json::Value;
use std::collections::BTreeMap;

/// English and Spanish.
pub type Text = (&'static str, &'static str);

pub fn localized(text: Text) -> &'static str {
    tr(text.0, text.1)
}

/// Which file an option lives in.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Scope {
    Config,
    Theme,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Number { min: f64, max: f64, step: f64, unit: &'static str },
    Color,
    Switch,
    Choice(&'static [(&'static str, Text)]),
    /// Name of an installed font.
    Font,
    Text,
    /// Id of a theme.
    Theme,
    /// Name of a model of an agent.
    Model(&'static str),
    /// Choices for each keyboard, by maker and model.
    Keyboards,
    /// A picture for the desktop: one of those included, `windows`, or a path.
    Wallpaper,
}

#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub path: &'static str,
    pub label: Text,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub title: Text,
    pub items: &'static [Item],
}

const fn px(path: &'static str, label: Text, min: f64, max: f64) -> Item {
    Item { path, label, kind: Kind::Number { min, max, step: 1.0, unit: "px" } }
}
const fn half(path: &'static str, label: Text, min: f64, max: f64) -> Item {
    Item { path, label, kind: Kind::Number { min, max, step: 0.5, unit: "px" } }
}
const fn percent(path: &'static str, label: Text) -> Item {
    Item { path, label, kind: Kind::Number { min: 0.0, max: 100.0, step: 1.0, unit: "%" } }
}
const fn count(path: &'static str, label: Text, min: f64, max: f64) -> Item {
    Item { path, label, kind: Kind::Number { min, max, step: 1.0, unit: "" } }
}
const fn color(path: &'static str, label: Text) -> Item {
    Item { path, label, kind: Kind::Color }
}
const fn switch(path: &'static str, label: Text) -> Item {
    Item { path, label, kind: Kind::Switch }
}
const fn choice(path: &'static str, label: Text, options: &'static [(&'static str, Text)]) -> Item {
    Item { path, label, kind: Kind::Choice(options) }
}
const fn font(path: &'static str, label: Text) -> Item {
    Item { path, label, kind: Kind::Font }
}

const MATERIALS: &[(&str, Text)] = &[
    ("acrylic", ("Acrylic (blurred)", "Acrílico (desenfocado)")),
    ("transparent", ("Transparent", "Transparente")),
    ("solid", ("Solid", "Sólido")),
];

pub const THEME_COLORS: &[Section] = &[
    Section {
        title: ("General colours", "Colores generales"),
        items: &[
            color("colors.accent", ("Accent", "Énfasis")),
            color("colors.text", ("Text", "Texto")),
            color("colors.text_secondary", ("Secondary text", "Texto secundario")),
            color("colors.text_disabled", ("Disabled text", "Texto deshabilitado")),
            color("colors.stroke", ("Lines and borders", "Líneas y bordes")),
            color("colors.attention", ("Asking for attention", "Pide atención")),
            color("colors.danger", ("Warnings", "Advertencias")),
        ],
    },
    Section {
        title: ("Interaction", "Interacción"),
        items: &[
            color("colors.hover", ("Under the pointer", "Bajo el puntero")),
            color("colors.pressed", ("Pressed", "Pulsado")),
            color("colors.selection", ("Selected", "Seleccionado")),
            color("colors.selection_hover", ("Selected, under the pointer", "Seleccionado, bajo el puntero")),
        ],
    },
    Section {
        title: ("Fonts and shape", "Fuentes y forma"),
        items: &[
            font("fonts.text", ("Interface font", "Fuente de la interfaz")),
            font("fonts.desktop", ("Desktop font", "Fuente del escritorio")),
            font("fonts.icons", ("Symbol font", "Fuente de símbolos")),
            half("shape.radius", ("Button corner radius", "Radio de las esquinas de los botones"), 0.0, 20.0),
            half("shape.line", ("Line thickness", "Grosor de las líneas"), 0.0, 4.0),
        ],
    },
];

pub const THEME_BAR: &[Section] = &[
    Section {
        title: ("Size and text", "Tamaño y texto"),
        items: &[
            px("bar.height", ("Height", "Altura"), 22.0, 64.0),
            px("bar.padding", ("Space at the ends", "Espacio en los extremos"), 0.0, 60.0),
            half("bar.font_size", ("Text size", "Tamaño del texto"), 9.0, 24.0),
            color("bar.text", ("Text colour", "Color del texto")),
            switch("bar.bold_app_name", ("Application name in bold", "Nombre de la aplicación en negrita")),
            px("bar.button_padding", ("Space around text", "Espacio alrededor del texto"), 0.0, 30.0),
            px("bar.button_inset", ("Space above and below buttons", "Espacio sobre y bajo los botones"), 0.0, 12.0),
            switch("bar.bottom_line", ("Line at the bottom", "Línea inferior")),
        ],
    },
    Section {
        title: ("Icons", "Iconos"),
        items: &[
            choice(
                "bar.icons.style",
                ("Icon style", "Estilo de los iconos"),
                &[
                    ("tint", ("One colour", "Un solo color")),
                    ("gray", ("Greyscale", "Escala de grises")),
                    ("original", ("Original colours", "Colores originales")),
                ],
            ),
            color("bar.icons.color", ("Icon colour", "Color de los iconos")),
            percent("bar.icons.opacity", ("Opacity", "Opacidad")),
            percent("bar.icons.contrast", ("Inner detail", "Detalle interior")),
            switch("bar.icons.same_size", ("Even out sizes", "Igualar tamaños")),
            px("bar.icons.tray_size", ("Program icon size", "Tamaño de los iconos de programas"), 10.0, 40.0),
            px("bar.icons.tray_spacing", ("Program icon spacing", "Separación de los iconos de programas"), 14.0, 64.0),
            px("bar.icons.status_size", ("Status icon size", "Tamaño de los iconos de estado"), 10.0, 40.0),
            px("bar.icons.status_spacing", ("Status icon spacing", "Separación de los iconos de estado"), 14.0, 64.0),
        ],
    },
    Section {
        title: ("Logo", "Logotipo"),
        items: &[
            switch("bar.logo.visible", ("Show the logo", "Mostrar el logotipo")),
            color("bar.logo.color", ("Logo colour", "Color del logotipo")),
            half("bar.logo.size", ("Logo size", "Tamaño del logotipo"), 8.0, 40.0),
        ],
    },
    Section {
        title: ("Background", "Fondo"),
        items: &[
            choice("bar.material.kind", ("Material", "Material"), MATERIALS),
            color("bar.material.tint", ("Tint", "Tinte")),
            percent("bar.material.tint_opacity", ("Tint strength", "Intensidad del tinte")),
            percent("bar.material.luminosity", ("Evenness", "Uniformidad")),
        ],
    },
    Section {
        title: ("Menus", "Menús"),
        items: &[
            px("menu.row_height", ("Height of each option", "Alto de cada opción"), 24.0, 80.0),
            half("menu.font_size", ("Text size", "Tamaño del texto"), 9.0, 26.0),
            switch("menu.icons", ("Show icons", "Mostrar iconos")),
            px("menu.icon_size", ("Icon size", "Tamaño de los iconos"), 10.0, 48.0),
            px("menu.min_width", ("Minimum width", "Ancho mínimo"), 160.0, 600.0),
            px("menu.padding", ("Space around the options", "Espacio alrededor de las opciones"), 0.0, 24.0),
            px("menu.radius", ("Corner radius", "Radio de las esquinas"), 0.0, 40.0),
            color("menu.highlight", ("Option under the pointer", "Opción bajo el puntero")),
            choice("menu.material.kind", ("Material", "Material"), MATERIALS),
            color("menu.material.tint", ("Tint", "Tinte")),
            percent("menu.material.tint_opacity", ("Tint strength", "Intensidad del tinte")),
            percent("menu.material.luminosity", ("Evenness", "Uniformidad")),
        ],
    },
];

pub const THEME_DOCK: &[Section] = &[
    Section {
        title: ("Size and spacing", "Tamaño y espacios"),
        items: &[
            px("dock.height", ("Height", "Altura"), 30.0, 140.0),
            px("dock.icon_size", ("Icon size", "Tamaño de los iconos"), 12.0, 120.0),
            px("dock.button_width", ("Space per icon", "Espacio por icono"), 20.0, 160.0),
            px("dock.button_inset", ("Space above and below buttons", "Espacio sobre y bajo los botones"), 0.0, 20.0),
            px("dock.padding", ("Space at the ends", "Espacio en los extremos"), 0.0, 40.0),
            px("dock.separator", ("Separator width", "Ancho del separador"), 0.0, 40.0),
            px("dock.margin", ("Distance to the edge", "Distancia al borde"), 0.0, 80.0),
            px("dock.radius", ("Corner radius", "Radio de las esquinas"), 0.0, 70.0),
        ],
    },
    Section {
        title: ("Indicators", "Indicadores"),
        items: &[
            half("dock.indicator.height", ("Thickness", "Grosor"), 0.0, 10.0),
            px("dock.indicator.active_width", ("Width, active application", "Ancho, aplicación activa"), 0.0, 60.0),
            px("dock.indicator.running_width", ("Width, open application", "Ancho, aplicación abierta"), 0.0, 60.0),
            color("dock.indicator.active", ("Active application", "Aplicación activa")),
            color("dock.indicator.running", ("Open application", "Aplicación abierta")),
        ],
    },
    Section {
        title: ("Background", "Fondo"),
        items: &[
            choice("dock.material.kind", ("Material", "Material"), MATERIALS),
            color("dock.material.tint", ("Tint", "Tinte")),
            percent("dock.material.tint_opacity", ("Tint strength", "Intensidad del tinte")),
            percent("dock.material.luminosity", ("Evenness", "Uniformidad")),
        ],
    },
    Section {
        title: ("Folder stacks", "Carpetas del Dock"),
        items: &[
            count("stack.columns", ("Columns", "Columnas"), 2.0, 10.0),
            count("stack.rows", ("Rows", "Filas"), 1.0, 8.0),
            px("stack.icon_size", ("Icon size", "Tamaño de los iconos"), 24.0, 160.0),
            px("stack.cell_width", ("Space per item", "Espacio por elemento"), 60.0, 220.0),
            half("stack.font_size", ("Text size", "Tamaño del texto"), 9.0, 22.0),
            px("stack.radius", ("Corner radius", "Radio de las esquinas"), 0.0, 40.0),
        ],
    },
];

pub const THEME_DESKTOP: &[Section] = &[
    Section {
        title: ("Desktop icons", "Iconos del escritorio"),
        items: &[
            px("desktop.icon_size", ("Icon size", "Tamaño de los iconos"), 16.0, 256.0),
            px("desktop.spacing_x", ("Horizontal spacing", "Separación horizontal"), 8.0, 160.0),
            px("desktop.spacing_y", ("Vertical spacing", "Separación vertical"), 24.0, 200.0),
            px("desktop.margin", ("Distance to the edges", "Distancia a los bordes"), 0.0, 200.0),
            half("desktop.font_size", ("Text size", "Tamaño del texto"), 8.0, 28.0),
            color("desktop.text", ("Text colour", "Color del texto")),
            percent("desktop.shadow", ("Text shadow", "Sombra del texto")),
            color("desktop.hover", ("Under the pointer", "Bajo el puntero")),
            color("desktop.selected", ("Selected", "Seleccionado")),
        ],
    },
    Section {
        title: ("Application switcher (Alt+Tab)", "Selector de aplicaciones (Alt+Tab)"),
        items: &[
            px("switcher.icon_size", ("Icon size", "Tamaño de los iconos"), 24.0, 160.0),
            px("switcher.spacing", ("Space between icons", "Espacio entre iconos"), 4.0, 80.0),
            px("switcher.padding", ("Space around the icons", "Espacio alrededor de los iconos"), 0.0, 60.0),
            px("switcher.radius", ("Corner radius", "Radio de las esquinas"), 0.0, 60.0),
            half("switcher.font_size", ("Text size", "Tamaño del texto"), 9.0, 28.0),
            px("switcher.window_height", ("Height of the windows", "Alto de las ventanas"), 60.0, 400.0),
            color("switcher.highlight", ("Selected", "Seleccionado")),
            color("switcher.border", ("Border of the selected one", "Borde del seleccionado")),
            choice("switcher.material.kind", ("Material", "Material"), MATERIALS),
            color("switcher.material.tint", ("Tint", "Tinte")),
            percent("switcher.material.tint_opacity", ("Tint strength", "Intensidad del tinte")),
            percent("switcher.material.luminosity", ("Evenness", "Uniformidad")),
        ],
    },
];

pub const THEME_FILES: &[Section] = &[
    Section {
        title: ("Velora windows", "Ventanas de Velora"),
        items: &[
            choice(
                "window.material",
                ("Window material", "Material de las ventanas"),
                &[
                    ("mica_alt", ("Mica, stronger", "Mica intensa")),
                    ("mica", ("Mica", "Mica")),
                    ("acrylic", ("Acrylic", "Acrílico")),
                    ("solid", ("Solid", "Sólido")),
                ],
            ),
            color("window.tint", ("Colour over the material", "Color sobre el material")),
            color("window.body", ("Content background", "Fondo del contenido")),
            color("window.layer", ("Toolbars", "Barras de herramientas")),
            color("window.control", ("Text boxes and controls", "Cuadros de texto y controles")),
            color("window.item_hover", ("Item under the pointer", "Elemento bajo el puntero")),
            half("window.font_size", ("Text size", "Tamaño del texto"), 9.0, 24.0),
            px("window.sidebar_row", ("Side panel row height", "Alto de fila del panel lateral"), 22.0, 60.0),
            px("window.sidebar_icon", ("Side panel icon size", "Tamaño de los iconos del panel lateral"), 12.0, 40.0),
        ],
    },
    Section {
        title: ("File lists", "Listas de archivos"),
        items: &[
            px("files.row_height", ("Row height", "Alto de fila"), 20.0, 80.0),
            px("files.row_icon", ("Icon size in lists", "Tamaño de los iconos en listas"), 12.0, 64.0),
            px("files.icon_spacing", ("Space between large icons", "Espacio entre iconos grandes"), 8.0, 120.0),
            px("files.tile_width", ("Tile width", "Ancho de los mosaicos"), 160.0, 480.0),
            px("files.tile_height", ("Tile height", "Alto de los mosaicos"), 44.0, 160.0),
            px("files.tile_icon", ("Tile icon size", "Tamaño de los iconos en mosaicos"), 20.0, 128.0),
        ],
    },
];

pub const THEME_SEARCH: &[Section] = &[
    Section {
        title: ("Search box", "Buscador"),
        items: &[
            px("search.width", ("Width", "Ancho"), 420.0, 1200.0),
            px("search.bar_height", ("Height of the text box", "Alto del cuadro de texto"), 40.0, 100.0),
            half("search.font_size", ("Size of what is typed", "Tamaño de lo que se escribe"), 12.0, 36.0),
            px("search.row_height", ("Height of each result", "Alto de cada resultado"), 28.0, 90.0),
            px("search.icon_size", ("Icon size", "Tamaño de los iconos"), 16.0, 64.0),
            half("search.text_size", ("Text size", "Tamaño del texto"), 10.0, 24.0),
            px("search.radius", ("Corner radius", "Radio de las esquinas"), 0.0, 40.0),
            color("search.highlight", ("Selected", "Seleccionado")),
            choice("search.material.kind", ("Material", "Material"), MATERIALS),
            color("search.material.tint", ("Tint", "Tinte")),
            percent("search.material.tint_opacity", ("Tint strength", "Intensidad del tinte")),
            percent("search.material.luminosity", ("Evenness", "Uniformidad")),
        ],
    },
    Section {
        title: ("Applications", "Aplicaciones"),
        items: &[
            px("launcher.width", ("Width", "Ancho"), 480.0, 1600.0),
            px("launcher.height", ("Height", "Altura"), 320.0, 1200.0),
            px("launcher.icon_size", ("Icon size", "Tamaño de los iconos"), 24.0, 128.0),
            px("launcher.cell_width", ("Space per application", "Espacio por aplicación"), 72.0, 220.0),
            half("launcher.text_size", ("Text size", "Tamaño del texto"), 9.0, 22.0),
        ],
    },
];

pub const THEME_AI: &[Section] = &[Section {
    title: ("Conversation", "Conversación"),
    items: &[
        px("talk.height", ("Greatest height", "Altura máxima"), 300.0, 1400.0),
        half("talk.text_size", ("Text size", "Tamaño del texto"), 10.0, 26.0),
        color("talk.bubble", ("What you say", "Lo que tú dices")),
        font("talk.code_font", ("Code font", "Fuente del código")),
        color("talk.code", ("Code background", "Fondo del código")),
    ],
}];

pub const THEME_TERMINAL: &[Section] = &[
    Section {
        title: ("Terminal colours", "Colores de la terminal"),
        items: &[
            color("terminal.background", ("Background", "Fondo")),
            color("terminal.text", ("Text", "Texto")),
            color("terminal.cursor", ("Cursor", "Cursor")),
            color("terminal.selection", ("Selection", "Selección")),
        ],
    },
    Section {
        title: ("Colours of programs", "Colores de los programas"),
        items: &[
            color("terminal.black", ("Black", "Negro")),
            color("terminal.red", ("Red", "Rojo")),
            color("terminal.green", ("Green", "Verde")),
            color("terminal.yellow", ("Yellow", "Amarillo")),
            color("terminal.blue", ("Blue", "Azul")),
            color("terminal.purple", ("Purple", "Morado")),
            color("terminal.cyan", ("Cyan", "Cian")),
            color("terminal.white", ("White", "Blanco")),
        ],
    },
    Section {
        title: ("The same, bright", "Los mismos, brillantes"),
        items: &[
            color("terminal.bright_black", ("Black", "Negro")),
            color("terminal.bright_red", ("Red", "Rojo")),
            color("terminal.bright_green", ("Green", "Verde")),
            color("terminal.bright_yellow", ("Yellow", "Amarillo")),
            color("terminal.bright_blue", ("Blue", "Azul")),
            color("terminal.bright_purple", ("Purple", "Morado")),
            color("terminal.bright_cyan", ("Cyan", "Cian")),
            color("terminal.bright_white", ("White", "Blanco")),
        ],
    },
];

pub const THEME_MONITOR: &[Section] = &[Section {
    title: ("Colour of each resource", "Color de cada recurso"),
    items: &[
        color("monitor.cpu", ("Processor", "Procesador")),
        color("monitor.gpu", ("Graphics", "Gráficos")),
        color("monitor.memory", ("Memory", "Memoria")),
        color("monitor.disk", ("Disk", "Disco")),
        color("monitor.network", ("Network", "Red")),
        color("monitor.warm", ("Warm", "Caliente")),
        color("monitor.hot", ("Too hot", "Demasiado caliente")),
    ],
}];

pub const THEME: &[&[Section]] = &[
    THEME_COLORS,
    THEME_BAR,
    THEME_DOCK,
    THEME_DESKTOP,
    THEME_FILES,
    THEME_SEARCH,
    THEME_AI,
    THEME_TERMINAL,
    THEME_MONITOR,
];

pub const CONFIG_APPEARANCE: &[Section] = &[Section {
    title: ("Active theme", "Tema activo"),
    items: &[
        Item { path: "appearance.theme", label: ("Theme", "Tema"), kind: Kind::Theme },
        Item { path: "appearance.light", label: ("In light mode", "En modo claro"), kind: Kind::Theme },
        Item { path: "appearance.dark", label: ("In dark mode", "En modo oscuro"), kind: Kind::Theme },
    ],
}];

pub const CONFIG_BAR: &[Section] = &[
    Section {
        title: ("What it shows", "Qué muestra"),
        items: &[
            switch("bar.app_name", ("Name of the open application", "Nombre de la aplicación abierta")),
            switch("bar.tray", ("Icons of other programs", "Iconos de otros programas")),
            switch("bar.input", ("Language of the keyboard", "Idioma del teclado")),
            switch("bar.network", ("Network", "Red")),
            switch("bar.volume", ("Volume", "Volumen")),
            switch("bar.bluetooth", ("Bluetooth, if there is any", "Bluetooth, si lo hay")),
            switch("bar.battery", ("Battery, if there is one", "Batería, si la hay")),
            switch("bar.show_desktop", ("Corner that shows the desktop", "Esquina que muestra el escritorio")),
            switch("bar.spaces", ("Desktops", "Escritorios")),
            switch("bar.all_monitors", ("On every monitor", "En todos los monitores")),
        ],
    },
    Section {
        title: ("Clock", "Reloj"),
        items: &[
            switch("bar.date", ("Show the date", "Mostrar la fecha")),
            Item { path: "bar.date_format", label: ("Date format", "Formato de la fecha"), kind: Kind::Text },
            choice(
                "bar.clock",
                ("Time format", "Formato de la hora"),
                &[
                    ("system", ("As in Windows", "Como en Windows")),
                    ("24", ("24 hours", "24 horas")),
                    ("12", ("12 hours", "12 horas")),
                ],
            ),
            switch("bar.seconds", ("Show seconds", "Mostrar los segundos")),
            choice(
                "bar.clock_style",
                ("Style", "Estilo"),
                &[
                    ("digital", ("Digital", "Digital")),
                    ("analog", ("Analog", "Analógico")),
                    ("both", ("Both", "Los dos")),
                ],
            ),
        ],
    },
    Section {
        title: ("Calendar", "Calendario"),
        items: &[
            choice(
                "calendar.first_day",
                ("Weeks begin on", "La semana empieza el"),
                &[
                    ("system", ("As in Windows", "Como en Windows")),
                    ("monday", ("Monday", "Lunes")),
                    ("sunday", ("Sunday", "Domingo")),
                    ("saturday", ("Saturday", "Sábado")),
                ],
            ),
            switch("calendar.week_numbers", ("Week numbers", "Números de semana")),
            Item { path: "calendar.cities", label: ("Cities of the world clock", "Ciudades de la hora mundial"), kind: Kind::Text },
        ],
    },
];

pub const CONFIG_NOTIFICATIONS: &[Section] = &[
    Section {
        title: ("When a program tells something", "Cuando un programa avisa de algo"),
        items: &[
            switch("notifications.mute", ("Do not disturb: nothing appears until you turn it off", "No molestar: no aparece nada hasta que lo quites")),
            switch("notifications.banners", ("Show it over the windows for a moment", "Mostrarlo un momento sobre las ventanas")),
            switch("notifications.quiet", ("Not while something fills the screen or is being recorded", "No mientras algo ocupa toda la pantalla o se está grabando")),
            Item { path: "notifications.silent", label: ("Programs that never appear, separated by commas", "Programas que nunca aparecen, separados por comas"), kind: Kind::Text },
        ],
    },
    Section {
        title: ("In the panel of the clock", "En el panel del reloj"),
        items: &[switch("calendar.notifications", ("Keep them under the calendar", "Guardarlos bajo el calendario"))],
    },
];

pub const CONFIG_DOCK: &[Section] = &[Section {
    title: ("Place", "Lugar"),
    items: &[
        switch("dock.full_width", ("As wide as the screen", "Tan ancho como la pantalla")),
        choice(
            "dock.align",
            ("Icons, when it is that wide", "Iconos, cuando es así de ancho"),
            &[("left", ("Left", "Izquierda")), ("center", ("Centre", "Centro")), ("right", ("Right", "Derecha"))],
        ),
    ],
}, Section {
    title: ("Behaviour", "Comportamiento"),
    items: &[
        switch("dock.auto_hide", ("Hide when a window covers it", "Ocultar cuando una ventana lo tape")),
        switch("dock.tooltips", ("Show names", "Mostrar los nombres")),
        choice(
            "dock.previews",
            ("Pictures of the windows, when resting on an icon", "Miniaturas de las ventanas, al parar sobre un icono"),
            &[
                ("always", ("If there is any window", "Si hay alguna ventana")),
                ("several", ("If there is more than one", "Si hay más de una")),
                ("never", ("Never", "Nunca")),
            ],
        ),
        switch(
            "dock.click_minimizes",
            ("Clicking the active application minimizes it", "Un clic en la aplicación activa la minimiza"),
        ),
        switch("dock.recycle_bin", ("Recycle Bin", "Papelera de reciclaje")),
        choice(
            "dock.stack_order",
            ("Order inside folders", "Orden dentro de las carpetas"),
            &[
                ("modified", ("Most recent first", "Lo más reciente primero")),
                ("name", ("By name", "Por nombre")),
                ("kind", ("By type", "Por tipo")),
            ],
        ),
    ],
}];

pub const CONFIG_DESKTOP: &[Section] = &[
    Section {
        title: ("Wallpaper", "Fondo de pantalla"),
        items: &[
            Item { path: "desktop.wallpaper", label: ("Wallpaper", "Fondo de pantalla"), kind: Kind::Wallpaper },
            choice(
                "desktop.fit",
                ("How it fits", "Cómo se ajusta"),
                &[
                    ("cover", ("Fill the screen", "Llenar la pantalla")),
                    ("contain", ("Show it whole", "Mostrarlo entero")),
                    ("stretch", ("Stretch", "Estirar")),
                    ("center", ("Centre", "Centrar")),
                    ("tile", ("Repeat", "Repetir")),
                    ("span", ("Across every monitor", "A lo largo de todos los monitores")),
                ],
            ),
        ],
    },
    Section {
        title: ("What it shows", "Qué muestra"),
        items: &[
            switch("desktop.icons", ("Icons", "Iconos")),
            choice(
                "desktop.side",
                ("Icons start from", "Los iconos empiezan por"),
                &[("right", ("The right", "La derecha")), ("left", ("The left", "La izquierda"))],
            ),
            switch("desktop.recycle_bin", ("Recycle Bin", "Papelera de reciclaje")),
        ],
    },
];

pub const CONFIG_SPACES: &[Section] = &[
    Section {
        title: ("Desktops", "Escritorios"),
        items: &[
            switch("spaces.animation", ("Slide from one to another", "Deslizarse de uno a otro")),
            switch("spaces.follow", ("Go to the one of a window that comes to the front", "Ir al de una ventana que pasa delante")),
            switch("spaces.carry", ("Take a window to the next one by holding it at the side of the screen", "Llevar una ventana al de al lado sosteniéndola en el borde")),
        ],
    },
    Section {
        title: ("Arranging windows", "Ordenar ventanas"),
        items: &[
            switch("tiling.edges", ("Drag them to an edge or a corner", "Arrastrarlas a un borde o una esquina")),
            switch("tiling.layouts", ("Show layouts when dragging to the top", "Mostrar distribuciones al arrastrar arriba")),
            switch("tiling.beside", ("Offer what to put on the free side", "Ofrecer qué poner en el lado libre")),
            switch("tiling.keys", ("Ctrl+Alt and the arrows", "Ctrl+Alt y las flechas")),
            Item { path: "tiling.gap", label: ("Space between them", "Espacio entre ellas"), kind: Kind::Number { min: 0.0, max: 40.0, step: 1.0, unit: "px" } },
        ],
    },
];

pub const CONFIG_FILES: &[Section] = &[Section {
    title: ("Behaviour", "Comportamiento"),
    items: &[
        switch("files.default_explorer", ("Default file explorer", "Explorador de archivos predeterminado")),
        choice(
            "files.start",
            ("Start page", "Página inicial"),
            &[
                ("home", ("Home", "Inicio")),
                ("this_pc", ("This PC", "Este equipo")),
                ("downloads", ("Downloads", "Descargas")),
                ("documents", ("Documents", "Documentos")),
            ],
        ),
        choice(
            "files.hidden",
            ("Hidden files", "Archivos ocultos"),
            &[
                ("windows", ("As in Windows", "Como en Windows")),
                ("show", ("Show", "Mostrar")),
                ("hide", ("Hide", "Ocultar")),
            ],
        ),
    ],
}];

pub const CONFIG_SEARCH: &[Section] = &[
    Section {
        title: ("Search", "Búsqueda"),
        items: &[
            choice(
                "search.web",
                ("Search the web with", "Buscar en la web con"),
                &[
                    ("google", ("Google", "Google")),
                    ("bing", ("Bing", "Bing")),
                    ("duckduckgo", ("DuckDuckGo", "DuckDuckGo")),
                    ("off", ("Do not offer it", "No ofrecerlo")),
                ],
            ),
            Item {
                path: "search.folders",
                label: ("More folders, separated by ;", "Más carpetas, separadas por ;"),
                kind: Kind::Text,
            },
        ],
    },
    Section {
        title: ("Applications", "Aplicaciones"),
        items: &[
            choice(
                "launcher.layout",
                ("Show them as", "Mostrarlas en"),
                &[("grid", ("Grid", "Cuadrícula")), ("list", ("List", "Lista"))],
            ),
            choice(
                "launcher.group",
                ("Order them by", "Ordenarlas por"),
                &[("category", ("Category", "Categoría")), ("name", ("Name", "Nombre"))],
            ),
        ],
    },
];

pub const CONFIG_AI: &[Section] = &[
    Section {
        title: ("Agent", "Agente"),
        items: &[
            choice(
                "ai.agent",
                ("Preferred agent", "Agente preferido"),
                &[
                    ("auto", ("The first one installed", "El primero instalado")),
                    ("claude", ("Claude Code", "Claude Code")),
                    ("codex", ("Codex", "Codex")),
                    ("gemini", ("Gemini", "Gemini")),
                    ("agy", ("Antigravity", "Antigravity")),
                ],
            ),
            choice(
                "ai.account",
                ("Pay with", "Usar"),
                &[
                    ("own", ("What each agent has set up", "Lo que tenga cada agente")),
                    ("subscription", ("My subscription", "Mi suscripción")),
                    ("api", ("An API key", "Una clave de API")),
                ],
            ),
            Item { path: "ai.claude_model", label: ("Claude model", "Modelo de Claude"), kind: Kind::Model("claude") },
            Item { path: "ai.codex_model", label: ("Codex model", "Modelo de Codex"), kind: Kind::Model("codex") },
            Item { path: "ai.gemini_model", label: ("Gemini model", "Modelo de Gemini"), kind: Kind::Model("gemini") },
            Item { path: "ai.agy_model", label: ("Antigravity model", "Modelo de Antigravity"), kind: Kind::Model("agy") },
            choice(
                "ai.effort",
                ("Effort", "Esfuerzo"),
                &[
                    ("own", ("As set in each agent", "Como diga cada agente")),
                    ("low", ("Low: faster", "Bajo: más rápido")),
                    ("medium", ("Medium", "Medio")),
                    ("high", ("High", "Alto")),
                    ("xhigh", ("Very high", "Muy alto")),
                    ("max", ("Greatest: slower", "Máximo: más lento")),
                ],
            ),
        ],
    },
    Section {
        title: ("Permissions", "Permisos"),
        items: &[choice(
            "ai.permissions",
            ("What it may do", "Qué puede hacer"),
            &[
                ("own", ("As set in each agent", "Como diga cada agente")),
                ("plan", ("Only look and propose", "Solo mirar y proponer")),
                ("ask", ("Ask me every time", "Preguntarme siempre")),
                ("edits", ("Change files without asking", "Cambiar archivos sin preguntar")),
                ("auto", ("Decide when to ask", "Decidir cuándo preguntar")),
                ("admin", ("Everything but what needs an administrator", "Todo, salvo lo de administrador")),
                ("all", ("Everything, without asking", "Todo, sin preguntar")),
            ],
        )],
    },
    Section {
        title: ("Work", "Trabajo"),
        items: &[
            Item { path: "ai.instructions", label: ("Instructions it always follows", "Instrucciones que sigue siempre"), kind: Kind::Text },
            Item { path: "ai.folder", label: ("Folder where they work", "Carpeta donde trabajan"), kind: Kind::Text },
            switch("ai.ready", ("Have it ready, to answer sooner", "Tenerlo preparado, para que conteste antes")),
        ],
    },
    Section {
        title: ("More than one account", "Más de una cuenta"),
        items: &[
            Item { path: "ai.claude_profile", label: ("Claude settings folder", "Carpeta de configuración de Claude"), kind: Kind::Text },
            Item { path: "ai.codex_profile", label: ("Codex settings folder", "Carpeta de configuración de Codex"), kind: Kind::Text },
        ],
    },
];

pub const CONFIG_UPDATES: &[Section] = &[Section {
    title: ("Velora", "Velora"),
    items: &[choice(
        "updates.velora",
        ("When there is a new version of Velora", "Cuando haya una versión nueva de Velora"),
        &[
            ("auto", ("Install it on its own", "Instalarla sola")),
            ("notify", ("Only tell me", "Solo avisarme")),
            ("off", ("Do not look", "No buscar")),
        ],
    )],
}];

pub const CONFIG_SYSTEM: &[Section] = &[Section {
    title: ("General", "General"),
    items: &[
        choice(
            "settings.mode",
            ("Settings shows", "Configuración muestra"),
            &[("simple", ("What matters the most", "Lo más importante")), ("advanced", ("Every option", "Todas las opciones"))],
        ),
        choice(
            "system.language",
            ("Language of Velora", "Idioma de Velora"),
            &[
                ("windows", ("Same as Windows", "Igual que Windows")),
                ("en", ("English", "English")),
                ("es", ("Español", "Español")),
            ],
        ),
        switch("system.start_with_windows", ("Start Velora when signing in", "Iniciar Velora al iniciar sesión")),
        choice(
            "system.windows_key",
            ("The Windows key opens", "La tecla Windows abre"),
            &[
                ("launcher", ("The applications", "Las aplicaciones")),
                ("menu", ("The logo menu", "El menú del logotipo")),
                ("off", ("Nothing", "Nada")),
            ],
        ),
        switch(
            "system.alt_tab_all_windows",
            ("Alt+Tab brings all the windows of the application", "Alt+Tab trae todas las ventanas de la aplicación"),
        ),
        switch("system.xbox_button", ("The Xbox button of a controller offers to open Xbox on the Windows desktop", "El botón de Xbox del mando ofrece abrir Xbox en el escritorio de Windows")),
    ],
}, Section {
    title: ("If something fails", "Si algo falla"),
    items: &[choice(
        "reports.ask",
        ("When a program of Velora closes or stops answering", "Cuando un programa de Velora se cierra o deja de responder"),
        &[
            ("ask", ("Ask me about a report", "Preguntarme por el informe")),
            ("never", ("Do nothing", "No hacer nada")),
        ],
    )],
}];

pub const CONFIG_KEYBOARD: &[Section] = &[
    Section {
        title: ("System shortcuts", "Atajos del sistema"),
        items: &[choice(
            "keyboard.shortcuts",
            ("Work with the shortcuts of", "Usar los atajos de"),
            &[
                ("auto", ("Depends on the keyboard", "Según el teclado")),
                ("windows", ("Windows", "Windows")),
                ("macos", ("macOS", "macOS")),
            ],
        )],
    },
    Section {
        title: ("Keyboards", "Teclados"),
        items: &[Item { path: "keyboard.devices", label: ("Each keyboard", "Cada teclado"), kind: Kind::Keyboards }],
    },
    Section {
        title: ("Shortcuts of macOS", "Atajos de macOS"),
        items: &[
            switch(
                "keyboard.command_alone",
                ("Command on its own opens the applications", "Cmd por sí sola abre las aplicaciones"),
            ),
            switch(
                "keyboard.text_keys",
                ("Command and Option with arrows and delete", "Cmd y Option con flechas y borrar"),
            ),
            switch("keyboard.window_keys", ("Command+Q, M and H", "Cmd+Q, M y H")),
            switch("keyboard.capture_keys", ("Command+Shift+3, 4 and 5", "Cmd+Mayús+3, 4 y 5")),
            switch(
                "keyboard.desktop_keys",
                ("Command+1 to 6, Command+Shift+arrows and Control+arrows change desktop", "Cmd+1 a 6, Cmd+Mayús+flechas y Control+flechas cambian de escritorio"),
            ),
            switch(
                "keyboard.control_keys",
                ("Control with A, E, K, D… moves through text", "Control con A, E, K, D… se mueve por el texto"),
            ),
            switch(
                "keyboard.symbols",
                ("Option types the symbols of macOS", "Option escribe los símbolos de macOS"),
            ),
        ],
    },
    Section {
        title: ("Special keys", "Teclas especiales"),
        items: &[
            choice(
                "keyboard.caps_lock",
                ("Caps Lock", "Bloq Mayús"),
                &[
                    ("same", ("Caps Lock", "Bloq Mayús")),
                    ("control", ("Control", "Control")),
                    ("command", ("Command, or Windows", "Cmd, o Windows")),
                    ("escape", ("Escape", "Escape")),
                    ("language", ("Changes the language", "Cambia el idioma")),
                    ("nothing", ("Nothing", "Nada")),
                ],
            ),
            choice(
                "keyboard.fkeys",
                ("Top row of Apple keyboards", "Fila superior de los teclados de Apple"),
                &[
                    ("media", ("Brightness, volume, music…", "Brillo, volumen, música…")),
                    ("function", ("F1 to F12", "De F1 a F12")),
                ],
            ),
            Item {
                path: "keyboard.brightness_step",
                label: ("Brightness with every press", "Brillo con cada pulsación"),
                kind: Kind::Number { min: 1.0, max: 25.0, step: 1.0, unit: "%" },
            },
            choice(
                "keyboard.right_option",
                ("Right Option of Apple keyboards", "Option derecha de los teclados de Apple"),
                &[
                    ("fn", ("Works as Fn and AltGr", "Hace de Fn y AltGr")),
                    ("option", ("Same as the left one", "Igual que la izquierda")),
                ],
            ),
        ],
    },
    Section {
        title: ("Where keys are left alone", "Dónde no se tocan las teclas"),
        items: &[
            Item { path: "keyboard.excluded", label: ("Programs", "Programas"), kind: Kind::Text },
            Item { path: "keyboard.excluded_titles", label: ("Titles of windows", "Títulos de ventanas"), kind: Kind::Text },
        ],
    },
];

pub const CONFIG_TERMINAL: &[Section] = &[
    Section {
        title: ("Look", "Aspecto"),
        items: &[
            choice(
                "terminal.scheme",
                ("Colours", "Colores"),
                &[
                    ("theme", ("That of the active theme", "El del tema activo")),
                    ("ubuntu", ("Ubuntu", "Ubuntu")),
                    ("one-dark", ("One Dark", "One Dark")),
                    ("dracula", ("Dracula", "Dracula")),
                    ("nord", ("Nord", "Nord")),
                    ("tokyo-night", ("Tokyo Night", "Tokyo Night")),
                    ("catppuccin", ("Catppuccin Mocha", "Catppuccin Mocha")),
                    ("gruvbox", ("Gruvbox", "Gruvbox")),
                    ("monokai", ("Monokai", "Monokai")),
                    ("github-dark", ("GitHub Dark", "GitHub Dark")),
                    ("solarized-dark", ("Solarized Dark", "Solarized Dark")),
                    ("solarized-light", ("Solarized Light", "Solarized Light")),
                    ("github-light", ("GitHub Light", "GitHub Light")),
                ],
            ),
            choice(
                "terminal.material",
                ("Behind the window", "Detrás de la ventana"),
                &[
                    ("acrylic", ("Blurred", "Desenfocado")),
                    ("transparent", ("Clear", "Nítido")),
                    ("solid", ("Nothing: opaque", "Nada: opaco")),
                ],
            ),
            percent("terminal.opacity", ("Opacity", "Opacidad")),
            font("terminal.font", ("Font", "Fuente")),
            half("terminal.font_size", ("Text size", "Tamaño del texto"), 8.0, 40.0),
            Item {
                path: "terminal.line_height",
                label: ("Space between lines", "Espacio entre líneas"),
                kind: Kind::Number { min: 1.0, max: 2.0, step: 0.05, unit: "" },
            },
            px("terminal.padding", ("Margin around the text", "Margen alrededor del texto"), 0.0, 60.0),
            choice(
                "terminal.cursor",
                ("Cursor", "Cursor"),
                &[("bar", ("Bar", "Barra")), ("block", ("Block", "Bloque")), ("underline", ("Underline", "Subrayado"))],
            ),
            switch("terminal.cursor_blink", ("The cursor blinks", "El cursor parpadea")),
            switch("terminal.smooth", ("The cursor and the text glide", "El cursor y el texto se deslizan")),
        ],
    },
    Section {
        title: ("Shell", "Intérprete"),
        items: &[
            choice(
                "terminal.shell",
                ("Program", "Programa"),
                &[
                    ("auto", ("PowerShell, the newest there is", "PowerShell, el más nuevo que haya")),
                    ("powershell", ("Windows PowerShell", "Windows PowerShell")),
                    ("wsl", ("Linux (WSL)", "Linux (WSL)")),
                    ("bash", ("Git Bash", "Git Bash")),
                    ("cmd", ("Command Prompt", "Símbolo del sistema")),
                    ("custom", ("Another one", "Otro")),
                ],
            ),
            Item { path: "terminal.command", label: ("Its command line", "Su línea de comandos"), kind: Kind::Text },
            switch("terminal.linux", ("PowerShell with the commands of Linux", "PowerShell con los comandos de Linux")),
            choice(
                "terminal.prompt",
                ("Prompt", "Indicador"),
                &[
                    ("linux", ("As in Linux: user@computer:~$", "Como en Linux: usuario@equipo:~$")),
                    ("short", ("Short: ~ ❯", "Corto: ~ ❯")),
                    ("own", ("Mine, from my profile", "El mío, el de mi perfil")),
                ],
            ),
            Item { path: "terminal.folder", label: ("Opens in", "Se abre en"), kind: Kind::Text },
        ],
    },
    Section {
        title: ("While you type", "Mientras escribes"),
        items: &[
            switch("terminal.suggestions", ("Suggest commands from the history", "Sugerir comandos del historial")),
            switch("terminal.marks", ("Mark how each command ended", "Marcar cómo acabó cada comando")),
            switch("terminal.copy_on_select", ("Selecting copies", "Seleccionar copia")),
            switch("terminal.confirm", ("Ask before pasting several lines, or closing something running", "Preguntar antes de pegar varias líneas o cerrar algo en marcha")),
            count("terminal.scrollback", ("Lines to remember", "Líneas que recuerda"), 100.0, 100000.0),
            switch("terminal.hotkey", ("Ctrl+Alt+T opens it from anywhere", "Ctrl+Alt+T la abre desde cualquier sitio")),
        ],
    },
];

pub const CONFIG_CAPTURE: &[Section] = &[
    Section {
        title: ("Pictures", "Imágenes"),
        items: &[
            choice(
                "capture.accept",
                ("Enter and double click", "Enter y doble clic"),
                &[
                    ("both", ("Copy and save", "Copian y guardan")),
                    ("copy", ("Only copy", "Solo copian")),
                    ("save", ("Only save", "Solo guardan")),
                ],
            ),
            switch("capture.at_once", ("Do it as soon as the area is chosen, without writing on it", "Hacerlo en cuanto se elige la zona, sin escribir encima")),
            switch("capture.print_screen", ("The Print Screen key opens it", "La tecla Impr Pant la abre")),
            switch("capture.pointer", ("Include the pointer", "Incluir el puntero")),
            switch("capture.last_area", ("Start with the area of the last time", "Empezar con la zona de la última vez")),
            switch("capture.magnifier", ("Magnifying glass while choosing", "Lupa mientras se elige")),
            percent("capture.shade", ("Darken what stays out", "Oscurecer lo que queda fuera")),
            switch("capture.notice", ("Show the result in a corner", "Mostrar el resultado en una esquina")),
        ],
    },
    Section {
        title: ("Picture files", "Archivos de imagen"),
        items: &[
            choice("capture.format", ("Format", "Formato"), &[("png", ("PNG: exact", "PNG: exacto")), ("jpg", ("JPG: smaller", "JPG: pesa menos"))]),
            Item {
                path: "capture.jpeg_quality",
                label: ("Quality of JPG", "Calidad de JPG"),
                kind: Kind::Number { min: 10.0, max: 100.0, step: 1.0, unit: "%" },
            },
            Item { path: "capture.name", label: ("Name, such as Screen %Y-%m-%d %H%M%S", "Nombre, como Pantalla %Y-%m-%d %H%M%S"), kind: Kind::Text },
            Item { path: "capture.folder", label: ("Folder", "Carpeta"), kind: Kind::Text },
        ],
    },
    Section {
        title: ("Quality of videos", "Calidad de los vídeos"),
        items: &[
            choice(
                "record.quality",
                ("Quality of the MP4", "Calidad del MP4"),
                &[
                    ("high", ("High: hardly anything is lost", "Alta: apenas se pierde nada")),
                    ("balanced", ("Balanced", "Equilibrada")),
                    ("small", ("Small: to send it", "Ligera: para enviarlo")),
                    ("tiny", ("Smallest", "Mínima: pesa lo menos posible")),
                    ("custom", ("My own", "La que yo diga")),
                ],
            ),
            Item {
                path: "record.loss",
                label: ("My own: from 10, the best, to 45", "La mía: de 10, la mejor, a 45"),
                kind: Kind::Number { min: 10.0, max: 45.0, step: 1.0, unit: "CRF" },
            },
            choice(
                "record.codec",
                ("Compression", "Compresión"),
                &[
                    ("h264", ("H.264: opens everywhere", "H.264: se abre en todas partes")),
                    ("h265", ("H.265: smaller, for recent devices", "H.265: pesa menos, para equipos recientes")),
                ],
            ),
            choice(
                "record.encoder",
                ("Compress with", "Comprimir con"),
                &[
                    ("auto", ("The graphics card, if it can", "La tarjeta gráfica, si puede")),
                    ("cpu", ("The processor", "El procesador")),
                ],
            ),
            choice(
                "record.fps",
                ("Frames per second", "Fotogramas por segundo"),
                &[("10", ("10", "10")), ("15", ("15", "15")), ("24", ("24", "24")), ("30", ("30", "30")), ("60", ("60", "60"))],
            ),
            choice(
                "record.size",
                ("Size", "Tamaño"),
                &[
                    ("original", ("As on screen", "Como en pantalla")),
                    ("1440", ("Up to 1440 lines", "Hasta 1440 líneas")),
                    ("1080", ("Up to 1080 lines", "Hasta 1080 líneas")),
                    ("720", ("Up to 720 lines", "Hasta 720 líneas")),
                ],
            ),
        ],
    },
    Section {
        title: ("Recording", "Grabación"),
        items: &[
            switch("record.sound", ("Sound of the computer", "Sonido del equipo")),
            switch("record.microphone", ("Microphone", "Micrófono")),
            switch("record.pointer", ("Include the pointer", "Incluir el puntero")),
            switch("record.clicks", ("Mark the clicks", "Marcar los clics")),
            choice(
                "record.countdown",
                ("Count down before starting", "Cuenta atrás antes de empezar"),
                &[
                    ("0", ("No", "No")),
                    ("3", ("3 seconds", "3 segundos")),
                    ("5", ("5 seconds", "5 segundos")),
                    ("10", ("10 seconds", "10 segundos")),
                ],
            ),
            Item { path: "record.folder", label: ("Folder", "Carpeta"), kind: Kind::Text },
        ],
    },
];

pub const CONFIG_PREVIEW: &[Section] = &[
    Section {
        title: ("Opening", "Abrir"),
        items: &[
            switch("preview.opens", ("Open PDFs and pictures in Preview", "Abrir los PDF y las imágenes en Preview")),
            switch("preview.space", ("The space bar shows what is chosen, without opening it", "La barra espaciadora muestra lo elegido, sin abrirlo")),
            switch("preview.remember", ("Go back to the page where each document was left", "Volver a la página donde se dejó cada documento")),
            switch("preview.folder", ("The arrows go through the pictures of the same folder", "Las flechas pasan por las imágenes de la misma carpeta")),
        ],
    },
    Section {
        title: ("Looking", "Ver"),
        items: &[
            choice(
                "preview.side",
                ("Side bar", "Barra lateral"),
                &[
                    ("auto", ("When there is more than one page", "Cuando hay más de una página")),
                    ("thumbs", ("Always the pages", "Siempre las páginas")),
                    ("outline", ("The table of contents, if there is one", "El índice, si lo tiene")),
                    ("hidden", ("Hidden", "Oculta")),
                ],
            ),
            choice(
                "preview.pages",
                ("Pages", "Páginas"),
                &[("continuous", ("One after the other", "Una tras otra")), ("single", ("One at a time", "De una en una")), ("double", ("Two at a time", "De dos en dos"))],
            ),
            choice(
                "preview.zoom",
                ("Size at first", "Tamaño al abrir"),
                &[
                    ("auto", ("The best for each one", "El mejor para cada uno")),
                    ("fit", ("The whole page", "La página entera")),
                    ("width", ("As wide as the window", "El ancho de la ventana")),
                    ("actual", ("Actual size", "Tamaño real")),
                ],
            ),
            Item { path: "preview.slideshow", label: ("Slideshow: how long each one lasts", "Presentación: lo que dura cada una"), kind: Kind::Number { min: 1.0, max: 60.0, step: 1.0, unit: "s" } },
        ],
    },
    Section {
        title: ("Text and files", "Texto y archivos"),
        items: &[
            switch("preview.read", ("Read the text of pictures and scanned pages", "Leer el texto de imágenes y páginas escaneadas")),
            Item { path: "preview.quality", label: ("Quality of the JPG files it saves", "Calidad de los JPG que guarda"), kind: Kind::Number { min: 30.0, max: 100.0, step: 1.0, unit: "%" } },
        ],
    },
];

pub const CONFIG_NOTES: &[Section] = &[
    Section {
        title: ("The list", "La lista"),
        items: &[
            choice(
                "notes.sort",
                ("Order", "Orden"),
                &[
                    ("changed", ("Last changed", "Última modificación")),
                    ("created", ("When they were made", "Cuándo se crearon")),
                    ("title", ("Title", "Título")),
                ],
            ),
            switch("notes.groups", ("In groups: today, yesterday, this week…", "En grupos: hoy, ayer, esta semana…")),
            switch("notes.gallery", ("As small pages, instead of a list", "Como páginas pequeñas, en vez de una lista")),
        ],
    },
    Section {
        title: ("Writing", "Escribir"),
        items: &[
            Item { path: "notes.size", label: ("Size of the text", "Tamaño del texto"), kind: Kind::Number { min: 11.0, max: 28.0, step: 1.0, unit: "px" } },
            switch("notes.sums", ("Work out what ends in an equals sign", "Calcular lo que termina en un signo igual")),
        ],
    },
    Section {
        title: ("Where they are", "Dónde están"),
        items: &[Item {
            path: "notes.folder",
            label: ("Folder; empty for that of Velora. In OneDrive they reach your other computers", "Carpeta; vacía para la de Velora. En OneDrive llegan a tus otros equipos"),
            kind: Kind::Text,
        }],
    },
];

pub const CONFIG_CAMERA: &[Section] = &[
    Section {
        title: ("Taking pictures", "Hacer fotos"),
        items: &[
            choice(
                "camera.timer",
                ("Wait before taking it", "Espera antes de hacerla"),
                &[
                    ("0", ("No", "No")),
                    ("2", ("2 seconds", "2 segundos")),
                    ("5", ("5 seconds", "5 segundos")),
                    ("10", ("10 seconds", "10 segundos")),
                ],
            ),
            choice(
                "camera.grid",
                ("Lines over the picture", "Líneas sobre la imagen"),
                &[
                    ("none", ("None", "Ninguna")),
                    ("thirds", ("Rule of thirds", "Regla de los tercios")),
                    ("golden", ("Golden ratio", "Proporción áurea")),
                    ("cross", ("Cross", "Cruz")),
                    ("square", ("Square", "Cuadrado")),
                ],
            ),
            switch("camera.mirror", ("See yourself as in a mirror", "Verte como en un espejo")),
            switch("camera.sound", ("Sound when it takes a picture", "Sonido al hacer una foto")),
            switch("camera.codes", ("Also read QR codes while taking pictures", "Leer también códigos QR al hacer fotos")),
            switch("camera.microphone", ("Videos with the sound of the microphone", "Vídeos con el sonido del micrófono")),
        ],
    },
    Section {
        title: ("Where they are kept", "Dónde se guardan"),
        items: &[Item { path: "camera.folder", label: ("Folder; empty for the camera roll of Windows", "Carpeta; vacía para el álbum de cámara de Windows"), kind: Kind::Text }],
    },
];

pub const CONFIG_MONITOR: &[Section] = &[Section {
    title: ("Monitor", "Monitor"),
    items: &[
        switch("monitor.all", ("Show the processes of everybody, not only mine", "Mostrar los procesos de todos, no solo los míos")),
        switch("monitor.group", ("Group them by application", "Agruparlos por aplicación")),
        choice(
            "monitor.interval",
            ("Look at everything every", "Mirarlo todo cada"),
            &[
                ("500", ("Half a second", "Medio segundo")),
                ("1000", ("Second", "Segundo")),
                ("2000", ("Two seconds", "Dos segundos")),
                ("5000", ("Five seconds", "Cinco segundos")),
            ],
        ),
        choice(
            "monitor.degrees",
            ("Temperatures in", "Temperaturas en"),
            &[("celsius", ("Celsius", "Celsius")), ("fahrenheit", ("Fahrenheit", "Fahrenheit"))],
        ),
        switch("monitor.confirm", ("Ask before forcing something to close", "Preguntar antes de forzar un cierre")),
    ],
}];

pub const CONFIG: &[&[Section]] = &[
    CONFIG_APPEARANCE,
    CONFIG_BAR,
    CONFIG_NOTIFICATIONS,
    CONFIG_DOCK,
    CONFIG_DESKTOP,
    CONFIG_SPACES,
    CONFIG_FILES,
    CONFIG_SEARCH,
    CONFIG_AI,
    CONFIG_KEYBOARD,
    CONFIG_TERMINAL,
    CONFIG_CAPTURE,
    CONFIG_PREVIEW,
    CONFIG_NOTES,
    CONFIG_CAMERA,
    CONFIG_MONITOR,
    CONFIG_UPDATES,
    CONFIG_SYSTEM,
];

pub fn find(pages: &[&[Section]], path: &str) -> Option<Item> {
    pages.iter().flat_map(|p| p.iter()).flat_map(|s| s.items).find(|i| i.path == path).copied()
}

impl Kind {
    /// The value adjusted to what this option accepts, or why it cannot be used.
    pub fn check(&self, value: &Value) -> Result<Value, String> {
        match self {
            Self::Number { min, max, .. } => {
                let n = value.as_f64().ok_or("expected a number")?;
                Ok(Value::from(n.clamp(*min, *max)))
            }
            Self::Switch => value.as_bool().map(Value::from).ok_or("expected true or false".into()),
            Self::Color => {
                let text = value.as_str().ok_or("expected a colour such as \"#4CC2FF\"")?;
                parse_paint(text).ok_or(format!("\"{text}\" is not a colour"))?;
                Ok(value.clone())
            }
            Self::Choice(options) => {
                let text = value.as_str().unwrap_or_default();
                if options.iter().any(|(id, _)| *id == text) {
                    return Ok(value.clone());
                }
                let ids: Vec<&str> = options.iter().map(|(id, _)| *id).collect();
                Err(format!("expected one of: {}", ids.join(", ")))
            }
            Self::Keyboards => {
                serde_json::from_value::<BTreeMap<String, KeyboardChoices>>(value.clone()).map_err(|e| e.to_string())?;
                Ok(value.clone())
            }
            Self::Font | Self::Text | Self::Theme | Self::Model(_) | Self::Wallpaper => {
                value.as_str().filter(|t| t.len() < 4000).map(Value::from).ok_or("expected text".into())
            }
        }
    }
}
