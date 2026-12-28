//! The settings of Windows, for doing without its own Settings application, which needs Explorer.
//!
//! Each page describes what there is as plain rows, and carries out what the user changes in them. Both happen on another
//! thread, because Windows may take seconds to answer. [`crate::rows`] draws every page in the same way.

pub mod helper;
mod releases;
mod text;
mod updates;
mod access;
mod accounts;
mod advanced;
mod apps;
mod bluetooth;
mod devices;
mod display;
mod network;
mod power;
mod security;
mod sound;
mod spi;
mod storage;
mod time;

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use velora_core::log;
use velora_core::theme::schema::Text;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub primary: bool,
    /// Asked before doing it.
    pub question: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    None,
    /// Something to read.
    Value(String),
    Switch(bool),
    Choice { options: Vec<String>, at: Option<usize> },
    /// From 0 to 1, and how it reads.
    Slider { at: f32, label: String },
    Buttons(Vec<Button>),
    /// From 0 to 1, or `None` when nobody knows how much is left.
    Progress(Option<f32>),
    /// Something to write, and what it says while it is empty.
    Field { text: String, hint: String },
    /// Something to write that nobody should read, and what it says meanwhile.
    Secret(String),
}

/// What the user did to a row.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Switch(bool),
    Choose(usize),
    Slide(f32),
    Press(usize),
    Write(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// How its page knows it.
    pub key: String,
    pub glyph: Option<char>,
    pub title: String,
    pub detail: String,
    /// How full something is, from 0 to 1.
    pub bar: Option<f32>,
    pub control: Control,
}

impl Row {
    pub fn new(key: impl Into<String>, title: impl Into<String>, control: Control) -> Self {
        Self { key: key.into(), glyph: None, title: title.into(), detail: String::new(), bar: None, control }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn bar(mut self, full: f32) -> Self {
        self.bar = Some(full);
        self
    }

    pub fn glyph(mut self, glyph: char) -> Self {
        self.glyph = Some(glyph);
        self
    }
}

pub fn buttons<const N: usize>(labels: [&str; N]) -> Control {
    Control::Buttons(labels.iter().map(|l| Button { label: l.to_string(), primary: false, question: None }).collect())
}

pub fn primary(label: &str) -> Control {
    Control::Buttons(vec![Button { label: label.to_owned(), primary: true, question: None }])
}

/// A button that asks first.
pub fn careful(label: &str, question: String) -> Control {
    Control::Buttons(vec![Button { label: label.to_owned(), primary: false, question: Some(question) }])
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub title: String,
    pub note: String,
    pub rows: Vec<Row>,
    /// What to say when there are no rows. Without it the group is not shown.
    pub empty: String,
}

impl Group {
    pub fn new(title: impl Into<String>, rows: Vec<Row>) -> Self {
        Self { title: title.into(), rows, ..Self::default() }
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    pub fn empty(mut self, text: impl Into<String>) -> Self {
        self.empty = text.into();
        self
    }
}

/// What a page has now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub groups: Vec<Group>,
    /// Milliseconds until it is worth looking again, while something is going on.
    pub again: Option<u32>,
}

impl From<Vec<Group>> for Shown {
    fn from(groups: Vec<Group>) -> Self {
        Self { groups, again: None }
    }
}

/// How to go back, for what may leave the screen black. Without an answer in a few seconds, it is done.
pub type Undo = Box<dyn FnOnce() + Send>;

/// How a change went.
#[derive(Default)]
pub enum Done {
    #[default]
    Well,
    /// The user has to confirm that everything can still be seen.
    Unsure(Undo),
}

/// Why it could not be done, for the user.
pub type Answer = Result<Done, String>;

#[derive(Debug)]
pub struct Panel {
    pub name: &'static str,
    pub title: Text,
    pub glyph: char,
    /// What else it is looked for by, in both languages.
    pub words: &'static str,
    pub read: fn() -> Shown,
    pub change: fn(&str, Change) -> Answer,
}

pub const PANELS: &[Panel] = &[updates::PANEL, display::PANEL, sound::PANEL, network::PANEL, devices::PANEL, power::PANEL, storage::PANEL, time::PANEL, apps::PANEL, accounts::PANEL, security::PANEL, access::PANEL, advanced::PANEL];

/// What the other thread tells the window.
pub enum Report {
    Shown(&'static str, Shown),
    Trouble(String),
    Unsure(Undo),
}

enum Job {
    Read(&'static Panel),
    Change(&'static Panel, String, Change),
    Undo(Undo),
}

type Queue = Arc<(Mutex<VecDeque<Job>>, Condvar)>;

/// The thread that talks to Windows.
pub struct Worker {
    queue: Queue,
}

impl Worker {
    /// Reports arrive at `window` as `message`, with a `Box<Report>` in `lParam`.
    pub fn new(window: HWND, message: u32) -> Self {
        let queue = Queue::default();
        let (jobs, window) = (queue.clone(), window.0 as isize);
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let tell = |report: Report| {
                let raw = Box::into_raw(Box::new(report));
                let sent = unsafe { PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(raw as isize)) };
                if sent.is_err() {
                    // The window is not there any more.
                    drop(unsafe { Box::from_raw(raw) });
                }
            };
            loop {
                let job = {
                    let (list, arrived) = &*jobs;
                    let mut list = arrived.wait_while(list.lock().unwrap(), |l| l.is_empty()).unwrap();
                    list.pop_front().unwrap()
                };
                match job {
                    Job::Read(panel) => tell(Report::Shown(panel.name, (panel.read)())),
                    Job::Change(panel, key, change) => {
                        match (panel.change)(&key, change) {
                            Ok(Done::Well) => {}
                            Ok(Done::Unsure(undo)) => tell(Report::Unsure(undo)),
                            Err(trouble) => {
                                log!("{} {key}: {trouble}", panel.name);
                                tell(Report::Trouble(trouble));
                            }
                        }
                        tell(Report::Shown(panel.name, (panel.read)()));
                    }
                    Job::Undo(undo) => undo(),
                }
            }
        });
        Self { queue }
    }

