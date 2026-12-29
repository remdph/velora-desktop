//! Velora Preview, for the other programs: what it opens, and how to ask it to show something without opening it.

use crate::config::Config;
use crate::{log, process};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const PROGRAM: &str = "velora-preview.exe";
/// Starts it only to show something, and stay ready for the next.
pub const LOOK: &str = "--look";

/// Hidden window that takes the requests, while it is ready.
pub const HOST_CLASS: PCWSTR =
    if cfg!(debug_assertions) { w!("Velora.Preview.Host.Dev") } else { w!("Velora.Preview.Host") };
/// The one where things are shown.
pub const LOOK_CLASS: PCWSTR =
    if cfg!(debug_assertions) { w!("Velora.Preview.Look.Dev") } else { w!("Velora.Preview.Look") };

/// `dwData` of the message: something to show.
pub const SHOW: usize = 0x5650_4C4B;

/// Kinds of file that are pictures. Some need what Windows installs from its store to be read.
pub const PICTURES: [&str; 22] = [
    "png", "jpg", "jpeg", "jpe", "jfif", "bmp", "dib", "gif", "tif", "tiff", "webp", "heic", "heif", "avif", "jxl", "ico", "wdp", "jxr", "dds", "dng", "cr2", "nef",
];

fn kind(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

pub fn is_picture(path: &Path) -> bool {
    PICTURES.contains(&kind(path).as_str())
}

pub fn is_pdf(path: &Path) -> bool {
    kind(path) == "pdf"
}

const FILMS: [&str; 10] = ["mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mpg", "mpeg", "3gp"];
const SOUNDS: [&str; 7] = ["mp3", "m4a", "wav", "flac", "aac", "wma", "ogg"];

pub fn is_sound(path: &Path) -> bool {
    SOUNDS.contains(&kind(path).as_str())
}

/// Something that is seen or heard as time passes.
pub fn is_film(path: &Path) -> bool {
    FILMS.contains(&kind(path).as_str()) || is_sound(path)
}

/// Whether Preview knows how to open these files.
pub fn can(files: &[PathBuf]) -> bool {
    !files.is_empty() && files.iter().all(|f| is_picture(f) || is_pdf(f)) && process::component(PROGRAM).is_some()
}

/// Whether these files open in Preview: it knows how to, and the user has not said otherwise.
pub fn takes(files: &[PathBuf]) -> bool {
    can(files) && Config::load().preview.opens
}

/// The program, and the endings of the files it opens.
pub fn program() -> Option<PathBuf> {
    process::component(PROGRAM)
}

pub fn endings() -> impl Iterator<Item = &'static str> {
    PICTURES.into_iter().chain(["pdf"])
}

/// Opens files in it. Each document goes in a window of its own, and the pictures in one.
pub fn open(files: &[PathBuf]) -> bool {
    let Some(program) = process::component(PROGRAM) else { return false };
    let quoted: Vec<String> = files.iter().map(|f| format!("\"{}\"", f.display())).collect();
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    process::spawn(&program, &quoted.join(" ")).inspect_err(|e| log!("preview: {e}")).is_ok()
}

/// What goes with the message: who asks, and the paths, each with a zero after it.
pub fn pack(owner: HWND, paths: &[String]) -> Vec<u16> {
    let mut out: Vec<u16> = (owner.0 as isize).to_string().encode_utf16().chain([0]).collect();
    paths.iter().for_each(|p| out.extend(p.encode_utf16().chain([0])));
    out
}

pub fn unpack(data: &[u16]) -> Option<(HWND, Vec<String>)> {
    let mut parts = data.split(|c| *c == 0).map(String::from_utf16_lossy);
    let owner = parts.next()?.parse::<isize>().ok()?;
    Some((HWND(owner as *mut _), parts.filter(|p| !p.is_empty()).collect()))
}

/// Whether something is being shown now.
pub fn is_looking() -> bool {
    unsafe { FindWindowW(LOOK_CLASS, PCWSTR::null()).is_ok_and(|h| IsWindowVisible(h).as_bool()) }
}

/// Shows files without opening them, as the space bar does. The arrows go back to the window that asked, so that it can
/// choose another and ask again.
pub fn look(owner: HWND, paths: &[String]) -> bool {
    !paths.is_empty() && Config::load().preview.space && show(owner, paths)
}

/// Plays videos and music, in the same window.
pub fn play(owner: HWND, files: &[PathBuf]) -> bool {
    let paths: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    show(owner, &paths)
}

fn show(owner: HWND, paths: &[String]) -> bool {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Ok(host) = unsafe { FindWindowW(HOST_CLASS, PCWSTR::null()) } {
        let data = pack(owner, paths);
        let message = COPYDATASTRUCT { dwData: SHOW, cbData: (data.len() * 2) as u32, lpData: data.as_ptr() as *mut _ };
        let mut taken = 0;
        let sent = unsafe {
            SendMessageTimeoutW(host, WM_COPYDATA, WPARAM(owner.0 as usize), LPARAM((&raw const message) as isize), SMTO_ABORTIFHUNG, 1500, Some(&mut taken))
        };
        if sent.0 != 0 && taken != 0 {
            return true;
        }
    }
    let Some(program) = process::component(PROGRAM) else { return false };
    let quoted: Vec<String> = paths.iter().map(|f| format!("\"{f}\"")).collect();
    process::spawn(&program, &format!("{LOOK} {} {}", owner.0 as isize, quoted.join(" "))).inspect_err(|e| log!("preview: {e}")).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn videos_and_music_are_known_by_their_ending() {
        let film = |name: &str| (is_film(Path::new(name)), is_sound(Path::new(name)));
        assert_eq!(film(r"C:\a\Recording 2026-12-29 012514.MP4"), (true, false));
        assert_eq!(film("song.flac"), (true, true));
        assert_eq!(film("mp4"), (false, false));
        assert_eq!(film("photo.jpg"), (false, false));
    }

    #[test]
    fn what_is_asked_arrives_whole() {
        let paths = [r"C:\Año\foto 1.jpg".to_owned(), r"D:\b.pdf".to_owned()];
        let owner = HWND(0x1234 as *mut _);
        assert_eq!(unpack(&pack(owner, &paths)), Some((owner, paths.to_vec())));
        assert_eq!(unpack(&[]), None);
    }

    #[test]
    fn it_is_offered_for_all_it_opens() {
        let all: Vec<_> = endings().collect();
        assert!(all.contains(&"pdf") && all.contains(&"png") && all.len() == PICTURES.len() + 1);
        assert!(all.iter().all(|e| is_pdf(&Path::new("a").with_extension(e)) || is_picture(&Path::new("a").with_extension(e))));
    }

    #[test]
    fn it_goes_by_the_name() {
        assert!(is_picture(Path::new("a/B.JPG")) && is_picture(Path::new("x.heic")) && !is_picture(Path::new("x.pdf")) && !is_picture(Path::new("jpg")));
        assert!(is_pdf(Path::new("c.Pdf")) && !is_pdf(Path::new("pdf")));
    }
}
