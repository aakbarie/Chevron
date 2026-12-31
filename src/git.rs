//! Works with Git, the program that keeps the history of a project and exchanges it with GitHub.
//!
//! Git does all the work, and nothing here changes how it is set up. It also signs in by itself, in a window of
//! its own, so Chevron never sees a password. This is the only place where Git is started.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use dataflow::{Answer, Cleared, Flow, To};

use crate::agent::{Line, compare};
use crate::explorer::name_of;
use crate::folder;
use crate::hub::{Hub, over_ssh};
use crate::machine::hidden;
use crate::memory::same_path;
use crate::project::usable;
use crate::session;
use crate::ssh::{Askpass, FOR_GIT, Remote, quote};
use far::Service;

/// Longer files are not shown or searched.
const MAX_TEXT: u64 = 1024 * 1024;
const MAX_ALL: u64 = 64 * 1024 * 1024;
/// What Git is told when the user stops it.
pub const STOPPED: &str = "Stopped.";
/// What every Git is told before anything else.
const OPTIONS: [&str; 6] = ["-c", "core.fsmonitor=false", "-c", "core.quotepath=false", "-c", "color.ui=false"];
/// It must not wait for an answer that nobody can give, and speak in a way that can be understood here.
const ENVIRONMENT: [(&str, &str); 5] = [("GIT_TERMINAL_PROMPT", "0"), ("GIT_LITERAL_PATHSPECS", "1"), ("GIT_EDITOR", "true"), ("GIT_MERGE_AUTOEDIT", "no"), ("LC_ALL", "C")];
/// These would lead it to another project.
const FOREIGN: [&str; 3] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"];

// ---- Addresses

/// Where a repository is.
#[derive(Clone, PartialEq, Debug)]
pub struct Repository {
    pub host: String,
    /// The owner and the name.
    pub path: String,
    /// What Git gets to see.
    pub address: String,
}

impl Repository {
    /// Read what people paste: the address of a page, a whole command, or only `owner/name`.
    pub fn parse(text: &str, usual_host: &str) -> Result<Self, String> {
        let text = text.trim().trim_start_matches("git clone ").trim().trim_matches(['"', '\'', '<', '>']).trim_end_matches('/');
        let wrong = || Err("This does not look like the address of a repository.".to_owned());
        // Nearly every server has the same name for everybody who comes by SSH.
        let (user, host, path) = if let Some(rest) = text.strip_prefix("https://") {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            match host.rsplit_once('@') {
                Some((who, _)) if who.contains(':') || who.len() > 39 => return Err("Leave the password out of the address. Git asks you to sign in.".into()),
                Some((_, host)) => (None, host, path),
                None => (None, host, path),
            }
        } else if text.starts_with("http://") {
            return Err("Use the address that starts with https.".into());
        } else if let Some(rest) = text.strip_prefix("ssh://") {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            (Some(host.split_once('@').map_or("git", |h| h.0)), host.split_once('@').map_or(host, |h| h.1), path)
        } else if let Some((user, (host, path))) = text.split_once('@').and_then(|(user, r)| Some((user, r.split_once(':')?))) {
            (Some(user), host, path)
        } else {
            match text.split_once('/') {
                Some((host, path)) if host.contains('.') && path.contains('/') => (None, host, path),
                _ => (None, usual_host, text),
            }
        };
        let host = host.to_lowercase();
        let (name, port) = host.split_once(':').unwrap_or((&host, "1"));
        let plain = |text: &str, more: &str| !text.is_empty() && !text.starts_with(['-', '.']) && text.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c));
        if !plain(name, ".-") || !name.contains('.') || !port.chars().all(|c| c.is_ascii_digit()) || user.is_some_and(|u| !plain(u, ".-_")) {
            return wrong();
        }
        // Pages inside a repository have longer addresses.
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let parts: Vec<&str> = if path.ends_with(".git") { path.split('/').collect() } else { path.split('/').take(2).collect() };
        if parts.len() < 2 || !parts.iter().all(|p| plain(p, "._-")) {
            return wrong();
        }
        let path = parts.join("/").trim_end_matches(".git").to_owned();
        if !usable(name_of(&path)) {
            return wrong();
        }
        let address = user.map_or_else(|| format!("https://{host}/{path}.git"), |user| format!("ssh://{user}@{host}/{path}.git"));
        Ok(Self { host, path, address })
    }

    /// Read the address that a project has for its server. One with a password in it is known without that.
    fn of_project(address: &str) -> Option<Self> {
        let bare = address.split_once("://").and_then(|(kind, rest)| Some(format!("{kind}://{}", rest.split_once('@').filter(|_| kind == "https")?.1)));
        Self::parse(bare.as_deref().unwrap_or(address), "").ok()
    }

    pub fn is_over_ssh(&self) -> bool {
        self.address.starts_with("ssh://")
    }

    pub fn name(&self) -> &str {
        name_of(&self.path)
    }

    /// Its page for the browser.
    pub fn page(&self) -> String {
        format!("https://{}/{}", self.host, self.path)
    }

    pub fn place(&self) -> String {
        format!("{}/{}", self.host, self.path)
    }
}

/// The page on which people create an empty repository, already filled in.
pub fn page_for_new(host: &str, name: &str, about: &str) -> String {
    let encoded = |text: &str| text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    format!("https://{host}/new?name={}&description={}&visibility=private", encoded(&name.replace(' ', "-")), encoded(about))
}

