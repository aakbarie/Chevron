//! Connects Memory Alpha to the editor: when it learns, what agents get to see, and how notes are made.

use std::collections::VecDeque;
use std::sync::Arc;

use eframe::egui::Context;

use crate::agent::Entry;
use crate::app::{App, Dialog, Event};
use crate::memory::{self, Index, Map, Place, Source, Target, same_path};
use crate::machine::{Expect, Fault, Machine};
use crate::network::Network;
use crate::project::safe_name;
use crate::settings::Settings;

/// How long to wait before looking at every project again, in seconds.
const FRESH: f64 = 60.0;

/// A question for an agent that still needs its background.
pub struct Asked {
    task: u64,
    text: String,
    /// What to look for, if the text says more than that.
    about: Option<String>,
    /// How often its task had been stopped by then.
    stops: usize,
}

#[derive(Default)]
pub struct Memory {
    /// Its page is on show in place of a document.
    pub shown: bool,
    pub index: Arc<Index>,
    pub map: Arc<Map>,
    pub network: Arc<Network>,
    /// Show how projects and notes are linked, rather than which projects belong together.
    pub links: bool,
    /// Names that links can use.
    pub names: Vec<String>,
    pub query: String,
    pub found: Vec<Source>,
    /// The question that `found` answers.
    answered: Option<String>,
    searching: bool,
    learning: bool,
    /// What changed while it was learning: one folder, or everything.
    missed: Option<Option<String>>,
    learned: Option<f64>,
    /// Questions for agents, in order.
    asked: VecDeque<Asked>,
    gathering: bool,
    /// Notes that point at the page on show: its path, and their titles and paths.
    linked: Option<(String, Vec<(String, String)>)>,
    /// Put the keyboard in its search field.
    pub focus: bool,
}

impl Memory {
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.learning || self.searching || self.gathering
    }

    /// Whether `found` belongs to what is typed now.
    pub fn answered(&self) -> bool {
        self.answered.as_deref() == Some(&self.query)
    }
}

/// Which places agents may use, as a snapshot for work in the background.
pub fn open_places(settings: &Settings) -> impl Fn(&Place) -> bool + Send + 'static {
    let closed = settings.closed.clone();
    move |place| !closed.iter().any(|c| same_path(c, &place.path))
}

/// The file for a note with this name.
fn file_for(name: &str) -> String {
    let name = safe_name(name);
    format!("{}.md", if name.is_empty() { "Note" } else { &name })
}

/// A new note. The link to the project is what brings it back whenever an agent works there.
pub fn note_text(title: &str, project: Option<&str>, body: &str) -> String {
    let project = project.map_or(String::new(), |p| format!("Project: [[{p}]]\n\n"));
    let body = body.trim();
    format!("# {}\n\n{project}{body}{}", title.trim(), if body.is_empty() { "" } else { "\n" })
}

impl App {
    pub fn memory_is_on(&self) -> bool {
        self.settings.notes.is_some()
    }

    pub fn show_memory(&mut self, ctx: &Context) {
        self.front();
        self.memory.shown = true;
        self.memory.focus = self.memory_is_on();
        self.learn_if_stale(ctx);
    }

