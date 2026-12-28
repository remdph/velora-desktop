//! How dates and sizes are read.

use velora_core::i18n::tr;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::System::Variant::VariantTimeToSystemTime;
use windows::core::{BSTR, HSTRING, PCWSTR};

fn formatted(run: impl Fn(Option<&mut [u16]>) -> i32) -> String {
    let mut buffer = [0u16; 80];
    let length = run(Some(&mut buffer)).max(1) as usize;
    String::from_utf16_lossy(&buffer[..length - 1])
}

pub fn date(at: &SYSTEMTIME) -> String {
    formatted(|b| unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(at), PCWSTR::null(), b, PCWSTR::null()) })
}

pub fn time(at: &SYSTEMTIME) -> String {
    formatted(|b| unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(at), PCWSTR::null(), b) })
}

/// A moment as the user says it: today, at some time, or the day.
pub fn moment(at: &SYSTEMTIME) -> String {
    let now = unsafe { GetLocalTime() };
    let same = (now.wYear, now.wMonth, now.wDay) == (at.wYear, at.wMonth, at.wDay);
    if same { format!("{} {}", tr("today at", "hoy a las"), time(at)) } else { format!("{} {}", date(at), time(at)) }
}

/// From the dates of automation, in universal time. Zero is no date.
pub fn from_automation(at: f64) -> Option<SYSTEMTIME> {
    if at < 1.0 {
        return None;
    }
    let (mut universal, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if VariantTimeToSystemTime(at, &mut universal) == 0 {
            return None;
        }
        SystemTimeToTzSpecificLocalTime(None, &universal, &mut local).ok()?;
    }
    Some(local)
}

/// The present in universal time, some days later, as Windows writes it in its registry.
pub fn universal(days: i64) -> String {
    let now = unsafe { GetSystemTimeAsFileTime() };
    let ticks = ((now.dwHighDateTime as u64) << 32 | now.dwLowDateTime as u64) as i64 + days * 864_000_000_000;
    let later = FILETIME { dwHighDateTime: (ticks >> 32) as u32, dwLowDateTime: ticks as u32 };
    let mut at = SYSTEMTIME::default();
    let _ = unsafe { FileTimeToSystemTime(&later, &mut at) };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", at.wYear, at.wMonth, at.wDay, at.wHour, at.wMinute, at.wSecond)
}

pub fn size(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (bytes, 0);
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit > 1 && value < 10.0 { format!("{value:.1} {}", UNITS[unit]) } else { format!("{value:.0} {}", UNITS[unit]) }
}

pub fn plain(text: BSTR) -> String {
    String::from_utf16_lossy(&text)
}

pub fn word(text: &HSTRING) -> String {
    String::from_utf16_lossy(text)
}

/// One or several of something.
pub fn count(n: usize, one: &str, several: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {several}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        assert_eq!([0.0, 900.0, 1536.0, 5.5e6, 3.2e9, 8e12].map(size), ["0 B", "900 B", "2 KB", "5.2 MB", "3.0 GB", "7.3 TB"]);
    }

    #[test]
    fn dates_of_automation() {
        assert!(from_automation(0.0).is_none());
        let at = from_automation(46_000.5).unwrap();
        assert_eq!((at.wYear, at.wMonth), (2025, 12));
        assert!(!date(&at).is_empty() && !time(&at).is_empty());
    }
}
