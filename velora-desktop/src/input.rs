//! The language of the keyboard: what the bar shows, its menu, and what the keyboard layer asks the shell to do.

use crate::app::{self, Scene};
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::mpsc::Sender;
use velora_core::backdrop::Monitor;
use velora_core::config;
use velora_core::flyout::Flyout;
use velora_core::ipc::{CaptureOrder, SearchMode, SpacesOrder};
use velora_core::log;
use velora_core::i18n::tr;
use velora_core::process;
use velora_keyboard::engine::{Action, vk};
use velora_keyboard::languages::{self, Layout};
use velora_keyboard::{remote, windows_of};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

#[derive(Default)]
pub struct Input {
    /// Identifiers the descriptions were made from.
    known: RefCell<Vec<isize>>,
    layouts: RefCell<Vec<Layout>>,
    current: Cell<isize>,
    /// Layout in use before typing on a keyboard that has its own.
    before: Cell<Option<isize>>,
    brightness: OnceCell<Sender<i32>>,
}

impl Input {
    /// Looks at the window in front. Returns whether what the bar shows changed.
    pub fn refresh(&self) -> bool {
        let mut handles = [HKL::default(); 32];
        let count = unsafe { GetKeyboardLayoutList(Some(&mut handles)) }.max(0) as usize;
        let handles: Vec<isize> = handles[..count].iter().map(|h| h.0 as isize).collect();
        let mut changed = false;
        if *self.known.borrow() != handles {
            self.layouts.replace(languages::installed());
            self.known.replace(handles);
            changed = true;
        }
        // Consoles do not say theirs.
        let current = languages::current();
        if current != 0 && self.current.replace(current) != current {
            changed = true;
        }
        changed
    }

    /// The layout in use.
    pub fn layout(&self) -> isize {
        self.current.get()
    }

    /// The few letters for the bar.
    pub fn label(&self) -> String {
        languages::short(&self.layouts.borrow(), self.current.get())
    }

    pub fn describe(&self) -> String {
        let layouts = self.layouts.borrow();
        let Some(layout) = layouts.iter().find(|l| l.handle == self.current.get()) else { return String::new() };
        format!("{}\n{}", layout.language, layout.name)
    }

    pub fn menu(&self, scene: &Scene, monitor: &Monitor, at: POINT) {
        const PAUSE: u32 = 100;
        const SETTINGS: u32 = 101;
        const CHECK: char = '\u{E73E}';
        self.refresh();
        let front = unsafe { GetForegroundWindow() };
        let layouts = self.layouts.borrow().clone();
        let mut menu = Flyout::new();
        menu.heading(tr("Keyboard", "Teclado"));
        for (i, layout) in layouts.iter().enumerate() {
            let glyph = if layout.handle == self.current.get() { CHECK } else { ' ' };
            menu.item(i as u32 + 1, glyph, &layout.language).hint(&layout.name);
        }
        menu.separator();
        if remote::is_on() {
            let glyph = if remote::is_paused() { ' ' } else { CHECK };
            menu.item(PAUSE, glyph, tr("Mac shortcuts", "Atajos de Mac"));
        }
        menu.item(SETTINGS, '\u{E713}', tr("Keyboard settings…", "Configuración del teclado…"));
        match menu.show(at, &scene.gfx, &scene.theme, monitor) {
            Some(PAUSE) => remote::toggle_pause(),
            Some(SETTINGS) => {
                process::open_velora_settings("keyboard");
            }
            Some(i) => {
                if let Some(layout) = layouts.get(i as usize - 1) {
                    self.choose(front, layout.handle);
                }
            }
            None => {}
        }
    }

    fn choose(&self, front: HWND, handle: isize) {
        languages::activate(front, handle);
        // Shown at once; programs take a moment to change.
        self.current.set(handle);
        app::app().repaint_bars();
    }

