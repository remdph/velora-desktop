//! Velora inside the installer, as a resource: the list, and the pack with every program.
//!
//! A signature goes at the end of the file, so nothing else may be there.

use std::path::Path;
use velora_core::pack::{List, Program};
use windows::Win32::System::LibraryLoader::*;
use windows::core::{HSTRING, PCWSTR, w};

const NAME: PCWSTR = w!("PROGRAMS");
const RT_RCDATA: PCWSTR = PCWSTR(10 as *const u16);

fn parse(raw: &[u8]) -> Option<(List, Vec<Program>)> {
    let (size, rest) = raw.split_at_checked(4)?;
    let (list, pack) = rest.split_at_checked(u32::from_le_bytes(size.try_into().ok()?) as usize)?;
    let list = List::read(list)?;
    let mut programs = Vec::new();
    for part in list.parts_for(&list.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>()).ok()? {
        programs.extend(list.open(part, pack.get(part.at as usize..(part.at + part.size) as usize)?).ok()?);
    }
    Some((list, programs))
}

/// What this installer carries. `None` when it is damaged, or was never given anything.
pub fn read() -> Option<(List, Vec<Program>)> {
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

/// Makes `output`, a copy of `setup` with everything inside.
pub fn attach(setup: &Path, list: &List, pack: &[u8], output: &Path) -> Result<(), String> {
    let json = list.to_json();
    let raw = [&(json.len() as u32).to_le_bytes()[..], &json, pack].concat();
    std::fs::copy(setup, output).map_err(|e| format!("{}: {e}", output.display()))?;
    unsafe {
        let text = |e: windows::core::Error| e.message();
        let update = BeginUpdateResourceW(&HSTRING::from(output), false).map_err(text)?;
        let added = UpdateResourceW(update, RT_RCDATA, NAME, 0, Some(raw.as_ptr().cast()), raw.len() as u32);
        EndUpdateResourceW(update, added.is_err()).map_err(text)?;
        added.map_err(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::pack;

    #[test]
    fn a_damaged_installer_is_noticed() {
        let programs = vec![Program { name: "velora-a.exe".into(), data: (0..90_000u32).map(|i| (i.wrapping_mul(i) >> 7) as u8).collect() }];
        let (list, whole) = pack::write("1.0.0", "", &programs, &[vec!["velora-a.exe".into()]]).unwrap();
        let json = list.to_json();
        let raw = [&(json.len() as u32).to_le_bytes()[..], &json, &whole].concat();
        assert_eq!(parse(&raw), Some((list, programs)));
        for wrong in [&raw[..raw.len() - 20], &raw[..json.len()], &raw[..2], &raw[1..]] {
            assert_eq!(parse(wrong), None);
        }
    }
}
