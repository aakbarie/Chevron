//! Lets an agent plan the project: the user says what they want, and only has to accept what comes back.

use eframe::egui::Context;

use crate::agent::{Entry, Task};
use crate::app::{App, Dialog, Event};
use crate::board::{Item, Kind};
use crate::explorer::name_of;
use crate::mail::{Answer, Letter, What};
use crate::project::Draft;

/// What should be planned.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Wish {
    /// What the user wants, in their own words. May be empty.
    pub text: String,
    /// The milestone or epic that it is about. `None` for the whole project.
    pub part: Option<String>,
}

/// A conversation that a plan should come from.
pub struct Planner {
    pub task: u64,
    pub wish: Wish,
    pub stage: Stage,
    /// How many messages of the user it has had. One more starts it again.
    asked: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Working,
    /// It has finished, and its last letter may still be on its way.
    Looking,
    Proposed,
    /// It has finished without a plan. What it said last is on the board, as it may be a question.
    Silent,
}

impl Planner {
    pub fn is_busy(&self) -> bool {
        matches!(self.stage, Stage::Working | Stage::Looking)
    }
}

fn asked(task: &Task) -> usize {
    task.entries.iter().filter(|e| matches!(e, Entry::You(_))).count()
}

/// What an agent is asked. The user reads it at the top of the conversation.
fn request(wish: &Wish, item: Option<&Item>) -> String {
    let what = item.map_or("Plan this project for me.".to_owned(), |i| format!("Plan {} “{}” for me.", i.key, i.title));
    let want = match wish.text.trim() {
        "" => String::new(),
        text => format!(" This is what I want: {text}{}", if text.ends_with(['.', '!', '?']) { "" } else { "." }),
    };
    let tasks = "small tasks, each with the points that say when it is done, and with what has to come before it";
    let how = match item {
        Some(i) if i.kind == Kind::Epic => format!("Read it on the board together with its specification, and look at the code. Then propose one plan with propose_plan: {tasks}. All of them belong to {}.", i.key),
        Some(i) => format!("Read the board, the README and the code. Then propose one plan with propose_plan: epics and {tasks}. All of it belongs to {}.", i.key),
        None => format!("Read the README, the code and the board, and look for similar projects in Memory Alpha. Then propose one plan with propose_plan: milestones that people can use, epics where a milestone needs more than a few tasks, and {tasks}."),
    };
    format!(
        "{what}{want}\n\n{how}\n\nWhat is on the board stays there, so build on it. Where something is open, choose what makes the most sense and say so in `why`, so that I only have to accept. \
         This is about the plan alone: change no files, and take no task."
    )
}

impl App {
    /// Ask for a plan. It appears on the board, and nothing is added before the user says so.
    pub fn plan_with_agent(&mut self, ctx: &Context, wish: Wish) {
        if !self.is_here(ctx, "There are boards") {
            return;
        }
        let Some(root) = self.local_root() else {
            return self.tell(ctx, "Open a project first. Its board comes with it.");
        };
        let Some(agent) = self.agent_at_hand() else {
            self.look_for_agents(ctx);
            return self.dialog = Some(Dialog::AskWho { plan: Some(wish) });
        };
        let planners = &mut self.planning.planners;
        if planners.iter().any(|p| p.is_busy() && p.wish.part == wish.part) {
            return self.tell(ctx, format!("{agent} is planning this already"));
        }
        // This one takes the place of an earlier one that came to nothing.
        planners.retain(|p| p.wish.part != wish.part || p.stage == Stage::Proposed);
        let item = wish.part.as_deref().and_then(|k| self.planning.board.get(k));
        let text = request(&wish, item);
        let title = format!("Plan {}", item.map_or(name_of(&root), |i| &i.title));
        // Only this says what it is about. The rest of the request fits any project.
        let about = format!("{} {} {}", name_of(&root), item.map_or(String::new(), |i| format!("{} {}", i.title, i.text)), wish.text);
        let Some(task) = self.ask_anew(ctx, title, &text, about) else { return };
        if self.planning.quick.trim() == wish.text {
            self.planning.quick.clear();
        }
        self.planning.planners.push(Planner { task, wish, stage: Stage::Working, asked: 1 });
        if !self.planning.shown {
            self.show_board(ctx);
        }
    }

    /// Ask what comes next. An empty board asks that by itself.
    pub fn offer_plan(&mut self, ctx: &Context) {
        if !self.planning.shown {
            self.show_board(ctx);
        }
        if self.planning.shown && !self.planning.board.items.is_empty() {
            self.dialog = Some(Dialog::Wish(Wish { part: self.planning.only.clone(), ..Default::default() }));
        }
    }

