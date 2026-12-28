//! What a project in Rust is made of, whether its tests pass, and how to start what comes out of it.
//!
//! A plain one has code with tests, and programs. A scientific app goes from one end to the other: the research, the
//! core that has to agree with it, the three ways to use it, and the shared data that all of it relies on. Such a
//! project says in its `Cargo.toml` where these parts are.
//!
//! What the page shows comes from the files themselves: when R last wrote down what it finds, whether the code has
//! changed since its tests, and whether each table still fits its description. Nothing is built, tested or started
//! before the user asks for it.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{Context, OpenUrl};
use serde::Deserialize;

use crate::app::{App, Event};
use crate::cargo::{self, Listener, News};
use crate::checks::{Brake, Fault, Outcome, Test, Tone};
use crate::document::{ending, file_name};
use crate::machine::Machine;
use crate::memory::same_path;
use crate::places::is_far;
use crate::session::{Code, Language, Scope};
use crate::terminal::{Start, Terminal};

/// Files that are written together have times that are a little apart.
const TOGETHER: Duration = Duration::from_secs(5);
const MANIFEST: &str = "Cargo.toml";
/// Where a server that belongs to a project starts looking for a free port.
const PORT: u16 = 3000;

/// Where the parts are, from the project's folder.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct Parts {
    pub research: String,
    pub core: String,
    pub app: String,
    pub server: String,
    pub shared: String,
    /// What R finds.
    pub expected: String,
    /// The test that compares the core with it.
    pub agrees: String,
}

/// What `Cargo.toml` says in the project's folder, or in one inside of it.
fn manifest(root: &str, folder: &str) -> Option<toml::Value> {
    toml::from_str(&dataflow::written(&at(root, folder).join(MANIFEST))?).ok()
}

fn at(root: &str, path: &str) -> PathBuf {
    path.split(['/', '\\']).filter(|p| !p.is_empty()).fold(PathBuf::from(root), |all, part| all.join(part))
}

/// Whether a path stays in the project.
fn is_inside(path: &str) -> bool {
    !path.is_empty() && !path.contains(':') && !path.starts_with(['/', '\\']) && !path.split(['/', '\\']).any(|p| p == "..")
}

/// The parts of a project, if it is one with parts.
fn parts(manifest: &toml::Value) -> Option<Parts> {
    let parts: Parts = manifest.get("workspace")?.get("metadata")?.get("chevron")?.clone().try_into().ok()?;
    let all = [&parts.research, &parts.core, &parts.app, &parts.server, &parts.shared, &parts.expected, &parts.agrees];
    let fine = all.into_iter().all(|p| is_inside(p));
    fine.then_some(parts)
}

// ---- What is there

/// A table that somebody keeps for others, as its description says.
#[derive(Clone, PartialEq, Debug, Deserialize)]
struct Described {
    name: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    renewed: String,
    file: String,
    #[serde(default)]
    columns: Vec<Column>,
}

#[derive(Clone, PartialEq, Debug, Deserialize)]
struct Column {
    name: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Product {
    /// The file with its description, from the project's folder.
    pub description: String,
    pub name: String,
    pub owner: String,
    pub renewed: String,
    pub file: String,
    pub changed: Option<SystemTime>,
    /// Why it cannot be used, or why nobody knows.
    pub trouble: Option<String>,
    /// Nobody knows whether something is wrong.
    pub unsure: bool,
}

/// Something that Cargo can start.
#[derive(Clone, PartialEq, Debug)]
pub struct Program {
    pub id: u64,
    pub name: String,
    package: String,
    /// The file where it begins, from the project's folder.
    pub source: String,
    /// What that file says about itself.
    pub about: String,
    /// The one for others, and when it was built.
    pub release: String,
    pub built: Option<SystemTime>,
}

/// What the background found out about a project.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Seen {
    root: String,
    /// `None` for a plain project, which only has code and programs.
    pub parts: Option<Parts>,
    /// The file where somebody starts to read the code.
    pub code: Option<String>,
    pub programs: Vec<Program>,
    /// The script that writes down what R finds, and how many others there are.
    pub script: Option<String>,
    pub others: usize,
    /// When R wrote it down.
    pub found: Option<SystemTime>,
    /// The latest change of the research, and of everything that the tests are about.
    research: Option<SystemTime>,
    tested: Option<SystemTime>,
    /// When the folder with the window was put together.
    pub handed: Option<SystemTime>,
    pub products: Vec<Product>,
}

fn changed(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Every file below a folder, without what is only there because something was built or started.
fn files(folder: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules") || out.len() > 2_000 {
            continue;
        }
        if kind.is_dir() {
            files(&entry.path(), out);
        } else if kind.is_file() {
            out.push(entry.path());
        }
    }
}

pub fn see(root: &str) -> Option<Seen> {
    let manifest = manifest(root, "")?;
    match parts(&manifest) {
        Some(parts) => Some(see_parts(root, parts)),
        None => see_plain(root, &manifest),
    }
}

/// The code of a plain project, and the programs in it.
fn see_plain(root: &str, whole: &toml::Value) -> Option<Seen> {
    let mut packages = Vec::new();
    if whole.get("package").is_some() {
        packages.push((String::new(), whole.clone()));
    }
    for folder in members(root, whole) {
        packages.extend(manifest(root, &folder).filter(|m| m.get("package").is_some()).map(|m| (folder, m)));
    }
    let first = |file: &str| packages.iter().map(|(folder, _)| join(folder, file)).find(|f| at(root, f).is_file());
    let code = first("src/lib.rs").or_else(|| first("src/main.rs"));
    let mut all = Vec::new();
    files(Path::new(root), &mut all);
    all.retain(|p| matches!(ending(&p.to_string_lossy()).as_str(), "rs" | "toml" | "lock") || p.components().any(|c| c.as_os_str() == "tests"));
    (!packages.is_empty()).then(|| Seen {
        root: root.to_owned(),
        code,
        programs: packages.iter().flat_map(|(folder, manifest)| programs(root, folder, manifest)).collect(),
        tested: all.iter().filter_map(|f| changed(f)).max(),
        ..Default::default()
    })
}

fn join(folder: &str, file: &str) -> String {
    if folder.is_empty() { file.to_owned() } else { format!("{folder}/{file}") }
}

/// The folders of the packages that belong to a project, besides its own.
fn members(root: &str, whole: &toml::Value) -> Vec<String> {
    let listed = whole.get("workspace").and_then(|w| w.get("members")?.as_array());
    let named = listed.into_iter().flatten().filter_map(|m| m.as_str()).map(|m| m.trim_start_matches("./").trim_end_matches('/')).filter(|m| is_inside(m));
    let mut out = Vec::new();
    for name in named {
        match name.strip_suffix("/*") {
            Some(folder) if !folder.contains('*') => {
                let mut inside: Vec<String> = fs::read_dir(at(root, folder)).into_iter().flatten().flatten().filter(|e| e.path().join(MANIFEST).is_file()).map(|e| join(folder, &e.file_name().to_string_lossy())).collect();
                inside.sort();
                out.extend(inside);
            }
            _ if name.contains('*') => {}
            _ => out.push(name.to_owned()),
        }
    }
    out
}

