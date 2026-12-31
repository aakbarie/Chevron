//! The page for Git, and the sheets that go with it.

use dataflow::Answer;
use eframe::egui::{
    Align, CursorIcon, Frame, Id, Key, Label, Layout, Margin, OpenUrl, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};

use crate::agent_view::lines;
use crate::app::{App, Dialog};
use crate::board_view::tick;
use crate::deploy_view::{Reaction, body, buttons, small};
use crate::explorer::name_of;
use crate::explorer_view::how_large;
use crate::git::{self, Changed, Commit, Look, Outgoing, State, Status};
use crate::memory_view::plural;
use crate::repo::{Details, in_short};
use crate::rooms_view;
use crate::theme::{self, Kind, Look as Colours, button, describe};
use crate::view::{self, Action, folder_name, quiet, row};

const ROW: f32 = 34.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let found = app.repo.look.clone();
    ScrollArea::vertical().id_salt(rooms_view::own(app, "git")).auto_shrink(false).show(ui, |ui| {
        let area = ui.available_rect_before_wrap();
        let side: f32 = if area.width() < 760.0 { 16.0 } else { 40.0 };
        let mut column = area.shrink2(vec2(side.min(area.width() / 2.0), 0.0));
        column.set_width(column.width().min(980.0));
        ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let status = if let Some(Ok(Look::Here(status))) = &found { Some(&**status) } else { None };
            heading(app, ui, look, status, &mut actions);
            news(app, ui, look, &mut actions);
            match &found {
                // A server can take a while to answer. Here it is there before anybody could read this.
                None => {
                    if let Some(host) = app.host() {
                        paragraph(ui, &format!("Asking Git on {host}…"), look.soft);
                    }
                }
                Some(Err(why)) => {
                    paragraph(ui, why, look.danger);
                    if app.host().is_some() {
                        ui.add_space(14.0);
                        if button(ui, "Try Again", Kind::Main).clicked() {
                            actions.push(Box::new(|app, ctx| app.look_at_git(ctx)));
                        }
                    }
                }
                Some(Ok(Look::Nothing)) => nothing(ui, look, &mut actions),
                Some(Ok(Look::Unsure { programs, mark })) => unsure(app, ui, look, programs, mark, &mut actions),
                Some(Ok(Look::Here(status))) => {
                    changes(app, ui, look, status, &mut actions);
                    history(app, ui, look, status, &mut actions);
                }
            }
            ui.add_space(40.0);
        });
    });
    for action in actions {
        action(app, &ctx);
    }
    if app.repo.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

fn paragraph(ui: &mut Ui, text: &str, colour: eframe::egui::Color32) -> eframe::egui::Response {
    ui.add(Label::new(RichText::new(text).font(theme::body(13.5)).color(colour)).wrap())
}

