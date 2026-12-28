//! The panels that open from the status bar: one floating window that shows whatever its contents draw.

use crate::app;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use velora_core::anim::{Clock, Glide};
use velora_core::backdrop::Monitor;
use velora_core::fade;
use velora_core::field::{Change, Field, Look};
use velora_core::gfx::{Bitmap, Canvas, Gfx, RectF, Surface, rect};
use velora_core::log;
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::tasks::take_foreground;
use velora_core::theme::Theme;
use velora_core::ui::{Align, Event, Fonts, Ui, id};
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Panel");
const WIDTH: f32 = 380.0;

const TIMER_TICK: usize = 1;
const TIMER_CARET: usize = 2;

/// What a panel is about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Audio,
    Network,
    Bluetooth,
    Battery,
    Clock,
}

/// The inside of a panel. It is asked to draw itself for every frame and every click.
pub trait Content {
    fn draw(&self, p: &mut Pass);
    /// Called twenty times per second. Returns whether anything changed.
    fn tick(&self, count: u32) -> bool;
    /// Something it shows has changed elsewhere.
    fn hurry(&self) {}
    /// Called before every frame, to take it further. While it returns true there is another one right after.
    fn moving(&self) -> bool {
        false
    }
    /// The wheel turned, up when positive, with the mouse at a place. Returns false to scroll the panel instead.
    fn wheel(&self, _turns: f32, _at: (f32, f32)) -> bool {
        false
    }
    /// A key that no text box wanted.
    fn key(&self, _key: VIRTUAL_KEY) -> bool {
        false
    }
}

struct View {
    gfx: Rc<Gfx>,
    theme: Theme,
    surface: Surface,
    fonts: Fonts,
    applied: Applied,
    scale: f32,
}

pub struct Panel {
    pub kind: Kind,
    hwnd: HWND,
    view: View,
    material: Material,
    content: Box<dyn Content>,
    monitor: Monitor,
    /// Right edge, on screen.
    right: i32,
    size: Cell<(i32, i32)>,
    /// Height of the contents, known after drawing them.
    length: Cell<f32>,
    scroll: Cell<f32>,
    goal: Cell<f32>,
    glide: Glide,
    clock: Clock,
    pointer: Cell<(f32, f32)>,
    active: Cell<Option<u64>>,
    fields: RefCell<HashMap<u64, Field>>,
    focus: Cell<Option<u64>>,
    /// Fields on screen, in the order they are drawn.
    order: RefCell<Vec<u64>>,
    lit: Cell<bool>,
    /// The Enter key was pressed in the field with the focus.
    entered: Cell<Option<u64>>,
    ticks: Cell<u32>,
    closing: Cell<bool>,
}

/// One pass over the contents: the place reached so far and the tools to go on.
pub struct Pass<'a, 'b> {
    pub ui: &'a mut Ui<'b>,
    pub panel: &'a Panel,
    pub x: f32,
    pub w: f32,
    pub y: f32,
}

