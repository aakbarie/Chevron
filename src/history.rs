//! What agents proposed, what the checks said about it, and what the user decided. This stays.
//!
//! A change that was accepted can be found in Git, but not who thought of it and why, and one that was
//! rejected would be gone. The history is on this computer only, in one file for every month.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use chrono::{DateTime, Local, SecondsFormat};
use dataflow::Flow;
use eframe::egui::Context;
use serde::{Deserialize, Serialize};

use crate::agent::{Change, Kind as Mark, Line, Task};
use crate::app::{App, Event};
use crate::board::{self, Idea};
use crate::explorer::name_of;
use crate::mail::{Letter, What};
use crate::memory::same_path;

/// Changed lines in one entry. More than that are only counted.
const MAX_LINES: usize = 400;
/// Entries that the page looks at.
const MAX_SHOWN: usize = 2_000;
/// Entries that an agent gets with a task.
const FOR_AGENTS: usize = 8;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    Change,
    NewFile,
    Note,
    Plan,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Accepted,
    Rejected,
    /// Nobody could accept it, and why.
    Unfit(String),
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Entry {
    /// The local time, such as `2026-12-24T11:40:05-08:00`.
    pub when: String,
    /// The folder of the project.
    pub root: String,
    pub agent: String,
    /// The key and the title of the task on the board, if it was for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<(String, String)>,
    /// The approved requirements that this task is for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meets: Vec<String>,
    pub sort: Sort,
    /// The file, or what else it was.
    pub name: String,
    /// The agent's reasons.
    pub why: Vec<String>,
    pub added: usize,
    pub removed: usize,
    /// The sign, the number of the line, and the line. Without passwords and keys.
    pub lines: Vec<(char, usize, String)>,
    /// What the checks said, in one sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
    pub decision: Decision,
    /// The user who decided.
    pub by: String,
}

const SIGNS: [(char, Mark); 4] = [('=', Mark::Same), ('+', Mark::Added), ('-', Mark::Removed), ('~', Mark::Gap)];

impl Entry {
    pub fn time(&self) -> Option<DateTime<Local>> {
        DateTime::parse_from_rfc3339(&self.when).ok().map(|t| t.with_timezone(&Local))
    }

    pub fn is_about(&self, words: &[String]) -> bool {
        let task = self.task.as_ref().map_or(String::new(), |(key, title)| format!("{key} {title}"));
        let all = [&self.agent, &task, &self.meets.join(" "), &self.name, name_of(&self.root), &self.by, self.decided(), &self.why.join(" ")].join(" ").to_lowercase();
        words.iter().all(|w| all.contains(w.as_str()))
    }

    pub fn decided(&self) -> &'static str {
        match self.decision {
            Decision::Accepted => "Accepted",
            Decision::Rejected => "Rejected",
            Decision::Unfit(_) => "Did not fit",
        }
    }

    /// The change, in the way that the review shows it.
    pub fn shown(&self) -> Vec<Line> {
        let line = |(sign, number, text): &(char, usize, String)| Some(Line { kind: SIGNS.iter().find(|s| s.0 == *sign)?.1, number: *number, text: text.clone() });
        self.lines.iter().filter_map(line).collect()
    }
}

/// The lines without anything secret. None at all, if that would change how many there are.
fn clean(flow: &Flow, lines: &[Line]) -> Vec<(char, usize, String)> {
    let lines = &lines[..lines.len().min(MAX_LINES)];
    let whole = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let clean = flow.clean(&whole).text;
    let texts: Vec<&str> = clean.split('\n').collect();
    if texts.len() != lines.len() {
        return Vec::new();
    }
    let sign = |kind| SIGNS.iter().find(|s| s.1 == kind).map_or('=', |s| s.0);
    lines.iter().zip(texts).map(|(l, text)| (sign(l.kind), l.number, text.to_owned())).collect()
}

/// One file for every month, with one line for every decision. Nothing is ever deleted from it.
#[derive(Clone, Debug, PartialEq)]
pub struct History {
    pub folder: PathBuf,
}

