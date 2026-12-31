//! The window: tabs, panes, and everything the user does with them.

use crate::actions::{self, Action, Palette, ROWS};
use crate::early::{Early, Held};
use crate::keys::{self, Mods};
use crate::links::{self, Link};
use crate::paint::{Look, Scene, to_rgb};
use crate::panes::{Node, Seam};
use crate::session::{Session, Size};
use crate::shell;
use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use velora_core::anim::{Clock, approach};
use velora_core::backdrop::{Monitor, monitors};
use velora_core::config::{self, Config, TerminalOptions};
use velora_core::dialog::{self, Question};
use velora_core::field::{Change, Field, Look as FieldLook};
use velora_core::flyout::Flyout;
use velora_core::gfx::{self, Canvas, Font, Gfx, RectF, Surface, contains, rect};
use velora_core::i18n::tr;
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::theme::{self, Color, MaterialKind, MaterialStyle, TerminalStyle, Theme};
use velora_core::win::*;
use velora_core::{clipboard, frame, ipc, log, process, schemes};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

/// Must not start with "Velora.", which marks shell surfaces that are not applications.
pub const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("VeloraTerminalDev") } else { w!("VeloraTerminal") };

const MSG_OUTPUT: u32 = WM_APP + 1;

const TIMER_BLINK: usize = 1;
const TIMER_SIZE: usize = 2;
const TIMER_REBUILD: usize = 3;
const TIMER_SCROLL: usize = 4;
const TIMER_FIND: usize = 5;
const TIMER_HELD: usize = 6;

/// Device-independent pixels.
/// The tabs and the buttons of the window fill it.
const STRIP: f32 = 36.0;
const TAB_MAX: f32 = 220.0;
/// How much of the colour of the text there is behind the tabs that are not in use.
const STRIP_TINT: f32 = 0.08;
const PALETTE_ROW: f32 = 36.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Menu,
    Row(usize),
    FindPrevious,
    FindNext,
    FindClose,
    Seam(usize),
    Bar(u32),
}

struct View {
    gfx: Rc<Gfx>,
    surface: Surface,
    theme: Theme,
    look: Look,
    background: Option<Color>,
    text: Font,
    small: Font,
    glyphs: Font,
    small_glyphs: Font,
    tiny_glyphs: Font,
    scale: f32,
}

struct Find {
    field: Field,
    matches: Vec<Match>,
    current: Option<usize>,
}

/// Where the cursor is seen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Caret {
    /// From the corner of the pane.
    at: (f32, f32),
    /// The line it is on, counted from the first one there is.
    line: i32,
    /// When it came to that line.
    since: Instant,
    /// Shells hide it for a moment with every key. It comes back where it has to be, but it has not changed lines.
    hidden: bool,
}

impl Caret {
    /// A moment later, on its way to `goal`. It only glides along its own line: to another one it goes at once.
    /// `full` is whether the history has no more room, so that lines do not change their number when there is a new one.
    fn follow(self, goal: Caret, full: bool, cell: f32, elapsed: f32) -> Self {
        /// The shell writes its prompt right after a new line, and the cursor goes to the end of it: that is still the
        /// same jump.
        const ARRIVING: Duration = Duration::from_millis(150);
        let returns = full && goal.at.0 < self.at.0 - 1.5 * cell;
        if self.line != goal.line || returns {
            return goal;
        }
        if self.hidden || goal.since.duration_since(self.since) < ARRIVING {
            return Self { since: self.since, ..goal };
        }
        let near = |now: f32, goal: f32| approach(now, goal, elapsed, 45.0, 0.5);
        Self { at: (near(self.at.0, goal.at.0), near(self.at.1, goal.at.1)), since: self.since, ..goal }
    }
}

struct Pane {
    id: u32,
    session: Session,
    area: Cell<RectF>,
    size: Cell<(usize, usize)>,
    title: RefCell<String>,
    /// Lines the text still has to move to be where it belongs.
    glide: Cell<f32>,
    caret: Cell<Option<Caret>>,
    wheel: Cell<f32>,
    /// When it last moved, to show the bar for a moment.
    scrolled: Cell<Option<Instant>>,
    find: RefCell<Option<Find>>,
    ghost: RefCell<Option<String>>,
    /// Until the shell is there.
    early: RefCell<Option<Early>>,
    held: RefCell<Held>,
    /// The line as it will be when the console shows what has just been written, and since when.
    ahead: RefCell<Option<(String, Instant)>>,
}

struct Tab {
    root: RefCell<Node>,
    panes: RefCell<Vec<Rc<Pane>>>,
    focus: Cell<u32>,
}

impl Tab {
    fn pane(&self) -> Option<Rc<Pane>> {
        let panes = self.panes.borrow();
        panes.iter().find(|p| p.id == self.focus.get()).or(panes.first()).cloned()
    }
}

enum Press {
    Spot(Spot),
    Seam(Seam),
    Select(Rc<Pane>),
    /// The program in the pane asked for the mouse.
    Report(Rc<Pane>, u8),
    /// Dragging the bar.
    Bar(Rc<Pane>),
    Field,
}

pub struct Window {
    hwnd: HWND,
    material: Material,
    buttons: frame::Buttons,
    view: RefCell<Option<View>>,
    options: RefCell<TerminalOptions>,
    tabs: RefCell<Vec<Rc<Tab>>>,
    current: Cell<usize>,
    next: Cell<u32>,
    zoom: Cell<f32>,
    /// Colours being tried in the palette.
    trying: Cell<Option<&'static str>>,
    palette: RefCell<Option<Palette>>,
    spots: RefCell<Vec<(Spot, RectF)>>,
    seams: RefCell<Vec<Seam>>,
    hover: Cell<Option<Spot>>,
    press: RefCell<Option<Press>>,
    /// The last clicks, to notice double and triple ones.
    clicks: Cell<(Option<Instant>, POINT, u32)>,
    link: RefCell<Option<Link>>,
    history: RefCell<Vec<String>>,
    focused: Cell<bool>,
    lit: Cell<bool>,
    typed_at: Cell<Instant>,
    /// The key that is being handled does not write anything.
    used: Cell<bool>,
    half: Cell<Option<u16>>,
    clock: Clock,
    before_full: Cell<Option<WINDOWPLACEMENT>>,
    asking: Cell<bool>,
    closing: Cell<bool>,
}