impl Panel {
    /// `right`: where its right edge should be, on screen.
    pub fn open(kind: Kind, content: Box<dyn Content>, scene: &app::Scene, monitor: Monitor, right: i32) -> Result<Rc<Self>> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let s = monitor.scale;
        let theme = scene.theme.clone();
        let w = (WIDTH * s).round() as i32;
        let gap = (8.0 * s).round() as i32;
        let m = monitor.rect;
        let right = right.clamp(m.left + w + gap, m.right - gap);
        let top = m.top + crate::bar::height_px(&theme, s) + gap;
        let area = RECT { left: right - w, top, right, bottom: top + 10 };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, "Velora", ex, WS_POPUP, area, None)?;
        let material = Material::new(hwnd);
        let applied = material.apply(&theme, &theme.menu.material, Shape::Floating(theme.menu.radius), s);
        let gfx = scene.gfx.clone();
        let view = View {
            surface: Surface::new(&gfx, hwnd, w as u32, 10, true)?,
            fonts: Fonts::new(&gfx, &theme, s)?,
            gfx,
            theme,
            applied,
            scale: s,
        };
        let panel = Rc::new(Self {
            kind,
            hwnd,
            view,
            material,
            content,
            monitor,
            right,
            size: Cell::new((w, 10)),
            length: Cell::default(),
            scroll: Cell::default(),
            goal: Cell::default(),
            glide: Glide::default(),
            clock: Clock::default(),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            fields: RefCell::default(),
            focus: Cell::default(),
            order: RefCell::default(),
            lit: Cell::new(true),
            entered: Cell::default(),
            ticks: Cell::default(),
            closing: Cell::default(),
        });
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(panel.clone()) as isize) };
        // A pass that only measures, so that the window has its size before it is seen.
        panel.pass(None, Event::None);
        panel.fit();
        panel.paint();
        fade::appear(hwnd, (0, (-10.0 * s) as i32));
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            SetTimer(Some(hwnd), TIMER_TICK, 50, None);
            SetTimer(Some(hwnd), TIMER_CARET, GetCaretBlinkTime().clamp(200, 2000), None);
        }
        take_foreground(hwnd);
        Ok(panel)
    }

    pub fn close(&self) {
        if !self.closing.replace(true) {
            fade::vanish(self.hwnd);
        }
    }

    pub fn hurry(&self) {
        self.content.hurry();
        self.invalidate();
    }

    pub fn is_open(&self) -> bool {
        !self.closing.get()
    }

    pub fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn fit(&self) {
        let m = self.monitor.rect;
        let top = m.top + crate::bar::height_px(&self.view.theme, self.view.scale) + (8.0 * self.view.scale) as i32;
        let most = (height(&m) - (top - m.top)) * 9 / 10;
        let size = (self.size.get().0, (self.length.get() as i32).clamp(40, most));
        if self.size.replace(size) != size {
            if let Err(e) = self.view.surface.resize(size.0 as u32, size.1 as u32) {
                log!("panel: {e}");
            }
            self.material.resize(size.0 as f32, size.1 as f32);
        }
        let _ = unsafe { SetWindowPos(self.hwnd, None, self.right - size.0, top, size.0, size.1, SWP_NOZORDER | SWP_NOACTIVATE) };
        let last = (self.length.get() - size.1 as f32).max(0.0);
        self.goal.set(self.goal.get().clamp(0.0, last));
        self.scroll.set(self.scroll.get().clamp(0.0, last));
    }

    fn pass(&self, canvas: Option<&Canvas>, event: Event) {
        let v = &self.view;
        let (w, h) = (self.size.get().0 as f32, self.size.get().1 as f32);
        let mut ui = Ui {
            gfx: &v.gfx,
            t: &v.theme,
            fonts: &v.fonts,
            s: v.scale,
            canvas,
            pointer: self.pointer.get(),
            event,
            active: &self.active,
            clip: rect(0.0, 0.0, w, h),
        };
        let pad = (18.0 * v.scale).round();
        let start = (12.0 * v.scale).round() - self.scroll.get().round();
        let mut pass = Pass { ui: &mut ui, panel: self, x: pad, w: w - 2.0 * pad, y: start };
        self.content.draw(&mut pass);
        self.length.set((pass.y - start + 26.0 * v.scale).round());
        self.entered.set(None);
    }

    fn react(&self, event: Event) {
        if event == Event::Press {
            self.focus.set(None);
        }
        self.pass(None, event);
        if event == Event::Release {
            self.active.set(None);
        }
        self.invalidate();
    }

    fn paint(&self) {
        self.scroll.set(self.glide.go(self.scroll.get(), self.goal.get(), self.clock.frame(), 30.0, 0.5));
        let moving = self.scroll.get() != self.goal.get();
        self.clock.keep(moving);
        let moving = self.content.moving() || moving;
        let _ = velora_core::ui::restless();
        let v = &self.view;
        let before = self.length.get();
        let (w, h) = (self.size.get().0 as f32, self.size.get().1 as f32);
        let drawn = v.surface.draw(|c| {
            let whole = rect(0.0, 0.0, w, h);
            v.applied.draw(c, w, h);
            unsafe { c.dc.PushAxisAlignedClip(&whole, D2D1_ANTIALIAS_MODE_ALIASED) };
            self.pass(Some(c), Event::None);
            unsafe { c.dc.PopAxisAlignedClip() };
            let total = self.length.get();
            if total > h + 1.0 {
                let length = (h / total * h).max(30.0 * v.scale);
                let y = self.scroll.get() / (total - h) * (h - length);
                let thick = 3.0 * v.scale;
                c.fill_round(rect(w - thick - 3.0 * v.scale, y, thick, length), thick / 2.0, v.theme.colors.text_disabled);
            }
            Ok(())
        });
        if let Err(e) = drawn {
            log!("panel: {e}");
            app::app().device_lost();
            return self.close();
        }
        // What was drawn decides the size of the next frame.
        if self.length.get() != before {
            self.fit();
            self.invalidate();
        } else if moving || velora_core::ui::restless() {
            app::app().catch_up();
            self.invalidate();
        }
    }

    fn on_key(&self, key: VIRTUAL_KEY) -> bool {
        let Some(focus) = self.focus.get() else {
            if key == VK_ESCAPE {
                self.close();
                return true;
            }
            if self.content.key(key) {
                self.invalidate();
                return true;
            }
            return false;
        };
        match key {
            VK_ESCAPE => self.focus.set(None),
            VK_RETURN => {
                self.entered.set(Some(focus));
                self.pass(None, Event::None);
            }
            VK_TAB => {
                // The next one on screen, in the order they were drawn.
                let order = self.order.borrow();
                let at = order.iter().position(|f| *f == focus).unwrap_or(0);
                self.focus.set(order.get((at + 1) % order.len().max(1)).copied());
            }
            _ => {
                let mut fields = self.fields.borrow_mut();
                let Some(field) = fields.get_mut(&focus) else { return false };
                if !matches!(field.key(key, self.hwnd), Some(Change::Edited | Change::Moved)) {
                    return false;
                }
            }
        }
        self.lit.set(true);
        self.invalidate();
        true
    }
}

