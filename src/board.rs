//! The plan of a project: milestones, epics and tasks, each in a small Markdown file in its `board` folder.
//!
//! The files are for people, for git and for agents alike. Several people and agents may change the board at
//! the same time. So a change is always made to the latest version of one file, and never to a stale copy.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::folder::Folder;
use crate::machine::{Expect, Fault, Stamp};
use crate::source::{self, Source};
use crate::spec;

pub const FOLDER: &str = "board";
/// The end of the name of the page about an epic, as in `FW-3-spec.md`. See `spec.rs`.
pub const SPEC: &str = "-spec";
const POINTS: &str = "Done when";
const LOG: &str = "Log";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Milestone,
    Epic,
    #[default]
    Task,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    #[serde(rename = "to do")]
    ToDo,
    Doing,
    /// Whoever worked on it is finished, and someone should look.
    Review,
    Done,
}

/// Such as `REQ-001 and REQ-002 of RQ-20261225-101500-3fa9`, for people.
pub fn met(meets: &[String]) -> String {
    let mut requests: Vec<(&str, Vec<&str>)> = Vec::new();
    for one in meets {
        let (request, part) = one.split_once('/').map_or((one.as_str(), None), |(r, p)| (r, Some(p)));
        match requests.iter_mut().find(|r| r.0 == request) {
            Some(known) => known.1.extend(part),
            None => requests.push((request, part.into_iter().collect())),
        }
    }
    requests.iter().map(|(request, parts)| if parts.is_empty() { (*request).to_owned() } else { format!("{} of {request}", parts.join(", ")) }).collect::<Vec<_>>().join(", ")
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Milestone, Self::Epic, Self::Task];

    pub fn name(self) -> &'static str {
        match self {
            Self::Milestone => "Milestone",
            Self::Epic => "Epic",
            Self::Task => "Task",
        }
    }
}

impl State {
    pub const ALL: [Self; 4] = [Self::ToDo, Self::Doing, Self::Review, Self::Done];

