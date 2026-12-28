//! An index of the names of the user's files, kept in memory.
//!
//! It is rebuilt from the disk now and then, which takes about a second, instead of following every change:
//! compilers and browsers change files all the time, and nobody searches that often.

use crate::rank::{self, Query, fold};
use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};
use velora_core::log;
use velora_core::shell::{self, Pidl};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
use windows::Win32::UI::Shell::FOLDERID_Recent;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::HSTRING;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    Folder,
    Document,
    Image,
    Video,
    Audio,
    Code,
    Archive,
    Program,
    Other,
}

pub fn kind_of(name: &str) -> Kind {
    let extension = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase());
    match extension.as_str() {
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx"
        | "odp" | "epub" | "pages" | "numbers" | "key" | "one" | "tex" => Kind::Document,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tif" | "tiff" | "heic" | "psd" | "ai"
        | "raw" | "avif" | "blend" => Kind::Image,
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" | "flv" => Kind::Video,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" | "mid" => Kind::Audio,
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "html" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml"
        | "c" | "h" | "cpp" | "hpp" | "cs" | "java" | "kt" | "go" | "rb" | "php" | "sql" | "sh" | "ps1" | "bat"
        | "cmd" | "swift" | "lua" | "vue" | "svelte" | "dart" | "ini" | "conf" | "gradle" | "ipynb" => Kind::Code,
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "iso" | "cab" | "zst" => Kind::Archive,
        "exe" | "msi" | "lnk" | "appx" | "msix" | "apk" => Kind::Program,
        _ => Kind::Other,
    }
}

const NONE: u32 = u32::MAX;

#[derive(Default)]
pub struct Index {
    /// Every name one after the other, each ending in a line break so that no match spans two.
    names: String,
    folded: String,
    /// Where each name begins, in both texts.
    starts: Vec<(u32, u32)>,
    parents: Vec<u32>,
    /// Last change, in minutes since 1601.
    times: Vec<u32>,
    folders: Vec<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: String,
    pub name: String,
    pub kind: Kind,
    pub score: i32,
}

/// One entry of a folder, as read from the disk.
struct Item {
    name: String,
    time: u32,
    folder: bool,
    /// A junction or symbolic link, which could lead back here. Cloud folders are not.
    link: bool,
}

impl Index {
    fn add(&mut self, parent: u32, item: &Item) -> u32 {
        let id = self.parents.len() as u32;
        self.starts.push((self.names.len() as u32, self.folded.len() as u32));
        self.names.push_str(&item.name);
        self.names.push('\n');
        self.folded.push_str(&fold(&item.name));
        self.folded.push('\n');
        self.parents.push(parent);
        self.times.push(item.time);
        self.folders.push(item.folder);
        id
    }

    pub fn len(&self) -> usize {
        self.parents.len()
    }

    fn slice(text: &str, starts: impl Fn(usize) -> Option<u32>, i: usize) -> &str {
        let end = starts(i + 1).map_or(text.len(), |e| e as usize);
        &text[starts(i).unwrap_or(0) as usize..end - 1]
    }

    fn name(&self, i: usize) -> &str {
        Self::slice(&self.names, |i| self.starts.get(i).map(|s| s.0), i)
    }

    fn folded(&self, i: usize) -> &str {
        Self::slice(&self.folded, |i| self.starts.get(i).map(|s| s.1), i)
    }

    fn path(&self, i: usize) -> String {
        let mut parts = vec![self.name(i)];
        let mut at = self.parents[i];
        while at != NONE {
            parts.push(self.name(at as usize));
            at = self.parents[at as usize];
        }
        parts.reverse();
        // The first one is the whole path of where the search began.
        let mut path = PathBuf::from(parts[0]);
        path.extend(&parts[1..]);
        path.to_string_lossy().into_owned()
    }

    fn depth(&self, i: usize) -> i32 {
        std::iter::successors(Some(self.parents[i]), |p| self.parents.get(*p as usize).copied())
            .take_while(|p| *p != NONE)
            .count() as i32
    }

    fn found(&self, i: usize, score: i32) -> Found {
        let name = self.name(i).to_owned();
        let kind = if self.folders[i] { Kind::Folder } else { kind_of(&name) };
        Found { path: self.path(i), name, kind, score }
    }

    /// Entries whose name contains a text, found by going through all the names at once.
    fn containing<'a>(&'a self, text: &'a str) -> impl Iterator<Item = usize> + 'a {
        let mut last = usize::MAX;
        self.folded.match_indices(text).filter_map(move |(at, _)| {
            let i = self.starts.partition_point(|s| s.1 as usize <= at) - 1;
            (std::mem::replace(&mut last, i) != i).then_some(i)
        })
    }

