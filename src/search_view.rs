//! The page that searches every file, and the switches that a search has.

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Align, Align2, Color32, Frame, Id, Key, Layout, Modifiers, Rect, RichText, Role, ScrollArea, Sense, Stroke, TextEdit, Ui, WidgetInfo, pos2, vec2};

use crate::app::App;
use crate::board_view::{segments, tick};
use crate::document::file_name;
use crate::memory_view::plural;
use crate::rooms_view;
use crate::search::{Home, InFile, Line, Query};
use crate::theme::{self, Icon, Kind, Look, button, describe};
use crate::view::{Action, quiet, row};

const PROJECT: f32 = 52.0;
const FILE: f32 = 40.0;
const LINE: f32 = 26.0;

/// Small switches beside a query. Returns whether one was pressed.
pub fn switches(ui: &mut Ui, look: &Look, query: &mut Query) -> bool {
    let mut any = false;
    // From right to left, like the row they are in.
    for (text, label, on) in [(".*", "Use a Pattern (Regular Expression)", &mut query.pattern), ("ab|", "Whole Words Only", &mut query.words), ("Aa", "Match Large and Small Letters", &mut query.case)] {
        let (rect, response) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
        describe(&response, *on, label);
        let p = ui.painter();
        let fill = if *on { look.accent } else if response.hovered() || response.has_focus() { look.fill } else { Color32::TRANSPARENT };
        p.rect_filled(rect.shrink2(vec2(1.0, 1.0)), 7.0, fill);
        p.text(rect.center(), Align2::CENTER_CENTER, text, theme::strong(12.0), if *on { look.on_accent } else { look.soft });
        if response.on_hover_text(label).clicked() {
            *on ^= true;
            any = true;
        }
    }
    any
}

