//! What programs have told, in the panel of the clock: the last of each one, with the others behind it.

use crate::app;
use crate::panel::Pass;
use crate::tray::Balloon;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, channel};
use velora_core::gfx::{self, Bitmap, Font, Pixels, RectF, rect};
use velora_core::i18n::tr;
use velora_core::notices::{self, MINUTE, Notice};
use velora_core::shell::images::app_icon;
use velora_core::ui::{Align, id};
use velora_core::{log, process};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Programs that are seen before asking for the rest.
const FEW: usize = 3;

/// One of Windows, or one that a program told through its icon.
#[derive(Clone, PartialEq)]
pub enum Origin {
    Windows(u32),
    Icon(u64),
}

#[derive(Clone)]
pub struct Told {
    origin: Origin,
    /// What puts together those of a program.
    group: String,
    pub app: String,
    pub title: String,
    pub text: String,
    time: i64,
}

impl Told {
    pub fn says_the_same(&self, other: &Self) -> bool {
        (&self.group, &self.title, &self.text) == (&other.group, &other.title, &other.text)
    }
}

impl From<&Notice> for Told {
    fn from(n: &Notice) -> Self {
        Self { origin: Origin::Windows(n.id), group: n.aumid.clone(), app: n.app.clone(), title: n.title.clone(), text: n.text.clone(), time: n.time }
    }
}

impl From<&Balloon> for Told {
    fn from(b: &Balloon) -> Self {
        Self { origin: Origin::Icon(b.key), group: format!("icon:{}", b.app), app: b.app.clone(), title: b.title.clone(), text: b.text.clone(), time: b.time }
    }
}

/// One that has just arrived, with the icon of its program.
pub type Fresh = (Told, Option<Pixels>);

/// Has to be used in a thread where COM lives alone.
fn icon_of(wic: &IWICImagingFactory, aumid: &str) -> Option<Pixels> {
    app_icon(wic, &format!(r"shell:AppsFolder\{aumid}"), aumid, HWND::default(), 48).ok()
}

/// Waits for what programs tell through Windows. `message` arrives at `window` with each one, to be given to [`receive`].
pub fn watch(window: HWND, message: u32) {
    let window = window.0 as isize;
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        notices::watch(|fresh| {
            std::thread::spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                let wic = gfx::wic_factory().ok();
                for notice in &fresh {
                    let one: Box<Fresh> = Box::new((notice.into(), wic.as_ref().and_then(|w| icon_of(w, &notice.aumid))));
                    let given = LPARAM(Box::into_raw(one) as isize);
                    if unsafe { PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), given) }.is_err() {
                        drop(unsafe { Box::from_raw(given.0 as *mut Fresh) });
                    }
                }
            });
        });
    });
}

/// # Safety
/// `l` has to come from the message of [`watch`], and only once.
pub unsafe fn receive(l: LPARAM) -> Fresh {
    *unsafe { Box::from_raw(l.0 as *mut Fresh) }
}

/// Goes to the program that told it.
pub fn open(told: &Told) {
    match told.origin {
        Origin::Windows(_) => {
            process::open(None, &format!(r"shell:AppsFolder\{}", told.group), "");
        }
        Origin::Icon(key) => {
            if let Some(tray) = app::app().tray() {
                tray.balloon_clicked(key);
            }
        }
    }
    forget(std::slice::from_ref(told));
}

/// Takes them out of where they are kept. Returns those of Windows, which may still give them once more.
fn forget(these: &[Told]) -> Vec<u32> {
    let mut ids = Vec::new();
    for told in these {
        match told.origin {
            Origin::Windows(id) => ids.push(id),
            Origin::Icon(key) => {
                if let Some(tray) = app::app().tray() {
                    tray.balloons.borrow_mut().retain(|b| b.key != key);
                }
            }
        }
    }
    let gone = ids.clone();
    std::thread::spawn(move || {
        for id in ids {
            let _ = notices::remove(id).inspect_err(|e| log!("notices: {e}"));
        }
    });
    gone
}

type Icons = Vec<(String, Option<Pixels>)>;
type Answer = (Option<Vec<Notice>>, Icons);

