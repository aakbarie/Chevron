//! The page with requests: all of them, and one with what was drafted, what was decided and what became of it.

use eframe::egui::{Align, Align2, Color32, Context, FontId, Frame, Id, Key, Label, Layout, Margin, Popup, Rect, RichText, Role, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, WidgetInfo, pos2, vec2};

use crate::agreed::Check;
use crate::agreed_view;
use crate::app::{App, Pick};
use crate::board::{Kind, State};
use crate::board_view::{segments, tick};
use crate::delivery::{self, Settings};
use crate::deploy_view::small;
use crate::explorer::name_of;
use crate::handover;
use crate::memory_view::plural;
use crate::request_form_view;
use crate::requests::{Decision, Form, Office, Outline, Request, Requirement, Status, Work, moment, same_person, shorten};
use crate::theme::{self, Kind as Style, Look, button, describe};
use crate::view::{Action, quiet, row};

const ROW: f32 = 68.0;
/// Lines that are longer than this are hard to follow.
pub const WIDE: f32 = 760.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let writing = app.requests.writing && app.requests.office.is_some();
    let listing = Popup::is_any_open(&ctx);
    // Every request, and every page of a new one, begins at its top.
    let place = (app.requests.open.clone(), app.requests.unfinished.form.as_ref().filter(|_| writing).map(|f| f.page));
    ScrollArea::vertical().id_salt(("requests", place)).auto_shrink(false).show(ui, |ui| {
        let area = ui.available_rect_before_wrap();
        let side: f32 = if area.width() < 760.0 { 16.0 } else { 30.0 };
        let mut column = area.shrink2(vec2(side.min(area.width() / 2.0), 0.0));
        column.max.x = column.max.x.min(column.left() + 980.0);
        ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let open = app.requests.open.as_ref().and_then(|id| app.requests.get(id)).cloned();
            match (app.requests.office.clone(), open) {
                _ if app.requests.setup.is_some() || !app.knows_rules() => start(app, ui, look, &mut actions),
                (Some(office), _) if writing => request_form_view::page(app, ui, look, &office, &mut actions),
                (Some(office), Some(request)) => details(app, ui, look, &office, &request, &mut actions),
                (office, _) => list(app, ui, look, office.as_deref(), &mut actions),
            }
            ui.add_space(36.0);
        });
    });
    for action in actions {
        action(app, &ctx);
    }
    if app.requests.shown && app.palette.is_none() && app.dialog.is_none() && app.picker.is_none() && !listing && ctx.input(|i| i.key_pressed(Key::Escape)) {
        // One step at a time, and a list that is open closes by itself. What is not finished stays.
        if app.requests.setup.take().is_none() && !std::mem::take(&mut app.requests.writing) && app.requests.open.take().is_none() {
            app.back();
        }
    }
}

/// Words that go on in the next line.
pub fn words(ui: &mut Ui, text: &str, font: FontId, colour: Color32) {
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width().min(WIDE));
        ui.add(Label::new(RichText::new(text).font(font).color(colour)).wrap());
    });
}

/// A line of quiet buttons, whose words begin where the text above them does.
fn beside(ui: &mut Ui, shift: f32, add: impl FnOnce(&mut Ui)) {
    let (place, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    add(&mut row(ui, place.with_min_x(place.left() - shift), Layout::left_to_right(Align::Center)));
}

pub fn section(ui: &mut Ui, look: &Look, title: &str) {
    ui.add_space(30.0);
    ui.label(RichText::new(title).font(theme::strong(15.0)).color(look.text));
    ui.add_space(8.0);
}

fn day(when: &str) -> String {
    moment(when).map_or_else(|| when.to_owned(), |t| t.format("%-d %B %Y").to_string())
}

// ---- The first time

fn start(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    ui.add_space(22.0);
    ui.label(RichText::new("Requests").font(theme::title(36.0)));
    ui.add_space(16.0);
    let choose = |actions: &mut Vec<Action>| actions.push(Box::new(|app: &mut App, _: &_| app.pick = Some(Pick::Rules)));
    let Some(setup) = &mut app.requests.setup else {
        words(ui, "From a problem to a plan", theme::prose(24.0), look.text);
        ui.add_space(6.0);
        words(ui, "Somebody describes a problem in their own words and answers a few questions. Requirements are drafted from that on this computer. The business owner decides about each of them, and what is approved becomes tasks on a board.", theme::body(13.5), look.soft);
        ui.add_space(10.0);
        words(ui, "The questions and the rules belong to your organization. They are in the folder of req_auto.", theme::body(13.5), look.soft);
        ui.add_space(18.0);
        ui.horizontal_wrapped(|ui| {
            if let Some(found) = app.requests.offered.clone() {
                if button(ui, &format!("Use {}", name_of(&found)), Style::Main).on_hover_text(&found).clicked() {
                    actions.push(Box::new(move |app, ctx| app.consider_rules(ctx, found)));
                }
                if button(ui, "Choose Folder…", Style::Plain).clicked() {
                    choose(actions);
                }
            } else if button(ui, "Choose Folder…", Style::Main).clicked() {
                choose(actions);
            }
        });
        return;
    };
    let trouble = setup.trouble.clone().or_else(|| setup.programs.is_empty().then(|| "The rules are written in R, and there is no R on this computer. Install it, and then choose the folder again.".into()));
    if let Some(trouble) = trouble {
        words(ui, &trouble, theme::prose(20.0), look.text);
        ui.add_space(18.0);
        if button(ui, "Choose Folder…", Style::Main).clicked() {
            choose(actions);
        }
        return;
    }
    words(ui, &format!("Use the rules in {}?", name_of(&setup.root)), theme::prose(24.0), look.text);
    ui.add_space(6.0);
    words(ui, "Chevron runs the R code in this folder to draft requirements and to save requests. Only agree if you know where it comes from.", theme::body(13.5), look.soft);
    ui.add_space(12.0);
    words(ui, &setup.root, theme::code(12.5), look.text);
    ui.add_space(12.0);
    small(ui, "It runs with", look.soft);
    ui.add_space(4.0);
    for (i, program) in setup.programs.iter().enumerate() {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().min(WIDE), 32.0), Sense::click());
        describe(&response, i == setup.chosen, program);
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, 8.0, look.hover);
        }
        dot(ui, look, pos2(rect.left() + 12.0, rect.center().y), i == setup.chosen);
        theme::write(ui.painter(), pos2(rect.left() + 30.0, rect.center().y), program, theme::code(12.5), look.text, rect.width() - 40.0);
        if response.clicked() {
            setup.chosen = i;
        }
    }
    ui.add_space(16.0);
    ui.horizontal_wrapped(|ui| {
        if button(ui, "Use This Folder", Style::Main).clicked() {
            actions.push(Box::new(|app, ctx| app.use_rules(ctx)));
        }
        if button(ui, "Choose Another…", Style::Plain).clicked() {
            choose(actions);
        }
        if quiet(ui, look, "Cancel").clicked() {
            actions.push(Box::new(|app, _| app.requests.setup = None));
        }
    });
}

