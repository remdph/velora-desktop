//! The part of the updates page that is about Velora itself.

use super::{Answer, Change, Control, Done, Group, Row, buttons, primary, text};
use serde_json::json;
use std::sync::Mutex;
use velora_core::config::{self, Config};
use velora_core::i18n::tr;
use velora_core::ipc;
use velora_core::process;
use velora_core::releases::{self, REPOSITORY, Release, VERSION, is_newer};

#[derive(Clone, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Looking,
    Downloading(f32),
}

#[derive(Default)]
struct State {
    phase: Phase,
    /// `None` before the first time.
    found: Option<Option<Release>>,
    trouble: String,
}

static STATE: Mutex<State> = Mutex::new(State { phase: Phase::Idle, found: None, trouble: String::new() });

const MODES: [&str; 3] = ["auto", "notify", "off"];

pub fn is_busy() -> bool {
    STATE.lock().unwrap().phase != Phase::Idle
}

fn begin(phase: Phase) -> bool {
    let mut state = STATE.lock().unwrap();
    if state.phase != Phase::Idle {
        return false;
    }
    state.phase = phase;
    state.trouble.clear();
    true
}

fn look() {
    if !begin(Phase::Looking) {
        return;
    }
    std::thread::spawn(|| {
        let answer = releases::newer();
        let mut state = STATE.lock().unwrap();
        state.phase = Phase::Idle;
        match answer {
            Ok(found) => {
                if found.is_some() {
                    // For its sign in the bar.
                    ipc::send(ipc::DESKTOP_CLASS, ipc::Command::NewVersion);
                }
                state.found = Some(found);
            }
            Err(trouble) => state.trouble = trouble,
        }
    });
}

fn update(release: Release) {
    if !begin(Phase::Downloading(0.0)) {
        return;
    }
    std::thread::spawn(move || {
        let done = releases::download(&release, |at| STATE.lock().unwrap().phase = Phase::Downloading(at))
            .and_then(|file| releases::install(&file, &release.version));
        let mut state = STATE.lock().unwrap();
        state.phase = Phase::Idle;
        // When it goes well, the installer closes this program.
        if let Err(trouble) = done {
            state.trouble = trouble;
        }
    });
}

/// The notes of a version, in one line.
fn summary(notes: &str) -> String {
    let plain: Vec<&str> = notes.lines().map(|l| l.trim_start_matches(['#', '-', '*', ' ']).trim()).filter(|l| !l.is_empty()).collect();
    let line = plain.join(" · ").replace("**", "");
    if line.chars().count() > 140 { line.chars().take(139).chain(['…']).collect() } else { line }
}

pub fn groups() -> Option<Group> {
    let installed = releases::installed();
    {
        // It has been installed meanwhile, by this window or on its own.
        let mut state = STATE.lock().unwrap();
        if state.found.as_ref().and_then(Option::as_ref).is_some_and(|r| !is_newer(&r.version, &installed)) {
            state.found = Some(None);
        }
    }
    if REPOSITORY.is_empty() {
        let row = Row::new("velora", format!("Velora {VERSION}"), Control::None).glyph('\u{E8A7}');
        let why = tr("This version does not know yet where new ones are published.", "Esta versión todavía no sabe dónde se publican las nuevas.");
        return Some(Group::new("Velora", vec![row.detail(why)]));
    }
    if STATE.lock().unwrap().found.is_none() && STATE.lock().unwrap().trouble.is_empty() {
        look();
    }
    let state = STATE.lock().unwrap();
    let row = match (&state.phase, state.found.clone().flatten()) {
        (Phase::Looking, _) => Row::new("velora", tr("Looking for a new version…", "Buscando una versión nueva…"), Control::Progress(None)),
        (Phase::Downloading(at), _) => Row::new("velora", tr("Downloading the new version", "Descargando la versión nueva"), Control::Progress(Some(*at)))
            .detail(tr("Velora closes and opens again on its own at the end.", "Al final, Velora se cierra y se abre solo.")),
        (Phase::Idle, Some(new)) => {
            let title = format!("{} {}", tr("Velora", "Velora"), new.version);
            let size = new.installer.as_ref().map(|i| text::size(i.bytes as f64));
            let facts: Vec<String> = size.into_iter().chain([summary(&new.notes)]).filter(|t| !t.is_empty()).collect();
            Row::new("velora-new", title, primary(tr("Update", "Actualizar"))).detail(facts.join(" · "))
        }
        (Phase::Idle, None) => Row::new("velora", format!("Velora {installed}"), buttons([tr("Check now", "Buscar ahora")]))
            .detail(if state.found.is_some() { tr("It is the last version.", "Es la última versión.") } else { "" }),
    };
    let mut rows = vec![row.glyph('\u{E8A7}')];
    if !state.trouble.is_empty() {
        rows.push(Row::new("velora-trouble", tr("The last time it failed", "La última vez falló"), Control::None).detail(&state.trouble).glyph('\u{E7BA}'));
    }
    if state.found.clone().flatten().is_some() {
        rows.push(Row::new("velora-notes", tr("What is new", "Qué hay de nuevo"), buttons([tr("Read on GitHub", "Leer en GitHub")])));
    }
    let mode = Config::load().updates.velora;
    let options = [tr("Install it on its own", "Instalarla sola"), tr("Only tell me", "Solo avisarme"), tr("Do not look", "No buscar")].map(str::to_owned).to_vec();
    rows.push(Row::new("velora-mode", tr("When there is a new version", "Cuando haya una versión nueva"), Control::Choice { options, at: MODES.iter().position(|m| *m == mode) })
        .detail(tr("On its own means when you are not using the computer.", "Sola quiere decir cuando no estés usando el equipo.")));
    Some(Group::new("Velora", rows))
}

pub fn change(key: &str, change: Change) -> Answer {
    match (key, change) {
        ("velora", Change::Press(_)) => look(),
        ("velora-new", Change::Press(_)) => {
            let found = STATE.lock().unwrap().found.clone().flatten();
            if let Some(release) = found {
                update(release);
            }
        }
        ("velora-notes", Change::Press(_)) => {
            let page = STATE.lock().unwrap().found.clone().flatten().map(|r| r.page).filter(|p| p.starts_with("https://github.com/"));
            if let Some(page) = page {
                process::open(None, &page, "");
            }
        }
        ("velora-mode", Change::Choose(i)) => {
            if let Some(mode) = MODES.get(i) {
                config::set("updates.velora", json!(mode));
            }
        }
        _ => {}
    }
    Ok(Done::Well)
}

#[cfg(test)]
mod tests {
    use super::summary;

    #[test]
    fn notes_fit_in_a_line() {
        assert_eq!(summary("## News\n\n- **One** thing\n* Another\n"), "News · One thing · Another");
        assert_eq!(summary(&"a".repeat(300)).chars().count(), 140);
    }
}
