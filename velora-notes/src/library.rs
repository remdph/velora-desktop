//! Where the notes are: one file for each one, one for the folders, and a folder with the pictures and files.

use crate::document::Document;
use crate::safe::{self, Key};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use velora_core::config::{self, Config};
use velora_core::{log, places};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

/// Seconds since 1970.
pub type Moment = i64;

pub const DAY: Moment = 86_400;
/// Those that were deleted are kept this long.
pub const KEPT: Moment = 30 * DAY;

pub fn now() -> Moment {
    let t = unsafe { GetSystemTimeAsFileTime() };
    ((t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64) / 10_000_000 - 11_644_473_600
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// The one it is inside of, if any.
    pub parent: Option<String>,
}

/// What is known of a note without opening it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub id: String,
    /// The first folder has no name of its own.
    pub folder: Option<String>,
    pub created: Moment,
    pub changed: Moment,
    pub pinned: bool,
    pub deleted: Option<Moment>,
    pub locked: bool,
    pub title: String,
    pub preview: String,
    pub picture: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Default)]
pub struct Library {
    place: PathBuf,
    pub folders: Vec<Folder>,
    pub cards: Vec<Card>,
    /// What opens the locked ones, once the user has given the password.
    key: Option<Key>,
}

fn new_id() -> String {
    safe::to_text(&safe::random::<8>())
}

