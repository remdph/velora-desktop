//! Where captures go: files, the clipboard, and other programs.

use std::path::{Path, PathBuf};
use velora_core::config::{CaptureOptions, RecordOptions};
use velora_core::gfx::{self, Pixels};
use velora_core::i18n::tr;
use velora_core::win::take_pwstr;
use windows::Win32::Foundation::{HWND, SYSTEMTIME};
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, HSTRING, Result, w};

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_CREATE, None).ok().map(|p| PathBuf::from(take_pwstr(p))) }
}

/// A folder the user wrote, with the variables of Windows in it.
fn written(text: &str) -> Option<PathBuf> {
    let text = text.trim().trim_matches('"');
    let mut out = String::new();
    let mut parts = text.split('%');
    out.push_str(parts.next()?);
    while let Some(name) = parts.next() {
        match (std::env::var(name), parts.next()) {
            (Ok(value), Some(rest)) => out += &(value + rest),
            (_, rest) => out += &format!("%{name}{}", rest.map_or(String::new(), |r| format!("%{r}"))),
        }
    }
    let path = PathBuf::from(out);
    path.is_absolute().then_some(path)
}

pub fn pictures(options: &CaptureOptions) -> PathBuf {
    let folder = written(&options.folder).or_else(|| known(&FOLDERID_Screenshots)).unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&folder);
    folder
}

pub fn videos(options: &RecordOptions) -> PathBuf {
    let usual = || known(&FOLDERID_Videos).map(|f| f.join(tr("Screen Recordings", "Grabaciones de pantalla")));
    let folder = written(&options.folder).or_else(usual).unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// A name with the codes of `strftime`: those that make sense in a name.
pub fn named(pattern: &str, t: &SYSTEMTIME) -> String {
    let mut out = String::new();
    let mut letters = pattern.chars();
    while let Some(c) = letters.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match letters.next() {
            Some('Y') => out += &format!("{:04}", t.wYear),
            Some('y') => out += &format!("{:02}", t.wYear % 100),
            Some('m') => out += &format!("{:02}", t.wMonth),
            Some('d') => out += &format!("{:02}", t.wDay),
            Some('H') => out += &format!("{:02}", t.wHour),
            Some('I') => out += &format!("{:02}", (t.wHour + 11) % 12 + 1),
            Some('p') => out += if t.wHour < 12 { "AM" } else { "PM" },
            Some('M') => out += &format!("{:02}", t.wMinute),
            Some('S') => out += &format!("{:02}", t.wSecond),
            Some('F') => out += &format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay),
            Some('T') => out += &format!("{:02}-{:02}-{:02}", t.wHour, t.wMinute, t.wSecond),
            Some('%') => out.push('%'),
            Some(other) => out.extend(['%', other]),
            None => out.push('%'),
        }
    }
    let clean: String = out.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c }).collect();
    clean.trim().trim_end_matches('.').to_owned()
}

/// A file that is not there yet.
pub fn free(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let name = if name.is_empty() { tr("Capture", "Captura") } else { name };
    let numbered = |n: u32| folder.join(if n == 1 { format!("{name}.{extension}") } else { format!("{name} ({n}).{extension}") });
    (1..10_000).map(numbered).find(|p| !p.exists()).unwrap_or_else(|| numbered(10_000))
}

fn now() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

pub fn picture_name(options: &CaptureOptions) -> String {
    let own = named(&options.name, &now());
    if own.is_empty() { named(tr("Screenshot %F %H%M%S", "Captura %F %H%M%S"), &now()) } else { own }
}

pub fn picture_file(options: &CaptureOptions) -> PathBuf {
    free(&pictures(options), &picture_name(options), &options.format)
}

pub fn video_file(options: &RecordOptions) -> PathBuf {
    free(&videos(options), &named(tr("Recording %F %H%M%S", "Grabación %F %H%M%S"), &now()), "mp4")
}

/// The picture as a file of the kind its name says.
pub fn encode(pixels: &Pixels, path: &Path, options: &CaptureOptions) -> Result<Vec<u8>> {
    let wic = gfx::wic_factory()?;
    let is_jpg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
    if is_jpg { gfx::jpg(&wic, pixels, options.jpeg_quality / 100.0) } else { gfx::png(&wic, pixels) }
}

