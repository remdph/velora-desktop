//! The applications installed, with their categories and how much each one is used.

use crate::installed;
use crate::rank::{Query, fold, score_app};
use std::cell::RefCell;
use std::collections::HashMap;
use velora_core::components::{self, Component};
use velora_core::agents::now;
use velora_core::i18n::tr;
use velora_core::shell::Pidl;
use velora_core::win::take_pwstr;
use velora_core::{log, packages, process};
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, SHGetIDListFromObject, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{GUID, Interface, Result};

/// System.AppUserModel.HostEnvironment: 1 for the apps that only run under Windows' own desktop.
const HOST: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 14 };

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Category {
    /// Those of this desktop.
    Velora,
    Productivity,
    Development,
    Creativity,
    Social,
    Internet,
    Entertainment,
    Games,
    Utilities,
    System,
    Other,
}

impl Category {
    pub const ALL: [Self; 11] = [
        Self::Velora,
        Self::Productivity,
        Self::Development,
        Self::Creativity,
        Self::Social,
        Self::Internet,
        Self::Entertainment,
        Self::Games,
        Self::Utilities,
        Self::System,
        Self::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Velora => "Velora",
            Self::Productivity => tr("Productivity", "Productividad"),
            Self::Development => tr("Development", "Desarrollo"),
            Self::Creativity => tr("Creativity", "Creatividad"),
            Self::Social => tr("Social", "Social"),
            Self::Internet => "Internet",
            Self::Entertainment => tr("Entertainment", "Entretenimiento"),
            Self::Games => tr("Games", "Juegos"),
            Self::Utilities => tr("Utilities", "Utilidades"),
            Self::System => tr("System", "Sistema"),
            Self::Other => tr("Other", "Otras"),
        }
    }

    fn id(self) -> String {
        format!("{self:?}").to_lowercase()
    }
}

/// Words found in the names of well-known programs. Windows does not know what a program is for.
const HINTS: &[(Category, &[&str])] = &[
    (Category::Games, &[
        "steam", "epic games", "riot", "league of legends", "teamfight", "valorant", "minecraft", "xbox", "game bar",
        "rockstar", "grand theft", "battle.net", "ea app", "ubisoft", "gog galaxy", "solitaire", "roblox", "fortnite",
    ]),
    (Category::Development, &[
        "visual studio", "developer", "git ", "github", "docker", "postman", "node.js", "python", "idle", "java",
        "android studio", "intellij", "pycharm", "rider", "webstorm", "unity", "unreal", "terminal", "wsl", "sdk",
        "x64", "x86", "app cert", "notepad++", "sublime", "inno setup", "genexus", "powershell", "mysql", "pgadmin",
        "dbeaver", "insomnia", "wireshark", "vmware", "virtualbox", "claude", "codex", "cursor", "windsurf",
        "deepseek", "antigravity", "arduino", "cmake", "eclipse", "putty", "winscp",
    ]),
    (Category::Creativity, &[
        "photoshop", "illustrator", "premiere", "after effects", "lightroom", "indesign", "blender", "figma", "gimp",
        "inkscape", "krita", "paint", "clipchamp", "davinci", "audacity", "obs studio", "canva", "craft", "canvas",
        "photo", "snipping", "sound recorder", "cinema 4d", "maya", "autocad", "sketchup", "affinity",
    ]),
    (Category::Social, &[
        "whatsapp", "telegram", "discord", "skype", "teams", "zoom", "slack", "signal", "messenger", "phone link",
        "mail", "outlook", "thunderbird", "wechat", "viber",
    ]),
    (Category::Internet, &[
        "chrome", "edge", "firefox", "opera", "brave", "vivaldi", "browser", "tor ", "news", "weather", "copilot",
        "chatgpt", "gemini", "kimi", "perplexity", "maps", "jdownloader", "torrent", "vpn", "cyberghost", "wireguard",
        "forticlient", "securemote", "dropbox", "onedrive", "google drive", "filezilla",
    ]),
    (Category::Entertainment, &[
        "spotify", "vlc", "media player", "netflix", "itunes", "music", "movies", "films", "prime video", "disney",
        "plex", "kodi", "twitch", "youtube", "tv", "podcast", "audible",
    ]),
    (Category::Productivity, &[
        "=word", "excel", "powerpoint", "onenote", "=access", "=publisher", "office", "document", "spreadsheet",
        "presentation", "pdf", "acrobat", "notion", "obsidian", "evernote", "to do", "todo", "calendar", "sticky notes",
        "trello", "asana", "power automate", "onlyoffice", "libreoffice", "retail", "pos", "kanbary", "notepad",
    ]),
    (Category::System, &[
        "control panel", "settings", "task manager", "registry", "event viewer", "services", "computer management",
        "component services", "performance monitor", "resource monitor", "system ", "disk clean", "defragment", "iscsi",
        "odbc", "print management", "recovery", "windows tools", "firewall", "security", "task scheduler", "=run",
        "command prompt", "file explorer", "memory diagnostic", "steps recorder", "back up", "remote desktop",
        "windows app", "get started", "dev home", "microsoft store", "feedback",
    ]),
    (Category::Utilities, &[
        "7-zip", "winrar", "calculator", "clock", "camera", "character map", "magnifier", "narrator", "keyboard",
        "voice", "captions", "ccleaner", "nvidia", "logi", "lghub", "g hub", "everything", "powertoys", "quick assist",
        "teamviewer", "anydesk", "rufus", "cpu-z", "hwinfo", "uninstall", "updates",
    ]),
];

