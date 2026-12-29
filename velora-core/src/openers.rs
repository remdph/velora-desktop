//! The programs that open each kind of file, and the way to the recycle bin.

use crate::win::take_pwstr;
use std::path::Path;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, Result};

/// A program that opens a kind of file.
pub struct Opener {
    pub name: String,
    handler: IAssocHandler,
}

/// The programs Windows recommends for a file. Its own list to choose from does not open without Explorer.
pub fn of(path: &Path) -> Vec<Opener> {
    let mut found = Vec::new();
    let kind = HSTRING::from(format!(".{}", path.extension().unwrap_or_default().to_string_lossy()));
    unsafe {
        let Ok(list) = SHAssocEnumHandlers(&kind, ASSOC_FILTER_RECOMMENDED) else { return found };
        loop {
            let mut next = [None];
            let mut count = 0;
            if list.Next(&mut next, Some(&mut count)).is_err() || count == 0 {
                return found;
            }
            let Some(handler) = next[0].take() else { return found };
            let name = handler.GetUIName().map(take_pwstr).unwrap_or_default();
            if !name.is_empty() && !found.iter().any(|o: &Opener| o.name == name) {
                found.push(Opener { name, handler });
            }
        }
    }
}

/// The usual one, or else the first that opens now: without Explorer, some of the Store do not.
pub fn that_works(path: &Path) -> Option<Opener> {
    let free = crate::process::explorer_is_shell();
    let usual = crate::process::program_for(&path.to_string_lossy());
    let mut all = of(path);
    all.retain(|o| free || o.package().is_none_or(|p| crate::packages::works(&p)));
    let first = all.iter().position(|o| usual.is_some() && o.package() == usual).unwrap_or(0);
    (first < all.len()).then(|| all.swap_remove(first))
}

impl Opener {
    /// Opens a file with it, also when it comes from the Store.
    pub fn launch(&self, path: &Path) -> Result<()> {
        // Without Explorer, they have to be asked in another way.
        if let Some(package) = self.package().filter(|_| !crate::process::explorer_is_shell()) {
            let target = format!("shell:AppsFolder\\{package}");
            return if crate::process::open(None, &target, &format!("\"{}\"", path.display())) { Ok(()) } else { Err(windows::core::Error::empty()) };
        }
        self.open(path)
    }

    pub fn open(&self, path: &Path) -> Result<()> {
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
            self.handler.Invoke(&data)
        }
    }

    /// Whether it comes from the Store, which has its own way of opening things.
    pub fn package(&self) -> Option<String> {
        let id = unsafe { self.handler.GetName().map(take_pwstr) }.unwrap_or_default();
        id.contains('!').then_some(id)
    }
}

/// Sends a file to the recycle bin.
pub fn recycle(path: &Path) {
    let run = || -> Result<()> {
        unsafe {
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI)?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            operation.DeleteItem(&item, None)?;
            operation.PerformOperations()
        }
    };
    if let Err(e) = run() {
        crate::log!("delete {}: {e}", path.display());
    }
}
