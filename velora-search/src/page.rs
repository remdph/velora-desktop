//! What is listed under the search box, and where each thing goes.

use crate::apps::{App, Category, Habits};
use crate::files::{Found, Kind, place};
use crate::rank::{Query, fold, score};
use crate::talk::describe;
use crate::{apps, calc};
use std::collections::HashSet;
use std::sync::OnceLock;
use velora_core::agents::{State, Task, now};
use velora_core::gfx::{RectF, rect};
use velora_core::i18n::{spanish, tr};
use velora_core::settings;

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    App(usize),
    /// Path, and whether to show what is inside instead of an icon.
    File(String, bool),
    Glyph(char),
}

/// What happens when a row is chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    App(usize),
    File(Found),
    /// A result to copy.
    Answer(String),
    Ask(String),
    Web(String),
    Task(Task),
    /// Something of Settings, by its place in [`settings::entries`].
    Setting(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub act: Act,
    pub title: String,
    pub detail: String,
    pub picture: Picture,
    /// The best match, shown larger.
    pub big: bool,
}

pub struct Section {
    pub title: String,
    pub grid: bool,
    pub rows: Vec<Row>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Filter {
    Apps,
    Settings,
    Kind(Kind),
    Category(Category),
}

impl Filter {
    pub fn name(self) -> &'static str {
        match self {
            Self::Apps => tr("Applications", "Aplicaciones"),
            Self::Settings => tr("Settings", "Configuración"),
            Self::Kind(kind) => kind_name(kind),
            Self::Category(category) => category.name(),
        }
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => tr("Folders", "Carpetas"),
        Kind::Document => tr("Documents", "Documentos"),
        Kind::Image => tr("Pictures", "Imágenes"),
        Kind::Video => tr("Videos", "Vídeos"),
        Kind::Audio => tr("Audio", "Audio"),
        Kind::Code => tr("Code", "Código"),
        Kind::Archive => tr("Archives", "Comprimidos"),
        Kind::Program => tr("Programs", "Programas"),
        Kind::Other => tr("Other", "Otros"),
    }
}

/// Filters offered for the files found, in a fixed order.
pub fn filters(apps: bool, kinds: &HashSet<Kind>) -> Vec<Filter> {
    const ORDER: [Kind; 9] = [
        Kind::Folder,
        Kind::Document,
        Kind::Image,
        Kind::Video,
        Kind::Audio,
        Kind::Code,
        Kind::Archive,
        Kind::Program,
        Kind::Other,
    ];
    let kinds = ORDER.into_iter().filter(|k| kinds.contains(k)).map(Filter::Kind);
    let own: &[Filter] = if apps { &[Filter::Apps, Filter::Settings] } else { &[] };
    own.iter().copied().chain(kinds).collect()
}

pub fn app_row(apps: &[App], i: usize) -> Row {
    let app = &apps[i];
    Row { act: Act::App(i), title: app.name.clone(), detail: app.category.name().into(), picture: Picture::App(i), big: false }
}

pub fn file_row(found: &Found) -> Row {
    let thumbnail = matches!(found.kind, Kind::Image | Kind::Video);
    Row {
        title: found.name.clone(),
        detail: place(&found.path),
        picture: Picture::File(found.path.clone(), thumbnail),
        act: Act::File(found.clone()),
        big: false,
    }
}

pub fn setting_row(i: usize) -> Row {
    let entry = &settings::entries()[i];
    Row { act: Act::Setting(i), title: entry.title.into(), detail: entry.place.clone(), picture: Picture::Glyph(entry.glyph), big: false }
}

