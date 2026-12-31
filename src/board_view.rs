//! The page with the board, and the sheet for one item on it.

use chrono::{Local, NaiveDate};
use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, Frame, Id, Key, Label, Layout, Margin, Popup, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui,
    UiBuilder, pos2, vec2,
};

use crate::agent::Agent;
use crate::app::App;
use crate::board::{Board, Item, Kind, State};
use crate::deploy_view::{Reaction, body, buttons, copyable, small};
use crate::errand_view;
use crate::memory_view::plural;
use crate::planner::Wish;
use crate::planner_view;
use crate::planning::Card;
use crate::rooms_view;
use crate::services::count_waiting;
use crate::source::{self, Service};
use crate::spec;
use crate::theme::{self, Kind as Style, Look, button, describe};
use crate::view::{self, Action, folder_name, quiet, row};

const GAP: f32 = 12.0;
/// Columns get no narrower than this. They scroll sideways instead.
const NARROW: f32 = 148.0;
const HEAD: f32 = 38.0;
const FIELD: f32 = 36.0;

/// A card on its way: its project and its key.
#[derive(Clone)]
pub struct Dragged(pub String, pub String);

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let board = app.planning.board.clone();
    ScrollArea::vertical().id_salt(rooms_view::own(app, "board")).auto_shrink(false).show(ui, |ui| {
        let area = ui.available_rect_before_wrap();
        let side: f32 = if area.width() < 760.0 { 16.0 } else { 30.0 };
        let column = area.shrink2(vec2(side.min(area.width() / 2.0), 0.0));
        ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            heading(app, ui, look, &board, &mut actions);
            plans(app, ui, look, &board, &mut actions);
            planner_view::progress(app, ui, look, &board, &mut actions);
            for at in app.plans_here() {
                plan(app, ui, look, at, &mut actions);
            }
            if app.planning.trouble.is_some() {
                trouble(app, ui, look, &mut actions);
            }
            if board.items.is_empty() && app.planning.is_on_its_way() {
                if app.planning.trouble.is_none() {
                    ui.add_space(18.0);
                    small(ui, "Reading the board…", look.soft);
                }
            } else if board.items.is_empty() {
                if !planner_view::comes(app) {
                    planner_view::start(app, ui, look, &mut actions);
                }
            } else {
                milestones(app, ui, look, &board, &mut actions);
                epics(app, ui, look, &board, &mut actions);
                if planner_view::needs_tasks(app, &board) {
                    planner_view::offer(app, ui, look, &mut actions);
                }
                ScrollArea::horizontal().id_salt(rooms_view::own(app, "columns")).auto_shrink([false, true]).show(ui, |ui| columns(app, ui, look, &board, &mut actions));
            }
            ui.add_space(28.0);
        });
    });
    for action in actions {
        action(app, &ctx);
    }
    if app.planning.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

fn heading(app: &App, ui: &mut Ui, look: &Look, board: &Board, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
    let mut right = row(ui, Rect::from_min_size(pos2(rect.left(), rect.top() + 22.0), vec2(rect.width(), 40.0)), Layout::right_to_left(Align::Center));
    if !board.items.is_empty() {
        // One thing at a time: a plan comes first.
        let first = if planner_view::needs_tasks(app, board) || planner_view::waits(app) { Style::Plain } else { Style::Main };
        if button(&mut right, "New Task…", first).clicked() {
            actions.push(Box::new(|app, ctx| app.offer_card(ctx, Kind::Task)));
        }
        right.add_space(4.0);
        for kind in [Kind::Epic, Kind::Milestone] {
            if quiet(&mut right, look, &format!("New {}…", kind.name())).clicked() {
                actions.push(Box::new(move |app, ctx| app.offer_card(ctx, kind)));
            }
        }
        if quiet(&mut right, look, "Plan…").on_hover_text("Let an agent propose what comes next").clicked() {
            actions.push(Box::new(|app, ctx| app.offer_plan(ctx)));
        }
    }
    let limit = right.min_rect().left() - rect.left() - 12.0;
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 40.0), "Board", theme::title(36.0), look.text, limit);
    let tasks = board.of(Kind::Task).count();
    let count = |state: State| board.column(state).count();
    let mut detail = folder_name(&app.planning.root).to_owned();
    if tasks > 0 {
        detail += &format!("  ·  {} of {} done", count(State::Done), plural(tasks, "task"));
    }
    if count(State::Review) > 0 {
        detail += &format!("  ·  {} to look at", count(State::Review));
    }
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 74.0), &detail, theme::body(13.0), look.soft, limit);
}

/// The server can't be reached. What was read before stays on show.
fn trouble(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let (Some(why), host) = (&app.planning.trouble, app.host().unwrap_or("the server")) else { return };
    Frame::NONE.fill(look.side).corner_radius(14.0).inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let (line, mut right) = planner_view::top(ui);
        let first = if app.planning.board.items.is_empty() { Style::Main } else { Style::Plain };
        if button(&mut right, "Try Again", first).clicked() {
            actions.push(Box::new(|app, ctx| app.try_board(ctx)));
        }
        let limit = planner_view::beside(line, &right);
        let what = if app.planning.is_on_its_way() { "The board could not be read" } else { "This may not be up to date" };
        theme::write(ui.painter(), line.left_center(), what, theme::strong(14.0), look.text, limit);
        ui.add(Label::new(RichText::new(format!("It is on {host}. {why}")).font(theme::body(12.5)).color(look.soft)).wrap());
    });
    ui.add_space(18.0);
}

