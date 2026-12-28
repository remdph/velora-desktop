//! Keeps the tasks and carries out the orders of Velora Search.

use crate::dialect::{self, Delivery, Listener, Said};
use crate::run::{Inbox, Run};
use serde_json::Value;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::io::Write;
use std::rc::Rc;
use std::time::{Duration, Instant};
use velora_core::agents::{self, Agent, Event, Order, State, Task};
use velora_core::config::{AiOptions, Config};
use velora_core::i18n::tr;
use velora_core::win::*;
use velora_core::{ipc, log};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::CoCreateGuid;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

const MSG_LINES: u32 = WM_APP + 1;
const TIMER_REST: usize = 1;

/// Tasks remembered.
const LIMIT: usize = 40;
/// How long an agent waits for more once it has answered, and before it is asked anything.
const PATIENCE: Duration = Duration::from_secs(4 * 60);

/// The part of a task that is not saved.
struct Live {
    task: u64,
    run: Run,
    listener: Listener,
    /// It is answering. Otherwise it waits, since then.
    busy: bool,
    since: Instant,
    /// Permissions asked for: what to send back for each.
    asks: HashMap<String, (Value, Value)>,
    /// The answer so far, for the list.
    answer: String,
}

/// An agent made ready before knowing what for.
struct Warm {
    agent: String,
    folder: String,
    options: AiOptions,
    session: String,
    run: Run,
    since: Instant,
}

pub struct Host {
    hwnd: HWND,
    inbox: Inbox,
    /// Most recent first.
    tasks: RefCell<Vec<Task>>,
    /// Said while the agent was busy, to tell it when it finishes.
    waiting: RefCell<HashMap<u64, Vec<String>>>,
    live: RefCell<Vec<Live>>,
    warm: RefCell<Option<Warm>>,
    numbers: Cell<u64>,
    idle: Cell<Option<Instant>>,
}

thread_local! {
    static HOST: OnceCell<Rc<Host>> = const { OnceCell::new() };
}

/// The first line of a text, short enough for a row.
fn brief(text: &str, length: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ").replace("**", "").replace('`', "");
    if line.chars().count() > length { line.chars().take(length - 1).chain(['…']).collect() } else { line }
}

fn new_session() -> String {
    format!("{:?}", unsafe { CoCreateGuid() }.unwrap_or_default()).to_lowercase()
}

pub fn start() -> Result<()> {
    // Read before this window exists, which is what tells the tasks of a past run from those alive.
    let tasks = agents::tasks();
    register_class(ipc::AGENTS_CLASS, WNDCLASS_STYLES(0), Some(wndproc));
    let hwnd = create_window(ipc::AGENTS_CLASS, "Intelligence", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None)?;
    let host = Host {
        hwnd,
        inbox: Inbox::new(hwnd, MSG_LINES),
        tasks: RefCell::new(tasks),
        waiting: RefCell::default(),
        live: RefCell::default(),
        warm: RefCell::default(),
        numbers: Cell::default(),
        idle: Cell::new(Some(Instant::now())),
    };
    HOST.with(|h| h.set(Rc::new(host)).ok());
    unsafe { SetTimer(Some(hwnd), TIMER_REST, 5000, None) };
    std::thread::spawn(|| agents::find_models(&Config::load().ai));
    Ok(())
}

impl Host {
    fn task(&self, id: u64) -> Option<Task> {
        self.tasks.borrow().iter().find(|t| t.id == id).cloned()
    }

    /// Changes a task and tells the search box, if anything really changed.
    fn update(&self, id: u64, change: impl FnOnce(&mut Task)) {
        let mut tasks = self.tasks.borrow_mut();
        let Some(task) = tasks.iter_mut().find(|t| t.id == id) else { return };
        let before = task.clone();
        change(task);
        if *task != before {
            agents::save(&tasks);
        }
    }

