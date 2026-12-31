//! Asks a model something, and reads its answer while it is still being written.
//!
//! This is the Messages API of Anthropic. Microsoft Foundry and Amazon Bedrock offer it for Claude, and Ollama for
//! the models on a computer. The answer comes as a stream of events, one line of JSON for each. What a model said is
//! sent back exactly as it came with the next question, because some models refuse to go on if a letter of it is
//! different.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use crate::web::{self, Cut};

/// Models that think say nothing for a while, but the server still sends a sign of life every half minute.
/// Ollama may have to read one from the disk first, which takes longer.
const SILENCE: u32 = 180;
const SILENCE_OLLAMA: u32 = 900;

/// Where a model is, and how to ask it.
#[derive(Clone)]
pub struct Line {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub model: String,
    /// It is Ollama, where nobody pays for tokens, but where a model may take long to begin.
    pub ollama: bool,
}

impl Line {
    /// Some servers repeat what they were sent. The key must not get onto the screen or into the audit log that way,
    /// and the log can't know a key that is only being tried.
    pub fn hide_key(&self, said: &str) -> String {
        let keys = self.headers.iter().filter(|(name, key)| name.ends_with("api-key") && !key.is_empty());
        keys.fold(said.to_owned(), |said, (_, key)| said.replace(key.as_str(), dataflow::LEFT_OUT))
    }

    /// What a server says about an error, short and without the key. It is made short last, or half a key could stay.
    pub fn complaint(&self, body: &[u8]) -> String {
        self.hide_key(&complaint(body)).chars().take(400).collect::<String>().trim().to_owned()
    }
}

/// One part of a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// From us.
    Ours(Value),
    /// From the model, letter by letter.
    Its(String),
}

/// A tool that the model wants to use. The input is missing if it was not JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: String,
    pub tool: String,
    pub input: Option<Value>,
}

/// How many tokens an answer took.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Used {
    /// Everything that the model read, also what it still knew.
    pub read: u64,
    /// The part of it that the server had kept from before, which costs much less.
    pub kept: u64,
    pub wrote: u64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Answer {
    pub blocks: Vec<Block>,
    pub calls: Vec<Call>,
    /// Why it ended, in the server's words.
    pub end: String,
    pub used: Used,
}

#[derive(Debug, PartialEq)]
pub enum Fault {
    Stopped,
    /// The server is out of reach, or the connection broke.
    Away(String),
    /// The server does not want to. `status` is 0 if it changed its mind in the middle of an answer.
    Refused { status: u16, later: Option<u64>, said: String },
}

impl From<Cut> for Fault {
    fn from(cut: Cut) -> Self {
        match cut {
            Cut::Stopped => Self::Stopped,
            Cut::Broken(why) => Self::Away(why),
        }
    }
}

/// Send a request, and pass on each piece of text as soon as it is there.
pub fn ask(line: &Line, body: &str, stop: &Arc<AtomicBool>, say: &mut dyn FnMut(&str)) -> Result<Answer, Fault> {
    let headers: Vec<(&str, &str)> = line.headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
    let mut stream = web::stream("POST", &line.url, &headers, body.as_bytes(), if line.ollama { SILENCE_OLLAMA } else { SILENCE }, stop)?;
    if stream.status != 200 {
        let (status, later) = (stream.status, stream.later);
        return Err(Fault::Refused { status, later, said: line.complaint(&stream.rest()?) });
    }
    let mut reader = Reader::default();
    let mut rest = Vec::new();
    while let Some(more) = stream.more()? {
        rest.extend(more);
        // A letter may be cut in two, but never a line.
        while let Some(end) = rest.iter().position(|b| *b == b'\n') {
            let text: Vec<u8> = rest.drain(..=end).collect();
            if let Some(event) = text.strip_prefix(b"data:").and_then(|l| serde_json::from_slice::<Value>(l).ok()) {
                if event["type"] == "error" {
                    return Err(Fault::Refused { status: 0, later: None, said: line.complaint(event.to_string().as_bytes()) });
                }
                reader.hear(&event, say);
            }
        }
        if reader.finished {
            break;
        }
    }
    if !reader.finished {
        return Err(Fault::Away("the connection ended in the middle of the answer".into()));
    }
    Ok(reader.answer)
}

/// Each server has its own form for errors.
fn complaint(body: &[u8]) -> String {
    let json: Value = serde_json::from_slice(body).unwrap_or_default();
    let said = [&json["error"]["message"], &json["message"], &json["Message"], &json["error"]].into_iter().find_map(Value::as_str);
    let said = said.map_or_else(|| if json.is_null() { String::from_utf8_lossy(body).into_owned() } else { String::new() }, str::to_owned);
    said.chars().filter(|c| !c.is_control() || *c == '\n').collect()
}

/// Puts the pieces together.
#[derive(Default)]
struct Reader {
    answer: Answer,
    /// The part that is being written, and the text of it that is not JSON yet.
    now: Value,
    text: String,
    sign: String,
    /// It has said something, so the next text needs a gap.
    said: bool,
    finished: bool,
}

