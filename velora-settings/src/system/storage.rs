//! The disks, how full they are and what can go.

use super::{Answer, Button, Change, Control, Done, Group, Panel, Row, Shown, careful, part, text};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use velora_core::i18n::tr;
use velora_core::process;
use velora_core::reg::{self, HKCU};
use velora_core::win::from_wide;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHQUERYRBINFO, SHQueryRecycleBinW};
use windows::core::{HSTRING, PCWSTR};

pub const PANEL: Panel = Panel {
    name: "storage",
    title: ("Storage", "Almacenamiento"),
    glyph: '\u{EDA2}',
    words: "disk drive space free clean temporary recycle bin disco unidad espacio libre limpiar temporales papelera",
    read,
    change,
};

/// Kinds of drive, as `GetDriveTypeW` counts them.
const REMOVABLE: u32 = 2;
const FIXED: u32 = 3;
const REMOTE: u32 = 4;
const DISC: u32 = 5;

const SENSE: &str = r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy";

/// What the temporary files take, once somebody has counted them.
static TEMPORARY: Mutex<Option<u64>> = Mutex::new(None);

struct Drive {
    letter: char,
    label: String,
    system: String,
    kind: u32,
    free: u64,
    total: u64,
}

fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z').filter(|l| mask & 1 << (l - b'A') != 0).filter_map(|letter| {
        let root = HSTRING::from(format!("{}:\\", letter as char));
        let (mut free, mut total) = (0, 0);
        let (mut label, mut system) = ([0u16; 128], [0u16; 64]);
        unsafe {
            let kind = GetDriveTypeW(&root);
            // Empty, or not answering.
            GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None).ok()?;
            let _ = GetVolumeInformationW(&root, Some(&mut label), None, None, None, Some(&mut system));
            Some(Drive { letter: letter as char, label: from_wide(&label), system: from_wide(&system), kind, free, total })
        }
    }).collect()
}

/// Folders where programs leave what they will not need again.
fn temporary() -> Vec<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    [Some(std::env::temp_dir()), local.as_ref().map(|l| l.join("CrashDumps")), local.map(|l| l.join(r"Microsoft\Windows\INetCache"))].into_iter().flatten().collect()
}

/// Something of today may still be in use.
const RECENT: Duration = Duration::from_secs(24 * 3600);

fn is_old(at: &std::fs::Metadata) -> bool {
    at.modified().is_ok_and(|m| SystemTime::now().duration_since(m).is_ok_and(|d| d > RECENT))
}

/// Goes through a folder without following links. Returns how much there is, or how much went.
fn go_through(folder: &Path, delete: bool) -> u64 {
    let mut total = 0;
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let (path, Ok(about)) = (entry.path(), entry.metadata()) else { continue };
        if about.is_symlink() {
            continue;
        }
        if about.is_dir() {
            total += go_through(&path, delete);
            if delete && is_old(&about) {
                // Only when nothing is left in it.
                let _ = std::fs::remove_dir(&path);
            }
        } else if is_old(&about) && (!delete || std::fs::remove_file(&path).is_ok()) {
            total += about.len();
        }
    }
    total
}

fn count() {
    std::thread::spawn(|| {
        let total = temporary().iter().map(|f| go_through(f, false)).sum();
        *TEMPORARY.lock().unwrap() = Some(total);
    });
}

fn bin() -> (u64, u64) {
    let mut about = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    let _ = unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut about) };
    (about.i64NumItems.max(0) as u64, about.i64Size.max(0) as u64)
}

