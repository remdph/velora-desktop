//! The temperature of the processor.
//!
//! Windows does not give it to programs: it takes a driver. What can be read without one is what the board
//! declares, when it does, and what two well-known programs share while they are open.

use crate::counters::{Counter, Counters};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Memory::{FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery};
use windows::core::{PCWSTR, w};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Board,
    CoreTemp,
    HwInfo,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Board => "ACPI",
            Self::CoreTemp => "Core Temp",
            Self::HwInfo => "HWiNFO",
        }
    }
}

/// Reads what another program shares in memory.
fn shared<T>(name: PCWSTR, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    unsafe {
        let mapping = OpenFileMappingW(FILE_MAP_READ.0, false, name).ok()?;
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        let mut found = None;
        if !view.Value.is_null() {
            let mut about = MEMORY_BASIC_INFORMATION::default();
            if VirtualQuery(Some(view.Value), &mut about, size_of::<MEMORY_BASIC_INFORMATION>()) > 0 {
                found = read(std::slice::from_raw_parts(view.Value.cast(), about.RegionSize));
            }
            let _ = UnmapViewOfFile(view);
        }
        let _ = CloseHandle(mapping);
        found
    }
}

fn number(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// The hottest core, in what Core Temp shares.
fn core_temp(data: &[u8]) -> Option<f32> {
    const MOST: usize = 1024;
    const CORES: usize = 1536;
    const DEGREES: usize = 1544;
    const FAHRENHEIT: usize = 2684;
    const FROM_THE_TOP: usize = 2685;
    let cores = number(data, CORES)?.min(256) as usize;
    let flag = |at: usize| data.get(at).is_some_and(|b| *b != 0);
    let most = number(data, MOST)? as f32;
    let hottest = (0..cores)
        .filter_map(|i| number(data, DEGREES + 4 * i).map(f32::from_bits))
        .map(|t| if flag(FROM_THE_TOP) { most - t } else { t })
        .fold(f32::MIN, f32::max);
    let celsius = if flag(FAHRENHEIT) { (hottest - 32.0) / 1.8 } else { hottest };
    sensible(celsius)
}

/// The reading of the processor among those of HWiNFO.
fn hwinfo(data: &[u8]) -> Option<f32> {
    if data.get(..4)? != b"HWiS" && data.get(..4)? != b"SiWH" {
        return None;
    }
    const TEMPERATURE: u32 = 1;
    // The time in between is eight bytes long, without padding.
    let (from, size, count) = (number(data, 32)? as usize, number(data, 36)? as usize, number(data, 40)? as usize);
    let mut best: Option<(usize, f32)> = None;
    for i in 0..count.min(5000) {
        let one = data.get(from + i * size..from + (i + 1) * size)?;
        if number(one, 0)? != TEMPERATURE {
            continue;
        }
        let end = one[12..140].iter().position(|b| *b == 0).unwrap_or(128);
        let label = String::from_utf8_lossy(&one[12..12 + end]).to_lowercase();
        // From the best to the worst.
        const NAMES: [&str; 6] = ["cpu (tctl/tdie)", "cpu package", "cpu die", "cpu (tctl)", "core max", "cpu"];
        let Some(rank) = NAMES.iter().position(|n| label.starts_with(n)) else { continue };
        let value = f64::from_le_bytes(one.get(284..292)?.try_into().ok()?) as f32;
        if best.is_none_or(|(b, _)| rank < b) && sensible(value).is_some() {
            best = Some((rank, value));
        }
    }
    best.map(|(_, v)| v)
}

fn sensible(celsius: f32) -> Option<f32> {
    (1.0..130.0).contains(&celsius).then_some(celsius)
}

pub struct Processor {
    board: Option<(Counters, Counter)>,
}

impl Processor {
    pub fn new() -> Self {
        let board = Counters::new().and_then(|c| {
            let counter = c.add(r"\Thermal Zone Information(*)\High Precision Temperature")?;
            Some((c, counter))
        });
        Self { board }
    }

    /// Celsius, and who says so.
    pub fn read(&mut self) -> Option<(f32, Source)> {
        if let Some(t) = shared(w!("CoreTempMappingObjectEx"), core_temp) {
            return Some((t, Source::CoreTemp));
        }
        if let Some(t) = shared(w!("Global\\HWiNFO_SENS_SM2"), hwinfo) {
            return Some((t, Source::HwInfo));
        }
        let (counters, counter) = self.board.as_mut()?;
        counters.collect();
        // Tenths of a kelvin.
        let hottest = counters.read(*counter).into_iter().map(|(_, k)| k as f32 / 10.0 - 273.15).fold(f32::MIN, f32::max);
        sensible(hottest).map(|t| (t, Source::Board))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_temp_gives_the_hottest_core() {
        let mut data = vec![0u8; 2700];
        data[1024..1028].copy_from_slice(&95u32.to_le_bytes());
        data[1536..1540].copy_from_slice(&3u32.to_le_bytes());
        for (i, t) in [41.0f32, 58.5, 44.0].into_iter().enumerate() {
            data[1544 + 4 * i..1548 + 4 * i].copy_from_slice(&t.to_le_bytes());
        }
        assert_eq!(core_temp(&data), Some(58.5));
        data[2685] = 1;
        assert_eq!(core_temp(&data), Some(95.0 - 41.0));
        assert_eq!(core_temp(&data[..100]), None);
    }

    #[test]
    fn hwinfo_gives_the_best_sensor_of_the_processor() {
        let reading = |kind: u32, label: &str, value: f64| {
            let mut one = vec![0u8; 316];
            one[..4].copy_from_slice(&kind.to_le_bytes());
            one[12..12 + label.len()].copy_from_slice(label.as_bytes());
            one[284..292].copy_from_slice(&value.to_le_bytes());
            one
        };
        let mut data = vec![0u8; 44];
        data[..4].copy_from_slice(b"HWiS");
        let all = [reading(1, "GPU Temperature", 70.0), reading(1, "CPU CCD1", 50.0), reading(1, "CPU (Tctl/Tdie)", 62.0), reading(2, "CPU Package", 1.2)];
        for (at, v) in [(32, 44), (36, 316), (40, all.len() as u32)] {
            data[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        all.iter().for_each(|r| data.extend(r));
        assert_eq!(hwinfo(&data), Some(62.0));
        data[..4].copy_from_slice(b"DEAD");
        assert_eq!(hwinfo(&data), None);
    }

    #[test]
    fn asking_never_fails() {
        println!("CPU: {:?}", Processor::new().read());
    }
}