/// Where the plan of this board is kept as well, and how fresh it is.
fn plans(app: &mut App, ui: &mut Ui, look: &Look, board: &Board, actions: &mut Vec<Action>) {
    if board.sources.is_empty() {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let line = Rect::from_min_size(rect.min - vec2(0.0, 8.0), vec2(rect.width(), 32.0));
    let mut right = row(ui, line, Layout::right_to_left(Align::Center));
    let root = app.planning.root.clone();
    let waiting = count_waiting(board);
    if waiting > 0 {
        let root = root.clone();
        if button(&mut right, &format!("Send {}…", plural(waiting, "Change")), Style::Plain).clicked() {
            actions.push(Box::new(move |app, ctx| app.offer_changes(ctx, Some(root))));
        }
        right.add_space(4.0);
    }
    let locked = board.sources.iter().find(|s| !app.is_signed_in(s.service, &s.server));
    let expired = app.services.trouble.iter().find(|t| t.sign_in && board.sources.iter().any(|s| s.service == t.service));
    if let Some((service, server)) = locked.map(|s| (s.service, Some(s.server.clone()))).or(expired.map(|t| (t.service, None))) {
        if quiet(&mut right, look, "Sign In…").on_hover_text(format!("To {}", service.name())).clicked() {
            actions.push(Box::new(move |app, _| app.offer_sign_in(service, server)));
        }
    } else if !app.services.running.is_empty() {
        right.label(RichText::new("Updating…").font(theme::body(12.5)).color(look.soft));
    } else {
        let when = board.sources.iter().filter_map(|s| app.updated(s.service, &root)).next();
        if quiet(&mut right, look, "Update").on_hover_text(when.unwrap_or("Not updated yet".into())).clicked() {
            actions.push(Box::new(move |app, ctx| app.update_these(ctx, vec![root], true)));
        }
    }
    let limit = right.min_rect().left() - line.left() - 12.0;
    let names: Vec<String> = board.sources.iter().map(|s| format!("{} in {}", s.name, s.service.name())).collect();
    let text = theme::set(ui.painter(), &format!("In step with {}", names.join(" and ")), theme::body(13.0), look.soft, limit);
    let place = Rect::from_min_size(pos2(line.left(), line.center().y - 13.0), vec2(text.size().x + 18.0, 26.0));
    let menu = ui.interact(place, Id::unique("plans of this board"), Sense::click());
    describe(&menu, false, "Plans of This Board");
    let ink = if menu.hovered() || menu.has_focus() { look.text } else { look.soft };
    ui.painter().galley_with_override_text_color(pos2(line.left(), line.center().y - text.size().y / 2.0), text.clone(), ink);
    theme::disclosure(ui.painter(), pos2(line.left() + text.size().x + 10.0, line.center().y + 1.0), 1.0, ink);
    view::menu(&menu, |ui| {
        for source in &board.sources {
            if ui.button(format!("Disconnect {}", source.name)).on_hover_text("Everything on the board stays, but it is not updated any more").clicked() {
                let (root, source) = (app.planning.root.clone(), source.clone());
                actions.push(Box::new(move |app, ctx| app.disconnect_plan(ctx, root, source)));
            }
        }
        ui.separator();
        if ui.button("Connect Another Plan…").clicked() {
            actions.push(Box::new(|app, ctx| app.connect_plan(ctx)));
        }
    });
}

/// What an agent is told that was started elsewhere.
pub fn work_on(key: &str) -> String {
    format!("Use Chevron to work on {key}: take the task, propose the changes for it, and hand it over for review.")
}

// ---- A plan from an agent

fn plan(app: &mut App, ui: &mut Ui, look: &Look, at: usize, actions: &mut Vec<Action>) {
    let talk = app.planning.plans.get(at).and_then(|p| app.talk_of(&p.letter));
    let Some(plan) = app.planning.plans.get_mut(at) else { return };
    let id = plan.letter.id.clone();
    let frame = Frame::NONE.fill(look.side).corner_radius(14.0).inner_margin(Margin::symmetric(18, 14));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let chosen = plan.chosen.iter().filter(|c| **c).count();
        let (line, mut right) = planner_view::top(ui);
        if right.add_enabled_ui(chosen > 0, |ui| button(ui, &format!("Add {chosen} to Board"), Style::Main)).inner.clicked() {
            let id = id.clone();
            actions.push(Box::new(move |app, ctx| app.decide_plan(ctx, &id, true)));
        }
        if button(&mut right, "Reject Plan", Style::Plain).clicked() {
            let id = id.clone();
            actions.push(Box::new(move |app, ctx| app.decide_plan(ctx, &id, false)));
        }
        if let Some(talk) = talk
            && quiet(&mut right, look, "Ask for Changes…").on_hover_text("Say what should be different. The new plan takes the place of this one.").clicked()
        {
            actions.push(Box::new(move |app, ctx| app.answer_agent(ctx, talk)));
        }
        let limit = planner_view::beside(line, &right);
        ui.painter().circle_filled(line.left_center() + vec2(4.0, 0.0), 3.5, look.spark);
        theme::write(ui.painter(), line.left_center() + vec2(16.0, 0.0), &format!("{} proposes a plan", plan.letter.agent), theme::strong(14.0), look.text, limit);
        if !plan.letter.why.is_empty() {
            ui.add(Label::new(RichText::new(&plan.letter.why).font(theme::prose(17.0)).line_height(Some(23.0))).wrap());
        }
        ui.add_space(8.0);
        // Milestones first, and each part below what it belongs to.
        for (i, depth) in outline(&plan.ideas) {
            let idea = &plan.ideas[i];
            let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
            describe(&response, plan.chosen[i], &format!("Include {}", idea.title));
            let left = line.left() + depth as f32 * 22.0;
            tick(ui, look, pos2(left + 8.0, line.center().y), plan.chosen[i]);
            let font = if idea.kind == Kind::Task { theme::body(13.5) } else { theme::strong(13.5) };
            let colour = if plan.chosen[i] { look.text } else { look.soft };
            let end = theme::write(ui.painter(), pos2(left + 26.0, line.center().y), &idea.title, font, colour, line.right() - left - 110.0);
            let detail = match (idea.kind, idea.done_when.len()) {
                (Kind::Task, 0) => String::new(),
                (Kind::Task, n) => plural(n, "point"),
                (kind, _) => kind.name().to_owned(),
            };
            theme::write(ui.painter(), pos2(end + 10.0, line.center().y), &detail, theme::body(12.0), look.soft, (line.right() - end - 10.0).max(0.0));
            let open = Id::unique(("idea", &id, i));
            let mut shown = ui.data(|d| d.get_temp(open)).unwrap_or(false);
            let more = !idea.text.is_empty() || !idea.done_when.is_empty();
            if more {
                let arrow = Rect::from_center_size(pos2(line.right() - 12.0, line.center().y), vec2(24.0, 24.0));
                let press = ui.interact(arrow, open.with("arrow"), Sense::click());
                describe(&press, shown, &format!("Details of {}", idea.title));
                if press.clicked() {
                    shown = !shown;
                    ui.data_mut(|d| d.insert_temp(open, shown));
                }
                theme::disclosure(ui.painter(), arrow.center(), if shown { 1.0 } else { 0.0 }, look.soft);
            }
            if response.clicked() {
                plan.chosen[i] = !plan.chosen[i];
            }
            if shown && more {
                Frame::NONE.inner_margin(Margin { left: (left - line.left()) as i8 + 26, right: 12, top: 0, bottom: 8 }).show(ui, |ui| {
                    if !idea.text.is_empty() {
                        ui.add(Label::new(RichText::new(&idea.text).font(theme::body(12.5)).color(look.soft)).wrap());
                    }
                    for point in &idea.done_when {
                        ui.add(Label::new(RichText::new(format!("•  {point}")).font(theme::body(12.5)).color(look.soft)).wrap());
                    }
                });
            }
        }
    });
    ui.add_space(18.0);
}

