//! Plans that live in another tool: Azure DevOps, TeamDynamix or Wrike.
//!
//! What Chevron finds there becomes ordinary items on the board, and each of them remembers where it comes from
//! and what it looked like there. So a later look can tell what has changed there, and what the user or an
//! agent has changed here. Changes go back only when the user sends them.

use std::collections::{HashMap, HashSet};
use std::fs;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::board::{self, Board, Item, Kind, State};
use crate::machine::{Expect, Fault as WriteFault, Machine};
use crate::{azure, tdx, web, wrike};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Azure,
    Tdx,
    Wrike,
}

impl Service {
    pub const ALL: [Self; 3] = [Self::Azure, Self::Tdx, Self::Wrike];

    pub fn name(self) -> &'static str {
        match self {
            Self::Azure => "Azure DevOps",
            Self::Tdx => "TeamDynamix",
            Self::Wrike => "Wrike",
        }
    }

    /// The service that an item with this address comes from.
    pub fn of(url: &str) -> Option<Self> {
        let marks = [("/_workitems/edit/", Self::Azure), ("/TDWebApi/api/projects/", Self::Tdx), (wrike::MARK, Self::Wrike)];
        marks.into_iter().find(|(mark, _)| url.contains(mark)).map(|m| m.1)
    }
}

/// The page of an item for people, if there is one.
pub fn page(url: &str) -> Option<&str> {
    let address = web::Address::new(url).filter(|a| a.secure)?;
    let opens = match Service::of(url)? {
        Service::Azure => true,
        Service::Tdx => false,
        Service::Wrike => address.host.ends_with(".wrike.com") && address.path.starts_with("/open.htm"),
    };
    opens.then_some(url)
}

/// How the user gets into a service. The key is never in here.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Account {
    pub service: Service,
    pub server: String,
    /// What the user is called there.
    pub user: String,
}

// ---- Asking

#[derive(Debug, PartialEq, Clone)]
pub enum Fault {
    /// The token is wrong or has expired.
    SignIn,
    Missing,
    /// Someone has changed it since the last look.
    Changed,
    Other(String),
}

impl Fault {
    pub fn text(&self, service: Service) -> String {
        let name = service.name();
        match self {
            Self::SignIn => format!("{name} did not accept this. The token may be wrong or have expired."),
            Self::Missing => format!("{name} does not know this, or you may not see it."),
            Self::Changed => format!("Someone has changed this in {name} since the last update. Update, and look at it again."),
            Self::Other(text) => text.clone(),
        }
    }
}

/// A way into a service that is open.
pub struct Access {
    pub service: Service,
    /// Without a slash at the end.
    pub server: String,
    header: String,
}

impl Access {
    /// Get in with what the user typed once, which may be more than a token.
    pub fn open(service: Service, server: &str, key: &str) -> Result<Self, Fault> {
        if service == Service::Tdx { tdx::open(server, key) } else { Ok(Self::new(service, server, key)) }
    }

    pub fn new(service: Service, server: &str, key: &str) -> Self {
        let header = match service {
            // The name in front of the token stays empty.
            Service::Azure => format!("Basic {}", STANDARD.encode(format!(":{key}"))),
            Service::Tdx | Service::Wrike => format!("Bearer {key}"),
        };
        Self { service, server: server.to_owned(), header }
    }

    pub fn get(&self, path: &str) -> Result<Value, Fault> {
        self.ask("GET", path, None)
    }

    /// `path` starts with a slash. A few services want a question in the body, which changes nothing.
    pub fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fault> {
        let mut headers = vec![("Authorization", self.header.as_str()), ("Accept", "application/json")];
        if let Some(body) = body {
            // A list of changes has a name of its own.
            headers.push(("Content-Type", if body.is_array() { "application/json-patch+json" } else { "application/json" }));
        }
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        read(self.service, web::send(method, &format!("{}{path}", self.server), &headers, &bytes, 60))
    }

    /// The first part of a list from several questions at the same time, in their order.
    pub fn all<T: Sync, R: Send>(&self, of: &[T], one: impl Fn(&T) -> Result<R, Fault> + Sync) -> Result<Vec<R>, Fault> {
        let mut out = Vec::new();
        // A few at a time, as every service limits how much it is asked.
        for some in of.chunks(4) {
            let answers: Vec<_> = std::thread::scope(|scope| {
                let running: Vec<_> = some.iter().map(|t| scope.spawn(|| one(t))).collect();
                running.into_iter().map(|r| r.join().unwrap_or(Err(Fault::Other("Something went wrong in Chevron.".into())))).collect()
            });
            for answer in answers {
                out.push(answer?);
            }
        }
        Ok(out)
    }

    /// Everything the user could choose there.
    pub fn places(&self) -> Result<Vec<Place>, Fault> {
        let mut places = match self.service {
            Service::Azure => azure::places(self),
            Service::Tdx => tdx::places(self),
            Service::Wrike => wrike::places(self),
        }?;
        places.sort_by_key(|p| (p.name.to_lowercase(), p.about.clone()));
        Ok(places)
    }

    /// The boards inside a place, if it has more than one.
    pub fn parts(&self, place: &Place) -> Result<Vec<Place>, Fault> {
        if self.service == Service::Azure { azure::parts(self, place) } else { Ok(Vec::new()) }
    }

    /// The place that a page in the browser shows.
    pub fn find(&self, link: &str) -> Result<Place, Fault> {
        match self.service {
            Service::Azure => azure::find(self, link),
            Service::Tdx => Err(Fault::Other("Choose the plan from the list, as TeamDynamix does not say which plan a page shows.".into())),
            Service::Wrike => wrike::find(self, link),
        }
    }

    /// Who the user is there. This also tells whether the way in works.
    pub fn user(&self) -> Result<String, Fault> {
        match self.service {
            Service::Azure => azure::user(self),
            Service::Tdx => tdx::user(self),
            Service::Wrike => wrike::user(self),
        }
    }

    /// The open items of a place, and what was finished lately. `known` are the addresses of those on the board.
    /// They come along in any case, even if they do not exist any more.
    pub fn pull(&self, id: &str, everything: bool, known: &[String]) -> Result<Vec<Fresh>, Fault> {
        let found = match self.service {
            Service::Azure => azure::pull(self, id, everything, known),
            Service::Tdx => tdx::pull(self, id, known),
            Service::Wrike => wrike::pull(self, id, everything, known),
        }?;
        Ok(arrange(found))
    }

