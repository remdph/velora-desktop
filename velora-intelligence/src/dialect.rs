//! How to talk to each agent: its command, and what the lines it writes mean.

use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use velora_core::agents::{self, Action, Agent, Event, State, Step};
use velora_core::config::AiOptions;
use velora_core::log;

/// What a line from an agent says.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// Identifier of the conversation.
    Session(String),
    Event(Event),
    /// A permission it needs, with what has to be sent back to grant it once or always.
    Asked { id: String, step: Step, input: Value, always: Value },
}

/// How a message reaches the agent.
#[derive(Clone, Debug, PartialEq)]
pub enum Delivery {
    /// Written to its input, which stays open for more.
    Open(String),
    /// Written to its input, which then ends.
    Whole(String),
    /// Already in the command.
    Sent,
}

/// Whether one process serves the whole conversation, instead of one per message.
pub fn stays(agent: &str) -> bool {
    agent == "claude"
}

/// `session`: the conversation, and whether it already exists.
pub fn command(agent: &Agent, session: Option<(&str, bool)>, text: &str, options: &AiOptions) -> (Command, Delivery) {
    let mut c = Command::new(&agent.program);
    agents::use_account(&mut c, agent.id, options);
    let model = options.model(agent.id);
    let effort = Some(options.effort.as_str()).filter(|e| *e != "own");
    // With "own", the agent does as the user set it up.
    let may = options.permissions.as_str();
    let told = Some(options.instructions.trim()).filter(|t| !t.is_empty());
    let existing = session.filter(|(_, exists)| *exists).map(|(id, _)| id);
    match agent.id {
        "claude" => {
            c.args(["-p", "--verbose", "--include-partial-messages", "--output-format", "stream-json"]);
            c.args(["--input-format", "stream-json", "--permission-prompt-tool", "stdio"]);
            // It would ask with a form that only its own interface can show. Without it, it asks in words.
            c.args(["--disallowedTools", "AskUserQuestion"]);
            match may {
                "plan" => drop(c.args(["--permission-mode", "plan"])),
                // With "admin" it asks for everything too, and Velora says yes on its own to all but a few things.
                "ask" | "admin" => drop(c.args(["--permission-mode", "manual"])),
                "edits" => drop(c.args(["--permission-mode", "acceptEdits"])),
                "auto" => drop(c.args(["--permission-mode", "auto"])),
                "all" => drop(c.arg("--dangerously-skip-permissions")),
                _ => {}
            }
            model.map(|m| c.args(["--model", m]));
            effort.map(|e| c.args(["--effort", e]));
            told.map(|t| c.args(["--append-system-prompt", t]));
            match session {
                Some((id, true)) => drop(c.args(["--resume", id])),
                Some((id, false)) => drop(c.args(["--session-id", id])),
                None => {}
            }
            (c, Delivery::Open(claude_message(text)))
        }
        "codex" => {
            c.args(["exec", "--json", "--skip-git-repo-check"]);
            match may {
                // Nobody can answer it in this mode, so what would need permission is not done.
                "plan" | "ask" => drop(c.args(["--sandbox", "read-only"])),
                "edits" | "auto" => drop(c.args(["--sandbox", "workspace-write"])),
                // These cannot ask in this mode. What needs an administrator, Windows asks on its own.
                "all" | "admin" => drop(c.arg("--dangerously-bypass-approvals-and-sandbox")),
                _ => {}
            }
            model.map(|m| c.args(["--model", m]));
            // Its settings are written in TOML, where a JSON text means the same.
            let mut set = |key: &str, value: &str| {
                c.args(["-c", &format!("{key}={}", json!(value))]);
            };
            if let Some(effort) = effort {
                set("model_reasoning_effort", effort);
            }
            if let Some(told) = told {
                set("developer_instructions", told);
            }
            match options.account.as_str() {
                "subscription" => set("preferred_auth_method", "chatgpt"),
                "api" => set("preferred_auth_method", "apikey"),
                _ => {}
            }
            if let Some(id) = existing {
                c.args(["resume", id]);
            }
            c.arg("-");
            (c, Delivery::Whole(text.to_owned()))
        }
        "gemini" => {
            c.args(["--output-format", "stream-json"]);
            match may {
                "plan" => drop(c.args(["--approval-mode", "plan"])),
                "ask" => drop(c.args(["--approval-mode", "default"])),
                "edits" | "auto" => drop(c.args(["--approval-mode", "auto_edit"])),
                "all" | "admin" => drop(c.args(["--approval-mode", "yolo"])),
                _ => {}
            }
            model.map(|m| c.args(["--model", m]));
            existing.map(|id| c.args(["--resume", id]));
            (c, Delivery::Whole(text.to_owned()))
        }
        _ => {
            c.args(["--output-format", "stream-json"]);
            match may {
                "plan" => drop(c.args(["--mode", "plan"])),
                "edits" => drop(c.args(["--mode", "accept-edits"])),
                "auto" => drop(c.args(["--mode", "auto"])),
                "all" | "admin" => drop(c.arg("--dangerously-skip-permissions")),
                _ => {}
            }
            model.map(|m| c.args(["--model", m]));
            effort.map(|e| c.args(["--effort", e]));
            existing.map(|id| c.args(["--conversation", id]));
            c.args(["--print", text]);
            (c, Delivery::Sent)
        }
    }
}

