//! Keyboards: Apple ones feel at home, Windows ones can work like them, and languages can be changed.
//!
//! The engine and the router come from MagicKey, the author's own remapper, and the whole crate keeps the
//! language of its comments.

mod brightness;
pub mod devices;
pub mod engine;
pub mod mac;
pub mod everywhere;
pub mod languages;
pub mod layer;
pub mod magickey;
mod output;
pub mod remote;
pub mod router;
pub mod windows_of;

pub use brightness::spawn as brightness;
pub use output::{mask, press};
