//! Shows a file without opening it, when the space bar is pressed on it: a PDF, a picture, a text, a video, or at least
//! what is known about it.
//!
//! The program stays a while after it is closed, so that the next time it appears at once.

use crate::engine::{self, Engine, Key, Shows};
use crate::geometry::Point;
use crate::pdf::{Pdf, Refusal};
use crate::picture;
use crate::sheet::{Leaf, Page};
use crate::skin::Skin;
use crate::stage::Stage;
use crate::view::{Margins, Mode, Zoom};
use crate::window::counted;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use velora_core::anim::Clock;
use velora_core::backdrop::{Monitor, monitors};
use velora_core::config::Config;
use velora_core::fade;
use velora_core::gfx::{self, Bitmap, Canvas, Pixels, RectF, TextLayout, contains, rect};
use velora_core::i18n::{fill, tr};
use velora_core::openers;
use velora_core::theme::Color;
use velora_core::ui::{Align, Event, Ui, id};
use velora_core::win::*;
use velora_core::{frame, ipc, log, preview, process};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HRESULT, HSTRING, Interface, PCWSTR, Result, s, w};

const TIMER_END: usize = 1;
const TIMER_PLAY: usize = 2;
const TIMER_FILM: usize = 3;
/// How long it waits for something else to show before it closes.
const REST: u32 = if cfg!(debug_assertions) { 20_000 } else { 5 * 60 * 1000 };

const BAR: f32 = 44.0;

const TEXTS: [&str; 62] = [
    "txt", "md", "log", "csv", "tsv", "json", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf", "env", "rs", "c", "h", "cpp", "hpp", "cs", "java", "kt", "js", "mjs", "ts",
    "tsx", "jsx", "py", "rb", "go", "php", "sh", "bash", "ps1", "psm1", "bat", "cmd", "sql", "html", "htm", "css", "scss", "less", "vue", "svelte", "lua", "r", "swift", "dart",
    "gradle", "properties", "gitignore", "editorconfig", "lock", "srt", "vtt", "tex", "rst", "reg", "inf", "diff", "patch",
];

/// Something that is seen or heard as time passes.
struct Film {
    player: IMFPMediaPlayer,
    screen: HWND,
    sound: bool,
    size: Cell<Point>,
}

impl Drop for Film {
    fn drop(&mut self) {
        unsafe {
            let _ = self.player.Stop();
            let _ = self.player.Shutdown();
            let _ = DestroyWindow(self.screen);
        }
    }
}

enum Showing {
    Nothing,
    /// On its way.
    Waiting,
    Pages(Vec<Rc<Page>>),
    Text { layout: TextLayout, length: f32 },
    Film(Film),
    /// Its picture, its name, and what is known about it.
    About { picture: Option<Bitmap>, lines: Vec<String> },
}

/// One of a picture that moves, and the milliseconds it lasts.
type Frame = (Arc<Pixels>, u32);

pub struct Look {
    hwnd: HWND,
    host: HWND,
    owner: Cell<HWND>,
    files: RefCell<Vec<PathBuf>>,
    at: Cell<usize>,
    skin: RefCell<Option<Rc<Skin>>>,
    engine: Engine<Look>,
    stage: Stage,
    showing: RefCell<Showing>,
    /// To let go of what arrives too late.
    turn: Cell<u32>,
    pointer: Cell<Point>,
    active: Cell<Option<u64>>,
    clock: Clock,
    scroll: Cell<f32>,
    asked: RefCell<Vec<Key>>,
    frames: RefCell<(Vec<Frame>, usize)>,
    full: Cell<Option<RECT>>,
    /// Where the button went down on the picture, to move it.
    held: Cell<Option<(Point, Point)>>,
    moved: Cell<bool>,
    /// The program that opens each kind, which takes a while to find out.
    name_of: RefCell<Option<(PathBuf, String)>>,
}

impl Shows for Look {
    fn drawn(&self, key: Key, pixels: Pixels) {
        if let Some(skin) = self.skin() {
            self.stage.drawn(&skin.gfx, key, &pixels);
            self.invalidate();
        }
    }

    fn form_changed(&self, _: bool) {}
}

fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// What a file measures before it is known, so that the window has a place from the start.
fn guess(path: &Path) -> Point {
    if preview::is_pdf(path) { (595.0, 842.0) } else if TEXTS.contains(&extension(path).as_str()) { (760.0, 820.0) } else { (560.0, 320.0) }
}