/// Names come from files, and must not lead anywhere else.
fn is_id(text: &str) -> bool {
    !text.is_empty() && text.len() <= 40 && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A name of a file that is only that.
pub fn is_file(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
}

pub fn default_place() -> PathBuf {
    places::written(&Config::load().notes.folder).unwrap_or_else(|| log::data_dir().join("notes"))
}

impl Library {
    pub fn open(place: PathBuf) -> Self {
        let mut library = Self { place, ..Self::default() };
        library.read();
        library
    }

    fn file(&self, id: &str) -> PathBuf {
        self.place.join(format!("{id}.json"))
    }

    /// Where the pictures and the files of a note are.
    pub fn files(&self, id: &str) -> PathBuf {
        self.place.join("files").join(id)
    }

    pub fn read(&mut self) {
        let all: Value = std::fs::read_to_string(self.place.join("folders.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        self.folders = all["folders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let id = f["id"].as_str().filter(|i| is_id(i))?;
                Some(Folder { id: id.into(), name: f["name"].as_str()?.into(), parent: f["parent"].as_str().map(str::to_owned) })
            })
            .collect();
        // One inside another that is not there comes out.
        let known: HashSet<String> = self.folders.iter().map(|f| f.id.clone()).collect();
        self.folders.iter_mut().filter(|f| f.parent.as_ref().is_some_and(|p| !known.contains(p) || *p == f.id)).for_each(|f| f.parent = None);
        self.cards.clear();
        for entry in std::fs::read_dir(&self.place).into_iter().flatten().flatten() {
            let path = entry.path();
            let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            if path.extension().is_none_or(|e| e != "json") || !is_id(&id) || id == "folders" || id == "lock" {
                continue;
            }
            let Some(note) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
                log!("notes: {} cannot be read", path.display());
                continue;
            };
            let mut card = Self::card(&id, &note);
            card.folder = card.folder.filter(|f| known.contains(f));
            self.cards.push(card);
        }
        let old: Vec<String> = self.cards.iter().filter(|c| c.deleted.is_some_and(|d| now() - d > KEPT)).map(|c| c.id.clone()).collect();
        for id in old {
            self.destroy(&id);
        }
    }

    fn card(id: &str, note: &Value) -> Card {
        let time = |name: &str| note[name].as_i64();
        let locked = note["locked"].is_string();
        let mut card = Card {
            id: id.to_owned(),
            folder: note["folder"].as_str().map(str::to_owned),
            created: time("created").unwrap_or(0),
            changed: time("changed").unwrap_or(0),
            pinned: note["pinned"] == true,
            deleted: time("deleted"),
            locked,
            ..Card::default()
        };
        if locked {
            card.title = note["title"].as_str().unwrap_or_default().to_owned();
        } else {
            card.describe(&Document::from_json(note));
        }
        card
    }

    pub fn find(&self, id: &str) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == id)
    }

    fn write(&self, card: &Card, mut body: Value) {
        body["folder"] = json!(card.folder);
        body["created"] = json!(card.created);
        body["changed"] = json!(card.changed);
        body["pinned"] = json!(card.pinned);
        if let Some(deleted) = card.deleted {
            body["deleted"] = json!(deleted);
        } else if let Some(map) = body.as_object_mut() {
            map.remove("deleted");
        }
        let _ = std::fs::create_dir_all(&self.place);
        if let Err(e) = config::write_json(&self.file(&card.id), &body) {
            log!("notes: {}: {e}", card.id);
        }
    }

    fn body(&self, id: &str) -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(self.file(id)).ok()?).ok()
    }

    /// What a note says. `None` when it is locked and nobody has given the password.
    pub fn load(&self, id: &str) -> Option<Document> {
        let body = self.body(id)?;
        let Some(locked) = body["locked"].as_str() else { return Some(Document::from_json(&body)) };
        let data = safe::open(self.key.as_ref()?, &safe::from_text(locked)?)?;
        Some(Document::from_json(&serde_json::from_slice(&data).ok()?))
    }

    /// Writes what a note says now.
    pub fn save(&mut self, id: &str, document: &Document) {
        let key = self.key;
        let Some(card) = self.cards.iter_mut().find(|c| c.id == id) else { return };
        card.changed = now();
        let locked = card.locked;
        card.describe(document);
        let body = if locked {
            card.preview.clear();
            card.tags.clear();
            card.picture = None;
            let Some(closed) = key.and_then(|k| safe::close(&k, document.to_json().to_string().as_bytes())) else { return log!("notes: {id} could not be locked") };
            json!({ "locked": safe::to_text(&closed), "title": card.title })
        } else {
            document.to_json()
        };
        let card = card.clone();
        self.write(&card, body);
    }

    /// Changes something of a note that is not what it says.
    pub fn change(&mut self, id: &str, change: impl FnOnce(&mut Card)) {
        let Some(body) = self.body(id) else { return };
        let Some(card) = self.cards.iter_mut().find(|c| c.id == id) else { return };
        change(card);
        let card = card.clone();
        self.write(&card, body);
    }

    pub fn create(&mut self, folder: Option<String>, document: &Document) -> String {
        let id = new_id();
        let time = now();
        let mut card = Card { id: id.clone(), folder, created: time, changed: time, ..Card::default() };
        card.describe(document);
        self.write(&card, document.to_json());
        self.cards.push(card);
        id
    }

    pub fn duplicate(&mut self, id: &str) -> Option<String> {
        let document = self.load(id)?;
        let folder = self.find(id)?.folder.clone();
        let new = self.create(folder, &document);
        for file in document.files() {
            let _ = std::fs::create_dir_all(self.files(&new));
            let _ = std::fs::copy(self.files(id).join(&file), self.files(&new).join(&file));
        }
        Some(new)
    }

    /// To where the deleted ones are, or for ever if it was there.
    pub fn delete(&mut self, id: &str) {
        if self.find(id).is_some_and(|c| c.deleted.is_some()) {
            return self.destroy(id);
        }
        self.change(id, |c| {
            c.deleted = Some(now());
            c.pinned = false;
        });
    }

    pub fn destroy(&mut self, id: &str) {
        if !is_id(id) {
            return;
        }
        if let Err(e) = std::fs::remove_file(self.file(id)) {
            log!("notes: {id}: {e}");
        }
        let files = self.files(id);
        if files.is_dir() {
            let _ = std::fs::remove_dir_all(files);
        }
        self.cards.retain(|c| c.id != id);
    }

    /// Takes out a note in which nobody wrote anything. It is not worth keeping among the deleted ones.
    pub fn forget_empty(&mut self, id: &str) -> bool {
        let empty = self.find(id).is_some_and(|c| !c.locked && c.title.is_empty() && c.preview.is_empty() && c.picture.is_none());
        let empty = empty && self.load(id).is_some_and(|d| d.files().is_empty() && d.blocks().iter().all(|b| matches!(&**b, crate::document::Block::Line(l) if l.is_empty())));
        if empty {
            self.destroy(id);
        }
        empty
    }

    // Folders.

    fn save_folders(&self) {
        let all: Vec<Value> = self.folders.iter().map(|f| json!({ "id": f.id, "name": f.name, "parent": f.parent })).collect();
        let _ = std::fs::create_dir_all(&self.place);
        if let Err(e) = config::write_json(&self.place.join("folders.json"), &json!({ "folders": all })) {
            log!("notes: folders: {e}");
        }
    }

    pub fn add_folder(&mut self, name: &str, parent: Option<String>) -> String {
        let id = new_id();
        self.folders.push(Folder { id: id.clone(), name: name.to_owned(), parent });
        self.save_folders();
        id
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) {
        if let Some(folder) = self.folders.iter_mut().find(|f| f.id == id) {
            folder.name = name.to_owned();
            self.save_folders();
        }
    }

    /// Those that are inside of one, and what is inside of them.
    fn inside(&self, id: &str) -> Vec<String> {
        let mut out = vec![id.to_owned()];
        let mut i = 0;
        while i < out.len() {
            let more: Vec<String> = self.folders.iter().filter(|f| f.parent.as_ref() == Some(&out[i]) && !out.contains(&f.id)).map(|f| f.id.clone()).collect();
            out.extend(more);
            i += 1;
        }
        out
    }

    /// Its notes go with those deleted.
    pub fn remove_folder(&mut self, id: &str) {
        let all = self.inside(id);
        let notes: Vec<String> = self.cards.iter().filter(|c| c.deleted.is_none() && c.folder.as_ref().is_some_and(|f| all.contains(f))).map(|c| c.id.clone()).collect();
        for note in notes {
            self.change(&note, |c| (c.deleted, c.pinned, c.folder) = (Some(now()), false, None));
        }
        self.folders.retain(|f| !all.contains(&f.id));
        self.save_folders();
    }

    /// Puts a folder inside another, or outside of all. One cannot be inside itself.
    pub fn move_folder(&mut self, id: &str, parent: Option<String>) {
        if parent.as_ref().is_some_and(|p| self.inside(id).contains(p)) {
            return;
        }
        if let Some(folder) = self.folders.iter_mut().find(|f| f.id == id) {
            folder.parent = parent;
            self.save_folders();
        }
    }

    /// The folders in the order they are seen, and how far inside each one is.
    pub fn tree(&self) -> Vec<(&Folder, usize)> {
        fn walk<'a>(all: &'a [Folder], parent: Option<&str>, deep: usize, out: &mut Vec<(&'a Folder, usize)>) {
            let mut here: Vec<&Folder> = all.iter().filter(|f| f.parent.as_deref() == parent).collect();
            here.sort_by_key(|f| f.name.to_lowercase());
            for folder in here {
                if deep < 8 {
                    out.push((folder, deep));
                    walk(all, Some(&folder.id), deep + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.folders, None, 0, &mut out);
        out
    }

    /// Every tag, in order, with how many notes have it.
    pub fn tags(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for tag in self.cards.iter().filter(|c| c.deleted.is_none()).flat_map(|c| &c.tags) {
            match out.iter_mut().find(|(t, _)| t.to_lowercase() == tag.to_lowercase()) {
                Some(known) => known.1 += 1,
                None => out.push((tag.clone(), 1)),
            }
        }
        out.sort_by_key(|t| t.0.to_lowercase());
        out
    }

    // The password.

    fn lock_file(&self) -> PathBuf {
        self.place.join("lock.json")
    }

    pub fn has_password(&self) -> bool {
        self.lock_file().exists()
    }

    pub fn is_open(&self) -> bool {
        self.key.is_some()
    }

    pub fn close(&mut self) {
        self.key = None;
    }

    /// Chooses the password of all the locked ones, the first time.
    pub fn set_password(&mut self, password: &str, hint: &str) -> bool {
        let salt = safe::random::<16>();
        let Some(key) = safe::key(password, &salt) else { return false };
        // Something known, to tell a good password from a bad one.
        let Some(proof) = safe::close(&key, b"velora") else { return false };
        let _ = std::fs::create_dir_all(&self.place);
        let all = json!({ "salt": safe::to_text(&salt), "proof": safe::to_text(&proof), "hint": hint });
        if config::write_json(&self.lock_file(), &all).is_err() {
            return false;
        }
        self.key = Some(key);
        true
    }

    pub fn hint(&self) -> String {
        let all: Value = std::fs::read_to_string(self.lock_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        all["hint"].as_str().unwrap_or_default().to_owned()
    }

    pub fn unlock(&mut self, password: &str) -> bool {
        self.key = self.read_key(password);
        self.key.is_some()
    }

    fn read_key(&self, password: &str) -> Option<Key> {
        let all: Value = serde_json::from_str(&std::fs::read_to_string(self.lock_file()).ok()?).ok()?;
        let key = safe::key(password, &safe::from_text(all["salt"].as_str()?)?)?;
        (safe::open(&key, &safe::from_text(all["proof"].as_str()?)?)? == b"velora").then_some(key)
    }

    /// Locks a note, or lets everybody read it again. The password has to be known by now.
    pub fn set_locked(&mut self, id: &str, locked: bool) -> bool {
        let Some(document) = self.load(id).filter(|_| self.is_open()) else { return false };
        if locked && !document.files().is_empty() {
            return false;
        }
        let Some(card) = self.cards.iter_mut().find(|c| c.id == id) else { return false };
        card.locked = locked;
        let changed = card.changed;
        self.save(id, &document);
        self.change(id, |c| c.changed = changed);
        true
    }

    /// Brings a picture or a file into a note. Returns the name it has there.
    pub fn bring(&self, id: &str, name: &str, data: &[u8]) -> Option<String> {
        let folder = self.files(id);
        std::fs::create_dir_all(&folder).inspect_err(|e| log!("notes: {e}")).ok()?;
        let clean: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
        let clean = clean.trim().trim_end_matches('.').to_owned();
        let clean = if clean.is_empty() { "file".to_owned() } else { clean };
        let (stem, end) = clean.rsplit_once('.').map_or((clean.as_str(), String::new()), |(s, e)| (s, format!(".{e}")));
        let free = (1..).map(|n| if n == 1 { clean.clone() } else { format!("{stem} {n}{end}") }).find(|n| !folder.join(n).exists())?;
        std::fs::write(folder.join(&free), data).inspect_err(|e| log!("notes: {e}")).ok()?;
        Some(free)
    }
}

impl Card {
    pub fn describe(&mut self, document: &Document) {
        (self.title, self.preview) = document.summary();
        self.picture = document.first_picture().filter(|p| is_file(p)).map(str::to_owned);
        self.tags = document.tags();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Style;

    fn library() -> Library {
        let place = std::env::temp_dir().join(format!("velora-notes-{}", new_id()));
        Library::open(place)
    }

    fn done(library: Library) {
        let _ = std::fs::remove_dir_all(&library.place);
    }

    fn note(text: &str) -> Document {
        Document::from_text(text, false)
    }

    #[test]
    fn notes_are_there_the_next_time() {
        let mut one = library();
        let folder = one.add_folder("Work", None);
        let id = one.create(Some(folder.clone()), &note("Meeting\nAt five #office"));
        one.change(&id, |c| c.pinned = true);
        let two = Library::open(one.place.clone());
        assert_eq!(two.cards, one.cards);
        assert_eq!((two.folders.len(), two.tags()), (1, vec![("office".to_owned(), 1)]));
        let card = two.find(&id).unwrap();
        assert_eq!((card.title.as_str(), card.preview.as_str(), card.pinned), ("Meeting", "At five #office", true));
        assert_eq!(two.load(&id).unwrap().to_text(), "Meeting\nAt five #office");
        done(one);
    }

    #[test]
    fn deleted_ones_wait_a_month() {
        let mut one = library();
        let id = one.create(None, &note("Bye"));
        one.delete(&id);
        assert!(one.find(&id).unwrap().deleted.is_some());
        one.change(&id, |c| c.deleted = None);
        one.delete(&id);
        one.change(&id, |c| c.deleted = Some(now() - KEPT - 10));
        let two = Library::open(one.place.clone());
        assert!(two.cards.is_empty() && !one.file(&id).exists());
        let id = one.create(None, &note(""));
        assert!(one.forget_empty(&id));
        let id = one.create(None, &note("x"));
        assert!(!one.forget_empty(&id));
        done(one);
    }

    #[test]
    fn folders_are_inside_of_others_and_never_of_themselves() {
        let mut one = library();
        let a = one.add_folder("b", None);
        let b = one.add_folder("a", Some(a.clone()));
        one.move_folder(&a, Some(b.clone()));
        assert_eq!(one.tree().iter().map(|(f, d)| (f.name.as_str(), *d)).collect::<Vec<_>>(), [("b", 0), ("a", 1)]);
        let id = one.create(Some(b), &note("In"));
        one.remove_folder(&a);
        assert!(one.folders.is_empty() && one.find(&id).unwrap().deleted.is_some());
        done(one);
    }

    #[test]
    fn a_locked_note_says_nothing_in_its_file() {
        let mut one = library();
        let id = one.create(None, &note("Bank\nThe number is 1234"));
        assert!(!one.set_locked(&id, true));
        assert!(one.set_password("open sesame", "a cave"));
        assert!(one.set_locked(&id, true));
        let file = std::fs::read_to_string(one.file(&id)).unwrap();
        assert!(!file.contains("1234") && file.contains("Bank"));
        let mut two = Library::open(one.place.clone());
        assert!(two.load(&id).is_none() && two.find(&id).unwrap().preview.is_empty());
        assert_eq!(two.hint(), "a cave");
        assert!(!two.unlock("open") && two.unlock("open sesame"));
        assert_eq!(two.load(&id).unwrap().to_text(), "Bank\nThe number is 1234");
        two.save(&id, &note("Bank\nThe number is 5678"));
        assert!(two.set_locked(&id, false));
        assert!(std::fs::read_to_string(two.file(&id)).unwrap().contains("5678"));
        done(one);
    }

    #[test]
    fn files_keep_inside_their_folder() {
        let mut one = library();
        let id = one.create(None, &note("x"));
        assert_eq!(one.bring(&id, "a/b\\c.png", b"1").as_deref(), Some("a_b_c.png"));
        assert_eq!(one.bring(&id, "a_b_c.png", b"2").as_deref(), Some("a_b_c 2.png"));
        assert_eq!(one.bring(&id, "..", b"3").as_deref(), Some("file"));
        assert!(is_file("a.png") && !is_file("..\\a.png") && !is_file(".."));
        let mut document = note("x");
        document.insert_block(crate::document::Block::File("a_b_c.png".into()));
        document.set_style(Style::Body);
        one.save(&id, &document);
        let copy = one.duplicate(&id).unwrap();
        assert!(one.files(&copy).join("a_b_c.png").exists());
        done(one);
    }
}