fn heading(app: &App, ui: &mut Ui, look: &Colours, status: Option<&Status>, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::hover());
    let mut right = row(ui, Rect::from_min_size(pos2(rect.left(), rect.top() + 22.0), vec2(rect.width(), 40.0)), Layout::right_to_left(Align::Center));
    right.spacing_mut().item_spacing.x = 8.0;
    if let Some(status) = status.filter(|s| s.born) {
        let free = app.repo.running.is_none() && !status.merging;
        right.add_enabled_ui(free, |ui| {
            if status.remote.is_none() {
                if button(ui, "Publish to GitHub…", Kind::Plain).clicked() {
                    actions.push(Box::new(|app, _| app.dialog = Some(Dialog::Publish { address: String::new(), trouble: None })));
                }
                return;
            }
            let count = |name: &str, n: usize| if n > 0 { format!("{name} {n}") } else { name.to_owned() };
            // A branch that is not on the server yet can go there without new commits.
            let ready = status.ahead > 0 || status.upstream.is_none() && status.branch.is_some();
            // As long as something can be committed, that comes first.
            let next = ready && status.files.is_empty();
            if ui.add_enabled_ui(ready, |ui| button(ui, &count("Push", status.ahead), if next { Kind::Main } else { Kind::Plain })).inner.clicked() {
                actions.push(Box::new(|app, ctx| app.push(ctx)));
            }
            if ui.add_enabled_ui(status.upstream.is_some(), |ui| button(ui, &count("Pull", status.behind), Kind::Plain)).inner.clicked() {
                actions.push(Box::new(|app, ctx| app.pull(ctx)));
            }
        });
        right.add_space(2.0);
        let menu = quiet(&mut right, look, "Branch");
        view::menu(&menu, |ui| {
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for name in status.branches.iter().take(60) {
                    let current = status.branch.as_ref() == Some(name);
                    if ui.selectable_label(current, name).clicked() && !current {
                        let name = name.clone();
                        actions.push(Box::new(move |app, ctx| app.switch_branch(ctx, name, false)));
                    }
                }
            });
            ui.separator();
            if ui.button("New Branch…").clicked() {
                actions.push(Box::new(|app, _| app.dialog = Some(Dialog::Branch(String::new()))));
            }
        });
    }
    let limit = right.min_rect().left() - rect.left() - 12.0;
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 40.0), "Git", theme::title(36.0), look.text, limit);
    let detail = status.map_or_else(|| folder_name(&app.repo.root).to_owned(), |s| in_short(s, app.host()));
    let end = theme::write(ui.painter(), pos2(rect.left(), rect.top() + 74.0), &detail, theme::body(13.0), look.soft, rect.width() - 150.0);
    let mut link = row(ui, Rect::from_min_size(pos2(end + 10.0, rect.top() + 62.0), vec2(140.0, 24.0)), Layout::left_to_right(Align::Center));
    let page = status.and_then(|s| s.page_for_request().map(|p| ("Open Pull Request", p)).or(s.repository.as_ref().map(|r| ("Open Page", r.page()))));
    if let Some((label, page)) = page
        && quiet(&mut link, look, label).on_hover_text(&page).clicked()
    {
        actions.push(Box::new(move |_, ctx| ctx.open_url(OpenUrl::new_tab(&page))));
    }
}

/// What Git is doing, or why it could not.
fn news(app: &App, ui: &mut Ui, look: &Colours, actions: &mut Vec<Action>) {
    if let Some((label, progress)) = &app.repo.running {
        let step = progress.step.lock().unwrap().clone();
        ui.ctx().request_repaint_after_secs(0.1);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        let mut right = row(ui, line, Layout::right_to_left(Align::Center));
        if quiet(&mut right, look, "Stop").clicked() {
            actions.push(Box::new(|app, _| app.stop_git()));
        }
        ui.painter().circle_filled(line.left_center() + vec2(4.0, 0.0), 3.5, look.accent);
        let text = if step.is_empty() { (*label).to_owned() } else { step };
        theme::write(ui.painter(), line.left_center() + vec2(16.0, 0.0), &text, theme::body(13.5), look.text, line.width() - 80.0);
        ui.add_space(8.0);
    }
    if let Some(trouble) = &app.repo.trouble {
        Frame::NONE.fill(look.side).corner_radius(11.0).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_width(ui.available_width());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if quiet(ui, look, "OK").clicked() {
                        actions.push(Box::new(|app, _| app.repo.trouble = None));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| _ = paragraph(ui, trouble, look.danger));
                });
            });
        });
        ui.add_space(14.0);
    }
}

fn nothing(ui: &mut Ui, look: &Colours, actions: &mut Vec<Action>) {
    ui.set_max_width(560.0);
    ui.add_space(10.0);
    ui.label(RichText::new("This project has no history yet").font(theme::prose(24.0)));
    ui.add_space(6.0);
    paragraph(ui, "Git remembers every version that you commit. You can go back to any of them, and share them on GitHub later. The history stays in the project's folder.", look.soft);
    ui.add_space(16.0);
    if button(ui, "Start a History", Kind::Main).clicked() {
        actions.push(Box::new(|app, ctx| app.begin_history(ctx)));
    }
}

