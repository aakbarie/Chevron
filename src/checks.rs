//! Checks what an agent proposes before the user decides about it.
//!
//! Reading comes first: R and Python say whether they understand the new code, and nothing of it runs. The tests of
//! the project do run it, so they start only when the user wants that, for one change or for a project from then on.
//! They run on a copy of the project that has the changes in it. Tests that fail there run once more on a copy
//! without the changes, which tells apart what the agent broke and what was broken before. On a Mac they are kept in,
//! see `locked`.
//!
//! Rust has a file of its own, because it compiles everything first and Chevron has no session for it.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use dataflow::Sort;
use eframe::egui::Context;

use crate::agent::{Change, Kind, Task, Verdict, Who};
use crate::app::{App, Event};
use crate::chunks;
use crate::delivery;
use crate::document::file_name;
use crate::explorer::name_of;
use crate::locked::{self, Room};
use crate::folder::is_far;
use crate::machine::{Machine, hidden};
use crate::memory::same_path;
use crate::notebook;
use crate::session::{Language, escape, unescape, usable};

/// Agents often send several proposals in a row. This long after the last one, the checks begin.
const CALM: Duration = Duration::from_millis(700);
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// Copies that a crash has left behind are taken away after this.
const KEPT: Duration = Duration::from_secs(24 * 3600);
const MAX_FILES: usize = 20_000;
const MAX_FILE: u64 = 50 * 1024 * 1024;
const MAX_ALL: u64 = 1024 * 1024 * 1024;
/// More than this is nothing to read.
const MAX_TESTS: usize = 20_000;
/// So that an agent does not look for a mistake where there is none.
const KEPT_IN: &str = "The tests ran without the network, and with no files but a copy of the project.";
const LANGUAGES: [Language; 2] = [Language::R, Language::Python];

/// What is known about the changes of a task.
#[derive(Default)]
pub struct Report {
    /// The proposals that `wrong` is about.
    read: Vec<String>,
    /// What keeps a file from being understood at all.
    pub wrong: Vec<Fault>,
    /// Files that run, or decide what runs, when Rust builds the project.
    pub runs: Vec<String>,
    /// Whether the project has any tests. `None` until somebody has looked.
    pub has_tests: Option<bool>,
    pub tests: Option<Tests>,
}

/// One run of the tests.
pub struct Tests {
    id: u64,
    /// The proposals that were in the copy.
    about: Vec<String>,
    pub state: State,
    /// Such as “testthat 3.3.0, R 4.6.2”.
    pub tools: Vec<String>,
    pub all: Vec<Test>,
    /// What a tool for style says about new lines.
    pub remarks: Vec<Fault>,
    /// Files that may hold data, and so are not in the copy.
    pub left_out: Vec<String>,
    /// Packages that the tests cannot do without.
    pub lacks: Vec<String>,
    /// What does not compile, and whether that was so before.
    pub broken: Vec<Fault>,
    pub broken_before: bool,
    /// Without the network, and without other files.
    pub locked: bool,
    /// All of it could be compiled, for a language that needs that.
    compiles: bool,
    /// So many of all parts are built, while that goes on.
    built: Option<(usize, usize)>,
    began: Instant,
    pub took: Duration,
    brake: Arc<Brake>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Copying,
    Running,
    /// What failed runs again without the changes.
    Comparing,
    Done,
    Stopped,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Test {
    pub name: String,
    pub file: String,
    /// Counted from 1. `None` if nobody knows.
    pub line: Option<usize>,
    pub outcome: Outcome,
    pub message: String,
    /// It fails without the changes, too.
    pub before: bool,
}

/// Something about a line of a file.
#[derive(Clone, PartialEq, Debug)]
pub struct Fault {
    pub file: String,
    pub line: usize,
    pub text: String,
}

/// How serious the news is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Good,
    Bad,
    /// It does not say anything about the changes.
    Plain,
}

impl Tests {
    pub fn runs(&self) -> bool {
        matches!(self.state, State::Copying | State::Running | State::Comparing)
    }

    fn count(&self, what: impl Fn(&Test) -> bool) -> usize {
        self.all.iter().filter(|t| what(t)).count()
    }

    /// Those that the changes broke, and then those that were broken before.
    pub fn failures(&self) -> Vec<&Test> {
        let mut out: Vec<&Test> = self.all.iter().filter(|t| t.outcome == Outcome::Failed).collect();
        out.sort_by_key(|t| t.before);
        out
    }

    /// The result in a sentence.
    pub fn verdict(&self) -> (String, Tone) {
        let ran = self.count(|t| t.outcome != Outcome::Skipped);
        let new = self.count(|t| t.outcome == Outcome::Failed && !t.before);
        let old = self.count(|t| t.outcome == Outcome::Failed && t.before);
        let tests = |n: usize| format!("{n} test{}", if n == 1 { "" } else { "s" });
        match &self.state {
            State::Copying => return ("Copying the project…".into(), Tone::Plain),
            State::Running if let Some((done, all)) = self.built => return (format!("Building, {done} of {all} parts are done…"), Tone::Plain),
            State::Running if self.all.is_empty() => return ("Starting the tests…".into(), Tone::Plain),
            State::Running if new > 0 => return (format!("{} so far, {new} of them failed", tests(ran)), Tone::Plain),
            State::Running => return (format!("{} passed so far", tests(ran)), Tone::Plain),
            State::Comparing if !self.broken.is_empty() => return ("Looking whether it compiled before…".into(), Tone::Plain),
            State::Comparing => return ("Looking whether these failed before, too…".into(), Tone::Plain),
            State::Stopped => return ("You stopped the tests.".into(), Tone::Plain),
            State::Failed(_) => return ("The tests could not run.".into(), Tone::Bad),
            State::Done if !self.broken.is_empty() && self.broken_before => return ("It does not compile, and did not before this change.".into(), Tone::Plain),
            State::Done if !self.broken.is_empty() => return ("It does not compile with this change.".into(), Tone::Bad),
            State::Done if !self.lacks.is_empty() && ran == 0 => return (format!("The tests need {}, which is not installed.", self.lacks.join(" and ")), Tone::Bad),
            State::Done if self.all.is_empty() && self.compiles => return ("It compiles, but there was no test to run.".into(), Tone::Plain),
            State::Done if self.all.is_empty() => return ("There was no test to run.".into(), Tone::Plain),
            State::Done => {}
        }
        match (new, old) {
            (0, 0) if ran == 0 => ("Every test was skipped.".into(), Tone::Plain),
            (0, 0) if ran == 1 => ("The only test passes with this change.".into(), Tone::Good),
            (0, 0) => (format!("All {ran} tests pass with this change."), Tone::Good),
            (0, _) => (format!("Nothing new fails. {old} of {} failed before, too.", tests(ran)), Tone::Good),
            (1, 0) if ran == 1 => ("The only test fails with this change.".into(), Tone::Bad),
            (_, 0) => (format!("{new} of {ran} tests fail{} with this change.", if new == 1 { "s" } else { "" }), Tone::Bad),
            (_, _) => (format!("{new} of {ran} tests fail{} because of this change, and {old} failed before.", if new == 1 { "s" } else { "" }), Tone::Bad),
        }
    }

