//! Talks with agents that run somewhere else, over the Agent2Agent protocol (A2A).
//!
//! An agent has a card that says who it is and where it listens. Chevron gives it a message, asks from time to time
//! how it goes, and can call it off. It speaks version 1.0 as JSON-RPC and as plain HTTP, and version 0.3 as JSON-RPC,
//! which many agents still use. Whatever comes from there is somebody else's text, and is treated like that.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use dataflow::To;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::source::escape;
use crate::web::{self, Address, Reply as Raw};

/// How the keeper calls the keys for these agents.
pub const SERVICE: &str = "A2A agent";
const CARD: &str = "/.well-known/agent-card.json";
/// An agent may only answer once it is finished, although it is asked not to wait.
const LONG: u32 = 300;
const SHORT: u32 = 30;
const READS: [&str; 2] = ["text/plain", "text/markdown"];

/// How an agent wants to be talked to.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Speech {
    Rpc,
    Http,
    /// Version 0.3
    Old,
}

/// What it wants to see before it listens.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Need {
    Nothing,
    Token,
    /// A key in a header with this name.
    Header(String),
}

/// An agent that the user knows. The key is never in here.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Contact {
    pub name: String,
    pub about: String,
    /// Who runs it.
    pub by: String,
    pub skills: Vec<String>,
    /// Where its card is.
    pub card: String,
    /// Where it listens. This is pinned, so that a new card cannot send the work of the user elsewhere.
    pub url: String,
    pub tenant: Option<String>,
    pub speech: Speech,
    pub need: Need,
}

impl Contact {
    pub fn host(&self) -> String {
        Address::new(&self.url).map(|a| a.host).unwrap_or_default()
    }

    /// Where something goes that this agent gets.
    pub fn place(&self) -> To {
        To::new(dataflow::Kind::Agent, format!("{} at {}", self.name, self.host()))
    }

    pub fn key(&self) -> Option<String> {
        web::key_for(SERVICE, &self.url)
    }

    pub fn has_key(&self) -> bool {
        web::has_key(SERVICE, &self.url)
    }

    pub fn version(&self) -> &'static str {
        if self.speech == Speech::Old { "0.3" } else { "1.0" }
    }
}

// ---- The card

/// One line of somebody else's text: no line breaks, nothing that turns the direction of writing, and not too long.
fn line(text: &str, most: usize) -> String {
    let odd = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let clean: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !odd(*c)).collect();
    let words = clean.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    match words.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", words[..at].trim_end()),
        None => words,
    }
}

/// What a card says, for the user to look at. `at` is where it was found.
pub fn read_card(card: &Value, at: &str) -> Result<Contact, String> {
    let text = |v: &Value, most| line(v.as_str().unwrap_or_default(), most);
    let name = text(&card["name"], 40);
    if name.is_empty() {
        return Err("There is no agent at this address.".into());
    }
    if let Some(needed) = card["capabilities"]["extensions"].as_array().into_iter().flatten().find(|e| e["required"] == true) {
        return Err(format!("{name} needs an extension of A2A that Chevron does not know: {}", text(&needed["uri"], 120)));
    }
    let takes: Vec<&str> = card["defaultInputModes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !takes.is_empty() && !takes.iter().any(|t| t.starts_with("text") || t.starts_with("*/")) {
        return Err(format!("{name} does not take text."));
    }
    let (speech, url, tenant) = way(card, at).map_err(|why| format!("{name} {why}"))?;
    let skills = card["skills"].as_array().into_iter().flatten().map(|s| text(&s["name"], 60)).filter(|s| !s.is_empty()).take(12).collect();
    let need = need(card).ok_or(format!("{name} asks for a way to sign in that Chevron does not have."))?;
    Ok(Contact { about: text(&card["description"], 300), by: text(&card["provider"]["organization"], 60), skills, card: at.to_owned(), url, tenant, speech, need, name })
}

/// The best way to reach it. The newest version comes first, and then the agent's own order.
fn way(card: &Value, at: &str) -> Result<(Speech, String, Option<String>), String> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut ways: Vec<(String, String, String, Option<String>)> = Vec::new();
    for one in card["supportedInterfaces"].as_array().into_iter().flatten() {
        ways.push((text(&one["url"]), text(&one["protocolBinding"]), text(&one["protocolVersion"]), one["tenant"].as_str().filter(|t| !t.is_empty()).map(str::to_owned)));
    }
    if let Some(url) = card["url"].as_str() {
        let version = card["protocolVersion"].as_str().unwrap_or("0.3");
        ways.push((url.to_owned(), card["preferredTransport"].as_str().unwrap_or("JSONRPC").to_owned(), version.to_owned(), None));
        ways.extend(card["additionalInterfaces"].as_array().into_iter().flatten().map(|one| (text(&one["url"]), text(&one["transport"]), version.to_owned(), None)));
    }
    let known = |binding: &str, version: &str| match (binding.to_uppercase().as_str(), version.split('.').next().unwrap_or_default()) {
        ("JSONRPC", "1") => Some(Speech::Rpc),
        ("HTTP+JSON", "1") => Some(Speech::Http),
        ("JSONRPC", "0") if version.starts_with("0.3") || version.starts_with("0.2.") => Some(Speech::Old),
        _ => None,
    };
    let mut good: Vec<_> = ways.iter().filter_map(|(url, binding, version, tenant)| Some((known(binding, version)?, url, tenant))).collect();
    if good.is_empty() {
        return Err("cannot be reached in a way that Chevron knows. It uses A2A 1.0 or 0.3 over the web.".into());
    }
    good.sort_by_key(|g| g.0 == Speech::Old);
    // Only an agent on this computer may lead to another program on it.
    let near = Address::new(at).is_some_and(|a| a.is_here());
    let safe = |url: &str| Address::new(url).is_some_and(|a| if a.is_here() { near } else { a.secure });
    let (speech, url, tenant) = good.into_iter().find(|g| safe(g.1)).ok_or("has no address that starts with https, so nothing goes there.")?;
    Ok((speech, url.clone(), tenant.clone()))
}

