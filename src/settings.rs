//! Preferences that survive a restart.

use std::path::PathBuf;

use std::sync::Arc;

use dataflow::{Flow, Journal, Known, Rules};
use serde::{Deserialize, Serialize};

use crate::a2a::Contact;
use crate::agent::Agent;
use crate::audit::Book;
use crate::explorer::moved;
use crate::foundry::Foundry;
use crate::models::Model;
use crate::hub::Hub;
use crate::integrations::{self, Integration};
use crate::history::History;
use crate::mail::Mailbox;
use crate::memory::same_path;
use crate::server::Spot;
use crate::session::Language;
use crate::source::{Account, Service};
use crate::theme::Appearance;

const MAX_RECENT: usize = 8;
const MAX_PROGRAMS: usize = 100;
const MAX_DEPLOYMENTS: usize = 200;

/// The R or Python that the user agreed to use for a folder.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Program {
    language: Language,
    folder: String,
    path: String,
}

/// An app or report on a server, and where it came from.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Deployment {
    /// The project, which may be the folder around the app.
    pub project: String,
    pub folder: String,
    pub file: String,
    pub server: String,
    /// What the server calls it.
    pub guid: String,
    pub title: String,
    /// Where to open it, and where to decide who else may.
    pub url: String,
    pub page: String,
    /// Files that went along because the user said so, and files that stayed for the same reason.
    pub added: Vec<String>,
    pub left: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub recent: Vec<String>,
    /// Folders on servers, the latest first. Passwords are never kept.
    pub servers: Vec<Spot>,
    /// Servers that Chevron stays connected to.
    pub steady: Vec<String>,
    /// Servers with repositories that know the SSH key of this computer.
    pub hubs: Vec<Hub>,
    /// Where agents in the window get their models, if that is not the user's own account.
    pub foundry: Option<Foundry>,
    /// The models for Chevron's own agent, and which of them it uses. The keys are never in this file.
    pub models: Vec<Model>,
    pub model: usize,
    pub font_size: f32,
    pub animations: bool,
    /// Open projects with the files that were open the last time.
    pub reopen: bool,
    /// Markdown files open as finished pages.
    pub read_first: bool,
    /// Names, mistakes and explanations from a language server.
    pub code_help: bool,
    pub show_files: bool,
    pub show_agents: bool,
    /// Code, a terminal and the agents side by side, each in a place that stays.
    pub split: bool,
    /// The variables beside the results.
    pub show_variables: bool,
    /// The name of the shell for new terminals, if it is not the usual one.
    pub shell: Option<String>,
    pub appearance: Appearance,
    pub programs: Vec<Program>,
    /// The folder for projects, if it is not the usual one.
    pub home: Option<String>,
    /// The folder with the projects of the team.
    pub team: Option<String>,
    /// The user does not want the folder that this copy of Chevron came with.
    pub no_team: bool,
    /// The folder with the organization's questions and rules for requests. See `requests.rs`.
    pub requests: Option<String>,
    /// What the others in the team see, if it is not the name of the account.
    pub name: Option<String>,
    /// The Posit Connect server and the user's name there. The key is never in this file.
    pub connect: Option<(String, String)>,
    /// Projects in which R and Python get the address and the key of that server.
    pub automated: Vec<String>,
    /// The server with repositories that was used last, if it is not the usual one.
    pub github: Option<String>,
    /// Projects that may make Git start programs of their own, each with what these were.
    pub trusted: Vec<String>,
    /// Rust projects whose build scripts and macros may run, so that rust-analyzer gets to know the code.
    pub analyzed: Vec<String>,
    /// The services with plans that the user has signed in to, no more than one of each. The keys are never in this file.
    pub accounts: Vec<Account>,
    /// What scripts find in their environment. The keys are never in this file.
    pub integrations: Vec<Integration>,
    /// What went to a server, the latest first.
    pub deployments: Vec<Deployment>,
    /// The folder with notes. Memory Alpha is off without one.
    pub notes: Option<String>,
    /// Every project it learns from.
    pub projects: Vec<String>,
    /// Projects that agents must not see, and the folder with notes if they must not see that.
    pub closed: Vec<String>,
    /// Whether tasks for agents start with what Memory Alpha knows.
    pub use_memory: bool,
    /// Whether an agent plans a new project as soon as it is there.
    pub plan_projects: bool,
    /// The agents that the user wants to work in the window.
    pub inside: Vec<Agent>,
    /// Agents that run somewhere else. The keys are never in this file.
    pub elsewhere: Vec<Contact>,
    /// Projects in which the tests run by themselves when an agent proposes something.
    pub tested: Vec<String>,
    /// Projects whose tests get files with data as well.
    pub copied: Vec<String>,
    /// Projects whose tests may use the network and every file, although this computer could keep them in.
    pub unlocked: Vec<String>,
    /// Where to save. `None` keeps everything in memory, which tests rely on.
    #[serde(skip)]
    file: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            recent: Vec::new(),
            servers: Vec::new(),
            steady: Vec::new(),
            hubs: Vec::new(),
            foundry: None,
            models: Vec::new(),
            model: 0,
            font_size: 14.0,
            animations: true,
            reopen: true,
            read_first: true,
            code_help: true,
            show_files: true,
            show_agents: true,
            split: false,
            show_variables: true,
            shell: None,
            appearance: Appearance::System,
            programs: Vec::new(),
            home: None,
            team: None,
            no_team: false,
            requests: None,
            name: None,
            connect: None,
            automated: Vec::new(),
            analyzed: Vec::new(),
            github: None,
            trusted: Vec::new(),
            accounts: Vec::new(),
            integrations: Vec::new(),
            deployments: Vec::new(),
            notes: None,
            projects: Vec::new(),
            closed: Vec::new(),
            use_memory: true,
            plan_projects: true,
            inside: Vec::new(),
            elsewhere: Vec::new(),
            tested: Vec::new(),
            copied: Vec::new(),
            unlocked: Vec::new(),
            file: None,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let file = folder().map(|f| f.join("settings.json"));
        let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
        let mut settings: Self = text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        settings.font_size = settings.font_size.clamp(8.0, 40.0);
        settings.file = file;
        if settings.team.is_none() && !settings.no_team {
            settings.team = defaults().and_then(|t| team_in(&t, std::env::consts::OS));
        }
        settings
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else { return Ok(()) };
        let write = || {
            std::fs::create_dir_all(file.parent()?).ok()?;
            std::fs::write(file, serde_json::to_vec_pretty(self).ok()?).ok()
        };
        write().ok_or_else(|| format!("Your settings could not be saved to {}", file.display()))
    }

    pub fn remember(&mut self, folder: &str) {
        self.recent.retain(|r| r != folder);
        self.recent.insert(0, folder.to_owned());
        self.recent.truncate(MAX_RECENT);
    }

    /// Learn from this folder from now on. Returns whether it is new.
    pub fn know(&mut self, folder: &str) -> bool {
        let known = self.projects.iter().chain(&self.notes).any(|p| same_path(p, folder));
        if !known {
            self.projects.insert(0, folder.to_owned());
        }
        !known
    }

    /// Something was moved or renamed. Returns whether that changes anything here.
    pub fn follow_move(&mut self, from: &str, to: &str) -> bool {
        let lists = [&mut self.recent, &mut self.projects, &mut self.closed, &mut self.automated, &mut self.tested, &mut self.copied, &mut self.analyzed, &mut self.unlocked].into_iter().flatten();
        let single = [&mut self.home, &mut self.team, &mut self.notes, &mut self.requests].into_iter().flatten();
        let keys = self.integrations.iter_mut().flat_map(|i| &mut i.projects);
        let programs = self.programs.iter_mut().map(|p| &mut p.folder).chain(keys).chain(self.deployments.iter_mut().flat_map(|d| [&mut d.folder, &mut d.project]));
        let mut any = false;
        for path in lists.chain(single).chain(programs) {
            if let Some(new) = moved(path, from, to) {
                (*path, any) = (new, true);
            }
        }
        any
    }

    pub fn account(&self, service: Service) -> Option<&Account> {
        self.accounts.iter().find(|a| a.service == service)
    }

    /// What the others in the team see.
    pub fn my_name(&self) -> String {
        self.name.clone().unwrap_or_else(crate::team::user)
    }

    /// Every name that others know the user by.
    pub fn mine(&self) -> Vec<String> {
        let names = std::iter::once(self.my_name()).chain(self.accounts.iter().map(|a| a.user.clone()));
        names.filter(|n| !n.is_empty()).collect()
    }

    pub fn deployed(&mut self, new: Deployment) {
        self.deployments.retain(|d| (&d.server, &d.folder, &d.file) != (&new.server, &new.folder, &new.file));
        self.deployments.insert(0, new);
        self.deployments.truncate(MAX_DEPLOYMENTS);
    }

    pub fn program(&self, language: Language, folder: &str) -> Option<String> {
        self.programs.iter().find(|p| p.language == language && p.folder == folder).map(|p| p.path.clone())
    }

    /// The same, for a folder on this computer that somebody else has written down in another way.
    pub fn program_near(&self, language: Language, folder: &str) -> Option<String> {
        let here = |p: &&Program| std::path::Path::new(&p.folder).is_absolute() && same_path(&p.folder, folder);
        self.program(language, folder).or_else(|| self.programs.iter().filter(|p| p.language == language).find(here).map(|p| p.path.clone()))
    }

    /// The one that was used last on this computer, for any folder.
    pub fn program_here(&self, language: Language) -> Option<String> {
        let here = |p: &&Program| p.language == language && std::path::Path::new(&p.folder).is_absolute();
        self.programs.iter().find(here).map(|p| p.path.clone())
    }

    pub fn use_program(&mut self, language: Language, folder: &str, path: &str) {
        self.programs.retain(|p| p.language != language || p.folder != folder);
        self.programs.insert(0, Program { language, folder: folder.into(), path: path.into() });
        self.programs.truncate(MAX_PROGRAMS);
    }

    /// Save to this folder, which tests can choose.
    #[cfg(test)]
    pub fn keep_in(&mut self, folder: &std::path::Path) {
        self.file = Some(folder.join("settings.json"));
    }

    /// Where to keep the scripts that run inside R and Python.
    pub fn scripts(&self) -> PathBuf {
        let folder = self.file.as_ref().and_then(|f| f.parent()).map(PathBuf::from);
        folder.unwrap_or_else(|| std::env::temp_dir().join("chevron")).join("run")
    }
}

