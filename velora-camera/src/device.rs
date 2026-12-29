//! The cameras: which ones there are, and what the one in use sees.
//!
//! Media Foundation is asked from a thread of its own, because reading waits for each frame. The window only hears that
//! there is a new one.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use velora_core::gfx::Pixels;
use velora_core::i18n::tr;
use velora_core::log;
use velora_core::win::take_pwstr;
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::DirectShow::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{Error, GUID, HSTRING, Interface, PWSTR, Result};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    /// What tells it from any other, also after it is plugged in again.
    pub link: String,
}

/// A way of filming that a camera offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Mode {
    /// As it is written down.
    pub fn text(&self) -> String {
        format!("{}x{}@{}", self.width, self.height, self.fps)
    }

    pub fn read(text: &str) -> Option<Self> {
        let (size, fps) = text.split_once('@')?;
        let (width, height) = size.split_once('x')?;
        Some(Self { width: width.parse().ok()?, height: height.parse().ok()?, fps: fps.parse().ok()? })
    }

    /// As people call it: `1080p 16:9`.
    pub fn name(&self) -> String {
        let shape = [(16, 9), (4, 3), (3, 2), (1, 1), (16, 10), (21, 9), (9, 16), (3, 4)];
        let ratio = self.width as f32 / self.height.max(1) as f32;
        let shape = shape.into_iter().find(|(a, b)| (ratio - *a as f32 / *b as f32).abs() < 0.02);
        format!("{}p{}", self.height, shape.map_or(String::new(), |(a, b)| format!(" {a}:{b}")))
    }
}

/// The one to begin with: the largest that moves well, without going over what a screen usually shows.
pub fn best(modes: &[Mode]) -> Option<Mode> {
    let pixels = |m: &Mode| m.width * m.height;
    let good = modes.iter().filter(|m| m.fps >= 24 && pixels(m) <= 1920 * 1200);
    good.max_by_key(|m| (pixels(m), m.fps.min(30), m.fps)).or(modes.iter().max_by_key(|m| (m.fps.min(24), pixels(m)))).copied()
}

/// Something of the camera that can be turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dial {
    Brightness,
    Contrast,
    Saturation,
    Warmth,
    Exposure,
    Focus,
}

impl Dial {
    pub const ALL: [Self; 6] = [Self::Brightness, Self::Contrast, Self::Saturation, Self::Warmth, Self::Exposure, Self::Focus];

