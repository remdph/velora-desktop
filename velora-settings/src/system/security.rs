//! What protects the computer, and what programs may know about whoever uses it.

use super::{Answer, Button, Change, Control, Done, Group, Panel, Row, Shown, buttons, helper, part};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use velora_core::i18n::tr;
use velora_core::process;
use velora_core::reg::{self, HKCU, HKLM};
use windows::Win32::System::SecurityCenter::*;

pub const PANEL: Panel = Panel {
    name: "security",
    title: ("Privacy and security", "Privacidad y seguridad"),
    glyph: '\u{E72E}',
    words: "antivirus defender firewall camera microphone location permissions scan cámara micrófono ubicación permisos análisis cortafuegos",
    read,
    change,
};

const CONSENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
const SUGGESTIONS: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";

#[derive(Clone, Debug, PartialEq)]
enum Scan {
    Never,
    Going(&'static str),
    Clean,
    Found,
    Failed,
}

static SCAN: Mutex<Scan> = Mutex::new(Scan::Never);

fn health(provider: WSC_SECURITY_PROVIDER) -> WSC_SECURITY_PROVIDER_HEALTH {
    let mut health = WSC_SECURITY_PROVIDER_HEALTH_NOTMONITORED;
    let _ = unsafe { WscGetSecurityProviderHealth(provider.0 as u32, &mut health) };
    health
}

fn state(provider: WSC_SECURITY_PROVIDER) -> &'static str {
    match health(provider) {
        WSC_SECURITY_PROVIDER_HEALTH_GOOD => tr("Working", "Funcionando"),
        WSC_SECURITY_PROVIDER_HEALTH_POOR => tr("Needs attention", "Necesita atención"),
        WSC_SECURITY_PROVIDER_HEALTH_SNOOZE => tr("Paused", "En pausa"),
        _ => tr("Windows does not watch it", "Windows no lo vigila"),
    }
}

/// The antivirus there is, by its name.
fn antivirus() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        let ask = "(Get-CimInstance -Namespace root/SecurityCenter2 -ClassName AntiVirusProduct).displayName -join ', '";
        super::output("powershell.exe", &["-NoProfile", "-Command", ask]).map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()).unwrap_or_else(|| tr("Antivirus", "Antivirus").into())
    })
}

fn defender() -> Option<PathBuf> {
    let file = PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"Windows Defender\MpCmdRun.exe");
    file.exists().then_some(file)
}

