//! The clock, the time zone, and how dates and numbers are written.

use super::{Answer, Change, Control, Done, Group, Panel, Row, Shown, helper, text};
use std::sync::OnceLock;
use velora_core::i18n::tr;
use velora_core::reg::{self, HKCU, HKLM};
use velora_core::session;
use velora_core::win::from_wide;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::*;
use windows::Win32::Security::SE_TIME_ZONE_NAME;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::*;
use windows::core::{BOOL, HSTRING, PCWSTR};

pub const PANEL: Panel = Panel {
    name: "time",
    title: ("Date and region", "Fecha y región"),
    glyph: '\u{E823}',
    words: "clock time zone date format language region currency reloj hora zona horaria formato idioma región moneda",
    read,
    change,
};

const INTERNATIONAL: &str = r"Control Panel\International";
const SERVICE: &str = r"SYSTEM\CurrentControlSet\Services\W32Time\Parameters";
const AUTOMATIC_ZONE: &str = r"SYSTEM\CurrentControlSet\Services\tzautoupdate";

fn zones() -> &'static Vec<DYNAMIC_TIME_ZONE_INFORMATION> {
    static ZONES: OnceLock<Vec<DYNAMIC_TIME_ZONE_INFORMATION>> = OnceLock::new();
    ZONES.get_or_init(|| {
        let mut all: Vec<DYNAMIC_TIME_ZONE_INFORMATION> = (0..)
            .map_while(|i| {
                let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
                (unsafe { EnumDynamicTimeZoneInformation(i, &mut zone) } == 0).then_some(zone)
            })
            .collect();
        all.sort_by_key(|z| -z.Bias);
        all
    })
}

/// Its difference with the universal time and where it is.
fn name(zone: &DYNAMIC_TIME_ZONE_INFORMATION) -> String {
    let key = from_wide(&zone.TimeZoneKeyName);
    // Windows writes the cities here, in its own language.
    let shown = reg::string(HKLM, &format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones\{key}"), "Display");
    shown.filter(|s| !s.is_empty()).unwrap_or(key)
}

/// The kinds of writing dates and numbers there are.
fn regions() -> &'static Vec<(String, String)> {
    static REGIONS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    REGIONS.get_or_init(|| {
        unsafe extern "system" fn add(name: PCWSTR, _: u32, _: windows::Win32::Foundation::LPARAM) -> BOOL {
            let name = unsafe { name.to_string() }.unwrap_or_default();
            // With a country, and not the variants for sorting.
            if name.contains('-') && !name.contains('_') {
                LIST.with_borrow_mut(|l| l.push(name));
            }
            true.into()
        }
        thread_local!(static LIST: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) });
        let _ = unsafe { EnumSystemLocalesEx(Some(add), LOCALE_WINDOWS, windows::Win32::Foundation::LPARAM(0), None) };
        let mut all: Vec<(String, String)> = LIST.take().into_iter().map(|id| (about(&id, LOCALE_SLOCALIZEDDISPLAYNAME), id)).collect();
        all.sort();
        all.into_iter().map(|(name, id)| (id, name)).collect()
    })
}

fn about(region: &str, what: u32) -> String {
    let mut buffer = [0u16; 128];
    unsafe { GetLocaleInfoEx(&HSTRING::from(region), what, Some(&mut buffer)) };
    from_wide(&buffer)
}

fn current_region() -> String {
    let mut buffer = [0u16; 85];
    unsafe { GetUserDefaultLocaleName(&mut buffer) };
    from_wide(&buffer)
}

fn own(what: u32) -> String {
    let mut buffer = [0u16; 128];
    unsafe { GetLocaleInfoEx(PCWSTR::null(), what, Some(&mut buffer)) };
    from_wide(&buffer)
}

const SHORT: [&str; 7] = ["dd/MM/yyyy", "d/M/yyyy", "MM/dd/yyyy", "M/d/yyyy", "yyyy-MM-dd", "dd-MM-yyyy", "dd.MM.yyyy"];
const HOURS: [&str; 4] = ["HH:mm", "H:mm", "hh:mm tt", "h:mm tt"];

