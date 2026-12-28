//! The graphics cards: use, memory, temperature and power.

use crate::counters::{Counter, Counters};
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use velora_core::win::from_wide;
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{PCSTR, s, w};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// From 0 to 1: that of the engine that works the most.
    pub busy: f32,
    /// Each engine that has done something, by its name.
    pub engines: Vec<(String, f32)>,
    pub memory: u64,
    pub shared: u64,
    pub temperature: Option<f32>,
    /// Watts, and the most it may use.
    pub power: Option<(f32, f32)>,
    /// From 0 to 1.
    pub fan: Option<f32>,
    /// Megahertz, of the processor and the memory.
    pub clocks: Option<(u32, u32)>,
}

/// What a process does with the cards.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Share {
    pub busy: f32,
    pub memory: u64,
}

pub struct Card {
    pub name: String,
    pub memory: u64,
    luid: LUID,
    /// Known when it is of NVIDIA.
    nvidia: Option<*mut c_void>,
}

// SAFETY: the handle of a card is a number for its driver, which any thread may use.
unsafe impl Send for Card {}

/// Part of the driver of NVIDIA, which says more than Windows.
struct Nvidia {
    temperature: unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32,
    power: unsafe extern "C" fn(*mut c_void, *mut u32) -> i32,
    limit: unsafe extern "C" fn(*mut c_void, *mut u32) -> i32,
    fan: unsafe extern "C" fn(*mut c_void, *mut u32) -> i32,
    clock: unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32,
    cards: Vec<(String, *mut c_void)>,
}

unsafe impl Send for Nvidia {}

impl Nvidia {
    fn load() -> Option<Self> {
        unsafe {
            let library = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            /// # Safety: the type has to be that of the function.
            unsafe fn find<T: Copy>(library: HMODULE, name: PCSTR) -> Option<T> {
                unsafe { GetProcAddress(library, name).map(|f| std::mem::transmute_copy(&f)) }
            }
            let start: unsafe extern "C" fn() -> i32 = find(library, s!("nvmlInit_v2"))?;
            let count: unsafe extern "C" fn(*mut u32) -> i32 = find(library, s!("nvmlDeviceGetCount_v2"))?;
            let card: unsafe extern "C" fn(u32, *mut *mut c_void) -> i32 = find(library, s!("nvmlDeviceGetHandleByIndex_v2"))?;
            let name: unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> i32 = find(library, s!("nvmlDeviceGetName"))?;
            if start() != 0 {
                return None;
            }
            let mut total = 0;
            count(&mut total);
            let mut cards = Vec::new();
            for i in 0..total {
                let (mut handle, mut text) = (std::ptr::null_mut(), [0 as c_char; 96]);
                if card(i, &mut handle) == 0 && name(handle, text.as_mut_ptr(), 96) == 0 {
                    cards.push((std::ffi::CStr::from_ptr(text.as_ptr()).to_string_lossy().into_owned(), handle));
                }
            }
            Some(Self {
                temperature: find(library, s!("nvmlDeviceGetTemperature"))?,
                power: find(library, s!("nvmlDeviceGetPowerUsage"))?,
                limit: find(library, s!("nvmlDeviceGetEnforcedPowerLimit"))?,
                fan: find(library, s!("nvmlDeviceGetFanSpeed"))?,
                clock: find(library, s!("nvmlDeviceGetClockInfo"))?,
                cards,
            })
        }
    }

    fn read(&self, card: *mut c_void, into: &mut Reading) {
        let ask = |f: &dyn Fn(*mut u32) -> i32| {
            let mut value = 0;
            (f(&mut value) == 0).then_some(value)
        };
        unsafe {
            const CORE: u32 = 0;
            const MEMORY: u32 = 2;
            into.temperature = ask(&|v| (self.temperature)(card, 0, v)).map(|t| t as f32).or(into.temperature);
            // Thousandths of a watt.
            let watts = |f: unsafe extern "C" fn(*mut c_void, *mut u32) -> i32| ask(&|v| f(card, v)).map(|m| m as f32 / 1000.0);
            into.power = watts(self.power).map(|now| (now, watts(self.limit).unwrap_or(0.0)));
            into.fan = ask(&|v| (self.fan)(card, v)).map(|f| f as f32 / 100.0);
            into.clocks = ask(&|v| (self.clock)(card, CORE, v)).zip(ask(&|v| (self.clock)(card, MEMORY, v)));
        }
    }
}

