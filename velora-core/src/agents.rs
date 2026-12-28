//! AI agents: the command-line programs Velora knows how to use, and the tasks they are working on.
//!
//! Velora Intelligence owns the tasks. The other components read the list it keeps in a file, and send it
//! orders.

use crate::config::AiOptions;
use crate::{ipc, log, process};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{CREATE_NEW_CONSOLE, CREATE_NO_WINDOW};
use windows::Win32::UI::Shell::FOLDERID_Documents;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const COMPONENT: &str = "velora-intelligence.exe";

/// An agent found on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    pub program: PathBuf,
}

/// In order of preference: id, name and what their programs are called.
const KNOWN: [(&str, &str, &str); 4] = [
    ("claude", "Claude Code", "claude"),
    ("codex", "Codex", "codex"),
    ("gemini", "Gemini", "gemini"),
    ("agy", "Antigravity", "agy"),
];

/// Where their installers put them, for when the PATH does not say.
fn usual_places() -> Vec<PathBuf> {
    let under = |variable: &str, rest: &str| std::env::var_os(variable).map(|base| Path::new(&base).join(rest));
    [
        under("USERPROFILE", r".local\bin"),
        under("APPDATA", "npm"),
        under("LOCALAPPDATA", r"Programs\OpenAI\Codex\bin"),
        under("LOCALAPPDATA", r"agy\bin"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The agents installed, best first.
pub fn installed() -> Vec<Agent> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders: Vec<PathBuf> = std::env::split_paths(&path).chain(usual_places()).collect();
    let find = |name: &str| {
        let candidates = folders.iter().flat_map(|f| ["exe", "cmd"].map(|e| f.join(format!("{name}.{e}"))));
        candidates.into_iter().find(|p| p.is_file())
    };
    let known = KNOWN.iter().filter_map(|(id, name, program)| Some(Agent { id, name, program: find(program)? }));
    known.collect()
}

/// Runs one of its own commands and returns what it prints. Takes as long as the agent wants.
fn ask(agent: &Agent, options: &AiOptions, arguments: &[&str]) -> Option<String> {
    let mut command = Command::new(&agent.program);
    use_account(&mut command, agent.id, options);
    let output = command.args(arguments).creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::null()).output().ok()?;
    let text = [output.stdout, output.stderr].concat();
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// Has a command use the account the user chose.
pub fn use_account(command: &mut Command, agent: &str, options: &AiOptions) {
    let (variable, profile, keys): (&str, &str, &[&str]) = match agent {
        "claude" => ("CLAUDE_CONFIG_DIR", &options.claude_profile, &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]),
        "codex" => ("CODEX_HOME", &options.codex_profile, &["OPENAI_API_KEY", "CODEX_API_KEY"]),
        "gemini" => ("", "", &["GEMINI_API_KEY", "GOOGLE_API_KEY"]),
        _ => return,
    };
    if !variable.is_empty() && !profile.trim().is_empty() {
        command.env(variable, profile.trim());
    }
    if options.account == "subscription" {
        // With a key at hand, agents use it and bill it apart.
        for key in keys {
            command.env_remove(key);
        }
    }
}

/// Models of an agent: what to ask for, and how to call it.
pub type Models = Vec<(String, String)>;

fn models_file() -> PathBuf {
    folder().join("models.json")
}

/// The models known for an agent. Those of most change often, so they are asked for with [`find_models`].
pub fn models(agent: &str) -> Models {
    if agent == "claude" {
        // Each name stands for its latest version.
        return [("fable", "Fable"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")]
            .map(|(id, name)| (id.into(), name.into()))
            .into();
    }
    let text = std::fs::read_to_string(models_file()).unwrap_or_default();
    let mut all: HashMap<String, Models> = serde_json::from_str(&text).unwrap_or_default();
    all.remove(agent).unwrap_or_default()
}

/// Reads the list of Codex, which comes with everything there is to know about each model.
fn codex_models(text: &str) -> Models {
    let all: serde_json::Value = serde_json::from_str(text.get(text.find('{').unwrap_or(0)..).unwrap_or_default()).unwrap_or_default();
    let shown = all["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] != "hide");
    shown
        .filter_map(|m| {
            let id = m["slug"].as_str()?;
            Some((id.to_owned(), m["display_name"].as_str().unwrap_or(id).to_owned()))
        })
        .collect()
}

/// Asks the agents which models they have, if that was not done today.
pub fn find_models(options: &AiOptions) {
    let day = Duration::from_secs(24 * 3600);
    let fresh = |t: SystemTime| t.elapsed().is_ok_and(|e| e < day);
    if std::fs::metadata(models_file()).and_then(|m| m.modified()).is_ok_and(fresh) {
        return;
    }
    let mut all: HashMap<&str, Models> = HashMap::new();
    for agent in installed() {
        let found = match agent.id {
            "codex" => ask(&agent, options, &["debug", "models"]).map(|t| codex_models(&t)),
            "agy" => ask(&agent, options, &["models"]).map(|t| {
                let pairs = t.lines().filter_map(|l| l.split_once('\t'));
                pairs.map(|(id, name)| (id.trim().to_owned(), name.trim().to_owned())).collect()
            }),
            _ => None,
        };
        if let Some(found) = found.filter(|f| !f.is_empty()) {
            all.insert(agent.id, found);
        }
    }
    if let Ok(text) = serde_json::to_string(&all) {
        let _ = std::fs::write(models_file(), text);
    }
}

/// Who an agent works for.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub agent: Agent,
    pub version: String,
    /// The plan and the user, when it is signed in.
    pub who: Option<String>,
}

fn claude_account(text: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text.get(text.find('{')?..)?).ok()?;
    if v["loggedIn"] != true {
        return None;
    }
    let plan = v["subscriptionType"].as_str().map(|p| {
        let name: String = p.chars().take(1).flat_map(char::to_uppercase).chain(p.chars().skip(1)).collect();
        format!("Claude {name}")
    });
    let parts = [plan.unwrap_or("API".into()), v["email"].as_str().unwrap_or_default().to_owned()];
    Some(parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · "))
}

/// The account of every agent installed. Asks each of them, which takes a moment.
pub fn accounts(options: &AiOptions) -> Vec<Account> {
    let look = |agent: Agent| {
        let version = ask(&agent, options, &["--version"]).unwrap_or_default();
        let version = version.split_whitespace().find(|w| w.starts_with(|c: char| c.is_ascii_digit())).unwrap_or_default().to_owned();
        let who = match agent.id {
            "claude" => ask(&agent, options, &["auth", "status"]).and_then(|t| claude_account(&t)),
            "codex" => ask(&agent, options, &["login", "status"]).and_then(|t| {
                let line = t.lines().find_map(|l| l.trim().strip_prefix("Logged in using "))?;
                Some(line.trim_end_matches('.').to_owned())
            }),
            // Neither says it without opening its interface.
            _ => Some(String::new()),
        };
        Account { agent, version, who }
    };
    std::thread::scope(|scope| {
        let asked: Vec<_> = installed().into_iter().map(|agent| scope.spawn(move || look(agent))).collect();
        asked.into_iter().filter_map(|t| t.join().ok()).collect()
    })
}

/// Opens the sign-in of an agent, which happens in a console and the browser.
pub fn sign_in(agent: &Agent, options: &AiOptions) {
    let mut command = Command::new(&agent.program);
    use_account(&mut command, agent.id, options);
    command.args(match agent.id {
        "claude" => &["auth", "login"][..],
        "gemini" => &[],
        _ => &["login"],
    });
    if let Err(e) = command.creation_flags(CREATE_NEW_CONSOLE.0).spawn() {
        log!("sign in {}: {e}", agent.id);
    }
}

/// The agent the user prefers if it is there, else the first one found.
pub fn preferred(options: &AiOptions, agents: &[Agent]) -> Option<Agent> {
    agents.iter().find(|a| a.id == options.agent).or(agents.first()).cloned()
}

/// Folder the agents work in unless told otherwise. It is their own, so that they are trusted with it once
/// and not with everything the user has.
pub fn default_folder(options: &AiOptions) -> String {
    let chosen = options.folder.trim();
    if !chosen.is_empty() && Path::new(chosen).is_dir() {
        return chosen.to_owned();
    }
    let documents = crate::shell::Pidl::known(&FOLDERID_Documents).ok().and_then(|p| p.path());
    let folder = documents.map(PathBuf::from).unwrap_or_else(log::data_dir).join("Velora");
    let _ = std::fs::create_dir_all(&folder);
    folder.to_string_lossy().into_owned()
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Working,
    /// It cannot go on until the user allows something.
    Asking,
    Done,
    Failed,
    Stopped,
}

impl State {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Working | Self::Asking)
    }
}

/// Something an agent does besides talking.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Read,
    Edit,
    Run,
    /// Looks for files or inside them.
    Find,
    Web,
    /// Has another agent do part of the work.
    Delegate,
    Other,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Step {
    pub action: Action,
    /// The file, command or search it is about.
    pub detail: String,
}

/// What happens in a conversation, in order. Each one is a line of its file.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    User { text: String },
    /// Begins another paragraph of the answer.
    Speak,
    Text { text: String },
    Start { id: String, step: Step },
    Finish { id: String, ok: bool },
    /// `lasting`: whether the permission can be given for the rest of the conversation too.
    Ask { id: String, step: Step, lasting: bool },
    Decided { id: String, allowed: bool },
    /// The turn is over. `error` says why, when it did not go well.
    End { state: State, error: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Doing {
    pub id: String,
    pub step: Step,
    /// `None` while it is under way.
    pub ok: Option<bool>,
}

/// A piece of a conversation as it is shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    User(String),
    Agent(String),
    Steps(Vec<Doing>),
    /// `None` until the user decides.
    Ask { id: String, step: Step, lasting: bool, allowed: Option<bool> },
    Error(String),
    Stopped,
}

/// The pieces made from the events so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conversation {
    pub items: Vec<Item>,
    read: u64,
}

