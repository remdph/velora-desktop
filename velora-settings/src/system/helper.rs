//! What only an administrator may do. This same program is started again with permission, does one thing from a short
//! list, and tells how it goes through a pipe.

use super::{accounts, apps, network, power, security, time, updates};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::time::Duration;
use velora_core::i18n::tr;
use velora_core::reg::{self, HKLM};
use velora_core::{log, process};
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_NOWAIT, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, SetNamedPipeHandleState};
use windows::Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, SetComputerNameExW};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::HSTRING;

/// The first argument of the program that runs with permission.
pub const FLAG: &str = "--elevated";

/// Where Windows keeps what the user chooses about its updates.
pub const UPDATE_SETTINGS: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";

/// Asks for permission and waits until it is done. `heard` gets how much is done, from 0 to 1, and what is going on.
pub fn run(words: &[&str], mut heard: impl FnMut(Option<f32>, &str)) -> Result<(), String> {
    let text = |e: windows::core::Error| e.message();
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let name = format!(r"\\.\pipe\Velora.Settings.{}.{now:x}", std::process::id());
    let pipe = unsafe {
        let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS;
        CreateNamedPipeW(&HSTRING::from(&name), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, mode, 1, 0, 4096, 0, None)
    };
    if pipe.is_invalid() {
        return Err(text(windows::core::Error::from_thread()));
    }
    let owned = unsafe { OwnedHandle::from_raw_handle(pipe.0) };
    let arguments: Vec<String> = [FLAG, &name].iter().chain(words).map(|w| format!("\"{}\"", w.replace('"', ""))).collect();
    let helper = process::start_as_administrator(&own.to_string_lossy(), &arguments.join(" "))
        .ok_or_else(|| tr("Windows needs permission to do this.", "Windows necesita permiso para hacer esto.").to_owned())?;
    // Until it connects, or closes without having done it.
    loop {
        let arrived = unsafe { ConnectNamedPipe(pipe, None) }.is_ok() || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if arrived {
            break;
        }
        if unsafe { WaitForSingleObject(helper.0, 30) } != WAIT_TIMEOUT {
            return Err(tr("It closed before finishing.", "Se cerró antes de terminar.").into());
        }
    }
    unsafe { SetNamedPipeHandleState(pipe, Some(&(PIPE_READMODE_BYTE | PIPE_WAIT)), None, None) }.map_err(text)?;
    let mut end = Err(tr("It closed before finishing.", "Se cerró antes de terminar.").to_owned());
    for line in BufReader::new(std::fs::File::from(owned)).lines().map_while(Result::ok) {
        match line.split_once(' ').unwrap_or((&line, "")) {
            ("done", _) => end = Ok(()),
            ("failed", why) => end = Err(why.to_owned()),
            ("at", rest) => {
                let (at, what) = rest.split_once(' ').unwrap_or((rest, ""));
                heard(at.parse().ok(), what);
            }
            _ => {}
        }
    }
    end
}

/// The same, for what takes no time.
pub fn quick(words: &[&str]) -> Result<(), String> {
    run(words, |_, _| {})
}

/// The body of the program that runs with permission.
pub fn serve(mut words: impl Iterator<Item = String>) {
    let Some(name) = words.next().filter(|n| n.starts_with(r"\\.\pipe\Velora.Settings.")) else { return };
    let Ok(pipe) = std::fs::OpenOptions::new().write(true).open(&name) else { return };
    let words: Vec<String> = words.collect();
    let tell = |line: String| {
        let _ = writeln!(&pipe, "{}", line.replace(['\r', '\n'], " "));
    };
    let result = perform(&words.iter().map(String::as_str).collect::<Vec<_>>(), &mut |at, what| {
        tell(format!("at {} {what}", at.map_or("-".into(), |a: f32| format!("{a:.3}"))));
    });
    tell(match result {
        Ok(()) => "done".into(),
        Err(why) => {
            log!("elevated {words:?}: {why}");
            format!("failed {why}")
        }
    });
    // Until the other side has read it: it may not even have seen this one come.
    let _ = pipe.sync_all();
}

