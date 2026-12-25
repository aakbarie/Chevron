//! The column where you work with agents, and the page where you review what they propose.

use eframe::egui::{
    self, Align, Align2, Frame, Id, Key, Label, Layout, Modifiers, Panel, Popup, Rect, RichText, ScrollArea, Sense, TextEdit, Ui,
    UiBuilder, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};

use crate::agent::{self, Change, Entry, Task, Verdict, Who};
use crate::app::{App, Command};
use crate::checks_view;
use crate::connect::State;
use crate::connect_view;
use crate::memory::Source;
use crate::document::file_name;
use crate::help::{Piece, pieces};
use crate::theme::{self, Icon, Kind, Look, button, describe, icon_button};
use crate::view::{Action, TOP, quiet, row, tip};

const PAD: f32 = 18.0;

fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// What a task is up to, in a word or two.
fn state(task: &Task) -> String {
    match task.waiting() {
        _ if task.working => "Working".into(),
        _ if task.asks => "Waits for your answer".into(),
        0 => "Done".into(),
        n => format!("{} to review", plural(n, "change")),
    }
}

pub fn panel(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let panel = Panel::right("agents").default_size(348.0).size_range(300.0..=560.0).show_separator_line(false);
    panel.frame(Frame::NONE.fill(look.side)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), TOP), Sense::hover());
        let mut icons = row(ui, header.shrink2(vec2(10.0, 0.0)), Layout::right_to_left(Align::Center));
        icons.spacing_mut().item_spacing.x = 0.0;
        if icon_button(&mut icons, Icon::Agents, "Hide Agents").on_hover_text(tip(Command::ToggleAgents)).clicked() {
            actions.push(Box::new(|app, ctx| app.run(ctx, Command::ToggleAgents)));
        }
        if app.agents.current.is_some() && !app.agents.connected.is_empty() && icon_button(&mut icons, Icon::Add, "New Task").on_hover_text("New Task").clicked() {
            actions.push(Box::new(|app, _| {
                app.agents.current = None;
                app.agents.focus = true;
            }));
        }
        theme::write(ui.painter(), header.left_center() + vec2(PAD, 0.0), "Agents", theme::title(22.0), look.text, 200.0);

        if app.agents.connected.is_empty() && app.agents.tasks.is_empty() {
            introduction(app, ui, look, &mut actions);
            return;
        }
        let current = app.agents.current.and_then(|id| app.agents.tasks.iter().find(|t| t.id == id));
        let can_write = match current.map(|t| &t.who) {
            None | Some(Who::Inside(_)) => !app.agents.connected.is_empty(),
            Some(Who::Elsewhere(_)) => true,
            Some(Who::Outside(_)) => false,
        };
        if can_write {
            composer(app, ui, look, &mut actions);
        }
        tasks(app, ui, look, &mut actions);
        if let Some(task) = app.agents.current.and_then(|id| app.agents.tasks.iter().find(|t| t.id == id)) {
            conversation(ui, look, task, app.memory_is_on(), app.review == Some(task.id), &mut actions);
        }
    });
    for action in actions {
        action(app, &ctx);
    }
}

fn column(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let area = ui.available_rect_before_wrap();
    let inner = Rect::from_x_y_ranges(area.left() + PAD..=area.right() - PAD, area.y_range());
    ui.scope_builder(UiBuilder::new().max_rect(inner), contents);
}

/// Shown until there is something to do with agents.
fn introduction(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    column(ui, |ui| {
        ui.add_space(10.0);
        let text = "What agents propose arrives here. You see each change before it is saved, and you decide.";
        ui.label(RichText::new(text).font(theme::prose(19.0)).line_height(Some(27.0)));
        ui.add_space(22.0);
        for link in &app.outside.links {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
            let (name, text) = (link.client.name(), connect_view::state(link));
            let ready = agent::Agent::ALL.iter().any(|a| a.client() == link.client) && link.program.is_some() && link.state == State::Off;
            let text = if ready { "Ready to use" } else { text };
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {text}")));
            let p = ui.painter();
            p.hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, look.line));
            let end = theme::write(p, rect.left_center(), name, theme::strong(13.5), look.text, rect.width());
            let text = theme::set(p, text, theme::body(12.5), look.soft, rect.right() - end - 10.0);
            p.galley(pos2(rect.right() - text.size().x, rect.center().y - text.size().y / 2.0), text, look.soft);
        }
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), egui::Stroke::new(1.0, look.line));
        ui.add_space(16.0);
        let connected = app.outside.links.iter().any(|l| l.state == State::On);
        // It is there all the time, next to the user's own work, so it does not call for attention.
        if button(ui, "Connect Agents…", Kind::Plain).clicked() {
            actions.push(Box::new(|app, ctx| app.run(ctx, Command::ConnectAgents)));
        }
        if connected {
            ui.add_space(14.0);
            let text = "Let one work here, or start one in the folder of a project and tell it to use Chevron.";
            ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
        }
    });
}

