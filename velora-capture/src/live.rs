//! What is seen while something is recorded: the count down, a frame around the area, and the controls.

use crate::editor::{RED, View};
use crate::glass::{self, Glass, Part, keep_out};
use crate::notice::work_area;
use velora_core::record::Recorder;
use crate::{host, store};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use velora_core::backdrop::{self, Monitor};
use velora_core::gfx::{self, Pixels, RectF, rect};
use velora_core::i18n::tr;
use velora_core::log;
use velora_core::theme::Color;
use velora_core::ui::{Align, Ui, id};
use velora_core::win::*;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, CreateSolidBrush, DeleteObject, RGN_DIFF, SetWindowRgn};
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

const TIMER: usize = 1;

fn monitor_of(area: &RECT) -> Option<Monitor> {
    let monitors = backdrop::monitors();
    let (x, y) = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
    let has = |m: &&Monitor| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom;
    monitors.iter().find(has).or(monitors.first()).copied()
}

/// Seconds that go by before something, over the place where it will happen.
pub struct Countdown {
    glass: Glass,
    left: Cell<u32>,
    then: RefCell<Option<Box<dyn FnOnce()>>>,
}

thread_local! {
    static COUNTING: RefCell<Option<Rc<Countdown>>> = const { RefCell::new(None) };
    static LIVE: RefCell<Option<Rc<Live>>> = const { RefCell::new(None) };
}

pub fn is_counting() -> bool {
    COUNTING.with_borrow(Option::is_some)
}

pub fn current() -> Option<Rc<Live>> {
    LIVE.with_borrow(|l| l.clone())
}

/// Any other key would go to the program that is about to be recorded.
pub const HOTKEY_CANCEL: i32 = 1;

impl Countdown {
    pub fn start(view: &Rc<View>, seconds: u32, over: &RECT, then: impl FnOnce() + 'static) {
        if seconds == 0 {
            return then();
        }
        let Some(monitor) = monitor_of(over) else { return then() };
        let side = (132.0 * monitor.scale) as i32;
        let (x, y) = ((over.left + over.right - side) / 2, (over.top + over.bottom - side) / 2);
        let area = RECT { left: x, top: y, right: x + side, bottom: y + side };
        match Glass::new(view, "Capture", area, monitor.scale) {
            Err(e) => {
                log!("count down: {e}");
                then();
            }
            Ok(glass) => {
                let own = Rc::new(Self { glass, left: Cell::new(seconds), then: RefCell::new(Some(Box::new(then))) });
                unsafe {
                    SetTimer(Some(own.glass.hwnd), TIMER, 1000, None);
                    let _ = RegisterHotKey(Some(host::window()), HOTKEY_CANCEL, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32);
                }
                COUNTING.set(Some(own.clone()));
                glass::show(own);
            }
        }
    }

    pub fn cancel() {
        if let Some(own) = COUNTING.take() {
            own.end();
            host::settle();
        }
    }

    fn end(&self) {
        let _ = unsafe { UnregisterHotKey(Some(host::window()), HOTKEY_CANCEL) };
        glass::close(self.glass.hwnd);
    }
}

impl Part for Countdown {
    fn glass(&self) -> &Glass {
        &self.glass
    }

    fn timer(&self, _id: usize) {
        self.left.set(self.left.get().saturating_sub(1));
        self.glass.repaint();
        if self.left.get() == 0 {
            host::soon(|| {
                let Some(own) = COUNTING.take() else { return };
                own.end();
                let then = own.then.take();
                if let Some(then) = then {
                    then();
                }
            });
        }
    }

    fn content(&self, ui: &Ui) {
        let (w, h) = self.glass.size();
        let s = ui.s;
        if let Some(c) = ui.canvas
            && let Ok(font) = ui.gfx.font(&ui.t.fonts.text, 58.0 * s, gfx::SEMIBOLD)
        {
            c.text_centred(ui.gfx, &self.left.get().max(1).to_string(), &font, rect(0.0, 6.0 * s, w, h - 34.0 * s), ui.t.colors.text);
        }
        ui.text(tr("Esc: cancel", "Esc: cancelar"), &ui.fonts.small, rect(0.0, h - 34.0 * s, w, 22.0 * s), ui.t.colors.text_secondary, Align::Center);
        if ui.touch(id("count"), rect(0.0, 0.0, w, h)).clicked {
            host::soon(Countdown::cancel);
        }
    }
}

/// How the recording is going.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Running,
    /// Almost there: ffmpeg writes the end.
    Saving,
}

