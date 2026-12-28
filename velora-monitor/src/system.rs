//! What Windows itself counts: processor time, processes and memory. One call brings every process, without
//! opening any.

#![allow(non_upper_case_globals)] // Some constants of Windows, used as patterns.

use std::collections::HashMap;
use std::ffi::c_void;
use velora_core::reg;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::*;

windows_core::link!("ntdll.dll" "system" fn NtQuerySystemInformation(class: u32, data: *mut c_void, length: u32, needed: *mut u32) -> i32);

const PROCESSES: u32 = 5;
const PROCESSOR_TIMES: u32 = 8;
const TOO_SMALL: i32 = 0xC000_0004_u32 as i32;

/// As Windows lays them out, up to where it is of interest.
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessRecord {
    next: u32,
    threads: u32,
    private_working_set: i64,
    hard_faults: u32,
    most_threads: u32,
    cycles: u64,
    created: i64,
    user_time: i64,
    kernel_time: i64,
    name_length: u16,
    name_room: u16,
    name: *const u16,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    pools: [usize; 4],
    page_file: usize,
    peak_page_file: usize,
    private_pages: usize,
    operations: [i64; 3],
    read: i64,
    written: i64,
    other: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorTimes {
    idle: i64,
    /// Includes the idle time.
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    interrupts: u32,
}

/// A process as it was seen in one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub session: u32,
    /// Together with the pid, tells it from a later one with the same number.
    pub created: i64,
    pub name: String,
    pub threads: u32,
    pub handles: u32,
    /// Bytes only it uses.
    pub memory: u64,
    /// Processor time so far, in tenths of a microsecond.
    pub time: i64,
    /// Bytes read and written so far.
    pub transferred: u64,
}

pub fn processes() -> Vec<Process> {
    // In pieces of eight bytes, which is how the records are aligned.
    let mut buffer: Vec<u64> = vec![0; 1 << 16];
    loop {
        let mut needed = 0;
        let size = (buffer.len() * 8) as u32;
        let status = unsafe { NtQuerySystemInformation(PROCESSES, buffer.as_mut_ptr().cast(), size, &mut needed) };
        if status == TOO_SMALL {
            buffer.resize(needed as usize / 8 + (1 << 13), 0);
            continue;
        }
        if status < 0 {
            return Vec::new();
        }
        break;
    }
    let mut all = Vec::with_capacity(400);
    let mut at = buffer.as_ptr() as *const u8;
    loop {
        let record = unsafe { *(at as *const ProcessRecord) };
        let name = if record.name.is_null() {
            // The time nobody uses has no name.
            String::new()
        } else {
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(record.name, record.name_length as usize / 2) })
        };
        all.push(Process {
            pid: record.pid as u32,
            parent: record.parent as u32,
            session: record.session,
            created: record.created,
            name,
            threads: record.threads,
            handles: record.handles,
            memory: record.private_working_set.max(0) as u64,
            time: record.user_time + record.kernel_time,
            transferred: (record.read + record.written).max(0) as u64,
        });
        if record.next == 0 {
            return all;
        }
        at = unsafe { at.add(record.next as usize) };
    }
}

/// Time each logical processor has worked, and all of it.
#[derive(Clone, Debug, Default)]
pub struct Times(Vec<(i64, i64)>);

impl Times {
    pub fn now() -> Self {
        let mut all = vec![ProcessorTimes::default(); 256];
        let mut got = 0;
        let size = size_of_val(&all[..]) as u32;
        let status = unsafe { NtQuerySystemInformation(PROCESSOR_TIMES, all.as_mut_ptr().cast(), size, &mut got) };
        if status < 0 {
            return Self::default();
        }
        all.truncate(got as usize / size_of::<ProcessorTimes>());
        Self(all.iter().map(|t| (t.kernel + t.user - t.idle, t.kernel + t.user)).collect())
    }

    /// How busy each one was since an earlier moment, from 0 to 1.
    pub fn since(&self, before: &Self) -> Vec<f32> {
        let part = |(now, then): (&(i64, i64), &(i64, i64))| {
            let total = now.1 - then.1;
            if total <= 0 { 0.0 } else { ((now.0 - then.0) as f32 / total as f32).clamp(0.0, 1.0) }
        };
        self.0.iter().zip(&before.0).map(part).collect()
    }
}

