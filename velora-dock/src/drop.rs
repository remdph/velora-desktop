//! Dropping things on the dock: programs are pinned, files open with an application, move into a folder or go
//! to the Recycle Bin, and folders join the right side.

use crate::dock::{Dock, Target};
use crate::icons::RECYCLE_BIN;
use std::cell::RefCell;
use std::rc::Weak;
use velora_core::shell::{self, Pidl};
use velora_core::win::{ThreadBound, from_wide};
use windows::Win32::Foundation::{POINT, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result, implement};

struct Session {
    data: IDataObject,
    files: Vec<String>,
    /// Set while hovering the Recycle Bin or a folder, which implement dropping themselves.
    inner: Option<(Target, IDropTarget)>,
}

struct State {
    dock: Weak<Dock>,
    session: RefCell<Option<Session>>,
}

#[implement(IDropTarget, Agile = false)]
pub struct DropTarget(ThreadBound<State>);

enum Action {
    Nothing,
    Pin(usize),
    OpenWith(u32),
    AddFolders,
    /// The Recycle Bin or a folder.
    Into(Target),
}

fn files_in(data: &IDataObject) -> Vec<String> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else { return Vec::new() };
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let files = (0..count)
            .map(|i| {
                let mut path = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                DragQueryFileW(drop, i, Some(&mut path));
                from_wide(&path)
            })
            .collect();
        ReleaseStgMedium(&mut medium);
        files
    }
}

fn pinnable(file: &str) -> bool {
    let file = file.to_lowercase();
    file.ends_with(".exe") || file.ends_with(".lnk")
}

fn shell_target(dock: &Dock, target: Target) -> Result<IDropTarget> {
    let name = match target {
        Target::Folder(id) => dock.folder_path(id).unwrap_or_default(),
        _ => RECYCLE_BIN.to_owned(),
    };
    shell::drop_target(&Pidl::parse(&name)?)
}

impl DropTarget {
    pub fn new(dock: Weak<Dock>) -> Self {
        Self(ThreadBound::new(State { dock, session: RefCell::default() }))
    }
}

impl State {
    fn action(&self, at: POINT) -> Action {
        let (Some(dock), session) = (self.dock.upgrade(), self.session.borrow()) else { return Action::Nothing };
        let Some(session) = session.as_ref() else { return Action::Nothing };
        match dock.target_at(at) {
            Some(target @ (Target::RecycleBin | Target::Folder(_))) => Action::Into(target),
            _ if session.files.is_empty() => Action::Nothing,
            _ if session.files.iter().all(|f| pinnable(f)) => Action::Pin(dock.gap_at(at)),
            Some(Target::App(id)) if dock.accepts_files(id) => Action::OpenWith(id),
            _ if session.files.iter().all(|f| std::path::Path::new(f).is_dir()) => Action::AddFolders,
            _ => Action::Nothing,
        }
    }

    unsafe fn hover(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
        unsafe {
            let Some(dock) = self.dock.upgrade() else { return DROPEFFECT_NONE };
            let action = self.action(POINT { x: pt.x, y: pt.y });
            let mut session = self.session.borrow_mut();
            let Some(session) = session.as_mut() else { return DROPEFFECT_NONE };
            let into = match action {
                Action::Into(target) => Some(target),
                _ => None,
            };
            if let Some((_, old)) = session.inner.take_if(|(target, _)| Some(*target) != into) {
                let _ = old.DragLeave();
            }
            match action {
                Action::Nothing => {
                    dock.show_drop(None, None);
                    DROPEFFECT_NONE
                }
                Action::Pin(index) => {
                    dock.show_drop(Some(index), None);
                    // Whichever the source permits; the file itself is never moved.
                    if allowed.contains(DROPEFFECT_LINK) { DROPEFFECT_LINK } else { allowed & DROPEFFECT_COPY }
                }
                Action::OpenWith(id) => {
                    dock.show_drop(None, Some(Target::App(id)));
                    if allowed.contains(DROPEFFECT_COPY) { DROPEFFECT_COPY } else { allowed & DROPEFFECT_LINK }
                }
                Action::AddFolders => {
                    dock.show_drop(None, Some(Target::Background));
                    if allowed.contains(DROPEFFECT_LINK) { DROPEFFECT_LINK } else { allowed & DROPEFFECT_COPY }
                }
                Action::Into(target) => {
                    dock.show_drop(None, Some(target));
                    let mut effect = allowed;
                    let result = match &session.inner {
                        Some((_, inner)) => inner.DragOver(keys, *pt, &mut effect),
                        None => shell_target(&dock, target).and_then(|inner| {
                            let entered = inner.DragEnter(&session.data, keys, *pt, &mut effect);
                            session.inner = Some((target, inner));
                            entered
                        }),
                    };
                    if result.is_ok() { effect } else { DROPEFFECT_NONE }
                }
            }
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
        let data = data.ok()?.clone();
        self.0.session.replace(Some(Session { files: files_in(&data), data, inner: None }));
        unsafe { *effect = self.0.hover(keys, pt, *effect) };
        Ok(())
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe { *effect = self.0.hover(keys, pt, *effect) };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if let Some((_, inner)) = self.0.session.take().and_then(|s| s.inner) {
            let _ = unsafe { inner.DragLeave() };
        }
        if let Some(dock) = self.0.dock.upgrade() {
            dock.show_drop(None, None);
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let action = self.0.action(POINT { x: pt.x, y: pt.y });
        let session = self.0.session.take();
        let (Some(dock), Some(session)) = (self.0.dock.upgrade(), session) else { return Ok(()) };
        dock.show_drop(None, None);
        unsafe {
            match action {
                Action::Into(_) => {
                    if let Some((_, inner)) = session.inner {
                        inner.Drop(data.ok()?, keys, *pt, effect)?;
                    }
                    dock.refresh_recycle_bin();
                    return Ok(());
                }
                Action::Pin(index) => dock.pin(&session.files, index),
                Action::OpenWith(id) => dock.launch_with(id, &session.files),
                Action::AddFolders => dock.add_folders(&session.files),
                Action::Nothing => {}
            }
            // Tells the source that nothing was moved, so it keeps its files.
            *effect = DROPEFFECT_NONE;
        }
        Ok(())
    }
}
