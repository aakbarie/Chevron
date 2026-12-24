//! Projects that several people work on: whole folders in a place that all of them can open.
//!
//! There is no server. Every Chevron leaves a small note in the project that says who is there and which
//! file is open, and reads the notes of the others. Saving never replaces what someone else saved in the
//! meantime: changes to different lines are combined, and for the same lines the user decides.

use std::fs;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, SystemTime};

use dataflow::{Answer, Flow, Sort, To};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use similar::{Algorithm, DiffTag, capture_diff_slices};

use crate::app::{App, Dialog, Event, Pick};
use crate::document::{Document, bytes};
use crate::explorer::{name_of, within};
use crate::machine::{Entry, Expect, Fault, Machine, Stamp};
use crate::memory::same_path;
use crate::project::{projects_in_home, safe_name};

/// Where the notes about people are, inside each project.
const NOTES: &str = ".chevron";
/// How often to look around, in seconds.
const LOOK: f64 = 8.0;
/// Someone whose note is older than this has left.
const GONE: Duration = Duration::from_secs(45);
const MAX_FILES: usize = 20_000;
/// Longer files are not searched for passwords.
const MAX_TEXT: u64 = 1024 * 1024;

/// Someone who has the project open.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct Person {
    pub name: String,
    /// The file in front, as a path below the project with forward slashes.
    pub file: Option<String>,
    /// It has changes that are not saved yet.
    pub editing: bool,
}

pub struct Team {
    /// The projects in the team's folder.
    pub projects: Vec<String>,
    /// The folder could not be reached the last time.
    pub away: bool,
    /// The others in this project.
    pub people: Vec<Person>,
    /// The name of our own note. Every window has its own.
    pub key: String,
    here: Option<Here>,
    said: Option<Person>,
    looked: Option<f64>,
    glancing: bool,
    looking: bool,
    /// Share the open project as soon as there is a folder for it.
    pub sharing_next: bool,
}

impl Default for Team {
    fn default() -> Self {
        let computer = std::env::var("COMPUTERNAME").ok().or_else(|| fs::read_to_string("/etc/hostname").ok()).unwrap_or_default();
        let key = safe_name(&format!("{} {} {}", user(), computer.trim(), std::process::id()));
        Self {
            projects: Vec::new(),
            away: false,
            people: Vec::new(),
            key,
            here: None,
            said: None,
            looked: None,
            glancing: false,
            looking: false,
            sharing_next: false,
        }
    }
}

/// The name of the account, which is what others see unless the user picks another name.
pub fn user() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| "Someone".into())
}

/// Our own note. Leaving takes it away.
struct Here {
    root: String,
    note: PathBuf,
}

impl Drop for Here {
    fn drop(&mut self) {
        let (note, (tx, rx)) = (self.note.clone(), channel());
        thread::spawn(move || {
            _ = fs::remove_file(note);
            _ = tx.send(());
        });
        // A drive that does not answer must not hold up the window. The note grows old by itself.
        _ = rx.recv_timeout(Duration::from_millis(300));
    }
}

/// What a look around the project found.
pub struct Glance {
    people: Vec<Person>,
    /// Open files that are different on disk.
    changed: Vec<u64>,
    folders: Vec<(String, Result<Vec<Entry>, String>)>,
}

/// A project that is about to be copied to the team's folder.
#[derive(Clone, Default)]
pub struct Sharing {
    pub from: String,
    files: Vec<File>,
    folders: Vec<String>,
    /// What .gitignore leaves out, and what other programs can make again.
    ignored: Vec<String>,
    /// Leave out everything that may hold data or results.
    pub careful: bool,
    /// The organisation's rules keep data here, whatever the user would like.
    pub kept: bool,
    /// What should not be in the code.
    pub remarks: Vec<String>,
}

#[derive(Clone)]
struct File {
    name: String,
    size: u64,
    /// It may hold data or results.
    data: bool,
    /// It holds passwords or keys, and never goes anywhere.
    secret: bool,
}

impl Sharing {
    fn goes(&self, file: &File) -> bool {
        !(file.secret || file.data && (self.careful || self.kept))
    }

