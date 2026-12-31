//! Velora is called RustWin since the version after this one, and it is published in another place. This brings it, with
//! the settings of the user, and takes Velora away. Until RustWin is whole in its folder nothing of Velora is touched.

use crate::install::{self, Options};
use std::path::{Path, PathBuf};
use std::time::Duration;
use velora_core::i18n::tr;
use velora_core::ipc::{self, Command};
use velora_core::net::{self, Failure};
use velora_core::pack::{self, List};
use velora_core::win::{Handle, process_path, window_pid};
use velora_core::{integration, log, process};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject};

const RELEASES: &str = "https://github.com/remdph/rustwin/releases";
const LIST: &str = "rustwin.json";
const SETUP: &str = "rustwin-setup.exe";
const DESKTOP: &str = "rustwin-desktop.exe";
/// A folder that stands for GitHub, to try this without publishing anything. It is only said when this is built.
const INSTEAD: Option<&str> = option_env!("VELORA_TRY_FOLDER");

type Progress<'a> = &'a dyn Fn(f32);

fn base() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

fn failed(e: Failure) -> String {
    log!("rustwin: {}", match &e {
        Failure::Windows(e) => e.to_string(),
        Failure::Status(code) => format!("status {code}"),
        Failure::TooLong => "not what was expected".into(),
    });
    match e {
        Failure::Status(403 | 429) => tr("GitHub asks to wait a while before trying again.", "GitHub pide esperar un rato antes de intentarlo otra vez."),
        Failure::Windows(_) => tr("GitHub could not be reached. Check the connection.", "No se pudo llegar a GitHub. Revisa la conexión."),
        _ => tr("GitHub answered something unexpected.", "GitHub contestó algo inesperado."),
    }
    .into()
}

fn damaged(why: impl std::fmt::Display) -> String {
    log!("rustwin: {why}");
    tr("The download was damaged. Try again.", "La descarga llegó dañada. Inténtalo de nuevo.").into()
}

fn list_in(folder: &Path) -> Option<List> {
    List::read(&std::fs::read(folder.join(LIST)).ok()?)
}

fn is_whole(folder: &Path) -> bool {
    list_in(folder).is_some_and(|l| l.missing(folder).is_empty())
}

/// Brings to `into` everything that `folder` does not have.
fn fetch(folder: &Path, into: &Path, progress: Progress) -> Result<(), String> {
    let list = match INSTEAD {
        Some(place) => std::fs::read(Path::new(place).join(LIST)).map_err(damaged)?,
        None => net::get(&format!("{RELEASES}/latest/download/{LIST}"), 1 << 20, |_| {}).map_err(failed)?,
    };
    let list = List::read(&list).ok_or_else(|| damaged("the list"))?;
    let wanted: Vec<String> = list.missing(folder).into_iter().filter(|n| list.file(n).is_some_and(|f| !f.is_in(into))).collect();
    let parts = list.parts_for(&wanted).map_err(damaged)?;
    let total = parts.iter().map(|p| p.size).sum::<u64>().max(1) as f32;
    log!("rustwin {}: {} files to bring, {total} bytes", list.version, wanted.len());
    let kept = |e: std::io::Error| {
        log!("{}: {e}", into.display());
        tr("The download could not be kept.", "No se pudo guardar la descarga.").to_owned()
    };
    std::fs::create_dir_all(into).map_err(kept)?;
    let address = format!("{RELEASES}/download/v{}/{}", list.version, list.pack);
    let mut before = 0;
    for stretch in pack::stretches(&parts) {
        let data = match INSTEAD {
            Some(place) => std::fs::read(Path::new(place).join(&list.pack)).map_err(damaged)?[stretch.start as usize..stretch.end as usize].to_vec(),
            None => net::get_part(&address, stretch.clone(), |n| progress((before + n) as f32 / total)).map_err(failed)?,
        };
        before += data.len();
        for part in parts.iter().filter(|p| stretch.contains(&p.at)) {
            let at = (part.at - stretch.start) as usize;
            for program in list.open(part, &data[at..at + part.size as usize]).map_err(damaged)? {
                if wanted.contains(&program.name) {
                    std::fs::write(into.join(&program.name), &program.data).map_err(kept)?;
                }
            }
        }
    }
    // The last one: without it, what is there is not complete.
    std::fs::write(into.join(LIST), list.to_json()).map_err(kept)
}

