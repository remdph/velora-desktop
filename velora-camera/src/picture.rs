//! What is done with what the camera sees: a part of it, a file, and the frames of a video.

use crate::device::Eye;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use velora_core::config::CameraOptions;
use velora_core::gfx::{self, Pixels};
use velora_core::i18n::tr;
use velora_core::places;
use velora_core::record::{Frames, Layout};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{FOLDERID_CameraRoll, FOLDERID_Pictures};

/// The most it gets closer.
pub const CLOSEST: f32 = 5.0;

/// The part in the middle that is seen from closer, as (left, top, width, height). Its sides are even.
pub fn part((w, h): (u32, u32), zoom: f32) -> (u32, u32, u32, u32) {
    let side = |v: u32| ((v as f32 / zoom.clamp(1.0, CLOSEST)).round() as u32 & !1).clamp(2.min(v), v);
    let (pw, ph) = (side(w), side(h));
    ((w - pw) / 2, (h - ph) / 2, pw, ph)
}

/// A part of a picture, as it is.
pub fn cut(from: &Pixels, (x, y, w, h): (u32, u32, u32, u32)) -> Pixels {
    let row = from.width as usize * 4;
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for line in from.data.chunks_exact(row).skip(y as usize).take(h as usize) {
        data.extend_from_slice(&line[x as usize * 4..(x + w) as usize * 4]);
    }
    Pixels { width: w, height: h, data }
}

/// A part of a picture in another size. Each point is mixed from the four around it.
pub fn stretch(from: &Pixels, (x, y, w, h): (u32, u32, u32, u32), size: (u32, u32), out: &mut Vec<u8>) {
    let row = size.0 as usize * 4;
    out.resize(row * size.1 as usize, 255);
    let wide = from.width as usize * 4;
    if (w, h) == size {
        for (line, to) in from.data.chunks_exact(wide).skip(y as usize).zip(out.chunks_exact_mut(row)) {
            to.copy_from_slice(&line[x as usize * 4..][..row]);
        }
        return;
    }
    // Where each point comes from: the first of the two, and how much there is of the second, out of 256.
    let place = |i: u32, from: u32, length: u32, to: u32| {
        let at = ((i as f32 + 0.5) * length as f32 / to as f32 - 0.5).clamp(0.0, length as f32 - 1.0);
        let first = (at as u32).min(length.saturating_sub(2));
        ((from + first) as usize, ((at - first as f32) * 256.0) as u32)
    };
    let columns: Vec<(usize, u32)> = (0..size.0).map(|i| place(i, x, w, size.0)).collect();
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 6);
    let rows = (size.1 as usize).div_ceil(workers);
    std::thread::scope(|scope| {
        for (n, piece) in out.chunks_mut(row * rows).enumerate() {
            let columns = &columns;
            scope.spawn(move || {
                for (i, to) in piece.chunks_exact_mut(row).enumerate() {
                    let (line, below) = place((n * rows + i) as u32, y, h, size.1);
                    let (a, b) = (&from.data[line * wide..][..wide], &from.data[(line + 1).min(from.height as usize - 1) * wide..][..wide]);
                    for (to, &(column, right)) in to.as_chunks_mut::<4>().0.iter_mut().zip(columns) {
                        let (l, r) = (column * 4, (column * 4 + 4).min(wide - 4));
                        for c in 0..3 {
                            let mix = |line: &[u8]| line[l + c] as u32 * (256 - right) + line[r + c] as u32 * right;
                            to[c] = ((mix(a) * (256 - below) + mix(b) * below) >> 16) as u8;
                        }
                    }
                }
            });
        }
    });
}

/// How close it looks, which can change while it films.
#[derive(Clone)]
pub struct Zoom(Arc<AtomicU32>);

impl Zoom {
    pub fn new() -> Self {
        Self(Arc::new(AtomicU32::new(1f32.to_bits())))
    }

    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }

    pub fn set(&self, zoom: f32) {
        self.0.store(zoom.to_bits(), Relaxed);
    }
}

/// The frames of a video.
pub struct Film {
    eye: Eye,
    zoom: Zoom,
    size: (u32, u32),
    last: (u64, f32),
}

impl Film {
    pub fn new(eye: Eye, zoom: Zoom, size: (u32, u32)) -> Self {
        Self { eye, zoom, size, last: (0, 0.0) }
    }
}

impl Frames for Film {
    fn layout(&self) -> Layout {
        Layout::Bgra
    }

