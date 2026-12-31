//! All projects at once, wherever their plans live: what they are, how far they are, and all of their tasks on one board.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::NaiveDate;
use eframe::egui::Context;

use crate::app::{App, Event};
use crate::board::{self, Board, Item, Kind, State};
use crate::delivery::{self, Delivery};
use crate::explorer::name_of;
use crate::memory::same_path;
use crate::planning::set_state;
use crate::services::count_waiting;
use crate::source::{Service, Source};

const PAUSE: Duration = Duration::from_secs(2);
/// More than that in one column helps nobody, until they ask for it.
pub const FEW: usize = 40;

pub struct Overview {
    /// The page is on show in place of a document.
    pub shown: bool,
    /// All tasks in columns, instead of a list of projects.
    pub as_board: bool,
    /// Only the tasks of the user.
    pub mine: bool,
    pub search: String,
    pub focus: bool,
    /// How many cards a column shows.
    pub limit: usize,
    pub projects: Vec<Project>,
    /// The projects were read at least once.
    pub loaded: bool,
    /// The page was just opened, so it is time to ask the services for news.
    opened: bool,
    looking: bool,
    again: bool,
    /// Our own changes that are not in the files yet, and how many there have been.
    saving: usize,
    version: u64,
    /// The projects that the background looks at.
    watched: Arc<Mutex<Vec<String>>>,
}

impl Default for Overview {
    fn default() -> Self {
        Self {
            shown: false,
            as_board: false,
            mine: false,
            search: String::new(),
            focus: false,
            limit: FEW,
            projects: Vec::new(),
            loaded: false,
            opened: false,
            looking: false,
            again: false,
            saving: 0,
            version: 0,
            watched: Arc::default(),
        }
    }
}

#[derive(Clone)]
pub struct Project {
    pub root: String,
    pub board: Arc<Board>,
    /// Changes that a service does not know yet.
    pub waiting: usize,
    /// What was agreed for the app, as far as it is in here.
    pub delivery: Delivery,
}

impl Project {
    pub fn new(root: String, board: Board) -> Self {
        Self { waiting: count_waiting(&board), root, board: Arc::new(board), delivery: Delivery::default() }
    }

    pub fn name(&self) -> &str {
        name_of(&self.root)
    }

    /// The services that its plans come from, each of them once.
    pub fn services(&self) -> Vec<Service> {
        Service::ALL.into_iter().filter(|s| self.board.sources.iter().any(|o| o.service == *s)).collect()
    }

    /// The next day that matters, and what it is about. Milestones come first.
    pub fn next(&self) -> Option<(&Item, NaiveDate)> {
        let first = |kind: Kind| self.board.of(kind).filter(|i| i.due.is_some() && !self.board.is_done(i)).filter_map(|i| Some((i, i.due?))).min_by_key(|(_, due)| *due);
        first(Kind::Milestone).or_else(|| first(Kind::Task))
    }

    pub fn count(&self, state: State) -> usize {
        self.board.items.iter().filter(|i| i.kind == Kind::Task && i.state == state).count()
    }

    /// Whether its name or where its plans are fit the search.
    pub fn fits(&self, search: &str) -> bool {
        let here = |text: &str| text.to_lowercase().contains(search);
        search.is_empty() || here(self.name()) || self.board.sources.iter().any(|s| here(s.service.name()) || here(&s.name))
    }
}

/// Whether a task fits the search by itself.
pub fn task_fits(item: &Item, search: &str) -> bool {
    let here = |text: &str| text.to_lowercase().contains(search);
    here(&item.title) || here(&item.key) || item.who.as_deref().is_some_and(here)
}

/// Read the boards of all projects. Folders that are gone are left out.
fn load(roots: Vec<String>, old: &[Project]) -> Vec<Project> {
    let nothing = Board::default();
    let one = |root: &String| {
        let known = old.iter().find(|p| p.root == *root).map_or(&nothing, |p| &*p.board);
        Path::new(root).is_dir().then(|| Project { delivery: Delivery::load(root), ..Project::new(root.clone(), Board::load(root, known)) })
    };
    let mut out = Vec::new();
    // Some of them may be on a slow drive.
    for some in roots.chunks(8) {
        std::thread::scope(|scope| {
            let running: Vec<_> = some.iter().map(|r| scope.spawn(|| one(r))).collect();
            out.extend(running.into_iter().filter_map(|r| r.join().ok().flatten()));
        });
    }
    // Those with a plan come first.
    out.sort_by_key(|p| p.board.items.is_empty());
    out
}

impl App {
    pub fn show_overview(&mut self, ctx: &Context) {
        self.front();
        self.overview.shown = true;
        self.overview.focus = true;
        self.overview.opened = true;
        self.overview.limit = FEW;
        self.look_for_projects(ctx);
        self.look_at_projects(ctx);
    }

    /// Read the boards of all projects again.
    pub fn look_at_projects(&mut self, ctx: &Context) {
        if self.overview.looking {
            self.overview.again = true;
            return;
        }
        self.overview.looking = true;
        let (roots, old, version) = (self.known_projects(), self.overview.projects.clone(), self.overview.version);
        self.quietly(ctx, move || Event::Boards { projects: load(roots, &old), version });
    }

    pub fn finish_looking_at_projects(&mut self, ctx: &Context, projects: Vec<Project>, version: u64) {
        self.overview.looking = false;
        if self.overview.version != version || self.overview.saving > 0 {
            self.overview.again = false;
            return self.look_at_projects(ctx);
        }
        (self.overview.projects, self.overview.loaded) = (projects, true);
        if std::mem::take(&mut self.overview.again) {
            return self.look_at_projects(ctx);
        }
        if self.overview.shown || self.requests.shown {
            *self.overview.watched.lock().unwrap() = self.overview.projects.iter().map(|p| p.root.clone()).collect();
            if self.overview.shown && std::mem::take(&mut self.overview.opened) {
                self.update_plans(ctx, false);
            }
        }
    }

