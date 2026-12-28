//! Small floating windows in the look of the menus: the controls of a recording, the count down, and the results.

use crate::editor::View;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::gfx::{Surface, rect};
use velora_core::log;
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::ui::{Event, Fonts, Ui};
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Capture.Card");

pub struct Glass {
    pub hwnd: HWND,
    pub view: Rc<View>,
    surface: Surface,
    applied: Applied,
    _material: Material,
    fonts: Fonts,
    pub s: f32,
    size: Cell<(f32, f32)>,
    pointer: Cell<(f32, f32)>,
    active: Cell<Option<u64>>,
    /// Where it was taken by its background, to move it.
    held: Cell<Option<(f32, f32)>>,
}

/// What a window shows and does. The same code paints and answers to the mouse.
pub trait Part {
    fn glass(&self) -> &Glass;
    fn content(&self, ui: &Ui);
    fn timer(&self, _id: usize) {}
    /// Whether the pointer is over it.
    fn hovered(&self, _on: bool) {}
    fn moves(&self) -> bool {
        false
    }
}

thread_local!(static PARTS: RefCell<Vec<Rc<dyn Part>>> = const { RefCell::new(Vec::new()) });

fn part(hwnd: HWND) -> Option<Rc<dyn Part>> {
    PARTS.with_borrow(|p| p.iter().find(|p| p.glass().hwnd == hwnd).cloned())
}

/// Keeps a window out of pictures and videos of the screen.
pub fn keep_out(hwnd: HWND) {
    // To be able to look at them while they are made.
    if cfg!(debug_assertions) && std::env::var_os("VELORA_SEEN").is_some() {
        return;
    }
    if let Err(e) = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) } {
        log!("keep out of captures: {e}");
    }
}

impl Glass {
    /// Not on screen until it is shown.
    pub fn new(view: &Rc<View>, title: &str, area: RECT, s: f32) -> Result<Self> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, title, ex, WS_POPUP, area, None)?;
        keep_out(hwnd);
        let (w, h) = (width(&area) as f32, height(&area) as f32);
        let material = Material::new(hwnd);
        let applied = material.apply(&view.theme, &view.theme.menu.material, Shape::Floating(view.theme.menu.radius), s);
        material.resize(w, h);
        Ok(Self {
            hwnd,
            surface: Surface::new(&view.gfx, hwnd, w as u32, h as u32, true)?,
            fonts: Fonts::new(&view.gfx, &view.theme, s)?,
            view: view.clone(),
            applied,
            _material: material,
            s,
            size: Cell::new((w, h)),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            held: Cell::default(),
        })
    }

    pub fn size(&self) -> (f32, f32) {
        self.size.get()
    }

    pub fn repaint(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn pass(&self, part: &dyn Part, event: Event, canvas: Option<&velora_core::gfx::Canvas>) {
        let (w, h) = self.size.get();
        part.content(&Ui {
            gfx: &self.view.gfx,
            t: &self.view.theme,
            fonts: &self.fonts,
            s: self.s,
            canvas,
            pointer: self.pointer.get(),
            event,
            active: &self.active,
            clip: rect(0.0, 0.0, w, h),
        });
    }
}

/// Puts a window on screen.
pub fn show(part: Rc<dyn Part>) {
    let glass = part.glass();
    let hwnd = glass.hwnd;
    paint(&part);
    PARTS.with_borrow_mut(|p| p.push(part.clone()));
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
}

pub fn close(hwnd: HWND) {
    // Out of the list first: closing it sends messages.
    let part = PARTS.with_borrow_mut(|p| p.iter().position(|p| p.glass().hwnd == hwnd).map(|i| p.remove(i)));
    let _ = unsafe { DestroyWindow(hwnd) };
    drop(part);
}

fn paint(part: &Rc<dyn Part>) {
    let glass = part.glass();
    let (w, h) = glass.size.get();
    let drawn = glass.surface.draw(|c| {
        glass.applied.draw(c, w, h);
        glass.pass(&**part, Event::None, Some(c));
        Ok(())
    });
    if let Err(e) = drawn {
        log!("card: {e}");
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(part) = part(hwnd) else { return unsafe { DefWindowProcW(hwnd, msg, w, l) } };
    let glass = part.glass();
    let at = |l| {
        let p = point_from(l);
        glass.pointer.set((p.x as f32, p.y as f32));
    };
    match msg {
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(hwnd), None) };
            paint(&part);
        }
        WM_NCACTIVATE => return material::stay_active(hwnd, l),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            at(l);
            let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = unsafe { TrackMouseEvent(&mut track) };
            part.hovered(true);
            if let Some((x, y)) = glass.held.get() {
                let to = cursor();
                let _ = unsafe { SetWindowPos(hwnd, None, to.x - x as i32, to.y - y as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
            } else if glass.active.get().is_some() {
                glass.pass(&*part, Event::Drag, None);
            }
            glass.repaint();
        }
        WM_MOUSELEAVE => {
            glass.pointer.set((-1.0, -1.0));
            part.hovered(false);
            glass.repaint();
        }
        WM_LBUTTONDOWN => {
            at(l);
            unsafe { SetCapture(hwnd) };
            glass.pass(&*part, Event::Press, None);
            if glass.active.get().is_none() && part.moves() {
                glass.held.set(Some(glass.pointer.get()));
            }
            glass.repaint();
        }
        WM_LBUTTONUP => {
            at(l);
            let _ = unsafe { ReleaseCapture() };
            if glass.held.take().is_none() {
                glass.pass(&*part, Event::Release, None);
            }
            glass.active.set(None);
            glass.repaint();
        }
        WM_TIMER => part.timer(w.0),
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}