#[derive(Default)]
pub struct Notices {
    /// `None` when Windows does not let them be seen.
    windows: RefCell<Option<Vec<Notice>>>,
    asked: RefCell<Option<Receiver<Answer>>>,
    icons: RefCell<HashMap<String, Option<Bitmap>>>,
    /// Removed here, although Windows may still give them once more.
    gone: RefCell<HashSet<u32>>,
    /// Programs whose notices are all seen.
    unfolded: RefCell<HashSet<String>>,
    all: Cell<bool>,
    font: OnceCell<Font>,
}

/// How long ago something was, in few words.
fn ago(time: i64, now: i64) -> String {
    let minutes = ((now - time) / MINUTE).max(0);
    match minutes {
        0 => tr("now", "ahora").to_owned(),
        1..60 => format!("{minutes} min"),
        60..1440 => format!("{} h", minutes / 60),
        1440..2880 => tr("yesterday", "ayer").to_owned(),
        _ => velora_core::i18n::counted((minutes / 1440) as u64, ("day", "día"), ("days", "días")),
    }
}

/// Those of each program together, by the last one of each. `all` comes with the last one first.
fn together(all: Vec<Told>) -> Vec<Vec<Told>> {
    let mut groups: Vec<Vec<Told>> = Vec::new();
    for told in all {
        match groups.iter_mut().find(|g| g[0].group == told.group) {
            Some(group) => group.push(told),
            None => groups.push(vec![told]),
        }
    }
    groups
}

impl Notices {
    pub fn new() -> Self {
        let notices = Self { windows: RefCell::new(Some(Vec::new())), ..Self::default() };
        notices.ask();
        notices
    }

