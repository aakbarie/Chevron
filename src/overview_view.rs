//! The page with all projects: a list of them, or one board with the tasks of all of them.

use eframe::egui::{
    self, Align, Align2, Frame, Id, Key, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, pos2, vec2,
};

use crate::app::{App, Command};
use crate::board::{Item, State};
use crate::board_view::{Dragged, Face, card, due, segments};
use crate::memory::same_path;
use crate::memory_view::plural;
use crate::overview::{Project, task_fits};
use crate::theme::{self, Kind as Style, Look, button, describe};
use crate::view::{Action, quiet, row};

const ROW: f32 = 68.0;
const HEAD: f32 = 38.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let projects = app.overview.projects.clone();
    ScrollArea::vertical().id_salt("all projects").auto_shrink(false).show(ui, |ui| {
        let area = ui.available_rect_before_wrap();
        let side: f32 = if area.width() < 760.0 { 16.0 } else { 30.0 };
        let column = area.shrink2(vec2(side.min(area.width() / 2.0), 0.0));
        ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            heading(app, ui, look, &projects, &mut actions);
            trouble(app, ui, look, &mut actions);
            if projects.is_empty() {
                if app.overview.loaded {
                    start(ui, look, &mut actions);
                }
            } else {
                controls(app, ui, look);
                if app.overview.as_board {
                    ScrollArea::horizontal().id_salt("all tasks").auto_shrink([false, true]).show(ui, |ui| columns(app, ui, look, &projects, &mut actions));
                } else {
                    list(app, ui, look, &projects, &mut actions);
                }
            }
            ui.add_space(28.0);
        });
    });
    for action in actions {
        action(app, &ctx);
    }
    if app.overview.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        // The first one clears the search.
        if app.overview.search.is_empty() { app.back() } else { app.overview.search.clear() }
    }
}

fn heading(app: &App, ui: &mut Ui, look: &Look, projects: &[Project], actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
    let mut right = row(ui, Rect::from_min_size(pos2(rect.left(), rect.top() + 22.0), vec2(rect.width(), 40.0)), Layout::right_to_left(Align::Center));
    // The name of the page counts more than long buttons.
    let short = rect.width() < 560.0;
    if !projects.is_empty() {
        if button(&mut right, if short { "Add…" } else { "Add Projects…" }, Style::Main).clicked() {
            actions.push(Box::new(|app, ctx| app.offer_projects(ctx, None, None)));
        }
        right.add_space(4.0);
        let waiting: usize = projects.iter().map(|p| p.waiting).sum();
        if waiting > 0 {
            let label = if short { format!("Send {waiting}…") } else { format!("Send {}…", plural(waiting, "Change")) };
            if button(&mut right, &label, Style::Plain).clicked() {
                actions.push(Box::new(|app, ctx| app.offer_changes(ctx, None)));
            }
            right.add_space(4.0);
        }
        if !app.services.running.is_empty() {
            right.label(RichText::new("Updating…").font(theme::body(12.0)).color(look.soft));
        } else if projects.iter().any(|p| !p.board.sources.is_empty()) && quiet(&mut right, look, "Update").clicked() {
            actions.push(Box::new(|app, ctx| app.update_plans(ctx, true)));
        }
    }
    let limit = right.min_rect().left() - rect.left() - 12.0;
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 40.0), "All Projects", theme::title(36.0), look.text, limit);
    let count = |state: State| projects.iter().map(|p| p.count(state)).sum::<usize>();
    let review = count(State::Review);
    let open = count(State::ToDo) + count(State::Doing) + review;
    let mut detail = if projects.is_empty() { "One place for all of them, wherever their plans are".to_owned() } else { plural(projects.len(), "project") };
    if open > 0 {
        detail += &format!("  ·  {}", plural(open, "open task"));
    }
    if review > 0 {
        detail += &format!("  ·  {review} to look at");
    }
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 74.0), &detail, theme::body(13.0), look.soft, rect.width());
}

/// What keeps a plan from being updated, each with the way out.
fn trouble(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let mut line = |text: &str, sign_in: Option<Action>| {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
        let mut right = row(ui, rect, Layout::right_to_left(Align::Center));
        if let Some(act) = sign_in
            && button(&mut right, "Sign In…", Style::Plain).clicked()
        {
            actions.push(act);
        }
        let limit = right.min_rect().left() - rect.left() - 28.0;
        ui.painter().circle_filled(rect.left_center() + vec2(4.0, 0.0), 3.5, look.spark);
        theme::write(ui.painter(), rect.left_center() + vec2(16.0, 0.0), text, theme::body(13.5), look.text, limit);
    };
    for (service, server, count) in app.locked_plans() {
        line(&format!("Sign in to {} to update {}", service.name(), plural(count, "project")), Some(Box::new(move |app, _| app.offer_sign_in(service, Some(server)))));
    }
    for one in &app.services.trouble {
        let service = one.service;
        line(&one.text, one.sign_in.then(|| Box::new(move |app: &mut App, _: &_| app.offer_sign_in(service, None)) as Action));
    }
    if !app.locked_plans().is_empty() || !app.services.trouble.is_empty() {
        ui.add_space(14.0);
    }
}

