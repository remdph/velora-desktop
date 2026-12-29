//! Recording: takes frames at an even pace, wherever they come from, joins the sound, and hands both to ffmpeg.

pub mod encoder;
mod sound;
mod time;

use crate::config::RecordOptions;
use crate::log;
use crate::win::{height, width};
use encoder::Engine;
use std::fs::File;
use std::io::Write;
use std::os::windows::io::FromRawHandle;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use time::{SECOND, Timeline};
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE, RECT};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_OUTBOUND};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Pipes::*;
use windows::core::HSTRING;

/// How the pixels of a frame are laid out, in the words of ffmpeg.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    /// Light for every pixel, and colour for every four.
    Nv12,
    Bgra,
}

impl Layout {
    pub fn name(self) -> &'static str {
        match self {
            Self::Nv12 => "nv12",
            Self::Bgra => "bgra",
        }
    }

    pub fn bytes(self, (w, h): (u32, u32)) -> usize {
        let pixels = w as usize * h as usize;
        if self == Self::Nv12 { pixels * 3 / 2 } else { pixels * 4 }
    }
}

/// The part of the screen that is recorded, without the odd line that videos cannot have.
pub fn even(area: &RECT) -> RECT {
    RECT { right: area.left + (width(area) & !1).max(2), bottom: area.top + (height(area) & !1).max(2), ..*area }
}

/// The size of the video: that of the area, or less when its short side goes over `limit` lines.
pub fn reduced((w, h): (u32, u32), limit: Option<u32>) -> (u32, u32) {
    let short = w.min(h);
    match limit.filter(|l| *l < short) {
        None => (w, h),
        Some(limit) => {
            let part = |v: u32| (((v as f64 * limit as f64 / short as f64) / 2.0).round() as u32 * 2).max(2);
            (part(w), part(h))
        }
    }
}

/// Where the frames come from.
pub trait Frames {
    fn layout(&self) -> Layout;
    /// Writes the next frame, or returns false when it is the same as the last one. `elapsed` is in seconds.
    fn next(&mut self, frame: &mut Vec<u8>, elapsed: f32) -> Result<bool, String>;
}

/// What is shared by those who work on a recording.
#[derive(Default)]
pub struct Shared {
    time: Timeline,
    paused: AtomicBool,
    pub sound: AtomicBool,
    pub microphone: AtomicBool,
    stop: AtomicBool,
    /// How long it is, once it is known.
    end: OnceLock<i64>,
    trouble: Mutex<Option<String>>,
    /// Frames, and how many of them repeat the last one because there was no time to look.
    count: Mutex<(u64, u64)>,
}

impl Shared {
    fn fail(&self, why: String) {
        log!("recording: {why}");
        self.trouble.lock().unwrap().get_or_insert(why);
        self.stop.store(true, Relaxed);
    }
}

/// What is going to be recorded, and how.
#[derive(Clone, Debug)]
pub struct Plan {
    /// On the screen, or that of the picture of a camera.
    pub area: RECT,
    pub file: PathBuf,
    pub options: RecordOptions,
    pub engine: Engine,
}

impl Plan {
    pub fn fps(&self) -> u32 {
        self.options.fps.parse().unwrap_or(30).clamp(1, 120)
    }

    pub fn size(&self) -> (u32, u32) {
        let area = even(&self.area);
        reduced((width(&area) as u32, height(&area) as u32), self.options.size.parse().ok())
    }

    /// Whether it is compressed while it is recorded.
    pub fn is_live(&self) -> bool {
        encoder::keeps_up(encoder::codec(&self.options), self.engine, self.size(), self.fps())
    }

    /// How it ends up.
    pub fn how(&self, live: bool) -> Vec<String> {
        encoder::compress(encoder::codec(&self.options), self.engine, encoder::loss(&self.options), self.size(), self.fps(), live)
    }

    /// Where the frames go first, when they are compressed at the end.
    pub fn draft(&self) -> PathBuf {
        self.file.with_extension("recording.mp4")
    }
}