    fn ask(&self) {
        if self.asked.borrow().is_some() {
            return;
        }
        let known: HashSet<String> = self.icons.borrow().keys().cloned().collect();
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let found = notices::read().inspect_err(|e| log!("notices: {e}")).unwrap_or_default();
            let mut icons = Icons::new();
            if let Ok(wic) = gfx::wic_factory() {
                for notice in found.iter().flatten() {
                    if !known.contains(&notice.aumid) && !icons.iter().any(|(k, _)| *k == notice.aumid) {
                        icons.push((notice.aumid.clone(), icon_of(&wic, &notice.aumid)));
                    }
                }
            }
            let _ = sender.send((found, icons));
        });
        self.asked.replace(Some(receiver));
    }

    /// There is a new one.
    pub fn hurry(&self) {
        self.asked.take();
        self.ask();
    }

    /// Returns whether anything changed.
    pub fn tick(&self, count: u32) -> bool {
        let answer = self.asked.borrow().as_ref().and_then(|r| r.try_recv().ok());
        if let Some((found, icons)) = answer {
            self.asked.take();
            let scene = app::app().scene();
            self.icons.borrow_mut().extend(icons.into_iter().map(|(k, p)| (k, p.and_then(|p| scene.gfx.bitmap(&p).ok()))));
            self.windows.replace(found);
            return true;
        }
        if count.is_multiple_of(40) {
            self.ask();
        }
        false
    }

    /// Everything, the last one first.
    fn told(&self) -> Vec<Told> {
        let gone = self.gone.borrow();
        let windows = self.windows.borrow();
        let mut all: Vec<Told> = windows.iter().flatten().filter(|n| !gone.contains(&n.id)).map(Told::from).collect();
        if let Some(tray) = app::app().tray() {
            let mut icons = self.icons.borrow_mut();
            let scene = app::app().scene();
            for b in tray.balloons.borrow().iter() {
                let told = Told::from(b);
                icons.entry(told.group.clone()).or_insert_with(|| b.picture.as_ref().and_then(|p| scene.gfx.bitmap(p).ok()));
                all.push(told);
            }
        }
        all.sort_by_key(|t| std::cmp::Reverse(t.time));
        all
    }

    fn remove(&self, these: &[Told]) {
        self.gone.borrow_mut().extend(forget(these));
    }

    fn clear(&self) {
        self.gone.borrow_mut().extend(self.windows.borrow().iter().flatten().map(|n| n.id));
        if let Some(tray) = app::app().tray() {
            tray.balloons.borrow_mut().clear();
        }
        std::thread::spawn(|| {
            let _ = notices::clear().inspect_err(|e| log!("notices: {e}"));
        });
    }

    pub fn draw(&self, p: &mut Pass) {
        let s = p.s();
        let t = p.ui.t;
        let groups = together(self.told());
        let r = p.row(34.0);
        p.ui.text(tr("Notifications", "Notificaciones"), &p.ui.fonts.strong, r, t.colors.text, Align::Left);
        let muted = app::app().is_muted();
        let mut right = r.right;
        let bell = |p: &mut Pass, right: f32| {
            let at = rect(right - 30.0 * s, r.top + 4.0 * s, 30.0 * s, 26.0 * s);
            let touch = p.ui.touch(id("mute notices"), at);
            let (back, ink) = match muted {
                true => (t.colors.accent.faded(if touch.hover { 0.88 } else { 1.0 }), velora_core::ui::on(t.colors.accent)),
                false => (if touch.hover { t.colors.selection } else { t.colors.hover }, t.colors.text),
            };
            p.ui.fill(at, 13.0, back);
            p.ui.text(if muted { "\u{E7ED}" } else { "\u{EA8F}" }, &p.ui.fonts.small_glyphs, at, ink, Align::Center);
            if touch.clicked {
                app::app().mute(!muted);
            }
        };
        if !groups.is_empty() {
            let label = tr("Clear all", "Borrar todo");
            let w = p.ui.measure(label, &p.ui.fonts.small) + 22.0 * s;
            let at = rect(r.right - w, r.top + 4.0 * s, w, 26.0 * s);
            right = at.left - 6.0 * s;
            let touch = p.ui.touch(id("clear notices"), at);
            p.ui.fill(at, 13.0, if touch.hover { t.colors.selection } else { t.colors.hover });
            p.ui.text(label, &p.ui.fonts.small, at, t.colors.text, Align::Center);
            if touch.clicked {
                self.clear();
            }
        }
        bell(p, right);
        if muted {
            p.note(tr("Do not disturb: they only arrive here.", "No molestar: solo llegan aquí."));
        }
        if self.windows.borrow().is_none() {
            return p.note(tr("Windows does not let them be seen.", "Windows no deja verlas."));
        }
        if groups.is_empty() {
            return p.note(tr("There is nothing new.", "No hay nada nuevo."));
        }
        let seen = if self.all.get() { groups.len() } else { FEW };
        for group in groups.iter().take(seen) {
            let unfolded = self.unfolded.borrow().contains(&group[0].group);
            let count = if unfolded { group.len() } else { 1 };
            for (i, told) in group.iter().take(count).enumerate() {
                // The cross of a folded group takes all of it.
                let these = if unfolded { std::slice::from_ref(told) } else { &group[..] };
                self.card(p, told, i == 0, group.len(), unfolded, these);
            }
        }
        if groups.len() > FEW {
            let label = match self.all.get() {
                true => tr("Show less", "Ver menos").to_owned(),
                false => format!("{} ({})", tr("Show all", "Ver todas"), groups.len()),
            };
            if p.buttons(id("all notices"), &[(&label, false)]).is_some() {
                self.all.set(!self.all.get());
            }
        }
    }

    fn card(&self, p: &mut Pass, told: &Told, first: bool, count: usize, unfolded: bool, these: &[Told]) {
        const LINE: f32 = 18.0;
        let s = p.s();
        let t = p.ui.t;
        let font = self.font.get_or_init(|| {
            let make = || p.ui.gfx.note_font(&t.fonts.text, (t.window.font_size - 0.5) * s, LINE * s);
            make().unwrap_or_else(|_| p.ui.fonts.small.clone())
        });
        let inside = p.w + 16.0 * s - 66.0 * s;
        let lines = if told.text.is_empty() {
            0.0
        } else {
            let tall = p.ui.gfx.layout(&told.text, font, inside, 400.0 * s).map_or(LINE * s, |l| gfx::measure(&l).1);
            (tall / (LINE * s)).round().clamp(1.0, if unfolded { 6.0 } else { 2.0 })
        };
        let head = if first { 20.0 } else { 0.0 };
        let title = if told.title.is_empty() { 0.0 } else { 20.0 };
        let r = p.row(head + title + lines * LINE + 18.0);
        let r = RectF { left: r.left - 8.0 * s, right: r.right + 8.0 * s, ..r };
        p.space(5.0);
        let key = match told.origin {
            Origin::Windows(n) => id(("notice", n)),
            Origin::Icon(n) => id(("balloon", n)),
        };
        let cross = rect(r.right - 32.0 * s, r.top + 5.0 * s, 26.0 * s, 26.0 * s);
        let over = gfx::contains(&r, p.ui.pointer.0, p.ui.pointer.1);
        let more = rect(r.right - 60.0 * s, cross.top, 26.0 * s, 26.0 * s);
        let folds = first && count > 1;
        // The buttons go first, so that a click on them is not for what is under them.
        let removed = over && p.ui.touch(id((key, "remove")), cross).clicked;
        let turned = folds && over && p.ui.touch(id((key, "unfold")), more).clicked;
        let touch = p.ui.touch(key, r);
        p.ui.fill(r, 7.0, t.colors.hover.faded(if touch.hover { 1.0 } else { 0.6 }));

        let left = r.left + 54.0 * s;
        let mut y = r.top + 9.0 * s;
        if first {
            let side = 30.0 * s;
            let at = rect(r.left + 12.0 * s, r.top + 11.0 * s, side, side);
            let icon = self.icons.borrow().get(&told.group).cloned().flatten();
            match (&icon, p.ui.canvas) {
                (Some(icon), Some(c)) => c.image(icon, at, 1.0),
                _ => p.ui.glyph('\u{EA8F}', at, t.colors.text_secondary),
            }
            let line = rect(left, y, r.right - left - 12.0 * s, 20.0 * s);
            let name = if folds && !unfolded { format!("{} · {count}", told.app) } else { told.app.clone() };
            let room = RectF { right: line.right - 64.0 * s, ..line };
            p.ui.text(&name, &p.ui.fonts.small, room, t.colors.text_secondary, Align::Left);
            y += 20.0 * s;
        }
        if over {
            if folds {
                p.ui.icon_button(id((key, "unfold")), if unfolded { '\u{E70E}' } else { '\u{E70D}' }, more);
            }
            p.ui.icon_button(id((key, "remove")), '\u{E711}', cross);
        } else {
            let line = rect(left, r.top + 9.0 * s, r.right - left - 12.0 * s, 20.0 * s);
            p.ui.text(&ago(told.time, notices::now()), &p.ui.fonts.small, line, t.colors.text_secondary, Align::Right);
        }
        if title > 0.0 {
            let right = if first { r.right - 12.0 * s } else { r.right - 66.0 * s };
            p.ui.text(&told.title, &p.ui.fonts.strong, RectF { left, top: y, right, bottom: y + 20.0 * s }, t.colors.text, Align::Left);
            y += 20.0 * s;
        }
        if lines > 0.0
            && let Some(c) = p.ui.canvas
            && let Ok(layout) = p.ui.gfx.layout(&told.text, font, inside, lines * LINE * s)
        {
            c.clipped(rect(left, y, inside, lines * LINE * s), || c.text(&layout, left, y, t.colors.text_secondary));
        }
        if removed {
            self.remove(these);
        } else if turned {
            let mut open = self.unfolded.borrow_mut();
            if !open.remove(&told.group) {
                open.insert(told.group.clone());
            }
        } else if touch.clicked {
            open(told);
            self.remove(std::slice::from_ref(told));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(group: &str, time: i64) -> Told {
        Told { origin: Origin::Windows(time as u32), group: group.into(), app: group.into(), title: String::new(), text: String::new(), time }
    }

    #[test]
    fn those_of_a_program_go_together_by_the_last_one() {
        let groups = together(vec![told("mail", 9), told("news", 8), told("mail", 5), told("chat", 1)]);
        let shape: Vec<(&str, usize)> = groups.iter().map(|g| (g[0].group.as_str(), g.len())).collect();
        assert_eq!(shape, [("mail", 2), ("news", 1), ("chat", 1)]);
    }

    #[test]
    fn ages_are_short() {
        let said = [0, 5, 59, 60, 1439, 1440, 5000].map(|m| ago(0, m * MINUTE));
        let last = velora_core::i18n::counted(3, ("day", "día"), ("days", "días"));
        assert_eq!((said[1].as_str(), said[2].as_str(), said[3].as_str(), said[4].as_str(), said[6].as_str()), ("5 min", "59 min", "1 h", "23 h", last.as_str()));
        // A clock that has just been set may be behind.
        assert_eq!(ago(10 * MINUTE, 0), said[0]);
    }
}
