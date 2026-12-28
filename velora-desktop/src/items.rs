//! Desktop items: enumeration through the shell namespace, icons and saved positions.

use std::collections::HashMap;
use velora_core::gfx::{Bitmap, Pixels, TextLayout};
use velora_core::config::DesktopOptions;
use velora_core::log;
use velora_core::reg::{self, HKCU};
use velora_core::shell::Pidl;
use velora_core::win::take_pwstr;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::SystemServices::*;
use windows::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, Result};

pub struct Item {
    pub pidl: Pidl,
    pub name: String,
    /// Full path, or `::{GUID}` for virtual items such as the Recycle Bin.
    pub key: String,
    pub link: bool,
    pub folder: bool,
    pub hidden: bool,
    pub drop_target: bool,
    pub cell: (i32, i32),
    pub selected: bool,
    pub pixels: Option<Pixels>,
    pub bitmap: Option<Bitmap>,
    /// Label clipped to two lines, and in full for the selected state.
    pub label: Option<(TextLayout, TextLayout)>,
}

const RECYCLE_BIN: &str = "{645FF040-5081-101B-9F08-00AA002F954E}";

/// Virtual desktop icons and whether Windows hides them by default.
const VIRTUAL: [(&str, bool); 4] = [
    ("{20D04FE0-3AEA-1069-A2D8-08002B30309D}", true),  // This PC
    ("{59031A47-3F72-44A7-89C5-5595FE6B30EE}", true),  // User folder
    ("{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}", true),  // Network
    ("{5399E694-6CE5-4D6C-8FCE-1D8870FDCBA0}", true),  // Control Panel
];

fn virtual_visible(guid: &str, recycle_bin: bool) -> bool {
    // The Recycle Bin lives in the dock; showing it here too is up to Velora's own settings.
    if guid.eq_ignore_ascii_case(RECYCLE_BIN) {
        return recycle_bin;
    }
    let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel";
    match reg::dword(HKCU, key, guid) {
        Some(hidden) => hidden == 0,
        None => VIRTUAL.iter().any(|(known, hidden)| known.eq_ignore_ascii_case(guid) && !hidden),
    }
}

pub fn desktop_folder() -> Result<IShellFolder> {
    unsafe { SHGetDesktopFolder() }
}

/// The user's desktop directory followed by the one shared by all users.
pub fn desktop_dirs() -> Vec<String> {
    [FOLDERID_Desktop, FOLDERID_PublicDesktop]
        .iter()
        .filter_map(|id| unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok())
        .map(take_pwstr)
        .collect()
}

fn same_dir(path: &str, dir: &str) -> bool {
    path.rsplit_once('\\').is_some_and(|(parent, _)| parent.to_lowercase() == dir.trim_end_matches('\\').to_lowercase())
}

/// Everything Explorer would show on the desktop, in its default order.
pub fn enumerate(options: &DesktopOptions) -> Result<Vec<Item>> {
    if !options.icons {
        return Ok(Vec::new());
    }
    const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    let show_hidden = reg::dword(HKCU, ADVANCED, "Hidden") == Some(1);
    let dirs = desktop_dirs();
    let mut flags = SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0;
    if show_hidden {
        flags |= SHCONTF_INCLUDEHIDDEN.0;
    }
    let mut items = Vec::new();
    unsafe {
        let folder = desktop_folder()?;
        let mut list = None;
        folder.EnumObjects(HWND::default(), flags as u32, &mut list).ok()?;
        let Some(list) = list else { return Ok(items) };
        loop {
            let mut next = [std::ptr::null_mut()];
            let mut fetched = 0;
            if list.Next(&mut next, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            match describe(Pidl::from_raw(next[0]), &dirs, options.recycle_bin) {
                Ok(Some(item)) => items.push(item),
                Ok(None) => {}
                Err(e) => log!("desktop item skipped: {e}"),
            }
        }
    }
    items.sort_by(|a, b| {
        let rank = |i: &Item| (!i.key.starts_with("::"), !i.folder);
        rank(a).cmp(&rank(b)).then_with(|| {
            unsafe { StrCmpLogicalW(&HSTRING::from(&a.name), &HSTRING::from(&b.name)) }.cmp(&0)
        })
    });
    Ok(items)
}

fn describe(pidl: Pidl, dirs: &[String], recycle_bin: bool) -> Result<Option<Item>> {
    unsafe {
        let item = pidl.item()?;
        let key = take_pwstr(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?);
        let shown = match key.strip_prefix("::") {
            Some(guid) => virtual_visible(guid, recycle_bin),
            None => dirs.iter().any(|dir| same_dir(&key, dir)),
        };
        if !shown {
            return Ok(None);
        }
        let mask = SFGAO_LINK | SFGAO_FOLDER | SFGAO_HIDDEN | SFGAO_DROPTARGET;
        let attributes = item.GetAttributes(mask)?;
        Ok(Some(Item {
            name: take_pwstr(item.GetDisplayName(SIGDN_NORMALDISPLAY)?),
            key,
            link: attributes.contains(SFGAO_LINK),
            folder: attributes.contains(SFGAO_FOLDER),
            hidden: attributes.contains(SFGAO_HIDDEN),
            drop_target: attributes.contains(SFGAO_DROPTARGET),
            pidl,
            cell: (-1, -1),
            selected: false,
            pixels: None,
            bitmap: None,
            label: None,
        }))
    }
}

/// Whether the user turned thumbnails off.
pub fn icons_only() -> bool {
    const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    reg::dword(HKCU, ADVANCED, "IconsOnly") == Some(1)
}

/// Posts `message` whenever something changes in the given directories.
pub fn watch(dirs: Vec<String>, target: HWND, message: u32) {
    let target = target.0 as isize;
    std::thread::spawn(move || unsafe {
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_LAST_WRITE;
        let handles: Vec<_> = dirs
            .iter()
            .filter_map(|dir| FindFirstChangeNotificationW(&HSTRING::from(dir), false, filter).ok())
            .collect();
        if handles.is_empty() {
            return;
        }
        loop {
            let event = WaitForMultipleObjects(&handles, false, INFINITE);
            let Some(handle) = handles.get(event.0 as usize) else { return };
            let hwnd = HWND(target as *mut _);
            if PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)).is_err()
                || FindNextChangeNotification(*handle).is_err()
            {
                return;
            }
        }
    });
}

