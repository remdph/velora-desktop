//! Velora Preview: looks at PDFs and pictures, writes on them, and shows any file with the space bar.

#![windows_subsystem = "windows"]

mod bars;
mod cards;
mod engine;
mod erase;
mod files;
mod geometry;
mod look;
mod marks;
mod orders;
mod output;
mod pdf;
mod pdfium;
mod picture;
mod read;
mod sheet;
mod skin;
mod stage;
mod store;
mod text;
mod tone;
mod view;
mod window;

use std::path::PathBuf;

fn main() {
    velora_core::log::init("preview");
    velora_core::shortcuts::serve("preview");
    if velora_keyboard::layer::is_helper() {
        return;
    }
    let mut arguments = std::env::args_os().skip(1).peekable();
    let only_look = arguments.next_if(|a| a == velora_core::preview::LOOK).is_some();
    let owner = if only_look { arguments.next().and_then(|a| a.to_string_lossy().parse().ok()) } else { None };
    let files: Vec<PathBuf> = arguments.map(PathBuf::from).map(|p| std::path::absolute(&p).unwrap_or(p)).collect();
    velora_keyboard::layer::serve_administrator();
    if only_look { look::run(owner.unwrap_or(0), files) } else { window::run(files) }
    velora_core::win::end();
}
