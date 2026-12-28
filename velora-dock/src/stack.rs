//! The panel that shows what is inside a folder of the dock, newest first, without opening a window.

use crate::apps::Folder;
use std::cell::{Cell, RefCell};
use std::os::windows::fs::MetadataExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;
use velora_core::backdrop::Monitor;
use velora_core::fade;
use velora_core::gfx::{self, Bitmap, Canvas, Font, Gfx, Pixels, RectF, Surface, contains, rect};
use velora_core::i18n::tr;
use velora_core::material::{self, Applied, Material, Shape};
use velora_core::shell::images::ImageLoader;
use velora_core::shell::menu as shellmenu;
use velora_core::shell::{self, Pidl};
use velora_core::theme::Theme;
use velora_core::win::*;
use velora_core::{log, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::SHDoDragDrop;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Velora.Stack");
const MSG_IMAGE: u32 = WM_APP + 1;
/// Device-independent pixels.
const HEADER: f32 = 44.0;
const PADDING: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Open,
    Item(usize),
    /// The last cell, when not everything fits.
    More,
}

struct Entry {
    name: String,
    path: PathBuf,
    pixels: Option<Pixels>,
    bitmap: Option<Bitmap>,
}

struct Fonts {
    title: Font,
    label: Font,
    text: Font,
    glyphs: Font,
}

pub struct Stack {
    pub hwnd: HWND,
    /// Id of the dock folder this belongs to.
    pub id: u32,
    title: String,
    path: String,
    gfx: Rc<Gfx>,
    theme: Theme,
    scale: f32,
    surface: Surface,
    fonts: Fonts,
    applied: Applied,
    _material: Material,
    _loader: ImageLoader,
    entries: RefCell<Vec<Entry>>,
    hidden: usize,
    columns: usize,
    size: (f32, f32),
    hover: Cell<Option<Spot>>,
    press: Cell<Option<(Spot, POINT)>>,
    /// A menu or a drag keeps the panel open while another window is in front.
    busy: Cell<bool>,
    closed: Cell<bool>,
}

/// Visible contents of a folder in the order the user prefers.
fn list(path: &str, order: &str) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf, SystemTime)> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let data = e.metadata().ok()?;
            let unseen = (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM).0;
            if data.file_attributes() & unseen != 0 {
                return None;
            }
            Some((e.file_name().to_string_lossy().into_owned(), e.path(), data.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
        })
        .collect();
    let kind = |name: &str| name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    match order {
        "name" => found.sort_by_key(|(name, ..)| name.to_lowercase()),
        "kind" => found.sort_by_key(|(name, ..)| (kind(name), name.to_lowercase())),
        _ => found.sort_by_key(|(.., time)| std::cmp::Reverse(*time)),
    }
    found.into_iter().map(|(name, path, _)| (name, path)).collect()
}

impl Stack {
    /// Opens above `anchor`, the middle of the dock icon on screen.
    pub fn open(
        folder: &Folder,
        anchor: POINT,
        gfx: Rc<Gfx>,
        theme: &Theme,
        monitor: &Monitor,
        order: &str,
    ) -> Result<Rc<Self>> {
        let Folder { id, name: title, path } = folder;
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let s = monitor.scale;
        let look = &theme.stack;
        let all = list(path, order);
        let limit = (look.columns * look.rows) as usize;
        let shown = if all.len() > limit { limit - 1 } else { all.len() };
        let cells = all.len().min(limit).max(1);
        let columns = cells.min(look.columns as usize);
        let rows = cells.div_ceil(columns);
        let cell = (look.cell_width.max(look.icon_size + 16.0) * s, Self::cell_height(theme) * s);
        let w = (columns as f32 * cell.0 + 2.0 * PADDING * s).max(300.0 * s).round();
        let h = ((HEADER + PADDING) * s + rows as f32 * cell.1).round();
        let m = monitor.rect;
        let gap = (8.0 * s) as i32;
        let left = (anchor.x - w as i32 / 2).clamp(m.left + gap, (m.right - w as i32 - gap).max(m.left + gap));
        let top = (anchor.y - gap - h as i32).max(m.top + gap);
        let area = RECT { left, top, right: left + w as i32, bottom: top + h as i32 };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, title, ex, WS_POPUP, area, None)?;
        let material = Material::new(hwnd);
        let applied = material.apply(theme, &theme.dock.material, Shape::Floating(look.radius), s);
        material.resize(w, h);
        let loader = ImageLoader::new(hwnd, MSG_IMAGE, 2);
        let mut entries = Vec::new();
        for (name, path) in all.iter().take(shown) {
            entries.push(Entry { name: name.clone(), path: path.clone(), pixels: None, bitmap: None });
        }
        // The loader serves the latest request first.
        for (i, entry) in entries.iter().enumerate().rev() {
            if let Ok(pidl) = Pidl::parse(&entry.path.to_string_lossy()) {
                loader.request(pidl, i.to_string(), (look.icon_size * s).round() as u32, false);
            }
        }
        let font = &theme.fonts.text;
        let stack = Rc::new(Self {
            hwnd,
            id: *id,
            title: title.clone(),
            path: path.clone(),
            surface: Surface::new(&gfx, hwnd, w as u32, h as u32, true)?,
            fonts: Fonts {
                title: gfx.font(font, (look.font_size + 2.0) * s, gfx::SEMIBOLD)?,
                label: gfx.label_font(font, look.font_size * s)?,
                text: gfx.font(font, look.font_size * s, gfx::REGULAR)?,
                glyphs: gfx.font(&theme.fonts.icons, 14.0 * s, gfx::REGULAR)?,
            },
            gfx,
            theme: theme.clone(),
            scale: s,
            applied,
            _material: material,
            _loader: loader,
            entries: RefCell::new(entries),
            hidden: all.len() - shown,
            columns,
            size: (w, h),
            hover: Cell::default(),
            press: Cell::default(),
            busy: Cell::default(),
            closed: Cell::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(stack.clone()) as isize);
            fade::appear(hwnd, (0, (12.0 * s) as i32));
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(stack)
    }

