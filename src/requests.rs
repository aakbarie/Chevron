//! Requests from people with a problem: what they asked for, what was drafted from it, and what a business owner decided.
//!
//! Which questions there are, how requirements are drafted and who may approve them is up to the organization. All of
//! that is written in R, in a folder of its own, and `assets/run/chevron_requests.R` does what is asked for by those
//! rules. Chevron reads the files with the requests by itself, but only the rules ever write them. So the app for the
//! browser and this page can work with the same requests.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::{App, Dialog, Event};
use crate::board::Item;
use crate::checks::is_key;
use crate::delivery::{self, Papers};
use crate::explorer::name_of;
use crate::handover;
use crate::machine::hidden;
use crate::memory::same_path;
use crate::session::{self, Language};

const PAUSE: Duration = Duration::from_millis(1200);
/// How long typing goes on before it is written down.
const CALM: Duration = Duration::from_millis(1500);
/// What the rules call the moment when a request became a plan on a board.
pub const PLACED: &str = "put on a board";

// ---- What a request says

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Status {
    #[default]
    Submitted,
    Drafting,
    /// Someone has to decide.
    Drafted,
    Approved,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    #[default]
    Pending,
    Confirmed,
    Rejected,
}

impl Decision {
    pub const ALL: [Self; 3] = [Self::Pending, Self::Confirmed, Self::Rejected];

