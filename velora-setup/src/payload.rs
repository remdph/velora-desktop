//! The programs of Velora, carried inside the installer as a resource.
//!
//! A signature goes at the end of the file, so nothing else may be there.

use std::path::Path;
use windows::Win32::Storage::Compression::*;
use windows::Win32::System::LibraryLoader::*;
use windows::core::{HSTRING, PCWSTR, w};

const NAME: PCWSTR = w!("PROGRAMS");
const RT_RCDATA: PCWSTR = PCWSTR(10 as *const u16);
const MAGIC: &[u8; 8] = b"VELORA\0\x01";
/// How far back the compressor looks. The programs share most of their code, and this covers them all.
static BLOCK: u32 = 64 << 20;

#[derive(Debug, PartialEq)]
pub struct Program {
    pub name: String,
    pub data: Vec<u8>,
}

fn text(e: windows::core::Error) -> String {
    e.message()
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, entry) in table.iter_mut().enumerate() {
        *entry = (0..8).fold(i as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 });
    }
    !data.iter().fold(!0, |c, b| table[((c ^ *b as u32) & 0xFF) as usize] ^ (c >> 8))
}

fn compress(data: &[u8]) -> Result<Vec<u8>, String> {
    unsafe {
        let mut handle = COMPRESSOR_HANDLE::default();
        CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle).map_err(text)?;
        let done = (|| {
            SetCompressorInformation(handle, COMPRESS_INFORMATION_CLASS_BLOCK_SIZE, (&raw const BLOCK).cast(), 4)?;
            // What does not get smaller still needs room for its headers.
            let mut packed = vec![0u8; data.len() + data.len() / 8 + (64 << 10)];
            let mut size = 0;
            Compress(handle, Some(data.as_ptr().cast()), data.len(), Some(packed.as_mut_ptr().cast()), packed.len(), &mut size)?;
            packed.truncate(size);
            Ok(packed)
        })();
        let _ = CloseCompressor(handle);
        done.map_err(text)
    }
}

fn decompress(packed: &[u8], size: usize) -> Result<Vec<u8>, String> {
    unsafe {
        let mut handle = DECOMPRESSOR_HANDLE::default();
        CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle).map_err(text)?;
        let mut data = vec![0u8; size];
        let done = Decompress(handle, Some(packed.as_ptr().cast()), packed.len(), Some(data.as_mut_ptr().cast()), size, None);
        let _ = CloseDecompressor(handle);
        done.map(|()| data).map_err(text)
    }
}

/// Magic, size and checksum of what follows once unpacked: for each program, its name and its contents.
fn write(programs: &[Program]) -> Result<Vec<u8>, String> {
    let mut all = Vec::new();
    for program in programs {
        for part in [program.name.as_bytes(), &program.data] {
            all.extend((part.len() as u32).to_le_bytes());
            all.extend(part);
        }
    }
    let packed = compress(&all)?;
    Ok([&MAGIC[..], &(all.len() as u32).to_le_bytes(), &crc32(&all).to_le_bytes(), &packed].concat())
}

fn take<'a>(from: &mut &'a [u8], size: usize) -> Option<&'a [u8]> {
    let (part, rest) = from.split_at_checked(size)?;
    *from = rest;
    Some(part)
}

fn number(from: &mut &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(take(from, 4)?.try_into().ok()?))
}

fn parse(mut raw: &[u8]) -> Option<Vec<Program>> {
    if take(&mut raw, MAGIC.len())? != MAGIC {
        return None;
    }
    let (size, sum) = (number(&mut raw)?, number(&mut raw)?);
    let all = decompress(raw, size as usize).ok().filter(|all| crc32(all) == sum)?;
    let (mut left, mut programs) = (&all[..], Vec::new());
    while !left.is_empty() {
        let mut part = || {
            let size = number(&mut left)?;
            take(&mut left, size as usize)
        };
        let (name, data) = (String::from_utf8(part()?.to_vec()).ok()?, part()?.to_vec());
        programs.push(Program { name, data });
    }
    Some(programs)
}

