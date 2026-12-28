//! The programs there are, which ones start on their own, and which one opens each thing.

use super::{Answer, Change, Control, Done, Group, Panel, Row, Shown, buttons, careful, helper, part, text};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use velora_core::i18n::tr;
use velora_core::log;
use velora_core::process;
use velora_core::reg::{self, HKCU, HKEY, HKLM};
use velora_core::shell::Pidl;
use velora_core::win::{file_description, from_wide, window_pid};
use windows::ApplicationModel::PackageSignatureKind;
use windows::Management::Deployment::PackageManager;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{HSTRING, PCWSTR, PWSTR};

pub const PANEL: Panel = Panel {
    name: "apps",
    title: ("Applications", "Aplicaciones"),
    glyph: '\u{E71D}',
    words: "uninstall installed programs startup default browser desinstalar instaladas programas inicio predeterminadas navegador",
    read,
    change,
};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Clone, Debug)]
struct Program {
    /// Where it is in the registry, or its package.
    key: String,
    name: String,
    detail: String,
    /// The command that takes it out. Empty for a package.
    command: String,
}

/// What was read, and what the user is looking for in it. Reading all of it takes a moment.
static KNOWN: Mutex<(Option<Vec<Program>>, String)> = Mutex::new((None, String::new()));

fn registered() -> Vec<Program> {
    let mut found = Vec::new();
    for (letter, root, base) in [('m', HKLM, UNINSTALL), ('w', HKLM, UNINSTALL_32), ('u', HKCU, UNINSTALL)] {
        for name in reg::keys(root, base) {
            let key = format!(r"{base}\{name}");
            let word = |what: &str| reg::string(root, &key, what).unwrap_or_default();
            let title = word("DisplayName");
            // Parts of others, updates, and what its maker does not want seen.
            if title.is_empty() || reg::dword(root, &key, "SystemComponent") == Some(1) || !word("ParentKeyName").is_empty() || !word("ReleaseType").is_empty() {
                continue;
            }
            let command = if reg::dword(root, &key, "WindowsInstaller") == Some(1) { format!("msiexec.exe /X{name}") } else { word("UninstallString") };
            if command.is_empty() {
                continue;
            }
            let size = reg::dword(root, &key, "EstimatedSize").map(|kb| text::size(kb as f64 * 1024.0));
            let detail: Vec<String> = [Some(word("Publisher")), Some(word("DisplayVersion")), size].into_iter().flatten().filter(|t| !t.is_empty()).collect();
            found.push(Program { key: format!("{letter}{name}"), name: title, detail: detail.join(" · "), command });
        }
    }
    found
}

fn packages() -> windows::core::Result<Vec<Program>> {
    let mut found = Vec::new();
    for package in PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())? {
        // Those of Windows itself do not go.
        if package.IsFramework()? || package.IsResourcePackage()? || package.SignatureKind()? != PackageSignatureKind::Store {
            continue;
        }
        let name = package.DisplayName().map(|n| text::word(&n)).unwrap_or_default();
        if name.is_empty() || name.starts_with("ms-resource:") {
            continue;
        }
        let id = package.Id()?;
        let version = id.Version()?;
        let maker = package.PublisherDisplayName().map(|n| text::word(&n)).unwrap_or_default();
        let detail: Vec<String> = [maker, format!("{}.{}.{}", version.Major, version.Minor, version.Build), "Microsoft Store".into()].into_iter().filter(|t| !t.is_empty()).collect();
        found.push(Program { key: format!("p{}", text::word(&id.FullName()?)), name, detail: detail.join(" · "), command: String::new() });
    }
    Ok(found)
}

fn programs() -> Vec<Program> {
    let mut all = registered();
    all.extend(packages().inspect_err(|e| log!("packages: {e}")).unwrap_or_default());
    all.sort_by_key(|p| p.name.to_lowercase());
    all.dedup_by(|a, b| a.name == b.name && a.detail == b.detail);
    all
}

/// Splits a command into its program and the rest, with quotes or without them.
fn split(command: &str) -> (String, String) {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        let (program, rest) = rest.split_once('"').unwrap_or((rest, ""));
        return (program.to_owned(), rest.trim().to_owned());
    }
    // Without quotes the path may have spaces.
    let end = command.to_lowercase().find(".exe").map_or(command.find(' ').unwrap_or(command.len()), |i| i + 4);
    (command[..end].to_owned(), command[end..].trim().to_owned())
}

/// Replaces variables such as `%ProgramFiles%`.
fn expand(path: &str) -> String {
    let mut buffer = [0u16; 1024];
    unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(&HSTRING::from(path), Some(&mut buffer)) };
    from_wide(&buffer)
}

// What starts on its own.

struct Starter {
    key: String,
    name: String,
    detail: String,
    on: bool,
}

/// The place where Windows notes down what the user turned off, and whether it is for everybody.
fn place(kind: char) -> (HKEY, &'static str) {
    match kind {
        'a' => (HKCU, "Run"),
        'b' => (HKLM, "Run"),
        'c' => (HKLM, "Run32"),
        'd' => (HKCU, "StartupFolder"),
        _ => (HKLM, "StartupFolder"),
    }
}