    fn of(text: &str) -> Self {
        match text {
            "confirmed" => Self::Confirmed,
            "rejected" => Self::Rejected,
            _ => Self::Pending,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Requirement {
    /// Such as `REQ-003`.
    pub id: String,
    pub statement: String,
    /// What it said before the business owner changed it.
    pub original: String,
    pub kind: String,
    pub priority: String,
    /// Nobody asked for it. Whoever drafted it thinks that it is needed.
    pub proposed: bool,
    pub why: String,
    /// The words that it comes from.
    pub words: Vec<String>,
    /// What somebody should look at twice.
    pub flags: Vec<String>,
    /// How to tell that it is met.
    pub checks: Vec<String>,
    pub decision: Decision,
    pub note: String,
}

/// Something that only a person can answer.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Open {
    pub question: String,
    pub why: String,
    pub owner: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Step {
    pub title: String,
    pub goal: String,
    /// The requirements that are met once it is done, and those that it only prepares.
    pub meets: Vec<String>,
    pub prepares: Vec<String>,
    /// The numbers of other steps, and of open questions, all counted from 1.
    pub after: Vec<usize>,
    pub waits_for: Vec<usize>,
    pub steps: Vec<String>,
    pub done_when: Vec<String>,
    /// Where the organization's own policies say something about it.
    pub policies: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Outline {
    pub summary: String,
    /// What to find out in the systems first.
    pub discovery: Vec<String>,
    pub steps: Vec<Step>,
    /// Each with what helps against it.
    pub risks: Vec<(String, String)>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Happened {
    pub when: String,
    pub what: String,
    pub who: String,
    pub detail: String,
}

/// One request, as its file tells it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Request {
    /// Such as `RQ-20261225-101500-3fa9`.
    pub id: String,
    pub title: String,
    pub requester: String,
    pub created: String,
    pub status: Status,
    pub level: String,
    pub priority: String,
    /// The request that this one wants to change.
    pub follows: Option<String>,
    pub problem: String,
    pub wishlist: String,
    pub answers: BTreeMap<String, Answer>,
    pub summary: String,
    pub requirements: Vec<Requirement>,
    pub open: Vec<Open>,
    /// Why no model drafted it, if that is so.
    pub remark: String,
    /// Who approved it, and when.
    pub approval: Option<(String, String)>,
    /// The checksum of the file with what was agreed. Requests from before there was one have none.
    pub seal: Option<String>,
    /// Whether there are agreed examples that agents may see, and others that are kept from them.
    pub shown: bool,
    pub kept: bool,
    pub plan: Option<Outline>,
    pub events: Vec<Happened>,
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        // R writes a list with one thing in it like that thing alone, and the other way round.
        Value::Array(all) if all.len() == 1 => text(&all[0]),
        _ => String::new(),
    }
}

fn many(value: &Value) -> Vec<String> {
    let all = value.as_array().map_or_else(|| std::slice::from_ref(value), Vec::as_slice);
    all.iter().map(text).filter(|t| !t.is_empty()).collect()
}

fn numbers(value: &Value) -> Vec<usize> {
    many(value).iter().filter_map(|n| n.parse().ok()).collect()
}

fn each<T>(value: &Value, read: impl Fn(&Value) -> T) -> Vec<T> {
    value.as_array().into_iter().flatten().map(read).collect()
}

/// The first sentence, or as much of it as fits.
pub fn first_sentence(words: &str, most: usize) -> String {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = words.char_indices().find(|(i, c)| matches!(c, '.' | '!' | '?') && words[i + 1..].starts_with(' ')).map_or(words.len(), |(i, _)| i + 1);
    shorten(&words[..end], most)
}

/// The same text, or what fits of it with a sign that there is more.
pub fn shorten(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let part: String = text.chars().take(most.saturating_sub(1)).collect();
    let end = part.rfind(' ').unwrap_or(part.len());
    format!("{}…", part[..end].trim_end_matches(|c: char| c.is_ascii_punctuation() || c == ' '))
}

/// A check that was agreed on: a question for a person, or an example with its answer.
fn check(one: &Value) -> String {
    if one["kind"] != "example" {
        let who = text(&one["who"]);
        return if who.is_empty() { text(&one["question"]) } else { format!("{} ({who} answers this)", text(&one["question"])) };
    }
    let value = |v: &Value| match v {
        Value::String(s) => format!("“{s}”"),
        Value::Null => "nothing".into(),
        other => other.to_string(),
    };
    let plain = |name: &str| name.replace('_', " ");
    let given: Vec<String> = one["inputs"].as_object().into_iter().flatten().map(|(name, v)| format!("{} {}", plain(name), value(v))).collect();
    let given = if given.is_empty() { String::new() } else { format!("with {}, ", given.join(", ")) };
    let about = one["tolerance"].as_f64().filter(|t| *t > 0.0).map_or(String::new(), |_| format!(", give or take {}", one["tolerance"]));
    let secret = if one["shown"] == false { " Agents don't get to see this example." } else { "" };
    format!("Example for {}: {given}the answer is {}{about}.{secret}", plain(&text(&one["function"])), value(&one["expect"]))
}

impl Request {
    /// Read a file. `None` if it is not a request.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let all: Value = serde_json::from_slice(bytes).ok()?;
        let (words, about, draft, plan) = (&all["narrative"], &all["classification"], &all["draft"], &all["plan"]);
        words.as_object()?;
        let requirement = |r: &Value| Requirement {
            id: text(&r["id"]),
            statement: text(&r["statement"]),
            original: text(&r["original_statement"]),
            kind: text(&r["type"]),
            priority: text(&r["priority"]),
            proposed: text(&r["origin"]) == "proposed",
            why: text(&r["rationale"]),
            words: many(&r["employee_words"]),
            flags: many(&r["flags"]),
            // What was drafted first stays in the file, also when the business owner has agreed on something else.
            checks: match r["checks"].as_array() {
                Some(agreed) => agreed.iter().map(check).collect(),
                None => each(&r["acceptance"], |a| format!("Given {}, when {}, then {}.", text(&a["given"]), text(&a["when"]), text(&a["then"]).trim_end_matches('.'))),
            },
            decision: Decision::of(&text(&r["decision"])),
            note: text(&r["review_note"]),
        };
        let examples = |shown: bool| {
            let confirmed = draft["requirements"].as_array().into_iter().flatten().filter(|r| r["decision"] == "confirmed");
            confirmed.flat_map(|r| r["checks"].as_array().into_iter().flatten()).any(|c| c["kind"] == "example" && c["shown"] == shown)
        };
        let policies: HashMap<String, String> = each(&plan["policies"], |p| {
            let page = text(&p["page"]);
            (text(&p["id"]), format!("{}{}", text(&p["label"]), if page.is_empty() { page } else { format!(", page {page}") }))
        }).into_iter().collect();
        let step = |s: &Value| Step {
            title: text(&s["title"]),
            goal: text(&s["goal"]),
            meets: many(&s["requirements"]),
            prepares: many(&s["prepares"]),
            after: numbers(&s["depends_on"]),
            waits_for: numbers(&s["blocked_by"]),
            steps: many(&s["steps"]),
            done_when: many(&s["done_when"]),
            policies: many(&s["policies"]).iter().filter_map(|p| policies.get(p).cloned()).collect(),
        };
        let level = [text(&about["project_level"]), text(&about["level_label"])];
        Some(Self {
            id: Some(text(&all["id"])).filter(|id| is_id(id))?,
            title: first_sentence(&text(&words["problem"]), 120),
            requester: text(&all["requester"]),
            created: text(&all["created_at"]),
            status: match text(&all["status"]).as_str() {
                "drafting" => Status::Drafting,
                "drafted" => Status::Drafted,
                "approved" => Status::Approved,
                _ => Status::Submitted,
            },
            level: if level[0].is_empty() { String::new() } else { format!("Level {}, {}", level[0], level[1].to_lowercase()) },
            priority: text(&about["priority"]),
            follows: Some(text(&all["follows"])).filter(|id| is_id(id)),
            problem: text(&words["problem"]),
            wishlist: text(&words["wishlist"]),
            answers: all["answers"].as_object().into_iter().flatten().map(|(q, a)| (q.clone(), Answer { value: many(&a["value"]), detail: text(&a["detail"]) })).collect(),
            summary: text(&draft["summary"]),
            requirements: each(&draft["requirements"], requirement),
            open: each(&draft["open_issues"], |o| Open { question: text(&o["question"]), why: text(&o["why"]), owner: text(&o["owner"]) }),
            remark: text(&draft["note"]),
            approval: all["approval"].as_object().map(|a| (text(&a["by"]), text(&a["at"]))),
            seal: Some(text(&all["approval"]["handoff_sha256"])).filter(|s| !s.is_empty()),
            shown: examples(true),
            kept: examples(false),
            plan: plan.as_object().map(|_| Outline {
                summary: text(&plan["summary"]),
                discovery: many(&plan["discovery"]),
                steps: each(&plan["tasks"], step),
                risks: each(&plan["risks"], |r| (text(&r["risk"]), text(&r["mitigation"]))),
            }),
            events: each(&all["events"], |e| Happened { when: text(&e["at"]), what: text(&e["type"]), who: text(&e["actor"]), detail: text(&e["detail"]) }),
        })
    }

    /// The boards that it was put on, in the words of that moment.
    pub fn placed(&self) -> impl Iterator<Item = &Happened> {
        self.events.iter().filter(|e| e.what == PLACED)
    }
}

/// Whether this can be the name of a request, and so of a file.
pub fn is_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    let digits = |text: &str, n: usize| text.len() == n && text.bytes().all(|b| b.is_ascii_digit());
    matches!(parts[..], ["RQ", day, time, rest] if digits(day, 8) && digits(time, 6) && rest.len() == 4 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A moment in the way that R writes it, `2026-12-25T13:04:01-0800`.
pub fn moment(text: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%z").ok().map(|t| t.with_timezone(&Local))
}

pub fn same_person(a: &str, b: &str) -> bool {
    let plain = |name: &str| name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    !plain(a).is_empty() && plain(a) == plain(b)
}

// ---- What the organization asks

/// The rules of an organization, as they describe themselves.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Office {
    pub name: String,
    /// The folder with the requests.
    pub data: String,
    pub questions: Vec<Question>,
    model: String,
    state: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    One,
    Many,
    /// A few sentences.
    Text,
    Name,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Question {
    /// Such as `Q5`. Every organization can have others, so what it is about has a name of its own.
    pub id: String,
    pub about: String,
    pub section: String,
    pub text: String,
    pub help: String,
    pub sort: Sort,
    pub options: Vec<String>,
    pub needed: bool,
    /// The choices that need a few more words, and what these are.
    pub detail_for: Vec<String>,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Answer {
    pub value: Vec<String>,
    pub detail: String,
}

impl Answer {
    pub fn said(&self) -> String {
        let all = self.value.join(", ");
        if self.detail.is_empty() { all } else { format!("{all} ({})", self.detail) }
    }
}

impl Office {
    fn parse(all: &Value) -> Self {
        let question = |q: &Value| Question {
            id: text(&q["qid"]),
            about: text(&q["key"]),
            section: text(&q["section"]),
            text: text(&q["text"]),
            help: text(&q["help"]),
            sort: match text(&q["type"]).as_str() {
                "single" => Sort::One,
                "multi" => Sort::Many,
                "name" => Sort::Name,
                _ => Sort::Text,
            },
            options: many(&q["options"]),
            needed: q["required"].as_bool().unwrap_or(true),
            detail_for: many(&q["detail_options"]),
            detail: text(&q["detail_label"]),
        };
        Self { name: text(&all["name"]), data: text(&all["data"]), questions: each(&all["questions"], question), model: text(&all["model"]), state: text(&all["state"]) }
    }

    /// Who drafts, in words.
    pub fn drafter(&self) -> String {
        match self.state.as_str() {
            "ready" => format!("{} on this computer drafts the requirements.", self.model),
            "missing" => format!("{} is not on this computer, so fixed rules draft the requirements.", self.model),
            "elsewhere" => "The model is on another computer. Requests stay on this one, so fixed rules draft the requirements.".into(),
            "off" => "The model is switched off, so fixed rules draft the requirements.".into(),
            _ => format!("{} does not answer, so fixed rules draft the requirements.", self.model),
        }
    }

    /// Who should approve a request, if the person who asked knew that.
    pub fn approver(&self, request: &Request) -> Option<String> {
        let question = self.questions.iter().find(|q| q.about == "approver")?;
        request.answers.get(&question.id).map(Answer::said).filter(|name| !name.is_empty())
    }
}

impl Question {
    /// What is wrong with an answer, for whoever is typing it. The rules look again when everything is sent.
    pub fn problem(&self, answer: &Answer) -> Option<String> {
        let long: usize = answer.value.iter().map(|v| v.trim().chars().count()).sum();
        if long == 0 {
            return self.needed.then(|| "Please answer this question.".into());
        }
        if matches!(self.sort, Sort::Text | Sort::Name) {
            return match long {
                1 => Some("Please answer this question.".into()),
                1001.. => Some("Please keep this under 1,000 characters.".into()),
                _ => None,
            };
        }
        (self.wants_detail(answer) && answer.detail.trim().is_empty()).then(|| format!("Please fill in: {}.", self.detail))
    }

    pub fn wants_detail(&self, answer: &Answer) -> bool {
        answer.value.iter().any(|v| self.detail_for.contains(v))
    }

    /// Choose something, or take it back.
    pub fn choose(&self, answer: &mut Answer, option: &str) {
        let alone = |v: &str| matches!(v, "None" | "Not sure");
        if self.sort == Sort::Many {
            if answer.value.iter().any(|v| v == option) {
                answer.value.retain(|v| v != option);
            } else {
                answer.value.retain(|v| !alone(v) && !alone(option));
                answer.value.push(option.to_owned());
                // In the order of the question, however they were clicked.
                answer.value.sort_by_key(|v| self.options.iter().position(|o| o == v));
            }
        } else {
            answer.value = vec![option.to_owned()];
        }
        if !self.wants_detail(answer) {
            answer.detail.clear();
        }
    }
}

// ---- What the user has not finished

/// A new request while someone writes it. The first page is for the problem, the second for the wishes, then there is
/// one for each question, and the last one shows it all.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Form {
    pub requester: String,
    pub problem: String,
    pub wishlist: String,
    pub answers: BTreeMap<String, Answer>,
    pub page: usize,
    /// The approved request that this one wants to change.
    pub follows: Option<String>,
    /// The user came from the last page, and goes back there.
    #[serde(skip)]
    pub checking: bool,
    /// Say what is missing on this page.
    #[serde(skip)]
    pub told: bool,
    /// What the rules found, under `problem`, `wishlist` or the name of a question.
    #[serde(skip)]
    pub wrong: BTreeMap<String, String>,
}

impl Form {
    pub fn pages(office: &Office) -> usize {
        office.questions.len() + 3
    }

    /// What is wrong on one page.
    pub fn problem(&self, office: &Office, page: usize) -> Option<String> {
        let long = |text: &str| text.trim().chars().count();
        let here = match page {
            0 if long(&self.requester) < 2 => Some("Please enter your name.".to_owned()),
            0 if long(&self.problem) < 40 => Some("Please spell out the problem in at least a couple of sentences.".into()),
            0 if long(&self.problem) > 6000 => Some("Please keep the problem under 6,000 characters.".into()),
            1 if long(&self.wishlist) < 20 => Some("Please make at least one wish. A sentence is enough.".into()),
            1 if long(&self.wishlist) > 6000 => Some("Please keep the wishes under 6,000 characters.".into()),
            _ => page.checked_sub(2).and_then(|i| office.questions.get(i)).and_then(|q| q.problem(self.answers.get(&q.id).unwrap_or(&Answer::default()))),
        };
        here.or_else(|| self.wrong.get(&Self::name(office, page)).cloned())
    }

    /// What the rules call a page.
    pub fn name(office: &Office, page: usize) -> String {
        match page {
            0 => "problem".into(),
            1 => "wishlist".into(),
            page => office.questions.get(page - 2).map(|q| q.id.clone()).unwrap_or_default(),
        }
    }

    /// The first page that needs another look.
    pub fn first_problem(&self, office: &Office) -> Option<usize> {
        (0..Self::pages(office)).find(|page| self.problem(office, *page).is_some())
    }

    /// Whether anybody has written something.
    pub fn is_empty(&self) -> bool {
        self.problem.trim().is_empty() && self.wishlist.trim().is_empty() && self.answers.values().all(|a| a.value.iter().all(|v| v.trim().is_empty()))
    }
}

/// What the business owner thinks about one requirement, before it is saved.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Choice {
    pub decision: Decision,
    pub statement: String,
    pub note: String,
    /// What the requirement said when this was chosen. If somebody else has changed it since, this does not count.
    pub about: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Review {
    pub reviewer: Option<String>,
    pub choices: BTreeMap<String, Choice>,
}

impl Review {
    /// How things stand for a requirement, with what is not saved yet.
    pub fn of(&self, requirement: &Requirement) -> Choice {
        let new = || Choice { decision: requirement.decision, statement: requirement.statement.clone(), note: requirement.note.clone(), about: requirement.statement.clone() };
        self.choices.get(&requirement.id).filter(|c| c.about == requirement.statement).cloned().unwrap_or_else(new)
    }

    pub fn set(&mut self, requirement: &Requirement, choice: Choice) {
        if (choice.decision, &choice.statement, &choice.note) == (requirement.decision, &requirement.statement, &requirement.note) {
            self.choices.remove(&requirement.id);
        } else {
            self.choices.insert(requirement.id.clone(), choice);
        }
    }

    /// What is different from the file.
    pub fn changes(&self, request: &Request) -> Vec<(String, Choice)> {
        let new = |r: &Requirement| Some((r.id.clone(), self.choices.get(&r.id).filter(|c| c.about == r.statement)?.clone()));
        request.requirements.iter().filter_map(new).collect()
    }

    /// What stands in the way of approving it, in the order in which to deal with it.
    pub fn problem(&self, request: &Request, reviewer: &str) -> Option<String> {
        let all: Vec<Decision> = request.requirements.iter().map(|r| self.of(r).decision).collect();
        let pending = all.iter().filter(|d| **d == Decision::Pending).count();
        if pending > 0 {
            return Some(if pending == 1 { "One requirement still needs a decision.".into() } else { format!("{pending} requirements still need a decision.") });
        }
        if !all.contains(&Decision::Confirmed) {
            return Some("Confirm at least one requirement.".into());
        }
        if reviewer.trim().chars().count() < 2 {
            return Some("Enter your name.".into());
        }
        same_person(reviewer, &request.requester).then(|| format!("{} asked for this, so somebody else has to approve it.", request.requester))
    }
}

/// Everything that would be lost if the window closed now.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Unfinished {
    pub form: Option<Form>,
    pub reviews: BTreeMap<String, Review>,
}

// ---- The files

type Mark = (Option<SystemTime>, u64);

#[derive(Clone, Default)]
pub struct Shelf {
    /// The latest first.
    pub all: Vec<Arc<Request>>,
    /// How far drafting is: the step, and when it began.
    pub progress: HashMap<String, (usize, String)>,
    /// How many files nobody can read.
    pub broken: usize,
    marks: HashMap<String, Mark>,
}

const PROGRESS: &str = ".progress";

fn versions(data: &str) -> Vec<(String, Mark)> {
    let one = |e: fs::DirEntry| {
        let name = e.file_name().to_str()?.strip_suffix(".json").filter(|n| is_id(n.strip_suffix(PROGRESS).unwrap_or(n)))?.to_owned();
        let meta = e.metadata().ok()?;
        Some((name, (meta.modified().ok(), meta.len())))
    };
    let mut out: Vec<_> = fs::read_dir(data).into_iter().flatten().flatten().filter_map(one).collect();
    out.sort();
    out
}

impl Shelf {
    /// Read the requests in a folder. Files that are the same as in `old` are not read again.
    pub fn load(data: &str, old: &Self) -> Self {
        let mut out = Self::default();
        for (name, mark) in versions(data) {
            let bytes = || fs::read(Path::new(data).join(format!("{name}.json"))).ok();
            if let Some(id) = name.strip_suffix(PROGRESS) {
                let now: Option<Value> = bytes().and_then(|b| serde_json::from_slice(&b).ok());
                out.progress.extend(now.map(|p| (id.to_owned(), (text(&p["stage"]).parse().unwrap_or(0), text(&p["label"])))));
                continue;
            }
            let known = old.all.iter().find(|r| r.id == name && old.marks.get(&name) == Some(&mark)).cloned();
            match known.or_else(|| bytes().and_then(|b| Request::parse(&b)).filter(|r| r.id == name).map(Arc::new)) {
                Some(request) => out.all.push(request),
                None => out.broken += 1,
            }
            out.marks.insert(name, mark);
        }
        out.all.reverse();
        out
    }
}

/// A folder that was chosen for the rules, before the user agrees to run what is in there.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Setup {
    pub root: String,
    pub programs: Vec<String>,
    pub chosen: usize,
    /// Why it cannot be used.
    pub trouble: Option<String>,
}

impl Setup {
    fn of(root: String) -> Self {
        let trouble = (!has_rules(&root)).then(|| format!("There are no rules for requests in {}. Choose the folder of req_auto.", name_of(&root)));
        let programs = if trouble.is_none() { session::find(Language::R, &root) } else { Vec::new() };
        Self { root, programs, chosen: 0, trouble }
    }
}

/// Whether a folder has the rules that are needed here.
pub fn has_rules(root: &str) -> bool {
    ["R/instrument.R", "R/storage.R", "R/review.R", "R/plan.R"].iter().all(|f| Path::new(root).join(f).is_file()) && Path::new(root).join("config").is_dir()
}

// ---- Asking the rules

/// Passes one question on to the rules, and waits for what they say.
pub type Ask = Arc<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;

/// Asks them with the R that the user has agreed to.
fn asker(program: String, root: String, scripts: PathBuf) -> Ask {
    Arc::new(move |question| {
        let problem = |e: std::io::Error| format!("R could not be started: {e}");
        let contents = include_str!("../assets/run/chevron_requests.R");
        let script = scripts.join("chevron_requests.R");
        if fs::read_to_string(&script).ok().as_deref() != Some(contents) {
            fs::create_dir_all(&scripts).and_then(|()| fs::write(&script, contents)).map_err(problem)?;
        }
        let mut command = Command::new(&program);
        // The app for the browser finds its settings in the files that R reads at its start, so they are read here too.
        command.args(["--no-echo", "--no-restore", "--no-save"]).arg(format!("--file={}", script.display())).current_dir(&root);
        for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_str().is_some_and(|n| is_key(n) && !n.starts_with("REQAUTO_"))) {
            command.env_remove(name);
        }
        let mut child = hidden(&mut command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(problem)?;
        let (stdin, line) = (child.stdin.take(), format!("{question}\n"));
        std::thread::spawn(move || stdin.map(|mut to| to.write_all(line.as_bytes())));
        let out = child.wait_with_output().map_err(problem)?;
        heard(&String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr))
    })
}