impl Look {
    fn new(host: HWND) -> Result<Rc<Self>> {
        register_class(preview::LOOK_CLASS, CS_DBLCLKS, Some(wndproc));
        let area = RECT { left: 100, top: 100, right: 700, bottom: 700 };
        // Not an application of its own: it belongs to what it was asked from.
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let hwnd = create_window(preview::LOOK_CLASS, "Preview", ex, WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN, area, None)?;
        let look = Rc::new(Self {
            hwnd,
            host,
            owner: Cell::default(),
            files: RefCell::default(),
            at: Cell::default(),
            skin: RefCell::default(),
            engine: Engine::new(hwnd),
            stage: Stage::default(),
            showing: RefCell::new(Showing::Nothing),
            turn: Cell::default(),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            clock: Clock::default(),
            scroll: Cell::default(),
            asked: RefCell::default(),
            frames: RefCell::default(),
            full: Cell::default(),
            held: Cell::default(),
            moved: Cell::default(),
            name_of: RefCell::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(look.clone()) as isize);
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), 4);
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        look.stage.bare.set(true);
        look.build()?;
        Ok(look)
    }

    fn skin(&self) -> Option<Rc<Skin>> {
        self.skin.borrow().clone()
    }

    fn build(&self) -> Result<()> {
        self.skin.replace(None);
        let skin = Skin::new(self.hwnd, self.client())?;
        self.stage.forget_bitmaps(&skin.gfx);
        self.skin.replace(Some(Rc::new(skin)));
        self.invalidate();
        Ok(())
    }

    fn client(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        (r.right.max(1), r.bottom.max(1))
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn file(&self) -> Option<PathBuf> {
        self.files.borrow().get(self.at.get()).cloned()
    }

    fn monitor(&self) -> Monitor {
        // Where the window that asks is.
        let mut r = RECT::default();
        let of = if self.owner.get().is_invalid() { self.hwnd } else { self.owner.get() };
        let _ = unsafe { GetWindowRect(of, &mut r) };
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let all = monitors();
        all.iter().find(|m| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom).or(all.first()).copied().unwrap_or(Monitor { rect: r, scale: 1.0, primary: true })
    }

    /// Shows files, the first of them now.
    fn show(&self, owner: HWND, files: Vec<PathBuf>) {
        let same = files == *self.files.borrow() && unsafe { IsWindowVisible(self.hwnd) }.as_bool();
        self.owner.set(owner);
        if same {
            // Asked twice for the same is asking to close it.
            return self.hide();
        }
        self.files.replace(files);
        self.at.set(0);
        self.moved.set(false);
        self.load();
        unsafe {
            let _ = KillTimer(Some(self.host), TIMER_END);
            fade::appear(self.hwnd, (0, 0));
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    fn hide(&self) {
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        self.full.set(None);
        self.empty();
        self.files.borrow_mut().clear();
        let owner = self.owner.replace(HWND::default());
        unsafe {
            if IsWindow(Some(owner)).as_bool() {
                let _ = SetForegroundWindow(owner);
            }
            SetTimer(Some(self.host), TIMER_END, REST, None);
        }
    }

    fn empty(&self) {
        self.turn.set(self.turn.get() + 1);
        self.showing.replace(Showing::Nothing);
        self.frames.replace(Default::default());
        self.asked.borrow_mut().clear();
        self.engine.want(Vec::new());
        self.engine.run(|b| b.open.clear(), |_: &Self, ()| {});
        if let Some(skin) = self.skin() {
            self.stage.forget_all(&skin.gfx);
        }
        self.scroll.set(0.0);
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FILM) };
    }

    fn load(&self) {
        let Some(path) = self.file() else { return };
        self.empty();
        self.showing.replace(Showing::Waiting);
        let turn = self.turn.get();
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(path.file_name().unwrap_or(path.as_os_str()))) };
        if !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            self.fit(guess(&path));
        }
        let kind = extension(&path);
        if preview::is_pdf(&path) {
            let from = path.clone();
            self.engine.run(
                move |books| -> std::result::Result<Vec<Point>, Refusal> {
                    let data = std::fs::read(&from).map_err(|_| Refusal::Damaged)?;
                    let pdf = Pdf::open(Arc::new(data), None)?;
                    let sizes = pdf.sizes();
                    books.open.insert(turn, pdf);
                    Ok(sizes)
                },
                move |w: &Self, sizes| {
                    if w.turn.get() != turn {
                        return;
                    }
                    match sizes {
                        Ok(sizes) if !sizes.is_empty() => {
                            let first = sizes[0];
                            let pages = sizes.into_iter().enumerate().map(|(i, s)| Rc::new(Page::new(i as u32, Leaf { source: turn, index: i as u32 }, s, false))).collect();
                            w.showing.replace(Showing::Pages(pages));
                            w.stage.mode.set(Mode::Continuous);
                            w.stage.wish.set(Zoom::Width);
                            w.fit((first.0 * 1.6, first.1 * 1.6));
                            w.invalidate();
                        }
                        Ok(_) => w.tell(path, None),
                        Err(e) => w.tell(path, (e == Refusal::Password).then(|| tr("It has a password", "Tiene contraseña").to_owned())),
                    }
                },
            );
        } else if preview::is_picture(&path) {
            let from = path.clone();
            self.engine.aside(true, move || picture::shape(&from).and_then(|s| Ok((s, Arc::new(picture::decode(&from, 0, 5000)?)))), move |w: &Self, got| {
                if w.turn.get() != turn {
                    return;
                }
                let Ok((shape, pixels)) = got.inspect_err(|e| log!("look: {e}")) else { return w.tell(path, None) };
                let leaf = Leaf { source: turn, index: 0 };
                if let Some(skin) = w.skin() {
                    w.stage.loaded(&skin.gfx, leaf, pixels);
                }
                w.showing.replace(Showing::Pages(vec![Rc::new(Page::new(0, leaf, shape.sizes[0], true))]));
                w.stage.mode.set(Mode::Single);
                w.stage.wish.set(Zoom::Fit);
                w.fit(shape.sizes[0]);
                w.invalidate();
                if shape.moves {
                    w.engine.aside(true, move || picture::moving(&path, None), move |w: &Self, frames| {
                        if let (true, Ok(frames)) = (w.turn.get() == turn, frames) {
                            w.frames.replace((frames.into_iter().map(|(p, ms)| (Arc::new(p), ms)).collect(), 0));
                            unsafe { SetTimer(Some(w.hwnd), TIMER_PLAY, 10, None) };
                        }
                    });
                }
            });
        } else if preview::is_film(&path) && self.start_film(&path) {
            self.invalidate();
        } else if TEXTS.contains(&kind.as_str()) || kind.is_empty() && path.is_file() {
            let from = path.clone();
            self.engine.aside(true, move || read_text(&from), move |w: &Self, text| {
                if w.turn.get() == turn {
                    match text {
                        Some(text) => w.show_text(&text),
                        None => w.tell(path, None),
                    }
                }
            });
        } else {
            self.tell(path, None);
        }
    }

    /// Shows what is known about a file, with its icon or a picture of it.
    fn tell(&self, path: PathBuf, more: Option<String>) {
        let turn = self.turn.get();
        let side = (260.0 * frame::scale(self.hwnd)) as u32;
        self.engine.aside(
            true,
            move || {
                let mut lines = vec![path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()];
                lines.extend(known(&path));
                lines.extend(more);
                let picture = gfx::wic_factory().and_then(|wic| unsafe {
                    let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None)?;
                    gfx::shell_image(&wic, &item, side, false)
                });
                (lines, picture.ok())
            },
            move |w: &Self, (lines, picture)| {
                if w.turn.get() != turn {
                    return;
                }
                let picture = picture.and_then(|p| w.skin()?.gfx.bitmap(&p).ok());
                w.showing.replace(Showing::About { picture, lines });
                w.fit((620.0, 330.0));
                w.invalidate();
            },
        );
    }

    fn show_text(&self, text: &str) {
        self.fit((760.0, 820.0));
        let Some(skin) = self.skin() else { return };
        let width = self.client().0 as f32 - 48.0 * skin.s;
        let made = skin.gfx.reading_font("Consolas", 13.0 * skin.s, gfx::REGULAR, 1.38).and_then(|f| skin.gfx.layout(text, &f, width, 1e7));
        if let Ok(layout) = made {
            let length = gfx::measure(&layout).1;
            self.showing.replace(Showing::Text { layout, length });
        }
        self.invalidate();
    }

    // Videos and music.

    fn start_film(&self, path: &Path) -> bool {
        type Create = unsafe extern "system" fn(PCWSTR, BOOL, i32, *mut core::ffi::c_void, HWND, *mut *mut core::ffi::c_void) -> HRESULT;
        let run = || -> Result<Film> {
            unsafe {
                // Some editions of Windows come without it, and then only this is missing.
                let library: HMODULE = LoadLibraryExW(w!("mfplay.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
                let create = GetProcAddress(library, s!("MFPCreateMediaPlayer")).ok_or_else(windows::core::Error::from_thread)?;
                let create: Create = std::mem::transmute(create);
                let screen = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_CHILD | WS_VISIBLE, 0, 0, 16, 16, Some(self.hwnd), None, None, None)?;
                let mut player = std::ptr::null_mut();
                let name = HSTRING::from(path);
                create(PCWSTR(name.as_ptr()), true.into(), 0, std::ptr::null_mut(), screen, &mut player).ok().inspect_err(|_| drop(DestroyWindow(screen)))?;
                Ok(Film { player: IMFPMediaPlayer::from_raw(player), screen, sound: preview::is_sound(path), size: Cell::default() })
            }
        };
        match run() {
            Ok(film) => {
                let size = if film.sound { (560.0, 200.0) } else { (1280.0, 720.0) };
                self.showing.replace(Showing::Film(film));
                self.fit(size);
                self.place_film();
                unsafe { SetTimer(Some(self.hwnd), TIMER_FILM, 100, None) };
                true
            }
            Err(e) => {
                log!("film: {e}");
                false
            }
        }
    }

    fn place_film(&self) {
        let r = self.inside();
        if let Showing::Film(film) = &*self.showing.borrow() {
            let below = 44.0 * frame::scale(self.hwnd);
            let (w, h) = ((r.right - r.left) as i32, (r.bottom - r.top - below) as i32);
            unsafe {
                let _ = SetWindowPos(film.screen, None, r.left as i32, r.top as i32, w, if film.sound { 0 } else { h.max(1) }, SWP_NOZORDER | SWP_NOACTIVATE);
                let _ = film.player.UpdateVideo();
            }
        }
    }

    /// The time goes on: how far it is, and what it measures once that is known.
    fn tick_film(&self) {
        let new = {
            let showing = self.showing.borrow();
            let Showing::Film(film) = &*showing else { return };
            let mut size = windows::Win32::Foundation::SIZE::default();
            let mut ratio = Default::default();
            let known = !film.sound && film.size.get() == (0.0, 0.0) && unsafe { film.player.GetNativeVideoSize(Some(&mut size), Some(&mut ratio)) }.is_ok() && size.cx > 0;
            known.then(|| {
                film.size.set((size.cx as f32, size.cy as f32));
                film.size.get()
            })
        };
        if let Some((w, h)) = new {
            self.fit((w, h + 44.0));
            self.place_film();
        }
        self.invalidate();
    }

    fn toggle_film(&self) {
        if let Showing::Film(film) = &*self.showing.borrow() {
            unsafe {
                let on = film.player.GetState().is_ok_and(|s| s == MFP_MEDIAPLAYER_STATE_PLAYING);
                let _ = if on { film.player.Pause() } else { film.player.Play() };
            }
        }
    }

    // Where it goes.

    /// Makes the window as large as what it shows, unless the user gave it another size or it does not fit.
    fn fit(&self, (w, h): Point) {
        if self.full.get().is_some() || self.moved.get() {
            return;
        }
        let m = self.monitor();
        let s = m.scale;
        let (mw, mh) = ((m.rect.right - m.rect.left) as f32, (m.rect.bottom - m.rect.top) as f32);
        let room = (mw * 0.72, mh * 0.78 - BAR * s);
        let picture = matches!(&*self.showing.borrow(), Showing::Pages(p) if p[0].picture);
        // Pictures measure pixels, the rest points that grow with the screen.
        let (w, h) = if picture { (w, h) } else { (w * s, h * s) };
        let k = (room.0 / w).min(room.1 / h).min(1.0);
        let (cw, ch) = ((w * k).max(360.0 * s).round(), (h * k).max(150.0 * s).round() + BAR * s);
        let (x, y) = (m.rect.left as f32 + (mw - cw) / 2.0, m.rect.top as f32 + (mh - ch) / 2.2);
        let _ = unsafe { SetWindowPos(self.hwnd, None, x as i32, y as i32, cw as i32, ch as i32, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn inside(&self) -> RectF {
        let (w, h) = self.client();
        let top = if self.full.get().is_some() { 0.0 } else { (BAR * frame::scale(self.hwnd)).round() };
        rect(0.0, top, w as f32, (h as f32 - top).max(1.0))
    }

    fn toggle_full(&self) {
        let mut now = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut now) };
        let to = match self.full.take() {
            Some(before) => before,
            None => {
                self.full.set(Some(now));
                self.monitor().rect
            }
        };
        let square = if self.full.get().is_some() { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
        unsafe {
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const square).cast(), 4);
            let _ = SetWindowPos(self.hwnd, None, to.left, to.top, width(&to), height(&to), SWP_NOZORDER);
        }
        self.invalidate();
    }

    // Painting.

    fn pages(&self) -> Vec<Rc<Page>> {
        if let Showing::Pages(p) = &*self.showing.borrow() { p.clone() } else { Vec::new() }
    }

    fn paint(&self) {
        let elapsed = self.clock.frame();
        let Some(skin) = self.skin() else { return };
        let r = self.inside();
        let pages = self.pages();
        let mut moving = false;
        if !pages.is_empty() {
            self.stage.room.set(r);
            let pdf = !pages[0].picture;
            self.stage.margins.set(if pdf { Margins { edge: 10.0 * skin.s, gap: 10.0 * skin.s } } else { Margins { edge: 0.0, gap: 0.0 } });
            moving = self.stage.step(&pages, elapsed);
            let (wants, _) = self.stage.missing(&pages, &[], 100.0);
            let keys: Vec<Key> = wants.iter().map(|w| w.key).collect();
            if *self.asked.borrow() != keys {
                self.asked.replace(keys);
                self.engine.want(wants);
            }
            self.stage.tidy(&pages, &[]);
        }
        self.clock.keep(moving);
        let result = skin.surface.draw(|c| {
            let (w, h) = self.client();
            let whole = rect(0.0, 0.0, w as f32, h as f32);
            let dark = skin.theme.dark;
            let full = self.full.get().is_some();
            if full {
                c.fill(whole, Color::rgb(0, 0, 0));
            } else if !skin.translucent {
                c.fill(whole, if dark { Color::rgb(0x20, 0x20, 0x22) } else { Color::rgb(0xF4, 0xF4, 0xF6) });
            }
            match &*self.showing.borrow() {
                Showing::Pages(pages) => {
                    if !full && !pages[0].picture {
                        c.fill(r, skin.desk());
                    }
                    self.stage.paint(c, &skin, pages, &|_, _, _| Ok(()))?;
                }
                Showing::Text { layout, length } => {
                    c.fill(r, if dark { Color::rgb(0x1C, 0x1C, 0x1E) } else { Color::rgb(255, 255, 255) });
                    let y = r.top + 18.0 * skin.s - self.scroll.get();
                    c.clipped(r, || c.text(layout, 24.0 * skin.s, y, skin.theme.colors.text));
                    self.thumb(c, &skin, r, *length + 36.0 * skin.s);
                }
                Showing::About { picture, lines } => self.paint_about(c, &skin, r, picture.as_ref(), lines)?,
                Showing::Film(film) => self.paint_film(c, &skin, r, film)?,
                Showing::Nothing | Showing::Waiting => {}
            }
            self.bar(&skin, Some(c), Event::None);
            Ok(())
        });
        if let Err(e) = result {
            log!("look: {e}");
            let _ = self.build();
        } else if moving {
            self.invalidate();
        }
    }

    fn thumb(&self, c: &Canvas, skin: &Skin, r: RectF, total: f32) {
        let visible = r.bottom - r.top;
        if total > visible {
            let length = (visible * visible / total).max(30.0 * skin.s);
            let y = r.top + self.scroll.get() / (total - visible) * (visible - length);
            c.fill_round(rect(r.right - 8.0 * skin.s, y, 4.0 * skin.s, length), 2.0 * skin.s, skin.theme.colors.text_disabled);
        }
    }

    fn paint_about(&self, c: &Canvas, skin: &Skin, r: RectF, picture: Option<&Bitmap>, lines: &[String]) -> Result<()> {
        let s = skin.s;
        let side = 240.0 * s;
        let middle = (r.top + r.bottom) / 2.0;
        let mut left = r.left + 36.0 * s;
        if let Some(p) = picture {
            let (w, h) = gfx::bitmap_size(p);
            let k = (side / w.max(h)).min(1.0);
            let (w, h) = (w * k, h * k);
            c.image(p, rect(left + (side - w) / 2.0, middle - h / 2.0, w, h), 1.0);
            left += side + 30.0 * s;
        }
        let width = r.right - left - 24.0 * s;
        let title = skin.gfx.reading_font(&skin.theme.fonts.text, 19.0 * s, gfx::SEMIBOLD, 1.25)?;
        let small = skin.gfx.reading_font(&skin.theme.fonts.text, 13.5 * s, gfx::REGULAR, 1.4)?;
        let made: Vec<TextLayout> = lines.iter().enumerate().map(|(i, l)| skin.gfx.layout(l, if i == 0 { &title } else { &small }, width, 130.0 * s)).collect::<Result<_>>()?;
        let total: f32 = made.iter().map(|l| gfx::measure(l).1.min(130.0 * s) + 6.0 * s).sum();
        let mut y = middle - total / 2.0;
        for (i, l) in made.iter().enumerate() {
            c.text(l, left, y, if i == 0 { skin.theme.colors.text } else { skin.theme.colors.text_secondary });
            y += gfx::measure(l).1.min(130.0 * s) + if i == 0 { 10.0 } else { 4.0 } * s;
        }
        Ok(())
    }

    /// How far a film is, from 0 to 1, with its seconds.
    fn progress(film: &Film) -> (f32, f64, f64) {
        let of = |v: Result<windows::Win32::System::Com::StructuredStorage::PROPVARIANT>| v.ok().and_then(|v| i64::try_from(&v).ok().or_else(|| u64::try_from(&v).ok().map(|v| v as i64))).unwrap_or(0) as f64 / 1e7;
        let (at, all) = unsafe { (of(film.player.GetPosition(&MFP_POSITIONTYPE_100NS)), of(film.player.GetDuration(&MFP_POSITIONTYPE_100NS))) };
        (if all > 0.0 { (at / all).clamp(0.0, 1.0) as f32 } else { 0.0 }, at, all)
    }

    fn film_line(&self, r: RectF, s: f32) -> RectF {
        rect(r.left + 60.0 * s, r.bottom - 44.0 * s, r.right - r.left - 180.0 * s, 44.0 * s)
    }

    fn paint_film(&self, c: &Canvas, skin: &Skin, r: RectF, film: &Film) -> Result<()> {
        let (s, colors) = (skin.s, &skin.theme.colors);
        let (part, at, all) = Self::progress(film);
        let below = rect(r.left, r.bottom - 44.0 * s, r.right - r.left, 44.0 * s);
        if !film.sound {
            // The film is seen through here: it is in a window below.
            unsafe { c.dc.PushAxisAlignedClip(&RectF { bottom: below.top, ..r }, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED) };
            unsafe { c.dc.Clear(None) };
            unsafe { c.dc.PopAxisAlignedClip() };
        } else {
            c.text_centred(&skin.gfx, "\u{E8D6}", &skin.gfx.font(&skin.theme.fonts.icons, 54.0 * s, gfx::REGULAR)?, RectF { bottom: below.top, ..r }, colors.accent);
        }
        let on = unsafe { film.player.GetState() }.is_ok_and(|s| s == MFP_MEDIAPLAYER_STATE_PLAYING);
        c.text_centred(&skin.gfx, if on { "\u{E769}" } else { "\u{E768}" }, &skin.fonts.glyphs, rect(below.left + 8.0 * s, below.top, 44.0 * s, 44.0 * s), colors.text);
        let line = self.film_line(r, s);
        let y = (line.top + line.bottom) / 2.0;
        c.fill_round(rect(line.left, y - 2.0 * s, line.right - line.left, 4.0 * s), 2.0 * s, colors.text_disabled);
        c.fill_round(rect(line.left, y - 2.0 * s, (line.right - line.left) * part, 4.0 * s), 2.0 * s, colors.accent);
        c.fill_round(rect(line.left + (line.right - line.left) * part - 6.0 * s, y - 6.0 * s, 12.0 * s, 12.0 * s), 6.0 * s, colors.accent);
        let clock = |t: f64| format!("{}:{:02}", t as u64 / 60, t as u64 % 60);
        let text = skin.gfx.layout(&format!("{} / {}", clock(at), clock(all)), &skin.fonts.small, 120.0 * s, 44.0 * s)?;
        c.text(&text, line.right + 16.0 * s, below.top, colors.text_secondary);
        Ok(())
    }

    fn bar(&self, skin: &Rc<Skin>, canvas: Option<&Canvas>, event: Event) -> Option<Do> {
        let (w, h) = self.client();
        let s = skin.s;
        let full = self.full.get().is_some();
        let pointer = self.pointer.get();
        if full && !(pointer.1 >= 0.0 && pointer.1 < (BAR + 10.0) * s) {
            return None;
        }
        let ui = Ui { gfx: &skin.gfx, t: &skin.theme, fonts: &skin.fonts, s, canvas, pointer, event, active: &self.active, clip: rect(0.0, 0.0, w as f32, h as f32) };
        if let (Some(c), true) = (canvas, full) {
            c.fill(rect(0.0, 0.0, w as f32, BAR * s), Color::rgba(0x20, 0x20, 0x22, 235));
        }
        let side = 32.0 * s;
        let y = (BAR * s - side) / 2.0;
        let mut out = None;
        let mut x = 8.0 * s;
        let mut left = |glyph: char, what: Do, out: &mut Option<Do>| {
            let r = rect(x, y, side, side);
            x += side + 2.0 * s;
            let touch = ui.touch(id(("look", format!("{what:?}"))), r);
            if touch.hover {
                ui.fill(r, 5.0, ui.t.window.item_hover);
            }
            ui.text(&glyph.to_string(), &ui.fonts.small_glyphs, r, ui.t.colors.text, Align::Center);
            if touch.clicked {
                *out = Some(what);
            }
        };
        left('\u{E8BB}', Do::Close, &mut out);
        left(if full { '\u{E73F}' } else { '\u{E740}' }, Do::Full, &mut out);
        let count = self.files.borrow().len();
        if count > 1 {
            left('\u{E76B}', Do::Step(-1), &mut out);
            left('\u{E76C}', Do::Step(1), &mut out);
        }
        if self.pages().first().is_some_and(|p| p.picture) {
            left('\u{E7AD}', Do::Turn, &mut out);
        }
        let mut right = w as f32 - 10.0 * s;
        if let Some(file) = self.file() {
            let text = self.opener(&file);
            let bw = (ui.measure(&text, &ui.fonts.small) + 24.0 * s).min(w as f32 * 0.4);
            let r = rect(right - bw, y, bw, side);
            let touch = ui.touch(id("open with"), r);
            ui.control(r, touch);
            ui.text(&text, &ui.fonts.small, RectF { left: r.left + 8.0 * s, right: r.right - 8.0 * s, ..r }, ui.t.colors.text, Align::Center);
            if touch.clicked {
                out = Some(Do::Open);
            }
            right = r.left - 12.0 * s;
            let mut name = file.file_name().unwrap_or(file.as_os_str()).to_string_lossy().into_owned();
            if count > 1 {
                name = format!("{name}  ({}/{count})", self.at.get() + 1);
            }
            ui.text(&name, &ui.fonts.text, RectF { left: x + 8.0 * s, top: 0.0, right, bottom: BAR * s }, ui.t.colors.text, Align::Left);
        }
        out
    }

    /// What the button that opens it says.
    fn opener(&self, file: &Path) -> String {
        let with = |name: &str| fill(tr("Open with {}", "Abrir con {}"), &[name]);
        if preview::is_pdf(file) || preview::is_picture(file) {
            return with("Preview");
        }
        if file.is_dir() {
            return tr("Open", "Abrir").to_owned();
        }
        let cached = self.name_of.borrow().as_ref().filter(|(f, _)| f == file).map(|(_, n)| n.clone());
        cached.unwrap_or_else(|| {
            let name = openers::that_works(file).map_or_else(|| tr("Open", "Abrir").to_owned(), |o| with(&o.name));
            self.name_of.replace(Some((file.to_owned(), name.clone())));
            name
        })
    }

    // Doing.

    fn react(&self, event: Event) -> bool {
        let Some(skin) = self.skin() else { return false };
        let what = self.bar(&skin, None, event);
        let taken = self.active.get().is_some();
        if event == Event::Release {
            self.active.set(None);
        }
        if let Some(what) = what {
            self.act(what);
        }
        self.invalidate();
        taken
    }

    fn act(&self, what: Do) {
        match what {
            Do::Close => self.hide(),
            Do::Full => self.toggle_full(),
            Do::Step(by) => self.step(by),
            Do::Turn => {
                if let Showing::Pages(pages) = &mut *self.showing.borrow_mut() {
                    pages.iter_mut().for_each(|p| Rc::make_mut(p).rotate(3));
                }
                let size = self.pages().first().map(|p| p.room());
                if let Some(size) = size {
                    self.fit(size);
                }
            }
            Do::Open => {
                let Some(file) = self.file() else { return };
                self.hide();
                let known = preview::is_pdf(&file) || preview::is_picture(&file);
                if known && preview::open(std::slice::from_ref(&file)) {
                    return;
                }
                if file.is_dir() {
                    process::open_folder(&file.to_string_lossy());
                } else if let Some(opener) = openers::that_works(&file).filter(|_| process::is_for_the_store(&file)) {
                    // Its usual program may be the one that does not open, and then this window is what would come back.
                    if let Err(e) = opener.launch(&file) {
                        log!("open {}: {e}", file.display());
                    }
                } else {
                    process::open(None, &file.to_string_lossy(), "");
                }
            }
        }
    }

    fn step(&self, by: isize) {
        let count = self.files.borrow().len() as isize;
        if count > 1 {
            self.at.set((self.at.get() as isize + by).rem_euclid(count) as usize);
            self.load();
        }
    }

    fn on_key(&self, key: VIRTUAL_KEY) {
        let ctrl = key_down(VK_CONTROL.0);
        let pages = self.pages();
        match key {
            VK_ESCAPE if self.full.get().is_some() => self.toggle_full(),
            VK_SPACE | VK_ESCAPE => self.hide(),
            VK_RETURN => self.act(Do::Open),
            VK_F11 => self.toggle_full(),
            VK_OEM_PLUS | VK_ADD if ctrl => self.stage.zoom_by(&pages, 1.25, None),
            VK_OEM_MINUS | VK_SUBTRACT if ctrl => self.stage.zoom_by(&pages, 0.8, None),
            VK_0 | VK_9 if ctrl => self.stage.zoom_to(&pages, Zoom::Fit, None),
            VK_LEFT | VK_RIGHT if self.files.borrow().len() > 1 => self.step(if key == VK_RIGHT { 1 } else { -1 }),
            VK_PRIOR | VK_NEXT => self.scroll_by(self.stage.space().1 * if key == VK_NEXT { 0.9 } else { -0.9 }),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END => {
                // The window that asked chooses another, and asks again.
                let owner = self.owner.get();
                if unsafe { IsWindow(Some(owner)) }.as_bool() {
                    let _ = unsafe { PostMessageW(Some(owner), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1)) };
                }
            }
            _ => {}
        }
        self.clock.wake();
        self.invalidate();
    }

    fn scroll_by(&self, by: f32) {
        let r = self.inside();
        if let Showing::Text { length, .. } = &*self.showing.borrow() {
            let most = (length + 36.0 * frame::scale(self.hwnd) - (r.bottom - r.top)).max(0.0);
            self.scroll.set((self.scroll.get() + by).clamp(0.0, most));
        }
        let pages = self.pages();
        if !pages.is_empty() {
            self.stage.scroll_by(&pages, 0.0, by);
        }
        self.clock.wake();
        self.invalidate();
    }

    fn play_next(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_PLAY) };
        let next = {
            let mut f = self.frames.borrow_mut();
            if f.0.is_empty() {
                return;
            }
            f.1 = (f.1 + 1) % f.0.len();
            f.0[f.1].clone()
        };
        if let (Some(skin), Some(page)) = (self.skin(), self.pages().first()) {
            self.stage.loaded(&skin.gfx, page.leaf, next.0);
        }
        unsafe { SetTimer(Some(self.hwnd), TIMER_PLAY, next.1.max(10), None) };
        self.invalidate();
    }

    /// Where a point is, for Windows: the edges change the size, and what is not a button moves the window.
    fn part(&self, p: POINT) -> u32 {
        if self.full.get().is_some() {
            return HTCLIENT;
        }
        let (w, h) = self.client();
        let s = frame::scale(self.hwnd);
        let edge = (6.0 * s) as i32;
        let (left, right, top, bottom) = (p.x < edge, p.x >= w - edge, p.y < edge, p.y >= h - edge);
        match (left, right, top, bottom) {
            (true, _, true, _) => HTTOPLEFT,
            (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (true, ..) => HTLEFT,
            (_, true, ..) => HTRIGHT,
            (_, _, true, _) => HTTOP,
            (_, _, _, true) => HTBOTTOM,
            _ => {
                let buttons = if self.files.borrow().len() > 1 { 5.0 } else { 3.0 } * 34.0 + 8.0;
                let open = self.file().map_or(0.0, |f| self.skin().map_or(0.0, |k| k.gfx.layout(&self.opener(&f), &k.fonts.small, 900.0, 40.0).map_or(0.0, |l| gfx::measure(&l).0) + 34.0 * s));
                let on_bar = (p.y as f32) < BAR * s && p.x as f32 > buttons * s && (p.x as f32) < w as f32 - open;
                if on_bar { HTCAPTION } else { HTCLIENT }
            }
        }
    }

    fn on_down(&self, p: Point) {
        self.pointer.set(p);
        unsafe { SetCapture(self.hwnd) };
        if self.react(Event::Press) {
            return;
        }
        let s = frame::scale(self.hwnd);
        let r = self.inside();
        let film = matches!(&*self.showing.borrow(), Showing::Film(_));
        if film && contains(&r, p.0, p.1) {
            if contains(&self.film_line(r, s), p.0, p.1) { self.seek(p) } else { self.toggle_film() }
            return self.invalidate();
        }
        self.held.set(Some((p, self.stage.scrolled())));
    }

    fn seek(&self, p: Point) {
        let line = self.film_line(self.inside(), frame::scale(self.hwnd));
        if let Showing::Film(film) = &*self.showing.borrow() {
            let part = ((p.0 - line.left) / (line.right - line.left)).clamp(0.0, 1.0) as f64;
            let to = (Self::progress(film).2 * part * 1e7) as i64;
            let _ = unsafe { film.player.SetPosition(&MFP_POSITIONTYPE_100NS, &to.into()) };
        }
    }
}