    pub fn name(self) -> &'static str {
        match self {
            Self::ToDo => "To Do",
            Self::Doing => "Doing",
            Self::Review => "Review",
            Self::Done => "Done",
        }
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Item {
    /// Such as `FW-3`. It is also the name of the file.
    pub key: String,
    pub kind: Kind,
    pub title: String,
    /// Only for tasks. The others are as far as their tasks are.
    pub state: State,
    pub part_of: Option<String>,
    /// What has to be done before.
    pub after: Vec<String>,
    /// A person or an agent. Nobody means anybody.
    pub who: Option<String>,
    pub due: Option<NaiveDate>,
    /// The place in its column.
    pub order: f64,
    pub text: String,
    /// What has to be true at the end, and whether it is.
    pub points: Vec<(bool, String)>,
    pub log: Vec<String>,
    /// The approved requirements that it is for, such as `RQ-20261225-101500-3fa9/REQ-003`. An epic has only the
    /// first half, which is the request. See `handover.rs`.
    pub meets: Vec<String>,
    /// Its address in the service that the plan comes from.
    pub from: Option<String>,
    /// What it looked like there at the last look, for telling changes there from changes here.
    pub seen: String,
    /// Lines at the top that someone else put there.
    pub extra: Vec<String>,
}

fn same<T: Copy>(all: &[T], name: impl Fn(T) -> &'static str, text: &str) -> Option<T> {
    all.iter().copied().find(|v| name(*v).eq_ignore_ascii_case(text))
}

impl Item {
    /// Read a file. `None` if it is not one of ours, or only half written.
    pub fn parse(key: &str, text: &str) -> Option<Self> {
        let text = text.replace("\r\n", "\n");
        let (head, rest) = text.trim_start_matches('\u{feff}').strip_prefix("---\n")?.split_once("\n---")?;
        let mut item = Self { key: key.to_owned(), title: key.to_owned(), ..Default::default() };
        let list = |value: &str| value.split([',', ' ']).filter(|k| is_key(k)).map(str::to_owned).collect::<Vec<_>>();
        for line in head.lines() {
            let (name, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.trim();
            match name.trim() {
                "kind" => item.kind = same(&Kind::ALL, Kind::name, value)?,
                "state" => item.state = same(&State::ALL, State::name, value).unwrap_or_default(),
                "part of" => item.part_of = list(value).pop(),
                "after" => item.after = list(value),
                "who" => item.who = Some(value.to_owned()).filter(|v| !v.is_empty()),
                "due" => item.due = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok(),
                "meets" if value.split(", ").all(is_requirement) => item.meets = value.split(", ").map(str::to_owned).collect(),
                "order" => item.order = value.parse().ok().filter(|n: &f64| n.is_finite()).unwrap_or_default(),
                "from" => item.from = Some(value.to_owned()).filter(|v| !v.is_empty()),
                "seen" => item.seen = value.to_owned(),
                "" => {}
                _ => item.extra.push(line.to_owned()),
            }
        }
        #[derive(PartialEq)]
        enum Part {
            Text,
            Points,
            Log,
        }
        let mut part = Part::Text;
        let mut titled = false;
        for line in rest.lines().skip(1) {
            if let Some(title) = line.strip_prefix("# ").filter(|_| !titled && item.text.trim().is_empty()) {
                (item.title, titled) = (title.trim().to_owned(), true);
                continue;
            }
            if let Some(name) = line.strip_prefix("## ") {
                part = match name.trim() {
                    POINTS => Part::Points,
                    LOG => Part::Log,
                    _ => Part::Text,
                };
                if part != Part::Text {
                    continue;
                }
            }
            let entry = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "));
            match (&part, entry) {
                (Part::Text, _) => item.text += &format!("{line}\n"),
                (Part::Points, Some(entry)) => {
                    let done = entry.starts_with("[x]") || entry.starts_with("[X]");
                    let text = entry.strip_prefix("[ ]").or(entry.get(3..).filter(|_| done)).unwrap_or(entry);
                    item.points.push((done, text.trim().to_owned()));
                }
                (Part::Log, Some(entry)) => item.log.push(entry.trim().to_owned()),
                _ if line.trim().is_empty() => {}
                // More of the entry above.
                (Part::Points, None) if !item.points.is_empty() => item.points.last_mut()?.1 += &format!(" {}", line.trim()),
                (Part::Log, None) if !item.log.is_empty() => item.log.last_mut()?.push_str(&format!("\n{}", line.trim())),
                _ => item.text += &format!("{line}\n"),
            }
        }
        item.text = item.text.trim().to_owned();
        Some(item)
    }

    pub fn print(&self) -> String {
        let mut out = format!("---\nkind: {}\n", self.kind.name().to_lowercase());
        let mut line = |name: &str, value: &str| {
            if !value.is_empty() {
                out += &format!("{name}: {}\n", one_line(value));
            }
        };
        if self.kind == Kind::Task {
            line("state", &self.state.name().to_lowercase());
        }
        line("part of", self.part_of.as_deref().unwrap_or_default());
        line("after", &self.after.join(", "));
        line("who", self.who.as_deref().unwrap_or_default());
        line("due", &self.due.map(|d| d.to_string()).unwrap_or_default());
        line("order", &self.order.to_string());
        line("meets", &self.meets.join(", "));
        line("from", self.from.as_deref().unwrap_or_default());
        line("seen", &self.seen);
        for extra in &self.extra {
            out += &format!("{extra}\n");
        }
        out += &format!("---\n\n# {}\n", one_line(&self.title));
        if !self.text.trim().is_empty() {
            out += &format!("\n{}\n", self.text.trim());
        }
        if !self.points.is_empty() {
            out += &format!("\n## {POINTS}\n\n");
            for (done, text) in &self.points {
                out += &format!("- [{}] {}\n", if *done { 'x' } else { ' ' }, one_line(text));
            }
        }
        if !self.log.is_empty() {
            out += &format!("\n## {LOG}\n\n");
            for entry in &self.log {
                out += &format!("- {}\n", entry.trim().replace('\n', "\n  "));
            }
        }
        out
    }

    /// Write down who did what. Nothing else in the log ever changes.
    pub fn note(&mut self, who: &str, text: &str) {
        let text: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        self.log.push(format!("{} {who}: {}", Local::now().format("%Y-%m-%d %H:%M"), text.join("\n")));
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Some letters, a dash and a number. Anything else must not become the name of a file.
pub fn is_key(key: &str) -> bool {
    let Some((letters, number)) = key.split_once('-') else { return false };
    let plain = !letters.is_empty() && letters.len() <= 6 && letters.starts_with(|c: char| c.is_ascii_uppercase());
    plain && letters.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) && (1..=6).contains(&number.len()) && number.chars().all(|c| c.is_ascii_digit())
}

/// The name of a request, or of a requirement in it. Agents read these, so they can only be names.
pub fn is_requirement(name: &str) -> bool {
    name.starts_with("RQ-") && name.len() <= 60 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '/'))
}

/// Whether a file with this name inside a project belongs to its board.
pub fn is_part(name: &str) -> bool {
    name.strip_prefix("board/").is_some_and(|n| n == source::PAGE || n.strip_suffix(".md").is_some_and(|n| is_key(n.strip_suffix(SPEC).unwrap_or(n))))
}

/// The letters in front of the numbers: `FW` for Flu Watch, `WEA` for Weather.
pub fn letters_for(project: &str) -> String {
    let words: Vec<String> = project.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_uppercase).collect();
    let all: String = if words.len() > 1 { words.iter().filter_map(|w| w.chars().next()).collect() } else { words.concat() };
    let letters: String = all.trim_start_matches(|c: char| c.is_ascii_digit()).chars().take(if words.len() > 1 { 4 } else { 3 }).collect();
    if letters.is_empty() { "P".into() } else { letters }
}

#[derive(Clone, Default, Debug)]
pub struct Board {
    /// In the order of their numbers.
    pub items: Vec<Item>,
    /// The plans in other tools that it is kept in step with.
    pub sources: Vec<Source>,
    /// The pages about epics, under the keys of these.
    pub specs: HashMap<String, (Stamp, String)>,
    /// The version of each file when it was read.
    marks: HashMap<String, Stamp>,
    /// Where each item was after reading. Plans from elsewhere can have a thousand of them.
    places: HashMap<String, usize>,
}

/// What tells whether anything on the board has changed. The page about an epic is there as `FW-3-spec`. A project
/// without a board has none, but one on a server that can't be reached is an error.
pub fn versions(at: impl Into<Folder>) -> Result<Vec<(String, Stamp)>, String> {
    let is_ours = |name: String| name.strip_suffix(".md").filter(|k| is_key(k.strip_suffix(SPEC).unwrap_or(k))).map(str::to_owned);
    let mut out: Vec<_> = at.into().marks(FOLDER, ".md")?.into_iter().filter_map(|(name, stamp)| Some((is_ours(name)?, stamp))).collect();
    out.sort_by_key(|(key, _)| (number(key), key.clone()));
    Ok(out)
}