type Tell<'a> = &'a mut dyn FnMut(Option<f32>, &str);

fn number<T: std::str::FromStr>(text: &str) -> Result<T, String> {
    text.parse().map_err(|_| format!("not a number: {text}"))
}

/// Everything it knows how to do. Each value is checked here: whoever started this had less rights.
fn perform(words: &[&str], tell: Tell) -> Result<(), String> {
    match words {
        ["install-updates", ids @ ..] if !ids.is_empty() && ids.iter().all(|i| updates::is_id(i)) => updates::install(ids, tell),
        ["pause-updates", days] => {
            let days = number::<u32>(days)?.min(35);
            updates::pause(days)
        }
        ["active-hours", from, to] => {
            let (from, to) = (number::<u32>(from)?, number::<u32>(to)?);
            if from > 23 || to > 23 || from == to {
                return Err("out of range".into());
            }
            reg::set_dword(HKLM, UPDATE_SETTINGS, "ActiveHoursStart", from)?;
            reg::set_dword(HKLM, UPDATE_SETTINGS, "ActiveHoursEnd", to)?;
            // Otherwise Windows works them out on its own.
            reg::set_dword(HKLM, UPDATE_SETTINGS, "SmartActiveHoursState", 0)
        }
        ["microsoft-products", on @ ("on" | "off")] => updates::other_products(*on == "on"),
        ["network", id, how @ ("private" | "public")] if updates::is_id(id) => {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            network::set_private(id, *how == "private")
        }
        ["sync-clock"] => time::sync_now(),
        ["automatic-clock", on @ ("on" | "off")] => time::set_sync(*on == "on"),
        ["automatic-zone", on @ ("on" | "off")] => time::set_zone_auto(*on == "on"),
        ["set-clock", date, hour] => time::set_clock(date, hour),
        ["ask-password", on @ ("on" | "off")] => power::set_asks_password(*on == "on"),
        ["allow", what] => security::open_to_all(what),
        ["starter", key, on @ ("on" | "off")] => apps::set_starter(key, *on == "on"),
        ["add-user", name] if accounts::is_name(name) => accounts::add(name),
        ["remove-user", name] if accounts::is_name(name) => accounts::remove(name),
        ["admin-user", name] if accounts::is_name(name) => accounts::set_admin(name, true),
        ["standard-user", name] if accounts::is_name(name) => accounts::set_admin(name, false),
        ["rename-computer", name] if is_computer_name(name) => {
            unsafe { SetComputerNameExW(ComputerNamePhysicalDnsHostname, &HSTRING::from(*name)) }.map_err(|e| e.message())
        }
        _ => Err(format!("unknown: {words:?}")),
    }
}

/// Letters, digits and hyphens, not only digits, and at most fifteen.
pub fn is_computer_name(name: &str) -> bool {
    let shape = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !name.starts_with('-') && !name.ends_with('-');
    shape && (1..=15).contains(&name.len()) && !name.chars().all(|c| c.is_ascii_digit())
}

/// Waits without taking the processor.
pub fn rest() {
    std::thread::sleep(Duration::from_millis(250));
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_on_the_list_is_done() {
        let mut quiet = |_: Option<f32>, _: &str| {};
        for words in [&["format", "c:"][..], &["install-updates"], &["install-updates", "x' or 1=1"], &["active-hours", "8", "24"], &["active-hours", "9", "9"], &["rename-computer", "a b"], &[]] {
            assert!(perform(words, &mut quiet).is_err(), "{words:?}");
        }
    }

    #[test]
    fn names_of_computers() {
        assert!(is_computer_name("OFFICE-PC1") && is_computer_name("a"));
        for name in ["", "-a", "a-", "123", "with space", "ñandú", "sixteen-letters0"] {
            assert!(!is_computer_name(name), "{name}");
        }
    }
}
