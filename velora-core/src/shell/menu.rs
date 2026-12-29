//! The shell's own context menus, so every installed extension keeps working.

use super::{Pidl, ui_object};
use crate::flyout::{Flyout, Item, Kind};
use crate::i18n::tr;
use crate::menu::Menu;
use crate::mirror::{Guide, symbol};
use crate::{gfx, log, preview, process, wallpapers};
use crate::win::{key_down, lparam_from};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, HBITMAP};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::Shell::{
    CMF_CANRENAME, CMF_DEFAULTONLY, CMF_EXTENDEDVERBS, CMF_NODEFAULT, CMF_NORMAL, CMIC_MASK_PTINVOKE, CMINVOKECOMMANDINFOEX,
    GCS_VERBW, IContextMenu, IContextMenu2, IContextMenu3, IShellFolder, IShellItemImageFactory, SHCreateItemFromParsingName,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMenuDefaultItem, GetMenuItemID, GetMenuState, GetSystemMetrics, InsertMenuItemW, MENUITEMINFOW, MF_BYPOSITION, MF_SEPARATOR, MIIM_BITMAP,
    MIIM_DATA, MIIM_ID, MIIM_STRING, RemoveMenu, SM_CXMENUCHECK, TPM_LEFTALIGN, SW_SHOWNORMAL, WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR,
};
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR, PSTR, PWSTR, Result};

/// Ids below this belong to the shell; components add their own entries above it.
pub const OWN_IDS: u32 = 0x7000;
const FIRST: u32 = 1;
/// Above those of any component.
const PREVIEW: u32 = 0x7F00;
/// Tells shell32 that the `W` fields are set (`SEE_MASK_UNICODE`).
const CMIC_MASK_UNICODE: u32 = 0x4000;

thread_local! {
    /// The menu on screen, which draws its own owner-drawn entries.
    static OPEN: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
}

thread_local! {
    static DIRECTORY: RefCell<Option<HSTRING>> = const { RefCell::new(None) };
}

/// Sets the working directory for programs started from here on.
pub fn set_directory(path: Option<&str>) {
    DIRECTORY.set(path.map(HSTRING::from));
}

fn menu_directory() -> Option<HSTRING> {
    DIRECTORY.with_borrow(|d| d.clone())
}

/// Passes menu messages from the owner window to the open shell menu.
pub fn forward(msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        return None;
    }
    let menu = OPEN.with_borrow(|m| m.clone())?;
    unsafe {
        if let Ok(menu) = menu.cast::<IContextMenu3>() {
            let mut result = LRESULT(0);
            menu.HandleMenuMsg2(msg, w, l, Some(&mut result)).ok()?;
            return Some(result);
        }
        menu.cast::<IContextMenu2>().ok()?.HandleMenuMsg(msg, w, l).ok()?;
        Some(LRESULT(0))
    }
}

pub enum Choice {
    None,
    Rename,
    Own(u32),
    /// The shell ran a command.
    Done,
}

unsafe fn invoke(hwnd: HWND, menu: &IContextMenu, verb: PCSTR, verb_w: PCWSTR, at: Option<POINT>) -> Result<()> {
    unsafe {
        let mut info = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: CMIC_MASK_UNICODE,
            hwnd,
            lpVerb: verb,
            lpVerbW: verb_w,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if let Some(at) = at {
            info.fMask |= CMIC_MASK_PTINVOKE;
            info.ptInvoke = at;
        }
        let directory = menu_directory();
        if let Some(directory) = &directory {
            info.lpDirectoryW = PCWSTR(directory.as_ptr());
        }
        if key_down(VK_SHIFT.0) {
            info.fMask |= windows::Win32::UI::Shell::CMIC_MASK_SHIFT_DOWN;
        }
        if key_down(VK_CONTROL.0) {
            info.fMask |= windows::Win32::UI::Shell::CMIC_MASK_CONTROL_DOWN;
        }
        menu.InvokeCommand((&raw const info).cast())
    }
}