impl Conversation {
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::User { text } => self.items.push(Item::User(text)),
            Event::Speak => {
                if !matches!(self.items.last(), Some(Item::Agent(t)) if t.is_empty()) {
                    self.items.push(Item::Agent(String::new()));
                }
            }
            Event::Text { text } => match self.items.last_mut() {
                Some(Item::Agent(all)) => all.push_str(&text),
                _ => self.items.push(Item::Agent(text)),
            },
            Event::Start { id, step } => {
                self.drop_silence();
                let doing = Doing { id, step, ok: None };
                // A permission given in between does not split what was done.
                let given = |i: &Item| matches!(i, Item::Ask { allowed: Some(true), .. });
                match self.items.iter_mut().rev().find(|i| !given(i)) {
                    Some(Item::Steps(steps)) => steps.push(doing),
                    _ => self.items.push(Item::Steps(vec![doing])),
                }
            }
            Event::Finish { id, ok } => {
                let steps = self.items.iter_mut().rev().filter_map(|i| if let Item::Steps(s) = i { Some(s) } else { None });
                if let Some(doing) = steps.flatten().find(|d| d.id == id) {
                    doing.ok = Some(ok);
                }
            }
            Event::Ask { id, step, lasting } => {
                self.drop_silence();
                self.items.push(Item::Ask { id, step, lasting, allowed: None });
            }
            Event::Decided { id, allowed: decision } => {
                for item in &mut self.items {
                    if let Item::Ask { id: asked, allowed, .. } = item
                        && *asked == id
                    {
                        *allowed = Some(decision);
                    }
                }
            }
            Event::End { state, error } => {
                self.drop_silence();
                // Nothing goes on after the end, whatever was left unsaid about it.
                for item in &mut self.items {
                    match item {
                        Item::Steps(steps) => {
                            let left = steps.iter_mut().filter(|d| d.ok.is_none());
                            left.for_each(|d| d.ok = Some(state == State::Done));
                        }
                        Item::Ask { allowed: allowed @ None, .. } => *allowed = Some(false),
                        _ => {}
                    }
                }
                match state {
                    State::Stopped => self.items.push(Item::Stopped),
                    State::Failed => self.items.push(Item::Error(error)),
                    _ => {}
                }
            }
        }
    }

    /// Forgets an answer that was announced and never came.
    fn drop_silence(&mut self) {
        if matches!(self.items.last(), Some(Item::Agent(t)) if t.trim().is_empty()) {
            self.items.pop();
        }
    }

    /// Reads what was added to the file of a task. Returns whether there was anything.
    pub fn follow(&mut self, id: u64) -> bool {
        use std::io::{Read, Seek, SeekFrom};
        let read = || -> std::io::Result<String> {
            let mut file = std::fs::File::open(transcript(id))?;
            file.seek(SeekFrom::Start(self.read))?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            // The last line may still be on its way.
            bytes.truncate(bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1));
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        };
        let Ok(text) = read() else { return false };
        self.read += text.len() as u64;
        text.lines().filter_map(|l| serde_json::from_str(l).ok()).for_each(|e| self.apply(e));
        !text.is_empty()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Task {
    /// The moment it was asked for, in milliseconds since 1970.
    pub id: u64,
    pub agent: String,
    pub title: String,
    pub folder: String,
    pub state: State,
    /// Identifier of the conversation for the agent, to take it up again.
    #[serde(default)]
    pub session: String,
    /// What it is doing, or did last.
    #[serde(default)]
    pub step: Option<Step>,
    /// How the last answer begins.
    #[serde(default)]
    pub answer: String,
    /// Whether the user has seen how it ended.
    #[serde(default)]
    pub seen: bool,
}