/// Whether what an agent wants to do would run as administrator.
pub fn needs_admin(input: &Value) -> bool {
    let command = text(input, &["command", "CommandLine", "script"]).to_lowercase();
    // Programs whose only purpose is running others with more rights.
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    let raises = command.split(|c: char| !is_word(c)).any(|w| matches!(w, "runas" | "sudo" | "gsudo" | "doas" | "psexec" | "psexec64"));
    let highest = command.contains("/rl highest") || command.replace(['"', '\''], "").contains("-runlevel highest");
    raises || highest
}

/// Makes Claude Code get ready before there is anything to say.
pub fn claude_hello() -> String {
    json!({"type": "control_request", "request_id": "hello", "request": {"subtype": "initialize"}}).to_string()
}

pub fn claude_message(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string()
}

/// The answer to a permission. `always` is what came with the question, for when it holds from now on.
pub fn claude_decision(ask: &str, input: &Value, allow: bool, always: Option<&Value>) -> String {
    let mut response = if allow {
        json!({"behavior": "allow", "updatedInput": input})
    } else {
        json!({"behavior": "deny", "message": "The user did not allow it. Ask what to do instead."})
    };
    if let (true, Some(rules)) = (allow, always.filter(|r| r.is_array())) {
        response["updatedPermissions"] = rules.clone();
    }
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": ask, "response": response}})
        .to_string()
}

fn text<'a>(v: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter().find_map(|k| v[*k].as_str().filter(|t| !t.is_empty())).unwrap_or("")
}

