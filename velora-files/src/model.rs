//! Folder contents: what an entry is, and how entries are listed, searched and sorted.

use crate::pins;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as Memory};
use std::time::{Duration, Instant};
use velora_core::config::Config;
use velora_core::i18n::tr;
use velora_core::reg::{self, HKCU};
use velora_core::shell::Pidl;
use velora_core::win::{from_wide, take_pwstr};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_DateModified, PKEY_Home_IsPinned, PKEY_ItemTypeText, PKEY_Size,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_FLAGS_AND_ATTRIBUTES, GetDiskFreeSpaceExW, GetDriveTypeW,
    WIN32_FIND_DATAW,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::SystemServices::*;
use windows::Win32::System::Variant::{
    PSTF_UTC, VARIANT, VariantToBooleanWithDefault, VariantToFileTime, VariantToStringAlloc, VariantToUInt64,
};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{GUID, HSTRING, Interface, Result};

pub const HOME: &str = "velora:home";
const QUICK_ACCESS: &str = "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}";
pub const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
const RECYCLE_FIELDS: GUID = GUID::from_u128(0x9b174b33_40ff_11d2_a27e_00c04fc30871);
const PKEY_DELETED_FROM: PROPERTYKEY = PROPERTYKEY { fmtid: RECYCLE_FIELDS, pid: 2 };
const PKEY_DATE_DELETED: PROPERTYKEY = PROPERTYKEY { fmtid: RECYCLE_FIELDS, pid: 3 };

/// Search stops here; a longer list helps nobody.
const MAX_RESULTS: usize = 5000;

#[derive(Clone)]
pub enum Location {
    /// Pinned folders, drives and recent files.
    Home,
    Folder(Pidl),
    Search { folder: Pidl, query: String },
}

impl Location {
    pub fn parse(name: &str) -> Result<Self> {
        if name == HOME { Ok(Self::Home) } else { Pidl::parse(name).map(Self::Folder) }
    }

    /// The folder where new items would go.
    pub fn folder(&self) -> Option<&Pidl> {
        match self {
            Self::Home => None,
            Self::Folder(pidl) | Self::Search { folder: pidl, .. } => Some(pidl),
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Home => tr("Home", "Inicio").into(),
            Self::Folder(pidl) => pidl.display_name(),
            Self::Search { query, .. } => format!("{}: {query}", tr("Search", "Buscar")),
        }
    }

    /// Something [`Location::parse`] understands.
    pub fn name(&self) -> String {
        self.folder().map_or(HOME.into(), Pidl::parsing_name)
    }

    pub fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Home, Self::Home) => true,
            (Self::Folder(a), Self::Folder(b)) => a == b,
            (Self::Search { folder: a, query: p }, Self::Search { folder: b, query: q }) => a == b && p == q,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Main,
    Pinned,
    Drives,
    Recent,
}

#[derive(Clone)]
pub struct Entry {
    pub pidl: Pidl,
    pub name: String,
    /// `name` ready for `StrCmpLogicalW`.
    sort_name: Box<[u16]>,
    pub kind: Arc<str>,
    pub size: Option<u64>,
    /// `FILETIME` ticks, or 0 when unknown.
    pub modified: u64,
    /// Containing folder, for entries that are not where the user is looking.
    pub place: String,
    pub folder: bool,
    pub hidden: bool,
    pub link: bool,
    /// Free and total bytes of a drive.
    pub space: Option<(u64, u64)>,
    pub group: Group,
    /// Entries with the same key share one small icon.
    pub icon_key: String,
    /// Unique, also used for thumbnails.
    pub id: String,
    pub selected: bool,
}

impl Entry {
    fn new(pidl: Pidl, name: String, id: String) -> Self {
        Self {
            sort_name: wide(&name),
            pidl,
            name,
            kind: Arc::from(""),
            size: None,
            modified: 0,
            place: String::new(),
            folder: false,
            hidden: false,
            link: false,
            space: None,
            group: Group::Main,
            icon_key: id.clone(),
            id,
            selected: false,
        }
    }
}

