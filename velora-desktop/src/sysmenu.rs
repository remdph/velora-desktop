//! The menu behind the logo, with the options of the Apple menu.

use crate::app::{self, Scene};
use velora_core::backdrop::Monitor;
use velora_core::dialog::{self, Question};
use velora_core::flyout::Flyout;
use velora_core::i18n::{spanish, tr};
use velora_core::shell::{self, Pidl};
use velora_core::tasks::app_windows;
use velora_core::win::{Handle, file_description, process_path, window_pid, window_text};
use velora_core::{log, process};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::Shell::FOLDERID_Profile;

const ABOUT: u32 = 1;
const SETTINGS: u32 = 2;
const STORE: u32 = 3;
const CLEAR_RECENT: u32 = 4;
const TASKS: u32 = 5;
const SLEEP: u32 = 6;
const RESTART: u32 = 7;
const SHUT_DOWN: u32 = 8;
const LOCK: u32 = 9;
const LOG_OUT: u32 = 10;
const RECENT: u32 = 100;
const QUIT: u32 = 200;

/// Programs with windows, each with the processes behind them.
struct Running {
    name: String,
    path: String,
    pids: Vec<u32>,
}

fn running() -> Vec<Running> {
    let mut out: Vec<Running> = Vec::new();
    for hwnd in app_windows() {
        let pid = window_pid(hwnd);
        let Some(path) = process_path(pid) else { continue };
        let text = path.to_string_lossy().into_owned();
        match out.iter_mut().find(|r| r.path.eq_ignore_ascii_case(&text)) {
            Some(known) if !known.pids.contains(&pid) => known.pids.push(pid),
            Some(_) => {}
            None => {
                let name = file_description(&path).unwrap_or_else(|| window_text(hwnd));
                out.push(Running { name, path: text, pids: vec![pid] });
            }
        }
    }
    out.sort_by_key(|r| r.name.to_lowercase());
    out
}

/// The name on the account, or the user name.
fn user() -> String {
    let name = Pidl::known(&FOLDERID_Profile).map(|p| p.display_name()).unwrap_or_default();
    if name.is_empty() { std::env::var("USERNAME").unwrap_or_default() } else { name }
}

