//! What is done with files: opening them, saving them, taking things to the clipboard and bringing them back.

use crate::bars::{fact_name, stained};
use crate::cards::Card;
use crate::geometry::Affine;
use crate::marks::Form;
use crate::orders::Side;
use crate::output::{self, Kind as Target, Spec};
use crate::pdf::{About, Entry, Pdf, Refusal, Touch};
use crate::picture::{self, Format};
use crate::sheet::{BLANK, Leaf, Page};
use crate::skin::Skin;
use crate::store::Store;
use crate::tone::{self, Histogram};
use crate::view::Zoom;
use crate::window::{Kind, Source, Window, copy_text, counted, open_elsewhere, title};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use velora_core::gfx::{self, Bitmap, Pixels};
use velora_core::i18n::tr;
use velora_core::win::take_pwstr;
use velora_core::{clipboard, log, openers};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR, Result};

/// What was going to be done when it turned out that something was not saved.
#[derive(Clone, Debug)]
pub enum After {
    Close,
    Open(PathBuf),
}

struct Opened {
    sizes: Vec<(f32, f32)>,
    labels: Vec<Option<String>>,
    outline: Vec<Entry>,
    about: About,
}

fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

impl Window {
    // Opening.

    pub fn load(&self, files: Vec<PathBuf>) {
        let Some(first) = files.first() else { return };
        self.trouble.borrow_mut().clear();
        if picture::is_picture(first) {
            let (pictures, others): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| picture::is_picture(f));
            open_elsewhere(&others);
            return self.load_pictures(pictures);
        }
        open_elsewhere(&files[1..]);
        self.load_pdf(first.clone(), None);
    }

    pub fn load_pdf(&self, path: PathBuf, password: Option<String>) {
        let from = path.clone();
        let again = password.is_some();
        let known = password.clone();
        self.engine.run(
            move |books| -> std::result::Result<Opened, (Option<Refusal>, String)> {
                let data = std::fs::read(&from).map_err(|e| (None, e.to_string().split(" (os error").next().unwrap_or_default().to_owned()))?;
                let pdf = Pdf::open(Arc::new(data), password.as_deref()).map_err(|e| (Some(e), String::new()))?;
                let opened = Opened { sizes: pdf.sizes(), labels: pdf.labels(), outline: pdf.outline(), about: pdf.about() };
                books.open.insert(0, pdf);
                Ok(opened)
            },
            move |w: &Self, opened| match opened {
                Ok(o) => {
                    w.password.replace(known);
                    w.opened(path, o);
                }
                Err((Some(Refusal::Password), _)) => w.show_password(path, again),
                Err((refusal, why)) => {
                    let text = match refusal {
                        Some(Refusal::Damaged) => tr("It is not a PDF, or it is damaged.", "No es un PDF o está dañado.").to_owned(),
                        Some(_) => tr("The PDF engine is missing: velora-pdfium.dll.", "Falta el motor de PDF: velora-pdfium.dll.").to_owned(),
                        None => why,
                    };
                    w.trouble.borrow_mut().insert(BLANK, text);
                    w.invalidate();
                }
            },
        );
    }

    fn forget(&self) {
        self.clear();
        self.contents.borrow_mut().clear();
        self.trouble.borrow_mut().clear();
        self.outline.borrow_mut().clear();
        self.labels.borrow_mut().clear();
        self.facts.borrow_mut().clear();
        self.picked.borrow_mut().clear();
        self.playing.replace(None);
        self.histograms.borrow_mut().clear();
        self.found.replace(Default::default());
        self.forget_asked();
        if let Some(skin) = self.skin() {
            self.stage.forget_all(&skin.gfx);
        }
    }

    fn opened(&self, path: PathBuf, o: Opened) {
        self.forget();
        let pages = o.sizes.iter().enumerate().map(|(i, s)| Page::new(i as u32, Leaf { source: 0, index: i as u32 }, *s, false)).collect();
        self.story.borrow_mut().start(pages);
        self.sources.replace(vec![Source { path: path.clone(), kind: Kind::Pdf }]);
        self.outline.replace(o.outline);
        self.labels.replace(o.labels);
        self.about.replace(o.about);
        let options = self.options.borrow().clone();
        let count = self.story.borrow().count();
        self.side.set(match options.side.as_str() {
            "hidden" => Side::Hidden,
            "outline" if !self.outline.borrow().is_empty() => Side::Outline,
            "auto" if count < 2 => Side::Hidden,
            _ => Side::Thumbs,
        });
        self.begin(&path);
        let left = self.store.borrow().place(&path).page;
        if options.remember && left > 0 && left < count {
            self.stage.go(&self.pages(), left, None, false);
            self.follow_side();
        }
    }

    fn begin(&self, path: &Path) {
        self.sign(path);
        self.stamp.set(modified(path));
        title(self.hwnd, &path.file_name().unwrap_or_default().to_string_lossy());
        unsafe { SHAddToRecentDocs(SHARD_PATHW.0 as u32, Some(HSTRING::from(path).as_ptr().cast())) };
        self.arrange();
        self.first_zoom();
        self.read_facts();
        self.invalidate();
    }

    fn load_pictures(&self, files: Vec<PathBuf>) {
        self.engine.aside(
            true,
            move || files.into_iter().map(|f| { let s = picture::shape(&f).map_err(|e| picture::trouble(&e)); (f, s) }).collect::<Vec<_>>(),
            |w: &Self, shapes| {
                w.forget();
                let (mut sources, mut pages) = (Vec::new(), Vec::new());
                for (path, shape) in shapes {
                    match shape {
                        Ok(shape) => {
                            let source = sources.len() as u32;
                            // One that moves is seen moving, not in pieces.
                            let count = if shape.moves { 1 } else { shape.sizes.len() };
                            pages.extend((0..count).map(|i| Page::new(0, Leaf { source, index: i as u32 }, shape.sizes[i], true)));
                            sources.push(Source { path, kind: Kind::Picture(shape) });
                        }
                        Err(e) => {
                            log!("{}: {e}", path.display());
                            w.trouble.borrow_mut().insert(BLANK, format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()));
                        }
                    }
                }
                pages.iter_mut().enumerate().for_each(|(i, p)| p.id = i as u32);
                let (count, first) = (pages.len(), sources.first().map(|s| s.path.clone()));
                let moves = matches!(sources.first(), Some(Source { kind: Kind::Picture(s), .. }) if s.moves);
                w.story.borrow_mut().start(pages);
                w.sources.replace(sources);
                let Some(first) = first else { return w.invalidate() };
                w.trouble.borrow_mut().remove(&BLANK);
                w.side.set(if count > 1 && w.options.borrow().side != "hidden" { Side::Thumbs } else { Side::Hidden });
                w.stage.mode.set(crate::view::Mode::Single);
                w.begin(&first);
                w.neighbours.set(count);
                if count == 1 && w.options.borrow().folder {
                    w.look_around(first.clone());
                }
                if moves {
                    w.engine.aside(true, move || picture::moving(&first, None), |w: &Self, frames| match frames {
                        Ok(frames) => w.play(frames.into_iter().map(|(p, ms)| (Arc::new(p), ms)).collect()),
                        Err(e) => log!("gif: {e}"),
                    });
                }
            },
        );
    }

    /// The other pictures of the folder, in the order that is seen in Files.
    fn look_around(&self, path: PathBuf) {
        let from = path.clone();
        self.engine.aside(
            false,
            move || {
                let mut all: Vec<PathBuf> = std::fs::read_dir(from.parent().unwrap_or(Path::new("."))).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| picture::is_picture(p)).collect();
                all.sort_by(|a, b| by_name(a, b));
                all
            },
            move |w: &Self, all| {
                if w.file().as_ref() == Some(&path) {
                    w.neighbours.set(all.len());
                    w.siblings.replace(all);
                    w.invalidate();
                }
            },
        );
    }

    pub fn next_picture(&self, by: isize) {
        let next = {
            let siblings = self.siblings.borrow();
            let Some(at) = self.file().and_then(|f| siblings.iter().position(|s| *s == f)) else { return };
            siblings[(at as isize + by).rem_euclid(siblings.len() as isize) as usize].clone()
        };
        if Some(&next) != self.file().as_ref() {
            self.leave_for(After::Open(next));
        }
    }

    /// Does something that would lose the changes, once the user has said what to do with them.
    pub fn leave_for(&self, after: After) {
        if self.is_changed() {
            self.after.replace(Some(after));
            return self.show_leaving();
        }
        self.go_on(after);
    }

    pub fn go_on(&self, after: After) {
        match after {
            After::Close => self.leave(),
            After::Open(path) => {
                let zoomed = matches!(self.stage.wish.get(), Zoom::Fit);
                self.load(vec![path]);
                if zoomed {
                    self.stage.wish.set(Zoom::Fit);
                }
            }
        }
    }

    /// Comes back to the window: maybe the file is not what it was.
    pub fn look_at_file(&self) {
        let Some(path) = self.file() else { return };
        let now = modified(&path);
        if now.is_none() || self.stamp.get() == now || self.stamp.get().is_none() || self.busy.borrow().is_some() || self.sources.borrow().len() > 1 {
            return;
        }
        self.stamp.set(now);
        if self.is_changed() {
            return log!("{} was changed by another program, and here too", path.display());
        }
        if self.is_pdf() { self.open_again(path) } else { self.load(vec![path]) }
    }

    /// Reads the document as it is in its file now, and stays at the same page.
    fn open_again(&self, path: PathBuf) {
        let current = self.stage.current();
        Store::change(|s| s.place_mut(&path).page = current);
        self.store.borrow_mut().place_mut(&path).page = current;
        let password = self.password.borrow().clone();
        self.load_pdf(path, password);
    }

    fn hides_something(&self) -> bool {
        self.pages().iter().any(|p| self.marks(p).iter().any(|m| m.form == Form::Redact))
    }

    pub fn ask_open(&self) {
        let files = ask_files(self.hwnd, true).unwrap_or_default();
        if files.is_empty() {
            return;
        }
        if self.is_empty() { self.load(files) } else { open_elsewhere(&files) }
    }

    // Saving.

    pub fn changed_pages(&self) -> Vec<usize> {
        self.story.borrow().changed_pages()
    }

    pub fn is_changed(&self) -> bool {
        // In a window of pictures, taking one out or moving it does not change any file.
        if self.is_pdf() { self.story.borrow().is_changed() } else { !self.changed_pages().is_empty() }
    }

    /// Everything that is needed to make a page somewhere else.
    pub fn spec(&self, page: &Page) -> Spec {
        let file = page.picture.then(|| self.sources.borrow().get(page.leaf.source as usize).map(|s| s.path.clone())).flatten();
        let base = page.picture.then(|| self.stage.picture(page.leaf).map(|p| p.pixels.clone())).flatten();
        Spec { page: page.clone(), marks: page.marks.as_ref().map(|m| (**m).clone()), file, base }
    }

    fn specs(&self) -> Vec<Spec> {
        self.pages().iter().map(|p| self.spec(p)).collect()
    }

    fn work_on(&self, what: &'static str) {
        self.busy.replace(Some(what));
        self.invalidate();
    }

    /// Saves over the file it came from. `sure` when the user has been told already what will be lost.
    pub fn save(&self, sure: bool) {
        self.end_typing();
        let Some(path) = self.file() else { return };
        if self.is_pdf() {
            if !sure && self.warn_before_saving() {
                return;
            }
            return self.save_pdf(path, false);
        }
        // Each picture goes to its own file.
        let pages = self.pages();
        let changed = self.changed_pages();
        let mut jobs = Vec::new();
        for source in changed.iter().map(|i| pages[*i].leaf.source).collect::<std::collections::BTreeSet<_>>() {
            let (file, frames, dpi) = {
                let sources = self.sources.borrow();
                let Some(s) = sources.get(source as usize) else { continue };
                let Kind::Picture(shape) = &s.kind else { continue };
                (s.path.clone(), shape.sizes.len(), shape.dpi.0)
            };
            let own: Vec<Spec> = pages.iter().filter(|p| p.leaf.source == source).map(|p| self.spec(p)).collect();
            match Format::of(&file).filter(|f| f.is_there()) {
                Some(f) if frames == 1 || f == Format::Tiff && own.len() == frames => jobs.push((file, f, own, dpi)),
                // It cannot be written as it was.
                _ => return self.save_as(),
            }
        }
        if jobs.is_empty() {
            return;
        }
        let quality = self.options.borrow().quality / 100.0;
        let state = self.story.borrow().now().clone();
        let leaves: Vec<Leaf> = changed.iter().map(|i| pages[*i].leaf).collect();
        self.stage.pinned.borrow_mut().extend(leaves);
        self.keep_state(state);
        self.work_on(tr("Saving…", "Guardando…"));
        self.engine.run(
            move |books| -> std::result::Result<(), String> {
                for (file, format, specs, dpi) in jobs {
                    let made = specs.iter().map(|s| output::page(books, s, 96.0)).collect::<std::result::Result<Vec<_>, _>>()?;
                    let data = picture::encode(&made, format, quality, dpi, Some(&file)).map_err(|e| picture::trouble(&e))?;
                    output::put(&file, &data)?;
                }
                Ok(())
            },
            |w: &Self, done| w.saved(done, None),
        );
    }

    fn save_pdf(&self, path: PathBuf, moves: bool) {
        let specs = self.specs();
        let state = self.story.borrow().now().clone();
        self.keep_state(state);
        self.work_on(tr("Saving…", "Guardando…"));
        let to = path.clone();
        self.engine.run(move |books| output::document(books, &specs, Some(0)).and_then(|data| output::put(&to, &data)), move |w: &Self, done| w.saved(done, moves.then_some(path)));
    }

    /// After saving, with the new place of the file if it has one.
    fn saved(&self, done: std::result::Result<(), String>, moved: Option<PathBuf>) {
        self.busy.replace(None);
        let state = self.state_kept();
        match done {
            Ok(()) => {
                if let Some(path) = moved {
                    if let Some(s) = self.sources.borrow_mut().get_mut(0) {
                        s.path = path.clone();
                    }
                    self.sign(&path);
                    title(self.hwnd, &path.file_name().unwrap_or_default().to_string_lossy());
                }
                if let Some(state) = state {
                    self.story.borrow_mut().saved_as(state);
                }
                self.stamp.set(self.file().and_then(|f| modified(&f)));
                self.read_facts();
                let after = self.after.take();
                if let Some(after) = after.filter(|_| !self.is_changed()) {
                    return self.go_on(after);
                }
                // What was hidden is still in the document that was opened: it is let go of.
                if self.is_pdf() && self.hides_something() && !self.is_changed()
                    && let Some(path) = self.file()
                {
                    self.open_again(path);
                }
            }
            Err(e) => {
                self.after.replace(None);
                self.show_message(tr("It could not be saved", "No se pudo guardar"), &e);
            }
        }
        self.invalidate();
    }

    pub fn save_as(&self) {
        let Some(path) = self.file() else { return };
        if self.is_pdf() {
            let Some(to) = ask_place(self.hwnd, &path, &[Target::Pdf], 0) else { return };
            return self.save_pdf(to, true);
        }
        let index = self.stage.current();
        let Some(page) = self.page(index) else { return };
        let kinds: Vec<Target> = picture::FORMATS.into_iter().filter(|f| f.is_there()).map(Target::Picture).collect();
        let own = Format::of(&path).and_then(|f| kinds.iter().position(|k| *k == Target::Picture(f))).unwrap_or(1);
        let Some(to) = ask_place(self.hwnd, &path, &kinds, own) else { return };
        let Some(format) = Format::of(&to) else { return };
        let (spec, quality) = (self.spec(&page), self.options.borrow().quality / 100.0);
        self.stage.pinned.borrow_mut().insert(page.leaf);
        let state = self.story.borrow().now().clone();
        self.keep_state(state);
        self.work_on(tr("Saving…", "Guardando…"));
        let (place, source) = (to.clone(), page.leaf.source as usize);
        self.engine.run(
            move |books| output::export(books, &[spec], None, Target::Picture(format), quality, 96.0, &place).map(|_| ()),
            move |w: &Self, done| {
                if done.is_ok()
                    && let Some(s) = w.sources.borrow_mut().get_mut(source)
                {
                    s.path = to.clone();
                }
                w.sign(&to);
                title(w.hwnd, &to.file_name().unwrap_or_default().to_string_lossy());
                w.saved(done, None);
            },
        );
    }

    /// The chosen pages in a PDF of their own.
    pub fn extract(&self) {
        let Some(path) = self.file() else { return };
        let targets = self.target_pages();
        let pages = self.pages();
        let specs: Vec<Spec> = targets.iter().map(|i| self.spec(&pages[*i])).collect();
        let name = format!("{} ({})", path.file_stem().unwrap_or_default().to_string_lossy(), targets.iter().map(|i| (i + 1).to_string()).take(4).collect::<Vec<_>>().join(", "));
        let Some(to) = ask_place(self.hwnd, &path.with_file_name(format!("{name}.pdf")), &[Target::Pdf], 0) else { return };
        self.work_on(tr("Saving…", "Guardando…"));
        self.engine.run(move |books| output::document(books, &specs, None).and_then(|d| output::put(&to, &d)), |w: &Self, done| w.exported(done));
    }

    pub fn export(&self, kind: Target, quality: f32, dpi: f32, all: bool) {
        let Some(path) = self.file() else { return };
        let pages = self.pages();
        let specs: Vec<Spec> = if all { self.specs() } else { self.target_pages().iter().map(|i| self.spec(&pages[*i])).collect() };
        let main = (self.is_pdf() && all && kind == Target::Pdf).then_some(0);
        let Some(to) = ask_place(self.hwnd, &path.with_extension(kind.extension()), &[kind], 0) else { return };
        self.work_on(tr("Exporting…", "Exportando…"));
        self.engine.run(move |books| output::export(books, &specs, main, kind, quality, dpi, &to).map(|_| ()), |w: &Self, done| w.exported(done));
    }

    fn exported(&self, done: std::result::Result<(), String>) {
        self.busy.replace(None);
        if let Err(e) = done {
            self.show_message(tr("It could not be exported", "No se pudo exportar"), &e);
        }
        self.invalidate();
    }

    pub fn print(&self) {
        let count = self.story.borrow().count();
        let Some(to) = output::ask_printer(self.hwnd, count, self.stage.current()) else { return };
        let (specs, name) = (self.specs(), self.file().and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default());
        self.work_on(tr("Printing…", "Imprimiendo…"));
        self.engine.run(
            move |books| output::print(books, &specs, to, &name),
            |w: &Self, done| {
                w.busy.replace(None);
                if let Err(e) = done {
                    w.show_message(tr("It could not be printed", "No se pudo imprimir"), &e);
                }
                w.invalidate();
            },
        );
    }

    // Pages of other files.

    pub fn ask_insert(&self) {
        let at = self.target_pages().last().map_or(0, |i| i + 1);
        if let Some(files) = ask_files(self.hwnd, true) {
            self.insert_files(files, at);
        }
    }

    pub fn insert_files(&self, files: Vec<PathBuf>, at: usize) {
        let first = self.sources.borrow().len() as u32;
        // Their places are taken now: the work ends later.
        {
            let mut sources = self.sources.borrow_mut();
            sources.extend(files.iter().map(|f| Source { path: f.clone(), kind: Kind::Pdf }));
        }
        self.engine.run(
            move |books| {
                let mut out = Vec::new();
                for (i, path) in files.into_iter().enumerate() {
                    let source = first + i as u32;
                    if picture::is_picture(&path) {
                        out.push((source, picture::shape(&path).map(|s| (Some(s.clone()), s.sizes)).map_err(|e| picture::trouble(&e))));
                        continue;
                    }
                    let opened = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|d| {
                        Pdf::open(Arc::new(d), None).map_err(|e| match e {
                            Refusal::Password => tr("It has a password.", "Tiene contraseña.").to_owned(),
                            _ => tr("It is not a PDF, or it is damaged.", "No es un PDF o está dañado.").to_owned(),
                        })
                    });
                    out.push((source, opened.map(|pdf| {
                        let sizes = pdf.sizes();
                        books.open.insert(source, pdf);
                        (None, sizes)
                    })));
                }
                out
            },
            move |w: &Self, found| {
                let mut new = Vec::new();
                for (source, result) in found {
                    match result {
                        Ok((shape, sizes)) => {
                            let picture = shape.is_some();
                            if let (Some(shape), Some(s)) = (shape, w.sources.borrow_mut().get_mut(source as usize)) {
                                s.kind = Kind::Picture(shape);
                            }
                            for (i, size) in sizes.into_iter().enumerate() {
                                let id = w.story.borrow_mut().new_id();
                                // A picture goes on a page of its shape, no larger than a sheet of paper.
                                let size = if picture {
                                    let k = (842.0 / size.0.max(size.1)).min(0.75);
                                    (size.0 * k, size.1 * k)
                                } else {
                                    size
                                };
                                new.push(Rc::new(Page::new(id, Leaf { source, index: i as u32 }, size, picture)));
                            }
                        }
                        Err(e) => {
                            let name = w.sources.borrow().get(source as usize).map(|s| s.path.file_name().unwrap_or_default().to_string_lossy().into_owned()).unwrap_or_default();
                            w.show_message(tr("It could not be inserted", "No se pudo insertar"), &format!("{name}: {e}"));
                        }
                    }
                }
                if new.is_empty() {
                    return;
                }
                let ids = new.iter().map(|p| p.id).collect();
                w.story.borrow_mut().change(tr("the insertion", "la inserción"), false, |s| {
                    let at = at.min(s.pages.len());
                    s.pages.splice(at..at, new);
                });
                w.picked.replace(ids);
                w.go(at, None, false);
            },
        );
    }

    // The clipboard.

    pub fn copy(&self, cut: bool) {
        if let Some(leaf) = self.form_page().map(|p| p.leaf) {
            self.engine.run(
                move |b| {
                    let text = b.open.get(&leaf.source).map(|b| b.field_selection(leaf.index as usize)).unwrap_or_default();
                    if cut && !text.is_empty() && let Some(b) = b.open.get(&leaf.source) {
                        b.touch(leaf.index as usize, &Touch::Paste(String::new()));
                    }
                    text
                },
                |w: &Self, text| if !text.is_empty() { copy_text(w.hwnd, &text) },
            );
            return;
        }
        if let Some(text) = self.selected_text() {
            if self.is_pdf() && !self.about.borrow().may_copy {
                return self.show_message(tr("It cannot be copied", "No se puede copiar"), tr("Whoever made this document does not allow it.", "Quien hizo este documento no lo permite."));
            }
            return copy_text(self.hwnd, &text);
        }
        if let Some(mark) = self.chosen_mark() {
            if !mark.text.is_empty() {
                copy_text(self.hwnd, &mark.text);
            }
            self.kept.replace(Some(mark));
            if cut {
                self.run(crate::orders::Order::Delete);
            }
            return;
        }
        // A part of the page, or all of it, as a picture.
        let (index, area) = match self.area.get() {
            Some((i, r)) => (i, Some(r)),
            None => (self.stage.current(), None),
        };
        let Some(page) = self.page(index) else { return };
        let mut spec = self.spec(&page);
        if let Some(r) = area {
            spec.page.cut(&r);
        }
        let hwnd = self.hwnd.0 as isize;
        self.engine.run(
            move |books| output::page(books, &spec, 200.0).and_then(|p| picture::encode(std::slice::from_ref(&p), Format::Png, 1.0, 96.0, None).map(|png| (p, png)).map_err(|e| e.message())),
            move |w: &Self, made| match made {
                Ok((p, png)) => {
                    if let Err(e) = clipboard::set_image(HWND(hwnd as *mut _), p.width, p.height, &p.data, &png) {
                        log!("copy: {e}");
                    }
                }
                Err(e) => w.show_message(tr("It could not be copied", "No se pudo copiar"), &e),
            },
        );
        if let (true, Some(r)) = (cut && page.picture, area) {
            self.clear_area(index, r);
        }
    }

    /// Leaves a hole in a picture.
    fn clear_area(&self, index: usize, area: gfx::RectF) {
        let Some(page) = self.page(index) else { return };
        let Some(pixels) = page.pixels.clone().or_else(|| self.stage.picture(page.leaf).map(|p| p.pixels.clone())) else { return };
        let r = page.seen().inverse().then(Affine::scale(pixels.width as f32 / page.size.0, pixels.height as f32 / page.size.1)).area(&area);
        let mut data = pixels.data.clone();
        let (left, right) = (r.left.round().clamp(0.0, pixels.width as f32) as usize * 4, r.right.round().clamp(0.0, pixels.width as f32) as usize * 4);
        let rows = data.chunks_exact_mut(pixels.width as usize * 4).skip(r.top.round().max(0.0) as usize).take((r.bottom.round() - r.top.round().max(0.0)).max(0.0) as usize);
        rows.for_each(|row| row[left..right].fill(0));
        let made = Arc::new(Pixels { width: pixels.width, height: pixels.height, data });
        self.story.borrow_mut().change_page(index, tr("the cut", "el corte"), false, |p| p.pixels = Some(made));
        self.area.set(None);
    }

    pub fn paste(&self) {
        let text = clipboard::text(self.hwnd);
        if let Some(leaf) = self.form_page().map(|p| p.leaf) {
            if let Some(text) = text {
                self.engine.run(move |b| b.open.get(&leaf.source).map(|b| b.touch(leaf.index as usize, &Touch::Paste(text))), |_: &Self, _| {});
            }
            return;
        }
        let index = self.stage.current();
        let kept = self.kept.borrow().clone();
        if let Some(mut mark) = kept.filter(|m| m.text.is_empty() || text.as_deref() == Some(&m.text)) {
            let by = 12.0 * self.unit();
            mark.shift(by, by);
            self.kept.replace(Some(mark.clone()));
            return self.add_mark(index, mark, true);
        }
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else { return };
        // Where the page is being looked at.
        let r = self.stage.room.get();
        let Some((page, at)) = self.base_at(((r.left + r.right) / 2.0 - 100.0 * self.s(), (r.top + r.bottom) / 2.0)) else { return };
        self.add_words(page, at);
        if let Some(t) = self.typing.borrow_mut().as_mut() {
            t.field.insert(&text);
        }
        self.write_down();
    }

    pub fn copy_file(&self) {
        let Some(path) = self.file() else { return };
        let run = || -> Result<()> {
            unsafe {
                let name: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0, 0]).collect();
                let header = size_of::<DROPFILES>();
                let memory = GlobalAlloc(GMEM_MOVEABLE, header + name.len() * 2)?;
                let to = GlobalLock(memory) as *mut u8;
                std::ptr::write_unaligned(to as *mut DROPFILES, DROPFILES { pFiles: header as u32, fWide: true.into(), ..Default::default() });
                std::ptr::copy_nonoverlapping(name.as_ptr().cast::<u8>(), to.add(header), name.len() * 2);
                let _ = GlobalUnlock(memory);
                OpenClipboard(Some(self.hwnd))?;
                let done = EmptyClipboard().and_then(|()| SetClipboardData(CF_HDROP.0 as u32, Some(windows::Win32::Foundation::HANDLE(memory.0))));
                let _ = CloseClipboard();
                done.map(|_| ())
            }
        };
        if let Err(e) = run() {
            log!("copy the file: {e}");
        }
    }

    pub fn trash(&self) {
        let Some(path) = self.file() else { return };
        openers::recycle(&path);
        if path.exists() {
            return;
        }
        if self.is_pdf() {
            return self.leave();
        }
        if self.story.borrow().count() > 1 {
            let current = self.stage.current();
            self.story.borrow_mut().forget_page(current);
            self.neighbours.set(self.story.borrow().count());
            return self.wake();
        }
        let next = {
            let mut siblings = self.siblings.borrow_mut();
            let at = siblings.iter().position(|s| *s == path);
            at.map(|i| siblings.remove(i));
            at.and_then(|i| siblings.get(i).or(siblings.last()).cloned())
        };
        match next {
            Some(next) => self.load(vec![next]),
            None => self.leave(),
        }
    }

    pub fn open_with(&self, path: &Path, which: usize) {
        if let Some(o) = openers::of(path).into_iter().nth(which)
            && let Err(e) = o.launch(path)
        {
            self.show_message(tr("It could not be opened", "No se pudo abrir"), &format!("{}: {}", o.name, e.message()));
        }
    }

    // What is known about it.

    pub fn bookmarks(&self) -> Vec<usize> {
        self.file().map(|f| self.store.borrow().place(&f).bookmarks).unwrap_or_default()
    }

    pub fn toggle_bookmark(&self, index: usize) {
        let Some(path) = self.file() else { return };
        let store = Store::change(|s| {
            let list = &mut s.place_mut(&path).bookmarks;
            match list.iter().position(|i| *i == index) {
                Some(at) => drop(list.remove(at)),
                None => {
                    list.push(index);
                    list.sort_unstable();
                }
            }
        });
        self.store.borrow_mut().places = store.places;
        self.invalidate();
    }

    pub fn read_facts(&self) {
        let Some(path) = self.file() else { return };
        let from = path.clone();
        self.engine.aside(
            false,
            move || {
                let data = std::fs::metadata(&from).ok();
                let mut out = vec![(tr("Name", "Nombre").to_owned(), from.file_name().unwrap_or_default().to_string_lossy().into_owned())];
                if let Some(d) = data {
                    out.push((tr("Size", "Tamaño").into(), picture::weight(d.len())));
                }
                out.push((tr("Where", "Ubicación").into(), from.parent().unwrap_or(Path::new("")).to_string_lossy().into_owned()));
                let facts = picture::facts(&from);
                if !facts.is_empty() {
                    out.push(Default::default());
                    out.extend(facts);
                }
                out
            },
            move |w: &Self, facts| {
                if w.file().as_ref() == Some(&path) {
                    w.facts.replace(facts);
                    w.invalidate();
                }
            },
        );
    }

    /// Names and values, for the panel of details.
    pub fn inspected(&self) -> Vec<(String, String)> {
        let mut out = self.facts.borrow().clone();
        if !self.is_pdf() {
            return out;
        }
        out.truncate(3);
        let about = self.about.borrow();
        out.push(Default::default());
        let count = self.story.borrow().count();
        out.push((tr("Document", "Documento").into(), format!("PDF {} · {}", about.version, counted(count, ("page", "página"), ("pages", "páginas")))));
        if let Some(p) = self.page(self.stage.current()) {
            let (w, h) = p.room();
            out.push((tr("Size of this page", "Tamaño de esta página").into(), format!("{:.1} × {:.1} cm", w / 72.0 * 2.54, h / 72.0 * 2.54)));
        }
        out.extend(about.facts.iter().map(|(t, v)| (fact_name(t).to_owned(), v.clone())));
        out.push(Default::default());
        let may = |b| if b { tr("Allowed", "Permitido") } else { tr("Not allowed", "No permitido") };
        out.push((tr("Password", "Contraseña").into(), if about.locked { tr("It has one", "Tiene") } else { tr("None", "Ninguna") }.into()));
        out.push((tr("Copying", "Copiar").into(), may(about.may_copy).into()));
        out.push((tr("Changing it", "Cambiarlo").into(), may(about.may_change).into()));
        if about.signed {
            out.push((tr("Signature", "Firma").into(), tr("It is signed. Saving changes will break the signature.", "Está firmado. Si guardas cambios, la firma dejará de valer.").into()));
        }
        out
    }

    pub fn histogram(&self, page: &Page) -> Option<Rc<Histogram>> {
        let pixels = page.pixels.clone().or_else(|| self.stage.picture(page.leaf).map(|p| p.pixels.clone()))?;
        let key = (page.leaf, Arc::as_ptr(&pixels) as usize);
        if let Some(h) = self.histograms.borrow().get(&key) {
            return Some(h.clone());
        }
        let made = Rc::new(tone::histogram(&pixels));
        self.histograms.borrow_mut().insert(key, made.clone());
        Some(made)
    }

    /// What is about to be erased, as something to paint.
    pub fn mask_bitmap(&self, skin: &Skin, page: &Page, mask: &Arc<Vec<bool>>) -> Option<Bitmap> {
        let key = Arc::as_ptr(mask) as usize;
        if let Some((k, b)) = &*self.stain.borrow()
            && *k == key
        {
            return Some(b.clone());
        }
        let pixels = page.pixels.clone().or_else(|| self.stage.picture(page.leaf).map(|p| p.pixels.clone()))?;
        let made = skin.gfx.bitmap(&stained(mask, pixels.width, pixels.height)).ok()?;
        self.stain.replace(Some((key, made.clone())));
        Some(made)
    }

    /// Things that cannot be undone after saving are said before.
    fn warn_before_saving(&self) -> bool {
        if self.hides_something() {
            self.card.replace(Some(Card::Sure {
                title: tr("Hide it for good?", "¿Ocultarlo para siempre?").into(),
                text: tr(
                    "The pages with something hidden will be saved as pictures. What is below cannot be recovered, not even here, and the rest of their text cannot be selected.",
                    "Las páginas con algo oculto se guardarán como imágenes. Lo que hay debajo no se podrá recuperar y el resto de su texto no se podrá seleccionar.",
                ).into(),
                accept: tr("Save", "Guardar").into(),
            }));
            return true;
        }
        if self.about.borrow().signed {
            self.card.replace(Some(Card::Sure {
                title: tr("This document is signed", "Este documento está firmado").into(),
                text: tr("If you save your changes, the signature will not be valid any more. You can save a copy instead.", "Si guardas los cambios, la firma dejará de ser válida. También puedes guardar una copia.").into(),
                accept: tr("Save anyway", "Guardar igualmente").into(),
            }));
            return true;
        }
        false
    }
}