    /// How many files go along, and their size.
    pub fn total(&self) -> (usize, u64) {
        let all = self.files.iter().filter(|f| self.goes(f));
        all.fold((0, 0), |(n, size), f| (n + 1, size + f.size))
    }

    pub fn data(&self) -> usize {
        self.files.iter().filter(|f| f.data).count()
    }

    /// Everything that stays behind.
    pub fn left_out(&self) -> Vec<&str> {
        let data = self.files.iter().filter(|f| !self.goes(f)).map(|f| f.name.as_str());
        self.ignored.iter().map(String::as_str).chain(data).collect()
    }
}

// ---- Working on the same text

/// Combine two sets of changes to the same text. `None` if both changed the same lines.
pub fn merge(base: &str, mine: &str, theirs: &str) -> Option<String> {
    type Change<'a> = (Range<usize>, Vec<&'a str>);
    fn lines(text: &str) -> Vec<&str> {
        text.split_inclusive('\n').collect()
    }
    let base = lines(base);
    let changes = |new: &str| -> Vec<(Range<usize>, Range<usize>)> {
        let ops = capture_diff_slices(Algorithm::Patience, &base, &lines(new));
        ops.iter().filter(|op| op.tag() != DiffTag::Equal).map(|op| (op.old_range(), op.new_range())).collect()
    };
    let with_text = |new| -> Vec<Change> {
        let all = lines(new);
        changes(new).into_iter().map(|(at, put)| (at, all[put].to_vec())).collect()
    };
    let (mut mine, mut theirs) = (with_text(mine).into_iter().peekable(), with_text(theirs).into_iter().peekable());
    let mut out = String::new();
    let mut done = 0;
    loop {
        let next = match (mine.peek(), theirs.peek()) {
            (None, None) => break,
            (Some(a), Some(b)) if a == b => {
                theirs.next();
                mine.next()
            }
            // Changes that touch each other are too close to know that they fit together.
            (Some(a), Some(b)) if a.0.start <= b.0.end && b.0.start <= a.0.end => return None,
            (Some(a), Some(b)) if b.0.start < a.0.start => theirs.next(),
            (None, Some(_)) => theirs.next(),
            _ => mine.next(),
        };
        let (at, put) = next?;
        out.extend(base[done..at.start].iter().copied());
        out.extend(put);
        done = at.end;
    }
    out.extend(base[done..].iter().copied());
    Some(out)
}

/// Where a position in `old`, counted in characters, is in `new`. Stays on the same line if there still is one.
pub fn follow(old: &str, new: &str, at: usize) -> usize {
    let before: String = old.chars().take(at).collect();
    let line = before.matches('\n').count();
    let column = before.chars().rev().take_while(|c| *c != '\n').count();
    let (old, new): (Vec<&str>, Vec<&str>) = (old.split('\n').collect(), new.split('\n').collect());
    let mut target = line;
    for op in capture_diff_slices(Algorithm::Patience, &old, &new) {
        if op.old_range().contains(&line) {
            target = op.new_range().start + (line - op.old_range().start).min(op.new_range().len().saturating_sub(1));
        }
    }
    let start: usize = new.iter().take(target).map(|l| l.chars().count() + 1).sum();
    start + new.get(target).map_or(0, |l| l.chars().count().min(column))
}

/// Someone else saved this file first. Combine both versions if that is possible without guessing.
pub fn save_together(path: &str, base: &str, mine: &str, (crlf, bom): (bool, bool)) -> Result<(Stamp, String), Fault> {
    let machine = Machine::Local;
    for _ in 0..5 {
        let (theirs, stamp) = machine.read(path)?;
        let theirs = Document::load(0, Machine::Local, path.into(), theirs, stamp.clone())?;
        let both = merge(base, mine, &theirs.text).ok_or(Fault::Changed)?;
        match machine.write(path, &bytes(&both, crlf, bom), &Expect::Version(stamp)) {
            // And they were faster once more.
            Err(Fault::Changed) => {}
            result => return result.map(|stamp| (stamp, both)),
        }
    }
    Err(Fault::Changed)
}