    pub fn hide_overview(&mut self) {
        self.overview.shown = false;
        self.overview.watched.lock().unwrap().clear();
    }

    /// Notice what agents and others change in any project, while the page is on show.
    pub fn watch_projects(&self, ctx: &Context) {
        let watched = self.overview.watched.clone();
        let mut seen = Vec::new();
        self.keep_looking(ctx, PAUSE, move || {
            let roots = watched.lock().unwrap().clone();
            let now: Vec<_> = roots.into_iter().map(|r| (board::versions(&r).unwrap_or_default(), delivery::version(&r), r)).collect();
            let changed = !now.is_empty() && !seen.is_empty() && seen != now;
            seen = now;
            changed.then_some(Event::BoardsTouched)
        });
    }

    /// Move a task on its own board. It goes below what is there.
    pub fn move_in(&mut self, ctx: &Context, root: &str, key: &str, state: State) {
        let me = self.my_name();
        let Some(project) = self.overview.projects.iter_mut().find(|p| p.root == root) else { return };
        let order = project.board.last(Kind::Task);
        let act = move |item: &mut Item| {
            set_state(item, state, &me);
            item.order = order;
        };
        let mut change = None;
        if let Some(item) = Arc::make_mut(&mut project.board).items.iter_mut().find(|i| i.key == key) {
            let before = item.clone();
            act(item);
            change = Some((before, item.clone()));
        }
        project.waiting = count_waiting(&project.board);
        if let Some((before, after)) = change {
            self.witness_item(root, &before, &after);
        }
        self.overview.version += 1;
        self.overview.saving += 1;
        let (root, key) = (root.to_owned(), key.to_owned());
        self.job(ctx, move || Event::Moved(board::change(&root, &key, |item| { act(item); Ok(()) }).map(drop)));
    }

    pub fn finish_moving(&mut self, ctx: &Context, result: Result<(), String>) {
        self.overview.saving -= 1;
        if let Err(e) = result {
            self.fail(ctx, format!("The board could not be changed: {e}"));
        }
        self.look_at_projects(ctx);
        self.look_at_board(ctx);
    }

    /// Go to a project's own board, and to one item on it.
    pub fn open_board_of(&mut self, ctx: &Context, root: String, key: Option<String>) {
        if self.local_root().is_some_and(|r| same_path(&r, &root)) {
            self.show_board(ctx);
            match key {
                Some(key) if self.planning.board.get(&key).is_some() => self.open_card(&key),
                key => self.planning.next_card = key,
            }
            return;
        }
        self.planning.next = true;
        self.planning.next_card = key;
        self.open_folder(ctx, root);
    }

    /// Plans that cannot be updated, because the user is not signed in there: the service, its address and how many projects.
    pub fn locked_plans(&self) -> Vec<(Service, String, usize)> {
        let mut out: Vec<(Service, String, usize)> = Vec::new();
        for project in &self.overview.projects {
            let mut counted: Vec<&Source> = Vec::new();
            for source in project.board.sources.iter().filter(|s| !self.is_signed_in(s.service, &s.server)) {
                if counted.iter().any(|c| c.service == source.service && c.server == source.server) {
                    continue;
                }
                counted.push(source);
                match out.iter_mut().find(|o| o.0 == source.service && o.1 == source.server) {
                    Some(known) => known.2 += 1,
                    None => out.push((source.service, source.server.clone(), 1)),
                }
            }
        }
        out
    }

    #[cfg(test)]
    pub fn overview_is_busy(&self) -> bool {
        self.overview.looking || self.overview.saving > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    #[test]
    fn projects_come_with_their_next_day_and_gone_folders_do_not_come_at_all() {
        let dir = TempDir::new();
        let root = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
        for name in ["Empty", "Flu Watch"] {
            std::fs::create_dir(dir.0.join(name)).unwrap();
        }
        let put = |number: usize, kind: Kind, state: State, due: Option<&str>, part_of: Option<&str>| {
            let item = Item { kind, state, title: format!("Item {number}"), due: due.map(|d| d.parse().unwrap()), part_of: part_of.map(str::to_owned), ..Default::default() };
            assert!(board::put(&root("Flu Watch"), &format!("FW-{number}"), &item).unwrap());
        };
        put(1, Kind::Milestone, State::ToDo, Some("2027-01-05"), None);
        put(2, Kind::Task, State::Done, None, Some("FW-1"));
        put(3, Kind::Task, State::ToDo, Some("2027-01-02"), None);
        let all = load(vec![root("Gone"), root("Empty"), root("Flu Watch")], &[]);
        assert_eq!(all.iter().map(Project::name).collect::<Vec<_>>(), ["Flu Watch", "Empty"]);
        // The milestone is reached, as its only task is done.
        assert_eq!(all[0].next().unwrap().0.key, "FW-3");
        put(4, Kind::Milestone, State::ToDo, Some("2027-02-01"), None);
        let all = load(vec![root("Flu Watch")], &all);
        assert_eq!(all[0].next().unwrap().0.key, "FW-4");
        assert!(all[0].fits("flu") && !all[0].fits("azure") && all[0].fits(""));
        assert!(task_fits(all[0].board.get("FW-3").unwrap(), "item 3") && !task_fits(all[0].board.get("FW-3").unwrap(), "ana"));
    }
}
