//! What each page shows. A page is laid out once for painting and once for every click.

use crate::pictures::{Pictures, Tone, sized};
use crate::service::{self, Detail, Failure, Owned, Product};
use crate::words::{self, Category};
use std::cell::RefCell;
use std::collections::HashMap;
use velora_core::gfx::{self, Bitmap, Font, RectF, TextLayout, rect};
use velora_core::i18n::tr;
use velora_core::ui::{Align, Ui, height, id, inset, width};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Home,
    Apps,
    Games,
    Updates,
    Search(String),
    /// By its identifier or, for one of this computer, by the family of its package.
    Product(String),
}

impl Page {
    pub const MAIN: [Self; 4] = [Self::Home, Self::Apps, Self::Games, Self::Updates];

    pub fn title(&self) -> &str {
        match self {
            Self::Home => tr("Discover", "Descubrir"),
            Self::Apps => tr("Apps", "Aplicaciones"),
            Self::Games => tr("Games", "Juegos"),
            Self::Updates => tr("Updates", "Actualizaciones"),
            Self::Search(words) => words,
            Self::Product(id) => id,
        }
    }

    pub fn glyph(&self) -> char {
        match self {
            Self::Home => '\u{E734}',
            Self::Apps => '\u{E71D}',
            Self::Games => '\u{E7FC}',
            Self::Updates => '\u{E896}',
            Self::Search(_) => '\u{E721}',
            Self::Product(_) => '\u{E719}',
        }
    }
}

/// What the store is asked for, to have a list.
pub type Ask = Vec<String>;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Loading,
    /// There is at least another page.
    More,
    End,
    Failed(Failure),
}

#[derive(Default)]
pub struct Shelf {
    pub items: Vec<Product>,
    pub page: u32,
    pub state: State,
}

/// Something that is being installed or updated, or that could not be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Job {
    pub at: Option<f32>,
    pub trouble: Option<Failure>,
    pub updates: bool,
}

/// Those that have a newer version.
#[derive(Default)]
pub struct Updates {
    pub looking: bool,
    pub found: Option<Vec<Owned>>,
    pub trouble: Option<Failure>,
}

/// By the text itself and its width.
pub type Texts = HashMap<(String, i32), (TextLayout, f32)>;

/// What the user has chosen in each page.
#[derive(Clone, Default)]
pub struct Choices {
    /// Of applications and of games: the list, and the category counting from one.
    pub ranks: [usize; 2],
    pub categories: [usize; 2],
    /// How far the screenshots are, in pixels.
    pub shots: f32,
    pub unfolded: bool,
    /// The one that is seen large.
    pub large: Option<usize>,
}

pub struct Data<'a> {
    pub shelves: &'a HashMap<Ask, Shelf>,
    pub details: &'a HashMap<String, Result<Detail, Failure>>,
    /// `None` until it is known.
    pub owned: Option<&'a Vec<Owned>>,
    pub updates: &'a Updates,
    pub jobs: &'a HashMap<String, Job>,
    pub pictures: &'a Pictures,
    /// Those of what is on this computer, by its identifier.
    pub icons: &'a HashMap<String, Bitmap>,
    pub choices: &'a Choices,
    /// Texts that are already laid out, with their height.
    pub texts: &'a RefCell<Texts>,
    pub reading: &'a Font,
}

/// The job of bringing the Microsoft Store itself up to date.
pub const ITSELF: &str = "store";

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Bring the Microsoft Store itself up to date.
    Renew,
    Go(Page),
    Back,
    Retry,
    Rank(usize, usize),
    Category(usize, usize),
    Install(Product),
    Open(Product),
    Web(String),
    Update(String),
    UpdateAll,
    Look,
    Shots(f32),
    Large(Option<usize>),
    Unfold,
}

const APP_RANKS: [&str; 3] = ["top-free", "new-and-trending", "top-paid"];
const GAME_RANKS: [&str; 2] = ["top-free", "top-paid"];

fn browse(what: &str, rank: &str, category: Option<&Category>) -> Ask {
    let mut ask = vec![what.to_owned(), rank.to_owned()];
    if let Some((name, _)) = category {
        ask.extend(["--category".to_owned(), (*name).to_owned()]);
    }
    ask
}

fn similar(id: &str) -> Ask {
    vec!["similar".to_owned(), id.to_owned()]
}

/// The lists a page needs, and whether each one has several pages.
pub fn asks(page: &Page, choices: &Choices) -> Vec<(Ask, bool)> {
    let chosen = |list: &'static [Category], at: usize| at.checked_sub(1).and_then(|i| list.get(i));
    match page {
        Page::Home => ["top-free", "new-and-trending"]
            .into_iter()
            .map(|rank| (browse("browse-apps", rank, None), true))
            .chain([(browse("browse-games", "top-free", None), true)])
            .collect(),
        Page::Apps => vec![(browse("browse-apps", APP_RANKS[choices.ranks[0]], chosen(words::APPS, choices.categories[0])), true)],
        Page::Games => vec![(browse("browse-games", GAME_RANKS[choices.ranks[1]], chosen(words::GAMES, choices.categories[1])), true)],
        Page::Search(words) => vec![(service::search(words), false)],
        Page::Product(id) if service::is_product(id) => vec![(similar(id), false)],
        Page::Product(_) | Page::Updates => Vec::new(),
    }
}

