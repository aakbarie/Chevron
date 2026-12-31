//! Connects Git to the editor: copies a project from GitHub, and shows, commits and exchanges changes.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use dataflow::Answer;
use eframe::egui::Context;

use crate::agent::{Line, Verdict};
use crate::app::{App, Dialog, Event};
use crate::board::{self, Board, Item};
use crate::explorer::name_of;
use crate::folder::Folder;
use crate::git::{self, Git, Look, Outgoing, Progress, Repository, State, Status};
use crate::hub::over_ssh;
use crate::memory::same_path;
use crate::project::{Draft, Kind};
use crate::ssh::NOT_NOW;
use crate::team::together;

/// The usual place, unless the user has copied something from elsewhere before.
pub const GITHUB: &str = "github.com";

#[derive(Default)]
pub struct Repo {
    /// The page is on show in place of a document.
    pub shown: bool,
    /// The project that everything here is about, and where that is.
    pub root: String,
    pub folder: Folder,
    pub look: Option<Result<Look, String>>,
    pub message: String,
    /// What the user decided about single files.
    pub ticks: HashMap<String, bool>,
    /// The file or commit whose details are on show.
    pub open: Option<(String, Option<Details>)>,
    pub running: Option<(&'static str, Arc<Progress>)>,
    /// The message and the files of the commit that is underway.
    pub doing: Option<(String, Vec<String>)>,
    pub trouble: Option<String>,
    /// The name and address for commits, while Git does not know them.
    pub who: Option<(String, String)>,
    pub copying: Option<Copying>,
    /// `None` until it was looked for.
    pub git: Option<Option<Git>>,
    /// The message that was made up last.
    suggested: String,
    publishing: Option<String>,
    looking: bool,
    again: bool,
}

#[derive(Clone)]
pub enum Details {
    Lines(Vec<Line>),
    Text(String),
}

/// A repository on its way to this computer.
pub struct Copying {
    pub from: Repository,
    pub progress: Arc<Progress>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Begin,
    Introduce,
    Commit,
    Pull,
    Push,
    Switch,
    LeaveMerge,
}

pub enum Happened {
    Looked { root: String, result: Result<Look, String> },
    Opened { root: String, what: String, details: Details },
    /// Something is done, and what to say about it. Or it is not, and why. `commit` is where the project is then.
    Did { root: String, act: Act, commit: Option<String>, result: Result<String, String> },
    Ready { root: String, result: Result<Outgoing, String> },
    /// The project has a place on a server now, and this is what would go there.
    Connected { root: String, result: Result<(Look, Outgoing), String> },
    Copied { draft: Draft, result: Result<String, String> },
}

impl App {
    /// The installed Git, if there is one. Looking for it does not start it.
    pub fn git(&mut self) -> Option<Git> {
        self.repo.git.get_or_insert_with(Git::find).clone()
    }

    /// The Git for the open project. If that is on a server, it is the one that is installed there.
    pub fn git_there(&mut self) -> Option<Git> {
        let here = self.git();
        match self.repo.folder.remote() {
            // Only tests tell it more than that.
            Some(remote) => Some(Git::on(remote.clone(), here.map(|g| g.env).unwrap_or_default())),
            None => here,
        }
    }

    pub fn show_git(&mut self, ctx: &Context) {
        if self.workspace.is_none() {
            return self.tell(ctx, "Open a project first. Its history comes with it.");
        }
        self.front();
        self.repo.shown = true;
        self.look_at_git(ctx);
    }

