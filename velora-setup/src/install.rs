//! Puts Velora in the user's own folder, and takes it out. Nothing here needs an administrator.

use crate::payload;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use velora_core::i18n::tr;
use velora_core::ipc::{self, Command};
use velora_core::pack::{LIST, List, Program};
use velora_core::reg::{self, HKCU};
use velora_core::releases::{SETUP, TITLE, entry};
use velora_core::win::{DESKTOP_LEFT, Handle, process_path, window_pid};
use velora_core::{integration, log, process};
use velora_keyboard::everywhere;
use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType, TokenElevationTypeFull};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetShellWindow, PostMessageW, WM_CLOSE};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, w};

pub const DESKTOP: &str = "velora-desktop.exe";

const PUBLISHER: &str = "Velora";

pub struct Options {
    pub folder: PathBuf,
    /// Where what is new was left by who downloaded it. Without it, everything is inside this program.
    pub from: Option<PathBuf>,
    /// Whether Velora takes over at the end.
    pub start: bool,
}

type Progress<'a> = &'a dyn Fn(f32);

fn within(path: &Path, folder: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(path).starts_with(lower(folder))
}

// Installing.

pub fn install(options: &Options, progress: Progress) -> Result<(), String> {
    let folder = &options.folder;
    let damaged = || tr("The installer is damaged. Download it again.", "El instalador está dañado. Descárgalo de nuevo.").to_owned();
    let (list, mut programs) = match &options.from {
        None => payload::read(),
        Some(from) => waiting(from, folder),
    }
    .ok_or_else(damaged)?;
    // What is the same stays as it is.
    programs.retain(|p| list.file(&p.name).is_some_and(|f| !f.is_in(folder)));
    log!("installing {} in {}: {} of {} files", list.version, folder.display(), programs.len(), list.files.len());
    // The last one, because it says that the others are there.
    programs.push(Program { name: LIST.into(), data: list.to_json() });
    progress(0.3);

    clean(folder);
    put(folder, &programs, &|done| progress(0.3 + 0.35 * done)).map_err(|e| {
        log!("copying: {e}");
        // Without the number the system adds at the end.
        let reason = e.to_string().split(" (os error").next().unwrap_or_default().to_owned();
        format!("{} {reason}", tr("The programs could not be copied.", "No se pudieron copiar los programas."))
    })?;
    register(folder, &list)?;
    progress(0.7);
    if options.start {
        start(folder, progress)?;
        reopen_settings(folder);
    }
    // What the version before was using until now.
    clean(folder);
    if let Some(from) = &options.from {
        // This program may be one of them. Velora takes away what stays, the next time it looks for versions.
        list.files.iter().map(|f| &f.name[..]).chain([LIST]).for_each(|name| drop(std::fs::remove_file(from.join(name))));
        let _ = std::fs::remove_dir(from);
    }
    log!("installed");
    Ok(())
}

/// What was downloaded, once checked. The rest has to be in its place already.
fn waiting(from: &Path, folder: &Path) -> Option<(List, Vec<Program>)> {
    let list = List::of(from)?;
    let mut programs = Vec::new();
    for file in list.files.iter().filter(|f| !f.is_in(folder)) {
        if !is_ours(&file.name) || !file.is_in(from) {
            log!("{} is not what it should be", file.name);
            return None;
        }
        programs.push(Program { name: file.name.clone(), data: std::fs::read(from.join(&file.name)).ok()? });
    }
    Some((list, programs))
}

/// Whether a file is one a previous installation left behind.
fn is_leftover(name: &str) -> bool {
    let name = name.to_lowercase();
    let left = |kind: &str| name.ends_with(&format!("{kind}.new")) || name.contains(&format!("{kind}.old-"));
    name.starts_with("velora-") && [".exe", ".dll", ".txt"].into_iter().any(left) || name.starts_with(LIST) && left(LIST)
}