/// What everyone gets who uses this copy of the program.
fn defaults() -> Option<String> {
    match std::fs::read(crate::project::app_folder().join("defaults.json")) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        // It is there and may hold rules, so it must not count as missing.
        Err(e) => Some(e.to_string()),
    }
}

/// The way out of this computer, with the rules in `defaults.json` and a record of what leaves. It knows every key
/// that Chevron keeps, and lets none of them out.
pub fn flow() -> Flow {
    let journal = Journal { folder: folder().unwrap_or_default().join("What Left") };
    Flow::new(defaults().map_or(Rules::default(), |t| rules_in(&t)), Some(journal)).with(Arc::new(Known::new(|| integrations::keys(&Settings::load()))))
}

/// Where proposals of agents outside the window arrive.
pub fn mailbox() -> Option<Mailbox> {
    folder().map(|f| Mailbox { folder: f.join("Agents") })
}

/// Where the window says how agents reach it, for projects on servers.
pub fn doors() -> Option<PathBuf> {
    folder().map(|f| f.join("Window"))
}

/// Where it is written down what agents proposed and what the user decided.
pub fn history() -> Option<History> {
    here().map(|f| History { folder: f.join("History") })
}

/// Where the audit log is. `{"audit": "always"}` in `defaults.json` turns it on for everyone.
pub fn audit_log() -> Option<Book> {
    let always = defaults().is_some_and(|text| always_logs(&text));
    here().map(|f| Book { file: f.join("Audit Log").join("audit.sqlite"), always })
}