/// The programs of a package, found the way Cargo finds them.
fn programs(root: &str, folder: &str, manifest: &toml::Value) -> Vec<Program> {
    let text = |value: &toml::Value, name: &str| value.get(name).and_then(|v| v.as_str()).map(str::to_owned);
    let Some(package) = manifest.get("package").and_then(|p| text(p, "name")) else { return Vec::new() };
    let is_there = |file: &String| at(root, &join(folder, file)).is_file();
    let usual = |name: &str| [format!("src/bin/{name}.rs"), format!("src/bin/{name}/main.rs")];
    // Each with its file, and whether it can be started without more ado.
    let mut found: Vec<(String, String, bool)> = Vec::new();
    for bin in manifest.get("bin").and_then(|b| b.as_array()).into_iter().flatten() {
        let Some(name) = text(bin, "name") else { continue };
        let file = text(bin, "path").or_else(|| usual(&name).into_iter().find(&is_there)).unwrap_or_else(|| "src/main.rs".into());
        let needs = bin.get("required-features").and_then(|f| f.as_array()).is_some_and(|f| !f.is_empty());
        found.push((name, file.replace('\\', "/"), !needs));
    }
    if manifest.get("package").and_then(|p| p.get("autobins")?.as_bool()) != Some(false) {
        let mut more = vec![(package.clone(), "src/main.rs".to_owned())];
        let mut names: Vec<String> = fs::read_dir(at(root, &join(folder, "src/bin"))).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().trim_end_matches(".rs").to_owned()).collect();
        names.sort();
        more.extend(names.into_iter().flat_map(|name| usual(&name).map(|file| (name.clone(), file))));
        for (name, file) in more.into_iter().filter(|m| is_there(&m.1)) {
            if !found.iter().any(|f| f.1 == file || f.0 == name) {
                found.push((name, file, true));
            }
        }
    }
    found.retain(|(name, file, starts)| *starts && is_there(file) && !name.starts_with('-'));
    found.into_iter().map(|(name, file, _)| {
        let mut id = DefaultHasher::new();
        (&package, &name).hash(&mut id);
        let source = join(folder, &file);
        let release = format!("target/release/{name}{}", std::env::consts::EXE_SUFFIX);
        let about = dataflow::written(&at(root, &source)).map(|t| crate::guide::purpose(&source, &t)).unwrap_or_default();
        Program { id: id.finish(), about, built: changed(&at(root, &release)), release, package: package.clone(), source, name }
    }).collect()
}

fn see_parts(root: &str, parts: Parts) -> Seen {
    let at = |path: &str| at(root, path);
    let below = |folder: &str| {
        let mut out = Vec::new();
        files(&at(folder), &mut out);
        out
    };
    let newest = |files: &[PathBuf]| files.iter().filter_map(|f| changed(f)).max();
    let research = below(&parts.research);
    let is_code = |path: &&PathBuf| Language::of(&ending(&path.to_string_lossy())).is_some();
    let scripts: Vec<&PathBuf> = research.iter().filter(is_code).collect();
    // The one that the tests depend on, and not a sketch beside it.
    let writes = |path: &&&PathBuf| dataflow::written(path).is_some_and(|t| t.contains(file_name(&parts.expected)));
    let script = scripts.iter().find(writes).or(scripts.first()).and_then(|p| Machine::Local.relative(root, &p.to_string_lossy()).map(|n| n.replace('\\', "/")));
    let sources = |folder: &str| below(folder).into_iter().filter(|p| !p.ends_with(file_name(&parts.expected))).collect::<Vec<_>>();
    // The code that reads the shared data is beside the descriptions.
    let shared = parts.shared.split(['/', '\\']).next().unwrap_or_default();
    let mut tested = [sources(&parts.core), sources(shared), sources(&parts.server)].concat();
    tested.push(at(&parts.expected));
    Seen {
        others: scripts.len().saturating_sub(1),
        script,
        found: changed(&at(&parts.expected)),
        research: newest(&research),
        tested: newest(&tested),
        handed: changed(&at("desktop")),
        products: products(root, &parts.shared),
        root: root.to_owned(),
        code: Some(format!("{}/src/lib.rs", parts.core)),
        programs: Vec::new(),
        parts: Some(parts),
    }
}

fn products(root: &str, folder: &str) -> Vec<Product> {
    let mut descriptions = Vec::new();
    files(&folder.split('/').fold(PathBuf::from(root), |all, part| all.join(part)), &mut descriptions);
    descriptions.retain(|p| p.extension().is_some_and(|e| e == "toml"));
    descriptions.iter().map(|path| {
        let description = format!("{folder}/{}", file_name(&path.to_string_lossy()));
        let none = |trouble: String| Product { name: file_name(&description).to_owned(), description: description.clone(), owner: String::new(), renewed: String::new(), file: String::new(), changed: None, trouble: Some(trouble), unsure: false };
        let text = match dataflow::written(path) {
            Some(text) => text,
            None => return none("The description cannot be read.".into()),
        };
        match toml::from_str::<Described>(&text) {
            Ok(described) => product(root, description, described),
            Err(e) => none(format!("The description has a mistake in it: {}.", e.message().trim_end_matches('.'))),
        }
    }).collect()
}

fn product(root: &str, description: String, said: Described) -> Product {
    let path = Path::new(root).join(&said.file);
    // A folder on another computer is only opened if the project itself is there. Windows would send the user's name.
    let elsewhere = is_far(&path.to_string_lossy()) && path.to_string_lossy().starts_with(['\\', '/']) && !is_far(root);
    let changed = if elsewhere { None } else { changed(&path) };
    let trouble = if elsewhere {
        Some("It is on another computer, so Chevron has not looked at it. The server checks it when it starts.".into())
    } else if changed.is_none() {
        Some("The file is not there.".into())
    } else {
        lacks(&path, &said.columns)
    };
    Product { description, name: said.name, owner: said.owner, renewed: said.renewed,
        file: said.file, changed, trouble, unsure: elsewhere }
}

/// Which columns a table does not have, from its first line. Other kinds of files are checked by the server.
fn lacks(path: &Path, columns: &[Column]) -> Option<String> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        return None;
    }
    let mut first = Vec::new();
    let file = fs::File::open(path).ok()?;
    std::io::Read::take(BufReader::new(file), 1 << 20).read_until(b'\n', &mut first).ok()?;
    let first = String::from_utf8_lossy(&first).trim_start_matches('\u{feff}').trim_end().to_owned();
    let there: Vec<&str> = first.split(',').map(|n| n.trim().trim_matches('"')).collect();
    let missing: Vec<String> = columns.iter().filter(|c| !there.contains(&c.name.as_str())).map(|c| format!("“{}”", c.name)).collect();
    match missing.as_slice() {
        [] => None,
        [one] => Some(format!("The column {one} is missing.")),
        many => Some(format!("The columns {} are missing.", many.join(", "))),
    }
}

