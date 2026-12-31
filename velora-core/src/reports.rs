//! What is kept when a program of Velora fails: closes on its own, or stops answering.
//!
//! The one that fails cannot be trusted with much, so it only asks for help. Another process of Velora looks at it from
//! outside, writes down what happened, and asks the user whether to send it, unless they have said yes once for all.
//! Nothing leaves the computer without that answer. Each report is one file that can be read whole: where each thread was, and nothing of what it was working
//! with. A dump of its memory would say more, but nobody could tell what is in it.

use crate::config::{self, Config};
use crate::win::{Handle, from_wide, process_path, window_pid};
use crate::{ipc, log, net, process, reg};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW, EnumDisplayDevicesW};
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::SystemInformation::{GetSystemTime, IMAGE_FILE_MACHINE_AMD64};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, IsHungAppWindow, IsWindowVisible};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

/// The program that looks at the others and asks the user.
const HELPER: &str = "velora-settings.exe";
/// `<process> <thread> <address of what Windows says>`: it has just failed, and waits.
pub const FAULT: &str = "--fault";
/// `<process>`: it does not answer.
pub const HANG: &str = "--hang";
/// Asks about the reports that nobody has answered yet.
pub const ASK: &str = "--reports";

/// Where they are received.
const RECEIVER: &str = "https://report.velora-desktop.dev/v1/reports";
/// The most that is taken there, and a little less.
const LARGEST: usize = 240 * 1024;

/// How many are kept, and for how long.
const MOST: usize = 30;
const LONGEST: Duration = Duration::from_secs(60 * 24 * 3600);
/// Lines of its log.
const LINES: usize = 40;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Velora itself saw that something was wrong.
    Panic,
    /// Windows stopped it.
    Exception,
    /// It does not answer.
    Hang,
    /// It ended with an error, and nobody saw which.
    Ended,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    #[default]
    Waiting,
    /// Yes, now or once for all.
    Accepted,
    Refused,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Report {
    /// Of this file, for whoever reads it.
    pub format: u32,
    pub id: String,
    /// UTC.
    pub when: String,
    pub kind: Kind,
    /// The program, without its ending.
    pub component: String,
    pub version: String,
    pub what: String,
    /// File and line, when they are known.
    pub place: String,
    /// Where it was, from the inside out: each module, and how far into it.
    pub stack: Vec<String>,
    /// The same of its other threads: what the one that failed was waiting for may be in one of them.
    #[serde(default)]
    pub others: Vec<Vec<String>>,
    /// How many times the same has happened in this version.
    pub times: u32,
    pub seconds_open: u64,
    pub windows: String,
    pub graphics: String,
    pub screens: Vec<String>,
    pub language: String,
    pub log: Vec<String>,
    pub answer: Answer,
    /// When it was sent, in UTC, or nothing if it is still here.
    #[serde(default)]
    pub sent: String,
}

impl Report {
    fn new(kind: Kind, component: &str, pid: u32) -> Self {
        let t = unsafe { GetSystemTime() };
        Self {
            format: 1,
            id: format!("{:04}{:02}{:02}-{:02}{:02}{:02}-{component}-{pid}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond),
            when: format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond),
            kind,
            component: component.to_owned(),
            version: crate::releases::version().into(),
            what: String::new(),
            place: String::new(),
            stack: Vec::new(),
            others: Vec::new(),
            times: 1,
            seconds_open: 0,
            windows: windows_version(),
            graphics: graphics(),
            screens: crate::backdrop::monitors().iter().map(|m| format!("{}x{} {:.0} %", m.rect.right - m.rect.left, m.rect.bottom - m.rect.top, m.scale * 100.0)).collect(),
            language: crate::i18n::current().code.into(),
            log: last_lines(component),
            answer: Answer::Waiting,
            sent: String::new(),
        }
    }

    /// What makes two failures the same one.
    fn signature(&self) -> (Kind, &str, &str, &str) {
        // The deepest place that is of Velora, or whatever there is.
        let own = self.stack.iter().find(|f| f.starts_with("velora-")).or(self.stack.first());
        let place = if self.place.is_empty() { own.map_or(self.what.as_str(), |f| f) } else { &self.place };
        (self.kind, &self.component, &self.version, place)
    }

    /// As people call it.
    pub fn name(&self) -> String {
        let program = format!("{}.exe", self.component);
        let known = crate::components::ALL.iter().find(|c| c.program == program).map(|c| c.title().to_owned());
        known.unwrap_or_else(|| {
            let short = self.component.strip_prefix("velora-").unwrap_or(&self.component);
            match short {
                "desktop" => crate::i18n::tr("the desktop", "el escritorio").into(),
                "dock" => crate::i18n::tr("the Dock", "el Dock").into(),
                "keys" => crate::i18n::tr("the keyboard shortcuts", "los atajos de teclado").into(),
                "setup" => crate::i18n::tr("the installer", "el instalador").into(),
                other => other.to_owned(),
            }
        })
    }
}

// Where they are kept.

pub fn folder() -> PathBuf {
    log::data_dir().join("reports")
}

fn file(id: &str) -> PathBuf {
    folder().join(format!("{id}.json"))
}

