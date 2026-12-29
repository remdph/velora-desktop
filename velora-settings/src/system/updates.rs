//! The updates of Windows, through the same service its own settings use. Anyone can look for them; only an
//! administrator can install them, so that part runs in [`super::helper`].

#![allow(non_upper_case_globals)]

use super::helper::{self, UPDATE_SETTINGS};
use super::{Answer, Button, Change, Control, Done, Group, Panel, Row, Shown, buttons, careful, part, primary, releases, text};
use std::sync::Mutex;
use velora_core::i18n::tr;
use velora_core::log;
use velora_core::reg::{self, HKLM};
use windows::Win32::Foundation::{DECIMAL, VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::UpdateAgent::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, HRESULT, Interface, Result, implement};

pub const PANEL: Panel = Panel {
    name: "updates",
    title: ("Updates", "Actualizaciones"),
    glyph: '\u{E895}',
    words: "windows update velora driver history restart pause controladores historial reiniciar pausar versión version",
    read,
    change,
};

/// The service with the updates of Office and other products of Microsoft.
const OTHER_PRODUCTS: &str = "7971f918-a847-4430-9279-4a52d1efe18d";
const NAME: &str = "Velora";

#[derive(Clone, Debug, PartialEq)]
struct Found {
    id: String,
    title: String,
    driver: bool,
    /// Windows leaves it for the user to choose.
    optional: bool,
    downloaded: bool,
    bytes: f64,
    article: String,
    /// It may need a restart.
    restarts: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Searching,
    Installing { at: Option<f32>, what: String },
}

#[derive(Default)]
struct State {
    phase: Phase,
    /// `None` before the first time.
    found: Option<Vec<Found>>,
    /// Whether that came from Microsoft, and not from what Windows remembered.
    fresh: bool,
    trouble: String,
    /// What was installed from this window. Windows goes on listing it until it looks again, or until it restarts.
    done: Vec<String>,
}

static STATE: Mutex<State> = Mutex::new(State { phase: Phase::Idle, found: None, fresh: false, trouble: String::new(), done: Vec::new() });

impl State {
    fn take(&mut self, found: Vec<Found>) {
        self.found = Some(found.into_iter().filter(|f| !self.done.iter().any(|d| d.eq_ignore_ascii_case(&f.id))).collect());
    }
}

/// Names of updates are GUIDs. What goes into a search has to be one.
pub fn is_id(text: &str) -> bool {
    text.len() == 36 && text.chars().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

fn yes(value: Result<VARIANT_BOOL>) -> bool {
    value.is_ok_and(|v| v != VARIANT_FALSE)
}

fn bytes(value: DECIMAL) -> f64 {
    let (low, scale) = unsafe { (value.Anonymous2.Lo64, value.Anonymous1.Anonymous.scale) };
    low as f64 / 10f64.powi(scale as i32)
}

fn session() -> Result<IUpdateSession> {
    unsafe {
        let session: IUpdateSession = CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER)?;
        session.SetClientApplicationID(&BSTR::from(NAME))?;
        Ok(session)
    }
}

fn search(session: &IUpdateSession, criteria: &str, online: bool) -> Result<IUpdateCollection> {
    unsafe {
        let searcher = session.CreateUpdateSearcher()?;
        searcher.SetOnline(if online { VARIANT_TRUE } else { VARIANT_FALSE })?;
        searcher.Search(&BSTR::from(criteria))?.Updates()
    }
}

fn each(updates: &IUpdateCollection) -> Result<Vec<IUpdate>> {
    unsafe { (0..updates.Count()?).map(|i| updates.get_Item(i)).collect() }
}

fn describe(update: &IUpdate) -> Result<Found> {
    unsafe {
        let articles = update.KBArticleIDs()?;
        let article = if articles.Count()? > 0 { format!("KB{}", text::plain(articles.get_Item(0)?)) } else { String::new() };
        let browse_only = update.cast::<IUpdate3>().is_ok_and(|u| yes(u.BrowseOnly()));
        let driver = update.Type()? == utDriver;
        Ok(Found {
            id: text::plain(update.Identity()?.UpdateID()?),
            title: text::plain(update.Title()?),
            driver,
            optional: browse_only || (driver && !yes(update.AutoSelectOnWebSites())),
            downloaded: yes(update.IsDownloaded()),
            bytes: update.MaxDownloadSize().map_or(0.0, bytes),
            article,
            restarts: update.InstallationBehavior().and_then(|b| b.RebootBehavior()).is_ok_and(|b| b == irbAlwaysRequiresReboot),
        })
    }
}