pub struct Builder<'a, 'b> {
    pub ui: &'a mut Ui<'b>,
    pub d: Data<'a>,
    pub actions: Vec<Action>,
    /// Icons of this computer that are missing.
    pub wanted: Vec<String>,
    pub x: f32,
    pub w: f32,
    pub y: f32,
}

const CARD: f32 = 84.0;
const GAP: f32 = 8.0;
const LINE: f32 = 21.0;
/// Lines of a long text before asking for the rest.
const FEW: f32 = 7.0;
const SHOT: f32 = 250.0;

impl Builder<'_, '_> {
    fn s(&self) -> f32 {
        self.ui.s
    }

    fn space(&mut self, much: f32) {
        self.y += (much * self.s()).round();
    }

    fn row(&mut self, tall: f32) -> RectF {
        let r = rect(self.x, self.y, self.w, (tall * self.s()).round());
        self.y = r.bottom;
        r
    }

    fn note(&mut self, text: &str) {
        let r = self.row(28.0);
        self.ui.text(text, &self.ui.fonts.text, r, self.ui.t.colors.text_secondary, Align::Left);
    }

    /// The name of a part of the page. Returns whether what is at its right was clicked.
    fn heading(&mut self, text: &str, more: Option<&str>) -> bool {
        let s = self.s();
        let r = self.row(40.0);
        self.ui.text(text, &self.ui.fonts.strong, r, self.ui.t.colors.text, Align::Left);
        let Some(more) = more else { return false };
        let w = self.ui.measure(more, &self.ui.fonts.text) + 24.0 * s;
        let at = RectF { left: r.right - w, top: r.top + 5.0 * s, bottom: r.bottom - 5.0 * s, ..r };
        let touch = self.ui.touch(id((text, "more")), at);
        if touch.hover {
            self.ui.fill(at, self.ui.t.shape.radius, self.ui.t.window.item_hover);
        }
        self.ui.text(more, &self.ui.fonts.text, at, self.ui.t.colors.accent, Align::Center);
        touch.clicked
    }

    pub fn page(&mut self, page: &Page) {
        match page {
            Page::Home => self.home(),
            Page::Apps => self.browse(0),
            Page::Games => self.browse(1),
            Page::Updates => self.updates(),
            Page::Search(words) => self.search(words),
            Page::Product(id) => self.product(id),
        }
    }

    fn title(&mut self, text: &str) {
        let r = self.row(52.0);
        self.ui.text(text, &self.ui.fonts.title, r, self.ui.t.colors.text, Align::Left);
    }

    // Lists.

    fn home(&mut self) {
        self.title(tr("Discover", "Descubrir"));
        let all = asks(&Page::Home, self.d.choices);
        let names = [
            (tr("Most downloaded", "Las más descargadas"), Page::Apps, 0),
            (tr("New and popular", "Nuevas y populares"), Page::Apps, 1),
            (tr("Games", "Juegos"), Page::Games, 0),
        ];
        for ((ask, _), (name, page, rank)) in all.iter().zip(names) {
            if self.heading(name, Some(tr("See all", "Ver todo"))) {
                let list = usize::from(page == Page::Games);
                self.actions.extend([Action::Category(list, 0), Action::Rank(list, rank), Action::Go(page)]);
            }
            // Two rows, or a few when they are one under another.
            let most = (2 * self.columns()).max(4);
            self.shelf(ask, Some(most));
            self.space(14.0);
        }
    }

    fn browse(&mut self, list: usize) {
        let (page, categories) = if list == 0 { (Page::Apps, words::APPS) } else { (Page::Games, words::GAMES) };
        self.title(page.title());
        let ranks: &[&str] = &[tr("Free", "Gratis"), tr("New", "Nuevas"), tr("Paid", "De pago")];
        let ranks: Vec<&str> = if list == 0 { ranks.to_vec() } else { vec![ranks[0], ranks[2]] };
        if let Some(i) = self.chips(("rank", list), &ranks, self.d.choices.ranks[list], true) {
            self.actions.push(Action::Rank(list, i));
        }
        self.space(4.0);
        let names: Vec<&str> = [tr("All", "Todas")].into_iter().chain(categories.iter().map(|(_, (en, es))| tr(en, es))).collect();
        if let Some(i) = self.chips(("category", list), &names, self.d.choices.categories[list], false) {
            self.actions.push(Action::Category(list, i));
        }
        self.space(12.0);
        let asks = asks(&page, self.d.choices);
        self.shelf(&asks[0].0, None);
    }