/// Styles to choose from, each written as it would look now.
fn styles(list: &[&str], now: &str, show: impl Fn(&str) -> String) -> Control {
    let mut all: Vec<String> = list.iter().map(|s| (*s).to_owned()).collect();
    let at = all.iter().position(|s| s == now).unwrap_or_else(|| {
        all.push(now.to_owned());
        all.len() - 1
    });
    Control::Choice { options: all.iter().map(|s| show(s)).collect(), at: Some(at) }
}

fn as_date(style: &str) -> String {
    let (now, mut buffer) = (unsafe { GetLocalTime() }, [0u16; 80]);
    unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(&now), &HSTRING::from(style), Some(&mut buffer), PCWSTR::null()) };
    from_wide(&buffer)
}

fn as_time(style: &str) -> String {
    let (now, mut buffer) = (unsafe { GetLocalTime() }, [0u16; 80]);
    unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(0), Some(&now), &HSTRING::from(style), Some(&mut buffer)) };
    from_wide(&buffer)
}

fn days() -> Vec<String> {
    (0..7).map(|i| own(LOCALE_SDAYNAME1 + i)).collect()
}

fn read() -> Shown {
    let now = unsafe { GetLocalTime() };
    let by_itself = reg::string(HKLM, SERVICE, "Type").is_some_and(|t| t != "NoSync");
    let mut clock = vec![
        Row::new("now", format!("{} · {}", text::date(&now), text::time(&now)), super::buttons([tr("Set it right", "Poner en hora")])).detail(tr("Asks the clock of the Internet.", "Pregunta al reloj de Internet.")).glyph('\u{E823}'),
        Row::new("sync", tr("Keep it right on its own", "Mantenerlo en hora solo"), Control::Switch(by_itself)),
    ];
    if !by_itself {
        clock.push(Row::new("date", tr("Date", "Fecha"), Control::Field { text: format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay), hint: "2026-12-31".into() }).detail(tr("Year, month and day.", "Año, mes y día.")));
        clock.push(Row::new("hour", tr("Time", "Hora"), Control::Field { text: format!("{:02}:{:02}", now.wHour, now.wMinute), hint: "18:30".into() }));
    }
    let mut here = DYNAMIC_TIME_ZONE_INFORMATION::default();
    unsafe { GetDynamicTimeZoneInformation(&mut here) };
    let zones = zones();
    let at = zones.iter().position(|z| z.TimeZoneKeyName == here.TimeZoneKeyName);
    clock.push(Row::new("zone", tr("Time zone", "Zona horaria"), Control::Choice { options: zones.iter().map(name).collect(), at }));
    if let Some(start) = reg::dword(HKLM, AUTOMATIC_ZONE, "Start") {
        clock.push(Row::new("zone-auto", tr("Change it on its own when travelling", "Cambiarla sola al viajar"), Control::Switch(start == 3)).detail(tr("Needs location to be on.", "Necesita que la ubicación esté encendida.")));
    }
    let region = current_region();
    let regions = regions();
    let first = own(LOCALE_IFIRSTDAYOFWEEK).parse::<usize>().ok();
    let how = vec![
        Row::new("region", tr("Region", "Región"), Control::Choice { options: regions.iter().map(|(_, n)| n.clone()).collect(), at: regions.iter().position(|(id, _)| *id == region) })
            .detail(tr("Changes all of these at once.", "Cambia todo esto de una vez.")),
        Row::new("short", tr("Dates", "Fechas"), styles(&SHORT, &own(LOCALE_SSHORTDATE), as_date)),
        Row::new("hours", tr("Hours", "Horas"), styles(&HOURS, &own(LOCALE_SSHORTTIME), as_time)),
        Row::new("first", tr("The week begins on", "La semana empieza el"), Control::Choice { options: days(), at: first }),
        Row::new("measure", tr("Measures", "Medidas"), Control::Choice { options: vec![tr("Metric", "Métricas").into(), tr("American", "Americanas").into()], at: own(LOCALE_IMEASURE).parse().ok() }),
        Row::new("decimal", tr("Decimals", "Decimales"), Control::Choice { options: vec!["1.5".into(), "1,5".into()], at: Some((own(LOCALE_SDECIMAL) == ",") as usize) }),
        Row::new("money", tr("Currency", "Moneda"), Control::Field { text: own(LOCALE_SCURRENCY), hint: "€".into() }),
    ];
    vec![
        Group::new(tr("Clock", "Reloj"), clock),
        Group::new(tr("How things are written", "Cómo se escriben las cosas"), how)
            .note(tr("Programs that are open take it when they open again. Languages are in Keyboard.", "Los programas abiertos lo toman al volver a abrirse. Los idiomas están en Teclado.")),
    ]
    .into()
}