// The part of Windows that talks with the drivers of the cards. It is where the Task Manager reads the
// temperature, whoever made the card.
windows_core::link!("gdi32.dll" "system" fn D3DKMTOpenAdapterFromLuid(open: *mut OpenAdapter) -> i32);
windows_core::link!("gdi32.dll" "system" fn D3DKMTQueryAdapterInfo(query: *const QueryAdapter) -> i32);
windows_core::link!("gdi32.dll" "system" fn D3DKMTCloseAdapter(close: *const u32) -> i32);

#[repr(C)]
struct OpenAdapter {
    luid: LUID,
    adapter: u32,
}

#[repr(C)]
struct QueryAdapter {
    adapter: u32,
    kind: u32,
    data: *mut c_void,
    size: u32,
}

#[repr(C)]
#[derive(Default)]
struct Performance {
    card: u32,
    memory_frequency: u64,
    memory_frequency_most: u64,
    memory_frequency_over: u64,
    memory_bandwidth: u64,
    bus_bandwidth: u64,
    fan_turns: u32,
    /// Tenths of a percentage, and tenths of a degree.
    power: u32,
    temperature: u32,
    state: u8,
}

fn temperature(luid: LUID) -> Option<f32> {
    const PERFORMANCE: u32 = 62;
    unsafe {
        let mut open = OpenAdapter { luid, adapter: 0 };
        if D3DKMTOpenAdapterFromLuid(&mut open) != 0 {
            return None;
        }
        let mut data = Performance::default();
        let query = QueryAdapter { adapter: open.adapter, kind: PERFORMANCE, data: (&raw mut data).cast(), size: size_of::<Performance>() as u32 };
        let answered = D3DKMTQueryAdapterInfo(&query) == 0;
        D3DKMTCloseAdapter(&open.adapter);
        (answered && data.temperature > 0).then_some(data.temperature as f32 / 10.0)
    }
}

pub struct Graphics {
    pub cards: Vec<Card>,
    nvidia: Option<Nvidia>,
    counters: Option<(Counters, [Option<Counter>; 4])>,
}

/// The parts of the name of an instance: `pid_4_luid_0x00000000_0x0000C1A5_phys_0_eng_3_engtype_3D`.
#[derive(Debug, Default, PartialEq)]
struct Instance<'a> {
    pid: u32,
    luid: (i32, u32),
    engine: &'a str,
    kind: &'a str,
}

fn instance(name: &str) -> Option<Instance<'_>> {
    let after = |mark: &str| name.split_once(mark).map(|(_, rest)| rest);
    let part = |mark: &str| after(mark).map(|r| r.split('_').next().unwrap_or_default());
    let hex = |text: &str| u32::from_str_radix(text.trim_start_matches("0x"), 16).ok();
    let mut luid = after("luid_")?.split('_');
    Some(Instance {
        pid: part("pid_").and_then(|p| p.parse().ok()).unwrap_or(0),
        luid: (hex(luid.next()?)? as i32, hex(luid.next()?)?),
        engine: part("eng_").unwrap_or_default(),
        kind: after("engtype_").unwrap_or_default(),
    })
}

impl Graphics {
    pub fn new() -> Self {
        let nvidia = Nvidia::load();
        let mut cards: Vec<Card> = Vec::new();
        let factory: windows::core::Result<IDXGIFactory1> = unsafe { CreateDXGIFactory1() };
        if let Ok(factory) = factory {
            for i in 0.. {
                let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else { break };
                let Ok(about) = (unsafe { adapter.GetDesc1() }) else { continue };
                let luid = about.AdapterLuid;
                let known = cards.iter().any(|c| (c.luid.HighPart, c.luid.LowPart) == (luid.HighPart, luid.LowPart));
                if about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || known {
                    continue;
                }
                let name = from_wide(&about.Description);
                let handle = nvidia.as_ref().and_then(|n| n.cards.iter().find(|(known, _)| *known == name)).map(|(_, h)| *h);
                // The ones inside the processor only have a little memory of their own.
                cards.push(Card { name, memory: about.DedicatedVideoMemory as u64, luid, nvidia: handle });
            }
        }
        let counters = Counters::new().map(|c| {
            let all = [
                r"\GPU Engine(*)\Utilization Percentage",
                r"\GPU Process Memory(*)\Dedicated Usage",
                r"\GPU Adapter Memory(*)\Dedicated Usage",
                r"\GPU Adapter Memory(*)\Shared Usage",
            ]
            .map(|path| c.add(path));
            (c, all)
        });
        Self { cards, nvidia, counters }
    }