    pub fn name(self) -> &'static str {
        match self {
            Self::Brightness => tr("Brightness", "Brillo"),
            Self::Contrast => tr("Contrast", "Contraste"),
            Self::Saturation => tr("Colour", "Color"),
            Self::Warmth => tr("White balance", "Balance de blancos"),
            Self::Exposure => tr("Exposure", "Exposición"),
            Self::Focus => tr("Focus", "Enfoque"),
        }
    }

    /// Its number, and whether it is of the lens and not of the picture.
    fn number(self) -> (i32, bool) {
        match self {
            Self::Brightness => (VideoProcAmp_Brightness.0, false),
            Self::Contrast => (VideoProcAmp_Contrast.0, false),
            Self::Saturation => (VideoProcAmp_Saturation.0, false),
            Self::Warmth => (VideoProcAmp_WhiteBalance.0, false),
            Self::Exposure => (CameraControl_Exposure.0, true),
            Self::Focus => (CameraControl_Focus.0, true),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub least: i32,
    pub most: i32,
    pub step: i32,
    pub usual: i32,
    pub now: i32,
    /// Whether the camera looks after it. `None` when it cannot.
    pub alone: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// Windows keeps the cameras from programs.
    Denied,
    /// Another program has it.
    Busy,
    /// It is not there any more.
    Gone,
    Other(String),
}

impl From<Error> for Trouble {
    fn from(e: Error) -> Self {
        // The driver says some of these with numbers of its own family.
        const SHARING: u32 = 0x8007_0020;
        const IN_USE: u32 = 0x8007_00AA;
        match e.code() {
            c if c == E_ACCESSDENIED => Self::Denied,
            c if c == MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED => Self::Gone,
            c if c == MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED || c == MF_E_HW_MFT_FAILED_START_STREAMING => Self::Busy,
            c if matches!(c.0 as u32, SHARING | IN_USE) => Self::Busy,
            _ => Self::Other(e.message()),
        }
    }
}

/// What is known of the camera in use.
#[derive(Clone, Default)]
pub struct Seen {
    /// Of the last frame. It is zero before the first one.
    pub number: u64,
    pub picture: Option<Arc<Pixels>>,
    pub modes: Vec<Mode>,
    pub mode: Option<Mode>,
    pub dials: BTreeMap<Dial, Turn>,
    pub trouble: Option<Trouble>,
}

#[derive(Default)]
struct Shared {
    seen: Mutex<Seen>,
    stop: AtomicBool,
    /// What the user has turned, and whether the camera has to look after it.
    orders: Mutex<Vec<(Dial, i32, bool)>>,
}

/// A camera that is on. It goes off when this is dropped.
pub struct Feed {
    shared: Arc<Shared>,
    pub link: String,
    work: Option<JoinHandle<()>>,
}

impl Feed {
    /// `tell` is called from another thread with each frame, and when something goes wrong. The camera that was on
    /// before, if any, has to be off for this one to start.
    pub fn open(device: &Device, wanted: Option<Mode>, before: Option<Feed>, tell: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        let (mine, link) = (shared.clone(), device.link.clone());
        let work = std::thread::spawn(move || {
            if let Some(mut before) = before {
                before.shared.stop.store(true, Relaxed);
                if let Some(work) = before.work.take() {
                    let _ = work.join();
                }
            }
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if let Err(e) = start().map_err(Trouble::from).and_then(|()| watch(&mine, &link, wanted, &tell))
                && !mine.stop.load(Relaxed)
            {
                log!("camera: {e:?}");
                mine.seen.lock().unwrap().trouble = Some(e);
                tell();
            }
        });
        Self { shared, link: device.link.clone(), work: Some(work) }
    }

    /// Turns it off, without waiting for it.
    pub fn rest(&self) {
        self.shared.stop.store(true, Relaxed);
    }

    pub fn seen(&self) -> Seen {
        self.shared.seen.lock().unwrap().clone()
    }

    pub fn turn(&self, dial: Dial, value: i32, alone: bool) {
        // It is seen at once; the camera takes a frame or two.
        if let Some(turn) = self.shared.seen.lock().unwrap().dials.get_mut(&dial) {
            turn.now = value;
            turn.alone = turn.alone.map(|_| alone);
        }
        let mut orders = self.shared.orders.lock().unwrap();
        orders.retain(|(d, ..)| *d != dial);
        orders.push((dial, value, alone));
    }

    /// For whoever reads what it sees from another thread.
    pub fn eye(&self) -> Eye {
        Eye(self.shared.clone())
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
    }
}

#[derive(Clone)]
pub struct Eye(Arc<Shared>);

impl Eye {
    /// The last frame, with its number.
    pub fn look(&self) -> (u64, Option<Arc<Pixels>>) {
        let seen = self.0.seen.lock().unwrap();
        (seen.number, seen.picture.clone())
    }

    pub fn is_open(&self) -> bool {
        !self.0.stop.load(Relaxed) && self.0.seen.lock().unwrap().trouble.is_none()
    }
}

fn start() -> Result<()> {
    static STARTED: Mutex<bool> = Mutex::new(false);
    let mut started = STARTED.lock().unwrap();
    if !*started {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE)? };
        *started = true;
    }
    Ok(())
}

fn attributes(count: u32) -> Result<IMFAttributes> {
    let mut out = None;
    unsafe { MFCreateAttributes(&mut out, count)? };
    out.ok_or(Error::empty())
}

fn activates() -> Result<Vec<IMFActivate>> {
    unsafe {
        let what = attributes(1)?;
        what.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut list, mut count) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&what, &mut list, &mut count)?;
        let found = (0..count as usize).filter_map(|i| list.add(i).read()).collect();
        CoTaskMemFree(Some(list as *const _));
        Ok(found)
    }
}

fn word(of: &IMFActivate, name: &GUID) -> String {
    let (mut text, mut length) = (PWSTR::null(), 0);
    match unsafe { of.GetAllocatedString(name, &mut text, &mut length) } {
        Ok(()) => take_pwstr(text),
        Err(_) => String::new(),
    }
}

fn link_of(activate: &IMFActivate) -> String {
    word(activate, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)
}

/// The cameras that are there now. It takes a moment.
pub fn list() -> Vec<Device> {
    let read = || -> Result<Vec<Device>> {
        start()?;
        Ok(activates()?.iter().map(|a| Device { name: word(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME), link: link_of(a) }).collect())
    };
    let mut found = read().unwrap_or_else(|e| {
        log!("cameras: {e}");
        Vec::new()
    });
    // Tests see through videos, one in each line.
    if cfg!(debug_assertions) {
        let films = std::fs::read_to_string(log::data_dir().join("cameras.txt")).unwrap_or_default();
        found.extend(films.lines().filter(|l| !l.trim().is_empty()).map(|l| Device { name: l.rsplit(['\\', '/']).next().unwrap_or_default().to_owned(), link: l.to_owned() }));
    }
    found
}

/// Turns the camera off however the thread ends.
struct Source(IMFMediaSource);

impl Drop for Source {
    fn drop(&mut self) {
        let _ = unsafe { self.0.Shutdown() };
    }
}

fn two(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, value as u32)
}

