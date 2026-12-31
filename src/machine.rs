//! Where files live and commands run: this PC, or a server over SSH.
//!
//! Every call may be slow (a network, a sleeping disk), so call them from a background thread.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use std::{fs, io};

use base64::Engine as _;

use crate::ssh::{Remote, Reply, Request, quote};

/// egui lays out the whole document, so very large files would make typing slow.
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_FILES: usize = 20_000;
/// Folders that are never searched for files to open.
const SKIPPED: [&str; 6] = [".git", ".chevron", "node_modules", "target", ".venv", "__pycache__"];

/// Runs on a server. Prints the names of text files that contain `$1`, whatever the case of its letters is.
/// Some versions of `grep` crash with both `-F` and `-i`, so `$1` is a pattern.
const FIND_TEXT: &str = concat!(
    r#"find . \( -name .git -o -name .chevron -o -name node_modules -o -name target -o -name .venv -o -name __pycache__ \) -prune "#,
    r#"-o -type f -size -10240 -print0 2>/dev/null | xargs -0 grep -Iils -e "$1" -- /dev/null | head -n 20000"#,
);

/// Identifies a version of a file, to notice when another program changed it.
pub type Stamp = String;

#[derive(Clone, Default)]
pub enum Machine {
    #[default]
    Local,
    Ssh(Arc<Remote>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

/// What must be true of the file being replaced.
pub enum Expect {
    Anything,
    /// There must be no such file yet.
    New,
    /// It must still be the version we loaded.
    Version(Stamp),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Changed,
    Exists,
    Other(String),
}

impl From<String> for Fault {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl From<io::Error> for Fault {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::AlreadyExists => Self::Exists,
            _ => Self::Other(e.to_string()),
        }
    }
}

impl Machine {
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }

