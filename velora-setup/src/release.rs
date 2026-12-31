//! Prepares a version to be published. It runs only where Velora is made.
//!
//! A program that has not changed since another version is published again as it was then, byte by byte. So those who have
//! it do not download it again, and what others already know about that file still holds.
//!
//! To know it, each program is compiled without any version inside. What comes out only depends on the source, except for
//! the dates and the marks of the symbols: without them, its hash says whether it is the same. The first time that one is
//! published, the version is written in the room left for it.

use crate::install::is_ours;
use crate::payload;
use std::path::{Path, PathBuf};
use velora_core::pack::{self, LIST, List, Program};
use velora_core::releases::SETUP;

/// What `component.rs` writes where the version goes.
const ROOM: &str = "0.0.0-unreleased";
/// These come from others, and do not change with Velora.
const OF_OTHERS: [&str; 2] = ["velora-ffmpeg.exe", "velora-pdfium.dll"];
/// Who downloads everything. It is published apart, and is always the same file.
const LAUNCHER: &str = "velora-launcher.exe";

/// Looks into a program the way Windows does.
struct Image<'a>(&'a [u8]);

impl Image<'_> {
    fn short(&self, at: usize) -> Option<usize> {
        self.0.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
    }

    fn long(&self, at: usize) -> Option<usize> {
        self.0.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }

    fn header(&self) -> Option<usize> {
        self.long(0x3C).filter(|at| self.0.get(*at..at + 4) == Some(b"PE\0\0"))
    }

    /// From where something goes in memory to where it is in the file.
    fn place(&self, address: usize) -> Option<usize> {
        let header = self.header()?;
        let sections = header + 24 + self.short(header + 20)?;
        (0..self.short(header + 6)?).map(|i| sections + i * 40).find_map(|s| {
            let (from, size, raw) = (self.long(s + 12)?, self.long(s + 8)?.max(self.long(s + 16)?), self.long(s + 20)?);
            (address >= from && address < from + size).then(|| address - from + raw)
        })
    }

    /// Where one of the tables of Windows is in memory, and its size.
    fn table(&self, number: usize) -> Option<(usize, usize)> {
        let at = self.header()? + 24 + 112 + number * 8;
        Some((self.long(at)?, self.long(at + 4)?)).filter(|(address, _)| *address != 0)
    }
}

/// The libraries that a program asks Windows for when it starts, or later.
fn needs(program: &[u8]) -> Vec<String> {
    let image = Image(program);
    let read = || -> Option<Vec<String>> {
        image.header()?;
        let mut names = Vec::new();
        // The table of what is needed from the start, and that of what is needed later.
        for (table, each, name) in [(1, 20, 12), (13, 32, 4)] {
            let Some(mut at) = image.table(table).and_then(|(address, _)| image.place(address)) else { continue };
            while let Some(name) = image.long(at + name).filter(|n| *n != 0) {
                let start = image.place(name)?;
                let end = program[start..].iter().position(|b| *b == 0)?;
                names.push(String::from_utf8_lossy(&program[start..start + end]).to_lowercase());
                at += each;
            }
        }
        Some(names)
    };
    read().unwrap_or_default()
}

/// Whether every Windows has a library. That of some compilers is often there too, brought by other programs.
fn comes_with_windows(name: &str) -> bool {
    let of_a_compiler = ["vcruntime", "msvcp", "concrt", "ucrtbased", "libgcc", "libstdc", "libwinpthread"].iter().any(|n| name.starts_with(n));
    let system = std::env::var_os("SystemRoot").map(|r| Path::new(&r).join("System32").join(name));
    name.starts_with("api-ms-win-") || !of_a_compiler && system.is_some_and(|p| p.exists())
}

/// A hash that two programs made from the same source share.
fn likeness(program: &[u8]) -> String {
    let mut plain = program.to_vec();
    let image = Image(program);
    let mut clear = |at: usize, size: usize| {
        if let Some(room) = plain.get_mut(at..at + size) {
            room.fill(0);
        }
    };
    if let Some(header) = image.header() {
        // When it was made, and its sum.
        clear(header + 8, 4);
        clear(header + 24 + 64, 4);
        // What joins it to its symbols.
        if let Some((address, size)) = image.table(6)
            && let Some(at) = image.place(address)
        {
            for entry in (at..at + size).step_by(28) {
                if let (Some(length), Some(raw)) = (image.long(entry + 16), image.long(entry + 24)) {
                    clear(raw, length);
                }
                clear(entry, 28);
            }
        }
    }
    pack::hash(&plain)
}