/// One of several, of which only one can be chosen.
pub fn dot(ui: &Ui, look: &Look, at: eframe::egui::Pos2, on: bool) {
    let p = ui.painter();
    p.circle_stroke(at, 7.0, Stroke::new(1.3, if on { look.accent } else { look.faint }));
    if on {
        p.circle_filled(at, 4.0, look.accent);
    }
}

// ---- All of them

/// How far a request is, and whether somebody has to do something about it.
fn standing(app: &App, request: &Request) -> (String, bool) {
    let page = &app.requests;
    let step = page.shelf.progress.get(&request.id).map(|p| p.0);
    match request.status {
        Status::Submitted | Status::Drafting => match step {
            Some(n) if (1..=4).contains(&n) => (format!("Being drafted, step {n} of 4"), false),
            _ if page.does(&request.id, Work::Draft) => ("Being drafted".into(), false),
            _ => ("Not drafted yet".into(), true),
        },
        Status::Drafted => ("Waits for a decision".into(), true),
        Status::Approved if request.plan.is_none() => match page.does(&request.id, Work::Plan) || step.is_some() {
            true => ("The plan is being written".into(), false),
            false => ("Has no plan yet".into(), true),
        },
        Status::Approved => {
            let tasks: Vec<State> = app.work_for(&request.id).filter(|(_, i)| i.kind == Kind::Task).map(|(_, i)| i.state).collect();
            let done = tasks.iter().filter(|s| **s == State::Done).count();
            match request.placed().last() {
                _ if !tasks.is_empty() && done == tasks.len() => ("Done".into(), false),
                _ if !tasks.is_empty() => (format!("{done} of {} done", plural(tasks.len(), "task")), false),
                Some(there) => (format!("On the board as {}", there.detail), false),
                None => ("Ready for the board".into(), true),
            }
        }
    }
}