/// The answer in what R printed.
fn heard(printed: &str, complained: &str) -> Result<Value, String> {
    let answer = printed.lines().rev().find_map(|l| l.split_once('\u{1e}')).and_then(|(_, answer)| serde_json::from_str::<Value>(answer).ok());
    match answer {
        Some(answer) => match text(&answer["error"]) {
            error if error.is_empty() => Ok(answer),
            error => Err(error),
        },
        None => {
            let words = complained.trim();
            Err(if words.is_empty() { "R ended before it was done.".into() } else { words[words.floor_char_boundary(words.len().saturating_sub(600))..].to_owned() })
        }
    }
}

/// What the rules are busy with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Work {
    About,
    Submit,
    Draft,
    Review,
    Approve,
    Plan,
    Note,
    /// Put what was agreed into a project.
    Deliver,
}

#[derive(Default)]
pub struct Requests {
    /// The page is on show in place of a document.
    pub shown: bool,
    pub office: Option<Arc<Office>>,
    /// Why the rules do not answer.
    pub trouble: Option<String>,
    pub setup: Option<Setup>,
    /// A folder that looks right, before anybody has chosen one.
    pub offered: Option<String>,
    pub shelf: Shelf,
    pub loaded: bool,
    /// The request that is on show, instead of the list.
    pub open: Option<String>,
    /// The new request is on show.
    pub writing: bool,
    pub focus: bool,
    pub unfinished: Unfinished,
    /// The requirements that the user is rewording or commenting on.
    pub editing: Vec<String>,
    /// What to call the request on the board.
    pub name: Option<String>,
    /// Put this one on the board as soon as the project that is being created is open.
    pub next: Option<String>,
    /// The project that gets what was agreed, once the note about the board is in the file of the request.
    receiver: Option<String>,
    /// Where to keep what is not finished. `None` keeps it in memory, which tests rely on.
    pub file: Option<PathBuf>,
    kept: Unfinished,
    since: Option<Instant>,
    working: Vec<(String, Work)>,
    waiting: VecDeque<(String, Work)>,
    looking: bool,
    again: bool,
    /// The folder that the background looks at.
    watched: Arc<Mutex<String>>,
    /// Tests and screenshots answer by themselves.
    pub ask: Option<Ask>,
}

