//! What Velora Settings has, page by page, and how to find anything in it. The search box looks here too, and Settings
//! opens at what was found.

use crate::i18n::{LANGUAGES, find, number};
use crate::theme::schema::{self, Kind, Scope, Section, Text, localized};
use crate::theme::simple::{self, Block};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub name: &'static str,
    pub title: Text,
    pub glyph: char,
    /// What else it is looked for by, in both languages.
    pub words: &'static str,
    pub config: &'static [Section],
    pub theme: &'static [Section],
    /// The same in a simple way, for those that are about how things look.
    pub simple: &'static [Block],
    /// Whether it has the settings of Windows instead of those of Velora.
    pub windows: bool,
    /// Names of what a page of Windows has. Settings finds out the rest when it opens.
    pub rows: &'static [Text],
}

const fn own(name: &'static str, title: Text, glyph: char) -> Page {
    Page { name, title, glyph, words: "", config: &[], theme: &[], simple: &[], windows: false, rows: &[] }
}

const fn windows(name: &'static str, title: Text, glyph: char) -> Page {
    Page { windows: true, ..own(name, title, glyph) }
}

/// Those of Windows first, and then those of Velora.
pub const PAGES: &[Page] = &[
    Page {
        words: "windows update velora driver history restart pause controladores historial reiniciar pausar versión version",
        config: schema::CONFIG_UPDATES,
        rows: &[
            ("History", "Historial"),
            ("How Windows updates itself", "Cómo se actualiza Windows"),
            ("Pause updates", "Pausar las actualizaciones"),
            ("I start using it at", "Empiezo a usarlo a las"),
            ("I stop using it at", "Dejo de usarlo a las"),
            ("Also update Office and other Microsoft products", "Actualizar también Office y otros productos de Microsoft"),
            ("When there is a new version", "Cuando haya una versión nueva"),
        ],
        ..windows("updates", ("Updates", "Actualizaciones"), '\u{E895}')
    },
    Page {
        words: "screen monitor resolution scale refresh rate hz brightness hdr orientation projector resolución escala frecuencia brillo orientación proyector duplicar extender",
        config: &[],
        rows: &[
            ("Brightness", "Brillo"),
            ("Size of text and applications", "Tamaño del texto y las aplicaciones"),
            ("Resolution", "Resolución"),
            ("Refresh rate", "Frecuencia"),
            ("Orientation", "Orientación"),
            ("Where it is from the main one", "Dónde está respecto a la principal"),
            ("Main screen", "Pantalla principal"),
            ("Several screens", "Varias pantallas"),
            ("HDR", "HDR"),
        ],
        ..windows("display", ("Display", "Pantalla"), '\u{E7F4}')
    },
    Page {
        words: "audio volume speakers headphones microphone output input mute volumen altavoces auriculares micrófono salida entrada silenciar",
        config: &[],
        rows: &[
            ("Volume", "Volumen"),
            ("Mute", "Silenciar"),
            ("Balance", "Balance"),
            ("Volume of each application", "Volumen de cada aplicación"),
            ("Sounds of Windows, formats and effects", "Sonidos de Windows, formatos y efectos"),
        ],
        ..windows("sound", ("Sound", "Sonido"), '\u{E767}')
    },
    Page {
        words: "wifi wi-fi wireless ethernet ip dns vpn proxy address gateway inalámbrica dirección puerta de enlace privada pública",
        config: &[],
        rows: &[
            ("Gateway", "Puerta de enlace"),
            ("Use a proxy", "Usar un proxy"),
            ("Address of a set-up script", "Dirección de un script de configuración"),
            ("Networks you trust", "Redes de confianza"),
            ("Forget the addresses of names", "Olvidar las direcciones de los nombres"),
            ("If something does not load", "Si algo no carga"),
            ("Wi-Fi", "Wi-Fi"),
            ("DNS", "DNS"),
            ("VPN", "VPN"),
            ("IPv4", "IPv4"),
            ("MAC", "MAC"),
        ],
        ..windows("network", ("Network and Internet", "Red e Internet"), '\u{E774}')
    },
    Page {
        words: "bluetooth mouse pointer wheel touchpad printer usb scroll ratón puntero rueda panel táctil impresora desplazamiento",
        config: &[],
        rows: &[
            ("Mouse", "Ratón"),
            ("Pointer speed", "Velocidad del puntero"),
            ("Go faster when moved quickly", "Ir más rápido al moverlo deprisa"),
            ("The main button is the right one", "El botón principal es el derecho"),
            ("Each turn of the wheel moves", "Cada giro de la rueda mueve"),
            ("The wheel moves the window under the pointer", "La rueda mueve la ventana bajo el puntero"),
            ("Time for a double click", "Tiempo para el doble clic"),
            ("Touchpad", "Panel táctil"),
            ("Tap to click", "Tocar para hacer clic"),
            ("Tap with two fingers for the other button", "Tocar con dos dedos para el otro botón"),
            ("Scroll with two fingers", "Desplazar con dos dedos"),
            ("Scroll the other way", "Desplazar al revés"),
            ("Pinch to zoom", "Pellizcar para ampliar"),
            ("Leave it on with a mouse", "Dejarlo activo con un ratón"),
            ("Add a printer", "Añadir una impresora"),
            ("Printers", "Impresoras"),
            ("Add a device", "Añadir un dispositivo"),
            ("Bluetooth", "Bluetooth"),
        ],
        ..windows("devices", ("Bluetooth and devices", "Bluetooth y dispositivos"), '\u{E702}')
    },
    Page {
        words: "battery sleep hibernate screen off plan performance lid batería suspender hibernar apagar pantalla rendimiento tapa",
        config: &[],
        rows: &[
            ("Battery", "Batería"),
            ("Performance", "Rendimiento"),
            ("Everything a plan has", "Todo lo que tiene un plan"),
            ("Turn off the screen after", "Apagar la pantalla después de"),
            ("Sleep after", "Suspender después de"),
            ("Hibernate after", "Hibernar después de"),
            ("The power button", "El botón de encendido"),
            ("Closing the lid", "Al cerrar la tapa"),
        ],
        ..windows("power", ("Power", "Energía"), '\u{E945}')
    },
    Page {
        words: "disk drive space free clean temporary recycle bin disco unidad espacio libre limpiar temporales papelera",
        config: &[],
        rows: &[
            ("Recycle Bin", "Papelera"),
            ("Files of Windows itself", "Archivos del propio Windows"),
            ("Clean on its own when space runs low", "Limpiar solo cuando falte espacio"),
            ("Disks", "Discos"),
            ("What can go", "Lo que sobra"),
        ],
        ..windows("storage", ("Storage", "Almacenamiento"), '\u{EDA2}')
    },
    Page {
        words: "clock time zone date format language region currency reloj hora zona horaria formato idioma región moneda",
        config: &[],
        rows: &[
            ("Keep it right on its own", "Mantenerlo en hora solo"),
            ("Time zone", "Zona horaria"),
            ("Change it on its own when travelling", "Cambiarla sola al viajar"),
            ("Region", "Región"),
            ("Dates", "Fechas"),
            ("The week begins on", "La semana empieza el"),
            ("Measures", "Medidas"),
            ("Decimals", "Decimales"),
            ("Currency", "Moneda"),
            ("How things are written", "Cómo se escriben las cosas"),
        ],
        ..windows("time", ("Date and region", "Fecha y región"), '\u{E823}')
    },
    Page {
        words: "uninstall installed programs startup default browser desinstalar instaladas programas inicio predeterminadas navegador",
        config: &[],
        rows: &[
            ("What opens each thing", "Con qué se abre cada cosa"),
            ("Start with Windows", "Se abren al iniciar sesión"),
            ("Web pages", "Páginas web"),
            ("Mail", "Correo"),
            ("PDF", "PDF"),
            ("Pictures (.jpg)", "Imágenes (.jpg)"),
            ("Pictures (.png)", "Imágenes (.png)"),
            ("Music (.mp3)", "Música (.mp3)"),
            ("Videos (.mp4)", "Vídeos (.mp4)"),
            ("Text (.txt)", "Texto (.txt)"),
            ("Archives (.zip)", "Archivos comprimidos (.zip)"),
        ],
        ..windows("apps", ("Applications", "Aplicaciones"), '\u{E71D}')
    },
    Page {
        words: "user password administrator family computer name usuario contraseña administrador familia nombre del equipo",
        config: &[],
        rows: &[
            ("Ask for the password when it wakes up", "Pedir la contraseña al despertar"),
            ("Change the password", "Cambiar la contraseña"),
            ("Add an account", "Añadir una cuenta"),
            ("Your password", "Tu contraseña"),
            ("This computer", "Este equipo"),
        ],
        ..windows("accounts", ("Accounts", "Cuentas"), '\u{E77B}')
    },
    Page {
        words: "antivirus defender firewall camera microphone location permissions scan cámara micrófono ubicación permisos análisis cortafuegos",
        config: &[],
        rows: &[
            ("Firewall", "Cortafuegos"),
            ("Asking before changing the computer", "Preguntar antes de cambiar el equipo"),
            ("Protection", "Protección"),
            ("What applications may use", "Qué pueden usar las aplicaciones"),
            ("What Windows does with what I do", "Qué hace Windows con lo que hago"),
            ("Location", "Ubicación"),
            ("Camera", "Cámara"),
            ("Microphone", "Micrófono"),
            ("Notifications", "Notificaciones"),
            ("Contacts", "Contactos"),
            ("Calendar", "Calendario"),
            ("Documents", "Documentos"),
            ("Pictures", "Imágenes"),
            ("Videos", "Vídeos"),
            ("Let applications tell me apart for their advertising", "Dejar que las aplicaciones me identifiquen para su publicidad"),
            ("Let Microsoft suggest things from how I use the computer", "Dejar que Microsoft sugiera cosas según cómo uso el equipo"),
            ("Remember what I copy", "Recordar lo que copio"),
        ],
        ..windows("security", ("Privacy and security", "Privacidad y seguridad"), '\u{E72E}')
    },
    Page {
        words: "contrast animation magnifier narrator sticky keys cursor pointer size mono contraste animación lupa narrador teclas especiales puntero tamaño",
        config: &[],
        rows: &[
            ("Seeing", "Vista"),
            ("High contrast", "Contraste alto"),
            ("Animations of windows", "Animaciones de las ventanas"),
            ("Size of the pointer", "Tamaño del puntero"),
            ("Width of the text cursor", "Grosor del cursor de texto"),
            ("Shadow under the pointer", "Sombra bajo el puntero"),
            ("Hearing", "Oído"),
            ("The same sound on both sides", "El mismo sonido por los dos lados"),
            ("Flash the window when there is a warning sound", "Hacer parpadear la ventana cuando suena un aviso"),
            ("Typing", "Escritura"),
            ("Sticky keys", "Teclas especiales"),
            ("Offer them when Shift is pressed five times", "Ofrecerlas al pulsar Mayús cinco veces"),
            ("Filter keys", "Teclas filtro"),
            ("Beep with Caps Lock and Num Lock", "Pitido con Bloq Mayús y Bloq Num"),
            ("Magnifier", "Lupa"),
            ("Narrator", "Narrador"),
            ("Keyboard on screen", "Teclado en pantalla"),
        ],
        ..windows("access", ("Accessibility", "Accesibilidad"), '\u{E776}')
    },
    Page {
        words: "control panel registry services device manager disk management event viewer task scheduler group policy panel de control registro servicios administrador de dispositivos discos eventos tareas directivas restaurar sistema",
        config: &[],
        rows: &[
            ("Control Panel", "Panel de control"),
            ("Device manager", "Administrador de dispositivos"),
            ("Disks and partitions", "Discos y particiones"),
            ("Services", "Servicios"),
            ("Task scheduler", "Programador de tareas"),
            ("Event viewer", "Visor de eventos"),
            ("Performance", "Rendimiento"),
            ("What this computer has", "Qué tiene este equipo"),
            ("DirectX and graphics", "DirectX y gráficos"),
            ("How Windows starts", "Cómo arranca Windows"),
            ("Registry", "Registro"),
            ("Group policy", "Directivas de grupo"),
            ("Local security", "Seguridad local"),
            ("Memory, effects and variables", "Memoria, efectos y variables"),
            ("Restore points", "Puntos de restauración"),
            ("Go back to a restore point", "Volver a un punto de restauración"),
            ("Remote desktop and assistance", "Escritorio remoto y asistencia"),
            ("Parts of Windows", "Características de Windows"),
            ("Programs and features", "Programas y características"),
            ("Accounts that sign in", "Cuentas que inician sesión"),
            ("Saved passwords", "Contraseñas guardadas"),
            ("Certificates", "Certificados"),
            ("Encrypted disks (BitLocker)", "Discos cifrados (BitLocker)"),
            ("Backups", "Copias de seguridad"),
            ("Mouse", "Ratón"),
            ("Keyboard", "Teclado"),
            ("Sound", "Sonido"),
            ("Network cards", "Tarjetas de red"),
            ("Internet options", "Opciones de Internet"),
            ("Power", "Energía"),
            ("Date and time", "Fecha y hora"),
            ("Region", "Región"),
            ("Colours of the screen", "Colores de la pantalla"),
            ("Letters of the screen", "Letras de la pantalla"),
            ("Fonts", "Fuentes"),
            ("Firewall", "Cortafuegos"),
            ("Game controllers", "Mandos de juego"),
        ],
        ..windows("advanced", ("Advanced", "Avanzado"), '\u{E90F}')
    },
    Page {
        words: "appearance dark mode light transparency personalize customize apariencia modo oscuro claro transparencia personalizar aspecto",
        config: schema::CONFIG_APPEARANCE,
        theme: &[],
        simple: simple::THEMES,
        ..own("themes", ("Themes", "Temas"), '\u{E771}')
    },
    Page {
        words: "accent font letter palette énfasis letra paleta tipografía",
        config: &[],
        theme: schema::THEME_COLORS,
        simple: simple::COLORS,
        ..own("colors", ("Colours and fonts", "Colores y fuentes"), '\u{E790}')
    },
    Page {
        words: "menu bar top clock tray icons barra superior de menús reloj bandeja iconos",
        config: schema::CONFIG_BAR,
        theme: schema::THEME_BAR,
        simple: simple::STATUS,
        ..own("bar", ("Status bar", "Barra de estado"), '\u{E8A0}')
    },
    Page {
        words: "do not disturb silence banners alerts no molestar silenciar avisos",
        config: schema::CONFIG_NOTIFICATIONS,
        theme: &[],
        simple: &[],
        ..own("notifications", ("Notifications", "Notificaciones"), '\u{EA8F}')
    },
    Page {
        words: "taskbar icons size barra de tareas iconos tamaño",
        config: schema::CONFIG_DOCK,
        theme: schema::THEME_DOCK,
        simple: simple::DOCKS,
        ..own("dock", ("Dock", "Dock"), '\u{E90E}')
    },
    Page {
        words: "wallpaper background icons alt+tab fondo de pantalla iconos",
        config: schema::CONFIG_DESKTOP,
        theme: schema::THEME_DESKTOP,
        simple: simple::DESKTOPS,
        ..own("desktop", ("Desktop", "Escritorio"), '\u{E7F4}')
    },
    Page {
        words: "virtual desktops tiling snap windows mission control escritorios virtuales mosaico ventanas centro de control",
        config: schema::CONFIG_SPACES,
        theme: &[],
        simple: simple::SPACES,
        ..own("spaces", ("Desktops and windows", "Escritorios y ventanas"), '\u{E7C4}')
    },
    Page {
        words: "explorer folders lists explorador carpetas listas",
        config: schema::CONFIG_FILES,
        theme: schema::THEME_FILES,
        simple: simple::FILES,
        ..own("files", ("Files and windows", "Archivos y ventanas"), '\u{E8B7}')
    },
    Page {
        words: "launcher spotlight applications start menu lanzador aplicaciones menú inicio",
        config: schema::CONFIG_SEARCH,
        theme: schema::THEME_SEARCH,
        simple: simple::SEARCHES,
        ..own("search", ("Search and applications", "Buscador y aplicaciones"), '\u{E721}')
    },
    Page {
        words: "claude codex gemini agent assistant agente asistente ia",
        config: schema::CONFIG_AI,
        theme: schema::THEME_AI,
        simple: &[],
        ..own("ai", ("Intelligence", "Inteligencia"), '\u{F4A5}')
    },
    Page {
        words: "shortcuts keys mac command layout atajos teclas distribución idioma",
        config: schema::CONFIG_KEYBOARD,
        theme: &[],
        simple: &[],
        ..own("keyboard", ("Keyboard", "Teclado"), '\u{E765}')
    },
    Page {
        words: "keys hotkeys keyboard combination customize atajos teclas combinación personalizar",
        config: schema::CONFIG_SHORTCUTS,
        theme: &[],
        simple: &[],
        ..own("shortcuts", ("Keyboard shortcuts", "Atajos de teclado"), '\u{E92E}')
    },
    Page {
        words: "console shell powershell bash colors consola intérprete colores",
        config: schema::CONFIG_TERMINAL,
        theme: schema::THEME_TERMINAL,
        simple: simple::TERMINALS,
        ..own("terminal", ("Terminal", "Terminal"), '\u{E756}')
    },
    Page {
        words: "screenshot screen recording video print screen captura pantalla grabar vídeo imprimir",
        config: schema::CONFIG_CAPTURE,
        theme: &[],
        simple: &[],
        ..own("capture", ("Captures and videos", "Capturas y vídeos"), '\u{E722}')
    },
    Page {
        words: "pdf images quick look imágenes vista rápida",
        config: schema::CONFIG_PREVIEW,
        theme: &[],
        simple: &[],
        ..own("preview", ("Preview", "Preview"), '\u{E8FF}')
    },
    Page {
        words: "text notebook texto cuaderno",
        config: schema::CONFIG_NOTES,
        theme: &[],
        simple: &[],
        ..own("notes", ("Notes", "Notas"), '\u{E70B}')
    },
    Page {
        words: "photo webcam qr foto cámara web",
        config: schema::CONFIG_CAMERA,
        theme: &[],
        simple: &[],
        ..own("camera", ("Camera", "Cámara"), '\u{E960}')
    },
    Page {
        words: "task manager processes cpu memory temperature administrador de tareas procesos memoria temperatura",
        config: schema::CONFIG_MONITOR,
        theme: schema::THEME_MONITOR,
        simple: &[],
        ..own("monitor", ("Monitor", "Monitor"), '\u{E9D9}')
    },
    Page {
        words: "language start windows key errors reports general idioma inicio tecla informes fallos errores",
        config: schema::CONFIG_SYSTEM,
        theme: &[],
        simple: &[],
        ..own("system", ("System", "Sistema"), '\u{E770}')
    },
    Page {
        words: "version licence computer specifications versión licencia equipo especificaciones introducción",
        config: &[],
        theme: &[],
        simple: &[],
        ..own("about", ("About", "Acerca de"), '\u{E946}')
    },
];