fn list(app: &App, ui: &mut Ui, look: &Look, office: Option<&Office>, actions: &mut Vec<Action>) {
    let page = &app.requests;
    let unfinished = page.unfinished.form.as_ref().is_some_and(|f| !f.is_empty());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
    let mut right = row(ui, Rect::from_min_size(pos2(rect.left(), rect.top() + 22.0), vec2(rect.width(), 40.0)), Layout::right_to_left(Align::Center));
    if office.is_some() && button(&mut right, if unfinished { "Continue Request" } else { "New Request" }, Style::Main).clicked() {
        actions.push(Box::new(|app, _| app.write_request()));
    }
    let limit = (right.min_rect().left() - rect.left() - 12.0).max(0.0);
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 40.0), "Requests", theme::title(36.0), look.text, limit);
    let about = match office {
        Some(office) => office.drafter(),
        None if page.trouble.is_none() => "Reading the rules…".into(),
        None => String::new(),
    };
    if !about.is_empty() {
        words(ui, &about, theme::body(13.0), look.soft);
    }
    ui.add_space(12.0);
    if let Some(trouble) = &page.trouble {
        words(ui, "The rules do not work", theme::prose(22.0), look.text);
        ui.add_space(4.0);
        words(ui, trouble, theme::body(13.5), look.danger);
        ui.add_space(12.0);
        if button(ui, "Try Again", Style::Plain).clicked() {
            actions.push(Box::new(|app, ctx| app.show_requests(ctx)));
        }
        ui.add_space(12.0);
    }
    if unfinished {
        leftover(ui, look, page.unfinished.form.as_ref().expect("there is one"), actions);
    }
    if office.is_some() && page.loaded && page.shelf.all.is_empty() && !unfinished {
        ui.add_space(20.0);
        words(ui, "Nobody has asked for anything yet", theme::prose(24.0), look.text);
        ui.add_space(6.0);
        words(ui, "A request takes about ten minutes. You need no special words: say what the problem is, make a wish, and answer the questions as well as you can.", theme::body(13.5), look.soft);
    }
    for request in &page.shelf.all {
        let (state, waits) = standing(app, request);
        let about = [request.requester.clone(), day(&request.created), request.level.clone(), request.priority.clone()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ·  ");
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        describe(&response, false, &format!("{}, {state}", request.title));
        if response.clicked() {
            let id = request.id.clone();
            actions.push(Box::new(move |app, _| (app.requests.open, app.requests.name) = (Some(id), None)));
        }
        let p = ui.painter();
        p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
        if response.hovered() || response.has_focus() {
            p.rect_filled(rect.expand2(vec2(12.0, 0.0)).shrink2(vec2(0.0, 1.0)), 11.0, look.hover);
        }
        let ink = if waits { look.text } else { look.soft };
        // A narrow window has no room beside the title, so what is left to do comes below it.
        if rect.width() < 520.0 {
            theme::write(p, pos2(rect.left(), rect.top() + 25.0), &request.title, theme::prose(20.0), look.text, rect.width());
            let from = if waits { 12.0 } else { 0.0 };
            if waits {
                p.circle_filled(pos2(rect.left() + 3.0, rect.top() + 48.0), 3.0, look.spark);
            }
            theme::write(p, pos2(rect.left() + from, rect.top() + 48.0), &format!("{state}  ·  {}", request.requester), theme::body(12.5), ink, rect.width() - from);
            continue;
        }
        let end = theme::set(p, &state, theme::body(12.5), ink, rect.width() * 0.45);
        let right = rect.right() - end.size().x;
        p.galley(pos2(right, rect.center().y - end.size().y / 2.0), end, ink);
        if waits {
            p.circle_filled(pos2(right - 9.0, rect.center().y), 3.0, look.spark);
        }
        let limit = (right - rect.left() - 28.0).max(0.0);
        theme::write(p, pos2(rect.left(), rect.top() + 25.0), &request.title, theme::prose(20.0), look.text, limit);
        theme::write(p, pos2(rect.left(), rect.top() + 48.0), &about, theme::body(12.5), look.soft, limit);
    }
    if page.shelf.broken > 0 {
        ui.add_space(10.0);
        small(ui, &format!("{} in the folder cannot be read.", plural(page.shelf.broken, "file")), look.danger);
    }
    if let Some(root) = &app.settings.requests {
        ui.add_space(22.0);
        ui.horizontal_wrapped(|ui| {
            small(ui, &format!("Questions, rules and requests are in {root}"), look.soft);
            if quiet(ui, look, "Change…").clicked() {
                actions.push(Box::new(|app, _| app.pick = Some(Pick::Rules)));
            }
        });
    }
}

/// A request that somebody began to write.
fn leftover(ui: &mut Ui, look: &Look, form: &Form, actions: &mut Vec<Action>) {
    let sure = Id::unique("throw away the unfinished request");
    let asked = ui.data(|d| d.get_temp::<bool>(sure)).unwrap_or_default();
    Frame::new().fill(look.side).corner_radius(11.0).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let begun = if form.problem.trim().is_empty() { "It has no problem yet." } else { form.problem.trim() };
        words(ui, "A request is not finished yet", theme::strong(13.5), look.text);
        ui.add_space(3.0);
        words(ui, &shorten(begun, 160), theme::body(12.5), look.soft);
        ui.add_space(4.0);
        beside(ui, 7.0, |ui| {
            if quiet(ui, look, if asked { "Throw It Away for Good" } else { "Throw Away…" }).clicked() {
                ui.data_mut(|d| d.insert_temp(sure, !asked));
                if asked {
                    actions.push(Box::new(|app, _| app.requests.unfinished.form = None));
                }
            }
            if asked && quiet(ui, look, "Keep It").clicked() {
                ui.data_mut(|d| d.insert_temp(sure, false));
            }
        });
    });
    ui.add_space(14.0);
}

// ---- One of them