impl Requests {
    pub fn get(&self, id: &str) -> Option<&Arc<Request>> {
        self.shelf.all.iter().find(|r| r.id == id)
    }

    /// This request and the earlier ones that it changes, as far as something was agreed for them that Slipway can check.
    pub fn agreed(&self, id: &str) -> Vec<&Arc<Request>> {
        let mut out: Vec<&Arc<Request>> = Vec::new();
        let mut next = self.get(id);
        while let Some(one) = next.filter(|r| r.status == Status::Approved && !out.iter().any(|o| o.id == r.id)) {
            out.push(one);
            next = one.follows.as_ref().and_then(|id| self.get(id));
        }
        out.retain(|r| r.seal.is_some());
        out
    }

    pub fn does(&self, id: &str, work: Work) -> bool {
        self.working.iter().chain(&self.waiting).any(|(i, w)| i == id && *w == work)
    }

    /// Whether what the user has just clicked is still on its way.
    pub fn saves(&self) -> bool {
        self.working.iter().any(|(_, w)| matches!(w, Work::Submit | Work::Review | Work::Approve | Work::Note | Work::Deliver))
    }

    /// Read what was not finished the last time.
    pub fn remember(&mut self, file: Option<PathBuf>) {
        let read = file.as_ref().and_then(|f| fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok());
        self.unfinished = read.unwrap_or_default();
        (self.kept, self.file) = (self.unfinished.clone(), file);
    }