    /// Change an item there, unless someone else has changed the same thing since the last look. Returns the
    /// state that it counts as there, if that was to change.
    pub fn send(&self, url: &str, seen: &str, edit: &Edit) -> Result<Option<State>, Fault> {
        match self.service {
            Service::Azure => azure::send(self, url, seen, edit),
            Service::Tdx => tdx::send(self, url, seen, edit),
            Service::Wrike => wrike::send(self, url, seen, edit),
        }
    }

    /// Put a new task there, in its first state. Returns its address.
    pub fn create(&self, place: &str, item: &Item, parent: Option<&str>) -> Result<String, Fault> {
        match self.service {
            Service::Azure => azure::create(self, place, item, parent),
            Service::Tdx => Err(Fault::Other("New tasks for TeamDynamix have to be made there.".into())),
            Service::Wrike => wrike::create(self, place, item, parent),
        }
    }
}

/// The addresses of the service that may be meant by what the user typed. The likeliest comes first.
pub fn servers(service: Service, typed: &str) -> Result<Vec<String>, String> {
    let typed = typed.trim();
    let all = match service {
        Service::Azure => azure::servers(typed)?,
        Service::Tdx => tdx::servers(typed),
        Service::Wrike => wrike::servers(typed)?,
    };
    match all.iter().map(|a| web::Address::new(a)).collect::<Option<Vec<_>>>() {
        None => Err("This is not a web address.".into()),
        // Others on the network could read the token.
        Some(all) if all.iter().any(|a| !a.secure && !a.is_here()) => Err("Use an address that starts with https.".into()),
        Some(_) => Ok(all),
    }
}

/// Try to get in with what the user typed. Returns where that worked, and who they are there.
pub fn sign_in(service: Service, typed: &str, key: &str) -> Result<Account, String> {
    let mut worst = Fault::Missing;
    for server in servers(service, typed)? {
        match Access::open(service, &server, key).and_then(|a| a.user()) {
            Ok(user) => return Ok(Account { service, server, user }),
            // The most helpful answer is the one about the token.
            Err(fault) if worst != Fault::SignIn => worst = fault,
            Err(_) => {}
        }
    }
    Err(if worst == Fault::Missing { format!("There is no {} at this address.", service.name()) } else { worst.text(service) })
}

/// Finished work comes along if it is not older than this.
pub fn lately() -> String {
    (Local::now().date_naive() - chrono::Duration::days(90)).to_string()
}

/// Make sense of an answer.
pub fn read(service: Service, reply: Result<web::Reply, String>) -> Result<Value, Fault> {
    let name = service.name();
    let reply = reply.map_err(|e| Fault::Other(format!("{name} can't be reached: {e}.")))?;
    let answer: Option<Value> = serde_json::from_slice(&reply.body).ok();
    match reply.status {
        // Some answer with a page for signing in, and with a number that looks like everything is fine.
        203 | 301 | 302 | 401 => Err(Fault::SignIn),
        200..=299 => match answer {
            Some(answer) => Ok(answer),
            None if reply.body.trim_ascii_start().starts_with(b"<") => Err(Fault::SignIn),
            None => Err(Fault::Other(format!("{name} gave an answer that Chevron does not understand."))),
        },
        404 => Err(Fault::Missing),
        409 | 412 => Err(Fault::Changed),
        429 => Err(Fault::Other(format!("{name} was asked too often. Try again in a minute."))),
        status => {
            let said = answer.as_ref().and_then(|a| ["message", "errorDescription", "Message"].iter().find_map(|k| a[k].as_str())).unwrap_or_default();
            let said: String = said.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
            let start = if status == 403 { format!("{name} does not let you do this.") } else { format!("{name} could not answer ({status}).") };
            Err(Fault::Other(if said.is_empty() { start } else { format!("{start} It says: {said}") }))
        }
    }
}

/// Something with a plan or a board in it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Place {
    /// Only the service knows what it means.
    pub id: String,
    pub name: String,
    pub about: String,
    /// It may consist of several boards.
    pub parts: bool,
}

/// A piece of an address.
pub fn escape(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The day of a point in time. Midnight in Greenwich usually means that only a day was chosen.
pub fn day(value: &Value) -> Option<NaiveDate> {
    let text = value.as_str()?;
    let date = NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok().filter(|d| *d > NaiveDate::from_ymd_opt(1900, 1, 1).unwrap_or_default())?;
    if text.len() == 10 {
        return Some(date);
    }
    match DateTime::parse_from_rfc3339(text) {
        Ok(at) if at.naive_utc().time() == NaiveTime::MIN => Some(at.naive_utc().date()),
        Ok(at) => Some(at.with_timezone(&Local).date_naive()),
        // Without a time zone, it is what people see there.
        Err(_) => NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f").map(|t| t.date()).ok().or(Some(date)),
    }
}

/// What a state probably means, judged by its name. For columns that the service says nothing else about.
pub fn state_by_name(name: &str) -> Option<State> {
    let name = name.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| name.contains(w));
    match () {
        () if any(&["review", "resolved", "approv", "testing", "verif", "validat"]) => Some(State::Review),
        () if any(&["done", "closed", "complete", "finished"]) => Some(State::Done),
        () if any(&["progress", "doing", "active", "started", "working"]) => Some(State::Doing),
        () if any(&["to do", "todo", "new", "backlog", "proposed", "planned", "not started"]) => Some(State::ToDo),
        () => None,
    }
}

// ---- What was found

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    /// A day on which something has to be ready.
    Milestone,
    /// The top of the plan, by its name.
    Goal,
    /// It holds other things together.
    Group,
    #[default]
    Work,
    /// A small part of some work.
    Step,
}

/// An item as it is in the service.
#[derive(Clone, Debug, Default)]
pub struct Remote {
    pub id: String,
    /// Its address, which never changes.
    pub url: String,
    pub sort: Sort,
    pub title: String,
    pub text: String,
    pub points: Vec<(bool, String)>,
    /// `None` if it was cancelled or deleted.
    pub state: Option<State>,
    pub who: Option<String>,
    pub due: Option<NaiveDate>,
    pub parent: Option<String>,
    pub after: Vec<String>,
    /// Only the title, the state and the date are certain.
    pub partial: bool,
}

