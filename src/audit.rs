//! The audit log: what happens in Chevron, one entry after the other, in an SQLite database of its own.
//!
//! Entries are only ever added. Each has a seal, which is a checksum of the entry and of the seal before it. So
//! whoever changes an entry or takes one out later breaks the chain, and the check says where. `audited.rs` has
//! what is written down for everything that can happen.

use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate, SecondsFormat, Utc};
use dataflow::Flow;
use serde_json::{Map, Value as Json, json};
use sha2::{Digest, Sha256};

use crate::agent::{Kind, compare};
use crate::explorer::name_of;
use crate::sqlite::{Database, Open, Row, Value};

/// Which form the database has. A later Chevron may need another one.
const FORM: i64 = 1;
/// How much of one text is kept, in letters. The checksum and the size are always about all of it.
const MAX_TEXT: usize = 20_000;
/// Names in one entry. More than that are only counted.
const MAX_NAMES: usize = 200;
/// Larger files get no checksum, because everything else would have to wait for it.
const MAX_SUM: u64 = 64 * 1024 * 1024;
/// How many entries wait if the database cannot be written, before the oldest are given up.
const MAX_WAITING: usize = 10_000;
const TRY_AGAIN: Duration = Duration::from_secs(5);
/// How long it counts that the log is off. Another window can turn it on.
const OFF_FOR: Duration = Duration::from_secs(3);
/// Rows to read at once, so that nobody who writes waits long.
const AT_ONCE: usize = 2_000;

const TURNED_ON: &str = "Turned on the audit log";
const TURNED_OFF: &str = "Turned off the audit log";

/// What an entry is about, in the order of the menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Files,
    Code,
    Agents,
    Left,
    Git,
    Plans,
    Settings,
    Program,
    Log,
}

impl Sort {
    pub const ALL: [Self; 9] = [Self::Files, Self::Code, Self::Agents, Self::Left, Self::Git, Self::Plans, Self::Settings, Self::Program, Self::Log];

    /// The word in the database, which has to stay the same.
    fn key(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Code => "Code",
            Self::Agents => "Agents",
            Self::Left => "Left",
            Self::Git => "Git",
            Self::Plans => "Plans",
            Self::Settings => "Settings",
            Self::Program => "Program",
            Self::Log => "Log",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "What Left This Computer",
            Self::Plans => "Boards and Requests",
            Self::Settings => "Settings and Sign-ins",
            Self::Program => "Commands and Projects",
            Self::Log => "The Audit Log Itself",
            other => other.key(),
        }
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Outcome {
    #[default]
    Done,
    /// Another entry says how it ended.
    Started,
    Failed(String),
    /// Chevron or the user said no.
    Refused(String),
}

impl Outcome {
    pub fn of<T, E: ToString>(result: &Result<T, E>) -> Self {
        result.as_ref().err().map_or(Self::Done, |e| Self::Failed(e.to_string()))
    }
}

/// Something about an entry that the thread for writing works out, so that the window never waits for it.
#[derive(Debug)]
enum Detail {
    Plain(Json),
    /// Kept up to a limit, without passwords and keys.
    Text(String),
    /// Only the size and the checksum.
    Sum(Vec<u8>),
    File(PathBuf),
    /// How many lines are new, and how many are gone.
    Lines(String, String),
}

/// Something that has just happened.
#[derive(Debug)]
pub struct Note {
    at: DateTime<Local>,
    sort: Sort,
    what: String,
    about: String,
    project: String,
    /// `None` stands for the user.
    who: Option<String>,
    outcome: Outcome,
    details: Vec<(&'static str, Detail)>,
}

impl Note {
    pub fn new(sort: Sort, what: impl Into<String>) -> Self {
        Self { at: Local::now(), sort, what: what.into(), about: String::new(), project: String::new(), who: None, outcome: Outcome::Done, details: Vec::new() }
    }

    /// Only for pictures, which show a whole day at once.
    #[cfg(feature = "shot")]
    pub fn ago(mut self, minutes: i64) -> Self {
        self.at -= chrono::Duration::minutes(minutes);
        self
    }

    pub fn about(mut self, about: impl Into<String>) -> Self {
        self.about = about.into();
        self
    }

    /// The folder of the project, or its name if nobody knows more.
    pub fn of(mut self, project: impl Into<String>) -> Self {
        self.project = project.into();
        self
    }

    pub fn by(mut self, who: impl Into<String>) -> Self {
        self.who = Some(who.into());
        self
    }

    pub fn ended(mut self, outcome: Outcome) -> Self {
        self.outcome = outcome;
        self
    }

    /// Nothing is added for `null`, an empty text or an empty list.
    pub fn with(mut self, name: &'static str, value: impl Into<Json>) -> Self {
        let value = value.into();
        let empty = match &value {
            Json::Null => true,
            Json::String(s) => s.is_empty(),
            Json::Array(a) => a.is_empty(),
            _ => false,
        };
        if !empty {
            self.details.push((name, Detail::Plain(value)));
        }
        self
    }

    /// Names, of which only so many are kept.
    pub fn list(self, name: &'static str, all: impl IntoIterator<Item = String>) -> Self {
        let all: Vec<String> = all.into_iter().collect();
        let count = (all.len() > MAX_NAMES).then_some(all.len());
        self.with(name, all.into_iter().take(MAX_NAMES).collect::<Vec<_>>()).with("of these in all", count)
    }

    pub fn text(mut self, name: &'static str, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.details.push((name, Detail::Text(text)));
        }
        self
    }

    pub fn sum(mut self, bytes: Vec<u8>) -> Self {
        self.details.push(("", Detail::Sum(bytes)));
        self
    }

    pub fn file(mut self, path: impl Into<PathBuf>) -> Self {
        self.details.push(("", Detail::File(path.into())));
        self
    }