fn write(what: u32, value: &str) -> Result<(), String> {
    unsafe { SetLocaleInfoW(LOCALE_USER_DEFAULT, what, &HSTRING::from(value)) }.map_err(|e| e.message())?;
    super::tell_everyone("intl");
    Ok(())
}

/// Writes everything a region has, as the settings of Windows do.
fn use_region(region: &str) -> Result<(), String> {
    const PARTS: [(&str, u32); 16] = [
        ("sShortDate", LOCALE_SSHORTDATE), ("sLongDate", LOCALE_SLONGDATE), ("sShortTime", LOCALE_SSHORTTIME), ("sTimeFormat", LOCALE_STIMEFORMAT),
        ("sYearMonth", LOCALE_SYEARMONTH), ("iFirstDayOfWeek", LOCALE_IFIRSTDAYOFWEEK), ("iFirstWeekOfYear", LOCALE_IFIRSTWEEKOFYEAR), ("sDecimal", LOCALE_SDECIMAL),
        ("sThousand", LOCALE_STHOUSAND), ("sCurrency", LOCALE_SCURRENCY), ("sMonDecimalSep", LOCALE_SMONDECIMALSEP), ("sMonThousandSep", LOCALE_SMONTHOUSANDSEP),
        ("iMeasure", LOCALE_IMEASURE), ("s1159", LOCALE_S1159), ("s2359", LOCALE_S2359), ("sList", LOCALE_SLIST),
    ];
    reg::set_string(HKCU, INTERNATIONAL, "LocaleName", region)?;
    let id = unsafe { LocaleNameToLCID(&HSTRING::from(region), 0) };
    reg::set_string(HKCU, INTERNATIONAL, "Locale", &format!("{id:08X}"))?;
    for (name, what) in PARTS {
        reg::set_string(HKCU, INTERNATIONAL, name, &about(region, what))?;
    }
    super::tell_everyone("intl");
    Ok(())
}

/// With permission: the clock on its own, or by hand.
pub fn set_sync(on: bool) -> Result<(), String> {
    reg::set_string(HKLM, SERVICE, "Type", if on { "NTP" } else { "NoSync" })?;
    if on { sync_now() } else { Ok(()) }
}

pub fn sync_now() -> Result<(), String> {
    // It may be stopped until something needs it.
    let _ = super::output("sc.exe", &["start", "w32time"]);
    std::thread::sleep(std::time::Duration::from_millis(800));
    super::output("w32tm.exe", &["/resync", "/force"]).map(drop).ok_or(tr("The clock of the Internet did not answer.", "El reloj de Internet no contestó.").into())
}

pub fn set_zone_auto(on: bool) -> Result<(), String> {
    reg::set_dword(HKLM, AUTOMATIC_ZONE, "Start", if on { 3 } else { 4 })
}

