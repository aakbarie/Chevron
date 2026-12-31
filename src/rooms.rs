//! Several projects open at once, each of which goes on while another one is in front.
//!
//! What belongs to one project is in `App` itself while somebody looks at that project, and in its `Room` while they
//! do not. So everything that works with `self.docs` or `self.sessions` is about one project and need not know that
//! there are others. Work in the background remembers its room, and its result is taken in there.

use std::collections::{HashMap, HashSet};
use std::mem::{swap, take};
use std::ops::Range;
use std::time::{Duration, Instant};

use eframe::egui::Context;

use crate::app::{App, Dialog, Find, Workspace};
use crate::audit::Sort;
use crate::chain::Chain;
use crate::debug::Debugging;
use crate::deploy::Deploy;
use crate::document::{Document, file_name};
use crate::folder::Folder;
use crate::guide::Guide;
use crate::help::Help;
use crate::highlight::Cache;
use crate::machine::Machine;
use crate::maps::Map;
use crate::memory::same_path;
use crate::planning::Planning;
use crate::repo::Repo;
use crate::running::{Results, Starting};
use crate::search::Search;
use crate::reader::Shown;
use crate::server::Spot;
use crate::session::Session;
use crate::table::Viewer;
use crate::team::Near;
use crate::terminal::Terminal;

/// Language servers take a lot of memory. After this long behind another project they end, and start again on return.
const RESTS: Duration = Duration::from_secs(600);
/// A program that has printed within this time is at work.
const PRINTS: Duration = Duration::from_secs(2);
/// Work that took at least this long is worth a mark when it is done.
const LONG: Duration = Duration::from_secs(5);

/// Lists what every project has for itself. Whatever stands here is swapped as a whole.
macro_rules! room {
    ($($name:ident: $kind:ty = $empty:expr;)*) => {
        pub struct Room {
            pub id: u64,
            pub about: About,
            /// The task on show beside this project, and what is being written there.
            task: Option<u64>,
            draft: String,
            $(pub $name: $kind,)*
        }

        impl Room {
            fn new(id: u64) -> Self {
                Self { id, about: About::default(), task: None, draft: String::new(), $($name: $empty,)* }
            }

            /// Put this project into the window, and take out the one that is there.
            fn swap(&mut self, app: &mut App) {
                $(swap(&mut self.$name, &mut app.$name);)*
                swap(&mut self.task, &mut app.agents.current);
                swap(&mut self.draft, &mut app.agents.draft);
                // Plans from agents are about any project, so they stay where they were.
                swap(&mut self.planning.plans, &mut app.planning.plans);
                // Cargo is the same for all of them.
                swap(&mut self.chain.hands, &mut app.chain.hands);
            }
        }
    };
}

room! {
    workspace: Option<Workspace> = None;
    docs: Vec<Document> = Vec::new();
    active: Option<u64> = None;
    beside: Option<u64> = None;
    right: bool = false;
    share: f32 = 0.5;
    caches: HashMap<u64, Cache> = HashMap::new();
    shown: HashMap<u64, Shown> = HashMap::new();
    find: Option<Find> = None;
    search: Search = Search::default();
    help: Help = Help::default();
    guide: Guide = Guide::default();
    chain: Chain = Chain::default();
    planning: Planning = Planning::default();
    repo: Repo = Repo::default();
    review: Option<u64> = None;
    arrive: Option<(String, usize, Range<usize>)> = None;
    part_next: Option<(String, String)> = None;
    write_next: Option<String> = None;
    sessions: Vec<Session> = Vec::new();
    terminals: Vec<Terminal> = Vec::new();
    results: Results = Results::default();
    debugging: Debugging = Debugging::default();
    tables: Vec<Viewer> = Vec::new();
    table: Option<u64> = None;
    maps: Vec<Map> = Vec::new();
    map: Option<u64> = None;
    maps_written: u64 = 0;
    starting: Option<Starting> = None;
    deploy: Option<Deploy> = None;
    automating_next: bool = false;
    dialog: Option<Dialog> = None;
    near: Near = Near::default();
}

/// What the window knows about a project, whether it is in front or not.
#[derive(Default)]
pub struct About {
    /// It was open the last time, and nobody has looked at it since. Nothing runs for it yet.
    pub asleep: bool,
    /// Close it as soon as everything is saved.
    leaving: bool,
    /// Where the user typed last.
    typing: Option<Typing>,
    /// Since when another project is in front.
    behind: Option<Instant>,
    /// Since when something works in it.
    since: Option<Instant>,
    /// Something was done while nobody looked.
    done: bool,
    /// The files that were open in it are being read. Until they are here, nobody remembers what is open.
    laying: bool,
    /// What it was called, once it is closed.
    called: String,
}

