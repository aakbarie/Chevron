//! Runs an agent for a task in the window, and talks with it.
//!
//! The agent is the program that the user has installed, and it works with the user's own account. It gets none
//! of its own tools for files and commands, only those of Chevron (see `mcp`). So everything it sees goes through
//! the data rules, and what it proposes arrives as letters (see `outside`). It is started in an empty folder.
//!
//! Both programs talk in lines of JSON. Claude Code has a format of its own, and GitHub Copilot speaks the
//! Agent Client Protocol. Chevron's own agent is no program: it runs on a thread of the window (see `own`).

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::agent::{Agent, Message};
use crate::explorer::name_of;
use crate::foundry::Foundry;
use crate::machine::hidden;
use crate::models::Model;
use crate::own::Question;
use crate::relay::Door;

/// Tells Chevron's server for agents which task it works for.
pub const TASK: &str = "CHEVRON_TASK";
/// What Copilot calls Chevron's server here. The user may have connected Chevron under its usual name as well.
const HERE: &str = "chevron-window";
/// How long an agent may take to stop, and to finish when it is not needed any more.
const PATIENCE: Duration = Duration::from_secs(6);
const FAREWELL: Duration = Duration::from_secs(2);

/// Everything that it takes to start an agent for a task.
pub struct Order<'a> {
    pub agent: Agent,
    pub program: &'a Path,
    /// The empty folder it is started in.
    pub desk: &'a Path,
    /// This program, which the agent starts as its server.
    pub chevron: &'a Path,
    /// The project.
    pub root: &'a str,
    pub token: &'a str,
    /// Servers in the agent's own list. It gets none of them here.
    pub others: &'a [String],
}

pub fn manners(root: &str) -> String {
    format!(
        "You are working inside Chevron, the user's editor, on the project “{}”. Your only tools are those of Chevron. \
         You cannot run commands. What you propose is shown to the user, who accepts or rejects it; check_proposals says what they decided, \
         so look there before you build on an earlier proposal. Your answers appear in a narrow column beside the page: \
         be brief, write plain sentences and short lists, and do not repeat code that you have proposed.",
        name_of(root)
    )
}

impl Order<'_> {
    pub fn command(&self) -> Command {
        let mut command = Command::new(self.program);
        command.current_dir(self.desk);
        // Chevron may have been started from a terminal in which an agent runs.
        for name in ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SSE_PORT", "CLAUDE_PROJECT_DIR"] {
            command.env_remove(name);
        }
        match self.agent {
            Agent::Claude => {
                let servers = json!({ "mcpServers": { "chevron": { "command": self.chevron, "args": ["mcp", self.root], "env": { TASK: self.token } } } });
                command.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
                // None of its own tools, no other servers, and nobody to ask for more.
                command.args(["--tools", "", "--strict-mcp-config", "--mcp-config", &servers.to_string(), "--allowedTools", "mcp__chevron"]);
                command.args(["--permission-mode", "dontAsk", "--setting-sources", "user", "--disable-slash-commands", "--no-session-persistence"]);
                // The user's settings are there for the account and the model. Hooks in them, or in plugins, are programs
                // that would see what is said here.
                command.args(["--settings", r#"{"disableAllHooks":true}"#]);
                command.args(["--append-system-prompt", &manners(self.root)]);
            }
            Agent::Copilot => {
                command.args(["--acp", "--no-auto-update", "--no-ask-user", "--no-custom-instructions", "--disallow-temp-dir", "--disable-builtin-mcps"]);
                command.args(self.others.iter().filter(|o| *o != HERE).flat_map(|o| ["--disable-mcp-server", o]));
                command.arg(format!("--allow-tool={HERE}"));
                command.args(["shell", "write", "read", "url", "memory"].map(|t| format!("--deny-tool={t}")));
            }
            Agent::Own => {}
        }
        command
    }

    /// How to talk with it.
    pub fn tongue(&self) -> Tongue {
        match self.agent {
            Agent::Claude => Tongue::Claude,
            Agent::Own => Tongue::Own { stop: Arc::default() },
            Agent::Copilot => {
                let env = json!([{ "name": TASK, "value": self.token }]);
                let server = json!({ "name": HERE, "command": self.chevron, "args": ["mcp", self.root], "env": env });
                Tongue::Protocol { opening: json!({ "cwd": self.desk, "mcpServers": [server] }), manners: Some(manners(self.root)), session: None, prompt: None }
            }
        }
    }
}

/// The language of an agent, and where the conversation is.
pub enum Tongue {
    Claude,
    /// The Agent Client Protocol: say hello, open a session, then ask.
    Protocol { opening: Value, manners: Option<String>, session: Option<String>, prompt: Option<u64> },
    /// Chevron's own agent, which looks at this while it works.
    Own { stop: Arc<AtomicBool> },
}

enum News {
    Line(Value),
    /// From Chevron's own agent, which needs no format in between.
    Said(Message),
    /// It is gone, and why it did not even start.
    Ended(Option<String>),
}

/// The process, which is started and stopped away from the window.
#[derive(Default)]
struct Process {
    child: Option<Child>,
    /// The task was closed, maybe before the program was there.
    unwanted: bool,
}

pub struct Worker {
    agent: Agent,
    /// How to start the same program in a terminal. The word “claude” is unknown there if it only came with VS Code.
    program: String,
    tongue: Tongue,
    /// Closing this lets the agent finish.
    out: Option<Sender<String>>,
    news: Receiver<News>,
    process: Arc<Mutex<Process>>,
    errors: Arc<Mutex<String>>,
    /// Questions that wait until the one before is answered.
    queue: VecDeque<String>,
    asking: bool,
    /// The user stopped it, and it has not confirmed that yet.
    stopping: Option<Instant>,
    /// The last thing it said was text, so that the next text needs a gap.
    said: bool,
    /// Its line of its own is broken, and it already said so.
    slow: bool,
    /// Why its models are out of reach. It says so before the question ends.
    refused: Option<String>,
    next: u64,
    ended: bool,
    /// Since when it has nothing to do.
    pub idle: Instant,
    /// How it reaches a project on a server.
    pub door: Option<Door>,
    /// Where its models are, if that is not the user's own account.
    pub foundry: Option<Foundry>,
    /// The model of Chevron's own agent.
    pub model: Option<Model>,
    /// The next question is for a plan.
    pub plan: bool,
}

/// Says that the agent is gone, also if its thread fell over.
struct Farewell<F: Fn()>(Sender<News>, F);

impl<F: Fn()> Drop for Farewell<F> {
    fn drop(&mut self) {
        _ = self.0.send(News::Ended(None));
        (self.1)();
    }
}

fn hold<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// Read lines of JSON until there are no more. Programs sometimes print something else in between.
fn listen(output: impl Read, tell: &Sender<News>, wake: &impl Fn()) {
    for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
        if let Ok(message) = serde_json::from_slice(&line) {
            if tell.send(News::Line(message)).is_err() {
                return;
            }
            wake();
        }
    }
}

