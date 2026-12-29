//! Applications from the Microsoft Store.
//!
//! Windows opens them through Explorer, and fails without it. Most are ordinary programs in a package, though,
//! and the part of Windows that starts those works on its own. The few that are not need Explorer for real.

use std::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, PCWSTR, PWSTR, Result, interface};

#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// It only works while Explorer is the desktop.
    NeedsExplorer,
    Other(String),
}

/// What Windows' own tools use to run something inside a package. It has no public description.
#[interface("f158268a-d5a5-45ce-99cf-00d6c3f3fc0a")]
unsafe trait IDesktopAppXActivator: IUnknown {
    fn activate(&self, id: PCWSTR, program: PCWSTR, arguments: PCWSTR, process: *mut HANDLE) -> HRESULT;
}

/// The same, in earlier versions of Windows.
#[interface("72e3a5b0-8fea-485c-9f8b-822b16dba17f")]
unsafe trait IDesktopAppXActivatorBefore: IUnknown {
    fn activate(&self, id: PCWSTR, program: PCWSTR, arguments: PCWSTR, process: *mut HANDLE) -> HRESULT;
}

const ACTIVATOR: GUID = GUID::from_u128(0x168eb462_775f_42ae_9111_d714b2306c2e);

/// Folder where the packages of a family are installed.
fn folder(family: &str) -> Option<String> {
    windows_core::link!("kernel32.dll" "system" fn GetPackagesByPackageFamily(family: PCWSTR, count: *mut u32, names: *mut PWSTR, length: *mut u32, buffer: PWSTR) -> u32);
    windows_core::link!("kernel32.dll" "system" fn GetPackagePathByFullName(name: PCWSTR, length: *mut u32, path: PWSTR) -> u32);
    let family = HSTRING::from(family);
    unsafe {
        let (mut count, mut length) = (0, 0);
        GetPackagesByPackageFamily(PCWSTR(family.as_ptr()), &mut count, std::ptr::null_mut(), &mut length, PWSTR::null());
        if count == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buffer = vec![0u16; length as usize];
        let found = GetPackagesByPackageFamily(PCWSTR(family.as_ptr()), &mut count, names.as_mut_ptr(), &mut length, PWSTR(buffer.as_mut_ptr()));
        if found != 0 {
            return None;
        }
        let mut path = vec![0u16; 1024];
        let mut length = path.len() as u32;
        // The last one is the newest.
        (GetPackagePathByFullName(PCWSTR(names.last()?.0), &mut length, PWSTR(path.as_mut_ptr())) == 0).then(|| crate::win::from_wide(&path))
    }
}

/// The program of an application and whether it is an ordinary one, from the description of its package.
fn program(manifest: &str, id: &str) -> Option<(String, bool)> {
    let tags = manifest.split('<').filter_map(|t| t.strip_prefix("Application")).filter(|t| t.starts_with(char::is_whitespace));
    for tag in tags {
        let tag = &tag[..tag.find('>').unwrap_or(tag.len())];
        let value = |name: &str| {
            // Some have a prefix, such as uap10:TrustLevel.
            let at = tag.match_indices(name).find(|(i, _)| {
                tag[..*i].ends_with(|c: char| c.is_whitespace() || c == ':') && tag[i + name.len()..].trim_start().starts_with('=')
            })?;
            let rest = tag[at.0 + name.len()..].trim_start().strip_prefix('=')?.trim_start();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            rest[1..].split(quote).next().map(str::to_owned)
        };
        if value("Id").as_deref() != Some(id) {
            continue;
        }
        let is = |name: &str, wanted: &[&str]| value(name).is_some_and(|v| wanted.iter().any(|w| v.eq_ignore_ascii_case(w)));
        let ordinary = is("EntryPoint", &["Windows.FullTrustApplication", "Windows.PartialTrustApplication"])
            || is("RuntimeBehavior", &["packagedClassicApp", "win32App"])
            || is("TrustLevel", &["mediumIL"]);
        return Some((value("Executable")?, ordinary));
    }
    None
}