/// The name of an option, the same in every language.
fn verb_of(shell: &IContextMenu, id: u32) -> String {
    if !(FIRST..OWN_IDS).contains(&id) {
        return String::new();
    }
    let mut verb = [0u16; 128];
    let named = unsafe { shell.GetCommandString((id - FIRST) as usize, GCS_VERBW, None, PSTR(verb.as_mut_ptr().cast()), verb.len() as u32) };
    if named.is_ok() { crate::win::from_wide(&verb) } else { String::new() }
}

/// The symbols of what Windows itself offers, which comes without a picture.
fn glyph_of(verb: &str) -> Option<char> {
    Some(match verb.to_lowercase().as_str() {
        "open" => '\u{E8E5}',
        "opennewwindow" | "opennewtab" | "explore" => '\u{E8A7}',
        "openas" => '\u{E7AC}',
        "edit" => '\u{E70F}',
        "print" => '\u{E749}',
        "cut" => '\u{E8C6}',
        "copy" => '\u{E8C8}',
        "paste" => '\u{E77F}',
        "copyaspath" => '\u{E8E4}',
        "link" | "pastelink" => '\u{E71B}',
        "delete" | "empty" => '\u{E74D}',
        "undelete" | "undo" => '\u{E7A7}',
        "redo" => '\u{E7A6}',
        "rename" => '\u{E8AC}',
        "properties" => '\u{E90F}',
        "sendto" => '\u{E724}',
        "windows.modernshare" => '\u{E72D}',
        "windows.share" => '\u{E716}',
        "previousversions" => '\u{E81C}',
        "pintohome" | "pintostartscreen" | "taskbarpin" => '\u{E718}',
        "unpinfromhome" | "taskbarunpin" => '\u{E77A}',
        "pintohomefile" => '\u{E734}',
        "rotate90" | "rotate270" => '\u{E7AD}',
        "setdesktopwallpaper" => '\u{E91B}',
        "runas" | "runasuser" => '\u{E7EF}',
        "new" => '\u{E710}',
        _ => return None,
    })
}

struct Knows {
    shell: IContextMenu,
    /// The picture of Preview, when it opens what the menu is about.
    preview: Option<Option<HBITMAP>>,
}

impl Guide for Knows {
    fn glyph(&self, id: u32, label: &str) -> Option<char> {
        // Windows 10 does not give the name of these two.
        glyph_of(&verb_of(&self.shell, id)).or_else(|| match label {
            "Send to" | "Enviar a" => glyph_of("sendto"),
            "New" | "Nuevo" => glyph_of("new"),
            _ => None,
        })
    }

    fn label(&self, id: u32) -> Option<&'static str> {
        const WINDOWS_TERMINAL: &str = "{9F156763-7844-4DC4-B2B1-901F640F5155}";
        (verb_of(&self.shell, id).eq_ignore_ascii_case(WINDOWS_TERMINAL)).then(|| tr("Open in Windows Terminal", "Abrir en Windows Terminal"))
    }

    fn complete(&self, id: u32, menu: &mut Flyout) {
        // Windows only shows the first few it knows, and Preview may be left out.
        if let Some(picture) = self.preview.filter(|_| verb_of(&self.shell, id) == "openas" && !menu.has("Preview")) {
            let pixels = picture.and_then(|p| gfx::pixels_from_hbitmap(&gfx::wic_factory().ok()?, p).ok()).map(Rc::new);
            menu.add_first(Item { picture: pixels, ..Item::new(Kind::Command(PREVIEW), "Preview") });
        }
    }
}

fn track(hwnd: HWND, shell: &IContextMenu, menu: &Menu, at: POINT, preview: Option<Option<HBITMAP>>, intercept: &dyn Fn(&str) -> bool) -> Choice {
    OPEN.set(Some(shell.clone()));
    let id = menu.popup_with(hwnd, at.x, at.y, TPM_LEFTALIGN, Rc::new(Knows { shell: shell.clone(), preview }));
    OPEN.set(None);
    if id == 0 {
        return Choice::None;
    }
    if id >= OWN_IDS {
        return Choice::Own(id);
    }
    let index = (id - FIRST) as usize;
    unsafe {
        let verb = verb_of(shell, id);
        if verb == "rename" {
            return Choice::Rename;
        }
        if intercept(&verb) {
            return Choice::Done;
        }
        if let Err(e) = invoke(hwnd, shell, PCSTR(index as *const u8), PCWSTR(index as *const u16), Some(at)) {
            log!("menu command {index}: {e}");
        }
    }
    Choice::Done
}