    pub fn skipped(&self) -> usize {
        self.count(|t| t.outcome == Outcome::Skipped)
    }

    /// Whether something went wrong that may only be missing because the tests are kept in.
    pub fn may_miss_something(&self) -> bool {
        matches!(self.state, State::Failed(_)) || !self.broken.is_empty() || self.count(|t| t.outcome == Outcome::Failed) > 0
    }

    /// What does not compile because of the changes.
    fn newly_broken(&self) -> &[Fault] {
        if self.broken_before { &[] } else { &self.broken }
    }
}

impl Drop for Tests {
    fn drop(&mut self) {
        self.brake.pull();
    }
}

impl Report {
    /// The last run, if it was about what is on the table now.
    pub fn fits(&self, stands: &[String]) -> Option<&Tests> {
        self.tests.as_ref().filter(|t| t.about == stands)
    }

    /// What an agent may know without asking. Messages can have values from data in them, so it only gets names.
    fn for_agent(&self, stands: &[String]) -> Option<String> {
        let mut out: Vec<String> = Vec::new();
        for fault in &self.wrong {
            out.push(format!("{} cannot be read: line {}, {}", fault.file, fault.line, fault.text));
        }
        if let Some(tests) = self.fits(stands).filter(|t| t.state == State::Done) {
            out.push(tests.verdict().0);
            out.extend(tests.newly_broken().iter().map(|b| format!("{}, line {}: {}", b.file, b.line, b.text)));
            out.extend(tests.failures().iter().filter(|t| !t.before).map(|t| format!("Fails: {} ({})", t.name, t.place())));
            out.extend(tests.remarks.iter().map(|r| format!("{}, line {}: {}", r.file, r.line, r.text)));
            out.extend(Some(KEPT_IN.to_owned()).filter(|_| tests.locked && tests.may_miss_something()));
        }
        (!out.is_empty()).then(|| out.join("\n"))
    }
}

impl Test {
    /// Such as “tests/testthat/test-weeks.R:12”.
    pub fn place(&self) -> String {
        self.line.map_or(self.file.clone(), |line| format!("{}:{line}", self.file))
    }
}

/// Which files have hidden characters, in one sentence.
pub fn hidden_in(found: &[Fault]) -> Option<String> {
    let mut files: Vec<&str> = found.iter().map(|f| f.file.as_str()).collect();
    files.dedup();
    match files[..] {
        [] => None,
        [one] => Some(format!("{} has hidden characters in it.", file_name(one))),
        _ => Some(format!("{} files have hidden characters in them.", files.len())),
    }
}

impl Task {
    /// The proposals that are accepted or may still be. What was found out counts for exactly these.
    pub fn stands(&self) -> Vec<String> {
        self.changes.iter().filter(|c| c.verdict != Verdict::Rejected).flat_map(|c| c.letters.iter().cloned()).collect()
    }

    /// Characters that nobody would see, in what may still be accepted.
    pub fn hidden(&self) -> Vec<Fault> {
        self.changes.iter().filter(|c| matches!(c.verdict, Verdict::Waiting | Verdict::Saving)).flat_map(Change::hidden).collect()
    }

    /// What the checks say about the proposals, in one sentence.
    pub fn checked(&self) -> Option<(String, Tone)> {
        let wrong = self.checks.wrong.first().map(|w| (format!("{} has a mistake in it.", file_name(&w.file)), Tone::Bad));
        wrong.or_else(|| hidden_in(&self.hidden()).map(|text| (text, Tone::Bad))).or_else(|| self.checks.fits(&self.stands()).filter(|t| t.state != State::Stopped).map(Tests::verdict))
    }

    /// What the checks have said about one of them, for the history. If it was accepted, that has to be about
    /// exactly what stands. If it was not, others may have been rejected a moment ago.
    pub fn checked_for(&self, change: &Change, accepted: bool) -> Option<String> {
        if self.checks.wrong.iter().any(|w| w.file == change.name) {
            return Some(format!("{} has a mistake in it.", file_name(&change.name)));
        }
        let tests = self.checks.tests.as_ref().filter(|t| t.state == State::Done);
        let fits = |t: &&Tests| if accepted { self.checks.fits(&self.stands()).is_some() } else { change.letters.iter().all(|l| t.about.contains(l)) };
        let said: Vec<String> = hidden_in(&change.hidden()).into_iter().chain(tests.filter(fits).map(|t| t.verdict().0)).collect();
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// Tests that the agent has changed itself.
    pub fn changed_tests(&self) -> Vec<String> {
        let changed = self.changes.iter().filter(|c| c.verdict != Verdict::Rejected);
        let named = changed.filter_map(|c| {
            let (before, file) = (c.before.as_ref()?, file_name(&c.name));
            if rust::is_test(&c.name) || LANGUAGES.iter().any(|l| is_test(*l, &c.name)) {
                return Some(file.to_owned());
            }
            // In Rust, tests are often in the same file as the code.
            let from = if c.name.ends_with(".rs") { rust::tests_inside(before)? } else { return None };
            let after = rust::tests_inside(&c.after).unwrap_or(usize::MAX);
            let touched = c.lines.iter().any(|l| l.kind == Kind::Removed && l.number >= from || l.kind == Kind::Added && l.number >= after);
            touched.then(|| format!("the tests in {file}"))
        });
        named.collect()
    }
}

// ---- Running

/// Something for R or Python to do, away from the sessions of the user.
pub struct Job {
    pub language: Language,
    pub program: String,
    /// Where it runs. `None` if it only reads, for which any place will do.
    pub copy: Option<PathBuf>,
    pub project: String,
    pub lines: Vec<String>,
    /// What it can reach. `None` for everything.
    pub room: Option<Room>,
}

/// Does a job, and passes on every line that comes back. Tests put something of their own here.
pub type Runner = Arc<dyn Fn(&Job, &Brake, &mut dyn FnMut(&str)) -> Result<(), String> + Send + Sync>;

/// Stops a run, from another thread.
#[derive(Default)]
pub struct Brake {
    pulled: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Brake {
    pub fn pull(&self) {
        self.pulled.store(true, Ordering::Relaxed);
        if let Some(child) = self.child.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            _ = child.kill();
        }
    }