fn details(app: &mut App, ui: &mut Ui, look: &Look, office: &Office, request: &Request, actions: &mut Vec<Action>) {
    ui.add_space(14.0);
    beside(ui, 7.0, |ui| {
        if quiet(ui, look, "All Requests").clicked() {
            actions.push(Box::new(|app, _| app.requests.open = None));
        }
    });
    ui.add_space(8.0);
    words(ui, &request.title, theme::prose(28.0), look.text);
    ui.add_space(8.0);
    let about = [request.requester.clone(), day(&request.created), request.level.clone(), request.priority.clone(), request.id.clone()];
    words(ui, &about.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ·  "), theme::body(12.5), look.soft);
    if let Some(before) = request.follows.clone() {
        ui.add_space(4.0);
        beside(ui, 7.0, |ui| {
            if quiet(ui, look, &format!("Asks for a change to {before}")).clicked() {
                actions.push(Box::new(move |app, _| app.requests.open = Some(before)));
            }
        });
    }
    match (request.status, &request.plan) {
        (Status::Submitted | Status::Drafting, _) => drafting(app, ui, look, request, actions),
        (Status::Drafted, _) => {
            summary(ui, look, request);
            requirements(app, ui, look, request, actions);
            let saving = app.requests.saves();
            ui.add_enabled_ui(!saving, |ui| agreed_view::earlier(app, ui, look, request));
            approval(app, ui, look, office, request, actions);
            questions(ui, look, request);
        }
        (Status::Approved, plan) => {
            let (by, when) = request.approval.clone().unwrap_or_default();
            ui.add_space(4.0);
            words(ui, &format!("Approved by {by} on {}. The requirements stay as they are.", day(&when)), theme::body(12.5), look.soft);
            summary(ui, look, request);
            match plan {
                Some(plan) => on_the_board(app, ui, look, request, plan, actions),
                None => planning(app, ui, look, request, actions),
            }
            requirements(app, ui, look, request, actions);
            agreed_view::ended(app, ui, look, request);
            questions(ui, look, request);
        }
    }
    section(ui, look, "In Their Own Words");
    for (name, text) in [("The problem", &request.problem), ("The wish", &request.wishlist)] {
        small(ui, name, look.soft);
        ui.add_space(3.0);
        words(ui, text, theme::prose(16.0), look.text);
        ui.add_space(12.0);
    }
    fold(ui, look, "Answers", |ui| {
        for question in &office.questions {
            let said = request.answers.get(&question.id).map(|a| a.said()).filter(|a| !a.is_empty());
            words(ui, &question.text, theme::body(12.5), look.soft);
            ui.add_space(2.0);
            words(ui, said.as_deref().unwrap_or("No answer"), theme::body(13.5), if said.is_some() { look.text } else { look.faint });
            ui.add_space(10.0);
        }
    });
    fold(ui, look, "What Happened", |ui| {
        for event in &request.events {
            let when = moment(&event.when).map_or(String::new(), |t| t.format("%Y-%m-%d %H:%M  ").to_string());
            let detail = if event.detail.is_empty() { String::new() } else { format!(": {}", event.detail) };
            words(ui, &format!("{when}{}, by {}{detail}", event.what.replace('_', " "), event.who), theme::body(12.5), look.soft);
            ui.add_space(5.0);
        }
    });
    if request.status == Status::Approved {
        ui.add_space(24.0);
        words(ui, "Is something missing or wrong? What is approved stays as it is, but anybody can ask for a change.", theme::body(12.5), look.soft);
        ui.add_space(6.0);
        if button(ui, "Ask for a Change", Style::Plain).clicked() {
            let id = request.id.clone();
            actions.push(Box::new(move |app, _| app.follow_up(&id)));
        }
    }
}

/// A part of the page that most people never open.
fn fold(ui: &mut Ui, look: &Look, title: &str, content: impl FnOnce(&mut Ui)) {
    let id = Id::unique(("part of a request", title));
    let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or_default();
    ui.add_space(12.0);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().min(WIDE), 32.0), Sense::click());
    describe(&response, open, title);
    let ink = if response.hovered() || response.has_focus() { look.text } else { look.soft };
    theme::disclosure(ui.painter(), pos2(rect.left() + 4.0, rect.center().y), if open { 1.0 } else { 0.0 }, ink);
    theme::write(ui.painter(), pos2(rect.left() + 16.0, rect.center().y), title, theme::strong(13.5), ink, rect.width() - 20.0);
    if response.clicked() {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
    if open {
        ui.add_space(4.0);
        content(ui);
    }
}

fn summary(ui: &mut Ui, look: &Look, request: &Request) {
    if !request.summary.is_empty() {
        ui.add_space(18.0);
        words(ui, &request.summary, theme::prose(18.0), look.text);
    }
    if !request.remark.is_empty() {
        ui.add_space(6.0);
        words(ui, &request.remark, theme::body(12.5), look.soft);
    }
}

fn drafting(app: &App, ui: &mut Ui, look: &Look, request: &Request, actions: &mut Vec<Action>) {
    let ours = app.requests.does(&request.id, Work::Draft);
    let step = app.requests.shelf.progress.get(&request.id).filter(|p| (1..=4).contains(&p.0));
    ui.add_space(18.0);
    if ours || step.is_some() {
        let text = step.map_or("The requirements are being drafted".into(), |(n, label)| format!("Step {n} of 4: {}", label.trim_end_matches('…')));
        words(ui, &text, theme::prose(20.0), look.text);
        ui.add_space(4.0);
        words(ui, "This can take some minutes. Go on with something else, and it will be here when you come back.", theme::body(13.0), look.soft);
        if ours {
            return;
        }
        ui.add_space(10.0);
        words(ui, "This was started outside this window. If nobody works on it any more, start it again.", theme::body(12.5), look.soft);
    } else {
        words(ui, "The requirements are not drafted yet", theme::prose(20.0), look.text);
    }
    ui.add_space(12.0);
    if button(ui, "Draft Requirements", if step.is_some() { Style::Plain } else { Style::Main }).clicked() {
        let id = request.id.clone();
        actions.push(Box::new(move |app, ctx| app.draft_request(ctx, &id)));
    }
}

