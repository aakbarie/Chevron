//! Microsoft Foundry: models from the organisation's own resource, for the agents that work in the window.
//!
//! The agents stay the programs that they are. When Chevron starts one, it says in the program's environment where
//! its models are. The system's keeper has the key, and the settings know only names.

use std::process::Command;

use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::Agent;
use crate::app::{App, Dialog, Event};
use crate::team::together;
use crate::web;

pub const NAME: &str = "Microsoft Foundry";
/// What Azure adds to the name of a resource. All of these are the same place.
const ENDS: [&str; 3] = [".services.ai.azure.com", ".openai.azure.com", ".cognitiveservices.azure.com"];
/// How long a resource may take to answer, in seconds.
const PATIENCE: u32 = 20;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Foundry {
    /// The first part of its address.
    pub resource: String,
    /// There is no key. Claude Code uses the Microsoft account that the Azure CLI is signed in with.
    pub by_account: bool,
    /// The deployment for Claude Code, and one for its quick steps. Without the first, it goes on with the user's own account.
    pub claude: String,
    pub small: String,
    /// The deployment for GitHub Copilot, and which model that is, if the name does not say so.
    pub copilot: String,
    pub behind: String,
    /// Goes up with each change, so that agents that are running can be told from those that know the latest.
    pub version: u64,
}

/// Where the resource is: for models from Anthropic, and for those that speak like OpenAI's. Every resource has the second address.
pub struct Places {
    pub anthropic: String,
    pub openai: String,
}

/// Read a name, or an address as the portal shows it.
pub fn resource(text: &str) -> Result<String, String> {
    let text = text.trim().to_lowercase();
    let text = text.strip_prefix("https://").unwrap_or(&text);
    let host = text.split(['/', '?']).next().unwrap_or_default();
    let name = ENDS.iter().find_map(|end| host.strip_suffix(end)).unwrap_or(host);
    let is_name = !name.is_empty() && name.len() < 64 && !name.starts_with('-') && !name.ends_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if is_name { Ok(name.to_owned()) } else { Err("Enter the name of the resource, or its address, such as https://my-resource.services.ai.azure.com.".into()) }
}

/// A name that goes to a program as it is. A dash at the start would be read as an option.
fn deployment(text: &str) -> Result<String, String> {
    let name = text.trim();
    let is_name = name.len() <= 128 && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if is_name { Ok(name.to_owned()) } else { Err(format!("“{name}” is no name for a deployment. It has only letters, digits, hyphens, dots and underscores.")) }
}

/// Newer models from OpenAI want to be asked in another way than all others.
fn wants_responses(model: &str) -> bool {
    let model = model.to_lowercase();
    let number = model.strip_prefix("gpt-").map(|rest| rest.chars().take_while(char::is_ascii_digit).collect::<String>());
    model.contains("codex") || number.is_some_and(|n| n.parse::<u32>().is_ok_and(|n| n >= 5)) || ["o1", "o3", "o4"].iter().any(|o| model.starts_with(o))
}

impl Foundry {
    pub fn places(&self) -> Places {
        Places { anthropic: format!("https://{}{}", self.resource, ENDS[0]), openai: format!("https://{}{}", self.resource, ENDS[1]) }
    }

    /// The deployment that an agent uses, if it is here for that agent.
    pub fn for_agent(&self, agent: Agent) -> Option<&str> {
        let name = match agent {
            Agent::Claude => &self.claude,
            Agent::Copilot => &self.copilot,
            // It has models of its own, see `models`.
            Agent::Own => return None,
        };
        Some(name.as_str()).filter(|n| !n.is_empty())
    }

