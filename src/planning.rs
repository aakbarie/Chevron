//! Connects the board to the editor: keeps it fresh, makes the user's changes, and takes in plans from agents.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::NaiveDate;
use eframe::egui::Context;

use crate::app::{App, Dialog, Event};
use crate::board::{self, Board, Idea, Item, Kind, State};
use crate::explorer::name_of;
use crate::folder::Folder;
use crate::history::Decision;
use crate::mail::{Answer, Letter, What};
use crate::memory::same_path;
use crate::planner::{Planner, Stage, Wish};
use crate::services::leave_out;

const PAUSE: Duration = Duration::from_millis(1500);
/// A server has other things to do as well.
const FAR_PAUSE: Duration = Duration::from_secs(5);

/// The boards that the background looks at.
#[derive(Default)]
pub struct Watched {
    /// Those of all open projects.
    folders: Vec<Folder>,
    /// Those that could not be read although something had changed.
    missed: HashSet<String>,
}

pub fn hold(watched: &Mutex<Watched>) -> MutexGuard<'_, Watched> {
    watched.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
pub struct Planning {
    /// The board is on show in place of a document.
    pub shown: bool,
    pub board: Arc<Board>,
    /// The project that it belongs to, and where that is.
    pub root: String,
    pub folder: Folder,
    /// Why the board on a server can't be read at the moment.
    pub trouble: Option<String>,
    /// Show only what belongs to this milestone or epic.
    pub only: Option<String>,
    /// The field for a new task.
    pub quick: String,
    pub focus: bool,
    pub plans: Vec<Plan>,
    /// Show the board as soon as the project that is being created is open.
    pub next: bool,
    /// And this item, as soon as the board is there.
    pub next_card: Option<String>,
    /// What an agent should plan there.
    pub next_plan: Option<Wish>,
    /// Conversations that a plan for this project should come from.
    pub planners: Vec<Planner>,
    loaded: bool,
    looking: bool,
    /// Something changed during the last look.
    again: bool,
    /// Our own changes that are not in the files yet, and how many there have been. A look from before one of
    /// them must not undo it on screen.
    saving: usize,
    version: u64,
    pub watched: Arc<Mutex<Watched>>,
}

impl Planning {
    /// The board of a project on a server was not read yet.
    pub fn is_on_its_way(&self) -> bool {
        !self.loaded && !self.folder.is_local()
    }

    /// What is left of it once the project is closed: our own changes that are still on their way into the files.
    pub fn rest(&self) -> Self {
        Self { saving: self.saving, watched: self.watched.clone(), ..Default::default() }
    }
}

/// What an agent would like to have on the board.
pub struct Plan {
    pub letter: Letter,
    pub ideas: Vec<Idea>,
    pub chosen: Vec<bool>,
}

/// An item while the user looks at it or writes it.
#[derive(Clone)]
pub struct Card {
    pub item: Item,
    /// What it was when it was opened. `None` for a new one.
    pub before: Option<Item>,
    pub comment: String,
    /// One more thing that has to be true at the end.
    pub point: String,
    pub due: String,
}

impl Card {
    pub fn new(kind: Kind, part_of: Option<String>) -> Self {
        Self { item: Item { kind, part_of, ..Default::default() }, before: None, comment: String::new(), point: String::new(), due: String::new() }
    }

    fn of(item: &Item) -> Self {
        Self { item: item.clone(), before: Some(item.clone()), comment: String::new(), point: String::new(), due: item.due.map(|d| d.to_string()).unwrap_or_default() }
    }

    /// The day that was typed, or `Err` if it is not one.
    pub fn day(&self) -> Result<Option<NaiveDate>, ()> {
        match self.due.trim() {
            "" => Ok(None),
            text => NaiveDate::parse_from_str(text, "%Y-%m-%d").map(Some).map_err(drop),
        }
    }
}