    pub fn is_open(&self) -> bool {
        !self.closed.get()
    }

    pub fn close(&self) {
        if !self.closed.replace(true) {
            fade::vanish(self.hwnd);
        }
    }

    fn cell_height(theme: &Theme) -> f32 {
        theme.stack.icon_size + theme.stack.font_size * 2.7 + 22.0
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    // Geometry.

    fn open_button(&self) -> RectF {
        let s = self.scale;
        rect(self.size.0 - 42.0 * s, 8.0 * s, 32.0 * s, 28.0 * s)
    }

    fn cell(&self, index: usize) -> RectF {
        let s = self.scale;
        let look = &self.theme.stack;
        let (w, h) = (look.cell_width.max(look.icon_size + 16.0) * s, Self::cell_height(&self.theme) * s);
        let left = (self.size.0 - self.columns as f32 * w) / 2.0;
        rect(left + (index % self.columns) as f32 * w, HEADER * s + (index / self.columns) as f32 * h, w, h)
    }

    fn hit(&self, p: POINT) -> Option<Spot> {
        let (x, y) = (p.x as f32, p.y as f32);
        if contains(&self.open_button(), x, y) {
            return Some(Spot::Open);
        }
        let count = self.entries.borrow().len();
        let more = usize::from(self.hidden > 0);
        let index = (0..count + more).find(|&i| contains(&self.cell(i), x, y))?;
        Some(if index == count { Spot::More } else { Spot::Item(index) })
    }

    // Painting.

    fn paint(&self) {
        if let Err(e) = self.surface.draw(|c| self.draw(c)) {
            log!("stack: {e}");
            self.close();
        }
    }

    fn draw(&self, c: &Canvas) -> Result<()> {
        let (s, t) = (self.scale, &self.theme);
        let (w, h) = self.size;
        self.applied.draw(c, w, h);
        let title = self.gfx.layout(&self.title, &self.fonts.title, w - 70.0 * s, HEADER * s)?;
        c.text(&title, 16.0 * s, 0.0, t.bar.text);
        let button = self.open_button();
        let corner = t.shape.radius * s;
        if self.hover.get() == Some(Spot::Open) {
            c.fill_round(button, corner, t.colors.hover);
        }
        let glyph = self.gfx.layout("\u{E8A7}", &self.fonts.glyphs, 40.0 * s, button.bottom - button.top)?;
        c.text(&glyph, button.left + (button.right - button.left - gfx::measure(&glyph).0) / 2.0, button.top, t.bar.text);

        let icon = (t.stack.icon_size * s).round();
        let mut entries = self.entries.borrow_mut();
        if entries.is_empty() {
            let text = self.gfx.layout(tr("This folder is empty.", "Esta carpeta está vacía."), &self.fonts.text, w, 40.0 * s)?;
            c.text(&text, ((w - gfx::measure(&text).0) / 2.0).round(), HEADER * s + 20.0 * s, t.colors.text_secondary);
            return Ok(());
        }
        for (i, entry) in entries.iter_mut().enumerate() {
            let cell = self.cell(i);
            if self.hover.get() == Some(Spot::Item(i)) {
                let r = rect(cell.left + 2.0 * s, cell.top + 1.0 * s, cell.right - cell.left - 4.0 * s, cell.bottom - cell.top - 2.0 * s);
                c.fill_round(r, corner, t.colors.hover);
            }
            if entry.bitmap.is_none() {
                entry.bitmap = entry.pixels.as_ref().and_then(|p| self.gfx.bitmap(p).ok());
            }
            if let Some(bitmap) = &entry.bitmap {
                let (bw, bh) = gfx::bitmap_size(bitmap);
                let k = (icon / bw.max(bh)).min(1.0);
                let (bw, bh) = ((bw * k).round(), (bh * k).round());
                let x = ((cell.left + cell.right - bw) / 2.0).round();
                c.image(bitmap, rect(x, (cell.top + 8.0 * s + (icon - bh) / 2.0).round(), bw, bh), 1.0);
            }
            let room = cell.right - cell.left - 10.0 * s;
            let label = self.gfx.layout(&entry.name, &self.fonts.label, room, t.stack.font_size * 2.7 * s)?;
            c.text(&label, cell.left + 5.0 * s, cell.top + 12.0 * s + icon, t.bar.text);
        }
        if self.hidden > 0 {
            let cell = self.cell(entries.len());
            if self.hover.get() == Some(Spot::More) {
                c.fill_round(cell, corner, t.colors.hover);
            }
            let text = format!("+{}", self.hidden);
            let text = self.gfx.layout(&text, &self.fonts.title, cell.right - cell.left, cell.bottom - cell.top)?;
            let x = cell.left + (cell.right - cell.left - gfx::measure(&text).0) / 2.0;
            c.text(&text, x.round(), cell.top, t.colors.text_secondary);
        }
        Ok(())
    }

    // Input.

    fn pidl(&self, index: usize) -> Option<Pidl> {
        let path = self.entries.borrow().get(index)?.path.clone();
        Pidl::parse(&path.to_string_lossy()).ok()
    }

    fn activate(&self, spot: Spot) {
        let item = match spot {
            Spot::Item(index) => self.pidl(index),
            Spot::Open | Spot::More => None,
        };
        // Closed first, so that whatever opens comes to the front.
        self.close();
        match item {
            Some(pidl) => match shell::as_folder(&pidl) {
                Some(folder) => {
                    process::open_folder(&folder.parsing_name());
                }
                None => {
                    shellmenu::set_directory(Some(&self.path));
                    shellmenu::open(HWND::default(), &[pidl]);
                }
            },
            None => {
                process::open_folder(&self.path);
            }
        }
    }

    fn on_move(&self, p: POINT, down: bool) {
        if let Some((Spot::Item(index), at)) = self.press.get().filter(|_| down) {
            let threshold = unsafe { GetSystemMetrics(SM_CXDRAG) } * 2;
            if (p.x - at.x).abs() > threshold || (p.y - at.y).abs() > threshold {
                self.press.set(None);
                self.drag_out(index);
                return;
            }
        }
        let hit = self.hit(p);
        if self.hover.replace(hit) != hit {
            self.invalidate();
        }
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    fn drag_out(&self, index: usize) {
        let Some(pidl) = self.pidl(index) else { return };
        self.busy.set(true);
        let result = shell::data_object(&[pidl]).and_then(|data| unsafe {
            SHDoDragDrop(Some(self.hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)
        });
        if let Err(e) = result {
            log!("drag from stack: {e}");
        }
        self.close();
    }

    fn on_context_menu(&self, at: POINT) {
        let mut p = at;
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        let Some(Spot::Item(index)) = self.hit(p) else { return };
        let Some(pidl) = self.pidl(index) else { return };
        self.busy.set(true);
        let choice = shellmenu::for_items(self.hwnd, std::slice::from_ref(&pidl), at, &|verb| {
            let folder = matches!(verb, "open" | "explore").then(|| shell::as_folder(&pidl)).flatten();
            folder.is_some_and(|f| process::open_folder(&f.parsing_name()))
        });
        self.busy.set(false);
        if matches!(choice, shellmenu::Choice::Rename) {
            // Names are edited where there is room for it.
            process::reveal(&pidl.parsing_name());
        }
        if !matches!(choice, shellmenu::Choice::None) {
            self.close();
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Stack;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps the object alive while it closes itself.
        Rc::increment_strong_count(raw);
        let stack = Rc::from_raw(raw);
        if let Some(result) = shellmenu::forward(msg, w, l) {
            return result;
        }
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                stack.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_ACTIVATE => {
                const INACTIVE: usize = 0;
                if w.0 & 0xFFFF == INACTIVE && !stack.busy.get() {
                    stack.close();
                }
            }
            WM_MOUSEMOVE => stack.on_move(point_from(l), w.0 & 1 != 0),
            WM_MOUSELEAVE => {
                stack.hover.set(None);
                stack.invalidate();
            }
            WM_LBUTTONDOWN => stack.press.set(stack.hit(point_from(l)).map(|spot| (spot, point_from(l)))),
            WM_LBUTTONUP => {
                let pressed = stack.press.take().map(|(spot, _)| spot);
                if let Some(spot) = stack.hit(point_from(l)).filter(|s| Some(*s) == pressed) {
                    stack.activate(spot);
                }
            }
            WM_CONTEXTMENU => stack.on_context_menu(point_from(l)),
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => stack.close(),
            MSG_IMAGE => {
                let image = ImageLoader::receive(l);
                let index = image.key.parse::<usize>().unwrap_or(usize::MAX);
                if let Some(entry) = stack.entries.borrow_mut().get_mut(index) {
                    entry.pixels = Some(image.pixels);
                }
                stack.invalidate();
            }
            WM_NCDESTROY => {
                stack.closed.set(true);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(raw));
                return DefWindowProcW(hwnd, msg, w, l);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