    /// The best matches, best first.
    pub fn search(&self, query: &Query, kind: Option<Kind>, limit: usize) -> Vec<Found> {
        let suffix = query.extension.as_ref().map(|e| format!(".{e}\n"));
        // The longest text is the one that leaves the fewest candidates.
        let words = query.words.iter().map(String::as_str);
        let Some(rarest) = words.chain(suffix.as_deref()).max_by_key(|t| t.len()) else { return Vec::new() };
        let now = self.times.iter().copied().max().unwrap_or(0);
        let mut best = BinaryHeap::new();
        for i in self.containing(rarest) {
            // The places searched are not results themselves.
            if self.parents[i] == NONE {
                continue;
            }
            let name = self.folded(i);
            if query.extension.as_ref().is_some_and(|e| name.rsplit_once('.').is_none_or(|(_, x)| x != e)) {
                continue;
            }
            if kind.is_some_and(|k| k != if self.folders[i] { Kind::Folder } else { kind_of(name) }) {
                continue;
            }
            let Some(mut score) = rank::score(&query.words, name) else { continue };
            let days = (now - self.times[i]) / (24 * 60);
            score += match days {
                0..=1 => 14,
                2..=7 => 10,
                8..=30 => 6,
                31..=180 => 3,
                _ => 0,
            };
            score += match kind_of(name) {
                _ if self.folders[i] => 6,
                // Pieces of programs, more often than not.
                Kind::Other => -10,
                _ => 0,
            };
            score -= 2 * (self.depth(i) - 2).clamp(0, 12);
            best.push(Reverse((score, Reverse(i))));
            if best.len() > limit {
                best.pop();
            }
        }
        let mut best: Vec<_> = best.into_iter().map(|Reverse((score, Reverse(i)))| (score, i)).collect();
        best.sort_by_key(|(score, i)| (Reverse(*score), *i));
        // Copies of the same file, as in every version of a program, would hide everything else.
        let mut seen: HashMap<&str, u32> = HashMap::new();
        let (mut out, mut repeated) = (Vec::new(), Vec::new());
        for (score, i) in best {
            let times = seen.entry(self.folded(i)).or_default();
            *times += 1;
            if *times <= 2 { &mut out } else { &mut repeated }.push(self.found(i, score));
        }
        out.append(&mut repeated);
        out
    }
}

/// What the user opened last, whichever program did it. Windows keeps a shortcut to each.
fn recent(limit: usize) -> Vec<Found> {
    let Some(folder) = Pidl::known(&FOLDERID_Recent).ok().and_then(|p| p.path()) else { return Vec::new() };
    let links = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut links: Vec<_> = links
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.sort_by_key(|(time, _)| Reverse(*time));
    let mut found: Vec<Found> = Vec::new();
    for (_, link) in links.into_iter().take(limit * 2) {
        let Some(path) = shell::link_target(&link.to_string_lossy()) else { continue };
        let Ok(data) = std::fs::metadata(&path) else { continue };
        let name = Path::new(&path).file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !name.is_empty() && !found.iter().any(|f| f.path.eq_ignore_ascii_case(&path)) {
            let kind = if data.is_dir() { Kind::Folder } else { kind_of(&name) };
            found.push(Found { path, name, kind, score: 0 });
        }
    }
    found.truncate(limit);
    found
}

/// Folders full of files nobody made by hand.
fn is_noise(name: &str) -> bool {
    const NAMES: [&str; 5] = ["node_modules", "appdata", "__pycache__", "venv", "site-packages"];
    name.starts_with(['.', '$']) || NAMES.iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// Where the user keeps things: their folder, the other disks, and what they added.
pub fn roots(extra: &str) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = std::env::var_os("USERPROFILE").map(PathBuf::from).into_iter().collect();
    let system = std::env::var("SystemDrive").unwrap_or_default().to_uppercase();
    let drives = unsafe { GetLogicalDrives() };
    for letter in (0..26u8).filter(|i| drives & (1 << i) != 0).map(|i| (b'A' + i) as char) {
        let drive = format!("{letter}:\\");
        if !drive.starts_with(&system) && unsafe { GetDriveTypeW(&HSTRING::from(drive.as_str())) } == 3 {
            roots.push(drive.into());
        }
    }
    let more = extra.split(';').map(|p| PathBuf::from(p.trim())).filter(|p| p.is_absolute() && p.is_dir());
    for path in more {
        if !roots.iter().any(|r| path.starts_with(r)) {
            roots.push(path);
        }
    }
    roots
}

