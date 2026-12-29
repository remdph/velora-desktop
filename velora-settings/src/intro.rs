//! What a new user sees first: choosing how Velora looks, and then what there is and how to use it, in four pages.

use crate::pages::theme_picture;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::anim::{Clock, Glide};
use velora_core::config::{self, Config};
use velora_core::gfx::{self, Bitmap, Canvas, Font, Gfx, RectF, Surface, rect};
use velora_core::i18n::tr;
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::shell::images;
use velora_core::theme::{self, Theme};
use velora_core::ui::{Align, Event, Fonts, Ui, height, id, inset, width};
use velora_core::win::*;
use velora_core::{components, fade, ipc, log};
use velora_keyboard::devices;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow, ScreenToClient, ValidateRect,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

/// Starts with "Velora." because it is part of the desktop, and not one more application in the Dock.
pub const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("Velora.Intro.Dev") } else { w!("Velora.Intro") };

/// Device-independent pixels.
const SIZE: (f32, f32) = (980.0, 690.0);
const MARGIN: f32 = 44.0;
const TOP: f32 = 118.0;
const FOOT: f32 = 78.0;
const PAGES: usize = 4;

type Text = (&'static str, &'static str);

/// Something there is, and how to use it.
struct Card {
    /// A symbol, or the identifier of an application of Velora.
    icon: Icon,
    title: Text,
    text: Text,
    /// The keys, with the shortcuts of Windows and with those of macOS. A space goes between keys.
    keys: Text,
}