/// Where something was, and where it is now.
struct Places<'a> {
    data: [&'a Path; 2],
    programs: [&'a Path; 2],
}

fn replace(text: &str, what: &str, with: &str) -> String {
    let (low, what) = (text.to_ascii_lowercase(), what.to_ascii_lowercase());
    let (mut out, mut left) = (String::with_capacity(text.len()), 0);
    for (at, _) in low.match_indices(&what) {
        out += &text[left..at];
        out += with;
        left = at + what.len();
    }
    out + &text[left..]
}

/// The same settings with the names of now: only paths and names that Velora gave. What the user wrote stays as it is.
fn renew(text: &str, places: &Places) -> String {
    let mut text = text.to_owned();
    // In JSON each bar is two.
    for bars in [false, true] {
        let word = |p: &Path, end: &str| {
            let path = format!("{}{end}", p.to_string_lossy().trim_end_matches('\\'));
            if bars { path.replace('\\', "\\\\") } else { path }
        };
        text = replace(&text, &word(places.programs[0], r"\velora-"), &word(places.programs[1], r"\rustwin-"));
        text = replace(&text, &word(places.data[0], r"\"), &word(places.data[1], r"\"));
    }
    for (before, after) in [("\"velora:", "\"rustwin:"), ("\tvelora:", "\trustwin:"), ("\"velora\":", "\"rustwin\":")] {
        text = text.replace(before, after);
    }
    text
}

/// What belongs to this computer or to this version, and has to be made again.
const STAYS: [&str; 7] = ["updates", "reports", "shell.txt", "terms.json", "releases.txt", "crashes.txt", "new-version.txt"];
/// Where Velora writes paths and names of its own. The rest is of the user, and is copied without looking at it.
const RENEWED: [&str; 8] = ["config.json", "dock.tsv", "apps.tsv", "recent-apps.tsv", "spaces.json", "capture.json", "preview.json", "camera.json"];

/// Copies the settings, the notes and the rest. Whoever has RustWin already has its own, and they win.
fn carry(places: &Places) -> std::io::Result<()> {
    let [from, to] = places.data;
    if !from.join("config.json").exists() || to.join("config.json").exists() {
        return Ok(());
    }
    fn copy(from: &Path, to: &Path, places: &Places, top: bool) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)?.flatten() {
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
            if top && (STAYS.contains(&name.as_str()) || name.ends_with(".log") || name == "config.json") {
                continue;
            }
            if path.is_dir() {
                copy(&path, &to.join(&name), places, false)?;
            } else if (top && RENEWED.contains(&name.as_str())) || (from.ends_with("themes") && name.ends_with(".json")) {
                write(&path, &to.join(&name), places)?;
            } else {
                std::fs::copy(&path, to.join(&name))?;
            }
        }
        Ok(())
    }
    fn write(from: &Path, to: &Path, places: &Places) -> std::io::Result<()> {
        let data = std::fs::read(from)?;
        let new = std::str::from_utf8(&data).map(|t| renew(t, places).into_bytes()).ok();
        std::fs::write(to, new.unwrap_or(data))
    }
    copy(from, to, places, true)?;
    // The last one: if something was cut short, the next time begins again.
    write(&from.join("config.json"), &to.join("config.json"), places)
}

/// Puts RustWin in its folder. It is its own installer that does it, and it says nothing.
fn settle(waiting: &Path, folder: &Path) -> Result<(), String> {
    let setup = Some(waiting.join(SETUP)).filter(|p| p.exists()).unwrap_or_else(|| folder.join(SETUP));
    let pid = process::spawn(&setup, &format!("--from \"{}\" --folder \"{}\" --no-start --quiet", waiting.display(), folder.display())).map_err(|e| damaged(e.message()))?;
    let ended = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map(Handle).map(|p| unsafe {
        let mut code = 0;
        (WaitForSingleObject(p.0, 120_000) == WAIT_OBJECT_0).then(|| GetExitCodeProcess(p.0, &mut code).map(|()| code))
    });
    log!("rustwin: its installer said {ended:?}");
    if is_whole(folder) { Ok(()) } else { Err(damaged("it is not whole in its folder")) }
}

/// Asks the desktop of Velora to leave its place, also when it is another copy that is not in the folder where Windows
/// thinks it is installed.
fn leave() {
    let Some(pid) = ipc::find(ipc::DESKTOP_CLASS).map(window_pid) else { return };
    let folder = process_path(pid).and_then(|p| Some(p.parent()?.to_owned()));
    let desktop = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.map(Handle);
    ipc::send(ipc::DESKTOP_CLASS, Command::Quit);
    if let Ok(desktop) = desktop {
        unsafe { WaitForSingleObject(desktop.0, 20_000) };
    }
    if let Some(folder) = folder {
        integration::forget(&folder);
    }
}

/// `made` is where RustWin is when it was made in this computer: then there is nothing to bring, nor to take away.
pub fn to_rustwin(options: &Options, made: Option<PathBuf>, progress: Progress) -> Result<(), String> {
    let is_made = made.is_some();
    let (data, programs) = (base().join("RustWin"), made.unwrap_or_else(|| base().join("Programs").join("RustWin")));
    if is_made && !programs.join(DESKTOP).exists() {
        return Err(damaged("there is no RustWin there"));
    }
    let waiting = data.join("updates");
    progress(0.02);
    if !is_made && (!is_whole(&programs) || INSTEAD.is_some()) {
        fetch(&programs, &waiting, &|done| progress(0.02 + 0.58 * done))?;
        settle(&waiting, &programs)?;
    }
    progress(0.7);
    let running = ipc::find(ipc::DESKTOP_CLASS).map(window_pid).and_then(process_path).and_then(|p| Some(p.parent()?.to_owned()));
    let places = Places { data: [&log::data_dir(), &data], programs: [running.as_deref().unwrap_or(&options.folder), &programs] };
    if let Err(e) = carry(&places) {
        log!("rustwin: the settings: {e}");
        return Err(tr("The programs could not be copied.", "No se pudieron copiar los programas.").into());
    }
    progress(0.8);
    if !is_made && options.folder.join(install::DESKTOP).exists() {
        // RustWin is already there, so what cannot be taken away does not stop anything.
        if let Err(e) = install::uninstall(&options.folder, &|at| progress(0.8 + 0.12 * at)) {
            log!("rustwin: what was before: {e}");
        }
    }
    leave();
    progress(0.95);
    if options.start {
        process::spawn(&programs.join(DESKTOP), "").map_err(|e| damaged(e.message()))?;
        std::thread::sleep(Duration::from_millis(1500));
    }
    if let Some(from) = &options.from {
        let _ = std::fs::remove_dir_all(from);
    }
    log!("this is RustWin now");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_velora_wrote_changes_its_name() {
        let [a, b, c, d] = [r"C:\Users\x\AppData\Local\Velora", r"C:\Users\x\AppData\Local\RustWin", r"C:\Users\x\AppData\Local\Programs\Velora", r"C:\Users\x\AppData\Local\Programs\RustWin"].map(Path::new);
        let places = Places { data: [a, b], programs: [c, d] };
        let config = r#"{"desktop":{"wallpaper":"velora:reef","other":"C:\\Users\\x\\AppData\\Local\\Velora\\wallpapers\\a.jpg","mine":"D:\\Velora\\velora.jpg"},"updates":{"velora":"auto"},"notes":"I like velora: a lot"}"#;
        let said = r#"{"desktop":{"wallpaper":"rustwin:reef","other":"C:\\Users\\x\\AppData\\Local\\RustWin\\wallpapers\\a.jpg","mine":"D:\\Velora\\velora.jpg"},"updates":{"rustwin":"auto"},"notes":"I like velora: a lot"}"#;
        assert_eq!(renew(config, &places), said);
        let dock = "pin\tFiles\t\tC:\\Users\\x\\AppData\\Local\\Programs\\Velora\\Velora-files.exe\npin\tDiscord\tC:\\Users\\x\\AppData\\Local\\Velora\\dock-shortcuts\\D.lnk\nused\tvelora:files\t1";
        let now = "pin\tFiles\t\tC:\\Users\\x\\AppData\\Local\\Programs\\RustWin\\rustwin-files.exe\npin\tDiscord\tC:\\Users\\x\\AppData\\Local\\RustWin\\dock-shortcuts\\D.lnk\nused\trustwin:files\t1";
        assert_eq!(renew(dock, &places), now);
    }

    #[test]
    fn the_settings_go_and_the_notes_are_not_touched() {
        let base = std::env::temp_dir().join(format!("velora-moves-{}", std::process::id()));
        let (from, to, programs) = (base.join("Velora"), base.join("RustWin"), base.join("p"));
        std::fs::create_dir_all(from.join("notes")).unwrap();
        std::fs::create_dir_all(from.join("themes")).unwrap();
        let put = |name: &str, text: &str| std::fs::write(from.join(name), text).unwrap();
        put("config.json", r#"{"wallpaper":"velora:reef"}"#);
        put(r"notes\one.txt", "velora: buy \"velora:\" milk");
        put(r"themes\mine.json", r#"{"base":"velora:dark"}"#);
        put("dock.log", "x");
        put("terms.json", "{}");
        let places = Places { data: [&from, &to], programs: [&programs, &programs] };
        carry(&places).unwrap();
        let read = |name: &str| std::fs::read_to_string(to.join(name)).ok();
        assert_eq!(read("config.json").as_deref(), Some(r#"{"wallpaper":"rustwin:reef"}"#));
        assert_eq!(read(r"notes\one.txt").as_deref(), Some("velora: buy \"velora:\" milk"));
        assert_eq!(read(r"themes\mine.json").as_deref(), Some(r#"{"base":"rustwin:dark"}"#));
        assert!(read("dock.log").is_none() && read("terms.json").is_none() && from.join("config.json").exists());
        // Whoever has been in RustWin already keeps what is there.
        std::fs::write(to.join("config.json"), "{}").unwrap();
        carry(&places).unwrap();
        assert_eq!(read("config.json").as_deref(), Some("{}"));
        std::fs::remove_dir_all(base).unwrap();
    }
}
