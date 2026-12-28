//! One tab: a location, its history, its entries and what is selected.

use crate::layout::{Geometry, Section, Style};
use crate::model::{self, Batch, Column, Entry, Group, Location, Sort, THIS_PC};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use velora_core::i18n::tr;
use velora_core::theme::FilesStyle;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::HSTRING;

/// A place in the history, with what the user was looking at.
#[derive(Clone)]
pub struct Visit {
    pub location: Location,
    pub scroll: f32,
    pub focus: Option<String>,
}

pub struct Tab {
    pub location: Location,
    pub title: String,
    pub back: Vec<Visit>,
    pub forward: Vec<Visit>,
    pub entries: Vec<Entry>,
    pub geometry: Geometry,
    pub scroll: f32,
    pub scroll_goal: f32,
    pub focus: Option<usize>,
    /// Where a Shift selection starts.
    pub anchor: Option<usize>,
    pub loading: bool,
    pub error: Option<String>,
    pub generation: u32,
    /// Ids or names to select once the listing is complete.
    pub reveal: Vec<String>,
    /// Scroll position to return to once the listing is complete.
    pub restore_scroll: Option<f32>,
    /// Name of an entry to start renaming once it appears.
    pub rename: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
    /// Contents of a refresh in progress; the old ones stay visible meanwhile.
    incoming: Option<Vec<Entry>>,
    watcher: Option<Watcher>,
}

impl Tab {
    pub fn new(location: Location) -> Self {
        Self {
            title: location.title(),
            location,
            back: Vec::new(),
            forward: Vec::new(),
            entries: Vec::new(),
            geometry: Geometry::default(),
            scroll: 0.0,
            scroll_goal: 0.0,
            focus: None,
            anchor: None,
            loading: false,
            error: None,
            generation: 0,
            reveal: Vec::new(),
            restore_scroll: None,
            rename: None,
            cancel: None,
            incoming: None,
            watcher: None,
        }
    }

    pub fn visit(&self) -> Visit {
        let focus = self.focus.and_then(|i| self.entries.get(i)).map(|e| e.id.clone());
        Visit { location: self.location.clone(), scroll: self.scroll_goal, focus }
    }

    fn stop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Lists the location from scratch.
    pub fn load(&mut self, hwnd: HWND, listed: u32, changed: u32, generation: u32) {
        self.stop();
        self.generation = generation;
        self.title = self.location.title();
        self.entries.clear();
        self.incoming = None;
        (self.focus, self.anchor, self.error) = (None, None, None);
        (self.scroll, self.scroll_goal) = (0.0, 0.0);
        self.loading = true;
        self.cancel = Some(model::list(&self.location, hwnd, listed, generation));
        // Search results are a snapshot; everything else follows the disk.
        self.watcher = match &self.location {
            Location::Folder(pidl) => pidl.path().and_then(|p| Watcher::new(&p, hwnd, changed, generation)),
            _ => None,
        };
    }

    /// Lists again, replacing the contents only when complete.
    pub fn refresh(&mut self, hwnd: HWND, listed: u32, generation: u32) {
        if matches!(self.location, Location::Search { .. }) {
            return;
        }
        self.stop();
        self.generation = generation;
        if let Some(watcher) = &mut self.watcher {
            watcher.generation.store(generation, Ordering::Relaxed);
        }
        self.incoming = Some(Vec::new());
        self.loading = true;
        self.cancel = Some(model::list(&self.location, hwnd, listed, generation));
    }

    /// Adds listed entries. Returns whether the listing is complete.
    pub fn receive(&mut self, batch: Batch, sort: Sort) -> bool {
        match &mut self.incoming {
            Some(incoming) => {
                incoming.extend(batch.entries);
                if !batch.done {
                    return false;
                }
                let mut fresh = self.incoming.take().unwrap_or_default();
                let selected: HashSet<&str> =
                    self.entries.iter().filter(|e| e.selected).map(|e| e.id.as_str()).collect();
                fresh.iter_mut().for_each(|e| e.selected = selected.contains(e.id.as_str()));
                let focus = self.id_at(self.focus);
                let anchor = self.id_at(self.anchor);
                self.entries = fresh;
                self.focus = self.find(focus.as_deref());
                self.anchor = self.find(anchor.as_deref());
            }
            None => self.entries.extend(batch.entries),
        }
        self.loading = !batch.done;
        self.error = batch.error;
        // Sorting a long list over and over while it grows would be wasted work.
        if batch.done || self.entries.len() < 4000 {
            self.sort(sort);
        }
        if batch.done {
            let wanted = std::mem::take(&mut self.reveal);
            let found: Vec<usize> = (0..self.entries.len())
                .filter(|&i| wanted.iter().any(|w| *w == self.entries[i].id || *w == self.entries[i].name))
                .collect();
            if let Some(&first) = found.first() {
                self.entries.iter_mut().for_each(|e| e.selected = false);
                found.iter().for_each(|&i| self.entries[i].selected = true);
                (self.focus, self.anchor) = (Some(first), Some(first));
            }
        }
        batch.done
    }

    fn id_at(&self, index: Option<usize>) -> Option<String> {
        index.and_then(|i| self.entries.get(i)).map(|e| e.id.clone())
    }

    fn find(&self, id: Option<&str>) -> Option<usize> {
        id.and_then(|id| self.entries.iter().position(|e| e.id == id))
    }