fn number(key: &str) -> u32 {
    key.rsplit('-').next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

pub fn title(at: impl Into<Folder>, key: &str) -> Option<String> {
    read(at, key).map(|i| i.title)
}

/// One item as it is in its file now.
pub fn read(at: impl Into<Folder>, key: &str) -> Option<Item> {
    let at = at.into();
    let (bytes, _) = Some(key).filter(|k| is_key(k)).and_then(|key| at.machine.read(&file(&at, key)).ok())?;
    Item::parse(key, &String::from_utf8(bytes).ok()?)
}

/// The place of its file inside the project.
pub fn name_for(key: &str) -> String {
    format!("{FOLDER}/{key}.md")
}

pub fn file(at: impl Into<Folder>, key: &str) -> String {
    at.into().path(&name_for(key))
}

pub fn spec_file(at: impl Into<Folder>, key: &str) -> String {
    file(at, &format!("{key}{SPEC}"))
}

impl Board {
    /// Read the board of a project on this computer.
    pub fn load(root: &str, old: &Self) -> Self {
        Self::look(root, old).unwrap_or_default()
    }

    /// Read the board of a project. Files that are the same as in `old` are not read again. This only fails for a
    /// server that can't be reached.
    pub fn look(at: impl Into<Folder>, old: &Self) -> Result<Self, String> {
        let at = at.into();
        // What other services have is only fetched for projects on this computer.
        let mut out = Self { sources: if at.is_local() { source::sources(&at.root) } else { Vec::new() }, ..Self::default() };
        let versions = versions(&at)?;
        let is_known = |key: &str, stamp: &Stamp| match key.strip_suffix(SPEC) {
            Some(epic) => old.specs.get(epic).is_some_and(|s| s.0 == *stamp),
            None => old.marks.get(key) == Some(stamp) && old.get(key).is_some(),
        };
        let new: Vec<String> = versions.iter().filter(|(key, stamp)| !is_known(key, stamp)).map(|(key, _)| name_for(key)).collect();
        let mut texts = at.read_all(&new)?;
        let mut text = |key: &str| texts.remove(&name_for(key)).and_then(|(_, bytes)| String::from_utf8(bytes).ok());
        for (key, stamp) in versions {
            let is_known = is_known(&key, &stamp);
            if let Some(epic) = key.strip_suffix(SPEC) {
                let page = old.specs.get(epic).filter(|_| is_known).cloned();
                if let Some(page) = page.or_else(|| Some((stamp, text(&key)?))) {
                    out.specs.insert(epic.to_owned(), page);
                }
                continue;
            }
            let known = old.get(&key);
            if let Some(item) = known.filter(|_| is_known) {
                out.items.push(item.clone());
                out.marks.insert(key, stamp);
                continue;
            }
            match text(&key).and_then(|t| Item::parse(&key, &t)) {
                Some(item) => {
                    out.items.push(item);
                    out.marks.insert(key, stamp);
                }
                // Someone is writing it at this moment. The next look will find it.
                None => out.items.extend(known.cloned()),
            }
        }
        out.places = out.items.iter().enumerate().map(|(i, item)| (item.key.clone(), i)).collect();
        Ok(out)
    }

    pub fn get(&self, key: &str) -> Option<&Item> {
        let place = self.places.get(key).and_then(|i| self.items.get(*i)).filter(|i| i.key == key);
        place.or_else(|| self.items.iter().find(|i| i.key == key))
    }

    pub fn of(&self, kind: Kind) -> impl Iterator<Item = &Item> {
        let mut out: Vec<&Item> = self.items.iter().filter(|i| i.kind == kind).collect();
        out.sort_by(|a, b| a.order.total_cmp(&b.order));
        out.into_iter()
    }

    /// The tasks in one column, from top to bottom.
    pub fn column(&self, state: State) -> impl Iterator<Item = &Item> {
        self.of(Kind::Task).filter(move |i| i.state == state)
    }

    /// What an item belongs to, from the nearest to the farthest.
    pub fn above(&self, item: &Item) -> Vec<&Item> {
        let mut out: Vec<&Item> = Vec::new();
        let mut next = item.part_of.as_deref();
        while let Some(parent) = next.and_then(|k| self.get(k)).filter(|p| p.key != item.key && !out.iter().any(|o| o.key == p.key)) {
            out.push(parent);
            next = parent.part_of.as_deref();
        }
        out
    }

    pub fn belongs_to(&self, item: &Item, key: &str) -> bool {
        self.above(item).iter().any(|p| p.key == key)
    }

    /// How many tasks below an epic or milestone are done, and how many there are.
    pub fn progress(&self, key: &str) -> (usize, usize) {
        self.all_progress().get(key).copied().unwrap_or_default()
    }

    /// The same for all of them, in one go.
    pub fn all_progress(&self) -> HashMap<&str, (usize, usize)> {
        let mut out: HashMap<&str, (usize, usize)> = HashMap::new();
        for task in self.items.iter().filter(|i| i.kind == Kind::Task) {
            for parent in self.above(task) {
                let (done, all) = out.entry(&parent.key).or_default();
                *done += (task.state == State::Done) as usize;
                *all += 1;
            }
        }
        out
    }

    pub fn is_done(&self, item: &Item) -> bool {
        // Only what holds tasks together has to look at all of them.
        if item.kind == Kind::Task {
            return item.state == State::Done;
        }
        let (done, all) = self.progress(&item.key);
        all > 0 && done == all
    }

    /// What has to be done before this can start. What is not on the board any more does not count.
    pub fn waits_for(&self, item: &Item) -> Vec<&Item> {
        item.after.iter().filter_map(|k| self.get(k)).filter(|i| i.key != item.key && !self.is_done(i)).collect()
    }

    pub fn letters(&self, project: &str) -> String {
        self.items.first().and_then(|i| i.key.split_once('-')).map_or_else(|| letters_for(project), |(l, _)| l.to_owned())
    }

    /// The order for something at the end of a list.
    pub fn last(&self, kind: Kind) -> f64 {
        self.of(kind).last().map_or(0.0, |i| i.order.floor()) + 1.0
    }

    /// Whether `item` may belong to `parent`.
    pub fn fits(item: Kind, parent: Kind) -> bool {
        parent < item
    }

    // ---- For agents

    /// The whole board in words.
    pub fn as_text(&self) -> String {
        fn below(board: &Board, parent: Option<&str>, depth: usize, out: &mut String, seen: &mut HashSet<String>) {
            for kind in Kind::ALL {
                for item in board.of(kind) {
                    let place = item.part_of.as_deref().filter(|k| board.get(k).is_some());
                    if place != parent || !seen.insert(item.key.clone()) {
                        continue;
                    }
                    let (done, all) = board.progress(&item.key);
                    let mut about = match kind {
                        Kind::Task => item.state.name().to_lowercase(),
                        _ => format!("{}, {done} of {all} tasks done", kind.name().to_lowercase()),
                    };
                    if let Some(who) = &item.who {
                        about += &format!(", {who}");
                    }
                    if let Some(due) = item.due {
                        about += &format!(", due {due}");
                    }
                    let waits: Vec<&str> = board.waits_for(item).iter().map(|i| i.key.as_str()).collect();
                    if !waits.is_empty() {
                        about += &format!(", waits for {}", waits.join(", "));
                    }
                    *out += &format!("{}{} {} ({about})\n", "  ".repeat(depth), item.key, item.title);
                    below(board, Some(&item.key), depth + 1, out, seen);
                }
            }
        }
        let mut out = String::new();
        below(self, None, 0, &mut out, &mut HashSet::new());
        out
    }

    /// Everything about one item in words.
    pub fn brief(&self, item: &Item) -> String {
        let mut out = format!("{} {}: {}\n", item.kind.name(), item.key, item.title);
        if item.kind == Kind::Task {
            out += &format!("State: {}{}\n", item.state.name(), item.who.as_ref().map_or(String::new(), |w| format!(", {w}")));
        }
        let above = self.above(item);
        for parent in &above {
            out += &format!("Part of: {} {}{}\n", parent.key, parent.title, parent.due.map_or(String::new(), |d| format!(", due {d}")));
            // The page about it may start with the same words.
            if !parent.text.is_empty() && self.spec(&parent.key).is_none_or(|s| !s.contains(&parent.text)) {
                out += &format!("  {}\n", parent.text.replace('\n', "\n  "));
            }
        }
        for other in self.waits_for(item) {
            out += &format!("Waits for: {} {}\n", other.key, other.title);
        }
        if !item.meets.is_empty() {
            out += &format!("Meets: {}\n", item.meets.join(", "));
        }
        if item.kind == Kind::Task && !item.meets.is_empty() {
            out += "Start the name of each test with the requirement that it shows, such as “REQ-001: …”.\n";
        }
        if let Some(service) = item.from.as_deref().and_then(source::Service::of) {
            out += &format!("Also in: {}\n", service.name());
        }
        if !item.text.is_empty() {
            out += &format!("\n{}\n", item.text);
        }
        if !item.points.is_empty() {
            out += &format!("\n{POINTS}:\n");
            for (i, (done, text)) in item.points.iter().enumerate() {
                out += &format!("{}. [{}] {text}\n", i + 1, if *done { 'x' } else { ' ' });
            }
        }
        if !item.log.is_empty() {
            out += &format!("\n{LOG}:\n");
            for entry in &item.log {
                out += &format!("- {}\n", entry.replace('\n', "\n  "));
            }
        }
        if item.kind == Kind::Epic {
            out += &spec::for_agents(item, self.spec(&item.key));
        }
        for epic in above.into_iter().filter(|p| p.kind == Kind::Epic) {
            if let Some(page) = self.spec(&epic.key).filter(|p| spec::written(p).is_some()) {
                out += &spec::for_agents(epic, Some(page));
            }
        }
        out
    }
}

// ---- Changing the board

/// The first number that nothing on the board has.
pub fn next_number(at: impl Into<Folder>) -> Result<u32, String> {
    Ok(versions(at)?.iter().map(|(key, _)| number(key)).max().unwrap_or(0) + 1)
}

/// Make the folder for the board, and nothing above it: a project that is gone must not come back empty.
pub fn make_folder(at: impl Into<Folder>) -> Result<(), String> {
    let at = at.into();
    at.machine.create_folder(&at.path(FOLDER)).or_else(|e| match e {
        _ if at.has(FOLDER) => Ok(()),
        Fault::Other(e) => Err(e),
        _ => Err(format!("{FOLDER} is no folder.")),
    })
}

/// Put something on the board under this key. Returns `false` if there is something already.
pub fn put(at: impl Into<Folder>, key: &str, item: &Item) -> Result<bool, String> {
    let at = at.into();
    make_folder(&at)?;
    put_there(&at, key, item)
}

fn put_there(at: &Folder, key: &str, item: &Item) -> Result<bool, String> {
    match at.machine.write(&file(at, key), item.print().as_bytes(), &Expect::New) {
        Ok(_) => Ok(true),
        Err(Fault::Exists | Fault::Changed) => Ok(false),
        Err(Fault::Other(e)) => Err(e),
    }
}

/// Put something new on the board. Returns its key.
pub fn add(at: impl Into<Folder>, letters: &str, item: &Item) -> Result<String, String> {
    let at = at.into();
    make_folder(&at)?;
    let mut next = next_number(&at)?;
    add_there(&at, letters, item, &mut next)
}

/// The same for a board that has its folder. `next` is the first number that may be free.
fn add_there(at: &Folder, letters: &str, item: &Item, next: &mut u32) -> Result<String, String> {
    for _ in 0..1000 {
        let key = format!("{letters}-{next}");
        *next += 1;
        // Someone else may have been faster.
        if put_there(at, &key, item)? {
            return Ok(key);
        }
    }
    Err("There is no free number for it.".into())
}

/// Change the latest version of one item. `act` may run more than once, if others change it as well.
pub fn change(at: impl Into<Folder>, key: &str, mut act: impl FnMut(&mut Item) -> Result<(), String>) -> Result<Item, String> {
    let at = at.into();
    let gone = || format!("{key} is not on the board.");
    if !is_key(key) {
        return Err(gone());
    }
    let path = file(&at, key);
    for _ in 0..40 {
        let (bytes, stamp) = at.machine.read(&path).map_err(|e| if at.is_local() || versions(&at).is_ok() { gone() } else { e })?;
        let Some(before) = Item::parse(key, &String::from_utf8_lossy(&bytes)) else {
            // Half written by someone else.
            std::thread::sleep(Duration::from_millis(25));
            continue;
        };
        let mut item = before.clone();
        act(&mut item)?;
        if item == before {
            return Ok(item);
        }
        match at.machine.write(&path, item.print().as_bytes(), &Expect::Version(stamp)) {
            Ok(_) => return Ok(item),
            Err(Fault::Changed | Fault::Exists) => {}
            Err(Fault::Other(e)) => return Err(e),
        }
    }
    Err(format!("{key} could not be changed, because others keep changing it."))
}

/// An agent starts to work on a task. Only one can have it. What belongs to the user it works for, under any of
/// their names in `mine`, is for it as well.
pub fn take(at: impl Into<Folder>, key: &str, agent: &str, mine: &[String]) -> Result<Item, String> {
    let at = at.into();
    let board = Board::look(&at, &Board::default())?;
    let item = board.get(key).ok_or(format!("{key} is not on the board."))?;
    if item.kind != Kind::Task {
        return Err(format!("{key} is not a task. Take one of the tasks that belong to it."));
    }
    let waits: Vec<String> = board.waits_for(item).iter().map(|i| format!("{} {}", i.key, i.title)).collect();
    if !waits.is_empty() {
        return Err(format!("{key} has to wait for {}.", waits.join(", ")));
    }
    change(&at, key, |item| {
        let whose = |who: &String| who == agent || who.split(", ").any(|w| mine.iter().any(|m| m == w));
        match (&item.who, item.state) {
            (Some(who), _) if !whose(who) => Err(format!("{key} belongs to {who}.")),
            (_, State::Done) => Err(format!("{key} is done.")),
            // It went on with it, maybe in another conversation.
            (Some(who), State::Doing) if who == agent => Ok(()),
            _ => {
                item.note(agent, if item.state == State::Review { "Started again" } else { "Started" });
                (item.who, item.state) = (Some(agent.to_owned()), State::Doing);
                Ok(())
            }
        }
    })
}

/// An agent says how its task is going. It can hand it over or give it back, but not call it done.
pub fn report(at: impl Into<Folder>, key: &str, agent: &str, text: &str, points: &[usize], state: Option<State>) -> Result<Item, String> {
    change(at, key, |item| {
        if item.who.as_deref() != Some(agent) || !matches!(item.state, State::Doing | State::Review) {
            return Err(format!("{key} is not yours. Take it first with take_task."));
        }
        for n in points {
            let count = item.points.len();
            item.points.get_mut(n.wrapping_sub(1)).ok_or(format!("{key} has {count} points under “{POINTS}”, so there is no number {n}."))?.0 = true;
        }
        match state {
            Some(State::Done) => return Err("Only the user can say that a task is done. Use review.".into()),
            Some(State::ToDo) => (item.state, item.who) = (State::ToDo, None),
            Some(state) => item.state = state,
            None => {}
        }
        if !text.trim().is_empty() {
            item.note(agent, text);
        }
        Ok(())
    })
}

// ---- Plans

/// Something that an agent would like to have on the board.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Idea {
    /// What the others in the same plan call it.
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub text: String,
    pub done_when: Vec<String>,
    /// The key of something on the board, or the id of another idea.
    pub part_of: Option<String>,
    pub after: Vec<String>,
    /// What only an approved request can say, and never an agent.
    #[serde(skip)]
    pub meets: Vec<String>,
    #[serde(skip)]
    pub who: Option<String>,
}