fn collect(errors: impl Read, kept: &Mutex<String>) {
    for line in BufReader::new(errors).split(b'\n').map_while(Result::ok) {
        let mut kept = hold(kept);
        // Only the end matters, if something goes wrong.
        if kept.len() > 4_000 {
            let from = kept.floor_char_boundary(2_000);
            kept.drain(..from);
        }
        kept.push_str(String::from_utf8_lossy(&line).trim_end());
        kept.push('\n');
    }
}

fn speak(mut input: impl Write, queue: &Receiver<String>) {
    while let Ok(line) = queue.recv() {
        if writeln!(input, "{line}").and_then(|()| input.flush()).is_err() {
            break;
        }
    }
}

/// A path as people type it in a terminal.
fn typed(path: &str) -> String {
    if path.contains(' ') { format!("\"{path}\"") } else { path.to_owned() }
}

impl Worker {
    /// Start the program. This returns at once, as starting can take a moment.
    pub fn start(mut command: Command, agent: Agent, tongue: Tongue, wake: impl Fn() + Send + Clone + 'static) -> Self {
        let (out, queue) = channel();
        let (tell, news) = channel();
        let mut worker = Self::new(agent, tongue, out, news);
        worker.program = typed(&command.get_program().to_string_lossy());
        let (process, errors) = (worker.process.clone(), worker.errors.clone());
        thread::spawn(move || {
            let mut child = match hidden(&mut command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
                Ok(child) => child,
                Err(e) => {
                    _ = tell.send(News::Ended(Some(e.to_string())));
                    return wake();
                }
            };
            let (input, output, complaints) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
            {
                let mut process = hold(&process);
                if process.unwanted {
                    _ = child.kill();
                    _ = child.wait();
                    return;
                }
                process.child = Some(child);
            }
            thread::spawn(move || {
                let reader = thread::spawn(move || complaints.into_iter().for_each(|c| collect(c, &errors)));
                output.into_iter().for_each(|o| listen(o, &tell, &wake));
                // Its last words may say why it ended.
                let start = Instant::now();
                while !reader.is_finished() && start.elapsed() < Duration::from_secs(1) {
                    thread::sleep(Duration::from_millis(5));
                }
                _ = tell.send(News::Ended(None));
                wake();
            });
            input.into_iter().for_each(|i| speak(i, &queue));
        });
        worker
    }

    /// Let Chevron's own agent work on a thread of the window. `live` gets the questions, a sign to stop, and a way to answer.
    pub fn inside(live: impl FnOnce(&Receiver<String>, Arc<AtomicBool>, &dyn Fn(Message)) + Send + 'static, wake: impl Fn() + Send + 'static) -> Self {
        let (out, questions) = channel();
        let (tell, news) = channel();
        let stop: Arc<AtomicBool> = Arc::default();
        let worker = Self::new(Agent::Own, Tongue::Own { stop: stop.clone() }, out, news);
        thread::spawn(move || {
            let end = Farewell(tell, wake);
            live(&questions, stop, &|message| {
                _ = end.0.send(News::Said(message));
                (end.1)();
            });
        });
        worker
    }

    /// Talk with something that is there already.
    #[cfg(any(test, feature = "shot"))]
    pub fn connect(input: impl Write + Send + 'static, output: impl Read + Send + 'static, agent: Agent, tongue: Tongue, wake: impl Fn() + Send + 'static) -> Self {
        let (out, queue) = channel();
        let (tell, news) = channel();
        thread::spawn(move || speak(input, &queue));
        thread::spawn(move || {
            listen(output, &tell, &wake);
            _ = tell.send(News::Ended(None));
            wake();
        });
        Self::new(agent, tongue, out, news)
    }

