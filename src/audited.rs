//! What the audit log says about everything that can happen in the window.
//!
//! Every result passes `witness` before anything is done with it, and every command passes `witness_command`. The
//! lists below have no “everything else”. So Chevron cannot be built before somebody has decided what a new kind of
//! result means for the log. What does not arrive as a result, such as code that starts, is written down where it
//! begins, with one of the functions further down.

use std::path::Path;
use std::time::Duration;

use chrono::{Days, Local};
use dataflow::Flow;
use eframe::egui::Context;
use serde_json::{Value, json};

use crate::agent::{Agent, Entry as Said, Kind, Message, Planned, Progress, Who, compare};
use crate::app::{App, Command, Event, Purpose};
use crate::audit::{Book, Checked, Found, Log, Note, Outcome, Question, Sort, how_many};
use crate::board::Item;
use crate::connect::State as LinkState;
use crate::explorer::{Amiss, Done, Preview, name_of};
use crate::folder::Folder;
use crate::foundry::{self, Foundry};
use crate::history::{self, Decision};
use crate::mail::{Letter, What};
use crate::machine::{Fault, Machine};
use crate::models::Model;
use crate::repo::Act;
use crate::requests::Work;
use crate::session::{Output, STOPPED, Scope, State as RunState, gone};
use crate::steady::State as LineState;
use crate::{a2a, chain, checks, errand, guide, help, hub, integrations, maps, repo, search, server, services, source, transfer};

/// How many entries the page shows at first, and how many more each time.
pub const PIECE: usize = 300;

/// The log, and the page that shows it.
#[derive(Default)]
pub struct Audit {
    pub log: Log,
    /// The page is on show in place of a document.
    pub shown: bool,
    pub query: String,
    pub focus: bool,
    pub sort: Option<Sort>,
    pub days: Since,
    /// Only what is about the open project.
    pub only_here: bool,
    /// How many entries to show.
    pub most: usize,
    /// The number of the one that is open.
    pub open: Option<i64>,
    pub found: Found,
    pub loaded: bool,
    /// Why the log cannot be read.
    pub unreadable: Option<String>,
    pub checking: bool,
    pub checked: Option<Checked>,
    /// What the page shows, or is about to, and how many entries there were in this window at the time.
    asked: Option<(Question, usize, u64)>,
    ticket: u64,
    looking: bool,
    /// The settings as they were written down last.
    settings: Value,
    told: Option<String>,
}

/// How far back the page looks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Since {
    #[default]
    All,
    Today,
    Week,
    Month,
}

impl Since {
    pub const ALL: [Self; 4] = [Self::All, Self::Today, Self::Week, Self::Month];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "Any Time",
            Self::Today => "Today",
            Self::Week => "Last 7 Days",
            Self::Month => "Last 30 Days",
        }
    }

    /// How many days before today still count.
    fn before(self) -> Option<u64> {
        match self {
            Self::All => None,
            Self::Today => Some(0),
            Self::Week => Some(6),
            Self::Month => Some(29),
        }
    }
}

pub enum Happened {
    Looked { ticket: u64, result: Result<Found, String> },
    Checked(Result<Checked, String>),
    Exported { path: String, result: Result<usize, String> },
}

impl Note {
    /// Say which computer it was, if it is another one.
    fn on(self, machine: &Machine) -> Self {
        self.with("server", machine.host())
    }
}

/// What changed in something that is a few lines long.
fn changes(before: &str, after: &str) -> Vec<String> {
    let lines = compare(before, after);
    let line = |sign, text: &str| format!("{sign} {}", text.chars().take(500).collect::<String>());
    lines.iter().filter_map(|l| match l.kind {
        Kind::Added => Some(line('+', &l.text)),
        Kind::Removed => Some(line('−', &l.text)),
        _ => None,
    }).collect()
}

fn why(fault: &Fault) -> String {
    match fault {
        Fault::Changed => "Somebody else has changed the file in the meantime.".into(),
        Fault::Exists => "There is something with this name already.".into(),
        Fault::Other(why) => why.clone(),
    }
}

fn ended(result: &Result<impl Sized, Fault>) -> Outcome {
    result.as_ref().err().map_or(Outcome::Done, |f| Outcome::Failed(why(f)))
}

/// Something that an agent would like to change.
fn proposal(letter: &Letter) -> Note {
    let what = match letter.what {
        What::Edit { .. } => "Proposed a change",
        What::File { .. } => "Proposed a file",
        What::Note { .. } => "Proposed a note",
        What::Plan { .. } => "Proposed a plan",
    };
    let note = Note::new(Sort::Agents, what).by(&letter.agent).about(letter.what.name()).of(&letter.root).with("reason", letter.why.as_str()).with("task", letter.task.as_deref());
    match &letter.what {
        What::Edit { old, new, .. } => note.text("in place of", old).text("text", new),
        What::File { text, .. } | What::Note { text, .. } => note.text("text", text),
        What::Plan { ideas } => note.list("items", ideas.iter().map(|i| format!("{}: {}", i.kind.name(), i.title))),
    }
}

/// Everything that is different in the settings, each with what it was and what it is. Of lists, only what is new or gone.
fn different(before: &Value, after: &Value) -> Vec<(String, Value)> {
    let (Some(old), Some(new)) = (before.as_object(), after.as_object()) else { return Vec::new() };
    let mut out = Vec::new();
    for (name, now) in new {
        let was = old.get(name).unwrap_or(&Value::Null);
        // The places that were open last change all the time, and opening them is on record already.
        if was == now || ["recent", "servers"].contains(&name.as_str()) {
            continue;
        }
        let change = match (was, now) {
            (Value::Array(was), Value::Array(now)) => {
                let (new, gone): (Vec<_>, Vec<_>) = (now.iter().filter(|v| !was.contains(v)).collect(), was.iter().filter(|v| !now.contains(v)).collect());
                if new.is_empty() && gone.is_empty() {
                    continue;
                }
                json!({ "new": new, "gone": gone })
            }
            _ => json!({ "was": was, "is": now }),
        };
        out.push((name.replace('_', " "), change));
    }
    out
}

impl App {
    // ---- Writing