fn is_on(kind: char, name: &str) -> bool {
    let (root, what) = place(kind);
    reg::binary(root, &format!(r"{APPROVED}\{what}"), name).and_then(|s| s.first().copied()).is_none_or(|first| first & 1 == 0)
}

fn starters() -> Vec<Starter> {
    let mut found = Vec::new();
    for (kind, root, key) in [('a', HKCU, RUN), ('b', HKLM, RUN), ('c', HKLM, RUN_32)] {
        for name in reg::names(root, key) {
            let command = reg::string(root, key, &name).unwrap_or_default();
            let program = PathBuf::from(expand(&split(&command).0));
            let title = file_description(&program).unwrap_or_else(|| name.clone());
            found.push(Starter { on: is_on(kind, &name), key: format!("{kind}{name}"), name: title, detail: program.to_string_lossy().into_owned() });
        }
    }
    let inside = r"Microsoft\Windows\Start Menu\Programs\Startup";
    for (kind, variable) in [('d', "APPDATA"), ('e', "ProgramData")] {
        let folder = std::env::var_os(variable).map(|v| PathBuf::from(v).join(inside));
        for entry in folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let title = Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().into_owned();
            found.push(Starter { on: is_on(kind, &name), key: format!("{kind}{name}"), name: title, detail: tr("In the Startup folder", "En la carpeta Inicio").into() });
        }
    }
    found.sort_by_key(|s| s.name.to_lowercase());
    found
}

/// Turns something that starts on its own on or off. For everybody, it needs permission.
pub fn set_starter(key: &str, on: bool) -> Result<(), String> {
    let kind = key.chars().next().filter(|k| ('a'..='e').contains(k)).ok_or("unknown")?;
    let (root, what) = place(kind);
    // The date is that of when it was turned off, which only Windows shows.
    let mut state = [0u8; 12];
    state[0] = if on { 2 } else { 3 };
    reg::set_binary(root, &format!(r"{APPROVED}\{what}"), &key[1..], &state)
}

// What opens each thing.

const KINDS: [(&str, &str, &str); 9] = [
    ("http", "Web pages", "Páginas web"),
    ("mailto", "Mail", "Correo"),
    (".pdf", "PDF", "PDF"),
    (".jpg", "Pictures (.jpg)", "Imágenes (.jpg)"),
    (".png", "Pictures (.png)", "Imágenes (.png)"),
    (".mp3", "Music (.mp3)", "Música (.mp3)"),
    (".mp4", "Videos (.mp4)", "Vídeos (.mp4)"),
    (".txt", "Text (.txt)", "Texto (.txt)"),
    (".zip", "Archives (.zip)", "Archivos comprimidos (.zip)"),
];

fn opener(kind: &str) -> String {
    let ask = |what: ASSOCSTR| {
        let mut buffer = [0u16; 512];
        let mut length = buffer.len() as u32;
        let done = unsafe { AssocQueryStringW(ASSOCF_NONE, what, &HSTRING::from(kind), None, Some(PWSTR(buffer.as_mut_ptr())), &mut length) };
        done.is_ok().then(|| from_wide(&buffer)).filter(|t| !t.is_empty())
    };
    // Those of the Store may only say which application they are.
    let store = || Pidl::parse(&format!(r"shell:AppsFolder\{}", ask(ASSOCSTR_APPID)?)).ok().map(|p| p.display_name());
    ask(ASSOCSTR_FRIENDLYAPPNAME).or_else(store).unwrap_or_default()
}

fn read() -> Shown {
    let (known, filter) = KNOWN.lock().unwrap().clone();
    let all = known.unwrap_or_else(|| {
        let all = programs();
        KNOWN.lock().unwrap().0 = Some(all.clone());
        all
    });
    let kinds = KINDS.iter().map(|(kind, en, es)| {
        let now = opener(kind);
        Row::new(format!("kind:{kind}"), tr(en, es), buttons([tr("Change…", "Cambiar…")])).detail(if now.is_empty() { tr("Nothing", "Nada").into() } else { now })
    });
    let start = starters().into_iter().map(|s| Row::new(format!("start:{}", s.key), s.name, Control::Switch(s.on)).detail(s.detail));
    let wanted = filter.to_lowercase();
    let mut rows = vec![Row::new("filter", text::count(all.len(), tr("application", "aplicación"), tr("applications", "aplicaciones")), Control::Field { text: filter, hint: tr("Find one", "Buscar una").into() })];
    for p in all.iter().filter(|p| wanted.is_empty() || format!("{} {}", p.name, p.detail).to_lowercase().contains(&wanted)) {
        let question = format!("{} «{}»?", tr("Uninstall", "¿Desinstalar"), p.name);
        rows.push(Row::new(format!("app:{}", p.key), &p.name, careful(tr("Uninstall", "Desinstalar"), question)).detail(&p.detail));
    }
    vec![
        Group::new(tr("What opens each thing", "Con qué se abre cada cosa"), kinds.collect()),
        Group::new(tr("Start with Windows", "Se abren al iniciar sesión"), start.collect())
            .note(tr("The fewer there are, the sooner the computer is ready.", "Cuantas menos haya, antes estará listo el equipo.")),
        Group::new(tr("Installed", "Instaladas"), rows),
    ]
    .into()
}