/// An item as it will be on the board. What it points at still has the names of the service.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Fresh {
    pub id: String,
    pub item: Item,
    pub parent: Option<String>,
    pub after: Vec<String>,
    pub gone: bool,
    /// Only the title, the state and the date are certain.
    pub partial: bool,
    /// Also for what is not a task, and so has no state of its own on the board.
    pub done: bool,
}

/// Fit any plan into milestones, epics and tasks.
///
/// - What holds other things together becomes an epic, or a milestone if there are such things inside it.
///   Anything deeper than that becomes an epic of the same milestone.
/// - Small steps of some work become its points under "Done when".
pub fn arrange(found: Vec<Remote>) -> Vec<Fresh> {
    let mut at: HashMap<&str, usize> = HashMap::new();
    for (i, one) in found.iter().enumerate() {
        at.entry(&one.id).or_insert(i);
    }
    // Everything above an item, from the nearest to the farthest.
    let above = |i: usize| {
        let mut out: Vec<usize> = Vec::new();
        let mut next = i;
        while let Some(parent) = found[next].parent.as_deref().and_then(|p| at.get(p)).copied().filter(|p| *p != i && !out.contains(p)) {
            out.push(parent);
            next = parent;
        }
        out
    };
    let holds = |i: usize| matches!(found[i].sort, Sort::Goal | Sort::Group);
    let groups = |i: usize| above(i).into_iter().filter(|p| holds(*p)).collect::<Vec<_>>();
    let levels = !found.iter().any(|f| f.sort == Sort::Goal) && (0..found.len()).any(|i| holds(i) && !groups(i).is_empty());
    // A step goes to the work above it.
    let work: Vec<Option<usize>> = (0..found.len()).map(|i| if found[i].sort == Sort::Step { above(i).into_iter().rfind(|p| matches!(found[*p].sort, Sort::Work | Sort::Step)) } else { None }).collect();

    let mut out: Vec<Fresh> = Vec::new();
    for (i, one) in found.iter().enumerate() {
        if at.get(one.id.as_str()) != Some(&i) || work[i].is_some() {
            continue;
        }
        let groups = groups(i);
        let (kind, parent) = match one.sort {
            Sort::Milestone | Sort::Goal => (Kind::Milestone, None),
            Sort::Group if levels && groups.is_empty() => (Kind::Milestone, None),
            Sort::Group => (Kind::Epic, groups.last()),
            Sort::Work | Sort::Step => (Kind::Task, groups.first()),
        };
        let mut points = one.points.clone();
        points.extend((0..found.len()).filter(|s| work[*s] == Some(i)).filter_map(|s| Some((found[s].state? == State::Done, found[s].title.clone()))));
        let mut after: Vec<String> = Vec::new();
        for other in one.after.iter().filter_map(|a| at.get(a.as_str())) {
            let other = work[*other].unwrap_or(*other);
            if other != i && kind == Kind::Task && !after.contains(&found[other].id) {
                after.push(found[other].id.clone());
            }
        }
        let task = kind == Kind::Task;
        let title = one_line(&one.title);
        let item = Item {
            kind,
            title: if title.is_empty() { "Untitled".into() } else { title },
            state: one.state.filter(|_| task).unwrap_or_default(),
            who: one.who.as_deref().map(one_line).filter(|w| task && !w.is_empty()),
            due: one.due.filter(|_| kind != Kind::Epic),
            text: one.text.trim().to_owned(),
            points: points.into_iter().map(|(done, p)| (done, one_line(&p))).filter(|p| task && !p.1.is_empty()).collect(),
            from: Some(one.url.clone()),
            ..Default::default()
        };
        out.push(Fresh { id: one.id.clone(), item, parent: parent.map(|p| found[*p].id.clone()), after, gone: one.state.is_none(), partial: one.partial, done: one.state == Some(State::Done) });
    }
    out
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What is new for this board. What holds things together comes along if it is open, or if any of them do.
fn new_for(board: &Board, all: &[Fresh], source: &Source) -> Vec<usize> {
    let known: HashSet<&str> = board.items.iter().filter_map(|i| i.from.as_deref()).collect();
    let out = |f: &Fresh| f.gone || source.left_out.contains(&f.id);
    let by_id: HashMap<&str, &Fresh> = all.iter().map(|f| (f.id.as_str(), f)).collect();
    let mut wanted: HashSet<&str> = HashSet::new();
    for one in all.iter().filter(|f| !out(f) && (f.item.kind == Kind::Task || !f.done)) {
        let mut next = Some(one);
        while let Some(here) = next.filter(|n| wanted.insert(&n.id)) {
            next = here.parent.as_deref().and_then(|p| by_id.get(p)).copied();
        }
    }
    let offered = |f: &Fresh| !out(f) && wanted.contains(f.id.as_str()) && !known.contains(f.item.from.as_deref().unwrap_or_default());
    all.iter().enumerate().filter(|(_, f)| offered(f)).map(|(i, _)| i).collect()
}

// ---- On the board

/// A short mark for each part of an item, so that a change there can be told from a change here.
pub fn marks(item: &Item) -> Vec<String> {
    let mut after = item.after.clone();
    after.sort();
    let points: String = item.points.iter().map(|(done, text)| format!("{done}{text}\n")).collect();
    let due = item.due.map(|d| d.to_string());
    let parts = [&item.title, &item.text, item.state.name(), item.who.as_deref().unwrap_or(""), due.as_deref().unwrap_or(""), item.part_of.as_deref().unwrap_or(""), &after.join(","), &points];
    parts.iter().map(|p| mark(p)).collect()
}

fn mark(text: &str) -> String {
    format!("{:x}", md5::compute(text))[..6].to_owned()
}

/// The places in the list of marks.
const TITLE: usize = 0;
const STATE: usize = 2;
const DUE: usize = 4;

const GONE: &str = "gone";
/// Stands after the mark of a state, if the service has nothing like a review and was told that work goes on.
const NO_REVIEW: char = '*';

/// Take over what has changed there since the last look. What was changed only here stays as it is.
/// Returns whether anybody can see a difference.
fn merge(now: &mut Item, new: &Item, partial: bool, service: Service) -> bool {
    let name = service.name();
    let before = now.clone();
    let there = marks(new);
    let here = marks(now);
    let last: Vec<String> = now.seen.split_whitespace().map(|m| m.trim_end_matches(NO_REVIEW).to_owned()).collect();
    let no_review = now.seen.contains(NO_REVIEW);
    let certain = |i: usize| !partial || matches!(i, TITLE | STATE | DUE);
    // Without a last look, everything counts as changed there.
    let changed = |i: usize| certain(i) && last.get(i) != Some(&there[i]) && here[i] != there[i];
    let also_here = |i: usize| last.len() == there.len() && last[i] != here[i];
    let mut notes: Vec<String> = Vec::new();
    if changed(0) {
        if also_here(0) {
            notes.push(format!("The title was “{}”.", now.title));
        }
        now.title = new.title.clone();
    }
    if changed(1) {
        if also_here(1) {
            notes.push("The description has changed there too. This one was kept.".into());
        } else {
            now.text = new.text.clone();
        }
    }
    // An agent may be finished here while the work still counts as going on there.
    if changed(2) && !(also_here(2) && now.state == State::Review && new.state == State::Doing) {
        notes.push(format!("{} there. It was {} here.", new.state.name(), now.state.name()));
        now.state = new.state;
    }
    if changed(3) {
        let who = |i: &Item| i.who.clone().unwrap_or_else(|| "nobody".into());
        notes.push(format!("It belongs to {} there. It was {} here.", who(new), who(now)));
        now.who = new.who.clone();
    }
    if changed(4) {
        if also_here(4) {
            notes.push(now.due.map_or("It had no due date here.".into(), |d| d.format("It was due %b %-d, %Y here.").to_string()));
        }
        now.due = new.due;
    }
    if changed(5) {
        now.part_of = new.part_of.clone();
    }
    if changed(6) {
        now.after = new.after.clone();
    }
    if changed(7) {
        now.points = if also_here(7) { both(&now.points, &new.points) } else { new.points.clone() };
    }
    let mut seen: Vec<String> = (0..there.len()).map(|i| if certain(i) { &there[i] } else { last.get(i).unwrap_or(&here[i]) }.clone()).collect();
    if no_review && last.get(STATE) == Some(&there[STATE]) {
        seen[STATE].push(NO_REVIEW);
    }
    now.seen = seen.join(" ");
    if !notes.is_empty() {
        now.note(name, &notes.join("\n"));
    }
    now.title != before.title || Item { seen: String::new(), ..now.clone() } != Item { seen: String::new(), ..before }
}

/// All points from both sides. What is done on one of them is done.
fn both(here: &[(bool, String)], there: &[(bool, String)]) -> Vec<(bool, String)> {
    let done = |list: &[(bool, String)], text: &str| list.iter().any(|p| p.0 && p.1 == text);
    let mut out: Vec<(bool, String)> = there.iter().map(|(d, t)| (*d || done(here, t), t.clone())).collect();
    out.extend(here.iter().filter(|p| !there.iter().any(|o| o.1 == p.1)).cloned());
    out
}

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub added: usize,
    /// The keys of what has changed.
    pub changed: Vec<String>,
    /// What does not exist there any more.
    pub gone: Vec<String>,
}

