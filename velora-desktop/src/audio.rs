//! The sound panel: where sound goes and comes from, how loud, and which application makes it.

use crate::panel::{Content, Pass, Sign};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::gfx::{Bitmap, Gfx};
use velora_core::i18n::tr;
use velora_core::log;
use velora_core::shell::images::app_icon;
use velora_core::sound::{Device, choose, devices, enable};
use velora_core::ui::id;
use velora_core::win::{file_description, process_path};
use windows::Win32::Foundation::{HWND, S_OK};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::{Interface, Result};

/// An application that makes sound, with all its streams.
struct Source {
    /// Path of the program, or empty for the sounds of Windows.
    path: String,
    name: String,
    icon: Option<Bitmap>,
    streams: Vec<ISimpleAudioVolume>,
}

/// The microphone open only to see its level.
struct Trial(IAudioClient);

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = unsafe { self.0.Stop() };
    }
}

pub struct Audio {
    gfx: Rc<Gfx>,
    system: Option<IMMDeviceEnumerator>,
    outputs: RefCell<Vec<Device>>,
    inputs: RefCell<Vec<Device>>,
    sources: RefCell<Vec<Source>>,
    peaks: Cell<(f32, f32)>,
    more: Cell<bool>,
    /// Whether the devices of each kind are listed: output and input.
    open: [Cell<bool>; 2],
    trial: RefCell<Option<Trial>>,
    /// Something changed under the panel and has to be read again.
    stale: Cell<bool>,
}

impl Source {
    fn level(&self) -> (f32, bool) {
        let first = self.streams.first();
        let level = first.and_then(|s| unsafe { s.GetMasterVolume() }.ok()).unwrap_or(1.0);
        (level, first.is_some_and(|s| unsafe { s.GetMute() }.is_ok_and(|m| m.as_bool())))
    }

    fn set_level(&self, level: f32) {
        for stream in &self.streams {
            let _ = unsafe { stream.SetMasterVolume(level, std::ptr::null()) };
        }
    }

    fn switch_mute(&self) {
        let mute = !self.level().1;
        for stream in &self.streams {
            let _ = unsafe { stream.SetMute(mute, std::ptr::null()) };
        }
    }
}

/// Everything that makes sound on a device.
fn sources(gfx: &Gfx, system: &IMMDeviceEnumerator, known: &[Source]) -> Result<Vec<Source>> {
    let mut found: Vec<Source> = Vec::new();
    unsafe {
        let device = system.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        for i in 0..sessions.GetCount()? {
            let session: IAudioSessionControl2 = sessions.GetSession(i)?.cast()?;
            if session.GetState()? == AudioSessionStateExpired {
                continue;
            }
            let stream: ISimpleAudioVolume = session.cast()?;
            let windows = session.IsSystemSoundsSession() == S_OK;
            let program = if windows { None } else { process_path(session.GetProcessId()?) };
            let path = program.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            if !windows && path.is_empty() {
                continue; // It has just closed.
            }
            if let Some(source) = found.iter_mut().find(|s| s.path == path) {
                source.streams.push(stream);
                continue;
            }
            let name = match &program {
                None => tr("Windows sounds", "Sonidos de Windows").to_owned(),
                Some(p) => file_description(p).unwrap_or_else(|| p.file_stem().unwrap_or_default().to_string_lossy().into_owned()),
            };
            let icon = known.iter().find(|s| s.path == path).map(|s| s.icon.clone());
            let icon = icon.unwrap_or_else(|| {
                let pixels = app_icon(&gfx.wic, &path, &path, HWND::default(), 48).ok()?;
                gfx.bitmap(&pixels).ok()
            });
            found.push(Source { path, name, icon, streams: vec![stream] });
        }
    }
    found.sort_by_key(|s| (s.path.is_empty(), s.name.to_lowercase()));
    Ok(found)
}

impl Audio {
    pub fn new(gfx: Rc<Gfx>) -> Self {
        let audio = Self {
            gfx,
            system: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
            outputs: RefCell::default(),
            inputs: RefCell::default(),
            sources: RefCell::default(),
            peaks: Cell::default(),
            more: Cell::default(),
            trial: RefCell::default(),
            stale: Cell::default(),
            open: Default::default(),
        };
        audio.read();
        audio
    }

    fn read(&self) {
        let Some(system) = &self.system else { return };
        self.outputs.replace(devices(system, eRender).unwrap_or_default());
        self.inputs.replace(devices(system, eCapture).unwrap_or_default());
        self.read_sources();
    }

    fn read_sources(&self) {
        let Some(system) = &self.system else { return };
        let found = sources(&self.gfx, system, &self.sources.borrow()).unwrap_or_default();
        self.sources.replace(found);
    }