/// Best guess for a program nobody has classified.
fn guess(name: &str, target: &str) -> Category {
    let (name, target) = (format!("{} ", fold(name)), target.to_lowercase());
    const GAMES: [&str; 5] = ["steam://", "steamapps", "\\riot games\\", "\\epic games\\", "com.epicgames.launcher://"];
    if GAMES.iter().any(|g| target.contains(g)) {
        return Category::Games;
    }
    // Only where a word begins: "pos" is not in "postman".
    let has = |hint: &&str| -> bool {
        // Too common a word unless it is the whole name.
        if let Some(whole) = hint.strip_prefix('=') {
            return name.trim() == whole;
        }
        let short = hint.len() <= 4;
        name.match_indices(*hint).any(|(at, _)| {
            let starts = name[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
            let ends = name[at + hint.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
            starts && (ends || !short)
        })
    };
    if let Some((category, _)) = HINTS.iter().find(|(_, hints)| hints.iter().any(has)) {
        return *category;
    }
    if target.starts_with(r"c:\windows\") { Category::System } else { Category::Other }
}

#[derive(Clone)]
pub struct App {
    pub name: String,
    pub folded: String,
    /// Its identity in the list of applications of Windows.
    pub id: String,
    /// Program behind it, when it is a classic one.
    pub target: String,
    /// Whether it only runs under Windows' own desktop.
    pub store: bool,
    pub category: Category,
    pub item: Pidl,
    /// The shortcut that opens it, when Windows does not have it in its list yet.
    pub link: String,
}

impl App {
    /// What starts it, and where its icon comes from.
    pub fn launch(&self) -> String {
        match self.link.as_str() {
            _ if self.own().is_some() => self.target.clone(),
            "" => format!(r"shell:AppsFolder\{}", self.id),
            link => link.to_owned(),
        }
    }

    /// What the dock needs to keep it.
    pub fn pin(&self) -> &str {
        if self.link.is_empty() { &self.id } else { &self.link }
    }

    /// One known by its shortcut, if it is an application.
    pub fn of_link(name: String, id: String, target: String, link: String) -> Option<Self> {
        // The tools of Windows are in its list since it was installed, except those it leaves out on purpose. A
        // console with something in it is what development kits bring.
        let of_windows = std::env::var("SystemRoot").is_ok_and(|root| target.to_lowercase().starts_with(&(root.to_lowercase() + "\\")));
        let console = ["\\cmd.exe", "\\powershell.exe"].iter().any(|c| target.to_lowercase().ends_with(c));
        if !is_application(&name, &id, &target) || of_windows && !console {
            return None;
        }
        let item = Pidl::parse(&link).ok()?;
        Some(Self { folded: fold(&name), category: guess(&name, &target), name, id, target, store: false, item, link })
    }

    /// One from the Store. `picture` is a file, for when Windows cannot give its icon yet.
    pub fn of_package(name: String, id: String, picture: &str, store: bool) -> Option<Self> {
        if !is_application(&name, &id, "") {
            return None;
        }
        let item = Pidl::parse(&format!(r"shell:AppsFolder\{id}")).or_else(|_| Pidl::parse(picture)).ok()?;
        Some(Self { folded: fold(&name), category: guess(&name, &id), name, id, target: String::new(), store, item, link: String::new() })
    }

    /// Whether it opens without Explorer.
    fn works(&self) -> bool {
        !self.store && (!self.id.contains('!') || packages::works(&self.id))
    }

    /// The application of Velora that this is, if it is one.
    pub fn own(&self) -> Option<&'static Component> {
        components::find(&self.id)
    }

    pub fn key(&self) -> String {
        format!("app:{}", self.id)
    }
}

/// Manuals, web pages and uninstallers also have an entry in the Start menu.
fn is_application(name: &str, id: &str, target: &str) -> bool {
    let (name, target) = (fold(name), target.to_lowercase());
    let id = id.to_lowercase();
    const PAPERS: [&str; 11] =
        [".html", ".htm", ".chm", ".url", ".pdf", ".txt", ".rtf", ".md", ".hlp", ".xml", ".ini"];
    let paper = |text: &str| PAPERS.iter().any(|p| text.ends_with(p)) || text.starts_with("http");
    let remover = ["uninstall", "desinstalar", "remove "].iter().any(|w| name.starts_with(w)) || target.contains("\\unins");
    const TOPICS: [&str; 9] =
        ["readme", "release notes", "manual", "documentation", "faq", "website", "module docs", "examples", "example scripts"];
    let about = TOPICS.iter().any(|t| name.contains(t));
    // The way into Velora from the Start menu, which is no use once inside.
    let entrance = target.ends_with("\\velora-desktop.exe");
    !(paper(&id) || paper(&target) || remover || about || entrance || name.is_empty())
}

fn read(item: &IShellItem) -> Result<Option<App>> {
    unsafe {
        let name = take_pwstr(item.GetDisplayName(SIGDN_NORMALDISPLAY)?);
        let id = take_pwstr(item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)?);
        let more: IShellItem2 = item.cast()?;
        let target = more.GetString(&PKEY_Link_TargetParsingPath).map(take_pwstr).unwrap_or_default();
        if !is_application(&name, &id, &target) {
            return Ok(None);
        }
        let store = more.GetUInt32(&HOST).is_ok_and(|v| v == 1);
        let category = guess(&name, if target.is_empty() { &id } else { &target });
        let item = Pidl::from_raw(SHGetIDListFromObject(item)?);
        Ok(Some(App { folded: fold(&name), name, id, target, store, category, item, link: String::new() }))
    }
}

/// Those of Velora itself, which are not installed anywhere.
fn own() -> impl Iterator<Item = App> {
    components::ALL.iter().filter_map(|component| {
        let target = component.path()?.to_string_lossy().into_owned();
        let item = Pidl::parse(&target).ok()?;
        let name = component.title().to_owned();
        // They are also found by the name of the whole.
        let folded = fold(&if name.contains("Velora") { name.clone() } else { format!("{name} Velora") });
        Some(App { name, folded, id: component.id.into(), target, store: false, category: Category::Velora, item, link: String::new() })
    })
}

/// Those in the list of Windows, which may be an old one.
pub(crate) fn of_windows() -> Result<Vec<App>> {
    let folder = Pidl::parse("shell:AppsFolder")?.item()?;
    let items: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems)? };
    let mut apps = Vec::new();
    loop {
        let mut next = [None];
        let _ = unsafe { items.Next(&mut next, None) };
        let [Some(item)] = next else { break };
        if let Ok(Some(app)) = read(&item) {
            apps.push(app);
        }
    }
    Ok(apps)
}