// ---- What a project looks like to Git

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    New,
    Changed,
    Deleted,
    Renamed,
    /// Two people changed the same lines.
    Conflict,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Changed {
    pub name: String,
    /// What it was called before.
    pub from: Option<String>,
    pub state: State,
    pub added: usize,
    pub removed: usize,
    /// Whether it may be pushed later on.
    pub answer: Answer,
    /// Something in it that should not leave this computer.
    pub warning: Option<String>,
    /// Git does not have to be told about it again.
    pub staged: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Commit {
    pub id: String,
    pub title: String,
    pub who: String,
    pub when: String,
    /// It is only on this computer.
    pub fresh: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Status {
    /// The top folder of the repository. All names start there.
    pub top: String,
    /// `None` if an older version is on show.
    pub branch: Option<String>,
    pub branches: Vec<String>,
    /// There is at least one commit.
    pub born: bool,
    pub files: Vec<Changed>,
    pub commits: Vec<Commit>,
    /// The name that Git has for the repository on the server.
    pub remote: Option<String>,
    pub repository: Option<Repository>,
    pub upstream: Option<String>,
    /// Commits that are only here, and those that are only on the server, as far as is known.
    pub ahead: usize,
    pub behind: usize,
    /// A pull has to be finished by hand.
    pub merging: bool,
}

/// What a look at a project found.
#[derive(Clone, PartialEq, Debug)]
pub enum Look {
    /// No history is kept.
    Nothing,
    /// The project itself tells Git to start other programs. That needs a yes.
    Unsure { programs: Vec<String>, mark: String },
    Here(Box<Status>),
}

/// Commits that are about to be pushed.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Outgoing {
    pub commits: usize,
    /// Each file with its size.
    pub files: Vec<(String, u64)>,
    /// Files that may hold data. They need a yes.
    pub data: Vec<String>,
    pub warnings: Vec<String>,
    /// Notebooks without results.
    pub notebooks: HashSet<String>,
    /// Files with a key that Chevron keeps. They stop the push.
    pub keys: Vec<String>,
}

/// How far Git is with something long.
#[derive(Default)]
pub struct Progress {
    pub step: Mutex<String>,
    pub stop: AtomicBool,
}

// ---- The program

#[derive(Clone)]
pub struct Git {
    program: PathBuf,
    /// Only tests need more than what every program gets.
    pub env: Vec<(String, String)>,
    /// Servers that Git reaches over SSH, whatever the address of a project says.
    pub hubs: Vec<Hub>,
    /// The `ssh` for that, and how it can ask the user something.
    pub ssh: Option<(String, Option<Askpass>)>,
    /// The server on which it works, if the project is there.
    far: Option<Arc<Remote>>,
    /// Leave that server alone if there is no connection to it at the moment.
    quiet: bool,
}

/// Output of a program, and what it said about it.
struct Printed {
    out: Vec<u8>,
    says: String,
}

impl Git {
    pub fn find() -> Option<Self> {
        let mut places = session::on_path(&[if cfg!(windows) { "git.exe" } else { "git" }]);
        for (home, inside) in [("ProgramFiles", "Git"), ("LOCALAPPDATA", "Programs/Git")] {
            places.extend(std::env::var_os(home).map(|h| Path::new(&h).join(inside).join("cmd").join("git.exe")));
        }
        places.into_iter().find(|p| session::usable(p)).map(|program| Self { program, env: Vec::new(), hubs: Vec::new(), ssh: None, far: None, quiet: false })
    }

    fn command(&self, folder: &str, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command.args(OPTIONS).args(args).current_dir(folder).envs(ENVIRONMENT);
        for name in FOREIGN {
            command.env_remove(name);
        }
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        hidden(&mut command);
        command
    }

    /// What Git needs on its way to a server: the `ssh` of this computer, which asks in Chevron's window, and the way over
    /// SSH to the servers that are connected like that. The project's own settings stay as they are.
    fn way_out(&self, folder: &str) -> Vec<(String, String)> {
        let found = self.bytes(folder, &["config", "-z", "--get-regexp", r"^(core\.sshcommand|remote\..*url)$"], b"").unwrap_or_default();
        let found = String::from_utf8_lossy(&found).into_owned();
        let found: Vec<(&str, &str)> = found.split('\0').filter_map(|one| one.split_once('\n')).collect();
        let mut out = Vec::new();
        let addresses = found.iter().filter(|(name, _)| name.starts_with("remote.")).map(|(_, address)| *address);
        // An address may hold a password, so this goes through the environment. Everybody can read a command line.
        for (i, (new, old)) in addresses.filter_map(|old| Some((over_ssh(&self.hubs, &Repository::of_project(old)?)?.address, old))).enumerate() {
            out.push((format!("GIT_CONFIG_KEY_{i}"), format!("url.{new}.insteadOf")));
            out.push((format!("GIT_CONFIG_VALUE_{i}"), old.to_owned()));
        }
        if !out.is_empty() {
            out.push(("GIT_CONFIG_COUNT".into(), (out.len() / 2).to_string()));
        }
        let Some((program, ask)) = &self.ssh else { return out };
        // Whoever has told Git which program to use has a reason for it.
        let is_chosen = found.iter().any(|(name, value)| *name == "core.sshcommand" && !value.is_empty()) || ["GIT_SSH", "GIT_SSH_COMMAND"].iter().any(|n| std::env::var_os(n).is_some());
        if !is_chosen {
            let program = quote(&if cfg!(windows) { program.replace('\\', "/") } else { program.clone() });
            let quiet = if ask.is_some() { "" } else { " -o BatchMode=yes" };
            out.push(("GIT_SSH_COMMAND".into(), format!("{program} -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=3{quiet}")));
            out.push(("GIT_SSH_VARIANT".into(), "ssh".into()));
        }
        out.extend(ask.iter().flat_map(|a| a.lend(Some(FOR_GIT), "git")).map(|(name, value)| (name.to_owned(), value)));
        out
    }

    /// Run something that talks to a server.
    fn go_out(&self, folder: &str, args: &[&str], progress: &Progress) -> Result<Printed, String> {
        let mut command = self.command(folder, args);
        command.envs(self.way_out(folder).into_iter().filter(|(name, _)| !self.env.iter().any(|e| e.0 == *name)));
        Self::run(command, b"", progress)
    }

    fn start(&self, folder: &str, args: &[&str], input: &[u8], progress: &Progress) -> Result<Printed, String> {
        Self::run(self.command(folder, args), input, progress)
    }

    fn run(mut command: Command, input: &[u8], progress: &Progress) -> Result<Printed, String> {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("Git could not be started: {e}"))?;
        let (mut stdin, input) = (child.stdin.take().expect("stdin is piped"), input.to_owned());
        std::thread::spawn(move || drop(stdin.write_all(&input)));
        let (done, finished) = mpsc::channel();
        let (out, says) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(String::new())));
        let readers: [(Box<dyn Read + Send>, bool); 2] = [(Box::new(child.stdout.take().expect("stdout is piped")), false), (Box::new(child.stderr.take().expect("stderr is piped")), true)];
        // What it says arrives in pieces, and the latest one is worth showing.
        let (steps, latest) = mpsc::channel::<String>();
        for (mut from, talks) in readers {
            let (out, says, done, steps) = (out.clone(), says.clone(), done.clone(), steps.clone());
            std::thread::spawn(move || {
                let mut part = [0; 16 * 1024];
                let mut line = Vec::new();
                while let Ok(n @ 1..) = from.read(&mut part) {
                    if !talks {
                        out.lock().unwrap().extend_from_slice(&part[..n]);
                        continue;
                    }
                    for byte in &part[..n] {
                        if !matches!(byte, b'\r' | b'\n') {
                            line.push(*byte);
                            continue;
                        }
                        let text = String::from_utf8_lossy(&std::mem::take(&mut line)).trim().to_owned();
                        match friendly(&text) {
                            Some(step) => _ = steps.send(step),
                            None => *says.lock().unwrap() += &format!("{text}\n"),
                        }
                    }
                }
                *says.lock().unwrap() += &String::from_utf8_lossy(&line);
                _ = done.send(());
            });
        }
        let status = loop {
            if let Some(step) = latest.try_iter().last() {
                *progress.step.lock().unwrap() = step;
            }
            if progress.stop.load(Ordering::Relaxed) {
                _ = child.kill();
                _ = child.wait();
                return Err(STOPPED.into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(4)),
                Err(e) => return Err(e.to_string()),
            }
        };
        // Helpers that go on in the background may keep the pipes open.
        for _ in 0..2 {
            _ = finished.recv_timeout(Duration::from_secs(3));
        }
        let printed = Printed { out: std::mem::take(&mut out.lock().unwrap()), says: std::mem::take(&mut says.lock().unwrap()) };
        if status.success() { Ok(printed) } else { Err(format!("{}\n{}", printed.says.trim(), String::from_utf8_lossy(&printed.out).trim()).trim().to_owned()) }
    }

    fn bytes(&self, folder: &str, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
        match &self.far {
            None => self.start(folder, args, input, &Progress::default()).map(|p| p.out),
            Some(remote) => self.bytes_there(remote, folder, args, input),
        }
    }

    /// Several questions that do not depend on each other.
    fn several<const N: usize>(&self, folder: &str, all: [&[&str]; N]) -> Result<[Result<String, String>; N], String> {
        if let Some(remote) = &self.far {
            let mut said = self.several_there(remote, folder, all)?;
            // The first one matters most, so it says what is wrong.
            if let Some(first) = said.first_mut().filter(|s| s.is_err()) {
                *first = self.text(folder, all[0]);
            }
            return Ok(said);
        }
        // Starting Git takes much longer than what it does here, so these run side by side.
        Ok(std::thread::scope(|scope| {
            all.map(|args| scope.spawn(move || self.bytes(folder, args, b"").map(|b| String::from_utf8_lossy(&b).into_owned())))
                .map(|thread| thread.join().unwrap_or(Err("Git could not be asked.".into())))
        }))
    }

    fn text(&self, folder: &str, args: &[&str]) -> Result<String, String> {
        self.bytes(folder, args, b"").map(|b| String::from_utf8_lossy(&b).trim_end().to_owned())
    }

    // ---- Looking

    /// The number of the commit that the project is at. A new project has none.
    pub fn head(&self, folder: &str) -> Option<String> {
        self.text(folder, &["rev-parse", "--verify", "--quiet", "HEAD"]).ok().filter(|id| !id.is_empty())
    }

    /// How things are. Nothing on the server is asked.
    pub fn look(&self, folder: &str, flow: &Flow, trusted: &[String]) -> Result<Look, String> {
        let places = match self.text(folder, &["rev-parse", "--path-format=absolute", "--show-toplevel", "--git-path", "hooks", "--git-path", "MERGE_HEAD"]) {
            Ok(places) => if cfg!(windows) && self.far.is_none() { places.replace('/', "\\") } else { places },
            Err(e) if e.contains("not a git repository") => return Ok(Look::Nothing),
            Err(e) => return Err(self.why(&e)),
        };
        let [top, hooks, merge] = places.lines().collect::<Vec<_>>()[..] else { return Err(self.too_old(folder).unwrap_or("Git gave an answer that is too short.".into())) };
        // Reading the settings starts nothing yet.
        let settings = self.bytes(top, &["config", "--local", "--includes", "--list", "-z"], b"").unwrap_or_default();
        let settings = String::from_utf8_lossy(&settings).into_owned();
        let settings: Vec<(&str, &str)> = settings.split('\0').filter(|s| !s.is_empty()).map(|s| s.split_once('\n').unwrap_or((s, ""))).collect();
        let (programs, mark) = programs(&self.place(top).key(), &settings, &self.hooks(hooks)?);
        if !programs.is_empty() && !trusted.contains(&mark) {
            return Ok(Look::Unsure { programs, mark });
        }
        let mut status = self.status(top, &settings, flow).map_err(|e| self.why(&e))?;
        status.merging = match &self.far {
            None => Path::new(merge).exists(),
            Some(_) => !self.place(top).versions(&[merge.to_owned()])?.is_empty(),
        };
        Ok(Look::Here(Box::new(status)))
    }

    /// Programs that Git starts by itself, and what is in them.
    fn hooks(&self, folder: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
        let is_used = |name: &str| !name.ends_with(".sample");
        let mut hooks: Vec<(String, Vec<u8>)> = match &self.far {
            None => {
                let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file());
                files.filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), p))).filter(|(name, _)| is_used(name)).map(|(name, p)| (name, fs::read(p).unwrap_or_default())).collect()
            }
            Some(_) => {
                let place = self.place(folder);
                // Without the folder there are none.
                let names: Vec<String> = self.place("/").marks(folder, "")?.into_iter().map(|(name, _)| name).filter(|n| is_used(n)).collect();
                if names.is_empty() { Vec::new() } else { place.read_all(&names)?.into_iter().map(|(name, (_, bytes))| (name, bytes)).collect() }
            }
        };
        hooks.sort();
        Ok(hooks)
    }

    fn status(&self, top: &str, settings: &[(&str, &str)], flow: &Flow) -> Result<Status, String> {
        let mut out = Status { top: top.into(), ..Default::default() };
        let [printed, names, ahead, log, counts] = self.several(top, [
            &["--no-optional-locks", "status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"][..],
            &["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"],
            &["rev-list", "--count", "HEAD", "--not", "--remotes"],
            &["log", "-n", "40", "--format=%H%x1f%s%x1f%an%x1f%ar"],
            &["--no-optional-locks", "diff", "HEAD", "--numstat", "-z", "--no-ext-diff", "--no-textconv", "--no-renames"],
        ])?;
        read_status(&printed?, &mut out);
        let names = names?;
        let remotes: Vec<(&str, &str)> = settings.iter().filter_map(|(name, value)| Some((name.strip_prefix("remote.")?.strip_suffix(".url")?, *value))).collect();
        let used = out.upstream.as_ref().and_then(|u| remotes.iter().find(|r| u.starts_with(&format!("{}/", r.0))));
        if let Some((remote, address)) = used.or(remotes.iter().find(|r| r.0 == "origin")).or(remotes.first()) {
            out.repository = Repository::of_project(address);
            out.remote = Some((*remote).to_owned());
        }
        out.branches = names.lines().filter_map(|n| n.strip_prefix("refs/heads/")).map(str::to_owned).collect();
        for name in names.lines().filter_map(|n| n.strip_prefix("refs/remotes/")?.strip_prefix(out.remote.as_deref()?)?.strip_prefix('/')) {
            if name != "HEAD" && !out.branches.iter().any(|b| b == name) {
                out.branches.push(name.to_owned());
            }
        }
        if out.born {
            out.ahead = ahead?.trim().parse().unwrap_or(out.ahead);
            for (i, line) in log?.lines().enumerate() {
                if let [id, title, who, when] = line.split('\x1f').collect::<Vec<_>>()[..] {
                    out.commits.push(Commit { id: id.into(), title: title.into(), who: who.into(), when: when.into(), fresh: i < out.ahead });
                }
            }
            let counts = counts?;
            let counts: HashMap<&str, (usize, usize)> = counts.split('\0').filter_map(|l| {
                let mut parts = l.splitn(3, '\t');
                let (added, removed) = (parts.next()?.parse().unwrap_or(0), parts.next()?.parse().unwrap_or(0));
                Some((parts.next()?, (added, removed)))
            }).collect();
            for file in &mut out.files {
                (file.added, file.removed) = counts.get(file.name.as_str()).copied().unwrap_or_default();
            }
        }
        let (mut read, left) = match &self.far {
            None => Default::default(),
            Some(_) => self.contents_there(top, out.files.iter().filter(|f| f.state != State::Deleted).map(|f| f.name.clone()).collect())?,
        };
        for file in &mut out.files {
            let path = Path::new(top).join(&file.name);
            let text = match &self.far {
                None => fs::metadata(&path).ok().filter(|m| m.is_file() && m.len() <= MAX_TEXT).and_then(|_| text_of(&fs::read(&path).ok()?)),
                Some(_) => read.remove(&file.name).and_then(|bytes| text_of(&bytes)),
            };
            file.answer = flow.answer_with(dataflow::Kind::Repository, &file.name, || text.clone());
            if let Some(text) = text {
                if file.state == State::New {
                    file.added = text.lines().count();
                }
                file.warning = warning(flow, &text);
                // Once it is in a commit, it is hard to get rid of.
                if flow.holds_key(&text) {
                    (file.answer, file.warning) = (Answer::Never, Some("holds a key from Integrations".into()));
                }
            } else if left.contains(&file.name) {
                file.warning = Some("this one yourself, because there are too many to read".into());
            }
        }
        Ok(out)
    }

    /// The changed lines of one file.
    pub fn compare(&self, top: &str, file: &Changed) -> Result<Vec<Line>, String> {
        let not_text = || "This file can't be shown as text.".to_owned();
        let old = file.from.as_deref().unwrap_or(&file.name);
        let before = if file.state == State::New { Vec::new() } else { self.bytes(top, &["cat-file", "blob", &format!("HEAD:{old}")], b"").unwrap_or_default() };
        let (path, place) = (Path::new(top).join(&file.name), self.place(top));
        let size = match &self.far {
            None => fs::metadata(&path).map_or(0, |m| m.len()),
            Some(_) => place.versions(std::slice::from_ref(&file.name))?.values().next().map_or(0, |v| folder::size(v)),
        };
        if size.max(before.len() as u64) > MAX_TEXT {
            return Err("This file is too large to show.".into());
        }
        let after = match &self.far {
            _ if file.state == State::Deleted => Vec::new(),
            None => fs::read(&path).map_err(|e| e.to_string())?,
            Some(_) => place.read_all(std::slice::from_ref(&file.name))?.remove(&file.name).ok_or("It can't be read.")?.1,
        };
        Ok(compare(&text_of(&before).ok_or_else(not_text)?, &text_of(&after).ok_or_else(not_text)?))
    }

    /// The text of a commit and the files in it.
    pub fn describe(&self, top: &str, id: &str) -> Result<String, String> {
        let text = self.text(top, &["show", "--no-ext-diff", "--no-textconv", "--format=%b", "--name-status", "--no-renames", id]).map_err(|e| self.why(&e))?;
        Ok(text.trim().replace('\t', "  "))
    }

    // ---- Changing something here

    /// Start to keep a history.
    pub fn begin(&self, folder: &str) -> Result<(), String> {
        self.text(folder, &["init", "--initial-branch=main"]).map(drop).map_err(|e| self.why(&e))
    }

    /// Commit exactly these files. Anything else stays as it is, even if it was staged elsewhere.
    pub fn commit(&self, status: &Status, names: &[String], message: &str) -> Result<(), String> {
        let top = &status.top;
        let done = |r: Result<Vec<u8>, String>| r.map(drop).map_err(|e| self.why(&e));
        if status.merging {
            let doubtful: Vec<String> = status.files.iter().filter(|f| f.state == State::Conflict).map(|f| f.name.clone()).collect();
            let read = self.place(top).read_all(&doubtful)?;
            if let Some(file) = status.files.iter().find(|f| read.get(&f.name).is_some_and(|(_, bytes)| still_open(bytes))) {
                return Err(format!("{} still has lines that start with <<<<<<<. Decide which ones stay, and remove those marks.", file.name));
            }
            done(self.bytes(top, &["add", "--all"], b""))?;
            return done(self.bytes(top, &["commit", "-m", message], b""));
        }
        let chosen: Vec<&Changed> = status.files.iter().filter(|f| names.contains(&f.name)).collect();
        if let Some(secret) = chosen.iter().find(|f| f.answer == Answer::Never) {
            return Err(format!("{} stays here.", secret.name));
        }
        let list = |names: Vec<&str>| names.iter().flat_map(|n| [n.as_bytes(), b"\0"]).flatten().copied().collect::<Vec<u8>>();
        let from_input = ["--pathspec-from-file=-", "--pathspec-file-nul"];
        let new = list(chosen.iter().filter(|f| !f.staged).map(|f| f.name.as_str()).collect());
        if !new.is_empty() {
            done(self.bytes(top, &["add", "--all", from_input[0], from_input[1]], &new))?;
        }
        let all = list(chosen.iter().flat_map(|f| [Some(f.name.as_str()), f.from.as_deref()]).flatten().collect());
        done(self.bytes(top, &["commit", "--only", "-m", message, from_input[0], from_input[1]], &all))
    }

    /// Who the commits are from.
    pub fn introduce(&self, folder: &str, name: &str, email: &str) -> Result<(), String> {
        self.text(folder, &["config", "--global", "user.name", name]).and_then(|_| self.text(folder, &["config", "--global", "user.email", email])).map(drop).map_err(|e| self.why(&e))
    }

    pub fn switch(&self, top: &str, branch: &str, new: bool) -> Result<(), String> {
        let args = if new { vec!["switch", "-c", branch] } else { vec!["switch", branch] };
        if branch.starts_with('-') {
            return Err(format!("“{branch}” can't be the name of a branch."));
        }
        self.text(top, &args).map(drop).map_err(|e| self.why(&e))
    }

    /// Go back to how it was before the pull.
    pub fn leave_merge(&self, top: &str) -> Result<(), String> {
        self.text(top, &["merge", "--abort"]).map(drop).map_err(|e| self.why(&e))
    }

    // ---- The server

    /// Copy a repository into a folder that does not exist yet.
    pub fn clone(&self, address: &str, folder: &Path, progress: &Progress) -> Result<(), String> {
        let home = folder.parent().ok_or("There is no place for it.")?;
        fs::create_dir_all(home).map_err(|e| e.to_string())?;
        fs::create_dir(folder).map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { "There is a folder with this name already.".into() } else { e.to_string() })?;
        let (home, target) = (home.to_string_lossy(), folder.to_string_lossy());
        let result = self.go_out(&home, &["clone", "--progress", "--", address, &target], progress);
        result.map(drop).map_err(|e| {
            // It was not there before, so only parts of the copy can be in it. Git may need a moment to let go of them.
            for _ in 0..40 {
                if fs::remove_dir_all(folder).is_ok() || !folder.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            explain(&e)
        })
    }

    pub fn connect(&self, top: &str, repository: &Repository) -> Result<(), String> {
        self.text(top, &["remote", "add", "origin", &repository.address]).map(drop).map_err(|e| self.why(&e))
    }

    pub fn disconnect(&self, top: &str) -> Result<(), String> {
        self.text(top, &["remote", "remove", "origin"]).map(drop)
    }

    /// Get what is new, and put it together with what is here. Says whether something is left to decide.
    pub fn pull(&self, status: &Status, progress: &Progress) -> Result<bool, String> {
        let args = ["pull", "--no-rebase", "--no-edit", "--progress"];
        let result = match &self.far {
            None => self.go_out(&status.top, &args, progress),
            // Whatever is inside of this project from other places has an address of its own.
            Some(remote) => self.go_out_there(remote, status, &[&args[..], &["--no-recurse-submodules"]].concat(), Service::Fetch, progress),
        };
        match result {
            Ok(_) => Ok(true),
            Err(e) if e.contains("CONFLICT") => Ok(false),
            Err(e) => Err(self.why(&e)),
        }
    }

    /// What a push would send: every version of every file that is in a commit, but not on the server.
    pub fn outgoing(&self, status: &Status, flow: &Flow) -> Result<Outgoing, String> {
        let top = &status.top;
        let remotes = format!("--remotes={}", status.remote.as_deref().unwrap_or("origin"));
        let known = |args: &[&str]| self.text(top, &[args, &["HEAD", "--not", &remotes]].concat()).map_err(|e| self.why(&e));
        let mut out = Outgoing { commits: known(&["rev-list", "--count"])?.parse().unwrap_or(0), ..Default::default() };
        let list = known(&["rev-list", "--objects"])?;
        let named: Vec<(&str, &str)> = list.lines().filter_map(|l| l.split_once(' ')).filter(|(_, name)| !name.is_empty()).collect();
        let ids = |ids: &[&str]| ids.join("\n").into_bytes();
        let kinds = self.bytes(top, &["cat-file", "--batch-check=%(objecttype) %(objectsize)"], &ids(&named.iter().map(|n| n.0).collect::<Vec<_>>()))?;
        let kinds = String::from_utf8_lossy(&kinds).into_owned();
        let files: Vec<(&str, &str, u64)> = named.iter().zip(kinds.lines()).filter_map(|((id, name), kind)| Some((*id, *name, kind.strip_prefix("blob ")?.parse().ok()?))).collect();
        let mut total = 0;
        let small: Vec<&(&str, &str, u64)> = files.iter().filter(|f| f.2 <= MAX_TEXT && { total += f.2; total <= MAX_ALL }).collect();
        let printed = self.bytes(top, &["cat-file", "--batch"], &ids(&small.iter().map(|f| f.0).collect::<Vec<_>>()))?;
        let mut texts: HashMap<&str, Option<String>> = HashMap::new();
        let mut at = 0;
        for (id, _, size) in &small {
            // One line about the object, the object, and the end of a line.
            let start = at + printed[at..].iter().position(|b| *b == b'\n').ok_or("Git gave an answer that is too short.")? + 1;
            let end = start + *size as usize;
            texts.insert(id, text_of(printed.get(start..end).ok_or("Git gave an answer that is too short.")?));
            at = end + 1;
        }
        for (id, name, size) in files {
            let text = texts.get(id).cloned().flatten();
            if text.as_deref().is_some_and(|t| flow.holds_key(t)) && !out.keys.iter().any(|n| n == name) {
                out.keys.push(name.to_owned());
            }
            if let Some(what) = text.as_deref().and_then(|t| warning(flow, t)) {
                let line = format!("{name}: {what}");
                if !out.warnings.contains(&line) {
                    out.warnings.push(line);
                }
            }
            if text.as_deref().is_some_and(|t| !dataflow::has_results(t)) && name.ends_with(".ipynb") {
                out.notebooks.insert(name.to_owned());
            }
            if flow.answer_with(dataflow::Kind::Repository, name, || text) == Answer::Ask && !out.data.iter().any(|n| n == name) {
                out.data.push(name.to_owned());
                out.notebooks.remove(name);
            }
            match out.files.iter_mut().find(|f| f.0 == name) {
                Some(known) => known.1 += size,
                None => out.files.push((name.to_owned(), size)),
            }
        }
        Ok(out)
    }

    /// Send the commits, once the data library has cleared what is in them.
    pub fn push(&self, status: &Status, to: &To, files: Cleared<Vec<String>>, progress: &Progress) -> Result<(), String> {
        files.deliver(to).map_err(|r| r.why)?;
        let remote = status.remote.as_deref().unwrap_or("origin");
        let args = if status.upstream.is_some() { vec!["push", "--progress"] } else { vec!["push", "--progress", "-u", remote, "HEAD"] };
        let result = match &self.far {
            None => self.go_out(&status.top, &args, progress),
            Some(remote) => self.go_out_there(remote, status, &args, Service::Send, progress),
        };
        result.map(drop).map_err(|e| self.why(&e))
    }
}