/// The programs this installer carries. `None` when it is damaged, or was never given any.
pub fn read() -> Option<Vec<Program>> {
    let raw = unsafe {
        let found = FindResourceW(None, NAME, RT_RCDATA);
        if found.is_invalid() {
            return None;
        }
        let at = LockResource(LoadResource(None, found).ok()?);
        if at.is_null() {
            return None;
        }
        std::slice::from_raw_parts(at as *const u8, SizeofResource(None, found) as usize)
    };
    parse(raw)
}

/// Makes an installer: a copy of this program with everything in `folder` inside.
pub fn pack(folder: &Path, output: &Path) -> Result<(), String> {
    let mut programs = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if crate::install::is_ours(&name) && name != crate::install::SETUP {
            let data = std::fs::read(entry.path()).map_err(|e| format!("{name}: {e}"))?;
            programs.push(Program { name, data });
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
    for needed in [crate::install::DESKTOP, "velora-dock.exe"] {
        if !programs.iter().any(|p| p.name == needed) {
            return Err(format!("{needed} is missing in {}", folder.display()));
        }
    }
    let raw = write(&programs)?;
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    std::fs::copy(own, output).map_err(|e| format!("{}: {e}", output.display()))?;
    unsafe {
        let update = BeginUpdateResourceW(&HSTRING::from(output), false).map_err(text)?;
        let added = UpdateResourceW(update, RT_RCDATA, NAME, 0, Some(raw.as_ptr().cast()), raw.len() as u32);
        EndUpdateResourceW(update, added.is_err()).map_err(text)?;
        added.map_err(text)
    }
}

/// The libraries that a program asks Windows for when it starts, or later.
pub fn needs(program: &[u8]) -> Vec<String> {
    let short = |at: usize| program.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let long = |at: usize| program.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let read = || -> Option<Vec<String>> {
        let header = long(0x3C)?;
        let (count, optional) = (short(header + 6)?, header + 24);
        let sections = optional + short(header + 20)?;
        // From where it goes in memory to where it is in the file.
        let place = |address: usize| {
            (0..count).map(|i| sections + i * 40).find_map(|s| {
                let (from, size, raw) = (long(s + 12)?, long(s + 8)?.max(long(s + 16)?), long(s + 20)?);
                (address >= from && address < from + size).then(|| address - from + raw)
            })
        };
        let mut names = Vec::new();
        // The table of what is needed from the start, and that of what is needed later.
        for (table, each, name) in [(1, 20, 12), (13, 32, 4)] {
            let address = long(optional + 112 + table * 8)?;
            let Some(mut at) = place(address).filter(|_| address != 0) else { continue };
            while let Some(name) = long(at + name).filter(|n| *n != 0) {
                let start = place(name)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> Vec<Program> {
        let long: Vec<u8> = (0..300_000u32).map(|i| (i.wrapping_mul(i) >> 7) as u8).collect();
        vec![Program { name: "velora-a.exe".into(), data: long }, Program { name: "velora-b.exe".into(), data: Vec::new() }]
    }

    #[test]
    fn checksums_are_the_usual_ones() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn what_goes_in_comes_out() {
        assert_eq!(parse(&write(&some()).unwrap()), Some(some()));
    }

    #[test]
    fn what_two_programs_share_is_stored_once() {
        let noise: Vec<u8> = (0..3_000_000u64).map(|i| (i.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23) >> 40) as u8).collect();
        let pair = ["velora-a.exe", "velora-b.exe"].map(|name| Program { name: name.into(), data: noise.clone() });
        let (one, two) = (write(&pair[..1]).unwrap().len(), write(&pair).unwrap().len());
        assert!(two < one + one / 10, "{one} and {two}");
    }

    #[test]
    fn a_damaged_installer_is_noticed() {
        let whole = write(&some()).unwrap();
        assert_eq!(parse(&whole[..whole.len() / 2]), None);
        assert_eq!(parse(&whole[..5]), None);
        let mut changed = whole.clone();
        *changed.last_mut().unwrap() ^= 0x55;
        assert_ne!(parse(&changed), Some(Vec::new()));
        changed = whole;
        changed[12] ^= 1;
        assert_eq!(parse(&changed), None);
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
}