    /// Opens the microphone in use, which is what makes its meter move.
    fn try_microphone(&self) {
        let open = || -> Result<Trial> {
            unsafe {
                let system = self.system.as_ref().ok_or(windows::core::Error::empty())?;
                let device = system.GetDefaultAudioEndpoint(eCapture, eMultimedia)?;
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let format = client.GetMixFormat()?;
                let ready = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, format, None);
                CoTaskMemFree(Some(format.cast()));
                ready?;
                client.Start()?;
                Ok(Trial(client))
            }
        };
        match open() {
            Ok(trial) => drop(self.trial.replace(Some(trial))),
            Err(e) => log!("try microphone: {e}"),
        }
    }

    /// Volume and list of the devices of one kind.
    fn side(&self, p: &mut Pass, list: &RefCell<Vec<Device>>, input: bool) {
        let devices = list.borrow();
        let kind = if input { "input" } else { "output" };
        p.heading(if input { tr("Input", "Entrada") } else { tr("Output", "Salida") });
        let current = devices.iter().find(|d| d.chosen && d.enabled);
        let Some(current) = current else {
            return p.note(if input { tr("There is no microphone.", "No hay ningún micrófono.") } else { tr("There is nowhere to play sound.", "No hay por dónde sonar.") });
        };
        let (level, off) = current.level();
        let sign = match (input, off, level) {
            (true, true, _) => '\u{F781}',
            (true, ..) => '\u{E720}',
            (_, true, _) => '\u{E74F}',
            (_, _, l) if l < 0.34 => '\u{E993}',
            (_, _, l) if l < 0.67 => '\u{E994}',
            _ => '\u{E995}',
        };
        let (moved, mute) = p.level(id((kind, "main")), Sign::Glyph(sign), level, off);
        if let Some(level) = moved {
            current.set_level(level);
        }
        if mute {
            current.switch_mute();
        }
        p.meter(if input { self.peaks.get().1 } else { self.peaks.get().0 });
        let mut wanted = None;
        let usable = devices.iter().filter(|d| d.enabled).count();
        let open = &self.open[input as usize];
        if usable > 1 && p.opener(id((kind, "list")), Sign::Glyph(current.glyph), &current.name, &current.owner, open.get()) {
            open.set(!open.get());
        }
        for device in devices.iter().filter(|d| d.enabled && (usable == 1 || open.get())) {
            let (_, clicked) = p.option(id((kind, &device.id)), Sign::Glyph(device.glyph), &device.name, &device.owner, device.chosen);
            if clicked && !device.chosen {
                wanted = Some(device.id.clone());
            }
        }
        drop(devices);
        if let Some(device) = wanted {
            choose(&device);
            open.set(false);
            if input && self.trial.take().is_some() {
                self.try_microphone();
            }
            self.stale.set(true);
        }
    }

    fn details(&self, p: &mut Pass) {
        let balance = self.outputs.borrow().iter().find(|d| d.chosen).and_then(Device::balance);
        if let Some(now) = balance {
            p.heading(tr("Balance, left and right", "Balance, izquierda y derecha"));
            let r = p.row(36.0);
            let s = p.s();
            let track = velora_core::gfx::RectF { left: r.left + 4.0 * s, right: r.right - 4.0 * s, ..r };
            if let Some(at) = p.ui.slider(id("balance"), now / 2.0 + 0.5, track) {
                // The middle is easy to find.
                let to = at * 2.0 - 1.0;
                let to = if to.abs() < 0.06 { 0.0 } else { to };
                self.outputs.borrow().iter().filter(|d| d.chosen).for_each(|d| d.set_balance(to));
            }
        }
        for (list, title) in [(&self.outputs, tr("Output devices", "Dispositivos de salida")), (&self.inputs, tr("Input devices", "Dispositivos de entrada"))] {
            p.heading(title);
            let mut change = None;
            for device in list.borrow().iter() {
                let name = format!("{} · {}", device.name, device.owner);
                if let Some(on) = p.toggle(id(("enable", &device.id)), &name, "", device.enabled) {
                    change = Some((device.id.clone(), on));
                }
            }
            if let Some((device, on)) = change {
                enable(&device, on);
                self.stale.set(true);
            }
        }
    }
}

impl Content for Audio {
    fn draw(&self, p: &mut Pass) {
        p.title(tr("Sound", "Sonido"));
        self.side(p, &self.outputs, false);
        self.side(p, &self.inputs, true);
        let testing = self.trial.borrow().is_some();
        let label = if testing { tr("Stop trying it", "Dejar de probarlo") } else { tr("Try the microphone", "Probar el micrófono") };
        if self.inputs.borrow().iter().any(|d| d.chosen && d.enabled) && p.buttons(id("trial"), &[(label, false)]).is_some() {
            if testing { drop(self.trial.take()) } else { self.try_microphone() }
        }
        let sources = self.sources.borrow();
        if !sources.is_empty() {
            p.line();
            p.heading(tr("Applications", "Aplicaciones"));
            for source in sources.iter() {
                p.note(&source.name);
                let (level, off) = source.level();
                let sign = match &source.icon {
                    Some(icon) => Sign::Picture(Some(icon)),
                    None => Sign::Glyph('\u{E7F3}'),
                };
                let (moved, mute) = p.level(id(("app", &source.path)), sign, level, off);
                if let Some(level) = moved {
                    source.set_level(level);
                }
                if mute {
                    source.switch_mute();
                }
            }
        }
        drop(sources);
        p.line();
        let label = if self.more.get() { tr("Fewer options", "Menos opciones") } else { tr("More options", "Más opciones") };
        if p.buttons(id("more"), &[(label, false)]).is_some() {
            self.more.set(!self.more.get());
        }
        if self.more.get() {
            self.details(p);
        }
    }

    fn tick(&self, count: u32) -> bool {
        // Devices come and go, and the list of applications changes on its own.
        if self.stale.replace(false) || count.is_multiple_of(40) {
            self.read();
        } else if count.is_multiple_of(20) {
            self.read_sources();
        }
        let peak = |list: &RefCell<Vec<Device>>| list.borrow().iter().find(|d| d.chosen).map_or(0.0, Device::peak);
        let (was, now) = (self.peaks.get(), (peak(&self.outputs), peak(&self.inputs)));
        // Falls slower than it rises, which is how the eye reads a sound.
        let next = (now.0.max(was.0 * 0.8 - 0.002).max(0.0), now.1.max(was.1 * 0.8 - 0.002).max(0.0));
        self.peaks.set(next);
        next != was || count.is_multiple_of(10)
    }
}