    /// The user agreed: remember projects from now on, and keep notes in this folder.
    pub fn turn_on_memory(&mut self, ctx: &Context, folder: String) {
        if let Err(e) = std::fs::create_dir_all(&folder) {
            return self.fail(ctx, format!("Could not create the folder for your notes: {e}"));
        }
        self.settings.notes = Some(folder);
        for path in self.settings.recent.clone().into_iter().rev() {
            self.settings.know(&path);
        }
        if let Some(root) = self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone()) {
            self.settings.know(&root);
        }
        self.save_settings(ctx);
        self.memory.focus = true;
        self.learn(ctx, None);
        self.look_for_projects(ctx);
    }

    /// Forget everything that was read. The notes stay where they are.
    pub fn turn_off_memory(&mut self, ctx: &Context) {
        if let Some(folder) = self.settings.notes.take() {
            self.notes_folder = folder;
        }
        self.memory = Memory { shown: true, learning: self.memory.learning, searching: self.memory.searching, gathering: self.memory.gathering, ..Default::default() };
        self.save_settings(ctx);
    }

    // ---- Learning

    /// Bring the index up to date, for one folder or for all of them.
    pub fn learn(&mut self, ctx: &Context, only: Option<String>) {
        let Some(notes) = self.settings.notes.clone() else { return };
        if self.memory.learning {
            let both = match self.memory.missed.take() {
                Some(earlier) if earlier != only => None,
                _ => only,
            };
            self.memory.missed = Some(both);
            return;
        }
        self.memory.learning = true;
        if only.is_none() {
            self.memory.learned = Some(ctx.input(|i| i.time));
        }
        let mut folders = vec![(notes, true)];
        // Waiting for a drive that is not there would hold up everything else.
        let there = |p: &&String| !(self.team.away && self.is_shared(p));
        folders.extend(self.settings.projects.iter().filter(there).map(|p| (p.clone(), false)));
        let (old, apart) = (self.memory.index.clone(), self.settings.closed.clone());
        self.quietly(ctx, move || {
            let index = Index::build(&folders, &apart, &old, only.as_deref());
            Event::Learned { map: Map::new(&index), network: Network::new(&index), index }
        });
    }

    pub fn learn_if_stale(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        if self.memory.learned.is_none_or(|t| now - t > FRESH) {
            self.learn(ctx, None);
        }
    }

    /// A file was saved here. Learn from it if it belongs to something known.
    pub fn noticed(&mut self, ctx: &Context, path: &str) {
        let inside = |folder: &String| Machine::Local.relative(folder, path).is_some();
        if self.local_root().as_ref().is_some_and(inside) {
            self.keep_files_listed(ctx);
            self.look_at_guide(ctx);
            self.look_at_chain(ctx);
        }
        if let Some(folder) = self.settings.notes.iter().chain(&self.settings.projects).filter(|f| inside(f)).max_by_key(|f| f.len()).cloned() {
            self.learn(ctx, Some(folder));
        }
    }

    pub fn finish_learning(&mut self, ctx: &Context, index: Index, map: Map, network: Network) {
        self.memory.learning = false;
        if !self.memory_is_on() {
            // It was turned off in the meantime.
            self.memory.missed = None;
            return self.gather_next(ctx);
        }
        self.memory.linked = None;
        self.memory.names = index.names();
        self.memory.index = Arc::new(index);
        self.memory.map = Arc::new(map);
        self.memory.network = Arc::new(network);
        // Ask again, as there may be a better answer now.
        self.memory.answered = None;
        if let Some(only) = self.memory.missed.take() {
            self.learn(ctx, only);
        }
        self.gather_next(ctx);
    }

    // ---- Projects

    pub fn add_projects(&mut self, ctx: &Context, folder: &str) {
        let found = memory::projects_in(folder);
        let added = found.iter().filter(|p| self.settings.know(p)).count();
        self.save_settings(ctx);
        self.learn(ctx, None);
        let text = match added {
            0 => "Memory Alpha knows these projects already".to_owned(),
            1 => "Added 1 project".to_owned(),
            n => format!("Added {n} projects"),
        };
        self.tell(ctx, text);
    }

    pub fn forget_project(&mut self, ctx: &Context, path: &str) {
        self.settings.projects.retain(|p| !same_path(p, path));
        // It stays closed to agents, also when it is opened again or lies inside another project.
        self.let_agents_use(ctx, path, false);
        self.learn(ctx, None);
    }

    pub fn may_agents_use(&self, path: &str) -> bool {
        !self.settings.closed.iter().any(|c| same_path(c, path))
    }

    pub fn let_agents_use(&mut self, ctx: &Context, path: &str, allowed: bool) {
        self.settings.closed.retain(|p| !same_path(p, path));
        if !allowed {
            self.settings.closed.push(path.to_owned());
        }
        self.save_settings(ctx);
    }

    /// The open project, wherever it is.
    pub fn toggle_agents_here(&mut self, ctx: &Context) {
        let Some(folder) = self.folder_here() else { return self.tell(ctx, "Open a folder first") };
        let (key, name) = (folder.key(), folder.name());
        let allowed = !self.may_agents_use(&key);
        self.let_agents_use(ctx, &key, allowed);
        self.tell(ctx, if allowed { format!("Agents may use {name} again") } else { format!("Agents get nothing from {name} any more") });
    }

    // ---- Searching

    /// Look for what is typed on the page, one search at a time.
    pub fn search_memory(&mut self, ctx: &Context) {
        if self.memory.searching || self.memory.answered() {
            return;
        }
        let query = self.memory.query.clone();
        if query.trim().is_empty() {
            self.memory.found.clear();
            self.memory.answered = Some(query);
            return;
        }
        self.memory.searching = true;
        let index = self.memory.index.clone();
        self.quietly(ctx, move || Event::Searched { found: index.search(&query, 30, |_| true), query });
    }

    pub fn finish_searching(&mut self, query: String, found: Vec<Source>) {
        self.memory.searching = false;
        self.memory.found = found;
        self.memory.answered = Some(query);
    }

    // ---- For agents

    /// Find what an agent should know, then pass the question on.
    pub fn gather(&mut self, ctx: &Context, task: u64, text: String, about: Option<String>) {
        let stops = self.agents.task(task).map_or(0, |t| t.stops);
        self.memory.asked.push_back(Asked { task, text, about, stops });
        self.gather_next(ctx);
    }

    /// One at a time, so that questions arrive in the order in which they were asked.
    fn gather_next(&mut self, ctx: &Context) {
        // Before it has read anything, it has nothing to say.
        let unread = self.memory.learning && self.memory.index.places.is_empty();
        while !self.memory.gathering && !(unread && self.memory_is_on()) {
            let Some(asked) = self.memory.asked.pop_front() else { return };
            let Some(task) = self.agents.task(asked.task).filter(|t| t.stops == asked.stops) else { continue };
            let root = task.root.clone();
            let mut known: Vec<String> = Vec::new();
            // The list of projects only has to be sent once.
            let mut first = true;
            for entry in &task.entries {
                if let Entry::Context { sources, projects } = entry {
                    known.extend(sources.iter().map(|s| s.path.clone()));
                    first &= *projects == 0;
                }
            }
            if !self.memory_is_on() || !self.settings.use_memory {
                self.pass_on(asked.task, asked.text, None);
                continue;
            }
            self.memory.gathering = true;
            let index = self.memory.index.clone();
            let allowed = open_places(&self.settings);
            self.quietly(ctx, move || {
                let mut sources = index.gather(asked.about.as_ref().unwrap_or(&asked.text), &root, &allowed);
                sources.retain(|s| !known.contains(&s.path));
                let named = |p: &Place| first && allowed(p);
                let projects = memory::others(&index, &root, named).len();
                let context = memory::brief(&index, &sources, &root, named);
                Event::Gathered { asked, sources, projects, context }
            });
        }
    }

    pub fn finish_gathering(&mut self, ctx: &Context, asked: Asked, sources: Vec<Source>, projects: usize, context: String) {
        self.memory.gathering = false;
        // It may have been stopped in the meantime.
        if let Some(task) = self.agents.task(asked.task).filter(|t| t.stops == asked.stops) {
            let mut names: Vec<String> = sources.iter().map(|s| format!("{}/{}", s.place, s.name)).collect();
            if projects > 0 {
                names.push("Names of other projects".into());
            }
            if !context.is_empty() {
                task.entries.push(Entry::Context { sources, projects });
            }
            self.pass_on(asked.task, asked.text, Some((names, context)).filter(|c| !c.1.is_empty()));
        }
        self.gather_next(ctx);
    }


    // ---- Notes

    /// Ask for a name, and maybe start with something worth keeping.
    pub fn offer_note(&mut self, ctx: &Context, name: String, body: String) {
        if self.memory_is_on() {
            self.dialog = Some(Dialog::Note { name, body });
        } else {
            self.show_memory(ctx);
        }
    }

    /// The name by which notes link to the open folder.
    pub fn project_name(&self) -> Option<String> {
        let root = &self.workspace.as_ref().filter(|w| w.machine.is_local())?.root;
        self.memory.index.places.iter().find(|p| !p.notes && same_path(&p.path, root)).map(|p| p.name.clone())
    }

    /// Where a note with this name goes: the file's name and its full path.
    pub fn note_place(&self, name: &str) -> Option<(String, String)> {
        let file = file_for(name);
        let path = Machine::Local.join(self.settings.notes.as_ref()?, &file);
        Some((file, path))
    }

    pub fn create_note(&mut self, ctx: &Context, name: String, body: String) {
        let Some((_, path)) = self.note_place(&name) else { return };
        let text = note_text(&name, self.project_name().as_deref(), &body);
        self.job(ctx, move || {
            let result = Machine::Local.write(&path, text.as_bytes(), &Expect::New).map(|_| path);
            Event::Noted { name, body, result }
        });
    }

    pub fn finish_note(&mut self, ctx: &Context, name: String, body: String, result: Result<String, Fault>) {
        match result {
            Ok(path) => {
                self.noticed(ctx, &path);
                self.refresh(ctx);
                // Ready to write on, below what is there.
                self.write_next = Some(path.clone());
                self.open_at(ctx, path, Some(usize::MAX));
            }
            Err(fault) => {
                let text = match fault {
                    Fault::Other(e) => format!("Could not create the note: {e}"),
                    _ => "There is a note with this name already".into(),
                };
                self.fail(ctx, text);
                // What was written must not be lost.
                self.dialog = Some(Dialog::Note { name, body });
            }
        }
    }

    /// Notes that point at a file: their titles and paths.
    pub fn linked_from(&mut self, path: &str) -> &[(String, String)] {
        if self.memory.linked.as_ref().is_none_or(|(p, _)| p != path) {
            self.memory.linked = Some((path.to_owned(), self.memory.index.linked_from(path)));
        }
        self.memory.linked.as_ref().map_or(&[], |(_, notes)| notes)
    }

    /// Go where a link leads. A note that does not exist yet can be started.
    pub fn follow(&mut self, ctx: &Context, link: &str) {
        if link.starts_with('#') {
            self.show_memory(ctx);
            self.memory.query = link.to_owned();
            return;
        }
        match self.memory.index.follow(link) {
            Some(Target::Note(path)) => self.open_at(ctx, path, None),
            Some(Target::Project(path)) => self.open_folder(ctx, path),
            None => self.offer_note(ctx, link.to_owned(), String::new()),
        }
    }

    pub fn follow_at_cursor(&mut self, ctx: &Context) {
        match self.active_doc().map(|doc| memory::link_at(&doc.text, doc.cursor.end)) {
            Some(Some(link)) => self.follow(ctx, &link),
            _ => self.tell(ctx, "There is no link at the cursor"),
        }
    }

    /// What to say after saving a note that has something personal in it.
    pub fn warning(&self, path: &str, text: &str) -> Option<String> {
        Machine::Local.relative(self.settings.notes.as_ref()?, path)?;
        let (line, what) = self.flow.warning(text)?;
        Some(format!("Line {} has what looks like {}. Agents won't see it, but consider taking it out.", line + 1, what.name()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_get_safe_names_and_a_link_to_their_project() {
        for (name, file) in [("Plan", "Plan.md"), ("a/b", "a-b.md"), ("..", "Note.md")] {
            assert_eq!(file_for(name), file);
        }
        assert_eq!(note_text("Plan ", Some("weather"), " Use one table.\n"), "# Plan\n\nProject: [[weather]]\n\nUse one table.\n");
        assert_eq!(note_text("Plan", None, ""), "# Plan\n\n");
    }
}
