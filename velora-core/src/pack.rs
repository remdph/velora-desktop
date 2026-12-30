//! What a version of Velora is made of: a list with every file and its hash, and one file with all of them compressed.
//!
//! The list says where each part begins, so that whoever has some of the files already only brings the others. Files that
//! share most of their code also go together in one part, which is much smaller than the sum of theirs.

use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::path::Path;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::Storage::Compression::*;

/// The name of the list, in a release, next to the programs once installed, and among what is about to be.
pub const LIST: &str = "velora.json";
/// What this program understands. Another number is for something it could only get wrong.
pub const FORMAT: u32 = 1;
/// How far back the compressor looks. The programs share most of their code, and this covers them all.
static BLOCK: u32 = 64 << 20;
/// More than Velora will ever be, so that a wrong number does not take all the memory.
const MOST: u64 = 1 << 30;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub format: u32,
    pub version: String,
    /// The name of the file with the parts, in the same release.
    #[serde(default)]
    pub pack: String,
    #[serde(default)]
    pub files: Vec<File>,
    #[serde(default)]
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub size: u64,
    /// In hexadecimal.
    pub sha256: String,
}

/// A piece of the pack: some files, one after another, compressed together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub at: u64,
    pub size: u64,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    pub data: Vec<u8>,
}

fn text(e: windows::core::Error) -> String {
    e.message()
}