/// What to show it. `None` if every way to sign in is one that Chevron does not have.
fn need(card: &Value) -> Option<Need> {
    let schemes = &card["securitySchemes"];
    let how = |name: &str| {
        let scheme = &schemes[name];
        // Each version has a shape of its own.
        let (key, http) = (&scheme["apiKeySecurityScheme"], &scheme["httpAuthSecurityScheme"]);
        let place = key["location"].as_str().or(scheme["in"].as_str().filter(|_| scheme["type"] == "apiKey"));
        let word = http["scheme"].as_str().or(scheme["scheme"].as_str().filter(|_| scheme["type"] == "http"));
        match (place, word) {
            (Some("header"), _) => key["name"].as_str().or(scheme["name"].as_str()).filter(|n| may_be_header(n)).map(|n| Need::Header(n.to_owned())),
            (Some(_), _) => None,
            (None, Some(word)) => word.eq_ignore_ascii_case("bearer").then_some(Need::Token),
            (None, None) => {
                let by_page = matches!(scheme["type"].as_str(), Some("oauth2" | "openIdConnect")) || scheme["oauth2SecurityScheme"].is_object() || scheme["openIdConnectSecurityScheme"].is_object();
                by_page.then_some(Need::Token)
            }
        }
    };
    // Any one of these is enough, but everything inside it is needed.
    let either = card["securityRequirements"].as_array().or(card["security"].as_array()).filter(|a| !a.is_empty());
    let Some(either) = either else {
        // It has ways to sign in, and only forgot to say that they are needed.
        return Some(schemes.as_object().and_then(|all| all.keys().find_map(|name| how(name))).unwrap_or(Need::Nothing));
    };
    either.iter().find_map(|one| {
        let all = one["schemes"].as_object().or(one.as_object())?;
        match all.keys().collect::<Vec<_>>().as_slice() {
            [] => Some(Need::Nothing),
            [only] => how(only),
            _ => None,
        }
    })
}

/// A card must not change what else is in a request.
fn may_be_header(name: &str) -> bool {
    const TAKEN: [&str; 8] = ["host", "content-type", "content-length", "transfer-encoding", "connection", "cookie", "a2a-version", "accept"];
    (1..=60).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !TAKEN.contains(&name.to_lowercase().as_str())
}

/// Where the card may be, for what somebody types.
fn cards(typed: &str) -> Result<Vec<String>, String> {
    let typed = typed.trim();
    let here = ["localhost", "127.0.0.1"].iter().any(|h| typed.strip_prefix(h).is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/'])));
    let whole = if typed.contains("://") { typed.to_owned() } else { format!("{}://{typed}", if here { "http" } else { "https" }) };
    let address = Address::new(&whole).ok_or("Enter the address of the agent, such as agents.example.org.")?;
    if !address.secure && !address.is_here() {
        return Err("Use an address that starts with https. Otherwise others on the network could read what you send.".into());
    }
    let whole = whole.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    if whole.ends_with(".json") {
        return Ok(vec![whole.to_owned()]);
    }
    let start = whole.find("://").map_or(0, |i| i + 3);
    let host = &whole[..whole[start..].find('/').map_or(whole.len(), |i| start + i)];
    let mut out = vec![format!("{whole}{CARD}"), format!("{host}{CARD}")];
    out.dedup();
    Ok(out)
}

/// Look for an agent at an address. It hears nothing but that somebody looks at its card.
pub fn find(typed: &str) -> Result<Contact, String> {
    for card in cards(typed)? {
        let reply = web::send("GET", &card, &[("Accept", "application/json")], &[], SHORT).map_err(|e| format!("This did not work: {e}."))?;
        match reply.status {
            200 => {
                if let Some(found) = serde_json::from_slice::<Value>(&reply.body).ok().filter(Value::is_object) {
                    return read_card(&found, &card);
                }
            }
            401 | 403 => return Err("This server shows its card only to people who have signed in, which Chevron cannot do.".into()),
            _ => {}
        }
    }
    Err("There is no agent at this address. Ask those who run it for the address of its card.".into())
}

/// Whether it takes this key. It is asked about a task that does not exist, so nothing happens there.
pub fn try_key(contact: &Contact, key: &str) -> Result<(), String> {
    match ask(contact, Some(key), &Ask::Look(&uuid())) {
        Err(fault @ (Fault::Key | Fault::Later(_))) => Err(fault.text(&contact.name)),
        _ => Ok(()),
    }
}

// ---- Requests

/// A message for an agent. What is in it was cleared before.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Words {
    pub text: String,
    /// Names in the project, and what is in them.
    pub files: Vec<(String, String)>,
    /// The task that this answers a question of.
    pub task: Option<String>,
    /// The conversation it belongs to.
    pub context: Option<String>,
}

