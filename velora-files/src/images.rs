//! Icons and thumbnails in use, loaded on demand and dropped when there are too many.

use std::collections::{HashMap, HashSet};
use velora_core::gfx::{Bitmap, Gfx};
use velora_core::shell::Pidl;
use velora_core::shell::images::{ImageLoader, LoadedImage};

/// Roughly what a few screens of large thumbnails take.
const MAX_BYTES: usize = 160 << 20;

struct Image {
    bitmap: Bitmap,
    bytes: usize,
    used: u64,
}

pub struct Images {
    loader: ImageLoader,
    ready: HashMap<(String, u32), Image>,
    requested: HashSet<(String, u32)>,
    clock: u64,
    bytes: usize,
}

impl Images {
    pub fn new(loader: ImageLoader) -> Self {
        Self { loader, ready: HashMap::new(), requested: HashSet::new(), clock: 0, bytes: 0 }
    }

    /// The image, or `None` while it loads.
    pub fn get(&mut self, pidl: &Pidl, key: &str, size: u32, icon_only: bool) -> Option<Bitmap> {
        let full = (key.to_owned(), size);
        self.clock += 1;
        if let Some(image) = self.ready.get_mut(&full) {
            image.used = self.clock;
            return Some(image.bitmap.clone());
        }
        if self.requested.insert(full) {
            self.loader.request(pidl.clone(), key.to_owned(), size, icon_only);
        }
        None
    }

    pub fn receive(&mut self, gfx: &Gfx, image: LoadedImage) {
        let Ok(bitmap) = gfx.bitmap(&image.pixels) else { return };
        let bytes = image.pixels.data.len();
        self.bytes += bytes;
        self.ready.insert((image.key, image.size), Image { bitmap, bytes, used: self.clock });
        if self.bytes > MAX_BYTES {
            let mut ages: Vec<u64> = self.ready.values().map(|i| i.used).collect();
            ages.sort_unstable();
            let middle = ages[ages.len() / 2];
            let requested = &mut self.requested;
            self.ready.retain(|key, image| {
                let keep = image.used > middle;
                if !keep {
                    requested.remove(key);
                }
                keep
            });
            self.bytes = self.ready.values().map(|i| i.bytes).sum();
        }
    }

    /// Drops requests for things no longer on screen.
    pub fn cancel_pending(&mut self) {
        let cancelled: HashSet<String> = self.loader.cancel().into_iter().collect();
        self.requested.retain(|(key, _)| !cancelled.contains(key));
    }

    /// Forgets everything, because the files changed or the GPU device was lost.
    pub fn clear(&mut self) {
        self.cancel_pending();
        self.ready.clear();
        self.requested.clear();
        self.bytes = 0;
    }

    /// Reloads thumbnails after files changed, keeping shared icons.
    pub fn forget_files(&mut self) {
        let shared = |key: &str| key.starts_with('.') || key == "/";
        self.requested.retain(|(key, _)| shared(key));
        self.ready.retain(|(key, _), _| shared(key));
        self.bytes = self.ready.values().map(|i| i.bytes).sum();
    }
}
