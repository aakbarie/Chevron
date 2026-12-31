//! What was open where, and work that nobody has saved yet.
//!
//! Both are kept in Chevron's own folder. The first lets a project open the way it was left. The second is there
//! for the day the computer goes off in the middle of a sentence: it is deleted as soon as it is not needed.

use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::Context;
use serde::{Deserialize, Serialize};

use crate::app::{App, Event};
use crate::debug::Breakpoint;
use crate::document::Document;
use crate::editing;
use crate::editor;
use crate::explorer::{moved, natural};
use crate::machine::{Machine, Stamp};
use crate::memory::same_path;
use crate::server::Spot;

/// How many projects to remember.
const MOST: usize = 30;
/// Typing is safe after this long.
const PAUSE: Duration = Duration::from_secs(1);

/// What was open in a project.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Desk {
    /// Empty without a project.
    pub folder: String,
    pub files: Vec<Place>,
    pub active: Option<String>,
    pub beside: Option<String>,
    pub breakpoints: Vec<(String, Vec<Breakpoint>)>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Place {
    pub path: String,
    pub line: usize,
}

/// A page as it was in the window, and what it was made from.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Unsaved {
    pub path: Option<String>,
    /// Where that path is, if it is not on this computer.
    pub server: Option<String>,
    pub text: String,
    /// The file as it was before.
    pub base: String,
    pub crlf: bool,
    pub bom: bool,
    pub stamp: Option<Stamp>,
    /// The file behind a page that is a notebook.
    pub notebook: Option<String>,
}

/// Where this window keeps such things. Without a folder it keeps nothing, which tests rely on.
#[derive(Default)]
pub struct Keeper {
    /// The list of what was open in each project.
    list: Option<PathBuf>,
    /// Belongs to this window alone.
    unsaved: Option<PathBuf>,
    /// Held for as long as the window is open. The system lets go of it, whatever happens to us.
    _lock: Option<File>,
    /// The version of each document that is safe.
    kept: HashMap<u64, u64>,
    last: Option<Instant>,
    known: Desk,
    /// The list of projects that are open side by side.
    open: Option<PathBuf>,
    listed: Open,
    /// Those on a drive that is not connected.
    away: Vec<String>,
}

/// The projects that were open at the same time, in the order of their tabs.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Open {
    folders: Vec<String>,
    /// The server that each of these is on. Empty for this computer.
    hosts: Vec<String>,
    front: usize,
    /// Open the time before, but their drive was not connected since. They come back together with it.
    away: Vec<String>,
}