/// A date and an hour written by hand.
pub fn parse(date: &str, hour: &str) -> Option<SYSTEMTIME> {
    let mut parts = date.trim().split('-').map(|p| p.parse::<u16>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let (h, m) = hour.trim().split_once(':')?;
    let (h, m) = (h.parse::<u16>().ok()?, m.parse::<u16>().ok()?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let good = parts.next().is_none() && (2000..=2099).contains(&year) && (1..=12).contains(&month) && (1..=days[month as usize - 1]).contains(&day) && h < 24 && m < 60;
    good.then(|| SYSTEMTIME { wYear: year, wMonth: month, wDay: day, wHour: h, wMinute: m, ..Default::default() })
}

pub fn set_clock(date: &str, hour: &str) -> Result<(), String> {
    let at = parse(date, hour).ok_or_else(odd)?;
    session::allow(windows::Win32::Security::SE_SYSTEMTIME_NAME).map_err(|e| e.message())?;
    unsafe { windows::Win32::System::SystemInformation::SetLocalTime(&at) }.map_err(|e| e.message())
}

fn odd() -> String {
    tr("That is not a date or an hour.", "Eso no es una fecha o una hora.").to_owned()
}

fn change(key: &str, change: Change) -> Answer {
    match (key, change) {
        ("now", _) => helper::quick(&["sync-clock"])?,
        ("sync", Change::Switch(on)) => helper::quick(&["automatic-clock", if on { "on" } else { "off" }])?,
        ("zone-auto", Change::Switch(on)) => helper::quick(&["automatic-zone", if on { "on" } else { "off" }])?,
        ("date" | "hour", Change::Write(text)) => {
            let now = unsafe { GetLocalTime() };
            let (date, hour) = (format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay), format!("{:02}:{:02}", now.wHour, now.wMinute));
            let (date, hour) = if key == "date" { (text, hour) } else { (date, text) };
            parse(&date, &hour).ok_or_else(odd)?;
            helper::quick(&["set-clock", &date, &hour])?;
        }
        ("zone", Change::Choose(i)) => {
            if let Some(zone) = zones().get(i) {
                session::allow(SE_TIME_ZONE_NAME).map_err(|e| e.message())?;
                unsafe { SetDynamicTimeZoneInformation(zone) }.map_err(|e| e.message())?;
                super::tell_everyone("intl");
            }
        }
        ("region", Change::Choose(i)) => {
            if let Some((id, _)) = regions().get(i) {
                use_region(id)?;
            }
        }
        ("short", Change::Choose(i)) => SHORT.get(i).map_or(Ok(()), |s| write(LOCALE_SSHORTDATE, s))?,
        ("hours", Change::Choose(i)) => {
            if let Some(style) = HOURS.get(i) {
                write(LOCALE_SSHORTTIME, style)?;
                write(LOCALE_STIMEFORMAT, &style.replace("mm", "mm:ss"))?;
            }
        }
        ("first", Change::Choose(i)) => write(LOCALE_IFIRSTDAYOFWEEK, &i.to_string())?,
        ("measure", Change::Choose(i)) => write(LOCALE_IMEASURE, &i.to_string())?,
        ("decimal", Change::Choose(i)) => {
            let (point, thousand) = if i == 0 { (".", ",") } else { (",", ".") };
            write(LOCALE_SDECIMAL, point)?;
            write(LOCALE_STHOUSAND, thousand)?;
        }
        ("money", Change::Write(text)) if !text.is_empty() => write(LOCALE_SCURRENCY, &text.chars().take(12).collect::<String>())?,
        _ => {}
    }
    Ok(Done::Well)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn only_moments_that_exist_are_accepted() {
        let at = parse("2028-02-29", "23:59").unwrap();
        assert_eq!((at.wYear, at.wMonth, at.wDay, at.wHour, at.wMinute), (2028, 2, 29, 23, 59));
        for (date, hour) in [("2027-02-29", "10:00"), ("2027-13-01", "10:00"), ("27-1-1", "10:00"), ("2027-01-01", "24:00"), ("2027-01-01", "9"), ("", ""), ("2027-01-01-01", "10:00")] {
            assert!(parse(date, hour).is_none(), "{date} {hour}");
        }
    }
}
