//! What the board shows about agents that plan: the question at the start, how far a plan is, and the sheet for the next one.

use std::mem::take;

use eframe::egui::{Align, Frame, Key, Label, Layout, Margin, Rect, RichText, Sense, TextEdit, Ui, pos2, vec2};

use crate::agent::{Entry, Task};
use crate::app::App;
use crate::board::{Board, Kind};
use crate::deploy_view::{Reaction, body, buttons, copyable, heading};
use crate::planner::{Planner, Stage, Wish, last_words};
use crate::theme::{self, Kind as Style, Look, button};
use crate::view::{Action, quiet, row};

/// What an agent is told that was started elsewhere.
const PLAN_IT: &str = "Use Chevron to plan this project: read the README and the code, then propose milestones, epics and tasks.";
/// What it said last is a hint. All of it is in the conversation.
const LAST: usize = 320;

fn label(app: &App) -> String {
    app.agent_at_hand().map_or("Plan with an Agent…".into(), |a| format!("Plan with {a}"))
}

fn soft(ui: &mut Ui, look: &Look, text: &str, size: f32) {
    ui.add(Label::new(RichText::new(text).font(theme::body(size)).color(look.soft)).wrap());
}

/// An empty board asks only one question.
pub fn start(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let agent = app.agent_at_hand();
    ui.add_space(18.0);
    ui.scope(|ui| {
        ui.set_max_width(560.0);
        ui.label(RichText::new("What should be ready first?").font(theme::prose(24.0)));
        ui.add_space(6.0);
        let who = agent.unwrap_or("An agent");
        soft(ui, look, &format!("{who} can read the project and propose milestones, epics and tasks for it. You choose what goes on the board. Or make this your first milestone and plan the rest yourself."), 13.5);
        ui.add_space(16.0);
        let hint = RichText::new("Such as: a first version that my team can try").color(look.soft);
        let input = ui.add(TextEdit::singleline(&mut app.planning.quick).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9)).desired_width(f32::INFINITY));
        if take(&mut app.planning.focus) {
            input.request_focus();
        }
        let typed = !app.planning.quick.trim().is_empty();
        let enter = typed && input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add_space(12.0);
        let plan: Action = Box::new(|app, ctx| {
            let text = app.planning.quick.trim().to_owned();
            app.plan_with_agent(ctx, Wish { text, part: None });
        });
        let create: Action = Box::new(|app, ctx| app.add_quickly(ctx, Kind::Milestone));
        // Without an agent, the other way is the one that works right away.
        let (plans, own) = if agent.is_some() { (Style::Main, Style::Plain) } else { (Style::Plain, Style::Main) };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let by_agent = |ui: &mut Ui| button(ui, &label(app), plans).clicked();
            let by_hand = |ui: &mut Ui| ui.add_enabled_ui(typed, |ui| button(ui, "Create Milestone", own)).inner.clicked();
            let (asked, made) = if agent.is_some() { (by_agent(ui), by_hand(ui)) } else { let made = by_hand(ui); (by_agent(ui), made) };
            if asked || enter && agent.is_some() {
                actions.push(plan);
            } else if made || enter {
                actions.push(create);
            }
        });
        // Agents that were started elsewhere only see folders on this computer, and so do the services.
        let near = app.planning.folder.is_local();
        if agent.is_none() && near {
            ui.add_space(34.0);
            soft(ui, look, "An agent that you have started elsewhere can plan it, too. Say this to it:", 12.5);
            ui.add_space(6.0);
            if copyable(ui, look, "instruction", PLAN_IT) {
                ui.ctx().copy_text(PLAN_IT.into());
            }
            ui.add_space(8.0);
            soft(ui, look, "It has to be connected, and started in the folder of this project. You see the plan here before anything is added.", 12.5);
        }
        if app.planning.board.sources.is_empty() && near {
            ui.add_space(26.0);
            soft(ui, look, "Or use a plan that exists already", 12.5);
            ui.add_space(8.0);
            if button(ui, "Connect a Plan…", Style::Plain).on_hover_text("From Azure DevOps, TeamDynamix or Wrike").clicked() {
                actions.push(Box::new(|app, ctx| app.connect_plan(ctx)));
            }
        }
    });
}

/// Whether an agent waits for the user, with a plan or with something else to say.
pub fn waits(app: &App) -> bool {
    !app.plans_here().is_empty() || app.planning.planners.iter().any(|p| p.stage == Stage::Silent)
}

/// The same, or a plan is on its way. Then nothing else asks for one.
pub fn comes(app: &App) -> bool {
    waits(app) || app.planning.planners.iter().any(Planner::is_busy)
}

/// Whether the board knows where to go, but not how to get there.
pub fn needs_tasks(app: &App, board: &Board) -> bool {
    !board.items.is_empty() && board.of(Kind::Task).next().is_none() && !comes(app)
}

/// The first line of a card about a plan, and the place for its buttons. Where there is no room beside the title,
/// that is the line below.
pub fn top(ui: &mut Ui) -> (Rect, Ui) {
    let narrow = ui.available_width() < 480.0;
    let size = vec2(ui.available_width(), 34.0);
    let (line, _) = ui.allocate_exact_size(size, Sense::hover());
    let place = if narrow { ui.allocate_exact_size(size, Sense::hover()).0 } else { line };
    let mut buttons = row(ui, place, Layout::right_to_left(Align::Center));
    buttons.spacing_mut().item_spacing.x = 8.0;
    (line, buttons)
}

/// How much room is left for the title.
pub fn beside(line: Rect, buttons: &Ui) -> f32 {
    let end = if buttons.max_rect().center().y > line.bottom() { line.right() } else { buttons.min_rect().left() - 12.0 };
    end - line.left() - 16.0
}

