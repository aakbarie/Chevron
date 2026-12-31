//! Checks Rust code that an agent proposes: whether Rust can read it, whether it compiles, and what the tests say.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;

use super::{Brake, Copy, Fault, News, Order, Outcome, Side, State, Test, is_key};
use crate::cargo;
use crate::locked::Room;
use crate::machine::hidden;

/// What Rust does here. Tests put something of their own in its place.
#[derive(Clone)]
pub struct Hands {
    /// What keeps Rust from reading a text, in this edition of the language.
    pub read: Arc<dyn Fn(&str, &str) -> Vec<Fault> + Send + Sync>,
    /// Runs Cargo, and passes on every line that it prints.
    pub run: Arc<dyn Fn(&Job, &Brake, &mut dyn FnMut(&str)) -> Result<(), String> + Send + Sync>,
}

/// Something for Cargo to do with a copy of a project.
pub struct Job {
    pub copy: PathBuf,
    /// What is built stays here for the next time. The libraries take minutes, and the code of a project seconds.
    pub built: PathBuf,
    /// Use only packages that are on this computer.
    pub offline: bool,
    pub args: Vec<String>,
    /// What it can reach. `None` for everything.
    pub room: Option<Room>,
}

impl Hands {
    pub fn real() -> Self {
        Self { read: Arc::new(read), run: Arc::new(run) }
    }
}

/// `rustfmt` has to understand code to lay it out, and never runs it.
fn read(edition: &str, text: &str) -> Vec<Fault> {
    let said = cargo::find().and_then(|cargo| {
        let mut command = Command::new(cargo.with_file_name(if cfg!(windows) { "rustfmt.exe" } else { "rustfmt" }));
        command.args(["--edition", edition, "--emit", "stdout"]).current_dir(std::env::temp_dir());
        let mut child = hidden(&mut command).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().ok()?;
        let (mut to, text) = (child.stdin.take()?, text.to_owned());
        thread::spawn(move || to.write_all(text.as_bytes()));
        child.wait_with_output().ok()
    });
    let said = said.map(|o| String::from_utf8_lossy(&o.stderr).into_owned()).unwrap_or_default();
    faults(&said)
}

/// Only mistakes with a place count. A tool that is missing is no reason to bother anybody.
fn faults(said: &str) -> Vec<Fault> {
    let mut listener = cargo::Listener::default();
    let news = said.lines().flat_map(|l| listener.hear(l));
    news.filter_map(|n| if let cargo::News::Wrong(fault) = n { Some(fault) } else { None }).collect()
}

fn run(job: &Job, brake: &Brake, hear: &mut dyn FnMut(&str)) -> Result<(), String> {
    let cargo = cargo::find().ok_or("Rust is not on this computer. It comes from rustup.rs.")?;
    let folder = job.copy.to_string_lossy();
    let args: Vec<&str> = job.args.iter().map(String::as_str).collect();
    let set = |command: &mut Command| {
        for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_str().is_some_and(is_key)) {
            command.env_remove(name);
        }
        command.env("CARGO_TARGET_DIR", &job.built);
        if job.offline {
            command.env("CARGO_NET_OFFLINE", "true");
        }
        if let Some(room) = &job.room {
            *command = room.shut(command);
            command.stdin(Stdio::null());
        }
    };
    // A project can say which Rust it wants, so this is about the copy, too.
    if let Some(version) = cargo::version(&cargo, &folder, &set) {
        hear(&format!("cargo {version}"));
    }
    cargo::run(&cargo, &folder, &args, &set, brake, hear)
}