fn wide(text: &str) -> Box<[u16]> {
    text.encode_utf16().chain([0]).collect()
}

/// Icons of these differ from file to file.
fn own_icon(extension: &str) -> bool {
    matches!(extension, "exe" | "lnk" | "ico" | "url" | "cur" | "ani" | "scr" | "msc" | "appref-ms" | "library-ms")
}

pub struct Batch {
    pub generation: u32,
    pub entries: Vec<Entry>,
    pub done: bool,
    pub error: Option<String>,
}

/// Collects entries on the worker thread and hands them over a few times per second.
struct Output {
    target: isize,
    message: u32,
    generation: u32,
    cancelled: Arc<AtomicBool>,
    pending: Vec<Entry>,
    sent: Instant,
    total: usize,
}

impl Output {
    fn cancelled(&self) -> bool {
        self.cancelled.load(Memory::Relaxed)
    }

    fn push(&mut self, entry: Entry) {
        self.pending.push(entry);
        self.total += 1;
        if self.sent.elapsed() > Duration::from_millis(120) {
            self.send(false, None);
        }
    }

    fn send(&mut self, done: bool, error: Option<String>) {
        self.sent = Instant::now();
        let batch = Batch { generation: self.generation, entries: std::mem::take(&mut self.pending), done, error };
        let raw = Box::into_raw(Box::new(batch));
        unsafe {
            let hwnd = HWND(self.target as *mut _);
            if PostMessageW(Some(hwnd), self.message, WPARAM(0), LPARAM(raw as isize)).is_err() {
                drop(Box::from_raw(raw));
                self.cancelled.store(true, Memory::Relaxed);
            }
        }
    }
}

/// Lists a location in the background. Posts `message` with a `Box<Batch>` in `lParam` until one says `done`.
/// Setting the returned flag stops it.
pub fn list(location: &Location, target: HWND, message: u32, generation: u32) -> Arc<AtomicBool> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let mut output = Output {
        target: target.0 as isize,
        message,
        generation,
        cancelled: cancelled.clone(),
        pending: Vec::new(),
        sent: Instant::now(),
        total: 0,
    };
    let location = location.clone();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let mut lister = Lister::new();
        let result = match &location {
            Location::Home => lister.home(&mut output),
            Location::Folder(pidl) => lister.folder(pidl, Group::Main, &mut output),
            Location::Search { folder, query } => lister.search(folder, query, &mut output),
        };
        output.send(true, result.err().map(|e| e.message()));
    });
    cancelled
}

struct Lister {
    kinds: HashMap<String, Arc<str>>,
    show_hidden: bool,
    show_system: bool,
    /// The user has a list of pinned folders in Velora, so those of Windows do not count.
    pinned_here: bool,
}

fn property(folder: &IShellFolder2, child: *const ITEMIDLIST, key: &PROPERTYKEY) -> Option<VARIANT> {
    unsafe { folder.GetDetailsEx(child, key) }.ok().filter(|v| !v.is_empty())
}

fn text(value: VARIANT) -> Option<String> {
    unsafe { VariantToStringAlloc(&value) }.ok().map(take_pwstr)
}

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

impl Lister {
    fn new() -> Self {
        const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
        let show_hidden = match Config::load().files.hidden.as_str() {
            "show" => true,
            "hide" => false,
            _ => reg::dword(HKCU, ADVANCED, "Hidden") == Some(1),
        };
        Self {
            kinds: HashMap::new(),
            show_hidden,
            show_system: reg::dword(HKCU, ADVANCED, "ShowSuperHidden") == Some(1),
            pinned_here: false,
        }
    }