/// Those there are, the newest first.
pub fn all() -> Vec<Report> {
    let files = fs::read_dir(folder()).into_iter().flatten().flatten().map(|e| e.path());
    let mut found: Vec<Report> = files
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| serde_json::from_str(&fs::read_to_string(p).ok()?).ok())
        .collect();
    found.sort_by(|a, b| b.id.cmp(&a.id));
    found
}

pub fn waiting() -> Vec<Report> {
    all().into_iter().filter(|r| r.answer == Answer::Waiting).collect()
}

fn write(report: &Report) -> std::io::Result<()> {
    config::write_json(&file(&report.id), &serde_json::to_value(report)?)
}

pub fn remove(id: &str) {
    let _ = fs::remove_file(file(id));
}

pub fn remove_all() {
    all().iter().for_each(|r| remove(&r.id));
}

/// Those that the user wants to send and have not gone yet.
fn leaving() -> Vec<Report> {
    all().into_iter().filter(|r| r.answer == Answer::Accepted && r.sent.is_empty()).collect()
}

/// Whether there is something to ask or to send.
pub fn is_pending() -> bool {
    !waiting().is_empty() || !leaving().is_empty()
}

/// Sends what the user has said yes to. What cannot go now stays for the next time.
pub fn send_accepted() {
    // While it is being written nothing goes out, unless somebody says so.
    if cfg!(debug_assertions) && std::env::var_os("VELORA_SEND_REPORTS").is_none() {
        return;
    }
    for mut report in leaving() {
        let text = parcel(&report).to_string();
        match net::send(RECEIVER, "application/json", &text) {
            Ok(()) => crate::log!("report {} sent", report.id),
            // It is not wanted there, and it would not be the next time either.
            Err(net::Failure::Status(code @ (400 | 413 | 415 | 422))) => crate::log!("report {} not taken: {code}", report.id),
            Err(e) => return crate::log!("report {} not sent: {e:?}", report.id),
        }
        report.sent = moment();
        // Deleted meanwhile, it does not come back.
        if file(&report.id).exists() {
            let _ = write(&report);
        }
    }
}

/// Now, in UTC.
fn moment() -> String {
    let t = unsafe { GetSystemTime() };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// What a failure that had already happened becomes when it happens again, when nobody has to be asked. The same one is
/// sent once a day at most.
fn again(same: &mut Report) {
    let is_of_today = !same.sent.is_empty() && same.sent.get(..10) == same.when.get(..10);
    if same.answer != Answer::Accepted || !is_of_today {
        same.sent.clear();
    }
    same.answer = Answer::Accepted;
}

/// Keeps a report. The same failure again only counts, and `false` says that there is nothing new to ask or to send.
fn keep(mut report: Report) -> bool {
    let _ = fs::create_dir_all(folder());
    let by_itself = Config::load().reports.ask == "auto";
    if by_itself {
        report.answer = Answer::Accepted;
    }
    let before = all();
    if let Some(same) = before.iter().find(|r| r.signature() == report.signature()) {
        let mut same = same.clone();
        same.times += 1;
        same.when = std::mem::take(&mut report.when);
        remove(&report.id);
        if by_itself {
            again(&mut same);
        }
        let _ = write(&same);
        return same.answer == Answer::Waiting || (by_itself && same.sent.is_empty());
    }
    let old = |r: &&Report| {
        let written = file(&r.id).metadata().and_then(|m| m.modified()).ok();
        written.and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age > LONGEST)
    };
    before.iter().filter(old).chain(before.iter().skip(MOST - 1)).for_each(|r| remove(&r.id));
    match write(&report) {
        Ok(()) => true,
        Err(e) => {
            log::write(&format!("report: {e}"));
            false
        }
    }
}

/// Whether the user wants any of this.
fn wanted() -> bool {
    Config::load().reports.ask != "never"
}

/// Notes down what the user said.
pub fn answer(id: &str, answer: Answer) {
    if let Some(mut report) = all().into_iter().find(|r| r.id == id) {
        report.answer = answer;
        let _ = write(&report);
    }
}

/// A report as it would travel, no longer than what is taken where it goes.
pub fn parcel(report: &Report) -> Value {
    let mut report = report.clone();
    let cut = |text: &mut String, most: usize| {
        if let Some((end, _)) = text.char_indices().nth(most) {
            text.truncate(end);
        }
    };
    cut(&mut report.what, 1000);
    cut(&mut report.place, 250);
    cut(&mut report.graphics, 150);
    report.log.iter_mut().for_each(|line| cut(line, 450));
    report.stack.iter_mut().chain(report.others.iter_mut().flatten()).for_each(|line| cut(line, 200));
    report.component.retain(|c| c.is_ascii_alphanumeric() || c == '-');
    report.id.retain(|c| c.is_ascii_alphanumeric() || c == '-');
    loop {
        let mut whole = serde_json::to_value(&report).unwrap_or_default();
        // Said to this computer, and to nobody else.
        if let Some(fields) = whole.as_object_mut() {
            fields.remove("answer");
            fields.remove("sent");
        }
        // The threads that did not fail are what matters least.
        if report.others.is_empty() || whole.to_string().len() <= LARGEST {
            return whole;
        }
        report.others.truncate(report.others.len() / 2);
    }
}

// What is not said.

/// Takes out of a text what says who the user is or what they were working with: names of files, the user, the computer
/// and addresses of mail. Where it happened in Windows or in Velora stays.
pub fn scrub(text: &str) -> String {
    let own = |name: &str| std::env::var(name).unwrap_or_default();
    scrub_as(text, &own("USERNAME"), &own("COMPUTERNAME"))
}

