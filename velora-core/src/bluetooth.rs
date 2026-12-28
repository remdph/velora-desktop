//! What is connected without cables: seeing it, adding something, and letting it go.
//!
//! Almost everything here waits for the radio, so it is never called from the thread of a window.

use crate::i18n::tr;
use crate::log;
use crate::win::take_pwstr;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::*;
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::{IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPERTY_TYPE_GET};
use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ};
use windows::core::{GUID, HSTRING, IInspectable, Interface, Result};
use windows_collections::{IIterable, IMapView};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    Keyboard,
    Mouse,
    Headphones,
    Speaker,
    Phone,
    Computer,
    Gamepad,
    #[default]
    Other,
}

impl Kind {
    /// From the categories Windows gives it, such as `Input.Mouse`.
    fn from(categories: &[String]) -> Self {
        let has = |part: &str| categories.iter().any(|c| c.contains(part));
        match () {
            () if has("Input.Gaming") => Self::Gamepad,
            () if has("Input.Keyboard") => Self::Keyboard,
            () if has("Input.Mouse") => Self::Mouse,
            () if has("Headphone") || has("Headset") => Self::Headphones,
            () if has("Audio.") => Self::Speaker,
            () if has("Communication.Phone") => Self::Phone,
            () if has("Computer.") => Self::Computer,
            () => Self::Other,
        }
    }

    pub fn glyph(self) -> char {
        match self {
            Self::Keyboard => '\u{E92E}',
            Self::Mouse => '\u{E962}',
            Self::Headphones => '\u{E7F6}',
            Self::Speaker => '\u{E7F5}',
            Self::Phone => '\u{E8EA}',
            Self::Computer => '\u{E7F8}',
            Self::Gamepad => '\u{E7FC}',
            Self::Other => '\u{E702}',
        }
    }

    /// Whether Windows can be told to connect it. The others do it on their own when they are used.
    pub fn has_sound(self) -> bool {
        matches!(self, Self::Headphones | Self::Speaker)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// Those that speak both languages have two.
    pub ids: Vec<String>,
    pub name: String,
    pub kind: Kind,
    pub connected: bool,
    /// What is left in its battery, out of 100, when it says so. While it is not connected, what it last said.
    pub battery: Option<u8>,
    /// What Windows gives to every piece of the same thing.
    pub container: GUID,
}

impl Device {
    /// Its state, and its battery while it is connected.
    pub fn describe(&self) -> String {
        match (self.connected, self.battery) {
            (true, Some(battery)) => format!("{} · {battery} %", tr("Connected", "Conectado")),
            (true, None) => tr("Connected", "Conectado").into(),
            _ => tr("Not connected", "No conectado").into(),
        }
    }
}

/// How things are, for the computers that have it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bluetooth {
    pub on: bool,
    /// Those already added, the connected ones first.
    pub devices: Vec<Device>,
}

pub fn read() -> Option<Bluetooth> {
    let on = radio()?.State().is_ok_and(|s| s == RadioState::On);
    let devices = if on { devices().inspect_err(|e| log!("bluetooth: {e}")).unwrap_or_default() } else { Vec::new() };
    Some(Bluetooth { on, devices })
}

fn radio() -> Option<Radio> {
    let find = || -> Result<Option<Radio>> {
        let all = Radio::GetRadiosAsync()?.join()?;
        Ok((0..all.Size()?).filter_map(|i| all.GetAt(i).ok()).find(|r| r.Kind().is_ok_and(|k| k == RadioKind::Bluetooth)))
    };
    find().ok().flatten()
}

pub fn turn(on: bool) -> Result<()> {
    let state = if on { RadioState::On } else { RadioState::Off };
    radio().ok_or_else(windows::core::Error::empty)?.SetStateAsync(state)?.join().map(|_| ())
}

const CATEGORY: &str = "System.Devices.Aep.Category";
const CONNECTED: &str = "System.Devices.Aep.IsConnected";
const CONTAINER: &str = "System.Devices.Aep.ContainerId";
const NODE_CONTAINER: &str = "System.Devices.ContainerId";
const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

type Properties = IMapView<HSTRING, IInspectable>;

fn value(all: &Properties, name: &str) -> Option<IPropertyValue> {
    all.Lookup(&HSTRING::from(name)).ok()?.cast().ok()
}

fn words(all: &Properties, name: &str) -> Vec<String> {
    let mut list = windows::core::Array::new();
    let read = value(all, name).is_some_and(|v| v.GetStringArray(&mut list).is_ok());
    if read { list.iter().map(HSTRING::to_string_lossy).collect() } else { Vec::new() }
}

fn guid(all: &Properties, name: &str) -> GUID {
    value(all, name).and_then(|v| v.GetGuid().ok()).unwrap_or_default()
}