    /// Write down what is not finished.
    pub fn keep(&mut self) -> Result<(), String> {
        self.since = None;
        if self.unfinished == self.kept {
            return Ok(());
        }
        self.kept = self.unfinished.clone();
        let Some(file) = &self.file else { return Ok(()) };
        let write = || {
            fs::create_dir_all(file.parent()?).ok()?;
            let new = file.with_extension("new");
            fs::write(&new, serde_json::to_vec_pretty(&self.unfinished).ok()?).ok()?;
            fs::rename(new, file).ok()
        };
        write().ok_or_else(|| format!("What you wrote could not be saved to {}", file.display()))
    }

    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.looking || !self.working.is_empty() || !self.waiting.is_empty()
    }
}

impl App {
    pub fn show_requests(&mut self, ctx: &Context) {
        self.front();
        self.requests.shown = true;
        self.requests.focus = true;
        if !self.knows_rules() {
            let known = self.known_projects();
            return self.quietly(ctx, move || Event::RulesFound(known.into_iter().find(|p| has_rules(p))));
        }
        // What stands in the folder may have changed, and so may the model.
        self.ask_rules(ctx, String::new(), Work::About, json!({}));
        self.look_at_requests(ctx);
        self.look_for_projects(ctx);
        self.look_at_projects(ctx);
    }