/// What there is in Settings about something, best first, with its score.
pub fn find_settings(query: &Query, limit: usize) -> Vec<(usize, i32)> {
    static FOLDED: [OnceLock<Vec<(String, String)>>; 2] = [const { OnceLock::new() }; 2];
    let folded = FOLDED[spanish() as usize].get_or_init(|| settings::entries().iter().map(|e| (fold(e.title), fold(&e.words))).collect());
    // Those are in most of the names.
    const EMPTY: [&str; 14] = ["de", "del", "la", "el", "los", "las", "en", "un", "una", "the", "of", "a", "in", "to"];
    let words: Vec<String> = query.words.iter().filter(|w| !EMPTY.contains(&w.as_str())).cloned().collect();
    if words.is_empty() || query.extension.is_some() || words.iter().all(|w| w.chars().count() < 2) {
        return Vec::new();
    }
    let mut found: Vec<(usize, i32)> = folded
        .iter()
        .enumerate()
        .filter_map(|(i, (title, more))| {
            let entry = &settings::entries()[i];
            // In the name of a setting; or part in it and part in where it is, as in "dock size".
            let by_name = score(&words, title);
            let some = words.iter().filter(|w| title.contains(w.as_str())).count() as i32;
            let points = by_name.or_else(|| score(&words, more).map(|_| 12 + some * 18 / words.len() as i32))?;
            // A page before what is in it, and a simple setting before those it is made of.
            let kind = match entry.target.split(':').next() {
                Some("") => 14,
                Some("simple") => 10,
                Some("section") => 3,
                _ => 0,
            };
            Some((i, points + kind))
        })
        .collect();
    found.sort_by_key(|(i, points)| (-points, settings::entries()[*i].title.len(), *i));
    found.truncate(limit);
    found
}

fn ago(seconds: u64) -> String {
    let (count, unit) = match seconds {
        0..60 => return tr("now", "ahora").into(),
        60..3600 => (seconds / 60, "min"),
        3600..86400 => (seconds / 3600, "h"),
        _ => (seconds / 86400, "d"),
    };
    if spanish() { format!("hace {count} {unit}") } else { format!("{count} {unit} ago") }
}

/// What there is to say about a task in one line.
fn progress(task: &Task) -> String {
    match (task.state, &task.step) {
        (State::Working, Some(step)) => describe(step, false),
        (State::Working, None) => tr("Thinking…", "Pensando…").into(),
        (State::Asking, Some(step)) => format!("{} {}", tr("It needs your permission:", "Necesita tu permiso:"), step.detail),
        (State::Asking, None) => tr("It needs your permission", "Necesita tu permiso").into(),
        (State::Failed, _) => tr("It could not finish", "No pudo terminar").into(),
        (State::Stopped, _) => tr("Stopped", "Detenida").into(),
        (State::Done, _) => task.answer.clone(),
    }
}

pub fn task_row(task: &Task, agent: &str) -> Row {
    let when = ago(now().saturating_sub(task.id) / 1000);
    Row {
        title: task.title.clone(),
        detail: if task.state.is_open() { progress(task) } else { format!("{agent} · {when} · {}", progress(task)) },
        picture: Picture::Glyph('\u{F4A5}'),
        act: Act::Task(task.clone()),
        big: true,
    }
}

pub fn ask_row(agent: &str, text: &str) -> Row {
    let title = if spanish() { format!("Preguntar o encargar a {agent}") } else { format!("Ask {agent}, or give it the task") };
    Row { act: Act::Ask(text.into()), title, detail: "Tab".into(), picture: Picture::Glyph('\u{F4A5}'), big: false }
}

/// Where answers come from.
pub struct Sources<'a> {
    pub apps: &'a [App],
    pub habits: &'a Habits,
    pub found: &'a [Found],
    /// Whether to look for more than files.
    pub with_apps: bool,
    /// Names of the agent and of the web search engine on offer.
    pub agent: Option<&'a str>,
    pub web: Option<&'a str>,
}

