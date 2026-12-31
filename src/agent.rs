//! Work done by AI agents: what was asked, what they say, and the changes they propose.
//!
//! An agent never writes to a file. It proposes a new text, and only the user can accept it. Every proposal comes
//! as a letter, see `outside`. Agents that work for a task in the window are run by `worker`: it takes requests from
//! `outbox`, and what they say arrives through `App::hear`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use dataflow::{Cleared, To};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

use crate::a2a::Contact;
use crate::app::{App, Event, Workspace};
use crate::audit::{Note, Sort};
use crate::checks::{Fault as Trouble, Report};
use crate::connect::Client;
use crate::memory::Source;
use crate::document::Document;
use crate::explorer::name_of;
use crate::folder::{Folder, is_far};
use crate::machine::{Expect, Fault, Machine};
use crate::history::Decision;
use crate::mail::Answer;
use crate::mcp::Server;
use crate::memory::same_path;
use crate::relay::Door;
use crate::settings::Settings;
use crate::team::together;
use crate::worker::{Order, Worker};

/// More than this many agents without anything to do are not kept running.
const RESTING: usize = 3;
/// What was said before is sent again if a program had to be started anew, but no more than this.
const EARLIER: usize = 24_000;

/// An agent that can work inside the window.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Copilot,
    /// Chevron's own, with a model that the user has connected.
    Own,
}

impl Agent {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Copilot, Self::Own];

    pub fn name(self) -> &'static str {
        self.client().map_or("Chevron Agent", Client::name)
    }

    /// The program that has to be installed for it.
    pub fn client(self) -> Option<Client> {
        match self {
            Self::Claude => Some(Client::Claude),
            Self::Copilot => Some(Client::Copilot),
            Self::Own => None,
        }
    }

    /// Where something goes that this agent gets.
    pub fn place(self) -> To {
        To::new(dataflow::Kind::Agent, self.name())
    }
}

/// Who works on a task.
#[derive(Clone, PartialEq, Debug)]
pub enum Who {
    Inside(Agent),
    /// Started elsewhere by the user. It proposes changes, but cannot be asked for them here.
    Outside(String),
    /// Runs somewhere else all the time, and gets tasks from here (see `errand`).
    Elsewhere(Contact),
}

impl Who {
    pub fn name(&self) -> &str {
        match self {
            Self::Inside(agent) => agent.name(),
            Self::Outside(name) => name,
            Self::Elsewhere(contact) => &contact.name,
        }
    }
}

/// How agents are started. Tests put something of their own here.
pub type Start = Box<dyn Fn(&App, &Context, Agent, &Folder, &str) -> Result<Worker, String>>;

#[derive(Default)]
pub struct Agents {
    /// Those that the user wants in the window, and that are on this computer.
    pub connected: Vec<Agent>,
    pub tasks: Vec<Task>,
    /// The task on show. `None` while writing a new one.
    pub current: Option<u64>,
    /// Which agent gets the next new task.
    pub chosen: usize,
    pub draft: String,
    /// The next question is for a plan. Only Chevron's own agent knows the difference.
    pub plan_first: bool,
    /// Put the keyboard in the box for writing to an agent.
    pub focus: bool,
    pub outbox: Vec<Request>,
    /// Questions for agents that first have to learn how to work in the project.
    held: Vec<Request>,
    /// `None` keeps every question in the outbox.
    pub start: Option<Start>,
    /// The programs that work, one for each task.
    pub workers: HashMap<u64, Worker>,
    last_id: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Request {
    /// `context` is what Memory Alpha adds, exactly as the agent should get it. `earlier` is what was said before,
    /// in case that the agent has to be started again.
    Ask { task: u64, agent: Agent, text: Cleared<String>, context: Option<Cleared<String>>, earlier: Option<Cleared<String>>, looking: Option<Cleared<String>> },
    Stop { task: u64 },
}

impl Request {
    fn task(&self) -> u64 {
        match self {
            Self::Ask { task, .. } | Self::Stop { task } => *task,
        }
    }
}

pub struct Task {
    pub id: u64,
    /// Where the work happens, and what everything else calls that. Another folder may be open by the time it finishes.
    pub folder: Folder,
    pub root: String,
    pub who: Who,
    /// Letters from an agent in the window carry this. Nobody else knows it.
    pub token: String,
    /// The task on the board that it is about.
    pub card: Option<String>,
    pub title: String,
    pub entries: Vec<Entry>,
    pub changes: Vec<Change>,
    pub working: bool,
    /// It has a question, and goes on once the user has answered.
    pub asks: bool,
    /// How often the user stopped it. Work from before a stop does not count any more.
    pub stops: usize,
    /// The place on the page that the agent was told about last.
    looking: Option<String>,
    /// Whether the agent is known to have Chevron's tools.
    equipped: bool,
    /// The user wants to see a plan before anything is proposed.
    plan: bool,
    /// What the checks say about its changes.
    pub checks: Report,
    /// The user has asked it whether the README and the guide are still right.
    pub asked_about_guide: bool,
    /// The user has closed its tab in the split screen.
    pub put_away: bool,
    /// The user's instructions for the project, for an agent that has not started yet, and where they are from.
    primer: Option<(String, String)>,
    /// They are being read.
    priming: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Entry {
    You(String),
    Agent(String),
    /// Something the agent did, such as reading a file.
    Step(String),
    /// What it is going to do, and how far it is.
    Steps(Vec<Planned>),
    /// What the agent got from Memory Alpha: passages, and how many other projects it knows by name.
    Context { sources: Vec<Source>, projects: usize },
    Problem(String),
}

/// What an agent in the window tells the editor. What it proposes comes as a letter.
#[derive(Debug)]
pub enum Message {
    /// More of its answer. Pieces that follow each other are joined.
    Say(String),
    Step(String),
    /// All steps of its work, each time that one of them changes.
    Steps(Vec<Planned>),
    Done,
    Failed(String),
}

/// One step of what an agent is going to do.
#[derive(Clone, PartialEq, Debug)]
pub struct Planned {
    pub text: String,
    pub state: Progress,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
    Waiting,
    Doing,
    Done,
}

pub struct Change {
    machine: Machine,
    /// The folder it must stay in: the task's, or the one with notes.
    root: String,
    pub path: String,
    /// The path inside that folder.
    pub name: String,
    /// `None` for a new file.
    pub before: Option<String>,
    pub after: String,
    pub lines: Vec<Line>,
    pub added: usize,
    pub removed: usize,
    pub verdict: Verdict,
    /// The letters that this comes from, and the reasons in them.
    pub letters: Vec<String>,
    pub why: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Waiting,
    Saving,
    Accepted,
    Rejected,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Same,
    Added,
    Removed,
    /// Unchanged lines left out here.
    Gap,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub kind: Kind,
    /// Line number, counted from 1: in the old text for removed lines, otherwise in the new one.
    pub number: usize,
    pub text: String,
}

impl Task {
    /// Whether it is about this project.
    pub fn is_in(&self, project: &Workspace) -> bool {
        Folder::from(project).is(&self.root)
    }