/// Something Velora Intelligence should do.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// The user may be about to ask something.
    Prepare { agent: String, folder: String },
    New { id: u64, agent: String, prompt: String, folder: String },
    Say { id: u64, text: String },
    /// Answers an [`Event::Ask`]. `always`: also for the rest of the conversation.
    Decide { id: u64, ask: String, allow: bool, always: bool },
    Stop { id: u64 },
    Seen { id: u64 },
    Forget { id: u64 },
}

fn folder() -> PathBuf {
    let folder = log::data_dir().join("agents");
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// File with the events of a task.
pub fn transcript(id: u64) -> PathBuf {
    folder().join(format!("{id}.jsonl"))
}

/// Milliseconds since 1970.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Every task, most recent first.
pub fn tasks() -> Vec<Task> {
    let list = std::fs::read_to_string(folder().join("list.json"));
    let mut tasks: Vec<Task> = list.ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if ipc::find(ipc::AGENTS_CLASS).is_none() {
        // Whoever was running them is gone, and they with it.
        tasks.iter_mut().filter(|t| t.state.is_open()).for_each(|t| t.state = State::Stopped);
    }
    tasks
}

/// For Velora Intelligence only: replaces the list and tells Velora Search.
pub fn save(tasks: &[Task]) {
    // Written aside and then moved, so that nobody reads half of it.
    let (target, draft) = (folder().join("list.json"), folder().join("list.new"));
    let text = serde_json::to_string_pretty(tasks).unwrap_or_default();
    if let Err(e) = std::fs::write(&draft, text).and_then(|()| std::fs::rename(&draft, &target)) {
        log!("save tasks: {e}");
    }
    ipc::post(ipc::SEARCH_CLASS, ipc::agents_message(), WPARAM(0), LPARAM(0));
}

fn deliver(hwnd: HWND, text: &str) -> bool {
    let data = COPYDATASTRUCT { dwData: 0, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
    let l = LPARAM(&raw const data as isize);
    let sent = unsafe { SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), l, SMTO_ABORTIFHUNG, 3000, None) };
    sent.0 != 0
}