    fn next(&mut self, frame: &mut Vec<u8>, _: f32) -> Result<bool, String> {
        let gone = || tr("The camera went off.", "La cámara se apagó.").to_owned();
        let start = Instant::now();
        loop {
            let (number, picture) = self.eye.look();
            let now = (number, self.zoom.get());
            if let Some(picture) = picture {
                if now == self.last {
                    return if self.eye.is_open() { Ok(false) } else { Err(gone()) };
                }
                self.last = now;
                stretch(&picture, part((picture.width, picture.height), now.1), self.size, frame);
                return Ok(true);
            }
            // The first one takes a while.
            if !self.eye.is_open() || start.elapsed() > Duration::from_secs(8) {
                return Err(gone());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Where pictures and videos go.
pub fn folder(options: &CameraOptions) -> PathBuf {
    let usual = || places::known(&FOLDERID_CameraRoll).or_else(|| places::known(&FOLDERID_Pictures).map(|p| p.join(tr("Camera Roll", "Álbum de cámara"))));
    let folder = places::written(&options.folder).or_else(usual).unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// A name with the moment in it.
pub fn new_file(options: &CameraOptions, video: bool) -> PathBuf {
    let t = unsafe { GetLocalTime() };
    let kind = if video { "Video" } else { "Photo" };
    let name = format!("{kind}_{:04}{:02}{:02}_{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    places::free(&folder(options), &name, if video { "mp4" } else { "jpg" })
}

/// Writes a photo. It is as others see it, and not as in a mirror.
pub fn save(picture: &Pixels, file: &Path) -> Result<(), String> {
    let wic = gfx::wic_factory().map_err(|e| e.message())?;
    let data = gfx::jpg(&wic, picture, 0.95).map_err(|e| e.message())?;
    std::fs::write(file, data).map_err(|e| e.to_string())
}

/// The last picture or video of the folder.
pub fn last(options: &CameraOptions) -> Option<PathBuf> {
    let kinds = ["jpg", "jpeg", "png", "mp4", "mov"];
    let files = std::fs::read_dir(folder(options)).ok()?.flatten().map(|e| e.path());
    let ours = files.filter(|p| p.extension().is_some_and(|e| kinds.contains(&e.to_string_lossy().to_lowercase().as_str())));
    ours.max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each point says where it is.
    fn sample(w: u32, h: u32) -> Pixels {
        Pixels { width: w, height: h, data: (0..h).flat_map(|y| (0..w).flat_map(move |x| [x as u8, y as u8, 7, 255])).collect() }
    }

    #[test]
    fn from_closer_it_is_the_middle() {
        assert_eq!(part((1920, 1080), 1.0), (0, 0, 1920, 1080));
        assert_eq!(part((1920, 1080), 2.0), (480, 270, 960, 540));
        assert_eq!(part((1920, 1080), 99.0), part((1920, 1080), CLOSEST));
        let p = cut(&sample(8, 6), (2, 2, 4, 2));
        assert_eq!((p.width, p.height, &p.data[..4], &p.data[p.data.len() - 4..]), (4, 2, &[2, 2, 7, 255][..], &[5, 3, 7, 255][..]));
    }

    #[test]
    fn it_is_stretched_without_losing_its_place() {
        let mut out = Vec::new();
        let from = sample(200, 100);
        stretch(&from, (50, 20, 100, 60), (100, 60), &mut out);
        assert_eq!((&out[..4], out.len()), (&[50, 20, 7, 255][..], 24_000));
        stretch(&from, (50, 20, 100, 60), (200, 120), &mut out);
        assert_eq!(out.len(), 96_000);
        let at = |x: usize, y: usize| (out[(y * 200 + x) * 4] as i32, out[(y * 200 + x) * 4 + 1] as i32);
        for (x, y) in [(0, 0), (100, 60), (199, 119), (31, 97)] {
            let (a, b) = at(x, y);
            assert!((a - (50 + x as i32 / 2)).abs() <= 1 && (b - (20 + y as i32 / 2)).abs() <= 1, "{x},{y}: {a},{b}");
        }
        // Smaller than what comes, as when the camera changes halfway.
        stretch(&from, (0, 0, 200, 100), (64, 32), &mut out);
        assert_eq!(out.len(), 64 * 32 * 4);
    }

    #[test]
    fn names_say_when_and_are_not_repeated() {
        let folder = std::env::temp_dir().join(format!("velora-camera-{}", std::process::id()));
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let options = CameraOptions { folder: folder.to_string_lossy().into_owned(), ..velora_core::config::Config::default().camera };
        let photo = new_file(&options, false);
        save(&sample(32, 24), &photo).unwrap();
        assert!(photo.to_string_lossy().contains("Photo_20") && std::fs::read(&photo).unwrap().starts_with(&[0xFF, 0xD8]));
        assert!(new_file(&options, true).extension().unwrap() == "mp4");
        assert_eq!(last(&options), Some(photo));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