fn start(ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    ui.add_space(18.0);
    ui.scope(|ui| {
        ui.set_max_width(560.0);
        ui.label(RichText::new("Bring your projects together").font(theme::prose(24.0)));
        ui.add_space(6.0);
        let text = "Plans from Azure DevOps, TeamDynamix and Wrike become boards here, beside the projects that you start yourself. You work on all of them in the same way.";
        ui.add(egui::Label::new(RichText::new(text).font(theme::body(13.5)).color(look.soft)).wrap());
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            if button(ui, "Add Projects…", Style::Main).clicked() {
                actions.push(Box::new(|app, ctx| app.offer_projects(ctx, None, None)));
            }
            if button(ui, "New Project…", Style::Plain).clicked() {
                actions.push(Box::new(|app, ctx| app.run(ctx, Command::NewProject)));
            }
        });
    });
}

fn controls(app: &mut App, ui: &mut Ui, look: &Look) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let line = Rect::from_min_size(rect.min, vec2(rect.width(), 32.0));
    let switch = Rect::from_min_size(line.min, vec2(196.0f32.min(line.width()), 32.0));
    let names = [("Projects", "Show Projects".to_owned()), ("Board", "Show All Tasks".to_owned())];
    if let Some(chosen) = segments(ui, look, switch, &names, app.overview.as_board as usize) {
        app.overview.as_board = chosen == 1;
    }
    let mut start = switch.right() + 10.0;
    if app.overview.as_board {
        let mut left = row(ui, line.with_min_x(start), Layout::left_to_right(Align::Center));
        let on = app.overview.mine;
        let text = theme::set(left.painter(), "Only Mine", if on { theme::strong(12.5) } else { theme::body(12.5) }, if on { look.on_accent } else { look.text }, 100.0);
        let (chip, response) = left.allocate_exact_size(vec2(text.size().x + 24.0, 28.0), Sense::click());
        describe(&response, on, "Only Mine");
        left.painter().rect_filled(chip, 14.0, if on { look.accent } else if response.hovered() || response.has_focus() { look.fill } else { look.side });
        left.painter().galley(chip.center() - text.size() / 2.0, text, look.text);
        if response.clicked() {
            app.overview.mine = !on;
        }
        start = chip.right() + 10.0;
    }
    let field = line.with_min_x(start.max(line.right() - 300.0));
    if field.width() < 60.0 {
        return;
    }
    ui.painter().rect_filled(field, 9.0, look.side);
    theme::draw_icon(ui.painter(), field.left_center() + vec2(16.0, 0.0), theme::Icon::Search, look.soft);
    let hint = RichText::new(if app.overview.as_board { "Task, person or project" } else { "Project, person or service" }).color(look.soft).font(theme::body(13.0));
    let input = TextEdit::singleline(&mut app.overview.search).id(Id::unique("search all projects")).hint_text(hint).font(theme::body(13.0)).frame(Frame::NONE).align(Align2::LEFT_CENTER).margin(Margin::ZERO);
    // In a part of its own, so that the page goes on below the whole line and not below the field.
    let inner = field.with_min_x(field.left() + 30.0).shrink2(vec2(0.0, 4.0)).translate(vec2(0.0, -1.5));
    let input = row(ui, inner, Layout::left_to_right(Align::Center)).add_sized(inner.size(), input);
    if std::mem::take(&mut app.overview.focus) {
        input.request_focus();
    }
}

// ---- As a list

