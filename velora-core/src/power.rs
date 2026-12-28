//! The battery, how much the computer saves, and the light of the screen of a portable one.

use crate::win::from_wide;
use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::*;
use windows::core::GUID;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub plugged: bool,
    pub charging: bool,
    /// Seconds until it is empty, or full while it charges. Windows does not know it at first.
    pub seconds: Option<u32>,
    /// What goes in or out of it, in milliwatts.
    pub rate: Option<u32>,
}

/// `None` without a battery.
pub fn battery() -> Option<Battery> {
    // To see how it looks in a computer without one, a file with its percentage, plugged, seconds and milliwatts.
    if cfg!(debug_assertions)
        && let Ok(text) = std::fs::read_to_string(crate::log::data_dir().join("battery.txt"))
    {
        let n: Vec<u32> = text.split(',').filter_map(|n| n.trim().parse().ok()).collect();
        let [percent, plugged, seconds, rate] = n[..] else { return None };
        let some = |n: u32| (n > 0).then_some(n);
        return Some(Battery { percent: percent as u8, plugged: plugged == 1, charging: plugged == 1 && percent < 100, seconds: some(seconds), rate: some(rate) });
    }
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    if status.BatteryFlag == UNKNOWN || status.BatteryFlag & NO_BATTERY != 0 || status.BatteryLifePercent == UNKNOWN {
        return None;
    }
    let mut state = SYSTEM_BATTERY_STATE::default();
    let size = size_of::<SYSTEM_BATTERY_STATE>() as u32;
    let _ = unsafe { CallNtPowerInformation(SystemBatteryState, None, 0, Some((&raw mut state).cast()), size) };
    Some(read(&status, &state))
}

fn read(status: &SYSTEM_POWER_STATUS, state: &SYSTEM_BATTERY_STATE) -> Battery {
    // It is negative while it goes down.
    let rate = Some(state.Rate as i32).filter(|r| *r != 0 && *r != i32::MIN).map(i32::unsigned_abs);
    let charging = state.Charging != 0;
    let seconds = if charging {
        let missing = state.MaxCapacity.saturating_sub(state.RemainingCapacity) as u64;
        rate.filter(|_| missing > 0).map(|r| (missing * 3600 / r as u64) as u32)
    } else if status.ACLineStatus == 1 {
        None
    } else {
        Some(status.BatteryLifeTime).filter(|s| *s != u32::MAX)
    };
    Battery {
        percent: status.BatteryLifePercent.min(100),
        plugged: status.ACLineStatus == 1,
        charging,
        // More than two days is a guess that means nothing.
        seconds: seconds.filter(|s| (60..48 * 3600).contains(s)),
        rate,
    }
}

// Plans.

/// The plan in use.
pub fn active() -> Option<GUID> {
    let mut raw: *mut GUID = std::ptr::null_mut();
    unsafe {
        if PowerGetActiveScheme(None, &mut raw) != ERROR_SUCCESS || raw.is_null() {
            return None;
        }
        let scheme = *raw;
        LocalFree(Some(HLOCAL(raw.cast::<c_void>())));
        Some(scheme)
    }
}

/// Every plan, with its name.
pub fn schemes() -> Vec<(GUID, String)> {
    let mut found = Vec::new();
    for i in 0.. {
        let (mut id, mut size) = (GUID::zeroed(), size_of::<GUID>() as u32);
        let read = unsafe { PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some((&raw mut id).cast()), &mut size) };
        if read != ERROR_SUCCESS {
            break;
        }
        let mut name = [0u16; 256];
        let mut length = size_of_val(&name) as u32;
        let _ = unsafe { PowerReadFriendlyName(None, Some(&id), None, None, Some(name.as_mut_ptr().cast()), &mut length) };
        found.push((id, from_wide(&name)));
    }
    found
}

pub fn set_active(plan: &GUID) -> bool {
    unsafe { PowerSetActiveScheme(None, Some(plan)) == ERROR_SUCCESS }
}

/// The plan every computer comes with. The modes below only change this one.
pub const BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);

/// How much the computer saves inside its plan, as the battery of Windows offers it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Saving,
    Balanced,
    Fast,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Saving, Self::Balanced, Self::Fast];

    fn id(self) -> GUID {
        match self {
            Self::Saving => GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a),
            Self::Balanced => GUID::zeroed(),
            Self::Fast => GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238),
        }
    }
}

// Windows does not describe these two. Its own settings use them.
windows_core::link!("powrprof.dll" "system" fn PowerGetEffectiveOverlayScheme(mode: *mut GUID) -> u32);
windows_core::link!("powrprof.dll" "system" fn PowerSetActiveOverlayScheme(mode: GUID) -> u32);