fn change(key: &str, change: Change) -> Answer {
    if let (Some(kind), Change::Press(_)) = (part(key, "kind"), &change) {
        choose_opener(kind);
        return Ok(Done::Well);
    }
    if let (Some(starter), Change::Switch(on)) = (part(key, "start"), &change) {
        if matches!(starter.chars().next(), Some('b' | 'c' | 'e')) {
            helper::quick(&["starter", starter, if *on { "on" } else { "off" }])?;
        } else {
            set_starter(starter, *on)?;
        }
        return Ok(Done::Well);
    }
    if let ("filter", Change::Write(text)) = (key, &change) {
        KNOWN.lock().unwrap().1.clone_from(text);
        return Ok(Done::Well);
    }
    let Some(app) = part(key, "app") else { return Ok(Done::Well) };
    let program = KNOWN.lock().unwrap().0.iter().flatten().find(|p| p.key == app).cloned();
    let Some(program) = program else { return Ok(Done::Well) };
    if let Some(package) = program.key.strip_prefix('p') {
        let remove = || -> windows::core::Result<String> {
            let result = PackageManager::new()?.RemovePackageAsync(&HSTRING::from(package))?.join()?;
            Ok(text::word(&result.ErrorText()?))
        };
        let trouble = remove().map_err(|e| e.message())?;
        if !trouble.is_empty() {
            return Err(trouble);
        }
    } else {
        // It has a window of its own and may ask things. What is left is read when the user comes back.
        let (exe, arguments) = split(&expand(&program.command));
        if !process::open(None, &exe, &arguments) {
            return Err(tr("Its uninstaller could not be opened.", "No se pudo abrir su desinstalador.").into());
        }
    }
    KNOWN.lock().unwrap().0 = None;
    Ok(Done::Well)
}

/// The question of Windows about which program opens something. Only it can write down the answer.
fn choose_opener(kind: &str) {
    if !kind.starts_with('.') {
        // Which browser and which mail are only chosen in the settings of Windows itself.
        process::open_windows_page("ms-settings:defaultapps");
        return;
    }
    // It asks about a file, not about a kind of them, and opens it at the end with what was chosen.
    let sample = std::env::temp_dir().join(format!("Velora{kind}"));
    if let Err(e) = std::fs::write(&sample, example(kind)) {
        return log!("{}: {e}", sample.display());
    }
    let what = HSTRING::from(sample.as_path());
    let question = OPENASINFO { pcszFile: PCWSTR(what.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC };
    // Over the window that asks, if it is still there.
    let front = unsafe { GetForegroundWindow() };
    let owner = Some(front).filter(|w| window_pid(*w) == std::process::id());
    if let Err(e) = unsafe { SHOpenWithDialog(owner, &question) } {
        log!("open with {kind}: {e}");
    }
}

/// The smallest file of a kind that its programs open without complaining.
fn example(kind: &str) -> Vec<u8> {
    match kind {
        ".txt" => tr("From now on, this kind of file opens here.", "A partir de ahora, este tipo de archivo se abre aquí.").as_bytes().to_vec(),
        // An archive with nothing in it.
        ".zip" => [b"PK\x05\x06".as_slice(), &[0; 18]].concat(),
        ".pdf" => {
            let parts = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>", "<</Type/Page/Parent 2 0 R/MediaBox[0 0 420 300]>>"];
            let (mut file, mut places) = (b"%PDF-1.4\n".to_vec(), String::new());
            for (i, part) in parts.iter().enumerate() {
                places += &format!("{:010} 00000 n \n", file.len());
                file.extend(format!("{} 0 obj{part}endobj\n", i + 1).bytes());
            }
            let table = file.len();
            file.extend(format!("xref\n0 4\n0000000000 65535 f \n{places}trailer<</Size 4/Root 1 0 R>>\nstartxref\n{table}\n%%EOF").bytes());
            file
        }
        ".png" => include_bytes!("../../assets/sample.png").to_vec(),
        ".jpg" => include_bytes!("../../assets/sample.jpg").to_vec(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn commands_are_split_as_they_are_written() {
        for (command, program, rest) in [
            (r#""C:\Program Files\A b\un.exe" /S /x"#, r"C:\Program Files\A b\un.exe", "/S /x"),
            (r"C:\Program Files\A b\un.EXE /S", r"C:\Program Files\A b\un.EXE", "/S"),
            ("msiexec.exe /X{1234}", "msiexec.exe", "/X{1234}"),
            ("rundll32 a.dll,Run", "rundll32", "a.dll,Run"),
            ("", "", ""),
        ] {
            assert_eq!(split(command), (program.to_owned(), rest.to_owned()), "{command}");
        }
    }
}