impl Pass<'_, '_> {
    pub fn s(&self) -> f32 {
        self.ui.s
    }

    pub fn space(&mut self, height: f32) {
        self.y += (height * self.s()).round();
    }

    /// The name of the panel. Returns the row, for what goes at its right.
    pub fn title(&mut self, text: &str) -> RectF {
        let r = self.row(36.0);
        self.ui.text(text, &self.ui.fonts.strong, r, self.ui.t.colors.text, Align::Left);
        r
    }

    pub fn heading(&mut self, text: &str) {
        self.space(8.0);
        let r = self.row(28.0);
        self.ui.text(text, &self.ui.fonts.small, r, self.ui.t.colors.text_secondary, Align::Left);
    }

    pub fn note(&mut self, text: &str) {
        let r = self.row(24.0);
        self.ui.text(text, &self.ui.fonts.small, r, self.ui.t.colors.text_secondary, Align::Left);
    }

    pub fn line(&mut self) {
        self.space(8.0);
        let thick = self.s().round().max(1.0);
        self.ui.fill(rect(self.x, self.y, self.w, thick), 0.0, self.ui.t.colors.stroke);
        self.space(4.0);
    }

    /// Takes a row as wide as the panel.
    pub fn row(&mut self, height: f32) -> RectF {
        let h = (height * self.s()).round();
        let r = rect(self.x, self.y, self.w, h);
        self.y += h;
        r
    }

    /// A row that can be clicked, with a sign or a picture, a name and something under it.
    pub fn option(&mut self, key: u64, sign: Sign, name: &str, detail: &str, chosen: bool) -> (RectF, bool) {
        let s = self.s();
        let r = self.row(if detail.is_empty() { 40.0 } else { 50.0 });
        let r = RectF { left: r.left - 8.0 * s, right: r.right + 8.0 * s, ..r };
        let touch = self.ui.touch(key, r);
        let t = self.ui.t;
        if chosen {
            self.ui.fill(r, t.shape.radius, t.colors.selection);
        } else if touch.hover {
            self.ui.fill(r, t.shape.radius, t.colors.hover);
        }
        let side = 32.0 * s;
        let mark = rect(r.left + 8.0 * s, (r.top + r.bottom - side) / 2.0, side, side);
        self.sign(sign, mark, if chosen { t.colors.accent } else { t.colors.text });
        let text = RectF { left: mark.right + 10.0 * s, right: r.right - 12.0 * s, ..r };
        if detail.is_empty() {
            self.ui.text(name, &self.ui.fonts.text, text, t.colors.text, Align::Left);
        } else {
            let first = RectF { top: r.top + 6.0 * s, bottom: r.top + 27.0 * s, ..text };
            let second = RectF { top: r.top + 26.0 * s, bottom: r.top + 45.0 * s, ..text };
            self.ui.text(name, &self.ui.fonts.text, first, t.colors.text, Align::Left);
            self.ui.text(detail, &self.ui.fonts.small, second, t.colors.text_secondary, Align::Left);
        }
        (r, touch.clicked)
    }

