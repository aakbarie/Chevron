//! One long-lived SSH connection that performs file operations on a remote machine.
//!
//! Uses the system's own `ssh`, so ~/.ssh/config, keys, agents and known hosts all apply.
//! Nothing is installed on the server: a small shell loop reads requests and answers them.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use crate::machine::hidden;
use crate::terminal::Start;

/// Runs on the server. It must stay on one line and must not contain single quotes.
///
/// Each request is four lines (operation, path, two arguments), sometimes followed by raw bytes.
/// Each answer is the output, then a line with our marker and the exit status.
const SCRIPT: &str = concat!(
    r#"N=$1; LC_ALL=C; export LC_ALL; cd; "#,
    r#"st() { stat -c "%.Y.%s" -- "$1" 2>/dev/null || stat -c "%Y.%s" -- "$1" 2>/dev/null || stat -f "%Fm.%z" -- "$1"; }; "#,
    // Copy exactly $1 bytes of input to file $2.
    r#"take() { if [ "$1" -gt 0 ]; then head -c "$1" > "$2"; else : > "$2"; fi; }; "#,
    r#"printf "%s ready %s\n" "$N" "$HOME"; "#,
    r#"while IFS= read -r op && IFS= read -r p && IFS= read -r a && IFS= read -r b; do ( case $op in "#,
    r#"dir) cd -- "$p" && pwd;; "#,
    r#"list) cd -- "$p" || exit 1; for f in * .*; do case $f in .|..) continue;; esac; "#,
    r#"if [ -d "$f" ]; then printf "d%s\n" "$f"; elif [ -e "$f" ] || [ -L "$f" ]; then printf "f%s\n" "$f"; fi; done;; "#,
    r#"walk) cd -- "$p" && find . \( -name .git -o -name node_modules -o -name target -o -name .venv -o -name __pycache__ \) -prune -o -type f -print 2>/dev/null | head -n "$a";; "#,
    r#"read) [ -f "$p" ] || { echo "it is not a regular file"; exit 1; }; [ -r "$p" ] || { echo "permission denied"; exit 1; }; "#,
    r#"[ "$(wc -c < "$p")" -le "$a" ] || { echo "it is larger than 5 MB"; exit 1; }; st "$p" && base64 < "$p";; "#,
    r#"write) t=$(mktemp) || { take "$a" /dev/null; exit 1; }; take "$a" "$t"; r=0; "#,
    r#"if [ "$(wc -c < "$t")" -ne "$a" ]; then echo "the upload was cut short"; r=1; "#,
    // Of two people who make the same file at the same moment, only one may succeed.
    r#"elif [ "$b" = new ] && { [ -e "$p" ] || [ -L "$p" ]; }; then r=4; "#,
    r#"elif [ "$b" = new ] && ( set -C; cat "$t" > "$p" ) 2>/dev/null; then st "$p" || r=1; "#,
    r#"elif [ "$b" = new ] && [ -e "$p" ]; then r=4; "#,
    // The same goes for two who change it, as far as the server has locks. Chevron on that computer uses them, too.
    r#"elif [ -n "$b" ] && [ "$b" != new ] && [ -e "$p" ] && { [ ! -r "$p" ] || { exec 9< "$p"; flock -w 5 9 2>/dev/null; }; [ "$(st "$p")" != "$b" ]; }; then r=3; "#,
    r#"else cat "$t" > "$p" && st "$p" || r=1; fi; rm -f "$t"; exit $r;; "#,
    r#"stat) st "$p";; "#,
    r#"mkdir) mkdir -- "$p";; "#,
    r#"run) i=$(mktemp) && e=$(mktemp) || { take "$b" /dev/null; exit 1; }; take "$b" "$i"; "#,
    r#"cd -- "$p" && eval "$a" < "$i" 2> "$e"; r=$?; [ $r -eq 0 ] || cat "$e"; rm -f "$i" "$e"; exit $r;; "#,
    r#"*) echo "unknown request"; exit 1;; esac ) 2>&1; printf "\n%s %s\n" "$N" "$?"; done"#,
);

/// How `ssh` can ask the user for a password, or whether to trust a server. See `server`.
#[derive(Clone, Debug)]
pub struct Askpass {
    pub port: u16,
    pub token: String,
}