/// Whether a file is one of those that are installed: the programs, the languages, and what comes from others with its
/// licence.
pub fn is_ours(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("velora-") && [".exe", ".dll", "-license.txt", "-language.txt"].into_iter().any(|kind| name.ends_with(kind))
}

fn files(folder: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
}

/// Deletes what is left of other times. A program still open keeps its file until the next time.
fn clean(folder: &Path) {
    for (_, path) in files(folder).filter(|(name, _)| is_leftover(name)) {
        let _ = std::fs::remove_file(path);
    }
}

/// Writes every program, and only then puts them all in place. A program in use cannot be written over, but
/// it can be renamed, so Velora may be open. If anything fails, what was there stays as it was.
fn put(folder: &Path, programs: &[Program], step: Progress) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let fresh = |p: &Program| folder.join(format!("{}.new", p.name));
    let total = programs.iter().map(|p| p.data.len()).sum::<usize>().max(1);
    let mut done = 0;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut all = || -> io::Result<()> {
        for program in programs {
            std::fs::write(fresh(program), &program.data)?;
            done += program.data.len();
            step(done as f32 / total as f32);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        for program in programs {
            let place = folder.join(&program.name);
            if place.exists() {
                let old = folder.join(format!("{}.old-{now}", program.name));
                std::fs::rename(&place, &old)?;
                moved.push((old, place.clone()));
            }
            std::fs::rename(fresh(program), &place)?;
        }
        Ok(())
    };
    let result = all();
    if result.is_err() {
        for (old, place) in moved.iter().rev() {
            let _ = std::fs::rename(old, place);
        }
        programs.iter().for_each(|p| drop(std::fs::remove_file(fresh(p))));
    }
    result
}

/// Tells Windows that Velora is installed, and leaves a way to open it from the Start menu.
fn register(folder: &Path, list: &List) -> Result<(), String> {
    let key = entry();
    let path = |name: &str| folder.join(name).to_string_lossy().into_owned();
    let texts = [
        ("DisplayName", TITLE.to_owned()),
        ("DisplayVersion", list.version.clone()),
        ("Publisher", PUBLISHER.to_owned()),
        ("DisplayIcon", path(DESKTOP)),
        ("InstallLocation", folder.to_string_lossy().into_owned()),
        ("UninstallString", format!("\"{}\" --uninstall", path(SETUP))),
    ];
    for (name, value) in &texts {
        reg::set_string(HKCU, &key, name, value)?;
    }
    let size = list.files.iter().map(|f| f.size).sum::<u64>() / 1024;
    for (name, value) in [("EstimatedSize", size as u32), ("NoModify", 1), ("NoRepair", 1)] {
        reg::set_dword(HKCU, &key, name, value)?;
    }
    if let Err(e) = add_shortcut(&folder.join(DESKTOP)) {
        // Velora works without it.
        log!("shortcut: {e}");
    }
    Ok(())
}

fn shortcut() -> windows::core::Result<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)?;
        let folder = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0 as *const _));
        Ok(PathBuf::from(folder).join(format!("{TITLE}.lnk")))
    }
}

fn add_shortcut(desktop: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(desktop))?;
        link.SetDescription(&HSTRING::from(tr("Switch to the Velora desktop", "Cambiar al escritorio de Velora")))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(shortcut()?.as_path()), true)
    }
}

/// Whether this runs as an administrator although the user does not normally do so.
fn is_raised() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = Handle(token);
        let (mut kind, mut size) = (TOKEN_ELEVATION_TYPE::default(), 0);
        let known = GetTokenInformation(token.0, TokenElevationType, Some((&raw mut kind).cast()), size_of_val(&kind) as u32, &mut size);
        known.is_ok() && kind == TokenElevationTypeFull
    }
}

