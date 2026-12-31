//! Agents that the user started elsewhere: takes in what they propose, and gives them the user's answers.

use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use eframe::egui::{Context, UserAttentionType, ViewportCommand};

use crate::agent::{Agent, Change, Entry, Task, Verdict, Who, inside, load};
use crate::app::{App, Dialog, Event};
use crate::connect::{Client, Computer, Link};
use crate::explorer::name_of;
use crate::folder::Folder;
use crate::machine::Machine;
use crate::mail::{Answer, Letter, Mailbox, What};
use crate::mcp;
use crate::memory::same_path;
use crate::planner::Wish;
use crate::recall::note_text;
use crate::team::together;

/// How often to look for new letters.
const PAUSE: Duration = Duration::from_millis(700);

#[derive(Default)]
pub struct Outside {
    pub mailbox: Option<Mailbox>,
    /// Letters to open, in order. Several may be about the same file.
    queue: VecDeque<Letter>,
    /// Those for projects on servers that nobody can reach at the moment.
    kept: Vec<Letter>,
    opening: bool,
    known: HashSet<String>,
    /// `None` keeps the search for agents off, which tests rely on.
    pub computer: Option<Computer>,
    pub links: Vec<Link>,
    /// The agent that is being connected or disconnected.
    pub changing: Option<Client>,
    pub trouble: Option<(Client, String)>,
}

/// The place that a letter is about.
struct Spot {
    machine: Machine,
    root: String,
    path: String,
    name: String,
}

impl App {
    // ---- Letters

    /// Look for letters for as long as the window is open.
    pub fn watch_mail(&mut self, ctx: &Context, mailbox: Mailbox) {
        self.outside.mailbox = Some(mailbox.clone());
        let mut seen = Vec::new();
        mailbox.tidy();
        self.keep_looking(ctx, PAUSE, move || {
            let now = mailbox.versions();
            (now != seen).then(|| {
                seen = now;
                Event::Mail(mailbox.all())
            })
        });
    }

    pub fn receive(&mut self, ctx: &Context, letters: Vec<Letter>) {
        for mut letter in letters {
            // It may come from a task in another window, or from before Chevron was closed.
            letter.by = letter.by.filter(|by| self.agents.tasks.iter().any(|t| t.token == *by));
            match letter.answer {
                Answer::Waiting if !self.outside.known.insert(letter.id.clone()) => {}
                // It can wait until the user opens that project again.
                Answer::Waiting if self.folder_of(&letter.root).is_none() => self.outside.kept.push(letter),
                Answer::Waiting if matches!(letter.what, What::Plan { .. }) => self.receive_plan(ctx, letter),
                Answer::Waiting => self.outside.queue.push_back(letter),
                // Another window may be open, and the user may have answered there.
                answer => {
                    self.outside.queue.retain(|l| l.id != letter.id);
                    self.outside.kept.retain(|l| l.id != letter.id);
                    self.planning.plans.retain(|p| p.letter.id != letter.id);
                    let changes = self.agents.tasks.iter_mut().flat_map(|t| &mut t.changes);
                    for change in changes.filter(|c| c.verdict == Verdict::Waiting && c.letters.contains(&letter.id)) {
                        change.verdict = if answer == Answer::Accepted { Verdict::Accepted } else { Verdict::Rejected };
                    }
                }
            }
        }
        self.open_letters(ctx);
    }

    /// The file of a letter could not be read. The letter waits until there is a connection.
    pub fn keep_letter(&mut self, ctx: &Context, letter: Letter, why: &str) {
        self.outside.opening = false;
        if self.outside.queue.front().is_some_and(|l| l.id == letter.id) {
            self.outside.queue.pop_front();
            self.fail(ctx, format!("{} proposes a change to {}, which waits until Chevron can read the file: {why}", letter.agent, letter.what.name()));
            self.outside.kept.push(letter);
        }
        self.open_letters(ctx);
    }

    /// A project on a server is open now, or its server is back.
    pub fn open_kept_letters(&mut self, ctx: &Context) {
        let kept = std::mem::take(&mut self.outside.kept);
        if !kept.is_empty() {
            kept.iter().for_each(|l| _ = self.outside.known.remove(&l.id));
            self.receive(ctx, kept);
        }
    }

    fn spot(&self, letter: &Letter) -> Option<(Spot, What)> {
        match &letter.what {
            What::Note { title, text } => {
                let project = self.memory.index.places.iter().find(|p| !p.notes && same_path(&p.path, &letter.root)).map(|p| p.name.clone());
                let (name, path) = self.note_place(title)?;
                let text = note_text(title, project.as_deref(), text);
                Some((Spot { machine: Machine::Local, root: self.settings.notes.clone()?, path, name: name.clone() }, What::File { name, text }))
            }
            What::Plan { .. } => None,
            What::Edit { name, .. } | What::File { name, .. } => {
                let Folder { machine, root, .. } = self.folder_of(&letter.root)?;
                let (path, name) = inside(&machine, &root, name)?;
                Some((Spot { machine, root, path, name }, letter.what.clone()))
            }
        }
    }

