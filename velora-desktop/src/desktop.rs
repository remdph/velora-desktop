//! The icons of the desktop. The wallpaper is under them, in [`Ground`].

use crate::app::{self, Scene};
use crate::ground::Ground;
use crate::items::{self, Item, Positions};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use velora_core::backdrop::bounds;
use velora_core::edit;
use velora_core::gfx::{self, Bitmap, Canvas, Font, RectF, Still, contains, rect};
use velora_core::i18n::tr;
use velora_core::log;
use velora_core::menu::Menu;
use velora_core::{preview, process};
use velora_core::shell::drop::{DropHost, DropTarget, Spot};
use velora_core::shell::images::LoadedImage;
use velora_core::shell::menu::{self as shellmenu, Choice, OWN_IDS};
use velora_core::shell::{self, Pidl};
use velora_core::theme::{self, BLACK, WHITE};
use velora_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Ole::{
    DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, IDropTarget, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{
    SHDoDragDrop, SHGDN_FOREDITING, SHGDN_INFOLDER, SHGDNF,
    SIGDN_PARENTRELATIVEEDITING,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

/// The name it has in Explorer. Programs with a wallpaper of their own put it right behind.
const CLASS: windows::core::PCWSTR = w!("SHELLDLL_DefView");
const TIMER_RELOAD: usize = 1;
const TIMER_VEIL: usize = 2;
pub const RENAME_DONE: u32 = WM_APP + 1;

/// How fast the icons go to their side, and come back. They aim past the edge, so that they do not slow down before
/// they are out.
const LEAVES: f32 = 6.0;
const COMES: f32 = 10.0;
const PAST: f32 = 1.7;
/// The part of the way out where they are no longer seen.
const GONE: f32 = 0.8;

const ID_LARGE: u32 = OWN_IDS + 1;
const ID_MEDIUM: u32 = OWN_IDS + 2;
const ID_SMALL: u32 = OWN_IDS + 3;
const ID_ARRANGE: u32 = OWN_IDS + 4;
const ID_REFRESH: u32 = OWN_IDS + 5;
const ID_EXPLORER: u32 = OWN_IDS + 6;
const ID_SETTINGS: u32 = OWN_IDS + 7;
const ID_TERMINAL: u32 = OWN_IDS + 8;
const ID_WALLPAPER: u32 = OWN_IDS + 9;

/// Icon cells in physical pixels, relative to the window.
///
/// Columns count from the edge the icons start from, so a saved arrangement survives a change of side.
#[derive(Clone, Copy, Default)]
struct Grid {
    /// That edge.
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    columns: i32,
    rows: i32,
    icon: f32,
    scale: f32,
    from_right: bool,
}

impl Grid {
    fn cell(&self, (x, y): (i32, i32)) -> RectF {
        let along = if self.from_right { -(x + 1) } else { x };
        rect(self.x + along as f32 * self.width, self.y + y as f32 * self.height, self.width, self.height)
    }
    fn at(&self, x: f32, y: f32) -> (i32, i32) {
        let along = if self.from_right { self.x - x } else { x - self.x };
        ((along / self.width).floor() as i32, ((y - self.y) / self.height).floor() as i32)
    }
    /// How far to the right they have to go for none of them to be seen in the monitor, by the edge they start from.
    fn way_out(&self, cells: impl Iterator<Item = (i32, i32)>, monitor: &RECT) -> f32 {
        let Some(last) = cells.map(|c| c.0).max() else { return 0.0 };
        let r = self.cell((last, 0));
        if self.from_right { monitor.right as f32 - r.left } else { monitor.left as f32 - r.right }
    }
}

enum Press {
    None,
    Item { index: usize, at: POINT, collapse: bool },
    Marquee { from: POINT, to: POINT, base: Vec<bool> },
}

struct View {
    surface: Still,
    font: Font,
    arrow: Option<Bitmap>,
}

pub struct Desktop {
    /// The window that is not inside any other.
    pub ground: Rc<Ground>,
    hwnd: HWND,
    view: RefCell<Option<View>>,
    items: RefCell<Vec<Item>>,
    grid: Cell<Grid>,
    hover: Cell<Option<usize>>,
    focus: Cell<Option<usize>>,
    drop: Cell<Option<usize>>,
    press: RefCell<Press>,
    drag_from: Cell<Option<POINT>>,
    rename: Cell<Option<(HWND, usize)>>,
    /// The icons are not seen, because of stage mode, and whether they are on their way.
    veiled: Cell<bool>,
    sliding: Cell<bool>,
}

impl Desktop {
    pub fn new(scene: &Scene, preview: bool) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let ground = Ground::new(scene, preview)?;
        let style = WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS;
        // For Windows, a window inside another covers everything behind it unless it is a layer, however clear it is.
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
        let hwnd = create_window(CLASS, "", ex, style, RECT::default(), Some(ground.hwnd))?;
        unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)? };
        ground.set_icons(hwnd);
        let desktop = Rc::new(Self {
            ground,
            hwnd,
            view: RefCell::default(),
            items: RefCell::default(),
            grid: Cell::default(),
            hover: Cell::default(),
            focus: Cell::default(),
            drop: Cell::default(),
            press: RefCell::new(Press::None),
            drag_from: Cell::default(),
            rename: Cell::default(),
            veiled: Cell::default(),
            sliding: Cell::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(desktop.clone()) as isize);
            let host: std::rc::Weak<Self> = Rc::downgrade(&desktop);
            let target: IDropTarget = DropTarget::new(host).into();
            if let Err(e) = RegisterDragDrop(hwnd, &target) {
                log!("drop target: {e}");
            }
        }
        desktop.attach(scene)?;
        desktop.reload();
        unsafe {
            let order = if preview { HWND_TOP } else { HWND_BOTTOM };
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(desktop.ground.hwnd, Some(order), 0, 0, 0, 0, flags);

            let _ = UpdateWindow(hwnd);
        }
        Ok(desktop)
    }

    pub fn close(&self) {
        unsafe {
            let _ = RevokeDragDrop(self.hwnd);
        }
        self.ground.close();
    }

    /// Releases GPU resources before the device is replaced.
    pub fn detach(&self) {
        self.ground.detach();
        self.view.replace(None);
        for item in self.items.borrow_mut().iter_mut() {
            item.bitmap = None;
            item.label = None;
        }
    }

    /// Adapts to new monitors, scaling or GPU device.
    pub fn attach(&self, scene: &Scene) -> Result<()> {
        self.detach();
        let (w, h) = self.ground.attach(scene)?;
        let _ = unsafe { SetWindowPos(self.hwnd, None, 0, 0, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
        let view = View {
            surface: Still::new(&scene.gfx, self.hwnd, w as u32, h as u32, true)?,
            font: Self::font(scene)?,
            arrow: shell::images::shortcut_arrow(&scene.gfx),
        };
        self.view.replace(Some(view));
        self.update_grid(scene);
        self.settle();
        self.arrange();
        self.request_icons();
        self.invalidate();
        Ok(())
    }

    fn font(scene: &Scene) -> Result<Font> {
        let scale = scene.monitors.first().map_or(1.0, |m| m.scale);
        scene.gfx.label_font(&scene.theme.fonts.desktop, scene.theme.desktop.font_size * scale)
    }

    /// Follows changes in the theme and the options.
    pub fn restyle(&self, scene: &Scene) -> Result<()> {
        if let Some(view) = &mut *self.view.borrow_mut() {
            view.font = Self::font(scene)?;
        }
        self.items.borrow_mut().iter_mut().for_each(|i| i.label = None);
        self.update_grid(scene);
        self.reload();
        Ok(())
    }

    /// Recomputes the grid, for example after the dock reserved space.
    pub fn update_grid(&self, scene: &Scene) {
        let Some(primary) = scene.monitors.first() else { return };
        let all = bounds(&scene.monitors);
        let s = primary.scale;
        let area = app::app().icon_area(primary);
        let look = &scene.theme.desktop;
        let icon = look.icon_size;
        // Small icons still need room for their names.
        let (cw, ch) = ((icon.max(48.0) + look.spacing_x) * s, (icon + look.spacing_y) * s);
        let margin = look.margin * s;
        let from_right = scene.config.desktop.side != "left";
        let x = if from_right { (area.right - all.left) as f32 - margin } else { (area.left - all.left) as f32 + margin };
        let y = (area.top - all.top) as f32 + margin;
        self.grid.set(Grid {
            x,
            y,
            width: cw.round(),
            height: ch.round(),
            columns: (((width(&area) as f32 - 2.0 * margin) / cw) as i32).max(1),
            rows: (((height(&area) as f32 - 2.0 * margin) / ch) as i32).max(1),
            icon: (icon * s).round(),
            scale: s,
            from_right,
        });
    }

    pub fn arrange(&self) {
        let grid = self.grid.get();
        if grid.rows > 0 {
            Positions::load().arrange(&mut self.items.borrow_mut(), grid.columns, grid.rows);
            self.invalidate();
        }
    }

    pub fn invalidate(&self) {
        self.ground.follow(&app::app().scene());
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn invalidate_area(&self, r: &RectF) {
        let r = RECT { left: r.left.floor() as i32 - 2, top: r.top.floor() as i32 - 2, right: r.right.ceil() as i32 + 2, bottom: r.bottom.ceil() as i32 + 2 };
        let _ = unsafe { InvalidateRect(Some(self.hwnd), Some(&r), false) };
    }

    /// Paints an item again, and nothing else.
    fn invalidate_item(&self, index: Option<usize>) {
        let items = self.items.borrow();
        let Some(item) = index.and_then(|i| items.get(i)) else { return };
        let mut r = self.inner(item.cell);
        // The name is longer while it is selected.
        if let Some((_, full)) = &item.label {
            r.bottom = r.bottom.max(self.label_top(&r) + gfx::measure(full).1 + 3.0 * self.grid.get().scale);
        }
        self.invalidate_area(&r);
    }

    /// Selects some items and no others, and paints those that change.
    fn select(&self, wanted: impl Fn(usize, &Item) -> bool) {
        let mut changed = Vec::new();
        for (i, item) in self.items.borrow_mut().iter_mut().enumerate() {
            let selected = wanted(i, item);
            if std::mem::replace(&mut item.selected, selected) != selected {
                changed.push(i);
            }
        }
        changed.into_iter().for_each(|i| self.invalidate_item(Some(i)));
    }

    fn set_focus(&self, index: Option<usize>) {
        let before = self.focus.replace(index);
        if before != index {
            self.invalidate_item(before);
            self.invalidate_item(index);
        }
    }

    /// Coalesces bursts of file system events.
    pub fn reload_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_RELOAD, 150, None) };
    }

    pub fn reload(&self) {
        let mut fresh = match items::enumerate(&app::app().scene().config.desktop) {
            Ok(items) => items,
            Err(e) => return log!("enumerate desktop: {e}"),
        };
        let old = self.items.take();
        for item in &mut fresh {
            if let Some(previous) = old.iter().find(|o| o.key == item.key) {
                item.selected = previous.selected;
                // Shown until the new icon arrives.
                item.pixels = previous.pixels.clone();
                item.bitmap = previous.bitmap.clone();
            }
        }
        self.items.replace(fresh);
        self.hover.set(None);
        self.focus.set(None);
        self.drop.set(None);
        self.press.replace(Press::None);
        self.arrange();
        self.request_icons();
    }

    fn request_icons(&self) {
        let size = self.grid.get().icon as u32;
        if size > 0 {
            let app = app::app();
            let icon_only = items::icons_only();
            for item in self.items.borrow().iter() {
                app.loader.request(item.pidl.clone(), item.key.clone(), size, icon_only);
            }
        }
    }

    pub fn set_icon(&self, icon: LoadedImage) {
        if icon.size != self.grid.get().icon as u32 {
            return; // Requested before a size change.
        }
        if let Some(item) = self.items.borrow_mut().iter_mut().find(|i| i.key == icon.key) {
            item.pixels = Some(icon.pixels);
            item.bitmap = None;
        }
        let index = self.items.borrow().iter().position(|i| i.key == icon.key);
        self.invalidate_item(index);
    }

    // Dragging.

    fn dragging(&self) -> bool {
        self.drag_from.get().is_some()
    }

    fn pidl(&self, index: usize) -> Option<Pidl> {
        self.items.borrow().get(index).map(|i| i.pidl.clone())
    }

    /// The item that would receive a drop at this screen position.
    fn drop_item_at(&self, screen: POINT) -> Option<usize> {
        let index = self.hit(self.to_client(screen))?;
        let items = self.items.borrow();
        let item = &items[index];
        (item.drop_target && !(self.dragging() && item.selected)).then_some(index)
    }

    fn highlight_drop(&self, index: Option<usize>) {
        let before = self.drop.replace(index);
        if before != index {
            self.invalidate_item(before);
            self.invalidate_item(index);
        }
    }

    /// Moves the selected icons by the distance dragged, to the nearest free cells.
    fn move_selection(&self, to: POINT) {
        let Some(from) = self.drag_from.get() else { return };
        let grid = self.grid.get();
        let to = self.to_client(to);
        let (ax, ay) = grid.at(from.x as f32, from.y as f32);
        let (bx, by) = grid.at(to.x as f32, to.y as f32);
        let (dx, dy) = (bx - ax, by - ay);
        let mut items = self.items.borrow_mut();
        let mut used: std::collections::HashSet<_> = items.iter().filter(|i| !i.selected).map(|i| i.cell).collect();
        for item in items.iter_mut().filter(|i| i.selected) {
            let want = (
                (item.cell.0 + dx).clamp(0, grid.columns - 1),
                (item.cell.1 + dy).clamp(0, grid.rows - 1),
            );
            let nearest = (0..grid.columns)
                .flat_map(|x| (0..grid.rows).map(move |y| (x, y)))
                .filter(|cell| !used.contains(cell))
                .min_by_key(|(x, y)| (x - want.0).pow(2) + (y - want.1).pow(2));
            if let Some(cell) = nearest {
                item.cell = cell;
            }
            used.insert(item.cell);
        }
        Positions::save(&items);
        drop(items);
        self.invalidate();
    }

    fn to_client(&self, mut p: POINT) -> POINT {
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        p
    }

    fn to_screen(&self, mut p: POINT) -> POINT {
        let _ = unsafe { ClientToScreen(self.hwnd, &mut p) };
        p
    }

    fn inner(&self, cell: (i32, i32)) -> RectF {
        let r = self.grid.get().cell(cell);
        let i = 2.0 * self.grid.get().scale;
        RectF { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i }
    }

    /// The icons go out of the screen by the side they start from, fading on their way, or come back from there.
    pub fn veil(&self, hides: bool) {
        if self.veiled.replace(hides) == hides {
            return;
        }
        self.select_only(None);
        let Some(within) = self.own_monitor() else { return };
        let out = self.grid.get().way_out(self.items.borrow().iter().map(|i| i.cell), &within);
        let moved = match &*self.view.borrow() {
            // Those that were out come from right behind the edge.
            Some(v) if !hides => v.surface.slide((!self.sliding.get()).then_some(out), 0.0, 0.5, COMES, out * GONE, &within),
            Some(v) => v.surface.slide(None, out * PAST, (out * (PAST - 1.0)).abs(), LEAVES, out * GONE, &within),
            None => return,
        };
        match moved {
            Ok(seconds) => {
                self.sliding.set(true);
                unsafe { SetTimer(Some(self.hwnd), TIMER_VEIL, (seconds * 1000.0) as u32 + 30, None) };
            }
            Err(e) => {
                log!("move the icons: {e}");
                self.settle();
            }
        }
    }

    /// Leaves the icons where they have to be: in their place, or so far that not even new ones are seen.
    fn settle(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_VEIL) };
        self.sliding.set(false);
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        let aside = if self.veiled.get() { width(&r) as f32 } else { 0.0 };
        if let Some(view) = &*self.view.borrow()
            && let Err(e) = view.surface.put(aside, None)
        {
            log!("place the icons: {e}");
        }
    }

    /// The monitor with the icons, in this window.
    fn own_monitor(&self) -> Option<RECT> {
        let scene = app::app().scene();
        let (all, r) = (bounds(&scene.monitors), scene.monitors.first()?.rect);
        Some(RECT { left: r.left - all.left, top: r.top - all.top, right: r.right - all.left, bottom: r.bottom - all.top })
    }

    fn hit(&self, p: POINT) -> Option<usize> {
        if self.veiled.get() {
            return None;
        }
        self.items.borrow().iter().position(|i| contains(&self.inner(i.cell), p.x as f32, p.y as f32))
    }

    fn selection(&self) -> Vec<Pidl> {
        self.items.borrow().iter().filter(|i| i.selected).map(|i| i.pidl.clone()).collect()
    }

    fn select_only(&self, index: Option<usize>) {
        self.select(|i, _| Some(i) == index);
        self.set_focus(index);
    }

    // Painting.

    fn paint(&self, area: &RECT) {
        let scene = app::app().scene();
        let result = match &*self.view.borrow() {
            Some(view) => view.surface.draw(area, |c| self.draw(c, view, &scene)),
            None => return,
        };
        if let Err(e) = result {
            log!("paint desktop: {e}");
            app::app().device_lost();
        }
    }

    fn draw(&self, c: &Canvas, view: &View, scene: &Scene) -> Result<()> {
        let mut items = self.items.borrow_mut();
        // Selected labels grow over their neighbours, so they go last.
        for selected in [false, true] {
            for (index, item) in items.iter_mut().enumerate().filter(|(_, i)| i.selected == selected) {
                self.draw_item(c, view, scene, index, item)?;
            }
        }
        if let Press::Marquee { from, to, .. } = &*self.press.borrow() {
            let r = span(*from, *to);
            c.fill(r, scene.theme.colors.accent.alpha(0.25));
            c.stroke_round(r, 0.5, 1.0, scene.theme.colors.accent.alpha(0.9));
        }
        Ok(())
    }

    /// Where the name of an item begins, below its picture.
    fn label_top(&self, frame: &RectF) -> f32 {
        let grid = self.grid.get();
        frame.top + 4.0 * grid.scale + grid.icon + 4.0 * grid.scale
    }

    fn draw_item(&self, c: &Canvas, view: &View, scene: &Scene, index: usize, item: &mut Item) -> Result<()> {
        let grid = self.grid.get();
        let s = grid.scale;
        let mut frame = self.inner(item.cell);
        let text_width = frame.right - frame.left - 4.0 * s;
        if item.label.is_none() {
            let line = scene.theme.desktop.font_size * 1.34 * s;
            let label = |lines: f32| scene.gfx.layout(&item.name, &view.font, text_width, line * lines + 1.0);
            item.label = Some((label(2.0)?, label(6.0)?));
        }
        let (short, full) = item.label.as_ref().unwrap();
        let label = if item.selected { full } else { short };
        let label_top = self.label_top(&frame);
        frame.bottom = frame.bottom.max(label_top + gfx::measure(label).1 + 3.0 * s);

        let hovered = self.hover.get() == Some(index) || self.drop.get() == Some(index);
        let look = &scene.theme.desktop;
        let radius = scene.theme.shape.radius * s;
        let line = (scene.theme.shape.line * s).round();
        let fills = [item.selected.then_some(look.selected), hovered.then_some(look.hover)];
        for fill in fills.into_iter().flatten() {
            c.fill_round(frame, radius, fill);
            c.stroke_round(frame, radius, line, fill.faded(0.8));
        }
        if !item.selected && self.focus.get() == Some(index) && unsafe { GetFocus() } == self.hwnd {
            c.stroke_round(frame, radius, line.max(1.0), look.text.faded(0.35));
        }

        if item.bitmap.is_none() {
            item.bitmap = item.pixels.as_ref().and_then(|p| scene.gfx.bitmap(p).ok());
        }
        let left = ((frame.left + frame.right - grid.icon) / 2.0).round();
        let top = (frame.top + 4.0 * s).round();
        if let Some(bitmap) = &item.bitmap {
            let (w, h) = gfx::bitmap_size(bitmap);
            // Thumbnails keep their proportions and sit on the bottom edge.
            let k = (grid.icon / w.max(h)).min(1.0);
            let (w, h) = ((w * k).round(), (h * k).round());
            let r = rect((left + (grid.icon - w) / 2.0).round(), top + grid.icon - h, w, h);
            c.image(bitmap, r, if item.hidden { 0.5 } else { 1.0 });
        }
        if let Some(arrow) = view.arrow.as_ref().filter(|_| item.link) {
            let size = (32.0 * s).min(grid.icon).round();
            c.image(arrow, rect(left, top + grid.icon - size, size, size), 1.0);
        }

        let x = frame.left + 2.0 * s;
        for (dx, dy, alpha) in [(0.0, 1.0, 0.55), (0.0, 2.0, 0.25), (1.0, 1.0, 0.3), (-1.0, 1.0, 0.3), (0.0, 0.0, 0.3)] {
            c.text(label, x + dx * s, label_top + dy * s, BLACK.alpha(alpha * look.shadow / 100.0));
        }
        c.text(label, x, label_top, look.text);
        Ok(())
    }

    // Mouse.

    fn on_left_down(&self, p: POINT) {
        let _ = unsafe { SetFocus(Some(self.hwnd)) };
        let ctrl = key_down(VK_CONTROL.0);
        let hit = self.hit(p);
        match hit {
            Some(index) => {
                let was_selected = self.items.borrow()[index].selected;
                if ctrl {
                    self.items.borrow_mut()[index].selected = !was_selected;
                    self.invalidate_item(Some(index));
                    self.set_focus(Some(index));
                } else if !was_selected {
                    self.select_only(Some(index));
                }
                // Clicking one of several selected icons only collapses the selection if no drag follows.
                self.press.replace(Press::Item { index, at: p, collapse: was_selected && !ctrl });
            }
            None => {
                if !ctrl {
                    self.select_only(None);
                }
                let base = self.items.borrow().iter().map(|i| i.selected).collect();
                self.press.replace(Press::Marquee { from: p, to: p, base });
            }
        }
        unsafe { SetCapture(self.hwnd) };
    }

    /// Ends what the button was doing, and takes the rectangle away if there was one.
    fn end_press(&self) -> Press {
        let press = self.press.replace(Press::None);
        if let Press::Marquee { from, to, .. } = &press {
            self.invalidate_area(&span(*from, *to));
        }
        press
    }

    fn on_move(&self, p: POINT, button_down: bool) {
        let mut drag = None;
        let mut area = None;
        if !button_down && !matches!(*self.press.borrow(), Press::None) {
            // The button was released where this window could not see it.
            self.on_left_up();
        }
        match &mut *self.press.borrow_mut() {
            Press::Item { at, .. } => {
                let (dx, dy) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
                if (p.x - at.x).abs() > dx || (p.y - at.y).abs() > dy {
                    drag = Some(*at);
                }
            }
            Press::Marquee { from, to, base } => {
                self.invalidate_area(&span(*from, *to));
                *to = p;
                self.invalidate_area(&span(*from, *to));
                area = Some((span(*from, *to), base.clone()));
            }
            Press::None => {
                self.set_hover(self.hit(p));
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.hwnd,
                    dwHoverTime: 0,
                };
                let _ = unsafe { TrackMouseEvent(&mut track) };
            }
        }
        if let Some((area, base)) = area {
            self.select(|i, item| {
                let r = self.inner(item.cell);
                let touched = r.left < area.right && r.right > area.left && r.top < area.bottom && r.bottom > area.top;
                touched || base.get(i) == Some(&true)
            });
        }
        if let Some(from) = drag {
            self.begin_drag(from);
        }
    }

    fn set_hover(&self, index: Option<usize>) {
        let before = self.hover.replace(index);
        if before != index {
            self.invalidate_item(before);
            self.invalidate_item(index);
        }
    }

    fn begin_drag(&self, from: POINT) {
        self.press.replace(Press::None);
        let _ = unsafe { ReleaseCapture() };
        let pidls = self.selection();
        if pidls.is_empty() {
            return;
        }
        self.drag_from.set(Some(from));
        let result = shell::data_object(&pidls).and_then(|data| unsafe {
            SHDoDragDrop(Some(self.hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)
        });
        if let Err(e) = result {
            log!("drag: {e}");
        }
        self.drag_from.set(None);
        self.highlight_drop(None);
    }

    fn on_left_up(&self) {
        // Read first: releasing the capture resets it.
        let press = self.end_press();
        let _ = unsafe { ReleaseCapture() };
        match press {
            Press::Item { index, collapse: true, .. } => self.select_only(Some(index)),
            // A click on the wallpaper, and not a rectangle.
            Press::Marquee { from, to, .. } if (from.x - to.x).abs() + (from.y - to.y).abs() < 6 && !key_down(VK_CONTROL.0) => {
                let app = app::app();
                if app.is_stage_on() && app.scene().config.stage.click {
                    velora_core::process::ask_spaces(velora_core::ipc::SpacesOrder::Desktop);
                }
            }
            _ => {}
        }
    }

    fn on_context_menu(&self, l: LPARAM) {
        let (hit, at) = if shellmenu::keyboard_position(l) {
            let index = self.items.borrow().iter().position(|i| i.selected);
            let cell = index.map_or((0, 0), |i| self.items.borrow()[i].cell);
            let r = self.inner(cell);
            (index, self.to_screen(POINT { x: (r.left + r.right) as i32 / 2, y: (r.top + r.bottom) as i32 / 2 }))
        } else {
            let at = point_from(l);
            (self.hit(self.to_client(at)), at)
        };
        match hit {
            Some(index) => {
                if !self.items.borrow()[index].selected {
                    self.select_only(Some(index));
                }
                if let Choice::Rename = shellmenu::for_items(self.hwnd, &self.selection(), at, &|verb| {
                    matches!(verb, "open" | "explore" | "opennewwindow") && self.open_folders()
                }) {
                    self.begin_rename();
                }
                self.reload_soon();
            }
            None => {
                self.select_only(None);
                self.background_menu(at);
            }
        }
    }

    fn background_menu(&self, at: POINT) {
        let Ok(folder) = items::desktop_folder() else { return };
        let scene = app::app().scene();
        let size = scene.theme.desktop.icon_size as u32;
        let choice = shellmenu::for_background(
            self.hwnd,
            &folder,
            at,
            |menu| {
                let view = Menu::new();
                view.check(size >= 96, ID_LARGE, tr("Large icons", "Iconos grandes"))
                    .check((48..96).contains(&size), ID_MEDIUM, tr("Medium icons", "Iconos medianos"))
                    .check(size < 48, ID_SMALL, tr("Small icons", "Iconos pequeños"));
                menu.submenu(tr("View", "Ver"), view)
                    .glyph('\u{E8A9}')
                    .item(ID_ARRANGE, tr("Arrange icons", "Organizar iconos"))
                    .glyph('\u{E8CB}')
                    .item(ID_REFRESH, tr("Refresh", "Actualizar"))
                    .glyph('\u{E72C}');
            },
            |menu| {
                menu.item(ID_TERMINAL, tr("Open in Terminal", "Abrir en Terminal")).glyph('\u{E756}');
                menu.item(ID_WALLPAPER, tr("Change wallpaper…", "Cambiar el fondo de pantalla…")).glyph('\u{E91B}');
                menu.item(ID_SETTINGS, tr("Personalize Velora", "Personalizar Velora")).glyph('\u{E771}');
                menu.item(ID_EXPLORER, tr("Switch to the Windows desktop", "Cambiar al escritorio de Windows")).glyph('\u{E7F4}');
            },
        );
        // Everything that shows the setting hears about it, this window included.
        let resize = |size: u32| theme::edit(&scene.theme.id, "desktop.icon_size", Some(size.into()));
        match choice {
            Choice::Own(ID_LARGE) => resize(96),
            Choice::Own(ID_MEDIUM) => resize(48),
            Choice::Own(ID_SMALL) => resize(32),
            Choice::Own(ID_ARRANGE) => {
                Positions::forget();
                self.arrange();
            }
            Choice::Own(ID_REFRESH) => self.reload(),
            Choice::Own(ID_TERMINAL) => {
                process::open_terminal(items::desktop_dirs().first().map(String::as_str));
            }
            Choice::Own(ID_WALLPAPER) => {
                process::open_velora_settings("desktop");
            }
            Choice::Own(ID_SETTINGS) => {
                process::open_velora_settings("");
            }
            Choice::Own(ID_EXPLORER) => app::request(velora_core::ipc::Command::UseExplorer),
            Choice::Done => self.reload_soon(),
            _ => {}
        }
    }

    // Keyboard.

    fn on_key(&self, key: VIRTUAL_KEY) {
        let ctrl = key_down(VK_CONTROL.0);
        match key {
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                match key {
                    VK_LEFT => self.move_focus(-1, 0),
                    VK_RIGHT => self.move_focus(1, 0),
                    VK_UP => self.move_focus(0, -1),
                    _ => self.move_focus(0, 1),
                }
                // What is being shown changes with what is chosen.
                if preview::is_looking() {
                    self.look();
                }
            }
            VK_SPACE => self.look(),
            VK_RETURN => self.open_selection(),
            VK_F2 => self.begin_rename(),
            VK_F5 => self.reload(),
            VK_ESCAPE => self.select_only(None),
            VK_DELETE => {
                let selection = self.selection();
                if !selection.is_empty() {
                    // The shell checks Shift itself to delete permanently.
                    shellmenu::run_verb(self.hwnd, &selection, "delete");
                    self.reload_soon();
                }
            }
            VK_A if ctrl => {
                self.select(|_, _| true);
            }
            VK_C | VK_X if ctrl => {
                let selection = self.selection();
                if !selection.is_empty() {
                    shellmenu::run_verb(self.hwnd, &selection, if key == VK_C { "copy" } else { "cut" });
                }
            }
            VK_V if ctrl => {
                if let Ok(folder) = items::desktop_folder() {
                    shellmenu::run_folder_verb(self.hwnd, &folder, "paste");
                }
            }
            _ => {}
        }
    }

    /// Shows what is chosen without opening it.
    fn look(&self) {
        let paths: Vec<String> = self.selection().iter().filter_map(Pidl::path).collect();
        preview::look(self.ground.hwnd, &paths);
    }

    fn on_char(&self, c: char) {
        if c.is_control() || c == ' ' {
            return;
        }
        let items = self.items.borrow();
        let typed = c.to_lowercase().next();
        let start = self.focus.get().map_or(0, |i| i + 1);
        let next = (0..items.len())
            .map(|i| (start + i) % items.len())
            .find(|&i| items[i].name.chars().next().and_then(|n| n.to_lowercase().next()) == typed);
        drop(items);
        if next.is_some() {
            self.select_only(next);
        }
    }

    /// Selects the closest icon in the given direction.
    fn move_focus(&self, dx: i32, dy: i32) {
        // Columns run the other way when they start from the right.
        let dx = if self.grid.get().from_right { -dx } else { dx };
        let next = {
            let items = self.items.borrow();
            match self.focus.get().and_then(|i| items.get(i)) {
                None => (!items.is_empty()).then_some(0),
                Some(current) => {
                    let (cx, cy) = current.cell;
                    items
                        .iter()
                        .enumerate()
                        .filter_map(|(i, item)| {
                            let (x, y) = (item.cell.0 - cx, item.cell.1 - cy);
                            let (ahead, aside) = if dx != 0 { (x * dx, y.abs()) } else { (y * dy, x.abs()) };
                            (ahead > 0).then_some((ahead + aside * 3, i))
                        })
                        .min()
                        .map(|(_, i)| i)
                }
            }
        };
        if next.is_some() {
            self.select_only(next);
        }
    }

    fn open_selection(&self) {
        let selection = self.selection();
        if !selection.is_empty() && !self.open_folders() {
            shellmenu::open(self.hwnd, &selection);
        }
    }

    /// Opens the selection in Velora Files when it is all folders. Returns whether it was.
    fn open_folders(&self) -> bool {
        let folders: Option<Vec<Pidl>> = self.selection().iter().map(shell::as_folder).collect();
        let Some(folders) = folders.filter(|f| !f.is_empty()) else { return false };
        folders.iter().all(|f| process::open_folder(&f.parsing_name()))
    }

    // Renaming.

    fn begin_rename(&self) {
        let Some(index) = self.items.borrow().iter().position(|i| i.selected) else { return };
        let Some(pidl) = self.pidl(index) else { return };
        let grid = self.grid.get();
        let s = grid.scale;
        let r = self.inner(self.items.borrow()[index].cell);
        let top = r.top + 8.0 * s + grid.icon;
        let extra = 24.0 * s;
        let origin = self.to_screen(POINT { x: (r.left - extra) as i32, y: top as i32 });
        let area = RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + (r.right - r.left + 2.0 * extra) as i32,
            bottom: origin.y + (22.0 * s) as i32,
        };
        let Ok(name) = pidl.name(SIGDN_PARENTRELATIVEEDITING) else { return };
        // Like Explorer, leave the extension out of the initial selection.
        let folder = self.items.borrow()[index].folder;
        let stem = if folder { None } else { name.rfind('.').filter(|&i| i > 0) };
        let end = stem.map_or(-1, |i| name[..i].encode_utf16().count() as i32);
        let options = edit::Options {
            text: &name,
            area,
            font: "Segoe UI",
            px: 12.0 * s,
            centered: true,
            border: true,
            selection: (0, end),
            background: WHITE,
            foreground: BLACK,
            paths: false,
            message: RENAME_DONE,
        };
        match edit::open(self.hwnd, &options) {
            Ok(edit) => self.rename.set(Some((edit, index))),
            Err(e) => log!("rename: {e}"),
        }
    }

    fn end_rename(&self, commit: bool) {
        let Some((edit, index)) = self.rename.take() else { return };
        let name = edit::close(edit);
        if commit
            && !name.trim().is_empty()
            && let Some(pidl) = self.pidl(index)
        {
            let result = items::desktop_folder().and_then(|folder| unsafe {
                let flags = SHGDNF(SHGDN_INFOLDER.0 | SHGDN_FOREDITING.0);
                folder.SetNameOf(Some(self.hwnd), pidl.as_ptr(), &HSTRING::from(name.trim()), flags, None)
            });
            if let Err(e) = result {
                log!("rename to {name}: {e}");
            }
            self.reload_soon();
        }
    }
}

