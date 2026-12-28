//! Recently used applications and documents.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use velora_core::{components, log};
use velora_core::shell::Pidl;
use velora_core::tasks::package_aumid;
use velora_core::win::{process_path, window_pid};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::FOLDERID_Recent;

const LIMIT: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    /// What to open, and where the icon comes from.
    pub target: String,
}

/// Applications the user has worked with, most recent first. Kept by Velora, because Windows only notes down
/// what its own desktop starts.
pub struct Recent {
    apps: RefCell<Vec<Entry>>,
    /// Documents older than this were cleared from the menu, in seconds since 1970.
    cleared: Cell<u64>,
}

fn file() -> std::path::PathBuf {
    log::data_dir().join("recent-apps.tsv")
}

/// Moves an entry to the front, adding it if it is new.
fn promote(list: &mut Vec<Entry>, entry: Entry) {
    list.retain(|e| !e.target.eq_ignore_ascii_case(&entry.target));
    list.insert(0, entry);
    list.truncate(LIMIT);
}

impl Recent {
    pub fn load() -> Self {
        let mut apps = Vec::new();
        let mut cleared = 0;
        for line in std::fs::read_to_string(file()).unwrap_or_default().lines() {
            match line.split('\t').collect::<Vec<_>>()[..] {
                ["cleared", time] => cleared = time.parse().unwrap_or(0),
                ["app", name, target] => apps.push(Entry { name: name.into(), target: components::here(target) }),
                _ => {}
            }
        }
        Self { apps: RefCell::new(apps), cleared: Cell::new(cleared) }
    }

    fn save(&self) {
        let mut text = format!("cleared\t{}\n", self.cleared.get());
        for app in self.apps.borrow().iter() {
            text += &format!("app\t{}\t{}\n", app.name, app.target);
        }
        if let Err(e) = std::fs::write(file(), text) {
            log!("save recent applications: {e}");
        }
    }

    /// Notes down that an application came to the front.
    pub fn touch(&self, hwnd: HWND, name: &str) {
        let pid = window_pid(hwnd);
        let Some(path) = process_path(pid) else { return };
        let program = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        // Parts of the desktop rather than something the user would go back to.
        let own = program.starts_with("velora-") && !components::is_application(&program);
        if own || name.is_empty() || matches!(program.as_str(), "explorer.exe" | "applicationframehost.exe") {
            return;
        }
        // Packaged programs refuse to start from their file.
        let target = match package_aumid(pid) {
            Some(aumid) => format!(r"shell:AppsFolder\{aumid}"),
            None => path.to_string_lossy().into_owned(),
        };
        if self.apps.borrow().first().is_some_and(|e| e.target.eq_ignore_ascii_case(&target)) {
            return;
        }
        promote(&mut self.apps.borrow_mut(), Entry { name: name.to_owned(), target });
        self.save();
    }

    pub fn apps(&self) -> Vec<Entry> {
        let there = |e: &Entry| e.target.starts_with("shell:") || Path::new(&e.target).exists();
        self.apps.borrow().iter().filter(|e| there(e)).cloned().collect()
    }

    /// What Windows remembers as recently opened, whichever program opened it.
    pub fn documents(&self) -> Vec<Entry> {
        let Some(folder) = Pidl::known(&FOLDERID_Recent).ok().and_then(|p| p.path()) else { return Vec::new() };
        let since = UNIX_EPOCH + Duration::from_secs(self.cleared.get());
        let mut found: Vec<(SystemTime, Entry)> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let link = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"));
                let time = e.metadata().ok()?.modified().ok()?;
                let name = path.file_stem()?.to_string_lossy().into_owned();
                // Links to web addresses and settings pages have odd names and no use here.
                let useful = link && time > since && !name.contains("--") && !name.starts_with("ms-");
                useful.then(|| (time, Entry { name, target: path.to_string_lossy().into_owned() }))
            })
            .collect();
        found.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
        found.into_iter().take(LIMIT).map(|(_, entry)| entry).collect()
    }

    /// Empties the menu. Windows' own list, which other programs use, stays as it is.
    pub fn clear(&self) {
        self.apps.borrow_mut().clear();
        self.cleared.set(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: usize) -> Entry {
        Entry { name: format!("App {n}"), target: format!(r"C:\app{n}.exe") }
    }

    #[test]
    fn the_latest_comes_first_without_repeating() {
        let mut list = Vec::new();
        (0..14).for_each(|n| promote(&mut list, entry(n)));
        assert_eq!((list.len(), &list[0]), (LIMIT, &entry(13)));
        promote(&mut list, Entry { target: r"c:\APP9.exe".into(), ..entry(9) });
        assert_eq!(list.len(), LIMIT);
        assert_eq!(list.iter().filter(|e| e.name == "App 9").count(), 1);
        assert_eq!(list[0].name, "App 9");
    }
}