fn scrub_as(text: &str, user: &str, computer: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.char_indices().find(|(i, _)| begins_path(rest, *i)).map(|(i, _)| i) {
        out += &rest[..at];
        let path = &rest[at..];
        // Until something that a path does not have, or that ends it where Velora writes one.
        let end = path.char_indices().skip(2).find(|(i, c)| matches!(c, '"' | '<' | '>' | '|' | '\n' | '\t' | '»') || *c == ':' || (*c == ',' && path[i + 1..].starts_with(' '))).map_or(path.len(), |(i, _)| i);
        out += &place_only(&path[..end]);
        rest = &path[end..];
    }
    out += rest;
    let words: Vec<String> = out.split(' ').map(|w| if is_mail(w) { "<mail>".to_owned() } else { w.to_owned() }).collect();
    let mut out = words.join(" ");
    for (name, instead) in [(user, "<user>"), (computer, "<computer>")] {
        // A name of two letters would be found inside of anything.
        if name.chars().count() > 2 {
            out = replace_any_case(&out, name, instead);
        }
    }
    out
}

fn begins_path(text: &str, at: usize) -> bool {
    let bytes = &text.as_bytes()[at..];
    let before = text[..at].chars().next_back();
    let drive = bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/');
    let share = bytes.starts_with(br"\\") && bytes.get(2).is_some_and(|b| b.is_ascii_alphanumeric());
    (drive || share) && before.is_none_or(|c| !c.is_alphanumeric())
}

/// A path without what the user called things.
fn place_only(path: &str) -> String {
    let low = path.to_lowercase().replace('/', "\\");
    const KNOWN: [&str; 4] = [r":\windows", r":\program files", r"\programs\velora", r"\velora-"];
    if KNOWN.iter().any(|k| low.contains(k)) && !low.contains(r"\reports\") {
        // From where it is known, whoever it belongs to.
        let from = low.find(r"\programs\velora").or_else(|| low.find(r"\velora-"));
        return from.filter(|_| !low.contains(r":\program files") && !low.contains(r":\windows")).map_or_else(|| path.to_owned(), |i| format!("…{}", &path[i..]));
    }
    let ending = path.rsplit(['\\', '/']).next().and_then(|n| n.rsplit_once('.')).map(|(_, e)| e).filter(|e| e.len() <= 8 && e.chars().all(char::is_alphanumeric));
    ending.map_or("<path>".into(), |e| format!("<path>.{e}"))
}

fn is_mail(word: &str) -> bool {
    word.split_once('@').is_some_and(|(name, place)| !name.is_empty() && place.contains('.') && !place.starts_with('.'))
}

fn replace_any_case(text: &str, what: &str, with: &str) -> String {
    let (low, what) = (text.to_lowercase(), what.to_lowercase());
    // Some letters change their length with their case; then only what is written the same is found.
    if low.len() != text.len() {
        return text.replace(&what, with);
    }
    let (mut out, mut from) = (String::new(), 0);
    for (at, _) in low.match_indices(&what) {
        out += &text[from..at];
        out += with;
        from = at + what.len();
    }
    out + &text[from..]
}

/// The end of the log of a program.
fn last_lines(component: &str) -> Vec<String> {
    let name = component.strip_prefix("velora-").unwrap_or(component);
    let text = fs::read(log::data_dir().join(format!("{name}.log"))).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(LINES)..].iter().map(|l| scrub(&l.chars().take(400).collect::<String>())).collect()
}

// The computer.

fn windows_version() -> String {
    const PLACE: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let text = |name: &str| reg::string(HKEY_LOCAL_MACHINE, PLACE, name).unwrap_or_default();
    let revision = reg::dword(HKEY_LOCAL_MACHINE, PLACE, "UBR").unwrap_or_default();
    let name = if crate::win::windows_build() >= 22000 { "11" } else { "10" };
    format!("Windows {name} {} {} ({}.{revision})", text("EditionID"), text("DisplayVersion"), text("CurrentBuildNumber"))
}

fn graphics() -> String {
    let mut i = 0;
    loop {
        let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if !unsafe { EnumDisplayDevicesW(None, i, &mut device, 0) }.as_bool() {
            return String::new();
        }
        if device.StateFlags.contains(DISPLAY_DEVICE_PRIMARY_DEVICE) {
            return from_wide(&device.DeviceString);
        }
        i += 1;
    }
}

// From inside the one that fails.

static SELF: OnceLock<String> = OnceLock::new();
static STARTED: OnceLock<Instant> = OnceLock::new();
/// The command that asks for help, ready since the beginning: when something goes wrong there may be no memory for it.
static LINE: Mutex<Vec<u16>> = Mutex::new(Vec::new());
static LOOKED_AT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Wakes the thread that asks for help, which is there since the beginning: the one that fails may have no room left.
static CALL: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ABOUT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// The thread that is failing. Another one that fails meanwhile waits for it.
static FAILING: AtomicU32 = AtomicU32::new(0);

fn component_name() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.file_stem().unwrap_or_default().to_string_lossy().to_lowercase()
}

fn helper() -> Option<PathBuf> {
    process::component(HELPER)
}