/// The list of tasks. With only one there is nothing to choose, so it is left out.
fn tasks(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    if app.agents.tasks.len() < 2 && app.agents.current.is_some() {
        return;
    }
    ScrollArea::vertical().id_salt("tasks").max_height(ui.available_height() * 0.36).auto_shrink([false, true]).show(ui, |ui| {
        for task in app.agents.tasks.iter().rev() {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
            let selected = app.agents.current == Some(task.id);
            describe(&response, selected, &task.title);
            let shape = rect.shrink2(vec2(8.0, 1.0));
            let p = ui.painter();
            if selected || response.hovered() {
                p.rect_filled(shape, 9.0, if selected { look.fill } else { look.fill.gamma_multiply(0.55) });
            }
            let x = rect.left() + PAD;
            let width = shape.right() - x - 10.0;
            theme::write(p, pos2(x, rect.center().y - 8.5), &task.title, theme::strong(13.0), look.text, width);
            let mut at = x;
            if task.working || task.asks || task.waiting() > 0 {
                p.circle_filled(pos2(x + 3.5, rect.center().y + 9.5), 3.0, if task.working { look.working } else { look.spark });
                at += 13.0;
            }
            let line = format!("{}  ·  {}", task.who.name(), state(task));
            theme::write(p, pos2(at, rect.center().y + 9.5), &line, theme::body(12.0), look.soft, shape.right() - at - 10.0);
            if response.clicked() {
                let id = task.id;
                actions.push(Box::new(move |app, _| {
                    app.agents.current = Some(id);
                    // Keep showing the changes that belong to the conversation.
                    app.review = app.review.map(|_| id);
                }));
            }
        }
    });
    ui.add_space(8.0);
}

fn conversation(ui: &mut Ui, look: &Look, task: &Task, can_keep: bool, reviewing: bool, actions: &mut Vec<Action>) {
    let id = task.id;
    ScrollArea::vertical().id_salt(("conversation", id)).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
        column(ui, |ui| {
            for (i, entry) in task.entries.iter().enumerate() {
                match entry {
                    Entry::You(text) => {
                        ui.add_space(10.0);
                        Frame::NONE.fill(look.fill).corner_radius(12.0).inner_margin(egui::Margin::symmetric(13, 10)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(text).line_height(Some(20.0)));
                        });
                        ui.add_space(12.0);
                    }
                    Entry::Agent(text) => {
                        prose(ui, look, text);
                    }
                    Entry::Step(text) => {
                        ui.label(RichText::new(text).font(theme::body(12.5)).color(look.soft));
                        ui.add_space(6.0);
                    }
                    Entry::Context { sources, projects } => {
                        background(ui, look, (id, i), sources, *projects, actions);
                        ui.add_space(12.0);
                    }
                    Entry::Problem(text) => {
                        ui.label(RichText::new(text).font(theme::body(13.0)).color(look.danger));
                        ui.add_space(8.0);
                    }
                }
            }
            let answer = task.entries.iter().rev().find_map(|e| if let Entry::Agent(text) = e { Some(text) } else { None });
            if let Some(answer) = answer.filter(|_| can_keep && !task.working && !task.asks && !matches!(task.who, Who::Outside(_))) {
                // Lines up with the text above it.
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                let ui = &mut row(ui, line.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
                if quiet(ui, look, "Keep as Note…").on_hover_text("Agents can use it in every project from then on").clicked() {
                    let (title, answer) = (task.title.clone(), answer.clone());
                    actions.push(Box::new(move |app, ctx| app.offer_note(ctx, title, answer)));
                }
            }
            if !task.changes.is_empty() {
                ui.add_space(4.0);
                for change in &task.changes {
                    summary(ui, look, change);
                }
                checks_view::line(ui, look, task);
                ui.add_space(12.0);
                let waiting = task.waiting();
                let label = match waiting {
                    0 => "Show Changes".to_owned(),
                    n => format!("Review {}", if n == 1 { "Change".into() } else { format!("{n} Changes") }),
                };
                // They are on show already, and only one button at a time asks to be pressed.
                if !reviewing && button(ui, &label, if waiting > 0 { Kind::Main } else { Kind::Plain }).clicked() {
                    actions.push(Box::new(move |app, _| {
                        app.front();
                        app.review = Some(id);
                    }));
                }
                ui.add_space(14.0);
            }
            if task.working || task.asks {
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(8.0, 20.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.0, if task.asks { look.spark } else { look.working });
                    let text = if task.asks { "waits for your answer" } else { "is working" };
                    ui.label(RichText::new(format!("{} {text}", task.who.name())).font(theme::body(12.5)).color(look.soft));
                    if quiet(ui, look, "Stop").clicked() {
                        actions.push(Box::new(move |app, _| app.stop(id)));
                    }
                });
            }
            ui.add_space(12.0);
        });
    });
}