    /// "Text Document", "PNG File"... as Windows calls them.
    fn kind(&mut self, name: &str, attributes: FILE_FLAGS_AND_ATTRIBUTES) -> Arc<str> {
        let folder = attributes.contains(FILE_ATTRIBUTE_DIRECTORY);
        let key = if folder { "/".into() } else { extension(name) };
        if let Some(kind) = self.kinds.get(&key) {
            return kind.clone();
        }
        let sample = if folder { "folder".to_owned() } else { format!("file.{key}") };
        let mut info = SHFILEINFOW::default();
        let attributes = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        unsafe {
            SHGetFileInfoW(
                &HSTRING::from(sample),
                attributes,
                Some(&mut info),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
            )
        };
        let kind: Arc<str> = from_wide(&{ info.szTypeName }).into();
        self.kinds.insert(key, kind.clone());
        kind
    }

    fn home(&mut self, output: &mut Output) -> Result<()> {
        let own = pins::own();
        for name in own.iter().flatten() {
            if let Some(entry) = self.single(name) {
                output.push(Entry { group: Group::Pinned, ..entry });
            }
        }
        self.pinned_here = own.is_some();
        let quick = Pidl::parse(QUICK_ACCESS)?;
        self.folder(&quick, Group::Pinned, output)?;
        self.folder(&Pidl::parse(THIS_PC)?, Group::Drives, output)
    }

    /// One item by its name.
    fn single(&mut self, name: &str) -> Option<Entry> {
        let pidl = Pidl::parse(name).ok()?;
        let parent = pidl.parent()?;
        let folder = parent.folder().ok()?;
        let details: Option<IShellFolder2> = folder.cast().ok();
        unsafe { self.describe(&parent, &folder, details.as_ref(), ILFindLastID(pidl.as_ptr()), parent.path().is_some(), false) }
    }