impl Changed {
    pub fn new(name: &str, from: Option<&str>, state: State) -> Self {
        Self { name: name.into(), from: from.map(str::to_owned), state, added: 0, removed: 0, answer: Answer::Yes, warning: None, staged: false }
    }
}

impl Outgoing {
    /// Ask the data library. `chosen` says that the user saw which files may hold data, and wants to send them.
    pub fn clear(&self, flow: &Flow, to: &To, project: &str, chosen: bool) -> Result<Cleared<Vec<String>>, String> {
        if let Some(name) = self.keys.first() {
            // It is in a commit already, so taking it out of the file alone does not help.
            let why = flow.refuse_key(to, project, name).why;
            return Err(format!("{why} It is also in a commit that was not pushed yet, so undo that commit or make a new key."));
        }
        flow.others(to, project, &self.files, chosen, |name| !self.notebooks.contains(name)).map_err(|r| r.why)
    }
}

impl Status {
    /// Where a push goes to, for the record.
    pub fn to(&self) -> To {
        To::new(dataflow::Kind::Repository, self.repository.as_ref().map_or_else(|| self.remote.clone().unwrap_or_default(), Repository::place))
    }

    /// The page on which the current branch becomes a pull request.
    pub fn page_for_request(&self) -> Option<String> {
        let branch = self.branch.as_ref().filter(|b| !matches!(b.as_str(), "main" | "master"))?;
        let ready = self.upstream.is_some() && self.ahead == 0;
        self.repository.as_ref().filter(|_| ready).map(|r| format!("{}/compare/{branch}?expand=1", r.page()))
    }
}