    pub fn agents(&self) -> Vec<&'static str> {
        Agent::ALL.into_iter().filter(|a| self.for_agent(*a).is_some()).map(Agent::name).collect()
    }

    /// `None` if there is no key on purpose.
    pub fn key(&self) -> Result<Option<String>, String> {
        if self.by_account {
            return Ok(None);
        }
        let key = web::key_for(NAME, &self.resource).filter(|k| !k.is_empty());
        key.map(Some).ok_or_else(|| "The key for Microsoft Foundry is not here any more. Enter it again under “Connect Microsoft Foundry…”.".into())
    }

    /// Tell an agent where its models are, before it starts.
    pub fn prepare(&self, command: &mut Command, agent: Agent, key: Option<&str>, places: &Places) {
        // What the user has set for the program elsewhere could send it to another place, or send another key to this one.
        let others: &[&str] = match agent {
            Agent::Claude => &["ANTHROPIC_", "CLAUDE_CODE_USE_", "CLAUDE_CODE_SKIP_"],
            Agent::Copilot => &["COPILOT_PROVIDER", "COPILOT_MODEL"],
            Agent::Own => &[],
        };
        for (name, _) in std::env::vars_os() {
            let upper = name.to_string_lossy().to_uppercase();
            if others.iter().any(|start| upper.starts_with(start)) {
                command.env_remove(name);
            }
        }
        let Some(name) = self.for_agent(agent) else { return };
        match agent {
            Agent::Claude => {
                // The second one keeps the user's settings for Claude Code from changing the first.
                command.env("CLAUDE_CODE_USE_FOUNDRY", "1").env("CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST", "1");
                command.env("ANTHROPIC_FOUNDRY_BASE_URL", format!("{}/anthropic", places.anthropic));
                command.args(["--model", name]);
                // It asks some models by these names on its own, and a resource has only those that somebody deployed.
                for size in ["OPUS", "SONNET", "FABLE"] {
                    command.env(format!("ANTHROPIC_DEFAULT_{size}_MODEL"), name);
                }
                command.env("ANTHROPIC_DEFAULT_HAIKU_MODEL", if self.small.is_empty() { name } else { &self.small });
                if let Some(key) = key {
                    command.env("ANTHROPIC_FOUNDRY_API_KEY", key);
                }
            }
            Agent::Copilot => {
                let model = if self.behind.is_empty() { name } else { &self.behind };
                let (kind, place) = if model.to_lowercase().starts_with("claude") { ("anthropic", format!("{}/anthropic", places.anthropic)) } else { ("azure", places.openai.clone()) };
                command.env("COPILOT_PROVIDER_TYPE", kind).env("COPILOT_PROVIDER_BASE_URL", place);
                command.env("COPILOT_PROVIDER_MODEL_ID", model).env("COPILOT_PROVIDER_WIRE_MODEL", name);
                command.env("COPILOT_PROVIDER_WIRE_API", if wants_responses(model) { "responses" } else { "completions" });
                if let Some(key) = key {
                    command.env("COPILOT_PROVIDER_API_KEY", key);
                }
            }
            Agent::Own => {}
        }
    }

    /// What an error of an agent means, if it is about this.
    pub fn explain(&self, agent: Agent, said: &str) -> Option<String> {
        let low = said.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
        let name = self.for_agent(agent)?;
        let what = if has(&["deployment", "model_not_found", "not_found", "may not exist", "404"]) && !has(&["credential"]) {
            format!("{} has no deployment that {} can use as “{name}”. Look at the names under “Connect Microsoft Foundry…”.", self.resource, agent.name())
        } else if has(&["401", "403", "credential", "authenticat", "api key", "access denied", "permission", "/login"]) {
            let how = if self.by_account { "Run “az login” in a terminal, and ask again. Your account also needs the role Foundry User for this resource" } else { "Look at the key under “Connect Microsoft Foundry…”" };
            format!("{} did not let {} in. {how}.", self.resource, agent.name())
        } else {
            return None;
        };
        Some(format!("{what}\n\n{said}"))
    }
}

/// Ask the resource for its list of models. No model is used for that, so it costs nothing.
fn check(foundry: &Foundry, key: Option<&str>, places: &Places) -> Result<(), String> {
    let place = if foundry.claude.is_empty() { &places.openai } else { &places.anthropic };
    let host = place.split_once("://").map_or(place.as_str(), |p| p.1);
    let headers: Vec<(&str, &str)> = key.map(|k| ("api-key", k)).into_iter().collect();
    let reply = web::send("GET", &format!("{place}/openai/v1/models"), &headers, &[], PATIENCE)
        .map_err(|e| format!("{host} can't be reached. Look at the name of the resource. Some are open only in the network of their organisation.\n\n{e}"))?;
    // Some servers repeat what they were sent, and the key must not get onto the screen or into the audit log.
    let without_key = |said: &str| key.filter(|k| !k.is_empty()).map_or(said.to_owned(), |k| said.replace(k, dataflow::LEFT_OUT));
    let said = serde_json::from_slice::<Value>(&reply.body).ok().and_then(|v| Some(without_key(v["error"]["message"].as_str()?).chars().take(400).collect::<String>())).unwrap_or_default();
    let what = match reply.status {
        // Without a key, this is how it says that it is there.
        401 if key.is_none() => return Ok(()),
        401 => format!("{} does not accept this key. Copy it again from “Endpoints and keys” in the Foundry portal.", foundry.resource),
        403 => format!("{} does not let this computer in.", foundry.resource),
        // Whether a deployment is right, only an agent can find out.
        _ => return Ok(()),
    };
    Err(format!("{what}\n\n{said}").trim().to_owned())
}

