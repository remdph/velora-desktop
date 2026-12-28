//! A PDF document: draws its pages, reads what they say, fills in its forms and writes it again with the changes.
//!
//! Everything here happens on one thread, that of [`crate::engine`]: PDFium cannot be used from two at once.
//!
//! Pages are measured in points from their top left corner, the way they are seen. Inside the PDF they start at the
//! bottom, may be turned and may begin anywhere: [`Pdf::page`] works out how to go from one to the other.

use crate::geometry::{Affine, Point, size};
use crate::marks::{BLACK, Form, Letters, Mark, Step, Tint, YELLOW};
use crate::pdfium::{self, Api, Area, FormHost, H, Matrix, Moment, Pause, Quad, Reader, Spot, Writer};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{CString, c_char, c_void};
use std::sync::Arc;
use std::time::{Duration, Instant};
use velora_core::gfx::{self, Gfx, Pixels, RectF};
use velora_core::ink::DASHES;
use velora_core::log;
use windows::Win32::Graphics::DirectWrite::{IDWriteFontFile, IDWriteFontFileStream};
use windows::Win32::Graphics::Gdi::{CREATE_FONT_PACKAGE_SUBSET_ENCODING, CREATE_FONT_PACKAGE_SUBSET_PLATFORM, CreateFontPackage};
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree, CoTaskMemRealloc};
use windows::Win32::System::SystemInformation::GetLocalTime;

/// Where the marks of Velora are written down, so that they can be changed again.
const OWN: &str = "VeloraMark";

const ANNOTATIONS: i32 = 0x01;
const BGRX: i32 = 3;
const TO_BE_CONTINUED: i32 = 1;
const PRINTED: i32 = 1 << 2;
const HIDDEN: i32 = 1 << 1;

const TEXT: i32 = 1;
const LINK: i32 = 2;
const HIGHLIGHT: i32 = 9;
const UNDERLINE: i32 = 10;
const STRIKEOUT: i32 = 12;
const STAMP: i32 = 13;
const INK: i32 = 15;
const POPUP: i32 = 16;
const WIDGET: i32 = 20;

#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// It has one, or the one given is not it.
    Password,
    Damaged,
    /// The engine is missing.
    Engine,
}

#[derive(Clone, Copy, Debug)]
pub struct Letter {
    pub letter: char,
    pub area: RectF,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A page, and how far down.
    Page(usize, Option<f32>),
    Address(String),
}

#[derive(Clone, Debug)]
pub struct Link {
    pub area: RectF,
    pub to: Target,
}

/// Something another program wrote on the page.
#[derive(Clone, Debug)]
pub struct Remark {
    /// Its place among all of the page.
    pub index: usize,
    pub kind: i32,
    pub area: RectF,
    pub lines: Vec<RectF>,
    pub tint: Option<Tint>,
    pub text: String,
}

impl Remark {
    /// What it would be if it was ours, to name it.
    pub fn form(&self) -> Option<Form> {
        match self.kind {
            TEXT => Some(Form::Note),
            HIGHLIGHT => Some(Form::Highlight),
            UNDERLINE => Some(Form::Underline),
            STRIKEOUT => Some(Form::Strike),
            _ => None,
        }
    }
}

/// What the user did to a remark.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Gone,
    Tint(Tint),
}

/// What a page says.
#[derive(Clone, Debug, Default)]
pub struct Content {
    pub letters: Vec<Letter>,
    pub links: Vec<Link>,
    pub remarks: Vec<Remark>,
    /// Those that Velora wrote another day.
    pub marks: Vec<Mark>,
    /// Where something can be filled in.
    pub fields: Vec<RectF>,
}

/// An entry of the table of contents.
#[derive(Clone, Debug)]
pub struct Entry {
    pub title: String,
    pub depth: usize,
    pub to: Option<Target>,
}

#[derive(Clone, Debug, Default)]
pub struct About {
    pub version: String,
    /// Names and values, in the order they are shown.
    pub facts: Vec<(&'static str, String)>,
    pub locked: bool,
    pub may_copy: bool,
    pub may_change: bool,
    pub signed: bool,
}

struct Sheet {
    page: H,
    size: Point,
    /// From the inside of the PDF to how it is seen.
    seen: Affine,
    used: Cell<u64>,
}

#[derive(Default)]
struct Forms {
    /// Pages whose look has changed.
    dirty: bool,
    changed: bool,
    cursor: i32,
    timers: Vec<(i32, Duration, unsafe extern "C" fn(i32), Instant)>,
    next_timer: i32,
    /// Pages in memory, by their document and place.
    pages: HashMap<(usize, i32), usize>,
    current: usize,
}

thread_local!(static FORMS: RefCell<Forms> = RefCell::default());

mod host {
    //! What forms ask of the program that shows them.

    use super::*;

    pub unsafe extern "C" fn invalidate(_: *mut FormHost, _: H, _: f64, _: f64, _: f64, _: f64) {
        FORMS.with_borrow_mut(|f| f.dirty = true);
    }

    pub unsafe extern "C" fn cursor(_: *mut FormHost, kind: i32) {
        FORMS.with_borrow_mut(|f| f.cursor = kind);
    }

    pub unsafe extern "C" fn timer(_: *mut FormHost, ms: i32, call: unsafe extern "C" fn(i32)) -> i32 {
        FORMS.with_borrow_mut(|f| {
            f.next_timer += 1;
            let every = Duration::from_millis(ms.max(10) as u64);
            f.timers.push((f.next_timer, every, call, Instant::now() + every));
            f.next_timer
        })
    }

    pub unsafe extern "C" fn end_timer(_: *mut FormHost, id: i32) {
        FORMS.with_borrow_mut(|f| f.timers.retain(|t| t.0 != id));
    }

    pub unsafe extern "C" fn now(_: *mut FormHost) -> Moment {
        let t = unsafe { GetLocalTime() };
        Moment([t.wYear, t.wMonth, t.wDayOfWeek, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds])
    }

    pub unsafe extern "C" fn changed(_: *mut FormHost) {
        FORMS.with_borrow_mut(|f| f.changed = true);
    }

    pub unsafe extern "C" fn page(_: *mut FormHost, doc: H, index: i32) -> H {
        FORMS.with_borrow(|f| f.pages.get(&(doc as usize, index)).copied().unwrap_or(0) as H)
    }

    pub unsafe extern "C" fn current_page(_: *mut FormHost, _: H) -> H {
        FORMS.with_borrow(|f| f.current as H)
    }

    pub unsafe extern "C" fn rotation(_: *mut FormHost, _: H) -> i32 {
        0
    }

