//! New versions of Velora, from the releases of its public repository on GitHub.
//!
//! Each one has a list with its files and their hashes. Only those that are missing or different are brought, and none is
//! used before being, byte by byte, the one in the list.

use crate::i18n::tr;
use crate::net::{self, Failure};
use crate::pack::{self, LIST, List};
use crate::reg::{self, HKCU};
use crate::{log, process, win};
use serde_json::Value;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Owner and name of the repository on GitHub. While it is empty, nobody looks for new versions.
pub const REPOSITORY: &str = "remdph/velora-desktop";
/// The program of each version that puts the files in their place.
pub const SETUP: &str = "velora-setup.exe";
/// The word before the folder where they are.
pub const FROM: &str = "--from";
/// The word before how much was already done, from 0 to 1.
pub const AT: &str = "--at";
/// Debug builds have their own name, so that trying the installer leaves a real one alone.
pub const TITLE: &str = if cfg!(debug_assertions) { "Velora Dev" } else { "Velora" };

/// The version that is running, as it was when it started.
pub fn version() -> &'static str {
    static OWN: LazyLock<String> = LazyLock::new(on_disk);
    &OWN
}

/// The version that is installed, which is not that of this program when it has been open since before an update.
pub fn installed() -> String {
    let disk = on_disk();
    if is_newer(&disk, version()) { disk } else { version().to_owned() }
}

/// The list next to the programs says it. One that is on its own only knows in which version it last changed.
fn on_disk() -> String {
    let own = std::env::current_exe().unwrap_or_default();
    let list = own.parent().and_then(List::of).map(|l| l.version);
    list.or_else(|| win::file_version(&own)).filter(|v| numbers(v).is_some()).unwrap_or_else(|| "0.0.0".into())
}

/// Whether this comes from a release. One made from the source has nothing to be compared with.
pub fn is_released() -> bool {
    version() != "0.0.0"
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    /// Where a person reads about it.
    pub page: String,
    /// Where its list is, and the hash that GitHub says it has.
    list_at: Option<(String, Option<String>)>,
    pub list: Option<List>,
    /// How much there is to download.
    pub bytes: u64,
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let plain = version.trim().trim_start_matches(['v', 'V']);
    let mut parts = plain.split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next().unwrap_or(Some(0))?, parts.next().unwrap_or(Some(0))?];
    parts.next().is_none().then_some(all)
}

/// Whether a version such as `v1.2.0` comes after another.
pub fn is_newer(version: &str, than: &str) -> bool {
    matches!((numbers(version), numbers(than)), (Some(a), Some(b)) if a > b)
}

fn read_release(text: &str) -> Option<Release> {
    let json: Value = serde_json::from_str(text).ok()?;
    let word = |v: &Value, name: &str| v[name].as_str().unwrap_or_default().to_owned();
    let version = word(&json, "tag_name").trim_start_matches(['v', 'V']).to_owned();
    numbers(&version)?;
    let list = json["assets"].as_array()?.iter().find(|a| a["name"] == LIST);
    Some(Release {
        version,
        notes: word(&json, "body"),
        page: word(&json, "html_url"),
        list_at: list.map(|a| (word(a, "browser_download_url"), a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase))),
        list: None,
        bytes: 0,
    })
}

fn unexpected() -> String {
    tr("GitHub answered something unexpected.", "GitHub contestó algo inesperado.").into()
}

fn damaged() -> String {
    tr("The download was damaged. Try again.", "La descarga llegó dañada. Inténtalo de nuevo.").into()
}

/// Where the files of a version are.
fn of_version(version: &str, name: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/v{version}/{name}")
}

/// A folder that stands for GitHub, to try all this without publishing anything.
fn instead() -> Option<PathBuf> {
    let file = log::data_dir().join("releases.txt");
    let folder = cfg!(debug_assertions).then(|| std::fs::read_to_string(file).ok()).flatten()?;
    Some(PathBuf::from(folder.trim()))
}