impl Reader {
    fn hear(&mut self, event: &Value, say: &mut dyn FnMut(&str)) {
        match event["type"].as_str().unwrap_or("") {
            "message_start" => self.count(&event["message"]["usage"]),
            "content_block_start" => {
                self.now = event["content_block"].clone();
                (self.text, self.sign) = (String::new(), String::new());
                // Usually nothing. Some servers send the beginning with it.
                let first = match self.now["type"].as_str() {
                    Some("text") => self.now["text"].as_str().unwrap_or("").to_owned(),
                    Some("thinking") => self.now["thinking"].as_str().unwrap_or("").to_owned(),
                    _ => String::new(),
                };
                self.add(&first, say);
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                let get = |name: &str| delta[name].as_str().unwrap_or("");
                match delta["type"].as_str().unwrap_or("") {
                    "text_delta" => self.add(get("text"), say),
                    "thinking_delta" => self.add(get("thinking"), say),
                    "input_json_delta" => self.add(get("partial_json"), say),
                    "signature_delta" => self.sign.push_str(get("signature")),
                    _ => {}
                }
            }
            "content_block_stop" => self.close(),
            "message_delta" => {
                self.count(&event["usage"]);
                if let Some(end) = event["delta"]["stop_reason"].as_str() {
                    self.answer.end = end.to_owned();
                }
            }
            "message_stop" => self.finished = true,
            _ => {}
        }
    }

    fn add(&mut self, text: &str, say: &mut dyn FnMut(&str)) {
        if self.now["type"] == "text" && !text.is_empty() {
            if self.text.is_empty() && self.said {
                say("\n\n");
            }
            say(text);
            self.said = true;
        }
        self.text.push_str(text);
    }

    fn close(&mut self) {
        let mut block = std::mem::take(&mut self.now);
        let text = std::mem::take(&mut self.text);
        match block["type"].as_str().unwrap_or("") {
            // Servers don't take back a text without any words.
            "text" if text.trim().is_empty() => return,
            "text" => block["text"] = json!(text),
            "thinking" => {
                block["thinking"] = json!(text);
                if !self.sign.is_empty() {
                    block["signature"] = json!(self.sign);
                }
            }
            "tool_use" => {
                let text = if text.trim().is_empty() { block["input"].as_object().map_or("{}".into(), |i| json!(i).to_string()) } else { text };
                let input: Option<Value> = serde_json::from_str(&text).ok().filter(Value::is_object);
                let name = |key: &str| block[key].as_str().unwrap_or("").to_owned();
                self.answer.calls.push(Call { id: name("id"), tool: name("name"), input: input.clone() });
                // The order of the fields stays as the model wrote it.
                let text = if input.is_some() { text } else { "{}".into() };
                let mut head = block.as_object().cloned().unwrap_or_default();
                head.remove("input");
                let mut whole = Value::Object(head).to_string();
                whole.truncate(whole.len() - 1);
                self.answer.blocks.push(Block::Its(format!("{whole},\"input\":{text}}}")));
                return;
            }
            "" => return,
            _ => {}
        }
        self.answer.blocks.push(Block::Its(block.to_string()));
    }

    /// Later numbers take the place of earlier ones, and what is missing stays.
    fn count(&mut self, usage: &Value) {
        let get = |name: &str| usage[name].as_u64();
        let used = &mut self.answer.used;
        if let Some(fresh) = get("input_tokens") {
            used.kept = get("cache_read_input_tokens").unwrap_or(0);
            used.read = fresh + used.kept + get("cache_creation_input_tokens").unwrap_or(0);
        }
        used.wrote = get("output_tokens").unwrap_or(used.wrote);
    }
}

#[cfg(any(test, feature = "shot"))]
pub mod pretend {
    use super::*;

