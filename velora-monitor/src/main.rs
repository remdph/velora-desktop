//! Velora Monitor: what the processor, graphics, memory and disks are doing, and who is using them.

#![windows_subsystem = "windows"]

mod counters;
mod disks;
mod graphics;
mod history;
mod pages;
mod processes;
mod sample;
mod sensors;
mod system;
mod window;
mod words;

fn main() {
    velora_core::log::init("monitor");
    velora_core::shortcuts::serve("monitor");
    if velora_keyboard::layer::is_helper() {
        return;
    }
    // `[summary|cpu|gpu|memory|disk]`
    let wanted = std::env::args().nth(1);
    velora_keyboard::layer::serve_administrator();
    window::run(wanted.and_then(|name| pages::Page::ALL.into_iter().find(|p| p.name() == name)));
    velora_core::win::end();
}
