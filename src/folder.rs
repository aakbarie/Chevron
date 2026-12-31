//! Where a project is: a folder on this computer, or one on a server. Reads many of its files in one go, because
//! every question to a server takes a moment.
//!
//! Like everything in `machine`, this may be slow. Only a background thread may use it.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::app::Workspace;
use crate::explorer::name_of;
use crate::machine::{Machine, Stamp, stamp};
use crate::memory::same_path;
use crate::places::BIN;
#[cfg(test)]
use crate::places::bin_for_tests as to_bin;
#[cfg(not(test))]
use crate::places::to_bin;
use crate::ssh::{Remote, Script, random_hex};

const MAX_FILES: usize = 20_000;
/// More than this is no text that anybody wrote.
const MAX_TEXT: usize = 1024 * 1024;
/// So many files come from a server at once. Each answer has to be over before the next question.
const AT_ONCE: usize = 200;
/// What tools keep for themselves.
const SKIPPED: [&str; 12] = [".git", ".svn", ".chevron", "node_modules", "target", "__pycache__", "venv", ".venv", "renv", "packrat", ".Rproj.user", ".ipynb_checkpoints"];
/// Starts the name of every folder that is on a server.
const FAR: &str = "ssh://";

/// Says for each of the files that follow what `st` says, with only a few programs. Not every `stat` is the same.
macro_rules! how {
    () => {
        r#"if stat -c "%.Y.%s" . >/dev/null 2>&1; then F=-c; P="%.Y.%s %n"; elif stat -c "%Y.%s" . >/dev/null 2>&1; then F=-c; P="%Y.%s %n"; else F=-f; P="%Fm.%z %N"; fi; "#
    };
}

