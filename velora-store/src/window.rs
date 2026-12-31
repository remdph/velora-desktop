//! The window: navigation, what is asked of the store, and carrying out what the pages ask for.

use crate::owned;
use crate::pages::{self, Action, Ask, Builder, Choices, Data, ITSELF, Job, Page, Shelf, State, Texts, Updates};
use crate::pictures::Pictures;
use crate::service::{self, Detail, Failure, Owned, Product};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use velora_core::anim::{Clock, Glide};
use velora_core::backdrop::{Monitor, monitors};
use velora_core::config::Config;
use velora_core::field::{Change, Field, Look};
use velora_core::gfx::{self, Bitmap, Canvas, Font, Gfx, Pixels, RectF, Surface, rect};
use velora_core::i18n::tr;
use velora_core::shell::images::app_icon;
use velora_core::theme::{self, Theme};
use velora_core::ui::{Align, Event, Fonts, Ui, height, id};
use velora_core::win::{create_window, hiword, key_down, point_from, register_class, run_message_loop};
use velora_core::{frame, ipc, log, material, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

/// Must not start with "Velora.", which marks shell surfaces that are not applications.
pub const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("VeloraStoreDev") } else { w!("VeloraStore") };

const MSG_NEWS: u32 = WM_APP + 1;
const MSG_PICTURE: u32 = WM_APP + 2;
/// Another start of the program asks this window for something, in the words of its command line.
const ASKED: usize = 0x5653_5450;

const TIMER_REBUILD: usize = 1;
const TIMER_BLINK: usize = 2;
const TIMER_SEARCH: usize = 3;

/// Device-independent pixels.
const TITLE: f32 = 44.0;
const SIDE: f32 = 232.0;
const ITEM: f32 = 40.0;
/// From the top of the window to the pages.
const MENU: f32 = TITLE + 52.0;

/// Whether the store of this Windows can be asked for things.
#[derive(Clone, Copy, PartialEq)]
enum Reach {
    Open,
    Old,
    Missing,
}

/// What the threads that talk with the store tell.
enum News {
    Item(Ask, Product),
    Listed(Ask, std::result::Result<(), Failure>, usize),
    Detail(String, std::result::Result<Detail, Failure>),
    Owned(std::result::Result<Vec<Owned>, Failure>),
    Updates(std::result::Result<Vec<Owned>, Failure>),
    Progress(String, f32),
    Done(String, std::result::Result<(), Failure>),
    Icon(String, Pixels),
}

/// Where the threads leave what they know.
#[derive(Clone, Copy)]
struct Mail(isize);

impl Mail {
    fn send(self, news: News) {
        let raw = Box::into_raw(Box::new(news));
        if unsafe { PostMessageW(Some(HWND(self.0 as *mut _)), MSG_NEWS, WPARAM(0), LPARAM(raw as isize)) }.is_err() {
            drop(unsafe { Box::from_raw(raw) });
        }
    }
}

struct View {
    gfx: Rc<Gfx>,
    surface: Surface,
    theme: Theme,
    fonts: Fonts,
    reading: Font,
    translucent: bool,
    scale: f32,
}

pub struct Window {
    hwnd: HWND,
    mail: Mail,
    reach: Cell<Reach>,
    buttons: frame::Buttons,
    glide: Glide,
    clock: Clock,
    view: RefCell<Option<View>>,
    page: RefCell<Page>,
    /// Pages to go back to, with how far each one was.
    trail: RefCell<Vec<(Page, f32)>>,
    choices: RefCell<Choices>,
    sliding: Glide,
    shots: Cell<f32>,
    shelves: RefCell<HashMap<Ask, Shelf>>,
    details: RefCell<HashMap<String, std::result::Result<Detail, Failure>>>,
    asked: RefCell<HashSet<String>>,
    owned: RefCell<Option<Vec<Owned>>>,
    updates: RefCell<Updates>,
    jobs: RefCell<HashMap<String, Job>>,
    pictures: Pictures,
    icons: RefCell<HashMap<String, Bitmap>>,
    wanted: RefCell<HashSet<String>>,
    icon_orders: Sender<(String, u32)>,
    texts: RefCell<Texts>,
    search: RefCell<Field>,
    typing: Cell<bool>,
    lit: Cell<bool>,
    scroll: Cell<f32>,
    scroll_goal: Cell<f32>,
    length: Cell<f32>,
    pointer: Cell<(f32, f32)>,
    active: Cell<Option<u64>>,
    /// The user closed it while something was being installed: it goes when that ends.
    leaving: Cell<bool>,
}