/// Where the keyboard goes when a project comes back.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Typing {
    Page,
    Terminal(u64),
    Prompt,
    Agent,
}

pub struct Rooms {
    /// In the order of their tabs. The one that is in the window right now is empty here.
    all: Vec<Room>,
    /// What is still on its way for projects that were closed: changes to a board, news from a server. It must not end
    /// up in the project that is in front by then.
    closed: Vec<Room>,
    /// Whose things are in the window's own fields.
    here: u64,
    /// The one that the user sees. It is only another one while something is taken in for a project behind it.
    front: u64,
    /// Most of the pictures show a single project, which takes the place of the one before.
    #[cfg(feature = "shot")]
    pub single: bool,
}

impl Default for Rooms {
    fn default() -> Self {
        Self {
            all: vec![Room::new(0)],
            closed: Vec::new(),
            here: 0,
            front: 0,
            #[cfg(feature = "shot")]
            single: crate::shot::wanted(),
        }
    }
}

impl Rooms {
    pub fn here(&self) -> u64 {
        self.here
    }

    pub fn front(&self) -> u64 {
        self.front
    }

    /// Something is being done for a project that the user does not see.
    pub fn is_behind(&self) -> bool {
        self.here != self.front
    }

    /// Whether one more project gets a tab of its own.
    pub fn has_place(&self) -> bool {
        #[cfg(feature = "shot")]
        return !self.single;
        #[cfg(not(feature = "shot"))]
        true
    }

    pub fn has_several(&self) -> bool {
        self.all.len() > 1
    }

    fn place(&self, id: u64) -> Option<usize> {
        self.all.iter().position(|r| r.id == id)
    }

    fn about(&mut self, id: u64) -> Option<&mut About> {
        self.any(id).map(|r| &mut r.about)
    }

    /// An open project, or what is left of a closed one.
    fn any(&mut self, id: u64) -> Option<&mut Room> {
        self.all.iter_mut().chain(&mut self.closed).find(|r| r.id == id)
    }

    fn knows(&self, id: u64) -> bool {
        self.all.iter().chain(&self.closed).any(|r| r.id == id)
    }

    /// Those that wait behind the one in the window, and that somebody has looked at.
    fn others(&self) -> Vec<u64> {
        self.all.iter().filter(|r| r.id != self.here && !r.about.asleep).map(|r| r.id).collect()
    }
}

/// What a project is up to. The later ones matter more.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Doing {
    Nothing,
    /// Something was finished while another project was in front.
    Done,
    Working,
    /// It needs the user.
    Waits,
}

impl Doing {
    pub fn words(self) -> &'static str {
        match self {
            Self::Nothing => "",
            Self::Done => "is done",
            Self::Working => "is working",
            Self::Waits => "waits for you",
        }
    }
}

/// A project as its tab shows it.
pub struct Tab {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub front: bool,
    pub doing: Doing,
    /// Who works in it or waits there, and what is unsaved.
    pub notes: Vec<String>,
}

/// The parts of a project that say what it is up to, wherever they are at the moment.
struct Parts<'a> {
    workspace: Option<&'a Workspace>,
    docs: &'a [Document],
    sessions: &'a [Session],
    terminals: &'a [Terminal],
    asks: bool,
}

impl App {
    // ---- Whose things are in the window

    /// Put a project into the window's own fields. Nothing else happens.
    fn bring(&mut self, id: u64) {
        let here = self.rooms.here;
        if here == id || !self.rooms.knows(id) {
            return;
        }
        let (mut all, mut closed) = (take(&mut self.rooms.all), take(&mut self.rooms.closed));
        for id in [here, id] {
            if let Some(room) = all.iter_mut().chain(&mut closed).find(|r| r.id == id) {
                room.swap(self);
            }
        }
        (self.rooms.all, self.rooms.closed, self.rooms.here) = (all, closed, id);
    }

    /// Do something in a project, whether it is in front, behind another one, or closed by now.
    pub fn within<T>(&mut self, id: u64, work: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.rooms.here;
        let outside = !self.rooms.is_behind();
        self.bring(if self.rooms.knows(id) { id } else { self.rooms.front });
        let result = work(self);
        // Another one may be in front by now.
        self.bring(if outside || !self.rooms.knows(before) { self.rooms.front } else { before });
        result
    }