    pub fn waiting(&self) -> usize {
        self.changes.iter().filter(|c| c.verdict == Verdict::Waiting).count()
    }

    /// Whether the agent has not finished: it works, or it has a question.
    pub fn is_busy(&self) -> bool {
        self.working || self.asks
    }

    /// Whether something is still going on in it, or waits for the user.
    pub fn is_open(&self) -> bool {
        self.is_busy() || self.waiting() > 0
    }
}

impl Agents {
    pub fn begin(&mut self, who: Who, folder: Folder, title: String) -> u64 {
        self.last_id += 1;
        let token = crate::ssh::random_hex();
        self.tasks.push(Task { id: self.last_id, root: folder.key(), folder, who, token, card: None, title, entries: Vec::new(), changes: Vec::new(), working: false, asks: false, stops: 0, looking: None, equipped: false, plan: false, checks: Report::default(), asked_about_guide: false, put_away: false, primer: None, priming: false });
        self.last_id
    }

    pub fn task(&mut self, id: u64) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|t| t.id == id)
    }

    pub fn working(&self) -> bool {
        self.tasks.iter().any(|t| t.working)
    }

    /// Changes that need a decision, over all tasks.
    pub fn waiting(&self) -> usize {
        self.tasks.iter().map(Task::waiting).sum()
    }
}

impl Change {
    pub fn new(machine: Machine, root: String, path: String, name: String, before: Option<String>, after: String) -> Self {
        let lines = compare(before.as_deref().unwrap_or_default(), &after);
        let count = |kind| lines.iter().filter(|l| l.kind == kind).count();
        Self { added: count(Kind::Added), removed: count(Kind::Removed), machine, root, path, name, before, after, lines, verdict: Verdict::Waiting, letters: Vec::new(), why: Vec::new() }
    }
}

impl Change {
    /// Whether it is no file of this project, but a note for Memory Alpha.
    pub fn goes_elsewhere(&self, root: &str) -> bool {
        self.machine.is_local() && !same_path(&self.root, root)
    }

    /// New lines with characters that nobody would see, and what they are.
    pub fn hidden(&self) -> Vec<Trouble> {
        let new = self.lines.iter().filter(|l| l.kind == Kind::Added);
        new.filter_map(|l| {
            let found = hidden(&l.text);
            let mut names: Vec<String> = found.iter().map(|(_, c)| format!("U+{:04X}", u32::from(*c))).collect();
            names.sort();
            names.dedup();
            let more = names.len().saturating_sub(3);
            names.truncate(3);
            let names = if more > 0 { format!("{} and {more} more", names.join(", ")) } else { names.join(", ") };
            let text = if found.len() == 1 { format!("A hidden character: {names}") } else { format!("{} hidden characters: {names}", found.len()) };
            (!found.is_empty()).then(|| Trouble { file: self.name.clone(), line: l.number, text })
        })
        .collect()
    }
}

/// The changed lines, with a few unchanged ones around them.
pub fn compare(before: &str, after: &str) -> Vec<Line> {
    let diff = TextDiff::configure().timeout(Duration::from_millis(400)).diff_lines(before, after);
    let mut out = Vec::new();
    let mut expected = 0;
    for group in diff.grouped_ops(3) {
        for (i, change) in group.iter().flat_map(|op| diff.iter_changes(op)).enumerate() {
            if i == 0 && change.old_index() != Some(expected) && change.old_index().is_some() {
                out.push(Line { kind: Kind::Gap, number: 0, text: String::new() });
            }
            expected = change.old_index().map_or(expected, |n| n + 1);
            let (kind, index) = match change.tag() {
                ChangeTag::Equal => (Kind::Same, change.new_index()),
                ChangeTag::Insert => (Kind::Added, change.new_index()),
                ChangeTag::Delete => (Kind::Removed, change.old_index()),
            };
            let text = change.value().trim_end_matches(['\n', '\r']).to_owned();
            out.push(Line { kind, number: index.unwrap_or_default() + 1, text });
        }
    }
    out
}

