//! Breakpoints, and code that is paused at one.
//!
//! The scripts in `assets/run` do the pausing. This decides where, moves breakpoints along while somebody types,
//! and shows the line where the code waits.

use eframe::egui::Context;
use serde::{Deserialize, Serialize};

use crate::app::{App, Dialog, Purpose};
use crate::document::Document;
use crate::machine::Machine;
use crate::memory::same_path;
use crate::session::{Code, Language, Mark, Scope, Session, Step, Why};
use crate::chunks;

/// A line where the code should pause.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Breakpoint {
    /// Counted from 0.
    pub line: usize,
    /// Only pause when this is true. Empty for always.
    pub condition: String,
}

/// The breakpoints of one file.
#[derive(Clone, Debug, Default)]
pub struct Marked {
    /// The server that it is on.
    pub host: Option<String>,
    pub path: String,
    pub points: Vec<Breakpoint>,
    /// The document and its version that the lines are about, and its text.
    seen: Option<(u64, u64)>,
    text: String,
}

impl Marked {
    pub fn new(host: Option<String>, path: String, points: Vec<Breakpoint>) -> Self {
        Self { host, path, points, ..Default::default() }
    }

    fn is(&self, host: Option<&str>, path: &str) -> bool {
        self.host.as_deref() == host && same_path(&self.path, path)
    }
}

#[derive(Default)]
pub struct Debugging {
    pub files: Vec<Marked>,
    /// A file that is about to go step by step, and pauses at its first line.
    entry: Option<String>,
    /// How often each language has paused, as far as the window has shown it.
    seen: Vec<(Language, u64)>,
}

impl Debugging {
    /// Breakpoints from the last time that this project was open.
    pub fn bring_back(&mut self, all: Vec<(String, Vec<Breakpoint>)>) {
        for (path, points) in all {
            if !self.files.iter().any(|f| f.is(None, &path)) {
                self.files.push(Marked::new(None, path, points));
            }
        }
    }
}

/// The breakpoint that a condition is written for.
#[derive(Clone)]
pub struct Condition {
    pub language: Language,
    host: Option<String>,
    path: String,
    pub line: usize,
    pub text: String,
}

/// Where a line went when the text around it changed. `None` if it is gone.
fn moved(before: &[&str], after: &[&str], line: usize) -> Option<usize> {
    let most = before.len().min(after.len());
    let head = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let tail = before.iter().rev().zip(after.iter().rev()).take(most - head.min(most)).take_while(|(a, b)| a == b).count();
    match line {
        _ if line < head => Some(line),
        _ if line >= before.len() - tail => Some(line + after.len() - before.len()),
        // Somewhere in what was changed.
        _ => (after.len() - tail).checked_sub(1).filter(|last| *last >= head).map(|last| line.min(last)),
    }
}

impl App {
    /// The breakpoints of a document.
    pub fn breakpoints(&self, doc: &Document) -> &[Breakpoint] {
        let Some(path) = &doc.path else { return &[] };
        self.debugging.files.iter().find(|f| f.is(doc.machine.host(), path)).map_or(&[], |f| &f.points)
    }

    /// The line of a document where code is paused, and whether that is where it goes on.
    pub fn paused_line(&self, doc: &Document) -> Option<(usize, bool)> {
        let path = doc.path.as_ref()?;
        self.sessions.iter().filter(|s| s.host() == doc.machine.host()).find_map(|session| {
            let paused = session.paused.as_ref()?;
            // The chosen function first, then the others.
            let chosen = paused.frames.get(paused.chosen).filter(|f| same_path(&f.path, path)).map(|f| (f.line, paused.chosen == 0));
            chosen.or_else(|| paused.frames.iter().enumerate().find(|(_, f)| same_path(&f.path, path)).map(|(i, f)| (f.line, i == 0)))
        })
    }

    pub fn toggle_breakpoint(&mut self, ctx: &Context, id: u64, line: usize) {
        let Some(doc) = self.docs.iter().find(|d| d.id == id) else { return };
        let Some(path) = doc.path.clone().filter(|_| Language::of(&doc.extension()).is_some()) else {
            return self.tell(ctx, "Breakpoints work in R and Python files");
        };
        let host = doc.machine.host().map(str::to_owned);
        let files = &mut self.debugging.files;
        let at = files.iter().position(|f| f.is(host.as_deref(), &path)).unwrap_or_else(|| {
            files.push(Marked { seen: Some((doc.id, doc.version)), text: doc.text.clone(), ..Marked::new(host, path, Vec::new()) });
            files.len() - 1
        });
        let points = &mut files[at].points;
        match points.iter().position(|p| p.line == line) {
            Some(old) => _ = points.remove(old),
            None => {
                points.push(Breakpoint { line, condition: String::new() });
                points.sort_by_key(|p| p.line);
            }
        }
        files.retain(|f| !f.points.is_empty());
        self.tell_breakpoints();
    }