/// What does the compression on this computer. It takes a moment the first time.
pub fn engine(options: &RecordOptions) -> Engine {
    static FOUND: Mutex<Vec<(encoder::Codec, Engine)>> = Mutex::new(Vec::new());
    if options.encoder == "cpu" {
        return Engine::Processor;
    }
    let codec = encoder::codec(options);
    let mut found = FOUND.lock().unwrap();
    if let Some((_, engine)) = found.iter().find(|(c, _)| *c == codec) {
        return *engine;
    }
    let engine = encoder::CARDS.into_iter().find(|e| encoder::works(*e, codec)).unwrap_or(Engine::Processor);
    log!("{codec:?} with {engine:?}");
    found.push((codec, engine));
    engine
}

/// A recording under way.
pub struct Recorder {
    shared: Arc<Shared>,
    work: Option<JoinHandle<()>>,
    pub plan: Plan,
    /// Whether it has a track of sound, whose sources can be turned on and off.
    pub has_sound: bool,
}

impl Recorder {
    /// `open` is called in the thread that reads the frames.
    pub fn start(plan: Plan, open: impl FnOnce(&Plan) -> Result<Box<dyn Frames>, String> + Send + 'static, done: impl FnOnce() + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        shared.sound.store(plan.options.sound, Relaxed);
        shared.microphone.store(plan.options.microphone, Relaxed);
        let has_sound = plan.options.sound || plan.options.microphone;
        let (mine, copy) = (shared.clone(), plan.clone());
        let work = std::thread::spawn(move || {
            if let Err(e) = run(&mine, &copy, open, has_sound) {
                mine.fail(e);
            }
            done();
        });
        Self { shared, work: Some(work), plan, has_sound }
    }

    pub fn seconds(&self) -> f64 {
        self.shared.time.recorded() as f64 / SECOND as f64
    }

    pub fn is_paused(&self) -> bool {
        self.shared.paused.load(Relaxed)
    }

    pub fn pause(&self, pause: bool) {
        self.shared.paused.store(pause, Relaxed);
        self.shared.time.pause(pause);
    }

    pub fn sources(&self) -> (&AtomicBool, &AtomicBool) {
        (&self.shared.sound, &self.shared.microphone)
    }

    pub fn stop(&self) {
        self.shared.stop.store(true, Relaxed);
    }

    /// Waits for the file to be complete. Returns how long it is, in seconds.
    pub fn finish(mut self) -> Result<f64, String> {
        self.stop();
        if let Some(work) = self.work.take() {
            let _ = work.join();
        }
        let (frames, late) = *self.shared.count.lock().unwrap();
        log!("recording: {frames} frames, {late} late");
        match self.shared.trouble.lock().unwrap().take() {
            Some(why) => Err(why),
            None => Ok(self.shared.end.get().copied().unwrap_or(0) as f64 / SECOND as f64),
        }
    }
}

/// A frame, or the last one again, and for how many it counts.
enum Order {
    Frame(Vec<u8>, u32),
    Same(u32),
}

/// Writes frames as ffmpeg takes them, and gives back the memory they were in.
fn write(mut to: impl Write, orders: Receiver<Order>, free: std::sync::mpsc::Sender<Vec<u8>>, shared: &Shared) {
    let mut last = Vec::new();
    for order in orders {
        let times = match order {
            Order::Frame(frame, times) => {
                let _ = free.send(std::mem::replace(&mut last, frame));
                times
            }
            Order::Same(times) => times,
        };
        for _ in 0..times {
            if let Err(e) = to.write_all(&last) {
                return shared.fail(format!("ffmpeg: {e}"));
            }
        }
    }
}

/// A pipe ffmpeg opens by its name. Nobody else can: it takes a single reader, from this computer.
fn pipe(name: &str) -> Result<File, String> {
    unsafe {
        let mode = PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        let handle = CreateNamedPipeW(&HSTRING::from(name), PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, mode, 1, 1 << 18, 0, 0, None);
        if handle == INVALID_HANDLE_VALUE {
            return Err(windows::core::Error::from_thread().message());
        }
        Ok(File::from_raw_handle(handle.0))
    }
}

fn wait_for_reader(pipe: File) -> std::io::Result<File> {
    use std::os::windows::io::AsRawHandle;
    let connected = unsafe { ConnectNamedPipe(windows::Win32::Foundation::HANDLE(pipe.as_raw_handle()), None) };
    match connected {
        // It was faster.
        Err(e) if e.code() != ERROR_PIPE_CONNECTED.to_hresult() => Err(std::io::Error::other(e)),
        _ => Ok(pipe),
    }
}