/// What is wrong with a plan, in words that help to fix it.
pub fn problem(board: &Board, ideas: &[Idea]) -> Option<String> {
    let kind_of = |name: &str| ideas.iter().find(|i| !name.is_empty() && i.id == name).map(|i| i.kind).or(board.get(name).map(|i| i.kind));
    if ideas.is_empty() || ideas.len() > 100 {
        return Some("A plan needs between 1 and 100 items.".into());
    }
    for (i, idea) in ideas.iter().enumerate() {
        let name = format!("“{}”", idea.title.chars().take(60).collect::<String>());
        if one_line(&idea.title).is_empty() || idea.title.chars().count() > 120 {
            return Some(format!("Item {} needs a title of up to 120 characters.", i + 1));
        }
        if !idea.id.is_empty() && (ideas[..i].iter().any(|o| o.id == idea.id) || board.get(&idea.id).is_some()) {
            return Some(format!("The id {} of {name} is taken already.", idea.id));
        }
        if let Some(parent) = &idea.part_of {
            match kind_of(parent) {
                None => return Some(format!("{name} is part of {parent}, which is neither on the board nor in this plan.")),
                Some(kind) if !Board::fits(idea.kind, kind) => return Some(format!("{name} cannot be part of {parent}. Tasks belong to epics or milestones, and epics to milestones.")),
                _ => {}
            }
        }
        if let Some(missing) = idea.after.iter().find(|a| kind_of(a).is_none()) {
            return Some(format!("{name} comes after {missing}, which is neither on the board nor in this plan."));
        }
    }
    // Whatever can never start, because it waits for itself in the end.
    let mut free: HashSet<&str> = HashSet::new();
    loop {
        let more: Vec<&str> = ideas.iter().filter(|i| !free.contains(&*i.id) && i.after.iter().all(|a| free.contains(&**a) || !ideas.iter().any(|o| o.id == *a))).map(|i| &*i.id).collect();
        if more.is_empty() {
            break;
        }
        free.extend(more);
    }
    let stuck = ideas.iter().find(|i| !i.after.is_empty() && !free.contains(&*i.id))?;
    Some(format!("“{}” can never start, because it waits for itself in the end.", stuck.title))
}