    /// Begin to write things down, if somebody has turned the log on.
    pub fn keep_log(&mut self, ctx: &Context, book: Book) {
        let wake = ctx.clone();
        self.audit.log = Log::new(book, self.my_name(), self.flow.clone(), move || wake.request_repaint());
        self.flow = std::mem::take(&mut self.flow).witnessed(std::sync::Arc::new(self.audit.log.clone()));
        self.audit.settings = serde_json::to_value(&self.settings).unwrap_or_default();
        self.record(Note::new(Sort::Program, "Started Chevron").with("system", std::env::consts::OS));
    }

    /// The last entry of this window. It must be on the disk before the program is gone.
    pub fn end_log(&mut self) {
        self.follow_runs();
        self.record(Note::new(Sort::Program, "Closed Chevron").list("without saving", self.all_docs().filter(|d| d.dirty).map(|d| d.path.clone().unwrap_or_else(|| d.title()))));
        self.audit.log.finish(Duration::from_secs(3));
    }

    pub fn record(&self, note: Note) {
        self.audit.log.add(note);
    }

    /// A note about the open project.
    pub fn note(&self, sort: Sort, what: impl Into<String>) -> Note {
        let note = Note::new(sort, what);
        match &self.workspace {
            Some(w) => note.of(Folder::from(w).key()).on(&w.machine),
            None => note,
        }
    }

    pub fn witness_command(&self, command: Command) {
        self.record(self.note(Sort::Program, "Chose a command").about(command.label()));
    }

    /// Write down what a result says. It runs before anything is done with it, so what was there before is still there.
    pub fn witness(&self, event: &Event) {
        if self.audit.log.listens() {
            self.notes(event).into_iter().for_each(|note| self.record(note));
        }
    }