    /// `None` for this PC.
    pub fn host(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Ssh(r) => Some(&r.target),
        }
    }

    pub fn same(&self, other: &Self) -> bool {
        self.host() == other.host()
    }

    pub fn join(&self, dir: &str, name: &str) -> String {
        match self {
            Self::Local => {
                let name = if cfg!(windows) { name.replace('/', "\\") } else { name.to_owned() };
                Path::new(dir).join(name).to_string_lossy().into_owned()
            }
            Self::Ssh(_) if name.starts_with('/') => name.to_owned(),
            Self::Ssh(_) => format!("{}/{name}", dir.trim_end_matches('/')),
        }
    }

    /// The path below `root` with forward slashes, or `None` if it is somewhere else.
    pub fn relative(&self, root: &str, path: &str) -> Option<String> {
        match self {
            Self::Local => {
                let rest = Path::new(path).strip_prefix(root).ok()?;
                Some(rest.to_string_lossy().replace('\\', "/"))
            }
            Self::Ssh(_) => {
                let rest = path.strip_prefix(root.trim_end_matches('/'))?;
                if rest.is_empty() { Some(String::new()) } else { rest.strip_prefix('/').map(str::to_owned) }
            }
        }
    }

    /// Turn what someone typed into the full path of an existing folder.
    pub fn folder(&self, path: &str) -> Result<String, String> {
        match self {
            Self::Local => {
                let full = std::path::absolute(path).map_err(|e| e.to_string())?;
                if full.is_dir() { Ok(full.to_string_lossy().into_owned()) } else { Err(format!("There is no folder at {path}")) }
            }
            Self::Ssh(r) => text(ok(r.request(Request { op: "dir", path, ..Default::default() })?)?),
        }
    }

    /// Folders first, then files, each in alphabetical order.
    pub fn list(&self, dir: &str) -> Result<Vec<Entry>, String> {
        let mut entries: Vec<Entry> = match self {
            Self::Local => fs::read_dir(dir)
                .map_err(|e| e.to_string())?
                .flatten()
                .map(|e| Entry { name: e.file_name().to_string_lossy().into_owned(), dir: e.path().is_dir() })
                // Chevron's own notes about who is here.
                .filter(|e| e.name != ".chevron")
                .collect(),
            Self::Ssh(r) => {
                // One name in the letters of an old system is no reason to hide all others.
                let body = String::from_utf8_lossy(&ok(r.request(Request { op: "list", path: dir, ..Default::default() })?)?).into_owned();
                let entry = |l: &str| Some(Entry { dir: l.starts_with('d'), name: l.get(1..)?.to_owned() });
                body.lines().filter_map(entry).collect()
            }
        };
        entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
        Ok(entries)
    }

    /// Every file below a folder, as relative paths with forward slashes.
    pub fn walk(&self, root: &str) -> Result<Vec<String>, String> {
        match self {
            Self::Local => {
                let mut files = Vec::new();
                let mut folders = vec![(Path::new(root).to_owned(), String::new())];
                while let Some((dir, prefix)) = folders.pop() {
                    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        // Links are not followed, so a loop cannot trap the search.
                        let Ok(kind) = entry.file_type() else { continue };
                        if kind.is_dir() {
                            if !SKIPPED.contains(&name.as_str()) {
                                folders.push((entry.path(), format!("{prefix}{name}/")));
                            }
                        } else if files.len() < MAX_FILES {
                            files.push(format!("{prefix}{name}"));
                        }
                    }
                }
                Ok(files)
            }
            Self::Ssh(r) => {
                let limit = MAX_FILES.to_string();
                let request = Request { op: "walk", path: root, a: &limit, timeout: Duration::from_secs(60), slow: true, ..Default::default() };
                let body = text(ok(r.request(request)?)?)?;
                Ok(body.lines().map(|l| l.trim_start_matches("./").to_owned()).collect())
            }
        }
    }

    /// The files that a search has to open, as relative paths. Leaves out what `.gitignore` says, and what git
    /// itself keeps. A server looks for plain text by itself, so that not every file has to come here.
    pub fn searchable(&self, root: &str, text: &str, pattern: bool) -> Result<Vec<String>, String> {
        let Self::Local = self else {
            let wanted: String = if pattern { "" } else { plain_part(text) }.chars().flat_map(|c| r".[]*^$\".contains(c).then_some('\\').into_iter().chain([c])).collect();
            let found = self.run(root, &["sh", "-c", FIND_TEXT, "sh", &wanted], b"")?;
            return Ok(String::from_utf8_lossy(&found).lines().map(|l| l.trim_start_matches("./").to_owned()).collect());
        };
        Ok(listed(root).map(|(name, _)| name).collect())
    }

    pub fn read(&self, path: &str) -> Result<(Vec<u8>, Stamp), String> {
        match self {
            Self::Local => {
                let meta = fs::metadata(path).map_err(|e| e.to_string())?;
                if !meta.is_file() {
                    return Err("it is not a regular file".into());
                }
                if meta.len() > MAX_BYTES {
                    return Err("it is larger than 5 MB".into());
                }
                Ok((fs::read(path).map_err(|e| e.to_string())?, stamp(&meta)))
            }
            Self::Ssh(r) => {
                let limit = MAX_BYTES.to_string();
                let request = Request { op: "read", path, a: &limit, timeout: Duration::from_secs(60), ..Default::default() };
                let body = text(ok(r.request(request)?)?)?;
                let (stamp, data) = body.split_once('\n').unwrap_or((&body, ""));
                let data: String = data.split_whitespace().collect();
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|_| "the server sent a damaged copy")?;
                Ok((bytes, stamp.to_owned()))
            }
        }
    }

    /// Identifies the current version of a file.
    pub fn stamp(&self, path: &str) -> Option<Stamp> {
        match self {
            Self::Local => fs::metadata(path).ok().map(|m| stamp(&m)),
            Self::Ssh(r) => text(ok(r.request(Request { op: "stat", path, ..Default::default() }).ok()?).ok()?).ok(),
        }
    }

    pub fn write(&self, path: &str, bytes: &[u8], expect: &Expect) -> Result<Stamp, Fault> {
        match self {
            Self::Local => {
                match expect {
                    Expect::Anything => fs::write(path, bytes)?,
                    Expect::New => io::Write::write_all(&mut fs::File::create_new(path)?, bytes)?,
                    Expect::Version(v) => match open_alone(path) {
                        Ok(mut file) => {
                            if stamp(&file.metadata()?) != *v {
                                return Err(Fault::Changed);
                            }
                            file.set_len(0)?;
                            io::Write::write_all(&mut file, bytes)?;
                        }
                        // A file that has disappeared leaves nothing to lose.
                        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::write(path, bytes)?,
                        Err(e) => return Err(e.into()),
                    },
                }
                Ok(stamp(&fs::metadata(path)?))
            }
            Self::Ssh(r) => {
                let size = bytes.len().to_string();
                let expected = match expect {
                    Expect::Anything => "",
                    Expect::New => "new",
                    Expect::Version(v) => v,
                };
                let reply = r.request(Request { op: "write", path, a: &size, b: expected, bytes, timeout: Duration::from_secs(60), ..Default::default() })?;
                match reply.status {
                    3 => Err(Fault::Changed),
                    4 => Err(Fault::Exists),
                    _ => Ok(text(ok(reply)?)?),
                }
            }
        }
    }

    pub fn create_folder(&self, path: &str) -> Result<(), Fault> {
        match self {
            Self::Local => Ok(fs::create_dir(path)?),
            Self::Ssh(r) => Ok(ok(r.request(Request { op: "mkdir", path, ..Default::default() })?).map(drop)?),
        }
    }

    /// Run a program to completion and return what it printed.
    pub fn run(&self, cwd: &str, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
        match self {
            Self::Local => run_local(Command::new(args[0]).args(&args[1..]).current_dir(cwd).env("GIT_TERMINAL_PROMPT", "0"), input),
            Self::Ssh(r) => {
                let words: Vec<String> = args.iter().map(|a| quote(a)).collect();
                let command = format!("GIT_TERMINAL_PROMPT=0 {}", words.join(" "));
                let size = input.len().to_string();
                let request = Request { op: "run", path: cwd, a: &command, b: &size, bytes: input, timeout: Duration::from_secs(300), slow: true };
                ok(r.request(request)?)
            }
        }
    }
}

