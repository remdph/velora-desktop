//! Looks at everything once in a while, on a thread of its own.

use crate::counters::{Counter, Counters};
use crate::disks::{Activity, Counted, Disk, Volume};
use crate::graphics::{Graphics, Reading};
use crate::processes::{Known, Row};
use crate::sensors::{Processor as Sensor, Source};
use crate::system::{self, Memory, Times};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

#[derive(Clone, Debug, Default)]
pub struct DiskReading {
    pub activity: Activity,
    pub temperature: Option<f32>,
    pub volumes: Vec<Volume>,
}

/// Everything, at one moment.
#[derive(Clone, Debug, Default)]
pub struct Sample {
    pub cpu: f32,
    pub cores: Vec<f32>,
    /// Megahertz.
    pub speed: f32,
    pub cpu_temperature: Option<(f32, Source)>,
    pub memory: Memory,
    pub compressed: u64,
    pub cards: Vec<Reading>,
    pub disks: Vec<DiskReading>,
    /// Bytes received and sent per second.
    pub network: (f64, f64),
    pub rows: Vec<Row>,
}

/// What there is in this computer. Does not change.
#[derive(Clone, Debug, Default)]
pub struct Computer {
    pub processor: system::Processor,
    pub modules: Vec<system::Module>,
    pub slots: usize,
    /// Name and memory.
    pub cards: Vec<(String, u64)>,
    pub disks: Vec<DiskAbout>,
}

#[derive(Clone, Debug, Default)]
pub struct DiskAbout {
    pub name: String,
    pub size: u64,
    pub solid: bool,
    pub bus: &'static str,
}

/// Bytes received and sent so far by the real network cards.
fn network() -> (u64, u64) {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return (0, 0);
        }
        let all = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        const HARDWARE: u8 = 1;
        let real = all.iter().filter(|r| r.OperStatus == IfOperStatusUp && r.InterfaceAndOperStatusFlags._bitfield & HARDWARE != 0);
        let sum = real.fold((0, 0), |(down, up), r| (down + r.InOctets, up + r.OutOctets));
        FreeMibTable(table.cast());
        sum
    }
}

pub struct Sampler {
    graphics: Graphics,
    disks: Vec<Disk>,
    sensor: Sensor,
    known: Known,
    speed: Option<(Counters, Counter)>,
    base: f32,
    threads: f64,
    times: Times,
    counted: Vec<Option<Counted>>,
    volumes: Vec<Vec<Volume>>,
    network: (u64, u64),
    at: Instant,
    turn: u32,
}

impl Sampler {
    pub fn new() -> (Self, Computer) {
        let (graphics, disks) = (Graphics::new(), Disk::all());
        let processor = system::Processor::read();
        let (modules, slots) = system::modules();
        let computer = Computer {
            modules,
            slots,
            cards: graphics.cards.iter().map(|c| (c.name.clone(), c.memory)).collect(),
            disks: disks.iter().map(|d| DiskAbout { name: d.name.clone(), size: d.size, solid: d.solid, bus: d.bus }).collect(),
            processor: processor.clone(),
        };
        let speed = Counters::new().and_then(|c| c.add(r"\Processor Information(_Total)\% Processor Performance").map(|n| (c, n)));
        let mut sampler = Self {
            counted: disks.iter().map(Disk::count).collect(),
            volumes: disks.iter().map(Disk::volumes).collect(),
            sensor: Sensor::new(),
            known: Known::new(),
            speed,
            base: processor.base as f32,
            threads: processor.threads.max(1) as f64,
            times: Times::now(),
            network: network(),
            at: Instant::now(),
            turn: 0,
            graphics,
            disks,
        };
        // So that the next one has something to compare with.
        sampler.take();
        (sampler, computer)
    }