impl History {
    pub fn write(&self, entry: &Entry) -> Result<(), String> {
        let mut line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
        line.push('\n');
        let month = entry.when.get(..7).ok_or("It has no date.")?;
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(&self.folder)?;
            // In one piece, as several windows may be writing at once.
            fs::OpenOptions::new().create(true).append(true).open(self.folder.join(format!("{month}.jsonl")))?.write_all(line.as_bytes())
        };
        write().map_err(|e| e.to_string())
    }

    /// The last entries, newest first.
    pub fn recent(&self, most: usize, fits: impl Fn(&Entry) -> bool) -> Vec<Entry> {
        let mut months: Vec<PathBuf> = fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect();
        months.sort();
        let mut out = Vec::new();
        for month in months.into_iter().rev() {
            let text = fs::read(month).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            out.extend(text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).filter(&fits).take(most - out.len()));
            if out.len() >= most {
                break;
            }
        }
        out
    }

    /// What was decided about earlier proposals for a task, so that nobody proposes the same thing again.
    pub fn for_agents(&self, root: &str, key: &str) -> Option<String> {
        let mut all = self.recent(FOR_AGENTS, |e| e.task.as_ref().is_some_and(|t| t.0 == key) && same_path(&e.root, root));
        all.reverse();
        let line = |e: &Entry| {
            let day = e.when.get(..10).unwrap_or_default();
            let why: String = e.why.join(" ").chars().take(240).collect();
            let decided = match &e.decision {
                Decision::Unfit(why) => format!("did not fit. {why}"),
                _ => format!("{}.", e.decided().to_lowercase()),
            };
            format!("- {day} {}, {}: {decided}{}", e.agent, e.name, if why.is_empty() { String::new() } else { format!(" Its reason was: {why}") })
        };
        (!all.is_empty()).then(|| format!("\nWhat was proposed for {key} before, and what the user decided:\n{}\n", all.iter().map(line).collect::<Vec<_>>().join("\n")))
    }
}

/// The page that shows it.
#[derive(Default)]
pub struct Past {
    /// `None` writes nothing down, which tests rely on.
    pub history: Option<History>,
    pub shown: bool,
    /// Newest first.
    pub entries: Vec<Entry>,
    pub loaded: bool,
    pub query: String,
    /// All projects, and not only the open one.
    pub everywhere: bool,
    /// The one whose change is on show.
    pub open: Option<usize>,
    pub focus: bool,
}

impl App {
    /// The part of an entry that is the same for all kinds.
    fn entry(&self, root: &str, agent: &str, card: Option<&str>, decision: Decision) -> Entry {
        let item = card.and_then(|key| self.item_of(root, key));
        Entry {
            when: Local::now().to_rfc3339_opts(SecondsFormat::Secs, false),
            root: root.to_owned(),
            agent: agent.to_owned(),
            task: card.map(|key| (key.to_owned(), item.as_ref().map(|i| i.title.clone()).unwrap_or_default())),
            meets: item.map(|i| i.meets).unwrap_or_default(),
            sort: Sort::Change,
            name: String::new(),
            why: Vec::new(),
            added: 0,
            removed: 0,
            lines: Vec::new(),
            checks: None,
            decision,
            by: self.my_name(),
        }
    }

    /// Something on the board of any project. The board on a server has been read before, because nobody can wait for
    /// it here.
    pub fn item_of(&self, root: &str, key: &str) -> Option<board::Item> {
        if !crate::folder::is_far(root) {
            return board::read(root, key);
        }
        self.all_boards().find(|p| same_path(&p.root, root))?.board.get(key).cloned()
    }

    /// Write down what became of a change.
    pub fn remember(&mut self, ctx: &Context, task: u64, index: usize, decision: Decision) {
        let Some(task) = self.agents.tasks.iter().find(|t| t.id == task) else { return };
        let Some(change) = task.changes.get(index) else { return };
        let entry = self.entry_of(task, change, decision);
        self.write_down(ctx, entry);
    }

