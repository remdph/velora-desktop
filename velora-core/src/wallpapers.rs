//! The pictures for the desktop: those that come with Velora, that of Windows, and those the user adds.

use crate::log;
use std::path::{Path, PathBuf};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};

pub struct Included {
    pub id: &'static str,
    /// In English and in Spanish.
    pub name: (&'static str, &'static str),
    image: &'static [u8],
}

/// The first one is the one of a new installation.
pub static INCLUDED: [Included; 4] = [
    Included { id: "velora:caribbean-wave", name: ("Caribbean Wave", "Caribbean Wave"), image: include_bytes!("../assets/caribbean-wave.jpg") },
    Included { id: "velora:reef", name: ("Reef", "Arrecife"), image: include_bytes!("../assets/reef.jpg") },
    Included { id: "velora:sunset", name: ("Sunset", "Atardecer"), image: include_bytes!("../assets/sunset.jpg") },
    Included { id: "velora:northern-tide", name: ("Northern Tide", "Marea Boreal"), image: include_bytes!("../assets/northern-tide.jpg") },
];

/// The one of Windows, whichever it is and however it is placed.
pub const WINDOWS: &str = "windows";

/// Where to read a picture from.
#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Memory(&'static [u8]),
    File(String),
}

/// The picture for a choice of the configuration. `None` leaves the plain colour of Windows.
pub fn find(choice: &str) -> Option<Picture> {
    if choice == WINDOWS {
        return of_windows().map(Picture::File);
    }
    if let Some(included) = INCLUDED.iter().find(|i| i.id == choice) {
        return Some(Picture::Memory(included.image));
    }
    if Path::new(choice).is_file() {
        return Some(Picture::File(choice.to_owned()));
    }
    // The file is gone, or a later version had a picture this one does not.
    Some(Picture::Memory(INCLUDED[0].image))
}

pub fn of_windows() -> Option<String> {
    let mut buf = [0u16; 1024];
    let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr().cast()), none) }.ok()?;
    let path = crate::win::from_wide(&buf);
    if path.is_empty() {
        return None; // Solid colour background.
    }
    if Path::new(&path).exists() {
        return Some(path);
    }
    // Windows keeps its own copy, which outlives the original file.
    let copy = format!(r"{}\Microsoft\Windows\Themes\TranscodedWallpaper", std::env::var("APPDATA").ok()?);
    Path::new(&copy).exists().then_some(copy)
}

/// Where the pictures the user adds are copied, so that moving or deleting the original does no harm.
pub fn folder() -> PathBuf {
    log::data_dir().join("wallpapers")
}

/// What can be read as a picture, for the list of files to choose from.
pub const TYPES: &str = "*.jpg;*.jpeg;*.png;*.bmp;*.webp;*.tif;*.tiff;*.heic;*.avif;*.jxl;*.gif";

/// The pictures the user added, by name.
pub fn added() -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder()).into_iter().flatten().flatten();
    let mut found: Vec<PathBuf> = entries.map(|e| e.path()).filter(|p| p.is_file()).collect();
    found.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    found
}

/// Copies a picture to Velora's folder, and returns the copy.
pub fn add(original: &Path) -> std::io::Result<PathBuf> {
    let folder = folder();
    if original.parent() == Some(folder.as_path()) {
        return Ok(original.to_owned());
    }
    std::fs::create_dir_all(&folder)?;
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, extension) = (part(original.file_stem()), part(original.extension()));
    let copy = (1..)
        .map(|n| folder.join(if n == 1 { format!("{stem}.{extension}") } else { format!("{stem} ({n}).{extension}") }))
        .find(|p| !p.exists())
        .expect("some name is free");
    std::fs::copy(original, &copy)?;
    Ok(copy)
}

/// Puts a picture on the desktop. One that was already there before is not copied again.
pub fn choose(original: &Path) -> std::io::Result<()> {
    let name = original.file_name().unwrap_or_default();
    let same = |copy: &PathBuf| std::fs::read(copy).ok().is_some_and(|old| std::fs::read(original).is_ok_and(|new| old == new));
    let copy = Some(folder().join(name)).filter(same).map_or_else(|| add(original), Ok)?;
    crate::config::set("desktop.wallpaper", copy.to_string_lossy().into_owned().into());
    Ok(())
}

/// Deletes a copy made by [`add`]. Any other file is left alone.
pub fn remove(copy: &Path) -> bool {
    copy.parent() == Some(folder().as_path()) && std::fs::remove_file(copy).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_is_gone_gives_way_to_the_included_one() {
        assert_eq!(find(r"C:\nowhere\photo.jpg"), Some(Picture::Memory(INCLUDED[0].image)));
        assert_eq!(find("velora:caribbean-wave"), Some(Picture::Memory(INCLUDED[0].image)));
    }

    #[test]
    fn only_copies_can_be_removed() {
        let mine = std::env::temp_dir().join(format!("velora-photo-{}.jpg", std::process::id()));
        std::fs::write(&mine, b"x").unwrap();
        assert!(!remove(&mine) && mine.exists());
        let (first, second) = (add(&mine).unwrap(), add(&mine).unwrap());
        assert!(first != second && added().contains(&first) && added().contains(&second));
        assert_eq!(add(&first).unwrap(), first);
        assert!(remove(&first) && remove(&second) && !first.exists());
        std::fs::remove_file(mine).unwrap();
    }
}