/// Offers Preview below what a double click does. Returns its picture, which has to last as long as the menu.
fn add_preview(menu: &Menu) -> Option<HBITMAP> {
    let side = unsafe { GetSystemMetrics(SM_CXMENUCHECK) }.max(16);
    let picture = preview::program().and_then(|p| program_picture(&p, side).inspect_err(|e| log!("menu: {e}")).ok());
    let mut text: Vec<u16> = tr("Open in Preview", "Abrir en Preview").encode_utf16().chain([0]).collect();
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_ID | MIIM_STRING,
        wID: PREVIEW,
        dwTypeData: PWSTR(text.as_mut_ptr()),
        ..Default::default()
    };
    if let Some(picture) = picture {
        info.fMask |= MIIM_BITMAP;
        info.hbmpItem = picture;
    }
    unsafe {
        let first = GetMenuDefaultItem(menu.handle(), 1, Default::default());
        let at = if first == u32::MAX { 0 } else { first + 1 };
        if let Err(e) = InsertMenuItemW(menu.handle(), at, true, &info) {
            log!("menu: {e}");
        }
    }
    picture
}

/// The icon of a program as menus want it.
fn program_picture(program: &Path, side: i32) -> Result<HBITMAP> {
    let wic = gfx::wic_factory()?;
    let item: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(&HSTRING::from(program), None)? };
    let pixels = gfx::shell_image(&wic, &item, side as u32, true)?;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: pixels.width as i32,
            biHeight: -(pixels.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(pixels.data.as_ptr(), bits.cast(), pixels.data.len());
        Ok(bitmap)
    }
}

/// An option of a component in the menu of some items.
pub struct Own {
    pub id: u32,
    pub label: &'static str,
    pub glyph: char,
    /// Those of Windows that it takes the place of, by their names.
    pub instead_of: &'static [&'static str],
}

fn add_own(menu: &Menu, shell: &IContextMenu, own: &Own) {
    let mut text: Vec<u16> = own.label.encode_utf16().chain([0]).collect();
    let info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_ID | MIIM_STRING | MIIM_DATA,
        wID: own.id,
        dwTypeData: PWSTR(text.as_mut_ptr()),
        dwItemData: symbol(own.glyph),
        ..Default::default()
    };
    unsafe {
        let mut place = None;
        for at in (0..menu.count()).rev() {
            let verb = verb_of(shell, GetMenuItemID(menu.handle(), at as i32));
            if own.instead_of.iter().any(|name| verb.eq_ignore_ascii_case(name)) && RemoveMenu(menu.handle(), at, MF_BYPOSITION).is_ok() {
                place = Some(at);
            }
        }
        // Without one, at the end of the first group: that of what opens it.
        let is_line = |at: &u32| GetMenuState(menu.handle(), *at, MF_BYPOSITION) & MF_SEPARATOR.0 != 0;
        let place = place.or_else(|| (0..menu.count()).find(is_line)).unwrap_or(menu.count());
        if let Err(e) = InsertMenuItemW(menu.handle(), place, true, &info) {
            log!("menu: {e}");
        }
    }
}

/// Menu of the given items. `intercept` receives the name of the chosen command, and returns true when it has
/// taken care of it: opening a folder must not start File Explorer.
pub fn for_items(hwnd: HWND, pidls: &[Pidl], at: POINT, intercept: &dyn Fn(&str) -> bool) -> Choice {
    for_items_with(hwnd, pidls, at, None, intercept)
}