    fn notes(&self, event: &Event) -> Vec<Note> {
        let nothing = Vec::new;
        match event {
            Event::Folder { machine, result } => {
                let root = result.as_deref().unwrap_or_default();
                vec![Note::new(Sort::Program, "Opened a project").about(name_of(root)).of(Folder::new(machine.clone(), root.to_owned()).key()).on(machine).ended(Outcome::of(result))]
            }
            Event::Started { draft, result } => {
                let root = result.as_deref().unwrap_or_default();
                vec![Note::new(Sort::Program, "Created a project").about(&draft.name).of(root).with("kind", draft.kind.name()).with("about", draft.about.as_str()).with("goal", draft.goal.as_str()).with("request", draft.request.as_deref()).ended(Outcome::of(result))]
            }
            Event::Again { files, .. } => {
                let open = |a: &&crate::desk::Again| a.read.is_ok();
                if files.iter().any(|a| open(&a)) { vec![self.note(Sort::Files, "Opened the files of the last time").list("files", files.iter().filter(open).map(|a| a.place.path.clone()))] } else { nothing() }
            }

            // ---- Files
            Event::Read { machine, path, result, purpose } => self.opened(machine, path, result, purpose),
            Event::Saved { id, machine, path, text, both, written, result, .. } => {
                let before = self.docs.iter().find(|d| d.id == *id).map(|d| d.saved_text().to_owned()).unwrap_or_default();
                let note = self.note(Sort::Files, "Saved a file").about(path).on(machine).ended(ended(result));
                // Together with what somebody else wrote, it is another text than the one here.
                let note = if both.is_some() { note.with("together with", "what somebody else has changed").file(path) } else { note.sum(written.clone()) };
                vec![if result.is_ok() { note.lines(before, both.as_ref().unwrap_or(text)) } else { note }]
            }
            Event::Created { machine, path, folder, result } => vec![self.note(Sort::Files, if *folder { "Created a folder" } else { "Created a file" }).about(path).on(machine).ended(ended(result))],
            Event::Previewed { machine, path, preview } => match preview {
                Preview::Text(_) | Preview::Picture(..) => {
                    let note = self.note(Sort::Files, "Looked at a file in the explorer").about(path).on(machine);
                    // Of a file on a server only the beginning came here.
                    vec![if machine.is_local() { note.file(path) } else { note }]
                }
                Preview::Folder(..) | Preview::Nothing(_) => nothing(),
            },
            // The explorer connects by itself when somebody goes to a server there.
            Event::Browsed { result: Err(Amiss::Away { host, said }), .. } => vec![Note::new(Sort::Program, "Connected to another computer").about(host).ended(Outcome::Failed(said.clone()))],
            Event::Drives { host, places } => {
                let is_first = !places.is_empty() && !self.servers.drives.contains_key(host);
                let is_known = self.line(host).is_some() || self.all_workspaces().any(|w| w.machine.host() == Some(host));
                if is_first && !is_known { vec![Note::new(Sort::Program, "Connected to another computer").about(host).with("for", "the explorer")] } else { nothing() }
            }
            Event::Picture { path, result } => vec![self.note(Sort::Files, "Opened a picture").about(path).file(path).ended(Outcome::of(result))],
            // One that is missing is looked for again and again, and nobody has seen it.
            Event::Hung { doc, file, result } => match self.docs.iter().find(|d| d.id == *doc) {
                Some(page) if result.is_ok() => vec![self.note(Sort::Files, "Showed a picture on a page").about(page.path.clone().unwrap_or_else(|| page.title())).on(&page.machine).with("picture", file.as_str())],
                _ => nothing(),
            },
            Event::Worked { machine, undo, done, error, .. } => self.worked(*undo, done.as_ref(), error.as_deref()).into_iter().map(|n| n.on(machine)).collect(),
            Event::Noted { name, body, result } => vec![Note::new(Sort::Files, "Wrote a note").about(result.as_deref().unwrap_or(name)).text("text", body).ended(ended(result))],
            Event::Shared(result) => vec![self.note(Sort::Files, "Shared the project with the team").about(result.as_deref().unwrap_or_default()).ended(Outcome::of(result))],
            Event::Search(what) => match what {
                search::Happened::Found { query, found, limited, .. } => {
                    if query.text.is_empty() {
                        return nothing();
                    }
                    let note = if self.search.everywhere { Note::new(Sort::Files, "Searched all projects") } else { self.note(Sort::Files, "Searched the project") };
                    vec![note.about(&query.text).with("files", found.len()).with("more than that", limited.then_some(true))]
                }
                search::Happened::Replaced { before, places, trouble } => {
                    let outcome = if trouble.is_empty() { Outcome::Done } else { Outcome::Failed(trouble.join(" ")) };
                    vec![self.note(Sort::Files, "Replaced a text in many files").about(&self.search.query.text).with("places", *places).list("files", before.iter().map(|b| b.path().to_owned())).ended(outcome)]
                }
                search::Happened::Restored { files, trouble } => {
                    let outcome = if trouble.is_empty() { Outcome::Done } else { Outcome::Failed(trouble.join(" ")) };
                    vec![self.note(Sort::Files, "Took back a replacement").with("files", *files).ended(outcome)]
                }
                // The whole answer comes later.
                search::Happened::Partly { .. } => nothing(),
            },
            Event::Guide(what) => match what {
                guide::Happened::Listed(true) => vec![self.note(Sort::Files, "Brought the list of files in the README up to date")],
                guide::Happened::Started(result) => vec![self.note(Sort::Files, "Started the user guide").ended(Outcome::of(result))],
                guide::Happened::Kept(result) => vec![self.note(Sort::Files, "Put a picture into the guide").ended(Outcome::of(result))],
                guide::Happened::Exported(result) => vec![self.note(Sort::Files, "Saved the guide as a web page").about(result.as_deref().unwrap_or_default()).ended(Outcome::of(result))],
                guide::Happened::Seen(_) | guide::Happened::Listed(false) | guide::Happened::Chosen { .. } => nothing(),
            },

            Event::Transfer(what) => self.transferred(what),

            // ---- Code
            Event::Help(what) => match what {
                help::Happened::Looked { language, program, result, .. } => match result {
                    Ok(None) => nothing(),
                    Ok(Some(_)) => vec![self.note(Sort::Code, "Started code help").about(language.name()).with("program", program.as_str())],
                    Err(_) => vec![self.note(Sort::Code, "Started code help").about(language.name()).with("program", program.as_str()).ended(Outcome::of(result))],
                },
                help::Happened::Installed { language, result } => vec![self.note(Sort::Code, "Installed code help").about(language.name()).ended(Outcome::of(result))],
                help::Happened::Changed { new, open, before, trouble } => {
                    let outcome = if trouble.is_empty() { Outcome::Done } else { Outcome::Failed(trouble.join(" ")) };
                    vec![self.note(Sort::Files, "Renamed something in the code").about(new).with("open files", *open).list("files", before.iter().map(|b| b.path().to_owned())).ended(outcome)]
                }
                help::Happened::Uses { .. } => nothing(),
            },
            Event::Chain(what) => match what {
                chain::Happened::Over { result, .. } => vec![self.note(Sort::Code, "Ran the tests of the app").ended(Outcome::of(result))],
                chain::Happened::Seen { .. } | chain::Happened::Heard { .. } | chain::Happened::Script { .. } => nothing(),
            },
            Event::Checked(what) => match what {
                checks::Happened::News { task, news: checks::News::State(state), .. } => self.tested(*task, state),
                checks::Happened::News { .. } | checks::Happened::Read { .. } => nothing(),
            },

            // ---- Agents
            Event::Accepted { task, index, result } => match result {
                // Those that worked are written down together with the decision.
                Ok(()) => nothing(),
                Err(_) => {
                    let task = self.agents.tasks.iter().find(|t| t.id == *task);
                    let name = task.and_then(|t| t.changes.get(*index)).map(|c| c.path.clone()).unwrap_or_default();
                    vec![Note::new(Sort::Agents, "Saved what an agent proposed").about(name).of(task.map(|t| t.root.clone()).unwrap_or_default()).ended(ended(result))]
                }
            },
            Event::Linked { client, result, links } => {
                let on = links.iter().any(|l| l.client == *client && l.state == LinkState::On);
                vec![Note::new(Sort::Agents, if on == result.is_ok() { "Connected an agent" } else { "Disconnected an agent" }).about(client.name()).ended(Outcome::of(result))]
            }
            Event::Errand(what) => self.told_by_errands(what),
            Event::Unopened(letter, why) => vec![Note::new(Sort::Agents, "Kept a proposal for later").about(letter.what.name()).of(&letter.root).with("agent", letter.agent.as_str()).ended(Outcome::Failed(why.clone()))],
            // If this does not work, the agent is not asked, and that is written down there.
            Event::Primed { .. } => nothing(),
            // What it proposes is written down by the agent's side of this.
            Event::PlannerDone { .. } => nothing(),

            // ---- Git
            Event::Git(what) => match what {
                repo::Happened::Did { root, act, commit, result } => vec![self.did(root, *act, commit.as_deref(), result)],
                repo::Happened::Connected { root, result } => vec![Note::new(Sort::Git, "Gave the project a place on a server").of(root).ended(Outcome::of(&result.as_ref().map(drop)))],
                repo::Happened::Copied { draft, result } => vec![Note::new(Sort::Git, "Copied a project from a server").about(&draft.address).of(result.as_deref().unwrap_or_default()).ended(Outcome::of(result))],
                repo::Happened::Looked { .. } | repo::Happened::Opened { .. } | repo::Happened::Ready { .. } => nothing(),
            },

            // ---- Boards and requests
            Event::BoardSaved(result) => match result {
                // What changed was written down when it did.
                Ok(None) => nothing(),
                Ok(Some(text)) => vec![Note::new(Sort::Plans, "Changed the board").about(text).of(&self.planning.root)],
                Err(_) => vec![Note::new(Sort::Plans, "Changed the board").of(&self.planning.root).ended(Outcome::of(result))],
            },
            Event::SpecMade { path, line, trouble } => match trouble {
                None if line.is_none() => nothing(),
                trouble => vec![Note::new(Sort::Plans, "Started a specification").about(path).of(&self.planning.root).ended(trouble.clone().map_or(Outcome::Done, Outcome::Failed))],
            },
            Event::Moved(result) => match result {
                Ok(()) => nothing(),
                Err(_) => vec![Note::new(Sort::Plans, "Moved a task").ended(Outcome::of(result))],
            },
            Event::Requested { id, work, result } => {
                let what = match work {
                    // The page asks for its questions.
                    Work::About => return nothing(),
                    Work::Submit => "Submitted a request",
                    Work::Draft => "Had requirements drafted",
                    Work::Review => "Saved decisions about requirements",
                    Work::Approve => "Approved a request",
                    Work::Plan => "Had a plan written",
                    Work::Note => "Wrote a note about a request",
                    Work::Deliver => "Got the approved file for a request",
                };
                let new = result.as_ref().ok().and_then(|r| r["id"].as_str()).unwrap_or_default();
                let unclear = result.as_ref().ok().filter(|r| r["wrong"].as_array().is_some_and(|w| !w.is_empty()));
                let outcome = unclear.map_or(Outcome::of(result), |r| Outcome::Refused(format!("The rules could not make sense of some checks: {}", r["wrong"])));
                vec![Note::new(Sort::Plans, what).about(if id.is_empty() { new } else { id }).ended(outcome)]
            }
            Event::RequestPlaced { id, root, result } => vec![Note::new(Sort::Plans, "Put a request on the board").about(id).of(root).list("items", result.clone().unwrap_or_default()).ended(Outcome::of(result))],
            Event::Delivered { id, root, result } => vec![Note::new(Sort::Plans, "Put what was approved into the project").about(id).of(root).ended(Outcome::of(result))],
            Event::Services(what) => self.served(what),

            // ---- Settings and sign-ins. Keys and passwords are never written down.
            Event::SignedIn { key: _, result } => {
                let (server, user) = result.clone().unwrap_or_default();
                vec![Note::new(Sort::Settings, "Signed in to an app server").about(server).with("as", user).ended(result.as_ref().err().map_or(Outcome::Done, |t| Outcome::Failed(t.text.clone())))]
            }
            Event::Keys(what) => match what {
                integrations::Happened::Tokens { result, .. } => vec![Note::new(Sort::Settings, "Signed in for an integration").ended(result.as_ref().err().map_or(Outcome::Done, |f| Outcome::Failed(f.text().into())))],
                integrations::Happened::Renewed { id, result } => {
                    let name = self.settings.integrations.iter().find(|i| i.id == *id).map_or(id, |i| &i.name);
                    vec![Note::new(Sort::Settings, "Renewed the sign-in of an integration").about(name).ended(result.as_ref().err().map_or(Outcome::Done, |f| Outcome::Failed(f.text().into())))]
                }
                integrations::Happened::Discovered { .. } => nothing(),
            },
            Event::Server(what) => match what {
                server::Happened::Connected { spot, result, .. } => vec![Note::new(Sort::Program, "Connected to another computer").about(&spot.host).with("folder", spot.folder.as_str()).ended(Outcome::of(&result.as_ref().map(drop)))],
                server::Happened::Held { number, state } => self.held(*number, state),
                server::Happened::Asked(_) | server::Happened::Withdrawn { .. } | server::Happened::News(_) => nothing(),
            },
            Event::Hub(what) => match what {
                // The user has given up in the meantime, so nothing comes of it.
                hub::Happened::Greeted { ticket, .. } if !self.hubs.waits_for(*ticket) => nothing(),
                hub::Happened::Greeted { hub, result, .. } => vec![Note::new(Sort::Settings, "Connected GitHub with a key").about(&hub.host).with("as", result.as_deref().ok()).ended(Outcome::of(result))],
                hub::Happened::KeyMade(result) => vec![Note::new(Sort::Settings, "Made a key for SSH").ended(Outcome::of(result))],
            },
            // It only counts once the key is in its place. `witness_foundry` writes that down.
            Event::Foundry(_) => nothing(),
            // The same, with `witness_model`.
            Event::Model(_) => nothing(),
            Event::Deployed => {
                let Some(deploy) = &self.deploy else { return nothing() };
                let end = deploy.running.as_ref().and_then(|p| p.lock().ok()?.end.clone());
                let outcome = end.and_then(Result::err).map_or(Outcome::Done, |t| Outcome::Failed(t.text));
                vec![Note::new(Sort::Program, "Deployed an app").about(deploy.title.trim()).of(&deploy.root).ended(outcome)]
            }

            // ---- The log itself
            Event::Audit(what) => match what {
                Happened::Looked { .. } => nothing(),
                Happened::Checked(result) => {
                    let outcome = match result {
                        Ok(Checked { wrong: Some(wrong), .. }) => Outcome::Failed(wrong.sentence()),
                        result => Outcome::of(result),
                    };
                    let checked = result.as_ref().ok();
                    vec![Note::new(Sort::Log, "Checked the audit log for changes").with("entries", checked.map(|c| c.count)).with("seal", checked.and_then(|c| Some(c.last.as_ref()?.1.clone()))).ended(outcome)]
                }
                Happened::Exported { path, result } => vec![Note::new(Sort::Log, "Exported the audit log").about(path).with("entries", result.as_ref().ok().copied()).ended(Outcome::of(result))],
            },

            // Chevron looks at these by itself, to show them or to offer something. Nothing happens to them.
            Event::Listed { .. } | Event::Indexed { .. } | Event::Places(_) | Event::Browsed { .. } | Event::Team { .. } | Event::Glanced { .. } | Event::Surveyed(_) => nothing(),
            Event::Apps { .. } | Event::Planned { .. } | Event::Found(_) | Event::Learned { .. } | Event::Projects(_) | Event::Links(_) => nothing(),
            Event::Board { .. } | Event::BoardTouched(_) | Event::Boards { .. } | Event::BoardsTouched => nothing(),
            Event::RulesFound(_) | Event::RulesChosen(_) | Event::RequestsRead(_) | Event::RequestsTouched => nothing(),
            Event::Left(_) | Event::Past(_) | Event::WrittenDown(_) => nothing(),
            // The file was written down when it was opened.
            Event::Told(..) | Event::Drawn(..) => nothing(),
            // Memory Alpha searches with every letter. What an agent gets from it is on record when it leaves.
            Event::Searched { .. } | Event::Gathered { .. } => nothing(),
            // The agent's side of this, which runs outside the window, writes down what is proposed.
            Event::Mail(_) | Event::Opened { .. } => nothing(),
        }
    }