/// Writes the version in a program that has room for it. Returns whether it had.
fn stamp(program: &mut [u8], version: &str) -> Result<bool, String> {
    let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let (room, mut text) = (wide(ROOM), wide(version));
    if text.len() > room.len() {
        return Err(format!("{version} does not fit"));
    }
    text.resize(room.len(), 0);
    let mut found = false;
    let mut from = 0;
    while let Some(at) = program[from..].windows(room.len()).position(|w| w == room).map(|p| p + from) {
        program[at..at + room.len()].copy_from_slice(&text);
        (found, from) = (true, at + room.len());
    }
    if found {
        // The same in numbers: a mark, the version of these, and then those of the file and of what it belongs to.
        const MARK: [u8; 8] = [0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0];
        let parts: Vec<u16> = version.split('.').map(str::parse).collect::<Result<_, _>>().map_err(|_| format!("{version} is not a version"))?;
        let number = |i: usize| parts.get(i).copied().unwrap_or(0).to_le_bytes();
        let numbers = [number(1), number(0), number(3), number(2)].concat();
        let at = program.windows(8).position(|w| w == MARK).ok_or("it has no version in numbers")?;
        program[at + 8..at + 16].copy_from_slice(&numbers);
        program[at + 16..at + 24].copy_from_slice(&numbers);
    }
    Ok(found)
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn put(path: &Path, data: &[u8]) -> Result<(), String> {
    let made = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, data));
    made.map_err(|e| format!("{}: {e}", path.display()))
}

fn symbols_of(name: &str) -> String {
    name.replace('-', "_").replace(".exe", ".pdb")
}

/// The programs in the folder where they were made, in order.
fn made(folder: &Path) -> Result<Vec<Program>, String> {
    let mut programs = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if is_ours(&name) {
            programs.push(Program { data: read(&entry.path())?, name });
        }
    }
    programs.sort_by(|a, b| a.name.cmp(&b.name));
    for program in programs.iter().filter(|p| !p.name.ends_with(".txt")) {
        // One that needs something else would only start on the computer where it was made.
        let strange: Vec<String> = needs(&program.data).into_iter().filter(|n| !comes_with_windows(n)).collect();
        if !strange.is_empty() {
            return Err(format!("{} needs {}, which does not come with Windows", program.name, strange.join(", ")));
        }
    }
    programs.retain(|p| p.name != LAUNCHER);
    for needed in [crate::install::DESKTOP, "velora-dock.exe", SETUP] {
        if !programs.iter().any(|p| p.name == needed) {
            return Err(format!("{needed} is missing in {}", folder.display()));
        }
    }
    Ok(programs)
}

/// Where what was published of a program is kept.
fn kept(store: &Path, program: &Program) -> PathBuf {
    store.join(&program.name).join(&likeness(&program.data)[..16])
}

/// Fills `out` with the programs in `folder`: those of before when they are the same, and the new ones with their version.
pub fn gather(folder: &Path, store: &Path, out: &Path, version: &str) -> Result<(), String> {
    let mut new = 0;
    for mut program in made(folder)? {
        let kept = kept(store, &program);
        let before = kept.join(&program.name);
        if before.exists() {
            program.data = read(&before)?;
        } else {
            new += 1;
            println!("new: {}", program.name);
            let ours = !OF_OTHERS.contains(&&program.name[..]) && !program.name.ends_with(".txt");
            if ours && !stamp(&mut program.data, version).map_err(|e| format!("{}: {e}", program.name))? {
                return Err(format!("{} has no room for its version", program.name));
            }
            put(&before, &program.data)?;
            let symbols = symbols_of(&program.name);
            if let Ok(data) = std::fs::read(folder.join(&symbols)) {
                put(&kept.join(symbols), &data)?;
            }
        }
        put(&out.join(&program.name), &program.data)?;
    }
    println!("{new} new");
    Ok(())
}