    fn search(&mut self, text: &str) {
        self.title(&format!("“{text}”"));
        let ask = service::search(text);
        let empty = self.d.shelves.get(&ask).is_some_and(|s| s.state == State::End && s.items.is_empty());
        if empty {
            return self.note(tr("The store has nothing with those words.", "La tienda no tiene nada con esas palabras."));
        }
        self.shelf(&ask, None);
    }

    /// Several choices, one after another in as many rows as they need. Returns the one that was clicked.
    fn chips(&mut self, key: (&str, usize), names: &[&str], at: usize, strong: bool) -> Option<usize> {
        let s = self.s();
        let (tall, gap) = ((30.0 * s).round(), (6.0 * s).round());
        let (mut x, mut y, mut clicked) = (self.x, self.y, None);
        for (i, name) in names.iter().enumerate() {
            let w = (self.ui.measure(name, &self.ui.fonts.text) + 26.0 * s).round();
            if x + w > self.x + self.w && x > self.x {
                (x, y) = (self.x, y + tall + gap);
            }
            let r = rect(x, y, w, tall);
            let touch = self.ui.touch(id((key, i)), r);
            let (t, chosen) = (self.ui.t, i == at);
            let round = 15.0;
            let ink = match (chosen, strong) {
                (true, true) => {
                    self.ui.fill(r, round, t.colors.accent.faded(if touch.hover { 0.88 } else { 1.0 }));
                    velora_core::ui::on(t.colors.accent)
                }
                (true, false) => {
                    self.ui.fill(r, round, t.colors.accent.faded(0.22));
                    self.ui.stroke(r, round, t.colors.accent);
                    t.colors.text
                }
                (false, _) => {
                    self.ui.fill(r, round, if touch.hover { t.window.item_hover } else { t.window.control });
                    self.ui.stroke(r, round, t.colors.stroke);
                    t.colors.text
                }
            };
            self.ui.text(name, &self.ui.fonts.text, r, ink, Align::Center);
            if touch.clicked && !chosen {
                clicked = Some(i);
            }
            x += w + gap;
        }
        self.y = y + tall + gap;
        clicked
    }

    fn columns(&self) -> usize {
        let s = self.s();
        (((self.w + GAP * s) / ((286.0 + GAP) * s)).floor() as usize).max(1)
    }

    /// The cards of a list, up to `most`.
    fn shelf(&mut self, ask: &Ask, most: Option<usize>) {
        let shelf = self.d.shelves.get(ask);
        let items: &[Product] = shelf.map_or(&[], |s| &s.items);
        let items = &items[..items.len().min(most.unwrap_or(usize::MAX))];
        let state = shelf.map_or(&State::Loading, |s| &s.state);
        let columns = self.columns();
        let s = self.s();
        let (gap, tall) = ((GAP * s).round(), (CARD * s).round());
        let wide = ((self.w - gap * (columns - 1) as f32) / columns as f32).floor();
        // While they come there are as many places as cards there will be, so that nothing jumps.
        let waiting = if *state == State::Loading { most.unwrap_or(items.len() + 3 * columns).saturating_sub(items.len()) } else { 0 };
        let total = items.len() + waiting;
        for i in 0..total {
            let r = rect(self.x + (i % columns) as f32 * (wide + gap), self.y + (i / columns) as f32 * (tall + gap), wide, tall);
            if !self.ui.visible(&r) {
                continue;
            }
            match items.get(i) {
                Some(product) => self.card(product, r),
                None => self.ui.fill(r, 8.0, self.ui.t.window.control.faded(0.5)),
            }
        }
        self.y += total.div_ceil(columns) as f32 * (tall + gap);
        if let State::Failed(failure) = state {
            self.failure(failure);
        }
    }

    fn failure(&mut self, failure: &Failure) {
        self.space(6.0);
        self.note(&words::trouble(failure));
        let s = self.s();
        let label = tr("Try again", "Reintentar");
        let r = self.row(34.0);
        if self.ui.button(id("retry"), label, RectF { right: r.left + self.ui.button_width(label) + 10.0 * s, ..r }, false) {
            self.actions.push(Action::Retry);
        }
    }

    fn card(&mut self, product: &Product, r: RectF) {
        let s = self.s();
        let t = self.ui.t;
        let touch = self.ui.touch(id(("card", &product.id, r.left as i32, r.top as i32)), r);
        self.ui.fill(r, 8.0, t.window.control);
        if touch.hover {
            self.ui.fill(r, 8.0, t.window.item_hover);
        }
        self.ui.stroke(r, 8.0, t.colors.stroke);
        let side = 56.0 * s;
        let icon = rect((r.left + 14.0 * s).round(), (r.top + (height(&r) - side) / 2.0).round(), side.round(), side.round());
        self.logo(product, icon);
        let text = RectF { left: icon.right + 14.0 * s, right: r.right - 12.0 * s, ..r };
        let line = |from: f32, to: f32| RectF { top: r.top + from * s, bottom: r.top + to * s, ..text };
        self.ui.text(&product.name, &self.ui.fonts.strong, line(11.0, 32.0), t.colors.text, Align::Left);
        self.ui.text(&product.publisher, &self.ui.fonts.small, line(31.0, 51.0), t.colors.text_secondary, Align::Left);
        let (state, color) = self.state(product);
        self.ui.text(&state, &self.ui.fonts.small, line(51.0, 71.0), color, Align::Left);
        if touch.clicked {
            self.actions.push(Action::Go(Page::Product(product.id.clone())));
        }
    }