    pub fn knows_rules(&self) -> bool {
        self.settings.requests.is_some() || self.requests.ask.is_some()
    }

    pub fn hide_requests(&mut self) {
        self.requests.shown = false;
        self.requests.watched.lock().unwrap().clear();
    }

    /// Notice what the app for the browser does, and how far drafting is, while the page is on show.
    pub fn watch_requests(&self, ctx: &Context) {
        let watched = self.requests.watched.clone();
        let mut seen = (String::new(), Vec::new());
        self.keep_looking(ctx, PAUSE, move || {
            let data = watched.lock().unwrap().clone();
            let now = if data.is_empty() { Vec::new() } else { versions(&data) };
            let now = (data, now);
            let changed = seen != now && !now.0.is_empty();
            seen = now;
            changed.then_some(Event::RequestsTouched)
        });
    }

    pub fn look_at_requests(&mut self, ctx: &Context) {
        let Some(office) = self.requests.office.clone().filter(|_| self.requests.shown) else { return };
        if std::mem::replace(&mut self.requests.looking, true) {
            self.requests.again = true;
            return;
        }
        office.data.clone_into(&mut self.requests.watched.lock().unwrap());
        let old = self.requests.shelf.clone();
        self.quietly(ctx, move || Event::RequestsRead(Shelf::load(&office.data, &old)));
    }

    pub fn finish_looking_at_requests(&mut self, ctx: &Context, shelf: Shelf) {
        let page = &mut self.requests;
        (page.shelf, page.loaded, page.looking) = (shelf, true, false);
        if std::mem::take(&mut page.again) {
            self.look_at_requests(ctx);
        }
    }

    // ---- Where the rules are

    pub fn finish_looking_for_rules(&mut self, found: Option<String>) {
        self.requests.offered = found;
    }

    /// Look at a folder that the user has chosen. Nothing in it runs yet.
    pub fn consider_rules(&mut self, ctx: &Context, root: String) {
        self.job(ctx, move || Event::RulesChosen(Setup::of(root)));
    }

    /// The user agrees to run what is in this folder.
    pub fn use_rules(&mut self, ctx: &Context) {
        let Some(setup) = self.requests.setup.take() else { return };
        let Some(program) = setup.programs.get(setup.chosen) else { return };
        self.settings.use_program(Language::R, &setup.root, program);
        self.settings.requests = Some(setup.root);
        self.save_settings(ctx);
        let page = &mut self.requests;
        (page.office, page.trouble, page.shelf, page.loaded, page.open, page.writing) = (None, None, Shelf::default(), false, None, false);
        self.show_requests(ctx);
    }

    fn rules(&self) -> Result<Ask, String> {
        if let Some(ask) = &self.requests.ask {
            return Ok(ask.clone());
        }
        let root = self.settings.requests.clone().ok_or("Choose the folder with your organization's questions first.")?;
        let program = self.settings.program_near(Language::R, &root).ok_or("Choose the folder again, so that Chevron knows which R to use.")?;
        Ok(asker(program, root, self.settings.scripts()))
    }

    fn ask_rules(&mut self, ctx: &Context, id: String, work: Work, mut question: Value) {
        if self.requests.working.iter().any(|(i, w)| *i == id && *w == work) {
            return;
        }
        let ask = match self.rules() {
            Ok(ask) => ask,
            Err(e) => return self.requests.trouble = Some(e),
        };
        question["verb"] = match work {
            Work::About => "about",
            Work::Submit => "submit",
            Work::Draft => "draft",
            Work::Review | Work::Approve => "review",
            Work::Plan => "plan",
            Work::Note => "note",
            Work::Deliver => "papers",
        }.into();
        if !id.is_empty() {
            question["id"] = id.clone().into();
        }
        self.requests.working.push((id.clone(), work));
        self.quietly(ctx, move || Event::Requested { id, work, result: ask(&question) });
    }

    /// Drafting and planning take turns, because there is only one model.
    fn write_next(&mut self, ctx: &Context) {
        if self.requests.working.iter().any(|(_, w)| matches!(w, Work::Draft | Work::Plan)) {
            return;
        }
        if let Some((id, work)) = self.requests.waiting.pop_front() {
            self.ask_rules(ctx, id, work, json!({}));
        }
    }