    pub unsafe extern "C" fn named_action(_: *mut FormHost, _: *const c_char) {}
}

/// Calls the timers of forms whose time has come, which is how the caret blinks, and says how long until the next.
pub fn tick() -> Option<Duration> {
    let now = Instant::now();
    let due: Vec<(i32, unsafe extern "C" fn(i32))> = FORMS.with_borrow_mut(|f| {
        let due = f.timers.iter().filter(|t| t.3 <= now).map(|t| (t.0, t.2)).collect();
        f.timers.iter_mut().filter(|t| t.3 <= now).for_each(|t| t.3 = now + t.1);
        due
    });
    due.into_iter().for_each(|(id, call)| unsafe { call(id) });
    FORMS.with_borrow(|f| f.timers.iter().map(|t| t.3.saturating_duration_since(now)).min())
}

/// Whether a form has to be drawn again, and whether something was written in it.
pub fn form_news() -> (bool, bool) {
    FORMS.with_borrow_mut(|f| (std::mem::take(&mut f.dirty), std::mem::take(&mut f.changed)))
}

/// What happens to a form.
#[derive(Clone, Debug, PartialEq)]
pub enum Touch {
    Move(Point),
    Down(Point),
    Up(Point),
    Double(Point),
    /// A key, with the modifiers as Windows tells them.
    Key(i32, i32),
    Letter(u32),
    Paste(String),
    Leave,
}

pub struct Pdf {
    api: &'static Api,
    doc: H,
    form: H,
    _host: Box<FormHost>,
    /// The document reads from it all the time.
    _data: Arc<Vec<u8>>,
    password: Option<CString>,
    sheets: RefCell<HashMap<usize, Sheet>>,
    clock: Cell<u64>,
    /// Marks taken out of the pages already opened, to paint them here.
    own: RefCell<HashMap<usize, Vec<Mark>>>,
    dressed: RefCell<HashMap<usize, HashMap<usize, Dress>>>,
    /// Fonts brought to it, by their name, whether they are bold and italic: all that is written with each, and the font.
    fonts: RefCell<HashMap<FontName, (String, H)>>,
}

/// The family, and whether it is bold and italic.
type FontName = (String, bool, bool);

/// What was done to a remark of others.
#[derive(Default)]
struct Dress {
    gone: bool,
    /// The colour it had, when it has another now.
    before: Option<Tint>,
}

/// Pages kept open. Opening one again takes a while.
const OPEN_PAGES: usize = 24;

impl Drop for Pdf {
    fn drop(&mut self) {
        let sheets = std::mem::take(&mut *self.sheets.borrow_mut());
        sheets.into_iter().for_each(|(i, s)| self.close(i, &s));
        let fonts = std::mem::take(&mut *self.fonts.borrow_mut());
        unsafe {
            fonts.into_values().filter(|f| !f.1.is_null()).for_each(|f| (self.api.FPDFFont_Close)(f.1));
            if !self.form.is_null() {
                (self.api.FPDFDOC_ExitFormFillEnvironment)(self.form);
            }
            (self.api.FPDF_CloseDocument)(self.doc);
        }
    }
}

impl Pdf {
    pub fn open(data: Arc<Vec<u8>>, password: Option<&str>) -> Result<Self, Refusal> {
        let api = pdfium::api().ok_or(Refusal::Engine)?;
        let password = password.and_then(|p| CString::new(p).ok());
        unsafe {
            let doc = (api.FPDF_LoadMemDocument64)(data.as_ptr(), data.len(), password.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()));
            if doc.is_null() {
                const PASSWORD: u32 = 4;
                return Err(if (api.FPDF_GetLastError)() == PASSWORD { Refusal::Password } else { Refusal::Damaged });
            }
            Ok(Self::with(api, doc, data, password))
        }
    }

    fn with(api: &'static Api, doc: H, data: Arc<Vec<u8>>, password: Option<CString>) -> Self {
        let mut host = Box::new(FormHost {
            version: 1,
            release: 0,
            invalidate: host::invalidate,
            selected: 0,
            cursor: host::cursor,
            timer: host::timer,
            end_timer: host::end_timer,
            now: host::now,
            changed: host::changed,
            page: host::page,
            current_page: host::current_page,
            rotation: host::rotation,
            named_action: host::named_action,
            focus: 0,
            web: 0,
            go_to: 0,
            script: 0,
            rest: [0; 24],
        });
        let form = unsafe { (api.FPDFDOC_InitFormFillEnvironment)(doc, &mut *host) };
        if !form.is_null() {
            unsafe { (api.FPDF_SetFormFieldHighlightColor)(form, 0, 0x4C9FE8) };
        }
        Self { api, doc, form, _host: host, _data: data, password, sheets: RefCell::default(), clock: Cell::default(), own: RefCell::default(), dressed: RefCell::default(), fonts: RefCell::default() }
    }

    pub fn count(&self) -> usize {
        unsafe { (self.api.FPDF_GetPageCount)(self.doc) }.max(0) as usize
    }

    /// How large each page is, without opening them.
    pub fn sizes(&self) -> Vec<Point> {
        let one = |i| {
            let mut s = pdfium::Size::default();
            let known = unsafe { (self.api.FPDF_GetPageSizeByIndexF)(self.doc, i as i32, &mut s) } != 0;
            if known && s.width > 0.0 && s.height > 0.0 { (s.width, s.height) } else { (612.0, 792.0) }
        };
        (0..self.count()).map(one).collect()
    }

    /// What it calls its pages, when they are not simply numbered.
    pub fn labels(&self) -> Vec<Option<String>> {
        let one = |i: usize| {
            let label = pdfium::text(|b, n| unsafe { (self.api.FPDF_GetPageLabel)(self.doc, i as i32, b, n) });
            (!label.is_empty() && label != (i + 1).to_string()).then_some(label)
        };
        (0..self.count()).map(one).collect()
    }

    fn close(&self, index: usize, sheet: &Sheet) {
        unsafe {
            if !self.form.is_null() {
                (self.api.FORM_OnBeforeClosePage)(sheet.page, self.form);
            }
            (self.api.FPDF_ClosePage)(sheet.page);
        }
        FORMS.with_borrow_mut(|f| f.pages.remove(&(self.doc as usize, index as i32)));
    }

    /// Opens a page, or finds it open, and does something with it.
    fn page<R>(&self, index: usize, f: impl FnOnce(&Sheet) -> R) -> Option<R> {
        let api = self.api;
        self.clock.set(self.clock.get() + 1);
        if !self.sheets.borrow().contains_key(&index) {
            let page = unsafe { (api.FPDF_LoadPage)(self.doc, index as i32) };
            if page.is_null() {
                log!("page {} cannot be opened", index + 1);
                return None;
            }
            let sheet = Sheet { page, size: unsafe { ((api.FPDF_GetPageWidthF)(page), (api.FPDF_GetPageHeightF)(page)) }, seen: self.seen(page), used: Cell::default() };
            FORMS.with_borrow_mut(|f| f.pages.insert((self.doc as usize, index as i32), page as usize));
            if !self.form.is_null() {
                unsafe { (api.FORM_OnAfterLoadPage)(page, self.form) };
            }
            self.take_out(index, &sheet);
            let mut sheets = self.sheets.borrow_mut();
            if sheets.len() >= OPEN_PAGES
                && let Some(oldest) = sheets.iter().min_by_key(|(_, s)| s.used.get()).map(|(i, _)| *i)
                && let Some(old) = sheets.remove(&oldest)
            {
                self.close(oldest, &old);
            }
            sheets.insert(index, sheet);
        }
        let sheets = self.sheets.borrow();
        let sheet = sheets.get(&index)?;
        sheet.used.set(self.clock.get());
        FORMS.with_borrow_mut(|f| f.current = sheet.page as usize);
        Some(f(sheet))
    }

    /// Asks where three points go. It answers in whole numbers, so they are asked in thousandths.
    fn seen(&self, page: H) -> Affine {
        const FINE: f32 = 1000.0;
        let (w, h) = unsafe { ((self.api.FPDF_GetPageWidthF)(page), (self.api.FPDF_GetPageHeightF)(page)) };
        let at = |x: f64, y: f64| {
            let (mut dx, mut dy) = (0, 0);
            unsafe { (self.api.FPDF_PageToDevice)(page, 0, 0, (w * FINE) as i32, (h * FINE) as i32, 0, x, y, &mut dx, &mut dy) };
            (dx as f32 / FINE, dy as f32 / FINE)
        };
        let (o, x, y) = (at(0.0, 0.0), at(500.0, 0.0), at(0.0, 500.0));
        Affine { a: (x.0 - o.0) / 500.0, b: (x.1 - o.1) / 500.0, c: (y.0 - o.0) / 500.0, d: (y.1 - o.1) / 500.0, e: o.0, f: o.1 }
    }