    /// Adds to the conversation.
    fn write(&self, id: u64, events: &[Event]) {
        let lines: String = events.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
        let file = std::fs::OpenOptions::new().create(true).append(true).open(agents::transcript(id));
        if let Err(e) = file.and_then(|mut f| f.write_all(lines.as_bytes())) {
            log!("conversation {id}: {e}");
        }
        ipc::post(ipc::SEARCH_CLASS, ipc::agents_message(), WPARAM(1), LPARAM(0));
    }

    fn number(&self) -> u64 {
        self.numbers.set(self.numbers.get() + 1);
        self.numbers.get()
    }

    fn find_agent(id: &str) -> Option<Agent> {
        agents::installed().into_iter().find(|a| a.id == id)
    }

    fn obey(&self, order: Order) {
        match order {
            Order::Prepare { agent, folder } => self.prepare(&agent, &folder),
            Order::New { id, agent, prompt, folder } => {
                let title = brief(&prompt, 80);
                let task = Task { id, agent, title, folder, state: State::Working, session: String::new(), step: None, answer: String::new(), seen: false };
                {
                    let mut tasks = self.tasks.borrow_mut();
                    tasks.insert(0, task);
                    while tasks.len() > LIMIT {
                        let Some(old) = tasks.iter().rposition(|t| !t.state.is_open()) else { break };
                        let _ = std::fs::remove_file(agents::transcript(tasks.remove(old).id));
                    }
                    agents::save(&tasks);
                }
                self.say(id, &prompt);
            }
            Order::Say { id, text } => {
                if self.task(id).is_some_and(|t| t.state.is_open()) {
                    self.waiting.borrow_mut().entry(id).or_default().push(text);
                } else {
                    self.say(id, &text);
                }
            }
            Order::Decide { id, ask, allow, always } => self.decide(id, &ask, allow, always),
            Order::Stop { id } => self.stop(id),
            Order::Seen { id } => self.update(id, |t| t.seen = true),
            Order::Forget { id } => {
                self.stop(id);
                let mut tasks = self.tasks.borrow_mut();
                tasks.retain(|t| t.id != id);
                let _ = std::fs::remove_file(agents::transcript(id));
                agents::save(&tasks);
            }
        }
    }

    /// Starting takes some agents a few seconds, better spent while the user is still typing.
    fn prepare(&self, agent: &str, folder: &str) {
        let options = Config::load().ai;
        let ready = |w: &Warm| w.agent == agent && w.folder == folder && w.options == options;
        if !options.ready || !dialect::stays(agent) || self.warm.borrow().as_ref().is_some_and(ready) {
            return;
        }
        let Some(found) = Self::find_agent(agent) else { return };
        let session = new_session();
        let (command, _) = dialect::command(&found, Some((&session, false)), "", &options);
        let hello = Delivery::Open(dialect::claude_hello());
        match Run::start(command, folder, hello, self.number(), &self.inbox) {
            Ok(run) => {
                let (agent, folder) = (agent.to_owned(), folder.to_owned());
                let old = self.warm.replace(Some(Warm { agent, folder, options, session, run, since: Instant::now() }));
                drop(old);
            }
            Err(e) => log!("prepare {agent}: {e}"),
        }
    }