/// What the sheet is about.
#[derive(Clone, Default)]
pub struct Joining {
    pub resource: String,
    pub key: String,
    pub claude: String,
    pub small: String,
    pub copilot: String,
    pub behind: String,
    /// The resource for which the keeper has a key.
    pub kept: Option<String>,
    pub busy: bool,
    pub trouble: Option<String>,
}

impl Joining {
    /// Whether the key can stay as it is.
    pub fn has_key(&self) -> bool {
        self.kept.is_some() && self.kept == resource(&self.resource).ok()
    }

    fn read(&self) -> Result<Foundry, String> {
        let foundry = Foundry {
            resource: resource(&self.resource)?,
            by_account: self.key.trim().is_empty() && !self.has_key(),
            claude: deployment(&self.claude)?,
            small: deployment(&self.small)?,
            copilot: deployment(&self.copilot)?,
            behind: deployment(&self.behind)?,
            version: 0,
        };
        if foundry.agents().is_empty() {
            return Err("Enter a deployment for at least one of the agents.".into());
        }
        if foundry.by_account && !foundry.copilot.is_empty() {
            return Err("GitHub Copilot needs a key. Only Claude Code can use your Microsoft account.".into());
        }
        Ok(foundry)
    }
}

pub struct Answered {
    ticket: u64,
    foundry: Foundry,
    key: Option<String>,
    result: Result<(), String>,
}

/// What is going on for the sheet.
#[derive(Default)]
pub struct Asking {
    ticket: u64,
    /// Takes the place of a real resource.
    #[cfg(any(test, feature = "shot"))]
    pub pretend: Option<fn(&Foundry, Option<&str>) -> Result<(), String>>,
}

impl App {
    /// The resource, if this agent gets its models from there.
    pub fn foundry_for(&self, agent: Agent) -> Option<&Foundry> {
        self.settings.foundry.as_ref().filter(|f| f.for_agent(agent).is_some())
    }

    pub fn offer_foundry(&mut self) {
        let now = self.settings.foundry.clone().unwrap_or_default();
        let kept = now.key().is_ok_and(|k| k.is_some()).then(|| now.resource.clone());
        self.dialog = Some(Dialog::Foundry(Joining { resource: now.resource, claude: now.claude, small: now.small, copilot: now.copilot, behind: now.behind, kept, ..Default::default() }));
    }

    /// Find out whether the resource is there and takes the key. If so, the agents use it from now on.
    pub fn join_foundry(&mut self, ctx: &Context, mut joining: Joining) {
        self.leave_foundry();
        let foundry = match joining.read() {
            Ok(foundry) => foundry,
            Err(why) => {
                joining.trouble = Some(why);
                self.dialog = Some(Dialog::Foundry(joining));
                return;
            }
        };
        let typed = Some(joining.key.trim().to_owned()).filter(|k| !k.is_empty());
        // A Mac may ask the user first, so this happens in the background.
        let find = move |foundry: &Foundry| if foundry.by_account { None } else { typed.or_else(|| web::key_for(NAME, &foundry.resource)) };
        (joining.busy, joining.trouble) = (true, None);
        self.dialog = Some(Dialog::Foundry(joining));
        let ticket = self.foundry.ticket;
        #[cfg(any(test, feature = "shot"))]
        if let Some(pretend) = self.foundry.pretend {
            return self.job(ctx, move || {
                let key = find(&foundry);
                Event::Foundry(Answered { ticket, result: pretend(&foundry, key.as_deref()), foundry, key })
            });
        }
        self.job(ctx, move || {
            let key = find(&foundry);
            let result = if cfg!(test) { Err("Tests do not connect to servers.".into()) } else { check(&foundry, key.as_deref(), &foundry.places()) };
            Event::Foundry(Answered { ticket, foundry, key, result })
        });
    }