/// Put the chosen ideas on the board, in the order in which they were proposed.
pub fn accept(at: impl Into<Folder>, project: &str, ideas: &[Idea], chosen: &[bool]) -> Result<Vec<String>, String> {
    let at = at.into();
    let board = Board::look(&at, &Board::default())?;
    let letters = board.letters(project);
    let mut keys: HashMap<&str, String> = HashMap::new();
    let mut waiting = Vec::new();
    let mut out = Vec::new();
    let mut last = Kind::ALL.map(|k| (k, board.last(k)));
    make_folder(&at)?;
    let mut next = next_number(&at)?;
    for kind in Kind::ALL {
        for (idea, _) in ideas.iter().zip(chosen).filter(|(idea, chosen)| **chosen && idea.kind == kind) {
            // Something whose parent was left out goes to the next one above.
            let mut parent = idea.part_of.as_deref();
            let place = loop {
                match parent {
                    Some(name) if keys.contains_key(name) => break keys.get(name).cloned(),
                    Some(name) if board.get(name).is_some() => break Some(name.to_owned()),
                    Some(name) => parent = ideas.iter().find(|i| i.id == name).and_then(|i| i.part_of.as_deref()).filter(|p| *p != name),
                    None => break None,
                }
            };
            let order = &mut last.iter_mut().find(|(k, _)| *k == kind).expect("every kind is there").1;
            let points = idea.done_when.iter().filter(|p| !p.trim().is_empty()).map(|p| (false, one_line(p))).collect();
            let item = Item { kind, title: one_line(&idea.title), text: idea.text.trim().to_owned(), points, part_of: place, order: *order, meets: idea.meets.clone(), who: idea.who.clone(), ..Default::default() };
            *order += 1.0;
            let key = add_there(&at, &letters, &item, &mut next)?;
            if !idea.id.is_empty() {
                keys.insert(&idea.id, key.clone());
            }
            if !idea.after.is_empty() {
                waiting.push((key.clone(), &idea.after));
            }
            out.push(key);
        }
    }
    // Only now everything has a key to point at.
    for (key, after) in waiting {
        let after: Vec<String> = after.iter().filter_map(|a| keys.get(&**a).cloned().or_else(|| board.get(a).map(|i| i.key.clone()))).collect();
        change(&at, &key, |item| Ok(item.after = after.clone()))?;
    }
    Ok(out)
}