/// Every application, by name.
pub(crate) fn list() -> Result<Vec<App>> {
    let mut apps = of_windows()?;
    installed::complete(&mut apps);
    // What would only offer to leave this desktop is no use in it: Velora has its own calculator, settings or store.
    if !process::explorer_is_shell() {
        let before = apps.len();
        apps.retain(App::works);
        log!("applications: {} need the desktop of Windows and are not shown", before - apps.len());
    }
    apps.extend(own());
    apps.sort_by(|a, b| a.folded.cmp(&b.folded));
    // Some programs leave the same entry twice.
    apps.dedup_by(|a, b| a.folded == b.folded && a.target.eq_ignore_ascii_case(&b.target) && !a.target.is_empty());
    Ok(apps)
}

/// Lists the applications on another thread and posts them to `target`, as a `Box<Vec<App>>`.
pub fn load(target: HWND, message: u32) {
    let target = target.0 as isize;
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        match list() {
            Ok(apps) => unsafe {
                let raw = Box::into_raw(Box::new(apps));
                if PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(raw as isize)).is_err() {
                    drop(Box::from_raw(raw));
                }
            },
            Err(e) => log!("applications: {e}"),
        }
    });
}

/// How often each application is opened from here, and the categories the user corrected.
#[derive(Default)]
pub struct Habits {
    /// Times opened and when it last was, by identity.
    used: RefCell<HashMap<String, (u32, u64)>>,
    categories: RefCell<HashMap<String, Category>>,
}

