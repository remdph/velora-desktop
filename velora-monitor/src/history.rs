//! The last minute of each resource.

use crate::sample::Sample;
use std::collections::VecDeque;

/// Samples in a graph.
pub const LENGTH: usize = 60;

#[derive(Clone, Debug, Default)]
pub struct Trail(VecDeque<f32>);

impl Trail {
    pub fn push(&mut self, value: f32) {
        // One more than what is seen, for the one that leaves.
        if self.0.len() > LENGTH {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }

    pub fn last(&self) -> f32 {
        self.0.back().copied().unwrap_or(0.0)
    }

    pub fn most(&self) -> f32 {
        self.0.iter().copied().fold(0.0, f32::max)
    }

    /// Where each value goes in a graph, with the newest at the right edge. `shift`: samples still to slide.
    pub fn points(&self, left: f32, top: f32, width: f32, height: f32, most: f32, shift: f32) -> Vec<(f32, f32)> {
        let step = width / (LENGTH - 1) as f32;
        let count = self.0.len();
        let place = |(i, value): (usize, &f32)| {
            let x = left + width - (count - 1 - i) as f32 * step + shift * step;
            (x, top + height * (1.0 - (value / most.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0)))
        };
        self.0.iter().enumerate().map(place).collect()
    }
}

#[derive(Default)]
pub struct History {
    pub cpu: Trail,
    pub cores: Vec<Trail>,
    pub cpu_temperature: Trail,
    pub memory: Trail,
    pub cards: Vec<CardTrails>,
    pub disks: Vec<DiskTrails>,
    pub received: Trail,
    pub sent: Trail,
}

#[derive(Clone, Default)]
pub struct CardTrails {
    pub busy: Trail,
    pub memory: Trail,
    pub temperature: Trail,
}

#[derive(Clone, Default)]
pub struct DiskTrails {
    pub busy: Trail,
    pub read: Trail,
    pub written: Trail,
    pub temperature: Trail,
}

impl History {
    /// `cards`: the memory of each graphics card.
    pub fn push(&mut self, s: &Sample, cards: &[u64]) {
        self.cpu.push(s.cpu);
        self.cores.resize_with(s.cores.len(), Trail::default);
        self.cores.iter_mut().zip(&s.cores).for_each(|(t, v)| t.push(*v));
        self.cpu_temperature.push(s.cpu_temperature.map_or(0.0, |t| t.0));
        self.memory.push(s.memory.used as f32 / s.memory.total.max(1) as f32);
        self.cards.resize_with(s.cards.len(), CardTrails::default);
        for ((trails, card), memory) in self.cards.iter_mut().zip(&s.cards).zip(cards) {
            trails.busy.push(card.busy);
            trails.memory.push(card.memory as f32 / (*memory).max(1) as f32);
            trails.temperature.push(card.temperature.unwrap_or(0.0));
        }
        self.disks.resize_with(s.disks.len(), DiskTrails::default);
        for (trails, disk) in self.disks.iter_mut().zip(&s.disks) {
            trails.busy.push(disk.activity.busy);
            trails.read.push(disk.activity.read as f32);
            trails.written.push(disk.activity.written as f32);
            trails.temperature.push(disk.temperature.unwrap_or(0.0));
        }
        self.received.push(s.network.0 as f32);
        self.sent.push(s.network.1 as f32);
    }
}

/// A round number above the greatest value, so that a graph of speeds does not jump all the time.
pub fn ceiling(most: f32) -> f32 {
    let least = 100.0 * 1024.0;
    let mut top = least;
    while top < most * 1.05 {
        top *= 2.0;
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_is_at_the_right() {
        let mut t = Trail::default();
        (0..100).for_each(|i| t.push(i as f32 / 100.0));
        let p = t.points(10.0, 0.0, 590.0, 100.0, 1.0, 0.0);
        assert_eq!((p.len(), p.last().unwrap().0), (LENGTH + 1, 600.0));
        assert!((p.last().unwrap().1 - 1.0).abs() < 0.01 && (p[1].0 - 10.0).abs() < 0.01);
        assert_eq!(t.points(0.0, 0.0, 590.0, 1.0, 1.0, 1.0).last().unwrap().0, 600.0);
        assert_eq!((ceiling(0.0), ceiling(150_000.0)), (102_400.0, 204_800.0));
    }
}