/// Name of a file without its folders.
fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or(path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// The first line, cut to a readable length.
fn brief(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    if line.chars().count() > 160 { line.chars().take(159).chain(['…']).collect() } else { line.to_owned() }
}

/// Describes the use of a tool. `whole`: with everything the user needs to decide on it.
fn step(tool: &str, input: &Value, whole: bool) -> Step {
    let name = tool.to_lowercase();
    let is = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let path = text(input, &["file_path", "notebook_path", "path", "AbsolutePath", "TargetFile", "absolute_path", "DirectoryPath"]);
    let file = || if whole { path.to_owned() } else { file_name(path) };
    let command = text(input, &["command", "CommandLine"]);
    let cut = |t: &str| if whole { t.trim().chars().take(1200).collect() } else { brief(t) };
    let (action, detail) = if name.starts_with("mcp__") || name.contains("todo") {
        (Action::Other, tool.trim_start_matches("mcp__").replace("__", ": ").replace('_', " "))
    } else if is(&["bash", "shell", "command", "execute"]) {
        let said = text(input, &["description"]);
        (Action::Run, if whole || said.is_empty() { cut(command) } else { brief(said) })
    } else if is(&["websearch", "search_web", "google_web"]) {
        (Action::Web, cut(text(input, &["query", "Query"])))
    } else if is(&["fetch", "url", "browser"]) {
        (Action::Web, cut(text(input, &["url", "Url", "prompt", "Task"])))
    } else if is(&["grep", "glob", "search", "find", "list_dir", "list_directory"]) || name == "ls" {
        let what = text(input, &["pattern", "query", "Query", "Pattern"]);
        (Action::Find, if what.is_empty() { file() } else { cut(what) })
    } else if is(&["edit", "write", "replace", "patch"]) {
        (Action::Edit, file())
    } else if is(&["read", "view"]) {
        (Action::Read, file())
    } else if is(&["task", "agent"]) && !input["description"].is_null() {
        (Action::Delegate, cut(text(input, &["description", "prompt"])))
    } else {
        (Action::Other, tool.replace('_', " "))
    };
    Step { action, detail: if detail.is_empty() { tool.replace('_', " ") } else { detail } }
}

/// The command itself, without the shell Codex runs it with.
fn bare_command(line: &str) -> &str {
    let inner = ["-Command ", "-lc ", "/c "].iter().find_map(|mark| line.split_once(mark)).map_or(line, |(_, rest)| rest);
    inner.trim().trim_matches(['\'', '"'])
}

/// Understands what one agent writes.
pub struct Listener {
    agent: String,
    /// Steps announced and not finished, for agents that may skip the announcement.
    started: Vec<String>,
    /// The part of the answer being written, for agents that number them.
    speaking: Option<i64>,
    /// The last complaint, which explains a bad end.
    complaint: String,
}

impl Listener {
    pub fn new(agent: &str) -> Self {
        Self { agent: agent.to_owned(), started: Vec::new(), speaking: None, complaint: String::new() }
    }

    pub fn hear(&mut self, line: &str) -> Vec<Said> {
        // Some print notices among the data.
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        match self.agent.as_str() {
            "claude" => self.claude(&v),
            "codex" => self.codex(&v),
            "gemini" => self.gemini(&v),
            _ => self.antigravity(&v),
        }
    }

    fn start(&mut self, id: &str, step: Step) -> Vec<Said> {
        if self.started.iter().any(|s| s == id) {
            return Vec::new();
        }
        self.started.push(id.to_owned());
        vec![Said::Event(Event::Start { id: id.to_owned(), step })]
    }

    fn finish(&mut self, id: &str, step: Step, ok: bool) -> Vec<Said> {
        let mut out = self.start(id, step);
        out.push(Said::Event(Event::Finish { id: id.to_owned(), ok }));
        out
    }

    fn end(&self, ok: bool, error: &str) -> Vec<Said> {
        let error = [error, &self.complaint].into_iter().find(|t| !t.is_empty()).unwrap_or("").to_owned();
        let state = if ok { State::Done } else { State::Failed };
        vec![Said::Event(Event::End { state, error: if ok { String::new() } else { error } })]
    }

    fn claude(&mut self, v: &Value) -> Vec<Said> {
        // What the agents it delegates to say and do is their business.
        let inner = v["parent_tool_use_id"].is_string();
        match v["type"].as_str().unwrap_or_default() {
            "system" if v["subtype"] == "init" => {
                v["session_id"].as_str().map(|id| Said::Session(id.to_owned())).into_iter().collect()
            }
            "stream_event" if !inner => {
                let e = &v["event"];
                match e["type"].as_str().unwrap_or_default() {
                    "content_block_start" if e["content_block"]["type"] == "text" => vec![Said::Event(Event::Speak)],
                    "content_block_delta" if e["delta"]["type"] == "text_delta" => {
                        let text = e["delta"]["text"].as_str().unwrap_or_default().to_owned();
                        vec![Said::Event(Event::Text { text })]
                    }
                    _ => Vec::new(),
                }
            }
            "assistant" if !inner => {
                let blocks = v["message"]["content"].as_array().cloned().unwrap_or_default();
                let tools = blocks.iter().filter(|b| b["type"] == "tool_use");
                tools.flat_map(|b| self.start(text(b, &["id"]), step(text(b, &["name"]), &b["input"], false))).collect()
            }
            "user" if !inner => {
                let blocks = v["message"]["content"].as_array().cloned().unwrap_or_default();
                let results = blocks.iter().filter(|b| b["type"] == "tool_result");
                results
                    .map(|b| Event::Finish { id: text(b, &["tool_use_id"]).to_owned(), ok: b["is_error"] != true })
                    .map(Said::Event)
                    .collect()
            }
            "control_request" if v["request"]["subtype"] == "can_use_tool" => {
                let r = &v["request"];
                vec![Said::Asked {
                    id: text(v, &["request_id"]).to_owned(),
                    step: step(text(r, &["tool_name"]), &r["input"], true),
                    input: r["input"].clone(),
                    always: r["permission_suggestions"].clone(),
                }]
            }
            "result" => {
                let errors = v["errors"].as_array().and_then(|e| e.first()).and_then(Value::as_str).unwrap_or_default();
                let error = [text(v, &["result"]), errors, text(v, &["subtype"])].into_iter().find(|t| !t.is_empty());
                self.end(v["is_error"] != true && v["subtype"] == "success", error.unwrap_or_default())
            }
            _ => Vec::new(),
        }
    }

    fn codex(&mut self, v: &Value) -> Vec<Said> {
        let kind = v["type"].as_str().unwrap_or_default();
        match kind {
            "thread.started" => v["thread_id"].as_str().map(|id| Said::Session(id.to_owned())).into_iter().collect(),
            "turn.completed" => self.end(true, ""),
            "turn.failed" => self.end(false, text(&v["error"], &["message"])),
            "error" => {
                self.complaint = text(v, &["message"]).to_owned();
                Vec::new()
            }
            "item.started" | "item.completed" => {
                let item = &v["item"];
                let id = text(item, &["id"]);
                let step = match item["type"].as_str().unwrap_or_default() {
                    "agent_message" if kind == "item.completed" => {
                        let text = text(item, &["text"]).to_owned();
                        return vec![Said::Event(Event::Speak), Said::Event(Event::Text { text })];
                    }
                    "command_execution" => Step { action: Action::Run, detail: brief(bare_command(text(item, &["command"]))) },
                    "file_change" => {
                        let files = item["changes"].as_array().cloned().unwrap_or_default();
                        let names: Vec<String> = files.iter().map(|c| file_name(text(c, &["path"]))).collect();
                        Step { action: Action::Edit, detail: brief(&names.join(", ")) }
                    }
                    "web_search" => Step { action: Action::Web, detail: brief(text(item, &["query"])) },
                    "mcp_tool_call" => {
                        Step { action: Action::Other, detail: format!("{}: {}", text(item, &["server"]), text(item, &["tool"])) }
                    }
                    _ => return Vec::new(),
                };
                if kind == "item.started" {
                    return self.start(id, step);
                }
                let failed = item["status"] == "failed" || item["exit_code"].as_i64().is_some_and(|c| c != 0);
                self.finish(id, step, !failed)
            }
            _ => Vec::new(),
        }
    }

    fn antigravity(&mut self, v: &Value) -> Vec<Said> {
        match v["event"].as_str().unwrap_or_default() {
            "init" => v["conversation_id"].as_str().map(|id| Said::Session(id.to_owned())).into_iter().collect(),
            "step_update" => {
                let s = &v["step_update"];
                let number = s["step_index"].as_i64().unwrap_or_default();
                match s["step_type"].as_str().unwrap_or_default() {
                    "agent_response" => {
                        let Some(text) = s["text_delta"].as_str().filter(|t| !t.is_empty()) else { return Vec::new() };
                        let new = self.speaking.replace(number) != Some(number);
                        let speak = new.then_some(Said::Event(Event::Speak));
                        speak.into_iter().chain([Said::Event(Event::Text { text: text.to_owned() })]).collect()
                    }
                    "tool" => {
                        let step = step(text(s, &["tool_name"]), &s["tool_info"]["parameters"], false);
                        let id = number.to_string();
                        match s["state"].as_str().unwrap_or_default() {
                            "ACTIVE" => self.start(&id, step),
                            "DONE" => self.finish(&id, step, true),
                            "ERROR" | "FAILED" | "CANCELLED" | "DENIED" => self.finish(&id, step, false),
                            _ => Vec::new(),
                        }
                    }
                    _ => Vec::new(),
                }
            }
            "result" => {
                let r = &v["result"];
                self.end(r["status"] == "SUCCESS", text(r, &["error", "error_message", "status"]))
            }
            _ => Vec::new(),
        }
    }

    fn gemini(&mut self, v: &Value) -> Vec<Said> {
        match v["type"].as_str().unwrap_or_default() {
            "init" => v["session_id"].as_str().map(|id| Said::Session(id.to_owned())).into_iter().collect(),
            "message" if v["role"] == "assistant" => {
                vec![Said::Event(Event::Text { text: text(v, &["content"]).to_owned() })]
            }
            "tool_use" => {
                let id = text(v, &["tool_id"]).to_owned();
                self.start(&id, step(text(v, &["tool_name"]), &v["parameters"], false))
            }
            "tool_result" => {
                let (id, ok) = (text(v, &["tool_id"]).to_owned(), v["status"] == "success");
                vec![Said::Event(Event::Finish { id, ok })]
            }
            "error" => {
                self.complaint = text(v, &["message"]).to_owned();
                Vec::new()
            }
            "result" => self.end(v["status"] == "success", text(&v["error"], &["message"])),
            _ => Vec::new(),
        }
    }
}

/// For the log: a line that could not be understood deserves a trace while developing.
pub fn note(agent: &str, line: &str) {
    if cfg!(debug_assertions) {
        log!("{agent}: {}", line.chars().take(300).collect::<String>());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hear(agent: &str, lines: &[&str]) -> Vec<Said> {
        let mut listener = Listener::new(agent);
        lines.iter().flat_map(|l| listener.hear(l)).collect()
    }

    fn did(action: Action, detail: &str) -> Step {
        Step { action, detail: detail.into() }
    }

    fn agent(id: &'static str) -> Agent {
        Agent { id, name: id, program: format!("{id}.exe").into() }
    }

    fn options() -> AiOptions {
        velora_core::config::Config::default().ai
    }

    fn args(c: &Command) -> Vec<String> {
        c.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn understands_claude() {
        let said = hear("claude", &[
            r#"{"type":"system","subtype":"hook_started","session_id":"s1"}"#,
            r#"{"type":"system","subtype":"init","session_id":"s1","tools":[]}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"Write","input":{}}},"parent_tool_use_id":null}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Write","input":{"file_path":"C:\\a\\prueba.txt","content":"hola"}}]},"parent_tool_use_id":null}"#,
            r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"C:\\a\\prueba.txt"},"permission_suggestions":[{"type":"setMode"}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"listo"}},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"de otro"}},"parent_tool_use_id":"t9"}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"listo"}"#,
        ]);
        let input = json!({"file_path": r"C:\a\prueba.txt"});
        assert_eq!(said, [
            Said::Session("s1".into()),
            Said::Event(Event::Start { id: "t1".into(), step: did(Action::Edit, "prueba.txt") }),
            Said::Asked { id: "r1".into(), step: did(Action::Edit, r"C:\a\prueba.txt"), input, always: json!([{"type": "setMode"}]) },
            Said::Event(Event::Finish { id: "t1".into(), ok: true }),
            Said::Event(Event::Speak),
            Said::Event(Event::Text { text: "listo".into() }),
            Said::Event(Event::End { state: State::Done, error: String::new() }),
        ]);
    }

    #[test]
    fn understands_codex() {
        let said = hear("codex", &[
            "Reading additional input from stdin...",
            r#"{"type":"thread.started","thread_id":"c1"}"#,
            r#"{"type":"item.completed","item":{"id":"item_0","type":"error","message":"Codex is ignoring 1 setting"}}"#,
            r#"{"type":"item.started","item":{"id":"i2","type":"command_execution","command":"\"C:\\\\WINDOWS\\\\powershell.exe\" -Command 'echo hola'","exit_code":null,"status":"in_progress"}}"#,
            r#"{"type":"item.completed","item":{"id":"i2","type":"command_execution","command":"\"C:\\\\WINDOWS\\\\powershell.exe\" -Command 'echo hola'","exit_code":1,"status":"failed"}}"#,
            r#"{"type":"item.completed","item":{"id":"i3","type":"agent_message","text":"listo"}}"#,
            r#"{"type":"turn.completed","usage":{}}"#,
        ]);
        assert_eq!(said, [
            Said::Session("c1".into()),
            Said::Event(Event::Start { id: "i2".into(), step: did(Action::Run, "echo hola") }),
            Said::Event(Event::Finish { id: "i2".into(), ok: false }),
            Said::Event(Event::Speak),
            Said::Event(Event::Text { text: "listo".into() }),
            Said::Event(Event::End { state: State::Done, error: String::new() }),
        ]);
        let failed = hear("codex", &[r#"{"type":"error","message":"sin conexión"}"#, r#"{"type":"turn.failed"}"#]);
        assert_eq!(failed, [Said::Event(Event::End { state: State::Failed, error: "sin conexión".into() })]);
    }

    #[test]
    fn understands_antigravity() {
        let said = hear("agy", &[
            r#"{"event":"init","conversation_id":"a1","init":{}}"#,
            r#"{"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"agent_response"}}"#,
            r#"{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"Get-ChildItem"}}}}"#,
            r#"{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"Get-ChildItem"}}}}"#,
            r#"{"event":"step_update","step_update":{"step_index":3,"state":"ACTIVE","step_type":"agent_response","text_delta":"lis"}}"#,
            r#"{"event":"step_update","step_update":{"step_index":3,"state":"DONE","step_type":"agent_response","text_delta":"to\n"}}"#,
            r#"{"event":"result","result":{"status":"SUCCESS"}}"#,
        ]);
        assert_eq!(said, [
            Said::Session("a1".into()),
            Said::Event(Event::Start { id: "2".into(), step: did(Action::Run, "Get-ChildItem") }),
            Said::Event(Event::Finish { id: "2".into(), ok: true }),
            Said::Event(Event::Speak),
            Said::Event(Event::Text { text: "lis".into() }),
            Said::Event(Event::Text { text: "to\n".into() }),
            Said::Event(Event::End { state: State::Done, error: String::new() }),
        ]);
    }

    #[test]
    fn describes_tools_in_a_few_words() {
        let s = |tool: &str, input: Value| step(tool, &input, false);
        assert_eq!(s("Bash", json!({"command": "ls -la", "description": "List files"})), did(Action::Run, "List files"));
        assert_eq!(step("Bash", &json!({"command": "rm -rf x", "description": "Clean"}), true), did(Action::Run, "rm -rf x"));
        assert_eq!(s("WebSearch", json!({"query": "hora en España"})), did(Action::Web, "hora en España"));
        assert_eq!(s("Grep", json!({"pattern": "fn main"})), did(Action::Find, "fn main"));
        assert_eq!(s("mcp__github__list_issues", json!({})), did(Action::Other, "github: list issues"));
        assert_eq!(s("Task", json!({"description": "Revisar tests"})), did(Action::Delegate, "Revisar tests"));
        assert_eq!(s("TodoWrite", json!({})), did(Action::Other, "TodoWrite"));
    }

    #[test]
    fn what_the_user_says_never_reaches_a_command_line_of_a_script() {
        let nasty = "a & calc \"%PATH%\"";
        for id in ["claude", "codex", "gemini"] {
            let (c, delivery) = command(&agent(id), None, nasty, &options());
            assert!(!args(&c).iter().any(|a| a.contains("calc")), "{id}");
            assert!(matches!(delivery, Delivery::Open(t) | Delivery::Whole(t) if t.contains("calc")), "{id}");
        }
    }

    #[test]
    fn conversations_go_on() {
        let has = |id: &'static str, session, wanted: &[&str]| {
            let a = args(&command(&agent(id), session, "x", &options()).0);
            assert!(a.windows(wanted.len()).any(|w| w == wanted), "{id}: {a:?}");
        };
        has("claude", Some(("u1", false)), &["--session-id", "u1"]);
        has("claude", Some(("u1", true)), &["--resume", "u1"]);
        has("codex", Some(("u1", true)), &["resume", "u1", "-"]);
        has("agy", Some(("u1", true)), &["--conversation", "u1"]);
    }

    #[test]
    fn options_reach_each_agent_in_its_own_words() {
        let chosen = AiOptions {
            effort: "high".into(),
            claude_model: "opus".into(),
            codex_model: "gpt".into(),
            instructions: "en \"español\"".into(),
            permissions: "all".into(),
            ..options()
        };
        let line = |id: &'static str| args(&command(&agent(id), None, "x", &chosen).0).join(" ");
        let claude = line("claude");
        assert!(claude.contains("--model opus --effort high --append-system-prompt en \"español\""), "{claude}");
        assert!(claude.contains("--dangerously-skip-permissions"));
        let codex = line("codex");
        assert!(codex.contains("--model gpt -c model_reasoning_effort=\"high\" -c developer_instructions=\"en \\\"español\\\"\""), "{codex}");
        assert!(line("agy").contains("--dangerously-skip-permissions --effort high"));
    }

    #[test]
    fn nothing_is_allowed_that_was_not_chosen() {
        for id in ["claude", "codex", "gemini", "agy"] {
            for may in ["own", "plan", "ask", "edits", "auto"] {
                let o = AiOptions { permissions: may.into(), ..options() };
                let line = args(&command(&agent(id), None, "x", &o).0).join(" ");
                assert!(!line.contains("danger") && !line.contains("yolo"), "{id} {may}: {line}");
            }
        }
    }

    #[test]
    fn only_what_raises_itself_needs_an_administrator() {
        let needs = |command: &str| needs_admin(&json!({"command": command}));
        for command in [
            "Start-Process powershell -Verb RunAs -ArgumentList 'x'", "start-process cmd -verb:runas", "runas /user:admin cmd", "sudo apt install x", "cd a; gsudo net stop b",
            "schtasks /create /tn a /tr b /rl highest", "New-ScheduledTaskPrincipal -RunLevel 'Highest'",
        ] {
            assert!(needs(command), "{command}");
        }
        for command in ["rg -n runas_user src", "git status", "Remove-Item a.txt", "cat sudoers.md", "npm run asar", ""] {
            assert!(!needs(command), "{command}");
        }
        // Reading or searching never does, whatever it is looking for.
        assert!(!needs_admin(&json!({"pattern": "sudo", "path": "C:\\"})));
    }

    #[test]
    fn with_admin_claude_still_asks_and_the_others_cannot() {
        let o = AiOptions { permissions: "admin".into(), ..options() };
        let line = |id: &'static str| args(&command(&agent(id), None, "x", &o).0).join(" ");
        assert!(line("claude").contains("--permission-mode manual") && !line("claude").contains("danger"));
        assert!(line("codex").contains("bypass") && line("gemini").contains("yolo") && line("agy").contains("danger"));
    }

    #[test]
    fn a_no_never_changes_the_rules() {
        let rules = json!([{"type": "setMode"}]);
        let no: Value = serde_json::from_str(&claude_decision("r", &json!({}), false, Some(&rules))).unwrap();
        assert_eq!(no["response"]["response"]["behavior"], "deny");
        assert!(no["response"]["response"]["updatedPermissions"].is_null());
        let yes: Value = serde_json::from_str(&claude_decision("r", &json!({"a": 1}), true, Some(&rules))).unwrap();
        assert_eq!(yes["response"]["response"]["updatedInput"]["a"], 1);
        assert_eq!(yes["response"]["response"]["updatedPermissions"], rules);
    }
}