    pub fn lines(mut self, before: impl Into<String>, after: impl Into<String>) -> Self {
        self.details.push(("", Detail::Lines(before.into(), after.into())));
        self
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The same checksum that `sha256sum` prints.
pub fn checksum(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn checksum_of(path: &Path) -> std::io::Result<String> {
    let mut sum = Sha256::new();
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        match std::io::Read::read(&mut file, &mut buffer)? {
            0 => return Ok(hex(&sum.finalize())),
            n => sum.update(&buffer[..n]),
        }
    }
}

/// Take out what must not be written down, wherever it is.
fn clean(flow: &Flow, value: Json) -> Json {
    match value {
        Json::String(text) => Json::String(flow.clean(&text).text),
        Json::Array(all) => all.into_iter().map(|v| clean(flow, v)).collect(),
        Json::Object(all) => Json::Object(all.into_iter().map(|(k, v)| (k, clean(flow, v))).collect()),
        other => other,
    }
}

// ---- Entries

/// One entry, as it is in the database.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Entry {
    pub number: i64,
    /// The time in Greenwich, such as `2026-12-30T05:40:05.123Z`, which sorts well.
    pub at: String,
    /// How far the clock of this computer was from that, such as `-08:00`.
    pub zone: String,
    pub computer: String,
    /// The account on this computer.
    pub account: String,
    /// The user or the agent.
    pub who: String,
    pub program: String,
    /// The same for everything from one start of the program to its end.
    pub run: String,
    pub sort: String,
    pub what: String,
    pub about: String,
    pub project: String,
    pub outcome: String,
    /// Whatever else there is to know, as JSON.
    pub details: String,
    pub before: String,
    pub seal: String,
}

const COLUMNS: &str = "number, at, zone, computer, account, who, program, run, sort, what, about, project, outcome, details, before, seal";

impl Entry {
    fn read(row: &Row) -> Self {
        let text = |column| row.text(column);
        Self {
            number: row.number(0).unwrap_or_default(),
            at: text(1),
            zone: text(2),
            computer: text(3),
            account: text(4),
            who: text(5),
            program: text(6),
            run: text(7),
            sort: text(8),
            what: text(9),
            about: text(10),
            project: text(11),
            outcome: text(12),
            details: text(13),
            before: text(14),
            seal: text(15),
        }
    }

    /// Whether the log is on after this, if it is about that.
    fn turns(&self) -> Option<bool> {
        match self.what.as_str() {
            _ if self.sort != Sort::Log.key() => None,
            TURNED_ON => Some(true),
            TURNED_OFF => Some(false),
            _ => None,
        }
    }

    fn texts(&self) -> [&str; 15] {
        [&self.at, &self.zone, &self.computer, &self.account, &self.who, &self.program, &self.run, &self.sort, &self.what, &self.about, &self.project, &self.outcome, &self.details, &self.before, &self.seal]
    }

    /// The seal that fits what is in here. As a list in JSON, no two different entries look the same.
    fn right_seal(&self) -> String {
        let all = self.texts();
        checksum(json!([self.number, all[..14]]).to_string().as_bytes())
    }

    /// When it was, by the clock of the computer at that time.
    pub fn time(&self) -> Option<DateTime<chrono::FixedOffset>> {
        let time = DateTime::parse_from_rfc3339(&self.at).ok()?;
        let zone = self.zone.parse().ok()?;
        Some(time.with_timezone(&zone))
    }

    pub fn details(&self) -> Map<String, Json> {
        serde_json::from_str(&self.details).unwrap_or_default()
    }
}

/// What stays the same for all entries of one start of the program.
struct Origin {
    computer: String,
    account: String,
    program: String,
    run: String,
}

impl Origin {
    fn here() -> Self {
        let mut run = [0; 6];
        // Without luck there are only zeros, and the log is still right.
        _ = getrandom::fill(&mut run);
        // Pictures do not say whose computer they come from.
        let (computer, account) = if cfg!(feature = "shot") { ("desk-12".into(), "ana".into()) } else { (computer(), crate::team::user()) };
        Self { computer, account, program: concat!("Chevron ", env!("CARGO_PKG_VERSION")).into(), run: hex(&run) }
    }