/// What the numbers of Windows mean, for the most usual ones.
fn explain(code: HRESULT) -> String {
    let known = match code.0 as u32 {
        0x8024_402C | 0x8024_4007 | 0x8024_4017..=0x8024_4023 | 0x8024_402F | 0x8007_2EE2 | 0x8007_2EE7 | 0x8007_2EFD | 0x8007_2EFE => {
            tr("The update service could not be reached. Check the connection.", "No se pudo llegar al servicio de actualizaciones. Revisa la conexión.")
        }
        0x8024_001E | 0x8024_000B => tr("Windows stopped it before it finished.", "Windows lo detuvo antes de terminar."),
        0x8024_0016 => tr("Something else is being installed. Try again in a while.", "Se está instalando otra cosa. Inténtalo en un rato."),
        0x8024_0044 | 0x8007_0005 => tr("Windows did not give permission.", "Windows no dio permiso."),
        0x8007_0070 => tr("There is not enough room on the disk.", "No hay espacio suficiente en el disco."),
        0x8007_0422 => tr("The update service is turned off.", "El servicio de actualizaciones está desactivado."),
        _ => "",
    };
    if known.is_empty() { format!("{} 0x{:08X}. {}", tr("Error", "Error"), code.0, code.message()) } else { format!("{known} (0x{:08X})", code.0) }
}

fn look(online: bool) -> Result<Vec<Found>> {
    let all = each(&search(&session()?, "IsInstalled=0 and IsHidden=0", online)?)?;
    // One that only waits for the restart is installed for whoever reads the list.
    let waits = |update: &IUpdate| update.cast::<IUpdate2>().is_ok_and(|u| yes(unsafe { u.RebootRequired() }));
    all.iter().filter(|u| !waits(u)).map(describe).collect()
}

/// Looks on another thread: first at what Windows remembers, which is quick, and then at what there is.
fn start_search() {
    {
        let mut state = STATE.lock().unwrap();
        if state.phase != Phase::Idle {
            return;
        }
        state.phase = Phase::Searching;
        state.trouble.clear();
    }
    std::thread::spawn(|| {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let known = STATE.lock().unwrap().found.is_some();
        if !known && let Ok(found) = look(false) {
            STATE.lock().unwrap().take(found);
        }
        let now = look(true);
        let mut state = STATE.lock().unwrap();
        state.phase = Phase::Idle;
        match now {
            Ok(found) => {
                state.take(found);
                state.fresh = true;
            }
            Err(e) => {
                log!("updates: {e}");
                state.trouble = explain(e.code());
            }
        }
    });
}

fn start_install(ids: Vec<String>) {
    {
        let mut state = STATE.lock().unwrap();
        if state.phase != Phase::Idle || ids.is_empty() {
            return;
        }
        state.phase = Phase::Installing { at: None, what: tr("Waiting for permission…", "Esperando el permiso…").into() };
        state.trouble.clear();
    }
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let words: Vec<&str> = ["install-updates"].into_iter().chain(ids.iter().map(String::as_str)).collect();
        let result = helper::run(&words, |at, what| {
            STATE.lock().unwrap().phase = Phase::Installing { at, what: what.to_owned() };
        });
        // What Windows remembers still has what was just installed. If something failed, it says which with the rest.
        let now = look(result.is_err()).ok();
        let mut state = STATE.lock().unwrap();
        state.phase = Phase::Idle;
        match result {
            Ok(()) => state.done.extend(ids),
            Err(trouble) => state.trouble = trouble,
        }
        if let Some(found) = now.or_else(|| state.found.take()) {
            state.take(found);
        }
    });
}

// With permission.

#[implement(IDownloadProgressChangedCallback, IDownloadCompletedCallback)]
struct Quiet;

impl IDownloadProgressChangedCallback_Impl for Quiet_Impl {
    fn Invoke(&self, _: windows::core::Ref<IDownloadJob>, _: windows::core::Ref<IDownloadProgressChangedCallbackArgs>) -> Result<()> {
        Ok(())
    }
}

impl IDownloadCompletedCallback_Impl for Quiet_Impl {
    fn Invoke(&self, _: windows::core::Ref<IDownloadJob>, _: windows::core::Ref<IDownloadCompletedCallbackArgs>) -> Result<()> {
        Ok(())
    }
}

#[implement(IInstallationProgressChangedCallback, IInstallationCompletedCallback)]
struct Silent;