/// What the name of an `ssh` starts with if nobody expects a question from it, or if Git started it. After that come a
/// random number, an `@` and the server.
pub const QUIET: char = '~';
pub const FOR_GIT: char = '+';

impl Askpass {
    /// What `ssh` finds in its environment, so that it asks in Chevron's window.
    pub fn lend(&self, mark: Option<char>, target: &str) -> Vec<(&'static str, String)> {
        let Ok(exe) = std::env::current_exe() else { return Vec::new() };
        let name = format!("{}{}@{target}", mark.map(String::from).unwrap_or_default(), random_hex());
        vec![
            ("SSH_ASKPASS", exe.to_string_lossy().into_owned()),
            ("SSH_ASKPASS_REQUIRE", "force".into()),
            ("DISPLAY", "chevron".into()),
            (crate::server::ASKPASS, format!("{} {} {name}", self.port, self.token)),
        ]
    }
}

/// Builds the process that runs a command on the server, and says whether it may bother somebody with a question.
/// Replaced in tests.
type Launcher = Box<dyn Fn(&str, bool) -> Command + Send + Sync>;

/// What a process of its own on the server starts with. The rest comes as its first line of input, where nobody else on
/// the server can read it.
pub const FIRST: &str = r#"exec sh -c 'IFS= read -r a && eval "$a"'"#;

pub const MISSING: &str = "This computer has no ssh program. On Windows it is an optional feature called OpenSSH Client.";

/// How long somebody may look for a password.
const PATIENCE: Duration = Duration::from_secs(300);

pub struct Remote {
    pub target: String,
    home: OnceLock<String>,
    launch: Launcher,
    /// The second connection is for slow work, so it cannot hold up opening a file.
    connections: [Mutex<Option<Connection>>; 2],
}

pub struct Reply {
    pub status: i32,
    pub body: Vec<u8>,
}

pub struct Request<'a> {
    pub op: &'a str,
    pub path: &'a str,
    pub a: &'a str,
    pub b: &'a str,
    pub bytes: &'a [u8],
    pub timeout: Duration,
    pub slow: bool,
}

/// A line of shell to run in a folder on the server.
pub struct Script<'a> {
    pub folder: &'a str,
    /// It knows `st` from above, and must not contain line breaks.
    pub text: &'a str,
    /// `$1`, `$2` and so on.
    pub words: &'a [&'a str],
    pub input: &'a [u8],
    pub timeout: Duration,
    pub slow: bool,
    /// Only use a connection that is there already. Then nobody gets a question in the middle of something else.
    pub quiet: bool,
}

impl Default for Script<'_> {
    fn default() -> Self {
        Self { folder: "", text: "", words: &[], input: &[], timeout: Duration::from_secs(60), slow: false, quiet: false }
    }
}

/// What a script gets to hear if there is no connection, and it must not make one.
pub const NOT_NOW: &str = "There is no connection to the server at the moment.";

impl Default for Request<'_> {
    fn default() -> Self {
        Self { op: "", path: "", a: "", b: "", bytes: &[], timeout: Duration::from_secs(30), slow: false }
    }
}

impl Remote {
    pub fn new(target: &str, askpass: Option<Askpass>) -> Result<Self, String> {
        let target = target.trim().to_owned();
        // A leading dash would be read as an ssh option, which can run local commands.
        let bad = |c: char| c.is_whitespace() || c.is_control();
        if target.is_empty() || target.starts_with('-') || target.contains(bad) {
            return Err("Enter a host such as user@server or a name from your SSH config.".into());
        }
        let program = program().ok_or(MISSING)?;
        let destination = target.clone();
        Ok(Self::with_launcher(
            &target,
            Box::new(move |remote_command, asks| {
                let mut c = Command::new(&program);
                hidden(&mut c).arg("-T");
                for option in [
                    "ConnectTimeout=15",
                    "ServerAliveInterval=15",
                    "ServerAliveCountMax=3",
                    "ClearAllForwardings=yes",
                    "LogLevel=ERROR",
                ] {
                    c.args(["-o", option]);
                }
                let lent = askpass.as_ref().map(|a| a.lend((!asks).then_some(QUIET), &destination)).unwrap_or_default();
                if lent.is_empty() {
                    c.args(["-o", "BatchMode=yes"]);
                }
                c.envs(lent);
                c.args(["--", &destination, remote_command]);
                c
            }),
        ))
    }

