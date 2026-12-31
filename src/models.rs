//! The models that Chevron's own agent can work with: where each of them is, and the sheet to connect one.
//!
//! The settings know only names. The system's keeper has the keys, one for each place.

use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent::Agent;
use crate::app::{App, Dialog, Event};
use crate::foundry;
use crate::settings::Settings;
use crate::talk::{Fault, Line};
use crate::web::{self, Address};

/// How long a model may take to answer the first question, in seconds. One on this computer may have to be loaded.
const PATIENCE: u32 = 240;
const OLLAMA: &str = "http://127.0.0.1:11434";
/// Follows an explanation, except on the sheet itself.
const LOOK: &str = " Look at “Connect a Model…”.";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    #[default]
    Foundry,
    Bedrock,
    Ollama,
}

impl Service {
    pub const ALL: [Self; 3] = [Self::Foundry, Self::Bedrock, Self::Ollama];

    pub fn name(self) -> &'static str {
        match self {
            Self::Foundry => foundry::NAME,
            Self::Bedrock => "Amazon Bedrock",
            Self::Ollama => "Ollama",
        }
    }

    pub fn needs_key(self) -> bool {
        self != Self::Ollama
    }

    /// What the keeper calls it. These keys are the agent's own, so that disconnecting something else leaves them alone.
    fn keeper(self) -> String {
        format!("{} for {}", self.name(), Agent::Own.name())
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct Model {
    pub service: Service,
    /// The resource, the region, or the address, whichever tells one place of the service from another.
    pub at: String,
    /// What it is called there.
    pub name: String,
    /// Goes up when it is connected again, so that an agent that is running learns about another key.
    pub version: u64,
}

impl Model {
    /// For drawing, see `web::has_key`.
    fn has_key(&self) -> bool {
        self.service.needs_key() && web::has_key(&self.service.keeper(), &self.at)
    }

    pub fn key(&self) -> Option<String> {
        self.service.needs_key().then(|| web::key_for(&self.service.keeper(), &self.at)).flatten().filter(|k| !k.is_empty())
    }

    /// Whether both are the same model in the same place.
    fn is(&self, other: &Self) -> bool {
        self.is_beside(other) && self.name == other.name
    }

    fn is_beside(&self, other: &Self) -> bool {
        self.service == other.service && self.at == other.at
    }

    /// Where it is, for the user.
    pub fn place(&self) -> String {
        match self.service {
            Service::Ollama if self.is_away() => "the cloud of Ollama".into(),
            Service::Ollama if self.is_here() => "Ollama on this computer".into(),
            _ => format!("{} ({})", self.service.name(), self.at),
        }
    }

    /// Ollama passes the questions for some models on to its own servers. It says so in their names.
    fn is_away(&self) -> bool {
        self.service == Service::Ollama && (self.name.ends_with("-cloud") || self.name.ends_with(":cloud"))
    }

    fn is_here(&self) -> bool {
        self.service == Service::Ollama && Address::new(&self.at).is_some_and(|a| a.is_here())
    }

    /// How to ask it, or why that is not possible.
    pub fn line(&self) -> Result<Line, String> {
        let key = self.key();
        if self.service.needs_key() && key.is_none() {
            return Err(format!("The key for {} is not here any more. Enter it again under “Connect a Model…”.", self.place()));
        }
        Ok(self.with(key))
    }

    fn with(&self, key: Option<String>) -> Line {
        let at = &self.at;
        let (url, name, version) = match self.service {
            Service::Foundry => (format!("https://{at}.services.ai.azure.com/anthropic/v1/messages"), "api-key", "2026-10-21"),
            // Older models there know only this version, and for what Chevron asks both are the same.
            Service::Bedrock => (format!("https://bedrock-mantle.{at}.api.aws/anthropic/v1/messages"), "x-api-key", "2023-06-01"),
            Service::Ollama => (format!("{at}/v1/messages"), "", "2023-06-01"),
        };
        let mut headers = vec![("Content-Type", "application/json".to_owned()), ("anthropic-version", version.to_owned())];
        headers.extend(key.filter(|_| !name.is_empty()).map(|key| (name, key)));
        Line { url, headers, model: self.name.clone(), ollama: self.service == Service::Ollama }
    }

    /// What went wrong, and what the user can do about it.
    pub fn explain(&self, fault: &Fault) -> String {
        let (place, name) = (self.place(), &self.name);
        let (what, said) = match fault {
            Fault::Stopped => return "Stopped.".into(),
            Fault::Away(why) if self.is_here() => ("Ollama does not answer on this computer. Start it, and ask again.".to_owned(), why),
            Fault::Away(why) => (format!("{place} can't be reached. Look at the network, and ask again. Some places are open only in the network of their organisation."), why),
            Fault::Refused { status, said, .. } => {
                let what = match status {
                    401 | 403 => format!("{place} did not let {} in with this key.{LOOK}", Agent::Own.name()),
                    404 => format!("{place} has no model with the name “{name}”.{LOOK}"),
                    413 => crate::own::TOO_LONG.to_owned(),
                    429 => format!("{place} takes no more questions for the moment. Wait a few minutes, and ask again."),
                    400..500 => format!("{place} did not accept the question."),
                    _ => format!("{place} has a problem at the moment. Ask again in a few minutes."),
                };
                (what, said)
            }
        };
        format!("{what}\n\n{said}").trim().to_owned()
    }

    /// Ask the model a very short question. Only an answer shows that the place, the key and the name are all right.
    pub fn check(&self, key: Option<String>) -> Result<(), String> {
        self.knock(&self.with(key))
    }

    fn knock(&self, line: &Line) -> Result<(), String> {
        let headers: Vec<(&str, &str)> = line.headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
        let body = json!({ "model": line.model, "max_tokens": 16, "messages": [{ "role": "user", "content": "Say OK." }] }).to_string();
        let reply = web::send("POST", &line.url, &headers, body.as_bytes(), PATIENCE).map_err(|e| line.hide_key(&self.explain(&Fault::Away(e))))?;
        if reply.status == 200 {
            return Ok(());
        }
        let mut why = self.explain(&Fault::Refused { status: reply.status, later: None, said: line.complaint(&reply.body) }).replace(LOOK, "");
        if self.service == Service::Ollama && reply.status == 404 {
            let there = self.neighbours();
            if !there.is_empty() {
                why.push_str(&format!("\n\nIt has: {}", there.join(", ")));
            }
        }
        Err(why)
    }

    /// The models that Ollama has.
    fn neighbours(&self) -> Vec<String> {
        let all = self.look("/api/tags");
        all["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(str::to_owned)).take(20).collect()
    }

    /// How many tokens Ollama lets the model read. That is a setting there, and often much less than the model could.
    pub fn context(&self) -> Option<u64> {
        let all = self.look("/api/ps");
        let same = |name: &Value| name.as_str().is_some_and(|n| n == self.name || n.strip_suffix(":latest") == Some(&self.name));
        all["models"].as_array().into_iter().flatten().find(|m| same(&m["name"])).and_then(|m| m["context_length"].as_u64())
    }

    fn look(&self, path: &str) -> Value {
        let reply = web::send("GET", &format!("{}{path}", self.at), &[], &[], 5).ok().filter(|r| r.status == 200);
        reply.and_then(|r| serde_json::from_slice(&r.body).ok()).unwrap_or_default()
    }
}

/// What the sheet shows: the models that are there, or the fields for one more.
#[derive(Clone, Default)]
pub struct Joining {
    pub service: Option<Service>,
    pub at: String,
    pub name: String,
    pub key: String,
    pub busy: bool,
    pub trouble: Option<String>,
}

impl Joining {
    fn read(&self, service: Service) -> Result<Model, String> {
        let at = self.at.trim();
        let at = match service {
            Service::Foundry => foundry::resource(at)?,
            Service::Bedrock => {
                let at = at.to_lowercase();
                let fits = at.contains('-') && at.len() < 40 && !at.starts_with('-') && at.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                if fits { at } else { return Err("Enter the region, such as us-east-1. The AWS console shows it at the top right.".into()) }
            }
            Service::Ollama if at.is_empty() => OLLAMA.to_owned(),
            Service::Ollama => {
                let at = at.trim_end_matches('/');
                let address = Address::new(at).filter(|a| a.path == "/").ok_or("Enter an address such as http://127.0.0.1:11434, or leave it empty for this computer.")?;
                if !address.secure && !address.is_here() {
                    return Err("Another computer needs an address with https://. Without it, everybody on the way could read what you ask.".into());
                }
                at.to_owned()
            }
        };
        let name = self.name.trim();
        let fits = !name.is_empty() && name.len() <= 200 && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:/@".contains(c));
        if !fits {
            return Err(match name {
                "" => "Enter the name of the model.".into(),
                name => format!("“{name}” is no name for a model. It has no spaces, and only letters, digits and - _ . : / @"),
            });
        }
        Ok(Model { service, at, name: name.to_owned(), version: 0 })
    }

    /// Whether the keeper has a key for the place that is typed in.
    pub fn has_key(&self) -> bool {
        let model = self.service.and_then(|s| Self { name: "any".into(), ..self.clone() }.read(s).ok());
        model.is_some_and(|m| m.has_key())
    }
}

pub struct Answered {
    ticket: u64,
    model: Model,
    key: Option<String>,
    result: Result<(), String>,
}

/// What is going on for the sheet.
#[derive(Default)]
pub struct Asking {
    ticket: u64,
    /// Takes the place of a real service.
    #[cfg(any(test, feature = "shot"))]
    pub pretend: Option<fn(&Model, Option<&str>) -> Result<(), String>>,
}

impl Settings {
    /// The model that Chevron's own agent works with.
    pub fn model_in_use(&self) -> Option<&Model> {
        self.models.get(self.model).or(self.models.first())
    }
}

impl App {
    pub fn offer_models(&mut self) {
        self.models.ticket += 1;
        self.dialog = Some(Dialog::Models(Joining::default()));
    }

    /// Find out whether the model answers. If so, Chevron's own agent uses it from now on.
    pub fn join_model(&mut self, ctx: &Context, mut joining: Joining) {
        self.leave_models();
        let Some(service) = joining.service else { return };
        let typed = Some(joining.key.trim().to_owned()).filter(|k| !k.is_empty() && service.needs_key());
        let model = joining.read(service).and_then(|m| if service.needs_key() && typed.is_none() && !m.has_key() { Err("Enter the key.".into()) } else { Ok(m) });
        let model = match model {
            Ok(model) => model,
            Err(why) => {
                joining.trouble = Some(why);
                self.dialog = Some(Dialog::Models(joining));
                return;
            }
        };
        (joining.busy, joining.trouble) = (true, None);
        self.dialog = Some(Dialog::Models(joining));
        let ticket = self.models.ticket;
        #[cfg(any(test, feature = "shot"))]
        if let Some(pretend) = self.models.pretend {
            return self.job(ctx, move || Event::Model(Answered { ticket, result: pretend(&model, typed.clone().or_else(|| model.key()).as_deref()), model, key: typed }));
        }
        self.job(ctx, move || {
            let result = if cfg!(test) { Err("Tests do not connect to servers.".into()) } else { model.check(typed.clone().or_else(|| model.key())) };
            Event::Model(Answered { ticket, model, key: typed, result })
        });
    }

    /// The sheet was closed, or something else is asked now.
    pub fn leave_models(&mut self) {
        self.models.ticket += 1;
    }

    pub fn model_answered(&mut self, ctx: &Context, answered: Answered) {
        let Answered { ticket, mut model, key, result } = answered;
        if ticket != self.models.ticket {
            return;
        }
        let result = result.and_then(|()| key.map_or(Ok(()), |key| web::keep_key(&model.service.keeper(), &model.at, &key)));
        self.witness_model("Connected a model", &model, &result);
        if let Err(why) = result {
            if let Some(Dialog::Models(joining)) = &mut self.dialog {
                (joining.busy, joining.trouble) = (false, Some(why));
            }
            return;
        }
        let all = &mut self.settings.models;
        model.version = all.iter().map(|m| m.version).max().unwrap_or(0) + 1;
        // The others in this place have the same key, which may be new.
        all.iter_mut().filter(|m| m.is_beside(&model)).for_each(|m| m.version = model.version);
        let at = all.iter().position(|m| m.is(&model)).unwrap_or_else(|| {
            all.push(model.clone());
            all.len() - 1
        });
        self.dialog = None;
        self.use_model(ctx, at);
    }

    /// Chevron's own agent goes on with this model, in every conversation.
    pub fn use_model(&mut self, ctx: &Context, at: usize) {
        let Some(name) = self.settings.models.get(at).map(|m| m.name.clone()) else { return };
        self.settings.model = at;
        // Whoever connects a model wants to work with it.
        self.let_agent_in(ctx, Agent::Own, true);
        self.agents.chosen = self.agents.connected.iter().position(|a| *a == Agent::Own).unwrap_or(0);
        self.tell(ctx, format!("{} uses {name} from now on", Agent::Own.name()));
    }

    pub fn part_from_model(&mut self, ctx: &Context, at: usize) {
        self.leave_models();
        if at >= self.settings.models.len() {
            return;
        }
        let gone = self.settings.models.remove(at);
        if !self.settings.models.iter().any(|m| m.is_beside(&gone)) {
            web::forget_key(&gone.service.keeper(), &gone.at);
        }
        if self.settings.model > at || self.settings.model >= self.settings.models.len() {
            self.settings.model = self.settings.model.saturating_sub(1);
        }
        self.witness_model("Disconnected a model", &gone, &Ok(()));
        if self.settings.models.is_empty() {
            self.let_agent_in(ctx, Agent::Own, false);
        } else {
            self.save_settings(ctx);
        }
        self.tell(ctx, format!("{} is not connected any more", gone.name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::tests::pretend;

    fn typed(service: Service, at: &str, name: &str) -> Result<Model, String> {
        Joining { at: at.into(), name: name.into(), ..Default::default() }.read(service)
    }

    #[test]
    fn what_is_typed_becomes_a_place() {
        let at = |service, at: &str| typed(service, at, "m").map(|m| m.at);
        assert_eq!(at(Service::Foundry, "https://flu-models.services.ai.azure.com/api/projects/flu").as_deref(), Ok("flu-models"));
        assert_eq!(at(Service::Bedrock, " US-East-1 ").as_deref(), Ok("us-east-1"));
        assert_eq!(at(Service::Ollama, "").as_deref(), Ok(OLLAMA));
        assert_eq!(at(Service::Ollama, "https://models.example.org/").as_deref(), Ok("https://models.example.org"));
        for (service, wrong) in [
            (Service::Foundry, "https://models.example.org"),
            (Service::Bedrock, "us-east-1.example.org/x"),
            (Service::Bedrock, "useast"),
            (Service::Ollama, "http://models.example.org"),
            (Service::Ollama, "https://models.example.org/v1"),
            (Service::Ollama, "models"),
        ] {
            assert!(at(service, wrong).is_err(), "{wrong}");
        }
        for name in ["anthropic.claude-opus-5-5", "qwen3-coder:30b", "hf.co/team/model", "claude_main"] {
            assert!(typed(Service::Ollama, "", name).is_ok(), "{name}");
        }
        for name in ["", "a b", "a\"b", "a\nb"] {
            assert!(typed(Service::Ollama, "", name).is_err(), "{name}");
        }
    }

    #[test]
    fn each_place_is_asked_in_its_own_way() {
        let line = |service, at: &str| Model { service, at: at.into(), name: "m".into(), version: 0 }.with(Some("the key".into()));
        let has = |line: &Line, name: &str| line.headers.iter().find(|h| h.0 == name).map(|h| h.1.clone());
        let azure = line(Service::Foundry, "flu-models");
        assert_eq!((azure.url.as_str(), has(&azure, "api-key").as_deref(), azure.ollama), ("https://flu-models.services.ai.azure.com/anthropic/v1/messages", Some("the key"), false));
        let amazon = line(Service::Bedrock, "us-east-1");
        assert_eq!((amazon.url.as_str(), has(&amazon, "x-api-key").as_deref()), ("https://bedrock-mantle.us-east-1.api.aws/anthropic/v1/messages", Some("the key")));
        let here = line(Service::Ollama, OLLAMA);
        assert_eq!((here.url.as_str(), here.ollama), ("http://127.0.0.1:11434/v1/messages", true));
        assert!(!format!("{:?}", here.headers).contains("the key"), "nobody there asked for one");
        let place = |name: &str| Model { service: Service::Ollama, at: OLLAMA.into(), name: name.into(), version: 0 }.place();
        assert_eq!((place("kind:4b").as_str(), place("large:120b-cloud").as_str()), ("Ollama on this computer", "the cloud of Ollama"));
        let lost = Model { service: Service::Bedrock, at: "eu-north-9".into(), name: "m".into(), version: 0 };
        assert!(lost.line().err().unwrap().starts_with("The key for Amazon Bedrock (eu-north-9) is not here any more."));
    }

    #[test]
    fn a_model_has_to_answer_before_it_counts() {
        let (url, asked) = pretend(|a| match a.line.as_str() {
            "GET /api/tags" => (200, r#"{"models":[{"name":"kind:4b"},{"name":"other:latest"}]}"#.into()),
            "GET /api/ps" => (200, r#"{"models":[{"name":"other:latest","context_length":4096},{"name":"kind:4b","context_length":32768}]}"#.into()),
            _ if String::from_utf8_lossy(&a.body).contains("kind:4b") => (200, "{}".into()),
            _ => (404, r#"{"type":"error","error":{"type":"not_found_error","message":"model 'x' not found"}}"#.into()),
        });
        let model = |name: &str| Model { service: Service::Ollama, at: url.clone(), name: name.into(), version: 0 };
        assert_eq!(model("kind:4b").check(None), Ok(()));
        let why = model("x").check(None).unwrap_err();
        assert_eq!(why, "Ollama on this computer has no model with the name “x”.\n\nmodel 'x' not found\n\nIt has: kind:4b, other:latest");
        assert_eq!((model("kind:4b").context(), model("other").context(), model("x").context()), (Some(32768), Some(4096), None));
        assert_eq!(asked.lock().unwrap()[0].line, "POST /v1/messages");
        let nobody = Model { at: "http://127.0.0.1:9".into(), ..model("x") };
        assert!(nobody.check(None).unwrap_err().starts_with("Ollama does not answer on this computer. Start it"));
    }

    #[test]
    fn a_key_does_not_come_back_in_an_error() {
        let key = "only-tried-0123456789";
        // Once in a short text, and once where the text is cut off in the middle of the key.
        for before in ["No access with ".to_owned(), "x".repeat(390)] {
            let (url, asked) = pretend(move |a| {
                let sent = a.headers.iter().find_map(|h| h.to_lowercase().strip_prefix("api-key:").map(|k| k.trim().to_owned())).unwrap_or_default();
                (401, json!({ "error": { "message": format!("{before}{sent}") } }).to_string())
            });
            let model = Model { service: Service::Foundry, at: "flu-models".into(), name: "opus".into(), version: 0 };
            let why = model.knock(&Line { url, ..model.with(Some(key.into())) }).unwrap_err();
            assert!(asked.lock().unwrap()[0].headers.iter().any(|h| h.contains(key)), "it was sent");
            assert!(why.contains("did not let Chevron Agent in") && !why.contains("only-"), "{why}");
        }
    }

    #[test]
    fn errors_say_what_to_do() {
        let model = Model { service: Service::Foundry, at: "flu-models".into(), name: "opus".into(), version: 0 };
        let says = |status| model.explain(&Fault::Refused { status, later: None, said: "Said".into() });
        assert_eq!(says(401), "Microsoft Foundry (flu-models) did not let Chevron Agent in with this key. Look at “Connect a Model…”.\n\nSaid");
        assert!(says(404).contains("has no model with the name “opus”"));
        assert!(says(429).contains("Wait a few minutes"));
        assert!(says(400).contains("did not accept the question"));
        assert!(says(503).contains("a problem at the moment") && says(0).contains("a problem at the moment"));
        assert!(model.explain(&Fault::Away("x".into())).contains("can't be reached"));
    }
}