/// Everything that answers a query.
pub fn results(text: &str, from: &Sources, filter: Option<Filter>) -> Vec<Section> {
    let Sources { apps, habits, found, with_apps, agent, web } = *from;
    let query = Query::new(text);
    let section = |title: &str, rows: Vec<Row>| Section { title: title.into(), grid: false, rows };
    let programs = if with_apps && query.extension.is_none() { apps::search(apps, habits, &query, 60) } else { Vec::new() };
    match filter {
        Some(Filter::Apps) => {
            return vec![section(Filter::Apps.name(), programs.iter().map(|(i, _)| app_row(apps, *i)).collect())];
        }
        Some(Filter::Settings) => {
            return vec![section(Filter::Settings.name(), find_settings(&query, 60).into_iter().map(|(i, _)| setting_row(i)).collect())];
        }
        Some(filter) => return vec![section(filter.name(), found.iter().take(80).map(file_row).collect())],
        None => {}
    }
    let mut sections = Vec::new();
    if let Some(answer) = calc::answer(text) {
        let row = Row {
            title: answer.clone(),
            detail: tr("Enter to copy", "Intro para copiar").into(),
            picture: Picture::Glyph('\u{E8EF}'),
            act: Act::Answer(answer),
            big: true,
        };
        sections.push(section(tr("Result", "Resultado"), vec![row]));
    }
    let about = if with_apps { find_settings(&query, 6) } else { Vec::new() };
    let mut rows: Vec<Row> = programs.iter().take(6).map(|(i, _)| app_row(apps, *i)).collect();
    let mut files: Vec<Row> = found.iter().take(if with_apps { 14 } else { 80 }).map(file_row).collect();
    let mut options: Vec<Row> = about.iter().map(|(i, _)| setting_row(*i)).collect();
    // An application is what people mean most often, and then a setting.
    let points = [programs.first().map(|(_, app)| app + 45), about.first().map(|(_, s)| s + 25), found.first().map(|f| f.score)];
    let first = (0..3).rev().max_by_key(|i| points[*i].unwrap_or(i32::MIN)).unwrap_or(0);
    let from = [&mut rows, &mut options, &mut files].into_iter().nth(first).unwrap();
    if !from.is_empty() {
        let top = Row { big: true, ..from.remove(0) };
        sections.push(section(tr("Best match", "Mejor resultado"), vec![top]));
    }
    sections.push(section(tr("Applications", "Aplicaciones"), rows));
    sections.push(section(Filter::Settings.name(), options));
    sections.push(section(tr("Files and folders", "Archivos y carpetas"), files));
    if with_apps {
        let mut more = Vec::new();
        if let Some(agent) = agent {
            more.push(ask_row(agent, text));
        }
        if let Some(web) = web {
            let title = if spanish() { format!("Buscar «{text}» en la web") } else { format!("Search the web for “{text}”") };
            more.push(Row { act: Act::Web(text.into()), title, detail: web.into(), picture: Picture::Glyph('\u{E774}'), big: false });
        }
        sections.push(section(tr("More", "Más"), more));
    }
    sections.retain(|s| !s.rows.is_empty());
    sections
}

/// The view with every application.
pub fn launcher(text: &str, apps: &[App], habits: &Habits, filter: Option<Filter>, grid: bool, by_category: bool, columns: usize) -> Vec<Section> {
    let query = Query::new(text);
    let rows = |list: Vec<usize>| list.into_iter().map(|i| app_row(apps, i)).collect::<Vec<_>>();
    let section = |title: &str, list: Vec<usize>| Section { title: title.into(), grid, rows: rows(list) };
    let inside = |app: &App| match filter {
        Some(Filter::Category(category)) => app.category == category,
        _ => true,
    };
    let mut sections = Vec::new();
    if !query.is_empty() {
        let found = apps::search(apps, habits, &query, 200).into_iter().map(|(i, _)| i).filter(|i| inside(&apps[*i]));
        sections.push(section("", found.collect()));
    } else if let Some(filter) = filter {
        sections.push(section(filter.name(), (0..apps.len()).filter(|i| inside(&apps[*i])).collect()));
    } else {
        sections.push(section(tr("Suggested", "Sugeridas"), habits.suggested(apps, if grid { columns } else { 5 })));
        if by_category {
            for category in Category::ALL {
                sections.push(section(category.name(), (0..apps.len()).filter(|i| apps[*i].category == category).collect()));
            }
        } else {
            sections.push(section(tr("All", "Todas"), (0..apps.len()).collect()));
        }
    }
    sections.retain(|s| !s.rows.is_empty());
    sections
}