    fn opened(&self, machine: &Machine, path: &str, result: &Result<(Vec<u8>, crate::machine::Stamp), String>, purpose: &Purpose) -> Vec<Note> {
        let what = match purpose {
            Purpose::Open => "Opened a file",
            Purpose::Reload(_) => "Gave up changes and loaded the file again",
            Purpose::Refresh(id) => {
                let new = self.docs.iter().find(|d| d.id == *id).is_some_and(|d| !d.dirty && !d.saving && result.as_ref().is_ok_and(|(_, stamp)| d.stamp.as_ref() != Some(stamp)));
                if !new {
                    return Vec::new();
                }
                "Loaded a file that another program has changed"
            }
        };
        let note = self.note(Sort::Files, what).about(path).on(machine).ended(Outcome::of(result));
        vec![match result {
            Ok((bytes, _)) => note.sum(bytes.clone()),
            Err(_) => note,
        }]
    }

    fn worked(&self, undo: bool, done: Option<&Done>, error: Option<&str>) -> Vec<Note> {
        let pairs = |all: &[(String, String)]| all.iter().map(|(from, to)| format!("{from} → {to}")).collect::<Vec<_>>();
        let (what, about, files) = match done {
            Some(Done::Moved(all)) => ("Moved or renamed files", all.first().map(|f| f.0.clone()), pairs(all)),
            Some(Done::Copied(all)) => ("Copied files", all.first().map(|f| f.0.clone()), pairs(all)),
            Some(Done::Made(path)) => ("Created a folder", Some(path.clone()), Vec::new()),
            Some(Done::Binned(all)) => ("Moved files to the bin", all.first().cloned(), all.clone()),
            None => ("Changed files in the explorer", None, Vec::new()),
        };
        if done.is_some_and(|_| files.is_empty() && about.is_none()) && error.is_none() {
            return Vec::new();
        }
        let note = self.note(Sort::Files, what).about(about.unwrap_or_default()).list("files", files).with("took back what was done before", undo.then_some(true));
        vec![note.ended(error.map_or(Outcome::Done, |e| Outcome::Failed(e.into())))]
    }