    /// Every open document, of every project.
    pub fn all_docs(&self) -> impl Iterator<Item = &Document> {
        self.docs.iter().chain(self.rooms.all.iter().flat_map(|r| &r.docs))
    }

    pub fn all_boards(&self) -> impl Iterator<Item = &Planning> {
        std::iter::once(&self.planning).chain(self.rooms.all.iter().map(|r| &r.planning))
    }

    pub fn all_terminals(&self) -> impl Iterator<Item = &Terminal> {
        self.terminals.iter().chain(self.rooms.all.iter().flat_map(|r| &r.terminals))
    }

    pub fn all_workspaces(&self) -> impl Iterator<Item = &Workspace> {
        self.workspace.iter().chain(self.rooms.all.iter().flat_map(|r| &r.workspace))
    }

    /// The project that is open at this folder.
    pub fn room_of(&self, machine: &Machine, root: &str) -> Option<u64> {
        let is = |w: &Option<Workspace>| w.as_ref().is_some_and(|w| w.machine.same(machine) && same_path(&w.root, root));
        if is(&self.workspace) {
            return Some(self.rooms.here);
        }
        self.rooms.all.iter().find(|r| is(&r.workspace)).map(|r| r.id)
    }

    /// The same for the name of a project, as tasks and letters have it.
    pub fn room_at(&self, key: &str) -> Option<u64> {
        let is = |w: &Option<Workspace>| w.as_ref().is_some_and(|w| Folder::from(w).is(key));
        if is(&self.workspace) {
            return Some(self.rooms.here);
        }
        self.rooms.all.iter().find(|r| is(&r.workspace)).map(|r| r.id)
    }

    fn room_with(&self, fits: impl Fn(&Document) -> bool) -> Option<u64> {
        if self.docs.iter().any(&fits) {
            return Some(self.rooms.here);
        }
        self.rooms.all.iter().find(|r| r.docs.iter().any(&fits)).map(|r| r.id)
    }

    /// The project that a document is open in.
    pub fn room_of_doc(&self, id: u64) -> Option<u64> {
        self.room_with(|d| d.id == id)
    }

    /// Where a file belongs: to the project that has it open, or else to the one whose folder it is in.
    pub fn room_for(&self, machine: &Machine, path: &str) -> Option<u64> {
        let open = self.room_with(|d| d.machine.same(machine) && d.path.as_deref() == Some(path));
        open.or_else(|| {
            let holds = |w: &Option<Workspace>| w.as_ref().filter(|w| w.machine.same(machine) && w.machine.relative(&w.root, path).is_some()).map(|w| w.root.len());
            let here = holds(&self.workspace).map(|n| (n, self.rooms.here));
            // One project may lie inside of another one. The closest folder counts.
            here.into_iter().chain(self.rooms.all.iter().filter_map(|r| Some((holds(&r.workspace)?, r.id)))).max_by_key(|(n, _)| *n).map(|(_, id)| id)
        })
    }

    /// Two projects must never have the same file open, so go to the one that a file belongs to.
    pub fn go_where(&mut self, ctx: &Context, machine: &Machine, path: &str) {
        if self.rooms.has_several() && !self.rooms.is_behind()
            && let Some(room) = self.room_for(machine, path)
        {
            self.go_to(ctx, room);
        }
    }

    // ---- Going from one project to another

    /// Make room for one more project, and go there. It has no folder yet.
    pub fn add_room(&mut self, ctx: &Context) {
        let room = self.new_room();
        self.step_over(ctx, room);
    }

    fn new_room(&mut self) -> u64 {
        let id = self.new_id();
        let room = self.empty_room(id);
        self.rooms.all.push(room);
        id
    }

    fn empty_room(&self, id: u64) -> Room {
        let mut room = Room::new(id);
        // These are the same for every project.
        room.help.home.clone_from(&self.help.home);
        room.help.cargo.clone_from(&self.help.cargo);
        room.repo.git.clone_from(&self.repo.git);
        room.planning.watched = self.planning.watched.clone();
        room.search.share_with(&self.search);
        room
    }