enum Icon {
    Glyph(char),
    App(&'static str),
}

const fn card(glyph: char, title: Text, text: Text, keys: Text) -> Card {
    Card { icon: Icon::Glyph(glyph), title, text, keys }
}

const fn app(id: &'static str, title: Text, text: Text, keys: Text) -> Card {
    Card { icon: Icon::App(id), title, text, keys }
}

const TITLES: [(Text, Text); PAGES] = [
    (
        ("Welcome to Velora", "Te damos la bienvenida a Velora"),
        ("First, choose how it looks. You can change it later in Settings.", "Primero, elige cómo se ve. Puedes cambiarlo después en Configuración."),
    ),
    (
        ("Your desktop", "Tu escritorio"),
        ("A bar at the top, a Dock at the bottom, and everything else a key away.", "Una barra arriba, un Dock abajo y lo demás a una tecla."),
    ),
    (
        ("Windows and desktops", "Ventanas y escritorios"),
        ("Go from one to another with the keyboard or with the mouse.", "Pasa de unos a otros con el teclado o con el ratón."),
    ),
    (
        ("Apps that come with it", "Las aplicaciones que incluye"),
        ("They share the look of the desktop. All of them are in the launcher.", "Comparten el aspecto del escritorio. Están todas en el lanzador."),
    ),
];

const DESKTOP: &[Card] = &[
    card(
        '\u{E90E}',
        ("Status bar", "Barra de estado"),
        (
            "The app in front, and the sound, network, Bluetooth, battery and keyboard. Click one to open its panel. The small arrow hides the icons of other programs.",
            "La aplicación de delante, y el sonido, la red, Bluetooth, la batería y el teclado. Un clic en cada uno abre su panel. La flecha pequeña esconde los iconos de otros programas.",
        ),
        ("", ""),
    ),
    card(
        '\u{E75B}',
        ("Dock", "Dock"),
        (
            "Your apps, Downloads and the recycle bin. Drag them to change their order, right-click for more, and rest the mouse on one to see its windows.",
            "Tus aplicaciones, Descargas y la papelera. Arrástralas para ordenarlas, usa el clic derecho para ver más y deja el ratón encima de una para ver sus ventanas.",
        ),
        ("", ""),
    ),
    card(
        '\u{E721}',
        ("Search", "Buscador"),
        (
            "Finds apps and files, calculates and converts units. Press Tab in it to ask an AI agent.",
            "Encuentra aplicaciones y archivos, calcula y convierte unidades. Con Tab le preguntas a un agente de IA.",
        ),
        ("Win Space", "Cmd Space"),
    ),
    card(
        '\u{E71D}',
        ("Launcher", "Lanzador"),
        (
            "Every app you have, sorted by kind. It is also the first icon of the Dock.",
            "Todas tus aplicaciones, ordenadas por tipo. También es el primer icono del Dock.",
        ),
        ("Win", "Cmd"),
    ),
    card(
        '\u{E787}',
        ("Clock and notifications", "Reloj y notificaciones"),
        (
            "What programs tell appears under the clock for a moment. Click the clock to see the calendar and all of it, and the bell to silence it.",
            "Lo que avisan los programas aparece un momento bajo el reloj. Haz clic en él para ver el calendario y todos los avisos, y en la campana para silenciarlos.",
        ),
        ("", ""),
    ),
    card(
        '\u{E78B}',
        ("Out of the way", "Todo a un lado"),
        (
            "The thin strip at the right end of the bar hides every window. Press it again and they come back.",
            "La franja fina del extremo derecho de la barra esconde todas las ventanas. Púlsala otra vez y vuelven.",
        ),
        ("", ""),
    ),
];

const WINDOWS: &[Card] = &[
    card(
        '\u{E7C4}',
        ("Everything at once", "Todo a la vista"),
        (
            "All your windows and desktops. Drag a window onto one of the desktops to send it there.",
            "Todas tus ventanas y escritorios. Arrastra una ventana a uno de los escritorios para enviarla allí.",
        ),
        ("Win Tab", "Ctrl ↑"),
    ),
    card(
        '\u{E8A7}',
        ("Several desktops", "Varios escritorios"),
        (
            "Each one has its own windows. These keys go to the next one, and with ← to the one before.",
            "Cada uno tiene sus ventanas. Estas teclas llevan al siguiente, y con ← al anterior.",
        ),
        ("Ctrl Win →", "Cmd Shift →"),
    ),
    card(
        '\u{E76C}',
        ("Take a window with you", "Llévate una ventana"),
        (
            "Hold it against the edge of the screen for a moment, and it goes with you to the next desktop.",
            "Sostenla un momento contra el borde de la pantalla y pasa contigo al escritorio siguiente.",
        ),
        ("", ""),
    ),
    card(
        '\u{F57E}',
        ("Side by side", "Una al lado de otra"),
        (
            "Drag a window to a side for half of the screen, to a corner for a quarter, or to the top for more layouts.",
            "Arrastra una ventana a un lado para que ocupe media pantalla, a una esquina para un cuarto, o arriba para más formas.",
        ),
        ("Ctrl Alt →", "Ctrl Alt →"),
    ),
    card(
        '\u{E8AB}',
        ("From app to app", "De una aplicación a otra"),
        (
            "One icon for each app. Keep the first key down and press ↓ to see the windows of the chosen one.",
            "Un icono por aplicación. Sin soltar la primera tecla, pulsa ↓ para ver las ventanas de la elegida.",
        ),
        ("Alt Tab", "Cmd Tab"),
    ),
    card(
        '\u{E8A9}',
        ("The windows of one app", "Las ventanas de una aplicación"),
        (
            "Goes through them one by one, with the key above Tab. Keep it down to see them all.",
            "Las recorre una a una, con la tecla que está sobre Tab. Mantenla para verlas todas.",
        ),
        ("Alt `", "Cmd `"),
    ),
];

const APPS: &[Card] = &[
    app(
        "velora:files",
        ("Files", "Files"),
        ("Folders in tabs, with your usual right-click menu.", "Carpetas en pestañas, con tu menú de clic derecho de siempre."),
        ("Win E", ""),
    ),
    app(
        "velora:terminal",
        ("Terminal", "Terminal"),
        ("PowerShell with the look of Linux, in tabs and panes.", "PowerShell con el aspecto de Linux, en pestañas y paneles."),
        ("Ctrl Alt T", "Ctrl Alt T"),
    ),
    app(
        "velora:preview",
        ("Preview", "Preview"),
        ("PDFs and pictures: read them, mark them, sign them.", "PDF e imágenes: para leerlos, marcarlos y firmarlos."),
        ("", ""),
    ),
    app(
        "velora:capture",
        ("Capture", "Capturas"),
        ("Pictures of the screen to draw on, and video.", "Imágenes de la pantalla para dibujar encima, y vídeo."),
        ("Win Shift S", "Cmd Shift 4"),
    ),
    app(
        "velora:monitor",
        ("Monitor", "Monitor"),
        ("What the processor, memory, graphics and disk are doing.", "Qué hacen el procesador, la memoria, la gráfica y el disco."),
        ("", "Cmd Alt Esc"),
    ),
    app(
        "velora:notes",
        ("Notes", "Notas"),
        ("Folders, checklists, tables and pictures, saved as you write.", "Carpetas, listas de tareas, tablas e imágenes, guardadas mientras escribes."),
        ("", ""),
    ),
    app(
        "velora:calculator",
        ("Calculator", "Calculadora"),
        ("Also for programmers, with graphs, dates, currencies and units.", "También para programadores, con gráficas, fechas, monedas y unidades."),
        ("", ""),
    ),
    app(
        "velora:camera",
        ("Camera", "Cámara"),
        ("Photos, videos and QR codes.", "Fotos, vídeos y códigos QR."),
        ("", ""),
    ),
    app(
        "velora:store",
        ("Store", "Store"),
        ("The apps of the Microsoft Store: find them, install them and keep them up to date.", "Las aplicaciones de la Microsoft Store: para buscarlas, instalarlas y tenerlas al día."),
        ("", ""),
    ),
    app(
        "velora:intelligence",
        ("Intelligence", "Inteligencia"),
        ("Tasks for the AI agents you have installed. Press Tab in the search.", "Tareas para los agentes de IA que tengas instalados. Pulsa Tab en el buscador."),
        ("", ""),
    ),
    app(
        "velora:settings",
        ("Settings", "Configuración"),
        ("Themes, keyboard and updates, and the settings of Windows.", "Temas, teclado y actualizaciones, y los ajustes de Windows."),
        ("", ""),
    ),
    card(
        '\u{E7F4}',
        ("Back to Windows", "Volver a Windows"),
        ("Goes to the desktop of Windows, and comes back, whenever you want.", "Va al escritorio de Windows, y vuelve, cuando quieras."),
        ("Ctrl Alt Shift V", "Ctrl Alt Shift V"),
    ),
];

struct View {
    gfx: Gfx,
    surface: Surface,
    theme: Theme,
    fonts: Fonts,
    title: Font,
    body: Font,
    symbols: Font,
    applied: Applied,
    icons: Vec<(&'static str, Option<Bitmap>)>,
    looks: Vec<(String, String, Theme)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Go(usize),
    Close,
    Theme(usize),
    Follow(bool),
}

struct Intro {
    hwnd: HWND,
    scale: f32,
    size: (f32, f32),
    material: Material,
    view: RefCell<Option<View>>,
    /// Whether the keys are those of macOS.
    mac: Cell<bool>,
    follows: Cell<bool>,
    page: Cell<usize>,
    /// Where it is on its way to the page.
    at: Cell<f32>,
    glide: Glide,
    clock: Clock,
    pointer: Cell<(f32, f32)>,
    active: Cell<Option<u64>>,
    leaving: Cell<bool>,
}

thread_local! {
    static INTRO: RefCell<Option<Rc<Intro>>> = const { RefCell::new(None) };
}

/// Shows it, and returns when the user has closed it.
pub fn run() {
    if let Err(e) = open() {
        return log!("introduction: {e}");
    }
    run_message_loop();
    INTRO.set(None);
}

fn open() -> Result<()> {
    register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
    let monitor = unsafe { MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
    let (mut dpi, mut same) = (96, 96);
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same) };
    let room = info.rcWork;
    // On a small screen, smaller rather than cut.
    let fits = ((room.right - room.left) as f32 * 0.94 / SIZE.0).min((room.bottom - room.top) as f32 * 0.94 / SIZE.1);
    let scale = (dpi as f32 / 96.0).min(fits);
    let (w, h) = ((SIZE.0 * scale).round(), (SIZE.1 * scale).round());
    let (left, top) = ((room.left + room.right - w as i32) / 2, (room.top + room.bottom - h as i32) / 2);
    let area = RECT { left, top, right: left + w as i32, bottom: top + h as i32 };
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
    let hwnd = create_window(CLASS, tr("Welcome to Velora", "Te damos la bienvenida a Velora"), ex, WS_POPUP, area, None)?;
    let intro = Rc::new(Intro {
        hwnd,
        scale,
        size: (w, h),
        material: Material::new(hwnd),
        view: RefCell::default(),
        mac: Cell::default(),
        follows: Cell::default(),
        page: Cell::default(),
        at: Cell::default(),
        glide: Glide::default(),
        clock: Clock::default(),
        pointer: Cell::new((-1.0, -1.0)),
        active: Cell::default(),
        leaving: Cell::default(),
    });
    intro.build()?;
    INTRO.set(Some(intro.clone()));
    intro.paint();
    unsafe {
        fade::appear(hwnd, (0, (10.0 * scale) as i32));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

impl Intro {
    /// Everything that depends on the theme.
    fn build(&self) -> Result<()> {
        let config = Config::load();
        self.mac.set(match config.keyboard.shortcuts.as_str() {
            "macos" => true,
            "windows" => false,
            _ => devices::connected().iter().any(|k| devices::is_apple(&k.key)),
        });
        self.follows.set(config.appearance.theme == theme::AUTO);
        let theme = Theme::load(theme::Surface::System);
        let s = self.scale;
        let old = self.view.take();
        let (gfx, surface, icons, looks) = match old {
            Some(v) => (v.gfx, v.surface, v.icons, v.looks),
            None => {
                let gfx = Gfx::new()?;
                let surface = Surface::new(&gfx, self.hwnd, self.size.0 as u32, self.size.1 as u32, true)?;
                let picture = |id: &'static str| {
                    let path = components::find(id)?.path()?;
                    let pixels = images::named_icon(&gfx.wic, &path.to_string_lossy(), (44.0 * s).round() as u32);
                    pixels.and_then(|p| gfx.bitmap(&p)).inspect_err(|e| log!("icon of {id}: {e}")).ok()
                };
                let ids = APPS.iter().filter_map(|c| if let Icon::App(id) = c.icon { Some(id) } else { None });
                let icons = ids.map(|id| (id, picture(id))).collect();
                let all = theme::list().into_iter().filter(|(id, _)| theme::is_built_in(id));
                let mut looks: Vec<_> = all.map(|(id, name)| { let look = Theme::prepare(&id, true); (id, name, look) }).collect();
                // The dark ones first. Among them, the order they come in.
                looks.sort_by_key(|(_, _, look)| !look.dark);
                (gfx, surface, icons, looks)
            }
        };
        let applied = self.material.apply(&theme, &theme.menu.material, Shape::Floating(theme.menu.radius), s);
        self.material.resize(self.size.0, self.size.1);
        let fonts = Fonts::new(&gfx, &theme, s)?;
        let title = gfx.font(&theme.fonts.text, 28.0 * s, gfx::SEMIBOLD)?;
        let body = gfx.reading_font(&theme.fonts.text, 13.0 * s, gfx::REGULAR, 1.42)?;
        let symbols = gfx.font(&theme.fonts.icons, 21.0 * s, gfx::REGULAR)?;
        self.view.replace(Some(View { gfx, surface, theme, fonts, title, body, symbols, applied, icons, looks }));
        Ok(())
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn paint(&self) {
        let elapsed = self.clock.frame();
        let goal = self.page.get() as f32;
        self.at.set(if fade::wanted() { self.glide.go(self.at.get(), goal, elapsed, 14.0, 0.0008) } else { goal });
        let view = self.view.borrow();
        let Some(view) = view.as_ref() else { return };
        let drawn = view.surface.draw(|c| {
            view.applied.draw(c, self.size.0, self.size.1);
            self.pass(view, Some(c), Event::None);
            Ok(())
        });
        if let Err(e) = drawn {
            log!("introduction: {e}");
        }
        let moving = self.at.get() != goal || velora_core::ui::restless();
        self.clock.keep(moving);
        if moving {
            self.invalidate();
        }
    }

    fn pass(&self, view: &View, canvas: Option<&Canvas>, event: Event) -> Option<Action> {
        let s = self.scale;
        let (w, h) = self.size;
        let mut ui = Ui {
            gfx: &view.gfx,
            t: &view.theme,
            fonts: &view.fonts,
            s,
            canvas,
            pointer: self.pointer.get(),
            event,
            active: &self.active,
            clip: rect(0.0, 0.0, w, h),
        };
        let mut asked = self.footer(&ui);
        ui.clip = rect(0.0, 0.0, w, h - FOOT * s);
        for page in 0..PAGES {
            let aside = ((page as f32 - self.at.get()) * w).round();
            // The one that comes and the one that goes. Only a page at rest listens.
            if aside.abs() < w && (canvas.is_some() || aside == 0.0) {
                asked = self.page(view, &ui, page, aside).or(asked);
            }
        }
        asked
    }

    fn page(&self, view: &View, ui: &Ui, page: usize, aside: f32) -> Option<Action> {
        let s = self.scale;
        let colors = &ui.t.colors;
        // Further away, fainter: what leaves does not get in the way of what comes.
        let near = 1.0 - (aside / self.size.0).abs();
        let (title, text) = TITLES[page];
        let line = |top: f32, tall: f32| rect(MARGIN * s + aside, top * s, self.size.0 - 2.0 * MARGIN * s, tall * s);
        ui.text(tr(title.0, title.1), &view.title, line(30.0, 40.0), colors.text.faded(near), Align::Left);
        ui.text(tr(text.0, text.1), &ui.fonts.text, line(70.0, 26.0), colors.text_secondary.faded(near), Align::Left);
        let area = rect(MARGIN * s + aside, TOP * s, self.size.0 - 2.0 * MARGIN * s, self.size.1 - (TOP + FOOT + 6.0) * s);
        match page {
            0 => return self.looks(view, ui, area),
            1 => self.cards(view, ui, area, DESKTOP, 3),
            2 => self.cards(view, ui, area, WINDOWS, 3),
            _ => self.cards(view, ui, area, APPS, 4),
        }
        None
    }

    fn looks(&self, view: &View, ui: &Ui, area: RectF) -> Option<Action> {
        const COLUMNS: usize = 4;
        let s = self.scale;
        let colors = &ui.t.colors;
        let mut asked = None;
        // In the line of the subtitle, at the other end.
        let label = tr("Light or dark, as Windows", "Claro u oscuro, como Windows");
        let (right, middle) = (area.right, 83.0 * s);
        let text = RectF { left: area.left, top: middle - 13.0 * s, right: right - 52.0 * s, bottom: middle + 13.0 * s };
        ui.text(label, &ui.fonts.text, text, colors.text, Align::Right);
        if let Some(on) = ui.switch(id("follow"), self.follows.get(), right, middle) {
            asked = Some(Action::Follow(on));
        }
        let gap = 14.0 * s;
        let rows = view.looks.len().div_ceil(COLUMNS).max(1);
        let cw = ((width(&area) - gap * (COLUMNS - 1) as f32) / COLUMNS as f32).floor();
        let ch = ((height(&area) - gap * (rows - 1) as f32) / rows as f32).floor();
        for (i, (theme_id, name, look)) in view.looks.iter().enumerate() {
            let (column, row) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
            let r = rect(area.left + column * (cw + gap), area.top + row * (ch + gap), cw, ch);
            let touch = ui.touch(id(("look", i)), r);
            let current = *theme_id == view.theme.id;
            ui.fill(r, 8.0, ui.t.window.layer);
            theme_picture(ui, look, RectF { bottom: r.bottom - 32.0 * s, ..inset(r, 5.0 * s, 5.0 * s) });
            let line = if current { colors.accent } else if touch.hover { colors.text_secondary } else { colors.stroke };
            for i in 0..if current { 2 } else { 1 } {
                ui.stroke(inset(r, i as f32, i as f32), 8.0, line);
            }
            let words = RectF { left: r.left + 12.0 * s, top: r.bottom - 31.0 * s, right: r.right - 34.0 * s, bottom: r.bottom - 3.0 * s };
            ui.text(name, if current { &ui.fonts.strong } else { &ui.fonts.text }, words, colors.text, Align::Left);
            if current {
                ui.glyph('\u{E73E}', RectF { left: r.right - 32.0 * s, right: r.right - 8.0 * s, ..words }, colors.accent);
            }
            if touch.clicked {
                asked = Some(Action::Theme(i));
            }
        }
        asked
    }

    fn cards(&self, view: &View, ui: &Ui, area: RectF, cards: &[Card], columns: usize) {
        let s = self.scale;
        let colors = &ui.t.colors;
        let gap = 14.0 * s;
        let rows = cards.len().div_ceil(columns);
        let cw = ((width(&area) - gap * (columns - 1) as f32) / columns as f32).floor();
        let ch = ((height(&area) - gap * (rows - 1) as f32) / rows as f32).floor();
        for (i, card) in cards.iter().enumerate() {
            let r = rect(area.left + (i % columns) as f32 * (cw + gap), area.top + (i / columns) as f32 * (ch + gap), cw, ch);
            ui.fill(r, 8.0, ui.t.window.layer);
            ui.stroke(r, 8.0, colors.stroke);
            let inner = inset(r, 18.0 * s, 18.0 * s);
            let tile = rect(inner.left, inner.top, 44.0 * s, 44.0 * s);
            match card.icon {
                Icon::Glyph(glyph) => {
                    ui.fill(tile, 10.0, colors.accent.faded(0.16));
                    ui.text(&glyph.to_string(), &view.symbols, tile, colors.accent, Align::Center);
                }
                Icon::App(name) => {
                    let picture = view.icons.iter().find(|(id, _)| *id == name).and_then(|(_, b)| b.as_ref());
                    if let (Some(c), Some(picture)) = (ui.canvas, picture) {
                        c.image(picture, tile, 1.0);
                    }
                }
            }
            let title = RectF { top: tile.bottom + 10.0 * s, bottom: tile.bottom + 36.0 * s, ..inner };
            ui.text(tr(card.title.0, card.title.1), &ui.fonts.strong, title, colors.text, Align::Left);
            let keys = if self.mac.get() { card.keys.1 } else { card.keys.0 };
            let text = RectF { top: title.bottom + 2.0 * s, bottom: inner.bottom - if keys.is_empty() { 0.0 } else { 32.0 * s }, ..inner };
            ui.text(tr(card.text.0, card.text.1), &view.body, text, colors.text_secondary, Align::Left);
            self.keys(ui, keys, inner.left, inner.bottom);
        }
    }

    fn keys(&self, ui: &Ui, keys: &str, left: f32, bottom: f32) {
        let s = self.scale;
        let mut x = left;
        for key in keys.split_whitespace() {
            let name = match key {
                "Space" => tr("Space", "Espacio"),
                "Shift" => tr("Shift", "Mayús"),
                "Alt" if self.mac.get() => "Option",
                key => key,
            };
            let w = (ui.measure(name, &ui.fonts.small) + 14.0 * s).max(26.0 * s).round();
            let r = rect(x, bottom - 26.0 * s, w, 26.0 * s);
            ui.fill(r, 5.0, ui.t.window.control);
            ui.stroke(r, 5.0, ui.t.colors.stroke);
            ui.text(name, &ui.fonts.small, r, ui.t.colors.text, Align::Center);
            x += w + 5.0 * s;
        }
    }

    fn footer(&self, ui: &Ui) -> Option<Action> {
        let s = self.scale;
        let (w, h) = self.size;
        let colors = &ui.t.colors;
        let page = self.page.get();
        let mut asked = None;
        let top = h - 56.0 * s;
        let last = page == PAGES - 1;
        let next = if last { tr("Start using Velora", "Empezar a usar Velora") } else { tr("Next", "Siguiente") };
        let nw = (ui.button_width(next) + 20.0 * s).max(110.0 * s);
        if ui.button(id("next"), next, rect(w - MARGIN * s - nw, top, nw, 34.0 * s), true) {
            asked = Some(if last { Action::Close } else { Action::Go(page + 1) });
        }
        let back = if page == 0 { tr("Skip", "Saltar") } else { tr("Back", "Atrás") };
        let bw = (ui.button_width(back) + 20.0 * s).max(90.0 * s);
        if ui.button(id("back"), back, rect(MARGIN * s, top, bw, 34.0 * s), false) {
            asked = Some(if page == 0 { Action::Close } else { Action::Go(page - 1) });
        }
        // One dot for each page. That of the current one is longer, and the length moves with the page.
        let (dot, gap) = (8.0 * s, 8.0 * s);
        let near = |i: usize| (1.0 - (self.at.get() - i as f32).abs()).max(0.0);
        let long = |i: usize| dot + near(i) * 16.0 * s;
        let mut x = (w - (0..PAGES).map(long).sum::<f32>() - gap * (PAGES - 1) as f32) / 2.0;
        for i in 0..PAGES {
            let r = rect(x, top + 13.0 * s, long(i), dot);
            ui.fill(r, dot / s / 2.0, colors.text.faded(0.22));
            ui.fill(r, dot / s / 2.0, colors.accent.faded(near(i)));
            if ui.touch(id(("dot", i)), inset(r, -gap / 2.0, -10.0 * s)).clicked {
                asked = Some(Action::Go(i));
            }
            x += long(i) + gap;
        }
        asked
    }

    fn react(&self, event: Event) {
        let asked = self.view.borrow().as_ref().and_then(|view| self.pass(view, None, event));
        if event == Event::Release {
            self.active.set(None);
        }
        self.invalidate();
        if let Some(action) = asked {
            self.carry_out(action);
        }
    }

    fn carry_out(&self, action: Action) {
        match action {
            Action::Go(page) => {
                self.page.set(page.min(PAGES - 1));
                self.clock.wake();
                self.invalidate();
            }
            Action::Close => self.leave(),
            Action::Theme(i) => {
                let chosen = self.view.borrow().as_ref().and_then(|v| v.looks.get(i).map(|(id, ..)| id.clone()));
                if let Some(chosen) = chosen {
                    config::set("appearance.theme", json!(chosen));
                }
            }
            Action::Follow(on) => {
                let current = self.view.borrow().as_ref().map(|v| v.theme.id.clone()).unwrap_or_default();
                config::set("appearance.theme", if on { json!(theme::AUTO) } else { json!(current) });
            }
        }
    }

    fn leave(&self) {
        if !self.leaving.replace(true) {
            fade::vanish(self.hwnd);
        }
    }

    fn on_key(&self, key: VIRTUAL_KEY) {
        let page = self.page.get();
        match key {
            VK_ESCAPE => self.leave(),
            VK_RETURN if page == PAGES - 1 => self.leave(),
            VK_RETURN | VK_RIGHT | VK_NEXT => self.carry_out(Action::Go(page + 1)),
            VK_LEFT | VK_PRIOR => self.carry_out(Action::Go(page.saturating_sub(1))),
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(intro) = INTRO.with_borrow(|i| i.clone()) else { return DefWindowProcW(hwnd, msg, w, l) };
        let aim = || {
            let p = point_from(l);
            intro.pointer.set((p.x as f32, p.y as f32));
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                intro.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            // It can be moved from its title.
            WM_NCHITTEST => {
                let mut p = point_from(l);
                let _ = ScreenToClient(hwnd, &mut p);
                let s = intro.scale;
                let title = (p.y as f32) < 64.0 * s;
                return LRESULT(if title { HTCAPTION } else { HTCLIENT } as isize);
            }
            WM_MOUSEMOVE => {
                aim();
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                intro.react(if intro.active.get().is_some() { Event::Drag } else { Event::None });
            }
            WM_MOUSELEAVE => {
                intro.pointer.set((-1.0, -1.0));
                intro.invalidate();
            }
            WM_LBUTTONDOWN => {
                aim();
                SetCapture(hwnd);
                intro.react(Event::Press);
            }
            WM_LBUTTONUP => {
                aim();
                let _ = ReleaseCapture();
                intro.react(Event::Release);
            }
            WM_MOUSEWHEEL => {
                let page = intro.page.get();
                // One page for each movement of the hand, however fast the wheel is.
                if intro.at.get() == page as f32 {
                    intro.carry_out(Action::Go(if (w.0 >> 16) as i16 > 0 { page.saturating_sub(1) } else { page + 1 }));
                }
            }
            WM_KEYDOWN => intro.on_key(VIRTUAL_KEY(w.0 as u16)),
            WM_CLOSE => return DefWindowProcW(hwnd, msg, w, l),
            WM_DESTROY => PostQuitMessage(0),
            m if m == ipc::config_message() || (m == WM_SETTINGCHANGE && intro.follows.get()) => {
                if let Err(e) = intro.build() {
                    log!("introduction: {e}");
                }
                intro.invalidate();
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_said_in_both_languages() {
        for card in DESKTOP.iter().chain(WINDOWS).chain(APPS) {
            assert!(!card.title.0.is_empty() && !card.title.1.is_empty());
            assert!(!card.text.0.is_empty() && !card.text.1.is_empty() && card.text.0 != card.text.1, "{}", card.title.0);
        }
    }

    #[test]
    fn its_applications_exist() {
        for card in APPS {
            if let Icon::App(id) = card.icon {
                assert!(components::find(id).is_some(), "{id}");
            }
        }
    }
}