    fn entry_of(&self, task: &Task, change: &Change, decision: Decision) -> Entry {
        // A note goes to Memory Alpha, wherever the agent works.
        let note = change.goes_elsewhere(&task.root);
        Entry {
            sort: if note { Sort::Note } else if change.before.is_none() { Sort::NewFile } else { Sort::Change },
            name: change.name.clone(),
            why: change.why.iter().map(|w| self.flow.clean(w).text).collect(),
            added: change.added,
            removed: change.removed,
            lines: clean(&self.flow, &change.lines),
            checks: task.checked_for(change, decision == Decision::Accepted).filter(|_| !note),
            ..self.entry(&task.root, task.who.name(), task.card.as_deref(), decision)
        }
    }

    /// Write down a proposal that could not even be shown.
    pub fn remember_letter(&mut self, ctx: &Context, letter: &Letter, why: String) {
        let sort = if matches!(letter.what, What::Note { .. }) { Sort::Note } else { Sort::Change };
        let reason = Some(self.flow.clean(&letter.why).text).filter(|w| !w.is_empty());
        let entry = Entry { sort, name: letter.what.name().to_owned(), why: reason.into_iter().collect(), ..self.entry(&letter.root, &letter.agent, letter.task.as_deref(), Decision::Unfit(why)) };
        self.write_down(ctx, entry);
    }

    /// Write down a plan. What the user left out has a minus in front.
    pub fn remember_plan(&mut self, ctx: &Context, letter: &Letter, ideas: &[Idea], chosen: &[bool], decision: Decision) {
        let taken = |i: usize| decision == Decision::Accepted && chosen.get(i) == Some(&true);
        let lines: Vec<Line> = ideas.iter().enumerate().map(|(i, idea)| Line { kind: if taken(i) { Mark::Added } else { Mark::Removed }, number: i + 1, text: format!("{}: {}", idea.kind.name(), idea.title) }).collect();
        let count = |kind| lines.iter().filter(|l| l.kind == kind).count();
        let entry = Entry {
            sort: Sort::Plan,
            name: format!("Plan with {} item{}", ideas.len(), if ideas.len() == 1 { "" } else { "s" }),
            why: Some(self.flow.clean(&letter.why).text).filter(|w| !w.is_empty()).into_iter().collect(),
            added: count(Mark::Added),
            removed: count(Mark::Removed),
            lines: clean(&self.flow, &lines),
            ..self.entry(&letter.root, &letter.agent, letter.task.as_deref(), decision)
        };
        self.write_down(ctx, entry);
    }

    fn write_down(&mut self, ctx: &Context, entry: Entry) {
        self.witness_decision(&entry);
        let Some(history) = self.past.history.clone() else { return };
        if self.past.loaded {
            // What is on show stays in its place.
            self.past.open = self.past.open.map(|i| i + 1);
            self.past.entries.insert(0, entry.clone());
        }
        self.quietly(ctx, move || Event::WrittenDown(history.write(&entry)));
    }

    /// Read the history, unless that has happened already. Other windows may have added to it.
    pub fn look_back(&mut self, ctx: &Context) {
        if let Some(history) = self.past.history.clone() {
            self.quietly(ctx, move || Event::Past(history.recent(MAX_SHOWN, |_| true)));
        }
    }

    pub fn finish_looking_back(&mut self, entries: Vec<Entry>) {
        let open = self.past.open.and_then(|i| self.past.entries.get(i)).cloned();
        self.past.open = open.and_then(|o| entries.iter().position(|e| *e == o));
        self.past.entries = entries;
        self.past.loaded = true;
    }

    pub fn show_history(&mut self, ctx: &Context, about: Option<&str>) {
        self.front();
        let past = &mut self.past;
        (past.shown, past.focus, past.open) = (true, true, None);
        past.query = about.unwrap_or_default().to_owned();
        past.everywhere = false;
        self.look_back(ctx);
    }

    /// The folder whose history is on show. `None` stands for all of them.
    pub fn past_of(&self) -> Option<String> {
        self.folder_here().filter(|_| !self.past.everywhere).map(|f| f.key())
    }