fn questions(ui: &mut Ui, look: &Look, request: &Request) {
    if request.open.is_empty() {
        return;
    }
    section(ui, look, "Open Questions");
    for (i, open) in request.open.iter().enumerate() {
        words(ui, &format!("{}. {}", i + 1, open.question), theme::body(14.0), look.text);
        ui.add_space(2.0);
        let owner = if open.owner.is_empty() { String::new() } else { format!("  For: {}", open.owner.to_lowercase()) };
        words(ui, &format!("{}{owner}", open.why), theme::body(12.5), look.soft);
        ui.add_space(10.0);
    }
}

// ---- Requirements

fn requirements(app: &mut App, ui: &mut Ui, look: &Look, request: &Request, actions: &mut Vec<Action>) {
    let open = request.status == Status::Drafted;
    section(ui, look, "Requirements");
    let review = app.requests.unfinished.reviews.get(&request.id).cloned().unwrap_or_default();
    let asked: Vec<&Requirement> = request.requirements.iter().filter(|r| !r.proposed && review.of(r).decision == Decision::Pending).collect();
    if open {
        words(ui, "Confirm or reject each one. You can reword it first.", theme::body(13.0), look.soft);
        ui.add_space(4.0);
        if asked.len() > 1 {
            beside(ui, 7.0, |ui| {
                if quiet(ui, look, &format!("Confirm the {} That Come from the Request", asked.len())).clicked() {
                    let review = app.requests.unfinished.reviews.entry(request.id.clone()).or_default();
                    for one in &asked {
                        let mut choice = review.of(one);
                        choice.decision = Decision::Confirmed;
                        review.set(one, choice);
                    }
                }
            });
        }
        ui.add_space(6.0);
    }
    // What is typed while the rules save would be gone when they are done.
    let saving = app.requests.does(&request.id, Work::Review) || app.requests.does(&request.id, Work::Approve);
    ui.add_enabled_ui(!saving, |ui| {
        for requirement in &request.requirements {
            ui.push_id(&requirement.id, |ui| one(app, ui, look, request, requirement, open, actions));
        }
    });
}