#[cfg(test)]
pub mod tests {
    use std::fs;

    use super::*;
    use crate::machine::tests::{TempDir, machines};

    fn at(dir: &TempDir) -> String {
        dir.0.to_string_lossy().into_owned()
    }

    fn item(kind: Kind, title: &str, part_of: Option<&str>) -> Item {
        Item { kind, title: title.into(), part_of: part_of.map(str::to_owned), ..Default::default() }
    }

    fn load(root: &str) -> Board {
        Board::load(root, &Board::default())
    }

    #[test]
    fn a_file_is_read_and_written_without_losing_anything() {
        let text = "---\nkind: task\nstate: doing\npart of: FW-2\nafter: FW-3, FW-4\nwho: Claude Code\ndue: 2027-01-31\norder: 2.5\ncolour: red\n---\n\n# Load the visits\n\nRead both files.\n\n## Ideas\n\n- maybe later\n\n## Done when\n\n- [x] Both are read\n- [ ] Nothing is there twice\n\n## Log\n\n- 2026-12-23 21:40 Claude Code: Started\n- 2026-12-23 22:00 Sam: Mind the axis.\n  It starts at 3.\n";
        let read = Item::parse("FW-5", text).unwrap();
        assert_eq!((read.title.as_str(), read.state, read.order), ("Load the visits", State::Doing, 2.5));
        assert_eq!(read.text, "Read both files.\n\n## Ideas\n\n- maybe later");
        assert_eq!(read.points, [(true, "Both are read".to_owned()), (false, "Nothing is there twice".into())]);
        assert_eq!(read.log[1], "2026-12-23 22:00 Sam: Mind the axis.\nIt starts at 3.");
        assert_eq!(read.print(), text);
        assert_eq!(Item::parse("FW-5", &text.replace('\n', "\r\n")).unwrap(), read);
        for half in ["", "---\nkind: ta", "---\nkind: task\n", "# Not ours\n", "---\nkind: thing\n---\n"] {
            assert_eq!(Item::parse("FW-5", half), None, "{half:?}");
        }
        // Nothing that is typed can become another field or another entry.
        let mut odd = item(Kind::Task, "a\nstate: done", None);
        odd.who = Some("x\nkind: epic".into());
        odd.points = vec![(false, "a\n- [x] b".into())];
        let odd = Item::parse("FW-1", &odd.print()).unwrap();
        assert_eq!((odd.title.as_str(), odd.kind, odd.state, odd.points.len()), ("a state: done", Kind::Task, State::ToDo, 1));
    }