pub struct Live {
    glass: Glass,
    frame: HWND,
    recorder: RefCell<Option<Recorder>>,
    /// What it looked like when it started, for the card.
    pub picture: Rc<Pixels>,
    phase: Cell<Phase>,
    shown: Cell<(u64, bool)>,
}

/// A line around an area, that lets everything through.
fn around(area: &RECT, scale: f32) -> Result<HWND> {
    unsafe {
        let class = w!("Velora.Capture.Frame");
        let byte = |v: f32| (v * 255.0) as u32;
        let info = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(frame_proc),
            hbrBackground: CreateSolidBrush(COLORREF(byte(RED.r) | byte(RED.g) << 8 | byte(RED.b) << 16)),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&info) == 0 {
            let _ = DeleteObject(info.hbrBackground.into());
        }
        let line = (2.0 * scale).round() as i32;
        let all = RECT { left: area.left - line, top: area.top - line, right: area.right + line, bottom: area.bottom + line };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED;
        let hwnd = create_window(class, "", ex, WS_POPUP, all, None)?;
        let (w, h) = (width(&all), height(&all));
        let (whole, hole) = (CreateRectRgn(0, 0, w, h), CreateRectRgn(line, line, w - line, h - line));
        CombineRgn(Some(whole), Some(whole), Some(hole), RGN_DIFF);
        let _ = DeleteObject(hole.into());
        // The window keeps it.
        SetWindowRgn(hwnd, Some(whole), false);
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
        keep_out(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(hwnd)
    }
}

