//! Loads icons and thumbnails off the UI thread; some shell extensions take seconds.

use super::Pidl;
use crate::gfx::{self, Pixels};
use crate::{components, log};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromIDList, SHCreateItemFromParsingName, SHGSI_ICON, SHGSI_LARGEICON,
    SHGetStockIconInfo, SHSTOCKICONINFO, SIID_LINK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GCLP_HICON, GetClassLongPtrW, HICON, ICON_BIG, PostMessageW, PrivateExtractIconsW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    WM_GETICON,
};
use windows::core::{Error, HSTRING, Result};

pub struct LoadedImage {
    pub key: String,
    pub size: u32,
    pub pixels: Pixels,
}

enum Source {
    Item(Pidl),
    /// Found by the loader, because asking the shell takes time too.
    Name(String),
}

struct Request {
    source: Source,
    key: String,
    size: u32,
    icon_only: bool,
    /// Times it has failed.
    failed: usize,
}

/// Seconds until something that failed is asked for again: a program may be in the middle of being replaced.
const AGAIN: [u64; 3] = [2, 8, 30];

#[derive(Default)]
struct Queue {
    pending: Mutex<Vec<Request>>,
    ready: Condvar,
}

/// The most recent request is served first, because it is what the user is looking at.
pub struct ImageLoader(Arc<Queue>);

/// The program of Velora that something is about, by its path or by its name among the components. `None` for the rest.
fn own_program(name: &str) -> Option<PathBuf> {
    let name = name.strip_prefix("app:").unwrap_or(name);
    if let Some(component) = components::find(name) {
        return component.path();
    }
    let path = Path::new(name);
    let here = std::env::current_exe().ok()?;
    let file = path.file_name()?.to_string_lossy().to_lowercase();
    let own = path.parent().is_some_and(|p| Some(p) == here.parent()) && file.starts_with("velora-") && file.ends_with(".exe");
    own.then(|| path.to_owned())
}

/// The icon inside a program, without asking the shell. The shell remembers what it saw the first time, and if the
/// program was being replaced just then, it goes on giving a blank sheet.
fn icon_inside(wic: &IWICImagingFactory, program: &Path, size: u32) -> Result<Pixels> {
    // Those that are drawn. Another size would be stretched badly.
    const DRAWN: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];
    let drawn = DRAWN.into_iter().find(|d| *d >= size).unwrap_or(256) as i32;
    let mut path = [0u16; 260];
    let wide: Vec<u16> = program.as_os_str().encode_wide().collect();
    path.get_mut(..wide.len()).filter(|p| p.len() < 260).ok_or(Error::from(E_INVALIDARG))?.copy_from_slice(&wide);
    let mut icon = [HICON::default()];
    unsafe {
        let found = PrivateExtractIconsW(&path, 0, drawn, drawn, Some(&mut icon), None, 0);
        if found == 0 || found == u32::MAX || icon[0].is_invalid() {
            return Err(E_FAIL.into());
        }
        let pixels = gfx::pixels_from_icon(wic, icon[0]);
        let _ = DestroyIcon(icon[0]);
        gfx::shrunk(wic, pixels?, size)
    }
}

impl ImageLoader {
    /// Posts `message` to `target` with a `Box<LoadedImage>` in `lParam`; see [`ImageLoader::receive`].
    pub fn new(target: HWND, message: u32, threads: usize) -> Self {
        let queue = Arc::new(Queue::default());
        let target = target.0 as isize;
        for _ in 0..threads {
            let queue = queue.clone();
            std::thread::spawn(move || work(&queue, target, message));
        }
        Self(queue)
    }

    pub fn request(&self, pidl: Pidl, key: String, size: u32, icon_only: bool) {
        self.push(Request { source: Source::Item(pidl), key, size, icon_only, failed: 0 });
    }

    /// Like [`ImageLoader::request`], by path or shell name, which is also the key.
    pub fn request_name(&self, name: &str, size: u32, icon_only: bool) {
        self.push(Request { source: Source::Name(name.to_owned()), key: name.to_owned(), size, icon_only, failed: 0 });
    }

    fn push(&self, request: Request) {
        self.0.pending.lock().unwrap().push(request);
        self.0.ready.notify_one();
    }

    /// Forgets what has not started loading and returns the keys, so that they can be requested again.
    pub fn cancel(&self) -> Vec<String> {
        self.0.pending.lock().unwrap().drain(..).map(|r| r.key).collect()
    }

    /// Takes the image out of a message sent by the loader.
    ///
    /// # Safety
    /// `l` must be the `lParam` of the message given to [`ImageLoader::new`], used only once.
    pub unsafe fn receive(l: LPARAM) -> LoadedImage {
        *unsafe { Box::from_raw(l.0 as *mut LoadedImage) }
    }
}

