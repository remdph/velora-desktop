//! Texts that are drawn again and again as they are. Finding out the shape and the place of each letter takes longer than
//! drawing it, so what was found is kept for the next frame.

use crate::gfx::{Font, TextLayout};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use windows::core::{Interface, Result};

/// How many there may be before the ones of long ago go. More than what fits in a window.
const MANY: usize = 512;

struct Kept<T> {
    text: Box<str>,
    /// Keeping it also keeps another one from taking its address.
    font: Font,
    size: (u32, u32),
    made: T,
}

/// Those used lately, and those that have not been used since there were too many.
pub struct Texts<T = TextLayout> {
    fresh: RefCell<HashMap<u64, Kept<T>>>,
    stale: RefCell<HashMap<u64, Kept<T>>>,
}

impl<T> Default for Texts<T> {
    fn default() -> Self {
        Self { fresh: RefCell::default(), stale: RefCell::default() }
    }
}

impl<T: Clone> Texts<T> {
    /// The one that was made for the same, or a new one.
    pub fn get(&self, text: &str, font: &Font, (w, h): (f32, f32), make: impl FnOnce() -> Result<T>) -> Result<T> {
        let size = (w.to_bits(), h.to_bits());
        let mut hasher = DefaultHasher::new();
        (text, font.as_raw() as usize, size).hash(&mut hasher);
        let key = hasher.finish();
        let is_it = |k: &&Kept<T>| *k.text == *text && k.font == *font && k.size == size;
        if let Some(kept) = self.fresh.borrow().get(&key).filter(is_it) {
            return Ok(kept.made.clone());
        }
        let back = self.stale.borrow_mut().remove(&key).filter(|k| is_it(&k));
        let kept = match back {
            Some(kept) => kept,
            None => Kept { text: text.into(), font: font.clone(), size, made: make()? },
        };
        let made = kept.made.clone();
        let mut fresh = self.fresh.borrow_mut();
        if fresh.len() >= MANY {
            self.stale.replace(std::mem::take(&mut *fresh));
        }
        fresh.insert(key, kept);
        Ok(made)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.fresh.borrow().len() + self.stale.borrow().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::Win32::Graphics::DirectWrite::*;
    use windows::core::w;

    fn font(size: f32) -> Font {
        unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            write.CreateTextFormat(w!("Segoe UI"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("")).unwrap()
        }
    }

    #[test]
    fn the_same_text_is_made_once() {
        let (texts, made) = (Texts::<usize>::default(), Cell::new(0));
        let (small, large) = (font(12.0), font(20.0));
        let get = |text: &str, font: &Font, w: f32| texts.get(text, font, (w, 20.0), || { made.set(made.get() + 1); Ok(made.get()) }).unwrap();
        assert_eq!((get("one", &small, 90.0), get("one", &small, 90.0), get("two", &small, 90.0)), (1, 1, 2));
        // Another font or another width is another one.
        assert_eq!((get("one", &large, 90.0), get("one", &small, 91.0), get("one", &small, 90.0)), (3, 4, 1));
    }

    #[test]
    fn those_in_use_stay_and_the_others_go() {
        let (texts, made, font) = (Texts::<usize>::default(), Cell::new(0), font(12.0));
        let get = |text: &str| texts.get(text, &font, (90.0, 20.0), || { made.set(made.get() + 1); Ok(made.get()) }).unwrap();
        // A list of 400 that moves, with a new name in each frame.
        for frame in 0..2000 {
            for i in 0..400 {
                get(&format!("file {i}"));
            }
            get(&format!("new {frame}"));
        }
        assert_eq!(made.get(), 2400);
        assert!(texts.len() <= 2 * MANY);
    }
}