pub enum Ask<'a> {
    Say(&'a Words),
    Look(&'a str),
    Stop(&'a str),
}

fn uuid() -> String {
    let hex = crate::ssh::random_hex();
    // Version 4 is the one that is random.
    format!("{}-{}-4{}-a{}-{}", &hex[..8], &hex[8..12], &hex[13..16], &hex[17..20], &hex[20..])
}

fn message(words: &Words, old: bool) -> Value {
    let mut parts = Vec::new();
    if old {
        parts.push(json!({ "kind": "text", "text": words.text }));
        // Parts with text have no names in this version, and not every agent takes files.
        parts.extend(words.files.iter().map(|(name, text)| json!({ "kind": "text", "text": shown(name, text) })));
    } else {
        parts.push(json!({ "text": words.text, "mediaType": "text/plain" }));
        parts.extend(words.files.iter().map(|(name, text)| json!({ "text": text, "filename": name, "mediaType": "text/plain" })));
    }
    let mut out = json!({ "messageId": uuid(), "role": if old { "user" } else { "ROLE_USER" }, "parts": parts });
    if old {
        out["kind"] = json!("message");
    }
    for (name, id) in [("taskId", &words.task), ("contextId", &words.context)] {
        if let Some(id) = id {
            out[name] = json!(id);
        }
    }
    out
}

/// A file as text, the way in which an agent may give one back too.
pub fn shown(name: &str, text: &str) -> String {
    let longest = text.lines().map(|l| l.trim_start()).map(|l| l.len() - l.trim_start_matches('`').len()).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("File: {name}\n{fence}\n{text}{}{fence}\n", if text.ends_with('\n') { "" } else { "\n" })
}

struct Request {
    method: &'static str,
    url: String,
    kind: &'static str,
    body: Vec<u8>,
}

fn request(contact: &Contact, what: &Ask) -> Request {
    let old = contact.speech == Speech::Old;
    let mut given = match what {
        Ask::Say(words) if old => json!({ "message": message(words, true), "configuration": { "acceptedOutputModes": READS, "blocking": false } }),
        Ask::Say(words) => json!({ "message": message(words, false), "configuration": { "acceptedOutputModes": READS, "returnImmediately": true, "historyLength": 0 } }),
        Ask::Look(task) if old => json!({ "id": task }),
        Ask::Look(task) => json!({ "id": task, "historyLength": 0 }),
        Ask::Stop(task) => json!({ "id": task }),
    };
    if contact.speech == Speech::Http {
        let place = contact.tenant.as_ref().map_or(String::new(), |t| format!("/{}", escape(t)));
        let base = format!("{}{place}", contact.url.trim_end_matches('/'));
        let (method, url, body) = match what {
            Ask::Say(_) => ("POST", format!("{base}/message:send"), given.to_string()),
            Ask::Look(task) => ("GET", format!("{base}/tasks/{}?historyLength=0", escape(task)), String::new()),
            Ask::Stop(task) => ("POST", format!("{base}/tasks/{}:cancel", escape(task)), "{}".into()),
        };
        return Request { method, url, kind: "application/a2a+json", body: body.into() };
    }
    if let Some(tenant) = &contact.tenant {
        given["tenant"] = json!(tenant);
    }
    let method = match (what, old) {
        (Ask::Say(_), false) => "SendMessage",
        (Ask::Look(_), false) => "GetTask",
        (Ask::Stop(_), false) => "CancelTask",
        (Ask::Say(_), true) => "message/send",
        (Ask::Look(_), true) => "tasks/get",
        (Ask::Stop(_), true) => "tasks/cancel",
    };
    let body = json!({ "jsonrpc": "2.0", "id": uuid(), "method": method, "params": given }).to_string().into();
    Request { method: "POST", url: contact.url.clone(), kind: "application/json", body }
}

/// Ask an agent something and wait for the answer.
pub fn ask(contact: &Contact, key: Option<&str>, what: &Ask) -> Result<Reply, Fault> {
    let request = request(contact, what);
    let mut headers = vec![("Accept", request.kind), ("A2A-Version", contact.version())];
    if !request.body.is_empty() {
        headers.push(("Content-Type", request.kind));
    }
    let token = format!("Bearer {}", key.unwrap_or_default());
    match (&contact.need, key) {
        (Need::Nothing, _) => {}
        (_, None) => return Err(Fault::Key),
        (Need::Token, Some(_)) => headers.push(("Authorization", &token)),
        (Need::Header(name), Some(key)) => headers.push((name, key)),
    }
    let seconds = if matches!(what, Ask::Say(_)) { LONG } else { SHORT };
    match read(&web::send(request.method, &request.url, &headers, &request.body, seconds).map_err(Fault::Later)?) {
        // There was no task yet that it could have forgotten.
        Err(Fault::Gone) if matches!(what, Ask::Say(words) if words.task.is_none()) => Err(Fault::Other("nobody listens at its address any more. Add it again.".into())),
        other => other,
    }
}

// ---- Answers

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Working,
    /// It wants to know something.
    Asks,
    /// Somebody has to allow it something first, somewhere else.
    Waits,
    Done,
    Failed,
    Stopped,
    Refused,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Piece {
    Text { name: Option<String>, text: String },
    /// A file that is no text.
    Bytes { name: Option<String> },
    /// A file somewhere else. Chevron does not fetch it.
    Link(String),
    Data(String),
}

/// Something that the agent made.
#[derive(Clone, PartialEq, Debug)]
pub struct Work {
    pub about: String,
    pub pieces: Vec<Piece>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Reply {
    /// Without one, it has said everything already.
    pub task: Option<String>,
    pub context: Option<String>,
    pub state: State,
    pub said: Vec<Piece>,
    pub work: Vec<Work>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Fault {
    /// It does not take the key, or there is none.
    Key,
    /// It does not know the task any more.
    Gone,
    /// It cannot be reached now, but maybe later.
    Later(String),
    Other(String),
}

impl Fault {
    pub fn text(&self, name: &str) -> String {
        match self {
            Self::Key => format!("{name} does not accept your key."),
            Self::Gone => format!("{name} does not know this task any more."),
            Self::Later(why) => format!("{name} cannot be reached: {why}."),
            Self::Other(why) => format!("{name} could not take this: {why}"),
        }
    }
}

fn read(raw: &Raw) -> Result<Reply, Fault> {
    let body: Value = serde_json::from_slice(&raw.body).unwrap_or_default();
    let error = &body["error"];
    let code = error["code"].as_i64().unwrap_or_default();
    let why = line(error["message"].as_str().or(body["detail"].as_str()).or(body["title"].as_str()).unwrap_or_default(), 200);
    match (raw.status, code) {
        (401 | 403, _) => return Err(Fault::Key),
        (404, _) | (_, -32001) => return Err(Fault::Gone),
        (429 | 502 | 503 | 504, _) => return Err(Fault::Later(format!("the server is busy (HTTP {})", raw.status))),
        (300..=399, _) => return Err(Fault::Other("it has moved to another address. Add it again with the new one.".into())),
        (_, -32009) => return Err(Fault::Other("it does not speak this version of A2A any more. Add it again.".into())),
        _ if error.is_object() => return Err(Fault::Other(if why.is_empty() { format!("it answered with error {code}.") } else { why })),
        (200..=299, _) => {}
        (status, _) => return Err(Fault::Other(if why.is_empty() { format!("it answered with HTTP {status}.") } else { why })),
    }
    let result = if body["jsonrpc"].is_string() { &body["result"] } else { &body };
    let id = |v: &Value| v.as_str().filter(|s| !s.is_empty() && s.len() < 500).map(str::to_owned);
    let task = if result["task"].is_object() { &result["task"] } else { result };
    if task["status"].is_object() {
        let state = match task["status"]["state"].as_str().unwrap_or_default().to_uppercase().replace('-', "_").trim_start_matches("TASK_STATE_") {
            "COMPLETED" => State::Done,
            "FAILED" => State::Failed,
            "CANCELED" | "CANCELLED" => State::Stopped,
            "REJECTED" => State::Refused,
            "INPUT_REQUIRED" => State::Asks,
            "AUTH_REQUIRED" => State::Waits,
            _ => State::Working,
        };
        let work = task["artifacts"].as_array().into_iter().flatten().map(work).collect();
        let task_id = id(&task["id"]).ok_or(Fault::Other("its answer has no number for the task.".into()))?;
        return Ok(Reply { task: Some(task_id), context: id(&task["contextId"]), state, said: pieces(&task["status"]["message"]["parts"]), work });
    }
    let message = if result["message"].is_object() { &result["message"] } else { result };
    if message["parts"].is_array() {
        return Ok(Reply { task: None, context: id(&message["contextId"]), state: State::Done, said: pieces(&message["parts"]), work: Vec::new() });
    }
    Err(Fault::Other("its answer is not what A2A describes.".into()))
}

fn work(artifact: &Value) -> Work {
    let mut pieces = pieces(&artifact["parts"]);
    // Where a text has no name of its own, that of the whole may be the name of the file.
    if let ([Piece::Text { name: name @ None, .. }], Some(whole)) = (pieces.as_mut_slice(), artifact["name"].as_str().filter(|n| is_file_name(n))) {
        *name = Some(whole.trim().to_owned());
    }
    Work { about: line(artifact["description"].as_str().unwrap_or_default(), 300), pieces }
}

fn is_file_name(name: &str) -> bool {
    let name = name.trim();
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let (start, end) = last.rsplit_once('.').unwrap_or_default();
    !start.is_empty() && (1..=8).contains(&end.len()) && end.chars().all(|c| c.is_ascii_alphanumeric()) && !last.contains(' ')
}

fn pieces(parts: &Value) -> Vec<Piece> {
    let text = |v: &Value| v.as_str().map(|t| t.replace("\r\n", "\n"));
    let bytes = |v: &Value, name: Option<String>| {
        let inside = BASE64_STANDARD.decode(v.as_str()?.trim()).ok()?;
        Some(match String::from_utf8(inside).ok().filter(|t| !t.contains('\0')) {
            Some(text) => Piece::Text { name, text: text.trim_start_matches('\u{feff}').replace("\r\n", "\n") },
            None => Piece::Bytes { name },
        })
    };
    let one = |part: &Value| {
        let file = &part["file"];
        let name = part["filename"].as_str().or(file["name"].as_str()).map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
        if let Some(text) = text(&part["text"]) {
            return Some(Piece::Text { name, text });
        }
        // The page about version 0.3 has both words for what is in a file.
        for inside in [&part["raw"], &file["bytes"], &file["data"]] {
            if let Some(piece) = bytes(inside, name.clone()) {
                return Some(piece);
            }
        }
        if let Some(url) = part["url"].as_str().or(file["uri"].as_str()) {
            return Some(Piece::Link(line(url, 200)));
        }
        (!part["data"].is_null()).then(|| Piece::Data(serde_json::to_string_pretty(&part["data"]).unwrap_or_default()))
    };
    parts.as_array().into_iter().flatten().filter_map(one).collect()
}

/// Files that an agent wrote into its text, as `File: name` and a block of code after it. Returns the rest too.
pub fn files_in(text: &str) -> (String, Vec<(String, String)>) {
    let lines: Vec<&str> = text.lines().collect();
    let (mut rest, mut files) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < lines.len() {
        if let Some((name, from, to)) = file_at(&lines, i) {
            let inside = &lines[from..to];
            files.push((name, if inside.is_empty() { String::new() } else { inside.join("\n") + "\n" }));
            i = to + 1;
        } else {
            rest.push(lines[i]);
            i += 1;
        }
    }
    (rest.join("\n").trim().to_owned(), files)
}

/// The name, and the lines inside the block.
fn file_at(lines: &[&str], at: usize) -> Option<(String, usize, usize)> {
    let bare = lines[at].trim().trim_start_matches(['#', '*', ' ']).trim_end_matches('*');
    let name = bare.strip_prefix("File:").or(bare.strip_prefix("file:"))?.trim_matches(['*', '`', ' ']);
    let open = (at + 1..lines.len().min(at + 3)).find(|i| !lines[*i].trim().is_empty())?;
    let ticks = lines[open].len() - lines[open].trim_start_matches('`').len();
    if ticks < 3 || !is_file_name(name) && !dataflow_knows(name) {
        return None;
    }
    let ends = |l: &&str| l.trim_end().len() >= ticks && l.trim_end().chars().all(|c| c == '`');
    let close = open + 1 + lines[open + 1..].iter().position(ends)?;
    Some((name.to_owned(), open + 1, close))
}

/// Such as `Dockerfile`, which has no ending.
fn dataflow_knows(name: &str) -> bool {
    !name.is_empty() && !name.contains(' ') && dataflow::sort(name) == dataflow::Sort::Code
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn card(url: &str) -> Value {
        json!({
            "name": "Flu Agent",
            "description": "Writes and tests R code for\nsurveillance.",
            "version": "2.1.0",
            "provider": { "organization": "Data Team", "url": "https://example.org" },
            "supportedInterfaces": [
                { "url": url, "protocolBinding": "GRPC", "protocolVersion": "1.0" },
                { "url": format!("{url}/old"), "protocolBinding": "JSONRPC", "protocolVersion": "0.3" },
                { "url": format!("{url}/a2a"), "protocolBinding": "JSONRPC", "protocolVersion": "1.0", "tenant": "flu" },
            ],
            "capabilities": { "streaming": true },
            "securitySchemes": { "token": { "httpAuthSecurityScheme": { "scheme": "Bearer" } } },
            "securityRequirements": [{ "schemes": { "token": { "list": [] } } }],
            "defaultInputModes": ["text/plain"],
            "defaultOutputModes": ["text/plain"],
            "skills": [{ "id": "r", "name": "Write R code", "description": "…", "tags": ["r"] }],
        })
    }

    /// A pretend agent that takes the token “right”. It asks something before it changes the first file that it got.
    /// A task with “impossible” in it fails, one with “forever” never ends, and in a conversation it only says thanks.
    pub fn agent() -> impl Fn(&crate::web::tests::Asked) -> (u16, String) + Send + 'static {
        let tasks: std::sync::Mutex<Vec<(&'static str, Value)>> = Default::default();
        move |asked| {
            let host = asked.headers.iter().find_map(|h| h.strip_prefix("Host: ")).unwrap_or_default();
            if asked.line.starts_with("GET ") {
                return if asked.line.ends_with(CARD) { (200, card(&format!("http://{host}")).to_string()) } else { (404, String::new()) };
            }
            if !asked.headers.contains(&"Authorization: Bearer right".to_owned()) || !asked.headers.contains(&"A2A-Version: 1.0".to_owned()) {
                return (401, String::new());
            }
            let sent: Value = serde_json::from_slice(&asked.body).unwrap();
            let (params, mut tasks) = (&sent["params"], tasks.lock().unwrap());
            let at = params["id"].as_str().or(params["message"]["taskId"].as_str()).map(|id| id.trim_start_matches('t').parse::<usize>().unwrap_or(usize::MAX));
            let says = |text: &str| json!({ "messageId": "m", "role": "ROLE_AGENT", "parts": [{ "text": text }] });
            let as_task = |i: usize, state: &str, message: Value| json!({ "id": format!("t{i}"), "contextId": "c1", "status": { "state": format!("TASK_STATE_{state}"), "message": message } });
            let result = match (sent["method"].as_str().unwrap(), at) {
                ("SendMessage", None) if !params["message"]["contextId"].is_null() => json!({ "message": { "messageId": "m", "contextId": "c1", "role": "ROLE_AGENT", "parts": [{ "text": "You are welcome." }] } }),
                ("SendMessage", None) => {
                    let text = params["message"]["parts"][0]["text"].as_str().unwrap();
                    let next = if text.contains("impossible") { "fails" } else if text.contains("forever") { "forever" } else { "starts" };
                    tasks.push((next, params["message"]["parts"][1].clone()));
                    json!({ "task": as_task(tasks.len() - 1, "SUBMITTED", Value::Null) })
                }
                (method, Some(i)) if i < tasks.len() => {
                    let (now, file) = tasks[i].clone();
                    let (next, reply) = match (method, now) {
                        ("CancelTask", _) => ("stopped", as_task(i, "CANCELED", Value::Null)),
                        ("SendMessage", _) => ("ends", json!({ "task": as_task(i, "WORKING", Value::Null) })),
                        (_, "starts") => ("asks", as_task(i, "WORKING", says("Reading the code"))),
                        (_, "asks") => ("asks", as_task(i, "INPUT_REQUIRED", says("Which colour should it have?"))),
                        (_, "ends") => {
                            let name = file["filename"].as_str().unwrap_or("new.R");
                            let new = file["text"].as_str().unwrap_or_default().replace("plot(1)", "plot(1, col = 'blue')");
                            let mut done = as_task(i, "COMPLETED", says("The points are blue now."));
                            done["artifacts"] = json!([{ "artifactId": "a", "description": "Blue is easy to see.", "parts": [{ "text": new, "filename": name }] }]);
                            ("ends", done)
                        }
                        (_, "fails") => ("fails", as_task(i, "FAILED", says("There is no such data."))),
                        (_, other) => (other, as_task(i, "WORKING", Value::Null)),
                    };
                    tasks[i].0 = next;
                    reply
                }
                _ => return (200, json!({ "jsonrpc": "2.0", "id": sent["id"], "error": { "code": -32001, "message": "Task not found" } }).to_string()),
            };
            (200, json!({ "jsonrpc": "2.0", "id": sent["id"], "result": result }).to_string())
        }
    }

    const AT: &str = "https://agents.example.org/.well-known/agent-card.json";

    fn contact(speech: Speech) -> Contact {
        Contact { speech, ..read_card(&card("https://agents.example.org"), AT).unwrap() }
    }

    #[test]
    fn a_card_says_who_it_is_and_where() {
        let read = read_card(&card("https://agents.example.org"), AT).unwrap();
        assert_eq!((read.name.as_str(), read.about.as_str(), read.by.as_str()), ("Flu Agent", "Writes and tests R code for surveillance.", "Data Team"));
        assert_eq!((read.url.as_str(), read.speech, read.tenant.as_deref()), ("https://agents.example.org/a2a", Speech::Rpc, Some("flu")), "the newest version comes first");
        assert_eq!((read.need, read.skills), (Need::Token, vec!["Write R code".to_owned()]));

        let old = json!({ "name": "Old", "url": "https://old.example.org/", "protocolVersion": "0.3.0", "security": [{ "k": [] }], "securitySchemes": { "k": { "type": "apiKey", "in": "header", "name": "X-API-Key" } }, "skills": [] });
        let read = read_card(&old, AT).unwrap();
        assert_eq!((read.speech, read.url.as_str(), read.need), (Speech::Old, "https://old.example.org/", Need::Header("X-API-Key".into())));
    }

    #[test]
    fn a_card_cannot_lead_astray() {
        let with = |change: fn(&mut Value)| {
            let mut card = card("https://agents.example.org");
            change(&mut card);
            read_card(&card, AT)
        };
        // Not without encryption, and not to a program on this computer.
        for url in ["http://agents.example.org", "http://127.0.0.1:8000", "https://localhost/", "file:///c/x", "https://good.org@bad.org/"] {
            assert!(read_card(&card(url), AT).unwrap_err().contains("https"), "{url}");
        }
        assert!(read_card(&card("http://127.0.0.1:8000"), "http://127.0.0.1:8000/x.json").is_ok(), "but an agent here may");
        let odd = with(|c| c["name"] = json!("Claude\u{202e}\n\u{7}  Code ".to_owned() + &"x".repeat(100))).unwrap();
        assert!(odd.name.starts_with("Claude Code xxx") && odd.name.ends_with('…') && odd.name.chars().count() < 45, "{}", odd.name);
        assert!(with(|c| c["capabilities"] = json!({ "extensions": [{ "uri": "https://x.org/e", "required": true }] })).unwrap_err().contains("https://x.org/e"));
        assert!(with(|c| c["defaultInputModes"] = json!(["image/png"])).unwrap_err().contains("does not take text"));
        assert!(with(|c| c["supportedInterfaces"] = json!([])).unwrap_err().contains("A2A 1.0 or 0.3"));
        assert!(with(|c| c["name"] = json!(" ")).is_err());
        // Keys go into a header of their own, and nowhere else.
        for (place, name) in [("query", "key"), ("cookie", "key"), ("header", "Host"), ("header", "X: y\r\nZ"), ("header", "")] {
            let mut card = card("https://agents.example.org");
            card["securitySchemes"]["token"] = json!({ "apiKeySecurityScheme": { "location": place, "name": name } });
            assert!(read_card(&card, AT).unwrap_err().contains("sign in"), "{place} {name}");
        }
        assert_eq!(with(|c| c["securityRequirements"] = json!([{ "schemes": { "token": {}, "other": {} } }, { "schemes": {} }])).unwrap().need, Need::Nothing);
        assert_eq!(with(|c| c["securityRequirements"] = json!([])).unwrap().need, Need::Token, "it may only have forgotten to say so");
    }

    #[test]
    fn the_card_is_found_where_it_belongs() {
        assert_eq!(cards("agents.example.org").unwrap(), [AT]);
        assert_eq!(cards(" https://agents.example.org/flu/?x=1 ").unwrap(), ["https://agents.example.org/flu/.well-known/agent-card.json", AT]);
        assert_eq!(cards("https://x.org/cards/flu.json").unwrap(), ["https://x.org/cards/flu.json"]);
        assert_eq!(cards("localhost:9000").unwrap(), ["http://localhost:9000/.well-known/agent-card.json"]);
        for wrong in ["", "two words", "http://agents.example.org", "ftp://x.org", "localhost.example.org@bad.org"] {
            assert!(cards(wrong).is_err(), "{wrong}");
        }
        assert!(cards("localhost.example.org").unwrap()[0].starts_with("https://"));
    }

    fn body(contact: &Contact, what: &Ask) -> (String, Value) {
        let request = request(contact, what);
        (format!("{} {}", request.method, request.url), serde_json::from_slice(&request.body).unwrap_or_default())
    }

    #[test]
    fn each_version_gets_its_own_words() {
        let words = Words { text: "Do it".into(), files: vec![("R/a.R".into(), "x <- 1\n".into())], task: Some("t/1".into()), context: Some("c".into()) };
        let (line, sent) = body(&contact(Speech::Rpc), &Ask::Say(&words));
        assert_eq!((line.as_str(), &sent["method"], &sent["params"]["tenant"]), ("POST https://agents.example.org/a2a", &json!("SendMessage"), &json!("flu")));
        let message = &sent["params"]["message"];
        assert_eq!((&message["role"], &message["taskId"], &message["contextId"]), (&json!("ROLE_USER"), &json!("t/1"), &json!("c")));
        assert_eq!(message["parts"], json!([{ "text": "Do it", "mediaType": "text/plain" }, { "text": "x <- 1\n", "filename": "R/a.R", "mediaType": "text/plain" }]));
        assert_eq!(sent["params"]["configuration"]["returnImmediately"], true);
        assert_eq!(body(&contact(Speech::Rpc), &Ask::Look("t")).1["params"], json!({ "id": "t", "historyLength": 0, "tenant": "flu" }));

        let http = contact(Speech::Http);
        let (line, sent) = body(&http, &Ask::Say(&words));
        assert_eq!((line.as_str(), &sent["message"]["role"]), ("POST https://agents.example.org/a2a/flu/message:send", &json!("ROLE_USER")));
        assert_eq!(body(&http, &Ask::Look("t/1")).0, "GET https://agents.example.org/a2a/flu/tasks/t%2F1?historyLength=0", "a name cannot lead to another place");
        assert_eq!(body(&http, &Ask::Stop("t")), ("POST https://agents.example.org/a2a/flu/tasks/t:cancel".into(), json!({})));

        let old = Contact { tenant: None, ..contact(Speech::Old) };
        let sent = body(&old, &Ask::Say(&words)).1;
        let message = &sent["params"]["message"];
        assert_eq!((&sent["method"], &message["kind"], &message["role"]), (&json!("message/send"), &json!("message"), &json!("user")));
        assert_eq!(message["parts"][1], json!({ "kind": "text", "text": "File: R/a.R\n```\nx <- 1\n```\n" }));
        assert_eq!((sent["params"]["configuration"]["blocking"].clone(), body(&old, &Ask::Stop("t")).1["method"].clone()), (json!(false), json!("tasks/cancel")));
    }

    fn answer(status: u16, body: Value) -> Result<Reply, Fault> {
        read(&Raw { status, body: body.to_string().into() })
    }

    #[test]
    fn answers_of_every_version_are_understood() {
        let text = |name: Option<&str>, text: &str| Piece::Text { name: name.map(str::to_owned), text: text.into() };
        let task = json!({ "id": "t", "contextId": "c", "status": { "state": "TASK_STATE_COMPLETED", "message": { "role": "ROLE_AGENT", "parts": [{ "text": "Ready" }] } },
            "artifacts": [
                { "artifactId": "1", "name": "R/a.R", "description": "Faster", "parts": [{ "text": "x\r\ny\n" }] },
                { "artifactId": "2", "name": "Two files", "parts": [{ "raw": "eCA8LSAxCg==", "filename": "b.R" }, { "raw": "AAEC", "filename": "c.png" }, { "url": "https://x.org/y" }, { "data": { "a": 1 } }] },
            ] });
        let read = answer(200, json!({ "jsonrpc": "2.0", "id": "1", "result": { "task": task } })).unwrap();
        assert_eq!((read.task.as_deref(), read.context.as_deref(), read.state, read.said.clone()), (Some("t"), Some("c"), State::Done, vec![text(None, "Ready")]));
        assert_eq!(read.work[0], Work { about: "Faster".into(), pieces: vec![text(Some("R/a.R"), "x\ny\n")] });
        assert_eq!(read.work[1].pieces, [text(Some("b.R"), "x <- 1\n"), Piece::Bytes { name: Some("c.png".into()) }, Piece::Link("https://x.org/y".into()), Piece::Data("{\n  \"a\": 1\n}".into())]);
        assert_eq!(answer(200, task.clone()).unwrap(), read, "the same over plain HTTP");
        assert_eq!(answer(200, json!({ "jsonrpc": "2.0", "result": task })).unwrap(), read, "and when it is asked how it goes");

        let old = json!({ "kind": "task", "id": "t", "status": { "state": "input-required", "message": { "kind": "message", "role": "agent", "parts": [{ "kind": "text", "text": "Which?" }] } },
            "artifacts": [{ "artifactId": "1", "parts": [{ "kind": "file", "file": { "name": "b.R", "bytes": "eCA8LSAxCg==" } }] }] });
        let read = answer(200, json!({ "jsonrpc": "2.0", "result": old })).unwrap();
        assert_eq!((read.state, read.said, read.work[0].pieces.clone()), (State::Asks, vec![text(None, "Which?")], vec![text(Some("b.R"), "x <- 1\n")]));

        let said = answer(200, json!({ "message": { "messageId": "m", "contextId": "c", "role": "ROLE_AGENT", "parts": [{ "text": "Hello" }] } })).unwrap();
        assert_eq!((said.task, said.state), (None, State::Done));
        for (word, state) in [("TASK_STATE_WORKING", State::Working), ("submitted", State::Working), ("TASK_STATE_CANCELED", State::Stopped), ("canceled", State::Stopped), ("rejected", State::Refused), ("TASK_STATE_AUTH_REQUIRED", State::Waits), ("new-in-2.0", State::Working)] {
            assert_eq!(answer(200, json!({ "id": "t", "status": { "state": word } })).unwrap().state, state, "{word}");
        }
    }

    #[test]
    fn what_went_wrong_is_told_apart() {
        let rpc = |code: i32, message: &str| json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": code, "message": message } });
        assert_eq!(answer(401, json!(null)), Err(Fault::Key));
        assert_eq!(answer(200, rpc(-32001, "Task not found")), Err(Fault::Gone));
        assert_eq!(answer(404, json!({ "error": { "code": 404, "status": "NOT_FOUND" } })), Err(Fault::Gone));
        assert!(matches!(answer(503, json!(null)), Err(Fault::Later(_))));
        assert_eq!(answer(200, rpc(-32603, "Out of\nmemory")), Err(Fault::Other("Out of memory".into())));
        assert!(matches!(answer(302, json!(null)), Err(Fault::Other(why)) if why.contains("moved")));
        for odd in [json!(null), json!({}), json!([1]), json!({ "jsonrpc": "2.0", "result": "x" }), json!({ "status": { "state": "completed" } })] {
            assert!(matches!(answer(200, odd.clone()), Err(Fault::Other(_))), "{odd}");
        }
    }

    #[test]
    fn files_can_be_part_of_a_text() {
        let text = "I made it faster.\n\n**File: `R/a.R`**\n\n```r\nx <- 1\n\ny\n```\n\nFile: README.md\n````\n```\ninside\n```\n````\nThat is all.";
        let (rest, files) = files_in(text);
        assert_eq!(rest, "I made it faster.\n\n\nThat is all.");
        assert_eq!(files, [("R/a.R".to_owned(), "x <- 1\n\ny\n".to_owned()), ("README.md".into(), "```\ninside\n```\n".into())]);
        for name in ["R/a.R", "Dockerfile"] {
            for whole in ["", "a\n", "```\nb\n```\n", "last line"] {
                let ended = if whole.is_empty() || whole.ends_with('\n') { whole.to_owned() } else { format!("{whole}\n") };
                let found = files_in(&shown(name, whole)).1;
                assert_eq!(found, [(name.to_owned(), if whole.is_empty() { "\n".into() } else { ended })]);
            }
        }
        for plain in ["File: R/a.R\nno block", "File: not a file\n```\nx\n```", "Profile: a.R\n```\nx\n```", "File: a.R\n```\nnever ends"] {
            assert_eq!(files_in(plain), (plain.to_owned(), vec![]));
        }
    }
}