/// Put everything on the board that is new, and bring up to date what is there already.
pub fn bring(root: &str, project: &str, source: &Source, all: &[Fresh]) -> Result<Outcome, String> {
    let mut out = Outcome::default();
    // Someone else may take the same numbers at the same time.
    for _ in 0..20 {
        if bring_once(root, project, source, all, &mut out)? {
            return Ok(out);
        }
    }
    Err("Others keep adding to this board. Try again.".into())
}

fn bring_once(root: &str, project: &str, source: &Source, all: &[Fresh], out: &mut Outcome) -> Result<bool, String> {
    let board = Board::load(root, &Board::default());
    let letters = board.letters(project);
    let by_address: HashMap<&str, &Item> = board.items.iter().filter_map(|i| Some((i.from.as_deref()?, i))).collect();
    let mut keys: HashMap<&str, (String, Kind)> = HashMap::new();
    let mut known: Vec<(&Fresh, &Item)> = Vec::new();
    for one in all {
        if let Some(item) = one.item.from.as_deref().and_then(|f| by_address.get(f)) {
            keys.insert(&one.id, (item.key.clone(), item.kind));
            known.push((one, item));
        }
    }
    // All names first, as the items point at each other.
    let mut new: Vec<&Fresh> = new_for(&board, all, source).into_iter().map(|i| &all[i]).collect();
    new.sort_by_key(|f| f.item.kind);
    let mut number = board::next_number(root)?;
    for one in &new {
        keys.insert(&one.id, (format!("{letters}-{number}"), one.item.kind));
        number += 1;
    }
    let by_id: HashMap<&str, &Fresh> = all.iter().map(|f| (f.id.as_str(), f)).collect();
    // What something belongs to. If that is not on the board, the next one above it counts.
    let place = |one: &Fresh, kind: Kind| {
        let mut next = one.parent.as_deref();
        for _ in 0..50 {
            match next.and_then(|n| keys.get(n)) {
                Some((key, parent)) if Board::fits(kind, *parent) => return Some(key.clone()),
                _ => next = by_id.get(next?)?.parent.as_deref(),
            }
        }
        None
    };
    let settled = |one: &Fresh, kind: Kind| {
        let after = one.after.iter().filter_map(|a| keys.get(a.as_str())).map(|k| k.0.clone()).collect();
        Item { part_of: place(one, kind), after, ..one.item.clone() }
    };
    let mut order: HashMap<Kind, f64> = Kind::ALL.into_iter().map(|k| (k, board.last(k))).collect();
    for one in new {
        let mut item = settled(one, one.item.kind);
        item.seen = marks(&item).join(" ");
        item.order = order[&item.kind];
        if !board::put(root, &keys[one.id.as_str()].0, &item)? {
            return Ok(false);
        }
        *order.entry(item.kind).or_default() += 1.0;
        out.added += 1;
    }
    for (one, item) in known {
        let new = settled(one, item.kind);
        let update = |now: &mut Item| {
            if !one.gone {
                return merge(now, &new, one.partial, source.service);
            }
            let news = now.seen != GONE;
            if news {
                now.seen = GONE.into();
                now.note(source.service.name(), "It was cancelled or deleted there.");
            }
            news
        };
        // Most have not changed, and their files can stay closed.
        let mut trial = item.clone();
        update(&mut trial);
        if trial == *item {
            continue;
        }
        let mut different = false;
        board::change(root, &item.key, |now| {
            different = update(now);
            Ok(())
        })?;
        if different {
            if one.gone { &mut out.gone } else { &mut out.changed }.push(item.key.clone());
        }
    }
    Ok(true)
}

// ---- Back to where it comes from