    /// The change to the same file that is not decided yet.
    fn undecided(&self, letter: &Letter, path: &str) -> Option<&Change> {
        let tasks = self.agents.tasks.iter().filter(|t| is_from(t, letter) && same_path(&t.root, &letter.root));
        tasks.flat_map(|t| &t.changes).find(|c| c.path == path && matches!(c.verdict, Verdict::Waiting | Verdict::Saving))
    }

    /// Turn the next letter into a change. One at a time, as each may build on the one before.
    pub fn open_letters(&mut self, ctx: &Context) {
        if self.outside.opening {
            return;
        }
        let Some(letter) = self.outside.queue.front().cloned() else { return };
        let Some((Spot { machine, root, path, name }, what)) = self.spot(&letter) else {
            self.outside.queue.pop_front();
            let why = if letter.what.file().is_some() { "This file is not inside the project." } else { "Memory Alpha is off." };
            self.answer(ctx, &[letter.id], &Answer::Failed(why.into()));
            return self.open_letters(ctx);
        };
        let held = match self.undecided(&letter, &path) {
            // It is on its way to the disk. That calls this again.
            Some(change) if change.verdict == Verdict::Saving => return,
            held => held.map(|c| (c.before.clone(), c.after.clone())),
        };
        let open = self.all_docs().find(|d| d.machine.same(&machine) && d.path.as_ref() == Some(&path)).map(|d| d.text.clone());
        let flow = self.flow.clone();
        self.outside.opening = true;
        self.job(ctx, move || {
            let (before, base) = match held {
                Some((before, after)) => (before, Some(after)),
                None => {
                    let text = open.or_else(|| load(&machine, &path).ok().map(|(doc, _)| doc.text));
                    // Without a connection it only looks as if the file were not there.
                    if text.is_none() && let Err(why) = Folder::new(machine.clone(), root.clone()).versions(std::slice::from_ref(&name)) {
                        return Event::Unopened(letter, why);
                    }
                    (text.clone(), text)
                }
            };
            let change = mcp::apply(&flow, base.as_deref(), &what).map(|after| Box::new(Change::new(machine, root, path.clone(), name, before, after)));
            Event::Opened { letter, path, base, change }
        });
    }

    pub fn finish_letter(&mut self, ctx: &Context, letter: Letter, path: String, base: Option<String>, change: Result<Box<Change>, String>) {
        self.outside.opening = false;
        let held = self.undecided(&letter, &path).map(|c| (c.after.clone(), c.letters.clone(), c.why.clone()));
        let stale = held.as_ref().is_some_and(|(after, ..)| Some(after) != base.as_ref()) || held.is_none() && change.as_ref().is_ok_and(|c| c.before != base);
        if stale || !self.outside.queue.front().is_some_and(|l| l.id == letter.id) {
            // The user decided about the change that this one builds on, or about this one in another window.
            return self.open_letters(ctx);
        }
        self.outside.queue.pop_front();
        let name = letter.what.name().to_owned();
        match change {
            Err(why) => {
                self.remember_letter(ctx, &letter, why.clone());
                self.answer(ctx, &[letter.id], &Answer::Failed(why));
                self.tell(ctx, format!("{} proposed a change to {name} that does not fit. It will hear about it.", letter.agent));
            }
            Ok(mut change) => {
                let (_, letters, why) = held.unwrap_or_default();
                change.letters = letters;
                change.letters.push(letter.id.clone());
                change.why = why;
                change.why.extend(Some(letter.why.clone()).filter(|w| !w.is_empty()));
                if change.before.as_ref() == Some(&change.after) {
                    let ids = change.letters;
                    self.agents.tasks.iter_mut().for_each(|t| t.changes.retain(|c| c.verdict != Verdict::Waiting || !c.letters.iter().any(|l| ids.contains(l))));
                    self.answer(ctx, &ids, &Answer::Failed("Nothing is left to change. The file is like this already.".into()));
                } else {
                    self.show_letter(ctx, &letter, *change);
                }
            }
        }
        self.open_letters(ctx);
    }