/// As people order names: 2 before 10.
fn by_name(a: &Path, b: &Path) -> Ordering {
    let name = |p: &Path| HSTRING::from(p.file_name().unwrap_or_default());
    unsafe { StrCmpLogicalW(&name(a), &name(b)) }.cmp(&0)
}

/// Asks which files to open.
fn ask_files(owner: HWND, many: bool) -> Option<Vec<PathBuf>> {
    let run = || -> Result<Vec<PathBuf>> {
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let pictures = picture::EXTENSIONS.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
            let all = HSTRING::from(format!("*.pdf;{pictures}"));
            let (both, pdf, some) = (HSTRING::from(tr("PDFs and pictures", "PDF e imágenes")), HSTRING::from("PDF"), HSTRING::from(tr("Pictures", "Imágenes")));
            let (only, pictures) = (HSTRING::from("*.pdf"), HSTRING::from(pictures));
            let kind = |name: &HSTRING, spec: &HSTRING| COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) };
            dialog.SetFileTypes(&[kind(&both, &all), kind(&pdf, &only), kind(&some, &pictures)])?;
            if many {
                dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM)?;
            }
            dialog.Show(Some(owner))?;
            let list = dialog.GetResults()?;
            (0..list.GetCount()?).map(|i| Ok(PathBuf::from(take_pwstr(list.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?)))).collect()
        }
    };
    run().ok()
}

