//! The physical disks: how busy they are, and how hot. None of it needs an administrator.

#![allow(non_upper_case_globals)] // Some constants of Windows, used as patterns.

use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BusTypeMmc, BusTypeNvme, BusTypeRAID, BusTypeSata, BusTypeSd, BusTypeUsb, GetDiskFreeSpaceExW, GetLogicalDrives, GetVolumeInformationW,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::core::HSTRING;

fn open(path: &str) -> Option<File> {
    // Without asking to read or write, anybody may.
    std::fs::OpenOptions::new().access_mode(0).share_mode(3).open(path).ok()
}

/// Asks a device something. Returns how much it answered.
fn ask<I, O>(device: &File, code: u32, input: Option<&I>, output: &mut O) -> Option<usize> {
    let mut got = 0;
    unsafe {
        DeviceIoControl(
            HANDLE(device.as_raw_handle()),
            code,
            input.map(|i| (i as *const I).cast()),
            if input.is_some() { size_of::<I>() as u32 } else { 0 },
            Some((output as *mut O).cast()),
            size_of::<O>() as u32,
            Some(&mut got),
            None,
        )
    }
    .ok()?;
    Some(got as usize)
}

fn query(id: STORAGE_PROPERTY_ID) -> STORAGE_PROPERTY_QUERY {
    STORAGE_PROPERTY_QUERY { PropertyId: id, QueryType: PropertyStandardQuery, ..Default::default() }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volume {
    /// Such as `C:`.
    pub letter: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

/// What has been done with a disk so far.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counted {
    read: i64,
    written: i64,
    idle: i64,
    at: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Activity {
    /// From 0 to 1.
    pub busy: f32,
    /// Bytes per second.
    pub read: f64,
    pub written: f64,
}

impl Counted {
    pub fn since(&self, before: &Self) -> Activity {
        let time = self.at - before.at;
        if time <= 0 {
            return Activity::default();
        }
        // In tenths of a microsecond.
        let per_second = |bytes: i64| bytes.max(0) as f64 * 1e7 / time as f64;
        Activity {
            busy: (1.0 - (self.idle - before.idle) as f32 / time as f32).clamp(0.0, 1.0),
            read: per_second(self.read - before.read),
            written: per_second(self.written - before.written),
        }
    }
}

pub struct Disk {
    device: File,
    pub number: u32,
    pub name: String,
    pub size: u64,
    pub solid: bool,
    pub bus: &'static str,
}

impl Disk {
    /// Every disk that is really there.
    pub fn all() -> Vec<Self> {
        (0..32).filter_map(Self::open).collect()
    }

    fn open(number: u32) -> Option<Self> {
        let device = open(&format!(r"\\.\PhysicalDrive{number}"))?;
        // The texts come after the fixed part.
        let mut answer = [0u64; 128];
        ask(&device, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query(StorageDeviceProperty)), &mut answer)?;
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(answer.as_ptr().cast(), size_of_val(&answer)) };
        let about = unsafe { &*(answer.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) };
        let text = |offset: u32| {
            let from = bytes.get(offset as usize..).filter(|_| offset != 0).unwrap_or_default();
            let end = from.iter().position(|b| *b == 0).unwrap_or(from.len());
            String::from_utf8_lossy(&from[..end]).trim().to_owned()
        };
        let (maker, product) = (text(about.VendorIdOffset), text(about.ProductIdOffset));
        let name = if maker.is_empty() || maker == "NVMe" || product.starts_with(&maker) { product } else { format!("{maker} {product}") };
        let bus = match about.BusType {
            BusTypeNvme => "NVMe",
            BusTypeSata => "SATA",
            BusTypeUsb => "USB",
            BusTypeSd | BusTypeMmc => "SD",
            BusTypeRAID => "RAID",
            _ => "",
        };
        let mut seek = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let known = ask(&device, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query(StorageDeviceSeekPenaltyProperty)), &mut seek).is_some();
        let mut geometry = DISK_GEOMETRY_EX::default();
        // Some answer with more than what is of interest.
        let mut room = [0u64; 32];
        if ask::<(), _>(&device, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, &mut room).is_some() {
            geometry = unsafe { *(room.as_ptr() as *const DISK_GEOMETRY_EX) };
        }
        Some(Self { number, name, size: geometry.DiskSize.max(0) as u64, solid: known && seek.IncursSeekPenalty == 0, bus, device })
    }

    pub fn count(&self) -> Option<Counted> {
        let mut p = DISK_PERFORMANCE::default();
        ask::<(), _>(&self.device, IOCTL_DISK_PERFORMANCE, None, &mut p)?;
        Some(Counted { read: p.BytesRead, written: p.BytesWritten, idle: p.IdleTime, at: p.QueryTime })
    }

    /// Celsius. The first sensor is the one of the whole disk.
    pub fn temperature(&self) -> Option<f32> {
        let mut answer = [0u64; 64];
        ask(&self.device, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query(StorageDeviceTemperatureProperty)), &mut answer)?;
        let about = unsafe { &*(answer.as_ptr() as *const STORAGE_TEMPERATURE_DATA_DESCRIPTOR) };
        let degrees = about.TemperatureInfo[0].Temperature;
        // Those without a sensor say 0, or the least there can be.
        (about.InfoCount > 0 && (1..150).contains(&degrees)).then_some(degrees as f32)
    }

    /// The letters that live in it.
    pub fn volumes(&self) -> Vec<Volume> {
        let letters = unsafe { GetLogicalDrives() };
        (0..26u32).filter(|i| letters >> i & 1 == 1).filter_map(|i| self.volume((b'A' + i as u8) as char)).collect()
    }

    fn volume(&self, letter: char) -> Option<Volume> {
        let device = open(&format!(r"\\.\{letter}:"))?;
        let mut number = STORAGE_DEVICE_NUMBER::default();
        ask::<(), _>(&device, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, &mut number)?;
        const DISK: u32 = 7;
        if number.DeviceNumber != self.number || number.DeviceType != DISK {
            return None;
        }
        let root = HSTRING::from(format!("{letter}:\\"));
        let (mut free, mut total, mut label) = (0, 0, [0u16; 64]);
        unsafe {
            GetDiskFreeSpaceExW(&root, None, Some(&mut total), Some(&mut free)).ok()?;
            let _ = GetVolumeInformationW(&root, Some(&mut label), None, None, None, None);
        }
        Some(Volume { letter: format!("{letter}:"), label: velora_core::win::from_wide(&label), total, free })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_is_what_changed_in_the_time_that_passed() {
        let before = Counted { read: 100, written: 0, idle: 0, at: 0 };
        let now = Counted { read: 2_000_100, written: 500_000, idle: 15_000_000, at: 20_000_000 };
        assert_eq!(now.since(&before), Activity { busy: 0.25, read: 1e6, written: 250_000.0 });
        assert_eq!(before.since(&before), Activity::default());
    }

    #[test]
    fn the_system_disk_is_there() {
        let disks = Disk::all();
        let system = std::env::var("SystemDrive").unwrap_or("C:".into());
        let disk = disks.iter().find(|d| d.volumes().iter().any(|v| v.letter == system)).unwrap();
        assert!(disk.size > 1 << 30 && !disk.name.is_empty() && disk.count().is_some());
        println!("{} {} {} solid={} {:?} {:?}", disk.name, disk.bus, disk.size, disk.solid, disk.temperature(), disk.volumes());
    }
}