fn asked(names: &[&str]) -> IIterable<HSTRING> {
    names.iter().map(|n| HSTRING::from(*n)).collect::<Vec<_>>().into()
}

fn collect(all: &DeviceInformationCollection) -> Vec<DeviceInformation> {
    (0..all.Size().unwrap_or(0)).filter_map(|i| all.GetAt(i).ok()).collect()
}

fn selectors(paired: bool) -> Result<[HSTRING; 2]> {
    Ok([BluetoothDevice::GetDeviceSelectorFromPairingState(paired)?, BluetoothLEDevice::GetDeviceSelectorFromPairingState(paired)?])
}

fn devices() -> Result<Vec<Device>> {
    let mut found: Vec<Device> = Vec::new();
    for selector in selectors(true)? {
        let all = DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&selector, &asked(&[CATEGORY, CONNECTED, CONTAINER]))?.join()?;
        for info in collect(&all) {
            let (id, name, all) = (info.Id()?.to_string_lossy(), info.Name()?.to_string_lossy(), info.Properties()?);
            let device = Device {
                kind: Kind::from(&words(&all, CATEGORY)),
                connected: value(&all, CONNECTED).and_then(|v| v.GetBoolean().ok()).unwrap_or(false),
                container: guid(&all, CONTAINER),
                battery: None,
                ids: vec![id],
                name,
            };
            join(&mut found, device);
        }
    }
    let batteries = batteries(&found).unwrap_or_default();
    for device in &mut found {
        device.battery = batteries.iter().find(|(c, _)| *c == device.container).map(|(_, b)| *b);
    }
    found.sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
    Ok(found)
}

/// Adds one to the list, or to what is already there when it is the same thing in its other language.
fn join(found: &mut Vec<Device>, device: Device) {
    if device.name.is_empty() {
        return;
    }
    let same = |d: &Device| d.name == device.name && (d.container == device.container || d.container == GUID::zeroed());
    match found.iter_mut().find(|d| same(d)) {
        Some(known) => {
            known.connected |= device.connected;
            known.ids.extend(device.ids);
            if known.kind == Kind::Other {
                known.kind = device.kind;
            }
        }
        None => found.push(device),
    }
}

/// The battery is not told by the device itself but by one of the pieces Windows makes of it.
fn batteries(devices: &[Device]) -> Result<Vec<(GUID, u8)>> {
    let these: Vec<String> = devices.iter().map(|d| format!("{NODE_CONTAINER}:=\"{{{:?}}}\"", d.container)).collect();
    if these.is_empty() {
        return Ok(Vec::new());
    }
    let filter = HSTRING::from(these.join(" OR "));
    let names = asked(&[NODE_CONTAINER, BATTERY]);
    let all = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&filter, &names, DeviceInformationKind::Device)?.join()?;
    Ok(collect(&all).iter().filter_map(|node| {
        let all = node.Properties().ok()?;
        let left = value(&all, BATTERY)?.GetUInt8().ok()?;
        Some((guid(&all, NODE_CONTAINER), left.min(100)))
    }).collect())
}

/// Lets go of a device for good.
pub fn remove(device: &Device) -> Result<()> {
    for id in &device.ids {
        DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join()?.Pairing()?.UnpairAsync()?.join()?;
    }
    Ok(())
}

/// Connects or disconnects something with sound. Windows only offers it through its sound card.
pub fn connect(device: &Device, on: bool) -> Result<()> {
    const BLUETOOTH_AUDIO: GUID = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
    const ENDPOINT_CONTAINER: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 };
    let order = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 { Set: BLUETOOTH_AUDIO, Id: if on { 0 } else { 1 }, Flags: KSPROPERTY_TYPE_GET },
        },
    };
    let mut result = Err(windows::core::Error::empty());
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let system: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let list = system.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0))?;
        for i in 0..list.GetCount()? {
            let endpoint = list.Item(i)?;
            let container = endpoint.OpenPropertyStore(STGM_READ)?.GetValue(&ENDPOINT_CONTAINER).and_then(|v| PropVariantToGUID(&v));
            if container != Ok(device.container) {
                continue;
            }
            // The order goes to the other side of the plug: the part of the card that speaks with the radio.
            let send = || -> Result<()> {
                let near: IDeviceTopology = endpoint.Activate(CLSCTX_ALL, None)?;
                let far: IPart = near.GetConnector(0)?.GetConnectedTo()?.cast()?;
                let id = take_pwstr(far.GetTopologyObject()?.GetDeviceId()?);
                let card: IKsControl = system.GetDevice(&HSTRING::from(id))?.Activate(CLSCTX_ALL, None)?;
                let mut bytes = 0;
                card.KsProperty(&order, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut bytes)
            };
            // Headphones with a microphone have two, and either may be the one that answers.
            let sent = send();
            if result.is_err() {
                result = sent;
            }
        }
    }
    result
}