/// The tasks worth seeing before typing anything: those under way, and those that ended while nobody looked.
pub fn open_tasks(tasks: &[Task], name: impl Fn(&str) -> String) -> Vec<Section> {
    let current = |t: &&Task| t.state.is_open() || !t.seen;
    let rows: Vec<Row> = tasks.iter().filter(current).map(|t| task_row(t, &name(&t.agent))).collect();
    if rows.is_empty() { Vec::new() } else { vec![Section { title: tr("Tasks", "Tareas").into(), grid: false, rows }] }
}

pub fn assistant(text: &str, tasks: &[Task], agent: Option<&str>, name: impl Fn(&str) -> String) -> Vec<Section> {
    let mut sections = Vec::new();
    if let (Some(agent), false) = (agent, text.trim().is_empty()) {
        let mut row = ask_row(agent, text.trim());
        row.detail = tr("Shift+Enter: leave it working and go on", "Mayús+Intro: dejarla trabajando y seguir").into();
        row.big = true;
        sections.push(Section { title: String::new(), grid: false, rows: vec![row] });
    }
    sections.extend(open_tasks(tasks, &name));
    let past = tasks.iter().filter(|t| !t.state.is_open() && t.seen).take(15);
    let past: Vec<Row> = past.map(|t| task_row(t, &name(&t.agent))).collect();
    if !past.is_empty() {
        sections.push(Section { title: tr("Earlier", "Anteriores").into(), grid: false, rows: past });
    }
    sections
}

/// Sizes in pixels.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub width: f32,
    pub row: f32,
    pub big: f32,
    pub heading: f32,
    pub cell: (f32, f32),
    pub edge: f32,
}

#[derive(Default)]
pub struct Page {
    pub sections: Vec<Section>,
    /// Place of every row, with its section and its number in it.
    pub placed: Vec<(RectF, usize, usize)>,
    /// Top of the title of each section that has one.
    pub headings: Vec<(f32, usize)>,
    pub height: f32,
}

impl Metrics {
    pub fn columns(&self) -> usize {
        (((self.width - 2.0 * self.edge) / self.cell.0) as usize).max(1)
    }
}

impl Page {
    pub fn new(sections: Vec<Section>, m: &Metrics) -> Self {
        let (mut placed, mut headings, mut y) = (Vec::new(), Vec::new(), 0.0);
        let inner = m.width - 2.0 * m.edge;
        for (s, section) in sections.iter().enumerate() {
            if section.title.is_empty() {
                y += m.edge;
            } else {
                headings.push((y, s));
                y += m.heading;
            }
            if section.grid {
                let columns = m.columns();
                let cell = (inner / columns as f32).floor();
                for i in 0..section.rows.len() {
                    let (column, line) = (i % columns, i / columns);
                    placed.push((rect(m.edge + column as f32 * cell, y + line as f32 * m.cell.1, cell, m.cell.1), s, i));
                }
                y += section.rows.len().div_ceil(columns) as f32 * m.cell.1;
            } else {
                for (i, row) in section.rows.iter().enumerate() {
                    let h = if row.big { m.big } else { m.row };
                    placed.push((rect(m.edge, y, inner, h), s, i));
                    y += h;
                }
            }
        }
        let height = if placed.is_empty() { 0.0 } else { y + m.edge };
        Self { sections, placed, headings, height }
    }

