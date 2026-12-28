//! Volume, network, Bluetooth and battery state for the status bar.

use std::cell::{Cell, RefCell};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use velora_core::bluetooth::{self, Bluetooth, Watcher};
use velora_core::i18n::tr;
use velora_core::log;
use velora_core::power;
use windows::Networking::Connectivity::{
    NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{PCWSTR, Result, implement};

/// `wParam` of the message posted when something changes.
pub const CHANGED: usize = 0;
pub const AUDIO_DEVICE_CHANGED: usize = 1;

#[derive(Clone, Copy)]
struct Notifier {
    hwnd: isize,
    message: u32,
}

impl Notifier {
    fn post(&self, what: usize) {
        let _ = unsafe { PostMessageW(Some(HWND(self.hwnd as *mut _)), self.message, WPARAM(what), LPARAM(0)) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Network {
    Offline,
    Wired { internet: bool },
    /// `bars` goes from 0 to 5.
    Wifi { bars: u8, internet: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub level: f32,
    pub muted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeEvents(Notifier);

impl IAudioEndpointVolumeCallback_Impl for VolumeEvents_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.0.post(CHANGED);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceEvents(Notifier);

impl IMMNotificationClient_Impl for DeviceEvents_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            self.0.post(AUDIO_DEVICE_CHANGED);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &windows::Win32::Foundation::PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// Keeps being told about audio devices for as long as it lives.
///
/// Windows does not hold on to the object it calls. Letting go of it while it is registered makes the next
/// change of any device call into freed memory, and brings the whole desktop down.
struct Listener {
    devices: IMMDeviceEnumerator,
    events: IMMNotificationClient,
}

impl Listener {
    fn new(devices: &IMMDeviceEnumerator, notifier: Notifier) -> Self {
        let events: IMMNotificationClient = DeviceEvents(notifier).into();
        if let Err(e) = unsafe { devices.RegisterEndpointNotificationCallback(&events) } {
            log!("audio devices: {e}");
        }
        Self { devices: devices.clone(), events }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = unsafe { self.devices.UnregisterEndpointNotificationCallback(&self.events) };
    }
}

pub struct Status {
    notifier: Notifier,
    devices: Option<IMMDeviceEnumerator>,
    _listener: Option<Listener>,
    endpoint: RefCell<Option<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)>>,
    network: Arc<Mutex<Network>>,
    battery: Cell<Option<Battery>>,
    /// `None` without an adapter.
    bluetooth: Arc<Mutex<Option<Bluetooth>>>,
    ask_bluetooth: Sender<()>,
}

impl Status {
    /// Posts `message` to `hwnd` on every change, with one of the constants above in `wParam`.
    pub fn new(hwnd: HWND, message: u32) -> Self {
        let notifier = Notifier { hwnd: hwnd.0 as isize, message };
        let devices: Option<IMMDeviceEnumerator> =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
        let bluetooth = Arc::default();
        let status = Self {
            notifier,
            ask_bluetooth: follow_bluetooth(Arc::clone(&bluetooth), notifier),
            bluetooth,
            _listener: devices.as_ref().map(|d| Listener::new(d, notifier)),
            devices,
            endpoint: RefCell::new(None),
            network: Arc::new(Mutex::new(Network::Offline)),
            battery: Cell::new(None),
        };
        status.reopen_audio();
        status.refresh_battery();
        status.refresh_network();
        let network = status.network.clone();
        let handler = NetworkStatusChangedEventHandler::new(move |_| {
            *network.lock().unwrap() = read_network();
            notifier.post(CHANGED);
            Ok(())
        });
        if let Err(e) = NetworkInformation::NetworkStatusChanged(&handler) {
            log!("network events: {e}");
        }
        status
    }

    /// Follows the default output device.
    pub fn reopen_audio(&self) {
        let open = || -> Result<_> {
            let Some(devices) = &self.devices else { return Ok(None) };
            unsafe {
                let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
                let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
                let events: IAudioEndpointVolumeCallback = VolumeEvents(self.notifier).into();
                volume.RegisterControlChangeNotify(&events)?;
                Ok(Some((volume, events)))
            }
        };
        let endpoint = open().unwrap_or(None);
        let old = self.endpoint.replace(endpoint);
        if let Some((volume, events)) = old {
            let _ = unsafe { volume.UnregisterControlChangeNotify(&events) };
        }
    }

    pub fn volume(&self) -> Option<Volume> {
        let endpoint = self.endpoint.borrow();
        let (volume, _) = endpoint.as_ref()?;
        unsafe {
            Some(Volume { level: volume.GetMasterVolumeLevelScalar().ok()?, muted: volume.GetMute().ok()?.as_bool() })
        }
    }

    pub fn change_volume(&self, delta: f32) {
        if let (Some((endpoint, _)), Some(now)) = (&*self.endpoint.borrow(), self.volume()) {
            unsafe {
                let _ = endpoint.SetMasterVolumeLevelScalar((now.level + delta).clamp(0.0, 1.0), std::ptr::null());
                if now.muted && delta > 0.0 {
                    let _ = endpoint.SetMute(false, std::ptr::null());
                }
            }
        }
    }

    pub fn toggle_mute(&self) {
        if let (Some((endpoint, _)), Some(now)) = (&*self.endpoint.borrow(), self.volume()) {
            let _ = unsafe { endpoint.SetMute(!now.muted, std::ptr::null()) };
        }
    }

    pub fn network(&self) -> Network {
        *self.network.lock().unwrap()
    }

    /// Runs in the background: the network service can take a while to answer.
    pub fn refresh_network(&self) {
        let (network, notifier) = (self.network.clone(), self.notifier);
        std::thread::spawn(move || {
            let now = read_network();
            let changed = std::mem::replace(&mut *network.lock().unwrap(), now) != now;
            if changed {
                notifier.post(CHANGED);
            }
        });
    }

    pub fn battery(&self) -> Option<Battery> {
        self.battery.get()
    }

    pub fn refresh_battery(&self) {
        self.battery.set(power::battery().map(|b| Battery { percent: b.percent, charging: b.plugged }));
    }

    pub fn bluetooth(&self) -> Option<Bluetooth> {
        self.bluetooth.lock().unwrap().clone()
    }

    /// It is read in the background, and what changed comes as with everything else.
    pub fn refresh_bluetooth(&self) {
        let _ = self.ask_bluetooth.send(());
    }
}

/// Keeps `state` as things are, from a thread of its own. Returns how to ask it to look again.
fn follow_bluetooth(state: Arc<Mutex<Option<Bluetooth>>>, notifier: Notifier) -> Sender<()> {
    let (tell, told) = channel();
    let ask = tell.clone();
    std::thread::spawn(move || {
        let mut watcher = None;
        loop {
            let now = bluetooth::read();
            // The adapter may be plugged in later.
            if watcher.is_some() != now.is_some() {
                let tell = tell.clone();
                watcher = now.is_some().then(|| Watcher::new(move || _ = tell.send(())));
            }
            let changed = {
                let mut state = state.lock().unwrap();
                let changed = *state != now;
                *state = now;
                changed
            };
            if changed {
                notifier.post(CHANGED);
            }
            if told.recv().is_err() {
                return;
            }
            // Windows says each thing several times.
            std::thread::sleep(Duration::from_millis(150));
            while told.try_recv().is_ok() {}
        }
    });
    ask
}

fn read_network() -> Network {
    let read = || -> Result<Network> {
        let profile = NetworkInformation::GetInternetConnectionProfile()?;
        let internet = profile.GetNetworkConnectivityLevel()? == NetworkConnectivityLevel::InternetAccess;
        if profile.IsWlanConnectionProfile()? {
            let bars = profile.GetSignalBars().and_then(|b| b.Value()).unwrap_or(5);
            Ok(Network::Wifi { bars, internet })
        } else {
            Ok(Network::Wired { internet })
        }
    };
    // Windows reports "no connection" as a missing profile.
    read().unwrap_or(Network::Offline)
}

// Code points from Segoe Fluent Icons.

impl Network {
    pub fn glyph(&self) -> char {
        match self {
            Self::Offline => '\u{F384}',
            Self::Wired { .. } => '\u{E839}',
            Self::Wifi { bars: 0..=1, .. } => '\u{E872}',
            Self::Wifi { bars: 2, .. } => '\u{E873}',
            Self::Wifi { bars: 3, .. } => '\u{E874}',
            Self::Wifi { .. } => '\u{E701}',
        }
    }

    pub fn describe(&self) -> String {
        let (name, internet) = match self {
            Self::Offline => return tr("Not connected", "Sin conexión").into(),
            Self::Wired { internet } => ("Ethernet", *internet),
            Self::Wifi { internet, .. } => ("Wi-Fi", *internet),
        };
        let access = if internet { tr("Internet access", "Acceso a Internet") } else { tr("No Internet", "Sin Internet") };
        format!("{name}: {access}")
    }
}

impl Volume {
    pub fn glyph(&self) -> char {
        match self.level {
            _ if self.muted => '\u{E74F}',
            l if l < 0.005 => '\u{E992}',
            l if l < 0.34 => '\u{E993}',
            l if l < 0.67 => '\u{E994}',
            _ => '\u{E995}',
        }
    }

    pub fn describe(&self) -> String {
        if self.muted {
            return tr("Volume: muted", "Volumen: silenciado").into();
        }
        format!("{}: {:.0}%", tr("Volume", "Volumen"), self.level * 100.0)
    }
}

impl Battery {
    pub fn glyph(&self) -> char {
        let step = (self.percent.min(100) as u32 + 5) / 10;
        let code = match (self.charging, step) {
            (false, 10) => 0xE83F,
            (false, n) => 0xE850 + n,
            (true, 10) => 0xEA93,
            (true, 9) => 0xE83E,
            (true, n) => 0xE85A + n,
        };
        char::from_u32(code).unwrap_or('\u{E83F}')
    }

    pub fn describe(&self) -> String {
        let state = if self.charging { tr(" (plugged in)", " (conectada)") } else { "" };
        format!("{}: {}%{state}", tr("Battery", "Batería"), self.percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::Interface;

    /// References held to an object.
    fn references<T: Interface>(object: &T) -> u32 {
        let table = object.vtable() as *const _ as *const windows::core::IUnknown_Vtbl;
        unsafe {
            ((*table).AddRef)(object.as_raw());
            ((*table).Release)(object.as_raw())
        }
    }

    #[test]
    fn windows_does_not_keep_the_audio_listener() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let Ok(devices) = (unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }) else { return };
        let listener = Listener::new(&devices, Notifier { hwnd: 0, message: 0 });
        // Only ours: dropping it while registered would leave Windows calling into freed memory.
        assert_eq!(references(&listener.events), 1);
        drop(listener);
    }
}