/// From now on, whatever goes wrong here is written down.
pub fn watch_this() {
    let words: Vec<String> = std::env::args().skip(1).take(1).collect();
    // The one that looks at the others does not look at itself, or it could go on forever.
    if words.first().is_some_and(|w| [FAULT, HANG, ASK].contains(&w.as_str())) {
        return;
    }
    let _ = SELF.set(component_name());
    let _ = STARTED.set(Instant::now());
    // The one of now, before another takes its place.
    let _ = crate::releases::version();
    std::panic::set_hook(Box::new(on_panic));
    if let Some(helper) = helper() {
        let mut line: Vec<u16> = format!("\"{}\" {FAULT} {} ", helper.display(), std::process::id()).encode_utf16().collect();
        // Room for the numbers that are still to come.
        line.reserve(64);
        *LINE.lock().unwrap() = line;
        let name = HSTRING::from(event_name(std::process::id()));
        unsafe {
            if let (Ok(looked), Ok(call)) = (CreateEventW(None, true, false, &name), CreateEventW(None, false, false, None))
                && let Ok(thread) = CreateThread(None, 64 * 1024, Some(ask_for_help), None, STACK_SIZE_PARAM_IS_A_RESERVATION, None)
            {
                LOOKED_AT.store(looked.0, Ordering::SeqCst);
                CALL.store(call.0, Ordering::SeqCst);
                let _ = CloseHandle(thread);
                SetUnhandledExceptionFilter(Some(on_exception));
                // When the stack is full, there is still room to call it.
                let mut room = 16 * 1024;
                let _ = SetThreadStackGuarantee(&mut room);
            }
        }
    }
    ipc::post(ipc::DESKTOP_CLASS, ipc::watch_message(), WPARAM(std::process::id() as usize), LPARAM(0));
    #[cfg(debug_assertions)]
    fail_on_purpose();
}

fn event_name(pid: u32) -> String {
    format!("Local\\Velora.Report.{pid}")
}

fn on_panic(info: &std::panic::PanicHookInfo) {
    log::write(&format!("PANIC {info}"));
    let text = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned());
    let place = info.location().map(|l| format!("{}:{}", short_place(l.file()), l.line())).unwrap_or_default();
    if !wanted() {
        return;
    }
    let mut report = Report::new(Kind::Panic, SELF.get().map_or("velora", |s| s), std::process::id());
    report.what = scrub(&text.unwrap_or_else(|| "panic".into()));
    report.place = place;
    report.stack = own_stack();
    report.seconds_open = STARTED.get().map_or(0, |t| t.elapsed().as_secs());
    if keep(report) {
        offer();
    }
}