impl IInstallationProgressChangedCallback_Impl for Silent_Impl {
    fn Invoke(&self, _: windows::core::Ref<IInstallationJob>, _: windows::core::Ref<IInstallationProgressChangedCallbackArgs>) -> Result<()> {
        Ok(())
    }
}

impl IInstallationCompletedCallback_Impl for Silent_Impl {
    fn Invoke(&self, _: windows::core::Ref<IInstallationJob>, _: windows::core::Ref<IInstallationCompletedCallbackArgs>) -> Result<()> {
        Ok(())
    }
}

/// Downloads and installs. Half of the way is each thing.
pub fn install(ids: &[&str], tell: &mut dyn FnMut(Option<f32>, &str)) -> std::result::Result<(), String> {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    match try_install(ids, tell) {
        Ok(failed) if failed.is_empty() => Ok(()),
        Ok(failed) => Err(failed.join(" ")),
        Err(e) => Err(explain(e.code())),
    }
}

/// Returns what could not be installed, and why.
fn try_install(ids: &[&str], tell: &mut dyn FnMut(Option<f32>, &str)) -> Result<Vec<String>> {
    unsafe {
        tell(None, tr("Preparing…", "Preparando…"));
        let session = session()?;
        let wanted: IUpdateCollection = CoCreateInstance(&UpdateCollection, None, CLSCTX_INPROC_SERVER)?;
        for update in each(&search(&session, "IsInstalled=0 and IsHidden=0", false)?)? {
            let id = text::plain(update.Identity()?.UpdateID()?);
            if ids.iter().any(|i| id.eq_ignore_ascii_case(i)) {
                if !yes(update.EulaAccepted()) {
                    update.AcceptEula()?;
                }
                wanted.Add(&update)?;
            }
        }
        if wanted.Count()? == 0 {
            return Ok(vec![tr("They are not there any more. Look for updates again.", "Ya no están. Busca actualizaciones de nuevo.").into()]);
        }
        let title = |i: i32| wanted.get_Item(i).and_then(|u| u.Title()).map(text::plain).unwrap_or_default();

        let downloader = session.CreateUpdateDownloader()?;
        downloader.SetUpdates(&wanted)?;
        let (progress, completed): (IDownloadProgressChangedCallback, IDownloadCompletedCallback) = (Quiet.into(), Quiet.into());
        let job = downloader.BeginDownload(&progress, &completed, &VARIANT::default())?;
        while !yes(job.IsCompleted()) {
            if let Ok(now) = job.GetProgress() {
                let at = now.PercentComplete().unwrap_or(0) as f32 / 200.0;
                tell(Some(at), &format!("{} {}", tr("Downloading", "Descargando"), title(now.CurrentUpdateIndex().unwrap_or(0))));
            }
            helper::rest();
        }
        let downloaded = downloader.EndDownload(&job)?;
        let ready: IUpdateCollection = CoCreateInstance(&UpdateCollection, None, CLSCTX_INPROC_SERVER)?;
        let mut failed = Vec::new();
        for i in 0..wanted.Count()? {
            let update = wanted.get_Item(i)?;
            if yes(update.IsDownloaded()) {
                ready.Add(&update)?;
            } else {
                let why = downloaded.GetUpdateResult(i).and_then(|r| r.HResult()).map_or(String::new(), |c| explain(HRESULT(c)));
                failed.push(format!("{}: {why}", title(i)));
            }
        }
        if ready.Count()? == 0 {
            return Ok(failed);
        }

        let installer = session.CreateUpdateInstaller()?;
        installer.SetUpdates(&ready)?;
        let title = |i: i32| ready.get_Item(i).and_then(|u| u.Title()).map(text::plain).unwrap_or_default();
        let (progress, completed): (IInstallationProgressChangedCallback, IInstallationCompletedCallback) = (Silent.into(), Silent.into());
        let job = installer.BeginInstall(&progress, &completed, &VARIANT::default())?;
        while !yes(job.IsCompleted()) {
            if let Ok(now) = job.GetProgress() {
                let at = 0.5 + now.PercentComplete().unwrap_or(0) as f32 / 200.0;
                tell(Some(at), &format!("{} {}", tr("Installing", "Instalando"), title(now.CurrentUpdateIndex().unwrap_or(0))));
            }
            helper::rest();
        }
        let installed = installer.EndInstall(&job)?;
        for i in 0..ready.Count()? {
            let result = installed.GetUpdateResult(i)?;
            if !matches!(result.ResultCode()?, orcSucceeded | orcSucceededWithErrors) {
                failed.push(format!("{}: {}", title(i), explain(HRESULT(result.HResult()?))));
            }
        }
        Ok(failed)
    }
}