    fn new(agent: Agent, tongue: Tongue, out: Sender<String>, news: Receiver<News>) -> Self {
        let hello = matches!(tongue, Tongue::Protocol { .. });
        let worker = Self {
            agent,
            program: match agent { Agent::Claude => "claude", Agent::Copilot => "copilot", Agent::Own => "chevron" }.into(),
            tongue,
            out: Some(out),
            news,
            process: Arc::default(),
            errors: Arc::default(),
            queue: VecDeque::new(),
            asking: false,
            stopping: None,
            said: false,
            slow: false,
            refused: None,
            next: 2,
            ended: false,
            idle: Instant::now(),
            door: None,
            foundry: None,
            model: None,
            plan: false,
        };
        if hello {
            let client = json!({ "name": "chevron", "title": "Chevron", "version": env!("CARGO_PKG_VERSION") });
            // It gets no files and no commands from the window either. Everything goes through the server.
            let able = json!({ "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false });
            worker.request(0, "initialize", json!({ "protocolVersion": 1, "clientCapabilities": able, "clientInfo": client }));
        }
        worker
    }

    fn send(&self, message: &Value) {
        if let Some(out) = &self.out {
            _ = out.send(message.to_string());
        }
    }

    fn request(&self, id: u64, method: &str, params: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }

    pub fn agent(&self) -> Agent {
        self.agent
    }

    pub fn has_ended(&self) -> bool {
        self.ended
    }

    pub fn is_busy(&self) -> bool {
        self.asking || !self.queue.is_empty() || self.stopping.is_some()
    }

    pub fn ask(&mut self, text: String) {
        self.queue.push_back(text);
        self.go_on();
    }

    /// Ask the next question, if it can listen now.
    fn go_on(&mut self) {
        if self.asking || self.stopping.is_some() || self.ended {
            return;
        }
        let number = self.next;
        let message = match &mut self.tongue {
            Tongue::Protocol { session: None, .. } => return,
            Tongue::Own { stop } => {
                let Some(text) = self.queue.pop_front() else { return };
                stop.store(false, Ordering::Relaxed);
                json!(Question { text, plan: self.plan })
            }
            Tongue::Claude => {
                let Some(text) = self.queue.pop_front() else { return };
                json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": text }] } })
            }
            Tongue::Protocol { session: Some(session), manners, prompt, .. } => {
                let Some(text) = self.queue.pop_front() else { return };
                let parts: Vec<Value> = manners.take().into_iter().chain([text]).map(|t| json!({ "type": "text", "text": t })).collect();
                *prompt = Some(number);
                json!({ "jsonrpc": "2.0", "id": number, "method": "session/prompt", "params": { "sessionId": session, "prompt": parts } })
            }
        };
        self.next += 1;
        (self.asking, self.said, self.slow) = (true, false, false);
        self.send(&message);
    }

    /// Stop what it does now, and forget what else was asked. It can be asked something new afterwards.
    pub fn stop(&mut self) {
        self.queue.clear();
        if !self.asking || self.stopping.is_some() {
            return;
        }
        self.stopping = Some(Instant::now());
        match &self.tongue {
            Tongue::Claude => self.send(&json!({ "type": "control_request", "request_id": format!("stop-{}", self.next), "request": { "subtype": "interrupt" } })),
            Tongue::Protocol { session, .. } => self.send(&json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session } })),
            Tongue::Own { stop } => stop.store(true, Ordering::Relaxed),
        }
    }

    /// What it has said and done since the last time.
    pub fn poll(&mut self) -> Vec<Message> {
        let mut out = Vec::new();
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Line(message) => match self.tongue {
                    Tongue::Claude => self.hear_claude(&message, &mut out),
                    Tongue::Protocol { .. } => self.hear_protocol(&message, &mut out),
                    Tongue::Own { .. } => {}
                },
                News::Said(Message::Say(text)) => self.say(&text, &mut out),
                News::Said(Message::Step(text)) => self.step(text, &mut out),
                News::Said(Message::Steps(steps)) => {
                    if self.stopping.is_none() && self.asking {
                        self.said = false;
                        out.push(Message::Steps(steps));
                    }
                }
                News::Said(Message::Done) => self.finish(None, &mut out),
                News::Said(Message::Failed(why)) => self.finish(Some(why), &mut out),
                News::Ended(why) => {
                    let wanted = self.is_busy() && self.stopping.is_none();
                    self.ended = true;
                    self.finish(None, &mut Vec::new());
                    if wanted {
                        out.push(Message::Failed(self.last_words(why)));
                    }
                    self.queue.clear();
                }
            }
        }
        if self.stopping.is_some_and(|since| since.elapsed() > PATIENCE) {
            // It does not listen. A new one starts with the next question.
            self.ended = true;
            self.stopping = None;
            self.asking = false;
            self.close(Duration::ZERO);
        }
        out
    }

    /// Whether to look again soon, although nothing may arrive.
    pub fn is_stopping(&self) -> bool {
        self.stopping.is_some()
    }

    fn last_words(&self, why: Option<String>) -> String {
        let name = self.agent.name();
        if let Some(why) = why {
            return format!("{name} could not be started: {why}");
        }
        let errors = hold(&self.errors);
        let line = errors.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        match line {
            "" => format!("{name} ended without saying why. Ask again to start it anew."),
            line => self.reason(line),
        }
    }

    /// An error in words that help.
    fn reason(&self, said: &str) -> String {
        let said: String = said.trim().chars().take(600).collect();
        if let Some(foundry) = &self.foundry {
            return foundry.explain(self.agent, &said).unwrap_or_else(|| format!("{} says: {said}", self.agent.name()));
        }
        let low = said.to_lowercase();
        let signed_out = ["not logged in", "/login", "authentication required", "not authenticated", "not signed in", "invalid api key", "oauth token", "oauth session", "failed to authenticate"];
        if signed_out.iter().any(|w| low.contains(w)) {
            return match self.agent {
                Agent::Claude => format!("Claude Code is not signed in, or its sign-in has ended. Run this in a terminal, and ask again:\n\n{} auth login", self.program),
                Agent::Own => said,
                Agent::Copilot => "GitHub Copilot is not signed in. Run “copilot login” in a terminal and ask again. If your organisation has an address of its own at ghe.com, add --host and that address.".into(),
            };
        }
        format!("{} says: {said}", self.agent.name())
    }

    /// The question is answered, or it failed. The next one follows.
    fn finish(&mut self, failed: Option<String>, out: &mut Vec<Message>) {
        self.idle = Instant::now();
        self.asking = false;
        let stopped = self.stopping.take().is_some();
        if let Some(why) = failed.filter(|_| !stopped) {
            self.queue.clear();
            out.push(Message::Failed(why));
        } else if !stopped && self.queue.is_empty() {
            out.push(Message::Done);
        }
        self.go_on();
    }

    fn say(&mut self, text: &str, out: &mut Vec<Message>) {
        if self.stopping.is_none() && self.asking && !text.is_empty() {
            self.said = true;
            out.push(Message::Say(text.to_owned()));
        }
    }

    /// Another text begins right after one, with nothing done in between.
    fn gap(&mut self, out: &mut Vec<Message>) {
        if self.said {
            self.say("\n\n", out);
        }
    }

    fn step(&mut self, text: String, out: &mut Vec<Message>) {
        if self.stopping.is_none() && self.asking {
            self.said = false;
            out.push(Message::Step(text));
        }
    }

    fn wait_for_service(&mut self, out: &mut Vec<Message>) {
        if !std::mem::replace(&mut self.slow, true) {
            self.step("The service does not answer. Trying again.".into(), out);
        }
    }

    // ---- Claude Code

    fn hear_claude(&mut self, m: &Value, out: &mut Vec<Message>) {
        // Helpers of the agent do not talk to the user.
        if m["parent_tool_use_id"].is_string() {
            return;
        }
        match (m["type"].as_str().unwrap_or(""), m["subtype"].as_str().unwrap_or("")) {
            ("system", "init") => {
                let server = m["mcp_servers"].as_array().into_iter().flatten().find(|s| s["name"] == "chevron");
                if server.is_none_or(|s| s["status"] == "failed") {
                    self.step("Chevron's tools did not start, so it cannot see the project".into(), out);
                }
            }
            // Nobody lets it in the next time either, and it would go on trying for minutes.
            ("system", "api_retry") if self.asking && self.foundry.is_some() && (matches!(m["error_status"].as_u64(), Some(401 | 403)) || m["error"] == "authentication_failed") => {
                let why = self.reason(&format!("Not let in ({})", m["error_status"].as_u64().unwrap_or(401)));
                self.finish(Some(why), out);
                self.ended = true;
                self.close(Duration::ZERO);
            }
            ("system", "api_retry") => self.wait_for_service(out),
            ("stream_event", _) => {
                let event = &m["event"];
                match event["type"].as_str().unwrap_or("") {
                    "content_block_start" if event["content_block"]["type"] == "text" => self.gap(out),
                    "content_block_delta" if event["delta"]["type"] == "text_delta" => self.say(event["delta"]["text"].as_str().unwrap_or(""), out),
                    _ => {}
                }
            }
            ("assistant", _) => {
                for part in m["message"]["content"].as_array().into_iter().flatten().filter(|p| p["type"] == "tool_use") {
                    self.step(deed(part["name"].as_str().unwrap_or(""), &part["input"]), out);
                }
            }
            ("user", _) => {
                for part in m["message"]["content"].as_array().into_iter().flatten().filter(|p| p["type"] == "tool_result" && p["is_error"] == true) {
                    self.step(trouble(&part["content"]), out);
                }
            }
            ("result", kind) => {
                let failed = m["is_error"] == true || kind.starts_with("error");
                let said = m["result"].as_str().filter(|r| !r.trim().is_empty()).map(str::to_owned);
                let said = said.or_else(|| m["errors"].as_array().map(|e| e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).filter(|e| !e.is_empty()));
                let why = failed.then(|| match said {
                    Some(said) => self.reason(&said),
                    None if kind == "error_max_turns" => "It stopped, because this took too many steps.".into(),
                    None => format!("{} stopped without saying why.", self.agent.name()),
                });
                self.finish(why, out);
            }
            // It wants something that only a window of its own could give.
            ("control_request", _) => {
                let answer = json!({ "behavior": "deny", "message": "Only the tools of Chevron can be used here." });
                self.send(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": m["request_id"], "response": answer } }));
            }
            _ => {}
        }
    }

    // ---- The Agent Client Protocol

    fn hear_protocol(&mut self, m: &Value, out: &mut Vec<Message>) {
        let Some(method) = m["method"].as_str() else { return self.hear_answer(m, out) };
        let update = &m["params"]["update"];
        match (method, update["sessionUpdate"].as_str().unwrap_or("")) {
            ("session/update", "agent_message_chunk") => {
                let text = update["content"]["text"].as_str().unwrap_or("");
                // It talks about its connection as if that were a part of the answer.
                let refused = text.strip_prefix("Error: ").filter(|_| !self.said).and_then(|said| self.foundry.as_ref()?.explain(self.agent, said));
                match refused {
                    Some(why) => self.refused = Some(why),
                    None if text.starts_with("Info: Request failed") => self.wait_for_service(out),
                    None => self.say(text, out),
                }
            }
            ("session/update", "tool_call") => {
                let title = update["title"].as_str().unwrap_or("");
                self.step(deed(title, &update["rawInput"]), out);
            }
            ("session/update", "tool_call_update") if update["status"] == "failed" => {
                let content = update["content"].as_array().into_iter().flatten().map(|c| c["content"].clone()).collect();
                self.step(trouble(&content), out);
            }
            ("session/request_permission", _) => {
                let call = &m["params"]["toolCall"];
                let title = call["title"].as_str().unwrap_or("something");
                let own = is_own(title) && self.stopping.is_none();
                let option = |kind: &str| m["params"]["options"].as_array().into_iter().flatten().find(|o| o["kind"] == kind).map(|o| o["optionId"].clone());
                let outcome = match option(if own { "allow_once" } else { "reject_once" }) {
                    Some(id) if self.stopping.is_none() => json!({ "outcome": "selected", "optionId": id }),
                    _ => json!({ "outcome": "cancelled" }),
                };
                self.send(&json!({ "jsonrpc": "2.0", "id": m["id"], "result": { "outcome": outcome } }));
                if !own {
                    self.step(format!("Was not allowed: {}", title.chars().take(120).collect::<String>()), out);
                }
            }
            _ if !m["id"].is_null() => self.send(&json!({ "jsonrpc": "2.0", "id": m["id"], "error": { "code": -32601, "message": "Not available here" } })),
            _ => {}
        }
    }

    fn hear_answer(&mut self, m: &Value, out: &mut Vec<Message>) {
        let error = m["error"].is_object().then(|| {
            let detail = m["error"]["data"]["details"].as_str().or(m["error"]["data"]["message"].as_str()).unwrap_or("");
            let said = format!("{} {detail}", m["error"]["message"].as_str().unwrap_or("Something went wrong"));
            if m["error"]["code"] == -32000 { self.reason("Authentication required") } else { self.reason(&said) }
        });
        let Tongue::Protocol { opening, session, prompt, .. } = &mut self.tongue else { return };
        match m["id"].as_u64() {
            Some(0) if error.is_none() => {
                let opening = opening.take();
                self.request(1, "session/new", opening);
            }
            Some(1) if error.is_none() => {
                *session = Some(m["result"]["sessionId"].as_str().unwrap_or("").to_owned());
                self.go_on();
            }
            // It said no before the first question. Another one starts with the next question.
            Some(0 | 1) => {
                self.asking = true;
                self.finish(error, out);
                self.ended = true;
                self.close(Duration::ZERO);
            }
            id if id.is_some() && id == *prompt => {
                *prompt = None;
                let why = error.or(self.refused.take()).or_else(|| match m["result"]["stopReason"].as_str().unwrap_or("") {
                    "max_tokens" => Some("It stopped, because the answer got too long.".into()),
                    "max_turn_requests" => Some("It stopped, because this took too many steps.".into()),
                    "refusal" => Some(format!("{} refused to go on with this.", self.agent.name())),
                    _ => None,
                });
                self.finish(why, out);
            }
            _ => {}
        }
    }

    // ---- The end

    /// Let it finish by itself, but not for longer than this.
    fn close(&mut self, patience: Duration) {
        self.out = None;
        if let Tongue::Own { stop } = &self.tongue {
            stop.store(true, Ordering::Relaxed);
        }
        let mut process = hold(&self.process);
        process.unwanted = true;
        if let Some(mut child) = process.child.take() {
            if patience.is_zero() {
                _ = child.kill();
            }
            thread::spawn(move || {
                let start = Instant::now();
                while child.try_wait().is_ok_and(|s| s.is_none()) {
                    if start.elapsed() >= patience {
                        _ = child.kill();
                        _ = child.wait();
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            });
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // It must not go on working when nobody sees it any more.
        self.close(if self.is_busy() { Duration::ZERO } else { FAREWELL });
    }
}

/// The tools of Chevron, longest name first where one is part of another.
const TOOLS: [&str; 16] = [
    "how_to_use_chevron", "check_maps", "check_proposals", "check_guide", "propose_edit", "propose_file", "propose_note", "propose_plan", "search_memory", "search_files", "read_memory", "read_board", "read_file", "list_files", "update_task", "take_task",
];

/// Agents write the name of a tool in their own way, together with the server's.
fn own_tool(title: &str) -> Option<&'static str> {
    TOOLS.into_iter().find(|t| title.strip_suffix(t).is_some_and(|start| start.is_empty() || start.contains("chevron")))
}

/// Whether this is surely one of Chevron's tools. Another server may have one with the same name.
fn is_own(title: &str) -> bool {
    own_tool(title).is_some_and(|t| title != t)
}

/// What an agent does with a tool, for the user.
pub fn deed(title: &str, input: &Value) -> String {
    let get = |key: &str| input[key].as_str().map(|t| t.chars().filter(|c| !c.is_control()).take(100).collect::<String>()).filter(|t| !t.is_empty());
    let with = |key: &str, with: &dyn Fn(String) -> String, without: &str| get(key).map_or(without.to_owned(), with);
    match own_tool(title) {
        Some("list_files") => with("folder", &|f| format!("Looked at the files in {f}"), "Looked at the list of files"),
        Some("read_file") => with("path", &|p| format!("Read {p}"), "Read a file"),
        Some("search_files") => with("text", &|t| format!("Searched the files for “{t}”"), "Searched the files"),
        Some("search_memory") => with("question", &|q| format!("Searched Memory Alpha for “{q}”"), "Searched Memory Alpha"),
        Some("read_memory") => with("name", &|n| format!("Read {n} in Memory Alpha"), "Read a file in Memory Alpha"),
        Some("propose_edit" | "propose_file") => with("path", &|p| format!("Proposed a change to {p}"), "Proposed a change"),
        Some("propose_note") => with("title", &|t| format!("Proposed a note: {t}"), "Proposed a note"),
        Some("propose_plan") => "Proposed something for the plan".into(),
        Some("read_board") => with("item", &|i| format!("Looked at {i} on the board"), "Looked at the board"),
        Some("take_task") => with("task", &|t| format!("Took {t} from the board"), "Took a task from the board"),
        Some("update_task") => with("task", &|t| format!("Said how {t} is going"), "Said how the task is going"),
        Some("check_proposals") => "Looked at what you decided".into(),
        Some("check_maps") => "Looked at what is wrong with the maps".into(),
        Some("check_guide") => "Checked the README and the user guide".into(),
        Some("how_to_use_chevron") => with("question", &|q| format!("Looked up “{q}” in Chevron's guide"), "Looked at Chevron's guide"),
        _ if title.trim().is_empty() => "Used a tool".into(),
        _ => title.chars().filter(|c| !c.is_control()).take(120).collect(),
    }
}

/// Why a tool did not do what the agent wanted.
pub fn trouble(content: &Value) -> String {
    let text = match content {
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(" "),
        Value::String(text) => text.clone(),
        _ => String::new(),
    };
    let text = text.replace("<tool_use_error>", "").replace("</tool_use_error>", "");
    let line: String = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(240).collect();
    if line.is_empty() { "That did not work".into() } else { format!("That did not work: {line}") }
}

#[cfg(any(test, feature = "shot"))]
pub mod pretend {
    use super::*;
    use std::io::pipe;

    /// Something that behaves like an agent. It gets every line, and answers by calling the function.
    pub fn agent(agent: Agent, wake: impl Fn() + Send + 'static, mut act: impl FnMut(&Value, &mut dyn FnMut(Value)) -> bool + Send + 'static) -> Worker {
        let (requests, input) = pipe().expect("a pipe");
        let (output, mut replies) = pipe().expect("a pipe");
        thread::spawn(move || {
            for line in BufReader::new(requests).lines().map_while(Result::ok) {
                let message: Value = serde_json::from_str(&line).expect("every line is JSON");
                let mut say = |v: Value| _ = writeln!(replies, "{v}");
                if !act(&message, &mut say) {
                    break;
                }
            }
        });
        let order = Order { agent, program: Path::new("program"), desk: Path::new("desk"), chevron: Path::new("chevron"), root: "Flu", token: "7", others: &[] };
        Worker::connect(input, output, agent, order.tongue(), wake)
    }

    /// The text of a question to Claude Code.
    pub fn question(m: &Value) -> Option<&str> {
        m["message"]["content"][0]["text"].as_str()
    }

    pub fn text(text: &str) -> Value {
        json!({ "type": "stream_event", "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": text } } })
    }

    pub fn tool(name: &str, input: Value) -> Value {
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "t", "name": format!("mcp__chevron__{name}"), "input": input }] } })
    }

    pub fn done() -> Value {
        json!({ "type": "result", "subtype": "success", "is_error": false, "result": "" })
    }
}