    /// Work out what a note leaves to this thread, and leave out what must not be written down.
    fn entry(&self, note: Note, me: &str, flow: &Flow) -> Entry {
        let tidy = |text: &str| flow.clean(text).text;
        let mut details = Map::new();
        for (name, detail) in note.details {
            match detail {
                Detail::Plain(value) => _ = details.insert(name.into(), clean(flow, value)),
                Detail::Text(text) => {
                    let clean = tidy(&text);
                    match clean.char_indices().nth(MAX_TEXT) {
                        None => _ = details.insert(name.into(), clean.into()),
                        Some((end, _)) => {
                            details.insert(name.into(), format!("{}…", &clean[..end]).into());
                            details.insert(format!("{name}, all of it"), json!({ "bytes": text.len(), "sha256": checksum(text.as_bytes()) }));
                        }
                    }
                }
                Detail::Sum(bytes) => {
                    details.insert("bytes".into(), bytes.len().into());
                    details.insert("sha256".into(), checksum(&bytes).into());
                }
                Detail::File(path) => {
                    let Ok(about) = fs::metadata(&path) else { continue };
                    details.insert("bytes".into(), about.len().into());
                    if let Ok(time) = about.modified() {
                        details.insert("changed last".into(), DateTime::<Local>::from(time).to_rfc3339_opts(SecondsFormat::Secs, false).into());
                    }
                    if about.is_file() && about.len() <= MAX_SUM && let Ok(sum) = checksum_of(&path) {
                        details.insert("sha256".into(), sum.into());
                    }
                }
                Detail::Lines(before, after) => {
                    let all = compare(&before, &after);
                    let count = |kind| all.iter().filter(|l| l.kind == kind).count();
                    details.insert("lines added".into(), count(Kind::Added).into());
                    details.insert("lines removed".into(), count(Kind::Removed).into());
                }
            }
        }
        let (outcome, why) = match note.outcome {
            Outcome::Done => ("Done", None),
            Outcome::Started => ("Started", None),
            Outcome::Failed(why) => ("Failed", Some(why)),
            Outcome::Refused(why) => ("Refused", Some(why)),
        };
        if let Some(why) = why.filter(|w| !w.is_empty()) {
            details.insert("why".into(), tidy(&why).into());
        }
        Entry {
            at: note.at.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true),
            zone: note.at.format("%:z").to_string(),
            computer: self.computer.clone(),
            account: self.account.clone(),
            who: note.who.unwrap_or_else(|| me.to_owned()),
            program: self.program.clone(),
            run: self.run.clone(),
            sort: note.sort.key().into(),
            what: tidy(&note.what),
            about: tidy(&note.about),
            project: tidy(&note.project),
            outcome: outcome.into(),
            details: Json::Object(details).to_string(),
            ..Default::default()
        }
    }
}

/// What this computer is called in its network.
fn computer() -> String {
    #[cfg(windows)]
    return std::env::var("COMPUTERNAME").unwrap_or_default();
    #[cfg(not(windows))]
    std::process::Command::new("/bin/hostname").output().or_else(|_| std::process::Command::new("hostname").output()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

// ---- The database

/// Where the log is, and whether the organisation wants it.
#[derive(Clone, PartialEq, Debug)]
pub struct Book {
    pub file: PathBuf,
    /// Nobody can turn it off here.
    pub always: bool,
}

/// What to look for.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Question {
    pub words: String,
    pub sort: Option<Sort>,
    pub project: Option<String>,
    /// Nothing before this day, by the clock here.
    pub since: Option<NaiveDate>,
}

impl Question {
    /// The part after `WHERE`, and what belongs in the place of each question mark.
    fn condition(&self) -> (String, Vec<String>) {
        let (mut parts, mut values) = (vec!["1".to_owned()], Vec::new());
        if let Some(sort) = self.sort {
            parts.push("sort = ?".into());
            values.push(sort.key().to_owned());
        }
        if let Some(project) = &self.project {
            // What left this computer only knows the name.
            parts.push("project IN (?, ?)".into());
            values.extend([project.clone(), name_of(project).to_owned()]);
        }
        if let Some(day) = self.since
            && let Some(start) = day.and_hms_opt(0, 0, 0).and_then(|t| t.and_local_timezone(Local).earliest())
        {
            parts.push("at >= ?".into());
            values.push(start.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true));
        }
        for word in self.words.split_whitespace() {
            const PLACES: [&str; 8] = ["what", "about", "who", "project", "outcome", "details", "at", "seal"];
            parts.push(format!("({})", PLACES.map(|p| format!("{p} LIKE ? ESCAPE '\\'")).join(" OR ")));
            let word = word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            values.extend(PLACES.map(|_| format!("%{word}%")));
        }
        (parts.join(" AND "), values)
    }
}

/// What the page shows.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Found {
    pub on: bool,
    /// Somebody has turned it on at least once.
    pub begun: bool,
    /// The newest first.
    pub entries: Vec<Entry>,
    /// How many there are of these, and in the whole log.
    pub fitting: i64,
    pub all: i64,
    pub bytes: u64,
}

/// What is wrong with the log.
#[derive(Clone, PartialEq, Debug)]
pub enum Wrong {
    /// This entry is not as it was written.
    Changed(i64),
    /// These are gone, the first and the last of them.
    Missing(i64, i64),
}

impl Wrong {
    pub fn sentence(&self) -> String {
        match self {
            Self::Changed(n) => format!("Entry {n} is not as it was written."),
            Self::Missing(a, b) if a == b => format!("Entry {a} is gone."),
            Self::Missing(a, b) => format!("The entries from {a} to {b} are gone."),
        }
    }
}

/// Such as `1,234 entries`.
pub fn how_many(n: i64) -> String {
    grouped(n) + if n == 1 { " entry" } else { " entries" }
}