fn work(queue: &Arc<Queue>, target: isize, message: u32) {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let Ok(wic) = gfx::wic_factory() else { return };
    loop {
        let request = {
            let mut pending = queue.pending.lock().unwrap();
            loop {
                match pending.pop() {
                    Some(request) => break request,
                    None => pending = queue.ready.wait(pending).unwrap(),
                }
            }
        };
        let load = || -> Result<Pixels> {
            if request.icon_only && let Some(program) = own_program(&request.key) {
                return icon_inside(&wic, &program, request.size);
            }
            let item: IShellItemImageFactory = match &request.source {
                Source::Item(pidl) => unsafe { SHCreateItemFromIDList(pidl.as_ptr())? },
                Source::Name(name) => unsafe { SHCreateItemFromParsingName(&HSTRING::from(name.as_str()), None)? },
            };
            gfx::shell_image(&wic, &item, request.size, request.icon_only)
        };
        match load() {
            Ok(pixels) => {
                let raw = Box::into_raw(Box::new(LoadedImage { key: request.key, size: request.size, pixels }));
                let hwnd = HWND(target as *mut _);
                if unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(raw as isize)) }.is_err() {
                    drop(unsafe { Box::from_raw(raw) });
                    return; // The window is gone.
                }
            }
            Err(e) => {
                log!("image for {}: {e}", request.key);
                if let Some(wait) = AGAIN.get(request.failed) {
                    let (queue, wait) = (queue.clone(), Duration::from_secs(*wait));
                    std::thread::spawn(move || {
                        std::thread::sleep(wait);
                        queue.pending.lock().unwrap().push(Request { failed: request.failed + 1, ..request });
                        queue.ready.notify_one();
                    });
                }
            }
        }
    }
}

/// Icon of anything the shell can name, at any size up to 256.
pub fn named_icon(wic: &IWICImagingFactory, name: &str, size: u32) -> Result<Pixels> {
    if let Some(program) = own_program(name) {
        return icon_inside(wic, &program, size);
    }
    let item: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(&HSTRING::from(name), None)? };
    gfx::shell_image(wic, &item, size, true)
}

/// The icon a program gave to its own window.
fn window_icon(hwnd: HWND) -> HICON {
    unsafe {
        let mut icon = 0usize;
        SendMessageTimeoutW(hwnd, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut icon));
        if icon == 0 {
            icon = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        HICON(icon as *mut _)
    }
}

/// Icon of an application: from what starts it, else its program, else one of its windows.
pub fn app_icon(wic: &IWICImagingFactory, source: &str, exe: &str, window: HWND, size: u32) -> Result<Pixels> {
    named_icon(wic, source, size)
        .or_else(|_| named_icon(wic, exe, size))
        .or_else(|_| gfx::pixels_from_icon(wic, window_icon(window)))
}

/// The small arrow Windows draws over shortcuts.
pub fn shortcut_arrow(gfx: &gfx::Gfx) -> Option<gfx::Bitmap> {
    unsafe {
        let mut info = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        SHGetStockIconInfo(SIID_LINK, SHGSI_ICON | SHGSI_LARGEICON, &mut info).ok()?;
        let pixels = gfx::pixels_from_icon(&gfx.wic, info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        gfx.bitmap(&pixels.ok()?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_programs_beside_this_one_are_ours() {
        let here = std::env::current_exe().unwrap().with_file_name("velora-files.exe");
        assert_eq!(own_program(&here.to_string_lossy()), Some(here.clone()));
        for other in [r"C:\Other\velora-files.exe", r"C:\Windows\explorer.exe", "velora-files.exe", r"shell:AppsFolder\x!App", "app:C:\\x.exe", ""] {
            assert_eq!(own_program(other), None, "{other}");
        }
    }

    #[test]
    fn an_icon_is_read_from_inside_at_any_size() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let wic = gfx::wic_factory().unwrap();
        // The function reads these files just like programs.
        let drawing = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\velora-files\assets\icon.ico");
        for size in [16, 44, 84, 96, 200, 256] {
            let pixels = icon_inside(&wic, &drawing, size).unwrap();
            assert_eq!((pixels.width, pixels.height), (size, size));
            assert!(pixels.data.as_chunks::<4>().0.iter().any(|p| p[3] > 200), "{size} is empty");
        }
        // Without a program or without an icon there is no blank sheet, but an answer that can be tried again.
        assert!(icon_inside(&wic, Path::new(r"C:\there is\nothing.exe"), 48).is_err());
    }
}