/// The files right in the folder `$1` whose names end with `$2`.
const MARKS: &str = concat!(how!(), r#"cd -- "$1" 2>/dev/null || exit 0; stat $F "$P" -- *"$2" 2>/dev/null; :"#);

/// The files that are named line by line, with the versions of all of them before the texts. `$1` marks where a text
/// begins, and `$2` is the most that comes of one.
const READ: &str = concat!(
    how!(),
    r#"n=$(cat); printf "%s\n" "$n" | tr "\n" "\0" | xargs -0 stat $F "$P" -- 2>/dev/null; "#,
    r#"printf "%s\n" "$n" | while IFS= read -r f; do [ -f "$f" ] && [ -r "$f" ] || continue; printf "\n%s %s\n" "$1" "$f"; head -c "$2" < "$f"; done; printf "\n%s\n" "$1""#,
);

/// Only the versions.
const VERSIONS: &str = concat!(how!(), r#"tr "\n" "\0" | xargs -0 stat $F "$P" -- 2>/dev/null; :"#);

/// Every file, without what tools keep for themselves.
const WALK: &str = concat!(
    r#"find . \( -name .git -o -name .svn -o -name .chevron -o -name node_modules -o -name target -o -name __pycache__ -o -name venv -o -name .venv "#,
    r#"-o -name renv -o -name packrat -o -name .Rproj.user -o -name .ipynb_checkpoints \) -prune -o -type f -print 2>/dev/null | head -n "$1""#,
);

/// Moves files to where desktops on Linux look for what was deleted. After each name comes what its note says about
/// where it was. Without such a folder the account gets one, just as a desktop would make it.
const TO_TRASH: &str = concat!(
    r#"T=${XDG_DATA_HOME:-$HOME/.local/share}/Trash; mkdir -p "$T/files" "$T/info" || exit 1; "#,
    r#"while [ $# -gt 1 ]; do f=$1; from=$2; shift 2; [ -e "$f" ] || continue; name=${f##*/}; n=$name; k=1; "#,
    r#"while [ -e "$T/files/$n" ] || [ -e "$T/info/$n.trashinfo" ]; do k=$((k+1)); n=$name.$k; done; "#,
    r#"printf "[Trash Info]\nPath=%s\nDeletionDate=%s\n" "$from" "$(date +%Y-%m-%dT%H:%M:%S)" > "$T/info/$n.trashinfo" && mv -- "$f" "$T/files/$n" || exit 1; done"#,
);

/// Where a file really is, or the nearest folder above one that does not exist yet. Links count for what they point at.
const REALLY: &str = concat!(
    r#"p=$1; while [ ! -e "$p" ] && [ ! -L "$p" ] && [ "$p" != . ]; do case $p in */*) p=${p%/*};; *) p=.;; esac; done; "#,
    // A Mac cannot say where a link leads if nothing is there. An empty line is nowhere in the project.
    r#"pwd -P; r=$(readlink -f -- "$p" 2>/dev/null) || r=$(realpath -- "$p" 2>/dev/null) || r=; printf "%s\n" "$r""#,
);

#[derive(Clone)]
pub struct Folder {
    pub machine: Machine,
    /// The way to it on that machine.
    pub root: String,
    /// Leave a server alone if there is no connection to it at the moment.
    quiet: bool,
}

impl Default for Folder {
    fn default() -> Self {
        Self::new(Machine::Local, String::new())
    }
}

impl From<&Self> for Folder {
    fn from(folder: &Self) -> Self {
        folder.clone()
    }
}

/// Without anything else it is on this computer.
impl From<&str> for Folder {
    fn from(root: &str) -> Self {
        Self::new(Machine::Local, root.to_owned())
    }
}

impl From<&String> for Folder {
    fn from(root: &String) -> Self {
        Self::from(root.as_str())
    }
}

impl From<String> for Folder {
    fn from(root: String) -> Self {
        Self::new(Machine::Local, root)
    }
}

impl From<&Workspace> for Folder {
    fn from(w: &Workspace) -> Self {
        Self::new(w.machine.clone(), w.root.clone())
    }
}

/// Whether this name of a project is for a folder on a server.
pub fn is_far(key: &str) -> bool {
    key.starts_with(FAR)
}

impl Folder {
    pub fn new(machine: Machine, root: String) -> Self {
        Self { machine, root, quiet: false }
    }

    /// The same folder for news that can wait.
    pub fn quietly(&self) -> Self {
        Self { quiet: true, ..self.clone() }
    }

    /// What the whole program calls this project. For a folder on this computer it is the way to it.
    pub fn key(&self) -> String {
        match &self.machine {
            Machine::Local => self.root.clone(),
            Machine::Ssh(remote) => format!("{FAR}{}{}", remote.target.trim_start_matches(FAR), self.root),
        }
    }

    pub fn is(&self, key: &str) -> bool {
        same_path(&self.key(), key)
    }

    pub fn name(&self) -> &str {
        name_of(&self.root)
    }

    pub fn is_local(&self) -> bool {
        self.machine.is_local()
    }

    pub fn path(&self, name: &str) -> String {
        self.machine.join(&self.root, name)
    }

    fn ask(&self, remote: &Remote, text: &str, words: &[&str], input: &[u8], slow: bool) -> Result<Vec<u8>, String> {
        remote.script(&Script { folder: &self.root, text, words, input, slow, quiet: self.quiet, ..Default::default() })
    }

    // ---- Versions

    /// The files right in one of its folders whose names end like this, each with its version. Without the folder
    /// there are none, but without the project this fails.
    pub fn marks(&self, folder: &str, ending: &str) -> Result<Vec<(String, Stamp)>, String> {
        match &self.machine {
            Machine::Local => {
                let files = fs::read_dir(Path::new(&self.root).join(folder)).into_iter().flatten().flatten();
                Ok(files.filter_map(|e| Some((e.file_name().to_str().filter(|n| n.ends_with(ending))?.to_owned(), stamp(&e.metadata().ok()?)))).collect())
            }
            Machine::Ssh(remote) => Ok(versions(&self.ask(remote, MARKS, &[folder, ending], b"", false)?)),
        }
    }

    /// The versions of these files. Those that are not there are missing.
    pub fn versions(&self, names: &[String]) -> Result<HashMap<String, Stamp>, String> {
        match &self.machine {
            Machine::Local => Ok(names.iter().filter_map(|n| Some((n.clone(), stamp(&fs::metadata(self.path(n)).ok()?)))).collect()),
            Machine::Ssh(remote) => {
                let mut out = HashMap::new();
                for names in names.chunks(MAX_FILES / 10) {
                    out.extend(versions(&self.ask(remote, VERSIONS, &[], &lines(names), false)?));
                }
                Ok(out)
            }
        }
    }

    // ---- Texts

    /// What is in these files, each with its version. Those that nobody can read are missing.
    pub fn read_all(&self, names: &[String]) -> Result<HashMap<String, (Stamp, Vec<u8>)>, String> {
        let remote = match &self.machine {
            Machine::Local => return Ok(names.iter().filter_map(|n| Some((n.clone(), self.machine.read(&self.path(n)).map(|(bytes, stamp)| (stamp, bytes)).ok()?))).collect()),
            Machine::Ssh(remote) => remote,
        };
        let mut out = HashMap::new();
        for names in names.chunks(AT_ONCE) {
            let (mark, most) = (random_hex(), MAX_TEXT.to_string());
            let said = self.ask(remote, READ, &[&mark, &most], &lines(names), names.len() > 20)?;
            let mut parts = split(&said, format!("\n{mark}").as_bytes()).into_iter();
            let known: HashMap<String, Stamp> = versions(parts.next().unwrap_or_default()).into_iter().collect();
            for part in parts {
                let end = part.iter().position(|b| *b == b'\n').unwrap_or(part.len());
                let name = String::from_utf8_lossy(&part[..end]).trim_start().to_owned();
                if let Some(stamp) = known.get(&name) {
                    out.insert(name, (stamp.clone(), part[(end + 1).min(part.len())..].to_vec()));
                }
            }
        }
        Ok(out)
    }

    /// The text of a file, as `dataflow` reads it.
    pub fn written(&self, name: &str) -> Option<String> {
        match &self.machine {
            Machine::Local => dataflow::written(Path::new(&self.path(name))),
            Machine::Ssh(_) => dataflow::written_in(name, &self.read_all(&[name.to_owned()]).ok()?.remove(name)?.1),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        match &self.machine {
            Machine::Local => Path::new(&self.path(name)).exists(),
            Machine::Ssh(_) => self.versions(&[name.to_owned()]).is_ok_and(|v| !v.is_empty()),
        }
    }

    // ---- Names

    /// Every file that somebody made, without those that `.gitignore` leaves out.
    pub fn names(&self) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = match &self.machine {
            Machine::Local => {
                let walk = ignore::WalkBuilder::new(&self.root)
                    .hidden(false)
                    .require_git(false)
                    .parents(false)
                    .git_global(false)
                    .filter_entry(|e| !SKIPPED.contains(&&*e.file_name().to_string_lossy()))
                    .build();
                let files = walk.flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file()));
                files.filter_map(|e| self.machine.relative(&self.root, &e.path().to_string_lossy())).take(MAX_FILES).collect()
            }
            Machine::Ssh(remote) => {
                let said = self.ask(remote, WALK, &[&MAX_FILES.to_string()], b"", true)?;
                let all: Vec<String> = String::from_utf8_lossy(&said).lines().map(|l| l.trim_start_matches("./").to_owned()).collect();
                let mut rules: Vec<String> = all.iter().filter(|n| matches!(crate::document::file_name(n), IGNORE | GITIGNORE)).cloned().collect();
                rules.push(EXCLUDE.into());
                Rules::new(self.read_all(&rules)?).keep(all)
            }
        };
        out.sort();
        Ok(out)
    }

    /// Whether a file of this name is inside the project, wherever links lead. One that does not exist yet counts for
    /// the folder that it would be in.
    pub fn holds(&self, name: &str) -> Result<bool, String> {
        match &self.machine {
            Machine::Local => {
                let root = fs::canonicalize(&self.root).map_err(|e| e.to_string())?;
                let path = self.path(name);
                Ok(Path::new(&path).ancestors().find_map(|p| fs::canonicalize(p).ok()).is_some_and(|p| p.starts_with(root)))
            }
            Machine::Ssh(remote) => {
                let said = self.ask(remote, REALLY, &[name], b"", false)?;
                let said = String::from_utf8_lossy(&said).into_owned();
                let [root, place] = said.lines().collect::<Vec<_>>()[..] else { return Ok(false) };
                Ok(place == root || place.strip_prefix(root.trim_end_matches('/')).is_some_and(|rest| rest.starts_with('/')))
            }
        }
    }

    /// Move files to where they can be brought back from. Says what that place is called. Those that are not there are
    /// left out.
    pub fn throw_away(&self, names: &[String]) -> Result<String, String> {
        match &self.machine {
            Machine::Local => {
                let paths: Vec<String> = names.iter().map(|n| self.path(n)).filter(|p| Path::new(p).is_file()).collect();
                to_bin(&paths)?;
                Ok(BIN.into())
            }
            Machine::Ssh(remote) => {
                let words: Vec<String> = names.iter().flat_map(|n| [n.clone(), percent(&self.path(n))]).collect();
                self.ask(remote, TO_TRASH, &words.iter().map(String::as_str).collect::<Vec<_>>(), b"", false)?;
                Ok(format!("Trash on {}", remote.target))
            }
        }
    }

    /// Which files a search has to open. A server looks for the text by itself.
    pub fn candidates(&self, text: &str) -> Result<Vec<String>, String> {
        let mut names = self.names()?;
        if !self.is_local() {
            let found: std::collections::HashSet<String> = self.machine.searchable(&self.root, text, false)?.into_iter().collect();
            names.retain(|n| found.contains(n));
        }
        Ok(names)
    }

    pub fn remote(&self) -> Option<&Arc<Remote>> {
        match &self.machine {
            Machine::Local => None,
            Machine::Ssh(remote) => Some(remote),
        }
    }
}