/// Such as `1,234`.
pub fn grouped(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[derive(Clone, PartialEq, Debug)]
pub struct Checked {
    pub count: i64,
    /// The number and the seal of the last entry. Whoever keeps them somewhere else can prove later that nothing
    /// before it was changed, even by somebody who made all the seals again.
    pub last: Option<(i64, String)>,
    pub wrong: Option<Wrong>,
}

impl Book {
    fn exists(&self) -> bool {
        self.file.exists()
    }

    fn create(&self) -> Result<Database, String> {
        let make = || {
            let folder = self.file.parent().unwrap_or(Path::new("."));
            #[cfg(unix)]
            {
                use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
                // Nobody else on this computer needs to read it.
                fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
                // One that is there already must not be opened here. Closing it again would take away the locks that
                // SQLite has on it in another thread, and then two could write at the same time.
                match fs::OpenOptions::new().create_new(true).append(true).mode(0o600).open(&self.file) {
                    Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
                    _ => Ok(()),
                }
            }
            #[cfg(not(unix))]
            fs::create_dir_all(folder)
        };
        make().map_err(|e| e.to_string())?;
        let base = Database::open(&self.file, Open::Create)?;
        // Making sure of it is a write like any other, and keeps other windows waiting. So look first.
        let parts = base.number("SELECT count(*) FROM sqlite_master WHERE name IN ('entry', 'no_update', 'no_delete', 'by_sort', 'by_project')", &[])?;
        if parts == Some(5) && base.number("PRAGMA user_version", &[])? == Some(FORM) {
            return Ok(base);
        }
        base.together(|| {
            let form = base.number("PRAGMA user_version", &[])?.unwrap_or_default();
            if form > FORM {
                return Err("A newer Chevron made this audit log. Update this one.".into());
            }
            base.run(
                "CREATE TABLE IF NOT EXISTS entry (
                    number INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, zone TEXT NOT NULL, computer TEXT NOT NULL,
                    account TEXT NOT NULL, who TEXT NOT NULL, program TEXT NOT NULL, run TEXT NOT NULL, sort TEXT NOT NULL,
                    what TEXT NOT NULL, about TEXT NOT NULL, project TEXT NOT NULL, outcome TEXT NOT NULL, details TEXT NOT NULL,
                    before TEXT NOT NULL, seal TEXT NOT NULL UNIQUE)",
                &[],
            )?;
            // SQLite itself says no to changes. The seals are for whoever takes these away first.
            for act in ["UPDATE", "DELETE"] {
                base.run(&format!("CREATE TRIGGER IF NOT EXISTS no_{} BEFORE {act} ON entry BEGIN SELECT RAISE(ABORT, 'Entries of the audit log stay as they are'); END", act.to_lowercase()), &[])?;
            }
            base.run("CREATE INDEX IF NOT EXISTS by_sort ON entry (sort, number)", &[])?;
            base.run("CREATE INDEX IF NOT EXISTS by_project ON entry (project, number)", &[])?;
            base.run(&format!("PRAGMA user_version = {FORM}"), &[])
        })?;
        Ok(base)
    }

    /// Whether somebody has turned it on, which only the log itself knows.
    fn is_on(&self, base: &Database) -> Result<bool, String> {
        let mut last = String::new();
        base.each("SELECT what FROM entry WHERE sort = ? AND what IN (?, ?) ORDER BY number DESC LIMIT 1", &[Value::Text(Sort::Log.key()), Value::Text(TURNED_ON), Value::Text(TURNED_OFF)], |row| {
            last = row.text(0);
            false
        })?;
        Ok(last == TURNED_ON)
    }

    /// Put entries behind the last one, all of them or none.
    fn add(&self, base: &Database, entries: &mut [Entry]) -> Result<(), String> {
        let (mut number, mut before) = (0, String::new());
        base.each("SELECT number, seal FROM entry ORDER BY number DESC LIMIT 1", &[], |row| {
            (number, before) = (row.number(0).unwrap_or_default(), row.text(1));
            false
        })?;
        // Numbers of entries that somebody has cut off are not given again, so that they stay missing.
        number = number.max(base.number("SELECT seq FROM sqlite_sequence WHERE name = 'entry'", &[])?.unwrap_or_default());
        for entry in entries {
            number += 1;
            (entry.number, entry.before) = (number, before);
            entry.seal = entry.right_seal();
            before = entry.seal.clone();
            let mut values = vec![Value::Number(number)];
            values.extend(entry.texts().map(Value::Text));
            base.run(&format!("INSERT INTO entry ({COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"), &values)?;
        }
        Ok(())
    }

    /// The newest entries that fit, and what there is to say about the log.
    pub fn find(&self, question: &Question, most: usize) -> Result<Found, String> {
        if !self.exists() {
            return Ok(Found::default());
        }
        let base = Database::open(&self.file, Open::Read)?;
        let (condition, values) = question.condition();
        let mut values: Vec<Value> = values.iter().map(|v| Value::Text(v)).collect();
        let fitting = base.number(&format!("SELECT count(*) FROM entry WHERE {condition}"), &values)?.unwrap_or_default();
        values.push(Value::Number(most as i64));
        let mut entries = Vec::new();
        base.each(&format!("SELECT {COLUMNS} FROM entry WHERE {condition} ORDER BY number DESC LIMIT ?"), &values, |row| {
            entries.push(Entry::read(row));
            true
        })?;
        let all = base.number("SELECT count(*) FROM entry", &[])?.unwrap_or_default();
        Ok(Found { on: self.is_on(&base)?, begun: all > 0, entries, fitting, all, bytes: fs::metadata(&self.file).map_or(0, |m| m.len()) })
    }

    /// Go through all entries that fit from the first to the last, some at a time.
    fn walk(&self, base: &Database, question: &Question, mut see: impl FnMut(Entry) -> Result<bool, String>) -> Result<(), String> {
        let (condition, texts) = question.condition();
        let mut last = 0;
        loop {
            let mut values: Vec<Value> = texts.iter().map(|v| Value::Text(v)).collect();
            values.extend([Value::Number(last), Value::Number(AT_ONCE as i64)]);
            let mut some = Vec::new();
            base.each(&format!("SELECT {COLUMNS} FROM entry WHERE {condition} AND number > ? ORDER BY number LIMIT ?"), &values, |row| {
                some.push(Entry::read(row));
                true
            })?;
            let Some(end) = some.last() else { return Ok(()) };
            last = end.number;
            for entry in some {
                if !see(entry)? {
                    return Ok(());
                }
            }
        }
    }

    /// Whether every entry is as it was written, and none is gone.
    pub fn check(&self) -> Result<Checked, String> {
        let mut out = Checked { count: 0, last: None, wrong: None };
        if !self.exists() {
            return Err("There is no audit log yet.".into());
        }
        let base = Database::open(&self.file, Open::Read)?;
        self.walk(&base, &Question::default(), |entry| {
            let (number, seal) = out.last.take().unwrap_or_default();
            out.wrong = if entry.number != number + 1 {
                Some(Wrong::Missing(number + 1, entry.number - 1))
            } else if entry.right_seal() != entry.seal {
                Some(Wrong::Changed(entry.number))
            } else if entry.before != seal {
                // This one is right, and was written after something else than what is there now.
                Some(Wrong::Changed(number))
            } else {
                None
            };
            out.count += 1;
            out.last = Some((entry.number, entry.seal));
            Ok(out.wrong.is_none())
        })?;
        // SQLite counts by itself, also what was cut off at the end.
        let given = base.number("SELECT seq FROM sqlite_sequence WHERE name = 'entry'", &[])?.unwrap_or_default();
        let last = out.last.as_ref().map_or(0, |l| l.0);
        if out.wrong.is_none() && given > last {
            // Somebody may have written in the meantime. Then there are entries after the last one now.
            let more = base.number("SELECT count(*) FROM entry WHERE number > ?", &[Value::Number(last)])?.unwrap_or_default();
            if more == 0 {
                out.wrong = Some(Wrong::Missing(last + 1, given));
            }
        }
        Ok(out)
    }

    /// Save the entries that fit as a table. Returns how many there were.
    pub fn export(&self, question: &Question, to: &Path, replace: bool) -> Result<usize, String> {
        let base = Database::open(&self.file, Open::Read)?;
        let file = if replace { fs::File::create(to) } else { fs::File::create_new(to) };
        let mut file = BufWriter::new(file.map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { "There is a file with this name already.".into() } else { e.to_string() })?);
        let mut count = 0;
        let mut write = |cells: &[&str]| {
            let line = cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(",");
            file.write_all(line.as_bytes()).and_then(|()| file.write_all(b"\r\n")).map_err(|e| e.to_string())
        };
        // Excel takes it for another alphabet without this mark at the start.
        write(&["\u{feff}number", "time", "time in Greenwich", "computer", "account", "who", "program", "run", "sort", "what", "about", "project", "outcome", "details", "seal before", "seal"])?;
        self.walk(&base, question, |entry| {
            let time = entry.time().map_or(String::new(), |t| t.format("%Y-%m-%d %H:%M:%S").to_string());
            let number = entry.number.to_string();
            let [at, _, computer, account, who, program, run, sort, what, about, project, outcome, details, before, seal] = entry.texts();
            write(&[&number, &time, at, computer, account, who, program, run, sort, what, about, project, outcome, details, before, seal])?;
            count += 1;
            Ok(true)
        })?;
        file.flush().map_err(|e| e.to_string())?;
        Ok(count)
    }
}