/// Opens Velora and waits until it is the desktop.
fn start(folder: &Path, progress: Progress) -> Result<(), String> {
    const PATIENCE: Duration = Duration::from_secs(25);
    let desktop = folder.join(DESKTOP);
    let failed = |e: String| {
        log!("start: {e}");
        tr("Velora is installed, but it could not start.", "Velora está instalado, pero no pudo arrancar.").to_owned()
    };
    // Everything opened from a desktop has its rights. Explorer gives Velora those of the user.
    let pid = if is_raised() && process::explorer_is_shell() {
        process::spawn(&process::windows_explorer(), &format!("\"{}\"", desktop.display())).map(|_| None)
    } else {
        process::spawn(&desktop, "").map(Some)
    };
    let pid = pid.map_err(|e| failed(e.message()))?;
    let began = Instant::now();
    while began.elapsed() < PATIENCE {
        let shell = window_pid(unsafe { GetShellWindow() });
        let ready = match pid {
            Some(pid) => shell == pid,
            None => process_path(shell).is_some_and(|p| within(&p, folder)),
        };
        if ready && ipc::find(ipc::DOCK_CLASS).is_some() {
            return Ok(());
        }
        if pid.is_some_and(|pid| process_path(pid).is_none()) {
            return Err(failed("it closed at once".into()));
        }
        progress(0.7 + 0.28 * (1.0 - (-began.elapsed().as_secs_f32() / 2.0).exp()));
        std::thread::sleep(Duration::from_millis(40));
    }
    log!("start: still not ready");
    Ok(())
}

// Removing.

/// Starts a copy of this program elsewhere to remove `folder`, when this one is in it.
pub fn continue_outside(folder: &Path) -> bool {
    let Ok(own) = std::env::current_exe() else { return false };
    if !within(&own, folder) {
        return false;
    }
    let copy = std::env::temp_dir().join(format!("{COPY}{}.exe", std::process::id()));
    let started = std::fs::copy(&own, &copy).map_err(|e| e.to_string()).and_then(|_| {
        process::spawn(&copy, &format!("--uninstall \"{}\"", folder.display())).map_err(|e| e.message())
    });
    started.inspect_err(|e| log!("copy: {e}")).is_ok()
}

const COPY: &str = "velora-uninstall-";

/// Deletes the copy made by [`continue_outside`], once it has closed.
pub fn forget_this_copy() {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(own) = std::env::current_exe() else { return };
    if own.file_name().is_some_and(|n| n.to_string_lossy().starts_with(COPY)) {
        let line = format!("/d /c \"ping -n 3 127.0.0.1 >nul & del \"{}\"\"", own.display());
        let _ = std::process::Command::new("cmd.exe").raw_arg(line).creation_flags(CREATE_NO_WINDOW).spawn();
    }
}

/// When a program started, to compare it with another.
fn born(process: HANDLE) -> u64 {
    let [mut start, mut a, mut b, mut c] = [FILETIME::default(); 4];
    let known = unsafe { GetProcessTimes(process, &mut start, &mut a, &mut b, &mut c) }.is_ok();
    if known { (start.dwHighDateTime as u64) << 32 | start.dwLowDateTime as u64 } else { 0 }
}

/// The settings that were open are still those of the version before, and go on saying that there is a new one. The new
/// ones take their place, where they say which one this is.
fn reopen_settings(folder: &Path) {
    const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("VeloraSettingsDev") } else { w!("VeloraSettings") };
    let Some(hwnd) = ipc::find(CLASS) else { return };
    let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    let Ok(program) = unsafe { OpenProcess(access, false, window_pid(hwnd)) }.map(Handle) else { return };
    // Those that were open when this began.
    if born(program.0) > born(unsafe { GetCurrentProcess() }) {
        return;
    }
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    if unsafe { WaitForSingleObject(program.0, 5000) } != WAIT_OBJECT_0 {
        return log!("the settings of before did not close");
    }
    if let Err(e) = process::spawn(&folder.join(process::SETTINGS), "updates") {
        log!("settings: {}", e.message());
    }
}