    pub fn take(&mut self) -> Sample {
        let elapsed = self.at.elapsed().as_secs_f64();
        self.at = Instant::now();
        let times = Times::now();
        let cores = times.since(&self.times);
        self.times = times;
        if self.turn.is_multiple_of(20) {
            self.known.look_at_services();
        }
        // The space of the disks changes slowly.
        if self.turn % 10 == 9 {
            self.volumes = self.disks.iter().map(Disk::volumes).collect();
        }
        self.turn = self.turn.wrapping_add(1);
        let (cards, shares) = self.graphics.read();
        let rows = self.known.rows(system::processes(), &shares, elapsed * 1e7 * self.threads, elapsed);
        let disks = self.disks.iter().zip(&mut self.counted).zip(&self.volumes);
        let disks = disks.map(|((disk, before), volumes)| {
            let now = disk.count();
            let activity = now.zip(*before).map(|(now, before)| now.since(&before)).unwrap_or_default();
            *before = now;
            DiskReading { activity, temperature: disk.temperature(), volumes: volumes.clone() }
        });
        let disks = disks.collect();
        let moved = network();
        let per_second = |now: u64, before: u64| if elapsed > 0.0 { now.saturating_sub(before) as f64 / elapsed } else { 0.0 };
        let speeds = (per_second(moved.0, self.network.0), per_second(moved.1, self.network.1));
        self.network = moved;
        let performance = self.speed.as_mut().and_then(|(counters, counter)| {
            counters.collect().then(|| counters.read(*counter).first().map(|(_, v)| *v)).flatten()
        });
        Sample {
            cpu: cores.iter().sum::<f32>() / cores.len().max(1) as f32,
            cores,
            speed: performance.map_or(self.base, |p| self.base * p as f32 / 100.0),
            cpu_temperature: self.sensor.read(),
            memory: Memory::now(),
            compressed: rows.iter().find(|r| r.name == "Memory Compression").map_or(0, |r| r.memory),
            cards,
            disks,
            network: speeds,
            rows,
        }
    }
}

/// How often to look, changed from the window.
#[derive(Clone, Default)]
pub struct Pace {
    milliseconds: Arc<AtomicU32>,
    stopped: Arc<AtomicBool>,
}

impl Pace {
    pub fn set(&self, milliseconds: u32) {
        self.milliseconds.store(milliseconds, Relaxed);
    }

    pub fn stop(&self) {
        self.stopped.store(true, Relaxed);
    }
}

/// Begins to look. `ready` gets what there is, once, and `each` every sample.
pub fn start(pace: Pace, ready: impl FnOnce(Computer) + Send + 'static, each: impl Fn(Sample) + Send + 'static) {
    std::thread::spawn(move || {
        let (mut sampler, computer) = Sampler::new();
        ready(computer);
        // The first one soon, so that the window is not empty.
        std::thread::sleep(Duration::from_millis(250));
        while !pace.stopped.load(Relaxed) {
            let start = Instant::now();
            each(sampler.take());
            let wait = Duration::from_millis(pace.milliseconds.load(Relaxed).clamp(200, 10_000) as u64);
            std::thread::sleep(wait.saturating_sub(start.elapsed()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_adds_up() {
        let (mut sampler, computer) = Sampler::new();
        std::thread::sleep(Duration::from_millis(500));
        let start = Instant::now();
        let s = sampler.take();
        let took = start.elapsed();
        let sum: f32 = s.rows.iter().map(|r| r.cpu).sum();
        println!("MUESTRA en {took:?}: cpu {:.3} (procesos {sum:.3}) {:.0} MHz, red {:?}, {} filas", s.cpu, s.speed, s.network, s.rows.len());
        println!("MUESTRA {computer:?}");
        assert!((0.0..=1.0).contains(&s.cpu) && s.cores.len() == computer.processor.threads as usize);
        // What all the processes did is what the processor did, more or less.
        assert!((sum - s.cpu).abs() < 0.25, "{sum} {}", s.cpu);
        assert!(s.speed > 200.0 && s.memory.used > 0 && !s.disks.is_empty());
    }
}
