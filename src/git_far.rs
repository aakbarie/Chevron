//! Git for a project on a server. The Git that is installed there does the work.
//!
//! What only looks, or changes something there, goes through the connection that Chevron has anyway. Pulling and
//! pushing take longer and can be stopped, so they run in a connection of their own.
//!
//! If the place with the repositories is connected in Chevron (see `hub`), they use the key of this computer. Git
//! then talks into two pipes on the server, and Chevron carries that to an `ssh` here. The key and whatever unlocks it
//! never get there. The server can ask for one repository only: the one that the user sees on the page.

use std::io::{Read, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::{ENVIRONMENT, FOREIGN, Git, OPTIONS, Printed, Repository, STOPPED, Status, explain, friendly};
use crate::folder::{self, Folder};
use crate::hub::Hub;
use crate::machine::{Machine, hidden};
use crate::ssh::{FIRST, FOR_GIT, Remote, Script, quote, random_hex};

/// The first Git that understands everything that is asked here.
const OLDEST: (u32, u32) = (2, 31);
/// A large project on a slow drive takes its time.
const PATIENCE: Duration = Duration::from_secs(300);
/// More than this of changed files is not looked at before a commit. A push looks at all of it.
const MAX_FILES: usize = 400;
const MAX_READ: u64 = 16 * 1024 * 1024;

/// Git starts this in the place of `ssh`. It says what Git wants, and connects it with the pipes. There is only one
/// pair of them, so it works once. If the other side ends without a word, Git hears that only when nothing else holds
/// the output any more, so the shell lets go of it. Git's own words have to be read in the foreground: in Git Bash
/// they get lost otherwise. After a pull Git just stops talking, and the other side waits to hear that. An `ssh` does
/// not pass it on, so there is a line for it.
const STAND_IN: &str = concat!(
    r#"{ printf "\n%s" "$CHEVRON_MARK"; printf "\t%s" "$@"; echo; } >&2; mkdir "$CHEVRON_PIPES/taken" 2>/dev/null || exit 1; "#,
    r#"cat < "$CHEVRON_PIPES/down" & exec >&-; cat > "$CHEVRON_PIPES/up"; printf "\n%s\t%s\n" "$CHEVRON_MARK" over >&2; wait"#,
);

/// What the stand-in says when Git has nothing more to say.
const OVER: &str = "over";

/// Around Git: makes the pipes, and takes them away again. What this gets and prints is only what goes through them, so
/// everything that Git says goes to the errors.
const PIPES: &str = concat!(
    r#"CHEVRON_PIPES=$(mktemp -d) && mkfifo "$CHEVRON_PIPES/up" "$CHEVRON_PIPES/down" || exit 1; export CHEVRON_PIPES; "#,
    r#"printf "%s\n" "$STAND_IN" > "$CHEVRON_PIPES/ssh"; export GIT_SSH_COMMAND="sh \"$CHEVRON_PIPES/ssh\"" GIT_SSH_VARIANT=ssh; "#,
    r#"exec 3<&0 4>&1 < /dev/null 1>&2; cat "$CHEVRON_PIPES/up" >&4 & A=$!; exec 4>&-; cat <&3 > "$CHEVRON_PIPES/down" & B=$!; exec 3<&-; "#,
    r#"run "$@"; R=$?; kill $A $B 2>/dev/null; rm -rf "$CHEVRON_PIPES"; exit $R"#,
);

/// The other way: the server signs in by itself, and must not wait for an answer.
const ALONE: &str = concat!(
    r#"[ -n "$GIT_SSH$GIT_SSH_COMMAND$(git config --get core.sshcommand)" ] || export GIT_SSH_COMMAND="ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=3" GIT_SSH_VARIANT=ssh; "#,
    r#"run "$@" < /dev/null"#,
);

/// What pulling and pushing want from the other side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Service {
    Fetch,
    Send,
}

impl Service {
    fn command(self) -> &'static str {
        match self {
            Self::Fetch => "git-upload-pack",
            Self::Send => "git-receive-pack",
        }
    }
}