fn one(app: &mut App, ui: &mut Ui, look: &Look, request: &Request, requirement: &Requirement, open: bool, actions: &mut Vec<Action>) {
    let review = app.requests.unfinished.reviews.get(&request.id).cloned().unwrap_or_default();
    let before = review.of(requirement);
    let mut choice = before.clone();
    let editing = app.requests.editing.contains(&requirement.id);
    let full = format!("{}/{}", request.id, requirement.id);
    // Older rules know no checks, so there is nothing to agree on.
    let checked = open && choice.decision != Decision::Rejected && app.requests.office.as_ref().is_some_and(|o| o.checks);
    let checking = checked && app.requests.checking.contains(&full);
    let id = requirement.id.as_str();
    let width = ui.available_width().min(WIDE);
    let (line, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
    ui.add_space(12.0);
    ui.scope(|ui| {
        ui.set_max_width(width);
        let narrow = width < 560.0;
        let (head, said) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
        let p = ui.painter();
        let end = theme::write(p, head.left_center(), id, theme::code(12.5), look.text, 100.0);
        let about = [requirement.kind.as_str(), &requirement.priority, if requirement.proposed { "Nobody asked for this" } else { "" }];
        let about = about.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ·  ");
        let word = match requirement.decision {
            _ if open => "",
            Decision::Rejected => "Rejected",
            _ => "Confirmed",
        };
        // Painted words are only for the eyes, so a screen reader gets them here.
        said.widget_info(|| WidgetInfo::labeled(Role::Label, true, [id, &about, word].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ·  ")));
        let room = if narrow { head.right() } else { head.right() - 252.0 };
        theme::write(p, pos2(end + 12.0, head.center().y), &about, theme::body(12.5), look.soft, (room - end - 20.0).max(0.0));
        if open {
            let place = if narrow { ui.allocate_exact_size(vec2(width, 34.0), Sense::hover()).0.shrink2(vec2(0.0, 2.0)) } else { Rect::from_min_max(pos2(head.right() - 240.0, head.top()), head.max) };
            let names = [("Open", format!("Leave {id} open")), ("Confirm", format!("Confirm {id}")), ("Reject", format!("Reject {id}"))];
            if let Some(i) = segments(ui, look, place, &names, choice.decision as usize) {
                choice.decision = Decision::ALL[i];
            }
        } else {
            ui.painter().text(head.right_center(), Align2::RIGHT_CENTER, word, theme::body(12.5), look.soft);
        }
        ui.add_space(6.0);
        if open && editing {
            ui.add(field(look, &mut choice.statement, "What has to be true?", 2, 14.0));
            ui.add_space(6.0);
            ui.add(field(look, &mut choice.note, "A note, such as why you changed or rejected it", 1, 13.0));
        } else {
            words(ui, &choice.statement, theme::body(14.5), if choice.decision == Decision::Rejected { look.soft } else { look.text });
            if !choice.note.is_empty() {
                ui.add_space(4.0);
                words(ui, &format!("Note: {}", choice.note), theme::body(13.0), look.text);
            }
        }
        if open && review.outdated(requirement) {
            ui.add_space(6.0);
            words(ui, "Somebody else has changed this requirement since you worked on it. What you wrote is still here.", theme::body(13.0), look.text);
            beside(ui, 7.0, |ui| {
                for (label, keep) in [("Use Mine", true), ("Throw Mine Away", false)] {
                    if quiet(ui, look, label).on_hover_text(id).clicked() {
                        app.requests.unfinished.reviews.entry(request.id.clone()).or_default().renew(requirement, keep);
                    }
                }
            });
        }
        if choice.statement != requirement.original && !requirement.original.is_empty() {
            ui.add_space(4.0);
            words(ui, &format!("Before: {}", requirement.original), theme::body(12.5), look.soft);
        }
        if requirement.proposed && !requirement.why.is_empty() {
            ui.add_space(4.0);
            words(ui, &format!("Why it was added: {}", requirement.why), theme::body(12.5), look.soft);
        }
        for flag in &requirement.flags {
            ui.add_space(4.0);
            let (at, top) = (ui.cursor().left() + 3.0, ui.cursor().top() + 8.0);
            ui.painter().circle_filled(pos2(at, top), 3.0, look.spark);
            Frame::new().inner_margin(Margin { left: 13, ..Margin::ZERO }).show(ui, |ui| words(ui, flag, theme::body(12.5), look.text));
        }
        let checks: Vec<String> = choice.checks(requirement).iter().filter(|c| !c.is_blank()).map(Check::said).collect();
        if checking {
            agreed_view::editor(app, ui, look, &full, requirement, &mut choice);
        } else if !checks.is_empty() || checked {
            ui.add_space(8.0);
            small(ui, "Done when", look.soft);
            for check in &checks {
                ui.add_space(2.0);
                words(ui, check, theme::body(13.0), look.text);
            }
            if checks.is_empty() {
                ui.add_space(2.0);
                words(ui, "There is no check yet. Add an example, or a question for a person.", theme::body(13.0), look.text);
            }
        }
        for said in &requirement.words {
            ui.add_space(6.0);
            words(ui, said, theme::body(12.5), look.soft);
        }
        if open {
            ui.add_space(4.0);
            beside(ui, 7.0, |ui| {
                let label = if editing { "Done" } else { "Reword or Add a Note" };
                if ui.push_id("edit", |ui| quiet(ui, look, label)).inner.on_hover_text(id).clicked() {
                    match editing {
                        true => app.requests.editing.retain(|i| i != id),
                        false => app.requests.editing.push(id.to_owned()),
                    }
                }
                let label = if checking { "Close the Checks" } else { "Change the Checks" };
                if checked && ui.push_id("checks", |ui| quiet(ui, look, label)).inner.on_hover_text(id).clicked() {
                    match checking {
                        true => app.requests.checking.retain(|i| *i != full),
                        false => app.requests.checking.push(full.clone()),
                    }
                }
            });
        } else if requirement.decision == Decision::Confirmed {
            work(app, ui, look, request, requirement, actions);
        }
        ui.add_space(12.0);
    });
    if choice != before {
        app.requests.unfinished.reviews.entry(request.id.clone()).or_default().set(requirement, choice);
    }
}

pub fn field<'a>(look: &Look, text: &'a mut String, hint: &str, rows: usize, size: f32) -> TextEdit<'a> {
    let hint = RichText::new(hint.to_owned()).color(look.soft).font(theme::body(size));
    TextEdit::multiline(text).desired_rows(rows).hint_text(hint).font(theme::body(size)).margin(Margin::symmetric(12, 8)).desired_width(f32::INFINITY)
}

/// The tasks that are for a requirement, and how far they are.
fn work(app: &App, ui: &mut Ui, look: &Look, request: &Request, requirement: &Requirement, actions: &mut Vec<Action>) {
    let full = format!("{}/{}", request.id, requirement.id);
    let all: Vec<_> = app.work_for(&request.id).collect();
    if all.is_empty() {
        return;
    }
    ui.add_space(8.0);
    let mine: Vec<_> = all.into_iter().filter(|(_, i)| i.meets.contains(&full)).collect();
    if mine.is_empty() {
        let (at, top) = (ui.cursor().left() + 3.0, ui.cursor().top() + 8.0);
        ui.painter().circle_filled(pos2(at, top), 3.0, look.spark);
        Frame::new().inner_margin(Margin { left: 13, ..Margin::ZERO }).show(ui, |ui| small(ui, "No task on the board is for this", look.text));
        return;
    }
    for (root, item) in mine {
        beside(ui, 2.0, |ui| {
            let (at, _) = ui.allocate_exact_size(vec2(18.0, 24.0), Sense::hover());
            tick(ui, look, at.center(), item.state == State::Done);
            let label = format!("{} {}  ·  {}", item.key, shorten(&item.title, 60), item.state.name());
            if quiet(ui, look, &label).on_hover_text(format!("Open it on the board of {}", name_of(root))).clicked() {
                let (root, key) = (root.to_owned(), item.key.clone());
                actions.push(Box::new(move |app, ctx| app.open_board_of(ctx, root, Some(key))));
            }
        });
    }
}

// ---- Decisions

fn approval(app: &mut App, ui: &mut Ui, look: &Look, office: &Office, request: &Request, actions: &mut Vec<Action>) {
    section(ui, look, "Approval");
    let mut name = app.reviewer(request);
    small(ui, "Your name", look.soft);
    ui.add_space(3.0);
    let input = TextEdit::singleline(&mut name).id(Id::unique("reviewer")).font(theme::body(14.0)).margin(Margin::symmetric(12, 9)).desired_width(320.0);
    if ui.add(input).changed() {
        app.requests.unfinished.reviews.entry(request.id.clone()).or_default().reviewer = Some(name.clone());
    }
    ui.add_space(6.0);
    let review = app.requests.unfinished.reviews.get(&request.id).cloned().unwrap_or_default();
    let problem = review.problem(request, &name, office.checks);
    let named = office.approver(request).filter(|n| !name.trim().is_empty() && !same_person(n, &name));
    match (&problem, named) {
        (Some(problem), _) => words(ui, problem, theme::body(13.0), look.text),
        (None, Some(named)) => words(ui, &format!("{} named {named} to approve this. It is recorded under your own name.", request.requester), theme::body(12.5), look.soft),
        (None, None) => words(ui, "Approved requirements cannot be changed any more. The plan is written next.", theme::body(12.5), look.soft),
    }
    // What the rules had to say the last time. The line at the bottom of the window is too short for it.
    if let Some((_, why)) = app.requests.refused.as_ref().filter(|(id, _)| *id == request.id) {
        ui.add_space(8.0);
        words(ui, why, theme::body(13.0), look.danger);
    }
    for hint in app.requests.hints.iter().filter(|(id, _)| *id == request.id).flat_map(|(_, hints)| hints) {
        ui.add_space(8.0);
        let (at, top) = (ui.cursor().left() + 3.0, ui.cursor().top() + 8.0);
        ui.painter().circle_filled(pos2(at, top), 3.0, look.spark);
        Frame::new().inner_margin(Margin { left: 13, ..Margin::ZERO }).show(ui, |ui| words(ui, hint, theme::body(12.5), look.text));
    }
    ui.add_space(12.0);
    let busy = app.requests.saves();
    let may_save = name.trim().chars().count() > 1 && !same_person(&name, &request.requester);
    // Checks have to be saved before they can be approved, so then that is the next step.
    let (first, second) = if review.has_typed(request) { (Style::Plain, Style::Main) } else { (Style::Main, Style::Plain) };
    ui.horizontal_wrapped(|ui| {
        let id = request.id.clone();
        if ui.add_enabled_ui(problem.is_none() && !busy, |ui| button(ui, "Approve Request", first)).inner.clicked() {
            let id = id.clone();
            actions.push(Box::new(move |app, ctx| app.save_review(ctx, &id, true)));
        }
        if review.is_new(request) && ui.add_enabled_ui(may_save && !busy, |ui| button(ui, "Save Decisions", second)).inner.on_hover_text("Others see them then, and you can go on later").clicked() {
            actions.push(Box::new(move |app, ctx| app.save_review(ctx, &id, false)));
        }
    });
}

// ---- The plan and the board

fn planning(app: &App, ui: &mut Ui, look: &Look, request: &Request, actions: &mut Vec<Action>) {
    section(ui, look, "Plan");
    if app.requests.does(&request.id, Work::Plan) {
        return words(ui, "The plan is being written. This can take some minutes.", theme::body(13.5), look.soft);
    }
    words(ui, "There is no plan for this yet, as far as Chevron can see.", theme::body(13.5), look.soft);
    ui.add_space(12.0);
    if button(ui, "Write the Plan", Style::Main).clicked() {
        let id = request.id.clone();
        actions.push(Box::new(move |app, ctx| app.plan_request(ctx, &id)));
    }
}

/// Whether the project has what Slipway needs to check the app against what was agreed.
fn for_release(app: &App, ui: &mut Ui, look: &Look, request: &Request, root: &str, actions: &mut Vec<Action>) {
    let agreed = app.requests.agreed(&request.id);
    let Some(project) = app.overview.projects.iter().find(|p| p.root == root).filter(|_| !agreed.is_empty()) else { return };
    section(ui, look, "Before a Release");
    let say = |ui: &mut Ui, text: &str| words(ui, text, theme::body(13.5), look.text);
    if app.requests.does(&request.id, Work::Deliver) {
        return words(ui, "The approved file is on its way into the project.", theme::body(13.5), look.soft);
    }
    let (there, name) = (&project.delivery, name_of(root));
    let (id, root) = (request.id.clone(), root.to_owned());
    let mut offer = |ui: &mut Ui, label: &str, act: fn(&mut App, &Context, &str, &str)| {
        ui.add_space(12.0);
        if button(ui, label, Style::Plain).clicked() {
            let (id, root) = (id.clone(), root.clone());
            actions.push(Box::new(move |app, ctx| act(app, ctx, &id, &root)));
        }
    };
    if let Settings::Other(mode) = &there.settings {
        return say(ui, &format!("Slipway can check what was approved only in Shiny and Plumber apps so far. In {}, {name} is of another kind: {mode}. So the approved file is not in the project.", delivery::SETTINGS));
    }
    if agreed.iter().any(|r| !there.files.contains_key(&r.id)) {
        say(ui, &format!("The approved file is not in {name} yet, so Slipway can't check the app against it."));
        return offer(ui, "Add the Approved File", |app, ctx, id, root| app.deliver_agreed(ctx, id, root, false));
    }
    if let Some(wrong) = agreed.iter().find(|r| there.files.get(&r.id) != r.seal.as_ref()) {
        say(ui, &format!("{} is not the file that was approved any more. A release needs that one.", delivery::file_for(&wrong.id)));
        return offer(ui, "Put the Approved File Back", |app, ctx, id, root| app.deliver_agreed(ctx, id, root, true));
    }
    match &there.settings {
        Settings::None => say(ui, &format!("The approved file is in {name}. To release it with Slipway, the project needs a {}. Once there is one, this page can list the request in it.", delivery::SETTINGS)),
        Settings::Broken(why) => say(ui, &format!("The approved file is in {name}, but {} can't be read: {why}.", delivery::SETTINGS)),
        Settings::Lists(all) if agreed.iter().all(|r| all.contains(&r.id)) => {
            say(ui, &format!("The approved file is in {name}, and {} lists the request. Slipway checks the app against it before a release.", delivery::SETTINGS));
        }
        _ => {
            say(ui, &format!("The approved file is in {name}, but {} doesn't list the request yet. Slipway refuses the app until it does.", delivery::SETTINGS));
            ui.add_space(6.0);
            words(ui, "An older Slipway doesn't know this setting, and refuses the app because of it. Update Slipway first.", theme::body(12.5), look.soft);
            offer(ui, "List It for Slipway", App::list_request);
        }
    }
}

fn on_the_board(app: &mut App, ui: &mut Ui, look: &Look, request: &Request, plan: &Outline, actions: &mut Vec<Action>) {
    section(ui, look, "Plan");
    let epic = app.work_for(&request.id).find(|(_, i)| i.kind == Kind::Epic).map(|(root, i)| (root.to_owned(), i.key.clone()));
    let placed = request.placed().last().map(|e| e.detail.clone());
    if let Some((root, key)) = epic {
        words(ui, &format!("This is on the board of {} as {key}. {}.", name_of(&root), standing(app, request).0), theme::body(13.5), look.text);
        ui.add_space(12.0);
        if button(ui, "Open Board", Style::Main).clicked() {
            let root = root.clone();
            actions.push(Box::new(move |app, ctx| app.open_board_of(ctx, root, None)));
        }
        return for_release(app, ui, look, request, &root, actions);
    }
    if let Some(placed) = &placed {
        words(ui, &format!("Somebody put this on a board as {placed}, but it is in none of your projects."), theme::body(13.5), look.text);
        ui.add_space(12.0);
    }
    for (i, step) in plan.steps.iter().enumerate() {
        let waits = if step.waits_for.is_empty() { "" } else { "  ·  Waits for an answer" };
        words(ui, &format!("{}. {}", i + 1, step.title), theme::body(14.0), look.text);
        ui.add_space(2.0);
        words(ui, &format!("{}{waits}", step.meets.join(", ")), theme::body(12.5), look.soft);
        ui.add_space(8.0);
    }
    ui.add_space(8.0);
    small(ui, "Name on the board", look.soft);
    ui.add_space(3.0);
    let name = app.requests.name.get_or_insert_with(|| handover::name(request, plan));
    let hint = RichText::new("A few words about what this is for").color(look.soft).font(theme::body(14.0));
    ui.add(TextEdit::singleline(name).id(Id::unique("name on the board")).hint_text(hint).font(theme::body(14.0)).margin(Margin::symmetric(12, 9)).desired_width(ui.available_width().min(WIDE)));
    let named = !name.trim().is_empty();
    ui.add_space(8.0);
    words(ui, "Each step becomes a task, and a question that work waits for becomes one too. Agents read the name, these tasks and the approved requirements, but not this request itself.", theme::body(12.5), look.soft);
    if !app.requests.agreed(&request.id).is_empty() {
        ui.add_space(6.0);
        words(ui, "What was approved also goes into the project as a file, so that Slipway can check the app before a release. Agents only get the examples that they may see.", theme::body(12.5), look.soft);
    }
    ui.add_space(12.0);
    let here = app.local_root();
    let style = if placed.is_some() { Style::Plain } else { Style::Main };
    let busy = app.requests.saves();
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(named && !busy, |ui| {
            let id = request.id.clone();
            match here {
                Some(root) => {
                    if button(ui, &format!("Put on the Board of {}", shorten(name_of(&root), 30)), style).clicked() {
                        let id = id.clone();
                        actions.push(Box::new(move |app, ctx| app.place_request(ctx, &id)));
                    }
                    if button(ui, "New Project…", Style::Plain).clicked() {
                        actions.push(Box::new(move |app, _| app.new_project_for(&id)));
                    }
                }
                None => {
                    if button(ui, "New Project…", style).clicked() {
                        actions.push(Box::new(move |app, _| app.new_project_for(&id)));
                    }
                }
            }
        });
    });
    if app.local_root().is_none() {
        ui.add_space(8.0);
        small(ui, "If there is a project for it already, open that one first.", look.soft);
    }
}