/// When a file was changed last, as far as its version says that.
pub fn changed(stamp: &str) -> Option<Duration> {
    let (time, _) = stamp.rsplit_once('.')?;
    match time.split_once('.') {
        Some((seconds, rest)) => Some(Duration::new(seconds.parse().ok()?, format!("{rest:0<9}").get(..9)?.parse().ok()?)),
        // On this computer it is in billionths of a second, and some servers only know the second.
        None if time.len() > 12 => Some(Duration::from_nanos(time.parse().ok()?)),
        None => Some(Duration::from_secs(time.parse().ok()?)),
    }
}

/// How long a file is, as its version says.
pub fn size(stamp: &str) -> u64 {
    stamp.rsplit('.').next().and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// A path as an address has it.
fn percent(path: &str) -> String {
    path.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Names for a server, one in every line. A name with a line break in it would be two.
fn lines(names: &[String]) -> Vec<u8> {
    names.iter().filter(|n| !n.contains(['\n', '\0'])).flat_map(|n| n.bytes().chain([b'\n'])).collect()
}

/// Lines that each have a version and a name.
fn versions(said: &[u8]) -> Vec<(String, Stamp)> {
    String::from_utf8_lossy(said).lines().filter_map(|l| l.split_once(' ')).map(|(stamp, name)| (name.to_owned(), stamp.to_owned())).collect()
}

fn split<'a>(text: &'a [u8], mark: &[u8]) -> Vec<&'a [u8]> {
    let (mut out, mut from, mut at) = (Vec::new(), 0, 0);
    while at + mark.len() <= text.len() {
        if text[at] == mark[0] && text[at..].starts_with(mark) {
            out.push(&text[from..at]);
            at += mark.len();
            from = at;
        } else {
            at += 1;
        }
    }
    out.push(&text[from..]);
    out
}