/// What the buttons of the bar do.
#[derive(Clone, Copy, Debug)]
enum Do {
    Close,
    Full,
    Step(isize),
    Turn,
    Open,
}

/// The start of a text, if it is one.
fn read_text(path: &Path) -> Option<String> {
    use std::io::Read;
    const MOST: u64 = 300_000;
    let mut data = Vec::new();
    std::fs::File::open(path).ok()?.take(MOST).read_to_end(&mut data).ok()?;
    decoded(&data)
}

fn decoded(data: &[u8]) -> Option<String> {
    let wide = |little: bool| {
        let units: Vec<u16> = data[2..].as_chunks::<2>().0.iter().map(|b| if little { u16::from_le_bytes(*b) } else { u16::from_be_bytes(*b) }).collect();
        Some(String::from_utf16_lossy(&units))
    };
    match data {
        [0xFF, 0xFE, ..] => return wide(true),
        [0xFE, 0xFF, ..] => return wide(false),
        _ => {}
    }
    if data.iter().take(8000).any(|b| *b == 0) {
        return None;
    }
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    Some(match std::str::from_utf8(data) {
        Ok(t) => t.to_owned(),
        // Only the last letter was cut.
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&data[..e.valid_up_to()]).into_owned(),
        // From before there was one way of writing them all.
        Err(_) => data.iter().map(|b| *b as char).collect(),
    })
}