/// What should be different there. Only these three are sent, as the rest would lose something on the way.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Edit {
    pub title: Option<String>,
    pub state: Option<State>,
    pub due: Option<Option<NaiveDate>>,
}

/// How an item is there at this moment.
pub struct Now {
    pub title: String,
    pub state: Option<State>,
    pub due: Option<NaiveDate>,
}

impl Now {
    /// Whether what is about to change still is what it was at the last look.
    pub fn check(self, seen: &str, edit: &Edit) -> Result<(), Fault> {
        let last: Vec<&str> = seen.split_whitespace().map(|m| m.trim_end_matches(NO_REVIEW)).collect();
        let there = marks(&Item { title: one_line(&self.title), state: self.state.unwrap_or_default(), due: self.due, ..Default::default() });
        let touched = [(TITLE, edit.title.is_some()), (STATE, edit.state.is_some()), (DUE, edit.due.is_some())];
        let same = touched.iter().all(|(i, touched)| !touched || last.get(*i) == Some(&there[*i].as_str()));
        if same && self.state.is_some() { Ok(()) } else { Err(Fault::Changed) }
    }
}

/// The first state that means this. Where nothing waits for a review, work simply goes on.
pub fn target<T>(all: &[(T, Option<State>)], wanted: State) -> Option<(&T, State)> {
    let find = |state: State| all.iter().find(|a| a.1 == Some(state)).map(|a| (&a.0, state));
    find(wanted).or_else(|| find(State::Doing).filter(|_| wanted == State::Review))
}

/// Something that is different here, for the user to send or not.
#[derive(Clone, PartialEq, Debug)]
pub struct Change {
    pub key: String,
    pub title: String,
    pub service: Service,
    /// Where it is there. A new task has no address yet.
    pub url: Option<String>,
    pub seen: String,
    pub edit: Edit,
    /// The same in words.
    pub says: String,
    /// All of a new task, as the user sees it when they decide. Whatever changes later does not go along.
    pub new: Option<Box<Item>>,
}

impl Change {
    /// Every word of it that leaves this computer.
    pub fn words(&self) -> String {
        match &self.new {
            Some(item) => {
                let points: String = item.points.iter().map(|p| format!("{}\n", p.1)).collect();
                format!("{}\n{}\n{points}", item.title, item.text)
            }
            None => format!("{}\n{}", self.edit.title.as_deref().unwrap_or_default(), self.says).trim_start().to_owned(),
        }
    }
}

/// A server as people write it.
pub fn host(server: &str) -> &str {
    server.split_once("://").map_or(server, |s| s.1)
}

/// What the service calls the item at this address.
pub fn id_of(url: &str) -> Option<&str> {
    url.rsplit(['/', '#']).next().filter(|id| !id.is_empty())
}

/// Bring one board up to date with one of its plans.
pub fn update(root: &str, project: &str, access: &Access, source: &Source) -> Result<Outcome, Fault> {
    let board = Board::load(root, &Board::default());
    let known: Vec<String> = board.items.iter().filter_map(|i| i.from.clone()).filter(|f| source.has(f)).collect();
    let all = access.pull(&source.id, source.everything, &known)?;
    bring(root, project, source, &all).map_err(Fault::Other)
}

/// Everything that is different here.
pub fn waiting(board: &Board) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    // New tasks can only go to one place.
    let place = board.sources.iter().find(|s| s.service != Service::Tdx);
    for item in &board.items {
        let new = |service: Service, url: Option<&String>, edit: Edit, says: String| Change { key: item.key.clone(), title: item.title.clone(), service, url: url.cloned(), seen: item.seen.clone(), edit, says, new: url.is_none().then(|| Box::new(item.clone())) };
        let Some(url) = &item.from else {
            if let Some(place) = place.filter(|_| item.kind == Kind::Task && item.state != State::Done) {
                out.push(new(place.service, None, Edit::default(), "New task".into()));
            }
            continue;
        };
        let last: Vec<&str> = item.seen.split_whitespace().collect();
        let here = marks(item);
        let Some(service) = Service::of(url).filter(|_| last.len() == here.len() && !wrike::is_folder(url)) else { continue };
        // Without its plan, the board goes its own way.
        if !board.sources.iter().any(|s| s.has(url)) {
            continue;
        }
        let mut edit = Edit::default();
        let mut says: Vec<String> = Vec::new();
        if item.kind == Kind::Task && last[STATE] != here[STATE] && !(last[STATE].ends_with(NO_REVIEW) && item.state == State::Review) {
            edit.state = Some(item.state);
            let before = State::ALL.into_iter().find(|s| mark(s.name()) == last[STATE].trim_end_matches(NO_REVIEW));
            says.push(before.map_or(item.state.name().to_owned(), |b| format!("{} → {}", b.name(), item.state.name())));
        }
        if last[TITLE] != here[TITLE] {
            edit.title = Some(item.title.clone());
            says.push("New title".into());
        }
        // A plan in TeamDynamix cannot do without a date.
        if last[DUE] != here[DUE] && item.kind != Kind::Epic && (item.due.is_some() || service != Service::Tdx) {
            edit.due = Some(item.due);
            says.push(item.due.map_or("No due date".into(), |d| d.format("Due %b %-d, %Y").to_string()));
        }
        if !says.is_empty() {
            out.push(new(service, Some(url), edit, says.join("  ·  ")));
        }
    }
    out
}