    fn show_letter(&mut self, ctx: &Context, letter: &Letter, change: Change) {
        // A change to a file that is not decided yet stays where it is, also if it is for another task now.
        let from = |t: &&Task| is_from(t, letter) && same_path(&t.root, &letter.root);
        let held = self.agents.tasks.iter().filter(from).find(|t| t.changes.iter().any(|c| c.path == change.path && c.verdict == Verdict::Waiting));
        let known = held.or_else(|| self.agents.tasks.iter().filter(from).find(|t| letter.by.is_some() || t.card == letter.task)).map(|t| t.id);
        let project = name_of(&letter.root).to_owned();
        let id = known.unwrap_or_else(|| {
            let title = letter.task.as_ref().and_then(|key| Some(format!("{key} {}", self.item_of(&letter.root, key)?.title)));
            let folder = self.folder_of(&letter.root).unwrap_or_default();
            self.agents.begin(Who::Outside(letter.agent.clone()), folder, title.unwrap_or_else(|| project.clone()))
        });
        let Some(task) = self.agents.task(id) else { return };
        if known.is_none() || letter.by.is_some() && task.card.is_none() {
            task.card = letter.task.clone();
        }
        if task.entries.is_empty() {
            task.entries.push(Entry::Step(format!("{} works on {project} outside this window", letter.agent)));
        }
        // What is decided makes room for what is new.
        if !task.changes.is_empty() && task.changes.iter().all(|c| matches!(c.verdict, Verdict::Accepted | Verdict::Rejected)) {
            for (verdict, word) in [(Verdict::Accepted, "Accepted"), (Verdict::Rejected, "Rejected")] {
                let names: Vec<&str> = task.changes.iter().filter(|c| c.verdict == verdict).map(|c| c.name.as_str()).collect();
                if !names.is_empty() {
                    task.entries.push(Entry::Step(format!("{word} {}", together(&names))));
                }
            }
            task.changes.clear();
        }
        // In the window it has said so already, and the review shows it beside the change.
        if !letter.why.is_empty() && letter.by.is_none() {
            task.entries.push(Entry::Agent(letter.why.clone()));
        }
        let name = change.name.clone();
        match task.changes.iter_mut().find(|c| c.path == change.path && c.verdict == Verdict::Waiting) {
            Some(old) => *old = change,
            None => task.changes.push(change),
        }
        let what = match task.waiting() {
            1 => format!("a change to {name}"),
            n => format!("changes to {n} files"),
        };
        let place = if self.is_open_here(&letter.root) { String::new() } else { format!(" in {project}") };
        let room = self.room_at(&letter.root).unwrap_or(self.rooms.front());
        self.within(room, |app| {
            if app.agents.current.is_none() && app.agents.draft.is_empty() {
                app.agents.current = Some(id);
            }
        });
        self.check_soon(ctx, id);
        if self.review != Some(id) {
            self.tell(ctx, format!("{} proposes {what}{place}", letter.agent));
        }
        self.call_the_user(ctx);
    }

    /// Something waits for the user, who may be in another window.
    pub fn call_the_user(&self, ctx: &Context) {
        if !ctx.input(|i| i.focused) {
            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
        }
    }

    /// Let the agent know.
    pub fn answer(&mut self, ctx: &Context, letters: &[String], answer: &Answer) {
        let Some(mailbox) = self.outside.mailbox.clone() else { return };
        for id in letters {
            if let Err(e) = mailbox.answer(id, answer.clone()) {
                self.fail(ctx, format!("The agent could not be told what you decided: {e}"));
            }
        }
    }

    // ---- Connecting

    pub fn look_for_agents(&mut self, ctx: &Context) {
        if let Some(computer) = self.outside.computer.clone() {
            self.quietly(ctx, move || Event::Links(computer.links()));
        }
    }

    /// The user has chosen who works here, and the plan starts at once.
    pub fn work_with(&mut self, ctx: &Context, agent: Agent, wish: Wish) {
        self.dialog = None;
        self.let_agent_in(ctx, agent, true);
        self.agents.chosen = self.agents.connected.iter().position(|a| *a == agent).unwrap_or(0);
        if !self.agents.connected.is_empty() {
            self.plan_with_agent(ctx, wish);
        }
    }

    pub fn offer_agents(&mut self, ctx: &Context) {
        self.outside.trouble = None;
        self.dialog = Some(Dialog::Agents);
        self.look_for_agents(ctx);
    }

    /// The user wants this agent to know Chevron, or not any more.
    pub fn change_link(&mut self, ctx: &Context, client: Client, connect: bool) {
        let Some(computer) = self.outside.computer.clone().filter(|_| self.outside.changing.is_none()) else { return };
        self.outside.changing = Some(client);
        self.outside.trouble = None;
        self.job(ctx, move || {
            let result = if connect { computer.connect(client) } else { computer.disconnect(client) };
            Event::Linked { client, result, links: computer.links() }
        });
    }

    pub fn finish_link(&mut self, client: Client, result: Result<(), String>, links: Vec<Link>) {
        self.outside.changing = None;
        self.outside.links = links;
        self.choose_agents();
        self.outside.trouble = result.err().map(|why| (client, why));
    }
}

fn is_from(task: &Task, letter: &Letter) -> bool {
    match &task.who {
        Who::Inside(_) | Who::Elsewhere(_) => letter.by.as_ref() == Some(&task.token),
        Who::Outside(name) => letter.by.is_none() && *name == letter.agent,
    }
}