fn unsure(app: &App, ui: &mut Ui, look: &Colours, programs: &[String], mark: &str, actions: &mut Vec<Action>) {
    ui.add_space(10.0);
    ui.label(RichText::new("This project starts programs of its own").font(theme::prose(24.0)));
    ui.add_space(6.0);
    let place = app.host().map_or("your computer".to_owned(), |h| h.to_owned());
    paragraph(ui, &format!("Its folder tells Git to run what is listed here, on {place} and in your name. That is fine if you or your team set it up. If you don't know where it comes from, leave it."), look.soft);
    ui.add_space(12.0);
    for program in programs.iter().take(20) {
        ui.add(Label::new(RichText::new(program).font(theme::code(12.5))).wrap());
        ui.add_space(4.0);
    }
    ui.add_space(12.0);
    if button(ui, "Use Git Here", Kind::Plain).clicked() {
        let mark = mark.to_owned();
        actions.push(Box::new(move |app, ctx| app.trust(ctx, mark)));
    }
}

// ---- What has changed

fn changes(app: &mut App, ui: &mut Ui, look: &Colours, status: &Status, actions: &mut Vec<Action>) {
    if status.merging {
        paragraph(ui, "You and someone else changed the same lines. Open each file marked Conflict, keep the lines that are right, remove the marks around them, and save. Then finish here.", look.text);
        ui.add_space(8.0);
        if button(ui, "Undo the Pull", Kind::Plain).clicked() {
            actions.push(Box::new(|app, ctx| app.leave_merge(ctx)));
        }
        ui.add_space(16.0);
    }
    if status.files.is_empty() && !status.merging {
        paragraph(ui, if status.born { "Everything is committed." } else { "There are no files yet." }, look.soft);
        ui.add_space(26.0);
        return;
    }
    if app.repo.who.is_some() {
        introduce(app, ui, look, actions);
        return;
    }
    let chosen = status.files.iter().filter(|f| app.is_ticked(f)).count();
    let hint = if status.merging { "What did you decide?" } else { "What changed, and why?" };
    let hint = RichText::new(hint).color(look.soft);
    let rows = app.repo.message.lines().count().clamp(1, 6);
    ui.add(TextEdit::multiline(&mut app.repo.message).id(Id::unique("commit message")).desired_rows(rows).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9)).desired_width(f32::INFINITY));
    ui.add_space(10.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let mut left = row(ui, line, Layout::left_to_right(Align::Center));
    let label = if status.merging { "Finish".to_owned() } else { format!("Commit {}", plural(chosen, "File")) };
    let ready = app.repo.running.is_none() && !app.repo.message.trim().is_empty() && (chosen > 0 || status.merging);
    if left.add_enabled_ui(ready, |ui| button(ui, &label, Kind::Main)).inner.clicked() {
        actions.push(Box::new(|app, ctx| app.commit(ctx)));
    }
    ui.add_space(12.0);
    for file in &status.files {
        change(app, ui, look, file, status.merging, actions);
    }
    ui.add_space(30.0);
}