fn list(app: &App, ui: &mut Ui, look: &Look, projects: &[Project], actions: &mut Vec<Action>) {
    let search = app.overview.search.trim().to_lowercase();
    let shown = projects.iter().filter(|p| p.fits(&search) || p.board.items.iter().any(|i| task_fits(i, &search)));
    let mut any = false;
    for project in shown {
        any = true;
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        if response.clicked() {
            let root = project.root.clone();
            actions.push(Box::new(move |app, ctx| app.open_board_of(ctx, root, None)));
        }
        let (parts, signals) = about(app, project);
        describe(&response, false, &format!("{}, {}", project.name(), parts.iter().chain(&signals).cloned().collect::<Vec<_>>().join(", ")));
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let p = ui.painter();
        p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
        if response.hovered() || response.has_focus() {
            p.rect_filled(rect.expand2(vec2(12.0, 0.0)).shrink2(vec2(0.0, 1.0)), 11.0, look.hover);
        }
        // The right side says how far it is, if there is room.
        let wide = rect.width() > 620.0;
        let measure = Rect::from_min_max(pos2(if wide { rect.left() + rect.width() * 0.6 } else { rect.right() }, rect.top()), rect.max);
        let limit = measure.left() - rect.left() - if wide { 28.0 } else { 0.0 };
        theme::write(p, pos2(rect.left(), rect.top() + 25.0), project.name(), theme::prose(21.0), look.text, limit);
        let mut x = theme::write(p, pos2(rect.left(), rect.top() + 48.0), &parts.join("  ·  "), theme::body(12.5), look.soft, limit);
        for text in &signals {
            if x + 40.0 < rect.left() + limit {
                p.circle_filled(pos2(x + 15.0, rect.top() + 48.0), 3.0, look.spark);
                x = theme::write(p, pos2(x + 24.0, rect.top() + 48.0), text, theme::body(12.5), look.text, rect.left() + limit - x - 24.0);
            }
        }
        if wide {
            progress(p, look, measure, project);
        }
        response.on_hover_text(&project.root);
    }
    if !any {
        ui.add_space(20.0);
        ui.label(RichText::new("Nothing fits this search").font(theme::body(13.5)).color(look.soft));
    }
}

/// Where a project lives and what is going on, and what waits for the user.
fn about(app: &App, project: &Project) -> (Vec<String>, Vec<String>) {
    let services: Vec<&str> = project.services().into_iter().map(|s| s.name()).collect();
    let mut parts = Vec::new();
    if !services.is_empty() {
        parts.push(services.join(" and "));
    }
    if app.is_shared(&project.root) {
        parts.push("Team".into());
    }
    if parts.is_empty() {
        parts.push("Chevron".into());
    }
    let review = project.count(State::Review);
    let open = project.count(State::ToDo) + project.count(State::Doing) + review;
    if project.board.items.is_empty() {
        parts.push("No plan yet".into());
    } else {
        parts.push(format!("{open} open"));
    }
    let mut signals = Vec::new();
    if review > 0 {
        signals.push(format!("{review} to look at"));
    }
    let changes: usize = app.agents.tasks.iter().filter(|t| same_path(&t.root, &project.root)).map(|t| t.waiting()).sum();
    if changes > 0 {
        signals.push(format!("{} to review", plural(changes, "change")));
    }
    if project.waiting > 0 {
        signals.push(format!("{} to send", plural(project.waiting, "change")));
    }
    (parts, signals)
}

fn progress(p: &egui::Painter, look: &Look, rect: Rect, project: &Project) {
    let done = project.count(State::Done);
    let all = State::ALL.iter().map(|s| project.count(*s)).sum::<usize>();
    let y = rect.top() + 48.0;
    if all > 0 {
        let bar = Rect::from_min_size(pos2(rect.left(), rect.top() + 24.0), vec2(rect.width(), 3.0));
        p.rect_filled(bar, 1.5, look.line);
        if done > 0 {
            p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * done as f32 / all as f32, 3.0)), 1.5, if done == all { look.code.string } else { look.accent });
        }
        theme::write(p, pos2(rect.left(), y), &format!("{done} of {all}"), theme::body(12.5), look.soft, 80.0);
    }
    if let Some((item, date)) = project.next() {
        let (when, late) = due(date);
        let when = theme::set(p, &when, theme::body(12.5), if late { look.danger } else { look.soft }, 140.0);
        let right = rect.right() - when.size().x;
        p.galley(pos2(right, y - when.size().y / 2.0), when, look.soft);
        let room = right - rect.left() - 92.0;
        let name = theme::set(p, &item.title, theme::body(12.5), look.text, room.max(0.0));
        if room > 40.0 {
            p.galley(pos2(right - 10.0 - name.size().x, y - name.size().y / 2.0), name, look.text);
        }
    }
}

// ---- As one board

/// Whether a name on a card is one of these. A card may name several people.
fn is_among(item: &Item, names: &[String]) -> bool {
    item.who.as_deref().is_some_and(|w| w.split(',').any(|one| names.iter().any(|n| n.trim().eq_ignore_ascii_case(one.trim()))))
}