/// Kind, size and date of a file, or how many things a folder has.
fn known(path: &Path) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut info = SHFILEINFOW::default();
        SHGetFileInfoW(&HSTRING::from(path), Default::default(), Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME);
        let kind = from_wide(&info.szTypeName);
        if !kind.is_empty() {
            out.push(kind);
        }
    }
    if path.is_dir() {
        let count = std::fs::read_dir(path).map_or(0, |d| d.count());
        out.push(counted(count, ("item", "elemento"), ("items", "elementos")));
    } else if let Ok(d) = std::fs::metadata(path) {
        out.push(picture::weight(d.len()));
    }
    let when = picture::facts_of(path, &["System.DateModified"]);
    out.extend(when.into_iter().map(|(n, v)| format!("{n}: {v}")));
    out
}

thread_local!(static LOOK: RefCell<Option<Rc<Look>>> = const { RefCell::new(None) });

unsafe extern "system" fn hostproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COPYDATA => {
                let data = &*(l.0 as *const COPYDATASTRUCT);
                if data.dwData != preview::SHOW {
                    return LRESULT(0);
                }
                let units = std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2);
                let Some((owner, paths)) = preview::unpack(units) else { return LRESULT(0) };
                ask(owner, paths.into_iter().map(PathBuf::from).collect());
                LRESULT(1)
            }
            WM_TIMER if w.0 == TIMER_END => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            m if m == ipc::command_message() && ipc::Command::from_wparam(w) == Some(ipc::Command::Quit) => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