impl App {
    pub fn local_root(&self) -> Option<String> {
        self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone())
    }

    /// The open project, wherever it is.
    pub fn folder_here(&self) -> Option<Folder> {
        self.workspace.as_ref().map(Folder::from)
    }

    /// The project with this name, if it is on this computer, or if it is open or an agent works in it.
    pub fn folder_of(&self, key: &str) -> Option<Folder> {
        if !crate::folder::is_far(key) {
            return Some(Folder::from(key));
        }
        let open = self.all_workspaces().map(Folder::from).find(|f| f.is(key));
        open.or_else(|| self.agents.tasks.iter().map(|t| &t.folder).find(|f| f.is(key)).cloned())
    }

    /// Whether this is the open project.
    pub fn is_open_here(&self, key: &str) -> bool {
        self.folder_here().is_some_and(|f| f.is(key))
    }

    pub fn show_board(&mut self, ctx: &Context) {
        if self.workspace.is_none() {
            return self.tell(ctx, "Open a project first. Its board comes with it.");
        }
        self.front();
        self.planning.shown = true;
        self.planning.focus = true;
        self.look_at_board(ctx);
        // A task says how many proposals there have been for it.
        if !self.past.loaded {
            self.look_back(ctx);
        }
    }

    /// Notice what others change, for as long as the window is open.
    pub fn watch_board(&self, ctx: &Context) {
        self.watch_boards(ctx, PAUSE, false);
        self.watch_boards(ctx, FAR_PAUSE, true);
    }

    /// Those on servers have a thread of their own, so that a slow one does not hold up the others.
    pub fn watch_boards(&self, ctx: &Context, pause: Duration, far: bool) {
        let watched = self.planning.watched.clone();
        let mut seen: Vec<(String, Vec<(String, String)>)> = Vec::new();
        self.keep_looking(ctx, pause, move || {
            let folders: Vec<Folder> = hold(&watched).folders.iter().filter(|f| f.is_local() != far).cloned().collect();
            let (mut now, mut changed) = (Vec::new(), Vec::new());
            for folder in folders {
                let key = folder.key();
                let before = seen.iter().find(|s| s.0 == key);
                // Without a connection nobody knows, and nobody is asked for a password because of this.
                let Ok(versions) = board::versions(folder.quietly()) else {
                    now.extend(before.cloned());
                    continue;
                };
                let missed = hold(&watched).missed.remove(&key);
                // A new project counts as a change, because it may have changed since it was opened.
                if missed || before.is_none_or(|b| b.1 != versions) {
                    changed.push(key.clone());
                }
                now.push((key, versions));
            }
            seen = now;
            (!changed.is_empty()).then_some(Event::BoardTouched(changed))
        });
    }

    /// Look at every board that is open, for as long as its project is.
    pub fn watch_these(&self, folders: Vec<Folder>) {
        hold(&self.planning.watched).folders = folders;
    }

    /// Read the board of the open project again. The first time, and after a click, this may ask for a password.
    pub fn look_at_board(&mut self, ctx: &Context) {
        let folder = self.folder_here().unwrap_or_default();
        let root = folder.key();
        let planning = &mut self.planning;
        if planning.root != root {
            planning.root = root;
            planning.folder = folder;
            planning.board = Arc::default();
            planning.trouble = None;
            planning.loaded = false;
            planning.only = None;
            planning.quick.clear();
            planning.planners.clear();
            self.watch_open_boards();
        }
        let planning = &mut self.planning;
        if planning.root.is_empty() {
            return;
        }
        if planning.looking {
            planning.again = true;
            return;
        }
        planning.looking = true;
        let (root, old, version) = (planning.root.clone(), planning.board.clone(), planning.version);
        let folder = if planning.loaded || planning.trouble.is_some() { planning.folder.quietly() } else { planning.folder.clone() };
        self.quietly(ctx, move || Event::Board { board: Board::look(&folder, &old), root, version });
    }

    /// The user wants to see the board on a server that could not be reached before.
    pub fn try_board(&mut self, ctx: &Context) {
        (self.planning.trouble, self.planning.loaded) = (None, false);
        self.look_at_board(ctx);
    }

    pub fn finish_board(&mut self, ctx: &Context, root: String, version: u64, board: Result<Board, String>) {
        let planning = &mut self.planning;
        planning.looking = false;
        if planning.root != root || planning.version != version || planning.saving > 0 {
            planning.again = false;
            return self.look_at_board(ctx);
        }
        let board = match board {
            Ok(board) => board,
            Err(why) => {
                // What was read before stays on show. The background tries again as soon as there is a connection.
                planning.again = false;
                planning.trouble = Some(why);
                hold(&planning.watched).missed.insert(root);
                return;
            }
        };
        planning.trouble = None;
        let old = std::mem::replace(&mut planning.board, Arc::new(board));
        if planning.only.as_ref().is_some_and(|k| planning.board.get(k).is_none()) {
            planning.only = None;
        }
        let known = std::mem::replace(&mut planning.loaded, true);
        if let Some(key) = planning.next_card.take_if(|_| planning.shown && self.dialog.is_none()) {
            self.open_card(&key);
        }
        if !known && !self.planning.board.sources.is_empty() {
            self.update_these(ctx, vec![self.planning.root.clone()], false);
        }
        let planning = &mut self.planning;
        if std::mem::take(&mut planning.again) {
            self.look_at_board(ctx);
        }
        // Someone finished a task while the user was busy with something else.
        let me = self.my_name();
        let ready = |i: &&Item| i.state == State::Review && i.who.as_ref().is_some_and(|w| *w != me) && old.get(&i.key).is_none_or(|o| o.state != State::Review);
        let board = self.planning.board.clone();
        if let Some(item) = board.of(Kind::Task).find(ready).filter(|_| known) {
            self.tell(ctx, format!("{} finished {}: {}. Have a look.", item.who.as_deref().unwrap_or_default(), item.key, item.title));
            self.call_the_user(ctx);
        }
    }

    // ---- Changes by the user

    /// Change an item on screen at once, and in its file right after.
    pub fn change_item(&mut self, ctx: &Context, key: &str, act: impl Fn(&mut Item) + Send + 'static) {
        if let Some(item) = Arc::make_mut(&mut self.planning.board).items.iter_mut().find(|i| i.key == key) {
            let before = item.clone();
            act(item);
            let after = item.clone();
            self.witness_item(&self.planning.root, &before, &after);
        }
        let (folder, key) = (self.planning.folder.clone(), key.to_owned());
        self.save_board(ctx, move || board::change(&folder, &key, |item| { act(item); Ok(()) }).map(|_| None));
    }

    pub fn save_board(&mut self, ctx: &Context, work: impl FnOnce() -> Result<Option<String>, String> + Send + 'static) {
        self.save_board_with(ctx, move || Event::BoardSaved(work()));
    }

    /// The same, for news that says more. Whoever hears it calls `finish_saving_board`.
    pub fn save_board_with(&mut self, ctx: &Context, work: impl FnOnce() -> Event + Send + 'static) {
        self.planning.saving += 1;
        self.planning.version += 1;
        self.job(ctx, work);
    }

    pub fn finish_saving_board(&mut self, ctx: &Context, result: Result<Option<String>, String>) {
        self.planning.saving = self.planning.saving.saturating_sub(1);
        match result {
            Ok(Some(text)) => self.tell(ctx, text),
            Ok(None) => {}
            Err(e) => self.fail(ctx, format!("The board could not be changed: {e}")),
        }
        if let Some(here) = self.folder_here().filter(|f| f.key() == self.planning.root) {
            // The folder may be new.
            self.list(ctx, here.root.clone());
            let folder = here.path(board::FOLDER);
            if self.workspace.as_ref().is_some_and(|w| w.expanded.contains(&folder)) {
                self.list(ctx, folder);
            }
        }
        self.look_at_board(ctx);
        if self.overview.shown {
            self.look_at_projects(ctx);
        }
    }

    pub fn move_item(&mut self, ctx: &Context, key: &str, state: State, order: f64) {
        let me = self.my_name();
        self.change_item(ctx, key, move |item| {
            set_state(item, state, &me);
            item.order = order;
        });
    }

    pub fn add_item(&mut self, ctx: &Context, mut item: Item) {
        let board = &self.planning.board;
        item.order = board.last(item.kind);
        let (folder, letters) = (self.planning.folder.clone(), board.letters(name_of(&self.planning.root)));
        self.save_board(ctx, move || board::add(&folder, &letters, &item).map(|key| Some(format!("Added {key}"))));
    }

    /// The first thing on an empty board.
    pub fn add_quickly(&mut self, ctx: &Context, kind: Kind) {
        let title = std::mem::take(&mut self.planning.quick);
        let only = self.planning.only.clone().filter(|k| self.planning.board.get(k).is_some_and(|p| Board::fits(kind, p.kind)));
        if !title.trim().is_empty() {
            self.add_item(ctx, Item { kind, title: title.trim().to_owned(), part_of: only, ..Default::default() });
        }
        self.planning.focus = true;
    }

    pub fn open_card(&mut self, key: &str) {
        if let Some(item) = self.planning.board.get(key) {
            self.dialog = Some(Dialog::Card(Box::new(Card::of(item))));
        }
    }

    pub fn offer_card(&mut self, ctx: &Context, kind: Kind) {
        if self.workspace.is_none() {
            return self.tell(ctx, "Open a project first. Its board comes with it.");
        }
        let fits = |k: &String| self.planning.board.get(k).is_some_and(|p| Board::fits(kind, p.kind));
        let part_of = self.planning.only.clone().filter(fits);
        self.dialog = Some(Dialog::Card(Box::new(Card::new(kind, part_of))));
    }

    /// Save what the user changed in the sheet, and nothing else: an agent may have written to it meanwhile.
    pub fn save_card(&mut self, ctx: &Context, card: Card) {
        let me = self.my_name();
        let due = card.day().unwrap_or(card.item.due);
        let mut item = Item { due, ..card.item };
        if !card.point.trim().is_empty() {
            item.points.push((false, card.point.trim().to_owned()));
        }
        item.points.retain(|p| !p.1.trim().is_empty());
        let Some(before) = card.before else { return self.add_item(ctx, item) };
        let (key, comment) = (item.key.clone(), card.comment);
        self.change_item(ctx, &key, move |now| {
            macro_rules! take {
                ($($field:ident),*) => { $(if item.$field != before.$field { now.$field = item.$field.clone(); })* };
            }
            take!(title, text, part_of, after, who, due);
            if item.points != before.points {
                now.points = merge_points(&before.points, &item.points, &now.points);
            }
            if item.state != before.state {
                let who = now.who.clone();
                set_state(now, item.state, &me);
                if item.who != before.who || who.is_some() && item.state != State::ToDo {
                    now.who = if item.who != before.who { item.who.clone() } else { who };
                }
            }
            if !comment.trim().is_empty() {
                now.note(&me, &comment);
            }
        });
    }

    pub fn remove_item(&mut self, ctx: &Context, key: &str) {
        let folder = self.planning.folder.clone();
        let from = self.planning.board.get(key).and_then(|i| i.from.clone());
        Arc::make_mut(&mut self.planning.board).items.retain(|i| i.key != key);
        let key = key.to_owned();
        self.save_board(ctx, move || {
            if !board::is_key(&key) || board::title(&folder, &key).is_none() {
                return Ok(None);
            }
            if let Some(from) = from.filter(|_| folder.is_local()) {
                leave_out(&folder.root, &from)?;
            }
            folder.throw_away(&[board::name_for(&key), board::name_for(&format!("{key}{}", board::SPEC))]).map(|place| Some(format!("Moved {key} to the {place}")))
        });
    }

    pub fn card_file(&self, key: &str) -> String {
        board::file(&self.planning.folder, key)
    }

    // ---- Plans from agents

    pub fn receive_plan(&mut self, ctx: &Context, letter: Letter) {
        let What::Plan { ideas } = &letter.what else { return };
        let ideas = ideas.clone();
        let here = self.is_open_here(&letter.root);
        let place = if here { String::new() } else { format!(" for {}", name_of(&letter.root)) };
        if !(here && self.planning.shown) {
            self.tell(ctx, format!("{} proposes a plan{place}. It is on the board.", letter.agent));
        }
        self.call_the_user(ctx);
        if let Some(task) = self.talk_of(&letter) {
            // A conversation has one plan at a time: the latest one, which says everything.
            let older: Vec<usize> = self.planning.plans.iter().enumerate().filter(|(_, p)| p.letter.by == letter.by && same_path(&p.letter.root, &letter.root)).map(|(i, _)| i).collect();
            let older: Vec<Letter> = older.into_iter().rev().map(|i| self.planning.plans.remove(i).letter).collect();
            older.iter().for_each(|letter| self.witness_replaced(letter));
            let ids: Vec<String> = older.into_iter().map(|letter| letter.id).collect();
            self.answer(ctx, &ids, &Answer::Failed("Your newer plan took its place.".into()));
            let room = self.room_at(&letter.root).unwrap_or(self.rooms.front());
            self.within(room, |app| app.planning.planners.iter_mut().filter(|p| p.task == task).for_each(|p| p.stage = Stage::Proposed));
        }
        self.planning.plans.push(Plan { chosen: vec![true; ideas.len()], ideas, letter });
    }

    /// The plans for the open project, and their place in the list.
    pub fn plans_here(&self) -> Vec<usize> {
        let here = |p: &&Plan| same_path(&p.letter.root, &self.planning.root);
        self.planning.plans.iter().enumerate().filter(|(_, p)| here(&p)).map(|(i, _)| i).collect()
    }

    pub fn decide_plan(&mut self, ctx: &Context, id: &str, accept: bool) {
        let Some(at) = self.planning.plans.iter().position(|p| p.letter.id == id) else { return };
        let Some(folder) = self.folder_of(&self.planning.plans[at].letter.root) else {
            return self.fail(ctx, "This plan is for a folder on a server. Open that folder first.".into());
        };
        let plan = self.planning.plans.remove(at);
        let ids = [plan.letter.id.clone()];
        // Whatever was asked for has been decided.
        let from = self.talk_of(&plan.letter);
        self.planning.planners.retain(|p| Some(p.task) != from);
        if !accept || !plan.chosen.contains(&true) {
            self.remember_plan(ctx, &plan.letter, &plan.ideas, &plan.chosen, Decision::Rejected);
            return self.answer(ctx, &ids, &Answer::Rejected);
        }
        self.remember_plan(ctx, &plan.letter, &plan.ideas, &plan.chosen, Decision::Accepted);
        let mailbox = self.outside.mailbox.clone();
        self.save_board(ctx, move || {
            let result = board::accept(&folder, folder.name(), &plan.ideas, &plan.chosen);
            let answer = match &result {
                Ok(_) => Answer::Accepted,
                Err(why) => Answer::Failed(why.clone()),
            };
            if let Some(mailbox) = mailbox {
                mailbox.answer(&plan.letter.id, answer).map_err(|e| e.to_string())?;
            }
            result.map(|keys| Some(if keys.len() == 1 { format!("Added {}", keys[0]) } else { format!("Added {} items to the board", keys.len()) }))
        });
    }

    /// Changes by agents that wait for a decision and belong to this task: where they are, and how many.
    pub fn changes_for(&self, root: &str, key: &str) -> Option<(u64, usize)> {
        let here = |t: &&crate::agent::Task| t.card.as_deref() == Some(key) && same_path(&t.root, root) && t.waiting() > 0;
        self.agents.tasks.iter().find(here).map(|t| (t.id, t.waiting()))
    }

    #[cfg(test)]
    pub fn board_is_busy(&self) -> bool {
        self.planning.looking || self.planning.saving > 0
    }
}