    /// The price, or how it is on this computer.
    fn state(&self, product: &Product) -> (String, velora_core::theme::Color) {
        let c = &self.ui.t.colors;
        if let Some(job) = self.job(product).filter(|j| j.trouble.is_none()) {
            return (doing(job), c.accent);
        }
        if self.update_of(product).is_some() {
            return (tr("Update available", "Actualización disponible").into(), c.accent);
        }
        if self.is_owned(product) {
            return (tr("Installed", "Instalada").into(), c.accent);
        }
        let facts: Vec<&str> = [product.price.as_str(), &product.category].into_iter().filter(|t| !t.is_empty()).collect();
        (facts.join(" · "), c.text_secondary)
    }

    fn is_owned(&self, product: &Product) -> bool {
        self.d.owned.is_some_and(|all| all.iter().any(|o| o.is(product)))
    }

    fn update_of(&self, product: &Product) -> Option<&Owned> {
        self.d.updates.found.iter().flatten().find(|o| o.is(product))
    }

    fn job(&self, product: &Product) -> Option<&Job> {
        self.d.jobs.get(&product.id).or_else(|| product.families.iter().find_map(|f| self.d.jobs.get(f)))
    }

    /// The logo of a product, or its first letter while there is none.
    fn logo(&self, product: &Product, r: RectF) {
        let Some(c) = self.ui.canvas else { return };
        let side = width(&r).round() as u32;
        let picture = (!product.logo.is_empty()).then(|| self.d.pictures.get(&sized(&product.logo, side, side, false))).flatten();
        match picture {
            Some(picture) => {
                // White on white, or black on black, would be nothing.
                let t = self.ui.t;
                match picture.tone {
                    Tone::Light if !t.dark => self.ui.fill(r, 10.0, t.colors.accent),
                    Tone::Dark if t.dark => self.ui.fill(r, 10.0, velora_core::theme::Color::rgb(236, 238, 241)),
                    _ => {}
                }
                c.image_round(&picture.bitmap, r, 10.0 * self.s());
            }
            None => self.letter(&product.name, r),
        }
    }

    fn letter(&self, name: &str, r: RectF) {
        let accent = self.ui.t.colors.accent;
        self.ui.fill(r, 10.0, accent.faded(0.18));
        let first: String = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default();
        self.ui.text(&first, &self.ui.fonts.title, r, accent, Align::Center);
    }

    // One product.