/// What an agent says. Code and lists look like what they are.
fn prose(ui: &mut Ui, look: &Look, text: &str) {
    for piece in pieces(text) {
        match piece {
            Piece::Title(title) => {
                ui.add_space(4.0);
                ui.label(RichText::new(title).font(theme::prose_strong(18.0)).line_height(Some(25.0)));
                ui.add_space(4.0);
            }
            Piece::Words(words) => match words.strip_prefix("- ").or_else(|| words.strip_prefix("* ")) {
                Some(point) => {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let (dot, _) = ui.allocate_exact_size(vec2(16.0, 25.0), Sense::hover());
                        ui.painter().circle_filled(dot.left_center() + vec2(4.0, 1.0), 2.0, look.soft);
                        ui.add(Label::new(RichText::new(point).font(theme::prose(18.0)).line_height(Some(25.0))).wrap());
                    });
                    ui.add_space(3.0);
                }
                None => {
                    ui.label(RichText::new(words).font(theme::prose(18.0)).line_height(Some(25.0)));
                    ui.add_space(8.0);
                }
            },
            Piece::Code(code) => {
                ui.add_space(4.0);
                Frame::NONE.fill(look.page).corner_radius(10.0).inner_margin(egui::Margin::symmetric(11, 9)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(code).font(theme::code(12.0)).line_height(Some(18.0))).wrap());
                });
                ui.add_space(9.0);
            }
        }
    }
    ui.add_space(2.0);
}

/// Everything the agent got from Memory Alpha. Each passage opens to show the exact text.
fn background(ui: &mut Ui, look: &Look, id: (u64, usize), sources: &[Source], projects: usize, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    theme::draw_icon(ui.painter(), rect.left_center() + vec2(8.0, 0.0), Icon::Memory, look.soft);
    theme::write(ui.painter(), rect.left_center() + vec2(22.0, 0.0), "Shared from Memory Alpha", theme::strong(12.5), look.soft, rect.width() - 22.0);
    for (i, source) in sources.iter().enumerate() {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
        let key = Id::unique(("shared", id, i));
        let mut open = ui.data(|d| d.get_temp(key)).unwrap_or(false);
        let name = format!("{}/{}", source.place, source.name);
        describe(&response, open, &name);
        if response.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(key, open));
        }
        let turn = ui.ctx().animate_bool_with_time(key, open, 0.12);
        let p = ui.painter();
        theme::disclosure(p, rect.left_center() + vec2(8.0, 0.0), turn, look.soft);
        let near = response.hovered() || response.has_focus();
        let end = theme::write(p, rect.left_center() + vec2(22.0, 0.0), file_name(&source.name), theme::body(13.0), if near { look.accent } else { look.text }, rect.width() * 0.62);
        // How old it is tells the user whether the agent builds on something that has changed since.
        let place = [Some(source.place.clone()), source.age()].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
        theme::write(p, pos2(end + 8.0, rect.center().y), &place, theme::body(12.5), look.soft, rect.right() - end - 8.0);
        if open {
            Frame::NONE.fill(look.page).corner_radius(10.0).inner_margin(10.0).show(ui, |ui| {
                ScrollArea::vertical().id_salt(key).max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(Label::new(RichText::new(&source.text).font(theme::code(11.5)).line_height(Some(17.0))).wrap());
                });
                ui.add_space(4.0);
                if quiet(ui, look, "Open File").clicked() {
                    let (path, line) = (source.path.clone(), source.line.map(|l| l + source.best));
                    actions.push(Box::new(move |app, ctx| app.open_at(ctx, path, line)));
                }
            });
            ui.add_space(4.0);
        }
    }
    if projects > 0 {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let text = format!("Names and descriptions of {}", plural(projects, "project"));
        theme::write(ui.painter(), rect.left_center() + vec2(22.0, 0.0), &text, theme::body(12.5), look.soft, rect.width() - 22.0);
    }
}