fn change(app: &App, ui: &mut Ui, look: &Colours, file: &Changed, merging: bool, actions: &mut Vec<Action>) {
    let open = app.repo.open.as_ref().filter(|o| o.0 == file.name);
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let on = app.is_ticked(file);
    let name = name_of(&file.name);
    let mark = match file.state {
        State::New => "New",
        State::Changed => "",
        State::Deleted => "Deleted",
        State::Renamed => "Renamed",
        State::Conflict => "Conflict",
    };
    let note = match (file.answer, &file.warning) {
        (Answer::Never, Some(why)) if why.starts_with("holds") => Some(format!("Stays here, because it {why}")),
        (Answer::Never, _) => Some(format!("Stays on {}", app.host().unwrap_or("this computer"))),
        (_, Some(warning)) => Some(format!("Check {warning}")),
        (Answer::Ask, _) => Some("May hold data".into()),
        _ => None,
    };
    describe(&response, open.is_some(), &[Some(name), Some(mark).filter(|m| !m.is_empty()), note.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(", "));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(line.expand2(vec2(6.0, 0.0)), 8.0, look.hover);
    }
    if !merging {
        let place = Rect::from_center_size(line.left_center() + vec2(9.0, 0.0), vec2(24.0, ROW));
        let press = ui.interact(place, response.id.with("tick"), Sense::click());
        describe(&press, on, &format!("Include {name}"));
        if file.answer != Answer::Never {
            tick(ui, look, place.center(), on);
            if press.clicked() {
                let name = file.name.clone();
                actions.push(Box::new(move |app, _| _ = app.repo.ticks.insert(name, !on)));
            }
        }
    }
    let p = ui.painter();
    let y = line.center().y;
    let mut right = line.right() - 22.0;
    theme::disclosure(p, pos2(line.right() - 8.0, y), if open.is_some() { 1.0 } else { 0.0 }, look.soft);
    for (n, sign, colour) in [(file.removed, "−", look.danger), (file.added, "+", look.code.string)] {
        if n > 0 {
            let text = theme::set(p, &format!("{sign}{n}"), theme::body(12.5), colour, 80.0);
            right -= text.size().x;
            p.galley(pos2(right, y - text.size().y / 2.0), text, colour);
            right -= 10.0;
        }
    }
    let faint = file.state == State::Deleted || file.answer == Answer::Never;
    let left = line.left() + if merging { 0.0 } else { 28.0 };
    let mut x = theme::write(p, pos2(left, y), name, theme::strong(13.5), if faint { look.soft } else { look.text }, right - left);
    let folder = file.name[..file.name.len() - name.len()].trim_end_matches('/').replace('/', " › ");
    let marked = if file.state == State::Conflict { look.danger } else { look.soft };
    for (text, colour) in [(folder.as_str(), look.soft), (mark, marked), (note.as_deref().unwrap_or_default(), look.text)] {
        if !text.is_empty() {
            x = theme::write(p, pos2(x + 10.0, y), text, theme::body(12.5), colour, (right - x - 10.0).max(0.0));
        }
    }
    if response.clicked() {
        toggle(open.is_some(), &file.name, actions);
    }
    if let Some((_, details)) = open {
        show(app, ui, look, &file.name, details.as_ref());
    }
}

fn toggle(open: bool, what: &str, actions: &mut Vec<Action>) {
    let what = what.to_owned();
    actions.push(Box::new(move |app, ctx| {
        app.repo.open = None;
        if !open {
            app.open_details(ctx, &what);
        }
    }));
}

fn show(app: &App, ui: &mut Ui, look: &Colours, what: &str, details: Option<&Details>) {
    ui.add_space(4.0);
    match details {
        Some(Details::Lines(list)) if list.is_empty() => _ = paragraph(ui, "Only the ends of the lines are different.", look.soft),
        Some(Details::Lines(list)) => lines(ui, look, what, list, app.settings.font_size, false),
        Some(Details::Text(text)) => _ = ui.add(Label::new(RichText::new(text).font(theme::code(12.5)).color(look.soft)).wrap()),
        None => {}
    }
    ui.add_space(16.0);
}