    /// Leave the project in front and show another one.
    fn step_over(&mut self, ctx: &Context, id: u64) {
        self.bring(self.rooms.front);
        self.leave_desk();
        // Pages about all projects lie over the one that is asked for.
        self.hide_shared_pages();
        self.palette = None;
        if let Some(focused) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(focused));
        }
        if let Some(about) = self.rooms.about(self.rooms.front) {
            about.behind = Some(Instant::now());
        }
        self.rooms.front = id;
        self.bring(id);
        if let Some(about) = self.rooms.about(id) {
            (about.behind, about.since, about.done) = (None, None, false);
        }
        for terminal in &mut self.terminals {
            terminal.rang = false;
        }
        ctx.request_repaint();
    }

    /// Bring a project to the front, as it was left.
    pub fn go_to(&mut self, ctx: &Context, id: u64) {
        if self.rooms.front == id || self.rooms.place(id).is_none() {
            return self.bring(self.rooms.front);
        }
        self.step_over(ctx, id);
        let asleep = self.rooms.about(id).is_some_and(|a| take(&mut a.asleep));
        if let Some(w) = self.workspace.as_ref().filter(|_| asleep) {
            let (machine, root) = (w.machine.clone(), w.root.clone());
            self.settle_in(ctx, machine, root);
        } else {
            // Other programs and agents went on in the meantime.
            self.check_files(ctx);
            self.look_at_board(ctx);
        }
        self.go_on_typing();
        self.remember_projects();
    }

    /// Go to the project so many places further on. After the last one comes the first.
    pub fn go_along(&mut self, ctx: &Context, back: bool) {
        let count = self.rooms.all.len();
        if count < 2 {
            return self.tell(ctx, "Only one project is open. Open another one, and both go on side by side");
        }
        let Some(at) = self.rooms.place(self.rooms.front) else { return };
        let next = self.rooms.all[(at + if back { count - 1 } else { 1 }) % count].id;
        self.go_to(ctx, next);
    }

    /// Go to the project with this number, counted from 0.
    pub fn go_to_number(&mut self, ctx: &Context, number: usize) {
        if let Some(id) = self.rooms.all.get(number).map(|r| r.id) {
            self.go_to(ctx, id);
        }
    }

    /// Called in every frame, because a click on something else takes the keyboard away before anybody can ask.
    pub fn notice_typing(&mut self, ctx: &Context) {
        let Some(focused) = ctx.memory(|m| m.focused()) else { return };
        let page = self.docs.iter().find(|d| Some(d.id) == self.active).map(crate::editor::id);
        let typing = match self.results.terminal {
            Some(id) if focused == crate::terminal_view::id(id) => Typing::Terminal(id),
            _ if Some(focused) == page => Typing::Page,
            _ if focused == crate::results::prompt_id() => Typing::Prompt,
            _ if focused == crate::agent_view::ask_id() => Typing::Agent,
            _ => return,
        };
        if let Some(about) = self.rooms.about(self.rooms.front) {
            about.typing = Some(typing);
        }
    }

    fn go_on_typing(&mut self) {
        let typing = self.rooms.about(self.rooms.front).and_then(|a| a.typing);
        match typing {
            Some(Typing::Terminal(id)) if self.results.shown && self.results.terminal == Some(id) => {
                self.terminals.iter_mut().filter(|t| t.id == id).for_each(|t| t.focus = true);
            }
            Some(Typing::Prompt) if self.results.shown && self.results.terminal.is_none() => self.results.focus = true,
            Some(Typing::Agent) if self.settings.show_agents => self.agents.focus = true,
            _ if self.page_shown() => {
                if let Some(id) = self.active {
                    self.activate(id);
                }
            }
            _ => {}
        }
    }

    // ---- Closing a project

    /// Close a project. Whatever would be lost with it needs a yes first.
    pub fn close_project(&mut self, ctx: &Context, id: u64) {
        if self.within(id, |app| app.would_lose_something()) {
            self.go_to(ctx, id);
            // Another question that waits there comes first.
            self.dialog.get_or_insert(Dialog::CloseProject);
        } else {
            self.leave_project(ctx, id);
        }
    }

    fn would_lose_something(&self) -> bool {
        !self.unsaved_here().is_empty() || !self.running_here().is_empty()
    }

    /// The files that would be lost with this project. The only one leaves its files in the window when it closes.
    pub fn unsaved_here(&self) -> Vec<String> {
        let docs = self.docs.iter().filter(|d| self.rooms.has_several() && (d.dirty || d.saving));
        docs.map(|d| d.title()).collect()
    }

    /// The code and the programs that would end with this project. The only one leaves its terminals open.
    pub fn running_here(&self) -> Vec<String> {
        let code = self.sessions.iter().filter(|s| s.works()).map(|s| s.language.name().to_owned());
        let terminals = self.terminals.iter().filter(|t| self.rooms.has_several() && t.is_working());
        code.chain(terminals.map(Terminal::called)).collect()
    }

    /// Save everything in this project, one after the other, and close it then.
    pub fn save_all_and_leave(&mut self, ctx: &Context) {
        let room = self.rooms.here;
        if let Some(about) = self.rooms.about(room) {
            about.leaving = true;
        }
        match self.docs.iter().find(|d| d.dirty || d.saving).map(|d| (d.id, d.path.is_none())) {
            Some((id, nameless)) => {
                // Whoever is asked for a name should see what for.
                if nameless {
                    self.go_to(ctx, room);
                }
                self.activate(id);
                self.save(ctx, id, false);
            }
            None => self.leave_project(ctx, room),
        }
    }

    /// Whether this project closes once everything is saved.
    pub fn is_leaving(&mut self) -> bool {
        let here = self.rooms.here;
        self.rooms.about(here).is_some_and(|a| a.leaving)
    }

    pub fn stay_in_project(&mut self) {
        let here = self.rooms.here;
        if let Some(about) = self.rooms.about(here) {
            about.leaving = false;
        }
    }

    /// Close a project with everything that is open in it. Its agents go on, and what they propose still arrives.
    pub fn leave_project(&mut self, ctx: &Context, id: u64) {
        let Some(at) = self.rooms.place(id) else { return };
        if self.rooms.front == id {
            let next = self.rooms.all.get(at + 1).or_else(|| self.rooms.all.get(at.checked_sub(1)?)).map(|r| r.id);
            let Some(next) = next else {
                self.stay_in_project();
                return self.close_folder(ctx);
            };
            self.go_to(ctx, next);
        } else {
            let awake = !self.rooms.all[at].about.asleep;
            self.within(id, |app| if awake { app.leave_desk() });
            self.bring(self.rooms.front);
        }
        // Code that waited for a sign-in has not started, and never will.
        self.within(id, Self::drop_held);
        self.within(id, |app| {
            app.sessions.iter_mut().for_each(crate::session::Session::restart);
            app.follow_runs();
            app.record(app.note(Sort::Program, "Closed a project"));
        });
        let called = self.name_of_room(id);
        let mut rest = self.empty_room(id);
        let room = self.rooms.all.remove(at);
        for doc in &room.docs {
            self.forget_closing(doc.id);
        }
        rest.about.called = called;
        rest.planning = room.planning.rest();
        rest.deploy = room.deploy.filter(|d| d.is_untold());
        self.rooms.closed.push(rest);
        self.watch_open_boards();
        self.forget_passwords();
        self.remember_projects();
    }

    /// Close the only project. What is open in the window stays.
    fn close_folder(&mut self, ctx: &Context) {
        self.leave_desk();
        self.record(self.note(Sort::Program, "Closed a project"));
        self.workspace = None;
        self.forget_passwords();
        self.look_at_board(ctx);
        self.look_at_git(ctx);
        self.look_at_chain(ctx);
        self.front();
        self.drop_held();
        self.end_sessions();
        // The next one gets a terminal of its own in the split screen.
        self.results.laid = false;
        self.remember_projects();
    }

    /// Whether a folder on a server is open in any of the projects.
    pub fn is_on_a_server(&self) -> bool {
        self.all_workspaces().any(|w| !w.machine.is_local())
    }

    // ---- In the background

    /// Take in what sessions, terminals and the like have to say in the projects that are not in front.
    pub fn follow_others(&mut self, ctx: &Context) {
        for id in self.rooms.others() {
            self.within(id, |app| app.follow_project(ctx));
            self.let_rest(id);
        }
        let deploying: Vec<u64> = self.rooms.closed.iter().filter(|r| r.deploy.is_some()).map(|r| r.id).collect();
        for id in deploying {
            self.within(id, |app| {
                app.follow_deploy(ctx);
                app.deploy.take_if(|d| !d.is_untold());
            });
        }
        self.notice_what_is_done(ctx);
    }

    /// The others in a team see who has a project open, in front or not.
    pub fn look_around_everywhere(&mut self, ctx: &Context) {
        self.look_around(ctx);
        for id in self.rooms.others() {
            self.within(id, |app| app.look_around(ctx));
        }
    }

    /// Nobody has looked at this project for a while, so its language servers give their memory back.
    fn let_rest(&mut self, id: u64) {
        let Some(room) = self.rooms.all.iter_mut().find(|r| r.id == id) else { return };
        if room.about.behind.is_some_and(|b| b.elapsed() > RESTS) {
            room.help.rest();
        }
    }

    fn notice_what_is_done(&mut self, ctx: &Context) {
        for id in self.rooms.others() {
            let doing = self.doing(id);
            let Some(about) = self.rooms.about(id) else { continue };
            if doing == Doing::Working {
                about.since.get_or_insert_with(Instant::now);
                // It may stop printing without another word.
                ctx.request_repaint_after(PRINTS);
            } else if about.since.take().is_some_and(|s| s.elapsed() > LONG) {
                about.done = true;
            }
        }
    }

    pub fn watch_open_boards(&self) {
        let folders = self.rooms.all.iter().map(|r| &r.planning.folder).chain([&self.planning.folder]);
        self.watch_these(folders.filter(|f| !f.root.is_empty()).cloned().collect());
    }

    /// These boards have changed on disk.
    pub fn look_at_boards(&mut self, ctx: &Context, roots: &[String]) {
        let ids: Vec<u64> = self.rooms.others().into_iter().chain([self.rooms.here]).collect();
        for id in ids {
            self.within(id, |app| if roots.contains(&app.planning.root) { app.look_at_board(ctx) });
        }
    }

    /// A server is back. What is on show from there may be old, or was never read.
    pub fn refresh_on(&mut self, ctx: &Context, host: &str) {
        let ids: Vec<u64> = self.rooms.others().into_iter().chain([self.rooms.here]).collect();
        for id in ids {
            self.within(id, |app| {
                if app.host() == Some(host) {
                    // That looks at Git as well.
                    app.check_files(ctx);
                    app.look_at_board(ctx);
                }
            });
        }
        self.open_kept_letters(ctx);
    }

    /// Do something in each of them, also in those that nobody has looked at yet.
    pub fn in_every_project(&mut self, mut work: impl FnMut(&mut Self)) {
        let ids: Vec<u64> = self.rooms.all.iter().map(|r| r.id).collect();
        for id in ids {
            self.within(id, &mut work);
        }
    }

    // ---- From one day to the next

    /// The folders of all open projects that can come back by themselves, and which of them is in front. Those are the
    /// ones on this computer, without a host, and those on servers that Chevron stays connected to.
    pub fn open_folders(&self) -> (Vec<Spot>, usize) {
        let mut folders = Vec::new();
        let mut front = 0;
        for room in &self.rooms.all {
            let workspace = if room.id == self.rooms.here { &self.workspace } else { &room.workspace };
            if let Some(w) = workspace.as_ref().filter(|w| w.machine.host().is_none_or(|h| self.stays_connected(h))) {
                if room.id == self.rooms.front {
                    front = folders.len();
                }
                folders.push(Spot { host: w.machine.host().unwrap_or_default().to_owned(), folder: w.root.clone() });
            }
        }
        (folders, front)
    }

    /// Put projects from the last time beside the one that opens in `front`. They only start once somebody looks at them.
    pub fn let_sleep(&mut self, folders: Vec<(Machine, String)>, before: usize, front: &str) {
        for (i, (machine, root)) in folders.into_iter().enumerate() {
            let id = self.new_room();
            let Some(mut room) = self.rooms.all.pop() else { return };
            room.workspace = Some(Workspace::new(machine, root));
            room.about.asleep = true;
            debug_assert_eq!(room.id, id);
            let end = self.rooms.all.len();
            self.rooms.all.insert(if i < before { i.min(end) } else { end }, room);
        }
        // Work that was not saved goes back to where it came from.
        for id in self.docs.iter().map(|d| d.id).collect::<Vec<_>>() {
            let there = self.doc(id).and_then(|d| Some((d.machine.clone(), d.path.clone()?))).and_then(|(machine, path)| {
                let holds = |w: &&Workspace| w.machine.same(&machine) && w.machine.relative(&w.root, &path).is_some();
                let closest = self.rooms.all.iter().filter_map(|r| Some((r.id, r.workspace.as_ref().filter(holds)?.root.len()))).max_by_key(|r| r.1);
                // One project may lie inside of another one.
                let stays = machine.is_local() && machine.relative(front, &path).is_some();
                closest.filter(|(_, depth)| !stays || *depth > front.len()).map(|(id, _)| id)
            });
            let Some(there) = there else { continue };
            let Some(at) = self.docs.iter().position(|d| d.id == id) else { continue };
            let doc = self.docs.remove(at);
            self.active = self.active.filter(|a| *a != id).or(self.docs.first().map(|d| d.id));
            if let Some(room) = self.rooms.all.iter_mut().find(|r| r.id == there) {
                room.active.get_or_insert(id);
                room.docs.push(doc);
            }
        }
    }

    /// The folder of this project has another name or place now. Everything in it goes on from there.
    pub fn change_root(&mut self, ctx: &Context, root: String) {
        let here = self.rooms.here;
        if self.rooms.about(here).is_some_and(|a| a.asleep) {
            self.workspace = Some(Workspace::new(Machine::Local, root));
        } else {
            self.settle_in(ctx, Machine::Local, root);
        }
    }

    /// The files that were open in this project are being read, or are here now.
    pub fn set_laying(&mut self, laying: bool) {
        let here = self.rooms.here;
        if let Some(about) = self.rooms.about(here) {
            about.laying = laying;
        }
    }

    pub fn is_laying(&mut self) -> bool {
        let here = self.rooms.here;
        self.rooms.about(here).is_some_and(|a| a.laying)
    }

    /// Remember what is open in the projects behind this one. The one in front comes last, so that it opens first.
    pub fn leave_other_desks(&mut self) {
        for id in self.rooms.others() {
            self.within(id, Self::leave_desk);
        }
    }

    // ---- What their tabs show

    fn parts(&self, id: u64) -> Option<Parts<'_>> {
        if id == self.rooms.here {
            return Some(Parts { workspace: self.workspace.as_ref(), docs: &self.docs, sessions: &self.sessions, terminals: &self.terminals, asks: false });
        }
        let room = self.rooms.all.iter().find(|r| r.id == id)?;
        Some(Parts { workspace: room.workspace.as_ref(), docs: &room.docs, sessions: &room.sessions, terminals: &room.terminals, asks: room.dialog.is_some() })
    }

    /// What goes on in a project, with the most important thing first.
    fn doing(&self, id: u64) -> Doing {
        let Some(parts) = self.parts(id) else { return Doing::Nothing };
        let about = self.rooms.all.iter().find(|r| r.id == id).map(|r| &r.about);
        let behind = about.and_then(|a| a.behind);
        let tasks = || self.agents.tasks.iter().filter(|t| parts.workspace.is_some_and(|w| t.is_in(w)));
        let plans = parts.workspace.map(Folder::from).is_some_and(|f| self.planning.plans.iter().any(|p| f.is(&p.letter.root)));
        if parts.asks || plans || tasks().any(|t| t.asks || t.waiting() > 0) || parts.sessions.iter().any(Session::waits) || parts.terminals.iter().any(|t| t.rang) {
            return Doing::Waits;
        }
        // In front, everybody sees what a terminal prints. What it did before the project went behind does not count.
        let prints = |t: &Terminal| behind.is_some_and(|b| t.printed.is_some_and(|p| p > b + Duration::from_millis(500) && p.elapsed() < PRINTS));
        if tasks().any(|t| t.working) || parts.sessions.iter().any(Session::works) || parts.terminals.iter().any(prints) {
            return Doing::Working;
        }
        if about.is_some_and(|a| a.done) { Doing::Done } else { Doing::Nothing }
    }

    /// The name of a project for people, together with where it is if there are two with the same name.
    fn name_of_room(&self, id: u64) -> String {
        if let Some(closed) = self.rooms.closed.iter().find(|r| r.id == id) {
            return closed.about.called.clone();
        }
        let Some(w) = self.parts(id).and_then(|p| p.workspace) else { return "No Project".into() };
        let name = crate::view::folder_name(&w.root);
        let same = self.all_workspaces().filter(|o| crate::view::folder_name(&o.root) == name).count();
        if same < 2 {
            return name.to_owned();
        }
        let above = w.root.trim_end_matches(['/', '\\']).strip_suffix(name).map_or("", |p| file_name(p.trim_end_matches(['/', '\\'])));
        let place = w.machine.host().unwrap_or(above);
        if place.is_empty() { name.to_owned() } else { format!("{name} in {place}") }
    }

    /// The project that something is done for, if the user does not see it.
    pub fn name_behind(&self) -> Option<String> {
        self.rooms.is_behind().then(|| self.name_of_room(self.rooms.here))
    }

    pub fn project_tabs(&self) -> Vec<Tab> {
        self.rooms.all.iter().filter_map(|room| {
            let parts = self.parts(room.id)?;
            let mut notes = Vec::new();
            for task in self.agents.tasks.iter().filter(|t| parts.workspace.is_some_and(|w| t.is_in(w)) && (t.working || t.asks || t.waiting() > 0)) {
                notes.push(format!("{}: {}", task.who.name(), crate::agent_view::state(task)));
            }
            for session in parts.sessions.iter().filter(|s| s.busy()) {
                notes.push(format!("{}: {}", session.language.name(), if session.waits() { "Paused" } else { "Running" }));
            }
            for terminal in parts.terminals.iter().filter(|t| t.rang) {
                notes.push(format!("{} calls you", terminal.called()));
            }
            match parts.docs.iter().filter(|d| d.dirty).count() {
                0 => {}
                1 => notes.push("1 file is not saved".into()),
                n => notes.push(format!("{n} files are not saved")),
            }
            let path = parts.workspace.map(|w| w.machine.host().map_or(w.root.clone(), |host| format!("{} on {host}", w.root))).unwrap_or_default();
            Some(Tab { id: room.id, name: self.name_of_room(room.id), path, front: room.id == self.rooms.front, doing: self.doing(room.id), notes })
        }).collect()
    }

    /// Which open project a task belongs to, unless that is the one in front.
    pub fn elsewhere(&self, task: &crate::agent::Task) -> Option<Option<u64>> {
        if self.workspace.as_ref().is_some_and(|w| task.is_in(w)) {
            return None;
        }
        Some(self.rooms.all.iter().find(|r| r.workspace.as_ref().is_some_and(|w| task.is_in(w))).map(|r| r.id))
    }

    /// The names of what is not saved, and of programs in terminals, with the project if it is another one.
    pub fn unsaved_names(&self) -> Vec<String> {
        self.named(|p| p.docs.iter().filter(|d| d.dirty || d.saving).map(Document::title).collect())
    }

    pub fn working_terminals(&self) -> Vec<String> {
        self.named(|p| p.terminals.iter().filter(|t| t.is_working()).map(Terminal::called).collect())
    }

    fn named(&self, of: impl Fn(&Parts<'_>) -> Vec<String>) -> Vec<String> {
        self.rooms.all.iter().filter_map(|r| Some((r.id, self.parts(r.id)?))).flat_map(|(id, parts)| {
            let place = if id == self.rooms.front { String::new() } else { format!(" ({})", self.name_of_room(id)) };
            of(&parts).into_iter().map(move |name| format!("{name}{place}"))
        }).collect()
    }
}