/// SHA-256, in hexadecimal.
pub fn hash(data: &[u8]) -> String {
    let mut out = [0u8; 32];
    let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    out.iter().map(|b| format!("{b:02x}")).collect()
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

/// Whether a name is only that, and not a way to some other folder.
fn is_plain(name: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    !name.is_empty() && name.len() < 100 && !name.starts_with('.') && !name.ends_with('.') && name.chars().all(known)
}

impl List {
    /// `None` when it is not a list that this program understands from the beginning to the end.
    pub fn read(data: &[u8]) -> Option<Self> {
        let list: Self = serde_json::from_slice(data).ok()?;
        let mut names: Vec<_> = list.files.iter().map(|f| f.name.to_lowercase()).collect();
        names.sort();
        let twice = names.windows(2).any(|w| w[0] == w[1]);
        let sizes = list.files.iter().try_fold(0u64, |sum, f| sum.checked_add(f.size)).is_some_and(|s| s <= MOST);
        let files = list.files.iter().all(|f| is_plain(&f.name) && f.sha256.len() == 64);
        let parts = list.parts.iter().all(|p| p.at.checked_add(p.size).is_some_and(|end| end <= MOST) && p.files.iter().all(|n| list.file(n).is_some()));
        let pack = list.pack.is_empty() || is_plain(&list.pack);
        (list.format == FORMAT && !twice && sizes && files && parts && pack).then_some(list)
    }

    /// The one in a folder.
    pub fn of(folder: &Path) -> Option<Self> {
        Self::read(&std::fs::read(folder.join(LIST)).ok()?)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    pub fn file(&self, name: &str) -> Option<&File> {
        self.files.iter().find(|f| f.name == name)
    }

    /// The names of the files that are not in `folder`, or are different there.
    pub fn missing(&self, folder: &Path) -> Vec<String> {
        self.files.iter().filter(|f| !f.is_in(folder)).map(|f| f.name.clone()).collect()
    }

    /// The parts that have all of `wanted` and are the least to download.
    pub fn parts_for(&self, wanted: &[String]) -> Result<Vec<&Part>, String> {
        let alone = |name: &String| self.parts.iter().filter(|p| p.files.contains(name)).min_by_key(|p| (p.files.len(), p.size));
        let mut chosen: Vec<&Part> = Vec::new();
        for name in wanted {
            let part = alone(name).ok_or_else(|| format!("{name} is in no part"))?;
            if !chosen.contains(&part) {
                chosen.push(part);
            }
        }
        // One with many, when it is less than those it takes the place of.
        for many in self.parts.iter().filter(|p| p.files.len() > 1) {
            let covered = |p: &&Part| p.files.iter().filter(|f| wanted.contains(f)).all(|f| many.files.contains(f));
            if chosen.iter().filter(|p| covered(p)).map(|p| p.size).sum::<u64>() > many.size {
                chosen.retain(|p| !covered(p));
                chosen.push(many);
            }
        }
        chosen.sort_by_key(|p| p.at);
        Ok(chosen)
    }

    /// The files in a part, once checked.
    pub fn open(&self, part: &Part, packed: &[u8]) -> Result<Vec<Program>, String> {
        let files: Vec<&File> = part.files.iter().filter_map(|n| self.file(n)).collect();
        let data = decompress(packed, files.iter().map(|f| f.size as usize).sum())?;
        let mut left = &data[..];
        let mut programs = Vec::new();
        for file in files {
            let (own, rest) = left.split_at_checked(file.size as usize).ok_or("too short")?;
            left = rest;
            if hash(own) != file.sha256 {
                return Err(format!("{} is not what the list says", file.name));
            }
            programs.push(Program { name: file.name.clone(), data: own.to_vec() });
        }
        Ok(programs)
    }
}

impl File {
    pub fn is_in(&self, folder: &Path) -> bool {
        let path = folder.join(&self.name);
        // The size is enough to know that most are different.
        std::fs::metadata(&path).is_ok_and(|m| m.len() == self.size) && std::fs::read(path).is_ok_and(|data| hash(&data) == self.sha256)
    }
}

/// Makes the list and the pack of some files. Each of `groups` is a part.
pub fn write(version: &str, pack: &str, programs: &[Program], groups: &[Vec<String>]) -> Result<(List, Vec<u8>), String> {
    let files = programs.iter().map(|p| File { name: p.name.clone(), size: p.data.len() as u64, sha256: hash(&p.data) }).collect();
    let mut list = List { format: FORMAT, version: version.to_owned(), pack: pack.to_owned(), files, parts: Vec::new() };
    let mut whole = Vec::new();
    // Each on its own thread, because the compressor takes its time.
    let packed: Vec<Result<Vec<u8>, String>> = std::thread::scope(|s| {
        let work: Vec<_> = groups.iter().map(|names| s.spawn(move || {
            let find = |n: &String| programs.iter().find(|p| p.name == *n).map(|p| &p.data[..]).ok_or_else(|| format!("{n} is missing"));
            compress(&names.iter().map(find).collect::<Result<Vec<_>, _>>()?.concat())
        })).collect();
        work.into_iter().map(|w| w.join().unwrap_or_else(|_| Err("the compressor failed".into()))).collect()
    });
    for (names, packed) in groups.iter().zip(packed) {
        let packed = packed?;
        list.parts.push(Part { at: whole.len() as u64, size: packed.len() as u64, files: names.clone() });
        whole.extend(packed);
    }
    Ok((list, whole))
}

/// The stretches of the pack where some parts are. Those that touch are brought at once.
pub fn stretches(parts: &[&Part]) -> Vec<Range<u64>> {
    let mut all: Vec<Range<u64>> = Vec::new();
    for part in parts {
        let own = part.at..part.at + part.size;
        match all.last_mut() {
            Some(last) if last.end == own.start => last.end = own.end,
            _ => all.push(own),
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: u64, size: usize) -> Vec<u8> {
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 56) as u8
        };
        (0..size).map(|_| next()).collect()
    }

    /// Two that share most of what they have, and one that does not.
    fn some() -> (List, Vec<u8>, Vec<Program>) {
        let shared = noise(1, 300_000);
        let programs = vec![
            Program { name: "velora-a.exe".into(), data: [&shared[..], b"a"].concat() },
            Program { name: "velora-b.exe".into(), data: [&shared[..], b"b"].concat() },
            Program { name: "velora-c.dll".into(), data: noise(9, 50_000) },
            Program { name: "velora-c-license.txt".into(), data: b"Do what you want.".to_vec() },
        ];
        let names = |all: &[usize]| all.iter().map(|i| programs[*i].name.clone()).collect::<Vec<_>>();
        let (list, pack) = write("1.2.3", "Velora-1.2.3.pack", &programs, &[names(&[0, 1]), names(&[0]), names(&[1]), names(&[2]), names(&[3])]).unwrap();
        (list, pack, programs)
    }

    fn bring(list: &List, pack: &[u8], wanted: &[&str]) -> (Vec<Program>, u64) {
        let wanted: Vec<String> = wanted.iter().map(|w| w.to_string()).collect();
        let parts = list.parts_for(&wanted).unwrap();
        let size = parts.iter().map(|p| p.size).sum();
        (parts.iter().flat_map(|p| list.open(p, &pack[p.at as usize..(p.at + p.size) as usize]).unwrap()).collect(), size)
    }

    #[test]
    fn what_goes_in_comes_out() {
        let (list, pack, programs) = some();
        assert_eq!(List::read(&list.to_json()), Some(list.clone()));
        for program in &programs {
            assert_eq!(bring(&list, &pack, &[&program.name]).0, std::slice::from_ref(program));
        }
        let (mut all, _) = bring(&list, &pack, &programs.iter().map(|p| &p.name[..]).collect::<Vec<_>>());
        all.sort_by_key(|p| programs.iter().position(|q| q.name == p.name));
        assert_eq!(all, programs);
    }

    #[test]
    fn those_that_share_code_come_together_only_when_it_is_less() {
        let (list, pack, _) = some();
        let one = bring(&list, &pack, &["velora-a.exe"]).1;
        let two = bring(&list, &pack, &["velora-a.exe", "velora-b.exe"]).1;
        assert!(one < two && two < one + one / 5, "{one} and {two}");
        assert!(bring(&list, &pack, &[]).1 == 0);
        assert!(list.parts_for(&["velora-z.exe".into()]).is_err());
    }

    #[test]
    fn parts_that_touch_are_one_stretch() {
        let (list, ..) = some();
        let all: Vec<&Part> = list.parts.iter().collect();
        assert_eq!(stretches(&all).len(), 1);
        assert_eq!(stretches(&[all[0], all[2]]).len(), 2);
        assert!(stretches(&[]).is_empty());
    }

    #[test]
    fn a_damaged_pack_is_noticed() {
        let (list, mut pack, _) = some();
        let part = &list.parts[3];
        let place = part.at as usize..(part.at + part.size) as usize;
        assert!(list.open(part, &pack[place.start..place.end - 9]).is_err());
        pack[place.start + place.len() / 2] ^= 0x55;
        assert!(list.open(part, &pack[place]).is_err());
    }

    #[test]
    fn a_strange_list_is_refused() {
        let (list, ..) = some();
        let bad = |change: &dyn Fn(&mut List)| {
            let mut other = list.clone();
            change(&mut other);
            assert_eq!(List::read(&other.to_json()), None);
        };
        bad(&|l| l.format = 2);
        bad(&|l| l.pack = "../Velora.pack".into());
        bad(&|l| l.files[0].size = u64::MAX);
        bad(&|l| l.files[0].sha256.clear());
        bad(&|l| l.files[1].name = "Velora-A.exe".into());
        bad(&|l| l.parts[0].at = u64::MAX);
        bad(&|l| l.parts[0].files.push("velora-z.exe".into()));
        for name in ["..", "a/b.exe", r"a\b.exe", "c:a.exe", "", ".hidden", "a.exe.", "a b.exe"] {
            bad(&|l| l.files[3].name = name.into());
        }
        assert_eq!(List::read(b"not a list"), None);
        // What it does not know yet is left alone.
        assert!(List::read(br#"{"format":1,"version":"9.0.0","more":[1]}"#).is_some());
    }

    #[test]
    fn a_hash_is_the_usual_one() {
        assert_eq!(hash(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