    /// Ask Git how things are. That only happens while its page is on show.
    pub fn look_at_git(&mut self, ctx: &Context) {
        let folder = self.folder_here().unwrap_or_default();
        let root = folder.key();
        if self.repo.root != root {
            self.repo = Repo { shown: self.repo.shown, root: root.clone(), folder, git: self.repo.git.take(), copying: self.repo.copying.take(), ..Default::default() };
        }
        if root.is_empty() || !self.repo.shown {
            return;
        }
        if self.repo.looking {
            self.repo.again = true;
            return;
        }
        let Some(git) = self.git_there() else {
            self.repo.look = Some(Err(MISSING.into()));
            return;
        };
        self.repo.looking = true;
        // Only the first look may ask for a password.
        let git = if matches!(self.repo.look, Some(Ok(_))) { git.quietly() } else { git };
        let (flow, trusted, place) = (self.flow.clone(), self.settings.trusted.clone(), self.repo.folder.root.clone());
        self.quietly(ctx, move || Event::Git(Happened::Looked { result: git.look(&place, &flow, &trusted), root }));
    }

    pub fn status(&self) -> Option<&Status> {
        match &self.repo.look {
            Some(Ok(Look::Here(status))) => Some(status),
            _ => None,
        }
    }

    pub fn git_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Looked { root, result } => {
                self.repo.looking = false;
                if std::mem::take(&mut self.repo.again) || self.repo.root != root {
                    self.look_at_git(ctx);
                }
                if self.repo.root != root {
                    return;
                }
                if result.as_ref().is_err_and(|e| e == NOT_NOW) && matches!(self.repo.look, Some(Ok(_))) {
                    // What was there before stays on show. The next look comes with the connection.
                    return;
                }
                self.repo.look = Some(result);
                self.suggest();
                // What is open may look different now.
                if let Some((what, _)) = self.repo.open.clone() {
                    self.open_details(ctx, &what);
                }
            }
            Happened::Opened { root, what, details } => {
                if self.repo.root == root
                    && let Some(open) = self.repo.open.as_mut().filter(|o| o.0 == what)
                {
                    open.1 = Some(details);
                }
            }
            Happened::Did { root, act, commit: _, result } => self.git_did(ctx, &root, act, result),
            Happened::Connected { root, result } => {
                if self.repo.root != root {
                    return;
                }
                match result {
                    Ok((look, outgoing)) => {
                        self.repo.look = Some(Ok(look));
                        self.git_happened(ctx, Happened::Ready { root, result: Ok(outgoing) });
                    }
                    Err(e) => self.git_did(ctx, &root, Act::Push, Err(e)),
                }
            }
            Happened::Ready { root, result } => {
                if self.repo.root != root {
                    return;
                }
                self.repo.running = None;
                match result {
                    // A key that Chevron keeps never goes, so there is nothing to ask.
                    Ok(outgoing) if !outgoing.keys.is_empty() || outgoing.data.is_empty() && outgoing.warnings.is_empty() => self.send_commits(ctx, &outgoing, false),
                    Ok(outgoing) => self.dialog = Some(Dialog::Push(Box::new(outgoing))),
                    Err(e) => self.repo.trouble = Some(e),
                }
            }
            Happened::Copied { draft, result } => self.finish_copy(ctx, draft, result),
        }
    }

    fn git_did(&mut self, ctx: &Context, root: &str, act: Act, result: Result<String, String>) {
        if self.repo.root != root {
            // The user is somewhere else by now, but still wants to know.
            return match result {
                Ok(text) => self.tell(ctx, format!("{}: {text}", name_of(root))),
                Err(e) => self.fail(ctx, format!("{}: {e}", name_of(root))),
            };
        }
        self.repo.running = None;
        let publishing = self.repo.publishing.take();
        match result {
            Ok(text) => {
                match act {
                    Act::Commit => {
                        self.repo.message.clear();
                        self.repo.suggested.clear();
                        self.repo.ticks.clear();
                    }
                    Act::Introduce => {
                        self.repo.who = None;
                        return self.commit(ctx);
                    }
                    _ => {}
                }
                if !text.is_empty() {
                    self.tell(ctx, text);
                }
            }
            Err(e) if act == Act::Commit && e == git::WHO => {
                self.repo.who = Some((self.my_name(), String::new()));
            }
            Err(e) if e == git::STOPPED => self.tell(ctx, STOPPED),
            Err(e) => {
                if let Some(address) = publishing {
                    // The address was wrong or the repository is not empty, so it is asked for again.
                    self.dialog = Some(Dialog::Publish { address, trouble: Some(e) });
                } else {
                    self.repo.trouble = Some(e);
                }
            }
        }
        // Files may have come, gone or changed, and so may the board.
        self.check_files(ctx);
        self.look_at_board(ctx);
    }

    /// Name the tasks on the board that the changes belong to, as long as the user has not written anything.
    fn suggest(&mut self) {
        let Some(status) = self.status() else { return };
        let mut titles: Vec<String> = Vec::new();
        for task in self.agents.tasks.iter().filter(|t| t.card.is_some() && same_path(&t.root, &self.repo.root)) {
            let done = |c: &crate::agent::Change| c.verdict == Verdict::Accepted && status.files.iter().any(|f| f.name == c.name);
            if task.changes.iter().any(done) && !titles.contains(&task.title) {
                titles.push(task.title.clone());
            }
        }
        let text = titles.join("\n");
        if self.repo.message == self.repo.suggested {
            self.repo.message = text.clone();
        }
        self.repo.suggested = text;
    }

    /// Whether a file will be in the next commit.
    pub fn is_ticked(&self, file: &git::Changed) -> bool {
        file.answer != Answer::Never && self.repo.ticks.get(&file.name).copied().unwrap_or(file.answer == Answer::Yes && file.warning.is_none())
    }

    pub fn open_details(&mut self, ctx: &Context, what: &str) {
        let (Some(git), Some(status)) = (self.git_there(), self.status()) else { return };
        let (root, top, file) = (self.repo.root.clone(), status.top.clone(), status.files.iter().find(|f| f.name == what).cloned());
        if file.is_none() && !status.commits.iter().any(|c| c.id == what) {
            self.repo.open = None;
            return;
        }
        let known = self.repo.open.take().filter(|o| o.0 == what).and_then(|o| o.1);
        self.repo.open = Some((what.to_owned(), known));
        let what = what.to_owned();
        self.quietly(ctx, move || {
            let details = match file {
                Some(file) => git.compare(&top, &file).map_or_else(Details::Text, Details::Lines),
                None => Details::Text(git.describe(&top, &what).unwrap_or_else(|e| e)),
            };
            Event::Git(Happened::Opened { root, what, details })
        });
    }

    // ---- Things that the user starts

    fn git_job(&mut self, ctx: &Context, label: &'static str, act: Act, work: impl FnOnce(Git, String, &Progress) -> Result<String, String> + Send + 'static) {
        let Some(git) = self.git_there().filter(|_| self.repo.running.is_none()) else { return };
        let git = self.on_its_way(ctx, git);
        let progress = Arc::new(Progress::default());
        self.repo.running = Some((label, progress.clone()));
        self.repo.trouble = None;
        let (root, place) = (self.repo.root.clone(), self.repo.folder.root.clone());
        self.job(ctx, move || {
            let after = Clone::clone(&git);
            let result = work(git, place.clone(), &progress);
            Event::Git(Happened::Did { commit: after.head(&place), root, act, result })
        });
    }

    /// Git only knows what is on the disk.
    fn all_saved(&mut self) -> bool {
        let Some(top) = self.status().map(|s| s.top.clone()) else { return true };
        // Git may write the way to the same folder differently.
        let folder = &self.repo.folder;
        let inside = |d: &&crate::document::Document| d.dirty && d.machine.same(&folder.machine) && d.path.as_ref().is_some_and(|p| [&top, &folder.root].iter().any(|r| d.machine.relative(r, p).is_some()));
        let names: Vec<String> = self.all_docs().filter(inside).map(|d| d.title()).collect();
        if !names.is_empty() {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            self.repo.trouble = Some(format!("Save {} first.", together(&names)));
        }
        names.is_empty()
    }

    pub fn begin_history(&mut self, ctx: &Context) {
        self.git_job(ctx, "Starting…", Act::Begin, |git, root, _| git.begin(&root).map(|()| "This project has a history now".into()));
    }

    pub fn trust(&mut self, ctx: &Context, mark: String) {
        self.settings.trusted.push(mark);
        self.save_settings(ctx);
        self.look_at_git(ctx);
    }

    pub fn commit(&mut self, ctx: &Context) {
        if !self.all_saved() {
            return;
        }
        let Some(status) = self.status().cloned() else { return };
        let names: Vec<String> = status.files.iter().filter(|f| self.is_ticked(f)).map(|f| f.name.clone()).collect();
        let message = self.repo.message.trim().to_owned();
        if message.is_empty() || names.is_empty() && !status.merging {
            return;
        }
        let said = if status.merging { "Both versions are together now".to_owned() } else { format!("Committed {}", crate::memory_view::plural(names.len(), "file")) };
        self.repo.doing = Some((message.clone(), names.clone()));
        self.git_job(ctx, "Committing…", Act::Commit, move |git, _, _| git.commit(&status, &names, &message).map(|()| said));
    }

    pub fn introduce(&mut self, ctx: &Context) {
        let Some((name, email)) = self.repo.who.clone() else { return };
        self.git_job(ctx, "Committing…", Act::Introduce, move |git, root, _| git.introduce(&root, name.trim(), email.trim()).map(|()| String::new()));
    }

    pub fn pull(&mut self, ctx: &Context) {
        if !self.all_saved() {
            return;
        }
        let Some(status) = self.status().cloned() else { return };
        self.git_job(ctx, "Pulling…", Act::Pull, move |git, _, progress| {
            let clean = git.pull(&status, progress)?;
            Ok(if clean { "You have everything that is on the server".into() } else { "You and someone else changed the same lines".into() })
        });
    }

    /// Look at what a push would send. It only goes on by itself if there is nothing to ask.
    pub fn push(&mut self, ctx: &Context) {
        let (Some(git), Some(status)) = (self.git_there().filter(|_| self.repo.running.is_none()), self.status().cloned()) else { return };
        self.repo.trouble = None;
        self.repo.running = Some(("Looking at what will be sent…", Arc::default()));
        let (root, flow) = (self.repo.root.clone(), self.flow.clone());
        self.job(ctx, move || Event::Git(Happened::Ready { result: git.outgoing(&status, &flow), root }));
    }

    pub fn send_commits(&mut self, ctx: &Context, outgoing: &Outgoing, chosen: bool) {
        let Some(status) = self.status().cloned() else { return };
        let to = status.to();
        let cleared = match outgoing.clear(&self.flow, &to, name_of(&self.repo.root), chosen) {
            Ok(cleared) => cleared,
            Err(why) => {
                self.repo.publishing = None;
                self.repo.trouble = Some(format!("{why} Nothing was pushed."));
                return;
            }
        };
        let publishing = self.repo.publishing.is_some();
        self.git_job(ctx, "Pushing…", Act::Push, move |git, _, progress| {
            let result = git.push(&status, &to, cleared, progress);
            if result.is_err() && publishing {
                _ = git.disconnect(&status.top);
            }
            result.map(|()| format!("Everything is on {}", to.name))
        });
    }

    /// Connect the project to an empty repository, and push to it.
    pub fn publish(&mut self, ctx: &Context, address: String) {
        let repository = match Repository::parse(&address, &self.usual_host()) {
            Ok(repository) => repository,
            Err(e) => return self.dialog = Some(Dialog::Publish { address, trouble: Some(e) }),
        };
        let repository = over_ssh(&self.settings.hubs, &repository).unwrap_or(repository);
        let (Some(git), Some(status)) = (self.git_there().filter(|_| self.repo.running.is_none()), self.status().cloned()) else { return };
        self.repo.trouble = None;
        self.repo.publishing = Some(address);
        self.repo.running = Some(("Looking at what will be sent…", Arc::default()));
        self.use_host(ctx, &repository);
        let (root, flow, trusted) = (self.repo.root.clone(), self.flow.clone(), self.settings.trusted.clone());
        let place = self.repo.folder.root.clone();
        self.job(ctx, move || {
            let connected = || {
                git.connect(&status.top, &repository)?;
                let look = git.look(&place, &flow, &trusted)?;
                let Look::Here(now) = &look else { return Err("The project has changed. Try again.".into()) };
                let outgoing = git.outgoing(now, &flow)?;
                Ok((look, outgoing))
            };
            Event::Git(Happened::Connected { result: connected(), root })
        });
    }

    pub fn switch_branch(&mut self, ctx: &Context, name: String, new: bool) {
        if !self.all_saved() {
            return;
        }
        let Some(top) = self.status().map(|s| s.top.clone()) else { return };
        self.git_job(ctx, "Switching…", Act::Switch, move |git, _, _| git.switch(&top, &name, new).map(|()| format!("You are on {name} now")));
    }

    pub fn leave_merge(&mut self, ctx: &Context) {
        let Some(top) = self.status().map(|s| s.top.clone()) else { return };
        self.git_job(ctx, "Going back…", Act::LeaveMerge, move |git, _, _| git.leave_merge(&top).map(|()| "It is as it was before you pulled".into()));
    }

    pub fn stop_git(&mut self) {
        for progress in self.repo.running.iter().map(|r| &r.1).chain(self.repo.copying.iter().map(|c| &c.progress)) {
            progress.stop.store(true, Ordering::Relaxed);
        }
    }

    // ---- A project from GitHub

    /// Where `owner/name` is without a server in front.
    pub fn usual_host(&self) -> String {
        self.settings.github.clone().unwrap_or_else(|| GITHUB.into())
    }

    fn use_host(&mut self, ctx: &Context, repository: &Repository) {
        if self.usual_host() != repository.host {
            self.settings.github = Some(repository.host.clone());
            self.save_settings(ctx);
        }
    }

    pub fn copy_repository(&mut self, ctx: &Context, draft: Draft) {
        let (Ok(from), Some(git)) = (Repository::parse(&draft.address, &self.usual_host()), self.git()) else { return };
        let git = self.on_its_way(ctx, git);
        let from = over_ssh(&self.settings.hubs, &from).unwrap_or(from);
        self.copy_from(ctx, git, draft, from);
    }

    pub fn copy_from(&mut self, ctx: &Context, git: Git, draft: Draft, from: Repository) {
        if self.repo.copying.is_some() {
            return self.tell(ctx, "Another project is still on its way.");
        }
        let progress = Arc::new(Progress::default());
        let folder = Path::new(&self.home_of(&draft)).join(draft.folder_name());
        let address = from.address.clone();
        self.repo.copying = Some(Copying { from, progress: progress.clone() });
        self.dialog = Some(Dialog::Copying);
        self.job(ctx, move || {
            let result = git.clone(&address, &folder, &progress).and_then(|()| {
                let root = folder.to_string_lossy().into_owned();
                first_milestone(&root, &draft)?;
                Ok(root)
            });
            Event::Git(Happened::Copied { draft, result })
        });
    }

    fn finish_copy(&mut self, ctx: &Context, mut draft: Draft, result: Result<String, String>) {
        let copying = self.repo.copying.take();
        if matches!(self.dialog, Some(Dialog::Copying)) {
            self.dialog = None;
        }
        match result {
            Ok(path) => {
                if let Some(copying) = copying {
                    self.use_host(ctx, &copying.from);
                }
                self.look_for_projects(ctx);
                self.planning.next = true;
                self.planning.next_plan = self.first_wish(&draft);
                self.open_folder(ctx, path);
            }
            Err(e) => {
                // Nothing that was typed is lost.
                draft.trouble = Some(e).filter(|e| e != git::STOPPED);
                if self.dialog.is_none() {
                    self.dialog = Some(Dialog::Project(draft));
                }
            }
        }
    }

    #[cfg(test)]
    pub fn git_is_busy(&self) -> bool {
        self.repo.looking || matches!(self.repo.open, Some((_, None)))
    }
}