/// One changed file in a line: its name and how much changes.
fn summary(ui: &mut Ui, look: &Look, change: &Change) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, look.line));
    let right = match change.verdict {
        Verdict::Waiting | Verdict::Saving => counts(p, rect.right_center(), look, change),
        Verdict::Accepted => p.text(rect.right_center(), Align2::RIGHT_CENTER, "Accepted", theme::body(12.0), look.soft).left(),
        Verdict::Rejected => p.text(rect.right_center(), Align2::RIGHT_CENTER, "Rejected", theme::body(12.0), look.soft).left(),
    };
    theme::write(p, rect.left_center(), file_name(&change.name), theme::body(13.0), look.text, right - rect.left() - 12.0);
}

/// Lines added and removed, ending at `right`. Returns where they start.
fn counts(p: &egui::Painter, right: egui::Pos2, look: &Look, change: &Change) -> f32 {
    let mut at = right;
    for (n, sign, colour) in [(change.removed, '−', look.danger), (change.added, '+', look.code.string)] {
        if n > 0 {
            at.x = p.text(at, Align2::RIGHT_CENTER, format!("{sign}{n}"), theme::strong(12.0), colour).left() - 7.0;
        }
    }
    at.x
}

fn composer(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let agents = &mut app.agents;
    let current = agents.current.and_then(|id| agents.tasks.iter().find(|t| t.id == id));
    let far = current.and_then(|t| if let Who::Elsewhere(contact) = &t.who { Some((format!("{}  ·  {}", contact.name, contact.host()), t.working)) } else { None });
    // Those that run elsewhere only get what the user gives them.
    let memory = (app.settings.notes.is_some() && far.is_none()).then_some(app.settings.use_memory);
    let (hint, fixed) = match (current, &far) {
        (Some(_), Some((name, _))) => ("Reply…", Some(name.as_str())),
        (Some(task), None) => ("Reply…", Some(task.who.name())),
        (None, _) => ("Ask for a change…", None),
    };
    let busy = far.as_ref().is_some_and(|f| f.1);
    Panel::bottom("composer").show_separator_line(false).frame(Frame::NONE.inner_margin(12.0)).show(ui, |ui| {
        let frame = Frame::NONE.fill(look.page).stroke(egui::Stroke::new(1.0, look.line)).corner_radius(14.0).inner_margin(12.0);
        frame.show(ui, |ui| {
            let id = Id::unique("ask box");
            let has_focus = ui.memory(|m| m.has_focus(id));
            // Enter sends. Shift+Enter starts a new line.
            let mut send = has_focus
                && ui.input_mut(|i| {
                    !i.modifiers.shift && (i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::COMMAND, Key::Enter))
                });
            let limit = ui.ctx().content_rect().height() * 0.3;
            ScrollArea::vertical().id_salt("ask").max_height(limit).show(ui, |ui| {
                let hint = RichText::new(hint).color(look.soft);
                let input = TextEdit::multiline(&mut agents.draft).id(id).hint_text(hint).frame(Frame::NONE).desired_rows(2);
                let input = ui.add(input.desired_width(f32::INFINITY));
                if std::mem::take(&mut agents.focus) {
                    input.request_focus();
                }
            });
            ui.add_space(6.0);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            {
                let ui = &mut row(ui, line, Layout::right_to_left(Align::Center));
                let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                describe(&response, false, "Send");
                let ready = !agents.draft.trim().is_empty() && !busy;
                ui.painter().circle_filled(rect.center(), 14.0, if ready { look.accent } else { look.fill });
                theme::draw_icon(ui.painter(), rect.center(), Icon::Up, if ready { look.on_accent } else { look.soft });
                send |= response.clicked();
                if let Some(on) = memory {
                    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                    describe(&response, on, "Use Memory Alpha");
                    if response.hovered() || response.has_focus() {
                        ui.painter().rect_filled(rect, 8.0, look.fill);
                    }
                    theme::draw_icon(ui.painter(), rect.center(), Icon::Memory, if on { look.accent } else { look.faint });
                    let hint = if on { "Agents get what fits from Memory Alpha" } else { "Agents get nothing from Memory Alpha" };
                    if response.on_hover_text(hint).clicked() {
                        actions.push(Box::new(move |app, ctx| {
                            app.settings.use_memory = !on;
                            app.save_settings(ctx);
                        }));
                    }
                }
            }
            {
                // The name lines up with the text above it, not with the edge of its button.
                let ui = &mut row(ui, line.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
                let name = |i: usize| agents.connected.get(i).map_or("", |a| a.name());
                if let Some(name) = fixed {
                    ui.add_space(7.0);
                    ui.label(RichText::new(name).font(theme::body(12.0)).color(look.soft));
                } else {
                    let chosen = quiet(ui, look, name(agents.chosen));
                    Popup::menu(&chosen).show(|ui| {
                        for i in 0..agents.connected.len() {
                            if ui.button(name(i)).clicked() {
                                actions.push(Box::new(move |app, _| {
                                    app.agents.chosen = i;
                                    app.agents.focus = true;
                                }));
                            }
                        }
                    });
                }
            }
            if send {
                actions.push(Box::new(|app, ctx| app.ask(ctx)));
            }
        });
    });
}