    // Drawing.

    /// Draws a part of a page. `whole` is what the entire page measures in pixels, and `from` where the part starts. It
    /// stops half way, and gives nothing, when `stop` says so.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, index: usize, turn: u8, whole: (i32, i32), from: (i32, i32), part: (u32, u32), fields: bool, stop: &dyn Fn() -> bool) -> Option<Pixels> {
        unsafe extern "C" fn asked(pause: *mut Pause) -> i32 {
            let stop = unsafe { &*((*pause).user as *const &dyn Fn() -> bool) };
            stop() as i32
        }
        let (w, h) = (part.0.max(1), part.1.max(1));
        let mut data = vec![255u8; (w * h * 4) as usize];
        let done = self.page(index, |sheet| unsafe {
            let api = self.api;
            let bitmap = (api.FPDFBitmap_CreateEx)(w as i32, h as i32, BGRX, data.as_mut_ptr(), (w * 4) as i32);
            if bitmap.is_null() {
                return false;
            }
            let mut pause = Pause { version: 1, stop: asked, user: (&raw const stop) as *mut c_void };
            let (x, y, turn) = (-from.0, -from.1, turn as i32);
            let state = (api.FPDF_RenderPageBitmap_Start)(bitmap, sheet.page, x, y, whole.0, whole.1, turn, ANNOTATIONS, &mut pause);
            (api.FPDF_RenderPage_Close)(sheet.page);
            if state != TO_BE_CONTINUED && !self.form.is_null() {
                (api.FPDF_SetFormFieldHighlightAlpha)(self.form, if fields { 56 } else { 0 });
                (api.FPDF_FFLDraw)(self.form, bitmap, sheet.page, x, y, whole.0, whole.1, turn, 0);
            }
            (api.FPDFBitmap_Destroy)(bitmap);
            state != TO_BE_CONTINUED
        })?;
        // The fourth byte is left as it falls.
        data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        done.then_some(Pixels { width: w, height: h, data })
    }

    // Reading.

    pub fn content(&self, index: usize) -> Content {
        let read = |sheet: &Sheet| {
            let mut content = Content { letters: self.letters(sheet), links: self.links(sheet), remarks: self.remarks(sheet), ..Content::default() };
            content.fields = self.annotations(sheet.page).iter().filter(|a| a.kind() == WIDGET).map(|a| sheet.seen.area(&a.area())).collect();
            content.marks = self.own.borrow().get(&index).cloned().unwrap_or_default();
            // What was changed is told as it was: the changes are known where they are made.
            if let Some(changes) = self.dressed.borrow().get(&index) {
                for r in &mut content.remarks {
                    r.tint = changes.get(&r.index).and_then(|d| d.before).or(r.tint);
                }
            }
            content
        };
        self.page(index, read).unwrap_or_default()
    }

    fn letters(&self, sheet: &Sheet) -> Vec<Letter> {
        let api = self.api;
        unsafe {
            let text = (api.FPDFText_LoadPage)(sheet.page);
            if text.is_null() {
                return Vec::new();
            }
            let count = (api.FPDFText_CountChars)(text).max(0);
            let mut out: Vec<Letter> = Vec::with_capacity(count as usize);
            let mut half = None;
            for i in 0..count {
                let code = (api.FPDFText_GetUnicode)(text, i);
                let letter = match (half.take(), code) {
                    (_, 0xD800..=0xDBFF) => {
                        half = Some(code);
                        continue;
                    }
                    (Some(high), 0xDC00..=0xDFFF) => char::from_u32(0x10000 + ((high - 0xD800) << 10) + (code - 0xDC00)),
                    _ => char::from_u32(code),
                };
                // A hyphen at the end of a line, as the engine tells it.
                let letter = match letter {
                    Some('\u{2}' | '\u{FFFE}') => '-',
                    Some('\0') | None => continue,
                    Some(c) => c,
                };
                let mut r = Area::default();
                let known = (api.FPDFText_GetLooseCharBox)(text, i, &mut r) != 0 && (r.right != r.left || r.top != r.bottom);
                let area = if known {
                    sheet.seen.area(&RectF { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
                } else {
                    // Spaces and ends of line that the engine adds are nowhere: right after the one before.
                    out.last().map_or(RectF::default(), |l| RectF { left: l.area.right, ..l.area })
                };
                out.push(Letter { letter, area });
            }
            (api.FPDFText_ClosePage)(text);
            out
        }
    }

    fn target(&self, dest: H, action: H) -> Option<Target> {
        const GO_TO: u32 = 1;
        const ADDRESS: u32 = 3;
        let api = self.api;
        unsafe {
            let kind = if action.is_null() { 0 } else { (api.FPDFAction_GetType)(action) };
            if kind == ADDRESS {
                let n = (api.FPDFAction_GetURIPath)(self.doc, action, std::ptr::null_mut(), 0);
                let mut buffer = vec![0u8; n as usize];
                (api.FPDFAction_GetURIPath)(self.doc, action, buffer.as_mut_ptr(), n);
                let address = String::from_utf8_lossy(&buffer).trim_end_matches('\0').to_owned();
                return is_safe(&address).then_some(Target::Address(address));
            }
            let dest = if dest.is_null() && kind == GO_TO { (api.FPDFAction_GetDest)(self.doc, action) } else { dest };
            if dest.is_null() {
                return None;
            }
            let page = usize::try_from((api.FPDFDest_GetDestPageIndex)(self.doc, dest)).ok()?;
            let (mut has_x, mut has_y, mut has_zoom, mut x, mut y, mut zoom) = (0, 0, 0, 0.0, 0.0, 0.0);
            (api.FPDFDest_GetLocationInPage)(dest, &mut has_x, &mut has_y, &mut has_zoom, &mut x, &mut y, &mut zoom);
            // The page may not be open, and opening all of them to know where they start would take too long.
            let height = self.sheets.borrow().get(&page).map(|s| s.seen.at((x, y)).1);
            let height = height.or_else(|| {
                let mut s = pdfium::Size::default();
                ((api.FPDF_GetPageSizeByIndexF)(self.doc, page as i32, &mut s) != 0).then_some(s.height - y)
            });
            Some(Target::Page(page, height.filter(|_| has_y != 0)))
        }
    }

    fn links(&self, sheet: &Sheet) -> Vec<Link> {
        let api = self.api;
        let mut out = Vec::new();
        unsafe {
            let (mut at, mut link) = (0, std::ptr::null_mut());
            while (api.FPDFLink_Enumerate)(sheet.page, &mut at, &mut link) != 0 {
                let mut r = Area::default();
                if (api.FPDFLink_GetAnnotRect)(link, &mut r) != 0
                    && let Some(to) = self.target((api.FPDFLink_GetDest)(self.doc, link), (api.FPDFLink_GetAction)(link))
                {
                    out.push(Link { area: sheet.seen.area(&RectF { left: r.left, top: r.top, right: r.right, bottom: r.bottom }), to });
                }
            }
            // Addresses that are only written.
            let text = (api.FPDFText_LoadPage)(sheet.page);
            if text.is_null() {
                return out;
            }
            let web = (api.FPDFLink_LoadWebLinks)(text);
            for i in 0..(api.FPDFLink_CountWebLinks)(web).max(0) {
                let n = (api.FPDFLink_GetURL)(web, i, std::ptr::null_mut(), 0).max(0);
                let mut buffer = vec![0u16; n as usize + 1];
                (api.FPDFLink_GetURL)(web, i, buffer.as_mut_ptr(), n);
                let address = String::from_utf16_lossy(&buffer).trim_end_matches('\0').to_owned();
                if !is_safe(&address) {
                    continue;
                }
                for r in 0..(api.FPDFLink_CountRects)(web, i).max(0) {
                    let (mut left, mut top, mut right, mut bottom) = (0.0, 0.0, 0.0, 0.0);
                    if (api.FPDFLink_GetRect)(web, i, r, &mut left, &mut top, &mut right, &mut bottom) != 0 {
                        let area = RectF { left: left as f32, top: top as f32, right: right as f32, bottom: bottom as f32 };
                        out.push(Link { area: sheet.seen.area(&area), to: Target::Address(address.clone()) });
                    }
                }
            }
            (api.FPDFLink_CloseWebLinks)(web);
            (api.FPDFText_ClosePage)(text);
        }
        out
    }

    fn annotations(&self, page: H) -> Vec<Annotation> {
        let count = unsafe { (self.api.FPDFPage_GetAnnotCount)(page) };
        (0..count).filter_map(|i| Annotation::of(self.api, page, i)).collect()
    }

    fn remarks(&self, sheet: &Sheet) -> Vec<Remark> {
        let known = |a: &Annotation| ![LINK, POPUP, WIDGET].contains(&a.kind());
        let one = |(index, a): (usize, Annotation)| Remark {
            index,
            kind: a.kind(),
            area: sheet.seen.area(&a.area()),
            lines: a.quads().iter().map(|q| sheet.seen.area(q)).collect(),
            tint: a.tint(),
            text: a.string("Contents"),
        };
        self.annotations(sheet.page).into_iter().enumerate().filter(|(_, a)| known(a)).map(one).collect()
    }

    /// Takes the marks of Velora out of a page that has just been opened: from here on, it is Velora who paints them.
    fn take_out(&self, index: usize, sheet: &Sheet) {
        let mut found = Vec::new();
        for (i, a) in self.annotations(sheet.page).iter().enumerate().rev() {
            if !a.has(OWN) {
                continue;
            }
            match serde_json::from_str::<Mark>(&a.string(OWN)) {
                Ok(mark) => found.push((i, mark)),
                Err(e) => log!("mark of another version: {e}"),
            }
        }
        for (i, _) in &found {
            unsafe { (self.api.FPDFPage_RemoveAnnot)(sheet.page, *i as i32) };
        }
        found.reverse();
        // When it is opened again there is nothing left to take out.
        self.own.borrow_mut().entry(index).or_default().extend(found.into_iter().map(|(_, m)| m));
    }

    /// Shows what was done to the remarks of a page, and only that: what was undone goes back to how it was.
    pub fn dress(&self, index: usize, changes: &HashMap<usize, Change>) {
        self.page(index, |sheet| {
            let mut all = self.dressed.borrow_mut();
            let now = all.entry(index).or_default();
            for (i, a) in self.annotations(sheet.page).iter().enumerate() {
                let (change, dress) = (changes.get(&i), now.entry(i).or_default());
                let gone = change == Some(&Change::Gone);
                if dress.gone != gone {
                    a.hide(gone);
                    dress.gone = gone;
                }
                if let Some(Change::Tint(t)) = change {
                    if dress.before.is_none() {
                        // While it has a drawing, it does not say what colour it is.
                        a.forget_drawing();
                        dress.before = Some(a.tint().unwrap_or(YELLOW));
                    }
                    a.set_tint(*t);
                } else if let Some(before) = dress.before.take() {
                    a.set_tint(before);
                }
            }
        });
    }

    /// The table of contents.
    pub fn outline(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        self.branch(std::ptr::null_mut(), 0, &mut out, &mut HashSet::new());
        out
    }

    fn branch(&self, parent: H, depth: usize, out: &mut Vec<Entry>, seen: &mut HashSet<usize>) {
        let api = self.api;
        unsafe {
            let mut at = (api.FPDFBookmark_GetFirstChild)(self.doc, parent);
            // A damaged one may go round in circles.
            while !at.is_null() && depth < 12 && out.len() < 20_000 && seen.insert(at as usize) {
                let title = pdfium::text(|b, n| (api.FPDFBookmark_GetTitle)(at, b, n));
                let to = self.target((api.FPDFBookmark_GetDest)(self.doc, at), (api.FPDFBookmark_GetAction)(at));
                out.push(Entry { title: title.split_whitespace().collect::<Vec<_>>().join(" "), depth, to });
                self.branch(at, depth + 1, out, seen);
                at = (api.FPDFBookmark_GetNextSibling)(self.doc, at);
            }
        }
    }

    pub fn about(&self) -> About {
        let api = self.api;
        let fact = |tag: &str| {
            let name = CString::new(tag).unwrap_or_default();
            pdfium::text(|b, n| unsafe { (api.FPDF_GetMetaText)(self.doc, name.as_ptr(), b, n) })
        };
        let mut version = 0;
        unsafe { (api.FPDF_GetFileVersion)(self.doc, &mut version) };
        let may = unsafe { (api.FPDF_GetDocPermissions)(self.doc) };
        let facts = ["Title", "Author", "Subject", "Keywords", "Creator", "Producer", "CreationDate", "ModDate"];
        About {
            version: format!("{}.{}", version / 10, version % 10),
            facts: facts.into_iter().map(|f| (f, if f.ends_with("Date") { date(&fact(f)) } else { fact(f) })).filter(|f| !f.1.trim().is_empty()).collect(),
            locked: unsafe { (api.FPDF_GetSecurityHandlerRevision)(self.doc) } >= 0,
            may_copy: may & 1 << 4 != 0,
            may_change: may & 1 << 3 != 0,
            signed: unsafe { (api.FPDF_GetSignatureCount)(self.doc) } > 0,
        }
    }

    // Forms.

    /// Passes something on to the forms. Returns whether they wanted it, and the pointer they ask for.
    pub fn touch(&self, index: usize, touch: &Touch) -> (bool, i32) {
        if self.form.is_null() {
            return (false, 0);
        }
        let (api, form) = (self.api, self.form);
        let wanted = self.page(index, |s| unsafe {
            let at = |p: &Point| {
                let (x, y) = s.seen.inverse().at(*p);
                (x as f64, y as f64)
            };
            match touch {
                Touch::Move(p) => (api.FORM_OnMouseMove)(form, s.page, 0, at(p).0, at(p).1),
                Touch::Down(p) => (api.FORM_OnLButtonDown)(form, s.page, 0, at(p).0, at(p).1),
                Touch::Up(p) => (api.FORM_OnLButtonUp)(form, s.page, 0, at(p).0, at(p).1),
                Touch::Double(p) => (api.FORM_OnLButtonDoubleClick)(form, s.page, 0, at(p).0, at(p).1),
                Touch::Key(key, with) => (api.FORM_OnKeyDown)(form, s.page, *key, *with),
                Touch::Letter(c) => (api.FORM_OnChar)(form, s.page, *c as i32, 0),
                Touch::Paste(text) => {
                    (api.FORM_ReplaceSelection)(form, s.page, pdfium::wide(text).as_ptr());
                    1
                }
                Touch::Leave => (api.FORM_ForceToKillFocus)(form),
            }
        });
        (wanted.unwrap_or(0) != 0, FORMS.with_borrow(|f| f.cursor))
    }

    pub fn field_selection(&self, index: usize) -> String {
        if self.form.is_null() {
            return String::new();
        }
        self.page(index, |s| pdfium::text(|b, n| unsafe { (self.api.FORM_GetSelectedText)(self.form, s.page, b, n) })).unwrap_or_default()
    }

    pub fn select_field(&self, index: usize) {
        self.page(index, |s| unsafe { (self.api.FORM_SelectAllText)(self.form, s.page) });
    }

    // Writing.

    /// The whole document as a file.
    pub fn write(&self) -> Result<Vec<u8>, String> {
        unsafe extern "C" fn block(to: *mut Writer, data: *const u8, length: u32) -> i32 {
            unsafe { (*to).data.extend_from_slice(std::slice::from_raw_parts(data, length as usize)) };
            1
        }
        const WHOLE: u32 = 1 << 1;
        const SUBSET_FONTS: u32 = 1 << 3;
        let mut to = Writer { version: 1, write: block, data: Vec::new() };
        let done = unsafe { (self.api.FPDF_SaveAsCopy)(self.doc, &mut to, WHOLE | SUBSET_FONTS) } != 0;
        if done && !to.data.is_empty() { Ok(to.data) } else { Err("the PDF engine could not write it".into()) }
    }

    /// Another one with the same in it, to change it without touching this one.
    fn copy(&self) -> Result<Self, String> {
        unsafe { (self.api.FORM_ForceToKillFocus)(self.form) };
        let password = self.password.as_ref().and_then(|p| p.to_str().ok());
        Self::open(Arc::new(self.write()?), password).map_err(|e| format!("reading what was written: {e:?}"))
    }

    /// Takes away what was hidden, instead of leaving it there hidden.
    fn settle(&self, from: &Pdf) {
        for (index, changes) in from.dressed.borrow().iter() {
            let gone: Vec<usize> = changes.iter().filter(|(_, d)| d.gone).map(|(i, _)| *i).collect();
            self.page(*index, |s| {
                let mut gone = gone;
                gone.sort_by(|a, b| b.cmp(a));
                gone.iter().for_each(|i| {
                    let _ = unsafe { (self.api.FPDFPage_RemoveAnnot)(s.page, *i as i32) };
                });
            });
        }
    }

    fn add(&self, sheet: &Sheet, mark: &Mark, gfx: &Gfx) -> Result<(), String> {
        let api = self.api;
        let inside = sheet.seen.inverse();
        let area = |r: &RectF| {
            let r = inside.area(r);
            Area { left: r.left, top: r.bottom, right: r.right, bottom: r.top }
        };
        let kind = match mark.form {
            Form::Highlight => HIGHLIGHT,
            Form::Underline => UNDERLINE,
            Form::Strike => STRIKEOUT,
            Form::Note => TEXT,
            Form::Sketch => INK,
            _ => STAMP,
        };
        let a = Annotation { api, handle: unsafe { (api.FPDFPage_CreateAnnot)(sheet.page, kind) } };
        if a.handle.is_null() {
            return Err(format!("{:?} cannot be written", mark.form));
        }
        let own = serde_json::to_string(mark).map_err(|e| e.to_string())?;
        unsafe {
            (api.FPDFAnnot_SetRect)(a.handle, &area(&mark.bounds()));
            (api.FPDFAnnot_SetFlags)(a.handle, PRINTED);
        }
        a.set_string(OWN, &own);
        if !mark.text.is_empty() {
            a.set_string("Contents", &mark.text);
        }
        if mark.form.is_on_text() || mark.form == Form::Note {
            let tint = mark.line.unwrap_or(YELLOW);
            a.set_tint(tint);
            for r in mark.boxes() {
                let corners = [(r.left, r.top), (r.right, r.top), (r.left, r.bottom), (r.right, r.bottom)].map(|p| inside.at(p));
                let quad = Quad { points: corners.map(|p| Spot { x: p.0, y: p.1 }) };
                unsafe { (api.FPDFAnnot_AppendAttachmentPoints)(a.handle, &quad) };
            }
            if matches!(mark.form, Form::Underline | Form::Strike) {
                // Without a drawing, engines draw the line below as the page is inside, although it may be turned.
                let mut drawing = format!("{:.3} {:.3} {:.3} RG", tint[0] as f32 / 255.0, tint[1] as f32 / 255.0, tint[2] as f32 / 255.0);
                for r in mark.boxes() {
                    let (y, thick) = mark.rule(&r);
                    let (from, to) = (inside.at((r.left, y)), inside.at((r.right, y)));
                    drawing += &format!(" {:.3} w {:.3} {:.3} m {:.3} {:.3} l S", thick * inside.factor(), from.0, from.1, to.0, to.1);
                }
                unsafe { (api.FPDFAnnot_SetAP)(a.handle, 0, pdfium::wide(&drawing).as_ptr()) };
            }
            return Ok(());
        }
        if mark.form == Form::Sketch {
            a.set_tint(mark.line.unwrap_or(BLACK));
            unsafe { (api.FPDFAnnot_SetBorder)(a.handle, 0.0, 0.0, mark.width) };
            for stroke in &mark.strokes {
                let r = mark.frame();
                let (w, h) = size(&r);
                let points: Vec<Spot> = stroke.iter().map(|p| inside.at((r.left + p.0 * w, r.top + p.1 * h))).map(|(x, y)| Spot { x, y }).collect();
                unsafe { (api.FPDFAnnot_AddInkStroke)(a.handle, points.as_ptr(), points.len()) };
            }
        }
        for object in self.objects(mark, inside, gfx)? {
            if unsafe { (api.FPDFAnnot_AppendObject)(a.handle, object) } == 0 {
                unsafe { (api.FPDFPageObj_Destroy)(object) };
                return Err(format!("{:?} cannot be drawn", mark.form));
            }
        }
        Ok(())
    }

    /// What draws a mark, inside the PDF.
    fn objects(&self, mark: &Mark, inside: Affine, gfx: &Gfx) -> Result<Vec<H>, String> {
        let api = self.api;
        let scale = inside.factor();
        let fill_of = |object: H, t: Tint| {
            let _ = unsafe { (api.FPDFPageObj_SetFillColor)(object, t[0] as u32, t[1] as u32, t[2] as u32, t[3] as u32) };
        };
        let trace = |steps: &[Step]| unsafe {
            let first = match steps.first() {
                Some(Step::Move(p)) => inside.at(*p),
                _ => (0.0, 0.0),
            };
            let path = (api.FPDFPageObj_CreateNewPath)(first.0, first.1);
            for step in &steps[1.min(steps.len())..] {
                match *step {
                    Step::Move(p) => (api.FPDFPath_MoveTo)(path, inside.at(p).0, inside.at(p).1),
                    Step::Line(p) => (api.FPDFPath_LineTo)(path, inside.at(p).0, inside.at(p).1),
                    Step::Curve(a, b, p) => {
                        let (a, b, p) = (inside.at(a), inside.at(b), inside.at(p));
                        (api.FPDFPath_BezierTo)(path, a.0, a.1, b.0, b.1, p.0, p.1)
                    }
                    Step::Close => (api.FPDFPath_Close)(path),
                };
            }
            path
        };
        const NO_FILL: i32 = 0;
        const FILL: i32 = 2;
        if mark.form == Form::Text {
            let mut out = Vec::new();
            if let Some(fill) = mark.fill {
                let plate = Mark { form: Form::Box, ..Mark::new(Form::Box, mark.from) };
                let r = crate::geometry::grown(&mark.frame(), mark.letters.size * 0.25);
                let path = trace(&Mark { from: (r.left, r.top), to: (r.right, r.bottom), ..plate }.outline());
                unsafe { (api.FPDFPath_SetDrawMode)(path, FILL, 0) };
                fill_of(path, fill);
                out.push(path);
            }
            out.extend(self.written(mark, inside, gfx)?);
            return Ok(out);
        }
        let solid = mark.form == Form::Arrow;
        let fill = if solid { mark.line } else { mark.fill };
        let line = mark.line.filter(|_| !solid && mark.width > 0.0);
        let path = trace(&mark.outline());
        unsafe {
            (api.FPDFPath_SetDrawMode)(path, if fill.is_some() { FILL } else { NO_FILL }, line.is_some() as i32);
            if let Some(t) = fill {
                fill_of(path, t);
            }
            if let Some(t) = line {
                (api.FPDFPageObj_SetStrokeColor)(path, t[0] as u32, t[1] as u32, t[2] as u32, t[3] as u32);
                (api.FPDFPageObj_SetStrokeWidth)(path, mark.width * scale);
                const ROUND: i32 = 1;
                (api.FPDFPageObj_SetLineJoin)(path, ROUND);
                (api.FPDFPageObj_SetLineCap)(path, ROUND);
                if mark.dashed {
                    let dashes = DASHES.map(|d| d * mark.width * scale);
                    (api.FPDFPageObj_SetDashArray)(path, dashes.as_ptr(), dashes.len(), 0.0);
                }
            }
        }
        Ok(vec![path])
    }

    /// The lines of a text, as text: it can be looked for and copied anywhere.
    fn written(&self, mark: &Mark, inside: Affine, gfx: &Gfx) -> Result<Vec<H>, String> {
        let api = self.api;
        let letters = &mark.letters;
        let font = self.font(letters, &mark.text, gfx)?;
        let t = mark.line.unwrap_or(BLACK);
        let mut out = Vec::new();
        for (text, at) in mark.written(gfx).map_err(|e| e.to_string())? {
            unsafe {
                let object = (api.FPDFPageObj_CreateTextObj)(self.doc, font, letters.size);
                (api.FPDFText_SetText)(object, pdfium::wide(&text).as_ptr());
                (api.FPDFPageObj_SetFillColor)(object, t[0] as u32, t[1] as u32, t[2] as u32, t[3] as u32);
                // Letters are drawn upwards, and the page is measured downwards.
                let m = Affine { d: -1.0, ..Affine::SAME }.then(Affine::shift(at.0, at.1)).then(inside);
                (api.FPDFPageObj_SetMatrix)(object, &Matrix { a: m.a, b: m.b, c: m.c, d: m.d, e: m.e, f: m.f });
                out.push(object);
            }
            if letters.underline {
                let width = gfx.layout(&text, &gfx.font(&letters.family, letters.size, if letters.bold { gfx::SEMIBOLD } else { gfx::REGULAR }).map_err(|e| e.to_string())?, 1e5, 1e3).map_or(0.0, |l| gfx::measure(&l).0);
                let y = at.1 + letters.size * 0.12;
                let rule = Mark { to: (at.0 + width, y), width: letters.size * 0.06, line: mark.line.or(Some(BLACK)), ..Mark::new(Form::Line, (at.0, y)) };
                out.extend(self.objects(&rule, inside, gfx)?);
            }
        }
        Ok(out)
    }

    /// Says what is going to be written, so that each font comes only once and with all it needs.
    fn announce<'a>(&self, marks: impl Iterator<Item = &'a Mark>) {
        let mut fonts = self.fonts.borrow_mut();
        for m in marks.filter(|m| m.form == Form::Text) {
            let l = &m.letters;
            fonts.entry((l.family.clone(), l.bold, l.italic)).or_insert_with(|| (String::new(), std::ptr::null_mut())).0.push_str(&m.text);
        }
    }

    fn font(&self, l: &Letters, text: &str, gfx: &Gfx) -> Result<H, String> {
        let mut fonts = self.fonts.borrow_mut();
        let (all, font) = fonts.entry((l.family.clone(), l.bold, l.italic)).or_insert_with(|| (text.to_owned(), std::ptr::null_mut()));
        if font.is_null() {
            let file = font_file(gfx, &l.family, l.bold, l.italic).ok_or_else(|| format!("the font {} cannot be read", l.family))?;
            // Whole, it would weigh more than most documents.
            let file = only_with(&file, all).and_then(|f| bare(&f)).unwrap_or(file);
            const TRUETYPE: i32 = 2;
            *font = unsafe { (self.api.FPDFText_LoadFont)(self.doc, file.as_ptr(), file.len() as u32, TRUETYPE, 1) };
        }
        if font.is_null() { Err(format!("the font {} cannot be used in a PDF", l.family)) } else { Ok(*font) }
    }

    /// Puts a picture on a page that is as large as it is.
    fn new_page(&self, at: usize, (w, h): Point, picture: Option<Print>) -> Result<(), String> {
        unsafe extern "C" fn read(from: *mut c_void, at: u32, to: *mut u8, length: u32) -> i32 {
            unsafe {
                let from = &*(from as *const &[u8]);
                let Some(part) = from.get(at as usize..(at as usize + length as usize)) else { return 0 };
                std::ptr::copy_nonoverlapping(part.as_ptr(), to, part.len());
                1
            }
        }
        let api = self.api;
        unsafe {
            let mut page = (api.FPDFPage_New)(self.doc, at as i32, w as f64, h as f64);
            if page.is_null() {
                return Err("a page could not be added".into());
            }
            let mut done = true;
            if let Some(picture) = picture {
                let object = (api.FPDFPageObj_NewImageObj)(self.doc);
                done = match picture {
                    Print::Jpg(data) => {
                        let slice: &[u8] = &data;
                        let mut from = Reader { length: slice.len() as u32, read, param: (&raw const slice) as *mut c_void };
                        (api.FPDFImageObj_LoadJpegFileInline)(&mut page, 1, object, &mut from) != 0
                    }
                    Print::Pixels(p) => {
                        const BGRA: i32 = 4;
                        let mut data = straight(&p);
                        let clear = data.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
                        let bitmap = (api.FPDFBitmap_CreateEx)(p.width as i32, p.height as i32, if clear { BGRA } else { BGRX }, data.as_mut_ptr(), p.width as i32 * 4);
                        let done = (api.FPDFImageObj_SetBitmap)(&mut page, 1, object, bitmap) != 0;
                        (api.FPDFBitmap_Destroy)(bitmap);
                        done
                    }
                };
                (api.FPDFPageObj_SetMatrix)(object, &Matrix { a: w, b: 0.0, c: 0.0, d: h, e: 0.0, f: 0.0 });
                (api.FPDFPage_InsertObject)(page, object);
                done &= (api.FPDFPage_GenerateContent)(page) != 0;
            }
            (api.FPDF_ClosePage)(page);
            if done { Ok(()) } else { Err("a picture could not be added".into()) }
        }
    }
}