fn mode_of(kind: &IMFMediaType) -> Option<Mode> {
    unsafe {
        let (width, height) = two(kind.GetUINT64(&MF_MT_FRAME_SIZE).ok()?);
        let (up, down) = two(kind.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(30 << 32 | 1));
        Some(Mode { width, height, fps: (up as f32 / down.max(1) as f32).round() as u32 })
    }
}

fn watch(shared: &Shared, link: &str, wanted: Option<Mode>, tell: &dyn Fn()) -> std::result::Result<(), Trouble> {
    unsafe {
        let how = attributes(2)?;
        // Whatever the camera gives comes out in the colours of a screen.
        how.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let is_film = !link.starts_with(r"\\?\");
        let mut source = None;
        let reader = if is_film {
            MFCreateSourceReaderFromURL(&HSTRING::from(link), &how)?
        } else {
            let activate = activates()?.into_iter().find(|a| link_of(a).eq_ignore_ascii_case(link)).ok_or(Trouble::Gone)?;
            let camera = Source(activate.ActivateObject()?);
            let reader = MFCreateSourceReaderFromMediaSource(&camera.0, &how)?;
            source = Some(camera);
            reader
        };
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
        reader.SetStreamSelection(VIDEO, true)?;

        let kinds: Vec<(Mode, IMFMediaType)> = (0..).map_while(|i| reader.GetNativeMediaType(VIDEO, i).ok()).filter_map(|k| Some((mode_of(&k)?, k))).collect();
        let mut modes: Vec<Mode> = kinds.iter().map(|(m, _)| *m).collect();
        modes.sort();
        modes.dedup();
        let mode = wanted.filter(|w| modes.contains(w)).or_else(|| best(&modes));
        if let Some((_, kind)) = kinds.iter().find(|(m, _)| Some(*m) == mode)
            && let Ok(more) = reader.cast::<IMFSourceReaderEx>()
        {
            let _ = more.SetNativeMediaType(VIDEO, kind).inspect_err(|e| log!("camera: {mode:?}: {e}"));
        }
        let plain = MFCreateMediaType()?;
        plain.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        plain.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(VIDEO, None, &plain)?;
        {
            let mut seen = shared.seen.lock().unwrap();
            (seen.modes, seen.mode) = (modes, mode);
            if let Some(source) = &source {
                seen.dials = Dial::ALL.into_iter().filter_map(|d| Some((d, read(&source.0, d)?))).collect();
            }
        }

        let mut shape = shape_of(&reader)?;
        let begin = Instant::now();
        let mut spare: Vec<Vec<u8>> = Vec::new();
        while !shared.stop.load(Relaxed) {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
            let has = |flag: MF_SOURCE_READER_FLAG| flags & flag.0 as u32 != 0;
            if has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                shape = shape_of(&reader)?;
            }
            if has(MF_SOURCE_READERF_ENDOFSTREAM) {
                if !is_film {
                    return Err(Trouble::Gone);
                }
                reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64))?;
                continue;
            }
            for (dial, value, alone) in std::mem::take(&mut *shared.orders.lock().unwrap()) {
                if let Some(source) = &source {
                    turn(&source.0, dial, value, alone);
                }
            }
            let Some(sample) = sample else { continue };
            if is_film {
                // Nobody else gives it its pace.
                let wait = Duration::from_nanos(time.max(0) as u64 * 100).saturating_sub(begin.elapsed());
                std::thread::sleep(if wait.is_zero() { Duration::from_millis(1000 / mode.map_or(30, |m| m.fps.clamp(5, 60)) as u64) } else { wait.min(Duration::from_millis(100)) });
            }
            let picture = Arc::new(copy(&sample, shape, spare.pop().unwrap_or_default())?);
            let old = {
                let mut seen = shared.seen.lock().unwrap();
                seen.number += 1;
                seen.picture.replace(picture)
            };
            // The memory of the one before, when nobody is looking at it.
            if let Some(old) = old.and_then(|p| Arc::try_unwrap(p).ok()) {
                spare.push(old.data);
            }
            tell();
        }
        Ok(())
    }
}

/// Size of the frames, and how far apart their lines are in memory: less than nothing when the last one goes first.
fn shape_of(reader: &IMFSourceReader) -> Result<(u32, u32, i32)> {
    unsafe {
        let kind = reader.GetCurrentMediaType(VIDEO)?;
        let (w, h) = two(kind.GetUINT64(&MF_MT_FRAME_SIZE)?);
        let apart = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * 4, |s| s as i32);
        Ok((w, h, apart))
    }
}

