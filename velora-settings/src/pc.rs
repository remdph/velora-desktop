//! What this computer is, for the About page.

use std::sync::OnceLock;
use velora_core::i18n::tr;
use velora_core::reg;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::SystemInformation::{GetPhysicallyInstalledSystemMemory, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::HSTRING;

const BIOS: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
const WINDOWS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

pub struct Pc {
    pub name: String,
    /// Label and value, only of what could be read.
    pub details: Vec<(&'static str, String)>,
}

/// Read once: none of it changes while Settings is open, except the free space, which only informs.
pub fn details(graphics: impl FnOnce() -> String) -> &'static Pc {
    static PC: OnceLock<Pc> = OnceLock::new();
    PC.get_or_init(|| {
        let details = [
            (tr("Model", "Modelo"), model()),
            (tr("Processor", "Procesador"), processor()),
            (tr("Graphics", "Gráficos"), Some(graphics())),
            (tr("Memory", "Memoria"), memory()),
            (tr("System disk", "Disco del sistema"), disk()),
            ("Windows", windows()),
        ];
        Pc {
            name: std::env::var("COMPUTERNAME").unwrap_or_default(),
            details: details.into_iter().filter_map(|(k, v)| Some((k, v.filter(|v| !v.is_empty())?))).collect(),
        }
    })
}

/// Text from the firmware, unless the maker left the factory filler in it.
fn firmware(name: &str) -> Option<String> {
    let text = reg::string(HKEY_LOCAL_MACHINE, BIOS, name)?.trim().to_owned();
    (!is_filler(&text)).then_some(text)
}

fn is_filler(text: &str) -> bool {
    let text = text.to_lowercase();
    text.is_empty()
        || ["to be filled", "system manufacturer", "system product name", "default string", "not applicable", "o.e.m."]
            .iter()
            .any(|filler| text.contains(filler))
}

/// The computer's maker and model, or the motherboard's on one built from parts.
fn model() -> Option<String> {
    let pair = |maker: &str, product: &str| {
        let product = firmware(product)?;
        Some(match firmware(maker) {
            Some(maker) if !product.to_lowercase().starts_with(&maker.to_lowercase()) => format!("{maker} {product}"),
            _ => product,
        })
    };
    pair("SystemManufacturer", "SystemProductName").or_else(|| pair("BaseBoardManufacturer", "BaseBoardProduct"))
}

fn processor() -> Option<String> {
    let name = reg::string(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")?;
    Some(name.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn memory() -> Option<String> {
    let mut kilobytes = 0;
    // Fails on some virtual machines, which only report what Windows can use.
    let bytes = if unsafe { GetPhysicallyInstalledSystemMemory(&mut kilobytes) }.is_ok() {
        kilobytes * 1024
    } else {
        let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
        status.ullTotalPhys
    };
    Some(format!("{} GB", gigabytes(bytes)))
}

fn disk() -> Option<String> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let (mut free, mut total) = (0, 0);
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(format!("{drive}\\")), Some(&mut free), Some(&mut total), None) }.ok()?;
    let (free, total) = (gigabytes(free), gigabytes(total));
    Some(match tr("en", "es") {
        "es" => format!("{free} GB libres de {total} GB ({drive})"),
        _ => format!("{free} GB free of {total} GB ({drive})"),
    })
}

fn gigabytes(bytes: u64) -> u64 {
    (bytes as f64 / f64::from(1 << 30)).round() as u64
}

fn windows() -> Option<String> {
    let read = |name: &str| reg::string(HKEY_LOCAL_MACHINE, WINDOWS, name);
    let build = read("CurrentBuild")?;
    let revision = reg::dword(HKEY_LOCAL_MACHINE, WINDOWS, "UBR").map(|r| format!(".{r}")).unwrap_or_default();
    let version = read("DisplayVersion").map(|v| format!("{v}, ")).unwrap_or_default();
    Some(format!("{} ({version}{build}{revision})", edition(&read("ProductName")?, &build)))
}

/// Windows 11 still calls itself Windows 10 in the registry.
fn edition(product: &str, build: &str) -> String {
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        product.replacen("Windows 10", "Windows 11", 1)
    } else {
        product.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_11_is_called_by_its_name() {
        assert_eq!(edition("Windows 10 Pro", "26300"), "Windows 11 Pro");
        assert_eq!(edition("Windows 10 Pro", "19045"), "Windows 10 Pro");
    }

    #[test]
    fn factory_filler_is_not_a_model() {
        assert!(is_filler("To be filled by O.E.M.") && is_filler("System Product Name") && is_filler(""));
        assert!(!is_filler("Surface Laptop 5"));
    }
}