/// A picture that goes on a page.
#[derive(Clone)]
pub enum Print {
    /// As it is in its file, without compressing it again.
    Jpg(Arc<Vec<u8>>),
    Pixels(Arc<Pixels>),
}

/// Where a page of the result comes from.
pub enum Origin<'a> {
    /// A page of the main document.
    Own(usize),
    Other(&'a Pdf, usize),
    Picture(Print, Point),
    Blank(Point),
}

pub struct Order<'a> {
    pub from: Origin<'a>,
    pub turn: u8,
    /// In points of the page before it is turned.
    pub crop: Option<RectF>,
    /// `None` when nobody has changed them: what it has, stays.
    pub marks: Option<Vec<Mark>>,
}

/// Points per inch.
const INCH: f32 = 72.0;
/// Of the pages that hide something, which become a picture.
const HIDING_DPI: f32 = 200.0;

/// Writes a document with those pages, in that order. The main one keeps everything else it has: its table of contents,
/// its forms, its password.
pub fn compose(main: Option<&Pdf>, orders: &[Order], gfx: &Gfx) -> Result<Vec<u8>, String> {
    let api = pdfium::api().ok_or("the PDF engine is missing")?;
    let out = match main {
        Some(main) => {
            let copy = main.copy()?;
            copy.settle(main);
            copy
        }
        None => Pdf::with(api, unsafe { (api.FPDF_CreateNewDocument)() }, Arc::default(), None),
    };
    let before = out.count();
    let mut places: Vec<i32> = Vec::new();
    let mut taken = HashSet::new();
    let bring = |from: &Pdf, index: usize| {
        let place = out.count();
        let done = unsafe { (api.FPDF_ImportPagesByIndex)(out.doc, from.doc, &(index as i32), 1, place as i32) } != 0;
        if done { Ok(place) } else { Err(format!("page {} could not be brought", index + 1)) }
    };
    for order in orders {
        let place = match &order.from {
            // The same page twice is a page and a copy of it.
            Origin::Own(i) if taken.insert(*i) => *i,
            Origin::Own(i) => bring(main.ok_or("there is no main document")?, *i)?,
            Origin::Other(from, i) => bring(from, *i)?,
            Origin::Picture(picture, size) => {
                out.new_page(out.count(), *size, Some(picture.clone()))?;
                out.count() - 1
            }
            Origin::Blank(size) => {
                out.new_page(out.count(), *size, None)?;
                out.count() - 1
            }
        };
        places.push(place as i32);
    }
    let in_order = places.len() == before && out.count() == before && places.iter().enumerate().all(|(i, p)| i as i32 == *p);
    if !in_order {
        // Pages are found by their place, which is about to change.
        let open = std::mem::take(&mut *out.sheets.borrow_mut());
        open.into_iter().for_each(|(i, s)| out.close(i, &s));
        out.own.borrow_mut().clear();
        if unsafe { (api.FPDF_MovePages)(out.doc, places.as_ptr(), places.len() as u32, 0) } == 0 {
            return Err("the pages could not be put in order".into());
        }
        for i in (places.len()..out.count()).rev() {
            unsafe { (api.FPDFPage_Delete)(out.doc, i as i32) };
        }
    }
    let mut failed = None;
    out.announce(orders.iter().flat_map(|o| o.marks.iter().flatten()));
    for (i, order) in orders.iter().enumerate() {
        // A page that was looked at gave its marks away: they have to go back even if nobody changed them.
        let given = |from: &Pdf, i: usize| from.own.borrow().get(&i).cloned();
        let known = order.marks.clone().or_else(|| match &order.from {
            Origin::Own(i) => main.and_then(|m| given(m, *i)),
            Origin::Other(from, i) => given(from, *i),
            _ => None,
        });
        let hides = known.as_ref().is_some_and(|m| m.iter().any(|m| m.form == Form::Redact));
        if order.turn == 0 && order.crop.is_none() && known.as_ref().is_none_or(|m| m.is_empty()) {
            continue;
        }
        let whole = out.page(i, |sheet| {
            // Opening it here has taken out those it had: they are the same ones when nobody has looked at it.
            let own = out.own.borrow_mut().remove(&i).unwrap_or_default();
            for mark in known.as_ref().unwrap_or(&own).iter().filter(|m| m.form != Form::Redact) {
                if let Err(e) = out.add(sheet, mark, gfx) {
                    failed.get_or_insert(e);
                }
            }
            unsafe {
                if let Some(crop) = order.crop {
                    let r = sheet.seen.inverse().area(&crop);
                    (api.FPDFPage_SetCropBox)(sheet.page, r.left, r.top, r.right, r.bottom);
                }
                if order.turn != 0 {
                    (api.FPDFPage_SetRotation)(sheet.page, ((api.FPDFPage_GetRotation)(sheet.page) + order.turn as i32) % 4);
                }
            }
            sheet.size
        });
        let Some(whole) = whole else { continue };
        if hides {
            let dark: Vec<RectF> = known.iter().flatten().filter(|m| m.form == Form::Redact).map(Mark::frame).collect();
            hide(&out, i, whole, order, &dark, gfx)?;
        }
    }
    match failed {
        Some(e) => Err(e),
        None => out.write(),
    }
}