/// What does not change.
#[derive(Clone, Debug, Default)]
pub struct Processor {
    pub name: String,
    pub cores: u32,
    pub threads: u32,
    /// Megahertz.
    pub base: u32,
    /// Bytes of the shared levels.
    pub cache: [u64; 4],
}

impl Processor {
    pub fn read() -> Self {
        const KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
        let name = reg::string(HKEY_LOCAL_MACHINE, KEY, "ProcessorNameString").unwrap_or_default();
        // Marks and redundant words only take room.
        let words = name.split_whitespace().filter(|w| !w.ends_with("-Core") && *w != "Processor" && *w != "CPU" && *w != "@");
        let name = words.collect::<Vec<_>>().join(" ").replace("(R)", "").replace("(TM)", "");
        let mut processor = Self { name, base: reg::dword(HKEY_LOCAL_MACHINE, KEY, "~MHz").unwrap_or(0), ..Default::default() };
        let mut length = 0;
        let _ = unsafe { GetLogicalProcessorInformation(None, &mut length) };
        let mut all = vec![SYSTEM_LOGICAL_PROCESSOR_INFORMATION::default(); length as usize / size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>()];
        if unsafe { GetLogicalProcessorInformation(Some(all.as_mut_ptr()), &mut length) }.is_ok() {
            for one in &all {
                match one.Relationship {
                    RelationProcessorCore => {
                        processor.cores += 1;
                        processor.threads += one.ProcessorMask.count_ones();
                    }
                    RelationCache => {
                        let cache = unsafe { one.Anonymous.Cache };
                        processor.cache[(cache.Level as usize).min(3)] += cache.Size as u64;
                    }
                    _ => {}
                }
            }
        }
        processor
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub used: u64,
    /// Read before and kept in case it is needed again.
    pub cached: u64,
    pub committed: u64,
    pub limit: u64,
    pub paged: u64,
    pub fixed: u64,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
}

impl Memory {
    pub fn now() -> Self {
        let mut p = PERFORMANCE_INFORMATION::default();
        let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
        if unsafe { GetPerformanceInfo(&mut p, size) }.is_err() {
            return Self::default();
        }
        let bytes = |pages: usize| (pages * p.PageSize) as u64;
        Self {
            total: bytes(p.PhysicalTotal),
            used: bytes(p.PhysicalTotal - p.PhysicalAvailable),
            cached: bytes(p.SystemCache),
            committed: bytes(p.CommitTotal),
            limit: bytes(p.CommitLimit),
            paged: bytes(p.KernelPaged),
            fixed: bytes(p.KernelNonpaged),
            processes: p.ProcessCount,
            threads: p.ThreadCount,
            handles: p.HandleCount,
        }
    }
}

/// A module of memory, as the firmware describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    pub slot: String,
    pub maker: String,
    pub part: String,
    pub size: u64,
    /// Megahertz it runs at now.
    pub speed: u32,
}

/// The modules there are, and how many slots.
pub fn modules() -> (Vec<Module>, usize) {
    const SMBIOS: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    let size = unsafe { GetSystemFirmwareTable(SMBIOS, 0, None) };
    let mut data = vec![0u8; size as usize];
    let got = unsafe { GetSystemFirmwareTable(SMBIOS, 0, Some(&mut data)) } as usize;
    if got <= 8 || got > data.len() { (Vec::new(), 0) } else { read_modules(&data[8..got]) }
}