const STOPPED: &str = "Stopped. Nothing was changed.";
pub const MISSING: &str = "Git is not installed on this computer. You find it on git-scm.com.";

/// What should be ready first goes on the board, unless the project brings a plan of its own.
fn first_milestone(root: &str, draft: &Draft) -> Result<(), String> {
    let goal = draft.goal.trim();
    if goal.is_empty() || !Board::load(root, &Board::default()).items.is_empty() {
        return Ok(());
    }
    let item = Item { kind: board::Kind::Milestone, title: goal.into(), order: 1.0, ..Default::default() };
    board::add(root, &board::letters_for(name_of(root)), &item).map(drop)
}

/// A draft for a copy of something on GitHub.
pub fn draft_from_github() -> Draft {
    Draft { kind: Kind::Repository, ..Default::default() }
}

/// What the changes are, in one line for the top of the page. `host` is the server that the project is on.
pub fn in_short(status: &Status, host: Option<&str>) -> String {
    let count = |state: State| status.files.iter().filter(|f| f.state == state).count();
    let conflicts = count(State::Conflict);
    let mut out = status.branch.clone().unwrap_or_else(|| "An older version".into());
    if let Some(repository) = &status.repository {
        out += &format!("  ·  {}", repository.place());
    } else if status.remote.is_none() {
        out += &format!("  ·  only on {}", host.unwrap_or("this computer"));
    }
    if conflicts > 0 {
        out += &format!("  ·  {}", crate::memory_view::plural(conflicts, "conflict"));
    }
    out
}


