//! Reads a menu of Windows with all that programs put in it, to show it as one of Velora's.
//!
//! Windows keeps being the one that makes it: the options, what they do and their submenus are its own. Only what is
//! seen changes, so whatever a program adds to the menus of Windows is here too.

use crate::flyout::{Flyout, Item, Kind, Later};
use crate::gfx::{self, Pixels};
use crate::win::from_wide;
use std::ffi::c_void;
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PWSTR;

/// Goes with the symbol of an option in the data of a menu of ours. No address begins like this.
const SYMBOL: usize = 0x5645_4C4F << 32;

pub fn symbol(glyph: char) -> usize {
    SYMBOL | glyph as usize
}

fn symbol_in(data: usize) -> Option<char> {
    (data & !0xFFFF_FFFF == SYMBOL).then(|| char::from_u32(data as u32)).flatten()
}

/// Knows more about the options of a menu than Windows tells.
pub trait Guide {
    /// The symbol of an option that comes without a picture.
    fn glyph(&self, _id: u32, _label: &str) -> Option<char> {
        None
    }

    /// Another name for an option, when its own could be taken for one of Velora's.
    fn label(&self, _id: u32) -> Option<&'static str> {
        None
    }

    /// Adds what is missing in the submenu of an option.
    fn complete(&self, _id: u32, _menu: &mut Flyout) {}
}

/// For menus that say everything themselves.
pub struct Nobody;

impl Guide for Nobody {}

/// The name of an option, its shortcut and the letter that chooses it.
fn parts(text: &str) -> (String, String, Option<char>) {
    let (name, hint) = text.split_once('\t').unwrap_or((text, ""));
    let mut label = String::new();
    let mut key = None;
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '&' {
            label.push(c);
        } else if let Some(next) = chars.next() {
            if next != '&' && key.is_none() {
                key = next.to_lowercase().next();
            }
            label.push(next);
        }
    }
    (label.trim().to_owned(), hint.trim().to_owned(), key)
}

/// `owner` is the window that would show it, which fills in the menus of others when they are opened.
pub fn read(owner: HWND, menu: HMENU, position: u32, guide: &Rc<dyn Guide>) -> Flyout {
    let mut out = Flyout::compact();
    unsafe { SendMessageW(owner, WM_INITMENUPOPUP, Some(WPARAM(menu.0 as usize)), Some(LPARAM(position as isize))) };
    let wic = gfx::wic_factory().ok();
    for i in 0..unsafe { GetMenuItemCount(Some(menu)) }.max(0) as u32 {
        let mut text = [0u16; 512];
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP | MIIM_CHECKMARKS | MIIM_DATA,
            dwTypeData: PWSTR(text.as_mut_ptr()),
            cch: text.len() as u32 - 1,
            ..Default::default()
        };
        if unsafe { GetMenuItemInfoW(menu, i, true, &mut info) }.is_err() {
            continue;
        }
        if info.fType.contains(MFT_SEPARATOR) {
            out.separator();
            continue;
        }
        let (label, hint, key) = parts(&from_wide(&text));
        let own = info.fType.contains(MFT_OWNERDRAW);
        if label.is_empty() && !own {
            continue;
        }
        let id = info.wID;
        let kind = if info.hSubMenu.is_invalid() {
            Kind::Command(id)
        } else {
            let (inner, guide) = (info.hSubMenu, guide.clone());
            // Many are only filled when somebody looks, and some take their time.
            Kind::Later(Later(Rc::new(move || {
                let mut menu = read(owner, inner, i, &guide);
                guide.complete(id, &mut menu);
                menu
            })))
        };
        let state = info.fState;
        let mut item = Item {
            hint,
            key,
            enabled: (state & (MFS_DISABLED | MFS_GRAYED)).0 == 0,
            checked: (state & MFS_CHECKED).0 != 0,
            strong: (state & MFS_DEFAULT).0 != 0,
            ..Item::new(kind, guide.label(id).unwrap_or(&label))
        };
        if own {
            item.drawn = drawn(owner, menu, &info, None).map(Rc::new);
            if item.drawn.is_none() {
                continue;
            }
        } else {
            item.glyph = symbol_in(info.dwItemData).or_else(|| guide.glyph(id, &label));
            if item.glyph.is_none() {
                item.picture = picture(owner, menu, &info, wic.as_ref()).map(Rc::new);
            }
        }
        out.add(item);
    }
    out.tidy();
    out
}

fn picture(owner: HWND, menu: HMENU, info: &MENUITEMINFOW, wic: Option<&IWICImagingFactory>) -> Option<Pixels> {
    let given = [info.hbmpItem, if (info.fState & MFS_CHECKED).0 != 0 { info.hbmpChecked } else { info.hbmpUnchecked }];
    if info.hbmpItem == HBMMENU_CALLBACK {
        let side = unsafe { GetSystemMetrics(SM_CXSMICON) };
        return drawn(owner, menu, info, Some((side, side)));
    }
    // The first ones are symbols that only make sense in the menu of a window.
    let real = given.into_iter().find(|b| !(0..=12).contains(&(b.0 as isize)))?;
    gfx::pixels_from_hbitmap(wic?, real).ok().filter(|p| p.width > 0 && p.width <= 256 && p.height <= 256)
}