/// Makes what is published from what [`gather`] left in `programs`: the list, the pack and an installer with everything.
pub fn publish(folder: &Path, store: &Path, programs: &Path, out: &Path, version: &str) -> Result<(), String> {
    let mut all = Vec::new();
    for mut program in made(folder)? {
        // Something may have been added to it since, and that is what is kept.
        let kept = kept(store, &program);
        program.data = read(&programs.join(&program.name))?;
        put(&kept.join(&program.name), &program.data)?;
        // With these the reports of failures of this version are read.
        let symbols = store.with_file_name("symbols").join(version);
        if let Ok(data) = std::fs::read(kept.join(symbols_of(&program.name))) {
            put(&symbols.join(symbols_of(&program.name)), &data)?;
            put(&symbols.join(&program.name), &program.data)?;
        }
        all.push(program);
    }
    let names: Vec<String> = all.iter().map(|p| p.name.clone()).collect();
    let (theirs, ours): (Vec<String>, Vec<String>) = names.iter().cloned().partition(|n| OF_OTHERS.contains(&&n[..]));
    // Together, for who needs most of them, and one by one.
    let groups: Vec<Vec<String>> = [ours.clone()].into_iter().chain(ours.into_iter().chain(theirs).map(|n| vec![n])).collect();
    let pack = format!("Velora-{version}.pack");
    let (list, whole) = pack::write(version, &pack, &all, &groups)?;
    put(&out.join(&pack), &whole)?;
    put(&out.join(LIST), &list.to_json())?;

    let (list, whole) = pack::write(version, "", &all, &[names])?;
    let installer = out.join(format!("Velora-{version}-setup.exe"));
    // As it was made, because what goes inside would break whatever was added to the other.
    let mut plain = read(&folder.join(SETUP))?;
    stamp(&mut plain, version)?;
    let bare = out.join("velora-setup.tmp");
    put(&bare, &plain)?;
    let done = payload::attach(&bare, &list, &whole, &installer);
    let _ = std::fs::remove_file(bare);
    done
}

/// Writes the version in the only program of the last version.
pub fn last(setup: &Path, out: &Path, version: &str) -> Result<(), String> {
    let mut program = read(setup)?;
    stamp(&mut program, version)?;
    put(&out.join(SETUP), &program)
}

/// What is published of the last version: only the program that leads to the next one.
pub fn lead(out: &Path, version: &str) -> Result<(), String> {
    let program = Program { name: SETUP.into(), data: read(&out.join(SETUP))? };
    let pack = format!("Velora-{version}.pack");
    let (list, whole) = pack::write(version, &pack, std::slice::from_ref(&program), &[vec![SETUP.into()]])?;
    put(&out.join(&pack), &whole)?;
    put(&out.join(LIST), &list.to_json())?;
    // For those who download it by hand, and for the first versions, which only know this one.
    put(&out.join(format!("Velora-{version}-setup.exe")), &program.data)
}

/// Writes the list for programs that are used from where they were made.
pub fn mark(folder: &Path, version: &str) -> Result<(), String> {
    put(&folder.join(LIST), &List { format: pack::FORMAT, version: version.to_owned(), ..Default::default() }.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own() -> Vec<u8> {
        std::fs::read(std::env::current_exe().unwrap()).unwrap()
    }

    #[test]
    fn what_comes_from_others_only_needs_windows() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for file in ["velora-capture/ffmpeg/velora-ffmpeg.exe", "velora-preview/pdfium/velora-pdfium.dll"] {
            let needed = needs(&std::fs::read(root.join(file)).unwrap());
            assert!(needed.contains(&"kernel32.dll".to_owned()), "{file}: {needed:?}");
            let strange: Vec<_> = needed.iter().filter(|n| !comes_with_windows(n)).collect();
            assert!(strange.is_empty(), "{file} needs {strange:?}");
        }
        assert!(!comes_with_windows("libgcc_s_seh-1.dll") && !comes_with_windows("vcruntime140.dll"));
        assert!(needs(b"not a program").is_empty());
    }

    #[test]
    fn the_date_does_not_make_a_program_different_and_the_code_does() {
        let program = own();
        let header = Image(&program).header().unwrap();
        let mut later = program.clone();
        later[header + 8] ^= 0xFF;
        let (address, _) = Image(&program).table(6).unwrap();
        let debug = Image(&program).place(address).unwrap();
        later[debug + 4] ^= 0xFF;
        let raw = Image(&program).long(debug + 24).unwrap();
        later[raw + 5] ^= 0xFF;
        assert_eq!(likeness(&program), likeness(&later));
        let code = Image(&program).place(0x1000).unwrap();
        later[code + 100] ^= 0xFF;
        assert_ne!(likeness(&program), likeness(&later));
        assert_eq!(likeness(b"a licence"), pack::hash(b"a licence"));
    }

    #[test]
    fn a_version_is_written_where_there_is_room() {
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let mut program = [&b"before"[..], &[0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0], &[9; 16], &wide(ROOM), b"--", &wide(ROOM)].concat();
        let size = program.len();
        assert_eq!(stamp(&mut program, "1.20.3"), Ok(true));
        assert_eq!(program.len(), size);
        assert_eq!(program[14..30], [20, 0, 1, 0, 0, 0, 3, 0, 20, 0, 1, 0, 0, 0, 3, 0]);
        let text = [wide("1.20.3"), vec![0; 20]].concat();
        assert_eq!(program[30..62], text[..]);
        assert_eq!(program[64..], text[..]);
        assert_eq!(stamp(&mut program, "1.20.4"), Ok(false));
        assert!(stamp(&mut wide(ROOM), "1000.1000.1000.1000").is_err());
    }
}