// ---- Reviewing

pub fn review(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let size = app.settings.font_size;
    let Some(task) = app.review.and_then(|id| app.agents.tasks.iter().find(|t| t.id == id)) else {
        app.review = None;
        return;
    };
    let id = task.id;
    let mut decisions: Vec<(usize, bool)> = Vec::new();
    let mut actions: Vec<Action> = Vec::new();
    let waiting: Vec<usize> = (0..task.changes.len()).filter(|i| task.changes[*i].verdict == Verdict::Waiting).collect();

    ScrollArea::vertical().id_salt(("review", id)).auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let area = ui.available_rect_before_wrap();
        let inner = Rect::from_x_y_ranges(area.left() + 40.0..=area.right() - 28.0, area.y_range());
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.add_space(24.0);
            let text = theme::title(34.0);
            ui.add(Label::new(RichText::new(&task.title).font(text).extra_letter_spacing(theme::tracking(34.0))).wrap());
            ui.add_space(6.0);
            let sum = |f: fn(&Change) -> usize| task.changes.iter().map(f).sum::<usize>();
            let (added, removed) = (sum(|c| c.added), sum(|c| c.removed));
            let files = plural(task.changes.len(), "file");
            let detail = format!("{}  ·  {files}  ·  {} added, {removed} removed", task.who.name(), plural(added, "line"));
            ui.label(RichText::new(detail).font(theme::body(13.0)).color(look.soft));
            ui.add_space(18.0);
            checks_view::section(app, ui, look, task, &mut actions);
            ui.horizontal(|ui| match waiting.len() {
                0 => _ = ui.label(RichText::new("You have decided on every change.").color(look.soft)),
                1 => {}
                _ => {
                    for (label, kind, accept) in [("Accept All", Kind::Main, true), ("Reject All", Kind::Plain, false)] {
                        if button(ui, label, kind).clicked() {
                            decisions.extend(waiting.iter().map(|i| (*i, accept)));
                        }
                    }
                }
            });
            ui.add_space(20.0);
            for (index, change) in task.changes.iter().enumerate() {
                if let Some(accept) = file(ui, look, change, waiting.len() == 1, size) {
                    decisions.push((index, accept));
                }
                ui.add_space(34.0);
            }
        });
    });
    for (index, accept) in decisions {
        app.decide(&ctx, id, index, accept);
    }
    for action in actions {
        action(app, &ctx);
    }
    if app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

