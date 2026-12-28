//! What is remembered from one day to the next: where each document was left, its bookmarks, the signatures and how the
//! last thing was drawn.

use crate::geometry::Point;
use crate::marks::{BLACK, Letters, RED, Tint, YELLOW};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use velora_core::{config, log};

/// How what is drawn next will be.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub line: Option<Tint>,
    pub fill: Option<Tint>,
    pub width: f32,
    pub dashed: bool,
    pub ink: Tint,
    pub pen: Tint,
    pub letters: Letters,
}

impl Default for Style {
    fn default() -> Self {
        Self { line: Some(RED), fill: None, width: 3.0, dashed: false, ink: BLACK, pen: YELLOW, letters: Letters::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub page: usize,
    pub bookmarks: Vec<usize>,
    /// To let go of the oldest ones.
    pub last: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub style: Style,
    pub signatures: Vec<Vec<Vec<Point>>>,
    pub places: BTreeMap<String, Place>,
    /// Left, top, width and height of the window.
    pub window: Option<[i32; 4]>,
    pub maximized: bool,
    pub side_width: Option<f32>,
}

/// Documents remembered.
const PLACES: usize = 200;

fn file() -> PathBuf {
    log::data_dir().join("preview.json")
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

impl Store {
    pub fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(file()) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            log!("preview.json: {e}");
            Self::default()
        })
    }

    /// Changes something of what there is now, which another window may have written.
    pub fn change(change: impl FnOnce(&mut Self)) -> Self {
        let mut now = Self::load();
        let before = now.clone();
        change(&mut now);
        while now.places.len() > PLACES {
            let Some(oldest) = now.places.iter().min_by_key(|(_, p)| (!p.bookmarks.is_empty(), p.last)).map(|(k, _)| k.clone()) else { break };
            now.places.remove(&oldest);
        }
        if now != before {
            let written = serde_json::to_value(&now).map_err(std::io::Error::from).and_then(|v| config::write_json(&file(), &v));
            if let Err(e) = written {
                log!("preview.json: {e}");
            }
        }
        now
    }

    pub fn place(&self, path: &Path) -> Place {
        self.places.get(&key(path)).cloned().unwrap_or_default()
    }

    pub fn place_mut(&mut self, path: &Path) -> &mut Place {
        self.places.entry(key(path)).or_default()
    }
}
