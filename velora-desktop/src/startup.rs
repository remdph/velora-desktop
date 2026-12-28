//! What Windows leaves to the desktop when someone signs in: opening the programs that start on their own.
//!
//! Windows has a program for those in the registry, which also respects what the user turned off in Task Manager.
//! Nobody else looks at the Startup folders. Each part is noted down where Explorer does it, so that none of them runs
//! twice in a session, whoever the desktop is.

use std::path::{Path, PathBuf};
use velora_core::reg::{self, HKCU, HKEY, HKLM};
use velora_core::{log, process};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::core::Result;

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";
const REGISTRY_DONE: &str = "RunStuffHasBeenRun";
const FOLDERS_DONE: &str = "StartupHasBeenRun";

/// What Explorer keeps about this session. It goes when the session ends.
fn session() -> Result<String> {
    let mut id = 0;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut id)? };
    Ok(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{id}"))
}

/// Whether the user left it on. The first byte says it, and there is nothing until something changes it.
fn is_on(state: Option<&[u8]>) -> bool {
    state.and_then(|s| s.first()).is_none_or(|first| first & 1 == 0)
}

fn folders() -> impl Iterator<Item = (HKEY, PathBuf)> {
    const INSIDE: &str = r"Microsoft\Windows\Start Menu\Programs\Startup";
    let folder = |variable: &str| Some(PathBuf::from(std::env::var_os(variable)?).join(INSIDE));
    [(HKCU, folder("APPDATA")), (HKLM, folder("ProgramData"))].into_iter().filter_map(|(root, f)| Some((root, f?)))
}

fn is_hidden(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    path.metadata().is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0)
}

/// What the Startup folders have that has to be opened.
fn in_folders() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for (root, folder) in folders() {
        for path in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !name.eq_ignore_ascii_case("desktop.ini") && !is_hidden(&path) && is_on(reg::binary(root, APPROVED, &name).as_deref()) {
                found.push(path);
            }
        }
    }
    found
}

/// Opens everything that has to start with the session and has not started yet.
pub fn run() {
    let session = match session() {
        Ok(session) => session,
        Err(e) => return log!("startup: {e}"),
    };
    if !reg::exists(HKCU, &format!(r"{session}\{REGISTRY_DONE}")) {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or(r"C:\Windows".into())).join("System32");
        match process::spawn(&system.join("runonce.exe"), "/AlternateShellStartup") {
            Ok(_) => log!("startup: programs in the registry"),
            Err(e) => log!("startup: {e}"),
        }
    }
    let done = format!(r"{session}\{FOLDERS_DONE}");
    if reg::exists(HKCU, &done) {
        return;
    }
    if let Err(e) = reg::create_volatile(HKCU, &done) {
        log!("startup: {e}");
    }
    for path in in_folders() {
        log!("startup: {}", path.display());
        process::open(None, &path.to_string_lossy(), "");
    }
}

#[cfg(test)]
mod tests {
    use super::is_on;

    #[test]
    fn what_was_turned_off_stays_closed() {
        assert!(is_on(None) && is_on(Some(&[])) && is_on(Some(&[2, 0, 0])) && is_on(Some(&[6])));
        assert!(!is_on(Some(&[3, 0, 0, 0, 1])) && !is_on(Some(&[7])));
    }
}