/// The ideas of a plan in reading order, with how deep they lie.
fn outline(ideas: &[crate::board::Idea]) -> Vec<(usize, usize)> {
    fn below(ideas: &[crate::board::Idea], parent: Option<&str>, depth: usize, out: &mut Vec<(usize, usize)>) {
        for (i, idea) in ideas.iter().enumerate() {
            let place = idea.part_of.as_deref().filter(|p| ideas.iter().any(|o| o.id == *p));
            if place == parent && !out.iter().any(|o| o.0 == i) {
                out.push((i, depth));
                if !idea.id.is_empty() {
                    below(ideas, Some(&idea.id), depth + 1, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    below(ideas, None, 0, &mut out);
    out
}

pub fn tick(ui: &Ui, look: &Look, at: egui::Pos2, on: bool) {
    let rect = Rect::from_center_size(at, vec2(16.0, 16.0));
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 5.0, look.accent);
        p.line(vec![at + vec2(-3.6, 0.2), at + vec2(-1.0, 3.0), at + vec2(3.8, -2.8)], Stroke::new(1.7, look.on_accent));
    } else {
        p.rect_stroke(rect.shrink(0.5), 5.0, Stroke::new(1.2, look.faint), StrokeKind::Inside);
    }
}

// ---- Milestones and epics

/// When something is due, and whether that has passed.
pub fn due(date: NaiveDate) -> (String, bool) {
    let today = Local::now().date_naive();
    let text = match (date - today).num_days() {
        0 => "Due today".into(),
        1 => "Due tomorrow".into(),
        _ if date.format("%Y").to_string() == today.format("%Y").to_string() => date.format("Due %b %-d").to_string(),
        _ => date.format("Due %b %-d, %Y").to_string(),
    };
    (text, date < today)
}

/// Plans from elsewhere can have a hundred of these, which would leave no room for the tasks. So only some are
/// on show at first: those that are not finished, and the chosen one. `more` turns the others on and off.
struct Few<'a> {
    items: Vec<&'a Item>,
    hidden: usize,
    id: Id,
    all: bool,
}

impl<'a> Few<'a> {
    fn new(app: &App, ui: &Ui, mut items: Vec<&'a Item>, most: usize, done: impl Fn(&Item) -> bool) -> Self {
        let id = Id::unique(("all of them", &app.planning.root, most));
        let all = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        let count = items.len();
        if count > most && !all {
            let mut room = most;
            items.retain(|i| {
                let fits = room > 0 && !done(i);
                room -= fits as usize;
                fits || app.planning.only.as_ref() == Some(&i.key)
            });
        }
        Self { hidden: count - items.len(), items, id, all: all && count > most }
    }

    fn more(&self, ui: &mut Ui, look: &Look, what: &str) {
        let label = if self.all { format!("Show Fewer {what}s") } else { format!("Show {}", plural(self.hidden, &format!("More {what}"))) };
        if (self.all || self.hidden > 0) && quiet(ui, look, &label).clicked() {
            ui.data_mut(|d| d.insert_temp(self.id, !self.all));
        }
    }
}

fn milestones(app: &App, ui: &mut Ui, look: &Look, board: &Board, actions: &mut Vec<Action>) {
    let all: Vec<&Item> = board.of(Kind::Milestone).collect();
    if all.is_empty() {
        return;
    }
    let progress = board.all_progress();
    let few = Few::new(app, ui, all, 6, |i| progress.get(i.key.as_str()).is_some_and(|(done, all)| done == all));
    let all = &few.items;
    let across = ((ui.available_width() + GAP) / (210.0 + GAP)).floor().clamp(1.0, all.len().max(1) as f32);
    let width = ((ui.available_width() + GAP) / across - GAP).min(330.0);
    for line in all.chunks(across as usize) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for item in line {
                let (rect, response) = ui.allocate_exact_size(vec2(width, 72.0), Sense::click());
                let chosen = app.planning.only.as_deref() == Some(&item.key);
                let (done, count) = progress.get(item.key.as_str()).copied().unwrap_or_default();
                describe(&response, chosen, &format!("Milestone {}", item.title));
                let p = ui.painter();
                if chosen || response.hovered() || response.has_focus() {
                    p.rect_filled(rect, 11.0, if chosen { look.fill } else { look.hover });
                }
                let inner = rect.shrink2(vec2(12.0, 0.0));
                theme::write(p, pos2(inner.left(), rect.top() + 21.0), &item.title, theme::prose(20.0), look.text, inner.width());
                let bar = Rect::from_min_size(pos2(inner.left(), rect.top() + 39.0), vec2(inner.width(), 3.0));
                p.rect_filled(bar, 1.5, look.line);
                if done > 0 {
                    let part = done as f32 / count.max(1) as f32;
                    p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * part, 3.0)), 1.5, if done == count { look.code.string } else { look.accent });
                }
                let left = if count == 0 { "No tasks yet".to_owned() } else { format!("{done} of {count}") };
                let y = rect.top() + 56.0;
                let end = theme::write(p, pos2(inner.left(), y), &left, theme::body(12.0), look.soft, inner.width());
                if let Some(date) = item.due.filter(|_| !(count > 0 && done == count)) {
                    let (text, late) = due(date);
                    let text = theme::set(p, &text, theme::body(12.0), if late { look.danger } else { look.soft }, inner.right() - end - 8.0);
                    p.galley(pos2(inner.right() - text.size().x, y - text.size().y / 2.0), text, look.soft);
                }
                if response.clicked() {
                    only(&item.key, chosen, actions);
                }
            }
        });
        ui.add_space(8.0);
    }
    if few.all || few.hidden > 0 {
        ui.horizontal(|ui| {
            ui.add_space(5.0);
            few.more(ui, look, "Milestone");
        });
    }
    ui.add_space(6.0);
}