    fn folder(&mut self, pidl: &Pidl, group: Group, output: &mut Output) -> Result<()> {
        unsafe {
            let folder = pidl.folder()?;
            let details: Option<IShellFolder2> = folder.cast().ok();
            let on_disk = pidl.path().is_some();
            let recycled = pidl.parsing_name().eq_ignore_ascii_case(RECYCLE_BIN);
            let mut flags = SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0 | SHCONTF_ENABLE_ASYNC.0;
            if self.show_hidden {
                flags |= SHCONTF_INCLUDEHIDDEN.0;
            }
            if self.show_system {
                flags |= SHCONTF_INCLUDESUPERHIDDEN.0;
            }
            let mut list = None;
            folder.EnumObjects(HWND::default(), flags as u32, &mut list).ok()?;
            let Some(list) = list else { return Ok(()) };
            while !output.cancelled() {
                let mut next = [std::ptr::null_mut()];
                let mut fetched = 0;
                if list.Next(&mut next, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let child = next[0];
                let entry = self.describe(pidl, &folder, details.as_ref(), child, on_disk, recycled);
                ILFree(Some(child));
                let Some(mut entry) = entry else { continue };
                entry.group = match group {
                    Group::Pinned if entry.folder && self.pinned_here => continue,
                    Group::Pinned if entry.folder => Group::Pinned,
                    Group::Pinned => Group::Recent,
                    // This PC also lists phones and the like, which are not drives.
                    Group::Drives if entry.space.is_none() => continue,
                    other => other,
                };
                if entry.group == Group::Recent {
                    self.fill_from_disk(&mut entry);
                }
                output.push(entry);
            }
            Ok(())
        }
    }

    /// Date, type and size of a recent file, which its list does not include.
    fn fill_from_disk(&mut self, entry: &mut Entry) {
        // A disconnected network drive would block for many seconds.
        let root = HSTRING::from(entry.id.get(..3).unwrap_or_default());
        const DRIVE_FIXED: u32 = 3;
        if unsafe { GetDriveTypeW(&root) } != DRIVE_FIXED {
            return;
        }
        if let Ok(data) = std::fs::metadata(&entry.id) {
            let name = entry.id.rsplit('\\').next().unwrap_or_default().to_owned();
            self.fill(entry, &find_data(&name, &data));
        }
    }

    unsafe fn describe(
        &mut self,
        parent: &Pidl,
        folder: &IShellFolder,
        details: Option<&IShellFolder2>,
        child: *const ITEMIDLIST,
        on_disk: bool,
        recycled: bool,
    ) -> Option<Entry> {
        unsafe {
            let name_as = |form| -> Option<String> {
                let mut value = STRRET::default();
                folder.GetDisplayNameOf(child, form, &mut value).ok()?;
                let mut text = windows::core::PWSTR::null();
                StrRetToStrW(&mut value, Some(child), &mut text).ok()?;
                Some(take_pwstr(text))
            };
            let name = name_as(SHGDN_INFOLDER)?;
            let id = name_as(SHGDN_FORPARSING)?;
            let mut entry = Entry::new(parent.join(child), name, id);
            let mut data = WIN32_FIND_DATAW::default();
            let size = size_of::<WIN32_FIND_DATAW>() as i32;
            // Real files already carry everything in their id, so this reads nothing from disk.
            let known = on_disk
                && SHGetDataFromIDListW(folder, child, SHGDFIL_FINDDATA, (&raw mut data).cast(), size).is_ok();
            if known {
                self.fill(&mut entry, &data);
                return Some(entry);
            }
            let mut attributes = (SFGAO_FOLDER | SFGAO_LINK | SFGAO_HIDDEN | SFGAO_STREAM).0;
            folder.GetAttributesOf(&[child], &mut attributes).ok()?;
            let attributes = SFGAO_FLAGS(attributes);
            entry.folder = attributes.contains(SFGAO_FOLDER) && !attributes.contains(SFGAO_STREAM);
            entry.link = attributes.contains(SFGAO_LINK);
            entry.hidden = attributes.contains(SFGAO_HIDDEN);
            if let Some(details) = details {
                let date = if recycled { &PKEY_DATE_DELETED } else { &PKEY_DateModified };
                entry.kind = property(details, child, &PKEY_ItemTypeText).and_then(text).unwrap_or_default().into();
                entry.size = property(details, child, &PKEY_Size).and_then(|v| VariantToUInt64(&v).ok());
                entry.modified = property(details, child, date)
                    .and_then(|v| VariantToFileTime(&v, PSTF_UTC).ok())
                    .map_or(0, ticks);
                if recycled {
                    entry.place = property(details, child, &PKEY_DELETED_FROM).and_then(text).unwrap_or_default();
                }
            }
            if is_drive(&entry.id) {
                let (mut free, mut total) = (0, 0);
                let root = HSTRING::from(&entry.id);
                if GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None).is_ok() && total > 0 {
                    entry.space = Some((free, total));
                }
            } else if !recycled
                && let Some((place, _)) = entry.id.rsplit_once('\\')
                && !entry.id.starts_with("::")
            {
                entry.place = place.to_owned();
            }
            Some(entry)
        }
    }

    fn fill(&mut self, entry: &mut Entry, data: &WIN32_FIND_DATAW) {
        let attributes = FILE_FLAGS_AND_ATTRIBUTES(data.dwFileAttributes);
        let file_name = from_wide(&{ data.cFileName });
        entry.folder = attributes.contains(FILE_ATTRIBUTE_DIRECTORY);
        entry.hidden = attributes.contains(FILE_ATTRIBUTE_HIDDEN);
        entry.modified = ticks(data.ftLastWriteTime);
        entry.kind = self.kind(&file_name, attributes);
        let extension = extension(&file_name);
        entry.link = !entry.folder && matches!(extension.as_str(), "lnk" | "url");
        if entry.folder {
            // Customised folders are marked read-only or system.
            let custom = attributes.0 & (FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_SYSTEM).0 != 0;
            if !custom {
                entry.icon_key = "/".into();
            }
        } else {
            entry.size = Some((data.nFileSizeHigh as u64) << 32 | data.nFileSizeLow as u64);
            if !own_icon(&extension) {
                entry.icon_key = format!(".{extension}");
            }
        }
    }