    /// How many proposals for a task have been decided.
    pub fn decided_for(&self, root: &str, key: &str) -> usize {
        self.past.entries.iter().filter(|e| e.task.as_ref().is_some_and(|t| t.0 == key) && same_path(&e.root, root)).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::compare;
    use crate::machine::tests::TempDir;

    pub fn entry(when: &str, name: &str, decision: Decision) -> Entry {
        Entry { when: when.into(), root: "C:/Apps/Flu Watch".into(), agent: "Codex".into(), task: Some(("FW-3".into(), "Plot them".into())), meets: Vec::new(), sort: Sort::Change, name: name.into(), why: vec!["Weeks were missing.".into()], added: 1, removed: 0, lines: vec![('+', 4, "x".into())], checks: None, decision, by: "Ana".into() }
    }

    #[test]
    fn decisions_stay_and_the_newest_comes_first() {
        let dir = TempDir::new();
        let history = History { folder: dir.0.join("History") };
        assert!(history.recent(10, |_| true).is_empty());
        let all = [entry("2026-11-30T09:00:00-08:00", "a.R", Decision::Accepted), entry("2026-12-01T09:00:00-08:00", "b.R", Decision::Rejected), entry("2026-12-02T09:00:00-08:00", "c.R", Decision::Unfit("The file has changed.".into()))];
        for entry in &all {
            history.write(entry).unwrap();
        }
        let files = || fs::read_dir(&history.folder).unwrap().count();
        assert_eq!(files(), 2, "one for each month");
        // Half a line, from a computer that was switched off.
        fs::OpenOptions::new().append(true).open(history.folder.join("2026-11.jsonl")).unwrap().write_all(b"{\"when\": \"2026").unwrap();
        let names = |most, fits: &dyn Fn(&Entry) -> bool| history.recent(most, fits).into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names(10, &|_| true), ["c.R", "b.R", "a.R"]);
        assert_eq!(names(2, &|_| true), ["c.R", "b.R"]);
        assert_eq!(names(1, &|e| e.decision == Decision::Accepted), ["a.R"]);
        assert!(history.write(&entry("", "d.R", Decision::Accepted)).is_err());

        let told = history.for_agents("C:/Apps/Flu Watch/", "FW-3").unwrap();
        assert_eq!(told, "\nWhat was proposed for FW-3 before, and what the user decided:\n- 2026-11-30 Codex, a.R: accepted. Its reason was: Weeks were missing.\n- 2026-12-01 Codex, b.R: rejected. Its reason was: Weeks were missing.\n- 2026-12-02 Codex, c.R: did not fit. The file has changed. Its reason was: Weeks were missing.\n");
        assert_eq!((history.for_agents("C:/Apps/Flu Watch", "FW-30"), history.for_agents("C:/Apps/Other", "FW-3")), (None, None));
    }

    #[test]
    fn everything_about_a_decision_can_be_searched() {
        let one = entry("2026-12-01T09:00:00-08:00", "R/plot.R", Decision::Rejected);
        let finds = |words: &str| one.is_about(&words.to_lowercase().split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        assert!(["", "codex", "fw-3", "Plot them", "rejected ana", "flu watch missing", "plot.r"].iter().all(|w| finds(w)));
        assert!(!finds("accepted") && !finds("codex claude"));
    }

    #[test]
    fn a_change_is_kept_without_what_is_secret() {
        let flow = Flow::default();
        let lines = compare("a <- 1\npassword = 'hunter2'\nb <- 2\n", "a <- 1\npassword = 'hunter2'\nb <- 3\n");
        let kept = clean(&flow, &lines);
        assert_eq!(kept.len(), lines.len());
        assert!(!kept.iter().any(|l| l.2.contains("hunter2")) && kept.contains(&('+', 3, "b <- 3".into())), "{kept:?}");
        let many: String = (0..1_000).map(|i| format!("line {i}\n")).collect();
        assert_eq!(clean(&flow, &compare("", &many)).len(), MAX_LINES);
        let shown = Entry { lines: kept, ..entry("2026-12-01T09:00:00-08:00", "a.R", Decision::Accepted) }.shown();
        assert_eq!(shown.iter().map(|l| (l.kind, l.number)).collect::<Vec<_>>(), lines.iter().map(|l| (l.kind, l.number)).collect::<Vec<_>>());
    }
}