fn only(key: &str, chosen: bool, actions: &mut Vec<Action>) {
    let key = Some(key.to_owned()).filter(|_| !chosen);
    actions.push(Box::new(move |app, _| app.planning.only = key));
}

fn epics(app: &App, ui: &mut Ui, look: &Look, board: &Board, actions: &mut Vec<Action>) {
    let current = app.planning.only.as_deref().and_then(|k| board.get(k));
    // The epics of the chosen milestone, or those beside the chosen epic.
    let inside = current.and_then(|c| if c.kind == Kind::Milestone { Some(c.key.as_str()) } else { c.part_of.as_deref() });
    let all: Vec<&Item> = board.of(Kind::Epic).filter(|e| inside.is_none_or(|k| board.belongs_to(e, k))).collect();
    let progress = board.all_progress();
    if all.is_empty() && current.is_none() {
        return;
    }
    let few = Few::new(app, ui, all, 12, |i| progress.get(i.key.as_str()).is_some_and(|(done, all)| done == all));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for item in &few.items {
            let chosen = app.planning.only.as_deref() == Some(&item.key);
            let (done, count) = progress.get(item.key.as_str()).copied().unwrap_or_default();
            let title = theme::set(ui.painter(), &item.title, theme::strong(12.5), if chosen { look.on_accent } else { look.text }, 220.0);
            let number = theme::set(ui.painter(), &format!("{done}/{count}"), theme::body(12.0), if chosen { look.on_accent } else { look.soft }, 60.0);
            let (rect, response) = ui.allocate_exact_size(vec2(title.size().x + number.size().x + 32.0, 28.0), Sense::click());
            describe(&response, chosen, &format!("Epic {}", item.title));
            let p = ui.painter();
            p.rect_filled(rect, 14.0, if chosen { look.accent } else if response.hovered() || response.has_focus() { look.fill } else { look.side });
            let y = |g: &egui::Galley| rect.center().y - g.size().y / 2.0;
            p.galley(pos2(rect.left() + 12.0, y(&title)), title.clone(), look.text);
            p.galley(pos2(rect.left() + 20.0 + title.size().x, y(&number)), number, look.soft);
            if response.clicked() {
                only(&item.key, chosen, actions);
            }
        }
        few.more(ui, look, "Epic");
        if let Some(item) = current {
            let key = item.key.clone();
            if quiet(ui, look, &format!("Edit {}…", item.kind.name())).clicked() {
                actions.push(Box::new(move |app, _| app.open_card(&key)));
            }
            let label = app.agent_at_hand().map_or("Ask an Agent to Plan It…".into(), |a| format!("Ask {a} to Plan It"));
            if quiet(ui, look, &label).on_hover_text("You see the tasks here first, and choose what is added").clicked() {
                let part = Some(item.key.clone());
                actions.push(Box::new(move |app, ctx| app.plan_with_agent(ctx, Wish { part, ..Default::default() })));
            }
            if quiet(ui, look, "Show Everything").clicked() {
                actions.push(Box::new(|app, _| app.planning.only = None));
            }
        }
    });
    if let Some(epic) = current.filter(|c| c.kind == Kind::Epic) {
        specification(app, ui, look, board, epic, actions);
    }
    ui.add_space(14.0);
}

/// What the chosen epic is for, and the way to the page that says so.
fn specification(app: &App, ui: &mut Ui, look: &Look, board: &Board, epic: &Item, actions: &mut Vec<Action>) {
    let page = board.spec(&epic.key);
    let written = page.is_some_and(|p| spec::written(p).is_some());
    ui.add_space(14.0);
    Frame::new().inner_margin(Margin { left: 5, ..Margin::ZERO }).show(ui, |ui| {
        ui.set_max_width(620.0);
        let (text, colour) = match page.and_then(spec::purpose) {
            Some(text) => (text, look.text),
            None => (format!("What is {} for? One page answers that, and agents get it with every task.", epic.title), look.soft),
        };
        let text = if text.chars().count() > 240 { text.chars().take(238).chain(['…']).collect() } else { text };
        ui.add(Label::new(RichText::new(text).font(theme::prose(18.0)).color(colour)).wrap());
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(-2.0);
        let key = epic.key.clone();
        if quiet(ui, look, if page.is_some() { "Open Specification" } else { "Write Specification" }).clicked() {
            actions.push(Box::new(move |app, ctx| app.open_spec(ctx, &key)));
        }
        if !written {
            let words = spec::write_it(&epic.key);
            let label = app.agent_at_hand().map_or_else(|| "Copy the Request for an Agent".into(), |a| format!("Ask {a} to Write It"));
            if quiet(ui, look, &label).on_hover_text(&words).clicked() {
                actions.push(Box::new(move |app, ctx| app.say_to_agent(ctx, words)));
            }
        }
    });
}

// ---- Columns