fn introduce(app: &mut App, ui: &mut Ui, look: &Colours, actions: &mut Vec<Action>) {
    let place = app.host().map_or("on this computer".to_owned(), |h| format!("of your account on {h}"));
    let Some((name, email)) = &mut app.repo.who else { return };
    ui.scope(|ui| {
        ui.set_max_width(480.0);
        ui.label(RichText::new("Who are these commits from?").font(theme::prose(24.0)));
        ui.add_space(6.0);
        paragraph(ui, &format!("Git writes your name and e-mail address into each commit, and everyone who gets the project can see them. It remembers them for all projects {place}."), look.soft);
        ui.add_space(12.0);
        for (text, hint) in [(&mut *name, "Your name"), (&mut *email, "The e-mail address of your GitHub account")] {
            ui.add(TextEdit::singleline(text).hint_text(RichText::new(hint).color(look.soft)).font(theme::body(15.0)).margin(Margin::symmetric(12, 9)).desired_width(f32::INFINITY));
            ui.add_space(8.0);
        }
        ui.add_space(6.0);
        let ready = !name.trim().is_empty() && email.contains('@') && app.repo.running.is_none();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if ui.add_enabled_ui(ready, |ui| button(ui, "Continue", Kind::Main)).inner.clicked() {
                actions.push(Box::new(|app, ctx| app.introduce(ctx)));
            }
            if button(ui, "Cancel", Kind::Plain).clicked() {
                actions.push(Box::new(|app, _| app.repo.who = None));
            }
        });
    });
}

// ---- What was committed

fn history(app: &App, ui: &mut Ui, look: &Colours, status: &Status, actions: &mut Vec<Action>) {
    if status.commits.is_empty() {
        return;
    }
    ui.label(RichText::new("History").font(theme::prose(24.0)));
    ui.add_space(8.0);
    for commit in &status.commits {
        entry(app, ui, look, status, commit, actions);
    }
}

fn entry(app: &App, ui: &mut Ui, look: &Colours, status: &Status, commit: &Commit, actions: &mut Vec<Action>) {
    let open = app.repo.open.as_ref().filter(|o| o.0 == commit.id);
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let only_here = commit.fresh && status.remote.is_some();
    let about = format!("{}  ·  {}", commit.who, commit.when);
    describe(&response, open.is_some(), &format!("{}, {}{}", commit.title, commit.who, if only_here { ", not pushed yet" } else { "" }));
    let p = ui.painter();
    if response.hovered() || response.has_focus() {
        p.rect_filled(line.expand2(vec2(6.0, 0.0)), 8.0, look.hover);
    }
    let y = line.center().y;
    let text = theme::set(p, &about, theme::body(12.5), look.soft, line.width() * 0.45);
    let right = line.right() - 22.0 - text.size().x;
    p.galley(pos2(right, y - text.size().y / 2.0), text, look.soft);
    theme::disclosure(p, pos2(line.right() - 8.0, y), if open.is_some() { 1.0 } else { 0.0 }, look.soft);
    // What is only here has a dot in front, as long as there is a place to push it to.
    if only_here {
        p.circle_filled(pos2(line.left() + 3.5, y), 3.0, look.accent);
    }
    let left = line.left() + if status.remote.is_some() { 16.0 } else { 0.0 };
    theme::write(p, pos2(left, y), &commit.title, theme::body(13.5), look.text, right - left - 14.0);
    if response.clicked() {
        toggle(open.is_some(), &commit.id, actions);
    }
    if let Some((_, details)) = open {
        show(app, ui, look, &commit.id, details.as_ref());
    }
}

// ---- Sheets