/// Windows does not look for updates for some days, or does again with none.
pub fn pause(days: u32) -> std::result::Result<(), String> {
    const NAMES: [&str; 3] = ["PauseFeatureUpdates", "PauseQualityUpdates", "PauseUpdates"];
    if days == 0 {
        for name in NAMES {
            reg::delete_value(HKLM, UPDATE_SETTINGS, &format!("{name}StartTime"))?;
            reg::delete_value(HKLM, UPDATE_SETTINGS, &format!("{name}EndTime"))?;
        }
        return reg::delete_value(HKLM, UPDATE_SETTINGS, "PauseUpdatesExpiryTime");
    }
    let (start, end) = (text::universal(0), text::universal(days as i64));
    for name in NAMES {
        reg::set_string(HKLM, UPDATE_SETTINGS, &format!("{name}StartTime"), &start)?;
        reg::set_string(HKLM, UPDATE_SETTINGS, &format!("{name}EndTime"), &end)?;
    }
    reg::set_string(HKLM, UPDATE_SETTINGS, "PauseUpdatesExpiryTime", &end)
}

/// Whether Windows Update also looks for those of Office and the rest.
pub fn other_products(on: bool) -> std::result::Result<(), String> {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let run = || unsafe {
        let services = session()?.cast::<IUpdateSession3>()?.CreateUpdateServiceManager()?;
        if on {
            // Kept, used by the automatic updates, and allowed to wait for a connection.
            services.AddService2(&BSTR::from(OTHER_PRODUCTS), 7, &BSTR::new()).map(drop)
        } else {
            services.RemoveService(&BSTR::from(OTHER_PRODUCTS))
        }
    };
    run().map_err(|e: windows::core::Error| explain(e.code()))
}

fn has_other_products() -> bool {
    let run = || unsafe {
        let services = session()?.cast::<IUpdateSession3>()?.CreateUpdateServiceManager()?.Services()?;
        for i in 0..services.Count()? {
            let service = services.get_Item(i)?;
            if text::plain(service.ServiceID()?).eq_ignore_ascii_case(OTHER_PRODUCTS) && yes(service.IsRegisteredWithAU()) {
                return Ok(true);
            }
        }
        Ok::<bool, windows::core::Error>(false)
    };
    run().unwrap_or(false)
}

// The page.

fn needs_restart() -> bool {
    let run = || unsafe { CoCreateInstance::<_, ISystemInformation>(&SystemInformation, None, CLSCTX_INPROC_SERVER)?.RebootRequired() };
    yes(run())
}

fn last_search() -> Option<String> {
    unsafe {
        let automatic: IAutomaticUpdates2 = CoCreateInstance(&AutomaticUpdates, None, CLSCTX_INPROC_SERVER).ok()?;
        let at = automatic.Results().ok()?.LastSearchSuccessDate().ok()?;
        let at = at.Anonymous.Anonymous.Anonymous.date;
        text::from_automation(at).map(|t| text::moment(&t))
    }
}

fn history() -> Vec<Row> {
    let run = || -> Result<Vec<Row>> {
        unsafe {
            let searcher = session()?.CreateUpdateSearcher()?;
            let total = searcher.GetTotalHistoryCount()?;
            let list = searcher.QueryHistory(0, total.min(150))?;
            let mut rows: Vec<Row> = Vec::new();
            for i in 0..list.Count()? {
                let entry = list.get_Item(i)?;
                let title = text::plain(entry.Title()?);
                // Those of the antivirus come several times a day.
                if title.is_empty() || (title.contains("KB2267602") && rows.iter().any(|r| r.title.contains("KB2267602"))) {
                    continue;
                }
                let how = match entry.ResultCode()? {
                    orcSucceeded | orcSucceededWithErrors => tr("Installed", "Instalada").to_owned(),
                    orcInProgress => tr("When it restarts", "Al reiniciar").to_owned(),
                    orcAborted => tr("Stopped", "Detenida").to_owned(),
                    _ => format!("{} 0x{:08X}", tr("It failed", "Falló"), entry.HResult()?),
                };
                let when = text::from_automation(entry.Date()?).map_or(String::new(), |t| text::moment(&t));
                rows.push(Row::new(format!("history:{i}"), title, Control::Value(how)).detail(when));
                if rows.len() == 15 {
                    break;
                }
            }
            Ok(rows)
        }
    };
    run().inspect_err(|e| log!("history: {e}")).unwrap_or_default()
}