// ---- What a project leaves out

const IGNORE: &str = ".ignore";
const GITIGNORE: &str = ".gitignore";
const EXCLUDE: &str = ".git/info/exclude";

/// The files that say what does not belong to a project, read on a server. On this computer `ignore` finds them.
struct Rules {
    /// By the folder that they are in, with a slash at its end.
    by_folder: [HashMap<String, Gitignore>; 2],
    exclude: Option<Gitignore>,
}

impl Rules {
    fn new(files: HashMap<String, (Stamp, Vec<u8>)>) -> Self {
        let mut out = Self { by_folder: Default::default(), exclude: None };
        for (name, (_, text)) in files {
            let mut builder = GitignoreBuilder::new("");
            for line in String::from_utf8_lossy(&text).trim_start_matches('\u{feff}').lines() {
                // Git skips a line that it does not understand, too.
                _ = builder.add_line(None, line);
            }
            let Ok(rules) = builder.build() else { continue };
            match name.strip_suffix(IGNORE).map(|f| (0, f)).or_else(|| name.strip_suffix(GITIGNORE).map(|f| (1, f))) {
                Some((kind, folder)) => _ = out.by_folder[kind].insert(folder.to_owned(), rules),
                None => out.exclude = Some(rules),
            }
        }
        out
    }

    fn keep(&self, names: Vec<String>) -> Vec<String> {
        let mut known: HashMap<String, bool> = HashMap::new();
        names.into_iter().filter(|n| !self.leaves_out(n, &mut known)).collect()
    }

    /// What is in a folder that is left out can't come back, just as in Git.
    fn leaves_out(&self, name: &str, known: &mut HashMap<String, bool>) -> bool {
        for (at, _) in name.match_indices('/') {
            let folder = &name[..at];
            let out = match known.get(folder) {
                Some(out) => *out,
                None => {
                    let out = self.says(folder, true);
                    known.insert(folder.to_owned(), out);
                    out
                }
            };
            if out {
                return true;
            }
        }
        self.says(name, false)
    }