    /// The events of an answer with these parts, as a server sends them. Texts come in two pieces.
    pub fn events(parts: &[Value], end: &str) -> String {
        let mut out = String::new();
        let mut add = |event: Value| out.push_str(&format!("event: {}\r\ndata: {event}\r\n\r\n", event["type"].as_str().unwrap()));
        add(json!({ "type": "message_start", "message": { "role": "assistant", "content": [], "usage": { "input_tokens": 200, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 34, "output_tokens": 1 } } }));
        add(json!({ "type": "ping" }));
        for (index, part) in parts.iter().enumerate() {
            let mut empty = part.clone();
            let (kind, field, whole) = match part["type"].as_str().unwrap() {
                "text" => ("text_delta", "text", part["text"].as_str().unwrap().to_owned()),
                "thinking" => ("thinking_delta", "thinking", part["thinking"].as_str().unwrap().to_owned()),
                _ => ("input_json_delta", "partial_json", part["input"].as_str().map_or_else(|| part["input"].to_string(), str::to_owned)),
            };
            match kind {
                "input_json_delta" => empty["input"] = json!({}),
                _ => empty[field] = json!(""),
            }
            let sign = empty.as_object_mut().unwrap().remove("signature");
            add(json!({ "type": "content_block_start", "index": index, "content_block": empty }));
            let middle = (0..=whole.len() / 2).rev().find(|i| whole.is_char_boundary(*i)).unwrap();
            for piece in [&whole[..middle], &whole[middle..]] {
                add(json!({ "type": "content_block_delta", "index": index, "delta": { "type": kind, field: piece } }));
            }
            if let Some(sign) = sign {
                add(json!({ "type": "content_block_delta", "index": index, "delta": { "type": "signature_delta", "signature": sign } }));
            }
            add(json!({ "type": "content_block_stop", "index": index }));
        }
        add(json!({ "type": "message_delta", "delta": { "stop_reason": end }, "usage": { "output_tokens": 56 } }));
        add(json!({ "type": "message_stop" }));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::pretend::events;
    use super::*;
    use crate::web::tests::pretend;

    fn line(url: &str) -> Line {
        Line { url: format!("{url}/v1/messages"), headers: vec![("x-api-key", "the key".into())], model: "m".into(), ollama: true }
    }

    fn told(status: u16, text: String) -> (Result<Answer, Fault>, Vec<String>) {
        let (url, _) = pretend(move |_| (status, text.clone()));
        let mut said = Vec::new();
        let answer = ask(&line(&url), "{}", &Arc::default(), &mut |t| said.push(t.to_owned()));
        (answer, said)
    }

    #[test]
    fn an_answer_is_put_together_and_kept_as_it_came() {
        let parts = [
            json!({ "type": "thinking", "thinking": "Hm, né", "signature": "abc==" }),
            json!({ "type": "text", "text": "Zürich first" }),
            json!({ "type": "text", "text": "  " }),
            json!({ "type": "text", "text": "then more" }),
            // Written in an order that is not the one of the alphabet.
            json!({ "type": "tool_use", "id": "t1", "name": "read_file", "caller": { "type": "direct" }, "input": "{\"path\": \"b.R\", \"from_line\": 3}" }),
            json!({ "type": "tool_use", "id": "t2", "name": "check_guide", "input": "" }),
            json!({ "type": "tool_use", "id": "t3", "name": "read_file", "input": "{\"path\": \"b" }),
        ];
        let (answer, said) = told(200, events(&parts, "tool_use"));
        let answer = answer.unwrap();
        assert_eq!(said.concat(), "Zürich first\n\n  \n\nthen more");
        assert_eq!(answer.end, "tool_use");
        assert_eq!(answer.used, Used { read: 1234, kept: 1000, wrote: 56 });
        assert_eq!(
            answer.calls,
            [
                Call { id: "t1".into(), tool: "read_file".into(), input: Some(json!({ "path": "b.R", "from_line": 3 })) },
                Call { id: "t2".into(), tool: "check_guide".into(), input: Some(json!({})) },
                Call { id: "t3".into(), tool: "read_file".into(), input: None },
            ]
        );
        let its: Vec<&str> = answer.blocks.iter().map(|b| if let Block::Its(text) = b { text.as_str() } else { panic!() }).collect();
        assert_eq!(its.len(), 6, "a text without words is not sent back");
        assert_eq!(serde_json::from_str::<Value>(its[0]).unwrap(), parts[0]);
        assert!(its[3].ends_with(r#""input":{"path": "b.R", "from_line": 3}}"#) && its[3].contains(r#""caller":{"type":"direct"}"#), "{}", its[3]);
        assert!(its[4].ends_with(r#""input":{}}"#) && its[5].ends_with(r#""input":{}}"#));
        assert!(its.iter().all(|t| serde_json::from_str::<Value>(t).is_ok()));
    }

    #[test]
    fn errors_come_in_many_forms() {
        for (status, body, says) in [
            (401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#, "invalid x-api-key"),
            (404, r#"{"error":{"code":"DeploymentNotFound","message":"No such deployment"}}"#, "No such deployment"),
            (403, r#"{"message":"The security token is invalid"}"#, "The security token is invalid"),
            (404, r#"{"error":"model 'x' not found"}"#, "model 'x' not found"),
            (502, "<html>Bad gateway</html>", "<html>Bad gateway</html>"),
        ] {
            assert_eq!(told(status, body.into()).0, Err(Fault::Refused { status, later: None, said: says.into() }));
        }
        let whole = events(&[json!({ "type": "text", "text": "Hello there" })], "end_turn");
        let half = whole[..whole.find("content_block_stop").unwrap()].to_owned();
        let (answer, said) = told(200, half.clone());
        assert!(matches!(answer, Err(Fault::Away(_))), "{answer:?}");
        assert_eq!(said.concat(), "Hello there");
        let (answer, _) = told(200, half + "x\n\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n");
        assert_eq!(answer, Err(Fault::Refused { status: 0, later: None, said: "Overloaded".into() }));
    }
}