/// Takes Velora out and gives the desktop back to Windows. The user's settings and themes stay.
pub fn uninstall(folder: &Path, progress: Progress) -> Result<(), String> {
    log!("removing {}", folder.display());
    let is_program = |name: &str| is_ours(name) || is_leftover(name) || name.eq_ignore_ascii_case(LIST);
    if !folder.join(DESKTOP).exists() && !folder.join(SETUP).exists() {
        return Err(tr("Velora is not there any more.", "Velora ya no está ahí.").into());
    }
    leave_desktop(folder);
    progress(0.5);
    close_programs(folder);
    progress(0.75);
    if everywhere::is_installed() {
        // It is in Program Files. Without permission it stays, but nothing opens it any more.
        let keys = folder.join(everywhere::PROGRAM);
        if !process::run_as_administrator_and_wait(&keys.to_string_lossy(), "--remove") {
            log!("the keyboard layer for every program is still in Program Files");
        }
    }
    integration::forget(folder);
    let key = entry();
    // Another copy of Velora may be the one Windows knows about.
    if reg::string(HKCU, &key, "InstallLocation").is_some_and(|p| Path::new(&p) == folder) {
        reg::delete_key(HKCU, &key)?;
        let _ = shortcut().map(std::fs::remove_file);
    }
    // Windows lets go of a program a moment after it closes.
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let left: Vec<_> = files(folder).filter(|(name, _)| is_program(name)).filter(|(_, p)| std::fs::remove_file(p).is_err()).collect();
        if left.is_empty() {
            break;
        }
        if Instant::now() > deadline {
            log!("still in use: {left:?}");
            return Err(tr("Some programs are still open.", "Todavía hay programas abiertos.").into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Only when nothing else is in it.
    let _ = std::fs::remove_dir(folder);
    log!("removed");
    Ok(())
}

/// Asks the desktop to bring Explorer back and close, if it is the one in this folder.
fn leave_desktop(folder: &Path) {
    let Some(pid) = ipc::find(ipc::DESKTOP_CLASS).map(window_pid) else { return };
    if !process_path(pid).is_some_and(|p| within(&p, folder)) {
        return;
    }
    let Ok(desktop) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.map(Handle) else { return };
    ipc::send(ipc::DESKTOP_CLASS, Command::Quit);
    if unsafe { WaitForSingleObject(desktop.0, 20_000) } != WAIT_OBJECT_0 {
        log!("the desktop did not close");
    }
}

/// Closes what is open from this folder, first by asking.
fn close_programs(folder: &Path) {
    unsafe extern "system" fn ask(hwnd: HWND, pids: LPARAM) -> BOOL {
        unsafe {
            let pids = &*(pids.0 as *const Vec<u32>);
            if pids.contains(&window_pid(hwnd)) {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    let running = || process::running_in(folder);
    let pids = running();
    if pids.is_empty() {
        return;
    }
    let was_desktop = process_path(window_pid(unsafe { GetShellWindow() })).is_some_and(|p| within(&p, folder));
    let _ = unsafe { EnumWindows(Some(ask), LPARAM(&raw const pids as isize)) };
    let deadline = Instant::now() + Duration::from_secs(4);
    while !running().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    for pid in running() {
        log!("ending {pid}");
        // With this code neither Windows nor the one that watches the desktop starts anything again.
        let _ = unsafe { OpenProcess(PROCESS_TERMINATE, false, pid).map(Handle).and_then(|p| TerminateProcess(p.0, DESKTOP_LEFT)) };
    }
    if was_desktop {
        // It had to be ended, so it did not bring Explorer back.
        std::thread::sleep(Duration::from_millis(300));
        if unsafe { GetShellWindow() }.is_invalid() {
            let _ = process::spawn(&process::windows_explorer(), "");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("velora-setup-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    fn program(name: &str, data: &[u8]) -> Program {
        Program { name: name.into(), data: data.into() }
    }

    #[test]
    fn a_new_version_takes_the_place_of_the_old_one_while_it_is_open() {
        let folder = folder("open");
        put(&folder, &[program("velora-a.exe", b"old")], &|_| {}).unwrap();
        // What Windows allows with a running program: others may read it and rename it, but not write in it.
        use std::os::windows::fs::OpenOptionsExt;
        let open = std::fs::OpenOptions::new().read(true).share_mode(1 | 4).open(folder.join("velora-a.exe")).unwrap();
        put(&folder, &[program("velora-a.exe", b"new"), program("velora-b.exe", b"more")], &|_| {}).unwrap();
        assert_eq!(std::fs::read(folder.join("velora-a.exe")).unwrap(), b"new");
        drop(open);
        clean(&folder);
        let mut names: Vec<_> = files(&folder).map(|(name, _)| name).collect();
        names.sort();
        assert_eq!(names, ["velora-a.exe", "velora-b.exe"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_was_downloaded_is_used_only_when_it_is_right() {
        let (folder, from) = (folder("in-place"), folder("downloaded"));
        put(&folder, &[program("velora-a.exe", b"same"), program("velora-b.exe", b"old")], &|_| {}).unwrap();
        let both = [program("velora-a.exe", b"same"), program("velora-b.exe", b"new")];
        let (list, _) = velora_core::pack::write("1.0.0", "", &both, &[]).unwrap();
        put(&from, &[program(LIST, &list.to_json())], &|_| {}).unwrap();
        assert_eq!(waiting(&from, &folder), None);
        put(&from, &[program("velora-b.exe", b"bad")], &|_| {}).unwrap();
        assert_eq!(waiting(&from, &folder), None);
        put(&from, &[program("velora-b.exe", b"new")], &|_| {}).unwrap();
        // Only what changes.
        assert_eq!(waiting(&from, &folder), Some((list, vec![program("velora-b.exe", b"new")])));
        std::fs::remove_dir_all(folder).unwrap();
        std::fs::remove_dir_all(from).unwrap();
    }

    #[test]
    fn a_failure_leaves_what_was_there() {
        let folder = folder("failure");
        put(&folder, &[program("velora-a.exe", b"old")], &|_| {}).unwrap();
        // A folder with something inside cannot be replaced by a file, nor moved while in use.
        let inside = folder.join("velora-b.exe");
        std::fs::create_dir_all(&inside).unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::write(inside.join("x"), b"x").unwrap();
        let hold = std::fs::OpenOptions::new().read(true).share_mode(0).open(inside.join("x")).unwrap();
        assert!(put(&folder, &[program("velora-a.exe", b"new"), program("velora-b.exe", b"new")], &|_| {}).is_err());
        assert_eq!(std::fs::read(folder.join("velora-a.exe")).unwrap(), b"old");
        assert!(!files(&folder).any(|(name, _)| name.ends_with(".new")));
        drop(hold);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_its_own_leftovers_are_deleted() {
        assert!(is_leftover("velora-dock.exe.new") && is_leftover("Velora-Dock.exe.old-123") && is_leftover("velora-ffmpeg-license.txt.old-1"));
        assert!(is_ours("Velora-ffmpeg.exe") && is_ours("velora-ffmpeg-license.txt") && is_ours("velora-zh-hant-language.txt") && !is_ours("velora-notes.txt") && !is_ours("notes.exe"));
        assert!(is_ours("velora-pdfium.dll") && is_leftover("velora-pdfium.dll.old-7") && !is_ours("other.dll"));
        assert!(is_leftover("velora.json.new") && is_leftover("velora.json.old-3") && !is_leftover("velora.json") && !is_ours("velora.json"));
        assert!(!is_leftover("velora-dock.exe") && !is_leftover("notes.old-1") && !is_leftover("velora-notes.txt"));
        assert!(within(Path::new(r"C:\Apps\Velora\velora-dock.exe"), Path::new(r"c:\apps\velora")));
        assert!(!within(Path::new(r"C:\Apps\Velora 2\velora-dock.exe"), Path::new(r"C:\Apps\Velora")));
    }
}
