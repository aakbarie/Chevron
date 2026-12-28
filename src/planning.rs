//! Connects the board to the editor: keeps it fresh, makes the user's changes, and takes in plans from agents.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::NaiveDate;
use eframe::egui::Context;

use crate::app::{App, Dialog, Event};
use crate::board::{self, Board, Idea, Item, Kind, State};
use crate::explorer::name_of;
use crate::history::Decision;
use crate::mail::{Answer, Letter, What};
use crate::machine::Machine;
use crate::memory::same_path;
use crate::planner::{Planner, Stage, Wish};
use crate::services::leave_out;
#[cfg(test)]
use crate::places::bin_for_tests as to_bin;
#[cfg(not(test))]
use crate::places::to_bin;

const PAUSE: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct Planning {
    /// The board is on show in place of a document.
    pub shown: bool,
    pub board: Arc<Board>,
    /// The project that it belongs to.
    pub root: String,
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
    /// All open projects, whose boards the background looks at.
    pub watched: Arc<Mutex<Vec<String>>>,
}

impl Planning {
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

    pub fn show_board(&mut self, ctx: &Context) {
        if !self.is_here(ctx, "There are boards") {
            return;
        }
        if self.local_root().is_none() {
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
        let watched = self.planning.watched.clone();
        let mut seen = Vec::new();
        self.keep_looking(ctx, PAUSE, move || {
            let roots = watched.lock().unwrap().clone();
            let now: Vec<_> = roots.into_iter().map(|root| (board::versions(&root), root)).collect();
            // A new project counts as a change, because it may have changed since it was opened.
            let changed: Vec<String> = now.iter().filter(|n| !seen.contains(*n)).map(|n| n.1.clone()).collect();
            seen = now;
            (!changed.is_empty()).then_some(Event::BoardTouched(changed))
        });
    }

    /// Read the board of the open project again.
    pub fn look_at_board(&mut self, ctx: &Context) {
        let root = self.local_root().unwrap_or_default();
        let planning = &mut self.planning;
        if planning.root != root {
            planning.root = root;
            planning.board = Arc::default();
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
        self.quietly(ctx, move || Event::Board { board: Board::load(&root, &old), root, version });
    }

    pub fn finish_board(&mut self, ctx: &Context, root: String, version: u64, board: Board) {
        let planning = &mut self.planning;
        planning.looking = false;
        if planning.root != root || planning.version != version || planning.saving > 0 {
            planning.again = false;
            return self.look_at_board(ctx);
        }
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
            act(item);
        }
        let (root, key) = (self.planning.root.clone(), key.to_owned());
        self.save_board(ctx, move || board::change(&root, &key, |item| { act(item); Ok(()) }).map(|_| None));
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
        if let Some(root) = self.local_root().filter(|r| *r == self.planning.root) {
            // The folder may be new.
            self.list(ctx, root.clone());
            let folder = crate::machine::Machine::Local.join(&root, board::FOLDER);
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
        let (root, letters) = (self.planning.root.clone(), board.letters(name_of(&self.planning.root)));
        self.save_board(ctx, move || board::add(&root, &letters, &item).map(|key| Some(format!("Added {key}"))));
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
        if !self.is_here(ctx, "There are boards") {
            return;
        }
        if self.local_root().is_none() {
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
        let root = self.planning.root.clone();
        let from = self.planning.board.get(key).and_then(|i| i.from.clone());
        Arc::make_mut(&mut self.planning.board).items.retain(|i| i.key != key);
        let (key, files) = (key.to_owned(), [self.card_file(key), board::spec_file(&root, key)]);
        self.save_board(ctx, move || {
            let there = board::is_key(&key) && board::title(&root, &key).is_some();
            if let Some(from) = from.filter(|_| there) {
                leave_out(&root, &from)?;
            }
            let files: Vec<String> = files.into_iter().filter(|f| std::path::Path::new(f).is_file()).collect();
            if !there { Ok(None) } else { to_bin(&files).map(|()| Some(format!("Moved {key} to the {}", crate::places::BIN))) }
        });
    }

    pub fn card_file(&self, key: &str) -> String {
        board::file(&self.planning.root, key)
    }

    // ---- Plans from agents

    pub fn receive_plan(&mut self, ctx: &Context, letter: Letter) {
        let What::Plan { ideas } = &letter.what else { return };
        let ideas = ideas.clone();
        let here = self.local_root().is_some_and(|r| same_path(&r, &letter.root));
        let place = if here { String::new() } else { format!(" for {}", name_of(&letter.root)) };
        if !(here && self.planning.shown) {
            self.tell(ctx, format!("{} proposes a plan{place}. It is on the board.", letter.agent));
        }
        self.call_the_user(ctx);
        if let Some(task) = self.talk_of(&letter) {
            // A conversation has one plan at a time: the latest one, which says everything.
            let older: Vec<usize> = self.planning.plans.iter().enumerate().filter(|(_, p)| p.letter.by == letter.by && same_path(&p.letter.root, &letter.root)).map(|(i, _)| i).collect();
            let ids: Vec<String> = older.into_iter().rev().map(|i| self.planning.plans.remove(i).letter.id).collect();
            self.answer(ctx, &ids, &Answer::Failed("Your newer plan took its place.".into()));
            let room = self.room_of(&Machine::Local, &letter.root).unwrap_or(self.rooms.front());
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
        let root = plan.letter.root.clone();
        let mailbox = self.outside.mailbox.clone();
        self.save_board(ctx, move || {
            let result = board::accept(&root, name_of(&root), &plan.ideas, &plan.chosen);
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