/// Programs that the project itself makes Git start, by its own settings and hooks. They do not come with a clone,
/// but they do come with a folder that someone else made. The mark changes with everything about them.
fn programs(top: &str, settings: &[(&str, &str)], hooks: &[(String, Vec<u8>)]) -> (Vec<String>, String) {
    let mut found = Vec::new();
    let mut all = same_name(top).into_bytes();
    for (name, value) in settings {
        let end = name.rsplit('.').next().unwrap_or_default();
        let starts = match name.split('.').next().unwrap_or_default() {
            "core" => matches!(end, "sshcommand" | "askpass" | "gitproxy" | "hookspath"),
            "filter" => matches!(end, "clean" | "smudge" | "process") && !value.starts_with("git-lfs "),
            "credential" => end == "helper",
            "merge" => end == "driver",
            "remote" => matches!(end, "uploadpack" | "receivepack" | "vcs"),
            "gpg" => end == "program",
            _ => false,
        };
        if starts && !value.is_empty() {
            found.push(format!("{name}: {value}"));
        }
    }
    for (name, bytes) in hooks {
        found.push(format!("Hook: {name}"));
        all.extend(bytes);
    }
    all.extend(found.concat().into_bytes());
    (found, format!("{:x}", md5::compute(all)))
}

fn same_name(path: &str) -> String {
    if same_path("A", "a") { path.to_lowercase() } else { path.to_owned() }
}

/// Text with simple ends of lines, or `None` for anything else.
fn text_of(bytes: &[u8]) -> Option<String> {
    (!bytes.contains(&0)).then(|| String::from_utf8_lossy(bytes).replace("\r\n", "\n").trim_start_matches('\u{feff}').to_owned())
}

fn warning(flow: &Flow, text: &str) -> Option<String> {
    flow.warning(text).map(|(line, what)| format!("line {} may hold {}", line + 1, what.name()))
}