    #[test]
    fn keys_are_short_and_cannot_lead_elsewhere() {
        for (project, letters) in [("Flu Watch", "FW"), ("weather", "WEA"), ("A B C D E", "ABCD"), ("日本", "P"), ("3D map", "M"), ("", "P"), ("2026", "P")] {
            assert_eq!(letters_for(project), letters, "{project}");
            assert!(is_key(&format!("{}-1", letters_for(project))));
        }
        for wrong in ["", "FW", "FW-", "-1", "fw-1", "FW-1x", "../FW-1", "FW-1/..", "FW-1234567", "1F-1"] {
            assert!(!is_key(wrong), "{wrong}");
        }
        assert!(is_part("board/FW-12.md") && is_part("board/FW-12-spec.md") && is_part("board/sources.md") && !is_part("board/notes.md") && !is_part("board/my-spec.md") && !is_part("FW-12.md"));
    }

    #[test]
    fn progress_follows_the_tasks() {
        let dir = TempDir::new();
        let root = at(&dir);
        let new = |item: Item| add(&root, "FW", &item).unwrap();
        assert_eq!(new(item(Kind::Milestone, "First report", None)), "FW-1");
        new(item(Kind::Epic, "Data", Some("FW-1")));
        new(Item { state: State::Done, ..item(Kind::Task, "Load", Some("FW-2")) });
        new(Item { after: vec!["FW-3".into(), "FW-99".into()], ..item(Kind::Task, "Clean", Some("FW-2")) });
        new(Item { after: vec!["FW-2".into()], ..item(Kind::Task, "Plot", Some("FW-1")) });
        fs::write(dir.0.join("board/notes.md"), "not ours").unwrap();
        let board = load(&root);
        assert_eq!((board.progress("FW-1"), board.progress("FW-2")), ((1, 3), (1, 2)));
        let waits = |key: &str| board.waits_for(board.get(key).unwrap()).iter().map(|i| i.key.clone()).collect::<Vec<_>>();
        assert!(waits("FW-4").is_empty());
        assert_eq!(waits("FW-5"), ["FW-2"], "a task can wait for a whole epic");
        change(&root, "FW-4", |i| Ok(i.state = State::Done)).unwrap();
        let board = Board::load(&root, &board);
        assert!(board.is_done(board.get("FW-2").unwrap()) && board.waits_for(board.get("FW-5").unwrap()).is_empty());
        assert_eq!(board.as_text(), "FW-1 First report (milestone, 2 of 3 tasks done)\n  FW-2 Data (epic, 2 of 2 tasks done)\n    FW-3 Load (done)\n    FW-4 Clean (done)\n  FW-5 Plot (to do)\n");
        // A circle made by hand stops nothing.
        change(&root, "FW-1", |i| Ok(i.part_of = Some("FW-2".into()))).unwrap();
        let board = load(&root);
        assert_eq!(board.progress("FW-1"), (2, 3));
        board.as_text();
    }

    #[test]
    fn many_at_once_lose_nothing() {
        for m in machines() {
            let dir = TempDir::new();
            let root = Folder::new(m.clone(), dir.on(&m));
            add(&root, "FW", &item(Kind::Task, "Shared", None)).unwrap();
            std::thread::scope(|scope| {
                for n in 0..6 {
                    let root = &root;
                    scope.spawn(move || {
                        add(root, "FW", &item(Kind::Task, &format!("Task {n}"), None)).unwrap();
                        change(root, "FW-1", |i| Ok(i.note("Sam", &format!("note {n}")))).unwrap();
                    });
                }
            });
            let board = Board::look(&root, &Board::default()).unwrap();
            assert_eq!(board.items.len(), 7, "{:?}", m.host());
            assert_eq!(board.items.iter().map(|i| &i.key).collect::<HashSet<_>>().len(), 7);
            assert_eq!(board.get("FW-1").unwrap().log.len(), 6);
        }
    }

    #[test]
    fn a_board_on_a_server_is_the_same_as_one_here() {
        for m in machines() {
            let dir = TempDir::new();
            let root = Folder::new(m.clone(), dir.on(&m));
            assert!(Board::look(&root, &Board::default()).unwrap().items.is_empty() && !root.has(FOLDER), "looking makes nothing");
            let ideas = [idea("data", Kind::Epic, None, &[]), idea("load", Kind::Task, Some("data"), &[]), idea("plot", Kind::Task, Some("data"), &["load"])];
            assert_eq!(accept(&root, "Flu Watch", &ideas, &[true; 3]).unwrap(), ["FW-1", "FW-2", "FW-3"]);
            fs::write(dir.0.join("board/FW-1-spec.md"), "## What is it for?\nMondays.\n").unwrap();
            let board = Board::look(&root, &Board::default()).unwrap();
            assert_eq!(board.as_text(), "FW-1 Title data (epic, 0 of 2 tasks done)\n  FW-2 Title load (to do)\n  FW-3 Title plot (to do, waits for FW-2)\n");
            assert_eq!(board.spec("FW-1"), Some("## What is it for?\nMondays.\n"));
            assert!(take(&root, "FW-3", "Claude Code", &[]).unwrap_err().contains("has to wait for FW-2"));
            take(&root, "FW-2", "Claude Code", &[]).unwrap();
            report(&root, "FW-2", "Claude Code", "It’s in.", &[], Some(State::Review)).unwrap();
            assert_eq!(title(&root, "FW-2").as_deref(), Some("Title load"));
            let now = Board::look(&root, &board).unwrap();
            let task = now.get("FW-2").unwrap();
            assert_eq!((task.state, task.log.len(), now.items.len()), (State::Review, 2, 3), "{:?}", m.host());
            fs::remove_file(dir.0.join("board/FW-3.md")).unwrap();
            assert_eq!(Board::look(&root, &now).unwrap().items.len(), 2);
            assert!(change(&root, "FW-3", |_| Ok(())).unwrap_err().contains("is not on the board"));
            if m.is_local() {
                continue;
            }
            // A project that is out of reach must not look like an empty one.
            let gone = Folder::new(m, root.path("gone"));
            assert!(Board::look(&gone, &now).is_err() && add(&gone, "FW", &item(Kind::Task, "x", None)).is_err() && !gone.has("."));
        }
    }