// ---- Who is here

/// Say that we are here, and see who else is and what they changed.
fn glance(root: &str, key: &str, me: &Person, docs: &[(u64, String, Option<Stamp>)], folders: Vec<String>) -> Glance {
    let hidden = Path::new(root).join(NOTES);
    let notes = hidden.join("people");
    let say = || -> std::io::Result<SystemTime> {
        if !notes.is_dir() {
            // One at a time, as a project that is gone must not come back empty.
            for folder in [&hidden, &notes] {
                fs::create_dir(folder).or_else(|e| if e.kind() == ErrorKind::AlreadyExists { Ok(()) } else { Err(e) })?;
            }
            // Git leaves this folder alone.
            fs::write(hidden.join(".gitignore"), "*\n")?;
        }
        // Moved into place in one step, so that nobody reads half of it.
        let (new, note) = (notes.join(format!("{key}.new")), notes.join(format!("{key}.json")));
        fs::write(&new, serde_json::to_vec(me)?)?;
        fs::rename(&new, &note)?;
        fs::metadata(note)?.modified()
    };
    // The time on the drive itself, as clocks differ between computers.
    let now = say().unwrap_or_else(|_| SystemTime::now());
    let same_seat = key.rsplit_once(' ').map_or(key, |(seat, _)| seat);
    let mut people = Vec::new();
    for entry in fs::read_dir(&notes).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(other) = name.strip_suffix(".json").filter(|k| *k != key) else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        if meta.modified().is_ok_and(|t| now.duration_since(t).unwrap_or_default() > GONE) {
            // Tidy up only after ourselves.
            if other.strip_prefix(same_seat).is_some_and(|rest| rest.starts_with(' ')) {
                _ = fs::remove_file(entry.path());
            }
            continue;
        }
        let person = fs::read(entry.path()).ok().filter(|_| meta.len() < 4096).and_then(|b| serde_json::from_slice::<Person>(&b).ok());
        if let Some(mut person) = person {
            person.name = person.name.chars().filter(|c| !c.is_control()).take(40).collect();
            people.push(person);
        }
    }
    people.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.file.cmp(&b.file)));
    let changed = docs.iter().filter(|(_, path, stamp)| Machine::Local.stamp(path).is_some_and(|s| Some(s) != *stamp)).map(|d| d.0).collect();
    Glance { people, changed, folders: folders.into_iter().map(|f| (f.clone(), Machine::Local.list(&f))).collect() }
}

/// Names as people say them: "Ana", "Ana and Ben", "Ana, Ben and 2 others".
pub fn together(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [one, two] => format!("{one} and {two}"),
        [one, two, three] => format!("{one}, {two} and {three}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} others", rest.len()),
    }
}

// ---- Sharing a project