/// Whether the organisation wants the log. A file that cannot be read, or a word that nobody knows, may mean that it does.
fn always_logs(text: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(all) if all.is_object() => all.get("audit").is_some_and(|a| a != "optional"),
        _ => true,
    }
}

/// Tasks that agents elsewhere still work on.
pub fn errands() -> Option<PathBuf> {
    here().map(|f| f.join("Tasks Elsewhere"))
}

/// A new request and decisions that are not finished yet.
pub fn unfinished_requests() -> Option<PathBuf> {
    here().map(|f| f.join("Requests").join("unfinished.json"))
}

/// For what has parts of projects in it: a folder that Windows does not keep in step between computers.
fn here() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        var("LOCALAPPDATA").map(|p| p.join("Chevron"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share"))).map(|p| p.join("chevron"))
    }
}

/// Rules such as `{"flow": {"agents": "never"}}`. A file that cannot be read may have some, so then nothing leaves.
fn rules_in(text: &str) -> Rules {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(all) if all.is_object() => all.get("flow").map_or(Rules::default(), |given| Rules::default().stricter(given)),
        Ok(_) => Rules::unreadable("defaults.json does not hold any settings"),
        Err(e) => Rules::unreadable(format!("defaults.json has a mistake in line {}", e.line())),
    }
}