/// Icon positions the user chose, by item key.
pub struct Positions(HashMap<String, (i32, i32)>);

impl Positions {
    fn path() -> std::path::PathBuf {
        log::data_dir().join("desktop-layout.tsv")
    }

    pub fn load() -> Self {
        let text = std::fs::read_to_string(Self::path()).unwrap_or_default();
        Self(
            text.lines()
                .filter_map(|line| {
                    let mut parts = line.splitn(3, '\t');
                    let (x, y) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
                    Some((parts.next()?.to_owned(), (x, y)))
                })
                .collect(),
        )
    }

    pub fn save(items: &[Item]) {
        let text: String = items.iter().map(|i| format!("{}\t{}\t{}\n", i.cell.0, i.cell.1, i.key)).collect();
        if let Err(e) = std::fs::write(Self::path(), text) {
            log!("save layout: {e}");
        }
    }

    pub fn forget() {
        let _ = std::fs::remove_file(Self::path());
    }

    /// Assigns a cell to every item: saved positions first, then free cells top to bottom, left to right.
    pub fn arrange(&self, items: &mut [Item], columns: i32, rows: i32) {
        let mut used = std::collections::HashSet::new();
        for item in items.iter_mut() {
            item.cell = (-1, -1);
            if let Some(&(x, y)) = self.0.get(&item.key)
                && (0..columns).contains(&x)
                && (0..rows).contains(&y)
                && used.insert((x, y))
            {
                item.cell = (x, y);
            }
        }
        let mut free = (0..).flat_map(|x| (0..rows).map(move |y| (x, y)));
        for item in items.iter_mut().filter(|i| i.cell.0 < 0) {
            item.cell = free.find(|cell| !used.contains(cell)).unwrap_or((0, 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str) -> Item {
        Item {
            pidl: unsafe { Pidl::from_raw(std::ptr::null_mut()) },
            name: key.into(),
            key: key.into(),
            link: false,
            folder: false,
            hidden: false,
            drop_target: false,
            cell: (-1, -1),
            selected: false,
            pixels: None,
            bitmap: None,
            label: None,
        }
    }

    fn arranged(saved: &[(&str, (i32, i32))], keys: &[&str], columns: i32, rows: i32) -> Vec<(i32, i32)> {
        let positions = Positions(saved.iter().map(|(k, cell)| (k.to_string(), *cell)).collect());
        let mut items: Vec<Item> = keys.iter().map(|k| item(k)).collect();
        positions.arrange(&mut items, columns, rows);
        items.iter().map(|i| i.cell).collect()
    }

    #[test]
    fn fills_columns_around_saved_positions() {
        let cells = arranged(&[("b", (0, 0))], &["a", "b", "c"], 4, 2);
        assert_eq!(cells, [(0, 1), (0, 0), (1, 0)]);
    }

    #[test]
    fn icons_saved_outside_a_smaller_screen_come_back_into_view() {
        let cells = arranged(&[("a", (9, 9)), ("b", (0, 0)), ("c", (0, 0))], &["a", "b", "c"], 2, 2);
        assert_eq!(cells, [(0, 1), (0, 0), (1, 0)]);
    }
}