unsafe extern "system" fn frame_proc(hwnd: HWND, msg: u32, w: windows::Win32::Foundation::WPARAM, l: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Where the controls go: under the area, over it, or inside at the bottom.
fn beside(area: &RECT, work: &RECT, (w, h): (i32, i32), gap: i32) -> RECT {
    let left = ((area.left + area.right - w) / 2).clamp(work.left + gap, (work.right - w - gap).max(work.left + gap));
    let top = if area.bottom + gap + h <= work.bottom {
        (area.bottom + gap).max(work.top + gap)
    } else if area.top - gap - h >= work.top {
        area.top - gap - h
    } else {
        area.bottom.min(work.bottom) - gap - h
    };
    RECT { left, top, right: left + w, bottom: top + h }
}

impl Live {
    pub fn start(view: &Rc<View>, recorder: Recorder, picture: Rc<Pixels>) -> Result<()> {
        let area = recorder.plan.area;
        let Some(monitor) = monitor_of(&area) else { return Err(windows::core::Error::empty()) };
        let s = monitor.scale;
        let buttons = if recorder.has_sound { 5.0 } else { 3.0 };
        let size = (((84.0 + buttons * 36.0 + 12.0) * s).round() as i32, (44.0 * s).round() as i32);
        let place = beside(&area, &work_area(&monitor), size, (12.0 * s) as i32);
        let live = Rc::new(Self {
            glass: Glass::new(view, tr("Recording", "Grabando"), place, s)?,
            frame: around(&area, s)?,
            recorder: RefCell::new(Some(recorder)),
            picture,
            phase: Cell::new(Phase::Running),
            shown: Cell::new((u64::MAX, false)),
        });
        unsafe { SetTimer(Some(live.glass.hwnd), TIMER, 200, None) };
        LIVE.set(Some(live.clone()));
        glass::show(live.clone());
        live.tell();
        Ok(())
    }

    pub fn state(&self) -> (u64, bool) {
        self.recorder.borrow().as_ref().map_or((0, false), |r| (r.seconds() as u64, r.is_paused()))
    }

    fn tell(&self) {
        // Once it is stopped there is nothing to tell, though this window stays until the file is complete.
        if self.recorder.borrow().is_none() {
            return;
        }
        let now = self.state();
        if self.shown.replace(now) != now {
            host::tell_desktop(Some(now));
            self.glass.repaint();
        }
    }

    fn pause(&self) {
        if let Some(r) = self.recorder.borrow().as_ref() {
            r.pause(!r.is_paused());
        }
        self.tell();
    }

    /// Ends the recording. The file is complete a little later.
    pub fn stop(&self) {
        if let Some(recorder) = self.recorder.take() {
            self.phase.set(Phase::Saving);
            self.glass.repaint();
            let _ = unsafe { ShowWindow(self.frame, SW_HIDE) };
            host::tell_desktop(None);
            host::finish(recorder, self.picture.clone());
        }
    }

    /// Ends it and leaves nothing.
    fn discard(&self) {
        let Some(recorder) = self.recorder.take() else { return };
        let _ = unsafe { ShowWindow(self.frame, SW_HIDE) };
        host::tell_desktop(None);
        host::discard(recorder);
        self.close();
    }

    pub fn close(&self) {
        let own = LIVE.take();
        let _ = unsafe { DestroyWindow(self.frame) };
        glass::close(self.glass.hwnd);
        drop(own);
        host::settle();
    }
}

impl Part for Live {
    fn glass(&self) -> &Glass {
        &self.glass
    }

    fn moves(&self) -> bool {
        true
    }

    fn timer(&self, _id: usize) {
        self.tell();
    }

    fn content(&self, ui: &Ui) {
        let (s, t) = (ui.s, ui.t);
        let (w, h) = self.glass.size();
        if self.phase.get() == Phase::Saving {
            ui.text(tr("Saving…", "Guardando…"), &ui.fonts.text, rect(0.0, 0.0, w, h), t.colors.text, Align::Center);
            return;
        }
        let recorder = self.recorder.borrow();
        let Some(recorder) = recorder.as_ref() else { return };
        let (seconds, paused) = (recorder.seconds() as u64, recorder.is_paused());
        let dot = rect(14.0 * s, h / 2.0 - 5.0 * s, 10.0 * s, 10.0 * s);
        ui.fill(dot, 5.0, if paused { t.colors.text_disabled } else { RED });
        ui.text(&store::length(seconds), &ui.fonts.strong, rect(31.0 * s, 0.0, 66.0 * s, h), if paused { t.colors.text_secondary } else { t.colors.text }, Align::Left);
        let mut left = 90.0 * s;
        let mut button = |name: &str, glyph: char, color: Color, red: bool| {
            let r = rect(left, (h - 34.0 * s) / 2.0, 34.0 * s, 34.0 * s);
            left += 36.0 * s;
            let touch = ui.touch(id(name), r);
            if red {
                ui.fill(r, t.shape.radius, RED.faded(if touch.held { 0.75 } else if touch.hover { 0.88 } else { 1.0 }));
            } else if touch.hover || touch.held {
                ui.fill(r, t.shape.radius, t.menu.highlight);
            }
            if red {
                // The square of "stop".
                let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                ui.fill(rect(x - 5.5 * s, y - 5.5 * s, 11.0 * s, 11.0 * s), 2.0, Color::rgb(255, 255, 255));
            } else {
                ui.glyph(glyph, r, color);
            }
            touch.clicked
        };
        let act = |f: fn(&Live)| {
            host::soon(move || {
                if let Some(live) = current() {
                    f(&live);
                }
            });
        };
        if button("stop", ' ', Color::rgb(255, 255, 255), true) {
            act(Live::stop);
        }
        if button("pause", if paused { '\u{E768}' } else { '\u{E769}' }, t.colors.text, false) {
            act(Live::pause);
        }
        if recorder.has_sound {
            let (sound, microphone) = recorder.sources();
            for (name, source, glyphs) in [("sound", sound, ['\u{E767}', '\u{E74F}']), ("microphone", microphone, ['\u{E720}', '\u{EC54}'])] {
                let on = source.load(Relaxed);
                if button(name, glyphs[!on as usize], if on { t.colors.text } else { t.colors.text_disabled }, false) {
                    source.store(!on, Relaxed);
                }
            }
        }
        if button("discard", '\u{E74D}', t.colors.text_secondary, false) {
            act(|live| {
                if host::ask_to_discard() {
                    live.discard();
                }
            });
        }
        let _: RectF = dot;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controls_stay_where_they_can_be_reached() {
        let work = RECT { left: 0, top: 48, right: 1920, bottom: 1000 };
        let at = |area: RECT| {
            let r = beside(&area, &work, (300, 60), 12);
            assert!(r.left >= 0 && r.right <= 1920 && r.top >= 48 && r.bottom <= 1000, "{area:?}: {r:?}");
            (r.left, r.top)
        };
        assert_eq!(at(RECT { left: 400, top: 200, right: 800, bottom: 600 }), (450, 612));
        assert_eq!(at(RECT { left: 400, top: 500, right: 800, bottom: 990 }), (450, 428));
        // The whole screen.
        assert_eq!(at(RECT { left: 0, top: 0, right: 1920, bottom: 1080 }), (810, 928));
        assert_eq!(at(RECT { left: 0, top: 100, right: 90, bottom: 190 }), (12, 202));
    }
}