/// They are ordinary programs that open something else that is not, and without Explorer nothing is ever seen: the Xbox
/// application.
const PRETENDERS: [&str; 1] = ["Microsoft.GamingApp_"];

/// Opens an application by its identifier, such as `Family_hash!App`, without Explorer.
pub fn open(aumid: &str, arguments: &str) -> std::result::Result<(), Trouble> {
    let program = find(aumid)?;
    start(aumid, &program, arguments).map_err(|e| Trouble::Other(e.to_string()))
}

/// Whether [`open`] can open it.
pub fn works(aumid: &str) -> bool {
    find(aumid).is_ok()
}

/// The program of an application that does not need Explorer.
fn find(aumid: &str) -> std::result::Result<String, Trouble> {
    let other = |e: &str| Trouble::Other(e.to_owned());
    let (family, id) = aumid.split_once('!').ok_or(other("not a package"))?;
    if PRETENDERS.iter().any(|p| family.get(..p.len()).is_some_and(|f| f.eq_ignore_ascii_case(p))) {
        return Err(Trouble::NeedsExplorer);
    }
    let folder = folder(family).ok_or(other("not installed"))?;
    let manifest = std::fs::read_to_string(format!(r"{folder}\AppxManifest.xml")).map_err(|e| other(&e.to_string()))?;
    let (program, ordinary) = program(&manifest, id).ok_or(other("not in its package"))?;
    if ordinary { Ok(program) } else { Err(Trouble::NeedsExplorer) }
}

fn start(aumid: &str, program: &str, arguments: &str) -> Result<()> {
    let (aumid, program, arguments) = (HSTRING::from(aumid), HSTRING::from(program), HSTRING::from(arguments));
    let mut process = HANDLE(std::ptr::null_mut::<c_void>());
    let texts = (PCWSTR(aumid.as_ptr()), PCWSTR(program.as_ptr()), PCWSTR(arguments.as_ptr()));
    unsafe {
        let now: Result<IDesktopAppXActivator> = CoCreateInstance(&ACTIVATOR, None, CLSCTX_INPROC_SERVER);
        match now {
            Ok(activator) => activator.activate(texts.0, texts.1, texts.2, &mut process).ok()?,
            Err(_) => {
                let before: IDesktopAppXActivatorBefore = CoCreateInstance(&ACTIVATOR, None, CLSCTX_INPROC_SERVER)?;
                before.activate(texts.0, texts.1, texts.2, &mut process).ok()?;
            }
        }
        if !process.is_invalid() {
            let _ = CloseHandle(process);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<Package><Applications>
        <Application Id="App" Executable="WhatsApp.Root.exe" EntryPoint="Windows.FullTrustApplication"><uap:VisualElements/></Application>
        <Application Id="Calc" Executable='CalculatorApp.exe' EntryPoint="CalculatorApp.App" />
        <Application Id="New" Executable="new\app.exe" uap10:TrustLevel="mediumIL" uap10:RuntimeBehavior="packagedClassicApp">
        </Application></Applications></Package>"#;

    #[test]
    fn ordinary_programs_are_told_apart() {
        assert_eq!(program(MANIFEST, "App"), Some(("WhatsApp.Root.exe".into(), true)));
        assert_eq!(program(MANIFEST, "Calc"), Some(("CalculatorApp.exe".into(), false)));
        assert_eq!(program(MANIFEST, "New"), Some((r"new\app.exe".into(), true)));
        assert_eq!(program(MANIFEST, "Other"), None);
    }

    #[test]
    fn some_only_seem_not_to_need_explorer() {
        for id in ["Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App", "microsoft.gamingapp_8wekyb3d8bbwe!Microsoft.Xbox.App"] {
            assert_eq!(open(id, ""), Err(Trouble::NeedsExplorer));
        }
    }
}
