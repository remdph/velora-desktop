//! The window of an application that paints itself: what all of them do in the same way.
//!
//! The application says what there is and answers to what the user does. The window looks after the theme, the scale of
//! the monitor, a graphics card that is lost, the mouse, and that there is only one of it.

use crate::anim::Clock;
use crate::backdrop::{Monitor, monitors};
use crate::config::Config;
use crate::gfx::{Canvas, Gfx, RectF, Surface, rect};
use crate::theme::{self, Theme};
use crate::ui::{Event, Fonts, Ui};
use crate::win::{create_window, cursor, hiword, point_from, register_class, run_message_loop, window_pid};
use crate::{frame, ipc, log, material, process};
use std::cell::{Cell, OnceCell, Ref, RefCell};
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result};

/// Another start of the program hands its command line to the window there is.
const ASKED: usize = 0x5653_4150;
const TIMER_REBUILD: usize = 0xF001;
const TIMER_BLINK: usize = 0xF002;

/// Height of the title, in device-independent pixels.
pub const TITLE: f32 = 44.0;

/// What a window is like, before it has anything inside.
pub struct Kind {
    /// Must not start with "Velora.", which marks what is part of the desktop and not an application.
    pub class: PCWSTR,
    pub title: &'static str,
    /// The first time, and as small as it can be, in device-independent pixels.
    pub size: (f32, f32),
    pub least: (f32, f32),
    /// What it paints reaches the corner of the caption buttons, and would hide those of Windows. It has its own, as tall
    /// as the title.
    pub own_buttons: bool,
}

pub struct View {
    pub gfx: Rc<Gfx>,
    surface: Surface,
    pub theme: Theme,
    pub fonts: Fonts,
    pub translucent: bool,
    pub scale: f32,
}

/// What is inside a window. Everything has something to do by default, so that each one only says what it needs.
#[allow(unused_variables)]
pub trait App {
    /// The theme or the scale are new: what depends on them has to be made again.
    fn dress(&self, w: &Window, view: &View) -> Result<()> {
        Ok(())
    }
    /// Before each frame, to take further what moves. Returns whether there is another frame right after.
    fn moving(&self, w: &Window, elapsed: f32) -> bool {
        false
    }
    /// Lays everything out once: painting when there is a canvas, reacting to the mouse otherwise. Nothing of the window
    /// can change here: what the user asks for is kept for [`App::act`].
    fn pass(&self, w: &Window, view: &View, ui: &mut Ui);
    /// Does what the last pass left to be done. By now nothing is borrowed, so menus and dialogs may open.
    fn act(&self, w: &Rc<Window>) {}
    /// Returns whether it was for something.
    fn key(&self, w: &Rc<Window>, key: VIRTUAL_KEY) -> bool {
        false
    }
    fn key_up(&self, w: &Rc<Window>, key: VIRTUAL_KEY) {}
    /// A unit of UTF-16 that was written.
    fn typed(&self, w: &Rc<Window>, unit: u16) {}
    /// Turns of the wheel, up or left when positive.
    fn wheel(&self, w: &Rc<Window>, turns: f32, aside: bool) {}
    /// The right button, at a point of the window.
    fn menu(&self, w: &Rc<Window>, at: (f32, f32)) {}
    fn double_click(&self, w: &Rc<Window>, at: (f32, f32)) -> bool {
        false
    }
    /// The button that goes back in some mice.
    fn back(&self, w: &Rc<Window>) {}
    fn timer(&self, w: &Rc<Window>, id: usize) {}
    /// Any other message. `None` leaves it to Windows.
    fn message(&self, w: &Rc<Window>, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        None
    }
    /// The program was opened again, with these words.
    fn asked(&self, w: &Rc<Window>, words: &str) {}
    fn resized(&self, w: &Rc<Window>) {}
    /// The options of Velora are others.
    fn configured(&self, w: &Window) {}
    /// It has the keyboard, or has lost it.
    fn focused(&self, w: &Rc<Window>, on: bool) {}
    /// Whether it may close now.
    fn may_close(&self, w: &Rc<Window>) -> bool {
        true
    }
    /// Whether the user can take the window by this point, which is in its title.
    fn is_caption(&self, w: &Window, at: (f32, f32)) -> bool {
        true
    }
    /// The hand, the bar of a text… `None` for the usual one.
    fn pointer(&self, w: &Window) -> Option<PCWSTR> {
        None
    }
}

pub struct Window {
    pub hwnd: HWND,
    kind: Kind,
    app: OnceCell<Rc<dyn App>>,
    view: RefCell<Option<View>>,
    buttons: frame::Buttons,
    pub clock: Clock,
    pub pointer: Cell<(f32, f32)>,
    pub active: Cell<Option<u64>>,
    /// Whether a text cursor is seen now. It blinks.
    lit: Cell<bool>,
    /// The caption buttons are not drawn: something fills the whole window.
    pub bare: Cell<bool>,
    /// The name of the application as it was given to the window.
    named: Cell<&'static str>,
}