fn run_defender(what: &'static str, arguments: &'static [&'static str]) {
    let Some(program) = defender() else { return };
    {
        let mut scan = SCAN.lock().unwrap();
        if matches!(*scan, Scan::Going(_)) {
            return;
        }
        *scan = Scan::Going(what);
    }
    std::thread::spawn(move || {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let done = std::process::Command::new(program).args(arguments).creation_flags(NO_WINDOW).output();
        *SCAN.lock().unwrap() = match done.ok().and_then(|d| d.status.code()) {
            Some(0) => Scan::Clean,
            Some(2) => Scan::Found,
            _ => Scan::Failed,
        };
    });
}

/// What programs ask for, and whether those that do not come from the Store ask apart.
const PERMISSIONS: [(&str, &str, &str, char, bool); 9] = [
    ("location", "Location", "Ubicación", '\u{E81D}', true),
    ("webcam", "Camera", "Cámara", '\u{E722}', true),
    ("microphone", "Microphone", "Micrófono", '\u{E720}', true),
    ("userNotificationListener", "Notifications", "Notificaciones", '\u{EA8F}', false),
    ("contacts", "Contacts", "Contactos", '\u{E779}', false),
    ("appointments", "Calendar", "Calendario", '\u{E787}', false),
    ("documentsLibrary", "Documents", "Documentos", '\u{E8A5}', false),
    ("picturesLibrary", "Pictures", "Imágenes", '\u{E91B}', false),
    ("videosLibrary", "Videos", "Vídeos", '\u{E714}', false),
];

/// Whether it is off for everybody who uses the computer.
fn is_closed(key: &str) -> bool {
    reg::string(HKLM, &format!(r"{CONSENT}\{key}"), "Value").is_some_and(|v| v == "Deny")
}

/// With permission: lets everybody decide about something.
pub fn open_to_all(key: &str) -> Result<(), String> {
    if !PERMISSIONS.iter().any(|p| p.0 == key) {
        return Err("unknown".into());
    }
    reg::set_string(HKLM, &format!(r"{CONSENT}\{key}"), "Value", "Allow")
}

fn allows(key: &str) -> bool {
    reg::string(HKCU, &format!(r"{CONSENT}\{key}"), "Value").is_none_or(|v| v != "Deny")
}

/// Settings of the user with a number in the registry: which one is on.
const HABITS: [(&str, &str, &str, &str, &str); 5] = [
    ("ads", r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled", "Let applications tell me apart for their advertising", "Dejar que las aplicaciones me identifiquen para su publicidad"),
    ("tailored", r"Software\Microsoft\Windows\CurrentVersion\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", "Let Microsoft suggest things from how I use the computer", "Dejar que Microsoft sugiera cosas según cómo uso el equipo"),
    ("suggestions", SUGGESTIONS, "SystemPaneSuggestionsEnabled", "Suggestions and advertising in Windows", "Sugerencias y publicidad en Windows"),
    ("installs", SUGGESTIONS, "SilentInstalledAppsEnabled", "Let Windows install applications it recommends", "Dejar que Windows instale aplicaciones que recomienda"),
    ("clipboard", r"Software\Microsoft\Clipboard", "EnableClipboardHistory", "Remember what I copy", "Recordar lo que copio"),
];

fn read() -> Shown {
    let scan = SCAN.lock().unwrap().clone();
    let is_defender = antivirus().contains("Defender") && defender().is_some();
    let control = match &scan {
        Scan::Going(_) => Control::Progress(None),
        _ if is_defender => Control::Buttons([tr("Update it", "Actualizarlo"), tr("Look now", "Analizar")].map(|l| Button { label: l.into(), primary: false, question: None }).to_vec()),
        _ => Control::Value(state(WSC_SECURITY_PROVIDER_ANTIVIRUS).into()),
    };
    let detail = match &scan {
        Scan::Never => state(WSC_SECURITY_PROVIDER_ANTIVIRUS),
        Scan::Going(what) => what,
        Scan::Clean => tr("It went well. It found nothing.", "Fue bien. No encontró nada."),
        Scan::Found => tr("It found something and dealt with it.", "Encontró algo y se ocupó de ello."),
        Scan::Failed => tr("It could not finish.", "No pudo terminar."),
    };
    let protection = vec![
        Row::new("antivirus", antivirus(), control).detail(detail).glyph('\u{EA18}'),
        Row::new("firewall", tr("Firewall", "Cortafuegos"), buttons([tr("Rules…", "Reglas…")])).detail(state(WSC_SECURITY_PROVIDER_FIREWALL)).glyph('\u{E774}'),
        Row::new("permission", tr("Asking before changing the computer", "Preguntar antes de cambiar el equipo"), buttons([tr("How often…", "Cuándo…")])).detail(state(WSC_SECURITY_PROVIDER_USER_ACCOUNT_CONTROL)).glyph('\u{E7EF}'),
    ];
    let mut rows = Vec::new();
    for (key, en, es, glyph, apart) in PERMISSIONS {
        // Whoever manages the computer may have forbidden it for everybody.
        let closed = is_closed(key);
        let note = if closed { tr("It is off for everybody. Turning it on asks for permission.", "Está apagado para todos. Encenderlo pide permiso.") } else { "" };
        rows.push(Row::new(format!("may:{key}"), tr(en, es), Control::Switch(allows(key) && !closed)).glyph(glyph).detail(note));
        if apart && allows(key) && !closed {
            let label = format!("{} {}", tr(en, es), tr("in other programs", "en los demás programas"));
            rows.push(Row::new(format!(r"may:{key}\NonPackaged"), label, Control::Switch(allows(&format!(r"{key}\NonPackaged")))).detail(tr("Those that are not of the Store.", "Los que no son de la Tienda.")));
        }
    }
    let habits = HABITS.iter().map(|(key, place, name, en, es)| {
        // Unless somebody has turned them off, Windows does all of them but the last.
        let on = reg::dword(HKCU, place, name).map_or(*key != "clipboard", |v| v != 0);
        Row::new(format!("habit:{key}"), tr(en, es), Control::Switch(on))
    });
    let groups = vec![
        Group::new(tr("Protection", "Protección"), protection),
        Group::new(tr("What applications may use", "Qué pueden usar las aplicaciones"), rows),
        Group::new(tr("What Windows does with what I do", "Qué hace Windows con lo que hago"), habits.collect()),
    ];
    Shown { groups, again: matches!(scan, Scan::Going(_)).then_some(700) }
}

fn change(key: &str, change: Change) -> Answer {
    if let (Some(what), Change::Switch(on)) = (part(key, "may"), &change) {
        if *on && is_closed(what) {
            helper::quick(&["allow", what])?;
        }
        reg::set_string(HKCU, &format!(r"{CONSENT}\{what}"), "Value", if *on { "Allow" } else { "Deny" })?;
        return Ok(Done::Well);
    }
    if let (Some(what), Change::Switch(on)) = (part(key, "habit"), &change) {
        if let Some((_, place, name, ..)) = HABITS.iter().find(|h| h.0 == what) {
            reg::set_dword(HKCU, place, name, *on as u32)?;
        }
        return Ok(Done::Well);
    }
    match (key, change) {
        ("antivirus", Change::Press(0)) => run_defender(tr("Updating what it knows…", "Actualizando lo que sabe…"), &["-SignatureUpdate"]),
        ("antivirus", Change::Press(_)) => run_defender(tr("Looking where trouble usually hides…", "Mirando donde suelen esconderse los problemas…"), &["-Scan", "-ScanType", "1"]),
        ("firewall", _) => drop(process::open(None, "wf.msc", "")),
        ("permission", _) => drop(process::open(None, "UserAccountControlSettings.exe", "")),
        _ => {}
    }
    Ok(Done::Well)
}