    fn add(&self, job: Job) {
        let (list, arrived) = &*self.queue;
        let mut list = list.lock().unwrap();
        // Only the last place of a slider matters, and one look at a page is enough.
        list.retain(|waiting| match (waiting, &job) {
            (Job::Read(a), Job::Read(b)) => a.name != b.name,
            (Job::Change(a, key, Change::Slide(_)), Job::Change(b, new, Change::Slide(_))) => a.name != b.name || key != new,
            _ => true,
        });
        list.push_back(job);
        arrived.notify_one();
    }

    pub fn read(&self, panel: &'static Panel) {
        self.add(Job::Read(panel));
    }

    pub fn change(&self, panel: &'static Panel, key: String, change: Change) {
        self.add(Job::Change(panel, key, change));
    }

    pub fn undo(&self, undo: Undo) {
        self.add(Job::Undo(undo));
    }
}

/// Tells the programs that are open that something of Windows is not as it was.
fn tell_everyone(what: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
    let what = windows::core::HSTRING::from(what);
    unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 500, None) };
}

/// Runs a program of Windows without its window, and returns what it writes.
fn output(program: &str, arguments: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let done = std::process::Command::new(program).args(arguments).creation_flags(NO_WINDOW).output().ok()?;
    done.status.success().then(|| String::from_utf8_lossy(&done.stdout).into_owned())
}

/// Restarts Windows, letting programs save their work.
fn restart() -> Result<(), String> {
    use windows::Win32::System::Shutdown::{EWX_REBOOT, EWX_RESTARTAPPS};
    velora_core::session::end(EWX_REBOOT | EWX_RESTARTAPPS).map_err(|e| e.message())
}

/// Changes one row of a page without its window, and writes how the page is after it: `file page key kind value`.
#[cfg(debug_assertions)]
pub fn try_out(words: &[String]) {
    let [file, name, rest @ ..] = words else { return };
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let Some(panel) = PANELS.iter().find(|p| p.name == name) else { return };
    let mut told = String::new();
    if let [key, kind, value] = rest {
        let change = match kind.as_str() {
            "switch" => Change::Switch(value == "on"),
            "choose" => Change::Choose(value.parse().unwrap_or(0)),
            "slide" => Change::Slide(value.parse().unwrap_or(0.0)),
            "press" => Change::Press(value.parse().unwrap_or(0)),
            _ => Change::Write(value.clone()),
        };
        told = match (panel.change)(key, change) {
            Ok(Done::Well) => "well".into(),
            Ok(Done::Unsure(undo)) => {
                std::thread::sleep(std::time::Duration::from_secs(3));
                let meanwhile = format!("{:?}", (panel.read)().groups.first().map(|g| g.rows.iter().map(|r| r.control.clone()).collect::<Vec<_>>()));
                undo();
                format!("unsure, meanwhile {meanwhile}")
            }
            Err(why) => format!("trouble: {why}"),
        };
    }
    let mut shown = (panel.read)();
    while shown.again.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(400));
        shown = (panel.read)();
    }
    let rows = shown.groups.iter().flat_map(|g| &g.rows).map(|r| format!("{} | {} | {} | {:?}", r.key, r.title, r.detail, r.control));
    let _ = std::fs::write(file, std::iter::once(told).chain(rows).collect::<Vec<_>>().join("\n"));
}

/// The part after `prefix` of the key of a row, such as the device in `device:12`.
pub fn part<'a>(key: &'a str, prefix: &str) -> Option<&'a str> {
    key.strip_prefix(prefix)?.strip_prefix(':')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_have_names_of_their_own() {
        for (i, panel) in PANELS.iter().enumerate() {
            assert!(PANELS[..i].iter().all(|p| p.name != panel.name), "{}", panel.name);
            assert_eq!(crate::pages::PAGES.iter().filter(|p| p.name == panel.name).count(), 1, "{}", panel.name);
        }
    }

    /// Whatever this computer has, each page can be read, and its rows can be told apart.
    #[test]
    fn every_page_can_be_read_here() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        for panel in PANELS {
            let started = std::time::Instant::now();
            let shown = (panel.read)();
            let keys: Vec<&str> = shown.groups.iter().flat_map(|g| &g.rows).map(|r| r.key.as_str()).collect();
            println!("{}: {} groups, {} rows, {} ms", panel.name, shown.groups.len(), keys.len(), started.elapsed().as_millis());
            for (i, key) in keys.iter().enumerate() {
                assert!(!keys[..i].contains(key), "{} has {key} twice", panel.name);
            }
            for group in &shown.groups {
                println!("  [{}] {}", group.title, group.note);
                for row in &group.rows {
                    println!("    {} | {} | {} | {:?}", row.key, row.title, row.detail, row.control);
                }
            }
        }
    }
}