/// Calls back from another thread whenever something is connected, added or removed, for as long as it lives.
pub struct Watcher {
    radio: Option<(Radio, i64)>,
    lists: Vec<DeviceWatcher>,
}

impl Watcher {
    pub fn new(changed: impl Fn() + Send + Sync + Clone + 'static) -> Self {
        let radio = radio().and_then(|radio| {
            let changed = changed.clone();
            let handler = TypedEventHandler::new(move |_, _| {
                changed();
                Ok(())
            });
            radio.StateChanged(&handler).ok().map(|token| (radio, token))
        });
        let watch = |selector: &HSTRING| -> Result<DeviceWatcher> {
            let watcher = DeviceInformation::CreateWatcherAqsFilterAndAdditionalProperties(selector, &asked(&[CONNECTED]))?;
            let added = changed.clone();
            watcher.Added(&TypedEventHandler::new(move |_, _| {
                added();
                Ok(())
            }))?;
            for removed in [false, true] {
                let changed = changed.clone();
                let handler = TypedEventHandler::new(move |_, _| {
                    changed();
                    Ok(())
                });
                if removed { watcher.Removed(&handler)? } else { watcher.Updated(&handler)? };
            }
            watcher.Start()?;
            Ok(watcher)
        };
        // Without a radio there is nothing to wait for.
        let selectors = radio.as_ref().and_then(|_| selectors(true).ok()).into_iter().flatten();
        let lists = selectors.filter_map(|s| watch(&s).inspect_err(|e| log!("bluetooth: {e}")).ok()).collect();
        Self { radio, lists }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        for list in &self.lists {
            let _ = list.Stop();
        }
        if let Some((radio, token)) = &self.radio {
            let _ = radio.RemoveStateChanged(*token);
        }
    }
}

// Adding something new.

/// Something nearby that has not been added yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Near {
    pub id: String,
    pub name: String,
    pub kind: Kind,
}

/// How far adding something has gone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adding {
    pub looking: bool,
    /// What is nearby, once something is found or somebody has looked.
    pub near: Option<Vec<Near>>,
    /// The name of the one being added.
    pub name: String,
    /// The code both sides have to show.
    pub code: String,
    /// The user has to say whether the code is the same.
    pub asks: bool,
    answer: Option<bool>,
    /// Why the last one could not be added.
    pub trouble: String,
}

impl Adding {
    pub fn is_busy(&self) -> bool {
        self.looking || !self.name.is_empty()
    }
}

static ADDING: Mutex<Adding> = Mutex::new(Adding {
    looking: false,
    near: None,
    name: String::new(),
    code: String::new(),
    asks: false,
    answer: None,
    trouble: String::new(),
});
static ANSWERED: Condvar = Condvar::new();

pub fn adding() -> Adding {
    ADDING.lock().unwrap().clone()
}

/// Notes down something nearby, once: many things call twice, one for each language they speak.
fn found(near: &mut Vec<Near>, one: Near) {
    if !one.name.is_empty() && !near.iter().any(|n| n.name == one.name) {
        near.push(one);
    }
}

/// Looks for things of one of the two languages. Each one is noted down as soon as it answers.
fn search(selector: &HSTRING, over: Sender<()>) -> Result<DeviceWatcher> {
    let watcher = DeviceInformation::CreateWatcherAqsFilterAndAdditionalProperties(selector, &asked(&[CATEGORY]))?;
    watcher.Added(&TypedEventHandler::new(|_, info: windows::core::Ref<DeviceInformation>| {
        let info = info.ok()?;
        let one = Near { id: info.Id()?.to_string_lossy(), name: info.Name()?.to_string_lossy(), kind: Kind::from(&words(&info.Properties()?, CATEGORY)) };
        found(ADDING.lock().unwrap().near.get_or_insert_default(), one);
        Ok(())
    }))?;
    // Without someone who listens to these too, Windows leaves some devices out.
    watcher.Updated(&TypedEventHandler::new(|_, _| Ok(())))?;
    watcher.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
        let _ = over.send(());
        Ok(())
    }))?;
    watcher.Start()?;
    Ok(watcher)
}

/// Starts looking for what is nearby, for half a minute. What is found is in [`adding`] right away.
pub fn look() {
    {
        let mut state = ADDING.lock().unwrap();
        if state.is_busy() {
            return;
        }
        (state.looking, state.near, state.trouble) = (true, None, String::new());
    }
    std::thread::spawn(|| {
        let (sender, over) = channel();
        let selectors = selectors(false).into_iter().flatten();
        let searches: Vec<_> = selectors.filter_map(|s| search(&s, sender.clone()).inspect_err(|e| log!("bluetooth: {e}")).ok()).collect();
        let start = Instant::now();
        let mut left = searches.len();
        while left > 0 && start.elapsed() < Duration::from_secs(35) && ADDING.lock().unwrap().looking {
            if over.recv_timeout(Duration::from_millis(200)).is_ok() {
                left -= 1;
            }
        }
        for search in searches {
            let _ = search.Stop();
        }
        let mut state = ADDING.lock().unwrap();
        state.looking = false;
        // Nothing at all is an answer too.
        state.near.get_or_insert_default();
    });
}