    fn transferred(&self, what: &transfer::Happened) -> Vec<Note> {
        let ended = |result: &Result<transfer::Arrived, String>| match result {
            Err(why) if why == transfer::STOPPED => Outcome::Refused("It was stopped. Files that were there by then stay there.".into()),
            result => Outcome::of(result),
        };
        let note = |what: &str, place: &Folder, path: &str| Note::new(Sort::Files, what).about(if path.is_empty() { place.root.clone() } else { place.path(path) }).of(place.key()).on(&place.machine);
        let left = |arrived: Option<&transfer::Arrived>| arrived.into_iter().flat_map(|a| &a.left).map(|(name, why)| format!("{name}: {why}")).collect::<Vec<_>>();
        match what {
            transfer::Happened::Uploaded { place, folder, result } => {
                let arrived = result.as_ref().ok();
                vec![note("Uploaded files", place, folder).with("result", arrived.map(|a| a.text.clone())).list("not uploaded", left(arrived)).ended(ended(result))]
            }
            transfer::Happened::Downloaded { place, path, result } => {
                let arrived = result.as_ref().ok();
                vec![note("Downloaded files", place, path).with("to", arrived.and_then(|a| a.show.clone())).list("not downloaded", left(arrived)).ended(ended(result))]
            }
            // Without a reason, the user only has to decide about files that are there already.
            transfer::Happened::Back(upload) => upload.trouble.iter().map(|why| note("Uploaded files", &upload.place, &upload.folder).ended(Outcome::Failed(why.clone()))).collect(),
            // The user is still looking at what would go.
            transfer::Happened::Packed { .. } => Vec::new(),
        }
    }

    /// Chevron looks after some connections all the time. Only what is different from before is worth an entry.
    fn held(&self, number: u64, state: &LineState) -> Vec<Note> {
        let Some(line) = self.line_with(number).filter(|l| l.state != *state) else { return Vec::new() };
        let note = |what: &str| Note::new(Sort::Program, what).about(&line.host).with("stays connected", true);
        match state {
            LineState::On => vec![note("Connected to another computer")],
            LineState::Needs(why) => vec![note("Connected to another computer").ended(Outcome::Failed(why.clone()))],
            LineState::Away(why) if line.state == LineState::On => vec![note("Lost the connection to another computer").ended(Outcome::Failed(why.clone()))],
            LineState::Away(_) | LineState::Connecting => Vec::new(),
        }
    }

    fn did(&self, root: &str, act: Act, commit: Option<&str>, result: &Result<String, String>) -> Note {
        let what = match act {
            Act::Begin => "Started a history with Git",
            Act::Introduce => "Told Git who the commits are from",
            Act::Commit => "Committed files",
            Act::Pull => "Pulled from the server",
            Act::Push => "Pushed to the server",
            Act::Switch => "Switched the branch",
            Act::LeaveMerge => "Went back to before the pull",
        };
        let note = Note::new(Sort::Git, what).of(root).with("commit", commit).ended(Outcome::of(result));
        match (act, &self.repo.doing) {
            (Act::Commit, Some((message, files))) => note.about(message.lines().next().unwrap_or_default()).with("message", message.as_str()).list("files", files.clone()),
            _ => note.about(result.as_deref().unwrap_or_default()),
        }
    }

    fn served(&self, what: &services::Happened) -> Vec<Note> {
        match what {
            services::Happened::SignedIn { key: _, result, .. } => {
                let account = result.as_ref().ok();
                vec![Note::new(Sort::Settings, "Signed in to a service with plans").about(account.map_or("", |a| a.service.name())).with("server", account.map(|a| a.server.clone())).with("as", account.map(|a| a.user.clone())).ended(Outcome::of(result))]
            }
            services::Happened::Added { done, trouble, .. } => {
                let name = |project: &str| Note::new(Sort::Plans, "Brought in a plan").about(name_of(project)).of(project);
                let mut out: Vec<Note> = done.iter().map(|(project, result)| name(project).with("items", result.as_ref().ok().copied()).ended(Outcome::of(result))).collect();
                out.extend(trouble.as_ref().map(|t| Note::new(Sort::Plans, "Brought in a plan").ended(Outcome::Failed(format!("{t:?}")))));
                out
            }
            services::Happened::Updated { service, roots, news, trouble } => {
                // It looks for news all the time, and mostly there are none.
                if *news == source::Outcome::default() && trouble.is_none() {
                    return Vec::new();
                }
                let note = Note::new(Sort::Plans, "Brought plans up to date").about(service.name()).list("projects", roots.clone()).with("new", news.added);
                vec![note.list("changed", news.changed.clone()).list("gone", news.gone.clone()).ended(trouble.as_ref().map_or(Outcome::Done, |t| Outcome::Failed(t.text.clone())))]
            }
            services::Happened::Sent { results, .. } => results.iter().map(|(root, key, result)| Note::new(Sort::Plans, "Sent a change to a service with plans").about(key).of(root).ended(Outcome::of(result))).collect(),
            services::Happened::Places { .. } | services::Happened::Parts { .. } | services::Happened::Found { .. } | services::Happened::ToSend(_) => Vec::new(),
        }
    }