impl Workspace {
    pub fn new(machine: Machine, root: String) -> Self {
        Self { machine, entries: HashMap::new(), expanded: HashSet::from([root.clone()]), files: Vec::new(), apps: Vec::new(), root }
    }
}

#[cfg(test)]
impl App {
    /// What waits in projects behind the one in front.
    pub fn others_are_busy(&mut self) -> bool {
        let ids = self.rooms.others();
        ids.into_iter().any(|id| self.within(id, |app| app.team_is_busy() || app.board_is_busy() || app.git_is_busy() || app.search_is_busy() || app.chain_is_busy()))
    }

    pub fn within_number<T>(&mut self, number: usize, work: impl FnOnce(&mut Self) -> T) -> T {
        let id = self.rooms.all[number].id;
        self.within(id, work)
    }

    /// How much is on the board of the project with this number.
    pub fn board_of_number(&self, number: usize) -> usize {
        let room = &self.rooms.all[number];
        if room.id == self.rooms.here { &self.planning } else { &room.planning }.board.items.len()
    }

    pub fn runs_in_number(&self, number: usize) -> bool {
        let id = self.rooms.all[number].id;
        self.parts(id).is_some_and(|p| p.sessions.iter().any(Session::works))
    }

    /// Pretend that a project went behind another one so long ago.
    pub fn long_ago(&mut self, id: u64, ago: Duration) {
        let about = self.rooms.about(id).unwrap();
        about.behind = about.behind.map(|b| b.checked_sub(ago).unwrap());
        about.since = about.since.map(|b| b.checked_sub(ago).unwrap());
    }
}