fn columns(app: &mut App, ui: &mut Ui, look: &Look, projects: &[Project], actions: &mut Vec<Action>) {
    let search = app.overview.search.trim().to_lowercase();
    let me = app.overview.mine.then(|| app.settings.mine());
    let shown = |project: &Project, item: &Item| (project.fits(&search) || task_fits(item, &search)) && me.as_ref().is_none_or(|names| is_among(item, names));
    let gap = if ui.available_width() < 700.0 { 8.0 } else { 12.0 };
    let width = ((ui.available_width() - gap * 3.0) / 4.0).max(148.0);
    let limit = app.overview.limit;
    let lists = State::ALL.map(|state| {
        let mut all: Vec<(&Project, &Item)> = projects.iter().flat_map(|p| p.board.column(state).filter(|i| shown(p, i)).map(move |i| (p, i))).collect();
        if state == State::Done {
            // What was finished last in each project comes first.
            all.sort_by(|a, b| b.1.order.total_cmp(&a.1.order));
        } else {
            // What is due comes first, and then the order of each board counts.
            all.sort_by_key(|(_, i)| (i.due.is_none(), i.due));
        }
        let count = all.len();
        let faces: Vec<(String, Face)> = all.into_iter().take(limit).map(|(p, i)| (p.root.clone(), Face::new(app, ui, look, &p.board, i, width - 16.0, Some(&p.root)))).collect();
        (count, faces)
    });
    let tall = |i: usize| HEAD + lists[i].1.iter().map(|f| f.1.tall + 8.0).sum::<f32>() + if lists[i].0 > lists[i].1.len() { 40.0 } else { 8.0 };
    let left = ui.ctx().content_rect().bottom() - ui.cursor().top() - 64.0;
    let height = (0..4).map(tall).fold(left.max(160.0), f32::max);
    let (area, _) = ui.allocate_exact_size(vec2(width * 4.0 + gap * 3.0, height), Sense::hover());
    let dragged = egui::DragAndDrop::payload::<Dragged>(ui.ctx());
    for (i, (state, (count, list))) in State::ALL.into_iter().zip(&lists).enumerate() {
        let rect = Rect::from_min_size(area.min + vec2(i as f32 * (width + gap), 0.0), vec2(width, height));
        ui.painter().rect_filled(rect, 13.0, look.side);
        let end = theme::write(ui.painter(), pos2(rect.left() + 14.0, rect.top() + 20.0), state.name(), theme::strong(13.5), look.text, width - 50.0);
        theme::write(ui.painter(), pos2(end + 8.0, rect.top() + 20.0), &count.to_string(), theme::body(12.5), look.soft, 40.0);
        let mut y = rect.top() + HEAD;
        for (root, face) in list {
            let place = Rect::from_min_size(pos2(rect.left() + 8.0, y), vec2(width - 16.0, face.tall));
            let away = dragged.as_ref().is_some_and(|d| d.0 == *root && d.1 == face.item.key);
            card(ui, look, place, face, away, actions);
            y += face.tall + 8.0;
        }
        if *count > list.len() {
            let mut line = row(ui, Rect::from_min_size(pos2(rect.left() + 8.0, y - 2.0), vec2(width - 16.0, 30.0)), Layout::left_to_right(Align::Center));
            if quiet(&mut line, look, &format!("Show {} More", count - list.len())).clicked() {
                app.overview.limit += 200;
            }
        }
        // Order belongs to each project's own board. So a card only changes its column here.
        let over = ui.ctx().pointer_interact_pos().is_some_and(|p| rect.contains(p));
        if let Some(d) = dragged.as_ref().filter(|d| over && !list.iter().any(|(root, f)| *root == d.0 && f.item.key == d.1)) {
            ui.painter().rect_stroke(rect, 13.0, Stroke::new(2.0, look.accent), StrokeKind::Inside);
            if ui.input(|i| i.pointer.any_released()) {
                egui::DragAndDrop::clear_payload(ui.ctx());
                let Dragged(root, key) = (**d).clone();
                actions.push(Box::new(move |app, ctx| app.move_in(ctx, &root, &key, state)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_can_belong_to_several_people() {
        let item = |who: &str| Item { who: Some(who.into()).filter(|w: &String| !w.is_empty()), ..Default::default() };
        let me = ["Ana Reyes".to_owned(), "areyes".into()];
        assert!(is_among(&item("Bo Li, ana reyes"), &me) && is_among(&item("areyes"), &me));
        assert!(!is_among(&item("Ana"), &me) && !is_among(&item(""), &me));
    }
}