impl Keeper {
    /// Start keeping, and return what an earlier window left behind.
    pub fn new(folder: &Path) -> (Self, Vec<Unsaved>) {
        let all = folder.join("Unsaved");
        let mut left = Vec::new();
        let mut done = Vec::new();
        for entry in fs::read_dir(&all).into_iter().flatten().flatten() {
            // A lock that somebody holds belongs to another window.
            let Ok(lock) = File::options().write(true).open(entry.path().join("lock")) else { continue };
            if lock.try_lock().is_err() {
                continue;
            }
            let mut pages: Vec<PathBuf> = fs::read_dir(entry.path()).into_iter().flatten().flatten().map(|p| p.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
            // By their numbers, which is how they were opened. Not every system lists them like that.
            pages.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
            for page in pages {
                if let Some(one) = fs::read(page).ok().and_then(|b| serde_json::from_slice::<Unsaved>(&b).ok()) {
                    left.push(one);
                }
            }
            done.push((lock, entry.path()));
        }
        let mut keeper = Self { list: Some(folder.join("Open Files.json")), open: Some(folder.join("Open Projects.json")), ..Default::default() };
        let own = all.join(format!("{} {}", std::process::id(), crate::ssh::random_hex()));
        if fs::create_dir_all(&own).is_ok()
            && let Ok(lock) = File::create(own.join("lock"))
            && lock.try_lock().is_ok()
        {
            // First keep it here, then let go of it there.
            let safe = left.iter().enumerate().all(|(i, one)| write(&own.join(format!("left {i}.json")), one));
            (keeper.unsaved, keeper._lock) = (Some(own), Some(lock));
            if safe {
                for (lock, folder) in done {
                    drop(lock);
                    let _ = fs::remove_dir_all(folder);
                }
            }
        }
        (keeper, left)
    }

    fn desks(&self) -> Vec<Desk> {
        self.list.as_ref().and_then(|f| fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// What was open in this project when it was left.
    pub fn desk(&self, folder: &str) -> Option<Desk> {
        self.desks().into_iter().find(|d| same_path(&d.folder, folder))
    }

    /// What was open when the last window was closed.
    pub fn latest(&self) -> Option<Desk> {
        self.desks().into_iter().next()
    }

    fn remember(&mut self, desk: Desk) {
        let Some(list) = &self.list else { return };
        // Another window may have written to it, so read it again.
        let mut all = self.desks();
        all.retain(|d| !same_path(&d.folder, &desk.folder));
        all.insert(0, desk.clone());
        all.truncate(MOST);
        write(list, &all);
        self.known = desk;
    }

    /// A folder has another name or place now. What was open in it is still the same.
    pub fn follow_move(&mut self, from: &str, to: &str) {
        let Some(list) = &self.list else { return };
        let mut all = self.desks();
        let before = all.clone();
        let follow = |path: &mut String| {
            if let Some(new) = moved(path, from, to) {
                *path = new;
            }
        };
        for desk in &mut all {
            follow(&mut desk.folder);
            desk.files.iter_mut().for_each(|f| follow(&mut f.path));
            desk.active.iter_mut().chain(&mut desk.beside).for_each(follow);
        }
        if all != before {
            write(list, &all);
        }
    }

    /// Nothing is left that could get lost.
    pub fn finish(&mut self) {
        self._lock = None;
        if let Some(folder) = self.unsaved.take() {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

/// Write a file so that there is always a whole one, the old or the new.
fn write(path: &Path, what: &impl Serialize) -> bool {
    let new = path.with_extension("new");
    let Ok(bytes) = serde_json::to_vec(what) else { return false };
    fs::write(&new, bytes).and_then(|()| fs::rename(&new, path)).is_ok()
}

/// A file that was open before, read again.
pub struct Again {
    pub place: Place,
    pub read: Result<(Vec<u8>, Stamp), String>,
}

impl App {
    /// Start keeping things safe, and bring back what an earlier window could not save.
    pub fn keep_safe(&mut self, ctx: &Context, folder: &Path) {
        let (keeper, left) = Keeper::new(folder);
        self.keeper = keeper;
        let count = left.len();
        let mut names = Vec::new();
        for one in left {
            let far = one.server.as_ref().zip(one.path.as_ref()).map(|(server, path)| format!("{} from {server}", crate::document::file_name(path)));
            let id = self.new_id();
            let doc = Document::restore(id, one);
            names.push(far.unwrap_or_else(|| doc.title()));
            self.put_back(doc);
        }
        if count > 0 {
            self.tell(ctx, format!("{} that had not been saved: {}", if count == 1 { "Here is the page again".into() } else { format!("Here are the {count} pages again") }, names.join(", ")));
        }
    }

    /// Open the project and the files that were open at the end of the last time.
    pub fn open_last(&mut self, ctx: &Context) {
        if !self.settings.reopen {
            return;
        }
        // There is none if every project was on a server.
        let desk = self.keeper.latest().unwrap_or_default();
        if desk.folder.is_empty() {
            self.debugging.bring_back(desk.breakpoints.clone());
            self.lay_out(ctx, desk.clone());
        }
        // Those that were open beside it are only read once somebody goes there.
        let Open { folders, hosts, front, away } = self.keeper.open.as_ref().and_then(|f| fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let hosts = hosts.into_iter().chain(std::iter::repeat(String::new()));
        let spots: Vec<Spot> = folders.into_iter().chain(away).zip(hosts).map(|(folder, host)| Spot { host, folder }).collect();
        // Without the folder around it, the whole drive is missing. Otherwise somebody has moved or deleted the project.
        let gone = |s: &&Spot| s.host.is_empty() && !Path::new(&s.folder).is_dir() && Path::new(&s.folder).parent().is_some_and(|p| !p.exists());
        self.keeper.away = spots.iter().filter(gone).map(|s| s.folder.clone()).collect();
        // A server counts as there while Chevron stays connected to it, whether it answers yet or not.
        let there = |s: Spot| match s.host.as_str() {
            "" => Path::new(&s.folder).is_dir().then_some((Machine::Local, s.folder)),
            host => self.line(host).map(|l| (Machine::Ssh(l.remote.clone()), s.folder)),
        };
        let mut found: Vec<(usize, (Machine, String))> = spots.into_iter().enumerate().filter_map(|(i, s)| Some((i, there(s)?))).collect();
        // The one in front, or else the closest one that is there.
        let first = (0..found.len()).min_by_key(|n| found[*n].0.abs_diff(front));
        match first {
            Some(before) => {
                let (_, (machine, folder)) = found.remove(before);
                self.let_sleep(found.into_iter().map(|f| f.1).collect(), before, if machine.is_local() { &folder } else { "" });
                if machine.is_local() {
                    self.open_folder(ctx, folder);
                } else {
                    self.enter(ctx, machine, folder);
                }
            }
            None if Path::new(&desk.folder).is_dir() => self.open_folder(ctx, desk.folder),
            None => {}
        }
    }

    /// Write down which projects are open side by side, if that is different now.
    pub fn remember_projects(&mut self) {
        let (spots, front) = self.open_folders();
        let away = self.keeper.away.iter().filter(|a| !spots.iter().any(|s| s.host.is_empty() && same_path(a, &s.folder))).cloned().collect();
        let (folders, hosts) = spots.into_iter().map(|s| (s.folder, s.host)).unzip();
        let now = Open { folders, hosts, front, away };
        if let Some(file) = self.keeper.open.as_ref().filter(|_| now != self.keeper.listed)
            && write(file, &now)
        {
            self.keeper.listed = now;
        }
    }

    /// A project was opened. Lay everything out the way it was, unless something is open from it already.
    pub fn open_again(&mut self, ctx: &Context, root: &str) {
        let Some(mut desk) = self.keeper.desk(root) else { return };
        self.debugging.bring_back(std::mem::take(&mut desk.breakpoints));
        let inside = |d: &Document| d.path.as_ref().is_some_and(|p| Machine::Local.relative(root, p).is_some());
        if !self.settings.reopen || self.docs.iter().any(|d| inside(d) && !d.dirty) {
            return;
        }
        self.lay_out(ctx, desk);
    }

    fn lay_out(&mut self, ctx: &Context, desk: Desk) {
        if desk.files.is_empty() {
            return;
        }
        self.set_laying(true);
        self.job(ctx, move || {
            let read = |place: &Place| Again { read: Machine::Local.read(&place.path), place: place.clone() };
            Event::Again { files: desk.files.iter().map(read).collect(), desk }
        });
    }

    pub fn finish_laying_out(&mut self, desk: Desk, files: Vec<Again>) {
        self.set_laying(false);
        // Somebody may have opened something in the meantime. That stays in front.
        let busy = self.active.is_some();
        for Again { place, read } in files {
            if self.showing(&Machine::Local, &place.path).is_some() {
                continue;
            }
            let id = self.new_id();
            // A file that is gone or has become something else is simply not open any more.
            let Ok(mut doc) = read.and_then(|(bytes, stamp)| Document::load(id, Machine::Local, place.path.clone(), bytes, stamp)) else { continue };
            let at = editing::char_of_line(&doc.text, place.line);
            doc.cursor = at..at;
            self.put_back(doc);
        }
        let find = |app: &Self, path: &Option<String>| path.as_ref().and_then(|p| app.showing(&Machine::Local, p));
        if !busy {
            if let Some(id) = find(self, &desk.active).or(self.docs.first().map(|d| d.id)) {
                self.activate(id);
            }
            self.beside = find(self, &desk.beside).filter(|b| self.active.is_some_and(|a| a != *b));
        }
    }

    /// Add a document without showing it, unless there is none yet.
    fn put_back(&mut self, mut doc: Document) {
        let id = doc.id;
        self.begin_page(&mut doc);
        doc.number = self.free_number();
        self.docs.push(doc);
        if self.active.is_none() {
            self.activate(id);
        }
    }

    fn desk(&self) -> Desk {
        let path = |id: Option<u64>| id.and_then(|id| self.docs.iter().find(|d| d.id == id)).and_then(|d| d.path.clone());
        let place = |d: &Document| Some(Place { path: d.path.clone().filter(|_| d.machine.is_local())?, line: editing::line_col(&d.text, d.cursor.start).0 });
        Desk {
            folder: self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone()).unwrap_or_default(),
            files: self.docs.iter().filter_map(place).collect(),
            active: path(self.active),
            beside: path(self.beside),
            breakpoints: self.breakpoints_here(),
        }
    }

    /// Remember what is open now, before that changes.
    pub fn leave_desk(&mut self) {
        // Half of it is not what was open.
        if self.is_laying() {
            return;
        }
        let desk = self.desk();
        if self.keeper.list.is_some() && desk != self.keeper.known && (!desk.folder.is_empty() || !desk.files.is_empty() || !desk.breakpoints.is_empty()) {
            self.keeper.remember(desk);
        }
    }

    /// Once a second: keep a copy of everything that is not saved, and notice what is open.
    pub fn tend(&mut self, ctx: &Context) {
        if self.keeper.last.is_some_and(|l| l.elapsed() < PAUSE) {
            return;
        }
        self.keeper.last = Some(Instant::now());
        // Nothing to remember while a project is still opening.
        if self.busy == 0 {
            self.leave_desk();
        }
        let Some(folder) = self.keeper.unsaved.clone() else { return };
        let first = self.keeper.kept.is_empty();
        let name = |id: u64| folder.join(format!("{id}.json"));
        // Whichever project they are in.
        let mut kept = std::mem::take(&mut self.keeper.kept);
        for doc in self.all_docs().filter(|d| d.dirty) {
            if kept.get(&doc.id) != Some(&doc.version) && write(&name(doc.id), &doc.unsaved()) {
                kept.insert(doc.id, doc.version);
            }
        }
        kept.retain(|id, _| {
            let still = self.all_docs().any(|d| d.id == *id && d.dirty);
            if !still {
                let _ = fs::remove_file(name(*id));
            }
            still
        });
        self.keeper.kept = kept;
        // What the last window left is in documents of our own now.
        if first && self.all_docs().filter(|d| d.dirty).all(|d| self.keeper.kept.contains_key(&d.id)) {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("left ")) {
                let _ = fs::remove_file(entry.path());
            }
        }
        if self.all_docs().any(|d| d.dirty) {
            ctx.request_repaint_after(PAUSE);
        }
    }

    /// The window closes, and the user has decided about everything that was not saved.
    pub fn clear_desk(&mut self) {
        self.leave_other_desks();
        self.leave_desk();
        self.remember_projects();
        self.keeper.finish();
    }

    pub fn toggle_reopening(&mut self, ctx: &Context) {
        self.settings.reopen ^= true;
        self.tell(ctx, if self.settings.reopen { "Projects open the way you left them" } else { "Projects open without files" });
        self.save_settings(ctx);
    }

    // ---- Two pages beside each other

    /// Show a second page, or only one again.
    pub fn toggle_beside(&mut self) {
        if !self.page_shown() {
            return self.front();
        }
        if self.beside.take().is_some() {
            self.right = false;
            if let Some(doc) = self.active_doc().filter(|d| d.second) {
                doc.reading[0] = doc.reading[1];
                doc.second = false;
                doc.jump = Some(doc.cursor.clone());
                doc.focus = true;
            }
            return;
        }
        // The same file at first, to see two places of it. Any other one can take its place.
        self.beside = self.active;
        // Markdown is written on the left, and the finished page is beside it.
        let page = self.active_doc().is_some_and(|d| editor::is_prose(d));
        self.right = self.active.is_some() && !page;
        if let Some(doc) = self.active_doc() {
            doc.second = !page;
            if page {
                doc.reading = [false, true];
            }
            doc.jump = Some(doc.cursor.clone());
            doc.focus = true;
        }
    }

    /// Something else takes the place of a page that is on show twice. The one that stays keeps its place.
    pub fn leave_mirror(&mut self) {
        if self.beside.is_some() && self.beside == self.active
            && let Some(doc) = self.active_doc()
        {
            doc.second ^= true;
        }
    }

    /// Go to the other page.
    pub fn swap(&mut self) {
        if let Some(other) = self.beside {
            if self.active == Some(other)
                && let Some(doc) = self.active_doc()
            {
                doc.second ^= true;
            }
            self.beside = self.active;
            self.active = Some(other);
            self.right ^= true;
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    /// Programs that other tests start hold on to a lock for a moment after it was let go.
    fn after(folder: &Path) -> (Keeper, Vec<Unsaved>) {
        std::thread::sleep(Duration::from_millis(100));
        Keeper::new(folder)
    }

    #[test]
    fn what_a_window_leaves_behind_is_found_once() {
        let dir = TempDir::new();
        let (first, left) = Keeper::new(&dir.0);
        assert!(left.is_empty());
        let own = first.unsaved.clone().unwrap();
        let page = Unsaved { path: Some("a.R".into()), text: "x <- 1".into(), ..Default::default() };
        assert!(write(&own.join("7.json"), &page));
        // While the first one is open, its work is its own business.
        let (second, left) = Keeper::new(&dir.0);
        assert!(left.is_empty() && own.exists());
        // It disappears without a word.
        drop(first);
        let (third, left) = after(&dir.0);
        assert_eq!(left, [page]);
        assert!(!own.exists(), "it has moved");
        drop(second);
        // The third one crashes too, before it could do anything.
        drop(third);
        let (mut fourth, left) = after(&dir.0);
        assert_eq!(left.len(), 1);
        fourth.finish();
        assert_eq!(Keeper::new(&dir.0).1.len(), 0, "all is well");
    }

    #[test]
    fn each_project_has_its_own_desk() {
        let dir = TempDir::new();
        let (mut keeper, _) = Keeper::new(&dir.0);
        let desk = |folder: &str, file: &str| Desk { folder: folder.into(), files: vec![Place { path: file.into(), line: 3 }], ..Default::default() };
        keeper.remember(desk("/a", "1"));
        keeper.remember(desk("/b", "2"));
        keeper.remember(desk("/a", "3"));
        assert_eq!((keeper.latest(), keeper.desk("/b")), (Some(desk("/a", "3")), Some(desk("/b", "2"))));
        assert_eq!(keeper.desks().len(), 2);
        assert_eq!(keeper.desk("/c"), None);
    }
}
