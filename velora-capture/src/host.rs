//! Joins everything: takes the orders, and decides what happens with what was captured. The program ends when there is
//! nothing of its own left on screen.

use crate::editor::{Kind, Memory, Outcome, View};
use crate::live::{self, Countdown, Live};
use crate::notice::{self, About, Card};
use crate::overlay::{self, Overlay};
use crate::pin::{self, Pin};
use crate::{grab, store};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use velora_core::record::{Plan, Recorder, encoder};
use velora_core::config::{self, Config};
use velora_core::dialog::{self, Question};
use velora_core::flyout::Flyout;
use velora_core::gfx::{self, Gfx, Pixels, RectF};
use velora_core::i18n::tr;
use velora_core::ipc::{self, CaptureOrder, Command, Recording};
use velora_core::theme::schema::{self, Kind as OptionKind};
use velora_core::theme::{self, Theme};
use velora_core::win::*;
use velora_core::{backdrop, clipboard, log, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

const MSG_SOON: u32 = WM_APP + 1;
const TIMER_END: usize = 1;
/// How long it waits for something else to do before it closes. The next capture is ready at once meanwhile: most of the
/// time it takes to appear goes in waking up the graphics card.
const REST: u32 = if cfg!(debug_assertions) { 400 } else { 5 * 60 * 1000 };

type Job = Box<dyn FnOnce()>;

struct Host {
    view: RefCell<Rc<View>>,
    memory: RefCell<Memory>,
    /// What is being done where nobody sees it.
    jobs: Cell<u32>,
}

thread_local! {
    static HOST: OnceCell<Host> = const { OnceCell::new() };
    static SOON: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
}

/// The same, from other threads.
static BACK: Mutex<Vec<Box<dyn FnOnce() + Send>>> = Mutex::new(Vec::new());
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn with<R>(f: impl FnOnce(&Host) -> R) -> R {
    HOST.with(|h| f(h.get().expect("the host is there from the start")))
}

pub fn window() -> HWND {
    HWND(WINDOW.load(Relaxed) as *mut _)
}

fn wake() {
    let _ = unsafe { PostMessageW(Some(window()), MSG_SOON, WPARAM(0), LPARAM(0)) };
}

/// Does something once the current message is over.
pub fn soon(job: impl FnOnce() + 'static) {
    SOON.with_borrow_mut(|s| s.push(Box::new(job)));
    wake();
}

/// Does something on the thread of the windows.
fn back(job: impl FnOnce() + Send + 'static) {
    BACK.lock().unwrap().push(Box::new(job));
    wake();
}

/// Works on another thread, and then goes on with the result on this one.
fn work<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) + Send + 'static) {
    with(|h| h.jobs.set(h.jobs.get() + 1));
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let result = job();
        back(move || {
            with(|h| h.jobs.set(h.jobs.get() - 1));
            then(result);
            settle();
        });
    });
}

fn new_view(gfx: Rc<Gfx>) -> Rc<View> {
    Rc::new(View { gfx, theme: Theme::load(theme::Surface::App), config: Config::load() })
}

fn view() -> Rc<View> {
    with(|h| h.view.borrow().clone())
}

fn reload() {
    let new = new_view(view().gfx.clone());
    with(|h| h.view.replace(new.clone()));
    if let Some(o) = overlay::current() {
        o.editor.view.replace(new);
        o.repaint();
    }
}

fn memory_file() -> PathBuf {
    log::data_dir().join("capture.json")
}

pub fn memory() -> Memory {
    with(|h| h.memory.borrow().clone())
}

pub fn remember(new: Memory) {
    with(|h| {
        if h.memory.replace(new.clone()) != new
            && let Err(e) = config::write_json(&memory_file(), &new.write())
        {
            log!("capture.json: {e}");
        }
    });
}

/// Ends the program in a while, unless there is something else to do by then.
pub fn settle() {
    unsafe { SetTimer(Some(window()), TIMER_END, REST, None) };
}

fn is_busy() -> bool {
    overlay::current().is_some() || live::current().is_some() || live::is_counting() || notice::any() || pin::any() || with(|h| h.jobs.get() > 0) || !SOON.with_borrow(|s| s.is_empty())
}