/// One thing in the list, so that only what is visible has to be drawn.
enum Entry<'a> {
    /// A project, and whether another one has the same name.
    Project(&'a Home, bool),
    File(&'a InFile),
    Line(&'a InFile, &'a Line),
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    app.follow_search(&ctx);
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let area = ui.available_rect_before_wrap();
    let side = if area.width() < 760.0 { 16.0 } else { 30.0 };
    let column = area.shrink2(vec2(f32::min(side, area.width() / 2.0), 0.0));
    let mut page = ui.new_child(eframe::egui::UiBuilder::new().max_rect(column).layout(Layout::top_down(Align::Min)));
    page.spacing_mut().item_spacing.y = 0.0;
    let ui = &mut page;
    top(app, ui, look, &mut actions);
    list(app, ui, look, &mut actions);
    for action in actions {
        action(app, &ctx);
    }
    if app.search.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

fn top(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), Sense::hover());
    let mut end = rect.right();
    if app.workspace.is_some() && app.can_search_everywhere() && rect.width() > 380.0 {
        let place = Rect::from_min_size(pos2(rect.right() - 230.0, rect.top() + 24.0), vec2(230.0, 32.0));
        let names = [("This Project", "Search this project".to_owned()), ("All Projects", "Search all projects".to_owned())];
        if let Some(i) = segments(ui, look, place, &names, usize::from(app.search.everywhere)) {
            app.search_in(i == 1);
            app.search.focus = true;
        }
        end = place.left() - 12.0;
    }
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 40.0), "Search", theme::title(36.0), look.text, end - rect.left());

    let projects = if app.search.everywhere { app.searched_projects().len() } else { 0 };
    let search = &mut app.search;
    let id = Id::unique("search box");
    let field = |ui: &mut Ui, id: Id, text: &mut String, hint: &str, switches: &mut dyn FnMut(&mut Ui)| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(720.0), 40.0), Sense::hover());
        ui.painter().rect_filled(rect, 11.0, look.side);
        let mut right = row(ui, rect.shrink2(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
        right.spacing_mut().item_spacing.x = 0.0;
        switches(&mut right);
        let place = Rect::from_min_max(pos2(rect.left() + 34.0, rect.top()), pos2((right.min_rect().left() - 6.0).max(rect.left() + 34.0), rect.bottom()));
        let mut left = row(ui, place, Layout::left_to_right(Align::Center));
        let input = TextEdit::singleline(text).id(id).hint_text(RichText::new(hint).color(look.soft)).frame(Frame::NONE).desired_width(f32::INFINITY);
        let response = left.add(input.align(Align2::LEFT_CENTER));
        (rect, response)
    };
    let query = &mut search.query;
    let mut text = std::mem::take(&mut query.text);
    let hint = if search.everywhere { "Find in the files of all projects" } else { "Find in all files of this project" };
    let (place, response) = field(ui, id, &mut text, hint, &mut |ui| _ = switches(ui, look, query));
    query.text = text;
    theme::draw_icon(ui.painter(), place.left_center() + vec2(18.0, 0.0), Icon::Search, look.soft);
    if std::mem::take(&mut search.focus) {
        response.request_focus();
        let mut state = eframe::egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(eframe::egui::text::CCursorRange::select_all_str(&search.query.text)));
        state.store(ui.ctx(), id);
    }
    ui.add_space(6.0);
    if search.replacing {
        let (place, _) = field(ui, Id::unique("replace box"), &mut search.with, if search.query.pattern { "Replace with. $1 is the first group" } else { "Replace with" }, &mut |_| {});
        theme::draw_icon(ui.painter(), place.left_center() + vec2(18.0, 0.0), Icon::Forward, look.soft);
        ui.add_space(6.0);
    }

    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let mut right = row(ui, line, Layout::right_to_left(Align::Center));
    let (files, places) = app.to_replace();
    if app.search.replacing {
        let ready = places > 0 && !app.search_is_busy() && !app.search.limited;
        let label = format!("Replace {}", plural(places, "Place"));
        if right.add_enabled_ui(ready, |ui| button(ui, &label, Kind::Main)).inner.clicked() {
            actions.push(Box::new(|app, ctx| app.replace_everywhere(ctx)));
        }
    } else if !app.search.everywhere && !app.search.found.is_empty() && button(&mut right, "Replace…", Kind::Plain).clicked() {
        actions.push(Box::new(|app, _| app.search.replacing = true));
    }
    if !app.search.everywhere && !app.search.before.is_empty() && button(&mut right, "Undo", Kind::Plain).on_hover_text("Bring back the files as they were before").clicked() {
        actions.push(Box::new(|app, ctx| app.take_back_replacement(ctx)));
    }
    let search = &app.search;
    let all: usize = search.found.iter().map(|f| f.count).sum();
    let (text, colour) = match &search.trouble {
        Some(trouble) => (trouble.clone(), look.danger),
        None if search.everywhere && projects == 0 => ("There are no projects yet.".into(), look.soft),
        None if search.query.text.is_empty() && search.everywhere => (format!("Looks in {}. Leaves out what .gitignore lists, and files over 5 MB.", plural(projects, "project")), look.soft),
        None if search.query.text.is_empty() => ("Leaves out what .gitignore lists, and files over 5 MB.".into(), look.soft),
        None if search.answered.as_ref() != Some(&search.query) => ("Searching…".into(), look.soft),
        None if all == 0 => ("Nothing found.".into(), look.soft),
        None if search.limited => ("More than 5,000 places. Look for something longer.".into(), look.soft),
        None if search.uses => (format!("{} of this name in {}", plural(all, "use"), plural(search.found.len(), "file")), look.soft),
        None if search.replacing && files < search.found.len() => (format!("{} in {} of {}", plural(places, "place"), files, plural(search.found.len(), "file")), look.soft),
        None if search.everywhere => {
            let with = search.found.chunk_by(|a, b| a.home == b.home).count();
            (format!("{} in {} of {}", plural(all, "place"), plural(search.found.len(), "file"), plural(with, "project")), look.soft)
        }
        None => (format!("{} in {}", plural(all, "place"), plural(search.found.len(), "file")), look.soft),
    };
    let limit = right.min_rect().left() - line.left() - 12.0;
    let mut left = row(ui, line.with_max_x(line.left() + limit.max(0.0)), Layout::left_to_right(Align::Center));
    left.add(eframe::egui::Label::new(RichText::new(text).color(colour).font(theme::body(13.0))).truncate());
}