    fn search(&mut self, root: &Pidl, query: &str, output: &mut Output) -> Result<()> {
        let query = query.to_lowercase();
        let Some(path) = root.path() else {
            // Virtual folders are small; filter what they contain.
            let (target, message) = (output.target, output.message);
            let mut all = Output {
                target,
                message,
                generation: output.generation,
                cancelled: output.cancelled.clone(),
                pending: Vec::new(),
                sent: Instant::now() + Duration::from_secs(3600),
                total: 0,
            };
            self.folder(root, Group::Main, &mut all)?;
            all.pending.retain(|e| e.name.to_lowercase().contains(&query));
            output.pending = all.pending;
            return Ok(());
        };
        // Breadth first, so that nearby matches appear before distant ones.
        let mut folders = std::collections::VecDeque::from([std::path::PathBuf::from(path)]);
        while let Some(folder) = folders.pop_front() {
            let Ok(entries) = std::fs::read_dir(&folder) else { continue };
            for found in entries.flatten() {
                if output.cancelled() || output.total >= MAX_RESULTS {
                    return Ok(());
                }
                let Ok(data) = found.metadata() else { continue };
                use std::os::windows::fs::MetadataExt;
                let attributes = FILE_FLAGS_AND_ATTRIBUTES(data.file_attributes());
                if attributes.contains(FILE_ATTRIBUTE_HIDDEN) && !self.show_hidden {
                    continue;
                }
                let name = found.file_name().to_string_lossy().into_owned();
                if name.to_lowercase().contains(&query) {
                    let path = found.path();
                    let id = path.to_string_lossy().into_owned();
                    let Ok(pidl) = Pidl::parse(&id) else { continue };
                    let shown = pidl.display_name();
                    let mut entry = Entry::new(pidl, if shown.is_empty() { name.clone() } else { shown }, id);
                    self.fill(&mut entry, &find_data(&name, &data));
                    entry.place = folder.to_string_lossy().into_owned();
                    output.push(entry);
                }
                // Following links could loop forever.
                if attributes.contains(FILE_ATTRIBUTE_DIRECTORY) && !attributes.contains(FILE_ATTRIBUTE_REPARSE_POINT) {
                    folders.push_back(found.path());
                }
            }
        }
        Ok(())
    }
}

/// The same information as a directory listing gives.
fn find_data(name: &str, data: &std::fs::Metadata) -> WIN32_FIND_DATAW {
    use std::os::windows::fs::MetadataExt;
    let written = data.last_write_time();
    let mut out = WIN32_FIND_DATAW {
        dwFileAttributes: data.file_attributes(),
        nFileSizeHigh: (data.file_size() >> 32) as u32,
        nFileSizeLow: data.file_size() as u32,
        ftLastWriteTime: FILETIME { dwLowDateTime: written as u32, dwHighDateTime: (written >> 32) as u32 },
        ..Default::default()
    };
    for (to, from) in out.cFileName.iter_mut().zip(name.encode_utf16()) {
        *to = from;
    }
    out
}

/// Where new windows and tabs start, as the user prefers.
pub fn start_page() -> Location {
    let known = |id| Pidl::known(id).map(Location::Folder).unwrap_or(Location::Home);
    match Config::load().files.start.as_str() {
        "this_pc" => Location::parse(THIS_PC).unwrap_or(Location::Home),
        "downloads" => known(&FOLDERID_Downloads),
        "documents" => known(&FOLDERID_Documents),
        _ => Location::Home,
    }
}