pub fn start(order: CaptureOrder) -> Result<()> {
    register_class(ipc::CAPTURE_CLASS, WNDCLASS_STYLES(0), Some(wndproc));
    let hwnd = create_window(ipc::CAPTURE_CLASS, "Capture", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None)?;
    WINDOW.store(hwnd.0 as isize, Relaxed);
    let memory = std::fs::read_to_string(memory_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).map(|v| Memory::read(&v)).unwrap_or_default();
    let host = Host { view: RefCell::new(new_view(Rc::new(Gfx::new()?))), memory: RefCell::new(memory), jobs: Cell::default() };
    HOST.with(|h| drop(h.set(host)));
    obey(order);
    Ok(())
}

fn obey(order: CaptureOrder) {
    if let Some(live) = live::current()
        && matches!(order, CaptureOrder::Video | CaptureOrder::Stop)
    {
        return live.stop();
    }
    if live::is_counting() {
        // The same key that started it.
        if matches!(order, CaptureOrder::Video | CaptureOrder::Stop) {
            Countdown::cancel();
        }
        return;
    }
    match order {
        CaptureOrder::Stop => {}
        CaptureOrder::Screen => whole_screen(true),
        CaptureOrder::CopyScreen => whole_screen(false),
        CaptureOrder::Area => open(Kind::Picture, false),
        CaptureOrder::CopyArea => open(Kind::Picture, true),
        CaptureOrder::Video => open(Kind::Video, false),
        CaptureOrder::Later => later(),
    }
    settle();
}

fn later() {
    let view = view();
    let Some(first) = backdrop::monitors().into_iter().next() else { return };
    // In a corner, away from what is about to be opened.
    let work = notice::work_area(&first);
    let side = (190.0 * first.scale) as i32;
    let corner = RECT { left: work.right - side, top: work.bottom - side, right: work.right, bottom: work.bottom };
    Countdown::start(&view, 3, &corner, || open(Kind::Picture, false));
}

fn open(kind: Kind, copy: bool) {
    if let Some(o) = overlay::current() {
        o.editor.kind.set(kind);
        return o.repaint();
    }
    notice::dismiss();
    // Something may have changed since the last time.
    reload();
    let view = view();
    COPY.set(copy);
    let at_once = copy || view.config.capture.at_once;
    if let Err(e) = Overlay::open(&view, kind, at_once) {
        // The graphics card may have started again while this waited.
        log!("overlay: {e}");
        let again = Gfx::new().and_then(|gfx| {
            let view = new_view(Rc::new(gfx));
            with(|h| h.view.replace(view.clone()));
            Overlay::open(&view, kind, at_once)
        });
        if let Err(e) = again {
            log!("overlay, again: {e}");
        }
    }
}

thread_local! {
    /// Whether the area that is being chosen only goes to the clipboard.
    static COPY: Cell<bool> = const { Cell::new(false) };
}

fn whole_screen(save: bool) {
    let view = view();
    match grab::whole(view.config.capture.pointer) {
        Ok(pixels) => keep(pixels, true, save.then(picture_file)),
        Err(e) => log!("capture: {e}"),
    }
}

pub fn picture_file() -> PathBuf {
    store::picture_file(&view().config.capture)
}