    fn product(&mut self, key: &str) {
        let s = self.s();
        let r = self.row(34.0);
        let label = tr("Back", "Volver");
        let back = RectF { left: r.left - 8.0 * s, right: r.left + 88.0 * s, ..r };
        let touch = self.ui.touch(id("back"), back);
        if touch.hover {
            self.ui.fill(back, self.ui.t.shape.radius, self.ui.t.window.item_hover);
        }
        self.ui.text("\u{E72B}", &self.ui.fonts.small_glyphs, RectF { right: back.left + 28.0 * s, ..back }, self.ui.t.colors.text_secondary, Align::Center);
        self.ui.text(label, &self.ui.fonts.text, RectF { left: back.left + 30.0 * s, ..back }, self.ui.t.colors.text_secondary, Align::Left);
        if touch.clicked {
            self.actions.push(Action::Back);
        }
        self.space(10.0);

        let details = self.d.details;
        let detail = match details.get(key) {
            Some(Ok(detail)) => Some(detail),
            Some(Err(failure)) => return self.failure(failure),
            None => None,
        };
        // What the list already said, until the rest comes.
        let shelves = self.d.shelves;
        let known = detail.map(|d| &d.product).or_else(|| shelves.values().flat_map(|s| &s.items).find(|p| p.id == key));
        let Some(product) = known else { return self.note(tr("Asking the store…", "Preguntando a la tienda…")) };

        let side = 112.0 * s;
        let top = self.y;
        self.logo(product, rect(self.x, top, side.round(), side.round()));
        let left = self.x + side + 24.0 * s;
        let line = |from: f32, to: f32| RectF { left, top: top + from * s, right: self.x + self.w, bottom: top + to * s };
        let t = self.ui.t;
        self.ui.text(&product.name, &self.ui.fonts.title, line(-4.0, 38.0), t.colors.text, Align::Left);
        self.ui.text(&product.publisher, &self.ui.fonts.text, line(38.0, 60.0), t.colors.accent, Align::Left);
        let mut facts = vec![product.price.clone(), product.category.clone()];
        if let Some(detail) = detail {
            facts.push(detail.age.clone());
            if let Some((stars, count)) = detail.rating {
                facts.push(format!("★ {stars:.1} ({})", words::people(count)));
            }
            if detail.trial && !product.free {
                facts.push(tr("Can be tried", "Se puede probar").into());
            }
        }
        facts.retain(|f| !f.is_empty());
        self.ui.text(&facts.join("  ·  "), &self.ui.fonts.small, line(60.0, 80.0), t.colors.text_secondary, Align::Left);
        self.buttons(product, left, top + 88.0 * s);
        self.y = top + side.max(126.0 * s);
        self.space(6.0);
        let job = self.job(product).cloned();
        if let Some(failure) = job.and_then(|j| j.trouble) {
            self.note(&format!("{} {}", tr("It could not be done.", "No se pudo hacer."), words::trouble(&failure)));
        } else if product.free && !self.is_owned(product) {
            let r = self.row(22.0);
            let text = tr("Installing it means that you accept the terms of its author and of the Microsoft Store.", "Al instalarla aceptas las condiciones de su autor y de la Microsoft Store.");
            self.ui.text(text, &self.ui.fonts.small, r, t.colors.text_secondary, Align::Left);
        }
        self.space(12.0);

        let Some(detail) = detail else { return self.note(tr("Asking the store…", "Preguntando a la tienda…")) };
        self.screenshots(detail);
        if !detail.description.is_empty() {
            self.heading(tr("Description", "Descripción"), None);
            self.long(&detail.description);
        }
        if !detail.notes.is_empty() {
            self.heading(tr("New in this version", "Novedades de esta versión"), None);
            self.long(&detail.notes);
        }
        let ask = similar(&product.id);
        if self.d.shelves.get(&ask).is_some_and(|s| !s.items.is_empty()) {
            self.heading(tr("Similar", "Parecidas"), None);
            let most = (2 * self.columns()).max(4);
            self.shelf(&ask, Some(most));
        }
    }

    /// What can be done with it, or how it is going.
    fn buttons(&mut self, product: &Product, left: f32, top: f32) {
        let s = self.s();
        let t = self.ui.t;
        if let Some(job) = self.job(product).filter(|j| j.trouble.is_none()) {
            let r = rect(left, top + 4.0 * s, (280.0 * s).min(self.x + self.w - left), 6.0 * s);
            self.progress(job, r);
            self.ui.text(&doing(job), &self.ui.fonts.small, rect(left, r.bottom + 3.0 * s, 280.0 * s, 20.0 * s), t.colors.text_secondary, Align::Left);
            return;
        }
        let mut x = left;
        let mut button = |label: &str, main: bool| {
            let w = (self.ui.button_width(label) + 16.0 * s).max(104.0 * s);
            let clicked = self.ui.button(id(("do", label)), label, rect(x, top, w, 32.0 * s), main);
            x += w + 8.0 * s;
            clicked
        };
        let mut actions = Vec::new();
        let update = self.d.updates.found.iter().flatten().find(|o| o.is(product));
        if let Some(update) = update
            && button(tr("Update", "Actualizar"), true)
        {
            actions.push(Action::Update(update.id.clone()));
        }
        let owned = self.d.owned.is_some_and(|all| all.iter().any(|o| o.is(product)));
        if owned && !product.families.is_empty() {
            if button(tr("Open", "Abrir"), update.is_none()) {
                actions.push(Action::Open(product.clone()));
            }
        } else if owned {
            // Those that are not in a package do not say what they opened.
            if update.is_none() {
                self.ui.text(tr("It is installed.", "Está instalada."), &self.ui.fonts.text, rect(left, top, 300.0 * s, 32.0 * s), t.colors.accent, Align::Left);
            }
        } else if product.free {
            if button(tr("Install", "Instalar"), true) {
                actions.push(Action::Install(product.clone()));
            }
        } else if button(tr("Buy on the web of the store", "Comprar en la web de la tienda"), true) {
            actions.push(Action::Web(product.id.clone()));
        }
        self.actions.extend(actions);
    }

    fn progress(&self, job: &Job, r: RectF) {
        let round = 3.0;
        self.ui.fill(r, round, self.ui.t.colors.text_disabled.faded(0.5));
        let at = job.at.unwrap_or(0.0).max(0.03);
        self.ui.fill(RectF { right: r.left + width(&r) * at, ..r }, round, self.ui.t.colors.accent);
    }