fn list(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let search = &app.search;
    let mut entries: Vec<(f32, Entry<'_>)> = Vec::new();
    let mut y = 0.0;
    let homes: Vec<&Home> = search.found.chunk_by(|a, b| a.home == b.home).filter_map(|files| files[0].home.as_deref()).collect();
    let mut last = None;
    for file in &search.found {
        if let Some(home) = file.home.as_deref().filter(|h| last != Some(*h)) {
            let twin = homes.iter().any(|h| h.name == home.name && *h != home);
            entries.push((y, Entry::Project(home, twin)));
            y += PROJECT;
            last = Some(home);
        }
        entries.push((y, Entry::File(file)));
        y += FILE;
        if !search.closed.contains(&file.key()) {
            for line in &file.lines {
                entries.push((y, Entry::Line(file, line)));
                y += LINE;
            }
        }
    }
    ScrollArea::vertical().id_salt(rooms_view::own(app, "search results")).auto_shrink(false).show_viewport(ui, |ui, view| {
        ui.set_height(y + 24.0);
        let origin = ui.max_rect().min;
        let width = ui.available_width();
        let from = entries.partition_point(|(top, _)| *top + PROJECT < view.top());
        for (top, entry) in entries[from..].iter().take_while(|(top, _)| *top < view.bottom()) {
            let at = |height| Rect::from_min_size(origin + vec2(0.0, *top), vec2(width, height));
            match entry {
                Entry::Project(home, twin) => project_row(ui, look, at(PROJECT), home, *twin),
                Entry::File(file) => file_row(app, ui, look, at(FILE), file, actions),
                Entry::Line(file, line) => line_row(app, ui, look, at(LINE), file, line, actions),
            }
        }
    });
}

/// The name of a project over what it has. Where it is only matters if there are two with this name.
fn project_row(ui: &mut Ui, look: &Look, rect: Rect, home: &Home, twin: bool) {
    let place = pos2(rect.left(), rect.bottom() - 17.0);
    let response = ui.interact(rect, Id::unique(("search project", &home.root)), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("Project {}", home.name)));
    let end = theme::write(ui.painter(), place, &home.name, theme::strong(17.0), look.text, rect.width());
    if twin {
        theme::write(ui.painter(), pos2(end + 10.0, place.y + 1.0), &home.root, theme::body(12.5), look.soft, (rect.right() - end - 10.0).max(0.0));
    }
    response.on_hover_text(&home.root);
}

fn file_row(app: &App, ui: &mut Ui, look: &Look, rect: Rect, file: &InFile, actions: &mut Vec<Action>) {
    let key = file.key();
    let open = !app.search.closed.contains(&key);
    let response = ui.interact(rect, Id::unique(("search file", &key)), Sense::click());
    describe(&response, open, &format!("{}, {}", file.name, plural(file.count, "place")));
    let p = ui.painter().clone();
    if response.hovered() || response.has_focus() {
        p.rect_filled(rect.expand2(vec2(8.0, 0.0)).shrink2(vec2(0.0, 3.0)), 9.0, look.hover);
    }
    theme::disclosure(&p, pos2(rect.left() + 4.0, rect.center().y), if open { 1.0 } else { 0.0 }, look.soft);
    let mut right = rect.right();
    if app.search.replacing {
        let spared = app.search.spared.contains(&file.name);
        let place = Rect::from_center_size(pos2(right - 12.0, rect.center().y), vec2(28.0, 28.0));
        let box_ = ui.interact(place, Id::unique(("search tick", &file.name)), Sense::click());
        describe(&box_, !spared, &format!("Replace in {}", file.name));
        tick(ui, look, place.center(), !spared);
        if box_.clicked() {
            let name = file.name.clone();
            actions.push(Box::new(move |app, _| {
                if !app.search.spared.remove(&name) {
                    app.search.spared.insert(name);
                }
            }));
        }
        right -= 34.0;
    }
    let count = theme::set(&p, &file.count.to_string(), theme::body(12.5), look.soft, 60.0);
    right -= count.size().x;
    p.galley(pos2(right, rect.center().y - count.size().y / 2.0), count, look.soft);
    let name = file_name(&file.name);
    let left = rect.left() + 16.0;
    let end = theme::write(&p, pos2(left, rect.center().y), name, theme::strong(13.5), look.text, right - left - 12.0);
    let folder = file.name[..file.name.len() - name.len()].trim_end_matches('/').replace('/', " › ");
    theme::write(&p, pos2(end + 10.0, rect.center().y), &folder, theme::body(12.5), look.soft, (right - end - 22.0).max(0.0));
    if response.clicked() {
        actions.push(Box::new(move |app, _| {
            if !app.search.closed.remove(&key) {
                app.search.closed.insert(key);
            }
        }));
    }
}