fn read() -> Shown {
    let mut rows = Vec::new();
    for d in drives() {
        let kind = match d.kind {
            REMOVABLE => tr("Removable", "Extraíble"),
            REMOTE => tr("Network", "Red"),
            DISC => tr("Disc", "Disco óptico"),
            FIXED if d.label.is_empty() => tr("Local disk", "Disco local"),
            _ => "",
        };
        let name = if d.label.is_empty() { kind.to_owned() } else { d.label.clone() };
        let used = 1.0 - d.free as f32 / d.total.max(1) as f32;
        let detail = format!("{} {} {} · {}", text::size(d.free as f64), tr("free of", "libres de"), text::size(d.total as f64), d.system);
        let mut both = vec![Button { label: tr("Open", "Abrir").into(), primary: false, question: None }];
        if d.kind == FIXED {
            both.extend([tr("Check it", "Revisar"), tr("Optimize", "Optimizar")].map(|l| Button { label: l.into(), primary: false, question: None }));
        }
        let row = Row::new(format!("drive:{}", d.letter), format!("{name} ({}:)", d.letter), Control::Buttons(both)).detail(detail).glyph('\u{EDA2}');
        // A disc is always full.
        rows.push(if d.kind == DISC { row } else { row.bar(used) });
    }
    let counted = *TEMPORARY.lock().unwrap();
    if counted.is_none() {
        count();
    }
    let (items, size) = bin();
    let mut clean = Vec::new();
    let what = tr("Temporary files of more than a day", "Archivos temporales de más de un día");
    clean.push(match counted {
        None => Row::new("temporary", what, Control::Progress(None)),
        Some(0) => Row::new("temporary", what, Control::Value(tr("Nothing", "Nada").into())),
        Some(total) => {
            let question = format!("{} {}?", tr("Delete", "¿Borrar"), text::size(total as f64));
            Row::new("temporary", what, careful(tr("Delete", "Borrar"), question)).detail(text::size(total as f64))
        }
    });
    clean.push(if items == 0 {
        Row::new("bin", tr("Recycle Bin", "Papelera"), Control::Value(tr("Empty", "Vacía").into()))
    } else {
        let about = format!("{} · {}", text::count(items as usize, tr("item", "elemento"), tr("items", "elementos")), text::size(size as f64));
        let question = format!("{} {about}. {}", tr("There are", "Hay"), tr("Delete them for good?", "¿Borrarlos para siempre?"));
        Row::new("bin", tr("Recycle Bin", "Papelera"), careful(tr("Empty it", "Vaciar"), question)).detail(about)
    });
    clean.push(Row::new("system", tr("Files of Windows itself", "Archivos del propio Windows"), super::buttons([tr("Clean…", "Limpiar…")]))
        .detail(tr("Old updates, previous versions and logs. Windows asks what to delete.", "Actualizaciones viejas, versiones anteriores y registros. Windows pregunta qué borrar.")));
    clean.push(Row::new("sense", tr("Clean on its own when space runs low", "Limpiar solo cuando falte espacio"), Control::Switch(reg::dword(HKCU, SENSE, "01") == Some(1))));
    Shown {
        groups: vec![Group::new(tr("Disks", "Discos"), rows), Group::new(tr("What can go", "Lo que sobra"), clean)],
        again: counted.is_none().then_some(500),
    }
}

/// Looks for errors in a disk, in a window of its own that stays to be read.
fn check(letter: char) {
    let line = format!("-NoProfile -Command \"Start-Process cmd.exe -Verb RunAs -ArgumentList '/d /k chkdsk {letter}: /scan'\"");
    let _ = super::output("powershell.exe", &line.split(' ').collect::<Vec<_>>());
}

fn change(key: &str, change: Change) -> Answer {
    if let (Some(letter), Change::Press(i)) = (part(key, "drive"), &change) {
        let letter = letter.chars().next().filter(char::is_ascii_uppercase).unwrap_or('C');
        match i {
            0 => drop(process::open_folder(&format!("{letter}:\\"))),
            // It only looks; Windows says at the end whether something has to be repaired.
            1 => check(letter),
            _ => drop(process::open(None, "dfrgui.exe", "")),
        }
        return Ok(Done::Well);
    }
    match (key, change) {
        ("temporary", Change::Press(_)) => {
            for folder in temporary() {
                go_through(&folder, true);
            }
            *TEMPORARY.lock().unwrap() = None;
        }
        ("bin", Change::Press(_)) => {
            let quiet = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
            unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), quiet) }.map_err(|e| e.message())?;
        }
        ("system", _) => {
            process::open(None, "cleanmgr.exe", "");
        }
        ("sense", Change::Switch(on)) => reg::set_dword(HKCU, SENSE, "01", on as u32)?,
        _ => {}
    }
    Ok(Done::Well)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_old_goes() {
        let folder = std::env::temp_dir().join(format!("velora-storage-{}", std::process::id()));
        let inside = folder.join("old");
        std::fs::create_dir_all(&inside).unwrap();
        for name in ["old/a.tmp", "new.tmp"] {
            std::fs::write(folder.join(name), [0u8; 100]).unwrap();
        }
        let before = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
        std::fs::File::options().write(true).open(inside.join("a.tmp")).unwrap().set_modified(before).unwrap();
        assert_eq!(go_through(&folder, false), 100);
        assert_eq!(go_through(&folder, true), 100);
        assert!(folder.join("new.tmp").exists() && !inside.join("a.tmp").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
