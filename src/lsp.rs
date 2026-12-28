//! Talks to a language server: a program that knows a language, and answers questions about the code.
//!
//! The protocol is the one that all editors use (Language Server Protocol 3.17), so any server fits. It counts
//! columns in UTF-16, which `Spot` keeps. Everything else in Chevron counts characters.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::machine::hidden;
use crate::memory::same_path;

/// A message larger than this is a mistake.
const MOST: usize = 64 << 20;
/// Names to offer at once.
const NAMES: usize = 2_000;
/// How often to ask again if the answer was lost because the code has changed in the meantime.
const AGAIN: u8 = 10;

/// A line and a column, both counted from 0, the column in UTF-16.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Spot {
    pub line: usize,
    pub col: usize,
}

impl Spot {
    fn read(v: &Value) -> Option<Self> {
        Some(Self { line: v["line"].as_u64()? as usize, col: v["character"].as_u64()? as usize })
    }

    fn json(self) -> Value {
        json!({ "line": self.line, "character": self.col })
    }

    /// Where this character is.
    pub fn of(text: &str, char_idx: usize) -> Self {
        let mut spot = Self::default();
        for c in text.chars().take(char_idx) {
            if c == '\n' {
                spot = Self { line: spot.line + 1, col: 0 };
            } else {
                spot.col += c.len_utf16();
            }
        }
        spot
    }

    /// The character that is there, or the end of its line if that is shorter.
    pub fn char_in(self, text: &str) -> usize {
        let mut before = 0;
        for (i, line) in text.split('\n').enumerate() {
            if i == self.line {
                return before + self.col_in(line);
            }
            before += line.chars().count() + 1;
        }
        before.saturating_sub(1)
    }

    /// The same column, in characters of its line.
    pub fn col_in(self, line: &str) -> usize {
        let mut units = 0;
        line.chars().take_while(|c| { units += c.len_utf16(); units <= self.col }).count()
    }
}

/// Something that is wrong or looks wrong.
#[derive(Clone, PartialEq, Debug)]
pub struct Problem {
    pub from: Spot,
    pub to: Spot,
    pub weight: Weight,
    pub text: String,
    /// Who says so, such as `pyflakes`.
    pub source: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Weight {
    Error,
    Warning,
    Hint,
}

/// A name that fits at the cursor.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Name {
    pub label: String,
    /// What it is, in a word.
    pub kind: &'static str,
    pub insert: String,
    /// Where it goes. Without it, it takes the place of the word at the cursor.
    pub from: Option<Spot>,
    /// The order that the server wants.
    pub sort: String,
}

/// How to call the function at the cursor.
#[derive(Clone, PartialEq, Debug)]
pub struct Signature {
    pub label: String,
    /// The parameter that is being typed, in bytes of `label`.
    pub current: Option<std::ops::Range<usize>>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub path: String,
    pub from: Spot,
    pub to: Spot,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Edit {
    pub from: Spot,
    pub to: Spot,
    pub text: String,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Question {
    Names,
    Explain,
    Signature,
    Definition,
    Uses,
    Rename(String),
    Tidy,
}

/// What came back for a question about a place in a file.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Names { names: Vec<Name>, complete: bool },
    Explanation(Option<String>),
    Signature(Option<Signature>),
    Places(Vec<Place>),
    Edits(Vec<(String, Vec<Edit>)>),
    Trouble(String),
}

#[derive(Debug)]
pub struct Reply {
    pub question: Question,
    pub path: String,
    pub at: usize,
    /// The version of the document when it was asked.
    pub version: u64,
    pub answer: Answer,
}

enum News {
    Message(Value),
    Ended,
}

/// A question whose answer is still to come.
struct Asked {
    question: Question,
    path: String,
    at: usize,
    version: u64,
    method: &'static str,
    params: Value,
    tries: u8,
}

/// A document that the server knows.
struct Known {
    path: String,
    /// The version of our document.
    version: u64,
    /// The version number that the server was told.
    number: i64,
    /// The version that is on disk as well, if the server has heard of that.
    saved: Option<u64>,
}

pub struct Server {
    out: Sender<String>,
    news: Receiver<News>,
    child: Option<Child>,
    errors: std::sync::Arc<std::sync::Mutex<String>>,
    next: i64,
    asked: HashMap<i64, Asked>,
    /// It has said what it can do.
    pub ready: bool,
    /// It still reads the project, and knows only a part of it so far.
    pub reading: bool,
    /// What it says is wrong with the project as a whole.
    pub trouble: Option<String>,
    can: Value,
    /// Messages that wait until it is ready.
    waiting: Vec<Value>,
    settings: Value,
    open: Vec<Known>,
    pub problems: Vec<(String, Vec<Problem>)>,
    /// Goes up whenever the problems change.
    pub round: u64,
    /// Why it is not there any more.
    pub ended: Option<String>,
    root: String,
}

impl Server {
    /// Start a server for a folder. `settings` is what it gets to know about the user's wishes, and `start` in there
    /// is what it wants to know at once, if that is something else.
    pub fn start(command: &mut Command, root: &str, settings: Value, wake: impl Fn() + Send + Clone + 'static) -> Result<Self, String> {
        let mut child = hidden(command).current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let input = child.stdin.take().expect("stdin is piped");
        let output = child.stdout.take().expect("stdout is piped");
        let errors = child.stderr.take().expect("stderr is piped");
        Ok(Self::connect(input, output, errors, Some(child), root, settings, wake))
    }