fn file() -> std::path::PathBuf {
    log::data_dir().join("apps.tsv")
}

impl Habits {
    pub fn load() -> Self {
        let habits = Self::default();
        for line in std::fs::read_to_string(file()).unwrap_or_default().lines() {
            match line.split('\t').collect::<Vec<_>>()[..] {
                ["used", id, count, last] => {
                    let used = (count.parse().unwrap_or(0), last.parse().unwrap_or(0));
                    habits.used.borrow_mut().insert(id.into(), used);
                }
                ["category", id, name] => {
                    if let Some(category) = Category::ALL.into_iter().find(|c| c.id() == name) {
                        habits.categories.borrow_mut().insert(id.into(), category);
                    }
                }
                _ => {}
            }
        }
        habits
    }

    fn save(&self) {
        let mut text = String::new();
        for (id, (count, last)) in self.used.borrow().iter() {
            text += &format!("used\t{id}\t{count}\t{last}\n");
        }
        for (id, category) in self.categories.borrow().iter() {
            text += &format!("category\t{id}\t{}\n", category.id());
        }
        if let Err(e) = std::fs::write(file(), text) {
            log!("save habits: {e}");
        }
    }

    pub fn opened(&self, app: &App) {
        let mut used = self.used.borrow_mut();
        let entry = used.entry(app.id.clone()).or_default();
        *entry = (entry.0 + 1, now());
        drop(used);
        self.save();
    }

    pub fn classify(&self, app: &App, category: Category) {
        self.categories.borrow_mut().insert(app.id.clone(), category);
        self.save();
    }

    /// Puts the user's own categories in the list.
    pub fn apply(&self, apps: &mut [App]) {
        let categories = self.categories.borrow();
        for app in apps {
            if let Some(category) = categories.get(&app.id) {
                app.category = *category;
            }
        }
    }

    /// What one use is worth fades with time: a month later, a tenth.
    fn weight(&self, app: &App) -> f32 {
        let used = self.used.borrow();
        let Some((count, last)) = used.get(&app.id) else { return 0.0 };
        let days = now().saturating_sub(*last) as f32 / 86400.0;
        (*count as f32).min(50.0) * 0.1f32.powf(days / 30.0)
    }