    /// The sheet was closed, or something else is asked now.
    pub fn leave_foundry(&mut self) {
        self.foundry.ticket += 1;
    }

    pub fn foundry_answered(&mut self, ctx: &Context, answered: Answered) {
        let Answered { ticket, mut foundry, key, result } = answered;
        if ticket != self.foundry.ticket {
            return;
        }
        let result = result.and_then(|()| match &key {
            Some(key) => web::keep_key(NAME, &foundry.resource, key),
            None => {
                web::forget_key(NAME, &foundry.resource);
                Ok(())
            }
        });
        self.witness_foundry(&foundry, &result);
        if let Err(why) = result {
            if let Some(Dialog::Foundry(joining)) = &mut self.dialog {
                (joining.busy, joining.trouble) = (false, Some(why));
            }
            return;
        }
        if let Some(before) = &self.settings.foundry {
            foundry.version = before.version + 1;
            if before.resource != foundry.resource {
                web::forget_key(NAME, &before.resource);
            }
        }
        let ready = Agent::ALL.into_iter().any(|a| foundry.for_agent(a).is_some() && self.settings.inside.contains(&a));
        let names = foundry.agents();
        self.tell(ctx, format!("{} {} {NAME} from now on", together(&names), if names.len() == 1 { "uses" } else { "use" }));
        self.settings.foundry = Some(foundry);
        self.save_settings(ctx);
        // Somebody who has no agent in the window yet sees the switch for it next.
        if ready { self.dialog = None } else { self.offer_agents(ctx) }
    }