/// Folders the user pinned to the quick access of Windows.
pub fn pinned_folders() -> Vec<Pidl> {
    let read = || -> Result<Vec<Pidl>> {
        let quick = Pidl::parse(QUICK_ACCESS)?;
        let folder = quick.folder()?;
        let details: IShellFolder2 = folder.cast()?;
        let mut out = Vec::new();
        unsafe {
            let mut list = None;
            folder.EnumObjects(HWND::default(), SHCONTF_FOLDERS.0 as u32, &mut list).ok()?;
            let Some(list) = list else { return Ok(out) };
            loop {
                let mut next = [std::ptr::null_mut()];
                let mut fetched = 0;
                if list.Next(&mut next, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let pinned = property(&details, next[0], &PKEY_Home_IsPinned)
                    .is_some_and(|v| VariantToBooleanWithDefault(&v, false).as_bool());
                let pidl = quick.join(next[0]);
                ILFree(Some(next[0]));
                if pinned {
                    // Go to the real folder, so that the path shown is the real one.
                    out.push(pidl.path().and_then(|p| Pidl::parse(&p).ok()).unwrap_or(pidl));
                }
            }
        }
        Ok(out)
    };
    read().unwrap_or_else(|e| {
        velora_core::log!("quick access: {e}");
        Vec::new()
    })
}

pub fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

fn is_drive(id: &str) -> bool {
    matches!(id.as_bytes(), [letter, b':', b'\\'] if letter.is_ascii_alphabetic())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Column {
    Name,
    Place,
    Modified,
    Kind,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

pub fn sort(entries: &mut [Entry], sort: Sort) {
    let by_name = |a: &Entry, b: &Entry| unsafe {
        StrCmpLogicalW(windows::core::PCWSTR(a.sort_name.as_ptr()), windows::core::PCWSTR(b.sort_name.as_ptr())).cmp(&0)
    };
    entries.sort_by(|a, b| {
        // Groups keep their place, and so do folders before files, whatever the direction.
        let fixed = a.group.cmp(&b.group).then(b.folder.cmp(&a.folder));
        if fixed != Ordering::Equal || matches!(a.group, Group::Pinned | Group::Recent) {
            return fixed; // Windows already ordered these by use.
        }
        let order = match sort.column {
            Column::Name => by_name(a, b),
            Column::Place => a.place.cmp(&b.place).then_with(|| by_name(a, b)),
            Column::Modified => a.modified.cmp(&b.modified).then_with(|| by_name(a, b)),
            Column::Kind => a.kind.cmp(&b.kind).then_with(|| by_name(a, b)),
            Column::Size => a.size.cmp(&b.size).then_with(|| by_name(a, b)),
        };
        if sort.descending { order.reverse() } else { order }
    });
}

/// Date and time the way the user's regional settings say.
pub fn format_date(ticks: u64) -> String {
    if ticks == 0 {
        return String::new();
    }
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    const SHORT_DATE_AND_TIME: u32 = 3;
    let mut flags = SHORT_DATE_AND_TIME;
    let mut buf = [0u16; 64];
    unsafe { SHFormatDateTimeW(&time, Some(&mut flags), &mut buf) };
    from_wide(&buf)
}

/// "1,234 KB", as in a list.
pub fn format_size_kb(size: u64) -> String {
    let mut buf = [0u16; 64];
    unsafe { StrFormatKBSizeW(size as i64, &mut buf) };
    from_wide(&buf)
}

/// "1.21 MB", for summaries.
pub fn format_size(size: u64) -> String {
    let mut buf = [0u16; 64];
    unsafe { StrFormatByteSizeW(size as i64, &mut buf) };
    from_wide(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, folder: bool, size: u64) -> Entry {
        let mut e = Entry::new(unsafe { Pidl::from_raw(std::ptr::null_mut()) }, name.into(), name.into());
        e.folder = folder;
        e.size = Some(size);
        e
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn sorts_numbers_by_value_and_keeps_folders_first() {
        let mut list = vec![entry("file10", false, 1), entry("z", true, 0), entry("file2", false, 9)];
        sort(&mut list, Sort { column: Column::Name, descending: false });
        assert_eq!(names(&list), ["z", "file2", "file10"]);
        sort(&mut list, Sort { column: Column::Size, descending: true });
        assert_eq!(names(&list), ["z", "file2", "file10"]);
        sort(&mut list, Sort { column: Column::Name, descending: true });
        assert_eq!(names(&list), ["z", "file10", "file2"]);
    }

    #[test]
    fn recognises_drives_and_extensions() {
        assert!(is_drive(r"C:\") && !is_drive(r"C:\a") && !is_drive("::{x}"));
        assert_eq!(extension("Photo.PNG"), "png");
        assert_eq!(extension("Makefile"), "");
    }
}