fn copy(sample: &IMFSample, (w, h, apart): (u32, u32, i32), mut out: Vec<u8>) -> Result<Pixels> {
    let (row, rows) = (w as usize * 4, h as usize);
    out.clear();
    out.reserve(row * rows);
    // From where the first line begins.
    let mut take = |first: *const u8, apart: i32| {
        for y in 0..rows {
            let line = unsafe { std::slice::from_raw_parts(first.offset(y as isize * apart as isize), row) };
            out.extend_from_slice(line);
        }
        // There is something in the fourth byte, but it does not mean anything.
        out.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    };
    unsafe {
        let single = if sample.GetBufferCount()? == 1 { sample.GetBufferByIndex(0)?.cast::<IMF2DBuffer>().ok() } else { None };
        if let Some(flat) = single {
            let (mut first, mut apart) = (std::ptr::null_mut(), 0);
            flat.Lock2D(&mut first, &mut apart)?;
            take(first, apart);
            flat.Unlock2D()?;
        } else {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let whole = apart.unsigned_abs() as usize * rows;
            if apart.unsigned_abs() as usize >= row && length as usize >= whole {
                let first = if apart < 0 { data.add(whole - apart.unsigned_abs() as usize) } else { data };
                take(first, apart);
            }
            buffer.Unlock()?;
        }
    }
    if out.len() != row * rows {
        return Err(Error::new(MF_E_INVALIDMEDIATYPE, "a frame of another size"));
    }
    Ok(Pixels { width: w, height: h, data: out })
}

fn read(source: &IMFMediaSource, dial: Dial) -> Option<Turn> {
    let (number, lens) = dial.number();
    let (mut least, mut most, mut step, mut usual, mut can, mut now, mut how) = (0, 0, 0, 0, 0, 0, 0);
    unsafe {
        if lens {
            let control = source.cast::<IAMCameraControl>().ok()?;
            control.GetRange(number, &mut least, &mut most, &mut step, &mut usual, &mut can).ok()?;
            control.Get(number, &mut now, &mut how).ok()?;
        } else {
            let control = source.cast::<IAMVideoProcAmp>().ok()?;
            control.GetRange(number, &mut least, &mut most, &mut step, &mut usual, &mut can).ok()?;
            control.Get(number, &mut now, &mut how).ok()?;
        }
    }
    // Both kinds use the same numbers for this.
    let (auto, manual) = (VideoProcAmp_Flags_Auto.0, VideoProcAmp_Flags_Manual.0);
    let useful = most > least && can & manual != 0;
    useful.then_some(Turn { least, most, step: step.max(1), usual, now, alone: (can & auto != 0).then_some(how & auto != 0) })
}

fn turn(source: &IMFMediaSource, dial: Dial, value: i32, alone: bool) {
    let (number, lens) = dial.number();
    let how = if alone { VideoProcAmp_Flags_Auto.0 } else { VideoProcAmp_Flags_Manual.0 };
    let done = unsafe {
        if lens {
            source.cast::<IAMCameraControl>().and_then(|c| c.Set(number, value, how))
        } else {
            source.cast::<IAMVideoProcAmp>().and_then(|c| c.Set(number, value, how))
        }
    };
    if let Err(e) = done {
        log!("{dial:?}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(width: u32, height: u32, fps: u32) -> Mode {
        Mode { width, height, fps }
    }

    #[test]
    fn the_first_mode_is_a_good_one() {
        let all = [mode(3840, 2160, 30), mode(1920, 1080, 30), mode(1920, 1080, 60), mode(1920, 1080, 5), mode(640, 480, 120)];
        assert_eq!(best(&all), Some(mode(1920, 1080, 60)));
        // Large pictures that hardly move are not better.
        assert_eq!(best(&[mode(1920, 1080, 5), mode(1280, 720, 10), mode(640, 480, 30)]), Some(mode(640, 480, 30)));
        assert_eq!(best(&[mode(2592, 1944, 15)]), Some(mode(2592, 1944, 15)));
        assert_eq!(best(&[]), None);
    }

    #[test]
    fn modes_are_written_down_and_have_a_name() {
        let m = mode(1920, 1080, 30);
        assert_eq!(Mode::read(&m.text()), Some(m));
        assert_eq!((Mode::read(""), Mode::read("1920x1080")), (None, None));
        assert_eq!((m.name().as_str(), mode(640, 480, 30).name().as_str(), mode(352, 288, 30).name().as_str()), ("1080p 16:9", "480p 4:3", "288p"));
    }

    #[test]
    fn troubles_have_a_reason() {
        assert_eq!(Trouble::from(Error::from(E_ACCESSDENIED)), Trouble::Denied);
        assert_eq!(Trouble::from(Error::from(MF_E_HW_MFT_FAILED_START_STREAMING)), Trouble::Busy);
        assert_eq!(Trouble::from(Error::from(MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED)), Trouble::Gone);
        assert!(matches!(Trouble::from(Error::from(MF_E_INVALIDMEDIATYPE)), Trouble::Other(_)));
    }
}