/// Something to look at in tests and pictures. Everything in it is invented.
#[cfg(any(test, feature = "shot"))]
pub fn made_up(text: &str) -> Status {
    let file = |name: &str, state, added, removed, answer, warning: Option<&str>| git::Changed { added, removed, answer, warning: warning.map(str::to_owned), ..git::Changed::new(name, None, state) };
    let commit = |id: &str, title: &str, who: &str, when: &str, fresh| git::Commit { id: id.into(), title: title.into(), who: who.into(), when: when.into(), fresh };
    Status {
        top: "C:/Projects/Flu Report".into(),
        branch: Some("weekly-plot".into()),
        branches: vec!["main".into(), "weekly-plot".into()],
        born: true,
        files: vec![
            file("R/plot_weeks.R", State::Changed, 14, 3, Answer::Yes, None),
            file("R/labels.R", State::New, 22, 0, Answer::Yes, None),
            file("board/FR-7.md", State::Changed, 3, 1, Answer::Yes, None),
            file("R/connect.R", State::Changed, 2, 1, Answer::Yes, Some("line 4 may hold a password or key")),
            file("data/clinics.csv", State::New, 4, 0, Answer::Ask, None),
            file(".Renviron", State::New, 1, 0, Answer::Never, None),
        ],
        commits: vec![
            commit("1", "FR-6 Remove visits that were entered twice", "Ana", "2 hours ago", true),
            commit("2", if text.is_empty() { "Agree on which visits count" } else { text }, "Ana", "yesterday", false),
            commit("3", "FR-5 Load the visits of three clinics", "Sam", "3 days ago", false),
            commit("4", "First version", "Sam", "8 days ago", false),
        ],
        remote: Some("origin".into()),
        repository: Repository::parse("github.com/example/flu-report", GITHUB).ok(),
        upstream: Some("origin/weekly-plot".into()),
        ahead: 1,
        behind: 2,
        merging: false,
    }
}
