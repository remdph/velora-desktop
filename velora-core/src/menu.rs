//! Popup menus, made as those of Windows and shown as Velora's.

use crate::backdrop;
use crate::flyout::Place;
use crate::gfx::Gfx;
use crate::mirror::{self, Guide, Nobody};
use crate::theme::{Surface, Theme};
use std::cell::RefCell;
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCSTR, Result, w};

/// Draws the menus of Windows itself in dark or light mode: they are the ones shown if Velora's cannot be.
///
/// Windows has no documented API for this; these uxtheme ordinals are what File Explorer itself uses.
fn set_dark(dark: bool) {
    const SET_PREFERRED_APP_MODE: usize = 135;
    const FLUSH_MENU_THEMES: usize = 136;
    const FORCE_DARK: i32 = 2;
    const FORCE_LIGHT: i32 = 3;
    unsafe {
        let Ok(uxtheme) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        if let Some(set) = GetProcAddress(uxtheme, PCSTR(SET_PREFERRED_APP_MODE as *const u8)) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            set(if dark { FORCE_DARK } else { FORCE_LIGHT });
        }
        if let Some(flush) = GetProcAddress(uxtheme, PCSTR(FLUSH_MENU_THEMES as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

thread_local! {
    /// How menus look here, once it is known.
    static THEME: RefCell<Option<Theme>> = const { RefCell::new(None) };
    /// What draws them, which takes a moment to be made.
    static GFX: RefCell<Option<Rc<Gfx>>> = const { RefCell::new(None) };
}

/// Makes menus look like a theme. Call at startup and whenever it changes.
pub fn follow(theme: &Theme) {
    set_dark(theme.dark);
    THEME.set(Some(theme.clone()));
}

pub struct Menu(HMENU);

impl Default for Menu {
    fn default() -> Self {
        Self::new()
    }
}

impl Menu {
    pub fn new() -> Self {
        Self(unsafe { CreatePopupMenu() }.unwrap_or_default())
    }

    pub fn handle(&self) -> HMENU {
        self.0
    }

    pub fn count(&self) -> u32 {
        unsafe { GetMenuItemCount(Some(self.0)) }.max(0) as u32
    }

    pub fn item(&self, id: u32, text: &str) -> &Self {
        self.append(MF_STRING, id, text)
    }

    pub fn item_if(&self, enabled: bool, id: u32, text: &str) -> &Self {
        self.append(if enabled { MF_STRING } else { MF_GRAYED }, id, text)
    }

    pub fn check(&self, checked: bool, id: u32, text: &str) -> &Self {
        self.append(if checked { MF_CHECKED } else { MF_STRING }, id, text)
    }

    /// Like [`Menu::check`], optionally starting a new column.
    pub fn check_in_column(&self, checked: bool, new_column: bool, id: u32, text: &str) -> &Self {
        let mark = if checked { MF_CHECKED } else { MF_STRING };
        self.append(if new_column { mark | MF_MENUBARBREAK } else { mark }, id, text)
    }

    fn append(&self, flags: MENU_ITEM_FLAGS, id: u32, text: &str) -> &Self {
        let _ = unsafe { AppendMenuW(self.0, flags, id as usize, &HSTRING::from(text)) };
        self
    }

    pub fn separator(&self) -> &Self {
        let _ = unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, None) };
        self
    }

    /// The symbol of the last option.
    pub fn glyph(&self, glyph: char) -> &Self {
        let info = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_DATA, dwItemData: mirror::symbol(glyph), ..Default::default() };
        let _ = unsafe { SetMenuItemInfoW(self.0, self.count().saturating_sub(1), true, &info) };
        self
    }

    /// The submenu is destroyed together with this menu.
    pub fn submenu(&self, text: &str, menu: Menu) -> &Self {
        let _ = unsafe { AppendMenuW(self.0, MF_POPUP, menu.0.0 as usize, &HSTRING::from(text)) };
        std::mem::forget(menu);
        self
    }

    /// Shows the menu and returns the chosen id, or 0. Runs a nested message loop.
    pub fn popup(&self, owner: HWND, x: i32, y: i32, align: TRACK_POPUP_MENU_FLAGS) -> u32 {
        self.popup_with(owner, x, y, align, Rc::new(Nobody))
    }

    /// The same, with someone who knows more about its options.
    pub fn popup_with(&self, owner: HWND, x: i32, y: i32, align: TRACK_POPUP_MENU_FLAGS, guide: Rc<dyn Guide>) -> u32 {
        match self.show(owner, POINT { x, y }, align, &guide) {
            Ok(id) => id.unwrap_or(0),
            Err(e) => {
                crate::log!("menu: {e}");
                GFX.set(None);
                self.popup_native(owner, x, y, align)
            }
        }
    }

    fn show(&self, owner: HWND, at: POINT, align: TRACK_POPUP_MENU_FLAGS, guide: &Rc<dyn Guide>) -> Result<Option<u32>> {
        let theme = THEME.with_borrow(|t| t.clone()).unwrap_or_else(|| Theme::load(Surface::App));
        let gfx = match GFX.with_borrow(|g| g.clone()) {
            Some(gfx) => gfx,
            None => {
                let gfx = Rc::new(Gfx::new()?);
                GFX.set(Some(gfx.clone()));
                gfx
            }
        };
        let holds = |m: &&backdrop::Monitor| (m.rect.left..m.rect.right).contains(&at.x) && (m.rect.top..m.rect.bottom).contains(&at.y);
        let monitors = backdrop::monitors();
        let monitor = monitors.iter().find(holds).or(monitors.first()).ok_or_else(windows::core::Error::empty)?;
        let place = if align.contains(TPM_BOTTOMALIGN) { Place::Above } else { Place::Pointer };
        mirror::read(owner, self.0, 0, guide).show_at(at, place, &gfx, &theme, monitor)
    }

    fn popup_native(&self, owner: HWND, x: i32, y: i32, align: TRACK_POPUP_MENU_FLAGS) -> u32 {
        unsafe {
            // It may be a window inside another, and only the outer one comes to the front.
            let front = GetAncestor(owner, GA_ROOT);
            let before = GetForegroundWindow();
            // Without this the menu does not close when clicking elsewhere.
            let _ = SetForegroundWindow(front);
            let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | align;
            let id = TrackPopupMenuEx(self.0, flags.0, x, y, owner, None);
            let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
            // The user goes back to the window they were working in.
            if before != front && !before.is_invalid() && GetForegroundWindow() == front {
                let _ = SetForegroundWindow(before);
            }
            id.0 as u32
        }
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.0) };
    }
}