/// Whether what the server's Git asked for is this repository. `asked` is what it would have told `ssh`.
fn is_for(asked: &str, service: Service, repository: &Repository) -> bool {
    let words: Vec<&str> = asked.split('\t').collect();
    let [.., host, command] = words[..] else { return false };
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let Some((what, path)) = command.split_once(' ') else { return false };
    let path = path.trim_matches('\'').trim_start_matches('/').trim_end_matches('/').trim_end_matches(".git");
    host.eq_ignore_ascii_case(&repository.host) && what.replacen("git ", "git-", 1) == service.command() && path == repository.path
}

fn hold<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where something goes, as long as it is open, and when something last went there.
struct Way<T> {
    to: Mutex<Option<T>>,
    last: Mutex<Instant>,
}

impl<T: Write> Way<T> {
    fn new(to: Option<T>) -> Arc<Self> {
        Arc::new(Self { to: Mutex::new(to), last: Mutex::new(Instant::now()) })
    }

    /// Copy until there is nothing more, piece by piece as it comes.
    fn carry(&self, mut from: impl Read) {
        let mut part = [0; 32 * 1024];
        while let Ok(n @ 1..) = from.read(&mut part) {
            *hold(&self.last) = Instant::now();
            if !hold(&self.to).as_mut().is_some_and(|to| to.write_all(&part[..n]).and_then(|()| to.flush()).is_ok()) {
                break;
            }
        }
        *hold(&self.to) = None;
    }

    /// Nothing more is going to come. What is still on its way gets a moment.
    fn close(&self) -> bool {
        if hold(&self.last).elapsed() < Duration::from_millis(300) {
            return false;
        }
        self.to.try_lock().is_ok_and(|mut to| to.take().is_some())
    }
}

impl Git {
    /// The Git on a server. `env` is only for tests.
    pub fn on(remote: Arc<Remote>, env: Vec<(String, String)>) -> Self {
        Self { program: "git".into(), env, hubs: Vec::new(), ssh: None, far: Some(remote), quiet: false }
    }

    /// Only use a connection that is there already.
    pub fn quietly(self) -> Self {
        Self { quiet: true, ..self }
    }

    /// A folder beside or in the project, on the same machine.
    pub(super) fn place(&self, folder: &str) -> Folder {
        let machine = self.far.as_ref().map_or(Machine::Local, |r| Machine::Ssh(r.clone()));
        let place = Folder::new(machine, folder.to_owned());
        if self.quiet { place.quietly() } else { place }
    }

    /// Everything that comes before the words for Git.
    fn setting(&self) -> String {
        let all = ENVIRONMENT.iter().map(|(n, v)| (*n, *v)).chain(self.env.iter().map(|(n, v)| (n.as_str(), v.as_str())));
        let all: Vec<String> = all.map(|(name, value)| format!("{name}={}", quote(value))).collect();
        format!("unset {}; export {}; run() {{ git {} \"$@\"; }}", FOREIGN.join(" "), all.join(" "), OPTIONS.join(" "))
    }

    pub(super) fn bytes_there(&self, remote: &Remote, folder: &str, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
        let text = format!("{}; run \"$@\"", self.setting());
        remote.script(&Script { folder, text: &text, words: args, input, timeout: PATIENCE, slow: true, quiet: self.quiet })
    }

