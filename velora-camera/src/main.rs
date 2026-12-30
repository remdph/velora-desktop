//! Velora Camera: photos, videos and codes with the cameras of the computer.

#![windows_subsystem = "windows"]

mod camera;
mod codes;
mod device;
mod picture;

fn main() {
    velora_core::log::init("camera");
    velora_core::shortcuts::serve("camera");
    camera::run();
    velora_core::win::end();
}