/// Send one change, and remember what the service has now. `me` is for the log.
pub fn send(root: &str, access: &Access, change: &Change, me: &str) -> Result<(), String> {
    let service = change.service;
    let said = |fault: Fault| fault.text(service);
    if let Some(url) = &change.url {
        let counts = access.send(url, &change.seen, &change.edit).map_err(said)?;
        return board::change(root, &change.key, |item| {
            let mut seen: Vec<String> = item.seen.split_whitespace().map(str::to_owned).collect();
            if seen.len() == marks(item).len() {
                if let Some(title) = &change.edit.title {
                    seen[TITLE] = mark(title);
                }
                if let (Some(wanted), Some(counts)) = (change.edit.state, counts) {
                    seen[STATE] = mark(counts.name());
                    if counts != wanted {
                        seen[STATE].push(NO_REVIEW);
                    }
                }
                if let Some(due) = change.edit.due {
                    seen[DUE] = mark(&due.map(|d| d.to_string()).unwrap_or_default());
                }
                item.seen = seen.join(" ");
            }
            item.note(me, &format!("Sent to {}: {}", service.name(), change.says));
            Ok(())
        })
        .map(drop);
    }
    let board = Board::load(root, &Board::default());
    let place = board.sources.iter().find(|s| s.service == service && s.server == access.server).ok_or("This board does not belong to a plan there.")?;
    let item = change.new.as_ref().filter(|_| board.get(&change.key).is_some_and(|i| i.from.is_none())).ok_or(format!("{} is not new any more.", change.key))?;
    let parent = board.above(item).into_iter().filter_map(|p| p.from.as_deref()).find(|f| Service::of(f) == Some(service));
    let url = access.create(&place.id, item, parent).map_err(said)?;
    let made = Item { state: State::ToDo, ..(**item).clone() };
    board::change(root, &change.key, |item| {
        item.from = Some(url.clone());
        item.seen = marks(&made).join(" ");
        item.note(me, &format!("Added to {}", service.name()));
        Ok(())
    })?;
    // It starts in the first state there, and may be further here.
    if item.state == State::ToDo {
        return Ok(());
    }
    let board = Board::load(root, &Board::default());
    let rest = waiting(&board).into_iter().find(|c| c.key == change.key && c.url.is_some());
    rest.map_or(Ok(()), |rest| send(root, access, &rest, me))
}

// ---- Where a board comes from

/// A plan that belongs to this board.
#[derive(Clone, PartialEq, Debug)]
pub struct Source {
    pub service: Service,
    pub server: String,
    pub id: String,
    pub name: String,
    /// Everything that was ever finished comes along.
    pub everything: bool,
    /// What the user did not want.
    pub left_out: Vec<String>,
}

impl Source {
    pub fn is(&self, other: &Self) -> bool {
        (self.service, &self.server, &self.id) == (other.service, &other.server, &other.id)
    }

    /// Whether the item at this address can belong to it.
    pub fn has(&self, url: &str) -> bool {
        Service::of(url) == Some(self.service) && (self.service == Service::Wrike || url.starts_with(&format!("{}/", self.server)))
    }

    fn print(&self) -> String {
        let clean = |text: &str| one_line(text).replace('`', "'");
        let more = if self.everything { ", with all finished work" } else { "" };
        let mut out = format!("- {} at {}: {} `{}`{more}\n", self.service.name(), self.server, clean(&self.name), clean(&self.id));
        if !self.left_out.is_empty() {
            out += &format!("  - Not on this board: {}\n", self.left_out.join(", "));
        }
        out
    }

    fn parse(line: &str) -> Option<Self> {
        let line = line.strip_prefix("- ")?;
        let service = Service::ALL.into_iter().find(|s| line.starts_with(s.name()))?;
        let (server, rest) = line[service.name().len()..].strip_prefix(" at ")?.split_once(": ")?;
        let (rest, more) = rest.rsplit_once('`')?;
        let (name, id) = rest.rsplit_once('`')?;
        web::Address::new(server)?;
        let text = |t: &str| t.trim().to_owned();
        Some(Self { service, server: text(server), id: text(id), name: text(name), everything: more.contains("with all finished work"), left_out: Vec::new() })
    }
}

/// The page that says where the board comes from. It lies beside the items, for everybody who works with them.
pub const PAGE: &str = "sources.md";

fn page_of(root: &str) -> String {
    Machine::Local.join(&Machine::Local.join(root, board::FOLDER), PAGE)
}

pub fn sources(root: &str) -> Vec<Source> {
    parse_page(&fs::read_to_string(page_of(root)).unwrap_or_default())
}

fn parse_page(text: &str) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    for line in text.lines() {
        if let Some(list) = line.trim_start().strip_prefix("- Not on this board: ") {
            if let Some(last) = out.last_mut() {
                last.left_out = list.split(',').map(|i| i.trim().to_owned()).filter(|i| !i.is_empty()).collect();
            }
        } else {
            out.extend(Source::parse(line));
        }
    }
    out
}

fn print_page(sources: &[Source]) -> String {
    let list: String = sources.iter().map(Source::print).collect();
    format!("# Where this board comes from\n\nChevron keeps this board in step with these plans. Changes made here go there only when someone sends them.\n\n{list}")
}