/// Reads one folder. `None` for the caches of programs, which say so themselves.
fn read(path: &Path) -> Option<Vec<Item>> {
    let mut items = Vec::new();
    for entry in std::fs::read_dir(path).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "CACHEDIR.TAG" {
            return None;
        }
        // On Windows this comes with the listing, without another trip to the disk.
        let Ok(data) = entry.metadata() else { continue };
        let is = |flag: FILE_FLAGS_AND_ATTRIBUTES| data.file_attributes() & flag.0 != 0;
        if is(FILE_ATTRIBUTE_HIDDEN) || is(FILE_ATTRIBUTE_SYSTEM) || name.contains('\n') {
            continue;
        }
        let folder = data.is_dir();
        if folder && is_noise(&name) {
            continue;
        }
        items.push(Item { name, folder, link: data.file_type().is_symlink(), time: (data.last_write_time() / 600_000_000) as u32 });
    }
    Some(items)
}

#[derive(Default)]
struct Work {
    index: Index,
    /// Folders to read, with the entry each one is.
    pending: Vec<(PathBuf, u32)>,
    busy: usize,
}

/// Reads everything under `roots`. Uses a few threads, at low priority.
pub fn build(roots: &[PathBuf]) -> Index {
    let mut work = Work::default();
    for root in roots {
        let item = Item { name: root.to_string_lossy().into_owned(), time: 0, folder: true, link: false };
        let id = work.index.add(NONE, &item);
        work.pending.push((root.clone(), id));
    }
    let (work, ready) = (Mutex::new(work), Condvar::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
                loop {
                    let next = {
                        let mut w = work.lock().unwrap();
                        loop {
                            if let Some(next) = w.pending.pop() {
                                w.busy += 1;
                                break Some(next);
                            }
                            if w.busy == 0 {
                                break None;
                            }
                            w = ready.wait(w).unwrap();
                        }
                    };
                    let Some((path, parent)) = next else {
                        ready.notify_all();
                        return;
                    };
                    let items = read(&path).unwrap_or_default();
                    let mut w = work.lock().unwrap();
                    for item in &items {
                        let id = w.index.add(parent, item);
                        if item.folder && !item.link {
                            w.pending.push((path.join(&item.name), id));
                        }
                    }
                    w.busy -= 1;
                    drop(w);
                    ready.notify_all();
                }
            });
        }
    });
    let index = work.into_inner().unwrap().index;
    log!("indexed {} files", index.len());
    index
}

/// Folder of a file, as shown to the user.
pub fn place(path: &str) -> String {
    let folder = Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    shorten(&folder)
}

/// Writes the user's own folder as `~`.
pub fn shorten(folder: &str) -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    match folder.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => folder.to_owned(),
    }
}

/// What the user is looking for.
struct Request {
    turn: u64,
    query: Query,
    kind: Option<Kind>,
}

/// Files found for the request with the same number.
pub struct Answer {
    pub turn: u64,
    pub found: Vec<Found>,
    /// Every kind there is among the matches, whatever the filter.
    pub kinds: HashSet<Kind>,
}

#[derive(Default)]
struct Shared {
    index: RwLock<Arc<Index>>,
    request: Mutex<Option<Request>>,
    wake: Condvar,
    building: AtomicBool,
}

/// Searches the index on another thread, and keeps it fresh.
pub struct Files {
    shared: Arc<Shared>,
    target: isize,
    message: u32,
    built: Cell<Option<Instant>>,
}

fn post<T>(target: isize, message: u32, kind: usize, value: T) {
    let raw = Box::into_raw(Box::new(value));
    let sent = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(kind), LPARAM(raw as isize)) };
    if sent.is_err() {
        drop(unsafe { Box::from_raw(raw) });
    }
}