    fn with_launcher(target: &str, launch: Launcher) -> Self {
        Self {
            target: target.to_owned(),
            home: OnceLock::new(),
            launch,
            connections: [Mutex::new(None), Mutex::new(None)],
        }
    }

    /// A process that runs a command on the server. What goes in and out here goes in and out there.
    pub fn start(&self, command: &str) -> Command {
        (self.launch)(command, true)
    }

    /// The shell of the account, in a terminal. It asks for a password there, if it needs one.
    pub fn terminal(&self, folder: &str) -> Result<Start, String> {
        let program = program().ok_or("This computer has no ssh program")?;
        let command = format!("cd {} && exec \"${{SHELL:-sh}}\" -l", quote(folder));
        let args = ["-tt", "-o", "ServerAliveInterval=15", "-o", "ClearAllForwardings=yes", "--", &self.target, &command];
        Ok(Start { name: self.target.clone(), program, args: args.into_iter().map(str::to_owned).collect(), folder: None, given: Vec::new() })
    }

    pub fn expand(&self, path: &str) -> String {
        match (path.trim(), self.home.get()) {
            ("" | "~", Some(home)) => home.clone(),
            (p, Some(home)) if p.starts_with("~/") => format!("{home}{}", &p[1..]),
            (p, _) => p.to_owned(),
        }
    }

    /// Give up as soon as `stop` is set, for as long as there is no connection yet.
    pub fn connect(&self, stop: &AtomicBool) -> Result<(), String> {
        let mut slot = self.connections[0].lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Some(self.open(true, stop)?);
        }
        Ok(())
    }

    /// See whether the connection is still there, and make a new one if it is not. Unless this `asks`, a server that
    /// wants to know something counts as one that cannot be reached.
    pub fn hold(&self, asks: bool, stop: &AtomicBool) -> Result<(), String> {
        let here = Request { op: "stat", path: ".", ..Default::default() };
        let is_dead = |slot: &mut Option<Connection>| slot.as_mut().is_some_and(|c| c.send(&here, ".").is_err());
        // Whoever works with a connection right now notices by themselves.
        if let Ok(mut slow) = self.connections[1].try_lock()
            && is_dead(&mut slow)
        {
            *slow = None;
        }
        let mut slot = match self.connections[0].try_lock() {
            Ok(slot) => slot,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(()),
        };
        if slot.is_none() || is_dead(&mut slot) {
            *slot = None;
            *slot = Some(self.open(asks, stop)?);
        }
        Ok(())
    }

    /// Cut the connection, as a network does.
    #[cfg(test)]
    pub fn end(&self) {
        for slot in &self.connections {
            if let Some(connection) = slot.lock().unwrap().as_mut() {
                connection.cut();
            }
        }
    }

    fn open(&self, asks: bool, stop: &AtomicBool) -> Result<Connection, String> {
        let (connection, home) = Connection::open(&self.launch, asks, stop)?;
        let _ = self.home.set(home);
        Ok(connection)
    }

    /// Whether it was possible to connect before.
    pub fn was_reached(&self) -> bool {
        self.home.get().is_some()
    }

    /// Whether there is a connection, as far as anybody knows. Whoever works with it right now has one.
    pub fn has_connection(&self, slow: bool) -> bool {
        match self.connections[usize::from(slow)].try_lock() {
            Ok(slot) => slot.is_some(),
            Err(_) => self.was_reached(),
        }
    }

    /// Run a line of shell, and return what it printed.
    pub fn script(&self, s: &Script<'_>) -> Result<Vec<u8>, String> {
        let reply = self.answer(s)?;
        if reply.status == 0 {
            return Ok(reply.body);
        }
        let said = String::from_utf8_lossy(&reply.body).trim().to_owned();
        Err(if said.is_empty() { format!("it failed with exit code {}", reply.status) } else { said })
    }

    /// The same for whoever knows what its exit status means. Without an answer it is about the connection.
    pub fn answer(&self, s: &Script<'_>) -> Result<Reply, String> {
        let words: Vec<String> = s.words.iter().map(|w| word(w)).collect();
        // In brackets, so that it can stop anywhere.
        let command = format!("set -- {}; ( {} )", words.join(" "), s.text);
        let size = s.input.len().to_string();
        let request = Request { op: "run", path: s.folder, a: &command, b: &size, bytes: s.input, timeout: s.timeout, slow: s.slow };
        if s.quiet { self.glance(&request) } else { self.request(request) }
    }

    /// Ask for something that can wait.
    fn glance(&self, r: &Request<'_>) -> Result<Reply, String> {
        if [r.path, r.a, r.b].iter().any(|s| s.contains(['\n', '\0'])) {
            return Err("names containing line breaks are not supported".into());
        }
        let since = Instant::now();
        let mut slot = loop {
            match self.connections[usize::from(r.slow)].try_lock() {
                Ok(slot) => break slot,
                Err(TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(TryLockError::WouldBlock) if since.elapsed() < r.timeout => thread::sleep(Duration::from_millis(20)),
                Err(TryLockError::WouldBlock) => return Err(NOT_NOW.into()),
            }
        };
        let path = self.expand(r.path);
        let result = slot.as_mut().ok_or(NOT_NOW)?.send(r, &path);
        if result.is_err() {
            *slot = None;
        }
        result
    }

    pub fn request(&self, r: Request<'_>) -> Result<Reply, String> {
        if [r.path, r.a, r.b].iter().any(|s| s.contains(['\n', '\0'])) {
            return Err("names containing line breaks are not supported".into());
        }
        let mut slot = self.connections[usize::from(r.slow)].lock().unwrap_or_else(|e| e.into_inner());
        let fresh = slot.is_none();
        let open = || self.open(true, &AtomicBool::new(false));
        if fresh {
            *slot = Some(open()?);
        }
        let path = self.expand(r.path);
        let mut result = slot.as_mut().expect("connected above").send(&r, &path);
        // An idle connection may have dropped. Repeat only what is safe to do twice.
        if result.is_err() && !fresh && matches!(r.op, "dir" | "list" | "walk" | "read" | "stat") {
            *slot = None;
            *slot = Some(open()?);
            result = slot.as_mut().expect("connected above").send(&r, &path);
        }
        if result.is_err() {
            *slot = None;
        }
        result
    }
}