/// The longest part that means the same in every language setting of a server.
fn plain_part(text: &str) -> &str {
    text.split(|c: char| !c.is_ascii() || c.is_ascii_control()).max_by_key(|p| p.len()).unwrap_or_default()
}

pub fn run_local(command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = hidden(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start {name}: {e}"))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_owned();
    // On its own thread, so a program that prints a lot before reading cannot block us.
    let feeder = std::thread::spawn(move || drop(io::Write::write_all(&mut stdin, &input)));
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = feeder.join();
    if output.status.success() {
        return Ok(output.stdout);
    }
    let mut message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if message.is_empty() {
        message = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    }
    Err(if message.is_empty() { format!("{name} failed") } else { message })
}

/// Stop Windows from flashing up a console window for every program we start.
pub fn hidden(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// What a search on this computer has to look at, with what its folder says about each file.
pub fn listed(root: &str) -> impl Iterator<Item = (String, ignore::DirEntry)> {
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .parents(false)
        .git_global(false)
        .max_filesize(Some(MAX_BYTES))
        .filter_entry(|e| !(e.depth() > 0 && e.file_type().is_some_and(|t| t.is_dir()) && SKIPPED.contains(&&*e.file_name().to_string_lossy())))
        .build();
    let files = walk.flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file()));
    files.filter_map(move |e| Some((e.path().strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/"), e))).take(MAX_FILES)
}

/// Open a file for writing so that no one else can write between our look at it and our change.
fn open_alone(path: &str) -> io::Result<fs::File> {
    let mut options = fs::File::options();
    options.write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const OTHERS_MAY_READ: u32 = 1;
        const IN_USE: i32 = 32;
        options.share_mode(OTHERS_MAY_READ);
        // Someone may be saving right now. That takes a moment only.
        for _ in 0..20 {
            match options.open(path) {
                Err(e) if e.raw_os_error() == Some(IN_USE) => std::thread::sleep(Duration::from_millis(50)),
                result => return result,
            }
        }
    }
    let file = options.open(path)?;
    // Elsewhere files are open to everybody, so every Chevron asks for a lock first. Drives without locks do without.
    #[cfg(not(windows))]
    for _ in 0..200 {
        match file.try_lock() {
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
            _ => break,
        }
    }
    Ok(file)
}

pub fn stamp(meta: &fs::Metadata) -> Stamp {
    let time = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    format!("{}.{}", time.unwrap_or_default().as_nanos(), meta.len())
}

fn ok(reply: Reply) -> Result<Vec<u8>, String> {
    if reply.status == 0 {
        return Ok(reply.body);
    }
    let message = String::from_utf8_lossy(&reply.body).trim().to_owned();
    Err(if message.is_empty() { format!("it failed with exit code {}", reply.status) } else { message })
}

fn text(bytes: Vec<u8>) -> Result<String, String> {
    let mut s = String::from_utf8(bytes).map_err(|_| "a name is not valid UTF-8")?;
    s.truncate(s.trim_end_matches(['\r', '\n']).len());
    Ok(s)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct TempDir(pub std::path::PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            let p = std::env::temp_dir().join(format!("chevron test {}", crate::ssh::random_hex()));
            fs::create_dir(&p).unwrap();
            Self(p)
        }

        /// The folder as the given machine writes it.
        pub fn on(&self, m: &Machine) -> String {
            let p = self.0.to_string_lossy().into_owned();
            if m.is_local() || !cfg!(windows) { p } else { m.folder(&p.replace('\\', "/")).unwrap() }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub fn machines() -> Vec<Machine> {
        let mut all = vec![Machine::Local];
        match crate::ssh::fake("test") {
            Some(r) => all.push(Machine::Ssh(Arc::new(r))),
            None => eprintln!("no sh found, so the SSH side is not tested"),
        }
        all
    }

    #[test]
    fn files_round_trip_on_every_machine() {
        for m in machines() {
            let t = TempDir::new();
            let root = t.on(&m);
            let path = m.join(&root, "it's $HOME & (é).txt");
            let every_byte: Vec<u8> = (0..=255).cycle().take(200_000).collect();
            for content in [&b""[..], b"no newline", b"a\r\nb\n\n", &every_byte] {
                let written = m.write(&path, content, &Expect::Anything).unwrap();
                let (read, stamp) = m.read(&path).unwrap();
                assert!(read == content, "{} bytes on {:?}", content.len(), m.host());
                assert_eq!(written, stamp);
            }
        }
    }

    #[test]
    fn never_overwrites_a_newer_version() {
        for m in machines() {
            let t = TempDir::new();
            let path = m.join(&t.on(&m), "a.txt");
            let v1 = m.write(&path, b"one", &Expect::New).unwrap();
            assert_eq!(m.write(&path, b"x", &Expect::New), Err(Fault::Exists));
            fs::write(t.0.join("a.txt"), "someone else").unwrap();
            assert_eq!(m.write(&path, b"mine", &Expect::Version(v1)), Err(Fault::Changed));
            assert_eq!(fs::read(t.0.join("a.txt")).unwrap(), b"someone else");
            // The connection still works after a refused upload.
            assert_eq!(m.read(&path).unwrap().0, b"someone else");
        }
    }

    #[test]
    fn lists_and_walks_folders() {
        for m in machines() {
            let t = TempDir::new();
            let root = t.on(&m);
            for d in ["src", ".git", "empty"] {
                m.create_folder(&m.join(&root, d)).unwrap();
            }
            for f in ["b.txt", "A.txt", ".hidden", "src/main.rs", ".git/config"] {
                m.write(&m.join(&root, f), b"x", &Expect::New).unwrap();
            }
            let names: Vec<_> = m.list(&root).unwrap().into_iter().map(|e| (e.dir, e.name)).collect();
            let expect = [(true, ".git"), (true, "empty"), (true, "src"), (false, ".hidden"), (false, "A.txt"), (false, "b.txt")];
            assert_eq!(names, expect.map(|(d, n)| (d, n.to_owned())), "{:?}", m.host());
            assert!(m.list(&m.join(&root, "empty")).unwrap().is_empty());
            let mut files = m.walk(&root).unwrap();
            files.sort();
            assert_eq!(files, [".hidden", "A.txt", "b.txt", "src/main.rs"]);
            assert_eq!(m.relative(&root, &m.join(&root, "src/main.rs")).as_deref(), Some("src/main.rs"));
            assert!(m.relative(&root, &format!("{root}-other")).is_none());
        }
    }

    #[test]
    fn reports_failures_and_carries_on() {
        for m in machines() {
            let t = TempDir::new();
            let root = t.on(&m);
            assert!(m.read(&m.join(&root, "missing")).is_err());
            assert!(m.read(&root).is_err());
            assert!(m.list(&m.join(&root, "missing")).is_err());
            assert!(m.folder(&m.join(&root, "missing")).is_err());
            assert!(m.list(&root).unwrap().is_empty());
        }
    }

    #[test]
    fn runs_programs_with_input() {
        for m in machines() {
            let t = TempDir::new();
            let root = t.on(&m);
            let out = m.run(&root, &["git", "hash-object", "--stdin"], b"it's\nfine\n").unwrap();
            assert_eq!(out.len(), 41, "{:?}", m.host());
            assert!(m.run(&root, &["git", "rev-parse", "HEAD"], b"").unwrap_err().contains("not a git repository"));
        }
    }
}