/// A project on its way to this computer.
pub fn copying(app: &App, ui: &mut Ui, look: &Colours) -> Reaction {
    let Some(copying) = &app.repo.copying else { return Reaction::Close };
    let step = copying.progress.step.lock().unwrap().clone();
    ui.ctx().request_repaint_after_secs(0.1);
    ui.label(RichText::new(format!("Getting {}", copying.from.name())).font(theme::strong(17.0)));
    ui.add_space(2.0);
    ui.label(RichText::new(copying.from.place()).color(look.soft));
    ui.add_space(18.0);
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
    let part = step.split(": ").nth(1).and_then(|n| n.trim_end_matches('%').parse::<f32>().ok()).unwrap_or(0.0) / 100.0;
    let text = if step.is_empty() { "Connecting…" } else { &step };
    response.widget_info(|| WidgetInfo::labeled(eframe::egui::Role::Label, true, text));
    ui.painter().rect_filled(line, 1.5, look.line);
    ui.painter().rect_filled(Rect::from_min_size(line.min, vec2(line.width() * part.min(1.0), 3.0)), 1.5, look.accent);
    ui.add_space(8.0);
    small(ui, text, look.soft);
    ui.add_space(4.0);
    small(ui, if copying.from.is_over_ssh() { "Git uses the SSH key of this computer." } else { "If you have to sign in, Git opens a window of its own." }, look.soft);
    let stop: Action = Box::new(|app, _| {
        app.stop_git();
        app.dialog = Some(Dialog::Copying);
    });
    buttons(ui, None, "Hide", vec![("Stop", Kind::Plain, stop)])
}

/// Some of what would be pushed needs a yes.
pub fn sending(app: &App, ui: &mut Ui, look: &Colours, outgoing: &Outgoing) -> Reaction {
    let place = app.status().map_or(String::new(), |s| s.to().name);
    ui.label(RichText::new("Look at this before you push").font(theme::strong(17.0)));
    ui.add_space(2.0);
    let size: u64 = outgoing.files.iter().map(|f| f.1).sum();
    ui.add(Label::new(RichText::new(format!("{} with {} ({}) would go to {place}. Everyone who may see it there gets every version of these files, also after you delete them.", plural(outgoing.commits, "commit"), plural(outgoing.files.len(), "file"), how_large(size))).color(look.soft)).wrap());
    body(ui, |ui| {
        for (title, list) in [("May hold data", &outgoing.data), ("Check these lines", &outgoing.warnings)] {
            if list.is_empty() {
                continue;
            }
            ui.add_space(14.0);
            ui.label(RichText::new(title).font(theme::strong(13.5)));
            ui.add_space(4.0);
            for line in list.iter().take(100) {
                ui.add(Label::new(RichText::new(line).font(theme::code(12.5))).wrap());
                ui.add_space(3.0);
            }
            if list.len() > 100 {
                small(ui, &format!("and {} more", list.len() - 100), look.soft);
            }
        }
    });
    let chosen = outgoing.clone();
    let go: Action = Box::new(move |app, ctx| app.send_commits(ctx, &chosen, true));
    buttons(ui, None, "Don't Push", vec![("Push Anyway", Kind::Danger, go)])
}

pub fn publish(app: &App, ui: &mut Ui, look: &Colours, address: &mut String, trouble: Option<&str>) -> Reaction {
    ui.label(RichText::new("Publish to GitHub").font(theme::strong(17.0)));
    ui.add_space(2.0);
    ui.add(Label::new(RichText::new("Make an empty repository there first, without a README. Then paste its address here.").color(look.soft)).wrap());
    ui.add_space(12.0);
    let page = git::page_for_new(&app.usual_host(), folder_name(&app.repo.root), "");
    if button(ui, "New Repository in Browser…", Kind::Plain).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(&page).clicked() {
        ui.ctx().open_url(OpenUrl::new_tab(&page));
    }
    ui.add_space(14.0);
    let hint = RichText::new(format!("{}/team/project", app.usual_host())).color(look.soft);
    let input = ui.add(TextEdit::singleline(address).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9)).desired_width(f32::INFINITY));
    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if !enter && ui.memory(|m| m.focused().is_none()) {
        input.request_focus();
    }
    if let Some(trouble) = trouble {
        ui.add_space(8.0);
        paragraph(ui, trouble, look.danger);
    }
    let typed = address.clone();
    let ready = !typed.trim().is_empty();
    let go: Action = Box::new(move |app, ctx| app.publish(ctx, typed));
    if enter && ready {
        return Reaction::Do(go);
    }
    buttons(ui, Some(("Publish", ready, go)), "Cancel", vec![])
}