fn row(found: &Found, busy: bool) -> Row {
    let kind = if found.driver { tr("Driver", "Controlador") } else { tr("Windows", "Windows") };
    let mut facts = vec![kind.to_owned()];
    if found.bytes > 0.0 {
        facts.push(text::size(found.bytes));
    }
    // Usually it is in the title too.
    if !found.article.is_empty() && !found.title.contains(&found.article) {
        facts.push(found.article.clone());
    }
    if found.downloaded {
        facts.push(tr("downloaded", "descargada").into());
    }
    if found.restarts {
        facts.push(tr("needs a restart", "necesita reiniciar").into());
    }
    let control = if busy { Control::None } else { buttons([tr("Install", "Instalar")]) };
    Row::new(format!("install:{}", found.id), &found.title, control).detail(facts.join(" · ")).glyph(if found.driver { '\u{E964}' } else { '\u{E896}' })
}

fn read() -> Shown {
    if STATE.lock().unwrap().found.is_none() {
        start_search();
    }
    let (phase, found, fresh, trouble) = {
        let state = STATE.lock().unwrap();
        (state.phase.clone(), state.found.clone().unwrap_or_default(), state.fresh, state.trouble.clone())
    };
    let busy = phase != Phase::Idle;
    let (needed, optional): (Vec<&Found>, Vec<&Found>) = found.iter().partition(|f| !f.optional);
    let checked = last_search().map_or(String::new(), |t| format!("{} {t}", tr("Last checked:", "Última búsqueda:")));
    let (title, detail, control) = match &phase {
        Phase::Searching => (tr("Looking for updates…", "Buscando actualizaciones…").to_owned(), checked, Control::Progress(None)),
        Phase::Installing { at, what } => (tr("Installing updates", "Instalando actualizaciones").to_owned(), what.clone(), Control::Progress(*at)),
        Phase::Idle if needed.is_empty() => {
            let title = if fresh || trouble.is_empty() { tr("Windows is up to date", "Windows está al día") } else { tr("Windows could not check", "Windows no pudo comprobarlo") };
            (title.to_owned(), checked, primary(tr("Check now", "Buscar ahora")))
        }
        Phase::Idle => {
            let title = text::count(needed.len(), tr("update for Windows", "actualización de Windows"), tr("updates for Windows", "actualizaciones de Windows"));
            let both = [(tr("Install all", "Instalar todo"), true), (tr("Check again", "Buscar otra vez"), false)];
            let both = both.map(|(l, primary)| Button { label: l.to_owned(), primary, question: None });
            (title, checked, Control::Buttons(both.to_vec()))
        }
    };
    let mut rows = vec![Row::new("state", title, control).detail(detail).glyph('\u{E895}')];
    if !trouble.is_empty() {
        rows.push(Row::new("trouble", tr("The last time it failed", "La última vez falló"), Control::None).detail(trouble).glyph('\u{E7BA}'));
    }
    if needs_restart() {
        let question = tr("Restart now? Save your work first.", "¿Reiniciar ahora? Guarda antes tu trabajo.").to_owned();
        let row = Row::new("restart", tr("Restart to finish", "Reinicia para terminar"), careful(tr("Restart now", "Reiniciar ahora"), question));
        rows.push(row.detail(tr("What was installed starts working then.", "Lo instalado empezará a funcionar entonces.")).glyph('\u{E777}'));
    }
    let mut groups: Vec<Group> = releases::groups().into_iter().collect();
    groups.push(Group::new("Windows", rows));
    groups.push(Group::new(tr("Ready to install", "Listas para instalar"), needed.iter().map(|f| row(f, busy)).collect()));
    let note = tr("Windows does not need them. Install them if something does not work well.", "Windows no las necesita. Instálalas si algo no va bien.");
    groups.push(Group::new(tr("Optional", "Opcionales"), optional.iter().map(|f| row(f, busy)).collect()).note(note));
    groups.push(options());
    groups.push(Group::new(tr("History", "Historial"), history()));
    let again = busy.then_some(400).or(releases::is_busy().then_some(400));
    Shown { groups, again }
}

const PAUSES: [u32; 4] = [0, 7, 14, 35];