/// Shows them once the current message is over: whoever sent it is waiting.
fn ask(owner: HWND, files: Vec<PathBuf>) {
    let Some(look) = LOOK.with_borrow(|l| l.clone()) else { return };
    let raw = Box::into_raw(Box::new((owner.0 as isize, files)));
    let _ = unsafe { PostMessageW(Some(look.hwnd), MSG_SHOW, WPARAM(0), LPARAM(raw as isize)) };
}

const MSG_SHOW: u32 = WM_APP + 1;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let default = || DefWindowProcW(hwnd, msg, w, l);
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Look;
        if raw.is_null() {
            return default();
        }
        Rc::increment_strong_count(raw);
        let look = Rc::from_raw(raw);
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                look.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            // It is all ours: the frame is only there so that Windows lets it be resized, and gives it a shadow.
            WM_NCCALCSIZE if w.0 != 0 => return LRESULT(0),
            WM_NCACTIVATE => return LRESULT(1),
            WM_NCHITTEST => {
                let mut p = point_from(l);
                let _ = ScreenToClient(hwnd, &mut p);
                return LRESULT(look.part(p) as isize);
            }
            WM_ENTERSIZEMOVE => look.moved.set(true),
            WM_SIZE => {
                let (w, h) = look.client();
                if let Some(skin) = look.skin()
                    && skin.surface.resize(w as u32, h as u32).is_err()
                {
                    let _ = look.build();
                }
                look.stage.room.set(look.inside());
                look.stage.settle(&look.pages());
                look.place_film();
                look.paint();
            }
            WM_GETMINMAXINFO => {
                let s = frame::scale(hwnd);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (340.0 * s) as i32, y: (180.0 * s) as i32 };
            }
            WM_DPICHANGED => drop(look.build()),
            WM_NCLBUTTONDBLCLK if w.0 as u32 == HTCAPTION => look.toggle_full(),
            WM_MOUSEMOVE => {
                let p = point();
                look.pointer.set(p);
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                if let Some((from, scroll)) = look.held.get() {
                    look.stage.scroll_to(&look.pages(), (scroll.0 - p.0 + from.0, scroll.1 - p.1 + from.1), false);
                }
                look.invalidate();
            }
            WM_MOUSELEAVE => {
                look.pointer.set((-1.0, -1.0));
                look.invalidate();
            }
            WM_LBUTTONDOWN => look.on_down(point()),
            WM_LBUTTONDBLCLK => {
                look.pointer.set(point());
                if point().1 > look.inside().top && !matches!(&*look.showing.borrow(), Showing::Film(_)) {
                    look.toggle_full();
                }
            }
            WM_LBUTTONUP => {
                look.pointer.set(point());
                look.held.set(None);
                look.react(Event::Release);
                let _ = ReleaseCapture();
            }
            WM_MOUSEWHEEL => {
                let notches = hiword(w) as f32 / WHEEL_DELTA as f32;
                if key_down(VK_CONTROL.0) {
                    look.stage.zoom_by(&look.pages(), 1.18f32.powf(notches), Some(look.pointer.get()));
                    look.clock.wake();
                    look.invalidate();
                } else {
                    look.scroll_by(-notches * 100.0 * frame::scale(hwnd));
                }
            }
            WM_KEYDOWN => look.on_key(VIRTUAL_KEY(w.0 as u16)),
            WM_TIMER if w.0 == TIMER_PLAY => look.play_next(),
            WM_TIMER if w.0 == TIMER_FILM => look.tick_film(),
            MSG_SHOW => {
                let (owner, files) = *Box::from_raw(l.0 as *mut (isize, Vec<PathBuf>));
                look.show(HWND(owner as *mut _), files);
            }
            engine::MSG_DONE => engine::receive(&*look, l),
            WM_CLOSE => look.hide(),
            m if m == ipc::config_message() => drop(look.build()),
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(raw));
                return default();
            }
            _ => return default(),
        }
        LRESULT(0)
    }
}