/// The same with one more option, which comes back as [`Choice::Own`].
pub fn for_items_with(hwnd: HWND, pidls: &[Pidl], at: POINT, own: Option<Own>, intercept: &dyn Fn(&str) -> bool) -> Choice {
    let show = || -> Result<Choice> {
        let shell: IContextMenu = ui_object(pidls)?;
        let menu = Menu::new();
        let mut flags = CMF_NORMAL | CMF_CANRENAME;
        if key_down(VK_SHIFT.0) {
            flags |= CMF_EXTENDEDVERBS;
        }
        unsafe { shell.QueryContextMenu(menu.handle(), 0, FIRST, OWN_IDS - 1, flags).ok()? };
        if let Some(own) = &own {
            add_own(&menu, &shell, own);
        }
        let files: Vec<PathBuf> = pidls.iter().filter_map(|p| p.path().map(Into::into)).collect();
        let picture = (files.len() == pidls.len() && preview::can(&files)).then(|| add_preview(&menu));
        let choice = track(hwnd, &shell, &menu, at, picture, &|verb| set_wallpaper(verb, &files) || open_for_the_store(hwnd, verb, &files) || intercept(verb));
        if let Some(Some(picture)) = picture {
            let _ = unsafe { DeleteObject(picture.into()) };
        }
        Ok(match choice {
            Choice::Own(PREVIEW) => {
                preview::open(&files);
                Choice::Done
            }
            other => other,
        })
    };
    show().unwrap_or_else(|e| {
        log!("item menu: {e}");
        Choice::None
    })
}

/// Puts a picture on the desktop when that is the command. Windows asks Explorer for it, which is not there.
fn set_wallpaper(verb: &str, files: &[PathBuf]) -> bool {
    let Some(file) = files.first() else { return false };
    if !verb.eq_ignore_ascii_case("setdesktopwallpaper") || process::explorer_is_shell() {
        return false;
    }
    if let Err(e) = wallpapers::choose(file) {
        log!("wallpaper: {e}");
    }
    true
}

/// The same for opening files with an application of the Store.
fn open_for_the_store(hwnd: HWND, verb: &str, files: &[PathBuf]) -> bool {
    let ours = verb.eq_ignore_ascii_case("open") && !files.is_empty() && files.iter().all(|f| process::is_for_the_store(f));
    ours && process::open_documents(hwnd, files).is_empty()
}

fn background(hwnd: HWND, folder: &IShellFolder) -> Result<IContextMenu> {
    unsafe { folder.CreateViewObject(hwnd) }
}

/// Menu of the empty space in a folder. `before` and `after` add Velora's entries around the shell's.
pub fn for_background(
    hwnd: HWND,
    folder: &IShellFolder,
    at: POINT,
    before: impl FnOnce(&Menu),
    after: impl FnOnce(&Menu),
) -> Choice {
    let show = || -> Result<Choice> {
        let shell = background(hwnd, folder)?;
        let menu = Menu::new();
        before(&menu);
        menu.separator();
        // A double click does nothing here.
        unsafe { shell.QueryContextMenu(menu.handle(), menu.count(), FIRST, OWN_IDS - 1, CMF_NORMAL | CMF_NODEFAULT).ok()? };
        menu.separator();
        after(&menu);
        Ok(track(hwnd, &shell, &menu, at, None, &|_| false))
    };
    show().unwrap_or_else(|e| {
        log!("background menu: {e}");
        Choice::None
    })
}

/// Runs a named verb such as "delete" or "copy" on the items.
pub fn run_verb(hwnd: HWND, pidls: &[Pidl], verb: &str) {
    if !pidls.is_empty() {
        run_named(hwnd, ui_object(pidls), verb);
    }
}

/// Runs a named verb such as "paste" on the folder itself.
pub fn run_folder_verb(hwnd: HWND, folder: &IShellFolder, verb: &str) {
    run_named(hwnd, background(hwnd, folder), verb);
}

