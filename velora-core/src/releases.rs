//! New versions of Velora, from the releases of its public repository on GitHub.
//!
//! It takes an installer that is, byte by byte, the one GitHub says it has. When it is signed itself, it also takes those
//! with its own signature.

use crate::i18n::tr;
use crate::net::{Failure, get};
use crate::{log, process, win};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use windows::Win32::Foundation::{HWND, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash, CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
use windows::Win32::Security::WinTrust::*;
use windows::core::{HSTRING, PCWSTR};

/// Owner and name of the repository on GitHub. While it is empty, nobody looks for new versions.
pub const REPOSITORY: &str = "remdph/velora-desktop";

/// The version that is running.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The hash of the last installer that was downloaded, as GitHub gave it.
static EXPECTED: Mutex<Option<String>> = Mutex::new(None);

/// Who signed the program that is running.
static OWN: LazyLock<Option<String>> = LazyLock::new(|| signer(&std::env::current_exe().ok()?));

/// Whether an installer has the signature of this program, if this one has any.
fn is_ours(own: Option<&str>, other: Option<&str>) -> bool {
    own.is_some() && other == own
}

#[derive(Clone, Debug, PartialEq)]
pub struct Installer {
    pub address: String,
    pub bytes: u64,
    /// SHA-256 in hexadecimal, when GitHub says it.
    pub digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    /// Where a person reads about it.
    pub page: String,
    pub installer: Option<Installer>,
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

/// The version that is installed, which is not that of this program when it has been open since before an update.
pub fn installed() -> String {
    let on_disk = std::env::current_exe().ok().and_then(|p| crate::win::file_version(&p));
    on_disk.filter(|v| is_newer(v, VERSION)).unwrap_or_else(|| VERSION.to_owned())
}

fn read_release(text: &str) -> Option<Release> {
    let json: Value = serde_json::from_str(text).ok()?;
    let word = |v: &Value, name: &str| v[name].as_str().unwrap_or_default().to_owned();
    let version = word(&json, "tag_name").trim_start_matches(['v', 'V']).to_owned();
    numbers(&version)?;
    let installer = json["assets"].as_array()?.iter().find(|a| {
        let name = word(a, "name").to_lowercase();
        name.starts_with("velora") && name.ends_with("-setup.exe") && !name.contains("-dev")
    });
    Some(Release {
        version,
        notes: word(&json, "body"),
        page: word(&json, "html_url"),
        installer: installer.map(|a| Installer {
            address: word(a, "browser_download_url"),
            bytes: a["size"].as_u64().unwrap_or(0),
            digest: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase),
        }),
    })
}

/// The last version published, if it is newer than the one that is installed.
pub fn newer() -> std::result::Result<Option<Release>, String> {
    if REPOSITORY.is_empty() {
        return Ok(None);
    }
    let answer = get(&format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"), 4 << 20, |_| {});
    let body = match answer {
        Ok(body) => body,
        // There is none yet.
        Err(Failure::Status(404)) => return Ok(None),
        Err(e) => return Err(explain(&e)),
    };
    let release = read_release(&String::from_utf8_lossy(&body)).ok_or_else(|| tr("GitHub answered something unexpected.", "GitHub contestó algo inesperado.").to_owned())?;
    Ok(is_newer(&release.version, &installed()).then_some(release))
}

/// Downloads the installer and checks it. `heard` gets how much there is, from 0 to 1.
pub fn download(release: &Release, mut heard: impl FnMut(f32)) -> std::result::Result<PathBuf, String> {
    let missing = || tr("This version has no installer.", "Esta versión no tiene instalador.").to_owned();
    let installer = release.installer.as_ref().ok_or_else(missing)?;
    if !installer.address.starts_with(&format!("https://github.com/{REPOSITORY}/")) {
        return Err(missing());
    }
    const MOST: usize = 300 << 20;
    let total = installer.bytes.max(1) as f32;
    let data = get(&installer.address, MOST, |n| heard((n as f32 / total).min(1.0))).map_err(|e| explain(&e))?;
    if installer.digest.as_ref().is_some_and(|d| *d != hash(&data)) {
        return Err(tr("The download was damaged. Try again.", "La descarga llegó dañada. Inténtalo de nuevo.").into());
    }
    EXPECTED.lock().unwrap().clone_from(&installer.digest);
    let folder = log::data_dir().join("updates");
    let file = folder.join(format!("Velora-{}-setup.exe", release.version));
    let write = || -> std::io::Result<()> {
        // Those of before are not needed any more.
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder)?;
        std::fs::File::create(&file)?.write_all(&data)
    };
    write().map_err(|e| e.to_string())?;
    check(&file, &release.version).inspect_err(|_| drop(std::fs::remove_file(&file)))?;
    Ok(file)
}

/// Whether a file is the installer of that version, made by who makes Velora.
pub fn check(file: &Path, version: &str) -> std::result::Result<(), String> {
    let signer = signer(file);
    // Whether it is the very file GitHub has.
    let same = || EXPECTED.lock().unwrap().as_ref().is_some_and(|d| std::fs::read(file).is_ok_and(|data| hash(&data) == *d));
    if !is_ours(OWN.as_deref(), signer.as_deref()) && !same() {
        log!("{}: signed by {signer:?}", file.display());
        return Err(tr("The installer is not the one the makers of Velora published, so it was discarded.", "El instalador no es el que publicaron los autores de Velora, así que se descartó.").into());
    }
    // An old one is well signed too, and somebody could offer it as new.
    let inside = win::file_version(file);
    if inside.as_deref().and_then(numbers) != numbers(version) {
        log!("{}: version {inside:?}", file.display());
        return Err(tr("The installer is of another version, so it was discarded.", "El instalador es de otra versión, así que se descartó.").into());
    }
    Ok(())
}

/// Opens the installer, which takes the place of this version and opens the new one.
pub fn install(file: &Path, version: &str) -> std::result::Result<(), String> {
    // It has been on the disk for a while.
    check(file, version)?;
    process::spawn(file, "").map(drop).map_err(|e| e.message())
}

fn hash(data: &[u8]) -> String {
    let mut out = [0u8; 32];
    let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// The name in the signature of a program, when Windows trusts it.
fn signer(file: &Path) -> Option<String> {
    let path = HSTRING::from(file);
    unsafe {
        let mut subject = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(path.as_ptr()), ..Default::default() };
        let mut data = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut subject },
            dwStateAction: WTD_STATEACTION_VERIFY,
            ..Default::default()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let nobody = HWND(INVALID_HANDLE_VALUE.0);
        let trusted = WinVerifyTrust(nobody, &mut action, (&raw mut data).cast()) == 0;
        let name = trusted.then(|| {
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            let signer = if provider.is_null() { std::ptr::null_mut() } else { WTHelperGetProvSignerFromChain(provider, 0, false, 0) };
            let certificate = if signer.is_null() { std::ptr::null_mut() } else { WTHelperGetProvCertFromChain(signer, 0) };
            if certificate.is_null() {
                return None;
            }
            let mut buffer = [0u16; 256];
            CertGetNameStringW((*certificate).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buffer));
            Some(win::from_wide(&buffer)).filter(|n| !n.is_empty())
        });
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(nobody, &mut action, (&raw mut data).cast());
        name.flatten()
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
        Failure::TooLong => tr("GitHub answered something unexpected.", "GitHub contestó algo inesperado.").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_their_numbers() {
        assert!(is_newer("v0.10.0", "0.9.9") && is_newer("1.0", "0.9.9") && is_newer("0.1.1", "0.1.0"));
        assert!(installed() == VERSION);
        assert!(!is_newer("0.1.0", "0.1.0") && !is_newer("0.0.9", "0.1.0"));
        for odd in ["", "nightly", "1.0-beta", "1.2.3.4", "1..2"] {
            assert!(!is_newer(odd, "0.0.1"), "{odd}");
        }
    }

    #[test]
    fn the_installer_is_found_among_what_a_release_has() {
        let text = r#"{"tag_name":"v0.2.0","body":"Notes","html_url":"https://github.com/a/b/releases/tag/v0.2.0","assets":[
            {"name":"Velora-0.2.0-dev-setup.exe","size":1,"browser_download_url":"https://github.com/a/b/dev"},
            {"name":"source.zip","size":2,"browser_download_url":"https://github.com/a/b/zip"},
            {"name":"Velora-0.2.0-setup.exe","size":3,"browser_download_url":"https://github.com/a/b/x","digest":"sha256:ABCD"}]}"#;
        let release = read_release(text).unwrap();
        assert_eq!((release.version.as_str(), release.notes.as_str()), ("0.2.0", "Notes"));
        assert_eq!(release.installer, Some(Installer { address: "https://github.com/a/b/x".into(), bytes: 3, digest: Some("abcd".into()) }));
        assert_eq!(read_release(r#"{"tag_name":"v0.2.0","assets":[]}"#).unwrap().installer, None);
        assert_eq!(read_release(r#"{"message":"Not Found"}"#), None);
    }

    #[test]
    fn a_hash_is_the_usual_one() {
        assert_eq!(hash(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn the_same_signature_is_enough_and_any_other_is_not() {
        let (velora, other) = (Some("Velora"), Some("Somebody Else"));
        assert!(is_ours(velora, velora));
        assert!(!is_ours(velora, other) && !is_ours(velora, None));
        // Two files without a signature have nothing in common.
        assert!(!is_ours(None, None) && !is_ours(None, velora));
    }

    #[test]
    fn only_the_signature_of_velora_counts() {
        // Signed by Microsoft, inside or in a catalogue, and not signed by anyone.
        let explorer = process::windows_explorer();
        assert!(signer(&explorer).is_none_or(|s| s.contains("Microsoft")));
        assert!(check(&explorer, "10.0.0").is_err());
        let own = std::env::current_exe().unwrap();
        assert_eq!(signer(&own), None);
        assert!(check(&own, VERSION).is_err());
    }

    /// Goes to the Internet.
    #[test]
    #[ignore]
    fn github_answers() {
        let body = get("https://api.github.com/repos/rust-lang/rustup/releases/latest", 4 << 20, |_| {});
        assert!(matches!(body, Ok(_) | Err(Failure::Status(404))), "{body:?}");
        assert!(matches!(get("https://api.github.com/repos/rust-lang/there-is-no-such-thing/releases/latest", 1 << 20, |_| {}), Err(Failure::Status(404))));
    }
}