fn survey(from: &str, flow: &Flow) -> Result<Sharing, String> {
    let root = Path::new(from);
    let skipped = [".git", NOTES, "node_modules", "target", "__pycache__", "venv", ".venv", "renv", "packrat"];
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .parents(false)
        .git_global(false)
        .filter_entry(move |e| !skipped.contains(&&*e.file_name().to_string_lossy()))
        .build();
    let kept = flow.answer(dataflow::Kind::Team, "data.csv") == Answer::Never;
    let mut out = Sharing { from: from.into(), careful: true, kept, ..Default::default() };
    let name = |path: &Path| Machine::Local.relative(from, &path.to_string_lossy()).unwrap_or_default();
    for entry in walk {
        let entry = entry.map_err(|e| e.to_string())?;
        let (path, kind) = (entry.path(), entry.file_type());
        if kind.is_some_and(|k| k.is_dir()) {
            out.folders.push(name(path));
        } else if kind.is_some_and(|k| k.is_file()) {
            let name = name(path);
            let size = entry.metadata().map_or(0, |m| m.len());
            let sort = dataflow::sort(&name);
            let data = match sort {
                Sort::Data => true,
                // A notebook keeps its results, and those may show anything.
                Sort::Notebook => fs::read_to_string(path).map_or(true, |t| dataflow::has_results(&t)),
                _ => false,
            };
            if sort == Sort::Code
                && size <= MAX_TEXT
                && let Some((line, what)) = dataflow::written(path).and_then(|t| flow.warning(&t))
            {
                out.remarks.push(format!("{name} may contain {} in line {}.", what.name(), line + 1));
            }
            out.files.push(File { size, data, secret: sort == Sort::Secret, name });
        }
        if out.files.len() > MAX_FILES {
            return Err("it has more than 20,000 files".into());
        }
    }
    let kept: std::collections::HashSet<&str> = out.folders.iter().map(String::as_str).chain(out.files.iter().map(|f| f.name.as_str())).collect();
    for folder in &out.folders {
        for entry in fs::read_dir(root.join(folder)).into_iter().flatten().flatten() {
            let name = name(&entry.path());
            if !kept.contains(name.as_str()) && !name.ends_with(NOTES) {
                out.ignored.push(if entry.path().is_dir() { format!("{name}/") } else { name });
            }
        }
    }
    out.ignored.sort();
    out.files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Make the team's folder if it is not there yet. Not the ones around it: without the drive, they would be in the wrong place.
pub fn make(team: &str) -> Result<(), String> {
    match fs::create_dir(team) {
        Err(e) if !Path::new(team).is_dir() => Err(format!("the team's folder cannot be reached: {e}")),
        _ => Ok(()),
    }
}

/// Copy the project. Until everything is there, the others do not see it.
fn share(sharing: &Sharing, team: &str, flow: &Flow) -> Result<String, String> {
    let plain = |e: std::io::Error| e.to_string();
    let name = name_of(&sharing.from);
    let (target, hidden) = (Path::new(team).join(name), Path::new(team).join(format!(".{name} is on its way")));
    if fs::symlink_metadata(&target).is_ok() {
        return Err("your team has a project with this name already".into());
    }
    // The user has seen what goes along, and pressed the button.
    let files: Vec<(String, bool)> = sharing.files.iter().filter(|f| sharing.goes(f)).map(|f| (f.name.clone(), true)).collect();
    let to = To::new(dataflow::Kind::Team, team);
    let files = flow.files(&to, name, Path::new(&sharing.from), &files).map_err(|r| r.why)?;
    make(team)?;
    fs::create_dir(&hidden).map_err(plain)?;
    let copy = || -> Result<(), String> {
        for folder in sharing.folders.iter().filter(|f| !f.is_empty()) {
            // A folder that would be empty only because of what was left out still helps to find one's way.
            fs::create_dir_all(hidden.join(folder)).map_err(plain)?;
        }
        files.copy_into(&to, &hidden)?;
        crate::places::rename(&hidden, &target).map_err(plain)
    };
    copy().inspect_err(|_| {
        // Everything in there is a copy that we just made.
        _ = fs::remove_dir_all(&hidden);
    })?;
    Ok(target.to_string_lossy().into_owned())
}

// ---- The app

impl App {
    /// Whether this is a project of the team, or something in one.
    pub fn is_shared(&self, path: &str) -> bool {
        self.settings.team.as_ref().is_some_and(|t| within(t, path) && !same_path(t, path))
    }

    /// The open project, if it is shared.
    pub fn shared_root(&self) -> Option<&str> {
        self.workspace.as_ref().filter(|w| w.machine.is_local() && self.is_shared(&w.root)).map(|w| w.root.as_str())
    }

    /// What others call us.
    pub fn my_name(&self) -> String {
        self.settings.name.clone().unwrap_or_else(user)
    }

    /// Look for the team's projects. One look at a time, as the drive may be slow or gone.
    pub fn look_for_team(&mut self, ctx: &Context) {
        let Some(folder) = self.settings.team.clone().filter(|_| !self.team.looking) else { return };
        self.team.looking = true;
        let new = !self.settings.recent.iter().chain(&self.settings.projects).any(|p| self.is_shared(p));
        self.quietly(ctx, move || {
            let place = Path::new(&folder);
            // It is made when the first project goes there. Until then, the place around it counts.
            let there = place.is_dir() || new && place.parent().is_some_and(Path::is_dir);
            Event::Team { found: there.then(|| projects_in_home(&folder)), folder }
        });
    }

    pub fn finish_looking_for_team(&mut self, ctx: &Context, folder: String, found: Option<Vec<String>>) {
        self.team.looking = false;
        if self.settings.team.as_ref() != Some(&folder) {
            return self.look_for_team(ctx);
        }
        self.team.away = found.is_none();
        if let Some(found) = found {
            let news = self.team.projects != found;
            self.team.projects = found;
            self.know_projects(ctx);
            if news && self.overview.shown {
                self.look_at_projects(ctx);
            }
        }
    }

    /// Called every frame. While a shared project is open, looks around every few seconds.
    pub fn look_around(&mut self, ctx: &Context) {
        let Some(root) = self.shared_root().map(str::to_owned) else {
            self.team.here = None;
            self.team.people.clear();
            return;
        };
        let now = ctx.input(|i| i.time);
        let shown = self.page_shown();
        let doc = self.active.filter(|_| shown).and_then(|id| self.docs.iter().find(|d| d.id == id)).filter(|d| d.machine.is_local());
        let file = doc.and_then(|d| Machine::Local.relative(&root, d.path.as_ref()?));
        let me = Person { name: self.my_name(), editing: file.is_some() && doc.is_some_and(|d| d.dirty), file };
        // The others learn at once which file we are in.
        let wait = if self.team.said.as_ref() == Some(&me) { LOOK } else { 0.5 };
        let left = self.team.looked.filter(|_| self.team.here.as_ref().is_some_and(|h| h.root == root)).map_or(0.0, |t| wait - (now - t));
        if self.team.glancing {
            return;
        }
        if left > 0.0 {
            return ctx.request_repaint_after(Duration::from_secs_f64(left));
        }
        let key = self.team.key.clone();
        if self.team.here.as_ref().is_none_or(|h| h.root != root) {
            let note = Path::new(&root).join(NOTES).join("people").join(format!("{key}.json"));
            self.team.here = Some(Here { root: root.clone(), note });
            self.team.people.clear();
        }
        self.team.said = Some(me.clone());
        self.team.looked = Some(now);
        self.team.glancing = true;
        let docs = self.docs.iter().filter(|d| !d.saving && d.machine.is_local());
        let docs: Vec<_> = docs.filter_map(|d| Some((d.id, d.path.clone()?, d.stamp.clone()))).filter(|(_, path, _)| within(&root, path)).collect();
        let folders = self.workspace.as_ref().map(|w| w.expanded.iter().cloned().collect()).unwrap_or_default();
        self.quietly(ctx, move || Event::Glanced { glance: glance(&root, &key, &me, &docs, folders), root });
    }

    pub fn finish_glance(&mut self, ctx: &Context, root: String, glance: Glance) {
        self.team.glancing = false;
        let Some(w) = self.workspace.as_mut().filter(|w| w.root == root) else { return };
        for (folder, list) in glance.folders {
            if w.expanded.contains(&folder) {
                w.entries.insert(folder, list);
            }
        }
        self.team.people = glance.people;
        // Files without changes of our own simply follow. The others are combined when they are saved.
        for id in glance.changed {
            self.follow_disk(ctx, id);
        }
    }

    /// Who else has this file open, and whether they are changing it.
    pub fn others_in(&self, path: &str) -> Vec<&Person> {
        if self.team.people.is_empty() {
            return Vec::new();
        }
        let Some(name) = self.shared_root().and_then(|root| Machine::Local.relative(root, path)) else { return Vec::new() };
        self.team.people.iter().filter(|p| p.file.as_ref() == Some(&name)).collect()
    }

    /// One line about the others in this file.
    pub fn company(&self, path: &str) -> Option<String> {
        let others = self.others_in(path);
        let names: Vec<&str> = others.iter().map(|p| p.name.as_str()).collect();
        match (others.len(), others.iter().any(|p| p.editing)) {
            (0, _) => None,
            (1, true) => Some(format!("{} is editing this too", names[0])),
            (_, true) => Some(format!("{} are editing this too", together(&names))),
            (1, false) => Some(format!("{} has this open", names[0])),
            (_, false) => Some(format!("{} have this open", together(&names))),
        }
    }

    // ---- Sharing

    pub fn offer_sharing(&mut self, ctx: &Context) {
        if !self.is_here(ctx, "Sharing works") {
            return;
        }
        let Some(root) = self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone()) else {
            return self.tell(ctx, "Open the project that you want to share first");
        };
        self.share_folder(ctx, root);
    }

    pub fn share_folder(&mut self, ctx: &Context, from: String) {
        if self.is_shared(&from) {
            return self.tell(ctx, "Your team can open this project already");
        }
        if self.settings.team.is_none() {
            self.team.sharing_next = true;
            self.dialog = Some(Dialog::Team { name: self.my_name() });
            return;
        }
        let flow = self.flow.clone();
        self.job(ctx, move || Event::Surveyed(survey(&from, &flow)));
    }

    pub fn finish_survey(&mut self, ctx: &Context, result: Result<Sharing, String>) {
        match result {
            Ok(sharing) => self.dialog = Some(Dialog::Share(sharing)),
            Err(e) => self.fail(ctx, format!("This project cannot be shared: {e}")),
        }
    }

    pub fn share(&mut self, ctx: &Context, sharing: Sharing) {
        let Some(team) = self.settings.team.clone() else { return };
        self.working += 1;
        let flow = self.flow.clone();
        self.job(ctx, move || Event::Shared(share(&sharing, &team, &flow)));
    }

    pub fn finish_sharing(&mut self, ctx: &Context, result: Result<String, String>) {
        match result {
            Ok(path) => {
                self.look_for_team(ctx);
                self.tell(ctx, format!("Your team can open {} now. This is the shared copy.", name_of(&path)));
                self.open_folder(ctx, path);
            }
            Err(e) => self.fail(ctx, format!("Could not share the project: {e}")),
        }
        self.finish_leaving(ctx);
    }

    /// The team's folder was chosen.
    pub fn use_team(&mut self, ctx: &Context, folder: String) {
        self.settings.team = Some(folder);
        self.settings.no_team = false;
        self.save_settings(ctx);
        self.team.projects.clear();
        self.look_for_team(ctx);
        if std::mem::take(&mut self.team.sharing_next) {
            self.dialog = None;
            self.offer_sharing(ctx);
        }
    }

    pub fn leave_team(&mut self, ctx: &Context) {
        self.settings.team = None;
        self.settings.no_team = true;
        self.save_settings(ctx);
        self.team.projects.clear();
        self.tell(ctx, "The team's folder stays as it is. Chevron does not look there any more.");
    }

    pub fn choose_team(&mut self) {
        self.pick = Some(Pick::Team);
    }

    pub fn set_name(&mut self, ctx: &Context, name: &str) {
        let name = name.trim();
        self.settings.name = Some(name.to_owned()).filter(|n| !n.is_empty() && *n != user());
        self.save_settings(ctx);
    }

    #[cfg(test)]
    pub fn team_is_busy(&self) -> bool {
        self.team.glancing || self.team.looking
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    #[test]
    fn changes_to_different_lines_are_combined() {
        let base = "a\nb\nc\nd\ne\n";
        assert_eq!(merge(base, "A\nb\nc\nd\ne\n", "a\nb\nc\nd\nE\nf\n").unwrap(), "A\nb\nc\nd\nE\nf\n");
        assert_eq!(merge(base, "a\nb\nc\nd\nE\nf\n", "A\nb\nc\nd\ne\n").unwrap(), "A\nb\nc\nd\nE\nf\n", "whoever saves first");
        assert_eq!(merge(base, base, "x\n").unwrap(), "x\n");
        assert_eq!(merge(base, "c\nd\ne\n", "a\nb\nc\nd\ne\nf\n").unwrap(), "c\nd\ne\nf\n");
        assert_eq!(merge(base, "a\nB\nc\nd\ne\n", "a\nB\nc\nd\ne\n").unwrap(), "a\nB\nc\nd\ne\n", "the same idea twice");
        assert_eq!(merge("a", "a\nmine", "a").unwrap(), "a\nmine");
        assert_eq!(merge("", "", "").unwrap(), "");
    }

    #[test]
    fn changes_to_the_same_lines_are_never_guessed() {
        let base = "a\nb\nc\nd\n";
        for (mine, theirs) in [("a\nX\nc\nd\n", "a\nY\nc\nd\n"), ("a\nX\nc\nd\n", "a\nb\nY\nd\n"), ("a\nb\nc\nd\nX\n", "a\nb\nc\nd\nY\n"), ("a\nd\n", "a\nb\nC\nd\n"), ("", "a\nb\nc\nD\n")] {
            assert_eq!(merge(base, mine, theirs), None, "{mine:?} {theirs:?}");
        }
    }

    /// Whatever is changed, nothing gets lost: every new line is in the result, or there is none.
    #[test]
    fn combining_never_loses_a_line() {
        let base: Vec<String> = (0..12).map(|i| format!("line {i}\n")).collect();
        let mut combined = 0;
        for seed in 0u64..2000 {
            let mut number = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut roll = |n: u64| {
                number ^= number << 13;
                number ^= number >> 7;
                number ^= number << 17;
                number % n
            };
            let mut change = |who: &str| {
                let mut lines = base.clone();
                let mut new = Vec::new();
                for i in 0..1 + roll(2) {
                    let at = roll(lines.len() as u64) as usize;
                    let text = format!("{who} {i}\n");
                    match roll(3) {
                        0 => lines[at] = text.clone(),
                        1 => lines.insert(at, text.clone()),
                        _ => {
                            lines.remove(at);
                            continue;
                        }
                    }
                    new.push(text);
                }
                new.retain(|n| lines.contains(n));
                (lines.concat(), new)
            };
            let ((mine, my_lines), (theirs, their_lines)) = (change("mine"), change("theirs"));
            let both = merge(&base.concat(), &mine, &theirs);
            assert_eq!(both, merge(&base.concat(), &theirs, &mine), "the order does not matter");
            let Some(both) = both else { continue };
            combined += 1;
            for line in my_lines.iter().chain(&their_lines) {
                assert_eq!(both.matches(line.as_str()).count(), 1, "{line:?} in {both:?}");
            }
            // A line that both kept is still there, and one that either removed is gone.
            for line in &base {
                assert_eq!(both.contains(line.as_str()), mine.contains(line.as_str()) && theirs.contains(line.as_str()), "{line:?}");
            }
        }
        assert!(combined > 500, "only {combined} could be combined");
    }

    #[test]
    fn the_cursor_stays_on_its_line() {
        assert_eq!(follow("a\nbcd\n", "new\na\nbcd\n", 4), 8);
        assert_eq!(follow("a\nbcd\n", "bcd\n", 4), 2);
        assert_eq!(follow("a\nb", "", 3), 0);
        assert_eq!(follow("é日\nx", "é日\nx", 4), 4);
    }

    fn person(name: &str) -> Person {
        Person { name: name.into(), file: Some("a.R".into()), editing: false }
    }

    #[test]
    fn people_see_each_other_until_they_leave() {
        let dir = TempDir::new();
        let root = dir.0.to_string_lossy().into_owned();
        assert!(glance(&root, "ana pc 1", &person("Ana"), &[], vec![]).people.is_empty());
        assert_eq!(glance(&root, "ben pc 2", &person("Ben"), &[], vec![]).people, [person("Ana")]);
        assert_eq!(fs::read_to_string(dir.0.join(".chevron/.gitignore")).unwrap(), "*\n");
        // Half a note, and something that is not a note at all.
        fs::write(dir.0.join(".chevron/people/x pc 3.json"), "{\"name\":").unwrap();
        fs::write(dir.0.join(".chevron/people/y.txt"), "").unwrap();
        // Ana's computer crashed a minute ago, and so did an earlier window of Ben's.
        fs::write(dir.0.join(".chevron/people/ben pc 1.json"), "{}").unwrap();
        for old in ["ana pc 1", "ben pc 1"] {
            let file = fs::File::options().write(true).open(dir.0.join(format!(".chevron/people/{old}.json"))).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
        }
        assert!(glance(&root, "ben pc 2", &person("Ben"), &[], vec![]).people.is_empty());
        assert!(dir.0.join(".chevron/people/ana pc 1.json").exists(), "nobody else's note is removed");
        assert!(!dir.0.join(".chevron/people/ben pc 1.json").exists());
        let note = dir.0.join(".chevron/people/ben pc 2.json");
        drop(Here { root, note: note.clone() });
        assert!(!note.exists());
        let gone = dir.0.join("gone").to_string_lossy().into_owned();
        glance(&gone, "ana pc 1", &person("Ana"), &[], vec![]);
        assert!(!dir.0.join("gone").exists());
    }

    #[test]
    fn sharing_leaves_data_and_results_behind() {
        let dir = TempDir::new();
        let make = |name: &str, text: &str| {
            fs::create_dir_all(dir.0.join("own/Flu").join(name).parent().unwrap()).unwrap();
            fs::write(dir.0.join("own/Flu").join(name), text).unwrap();
        };
        make(".gitignore", "/data/\n*.log\n");
        make(".git/config", "");
        make(".env", "KEY=1");
        make("data/raw/visits.csv", "private");
        make("scripts/load.R", "x <- 1\npassword <- 'hunter2'\n");
        make("scripts/run.log", "");
        make("notes/names.csv", "private");
        make("clean.ipynb", r#"{"cells":[]}"#);
        make("results.ipynb", r#"{"cells":[{"outputs":[{"output_type":"stream"}]}]}"#);
        let (own, team) = (dir.0.join("own/Flu").to_string_lossy().into_owned(), dir.0.join("team"));
        fs::create_dir(&team).unwrap();
        let flow = Flow::default();
        let mut sharing = survey(&own, &flow).unwrap();
        assert_eq!(sharing.ignored, [".git/", "data/", "scripts/run.log"]);
        assert_eq!((sharing.total().0, sharing.data()), (3, 2));
        assert_eq!(sharing.remarks, ["scripts/load.R may contain a password or key in line 2."]);
        assert_eq!(sharing.left_out()[3..], [".env", "notes/names.csv", "results.ipynb"]);
        let shared = PathBuf::from(share(&sharing, &team.to_string_lossy(), &flow).unwrap());
        let all = Machine::Local.walk(&shared.to_string_lossy()).unwrap();
        assert_eq!(all.len(), 3, "{all:?}");
        assert_eq!(fs::read_to_string(shared.join("scripts/load.R")).unwrap(), "x <- 1\npassword <- 'hunter2'\n");
        assert!(share(&sharing, &team.to_string_lossy(), &flow).unwrap_err().contains("already"));
        assert_eq!(projects_in_home(&team.to_string_lossy()).len(), 1);
        // Only when asked to, and never passwords or what .gitignore names.
        sharing.careful = false;
        fs::rename(&shared, team.join("other")).unwrap();
        share(&sharing, &team.to_string_lossy(), &flow).unwrap();
        assert!(shared.join("notes/names.csv").exists() && !shared.join("data").exists() && !shared.join(".env").exists());
        // Unless the organisation says no.
        let strict = Flow::new(dataflow::Rules::default().stricter(&serde_json::json!({"team": {"data": "never"}})), None);
        fs::rename(&shared, team.join("another")).unwrap();
        let mut sharing = survey(&own, &strict).unwrap();
        sharing.careful = false;
        assert_eq!(sharing.total().0, 3);
        share(&sharing, &team.to_string_lossy(), &strict).unwrap();
        assert!(!shared.join("notes/names.csv").exists());
    }

    #[test]
    fn names_are_listed_the_way_people_say_them() {
        assert_eq!(["", "a", "a and b", "a, b and c", "a, b and 2 others"].to_vec(), (0..5).map(|n| together(&["a", "b", "c", "d"][..n])).collect::<Vec<_>>());
    }
}