    /// What each card does, and each process with them.
    pub fn read(&mut self) -> (Vec<Reading>, HashMap<u32, Share>) {
        let mut readings: Vec<Reading> =
            self.cards.iter().map(|c| Reading { temperature: temperature(c.luid), ..Default::default() }).collect();
        for (card, reading) in self.cards.iter().zip(&mut readings) {
            if let (Some(nvidia), Some(handle)) = (&self.nvidia, card.nvidia) {
                nvidia.read(handle, reading);
            }
        }
        let mut shares: HashMap<u32, Share> = HashMap::new();
        let Some((counters, [engines, by_process, own, shared])) = &mut self.counters else { return (readings, shares) };
        if !counters.collect() {
            return (readings, shares);
        }
        let index = |luid: (i32, u32)| self.cards.iter().position(|c| (c.luid.HighPart, c.luid.LowPart) == luid);
        let all = |counter: &Option<Counter>| counter.map(|c| counters.read(c)).unwrap_or_default();

        // An engine is shared, so its use is the sum of what each process does. The card is as busy as the
        // busiest of its engines, and so is each process.
        let mut by_engine: HashMap<(usize, String, String), f64> = HashMap::new();
        let mut by_pid: HashMap<(u32, usize, String), f64> = HashMap::new();
        for (name, value) in all(engines) {
            let Some(i) = instance(&name).filter(|_| value > 0.0) else { continue };
            let Some(card) = index(i.luid) else { continue };
            *by_engine.entry((card, i.engine.to_owned(), i.kind.to_owned())).or_default() += value;
            *by_pid.entry((i.pid, card, i.engine.to_owned())).or_default() += value;
        }
        for ((card, _, kind), value) in by_engine {
            let value = (value as f32 / 100.0).min(1.0);
            let reading = &mut readings[card];
            reading.busy = reading.busy.max(value);
            match reading.engines.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, most)) => *most = most.max(value),
                None => reading.engines.push((kind, value)),
            }
        }
        for reading in &mut readings {
            reading.engines.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        for ((pid, _, _), value) in by_pid {
            let share = shares.entry(pid).or_default();
            share.busy = share.busy.max((value as f32 / 100.0).min(1.0));
        }
        for (name, value) in all(by_process) {
            if let Some(i) = instance(&name) {
                shares.entry(i.pid).or_default().memory += value as u64;
            }
        }
        for (name, value) in all(own) {
            if let Some(card) = instance(&name).and_then(|i| index(i.luid)) {
                readings[card].memory += value as u64;
            }
        }
        for (name, value) in all(shared) {
            if let Some(card) = instance(&name).and_then(|i| index(i.luid)) {
                readings[card].shared += value as u64;
            }
        }
        (readings, shares)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances_say_who_and_where() {
        let i = instance("pid_1234_luid_0x00000000_0x0000C1A5_phys_0_eng_3_engtype_VideoDecode").unwrap();
        assert_eq!(i, Instance { pid: 1234, luid: (0, 0xC1A5), engine: "3", kind: "VideoDecode" });
        assert_eq!(instance("luid_0x00000000_0x0000C1A5_phys_0").unwrap().luid, (0, 0xC1A5));
        assert_eq!(instance("_total"), None);
    }

    #[test]
    fn the_cards_of_this_computer_answer() {
        let mut graphics = Graphics::new();
        graphics.read();
        std::thread::sleep(std::time::Duration::from_millis(400));
        let start = std::time::Instant::now();
        let (readings, shares) = graphics.read();
        println!("GPU en {:?}: {} procesos", start.elapsed(), shares.len());
        for (card, reading) in graphics.cards.iter().zip(&readings) {
            println!("GPU {} {} MB win={:?} {reading:?}", card.name, card.memory >> 20, temperature(card.luid));
            assert!((0.0..=1.0).contains(&reading.busy));
            assert!(reading.temperature.is_none_or(|t| (1.0..130.0).contains(&t)));
        }
    }
}
