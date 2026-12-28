//! OLE drop target for windows that show shell items. The shell does the actual copying and moving.

// COM defines these signatures and guarantees that the pointers are valid.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::win::ThreadBound;
use std::cell::RefCell;
use std::rc::Weak;
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDropTargetHelper};
use windows::core::{Ref, Result, implement};

/// A place inside a window that can receive a drop. The number is private to the window.
pub type Spot = u64;

pub trait DropHost {
    fn hwnd(&self) -> HWND;
    /// What is under a screen position.
    fn spot_at(&self, screen: POINT) -> Option<Spot>;
    /// The shell's drop target for a spot, or `None` when the window handles it in [`DropHost::drop_here`].
    fn target(&self, spot: Spot) -> Option<IDropTarget>;
    fn highlight(&self, spot: Option<Spot>);
    /// Whether the window itself accepts what is being dragged, for example to rearrange its own items.
    fn accepts(&self, _spot: Spot) -> bool {
        false
    }
    /// What the mouse says while the window accepts it.
    fn effect(&self) -> DROPEFFECT {
        DROPEFFECT_MOVE
    }
    fn drop_here(&self, _spot: Spot, _screen: POINT) {}
    /// Something begins to be dragged over the window.
    fn entering(&self, _data: &IDataObject) {}
    /// Called while hovering, to scroll near the edges.
    fn hovering(&self, _screen: POINT) {}
    /// Called after the shell received a drop.
    fn dropped(&self) {}
}

struct Session {
    data: IDataObject,
    spot: Option<Spot>,
    inner: Option<IDropTarget>,
}

struct State {
    host: Weak<dyn DropHost>,
    helper: Option<IDropTargetHelper>,
    session: RefCell<Option<Session>>,
}

#[implement(IDropTarget, Agile = false)]
pub struct DropTarget(ThreadBound<State>);

fn point(p: &POINTL) -> POINT {
    POINT { x: p.x, y: p.y }
}

impl DropTarget {
    pub fn new(host: Weak<dyn DropHost>) -> Self {
        let helper = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
        Self(ThreadBound::new(State { host, helper, session: RefCell::default() }))
    }
}

impl State {
    /// Points the session at whatever is under the cursor and returns the resulting effect.
    unsafe fn hover(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
        unsafe {
            let Some(host) = self.host.upgrade() else { return DROPEFFECT_NONE };
            host.hovering(point(pt));
            let spot = host.spot_at(point(pt));
            let mut session = self.session.borrow_mut();
            let Some(session) = session.as_mut() else { return DROPEFFECT_NONE };
            let mut effect = allowed;
            if session.spot != spot {
                if let Some(old) = session.inner.take() {
                    let _ = old.DragLeave();
                }
                session.spot = spot;
                session.inner = spot.and_then(|s| host.target(s));
                if let Some(inner) = &session.inner {
                    let _ = inner.DragEnter(&session.data, keys, *pt, &mut effect);
                }
            } else if let Some(inner) = &session.inner {
                let _ = inner.DragOver(keys, *pt, &mut effect);
            }
            let effect = match (&session.inner, spot) {
                (Some(_), _) => effect,
                (None, Some(spot)) if host.accepts(spot) => host.effect(),
                _ => DROPEFFECT_NONE,
            };
            host.highlight(spot.filter(|_| effect != DROPEFFECT_NONE));
            effect
        }
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe {
            let data = data.ok()?.clone();
            if let Some(host) = self.0.host.upgrade() {
                host.entering(&data);
            }
            // No spot yet, so that the first hover enters whatever is there.
            self.0.session.replace(Some(Session { data: data.clone(), spot: None, inner: None }));
            *effect = self.0.hover(keys, pt, *effect);
            if let (Some(helper), Some(host)) = (&self.0.helper, self.0.host.upgrade()) {
                let _ = helper.DragEnter(host.hwnd(), &data, &point(pt), *effect);
            }
            Ok(())
        }
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *effect = self.0.hover(keys, pt, *effect);
            if let Some(helper) = &self.0.helper {
                let _ = helper.DragOver(&point(pt), *effect);
            }
            Ok(())
        }
    }

    fn DragLeave(&self) -> Result<()> {
        unsafe {
            if let Some(helper) = &self.0.helper {
                let _ = helper.DragLeave();
            }
            if let Some(inner) = self.0.session.take().and_then(|s| s.inner) {
                let _ = inner.DragLeave();
            }
            if let Some(host) = self.0.host.upgrade() {
                host.highlight(None);
            }
            Ok(())
        }
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe {
            let data = data.ok()?.clone();
            let allowed = *effect;
            let _ = self.0.hover(keys, pt, allowed);
            if let Some(helper) = &self.0.helper {
                let _ = helper.Drop(&data, &point(pt), allowed);
            }
            let Some(session) = self.0.session.take() else { return Ok(()) };
            let Some(host) = self.0.host.upgrade() else { return Ok(()) };
            host.highlight(None);
            match (session.inner, session.spot) {
                (Some(inner), _) => {
                    inner.Drop(&data, keys, *pt, effect)?;
                    host.dropped();
                }
                (None, Some(spot)) if host.accepts(spot) => {
                    host.drop_here(spot, point(pt));
                    // Nothing was moved as far as the source is concerned.
                    *effect = DROPEFFECT_NONE;
                }
                _ => *effect = DROPEFFECT_NONE,
            }
            Ok(())
        }
    }
}
