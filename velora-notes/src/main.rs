//! Velora Notes: notes with styles, lists, tables, pictures, folders and tags.

#![windows_subsystem = "windows"]

mod document;
mod library;
mod notes;
mod paper;
mod safe;

/// `[--new | <a text to bring in>]`
fn main() {
    velora_core::log::init("notes");
    velora_core::shortcuts::serve("notes");
    notes::run();
    velora_core::win::end();
}