fn bring(address: &str, most: usize) -> Result<Vec<u8>, Failure> {
    match instead() {
        Some(folder) => std::fs::read(folder.join(address.rsplit('/').next().unwrap_or_default())).map_err(|_| Failure::Status(404)),
        None => net::get(address, most, |_| {}),
    }
}

fn bring_part(address: &str, part: Range<u64>, heard: impl FnMut(usize)) -> Result<Vec<u8>, Failure> {
    match instead() {
        Some(_) => Ok(bring(address, 0)?.get(part.start as usize..part.end as usize).ok_or(Failure::TooLong)?.to_vec()),
        None => net::get_part(address, part, heard),
    }
}

const LONGEST_LIST: usize = 1 << 20;

/// The list of the last version. It does not ask the part of GitHub that only answers so many times an hour.
pub fn latest_list() -> Result<List, String> {
    let data = bring(&format!("https://github.com/{REPOSITORY}/releases/latest/download/{LIST}"), LONGEST_LIST).map_err(|e| explain(&e))?;
    List::read(&data).ok_or_else(|| tr("This installer is too old for the last version. Download it again.", "Este instalador es demasiado antiguo para la última versión. Descárgalo de nuevo.").into())
}

/// The last version published, if it is newer than the one that is installed.
pub fn newer() -> Result<Option<Release>, String> {
    if REPOSITORY.is_empty() || !is_released() {
        return Ok(None);
    }
    let body = match bring(&format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"), 4 << 20) {
        Ok(body) => body,
        // There is none yet.
        Err(Failure::Status(404)) => return Ok(None),
        Err(e) => return Err(explain(&e)),
    };
    let mut release = read_release(&String::from_utf8_lossy(&body)).ok_or_else(unexpected)?;
    if !is_newer(&release.version, &installed()) {
        return Ok(None);
    }
    if let Some((address, digest)) = &release.list_at
        && address.starts_with(&format!("https://github.com/{REPOSITORY}/"))
    {
        let data = bring(address, LONGEST_LIST).map_err(|e| explain(&e))?;
        if digest.as_ref().is_some_and(|d| *d != pack::hash(&data)) {
            return Err(damaged());
        }
        // One that this version does not understand is for the installer, which the page of the release has.
        release.list = List::read(&data).filter(|l| numbers(&l.version) == numbers(&release.version));
        if let Some(list) = &release.list {
            release.bytes = list.parts_for(&list.missing(&folder())).unwrap_or_default().iter().map(|p| p.size).sum();
        }
    }
    Ok(Some(release))
}

/// Where Velora is installed, or would be.
pub fn folder() -> PathBuf {
    let known = reg::string(HKCU, &entry(), "InstallLocation").map(PathBuf::from).filter(|f| f.is_absolute() && f.is_dir());
    known.unwrap_or_else(default_folder)
}

pub fn default_folder() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Programs").join(TITLE)
}

/// Where Windows lists what is installed.
pub fn entry() -> String {
    format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{TITLE}")
}

/// Where the files of a new version wait until they are put in their place.
pub fn waiting() -> PathBuf {
    log::data_dir().join("updates")
}

