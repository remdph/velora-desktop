//! The folders at hand in the navigation pane.
//!
//! They are those of the quick access of Windows until the user changes something here. From then on Velora has its own
//! list, where each one stays in the place it was given.

use crate::model;
use std::path::PathBuf;
use std::sync::OnceLock;
use velora_core::log;
use velora_core::shell::Pidl;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, PostMessageW, RegisterWindowMessageW};
use windows::core::{PCWSTR, w};

fn file() -> PathBuf {
    log::data_dir().join("files-pins.txt")
}

/// The list of the user, one name on each line. `None` while there is not one.
pub fn own() -> Option<Vec<String>> {
    let text = std::fs::read_to_string(file()).ok()?;
    Some(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect())
}

fn of_windows() -> Vec<String> {
    let pinned = model::pinned_folders();
    if !pinned.is_empty() {
        return pinned.iter().map(Pidl::parsing_name).collect();
    }
    let usual = [FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Documents, FOLDERID_Pictures, FOLDERID_Music, FOLDERID_Videos];
    usual.iter().filter_map(|id| Pidl::known(id).ok()).map(|p| p.parsing_name()).collect()
}

/// What [`Pidl::parse`] needs for each one, in order. Some may not be there now, such as those of a removed drive.
pub fn names() -> Vec<String> {
    own().unwrap_or_else(of_windows)
}

fn is_same(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').to_lowercase() == b.trim_end_matches('\\').to_lowercase()
}

pub fn has_all(wanted: &[String]) -> bool {
    let names = names();
    wanted.iter().all(|w| names.iter().any(|n| is_same(n, w)))
}

/// The list with the new ones before another, or at the end. One that was already there moves.
fn placed(list: Vec<String>, new: &[String], before: Option<&str>) -> Vec<String> {
    let is_new = |name: &str| new.iter().any(|n| is_same(n, name));
    // What it goes before may be one of those that move.
    let from = before.and_then(|b| list.iter().position(|n| is_same(n, b))).unwrap_or(list.len());
    let next = list[from..].iter().find(|n| !is_new(n)).cloned();
    let mut out: Vec<String> = list.into_iter().filter(|n| !is_new(n)).collect();
    let at = next.and_then(|n| out.iter().position(|o| *o == n)).unwrap_or(out.len());
    out.splice(at..at, new.iter().cloned());
    out
}

pub fn add(new: &[String], before: Option<&str>) {
    save(&placed(names(), new, before));
}

pub fn remove(gone: &[String]) {
    let left: Vec<String> = names().into_iter().filter(|n| !gone.iter().any(|g| is_same(g, n))).collect();
    save(&left);
}

fn save(list: &[String]) {
    if let Err(e) = std::fs::write(file(), list.join("\n")) {
        log!("pinned folders: {e}");
    }
}

/// Sent to every window of Velora Files when the list changes.
pub fn changed_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("Velora.Files.Pins")) })
}

pub fn announce(class: PCWSTR) {
    let mut last = None;
    while let Some(next) = unsafe { FindWindowExW(None, last, class, None) }.ok().filter(|h| !h.is_invalid()) {
        let _ = unsafe { PostMessageW(Some(next), changed_message(), WPARAM(0), LPARAM(0)) };
        last = Some(next);
    }
}

#[cfg(test)]
mod tests {
    use super::placed;

    fn list(names: &str) -> Vec<String> {
        names.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn each_one_goes_where_it_is_dropped() {
        let go = |new: &str, before: Option<&str>| placed(list("a b c"), &list(new), before).join(" ");
        assert_eq!(go("x", None), "a b c x");
        assert_eq!(go("x y", Some("a")), "x y a b c");
        assert_eq!(go("x", Some("c")), "a b x c");
        // Something that is not there any more.
        assert_eq!(go("x", Some("z")), "a b c x");
    }

    #[test]
    fn one_that_was_already_there_moves() {
        let go = |new: &str, before: Option<&str>| placed(list("a b c"), &list(new), before).join(" ");
        assert_eq!(go("c", Some("a")), "c a b");
        assert_eq!(go("a", None), "b c a");
        // To where it was, before itself or before the next one.
        assert_eq!(go("b", Some("b")), "a b c");
        assert_eq!(go("b", Some("c")), "a b c");
        assert_eq!(go("A b", Some("a")), "A b c");
    }
}