/// Milestones without a single task: the next step is a plan.
pub fn offer(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    ui.add_space(10.0);
    Frame::new().inner_margin(Margin { left: 5, ..Margin::ZERO }).show(ui, |ui| {
        ui.set_max_width(560.0);
        ui.label(RichText::new("What has to be done for it?").font(theme::prose(22.0)));
        ui.add_space(5.0);
        let who = app.agent_at_hand().unwrap_or("An agent");
        soft(ui, look, &format!("{who} can read the project and propose epics and tasks. You choose what goes on the board."), 13.5);
        ui.add_space(12.0);
        if button(ui, &label(app), Style::Main).clicked() {
            let part = app.planning.only.clone();
            actions.push(Box::new(move |app, ctx| app.plan_with_agent(ctx, Wish { part, ..Default::default() })));
        }
    });
    ui.add_space(22.0);
}

/// The agents that plan this project, and those that ended without a plan.
pub fn progress(app: &App, ui: &mut Ui, look: &Look, board: &Board, actions: &mut Vec<Action>) {
    // Only the first one that waits for the user has a blue button, and only if no plan does.
    let mut main = app.plans_here().is_empty();
    for planner in app.planning.planners.iter().filter(|p| p.stage != Stage::Proposed) {
        let Some(task) = app.agents.tasks.iter().find(|t| t.id == planner.task) else { continue };
        let first = !planner.is_busy() && take(&mut main);
        Frame::NONE.fill(look.side).corner_radius(14.0).inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            one(ui, look, board, planner, task, first, actions);
        });
        ui.add_space(18.0);
    }
}

fn one(ui: &mut Ui, look: &Look, board: &Board, planner: &Planner, task: &Task, first: bool, actions: &mut Vec<Action>) {
    let (id, name) = (task.id, task.who.name());
    let busy = planner.is_busy();
    let last = last_words(task);
    let (line, mut right) = top(ui);
    if busy {
        if button(&mut right, "Stop", Style::Plain).on_hover_text("Stop planning").clicked() {
            actions.push(Box::new(move |app, _| app.stop_planner(id)));
        }
        if quiet(&mut right, look, "Show Conversation").clicked() {
            actions.push(Box::new(move |app, ctx| {
                app.show_agents(ctx, true);
                app.go_to_task(ctx, Some(id));
            }));
        }
    } else {
        // A question wants an answer. After a problem, that would not help.
        let trouble = last.is_some_and(|(_, trouble)| trouble);
        let style = |main: bool| if main && first { Style::Main } else { Style::Plain };
        if button(&mut right, "Answer…", style(!trouble)).on_hover_text("Go on in the conversation").clicked() {
            actions.push(Box::new(move |app, ctx| app.answer_agent(ctx, id)));
        }
        if button(&mut right, "Try Again", style(trouble)).clicked() {
            let wish = planner.wish.clone();
            actions.push(Box::new(move |app, ctx| app.plan_with_agent(ctx, wish)));
        }
        if quiet(&mut right, look, "Hide").clicked() {
            actions.push(Box::new(move |app, _| app.planning.planners.retain(|p| p.task != id)));
        }
    }
    let limit = beside(line, &right);
    let part = planner.wish.part.as_deref().and_then(|k| board.get(k)).map_or(String::new(), |i| format!(" {}", i.title));
    let title = if busy { format!("{name} is planning{part}") } else { format!("{name} has not proposed a plan") };
    ui.painter().circle_filled(line.left_center() + vec2(4.0, 0.0), 3.5, if busy { look.working } else { look.spark });
    theme::write(ui.painter(), pos2(line.left() + 16.0, line.center().y), &title, theme::strong(14.0), look.text, limit);
    if busy {
        let step = task.entries.iter().rev().find_map(|e| if let Entry::Step(text) = e { Some(text.as_str()) } else { None });
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.add(Label::new(RichText::new(step.unwrap_or("One moment…")).font(theme::body(12.5)).color(look.soft)).truncate());
        });
    } else if let Some((said, trouble)) = last {
        let end = said.char_indices().nth(LAST).map_or(said.len(), |(at, _)| at);
        let said = if end < said.len() { format!("{}…", said[..end].trim_end()) } else { said.to_owned() };
        Frame::new().inner_margin(Margin { left: 16, right: 0, top: 2, bottom: 4 }).show(ui, |ui| {
            let text = RichText::new(said).font(theme::prose(17.0)).line_height(Some(23.0));
            ui.add(Label::new(if trouble { text.color(look.danger) } else { text }).wrap());
        });
    }
}

/// What the next plan should be about.
pub fn sheet(app: &App, ui: &mut Ui, look: &Look, wish: &mut Wish) -> Reaction {
    let part = wish.part.as_deref().and_then(|k| app.planning.board.get(k));
    let title = part.map_or("What comes next?".into(), |i| format!("Plan {}", i.title));
    let who = app.agent_at_hand().unwrap_or("The agent");
    heading(ui, look, &title, &format!("{who} reads the project and its board, and proposes what is missing. You choose what goes on the board."));
    ui.add_space(12.0);
    body(ui, |ui| {
        let hint = RichText::new("What should be possible afterwards? You can leave this empty.").color(look.soft);
        let input = ui.add(TextEdit::multiline(&mut wish.text).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9)).desired_rows(3).desired_width(f32::INFINITY));
        if ui.memory(|m| m.focused().is_none()) {
            input.request_focus();
        }
    });
    let wish = Wish { text: wish.text.trim().to_owned(), part: wish.part.clone() };
    buttons(ui, Some((&label(app), true, Box::new(move |app, ctx| app.plan_with_agent(ctx, wish)))), "Cancel", vec![])
}