fn invalid(hwnd: HWND) {
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

/// Commands PowerShell remembers, the oldest first.
fn read_history() -> Vec<String> {
    let Some(data) = std::env::var_os("APPDATA") else { return Vec::new() };
    let path = std::path::Path::new(&data).join(r"Microsoft\Windows\PowerShell\PSReadLine\ConsoleHost_history.txt");
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    // Those of several lines are not kept: they cannot be suggested on one.
    let mut lines: Vec<String> = text.lines().filter(|l| !l.ends_with('`') && !l.trim().is_empty()).map(str::to_owned).collect();
    let extra = lines.len().saturating_sub(5000);
    lines.drain(..extra);
    lines
}

/// What is left of the most recent command that begins like this.
fn suggest(history: &[String], typed: &str) -> Option<String> {
    if typed.trim().is_empty() {
        return None;
    }
    history.iter().rev().find(|h| h.len() > typed.len() && h.starts_with(typed)).map(|h| h[typed.len()..].to_owned())
}

/// The next word of a suggestion, with the space before it.
fn first_word(text: &str) -> &str {
    let start = text.len() - text.trim_start().len();
    let end = text[start..].find(char::is_whitespace).map_or(text.len(), |i| start + i);
    &text[..end]
}

impl Window {
    pub fn open(folder: Option<&str>, shell: Option<&str>) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let options = Config::load().terminal;
        // Its real size depends on the font, which depends on the monitor.
        let area = RECT { left: 100, top: 100, right: 1000, bottom: 700 };
        let hwnd = create_window(CLASS, velora_core::i18n::tr("Terminal", "Terminal"), WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, area, None)?;
        let window = Rc::new(Self {
            hwnd,
            material: Material::new(hwnd),
            buttons: frame::Buttons::as_tall_as(STRIP),
            view: RefCell::default(),
            options: RefCell::new(options),
            tabs: RefCell::default(),
            current: Cell::default(),
            next: Cell::new(1),
            zoom: Cell::new(1.0),
            trying: Cell::default(),
            palette: RefCell::default(),
            spots: RefCell::default(),
            seams: RefCell::default(),
            hover: Cell::default(),
            press: RefCell::default(),
            clicks: Cell::new((None, POINT::default(), 0)),
            link: RefCell::default(),
            history: RefCell::new(read_history()),
            focused: Cell::new(true),
            lit: Cell::new(true),
            typed_at: Cell::new(Instant::now()),
            used: Cell::default(),
            half: Cell::default(),
            clock: Clock::default(),
            before_full: Cell::default(),
            asking: Cell::default(),
            closing: Cell::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(window.clone()) as isize);
            material::leave_out_buttons(hwnd);
            frame::apply(hwnd);
            DragAcceptFiles(hwnd, true);
        }
        window.build()?;
        window.first_size();
        window.add_tab(folder, shell);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
            SetTimer(Some(hwnd), TIMER_BLINK, 530, None);
        }
        Ok(window)
    }

    /// Room for a hundred columns and thirty lines, in the middle of the monitor.
    fn first_size(&self) {
        let monitor = self.monitor();
        let (w, h) = {
            let view = self.view.borrow();
            let Some(view) = &*view else { return };
            let pad = self.options.borrow().padding * view.scale;
            let (cw, ch) = view.look.cell;
            ((100.0 * cw + 2.0 * pad) as i32, (30.0 * ch + 2.0 * pad + STRIP * view.scale) as i32)
        };
        let m = monitor.rect;
        let (w, h) = (w.min(width(&m) * 9 / 10), h.min(height(&m) * 8 / 10));
        // Several do not cover each other exactly.
        let step = (28.0 * monitor.scale) as i32 * unsafe { FindWindowExW(None, Some(self.hwnd), CLASS, None) }.is_ok() as i32;
        let (x, y) = (m.left + (width(&m) - w) / 2 + step, m.top + (height(&m) - h) / 2 + step);
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn monitor(&self) -> Monitor {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let all = monitors();
        let inside = |m: &&Monitor| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom;
        all.iter().find(inside).or(all.first()).copied().unwrap_or(Monitor { rect: r, scale: 1.0, primary: true })
    }

    fn client(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        (r.right.max(1), r.bottom.max(1))
    }

    pub fn invalidate(&self) {
        invalid(self.hwnd);
    }

    // Looks.

    fn build(&self) -> Result<()> {
        self.view.replace(None);
        let gfx = Rc::new(Gfx::new()?);
        let (w, h) = self.client();
        let surface = Surface::new(&gfx, self.hwnd, w as u32, h as u32, true)?;
        self.dress(gfx, surface)
    }

    fn dress(&self, gfx: Rc<Gfx>, surface: Surface) -> Result<()> {
        let theme = Theme::load(theme::Surface::App);
        let options = self.options.borrow();
        let scheme = self.trying.get().unwrap_or(&options.scheme);
        let style: TerminalStyle = schemes::find(scheme).unwrap_or_else(|| theme.terminal.clone());
        let s = frame::scale(self.hwnd);
        let look = Look::new(&gfx, &options, style, s, self.zoom.get())?;
        let applied = self.back(&theme, &options, &look.style, s);
        let (font, icons) = (&theme.fonts.text, &theme.fonts.icons);
        let view = View {
            background: applied.background,
            text: gfx.font(font, 12.5 * s, gfx::REGULAR)?,
            small: gfx.font(font, 11.5 * s, gfx::REGULAR)?,
            glyphs: gfx.font(icons, 14.0 * s, gfx::REGULAR)?,
            small_glyphs: gfx.font(icons, 10.0 * s, gfx::REGULAR)?,
            tiny_glyphs: gfx.font(icons, 8.0 * s, gfx::REGULAR)?,
            gfx,
            surface,
            theme,
            look,
            scale: s,
        };
        drop(options);
        self.view.replace(Some(view));
        self.arrange();
        self.fit();
        self.invalidate();
        Ok(())
    }

    /// What is seen behind the text.
    fn back(&self, theme: &Theme, options: &TerminalOptions, style: &TerminalStyle, scale: f32) -> Applied {
        let opacity = options.opacity.clamp(0.0, 100.0);
        let material = MaterialStyle {
            kind: match options.material.as_str() {
                "transparent" => MaterialKind::Transparent,
                "solid" => MaterialKind::Solid,
                _ => MaterialKind::Acrylic,
            },
            tint: style.background.alpha(1.0),
            tint_opacity: opacity,
            // Keeps what is behind from being brighter than the text can stand.
            // A light one needs more, or a dark window behind would turn it grey.
            luminosity: if style.background.luminance() > 0.5 { 78.0 + opacity * 0.2 } else { 45.0 + opacity * 0.5 },
        };
        // Windows 10 leaves the corners of its windows square.
        let shape = if is_windows_11() { Shape::Floating(8.0) } else { Shape::Flat };
        self.material.apply(theme, &material, shape, scale)
    }

    fn restyle(&self) {
        self.link.replace(None);
        let Some(view) = self.view.take() else { return };
        if let Err(e) = self.dress(view.gfx, view.surface) {
            log!("theme: {e}");
            self.rebuild_in(200);
        }
    }

    fn reload(&self) {
        let options = Config::load().terminal;
        let cursor = options.cursor != self.options.borrow().cursor || options.scrollback != self.options.borrow().scrollback;
        self.options.replace(options);
        if cursor {
            let options = self.options.borrow();
            for tab in self.tabs.borrow().iter() {
                tab.panes.borrow().iter().for_each(|p| p.session.set_options(&options));
            }
        }
        self.restyle();
        self.repaint_edge();
    }

    /// Windows 10 only gives the line around the window the colour of the theme when its size changes.
    fn repaint_edge(&self) {
        if is_windows_11() || self.is_zoomed() || unsafe { IsIconic(self.hwnd) }.as_bool() {
            return;
        }
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        for wider in [1, 0] {
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = unsafe { SetWindowPos(self.hwnd, None, 0, 0, width(&r) + wider, height(&r), flags) };
        }
    }

    fn rebuild_in(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, ms, None) };
    }

    // Tabs and panes.

    fn tab(&self) -> Option<Rc<Tab>> {
        self.tabs.borrow().get(self.current.get()).cloned()
    }

    fn pane(&self) -> Option<Rc<Pane>> {
        self.tab()?.pane()
    }

    fn by_id(&self, id: u32) -> Option<(Rc<Tab>, Rc<Pane>)> {
        let tabs = self.tabs.borrow();
        tabs.iter().find_map(|t| t.panes.borrow().iter().find(|p| p.id == id).map(|p| (t.clone(), p.clone())))
    }

    fn start(&self, folder: Option<&str>, shell: Option<&str>) -> Rc<Pane> {
        let options = self.options.borrow();
        let id = self.next.replace(self.next.get() + 1);
        let shell = shell.unwrap_or(&options.shell);
        let (command, variables) = shell::command(&options, shell);
        let folder = shell::folder(folder, &options);
        let size = self.tab().and_then(|t| t.pane()).map_or((100, 30), |p| p.size.get());
        let hwnd = self.hwnd.0 as isize;
        let wake = move || {
            let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), MSG_OUTPUT, WPARAM(id as usize), LPARAM(0)) };
        };
        let size = Size { columns: size.0, lines: size.1 };
        let session = Session::start(&command, folder.as_deref(), &variables, &options, size, wake);
        Rc::new(Pane {
            id,
            session,
            area: Cell::default(),
            size: Cell::new((size.columns, size.lines)),
            title: RefCell::default(),
            glide: Cell::default(),
            caret: Cell::default(),
            wheel: Cell::default(),
            scrolled: Cell::default(),
            find: RefCell::default(),
            ghost: RefCell::default(),
            early: RefCell::new(Some(Early::new(&options, shell, folder.as_deref()))),
            held: RefCell::default(),
            ahead: RefCell::default(),
        })
    }

    fn add_tab(&self, folder: Option<&str>, shell: Option<&str>) {
        let pane = self.start(folder, shell);
        let tab = Tab { root: RefCell::new(Node::Pane(pane.id)), focus: Cell::new(pane.id), panes: RefCell::new(vec![pane]) };
        self.tabs.borrow_mut().push(Rc::new(tab));
        self.show_tab(self.tabs.borrow().len() - 1);
    }

    fn show_tab(&self, index: usize) {
        self.current.set(index);
        self.link.replace(None);
        self.arrange();
        self.fit();
        self.name();
        self.invalidate();
    }

    fn split(&self, down: bool) {
        let Some(tab) = self.tab() else { return };
        let Some(from) = tab.pane() else { return };
        let folder = from.session.state().folder.clone();
        let pane = self.start(folder.as_deref(), None);
        tab.root.borrow_mut().split(from.id, pane.id, down);
        tab.focus.set(pane.id);
        tab.panes.borrow_mut().push(pane);
        self.arrange();
        self.fit();
        self.invalidate();
    }

    /// Whether the user agrees to close things that are still running.
    fn may_close(&self, panes: &[Rc<Pane>]) -> bool {
        let busy = panes.iter().filter(|p| !p.session.state().ended && p.session.pty.is_busy()).count();
        if busy == 0 || !self.options.borrow().confirm {
            return true;
        }
        self.ask(
            '\u{E7BA}',
            tr("Something is still running", "Todavía hay algo en marcha"),
            tr("Closing now will stop it.", "Si cierras ahora, se detendrá."),
            tr("Close anyway", "Cerrar de todos modos"),
            true,
        )
    }

    fn ask(&self, glyph: char, title: &str, text: &str, accept: &str, danger: bool) -> bool {
        if self.asking.replace(true) {
            return false;
        }
        let shown = self.view.borrow().as_ref().map(|v| (v.gfx.clone(), v.theme.clone()));
        let yes = shown.is_some_and(|(gfx, theme)| {
            dialog::ask(&Question { glyph, title, text, accept, danger }, &gfx, &theme, &self.monitor())
        });
        self.asking.set(false);
        yes
    }

    fn close_pane(&self, id: u32) {
        let Some((tab, _)) = self.by_id(id) else { return };
        let left = tab.root.borrow().clone().without(id);
        match left {
            Some(root) => {
                tab.root.replace(root);
                tab.panes.borrow_mut().retain(|p| p.id != id);
                if tab.focus.get() == id {
                    tab.focus.set(tab.panes.borrow().first().map_or(0, |p| p.id));
                }
                self.arrange();
                self.fit();
                self.name();
                self.invalidate();
            }
            None => {
                let index = self.tabs.borrow().iter().position(|t| Rc::ptr_eq(t, &tab));
                if let Some(index) = index {
                    self.remove_tab(index);
                }
            }
        }
    }

    fn remove_tab(&self, index: usize) {
        // Out of the list before it goes, because closing takes a moment.
        let tab = self.tabs.borrow_mut().remove(index);
        let count = self.tabs.borrow().len();
        drop(tab);
        if count == 0 {
            self.closing.set(true);
            let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            return;
        }
        let current = self.current.get();
        self.show_tab(if current > index { current - 1 } else { current.min(count - 1) });
    }

    fn close_tab(&self, index: usize) {
        let panes = self.tabs.borrow().get(index).map(|t| t.panes.borrow().clone());
        if panes.is_some_and(|p| self.may_close(&p)) {
            self.remove_tab(index);
        }
    }

    /// Gives each pane its place.
    fn arrange(&self) {
        let Some(tab) = self.tab() else { return };
        let Some(s) = self.view.borrow().as_ref().map(|v| v.scale) else { return };
        let (w, h) = self.client();
        let whole = rect(0.0, STRIP * s, w as f32, (h as f32 - STRIP * s).max(1.0));
        let (mut panes, mut seams) = (Vec::new(), Vec::new());
        tab.root.borrow().place(whole, s.round().max(1.0), &mut Vec::new(), &mut panes, &mut seams);
        for (id, area) in panes {
            if let Some(pane) = tab.panes.borrow().iter().find(|p| p.id == id) {
                pane.area.set(area);
                pane.caret.set(None);
            }
        }
        self.seams.replace(seams);
    }

    /// Where the first cell of a pane goes.
    fn text_area(&self, pane: &Pane) -> RectF {
        let r = pane.area.get();
        let s = self.view.borrow().as_ref().map_or(1.0, |v| v.scale);
        let pad = (self.options.borrow().padding * s).round();
        // The strip already leaves room above.
        RectF { left: r.left + pad.max(14.0 * s), top: r.top + (pad * 0.35).round(), right: r.right - pad * 0.6, bottom: r.bottom - (pad * 0.6).round() }
    }

    /// Tells each shell how many cells it has.
    fn fit(&self) {
        let Some((cw, ch)) = self.view.borrow().as_ref().map(|v| v.look.cell) else { return };
        let Some(tab) = self.tab() else { return };
        for pane in tab.panes.borrow().iter() {
            let r = self.text_area(pane);
            let size = ((((r.right - r.left) / cw) as usize).max(2), (((r.bottom - r.top) / ch) as usize).max(1));
            if pane.size.replace(size) != size {
                pane.session.resize(Size { columns: size.0, lines: size.1 });
                self.search_again(pane);
            }
        }
    }

    /// What a tab says: the command that runs, or the folder.
    fn title(&self, tab: &Tab) -> String {
        let Some(pane) = tab.pane() else { return String::new() };
        let state = pane.session.state();
        if state.running
            && let Some(command) = state.commands.last().filter(|c| !c.text.is_empty())
        {
            return command.text.lines().next().unwrap_or_default().chars().take(60).collect();
        }
        if let Some(folder) = &state.folder {
            let home = std::env::var("USERPROFILE").unwrap_or_default();
            if folder.eq_ignore_ascii_case(&home) {
                return "~".into();
            }
            let name = folder.trim_end_matches('\\').rsplit(['\\', '/']).next().unwrap_or_default();
            return if name.is_empty() { folder.clone() } else { name.to_owned() };
        }
        let title = pane.title.borrow();
        let short = title.rsplit(['\\', '/']).next().unwrap_or_default();
        if short.is_empty() { "Terminal".into() } else { short.trim_end_matches(".exe").to_owned() }
    }

    fn name(&self) {
        let title = self.tab().map(|t| self.title(&t)).unwrap_or_default();
        let _ = unsafe { SetWindowTextW(self.hwnd, &windows::core::HSTRING::from(format!("{title} — {}", velora_core::i18n::tr("Terminal", "Terminal")))) };
    }

    // Output.

    fn output(&self, id: u32) {
        let Some((tab, pane)) = self.by_id(id) else { return };
        for event in pane.session.events() {
            self.event(&pane, event);
        }
        let (ended, finished, update) = {
            let mut state = pane.session.state();
            state.end_stuck_update();
            (state.ended, std::mem::take(&mut state.finished), state.running)
        };
        if ended {
            return self.close_pane(id);
        }
        self.release(&pane);
        for command in finished {
            // The dock says so when it took a while and the user is somewhere else.
            if !self.focused.get() && command.took.is_some_and(|t| t.as_secs() >= 8) {
                let info = FLASHWINFO { cbSize: size_of::<FLASHWINFO>() as u32, hwnd: self.hwnd, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 3, dwTimeout: 0 };
                let _ = unsafe { FlashWindowEx(&info) };
            }
        }
        if update
            && let Some(command) = pane.session.state().commands.last().map(|c| c.text.clone()).filter(|c| !c.is_empty())
            && self.history.borrow().last() != Some(&command)
        {
            self.history.borrow_mut().push(command);
        }
        if pane.find.borrow().is_some() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_FIND, 150, None) };
        }
        let seen = self.tab().is_some_and(|t| Rc::ptr_eq(&t, &tab));
        if seen {
            self.name();
        }
        self.clock.wake();
        self.invalidate();
    }

    /// Gives the shell what was written while it could not take it.
    fn release(&self, pane: &Pane) {
        if !pane.held.borrow().is_waiting() {
            return;
        }
        let (prompts, running) = {
            let state = pane.session.state();
            // Some shells do not say when they give a prompt: from the first thing they write, everything is for them.
            let silent = state.commands.is_empty() && pane.early.borrow_mut().as_mut().is_none_or(|e| e.is_over(&state));
            let running = if silent { Some(Duration::MAX) } else { None }.or_else(|| state.running.then(|| state.commands.last().and_then(|c| c.started).map_or(Duration::ZERO, |t| t.elapsed())));
            (state.commands.len(), running)
        };
        let text = pane.held.borrow_mut().release(prompts, running);
        if !text.is_empty() {
            pane.session.pty.write(text);
        }
        if pane.held.borrow().is_waiting() {
            // A program that says nothing would never wake it.
            unsafe { SetTimer(Some(self.hwnd), TIMER_HELD, 200, None) };
        }
    }

    fn event(&self, pane: &Pane, event: Event) {
        match event {
            Event::Title(title) => drop(pane.title.replace(title)),
            Event::ResetTitle => pane.title.borrow_mut().clear(),
            Event::PtyWrite(text) => pane.session.pty.write(text),
            Event::ClipboardStore(_, text) => {
                let _ = clipboard::set_text(self.hwnd, &text);
            }
            Event::ColorRequest(index, answer) => {
                let color = self.view.borrow().as_ref().map(|v| match index {
                    0..=15 => v.look.style.colors()[index],
                    257 => v.look.style.background,
                    258 => v.look.style.cursor,
                    _ => v.look.style.text,
                });
                if let Some(color) = color {
                    pane.session.pty.write(answer(to_rgb(color)));
                }
            }
            Event::TextAreaSizeRequest(answer) => {
                let (columns, lines) = pane.size.get();
                let (cw, ch) = self.view.borrow().as_ref().map_or((8.0, 16.0), |v| v.look.cell);
                let size = WindowSize { num_lines: lines as u16, num_cols: columns as u16, cell_width: cw as u16, cell_height: ch as u16 };
                pane.session.pty.write(answer(size));
            }
            _ => {}
        }
    }

    // Painting.

    fn paint(&self) {
        let elapsed = self.clock.frame();
        let mut moving = false;
        let result = match &*self.view.borrow() {
            Some(view) => {
                let mut spots = Vec::new();
                let drawn = view.surface.draw(|c| self.draw(c, view, elapsed, &mut spots, &mut moving));
                self.spots.replace(spots);
                drawn
            }
            None => return,
        };
        self.clock.keep(moving);
        if let Err(e) = result {
            log!("paint: {e}");
            self.rebuild_in(200);
        } else if moving {
            self.invalidate();
        }
    }

    fn draw(&self, c: &Canvas, view: &View, elapsed: f32, spots: &mut Vec<(Spot, RectF)>, moving: &mut bool) -> Result<()> {
        let (w, h) = self.client();
        let (w, h) = (w as f32, h as f32);
        if let Some(background) = view.background {
            c.fill(rect(0.0, 0.0, w, h), background);
        }
        self.strip(c, view, w, spots)?;
        let Some(tab) = self.tab() else { return Ok(()) };
        let several = tab.panes.borrow().len() > 1;
        let faint = view.look.style.text.faded(0.1);
        for (i, seam) in self.seams.borrow().iter().enumerate() {
            let s = 3.0 * view.scale;
            let grip = RectF { left: seam.line.left - s, top: seam.line.top - s, right: seam.line.right + s, bottom: seam.line.bottom + s };
            c.fill(seam.line, if self.hover.get() == Some(Spot::Seam(i)) { view.theme.colors.accent } else { faint });
            spots.push((Spot::Seam(i), grip));
        }
        for pane in tab.panes.borrow().iter() {
            let active = pane.id == tab.focus.get();
            self.draw_pane(c, view, pane, active, several, elapsed, spots, moving)?;
        }
        self.draw_palette(c, view, w, h, spots)
    }

    /// The top of the window: the tabs, and the buttons.
    fn strip(&self, c: &Canvas, view: &View, w: f32, spots: &mut Vec<(Spot, RectF)>) -> Result<()> {
        let s = view.scale;
        let tall = STRIP * s;
        let text = view.look.style.text.alpha(1.0);
        let tabs = self.tabs.borrow();
        let radius = view.theme.shape.radius * s;
        let line = s.floor().max(1.0);
        let mut x = 0.0;
        let each = tab_room(w, tabs.len(), s);
        let alone = tabs.len() == 1;
        for (i, tab) in tabs.iter().enumerate() {
            let title = self.title(tab);
            let layout = view.gfx.layout(&title, &view.text, (each - 46.0 * s).max(10.0), tall)?;
            // One tab is only a title. Several take the room of their names.
            let long = gfx::measure(&layout).0;
            // Alone, it is in line with the text below.
            let left = if alone { (self.options.borrow().padding * s).round().max(14.0 * s) } else { x + 14.0 * s };
            let wide = if alone { (left + long + 6.0 * s).round() } else { tab_width(long, each, s) };
            let r = rect(x, 0.0, wide, tall.round());
            let (current, hot) = (i == self.current.get(), matches!(self.hover.get(), Some(Spot::Tab(t) | Spot::CloseTab(t)) if t == i));
            // The one in use is part of what is below: the others, and the rest of the strip, are behind.
            if !alone && !current {
                c.fill(r, text.faded(if hot { 0.13 } else { STRIP_TINT }));
            }
            if !current && i + 1 != self.current.get() {
                c.fill(rect(r.right - line, 10.0 * s, line, tall - 20.0 * s), text.faded(0.14));
            }
            c.text(&layout, left.round(), 0.0, text.faded(if current { 0.92 } else { 0.55 }));
            spots.push((Spot::Tab(i), r));
            // On the others it only gets in the way, and so it does on one that is too narrow to click on.
            if !alone && (current || hot) && wide >= 46.0 * s {
                let close = rect(r.right - 26.0 * s, (tall - 20.0 * s) / 2.0, 20.0 * s, 20.0 * s);
                if self.hover.get() == Some(Spot::CloseTab(i)) {
                    c.fill_round(close, radius, text.faded(0.12));
                }
                self.centred(c, view, "\u{E8BB}", &view.tiny_glyphs, close, text.faded(if hot { 0.8 } else { 0.6 }))?;
                spots.push((Spot::CloseTab(i), close));
            }
            x += wide;
        }
        if !alone {
            c.fill(rect(x, 0.0, (w - x).max(0.0), tall.round()), text.faded(STRIP_TINT));
        }
        x += 6.0 * s;
        for (spot, glyph) in [(Spot::NewTab, '\u{E710}'), (Spot::Menu, '\u{E70D}')] {
            let r = rect(x, (tall - 22.0 * s) / 2.0, 22.0 * s, 22.0 * s);
            let hot = self.hover.get() == Some(spot);
            if hot {
                c.fill_round(r, radius, text.faded(0.1));
            }
            self.centred(c, view, &glyph.to_string(), &view.small_glyphs, r, text.faded(if hot { 0.9 } else { 0.5 }))?;
            spots.push((spot, r));
            x = r.right + 2.0 * s;
        }
        self.buttons.draw_in(text, self.hwnd, c, &view.gfx, &view.theme, w)
    }

    fn centred(&self, c: &Canvas, view: &View, text: &str, font: &Font, r: RectF, color: Color) -> Result<()> {
        let layout = view.gfx.layout(text, font, r.right - r.left + 40.0, r.bottom - r.top)?;
        c.text(&layout, (r.left + (r.right - r.left - gfx::measure(&layout).0) / 2.0).round(), r.top.round(), color);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pane(&self, c: &Canvas, view: &View, pane: &Rc<Pane>, active: bool, several: bool, elapsed: f32, spots: &mut Vec<(Spot, RectF)>, moving: &mut bool) -> Result<()> {
        let s = view.scale;
        let area = self.text_area(pane);
        let options = self.options.borrow();
        let real = pane.session.state();
        let mut early = pane.early.borrow_mut();
        if early.as_mut().is_some_and(|e| e.is_over(&real)) {
            *early = None;
        }
        let state = match early.as_mut() {
            Some(early) => {
                *moving |= early.is_ending();
                early.picture(&options, pane.size.get())
            }
            None => &*real,
        };
        let (cw, ch) = view.look.cell;
        let term = &state.term;
        let glide = approach(pane.glide.get(), 0.0, elapsed, 24.0, 0.01);
        pane.glide.set(if options.smooth { glide } else { 0.0 });
        *moving |= pane.glide.get() != 0.0;
        let offset = (term.grid().display_offset() as f32 + pane.glide.get()).max(0.0);

        // The cursor goes to its place in a moment, so that the eye can follow it.
        let point = term.grid().cursor.point;
        let history = term.history_size();
        let goal = Caret { at: (point.column.0 as f32 * cw, (point.line.0 as f32 + offset) * ch), line: history as i32 + point.line.0, since: Instant::now(), hidden: false };
        let shown = term.mode().contains(TermMode::SHOW_CURSOR) && goal.at.1 < area.bottom - area.top;
        let full = history as f64 >= options.scrollback;
        let seen = pane.caret.get().filter(|_| shown && options.smooth).map_or(goal, |now| now.follow(goal, full, cw, elapsed));
        pane.caret.set(if shown { Some(seen) } else { pane.caret.get().map(|c| Caret { hidden: true, ..c }) });
        *moving |= shown && seen.at != goal.at;

        let ghost = (options.suggestions && active && offset == 0.0)
            .then(|| state.typed().and_then(|typed| suggest(&self.history.borrow(), &typed)))
            .flatten();
        let find = pane.find.borrow();
        let link = self.link.borrow().as_ref().filter(|_| active).map(|l| l.range);
        c.clipped(pane.area.get(), || {
            Scene {
                gfx: &view.gfx,
                look: &view.look,
                state,
                area,
                offset,
                focused: self.focused.get() && active && self.palette.borrow().is_none(),
                cursor: shown.then_some((area.left + seen.at.0, area.top + seen.at.1)),
                lit: self.lit.get() || !options.cursor_blink,
                ghost: ghost.as_deref(),
                matches: find.as_ref().map_or(&[], |f| &f.matches),
                current: find.as_ref().and_then(|f| f.current),
                link: link.as_ref(),
                marks: options.marks,
            }
            .draw(c);
            // The ones not in use step back a little.
            if several && !active {
                c.fill(pane.area.get(), view.look.style.background.alpha(0.28));
            }
        });
        pane.ghost.replace(ghost);

        let history = term.history_size() as f32;
        let recent = pane.scrolled.get().is_some_and(|t| t.elapsed().as_millis() < 900);
        let hot = matches!(self.hover.get(), Some(Spot::Bar(id)) if id == pane.id);
        let dragging = matches!(&*self.press.borrow(), Some(Press::Bar(p)) if p.id == pane.id);
        if history > 0.0 && !term.mode().contains(TermMode::ALT_SCREEN) {
            let r = pane.area.get();
            let track = rect(r.right - 12.0 * s, area.top, 12.0 * s, area.bottom - area.top);
            spots.push((Spot::Bar(pane.id), track));
            if recent || hot || dragging || offset > 0.0 {
                let (at, long) = thumb(&track, term.screen_lines() as f32, history, offset, 28.0 * s);
                let wide = if hot || dragging { 6.0 } else { 3.0 } * s;
                let color = view.look.style.text.faded(if hot || dragging { 0.5 } else { 0.28 });
                c.fill_round(rect(track.right - wide - 3.0 * s, at, wide, long), wide / 2.0, color);
            }
            if recent {
                *moving = true;
            }
        }
        drop((early, real));
        drop(find);
        self.draw_find(c, view, pane, active, spots)
    }

    /// A floating box, for the palette and the search.
    fn sheet(&self, c: &Canvas, view: &View, r: RectF) {
        let (s, style) = (view.scale, &view.look.style);
        let shade = Color::rgba(0, 0, 0, 26);
        for i in 1..=5 {
            let grow = i as f32 * 2.0 * s;
            let r = RectF { left: r.left - grow, top: r.top - grow * 0.4, right: r.right + grow, bottom: r.bottom + grow * 1.3 };
            c.fill_round(r, 8.0 * s + grow, shade.faded(0.55));
        }
        // The background of the text, a little closer to the light.
        let mix = |a: f32, b: f32| a + (b - a) * 0.06;
        let (b, t) = (style.background, style.text);
        let color = Color { r: mix(b.r, t.r), g: mix(b.g, t.g), b: mix(b.b, t.b), a: 0.985 };
        c.fill_round(r, 8.0 * s, color);
        c.stroke_round(r, 8.0 * s, s.round().max(1.0), t.faded(0.14));
    }

    fn field_look<'a>(&self, view: &'a View) -> FieldLook<'a> {
        let style = &view.look.style;
        FieldLook { font: &view.text, text: style.text.alpha(1.0), hint: style.text.faded(0.45), selection: style.selection, caret: style.cursor }
    }

    fn draw_find(&self, c: &Canvas, view: &View, pane: &Pane, active: bool, spots: &mut Vec<(Spot, RectF)>) -> Result<()> {
        let mut find = pane.find.borrow_mut();
        let Some(find) = &mut *find else { return Ok(()) };
        let s = view.scale;
        let area = pane.area.get();
        let wide = (360.0 * s).min(area.right - area.left - 24.0 * s);
        let r = rect((area.right - wide - 16.0 * s).round(), area.top + 6.0 * s, wide, 38.0 * s);
        self.sheet(c, view, r);
        let count = match (find.current, find.matches.len()) {
            _ if find.field.is_empty() => String::new(),
            (_, 0) => tr("Nothing", "Nada").to_owned(),
            (Some(i), n) => format!("{}/{n}", i + 1),
            (None, n) => n.to_string(),
        };
        let layout = view.gfx.layout(&count, &view.small, 100.0 * s, r.bottom - r.top)?;
        let mut right = r.right - 6.0 * s;
        for (spot, glyph) in [(Spot::FindClose, '\u{E8BB}'), (Spot::FindNext, '\u{E70D}'), (Spot::FindPrevious, '\u{E70E}')] {
            let b = rect(right - 28.0 * s, r.top + 5.0 * s, 28.0 * s, 28.0 * s);
            if self.hover.get() == Some(spot) {
                c.fill_round(b, 4.0 * s, view.look.style.text.faded(0.1));
            }
            self.centred(c, view, &glyph.to_string(), &view.small_glyphs, b, view.look.style.text.faded(0.8))?;
            if active {
                spots.push((spot, b));
            }
            right = b.left;
        }
        right -= gfx::measure(&layout).0 + 8.0 * s;
        c.text(&layout, right.round(), r.top, view.look.style.text.faded(0.55));
        let field = RectF { left: r.left + 14.0 * s, right: right - 8.0 * s, ..r };
        let lit = self.lit.get() && active && self.focused.get();
        find.field.draw(c, &view.gfx, field, &self.field_look(view), tr("Find", "Buscar"), lit)
    }

    fn palette_area(&self, view: &View, w: f32, h: f32, rows: usize) -> RectF {
        let s = view.scale;
        let wide = (560.0 * s).min(w - 40.0 * s);
        let tall = (52.0 + rows as f32 * PALETTE_ROW + if rows > 0 { 8.0 } else { 0.0 }) * s;
        rect(((w - wide) / 2.0).round(), (STRIP * s + (h * 0.06)).round(), wide, tall)
    }

    fn draw_palette(&self, c: &Canvas, view: &View, w: f32, h: f32, spots: &mut Vec<(Spot, RectF)>) -> Result<()> {
        let mut palette = self.palette.borrow_mut();
        let Some(palette) = &mut *palette else { return Ok(()) };
        let s = view.scale;
        let text = view.look.style.text.alpha(1.0);
        let rows = palette.len().min(ROWS);
        let r = self.palette_area(view, w, h, rows);
        self.sheet(c, view, r);
        let field = RectF { left: r.left + 18.0 * s, top: r.top, right: r.right - 18.0 * s, bottom: r.top + 48.0 * s };
        palette.field.draw(c, &view.gfx, field, &self.field_look(view), tr("What do you want to do?", "¿Qué quieres hacer?"), self.lit.get())?;
        c.fill(rect(r.left, r.top + 48.0 * s, r.right - r.left, s.round().max(1.0)), text.faded(0.1));
        for i in palette.first..(palette.first + rows).min(palette.len()) {
            let Some(entry) = palette.get(i) else { break };
            let top = r.top + (52.0 + (i - palette.first) as f32 * PALETTE_ROW) * s;
            let row = rect(r.left + 6.0 * s, top, r.right - r.left - 12.0 * s, PALETTE_ROW * s);
            if i == palette.selected {
                c.fill_round(row, 5.0 * s, text.faded(0.1));
            }
            let glyph = rect(row.left + 6.0 * s, row.top, 28.0 * s, row.bottom - row.top);
            self.centred(c, view, &entry.glyph.to_string(), &view.glyphs, glyph, text.faded(0.7))?;
            let keys = view.gfx.layout(&entry.keys, &view.small, 160.0 * s, row.bottom - row.top)?;
            let wide = gfx::measure(&keys).0;
            c.text(&keys, (row.right - wide - 12.0 * s).round(), row.top, text.faded(0.45));
            let label = view.gfx.layout(&entry.label, &view.text, row.right - row.left - wide - 70.0 * s, row.bottom - row.top)?;
            c.text(&label, glyph.right + 8.0 * s, row.top, text.faded(0.95));
            spots.push((Spot::Row(i), row));
        }
        Ok(())
    }

    // Doing things.

    fn run(&self, action: Action) {
        let pane = self.pane();
        match action {
            Action::Palette => {
                self.palette.replace(Some(Palette::new()));
                self.wake();
            }
            Action::NewTab | Action::NewTabWith(_) => {
                let folder = pane.and_then(|p| p.session.state().folder.clone());
                let shell = if let Action::NewTabWith(shell) = action { Some(shell) } else { None };
                self.add_tab(folder.as_deref(), shell);
            }
            Action::NewWindow => {
                process::open_terminal(pane.and_then(|p| p.session.state().folder.clone()).as_deref());
            }
            Action::CloseTab => self.close_tab(self.current.get()),
            Action::NextTab | Action::PreviousTab => {
                let count = self.tabs.borrow().len();
                let step = if action == Action::NextTab { 1 } else { count - 1 };
                self.show_tab((self.current.get() + step) % count);
            }
            Action::SplitRight => self.split(false),
            Action::SplitDown => self.split(true),
            Action::ClosePane => {
                if let Some(pane) = pane
                    && self.may_close(std::slice::from_ref(&pane))
                {
                    self.close_pane(pane.id);
                }
            }
            Action::NextPane => {
                let Some(tab) = self.tab() else { return };
                let panes = tab.panes.borrow();
                let at = panes.iter().position(|p| p.id == tab.focus.get()).unwrap_or(0);
                tab.focus.set(panes[(at + 1) % panes.len()].id);
            }
            Action::Copy => {
                self.copy();
            }
            Action::Paste => self.paste(),
            Action::SelectAll => {
                let Some(pane) = pane else { return };
                let mut state = pane.session.state();
                let (top, bottom, last) = (state.term.topmost_line(), state.term.bottommost_line(), state.term.last_column());
                let mut selection = Selection::new(SelectionType::Simple, Point::new(top, Column(0)), Side::Left);
                selection.update(Point::new(bottom, last), Side::Right);
                state.term.selection = Some(selection);
            }
            Action::Find => {
                let Some(pane) = pane else { return };
                let selected = pane.session.state().term.selection_to_string().filter(|t| !t.contains('\n'));
                let mut find = pane.find.borrow_mut();
                let find = find.get_or_insert_with(|| Find { field: Field::default(), matches: Vec::new(), current: None });
                if let Some(selected) = selected {
                    find.field.set(&selected);
                }
                find.field.select_all();
            }
            Action::Clear => {
                let Some(pane) = pane else { return };
                {
                    let mut state = pane.session.state();
                    state.term.grid_mut().clear_history();
                    state.term.selection = None;
                }
                // The shell writes its prompt again, at the top.
                pane.session.pty.write("\x0c");
            }
            Action::Bigger | Action::Smaller | Action::NormalSize => {
                let zoom = match action {
                    Action::Bigger => self.zoom.get() * 1.1,
                    Action::Smaller => self.zoom.get() / 1.1,
                    _ => 1.0,
                };
                self.zoom.set(zoom.clamp(0.4, 5.0));
                self.restyle();
            }
            Action::PreviousCommand | Action::NextCommand => {
                let Some(pane) = pane else { return };
                self.jump(&pane, action == Action::NextCommand);
            }
            Action::CopyOutput => {
                if let Some(output) = pane.and_then(|p| p.session.state().last_output()) {
                    let _ = clipboard::set_text(self.hwnd, &output);
                }
            }
            Action::OpenFolder => {
                if let Some(folder) = pane.and_then(|p| p.session.state().folder.clone()) {
                    process::open_folder(&folder);
                }
            }
            Action::MoreOpaque | Action::LessOpaque => {
                let step = if action == Action::MoreOpaque { 8.0 } else { -8.0 };
                let opacity = (self.options.borrow().opacity + step).clamp(0.0, 100.0);
                config::set("terminal.opacity", f64::from(opacity).into());
            }
            Action::FullScreen => self.full_screen(),
            Action::Settings => {
                process::open_velora_settings("terminal");
            }
            Action::Scheme(id) => config::set("terminal.scheme", id.into()),
        }
        self.wake();
    }

    /// Shows the cursor and paints.
    fn wake(&self) {
        self.lit.set(true);
        self.typed_at.set(Instant::now());
        self.clock.wake();
        self.invalidate();
    }

    fn copy(&self) -> bool {
        let Some(pane) = self.pane() else { return false };
        let mut state = pane.session.state();
        let Some(text) = state.term.selection_to_string().filter(|t| !t.is_empty()) else { return false };
        state.term.selection = None;
        drop(state);
        if let Err(e) = clipboard::set_text(self.hwnd, &text) {
            log!("copy: {e}");
        }
        true
    }

    fn paste(&self) {
        let Some(pane) = self.pane() else { return };
        let Some(text) = clipboard::text(self.hwnd) else {
            // Programs such as Claude Code take a picture by the name of its file.
            let mut files = clipboard::files(self.hwnd);
            files.extend(if files.is_empty() { self.keep_picture() } else { None });
            return self.paste_files(&files);
        };
        let bracketed = pane.session.state().term.mode().contains(TermMode::BRACKETED_PASTE);
        let lines = text.trim_end().lines().count();
        if lines > 1 && !bracketed && self.options.borrow().confirm {
            let title = velora_core::i18n::fill(velora_core::i18n::plural(lines as u64, ("Paste {} line?", "¿Pegar {} línea?"), ("Paste {} lines?", "¿Pegar {} líneas?")), &[&lines.to_string()]);
            let text = tr("Each one may run as soon as it is pasted.", "Cada una puede ejecutarse nada más pegarla.");
            if !self.ask('\u{E77F}', &title, text, tr("Paste", "Pegar"), false) {
                return;
            }
        }
        // One line does not run on its own.
        let text = if lines <= 1 { text.trim_end_matches(['\r', '\n']) } else { &text };
        self.send(&pane, &keys::paste(text, bracketed));
    }

    fn paste_files(&self, files: &[String]) {
        let Some(pane) = self.pane().filter(|_| !files.is_empty()) else { return };
        let shell = self.options.borrow().shell.clone();
        let text = files.iter().map(|f| keys::path(f, &shell)).collect::<Vec<_>>().join(" ");
        let bracketed = pane.session.state().term.mode().contains(TermMode::BRACKETED_PASTE);
        // Whoever knows that it is pasted looks at the whole of it. In a command, something else may follow.
        let text = if bracketed { text } else { text + " " };
        self.send(&pane, &keys::paste(&text, bracketed));
    }

    /// Saves the picture that is in the clipboard as a file, and returns which one.
    fn keep_picture(&self) -> Option<String> {
        const DAYS: u64 = 3;
        let sample = || cfg!(debug_assertions).then(|| std::fs::read(log::data_dir().join("clipboard.png")).ok()).flatten();
        let picture = sample().or_else(|| clipboard::picture(self.hwnd))?;
        let folder = std::env::temp_dir().join("Velora");
        let save = || -> std::io::Result<String> {
            std::fs::create_dir_all(&folder)?;
            // Those of other days have already been seen.
            for old in std::fs::read_dir(&folder)?.flatten() {
                let ours = old.file_name().to_string_lossy().starts_with("image-");
                let age = old.metadata()?.modified()?.elapsed().unwrap_or_default();
                if ours && age.as_secs() > DAYS * 24 * 3600 {
                    let _ = std::fs::remove_file(old.path());
                }
            }
            let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let name = format!("image-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
            let view = self.view.borrow();
            let wic = &view.as_ref().ok_or(std::io::ErrorKind::NotFound)?.gfx.wic;
            // Not every program reads the pictures of Windows.
            let png = if picture.starts_with(b"\x89PNG") { picture } else { gfx::pixels_from_memory(wic, &picture).and_then(|p| gfx::png(wic, &p)).map_err(std::io::Error::other)? };
            std::fs::write(folder.join(&name), png)?;
            Ok(folder.join(name).to_string_lossy().into_owned())
        };
        save().inspect_err(|e| log!("paste a picture: {e}")).ok()
    }

    /// Sends something the user wrote.
    fn send(&self, pane: &Pane, text: &str) {
        {
            let mut state = pane.session.state();
            state.term.selection = None;
            state.term.scroll_display(Scroll::Bottom);
        }
        pane.glide.set(0.0);
        // Only what is added at the end can be known.
        let plain = !text.chars().any(char::is_control);
        let line = self.line(pane).filter(|_| plain).map(|line| (line + text, Instant::now()));
        pane.ahead.replace(line);
        let early = pane.early.borrow_mut().as_mut().map(|early| early.wrote(text)).is_some();
        let text = pane.held.borrow_mut().pass(text, early);
        if !text.is_empty() {
            pane.session.pty.write(text);
        }
        self.lit.set(true);
        self.typed_at.set(Instant::now());
    }

    /// What the user has written so far, even if the console does not show it yet.
    fn line(&self, pane: &Pane) -> Option<String> {
        if let Some(early) = &*pane.early.borrow() {
            return Some(early.line().to_owned());
        }
        let seen = pane.session.state().typed();
        let ahead = pane.ahead.borrow();
        match &*ahead {
            Some((line, since)) if since.elapsed().as_millis() < 300 && seen.as_ref().is_none_or(|s| line.starts_with(s.as_str())) => Some(line.clone()),
            _ => seen,
        }
    }

    /// The rest of the command that is being suggested.
    fn suggestion(&self, pane: &Pane) -> Option<String> {
        // Without one on screen there is nothing to accept.
        pane.ghost.borrow().as_ref()?;
        suggest(&self.history.borrow(), &self.line(pane)?)
    }

    fn scroll(&self, pane: &Pane, lines: i32) {
        let moved = {
            let mut state = pane.session.state();
            let before = state.term.grid().display_offset() as i32;
            state.term.scroll_display(Scroll::Delta(lines));
            state.term.grid().display_offset() as i32 - before
        };
        if moved != 0 {
            // It starts from where it was seen.
            pane.glide.set((pane.glide.get() - moved as f32).clamp(-60.0, 60.0));
        }
        pane.scrolled.set(Some(Instant::now()));
        self.link.replace(None);
        self.clock.wake();
        self.invalidate();
    }

    fn jump(&self, pane: &Pane, down: bool) {
        let to = {
            let state = pane.session.state();
            let offset = state.term.grid().display_offset() as i32;
            let found = state.next_prompt(Line(-offset), down);
            found.map(|line| offset + line.0).map(|move_by| if down && state.term.grid().display_offset() == 0 { 0 } else { -move_by })
        };
        match to {
            Some(lines) => self.scroll(pane, lines),
            None if down => {
                let offset = pane.session.state().term.grid().display_offset() as i32;
                self.scroll(pane, -offset);
            }
            None => {}
        }
    }

    fn is_zoomed(&self) -> bool {
        unsafe { IsZoomed(self.hwnd) }.as_bool()
    }

    fn full_screen(&self) {
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE);
            match self.before_full.take() {
                Some(before) => {
                    SetWindowLongPtrW(self.hwnd, GWL_STYLE, style | WS_OVERLAPPEDWINDOW.0 as isize);
                    let _ = SetWindowPlacement(self.hwnd, &before);
                    frame::apply(self.hwnd);
                }
                None => {
                    let mut now = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                    let _ = GetWindowPlacement(self.hwnd, &mut now);
                    self.before_full.set(Some(now));
                    let m = self.monitor().rect;
                    SetWindowLongPtrW(self.hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW.0 as isize));
                    let _ = SetWindowPos(self.hwnd, None, m.left, m.top, width(&m), height(&m), SWP_NOZORDER | SWP_FRAMECHANGED);
                }
            }
        }
    }

    // Search.

    fn search_again(&self, pane: &Pane) {
        let mut find = pane.find.borrow_mut();
        let Some(find) = &mut *find else { return };
        let before = find.current.and_then(|i| find.matches.get(i)).map(|m| *m.start());
        find.matches.clear();
        find.current = None;
        if find.field.is_empty() {
            return;
        }
        // What the user writes means itself.
        let mut pattern = String::new();
        for c in find.field.text().chars() {
            if c.is_ascii_punctuation() {
                pattern.push('\\');
            }
            pattern.push(c);
        }
        let Ok(mut regex) = RegexSearch::new(&pattern) else { return };
        let state = pane.session.state();
        let term = &state.term;
        const MOST: usize = 5000;
        let (start, end) = (Point::new(term.topmost_line(), Column(0)), Point::new(term.bottommost_line(), term.last_column()));
        find.matches = RegexIter::new(start, end, Direction::Right, term, &mut regex).take(MOST).collect();
        // The one it was on, or the last one that is seen.
        let floor = before.unwrap_or(Point::new(Line(term.screen_lines() as i32 - 1 - term.grid().display_offset() as i32), term.last_column()));
        find.current = find.matches.iter().rposition(|m| *m.start() <= floor).or(if find.matches.is_empty() { None } else { Some(0) });
    }

    fn show_match(&self, pane: &Pane, step: isize) {
        let lines = {
            let mut find = pane.find.borrow_mut();
            let Some(find) = &mut *find else { return };
            let count = find.matches.len() as isize;
            if count == 0 {
                return;
            }
            let next = (find.current.unwrap_or(0) as isize + step).rem_euclid(count) as usize;
            find.current = Some(next);
            let line = find.matches[next].start().line.0;
            let state = pane.session.state();
            let (offset, tall) = (state.term.grid().display_offset() as i32, state.term.screen_lines() as i32);
            let row = line + offset;
            // Left alone while it can be seen. Otherwise, to the middle.
            if (1..tall - 1).contains(&row) { 0 } else { tall / 2 - row }
        };
        self.scroll(pane, lines);
    }

    // Keyboard.

    /// Handles a key. Returns whether it was used, so that what it writes is ignored.
    fn on_key(&self, key: VIRTUAL_KEY) -> bool {
        let mods = Mods::now();
        if matches!(key, VK_CONTROL | VK_SHIFT | VK_MENU | VK_LWIN | VK_RWIN | VK_CAPITAL) {
            self.look_for_link(mods.ctrl || key == VK_CONTROL);
            return false;
        }
        self.wake();
        if self.palette.borrow().is_some() {
            return self.palette_key(key, mods);
        }
        let Some(pane) = self.pane() else { return false };
        if pane.find.borrow().is_some() && self.find_key(&pane, key, mods) {
            return true;
        }
        // Copies what is selected, and interrupts when nothing is.
        if key == VK_C && mods.ctrl && !mods.shift && !mods.alt && self.copy() {
            return true;
        }
        let page = || pane.session.state().term.screen_lines() as i32 - 1;
        if mods.shift && !mods.ctrl && !mods.alt && !pane.session.state().term.mode().contains(TermMode::ALT_SCREEN) {
            let lines = match key {
                VK_PRIOR => Some(page()),
                VK_NEXT => Some(-page()),
                VK_HOME => Some(i32::MAX / 2),
                VK_END => Some(-(i32::MAX / 2)),
                _ => None,
            };
            if let Some(lines) = lines {
                self.scroll(&pane, lines);
                return true;
            }
        }
        if let Some(action) = actions::shortcut(key, mods) {
            // Programs that take the whole screen have their own use for the arrows.
            let arrows = matches!(action, Action::PreviousCommand | Action::NextCommand);
            if !(arrows && pane.session.state().term.mode().contains(TermMode::ALT_SCREEN)) {
                self.run(action);
                return true;
            }
        }
        // The rest of a suggestion, or its next word.
        if matches!(key, VK_RIGHT | VK_END | VK_TAB)
            && let Some(ghost) = self.suggestion(&pane)
        {
            let taken = match key {
                VK_RIGHT | VK_END | VK_TAB if mods.none() => Some(ghost.as_str()),
                VK_RIGHT if mods.ctrl && !mods.shift && !mods.alt => Some(first_word(&ghost)),
                _ => None,
            };
            if let Some(text) = taken {
                self.send(&pane, text);
                return true;
            }
        }
        match keys::special(key, mods) {
            Some(text) => {
                self.send(&pane, &text);
                true
            }
            None => false,
        }
    }

    fn palette_key(&self, key: VIRTUAL_KEY, mods: Mods) -> bool {
        let mut chosen = None;
        {
            let mut palette = self.palette.borrow_mut();
            let Some(palette) = &mut *palette else { return false };
            match key {
                VK_ESCAPE => chosen = Some(None),
                VK_P if mods.ctrl && mods.shift => chosen = Some(None),
                VK_RETURN => chosen = Some(palette.get(palette.selected).map(|e| e.action)),
                VK_DOWN => palette.step(1),
                VK_UP => palette.step(-1),
                VK_NEXT => palette.step((ROWS as isize).min(palette.len() as isize - 1 - palette.selected as isize)),
                VK_PRIOR => palette.step(-(ROWS as isize).min(palette.selected as isize)),
                _ => match palette.field.key(key, self.hwnd) {
                    Some(Change::Edited) => palette.filter(),
                    Some(Change::Moved) => {}
                    None => return false,
                },
            }
        }
        match chosen {
            Some(action) => self.close_palette(action),
            None => self.try_scheme(),
        }
        true
    }

    fn close_palette(&self, action: Option<Action>) {
        self.palette.replace(None);
        let tried = self.trying.take().is_some();
        match action {
            Some(action) => self.run(action),
            None if tried => self.restyle(),
            None => {}
        }
        self.invalidate();
    }

    /// Colours are seen as soon as they are selected.
    fn try_scheme(&self) {
        let wanted = self.palette.borrow().as_ref().and_then(|p| p.get(p.selected)).and_then(|e| match e.action {
            Action::Scheme(id) => Some(id),
            _ => None,
        });
        if self.trying.replace(wanted) != wanted {
            self.restyle();
        }
        self.invalidate();
    }

    fn find_key(&self, pane: &Rc<Pane>, key: VIRTUAL_KEY, mods: Mods) -> bool {
        match key {
            VK_ESCAPE => drop(pane.find.replace(None)),
            VK_RETURN | VK_F3 => self.show_match(pane, if mods.shift { 1 } else { -1 }),
            VK_UP => self.show_match(pane, -1),
            VK_DOWN => self.show_match(pane, 1),
            _ => {
                let change = pane.find.borrow_mut().as_mut().and_then(|f| f.field.key(key, self.hwnd));
                match change {
                    Some(Change::Edited) => self.searched(pane),
                    Some(Change::Moved) => {}
                    None => return false,
                }
            }
        }
        self.invalidate();
        true
    }

    fn searched(&self, pane: &Pane) {
        self.search_again(pane);
        self.show_match(pane, 0);
    }

    fn on_char(&self, unit: u16, alt: bool) {
        let filtered = self.palette.borrow_mut().as_mut().map(|palette| {
            let typed = palette.field.typed(unit);
            if typed {
                palette.filter();
            }
            typed
        });
        if let Some(typed) = filtered {
            if typed {
                self.try_scheme();
            }
            return;
        }
        let Some(pane) = self.pane() else { return };
        let in_find = pane.find.borrow().is_some();
        if in_find {
            let edited = pane.find.borrow_mut().as_mut().is_some_and(|f| f.field.typed(unit));
            if edited {
                self.searched(&pane);
                self.invalidate();
            }
            return;
        }
        let units: Vec<u16> = match (self.half.take(), unit) {
            (_, 0xD800..=0xDBFF) => return self.half.set(Some(unit)),
            (Some(high), 0xDC00..=0xDFFF) => vec![high, unit],
            _ => vec![unit],
        };
        let mut text = String::from_utf16_lossy(&units);
        if alt {
            text.insert(0, '\x1b');
        }
        self.send(&pane, &text);
        self.clock.wake();
        self.invalidate();
    }

    // Mouse.

    fn hit(&self, p: POINT) -> Option<Spot> {
        // The last ones are on top.
        self.spots.borrow().iter().rev().find(|(_, r)| contains(r, p.x as f32, p.y as f32)).map(|(s, _)| *s)
    }

    fn is_caption(&self, p: POINT) -> bool {
        let Some(s) = self.view.borrow().as_ref().map(|v| v.scale) else { return false };
        (p.y as f32) < STRIP * s && self.palette.borrow().is_none() && !matches!(self.hit(p), Some(Spot::Tab(_) | Spot::CloseTab(_) | Spot::NewTab | Spot::Menu)) || {
            // A single tab is just the title.
            (p.y as f32) < STRIP * s && self.palette.borrow().is_none() && self.tabs.borrow().len() == 1 && matches!(self.hit(p), Some(Spot::Tab(_)))
        }
    }

    fn pane_at(&self, p: POINT) -> Option<Rc<Pane>> {
        let tab = self.tab()?;
        let panes = tab.panes.borrow();
        panes.iter().find(|pane| contains(&pane.area.get(), p.x as f32, p.y as f32)).cloned()
    }

    /// The cell under a point, which half of it, and the row of the screen.
    fn cell(&self, pane: &Pane, p: POINT) -> (Point, Side, usize) {
        let area = self.text_area(pane);
        let (cw, ch) = self.view.borrow().as_ref().map_or((8.0, 16.0), |v| v.look.cell);
        let state = pane.session.state();
        let (columns, lines) = (state.term.columns(), state.term.screen_lines());
        let x = ((p.x as f32 - area.left) / cw).max(0.0);
        let column = (x as usize).min(columns - 1);
        let side = if x.fract() < 0.5 && (x as usize) < columns { Side::Left } else { Side::Right };
        let row = (((p.y as f32 - area.top) / ch).max(0.0) as usize).min(lines - 1);
        (Point::new(Line(row as i32 - state.term.grid().display_offset() as i32), Column(column)), side, row)
    }

    fn report(&self, pane: &Pane, button: u8, pressed: bool, p: POINT) {
        let (point, _, row) = self.cell(pane, p);
        pane.session.pty.write(keys::mouse(button, pressed, (point.column.0, row), Mods { shift: false, ..Mods::now() }));
    }

    /// Whether the program in a pane wants the mouse. Shift keeps it for the terminal.
    fn wants_mouse(&self, pane: &Pane) -> bool {
        !key_down(VK_SHIFT.0) && pane.session.state().term.mode().intersects(TermMode::MOUSE_MODE)
    }

    fn on_left_down(&self, p: POINT) {
        self.wake();
        unsafe { SetCapture(self.hwnd) };
        let spot = self.hit(p);
        if self.palette.borrow().is_some()
            && !matches!(spot, Some(Spot::Row(_))) {
                let inside = self.view.borrow().as_ref().is_some_and(|view| {
                    let (w, h) = self.client();
                    let r = self.palette_area(view, w as f32, h as f32, self.palette.borrow().as_ref().map_or(0, |p| p.len().min(ROWS)));
                    contains(&r, p.x as f32, p.y as f32)
                });
                if !inside {
                    self.close_palette(None);
                }
                return;
            }
        match spot {
            Some(Spot::Seam(i)) => {
                let seam = self.seams.borrow().get(i).cloned();
                self.press.replace(seam.map(Press::Seam));
            }
            Some(Spot::Bar(id)) => {
                let Some((_, pane)) = self.by_id(id) else { return };
                self.press.replace(Some(Press::Bar(pane.clone())));
                self.drag_bar(&pane, p);
            }
            Some(Spot::Tab(i)) => {
                self.show_tab(i);
                self.press.replace(Some(Press::Spot(Spot::Tab(i))));
            }
            Some(spot) => drop(self.press.replace(Some(Press::Spot(spot)))),
            None => {
                let Some(pane) = self.pane_at(p) else { return };
                if let Some(tab) = self.tab() {
                    tab.focus.set(pane.id);
                }
                if self.in_find(&pane, p) {
                    drop(self.press.replace(Some(Press::Field)));
                    return self.click_field(&pane, p, key_down(VK_SHIFT.0));
                }
                if key_down(VK_CONTROL.0) {
                    let target = self.link.borrow().as_ref().map(|l| l.target.clone());
                    if let Some(target) = target {
                        self.link.replace(None);
                        return self.open_link(&target);
                    }
                }
                if self.wants_mouse(&pane) {
                    self.report(&pane, 0, true, p);
                    drop(self.press.replace(Some(Press::Report(pane, 0))));
                    return;
                }
                self.begin_selection(&pane, p);
                self.press.replace(Some(Press::Select(pane)));
            }
        }
    }

    fn in_find(&self, pane: &Pane, p: POINT) -> bool {
        let Some(s) = self.view.borrow().as_ref().map(|v| v.scale) else { return false };
        let r = pane.area.get();
        pane.find.borrow().is_some() && (p.y as f32) < r.top + 46.0 * s && (p.x as f32) > r.right - 376.0 * s
    }

    fn click_field(&self, pane: &Pane, p: POINT, extend: bool) {
        let view = self.view.borrow();
        let Some(view) = &*view else { return };
        let (s, r) = (view.scale, pane.area.get());
        let left = r.right - (360.0 * s).min(r.right - r.left - 24.0 * s) - 2.0 * s;
        let field = rect(left, r.top, 200.0 * s, 38.0 * s);
        if let Some(find) = &mut *pane.find.borrow_mut() {
            find.field.click(&view.gfx, &view.text, field, p.x as f32, extend);
        }
    }

    fn open_link(&self, target: &str) {
        // The folder of a link that is a folder goes to Files, and the rest to whatever opens it.
        if std::path::Path::new(target).is_dir() {
            process::open_folder(target);
        } else {
            process::open(Some(self.hwnd), target, "");
        }
    }

    fn begin_selection(&self, pane: &Pane, p: POINT) {
        let (last, at, count) = self.clicks.get();
        let again = last.is_some_and(|t| t.elapsed().as_millis() < unsafe { GetDoubleClickTime() } as u128)
            && (p.x - at.x).abs() < 6
            && (p.y - at.y).abs() < 6;
        let count = if again { count % 3 + 1 } else { 1 };
        self.clicks.set((Some(Instant::now()), p, count));
        let (point, side, _) = self.cell(pane, p);
        let kind = match count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ if key_down(VK_MENU.0) => SelectionType::Block,
            _ => SelectionType::Simple,
        };
        let mut state = pane.session.state();
        if key_down(VK_SHIFT.0)
            && let Some(selection) = &mut state.term.selection
        {
            return selection.update(point, side);
        }
        state.term.selection = Some(Selection::new(kind, point, side));
    }

    fn drag_bar(&self, pane: &Pane, p: POINT) {
        let area = self.text_area(pane);
        let (history, lines, offset) = {
            let state = pane.session.state();
            (state.term.history_size() as f32, state.term.screen_lines() as f32, state.term.grid().display_offset() as f32)
        };
        let s = self.view.borrow().as_ref().map_or(1.0, |v| v.scale);
        let (_, long) = thumb(&area, lines, history, offset, 28.0 * s);
        let along = ((p.y as f32 - area.top - long / 2.0) / (area.bottom - area.top - long).max(1.0)).clamp(0.0, 1.0);
        let wanted = (history * (1.0 - along)).round();
        self.scroll(pane, (wanted - offset) as i32);
        pane.glide.set(0.0);
    }

    fn on_move(&self, p: POINT, down: bool) {
        let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
        let _ = unsafe { TrackMouseEvent(&mut track) };
        if down {
            enum Move {
                Select(Rc<Pane>),
                Bar(Rc<Pane>),
                Report(Rc<Pane>, u8),
                Seam(Seam),
                Field,
            }
            let what = match &*self.press.borrow() {
                Some(Press::Select(pane)) => Some(Move::Select(pane.clone())),
                Some(Press::Bar(pane)) => Some(Move::Bar(pane.clone())),
                Some(Press::Report(pane, button)) => Some(Move::Report(pane.clone(), *button)),
                Some(Press::Seam(seam)) => Some(Move::Seam(seam.clone())),
                Some(Press::Field) => Some(Move::Field),
                _ => None,
            };
            match what {
                Some(Move::Select(pane)) => {
                    self.extend(&pane, p);
                    unsafe { SetTimer(Some(self.hwnd), TIMER_SCROLL, 40, None) };
                }
                Some(Move::Bar(pane)) => self.drag_bar(&pane, p),
                Some(Move::Report(pane, button)) => {
                    if pane.session.state().term.mode().intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                        self.report(&pane, button + 32, true, p);
                    }
                }
                Some(Move::Field) => {
                    if let Some(pane) = self.pane() {
                        self.click_field(&pane, p, true);
                    }
                }
                Some(Move::Seam(seam)) => {
                    let (w, h) = (seam.whole.right - seam.whole.left, seam.whole.bottom - seam.whole.top);
                    let at = if seam.down { (p.y as f32 - seam.whole.top) / h } else { (p.x as f32 - seam.whole.left) / w };
                    if let Some(tab) = self.tab() {
                        tab.root.borrow_mut().move_seam(&seam.path, at);
                    }
                    self.arrange();
                    unsafe { SetTimer(Some(self.hwnd), TIMER_SIZE, 40, None) };
                }
                None => {}
            }
            return self.invalidate();
        }
        let hit = self.hit(p);
        if self.hover.replace(hit) != hit {
            if let (Some(Spot::Row(i)), Some(palette)) = (hit, &mut *self.palette.borrow_mut()) {
                palette.selected = i;
            }
            self.invalidate();
        }
        if matches!(hit, Some(Spot::Row(_))) {
            self.try_scheme();
        }
        self.look_for_link(key_down(VK_CONTROL.0));
        if hit.is_none()
            && let Some(pane) = self.pane_at(p)
            && pane.session.state().term.mode().contains(TermMode::MOUSE_MOTION)
            && self.wants_mouse(&pane)
        {
            self.report(&pane, 35, true, p);
        }
    }

    fn extend(&self, pane: &Pane, p: POINT) {
        let (point, side, _) = self.cell(pane, p);
        if let Some(selection) = &mut pane.session.state().term.selection {
            selection.update(point, side);
        }
    }

    /// Goes on selecting while the pointer waits past an edge.
    fn autoscroll(&self) {
        let pane = match &*self.press.borrow() {
            Some(Press::Select(pane)) => pane.clone(),
            _ => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SCROLL) };
                return;
            }
        };
        let mut p = cursor();
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        let r = self.text_area(&pane);
        let ch = self.view.borrow().as_ref().map_or(16.0, |v| v.look.cell.1);
        let y = p.y as f32;
        let past = if y < r.top { (r.top - y) / ch + 1.0 } else if y > r.bottom { (r.bottom - y) / ch - 1.0 } else { return };
        self.scroll(&pane, past as i32);
        pane.glide.set(0.0);
        self.extend(&pane, p);
        self.invalidate();
    }

    fn on_left_up(&self, p: POINT) {
        let _ = unsafe { ReleaseCapture() };
        match self.press.take() {
            Some(Press::Spot(spot)) if self.hit(p) == Some(spot) => match spot {
                Spot::CloseTab(i) => self.close_tab(i),
                Spot::NewTab => self.run(Action::NewTab),
                Spot::Menu => self.run(Action::Palette),
                Spot::Row(i) => {
                    let action = self.palette.borrow().as_ref().and_then(|p| p.get(i)).map(|e| e.action);
                    self.close_palette(action);
                }
                Spot::FindClose => {
                    if let Some(pane) = self.pane() {
                        pane.find.replace(None);
                    }
                }
                Spot::FindNext | Spot::FindPrevious => {
                    if let Some(pane) = self.pane() {
                        self.show_match(&pane, if spot == Spot::FindNext { 1 } else { -1 });
                    }
                }
                _ => {}
            },
            Some(Press::Report(pane, button)) => self.report(&pane, button, false, p),
            Some(Press::Seam(_)) => self.fit(),
            Some(Press::Select(pane)) => {
                let empty = {
                    let mut state = pane.session.state();
                    let empty = state.term.selection.as_ref().is_none_or(|s| s.is_empty());
                    if empty {
                        state.term.selection = None;
                    }
                    empty
                };
                if !empty && self.options.borrow().copy_on_select {
                    let text = pane.session.state().term.selection_to_string();
                    if let Some(text) = text {
                        let _ = clipboard::set_text(self.hwnd, &text);
                    }
                }
            }
            _ => {}
        }
        self.invalidate();
    }

    fn on_other_button(&self, p: POINT, button: u8, pressed: bool) -> bool {
        let Some(pane) = self.pane_at(p).filter(|p| self.wants_mouse(p)) else { return false };
        self.report(&pane, button, pressed, p);
        true
    }

    fn on_right_up(&self, p: POINT) {
        if self.palette.borrow().is_some() {
            return self.close_palette(None);
        }
        if let Some(Spot::Tab(i)) = self.hit(p) {
            self.show_tab(i);
        }
        if let (Some(pane), Some(tab)) = (self.pane_at(p), self.tab()) {
            tab.focus.set(pane.id);
        }
        const ACTIONS: [Action; 8] = [
            Action::Copy, Action::Paste, Action::SplitRight, Action::SplitDown, Action::Find, Action::Clear, Action::Palette, Action::ClosePane,
        ];
        let id = |action: Action| ACTIONS.iter().position(|a| *a == action).unwrap_or(0) as u32 + 1;
        let selected = self.pane().is_some_and(|p| p.session.state().term.selection.as_ref().is_some_and(|s| !s.is_empty()));
        let mut menu = Flyout::new();
        menu.item(id(Action::Copy), '\u{E8C8}', tr("Copy", "Copiar"))
            .when(selected)
            .item(id(Action::Paste), '\u{E77F}', tr("Paste", "Pegar"))
            .separator()
            .item(id(Action::SplitRight), '\u{F57E}', tr("Split to the right", "Dividir a la derecha"))
            .item(id(Action::SplitDown), '\u{F583}', tr("Split downwards", "Dividir hacia abajo"))
            .item(id(Action::Find), '\u{E721}', tr("Find", "Buscar"))
            .item(id(Action::Clear), '\u{E894}', tr("Clear", "Limpiar"))
            .separator()
            .item(id(Action::Palette), '\u{E70D}', tr("Everything else…", "Todo lo demás…"))
            .item(id(Action::ClosePane), '\u{E711}', tr("Close", "Cerrar"));
        let mut at = p;
        let _ = unsafe { ClientToScreen(self.hwnd, &mut at) };
        let shown = self.view.borrow().as_ref().map(|v| (v.gfx.clone(), v.theme.clone()));
        let chosen = shown.and_then(|(gfx, theme)| menu.show(at, &gfx, &theme, &self.monitor()));
        if let Some(action) = chosen.and_then(|i| ACTIONS.get(i as usize - 1)) {
            self.run(*action);
        }
    }

    fn on_wheel(&self, delta: i16, screen: POINT) {
        let mut p = screen;
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        let turns = delta as f32 / WHEEL_DELTA as f32;
        if let Some(palette) = &mut *self.palette.borrow_mut() {
            palette.scroll(-(turns * 3.0) as isize);
            return self.invalidate();
        }
        if key_down(VK_CONTROL.0) {
            return self.run(if turns > 0.0 { Action::Bigger } else { Action::Smaller });
        }
        let Some(pane) = self.pane_at(p).or_else(|| self.pane()) else { return };
        let mut lines = 3u32;
        let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&raw mut lines).cast()), none) };
        // A fast wheel sends many small turns, and all of them count.
        let total = pane.wheel.get() + turns * lines.clamp(1, 20) as f32;
        let whole = total.trunc();
        pane.wheel.set(total - whole);
        if whole == 0.0 {
            return;
        }
        let mode = *pane.session.state().term.mode();
        if self.wants_mouse(&pane) {
            for _ in 0..(whole.abs() as usize).min(30) {
                self.report(&pane, if whole > 0.0 { 64 } else { 65 }, true, p);
            }
        } else if mode.contains(TermMode::ALT_SCREEN) {
            // Programs such as less move with the arrows.
            let key = if whole > 0.0 { VK_UP } else { VK_DOWN };
            let once = keys::special(key, Mods::default()).unwrap_or_default();
            pane.session.pty.write(once.repeat((whole.abs() as usize).min(30)));
        } else {
            self.scroll(&pane, whole as i32);
        }
    }

    fn look_for_link(&self, wanted: bool) {
        let found = wanted
            .then(|| {
                let mut p = cursor();
                let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
                let pane = self.pane_at(p).filter(|p| Some(p.id) == self.pane().map(|p| p.id))?;
                let (point, _, _) = self.cell(&pane, p);
                links::at(&pane.session.state(), point)
            })
            .flatten();
        let changed = found.as_ref().map(|l| l.range) != self.link.borrow().as_ref().map(|l| l.range);
        self.link.replace(found);
        if changed {
            self.invalidate();
        }
    }

    fn on_cursor(&self) -> bool {
        let mut p = cursor();
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        let shape = match self.hit(p) {
            Some(Spot::Seam(i)) => match self.seams.borrow().get(i) {
                Some(seam) if seam.down => IDC_SIZENS,
                _ => IDC_SIZEWE,
            },
            Some(_) => IDC_ARROW,
            None if self.palette.borrow().is_some() => IDC_ARROW,
            None if self.link.borrow().is_some() => IDC_HAND,
            None => match self.pane_at(p) {
                Some(pane) if !self.wants_mouse(&pane) => IDC_IBEAM,
                _ => IDC_ARROW,
            },
        };
        unsafe { SetCursor(LoadCursorW(None, shape).ok()) };
        true
    }

    fn dropped(&self, drop: HDROP) {
        let mut files = Vec::new();
        unsafe {
            let count = DragQueryFileW(drop, u32::MAX, None);
            for i in 0..count {
                let mut name = [0u16; 1024];
                DragQueryFileW(drop, i, Some(&mut name));
                files.push(from_wide(&name));
            }
            DragFinish(drop);
        }
        self.paste_files(&files);
    }

    fn focus_changed(&self, on: bool) {
        self.focused.set(on);
        self.lit.set(true);
        for tab in self.tabs.borrow().iter() {
            for pane in tab.panes.borrow().iter() {
                let mut state = pane.session.state();
                state.term.is_focused = on;
                if state.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                    pane.session.pty.write(if on { "\x1b[I" } else { "\x1b[O" });
                }
            }
        }
        if !on {
            self.link.replace(None);
        }
        self.invalidate();
    }

    fn resized(&self) {
        let (w, h) = self.client();
        if let Some(view) = &*self.view.borrow()
            && let Err(e) = view.surface.resize(w as u32, h as u32)
        {
            log!("resize: {e}");
            self.rebuild_in(50);
        }
        self.material.resize(w as f32, h as f32);
        self.arrange();
        // The shell writes its screen again each time, so it is told once the hand rests.
        unsafe { SetTimer(Some(self.hwnd), TIMER_SIZE, 60, None) };
        self.paint();
    }

    fn on_timer(&self, id: usize) {
        match id {
            TIMER_BLINK => {
                let options = self.options.borrow();
                // It rests after a while without use.
                let resting = self.typed_at.get().elapsed().as_secs() > 20;
                let lit = !options.cursor_blink || resting || !self.lit.get();
                if self.focused.get() && self.lit.replace(lit) != lit {
                    self.invalidate();
                }
            }
            TIMER_SIZE => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SIZE) };
                self.fit();
                self.invalidate();
            }
            TIMER_REBUILD => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_REBUILD) };
                if let Err(e) = self.build() {
                    log!("rebuild: {e}");
                    self.rebuild_in(1000);
                }
            }
            TIMER_SCROLL => self.autoscroll(),
            TIMER_HELD => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_HELD) };
                let panes: Vec<Rc<Pane>> = self.tabs.borrow().iter().flat_map(|t| t.panes.borrow().clone()).collect();
                panes.iter().for_each(|p| self.release(p));
            }
            TIMER_FIND => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FIND) };
                if let Some(pane) = self.pane() {
                    self.search_again(&pane);
                    self.invalidate();
                }
            }
            _ => {}
        }
    }

    fn try_close(&self) -> bool {
        let panes: Vec<Rc<Pane>> = self.tabs.borrow().iter().flat_map(|t| t.panes.borrow().clone()).collect();
        self.closing.get() || self.may_close(&panes)
    }

    /// Lets automated tests see what the window shows.
    #[cfg(debug_assertions)]
    fn log_state(&self) {
        let Some(pane) = self.pane() else { return };
        let state: &crate::session::State = &pane.session.state();
        let screen = state.term.bounds_to_string(Point::new(Line(-(state.term.grid().display_offset() as i32)), Column(0)), Point::new(state.term.bottommost_line(), state.term.last_column()));
        log!(
            "STATE tabs={} panes={} size={:?} offset={} history={} running={} commands={} last={:?} ghost={:?} palette={:?} find={:?} zoom={:.2} screen={:?}",
            self.tabs.borrow().len(),
            self.tab().map_or(0, |t| t.panes.borrow().len()),
            pane.size.get(),
            state.term.grid().display_offset(),
            state.term.history_size(),
            state.running,
            state.commands.len(),
            state.commands.iter().rev().find(|c| c.ok.is_some()),
            pane.ghost.borrow(),
            self.palette.borrow().as_ref().map(|p| p.len()),
            pane.find.borrow().as_ref().map(|f| (f.matches.len(), f.current)),
            self.zoom.get(),
            screen.trim_end(),
        );
    }
}