pub fn show(scene: &Scene, monitor: &Monitor, at: POINT) {
    let recent = &app::app().recent;
    let (apps, documents, running) = (recent.apps(), recent.documents(), running());

    let mut items = Flyout::new();
    if !apps.is_empty() {
        items.heading(tr("Applications", "Aplicaciones"));
        for (i, app) in apps.iter().enumerate() {
            items.file(RECENT + i as u32, &app.target, &app.name);
        }
    }
    if !documents.is_empty() {
        items.separator().heading(tr("Documents", "Documentos"));
        for (i, document) in documents.iter().enumerate() {
            items.file(RECENT + (apps.len() + i) as u32, &document.target, &document.name);
        }
    }
    if !apps.is_empty() || !documents.is_empty() {
        items.separator().item(CLEAR_RECENT, '\u{E894}', tr("Clear Menu", "Vaciar menú"));
    }

    let mut quit = Flyout::new();
    for (i, program) in running.iter().enumerate() {
        quit.file(QUIT + i as u32, &program.path, &program.name);
    }
    quit.separator().item(TASKS, '\u{E9D9}', tr("Task Manager", "Administrador de tareas")).hint("Ctrl+Shift+Esc");

    let log_out_label = if spanish() { format!("Cerrar sesión de {}…", user()) } else { format!("Log Out {}…", user()) };
    let mut menu = Flyout::new();
    menu.item(ABOUT, '\u{E946}', tr("About This PC", "Acerca de este PC"))
        .separator()
        .item(SETTINGS, '\u{E713}', tr("System Settings…", "Configuración del sistema…"))
        .item(STORE, '\u{E719}', "Microsoft Store…")
        .separator()
        .submenu('\u{E81C}', tr("Recent Items", "Elementos recientes"), items)
        .separator()
        .submenu('\u{E711}', tr("Force Quit", "Forzar cierre"), quit)
        .separator()
        .item(SLEEP, '\u{E708}', tr("Sleep", "Suspender"))
        .item(RESTART, '\u{E777}', tr("Restart…", "Reiniciar…"))
        .item(SHUT_DOWN, '\u{E7E8}', tr("Shut Down…", "Apagar…"))
        .separator()
        .item(LOCK, '\u{E72E}', tr("Lock Screen", "Bloquear pantalla"))
        .hint("Win+L")
        .item(LOG_OUT, '\u{F3B1}', &log_out_label);

    let Some(chosen) = menu.show(at, &scene.gfx, &scene.theme, monitor) else { return };
    let confirm = |glyph, title: &str, text: &str, accept: &str, danger| {
        let question = Question { glyph, title, text, accept, danger };
        dialog::ask(&question, &scene.gfx, &scene.theme, monitor)
    };
    let unsaved = unsaved();
    match chosen {
        ABOUT => {
            process::open_velora_settings("about");
        }
        SETTINGS => {
            process::open_velora_settings("");
        }
        STORE => {
            process::open_store();
        }
        CLEAR_RECENT => recent.clear(),
        TASKS => {
            process::open_monitor();
        }
        SLEEP => {
            unsafe { SetSuspendState(0, 0, 0) };
        }
        RESTART => {
            let title = tr("Restart this PC?", "¿Reiniciar este PC?");
            if confirm('\u{E777}', title, unsaved, tr("Restart", "Reiniciar"), false) {
                end_session(EWX_REBOOT | EWX_RESTARTAPPS);
            }
        }
        SHUT_DOWN => {
            let title = tr("Shut down this PC?", "¿Apagar este PC?");
            if confirm('\u{E7E8}', title, unsaved, tr("Shut Down", "Apagar"), false) {
                end_session(EWX_POWEROFF | EWX_HYBRID_SHUTDOWN);
            }
        }
        LOCK => {
            let _ = unsafe { LockWorkStation() };
        }
        LOG_OUT => {
            log_out(scene, monitor);
        }
        id if id >= QUIT => {
            let Some(program) = running.get((id - QUIT) as usize) else { return };
            let title = format!("{} {}?", tr("Force quit", "¿Forzar el cierre de"), program.name);
            let text = tr("You will lose any unsaved changes.", "Perderás los cambios que no hayas guardado.");
            if confirm('\u{E7BA}', &title, text, tr("Force Quit", "Forzar cierre"), true) {
                program.pids.iter().for_each(|pid| kill(*pid, &program.path));
            }
        }
        id if id >= RECENT => {
            let index = (id - RECENT) as usize;
            if let Some(entry) = apps.iter().chain(&documents).nth(index) {
                open(&entry.target);
            }
        }
        _ => {}
    }
}

fn unsaved() -> &'static str {
    tr(
        "Programs with unsaved work will ask you before closing.",
        "Los programas con trabajo sin guardar te preguntarán antes de cerrarse.",
    )
}

/// Asks before logging out.
pub fn log_out(scene: &Scene, monitor: &Monitor) {
    let question = Question {
        glyph: '\u{F3B1}',
        title: tr("Log out now?", "¿Cerrar la sesión ahora?"),
        text: unsaved(),
        accept: tr("Log Out", "Cerrar sesión"),
        danger: false,
    };
    if dialog::ask(&question, &scene.gfx, &scene.theme, monitor) {
        end_session(EWX_LOGOFF);
    }
}

/// Opens a recent item, with folders going to Velora Files.
fn open(target: &str) {
    match Pidl::parse(target).ok().as_ref().and_then(shell::as_folder) {
        Some(folder) => process::open_folder(&folder.parsing_name()),
        None => process::open(None::<HWND>, target, ""),
    };
}

/// Ends a process, making sure it is still the one the user chose.
fn kill(pid: u32, path: &str) {
    if !process_path(pid).is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(path)) {
        return;
    }
    let result = unsafe {
        OpenProcess(PROCESS_TERMINATE, false, pid).map(Handle).and_then(|process| TerminateProcess(process.0, 1))
    };
    if let Err(e) = result {
        log!("force quit {path}: {e}");
    }
}

fn end_session(flags: EXIT_WINDOWS_FLAGS) {
    if let Err(e) = velora_core::session::end(flags) {
        log!("end session: {e}");
    }
}