fn read_modules(mut table: &[u8]) -> (Vec<Module>, usize) {
    const MODULE: u8 = 17;
    let (mut found, mut slots) = (Vec::new(), 0);
    while table.len() >= 4 {
        let (kind, length) = (table[0], table[1] as usize);
        if length < 4 || length > table.len() {
            break;
        }
        // The texts come after the fixed part, and end with an empty one.
        let rest = &table[length..];
        let end = rest.windows(2).position(|w| w == [0, 0]).map_or(rest.len(), |i| i + 2);
        let texts: Vec<String> = rest[..end].split(|b| *b == 0).map(|t| String::from_utf8_lossy(t).trim().to_owned()).collect();
        let one = &table[..length];
        if kind == MODULE {
            slots += 1;
            let word = |at: usize| one.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
            let text = |at: usize| one.get(at).and_then(|n| texts.get((*n as usize).checked_sub(1)?)).cloned().unwrap_or_default();
            let size = match word(0x0C) {
                0 | 0xFFFF => 0,
                // Too big for the first field.
                0x7FFF => one.get(0x1C..0x20).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64) << 20,
                n if n & 0x8000 != 0 => ((n & 0x7FFF) as u64) << 10,
                n => (n as u64) << 20,
            };
            if size > 0 {
                let speed = if word(0x20) > 0 { word(0x20) } else { word(0x15) };
                found.push(Module { slot: text(0x10), maker: text(0x17), part: text(0x1A), size, speed: speed as u32 });
            }
        }
        table = &rest[end..];
    }
    (found, slots)
}

/// Services by the process that runs them.
pub fn services() -> HashMap<u32, Vec<String>> {
    use windows::Win32::System::Services::*;
    use windows::core::PCWSTR;
    let mut found: HashMap<u32, Vec<String>> = HashMap::new();
    unsafe {
        let Ok(manager) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE) else { return found };
        let mut buffer = vec![0u64; 1 << 15];
        let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 8);
        let (mut needed, mut count) = (0, 0);
        let mut from = 0;
        let listed = EnumServicesStatusExW(
            manager,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_ACTIVE,
            Some(bytes),
            &mut needed,
            &mut count,
            Some(&mut from),
            PCWSTR::null(),
        );
        if listed.is_ok() {
            let all = std::slice::from_raw_parts(buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize);
            for one in all {
                let name = one.lpDisplayName.to_string().unwrap_or_default();
                found.entry(one.ServiceStatusProcess.dwProcessId).or_default().push(name);
            }
        }
        let _ = CloseServiceHandle(manager);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_very_process_is_seen_working() {
        assert_eq!(size_of::<ProcessRecord>(), 256);
        let me = std::process::id();
        let find = || processes().into_iter().find(|p| p.pid == me).unwrap();
        let (before, times) = (find(), Times::now());
        let start = std::time::Instant::now();
        let mut x = 1u64;
        while start.elapsed().as_millis() < 300 {
            x = x.wrapping_mul(31).wrapping_add(7);
        }
        let after = find();
        assert!(x != 0 && after.time > before.time && after.created == before.created);
        assert!(after.memory > 100_000 && after.threads >= 1 && !after.name.is_empty());
        let busy = Times::now().since(&times);
        assert!(!busy.is_empty() && busy.iter().all(|b| (0.0..=1.0).contains(b)) && busy.iter().any(|b| *b > 0.0));
    }

    #[test]
    fn memory_and_processor_make_sense() {
        let m = Memory::now();
        assert!(m.used < m.total && m.committed < m.limit && m.processes > 10);
        let p = Processor::read();
        assert!(p.cores >= 1 && p.threads >= p.cores && p.base > 500 && !p.name.is_empty(), "{p:?}");
    }

    #[test]
    fn modules_are_read_from_the_table() {
        let mut one = [0u8; 0x28];
        (one[0], one[1]) = (17, 0x28);
        one[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes());
        one[0x15..0x17].copy_from_slice(&3200u16.to_le_bytes());
        one[0x20..0x22].copy_from_slice(&2133u16.to_le_bytes());
        (one[0x10], one[0x17], one[0x1A]) = (1, 2, 3);
        let mut empty = [0u8; 0x28];
        (empty[0], empty[1]) = (17, 0x28);
        let table = [&one[..], b"DIMM_A1\0Kingston\0KF3200 \0\0", &empty[..], b"\0\0", &[127, 4, 0, 0, 0, 0]].concat();
        let (found, slots) = read_modules(&table);
        assert_eq!(slots, 2);
        assert_eq!(found, [Module { slot: "DIMM_A1".into(), maker: "Kingston".into(), part: "KF3200".into(), size: 16 << 30, speed: 2133 }]);
    }
}