    fn screenshots(&mut self, detail: &Detail) {
        if detail.screenshots.is_empty() {
            return;
        }
        let s = self.s();
        let (tall, gap) = ((SHOT * s).round(), (10.0 * s).round());
        let whole = self.row(SHOT);
        self.space(14.0);
        // As wide as each one is, once it is here.
        let pictures: Vec<Option<Bitmap>> = detail.screenshots.iter().map(|a| Some(self.d.pictures.get(&sized(a, large(s), tall as u32, true))?.bitmap)).collect();
        let widths: Vec<f32> = pictures
            .iter()
            .map(|p| p.as_ref().map(gfx::bitmap_size).map_or(16.0 / 9.0, |(w, h)| w / h.max(1.0)))
            .map(|shape| (tall * shape).round())
            .collect();
        let total: f32 = widths.iter().sum::<f32>() + gap * (widths.len() - 1) as f32;
        let last = (total - width(&whole)).max(0.0);
        let far = self.d.choices.shots.clamp(0.0, last);
        let mut buttons = Vec::new();
        for (sign, side, there) in [("\u{E76B}", -1.0, far > 0.5), ("\u{E76C}", 1.0, far < last - 0.5)] {
            if there {
                let x = if side < 0.0 { whole.left + 10.0 * s } else { whole.right - 46.0 * s };
                buttons.push((sign, side, rect(x, whole.top + (tall - 36.0 * s) / 2.0, 36.0 * s, 36.0 * s)));
            }
        }
        // The buttons go first, so that a click on them is not for the picture.
        for (sign, side, r) in &buttons {
            if self.ui.touch(id(("shots", *sign)), *r).clicked {
                self.actions.push(Action::Shots((far + side * width(&whole) * 0.8).clamp(0.0, last)));
            }
        }
        let mut x = whole.left - far.round();
        let mut draw = |c: Option<&velora_core::gfx::Canvas>, actions: &mut Vec<Action>, ui: &Ui| {
            for (i, (picture, w)) in pictures.iter().zip(&widths).enumerate() {
                let r = rect(x, whole.top, *w, tall);
                x += w + gap;
                if r.right < whole.left || r.left > whole.right {
                    continue;
                }
                match (c, picture) {
                    (Some(c), Some(picture)) => c.image_round(picture, r, 8.0 * s),
                    _ => ui.fill(r, 8.0, ui.t.window.control),
                }
                let seen = RectF { left: r.left.max(whole.left), right: r.right.min(whole.right), ..r };
                if ui.touch(id(("shot", i)), seen).clicked {
                    actions.push(Action::Large(Some(i)));
                }
            }
        };
        let (canvas, ui) = (self.ui.canvas, &*self.ui);
        let actions = &mut self.actions;
        match canvas {
            Some(c) => c.clipped(whole, || draw(Some(c), actions, ui)),
            None => draw(None, actions, ui),
        }
        for (sign, _, r) in buttons {
            let t = self.ui.t;
            self.ui.fill(r, 18.0, t.window.body.alpha(0.92));
            self.ui.stroke(r, 18.0, t.colors.stroke);
            self.ui.text(sign, &self.ui.fonts.small_glyphs, r, t.colors.text, Align::Center);
        }
    }

    /// The screenshot that is seen large, over everything.
    pub fn large(&mut self, key: &str, area: RectF) {
        let (Some(i), Some(Ok(detail))) = (self.d.choices.large, self.d.details.get(key)) else { return };
        let (Some(address), s) = (detail.screenshots.get(i), self.s()) else { return };
        let count = detail.screenshots.len();
        let picture = self.d.pictures.get(&sized(address, large(s), (SHOT * s).round() as u32, true));
        self.ui.fill(area, 0.0, velora_core::theme::Color::rgb(0, 0, 0).alpha(0.78));
        let room = inset(area, 64.0 * s, 48.0 * s);
        let Some(picture) = picture.map(|p| p.bitmap) else { return };
        let (w, h) = gfx::bitmap_size(&picture);
        let scale = (width(&room) / w).min(height(&room) / h).min(1.6);
        let (w, h) = ((w * scale).round(), (h * scale).round());
        let r = rect((area.left + (width(&area) - w) / 2.0).round(), (area.top + (height(&area) - h) / 2.0).round(), w, h);
        if let Some(c) = self.ui.canvas {
            c.image_round(&picture, r, 8.0 * s);
        }
        let mut chosen = None;
        for (sign, x, to) in [("\u{E76B}", area.left + 14.0 * s, i.checked_sub(1)), ("\u{E76C}", area.right - 50.0 * s, Some(i + 1).filter(|n| *n < count))] {
            let Some(to) = to else { continue };
            let at = rect(x, area.top + (height(&area) - 36.0 * s) / 2.0, 36.0 * s, 36.0 * s);
            let touch = self.ui.touch(id(("large", sign)), at);
            let white = velora_core::theme::Color::rgb(255, 255, 255);
            self.ui.fill(at, 18.0, white.alpha(if touch.hover { 0.28 } else { 0.14 }));
            self.ui.text(sign, &self.ui.fonts.small_glyphs, at, white, Align::Center);
            if touch.clicked {
                chosen = Some(Action::Large(Some(to)));
            }
        }
        // Anywhere else closes it.
        let touch = self.ui.touch(id("large"), area);
        if let Some(action) = chosen.or(touch.clicked.then_some(Action::Large(None))) {
            self.actions = vec![action];
        }
    }