/// The edition of Rust that a file is written in, which its package says. `None` if it belongs to no package.
pub fn edition(name: &str, text_of: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let (mut folder, mut asks_above) = (name, false);
    while !folder.is_empty() {
        folder = folder.rsplit_once('/').map_or("", |f| f.0);
        let manifest = if folder.is_empty() { "Cargo.toml".to_owned() } else { format!("{folder}/Cargo.toml") };
        let Some(manifest) = text_of(&manifest).and_then(|t| t.parse::<toml::Table>().ok()) else { continue };
        let package = if asks_above { manifest.get("workspace").and_then(|w| w.get("package")) } else { manifest.get("package") };
        match package.map(|p| p.get("edition")) {
            Some(Some(toml::Value::String(edition))) => return Some(edition.clone()),
            Some(None) if !asks_above => return Some("2015".into()),
            // Its workspace says it, which may be in the same file.
            Some(Some(_)) => {
                asks_above = true;
                let here = manifest.get("workspace").and_then(|w| w.get("package")?.get("edition")?.as_str());
                if let Some(edition) = here {
                    return Some(edition.to_owned());
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether a file has something to do with which packages a project uses.
fn chooses_packages(name: &str) -> bool {
    let file = crate::document::file_name(name);
    matches!(file, "Cargo.toml" | "Cargo.lock" | "rust-toolchain" | "rust-toolchain.toml") || name.starts_with(".cargo/")
}

/// Whether a file runs as soon as anybody builds the project, or decides what else does: a build script, a macro, or
/// the list of packages. A build script can take in other files. Those are not found here.
pub fn runs_in_build(name: &str, text_of: &dyn Fn(&str) -> Option<String>) -> bool {
    if chooses_packages(name) || name.split('/').any(|part| part == ".cargo") {
        return true;
    }
    let is_code = name.ends_with(".rs");
    let mut folder = name;
    while !folder.is_empty() {
        folder = folder.rsplit_once('/').map_or("", |f| f.0);
        let manifest = if folder.is_empty() { "Cargo.toml".to_owned() } else { format!("{folder}/Cargo.toml") };
        let Some(manifest) = text_of(&manifest).and_then(|t| t.parse::<toml::Table>().ok()) else { continue };
        let Some(package) = manifest.get("package") else { continue };
        let inside = name[folder.len()..].trim_start_matches('/');
        let scripts: Vec<&str> = match package.get("build") {
            None | Some(toml::Value::Boolean(true)) => vec!["build.rs"],
            Some(toml::Value::String(one)) => vec![one],
            Some(toml::Value::Array(all)) => all.iter().filter_map(toml::Value::as_str).collect(),
            Some(_) => Vec::new(),
        };
        let is_script = |script: &str| {
            let script = script.trim_start_matches("./");
            // What is beside it belongs to it, unless that is where all of the code is.
            let beside = script.rsplit_once('/').map(|f| f.0).filter(|f| *f != "src");
            inside == script || is_code && beside.is_some_and(|f| inside.strip_prefix(f).is_some_and(|rest| rest.starts_with('/')))
        };
        let is_macro = manifest.get("lib").is_some_and(|lib| ["proc-macro", "proc_macro"].iter().any(|k| lib.get(k).and_then(toml::Value::as_bool) == Some(true)));
        return is_macro && is_code && !is_test(name) || scripts.into_iter().any(is_script);
    }
    // Nobody can say which package it belongs to, so its name has to do.
    crate::document::file_name(name) == "build.rs"
}

pub fn is_test(name: &str) -> bool {
    name.ends_with(".rs") && name.split('/').rev().skip(1).any(|folder| folder == "tests")
}

/// The line where the tests inside a file with code begin, counted from 1.
pub fn tests_inside(text: &str) -> Option<usize> {
    text.lines().position(|l| l.trim() == "#[cfg(test)]").map(|n| n + 1)
}

/// A test that failed, and the file that Cargo has named for it.
struct Failed {
    of: String,
    test: Test,
}

/// What one run has found out.
#[derive(Default)]
struct Heard {
    failed: Vec<Failed>,
    broken: Vec<Fault>,
    trouble: Option<String>,
}

fn follow(hands: &Hands, job: &Job, brake: &Brake, tell: &dyn Fn(News)) -> Result<Heard, String> {
    let (mut listener, mut heard) = (cargo::Listener::default(), Heard::default());
    let mut take = |news| match news {
        cargo::News::Progress(done, all) => tell(News::Progress(done, all)),
        // Its message comes later.
        cargo::News::Test(test) if test.outcome == Outcome::Failed => heard.failed.push(Failed { of: test.file.clone(), test }),
        cargo::News::Test(test) => tell(News::Test(test)),
        cargo::News::Says { name, file, line, at, text } => {
            if let Some(Failed { test, .. }) = heard.failed.iter_mut().rev().find(|f| f.test.name == name && f.of == file) {
                test.message = text;
                (test.file, test.line) = (at.unwrap_or(file), line);
            }
        }
        // The code and its tests are two parts for Rust, and both complain.
        cargo::News::Wrong(fault) if !heard.broken.contains(&fault) => heard.broken.push(fault),
        cargo::News::Wrong(_) | cargo::News::Ended => {}
        cargo::News::Remark(fault) => tell(News::Remark(fault)),
        cargo::News::Trouble(why) => heard.trouble = heard.trouble.take().or(Some(why)),
    };
    (hands.run)(job, brake, &mut |line| match line.strip_prefix("cargo ") {
        Some(version) => tell(News::Tool(format!("Cargo {version}"))),
        None => listener.hear(line).into_iter().for_each(&mut take),
    })?;
    listener.end().into_iter().for_each(take);
    Ok(heard)
}

/// Where a test is written, if the place where it failed is not in the project.
fn find(copy: &Copy, name: &str) -> Option<(String, usize)> {
    // An example in the documentation: “core/src/lib.rs - estimate (line 12)”.
    if let Some((file, rest)) = name.split_once(" - ") {
        let line = rest.rsplit_once("(line ").and_then(|r| r.1.trim_end_matches(')').parse().ok());
        return Some((file.replace('\\', "/"), line.unwrap_or(1)));
    }
    let start = format!("fn {}(", name.rsplit("::").next().unwrap_or(name));
    copy.names.iter().filter(|n| n.ends_with(".rs")).find_map(|n| {
        // A test may have put something else in the place of a file.
        let path = std::fs::canonicalize(copy.at.join(n)).ok().filter(|p| p.is_file() && std::fs::canonicalize(&copy.at).is_ok_and(|at| p.starts_with(at)))?;
        let text = std::fs::read_to_string(path).ok()?;
        let line = text.lines().position(|l| l.contains(&start))?;
        Some((n.clone(), line + 1))
    })
}

/// A room for Cargo. It can read all packages, but not the passwords for places where packages are published.
fn room(order: &Order, copy: &Copy, built: &Path) -> Room {
    let mut room = Room::new(Path::new(&order.root), &copy.spare, &copy.at);
    let home = |name, usual| std::env::var_os(name).map_or_else(|| crate::places::home().join(usual), PathBuf::from);
    let cargo = home("CARGO_HOME", ".cargo");
    for part in ["bin", "registry", "git", "config", "config.toml", "env", ".package-cache", ".package-cache-mutate", ".global-cache"] {
        room.also_read(&cargo.join(part));
    }
    room.also_read(&home("RUSTUP_HOME", ".rustup"));
    room.also_write(built);
    room
}

/// Build the copy and run its tests, and again without the changes if something is wrong.
pub(super) fn test(hands: &Hands, order: &Order, copy: &Copy, brake: &Brake, tell: &dyn Fn(News)) -> Result<(), String> {
    let offline = order.pieces.iter().any(|p| chooses_packages(&p.name));
    let built = Path::new(&order.root).join("target").join("checks");
    if order.locked {
        std::fs::create_dir_all(&built).map_err(|e| e.to_string())?;
    }
    let job = |copy: &Copy, args: Vec<String>| {
        let room = order.locked.then(|| room(order, copy, &built));
        Job { copy: copy.at.clone(), built: built.clone(), offline: offline || order.locked, args, room }
    };
    let words = |all: &[&str]| all.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    // Packages that the project uses anyway may still have to come from the network. Fetching them runs none of their
    // code, and none of the agent's: this copy is new, and what the agent has changed is not about packages.
    let fetched = if order.locked && !offline {
        let host = format!("{}-apple-darwin", std::env::consts::ARCH);
        let fetch = Job { copy: copy.at.clone(), built: built.clone(), offline: false, args: words(&["fetch", "--target", &host]), room: None };
        follow(hands, &fetch, brake, &|_| {}).unwrap_or_default()
    } else {
        Heard::default()
    };
    let mut heard = follow(hands, &job(copy, words(&["test", "--no-fail-fast"])), brake, tell)?;
    if brake.is_pulled() {
        return Ok(());
    }
    if !heard.broken.is_empty() {
        heard.broken.into_iter().for_each(|fault| tell(News::Broken(fault)));
        tell(News::State(State::Comparing));
        let copy = Copy::make(order, Side::Before, brake)?;
        if follow(hands, &job(&copy, words(&["test", "--no-run"])), brake, &|_| {}).is_ok_and(|h| !h.broken.is_empty()) {
            tell(News::BrokenBefore);
        }
        return Ok(());
    }
    // Why something could not be fetched says more than that it is not there.
    if let Some(why) = heard.trouble.map(|why| fetched.trouble.unwrap_or(why)) {
        let more = if offline { "\nThis change is about packages, and Chevron does not fetch any that an agent has chosen." } else { "" };
        return Err(why + more);
    }
    tell(News::Compiles);
    if heard.failed.is_empty() {
        return Ok(());
    }
    for Failed { test, .. } in &mut heard.failed {
        if !copy.names.contains(&test.file) {
            (test.file, test.line) = find(copy, &test.name).map_or((test.file.clone(), None), |(file, line)| (file, Some(line)));
        }
        tell(News::Test(test.clone()));
    }
    tell(News::State(State::Comparing));
    let copy = Copy::make(order, Side::Before, brake)?;
    let only = heard.failed.iter().map(|f| f.test.name.clone());
    let args = words(&["test", "--no-fail-fast", "--", "--exact"]).into_iter().chain(only).collect();
    // If this goes wrong, the failures simply count as new.
    let earlier = follow(hands, &job(&copy, args), brake, &|_| {}).unwrap_or_default();
    let before = heard.failed.iter().filter(|f| earlier.failed.iter().any(|e| e.of == f.of && e.test.name == f.test.name));
    tell(News::Before(before.map(|f| (f.test.file.clone(), f.test.name.clone())).collect()));
    Ok(())
}