/// Change the page. Someone else in the team may do so at the same time.
pub fn change_sources(root: &str, act: impl Fn(&mut Vec<Source>)) -> Result<(), String> {
    let path = page_of(root);
    for _ in 0..40 {
        let (old, expect) = match Machine::Local.read(&path) {
            Ok((bytes, stamp)) => (parse_page(&String::from_utf8_lossy(&bytes)), Expect::Version(stamp)),
            Err(_) => (Vec::new(), Expect::New),
        };
        let mut all = old.clone();
        act(&mut all);
        if all == old {
            return Ok(());
        }
        board::make_folder(root)?;
        match Machine::Local.write(&path, print_page(&all).as_bytes(), &expect) {
            Ok(_) => return Ok(()),
            Err(WriteFault::Changed | WriteFault::Exists) => {}
            Err(WriteFault::Other(e)) => return Err(e),
        }
    }
    Err(format!("{PAGE} could not be changed, because others keep changing it."))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    fn remote(id: &str, sort: Sort, parent: &str) -> Remote {
        Remote { id: id.into(), url: format!("https://dev.azure.com/x/p/_workitems/edit/{id}"), sort, title: format!("Title {id}"), state: Some(State::ToDo), parent: Some(parent.to_owned()).filter(|p| !p.is_empty()), ..Default::default() }
    }

    fn shape(all: &[Fresh]) -> Vec<(&str, Kind, Option<&str>)> {
        all.iter().map(|f| (f.id.as_str(), f.item.kind, f.parent.as_deref())).collect()
    }

    #[test]
    fn any_plan_fits_into_milestones_epics_and_tasks() {
        // Two levels of groups and one deeper, a step with a step, and a circle.
        let mut found = vec![
            remote("1", Sort::Group, ""),
            remote("2", Sort::Group, "1"),
            remote("3", Sort::Group, "2"),
            remote("4", Sort::Work, "3"),
            remote("5", Sort::Step, "4"),
            remote("6", Sort::Step, "5"),
            remote("7", Sort::Step, "1"),
            remote("8", Sort::Work, "4"),
            remote("9", Sort::Milestone, "1"),
            remote("a", Sort::Group, "b"),
            remote("b", Sort::Group, "a"),
            remote("4", Sort::Work, "1"),
            remote("c", Sort::Work, "elsewhere"),
        ];
        found[4].state = Some(State::Done);
        found[7].after = vec!["5".into(), "6".into(), "8".into(), "nowhere".into()];
        let all = arrange(found);
        assert_eq!(shape(&all), [
            ("1", Kind::Milestone, None),
            ("2", Kind::Epic, Some("1")),
            ("3", Kind::Epic, Some("1")),
            ("4", Kind::Task, Some("3")),
            ("7", Kind::Task, Some("1")),
            ("8", Kind::Task, Some("3")),
            ("9", Kind::Milestone, None),
            ("a", Kind::Epic, Some("b")),
            ("b", Kind::Epic, Some("a")),
            ("c", Kind::Task, None),
        ]);
        assert_eq!(all[3].item.points, [(true, "Title 5".into()), (false, "Title 6".into())]);
        assert_eq!(all[5].after, ["4"], "a step stands for the work it belongs to");
        // With a single level there are only epics, and goals are always milestones.
        assert_eq!(shape(&arrange(vec![remote("1", Sort::Group, ""), remote("2", Sort::Work, "1")])), [("1", Kind::Epic, None), ("2", Kind::Task, Some("1"))]);
        assert_eq!(shape(&arrange(vec![remote("1", Sort::Goal, ""), remote("2", Sort::Group, "1"), remote("3", Sort::Group, "")])), [("1", Kind::Milestone, None), ("2", Kind::Epic, Some("1")), ("3", Kind::Epic, None)]);
    }

    fn source() -> Source {
        Source { service: Service::Azure, server: "https://dev.azure.com/x".into(), id: "p".into(), name: "Flu".into(), everything: false, left_out: Vec::new() }
    }

    #[test]
    fn what_is_not_wanted_stays_away() {
        let mut found = vec![remote("1", Sort::Group, ""), remote("2", Sort::Work, "1"), remote("3", Sort::Group, ""), remote("4", Sort::Work, "3"), remote("5", Sort::Group, ""), remote("6", Sort::Work, ""), remote("7", Sort::Group, "")];
        // Finished with something in it, cancelled, and finished without anything in it.
        for (i, state) in [(2, Some(State::Done)), (5, None), (6, Some(State::Done))] {
            found[i].state = state;
        }
        let all = arrange(found);
        let offered = |source: &Source| new_for(&Board::default(), &all, source).into_iter().map(|i| all[i].id.clone()).collect::<Vec<_>>();
        assert_eq!(offered(&source()), ["1", "2", "3", "4", "5"]);
        assert_eq!(offered(&Source { left_out: vec!["2".into(), "4".into(), "5".into()], ..source() }), ["1"]);
    }

    #[test]
    fn a_second_look_brings_only_what_changed_there() {
        let dir = TempDir::new();
        let root = dir.0.to_string_lossy().into_owned();
        let load = || Board::load(&root, &Board::default());
        let mut found = vec![remote("1", Sort::Group, ""), remote("2", Sort::Work, "1"), remote("3", Sort::Work, "1"), remote("4", Sort::Work, "1")];
        found[1].points = vec![(false, "a".into()), (false, "b".into())];
        found[2].after = vec!["2".into(), "4".into()];
        let from = Source { left_out: vec!["4".into()], ..source() };
        let go = |found: &[Remote]| bring(&root, "Flu Watch", &from, &arrange(found.to_vec())).unwrap();
        assert_eq!(go(&found), Outcome { added: 3, ..Default::default() });
        let board = load();
        let three = board.get("FW-3").unwrap();
        assert_eq!((three.part_of.as_deref(), &three.after[..], three.from.as_deref()), (Some("FW-1"), &["FW-2".to_owned()][..], Some("https://dev.azure.com/x/p/_workitems/edit/3")));
        assert_eq!(go(&found), Outcome::default(), "nothing has changed");
        assert_eq!(Board::load(&root, &board).items, board.items, "and nothing is written");
        assert!(waiting(&board).is_empty());

        // An agent works here, while others go on there.
        board::take(&root, "FW-2", "Claude Code", &[]).unwrap();
        board::report(&root, "FW-2", "Claude Code", "Ready", &[1], Some(State::Review)).unwrap();
        board::change(&root, "FW-3", |i| { (i.title, i.text) = ("Mine".into(), "My text".into()); Ok(()) }).unwrap();
        found[1].title = "Better title".into();
        found[1].state = Some(State::Doing);
        found[1].points.push((false, "c".into()));
        found[2].title = "Theirs".into();
        found[2].text = "Their text".into();
        found[2].due = NaiveDate::from_ymd_opt(2027, 1, 31);
        found[2].state = Some(State::Done);
        assert_eq!(go(&found).changed, ["FW-2", "FW-3"]);
        let board = load();
        let two = board.get("FW-2").unwrap();
        assert_eq!((two.title.as_str(), two.state, two.who.as_deref()), ("Better title", State::Review, Some("Claude Code")), "the agent's work is not undone");
        assert_eq!(two.points, [(true, "a".into()), (false, "b".into()), (false, "c".into())]);
        let three = board.get("FW-3").unwrap();
        assert_eq!((three.title.as_str(), three.text.as_str(), three.state), ("Theirs", "My text", State::Done));
        assert_eq!(three.due.unwrap().to_string(), "2027-01-31");
        let log = three.log.last().unwrap();
        assert!(log.contains("Azure DevOps: The title was “Mine”.") && log.contains("This one was kept.") && log.contains("Done there."), "{log}");
        assert_eq!(go(&found), Outcome::default());

        // Only half of it is known this time.
        found[2] = Remote { partial: true, title: "Again".into(), text: String::new(), who: None, ..found[2].clone() };
        assert_eq!(go(&found).changed, ["FW-3"]);
        assert_eq!((load().get("FW-3").unwrap().title.as_str(), load().get("FW-3").unwrap().text.as_str()), ("Again", "My text"));

        // Deleted there: it stays here, with a word about it, once.
        found[1].state = None;
        assert_eq!(go(&found).gone, ["FW-2"]);
        assert_eq!(go(&found), Outcome::default());
        assert!(load().get("FW-2").unwrap().log.last().unwrap().contains("cancelled or deleted"));
    }

    #[test]
    fn what_is_different_here_can_be_sent() {
        use crate::web::tests::pretend;
        let (url, _) = pretend(azure::tests::company());
        let dir = TempDir::new();
        let root = dir.0.to_string_lossy().into_owned();
        let load = || Board::load(&root, &Board::default());
        let access = Access::open(Service::Azure, &format!("{url}/x"), "right").unwrap();
        let from = Source { server: access.server.clone(), id: "p-1|team|Data Team".into(), ..source() };
        change_sources(&root, |all| all.push(from.clone())).unwrap();
        let go = || {
            let known: Vec<String> = load().items.iter().filter_map(|i| i.from.clone()).collect();
            bring(&root, "Flu Watch", &from, &access.pull(&from.id, false, &known).unwrap()).unwrap()
        };
        assert_eq!(go().added, 4);
        let titles = |board: &Board| board.items.iter().map(|i| i.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&load()), ["Flu report", "Data", "Plot every week", "Load the visits"]);
        // The user moves two tasks, and writes a new one that is being worked on already.
        board::change(&root, "FW-3", |i| { i.state = State::Done; Ok(()) }).unwrap();
        board::change(&root, "FW-4", |i| { (i.state, i.title) = (State::Review, "Load every visit".into()); Ok(()) }).unwrap();
        board::add(&root, "FW", &Item { title: "Draw a map".into(), state: State::Doing, part_of: Some("FW-2".into()), ..Default::default() }).unwrap();
        let all = waiting(&load());
        assert_eq!(all.iter().map(|c| (c.key.as_str(), c.says.as_str(), c.url.is_some())).collect::<Vec<_>>(), [("FW-3", "Review → Done", true), ("FW-4", "Doing → Review  ·  New title", true), ("FW-5", "New task", false)]);
        for change in &all {
            send(&root, &access, change, "Ana").unwrap();
        }
        assert!(waiting(&load()).is_empty(), "{:?}", waiting(&load()));
        assert_eq!(go(), Outcome::default(), "both sides are the same now");
        let five = load().get("FW-5").unwrap().clone();
        assert!(five.from.unwrap().ends_with("/_workitems/edit/109") && five.log[0].contains("Ana: Added to Azure DevOps") && five.log[1].contains("To Do → Doing"), "{:?}", five.log);
        // The same change again is one from before.
        assert!(send(&root, &access, &all[0], "Ana").unwrap_err().contains("since the last update"));
        assert!(send(&root, &access, &all[2], "Ana").unwrap_err().contains("not new any more"));
    }

    #[test]
    fn a_review_that_the_service_does_not_know_is_not_sent_again() {
        let mut item = Item { key: "FW-1".into(), title: "a".into(), state: State::Doing, from: Some("https://x.example.org/TDWebApi/api/projects/1/plans/2/tasks/3".into()), ..Default::default() };
        let there = item.clone();
        item.seen = marks(&item).join(" ");
        item.seen = item.seen.replace(&mark("Doing"), &format!("{}{NO_REVIEW}", mark("Doing")));
        item.state = State::Review;
        let board = |item: &Item| { let mut board = Board::default(); board.items.push(item.clone()); board.sources.push(Source { service: Service::Tdx, server: "https://x.example.org/TDWebApi".into(), ..source() }); board };
        assert!(waiting(&board(&item)).is_empty());
        assert!(!merge(&mut item, &there, false, Service::Tdx) && item.state == State::Review && waiting(&board(&item)).is_empty());
        item.state = State::Done;
        assert_eq!(waiting(&board(&item))[0].says, "Doing → Done");
        item.state = State::Review;
        assert!(merge(&mut item, &Item { state: State::Done, ..there }, false, Service::Tdx) && item.state == State::Done && !item.seen.contains(NO_REVIEW));
    }

    #[test]
    fn a_board_knows_where_it_comes_from() {
        let dir = TempDir::new();
        let root = dir.0.to_string_lossy().into_owned();
        assert!(sources(&root).is_empty());
        let one = Source { left_out: vec!["12".into(), "15".into()], ..source() };
        let two = Source { service: Service::Wrike, server: "https://www.wrike.com".into(), id: "IEAA:1".into(), name: "A `b`: c".into(), everything: true, left_out: vec![] };
        change_sources(&root, |all| all.extend([one.clone(), two.clone()])).unwrap();
        assert_eq!(sources(&root), [one.clone(), Source { name: "A 'b': c".into(), ..two }]);
        change_sources(&root, |all| all.retain(|s| !s.is(&one))).unwrap();
        assert_eq!(sources(&root).len(), 1);
        assert!(Source::parse("- Azure DevOps at nowhere: x `y`").is_none() && Source::parse("- Something else").is_none());
    }

    #[test]
    fn days_and_names_of_states_are_understood() {
        let read = |text: &str| day(&Value::from(text)).map(|d| d.to_string());
        assert_eq!(read("2027-01-31").as_deref(), Some("2027-01-31"));
        assert_eq!(read("2027-01-31T00:00:00Z").as_deref(), Some("2027-01-31"));
        assert_eq!(read("2027-01-31T17:00:00").as_deref(), Some("2027-01-31"));
        let noon = Local::now().date_naive().and_hms_opt(12, 0, 0).unwrap().and_local_timezone(Local).unwrap();
        assert_eq!(day(&Value::from(noon.to_rfc3339())), Some(noon.date_naive()));
        assert_eq!((read("0001-01-01T00:00:00Z"), read("soon"), day(&Value::Null)), (None, None, None));
        for (name, state) in [("In Review", Some(State::Review)), ("DONE", Some(State::Done)), ("In Progress", Some(State::Doing)), ("Backlog", Some(State::ToDo)), ("Purple", None)] {
            assert_eq!(state_by_name(name), state, "{name}");
        }
        assert_eq!((escape("Flu Watch/ü"), unescape("Flu%20Watch%2F%C3%BC%")), ("Flu%20Watch%2F%C3%BC".into(), "Flu Watch/ü%".into()));
    }

    #[test]
    fn only_pages_of_the_services_can_be_opened() {
        assert!(page("https://dev.azure.com/x/p/_workitems/edit/3").is_some() && page("https://www.wrike.com/open.htm?id=1#IEAA").is_some());
        for wrong in ["https://evil.example.org/open.htm?id=1#IEAA", "http://dev.azure.com/x/p/_workitems/edit/3", "file:///c:/x/_workitems/edit/3", "https://x.teamdynamix.com/TDWebApi/api/projects/1/plans/2/tasks/3", "x"] {
            assert_eq!(page(wrong), None, "{wrong}");
        }
    }
}