struct Connection {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Vec<u8>>,
    errors: Arc<Mutex<String>>,
    marker: String,
}

impl Connection {
    fn open(launch: &Launcher, asks: bool, stop: &AtomicBool) -> Result<(Self, String), String> {
        let marker = format!("chevron-{}", random_hex());
        let mut child = launch(&format!("exec sh -c '{SCRIPT}' chevron {marker}"), asks)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start ssh: {e}"))?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let mut stdout = BufReader::new(child.stdout.take().expect("stdout is piped"));
        let mut stderr = child.stderr.take().expect("stderr is piped");

        let (tx, lines) = channel();
        thread::spawn(move || {
            let mut line = Vec::new();
            while matches!(stdout.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                if tx.send(std::mem::take(&mut line)).is_err() {
                    break;
                }
            }
        });
        let errors = Arc::new(Mutex::new(String::new()));
        let sink = errors.clone();
        let watcher = thread::spawn(move || {
            let mut chunk = [0; 1024];
            while let Ok(n @ 1..) = stderr.read(&mut chunk) {
                let mut text = sink.lock().unwrap_or_else(|e| e.into_inner());
                if text.len() < 4096 {
                    text.push_str(&String::from_utf8_lossy(&chunk[..n]));
                }
            }
        });

        let connection = Self { child, stdin, lines, errors, marker };
        let ready = format!("{} ready ", connection.marker);
        // Skips any login banner.
        let since = Instant::now();
        loop {
            match connection.lines.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => {
                    let line = String::from_utf8_lossy(&line);
                    if let Some(home) = line.trim_end().strip_prefix(&ready) {
                        let home = home.to_owned();
                        return Ok((connection, home));
                    }
                }
                Err(RecvTimeoutError::Timeout) if stop.load(Ordering::Relaxed) => return Err("Stopped".into()),
                Err(RecvTimeoutError::Timeout) if since.elapsed() < PATIENCE => {}
                Err(RecvTimeoutError::Timeout) => return Err("The server did not respond.".into()),
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = watcher.join();
                    return Err(connection.failure());
                }
            }
        }
    }

    /// From now on nothing arrives. Ending the program is not enough, because on Windows it may have started another.
    #[cfg(test)]
    fn cut(&mut self) {
        self.lines = channel().1;
    }

    fn failure(&self) -> String {
        let text = self.errors.lock().unwrap_or_else(|e| e.into_inner());
        match text.trim() {
            "" => "The connection was closed.".into(),
            t => t.to_owned(),
        }
    }

    fn send(&mut self, r: &Request<'_>, path: &str) -> Result<Reply, String> {
        let mut message = format!("{}\n{path}\n{}\n{}\n", r.op, r.a, r.b).into_bytes();
        message.extend_from_slice(r.bytes);
        if self.stdin.write_all(&message).and_then(|()| self.stdin.flush()).is_err() {
            return Err(self.failure());
        }
        let mut body = Vec::new();
        loop {
            match self.lines.recv_timeout(r.timeout) {
                Ok(line) => {
                    let end = std::str::from_utf8(&line)
                        .ok()
                        .and_then(|l| l.trim_end().strip_prefix(&self.marker))
                        .and_then(|s| s.trim().parse().ok());
                    if let Some(status) = end {
                        // The script always adds one line break before the marker.
                        body.pop();
                        return Ok(Reply { status, body });
                    }
                    body.extend(line);
                }
                Err(RecvTimeoutError::Timeout) => return Err("The server took too long to respond.".into()),
                Err(RecvTimeoutError::Disconnected) => return Err(self.failure()),
            }
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The `ssh` that comes with the system, or else the first one on the search path.
pub fn program() -> Option<String> {
    let usual = if cfg!(windows) {
        std::env::var("SystemRoot").map(|r| format!(r"{r}\System32\OpenSSH\ssh.exe")).unwrap_or_default()
    } else {
        "/usr/bin/ssh".into()
    };
    let name = if cfg!(windows) { "ssh.exe" } else { "ssh" };
    let others = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let all = std::iter::once(usual.into()).chain(others.into_iter().filter(|p| p.is_absolute()).map(|p| p.join(name)));
    all.into_iter().find(|p: &std::path::PathBuf| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}

pub fn random_hex() -> String {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).expect("the system can produce random numbers");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Quote one word for a POSIX shell.
pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// The same for one that may have several lines, although the command has only one. Line breaks at its end are lost.
fn word(word: &str) -> String {
    if word.contains('\n') { format!("\"$(printf %b {})\"", quote(&word.replace('\\', r"\\").replace('\n', r"\n"))) } else { quote(word) }
}

/// Host names the user has set up in their SSH config, without wildcard patterns.
pub fn configured_hosts(config: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for line in config.lines() {
        let mut words = line.split(|c: char| c.is_whitespace() || c == '=').filter(|w| !w.is_empty());
        if words.next().is_some_and(|w| w.eq_ignore_ascii_case("host")) {
            for name in words.take_while(|w| !w.starts_with('#')) {
                let name = name.trim_matches('"');
                if !name.contains(['*', '?', '!']) && !hosts.iter().any(|h| h == name) {
                    hosts.push(name.to_owned());
                }
            }
        }
    }
    hosts
}

/// What programs on that "server" keep for the account goes here, and not to the account on this computer.
#[cfg(any(test, feature = "shot"))]
pub const FAKE_HOME: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/target/pretend server");

/// A "server" that is really a local `sh`, started the way sshd starts a login shell.
#[cfg(any(test, feature = "shot"))]
pub fn fake(name: &str) -> Option<Remote> {
    let sh = if cfg!(windows) { r"C:\Program Files\Git\bin\sh.exe" } else { "/bin/sh" };
    std::path::Path::new(sh).exists().then(|| {
        Remote::with_launcher(
            name,
            Box::new(move |command, _| {
                let mut c = Command::new(sh);
                hidden(&mut c);
                // What runs there may end everything in its group, which must not be us.
                #[cfg(not(windows))]
                std::os::unix::process::CommandExt::process_group(&mut c, 0);
                c.args(["-c", command]).env("XDG_DATA_HOME", FAKE_HOME.replace('\\', "/"));
                c
            }),
        )
    })
}

/// A "server" that nobody can reach.
#[cfg(test)]
pub fn fake_away(name: &str) -> Option<Remote> {
    let sh = if cfg!(windows) { r"C:\Program Files\Git\bin\sh.exe" } else { "/bin/sh" };
    let said = format!("echo 'ssh: connect to host {name} port 22: Connection timed out' >&2; exit 255");
    std::path::Path::new(sh).exists().then(|| {
        Remote::with_launcher(
            name,
            Box::new(move |_, _| {
                let mut c = Command::new(sh);
                hidden(&mut c);
                c.args(["-c", &said]);
                c
            }),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_cannot_smuggle_options() {
        for bad in ["", "-oProxyCommand=calc", "a b", "a\nb"] {
            assert!(Remote::new(bad, None).is_err(), "{bad:?}");
        }
        for good in ["server", "me@server", "ssh://me@server:2222"] {
            assert!(Remote::new(good, None).is_ok(), "{good:?}");
        }
    }

    #[test]
    fn script_can_be_wrapped_in_single_quotes() {
        assert!(!SCRIPT.contains('\'') && !SCRIPT.contains('\n'));
    }

    #[test]
    fn reads_hosts_from_config() {
        let text = "Host web db # note\n  HostName x\nhost *\nHost=\"box\"\nMatch host y\nHost web !z\n";
        assert_eq!(configured_hosts(text), ["web", "db", "box"]);
    }

    #[test]
    fn a_failed_login_reports_what_ssh_said() {
        let sh = if cfg!(windows) { r"C:\Program Files\Git\bin\sh.exe" } else { "/bin/sh" };
        let r = Remote::with_launcher(
            "x",
            Box::new(move |_, _| {
                let mut c = Command::new(sh);
                c.args(["-c", "echo Welcome; echo 'Permission denied (publickey).' >&2; exit 255"]);
                c
            }),
        );
        assert_eq!(r.connect(&AtomicBool::new(false)).unwrap_err(), "Permission denied (publickey).");
    }

    #[test]
    fn a_connection_comes_back_after_a_break() {
        let Some(remote) = fake("lab") else { return };
        let go_on = AtomicBool::new(false);
        remote.hold(true, &go_on).unwrap();
        remote.request(Request { op: "stat", path: ".", slow: true, ..Default::default() }).unwrap();
        let end = |n: usize| remote.connections[n].lock().unwrap().as_mut().unwrap().cut();
        let ids = || [0, 1].map(|n| remote.connections[n].lock().unwrap().as_ref().map(|c| c.child.id()));
        let before = ids();
        remote.hold(false, &go_on).unwrap();
        assert_eq!(ids(), before, "nothing is wrong with them");
        (0..2).for_each(end);
        remote.hold(false, &go_on).unwrap();
        assert!(ids()[0].is_some_and(|new| Some(new) != before[0]) && ids()[1].is_none(), "the other one starts when somebody needs it");
        end(0);
        assert_eq!(remote.request(Request { op: "dir", path: "~", ..Default::default() }).unwrap().status, 0);
    }

    #[test]
    fn connecting_can_be_stopped() {
        let sh = if cfg!(windows) { r"C:\Program Files\Git\bin\sh.exe" } else { "/bin/sh" };
        let silent = Remote::with_launcher("x", Box::new(move |_, _| {
            let mut c = Command::new(sh);
            c.args(["-c", "read -r never"]);
            c
        }));
        assert_eq!(silent.connect(&AtomicBool::new(true)).unwrap_err(), "Stopped");
        assert_eq!(silent.hold(true, &AtomicBool::new(true)).unwrap_err(), "Stopped");
    }

    #[test]
    fn an_ssh_says_what_it_is_for() {
        let ask = Askpass { port: 7, token: "t".into() };
        let name = |mark| ask.lend(mark, "ana@lab").pop().unwrap().1;
        assert!(name(None).starts_with("7 t ") && name(None).ends_with("@ana@lab"));
        assert!(name(Some(QUIET)).starts_with("7 t ~") && name(Some(FOR_GIT)).starts_with("7 t +"));
        assert_eq!(name(Some(QUIET)).split(' ').count(), 3);
    }
}
