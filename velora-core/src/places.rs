//! Folders for what the user makes, and names that are not taken.

use crate::i18n::tr;
use crate::win::take_pwstr;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Shell::{KF_FLAG_CREATE, SHGetKnownFolderPath};
use windows::core::GUID;

/// A folder of the user that Windows knows, wherever it was moved.
pub fn known(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_CREATE, None).ok().map(|p| PathBuf::from(take_pwstr(p))) }
}

/// A folder the user wrote, with the variables of Windows in it.
pub fn written(text: &str) -> Option<PathBuf> {
    let text = text.trim().trim_matches('"');
    let mut out = String::new();
    let mut parts = text.split('%');
    out.push_str(parts.next()?);
    while let Some(name) = parts.next() {
        match (std::env::var(name), parts.next()) {
            (Ok(value), Some(rest)) => out += &(value + rest),
            (_, rest) => out += &format!("%{name}{}", rest.map_or(String::new(), |r| format!("%{r}"))),
        }
    }
    let path = PathBuf::from(out);
    path.is_absolute().then_some(path)
}

/// A file that is not there yet.
pub fn free(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let name = if name.is_empty() { tr("Capture", "Captura") } else { name };
    let numbered = |n: u32| folder.join(if n == 1 { format!("{name}.{extension}") } else { format!("{name} ({n}).{extension}") });
    (1..10_000).map(numbered).find(|p| !p.exists()).unwrap_or_else(|| numbered(10_000))
}