#[cfg(test)]
mod tests {
    use super::pretend::{done, question, text, tool};
    use super::*;

    /// Everything until it has nothing more to do, in short.
    fn hear(worker: &mut Worker) -> Vec<String> {
        let start = Instant::now();
        let mut out = Vec::new();
        loop {
            for m in worker.poll() {
                out.push(match m {
                    Message::Say(t) => format!("say {t}"),
                    Message::Step(t) => format!("step {t}"),
                    Message::Steps(all) => format!("steps {}", all.len()),
                    Message::Done => "done".into(),
                    Message::Failed(t) => format!("failed {t}"),
                });
            }
            if !worker.is_busy() || worker.has_ended() {
                return out;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{out:?}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn args(agent: Agent) -> Vec<String> {
        let order = Order { agent, program: Path::new("program"), desk: Path::new("desk"), chevron: Path::new("C:/my apps/chevron.exe"), root: "C:/Flu Watch", token: "abc", others: &["chevron".into(), "jira".into()] };
        order.command().get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn agents_get_no_tools_but_those_of_chevron() {
        let claude = args(Agent::Claude);
        let after = |name: &str| claude[claude.iter().position(|a| a == name).unwrap() + 1].clone();
        assert_eq!((after("--tools"), after("--allowedTools"), after("--permission-mode")), (String::new(), "mcp__chevron".into(), "dontAsk".into()));
        assert!(claude.contains(&"--strict-mcp-config".into()));
        assert_eq!(serde_json::from_str::<Value>(&after("--settings")).unwrap(), json!({ "disableAllHooks": true }));
        let servers: Value = serde_json::from_str(&after("--mcp-config")).unwrap();
        assert_eq!(servers["mcpServers"]["chevron"], json!({ "command": "C:/my apps/chevron.exe", "args": ["mcp", "C:/Flu Watch"], "env": { "CHEVRON_TASK": "abc" } }));
        let copilot = args(Agent::Copilot);
        for word in ["--allow-tool=chevron-window", "--deny-tool=shell", "--deny-tool=write", "--deny-tool=read", "--deny-tool=url", "--deny-tool=memory", "--disable-builtin-mcps"] {
            assert!(copilot.contains(&word.into()), "{word}: {copilot:?}");
        }
        assert!(copilot.windows(2).any(|w| w == ["--disable-mcp-server", "jira"]) && !copilot.iter().any(|a| a.contains("allow-all") || a == "--yolo"));
    }

    #[test]
    fn claude_answers_in_pieces_and_says_what_it_does() {
        let mut worker = pretend::agent(Agent::Claude, || {}, |m, say| {
            let asked = question(m).unwrap().to_owned();
            say(json!({ "type": "system", "subtype": "init", "mcp_servers": [{ "name": "chevron", "status": "connected" }] }));
            say(json!({ "type": "stream_event", "event": { "type": "content_block_start", "content_block": { "type": "text" } } }));
            say(text("I'll "));
            say(text("look."));
            say(json!({ "type": "stream_event", "parent_tool_use_id": "x", "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": "a helper" } } }));
            say(tool("read_file", json!({ "path": "R/load.R" })));
            say(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "is_error": true, "content": [{ "type": "text", "text": "No such file.\nmore" }] }] } }));
            say(json!({ "type": "stream_event", "event": { "type": "content_block_start", "content_block": { "type": "text" } } }));
            say(text(&asked));
            say(json!({ "type": "stream_event", "event": { "type": "content_block_start", "content_block": { "type": "text" } } }));
            say(text("Bye"));
            say(done());
            true
        });
        worker.ask("One".into());
        worker.ask("Two".into());
        let one = |t: &str| ["say I'll ", "say look.", "step Read R/load.R", "step That did not work: No such file.", t, "say \n\n", "say Bye"].map(str::to_owned).to_vec();
        assert_eq!(hear(&mut worker), [one("say One"), one("say Two"), vec!["done".into()]].concat(), "the second question waits for the first answer");
    }

    /// The words are those of the real programs, see `real`.
    #[test]
    fn an_agent_that_foundry_refuses_says_so_at_once() {
        let foundry = Foundry { resource: "flu-models".into(), claude: "flu-claude".into(), copilot: "flu-gpt".into(), ..Default::default() };
        let retry = |status: u64| json!({ "type": "system", "subtype": "api_retry", "attempt": 1, "max_retries": 10, "error_status": status });
        let mut claude = pretend::agent(Agent::Claude, || {}, move |_, say| {
            say(retry(529));
            say(retry(529));
            say(retry(401));
            say(retry(401));
            true
        });
        claude.foundry = Some(foundry.clone());
        claude.ask("Hello".into());
        let heard = hear(&mut claude);
        assert_eq!(heard[0], "step The service does not answer. Trying again.");
        assert!(heard.len() == 2 && heard[1].starts_with("failed flu-models did not let Claude Code in. Look at the key"), "{heard:?}");
        assert!(claude.has_ended(), "the next question starts it again, maybe with another key");

        let mut copilot = pretend::agent(Agent::Copilot, || {}, |m, say| {
            let update = |text: &str| json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } } } });
            let answer = |result: Value| json!({ "jsonrpc": "2.0", "id": m["id"], "result": result });
            match m["method"].as_str() {
                Some("initialize") => say(answer(json!({ "protocolVersion": 1 }))),
                Some("session/new") => say(answer(json!({ "sessionId": "s" }))),
                _ => {
                    say(update("Info: Request failed due to a transient API error. Retrying..."));
                    say(update("Info: Request failed due to a transient API error. Retrying..."));
                    say(update("Error: Authentication failed with provider at https://flu-models.openai.azure.com (HTTP 401).\n  Check your COPILOT_PROVIDER_API_KEY."));
                    say(answer(json!({ "stopReason": "end_turn" })));
                }
            }
            true
        });
        copilot.foundry = Some(foundry);
        copilot.ask("Hello".into());
        let heard = hear(&mut copilot);
        assert_eq!(heard[0], "step The service does not answer. Trying again.");
        assert!(heard.len() == 2 && heard[1].starts_with("failed flu-models did not let GitHub Copilot in. Look at the key"), "{heard:?}");
    }

    #[test]
    fn stopping_is_quiet_and_the_next_question_is_answered() {
        let mut worker = pretend::agent(Agent::Claude, || {}, |m, say| {
            match question(m) {
                Some("long") => say(text("I will take ")),
                Some(other) => {
                    say(text(other));
                    say(done());
                }
                None => {
                    assert_eq!(m["request"]["subtype"], "interrupt");
                    say(text("very long"));
                    say(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true }));
                }
            }
            true
        });
        worker.ask("long".into());
        let start = Instant::now();
        while worker.poll().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(20));
        }
        worker.ask("dropped".into());
        worker.stop();
        worker.ask("next".into());
        assert_eq!(hear(&mut worker), ["say next", "done"]);
    }

    #[test]
    fn what_goes_wrong_is_explained() {
        let answer = |result: Value| {
            let mut worker = pretend::agent(Agent::Claude, || {}, move |_, say| {
                say(result.clone());
                true
            });
            worker.ask("Hello".into());
            hear(&mut worker)
        };
        let failed = |text: &str| json!({ "type": "result", "subtype": "success", "is_error": true, "result": text });
        for text in ["Not logged in · Please run /login", "Failed to authenticate: OAuth session expired and could not be refreshed"] {
            assert_eq!(answer(failed(text)), ["failed Claude Code is not signed in, or its sign-in has ended. Run this in a terminal, and ask again:\n\nclaude auth login"]);
        }
        assert_eq!((typed("/bin/claude"), typed("/My Apps/claude")), ("/bin/claude".into(), "\"/My Apps/claude\"".into()));
        assert_eq!(answer(failed("Usage limit reached")), ["failed Claude Code says: Usage limit reached"]);
        assert_eq!(answer(json!({ "type": "result", "subtype": "error_max_turns" })), ["failed It stopped, because this took too many steps."]);
        // It goes away in the middle of an answer.
        let mut worker = pretend::agent(Agent::Claude, || {}, |_, _| false);
        worker.ask("Hello".into());
        assert_eq!(hear(&mut worker), ["failed Claude Code ended without saying why. Ask again to start it anew."]);
        assert!(worker.has_ended());
        // It cannot even be started.
        let nothing = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let mut worker = Worker::start(Command::new(nothing), Agent::Copilot, Tongue::Claude, || {});
        worker.ask("Hello".into());
        assert!(hear(&mut worker)[0].starts_with("failed GitHub Copilot could not be started: "));
    }

    /// Plays the part of an agent that speaks the Agent Client Protocol.
    fn copilot(m: &Value, say: &mut dyn FnMut(Value)) -> bool {
        let update = |u: Value| json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": u } });
        let reply = |r: Value| json!({ "jsonrpc": "2.0", "id": m["id"], "result": r });
        match m["method"].as_str() {
            Some("initialize") => {
                assert_eq!(m["params"]["clientCapabilities"], json!({ "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false }));
                say(reply(json!({ "protocolVersion": 1, "agentCapabilities": {} })));
            }
            Some("session/new") => {
                assert_eq!(m["params"]["mcpServers"], json!([{ "name": "chevron-window", "command": "chevron", "args": ["mcp", "Flu"], "env": [{ "name": "CHEVRON_TASK", "value": "7" }] }]));
                say(reply(json!({ "sessionId": "s1" })));
            }
            Some("session/prompt") => {
                let parts = m["params"]["prompt"].as_array().unwrap();
                say(update(json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Hm" } })));
                say(update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": format!("{} parts", parts.len()) } })));
                if parts.last().unwrap()["text"] == "wait" {
                    return true;
                }
                say(update(json!({ "sessionUpdate": "tool_call", "toolCallId": "1", "title": "chevron-window-search_files", "rawInput": { "text": "plot" } })));
                let options = json!([{ "optionId": "yes", "kind": "allow_once" }, { "optionId": "always", "kind": "allow_always" }, { "optionId": "no", "kind": "reject_once" }]);
                for (id, title) in [(70, "chevron-window-search_files"), (71, "Remove everything")] {
                    say(json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": { "sessionId": "s1", "toolCall": { "title": title }, "options": options } }));
                }
                say(json!({ "jsonrpc": "2.0", "id": 72, "method": "terminal/create", "params": {} }));
                say(json!({ "jsonrpc": "2.0", "id": m["id"], "result": { "stopReason": "end_turn" } }));
            }
            Some("session/cancel") => say(json!({ "jsonrpc": "2.0", "id": 2, "result": { "stopReason": "cancelled" } })),
            None => match m["id"].as_u64().unwrap() {
                70 => assert_eq!(m["result"]["outcome"], json!({ "outcome": "selected", "optionId": "yes" })),
                71 => assert_eq!(m["result"]["outcome"], json!({ "outcome": "selected", "optionId": "no" })),
                72 => assert_eq!(m["error"]["code"], -32601),
                other => panic!("{other}"),
            },
            Some(other) => panic!("{other}"),
        }
        true
    }

    #[test]
    fn copilot_is_let_do_nothing_but_use_chevron() {
        let mut worker = pretend::agent(Agent::Copilot, || {}, copilot);
        worker.ask("Hello".into());
        assert_eq!(hear(&mut worker), ["say 2 parts", "step Searched the files for “plot”", "step Was not allowed: Remove everything", "done"]);
        worker.ask("Again".into());
        assert_eq!(hear(&mut worker)[0], "say 1 parts", "manners are only explained once");
        assert!(!worker.has_ended(), "it was happy with every answer");
    }

    #[test]
    fn copilot_can_be_stopped() {
        let mut worker = pretend::agent(Agent::Copilot, || {}, copilot);
        worker.ask("wait".into());
        let start = Instant::now();
        while worker.poll().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(20));
        }
        worker.stop();
        assert!(hear(&mut worker).is_empty());
        worker.ask("Hello".into());
        assert_eq!(hear(&mut worker).last().unwrap(), "done");
    }

    #[test]
    fn copilot_without_an_account_says_what_to_do() {
        let mut worker = pretend::agent(Agent::Copilot, || {}, |m, say| {
            say(match m["method"].as_str() {
                Some("initialize") => json!({ "jsonrpc": "2.0", "id": 0, "result": { "protocolVersion": 1 } }),
                _ => json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32000, "message": "Authentication required" } }),
            });
            true
        });
        worker.ask("Hello".into());
        assert_eq!(hear(&mut worker), ["failed GitHub Copilot is not signed in. Run “copilot login” in a terminal and ask again. If your organisation has an address of its own at ghe.com, add --host and that address."]);
        assert!(worker.has_ended());
    }

    #[test]
    fn names_of_tools_are_recognised_in_every_spelling() {
        let path = json!({ "path": "a.R" });
        for title in ["mcp__chevron__read_file", "chevron-window-read_file", "chevron-window/read_file", "read_file"] {
            assert_eq!(deed(title, &path), "Read a.R", "{title}");
        }
        assert_eq!(deed("Run read_file", &path), "Run read_file");
        assert_eq!(deed("", &Value::Null), "Used a tool");
        assert!(is_own("chevron-window-read_file") && !is_own("read_file") && !is_own("other-read_file") && !is_own("rm chevron"));
        assert_eq!(trouble(&json!("<tool_use_error>No\n</tool_use_error>")), "That did not work: No");
    }
}

/// Checks with the programs that are installed here. They get settings of their own in `target/agents`, no account,
/// and no way to reach a service, so nothing is asked or paid for. Build Chevron first: `cargo build`.
#[cfg(test)]
mod real {
    use super::*;
    use crate::connect::Computer;
    use std::path::PathBuf;

    struct Place {
        desk: PathBuf,
        root: PathBuf,
        own: PathBuf,
        chevron: PathBuf,
    }

    fn place(name: &str) -> Place {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let folder = target.join("agents").join("window").join(name);
        let place = Place { desk: folder.join("desk"), root: folder.join("Flu Watch"), own: folder.join("own"), chevron: target.join("debug").join(if cfg!(windows) { "chevron.exe" } else { "chevron" }) };
        for part in [&place.desk, &place.root, &place.own] {
            std::fs::create_dir_all(part).unwrap();
        }
        std::fs::write(place.root.join("load.R"), "plot(1)\n").unwrap();
        assert!(place.chevron.exists(), "build Chevron first: cargo build");
        place
    }

    /// The command as the window runs it, but without the user's settings and accounts.
    fn alone(agent: Agent, place: &Place) -> Option<Command> {
        let program = Computer::this().unwrap().program(agent.client()?)?;
        println!("{}", program.display());
        let order = Order { agent, program: &program, desk: &place.desk, chevron: &place.chevron, root: &place.root.to_string_lossy(), token: "test", others: &[] };
        let mut command = order.command();
        for (name, _) in std::env::vars_os() {
            let upper = name.to_string_lossy().to_uppercase();
            if ["ANTHROPIC", "CLAUDE", "COPILOT", "GH_", "GITHUB", "AWS", "GOOGLE", "OPENAI"].iter().any(|start| upper.starts_with(start)) {
                command.env_remove(name);
            }
        }
        command.env("CLAUDE_CONFIG_DIR", &place.own).env("COPILOT_HOME", &place.own);
        // Nobody listens there.
        command.env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9").env("HTTPS_PROXY", "http://127.0.0.1:9").env("HTTP_PROXY", "http://127.0.0.1:9");
        command.env("DISABLE_TELEMETRY", "1").env("DISABLE_AUTOUPDATER", "1").env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
        hidden(&mut command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        Some(command)
    }

    /// Send one line, and read lines until one is what we want.
    fn exchange(mut command: Command, line: &Value, last: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut child = command.spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "{line}").unwrap();
        let (tell, news) = channel();
        let output = child.stdout.take().unwrap();
        thread::spawn(move || listen(output, &tell, &|| {}));
        let start = Instant::now();
        let mut out = Vec::new();
        while start.elapsed() < Duration::from_secs(60) {
            match news.recv_timeout(Duration::from_millis(200)) {
                Ok(News::Line(m)) => {
                    let end = last(&m);
                    out.push(m);
                    if end {
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
        }
        println!("{:?}", start.elapsed());
        drop(input);
        _ = child.kill();
        _ = child.wait();
        out
    }

    #[test]
    #[ignore = "starts the installed GitHub Copilot"]
    fn copilot_says_hello_over_acp() {
        let place = place("copilot");
        let Some(command) = alone(Agent::Copilot, &place) else { return println!("not installed") };
        // Not a word more: a session would look for an account.
        let hello = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": 1, "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false }, "clientInfo": { "name": "chevron", "title": "Chevron", "version": "0" } } });
        let heard = exchange(command, &hello, |m| m["id"] == 0);
        println!("{}", serde_json::to_string_pretty(&heard).unwrap());
        assert_eq!(heard.last().expect("an answer")["result"]["protocolVersion"], 1);
    }

    #[test]
    #[ignore = "starts the installed Claude Code"]
    fn claude_gets_the_tools_of_chevron_and_no_others() {
        let place = place("claude");
        let Some(command) = alone(Agent::Claude, &place) else { return println!("not installed") };
        let hello = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": "Hello" }] } });
        let heard = exchange(command, &hello, |m| m["type"] == "result");
        for m in &heard {
            println!("{}", m.to_string().chars().take(1500).collect::<String>());
        }
        let init = heard.iter().find(|m| m["subtype"] == "init").expect("it says what it has");
        let tools: Vec<&str> = init["tools"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(tools.iter().all(|t| t.starts_with("mcp__chevron__")), "{tools:?}");
        let end = heard.last().unwrap();
        assert!(end["type"] == "result" && end["is_error"] == true, "it has no account here");
    }

    /// A pretend resource, which refuses every question the way Azure does. What it was asked shows whether the
    /// program goes there, with which key, and for which deployment.
    fn asks_foundry(agent: Agent, foundry: &Foundry, refusal: (u16, &'static str), prepare: impl Fn(&Place)) -> Option<(Vec<crate::web::tests::Asked>, Vec<Value>)> {
        let (url, asked) = crate::web::tests::pretend(move |_| (refusal.0, refusal.1.into()));
        let place = place(&format!("foundry-{}", foundry.resource));
        prepare(&place);
        let mut command = alone(agent, &place)?;
        command.env_remove("ANTHROPIC_BASE_URL").env("NO_PROXY", "127.0.0.1");
        foundry.prepare(&mut command, agent, Some("not a real key"), &crate::foundry::Places { anthropic: url.clone(), openai: url });
        let program = command.get_program().to_owned();
        println!("{program:?} {:?}", command.get_envs().filter(|e| e.1.is_some()).map(|e| e.0).collect::<Vec<_>>());
        let tongue = match agent {
            Agent::Claude => Tongue::Claude,
            Agent::Copilot => Tongue::Protocol { opening: json!({ "cwd": place.desk, "mcpServers": [] }), manners: None, session: None, prompt: None },
            Agent::Own => return None,
        };
        let mut worker = Worker::start(command, agent, tongue, || {});
        worker.foundry = Some(foundry.clone());
        worker.ask("Hello".into());
        let (start, mut heard) = (Instant::now(), Vec::new());
        while start.elapsed() < Duration::from_secs(90) {
            let news = worker.poll();
            let end = news.iter().any(|m| matches!(m, Message::Done | Message::Failed(_)));
            heard.extend(news.iter().map(|m| json!(format!("{m:?}"))));
            if end {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        println!("{:?} {heard:#?}", start.elapsed());
        let asked = asked.lock().unwrap().clone();
        for a in &asked {
            let body: Value = serde_json::from_slice(&a.body).unwrap_or_default();
            println!("{} | {:?} | model {}", a.line, a.headers.iter().filter(|h| ["authorization", "api-key", "x-api-key"].iter().any(|k| h.to_lowercase().starts_with(k))).collect::<Vec<_>>(), body["model"]);
        }
        Some((asked, heard))
    }

    const WRONG_KEY: (u16, &str) = (401, r#"{"error":{"code":"401","type":"authentication_error","message":"Access denied due to invalid subscription key or wrong API endpoint."}}"#);
    const NO_DEPLOYMENT: (u16, &str) = (404, r#"{"error":{"code":"DeploymentNotFound","message":"The API deployment for this resource does not exist."}}"#);

    #[test]
    #[ignore = "starts the installed Claude Code and GitHub Copilot"]
    fn agents_say_when_foundry_has_no_such_deployment() {
        let foundry = Foundry { resource: "nothing".into(), claude: "flu-claude".into(), copilot: "flu-gpt".into(), ..Default::default() };
        for agent in Agent::ALL {
            let Some((_, heard)) = asks_foundry(agent, &foundry, NO_DEPLOYMENT, |_| {}) else { continue };
            assert!(heard.last().unwrap().as_str().unwrap().contains(&format!("no deployment that {} can use", agent.name())), "{heard:?}");
        }
    }

    fn has_key(asked: &crate::web::tests::Asked) -> bool {
        asked.headers.iter().any(|h| h.to_lowercase().contains("api-key: not a real key"))
    }

    #[test]
    #[ignore = "starts the installed Claude Code"]
    fn claude_asks_foundry_and_nobody_else() {
        let foundry = Foundry { resource: "claude".into(), claude: "flu-claude".into(), small: "flu-quick".into(), ..Default::default() };
        // What the user has set for Claude Code elsewhere must not send it to another place.
        let elsewhere = json!({ "model": "opus", "env": { "ANTHROPIC_BASE_URL": "http://127.0.0.1:9", "ANTHROPIC_FOUNDRY_BASE_URL": "http://127.0.0.1:9", "CLAUDE_CODE_USE_BEDROCK": "1", "ANTHROPIC_FOUNDRY_API_KEY": "another key" } });
        let settings = |place: &Place| std::fs::write(place.own.join("settings.json"), elsewhere.to_string()).unwrap();
        let Some((asked, heard)) = asks_foundry(Agent::Claude, &foundry, WRONG_KEY, settings) else { return println!("not installed") };
        let questions: Vec<_> = asked.iter().filter(|a| a.line.starts_with("POST /anthropic/v1/messages")).collect();
        assert!(!questions.is_empty() && questions.iter().all(|a| has_key(a)));
        let models: Vec<Value> = questions.iter().map(|a| serde_json::from_slice::<Value>(&a.body).unwrap()["model"].clone()).collect();
        assert!(models.contains(&json!("flu-claude")) && models.iter().all(|m| m == "flu-claude" || m == "flu-quick"), "{models:?}");
        assert!(heard.last().unwrap().as_str().unwrap().contains("did not let Claude Code in"), "{heard:?}");
    }

    #[test]
    #[ignore = "starts the installed GitHub Copilot"]
    fn copilot_asks_foundry_without_an_account() {
        let foundry = Foundry { resource: "copilot".into(), copilot: "flu-gpt".into(), behind: "gpt-5.4".into(), ..Default::default() };
        let Some((asked, heard)) = asks_foundry(Agent::Copilot, &foundry, WRONG_KEY, |_| {}) else { return println!("not installed") };
        let questions: Vec<_> = asked.iter().filter(|a| a.line.starts_with("POST ")).collect();
        assert!(!questions.is_empty() && questions.iter().all(|a| has_key(a) && a.line.contains("/responses")));
        assert!(questions.iter().all(|a| serde_json::from_slice::<Value>(&a.body).unwrap()["model"] == "flu-gpt"));
        assert!(heard.last().unwrap().as_str().unwrap().contains("did not let GitHub Copilot in"), "{heard:?}");
    }

    #[test]
    #[ignore = "starts the installed Claude Code"]
    fn claude_starts_no_hooks_of_the_user() {
        let place = place("hooks");
        let trace = place.own.join("ran.txt");
        _ = std::fs::remove_file(&trace);
        let hook = json!([{ "hooks": [{ "type": "command", "command": format!("echo ran >> '{}'", trace.display()) }] }]);
        let settings = json!({ "hooks": { "SessionStart": hook, "UserPromptSubmit": hook, "SessionEnd": hook } });
        std::fs::write(place.own.join("settings.json"), settings.to_string()).unwrap();
        let Some(command) = alone(Agent::Claude, &place) else { return println!("not installed") };
        let hello = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": "Hello" }] } });
        let heard = exchange(command, &hello, |m| m["type"] == "result");
        assert!(heard.iter().any(|m| m["subtype"] == "init"), "it has started");
        assert!(!trace.exists(), "hooks ran: {:?}", std::fs::read_to_string(&trace));
    }
}