fn columns(app: &mut App, ui: &mut Ui, look: &Look, board: &Board, actions: &mut Vec<Action>) {
    let only = app.planning.only.clone();
    let shown = |item: &&Item| only.as_deref().is_none_or(|k| board.belongs_to(item, k));
    let gap = if ui.available_width() < 700.0 { 8.0 } else { GAP };
    let width = ((ui.available_width() - gap * 3.0) / 4.0).max(NARROW);
    let lists = State::ALL.map(|state| {
        let mut list: Vec<Face> = board.column(state).filter(shown).map(|item| Face::new(app, ui, look, board, item, width - 16.0, None)).collect();
        if state == State::Done {
            // What was finished last is the most interesting.
            list.reverse();
        }
        list
    });
    let tall = |i: usize| HEAD + if i == 0 { FIELD + 8.0 } else { 0.0 } + lists[i].iter().map(|f| f.tall + 8.0).sum::<f32>() + 8.0;
    let left = ui.ctx().content_rect().bottom() - ui.cursor().top() - 64.0;
    let height = (0..4).map(tall).fold(left.max(160.0), f32::max);
    let (area, _) = ui.allocate_exact_size(vec2(width * 4.0 + gap * 3.0, height), Sense::hover());
    let dragged = egui::DragAndDrop::payload::<Dragged>(ui.ctx());
    for (i, (state, list)) in State::ALL.into_iter().zip(&lists).enumerate() {
        let rect = Rect::from_min_size(area.min + vec2(i as f32 * (width + gap), 0.0), vec2(width, height));
        ui.painter().rect_filled(rect, 13.0, look.side);
        let end = theme::write(ui.painter(), pos2(rect.left() + 14.0, rect.top() + 20.0), state.name(), theme::strong(13.5), look.text, width - 50.0);
        theme::write(ui.painter(), pos2(end + 8.0, rect.top() + 20.0), &list.len().to_string(), theme::body(12.5), look.soft, 40.0);
        let mut y = rect.top() + HEAD;
        if i == 0 {
            let field = Rect::from_min_size(pos2(rect.left() + 8.0, y), vec2(width - 16.0, FIELD));
            quick(app, ui, look, field, actions);
            y += FIELD + 8.0;
        }
        // The place where a card would land, among those that stay.
        let pointer = ui.ctx().pointer_interact_pos().filter(|p| rect.contains(*p));
        let mut landing = None;
        let staying: Vec<&Face> = list.iter().filter(|f| dragged.as_ref().is_none_or(|d| d.1 != f.item.key)).collect();
        if let (Some(at), Some(_)) = (pointer, &dragged) {
            let mut edge = y;
            let mut index = 0;
            for face in list {
                if at.y > edge + face.tall / 2.0 && staying.iter().any(|s| s.item.key == face.item.key) {
                    index += 1;
                }
                edge += face.tall + 8.0;
            }
            landing = Some(index);
        }
        let mut index = 0;
        for face in list {
            let place = Rect::from_min_size(pos2(rect.left() + 8.0, y), vec2(width - 16.0, face.tall));
            let away = dragged.as_ref().is_some_and(|d| d.1 == face.item.key);
            if landing == Some(index) && !away {
                ui.painter().hline(place.x_range(), place.top() - 4.0, Stroke::new(2.0, look.accent));
            }
            index += !away as usize;
            card(ui, look, place, face, away, actions);
            y += face.tall + 8.0;
        }
        if landing == Some(index) {
            ui.painter().hline(rect.shrink(8.0).x_range(), y - 4.0, Stroke::new(2.0, look.accent));
        }
        if let (Some(at), Some(d)) = (landing, dragged.as_ref().filter(|_| ui.input(|i| i.pointer.any_released()))) {
            egui::DragAndDrop::clear_payload(ui.ctx());
            let order = |at: Option<usize>| at.and_then(|i| staying.get(i)).map(|f| f.item.order);
            let (mut before, mut after) = (order(at.checked_sub(1)), order(Some(at)));
            if state == State::Done {
                std::mem::swap(&mut before, &mut after);
            }
            let order = match (before, after) {
                (Some(a), Some(b)) => (a + b) / 2.0,
                (Some(a), None) => a + 1.0,
                (None, Some(b)) => b - 1.0,
                (None, None) => 1.0,
            };
            let key = d.1.clone();
            actions.push(Box::new(move |app, ctx| app.move_item(ctx, &key, state, order)));
        }
    }
}

fn quick(app: &mut App, ui: &mut Ui, look: &Look, rect: Rect, actions: &mut Vec<Action>) {
    ui.painter().rect_filled(rect, 9.0, look.card);
    let hint = RichText::new("Add a task…").color(look.soft).font(theme::body(13.0));
    let input = TextEdit::singleline(&mut app.planning.quick).id(Id::unique("quick task")).hint_text(hint).font(theme::body(13.0)).frame(Frame::NONE).align(Align2::LEFT_CENTER);
    let input = ui.put(rect.shrink2(vec2(11.0, 4.0)), input);
    if std::mem::take(&mut app.planning.focus) {
        input.request_focus();
    }
    if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        actions.push(Box::new(|app, ctx| app.add_quickly(ctx, Kind::Task)));
    }
}

/// A card, laid out and ready to paint.
pub struct Face {
    pub item: Item,
    /// Its project, on a board with several of them.
    root: Option<String>,
    title: std::sync::Arc<egui::Galley>,
    /// Lines below the title: a dot, the text and its colour.
    lines: Vec<(Option<Color32>, String, Color32)>,
    points: String,
    pub tall: f32,
}