    /// An option that shows or hides others below it.
    pub fn opener(&mut self, key: u64, sign: Sign, name: &str, detail: &str, open: bool) -> bool {
        let s = self.s();
        let (r, clicked) = self.option(key, sign, name, detail, false);
        let at = RectF { left: r.right - 34.0 * s, right: r.right - 10.0 * s, ..r };
        let glyph = if open { "\u{E70E}" } else { "\u{E70D}" };
        self.ui.text(glyph, &self.ui.fonts.small_glyphs, at, self.ui.t.colors.text_secondary, Align::Center);
        clicked
    }

    fn sign(&self, sign: Sign, r: RectF, color: velora_core::theme::Color) {
        match sign {
            Sign::Glyph(glyph) => self.ui.glyph(glyph, r, color),
            Sign::Picture(Some(bitmap)) => {
                if let Some(c) = self.ui.canvas.filter(|_| self.ui.visible(&r)) {
                    let i = 4.0 * self.s();
                    let r = RectF { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i };
                    c.image(bitmap, r, 1.0);
                }
            }
            Sign::Picture(None) => {}
        }
    }

    /// A level with its button at the left and its value at the right. Returns the new level, and whether
    /// the button was clicked.
    pub fn level(&mut self, key: u64, sign: Sign, at: f32, off: bool) -> (Option<f32>, bool) {
        let s = self.s();
        let r = self.row(40.0);
        let side = 32.0 * s;
        let button = rect(r.left, (r.top + r.bottom - side) / 2.0, side, side);
        let touch = self.ui.touch(id((key, "mute")), button);
        if touch.hover {
            self.ui.fill(button, self.ui.t.shape.radius, self.ui.t.colors.hover);
        }
        self.sign(sign, button, if off { self.ui.t.colors.text_disabled } else { self.ui.t.colors.text });
        let track = RectF { left: button.right + 6.0 * s, right: r.right - 44.0 * s, ..r };
        let moved = self.ui.slider(id((key, "level")), at, track);
        let text = RectF { left: r.right - 42.0 * s, ..r };
        let shown = if off { "–".to_owned() } else { format!("{:.0}", moved.unwrap_or(at) * 100.0) };
        self.ui.text(&shown, &self.ui.fonts.text, text, self.ui.t.colors.text_secondary, Align::Right);
        (moved, touch.clicked)
    }

    /// A name with a switch. Returns the new state when it changes.
    pub fn toggle(&mut self, key: u64, name: &str, detail: &str, on: bool) -> Option<bool> {
        let s = self.s();
        let r = self.row(if detail.is_empty() { 38.0 } else { 48.0 });
        let text = RectF { right: r.right - 56.0 * s, ..r };
        if detail.is_empty() {
            self.ui.text(name, &self.ui.fonts.text, text, self.ui.t.colors.text, Align::Left);
        } else {
            let first = RectF { top: r.top + 5.0 * s, bottom: r.top + 26.0 * s, ..text };
            let second = RectF { top: r.top + 25.0 * s, bottom: r.top + 44.0 * s, ..text };
            self.ui.text(name, &self.ui.fonts.text, first, self.ui.t.colors.text, Align::Left);
            self.ui.text(detail, &self.ui.fonts.small, second, self.ui.t.colors.text_secondary, Align::Left);
        }
        self.ui.switch(key, on, r.right, (r.top + r.bottom) / 2.0)
    }

    /// How strong a sound is, from 0 to 1.
    pub fn meter(&mut self, at: f32) {
        let s = self.s();
        let r = self.row(14.0);
        let track = RectF { left: r.left + 48.0 * s, right: r.right - 54.0 * s, top: r.top + 4.0 * s, bottom: r.top + 8.0 * s };
        self.ui.fill(track, 2.0, self.ui.t.colors.hover);
        let right = track.left + (track.right - track.left) * at.clamp(0.0, 1.0);
        self.ui.fill(RectF { right, ..track }, 2.0, self.ui.t.colors.accent);
    }

    /// Buttons in a row, sharing its width. Returns the one clicked.
    pub fn buttons(&mut self, key: u64, labels: &[(&str, bool)]) -> Option<usize> {
        let s = self.s();
        let r = self.row(40.0);
        let gap = 8.0 * s;
        let w = (self.w - gap * (labels.len() - 1) as f32) / labels.len() as f32;
        let mut clicked = None;
        for (i, (label, main)) in labels.iter().enumerate() {
            let at = rect(r.left + i as f32 * (w + gap), r.top + 4.0 * s, w, 32.0 * s);
            if self.ui.button(id((key, i)), label, at, *main) {
                clicked = Some(i);
            }
        }
        clicked
    }