/// A cell of a table. Excel would calculate with a text that starts like a formula, so that one gets a mark.
fn cell(text: &str) -> String {
    let mark = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    if text.contains([',', '"', '\n', '\r']) || !mark.is_empty() { format!("\"{mark}{}\"", text.replace('"', "\"\"")) } else { text.to_owned() }
}

// ---- Writing

enum Job {
    Note(Box<Note>),
    Turn { on: bool, who: String },
    /// Say so when everything before this is written, or could not be.
    Finish(Sender<bool>),
}

#[derive(Default)]
struct State {
    /// The last entries were wanted. Before the first one, nobody knows.
    on: AtomicBool,
    /// Since when nobody wants any entries.
    off: Mutex<Option<Instant>>,
    /// Somebody has turned it on or off, and the thread has not got to it yet. What happens now counts already.
    turning: AtomicU64,
    /// Changes with every entry, so that the page knows when to look again.
    written: AtomicU64,
    trouble: Mutex<Option<String>>,
    /// The user's name.
    me: Mutex<String>,
}

struct Desk {
    book: Book,
    jobs: Sender<Job>,
    state: Arc<State>,
}

/// The way into the log. It is there from the start, but only writes once somebody has turned the log on. An empty
/// one writes nothing at all, which tests rely on.
#[derive(Clone, Default)]
pub struct Log(Option<Arc<Desk>>);

impl Log {
    /// `flow` knows what must not be written down. `wake` is called after each piece of news.
    pub fn new(book: Book, me: String, flow: Flow, wake: impl Fn() + Send + 'static) -> Self {
        let (jobs, inbox) = channel();
        let state = Arc::new(State { me: Mutex::new(me), ..Default::default() });
        let clerk = Clerk { book: book.clone(), flow, state: state.clone(), origin: None, waiting: Vec::new(), lost: 0, seen: false };
        thread::spawn(move || clerk.work(&inbox, wake));
        Self(Some(Arc::new(Desk { book, jobs, state })))
    }

    pub fn book(&self) -> Option<&Book> {
        self.0.as_ref().map(|d| &d.book)
    }

    /// Whether it is worth it to put a note together.
    pub fn listens(&self) -> bool {
        self.0.as_ref().is_some_and(|d| d.state.turning.load(Ordering::SeqCst) > 0 || lock(&d.state.off).is_none_or(|since| since.elapsed() > OFF_FOR))
    }

    pub fn add(&self, note: Note) {
        if let Some(desk) = self.0.as_ref().filter(|_| self.listens()) {
            _ = desk.jobs.send(Job::Note(Box::new(note)));
        }
    }

    pub fn turn(&self, on: bool) {
        if let Some(desk) = &self.0 {
            desk.state.turning.fetch_add(1, Ordering::SeqCst);
            _ = desk.jobs.send(Job::Turn { on, who: lock(&desk.state.me).clone() });
        }
    }

    /// What the user is called from now on.
    pub fn call_me(&self, name: String) {
        if let Some(desk) = &self.0 {
            *lock(&desk.state.me) = name;
        }
    }

    /// Wait until everything is written, but not longer than this. Returns whether it is.
    pub fn finish(&self, patience: Duration) -> bool {
        let Some(desk) = &self.0 else { return true };
        let (done, wait) = channel();
        desk.jobs.send(Job::Finish(done)).is_ok() && wait.recv_timeout(patience) == Ok(true)
    }

    pub fn is_on(&self) -> bool {
        self.0.as_ref().is_some_and(|d| d.state.on.load(Ordering::Relaxed))
    }

    /// A number that is different after new entries.
    pub fn written(&self) -> u64 {
        self.0.as_ref().map_or(0, |d| d.state.written.load(Ordering::Relaxed))
    }

    /// Why nothing can be written at the moment.
    pub fn trouble(&self) -> Option<String> {
        self.0.as_ref().and_then(|d| lock(&d.state.trouble).clone())
    }
}