/// Sends an order, starting Velora Intelligence if needed. Returns whether it could be found.
pub fn send(order: &Order) -> bool {
    let Ok(text) = serde_json::to_string(order) else { return false };
    // Its window has to be able to come to the front.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Some(hwnd) = ipc::find(ipc::AGENTS_CLASS) {
        return deliver(hwnd, &text);
    }
    let Some(program) = process::component(COMPONENT) else { return false };
    if let Err(e) = process::spawn(&program, "") {
        log!("start intelligence: {e}");
        return false;
    }
    std::thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            if let Some(hwnd) = ipc::find(ipc::AGENTS_CLASS) {
                deliver(hwnd, &text);
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        log!("intelligence did not start");
    });
    true
}

/// Reads the order in a `WM_COPYDATA`.
///
/// # Safety
/// `l` must be the `lParam` of that message.
pub unsafe fn order(l: LPARAM) -> Option<Order> {
    let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
    let bytes = unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
    serde_json::from_slice(bytes).inspect_err(|e| log!("order: {e}")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn agent(id: &'static str) -> Agent {
        Agent { id, name: id, program: PathBuf::new() }
    }

    #[test]
    fn the_first_agent_found_is_used_unless_the_user_chose_another() {
        let agents = [agent("claude"), agent("codex")];
        let options = |agent: &str| AiOptions { agent: agent.into(), ..Config::default().ai };
        assert_eq!(preferred(&options("auto"), &agents).unwrap().id, "claude");
        assert_eq!(preferred(&options("codex"), &agents).unwrap().id, "codex");
        // Chosen once and uninstalled since.
        assert_eq!(preferred(&options("agy"), &agents).unwrap().id, "claude");
        assert_eq!(preferred(&options("auto"), &[]), None);
    }

    #[test]
    fn a_subscription_is_not_billed_to_a_key() {
        let removed = |account: &str| {
            let mut command = Command::new("x");
            use_account(&mut command, "claude", &AiOptions { account: account.into(), claude_profile: r"C:\otra".into(), ..Config::default().ai });
            let changes: Vec<_> = command.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.is_some())).collect();
            assert!(changes.contains(&("CLAUDE_CONFIG_DIR".into(), true)));
            changes.contains(&("ANTHROPIC_API_KEY".into(), false))
        };
        assert_eq!((removed("subscription"), removed("own"), removed("api")), (true, false, false));
    }

    #[test]
    fn accounts_and_models_are_read() {
        let status = r#"{"loggedIn": true, "email": "ana@x.es", "subscriptionType": "max"}"#;
        assert_eq!(claude_account(status).as_deref(), Some("Claude Max · ana@x.es"));
        assert_eq!(claude_account(r#"{"loggedIn": false}"#), None);
        let list = r#"{"models":[{"slug":"a","display_name":"A","visibility":"list"},{"slug":"b","visibility":"hide"}]}"#;
        assert_eq!(codex_models(list), [("a".to_owned(), "A".to_owned())]);
        assert!(codex_models("error").is_empty());
    }

    #[test]
    fn orders_survive_the_trip() {
        let order = Order::New { id: 7, agent: "claude".into(), prompt: "di \"hola\"\ny ñ".into(), folder: r"C:\a b".into() };
        let text = serde_json::to_string(&order).unwrap();
        assert_eq!(serde_json::from_str::<Order>(&text).unwrap(), order);
    }

    fn step(detail: &str) -> Step {
        Step { action: Action::Run, detail: detail.into() }
    }

    fn talk(events: Vec<Event>) -> Vec<Item> {
        let mut conversation = Conversation::default();
        events.into_iter().for_each(|e| conversation.apply(e));
        conversation.items
    }

    #[test]
    fn steps_in_a_row_go_together_and_text_apart() {
        let items = talk(vec![
            Event::User { text: "hazlo".into() },
            Event::Speak,
            Event::Start { id: "1".into(), step: step("a") },
            Event::Start { id: "2".into(), step: step("b") },
            Event::Finish { id: "1".into(), ok: true },
            Event::Speak,
            Event::Text { text: "Hec".into() },
            Event::Text { text: "ho".into() },
            Event::End { state: State::Done, error: String::new() },
        ]);
        let done = |id: &str, d: &str| Doing { id: id.into(), step: step(d), ok: Some(true) };
        assert_eq!(items, [Item::User("hazlo".into()), Item::Steps(vec![done("1", "a"), done("2", "b")]), Item::Agent("Hecho".into())]);
    }

    #[test]
    fn a_permission_does_not_split_the_steps() {
        let start = |id: &str| Event::Start { id: id.into(), step: step(id) };
        let ask = |allowed| [Event::Ask { id: "p".into(), step: step("a"), lasting: false }, Event::Decided { id: "p".into(), allowed }];
        let count = |allowed| {
            let [asked, decided] = ask(allowed);
            talk(vec![start("a"), asked, decided, start("b")]).iter().filter(|i| matches!(i, Item::Steps(_))).count()
        };
        assert_eq!((count(true), count(false)), (1, 2));
    }

    #[test]
    fn a_question_left_open_is_a_no_when_it_ends() {
        let items = talk(vec![
            Event::Ask { id: "x".into(), step: step("del"), lasting: true },
            Event::Ask { id: "y".into(), step: step("dir"), lasting: true },
            Event::Decided { id: "y".into(), allowed: true },
            Event::End { state: State::Stopped, error: String::new() },
        ]);
        let ask = |id: &str, d: &str, allowed| Item::Ask { id: id.into(), step: step(d), lasting: true, allowed: Some(allowed) };
        assert_eq!(items, [ask("x", "del", false), ask("y", "dir", true), Item::Stopped]);
    }
}