    pub fn sort(&mut self, sort: Sort) {
        let (focus, anchor) = (self.id_at(self.focus), self.id_at(self.anchor));
        model::sort(&mut self.entries, sort);
        self.focus = self.find(focus.as_deref());
        self.anchor = self.find(anchor.as_deref());
    }

    pub fn is_this_pc(&self) -> bool {
        matches!(&self.location, Location::Folder(p) if p.parsing_name().eq_ignore_ascii_case(THIS_PC))
    }

    pub fn is_recycle_bin(&self) -> bool {
        matches!(&self.location, Location::Folder(p) if p.parsing_name().eq_ignore_ascii_case(model::RECYCLE_BIN))
    }

    /// Whether the location column is worth showing.
    pub fn shows_place(&self) -> bool {
        match &self.location {
            Location::Search { .. } | Location::Home => true,
            Location::Folder(_) => self.is_recycle_bin(),
        }
    }

    pub fn relayout(&mut self, width: f32, scale: f32, style: Style, look: &FilesStyle) {
        let style = match &self.location {
            Location::Search { .. } => Style::Details,
            _ if self.is_this_pc() => Style::Tiles,
            _ => style,
        };
        let count = |group| self.entries.iter().filter(|e| e.group == group).count();
        let section = |group, title: Option<&str>, style| Section {
            title: title.map(str::to_owned),
            style,
            count: count(group),
        };
        // In the order `model::sort` leaves the groups.
        let sections = vec![
            section(Group::Main, None, style),
            section(Group::Pinned, Some(tr("Quick access", "Acceso rápido")), Style::Tiles),
            section(Group::Drives, Some(tr("Devices and drives", "Dispositivos y unidades")), Style::Tiles),
            section(Group::Recent, Some(tr("Recent", "Recientes")), Style::Details),
        ];
        self.geometry = Geometry::new(sections, width, scale, look);
    }

    // Selection.

    pub fn select_only(&mut self, index: Option<usize>) {
        for (i, entry) in self.entries.iter_mut().enumerate() {
            entry.selected = Some(i) == index;
        }
        (self.focus, self.anchor) = (index, index);
    }

    /// Selects from the anchor to `index`.
    pub fn select_range(&mut self, index: usize, keep: bool) {
        let anchor = self.anchor.unwrap_or(index);
        let range = anchor.min(index)..=anchor.max(index);
        for (i, entry) in self.entries.iter_mut().enumerate() {
            entry.selected = range.contains(&i) || (keep && entry.selected);
        }
        self.focus = Some(index);
        self.anchor = Some(anchor);
    }

    pub fn toggle(&mut self, index: usize) {
        self.entries[index].selected ^= true;
        (self.focus, self.anchor) = (Some(index), Some(index));
    }

    pub fn selection(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.selected)
    }

    /// Scrolls just enough to show an entry.
    pub fn show(&mut self, index: usize, height: f32, header: f32) {
        if let Some(r) = self.geometry.rect(index) {
            let top = r.top - header;
            if top < self.scroll_goal {
                self.scroll_goal = top;
            } else if r.bottom > self.scroll_goal + height {
                self.scroll_goal = r.bottom - height;
            }
            self.clamp(height);
        }
    }

    pub fn clamp(&mut self, height: f32) {
        let limit = (self.geometry.height - height).max(0.0);
        self.scroll_goal = self.scroll_goal.clamp(0.0, limit);
        self.scroll = self.scroll.clamp(0.0, limit);
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Default order for a kind of location.
pub fn default_sort() -> Sort {
    Sort { column: Column::Name, descending: false }
}

/// Posts a message when a folder changes, until dropped.
struct Watcher {
    stop: isize,
    generation: Arc<std::sync::atomic::AtomicU32>,
}

impl Watcher {
    fn new(path: &str, target: HWND, message: u32, generation: u32) -> Option<Self> {
        unsafe {
            let filter = FILE_NOTIFY_CHANGE_FILE_NAME
                | FILE_NOTIFY_CHANGE_DIR_NAME
                | FILE_NOTIFY_CHANGE_ATTRIBUTES
                | FILE_NOTIFY_CHANGE_SIZE
                | FILE_NOTIFY_CHANGE_LAST_WRITE;
            let change = FindFirstChangeNotificationW(&HSTRING::from(path), false, filter).ok()?.0 as isize;
            let stop = CreateEventW(None, true, false, None).ok()?.0 as isize;
            let generation = Arc::new(std::sync::atomic::AtomicU32::new(generation));
            let (shared, target) = (generation.clone(), target.0 as isize);
            std::thread::spawn(move || {
                let handle = |raw: isize| HANDLE(raw as *mut _);
                // Waits for either: the stop event first, so that it wins.
                while WaitForMultipleObjects(&[handle(stop), handle(change)], false, INFINITE).0 == 1 {
                    let generation = shared.load(Ordering::Relaxed) as usize;
                    let hwnd = HWND(target as *mut _);
                    let sent = PostMessageW(Some(hwnd), message, WPARAM(generation), LPARAM(0));
                    if sent.is_err() || FindNextChangeNotification(handle(change)).is_err() {
                        break;
                    }
                }
                let _ = FindCloseChangeNotification(handle(change));
                let _ = CloseHandle(handle(stop));
            });
            Some(Self { stop, generation })
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = unsafe { SetEvent(HANDLE(self.stop as *mut _)) };
    }
}