/// Where a text has characters that show nothing, or that turn the direction of writing. With them, code can look
/// different from what a program reads. Those that belong to a word or an emoji, as in Persian, are left alone.
pub fn hidden(text: &str) -> Vec<(usize, char)> {
    let odd = |c: char| match c {
        '\t' => false,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' => true,
        '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' => true,
        '\u{e0000}'..='\u{e0fff}' => true,
        c => c.is_control(),
    };
    if text.bytes().all(|b| b == b'\t' || (b' '..=b'~').contains(&b)) {
        return Vec::new();
    }
    let word = |c: Option<char>| c.is_some_and(|c| !c.is_ascii() && !odd(c));
    let style = |c: char| matches!(c, '\u{fe0e}' | '\u{fe0f}');
    let mut out = Vec::new();
    let (mut last, mut earlier) = (None, None);
    let mut rest = text.char_indices().peekable();
    while let Some((at, c)) = rest.next() {
        let next = rest.peek().map(|n| n.1);
        // One sign for the look of an emoji or a key, and joiners between two letters or emoji.
        let belongs = (style(c) && (word(last) || next == Some('\u{20e3}')))
            || (matches!(c, '\u{200c}' | '\u{200d}') && word(next) && (word(last) || (last.is_some_and(style) && word(earlier))));
        if odd(c) && !belongs {
            out.push((at, c));
        }
        (earlier, last) = (last, Some(c));
    }
    out
}

/// The path inside the folder, or `None` for anything outside it.
pub fn inside(machine: &Machine, root: &str, path: &str) -> Option<(String, String)> {
    // An agent on another computer may write "C:/x". Where that is no drive, it must not become a folder "C:".
    if !cfg!(windows) && matches!(path.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic()) {
        return None;
    }
    let full = if Path::new(path).is_absolute() { path.to_owned() } else { machine.join(root, path) };
    let name = machine.relative(root, &full)?;
    let honest = !name.is_empty() && !name.split('/').any(|part| matches!(part, "" | "." | ".."));
    honest.then_some((full, name))
}

impl App {
    /// Send what was written to an agent, as a new task or as part of the one on show.
    pub fn ask(&mut self, ctx: &Context) {
        if let Some(id) = self.agents.current.filter(|id| self.agents.tasks.iter().any(|t| t.id == *id && matches!(t.who, Who::Elsewhere(_)))) {
            return self.reply_elsewhere(ctx, id);
        }
        let text = self.agents.draft.trim().to_owned();
        if text.is_empty() || self.agent_at_hand().is_none() || self.workspace.is_none() {
            return;
        }
        let current = self.agents.current.filter(|id| self.agents.tasks.iter().any(|t| t.id == *id && matches!(t.who, Who::Inside(_))));
        let Some(id) = current.or_else(|| self.begin_here(text.lines().next().unwrap_or_default().to_owned())) else { return };
        self.agents.draft.clear();
        self.agents.current = Some(id);
        self.send(ctx, id, &text, None);
    }

    /// Start a conversation of its own with this question. What the user is writing at the moment stays where it is.
    /// Memory Alpha looks for what it is about.
    pub fn ask_anew(&mut self, ctx: &Context, title: String, text: &str, about: String) -> Option<u64> {
        let id = self.begin_here(title)?;
        if self.agents.draft.trim().is_empty() {
            self.agents.current = Some(id);
        }
        self.send(ctx, id, text, Some(about));
        Some(id)
    }

    /// A new conversation about the open project, with the agent that is chosen.
    fn begin_here(&mut self, title: String) -> Option<u64> {
        let chosen = self.agents.connected.get(self.agents.chosen).copied()?;
        let folder = self.folder_here()?;
        Some(self.agents.begin(Who::Inside(chosen), folder, title))
    }

    fn send(&mut self, ctx: &Context, id: u64, text: &str, about: Option<String>) {
        // The conversation shows what the agent really gets.
        let clean = self.flow.clean(text);
        let plan = self.agents.plan_first;
        let Some(task) = self.agents.task(id) else { return };
        task.plan = plan && task.who == Who::Inside(Agent::Own);
        task.entries.push(Entry::You(clean.text.clone()));
        if !clean.left_out.is_empty() {
            let what: Vec<&str> = clean.left_out.keys().map(|w| w.name()).collect();
            task.entries.push(Entry::Step(format!("Left out before sending: {}", together(&what))));
        }
        task.working = true;
        self.gather(ctx, id, clean.text, about);
    }

