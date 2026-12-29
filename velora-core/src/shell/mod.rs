//! Access to files and virtual folders through the Windows shell namespace. None of it needs explorer.exe.

pub mod drop;
pub mod images;
pub mod menu;

use crate::win::take_pwstr;
use windows::Win32::System::SystemServices::SFGAO_FLAGS;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, HSTRING, Interface, Result};

/// An owned, absolute item id list: the identity of any file, folder or virtual item.
pub struct Pidl(*mut ITEMIDLIST);

// SAFETY: an id list is immutable memory from the thread-safe COM allocator.
unsafe impl Send for Pidl {}
unsafe impl Sync for Pidl {}

impl Pidl {
    /// Takes ownership of a list allocated by the shell.
    ///
    /// # Safety
    /// `raw` must be a valid absolute id list, or null, that nobody else frees.
    pub unsafe fn from_raw(raw: *mut ITEMIDLIST) -> Self {
        Self(raw)
    }

    /// Accepts paths, `shell:` names and `::{GUID}` names.
    pub fn parse(name: &str) -> Result<Self> {
        let mut raw = std::ptr::null_mut();
        unsafe { SHParseDisplayName(&HSTRING::from(name), None, &mut raw, 0, None)? };
        Ok(Self(raw))
    }

    pub fn known(folder: &GUID) -> Result<Self> {
        unsafe { SHGetKnownFolderIDList(folder, 0, None) }.map(Self)
    }

    pub fn as_ptr(&self) -> *const ITEMIDLIST {
        self.0
    }

    /// # Safety
    /// `child` must be a valid id list relative to `self`.
    pub unsafe fn join(&self, child: *const ITEMIDLIST) -> Self {
        Self(unsafe { ILCombine(Some(self.0), Some(child)) })
    }

    /// The containing folder, or `None` for the root of the namespace.
    pub fn parent(&self) -> Option<Self> {
        let parent = self.clone();
        unsafe { ILRemoveLastID(Some(parent.0)) }.as_bool().then_some(parent)
    }

    pub fn item(&self) -> Result<IShellItem> {
        unsafe { SHCreateItemFromIDList(self.0) }
    }

    pub fn folder(&self) -> Result<IShellFolder> {
        unsafe { self.item()?.BindToHandler(None, &BHID_SFObject) }
    }

    pub fn name(&self, form: SIGDN) -> Result<String> {
        unsafe { SHGetNameFromIDList(self.0, form) }.map(take_pwstr)
    }

    /// The name shown to the user.
    pub fn display_name(&self) -> String {
        self.name(SIGDN_NORMALDISPLAY).unwrap_or_default()
    }

    /// A name [`Pidl::parse`] understands: a path, or `::{GUID}` for virtual items.
    pub fn parsing_name(&self) -> String {
        self.name(SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default()
    }

    /// Path in the file system, if it has one.
    pub fn path(&self) -> Option<String> {
        self.name(SIGDN_FILESYSPATH).ok()
    }

    pub fn attributes(&self, mask: SFGAO_FLAGS) -> SFGAO_FLAGS {
        self.item().and_then(|i| unsafe { i.GetAttributes(mask) }).unwrap_or_default() & mask
    }
}

impl Clone for Pidl {
    fn clone(&self) -> Self {
        Self(unsafe { ILClone(self.0) })
    }
}

impl PartialEq for Pidl {
    fn eq(&self, other: &Self) -> bool {
        unsafe { ILIsEqual(self.0, other.0) }.as_bool()
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { ILFree(Some(self.0)) };
    }
}

/// Lets the user choose a folder in Windows' own dialog.
pub fn choose_folder(owner: windows::Win32::Foundation::HWND) -> Option<String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        dialog.Show(Some(owner)).ok()?;
        Some(take_pwstr(dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?))
    }
}

/// Lets the user choose files, one or several.
pub fn choose_files(owner: windows::Win32::Foundation::HWND) -> Vec<String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    let ask = || unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
        dialog.Show(Some(owner))?;
        let all = dialog.GetResults()?;
        (0..all.GetCount()?).map(|i| Ok(take_pwstr(all.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?))).collect::<Result<Vec<_>>>()
    };
    ask().unwrap_or_default()
}