/// Leaves a picture where it is wanted, and shows it in a corner.
pub fn keep(pixels: Pixels, copy: bool, save: Option<PathBuf>) {
    let options = view().config.capture.clone();
    let shows = options.notice;
    let job = move || -> std::result::Result<_, String> {
        let text = |e: windows::core::Error| e.message();
        let png = copy.then(|| gfx::wic_factory().and_then(|wic| gfx::png(&wic, &pixels))).transpose().map_err(text)?;
        if let Some(path) = &save {
            let is_png = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
            let file = match &png {
                Some(png) if is_png => png.clone(),
                _ => store::encode(&pixels, path, &options).map_err(text)?,
            };
            std::fs::write(path, file).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok((pixels, png, save))
    };
    work(job, move |result| {
        let view = view();
        let (pixels, png, path) = match result {
            Ok(done) => done,
            Err(e) => return trouble(tr("The picture could not be saved", "No se pudo guardar la imagen"), &e),
        };
        if let Some(png) = &png
            && let Err(e) = clipboard::set_image(window(), pixels.width, pixels.height, &pixels.data, png)
        {
            return trouble(tr("The picture could not be copied", "No se pudo copiar la imagen"), &e.message());
        }
        if !shows {
            return;
        }
        let title = match (&png, &path) {
            (Some(_), Some(_)) => tr("Copied and saved", "Copiada y guardada"),
            (Some(_), None) => tr("Copied", "Copiada"),
            _ => tr("Saved", "Guardada"),
        };
        let pixels = Rc::new(pixels);
        let card = Card { title: title.into(), detail: format!("{} × {}", pixels.width, pixels.height), path, about: About::Picture(pixels.clone()) };
        notice::show(&view, card, Some(&pixels));
    });
}

fn trouble(title: &str, why: &str) {
    log!("{title}: {why}");
    notice::show(&view(), Card { title: title.into(), detail: why.into(), path: None, about: About::Trouble }, None);
}

pub fn pin(pixels: Pixels, at: Option<POINT>) {
    let middle = || {
        let r = backdrop::monitors().first().map_or(RECT::default(), |m| m.rect);
        POINT { x: (r.left + r.right - pixels.width as i32) / 2, y: (r.top + r.bottom - pixels.height as i32) / 2 }
    };
    let at = at.unwrap_or_else(middle);
    if let Err(e) = Pin::open(&view(), pixels, at) {
        trouble(tr("The picture could not be pinned", "No se pudo fijar la imagen"), &e.message());
    }
}

/// Does what the editor asked for.
pub fn carry_out(o: &Rc<Overlay>, outcome: Outcome) {
    let options = view().config.capture.clone();
    let picture = || match o.editor.picture() {
        Ok(pixels) => Some(pixels),
        Err(e) => {
            trouble(tr("The picture could not be made", "No se pudo crear la imagen"), &e.message());
            None
        }
    };
    let finish = |copy: bool, save: Option<PathBuf>| {
        let pixels = picture();
        o.close();
        if let Some(pixels) = pixels {
            keep(pixels, copy, save);
        }
    };
    match outcome {
        Outcome::Close => o.close(),
        Outcome::Accept if COPY.get() => finish(true, None),
        Outcome::Accept => finish(options.accept != "save", (options.accept != "copy").then(picture_file)),
        Outcome::Copy => finish(true, None),
        Outcome::Save => finish(false, Some(picture_file())),
        Outcome::SaveAs => {
            o.asking.set(true);
            let chosen = store::ask(o.hwnd, &picture_file());
            o.asking.set(false);
            match chosen {
                Ok(Some(path)) => finish(false, Some(path)),
                Ok(None) => {}
                Err(e) => trouble(tr("The picture could not be saved", "No se pudo guardar la imagen"), &e.message()),
            }
        }
        Outcome::Pin => {
            let (pixels, area) = (picture(), o.area());
            o.close();
            if let Some(pixels) = pixels {
                pin(pixels, Some(POINT { x: area.left, y: area.top }));
            }
        }
        Outcome::OpenWith(at) => open_with(o, at),
        Outcome::Record => {
            // What is recorded is a part of one or more monitors.
            let area = o.area();
            let first = o.editor.picture().map(Rc::new);
            o.close();
            match first {
                Ok(first) => record(area, first),
                Err(e) => log!("record: {e}"),
            }
        }
        Outcome::Later => {
            o.close();
            later();
        }
        Outcome::Folder => {
            let config = &view().config;
            let folder = if o.editor.kind.get() == Kind::Video { store::videos(&config.record) } else { store::pictures(&config.capture) };
            o.close();
            process::open_folder(&folder.to_string_lossy());
        }
        Outcome::Settings => {
            o.close();
            process::open_velora_settings("capture");
        }
        Outcome::Choose(path, at) => choose(o, path, at),
        Outcome::Changed => reload(),
    }
}

/// Under a button, or over it when it is at the bottom.
fn menu(o: &Overlay, menu: &Flyout, at: RectF) -> Option<u32> {
    let monitors = backdrop::monitors();
    let place = o.on_screen((at.left, at.bottom + 4.0));
    let here = |m: &&backdrop::Monitor| place.x >= m.rect.left && place.x < m.rect.right && place.y - 8 >= m.rect.top && place.y - 8 < m.rect.bottom;
    let monitor = monitors.iter().find(here).or(monitors.first())?;
    let view = view();
    menu.show(place, &view.gfx, &o.theme(), monitor)
}

/// Values of an option, with a mark on the current one.
fn choose(o: &Rc<Overlay>, path: &'static str, at: RectF) {
    let now = config::complete();
    let mut flyout = Flyout::new();
    let mut offered: Vec<(&str, &str)> = Vec::new();
    // The codec goes with the quality: together they say how large it will be.
    let paths: &[&'static str] = if path == "record.quality" { &["record.quality", "record.codec", "record.size"] } else { &[path] };
    for (i, path) in paths.iter().enumerate() {
        let Some(item) = schema::find(schema::CONFIG, path) else { continue };
        let OptionKind::Choice(choices) = item.kind else { continue };
        if i > 0 {
            flyout.separator();
        }
        if paths.len() > 1 {
            flyout.heading(schema::localized(item.label));
        }
        for (value, label) in choices {
            let on = config::at(&now, path).as_str() == Some(value);
            offered.push((path, value));
            flyout.item(offered.len() as u32, if on { '\u{E73E}' } else { ' ' }, schema::localized(*label));
        }
    }
    if let Some((path, value)) = menu(o, &flyout, at).and_then(|n| offered.get(n as usize - 1)) {
        config::set(path, (*value).into());
        reload();
    }
}

fn open_with(o: &Rc<Overlay>, at: RectF) {
    let openers = velora_core::openers::of(std::path::Path::new("a.png"));
    let mut flyout = Flyout::new();
    for (i, opener) in openers.iter().enumerate() {
        flyout.item(i as u32 + 1, '\u{E8A7}', &opener.name);
    }
    if openers.is_empty() {
        flyout.item(9999, '\u{E8A7}', tr("No program opens pictures", "Ningún programa abre imágenes")).when(false);
    }
    let Some(opener) = menu(o, &flyout, at).and_then(|n| openers.into_iter().nth(n as usize - 1)) else { return };
    let path = picture_file();
    let options = view().config.capture.clone();
    let made = o.editor.picture().and_then(|p| store::encode(&p, &path, &options));
    o.close();
    let run = || -> std::result::Result<(), String> {
        std::fs::write(&path, made.map_err(|e| e.message())?).map_err(|e| e.to_string())?;
        opener.launch(&path).map_err(|e| format!("{}: {}", opener.name, e.message()))
    };
    if let Err(e) = run() {
        trouble(tr("It could not be opened", "No se pudo abrir"), &e);
    }
}

// Videos.

fn record(area: RECT, first: Rc<Pixels>) {
    let options = view().config.record.clone();
    if encoder::program().is_none() {
        return trouble(tr("Videos cannot be recorded", "No se pueden grabar vídeos"), tr("velora-ffmpeg.exe is missing", "Falta velora-ffmpeg.exe"));
    }
    // Found out while it counts, not to make anybody wait.
    let early = options.clone();
    std::thread::spawn(move || velora_core::record::engine(&early));
    let seconds = options.countdown.parse().unwrap_or(0);
    Countdown::start(&view(), seconds, &area, move || {
        let plan_options = options.clone();
        work(
            move || velora_core::record::engine(&plan_options),
            {
                let first = Pixels::clone(&first);
                move |engine| begin(Plan { area, file: store::video_file(&options), options, engine }, first)
            },
        );
    });
}

fn begin(plan: Plan, first: Pixels) {
    let recorder = Recorder::start(plan, crate::image::frames, || {
        // It may end on its own, when something goes wrong.
        back(|| {
            if let Some(live) = live::current() {
                live.stop();
            }
        });
    });
    if let Err(e) = Live::start(&view(), recorder, Rc::new(first)) {
        trouble(tr("Videos cannot be recorded", "No se pueden grabar vídeos"), &e.message());
    }
}

/// Waits for the end of a recording, and compresses it when that was left for later.
pub fn finish(recorder: Recorder, first: Rc<Pixels>) {
    let plan = recorder.plan.clone();
    let first = Pixels::clone(&first);
    work(
        move || recorder.finish(),
        move |result| {
            if let Some(live) = live::current() {
                live.close();
            }
            match result {
                Ok(length) if plan.is_live() => done(plan, length, first, None),
                Ok(length) => transcode(plan.draft(), plan, length, first),
                Err(e) => trouble(tr("The recording failed", "Falló la grabación"), &e),
            }
        },
    );
}

pub fn discard(recorder: Recorder) {
    let (file, draft) = (recorder.plan.file.clone(), recorder.plan.draft());
    work(
        move || {
            let _ = recorder.finish();
            for path in [file, draft] {
                let _ = std::fs::remove_file(path);
            }
        },
        |()| {},
    );
}

fn done(plan: Plan, length: f64, first: Pixels, before: Option<u64>) {
    let size = |p: &PathBuf| std::fs::metadata(p).map_or(0, |m| m.len());
    let (path, now) = (plan.file.clone(), size(&plan.file));
    let (w, h) = plan.size();
    let detail = match before {
        Some(before) => format!("{} → {}", store::weight(before), store::weight(now)),
        None => format!("{} · {w} × {h}", store::weight(now)),
    };
    let title = if before.is_some() { tr("Smaller copy", "Copia más ligera") } else { tr("Video saved", "Vídeo guardado") };
    let card = Card { title: title.into(), detail, path: Some(path), about: About::Video(Box::new(plan), length) };
    notice::show(&view(), card, Some(&first));
}

/// Compresses a file into that of the plan while a card says how far it is.
fn transcode(from: PathBuf, plan: Plan, length: f64, first: Pixels) {
    let is_draft = from == plan.draft();
    let stop = Arc::new(AtomicBool::new(false));
    let card = Card { title: tr("Compressing", "Comprimiendo").into(), detail: String::new(), path: None, about: About::Work(stop.clone()) };
    notice::show(&view(), card, Some(&first));
    let mut how = plan.how(false);
    if !is_draft {
        let (w, h) = plan.size();
        how.extend(["-vf".to_owned(), format!("scale={w}:{h}:flags=lanczos")]);
    }
    let (source, target) = (from.clone(), plan.file.clone());
    work(
        move || {
            encoder::again(&source, &target, &how, length, |at| {
                back(move || notice::progress(at));
                !stop.load(Relaxed)
            })
        },
        move |result| {
            notice::dismiss();
            match result {
                Ok(()) if is_draft => {
                    let _ = std::fs::remove_file(&from);
                    done(plan, length, first, None);
                }
                Ok(()) => {
                    let before = std::fs::metadata(&from).map_or(0, |m| m.len());
                    done(plan, length, first, Some(before));
                }
                // It is the only copy there is: it stays as it was recorded.
                Err(e) if is_draft => {
                    log!("not compressed: {e}");
                    let _ = std::fs::rename(&from, &plan.file);
                    done(plan, length, first, None);
                }
                // Somebody stopped it.
                Err(e) if e.is_empty() => {}
                Err(e) => trouble(tr("It could not be compressed", "No se pudo comprimir"), &e),
            }
        },
    );
}

/// Makes a lighter copy of a video.
pub fn compress(from: PathBuf, plan: Plan, length: f64) {
    let name = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let folder = from.parent().map(PathBuf::from).unwrap_or_default();
    let to = velora_core::places::free(&folder, &format!("{name} ({})", tr("small", "ligera")), "mp4");
    let first = notice::picture().unwrap_or(Pixels { width: 1, height: 1, data: vec![0, 0, 0, 255] });
    transcode(from, Plan { file: to, ..plan }, length, first);
}

pub fn ask_to_discard() -> bool {
    let view = view();
    let Some(monitor) = backdrop::monitors().into_iter().next() else { return true };
    let question = Question {
        glyph: '\u{E74D}',
        title: tr("Discard the recording?", "¿Descartar la grabación?"),
        text: tr("It will not be saved.", "No se guardará."),
        accept: tr("Discard", "Descartar"),
        danger: true,
    };
    dialog::ask(&question, &view.gfx, &view.theme, &monitor)
}

/// Says in the bar how a recording is going.
pub fn tell_desktop(state: Option<(u64, bool)>) {
    let (kind, seconds) = match state {
        None => (Recording::None, 0),
        Some((seconds, false)) => (Recording::Running, seconds),
        Some((seconds, true)) => (Recording::Paused, seconds),
    };
    ipc::post(ipc::DESKTOP_CLASS, ipc::recording_message(), WPARAM(kind as usize), LPARAM(seconds as isize));
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        MSG_SOON => {
            loop {
                let next = SOON.with_borrow_mut(|s| if s.is_empty() { None } else { Some(s.remove(0)) });
                let Some(job) = next else { break };
                job();
            }
            let jobs = std::mem::take(&mut *BACK.lock().unwrap());
            jobs.into_iter().for_each(|job| job());
        }
        WM_TIMER if w.0 == TIMER_END => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_END) };
            if !is_busy() {
                unsafe { PostQuitMessage(0) };
            }
        }
        WM_HOTKEY if w.0 as i32 == live::HOTKEY_CANCEL => Countdown::cancel(),
        m if m == ipc::capture_message() => {
            if let Some(order) = CaptureOrder::from_wparam(w) {
                obey(order);
            }
        }
        m if m == ipc::command_message() => {
            if Command::from_wparam(w) == Some(Command::Quit) {
                // What is being recorded is not lost.
                match live::current() {
                    Some(live) => live.stop(),
                    None if with(|h| h.jobs.get() > 0) => {}
                    None => unsafe { PostQuitMessage(0) },
                }
            }
        }
        m if m == ipc::config_message() => reload(),
        WM_ENDSESSION if w.0 != 0 => {
            // Windows is going away: the file is closed as well as it can be.
            if let Some(live) = live::current() {
                live.stop();
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}