    /// A text of many lines, folded until the user asks for all of it.
    fn long(&mut self, text: &str) {
        let s = self.s();
        let wide = self.w.min(860.0 * s);
        let key = (text.to_owned(), wide as i32);
        let known = self.d.texts.borrow().get(&key).cloned();
        let Some((layout, tall)) = known.or_else(|| {
            let layout = self.ui.gfx.layout(text, self.d.reading, wide, 100_000.0).ok()?;
            let tall = gfx::measure(&layout).1;
            self.d.texts.borrow_mut().insert(key, (layout.clone(), tall));
            Some((layout, tall))
        }) else {
            return;
        };
        let folded = !self.d.choices.unfolded && tall > (FEW + 2.0) * LINE * s;
        let seen = if folded { FEW * LINE * s } else { tall };
        let r = rect(self.x, self.y, wide, seen.round());
        if let Some(c) = self.ui.canvas.filter(|_| self.ui.visible(&r)) {
            c.clipped(r, || c.text(&layout, r.left, r.top, self.ui.t.colors.text));
        }
        self.y = r.bottom;
        self.space(6.0);
        if folded {
            let label = tr("Read more", "Leer más");
            let r = self.row(32.0);
            if self.ui.button(id(("unfold", text.len())), label, RectF { right: r.left + self.ui.button_width(label) + 10.0 * s, ..r }, false) {
                self.actions.push(Action::Unfold);
            }
        }
        self.space(12.0);
    }

    /// What can be done where the store has no command, or one that is too `old`.
    pub fn closed(&mut self, old: bool) {
        if old {
            self.title(tr("The Microsoft Store needs an update", "La Microsoft Store necesita una actualización"));
            self.note(tr("Velora Store works through it, and the one of this Windows is too old.", "La Velora Store funciona a través de ella, y la de este Windows es demasiado antigua."));
            self.note(tr("It takes a few minutes, and nothing else changes.", "Tarda unos minutos y no cambia nada más."));
        } else {
            self.title(tr("There is no Microsoft Store", "No hay Microsoft Store"));
            self.note(tr("Velora Store works through it, and this Windows does not have it.", "La Velora Store funciona a través de ella, y este Windows no la tiene."));
        }
        self.space(10.0);
        let s = self.s();
        let job = self.d.jobs.get(ITSELF).cloned();
        if let Some(job) = job.as_ref().filter(|j| j.trouble.is_none()) {
            let r = self.row(30.0);
            self.progress(job, rect(r.left, r.top + 2.0 * s, (320.0 * s).min(self.w), 6.0 * s));
            self.ui.text(&doing(job), &self.ui.fonts.small, RectF { top: r.top + 10.0 * s, ..r }, self.ui.t.colors.text_secondary, Align::Left);
            return;
        }
        if let Some(failure) = job.and_then(|j| j.trouble) {
            self.note(&words::trouble(&failure));
        }
        let r = self.row(34.0);
        let mut x = r.left;
        for (label, main, action, there) in [
            (tr("Update the Microsoft Store", "Actualizar la Microsoft Store"), true, Action::Renew, old),
            (tr("Open the web of the store", "Abrir la web de la tienda"), !old, Action::Web(String::new()), true),
        ] {
            if there {
                let w = self.ui.button_width(label) + 10.0 * s;
                if self.ui.button(id(("closed", label)), label, RectF { left: x, right: x + w, ..r }, main) {
                    self.actions.push(action);
                }
                x += w + 8.0 * s;
            }
        }
    }

    // What is on this computer.

    fn updates(&mut self) {
        self.title(tr("Updates", "Actualizaciones"));
        let updates = self.d.updates;
        let found: &[Owned] = updates.found.as_deref().unwrap_or(&[]);
        let s = self.s();
        let text = match (updates.looking, found.len()) {
            (true, _) => tr("Looking for new versions. It takes a few seconds…", "Buscando versiones nuevas. Tarda unos segundos…").to_owned(),
            (_, 0) if updates.found.is_some() => tr("Everything is up to date.", "Todo está al día.").to_owned(),
            (_, 0) => String::new(),
            (_, n) => {
                let one = ("One application has a newer version.", "Una aplicación tiene una versión más nueva.");
                let many = ("{} applications have a newer version.", "{} aplicaciones tienen una versión más nueva.");
                velora_core::i18n::fill(velora_core::i18n::plural(n as u64, one, many), &[&n.to_string()])
            }
        };
        let r = self.row(36.0);
        self.ui.text(&text, &self.ui.fonts.text, r, self.ui.t.colors.text_secondary, Align::Left);
        let mut right = r.right;
        let waiting = found.iter().filter(|o| self.d.jobs.get(&o.id).is_none_or(|j| j.trouble.is_some())).count();
        for (label, main, action, there) in [
            (tr("Update all", "Actualizar todo"), true, Action::UpdateAll, waiting > 1),
            (tr("Look again", "Buscar de nuevo"), false, Action::Look, !updates.looking),
        ] {
            if there {
                let w = self.ui.button_width(label) + 12.0 * s;
                if self.ui.button(id(("updates", label)), label, rect(right - w, r.top + 2.0 * s, w, 32.0 * s), main) {
                    self.actions.push(action);
                }
                right -= w + 8.0 * s;
            }
        }
        self.space(6.0);
        if let Some(failure) = &updates.trouble {
            self.note(&words::trouble(failure));
        }
        for one in found {
            self.line(one, true);
        }
        let Some(owned) = self.d.owned.filter(|o| !o.is_empty()) else { return };
        self.space(10.0);
        self.heading(&format!("{} ({})", tr("On this computer", "En este equipo"), owned.len()), None);
        for one in owned {
            self.line(one, false);
        }
    }