    pub fn row(&self, index: usize) -> Option<&Row> {
        let (_, section, row) = self.placed.get(index)?;
        self.sections[*section].rows.get(*row)
    }

    /// The row above or below, the closest one across.
    pub fn vertical(&self, from: usize, down: bool) -> usize {
        let Some((here, ..)) = self.placed.get(from) else { return 0 };
        let middle = (here.left + here.right) / 2.0;
        let beyond = |r: &RectF| if down { r.top >= here.bottom - 1.0 } else { r.bottom <= here.top + 1.0 };
        let line = self.placed.iter().map(|p| &p.0).filter(|r| beyond(r)).map(|r| r.top);
        let line = if down { line.reduce(f32::min) } else { line.reduce(f32::max) };
        let Some(line) = line else { return from };
        let across = |r: &RectF| ((r.left + r.right) / 2.0 - middle).abs();
        let on_line = self.placed.iter().enumerate().filter(|(_, p)| p.0.top == line);
        on_line.min_by(|a, b| across(&a.1.0).total_cmp(&across(&b.1.0))).map_or(from, |(i, _)| i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sections(counts: &[(usize, bool)]) -> Vec<Section> {
        let row = Row { act: Act::Answer("x".into()), title: "x".into(), detail: String::new(), picture: Picture::Glyph('x'), big: false };
        counts.iter().map(|(n, grid)| Section { title: "t".into(), grid: *grid, rows: vec![row.clone(); *n] }).collect()
    }

    const SIZES: Metrics = Metrics { width: 420.0, row: 40.0, big: 60.0, heading: 30.0, cell: (100.0, 110.0), edge: 10.0 };

    #[test]
    fn a_grid_fills_lines_and_keeps_its_place_going_down() {
        let page = Page::new(sections(&[(3, true), (6, true)]), &SIZES);
        assert_eq!(SIZES.columns(), 4);
        // From the third one of a line of three to the third of the next section, and to its short last line.
        assert_eq!(page.vertical(2, true), 5);
        assert_eq!(page.vertical(5, true), 8);
        assert_eq!(page.vertical(8, true), 8);
        assert_eq!(page.vertical(7, false), 3);
        assert_eq!(page.vertical(0, false), 0);
        assert!(page.placed.iter().all(|(r, ..)| r.right <= 410.0));
    }

    #[test]
    fn settings_are_found_by_what_people_call_them() {
        let first = |text: &str| {
            let found = find_settings(&Query::new(text), 6);
            found.iter().map(|(i, _)| settings::entries()[*i].clone()).map(|e| format!("{}/{}", e.page, e.target)).collect::<Vec<_>>()
        };
        // Whatever the language of who runs this, both are looked at.
        for (text, wanted) in [
            ("tamaño del dock", "dock/simple:dock-size"),
            ("dock size", "dock/simple:dock-size"),
            ("dock", "dock/"),
            ("wifi", "network/"),
            ("resolución", "display/row:Resolution"),
            ("fondo de pantalla", "desktop/option:desktop.wallpaper"),
            ("dark mode", "themes/"),
            ("no molestar", "notifications/option:notifications.mute"),
            ("bluetooth", "devices/"),
            ("alt tab", "desktop/section:Application switcher (Alt+Tab)"),
        ] {
            let found = first(text);
            assert!(found.iter().any(|f| f == wanted), "{text}: {found:?}");
        }
        assert!(first("de la").is_empty() && first("x").is_empty() && first("/pdf dock").is_empty());
    }

    #[test]
    fn rows_follow_each_other() {
        let page = Page::new(sections(&[(2, false), (1, false)]), &SIZES);
        assert_eq!(page.vertical(1, true), 2);
        assert_eq!(page.height, 30.0 + 80.0 + 30.0 + 40.0 + 10.0);
        assert_eq!(Page::new(Vec::new(), &SIZES).height, 0.0);
    }
}