    fn write_soon(&mut self, ctx: &Context, id: &str, work: Work) {
        if !self.requests.does(id, work) {
            self.requests.waiting.push_back((id.to_owned(), work));
        }
        self.write_next(ctx);
    }

    /// Let the requirements be drafted, or drafted again if nobody works on them any more.
    pub fn draft_request(&mut self, ctx: &Context, id: &str) {
        self.write_soon(ctx, id, Work::Draft);
    }

    pub fn plan_request(&mut self, ctx: &Context, id: &str) {
        self.write_soon(ctx, id, Work::Plan);
    }

    pub fn finish_asking(&mut self, ctx: &Context, id: String, work: Work, result: Result<Value, String>) {
        self.requests.working.retain(|(i, w)| (i, w) != (&id, &work));
        if work == Work::Note && let Some(root) = self.requests.receiver.take() {
            self.deliver_agreed(ctx, &id, &root, false);
        }
        let answer = match result {
            Ok(answer) => answer,
            Err(e) if work == Work::About => {
                self.requests.trouble = Some(e);
                return;
            }
            Err(e) => {
                self.fail(ctx, e);
                self.look_at_requests(ctx);
                return self.write_next(ctx);
            }
        };
        match work {
            Work::About => {
                (self.requests.office, self.requests.trouble) = (Some(Arc::new(Office::parse(&answer))), None);
            }
            Work::Submit => self.finish_submitting(ctx, &answer),
            Work::Review => {
                self.requests.unfinished.reviews.remove(&id);
                self.requests.editing.clear();
                self.tell(ctx, "Your decisions are saved");
            }
            Work::Approve => {
                self.requests.unfinished.reviews.remove(&id);
                self.requests.editing.clear();
                self.tell(ctx, "Approved. Now the plan is being written.");
                self.plan_request(ctx, &id);
            }
            Work::Draft | Work::Plan => {
                if !self.requests.shown {
                    self.tell(ctx, if work == Work::Draft { "The requirements are drafted. Someone has to decide about them on the page Requests." } else { "The plan for a request is written. It can go on the board now." });
                    self.call_the_user(ctx);
                }
            }
            Work::Note | Work::Deliver => {}
        }
        self.look_at_requests(ctx);
        self.write_next(ctx);
    }

    // ---- A new request

    /// Write a new request, or go on with the one that is not finished.
    pub fn write_request(&mut self) {
        let me = self.my_name();
        self.requests.unfinished.form.get_or_insert_with(|| Form { requester: me, ..Default::default() });
        (self.requests.writing, self.requests.open, self.requests.focus) = (true, None, true);
    }

    /// Ask for a change to something that is approved. What was said about the work back then is probably still true.
    pub fn follow_up(&mut self, id: &str) {
        let Some(old) = self.requests.get(id).cloned() else { return };
        if self.requests.unfinished.form.as_ref().is_none_or(Form::is_empty) {
            self.requests.unfinished.form = Some(Form { requester: self.my_name(), answers: old.answers.clone(), follows: Some(old.id.clone()), ..Default::default() });
        }
        self.write_request();
    }

    pub fn submit_request(&mut self, ctx: &Context) {
        let (Some(office), Some(form)) = (self.requests.office.clone(), &mut self.requests.unfinished.form) else { return };
        form.wrong.clear();
        if let Some(page) = form.first_problem(&office) {
            (form.page, form.told, form.checking) = (page, true, true);
            return;
        }
        // Only what the questions ask for now, as they may have changed since the last request.
        let answers: BTreeMap<&String, &Answer> = form.answers.iter().filter(|(id, _)| office.questions.iter().any(|q| q.id == **id)).collect();
        let question = json!({"requester": form.requester, "problem": form.problem, "wishlist": form.wishlist, "answers": answers, "follows": form.follows});
        self.ask_rules(ctx, String::new(), Work::Submit, question);
    }

    fn finish_submitting(&mut self, ctx: &Context, answer: &Value) {
        let id = text(&answer["id"]);
        if is_id(&id) {
            (self.requests.unfinished.form, self.requests.writing, self.requests.open) = (None, false, Some(id.clone()));
            return self.draft_request(ctx, &id);
        }
        let Some((office, form)) = self.requests.office.clone().zip(self.requests.unfinished.form.as_mut()) else { return };
        let wrong = answer["wrong"].as_object().into_iter().flatten().map(|(name, why)| (name.clone(), many(why).join(" ")));
        form.wrong = wrong.collect();
        if let Some(page) = form.first_problem(&office) {
            (form.page, form.told, form.checking) = (page, true, true);
        }
    }

    // ---- Decisions

    /// The name under which the user decides. It has to be typed if they asked for it themselves.
    pub fn reviewer(&self, request: &Request) -> String {
        let typed = self.requests.unfinished.reviews.get(&request.id).and_then(|r| r.reviewer.clone());
        typed.unwrap_or_else(|| Some(self.my_name()).filter(|me| !same_person(me, &request.requester)).unwrap_or_default())
    }

    pub fn save_review(&mut self, ctx: &Context, id: &str, approve: bool) {
        let Some(request) = self.requests.get(id).cloned() else { return };
        let review = self.requests.unfinished.reviews.get(id).cloned().unwrap_or_default();
        let changes = review.changes(&request).into_iter();
        let decisions: serde_json::Map<String, Value> = changes.map(|(id, c)| (id, json!({"decision": c.decision, "statement": c.statement, "note": c.note}))).collect();
        let question = json!({"events": request.events.len(), "reviewer": self.reviewer(&request), "decisions": decisions, "approve": approve});
        self.ask_rules(ctx, id.to_owned(), if approve { Work::Approve } else { Work::Review }, question);
    }