/// The name of the application in the language of the user, when that is the title of the window.
fn title_of(kind: &Kind) -> &'static str {
    let own = std::env::current_exe().ok().and_then(|p| crate::components::of_program(&p));
    own.filter(|c| c.name.0 == kind.title).map_or(kind.title, |c| c.title())
}

impl Window {
    pub fn view(&self) -> Ref<'_, Option<View>> {
        self.view.borrow()
    }

    fn app(&self) -> Rc<dyn App> {
        self.app.get().expect("the window has nothing inside yet").clone()
    }

    pub fn scale(&self) -> f32 {
        frame::scale(self.hwnd)
    }

    pub fn client(&self) -> (f32, f32) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        (r.right as f32, r.bottom as f32)
    }

    pub fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Something begins to move.
    pub fn wake(&self) {
        self.clock.wake();
        self.invalidate();
    }

    pub fn is_lit(&self) -> bool {
        self.lit.get()
    }

    /// The text cursor is seen from now on, and begins to blink again.
    pub fn light(&self) {
        self.lit.set(true);
        unsafe { SetTimer(Some(self.hwnd), TIMER_BLINK, GetCaretBlinkTime().clamp(200, 2000), None) };
        self.invalidate();
    }

    pub fn set_timer(&self, id: usize, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), id, ms, None) };
    }

    pub fn stop_timer(&self, id: usize) {
        let _ = unsafe { KillTimer(Some(self.hwnd), id) };
    }

    pub fn monitor(&self) -> Monitor {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let all = monitors();
        let inside = |m: &&Monitor| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom;
        all.iter().find(inside).or(all.first()).copied().unwrap_or(Monitor { rect: r, scale: 1.0, primary: true })
    }

    /// A point of the window, on the screen.
    pub fn on_screen(&self, (x, y): (f32, f32)) -> POINT {
        let mut p = POINT { x: x as i32, y: y as i32 };
        let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(self.hwnd, &mut p) };
        p
    }

    /// Shows a menu under a point of the window. Returns what was chosen.
    pub fn show_menu(&self, menu: &crate::flyout::Flyout, at: (f32, f32)) -> Option<u32> {
        let shown = self.view.borrow().as_ref().map(|v| (v.gfx.clone(), v.theme.clone()));
        let (gfx, theme) = shown?;
        let chosen = menu.show(self.on_screen(at), &gfx, &theme, &self.monitor());
        self.invalidate();
        chosen
    }

    pub fn ask(&self, question: &crate::dialog::Question) -> bool {
        let shown = self.view.borrow().as_ref().map(|v| (v.gfx.clone(), v.theme.clone()));
        let yes = shown.is_some_and(|(gfx, theme)| crate::dialog::ask(question, &gfx, &theme, &self.monitor()));
        self.invalidate();
        yes
    }

    /// Over the other windows, whatever is in front.
    pub fn keep_above(&self, on: bool) {
        let place = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = unsafe { SetWindowPos(self.hwnd, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }

    pub fn set_title(&self, title: &str) {
        let _ = unsafe { SetWindowTextW(self.hwnd, &windows::core::HSTRING::from(title)) };
    }

    pub fn come_forward(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if IsIconic(self.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    fn first_size(&self) {
        let monitor = self.monitor();
        let (m, s) = (monitor.rect, monitor.scale);
        let (w, h) = self.kind.size;
        let (w, h) = (((w * s) as i32).min((m.right - m.left) * 9 / 10), ((h * s) as i32).min((m.bottom - m.top) * 8 / 10));
        let (x, y) = (m.left + (m.right - m.left - w) / 2, m.top + (m.bottom - m.top - h) / 2);
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn build(&self) -> Result<()> {
        self.view.replace(None);
        let gfx = Rc::new(Gfx::new()?);
        let (w, h) = self.client();
        let surface = Surface::new(&gfx, self.hwnd, w.max(1.0) as u32, h.max(1.0) as u32, true)?;
        self.dress(gfx, surface)
    }

    fn dress(&self, gfx: Rc<Gfx>, surface: Surface) -> Result<()> {
        let theme = Theme::load(theme::Surface::App);
        let scale = self.scale();
        let translucent = if self.kind.own_buttons { material::window_without_buttons(self.hwnd, &theme) } else { material::window(self.hwnd, &theme) };
        let fonts = Fonts::new(&gfx, &theme, scale)?;
        let view = View { gfx, surface, theme, fonts, translucent, scale };
        self.app().dress(self, &view)?;
        self.view.replace(Some(view));
        self.invalidate();
        Ok(())
    }

    fn reload(&self) {
        Config::load();
        // Another language. Whoever has something else in its title keeps it.
        let title = title_of(&self.kind);
        let before = self.named.replace(title);
        if title != before && crate::win::window_text(self.hwnd) == before {
            self.set_title(title);
        }
        let changed = self.view.borrow().as_ref().is_some_and(|v| v.theme != Theme::load(theme::Surface::App));
        if changed
            && let Some(view) = self.view.take()
            && let Err(e) = self.dress(view.gfx, view.surface)
        {
            log!("theme: {e}");
            self.rebuild_in(200);
        }
        self.app().configured(self);
        self.invalidate();
    }

    pub fn rebuild_in(&self, ms: u32) {
        self.set_timer(TIMER_REBUILD, ms);
    }

    fn pass(&self, view: &View, canvas: Option<&Canvas>, event: Event) {
        let (w, h) = self.client();
        let mut ui = Ui {
            gfx: &view.gfx,
            t: &view.theme,
            fonts: &view.fonts,
            s: view.scale,
            canvas,
            pointer: self.pointer.get(),
            event,
            active: &self.active,
            clip: rect(0.0, 0.0, w, h),
        };
        self.app().pass(self, view, &mut ui);
    }

    fn paint(&self) {
        let elapsed = self.clock.frame();
        let moving = self.app().moving(self, elapsed);
        self.clock.keep(moving);
        let result = match &*self.view.borrow() {
            Some(view) => view.surface.draw(|c| {
                let (w, h) = self.client();
                if let Some(color) = view.theme.window.backdrop(view.translucent) {
                    c.fill(rect(0.0, 0.0, w, h), color);
                }
                self.pass(view, Some(c), Event::None);
                if self.bare.get() {
                    return Ok(());
                }
                self.buttons.draw(self.hwnd, c, &view.gfx, &view.theme, w, view.translucent)
            }),
            None => return,
        };
        if let Err(e) = result {
            log!("paint: {e}");
            self.rebuild_in(200);
        } else if crate::ui::restless() || moving {
            self.invalidate();
        }
    }

    pub fn react(self: &Rc<Self>, event: Event) {
        match &*self.view.borrow() {
            Some(view) => self.pass(view, None, event),
            None => return,
        }
        if event == Event::Release {
            self.active.set(None);
        }
        self.app().act(self);
        self.invalidate();
    }
}

/// The content of a page that sits on its own sheet, with a rounded corner towards the navigation at its left. The
/// caller has to call [`leave_sheet`] after.
pub fn sheet(ui: &mut Ui, content: RectF) {
    if let Some(c) = ui.canvas {
        unsafe { c.dc.PushAxisAlignedClip(&content, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED) };
        let s = ui.s;
        let sheet = RectF { right: content.right + 20.0 * s, bottom: content.bottom + 20.0 * s, ..content };
        c.fill_round(sheet, 8.0 * s, ui.t.window.body);
        c.stroke_round(sheet, 8.0 * s, s.floor().max(1.0), ui.t.colors.stroke);
    }
    ui.clip = content;
}

pub fn leave_sheet(ui: &mut Ui, whole: RectF) {
    if let Some(c) = ui.canvas {
        unsafe { c.dc.PopAxisAlignedClip() };
    }
    ui.clip = whole;
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let default = || DefWindowProcW(hwnd, msg, w, l);
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window;
        if raw.is_null() {
            return default();
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let window = Rc::from_raw(raw);
        let app = window.app();
        if window.buttons.watch(hwnd, msg, w) {
            window.invalidate();
        }
        if msg == WM_CLOSE && !app.may_close(&window) {
            return LRESULT(0);
        }
        let caption = |p: POINT| !window.bare.get() && (p.y as f32) < TITLE * window.scale() && app.is_caption(&window, (p.x as f32, p.y as f32));
        if let Some(result) = window.buttons.handle(hwnd, msg, w, l, caption) {
            return result;
        }
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                window.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                let (w, h) = window.client();
                if w == 0.0 || h == 0.0 {
                    return LRESULT(0); // Minimized.
                }
                let failed = match &*window.view.borrow() {
                    Some(view) => view.surface.resize(w as u32, h as u32).is_err(),
                    None => return LRESULT(0),
                };
                app.resized(&window);
                if failed { window.rebuild_in(200) } else { window.paint() }
            }
            WM_GETMINMAXINFO => {
                let s = window.scale();
                let (w, h) = window.kind.least;
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (w * s) as i32, y: (h * s) as i32 };
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                window.rebuild_in(10);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if w.0 as u32 != SPI_SETWORKAREA.0 {
                    window.rebuild_in(200);
                }
            }
            WM_SETCURSOR if l.0 as u32 & 0xFFFF == HTCLIENT => {
                let Some(shape) = app.pointer(&window) else { return default() };
                if let Ok(shape) = LoadCursorW(None, shape) {
                    SetCursor(Some(shape));
                }
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                window.pointer.set(point());
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                if window.active.get().is_some() { window.react(Event::Drag) } else { window.invalidate() }
            }
            WM_MOUSELEAVE => {
                window.pointer.set((-1.0, -1.0));
                window.invalidate();
            }
            WM_LBUTTONDBLCLK if app.double_click(&window, point()) => window.invalidate(),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                window.pointer.set(point());
                SetCapture(hwnd);
                window.react(Event::Press);
            }
            WM_LBUTTONUP => {
                window.pointer.set(point());
                let _ = ReleaseCapture();
                window.react(Event::Release);
            }
            WM_RBUTTONUP => {
                window.pointer.set(point());
                app.menu(&window, point());
                window.invalidate();
            }
            WM_XBUTTONUP if hiword(w) as u16 == XBUTTON1 => app.back(&window),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let mut p = cursor();
                let _ = ScreenToClient(hwnd, &mut p);
                let turns = hiword(w) as f32 / WHEEL_DELTA as f32;
                let aside = msg == WM_MOUSEHWHEEL;
                app.wheel(&window, if aside { -turns } else { turns }, aside);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let used = app.key(&window, VIRTUAL_KEY(w.0 as u16));
                if used {
                    window.invalidate();
                } else if msg == WM_SYSKEYDOWN {
                    return default();
                }
            }
            WM_KEYUP => app.key_up(&window, VIRTUAL_KEY(w.0 as u16)),
            WM_CHAR => app.typed(&window, w.0 as u16),
            WM_SETFOCUS | WM_KILLFOCUS => app.focused(&window, msg == WM_SETFOCUS),
            WM_TIMER if w.0 == TIMER_REBUILD => {
                window.stop_timer(TIMER_REBUILD);
                if let Err(e) = window.build() {
                    log!("rebuild: {e}");
                    window.rebuild_in(1000);
                }
            }
            WM_TIMER if w.0 == TIMER_BLINK => {
                window.lit.set(!window.lit.get());
                window.invalidate();
            }
            WM_TIMER => app.timer(&window, w.0),
            WM_COPYDATA if (*(l.0 as *const COPYDATASTRUCT)).dwData == ASKED => {
                let data = &*(l.0 as *const COPYDATASTRUCT);
                let bytes = if data.cbData == 0 { &[] } else { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
                window.come_forward();
                app.asked(&window, &String::from_utf8_lossy(bytes));
                window.invalidate();
                return LRESULT(1);
            }
            m if m == ipc::config_message() => window.reload(),
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(raw));
                PostQuitMessage(0);
                return default();
            }
            _ => return app.message(&window, msg, w, l).unwrap_or_else(default),
        }
        LRESULT(0)
    }
}