fn options() -> Group {
    let hour = |name: &str, other: u32| reg::dword(HKLM, UPDATE_SETTINGS, name).unwrap_or(other).min(23) as usize;
    let hours = || (0..24).map(|h| format!("{h:02}:00")).collect::<Vec<_>>();
    let until = reg::string(HKLM, UPDATE_SETTINGS, "PauseUpdatesExpiryTime").filter(|t| *t > text::universal(0));
    let mut pauses: Vec<String> = [tr("Not paused", "Sin pausa"), tr("One week", "Una semana"), tr("Two weeks", "Dos semanas"), tr("Five weeks", "Cinco semanas")].map(str::to_owned).to_vec();
    let paused = until.as_ref().map(|t| {
        pauses.push(format!("{} {}", tr("Until", "Hasta el"), t.split('T').next().unwrap_or_default()));
        pauses.len() - 1
    });
    let active = tr("Windows does not restart on its own between these hours", "Windows no se reinicia solo entre estas horas");
    Group::new(tr("How Windows updates itself", "Cómo se actualiza Windows"), vec![
        Row::new("pause", tr("Pause updates", "Pausar las actualizaciones"), Control::Choice { options: pauses, at: Some(paused.unwrap_or(0)) }),
        Row::new("active-from", tr("I start using it at", "Empiezo a usarlo a las"), Control::Choice { options: hours(), at: Some(hour("ActiveHoursStart", 8)) }).detail(active),
        Row::new("active-to", tr("I stop using it at", "Dejo de usarlo a las"), Control::Choice { options: hours(), at: Some(hour("ActiveHoursEnd", 17)) }),
        Row::new("products", tr("Also update Office and other Microsoft products", "Actualizar también Office y otros productos de Microsoft"), Control::Switch(has_other_products())),
    ])
    .note(tr("Windows asks for permission to change these.", "Windows pide permiso para cambiarlos."))
}

fn change(key: &str, change: Change) -> Answer {
    match (key, change) {
        ("state", Change::Press(i)) => {
            let needed: Vec<String> = STATE.lock().unwrap().found.iter().flatten().filter(|f| !f.optional).map(|f| f.id.clone()).collect();
            if i == 0 && !needed.is_empty() { start_install(needed) } else { start_search() }
        }
        ("restart", _) => super::restart()?,
        ("pause", Change::Choose(i)) => {
            if let Some(days) = PAUSES.get(i) {
                helper::quick(&["pause-updates", &days.to_string()])?;
            }
        }
        ("active-from" | "active-to", Change::Choose(hour)) => {
            let now = |name: &str, other: u32| reg::dword(HKLM, UPDATE_SETTINGS, name).unwrap_or(other);
            let (from, to) = (now("ActiveHoursStart", 8), now("ActiveHoursEnd", 17));
            let (from, to) = if key == "active-from" { (hour as u32, to) } else { (from, hour as u32) };
            // More than eighteen hours, Windows does not accept them.
            if from == to || (to + 24 - from) % 24 > 18 {
                return Err(tr("They can be at most 18 hours.", "Pueden ser 18 horas como mucho.").into());
            }
            helper::quick(&["active-hours", &from.to_string(), &to.to_string()])?;
        }
        ("products", Change::Switch(on)) => helper::quick(&["microsoft-products", if on { "on" } else { "off" }])?,
        (_, Change::Press(_)) if part(key, "install").is_some() => start_install(vec![part(key, "install").unwrap_or_default().to_owned()]),
        (_, change) => return releases::change(key, change),
    }
    Ok(Done::Well)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_of_updates_reach_a_search() {
        assert!(is_id("7971f918-a847-4430-9279-4a52d1efe18d"));
        for text in ["", "7971f918-a847-4430-9279-4a52d1efe18", "7971f918-a847-4430-9279-4a52d1efe1' ", "7971f918aa847-4430-9279-4a52d1efe18d"] {
            assert!(!is_id(text), "{text}");
        }
    }

    #[test]
    fn what_was_just_installed_is_not_offered_again() {
        let one = |id: &str| Found {
            id: id.into(),
            title: String::new(),
            driver: false,
            optional: false,
            downloaded: true,
            bytes: 0.0,
            article: String::new(),
            restarts: false,
        };
        let mut state = State { done: vec!["AAAA".into()], ..Default::default() };
        state.take(vec![one("aaaa"), one("bbbb")]);
        assert_eq!(state.found, Some(vec![one("bbbb")]));
    }

    #[test]
    fn numbers_of_windows_are_explained() {
        assert!(explain(HRESULT(0x8007_0422_u32 as i32)).contains("0x80070422"));
        assert!(explain(HRESULT(0x8024_2017_u32 as i32)).contains("0x80242017"));
    }
}