/// `None` with a plan that has no modes.
pub fn mode() -> Option<Mode> {
    if active() != Some(BALANCED) {
        return None;
    }
    let mut now = GUID::zeroed();
    if unsafe { PowerGetEffectiveOverlayScheme(&mut now) } != 0 {
        return None;
    }
    // There is a fourth one between the last two, which Windows 11 does not offer any more.
    Some(Mode::ALL.into_iter().find(|m| m.id() == now).unwrap_or(Mode::Fast))
}

pub fn set_mode(mode: Mode) -> bool {
    unsafe { PowerSetActiveOverlayScheme(mode.id()) == 0 }
}

// The light of the screen of a portable computer, which answers to its driver.

const LCD: &str = r"\\.\LCD";
const IOCTL_LEVELS: u32 = 0x0023_0494;
const IOCTL_LIGHT: u32 = 0x0023_0498;
const IOCTL_SET_LIGHT: u32 = 0x0023_049C;

fn lcd() -> Option<std::fs::File> {
    std::fs::OpenOptions::new().read(true).write(true).open(LCD).ok()
}

fn ask_lcd(file: &std::fs::File, code: u32, input: &[u8], output: &mut [u8]) -> Option<usize> {
    let mut used = 0;
    let (from, to) = ((!input.is_empty()).then_some(input.as_ptr().cast()), (!output.is_empty()).then_some(output.as_mut_ptr().cast()));
    unsafe { DeviceIoControl(HANDLE(file.as_raw_handle()), code, from, input.len() as u32, to, output.len() as u32, Some(&mut used), None) }.ok()?;
    Some(used as usize)
}

/// From 0 to 1. `None` when there is no such screen.
pub fn screen_light() -> Option<f32> {
    let mut state = [0u8; 3];
    ask_lcd(&lcd()?, IOCTL_LIGHT, &[], &mut state)?;
    // First where it takes it from, and then the value plugged in and on battery.
    Some(if state[0] & 1 != 0 { state[1] } else { state[2] } as f32 / 100.0)
}

pub fn set_screen_light(at: f32) -> bool {
    let Some(file) = lcd() else { return false };
    let mut levels = [0u8; 256];
    let Some(count) = ask_lcd(&file, IOCTL_LEVELS, &[], &mut levels) else { return false };
    let wanted = (at * 100.0).round() as i32;
    let Some(level) = levels[..count].iter().min_by_key(|l| (**l as i32 - wanted).abs()) else { return false };
    ask_lcd(&file, IOCTL_SET_LIGHT, &[3, *level, *level], &mut []).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(percent: u8, plugged: u8, seconds: u32) -> SYSTEM_POWER_STATUS {
        SYSTEM_POWER_STATUS { ACLineStatus: plugged, BatteryLifePercent: percent, BatteryLifeTime: seconds, ..Default::default() }
    }

    #[test]
    fn a_battery_says_how_long_is_left() {
        // Going down: Windows says the time, and the rate is negative.
        let state = SYSTEM_BATTERY_STATE { Discharging: 1, MaxCapacity: 50_000, RemainingCapacity: 40_000, Rate: (-12_500i32) as u32, ..Default::default() };
        let b = read(&status(80, 0, 11_520), &state);
        assert_eq!((b.charging, b.seconds, b.rate), (false, Some(11_520), Some(12_500)));
        // Charging: ten watts-hour are missing, at twenty watts.
        let state = SYSTEM_BATTERY_STATE { Charging: 1, MaxCapacity: 50_000, RemainingCapacity: 40_000, Rate: 20_000, ..Default::default() };
        assert_eq!(read(&status(80, 1, u32::MAX), &state).seconds, Some(1_800));
        // Full, and one that does not say anything yet.
        let full = SYSTEM_BATTERY_STATE { MaxCapacity: 50_000, RemainingCapacity: 50_000, ..Default::default() };
        assert_eq!(read(&status(100, 1, u32::MAX), &full), Battery { percent: 100, plugged: true, ..Default::default() });
        let silent = SYSTEM_BATTERY_STATE { Discharging: 1, Rate: i32::MIN as u32, ..Default::default() };
        assert_eq!(read(&status(50, 0, u32::MAX), &silent), Battery { percent: 50, ..Default::default() });
    }

    /// Only reads.
    #[test]
    fn this_computer_has_a_plan() {
        let plans = schemes();
        assert!(active().is_some_and(|a| plans.iter().any(|(id, name)| *id == a && !name.is_empty())), "{plans:?}");
        println!("{:?} {:?} {:?}", mode(), battery(), screen_light());
    }
}