    /// Ask when to pause at a breakpoint.
    pub fn offer_condition(&mut self, id: u64, line: usize) {
        let Some(doc) = self.docs.iter().find(|d| d.id == id) else { return };
        let (Some(path), Some(language)) = (doc.path.clone(), Language::of(&doc.extension())) else { return };
        let text = self.breakpoints(doc).iter().find(|p| p.line == line).map_or(String::new(), |p| p.condition.clone());
        self.dialog = Some(Dialog::Condition(Condition { language, host: doc.machine.host().map(str::to_owned), path, line, text }));
    }

    pub fn set_condition(&mut self, to: Condition) {
        let file = self.debugging.files.iter_mut().find(|f| f.is(to.host.as_deref(), &to.path));
        if let Some(point) = file.and_then(|f| f.points.iter_mut().find(|p| p.line == to.line)) {
            point.condition = to.text.trim().to_owned();
        }
        self.tell_breakpoints();
        if let Some(id) = self.active {
            self.activate(id);
        }
    }

    /// Those of the open project, or of the open files if there is none.
    pub fn breakpoints_here(&self) -> Vec<(String, Vec<Breakpoint>)> {
        let root = self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.as_str());
        let here = |f: &&Marked| f.host.is_none() && root.map_or(self.docs.iter().any(|d| d.path.as_ref().is_some_and(|p| f.is(d.machine.host(), p))), |root| Machine::Local.relative(root, &f.path).is_some());
        self.debugging.files.iter().filter(here).map(|f| (f.path.clone(), f.points.clone())).collect()
    }

    /// A click beside the text does not take the keyboard away from it.
    pub fn keep_typing(&mut self) {
        if let Some(doc) = self.active_doc() {
            doc.focus = true;
        }
    }

    pub fn clear_breakpoints(&mut self) {
        self.debugging.files.clear();
        self.tell_breakpoints();
    }

    /// Let every session know where to pause.
    pub fn tell_breakpoints(&mut self) {
        for session in &mut self.sessions {
            session.mark(marks(&self.debugging.files, session));
        }
    }

    /// Breakpoints stay with their lines while the text around them changes.
    pub fn follow_breakpoints(&mut self) {
        for file in &mut self.debugging.files {
            let same = |d: &&Document| file.seen.is_some_and(|s| s.0 == d.id) || d.path.as_ref().is_some_and(|p| file.is(d.machine.host(), p));
            let Some(doc) = self.docs.iter().find(same) else {
                file.seen = None;
                file.text.clear();
                continue;
            };
            let now = (doc.id, doc.version);
            if file.seen == Some(now) {
                continue;
            }
            let after: Vec<&str> = doc.text.split('\n').collect();
            if file.seen.is_some_and(|s| s.0 == doc.id) {
                let before: Vec<&str> = file.text.split('\n').collect();
                file.points = std::mem::take(&mut file.points)
                    .into_iter()
                    .filter_map(|p| Some(Breakpoint { line: moved(&before, &after, p.line)?, ..p }))
                    .collect();
                file.points.dedup_by_key(|p| p.line);
            } else {
                // It has just been opened, and may have become shorter since.
                file.points.retain(|p| p.line < after.len());
            }
            file.text.clone_from(&doc.text);
            file.seen = Some(now);
            if let Some(path) = &doc.path {
                file.path.clone_from(path);
            }
        }
        self.debugging.files.retain(|f| !f.points.is_empty());
    }

    // ---- Going through the code

    /// The session that is paused.
    pub fn paused(&self) -> Option<&Session> {
        self.sessions.iter().find(|s| s.paused.is_some())
    }

    /// Run the page and pause at its breakpoints, or let code that is paused go on.
    pub fn debug_or_continue(&mut self, ctx: &Context) {
        if self.paused().is_some() { self.step(ctx, Step::Continue) } else { self.debug_file(ctx, false) }
    }

    /// Go one step further. If nothing is paused, start with the first line of the page.
    pub fn step(&mut self, ctx: &Context, step: Step) {
        let Some(session) = self.sessions.iter_mut().find(|s| s.paused.is_some()) else {
            if step != Step::Continue && step != Step::Out && !self.code_is_running() {
                self.debug_file(ctx, true);
            }
            return;
        };
        if session.waits() {
            session.go(step);
        }
    }

    /// `entry` pauses at the first line as well.
    fn debug_file(&mut self, ctx: &Context, entry: bool) {
        let Some((language, doc)) = self.page(ctx) else { return };
        if chunks::is_report(&doc.extension()) {
            return self.tell(ctx, "Reports can't be debugged. Put the code into an R or Python file, and debug that");
        }
        let (text, file) = (doc.text.clone(), doc.path.clone().unwrap_or_default());
        if self.session(language).is_some_and(|s| s.busy()) {
            return self.tell(ctx, format!("{} is still busy. Stop that first", language.name()));
        }
        self.debugging.entry = entry.then(|| file.clone());
        self.run_code(ctx, language, Code { text, file, line: 0, scope: Scope::Debug });
    }

    /// Show the variables of another function that is underway, and where it is.
    pub fn choose_frame(&mut self, ctx: &Context, language: Language, frame: usize) {
        if let Some(session) = self.session(language) {
            session.choose(frame);
        }
        self.show_paused(ctx, language, false);
    }

    /// Notice that code has paused, and show where.
    pub fn follow_debugging(&mut self, ctx: &Context) {
        self.follow_breakpoints();
        let news: Vec<(Language, u64)> = self.sessions.iter().map(|s| (s.language, s.pauses)).collect();
        for (language, pauses) in &news {
            let before = self.debugging.seen.iter().find(|(l, _)| l == language).map_or(0, |(_, n)| *n);
            if *pauses <= before {
                continue;
            }
            // The first line was only for once.
            if self.debugging.entry.take().is_some() {
                self.tell_breakpoints();
            }
            let step = self.session(*language).and_then(|s| s.paused.as_ref()).is_some_and(|p| p.why == Why::Step);
            (self.results.shown, self.results.language, self.results.terminal) = (true, Some(*language), None);
            // Whoever watches a table while the code goes on wants to keep it in sight.
            if !(step && self.table.is_some()) {
                self.show_paused(ctx, *language, step);
            }
        }
        self.debugging.seen = news;
    }

    fn show_paused(&mut self, ctx: &Context, language: Language, gentle: bool) {
        let Some(session) = self.session(language) else { return };
        let machine = session.remote.clone().map_or(Machine::Local, Machine::Ssh);
        let Some(place) = session.paused.as_ref().and_then(|p| p.frames.get(p.chosen)).cloned() else { return };
        // The prompt keeps the keyboard, to go on asking there.
        let typing = ctx.memory(|m| m.has_focus(crate::results::prompt_id()));
        let open = self.docs.iter().find(|d| d.machine.same(&machine) && d.path.as_ref().is_some_and(|p| same_path(p, &place.path)));
        let was_active = open.is_some_and(|d| Some(d.id) == self.active) && self.page_shown();
        let path = open.and_then(|d| d.path.clone()).unwrap_or(place.path);
        self.arrive = Some((path.clone(), place.line, 0..0));
        self.read(ctx, machine, path, Purpose::Open);
        if let Some(doc) = self.active_doc().filter(|_| was_active) {
            doc.gentle = gentle;
            doc.focus &= !typing;
        }
    }

    /// The breakpoints for a session, with the first line of a file that is about to go step by step.
    pub fn marks_for(&self, session: &Session) -> Vec<Mark> {
        let mut all = marks(&self.debugging.files, session);
        if let Some(path) = &self.debugging.entry {
            all.push(Mark { path: path.clone(), line: 0, condition: String::new() });
        }
        all
    }
}