/// How long ago something was, in words.
pub fn ago(then: SystemTime, now: SystemTime) -> String {
    let seconds = now.duration_since(then).unwrap_or_default().as_secs();
    let say = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match seconds {
        0..60 => "just now".into(),
        60..3_600 => say(seconds / 60, "minute"),
        3_600..86_400 => say(seconds / 3_600, "hour"),
        _ => say(seconds / 86_400, "day"),
    }
}

// ---- Whether the core is right

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    /// Something has to be built first. Cargo says how much of it is done, once it knows.
    Building(Option<(usize, usize)>),
    Testing,
    Done,
    Stopped,
    Failed(String),
}

/// One run of the tests.
pub struct Check {
    id: u64,
    pub state: State,
    pub tests: Vec<Test>,
    /// Code that does not compile.
    pub wrong: Vec<Fault>,
    /// Whether R decides what is right, or the tests alone.
    compares: bool,
    /// Whether the core finds the same as R. `None` if no test has compared them.
    agrees: Option<bool>,
    began: SystemTime,
    brake: Arc<Brake>,
}

impl Seen {
    /// The ways to use it, as the page lists them.
    pub fn ways(&self) -> Vec<Way> {
        if self.parts.is_some() { Way::SHOWN.into() } else { self.programs.iter().map(|p| Way::Program(p.id)).collect() }
    }
}

impl Drop for Check {
    fn drop(&mut self) {
        self.brake.pull();
    }
}

impl Check {
    pub fn runs(&self) -> bool {
        matches!(self.state, State::Building(_) | State::Testing)
    }

    fn count(&self, what: Outcome) -> usize {
        self.tests.iter().filter(|t| t.outcome == what).count()
    }

    pub fn failures(&self) -> impl Iterator<Item = &Test> {
        self.tests.iter().filter(|t| t.outcome == Outcome::Failed)
    }

    fn new(id: u64, compares: bool, brake: Arc<Brake>) -> Self {
        Self { id, state: State::Building(None), tests: Vec::new(), wrong: Vec::new(), compares, agrees: None, began: SystemTime::now(), brake }
    }

    fn hear(&mut self, news: News, parts: Option<&Parts>) {
        match news {
            News::Progress(done, all) if self.state != State::Testing => self.state = State::Building(Some((done, all))),
            News::Wrong(fault) if !self.wrong.contains(&fault) => self.wrong.push(fault),
            News::Trouble(why) => self.state = State::Failed(why),
            News::Test(_) | News::Says { .. } => {
                self.state = State::Testing;
                // Its place may turn out to be in the core, so this is the moment to see which one it is.
                if let (News::Test(test), Some(parts)) = (&news, parts)
                    && test.outcome != Outcome::Skipped
                    && Path::new(&parts.agrees).ends_with(&test.file)
                    && !test.file.is_empty()
                {
                    self.agrees = Some(self.agrees != Some(false) && test.outcome == Outcome::Passed);
                }
                cargo::collect(&mut self.tests, &news);
            }
            _ => {}
        }
    }

    pub fn is_right(&self) -> bool {
        self.state == State::Done && self.wrong.is_empty() && self.count(Outcome::Failed) == 0 && (!self.compares || self.agrees == Some(true))
    }

    /// The result in a sentence or two.
    pub fn verdict(&self) -> (String, Tone) {
        let (passed, failed) = (self.count(Outcome::Passed), self.count(Outcome::Failed));
        let ran = passed + failed;
        let tests = |n: usize| format!("{n} test{}", if n == 1 { "" } else { "s" });
        match &self.state {
            State::Building(None) => return ("Building…".into(), Tone::Plain),
            State::Building(Some((done, all))) => return (format!("Building, {done} of {all} parts are done…"), Tone::Plain),
            State::Testing => return (format!("{} so far…", tests(ran)), Tone::Plain),
            State::Stopped => return ("You stopped the tests.".into(), Tone::Plain),
            State::Failed(why) => return (why.clone(), Tone::Bad),
            State::Done if !self.wrong.is_empty() => return ("The code does not compile.".into(), Tone::Bad),
            State::Done if ran == 0 => return ("It compiles, but no test ran.".into(), Tone::Plain),
            State::Done => {}
        }
        if !self.compares {
            return match failed {
                0 if ran == 1 => ("The only test passes.".into(), Tone::Good),
                0 => (format!("All {} pass.", tests(ran)), Tone::Good),
                _ => (format!("{failed} of {} fail{}.", tests(ran), if failed == 1 { "s" } else { "" }), Tone::Bad),
            };
        }
        match (self.agrees, failed) {
            (Some(true), 0) if ran == 1 => ("It finds the same as R.".into(), Tone::Good),
            (Some(true), 0) => (format!("It finds the same as R. All {} pass.", tests(ran)), Tone::Good),
            (Some(true), _) => (format!("It finds the same as R, but {failed} of {} fail{}.", tests(ran), if failed == 1 { "s" } else { "" }), Tone::Bad),
            (Some(false), _) => ("It does not find the same as R.".into(), Tone::Bad),
            (None, 0) => (format!("{} pass{}, but none compares it with R.", tests(ran), if ran == 1 { "es" } else { "" }), Tone::Plain),
            (None, _) => (format!("{failed} of {} fail{}, and none compares it with R.", tests(ran), if failed == 1 { "s" } else { "" }), Tone::Bad),
        }
    }
}

// ---- Ways to use it

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    Browser,
    Window,
    Server,
    /// Puts the window into a folder for others.
    Folder,
    /// One of the programs of a plain project, by its number.
    Program(u64),
    /// Builds that one for others.
    Release(u64),
}

impl Way {
    pub const SHOWN: [Self; 3] = [Self::Browser, Self::Window, Self::Server];

    /// What its terminal is called, and what Cargo has to do. `None` if there is no such program any more.
    fn order(self, programs: &[Program]) -> Option<(String, Vec<String>)> {
        let words = |name: &str, all: &[&str]| Some((name.to_owned(), all.iter().map(|w| (*w).to_owned()).collect()));
        let program = |id: u64| programs.iter().find(|p| p.id == id);
        match self {
            Self::Browser => words("Browser", &["run", "-p", "build-app", "--", "serve"]),
            Self::Window => words("Window", &["run", "-p", "project-app", "--features", "desktop"]),
            Self::Server => words("Server", &["run", "-p", "project-server"]),
            Self::Folder => words("Build Window", &["run", "-p", "build-app", "--", "desktop"]),
            Self::Program(id) => program(id).and_then(|p| words(&p.name, &["run", "-p", &p.package, "--bin", &p.name])),
            Self::Release(id) => program(id).and_then(|p| words(&format!("Build {}", p.name), &["build", "--release", "-p", &p.package, "--bin", &p.name])),
        }
    }