/// Turns a page into a picture of itself with parts painted black. What was below them is not in the file any more.
fn hide(out: &Pdf, index: usize, whole: Point, order: &Order, dark: &[RectF], gfx: &Gfx) -> Result<(), String> {
    let open = out.sheets.borrow_mut().remove(&index);
    if let Some(sheet) = open {
        // It has another size and turn now.
        out.close(index, &sheet);
    }
    let size = out.page(index, |s| s.size).ok_or("a page could not be read")?;
    let scale = HIDING_DPI / INCH;
    let px = ((size.0 * scale).round().max(1.0), (size.1 * scale).round().max(1.0));
    let mut pixels = out.draw(index, 0, (px.0 as i32, px.1 as i32), (0, 0), (px.0 as u32, px.1 as u32), false, &|| false).ok_or("a page could not be drawn")?;
    let corner = order.crop.map_or((0.0, 0.0), |c| (c.left, c.top));
    let room = order.crop.map_or(whole, |c| crate::geometry::size(&c));
    let there = Affine::shift(-corner.0, -corner.1).then(Affine::turn(order.turn, room)).then(Affine::scale(px.0 / size.0, px.1 / size.1));
    for r in dark {
        let r = there.area(r);
        let (left, right) = (r.left.floor().clamp(0.0, px.0) as usize, r.right.ceil().clamp(0.0, px.0) as usize);
        let (top, bottom) = (r.top.floor().clamp(0.0, px.1) as usize, r.bottom.ceil().clamp(0.0, px.1) as usize);
        for row in pixels.data.chunks_exact_mut(pixels.width as usize * 4).skip(top).take(bottom.saturating_sub(top)) {
            row[left * 4..right.max(left) * 4].as_chunks_mut::<4>().0.iter_mut().for_each(|p| *p = [0, 0, 0, 255]);
        }
    }
    let jpg = gfx::jpg(&gfx.wic, &pixels, 0.9).map_err(|e| e.to_string())?;
    let sheet = out.sheets.borrow_mut().remove(&index);
    if let Some(sheet) = sheet {
        out.close(index, &sheet);
    }
    unsafe { (out.api.FPDFPage_Delete)(out.doc, index as i32) };
    out.new_page(index, size, Some(Print::Jpg(Arc::new(jpg))))
}