/// The path of a source file from its package on, whoever compiled it.
fn short_place(file: &str) -> String {
    let file = file.replace('/', "\\");
    let from = file.find(r"\velora-").map(|i| i + 1).or_else(|| file.rfind(r"\src\").and_then(|i| file[..i].rfind('\\')).map(|i| i + 1));
    from.map_or(file.clone(), |i| file[i..].to_owned())
}

fn own_stack() -> Vec<String> {
    let mut frames = [std::ptr::null_mut(); 60];
    let count = unsafe { RtlCaptureStackBackTrace(0, &mut frames, None) } as usize;
    frames[..count]
        .iter()
        .map(|address| unsafe {
            let mut module = HMODULE::default();
            let how = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
            if GetModuleHandleExW(how, PCWSTR(address.cast()), &mut module).is_err() {
                return format!("{address:p}");
            }
            let mut name = [0u16; 512];
            GetModuleFileNameW(Some(module), &mut name);
            frame(&from_wide(&name), *address as u64 - module.0 as u64)
        })
        .collect()
}

fn frame(module: &str, offset: u64) -> String {
    format!("{}+{offset:#x}", module.rsplit('\\').next().unwrap_or_default().to_lowercase())
}

/// Windows calls it when something fails that nobody expected. It waits until somebody has looked at it.
unsafe extern "system" fn on_exception(about: *const EXCEPTION_POINTERS) -> i32 {
    unsafe {
        let me = GetCurrentThreadId();
        match FAILING.compare_exchange(0, me, Ordering::SeqCst, Ordering::SeqCst) {
            // It failed again meanwhile.
            Err(who) if who == me => return EXCEPTION_EXECUTE_HANDLER,
            Err(_) => Sleep(INFINITE),
            Ok(_) => {}
        }
        ABOUT.store(about as *mut c_void, Ordering::SeqCst);
        if SetEvent(HANDLE(CALL.load(Ordering::SeqCst))).is_ok() {
            WaitForSingleObject(HANDLE(LOOKED_AT.load(Ordering::SeqCst)), 20_000);
        }
        // The program ends with what went wrong as its code, and whoever looks after it knows.
        EXCEPTION_EXECUTE_HANDLER
    }
}

/// The thread that is called when another one fails: starts the program that looks at this one from outside.
unsafe extern "system" fn ask_for_help(_: *mut c_void) -> u32 {
    unsafe {
        // Its event is not there until this thread is.
        while CALL.load(Ordering::SeqCst).is_null() {
            Sleep(1);
        }
        WaitForSingleObject(HANDLE(CALL.load(Ordering::SeqCst)), INFINITE);
        let Ok(mut line) = LINE.try_lock() else { return 1 };
        write_number(&mut line, FAILING.load(Ordering::SeqCst) as u64);
        line.push(b' ' as u16);
        write_number(&mut line, ABOUT.load(Ordering::SeqCst) as u64);
        line.push(0);
        let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut started = PROCESS_INFORMATION::default();
        let mut run = |how: PROCESS_CREATION_FLAGS| CreateProcessW(None, Some(PWSTR(line.as_mut_ptr())), None, None, false, how, None, None, &startup, &mut started);
        let looked = HANDLE(LOOKED_AT.load(Ordering::SeqCst));
        if run(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| run(PROCESS_CREATION_FLAGS(0))).is_ok() {
            // If the helper fails too, there is nothing to wait for.
            WaitForMultipleObjects(&[looked, started.hProcess], false, 20_000);
        }
        let _ = SetEvent(looked);
        0
    }
}

const EXCEPTION_EXECUTE_HANDLER: i32 = 1;

/// In the room there already is.
fn write_number(line: &mut Vec<u16>, number: u64) {
    let mut digits = [0u16; 20];
    let (mut at, mut rest) = (20, number);
    loop {
        at -= 1;
        digits[at] = b'0' as u16 + (rest % 10) as u16;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    line.extend_from_slice(&digits[at..]);
}

// From outside.

/// The same program that failed, looked at by another.
struct Patient {
    process: Handle,
    pid: u32,
    component: String,
}

impl Patient {
    fn open(pid: u32) -> Option<Self> {
        let rights = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_SYNCHRONIZE;
        let process = Handle(unsafe { OpenProcess(rights, false, pid) }.inspect_err(|e| crate::log!("look at {pid}: {e}")).ok()?);
        let component = process_path(pid)?.file_stem()?.to_string_lossy().to_lowercase();
        component.starts_with("velora-").then_some(Self { process, pid, component })
    }

    fn read<T: Default>(&self, address: u64) -> Option<T> {
        let mut value = T::default();
        unsafe { ReadProcessMemory(self.process.0, address as *const c_void, (&raw mut value).cast(), size_of::<T>(), None) }.ok()?;
        Some(value)
    }

    fn seconds_open(&self) -> u64 {
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        if unsafe { GetProcessTimes(self.process.0, created, exited, kernel, user) }.is_err() {
            return 0;
        }
        let began = (times[0].dwHighDateTime as u64) << 32 | times[0].dwLowDateTime as u64;
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000);
        now.saturating_sub(began) / 10_000_000
    }

    /// The thread with a window that does not answer, or else the first one.
    fn stuck_thread(&self) -> Option<u32> {
        unsafe extern "system" fn look(hwnd: HWND, found: LPARAM) -> BOOL {
            unsafe {
                let stuck = IsWindowVisible(hwnd).as_bool() && IsHungAppWindow(hwnd).as_bool();
                if stuck {
                    *(found.0 as *mut bool) = true;
                }
                (!stuck).into()
            }
        }
        let threads = threads(self.pid);
        let stuck = threads.iter().find(|t| {
            let mut found = false;
            let _ = unsafe { EnumThreadWindows(**t, Some(look), LPARAM(&raw mut found as isize)) };
            found
        });
        stuck.or(threads.first()).copied()
    }

    /// Where a thread is, from the state of its processor. It has to be still meanwhile.
    fn stack(&self, thread: HANDLE, context: &mut CONTEXT) -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let flat = |offset: u64| ADDRESS64 { Offset: offset, Mode: AddrModeFlat, ..Default::default() };
            let mut place = STACKFRAME64 { AddrPC: flat(context.Rip), AddrFrame: flat(context.Rbp), AddrStack: flat(context.Rsp), ..Default::default() };
            while out.len() < DEEP {
                let more = StackWalk64(
                    IMAGE_FILE_MACHINE_AMD64.0 as u32,
                    self.process.0,
                    thread,
                    &mut place,
                    (&raw mut *context).cast(),
                    None,
                    Some(function_table),
                    Some(module_base),
                    None,
                );
                if !more.as_bool() || place.AddrPC.Offset == 0 {
                    break;
                }
                let base = SymGetModuleBase64(self.process.0, place.AddrPC.Offset);
                out.push(match module_at(self.process.0, base) {
                    Some(name) => frame(&name, place.AddrPC.Offset - base),
                    None => format!("{:#x}", place.AddrPC.Offset),
                });
            }
        }
        out
    }

    /// Stops a thread for a moment to see where it is.
    fn stack_now(&self, tid: u32) -> Option<Vec<String>> {
        unsafe {
            let thread = Handle(OpenThread(THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION | THREAD_SUSPEND_RESUME, false, tid).ok()?);
            let mut state = State(CONTEXT { ContextFlags: CONTEXT_FULL_AMD64, ..Default::default() });
            if SuspendThread(thread.0) == u32::MAX {
                return None;
            }
            let read = GetThreadContext(thread.0, &mut state.0);
            let stack = read.is_ok().then(|| self.stack(thread.0, &mut state.0));
            ResumeThread(thread.0);
            stack
        }
    }

    fn other_stacks(&self, but: u32) -> Vec<Vec<String>> {
        let others = threads(self.pid).into_iter().filter(|t| *t != but).take(48);
        others.filter_map(|t| self.stack_now(t)).filter(|s| !s.is_empty()).collect()
    }

    /// Reads which modules it has, for as long as it takes to look at it.
    fn with_modules<T>(&self, look: impl FnOnce() -> T) -> T {
        unsafe {
            SymSetOptions(SYMOPT_DEFERRED_LOADS | SYMOPT_FAIL_CRITICAL_ERRORS);
            if let Err(e) = SymInitializeW(self.process.0, PCWSTR::null(), true) {
                crate::log!("modules of {}: {e}", self.component);
            }
            let seen = look();
            let _ = SymCleanup(self.process.0);
            seen
        }
    }
}

