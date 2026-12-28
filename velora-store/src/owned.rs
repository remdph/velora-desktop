//! Applications that are on this computer: how Windows knows them, to open them and to show their icon.

use velora_core::process;
use windows::Management::Deployment::PackageManager;
use windows::core::{HSTRING, Result};

/// The identifier of the first application of a package, such as `Family_hash!App`.
pub fn application(family: &str) -> Option<String> {
    let look = || -> Result<Option<String>> {
        // Without a name it is for the user who asks.
        let packages = PackageManager::new()?.FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &HSTRING::from(family))?;
        for package in packages {
            if let Some(entry) = package.GetAppListEntries()?.into_iter().next() {
                return Ok(Some(entry.AppUserModelId()?.to_string_lossy()));
            }
        }
        Ok(None)
    };
    look().ok().flatten()
}

pub fn open(families: &[String]) -> bool {
    families.iter().find_map(|f| application(f)).is_some_and(|id| process::open(None, &format!(r"shell:AppsFolder\{id}"), ""))
}