    pub fn connect(
        mut input: impl Write + Send + 'static,
        output: impl Read + Send + 'static,
        errors: impl Read + Send + 'static,
        child: Option<Child>,
        root: &str,
        settings: Value,
        wake: impl Fn() + Send + Clone + 'static,
    ) -> Self {
        let (out, queue) = channel::<String>();
        thread::spawn(move || {
            while let Ok(body) = queue.recv() {
                if write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).and_then(|()| input.flush()).is_err() {
                    break;
                }
            }
        });
        let (tell, news) = channel();
        thread::spawn(move || {
            let mut from = BufReader::new(output);
            while let Some(message) = read(&mut from) {
                if tell.send(News::Message(message)).is_err() {
                    return;
                }
                wake();
            }
            let _ = tell.send(News::Ended);
            wake();
        });
        let said = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let kept = said.clone();
        thread::spawn(move || {
            for line in BufReader::new(errors).split(b'\n').map_while(Result::ok) {
                let mut kept = kept.lock().unwrap_or_else(|e| e.into_inner());
                // Only the end matters, if something goes wrong.
                if kept.len() > 4_000 {
                    let from = kept.floor_char_boundary(2_000);
                    kept.drain(..from);
                }
                kept.push_str(&String::from_utf8_lossy(&line));
                kept.push('\n');
            }
        });
        let server = Self {
            out,
            news,
            child,
            errors: said,
            next: 1,
            asked: HashMap::new(),
            ready: false,
            reading: false,
            trouble: None,
            can: Value::Null,
            waiting: Vec::new(),
            settings,
            open: Vec::new(),
            problems: Vec::new(),
            round: 0,
            ended: None,
            root: root.to_owned(),
        };
        let uri = uri_of(root);
        server.send(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "processId": std::process::id(),
            "clientInfo": { "name": "Chevron" },
            "rootUri": uri,
            "rootPath": root,
            "workspaceFolders": [{ "uri": uri, "name": crate::document::file_name(root) }],
            "initializationOptions": server.settings.get("start").unwrap_or(&server.settings),
            "capabilities": {
                "experimental": { "serverStatusNotification": true },
                "general": { "positionEncodings": ["utf-16"] },
                "workspace": { "configuration": true, "workspaceFolders": true, "workspaceEdit": { "documentChanges": true }, "didChangeConfiguration": {} },
                "textDocument": {
                    "synchronization": { "didSave": true },
                    "publishDiagnostics": {},
                    "completion": { "completionItem": { "snippetSupport": false, "insertReplaceSupport": false }, "contextSupport": true },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "signatureHelp": { "signatureInformation": { "documentationFormat": ["plaintext"], "parameterInformation": { "labelOffsetSupport": true } } },
                    "definition": { "linkSupport": true },
                    "references": {},
                    "rename": {},
                    "formatting": {}
                }
            }
        }}));
        server
    }

    fn send(&self, message: &Value) {
        let _ = self.out.send(message.to_string());
    }

    /// Send something now, or as soon as it listens.
    fn tell(&mut self, method: &str, params: Value) {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        self.post(message);
    }

    fn post(&mut self, message: Value) {
        if self.ready { self.send(&message) } else { self.waiting.push(message) }
    }

    /// Let it know what the page looks like now, and whether the file on disk is the same.
    pub fn follow(&mut self, path: &str, language: &str, version: u64, text: &str, clean: bool) {
        let uri = uri_of(path);
        match self.open.iter_mut().find(|o| o.path == path) {
            Some(known) if known.version == version => {}
            Some(known) => {
                (known.version, known.number) = (version, known.number + 1);
                let number = known.number;
                // Only the latest text matters while it is still starting.
                self.waiting.retain(|m| !(m["method"] == "textDocument/didChange" && m["params"]["textDocument"]["uri"] == uri));
                self.tell("textDocument/didChange", json!({ "textDocument": { "uri": uri, "version": number }, "contentChanges": [{ "text": text }] }));
            }
            None => {
                self.open.push(Known { path: path.to_owned(), version, number: 1, saved: clean.then_some(version) });
                self.tell("textDocument/didOpen", json!({ "textDocument": { "uri": uri, "languageId": language, "version": 1, "text": text } }));
            }
        }
        if clean
            && let Some(known) = self.open.iter_mut().find(|o| o.path == path && o.saved != Some(version))
        {
            known.saved = Some(version);
            self.tell("textDocument/didSave", json!({ "textDocument": { "uri": uri_of(path) } }));
        }
    }

    /// Close every document that is not open any more.
    pub fn keep_only(&mut self, open: &[&str]) {
        let gone: Vec<String> = self.open.iter().filter(|o| !open.contains(&o.path.as_str())).map(|o| o.path.clone()).collect();
        for path in gone {
            self.open.retain(|o| o.path != path);
            self.problems.retain(|p| p.0 != path);
            self.round += 1;
            self.tell("textDocument/didClose", json!({ "textDocument": { "uri": uri_of(&path) } }));
        }
    }

    pub fn can(&self, question: &Question) -> bool {
        let able = match question {
            Question::Names => "completionProvider",
            Question::Explain => "hoverProvider",
            Question::Signature => "signatureHelpProvider",
            Question::Definition => "definitionProvider",
            Question::Uses => "referencesProvider",
            Question::Rename(_) => "renameProvider",
            Question::Tidy => "documentFormattingProvider",
        };
        // Until it has answered, hope for the best.
        !self.ready || !matches!(self.can[able], Value::Null | Value::Bool(false))
    }

    /// Letters after which it has something to say, such as a dot.
    pub fn starts(&self, question: &Question, letter: char) -> bool {
        let able = if *question == Question::Signature { "signatureHelpProvider" } else { "completionProvider" };
        self.can[able]["triggerCharacters"].as_array().into_iter().flatten().any(|t| t.as_str().is_some_and(|t| t.chars().eq([letter])))
    }

    /// Ask about a character of a document that it follows.
    pub fn ask(&mut self, question: Question, path: &str, text: &str, at: usize, version: u64) {
        // An older question of the same kind has lost its point.
        let old: Vec<i64> = self.asked.iter().filter(|(_, a)| std::mem::discriminant(&a.question) == std::mem::discriminant(&question)).map(|(id, _)| *id).collect();
        for id in old {
            self.asked.remove(&id);
            self.tell("$/cancelRequest", json!({ "id": id }));
        }
        let document = json!({ "uri": uri_of(path) });
        let position = Spot::of(text, at).json();
        let (method, params) = match &question {
            Question::Names => ("textDocument/completion", json!({ "textDocument": document, "position": position, "context": { "triggerKind": 1 } })),
            Question::Explain => ("textDocument/hover", json!({ "textDocument": document, "position": position })),
            Question::Signature => ("textDocument/signatureHelp", json!({ "textDocument": document, "position": position })),
            Question::Definition => ("textDocument/definition", json!({ "textDocument": document, "position": position })),
            Question::Uses => ("textDocument/references", json!({ "textDocument": document, "position": position, "context": { "includeDeclaration": true } })),
            Question::Rename(name) => ("textDocument/rename", json!({ "textDocument": document, "position": position, "newName": name })),
            Question::Tidy => {
                let tabs = text.lines().any(|l| l.starts_with('\t'));
                let width = if path.to_lowercase().ends_with(".r") { 2 } else { 4 };
                ("textDocument/formatting", json!({ "textDocument": document, "options": { "tabSize": width, "insertSpaces": !tabs } }))
            }
        };
        self.put(Asked { question, path: path.to_owned(), at, version, method, params, tries: 0 });
    }

    fn put(&mut self, asked: Asked) {
        let id = self.next;
        self.next += 1;
        self.post(json!({ "jsonrpc": "2.0", "id": id, "method": asked.method, "params": asked.params }));
        self.asked.insert(id, asked);
    }

    /// Whether an answer to one of these is still to come.
    #[cfg(any(test, feature = "shot"))]
    pub fn is_asked(&self, question: &Question) -> bool {
        self.asked.values().any(|a| std::mem::discriminant(&a.question) == std::mem::discriminant(question))
    }

    /// Take in what arrived since the last time.
    pub fn poll(&mut self) -> Vec<Reply> {
        let mut out = Vec::new();
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Message(message) => out.extend(self.hear(message)),
                News::Ended => {
                    let said = self.errors.lock().unwrap_or_else(|e| e.into_inner()).trim().to_owned();
                    let last = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it gave no reason").to_owned();
                    self.ended = Some(last);
                    self.problems.clear();
                    self.round += 1;
                    self.asked.clear();
                }
            }
        }
        out
    }

    fn hear(&mut self, message: Value) -> Option<Reply> {
        let id = message.get("id").filter(|i| !i.is_null());
        match (message["method"].as_str(), id) {
            (Some(method), Some(id)) => {
                // It asks us something, and may wait for the answer.
                let answer = match method {
                    "workspace/configuration" => {
                        let items = message["params"]["items"].as_array().cloned().unwrap_or_default();
                        let section = |i: &Value| i["section"].as_str().unwrap_or_default().split('.').filter(|s| !s.is_empty()).fold(self.settings["settings"].clone(), |v, s| v[s].clone());
                        json!({ "result": items.iter().map(section).collect::<Vec<_>>() })
                    }
                    "workspace/workspaceFolders" => json!({ "result": [{ "uri": uri_of(&self.root), "name": crate::document::file_name(&self.root) }] }),
                    "client/registerCapability" | "client/unregisterCapability" | "window/workDoneProgress/create" | "window/showMessageRequest" => json!({ "result": null }),
                    // Nothing changes unless the user asked for it.
                    "workspace/applyEdit" => json!({ "result": { "applied": false } }),
                    _ => json!({ "error": { "code": -32601, "message": "Chevron cannot do this" } }),
                };
                let mut reply = json!({ "jsonrpc": "2.0", "id": id });
                for (key, value) in answer.as_object().into_iter().flatten() {
                    reply[key] = value.clone();
                }
                self.send(&reply);
                None
            }
            (Some("textDocument/publishDiagnostics"), None) => {
                let path = path_of(message["params"]["uri"].as_str()?)?;
                // Under the name that we know it by.
                let path = self.open.iter().map(|o| &o.path).find(|p| same_path(p, &path)).cloned()?;
                let problems = message["params"]["diagnostics"].as_array().into_iter().flatten().filter_map(problem).collect();
                self.problems.retain(|p| p.0 != path);
                self.problems.push((path, problems));
                self.round += 1;
                None
            }
            // Only rust-analyzer says this.
            (Some("experimental/serverStatus"), None) => {
                let said = &message["params"];
                self.reading = said["quiescent"] == false;
                let lost = |m: &&str| said["health"] == "error" || m.contains("Failed to discover workspace");
                self.trouble = said["message"].as_str().filter(lost).map(|m| m.lines().next().unwrap_or_default().trim().to_owned());
                None
            }
            (Some(_), None) => None,
            (None, Some(id)) if id.as_i64() == Some(0) => {
                if let Some(e) = message["error"]["message"].as_str() {
                    self.ended = Some(e.to_owned());
                    return None;
                }
                self.can = message["result"]["capabilities"].clone();
                self.ready = true;
                self.send(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                self.send(&json!({ "jsonrpc": "2.0", "method": "workspace/didChangeConfiguration", "params": { "settings": self.settings["settings"] } }));
                for message in std::mem::take(&mut self.waiting) {
                    self.send(&message);
                }
                None
            }
            (None, Some(id)) => {
                let mut asked = self.asked.remove(&id.as_i64()?)?;
                // The code has changed since then, or something else came first. The question still makes sense if the
                // page is the same.
                if matches!(message["error"]["code"].as_i64(), Some(-32801 | -32802)) && asked.tries < AGAIN && self.open.iter().any(|o| o.path == asked.path && o.version == asked.version) {
                    asked.tries += 1;
                    self.put(asked);
                    return None;
                }
                let answer = match message["error"]["message"].as_str() {
                    Some(e) => Answer::Trouble(e.lines().next().unwrap_or_default().to_owned()),
                    None => answer(&asked.question, &message["result"]),
                };
                Some(Reply { question: asked.question, path: asked.path, at: asked.at, version: asked.version, answer })
            }
            (None, None) => None,
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.send(&json!({ "jsonrpc": "2.0", "id": -1, "method": "shutdown" }));
        self.send(&json!({ "jsonrpc": "2.0", "method": "exit" }));
        let Some(mut child) = self.child.take() else { return };
        thread::spawn(move || {
            for _ in 0..20 {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

/// One message: a few lines of headers, an empty line, and then as many bytes as they say.
pub fn read(from: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = Vec::new();
        if from.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        let line = String::from_utf8_lossy(&line);
        let line = line.trim();
        if line.is_empty() {
            match length {
                Some(length) if length <= MOST => {
                    let mut body = vec![0; length];
                    from.read_exact(&mut body).ok()?;
                    // Something that makes no sense is left out, and the next one may be fine.
                    return Some(serde_json::from_slice(&body).unwrap_or(Value::Null));
                }
                Some(_) => return None,
                // A greeting that some programs print at the start.
                None => continue,
            }
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
}

fn problem(v: &Value) -> Option<Problem> {
    let weight = match v["severity"].as_u64() {
        Some(2) => Weight::Warning,
        Some(3 | 4) => Weight::Hint,
        _ => Weight::Error,
    };
    // Rust points at every place that a mistake has to do with. The mistake itself says enough.
    if weight == Weight::Hint && v["relatedInformation"].as_array().into_iter().flatten().any(|r| r["message"] == "original diagnostic") {
        return None;
    }
    let text = plainly(v["message"].as_str().or_else(|| v["message"]["value"].as_str())?.trim());
    Some(Problem { from: Spot::read(&v["range"]["start"])?, to: Spot::read(&v["range"]["end"])?, weight, text, source: v["source"].as_str().unwrap_or_default().to_owned() })
}

/// rust-analyzer calls the signs of the language by names of its own.
fn plainly(text: &str) -> String {
    const SIGNS: [(&str, &str); 14] = [
        ("SEMICOLON", ";"), ("COMMA", ","), ("COLON", ":"), ("COLON2", "::"), ("EQ", "="), ("L_PAREN", "("), ("R_PAREN", ")"), ("L_CURLY", "{"), ("R_CURLY", "}"),
        ("L_BRACK", "["), ("R_BRACK", "]"), ("THIN_ARROW", "->"), ("FAT_ARROW", "=>"), ("PIPE", "|"),
    ];
    let Some(said) = text.strip_prefix("Syntax Error: ") else { return text.to_owned() };
    let said: Vec<&str> = said.split(' ').map(|w| SIGNS.iter().find(|s| s.0 == w).map_or(w, |s| s.1)).collect();
    let said = said.join(" ");
    let mut letters = said.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

fn answer(question: &Question, result: &Value) -> Answer {
    match question {
        Question::Names => {
            let items = result.as_array().or_else(|| result["items"].as_array());
            let mut names: Vec<Name> = items.into_iter().flatten().take(NAMES).filter_map(name).collect();
            names.sort_by(|a, b| a.sort.cmp(&b.sort));
            Answer::Names { names, complete: result["isIncomplete"] != true }
        }
        Question::Explain => Answer::Explanation(Some(words(&result["contents"])).filter(|t| !t.trim().is_empty())),
        Question::Signature => Answer::Signature(signature(result)),
        Question::Definition | Question::Uses => {
            let all = match result {
                Value::Array(all) => all.iter().filter_map(place).collect(),
                one => place(one).into_iter().collect(),
            };
            Answer::Places(all)
        }
        Question::Rename(_) => Answer::Edits(workspace_edits(result)),
        // It is about the file that was asked for, and the caller knows its name.
        Question::Tidy => Answer::Edits(vec![(String::new(), edits(result))]),
    }
}

fn name(v: &Value) -> Option<Name> {
    const KINDS: [&str; 26] = [
        "", "", "method", "function", "", "field", "variable", "class", "interface", "module", "property", "", "value", "enum", "keyword", "", "", "file", "", "folder", "member", "constant", "struct", "", "operator", "type",
    ];
    let label = v["label"].as_str()?.trim().to_owned();
    let edit = &v["textEdit"];
    let insert = edit["newText"].as_str().or_else(|| v["insertText"].as_str()).unwrap_or(&label).to_owned();
    // We said that we don't know templates. Some send them anyway.
    let insert = if v["insertTextFormat"].as_u64() == Some(2) { without_template(&insert) } else { insert };
    let from = Spot::read(&edit["range"]["start"]).or_else(|| Spot::read(&edit["replace"]["start"]));
    let sort = v["sortText"].as_str().unwrap_or(&label).to_owned();
    let kind = v["kind"].as_u64().and_then(|k| KINDS.get(k as usize)).copied().unwrap_or_default();
    Some(Name { label, kind, insert, from, sort })
}

/// `plot(${1:x})$0` without what only a template needs.
fn without_template(text: &str) -> String {
    let end = text.find(['$', '(']).unwrap_or(text.len());
    text[..end].to_owned()
}

/// A text, a list of them, or one that says how it is written.
fn words(v: &Value) -> String {
    match v {
        Value::String(text) => text.clone(),
        Value::Array(all) => all.iter().map(words).filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n\n"),
        Value::Object(o) => match o.get("language").and_then(Value::as_str) {
            Some(language) => format!("```{language}\n{}\n```", o.get("value").and_then(Value::as_str).unwrap_or_default()),
            None => o.get("value").and_then(Value::as_str).unwrap_or_default().to_owned(),
        },
        _ => String::new(),
    }
}

fn signature(v: &Value) -> Option<Signature> {
    let all = v["signatures"].as_array()?;
    let one = all.get(v["activeSignature"].as_u64().unwrap_or(0) as usize).or(all.first())?;
    let label = one["label"].as_str()?.to_owned();
    let which = one["activeParameter"].as_u64().or(v["activeParameter"].as_u64());
    let current = which.and_then(|i| one["parameters"].get(i as usize)).and_then(|p| match &p["label"] {
        Value::String(name) => {
            // Not inside another word: `x` is not in `max`.
            let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '.');
            let start = label.find('(').unwrap_or(0);
            label[start..].match_indices(name.as_str()).map(|(i, _)| start + i).find(|i| edge(label[..*i].chars().next_back()) && edge(label[i + name.len()..].chars().next())).map(|i| i..i + name.len())
        }
        Value::Array(ends) => {
            let at = |v: Option<&Value>| {
                let col = v?.as_u64()? as usize;
                Some(crate::editing::byte_of(&label, Spot { line: 0, col }.col_in(&label)))
            };
            Some(at(ends.first())?..at(ends.get(1))?)
        }
        _ => None,
    });
    Some(Signature { label, current })
}

fn place(v: &Value) -> Option<Place> {
    let (uri, range) = match v["targetUri"].as_str() {
        Some(uri) => (uri, if v["targetSelectionRange"].is_object() { &v["targetSelectionRange"] } else { &v["targetRange"] }),
        None => (v["uri"].as_str()?, &v["range"]),
    };
    Some(Place { path: path_of(uri)?, from: Spot::read(&range["start"])?, to: Spot::read(&range["end"])? })
}

fn edits(v: &Value) -> Vec<Edit> {
    let edit = |e: &Value| Some(Edit { from: Spot::read(&e["range"]["start"])?, to: Spot::read(&e["range"]["end"])?, text: e["newText"].as_str()?.replace("\r\n", "\n") });
    v.as_array().into_iter().flatten().filter_map(edit).collect()
}

fn workspace_edits(v: &Value) -> Vec<(String, Vec<Edit>)> {
    let mut out: Vec<(String, Vec<Edit>)> = Vec::new();
    let documents = v["documentChanges"].as_array().into_iter().flatten().filter_map(|d| Some((d["textDocument"]["uri"].as_str()?, &d["edits"])));
    let changes = v["changes"].as_object().into_iter().flatten().map(|(uri, edits)| (uri.as_str(), edits));
    for (uri, list) in documents.chain(changes) {
        if let Some(path) = path_of(uri) {
            match out.iter_mut().find(|o| same_path(&o.0, &path)) {
                Some(known) => known.1.extend(edits(list)),
                None => out.push((path, edits(list))),
            }
        }
    }
    out.retain(|o| !o.1.is_empty());
    out
}

/// Apply changes to a text. They all count from the text as it was before.
pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut ranges: Vec<(usize, usize, &str)> = edits.iter().map(|e| (e.from.char_in(text), if e.to.line >= text.split('\n').count() { text.chars().count() } else { e.to.char_in(text) }, e.text.as_str())).collect();
    // From the end, so that the places before stay where they are. Edits at the same place keep their order.
    ranges.sort_by_key(|r| r.0);
    let mut out = text.to_owned();
    for (from, to, new) in ranges.into_iter().rev() {
        let bytes = crate::editing::byte_of(&out, from)..crate::editing::byte_of(&out, to.max(from));
        out.replace_range(bytes, new);
    }
    out
}

// ---- Names of files

pub fn uri_of(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut out = String::from("file://");
    // A server and a share are written as they are, and a drive gets one more slash.
    let path = match path.strip_prefix("//") {
        Some(share) => share.to_owned(),
        None if path.starts_with('/') => path,
        None => format!("/{path}"),
    };
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) { out.push(b as char) } else { out.push_str(&format!("%{b:02X}")) }
    }
    out
}

pub fn path_of(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let mut letters = rest.bytes();
    while let Some(b) = letters.next() {
        if b == b'%' {
            let code = [letters.next()?, letters.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&code).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    if !cfg!(windows) {
        return Some(path);
    }
    let path = match path.strip_prefix('/') {
        Some(drive) if drive.as_bytes().get(1) == Some(&b':') => drive.to_owned(),
        Some(_) => path,
        None => format!("//{path}"),
    };
    let path = path.replace('/', "\\");
    // Some write the drive small.
    let mut path = path.into_bytes();
    if path.get(1) == Some(&b':') {
        path[0] = path[0].to_ascii_uppercase();
    }
    String::from_utf8(path).ok()
}


#[cfg(any(test, feature = "shot"))]
pub mod pretend {
    //! A small language server, good enough for tests and pictures.

    use super::*;

    /// Knows a few names, dislikes `oops`, and finds words by looking for them.
    pub fn server(root: &str, wake: impl Fn() + Send + Clone + 'static) -> Server {
        let (theirs, input) = std::io::pipe().expect("a pipe");
        let (output, mut ours) = std::io::pipe().expect("a pipe");
        thread::spawn(move || {
            let mut from = BufReader::new(theirs);
            let mut texts: HashMap<String, String> = HashMap::new();
            while let Some(message) = read(&mut from) {
                for reply in react(&message, &mut texts) {
                    let body = reply.to_string();
                    if write!(ours, "Content-Length: {}\r\n\r\n{body}", body.len()).is_err() {
                        return;
                    }
                }
            }
        });
        Server::connect(input, output, std::io::empty(), None, root, json!({}), wake)
    }

    fn react(message: &Value, texts: &mut HashMap<String, String>) -> Vec<Value> {
        let id = &message["id"];
        let params = &message["params"];
        let uri = params["textDocument"]["uri"].as_str().unwrap_or_default().to_owned();
        let text = texts.get(&uri).cloned().unwrap_or_default();
        let at = Spot::read(&params["position"]).map_or(0, |s| s.char_in(&text));
        let letters: Vec<char> = text.chars().collect();
        let part = |c: &char| c.is_alphanumeric() || *c == '_';
        let start = letters[..at.min(letters.len())].iter().rposition(|c| !part(c)).map_or(0, |i| i + 1);
        let word: String = letters[start..].iter().take_while(|c| part(c)).collect();
        let range = |from: usize, length: usize| json!({ "start": Spot::of(&text, from).json(), "end": Spot::of(&text, from + length).json() });
        let every = |word: &str| crate::search::Query { text: word.into(), case: true, words: true, pattern: false }.finder().ok().flatten().map_or(Vec::new(), |f| f.find(&text));
        let reply = |result: Value| vec![json!({ "jsonrpc": "2.0", "id": id, "result": result })];
        match message["method"].as_str().unwrap_or_default() {
            "initialize" => reply(json!({ "capabilities": {
                "completionProvider": { "triggerCharacters": [".", ":"] }, "hoverProvider": true, "signatureHelpProvider": { "triggerCharacters": ["(", ","] },
                "definitionProvider": true, "referencesProvider": true, "renameProvider": true, "documentFormattingProvider": true } })),
            // Rust looks at what is saved. The others look at what is typed.
            "textDocument/didChange" if uri.ends_with(".rs") => {
                texts.insert(uri, params["contentChanges"][0]["text"].as_str().unwrap_or_default().into());
                Vec::new()
            }
            "textDocument/didOpen" | "textDocument/didChange" | "textDocument/didSave" => {
                let new = params["textDocument"]["text"].as_str().or(params["contentChanges"][0]["text"].as_str()).unwrap_or(&text).to_owned();
                texts.insert(uri.clone(), new.clone());
                let find = |word: &str| new.find(word).map(|b| new[..b].chars().count());
                let mut found = Vec::new();
                for (word, weight, says) in [("oops", 1, "undefined name 'oops'"), ("unused", 2, "local variable 'unused' is assigned to but never used")] {
                    if let Some(at) = find(word) {
                        found.push(json!({ "range": { "start": Spot::of(&new, at).json(), "end": Spot::of(&new, at + word.len()).json() }, "severity": weight, "source": "pretend", "message": says }));
                    }
                }
                vec![json!({ "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": { "uri": uri, "diagnostics": found } })]
            }
            "textDocument/completion" => {
                let names = [("count", 3), ("Counter", 7), ("continue", 14), ("weeks", 6), ("higher_than_usual", 3), ("most_common", 2)];
                reply(json!({ "isIncomplete": false, "items": names.map(|(n, k)| json!({ "label": n, "kind": k })) }))
            }
            "textDocument/hover" if word.is_empty() => reply(Value::Null),
            "textDocument/hover" => {
                let head = if uri.ends_with(".rs") { format!("```rust\nclinic_totals\n```\n\n```rust\nfn {word}") } else { format!("```python\n{word}") };
                reply(json!({ "contents": { "kind": "markdown", "value": format!("{head}(visits)\n```\n\nReturn the number of visits for each clinic and week.") } }))
            }
            "textDocument/signatureHelp" => reply(json!({ "signatures": [{ "label": "higher_than_usual(weeks, usual)", "parameters": [{ "label": "weeks" }, { "label": "usual" }] }], "activeSignature": 0, "activeParameter": letters[..at].iter().rev().take_while(|c| **c != '(').filter(|c| **c == ',').count() })),
            "textDocument/definition" => reply(json!(every(&word).first().map(|h| json!({ "uri": uri, "range": range(h.chars.start, word.chars().count()) })))),
            "textDocument/references" => reply(json!(every(&word).iter().map(|h| json!({ "uri": uri, "range": range(h.chars.start, word.chars().count()) })).collect::<Vec<_>>())),
            "textDocument/rename" => reply(json!({ "changes": { uri.clone(): every(&word).iter().map(|h| json!({ "range": range(h.chars.start, word.chars().count()), "newText": params["newName"] })).collect::<Vec<_>>() } })),
            "textDocument/formatting" => {
                let tidy = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n") + "\n";
                reply(json!([{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": text.split('\n').count(), "character": 0 } }, "newText": tidy }]))
            }
            _ if id.is_null() => Vec::new(),
            _ => vec![json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "no such thing" } })],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistakes_name_the_signs_of_the_language() {
        assert_eq!(plainly("Syntax Error: expected SEMICOLON"), "Expected ;");
        assert_eq!(plainly("Syntax Error: expected R_CURLY"), "Expected }");
        assert_eq!(plainly("mismatched types"), "mismatched types");
    }

    #[test]
    fn columns_are_counted_in_utf_16() {
        let text = "a😀b\né😀x";
        for (at, line, col) in [(0, 0, 0), (2, 0, 3), (4, 1, 0), (6, 1, 3), (7, 1, 4)] {
            assert_eq!(Spot::of(text, at), Spot { line, col });
            assert_eq!(Spot { line, col }.char_in(text), at);
        }
        assert_eq!(Spot { line: 0, col: 99 }.char_in(text), 3, "no further than the end of the line");
        assert_eq!(Spot { line: 9, col: 0 }.char_in(text), 7);
    }

    #[test]
    fn names_of_files_go_there_and_back() {
        if cfg!(windows) {
            assert_eq!(uri_of(r"C:\my tools\ü.R"), "file:///C:/my%20tools/%C3%BC.R");
            assert_eq!(path_of("file:///c%3A/my%20tools/a.R").unwrap(), r"C:\my tools\a.R");
            for path in [r"C:\my tools\ü#1.R", r"\\server\share\a b.py"] {
                assert_eq!(path_of(&uri_of(path)).as_deref(), Some(path));
            }
        } else {
            assert_eq!(path_of(&uri_of("/home/a b/ü.R")).as_deref(), Some("/home/a b/ü.R"));
        }
        assert_eq!(path_of("untitled:1"), None);
    }

    #[test]
    fn messages_are_read_one_after_the_other() {
        let mut from = BufReader::new(&b"Hello\r\n\r\nContent-Type: x\r\ncontent-length: 7\r\n\r\n{\"a\":1}Content-Length: 3\r\n\r\n???Content-Length: 2\r\n\r\n{}"[..]);
        assert_eq!(read(&mut from), Some(json!({ "a": 1 })));
        assert_eq!(read(&mut from), Some(Value::Null), "nonsense is left out");
        assert_eq!(read(&mut from), Some(json!({})));
        assert_eq!(read(&mut from), None);
    }

    #[test]
    fn changes_count_from_the_text_as_it_was() {
        let edit = |a: (usize, usize), b: (usize, usize), text: &str| Edit { from: Spot { line: a.0, col: a.1 }, to: Spot { line: b.0, col: b.1 }, text: text.into() };
        let text = "one two\ntwo\n";
        assert_eq!(apply(text, &[edit((0, 4), (0, 7), "three"), edit((1, 0), (1, 3), "three")]), "one three\nthree\n");
        assert_eq!(apply(text, &[edit((0, 0), (99, 0), "new\n")]), "new\n", "the whole text");
        assert_eq!(apply(text, &[edit((0, 0), (0, 0), "a"), edit((0, 0), (0, 0), "b")]), "abone two\ntwo\n");
    }

    #[test]
    fn answers_come_in_many_shapes() {
        assert_eq!(words(&json!(["x", { "language": "r", "value": "f(x)" }, { "kind": "markdown", "value": "y" }])), "x\n\n```r\nf(x)\n```\n\ny");
        let s = signature(&json!({ "signatures": [{ "label": "max(x, na)", "parameters": [{ "label": "x" }, { "label": [7, 9] }] }], "activeParameter": 0 })).unwrap();
        assert_eq!(&s.label[s.current.unwrap()], "x");
        let s = signature(&json!({ "signatures": [{ "label": "max(x, na)", "activeParameter": 1, "parameters": [{ "label": "x" }, { "label": [7, 9] }] }] })).unwrap();
        assert_eq!(&s.label[s.current.clone().unwrap()], "na");
        assert_eq!(s.current, Some(7..9));
        assert_eq!(name(&json!({ "label": "plot", "insertText": "plot(${1:x})$0", "insertTextFormat": 2 })).unwrap().insert, "plot");
        let link = place(&json!({ "targetUri": uri_of(if cfg!(windows) { "C:\\a" } else { "/a" }), "targetRange": { "start": { "line": 1, "character": 2 }, "end": { "line": 3, "character": 4 } } })).unwrap();
        assert_eq!((link.from.line, link.to.col), (1, 4));
    }
}

#[cfg(test)]
mod real {
    //! Against the servers themselves, which are only there on the computer where Chevron is made.

    use super::*;
    use std::path::Path;
    use std::time::Instant;

    fn until<T>(server: &mut Server, mut look: impl FnMut(&mut Server, Vec<Reply>) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            let replies = server.poll();
            assert!(server.ended.is_none(), "{:?}", server.ended);
            if let Some(found) = look(server, replies) {
                return found;
            }
            assert!(start.elapsed() < Duration::from_secs(90), "no answer: {}", server.errors.lock().unwrap());
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn try_all(mut command: Command, name: &str, language: &str, text: &str) {
        let root = std::env::current_dir().unwrap().join("target").join("servers").join("tried");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(name);
        std::fs::write(&path, text).unwrap();
        let path = path.to_string_lossy().into_owned();
        let start = Instant::now();
        let mut server = Server::start(&mut command, &root.to_string_lossy(), json!({ "settings": {} }), || {}).unwrap();
        server.follow(&path, language, 1, text, true);
        let problems = until(&mut server, |s, _| s.problems.first().filter(|p| !p.1.is_empty()).cloned());
        println!("{name}: problems after {:?}: {:?}", start.elapsed(), problems.1.iter().map(|p| (p.from, p.to, p.weight, &p.text, &p.source)).collect::<Vec<_>>());
        let at = |what: &str| text[..text.rfind(what).unwrap()].chars().count() + what.chars().count();
        for (question, at) in [
            (Question::Names, at("wee")),
            (Question::Explain, at("sum") - 1),
            (Question::Signature, at("usual(")),
            (Question::Definition, at("usual(") - 2),
            (Question::Uses, at("usual(") - 2),
            (Question::Rename("above".into()), at("usual(") - 2),
            (Question::Tidy, 0),
        ] {
            let start = Instant::now();
            server.ask(question.clone(), &path, text, at, 1);
            let reply = until(&mut server, |_, mut r| r.pop());
            println!("{question:?} after {:?}: {}", start.elapsed(), format!("{:?}", reply.answer).chars().take(if question == Question::Explain { 2600 } else { 100 }).collect::<String>());
        }
        drop(server);
        thread::sleep(Duration::from_secs(1));
    }

    #[test]
    #[ignore = "needs python-lsp-server in target/servers/python"]
    fn the_python_server_answers() {
        let root = std::env::current_dir().unwrap();
        let mut command = Command::new(crate::session::find(crate::session::Language::Python, "").first().expect("Python is installed"));
        command.arg(root.join("assets/run/chevron_code_help.py")).arg(Path::new(&root).join("target/servers/python"));
        try_all(command, "tried.py", "python", "import os\nweeks = [1, 2]\ndef unusual(a,  b):\n    \"\"\"Whether é is higher.\"\"\"\n    return sum(a) > b\nprint(unusual(weeks, 3))\nwee\noops\n");
    }

    #[test]
    #[ignore = "starts the installed rust-analyzer"]
    fn the_rust_server_answers() {
        let root = std::env::current_dir().unwrap().join("target").join("servers").join("tried-rust");
        for (name, text) in crate::starter::plain("tried-rust") {
            std::fs::create_dir_all(root.join(&name).parent().unwrap()).unwrap();
            std::fs::write(root.join(&name), text).unwrap();
        }
        let path = root.join("src/lib.rs").to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap() + "\nfn tried() {\n    let some = totals(vec![]);\n    let wrong: usize = \"é\";\n    some.le\n}\n";
        let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output().unwrap();
        let program = Path::new(String::from_utf8_lossy(&sysroot.stdout).trim()).join("bin").join(if cfg!(windows) { "rust-analyzer.exe" } else { "rust-analyzer" });
        let start = Instant::now();
        let mut server = Server::start(&mut Command::new(&program), &root.to_string_lossy(), crate::help::rust_wishes(), || {}).unwrap();
        server.follow(&path, "rust", 1, &text, false);
        until(&mut server, |s, _| (s.ready && s.reading).then_some(()));
        println!("ready after {:?}, trouble: {:?}", start.elapsed(), server.trouble);
        until(&mut server, |s, _| (!s.reading).then_some(()));
        println!("has read the project after {:?}, trouble: {:?}", start.elapsed(), server.trouble);
        let show = |s: &Server| s.problems.iter().flat_map(|p| p.1.iter().map(|p| (p.from, p.to, p.weight, p.text.clone(), p.source.clone()))).collect::<Vec<_>>();
        thread::sleep(Duration::from_secs(2));
        until(&mut server, |s, _| (!s.problems.is_empty()).then_some(()));
        println!("problems while typing after {:?}: {:#?}", start.elapsed(), show(&server));
        std::fs::write(&path, &text).unwrap();
        server.follow(&path, "rust", 1, &text, true);
        let round = server.round;
        until(&mut server, |s, _| (s.round > round && s.problems.iter().any(|p| p.1.iter().any(|p| p.source == "rustc"))).then_some(()));
        println!("problems after saving, after {:?}: {:#?}", start.elapsed(), show(&server));
        let at = |what: &str| text[..text.rfind(what).unwrap()].chars().count() + what.chars().count();
        for (question, at) in [
            (Question::Names, at("some.le")),
            (Question::Explain, at("= totals") - 1),
            (Question::Explain, at("vec!") - 2),
            (Question::Signature, at("= totals(")),
            (Question::Definition, at("= totals") - 1),
            (Question::Definition, at("vec!") - 2),
            (Question::Uses, at("= totals") - 1),
            (Question::Rename("sums".into()), at("= totals") - 1),
            (Question::Tidy, 0),
        ] {
            let start = Instant::now();
            server.ask(question.clone(), &path, &text, at, 1);
            let reply = until(&mut server, |_, mut r| r.pop());
            println!("{question:?} after {:?}: {}", start.elapsed(), format!("{:?}", reply.answer).chars().take(1500).collect::<String>());
        }
        let text = text.replace("some.le", "let more: u32 = some;");
        let start = Instant::now();
        server.follow(&path, "rust", 2, &text, false);
        let said = until(&mut server, |s, _| (start.elapsed() > Duration::from_secs(6) || s.problems.iter().any(|p| p.1.iter().any(|p| p.source == "rust-analyzer"))).then(|| show(s)));
        println!("not saved, after {:?}: {said:#?}", start.elapsed());
        drop(server);

        // A project that cannot be read. It says why, and never gets any further.
        let root = root.with_file_name("tried-broken");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package\nname = ").unwrap();
        let path = root.join("src/lib.rs").to_string_lossy().into_owned();
        std::fs::write(&path, "fn one() -> u32 { 1 }\n").unwrap();
        let mut server = Server::start(&mut Command::new(&program), &root.to_string_lossy(), crate::help::rust_wishes(), || {}).unwrap();
        server.follow(&path, "rust", 1, "fn one() -> u32 { 1 }\n", true);
        until(&mut server, |s, _| s.trouble.is_some().then_some(()));
        assert!(server.trouble.as_ref().is_some_and(|t| t.contains("Failed to load workspaces")), "{:?}", server.trouble);
    }

    #[test]
    #[ignore = "needs languageserver in target/servers/r"]
    fn the_r_server_answers() {
        let root = std::env::current_dir().unwrap();
        let mut command = Command::new(crate::session::find(crate::session::Language::R, "").first().expect("R is installed"));
        command.args(["--no-echo", "--no-restore", "--no-save"]).arg(format!("--file={}", root.join("assets/run/chevron_code_help.R").display()));
        command.arg("--args").arg(Path::new(&root).join("target/servers/r"));
        try_all(command, "tried.R", "r", "weeks <- c(1, 2)\n# Whether é is higher.\nunusual <- function(a,b) {\n  sum(a)>b\n}\nprint(unusual(weeks, 3))\nwee\nif (TRUE = 1) 2\n");
    }
}
