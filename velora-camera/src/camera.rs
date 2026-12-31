//! The window: what the camera sees in the middle, what can be changed at its left, and the shutter at its right.

use crate::codes::{self, Meaning};
use crate::device::{self, Device, Dial, Feed, Mode, Seen, Trouble};
use crate::picture::{self, CLOSEST, Film, Zoom};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;
use velora_core::anim::Glide;
use velora_core::config::{self, CameraOptions, Config};
use velora_core::flyout::Flyout;
use velora_core::gfx::{self, Bitmap, Font, Pixels, RectF, rect};
use velora_core::i18n::tr;
use velora_core::record::{Plan, Recorder, encoder};
use velora_core::shell::{self, Pidl};
use velora_core::theme::Color;
use velora_core::ui::{Align, Tips, Ui, height, id, inset, on, width};
use velora_core::window::{self, App, Kind, TITLE, View, Window};
use velora_core::{clipboard, log, process, record};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, PostMessageW, WM_APP, WM_DEVICECHANGE};
use windows::core::{HSTRING, PCWSTR, Result, w};

const KIND: Kind = Kind {
    class: if cfg!(debug_assertions) { w!("VeloraCameraDev") } else { w!("VeloraCamera") },
    title: "Camera",
    size: (980.0, 640.0),
    least: (520.0, 420.0),
    own_buttons: false,
};

/// There is a new frame, or something happened to the camera.
const MSG_FRAME: u32 = WM_APP + 1;
/// Something done in another thread is ready.
const MSG_NEWS: u32 = WM_APP + 2;

const TIMER_TIP: usize = 1;
const TIMER_DEVICES: usize = 2;
const TIMER_RETRY: usize = 3;

/// Device-independent pixels: the columns at each side, and the buttons.
const LEFT: f32 = 60.0;
const RIGHT: f32 = 104.0;
const SMALL: f32 = 40.0;
const SHUTTER: f32 = 68.0;
const OTHER: f32 = 44.0;
const THUMB: f32 = 60.0;

const RED: Color = Color::rgb(0xE8, 0x3B, 0x3B);

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
enum Task {
    Video,
    Photo,
    Scan,
}

impl Task {
    const ALL: [Self; 3] = [Self::Video, Self::Photo, Self::Scan];

    fn name(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Photo => "photo",
            Self::Scan => "scan",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Video => tr("Record a video", "Grabar un vídeo"),
            Self::Photo => tr("Take a photo", "Hacer una foto"),
            Self::Scan => tr("Read a code", "Leer un código"),
        }
    }

    fn glyph(self) -> char {
        match self {
            Self::Video => '\u{E714}',
            Self::Photo => '\u{E722}',
            Self::Scan => '\u{ED14}',
        }
    }
}

#[derive(Clone, Debug)]
enum Action {
    Shoot,
    Task(Task),
    Switch,
    Cameras,
    Quality,
    Timer,
    Grid,
    Mirror,
    Microphone,
    Panel,
    Turn(Dial, i32, bool),
    Zoom(f32),
    Usual,
    Settings,
    Pause,
    Last,
    Retry,
    Privacy,
    OpenCode,
    CopyCode,
    CloseCode,
}

enum News {
    Devices(Vec<Device>),
    Saved(std::result::Result<PathBuf, String>),
    Thumb(PathBuf, Pixels),
    Code(Option<String>),
    Ready(record::encoder::Engine),
    /// The recording ended on its own.
    Cut,
}

/// What a code said, and when it was last in front of the camera.
struct Code {
    text: String,
    meaning: Meaning,
    seen: Instant,
    /// The user has closed it: it does not come back while it is still there.
    closed: bool,
}

/// The last frame on the graphics card.
struct Drawn {
    number: u64,
    bitmap: Bitmap,
    size: (f32, f32),
}

struct Fonts {
    count: Font,
    shutter: Font,
    title: Font,
}

struct Camera {
    hwnd: HWND,
    options: RefCell<CameraOptions>,
    /// `None` until they have been looked for.
    devices: RefCell<Option<Vec<Device>>>,
    feed: RefCell<Option<Feed>>,
    /// One that is going off. The next has to wait for it.
    before: RefCell<Option<Feed>>,
    seen: RefCell<Seen>,
    /// A frame is on its way to the window: there is no need for another message.
    told: Arc<AtomicBool>,
    drawn: RefCell<Option<Drawn>>,
    task: Cell<Task>,
    zoom: Zoom,
    goal: Cell<f32>,
    glide: Glide,
    panel: Cell<bool>,
    /// When the photo is taken.
    countdown: Cell<Option<Instant>>,
    flash: Cell<Option<Instant>>,
    film: RefCell<Option<(Recorder, PathBuf)>>,
    /// Getting ready to record, or writing the end.
    busy: Cell<bool>,
    thumb: RefCell<Option<(PathBuf, Pixels, Option<Bitmap>)>>,
    code: RefCell<Option<Code>>,
    reading: Cell<Option<Instant>>,
    is_reading: Cell<bool>,
    say: RefCell<Option<(String, Instant)>>,
    fonts: RefCell<Option<Fonts>>,
    tips: Tips,
    actions: RefCell<Vec<Action>>,
}

fn send(to: isize, news: News) {
    let raw = Box::into_raw(Box::new(news));
    if unsafe { PostMessageW(Some(HWND(to as *mut _)), MSG_NEWS, WPARAM(0), LPARAM(raw as isize)) }.is_err() {
        drop(unsafe { Box::from_raw(raw) });
    }
}

/// Does something elsewhere, and tells the window.
fn work(hwnd: HWND, what: impl FnOnce() -> Option<News> + Send + 'static) {
    let to = hwnd.0 as isize;
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if let Some(news) = what() {
            send(to, news);
        }
    });
}

fn memory() -> PathBuf {
    log::data_dir().join("camera.json")
}