    pub fn is_pulled(&self) -> bool {
        self.pulled.load(Ordering::Relaxed)
    }

    /// Take care of a program that was just started. If somebody has pulled already, it ends at once.
    pub fn hold(&self, child: Child) {
        *self.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
        if self.is_pulled() {
            self.pull();
        }
    }

    /// Whether the program is gone.
    pub fn is_over(&self) -> bool {
        self.child.lock().unwrap_or_else(|e| e.into_inner()).as_mut().is_none_or(|c| !matches!(c.try_wait(), Ok(None)))
    }

    /// Let go of the program, once it is over. Says how it ended.
    pub fn wait(&self) -> Option<ExitStatus> {
        let child = self.child.lock().unwrap_or_else(|e| e.into_inner()).take();
        child.and_then(|mut child| child.wait().ok())
    }
}

/// Whether the value of this variable opens something. Code that an agent wrote has no use for it.
pub fn is_key(name: &str) -> bool {
    let name = name.to_uppercase();
    ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE", "CREDENTIAL", "_KEY", "APIKEY", "_PAT", "_PWD", "CONNECTION_STRING"].iter().any(|word| name.contains(word))
}

/// Runs the program that the user has agreed to.
pub fn runner(scripts: PathBuf) -> Runner {
    Arc::new(move |job, brake, hear| {
        let problem = |e: std::io::Error| format!("{} could not be started: {e}", job.language.name());
        let (name, contents) = match job.language {
            Language::R => ("chevron_checks.R", include_str!("../assets/run/chevron_checks.R")),
            Language::Python => ("chevron_checks.py", include_str!("../assets/run/chevron_checks.py")),
        };
        let script = scripts.join(name);
        if fs::read_to_string(&script).ok().as_deref() != Some(contents) {
            fs::create_dir_all(&scripts).and_then(|()| fs::write(&script, contents)).map_err(problem)?;
        }
        let mut command = Command::new(&job.program);
        match (job.language, &job.copy) {
            // Whatever would run at the start of a session stays out of it as well.
            (Language::Python, None) => command.args(["-I", "-S"]).arg(&script),
            (Language::R, None) => command.args(["--no-echo", "--vanilla"]).arg(format!("--file={}", script.display())),
            (Language::Python, Some(_)) => command.arg(&script),
            (Language::R, Some(_)) => command.args(["--no-echo", "--no-restore", "--no-save", "--no-environ"]).arg(format!("--file={}", script.display())),
        };
        for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_str().is_some_and(is_key)) {
            command.env_remove(name);
        }
        command.env("CHEVRON_PROJECT", &job.project).env("RENV_CONFIG_AUTOLOADER_ENABLED", "FALSE").env("TESTTHAT_PARALLEL", "FALSE");
        command.env("NOT_CRAN", "true").env("NO_COLOR", "1").env("PYTHONUTF8", "1");
        command.current_dir(job.copy.as_ref().unwrap_or(&scripts));
        if let Some(mut room) = job.room.clone() {
            room.also_read(&script);
            command = room.shut(&command);
        }
        run(command, &job.lines.join("\n"), brake, hear).map_err(|e| format!("{}: {e}", job.language.name()))
    })
}