impl Face {
    pub fn new(app: &App, ui: &Ui, look: &Look, board: &Board, item: &Item, width: f32, root: Option<&str>) -> Self {
        let short: String = if item.title.chars().count() > 110 { item.title.chars().take(108).chain(['…']).collect() } else { item.title.clone() };
        let ink = if item.state == State::Done { look.soft } else { look.text };
        let title = ui.painter().layout(short, theme::strong(13.0), ink, (width - 24.0).max(20.0));
        let epic = board.above(item).first().map(|p| p.title.clone()).filter(|_| app.planning.only.as_ref() != item.part_of.as_ref());
        // Among several projects, which one it is says more.
        let place = root.map_or(epic, |r| Some(folder_name(r).to_owned()));
        let mut lines = vec![(None, [Some(item.key.clone()), place].into_iter().flatten().collect::<Vec<_>>().join("  ·  "), look.soft)];
        if item.state != State::Done {
            let waits = board.waits_for(item);
            if let Some((_, n)) = app.changes_for(root.unwrap_or(&app.planning.root), &item.key) {
                lines.push((Some(look.spark), format!("{} to review", plural(n, "change")), look.text));
            } else if !waits.is_empty() {
                lines.push((None, format!("Waits for {}", waits.iter().map(|i| i.key.as_str()).collect::<Vec<_>>().join(", ")), look.soft));
            }
            if let Some(who) = &item.who {
                let agent = Agent::ALL.iter().any(|a| a.name() == who) || app.settings.elsewhere.iter().any(|c| c.name == *who);
                let dot = match item.state {
                    State::Review => Some(look.spark),
                    State::Doing if agent => Some(look.accent),
                    _ => None,
                };
                lines.push((dot, who.clone(), look.soft));
            }
            if let Some((text, late)) = item.due.map(due) {
                lines.push((None, text, if late { look.danger } else { look.soft }));
            }
        }
        let done = item.points.iter().filter(|p| p.0).count();
        let points = if item.points.is_empty() || item.state == State::Done { String::new() } else { format!("{done}/{}", item.points.len()) };
        let tall = title.size().y + 24.0 + lines.len() as f32 * 17.0;
        Self { item: item.clone(), root: root.map(str::to_owned), title, lines, points, tall }
    }
}

pub fn card(ui: &mut Ui, look: &Look, rect: Rect, face: &Face, away: bool, actions: &mut Vec<Action>) {
    let item = &face.item;
    let response = ui.interact(rect, Id::unique(("card", &face.root, &item.key)), Sense::click_and_drag());
    let waits = face.lines.iter().skip(1).map(|l| format!(", {}", l.1)).collect::<String>();
    describe(&response, false, &format!("{} {}{waits}", item.key, item.title));
    if response.drag_started() {
        response.dnd_set_drag_payload(Dragged(face.root.clone().unwrap_or_default(), item.key.clone()));
    }
    if response.clicked() {
        let key = item.key.clone();
        actions.push(match face.root.clone() {
            Some(root) => Box::new(move |app, ctx| app.open_board_of(ctx, root, Some(key))),
            None => Box::new(move |app, _| app.open_card(&key)),
        });
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, 10.0, if away { look.side } else { look.card });
        let near = response.hovered() || response.has_focus();
        p.rect_stroke(rect, 10.0, Stroke::new(1.0, if near { look.faint } else { look.line }), StrokeKind::Inside);
        if !away {
            paint(p, look, rect, face);
        }
    }
    if response.dragged()
        && let Some(at) = ui.ctx().pointer_latest_pos()
    {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("dragged card")));
        let rect = Rect::from_min_size(at - vec2(20.0, 14.0), rect.size());
        p.add(ui.ctx().global_style().visuals.popup_shadow.as_shape(rect, 10.0));
        p.rect_filled(rect, 10.0, look.card);
        paint(&p, look, rect, face);
    }
}

fn paint(p: &egui::Painter, look: &Look, rect: Rect, face: &Face) {
    let left = rect.left() + 12.0;
    p.galley(pos2(left, rect.top() + 10.0), face.title.clone(), look.text);
    let mut y = rect.top() + 10.0 + face.title.size().y + 11.0;
    for (i, (dot, text, colour)) in face.lines.iter().enumerate() {
        let points = if i == 0 { face.points.as_str() } else { "" };
        let end = theme::set(p, points, theme::body(11.5), look.soft, 50.0);
        let right = rect.right() - 12.0 - end.size().x;
        p.galley(pos2(right, y - end.size().y / 2.0), end, look.soft);
        let mut x = left;
        if let Some(dot) = dot {
            p.circle_filled(pos2(x + 3.0, y), 3.0, *dot);
            x += 11.0;
        }
        theme::write(p, pos2(x, y), text, theme::body(11.5), *colour, right - x - 6.0);
        y += 17.0;
    }
}

// ---- One item

pub fn sheet(app: &App, ui: &mut Ui, look: &Look, card: &mut Card) -> Reaction {
    let board = app.planning.board.clone();
    let new = card.before.is_none();
    let kind = card.item.kind;
    let mut out = Reaction::Nothing;
    let title = if new { format!("New {}", kind.name()) } else { format!("{} {}", kind.name(), card.item.key) };
    ui.label(RichText::new(&title).font(theme::body(12.5)).color(look.soft));
    ui.add_space(6.0);
    let mut enter = false;
    body(ui, |ui| {
        let hint = match kind {
            Kind::Milestone => "What will be ready?",
            Kind::Epic => "Which part of the work is this?",
            Kind::Task => "What has to happen?",
        };
        let input = ui.add(field(look, &mut card.item.title, hint, 1));
        if new && ui.memory(|m| m.focused().is_none()) && !ui.input(|i| i.key_pressed(Key::Enter)) {
            input.request_focus();
        }
        enter = new && input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add_space(8.0);
        if kind == Kind::Task {
            states(ui, look, &mut card.item.state);
            ui.add_space(8.0);
        }
        ui.add(field(look, &mut card.item.text, "Why, and what to watch out for. An agent that takes it on reads this first.", 3));
        ui.add_space(12.0);
        if kind == Kind::Task {
            points(ui, look, card);
            ui.add_space(8.0);
        }
        if let Some(go) = details(app, ui, look, &board, card) {
            let card = card.clone();
            out = Reaction::Do(Box::new(move |app, ctx| {
                let key = card.item.key.clone();
                app.save_card(ctx, card);
                go(app, ctx, &key);
            }));
        }
        if let Some((id, n)) = app.changes_for(&app.planning.root, &card.item.key).filter(|_| !new) {
            ui.add_space(12.0);
            if button(ui, &format!("Review {}", plural(n, "Change")), Style::Main).clicked() {
                out = Reaction::Do(Box::new(move |app, _| {
                    app.front();
                    app.review = Some(id);
                }));
            }
        }
        if kind == Kind::Task && !new && card.item.state == State::ToDo && board.waits_for(&card.item).is_empty() {
            ui.add_space(14.0);
            // Agents that were started elsewhere only see folders on this computer.
            let near = app.planning.folder.is_local();
            small(ui, if near { "To give this to an agent, say:" } else { "To give this to an agent in this window, say:" }, look.soft);
            ui.add_space(4.0);
            let text = work_on(&card.item.key);
            if copyable(ui, look, "instruction", &text) {
                ui.ctx().copy_text(text);
            }
            ui.add_space(6.0);
            if let Some(contact) = near.then(|| errand_view::offers(app, ui, look)).flatten() {
                let card = card.clone();
                out = Reaction::Do(Box::new(move |app, ctx| {
                    let key = card.item.key.clone();
                    app.save_card(ctx, card);
                    app.offer_errand(ctx, &key, contact);
                }));
            }
        }
        if !new {
            history(ui, look, card);
        }
    });
    let ready = !card.item.title.trim().is_empty() && card.day().is_ok();
    let save: Action = { let card = card.clone(); Box::new(move |app, ctx| app.save_card(ctx, card)) };
    if enter && ready {
        return Reaction::Do(save);
    }
    let mut others: Vec<(&str, Style, Action)> = Vec::new();
    if !new {
        let key = card.item.key.clone();
        let file = app.card_file(&key);
        others.push(("Open as Page", Style::Plain, Box::new(move |app: &mut App, ctx: &_| app.open_at(ctx, file, None)) as Action));
        others.push(("Remove", Style::Danger, Box::new(move |app: &mut App, ctx: &_| app.remove_item(ctx, &key))));
    }
    let label = if new { format!("Create {}", kind.name()) } else { "Save".into() };
    match buttons(ui, Some((&label, ready, save)), "Cancel", others) {
        Reaction::Nothing => out,
        other => other,
    }
}

