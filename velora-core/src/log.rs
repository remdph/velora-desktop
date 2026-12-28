//! Append-only log file. A shell has no console, so this is the only trace it leaves.

use std::{fs, io::Write, path::PathBuf, sync::OnceLock};
use windows::Win32::System::SystemInformation::GetLocalTime;

static COMPONENT: OnceLock<&'static str> = OnceLock::new();

/// `%LOCALAPPDATA%\Velora`, created on first use. Debug builds keep their own, so that trying things out
/// never touches the user's settings.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join(if cfg!(debug_assertions) { "Velora Dev" } else { "Velora" });
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn init(component: &'static str) {
    let _ = COMPONENT.set(component);
    std::panic::set_hook(Box::new(|info| write(&format!("PANIC {info}"))));
}

pub fn write(message: &str) {
    let path = data_dir().join(format!("{}.log", COMPONENT.get().unwrap_or(&"velora")));
    if fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = fs::rename(&path, path.with_extension("old.log"));
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = unsafe { GetLocalTime() };
        // One write per line, because several processes share the file.
        let line = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} [{}] {message}\n",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, std::process::id()
        );
        let _ = file.write_all(line.as_bytes());
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