    fn line(&mut self, one: &Owned, newer: bool) {
        let s = self.s();
        let r = self.row(56.0);
        self.space(4.0);
        if !self.ui.visible(&r) {
            return;
        }
        let t = self.ui.t;
        let job = self.d.jobs.get(&one.id);
        // The button goes first, so that a click on it is not for the row.
        let label = tr("Update", "Actualizar");
        let w = self.ui.button_width(label) + 10.0 * s;
        let button = rect(r.right - w - 12.0 * s, r.top + 12.0 * s, w, 32.0 * s);
        let idle = job.is_none_or(|j| j.trouble.is_some());
        let updates = newer && idle && self.ui.touch(id(("update", &one.id)), button).clicked;
        let touch = self.ui.touch(id(("line", &one.id, newer)), r);
        self.ui.fill(r, 8.0, if touch.hover { t.window.item_hover } else { t.window.control });
        self.ui.stroke(r, 8.0, t.colors.stroke);
        let icon = rect((r.left + 12.0 * s).round(), (r.top + 10.0 * s).round(), (36.0 * s).round(), (36.0 * s).round());
        match (self.d.icons.get(&one.id), self.ui.canvas) {
            (Some(bitmap), Some(c)) => c.image(bitmap, icon, 1.0),
            _ => {
                self.wanted.push(one.id.clone());
                self.letter(&one.name, icon);
            }
        }
        let text = RectF { left: icon.right + 14.0 * s, right: if newer { button.left - 12.0 * s } else { r.right - 14.0 * s }, ..r };
        self.ui.text(&one.name, &self.ui.fonts.text, RectF { top: r.top + 7.0 * s, bottom: r.top + 29.0 * s, ..text }, t.colors.text, Align::Left);
        let trouble = job.and_then(|j| j.trouble.as_ref()).map(words::trouble);
        let detail = trouble.unwrap_or_else(|| [one.publisher.as_str(), &one.version].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "));
        self.ui.text(&detail, &self.ui.fonts.small, RectF { top: r.top + 28.0 * s, bottom: r.top + 48.0 * s, ..text }, t.colors.text_secondary, Align::Left);
        if newer {
            match job.filter(|j| j.trouble.is_none()) {
                Some(job) => {
                    let at = RectF { left: button.left - 60.0 * s, top: r.top + 14.0 * s, right: button.right, bottom: r.top + 32.0 * s };
                    self.ui.text(&doing(job), &self.ui.fonts.small, at, t.colors.text_secondary, Align::Right);
                    self.progress(job, RectF { top: r.top + 36.0 * s, bottom: r.top + 41.0 * s, ..at });
                }
                None => {
                    self.ui.button(id(("update", &one.id)), label, button, true);
                }
            }
        }
        if updates {
            self.actions.push(Action::Update(one.id.clone()));
        } else if touch.clicked {
            self.actions.push(Action::Go(Page::Product(one.id.clone())));
        }
    }
}

/// Width the screenshots are asked for, in pixels: enough to see them large too.
fn large(s: f32) -> u32 {
    if s > 1.2 { 1440 } else { 1080 }
}

fn doing(job: &Job) -> String {
    let what = if job.updates { tr("Updating", "Actualizando") } else { tr("Installing", "Instalando") };
    match job.at {
        Some(at) => format!("{what}… {:.0} %", at * 100.0),
        None => format!("{what}…"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_page_asks_for_what_it_shows() {
        let choices = Choices { ranks: [2, 1], categories: [0, 1], ..Default::default() };
        assert_eq!(asks(&Page::Apps, &choices), [(browse("browse-apps", "top-paid", None), true)]);
        let games = asks(&Page::Games, &choices);
        assert_eq!(games[0].0, ["browse-games", "top-paid", "--category", "Action & adventure"]);
        assert_eq!(asks(&Page::Home, &choices).len(), 3);
        assert_eq!(asks(&Page::Search("photo".into()), &choices), [(vec!["search".into(), "photo".into()], false)]);
        assert!(asks(&Page::Product("Family_1234567890123".into()), &choices).is_empty());
    }
}