/// Shows files, and waits for more to show.
pub fn run(owner: isize, files: Vec<PathBuf>) {
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) } {
        return log!("OleInitialize: {e}");
    }
    register_class(preview::HOST_CLASS, WNDCLASS_STYLES(0), Some(hostproc));
    let made = create_window(preview::HOST_CLASS, "Preview", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None).and_then(Look::new);
    match made {
        Ok(look) => {
            LOOK.set(Some(look.clone()));
            look.show(HWND(owner as *mut _), files);
        }
        Err(e) => return log!("look: {e}"),
    }
    let _ = Config::load();
    run_message_loop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_read_however_they_are_written() {
        assert_eq!(decoded("año\r\n".as_bytes()).as_deref(), Some("año\r\n"));
        assert_eq!(decoded(b"\xEF\xBB\xBFhola").as_deref(), Some("hola"));
        assert_eq!(decoded(b"\xFF\xFEa\0\xF1\0").as_deref(), Some("añ"));
        assert_eq!(decoded(b"a\xF1o").as_deref(), Some("año"));
        assert_eq!(decoded(b"MZ\x90\0\x03\0"), None);
        // Cut in the middle of a letter.
        assert_eq!(decoded(&"aé".as_bytes()[..2]).as_deref(), Some("a"));
    }

    #[test]
    fn a_window_has_a_place_before_what_it_shows_is_known() {
        assert!(guess(Path::new("a.pdf")).1 > guess(Path::new("a.pdf")).0);
        assert_eq!(guess(Path::new("a.RS")), (760.0, 820.0));
        assert_eq!(guess(Path::new("a.zip")), (560.0, 320.0));
    }
}