/// Asks where to save something, as one of some kinds.
fn ask_place(owner: HWND, suggested: &Path, kinds: &[Target], first: usize) -> Option<PathBuf> {
    let run = || -> Result<PathBuf> {
        unsafe {
            let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            let names: Vec<(HSTRING, HSTRING)> = kinds.iter().map(|k| (HSTRING::from(k.name()), HSTRING::from(if *k == Target::Picture(Format::Jpg) { "*.jpg;*.jpeg".to_owned() } else { format!("*.{}", k.extension()) }))).collect();
            let specs: Vec<COMDLG_FILTERSPEC> = names.iter().map(|(n, s)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) }).collect();
            dialog.SetFileTypes(&specs)?;
            dialog.SetFileTypeIndex(first as u32 + 1)?;
            dialog.SetDefaultExtension(&HSTRING::from(kinds[first].extension()))?;
            dialog.SetFileName(&HSTRING::from(suggested.file_stem().unwrap_or_default()))?;
            if let Some(folder) = suggested.parent()
                && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(folder), None)
            {
                let _ = dialog.SetFolder(&item);
            }
            dialog.Show(Some(owner))?;
            Ok(PathBuf::from(take_pwstr(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)))
        }
    };
    run().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_as_people_order_them() {
        let mut names = ["foto 10.jpg", "Foto 2.jpg", "foto 1.png", "árbol.jpg"].map(PathBuf::from);
        names.sort_by(|a, b| by_name(a, b));
        let names: Vec<_> = names.iter().map(|n| n.to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["árbol.jpg", "foto 1.png", "Foto 2.jpg", "foto 10.jpg"]);
    }
}