/// One file's changes. Returns the decision, if one was just made.
fn file(ui: &mut Ui, look: &Look, change: &Change, only: bool, size: f32) -> Option<bool> {
    let mut decision = None;
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let mut right = row(ui, header, Layout::right_to_left(Align::Center));
    right.spacing_mut().item_spacing.x = 8.0;
    let name = file_name(&change.name);
    match change.verdict {
        Verdict::Waiting => {
            for (label, kind, accept) in [("Accept", if only { Kind::Main } else { Kind::Plain }, true), ("Reject", Kind::Plain, false)] {
                let response = button(&mut right, label, kind);
                // Several files have the same buttons, so say which is which.
                describe(&response, false, &format!("{label} {name}"));
                if response.clicked() {
                    decision = Some(accept);
                }
            }
        }
        verdict => {
            let text = match verdict {
                Verdict::Saving => "Saving…",
                Verdict::Accepted => "Accepted",
                _ => "Rejected",
            };
            right.label(RichText::new(text).color(look.soft).font(theme::body(13.0)));
        }
    }
    right.add_space(6.0);
    let p = ui.painter();
    let limit = counts(p, pos2(right.min_rect().left(), header.center().y), look, change) - 10.0;
    let end = theme::write(p, header.left_center(), name, theme::strong(15.0), look.text, limit - header.left());
    let place = match (&change.before, change.name.rsplit_once('/')) {
        (None, Some((folder, _))) => format!("New file in {}", folder.replace('/', " › ")),
        (None, None) => "New file".to_owned(),
        (_, Some((folder, _))) => folder.replace('/', " › "),
        _ => String::new(),
    };
    theme::write(p, pos2(end + 10.0, header.center().y), &place, theme::body(12.5), look.soft, limit - end - 10.0);

    for why in &change.why {
        ui.add(Label::new(RichText::new(why).font(theme::prose(17.0)).line_height(Some(23.0))).wrap());
        ui.add_space(8.0);
    }

    lines(ui, look, &change.path, &change.lines, size, change.verdict == Verdict::Rejected);
    decision
}

/// A line with a mark for each character that would not show, or `None` if there is none.
fn marked(look: &Look, text: &str, size: f32, colour: egui::Color32) -> Option<LayoutJob> {
    let hidden = agent::hidden(text);
    let mut job = LayoutJob::default();
    let mut from = 0;
    for (at, c) in &hidden {
        job.append(&text[from..*at], 0.0, TextFormat::simple(theme::code(size), colour));
        job.append(&format!("<U+{:04X}>", u32::from(*c)), 0.0, TextFormat::simple(theme::code_strong(size), look.danger));
        from = at + c.len_utf8();
    }
    job.append(&text[from..], 0.0, TextFormat::simple(theme::code(size), colour));
    (!hidden.is_empty()).then_some(job)
}

/// Changed lines, as they are in the file.
pub fn lines(ui: &mut Ui, look: &Look, id: &str, lines: &[agent::Line], size: f32, settled: bool) {
    let line = (size * 1.55).round();
    let digit = ui.fonts_mut(|f| f.glyph_width(&theme::code(size), '0'));
    let gutter = digit * 6.0;
    // Long lines scroll sideways together, under one bar.
    ScrollArea::horizontal().id_salt(("changes", id)).show(ui, |ui| {
        // A mark for a hidden character is up to nine letters long.
        let longest = lines.iter().map(|l| l.text.chars().count() + agent::hidden(&l.text).len() * 9).max().unwrap_or(0);
        let width = (gutter + digit * (longest + 2) as f32).max(ui.available_width());
        for l in lines {
            let height = if l.kind == agent::Kind::Gap { line * 0.8 } else { line };
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let (paper, sign, ink) = match l.kind {
                agent::Kind::Added => (look.added, "+", look.code.string),
                agent::Kind::Removed => (look.removed, "−", look.danger),
                agent::Kind::Same => (look.page, "", look.soft),
                agent::Kind::Gap => {
                    theme::draw_icon(ui.painter(), pos2(rect.left() + digit * 3.0, rect.center().y), Icon::More, look.faint);
                    continue;
                }
            };
            let p = ui.painter();
            if !settled {
                p.rect_filled(rect, 0.0, paper);
            }
            let y = rect.center().y;
            p.text(pos2(rect.left() + digit * 3.6, y), Align2::RIGHT_CENTER, l.number, theme::code(size * 0.86), look.soft);
            p.text(pos2(rect.left() + digit * 4.6, y), Align2::LEFT_CENTER, sign, theme::code_strong(size), ink);
            let colour = if settled { look.soft } else { look.text };
            let at = pos2(rect.left() + gutter + digit * 0.6, y);
            if let Some(job) = marked(look, &l.text, size, colour) {
                let galley = p.layout_job(job);
                p.galley(at - vec2(0.0, galley.size().y / 2.0), galley, colour);
                continue;
            }
            p.text(at, Align2::LEFT_CENTER, &l.text, theme::code(size), colour);
        }
    });
}