    fn told_by_errands(&self, what: &errand::Happened) -> Vec<Note> {
        let about = |token: &str, what: &str| {
            let task = self.agents.tasks.iter().find(|t| t.token == token);
            let note = Note::new(Sort::Agents, what);
            task.map(|t| Note::new(Sort::Agents, what).by(t.who.name()).about(&t.title).of(&t.root).with("task", t.card.as_deref())).unwrap_or(note)
        };
        match what {
            errand::Happened::Answered { token, result, .. } => match result {
                // It is asked again and again, and says nothing new most of the time.
                Ok(reply) if reply.state == a2a::State::Working && reply.said.is_empty() => Vec::new(),
                Ok(reply) => {
                    let said = reply.said.iter().filter_map(|p| if let a2a::Piece::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join("\n");
                    let state = format!("{:?}", reply.state).to_lowercase();
                    let outcome = if matches!(reply.state, a2a::State::Failed | a2a::State::Refused) { Outcome::Failed(String::new()) } else { Outcome::Done };
                    vec![about(token, "Answered from another computer").with("state", state).text("answer", said).ended(outcome)]
                }
                Err(fault) => vec![about(token, "Answered from another computer").ended(Outcome::Failed(fault.text("The agent")))],
            },
            errand::Happened::Unpacked { token, letters, trouble } => {
                let refused = trouble.iter().map(|(name, why)| about(token, "Proposed something that does not fit").about(name).ended(Outcome::Refused(why.clone())));
                letters.iter().map(proposal).chain(refused).collect()
            }
            errand::Happened::CalledBack { token, result } => vec![about(token, "Was called back").ended(result.as_ref().err().map_or(Outcome::Done, |f| Outcome::Failed(f.text("The agent"))))],
            errand::Happened::Found { .. } | errand::Happened::Tried { .. } | errand::Happened::Listed { .. } | errand::Happened::Seen { .. } => Vec::new(),
            errand::Happened::Packed { .. } | errand::Happened::Refreshed { .. } | errand::Happened::Reported(_) | errand::Happened::Left(_) => Vec::new(),
        }
    }

    fn tested(&self, id: u64, state: &checks::State) -> Vec<Note> {
        let outcome = match state {
            checks::State::Copying | checks::State::Running | checks::State::Comparing => return Vec::new(),
            checks::State::Done => Outcome::Done,
            checks::State::Stopped => Outcome::Refused("Stopped".into()),
            // The reason is what the tests or a compiler printed, and that may hold data.
            checks::State::Failed(_) => Outcome::Failed("The tests could not run.".into()),
        };
        let Some(task) = self.agents.tasks.iter().find(|t| t.id == id) else { return Vec::new() };
        let tests = task.checks.tests.as_ref().map(|t| t.all.as_slice()).unwrap_or_default();
        let count = |outcome| tests.iter().filter(|t| t.outcome == outcome).count();
        let note = Note::new(Sort::Code, "Tested what an agent proposed").about(&task.title).of(&task.root).with("agent", task.who.name());
        let locked = task.checks.tests.as_ref().is_some_and(|t| t.locked);
        let note = note.with("could reach", if locked { "only the copy" } else { "the network and all files" });
        let note = note.with("passed", count(checks::Outcome::Passed)).with("failed", count(checks::Outcome::Failed)).with("skipped", count(checks::Outcome::Skipped));
        vec![note.list("those that failed", tests.iter().filter(|t| t.outcome == checks::Outcome::Failed).map(|t| t.name.clone())).ended(outcome)]
    }

    // ---- What does not arrive as a result

    /// The settings were saved. Write down what is different from the last time.
    pub fn witness_settings(&mut self) {
        self.audit.log.call_me(self.my_name());
        if self.audit.log.book().is_none() {
            return;
        }
        let now = serde_json::to_value(&self.settings).unwrap_or_default();
        let before = std::mem::replace(&mut self.audit.settings, now);
        for (name, change) in different(&before, &self.audit.settings) {
            self.record(Note::new(Sort::Settings, "Changed a setting").about(name).with("change", change));
        }
    }

    /// Write down which code has started or ended since the last look. What it printed is not kept, as that may be data.
    pub fn follow_runs(&mut self) {
        let mut notes = Vec::new();
        for session in &mut self.sessions {
            let machine = session.remote.clone().map_or(Machine::Local, Machine::Ssh);
            let (language, program, folder) = (session.language.name(), session.program.clone(), Folder::new(machine, session.folder.clone()).key());
            let host = session.host().map(str::to_owned);
            let last: Vec<u64> = session.runs.iter().map(crate::session::Run::id).collect();
            for (at, run) in session.runs.iter_mut().enumerate() {
                if run.told == run.state {
                    continue;
                }
                let about = |what| {
                    let note = Note::new(Sort::Code, what).about(if run.code.file.is_empty() { "the console" } else { &run.code.file }).of(&folder).with("server", host.as_deref());
                    note.with("language", language).with("program", program.as_str()).with("run", run.id())
                };
                // Code that went on after a pause has several parts. The first one starts, and the last one ends.
                if run.told == RunState::Waiting && !run.continued && run.begun {
                    let scope = match run.code.scope {
                        Scope::Part => "a part",
                        Scope::File => "the whole file",
                        Scope::Debug => "the whole file, with breakpoints",
                    };
                    notes.push(about("Ran code").with("scope", scope).with("line", run.code.line + 1).text("code", &run.code.text).ended(Outcome::Started));
                }
                if run.state == RunState::Done && !run.begun {
                    // Chevron says why, in place of what the code would have printed. Something that an earlier run
                    // printed too late may follow.
                    let why = run.output.iter().find_map(|o| if let Output::Note(t) | Output::Error(t) = o { Some(t.trim().to_owned()) } else { None });
                    notes.push(about("Did not run code").with("line", run.code.line + 1).text("code", &run.code.text).ended(Outcome::Refused(why.unwrap_or_default())));
                } else if run.state == RunState::Done && !last[at + 1..].contains(&run.id()) {
                    let error = run.output.iter().rev().find_map(|o| if let Output::Error(e) = o { Some(e.trim().to_owned()) } else { None });
                    let pictures = run.output.iter().filter(|o| matches!(o, Output::Picture(_))).count();
                    notes.push(about("Finished code").with("plots", Some(pictures).filter(|n| *n > 0)).ended(match error {
                        // An error is what code prints, too: it may quote a row of a table. Only what Chevron says is kept.
                        Some(error) if error == STOPPED => Outcome::Refused("It was stopped.".into()),
                        Some(error) if error == gone(language) => Outcome::Failed(error),
                        Some(_) => Outcome::Failed("The code ended with an error.".into()),
                        None if run.cut => Outcome::Refused("It was stopped.".into()),
                        None => Outcome::Done,
                    }));
                }
                run.told = run.state;
            }
        }
        notes.into_iter().for_each(|note| self.record(note));
    }

    /// Write down that a terminal has started or ended. What is typed there stays between the user and the program.
    pub fn witness_terminal(&self, what: &str, terminal: &crate::terminal::Terminal, outcome: Outcome) {
        let start = &terminal.start;
        self.record(self.note(Sort::Code, what).about(&start.name).with("program", start.program.as_str()).with("folder", start.folder.as_deref()).list("arguments", start.args.clone()).ended(outcome));
    }

    pub fn witness_table(&self, path: &str) {
        self.record(self.note(Sort::Files, "Opened a table").about(path).file(path));
    }

    pub fn witness_map(&self, source: &maps::Source) {
        self.record(match source {
            maps::Source::File(path) => self.note(Sort::Files, "Opened a map").about(path).file(path),
            maps::Source::Variable(name) => self.note(Sort::Files, "Opened a map of a variable").about(name),
        });
    }

    pub fn witness_item(&self, root: &str, before: &Item, after: &Item) {
        self.record(Note::new(Sort::Plans, "Changed the board").about(format!("{} {}", after.key, after.title)).of(root).list("changes", changes(&before.print(), &after.print())));
    }

    /// The user has asked an agent something, and this is what it gets.
    pub fn witness_question(&self, id: u64, text: &str, context: Vec<String>) {
        let Some(task) = self.agents.tasks.iter().find(|t| t.id == id) else { return };
        let models = if let Who::Inside(agent) = &task.who { match agent {
            Agent::Own => self.settings.model_in_use().map(|m| format!("{} in {}", m.name, m.place())),
            agent => self.foundry_for(*agent).map(|f| format!("{} in {} ({})", f.for_agent(*agent).unwrap_or_default(), foundry::NAME, f.resource)),
        } } else { None };
        self.record(Note::new(Sort::Agents, "Asked an agent").about(&task.title).of(&task.root).with("agent", task.who.name()).with("task", task.card.as_deref()).with("conversation", id).with("models from", models).text("question", text).list("from Memory Alpha", context));
    }

    /// The question stays here, for example because the user does not let agents use the project.
    pub fn witness_no_question(&self, id: u64, why: &str) {
        let Some(task) = self.agents.tasks.iter().find(|t| t.id == id) else { return };
        self.record(Note::new(Sort::Agents, "Did not ask an agent").about(&task.title).of(&task.root).with("agent", task.who.name()).with("conversation", id).ended(Outcome::Refused(why.to_owned())));
    }

    /// An agent has made a newer plan, so nobody has to decide about this one.
    pub fn witness_replaced(&self, letter: &Letter) {
        self.record(Note::new(Sort::Agents, "Did not take what an agent proposed").about(letter.what.name()).of(&letter.root).with("agent", letter.agent.as_str()).with("kind", "a plan").ended(Outcome::Refused("A newer plan took its place.".into())));
    }

    /// What came of the wish to use models from there. The key is nobody's business.
    pub fn witness_foundry(&self, foundry: &Foundry, result: &Result<(), String>) {
        self.record(Note::new(Sort::Settings, format!("Connected {}", foundry::NAME)).about(&foundry.resource).list("for", foundry.agents().into_iter().map(str::to_owned)).ended(Outcome::of(result)));
    }

    /// The same for a model that Chevron's own agent works with.
    pub fn witness_model(&self, what: &str, model: &Model, result: &Result<(), String>) {
        self.record(Note::new(Sort::Settings, what).about(&model.name).with("place", model.place()).ended(Outcome::of(result)));
    }

    /// Write down what an agent in the window says. It arrives in many small pieces, so its answer waits until it is done.
    pub fn witness_agent(&self, id: u64, message: &Message) {
        let Some(task) = self.agents.tasks.iter().find(|t| t.id == id) else { return };
        let about = |what: &str, about: &str| Note::new(Sort::Agents, what).by(task.who.name()).about(about).of(&task.root).with("conversation", id);
        let answered = || {
            let said: Vec<&str> = task.entries.iter().rev().take_while(|e| !matches!(e, Said::You(_))).filter_map(|e| if let Said::Agent(text) = e { Some(text.as_str()) } else { None }).collect();
            about("Answered", &task.title).text("answer", said.into_iter().rev().collect::<Vec<_>>().join("\n\n"))
        };
        match message {
            Message::Say(_) => {}
            Message::Step(text) => self.record(about("Did a step", text)),
            Message::Steps(steps) => {
                let line = |s: &Planned| format!("{}: {}", match s.state { Progress::Waiting => "to do", Progress::Doing => "doing", Progress::Done => "done" }, s.text);
                self.record(about("Planned its steps", &task.title).list("steps", steps.iter().map(line)));
            }
            Message::Done => self.record(answered()),
            Message::Failed(why) => self.record(answered().ended(Outcome::Failed(why.clone()))),
        }
    }

    pub fn witness_decision(&self, entry: &history::Entry) {
        let what = match (entry.sort, &entry.decision) {
            (_, Decision::Unfit(_)) => "Did not take what an agent proposed",
            (_, Decision::Accepted) => "Accepted what an agent proposed",
            (_, Decision::Rejected) => "Rejected what an agent proposed",
        };
        let outcome = match &entry.decision {
            Decision::Accepted | Decision::Rejected => Outcome::Done,
            Decision::Unfit(why) => Outcome::Refused(why.clone()),
        };
        let kind = match entry.sort {
            history::Sort::Change => "a change",
            history::Sort::NewFile => "a new file",
            history::Sort::Note => "a note",
            history::Sort::Plan => "a plan",
        };
        let note = Note::new(Sort::Agents, what).about(&entry.name).of(&entry.root).with("agent", entry.agent.as_str()).with("kind", kind).with("task", entry.task.as_ref().map(|t| format!("{} {}", t.0, t.1)));
        let note = note.list("for", entry.meets.clone()).with("reason", entry.why.join("\n")).with("lines added", entry.added).with("lines removed", entry.removed).with("checks", entry.checks.as_deref());
        let lines = entry.lines.iter().filter(|l| matches!(l.0, '+' | '-')).map(|l| format!("{} {}", l.0, l.2)).collect::<Vec<_>>().join("\n");
        self.record(note.text("changed lines", lines).ended(outcome));
    }

    // ---- The page

    pub fn show_log(&mut self, ctx: &Context) {
        self.front();
        let page = &mut self.audit;
        (page.shown, page.focus, page.open, page.asked) = (true, true, None, None);
        page.most = PIECE;
        self.follow_log(ctx);
    }

    /// What the page is about at the moment.
    pub fn log_question(&self) -> Question {
        let project = self.workspace.as_ref().filter(|_| self.audit.only_here).map(|w| Folder::from(w).key());
        let since = self.audit.days.before().and_then(|n| Local::now().date_naive().checked_sub_days(Days::new(n)));
        Question { words: self.audit.query.trim().to_owned(), sort: self.audit.sort, project, since }
    }

    /// Say so when nothing can be written, and look again when there is something new. Runs in every frame.
    pub fn follow_log(&mut self, ctx: &Context) {
        let trouble = self.audit.log.trouble();
        if trouble != self.audit.told {
            if let Some(why) = &trouble {
                self.fail(ctx, format!("The audit log cannot be written now: {why}. What happens is added once it can be"));
            }
            self.audit.told = trouble;
        }
        let Some(book) = self.audit.log.book().cloned().filter(|_| self.audit.shown && !self.audit.looking) else { return };
        let now = (self.log_question(), self.audit.most, self.audit.log.written());
        if self.audit.asked.as_ref() == Some(&now) {
            return;
        }
        self.audit.ticket += 1;
        self.audit.looking = true;
        let (ticket, question, most) = (self.audit.ticket, now.0.clone(), now.1);
        self.audit.asked = Some(now);
        self.quietly(ctx, move || Event::Audit(Happened::Looked { ticket, result: book.find(&question, most) }));
    }

    /// Another window or an agent may have written something in the meantime.
    pub fn look_at_log(&mut self) {
        self.audit.asked = None;
    }

    pub fn turn_log(&mut self, on: bool) {
        self.audit.log.turn(on);
        self.audit.checked = None;
    }

    pub fn check_log(&mut self, ctx: &Context) {
        let Some(book) = self.audit.log.book().cloned().filter(|_| !self.audit.checking) else { return };
        (self.audit.checking, self.audit.checked) = (true, None);
        let log = self.audit.log.clone();
        self.job(ctx, move || {
            // What has just happened belongs to it, too.
            log.finish(Duration::from_secs(5));
            Event::Audit(Happened::Checked(book.check()))
        });
    }

    /// Save what the page shows as a table, and also what it has no room for.
    pub fn export_log(&mut self, ctx: &Context, path: String, replace: bool) {
        let Some(book) = self.audit.log.book().cloned() else { return };
        let question = self.log_question();
        self.job(ctx, move || Event::Audit(Happened::Exported { result: book.export(&question, Path::new(&path), replace), path }));
    }

    /// A name for the table.
    pub fn log_file_name(&self) -> String {
        format!("Chevron Audit Log {}.csv", Local::now().format("%Y-%m-%d"))
    }

    pub fn log_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Looked { ticket, result } => {
                self.audit.looking = false;
                if ticket == self.audit.ticket {
                    self.audit.loaded = true;
                    match result {
                        Ok(found) => (self.audit.found, self.audit.unreadable) = (found, None),
                        Err(why) => self.audit.unreadable = Some(why),
                    }
                }
            }
            Happened::Checked(result) => {
                self.audit.checking = false;
                match result {
                    Ok(checked) => self.audit.checked = Some(checked),
                    Err(why) => self.fail(ctx, format!("The audit log could not be checked: {why}")),
                }
            }
            Happened::Exported { path, result } => match result {
                Ok(count) => self.tell(ctx, format!("Saved {} in {}", how_many(count as i64), name_of(&path))),
                Err(why) => self.fail(ctx, format!("The audit log could not be exported: {why}")),
            },
        }
    }

    #[cfg(test)]
    pub fn log_is_busy(&self) -> bool {
        self.audit.looking
    }
}

