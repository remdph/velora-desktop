//! The status bar at the top of every monitor.

use crate::calendar;
use crate::app::{self, Scene};
use crate::panel;
use crate::sysmenu;
use crate::popup::Spot;
use crate::tray::Click;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::anim::{Clock, Glide};
use velora_core::backdrop::Monitor;
use velora_core::config::BarOptions;
use velora_core::flyout::Flyout;
use velora_core::gfx::{self, Canvas, Font, RectF, Surface, contains, rect};
use velora_core::i18n::{fill, locale, tr};
use velora_core::ipc::{CaptureOrder, Recording, SpacesOrder};
use velora_core::log;
use velora_core::material::{self, Material, Shape};
use velora_core::menu::Menu;
use velora_core::process;
use velora_core::theme::{Color, IconStyle, Theme};
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Globalization::{
    DATE_LONGDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx, TIME_FORMAT_FLAGS, TIME_NOSECONDS,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow, ValidateRect};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Bar");

pub fn height_px(theme: &Theme, scale: f32) -> i32 {
    (theme.bar.height * scale).round() as i32
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    System,
    App,
    Tray(usize),
    /// Hides the icons of the other programs, or shows them again.
    Fold,
    /// The end of the bar, which shows the desktop.
    Desktop,
    Input,
    Network,
    Volume,
    Bluetooth,
    Battery,
    Spaces,
    /// Turns stage mode on and off.
    Stage,
    /// There is a new version of Velora.
    News,
    /// Nothing that programs tell appears.
    Muted,
    /// What is being recorded, which a click stops.
    Recording,
    Clock,
}

struct View {
    surface: Surface,
    text: Font,
    strong: Font,
    glyphs: Font,
    /// Letters of the language, inside their frame.
    badge: Font,
    /// For what should hardly be noticed.
    small: Font,
}

pub struct Bar {
    pub hwnd: HWND,
    tooltip: HWND,
    monitor: Monitor,
    material: Material,
    view: RefCell<Option<View>>,
    /// Height in pixels.
    height: Cell<i32>,
    /// Painted when the material is not translucent.
    background: Cell<Option<Color>>,
    zones: RefCell<Vec<(Zone, RectF)>>,
    hover: Cell<Option<Zone>>,
    pressed: Cell<Option<Zone>>,
    /// Whether the icons of the other programs are hidden, and how much of them is seen now, from 0 to 1.
    folded: Cell<bool>,
    unfolded: Cell<f32>,
    folding: Glide,
    clock: Clock,
    /// Whether it is behind everything, for a window that fills the monitor.
    aside: Cell<bool>,
}

/// Is there while the icons of the other programs are hidden, so that they stay so the next time.
fn fold_note() -> std::path::PathBuf {
    log::data_dir().join("bar-folded")
}