/// How many places of a thread are written down.
const DEEP: usize = 50;

/// Windows wants it in a place that is a multiple of sixteen.
#[repr(align(16))]
#[derive(Default)]
struct State(CONTEXT);

unsafe extern "system" fn function_table(process: HANDLE, address: u64) -> *mut c_void {
    unsafe { SymFunctionTableAccess64(process, address) }
}

unsafe extern "system" fn module_base(process: HANDLE, address: u64) -> u64 {
    unsafe { SymGetModuleBase64(process, address) }
}

fn module_at(process: HANDLE, base: u64) -> Option<String> {
    let mut name = [0u16; 512];
    let length = unsafe { windows::Win32::System::ProcessStatus::GetModuleFileNameExW(Some(process), Some(HMODULE(base as *mut _)), &mut name) };
    (base != 0 && length > 0).then(|| from_wide(&name))
}

fn threads(pid: u32) -> Vec<u32> {
    let mut found = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).map(Handle) else { return found };
        let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut more = Thread32First(list.0, &mut entry).is_ok();
        while more {
            if entry.th32OwnerProcessID == pid {
                found.push(entry.th32ThreadID);
            }
            more = Thread32Next(list.0, &mut entry).is_ok();
        }
    }
    found
}

fn code_name(code: u32) -> &'static str {
    match code {
        0xC0000005 => "access violation",
        0xC0000006 => "in-page error",
        0xC000001D => "illegal instruction",
        0xC0000094 => "division by zero",
        0xC00000FD => "stack overflow",
        0xC0000374 => "heap corruption",
        0xC0000409 => "aborted",
        0xC0000017 => "out of memory",
        0xE06D7363 => "C++ exception",
        _ => "exception",
    }
}

/// Looks at a program that has just failed and lets it go. `about` is an address of that program. Returns whether there
/// is something to ask the user.
pub fn look_at_fault(pid: u32, tid: u32, about: u64) -> bool {
    let kept = || -> Option<bool> {
        let patient = Patient::open(pid)?;
        let mut report = Report::new(Kind::Exception, &patient.component, pid);
        report.seconds_open = patient.seconds_open();
        let [record, context]: [u64; 2] = patient.read(about)?;
        let record: EXCEPTION_RECORD = patient.read(record)?;
        let mut state: State = patient.read(context)?;
        let code = record.ExceptionCode.0 as u32;
        report.what = format!("{} ({code:#010X})", code_name(code));
        if code == 0xC0000005 && record.NumberParameters >= 2 {
            let how = ["reading", "writing"].get(record.ExceptionInformation[0]).unwrap_or(&"running");
            report.what += &format!(" {how} {:#x}", record.ExceptionInformation[1]);
        }
        if wanted() {
            let thread = Handle(unsafe { OpenThread(THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, false, tid) }.ok()?);
            (report.stack, report.others) = patient.with_modules(|| (patient.stack(thread.0, &mut state.0), patient.other_stacks(tid)));
        }
        crate::log!("{} failed: {} at {}", report.component, report.what, report.stack.first().cloned().unwrap_or_default());
        Some(wanted() && keep(report))
    };
    let kept = kept().unwrap_or_default();
    unsafe {
        if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(event_name(pid))).map(Handle) {
            let _ = SetEvent(event.0);
        }
    }
    kept
}

/// The same with one that does not answer. It goes on afterwards, if it can.
pub fn look_at_hang(pid: u32) -> bool {
    let look = || -> Option<bool> {
        let patient = Patient::open(pid)?;
        if !wanted() {
            return None;
        }
        let mut report = Report::new(Kind::Hang, &patient.component, pid);
        report.seconds_open = patient.seconds_open();
        report.what = "stopped answering".into();
        let tid = patient.stuck_thread()?;
        (report.stack, report.others) = patient.with_modules(|| (patient.stack_now(tid).unwrap_or_default(), patient.other_stacks(tid)));
        crate::log!("{} does not answer, at {}", report.component, report.stack.first().cloned().unwrap_or_default());
        Some(keep(report))
    };
    look().unwrap_or_default()
}

/// Whether a program ended like this because of an error, and not because somebody closed it.
pub fn is_failure(code: u32) -> bool {
    // Closed from its console, or by a debugger, or by PowerShell and others that end programs with a -1.
    code >= 0xC000_0000 && !matches!(code, 0xC000_013A | 0xC000_0142 | 0xFFFF_FFFF)
}

/// Notes down a program that has ended because of an error, unless it has already said what happened.
pub fn ended(component: &str, pid: u32, code: u32) {
    let known = format!("-{component}-{pid}");
    if !is_failure(code) || !wanted() || all().iter().any(|r| r.id.ends_with(&known)) || is_recent(component) {
        return;
    }
    let mut report = Report::new(Kind::Ended, component, pid);
    report.what = format!("{} ({code:#010X})", code_name(code));
    crate::log!("{component} {pid} ended: {}", report.what);
    if keep(report) {
        offer();
    }
}