/// Pixels whose colours are not mixed with how clear they are.
fn straight(p: &Pixels) -> Vec<u8> {
    let mut data = p.data.clone();
    for p in data.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] != 255 && p[3] != 0) {
        let a = p[3] as u32;
        (0..3).for_each(|i| p[i] = ((p[i] as u32 * 255 + a / 2) / a).min(255) as u8);
    }
    data
}

struct Annotation {
    api: &'static Api,
    handle: H,
}

impl Drop for Annotation {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { (self.api.FPDFPage_CloseAnnot)(self.handle) };
        }
    }
}

impl Annotation {
    fn of(api: &'static Api, page: H, index: i32) -> Option<Self> {
        let handle = unsafe { (api.FPDFPage_GetAnnot)(page, index) };
        (!handle.is_null()).then_some(Self { api, handle })
    }

    fn kind(&self) -> i32 {
        unsafe { (self.api.FPDFAnnot_GetSubtype)(self.handle) }
    }

    fn area(&self) -> RectF {
        let mut r = Area::default();
        unsafe { (self.api.FPDFAnnot_GetRect)(self.handle, &mut r) };
        RectF { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }

    fn quads(&self) -> Vec<RectF> {
        let count = unsafe { (self.api.FPDFAnnot_CountAttachmentPoints)(self.handle) };
        let one = |i| {
            let mut q = Quad::default();
            (unsafe { (self.api.FPDFAnnot_GetAttachmentPoints)(self.handle, i, &mut q) } != 0).then(|| crate::geometry::around(q.points.map(|p| (p.x, p.y))))
        };
        (0..count).filter_map(one).collect()
    }

    fn tint(&self) -> Option<Tint> {
        let (mut r, mut g, mut b, mut a) = (0, 0, 0, 0);
        let known = unsafe { (self.api.FPDFAnnot_GetColor)(self.handle, 0, &mut r, &mut g, &mut b, &mut a) } != 0;
        known.then_some([r as u8, g as u8, b as u8, a as u8])
    }

    /// The engine will make another from its colour the next time it is seen.
    fn forget_drawing(&self) {
        unsafe { (self.api.FPDFAnnot_SetAP)(self.handle, 0, std::ptr::null()) };
    }

    fn set_tint(&self, t: Tint) {
        self.forget_drawing();
        unsafe { (self.api.FPDFAnnot_SetColor)(self.handle, 0, t[0] as u32, t[1] as u32, t[2] as u32, t[3] as u32) };
    }

    fn hide(&self, on: bool) {
        unsafe {
            let flags = (self.api.FPDFAnnot_GetFlags)(self.handle);
            let new = if on { flags | HIDDEN } else { flags & !HIDDEN };
            if new != flags {
                (self.api.FPDFAnnot_SetFlags)(self.handle, new);
            }
        }
    }

    fn has(&self, key: &str) -> bool {
        let key = CString::new(key).unwrap_or_default();
        unsafe { (self.api.FPDFAnnot_HasKey)(self.handle, key.as_ptr()) != 0 }
    }

    fn string(&self, key: &str) -> String {
        let key = CString::new(key).unwrap_or_default();
        pdfium::text(|b, n| unsafe { (self.api.FPDFAnnot_GetStringValue)(self.handle, key.as_ptr(), b, n) })
    }

    fn set_string(&self, key: &str, value: &str) {
        let key = CString::new(key).unwrap_or_default();
        unsafe { (self.api.FPDFAnnot_SetStringValue)(self.handle, key.as_ptr(), pdfium::wide(value).as_ptr()) };
    }
}

/// Addresses that a document may open: those of the web, and mail. Any other could start a program.
fn is_safe(address: &str) -> bool {
    let lower = address.trim().to_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s))
}