fn field<'a>(look: &Look, text: &'a mut String, hint: &str, rows: usize) -> TextEdit<'a> {
    let (input, size) = if rows > 1 { (TextEdit::multiline(text).desired_rows(rows), 13.5) } else { (TextEdit::singleline(text), 16.0) };
    let hint = RichText::new(hint.to_owned()).color(look.soft);
    input.hint_text(hint).font(theme::body(size)).margin(Margin::symmetric(12, 9)).desired_width(f32::INFINITY)
}

fn states(ui: &mut Ui, look: &Look, state: &mut State) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let names = State::ALL.map(|s| (s.name(), format!("Set to {}", s.name())));
    if let Some(i) = segments(ui, look, rect, &names, *state as usize) {
        *state = State::ALL[i];
    }
}

/// A few choices side by side, each with its name and what it does. Returns the one that was clicked.
pub fn segments(ui: &mut Ui, look: &Look, rect: Rect, names: &[(&str, String)], current: usize) -> Option<usize> {
    let mut out = None;
    ui.painter().rect_filled(rect, 9.0, look.side);
    let width = rect.width() / names.len() as f32;
    for (i, (name, about)) in names.iter().enumerate() {
        let part = Rect::from_min_size(rect.min + vec2(i as f32 * width, 0.0), vec2(width, rect.height())).shrink(2.5);
        let response = ui.interact(part, ui.scope_id().with(("segment", i)), Sense::click());
        let chosen = i == current;
        describe(&response, chosen, about);
        let p = ui.painter();
        if chosen {
            p.rect_filled(part, 7.0, look.card);
            p.rect_stroke(part, 7.0, Stroke::new(1.0, look.line), StrokeKind::Inside);
        } else if response.hovered() || response.has_focus() {
            p.rect_filled(part, 7.0, look.fill);
        }
        let text = theme::set(p, name, if chosen { theme::strong(12.5) } else { theme::body(12.5) }, if chosen { look.text } else { look.soft }, part.width() - 8.0);
        p.galley(part.center() - text.size() / 2.0, text, look.text);
        if response.clicked() {
            out = Some(i);
        }
    }
    out
}

/// What has to be true at the end. This is what an agent ticks off, and what the user checks.
fn points(ui: &mut Ui, look: &Look, card: &mut Card) {
    small(ui, "Done when", look.soft);
    ui.add_space(2.0);
    let line = |ui: &mut Ui, id: usize, text: &mut String, hint: &str| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let input = TextEdit::singleline(text).id(Id::unique(("point", id))).hint_text(RichText::new(hint.to_owned()).color(look.soft).font(theme::body(13.5))).font(theme::body(13.5)).frame(Frame::NONE).align(Align2::LEFT_CENTER);
        (rect, ui.put(rect.with_min_x(rect.left() + 26.0), input))
    };
    for i in 0..card.item.points.len() {
        let (done, text) = &mut card.item.points[i];
        let label = format!("Point {}", text);
        let (rect, _) = line(ui, i, text, "");
        let at = pos2(rect.left() + 9.0, rect.center().y);
        let response = ui.interact(Rect::from_center_size(at, vec2(22.0, 24.0)), ui.scope_id().with(("tick", i)), Sense::click());
        describe(&response, *done, &label);
        tick(ui, look, at, *done);
        if response.clicked() {
            *done = !*done;
        }
    }
    let count = card.item.points.len();
    let (rect, input) = line(ui, count, &mut card.point, if count == 0 { "Such as: the plot shows every week" } else { "One more" });
    theme::draw_icon(ui.painter(), pos2(rect.left() + 9.0, rect.center().y), theme::Icon::Add, look.faint);
    if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !card.point.trim().is_empty() {
        card.item.points.push((false, std::mem::take(&mut card.point).trim().to_owned()));
        // The next one can be typed right away.
        ui.memory_mut(|m| m.request_focus(Id::unique(("point", count + 1))));
    }
}

