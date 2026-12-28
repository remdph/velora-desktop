//! Loads icons and thumbnails off the UI thread; some shell extensions take seconds.

use super::Pidl;
use crate::gfx::{self, Pixels};
use crate::log;
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromIDList, SHCreateItemFromParsingName, SHGSI_ICON, SHGSI_LARGEICON,
    SHGetStockIconInfo, SHSTOCKICONINFO, SIID_LINK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GCLP_HICON, GetClassLongPtrW, HICON, ICON_BIG, PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    WM_GETICON,
};
use windows::core::{HSTRING, Result};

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
}

#[derive(Default)]
struct Queue {
    pending: Mutex<Vec<Request>>,
    ready: Condvar,
}

/// The most recent request is served first, because it is what the user is looking at.
pub struct ImageLoader(Arc<Queue>);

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
        self.push(Request { source: Source::Item(pidl), key, size, icon_only });
    }

    /// Like [`ImageLoader::request`], by path or shell name, which is also the key.
    pub fn request_name(&self, name: &str, size: u32, icon_only: bool) {
        self.push(Request { source: Source::Name(name.to_owned()), key: name.to_owned(), size, icon_only });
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

fn work(queue: &Queue, target: isize, message: u32) {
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
            Err(e) => log!("image for {}: {e}", request.key),
        }
    }
}

/// Icon of anything the shell can name, at any size up to 256.
pub fn named_icon(wic: &IWICImagingFactory, name: &str, size: u32) -> Result<Pixels> {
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