    /// Several questions in one go, because each one takes a moment to get there.
    pub(super) fn several_there<const N: usize>(&self, remote: &Remote, folder: &str, all: [&[&str]; N]) -> Result<[Result<String, String>; N], String> {
        let mark = random_hex();
        let each: Vec<String> = all.iter().map(|args| format!("run {} 2>/dev/null; printf \"\\n%s %s\\n\" {mark} \"$?\"", args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "))).collect();
        let text = format!("{}; {}", self.setting(), each.join("; "));
        let said = remote.script(&Script { folder, text: &text, timeout: PATIENCE, slow: true, quiet: self.quiet, ..Default::default() })?;
        let said = String::from_utf8_lossy(&said).into_owned();
        let mut rest = said.as_str();
        Ok(all.map(|_| {
            let (out, after) = rest.split_once(&format!("\n{mark} ")).ok_or("Git gave an answer that is too short.")?;
            let (code, after) = after.split_once('\n').unwrap_or((after, ""));
            rest = after;
            if code.trim() == "0" { Ok(out.to_owned()) } else { Err(String::new()) }
        }))
    }

    /// An older Git answers in a way that only confuses everybody.
    pub(super) fn too_old(&self, folder: &str) -> Option<String> {
        let host = &self.far.as_ref()?.target;
        let said = self.text(folder, &["--version"]).ok()?;
        let mut numbers = said.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<u32>().ok());
        let (major, minor) = (numbers.next()?, numbers.next()?);
        ((major, minor) < OLDEST).then(|| format!("The Git on {host} is version {major}.{minor}. Chevron needs {}.{} or newer there.", OLDEST.0, OLDEST.1))
    }

    /// What is in these files on the server, as far as it is not too much, and which ones were left out.
    pub(super) fn contents_there(&self, top: &str, names: Vec<String>) -> Result<(std::collections::HashMap<String, Vec<u8>>, Vec<String>), String> {
        let place = self.place(top);
        let versions = place.versions(&names)?;
        let (mut all, mut wanted, mut left) = (0, Vec::new(), Vec::new());
        for name in names {
            // What is not there, or too long for a text, is not read anyway.
            let Some(size) = versions.get(&name).map(|v| folder::size(v)).filter(|s| *s <= super::MAX_TEXT) else { continue };
            all += size;
            if all > MAX_READ || wanted.len() >= MAX_FILES { left.push(name) } else { wanted.push(name) }
        }
        Ok((place.read_all(&wanted)?.into_iter().map(|(name, (_, bytes))| (name, bytes)).collect(), left))
    }

    /// What went wrong, for somebody whose project is on a server.
    pub(super) fn why(&self, says: &str) -> String {
        let Some(remote) = &self.far else { return explain(says) };
        let missing = ["git: not found", "git: command not found", "git: No such file"].iter().any(|w| says.contains(w));
        if missing { format!("Git is not installed on {}.", remote.target) } else { explain(says) }
    }

    /// Why the server could not get to the repositories by itself, and what helps.
    fn why_alone(&self, says: &str, status: &Status) -> String {
        let has = |words: &[&str]| words.iter().any(|w| says.contains(w));
        let (host, place) = (self.far.as_ref().map_or("the server", |r| r.target.as_str()), status.repository.as_ref().map_or("there", |r| r.host.as_str()));
        if has(&["Permission denied", "could not read Username", "could not read Password", "Authentication failed", "returned error: 401", "returned error: 403", "Invalid username", "Host key verification failed", "Too many authentication failures"]) {
            return format!("{host} could not sign in to {place}. Choose Connect GitHub… so that Chevron uses the SSH key of this computer for it. Or sign in once in a terminal on {host}.");
        }
        if has(&["Could not resolve", "Failed to connect", "Connection timed out", "Connection refused", "Could not connect", "Network is unreachable"]) {
            return format!("{host} can't reach {place}. Choose Connect GitHub… so that Chevron goes there from this computer.");
        }
        self.why(says)
    }

    /// The key of this computer opens the server with this repository, and nothing on the project's server says that Git
    /// has a way of its own.
    fn hub_for(&self, remote: &Remote, status: &Status) -> Option<(&Hub, Repository)> {
        let repository = status.repository.as_ref()?;
        let hub = self.hubs.iter().find(|h| h.has(repository)).filter(|_| self.ssh.is_some())?;
        let text = format!("{}; printf \"%s\" \"$GIT_SSH$GIT_SSH_COMMAND\"; run config --get core.sshcommand; :", self.setting());
        let own = remote.script(&Script { folder: &status.top, text: &text, slow: true, ..Default::default() }).ok()?;
        String::from_utf8_lossy(&own).trim().is_empty().then(|| (hub, Repository { host: hub.host.clone(), ..repository.clone() }))
    }

    /// Pull or push on the server.
    pub(super) fn go_out_there(&self, remote: &Remote, status: &Status, args: &[&str], service: Service, progress: &super::Progress) -> Result<Printed, String> {
        let words = |args: &[&str]| args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
        let begin = format!("cd -- {} || exit 1; {}", quote(&status.top), self.setting());
        let Some((hub, repository)) = self.hub_for(remote, status) else {
            let line = format!("{begin}; set -- {}; {ALONE}\n", words(args));
            let result = Self::run(remote.start(FIRST), line.as_bytes(), progress);
            return result.map_err(|e| if e == STOPPED || e.contains("CONFLICT") { e } else { self.why_alone(&e, status) });
        };
        // The address of the project may be one for the web. It stays as it is, and only this time Git takes another way.
        let near = format!("ssh://{}@{}/{}.git", hub.user, hub.host, repository.path);
        let found = self.bytes(&status.top, &["config", "-z", "--get-regexp", r"^remote\..*url$"], b"").unwrap_or_default();
        let found = String::from_utf8_lossy(&found).into_owned();
        let addresses = found.split('\0').filter_map(|one| Some(one.split_once('\n')?.1)).filter(|a| Repository::of_project(a).is_some_and(|r| hub.has(&r) && r.path == repository.path));
        let mut given: Vec<(String, String)> = Vec::new();
        for (i, address) in addresses.enumerate() {
            given.push((format!("GIT_CONFIG_KEY_{i}"), format!("url.{near}.insteadOf")));
            given.push((format!("GIT_CONFIG_VALUE_{i}"), address.to_owned()));
        }
        given.push(("GIT_CONFIG_COUNT".into(), (given.len() / 2).to_string()));
        let mark = random_hex();
        given.push(("CHEVRON_MARK".into(), mark.clone()));
        let given: Vec<String> = given.iter().map(|(name, value)| format!("{name}={}", quote(value))).collect();
        let line = format!("{begin}; export {}; STAND_IN={}; set -- {}; {PIPES}\n", given.join(" "), quote(STAND_IN), words(args));
        self.exchange(remote.start(FIRST), &line, &mark, service, (hub, &repository), progress)
    }

    /// The `ssh` of this computer, on its way to the repository.
    fn knock(&self, service: Service, hub: &Hub, repository: &Repository, modern: bool) -> Option<Command> {
        let (program, ask) = self.ssh.as_ref()?;
        let mut command = Command::new(program);
        #[cfg(test)]
        command.args(self.env.iter().filter(|e| e.0 == "PRETEND_SSH").map(|e| &e.1));
        command.arg("-T");
        for option in ["ConnectTimeout=15", "ServerAliveInterval=15", "ServerAliveCountMax=3", "ClearAllForwardings=yes"] {
            command.args(["-o", option]);
        }
        match ask {
            Some(ask) => _ = command.envs(ask.lend(Some(FOR_GIT), "git")),
            None => _ = command.args(["-o", "BatchMode=yes"]),
        }
        if modern {
            command.args(["-o", "SendEnv=GIT_PROTOCOL"]).env("GIT_PROTOCOL", "version=2");
        }
        // Not what the server has asked for, but what it may ask for.
        command.args(["--", &format!("{}@{}", hub.user, hub.host), &format!("{} {}", service.command(), quote(&format!("/{}.git", repository.path)))]);
        hidden(&mut command);
        Some(command)
    }

    /// Run Git on the server, and carry what it has to say to the repository and back.
    fn exchange(&self, mut there: Command, line: &str, mark: &str, service: Service, (hub, repository): (&Hub, &Repository), progress: &super::Progress) -> Result<Printed, String> {
        let pipes = |c: &mut Command| c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        let mut git = pipes(&mut there).map_err(|e| format!("Could not start ssh: {e}"))?;
        let mut to_git: ChildStdin = git.stdin.take().expect("stdin is piped");
        let mut from_git = git.stdout.take();
        let says = Arc::new(Mutex::new(String::new()));
        let (tell, asked) = mpsc::channel::<String>();
        let (steps, latest) = mpsc::channel::<String>();
        let (errors, words, marked) = (git.stderr.take().expect("stderr is piped"), says.clone(), format!("{mark}\t"));
        let listener = std::thread::spawn(move || {
            let mut errors = std::io::BufReader::new(errors);
            let mut byte = [0];
            let mut line = Vec::new();
            loop {
                let more = matches!(errors.read(&mut byte), Ok(1));
                if more && !matches!(byte[0], b'\r' | b'\n') {
                    line.push(byte[0]);
                    continue;
                }
                let text = String::from_utf8_lossy(&std::mem::take(&mut line)).trim().to_owned();
                if let Some(wanted) = text.strip_prefix(&marked) {
                    _ = tell.send(wanted.to_owned());
                } else if let Some(step) = friendly(&text) {
                    _ = steps.send(step);
                } else if !text.is_empty() {
                    *hold(&words) += &format!("{text}\n");
                }
                if !more {
                    return;
                }
            }
        });
        // The first line is the command. After that come only the bytes for Git.
        let sent = to_git.write_all(line.as_bytes()).and_then(|()| to_git.flush());
        let (mut to_git, mut near) = (Some(to_git), None);
        let up = Way::new(None);
        let mut is_over = false;
        let end = |near: &mut Option<std::process::Child>, git: &mut std::process::Child| {
            for child in near.iter_mut().chain([git]) {
                _ = child.kill();
                _ = child.wait();
            }
        };
        let status = loop {
            if let Some(step) = latest.try_iter().last() {
                *hold(&progress.step) = step;
            }
            if progress.stop.load(Ordering::Relaxed) {
                end(&mut near, &mut git);
                return Err(STOPPED.into());
            }
            if is_over && up.close() {
                is_over = false;
            }
            if let Ok(wanted) = asked.try_recv() {
                if near.is_some() && wanted == OVER {
                    is_over = true;
                    *hold(&up.last) = Instant::now();
                    continue;
                }
                if near.is_some() || !is_for(&wanted, service, repository) {
                    end(&mut near, &mut git);
                    return Err(format!("The server asked for something other than {}, so Chevron did not pass it on.", repository.place()));
                }
                let mut command = self.knock(service, hub, repository, wanted.contains("SendEnv=GIT_PROTOCOL")).ok_or(crate::ssh::MISSING)?;
                let mut child = match pipes(&mut command) {
                    Ok(child) => child,
                    Err(e) => {
                        end(&mut near, &mut git);
                        return Err(format!("Could not start ssh: {e}"));
                    }
                };
                let (input, output, errors, words) = (child.stdin.take(), child.stdout.take(), child.stderr.take(), says.clone());
                *hold(&up.to) = input;
                if let Some(from) = from_git.take() {
                    let up = up.clone();
                    std::thread::spawn(move || up.carry(from));
                }
                if let Some(from) = output {
                    // When the other side has said everything, Git hears that as well.
                    let down = Way::new(to_git.take());
                    std::thread::spawn(move || down.carry(from));
                }
                std::thread::spawn(move || {
                    let mut text = Vec::new();
                    _ = errors.map(|e| e.take(64 * 1024).read_to_end(&mut text));
                    *hold(&words) += &String::from_utf8_lossy(&text);
                });
                near = Some(child);
            }
            match git.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => return Err(e.to_string()),
            }
        };
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(3) && !(listener.is_finished() && near.as_mut().is_none_or(|n| !matches!(n.try_wait(), Ok(None)))) {
            std::thread::sleep(Duration::from_millis(5));
        }
        end(&mut near, &mut git);
        let says = std::mem::take(&mut *hold(&says));
        if status.success() && sent.is_ok() {
            return Ok(Printed { out: Vec::new(), says });
        }
        Err(if says.contains("CONFLICT") { says } else { self.why(&says) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_gets_only_the_repository_of_the_project() {
        let repository = Repository::parse("https://github.example.org/team/flu.git", "").unwrap();
        let fits = |asked: &str, service| is_for(asked, service, &repository);
        assert!(fits("-o\tSendEnv=GIT_PROTOCOL\tgit@github.example.org\tgit-upload-pack '/team/flu.git'", Service::Fetch));
        assert!(fits("git@GitHub.example.org\tgit-receive-pack 'team/flu'", Service::Send));
        for (asked, service) in [
            ("git@github.example.org\tgit-upload-pack '/team/flu.git'", Service::Send),
            ("git@github.example.org\tgit-receive-pack '/team/flu.git'", Service::Fetch),
            ("git@github.example.org\tgit-upload-pack '/team/secret.git'", Service::Fetch),
            ("git@github.example.org\tgit-upload-pack '/team/flu.git' '/team/secret.git'", Service::Fetch),
            ("git@github.com\tgit-upload-pack '/team/flu.git'", Service::Fetch),
            ("git@github.example.org\tgit-lfs-authenticate '/team/flu.git' download", Service::Fetch),
            ("git@github.example.org", Service::Fetch),
            ("", Service::Fetch),
        ] {
            assert!(!fits(asked, service), "{asked}");
        }
    }

    #[test]
    fn what_runs_on_a_server_stays_on_one_line() {
        for text in [FIRST, STAND_IN, PIPES, ALONE] {
            assert!(!text.contains('\n'), "{text}");
        }
        assert!(!STAND_IN.contains('\''));
    }
}