    /// Tells the agent of a task something, starting it if it is not running.
    fn say(&self, id: u64, text: &str) {
        let Some(task) = self.task(id) else { return };
        self.write(id, &[Event::User { text: text.to_owned() }]);
        self.update(id, |t| (t.state, t.step, t.seen) = (State::Working, None, false));
        if let Some(live) = self.live.borrow_mut().iter_mut().find(|l| l.task == id) {
            live.run.write(&dialect::claude_message(text));
            (live.busy, live.answer) = (true, String::new());
            return;
        }
        let options = Config::load().ai;
        let fits = |w: &Warm| w.agent == task.agent && w.folder == task.folder && w.options == options;
        let ready = if task.session.is_empty() { self.warm.borrow_mut().take_if(|w| fits(w)) } else { None };
        let started = if let Some(mut warm) = ready {
            warm.run.write(&dialect::claude_message(text));
            self.update(id, |t| t.session = warm.session);
            Ok(warm.run)
        } else {
            let Some(agent) = Self::find_agent(&task.agent) else {
                let error = format!("{}: {}", task.agent, tr("it is not installed.", "no está instalado."));
                return self.end(id, State::Failed, error);
            };
            let fresh = if dialect::stays(agent.id) { new_session() } else { String::new() };
            let session = match (task.session.as_str(), fresh.as_str()) {
                ("", "") => None,
                ("", new) => Some((new, false)),
                (known, _) => Some((known, true)),
            };
            let (command, delivery) = dialect::command(&agent, session, text, &options);
            if task.session.is_empty() && !fresh.is_empty() {
                self.update(id, |t| t.session = fresh.clone());
            }
            Run::start(command, &task.folder, delivery, self.number(), &self.inbox)
        };
        match started {
            Ok(run) => {
                let listener = Listener::new(&task.agent);
                let (asks, answer) = (HashMap::new(), String::new());
                self.live.borrow_mut().push(Live { task: id, run, listener, busy: true, since: Instant::now(), asks, answer });
            }
            Err(e) => self.end(id, State::Failed, e.to_string()),
        }
    }

    /// Closes a turn that ended without the agent saying so.
    fn end(&self, id: u64, state: State, error: String) {
        self.write(id, &[Event::End { state, error }]);
        self.update(id, |t| (t.state, t.step) = (state, None));
    }

    fn stop(&self, id: u64) {
        self.waiting.borrow_mut().remove(&id);
        let live = {
            let mut all = self.live.borrow_mut();
            all.iter().position(|l| l.task == id).map(|i| all.remove(i))
        };
        if live.is_some_and(|l| l.busy) {
            self.end(id, State::Stopped, String::new());
            self.update(id, |t| t.seen = true);
        }
    }

    fn decide(&self, id: u64, ask: &str, allow: bool, always: bool) {
        {
            let mut all = self.live.borrow_mut();
            let Some(live) = all.iter_mut().find(|l| l.task == id) else { return };
            // Answered once; a second click changes nothing.
            let Some((input, rules)) = live.asks.remove(ask) else { return };
            live.run.write(&dialect::claude_decision(ask, &input, allow, always.then_some(&rules)));
            if !live.asks.is_empty() {
                self.write(id, &[Event::Decided { id: ask.to_owned(), allowed: allow }]);
                return;
            }
        }
        self.write(id, &[Event::Decided { id: ask.to_owned(), allowed: allow }]);
        self.update(id, |t| t.state = State::Working);
    }