    #[test]
    fn only_one_agent_gets_a_task() {
        let dir = TempDir::new();
        let root = at(&dir);
        add(&root, "FW", &Item { points: vec![(false, "It runs".into())], ..item(Kind::Task, "Load", None) }).unwrap();
        add(&root, "FW", &Item { after: vec!["FW-1".into()], ..item(Kind::Task, "Clean", None) }).unwrap();
        let won: Vec<bool> = std::thread::scope(|scope| {
            let all: Vec<_> = ["Claude Code", "Codex", "GitHub Copilot"].map(|agent| { let root = &root; scope.spawn(move || take(root, "FW-1", agent, &[]).is_ok()) }).into_iter().collect();
            all.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(won.iter().filter(|w| **w).count(), 1);
        let agent = load(&root).get("FW-1").unwrap().who.clone().unwrap();
        assert!(take(&root, "FW-1", &agent, &[]).is_ok(), "it may go on with it");
        assert!(take(&root, "FW-2", &agent, &[]).unwrap_err().contains("has to wait for FW-1 Load"));
        assert!(take(&root, "../FW-1", &agent, &[]).is_err());
        add(&root, "FW", &Item { who: Some("Bo Li, Ana Reyes".into()), ..item(Kind::Task, "Plot", None) }).unwrap();
        assert!(take(&root, "FW-3", &agent, &["Ana".into()]).unwrap_err().contains("belongs to Bo Li, Ana Reyes"));
        assert_eq!(take(&root, "FW-3", &agent, &["Ana Reyes".into()]).unwrap().who.as_ref(), Some(&agent), "it works for this user");

        assert!(report(&root, "FW-1", "Someone Else", "x", &[], None).is_err());
        assert!(report(&root, "FW-1", &agent, "x", &[2], None).unwrap_err().contains("has 1 points"));
        assert!(report(&root, "FW-1", &agent, "x", &[0], None).is_err());
        assert!(report(&root, "FW-1", &agent, "x", &[], Some(State::Done)).unwrap_err().contains("Only the user"));
        let item = report(&root, "FW-1", &agent, "Both files are in.\n\nHave a look.", &[1], Some(State::Review)).unwrap();
        assert_eq!((item.state, item.points[0].0, item.log.len()), (State::Review, true, 2));
        assert!(item.log[1].ends_with(": Both files are in.\nHave a look."));
        let item = report(&root, "FW-1", &agent, "I can't do this.", &[], Some(State::ToDo)).unwrap();
        assert_eq!((item.state, item.who), (State::ToDo, None), "anyone can take it again");
    }

    fn idea(id: &str, kind: Kind, part_of: Option<&str>, after: &[&str]) -> Idea {
        Idea { id: id.into(), kind, title: format!("Title {id}"), part_of: part_of.map(str::to_owned), after: after.iter().map(|a| (*a).to_owned()).collect(), ..Default::default() }
    }

    #[test]
    fn a_plan_becomes_items_that_know_each_other() {
        let dir = TempDir::new();
        let root = at(&dir);
        add(&root, "FW", &item(Kind::Milestone, "First report", None)).unwrap();
        let ideas = [
            idea("plot", Kind::Task, Some("pictures"), &["load"]),
            idea("data", Kind::Epic, Some("FW-1"), &[]),
            idea("load", Kind::Task, Some("data"), &[]),
            idea("pictures", Kind::Epic, Some("FW-1"), &["data"]),
            idea("", Kind::Task, None, &["plot"]),
            idea("", Kind::Task, None, &[]),
        ];
        assert_eq!(problem(&load(&root), &ideas), None);
        // The user leaves one epic out.
        let keys = accept(&root, "Flu Watch", &ideas, &[true, true, true, false, true, true]).unwrap();
        assert_eq!(keys, ["FW-2", "FW-3", "FW-4", "FW-5", "FW-6"]);
        let board = load(&root);
        let plot = board.get("FW-3").unwrap();
        assert_eq!((plot.title.as_str(), plot.part_of.as_deref(), &plot.after[..]), ("Title plot", Some("FW-1"), &["FW-4".to_owned()][..]));
        assert_eq!(board.get("FW-4").unwrap().part_of.as_deref(), Some("FW-2"));
        assert_eq!((&board.get("FW-5").unwrap().after[..], board.get("FW-6").unwrap().after.len()), (&["FW-3".to_owned()][..], 0));
    }

    #[test]
    fn plans_that_cannot_work_are_explained() {
        let board = Board::default();
        for (ideas, why) in [
            (vec![], "between 1 and 100"),
            (vec![Idea::default()], "needs a title"),
            (vec![idea("a", Kind::Task, Some("b"), &[])], "neither on the board"),
            (vec![idea("a", Kind::Task, None, &["FW-1"])], "comes after FW-1"),
            (vec![idea("a", Kind::Milestone, None, &[]), idea("a", Kind::Task, None, &[])], "taken already"),
            (vec![idea("a", Kind::Task, None, &[]), idea("b", Kind::Epic, Some("a"), &[])], "cannot be part of a"),
            (vec![idea("a", Kind::Task, None, &["b"]), idea("b", Kind::Task, None, &["a"])], "waits for itself"),
        ] {
            let said = problem(&board, &ideas).unwrap_or_default();
            assert!(said.contains(why), "{said}");
        }
        assert_eq!(problem(&board, &[idea("", Kind::Task, None, &[]), idea("", Kind::Task, None, &[])]), None, "ids are only needed to point at something");
    }
}