fn run_named(hwnd: HWND, shell: Result<IContextMenu>, verb: &str) {
    let run = || -> Result<()> {
        let shell = shell?;
        let menu = Menu::new();
        let (ansi, wide) = (format!("{verb}\0"), HSTRING::from(verb));
        unsafe {
            shell.QueryContextMenu(menu.handle(), 0, FIRST, OWN_IDS - 1, CMF_NORMAL).ok()?;
            invoke(hwnd, &shell, PCSTR(ansi.as_ptr()), PCWSTR(wide.as_ptr()), None)
        }
    };
    if let Err(e) = run() {
        log!("verb {verb}: {e}");
    }
}

/// What a double-click does.
pub fn open(hwnd: HWND, pidls: &[Pidl]) {
    // PDFs and pictures have a program here.
    let files: Option<Vec<std::path::PathBuf>> = pidls.iter().map(|p| p.path().map(Into::into)).collect();
    if files.is_some_and(|f| crate::preview::takes(&f) && crate::preview::open(&f)) {
        return;
    }
    let path = |p: &Pidl| p.path().map(PathBuf::from);
    let others = process::open_documents(hwnd, &pidls.iter().filter_map(path).collect::<Vec<_>>());
    let rest: Vec<Pidl> = pidls.iter().filter(|p| path(p).is_none_or(|f| others.contains(&f))).cloned().collect();
    if rest.is_empty() {
        return;
    }
    let run = || -> Result<()> {
        let shell: IContextMenu = ui_object(&rest)?;
        let menu = Menu::new();
        unsafe {
            shell.QueryContextMenu(menu.handle(), 0, FIRST, OWN_IDS - 1, CMF_DEFAULTONLY).ok()?;
            let id = GetMenuDefaultItem(menu.handle(), 0, Default::default());
            if id == u32::MAX {
                return Ok(());
            }
            let index = (id - FIRST) as usize;
            invoke(hwnd, &shell, PCSTR(index as *const u8), PCWSTR(index as *const u16), None)
        }
    };
    if let Err(e) = run() {
        log!("open: {e}");
    }
}

/// Screen position for a menu opened with the keyboard, or `None` when `l` already holds one.
pub fn keyboard_position(l: LPARAM) -> bool {
    l == lparam_from(-1, -1) || l.0 == -1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows gives this name to it, whatever its language, and Velora answers to it.
    #[test]
    #[ignore = "asks the shell, and changes the wallpaper of a development build"]
    fn a_picture_can_be_put_on_the_desktop() {
        use windows::Win32::System::Ole::OleInitialize;
        use windows::Win32::UI::WindowsAndMessaging::GetMenuItemCount;
        unsafe { OleInitialize(None) }.unwrap();
        let file = std::env::temp_dir().join(format!("velora-wall-{}.jpg", std::process::id()));
        let wic = gfx::wic_factory().unwrap();
        std::fs::write(&file, gfx::jpg(&wic, &gfx::Pixels { width: 8, height: 8, data: vec![90; 256] }, 0.9).unwrap()).unwrap();
        let shell: IContextMenu = ui_object(&[Pidl::parse(&file.to_string_lossy()).unwrap()]).unwrap();
        let menu = Menu::new();
        unsafe { shell.QueryContextMenu(menu.handle(), 0, FIRST, OWN_IDS - 1, CMF_NORMAL).ok().unwrap() };
        let verbs: Vec<String> = (0..unsafe { GetMenuItemCount(Some(menu.handle())) }).map(|i| verb_of(&shell, unsafe { GetMenuItemID(menu.handle(), i) })).collect();
        let verb = verbs.iter().find(|v| v.eq_ignore_ascii_case("setdesktopwallpaper")).unwrap_or_else(|| panic!("{verbs:?}"));
        let before = crate::config::Config::load().desktop.wallpaper;
        assert!(set_wallpaper(verb, std::slice::from_ref(&file)) || process::explorer_is_shell());
        let now = crate::config::Config::load().desktop.wallpaper;
        crate::config::set("desktop.wallpaper", before.into());
        assert!(now.contains("velora-wall-") && std::path::Path::new(&now).exists(), "{now}");
        assert!(wallpapers::remove(std::path::Path::new(&now)));
        std::fs::remove_file(file).unwrap();
        assert!(!set_wallpaper("open", &[]));
    }
}