    /// What an agent plans as soon as this new project is there.
    pub fn first_wish(&self, draft: &Draft) -> Option<Wish> {
        let text = [&draft.goal, &draft.about].into_iter().map(|t| t.trim()).find(|t| !t.is_empty())?;
        // An approved request brings its own plan.
        let wanted = self.settings.plan_projects && draft.request.is_none() && self.agent_at_hand().is_some();
        wanted.then(|| Wish { text: text.to_owned(), part: None })
    }

    /// See how far the agents are that plan this project.
    pub fn follow_planners(&mut self, ctx: &Context) {
        let mut look = Vec::new();
        let tasks = &self.agents.tasks;
        self.planning.planners.retain_mut(|planner| {
            let Some(task) = tasks.iter().find(|t| t.id == planner.task) else { return false };
            let now = asked(task);
            if now > planner.asked {
                (planner.asked, planner.stage) = (now, Stage::Working);
            }
            if planner.stage == Stage::Working && !task.is_busy() {
                planner.stage = Stage::Looking;
                look.push(planner.task);
            }
            true
        });
        for task in look {
            let mailbox = self.outside.mailbox.clone();
            self.quietly(ctx, move || Event::PlannerDone { task, letters: mailbox.map_or(Vec::new(), |m| m.all()) });
        }
    }

    pub fn finish_planner(&mut self, ctx: &Context, id: u64, letters: Vec<Letter>) {
        let Some(task) = self.agents.tasks.iter().find(|t| t.id == id) else { return };
        let name = task.who.name().to_owned();
        let from_it = |l: &Letter| l.by.as_ref() == Some(&task.token) && l.answer == Answer::Waiting && matches!(l.what, What::Plan { .. });
        let proposed = letters.iter().any(from_it);
        let front = self.rooms.front();
        self.within(front, |app| app.receive(ctx, letters));
        let Some(planner) = self.planning.planners.iter_mut().find(|p| p.task == id && p.stage == Stage::Looking) else { return };
        planner.stage = if proposed { Stage::Proposed } else { Stage::Silent };
        if !proposed {
            if !self.planning.shown || self.rooms.is_behind() {
                self.tell(ctx, format!("{name} has not proposed a plan. What it says is on the board."));
            }
            self.call_the_user(ctx);
        }
    }

    pub fn stop_planner(&mut self, id: u64) {
        self.stop(id);
        self.planning.planners.retain(|p| p.task != id);
    }

    /// Go to the conversation, ready to write.
    pub fn answer_agent(&mut self, ctx: &Context, id: u64) {
        self.show_agents(ctx, true);
        self.go_to_task(ctx, Some(id));
        self.agents.focus = true;
    }

    /// The conversation in this window that a letter comes from.
    pub fn talk_of(&self, letter: &Letter) -> Option<u64> {
        self.agents.tasks.iter().find(|t| letter.by.as_ref() == Some(&t.token)).map(|t| t.id)
    }
}

/// What it said last, and whether that is a problem.
pub fn last_words(task: &Task) -> Option<(&str, bool)> {
    task.entries.iter().rev().find_map(|e| match e {
        Entry::Agent(text) => Some((text.trim(), false)),
        Entry::Problem(text) => Some((text.trim(), true)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_says_what_is_wanted_and_what_it_belongs_to() {
        let text = request(&Wish { text: " A report for three clinics ".into(), part: None }, None);
        assert!(text.starts_with("Plan this project for me. This is what I want: A report for three clinics.\n\nRead the README, the code and the board"), "{text}");
        assert!(text.contains("propose one plan with propose_plan: milestones") && text.ends_with("change no files, and take no task."), "{text}");
        let item = |kind| Item { key: "FW-3".into(), kind, title: "Pictures".into(), ..Default::default() };
        let epic = request(&Wish::default(), Some(&item(Kind::Epic)));
        assert!(epic.starts_with("Plan FW-3 “Pictures” for me.\n\nRead it on the board together with its specification") && epic.contains("All of them belong to FW-3."), "{epic}");
        let milestone = request(&Wish { text: "Fast!".into(), part: None }, Some(&item(Kind::Milestone)));
        assert!(milestone.starts_with("Plan FW-3 “Pictures” for me. This is what I want: Fast!\n\n") && milestone.contains("epics and small tasks") && milestone.contains("All of it belongs to FW-3."), "{milestone}");
    }
}