/// Whether the marks of a conflict are still in a file.
fn still_open(bytes: &[u8]) -> bool {
    text_of(bytes).is_some_and(|t| t.lines().any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> ")))
}

fn read_status(text: &str, out: &mut Status) {
    let mut parts = text.split('\0');
    while let Some(line) = parts.next() {
        let mut new = |name: &str, from: Option<&str>, state, staged| out.files.push(Changed { staged, ..Changed::new(name, from, state) });
        let field = |n: usize| line.split(' ').nth(n).unwrap_or_default();
        // The name comes last, and may have spaces in it.
        let name = |n: usize| line.splitn(n + 1, ' ').nth(n).unwrap_or_default();
        let marks = field(1).as_bytes();
        let has = |mark: u8| marks.contains(&mark);
        match line.as_bytes().first() {
            Some(b'#') => match field(1) {
                "branch.oid" => out.born = field(2) != "(initial)",
                "branch.head" => out.branch = Some(field(2).to_owned()).filter(|b| b != "(detached)"),
                "branch.upstream" => out.upstream = Some(field(2).to_owned()),
                "branch.ab" => {
                    let count = |n: usize| field(n).trim_start_matches(['+', '-']).parse().unwrap_or(0);
                    (out.ahead, out.behind) = (count(2), count(3));
                }
                _ => {}
            },
            Some(b'?') => new(line.get(2..).unwrap_or_default(), None, State::New, false),
            Some(b'1') if has(b'D') => new(name(8), None, State::Deleted, marks.first() == Some(&b'D')),
            Some(b'1') => new(name(8), None, if has(b'A') { State::New } else { State::Changed }, false),
            Some(b'2') => new(name(9), parts.next(), State::Renamed, false),
            Some(b'u') => new(name(10), None, State::Conflict, false),
            _ => {}
        }
    }
    out.files.sort_by_key(|f| (f.state != State::Conflict, f.name.to_lowercase()));
}

/// What Git is doing, for people who do not know how it works inside.
fn friendly(line: &str) -> Option<String> {
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let (what, rest) = line.split_once(':')?;
    let says = match what {
        "Enumerating objects" | "Counting objects" | "Compressing objects" | "Delta compression using up to" => "Getting ready",
        "Receiving objects" | "Unpacking objects" => "Receiving",
        "Writing objects" => "Sending",
        "Resolving deltas" => "Putting it together",
        "Updating files" | "Filtering content" => "Writing files",
        _ => return None,
    };
    let percent = rest.split('%').next().map(str::trim).filter(|n| rest.contains('%') && n.parse::<u8>().is_ok());
    Some(percent.map_or(format!("{says}…"), |n| format!("{says}: {n}%")))
}

/// What went wrong, in words that say what to do about it.
pub fn explain(says: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|w| says.contains(w));
    let text = if says == STOPPED {
        STOPPED
    } else if has(&["Please tell me who you are", "unable to auto-detect email address", "empty ident name"]) {
        WHO
    } else if has(&["REMOTE HOST IDENTIFICATION HAS CHANGED"]) {
        "The server does not have the SSH key that this computer knows, so nothing was exchanged. Ask the people who run it whether they changed it, before you do anything else."
    } else if has(&["Host key verification failed"]) {
        "Nothing was exchanged, because nobody said that this server can be trusted. Try again, and compare its fingerprint when Chevron asks."
    } else if has(&["SAML SSO", "single sign-on"]) {
        "Your organisation wants you to allow your SSH key first. Open the page with your keys on GitHub, choose Configure SSO beside the key, and authorize it."
    } else if has(&["Permission denied (publickey", "Permission denied, please try again", "Too many authentication failures"]) {
        "The server does not accept the SSH key of this computer. Choose Connect GitHub… to add it there."
    } else if has(&["kex_exchange_identification", "Connection closed by", "Connection reset by"]) {
        "The connection was cut. Your network may not let SSH through to this server."
    } else if has(&["Repository not found", "' not found", "returned error: 404", "does not appear to be a git repository"]) {
        "There is no repository with this address, or your account may not see it."
    } else if has(&["Authentication failed", "could not read Username", "could not read Password", "returned error: 401", "returned error: 403", "Invalid username"]) {
        "Git could not sign in, or your account may not do this. Try again, and sign in when Git opens its window. Or choose Connect GitHub… to use an SSH key instead."
    } else if has(&["SSL certificate", "certificate verify failed", "schannel"]) {
        "The connection could not be trusted, so nothing was exchanged. If your network checks connections with its own certificate, Git has to know it."
    } else if has(&["Could not resolve host", "Failed to connect", "Connection timed out", "Connection refused", "Could not connect"]) {
        "The server cannot be reached. Check the address and your network."
    } else if has(&["[rejected]", "fetch first", "non-fast-forward"]) {
        "There are commits on the server that you do not have yet. Pull first."
    } else if has(&["protected branch", "GH006", "GH013"]) {
        "This branch is protected. Make a new branch, push that one, and open a pull request."
    } else if has(&["would be overwritten by"]) {
        "Some of your changes are in the way. Commit them first, and try again."
    } else if has(&["is not a valid branch name", "not a valid ref name"]) {
        "A branch can't have this name. Use letters, numbers and dashes."
    } else if has(&["dubious ownership"]) {
        "This folder belongs to another account, so Git leaves it alone."
    } else if has(&["unrelated histories"]) {
        "The repository on the server has a different beginning. Use an empty one, or start from a copy of it."
    } else if has(&["There is no tracking information", "no such ref was fetched"]) {
        "This branch is not on the server yet. Push it first."
    } else {
        let line = says.lines().map(str::trim).rfind(|l| ["fatal: ", "error: ", "ERROR: "].iter().any(|p| l.starts_with(p))).or(says.lines().rfind(|l| !l.trim().is_empty()));
        let line = line.unwrap_or("Git did not say why.");
        return line.trim_start_matches("fatal: ").trim_start_matches("error: ").trim_start_matches("ERROR: ").to_owned();
    };
    text.to_owned()
}

/// Git wants a name for the commits.
pub const WHO: &str = "Git does not know your name yet.";