    /// Whether it answers at an address.
    fn serves(self) -> bool {
        matches!(self, Self::Browser | Self::Server)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Phase {
    Idle,
    Building(Option<(usize, usize)>),
    /// It answers at this address.
    Ready(String),
    /// Its window is open.
    Open,
    /// It ended, and it should not have.
    Broken,
}

impl Phase {
    pub fn runs(&self) -> bool {
        matches!(self, Self::Building(_) | Self::Ready(_) | Self::Open)
    }
}

/// How far something is, from the lines of its terminal and whether it is over.
fn phase(way: Way, lines: &[String], ended: Option<&str>) -> Phase {
    if let Some(how) = ended {
        return if how.contains("exit code") { Phase::Broken } else { Phase::Idle };
    }
    if way.serves() {
        let address = lines.iter().rev().find_map(|l| l.trim().strip_prefix("Ready at "));
        if let Some(address) = address.filter(|a| a.starts_with("http://127.0.0.1:") && !a.contains(char::is_whitespace)) {
            return Phase::Ready(address.to_owned());
        }
    } else if matches!(way, Way::Window | Way::Program(_)) && lines.iter().any(|l| l.trim_start().starts_with("Running `")) {
        return Phase::Open;
    }
    Phase::Building(lines.iter().rev().find_map(|l| cargo::progress(l)))
}

// ---- The page

/// What is installed on this computer.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Tools {
    pub cargo: Option<PathBuf>,
    /// Whether Rust can build for browsers.
    pub browser: bool,
}

/// How Chevron uses Cargo. Tests put something of their own here.
pub struct Hands {
    pub look: Arc<dyn Fn(&str) -> Tools + Send + Sync>,
    pub test: Arc<dyn Fn(&Path, &str, &Brake, &mut dyn FnMut(&str)) -> Result<(), String> + Send + Sync>,
}

impl Hands {
    pub fn real() -> Self {
        Self {
            look: Arc::new(|root| {
                let cargo = cargo::find();
                Tools { browser: cargo.as_ref().is_some_and(|c| cargo::builds_for_browsers(c, root)), cargo }
            }),
            test: Arc::new(cargo::test),
        }
    }
}

pub enum Happened {
    Seen { root: String, seen: Option<Box<Seen>>, tools: Option<Tools> },
    /// Something new from the tests, all of it since the last time.
    Heard { check: u64, news: Vec<News> },
    Over { check: u64, result: Result<(), String> },
    /// The text of a script that should run.
    Script { path: String, text: Option<String> },
}

#[derive(Default)]
pub struct Chain {
    pub shown: bool,
    pub hands: Option<Hands>,
    /// `None` for a project without such parts.
    pub seen: Option<Seen>,
    /// `None` until somebody has looked.
    pub tools: Option<Tools>,
    looking: bool,
    again: bool,
    pub check: Option<Check>,
    /// Counts the checks, so that late news from an old one is not taken for new.
    last: u64,
    /// The terminals of each way.
    ways: Vec<(Way, u64)>,
    /// The page of these was opened, or the files were looked at again after they ended.
    greeted: Vec<u64>,
    /// The research runs.
    pub running: bool,
    /// Start this program as soon as it is clear where Cargo is.
    wanted: Option<Way>,
}

/// What makes sense to do next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Next {
    GetRust,
    Research,
    Check,
    Open,
    /// Something is on its way, or everything is done.
    Nothing,
}

impl Chain {
    /// Whether the research has changed since R wrote down what it finds.
    pub fn is_older(&self) -> bool {
        self.seen.as_ref().is_some_and(|s| s.research.zip(s.found).is_some_and(|(research, found)| research > found + TOGETHER))
    }

    /// Whether something that the tests are about has changed since they ran.
    pub fn is_stale(&self) -> bool {
        self.seen.as_ref().zip(self.check.as_ref()).is_some_and(|(s, c)| !c.runs() && s.tested.is_some_and(|t| t > c.began))
    }

    /// The core agrees with R, as it is now.
    pub fn is_right(&self) -> bool {
        self.check.as_ref().is_some_and(Check::is_right) && !self.is_stale()
    }

    pub fn next(&self, terminals: &[Terminal]) -> Next {
        let Some(seen) = &self.seen else { return Next::Nothing };
        if self.running || self.check.as_ref().is_some_and(Check::runs) {
            return Next::Nothing;
        }
        if seen.script.is_some() && (seen.found.is_none() || self.is_older()) {
            return Next::Research;
        }
        match &self.tools {
            None => Next::Nothing,
            Some(tools) if tools.cargo.is_none() => Next::GetRust,
            Some(_) if !self.is_right() => Next::Check,
            Some(_) if seen.ways().iter().any(|w| self.phase(*w, terminals).runs()) => Next::Nothing,
            Some(_) if seen.ways().is_empty() => Next::Nothing,
            Some(_) => Next::Open,
        }
    }

    pub fn terminal_of(&self, way: Way) -> Option<u64> {
        self.ways.iter().find(|w| w.0 == way).map(|w| w.1)
    }

    pub fn phase(&self, way: Way, terminals: &[Terminal]) -> Phase {
        let terminal = self.terminal_of(way).and_then(|id| terminals.iter().find(|t| t.id == id));
        terminal.map_or(Phase::Idle, |t| phase(way, &t.text(), t.ended.as_deref()))
    }
}

/// The first port that nobody uses. The project's own server says so if this one is taken in the meantime.
fn free_port() -> u16 {
    if cfg!(test) {
        return PORT;
    }
    (PORT..PORT + 50).find(|port| std::net::TcpListener::bind(("127.0.0.1", *port)).is_ok()).unwrap_or(0)
}

impl App {
    pub fn show_app(&mut self, ctx: &Context) {
        if !self.is_here(ctx, "This page is there") {
            return;
        }
        if self.chain.seen.is_none() {
            return self.tell(ctx, "This page is for projects in Rust. New Project… makes one: Rust Program or Scientific App");
        }
        self.front();
        self.chain.shown = true;
        self.look_at_chain(ctx);
    }

    /// See what is there. For projects without such parts that only takes a moment.
    pub fn look_at_chain(&mut self, ctx: &Context) {
        let Some(root) = self.local_root() else {
            self.chain.seen = None;
            return;
        };
        if self.chain.seen.as_ref().is_some_and(|s| !same_path(&s.root, &root)) {
            // Whatever runs for the other project goes on in its terminal.
            let hands = self.chain.hands.take();
            self.chain = Chain { hands, looking: self.chain.looking, last: self.chain.last, ..Default::default() };
        }
        if self.chain.looking {
            self.chain.again = true;
            return;
        }
        self.chain.looking = true;
        let asked = self.chain.shown || self.chain.wanted.is_some();
        // Somebody may have installed Rust in the meantime.
        let unknown = self.chain.tools.as_ref().is_none_or(|t| t.cargo.is_none());
        let look = self.chain.hands.as_ref().filter(|_| asked && unknown).map(|h| h.look.clone());
        self.quietly(ctx, move || {
            let seen = see(&root).map(Box::new);
            let tools = look.filter(|_| seen.is_some()).map(|look| look(&root));
            Event::Chain(Happened::Seen { root, seen, tools })
        });
    }

    #[cfg(test)]
    pub fn chain_is_busy(&self) -> bool {
        self.chain.looking
    }