    /// The nearest file that says anything about it counts.
    fn says(&self, name: &str, is_folder: bool) -> bool {
        let ends: Vec<usize> = name.match_indices('/').map(|(at, _)| at + 1).collect();
        for rules in &self.by_folder {
            for end in ends.iter().rev().copied().chain([0]) {
                match rules.get(&name[..end]).map(|r| r.matched(&name[end..], is_folder)) {
                    Some(Match::Ignore(_)) => return true,
                    Some(Match::Whitelist(_)) => return false,
                    _ => {}
                }
            }
        }
        self.exclude.as_ref().is_some_and(|r| r.matched(name, is_folder).is_ignore())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::{TempDir, machines};

    fn put(dir: &TempDir, name: &str, text: impl AsRef<[u8]>) {
        let path = dir.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn all(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn reads_many_files_at_once_on_every_machine() {
        for m in machines() {
            let dir = TempDir::new();
            let every_byte: Vec<u8> = (0..=255).cycle().take(9_000).collect();
            put(&dir, "a b.txt", "one\ntwo");
            put(&dir, "it's/ü $HOME.R", "x\r\n\n");
            put(&dir, "empty", "");
            put(&dir, "bytes", &every_byte);
            let folder = Folder::new(m.clone(), dir.on(&m));
            let names = all(&["a b.txt", "it's/ü $HOME.R", "empty", "bytes", "missing", "it's"]);
            let read = folder.read_all(&names).unwrap();
            assert_eq!(read.len(), 4, "{:?}: {:?}", m.host(), read.keys());
            assert_eq!(read["a b.txt"].1, b"one\ntwo");
            assert_eq!(read["it's/ü $HOME.R"].1, b"x\r\n\n");
            assert_eq!(read["empty"].1, b"");
            assert!(read["bytes"].1 == every_byte);
            // A version from here also counts for whoever saves the file.
            assert_eq!(Some(read["bytes"].0.clone()), m.stamp(&folder.path("bytes")));
            let versions = folder.versions(&names).unwrap();
            assert_eq!(versions["empty"], read["empty"].0);
            assert!(!versions.contains_key("missing"));
            assert!(folder.has("it's") && !folder.has("missing"));
            assert_eq!(folder.written("it's/ü $HOME.R").as_deref(), Some("x\n\n"));
            assert_eq!(folder.written("bytes"), None);
            assert!(folder.read_all(&[]).unwrap().is_empty() && folder.versions(&[]).unwrap().is_empty());
        }
    }

    #[test]
    fn lists_the_files_of_one_folder_with_their_versions() {
        for m in machines() {
            let dir = TempDir::new();
            let folder = Folder::new(m.clone(), dir.on(&m));
            assert!(folder.marks("board", ".md").unwrap().is_empty(), "no folder is no mistake");
            put(&dir, "board/FW-1.md", "one");
            put(&dir, "board/FW 2.md", "two!");
            put(&dir, "board/notes.txt", "");
            put(&dir, "board/old/FW-3.md", "");
            let mut marks = folder.marks("board", ".md").unwrap();
            marks.sort();
            assert_eq!(marks.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["FW 2.md", "FW-1.md"]);
            assert_eq!(Some(&marks[1].1), m.stamp(&folder.path("board/FW-1.md")).as_ref());
            assert!(changed(&marks[1].1).is_some_and(|t| t.as_secs() > 1_700_000_000), "{}", marks[1].1);
            if !m.is_local() {
                let gone = Folder::new(m.clone(), folder.path("gone"));
                assert!(gone.marks("board", ".md").is_err(), "a project that can't be reached has no empty board");
            }
        }
    }

    #[test]
    fn the_same_files_are_left_out_everywhere() {
        let mut lists = Vec::new();
        for m in machines() {
            let dir = TempDir::new();
            put(&dir, ".gitignore", "*.log\n/out/\ndata/*\n!data/keep.R\n# note\n\nbuild\n");
            put(&dir, "R/.gitignore", "!loud.log\nlocal.R\n");
            put(&dir, "R/.ignore", "hidden.R\n");
            put(&dir, ".git/info/exclude", "mine.R\n");
            put(&dir, ".git/config", "");
            for name in ["a.R", "a.log", "out/x.R", "R/out/x.R", "data/a.csv", "data/keep.R", "R/loud.log", "R/local.R", "R/hidden.R", "R/mine.R", "R/build/x.R", "renv/x.R", "R/sub/local.R", "R/sub/b.R", ".github/x.yml"] {
                put(&dir, name, "1\n");
            }
            lists.push(Folder::new(m.clone(), dir.on(&m)).names().unwrap());
        }
        assert_eq!(lists[0], all(&[".github/x.yml", ".gitignore", "R/.gitignore", "R/.ignore", "R/loud.log", "R/out/x.R", "R/sub/b.R", "a.R", "data/keep.R"]));
        assert!(lists.iter().all(|l| *l == lists[0]), "{lists:?}");
    }

    #[test]
    fn a_link_does_not_lead_out_of_a_project() {
        for m in machines() {
            let dir = TempDir::new();
            put(&dir, "p/R/a.R", "");
            put(&dir, "p-other/b.R", "");
            let at = Folder::new(m.clone(), dir.on(&m));
            let folder = Folder::new(m.clone(), at.path("p"));
            for (name, inside) in [("R/a.R", true), ("new/deep/b.R", true), ("../p-other/b.R", false), (".", true)] {
                assert_eq!(folder.holds(name), Ok(inside), "{name} on {:?}", m.host());
            }
            #[cfg(unix)]
            for (link, to) in [("out", "../p-other"), ("lost.R", "../nowhere.R")] {
                std::os::unix::fs::symlink(to, dir.0.join("p").join(link)).unwrap();
                assert!(m.is_local() && link == "lost.R" || folder.holds(link) == Ok(false), "{link} on {:?}", m.host());
                std::fs::remove_file(dir.0.join("p").join(link)).unwrap();
            }
        }
    }

    #[test]
    fn what_is_thrown_away_can_come_back() {
        let Some(remote) = crate::ssh::fake("lab") else { return };
        let dir = TempDir::new();
        let m = Machine::Ssh(Arc::new(remote));
        let folder = Folder::new(m.clone(), dir.on(&m));
        // Two of the same name, as another project may have had one like it.
        let name = format!("a ü {}.md", random_hex());
        let trash = Path::new(crate::ssh::FAKE_HOME).join("Trash");
        for (n, text) in [(name.clone(), "one"), (format!("{name}.2"), "two")] {
            put(&dir, &format!("board/{name}"), text);
            let said = folder.throw_away(&[format!("board/{name}"), "board/missing.md".into()]).unwrap();
            assert_eq!(said, "Trash on lab");
            assert!(!dir.0.join("board").join(&name).exists());
            assert_eq!(fs::read_to_string(trash.join("files").join(&n)).unwrap(), text);
            let note = fs::read_to_string(trash.join("info").join(format!("{n}.trashinfo"))).unwrap();
            assert!(note.starts_with("[Trash Info]\nPath=") && note.contains("/board/a%20%C3%BC%20") && note.contains("\nDeletionDate=20"), "{note}");
            _ = fs::remove_file(trash.join("info").join(format!("{n}.trashinfo")));
        }
        for n in [name.clone(), format!("{name}.2")] {
            fs::remove_file(trash.join("files").join(n)).unwrap();
        }
    }

    #[test]
    fn a_project_has_one_name_everywhere() {
        assert_eq!(Folder::from("C:/p").key(), "C:/p");
        let Some(remote) = crate::ssh::fake("ana@lab") else { return };
        let folder = Folder::new(Machine::Ssh(Arc::new(remote)), "/ai/Flu Watch".into());
        assert_eq!(folder.key(), "ssh://ana@lab/ai/Flu Watch");
        assert_eq!(folder.name(), "Flu Watch");
        assert!(folder.is("ssh://ana@lab/ai/Flu Watch/") && !folder.is("ssh://ana@lab/ai/flu watch") && !folder.is("/ai/Flu Watch"));
        assert_eq!(folder.key(), "ssh://ana@lab/ai/Flu Watch");
        assert!(is_far(&folder.key()) && !is_far("C:/p"));
    }

    #[test]
    fn a_quiet_look_makes_no_connection() {
        let Some(remote) = crate::ssh::fake("lab") else { return };
        let folder = Folder::new(Machine::Ssh(Arc::new(remote)), "~".into());
        assert_eq!(folder.quietly().marks("board", ".md"), Err(crate::ssh::NOT_NOW.into()));
        folder.marks("board", ".md").unwrap();
        folder.quietly().marks("board", ".md").unwrap();
        folder.remote().unwrap().end();
        assert!(folder.quietly().marks("board", ".md").is_err());
        assert_eq!(folder.quietly().marks("board", ".md"), Err(crate::ssh::NOT_NOW.into()), "and it stays away");
    }
}