#[path = "git_far.rs"]
mod far;

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::machine::Machine;
    use crate::machine::tests::{TempDir, machines};

    /// The installed Git, which sees none of the user's settings and cannot reach a server. Addresses at
    /// `git.example.org` lead to the folder `server` beside the test's files.
    pub fn alone(dir: &TempDir) -> Git {
        let at = |name: &str| dir.0.join(name).to_string_lossy().replace('\\', "/");
        let settings = format!("[user]\n\tname = Sam\n\temail = sam@example.org\n[core]\n\tautocrlf = true\n[init]\n\tdefaultBranch = main\n[url \"{}/\"]\n\tinsteadOf = https://git.example.org/\n", at("server"));
        fs::write(at("settings"), settings).unwrap();
        let mut git = Git::find().expect("these tests need Git");
        git.env = [("GIT_CONFIG_GLOBAL", at("settings")), ("GIT_CONFIG_NOSYSTEM", "1".into()), ("GIT_ALLOW_PROTOCOL", "file".into()), ("GCM_INTERACTIVE", "never".into())].map(|(n, v)| (n.to_owned(), v)).to_vec();
        git
    }

    /// An empty repository on the pretend server.
    pub fn serve(git: &Git, dir: &TempDir, name: &str) -> String {
        let path = dir.0.join("server/team").join(format!("{name}.git"));
        fs::create_dir_all(&path).unwrap();
        git.text(&path.to_string_lossy(), &["init", "--bare", "--initial-branch=main"]).unwrap();
        format!("https://git.example.org/team/{name}.git")
    }

    /// The same Git for a project here, and for one on a server. Paths with `/` are right for both.
    pub fn everywhere() -> Vec<(TempDir, Git)> {
        machines().into_iter().map(|machine| {
            let dir = TempDir::new();
            let git = alone(&dir);
            let git = match machine {
                Machine::Local => git,
                Machine::Ssh(remote) => Git::on(remote, git.env),
            };
            (dir, git)
        }).collect()
    }

    fn at(dir: &TempDir, name: &str) -> String {
        dir.0.join(name).to_string_lossy().replace('\\', "/")
    }

    fn pull(git: &Git, folder: &str) -> Result<bool, String> {
        git.pull(&here(git, folder), &Progress::default())
    }

    fn write(top: &str, name: &str, text: &str) {
        let path = Path::new(top).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn here(git: &Git, folder: &str) -> Status {
        match git.look(folder, &Flow::default(), &[]).unwrap() {
            Look::Here(status) => *status,
            other => panic!("{other:?}"),
        }
    }

    fn all(git: &Git, folder: &str, message: &str) {
        let status = here(git, folder);
        let names: Vec<String> = status.files.iter().map(|f| f.name.clone()).collect();
        git.commit(&status, &names, message).unwrap();
    }

    fn push(git: &Git, folder: &str) -> Result<(), String> {
        let status = here(git, folder);
        let flow = Flow::default();
        let cleared = git.outgoing(&status, &flow)?.clear(&flow, &status.to(), "Test", false)?;
        git.push(&status, &status.to(), cleared, &Progress::default())
    }

    /// Let this Git go to `git.example.org` over SSH. A script takes the place of `ssh`: it notes whom it was asked for,
    /// and does what the server would do.
    pub fn over_pretend_ssh(git: &mut Git, dir: &TempDir) {
        let at = |name: &str| dir.0.join(name).to_string_lossy().replace('\\', "/");
        let script = format!("while :; do case \"$1\" in -o) shift 2 ;; -T | --) shift ;; *) break ;; esac; done\necho \"$1 $2\" >> '{}'\neval \"set -- $2\"\nexec git \"${{1#git-}}\" '{}'\"$2\"\n", at("asked.txt"), at("server"));
        fs::write(dir.0.join("pretend-ssh.sh"), script).unwrap();
        git.env.retain(|e| e.0 != "GIT_ALLOW_PROTOCOL");
        git.env.extend([("GIT_ALLOW_PROTOCOL".into(), "file:ssh".into()), ("GIT_SSH_COMMAND".into(), format!("sh '{}'", at("pretend-ssh.sh"))), ("GIT_SSH_VARIANT".into(), "ssh".into())]);
        git.hubs = vec![Hub::read("git.example.org").unwrap()];
    }

    /// The same for a project on a server, where only this computer has the key.
    pub fn over_the_key_here(git: &mut Git, dir: &TempDir) {
        over_pretend_ssh(git, dir);
        git.env.retain(|e| !e.0.starts_with("GIT_SSH"));
        git.env.push(("PRETEND_SSH".into(), at(dir, "pretend-ssh.sh")));
        git.ssh = Some((if cfg!(windows) { r"C:\Program Files\Git\bin\sh.exe" } else { "/bin/sh" }.into(), None));
    }

    /// What the pretend `ssh` had to do.
    fn asked(dir: &TempDir) -> Vec<String> {
        fs::read_to_string(dir.0.join("asked.txt")).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    #[test]
    fn projects_go_over_ssh_whatever_their_address_says() {
        let dir = TempDir::new();
        let mut git = alone(&dir);
        let address = serve(&git, &dir, "flu");
        let mine = dir.0.join("mine").to_string_lossy().into_owned();
        write(&mine, "app.R", "one\n");
        git.begin(&mine).unwrap();
        all(&git, &mine, "First");
        // This project has a web address, as it was copied before.
        git.connect(&mine, &Repository::parse(&address, "").unwrap()).unwrap();
        over_pretend_ssh(&mut git, &dir);
        push(&git, &mine).unwrap();
        assert_eq!(asked(&dir), ["git@git.example.org git-receive-pack '/team/flu.git'"]);
        assert_eq!(git.text(&mine, &["config", "--get", "remote.origin.url"]).unwrap(), address, "its own settings stay as they are");
        assert_eq!(here(&git, &mine).ahead, 0);
        // A new copy has the way over SSH in its address, so that a terminal goes there too.
        let from = over_ssh(&git.hubs, &Repository::parse("git.example.org/team/flu", "").unwrap()).unwrap();
        let theirs = dir.0.join("theirs");
        git.clone(&from.address, &theirs, &Progress::default()).unwrap();
        let theirs = theirs.to_string_lossy().into_owned();
        assert_eq!(git.text(&theirs, &["config", "--get", "remote.origin.url"]).unwrap(), "ssh://git@git.example.org/team/flu.git");
        write(&theirs, "app.R", "two\n");
        all(&git, &theirs, "Second");
        push(&git, &theirs).unwrap();
        assert!(pull(&git, &mine).unwrap());
        assert_eq!(fs::read_to_string(Path::new(&mine).join("app.R")).unwrap().trim(), "two");
        assert_eq!(asked(&dir).len(), 4, "{:?}", asked(&dir));
        // Without the connection it is the web address again.
        git.hubs.clear();
        push(&git, &mine).unwrap();
        assert_eq!(asked(&dir).len(), 4);
    }

    #[test]
    fn the_ssh_of_this_computer_is_used_unless_somebody_chose_another() {
        let dir = TempDir::new();
        let mut git = alone(&dir);
        let mine = dir.0.join("mine").to_string_lossy().into_owned();
        fs::create_dir(&mine).unwrap();
        git.begin(&mine).unwrap();
        git.hubs = vec![Hub::read("code.example.org").unwrap()];
        git.text(&mine, &["remote", "add", "origin", "https://sam:secret@code.example.org/team/flu"]).unwrap();
        git.text(&mine, &["remote", "add", "other", "https://github.com/team/flu"]).unwrap();
        let ask = Askpass { port: 1, token: "t".into() };
        git.ssh = Some((r"C:\Some Folder\ssh.exe".into(), Some(ask)));
        let way = |git: &Git| git.way_out(&mine).into_iter().collect::<HashMap<String, String>>();
        let found = way(&git);
        assert_eq!(found["GIT_CONFIG_COUNT"], "1");
        assert_eq!((found["GIT_CONFIG_KEY_0"].as_str(), found["GIT_CONFIG_VALUE_0"].as_str()), ("url.ssh://git@code.example.org/team/flu.git.insteadOf", "https://sam:secret@code.example.org/team/flu"));
        assert!(found["GIT_SSH_COMMAND"].starts_with(if cfg!(windows) { "'C:/Some Folder/ssh.exe' -o " } else { r"'C:\Some Folder\ssh.exe' -o " }) && !found["GIT_SSH_COMMAND"].contains("BatchMode"));
        assert!(found[crate::server::ASKPASS].starts_with("1 t +"));
        git.ssh.as_mut().unwrap().1 = None;
        let found = way(&git);
        assert!(found["GIT_SSH_COMMAND"].ends_with("BatchMode=yes") && !found.contains_key("SSH_ASKPASS"), "without a window nobody can be asked");
        git.text(&mine, &["config", "core.sshCommand", "plink"]).unwrap();
        assert!(!way(&git).contains_key("GIT_SSH_COMMAND"));
    }

    #[test]
    fn addresses_are_read_the_way_people_paste_them() {
        for text in [
            "https://github.com/team/flu-watch", "https://github.com/team/flu-watch.git", " https://github.com/team/flu-watch/ ", "github.com/team/flu-watch",
            "team/flu-watch", "https://github.com/team/flu-watch/tree/main/R?x=1#readme", "https://sam@github.com/team/flu-watch.git", "git clone https://github.com/team/flu-watch.git",
        ] {
            let read = Repository::parse(text, "github.com").unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!((read.host.as_str(), read.path.as_str(), read.address.as_str()), ("github.com", "team/flu-watch", "https://github.com/team/flu-watch.git"), "{text}");
        }
        let read = Repository::parse("git@code.example.org:team/flu.git", "github.com").unwrap();
        assert_eq!((read.address.as_str(), read.page().as_str()), ("ssh://git@code.example.org/team/flu.git", "https://code.example.org/team/flu"));
        assert_eq!(Repository::parse("octocorp@octocorp.ghe.com:team/flu.git", "github.com").unwrap().address, "ssh://octocorp@octocorp.ghe.com/team/flu.git");
        assert_eq!(Repository::parse("ssh://git@code.example.org:2222/team/flu.git", "github.com").unwrap().address, "ssh://git@code.example.org:2222/team/flu.git");
        assert_eq!(Repository::parse("team/flu", "code.example.org").unwrap().place(), "code.example.org/team/flu");
        assert_eq!(Repository::parse("https://git.example.org:8443/a/b/c.git", "github.com").unwrap().path, "a/b/c");
        for wrong in ["", "flu", "https://github.com", "https://github.com/team", "http://github.com/a/b", "https://sam:secret@github.com/a/b", "https://ghp_0123456789012345678901234567890123456789@github.com/a/b", "--upload-pack=x/y",
            "-x/y", "a/../b", "a/..", "ext::sh -c x/y", "file:///c/x/y", "C:\\a\\b", "a/b c", "https://-x.org/a/b", "a/nul", "git@github.com:-a/b", "-oProxyCommand=x@github.com:a/b", "ssh://-x@github.com/a/b", "a b@github.com:a/b"] {
            assert!(Repository::parse(wrong, "github.com").is_err(), "{wrong}");
        }
        assert_eq!(page_for_new("github.com", "Flu Watch", "a & b"), "https://github.com/new?name=Flu-Watch&description=a%20%26%20b&visibility=private");
    }

    #[test]
    fn what_git_says_is_understood() {
        assert_eq!(friendly("Receiving objects:  45% (123/273), 1.20 MiB | 2.00 MiB/s").as_deref(), Some("Receiving: 45%"));
        assert_eq!(friendly("remote: Enumerating objects: 12, done.").as_deref(), Some("Getting ready…"));
        assert_eq!(friendly("fatal: no"), None);
        for (says, part) in [
            ("remote: Repository not found.\nfatal: repository 'https://x/' not found", "no repository with this address"),
            ("fatal: Authentication failed for 'https://x/'", "could not sign in"),
            (" ! [rejected]  main -> main (fetch first)\nerror: failed to push some refs", "Pull first"),
            ("remote: error: GH006: Protected branch update failed\n ! [remote rejected] main", "protected"),
            ("git@code.example.org: Permission denied (publickey).\nfatal: Could not read from remote repository.", "Connect GitHub…"),
            ("@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed.\nfatal: Could not read from remote repository.", "whether they changed it"),
            ("Host key verification failed.\nfatal: Could not read from remote repository.", "compare its fingerprint"),
            ("ERROR: The 'team' organization has enabled or enforced SAML SSO.\nfatal: Could not read from remote repository.", "Configure SSO"),
            ("ssh: connect to host code.example.org port 22: Connection timed out", "cannot be reached"),
            ("kex_exchange_identification: Connection closed by remote host", "may not let SSH through"),
            ("hint: a\nfatal: something odd\nhint: b", "something odd"),
            ("", "did not say why"),
        ] {
            assert!(explain(says).contains(part), "{says}: {}", explain(says));
        }
        let mut status = Status::default();
        read_status("# branch.oid abc\0# branch.head a-b\0# branch.upstream origin/a-b\0# branch.ab +2 -3\x001 .M N... 100644 100644 100644 a b my file.R\x001 D. N... 100644 000000 000000 a b old.R\x002 R. N... 100644 100644 100644 a b R100 new name.R\0was here.R\0u UU N... 1 2 3 4 a b c both.R\0? data/a b.csv\0", &mut status);
        assert_eq!((status.branch.as_deref(), status.ahead, status.behind, status.born), (Some("a-b"), 2, 3, true));
        let files: Vec<(&str, State)> = status.files.iter().map(|f| (f.name.as_str(), f.state)).collect();
        assert_eq!(files, [("both.R", State::Conflict), ("data/a b.csv", State::New), ("my file.R", State::Changed), ("new name.R", State::Renamed), ("old.R", State::Deleted)]);
        assert_eq!(status.files[3].from.as_deref(), Some("was here.R"));
    }

    #[test]
    fn a_project_on_a_server_uses_the_key_of_this_computer() {
        let Some((dir, mut git)) = everywhere().into_iter().nth(1) else { return };
        let near = alone(&dir);
        let address = serve(&near, &dir, "flu");
        let mine = at(&dir, "mine");
        write(&mine, "app.R", "one\n");
        git.begin(&mine).unwrap();
        // The message has everything that a shell could get wrong.
        let message = "First\n\nWith \"quotes\", 'more', $HOME, `echo`, 100 % and C:\\new";
        all(&git, &mine, message);
        assert_eq!(git.text(&mine, &["log", "-1", "--format=%B"]).unwrap(), message);
        git.connect(&mine, &Repository::parse(&address, "").unwrap()).unwrap();
        over_the_key_here(&mut git, &dir);
        let pipes = || fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|e| e.path().join("taken").exists()).count();
        let before = pipes();
        push(&git, &mine).unwrap();
        assert_eq!(asked(&dir), ["git@git.example.org git-receive-pack '/team/flu.git'"]);
        assert_eq!(git.text(&mine, &["config", "--get", "remote.origin.url"]).unwrap(), address, "its own settings stay as they are");
        // Somebody else goes on with it.
        let theirs = at(&dir, "theirs");
        near.clone(&address, Path::new(&theirs), &Progress::default()).unwrap();
        write(&theirs, "app.R", &"a longer text\n".repeat(20_000));
        all(&near, &theirs, "Second");
        push(&near, &theirs).unwrap();
        assert!(pull(&git, &mine).unwrap());
        assert_eq!(fs::read_to_string(Path::new(&mine).join("app.R")).unwrap().lines().count(), 20_000);
        assert_eq!(asked(&dir)[1..], ["git@git.example.org git-upload-pack '/team/flu.git'"]);
        let status = here(&git, &mine);
        assert_eq!((status.ahead, status.behind, status.files.len(), status.upstream.as_deref()), (0, 0, 0, Some("origin/main")));
        // Nothing of that stays on the server, and it can be stopped.
        assert_eq!(pipes(), before);
        let progress = Progress::default();
        progress.stop.store(true, Ordering::Relaxed);
        assert_eq!(git.pull(&status, &progress), Err(STOPPED.into()));
        // If the account there has a way of its own, that one counts.
        let settled = asked(&dir).len();
        git.text(&mine, &["config", "core.sshCommand", "false"]).unwrap();
        assert!(git.pull(&status, &Progress::default()).is_ok(), "so it goes to the address as it is written");
        assert_eq!(asked(&dir).len(), settled);
    }

    #[test]
    fn a_folder_on_a_server_starts_nothing_before_a_yes() {
        let Some((dir, git)) = everywhere().into_iter().nth(1) else { return };
        let mine = at(&dir, "mine");
        write(&mine, "a.R", "1\n");
        assert_eq!(git.look(&mine, &Flow::default(), &[]).unwrap(), Look::Nothing);
        git.begin(&mine).unwrap();
        write(&mine, ".git/hooks/pre-commit", "#!/bin/sh\nexit 0\n");
        let Look::Unsure { programs, mark } = git.look(&mine, &Flow::default(), &[]).unwrap() else { panic!() };
        assert_eq!(programs, ["Hook: pre-commit"]);
        assert!(matches!(git.look(&mine, &Flow::default(), &[mark.clone()]).unwrap(), Look::Here(_)));
        // A yes for a folder on a server does not count for one here.
        assert!(matches!(alone(&dir).look(&mine, &Flow::default(), &[mark.clone()]).unwrap(), Look::Unsure { .. }));
        write(&mine, ".git/hooks/pre-commit", "#!/bin/sh\nexit 1\n");
        assert!(matches!(git.look(&mine, &Flow::default(), &[mark]).unwrap(), Look::Unsure { .. }));
    }

    #[test]
    fn a_server_without_a_connection_is_left_alone() {
        let Some((dir, git)) = everywhere().into_iter().nth(1) else { return };
        assert_eq!(git.quietly().look(&at(&dir, ""), &Flow::default(), &[]).unwrap_err(), crate::ssh::NOT_NOW);
    }

    #[test]
    fn a_project_goes_to_the_server_and_comes_back() {
        let dir = TempDir::new();
        let git = alone(&dir);
        the_whole_way(&dir, &git);
    }

    #[test]
    #[cfg_attr(windows, ignore = "takes minutes, because each step on the pretend server starts several programs")]
    fn a_project_on_a_server_goes_the_whole_way() {
        everywhere().iter().skip(1).for_each(|(dir, git)| the_whole_way(dir, git));
    }

    fn the_whole_way(dir: &TempDir, git: &Git) {
        let mine = at(dir, "mine");
        // The colleague works on this computer.
        let near = alone(dir);
        write(&mine, "app.R", "one\r\ntwo\r\nthree\r\n");
        write(&mine, "old name.R", "a longer text that is still the same\nafter it was renamed\n");
        write(&mine, "gone.R", "x\n");
        write(&mine, ".env", "KEY=1\n");
        write(&mine, "visits.csv", "id\n1\n");
        assert_eq!(git.look(&mine, &Flow::default(), &[]).unwrap(), Look::Nothing);
        git.begin(&mine).unwrap();
        let status = here(git, &mine);
        let answers: Vec<(&str, Answer)> = status.files.iter().map(|f| (f.name.as_str(), f.answer)).collect();
        assert_eq!(answers, [(".env", Answer::Never), ("app.R", Answer::Yes), ("gone.R", Answer::Yes), ("old name.R", Answer::Yes), ("visits.csv", Answer::Ask)]);
        assert!(!status.born && status.files[1].added == 3);
        assert!(git.commit(&status, &[".env".into()], "x").is_err(), "passwords stay here");
        git.commit(&status, &["app.R".into(), "gone.R".into(), "old name.R".into()], "First version\n\nWith \"quotes\" & more").unwrap();
        let status = here(git, &mine);
        assert_eq!((status.files.len(), status.commits.len(), status.commits[0].title.as_str(), status.commits[0].who.as_str()), (2, 1, "First version", "Sam"));

        // Changes, one of them already staged by someone in a terminal.
        write(&mine, "app.R", "one\r\n2\r\nthree\r\nfour\r\n");
        git.text(&mine, &["mv", "old name.R", "new name.R"]).unwrap();
        git.text(&mine, &["rm", "gone.R"]).unwrap();
        write(&mine, "a[1].R", "y\n");
        git.text(&mine, &["add", "a[1].R"]).unwrap();
        let status = here(git, &mine);
        let states: Vec<(&str, State, usize, usize)> = status.files.iter().filter(|f| f.name.ends_with(".R")).map(|f| (f.name.as_str(), f.state, f.added, f.removed)).collect();
        assert_eq!(states, [("a[1].R", State::New, 1, 0), ("app.R", State::Changed, 2, 1), ("gone.R", State::Deleted, 0, 1), ("new name.R", State::Renamed, 2, 0)]);
        let lines = git.compare(&mine, status.files.iter().find(|f| f.name == "app.R").unwrap()).unwrap();
        assert_eq!(lines.iter().filter(|l| l.kind == crate::agent::Kind::Added).map(|l| l.text.as_str()).collect::<Vec<_>>(), ["2", "four"]);
        git.commit(&status, &["app.R".into(), "gone.R".into(), "new name.R".into()], "Second").unwrap();
        let status = here(git, &mine);
        assert_eq!(status.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), [".env", "a[1].R", "visits.csv"], "what was not chosen is still waiting");
        assert!(git.describe(&mine, &status.commits[0].id).unwrap().contains("D  gone.R"));
        assert!(pull(git, &mine).unwrap_err().contains("Push it first"));

        // A file that was only staged would be in the way of a pull later on.
        git.commit(&status, &["a[1].R".into()], "Third").unwrap();

        // To the server, and from there to someone else.
        let address = serve(&near, dir, "flu");
        git.connect(&mine, &Repository::parse(&address, "").unwrap()).unwrap();
        let status = here(git, &mine);
        assert_eq!((status.ahead, status.to().name.as_str(), status.upstream.is_none()), (3, "git.example.org/team/flu", true));
        push(git, &mine).unwrap();
        let status = here(git, &mine);
        assert_eq!((status.ahead, status.upstream.as_deref()), (0, Some("origin/main")));
        let theirs = dir.0.join("theirs/flu");
        let progress = Progress::default();
        near.clone(&address, &theirs, &progress).unwrap();
        assert!(near.clone(&address, &theirs, &progress).unwrap_err().contains("already"), "nothing is replaced");
        let theirs = at(dir, "theirs/flu");
        assert_eq!(fs::read_to_string(Path::new(&theirs).join("app.R")).unwrap(), "one\r\n2\r\nthree\r\nfour\r\n");
        assert!(!Path::new(&theirs).join("visits.csv").exists());

        // Both go on. Whoever comes second has to pull first.
        write(&theirs, "app.R", "one\r\ntheirs\r\nthree\r\nfour\r\n");
        write(&theirs, "theirs.R", "1\n");
        all(&near, &theirs, "Theirs");
        push(&near, &theirs).unwrap();
        write(&mine, "mine.R", "1\n");
        git.commit(&here(git, &mine), &["mine.R".into()], "Mine").unwrap();
        assert!(push(git, &mine).unwrap_err().contains("Pull first"));
        assert!(pull(git, &mine).unwrap(), "different files fit together");
        assert!(Path::new(&mine).join("theirs.R").exists());
        push(git, &mine).unwrap();
        // The same line.
        pull(&near, &theirs).unwrap();
        write(&theirs, "app.R", "one\r\ntheirs again\r\nthree\r\nfour\r\n");
        all(&near, &theirs, "Theirs again");
        push(&near, &theirs).unwrap();
        write(&mine, "app.R", "one\r\nmine\r\nthree\r\nfour\r\n");
        assert!(pull(git, &mine).unwrap_err().contains("Commit them first"));
        git.commit(&here(git, &mine), &["app.R".into()], "Mine again").unwrap();
        assert!(!pull(git, &mine).unwrap(), "that needs a person");
        let status = here(git, &mine);
        assert!(status.merging && status.files[0].state == State::Conflict);
        assert!(git.commit(&status, &[], "Both").unwrap_err().contains("<<<<<<<"));
        git.leave_merge(&mine).unwrap();
        assert_eq!(fs::read_to_string(Path::new(&mine).join("app.R")).unwrap(), "one\r\nmine\r\nthree\r\nfour\r\n");
        assert!(!pull(git, &mine).unwrap());
        write(&mine, "app.R", "one\r\nboth\r\nthree\r\nfour\r\n");
        fs::remove_file(Path::new(&mine).join(".env")).unwrap();
        fs::remove_file(Path::new(&mine).join("visits.csv")).unwrap();
        git.commit(&here(git, &mine), &[], "Both").unwrap();
        let status = here(git, &mine);
        assert!(!status.merging && status.files.is_empty() && status.commits[0].title == "Both");
        push(git, &mine).unwrap();
        // A branch of its own.
        git.switch(&mine, "weekly-plot", true).unwrap();
        assert!(git.switch(&mine, "a..b", true).is_err() && git.switch(&mine, "--force", false).is_err());
        assert_eq!(here(git, &mine).page_for_request(), None);
        push(git, &mine).unwrap();
        let status = here(git, &mine);
        assert_eq!(status.page_for_request().as_deref(), Some("https://git.example.org/team/flu/compare/weekly-plot?expand=1"));
        git.switch(&mine, "main", false).unwrap();
        assert_eq!(here(git, &mine).branches, ["main", "weekly-plot"]);
    }

    #[test]
    fn a_kept_key_stays_here_even_with_a_yes() {
        let dir = TempDir::new();
        let git = alone(&dir);
        let address = serve(&git, &dir, "flu");
        let top = dir.0.join("flu").to_string_lossy().into_owned();
        write(&top, "load.R", "key <- 'quiet-river-under-the-bridge'\n");
        write(&top, "plot.R", "plot(1)\n");
        git.begin(&top).unwrap();
        git.connect(&top, &Repository::parse(&address, "").unwrap()).unwrap();
        let flow = Flow::default().with(std::sync::Arc::new(dataflow::Known::new(|| vec!["quiet-river-under-the-bridge".into()])));
        let look = |flow: &Flow| match git.look(&top, flow, &[]).unwrap() {
            Look::Here(status) => *status,
            other => panic!("{other:?}"),
        };
        let status = look(&flow);
        let file = status.files.iter().find(|f| f.name == "load.R").unwrap();
        assert_eq!((file.answer, file.warning.as_deref()), (Answer::Never, Some("holds a key from Integrations")));
        assert_eq!(git.commit(&status, &["load.R".into()], "All"), Err("load.R stays here.".into()));
        // Another program may have made the commit.
        all(&git, &top, "All");
        let (status, sent) = (look(&flow), Flow::default());
        let outgoing = git.outgoing(&status, &flow).unwrap();
        assert_eq!(outgoing.keys, ["load.R"]);
        let why = outgoing.clear(&flow, &status.to(), "Flu", true).err().unwrap();
        assert!(why.starts_with("load.R holds a key that you keep under Integrations."), "{why}");
        assert!(git.outgoing(&status, &sent).unwrap().keys.is_empty());
    }

    #[test]
    fn nothing_private_is_pushed_without_a_yes() {
        let dir = TempDir::new();
        let git = alone(&dir);
        let top = dir.0.join("p").to_string_lossy().into_owned();
        let notebook = |out: &str| format!(r#"{{"cells":[{{"cell_type":"code","source":["1"],"outputs":[{out}]}}]}}"#);
        for (name, text) in [("a.R", "x <- 1\n".to_owned()), ("key.R", "password <- 'hunter2hunter2'\n".into()), ("clean.ipynb", notebook("")), ("results.ipynb", notebook(r#"{"text":["Jane"]}"#)), ("visits.csv", "id\n1\n".into())] {
            write(&top, name, &text);
        }
        git.begin(&top).unwrap();
        all(&git, &top, "All");
        git.text(&top, &["rm", "-q", "visits.csv"]).unwrap();
        all(&git, &top, "The data is gone, but not from the history");
        serve(&git, &dir, "p");
        git.connect(&top, &Repository::parse("git.example.org/team/p", "").unwrap()).unwrap();
        let (status, flow) = (here(&git, &top), Flow::default());
        let mut outgoing = git.outgoing(&status, &flow).unwrap();
        outgoing.data.sort();
        assert_eq!((outgoing.commits, outgoing.files.len(), &outgoing.data[..]), (2, 5, &["results.ipynb".to_owned(), "visits.csv".into()][..]));
        assert_eq!(outgoing.warnings, ["key.R: line 1 may hold a password or key"]);
        assert!(outgoing.clear(&flow, &status.to(), "p", false).is_err());
        assert!(outgoing.clear(&flow, &status.to(), "p", true).is_ok());
        // Someone committed a password in a terminal.
        write(&top, "conf/.env", "KEY=1\n");
        git.text(&top, &["add", "conf/.env"]).unwrap();
        git.text(&top, &["commit", "-qm", "Oops"]).unwrap();
        let why = git.outgoing(&status, &flow).unwrap().clear(&flow, &status.to(), "p", true).err().unwrap();
        assert!(why.contains("conf/.env holds passwords or keys"), "{why}");
        // The organisation's rules come first.
        let strict = Flow::new(dataflow::Rules::default().stricter(&serde_json::json!({ "github": "never" })), None);
        assert!(outgoing.clear(&strict, &status.to(), "p", true).is_err());
    }

    #[test]
    fn a_folder_from_someone_else_starts_nothing_before_a_yes() {
        let dir = TempDir::new();
        let git = alone(&dir);
        let top = dir.0.join("p").to_string_lossy().into_owned();
        write(&top, "a.R", "1\n");
        git.begin(&top).unwrap();
        assert!(matches!(git.look(&top, &Flow::default(), &[]).unwrap(), Look::Here(_)), "the samples that come with Git do not count");
        let ran = dir.0.join("ran").to_string_lossy().replace('\\', "/");
        git.text(&top, &["config", "filter.odd.clean", &format!("touch '{ran}'")]).unwrap();
        write(&top, ".gitattributes", "*.R filter=odd\n");
        write(&top, ".git/hooks/pre-commit", "#!/bin/sh\nexit 0\n");
        let Look::Unsure { programs, mark } = git.look(&top, &Flow::default(), &[]).unwrap() else { panic!() };
        assert_eq!(programs.len(), 2, "{programs:?}");
        assert!(programs[0].starts_with("filter.odd.clean: touch") && programs[1] == "Hook: pre-commit");
        assert!(!Path::new(&ran).exists());
        assert!(matches!(git.look(&top, &Flow::default(), &[mark.clone()]).unwrap(), Look::Here(_)));
        // A yes is only for what was shown.
        write(&top, ".git/hooks/pre-commit", "#!/bin/sh\nexit 1\n");
        assert!(matches!(git.look(&top, &Flow::default(), &[mark]).unwrap(), Look::Unsure { .. }));
    }

    #[test]
    fn a_copy_that_fails_or_is_stopped_leaves_nothing() {
        let dir = TempDir::new();
        let git = alone(&dir);
        fs::create_dir_all(dir.0.join("server")).unwrap();
        let target = dir.0.join("new/flu");
        let why = git.clone("https://git.example.org/team/nowhere.git", &target, &Progress::default()).unwrap_err();
        assert!(why.contains("no repository with this address"), "{why}");
        assert!(!target.exists());
        let progress = Progress::default();
        progress.stop.store(true, Ordering::Relaxed);
        let address = serve(&git, &dir, "flu");
        assert_eq!(git.clone(&address, &target, &progress).unwrap_err(), STOPPED);
        assert!(!target.exists());
        // Without a name there is no commit, and that is something the user can solve.
        let top = dir.0.join("p").to_string_lossy().into_owned();
        write(&top, "a.R", "1\n");
        git.begin(&top).unwrap();
        fs::write(dir.0.join("settings"), "[user]\n\tuseConfigOnly = true\n").unwrap();
        let status = here(&git, &top);
        assert_eq!(git.commit(&status, &["a.R".into()], "x").unwrap_err(), WHO);
        git.introduce(&top, "Ana", "ana@example.org").unwrap();
        git.commit(&status, &["a.R".into()], "x").unwrap();
        assert_eq!(here(&git, &top).commits[0].who, "Ana");
    }
}