    /// Send a question on its way, together with what Memory Alpha adds and where that is from.
    pub fn pass_on(&mut self, id: u64, text: String, context: Option<(Vec<String>, String)>) {
        let Some(task) = self.agents.task(id) else { return };
        let Who::Inside(agent) = task.who else { return };
        let folder = task.folder.clone();
        let project = folder.name().to_owned();
        let earlier = earlier(&task.entries, &text);
        // Another project may be in front by now.
        let looking = match self.room_at(&folder.key()) {
            Some(room) => self.within(room, |app| app.looking_at(&folder)),
            None => self.looking_at(&folder),
        };
        let Some(task) = self.agents.task(id) else { return };
        // Only what is new, and the user sees it too.
        let looking = looking.filter(|l| task.looking.as_ref() != Some(l));
        if let Some(place) = &looking {
            task.looking = Some(place.clone());
            task.entries.push(Entry::Step(format!("Knows that you have {place}")));
        }
        let clear = |what, text: &str| self.flow.text(&agent.place(), &project, what, text);
        let earlier = earlier.map(|text| clear(vec!["What was said so far".into()], &text)).transpose();
        let looking = looking.map(|place| clear(vec!["What is on the page".into()], &format!("The user has {place}."))).transpose();
        let names = context.as_ref().map(|c: &(Vec<String>, String)| c.0.clone()).unwrap_or_default();
        self.witness_question(id, &text, names);
        let context = context.map(|(names, text)| clear(names, &text)).transpose();
        match clear(vec!["Your message".into()], &text).and_then(|text| Ok((text, context?, earlier?, looking?))) {
            Ok((text, context, earlier, looking)) => self.agents.outbox.push(Request::Ask { task: id, agent, text, context, earlier, looking }),
            Err(refused) => self.stay_here(id, refused.why),
        }
    }

    /// The page in front, if it belongs to the project: “R/load.R open, with lines 3 to 9 selected”.
    fn looking_at(&self, folder: &Folder) -> Option<String> {
        let doc = self.docs.iter().find(|d| Some(d.id) == self.active).filter(|d| d.machine.same(&folder.machine))?;
        let (_, name) = inside(&folder.machine, &folder.root, doc.path.as_ref()?)?;
        let line = |at: usize| doc.text.chars().take(at).filter(|c| *c == '\n').count() + 1;
        let (from, to) = (doc.cursor.start.min(doc.cursor.end), doc.cursor.start.max(doc.cursor.end));
        Some(match (line(from), line(to)) {
            _ if from == to => format!("{name} open"),
            (one, other) if one == other => format!("{name} open, with a part of line {one} selected"),
            (one, other) => format!("{name} open, with lines {one} to {other} selected"),
        })
    }