/// Run a program to its end, and hear every message in what it prints.
fn run(mut command: Command, input: &str, brake: &Brake, hear: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut child = hidden(&mut command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    brake.hold(child);
    let input = format!("{input}\n");
    thread::spawn(move || stdin.map(|mut to| to.write_all(input.as_bytes())));
    let (tell, lines) = channel();
    let listen = |from: Option<Box<dyn Read + Send>>| {
        let tell = tell.clone();
        thread::spawn(move || {
            for line in from.into_iter().flat_map(|f| BufReader::new(f).split(b'\n')).map_while(Result::ok) {
                if tell.send(line).is_err() {
                    break;
                }
            }
        });
    };
    listen(stdout.map(|s| Box::new(s) as _));
    listen(stderr.map(|s| Box::new(s) as _));
    drop(tell);

    let (began, mut over, mut done) = (Instant::now(), None, false);
    let mut words = String::new();
    loop {
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                let line = String::from_utf8_lossy(&line);
                // A test can print something without a new line at the end.
                match line.split_once('\u{1e}') {
                    Some((_, message)) => {
                        let message = message.trim_end_matches('\r');
                        done |= message == "done";
                        hear(message);
                    }
                    None => {
                        words.push_str(line.trim_end());
                        words.push('\n');
                        // Only the end tells what went wrong.
                        if words.len() > 8_000 {
                            words.drain(..words.ceil_char_boundary(4_000));
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
            // Something that the tests have started may live on, and nobody waits for that.
            Err(RecvTimeoutError::Timeout) if over.is_some_and(|when: Instant| when.elapsed() > Duration::from_secs(1)) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if began.elapsed() > PATIENCE {
            brake.pull();
            return Err(format!("This took longer than {} minutes.", PATIENCE.as_secs() / 60));
        }
        if over.is_none() && brake.is_over() {
            over = Some(Instant::now());
        }
    }
    brake.wait();
    if done || brake.is_pulled() {
        return Ok(());
    }
    let words = words.trim();
    let from = words.floor_char_boundary(words.len().saturating_sub(1_500));
    Err(if words.is_empty() { "it ended before it was done".into() } else { words[from..].to_owned() })
}

// ---- The copy

/// One of the changes.
#[derive(Clone)]
struct Piece {
    name: String,
    before: Option<String>,
    after: String,
}

struct Order {
    root: String,
    pieces: Vec<Piece>,
    programs: Vec<(Language, Option<String>)>,
    /// `None` if Chevron should leave Rust alone.
    rust: Option<rust::Hands>,
    /// Copy files with data as well.
    data: bool,
    /// Keep the tests in.
    locked: bool,
    folder: PathBuf,
}

/// A project that only the tests know. It goes away with this.
struct Copy {
    at: PathBuf,
    /// For files that programs keep for a while.
    spare: PathBuf,
    names: Vec<String>,
    left_out: Vec<String>,
}

impl Drop for Copy {
    fn drop(&mut self) {
        for folder in [&self.at, &self.spare] {
            // The last program may need a moment to let go of its folder.
            for _ in 0..20 {
                if fs::remove_dir_all(folder).is_ok() || !folder.exists() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn is_test(language: Language, name: &str) -> bool {
    let (folder, file) = name.rsplit_once('/').unwrap_or(("", name));
    match language {
        Language::R => folder.ends_with("tests/testthat") && file.starts_with("test") && file.to_lowercase().ends_with(".r"),
        Language::Python => file.strip_suffix(".py").is_some_and(|stem| stem.starts_with("test_") || stem.ends_with("_test")),
    }
}

/// Every file of a project, without the folders of tools. The copies can be inside of a project, too, if that is
/// somebody's whole home, and must not copy each other.
fn files(root: &str, copies: Option<&Path>) -> impl Iterator<Item = (String, PathBuf)> {
    const SKIPPED: [&str; 13] =
        [".git", ".svn", ".chevron", "node_modules", "target", "__pycache__", "venv", ".venv", "packrat", ".Rproj.user", ".ipynb_checkpoints", ".pytest_cache", "_targets"];
    let copies = copies.map(Path::to_path_buf);
    let walk = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .filter_entry(move |e| {
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            // Packages stay where they are. The files right in renv only say which ones there are.
            let packages = e.path().parent().and_then(Path::file_name).is_some_and(|p| p == "renv");
            !is_dir || !packages && copies.as_deref() != Some(e.path()) && !SKIPPED.contains(&&*e.file_name().to_string_lossy())
        })
        .build();
    let root = root.to_owned();
    let files = walk.flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file()));
    files.filter_map(move |e| Some((Machine::Local.relative(&root, &e.path().to_string_lossy())?, e.into_path())))
}

/// Whether a file goes along. `None` for one that never does.
fn goes_along(name: &str, package: bool) -> Option<bool> {
    // A test tells its name to the agent that wrote it, and a name can be made from what is in a file.
    if delivery::is_kept(name) {
        return None;
    }
    let lower = name.to_lowercase();
    let (folders, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
    let ending = file.rsplit_once('.').map_or("", |f| f.1);
    match dataflow::sort(name) {
        Sort::Secret => None,
        Sort::Code | Sort::Notebook | Sort::Part => Some(true),
        // Settings of tools, examples that the tests come with, and what a package brings along.
        Sort::Data => Some(
            matches!(ending, "ini" | "cfg" | "lock" | "rproj" | "in")
                || matches!(file, ".coveragerc" | ".here" | ".rbuildignore" | "py.typed")
                || folders.split('/').any(|f| matches!(f, "tests" | "test"))
                || package && (folders.split('/').next().is_some_and(|f| matches!(f, "data" | "inst")) || lower == "r/sysdata.rda"),
        ),
    }
}

/// The project with the changes, or without them.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Before,
    After,
}

impl Copy {
    /// Each use needs a copy of its own. Code that ran in one may have left anything there, such as a link to a file
    /// somewhere else, and Chevron would write through it.
    fn make(order: &Order, side: Side, brake: &Brake) -> Result<Self, String> {
        let problem = |e: std::io::Error| format!("The project could not be copied: {e}");
        let root = Path::new(&order.root);
        let name = &crate::ssh::random_hex()[..12];
        let mut copy = Self { at: order.folder.join(name), spare: order.folder.join(format!("{name}.t")), names: Vec::new(), left_out: Vec::new() };
        fs::create_dir_all(&copy.at).and_then(|()| fs::create_dir_all(&copy.spare)).map_err(problem)?;
        let package = root.join("DESCRIPTION").exists();
        // Cargo compares times to see what is new. What it has built last may come from other changes than these.
        let (is_rust, now) = (root.join("Cargo.toml").exists(), SystemTime::now());
        let mut size = 0;
        for (name, path) in files(&order.root, Some(&order.folder)) {
            if brake.is_pulled() {
                return Ok(copy);
            }
            let Some(fits) = goes_along(&name, package) else { continue };
            let bytes = path.metadata().map_or(0, |m| m.len());
            if !fits && !order.data || bytes > MAX_FILE {
                copy.left_out.push(name);
                continue;
            }
            size += bytes;
            if size > MAX_ALL || copy.names.len() >= MAX_FILES {
                return Err("This project is too large to copy.".into());
            }
            let to = copy.at.join(&name);
            fs::create_dir_all(to.parent().unwrap_or(&copy.at)).map_err(problem)?;
            // Somebody may have it open, or it is gone by now. The tests will say if they miss it.
            if fs::copy(&path, &to).is_ok() {
                // A file that nobody may write to could not be changed or deleted here either.
                #[cfg(windows)]
                if let Ok(mut may) = to.metadata().map(|m| m.permissions()) && may.readonly() {
                    #[expect(clippy::permissions_set_readonly_false, reason = "only on Windows")]
                    may.set_readonly(false);
                    _ = fs::set_permissions(&to, may);
                }
                if is_rust {
                    fs::File::options().append(true).open(&to).and_then(|f| f.set_modified(now)).map_err(problem)?;
                }
                copy.names.push(name);
            }
        }
        copy.put(&order.pieces, side).map_err(problem)?;
        for piece in order.pieces.iter().filter(|p| side == Side::After || p.before.is_some()) {
            if !copy.names.contains(&piece.name) {
                copy.names.push(piece.name.clone());
            }
        }
        // Tells the package “here” where the project begins, as the folder of Git is not in the copy.
        fs::write(copy.at.join(".here"), "").map_err(problem)?;
        copy.names.sort();
        copy.left_out.sort();
        Ok(copy)
    }

    /// Write one side of the changes.
    fn put(&self, pieces: &[Piece], side: Side) -> std::io::Result<()> {
        for piece in pieces {
            let path = self.at.join(&piece.name);
            match if side == Side::After { Some(&piece.after) } else { piece.before.as_ref() } {
                Some(text) => {
                    fs::create_dir_all(path.parent().unwrap_or(&self.at))?;
                    fs::write(&path, text)?;
                }
                None => _ = fs::remove_file(&path),
            }
        }
        Ok(())
    }
}

// ---- News

#[derive(Debug)]
pub enum News {
    LeftOut(Vec<String>),
    State(State),
    Tool(String),
    Test(Test),
    Remark(Fault),
    Lacks(String),
    /// So many of all parts are built.
    Progress(usize, usize),
    /// Something that does not compile.
    Broken(Fault),
    /// The project did not compile without the changes either.
    BrokenBefore,
    Compiles,
    /// These fail without the changes as well: file and name.
    Before(Vec<(String, String)>),
    /// The user has to say which R or Python this project uses.
    Needs(Language),
    /// The project has no tests.
    Nothing,
}

#[derive(Debug)]
pub enum Happened {
    Read { task: u64, about: Vec<String>, wrong: Vec<Fault>, runs: Vec<String>, has_tests: bool },
    News { task: u64, run: u64, news: News },
}

/// A line from one of the scripts.
fn news(line: &str) -> Option<News> {
    let mut fields = line.split('\t').map(unescape);
    let kind = fields.next()?;
    let mut next = || fields.next().unwrap_or_default();
    Some(match kind.as_str() {
        "tool" => News::Tool(next()),
        "lacks" => News::Lacks(next()),
        "failed" => News::State(State::Failed(next())),
        "remark" => News::Remark(Fault { file: next(), line: next().parse().unwrap_or(1), text: next() }),
        "test" => {
            let outcome = match next().as_str() {
                "passed" => Outcome::Passed,
                "skipped" => Outcome::Skipped,
                _ => Outcome::Failed,
            };
            let (name, file, line, message) = (next(), next(), next(), next());
            News::Test(Test { name, file, line: line.parse().ok().filter(|n| *n > 0), outcome, message: message.trim().to_owned(), before: false })
        }
        _ => return None,
    })
}

/// What a program needs from outside of the copy, and the kind of place that is.
fn needs(runner: &Runner, language: Language, program: &str, root: &str) -> Vec<(String, String)> {
    let job = Job { language, program: program.to_owned(), copy: None, project: root.to_owned(), lines: vec!["places".into()], room: None };
    let mut out = Vec::new();
    // If this goes wrong, the tests say what they miss.
    _ = runner(&job, &Brake::default(), &mut |line| {
        if let Some((kind, place)) = line.split_once('\t') {
            out.push((kind.to_owned(), unescape(place)));
        }
    });
    out
}

/// A room for tests in R or Python.
fn room(order: &Order, copy: &Copy, program: &str, needs: &[(String, String)]) -> Room {
    let mut room = Room::new(Path::new(&order.root), &copy.spare, &copy.at);
    let program = Path::new(program);
    for path in [program.to_path_buf()].into_iter().chain(fs::canonicalize(program).ok()) {
        room.also_read(&path);
        path.parent().and_then(Path::parent).into_iter().for_each(|installed| room.also_run(installed));
    }
    let of = |kind: &str| needs.iter().filter(|n| n.0 == kind).map(|n| n.1.clone()).collect::<Vec<_>>();
    of("installed").iter().for_each(|place| room.also_run(Path::new(place)));
    of("home").iter().chain(&of("packages")).for_each(|place| room.also_read(Path::new(place)));
    let libraries = of("library");
    libraries.iter().for_each(|place| room.also_read_library(Path::new(place)));
    if !libraries.is_empty() {
        room.set("CHEVRON_LIBRARIES", libraries.join(":"));
    }
    room
}

/// Everything between the click and the result.
fn perform(order: &Order, runner: &Runner, brake: &Brake, tell: &dyn Fn(News)) -> Result<(), String> {
    let copy = Copy::make(order, Side::After, brake)?;
    if brake.is_pulled() {
        return Ok(());
    }
    let languages: Vec<Language> = LANGUAGES.into_iter().filter(|l| copy.names.iter().any(|n| is_test(*l, n))).collect();
    let rust = order.rust.as_ref().filter(|_| copy.names.iter().any(|n| n == "Cargo.toml"));
    if languages.is_empty() && rust.is_none() {
        tell(News::Nothing);
        return Ok(());
    }
    let program = |language: Language| order.programs.iter().find(|p| p.0 == language).and_then(|p| p.1.clone());
    if let Some(language) = languages.iter().find(|l| program(**l).is_none()) {
        tell(News::Needs(*language));
        return Ok(());
    }
    tell(News::LeftOut(copy.left_out.clone()));
    tell(News::State(State::Running));
    let needs: Vec<Vec<(String, String)>> = languages.iter().map(|l| if order.locked { needs(runner, *l, &program(*l).unwrap_or_default(), &order.root) } else { Vec::new() }).collect();
    let job = |copy: &Copy, number: usize, lines| {
        let (language, needs) = (languages[number], &needs[number]);
        // What was chosen may only be a short program that starts the right Python.
        let real = needs.iter().find(|n| n.0 == "program").map(|n| n.1.clone());
        let program = real.or_else(|| program(language)).unwrap_or_default();
        let room = order.locked.then(|| room(order, copy, &program, needs));
        Job { language, program, copy: Some(copy.at.clone()), project: order.root.clone(), lines, room }
    };
    let mut failed: Vec<(Language, String)> = Vec::new();
    for (number, language) in languages.iter().enumerate() {
        let changed = order.pieces.iter().map(|p| format!("changed\t{}", p.name));
        let lines = std::iter::once("tests".to_owned()).chain(changed).collect();
        runner(&job(&copy, number, lines), brake, &mut |line| {
            let Some(news) = news(line) else { return };
            if let News::Test(test) = &news && test.outcome == Outcome::Failed && !failed.contains(&(*language, test.file.clone())) {
                failed.push((*language, test.file.clone()));
            }
            tell(news);
        })?;
        if brake.is_pulled() {
            return Ok(());
        }
    }
    // A test that is new cannot have failed before.
    let known = |file: &String| order.pieces.iter().find(|p| p.name == *file).map_or(copy.names.contains(file), |p| p.before.is_some());
    failed.retain(|(_, file)| known(file));
    let mut before = Vec::new();
    if !failed.is_empty() {
        tell(News::State(State::Comparing));
        let copy = Copy::make(order, Side::Before, brake)?;
        for (number, language) in languages.iter().enumerate() {
            let files: Vec<String> = failed.iter().filter(|f| f.0 == *language).map(|f| format!("only\t{}", f.1)).collect();
            if files.is_empty() || brake.is_pulled() {
                continue;
            }
            let lines = std::iter::once("tests".to_owned()).chain(files).collect();
            // If this goes wrong, the failures simply count as new.
            _ = runner(&job(&copy, number, lines), brake, &mut |line| {
                if let Some(News::Test(test)) = news(line) && test.outcome == Outcome::Failed {
                    before.push((test.file, test.name));
                }
            });
        }
        tell(News::Before(before));
    }
    if let Some(hands) = rust.filter(|_| !brake.is_pulled()) {
        tell(News::State(State::Running));
        let copy = if languages.is_empty() { copy } else { Copy::make(order, Side::After, brake)? };
        rust::test(hands, order, &copy, brake, tell)?;
    }
    Ok(())
}

/// The code of a file, for each language in it.
fn code_of(name: &str, text: &str) -> Vec<(Language, String)> {
    let ending = name.rsplit_once('.').map_or(String::new(), |n| n.1.to_lowercase());
    if let Some(language) = Language::of(&ending) {
        return vec![(language, text.to_owned())];
    }
    if !chunks::is_report(&ending) || ending == "ipynb" {
        return Vec::new();
    }
    let chunks = chunks::find(&ending, text).into_iter().filter(|c| !c.off);
    let code = chunks.filter_map(|c| {
        let (language, code) = (c.language?, chunks::only(text, &c.lines));
        // Quarto runs Python with Jupyter, which knows more than Python does.
        let code = if language == Language::Python { notebook::without_magic(&code)?.0 } else { code };
        Some((language, code))
    });
    code.collect()
}

/// The new text of every file that still waits for an answer.
fn task_texts(task: &Task) -> Vec<(String, String)> {
    task.changes.iter().filter(|c| c.verdict == Verdict::Waiting).map(|c| (c.name.clone(), c.after.clone())).collect()
}

#[derive(Default)]
pub struct Checks {
    /// `None` keeps every program from starting, which tests rely on.
    pub runner: Option<Runner>,
    /// The same for Rust.
    pub rust: Option<rust::Hands>,
    /// Where the copies go.
    pub folder: Option<PathBuf>,
    /// Tasks with something new, and when to look at it.
    due: HashMap<u64, Instant>,
    /// Test this as soon as the user has said which program to use.
    pub wanted: Option<u64>,
    last: u64,
}

impl Checks {
    pub fn new(runner: Runner, folder: PathBuf) -> Self {
        let place = folder.clone();
        thread::spawn(move || {
            for old in fs::read_dir(place).into_iter().flatten().flatten() {
                let long_ago = old.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > KEPT));
                if long_ago {
                    _ = fs::remove_dir_all(old.path());
                }
            }
        });
        Self { runner: Some(runner), rust: Some(rust::Hands::real()), folder: Some(folder), ..Self::default() }
    }
}

/// Where copies of projects go: a place of this user on this computer, which no other one gets to see.
pub fn folder() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        var("LOCALAPPDATA").map(|p| p.join("Chevron").join("Checks"))
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache"))).map(|p| p.join("chevron").join("checks"))
    }
}

impl App {
    /// An agent has proposed something for this task.
    pub fn check_soon(&mut self, ctx: &Context, task: u64) {
        if self.checks.runner.is_some() {
            self.checks.due.insert(task, Instant::now() + CALM);
            ctx.request_repaint_after(CALM);
        }
    }

    pub fn follow_checks(&mut self, ctx: &Context) {
        let now = Instant::now();
        let due: Vec<u64> = self.checks.due.iter().filter(|(_, when)| **when <= now).map(|(id, _)| *id).collect();
        for id in due {
            self.checks.due.remove(&id);
            self.read_code(ctx, id);
            let alone = self.agents.task(id).map(|t| t.root.clone()).is_some_and(|root| self.tests_run_alone(&root));
            if alone {
                self.test_changes(ctx, id);
            }
        }
        if let Some(next) = self.checks.due.values().min() {
            ctx.request_repaint_after(next.saturating_duration_since(now));
        }
    }

    /// Whether R, Python and Rust understand the new code. This does not run any of it.
    fn read_code(&mut self, ctx: &Context, id: u64) {
        let Some(runner) = self.checks.runner.clone() else { return };
        let Some(task) = self.agents.task(id) else { return };
        let (folder, root, about) = (task.folder.clone(), task.root.clone(), task.stands());
        let changed = task.changes.iter().filter(|c| c.verdict == Verdict::Waiting);
        let code: Vec<(Language, String, String)> = changed.flat_map(|c| code_of(&c.name, &c.after).into_iter().map(|(language, text)| (language, c.name.clone(), text))).collect();
        let new_texts: Vec<(String, String)> = task_texts(task);
        let (programs, rust) = (self.test_programs(&root), self.checks.rust.clone());
        self.quietly(ctx, move || {
            let mut wrong = Vec::new();
            for (language, program) in programs {
                let lines: Vec<String> = code.iter().filter(|c| c.0 == language).map(|(_, name, text)| format!("{name}\t{}", escape(text).replace('\t', "\\t"))).collect();
                let (Some(program), false) = (program, lines.is_empty()) else { continue };
                let job = Job { language, program, copy: None, project: root.clone(), lines: std::iter::once("syntax".to_owned()).chain(lines).collect(), room: None };
                // Not to know is no reason to bother anybody.
                _ = runner(&job, &Brake::default(), &mut |line| {
                    let mut fields = line.split('\t').map(unescape);
                    if let (Some("wrong"), Some(file), Some(line), Some(text)) = (fields.next().as_deref(), fields.next(), fields.next(), fields.next()) {
                        wrong.push(Fault { file, line: line.parse().unwrap_or(1), text });
                    }
                });
            }
            let text_of = |name: &str| new_texts.iter().find(|t| t.0 == name).map(|t| t.1.clone()).or_else(|| folder.written(name));
            for (name, text) in new_texts.iter().filter(|t| t.0.ends_with(".rs")) {
                if let (Some(rust), Some(edition)) = (&rust, rust::edition(name, &text_of)) {
                    wrong.extend((rust.read)(&edition, text).into_iter().map(|fault| Fault { file: name.clone(), ..fault }));
                }
            }
            // Tests only run on a copy, and there is none of a folder on a server.
            let has_tests = folder.is_local() && (rust.is_some() && Path::new(&root).join("Cargo.toml").exists() || files(&root, None).any(|(name, _)| LANGUAGES.iter().any(|l| is_test(*l, &name))));
            // The user may reject the list of packages and accept the rest. So what counts now counts as well.
            let runs_in_build = |name: &str| rust::runs_in_build(name, &text_of) || rust::runs_in_build(name, &|name| folder.written(name));
            let runs = new_texts.iter().map(|t| t.0.clone()).filter(|name| folder.is_local() && runs_in_build(name)).collect();
            Event::Checked(Happened::Read { task: id, about, wrong, runs, has_tests })
        });
    }

    /// The R and Python that the user agreed to for a project, if they are still there. Code for a server is only
    /// read, and any of those on this computer can do that.
    fn test_programs(&self, root: &str) -> Vec<(Language, Option<String>)> {
        let known = |l: Language| if is_far(root) { self.settings.program_here(l) } else { self.settings.program_near(l, root) };
        LANGUAGES.map(|l| (l, known(l).filter(|p| usable(Path::new(p))))).into()
    }

    /// Files of a task that can run without another click once they are accepted, because code help for Rust builds the
    /// project in the background.
    pub fn runs_once_accepted(&self, task: &Task) -> Vec<String> {
        if !self.settings.code_help || !task.folder.is_local() {
            return Vec::new();
        }
        let is_built = |c: &Change| self.settings.analyzed.iter().any(|f| same_path(f, &task.root) || Machine::Local.relative(f, &c.path).is_some());
        let open = task.changes.iter().filter(|c| matches!(c.verdict, Verdict::Waiting | Verdict::Saving));
        open.filter(|c| task.checks.runs.contains(&c.name) && is_built(c)).map(|c| c.name.clone()).collect()
    }

    pub fn tests_run_alone(&self, root: &str) -> bool {
        self.settings.tested.iter().any(|p| same_path(p, root))
    }

    /// Let the tests of a project start by themselves, or not any more.
    pub fn let_tests_run_alone(&mut self, ctx: &Context, root: &str, alone: bool) {
        self.settings.tested.retain(|p| !same_path(p, root));
        if alone {
            self.settings.tested.push(root.to_owned());
        }
        self.save_settings(ctx);
    }

    /// Whether the tests of a project have no network and no other files.
    pub fn tests_are_locked(&self, root: &str) -> bool {
        locked::CAN && !self.settings.unlocked.iter().any(|p| same_path(p, root))
    }

    /// Keep the tests of a project in, or let them reach everything, and try again.
    pub fn lock_tests(&mut self, ctx: &Context, id: u64, locked: bool) {
        let Some(root) = self.agents.task(id).map(|t| t.root.clone()) else { return };
        self.settings.unlocked.retain(|p| !same_path(p, &root));
        if !locked {
            self.settings.unlocked.push(root);
        }
        self.save_settings(ctx);
        self.test_changes(ctx, id);
    }

    /// Copy files with data for the tests of a project as well, and try again.
    pub fn copy_data_too(&mut self, ctx: &Context, id: u64) {
        let Some(root) = self.agents.task(id).map(|t| t.root.clone()) else { return };
        if !self.settings.copied.iter().any(|p| same_path(p, &root)) {
            self.settings.copied.push(root);
            self.save_settings(ctx);
        }
        self.test_changes(ctx, id);
    }

    /// Run the tests on a copy of the project with the changes in it.
    pub fn test_changes(&mut self, ctx: &Context, id: u64) {
        let (Some(runner), Some(folder)) = (self.checks.runner.clone(), self.checks.folder.clone()) else { return };
        let Some(root) = self.agents.task(id).map(|t| t.root.clone()) else { return };
        let programs = self.test_programs(&root);
        let data = self.settings.copied.iter().any(|p| same_path(p, &root));
        let locked = self.tests_are_locked(&root);
        let rust = self.checks.rust.clone();
        self.checks.last += 1;
        let run = self.checks.last;
        let Some(task) = self.agents.task(id) else { return };
        // Accepted ones are in the project already, or will be in a moment.
        let changes = task.changes.iter().filter(|c| c.verdict != Verdict::Rejected);
        let pieces = changes.map(|c| Piece { name: c.name.clone(), before: c.before.clone(), after: c.after.clone() }).collect();
        let brake = Arc::new(Brake::default());
        // An earlier run stops when it is dropped here.
        task.checks.tests = Some(Tests {
            id: run,
            about: task.stands(),
            state: State::Copying,
            tools: Vec::new(),
            all: Vec::new(),
            remarks: Vec::new(),
            left_out: Vec::new(),
            lacks: Vec::new(),
            broken: Vec::new(),
            broken_before: false,
            locked,
            compiles: false,
            built: None,
            began: Instant::now(),
            took: Duration::ZERO,
            brake: brake.clone(),
        });
        let order = Order { root, pieces, programs, rust, data, locked, folder };
        let post = self.posting(ctx);
        thread::spawn(move || {
            let tell = |news| _ = post(Event::Checked(Happened::News { task: id, run, news }));
            let result = perform(&order, &runner, &brake, &tell);
            tell(News::State(result.err().map_or(State::Done, State::Failed)));
        });
    }

    pub fn stop_tests(&mut self, id: u64) {
        if let Some(tests) = self.agents.task(id).and_then(|t| t.checks.tests.as_mut()).filter(|t| t.runs()) {
            tests.state = State::Stopped;
            tests.brake.pull();
        }
    }

    pub fn checked(&mut self, ctx: &Context, happened: Happened) {
        match happened {
            Happened::Read { task: id, about, wrong, runs, has_tests } => {
                let Some(task) = self.agents.task(id) else { return };
                task.checks.has_tests = Some(has_tests);
                if about == task.stands() {
                    let news = !wrong.is_empty() || !task.checks.wrong.is_empty();
                    (task.checks.read, task.checks.wrong, task.checks.runs) = (about, wrong, runs);
                    if news {
                        self.pass_on_checks(ctx, id);
                    }
                }
            }
            Happened::News { task: id, run, news } => {
                let Some(task) = self.agents.task(id) else { return };
                let (stands, root) = (task.stands(), task.root.clone());
                let new_lines: Vec<(String, usize)> = task.changes.iter().flat_map(|c| c.lines.iter().filter(|l| l.kind == Kind::Added).map(|l| (c.name.clone(), l.number))).collect();
                let Some(tests) = task.checks.tests.as_mut().filter(|t| t.id == run && t.runs()) else { return };
                match news {
                    News::LeftOut(names) => tests.left_out = names,
                    News::Tool(name) => tests.tools.push(name),
                    News::Lacks(name) if !tests.lacks.contains(&name) => tests.lacks.push(name),
                    News::Lacks(_) => {}
                    News::Progress(done, all) => tests.built = Some((done, all)),
                    News::Broken(fault) => tests.broken.push(fault),
                    News::BrokenBefore => tests.broken_before = true,
                    News::Compiles => tests.compiles = true,
                    News::Test(test) => {
                        tests.built = None;
                        if tests.all.len() < MAX_TESTS {
                            tests.all.push(test);
                        }
                    }
                    // What was there before is not up for discussion now.
                    News::Remark(fault) if new_lines.contains(&(fault.file.clone(), fault.line)) && !tests.remarks.contains(&fault) => tests.remarks.push(fault),
                    News::Remark(_) => {}
                    News::Before(old) => {
                        for test in tests.all.iter_mut().filter(|t| t.outcome == Outcome::Failed) {
                            test.before = old.iter().any(|(file, name)| *file == test.file && *name == test.name);
                        }
                    }
                    News::Nothing => {
                        task.checks.has_tests = Some(false);
                        task.checks.tests = None;
                    }
                    News::Needs(language) => {
                        task.checks.tests = None;
                        self.ask_for_program(ctx, id, language, &root);
                    }
                    News::State(state) => {
                        tests.state = state;
                        if !tests.runs() {
                            tests.took = tests.began.elapsed();
                            if tests.about == stands {
                                self.pass_on_checks(ctx, id);
                            }
                        }
                    }
                }
            }
        }
    }

    fn ask_for_program(&mut self, ctx: &Context, id: u64, language: Language, root: &str) {
        let Some(room) = self.room_of(&Machine::Local, root) else {
            return self.tell(ctx, format!("Open {} first, so that Chevron knows which {} it uses", name_of(root), language.name()));
        };
        self.within(room, |app| app.find_programs(ctx, language, Vec::new()));
        self.checks.wanted = Some(id);
    }

    /// The user has just said which program to use.
    pub fn go_on_testing(&mut self, ctx: &Context) {
        if let Some(id) = self.checks.wanted.take() {
            self.test_changes(ctx, id);
        }
    }

    /// Whoever proposed this finds out what the checks say.
    fn pass_on_checks(&mut self, ctx: &Context, id: u64) {
        let Some(task) = self.agents.task(id) else { return };
        let stands = task.stands();
        let text = task.checks.for_agent(&stands);
        if let Some(mailbox) = &self.outside.mailbox && let Err(e) = mailbox.note(&stands, text) {
            self.fail(ctx, format!("The agent could not be told what the checks say: {e}"));
        }
    }

    /// What to say to an agent about what does not work, for the user to read and send.
    pub fn complaint(&self, id: u64) -> Option<String> {
        let task = self.agents.tasks.iter().find(|t| t.id == id)?;
        let (hidden, mut broken, mut kept_in) = (task.hidden(), false, false);
        let mut lines: Vec<String> = task.checks.wrong.iter().chain(&hidden).map(|w| format!("{}, line {}: {}", w.file, w.line, w.text)).collect();
        if let Some(tests) = task.checks.fits(&task.stands()) {
            broken = !tests.newly_broken().is_empty();
            kept_in = tests.locked && tests.may_miss_something();
            lines.extend(tests.newly_broken().iter().map(|b| format!("{}, line {}: {}", b.file, b.line, b.text)));
            for test in tests.failures().into_iter().filter(|t| !t.before) {
                let message: Vec<&str> = test.message.lines().take(8).collect();
                lines.push(format!("{} ({})\n  {}", test.name, test.place(), message.join("\n  ").trim_end()));
            }
        }
        let first = match (task.checks.wrong.is_empty(), hidden.is_empty()) {
            (true, true) if broken => "It does not compile with your change:",
            (true, true) => "These tests fail with your change:",
            (true, false) => "Your change has characters in it that don't show:",
            _ => "Your change has mistakes in it:",
        };
        let last = if kept_in { format!("{KEPT_IN} Please correct it.") } else { "Please correct it.".to_owned() };
        (!lines.is_empty()).then(|| format!("{first}\n\n{}\n\n{last}", lines.join("\n\n")))
    }

    /// Put that into the box for writing to the agent, or hand it over for one that works elsewhere.
    pub fn ask_to_correct(&mut self, ctx: &Context, id: u64) {
        let Some(text) = self.complaint(id) else { return };
        self.say_to_task(ctx, id, text);
    }

    /// Something to tell the agent that has a task. The user reads it and sends it.
    pub fn say_to_task(&mut self, ctx: &Context, id: u64, text: String) {
        match self.agents.task(id).map(|t| t.who.clone()) {
            Some(Who::Inside(_) | Who::Elsewhere(_)) => {
                self.agents.current = Some(id);
                self.agents.draft = text;
                self.agents.focus = true;
                self.settings.show_agents = true;
            }
            Some(Who::Outside(name)) => {
                ctx.copy_text(text);
                self.tell(ctx, format!("Copied. Paste it where {name} works"));
            }
            None => {}
        }
    }
}

#[path = "checks_rust.rs"]
pub mod rust;

#[cfg(test)]
#[path = "checks_tests.rs"]
mod tests;