/// Opens the window and stays until it closes. If there is one already, it gets the words of this start.
pub fn run(kind: Kind, make: impl FnOnce(&Rc<Window>) -> Rc<dyn App>) {
    let words = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    if let Some(hwnd) = ipc::find(kind.class) {
        let data = COPYDATASTRUCT { dwData: ASKED, cbData: words.len() as u32, lpData: words.as_ptr() as *mut _ };
        unsafe {
            let _ = AllowSetForegroundWindow(window_pid(hwnd));
            SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&raw const data as isize), SMTO_ABORTIFHUNG, 2000, None);
        }
        return;
    }
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) } {
        return log!("OleInitialize: {e}");
    }
    Config::load();
    if let Err(e) = open(kind, make, &words) {
        return log!("start: {e}");
    }
    run_message_loop();
}

fn open(kind: Kind, make: impl FnOnce(&Rc<Window>) -> Rc<dyn App>, words: &str) -> Result<()> {
    register_class(kind.class, CS_DBLCLKS, Some(wndproc));
    let area = RECT { left: 100, top: 100, right: 1000, bottom: 700 };
    let title = title_of(&kind);
    let hwnd = create_window(kind.class, title, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, area, None)?;
    let buttons = if kind.own_buttons { frame::Buttons::as_tall_as(TITLE) } else { frame::Buttons::default() };
    let window = Rc::new(Window {
        hwnd,
        kind,
        app: OnceCell::new(),
        view: RefCell::default(),
        buttons,
        clock: Clock::default(),
        pointer: Cell::new((-1.0, -1.0)),
        active: Cell::default(),
        lit: Cell::new(true),
        bare: Cell::default(),
        named: Cell::new(title),
    });
    let app = make(&window);
    let _ = window.app.set(app.clone());
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(window.clone()) as isize);
        frame::apply(hwnd);
    }
    window.build()?;
    window.first_size();
    if !words.is_empty() {
        app.asked(&window, words);
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}