/// Asks the program to draw an option, or only its picture when it has a size.
fn drawn(owner: HWND, menu: HMENU, info: &MENUITEMINFOW, size: Option<(i32, i32)>) -> Option<Pixels> {
    unsafe {
        let mut measure = MEASUREITEMSTRUCT { CtlType: ODT_MENU, itemID: info.wID, itemData: info.dwItemData, ..Default::default() };
        SendMessageW(owner, WM_MEASUREITEM, Some(WPARAM(0)), Some(LPARAM((&raw mut measure) as isize)));
        let (w, h) = size.unwrap_or((measure.itemWidth as i32, measure.itemHeight as i32));
        if !(1..=1200).contains(&w) || !(1..=300).contains(&h) {
            return None;
        }
        let header = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let format = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let dc = CreateCompatibleDC(None);
        // Once on black and once on white: the difference is what can be seen through.
        let on = |paper: u8| -> Option<Vec<u8>> {
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &format, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let before = SelectObject(dc, bitmap.into());
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (w * h * 4) as usize);
            pixels.fill(paper);
            let draw = DRAWITEMSTRUCT {
                CtlType: ODT_MENU,
                itemID: info.wID,
                itemAction: ODA_DRAWENTIRE,
                hwndItem: HWND(menu.0),
                hDC: dc,
                rcItem: RECT { left: 0, top: 0, right: w, bottom: h },
                itemData: info.dwItemData,
                ..Default::default()
            };
            SendMessageW(owner, WM_DRAWITEM, Some(WPARAM(0)), Some(LPARAM((&raw const draw) as isize)));
            let _ = GdiFlush();
            let out = pixels.to_vec();
            SelectObject(dc, before);
            let _ = DeleteObject(bitmap.into());
            Some(out)
        };
        let both = on(0).zip(on(255));
        let _ = DeleteDC(dc);
        let (black, white) = both?;
        Some(Pixels { width: w as u32, height: h as u32, data: see_through(&black, &white) })
    }
}

/// What was drawn, from how it looks on black and on white.
fn see_through(black: &[u8], white: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(black.len());
    for (b, w) in black.as_chunks::<4>().0.iter().zip(white.as_chunks::<4>().0) {
        let through = (0..3).map(|i| w[i].saturating_sub(b[i])).max().unwrap_or(0);
        let alpha = 255 - through;
        out.extend([b[0].min(alpha), b[1].min(alpha), b[2].min(alpha), alpha]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::Menu;

    fn plain(text: &str) -> (String, String, Option<char>) {
        parts(text)
    }

    #[test]
    fn names_lose_their_marks() {
        assert_eq!(plain("Open wit&h"), ("Open with".into(), "".into(), Some('h')));
        assert_eq!(plain("Copy\tCtrl+C"), ("Copy".into(), "Ctrl+C".into(), None));
        assert_eq!(plain("Salt && pepper &One"), ("Salt & pepper One".into(), "".into(), Some('o')));
        assert_eq!(plain("&"), ("".into(), "".into(), None));
    }

    #[test]
    fn symbols_are_told_from_the_data_of_others() {
        assert_eq!(symbol_in(symbol('\u{E8A9}')), Some('\u{E8A9}'));
        assert_eq!(symbol_in(0x0000_027C_ACCE_1F40), None);
        assert_eq!(symbol_in(0), None);
    }

    #[test]
    fn what_is_seen_through_is_worked_out() {
        // Nothing drawn, solid red, and white at half.
        let black = [0, 0, 0, 0, 0, 0, 255, 0, 128, 128, 128, 0];
        let white = [255, 255, 255, 0, 0, 0, 255, 0, 255, 255, 255, 0];
        assert_eq!(see_through(&black, &white), [0, 0, 0, 0, 0, 0, 255, 255, 128, 128, 128, 128]);
    }

    #[test]
    fn a_menu_comes_whole() {
        let inner = Menu::new();
        inner.check(true, 11, "Big").check(false, 12, "Small");
        let menu = Menu::new();
        menu.item(1, "&Open\tEnter").separator().separator().submenu("View", inner).glyph('\u{E8A9}').item_if(false, 2, "Paste").separator();
        let nobody: Rc<dyn Guide> = Rc::new(Nobody);
        let read = read(HWND::default(), menu.handle(), 0, &nobody);
        let mut wanted = Flyout::new();
        wanted.add(Item { hint: "Enter".into(), ..Item::new(Kind::Command(1), "Open") });
        wanted.separator();
        assert!(read.starts_with(&wanted));
        let view = read.inside("View").unwrap();
        assert!(view.has("Big") && view.has("Small"));
        assert_eq!(read.count(), 4);
    }
}