    /// A text box, whose contents the panel keeps. Returns whether Enter was pressed in it.
    pub fn field(&mut self, key: u64, hint: &str, secret: bool) -> bool {
        let s = self.s();
        let r = self.row(40.0);
        let r = RectF { top: r.top + 3.0 * s, bottom: r.bottom - 3.0 * s, ..r };
        let touch = self.ui.touch(key, r);
        let panel = self.panel;
        let mut fields = panel.fields.borrow_mut();
        let field = fields.entry(key).or_default();
        field.secret = secret;
        let text = RectF { left: r.left + 12.0 * s, right: r.right - 12.0 * s, ..r };
        if touch.moved {
            panel.focus.set(Some(key));
            panel.lit.set(true);
            field.click(self.ui.gfx, &self.ui.fonts.text, text, self.ui.pointer.0, self.ui.event == Event::Drag);
        }
        let focused = panel.focus.get() == Some(key);
        self.ui.control(r, touch);
        if focused {
            self.ui.stroke(r, self.ui.t.shape.radius, self.ui.t.colors.accent);
        }
        if let Some(c) = self.ui.canvas {
            panel.order.borrow_mut().push(key);
            let t = self.ui.t;
            let look = Look {
                font: &self.ui.fonts.text,
                text: t.colors.text,
                hint: t.colors.text_disabled,
                selection: t.colors.accent.alpha(0.45),
                caret: t.colors.text,
            };
            let _ = field.draw(c, self.ui.gfx, text, &look, hint, focused && panel.lit.get());
        }
        panel.entered.get() == Some(key)
    }

    pub fn text_of(&self, key: u64) -> String {
        self.panel.fields.borrow().get(&key).map(|f| f.text().to_owned()).unwrap_or_default()
    }

    pub fn set_text(&self, key: u64, text: &str) {
        self.panel.fields.borrow_mut().entry(key).or_default().set(text);
    }

    pub fn focus(&self, key: u64) {
        self.panel.focus.set(Some(key));
    }
}

/// What goes at the left of a row.
#[derive(Clone, Copy)]
pub enum Sign<'a> {
    Glyph(char),
    Picture(Option<&'a Bitmap>),
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Panel;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Rc::from_raw(raw));
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps it alive while it closes itself.
        Rc::increment_strong_count(raw);
        let panel = Rc::from_raw(raw);
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                panel.order.borrow_mut().clear();
                panel.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_ACTIVATE => {
                const INACTIVE: usize = 0;
                if w.0 & 0xFFFF == INACTIVE {
                    panel.close();
                }
            }
            WM_MOUSEMOVE => {
                if panel.pointer.replace(point()) != point() {
                    if w.0 as u32 & MK_LBUTTON.0 != 0 && panel.active.get().is_some() {
                        panel.react(Event::Drag);
                    } else {
                        panel.invalidate();
                    }
                }
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE => {
                panel.pointer.set((-1.0, -1.0));
                panel.invalidate();
            }
            WM_LBUTTONDOWN => {
                SetCapture(hwnd);
                panel.pointer.set(point());
                panel.react(Event::Press);
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                panel.pointer.set(point());
                panel.react(Event::Release);
            }
            WM_MOUSEWHEEL if panel.content.wheel(hiword(w) as f32 / WHEEL_DELTA as f32, panel.pointer.get()) => {
                panel.invalidate();
            }
            WM_MOUSEWHEEL => {
                let last = (panel.length.get() - panel.size.get().1 as f32).max(0.0);
                let distance = -(hiword(w) as f32) / WHEEL_DELTA as f32 * 96.0 * panel.view.scale;
                panel.goal.set((panel.goal.get() + distance).clamp(0.0, last));
                panel.clock.wake();
                panel.invalidate();
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if !panel.on_key(VIRTUAL_KEY(w.0 as u16)) {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
            }
            WM_CHAR => {
                if let Some(focus) = panel.focus.get()
                    && (!key_down(VK_CONTROL.0) || key_down(VK_MENU.0))
                    && panel.fields.borrow_mut().get_mut(&focus).is_some_and(|f| f.typed(w.0 as u16))
                {
                    panel.lit.set(true);
                    panel.invalidate();
                }
            }
            WM_TIMER if w.0 == TIMER_CARET => {
                panel.lit.set(!panel.lit.get());
                if panel.focus.get().is_some() {
                    panel.invalidate();
                }
            }
            WM_TIMER => {
                panel.ticks.set(panel.ticks.get() + 1);
                if panel.content.tick(panel.ticks.get()) {
                    panel.invalidate();
                }
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