/// Going back to the start makes a task free again, and starting it makes it ours.
pub fn set_state(item: &mut Item, state: State, me: &str) {
    match state {
        _ if item.state == state => {}
        State::ToDo => item.who = None,
        State::Doing if item.who.is_none() => item.who = Some(me.to_owned()),
        _ => {}
    }
    item.state = state;
}

/// The user's list of points, with what an agent ticked in the meantime.
fn merge_points(before: &[(bool, String)], mine: &[(bool, String)], now: &[(bool, String)]) -> Vec<(bool, String)> {
    let done = |list: &[(bool, String)], text: &str| list.iter().find(|p| p.1 == text).map(|p| p.0);
    let known: HashSet<&str> = before.iter().map(|p| p.1.as_str()).collect();
    let ticked = |(mark, text): &(bool, String)| (if done(before, text) == Some(*mark) { done(now, text).unwrap_or(*mark) } else { *mark }, text.clone());
    mine.iter().map(ticked).chain(now.iter().filter(|p| !known.contains(p.1.as_str())).cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_by_two_people_are_both_kept() {
        let list = |marks: &[(bool, &str)]| marks.iter().map(|(d, t)| (*d, (*t).to_owned())).collect::<Vec<_>>();
        let before = list(&[(false, "a"), (false, "b"), (true, "c"), (false, "d")]);
        let mine = list(&[(true, "a"), (false, "b"), (false, "c"), (false, "new")]);
        let now = list(&[(false, "a"), (true, "b"), (true, "c"), (false, "d"), (false, "theirs")]);
        assert_eq!(merge_points(&before, &mine, &now), list(&[(true, "a"), (true, "b"), (false, "c"), (false, "new"), (false, "theirs")]));
    }
}