    /// Send what is in the outbox, and take in what agents in the window say.
    pub fn follow_agents(&mut self, ctx: &Context) {
        if self.agents.start.is_some() {
            if !self.agents.outbox.is_empty() {
                self.let_go_of_outdated();
            }
            for request in std::mem::take(&mut self.agents.outbox) {
                match request {
                    Request::Stop { task } => {
                        self.agents.held.retain(|r| r.task() != task);
                        self.agents.workers.get_mut(&task).into_iter().for_each(Worker::stop);
                    }
                    Request::Ask { task, agent, .. } if let Err(why) = self.may_work(task, agent) => self.stay_here(task, why),
                    Request::Ask { task, .. } if self.needs_primer(ctx, task) => self.agents.held.push(request),
                    Request::Ask { task, agent, text, context, earlier, looking } => {
                        if let Err(why) = self.hand_over(ctx, task, agent, [earlier, context, looking, Some(text)]) {
                            self.stay_here(task, why);
                        }
                    }
                }
            }
        }
        let news: Vec<_> = self.agents.workers.iter_mut().flat_map(|(id, w)| w.poll().into_iter().map(|m| (*id, m))).collect();
        for (id, message) in news {
            self.hear(ctx, id, message);
        }
        self.agents.workers.retain(|_, w| !w.has_ended());
        if self.agents.workers.values().any(Worker::is_stopping) {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    /// Whether the user still wants this agent to work there.
    fn may_work(&mut self, id: u64, agent: Agent) -> Result<(), String> {
        let Some(root) = self.agents.task(id).map(|t| t.root.clone()) else { return Ok(()) };
        if !self.agents.connected.contains(&agent) {
            return Err(format!("You have switched {} off in this window. Choose Connect Agents… to change that.", agent.name()));
        }
        if !self.may_agents_use(&root) {
            let place = if is_far(&root) { "with “Let Agents Use This Project: On or Off”" } else { "in Memory Alpha" };
            return Err(format!("You do not let agents use {}. You can change that {place}.", name_of(&root)));
        }
        Ok(())
    }

    /// Whoever starts to work somewhere first learns how. That is in files, which may be on a server, so reading them
    /// is not for the window. Says whether the question has to wait for it.
    fn needs_primer(&mut self, ctx: &Context, id: u64) -> bool {
        let known = self.agents.workers.contains_key(&id);
        let Some(task) = self.agents.task(id).filter(|t| !known && t.primer.is_none()) else { return false };
        if !std::mem::replace(&mut task.priming, true) {
            let folder = task.folder.clone();
            self.job(ctx, move || Event::Primed { task: id, primer: crate::guide::primer(&folder) });
        }
        true
    }

    pub fn finish_priming(&mut self, id: u64, primer: Result<(String, String), String>) {
        let (ready, held) = std::mem::take(&mut self.agents.held).into_iter().partition(|r| r.task() == id);
        self.agents.held = held;
        let Some(task) = self.agents.task(id) else { return };
        task.priming = false;
        match primer {
            Ok(primer) => {
                task.primer = Some(primer);
                self.agents.outbox.splice(..0, ready);
            }
            Err(why) if !ready.is_empty() => self.stay_here(id, format!("The project can't be read at the moment: {why}")),
            Err(_) => {}
        }
    }

    fn hand_over(&mut self, ctx: &Context, id: u64, agent: Agent, [earlier, context, looking, text]: [Option<Cleared<String>>; 4]) -> Result<(), String> {
        let Some(task) = self.agents.task(id) else { return Ok(()) };
        let (folder, token, learned) = (task.folder.clone(), task.token.clone(), task.primer.take());
        let known = self.agents.workers.contains_key(&id);
        let mut primer = None;
        if !known {
            let (from, text) = learned.unwrap_or_default();
            let text = self.flow.text(&agent.place(), folder.name(), vec![from.clone()], &text).map_err(|r| r.why)?;
            primer = Some(text);
            if let Some(task) = self.agents.task(id) {
                let first = !task.entries.iter().any(|e| matches!(e, Entry::Step(s) if s.starts_with("Knows ") && s.ends_with(&from)));
                if first {
                    if let Some(host) = folder.machine.host() {
                        // The agent and this window are here, and only the project is there.
                        task.entries.push(Entry::Step(format!("Works in {} on {host} through this window", folder.root)));
                    }
                    task.entries.push(Entry::Step(format!("Knows {from}")));
                }
            }
            let start = self.agents.start.take().ok_or("Agents are switched off.")?;
            let worker = start(self, ctx, agent, &folder, &token);
            self.agents.start = Some(start);
            self.make_room();
            let worker = worker?;
            let source = match (&worker.foundry, &worker.model) {
                (Some(foundry), _) => Some(format!("Uses {} in {}", foundry.for_agent(agent).unwrap_or_default(), crate::foundry::NAME)),
                (_, Some(model)) => Some(format!("Uses {} in {}", model.name, model.place())),
                _ => None,
            };
            if let (Some(step), Some(task)) = (source, self.agents.task(id)) {
                if !task.entries.iter().any(|e| matches!(e, Entry::Step(s) if *s == step)) {
                    task.entries.push(Entry::Step(step));
                }
            }
            self.agents.workers.insert(id, worker);
        }
        let mut parts = Vec::new();
        for part in [primer, earlier.filter(|_| !known), context, looking, text].into_iter().flatten() {
            parts.push(part.deliver(&agent.place()).map_err(|r| r.why)?);
        }
        let plan = self.agents.task(id).is_some_and(|t| t.plan);
        if let Some(worker) = self.agents.workers.get_mut(&id) {
            worker.plan = plan;
            worker.ask(parts.join("\n\n"));
        }
        Ok(())
    }

    /// An agent only hears at its start where its models are. The next question starts those anew that are not up to date.
    fn let_go_of_outdated(&mut self) {
        let now = |agent| self.settings.foundry.as_ref().filter(|f| f.for_agent(agent).is_some());
        let model = |agent| self.settings.model_in_use().filter(|_| agent == Agent::Own);
        self.agents.workers.retain(|_, w| w.is_busy() || w.foundry.as_ref() == now(w.agent()) && w.model.as_ref() == model(w.agent()));
    }

    /// Each program takes memory. Those that rested longest go first, and start again when they are needed.
    fn make_room(&mut self) {
        let mut resting: Vec<_> = self.agents.workers.iter().filter(|(_, w)| !w.is_busy()).map(|(id, w)| (w.idle, *id)).collect();
        resting.sort();
        for (_, id) in resting.iter().rev().skip(RESTING - 1) {
            self.agents.workers.remove(id);
        }
    }

    /// Which agents can work in the window: those that the user has switched on, if they are there.
    pub fn choose_agents(&mut self) {
        let there = |a: &Agent| match a.client() {
            Some(client) => self.outside.links.iter().any(|l| l.client == client && l.program.is_some()),
            None => !self.settings.models.is_empty(),
        };
        let chosen = self.agents.connected.get(self.agents.chosen).copied();
        self.agents.connected = Agent::ALL.into_iter().filter(|a| self.settings.inside.contains(a) && there(a)).collect();
        self.agents.chosen = self.agents.connected.iter().position(|a| Some(*a) == chosen).unwrap_or(0);
    }

    /// Take the user to the box where they write to an agent, or show what is missing for it. The command must
    /// never do nothing, because people then think that Chevron is broken.
    pub fn start_asking(&mut self, ctx: &Context) {
        if self.workspace.is_none() {
            return self.tell(ctx, "Open a folder first");
        }
        self.show_agents(ctx, true);
        if !self.can_ask() && !self.agents.connected.is_empty() {
            // The conversation in front is with an agent in a terminal, and nobody can write to that one here.
            self.agents.current = None;
        }
        // Whoever switches an agent on now can write to it right after.
        self.agents.focus = true;
        // Just after the start, Chevron still looks for the agents that are switched on.
        let looking = self.outside.links.is_empty() && !self.settings.inside.is_empty();
        if !self.can_ask() && !looking {
            self.offer_agents(ctx);
        }
    }

    /// The user wants this agent in the window, or not any more.
    pub fn let_agent_in(&mut self, ctx: &Context, agent: Agent, allowed: bool) {
        self.settings.inside.retain(|a| *a != agent);
        if allowed {
            self.settings.inside.push(agent);
        } else {
            let ids: Vec<u64> = self.agents.tasks.iter().filter(|t| t.who == Who::Inside(agent)).map(|t| t.id).collect();
            for id in ids {
                self.stop(id);
                self.agents.workers.remove(&id);
            }
        }
        self.save_settings(ctx);
        self.choose_agents();
    }

    fn stay_here(&mut self, id: u64, why: String) {
        self.witness_no_question(id, &why);
        if let Some(task) = self.agents.task(id) {
            task.working = false;
            task.entries.push(Entry::Problem(why));
        }
    }

    pub fn stop(&mut self, id: u64) {
        if let Some(task) = self.agents.task(id).filter(|t| t.working || t.asks) {
            (task.working, task.asks) = (false, false);
            task.stops += 1;
            task.entries.push(Entry::Step("Stopped".into()));
            let token = task.token.clone();
            let note = Note::new(Sort::Agents, "Stopped an agent").about(&task.title).of(&task.root).with("agent", task.who.name()).with("conversation", id);
            let elsewhere = matches!(task.who, Who::Elsewhere(_));
            self.record(note);
            if elsewhere {
                return self.call_back(&token);
            }
            self.agents.outbox.push(Request::Stop { task: id });
        }
    }

    /// Take in what an agent has to say about a task.
    pub fn hear(&mut self, ctx: &Context, id: u64, message: Message) {
        self.witness_agent(id, &message);
        let Some(task) = self.agents.task(id) else { return };
        match message {
            Message::Say(more) => match task.entries.last_mut() {
                Some(Entry::Agent(text)) => text.push_str(&more),
                _ => task.entries.push(Entry::Agent(more)),
            },
            Message::Step(text) => task.entries.push(Entry::Step(text)),
            Message::Steps(steps) => {
                // There is one list for each question, and it stays where the news are.
                let question = task.entries.iter().rposition(|e| matches!(e, Entry::You(_))).unwrap_or(0);
                if let Some(old) = task.entries.iter().skip(question).position(|e| matches!(e, Entry::Steps(_))) {
                    task.entries.remove(question + old);
                }
                task.entries.push(Entry::Steps(steps));
            }
            Message::Done => {
                task.working = false;
                // Without its tools an agent only talks, and does not say why.
                if let (false, Who::Inside(agent), Some(mailbox)) = (task.equipped, &task.who, &self.outside.mailbox) {
                    task.equipped = mailbox.has_arrived(&task.token);
                    if !task.equipped {
                        task.entries.push(Entry::Problem(unequipped(*agent)));
                    }
                }
            }
            Message::Failed(e) => {
                task.working = false;
                task.entries.push(Entry::Problem(e));
            }
        }
        ctx.request_repaint();
    }

    /// Accept or reject one change. This is the only way an agent's work reaches a file.
    pub fn decide(&mut self, ctx: &Context, id: u64, index: usize, accept: bool) {
        let Some(task) = self.agents.task(id) else { return };
        let Some(change) = task.changes.get_mut(index) else { return };
        if change.verdict != Verdict::Waiting {
            return;
        }
        let letters = change.letters.clone();
        // A file that is open in another project gets the change there, together with what is not saved yet.
        let (machine, path) = (change.machine.clone(), change.path.clone());
        if let Some(room) = self.room_for(&machine, &path).filter(|r| *r != self.rooms.here()) {
            return self.within(room, |app| app.decide(ctx, id, index, accept));
        }
        let Some(change) = self.agents.task(id).and_then(|t| t.changes.get_mut(index)) else { return };
        if !accept {
            change.verdict = Verdict::Rejected;
            self.remember(ctx, id, index, Decision::Rejected);
            return self.answer(ctx, &letters, &Answer::Rejected);
        }
        let machine = change.machine.clone();
        let (root, path, name, before, after) = (change.root.clone(), change.path.clone(), change.name.clone(), change.before.clone(), change.after.clone());
        if let Some(doc) = self.docs.iter_mut().find(|d| d.machine.same(&machine) && d.path.as_ref() == Some(&path)) {
            if before.as_ref() != Some(&doc.text) {
                return self.outdated(ctx, id, index);
            }
            change.verdict = Verdict::Accepted;
            doc.text = after;
            doc.touch();
            let doc_id = doc.id;
            self.remember(ctx, id, index, Decision::Accepted);
            self.answer(ctx, &letters, &Answer::Accepted);
            return self.save(ctx, doc_id, false);
        }
        change.verdict = Verdict::Saving;
        self.job(ctx, move || {
            let result = apply(&machine, &root, &path, &name, before, after);
            Event::Accepted { task: id, index, result }
        });
    }

    pub fn finish_accept(&mut self, ctx: &Context, id: u64, index: usize, result: Result<(), Fault>) {
        let Some(change) = self.agents.task(id).and_then(|t| t.changes.get_mut(index)) else { return };
        change.verdict = if result.is_ok() { Verdict::Accepted } else { Verdict::Waiting };
        let (name, path, letters, local) = (change.name.clone(), change.path.clone(), change.letters.clone(), change.machine.is_local());
        match result {
            Ok(()) => {
                self.remember(ctx, id, index, Decision::Accepted);
                self.answer(ctx, &letters, &Answer::Accepted);
                if local {
                    self.noticed(ctx, &path);
                } else {
                    self.refresh(ctx);
                }
                self.tell(ctx, format!("Saved {name}"));
                self.check_files(ctx);
            }
            Err(Fault::Changed | Fault::Exists) => self.outdated(ctx, id, index),
            Err(Fault::Other(e)) => self.fail(ctx, format!("Could not save {name}: {e}")),
        }
        // Some may have waited for this file.
        self.open_letters(ctx);
    }

    fn outdated(&mut self, ctx: &Context, id: u64, index: usize) {
        let Some(task) = self.agents.task(id) else { return };
        let who = task.who.clone();
        let Some(change) = task.changes.get_mut(index) else { return };
        let (name, letters) = (change.name.clone(), change.letters.clone());
        change.verdict = Verdict::Rejected;
        self.remember(ctx, id, index, Decision::Unfit("You wanted this, but the file had changed since.".into()));
        self.answer(ctx, &letters, &Answer::Failed("The user wanted this, but the file has changed since. Read it again and propose it again.".into()));
        self.fail(ctx, match who {
            Who::Inside(agent) => format!("{name} has changed since this was proposed. Ask {} to look at it again.", agent.name()),
            Who::Outside(who) => format!("{name} has changed since this was proposed. {who} hears that it has to look at it again."),
            Who::Elsewhere(contact) => format!("{name} has changed since this was proposed. Write to {}, and it gets the file as it is now.", contact.name),
        });
    }
}

fn unequipped(agent: Agent) -> String {
    let why = match agent {
        Agent::Claude => "Your organisation may allow only certain MCP servers.",
        Agent::Copilot => "Your organisation may have switched them off: the policy is called “MCP servers in Copilot”, and an administrator can change it on GitHub.",
        Agent::Own => "Chevron's own folder may be full, or closed to it.",
    };
    format!("{} did not start Chevron's tools, so it could not see your project or propose anything. {why}", agent.name())
}

/// What was said before this question, for an agent that had to be started again.
fn earlier(entries: &[Entry], question: &str) -> Option<String> {
    let until = entries.iter().rposition(|e| matches!(e, Entry::You(text) if text == question)).unwrap_or(entries.len());
    let said = entries[..until].iter().rev().filter_map(|e| match e {
        Entry::You(text) => Some(format!("User: {text}")),
        Entry::Agent(text) => Some(format!("You: {text}")),
        _ => None,
    });
    let mut size = 0;
    let mut parts: Vec<String> = said.take_while(|p| { size += p.len(); size <= EARLIER }).collect();
    parts.reverse();
    (!parts.is_empty()).then(|| format!("This conversation goes on. What was said so far:\n\n{}\n\nNow the user says:", parts.join("\n\n")))
}

/// Start the program that the user has installed.
pub fn start(folder: PathBuf) -> Start {
    Box::new(move |app, ctx, agent, place, token| {
        let Some(client) = agent.client() else { return start_own(app, ctx, place, token, Settings::load) };
        let computer = app.outside.computer.as_ref().ok_or("Chevron doesn't know where it is itself.")?;
        let name = agent.name();
        let program = computer.program(client).ok_or_else(|| format!("{name} was not found on this computer."))?;
        std::fs::create_dir_all(&folder).map_err(|e| format!("{name} has no place to start in: {e}"))?;
        let door = (!place.is_local()).then(|| door(app, place, token)).transpose()?;
        let (others, root) = (computer.servers(client), place.key());
        let order = Order { agent, program: &program, desk: &folder, chevron: &computer.chevron, root: &root, token, others: &others };
        let again = ctx.clone();
        let (mut command, foundry) = (order.command(), app.foundry_for(agent).cloned());
        if let Some(foundry) = &foundry {
            foundry.prepare(&mut command, agent, foundry.key()?.as_deref(), &foundry.places());
        }
        let mut worker = Worker::start(command, agent, order.tongue(), move || again.request_repaint());
        (worker.door, worker.foundry) = (door, foundry);
        Ok(worker)
    })
}

/// Let Chevron's own agent work with the model that the user has chosen. It needs no other program.
pub fn start_own(app: &App, ctx: &Context, place: &Folder, token: &str, settings: fn() -> Settings) -> Result<Worker, String> {
    let model = app.settings.model_in_use().ok_or("Chevron Agent has no model yet. Choose “Connect a Model…”.")?.clone();
    let (line, server, manners) = (model.line()?, answers(app, place, token, settings)?, crate::worker::manners(&place.key()));
    let (again, uses) = (ctx.clone(), model.clone());
    let live = move |questions: &_, stop: Arc<AtomicBool>, tell: &dyn Fn(Message)| crate::own::live(uses, line, server().until(stop.clone()), &manners, questions, stop, tell);
    let mut worker = Worker::inside(live, move || again.request_repaint());
    worker.model = Some(model);
    Ok(worker)
}

/// Makes what answers the agent of a task from inside of this window. It writes into the same audit log.
pub fn answers(app: &App, place: &Folder, token: &str, settings: fn() -> Settings) -> Result<impl Fn() -> Server + Send + Sync + 'static, String> {
    let (place, by) = (place.clone(), token.to_owned());
    let mailbox = app.outside.mailbox.clone().ok_or("Chevron's own folder was not found.")?;
    let (flow, history, log) = (app.flow.clone(), app.past.history.clone(), app.audit.log.clone());
    Ok(move || Server::new(Ok((place.clone(), mailbox.clone())), flow.clone(), settings).with_log(log.clone()).with_history(history.clone()).for_task(Some(by.clone())))
}

/// Let the agent of a task reach a project on a server, through the connection that this window has.
fn door(app: &App, place: &Folder, token: &str) -> Result<Door, String> {
    let server = answers(app, place, token, Settings::load)?;
    let folder = crate::settings::doors().ok_or("Chevron's own folder was not found.")?;
    Door::open(&folder, token, server).map_err(|e| format!("The agent has no way to reach this window: {e}"))
}

pub fn load(machine: &Machine, path: &str) -> Result<(Document, String), String> {
    let (bytes, stamp) = machine.read(path)?;
    Ok((Document::load(0, machine.clone(), path.to_owned(), bytes, stamp.clone())?, stamp))
}

/// Write an accepted change, but only if the file is still what the agent saw.
fn apply(machine: &Machine, root: &str, path: &str, name: &str, before: Option<String>, after: String) -> Result<(), Fault> {
    let Some(before) = before else {
        // Make the folders it needs. Those that exist already are fine; real trouble shows up below.
        for (end, _) in name.match_indices('/') {
            let _ = machine.create_folder(&machine.join(root, &name[..end]));
        }
        return machine.write(path, after.as_bytes(), &Expect::New).map(drop);
    };
    let (mut doc, stamp) = load(machine, path).map_err(Fault::Other)?;
    if doc.text != before {
        return Err(Fault::Changed);
    }
    doc.text = after;
    machine.write(path, &doc.encode(), &Expect::Version(stamp)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparing_shows_changes_with_their_surroundings() {
        let before: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        let after = before.replace("line 10\n", "line ten\nand a half\n");
        let lines = compare(&before, &after);
        let brief: Vec<_> = lines.iter().map(|l| (l.kind, l.number, l.text.as_str())).collect();
        assert_eq!(
            brief,
            [
                (Kind::Gap, 0, ""),
                (Kind::Same, 7, "line 7"),
                (Kind::Same, 8, "line 8"),
                (Kind::Same, 9, "line 9"),
                (Kind::Removed, 10, "line 10"),
                (Kind::Added, 10, "line ten"),
                (Kind::Added, 11, "and a half"),
                (Kind::Same, 12, "line 11"),
                (Kind::Same, 13, "line 12"),
                (Kind::Same, 14, "line 13"),
            ]
        );
        assert!(compare("same\n", "same\n").is_empty());
        assert_eq!(compare("", "a\nb").len(), 2);
    }

    #[test]
    fn hidden_characters_are_found_but_not_those_of_words_and_emoji() {
        let found = |text: &str| hidden(text).into_iter().map(|(at, c)| (at, u32::from(c))).collect::<Vec<_>>();
        assert_eq!(found("admin\u{200b} <- TRUE"), [(5, 0x200b)]);
        assert_eq!(found("x\u{202e}\u{2066}# ok"), [(1, 0x202e), (4, 0x2066)]);
        assert_eq!(found("a\u{1b}[8mb\u{7}"), [(1, 0x1b), (6, 7)]);
        // Letters that only a machine reads, and signs that hold a message behind an emoji.
        assert_eq!(found("ok\u{e0072}\u{e006d}").len(), 2);
        assert_eq!(found("😀\u{fe0f}\u{fe0e}\u{fe0f}").len(), 2);
        assert_eq!(found("é\u{200d}\u{200d}é").len(), 2);
        assert_eq!(found("if\u{200d}x").len(), 1);
        for fine in ["", "x <- 1\t# plain", "Zürich, 東京, “quoted” – ½", "می\u{200c}خواهم", "क्\u{200d}ष", "👩\u{200d}⚕\u{fe0f}", "❤\u{fe0f}\u{200d}🔥", "1\u{fe0f}\u{20e3}"] {
            assert_eq!(found(fine), [], "{fine:?}");
        }
    }

    #[test]
    fn only_new_lines_are_searched_for_hidden_characters() {
        let change = |before: &str, after: &str| Change::new(Machine::Local, "C:/p".into(), "C:/p/a.R".into(), "a.R".into(), Some(before.into()), after.into()).hidden();
        assert_eq!(change("old\u{200b}\nx\n", "old\u{200b}\ny\n"), []);
        assert_eq!(change("x\u{200b}\n", "x\n"), []);
        let one = |text: &str, line| Trouble { file: "a.R".into(), line, text: text.into() };
        assert_eq!(change("a\n", "a\nb\u{202e}\n"), [one("A hidden character: U+202E", 2)]);
        assert_eq!(change("", "\u{200b}\u{200b}\u{2060}\nb\n\u{1}\u{2}\u{3}\u{4}\u{5}"), [one("3 hidden characters: U+200B, U+2060", 1), one("5 hidden characters: U+0001, U+0002, U+0003 and 2 more", 3)]);
    }

    #[test]
    fn only_files_inside_the_folder_can_be_changed() {
        let machine = Machine::Local;
        let root = std::env::temp_dir().join("project").to_string_lossy().into_owned();
        let name = |path: &str| inside(&machine, &root, path).map(|(_, name)| name);
        assert_eq!(name("src/a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(name(&machine.join(&root, "b.rs")).as_deref(), Some("b.rs"));
        let sibling = format!("{root}-other/a.rs");
        for path in ["../a.rs", "src/../../a.rs", "", ".", "/etc/passwd", "/a.rs", sibling.as_str()] {
            assert_eq!(name(path), None, "{path}");
        }
        if cfg!(windows) {
            for path in [r"..\a.rs", r"C:\Windows\a.rs", r"\a.rs", "D:a.rs", r"src\..\..\a.rs"] {
                assert_eq!(name(path), None, "{path}");
            }
        }
    }
}