impl Bar {
    pub fn new(scene: &Scene, index: usize) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let monitor = scene.monitors[index];
        let area = RECT { bottom: monitor.rect.top + height_px(&scene.theme, monitor.scale), ..monitor.rect };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, "Velora Bar", ex, WS_POPUP, area, None)?;
        let tooltip = create_window(
            TOOLTIPS_CLASSW,
            "",
            WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            WS_POPUP | WINDOW_STYLE(TTS_NOPREFIX | TTS_ALWAYSTIP),
            RECT::default(),
            Some(hwnd),
        )?;
        let folded = fold_note().exists();
        let bar = Rc::new(Self {
            hwnd,
            tooltip,
            folded: Cell::new(folded),
            unfolded: Cell::new(if folded { 0.0 } else { 1.0 }),
            folding: Glide::default(),
            clock: Clock::default(),
            aside: Cell::new(false),
            monitor,
            material: Material::new(hwnd),
            view: RefCell::default(),
            height: Cell::new(height_px(&scene.theme, monitor.scale)),
            background: Cell::default(),
            zones: RefCell::default(),
            hover: Cell::default(),
            pressed: Cell::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(bar.clone()) as isize);
        }
        bar.tooltip_message(TTM_ADDTOOLW, "");
        bar.attach(scene)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(bar)
    }

    pub fn close(&self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }

    pub fn detach(&self) {
        self.view.replace(None);
    }

    pub fn attach(&self, scene: &Scene) -> Result<()> {
        self.detach();
        let (w, h) = (width(&self.monitor.rect), height_px(&scene.theme, self.monitor.scale));
        self.dress(scene, Surface::new(&scene.gfx, self.hwnd, w as u32, h as u32, true)?)
    }

    /// Follows changes in the theme, keeping the window.
    pub fn restyle(&self, scene: &Scene) -> Result<()> {
        let Some(view) = self.view.take() else { return self.attach(scene) };
        let (w, h) = (width(&self.monitor.rect), height_px(&scene.theme, self.monitor.scale));
        if self.height.get() != h {
            view.surface.resize(w as u32, h as u32)?;
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE;
            let _ = unsafe { SetWindowPos(self.hwnd, None, 0, 0, w, h, flags) };
        }
        self.dress(scene, view.surface)
    }

    fn dress(&self, scene: &Scene, surface: Surface) -> Result<()> {
        let s = self.monitor.scale;
        let theme = &scene.theme;
        let font = &theme.fonts.text;
        let strong = if theme.bar.bold_app_name { gfx::SEMIBOLD } else { gfx::REGULAR };
        self.height.set(height_px(theme, s));
        self.view.replace(Some(View {
            surface,
            text: scene.gfx.font(font, theme.bar.font_size * s, gfx::REGULAR)?,
            strong: scene.gfx.font(font, theme.bar.font_size * s, strong)?,
            glyphs: scene.gfx.font(&theme.fonts.icons, theme.bar.icons.status_size * s, gfx::REGULAR)?,
            badge: scene.gfx.font(font, theme.bar.icons.status_size * 0.68 * s, gfx::SEMIBOLD)?,
            small: scene.gfx.font(&theme.fonts.icons, theme.bar.icons.status_size * 0.6 * s, gfx::REGULAR)?,
        }));
        self.background.set(self.material.apply(theme, &theme.bar.material, Shape::Flat, s).background);
        let _ = unsafe { SetWindowTheme(self.tooltip, theme.tooltip_class(), None) };
        self.invalidate();
        Ok(())
    }

    pub fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn catch_up(&self) {
        let _ = unsafe { UpdateWindow(self.hwnd) };
    }

    /// Steps aside while a full-screen window covers this monitor.
    pub fn yield_to_fullscreen(&self, filled: &[RECT]) {
        let aside = filled.contains(&self.monitor.rect);
        let over = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) } as u32).contains(WS_EX_TOPMOST);
        // Coming to the front once more, it would cover the menu that a program has just opened.
        if self.aside.replace(aside) == aside && over != aside {
            return;
        }
        let order = if aside { HWND_BOTTOM } else { HWND_TOPMOST };
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(self.hwnd, Some(order), 0, 0, 0, 0, flags) };
    }

    // Painting.

    fn paint(&self) {
        let scene = app::app().scene();
        let result = match &*self.view.borrow() {
            Some(view) => view.surface.draw(|c| self.draw(c, view, &scene)),
            None => return,
        };
        if let Err(e) = result {
            log!("paint bar: {e}");
            app::app().device_lost();
        } else if self.unfolded.get() != self.wanted_fold() {
            self.invalidate();
        }
    }

    fn wanted_fold(&self) -> f32 {
        if self.folded.get() { 0.0 } else { 1.0 }
    }

    fn turn_fold(&self) {
        let folded = !self.folded.replace(!self.folded.get());
        let note = fold_note();
        let noted = if folded { std::fs::write(note, "") } else { std::fs::remove_file(note) };
        if let Err(e) = noted {
            log!("bar: {e}");
        }
        self.clock.wake();
        self.invalidate();
    }

    fn draw(&self, c: &Canvas, view: &View, scene: &Scene) -> Result<()> {
        let app = app::app();
        let (theme, options) = (&scene.theme, &scene.config.bar);
        let (look, icons) = (&theme.bar, &theme.bar.icons);
        let s = self.monitor.scale;
        let (w, h) = (width(&self.monitor.rect) as f32, self.height.get() as f32);
        let line = if look.bottom_line && theme.shape.line > 0.0 { (theme.shape.line * s).floor().max(1.0) } else { 0.0 };
        if let Some(background) = self.background.get() {
            c.fill(rect(0.0, 0.0, w, h), background);
        }
        c.fill(rect(0.0, h - line, w, line), theme.colors.stroke);

        let mut zones = Vec::new();
        let radius = theme.shape.radius * s;
        let button = |zones: &mut Vec<(Zone, RectF)>, zone: Zone, x: f32, width: f32| {
            let r = rect(x.round(), look.button_inset * s, width.round(), h - line - 2.0 * look.button_inset * s);
            if self.pressed.get() == Some(zone) {
                c.fill_round(r, radius, theme.colors.pressed);
            } else if self.hover.get() == Some(zone) {
                c.fill_round(r, radius, theme.colors.hover);
            }
            zones.push((zone, r));
        };
        let text = |text: &str, font: &Font, max: f32| scene.gfx.layout(text, font, max, h - line);
        let pad = look.button_padding * s;

        // Right side, from the edge inwards.
        let mut right = w - look.padding * s;
        if options.show_desktop {
            // Nothing to be seen but a line, and up to the very corner, where the mouse stops by itself.
            let end = rect(w - (10.0 * s).round(), 0.0, (10.0 * s).round(), h);
            let strength = match () {
                _ if self.pressed.get() == Some(Zone::Desktop) => 0.22,
                _ if self.hover.get() == Some(Zone::Desktop) => 0.14,
                _ => 0.0,
            };
            c.fill(RectF { bottom: h - line, ..end }, look.text.faded(strength));
            c.fill(rect(end.left, 0.0, s.floor().max(1.0), h - line), look.text.faded(0.18));
            zones.push((Zone::Desktop, end));
            right = end.left - 2.0 * s;
        }
        let clock = text(&clock_text(options), &view.text, 600.0 * s)?;
        let dial = if options.clock_style == "digital" { 0.0 } else { (icons.status_size * s).round() };
        let words = gfx::measure(&clock).0;
        let gap = if dial > 0.0 && words > 0.0 { 8.0 * s } else { 0.0 };
        let clock_width = words + gap + dial;
        right -= clock_width + 2.0 * pad;
        button(&mut zones, Zone::Clock, right, clock_width + 2.0 * pad);
        c.text(&clock, (right + pad).round(), 0.0, look.text);
        if dial > 0.0 {
            let left = (right + pad + words + gap).round();
            calendar::small_face(c, gfx::rect(left, ((h - line - dial) / 2.0).round(), dial, dial), look.text);
        }

        if app.has_unseen() {
            // At the corner of the time: something was told, and it is in its panel.
            let side = (6.0 * s).round();
            let at = rect((right + clock_width + 2.0 * pad - side - 2.0 * s).round(), ((h - line) * 0.2).round(), side, side);
            c.fill_round(at, side / 2.0, theme.colors.accent);
        }

        if crate::news::found().is_some() {
            // The only one that is full of colour, beside the time: it is there until Velora is up to date.
            let cell = (icons.status_spacing * s).max(26.0 * s);
            right -= cell;
            button(&mut zones, Zone::News, right, cell);
            let side = (icons.status_size * 1.25 * s).round();
            let disc = rect((right + (cell - side) / 2.0).round(), ((h - line - side) / 2.0).round(), side, side);
            c.fill_round(disc, side / 2.0, theme.colors.accent.alpha(1.0));
            c.text_centred(&scene.gfx, "\u{E74B}", &view.small, disc, velora_core::ui::on(theme.colors.accent));
        }

        // Symbols share the look of the other programs' icons.
        let glyph_color = match icons.style {
            IconStyle::Tint => icons.color,
            _ => look.text,
        }
        .faded(icons.opacity / 100.0);
        let battery = app.status.battery().filter(|_| options.battery);
        let muted = app.is_muted().then_some((Zone::Muted, '\u{E7ED}', 1.0));
        let volume = app.status.volume().filter(|_| options.volume);
        let bluetooth = app.status.bluetooth().filter(|_| options.bluetooth);
        let status = [
            muted,
            battery.map(|b| (Zone::Battery, b.glyph(), 1.0)),
            volume.map(|v| (Zone::Volume, v.glyph(), 1.0)),
            options.network.then(|| (Zone::Network, app.status.network().glyph(), 1.0)),
            // There is no other sign for it being off.
            bluetooth.map(|b| (Zone::Bluetooth, '\u{E702}', if b.on { 1.0 } else { 0.45 })),
        ];
        for (zone, glyph, strength) in status.into_iter().flatten() {
            let cell = icons.status_spacing * s;
            right -= cell;
            button(&mut zones, zone, right, cell);
            let glyph = text(&glyph.to_string(), &view.glyphs, 2.0 * cell)?;
            c.text(&glyph, (right + (cell - gfx::measure(&glyph).0) / 2.0).round(), 0.0, glyph_color.faded(strength));
        }

        if options.spaces {
            // Its number, when there is more than one.
            let (current, count) = app.spaces();
            let number = text(&if count > 1 { (current + 1).to_string() } else { String::new() }, &view.badge, 60.0 * s)?;
            let glyph = text("\u{E7C4}", &view.glyphs, 60.0 * s)?;
            let (sign, digits) = (gfx::measure(&glyph).0, gfx::measure(&number).0);
            let gap = if digits > 0.0 { 4.0 * s } else { 0.0 };
            let cell = (sign + gap + digits + 14.0 * s).max(icons.status_spacing * s);
            right -= cell;
            button(&mut zones, Zone::Spaces, right, cell);
            let x = right + (cell - sign - gap - digits) / 2.0;
            c.text(&glyph, x.round(), 0.0, glyph_color);
            c.text(&number, (x + sign + gap).round(), 0.0, glyph_color);
        }

        if options.stage {
            let cell = icons.status_spacing * s;
            right -= cell;
            button(&mut zones, Zone::Stage, right, cell);
            let glyph = text("\u{E90C}", &view.glyphs, 2.0 * cell)?;
            c.text(&glyph, (right + (cell - gfx::measure(&glyph).0) / 2.0).round(), 0.0, glyph_color.faded(if app.is_stage_on() { 1.0 } else { 0.5 }));
        }

        if options.input {
            // A frame with the language inside, as tall as the symbols beside it.
            let label = text(&app.input.label(), &view.badge, 80.0 * s)?;
            let (label_width, tall) = (gfx::measure(&label).0, (icons.status_size * s).round());
            let frame = (label_width + 7.0 * s).max(tall * 1.35).round();
            let cell = (frame + 12.0 * s).max(icons.status_spacing * s);
            right -= cell;
            button(&mut zones, Zone::Input, right, cell);
            let stroke = (1.1 * s).max(1.0);
            let (x, y) = ((right + (cell - frame) / 2.0).round(), ((h - line - tall) / 2.0).round());
            let inside = rect(x + stroke / 2.0, y + stroke / 2.0, frame - stroke, tall - stroke);
            c.stroke_round(inside, 3.0 * s, stroke, glyph_color);
            c.text(&label, (x + (frame - label_width) / 2.0).round(), 0.0, glyph_color);
        }

        if self.monitor.primary
            && let Some(tray) = app.tray()
        {
            let open = self.folding.go(self.unfolded.get(), self.wanted_fold(), self.clock.frame(), 24.0, 0.004);
            self.unfolded.set(open);
            self.clock.keep(open != self.wanted_fold());
            let cell = icons.tray_spacing * s;
            let size = (icons.tray_size * s).round();
            right -= 4.0 * s;
            let mut all = tray.icons.borrow_mut();
            let mut shown = Vec::new();
            for (index, icon) in all.iter_mut().enumerate() {
                icon.rect = RECT::default();
                if options.tray && !icon.hidden && let Some(bitmap) = icon.bitmap(&scene.gfx, icons) {
                    shown.push((index, bitmap));
                }
            }
            // The last ones, when there is no room for all: the name of the application needs some.
            let room = ((right - w * 0.5) / cell).max(0.0) as usize;
            shown.drain(..shown.len().saturating_sub(room));
            // They go into the edge of the others as into a drawer.
            let edge = right;
            right = (right - shown.len() as f32 * cell * open).round();
            let (x0, y0) = (self.monitor.rect.left, self.monitor.rect.top);
            let bar = RECT { left: x0, top: y0, right: self.monitor.rect.right, bottom: y0 + h as i32 };
            tray.stay_at(bar, RECT { left: x0 + right as i32, right: x0 + edge as i32, ..bar });
            let mut x = right;
            for (index, bitmap) in &shown {
                let at = rect((x + (cell - size) / 2.0).round(), ((h - line - size) / 2.0).round(), size, size);
                if open == 1.0 {
                    button(&mut zones, Zone::Tray(*index), x, cell);
                    c.image(bitmap, at, 1.0);
                    all[*index].rect = RECT {
                        left: self.monitor.rect.left + x as i32,
                        top: self.monitor.rect.top,
                        right: self.monitor.rect.left + (x + cell) as i32,
                        bottom: self.monitor.rect.top + h as i32,
                    };
                } else if open > 0.0 {
                    c.clipped(rect(right, 0.0, edge - right, h), || c.image(bitmap, at, open));
                }
                x += cell;
            }
            if !shown.is_empty() {
                let cell = 18.0 * s;
                right -= cell;
                button(&mut zones, Zone::Fold, right, cell);
                let sign = if self.folded.get() { "\u{E76B}" } else { "\u{E76C}" };
                let strength = if self.hover.get() == Some(Zone::Fold) { 1.0 } else { 0.5 };
                c.text_centred(&scene.gfx, sign, &view.small, rect(right, 0.0, cell, h - line), glyph_color.faded(strength));
            }
        }

        // Last of all, so that nothing else moves when it comes and goes.
        let (recording, seconds) = app.recording();
        if recording != Recording::None {
            let (minutes, rest) = (seconds / 60, seconds % 60);
            let words = if minutes < 60 { format!("{minutes:02}:{rest:02}") } else { format!("{}:{:02}:{rest:02}", minutes / 60, minutes % 60) };
            let time = text(&words, &view.badge, 120.0 * s)?;
            // As wide as the widest time, or it would tremble every second.
            let digits = gfx::measure(&text(&words.replace(|c: char| c.is_ascii_digit(), "0"), &view.badge, 120.0 * s)?).0;
            let (dot, gap) = ((8.0 * s).round(), 6.0 * s);
            let cell = dot + gap + digits + 20.0 * s;
            right -= cell + 4.0 * s;
            button(&mut zones, Zone::Recording, right, cell);
            let tall = (20.0 * s).round();
            let plate = rect(right.round(), ((h - line - tall) / 2.0).round(), cell.round(), tall);
            let paused = recording == Recording::Paused;
            let red = Color::rgb(0xE0, 0x35, 0x35);
            c.fill_round(plate, tall / 2.0, if paused { theme.colors.text_disabled } else if self.hover.get() == Some(Zone::Recording) { red.faded(0.85) } else { red });
            let x = plate.left + 10.0 * s;
            let white = Color::rgb(255, 255, 255);
            c.fill_round(rect(x.round(), (plate.top + (tall - dot) / 2.0).round(), dot, dot), if paused { 1.0 * s } else { dot / 2.0 }, white);
            c.text(&time, (x + dot + gap).round(), 0.0, white);
        }

        // Left side.
        let mut left = look.padding * s;
        if look.logo.visible {
            let gap = (look.logo.size * 0.1 * s).round().max(1.0);
            let tile = ((look.logo.size * s - gap) / 2.0).round();
            let system = 2.0 * tile + gap + 21.0 * s;
            button(&mut zones, Zone::System, left, system);
            let ox = (left + (system - 2.0 * tile - gap) / 2.0).round();
            let oy = ((h - line - 2.0 * tile - gap) / 2.0).round();
            for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let at = rect(ox + x * (tile + gap), oy + y * (tile + gap), tile, tile);
                c.fill_round(at, tile * 0.15, look.logo.color);
            }
            left += system + 2.0 * s;
        }
        if options.app_name {
            let active = app.tracker.get();
            let name = text(&active.app, &view.strong, 320.0 * s)?;
            let name_width = gfx::measure(&name).0.min(320.0 * s);
            button(&mut zones, Zone::App, left, name_width + 2.0 * pad);
            c.text(&name, (left + pad).round(), 0.0, look.text);
        }
        self.zones.replace(zones);
        Ok(())
    }

    // Input.

    fn hit(&self, p: POINT) -> Option<Zone> {
        self.zones.borrow().iter().find(|(_, r)| contains(r, p.x as f32, p.y as f32)).map(|(zone, _)| *zone)
    }

    /// Bottom-left corner of a zone, on screen.
    fn below(&self, zone: Zone) -> POINT {
        let x = self.zones.borrow().iter().find(|(z, _)| *z == zone).map_or(0.0, |(_, r)| r.left);
        POINT { x: self.monitor.rect.left + x as i32, y: self.monitor.rect.top + self.height.get() }
    }

    fn on_move(&self, p: POINT) {
        let hit = self.hit(p);
        if self.hover.replace(hit) != hit {
            self.tooltip_message(TTM_POP, "");
            self.tooltip_message(TTM_UPDATETIPTEXTW, &hit.map(|z| self.describe(z)).unwrap_or_default());
            self.invalidate();
        }
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    fn describe(&self, zone: Zone) -> String {
        let app = app::app();
        match zone {
            Zone::System | Zone::App => String::new(),
            Zone::Tray(i) => app.tray().and_then(|t| t.icons.borrow().get(i).map(|i| i.tip.clone())).unwrap_or_default(),
            Zone::Fold if self.folded.get() => tr("Show the icons of other programs", "Mostrar los iconos de otros programas").to_owned(),
            Zone::Fold => tr("Hide the icons of other programs", "Ocultar los iconos de otros programas").to_owned(),
            Zone::Desktop => tr("Show the desktop, or bring the windows back", "Mostrar el escritorio, o recuperar las ventanas").to_owned(),
            Zone::Input => app.input.describe(),
            Zone::Network => app.status.network().describe(),
            Zone::Volume => app.status.volume().map(|v| v.describe()).unwrap_or_default(),
            Zone::Bluetooth => app.status.bluetooth().map(|b| crate::bluetooth::describe(&b)).unwrap_or_default(),
            Zone::Battery => app.status.battery().map(|b| b.describe()).unwrap_or_default(),
            Zone::Clock => long_date(),
            Zone::News => match crate::news::found() {
                Some(version) => format!("Velora {version} · {}", tr("Click to update", "Clic para actualizar")),
                None => String::new(),
            },
            Zone::Muted => tr("Do not disturb · Click to turn it off", "No molestar · Clic para quitarlo").to_owned(),
            Zone::Recording => tr("Recording · Click to stop", "Grabando · Clic para detener").to_owned(),
            Zone::Stage if app.is_stage_on() => tr("Stage mode · On", "Modo escena · Activado").to_owned(),
            Zone::Stage => tr("Stage mode · Off", "Modo escena · Desactivado").to_owned(),
            Zone::Spaces => match app.spaces() {
                (_, 1) => tr("Desktops and open windows", "Escritorios y ventanas abiertas").to_owned(),
                (current, count) => fill(tr("Desktop {} of {}", "Escritorio {} de {}"), &[&(current + 1).to_string(), &count.to_string()]),
            },
        }
    }

    fn tooltip_message(&self, message: u32, text: &str) {
        let mut wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let info = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            hwnd: self.hwnd,
            uId: self.hwnd.0 as usize,
            lpszText: PWSTR(wide.as_mut_ptr()),
            ..Default::default()
        };
        unsafe { SendMessageW(self.tooltip, message, Some(WPARAM(0)), Some(LPARAM(&raw const info as isize))) };
    }

    fn press(&self, zone: Option<Zone>) {
        self.pressed.set(zone);
        self.invalidate();
    }

    fn on_left_down(&self, p: POINT) {
        let zone = self.hit(p);
        self.press(zone);
        // Menus open on press, everything else on release.
        match zone {
            Some(Zone::System) => self.open_system_menu(),
            Some(Zone::App) => self.app_menu(),
            Some(Zone::Input) => app::app().input.menu(&app::app().scene(), &self.monitor, self.menu_corner(Zone::Input)),
            _ => return,
        }
        self.press(None);
    }

    fn on_left_up(&self, p: POINT) {
        let zone = self.pressed.get().filter(|z| self.hit(p) == Some(*z));
        self.press(None);
        match zone {
            Some(Zone::Tray(i)) => self.tray_click(i, Click::Left),
            Some(zone @ (Zone::Volume | Zone::Network | Zone::Bluetooth | Zone::Battery | Zone::Clock)) => {
                let kind = match zone {
                    Zone::Volume => panel::Kind::Audio,
                    Zone::Network => panel::Kind::Network,
                    Zone::Bluetooth => panel::Kind::Bluetooth,
                    Zone::Battery => panel::Kind::Battery,
                    _ => panel::Kind::Clock,
                };
                // Centred under its icon, as far as the edge of the screen allows.
                let half = (190.0 * self.monitor.scale) as i32;
                let middle = self.below(zone).x + (15.0 * self.monitor.scale) as i32;
                app::app().toggle_panel(kind, self.monitor, middle + half);
            }
            Some(Zone::Fold) => self.turn_fold(),
            Some(Zone::Desktop) => app::app().show_desktop(),
            Some(Zone::Spaces) => {
                process::ask_spaces(SpacesOrder::Overview);
            }
            Some(Zone::Stage) => {
                process::ask_spaces(SpacesOrder::Stage);
            }
            Some(Zone::News) => {
                process::open_velora_settings("updates");
            }
            Some(Zone::Muted) => app::app().mute(false),
            Some(Zone::Recording) => {
                process::ask_capture(CaptureOrder::Stop);
            }
            _ => {}
        }
    }

    fn tray_click(&self, index: usize, click: Click) {
        let Some(tray) = app::app().tray() else { return };
        let whole = self.monitor.rect;
        let (top, bottom) = (whole.top, whole.top + self.height.get());
        let zone = self.zones.borrow().iter().find(|(z, _)| *z == Zone::Tray(index)).map(|(_, r)| (r.left as i32, r.right as i32));
        let (left, right) = zone.map_or((cursor().x, cursor().x), |(a, b)| (whole.left + a, whole.left + b));
        let spot = Spot { icon: RECT { left, top, right, bottom }, area: RECT { top: bottom, ..whole }, scale: self.monitor.scale };
        tray.click(index, click, spot);
    }

    fn on_wheel(&self, delta: i16) {
        if self.hover.get() == Some(Zone::Volume) {
            app::app().status.change_volume(delta as f32 / WHEEL_DELTA as f32 * 0.02);
        }
    }

    /// Where the menu of a zone goes: under it, a little apart from the bar.
    fn menu_corner(&self, zone: Zone) -> POINT {
        let below = self.below(zone);
        POINT { x: below.x, y: below.y + (6.0 * self.monitor.scale) as i32 }
    }

    /// The menu behind the logo, also opened with the Windows key.
    pub fn open_system_menu(&self) {
        let scene = app::app().scene();
        self.press(Some(Zone::System));
        sysmenu::show(&scene, &self.monitor, self.menu_corner(Zone::System));
        self.press(None);
    }

    /// How stage mode works, without going to Settings.
    fn stage_menu(&self) {
        use velora_core::config;
        let options = app::app().scene().config.stage.clone();
        let at = self.menu_corner(Zone::Stage);
        self.press(Some(Zone::Stage));
        let menu = Menu::new();
        menu.check(options.on, 1, tr("Stage mode", "Modo escena"))
            .separator()
            .check(options.recent, 2, tr("Show the recent applications", "Mostrar las aplicaciones recientes"))
            .check(options.stretch, 7, tr("Maximized windows hide them", "Las ventanas maximizadas las esconden"))
            .check(options.icons, 3, tr("Desktop icons behind the windows", "Iconos del escritorio detrás de las ventanas"))
            .separator()
            .check(options.windows != "one", 4, tr("All the windows of an application at once", "Todas las ventanas de una aplicación a la vez"))
            .check(options.windows == "one", 5, tr("One window at a time", "Una ventana cada vez"))
            .separator()
            .item(6, tr("Settings of stage mode…", "Configuración del modo escena…"));
        let chosen = menu.popup(self.hwnd, at.x, at.y, TPM_LEFTALIGN);
        self.press(None);
        match chosen {
            1 => drop(process::ask_spaces(SpacesOrder::Stage)),
            2 => config::set("stage.recent", (!options.recent).into()),
            3 => config::set("stage.icons", (!options.icons).into()),
            4 => config::set("stage.windows", "all".into()),
            5 => config::set("stage.windows", "one".into()),
            7 => config::set("stage.stretch", (!options.stretch).into()),
            6 => drop(process::open_velora_settings("spaces")),
            _ => {}
        }
    }

    fn app_menu(&self) {
        const MINIMIZE: u32 = 1;
        const ZOOM: u32 = 2;
        const CLOSE: u32 = 3;
        const TILE: u32 = 20;
        let app = app::app();
        let active = app.tracker.get();
        if active.hwnd.is_invalid() {
            return;
        }
        let zoomed = unsafe { IsZoomed(active.hwnd) }.as_bool();
        let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(active.hwnd, GWL_STYLE) } as u32);
        let (glyph, zoom) = if zoomed {
            ('\u{E923}', tr("Restore", "Restaurar"))
        } else {
            ('\u{E922}', tr("Maximize", "Maximizar"))
        };
        let mut menu = Flyout::new();
        menu.item(MINIMIZE, '\u{E921}', tr("Minimize", "Minimizar"))
            .when(style.contains(WS_MINIMIZEBOX))
            .item(ZOOM, glyph, zoom)
            .when(style.contains(WS_MAXIMIZEBOX));
        if velora_core::ipc::find(velora_core::ipc::SPACES_CLASS).is_some() && style.contains(WS_THICKFRAME) {
            let now = |at_first| velora_core::shortcuts::now("windows", at_first);
            let mut places = Flyout::new();
            places
                .item(TILE, '\u{E90C}', tr("Left half", "Mitad izquierda"))
                .hint(&now("Ctrl+Alt+←"))
                .item(TILE + 1, '\u{E90D}', tr("Right half", "Mitad derecha"))
                .hint(&now("Ctrl+Alt+→"))
                .item(TILE + 2, '\u{E740}', tr("Fill the screen", "Llenar la pantalla"))
                .hint(&now("Ctrl+Alt+↵"))
                .item(TILE + 3, '\u{E7A7}', tr("As it was", "Como estaba"))
                .hint(&now("Ctrl+Alt+⌫"));
            menu.submenu('\u{E80A}', tr("Move and resize", "Mover y cambiar de tamaño"), places);
        }
        menu.separator()
            .item(CLOSE, '\u{E8BB}', &fill(tr("Close {}", "Cerrar {}"), &[&active.app]))
            .hint("Alt+F4");
        let scene = app.scene();
        let command = match menu.show(self.menu_corner(Zone::App), &scene.gfx, &scene.theme, &self.monitor) {
            Some(MINIMIZE) => SC_MINIMIZE,
            Some(ZOOM) if zoomed => SC_RESTORE,
            Some(ZOOM) => SC_MAXIMIZE,
            Some(CLOSE) => SC_CLOSE,
            Some(place) => {
                let orders = [SpacesOrder::TileLeft, SpacesOrder::TileRight, SpacesOrder::Fill, SpacesOrder::Restore];
                if let Some(order) = orders.get(place.wrapping_sub(TILE) as usize) {
                    velora_core::tasks::focus(active.hwnd);
                    process::ask_spaces(*order);
                }
                return;
            }
            None => return,
        };
        let _ = unsafe { PostMessageW(Some(active.hwnd), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0)) };
    }
}