/// Asks where to save it.
pub fn ask(owner: HWND, suggested: &Path) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        let kinds = [COMDLG_FILTERSPEC { pszName: w!("PNG"), pszSpec: w!("*.png") }, COMDLG_FILTERSPEC { pszName: w!("JPG"), pszSpec: w!("*.jpg;*.jpeg") }];
        dialog.SetFileTypes(&kinds)?;
        let is_jpg = suggested.extension().is_some_and(|e| e == "jpg");
        dialog.SetFileTypeIndex(if is_jpg { 2 } else { 1 })?;
        dialog.SetDefaultExtension(if is_jpg { w!("jpg") } else { w!("png") })?;
        dialog.SetFileName(&HSTRING::from(suggested.file_name().unwrap_or_default()))?;
        if let Some(folder) = suggested.parent() {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(folder), None)?;
            dialog.SetFolder(&item)?;
        }
        match dialog.Show(Some(owner)) {
            Err(e) if e.code() == windows::Win32::Foundation::ERROR_CANCELLED.to_hresult() => return Ok(None),
            other => other?,
        }
        Ok(Some(PathBuf::from(take_pwstr(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?))))
    }
}

/// Size of a file in words.
pub fn weight(bytes: u64) -> String {
    let n = bytes as f64;
    match bytes {
        0..1_000_000 => format!("{:.0} KB", (n / 1e3).max(1.0)),
        1_000_000..100_000_000 => format!("{:.1} MB", n / 1e6),
        100_000_000..1_000_000_000 => format!("{:.0} MB", n / 1e6),
        _ => format!("{:.2} GB", n / 1e9),
    }
}

/// Minutes and seconds, and hours when there are any.
pub fn length(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NIGHT: SYSTEMTIME = SYSTEMTIME { wYear: 2026, wMonth: 3, wDayOfWeek: 0, wDay: 9, wHour: 0, wMinute: 5, wSecond: 7, wMilliseconds: 0 };

    #[test]
    fn names_follow_their_codes_and_are_always_valid() {
        assert_eq!(named("Captura %F %H%M%S", &NIGHT), "Captura 2026-03-09 000507");
        assert_eq!(named("%d/%m/%y %I:%M %p", &NIGHT), "09-03-26 12-05 AM");
        assert_eq!(named("100%% %q %", &NIGHT), "100% %q %");
        assert_eq!(named("  hola?. ", &NIGHT), "hola-");
    }

    #[test]
    fn nothing_is_written_over() {
        let folder = std::env::temp_dir().join(format!("velora-capture-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let first = free(&folder, "a", "png");
        std::fs::write(&first, "x").unwrap();
        assert_eq!(free(&folder, "a", "png").file_name().unwrap(), "a (2).png");
        assert_eq!(free(&folder, "a", "jpg").file_name().unwrap(), "a.jpg");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn folders_may_have_variables() {
        assert_eq!(written(r"%SystemRoot%\x"), Some(PathBuf::from(std::env::var("SystemRoot").unwrap() + r"\x")));
        assert_eq!(written(r"C:\a%b"), Some(PathBuf::from(r"C:\a%b")));
        assert_eq!((written(""), written("sin raíz")), (None, None));
    }

    #[test]
    fn sizes_and_times_are_short() {
        assert_eq!((weight(300), weight(2_460_000), weight(3_210_000_000)), ("1 KB".into(), "2.5 MB".into(), "3.21 GB".into()));
        assert_eq!((length(7), length(3725)), ("00:07".into(), "1:02:05".into()));
    }

    #[test]
    fn files_are_what_their_name_says() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let options = velora_core::config::Config::default().capture;
        let pixels = Pixels { width: 64, height: 64, data: (0..64 * 64).flat_map(|i| [i as u8, (i / 64) as u8 * 4, 90, 255]).collect() };
        let png = encode(&pixels, Path::new("a.png"), &options).unwrap();
        let jpg = encode(&pixels, Path::new("a.JPG"), &options).unwrap();
        let worse = encode(&pixels, Path::new("a.jpg"), &CaptureOptions { jpeg_quality: 20.0, ..options }).unwrap();
        assert_eq!((&png[1..4], &jpg[..3]), (&b"PNG"[..], &[0xFF, 0xD8, 0xFF][..]));
        assert!(worse.len() < jpg.len(), "{} {}", worse.len(), jpg.len());
    }
}