    /// The user began to type on a keyboard with its own layout, or went back to one without it.
    pub fn use_layout(&self, id: &str) {
        self.refresh();
        let front = unsafe { GetForegroundWindow() };
        if id.is_empty() {
            if let Some(before) = self.before.take() {
                self.choose(front, before);
            }
            return;
        }
        let handle = self.layouts.borrow().iter().find(|l| l.id == languages::plain(id)).map(|l| l.handle);
        let Some(handle) = handle else { return log!("the layout {id} is not installed") };
        if self.before.get().is_none() {
            self.before.set(Some(self.current.get()));
        }
        if handle != self.current.get() {
            self.choose(front, handle);
        }
    }

    /// What a shortcut of the keyboard layer asks for.
    pub fn perform(&self, action: Action) {
        let front = unsafe { GetForegroundWindow() };
        match action {
            Action::BrightnessUp | Action::BrightnessDown => {
                let step = app::app().scene().config.keyboard.brightness_step as i32;
                let change = if action == Action::BrightnessUp { step } else { -step };
                let _ = self.brightness.get_or_init(velora_keyboard::brightness).send(change);
            }
            Action::Lock => {
                let _ = unsafe { LockWorkStation() };
            }
            Action::Minimize | Action::Hide | Action::HideOthers | Action::Quit => windows_of::perform(action, front),
            Action::ShowDesktop => app::app().show_desktop(),
            Action::Overview if app::app().is_shell() && process::ask_spaces(SpacesOrder::Overview) => {}
            // The one of Windows.
            Action::Overview => velora_keyboard::press(&[vk::LWIN, vk::TAB]),
            Action::PreviousDesktop | Action::NextDesktop | Action::Desktop(_) => {
                let order = match action {
                    Action::PreviousDesktop => Some(SpacesOrder::Previous),
                    Action::Desktop(n) => SpacesOrder::to(n as usize),
                    _ => Some(SpacesOrder::Next),
                };
                let done = app::app().is_shell() && order.is_some_and(process::ask_spaces);
                if let Some((_, key)) = velora_keyboard::mac::of_windows(action).filter(|_| !done) {
                    velora_keyboard::press(&[vk::LWIN, vk::LCONTROL, key.0]);
                }
            }
            Action::ToggleDock => {
                let hides = app::app().scene().config.dock.auto_hide;
                config::set("dock.auto_hide", (!hides).into());
            }
            Action::LogOut => {
                let scene = app::app().scene();
                if let Some(monitor) = scene.monitors.first() {
                    crate::sysmenu::log_out(&scene, monitor);
                }
            }
            Action::Monitor => {
                process::open_monitor();
            }
            Action::CaptureScreen => drop(process::ask_capture(CaptureOrder::Screen)),
            Action::CopyScreen => drop(process::ask_capture(CaptureOrder::CopyScreen)),
            Action::CaptureArea => drop(process::ask_capture(CaptureOrder::Area)),
            Action::CopyArea => drop(process::ask_capture(CaptureOrder::CopyArea)),
            Action::CaptureVideo => drop(process::ask_capture(CaptureOrder::Video)),
            Action::StopCapture => drop(process::ask_capture(CaptureOrder::Stop)),
            Action::FindFiles => {
                process::open_search(SearchMode::Files);
            }
            // With Explorer as the shell, its own search and start menu.
            Action::Search if app::app().is_shell() && process::open_search(SearchMode::Everything) => {}
            Action::Search => velora_keyboard::press(&[vk::LWIN, b'S' as u16]),
            Action::Apps if app::app().is_shell() && process::open_search(SearchMode::Apps) => {}
            Action::Apps => velora_keyboard::press(&[vk::LWIN]),
            Action::NextLanguage => {
                languages::next(front);
                app::app().look_at_input_soon();
            }
            Action::TogglePause => remote::toggle_pause(),
            Action::ToggleFkeys => {
                let media = app::app().scene().config.keyboard.fkeys != "function";
                config::set("keyboard.fkeys", if media { "function" } else { "media" }.into());
            }
        }
    }
}