/// The log for a program without a window, such as the one that agents start.
pub fn without_window(book: Option<Book>, me: String, flow: Flow) -> (Log, Flow) {
    let Some(book) = book else { return (Log::default(), flow) };
    let log = Log::new(book, me, flow.clone(), || {});
    (log.clone(), flow.witnessed(std::sync::Arc::new(log)))
}

/// A note about what an agent did with one of Chevron's tools.
pub fn used_tool(agent: &str, root: &str, tool: &str, given: &Value, answer: Option<&Result<Vec<String>, String>>) -> Note {
    let bytes = answer.and_then(|a| a.as_ref().ok()).map(|parts| parts.iter().map(String::len).sum::<usize>());
    let outcome = match answer {
        None => Outcome::Failed("There is no such tool.".into()),
        Some(answer) => Outcome::of(answer),
    };
    let texts: Vec<(&str, &str)> = given.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))).collect();
    let file = ["path", "query", "key", "title", "question", "task"].iter().find_map(|k| Some(texts.iter().find(|t| t.0 == *k)?.1)).unwrap_or_default();
    let note = Note::new(Sort::Agents, format!("Used the tool {}", tool.chars().take(60).collect::<String>())).by(agent).about(file).of(root).with("bytes in the answer", bytes);
    // A long text is cut like all others.
    let whole = given.to_string();
    if whole.len() > 20_000 { note.text("given", whole) } else { note.with("given", given.clone()) }.ended(outcome)
}