/// Whether there is something about a program from a moment ago. A failure that has been seen before leaves nothing with
/// the number of the process.
fn is_recent(component: &str) -> bool {
    let newest = all().into_iter().filter(|r| r.component == component && r.kind != Kind::Hang);
    newest.filter_map(|r| file(&r.id).metadata().ok()?.modified().ok()?.elapsed().ok()).any(|age| age < Duration::from_secs(20))
}

/// Looks at a program that does not answer, in another process.
pub fn hang(pid: u32) {
    if let Some(helper) = helper() {
        let _ = process::spawn(&helper, &format!("{HANG} {pid}"));
    }
}

/// Sends what has to be sent and asks the user about what is waiting, in another process.
pub fn offer() {
    if let Some(helper) = helper() {
        let _ = process::spawn(&helper, ASK);
    }
}

/// Whether a window has not answered for a while. It does not ask it anything.
pub fn is_stuck(hwnd: HWND) -> bool {
    unsafe { IsHungAppWindow(hwnd) }.as_bool() && window_pid(hwnd) != 0
}

// To read them.

/// The same report with the name and the line of each place of Velora, from the symbols kept with each version.
pub fn explain(report: &Report, symbols: &Path) -> Vec<String> {
    let process = HANDLE(0x5645 as *mut _);
    unsafe {
        SymSetOptions(SYMOPT_LOAD_LINES | SYMOPT_UNDNAME | SYMOPT_FAIL_CRITICAL_ERRORS);
        if SymInitializeW(process, &HSTRING::from(symbols), false).is_err() {
            return report.stack.clone();
        }
        let mut bases: Vec<(String, u64)> = Vec::new();
        let every = report.stack.iter().chain(report.others.iter().flatten());
        let out = every.map(|place| {
            let Some((module, offset)) = place.split_once("+0x").and_then(|(m, o)| Some((m, u64::from_str_radix(o, 16).ok()?))) else { return place.clone() };
            let known = bases.iter().find(|(m, _)| m == module).map(|(_, b)| *b);
            let base = known.unwrap_or_else(|| {
                let file = HSTRING::from(symbols.join(module).as_path());
                let wanted = 0x1000_0000 * (bases.len() as u64 + 1);
                let base = SymLoadModuleExW(process, None, &file, PCWSTR::null(), wanted, 0x0800_0000, None, None);
                bases.push((module.to_owned(), base));
                base
            });
            if base == 0 {
                return place.clone();
            }
            #[repr(C)]
            struct Named {
                info: SYMBOL_INFOW,
                more: [u16; 512],
            }
            let mut named = Named { info: SYMBOL_INFOW { SizeOfStruct: size_of::<SYMBOL_INFOW>() as u32, MaxNameLen: 512, ..Default::default() }, more: [0; 512] };
            let name = match SymFromAddrW(process, base + offset, None, &mut named.info) {
                Ok(()) => {
                    let all = std::slice::from_raw_parts((&raw const named.info.Name).cast::<u16>(), (named.info.NameLen as usize).min(511));
                    from_wide(all)
                }
                Err(_) => return place.clone(),
            };
            let _ = &named.more;
            let mut line = IMAGEHLP_LINEW64 { SizeOfStruct: size_of::<IMAGEHLP_LINEW64>() as u32, ..Default::default() };
            let mut away = 0;
            let at = SymGetLineFromAddrW64(process, base + offset, &mut away, &mut line).is_ok().then(|| line.FileName.to_string().unwrap_or_default());
            match at {
                Some(file) => format!("{place}  {name}  {}:{}", short_place(&file), line.LineNumber),
                None => format!("{place}  {name}"),
            }
        });
        let out = out.collect();
        let _ = SymCleanup(process);
        out
    }
}