impl Window {
    fn open(page: Page) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        Config::load();
        let area = RECT { left: 100, top: 100, right: 1000, bottom: 700 };
        let hwnd = create_window(CLASS, velora_core::i18n::tr("Store", "Store"), WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, area, None)?;
        let mail = Mail(hwnd.0 as isize);
        let window = Rc::new(Self {
            hwnd,
            mail,
            reach: Cell::new(if service::is_there() { Reach::Open } else { Reach::Missing }),
            buttons: frame::Buttons::default(),
            glide: Glide::default(),
            clock: Clock::default(),
            view: RefCell::default(),
            page: RefCell::new(page),
            trail: RefCell::default(),
            choices: RefCell::default(),
            sliding: Glide::default(),
            shots: Cell::default(),
            shelves: RefCell::default(),
            details: RefCell::default(),
            asked: RefCell::default(),
            owned: RefCell::default(),
            updates: RefCell::default(),
            jobs: RefCell::default(),
            pictures: Pictures::new(hwnd, MSG_PICTURE),
            icons: RefCell::default(),
            wanted: RefCell::default(),
            icon_orders: icons(mail),
            texts: RefCell::default(),
            search: RefCell::default(),
            typing: Cell::default(),
            lit: Cell::new(true),
            scroll: Cell::default(),
            scroll_goal: Cell::default(),
            length: Cell::default(),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            leaving: Cell::default(),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(window.clone()) as isize);
            frame::apply(hwnd);
        }
        window.write_down();
        window.build()?;
        window.first_size();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
            SetTimer(Some(hwnd), TIMER_BLINK, 530, None);
        }
        window.begin();
        Ok(window)
    }

    fn first_size(&self) {
        let monitor = self.monitor();
        let (m, s) = (monitor.rect, monitor.scale);
        let (w, h) = (((1180.0 * s) as i32).min((m.right - m.left) * 9 / 10), ((820.0 * s) as i32).min((m.bottom - m.top) * 8 / 10));
        let (x, y) = (m.left + (m.right - m.left - w) / 2, m.top + (m.bottom - m.top - h) / 2);
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn monitor(&self) -> Monitor {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let all = monitors();
        let inside = |m: &&Monitor| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom;
        all.iter().find(inside).or(all.first()).copied().unwrap_or(Monitor { rect: r, scale: 1.0, primary: true })
    }

    fn build(&self) -> Result<()> {
        self.view.replace(None);
        self.pictures.forget();
        self.icons.borrow_mut().clear();
        self.wanted.borrow_mut().clear();
        let gfx = Rc::new(Gfx::new()?);
        let (w, h) = self.client();
        let surface = Surface::new(&gfx, self.hwnd, w as u32, h as u32, true)?;
        self.dress(gfx, surface)
    }

    fn dress(&self, gfx: Rc<Gfx>, surface: Surface) -> Result<()> {
        let theme = Theme::load(theme::Surface::App);
        let scale = frame::scale(self.hwnd);
        let translucent = material::window(self.hwnd, &theme);
        let fonts = Fonts::new(&gfx, &theme, scale)?;
        let size = (theme.window.font_size + 0.5) * scale;
        let reading = gfx.reading_font(&theme.fonts.text, size, gfx::REGULAR, 21.0 * scale / size)?;
        self.texts.borrow_mut().clear();
        self.view.replace(Some(View { gfx, surface, theme, fonts, reading, translucent, scale }));
        self.invalidate();
        Ok(())
    }

    fn reload(&self) {
        Config::load();
        let changed = self.view.borrow().as_ref().is_some_and(|v| v.theme != Theme::load(theme::Surface::App));
        if changed
            && let Some(view) = self.view.take()
            && let Err(e) = self.dress(view.gfx, view.surface)
        {
            log!("theme: {e}");
            self.rebuild_in(200);
        }
        self.invalidate();
    }

    fn client(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        (r.right, r.bottom)
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn rebuild_in(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, ms, None) };
    }

    fn content(&self) -> RectF {
        let (w, h) = self.client();
        let s = frame::scale(self.hwnd);
        RectF { left: SIDE * s, top: TITLE * s, right: w as f32, bottom: h as f32 }
    }

    /// Where the search box is.
    fn box_of_search(&self) -> RectF {
        let s = frame::scale(self.hwnd);
        rect(10.0 * s, (TITLE + 2.0) * s, (SIDE - 20.0) * s, 36.0 * s)
    }

    // What the store is asked for.

    fn begin(&self) {
        if self.reach.get() == Reach::Open {
            self.look_at_owned();
            self.look_for_updates();
        }
        self.ensure();
    }

    /// The store does not understand what it is asked. Nothing that came from it is worth anything.
    fn is_old(&self) {
        self.reach.set(Reach::Old);
        self.shelves.borrow_mut().clear();
        self.details.borrow_mut().clear();
        self.asked.borrow_mut().clear();
        self.updates.replace(Updates::default());
    }

    /// Asks for what the page needs and has not been asked for yet.
    fn ensure(&self) {
        if self.reach.get() != Reach::Open {
            return;
        }
        let page = self.page.borrow().clone();
        for (ask, paged) in pages::asks(&page, &self.choices.borrow()) {
            if !self.shelves.borrow().contains_key(&ask) {
                self.list(ask, paged);
            }
        }
        if let Page::Product(id) = page
            && self.asked.borrow_mut().insert(id.clone())
        {
            let mail = self.mail;
            std::thread::spawn(move || {
                let answer = service::show(&id);
                mail.send(News::Detail(id, answer));
            });
        }
    }

    /// The next page of a list.
    fn list(&self, ask: Ask, paged: bool) {
        let page = {
            let mut shelves = self.shelves.borrow_mut();
            let shelf = shelves.entry(ask.clone()).or_default();
            shelf.state = State::Loading;
            shelf.page + 1
        };
        let mail = self.mail;
        std::thread::spawn(move || {
            let mut count = 0;
            let answer = service::list(&ask, paged.then_some(page), |product| {
                count += 1;
                mail.send(News::Item(ask.clone(), product));
            });
            mail.send(News::Listed(ask, answer, count));
        });
    }

    fn look_at_owned(&self) {
        let mail = self.mail;
        std::thread::spawn(move || mail.send(News::Owned(service::installed())));
    }

    fn look_for_updates(&self) {
        {
            let mut updates = self.updates.borrow_mut();
            if updates.looking {
                return;
            }
            updates.looking = true;
            updates.trouble = None;
        }
        let mail = self.mail;
        std::thread::spawn(move || mail.send(News::Updates(service::updates())));
    }

    fn received(&self, news: News) {
        let old = match &news {
            News::Listed(_, Err(e), _) | News::Detail(_, Err(e)) | News::Owned(Err(e)) | News::Updates(Err(e)) => *e == Failure::Old,
            _ => false,
        };
        if old {
            if self.reach.get() == Reach::Open {
                self.is_old();
                self.invalidate();
            }
            return;
        }
        match news {
            News::Item(ask, product) => {
                if let Some(shelf) = self.shelves.borrow_mut().get_mut(&ask)
                    && !shelf.items.iter().any(|p| p.id == product.id)
                {
                    shelf.items.push(product);
                }
            }
            News::Listed(ask, answer, count) => {
                let paged = ask.first().is_some_and(|a| a.starts_with("browse"));
                if let Some(shelf) = self.shelves.borrow_mut().get_mut(&ask) {
                    shelf.state = match answer {
                        Err(failure) => State::Failed(failure),
                        // The last page is shorter. They repeat some, so it does not say exactly.
                        Ok(()) => {
                            shelf.page += 1;
                            if paged && count >= 12 { State::More } else { State::End }
                        }
                    };
                }
            }
            News::Detail(id, answer) => {
                if let Ok(detail) = &answer
                    && detail.product.id != id
                {
                    // Asked for by its package. Now it has a name in the store, and what is like it can be asked for.
                    let real = detail.product.id.clone();
                    self.asked.borrow_mut().insert(real.clone());
                    self.details.borrow_mut().insert(real.clone(), answer.clone());
                    let mut page = self.page.borrow_mut();
                    if *page == Page::Product(id.clone()) {
                        *page = Page::Product(real);
                    }
                }
                self.details.borrow_mut().insert(id, answer);
                self.ensure();
            }
            News::Owned(answer) => match answer {
                Ok(owned) => drop(self.owned.replace(Some(owned))),
                Err(failure) => log!("installed: {failure:?}"),
            },
            News::Updates(answer) => {
                let mut updates = self.updates.borrow_mut();
                updates.looking = false;
                match answer {
                    Ok(found) => updates.found = Some(found),
                    Err(failure) => updates.trouble = Some(failure),
                }
            }
            News::Progress(id, at) => {
                if let Some(job) = self.jobs.borrow_mut().get_mut(&id) {
                    job.at = Some(at);
                }
            }
            News::Done(id, answer) => self.done(id, answer),
            News::Icon(id, pixels) => {
                let bitmap = self.view.borrow().as_ref().and_then(|v| v.gfx.bitmap(&pixels).ok());
                if let Some(bitmap) = bitmap {
                    self.icons.borrow_mut().insert(id, bitmap);
                }
            }
        }
        self.invalidate();
    }

    // Installing.

    fn is_busy(&self) -> bool {
        self.jobs.borrow().values().any(|j| j.trouble.is_none())
    }

    /// One after another: the store does not do several at once either.
    fn carry_out(&self, ids: Vec<String>, updates: bool) {
        let ids: Vec<String> = {
            let mut jobs = self.jobs.borrow_mut();
            let idle: Vec<String> = ids.into_iter().filter(|id| jobs.get(id).is_none_or(|j| j.trouble.is_some())).collect();
            jobs.extend(idle.iter().map(|id| (id.clone(), Job { updates, ..Default::default() })));
            idle
        };
        let mail = self.mail;
        std::thread::spawn(move || {
            for id in ids {
                let heard = |at| mail.send(News::Progress(id.clone(), at));
                let answer = if updates { service::update(&id, heard) } else { service::install(&id, heard) };
                mail.send(News::Done(id, answer));
            }
        });
    }

    fn renew(&self) {
        self.jobs.borrow_mut().insert(ITSELF.to_owned(), Job { updates: true, ..Default::default() });
        let mail = self.mail;
        std::thread::spawn(move || {
            let answer = service::renew(|at| mail.send(News::Progress(ITSELF.to_owned(), at)));
            mail.send(News::Done(ITSELF.to_owned(), answer));
        });
    }

    fn done(&self, id: String, answer: std::result::Result<(), Failure>) {
        match answer {
            Ok(()) if id == ITSELF => {
                self.jobs.borrow_mut().remove(&id);
                self.reach.set(Reach::Open);
                self.begin();
            }
            Ok(()) => {
                self.jobs.borrow_mut().remove(&id);
                if let Some(found) = &mut self.updates.borrow_mut().found {
                    found.retain(|o| o.id != id);
                }
                self.look_at_owned();
            }
            Err(failure) => {
                if let Some(job) = self.jobs.borrow_mut().get_mut(&id) {
                    job.trouble = Some(failure);
                }
            }
        }
        if self.leaving.get() && !self.is_busy() {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }

    // Going from one page to another.

    fn go(&self, page: Page) {
        if *self.page.borrow() == page {
            return;
        }
        let before = self.page.replace(page);
        self.trail.borrow_mut().push((before, self.scroll_goal.get()));
        self.arrive(0.0);
    }

    fn back(&self) {
        let last = self.trail.borrow_mut().pop();
        // One that was opened from outside has nothing behind.
        let (page, scroll) = last.unwrap_or((Page::Home, 0.0));
        if self.page.replace(page.clone()) != page {
            self.arrive(scroll);
        }
    }

    /// What was looked for from outside is also in the search box.
    fn write_down(&self) {
        if let Page::Search(words) = &*self.page.borrow() {
            self.search.borrow_mut().set(words);
        }
    }

    fn arrive(&self, scroll: f32) {
        self.scroll.set(scroll);
        self.scroll_goal.set(scroll);
        // Until it is laid out nobody knows how long it is.
        self.length.set(f32::MAX);
        self.shots.set(0.0);
        {
            let mut choices = self.choices.borrow_mut();
            (choices.shots, choices.unfolded, choices.large) = (0.0, false, None);
        }
        self.ensure();
        self.invalidate();
    }

    /// Looks for what is written. While it is being written, the page of before gives way.
    fn look(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SEARCH) };
        let words = self.search.borrow().text().trim().to_owned();
        if words.is_empty() || self.reach.get() != Reach::Open {
            return;
        }
        let page = if service::is_product(&words) { Page::Product(words.to_uppercase()) } else { Page::Search(words) };
        let searching = matches!(*self.page.borrow(), Page::Search(_));
        if searching {
            self.page.replace(page);
            self.arrive(0.0);
        } else {
            self.go(page);
        }
    }

    // What is seen.

    /// Lays everything out once: painting when there is a canvas, reacting to the mouse otherwise.
    fn pass(&self, view: &View, canvas: Option<&Canvas>, event: Event) -> Vec<Action> {
        let (w, h) = self.client();
        let whole = rect(0.0, 0.0, w as f32, h as f32);
        let (s, content) = (view.scale, self.content());
        let mut ui = Ui { gfx: &view.gfx, t: &view.theme, fonts: &view.fonts, s, canvas, pointer: self.pointer.get(), event, active: &self.active, clip: whole };
        let mut actions = self.navigation(&ui, view);
        if let Some(c) = canvas {
            unsafe { c.dc.PushAxisAlignedClip(&content, D2D1_ANTIALIAS_MODE_ALIASED) };
            // The content sits on its own sheet, with a rounded corner towards the navigation.
            let sheet = RectF { right: content.right + 20.0 * s, bottom: content.bottom + 20.0 * s, ..content };
            c.fill_round(sheet, 8.0 * s, view.theme.window.body);
            c.stroke_round(sheet, 8.0 * s, s.floor().max(1.0), view.theme.colors.stroke);
        }
        ui.clip = content;
        let margin = 28.0 * s;
        let room = (content.right - content.left - 2.0 * margin).min(1500.0 * s);
        let top = content.top + 16.0 * s - self.scroll.get().round();
        let (page, choices) = (self.page.borrow().clone(), Choices { shots: self.shots.get(), ..self.choices.borrow().clone() });
        let pointer = ui.pointer;
        if choices.large.is_some() {
            // What is under the large picture does not hear the mouse.
            ui.pointer = (-1.0, -1.0);
        }
        let (shelves, details, owned, updates) = (self.shelves.borrow(), self.details.borrow(), self.owned.borrow(), self.updates.borrow());
        let (jobs, icons) = (self.jobs.borrow(), self.icons.borrow());
        let data = Data {
            shelves: &shelves,
            details: &details,
            owned: owned.as_ref(),
            updates: &updates,
            jobs: &jobs,
            pictures: &self.pictures,
            icons: &icons,
            choices: &choices,
            texts: &self.texts,
            reading: &view.reading,
        };
        let mut builder = Builder { ui: &mut ui, d: data, actions: Vec::new(), wanted: Vec::new(), x: content.left + margin, w: room, y: top };
        match self.reach.get() {
            Reach::Open => builder.page(&page),
            reach => builder.closed(reach == Reach::Old),
        }
        self.length.set(builder.y - top + 24.0 * s);
        if let (Page::Product(id), Some(_)) = (&page, choices.large) {
            builder.ui.pointer = pointer;
            builder.large(id, content);
        }
        let wanted = std::mem::take(&mut builder.wanted);
        actions.append(&mut builder.actions);
        ui.pointer = pointer;
        if choices.large.is_none() {
            self.scrollbar(&ui, content);
        }
        if let Some(c) = canvas {
            unsafe { c.dc.PopAxisAlignedClip() };
        }
        let size = (36.0 * s).round() as u32;
        for id in wanted {
            if self.wanted.borrow_mut().insert(id.clone()) {
                let _ = self.icon_orders.send((id, size));
            }
        }
        actions
    }

    fn navigation(&self, ui: &Ui, view: &View) -> Vec<Action> {
        let s = ui.s;
        let colors = &ui.t.colors;
        let mut actions = Vec::new();
        ui.text("Store", &ui.fonts.small, rect(18.0 * s, 0.0, 300.0 * s, TITLE * s), colors.text_secondary, Align::Left);
        let field = self.box_of_search();
        let touch = ui.touch(id("search"), field);
        ui.control(field, touch);
        if self.typing.get() {
            ui.stroke(field, ui.t.shape.radius, colors.accent);
        }
        ui.text("\u{E721}", &ui.fonts.small_glyphs, RectF { right: field.left + 32.0 * s, ..field }, colors.text_secondary, Align::Center);
        let text = RectF { left: field.left + 32.0 * s, right: field.right - 8.0 * s, ..field };
        if touch.moved {
            self.typing.set(true);
            self.lit.set(true);
            self.search.borrow_mut().click(&view.gfx, &view.fonts.text, text, ui.pointer.0, ui.event == Event::Drag);
        }
        if let Some(c) = ui.canvas {
            let look = Look { font: &view.fonts.text, text: colors.text, hint: colors.text_secondary, selection: colors.accent.alpha(0.45), caret: colors.accent };
            let hint = tr("Find in the store", "Buscar en la tienda");
            let _ = self.search.borrow_mut().draw(c, &view.gfx, text, &look, hint, self.typing.get() && self.lit.get());
        }
        let current = self.page.borrow().clone();
        // A product belongs to the page it was opened from.
        let origin = self.trail.borrow().iter().rev().map(|(p, _)| p.clone()).find(|p| Page::MAIN.contains(p));
        let lit = if Page::MAIN.contains(&current) { Some(current) } else { origin.filter(|_| matches!(current, Page::Product(_))) };
        let count = self.updates.borrow().found.as_ref().map_or(0, Vec::len);
        for (i, page) in Page::MAIN.into_iter().enumerate() {
            let r = rect(10.0 * s, (MENU + (ITEM + 4.0) * i as f32) * s, (SIDE - 20.0) * s, ITEM * s);
            let touch = ui.touch(id(("page", i)), r);
            let here = lit.as_ref() == Some(&page);
            if here || touch.hover {
                ui.fill(r, 6.0, ui.t.window.item_hover);
            }
            if here {
                ui.fill(rect(r.left, r.top + 11.0 * s, 3.0 * s, 18.0 * s), 1.5, colors.accent);
            }
            ui.glyph(page.glyph(), rect(r.left + 8.0 * s, r.top, 30.0 * s, height(&r)), if here { colors.accent } else { colors.text });
            ui.text(page.title(), &ui.fonts.text, RectF { left: r.left + 46.0 * s, ..r }, colors.text, Align::Left);
            if page == Page::Updates && count > 0 {
                let label = count.to_string();
                let wide = (ui.measure(&label, &ui.fonts.small) + 12.0 * s).max(20.0 * s);
                let plate = rect(r.right - wide - 10.0 * s, r.top + 10.0 * s, wide, 20.0 * s);
                ui.fill(plate, 10.0, colors.accent);
                ui.text(&label, &ui.fonts.small, plate, velora_core::ui::on(colors.accent), Align::Center);
            }
            if touch.clicked {
                actions.push(Action::Go(page));
            }
        }
        actions
    }

    fn scrollbar(&self, ui: &Ui, content: RectF) {
        let s = ui.s;
        let (visible, total) = (height(&content), self.length.get());
        if total <= visible {
            return;
        }
        let track = RectF { left: content.right - 14.0 * s, ..content };
        let touch = ui.touch(id("scrollbar"), track);
        let length = (visible * visible / total).max(36.0 * s);
        if touch.moved {
            let at = ((ui.pointer.1 - content.top - length / 2.0) / (visible - length)).clamp(0.0, 1.0);
            self.scroll_goal.set(at * (total - visible));
            self.scroll.set(self.scroll_goal.get());
        }
        let y = content.top + self.scroll.get() / (total - visible) * (visible - length);
        let thick = if touch.hover || touch.held { 6.0 * s } else { 3.0 * s };
        ui.fill(rect(content.right - 4.0 * s - thick, y, thick, length), 3.0, ui.t.colors.text_disabled);
    }

    fn paint(&self) {
        let elapsed = self.clock.frame();
        self.clamp_scroll();
        self.scroll.set(self.glide.go(self.scroll.get(), self.scroll_goal.get(), elapsed, 30.0, 0.5));
        let shots = self.choices.borrow().shots;
        self.shots.set(self.sliding.go(self.shots.get(), shots, elapsed, 16.0, 0.5));
        let moving = self.scroll.get() != self.scroll_goal.get() || self.shots.get() != shots;
        self.clock.keep(moving);
        let before = self.length.get();
        let result = match &*self.view.borrow() {
            Some(view) => view.surface.draw(|c| {
                if let Some(color) = view.theme.window.backdrop(view.translucent) {
                    let (w, h) = self.client();
                    c.fill(rect(0.0, 0.0, w as f32, h as f32), color);
                }
                self.pass(view, Some(c), Event::None);
                self.buttons.draw(self.hwnd, c, &view.gfx, &view.theme, self.client().0 as f32, view.translucent)
            }),
            None => return,
        };
        self.fill_up();
        if let Err(e) = result {
            log!("paint: {e}");
            self.rebuild_in(200);
        } else if velora_core::ui::restless() || moving || before != self.length.get() {
            self.invalidate();
        }
    }

    /// Asks for more of a list before the user gets to its end.
    fn fill_up(&self) {
        let page = self.page.borrow().clone();
        if !matches!(page, Page::Apps | Page::Games) {
            return;
        }
        let visible = height(&self.content());
        if self.scroll_goal.get() + 2.5 * visible < self.length.get() {
            return;
        }
        for (ask, paged) in pages::asks(&page, &self.choices.borrow()) {
            if self.shelves.borrow().get(&ask).is_some_and(|s| s.state == State::More) {
                self.list(ask, paged);
                self.invalidate();
            }
        }
    }

    fn clamp_scroll(&self) {
        let limit = (self.length.get() - height(&self.content())).max(0.0);
        self.scroll_goal.set(self.scroll_goal.get().clamp(0.0, limit));
        self.scroll.set(self.scroll.get().clamp(0.0, limit));
    }

    // Doing things.

    fn react(&self, event: Event) {
        let actions = match &*self.view.borrow() {
            Some(view) => self.pass(view, None, event),
            None => return,
        };
        if event == Event::Release {
            self.active.set(None);
        }
        // By now nothing is borrowed.
        actions.into_iter().for_each(|a| self.run(a));
        self.invalidate();
    }

    fn run(&self, action: Action) {
        match action {
            Action::Renew => self.renew(),
            Action::Go(page) => self.go(page),
            Action::Back => self.back(),
            Action::Retry => {
                self.shelves.borrow_mut().retain(|_, s| !matches!(s.state, State::Failed(_)));
                let failed: Vec<String> = self.details.borrow().iter().filter(|(_, d)| d.is_err()).map(|(id, _)| id.clone()).collect();
                for id in failed {
                    self.details.borrow_mut().remove(&id);
                    self.asked.borrow_mut().remove(&id);
                }
                self.ensure();
            }
            Action::Rank(list, rank) => {
                self.choices.borrow_mut().ranks[list] = rank;
                self.arrive(0.0);
            }
            Action::Category(list, category) => {
                self.choices.borrow_mut().categories[list] = category;
                self.arrive(0.0);
            }
            Action::Install(product) => self.carry_out(vec![product.id], false),
            Action::Update(id) => self.carry_out(vec![id], true),
            Action::UpdateAll => {
                let all = self.updates.borrow().found.iter().flatten().map(|o| o.id.clone()).collect();
                self.carry_out(all, true);
            }
            Action::Open(product) => {
                std::thread::spawn(move || {
                    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                    owned::open(&product.families);
                });
            }
            Action::Web(id) => {
                process::open(None, &format!("https://apps.microsoft.com/{}", if id.is_empty() { String::new() } else { format!("detail/{id}") }), "");
            }
            Action::Look => {
                self.look_for_updates();
                self.look_at_owned();
            }
            Action::Shots(to) => {
                self.choices.borrow_mut().shots = to;
                self.clock.wake();
            }
            Action::Large(which) => self.choices.borrow_mut().large = which,
            Action::Unfold => self.choices.borrow_mut().unfolded = true,
        }
    }

    // Input.

    fn on_key(&self, key: VIRTUAL_KEY) -> bool {
        let (ctrl, alt) = (key_down(VK_CONTROL.0), key_down(VK_MENU.0));
        self.lit.set(true);
        let large = self.choices.borrow().large;
        match key {
            VK_ESCAPE if large.is_some() => self.run(Action::Large(None)),
            VK_LEFT | VK_RIGHT if large.is_some() => {
                let count = match &*self.page.borrow() {
                    Page::Product(id) => self.details.borrow().get(id).and_then(|d| d.as_ref().ok()).map_or(0, |d| d.screenshots.len()),
                    _ => 0,
                };
                let next = large.and_then(|i| if key == VK_LEFT { i.checked_sub(1) } else { Some(i + 1).filter(|n| *n < count) });
                if next.is_some() {
                    self.run(Action::Large(next));
                }
            }
            VK_LEFT if alt => self.back(),
            VK_F if ctrl => {
                self.typing.set(true);
                self.search.borrow_mut().select_all();
            }
            VK_F5 => {
                self.run(Action::Retry);
                if *self.page.borrow() == Page::Updates {
                    self.run(Action::Look);
                }
            }
            VK_ESCAPE if self.typing.get() => {
                self.search.borrow_mut().clear();
                self.typing.set(false);
            }
            VK_ESCAPE => self.back(),
            VK_BACK if !self.typing.get() => self.back(),
            VK_RETURN if self.typing.get() => self.look(),
            VK_PRIOR | VK_NEXT => {
                let step = height(&self.content()) * 0.85;
                self.scroll_by(if key == VK_NEXT { step } else { -step });
            }
            VK_UP | VK_DOWN => self.scroll_by(if key == VK_DOWN { 90.0 } else { -90.0 } * frame::scale(self.hwnd)),
            _ if self.typing.get() => {
                let change = self.search.borrow_mut().key(key, self.hwnd);
                match change {
                    Some(Change::Edited) => self.look_soon(),
                    Some(_) => {}
                    None => return false,
                }
            }
            _ => return false,
        }
        self.invalidate();
        true
    }

    fn look_soon(&self) {
        let long = self.search.borrow().text().trim().chars().count() >= 3;
        unsafe {
            if long {
                SetTimer(Some(self.hwnd), TIMER_SEARCH, 800, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_SEARCH);
            }
        }
    }

    fn on_char(&self, unit: u16) {
        if key_down(VK_CONTROL.0) && !key_down(VK_MENU.0) {
            return;
        }
        // Writing looks for something, wherever the focus is.
        if self.search.borrow_mut().typed(unit) {
            self.typing.set(true);
            self.look_soon();
            self.invalidate();
        }
    }

    fn scroll_by(&self, much: f32) {
        self.scroll_goal.set(self.scroll_goal.get() + much);
        self.clamp_scroll();
        self.clock.wake();
        self.invalidate();
    }

    fn on_wheel(&self, delta: i16) {
        if self.choices.borrow().large.is_some() {
            return;
        }
        let mut lines = 3u32;
        let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&raw mut lines).cast()), none) };
        self.scroll_by(-(delta as f32) / WHEEL_DELTA as f32 * lines.clamp(1, 20) as f32 * 32.0 * frame::scale(self.hwnd));
    }

    fn is_caption(&self, p: POINT) -> bool {
        (p.y as f32) < TITLE * frame::scale(self.hwnd)
    }

    fn come_back(&self, page: Option<Page>) {
        self.leaving.set(false);
        if let Some(page) = page {
            self.go(page);
            self.write_down();
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, if IsIconic(self.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(self.hwnd);
        }
    }
}