    // ---- On the board

    /// Where work for this request is, or was when somebody last looked: the project, and the epic or task.
    pub fn work_for<'a>(&'a self, id: &'a str) -> impl Iterator<Item = (&'a str, &'a Item)> {
        let named = move |item: &Item| item.meets.iter().any(|m| m.strip_prefix(id).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')));
        self.overview.projects.iter().flat_map(move |p| {
            // What only prepares something names no requirement, but it is a part of the same epic.
            let part = move |item: &Item| item.part_of.as_deref().and_then(|k| p.board.get(k)).is_some_and(named);
            p.board.items.iter().filter(move |i| named(i) || part(i)).map(|i| (p.root.as_str(), i))
        })
    }

    /// The request that something on the board of the open project comes from.
    pub fn request_of(&self, key: &str) -> Option<String> {
        let board = &self.planning.board;
        let item = board.get(key)?;
        let named = |item: &Item| item.meets.first().map(|m| m.split('/').next().unwrap_or(m).to_owned());
        named(item).or_else(|| item.part_of.as_deref().and_then(|k| board.get(k)).and_then(named))
    }

    pub fn open_request_of(&mut self, ctx: &Context, key: &str) {
        let Some(id) = self.request_of(key) else { return };
        self.dialog = None;
        self.show_requests(ctx);
        (self.requests.open, self.requests.writing) = (Some(id), false);
    }

    /// Put the plan of an approved request on the board of the open project.
    pub fn place_request(&mut self, ctx: &Context, id: &str) {
        let (Some(root), Some(request)) = (self.local_root(), self.requests.get(id).cloned()) else { return };
        let name = self.requests.name.take().or_else(|| Some(handover::name(&request, request.plan.as_ref()?))).unwrap_or_default();
        let id = id.to_owned();
        self.save_board_with(ctx, move || {
            let result = handover::place(&root, &request, &name);
            Event::RequestPlaced { id, root, result }
        });
    }

    /// Make a project for it first.
    pub fn new_project_for(&mut self, id: &str) {
        let Some(request) = self.requests.get(id) else { return };
        let name = self.requests.name.clone().unwrap_or_default();
        self.dialog = Some(Dialog::Project(crate::project::Draft { name, about: request.plan.as_ref().map_or(String::new(), |p| handover::about(request, p)), request: Some(id.to_owned()), ..Default::default() }));
    }

    pub fn finish_placing(&mut self, ctx: &Context, id: String, root: String, result: Result<Vec<String>, String>) {
        let said = result.as_ref().map(|keys| Some(format!("Added {} items to the board", keys.len()))).map_err(Clone::clone);
        self.finish_saving_board(ctx, said);
        let Ok(keys) = result else { return };
        let detail = format!("{} in {}", keys.first().cloned().unwrap_or_default(), name_of(&root));
        self.requests.receiver = Some(root.clone()).filter(|_| !self.requests.agreed(&id).is_empty());
        self.ask_rules(ctx, id, Work::Note, json!({"event": PLACED, "who": self.my_name(), "detail": detail}));
        self.look_at_projects(ctx);
        if self.local_root().is_some_and(|r| same_path(&r, &root)) {
            self.show_board(ctx);
        }
    }

    // ---- What was agreed, for Slipway

    /// Put what was agreed for a request into the project that it is built in. A file that says something else stays
    /// there, unless the user wants the approved one `again`.
    pub fn deliver_agreed(&mut self, ctx: &Context, id: &str, root: &str, again: bool) {
        if self.requests.does(id, Work::Deliver) {
            return;
        }
        let ask = match self.rules() {
            Ok(ask) => ask,
            Err(e) => return self.requests.trouble = Some(e),
        };
        self.requests.working.push((id.to_owned(), Work::Deliver));
        let (id, root) = (id.to_owned(), root.to_owned());
        self.quietly(ctx, move || {
            let result = ask(&json!({"verb": "papers", "id": id})).and_then(|a| Papers::parse(&a)).and_then(|p| p.put(&root, again));
            Event::Delivered { id, root, result }
        });
    }

    pub fn finish_delivering_agreed(&mut self, ctx: &Context, id: &str, root: &str, result: Result<(), String>) {
        self.requests.working.retain(|(i, w)| (i.as_str(), *w) != (id, Work::Deliver));
        self.show_delivered(ctx, root, result);
    }

    /// List a request in the settings for Slipway, together with the earlier ones that it changes.
    pub fn list_request(&mut self, ctx: &Context, id: &str, root: &str) {
        let ids: Vec<String> = self.requests.agreed(id).iter().map(|r| r.id.clone()).collect();
        let root = root.to_owned();
        self.quietly(ctx, move || Event::ListedForSlipway { result: delivery::list(&root, &ids), root });
    }

    /// What is in the project now, on the page and among its files.
    pub fn show_delivered(&mut self, ctx: &Context, root: &str, result: Result<(), String>) {
        if let Err(e) = result {
            self.fail(ctx, e);
        }
        if self.local_root().is_some_and(|r| same_path(&r, root)) {
            self.refresh(ctx);
        }
        self.look_at_projects(ctx);
    }

    // ---- All the time

    /// Write down what is not finished, once nobody is typing.
    pub fn follow_requests(&mut self, ctx: &Context) {
        let page = &mut self.requests;
        if page.unfinished == page.kept {
            return page.since = None;
        }
        let since = *page.since.get_or_insert_with(Instant::now);
        if page.shown && since.elapsed() < CALM {
            return ctx.request_repaint_after(CALM);
        }
        if let Err(e) = page.keep() {
            self.fail(ctx, e);
        }
    }
}

#[cfg(test)]
#[path = "requests_tests.rs"]
pub mod tests;