/// The most a tab can take, so that all of them fit before the buttons. What is left moves the window.
fn tab_room(window: f32, tabs: usize, s: f32) -> f32 {
    let room = window - (frame::BUTTONS + 84.0) * s;
    (room / tabs.max(1) as f32).clamp(s, TAB_MAX * s)
}

/// Several tabs take the room of their names, `long`, unless there are too many.
fn tab_width(long: f32, most: f32, s: f32) -> f32 {
    (long + 46.0 * s).max(70.0 * s).min(most).floor()
}

/// Where the bar goes in its track, and how long it is.
fn thumb(track: &RectF, lines: f32, history: f32, offset: f32, least: f32) -> (f32, f32) {
    let tall = track.bottom - track.top;
    let long = (tall * lines / (lines + history)).max(least).min(tall);
    (track.top + (tall - long) * (1.0 - offset / history.max(1.0)), long)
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
        if window.buttons.watch(hwnd, msg, w) {
            window.invalidate();
        }
        if let Some(result) = window.buttons.handle(hwnd, msg, w, l, |p| window.is_caption(p)) {
            return result;
        }
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                window.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return velora_core::material::stay_active(hwnd, l),
            WM_SIZE if w.0 as u32 != SIZE_MINIMIZED => window.resized(),
            // It already fills the screen: the button takes it back to how it was.
            WM_SYSCOMMAND if [SC_MAXIMIZE, SC_RESTORE].contains(&(w.0 as u32 & 0xFFF0)) && window.before_full.get().is_some() && !IsIconic(hwnd).as_bool() => {
                window.full_screen();
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let s = frame::scale(hwnd);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (360.0 * s) as i32, y: (200.0 * s) as i32 };
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, width(r), height(r), SWP_NOZORDER | SWP_NOACTIVATE);
                window.rebuild_in(10);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if w.0 as u32 != SPI_SETWORKAREA.0 {
                    window.rebuild_in(200);
                }
            }
            WM_SETFOCUS => window.focus_changed(true),
            WM_KILLFOCUS => window.focus_changed(false),
            WM_MOUSEMOVE => window.on_move(point_from(l), w.0 as u32 & MK_LBUTTON.0 != 0),
            WM_MOUSELEAVE => {
                if window.hover.take().is_some() {
                    window.invalidate();
                }
            }
            WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT && window.on_cursor() => return LRESULT(1),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => window.on_left_down(point_from(l)),
            WM_LBUTTONUP => window.on_left_up(point_from(l)),
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
                window.on_other_button(point_from(l), 2, true);
            }
            WM_RBUTTONUP => {
                if !window.on_other_button(point_from(l), 2, false) {
                    window.on_right_up(point_from(l));
                }
            }
            WM_MBUTTONDOWN => {
                if let Some(Spot::Tab(i)) = window.hit(point_from(l)) {
                    window.close_tab(i);
                } else {
                    window.on_other_button(point_from(l), 1, true);
                }
            }
            WM_MBUTTONUP => {
                window.on_other_button(point_from(l), 1, false);
            }
            WM_MOUSEWHEEL => window.on_wheel(hiword(w), point_from(l)),
            WM_KEYDOWN => window.used.set(window.on_key(VIRTUAL_KEY(w.0 as u16))),
            WM_SYSKEYDOWN => {
                let key = VIRTUAL_KEY(w.0 as u16);
                // Alt+F4 and Alt+Space stay with Windows.
                let theirs = matches!(key, VK_F4 | VK_SPACE | VK_MENU | VK_F10);
                window.used.set(!theirs && window.on_key(key));
                if theirs {
                    return default();
                }
            }
            WM_KEYUP | WM_SYSKEYUP => {
                window.used.set(false);
                if VIRTUAL_KEY(w.0 as u16) == VK_CONTROL {
                    window.look_for_link(false);
                }
                return default();
            }
            WM_CHAR => {
                if !window.used.get() {
                    window.on_char(w.0 as u16, false);
                }
            }
            WM_SYSCHAR if w.0 != VK_SPACE.0 as usize => {
                if !window.used.get() {
                    window.on_char(w.0 as u16, true);
                }
            }
            WM_TIMER => window.on_timer(w.0),
            WM_DROPFILES => window.dropped(HDROP(w.0 as *mut _)),
            MSG_OUTPUT => window.output(w.0 as u32),
            m if m == ipc::config_message() => window.reload(),
            #[cfg(debug_assertions)]
            m if m == RegisterWindowMessageW(w!("Velora.Terminal.State")) => window.log_state(),
            #[cfg(debug_assertions)]
            m if m == RegisterWindowMessageW(w!("Velora.Terminal.Paste")) => window.paste(),
            WM_CLOSE => {
                if window.try_close() {
                    let _ = DestroyWindow(hwnd);
                }
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(raw));
                PostQuitMessage(0);
                return default();
            }
            _ => return default(),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_number_of_tabs_fits_before_the_buttons() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            for window in (360..2600).step_by(20) {
                for tabs in 1..80 {
                    let w = window as f32 * s;
                    let each = tab_room(w, tabs, s);
                    let taken: f32 = (0..tabs).map(|i| tab_width(i as f32 * 9.0 * s, each, s)).sum();
                    assert!(taken <= w - (frame::BUTTONS + 50.0) * s, "{tabs} tabs in {window} at {s}");
                }
            }
        }
        // With room, each one is as wide as its name.
        assert_eq!((tab_width(10.0, tab_room(1000.0, 3, 1.0), 1.0), tab_width(80.0, tab_room(1000.0, 3, 1.0), 1.0)), (70.0, 126.0));
    }

    #[test]
    fn the_cursor_glides_along_a_line_and_not_between_lines() {
        let (cell, moment) = (10.0, 0.016);
        let start = Instant::now();
        let later = |ms: u64, x: f32, y: f32, line| Caret { at: (x, y), line, since: start + Duration::from_millis(ms), hidden: false };
        let at = |x: f32, y: f32, line| later(if (x, y) == (200.0, 40.0) { 0 } else { 1000 }, x, y, line);
        // Writing, deleting and the start of the line: little by little, in both ways.
        for goal in [at(210.0, 40.0, 2), at(0.0, 40.0, 2)] {
            let seen = at(200.0, 40.0, 2).follow(goal, false, cell, moment);
            assert!(seen != goal && seen.at.0 != 200.0 && seen.at.1 == 40.0, "{seen:?}");
        }
        // The next line and the one before, at once.
        for goal in [at(0.0, 60.0, 3), at(700.0, 20.0, 1)] {
            assert_eq!(at(200.0, 40.0, 2).follow(goal, false, cell, moment), goal);
        }
        // At the bottom everything goes up and the cursor stays: the line is another one all the same.
        assert_eq!(at(200.0, 500.0, 90).follow(at(0.0, 500.0, 91), false, cell, moment), at(0.0, 500.0, 91));
        assert_eq!(at(200.0, 500.0, 1024).follow(at(0.0, 500.0, 1024), true, cell, moment), at(0.0, 500.0, 1024));
        // The prompt comes a moment after the line, and is part of the same jump. Writing after it is not.
        let new = later(0, 0.0, 60.0, 3);
        let after = new.follow(later(40, 160.0, 60.0, 3), false, cell, moment);
        assert_eq!((after.at.0, after.since), (160.0, new.since));
        assert_ne!(after.follow(later(400, 170.0, 60.0, 3), false, cell, moment).at.0, 170.0);
        // Hidden for a moment by a key: it comes back in its place, and from there it goes on gliding.
        let back = Caret { hidden: true, ..at(200.0, 40.0, 2) }.follow(at(210.0, 40.0, 2), false, cell, moment);
        assert_eq!((back.at.0, back.since, back.hidden), (210.0, start, false));
        assert_ne!(back.follow(at(260.0, 40.0, 2), false, cell, moment).at.0, 260.0);
        // The wheel moves the text with its cursor.
        assert_ne!(at(200.0, 40.0, 2).follow(at(200.0, 100.0, 2), false, cell, moment).at.1, 100.0);
    }

    #[test]
    fn suggestions_come_from_the_latest_command() {
        let history: Vec<String> = ["git status", "cargo test", "git push origin main"].map(String::from).to_vec();
        assert_eq!(suggest(&history, "git ").as_deref(), Some("push origin main"));
        assert_eq!(suggest(&history, "git s").as_deref(), Some("tatus"));
        assert_eq!(suggest(&history, "cargo test"), None);
        assert_eq!(suggest(&history, ""), None);
        assert_eq!((first_word("ush origin main"), first_word(" origin main"), first_word("x")), ("ush", " origin", "x"));
    }

    #[test]
    fn the_bar_reaches_both_ends() {
        let track = rect(0.0, 10.0, 12.0, 200.0);
        let (bottom, long) = thumb(&track, 30.0, 30.0, 0.0, 20.0);
        assert_eq!((bottom, long), (110.0, 100.0));
        assert_eq!(thumb(&track, 30.0, 30.0, 30.0, 20.0).0, 10.0);
        assert_eq!(thumb(&track, 30.0, 100_000.0, 0.0, 20.0), (190.0, 20.0));
    }
}