    /// The agents go on with the user's own accounts.
    pub fn part_from_foundry(&mut self, ctx: &Context) {
        self.leave_foundry();
        if let Some(foundry) = self.settings.foundry.take() {
            web::forget_key(NAME, &foundry.resource);
            self.save_settings(ctx);
            self.tell(ctx, "Agents use your own accounts again");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::web::tests::pretend;

    fn foundry() -> Foundry {
        Foundry { resource: "flu-models".into(), claude: "claude-main".into(), small: "claude-quick".into(), copilot: "team-gpt".into(), behind: "gpt-5.4".into(), ..Default::default() }
    }

    fn told(foundry: &Foundry, agent: Agent, key: Option<&str>) -> (HashMap<String, String>, Vec<String>) {
        let mut command = Command::new("an agent");
        foundry.prepare(&mut command, agent, key, &foundry.places());
        let text = |t: &std::ffi::OsStr| t.to_string_lossy().into_owned();
        (command.get_envs().filter_map(|(n, v)| Some((text(n), text(v?)))).collect(), command.get_args().map(text).collect())
    }

    #[test]
    fn a_resource_is_a_name_or_an_address() {
        for typed in ["flu-models", " Flu-Models ", "https://flu-models.services.ai.azure.com/api/projects/flu", "https://flu-models.openai.azure.com/openai/v1", "flu-models.cognitiveservices.azure.com", "https://flu-models.services.ai.azure.com/anthropic/v1/messages"] {
            assert_eq!(resource(typed).as_deref(), Ok("flu-models"), "{typed}");
        }
        for wrong in ["", "-x", "flu models", "https://models.example.org", "http://flu-models.openai.azure.com", "flu-models.openai.azure.com.example.org", "a@b"] {
            assert!(resource(wrong).is_err(), "{wrong}");
        }
        assert!(deployment("gpt-5.4_flu").is_ok() && deployment("").is_ok());
        for wrong in ["--help", "a b", "a\nb", "a;b"] {
            assert!(deployment(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn each_agent_hears_where_its_models_are() {
        let (env, args) = told(&foundry(), Agent::Claude, Some("the key"));
        assert_eq!((env["CLAUDE_CODE_USE_FOUNDRY"].as_str(), env["ANTHROPIC_FOUNDRY_BASE_URL"].as_str()), ("1", "https://flu-models.services.ai.azure.com/anthropic"));
        assert_eq!((env["ANTHROPIC_FOUNDRY_API_KEY"].as_str(), env["ANTHROPIC_DEFAULT_SONNET_MODEL"].as_str(), env["ANTHROPIC_DEFAULT_HAIKU_MODEL"].as_str()), ("the key", "claude-main", "claude-quick"));
        assert_eq!(args, ["--model", "claude-main"], "everybody can see how a program was started, so the key is not in there");

        let without = Foundry { by_account: true, small: String::new(), ..foundry() };
        let (env, _) = told(&without, Agent::Claude, None);
        assert!(!env.contains_key("ANTHROPIC_FOUNDRY_API_KEY") && env["ANTHROPIC_DEFAULT_HAIKU_MODEL"] == "claude-main");

        let (env, args) = told(&foundry(), Agent::Copilot, Some("the key"));
        assert_eq!((env["COPILOT_PROVIDER_TYPE"].as_str(), env["COPILOT_PROVIDER_BASE_URL"].as_str(), env["COPILOT_PROVIDER_WIRE_API"].as_str()), ("azure", "https://flu-models.openai.azure.com", "responses"));
        assert_eq!((env["COPILOT_PROVIDER_MODEL_ID"].as_str(), env["COPILOT_PROVIDER_WIRE_MODEL"].as_str(), env["COPILOT_PROVIDER_API_KEY"].as_str()), ("gpt-5.4", "team-gpt", "the key"));
        assert!(args.is_empty());
        let (env, _) = told(&Foundry { behind: "claude-sonnet".into(), ..foundry() }, Agent::Copilot, Some("the key"));
        assert_eq!((env["COPILOT_PROVIDER_TYPE"].as_str(), env["COPILOT_PROVIDER_BASE_URL"].as_str()), ("anthropic", "https://flu-models.services.ai.azure.com/anthropic"));
        for (model, responses) in [("gpt-4.1", false), ("gpt-5", true), ("gpt-6.1-mini", true), ("o3", true), ("gpt-oss-120b", false), ("Mistral-Large-3", false)] {
            assert_eq!(wants_responses(model), responses, "{model}");
        }
    }

    #[test]
    fn a_resource_says_whether_it_takes_the_key() {
        let (url, asked) = pretend(|a| match a.headers.iter().find_map(|h| h.to_lowercase().strip_prefix("api-key:").map(|k| k.trim().to_owned())).as_deref() {
            Some("right") => (200, r#"{"data":[]}"#.into()),
            Some("elsewhere") => (403, r#"{"error":{"code":"AccessDenied","message":"Public access is disabled."}}"#.into()),
            Some("repeat-this") => (401, r#"{"error":{"message":"No access with repeat-this."}}"#.into()),
            _ => (401, r#"{"error":{"code":"401","message":"Access denied due to invalid subscription key."}}"#.into()),
        });
        let places = Places { anthropic: url.clone(), openai: url };
        assert_eq!(check(&foundry(), Some("right"), &places), Ok(()));
        assert_eq!(check(&foundry(), None, &places), Ok(()), "it is there, and an account shows only later");
        assert!(check(&foundry(), Some("wrong"), &places).unwrap_err().starts_with("flu-models does not accept this key."));
        assert!(!check(&foundry(), Some("repeat-this"), &places).unwrap_err().contains("repeat-this"), "it could get into the audit log");
        assert!(check(&foundry(), Some("elsewhere"), &places).unwrap_err().ends_with("Public access is disabled."));
        assert!(asked.lock().unwrap().iter().all(|a| a.line == "GET /openai/v1/models"));
        let nobody = Places { anthropic: "http://127.0.0.1:9".into(), openai: "http://127.0.0.1:9".into() };
        assert!(check(&foundry(), Some("right"), &nobody).unwrap_err().contains("can't be reached"));
    }

    #[test]
    fn errors_say_what_to_do() {
        let explain = |by_account, said| Foundry { by_account, ..foundry() }.explain(Agent::Claude, said).unwrap_or_default();
        assert!(explain(false, "API Error: 404 The API deployment for this resource does not exist.").contains("no deployment that Claude Code can use as “claude-main”"));
        assert!(explain(false, "API Error: 401 Access denied due to invalid subscription key").contains("Look at the key"));
        assert!(explain(true, "Failed to get token from azureADTokenProvider: ChainedTokenCredential authentication failed").contains("az login"));
        assert_eq!(explain(false, "Overloaded"), "");
    }
}