    /// The applications the user is most likely to want, best first, as positions in the list.
    pub fn suggested(&self, apps: &[App], limit: usize) -> Vec<usize> {
        let mut order: Vec<(usize, f32)> = apps.iter().enumerate().map(|(i, a)| (i, self.weight(a))).filter(|(_, w)| *w > 0.0).collect();
        order.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut out: Vec<usize> = order.into_iter().map(|(i, _)| i).collect();
        // Until there are habits, what Velora Desktop has seen in use.
        for target in recently_used() {
            let same = |a: &App| a.launch().eq_ignore_ascii_case(&target) || a.target.eq_ignore_ascii_case(&target);
            if let Some(i) = apps.iter().position(same).filter(|i| !out.contains(i)) {
                out.push(i);
            }
        }
        out.truncate(limit);
        out
    }
}

/// Programs and applications in the list Velora Desktop keeps for its menu, most recent first.
fn recently_used() -> Vec<String> {
    let text = std::fs::read_to_string(log::data_dir().join("recent-apps.tsv")).unwrap_or_default();
    text.lines().filter_map(|l| Some(l.strip_prefix("app\t")?.split_once('\t')?.1.to_owned())).collect()
}

/// What being part of Velora adds to a score.
const OWN: i32 = 25;

/// Applications that match, best first, with their score.
pub fn search(apps: &[App], habits: &Habits, query: &Query, limit: usize) -> Vec<(usize, i32)> {
    if query.words.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(usize, i32)> = apps
        .iter()
        .enumerate()
        .filter_map(|(i, app)| {
            let score = score_app(&query.words, &app.folded)?;
            // With the same name, as the Terminal of Windows, the one of this desktop goes first.
            let own = if app.own().is_some() { OWN } else { 0 };
            Some((i, score + own + (habits.weight(app).sqrt() * 6.0) as i32))
        })
        .collect();
    found.sort_by_key(|(i, score)| (-score, apps[*i].name.len()));
    found.truncate(limit);
    found
}

/// Starts an application. `false` when it needs Windows' own desktop.
pub fn open(app: &App) -> bool {
    if app.store && !process::explorer_is_shell() {
        return false;
    }
    match app.own() {
        Some(component) => component.open(),
        None => process::open(None, &app.launch(), ""),
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manuals_and_uninstallers_are_not_applications() {
        assert!(!is_application("Uninstall Telegram", "x", r"C:\Telegram\unins000.exe"));
        assert!(!is_application("Python 3.15 Manuals (64-bit)", r"C:\Python315\Doc\html\index.html", ""));
        assert!(!is_application("Steam Support Center", "http://support.steampowered.com/", ""));
        assert!(!is_application("Velora", "x", r"C:\Users\a\AppData\Local\Programs\Velora\velora-desktop.exe"));
        assert!(!is_application("Node.js documentation", "https://nodejs.org/", ""));
        assert!(is_application("Google Chrome", "Chrome", r"C:\chrome.exe"));
        assert!(is_application("Settings", "windows.immersivecontrolpanel_cw5n1h2txyewy!x", ""));
    }

    #[test]
    fn guesses_what_programs_are_for() {
        let is = |name: &str, category| assert_eq!(guess(name, ""), category, "{name}");
        is("Google Chrome", Category::Internet);
        is("Visual Studio Code", Category::Development);
        is("Postman", Category::Development);
        is("Simple Retail POS", Category::Productivity);
        is("Outlook (classic)", Category::Social);
        is("Spotify", Category::Entertainment);
        is("Task Manager", Category::System);
        is("Skydive", Category::Other);
        is("Access", Category::Productivity);
        is("Voice access", Category::Utilities);
        assert_eq!(guess("Skydive", "steam://rungameid/1"), Category::Games);
        assert_eq!(guess("Print Queue", r"C:\Windows\System32\x.exe"), Category::System);
    }
}
