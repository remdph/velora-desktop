//! Logos and screenshots, brought from the servers of the store when they are about to be seen.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use velora_core::gfx::{self, Bitmap, Gfx, Pixels};
use velora_core::{log, net};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Default)]
struct Queue {
    /// The last one is brought first, because it is what the user is looking at.
    pending: Mutex<Vec<String>>,
    ready: Condvar,
}

/// What a picture is like, for those that would not be seen on a background like them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    /// It has its own background, or colours of its own.
    Own,
    /// Only something almost white, with nothing behind.
    Light,
    Dark,
}

#[derive(Clone)]
pub struct Seen {
    pub bitmap: Bitmap,
    pub tone: Tone,
}

pub struct Pictures {
    queue: Arc<Queue>,
    /// `None` while it is on its way, and when it could not be brought.
    have: RefCell<HashMap<String, Option<Seen>>>,
}

fn tone(pixels: &Pixels) -> Tone {
    let (mut solid, mut light, mut grey) = (0.0f32, 0.0f32, true);
    for p in pixels.data.as_chunks::<4>().0 {
        let a = p[3] as f32 / 255.0;
        if a < 0.5 {
            continue;
        }
        let (b, g, r) = (p[0] as f32 / 255.0 / a, p[1] as f32 / 255.0 / a, p[2] as f32 / 255.0 / a);
        solid += 1.0;
        light += 0.2126 * r + 0.7152 * g + 0.0722 * b;
        grey &= r.max(g).max(b) - r.min(g).min(b) < 0.25;
    }
    let share = solid / (pixels.width * pixels.height).max(1) as f32;
    // One that fills its place brings its own background.
    if solid == 0.0 || share > 0.75 || !grey {
        return Tone::Own;
    }
    match light / solid {
        l if l > 0.85 => Tone::Light,
        l if l < 0.15 => Tone::Dark,
        _ => Tone::Own,
    }
}

pub struct Brought {
    address: String,
    pixels: Option<Pixels>,
}

/// Only from where the store keeps them.
fn is_known(address: &str) -> bool {
    let host = address.strip_prefix("https://").and_then(|a| a.split('/').next()).unwrap_or_default();
    ["store-images.s-microsoft.com", "store-images.microsoft.com", "images-eds-ssl.xboxlive.com", "images-eds.xboxlive.com"].contains(&host)
}

/// The address of a picture as large as it is going to be seen, in pixels.
pub fn sized(address: &str, width: u32, height: u32, photo: bool) -> String {
    if address.contains("xboxlive.com") {
        let kind = if photo { "jpg" } else { "png" };
        return format!("{}&w={width}&h={height}&format={kind}", address.replace("&format=source", ""));
    }
    let end = if photo { "&q=88&format=jpg" } else { "" };
    let height = if photo { String::new() } else { format!("&h={height}") };
    format!("{}?w={width}{height}{end}", address.split('?').next().unwrap_or(address))
}

fn bring(address: &str) -> Option<Pixels> {
    const MOST: usize = 12 << 20;
    if !is_known(address) {
        return None;
    }
    let data = net::get(address, MOST, |_| {}).inspect_err(|e| log!("picture: {e:?}")).ok()?;
    let wic = gfx::wic_factory().ok()?;
    gfx::pixels_from_memory(&wic, &data).inspect_err(|e| log!("picture: {e}")).ok()
}

impl Pictures {
    /// `message` arrives at `window` with each one, for [`Pictures::receive`].
    pub fn new(window: HWND, message: u32) -> Self {
        let queue = Arc::new(Queue::default());
        let window = window.0 as isize;
        for _ in 0..6 {
            let queue = queue.clone();
            std::thread::spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                loop {
                    let address = {
                        let mut pending = queue.pending.lock().unwrap();
                        loop {
                            match pending.pop() {
                                Some(next) => break next,
                                None => pending = queue.ready.wait(pending).unwrap(),
                            }
                        }
                    };
                    let one = Box::new(Brought { pixels: bring(&address), address });
                    let raw = Box::into_raw(one);
                    if unsafe { PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(raw as isize)) }.is_err() {
                        drop(unsafe { Box::from_raw(raw) });
                    }
                }
            });
        }
        Self { queue, have: RefCell::default() }
    }

    /// The picture, if it is already here. If not, it will come.
    pub fn get(&self, address: &str) -> Option<Seen> {
        if let Some(known) = self.have.borrow().get(address) {
            return known.clone();
        }
        self.have.borrow_mut().insert(address.to_owned(), None);
        self.queue.pending.lock().unwrap().push(address.to_owned());
        self.queue.ready.notify_one();
        None
    }

    /// # Safety
    /// `l` has to come from the message given to [`Pictures::new`], and only once.
    pub unsafe fn receive(&self, l: LPARAM, gfx: Option<&Gfx>) {
        let one = unsafe { Box::from_raw(l.0 as *mut Brought) };
        let seen = one.pixels.as_ref().zip(gfx).and_then(|(p, gfx)| Some(Seen { bitmap: gfx.bitmap(p).ok()?, tone: tone(p) }));
        self.have.borrow_mut().insert(one.address, seen);
    }

    /// They belong to the graphics device they were made for.
    pub fn forget(&self) {
        self.have.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_only_come_from_the_store() {
        assert!(is_known("https://store-images.s-microsoft.com/image/apps.1"));
        for other in ["http://store-images.s-microsoft.com/a", "https://example.com/store-images.s-microsoft.com/", "https://store-images.s-microsoft.com.example.com/a", ""] {
            assert!(!is_known(other), "{other}");
        }
    }

    #[test]
    fn a_logo_that_would_not_be_seen_is_noticed() {
        // The first pixels of each one are its drawing, and the rest is empty.
        let made = |color: [u8; 4], drawn: usize| Pixels { width: 10, height: 10, data: (0..100).flat_map(|i| if i < drawn { color } else { [0; 4] }).collect() };
        assert_eq!(tone(&made([255, 255, 255, 255], 30)), Tone::Light);
        assert_eq!(tone(&made([10, 10, 10, 255], 30)), Tone::Dark);
        assert_eq!(tone(&made([200, 80, 20, 255], 30)), Tone::Own);
        // White, but it fills its place.
        assert_eq!(tone(&made([255, 255, 255, 255], 100)), Tone::Own);
        assert_eq!(tone(&made([0; 4], 0)), Tone::Own);
    }

    #[test]
    fn they_are_asked_for_in_their_size() {
        assert_eq!(sized("https://store-images.s-microsoft.com/image/a", 96, 96, false), "https://store-images.s-microsoft.com/image/a?w=96&h=96");
        assert_eq!(sized("https://store-images.s-microsoft.com/image/a", 960, 540, true), "https://store-images.s-microsoft.com/image/a?w=960&q=88&format=jpg");
        assert_eq!(sized("https://images-eds-ssl.xboxlive.com/image?url=4rt9&format=source", 96, 96, false), "https://images-eds-ssl.xboxlive.com/image?url=4rt9&w=96&h=96&format=png");
    }
}