/// The user said whether both codes are the same.
pub fn answer(yes: bool) {
    ADDING.lock().unwrap().answer = Some(yes);
    ANSWERED.notify_all();
}

/// Answers to a device that wants to be added, asking the user when it has to be.
fn on_request(request: &DevicePairingRequestedEventArgs) -> Result<()> {
    match request.PairingKind()? {
        DevicePairingKinds::ConfirmOnly => request.Accept(),
        DevicePairingKinds::DisplayPin => {
            ADDING.lock().unwrap().code = request.Pin()?.to_string_lossy();
            request.Accept()
        }
        DevicePairingKinds::ConfirmPinMatch => {
            let mut state = ADDING.lock().unwrap();
            (state.code, state.asks, state.answer) = (request.Pin()?.to_string_lossy(), true, None);
            let (mut state, _) = ANSWERED.wait_timeout_while(state, Duration::from_secs(40), |s| s.answer.is_none()).unwrap();
            state.asks = false;
            if state.answer == Some(true) { request.Accept() } else { Ok(()) }
        }
        _ => Ok(()),
    }
}

fn pair(id: &str) -> Result<DevicePairingResultStatus> {
    let pairing = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join()?.Pairing()?.Custom()?;
    pairing.PairingRequested(&TypedEventHandler::new(|_, request: windows::core::Ref<DevicePairingRequestedEventArgs>| {
        request.as_ref().map_or(Ok(()), on_request)
    }))?;
    let kinds = DevicePairingKinds::ConfirmOnly | DevicePairingKinds::DisplayPin | DevicePairingKinds::ConfirmPinMatch;
    pairing.PairAsync(kinds)?.join()?.Status()
}

/// Starts adding one of those nearby.
pub fn add(id: &str) {
    {
        let mut state = ADDING.lock().unwrap();
        let name = state.near.iter().flatten().find(|n| n.id == id).map(|n| n.name.clone());
        let Some(name) = name.filter(|_| state.name.is_empty()) else { return };
        // The radio cannot do both things well.
        state.looking = false;
        (state.name, state.code, state.trouble) = (name, String::new(), String::new());
    }
    let id = id.to_owned();
    std::thread::spawn(move || {
        let result = pair(&id);
        let mut state = ADDING.lock().unwrap();
        (state.name, state.code, state.asks) = (String::new(), String::new(), false);
        match result {
            Ok(DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired) => state.near = None,
            Ok(status) => {
                log!("bluetooth: {status:?}");
                state.trouble = tr("It did not answer, or did not accept. Put it in pairing mode and try again.", "No contestó o no aceptó. Ponlo en modo de emparejamiento e inténtalo otra vez.").into();
            }
            Err(e) => state.trouble = e.message(),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_thing_has_its_kind() {
        let kind = |list: &[&str]| Kind::from(&list.iter().map(|c| c.to_string()).collect::<Vec<_>>());
        assert_eq!(kind(&["Input.Mouse", "Input"]), Kind::Mouse);
        assert_eq!(kind(&["Audio.Headphone", "Communication.Headset.Bluetooth"]), Kind::Headphones);
        assert_eq!(kind(&["Input.Gaming", "Input.Keyboard"]), Kind::Gamepad);
        assert_eq!(kind(&[]), Kind::Other);
        assert!(Kind::Speaker.has_sound() && !Kind::Mouse.has_sound());
    }

    #[test]
    fn what_calls_twice_is_noted_once() {
        let mut near = Vec::new();
        for (id, name) in [("a", "Buds"), ("b", "Buds"), ("c", ""), ("d", "Mouse")] {
            found(&mut near, Near { id: id.into(), name: name.into(), kind: Kind::Other });
        }
        assert_eq!(near.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["a", "d"]);
    }

    #[test]
    fn what_speaks_both_languages_comes_once() {
        let mut found = Vec::new();
        let one = |name: &str, id: &str, container: u128, connected| Device {
            name: name.into(),
            ids: vec![id.into()],
            container: GUID::from_u128(container),
            connected,
            ..Default::default()
        };
        join(&mut found, one("Buds", "a", 1, false));
        join(&mut found, Device { kind: Kind::Headphones, ..one("Buds", "b", 1, true) });
        join(&mut found, one("Buds", "c", 2, false));
        join(&mut found, one("", "d", 3, true));
        assert_eq!(found.len(), 2);
        assert!(found[0].connected && found[0].kind == Kind::Headphones && found[0].ids == ["a", "b"]);
    }
}