fn line_row(app: &App, ui: &mut Ui, look: &Look, rect: Rect, file: &InFile, line: &Line, actions: &mut Vec<Action>) {
    let response = ui.interact(rect, Id::unique(("search line", file.key(), line.line)), Sense::click());
    describe(&response, false, &format!("Line {}: {}", line.line + 1, line.text));
    let p = ui.painter();
    if response.hovered() || response.has_focus() {
        p.rect_filled(rect.expand2(vec2(8.0, 0.0)), 7.0, look.hover);
    }
    p.text(pos2(rect.left() + 52.0, rect.center().y), Align2::RIGHT_CENTER, line.line + 1, theme::code(11.5), look.faint);
    let spared = app.search.replacing && app.search.spared.contains(&file.name);
    let with = app.search.replacing.then_some(&app.search.with).filter(|_| !spared && !app.search.query.pattern);
    let mut job = LayoutJob::default();
    let plain = |colour| TextFormat::simple(theme::code(12.5), colour);
    let mut from = 0;
    for mark in &line.marks {
        job.append(&line.text[from..mark.start], 0.0, plain(look.soft));
        let mut old = plain(look.text);
        old.background = if with.is_some() { look.removed } else { look.hit };
        if with.is_some() {
            old.strikethrough = Stroke::new(1.0, look.soft);
        }
        job.append(&line.text[mark.clone()], 0.0, old);
        if let Some(with) = with {
            job.append(with, 0.0, TextFormat { background: look.added, ..plain(look.text) });
        }
        from = mark.end;
    }
    job.append(&line.text[from..], 0.0, plain(look.soft));
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width((rect.right() - rect.left() - 72.0).max(0.0));
    let galley = p.layout_job(job);
    p.galley(pos2(rect.left() + 66.0, rect.center().y - galley.size().y / 2.0), galley, look.soft);
    if response.clicked() {
        let (elsewhere, key, line, cols) = (file.home.is_some(), file.key(), line.line, line.cols.clone());
        actions.push(Box::new(move |app, ctx| {
            if elsewhere {
                app.open_there(ctx, crate::machine::Machine::Local, key, line, cols);
            } else if let Some(path) = app.workspace.as_ref().map(|w| w.machine.join(&w.root, &key)) {
                app.open_to(ctx, path, line, cols);
            }
        }));
    }
}