/// Something that can be found, and how to get there.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub page: &'static str,
    /// What to look for in the page: empty for the page itself, or a kind and a name.
    pub target: String,
    pub title: &'static str,
    /// Where it is.
    pub place: String,
    pub glyph: char,
    /// Everything it can be found by, besides its title.
    pub words: String,
}

pub const OPTION: &str = "option:";
pub const LOOK: &str = "look:";
pub const SIMPLE: &str = "simple:";
pub const SECTION: &str = "section:";
pub const ROW: &str = "row:";

/// How an option is called from outside.
pub fn target_of(scope: Scope, path: &str) -> String {
    format!("{}{path}", if scope == Scope::Config { OPTION } else { LOOK })
}

/// All there is, in the current language, and always in the same order.
pub fn entries() -> &'static [Entry] {
    static ALL: [OnceLock<Vec<Entry>>; LANGUAGES.len()] = [const { OnceLock::new() }; LANGUAGES.len()];
    ALL[number()].get_or_init(|| PAGES.iter().flat_map(of_page).collect())
}

fn of_page(page: &Page) -> Vec<Entry> {
    let title = localized(page.title);
    let whole = if page.windows { "Windows" } else { "Velora" };
    let entry = |target: String, name: Text, place: String, words: String| Entry { page: page.name, target, title: localized(name), place, glyph: page.glyph, words };
    let both = |t: Text| format!("{} {} {}", t.0, t.1, find(t.0, t.1).unwrap_or_default());
    let about = format!("{} {}", both(page.title), page.words);
    let mut out = vec![entry(String::new(), page.title, whole.into(), about.clone())];
    for block in page.simple {
        for one in block.items {
            // Those that are an option as it is come below, with the others.
            if one.item().is_none() {
                let words = format!("{} {} {} {}", both(one.label), both(one.detail), both(block.title), both(page.title));
                out.push(entry(format!("{SIMPLE}{}", one.id), one.label, format!("{title} › {}", localized(block.title)), words));
            }
        }
    }
    for (scope, sections) in [(Scope::Config, page.config), (Scope::Theme, page.theme)] {
        for section in sections {
            let place = localized(section.title);
            let target = format!("{SECTION}{}", section.title.0);
            // The behaviour of something and how it looks may have the same title.
            if section.items.len() > 1 && section.title.0 != page.title.0 && out.iter().all(|e| e.target != target) {
                out.push(entry(target, section.title, title.into(), format!("{} {}", both(section.title), both(page.title))));
            }
            for item in section.items {
                let mut words = format!("{} {} {} {}", both(item.label), item.path, both(section.title), both(page.title));
                if let Kind::Choice(options) = item.kind {
                    options.iter().for_each(|(_, name)| words += &format!(" {}", both(*name)));
                }
                out.push(entry(target_of(scope, item.path), item.label, format!("{title} › {place}"), words));
            }
        }
    }
    for row in page.rows {
        out.push(entry(format!("{ROW}{}", row.0), *row, format!("{title} › Windows"), format!("{} {about}", both(*row))));
    }
    out
}