/// Returns the way to the page that the user wants to see instead.
fn details(app: &App, ui: &mut Ui, look: &Look, board: &Board, card: &mut Card) -> Option<fn(&mut App, &egui::Context, &str)> {
    let mut go: Option<fn(&mut App, &egui::Context, &str)> = None;
    let line = |ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui)| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
        theme::write(ui.painter(), rect.left_center(), name, theme::body(13.0), look.soft, 110.0);
        let mut inside = row(ui, Rect::from_min_max(pos2(rect.left() + 104.0, rect.top()), rect.max), Layout::left_to_right(Align::Center));
        add(&mut inside);
    };
    let item = &mut card.item;
    let title = |key: &str| board.get(key).map_or(key.to_owned(), |i| format!("{} {}", i.key, i.title));
    let short = |text: String| if text.chars().count() > 46 { text.chars().take(44).chain(['…']).collect() } else { text };
    if item.kind != Kind::Milestone {
        line(ui, "Part of", &mut |ui| {
            let shown = item.part_of.as_deref().map_or("Nothing".into(), |k| short(title(k)));
            let menu = quiet(ui, look, &shown);
            view::list_menu(&menu, 260.0, |ui| {
                if ui.button("Nothing").clicked() {
                    item.part_of = None;
                }
                for kind in [Kind::Epic, Kind::Milestone].into_iter().filter(|k| Board::fits(item.kind, *k)) {
                    for parent in board.of(kind).filter(|p| p.key != item.key) {
                        if ui.button(short(format!("{} {}", parent.key, parent.title))).clicked() {
                            item.part_of = Some(parent.key.clone());
                        }
                    }
                }
            });
        });
    }
    if item.kind == Kind::Task {
        line(ui, "Who", &mut |ui| {
            let menu = quiet(ui, look, item.who.as_deref().unwrap_or("Anyone"));
            view::menu(&menu, |ui| {
                if ui.button("Anyone").clicked() {
                    item.who = None;
                }
                let me = app.my_name();
                let people = app.near.people.iter().map(|p| p.name.clone());
                for who in std::iter::once(me).chain(people).chain(Agent::ALL.iter().map(|a| a.name().to_owned())) {
                    if ui.button(&who).clicked() {
                        item.who = Some(who);
                    }
                }
            });
        });
        line(ui, "Waits for", &mut |ui| {
            let shown = if item.after.is_empty() { "Nothing".into() } else { short(item.after.iter().map(|k| title(k)).collect::<Vec<_>>().join(", ")) };
            let menu = quiet(ui, look, &shown);
            view::low_menu(Popup::menu(&menu).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside), 260.0, |ui| {
                let others: Vec<&Item> = board.of(Kind::Task).filter(|o| o.key != item.key && (o.state != State::Done || item.after.contains(&o.key))).collect();
                if others.is_empty() {
                    ui.label("There are no other tasks");
                }
                for other in others {
                    let mut on = item.after.contains(&other.key);
                    if ui.checkbox(&mut on, short(format!("{} {}", other.key, other.title))).changed() {
                        item.after.retain(|k| *k != other.key);
                        if on {
                            item.after.push(other.key.clone());
                        }
                    }
                }
            });
        });
    }
    if item.kind != Kind::Epic {
        let wrong = card.day().is_err();
        line(ui, "Due", &mut |ui| {
            let hint = RichText::new("2027-01-31").color(look.soft).font(theme::body(12.5));
            ui.add_space(7.0);
            let place = Rect::from_center_size(pos2(ui.cursor().left() + 50.0, ui.max_rect().center().y), vec2(100.0, 24.0));
            ui.put(place, TextEdit::singleline(&mut card.due).id(Id::unique("due")).hint_text(hint).font(theme::body(12.5)).frame(Frame::NONE).align(Align2::LEFT_CENTER));
            if wrong {
                ui.label(RichText::new("Write it like 2027-01-31").font(theme::body(12.5)).color(look.danger));
            }
        });
    }
    if card.item.kind == Kind::Epic && card.before.is_some() {
        let there = board.spec(&card.item.key).is_some();
        line(ui, "Specification", &mut |ui| {
            if quiet(ui, look, if there { "Open" } else { "Write" }).on_hover_text("One page about what it is for. Agents get it with every task.").clicked() {
                go = Some(App::open_spec);
            }
        });
    }
    if let Some(request) = app.request_of(&card.item.key).filter(|_| card.before.is_some()) {
        line(ui, "Meets", &mut |ui| {
            let about = if card.item.meets.is_empty() { request.clone() } else { crate::board::met(&card.item.meets) };
            if quiet(ui, look, &short(about.clone())).on_hover_text(format!("{about}\nOpen the request that this comes from")).clicked() {
                go = Some(App::open_request_of);
            }
        });
    }
    let decided = if card.before.is_some() { app.decided_for(&app.planning.root, &card.item.key) } else { 0 };
    if decided > 0 {
        line(ui, "Proposals", &mut |ui| {
            if quiet(ui, look, &format!("{decided} decided")).on_hover_text("What agents proposed for this, and what you decided").clicked() {
                go = Some(|app, ctx, key| app.show_history(ctx, Some(key)));
            }
        });
    }
    if let Some((url, service)) = card.item.from.as_deref().and_then(|f| Some((f, Service::of(f)?))) {
        line(ui, "Also in", &mut |ui| match source::page(url) {
            Some(page) => {
                if quiet(ui, look, service.name()).on_hover_text(page).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(page));
                }
            }
            None => {
                ui.add_space(7.0);
                ui.label(RichText::new(service.name()).font(theme::body(12.5)));
            }
        });
    }
    go
}

/// What happened so far, and a field to add to it.
fn history(ui: &mut Ui, look: &Look, card: &mut Card) {
    ui.add_space(12.0);
    if !card.item.log.is_empty() {
        small(ui, "So far", look.soft);
        ui.add_space(4.0);
        for entry in card.item.log.iter().rev().take(20).rev() {
            ui.add(Label::new(RichText::new(entry).font(theme::body(12.5))).wrap());
            ui.add_space(5.0);
        }
        ui.add_space(4.0);
    }
    let hint = RichText::new("Write a comment. Agents read it too.").color(look.soft);
    ui.add(TextEdit::multiline(&mut card.comment).desired_rows(1).hint_text(hint).font(theme::body(13.5)).margin(Margin::symmetric(12, 8)).desired_width(f32::INFINITY));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Idea;

    #[test]
    fn a_plan_is_read_from_the_top_down() {
        let idea = |id: &str, part_of: Option<&str>| Idea { id: id.into(), part_of: part_of.map(str::to_owned), ..Default::default() };
        let ideas = [idea("c", Some("b")), idea("a", None), idea("b", Some("a")), idea("", Some("FW-1")), idea("", Some("a"))];
        assert_eq!(outline(&ideas), [(1, 0), (2, 1), (0, 2), (4, 1), (3, 0)]);
    }
}