/// The bar over the page that finds and replaces in one file.
pub fn bar(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut step = None;
    let mut replace = None;
    let mut close = false;
    let Some(find) = &mut app.find else { return };
    let rows = if find.with.is_some() { 2.0 } else { 1.0 };
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0 + rows * 36.0), Sense::hover());
    let width = 520.0f32.min(bar.width() - 24.0).max(0.0);
    let capsule = Rect::from_min_size(pos2(bar.right() - 12.0 - width, bar.top() + 2.0), vec2(width, rows * 36.0));
    ui.painter().rect_filled(capsule, 11.0, look.side);
    let (first, second) = capsule.split_top_bottom_at_y(capsule.top() + 36.0);
    theme::draw_icon(ui.painter(), first.left_center() + vec2(18.0, 0.0), Icon::Search, look.soft);
    let id = Id::unique("find box");
    let with_id = Id::unique("find replacement box");
    if ui.memory(|m| m.has_focus(id)) {
        // Read these before the text box does, so that it keeps the keyboard.
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                step = Some(false);
            } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                step = Some(true);
            }
        });
    }
    if ui.memory(|m| m.has_focus(with_id)) {
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                replace = Some(true);
            } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                replace = Some(false);
            }
        });
    }
    let mut right = row(ui, first.shrink2(vec2(5.0, 0.0)), Layout::right_to_left(Align::Center));
    right.spacing_mut().item_spacing.x = 0.0;
    close |= theme::icon_button(&mut right, Icon::Close, "Close Find").clicked();
    if theme::icon_button(&mut right, Icon::Down, "Find Next").on_hover_text(crate::view::tip(crate::app::Command::FindNext)).clicked() {
        step = Some(true);
    }
    if theme::icon_button(&mut right, Icon::Up, "Find Previous").on_hover_text(crate::view::tip(crate::app::Command::FindPrevious)).clicked() {
        step = Some(false);
    }
    switches(&mut right, look, &mut find.query);
    right.add_space(6.0);
    let (text, colour) = match (find.hits.len(), find.current) {
        _ if find.query.text.is_empty() => (String::new(), look.soft),
        _ if find.trouble.is_some() => ("Not a pattern".into(), look.danger),
        (0, _) => ("No results".into(), look.danger),
        (1, None) => ("1 result".into(), look.soft),
        (n, None) => (format!("{n} results"), look.soft),
        (n, Some(i)) => (format!("{} of {n}", i + 1), look.soft),
    };
    let count = right.label(RichText::new(text).color(colour).font(theme::body(12.5)));
    if let Some(trouble) = &find.trouble {
        count.on_hover_text(trouble);
    }

    let place = |line: Rect, end: f32| Rect::from_min_max(pos2(line.left() + 32.0, line.top()), pos2((end - 8.0).max(line.left() + 32.0), line.bottom()));
    let mut left = row(ui, place(first, right.min_rect().left()), Layout::left_to_right(Align::Center));
    let hint = RichText::new("Find in this file").color(look.soft);
    let input = TextEdit::singleline(&mut find.query.text).id(id).hint_text(hint).frame(Frame::NONE).desired_width(f32::INFINITY);
    let response = left.add(input.align(Align2::LEFT_CENTER));
    // egui takes the keyboard away on Escape before we get to see it.
    let escaped = |r: &eframe::egui::Response| r.lost_focus() && r.ctx.input(|i| i.key_pressed(Key::Escape));
    close |= escaped(&response);
    if let Some(with) = &mut find.with {
        let mut right = row(ui, second.shrink2(vec2(8.0, 0.0)), Layout::right_to_left(Align::Center));
        for (label, all) in [("Replace All", true), ("Replace", false)] {
            if quiet(&mut right, look, label).clicked() {
                replace = Some(all);
            }
        }
        theme::draw_icon(ui.painter(), second.left_center() + vec2(18.0, 0.0), Icon::Forward, look.soft);
        let mut left = row(ui, place(second, right.min_rect().left()), Layout::left_to_right(Align::Center));
        let input = TextEdit::singleline(with).id(with_id).hint_text(RichText::new("Replace with").color(look.soft)).frame(Frame::NONE).desired_width(f32::INFINITY);
        close |= escaped(&left.add(input.align(Align2::LEFT_CENTER)));
    }
    if std::mem::take(&mut find.focus) {
        response.request_focus();
        let mut state = eframe::egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(eframe::egui::text::CCursorRange::select_all_str(&find.query.text)));
        state.store(ui.ctx(), id);
    }
    if let Some(forward) = step {
        app.find_step(forward);
    }
    if let Some(all) = replace {
        app.replace(&ctx, all);
    }
    if close {
        app.find = None;
        if let Some(id) = app.active {
            app.activate(id);
        }
    }
}