/// Sleeps as finely as frames need.
struct Fine;

impl Fine {
    fn new() -> Self {
        unsafe { timeBeginPeriod(1) };
        Self
    }
}

impl Drop for Fine {
    fn drop(&mut self) {
        unsafe { timeEndPeriod(1) };
    }
}

fn run(shared: &Arc<Shared>, plan: &Plan, open: impl FnOnce(&Plan) -> Result<Box<dyn Frames>, String>, has_sound: bool) -> Result<(), String> {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let (fps, size, live) = (plan.fps(), plan.size(), plan.is_live());
    let mut image = open(plan)?;
    let layout = image.layout();
    // Read before anything else starts: it is the slowest one, and time runs from here.
    let mut frame = Vec::new();
    image.next(&mut frame, 0.0)?;

    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let name = format!(r"\\.\pipe\velora-record-{}-{}", std::process::id(), COUNT.fetch_add(1, Relaxed));
    let sound_pipe = has_sound.then(|| pipe(&name)).transpose()?;
    let to = if live { plan.file.clone() } else { plan.draft() };
    let mut child = encoder::ffmpeg()?
        .args(encoder::input(layout, size, fps, has_sound.then_some(name.as_str())))
        .args(if live { plan.how(true) } else { encoder::draft(fps) })
        .args(encoder::output(&to))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ffmpeg: {e}"))?;
    let said = encoder::listen(&mut child);
    let stdin = child.stdin.take().ok_or("ffmpeg does not listen")?;

    let (send, orders) = sync_channel::<Order>(4);
    let (free, spare) = std::sync::mpsc::channel();
    let writer = std::thread::spawn({
        let shared = shared.clone();
        move || write(stdin, orders, free, &shared)
    });
    shared.time.start();
    let speaker = sound_pipe.map(|pipe| {
        let shared = shared.clone();
        std::thread::spawn(move || sound::run(&shared, || wait_for_reader(pipe)))
    });

    let _fine = Fine::new();
    let step = SECOND / fps as i64;
    let mut count = 1u64;
    let mut late = 0u64;
    // Those that had no room, and have to be made up for.
    let mut owed = 0u32;
    let _ = send.send(Order::Frame(frame, 1));
    let mut before = Instant::now();
    while !shared.stop.load(Relaxed) {
        let wait = count as i64 * step - shared.time.recorded();
        if wait > 0 {
            // Paused, time does not come: it is looked at from time to time.
            std::thread::sleep(Duration::from_nanos((wait as u64 * 100).min(20_000_000)));
            continue;
        }
        // Several may have gone by while the computer was busy.
        let due = (shared.time.recorded() / step + 1 - count as i64).max(1) as u32;
        count += due as u64;
        late += (due - 1) as u64;
        let mut frame = spare.try_recv().unwrap_or_default();
        let elapsed = before.elapsed().as_secs_f32();
        before = Instant::now();
        let order = match image.next(&mut frame, elapsed) {
            Ok(true) => Order::Frame(frame, due + owed),
            Ok(false) => Order::Same(due + owed),
            Err(e) => {
                shared.fail(e);
                break;
            }
        };
        match send.try_send(order) {
            Ok(()) => owed = 0,
            // ffmpeg is behind. The next one will count for these too.
            Err(TrySendError::Full(_)) => {
                owed += due;
                late += due as u64;
            }
            Err(TrySendError::Disconnected(_)) => break,
        }
    }
    if owed > 0 {
        let _ = send.send(Order::Same(owed));
    }
    *shared.count.lock().unwrap() = (count, late);
    let _ = shared.end.set(count as i64 * step);
    drop(send);
    let _ = writer.join();
    let status = child.wait().map_err(|e| e.to_string())?;
    if let Some(speaker) = speaker {
        // If ffmpeg never came for the sound, somebody has to, or it would wait for ever.
        let _ = File::open(&name);
        let _ = speaker.join();
    }
    let said = said.lock().unwrap().trim().to_owned();
    if !said.is_empty() {
        log!("ffmpeg: {said}");
    }
    if !status.success() {
        let line = said.lines().last().unwrap_or("ffmpeg").to_owned();
        shared.trouble.lock().unwrap().take();
        return Err(line);
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