/// Brings to `into` the files of a version that `folder` does not have, with their list. `heard` gets how much there is,
/// from 0 to 1.
pub fn fetch(list: &List, folder: &Path, into: &Path, mut heard: impl FnMut(f32)) -> Result<(), String> {
    let trouble = |e: std::io::Error| {
        log!("{}: {e}", into.display());
        // Without the number the system adds at the end.
        let reason = e.to_string().split(" (os error").next().unwrap_or_default().to_owned();
        format!("{} {reason}", tr("The download could not be kept.", "No se pudo guardar la descarga."))
    };
    let wrong = |e: String| {
        log!("version {}: {e}", list.version);
        damaged()
    };
    // Those that came the last time, if it was cut short, are still good.
    let wanted: Vec<String> = list.missing(folder).into_iter().filter(|n| list.file(n).is_some_and(|f| !f.is_in(into))).collect();
    std::fs::create_dir_all(into).map_err(trouble)?;
    for old in std::fs::read_dir(into).map_err(trouble)?.flatten() {
        if !list.file(&old.file_name().to_string_lossy()).is_some_and(|f| f.is_in(into)) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let parts = list.parts_for(&wanted).map_err(wrong)?;
    let total = parts.iter().map(|p| p.size).sum::<u64>().max(1) as f32;
    log!("version {}: {} files to bring, {total} bytes", list.version, wanted.len());
    let address = of_version(&list.version, &list.pack);
    let mut before = 0;
    for stretch in pack::stretches(&parts) {
        let data = bring_part(&address, stretch.clone(), |n| heard((before + n) as f32 / total)).map_err(|e| explain(&e))?;
        before += data.len();
        for part in parts.iter().filter(|p| stretch.contains(&p.at)) {
            let at = (part.at - stretch.start) as usize;
            for program in list.open(part, &data[at..at + part.size as usize]).map_err(wrong)? {
                if wanted.contains(&program.name) {
                    std::fs::write(into.join(&program.name), &program.data).map_err(trouble)?;
                }
            }
        }
    }
    heard(1.0);
    // The last one: without it, what is there is not complete.
    std::fs::write(into.join(LIST), list.to_json()).map_err(trouble)
}

/// Whether everything in a list is either waiting or already in its place, and is what it should be.
pub fn is_complete(list: &List, folder: &Path, waiting: &Path) -> bool {
    list.files.iter().all(|f| f.is_in(waiting) || f.is_in(folder))
}

/// Downloads what changes in a version. `heard` gets how much there is, from 0 to 1.
pub fn download(release: &Release, heard: impl FnMut(f32)) -> Result<(), String> {
    let list = release.list.as_ref().ok_or_else(|| tr("This version has to be downloaded from its page.", "Esta versión hay que descargarla desde su página.").to_owned())?;
    fetch(list, &folder(), &waiting(), heard)
}

/// Puts in place what was downloaded, which closes this version and opens the new one.
pub fn install(release: &Release) -> Result<(), String> {
    // It has been on the disk for a while.
    let (folder, waiting) = (folder(), waiting());
    if !release.list.as_ref().is_some_and(|l| is_complete(l, &folder, &waiting)) {
        return Err(damaged());
    }
    begin(&folder, &waiting, &[]).map(drop)
}

/// A word as Windows expects it. A bar before the last mark would take its meaning away.
fn quoted(word: &str) -> String {
    let bars = word.len() - word.trim_end_matches('\\').len();
    format!("\"{word}{}\"", "\\".repeat(bars))
}

/// Opens the installer of a version, the new one or that of before when it is still the same. Returns its process.
pub fn begin(folder: &Path, waiting: &Path, more: &[String]) -> Result<u32, String> {
    let setup = Some(waiting.join(SETUP)).filter(|p| p.exists()).unwrap_or_else(|| folder.join(SETUP));
    let words: Vec<String> = [FROM.to_owned(), waiting.to_string_lossy().into_owned()].iter().chain(more).map(|w| quoted(w)).collect();
    process::spawn(&setup, &words.join(" ")).map_err(|e| {
        log!("{}: {e}", setup.display());
        e.message()
    })
}

/// Takes away what an update left waiting, once it is not needed.
pub fn tidy() {
    let waiting = waiting();
    if waiting.exists() && !List::of(&waiting).is_some_and(|l| is_newer(&l.version, &installed())) {
        let _ = std::fs::remove_dir_all(waiting);
    }
}

fn explain(failure: &Failure) -> String {
    match failure {
        Failure::Windows(e) => log!("github: {e}"),
        Failure::Status(code) => log!("github: status {code}"),
        Failure::TooLong => log!("github: not what was expected"),
    }
    match failure {
        Failure::Windows(_) => tr("GitHub could not be reached. Check the connection.", "No se pudo llegar a GitHub. Revisa la conexión.").into(),
        Failure::Status(403 | 429) => tr("GitHub asks to wait a while before trying again.", "GitHub pide esperar un rato antes de intentarlo otra vez.").into(),
        Failure::Status(code) => format!("{} {code}.", tr("GitHub answered with the error", "GitHub contestó con el error")),
        Failure::TooLong => unexpected(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::Program;

    #[test]
    fn versions_are_compared_by_their_numbers() {
        assert!(is_newer("v0.10.0", "0.9.9") && is_newer("1.0", "0.9.9") && is_newer("0.1.1", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0") && !is_newer("0.0.9", "0.1.0"));
        for odd in ["", "nightly", "1.0-beta", "1.2.3.4", "1..2"] {
            assert!(!is_newer(odd, "0.0.1"), "{odd}");
        }
    }

    #[test]
    fn a_folder_that_ends_in_a_bar_is_still_one_word() {
        assert_eq!(quoted(r"C:\My apps"), r#""C:\My apps""#);
        assert_eq!(quoted(r"D:\"), r#""D:\\""#);
    }

    #[test]
    fn one_made_from_the_source_does_not_look_for_others() {
        assert!(!is_released() && installed() == "0.0.0");
        assert_eq!(newer(), Ok(None));
    }

    #[test]
    fn the_list_is_found_among_what_a_release_has() {
        let text = r#"{"tag_name":"v0.2.0","body":"Notes","html_url":"https://github.com/a/b/releases/tag/v0.2.0","assets":[
            {"name":"Velora-0.2.0-setup.exe","size":1,"browser_download_url":"https://github.com/a/b/x"},
            {"name":"velora.json","size":3,"browser_download_url":"https://github.com/a/b/list","digest":"sha256:ABCD"}]}"#;
        let release = read_release(text).unwrap();
        assert_eq!((release.version.as_str(), release.notes.as_str()), ("0.2.0", "Notes"));
        assert_eq!(release.list_at, Some(("https://github.com/a/b/list".into(), Some("abcd".into()))));
        assert_eq!(read_release(r#"{"tag_name":"v0.2.0","assets":[]}"#).unwrap().list_at, None);
        assert_eq!(read_release(r#"{"message":"Not Found"}"#), None);
    }

    #[test]
    fn what_waits_is_complete_only_when_every_file_is_right() {
        let base = std::env::temp_dir().join(format!("velora-releases-{}", std::process::id()));
        let (folder, waiting) = (base.join("in"), base.join("out"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&waiting).unwrap();
        let program = |name: &str, data: &[u8]| Program { name: name.into(), data: data.into() };
        let programs = [program("velora-a.exe", b"same"), program("velora-b.exe", b"new")];
        let (list, _) = pack::write("1.0.0", "x.pack", &programs, &[]).unwrap();
        std::fs::write(folder.join("velora-a.exe"), b"same").unwrap();
        std::fs::write(folder.join("velora-b.exe"), b"old").unwrap();
        assert_eq!(list.missing(&folder), ["velora-b.exe"]);
        assert!(!is_complete(&list, &folder, &waiting));
        std::fs::write(waiting.join("velora-b.exe"), b"new").unwrap();
        assert!(is_complete(&list, &folder, &waiting));
        std::fs::write(waiting.join("velora-b.exe"), b"bad").unwrap();
        assert!(!is_complete(&list, &folder, &waiting));
        std::fs::remove_dir_all(base).unwrap();
    }

    /// Goes to the Internet.
    #[test]
    #[ignore]
    fn github_answers() {
        let body = net::get("https://api.github.com/repos/rust-lang/rustup/releases/latest", 4 << 20, |_| {});
        assert!(matches!(body, Ok(_) | Err(Failure::Status(404))), "{body:?}");
        assert!(matches!(net::get("https://api.github.com/repos/rust-lang/there-is-no-such-thing/releases/latest", 1 << 20, |_| {}), Err(Failure::Status(404))));
    }
}