/// Drop spot for the empty desktop; items use their index.
const EMPTY: Spot = Spot::MAX;

impl DropHost for Desktop {
    fn hwnd(&self) -> HWND {
        self.hwnd
    }
    fn spot_at(&self, screen: POINT) -> Option<Spot> {
        Some(self.drop_item_at(screen).map_or(EMPTY, |i| i as Spot))
    }
    fn target(&self, spot: Spot) -> Option<IDropTarget> {
        match spot {
            EMPTY if self.dragging() => None, // Rearranging icons; the files stay where they are.
            EMPTY => unsafe { items::desktop_folder().ok()?.CreateViewObject(self.hwnd) }.ok(),
            index => shell::ui_object(&[self.pidl(index as usize)?]).ok(),
        }
    }
    fn highlight(&self, spot: Option<Spot>) {
        self.highlight_drop(spot.filter(|s| *s != EMPTY).map(|s| s as usize));
    }
    fn accepts(&self, spot: Spot) -> bool {
        spot == EMPTY && self.dragging()
    }
    fn drop_here(&self, _: Spot, screen: POINT) {
        self.move_selection(screen);
    }
    fn dropped(&self) {
        self.reload_soon();
    }
}

/// The rectangle between two corners.
fn span(a: POINT, b: POINT) -> RectF {
    RectF {
        left: a.x.min(b.x) as f32,
        top: a.y.min(b.y) as f32,
        right: a.x.max(b.x) as f32,
        bottom: a.y.max(b.y) as f32,
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if velora_core::win::is_for_an_installer(msg, l) {
            return LRESULT(0);
        }
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Desktop;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let desktop = Rc::from_raw(raw);
        if let Some(result) = shellmenu::forward(msg, w, l) {
            return result;
        }
        match msg {
            WM_PAINT => {
                let mut area = RECT::default();
                let _ = GetUpdateRect(hwnd, Some(&mut area), false);
                let _ = ValidateRect(Some(hwnd), None);
                desktop.paint(&area);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEMOVE => desktop.on_move(point_from(l), w.0 as u32 & MK_LBUTTON.0 != 0),
            WM_MOUSELEAVE => desktop.set_hover(None),
            WM_LBUTTONDOWN => desktop.on_left_down(point_from(l)),
            WM_LBUTTONUP => desktop.on_left_up(),
            WM_LBUTTONDBLCLK => {
                if desktop.hit(point_from(l)).is_some() {
                    desktop.open_selection();
                }
            }
            WM_CAPTURECHANGED => drop(desktop.end_press()),
            WM_CONTEXTMENU => desktop.on_context_menu(l),
            WM_KEYDOWN => desktop.on_key(VIRTUAL_KEY(w.0 as u16)),
            WM_CHAR => desktop.on_char(char::from_u32(w.0 as u32).unwrap_or('\0')),
            WM_SETFOCUS | WM_KILLFOCUS => desktop.invalidate_item(desktop.focus.get()),
            WM_TIMER if w.0 == TIMER_VEIL => desktop.settle(),
            WM_TIMER if w.0 == TIMER_RELOAD => {
                let _ = KillTimer(Some(hwnd), TIMER_RELOAD);
                // Reloading would invalidate the item being dragged or renamed.
                if desktop.dragging() || desktop.rename.get().is_some() {
                    desktop.reload_soon();
                } else {
                    desktop.reload();
                }
            }
            WM_CTLCOLOREDIT => return edit::colors(w),
            RENAME_DONE if desktop.rename.get().is_some_and(|(edit, _)| edit.0 as isize == l.0) => {
                desktop.end_rename(w.0 != edit::CANCELLED)
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                desktop.detach();
                drop(Rc::from_raw(raw));
                return DefWindowProcW(hwnd, msg, w, l);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(from_right: bool) -> Grid {
        let x = if from_right { 1900.0 } else { 20.0 };
        Grid { x, y: 50.0, width: 110.0, height: 140.0, columns: 17, rows: 7, icon: 72.0, scale: 1.5, from_right }
    }

    #[test]
    fn a_point_in_a_cell_leads_back_to_it() {
        for side in [false, true] {
            let g = grid(side);
            for cell in [(0, 0), (3, 2), (16, 6)] {
                let r = g.cell(cell);
                assert_eq!(g.at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), cell);
            }
        }
    }

    #[test]
    fn the_first_column_touches_the_chosen_edge() {
        assert_eq!(grid(true).cell((0, 0)).right, 1900.0);
        assert_eq!(grid(false).cell((0, 0)).left, 20.0);
        assert!(grid(true).cell((1, 0)).right < grid(true).cell((0, 0)).right);
    }

    #[test]
    fn the_icons_leave_by_the_edge_they_start_from() {
        let monitor = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        for side in [false, true] {
            let g = grid(side);
            let out = g.way_out([(0, 4), (2, 1), (1, 0)].into_iter(), &monitor);
            assert_eq!(out > 0.0, side);
            for column in 0..3 {
                let r = g.cell((column, 0));
                assert!(r.left + out >= 1920.0 || r.right + out <= 0.0, "{side} {column}");
            }
            assert_eq!(g.way_out(std::iter::empty(), &monitor), 0.0);
        }
    }
}