/// `D:20261228103015-06'00'`, as people write it.
fn date(text: &str) -> String {
    let digits: String = text.trim_start_matches("D:").chars().take_while(char::is_ascii_digit).collect();
    let part = |from: usize, to: usize| digits.get(from..to);
    let Some(year) = part(0, 4) else { return text.to_owned() };
    let day = format!("{year}-{}-{}", part(4, 6).unwrap_or("01"), part(6, 8).unwrap_or("01"));
    match (part(8, 10), part(10, 12)) {
        (Some(h), Some(m)) => format!("{day} {h}:{m}"),
        _ => day,
    }
}

/// The same font with only some letters in it.
fn only_with(font: &[u8], text: &str) -> Option<Vec<u8>> {
    unsafe extern "C" fn take(size: usize) -> *mut c_void {
        unsafe { CoTaskMemAlloc(size) }
    }
    unsafe extern "C" fn again(old: *mut c_void, size: usize) -> *mut c_void {
        unsafe { CoTaskMemRealloc(Some(old), size) }
    }
    unsafe extern "C" fn free(old: *mut c_void) {
        unsafe { CoTaskMemFree(Some(old)) };
    }
    let mut keep: Vec<u16> = text.chars().chain([' ']).filter_map(|c| u16::try_from(c as u32).ok()).collect();
    keep.sort_unstable();
    keep.dedup();
    const SUBSET: u16 = 1;
    const WINDOWS: CREATE_FONT_PACKAGE_SUBSET_PLATFORM = CREATE_FONT_PACKAGE_SUBSET_PLATFORM(3);
    const UNICODE: CREATE_FONT_PACKAGE_SUBSET_ENCODING = CREATE_FONT_PACKAGE_SUBSET_ENCODING(1);
    let (mut made, mut room, mut size) = (std::ptr::null_mut(), 0, 0);
    unsafe {
        let error = CreateFontPackage(
            font.as_ptr(), font.len() as u32, &mut made, &mut room, &mut size, SUBSET, 0, 0, 0, WINDOWS, UNICODE, keep.as_ptr(), keep.len() as u16,
            Some(take), Some(again), Some(free), std::ptr::null_mut(),
        );
        let out = (error == 0 && !made.is_null()).then(|| std::slice::from_raw_parts(made, size as usize).to_vec());
        CoTaskMemFree(Some(made.cast()));
        // Letters that are not in the basic plane were left out.
        out.filter(|_| text.chars().all(|c| c as u32 <= 0xFFFF))
    }
}