    pub fn chain_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Seen { root, seen, tools } => {
                self.chain.looking = false;
                let here = self.local_root().is_some_and(|r| r == root);
                if here {
                    self.chain.seen = seen.map(|s| *s);
                    self.chain.tools = tools.or(self.chain.tools.take());
                    if self.chain.seen.is_none() && self.chain.shown {
                        self.back();
                    }
                    if self.chain.tools.is_some() && let Some(way) = self.chain.wanted.take() {
                        self.start_way(ctx, way);
                    }
                }
                if std::mem::take(&mut self.chain.again) || !here || (self.chain.shown && self.chain.tools.is_none() && self.chain.hands.is_some()) {
                    self.look_at_chain(ctx);
                }
            }
            Happened::Heard { check, news } => {
                let run = self.chain.check.as_mut().filter(|c| c.id == check && c.runs());
                if let Some((run, seen)) = run.zip(self.chain.seen.as_ref()) {
                    news.into_iter().for_each(|new| run.hear(new, seen.parts.as_ref()));
                }
            }
            Happened::Over { check, result } => {
                if let Some(run) = self.chain.check.as_mut().filter(|c| c.id == check && c.runs()) {
                    run.state = result.map_or_else(State::Failed, |()| State::Done);
                }
                self.look_at_chain(ctx);
            }
            Happened::Script { path, text: Some(text) } => {
                let Some(language) = Language::of(&ending(&path)) else { return };
                self.chain.running = true;
                self.run_code(ctx, language, Code { text, file: path, line: 0, scope: Scope::File });
            }
            Happened::Script { path, text: None } => self.fail(ctx, format!("{} cannot be read", file_name(&path))),
        }
    }

    /// Run the script that decides what is right, in the usual session.
    pub fn run_research(&mut self, ctx: &Context) {
        let Some((root, script)) = self.chain.seen.as_ref().and_then(|s| Some((s.root.clone(), s.script.clone()?))) else { return };
        let path = Machine::Local.join(&root, &script);
        // What the user has typed counts, also before it is saved.
        let typed = self.docs.iter().find(|d| d.machine.is_local() && d.path.as_ref().is_some_and(|p| same_path(p, &path))).map(|d| d.text.clone());
        self.job(ctx, move || {
            let text = typed.or_else(|| dataflow::written(Path::new(&path)));
            Event::Chain(Happened::Script { path, text })
        });
    }

    /// Run the tests, which compare the core with what R finds.
    pub fn check_core(&mut self, ctx: &Context) {
        let Some((root, compares)) = self.chain.seen.as_ref().map(|s| (s.root.clone(), s.parts.is_some())) else { return };
        let Some((test, cargo)) = self.chain.hands.as_ref().map(|h| h.test.clone()).zip(self.chain.tools.as_ref().and_then(|t| t.cargo.clone())) else { return };
        self.chain.last += 1;
        let (id, brake) = (self.chain.last, Arc::new(Brake::default()));
        self.chain.check = Some(Check::new(id, compares, brake.clone()));
        let tell = self.posting(ctx);
        std::thread::spawn(move || {
            let mut listener = Listener::default();
            let (mut waiting, mut told) = (Vec::new(), Instant::now());
            let result = test(&cargo, &root, &brake, &mut |line| {
                waiting.extend(listener.hear(line));
                // A build says a lot. Nobody can read faster than this.
                if !waiting.is_empty() && told.elapsed() > Duration::from_millis(60) {
                    tell(Event::Chain(Happened::Heard { check: id, news: std::mem::take(&mut waiting) }));
                    told = Instant::now();
                }
            });
            waiting.extend(listener.end());
            tell(Event::Chain(Happened::Heard { check: id, news: waiting }));
            tell(Event::Chain(Happened::Over { check: id, result }));
        });
    }

    pub fn stop_check(&mut self) {
        if let Some(check) = self.chain.check.as_mut().filter(|c| c.runs()) {
            check.brake.pull();
            check.state = State::Stopped;
        }
    }

    /// Something for the user's agent to do. What the tests say can have numbers from data in it, so that stays out.
    pub fn ask_to_fix_core(&mut self, ctx: &Context) {
        let Some((seen, check)) = self.chain.seen.as_ref().zip(self.chain.check.as_ref()) else { return };
        let mut what = Vec::new();
        what.extend(check.wrong.iter().take(5).map(|f| format!("- {}, line {}: {}", f.file, f.line, f.text)));
        what.extend(check.failures().take(10).map(|t| format!("- the test {} fails ({})", t.name, t.place())));
        let what = what.join("\n");
        let mut text = match &seen.parts {
            Some(parts) => format!("Use Chevron to make the core in {} right again:\n{what}\n{} decides what is right, so leave {} as it is.", parts.core, parts.research, parts.expected),
            None => format!("Use Chevron to make this right again:\n{what}\nThe tests say what is right, so leave them as they are. If one of them is wrong, tell me."),
        };
        if Path::new(&seen.root).join(crate::guide::RULES).is_file() {
            text += " Read AGENTS.md first.";
        }
        self.say_to_agent(ctx, text);
    }

    /// Build the app and start it, in a terminal that shows what happens.
    pub fn start_way(&mut self, ctx: &Context, way: Way) {
        let Some(cargo) = self.chain.tools.as_ref().and_then(|t| t.cargo.clone()) else { return };
        if self.chain.phase(way, &self.terminals).runs() {
            return;
        }
        let Some((name, arguments)) = way.order(self.chain.seen.as_ref().map_or(&[], |s| &s.programs)) else { return };
        self.end_way(way);
        // Both answer at an address, and one server is enough.
        for other in Way::SHOWN.into_iter().filter(|w| w.serves() && way.serves()) {
            self.end_way(other);
        }
        let mut given = vec![("CARGO_TERM_PROGRESS_WHEN".to_owned(), "always".to_owned())];
        given.extend(cargo::paths(&cargo).map(|paths| ("PATH".to_owned(), paths)));
        if way.serves() {
            given.push(("PORT".into(), free_port().to_string()));
        }
        self.begin_way(ctx, way, name, &cargo, arguments, given);
    }

    fn begin_way(&mut self, ctx: &Context, way: Way, name: String, program: &Path, args: Vec<String>, given: Vec<(String, String)>) {
        let Some(root) = self.local_root() else { return };
        let start = Start { name, program: program.to_string_lossy().into_owned(), args, folder: Some(root), given };
        if let Some(id) = self.start_terminal(ctx, start) {
            self.chain.ways.retain(|w| w.0 != way);
            self.chain.ways.push((way, id));
            // What it prints is what somebody wants to see, and it may ask for something.
            if matches!(way, Way::Program(_)) {
                self.go_to_terminal(id);
            }
        }
    }

    /// Run the program that a file belongs to. Rust builds what is on disk.
    pub fn run_rust(&mut self, ctx: &Context, path: &str) {
        let Some(seen) = &self.chain.seen else { return self.tell(ctx, "To run this file, open the folder with its Cargo.toml") };
        let name = Machine::Local.relative(&seen.root, path).map(|n| n.replace('\\', "/")).unwrap_or_default();
        // Its own program, or the one of the package that it is in.
        let near = |p: &&Program| p.source.split_once("src/").is_some_and(|(folder, _)| name.starts_with(folder));
        let program = seen.programs.iter().find(|p| p.source == name).or_else(|| seen.programs.iter().filter(near).max_by_key(|p| p.source.find("src/")));
        let Some(way) = program.map(|p| Way::Program(p.id)) else {
            let text = if seen.parts.is_some() { "The page App starts this project" } else { "There is no program here to run. The page App runs the tests" };
            return self.tell(ctx, text);
        };
        if self.docs.iter().any(|d| d.dirty && d.extension() == "rs") {
            return self.tell(ctx, "Save your work first. Rust builds what is on disk");
        }
        match &self.chain.tools {
            Some(tools) if tools.cargo.is_some() => {
                self.end_way(way);
                self.start_way(ctx, way);
            }
            // The page says how to get it.
            Some(_) => self.show_app(ctx),
            None => {
                self.chain.wanted = Some(way);
                self.look_at_chain(ctx);
            }
        }
    }

    /// Stop what runs, or take away what is left of it.
    pub fn end_way(&mut self, way: Way) {
        if let Some(id) = self.chain.terminal_of(way) {
            self.chain.ways.retain(|w| w.0 != way);
            self.close_terminal(id, true);
        }
    }

    /// A way that runs, as if its terminal had said this.
    #[cfg(feature = "shot")]
    pub fn pretend_way(&mut self, way: Way, text: &str) {
        let id = match self.chain.terminal_of(way) {
            Some(id) => id,
            None => {
                let id = self.new_id();
                let name = way.order(self.chain.seen.as_ref().map_or(&[], |s| &s.programs)).map_or_else(String::new, |o| o.0);
                self.terminals.push(Terminal::pretend(id, &name));
                self.chain.ways.push((way, id));
                // The browser of this computer stays closed.
                self.chain.greeted.push(id);
                id
            }
        };
        if let Some(terminal) = self.terminals.iter_mut().find(|t| t.id == id) {
            terminal.print(text);
        }
    }

    /// Get what Rust needs to build for browsers.
    pub fn get_browser_part(&mut self, ctx: &Context) {
        let Some(cargo) = self.chain.tools.as_ref().and_then(|t| t.cargo.clone()) else { return };
        let rustup = cargo.with_file_name(if cfg!(windows) { "rustup.exe" } else { "rustup" });
        self.end_way(Way::Browser);
        self.begin_way(ctx, Way::Browser, "Browser".into(), &rustup, ["target", "add", cargo::BROWSER].map(str::to_owned).into(), Vec::new());
    }

    /// Once in every frame: open the page as soon as something answers, and look again when something is over.
    pub fn follow_chain(&mut self, ctx: &Context) {
        if self.chain.running && !self.code_is_running() && self.dialog.is_none() && self.busy == 0 {
            self.chain.running = false;
            self.look_at_chain(ctx);
        }
        for (way, id) in self.chain.ways.clone() {
            if self.chain.greeted.contains(&id) {
                continue;
            }
            let Some(terminal) = self.terminals.iter().find(|t| t.id == id) else {
                self.chain.ways.retain(|w| w.1 != id);
                continue;
            };
            if terminal.ended.is_some() {
                self.chain.greeted.push(id);
                // It may have been about a missing part of Rust.
                self.chain.tools = self.chain.tools.take().filter(|t| t.browser || way != Way::Browser);
                self.look_at_chain(ctx);
            } else if way == Way::Browser && let Phase::Ready(address) = phase(way, &terminal.text(), None) {
                self.chain.greeted.push(id);
                ctx.open_url(OpenUrl::new_tab(address));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;
    use crate::project::{Draft, Kind, create};

    fn project() -> (TempDir, String) {
        let dir = TempDir::new();
        let home = dir.0.join("Projects").to_string_lossy().into_owned();
        let root = create(&home, &Draft { name: "Flu Season".into(), kind: Kind::App, ..Default::default() }).unwrap();
        (dir, root)
    }

    fn put(root: &str, name: &str, text: &str) {
        let path = Path::new(root).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn age(root: &str, name: &str, seconds: u64) {
        let file = fs::File::options().write(true).open(Path::new(root).join(name)).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(seconds)).unwrap();
    }

    fn checked(text: &str) -> Check {
        let (mut listener, mut check) = (Listener::default(), Check::new(1, true, Default::default()));
        let paths = ["research", "core", "app", "server", "shared", "core/tests/from_r.csv", "core/tests/agrees_with_r.rs"].map(str::to_owned);
        let [research, core, app, server, shared, expected, agrees] = paths;
        let parts = Parts { research, core, app, server, shared, expected, agrees };
        text.lines().flat_map(|l| listener.hear(l)).for_each(|news| check.hear(news, Some(&parts)));
        if check.runs() {
            check.state = State::Done;
        }
        check
    }

    #[test]
    fn a_new_scientific_app_has_all_its_parts() {
        let (_dir, root) = project();
        let seen = see(&root).unwrap();
        assert_eq!((seen.script.as_deref(), seen.others), (Some("research/estimate.R"), 0));
        assert!(seen.found.is_some() && seen.handed.is_none());
        let [product] = seen.products.as_slice() else { panic!("{:?}", seen.products) };
        assert_eq!((product.name.as_str(), product.file.as_str(), &product.trouble), ("Weekly visits", "research/example.csv", &None));
        let mut chain = Chain { seen: Some(seen), ..Default::default() };
        assert!(!chain.is_older(), "it comes with what R has found");
        assert_eq!(chain.next(&[]), Next::Nothing, "nobody knows yet what is installed");
        chain.tools = Some(Tools::default());
        assert_eq!(chain.next(&[]), Next::GetRust);
        chain.tools = Some(Tools { cargo: Some("cargo".into()), browser: true });
        assert_eq!(chain.next(&[]), Next::Check);
        let parts = parts(&manifest(&root, "").unwrap()).unwrap();
        for file in [&parts.expected, &parts.agrees] {
            assert!(Path::new(&root).join(file).is_file(), "{file}");
        }
    }

    #[test]
    fn a_plain_project_has_code_and_a_program() {
        let dir = TempDir::new();
        let home = dir.0.join("Projects").to_string_lossy().into_owned();
        let root = create(&home, &Draft { name: "Clinic Totals".into(), kind: Kind::Rust, ..Default::default() }).unwrap();
        let seen = see(&root).unwrap();
        assert!(seen.parts.is_none() && seen.products.is_empty() && seen.tested.is_some());
        assert_eq!(seen.code.as_deref(), Some("src/lib.rs"));
        let [program] = seen.programs.as_slice() else { panic!("{:?}", seen.programs) };
        assert_eq!((program.name.as_str(), program.source.as_str(), program.built), ("clinic-totals", "src/main.rs", None));
        assert_eq!(program.about, "The program: it reads a file, and prints what the library finds in it.");
        let order = |way: Way| way.order(&seen.programs).unwrap();
        assert_eq!(order(Way::Program(program.id)), ("clinic-totals".into(), ["run", "-p", "clinic-totals", "--bin", "clinic-totals"].map(str::to_owned).into()));
        assert_eq!(order(Way::Release(program.id)).1[..2], ["build", "--release"]);
        assert!(Way::Program(1).order(&seen.programs).is_none(), "one that is gone cannot be started");

        // The tests alone say what is right, and then it can run.
        let mut chain = Chain { tools: Some(Tools { cargo: Some("cargo".into()), browser: false }), seen: Some(seen), ..Default::default() };
        assert_eq!(chain.next(&[]), Next::Check);
        let mut check = Check::new(1, false, Default::default());
        let mut listener = Listener::default();
        cargo::tests::FAILING.replace("FAILED", "ok").lines().flat_map(|l| listener.hear(l)).for_each(|news| check.hear(news, None));
        check.state = State::Done;
        assert_eq!(check.verdict(), ("All 4 tests pass.".into(), Tone::Good));
        chain.check = Some(check);
        assert_eq!(chain.next(&[]), Next::Open);
        put(&root, "tests/more.rs", "// new\n");
        chain.check.as_mut().unwrap().began = SystemTime::now() - Duration::from_secs(60);
        chain.seen = see(&root);
        assert!(chain.is_stale() && chain.next(&[]) == Next::Check);
    }

    #[test]
    fn programs_are_found_where_cargo_finds_them() {
        let dir = TempDir::new();
        let root = dir.0.to_string_lossy().into_owned();
        assert!(see(&root).is_none());
        put(&root, "Cargo.toml", "[workspace]\nmembers = [\"tool\", \"crates/*\", \"../elsewhere\", \"a*b/c\"]\n");
        assert!(see(&root).is_none(), "there is no package yet");
        put(&root, "tool/Cargo.toml", "[package]\nname = \"tool\"\n[[bin]]\nname = \"main-tool\"\npath = \"src/main.rs\"\n[[bin]]\nname = \"special\"\nrequired-features = [\"more\"]\n");
        for file in ["src/main.rs", "src/bin/one.rs", "src/bin/two/main.rs", "src/bin/two/other.rs", "src/bin/special.rs", "src/bin/notes.txt"] {
            put(&root, &format!("tool/{file}"), "fn main() {}\n");
        }
        put(&root, "crates/b/Cargo.toml", "[package]\nname = \"b\"\n");
        put(&root, "crates/b/src/lib.rs", "\n");
        put(&root, "crates/a/Cargo.toml", "[package]\nname = \"a\"\nautobins = false\n");
        put(&root, "crates/a/src/main.rs", "\n");
        put(&root, "crates/notes/README.md", "\n");
        let seen = see(&root).unwrap();
        assert_eq!(seen.code.as_deref(), Some("crates/b/src/lib.rs"));
        let brief: Vec<_> = seen.programs.iter().map(|p| (p.name.as_str(), p.source.as_str())).collect();
        assert_eq!(brief, [("main-tool", "tool/src/main.rs"), ("one", "tool/src/bin/one.rs"), ("two", "tool/src/bin/two/main.rs")]);
        put(&root, "Cargo.toml", "[workspace\n");
        assert!(see(&root).is_none());
        // Chevron itself is one, too.
        let own = see(env!("CARGO_MANIFEST_DIR")).unwrap();
        assert_eq!(own.programs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["chevron"]);
    }

    /// Builds in `target/rust-check`, which is inside this project.
    #[test]
    #[ignore = "builds and runs a small program with the installed Rust"]
    fn a_new_rust_program_works() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("rust-check").join("clinic-totals");
        _ = fs::remove_dir_all(&folder);
        let root = folder.to_string_lossy().into_owned();
        crate::starter::plain("clinic-totals").iter().for_each(|(name, text)| put(&root, name, text));
        let seen = see(&root).unwrap();
        let cargo = cargo::find().expect("Rust is installed");
        let run = |args: &[&str]| {
            let (mut said, mut check, mut listener) = (Vec::new(), Check::new(1, false, Default::default()), Listener::default());
            let offline = |command: &mut std::process::Command| _ = command.env("CARGO_NET_OFFLINE", "true");
            cargo::run(&cargo, &root, args, &offline, &Brake::default(), &mut |line| {
                listener.hear(line).into_iter().for_each(|news| check.hear(news, None));
                said.push(line.to_owned());
            }).unwrap();
            listener.end().into_iter().for_each(|news| check.hear(news, None));
            if check.runs() {
                check.state = State::Done;
            }
            assert!(!said.iter().any(|l| l.starts_with("warning")), "{said:?}");
            (said, check)
        };
        let (_, check) = run(&["test", "--no-fail-fast", "--locked"]);
        assert_eq!(check.verdict(), ("All 2 tests pass.".into(), Tone::Good), "{:?}", check.wrong);
        let id = seen.programs[0].id;
        let words = |way: Way| way.order(&seen.programs).unwrap().1;
        let (said, _) = run(&words(Way::Program(id)).iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(said[said.len() - 3..], ["    31  Harbour", "    24  Hill", "     9  Market"]);
        run(&words(Way::Release(id)).iter().map(String::as_str).collect::<Vec<_>>());
        assert!(see(&root).unwrap().programs[0].built.is_some());
    }

    #[test]
    fn what_has_changed_since_decides_what_comes_next() {
        let (_dir, root) = project();
        let right = cargo::tests::FAILING.replace("FAILED", "ok");
        let mut chain = Chain { tools: Some(Tools { cargo: Some("cargo".into()), browser: true }), seen: see(&root), check: Some(checked(&right)), ..Default::default() };
        assert!(chain.is_right() && chain.next(&[]) == Next::Open);

        // The method has changed, so R has to run again.
        age(&root, "core/tests/from_r.csv", 600);
        chain.seen = see(&root);
        assert!(chain.is_older() && chain.next(&[]) == Next::Research);
        chain.running = true;
        assert_eq!(chain.next(&[]), Next::Nothing);
        chain.running = false;

        // R has found something new, and then the core has not been compared with it.
        chain.check.as_mut().unwrap().began = SystemTime::now() - Duration::from_secs(60);
        age(&root, "core/tests/from_r.csv", 0);
        chain.seen = see(&root);
        assert!(chain.is_stale() && !chain.is_right() && chain.next(&[]) == Next::Check);

        // A sketch beside the script is not the script, and neither is anything in a hidden folder.
        put(&root, "research/a-sketch.R", "plot(1)\n");
        put(&root, "research/.old/first.R", "from_r.csv\n");
        let seen = see(&root).unwrap();
        assert_eq!((seen.script.as_deref(), seen.others), (Some("research/estimate.R"), 1));
    }

    #[test]
    fn the_result_is_about_r_first() {
        let verdict = |text: &str| checked(text).verdict();
        let failing = cargo::tests::FAILING;
        assert_eq!(verdict(failing), ("It does not find the same as R.".into(), Tone::Bad));
        assert_eq!(verdict(&failing.replace("FAILED", "ok")), ("It finds the same as R. All 4 tests pass.".into(), Tone::Good));
        let other = failing.replace("the_same_as_r ... FAILED", "the_same_as_r ... ok").replace("fits_is_read ... ok", "fits_is_read ... FAILED");
        assert_eq!(verdict(&other).0, "It finds the same as R, but 1 of 4 tests fails.");
        assert_eq!(verdict("test a ... ok\n").0, "1 test passes, but none compares it with R.");
        assert_eq!(verdict(cargo::tests::BROKEN).0, "The code does not compile.");
        assert_eq!(verdict("").0, "It compiles, but no test ran.");
        assert!(!checked(cargo::tests::BROKEN).is_right() && !checked("test a ... ok\n").is_right());
        // The core itself gave up while it was compared with R.
        let inside = failing.replace(r"core\tests\agrees_with_r.rs:17:13", r"core\src\lib.rs:9:1");
        assert_eq!(verdict(&inside).0, "It does not find the same as R.");
        assert_eq!(checked(&inside).failures().next().unwrap().place(), "core/src/lib.rs:9");
    }

    #[test]
    #[ignore = "runs the installed R"]
    fn r_finds_the_numbers_that_a_new_app_comes_with() {
        let (_dir, root) = project();
        let numbers = || fs::read_to_string(Path::new(&root).join("core/tests/from_r.csv")).unwrap_or_default().replace('\r', "");
        let came_with = numbers();
        fs::remove_file(Path::new(&root).join("core/tests/from_r.csv")).unwrap();
        let r = crate::session::find(Language::R, "").first().expect("R is installed").clone();
        let ran = std::process::Command::new(r).args(["--no-echo", "--no-restore", "--file=research/estimate.R"]).current_dir(&root).stdin(std::process::Stdio::null()).output().unwrap();
        assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
        assert_eq!(numbers(), came_with);
    }

    /// Builds in `target/app-check`, which is inside this project. What was built there before is used again.
    #[test]
    #[ignore = "builds a whole app with the installed Rust"]
    fn a_new_app_works() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("app-check");
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten().filter(|e| e.file_name() != "target") {
            _ = fs::remove_dir_all(entry.path()).or_else(|_| fs::remove_file(entry.path()));
        }
        let root = folder.to_string_lossy().into_owned();
        crate::starter::files("Flu Season", "Flu Season").iter().for_each(|(name, text)| put(&root, name, text));
        let (hands, brake) = (Hands::real(), Brake::default());
        let tools = (hands.look)(&root);
        assert!(tools.browser, "rustup target add {}", cargo::BROWSER);
        let cargo = tools.cargo.expect("Rust is installed");
        let expected = folder.join("core/tests/from_r.csv");
        let came_with = fs::read_to_string(&expected).unwrap();
        let check = || {
            let mut said = String::new();
            (hands.test)(&cargo, &root, &brake, &mut |line| said += &format!("{line}\n")).unwrap();
            checked(&said)
        };
        let right = check();
        assert!(right.is_right(), "{:?} {:?} {:?}", right.verdict(), right.tests, right.wrong);
        fs::write(&expected, came_with.replacen("16.83", "17.83", 1)).unwrap();
        assert_eq!(check().verdict().0, "It does not find the same as R.");
        fs::write(&expected, came_with).unwrap();

        let mut said = Vec::new();
        cargo::run(&cargo, &root, &["run", "-p", "build-app", "--", "web"], &|_| {}, &brake, &mut |line| said.push(line.to_owned())).unwrap();
        let size = |name: &str| fs::metadata(folder.join("web").join(name)).map_or(0, |m| m.len());
        assert!(size("index.html") > 0 && size("app.js") > 0 && size("app_bg.wasm") > 100_000, "{:?}", said.iter().rev().take(10).collect::<Vec<_>>());
    }

    #[test]
    fn a_table_that_does_not_fit_is_noticed() {
        let (_dir, root) = project();
        let trouble = || see(&root).unwrap().products.into_iter().map(|p| (p.name, p.trouble, p.unsure)).collect::<Vec<_>>();
        put(&root, "research/example.csv", "\u{feff}\"group\",visits\nchanged,1\n");
        assert_eq!(trouble(), [("Weekly visits".into(), Some("The column “period” is missing.".into()), false)]);
        fs::remove_file(Path::new(&root).join("research/example.csv")).unwrap();
        put(&root, "shared/products/clinics.toml", "name = \"Clinics\"\nfile = \"//files.example.org/team/clinics.csv\"\n");
        put(&root, "shared/products/wrong.toml", "name = Clinics\n");
        let all = trouble();
        assert_eq!(all[0].0, "Clinics");
        assert!(all[0].1.as_ref().unwrap().contains("has not looked at it") && all[0].2, "{all:?}");
        assert_eq!(all[1].1.as_deref(), Some("The file is not there."));
        assert!(all[2].1.as_ref().unwrap().starts_with("The description has a mistake in it: ") && !all[2].2, "{all:?}");
    }

    #[test]
    fn only_projects_that_say_so_have_parts() {
        let dir = TempDir::new();
        let root = dir.0.to_string_lossy().into_owned();
        assert_eq!(manifest(&root, "").as_ref().and_then(parts), None);
        put(&root, "Cargo.toml", "[package]\nname = \"x\"\n");
        assert_eq!(manifest(&root, "").as_ref().and_then(parts), None);
        // A project cannot point to other places on this computer.
        for path in ["../secret", "/etc", "C:/x", "a/../../b", ""] {
            put(&root, "Cargo.toml", &format!("[workspace.metadata.chevron]\nresearch = {path:?}\ncore = \"c\"\napp = \"a\"\nserver = \"s\"\nshared = \"d\"\nexpected = \"e\"\nagrees = \"t\"\n"));
            assert_eq!(manifest(&root, "").as_ref().and_then(parts), None, "{path}");
        }
        put(&root, "Cargo.toml", "[workspace.metadata.chevron]\nresearch = \"r\"\ncore = \"c\"\napp = \"a\"\nserver = \"s\"\nshared = \"d\"\nexpected = \"e\"\nagrees = \"t\"\n");
        let seen = see(&root).unwrap();
        assert!(seen.script.is_none() && seen.products.is_empty() && seen.found.is_none());
    }

    #[test]
    fn a_terminal_says_how_far_it_is() {
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        let build = lines("   Compiling a v1\n    Building [==>   ] 12/231: b");
        assert_eq!(phase(Way::Browser, &build, None), Phase::Building(Some((12, 231))));
        assert_eq!(phase(Way::Server, &[], None), Phase::Building(None));
        let ready = lines("     Running `target\\debug\\flu-server.exe`\nReady at http://127.0.0.1:3000\n");
        assert_eq!(phase(Way::Browser, &ready, None), Phase::Ready("http://127.0.0.1:3000".into()));
        assert_eq!(phase(Way::Window, &ready, None), Phase::Open);
        assert_eq!(phase(Way::Folder, &ready, None), Phase::Building(None), "a program that builds is not a window");
        assert_eq!(phase(Way::Browser, &lines("Ready at http://example.org"), None), Phase::Building(None), "only this computer");
        assert_eq!(phase(Way::Window, &ready, Some("It has ended.")), Phase::Idle);
        assert_eq!(phase(Way::Window, &ready, Some("It has ended with exit code 101.")), Phase::Broken);
    }

    #[test]
    fn times_are_told_in_words() {
        let now = SystemTime::now();
        for (seconds, words) in [(5, "just now"), (60, "1 minute ago"), (7_300, "2 hours ago"), (90_000, "1 day ago")] {
            assert_eq!(ago(now - Duration::from_secs(seconds), now), words);
        }
        assert_eq!(ago(now + Duration::from_secs(50), now), "just now");
    }
}