/// Development builds fail when they are told to, to see what happens: `<program> <how>` in a file.
#[cfg(debug_assertions)]
fn fail_on_purpose() {
    use windows::Win32::UI::WindowsAndMessaging::SetTimer;
    static HOW: OnceLock<String> = OnceLock::new();
    #[allow(unconditional_recursion)]
    fn deeper(n: u64) -> u64 {
        std::hint::black_box([n; 64])[3] + deeper(n + 1)
    }
    unsafe extern "system" fn now(_: HWND, _: u32, _: usize, _: u32) {
        match HOW.get().map(String::as_str) {
            Some("panic") => panic!(r"on purpose, with C:\Users\somebody\secret plans.docx"),
            // Windows would keep to itself what fails in here, so it is done in another thread.
            Some("fault") => drop(std::thread::spawn(|| unsafe { std::ptr::write_volatile(std::hint::black_box(8 as *mut u32), 1) })),
            Some("overflow") => drop(std::thread::spawn(|| std::hint::black_box(deeper(1)))),
            Some("abort") => std::process::abort(),
            Some("hang") => std::thread::sleep(Duration::from_secs(25)),
            _ => {}
        }
    }
    let text = fs::read_to_string(log::data_dir().join("fail.txt")).unwrap_or_default();
    if let Some((_, how)) = text.trim().split_once(' ').filter(|(who, _)| SELF.get().is_some_and(|s| s == who)) {
        let _ = HOW.set(how.to_owned());
        unsafe { SetTimer(None, 0, 1500, Some(now)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_says_who_it_was() {
        let clean = |text: &str| scrub_as(text, "Josefina", "PC-CASA");
        assert_eq!(clean(r"open C:\Users\Josefina\Documents\my divorce.docx: Access is denied. (0x80070005)"), "open <path>.docx: Access is denied. (0x80070005)");
        assert_eq!(clean(r#"start "D:\Work\Client X\offer.pdf" failed"#), r#"start "<path>.pdf" failed"#);
        assert_eq!(clean(r"\\nas\private\photo.jpg, again"), "<path>.jpg, again");
        assert_eq!(clean(r"in C:\Users\Josefina\AppData\Local\Programs\Velora\velora-dock.exe"), r"in …\Programs\Velora\velora-dock.exe");
        assert_eq!(clean(r"C:\Windows\System32\shell32.dll"), r"C:\Windows\System32\shell32.dll");
        assert_eq!(clean("JOSEFINA on pc-casa wrote to ana@example.com today"), "<user> on <computer> wrote to <mail> today");
        assert_eq!(clean("theme dark: 3 problems, 40x20"), "theme dark: 3 problems, 40x20");
        assert_eq!(clean(r"folder C:\Users\Josefina\Año 1"), "folder <path>");
    }

    #[test]
    fn places_do_not_say_where_it_was_built() {
        assert_eq!(short_place(r"C:\Users\x\velora-os\velora-dock\src\dock.rs"), r"velora-os\velora-dock\src\dock.rs");
        assert_eq!(short_place("velora-dock/src/dock.rs"), r"velora-dock\src\dock.rs");
        assert_eq!(frame(r"C:\Windows\System32\NTDLL.dll", 0x1234), "ntdll.dll+0x1234");
    }

    #[test]
    fn the_same_failure_is_one() {
        let one = Report { stack: vec!["ntdll.dll+0x10".into(), "velora-dock.exe+0x20".into()], ..Report::new(Kind::Exception, "velora-dock", 1) };
        let again = Report { id: "other".into(), stack: vec!["ntdll.dll+0x99".into(), "velora-dock.exe+0x20".into()], ..one.clone() };
        let other = Report { stack: vec!["velora-dock.exe+0x30".into()], ..one.clone() };
        assert_eq!(one.signature(), again.signature());
        assert_ne!(one.signature(), other.signature());
        // It can be read back.
        assert_eq!(serde_json::from_value::<Report>(serde_json::to_value(&one).unwrap()).unwrap(), one);
    }

    #[test]
    fn what_travels_is_never_too_long_and_does_not_say_the_answer() {
        let mut one = Report::new(Kind::Hang, "velora-files", 7);
        one.what = "ñ".repeat(5000);
        one.log = vec!["x".repeat(900); 40];
        one.others = vec![vec!["velora-files.exe+0x123456".repeat(9); 50]; 48];
        let whole = parcel(&one);
        assert!(whole.to_string().len() <= LARGEST && !whole["others"].as_array().unwrap().is_empty());
        assert_eq!(whole["what"].as_str().unwrap().chars().count(), 1000);
        assert!(whole.get("answer").is_none() && whole.get("sent").is_none());
        // Those of before, without a date.
        let mut old = serde_json::to_value(&one).unwrap();
        old.as_object_mut().unwrap().remove("sent");
        assert!(serde_json::from_value::<Report>(old).unwrap().sent.is_empty());
    }

    #[test]
    fn the_same_failure_is_sent_once_a_day() {
        let mut same = Report::new(Kind::Panic, "velora-files", 7);
        same.when = "2026-12-31T10:00:00Z".into();
        (same.answer, same.sent) = (Answer::Accepted, "2026-12-31T09:00:00Z".into());
        again(&mut same);
        assert!(!same.sent.is_empty());
        same.when = "2027-01-01T10:00:00Z".into();
        again(&mut same);
        assert!(same.sent.is_empty());
        // Said no to before, and yes once for all afterwards.
        (same.answer, same.sent) = (Answer::Refused, String::new());
        again(&mut same);
        assert_eq!((same.answer, same.sent.as_str()), (Answer::Accepted, ""));
    }

    /// Goes to the Internet, and leaves a report there.
    #[test]
    #[ignore]
    fn a_report_arrives() {
        let mut one = Report::new(Kind::Panic, "velora-prueba", std::process::id());
        (one.what, one.place, one.log) = ("A test of the way there".into(), "velora-core\\src\\reports.rs:1".into(), Vec::new());
        net::send(RECEIVER, "application/json", &parcel(&one).to_string()).unwrap();
        assert!(matches!(net::send(RECEIVER, "application/json", "{}"), Err(net::Failure::Status(422))));
    }

    #[test]
    fn closing_a_program_is_not_a_failure() {
        assert!([0, 1, 0x40010004, 0xC000013A, 0xFFFFFFFF].iter().all(|c| !is_failure(*c)));
        assert!([0xC0000005, 0xC0000409, 0xC00000FD].iter().all(|c| is_failure(*c)));
    }

    #[test]
    fn numbers_are_written_without_asking_for_memory() {
        let mut line = Vec::with_capacity(40);
        write_number(&mut line, 0);
        line.push(b' ' as u16);
        write_number(&mut line, u64::MAX);
        assert_eq!(String::from_utf16_lossy(&line), format!("0 {}", u64::MAX));
    }
}