impl Files {
    /// Results arrive at `target` as `message`, with a `Box<Answer>` in `lParam`. The same message with a
    /// `wParam` of 1 and a `Box<()>` says that the index was rebuilt.
    pub fn new(target: HWND, message: u32) -> Self {
        let shared = Arc::new(Shared::default());
        let (work, target) = (shared.clone(), target.0 as isize);
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            loop {
                let request = {
                    let mut request = work.request.lock().unwrap();
                    loop {
                        match request.take() {
                            Some(r) => break r,
                            None => request = work.wake.wait(request).unwrap(),
                        }
                    }
                };
                let index = work.index.read().unwrap().clone();
                let (turn, query) = (request.turn, &request.query);
                let all = if query.is_empty() { recent(40) } else { index.search(query, None, 400) };
                let kinds = all.iter().map(|f| f.kind).collect();
                let mut found = match request.kind {
                    None => all,
                    Some(kind) if query.is_empty() => all.into_iter().filter(|f| f.kind == kind).collect(),
                    kind => index.search(query, kind, 100),
                };
                // Something may have been deleted since the disk was read.
                found.retain(|f: &Found| std::path::Path::new(&f.path).exists());
                post(target, message, 0, Answer { turn, found, kinds });
            }
        });
        Self { shared, target, message, built: Cell::default() }
    }

    /// Asks for the matches. An earlier request nobody got to yet is forgotten.
    pub fn request(&self, turn: u64, query: Query, kind: Option<Kind>) {
        *self.shared.request.lock().unwrap() = Some(Request { turn, query, kind });
        self.shared.wake.notify_one();
    }

    /// Reads the disk again if that was some time ago.
    pub fn refresh(&self, extra: &str) {
        let recent = self.built.get().is_some_and(|t| t.elapsed() < Duration::from_secs(45));
        if recent || self.shared.building.swap(true, Ordering::Relaxed) {
            return;
        }
        self.built.set(Some(Instant::now()));
        let (shared, extra, target, message) = (self.shared.clone(), extra.to_owned(), self.target, self.message);
        std::thread::spawn(move || {
            let index = build(&roots(&extra));
            *shared.index.write().unwrap() = Arc::new(index);
            shared.building.store(false, Ordering::Relaxed);
            post(target, message, 1, ());
        });
    }

    pub fn ready(&self) -> bool {
        self.shared.index.read().unwrap().len() > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Index {
        let mut index = Index::default();
        let item = |name: &str, folder, days: u32| Item { name: name.into(), folder, link: false, time: 10_000_000 - days * 24 * 60 };
        let root = index.add(NONE, &item(r"C:\Users\ana", true, 0));
        let documents = index.add(root, &item("Documentos", true, 400));
        index.add(documents, &item("Factura Marzo.pdf", false, 2));
        index.add(documents, &item("factura-vieja.pdf", false, 900));
        index.add(documents, &item("Manufactura.docx", false, 900));
        index.add(root, &item("Facturas", true, 300));
        index.add(root, &item("canción.mp3", false, 5));
        index
    }

    fn names(found: &[Found]) -> Vec<&str> {
        found.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn finds_by_name_best_first() {
        let index = sample();
        let found = index.search(&Query::new("factura"), None, 10);
        assert_eq!(found.len(), 4);
        assert_eq!(*names(&found).last().unwrap(), "Manufactura.docx");
        assert_eq!(found.iter().find(|f| f.name == "Factura Marzo.pdf").unwrap().path, r"C:\Users\ana\Documentos\Factura Marzo.pdf");
        assert_eq!(names(&index.search(&Query::new("marzo factura"), None, 10)), ["Factura Marzo.pdf"]);
        assert_eq!(index.search(&Query::new("factura"), None, 2).len(), 2);
    }

    #[test]
    fn filters_by_extension() {
        let index = sample();
        assert_eq!(index.search(&Query::new("/pdf"), None, 10).len(), 2);
        assert_eq!(names(&index.search(&Query::new("cancion /mp3"), None, 10)), ["canción.mp3"]);
        assert!(index.search(&Query::new("factura /mp3"), None, 10).is_empty());
    }

    #[test]
    fn the_place_searched_is_not_a_result() {
        assert!(sample().search(&Query::new("ana"), None, 10).is_empty());
    }

    #[test]
    fn copies_go_after_everything_else() {
        let mut index = sample();
        for _ in 0..5 {
            index.add(1, &Item { name: "factura.pdf".into(), folder: false, link: false, time: 10_000_000 });
        }
        let found = index.search(&Query::new("factura"), None, 20);
        let copies = found.iter().take(6).filter(|f| f.name == "factura.pdf").count();
        assert_eq!((found.len(), copies), (9, 2));
    }

    #[test]
    fn reads_the_disk_and_skips_noise() {
        let root = std::env::temp_dir().join(format!("velora-index-{}", std::process::id()));
        for folder in ["a/b", "node_modules/x", ".git", "cache"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in ["a/uno.txt", "a/b/dos.txt", "node_modules/x/tres.txt", ".git/cuatro.txt", "cache/CACHEDIR.TAG", "cache/cinco.txt"] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let index = build(std::slice::from_ref(&root));
        let mut found = names(&index.search(&Query::new("/txt"), None, 10)).iter().map(|s| s.to_string()).collect::<Vec<_>>();
        found.sort();
        let two = index.search(&Query::new("dos"), None, 1);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, ["dos.txt", "uno.txt"]);
        assert_eq!(two[0].path, root.join("a").join("b").join("dos.txt").to_string_lossy());
    }
}