fn marks(files: &[Marked], session: &Session) -> Vec<Mark> {
    let here = files.iter().filter(|f| f.host.as_deref() == session.host() && f.path.rsplit_once('.').is_some_and(|(_, e)| Language::of(&e.to_lowercase()) == Some(session.language)));
    here.flat_map(|f| f.points.iter().map(|p| Mark { path: f.path.clone(), line: p.line, condition: p.condition.clone() })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_found_again_after_edits() {
        let before = ["a", "b", "c", "d"];
        let at = |after: &[&str]| (0..4).map(|line| moved(&before, after, line)).collect::<Vec<_>>();
        assert_eq!(at(&before), [Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(at(&["a", "new", "b", "c", "d"]), [Some(0), Some(2), Some(3), Some(4)], "a line above");
        assert_eq!(at(&["a", "b changed", "c", "d"]), [Some(0), Some(1), Some(2), Some(3)], "the line itself");
        assert_eq!(at(&["a", "d"]), [Some(0), None, None, Some(1)], "lines are gone");
        assert_eq!(at(&["a", "b", "half", "of c", "d"]), [Some(0), Some(1), Some(2), Some(4)], "a line in two");
        assert_eq!(at(&[""]), [Some(0), Some(0), Some(0), Some(0)]);
        assert_eq!(moved(&["a", "a", "a"], &["a", "a"], 2), None);
        assert_eq!(moved(&["a", "a"], &["a", "a", "a"], 1), Some(1), "which of them is new cannot be known");
    }
}