/// Everything that leaves this computer is on record here, too.
impl dataflow::Witness for Log {
    fn see(&self, entry: &dataflow::Entry) {
        let note = match (entry.kind, &entry.refused) {
            // This is the other way round. How it ended comes with the download itself.
            (dataflow::Kind::Here, None) => Note::new(Sort::Files, "Began a download"),
            (dataflow::Kind::Here, Some(_)) => Note::new(Sort::Files, "Kept from this computer"),
            (kind, None) => Note::new(Sort::Left, format!("Sent to {}", kind.plural())),
            (kind, Some(_)) => Note::new(Sort::Left, format!("Kept from {}", kind.plural())),
        };
        let note = note.about(&entry.to).of(&entry.project).list("what", entry.what.clone()).with("how many", entry.count).with("bytes", entry.size);
        let note = note.with("left out", json!(entry.left_out).as_object().filter(|l| !l.is_empty()).cloned().map(Json::Object));
        self.add(note.ended(entry.refused.clone().map_or(Outcome::Done, Outcome::Refused)));
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes down what arrives, in a thread of its own.
struct Clerk {
    book: Book,
    flow: Flow,
    state: Arc<State>,
    origin: Option<Origin>,
    /// What could not be written yet.
    waiting: Vec<Entry>,
    /// How many had to be given up.
    lost: usize,
    /// The log was there and on. If it is gone all of a sudden, somebody took it away.
    seen: bool,
}

impl Clerk {
    fn work(mut self, inbox: &Receiver<Job>, wake: impl Fn()) {
        loop {
            let first = if self.waiting.is_empty() { inbox.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { inbox.recv_timeout(TRY_AGAIN) };
            let mut finished = Vec::new();
            match first {
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
                // Whatever has arrived by now is written in one go.
                Ok(first) => {
                    for job in std::iter::once(first).chain(inbox.try_iter()) {
                        match job {
                            Job::Note(note) => {
                                let entry = self.entry(*note);
                                self.waiting.push(entry);
                            }
                            Job::Turn { on, who } => self.turn(on, who),
                            Job::Finish(done) => finished.push(done),
                        }
                    }
                }
            }
            let result = self.write();
            let written = result.is_ok();
            let news = !matches!(result, Ok(false));
            // Whoever waited may look for trouble right away.
            let before = std::mem::replace(&mut *lock(&self.state.trouble), result.err());
            for done in finished {
                _ = done.send(written);
            }
            if news || before.is_some() {
                wake();
            }
        }
    }

    fn entry(&mut self, note: Note) -> Entry {
        let me = lock(&self.state.me).clone();
        self.origin.get_or_insert_with(Origin::here).entry(note, &me, &self.flow)
    }

    fn turn(&mut self, on: bool, who: String) {
        if on || !self.book.always {
            let entry = self.entry(Note::new(Sort::Log, if on { TURNED_ON } else { TURNED_OFF }).by(who));
            self.waiting.push(entry);
            *lock(&self.state.off) = None;
        }
        self.state.turning.fetch_sub(1, Ordering::SeqCst);
    }

    /// Write what waits. Returns whether anything is new.
    fn write(&mut self) -> Result<bool, String> {
        if self.waiting.is_empty() {
            return Ok(false);
        }
        let turns = self.waiting.iter().any(|e| e.turns().is_some());
        // Without the file, nobody has ever turned it on.
        if !self.book.exists() && !turns && !self.book.always && !self.seen {
            return Ok(self.drop_all());
        }
        let result = self.write_now();
        if result.is_err() {
            let extra = self.waiting.len().saturating_sub(MAX_WAITING);
            self.waiting.drain(..extra);
            self.lost += extra;
        }
        result
    }

    fn drop_all(&mut self) -> bool {
        self.waiting.clear();
        *lock(&self.state.off) = Some(Instant::now());
        self.state.on.store(false, Ordering::Relaxed);
        false
    }

    fn write_now(&mut self) -> Result<bool, String> {
        let gone = self.seen && !self.book.exists();
        let base = self.book.create()?;
        base.run("PRAGMA synchronous = FULL", &[])?;
        let was_on = self.book.is_on(&base)?;
        // Only what happened while it was on.
        let mut on = was_on || self.book.always || gone;
        self.waiting.retain(|e| match e.turns() {
            Some(turned) => {
                on = turned;
                true
            }
            None => on,
        });
        if self.waiting.is_empty() {
            self.seen = false;
            return Ok(self.drop_all());
        }
        let mut entries = Vec::new();
        if gone {
            entries.push(self.entry(Note::new(Sort::Log, TURNED_ON).with("reason", "The file with the audit log was gone, so a new one begins here.")));
        } else if !was_on && self.book.always {
            entries.push(self.entry(Note::new(Sort::Log, TURNED_ON).with("reason", "Your organisation wants it.")));
        }
        if self.lost > 0 {
            let what = Note::new(Sort::Log, "Lost entries that could not be written").with("how many", self.lost);
            entries.push(self.entry(what));
        }
        entries.append(&mut self.waiting.clone());
        base.together(|| self.book.add(&base, &mut entries))?;
        self.seen = self.book.is_on(&base)?;
        *lock(&self.state.off) = (!self.seen).then(Instant::now);
        self.state.on.store(self.seen, Ordering::Relaxed);
        self.waiting.clear();
        self.lost = 0;
        self.state.written.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::machine::tests::TempDir;
    use dataflow::Rules;

    /// A log in this folder that belongs to Ana.
    pub fn log_in(dir: &TempDir) -> Log {
        Log::new(book_in(dir), "Ana".into(), Flow::new(Rules::default(), None), || {})
    }

    pub fn book_in(dir: &TempDir) -> Book {
        Book { file: dir.0.join("Audit").join("audit.sqlite"), always: false }
    }

    fn note(what: &str) -> Note {
        Note::new(Sort::Files, what)
    }

    fn all(book: &Book) -> Vec<Entry> {
        let mut entries = book.find(&Question::default(), 10_000).unwrap().entries;
        entries.reverse();
        entries
    }

    fn whats(book: &Book) -> Vec<String> {
        all(book).into_iter().map(|e| e.what).collect()
    }

    #[test]
    fn nothing_is_written_until_somebody_turns_it_on() {
        let dir = TempDir::new();
        let (log, book) = (log_in(&dir), book_in(&dir));
        log.add(note("Early"));
        assert!(log.finish(Duration::from_secs(20)) && !book.exists() && !dir.0.join("Audit").exists());
        assert_eq!(book.find(&Question::default(), 10).unwrap(), Found::default());
        log.turn(true);
        log.add(note("First"));
        log.add(note("Second").by("Codex").ended(Outcome::Failed("The disk is full".into())));
        log.turn(false);
        log.add(note("Late"));
        assert!(log.finish(Duration::from_secs(20)));
        assert_eq!(whats(&book), [TURNED_ON, "First", "Second", TURNED_OFF]);
        let entries = all(&book);
        assert!(entries.iter().map(|e| e.who.as_str()).eq(["Ana", "Ana", "Codex", "Ana"]));
        assert_eq!((entries[2].outcome.as_str(), entries[2].details()["why"].as_str()), ("Failed", Some("The disk is full")));
        assert!(!entries[0].account.is_empty() && !entries[0].computer.is_empty() && entries[0].program.starts_with("Chevron ") && entries[0].run.len() == 12);
        assert!(entries[0].time().is_some_and(|t| (Local::now().timestamp() - t.timestamp()).abs() < 60 && t.offset() == Local::now().fixed_offset().offset()));
        let found = book.find(&Question::default(), 2).unwrap();
        assert!(!found.on && found.begun && (found.fitting, found.all, found.entries.len()) == (4, 4, 2) && found.bytes > 0);
        // A window that has just heard that it is off asks again soon.
        assert!(!log.listens());
        log_in(&dir).turn(true);
        thread::sleep(OFF_FOR + Duration::from_millis(50));
        assert!(log.listens());
        assert!(Log::default().finish(Duration::ZERO) && !Log::default().listens());
    }

    #[test]
    fn the_organisation_can_keep_it_on() {
        let dir = TempDir::new();
        let book = Book { always: true, ..book_in(&dir) };
        let log = Log::new(book.clone(), "Ana".into(), Flow::default(), || {});
        log.turn(false);
        log.add(note("First"));
        log.turn(false);
        log.add(note("Second"));
        assert!(log.finish(Duration::from_secs(20)));
        assert_eq!(whats(&book), [TURNED_ON, "First", "Second"]);
        assert_eq!(all(&book)[0].details()["reason"], "Your organisation wants it.");
    }

    #[test]
    fn details_are_worked_out_and_nothing_secret_is_kept() {
        let dir = TempDir::new();
        let (log, book) = (log_in(&dir), book_in(&dir));
        let file = dir.0.join("cases.csv");
        fs::write(&file, "week,cases\n1,3\n").unwrap();
        let code = format!("password = 'hunter2'\n{}", "é".repeat(MAX_TEXT));
        log.turn(true);
        log.add(note("Run password = 'hunter2'").about("token = 'hunter2'").text("code", &code).text("short", "x <- 1").with("nothing", "").with("line", 3));
        log.add(note("Save").sum(b"abc".to_vec()).lines("a\nb\nc\n", "a\nx\ny\nc\n"));
        log.add(note("Open").file(&file).list("names", (0..250).map(|n| n.to_string())));
        log.add(note("Gone").file(dir.0.join("nothing.csv")));
        assert!(log.finish(Duration::from_secs(20)));
        assert!(!String::from_utf8_lossy(&fs::read(&book.file).unwrap()).contains("hunter2"));
        let entries = all(&book);
        let details: Vec<_> = entries.iter().map(Entry::details).collect();
        assert_eq!(details[1]["code"].as_str().unwrap().chars().count(), MAX_TEXT + 1);
        assert_eq!(details[1]["code, all of it"]["bytes"], code.len());
        assert_eq!(details[1]["code, all of it"]["sha256"], checksum(code.as_bytes()));
        assert!(details[1]["short"] == "x <- 1" && details[1]["line"] == 3 && !details[1].contains_key("nothing"));
        // What `printf abc | sha256sum` says.
        assert_eq!(details[2]["sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!((&details[2]["bytes"], &details[2]["lines added"], &details[2]["lines removed"]), (&json!(3), &json!(2), &json!(1)));
        assert_eq!(details[3]["sha256"], checksum(b"week,cases\n1,3\n"));
        assert!(details[3]["names"].as_array().unwrap().len() == MAX_NAMES && details[3]["of these in all"] == 250);
        assert!(details[4].is_empty());
    }

    #[test]
    fn whoever_changes_something_is_found_out() {
        let dir = TempDir::new();
        let (log, book) = (log_in(&dir), book_in(&dir));
        assert!(book.check().is_err());
        log.turn(true);
        (2..=6).for_each(|n| log.add(note(&format!("Entry {n}"))));
        assert!(log.finish(Duration::from_secs(20)));
        let good = fs::read(&book.file).unwrap();
        let checked = book.check().unwrap();
        assert_eq!((checked.count, checked.wrong.clone(), checked.last.clone().unwrap().0), (6, None, 6));
        let last = checked.last.unwrap().1;
        assert_eq!(book.find(&Question { words: last[..20].into(), ..Default::default() }, 5).unwrap().entries[0].number, 6, "the seal finds its entry");

        let base = Database::open(&book.file, Open::Write).unwrap();
        for command in ["UPDATE entry SET who = 'Ben' WHERE number = 3", "DELETE FROM entry"] {
            assert!(base.run(command, &[]).unwrap_err().contains("stay as they are"), "{command}");
        }
        drop(base);
        let after = |commands: &[&str]| {
            fs::write(&book.file, &good).unwrap();
            let base = Database::open(&book.file, Open::Write).unwrap();
            for command in ["DROP TRIGGER no_update", "DROP TRIGGER no_delete"].iter().chain(commands) {
                base.run(command, &[]).unwrap();
            }
            drop(base);
            book.check().unwrap().wrong
        };
        assert_eq!(after(&[]), None);
        for column in COLUMNS.split(", ").skip(1) {
            let wrong = after(&[&format!("UPDATE entry SET {column} = 'x' WHERE number = 3")]);
            assert_eq!(wrong, Some(Wrong::Changed(3)), "{column}");
        }
        assert_eq!(after(&["DELETE FROM entry WHERE number IN (3, 4)"]), Some(Wrong::Missing(3, 4)));
        assert_eq!(after(&["DELETE FROM entry WHERE number < 3"]), Some(Wrong::Missing(1, 2)));
        assert_eq!(after(&["DELETE FROM entry WHERE number > 4"]), Some(Wrong::Missing(5, 6)));
        assert_eq!(after(&["DELETE FROM entry"]), Some(Wrong::Missing(1, 6)));
        assert_eq!(after(&["DELETE FROM entry WHERE number = 3", "UPDATE entry SET number = number - 1 WHERE number > 3"]), Some(Wrong::Changed(3)));

        // Even one with a seal that fits it was not there when the next one was written.
        fs::write(&book.file, &good).unwrap();
        let mut forged = all(&book);
        forged[2].who = "Ben".into();
        let seal = forged[2].right_seal();
        assert_eq!(after(&[&format!("UPDATE entry SET who = 'Ben', seal = '{seal}' WHERE number = 3")]), Some(Wrong::Changed(3)));
        // What was cut off stays missing, also after new entries.
        after(&["DELETE FROM entry WHERE number > 4"]);
        log.add(note("Later"));
        assert!(log.finish(Duration::from_secs(20)));
        assert_eq!((all(&book).last().unwrap().number, book.check().unwrap().wrong), (7, Some(Wrong::Missing(5, 6))));
    }

    #[test]
    fn a_log_that_is_gone_or_cannot_be_written_does_not_go_unnoticed() {
        let dir = TempDir::new();
        let (log, book) = (log_in(&dir), book_in(&dir));
        log.turn(true);
        assert!(log.finish(Duration::from_secs(20)));
        fs::remove_file(&book.file).unwrap();
        log.add(note("After that"));
        assert!(log.finish(Duration::from_secs(20)));
        assert_eq!(whats(&book), [TURNED_ON, "After that"]);
        assert!(all(&book)[0].details()["reason"].as_str().unwrap().contains("was gone"));

        // Something else is in its place, and what happens waits until it is right again.
        let good = fs::read(&book.file).unwrap();
        fs::write(&book.file, "This is a letter and no database. ".repeat(40)).unwrap();
        log.add(note("Waits"));
        assert!(!log.finish(Duration::from_secs(20)));
        assert!(log.trouble().unwrap().contains("not a database"), "{:?}", log.trouble());
        fs::write(&book.file, good).unwrap();
        log.add(note("Goes on"));
        assert!(log.finish(Duration::from_secs(20)) && log.trouble().is_none());
        assert_eq!(whats(&book), [TURNED_ON, "After that", "Waits", "Goes on"]);
        assert_eq!(book.check().unwrap().wrong, None);
    }

    #[test]
    fn several_windows_and_agents_write_into_one_chain() {
        let dir = TempDir::new();
        let book = book_in(&dir);
        let logs: Vec<Log> = (0..4).map(|_| log_in(&dir)).collect();
        logs[0].turn(true);
        assert!(logs[0].finish(Duration::from_secs(20)));
        thread::scope(|scope| {
            for log in &logs {
                scope.spawn(|| {
                    for n in 0..30 {
                        log.add(note(&n.to_string()));
                        if n % 7 == 0 {
                            assert!(log.finish(Duration::from_secs(60)));
                        }
                    }
                    assert!(log.finish(Duration::from_secs(60)));
                });
            }
        });
        let checked = book.check().unwrap();
        assert_eq!((checked.count, checked.wrong), (121, None));
        let runs: std::collections::HashSet<String> = all(&book).into_iter().map(|e| e.run).collect();
        assert_eq!(runs.len(), 4);
    }

    #[test]
    fn questions_and_tables() {
        let dir = TempDir::new();
        let (log, book) = (log_in(&dir), book_in(&dir));
        log.turn(true);
        log.add(note("Saved a file").about("/work/Flu/a_b.R").of("/work/Flu").with("note", "50% \"done\""));
        log.add(Note::new(Sort::Code, "Ran code").about("=1+1").of("/work/Air").text("code", "x <- 1\ny"));
        log.add(Note::new(Sort::Left, "Sent to agents").of("Flu").by("Codex"));
        assert!(log.finish(Duration::from_secs(20)));
        let find = |q: Question| book.find(&q, 10).unwrap().entries.into_iter().map(|e| e.number).collect::<Vec<_>>();
        let words = |w: &str| find(Question { words: w.into(), ..Default::default() });
        assert_eq!(words(""), [4, 3, 2, 1]);
        assert_eq!((words("SAVED a_b"), words("aXb"), words("50%"), words("%"), words("codex sent"), words("nobody")), (vec![2], vec![], vec![2], vec![2], vec![4], vec![]));
        assert_eq!(find(Question { sort: Some(Sort::Code), ..Default::default() }), [3]);
        assert_eq!(find(Question { project: Some("/work/Flu".into()), ..Default::default() }), [4, 2]);
        let today = Local::now().date_naive();
        assert_eq!(find(Question { since: Some(today), ..Default::default() }).len(), 4);
        assert_eq!(find(Question { since: today.succ_opt(), ..Default::default() }).len(), 0);

        let to = dir.0.join("log.csv");
        assert_eq!(book.export(&Question { words: "ran code".into(), ..Default::default() }, &to, false), Ok(1));
        let text = fs::read_to_string(&to).unwrap();
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert!(lines.len() == 3 && lines[0].starts_with("\u{feff}number,time,") && lines[0].ends_with(",seal"));
        assert!(lines[1].starts_with("3,") && lines[1].contains(",Ran code,\"'=1+1\",/work/Air,Done,\"{\"\"code\"\":\"\"x <- 1\\ny\"\"}\","), "{text}");
        assert!(book.export(&Question::default(), &to, false).is_err());
        assert_eq!(book.export(&Question::default(), &to, true), Ok(4));
    }

    #[test]
    fn a_long_log_is_checked_in_pieces() {
        let dir = TempDir::new();
        let book = book_in(&dir);
        let base = book.create().unwrap();
        let mut entries: Vec<Entry> = (0..AT_ONCE * 2 + 5).map(|n| Entry { what: n.to_string(), ..Default::default() }).collect();
        base.together(|| book.add(&base, &mut entries)).unwrap();
        let checked = book.check().unwrap();
        assert_eq!((checked.count, checked.wrong), (AT_ONCE as i64 * 2 + 5, None));
        base.run("PRAGMA user_version = 9", &[]).unwrap();
        assert!(book.create().is_err_and(|e| e.contains("newer Chevron")));
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_on_this_computer_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let (log, book) = (log_in(&dir), book_in(&dir));
        log.turn(true);
        assert!(log.finish(Duration::from_secs(20)));
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&book.file), mode(book.file.parent().unwrap())), (0o600, 0o700));
    }
}