/// The team's folder in `defaults.json`, which lies beside the program. The same folder has another path on
/// each system: `{"team": {"windows": "…", "macos": "…", "linux": "…"}}`.
fn team_in(text: &str, system: &str) -> Option<String> {
    let all: serde_json::Value = serde_json::from_str(text).ok()?;
    all["team"][system].as_str().filter(|p| !p.is_empty()).map(str::to_owned)
}

/// Where Chevron keeps what belongs to this user.
pub fn folder() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        var("APPDATA").map(|p| p.join("Chevron"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config"))).map(|p| p.join("chevron"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_or_missing_values_fall_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"font_size": 18, "from_the_future": 1}"#).unwrap();
        assert_eq!(s, Settings { font_size: 18.0, ..Default::default() });
    }

    #[test]
    fn the_team_folder_can_come_with_the_program() {
        let text = r#"{"team":{"windows":"\\\\server\\share\\Team","macos":"/Volumes/Team","linux":"/srv/Team"}}"#;
        assert_eq!(team_in(text, "windows").as_deref(), Some(r"\\server\share\Team"));
        assert_eq!(team_in(text, "macos").as_deref(), Some("/Volumes/Team"));
        assert_eq!(team_in(text, "linux").as_deref(), Some("/srv/Team"));
        for wrong in ["", "{}", r#"{"team":"x"}"#, r#"{"team":{"windows":""}}"#] {
            assert_eq!(team_in(wrong, "windows"), None);
        }
    }

    #[test]
    fn a_broken_file_with_rules_lets_nothing_out() {
        let open = |text: &str| rules_in(text).answer(dataflow::Kind::Team, dataflow::Sort::Code) == dataflow::Answer::Yes;
        assert!(open("{}") && open(r#"{"team":{"windows":"x"},"flow":{"agents":"never"}}"#));
        for broken in ["", "[]", "{", r#"{"flow":{"agents":"nevr"}}"#, r#"{"flow":null}"#, "access denied"] {
            assert!(!open(broken) && rules_in(broken).broken.is_some(), "{broken}");
        }
    }

    #[test]
    fn an_organisation_can_keep_the_audit_log_on() {
        for (text, always) in [("{}", false), (r#"{"flow":{}}"#, false), (r#"{"audit":"optional"}"#, false), (r#"{"audit":"always"}"#, true), (r#"{"audit":"alwys"}"#, true), ("{", true)] {
            assert_eq!(always_logs(text), always, "{text}");
        }
    }

    #[test]
    fn each_folder_has_its_own_program() {
        let mut s = Settings::default();
        s.use_program(Language::R, "a", "1");
        s.use_program(Language::Python, "a", "2");
        s.use_program(Language::R, "b", "3");
        s.use_program(Language::R, "a", "4");
        assert_eq!(s.program(Language::R, "a").as_deref(), Some("4"));
        assert_eq!(s.program(Language::Python, "a").as_deref(), Some("2"));
        assert_eq!(s.program(Language::Python, "b"), None);
        let again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(again, s);
    }

    #[test]
    fn recent_folders_are_unique_and_newest_first() {
        let mut s = Settings::default();
        for i in 0..12 {
            s.remember(&i.to_string());
        }
        s.remember("8");
        assert_eq!(s.recent[..3], ["8", "11", "10"]);
        assert_eq!(s.recent.len(), MAX_RECENT);
    }
}