fn remembered() -> Value {
    std::fs::read_to_string(memory()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
}

fn remember(change: impl FnOnce(&mut Value)) {
    let mut all = remembered();
    change(&mut all);
    if let Err(e) = std::fs::write(memory(), all.to_string()) {
        log!("camera: {e}");
    }
}

/// The sound of a shutter: two short clicks, made here.
fn click() {
    static SOUND: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let sound = SOUND.get_or_init(|| {
        const RATE: u32 = 44_100;
        let mut chance = 0x1234_5678u32;
        let mut noise = || {
            chance ^= chance << 13;
            chance ^= chance >> 17;
            chance ^= chance << 5;
            chance as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        let mut low = 0.0;
        let samples: Vec<i16> = (0..RATE * 16 / 100)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let hit = |at: f32, fade: f32| if t < at { 0.0 } else { (-(t - at) * fade).exp() };
                low += (noise() - low) * 0.35;
                let loud = hit(0.0, 260.0) * 0.8 + hit(0.065, 150.0) * 0.6;
                (low * loud * 0.55 * i16::MAX as f32) as i16
            })
            .collect();
        let size = samples.len() as u32 * 2;
        let mut out = Vec::new();
        out.extend(b"RIFF");
        out.extend((36 + size).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        for v in [1u16, 1] {
            out.extend(v.to_le_bytes());
        }
        out.extend(RATE.to_le_bytes());
        out.extend((RATE * 2).to_le_bytes());
        for v in [2u16, 16] {
            out.extend(v.to_le_bytes());
        }
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        samples.iter().for_each(|s| out.extend(s.to_le_bytes()));
        out
    });
    let _ = unsafe { PlaySoundW(PCWSTR(sound.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
}

/// Where a picture of that size is seen whole.
fn fit(area: &RectF, (w, h): (f32, f32)) -> RectF {
    let k = (width(area) / w.max(1.0)).min(height(area) / h.max(1.0)).max(0.0);
    let (w, h) = ((w * k).round(), (h * k).round());
    rect((area.left + (width(area) - w) / 2.0).round(), (area.top + (height(area) - h) / 2.0).round(), w, h)
}

/// `2:05`, or with hours when there are.
fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl Camera {
    fn new(w: &Rc<Window>) -> Self {
        let kept = remembered();
        let task = Task::ALL.into_iter().find(|t| kept["task"] == t.name()).unwrap_or(Task::Photo);
        let camera = Self {
            hwnd: w.hwnd,
            options: RefCell::new(Config::load().camera),
            devices: RefCell::default(),
            feed: RefCell::default(),
            before: RefCell::default(),
            seen: RefCell::default(),
            told: Arc::default(),
            drawn: RefCell::default(),
            task: Cell::new(task),
            zoom: Zoom::new(),
            goal: Cell::new(1.0),
            glide: Glide::default(),
            panel: Cell::default(),
            countdown: Cell::default(),
            flash: Cell::default(),
            film: RefCell::default(),
            busy: Cell::default(),
            thumb: RefCell::default(),
            code: RefCell::default(),
            reading: Cell::default(),
            is_reading: Cell::default(),
            say: RefCell::default(),
            fonts: RefCell::default(),
            tips: Tips::default(),
            actions: RefCell::default(),
        };
        w.set_title(tr("Camera", "Cámara"));
        camera.look_for_devices();
        camera.look_for_last();
        camera
    }

    fn look_for_devices(&self) {
        work(self.hwnd, || Some(News::Devices(device::list())));
    }

    /// The last picture of the folder, for the corner.
    fn look_for_last(&self) {
        let options = self.options.borrow().clone();
        work(self.hwnd, move || {
            let file = picture::last(&options)?;
            thumb(&file).map(|p| News::Thumb(file, p))
        });
    }

    fn say(&self, text: impl Into<String>) {
        self.say.replace(Some((text.into(), Instant::now())));
    }

    fn is_filming(&self) -> bool {
        self.film.borrow().is_some()
    }

    // The camera.

    fn current(&self) -> Option<Device> {
        let link = self.feed.borrow().as_ref().map(|f| f.link.clone())?;
        self.devices.borrow().iter().flatten().find(|d| d.link == link).cloned()
    }

    fn open(&self, device: &Device) {
        self.rest();
        let wanted = remembered()["modes"][&device.link].as_str().and_then(Mode::read);
        let (to, told) = (self.hwnd.0 as isize, self.told.clone());
        let feed = Feed::open(device, wanted, self.before.take(), move || {
            if !told.swap(true, Relaxed) {
                let _ = unsafe { PostMessageW(Some(HWND(to as *mut _)), MSG_FRAME, WPARAM(0), LPARAM(0)) };
            }
        });
        self.feed.replace(Some(feed));
        self.seen.replace(Seen::default());
        self.drawn.replace(None);
    }

    /// Turns the camera off.
    fn rest(&self) {
        if let Some(feed) = self.feed.take() {
            feed.rest();
            self.before.replace(Some(feed));
        }
        self.told.store(false, Relaxed);
    }

    /// The one that was used the last time, or the first one.
    fn open_usual(&self) {
        let kept = remembered();
        let device = {
            let devices = self.devices.borrow();
            let all = devices.as_deref().unwrap_or_default();
            all.iter().find(|d| kept["device"] == d.link.as_str()).or(all.first()).cloned()
        };
        if let Some(device) = device {
            self.open(&device);
        }
    }

    fn choose(&self, device: &Device) {
        remember(|all| all["device"] = json!(device.link));
        self.open(device);
    }

    fn on_devices(&self, found: Vec<Device>) {
        let there = |link: &str| found.iter().any(|d| d.link == link);
        let lost = self.feed.borrow().as_ref().is_some_and(|f| !there(&f.link));
        let troubled = self.seen.borrow().trouble.is_some();
        self.devices.replace(Some(found));
        if lost {
            self.rest();
            self.seen.replace(Seen::default());
            self.drawn.replace(None);
        }
        if (self.feed.borrow().is_none() || troubled) && !unsafe { IsIconic(self.hwnd) }.as_bool() {
            self.open_usual();
        }
    }

    fn on_frame(&self, w: &Rc<Window>) {
        self.told.store(false, Relaxed);
        // Nobody sees it: the camera rests, and its light goes off.
        if unsafe { IsIconic(self.hwnd) }.as_bool() && !self.is_filming() && !self.busy.get() {
            self.countdown.set(None);
            return self.rest();
        }
        let Some(seen) = self.feed.borrow().as_ref().map(Feed::seen) else { return };
        if seen.trouble.is_some() {
            self.countdown.set(None);
            if matches!(seen.trouble, Some(Trouble::Busy | Trouble::Gone)) {
                w.set_timer(TIMER_RETRY, 3000);
            }
        }
        self.seen.replace(seen);
        if self.countdown.get().is_some_and(|at| Instant::now() >= at) {
            self.countdown.set(None);
            self.take_photo();
        }
        self.read_codes();
        w.invalidate();
    }

    fn read_codes(&self) {
        const EVERY: u128 = 300;
        let wanted = self.task.get() == Task::Scan || self.task.get() == Task::Photo && self.options.borrow().codes;
        if !wanted || self.is_reading.get() || self.reading.get().is_some_and(|t| t.elapsed().as_millis() < EVERY) {
            return;
        }
        let Some(picture) = self.seen.borrow().picture.clone() else { return };
        self.reading.set(Some(Instant::now()));
        self.is_reading.set(true);
        work(self.hwnd, move || Some(News::Code(codes::read(&picture))));
    }

    fn on_code(&self, text: Option<String>) {
        const LASTS: u64 = 6;
        self.is_reading.set(false);
        let mut code = self.code.borrow_mut();
        match (text, code.as_mut()) {
            (Some(text), Some(now)) if now.text == text => now.seen = Instant::now(),
            (Some(text), _) => *code = Some(Code { meaning: codes::meaning(&text), text, seen: Instant::now(), closed: false }),
            (None, Some(now)) if now.seen.elapsed().as_secs() >= LASTS => *code = None,
            _ => {}
        }
    }

    // Pictures and videos.

    fn shoot(&self) {
        if self.seen.borrow().picture.is_none() {
            return;
        }
        match self.task.get() {
            Task::Scan => {}
            Task::Video if self.is_filming() => self.stop_filming(),
            Task::Video => self.get_ready(),
            // Again, it changes its mind.
            Task::Photo if self.countdown.take().is_some() => {}
            Task::Photo => match self.options.borrow().timer.parse::<u64>().unwrap_or(0) {
                0 => self.take_photo(),
                wait => self.countdown.set(Some(Instant::now() + std::time::Duration::from_secs(wait))),
            },
        }
    }

    fn take_photo(&self) {
        let Some(picture) = self.seen.borrow().picture.clone() else { return };
        let options = self.options.borrow().clone();
        if options.sound {
            click();
        }
        self.flash.set(Some(Instant::now()));
        let part = picture::part((picture.width, picture.height), self.zoom.get());
        work(self.hwnd, move || {
            let file = picture::new_file(&options, false);
            Some(News::Saved(picture::save(&picture::cut(&picture, part), &file).map(|()| file)))
        });
    }

    fn get_ready(&self) {
        if self.busy.get() {
            return;
        }
        if encoder::program().is_none() {
            return self.say(tr("velora-ffmpeg.exe is missing: videos cannot be recorded", "Falta velora-ffmpeg.exe: no se pueden grabar vídeos"));
        }
        self.busy.set(true);
        let options = Config::load().record;
        // The first time it has to be found out what this computer is good at.
        work(self.hwnd, move || Some(News::Ready(record::engine(&options))));
    }

    fn film(&self, engine: encoder::Engine) {
        self.busy.set(false);
        let (picture, mode) = {
            let seen = self.seen.borrow();
            (seen.picture.clone(), seen.mode)
        };
        let feed = self.feed.borrow();
        let (Some(picture), Some(feed)) = (picture, feed.as_ref()) else { return };
        let own = self.options.borrow().clone();
        let mut options = Config::load().record;
        (options.sound, options.microphone, options.size) = (false, own.microphone, "original".into());
        options.fps = mode.map_or(30, |m| m.fps.clamp(10, 60)).to_string();
        let file = picture::new_file(&own, true);
        let area = RECT { left: 0, top: 0, right: picture.width as i32, bottom: picture.height as i32 };
        let mut plan = Plan { area, file: file.clone(), options, engine };
        if !plan.is_live() {
            // This one always keeps up.
            plan.options.codec = "h264".into();
        }
        let (eye, zoom, size) = (feed.eye(), self.zoom.clone(), plan.size());
        let to = self.hwnd.0 as isize;
        let recorder = Recorder::start(plan, move |_| Ok(Box::new(Film::new(eye, zoom, size))), move || send(to, News::Cut));
        self.film.replace(Some((recorder, file)));
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
    }

    fn stop_filming(&self) {
        let Some((recorder, file)) = self.film.take() else { return };
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        self.busy.set(true);
        work(self.hwnd, move || Some(News::Saved(recorder.finish().map(|_| file))));
    }

    fn on_saved(&self, result: std::result::Result<PathBuf, String>) {
        self.busy.set(false);
        match result {
            Ok(file) => work(self.hwnd, move || thumb(&file).map(|p| News::Thumb(file, p))),
            Err(e) => {
                log!("camera: {e}");
                self.say(format!("{} {e}", tr("It could not be saved.", "No se pudo guardar.")));
            }
        }
    }

    // What the user asks for.

    fn want(&self, action: Action) {
        self.actions.borrow_mut().push(action);
    }

    fn set_zoom(&self, w: &Window, zoom: f32) {
        self.goal.set(zoom.clamp(1.0, CLOSEST));
        w.wake();
    }

    fn next_choice(path: &str, all: &[&str], now: &str) {
        let at = all.iter().position(|a| *a == now).map_or(0, |i| (i + 1) % all.len());
        config::set(path, all[at].into());
    }

    fn run(&self, w: &Rc<Window>, action: Action) {
        let options = self.options.borrow().clone();
        match action {
            Action::Shoot => self.shoot(),
            Action::Task(task) => {
                if !self.is_filming() && !self.busy.get() {
                    self.task.set(task);
                    self.countdown.set(None);
                    self.code.replace(None);
                    remember(|all| all["task"] = json!(task.name()));
                }
            }
            Action::Switch => {
                let now = self.current();
                let next = {
                    let devices = self.devices.borrow();
                    let all = devices.as_deref().unwrap_or_default();
                    let at = all.iter().position(|d| Some(d) == now.as_ref()).map_or(0, |i| (i + 1) % all.len().max(1));
                    all.get(at).cloned()
                };
                if let Some(next) = next.filter(|n| Some(n) != now.as_ref() && !self.is_filming()) {
                    self.choose(&next);
                }
            }
            Action::Cameras => {
                let all = self.devices.borrow().clone().unwrap_or_default();
                let now = self.current();
                let mut menu = Flyout::new();
                menu.heading(tr("Cameras", "Cámaras"));
                for (i, device) in all.iter().enumerate() {
                    menu.item(i as u32 + 1, '\u{E722}', &device.name).check(Some(device) == now.as_ref());
                }
                if let Some(device) = w.show_menu(&menu, w.pointer.get()).and_then(|i| all.get(i as usize - 1))
                    && !self.is_filming()
                {
                    self.choose(device);
                }
            }
            Action::Quality => {
                let (modes, now) = {
                    let seen = self.seen.borrow();
                    (seen.modes.clone(), seen.mode)
                };
                // The largest first.
                let modes: Vec<Mode> = modes.into_iter().rev().take(40).collect();
                let mut menu = Flyout::new();
                menu.heading(tr("Quality", "Calidad"));
                for (i, mode) in modes.iter().enumerate() {
                    menu.item(i as u32 + 1, '\u{E714}', &mode.name()).hint(&format!("{} × {} · {} fps", mode.width, mode.height, mode.fps)).check(Some(*mode) == now);
                }
                let chosen = w.show_menu(&menu, w.pointer.get()).and_then(|i| modes.get(i as usize - 1));
                if let (Some(mode), Some(device)) = (chosen, self.current())
                    && !self.is_filming()
                {
                    remember(|all| {
                        if !all["modes"].is_object() {
                            all["modes"] = json!({});
                        }
                        all["modes"][&device.link] = json!(mode.text());
                    });
                    self.open(&device);
                }
            }
            Action::Timer => Self::next_choice("camera.timer", &["0", "2", "5", "10"], &options.timer),
            Action::Grid => Self::next_choice("camera.grid", &["none", "thirds", "golden", "cross", "square"], &options.grid),
            Action::Mirror => config::set("camera.mirror", (!options.mirror).into()),
            Action::Microphone => {
                config::set("camera.microphone", (!options.microphone).into());
                if let Some((recorder, _)) = &*self.film.borrow() {
                    recorder.sources().1.store(!options.microphone, Relaxed);
                }
            }
            Action::Panel => self.panel.set(!self.panel.get()),
            Action::Turn(dial, value, alone) => {
                if let Some(feed) = &*self.feed.borrow() {
                    feed.turn(dial, value, alone);
                    self.seen.replace(feed.seen());
                }
            }
            Action::Zoom(zoom) => self.set_zoom(w, zoom),
            Action::Usual => {
                self.set_zoom(w, 1.0);
                let dials = self.seen.borrow().dials.clone();
                if let Some(feed) = &*self.feed.borrow() {
                    dials.into_iter().for_each(|(dial, turn)| feed.turn(dial, turn.usual, turn.alone.is_some()));
                    self.seen.replace(feed.seen());
                }
            }
            Action::Settings => drop(process::open_velora_settings("camera")),
            Action::Pause => {
                if let Some((recorder, _)) = &*self.film.borrow() {
                    recorder.pause(!recorder.is_paused());
                }
            }
            Action::Last => {
                let file = self.thumb.borrow().as_ref().map(|(file, ..)| file.clone());
                match file {
                    Some(file) if file.exists() => match Pidl::parse(&file.to_string_lossy()) {
                        Ok(pidl) => shell::menu::open(w.hwnd, &[pidl]),
                        Err(e) => log!("open: {e}"),
                    },
                    _ => {
                        process::open_folder(&picture::folder(&options).to_string_lossy());
                    }
                }
            }
            Action::Retry => {
                self.look_for_devices();
                self.open_usual();
            }
            Action::Privacy => drop(process::open(None, "ms-settings:privacy-webcam", "")),
            Action::OpenCode => {
                let link = self.code.borrow().as_ref().filter(|c| c.meaning == Meaning::Link).map(|c| c.text.trim().to_owned());
                if let Some(link) = link {
                    process::open(None, &link, "");
                }
            }
            Action::CopyCode => {
                let text = self.code.borrow().as_ref().map(|c| match &c.meaning {
                    Meaning::Network(_, password) if !password.is_empty() => password.clone(),
                    _ => c.text.clone(),
                });
                if let Some(text) = text {
                    match clipboard::set_text(w.hwnd, &text) {
                        Ok(()) => self.say(tr("Copied", "Copiado")),
                        Err(e) => log!("copy: {e}"),
                    }
                }
            }
            Action::CloseCode => {
                if let Some(code) = self.code.borrow_mut().as_mut() {
                    code.closed = true;
                }
            }
        }
        w.invalidate();
    }

    // What is seen.

    /// A symbol of the column at the left.
    fn icon(&self, ui: &Ui, glyph: char, label: &str, at: RectF, lit: bool) -> bool {
        let touch = ui.touch(id(("icon", label)), at);
        if lit {
            ui.fill(at, ui.t.shape.radius, ui.t.colors.accent.faded(0.18));
        }
        if touch.hover {
            ui.fill(at, ui.t.shape.radius, ui.t.window.item_hover);
            if ui.canvas.is_some() {
                self.tips.note(self.hwnd, TIMER_TIP, label, at);
            }
        }
        ui.glyph(glyph, at, if lit { ui.t.colors.accent } else { ui.t.colors.text });
        touch.clicked
    }

    fn tools(&self, ui: &Ui, column: RectF) {
        let s = ui.s;
        let options = self.options.borrow().clone();
        let seen = self.seen.borrow();
        let works = seen.picture.is_some();
        let film = self.is_filming();
        let x = column.left + (width(&column) - SMALL * s) / 2.0;
        let mut y = column.top;
        let mut place = || {
            let r = rect(x, y, SMALL * s, SMALL * s);
            y += (SMALL + 6.0) * s;
            r
        };
        if works {
            let r = place();
            if self.icon(ui, '\u{E9E9}', tr("Zoom and adjustments", "Zoom y ajustes"), r, self.panel.get()) {
                self.want(Action::Panel);
            }
            if self.task.get() == Task::Photo {
                let r = place();
                let timed = options.timer != "0";
                let label = if timed { format!("{} {} s", tr("Timer:", "Temporizador:"), options.timer) } else { tr("Timer: off", "Temporizador: no").into() };
                if self.icon(ui, '\u{E916}', &label, r, timed) {
                    self.want(Action::Timer);
                }
                if timed {
                    let badge = rect(r.right - 16.0 * s, r.bottom - 16.0 * s, 16.0 * s, 16.0 * s);
                    ui.fill(badge, 8.0, ui.t.colors.accent);
                    ui.text(&options.timer, &ui.fonts.small, inset(badge, -4.0 * s, -s), on(ui.t.colors.accent), Align::Center);
                }
            }
            if self.task.get() == Task::Video {
                let r = place();
                let label = if options.microphone { tr("Microphone: on", "Micrófono: sí") } else { tr("Microphone: off", "Micrófono: no") };
                if self.icon(ui, if options.microphone { '\u{E720}' } else { '\u{EC54}' }, label, r, false) {
                    self.want(Action::Microphone);
                }
            }
            let r = place();
            let grid = match options.grid.as_str() {
                "thirds" => tr("Lines: thirds", "Líneas: tercios"),
                "golden" => tr("Lines: golden ratio", "Líneas: proporción áurea"),
                "cross" => tr("Lines: cross", "Líneas: cruz"),
                "square" => tr("Lines: square", "Líneas: cuadrado"),
                _ => tr("Lines: none", "Líneas: ninguna"),
            };
            if self.icon(ui, '\u{E80A}', grid, r, options.grid != "none") {
                self.want(Action::Grid);
            }
            let r = place();
            if self.icon(ui, '\u{E8AB}', if options.mirror { tr("As in a mirror", "Como en un espejo") } else { tr("As others see you", "Como te ven los demás") }, r, options.mirror) {
                self.want(Action::Mirror);
            }
            if seen.modes.len() > 1 && !film {
                let r = place();
                if self.icon(ui, '\u{E9A6}', &seen.mode.map_or(tr("Quality", "Calidad").to_owned(), |m| format!("{} {} · {} fps", tr("Quality:", "Calidad:"), m.name(), m.fps)), r, false) {
                    self.want(Action::Quality);
                }
            }
        }
        let r = rect(x, column.bottom - SMALL * s, SMALL * s, SMALL * s);
        if self.icon(ui, '\u{E713}', tr("Settings", "Configuración"), r, false) {
            self.want(Action::Settings);
        }
    }

    fn shutter(&self, ui: &Ui, column: RectF) {
        let s = ui.s;
        let colors = &ui.t.colors;
        let middle = (column.left + column.right) / 2.0;
        let works = self.seen.borrow().picture.is_some();
        let (film, busy) = (self.is_filming(), self.busy.get());
        let gap = 14.0 * s;
        let size = |t: Task| if t == self.task.get() { SHUTTER * s } else { OTHER * s };
        let total: f32 = Task::ALL.into_iter().map(size).sum::<f32>() + gap * 2.0;
        let mut y = (column.top + column.bottom - total) / 2.0;
        let fonts = self.fonts.borrow();
        for task in Task::ALL {
            let side = size(task);
            let r = rect(middle - side / 2.0, y, side, side);
            y += side + gap;
            let round = side / 2.0 / s;
            if task != self.task.get() {
                if film || busy {
                    continue;
                }
                let touch = ui.touch(id(("task", task)), r);
                ui.fill(r, round, ui.t.window.control);
                if touch.hover {
                    ui.fill(r, round, ui.t.window.item_hover);
                    if ui.canvas.is_some() {
                        self.tips.note(self.hwnd, TIMER_TIP, task.title(), r);
                    }
                }
                ui.stroke(r, round, colors.stroke);
                ui.glyph(task.glyph(), r, colors.text);
                if touch.clicked {
                    self.want(Action::Task(task));
                }
                continue;
            }
            let touch = ui.touch(id("shutter"), r);
            let paper = colors.text.alpha(1.0);
            let color = if !works || busy { paper.faded(0.35) } else if touch.held { paper.faded(0.75) } else if touch.hover { paper.faded(0.9) } else { paper };
            // A ring, and the button inside it.
            if let Some(c) = ui.canvas {
                c.stroke_round(inset(r, s, s), side / 2.0, 2.0 * s, color);
            }
            let inner = inset(r, 6.0 * s, 6.0 * s);
            ui.fill(inner, round, color);
            if film {
                let stop = rect(middle - 10.0 * s, (r.top + r.bottom) / 2.0 - 10.0 * s, 20.0 * s, 20.0 * s);
                ui.fill(stop, 4.0, RED);
            } else if task == Task::Video {
                let dot = rect(middle - 9.0 * s, (r.top + r.bottom) / 2.0 - 9.0 * s, 18.0 * s, 18.0 * s);
                ui.fill(dot, 9.0, if works { RED } else { RED.faded(0.4) });
            } else if let Some(fonts) = &*fonts {
                ui.text(&task.glyph().to_string(), &fonts.shutter, inner, on(paper), Align::Center);
            }
            if touch.hover && ui.canvas.is_some() && !film {
                self.tips.note(self.hwnd, TIMER_TIP, task.title(), r);
            }
            if touch.clicked && works && !busy {
                self.want(Action::Shoot);
            }
        }
        if film {
            let paused = self.film.borrow().as_ref().is_some_and(|(r, _)| r.is_paused());
            let r = rect(middle - OTHER * s / 2.0, y - OTHER * s - gap, OTHER * s, OTHER * s);
            let touch = ui.touch(id("pause"), r);
            ui.fill(r, OTHER / 2.0, if touch.hover { ui.t.window.item_hover } else { ui.t.window.control });
            ui.stroke(r, OTHER / 2.0, colors.stroke);
            ui.glyph(if paused { '\u{E768}' } else { '\u{E769}' }, r, colors.text);
            if touch.clicked {
                self.want(Action::Pause);
            }
        }

        // The other cameras, above.
        let several = self.devices.borrow().as_ref().map_or(0, Vec::len);
        if several > 1 && !film {
            let r = rect(middle - SMALL * s / 2.0, column.top, SMALL * s, SMALL * s);
            if self.icon(ui, '\u{E89E}', tr("Change camera", "Cambiar de cámara"), r, false) {
                self.want(if several == 2 { Action::Switch } else { Action::Cameras });
            }
        }
        // The last picture, below.
        let r = rect(middle - THUMB * s / 2.0, column.bottom - THUMB * s, THUMB * s, THUMB * s);
        let touch = ui.touch(id("last"), r);
        if let Some((_, pixels, bitmap)) = &mut *self.thumb.borrow_mut() {
            if let Some(c) = ui.canvas {
                if bitmap.is_none() {
                    *bitmap = ui.gfx.bitmap(pixels).ok();
                }
                if let Some(bitmap) = bitmap {
                    let (w, h) = gfx::bitmap_size(bitmap);
                    let side = w.min(h);
                    c.image_part(bitmap, rect((w - side) / 2.0, (h - side) / 2.0, side, side), r, 8.0 * s, false);
                }
            }
            ui.stroke(r, 8.0, if touch.hover { colors.accent } else { colors.stroke });
        } else {
            ui.fill(r, 8.0, ui.t.window.control);
            ui.stroke(r, 8.0, colors.stroke);
            ui.glyph('\u{EB9F}', r, colors.text_disabled);
        }
        if touch.hover && ui.canvas.is_some() {
            self.tips.note(self.hwnd, TIMER_TIP, tr("The last one", "La última"), r);
        }
        if touch.clicked {
            self.want(Action::Last);
        }
    }

    /// What the camera sees. Returns where it is.
    fn view(&self, ui: &Ui, area: RectF) -> Option<RectF> {
        let c = ui.canvas?;
        let seen = self.seen.borrow();
        let mut drawn = self.drawn.borrow_mut();
        if let Some(picture) = &seen.picture
            && drawn.as_ref().is_none_or(|d| d.number != seen.number)
        {
            match ui.gfx.bitmap(picture) {
                Ok(bitmap) => *drawn = Some(Drawn { number: seen.number, bitmap, size: (picture.width as f32, picture.height as f32) }),
                Err(e) => log!("camera: {e}"),
            }
        }
        let Drawn { bitmap, size, .. } = drawn.as_ref()?;
        let place = fit(&area, *size);
        let zoom = self.zoom.get();
        let (w, h) = (size.0 / zoom, size.1 / zoom);
        let part = rect((size.0 - w) / 2.0, (size.1 - h) / 2.0, w, h);
        c.image_part(bitmap, part, place, 8.0 * ui.s, self.options.borrow().mirror);
        Some(place)
    }

    fn lines(&self, ui: &Ui, r: RectF) {
        let Some(c) = ui.canvas else { return };
        let (w, h, s) = (width(&r), height(&r), ui.s);
        let (line, shade) = (Color::rgb(255, 255, 255).alpha(0.55), Color::rgb(0, 0, 0).alpha(0.25));
        let draw = |from: (f32, f32), to: (f32, f32)| {
            c.line((from.0 + s, from.1 + s), (to.0 + s, to.1 + s), s, shade);
            c.line(from, to, s, line);
        };
        let at = |parts: &[f32]| {
            for p in parts {
                let (x, y) = ((r.left + w * p).round(), (r.top + h * p).round());
                draw((x, r.top), (x, r.bottom));
                draw((r.left, y), (r.right, y));
            }
        };
        match self.options.borrow().grid.as_str() {
            "thirds" => at(&[1.0 / 3.0, 2.0 / 3.0]),
            "golden" => at(&[0.382, 0.618]),
            "cross" => at(&[0.5]),
            "square" => {
                let side = w.min(h);
                let (x, y) = (r.left + (w - side) / 2.0, r.top + (h - side) / 2.0);
                let q = rect(x.round(), y.round(), side.round(), side.round());
                draw((q.left, q.top), (q.left, q.bottom));
                draw((q.right, q.top), (q.right, q.bottom));
                draw((q.left, q.top), (q.right, q.top));
                draw((q.left, q.bottom), (q.right, q.bottom));
            }
            _ => {}
        }
    }

    /// Four corners, where a code has to be put.
    fn target(&self, ui: &Ui, r: RectF) {
        let Some(c) = ui.canvas else { return };
        let s = ui.s;
        let side = width(&r).min(height(&r)) * 0.62;
        let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let (q, long) = (rect(x - side / 2.0, y - side / 2.0, side, side), side * 0.14);
        let color = if self.code.borrow().as_ref().is_some_and(|c| !c.closed) { ui.t.colors.accent } else { Color::rgb(255, 255, 255).alpha(0.9) };
        for (cx, cy, dx, dy) in [(q.left, q.top, 1.0, 1.0), (q.right, q.top, -1.0, 1.0), (q.left, q.bottom, 1.0, -1.0), (q.right, q.bottom, -1.0, -1.0)] {
            c.line((cx - dx * 1.5 * s, cy), (cx + dx * long, cy), 3.0 * s, color);
            c.line((cx, cy - dy * 1.5 * s), (cx, cy + dy * long), 3.0 * s, color);
        }
    }

    /// Something to read over the picture, in the middle of a height.
    fn plate(&self, ui: &Ui, text: &str, middle: f32, top: f32, dot: Option<Color>) {
        let s = ui.s;
        let room = if dot.is_some() { 18.0 * s } else { 0.0 };
        let wide = ui.measure(text, &ui.fonts.strong) + 28.0 * s + room;
        let r = rect((middle - wide / 2.0).round(), top, wide, 32.0 * s);
        ui.fill(r, 16.0, Color::rgb(0, 0, 0).alpha(0.62));
        if let Some(dot) = dot {
            ui.fill(rect(r.left + 14.0 * s, top + 11.0 * s, 10.0 * s, 10.0 * s), 5.0, dot);
        }
        ui.text(text, &ui.fonts.strong, RectF { left: r.left + 14.0 * s + room, right: r.right, ..r }, Color::rgb(255, 255, 255), Align::Left);
    }

    /// Why nothing is seen, and what can be done.
    fn trouble(&self, ui: &Ui, area: RectF) {
        let s = ui.s;
        let colors = &ui.t.colors;
        let again = (tr("Try again", "Reintentar"), Action::Retry);
        let nobody = self.devices.borrow().as_ref().map(Vec::is_empty);
        let trouble = self.seen.borrow().trouble.clone();
        let (glyph, title, detail, button) = match (nobody, trouble) {
            (None, _) => ('\u{E722}', tr("Looking for cameras…", "Buscando cámaras…"), String::new(), None),
            (Some(true), _) => ('\u{E8BA}', tr("There is no camera", "No hay ninguna cámara"), tr("Connect one and it will be here.", "Conecta una y aparecerá aquí.").into(), None),
            (_, None) => ('\u{E722}', tr("Starting the camera…", "Iniciando la cámara…"), String::new(), None),
            (_, Some(Trouble::Denied)) => (
                '\u{E72E}',
                tr("Windows does not let programs use the camera", "Windows no deja que los programas usen la cámara"),
                tr("It can be allowed in its privacy settings.", "Se puede permitir en su configuración de privacidad.").into(),
                Some((tr("Open privacy", "Abrir privacidad"), Action::Privacy)),
            ),
            (_, Some(Trouble::Busy)) => (
                '\u{E785}',
                tr("Another program is using the camera", "Otro programa está usando la cámara"),
                tr("It will start here as soon as that one lets it go.", "Empezará aquí en cuanto ese la suelte.").into(),
                Some(again),
            ),
            (_, Some(Trouble::Gone)) => ('\u{E8BA}', tr("The camera is not there any more", "La cámara ya no está"), String::new(), Some(again)),
            (_, Some(Trouble::Other(why))) => ('\u{E7BA}', tr("The camera does not start", "La cámara no arranca"), why, Some(again)),
        };
        let middle = (area.top + area.bottom) / 2.0;
        let fonts = self.fonts.borrow();
        let Some(fonts) = &*fonts else { return };
        let row = |top: f32, tall: f32| RectF { top: middle + top * s, bottom: middle + (top + tall) * s, left: area.left + 16.0 * s, right: area.right - 16.0 * s };
        ui.text(&glyph.to_string(), &fonts.shutter, row(-96.0, 40.0), colors.text_secondary, Align::Center);
        ui.text(title, &fonts.title, row(-44.0, 32.0), colors.text, Align::Center);
        ui.text(&detail, &ui.fonts.text, row(-10.0, 44.0), colors.text_secondary, Align::Center);
        if let Some((label, action)) = button {
            let wide = ui.button_width(label);
            let r = rect((area.left + area.right - wide) / 2.0, middle + 40.0 * s, wide, 34.0 * s);
            if ui.button(id("trouble"), label, r, true) {
                self.want(action);
            }
        }
    }

    /// Zoom, and what the camera itself lets change.
    fn adjustments(&self, ui: &Ui, place: RectF) {
        let s = ui.s;
        let colors = &ui.t.colors;
        let dials = self.seen.borrow().dials.clone();
        const ROW: f32 = 46.0;
        let tall = (ROW * (dials.len() + 1) as f32 + 52.0) * s;
        let r = rect(place.left, place.top, 300.0 * s, tall.min(height(&place)));
        // What is under it does not hear the mouse either.
        ui.touch(id("adjustments"), r);
        ui.fill(r, 8.0, ui.t.window.solid());
        ui.stroke(r, 8.0, colors.stroke);
        let row = |i: usize| rect(r.left + 14.0 * s, r.top + (8.0 + ROW * i as f32) * s, width(&r) - 28.0 * s, ROW * s);
        let at = row(0);
        let label = |at: &RectF, name: &str, value: &str| {
            let line = RectF { bottom: at.top + 22.0 * s, ..*at };
            ui.text(name, &ui.fonts.small, line, colors.text, Align::Left);
            ui.text(value, &ui.fonts.small, line, colors.text_secondary, Align::Right);
        };
        label(&at, "Zoom", &format!("{:.1}×", self.goal.get()));
        if let Some(to) = ui.slider(id("zoom"), (self.goal.get() - 1.0) / (CLOSEST - 1.0), RectF { top: at.top + 20.0 * s, bottom: at.bottom, left: at.left - 8.0 * s, right: at.right + 8.0 * s }) {
            self.want(Action::Zoom(1.0 + to * (CLOSEST - 1.0)));
        }
        for (i, (dial, turn)) in dials.iter().enumerate() {
            let at = row(i + 1);
            let alone = turn.alone == Some(true);
            label(&at, dial.name(), if alone { tr("Automatic", "Automático") } else { "" });
            let mut slider = RectF { top: at.top + 20.0 * s, bottom: at.bottom, left: at.left - 8.0 * s, right: at.right + 8.0 * s };
            if turn.alone.is_some() {
                slider.right -= 44.0 * s;
                if let Some(now) = ui.switch(id(("alone", *dial)), alone, at.right, (slider.top + slider.bottom) / 2.0) {
                    self.want(Action::Turn(*dial, turn.now, now));
                }
            }
            let span = (turn.most - turn.least) as f32;
            if let Some(to) = ui.slider(id(("dial", *dial)), (turn.now - turn.least) as f32 / span, slider) {
                let steps = (to * span / turn.step as f32).round() as i32;
                self.want(Action::Turn(*dial, (turn.least + steps * turn.step).clamp(turn.least, turn.most), false));
            }
        }
        let label = tr("As it was", "Como estaba");
        let wide = ui.button_width(label);
        if ui.button(id("usual"), label, rect(r.right - 14.0 * s - wide, r.bottom - 42.0 * s, wide, 32.0 * s), false) {
            self.want(Action::Usual);
        }
    }

    /// What a code says, below the picture.
    fn card(&self, ui: &Ui, place: RectF) {
        let code = self.code.borrow();
        let Some(code) = code.as_ref().filter(|c| !c.closed) else { return };
        let s = ui.s;
        let colors = &ui.t.colors;
        let wide = (width(&place) - 24.0 * s).min(560.0 * s);
        let r = rect((place.left + place.right - wide) / 2.0, place.bottom - 76.0 * s, wide, 64.0 * s);
        ui.touch(id("card"), r);
        ui.fill(r, 8.0, ui.t.window.solid());
        ui.stroke(r, 8.0, colors.stroke);
        let row = inset(r, 14.0 * s, 0.0);
        let button = |right: f32, label: &str, main: bool, name: &str| {
            let wide = ui.button_width(label);
            let at = rect(right - wide, (r.top + r.bottom) / 2.0 - 16.0 * s, wide, 32.0 * s);
            (at.left - 8.0 * s, ui.button(id(name), label, at, main))
        };
        let close = rect(row.right - 26.0 * s, (r.top + r.bottom) / 2.0 - 15.0 * s, 30.0 * s, 30.0 * s);
        if ui.icon_button(id("close code"), '\u{E711}', close) {
            self.want(Action::CloseCode);
        }
        let mut right = close.left - 8.0 * s;
        if code.meaning == Meaning::Link {
            let (left, clicked) = button(right, tr("Open", "Abrir"), true, "open code");
            right = left;
            if clicked {
                self.want(Action::OpenCode);
            }
        }
        let label = if matches!(&code.meaning, Meaning::Network(_, p) if !p.is_empty()) { tr("Copy password", "Copiar contraseña") } else { tr("Copy", "Copiar") };
        let (left, clicked) = button(right, label, code.meaning != Meaning::Link, "copy code");
        if clicked {
            self.want(Action::CopyCode);
        }
        let text = RectF { right: left - 4.0 * s, ..row };
        ui.text(&codes::title(&code.meaning), &ui.fonts.small, RectF { top: r.top + 9.0 * s, bottom: r.top + 28.0 * s, ..text }, colors.text_secondary, Align::Left);
        let shown = match &code.meaning {
            Meaning::Network(_, password) if password.is_empty() => tr("Without a password", "Sin contraseña").to_owned(),
            Meaning::Network(..) => tr("With a password", "Con contraseña").to_owned(),
            _ => code.text.replace(['\r', '\n'], " "),
        };
        ui.text(&shown, &ui.fonts.text, RectF { top: r.top + 29.0 * s, bottom: r.top + 53.0 * s, ..text }, colors.text, Align::Left);
    }
}

/// A small version of a picture or a video.
fn thumb(file: &std::path::Path) -> Option<Pixels> {
    let read = || -> Result<Pixels> {
        let item: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(&HSTRING::from(file), None)? };
        gfx::shell_image(&gfx::wic_factory()?, &item, 256, false)
    };
    read().inspect_err(|e| log!("{}: {e}", file.display())).ok()
}

impl App for Camera {
    fn dress(&self, _: &Window, view: &View) -> Result<()> {
        let (gfx, s) = (&view.gfx, view.scale);
        let (text, icons) = (&view.theme.fonts.text, &view.theme.fonts.icons);
        self.fonts.replace(Some(Fonts { count: gfx.font(text, 96.0 * s, gfx::SEMIBOLD)?, shutter: gfx.font(icons, 24.0 * s, gfx::REGULAR)?, title: gfx.font(text, 20.0 * s, gfx::SEMIBOLD)? }));
        // They belong to the card there was before.
        self.drawn.replace(None);
        if let Some((_, _, bitmap)) = &mut *self.thumb.borrow_mut() {
            *bitmap = None;
        }
        Ok(())
    }

    fn moving(&self, _: &Window, elapsed: f32) -> bool {
        let zoom = self.zoom.get();
        if zoom != self.goal.get() {
            self.zoom.set(self.glide.go(zoom, self.goal.get(), elapsed, 20.0, 0.003));
        }
        let flashing = self.flash.get().is_some_and(|t| t.elapsed().as_millis() < 220);
        if !flashing {
            self.flash.set(None);
        }
        zoom != self.goal.get() || flashing || self.countdown.get().is_some()
    }

    fn pass(&self, w: &Window, _: &View, ui: &mut Ui) {
        let s = ui.s;
        let (cw, ch) = w.client();
        let whole = rect(0.0, 0.0, cw, ch);
        ui.text(tr("Camera", "Cámara"), &ui.fonts.small, rect(16.0 * s, 0.0, 200.0 * s, TITLE * s), ui.t.colors.text_secondary, Align::Left);
        let (top, bottom) = (TITLE * s, ch - 14.0 * s);
        let area = RectF { left: LEFT * s, top, right: cw - RIGHT * s, bottom };
        ui.fill(area, 8.0, Color::rgb(0, 0, 0).alpha(if ui.t.dark { 0.45 } else { 0.06 }));
        self.tools(ui, RectF { left: 0.0, right: LEFT * s, top, bottom });
        self.shutter(ui, RectF { left: cw - RIGHT * s, right: cw, top, bottom });

        let seen = self.seen.borrow().picture.is_some() && self.seen.borrow().trouble.is_none();
        if !seen {
            self.trouble(ui, area);
            return self.tips.draw(ui, whole);
        }
        let place = self.view(ui, area).unwrap_or(area);
        self.lines(ui, place);
        if self.task.get() == Task::Scan {
            self.target(ui, place);
        }
        let middle = (place.left + place.right) / 2.0;
        if let Some((recorder, _)) = &*self.film.borrow() {
            let paused = recorder.is_paused();
            let text = if paused { format!("{} · {}", clock(recorder.seconds()), tr("paused", "en pausa")) } else { clock(recorder.seconds()) };
            self.plate(ui, &text, middle, place.top + 14.0 * s, Some(if paused { Color::rgb(200, 200, 200) } else { RED }));
        } else if self.busy.get() && self.task.get() == Task::Video {
            self.plate(ui, tr("One moment…", "Un momento…"), middle, place.top + 14.0 * s, None);
        } else if self.task.get() == Task::Scan && self.code.borrow().as_ref().is_none_or(|c| c.closed) {
            self.plate(ui, tr("Put the code in the middle", "Pon el código en el centro"), middle, place.top + 14.0 * s, None);
        }
        if let Some(left) = self.countdown.get().map(|at| at.saturating_duration_since(Instant::now()).as_secs_f32().ceil())
            && let (Some(fonts), true) = (&*self.fonts.borrow(), left > 0.0)
        {
            let side = 150.0 * s;
            let r = rect(middle - side / 2.0, (place.top + place.bottom - side) / 2.0, side, side);
            ui.fill(r, 75.0, Color::rgb(0, 0, 0).alpha(0.5));
            ui.text(&format!("{left:.0}"), &fonts.count, r, Color::rgb(255, 255, 255), Align::Center);
        }
        if let Some(since) = self.flash.get() {
            let much = 1.0 - since.elapsed().as_secs_f32() / 0.22;
            ui.fill(place, 8.0, Color::rgb(255, 255, 255).alpha(0.75 * much.clamp(0.0, 1.0)));
        }
        self.card(ui, place);
        if self.panel.get() {
            self.adjustments(ui, inset(place, 10.0 * s, 10.0 * s));
        }
        let mut say = self.say.borrow_mut();
        if let Some((text, since)) = &*say {
            if since.elapsed().as_secs() < 4 {
                self.plate(ui, text, middle, place.bottom - 120.0 * s, None);
            } else {
                *say = None;
            }
        }
        self.tips.draw(ui, whole);
    }

    fn act(&self, w: &Rc<Window>) {
        for action in self.actions.take() {
            self.run(w, action);
        }
    }

    fn key(&self, w: &Rc<Window>, key: VIRTUAL_KEY) -> bool {
        let step = |by: isize| {
            let at = Task::ALL.iter().position(|t| *t == self.task.get()).unwrap_or(0) as isize;
            Task::ALL.get((at + by).max(0) as usize).copied()
        };
        let action = match key {
            VK_SPACE | VK_RETURN => Action::Shoot,
            VK_UP => return step(-1).map(|t| self.run(w, Action::Task(t))).is_some(),
            VK_DOWN => return step(1).map(|t| self.run(w, Action::Task(t))).is_some(),
            VK_OEM_PLUS | VK_ADD => Action::Zoom(self.goal.get() * 1.2),
            VK_OEM_MINUS | VK_SUBTRACT => Action::Zoom(self.goal.get() / 1.2),
            VK_ESCAPE if self.countdown.take().is_some() => return true,
            VK_ESCAPE if self.panel.replace(false) => return true,
            VK_P if self.is_filming() => Action::Pause,
            _ => return false,
        };
        self.run(w, action);
        true
    }

    fn wheel(&self, w: &Rc<Window>, turns: f32, aside: bool) {
        if !aside && self.seen.borrow().picture.is_some() {
            self.set_zoom(w, self.goal.get() * 1.12f32.powf(turns));
        }
    }

    fn timer(&self, w: &Rc<Window>, id: usize) {
        w.stop_timer(id);
        match id {
            TIMER_DEVICES => self.look_for_devices(),
            TIMER_RETRY if self.seen.borrow().trouble.is_some() && !unsafe { IsIconic(self.hwnd) }.as_bool() => self.look_for_devices(),
            _ => {}
        }
        w.invalidate();
    }

    fn message(&self, w: &Rc<Window>, msg: u32, _: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            MSG_FRAME => self.on_frame(w),
            MSG_NEWS => {
                match *unsafe { Box::from_raw(lp.0 as *mut News) } {
                    News::Devices(found) => self.on_devices(found),
                    News::Saved(result) => self.on_saved(result),
                    News::Thumb(file, pixels) => drop(self.thumb.replace(Some((file, pixels, None)))),
                    News::Code(text) => self.on_code(text),
                    News::Ready(engine) => self.film(engine),
                    News::Cut => self.stop_filming(),
                }
                w.invalidate();
            }
            WM_DEVICECHANGE => {
                // Several come together, and the camera needs a moment.
                w.set_timer(TIMER_DEVICES, 700);
                return Some(LRESULT(1));
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn resized(&self, _: &Rc<Window>) {
        // Back from being minimized.
        if self.feed.borrow().is_none() && self.devices.borrow().is_some() {
            self.open_usual();
        }
    }

    fn configured(&self, _: &Window) {
        let new = Config::load().camera;
        let old = self.options.replace(new.clone());
        if new.folder != old.folder {
            self.look_for_last();
        }
    }

    fn may_close(&self, _: &Rc<Window>) -> bool {
        // What was being recorded is not lost.
        if let Some((recorder, file)) = self.film.take()
            && let Err(e) = recorder.finish()
        {
            log!("{}: {e}", file.display());
        }
        self.rest();
        true
    }

    fn is_caption(&self, _: &Window, _: (f32, f32)) -> bool {
        true
    }
}

pub fn run() {
    window::run(KIND, |w| Rc::new(Camera::new(w)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_seen_whole_and_in_the_middle() {
        let r = fit(&rect(10.0, 20.0, 800.0, 600.0), (1920.0, 1080.0));
        assert_eq!((r.left, r.right, width(&r), height(&r)), (10.0, 810.0, 800.0, 450.0));
        assert_eq!((r.top + r.bottom) / 2.0, 320.0);
        let r = fit(&rect(0.0, 0.0, 800.0, 300.0), (640.0, 480.0));
        assert_eq!((width(&r), height(&r), r.left), (400.0, 300.0, 200.0));
        assert!(gfx::contains(&r, 400.0, 150.0));
    }

    #[test]
    fn time_is_read_as_a_clock() {
        assert_eq!((clock(5.9), clock(125.0), clock(3725.0)), ("0:05".into(), "2:05".into(), "1:02:05".into()));
    }
}