/// Asks where to save something. `ends` is what its name ends in, without a point.
pub fn choose_name(owner: windows::Win32::Foundation::HWND, name: &str, kind: &str, ends: &str) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    let (kind, spec, ends) = (HSTRING::from(kind), HSTRING::from(format!("*.{ends}")), HSTRING::from(ends));
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: windows::core::PCWSTR(kind.as_ptr()), pszSpec: windows::core::PCWSTR(spec.as_ptr()) }]).ok()?;
        dialog.SetDefaultExtension(&ends).ok()?;
        dialog.SetFileName(&HSTRING::from(name)).ok()?;
        dialog.Show(Some(owner)).ok()?;
        Some(take_pwstr(dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?).into())
    }
}

/// Builds one of the shell's own objects for a set of items, which may live in different folders.
fn handler<T: Interface>(pidls: &[Pidl], kind: &GUID) -> Result<T> {
    let raw: Vec<*const ITEMIDLIST> = pidls.iter().map(Pidl::as_ptr).collect();
    unsafe { SHCreateShellItemArrayFromIDLists(&raw)?.BindToHandler(None, kind) }
}

/// Context menu or drop target of the items.
pub fn ui_object<T: Interface>(pidls: &[Pidl]) -> Result<T> {
    handler(pidls, &BHID_SFUIObject)
}

/// The items as something that can be dragged or copied.
pub fn data_object(pidls: &[Pidl]) -> Result<windows::Win32::System::Com::IDataObject> {
    handler(pidls, &BHID_DataObject)
}

/// The items inside something that is being dragged or was copied.
pub fn items_in(data: &windows::Win32::System::Com::IDataObject) -> Result<Vec<Pidl>> {
    unsafe {
        let items: IShellItemArray = SHCreateShellItemArrayFromDataObject(data)?;
        (0..items.GetCount()?).map(|i| Ok(Pidl(SHGetIDListFromObject(&items.GetItemAt(i)?)?))).collect()
    }
}

/// Drop target of a single folder or program.
pub fn drop_target(pidl: &Pidl) -> Result<windows::Win32::System::Ole::IDropTarget> {
    unsafe { pidl.item()?.BindToHandler(None, &BHID_SFUIObject) }
}

/// Path of what a shortcut points at.
pub fn link_target(link: &str) -> Option<String> {
    let link = Pidl::parse(link).ok()?;
    let target: IShellItem = unsafe { link.item().ok()?.BindToHandler(None, &BHID_LinkTargetItem).ok()? };
    unsafe { target.GetDisplayName(SIGDN_FILESYSPATH) }.ok().map(take_pwstr)
}

/// The folder that opening this item leads to: the item itself, or what a shortcut points at.
///
/// Archives such as .zip count only while Windows itself is the program that opens them.
pub fn as_folder(pidl: &Pidl) -> Option<Pidl> {
    use windows::Win32::System::SystemServices::{SFGAO_FOLDER, SFGAO_LINK, SFGAO_STREAM};
    let attributes = pidl.attributes(SFGAO_FOLDER | SFGAO_STREAM | SFGAO_LINK);
    if attributes.contains(SFGAO_FOLDER) {
        let archive = attributes.contains(SFGAO_STREAM);
        return (!archive || opened_by_windows(&pidl.path()?)).then(|| pidl.clone());
    }
    if attributes.contains(SFGAO_LINK) {
        let target: IShellItem = unsafe { pidl.item().ok()?.BindToHandler(None, &BHID_LinkTargetItem).ok()? };
        let target = unsafe { Pidl::from_raw(SHGetIDListFromObject(&target).ok()?) };
        return target.attributes(SFGAO_FOLDER | SFGAO_STREAM).0.eq(&SFGAO_FOLDER.0).then_some(target);
    }
    None
}

/// Whether the default program for a file is File Explorer.
fn opened_by_windows(path: &str) -> bool {
    let Some(extension) = std::path::Path::new(path).extension() else { return true };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            &HSTRING::from(format!(".{}", extension.to_string_lossy())),
            None,
            Some(windows::core::PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    result.is_err() || crate::win::from_wide(&buf).to_lowercase().ends_with("explorer.exe")
}