fn clock_text(options: &BarOptions) -> String {
    let format = match (options.clock.as_str(), options.seconds) {
        ("24", false) => Some("HH:mm"),
        ("24", true) => Some("HH:mm:ss"),
        ("12", false) => Some("h:mm tt"),
        ("12", true) => Some("h:mm:ss tt"),
        _ => None, // As in the user's regional settings.
    };
    let words = options.clock_style != "analog";
    let flags = if format.is_none() && !options.seconds { TIME_NOSECONDS } else { TIME_FORMAT_FLAGS(0) };
    let mut buf = [0u16; 80];
    let time = unsafe {
        match format.map(HSTRING::from) {
            Some(format) => GetTimeFormatEx(None, flags, None, &format, Some(&mut buf)),
            None => GetTimeFormatEx(None, flags, None, None, Some(&mut buf)),
        };
        from_wide(&buf)
    };
    let time = if words { time } else { String::new() };
    if !options.date {
        return time;
    }
    let date = |format: &str| {
        let mut buf = [0u16; 120];
        let format = HSTRING::from(format);
        let n = unsafe { GetDateFormatEx(&locale(), ENUM_DATE_FORMATS_FLAGS(0), None, &format, Some(&mut buf), None) };
        (n > 1).then(|| from_wide(&buf))
    };
    // A format Windows does not understand must not leave a hole.
    match date(&options.date_format).or_else(|| date("ddd d MMM")) {
        Some(date) if time.is_empty() => date,
        Some(date) => format!("{date}   {time}"),
        None => time,
    }
}