/// Finds the icons of what is on this computer, one at a time.
fn icons(mail: Mail) -> Sender<(String, u32)> {
    let (orders, all) = channel::<(String, u32)>();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let Ok(wic) = gfx::wic_factory() else { return };
        for (id, size) in all {
            let found = owned::application(&id).and_then(|a| app_icon(&wic, &format!(r"shell:AppsFolder\{a}"), &a, HWND::default(), size).ok());
            if let Some(pixels) = found {
                mail.send(News::Icon(id, pixels));
            }
        }
    });
    orders
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let default = || DefWindowProcW(hwnd, msg, w, l);
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window;
        if raw.is_null() {
            return default();
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let window = Rc::from_raw(raw);
        if window.buttons.watch(hwnd, msg, w) {
            window.invalidate();
        }
        if msg == WM_CLOSE && window.is_busy() {
            // What is being installed goes on, and nobody would hear how it ended.
            window.leaving.set(true);
            let _ = ShowWindow(hwnd, SW_HIDE);
            return LRESULT(0);
        }
        if let Some(result) = frame::handle(hwnd, msg, w, l, |p| window.is_caption(p)) {
            return result;
        }
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                window.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                let (w, h) = window.client();
                if w == 0 || h == 0 {
                    return LRESULT(0); // Minimized.
                }
                let failed = match &*window.view.borrow() {
                    Some(view) => view.surface.resize(w as u32, h as u32).is_err(),
                    None => return LRESULT(0),
                };
                window.texts.borrow_mut().clear();
                if failed { window.rebuild_in(200) } else { window.paint() }
            }
            WM_GETMINMAXINFO => {
                let s = frame::scale(hwnd);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (640.0 * s) as i32, y: (460.0 * s) as i32 };
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                window.rebuild_in(10);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if w.0 as u32 != SPI_SETWORKAREA.0 {
                    window.rebuild_in(200);
                }
            }
            WM_MOUSEMOVE => {
                window.pointer.set(point());
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                if window.active.get().is_some() { window.react(Event::Drag) } else { window.invalidate() }
            }
            WM_MOUSELEAVE => {
                window.pointer.set((-1.0, -1.0));
                window.invalidate();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                window.pointer.set(point());
                window.typing.set(false);
                SetCapture(hwnd);
                window.react(Event::Press);
            }
            WM_LBUTTONUP => {
                window.pointer.set(point());
                let _ = ReleaseCapture();
                window.react(Event::Release);
            }
            WM_XBUTTONUP if hiword(w) as u16 == XBUTTON1 => window.back(),
            WM_MOUSEWHEEL => window.on_wheel(hiword(w)),
            WM_KEYDOWN => {
                window.on_key(VIRTUAL_KEY(w.0 as u16));
            }
            WM_SYSKEYDOWN if w.0 as u16 == VK_LEFT.0 => window.back(),
            WM_CHAR => window.on_char(w.0 as u16),
            WM_TIMER if w.0 == TIMER_REBUILD => {
                let _ = KillTimer(Some(hwnd), TIMER_REBUILD);
                if let Err(e) = window.build() {
                    log!("rebuild: {e}");
                    window.rebuild_in(1000);
                }
            }
            WM_TIMER if w.0 == TIMER_SEARCH => window.look(),
            WM_TIMER if w.0 == TIMER_BLINK && window.typing.get() => {
                window.lit.set(!window.lit.get());
                window.invalidate();
            }
            WM_COPYDATA => {
                let data = &*(l.0 as *const COPYDATASTRUCT);
                if data.dwData == ASKED {
                    let bytes = if data.cbData == 0 { &[] } else { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
                    let words = String::from_utf8_lossy(bytes).into_owned();
                    window.come_back(crate::asked(&[words]));
                    return LRESULT(1);
                }
            }
            MSG_NEWS => window.received(*Box::from_raw(l.0 as *mut News)),
            MSG_PICTURE => {
                window.pictures.receive(l, window.view.borrow().as_ref().map(|v| &*v.gfx));
                window.invalidate();
            }
            m if m == ipc::config_message() => window.reload(),
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(raw));
                PostQuitMessage(0);
                return default();
            }
            _ => return default(),
        }
        LRESULT(0)
    }
}

/// Opens the window, or brings forward the one there is.
pub fn run(page: Option<Page>) {
    if let Some(hwnd) = ipc::find(CLASS) {
        let words = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
        let data = COPYDATASTRUCT { dwData: ASKED, cbData: words.len() as u32, lpData: words.as_ptr() as *mut _ };
        unsafe {
            let _ = AllowSetForegroundWindow(velora_core::win::window_pid(hwnd));
            SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&raw const data as isize), SMTO_ABORTIFHUNG, 2000, None);
        }
        return;
    }
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) } {
        return log!("OleInitialize: {e}");
    }
    let _window = match Window::open(page.unwrap_or(Page::Home)) {
        Ok(window) => window,
        Err(e) => return log!("start: {e}"),
    };
    run_message_loop();
}
