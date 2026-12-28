//! The devices sound comes from and goes to, and how to choose them.

use crate::log;
use crate::win::take_pwstr;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{PropVariantToStringAlloc, PropVariantToUInt32WithDefault};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{GUID, HSTRING, PCWSTR, Result};

/// What a device is, such as "Speakers".
const DESCRIPTION: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 2 };
/// What it belongs to, such as the name of the sound card.
const OWNER: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x026e516e_b814_414b_83cd_856d6fef4822), pid: 2 };
const FORM: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e), pid: 0 };

const POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

#[allow(non_snake_case)]
mod policy {
    use windows::Win32::Media::Audio::ERole;
    use windows::core::{BOOL, HRESULT, IUnknown, PCWSTR, interface};

    /// What the sound settings of Windows themselves use to choose devices. It has no public description; only
    /// the last two calls are used, and the rest are here to keep them in their place.
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: IUnknown {
        pub fn unused_0(&self) -> HRESULT;
        pub fn unused_1(&self) -> HRESULT;
        pub fn unused_2(&self) -> HRESULT;
        pub fn unused_3(&self) -> HRESULT;
        pub fn unused_4(&self) -> HRESULT;
        pub fn unused_5(&self) -> HRESULT;
        pub fn unused_6(&self) -> HRESULT;
        pub fn unused_7(&self) -> HRESULT;
        pub fn unused_8(&self) -> HRESULT;
        pub fn unused_9(&self) -> HRESULT;
        pub fn SetDefaultEndpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
        pub fn SetEndpointVisibility(&self, device: PCWSTR, visible: BOOL) -> HRESULT;
    }
}
use policy::IPolicyConfig;

pub struct Device {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub glyph: char,
    pub enabled: bool,
    pub chosen: bool,
    volume: Option<IAudioEndpointVolume>,
    meter: Option<IAudioMeterInformation>,
}

fn text(store: &IPropertyStore, key: &PROPERTYKEY) -> String {
    let read = || -> Result<String> { unsafe { Ok(take_pwstr(PropVariantToStringAlloc(&store.GetValue(key)?)?)) } };
    read().unwrap_or_default()
}

fn glyph(form: u32, input: bool) -> char {
    match form {
        3 => '\u{E7F6}',
        5 => '\u{E95B}',
        9 => '\u{E7F4}',
        _ if input => '\u{E720}',
        _ => '\u{E7F5}',
    }
}

/// The devices of one kind, those in use first.
pub fn devices(system: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<Vec<Device>> {
    unsafe {
        let id = |d: &IMMDevice| d.GetId().map(take_pwstr);
        let chosen = system.GetDefaultAudioEndpoint(flow, eMultimedia).and_then(|d| id(&d)).unwrap_or_default();
        let list = system.EnumAudioEndpoints(flow, DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_DISABLED.0))?;
        let mut found = Vec::new();
        for i in 0..list.GetCount()? {
            let device = list.Item(i)?;
            let id = id(&device)?;
            let store = device.OpenPropertyStore(STGM_READ)?;
            let form = store.GetValue(&FORM).map_or(0, |v| PropVariantToUInt32WithDefault(&v, 0));
            let enabled = device.GetState()? == DEVICE_STATE_ACTIVE;
            found.push(Device {
                chosen: id == chosen,
                id,
                name: text(&store, &DESCRIPTION),
                owner: text(&store, &OWNER),
                glyph: glyph(form, flow == eCapture),
                enabled,
                volume: if enabled { device.Activate(CLSCTX_ALL, None).ok() } else { None },
                meter: if enabled { device.Activate(CLSCTX_ALL, None).ok() } else { None },
            });
        }
        found.sort_by_key(|d| !d.enabled);
        Ok(found)
    }
}

impl Device {
    pub fn level(&self) -> (f32, bool) {
        let Some(volume) = &self.volume else { return (0.0, false) };
        unsafe {
            (volume.GetMasterVolumeLevelScalar().unwrap_or(0.0), volume.GetMute().is_ok_and(|m| m.as_bool()))
        }
    }

    pub fn set_level(&self, level: f32) {
        let Some(volume) = &self.volume else { return };
        unsafe {
            let _ = volume.SetMasterVolumeLevelScalar(level, std::ptr::null());
            // Moving it means wanting to hear it.
            if level > 0.0 && volume.GetMute().is_ok_and(|m| m.as_bool()) {
                let _ = volume.SetMute(false, std::ptr::null());
            }
        }
    }

    pub fn switch_mute(&self) {
        let Some(volume) = &self.volume else { return };
        let _ = unsafe { volume.SetMute(!self.level().1, std::ptr::null()) };
    }

    pub fn peak(&self) -> f32 {
        self.meter.as_ref().and_then(|m| unsafe { m.GetPeakValue() }.ok()).unwrap_or(0.0)
    }

    /// From -1, all to the left, to 1. `None` with a single channel.
    pub fn balance(&self) -> Option<f32> {
        let volume = self.volume.as_ref()?;
        unsafe {
            if volume.GetChannelCount().ok()? < 2 {
                return None;
            }
            let (left, right) = (volume.GetChannelVolumeLevelScalar(0).ok()?, volume.GetChannelVolumeLevelScalar(1).ok()?);
            Some(balance(left, right))
        }
    }

    pub fn set_balance(&self, to: f32) {
        let Some(volume) = &self.volume else { return };
        let (left, right) = channels(self.level().0, to);
        unsafe {
            let _ = volume.SetChannelVolumeLevelScalar(0, left, std::ptr::null());
            let _ = volume.SetChannelVolumeLevelScalar(1, right, std::ptr::null());
        }
    }
}

fn balance(left: f32, right: f32) -> f32 {
    let most = left.max(right);
    if most <= 0.0 { 0.0 } else { (right - left) / most }
}

/// Level of each side. The louder one keeps the volume.
fn channels(level: f32, balance: f32) -> (f32, f32) {
    (level * (1.0 - balance.max(0.0)), level * (1.0 + balance.min(0.0)))
}

fn policy() -> Result<IPolicyConfig> {
    unsafe { CoCreateInstance(&POLICY, None, CLSCTX_ALL) }
}

/// Sends everything to a device, calls included.
pub fn choose(device: &str) {
    let device = HSTRING::from(device);
    let run = || -> Result<()> {
        let policy = policy()?;
        for role in [eConsole, eMultimedia, eCommunications] {
            unsafe { policy.SetDefaultEndpoint(PCWSTR(device.as_ptr()), role).ok()? };
        }
        Ok(())
    };
    if let Err(e) = run() {
        log!("choose audio device: {e}");
    }
}

pub fn enable(device: &str, on: bool) {
    let device = HSTRING::from(device);
    let run = || unsafe { policy()?.SetEndpointVisibility(PCWSTR(device.as_ptr()), on.into()).ok() };
    if let Err(e) = run() {
        log!("audio device on or off: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_comes_back_as_it_went() {
        for to in [-1.0, -0.5, 0.0, 0.3, 1.0] {
            let (left, right) = channels(0.6, to);
            assert!((balance(left, right) - to).abs() < 1e-5, "{to}");
            assert!((left.max(right) - 0.6).abs() < 1e-5);
        }
        assert_eq!(balance(0.0, 0.0), 0.0);
    }
}