    fn on_lines(&self) {
        let mut finished = Vec::new();
        let mut talked: Vec<(u64, Vec<Event>)> = Vec::new();
        for (number, line) in self.inbox.take() {
            let mut all = self.live.borrow_mut();
            let Some(at) = all.iter().position(|l| l.run.number == number) else {
                // The one made ready, or one that was stopped.
                if line.is_none() {
                    self.warm.borrow_mut().take_if(|w| w.run.number == number);
                }
                continue;
            };
            let id = all[at].task;
            let Some(line) = line else {
                let live = all.remove(at);
                drop(all);
                if live.busy {
                    let complaint = live.run.complaint();
                    let error = if complaint.is_empty() { tr("It closed without answering.", "Se cerró sin contestar.").into() } else { complaint };
                    finished.push((id, State::Failed, error));
                }
                continue;
            };
            let live = &mut all[at];
            let said = live.listener.hear(&line);
            if said.is_empty() && !line.starts_with('{') {
                dialect::note("line", &line);
            }
            let mut events = Vec::new();
            for said in said {
                match said {
                    Said::Session(session) => self.update(id, |t| t.session = session),
                    // Asked every time, because the user may change their mind in the middle of a conversation.
                    Said::Asked { id: ask, input, .. } if !dialect::needs_admin(&input) && Config::load().ai.permissions == "admin" => {
                        live.run.write(&dialect::claude_decision(&ask, &input, true, None));
                    }
                    Said::Asked { id: ask, step, input, always } => {
                        let lasting = always.as_array().is_some_and(|rules| !rules.is_empty());
                        live.asks.insert(ask.clone(), (input, always));
                        let shown = step.clone();
                        self.update(id, |t| (t.state, t.step, t.seen) = (State::Asking, Some(shown), false));
                        events.push(Event::Ask { id: ask, step, lasting });
                    }
                    Said::Event(event) => {
                        match &event {
                            Event::Speak => live.answer.clear(),
                            Event::Text { text } => live.answer.push_str(text),
                            Event::Start { step, .. } => self.update(id, |t| t.step = Some(step.clone())),
                            Event::End { state, .. } => {
                                (live.busy, live.since) = (false, Instant::now());
                                live.asks.clear();
                                let answer = brief(&live.answer, 160);
                                let state = *state;
                                self.update(id, |t| (t.state, t.step, t.answer) = (state, None, answer));
                                finished.push((id, State::Done, String::new()));
                            }
                            _ => {}
                        }
                        events.push(event);
                    }
                }
            }
            if !events.is_empty() {
                match talked.last_mut() {
                    Some((last, list)) if *last == id => list.append(&mut events),
                    _ => talked.push((id, events)),
                }
            }
        }
        // All at once: one line per word would make the search box read the file as many times.
        talked.iter().for_each(|(id, events)| self.write(*id, events));
        for (id, state, error) in finished {
            if state == State::Failed {
                self.end(id, state, error);
            }
            // Agents with one process per message are gone by now, or about to.
            if self.task(id).is_some_and(|t| !dialect::stays(&t.agent)) {
                let live = {
                    let mut all = self.live.borrow_mut();
                    all.iter().position(|l| l.task == id).map(|i| all.remove(i))
                };
                if let Some(live) = live {
                    live.run.release();
                }
            }
            let next = self.waiting.borrow_mut().get_mut(&id).filter(|w| !w.is_empty()).map(|w| std::mem::take(w).join("\n\n"));
            if let Some(text) = next {
                self.say(id, &text);
            }
        }
    }

    /// Lets go of agents nobody talks to, and leaves when there is nothing left.
    fn rest(&self) {
        if let Some(warm) = self.warm.borrow_mut().take_if(|w| w.since.elapsed() > PATIENCE) {
            warm.run.release();
        }
        loop {
            let mut all = self.live.borrow_mut();
            let Some(i) = all.iter().position(|l| !l.busy && l.since.elapsed() > PATIENCE) else { break };
            all.remove(i).run.release();
        }
        if !self.live.borrow().is_empty() || self.warm.borrow().is_some() {
            return self.idle.set(None);
        }
        let since = self.idle.get().unwrap_or_else(Instant::now);
        self.idle.set(Some(since));
        if since.elapsed() > Duration::from_secs(30) {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(host) = HOST.with(|h| h.get().cloned()) else { return DefWindowProcW(hwnd, msg, w, l) };
        match msg {
            WM_COPYDATA => {
                let Some(order) = agents::order(l) else { return LRESULT(0) };
                // Answered first: starting an agent takes longer than anyone should wait.
                let _ = ReplyMessage(LRESULT(1));
                host.obey(order);
            }
            MSG_LINES => host.on_lines(),
            WM_TIMER => host.rest(),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_get_one_short_line_without_marks() {
        assert_eq!(brief("  ordena mis\n**fotos** y `luego`", 80), "ordena mis fotos y luego");
        assert_eq!(brief(&"ñ".repeat(200), 70).chars().count(), 70);
    }

    #[test]
    fn sessions_are_identifiers() {
        let id = new_session();
        assert_eq!((id.len(), id.matches('-').count()), (36, 4), "{id}");
        assert_ne!(id, new_session());
    }
}