fn long_date() -> String {
    let mut date = [0u16; 160];
    unsafe { GetDateFormatEx(&locale(), DATE_LONGDATE, None, None, Some(&mut date), None) };
    from_wide(&date)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if velora_core::win::is_for_an_installer(msg, l) {
            return LRESULT(0);
        }
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Bar;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let bar = Rc::from_raw(raw);
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                bar.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => bar.on_move(point_from(l)),
            WM_MOUSELEAVE => {
                bar.hover.set(None);
                bar.press(None);
            }
            WM_LBUTTONDOWN => bar.on_left_down(point_from(l)),
            WM_LBUTTONUP => bar.on_left_up(point_from(l)),
            WM_LBUTTONDBLCLK => match bar.hit(point_from(l)) {
                Some(Zone::Tray(i)) => bar.tray_click(i, Click::LeftDouble),
                _ => bar.on_left_down(point_from(l)),
            },
            WM_RBUTTONUP => match bar.hit(point_from(l)) {
                Some(Zone::Tray(i)) => bar.tray_click(i, Click::Right),
                Some(Zone::Volume) => app::app().status.toggle_mute(),
                Some(Zone::System) => bar.open_system_menu(),
                Some(Zone::Stage) => bar.stage_menu(),
                _ => {}
            },
            WM_MBUTTONUP => {
                if let Some(Zone::Tray(i)) = bar.hit(point_from(l)) {
                    bar.tray_click(i, Click::Middle);
                }
            }
            WM_MOUSEWHEEL => bar.on_wheel(hiword(w)),
            WM_CLOSE => {}
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                bar.detach();
                drop(Rc::from_raw(raw));
                return DefWindowProcW(hwnd, msg, w, l);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