/// Only the parts of a font that a PDF needs to draw it.
fn bare(font: &[u8]) -> Option<Vec<u8>> {
    const NEEDED: [&[u8; 4]; 12] = [b"OS/2", b"cmap", b"cvt ", b"fpgm", b"glyf", b"head", b"hhea", b"hmtx", b"loca", b"maxp", b"post", b"prep"];
    let long = |at: usize| Some(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?));
    let count = u16::from_be_bytes(font.get(4..6)?.try_into().ok()?) as usize;
    let mut parts = Vec::new();
    for i in 0..count {
        let at = 12 + i * 16;
        let name: &[u8; 4] = font.get(at..at + 4)?.try_into().ok()?;
        if NEEDED.contains(&name) {
            let from = long(at + 8)? as usize;
            parts.push((*name, long(at + 4)?, font.get(from..from + long(at + 12)? as usize)?));
        }
    }
    let n = parts.len() as u16;
    let steps = n.checked_ilog2()? as u16;
    let mut out = font.get(..4)?.to_vec();
    for v in [n, 16 << steps, steps, n * 16 - (16 << steps)] {
        out.extend(v.to_be_bytes());
    }
    let mut place = 12 + parts.len() * 16;
    for (name, sum, data) in &parts {
        out.extend(name);
        [*sum, place as u32, data.len() as u32].iter().for_each(|v| out.extend(v.to_be_bytes()));
        place += data.len().next_multiple_of(4);
    }
    for (_, _, data) in &parts {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

/// The file of an installed font.
fn font_file(gfx: &Gfx, family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
    let face = gfx.face(family, if bold { gfx::SEMIBOLD } else { gfx::REGULAR }, italic).or_else(|| gfx.face("Segoe UI", gfx::REGULAR, false))?;
    unsafe {
        let mut count = 0;
        face.GetFiles(&mut count, None).ok()?;
        let mut files: Vec<Option<IDWriteFontFile>> = vec![None; count as usize];
        face.GetFiles(&mut count, Some(files.as_mut_ptr())).ok()?;
        let file = files.into_iter().flatten().next()?;
        let (mut key, mut length) = (std::ptr::null_mut(), 0);
        file.GetReferenceKey(&mut key, &mut length).ok()?;
        let stream: IDWriteFontFileStream = file.GetLoader().ok()?.CreateStreamFromKey(key, length).ok()?;
        let size = stream.GetFileSize().ok()?;
        let (mut start, mut context) = (std::ptr::null_mut(), std::ptr::null_mut());
        stream.ReadFileFragment(&mut start, 0, size, &mut context).ok()?;
        let data = std::slice::from_raw_parts(start as *const u8, size as usize).to_vec();
        stream.ReleaseFileFragment(context);
        Some(data)
    }
}

#[cfg(test)]
#[path = "pdf_tests.rs"]
mod tests;