/// The name of a row of Windows, in the current language, from what [`Entry::target`] has.
pub fn row_title(page: &str, name: &str) -> Option<&'static str> {
    let page = PAGES.iter().find(|p| p.name == page)?;
    page.rows.iter().find(|r| r.0 == name).map(|r| localized(*r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_thing_is_found_once() {
        let all = entries();
        for (i, one) in all.iter().enumerate() {
            assert!(!one.title.is_empty(), "{one:?}");
            assert!(all[..i].iter().all(|o| (o.page, &o.target) != (one.page, &one.target)), "{one:?}");
        }
        assert!(all.len() > 400);
    }

    /// An option that is in no page could only be changed by hand.
    #[test]
    fn every_option_is_in_a_page() {
        let all = entries();
        for (scope, pages) in [(Scope::Config, schema::CONFIG), (Scope::Theme, schema::THEME)] {
            for item in pages.iter().flat_map(|p| p.iter()).flat_map(|s| s.items) {
                let target = target_of(scope, item.path);
                assert!(all.iter().any(|e| e.target == target), "{target}");
            }
        }
    }

    #[test]
    fn rows_of_windows_have_their_name() {
        assert!(row_title("display", "Resolution").is_some());
        assert_eq!(row_title("display", "Nothing like this"), None);
    }
}
