//! How the explorer looks: as a page, and as a sheet that asks for a file or folder.

use chrono::{DateTime, Datelike, Local};
use eframe::egui::{
    self, Align, Align2, Color32, Context, Event, EventFilter, Frame, Id, Key, Layout, Modal, Modifiers, Rect, RichText,
    ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2,
};

use crate::app::{App, Pick};
use crate::explorer::{Explorer, Order, Preview, Which, Work, name_of};
use crate::folder::Folder;
use crate::machine::Machine;
use crate::memory::same_path;
use crate::memory_view::plural;
use crate::places::{self, BIN, Place, has_bin};
use crate::document::ending;
use crate::markdown::Taste;
use crate::reader_view::{self, Click, Set};
use crate::theme::{self, Icon, Kind, Look, button, describe, icon_button};
use crate::view::{Action, context_menu, folder_name, menu, quiet, quiet_within, row};

const ROW: f32 = 30.0;
const PLACES: f32 = 164.0;
const HERE: &str = "This Computer";

/// Files on their way to another folder.
struct Dragged(Vec<String>);

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    app.update_preview(&ctx);
    // Escape does one thing at a time.
    let renaming = app.explorer.renaming.is_some();
    let area = ui.max_rect();
    let side = if area.width() > 620.0 { 32.0 } else { 16.0 };
    let area = area.shrink2(vec2(side, 0.0));
    let (head, rest) = area.split_top_bottom_at_y(area.top() + 104.0f32.min(area.height()));
    let (list, foot) = rest.split_top_bottom_at_y((rest.bottom() - 44.0).max(rest.top()));

    // The title, and what can be done with this folder.
    let line = Rect::from_min_size(head.min + vec2(0.0, 24.0), vec2(head.width(), 44.0));
    let mut right = row(ui, line, Layout::right_to_left(Align::Center));
    let more = icon_button(&mut right, Icon::More, "More for This Folder");
    menu(&more, |ui| {
        ui.set_min_width(200.0);
        folder_menu(app, ui, &mut actions);
    });
    let add = icon_button(&mut right, Icon::Add, "Add to This Folder");
    menu(&add, |ui| new_menu(app, ui, &mut actions));
    filter(app, &mut right, look, Which::Page, (area.width() * 0.3).clamp(90.0, 210.0));
    steps(app, &mut right, Which::Page, &mut actions);
    let width = right.min_rect().left() - line.left() - 16.0;
    theme::write(ui.painter(), pos2(line.left(), head.top() + 46.0), title(&app.explorer), theme::title(38.0), look.text, width);
    let crumbs = Rect::from_min_max(pos2(head.left() - 7.0, head.top() + 70.0), pos2(head.right(), head.top() + 94.0));
    way(app, ui, look, Which::Page, crumbs, &mut actions);

    browser(app, ui, look, Which::Page, list, &mut actions);
    status(app, ui, look, foot, &mut actions);
    for action in actions {
        action(app, &ctx);
    }
    if app.exploring && app.palette.is_none() && app.dialog.is_none() && app.picker.is_none() && !renaming && ctx.input(|i| i.key_pressed(Key::Escape)) {
        if !app.explorer.filter.is_empty() {
            clear_filter(app, &ctx, Which::Page);
        } else if app.explorer.previewing {
            app.explorer.previewing = false;
        } else {
            app.back();
        }
    }
}

/// The name of the folder on show. The top of a server is the server.
fn title(e: &Explorer) -> &str {
    match e.folder.as_str() {
        "~" => "Home",
        "/" => e.machine.host().unwrap_or("/"),
        folder => folder_name(folder),
    }
}

/// Asks for a file or folder, on top of everything else.
pub fn sheet(app: &mut App, ctx: &Context) {
    if app.picker.is_none() {
        return;
    }
    let look = theme::look(ctx);
    let mut actions: Vec<Action> = Vec::new();
    let screen = ctx.content_rect().size();
    let size = vec2((screen.x - 56.0).min(820.0), (screen.y - 56.0).min(580.0)).max(vec2(120.0, 80.0));
    let shadow = ctx.global_style().visuals.window_shadow;
    let frame = Frame::NONE.fill(look.card).stroke(Stroke::new(1.0, look.line)).corner_radius(16.0).shadow(shadow);
    let dimmed = Color32::from_black_alpha(if ctx.theme() == egui::Theme::Dark { 130 } else { 60 });
    let mut cancel = false;
    let renaming = app.picker.as_ref().is_some_and(|p| p.explorer.renaming.is_some());
    let response = Modal::new(Id::unique("picker")).frame(frame).backdrop_color(dimmed).show(ctx, |ui| {
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let area = area.shrink2(vec2(22.0, 0.0));
        let (head, rest) = area.split_top_bottom_at_y(area.top() + 78.0f32.min(area.height()));
        let (list, foot) = rest.split_top_bottom_at_y((rest.bottom() - 62.0).max(rest.top()));
        let Some(pick) = app.picker.as_ref().map(|p| p.pick) else { return };

        let line = Rect::from_min_size(head.min + vec2(0.0, 10.0), vec2(head.width(), 40.0));
        let mut right = row(ui, line, Layout::right_to_left(Align::Center));
        filter(app, &mut right, look, Which::Sheet, (area.width() * 0.28).clamp(80.0, 180.0));
        steps(app, &mut right, Which::Sheet, &mut actions);
        let width = right.min_rect().left() - line.left() - 12.0;
        theme::write(ui.painter(), line.left_center(), &pick.title(), theme::strong(17.0), look.text, width);
        let crumbs = Rect::from_min_max(pos2(head.left() - 7.0, head.top() + 50.0), pos2(head.right(), head.top() + 74.0));
        way(app, ui, look, Which::Sheet, crumbs, &mut actions);
        browser(app, ui, look, Which::Sheet, list, &mut actions);

        // The answer.
        let foot = foot.shrink2(vec2(0.0, 12.0));
        let mut right = row(ui, foot, Layout::right_to_left(Align::Center));
        right.spacing_mut().item_spacing.x = 10.0;
        let replace = app.would_replace();
        let (label, kind) = match pick {
            _ if pick.names_a_file() && replace => ("Replace", Kind::Danger),
            _ if pick.names_a_file() => ("Save", Kind::Main),
            Pick::File | Pick::Folder => ("Open", Kind::Main),
            Pick::Download => ("Download", Kind::Main),
            _ => ("Choose", Kind::Main),
        };
        let ready = app.picked();
        if right.add_enabled_ui(ready.is_some(), |ui| button(ui, label, kind)).inner.clicked() {
            actions.push(Box::new(|app, ctx| app.finish_picking(ctx)));
        }
        cancel = button(&mut right, "Cancel", Kind::Plain).clicked();
        if pick.names_a_file() || pick.wants_folder() {
            let new = button(&mut right, "New Folder", Kind::Plain);
            if new.clicked() {
                actions.push(Box::new(|app, ctx| new_folder(app, ctx, Which::Sheet)));
            }
        }
        let left = Rect::from_min_max(foot.min, pos2(right.min_rect().left() - 14.0, foot.bottom()));
        let Some(picker) = app.picker.as_mut() else { return };
        if pick.names_a_file() {
            let shape = Rect::from_center_size(left.center(), vec2(left.width().max(0.0), 34.0));
            ui.painter().rect_filled(shape, 9.0, look.fill);
            let mut field = row(ui, shape.shrink2(vec2(12.0, 0.0)), Layout::left_to_right(Align::Center));
            let id = Id::unique("name to save as");
            let first = field.memory(|m| m.data.get_temp::<bool>(id)).is_none();
            let input = TextEdit::singleline(&mut picker.name).id(id).font(theme::body(14.5)).frame(Frame::NONE).hint_text("Name");
            let input = field.add(input.desired_width(f32::INFINITY).align(Align2::LEFT_CENTER));
            if first && !input.has_focus() {
                input.request_focus();
                select_stem(ui, id, &picker.name);
            } else if first {
                ui.memory_mut(|m| m.data.insert_temp(id, true));
            }
            // Replacing a file takes a click.
            if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && ready.is_some() && !replace {
                actions.push(Box::new(|app, ctx| app.finish_picking(ctx)));
            }
        } else {
            let (text, colour) = match &ready {
                Some(path) => (picker.explorer.machine.host().map_or_else(|| path.clone(), |host| format!("{path} on {host}")), look.text),
                None if pick.wants_folder() => (String::new(), look.soft),
                None if pick == Pick::Upload => ("Hold Shift or Ctrl to choose several".into(), look.soft),
                None => ("Choose a file".into(), look.soft),
            };
            theme::write(ui.painter(), left.left_center(), &text, theme::body(13.0), colour, left.width());
        }
    });
    for action in actions {
        action(app, ctx);
    }
    if cancel || response.should_close() && !renaming {
        app.cancel_picking(ctx);
    }
    if app.picker.is_none() {
        ctx.memory_mut(|m| m.data.remove::<bool>(Id::unique("name to save as")));
    }
}

/// Select a name without its ending, which mostly stays.
fn select_stem(ui: &Ui, id: Id, name: &str) {
    let end = name.rfind('.').filter(|at| *at > 0).map_or(name.chars().count(), |at| name[..at].chars().count());
    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
    let place = egui::text::CCursor::new;
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(place(0), place(end))));
    state.store(ui.ctx(), id);
}

// ---- Above the list

/// Back, forward and up.
fn steps(app: &mut App, ui: &mut Ui, which: Which, actions: &mut Vec<Action>) {
    let Some(e) = app.explorer(which) else { return };
    let (back, forward, up) = (e.can_go(false), e.can_go(true), e.trail_to(&e.folder).len() > 1);
    ui.add_space(6.0);
    ui.spacing_mut().item_spacing.x = 0.0;
    let mut step = |ui: &mut Ui, icon, label: &str, can: bool, action: Action| {
        if ui.add_enabled_ui(can, |ui| icon_button(ui, icon, label)).inner.on_hover_text(label).clicked() {
            actions.push(action);
        }
    };
    step(ui, Icon::Up, "Up", up, Box::new(move |app, ctx| app.go_up(ctx, which)));
    step(ui, Icon::Forward, "Forward", forward, Box::new(move |app, ctx| app.go(ctx, which, true)));
    step(ui, Icon::Back, "Back", back, Box::new(move |app, ctx| app.go(ctx, which, false)));
}

fn list_id(which: Which) -> Id {
    Id::unique(("explorer list", which == Which::Page))
}

fn filter_id(which: Which) -> Id {
    Id::unique(("explorer filter", which == Which::Page))
}

/// Move the keyboard to the filter, after what is there.
fn into_filter(ctx: &Context, which: Which, text: &str) {
    let id = filter_id(which);
    ctx.memory_mut(|m| m.request_focus(id));
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor::new(text.chars().count());
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
    state.store(ctx, id);
}

fn clear_filter(app: &mut App, ctx: &Context, which: Which) {
    let Some(e) = app.explorer(which) else { return };
    e.filter.clear();
    if std::mem::take(&mut e.deep) {
        app.look_again(ctx, which);
    }
    ctx.memory_mut(|m| m.request_focus(list_id(which)));
}

/// Something that can only be the path of a folder, on this computer or on a server.
fn as_path(text: &str, is_far: bool) -> Option<String> {
    let text = text.trim().trim_matches('"');
    let drive = text.len() > 2 && text.as_bytes()[0].is_ascii_alphabetic() && text[1..].starts_with(":\\");
    let full = match is_far {
        true => text.starts_with('/') || text == "~" || text.starts_with("~/"),
        false if cfg!(windows) => drive || text.starts_with(r"\\"),
        false => text.starts_with('/'),
    };
    full.then(|| text.to_owned())
}

fn filter(app: &mut App, ui: &mut Ui, look: &Look, which: Which, width: f32) {
    let ctx = ui.ctx().clone();
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    ui.painter().rect_filled(rect, 9.0, if which == Which::Page { look.side } else { look.fill });
    theme::draw_icon(ui.painter(), rect.left_center() + vec2(16.0, 0.0), Icon::Search, look.soft);
    let id = filter_id(which);
    let place = Rect::from_min_max(rect.min + vec2(30.0, 0.0), rect.max - vec2(8.0, 0.0));
    let field = &mut row(ui, place, Layout::left_to_right(Align::Center));
    let Some(e) = app.explorer(which) else { return };
    // Down leads into the list.
    let down = ctx.memory(|m| m.has_focus(id)) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
    let hint = RichText::new("Filter, or a path").font(theme::body(13.0)).color(look.soft);
    let input = TextEdit::singleline(&mut e.filter).id(id).font(theme::body(13.0)).hint_text(hint).frame(Frame::NONE);
    let input = field.add(input.desired_width(f32::INFINITY).align(Align2::LEFT_CENTER));
    if std::mem::take(&mut e.focus) {
        into_filter(&ctx, which, &e.filter);
    }
    let enter = input.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter));
    if input.changed() && e.deep {
        app.look_again(&ctx, which);
    } else if let Some(path) = as_path(&e.filter, e.is_far()).filter(|_| enter) {
        app.browse(&ctx, which, path);
    } else if enter || down {
        e.step(0, false);
        ctx.memory_mut(|m| m.request_focus(list_id(which)));
    }
}

/// The way to this folder. Every part of it can be clicked, and takes files that are dropped on it.
fn way(app: &mut App, ui: &mut Ui, look: &Look, which: Which, rect: Rect, actions: &mut Vec<Action>) {
    let others = other_computers(app, which);
    let Some(e) = app.explorer(which) else { return };
    let (machine, mut parts) = (e.machine.clone(), e.trail_to(&e.folder));
    let mut start = rect.left();
    let mut end = rect.right();
    if !e.filter.trim().is_empty() && as_path(&e.filter, e.is_far()).is_none() {
        let mut right = row(ui, rect, Layout::right_to_left(Align::Center));
        let label = if e.deep { "Search This Folder Only" } else { "Search Folders Below Too" };
        if quiet(&mut right, look, label).clicked() {
            actions.push(Box::new(move |app, ctx| {
                if let Some(e) = app.explorer(which) {
                    e.deep ^= true;
                    app.look_again(ctx, which);
                }
            }));
        }
        end = right.min_rect().left() - 8.0;
    }
    // Where there are several computers, the way begins with the one that this is.
    if !machine.is_local() || !others.is_empty() {
        let mut left = row(ui, Rect::from_min_size(pos2(start, rect.top()), vec2((end - start).max(0.0), rect.height())), Layout::left_to_right(Align::Center));
        let name = machine.host().unwrap_or(HERE);
        let button = quiet_within(&mut left, look, name, "Choose a Computer", ((end - start) * 0.4).clamp(40.0, 190.0));
        theme::disclosure(ui.painter(), pos2(button.rect.right() + 3.0, rect.center().y + 0.5), 1.0, look.soft);
        menu(&button, |ui| computers_menu(app, ui, which, machine.host(), &others, actions));
        start = button.rect.right() + 17.0;
    }
    // The folder itself is the title already.
    if which == Which::Page && parts.len() > 1 {
        parts.pop();
    }
    let width = |ui: &Ui, name: &str| theme::set(ui.painter(), name, theme::body(12.0), look.soft, 200.0).size().x + 24.0;
    let widths: Vec<f32> = parts.iter().map(|p| width(ui, &p.name)).collect();
    // The end of the way matters most.
    let mut first = 0;
    while first + 1 < parts.len() && widths[first..].iter().sum::<f32>() + if first > 0 { 24.0 } else { 0.0 } > end - start {
        first += 1;
    }
    if first > 0 {
        let hidden = parts[..first].to_vec();
        let mut left = row(ui, Rect::from_min_size(pos2(start, rect.top()), vec2(24.0, rect.height())), Layout::left_to_right(Align::Center));
        let dots = quiet(&mut left, look, "…");
        menu(&dots, |ui| {
            for place in hidden.into_iter().rev() {
                if ui.button(&place.name).clicked() {
                    actions.push(Box::new(move |app, ctx| app.browse(ctx, which, place.path)));
                }
            }
        });
        start += 28.0;
    }
    let last = parts.len();
    for (i, (place, wide)) in parts.into_iter().zip(widths).enumerate().skip(first) {
        let spot = Rect::from_min_size(pos2(start, rect.top()), vec2((wide - 10.0).min(end - start).max(0.0), rect.height()));
        let response = ui.interact(spot, list_id(which).with(("way", i)), Sense::click());
        describe(&response, false, &format!("Go to {}", place.name));
        let taking = takes(app, &response, which, &machine, &place.path, actions);
        let near = response.hovered() || response.has_focus();
        if near || taking {
            ui.painter().rect_filled(spot, 6.0, look.fill);
        }
        theme::write(ui.painter(), spot.left_center() + vec2(7.0, 0.0), &place.name, theme::body(12.0), if near { look.text } else { look.soft }, spot.width() - 14.0);
        start = spot.right() + 10.0;
        if i + 1 < last {
            theme::disclosure(ui.painter(), pos2(start - 5.0, rect.center().y + 0.5), 0.0, look.faint);
        }
        if response.clicked() {
            actions.push(Box::new(move |app, ctx| app.browse(ctx, which, place.path)));
        }
    }
}

/// The computers that can be chosen: servers, unless this computer needs the file or folder for itself.
fn other_computers(app: &App, which: Which) -> Vec<String> {
    let is_wanted = which == Which::Page || app.picker.as_ref().is_some_and(|p| p.pick.may_be_far());
    if is_wanted { app.computers() } else { Vec::new() }
}

fn go_there(app: &mut App, ctx: &Context, which: Which, host: Option<&str>, path: String) {
    match host {
        Some(host) => app.visit(ctx, which, host, Some(path)),
        None => app.browse_on(ctx, which, Machine::Local, path),
    }
}

/// Another computer, or a place on this one. A narrow window has no other list of them.
fn computers_menu(app: &App, ui: &mut Ui, which: Which, here: Option<&str>, others: &[String], actions: &mut Vec<Action>) {
    ui.set_min_width(200.0);
    let home = places::home().to_string_lossy().into_owned();
    entry(ui, actions, HERE, "", move |app, ctx| go_there(app, ctx, which, None, home));
    for host in others {
        let there = host.clone();
        entry(ui, actions, host, "", move |app, ctx| go_there(app, ctx, which, Some(&there), "~".into()));
    }
    let (mut all, more) = match here {
        Some(host) => (places_on(app, host), Vec::new()),
        None => (own_places(app), app.places.clone()),
    };
    all.extend(more);
    if !all.is_empty() {
        ui.separator();
    }
    for place in all {
        let host = here.map(str::to_owned);
        entry(ui, actions, &place.name, "", move |app, ctx| go_there(app, ctx, which, host.as_deref(), place.path));
    }
}

/// Whether files are being dragged over this folder. Letting go moves them there, or copies them with Ctrl. To a server
/// they are uploaded.
fn takes(app: &App, response: &egui::Response, which: Which, machine: &Machine, folder: &str, actions: &mut Vec<Action>) -> bool {
    if !machine.is_local() {
        if !folder.starts_with('/') || response.dnd_hover_payload::<Dragged>().is_none() {
            return false;
        }
        if let Some(files) = response.dnd_release_payload::<Dragged>() {
            let (from, to) = (files.0.clone(), Folder::new(machine.clone(), folder.to_owned()));
            actions.push(Box::new(move |app, ctx| app.offer_upload_to(ctx, to, from)));
        }
        return true;
    }
    let fits = |files: &Dragged| !files.0.iter().any(|f| same_path(f, folder) || crate::explorer::within(f, folder));
    if app.explorer.folder.is_empty() || !response.dnd_hover_payload::<Dragged>().is_some_and(|f| fits(&f)) {
        return false;
    }
    if let Some(files) = response.dnd_release_payload::<Dragged>() {
        let (from, to) = (files.0.clone(), folder.to_owned());
        let copy = response.ctx.input(|i| i.modifiers.command);
        actions.push(Box::new(move |app, ctx| app.work(ctx, which, if copy { Work::Copy { from, to } } else { Work::Move { from, to } })));
    }
    true
}

// ---- The list

fn browser(app: &mut App, ui: &mut Ui, look: &Look, which: Which, area: Rect, actions: &mut Vec<Action>) {
    let mut list = area;
    if area.width() > 520.0 {
        let (left, rest) = area.split_left_right_at_x(area.left() + PLACES);
        places(app, ui, look, which, left, actions);
        list = rest.with_min_x(rest.left() + 18.0);
    }
    if which == Which::Page && app.explorer.previewing {
        // Beside the list, or below it where there is no room.
        let (rest, view) = if list.width() > 480.0 {
            let (rest, view) = list.split_left_right_at_x(list.left() + list.width() * 0.52);
            (rest, view.with_min_x(view.left() + 20.0))
        } else {
            list.split_top_bottom_at_y(list.center().y)
        };
        preview(app, ui, look, view);
        list = rest;
    }
    let folders = which == Which::Sheet && app.picker.as_ref().is_some_and(|p| p.pick.wants_folder());
    let free = which == Which::Sheet || app.palette.is_none() && app.dialog.is_none() && app.picker.is_none();
    let shared = !app.explorer.is_far() && app.is_shared(&app.explorer.folder);
    let Some(e) = app.explorer(which) else { return };
    e.arrange(folders);
    let (head, body) = list.split_top_bottom_at_y(list.top() + 28.0f32.min(list.height()));
    // Narrow lists leave out what matters least.
    let size = if list.width() > 400.0 { 84.0 } else { 0.0 };
    let changed = if list.width() > 280.0 { 112.0 } else { 0.0 };
    let columns = [(Order::Name, "Name", head.left() + 6.0, false), (Order::Changed, "Changed", head.right() - size - changed, false), (Order::Size, "Size", head.right() - 8.0, true)];
    for (order, label, x, to_right) in columns {
        if order == Order::Changed && changed == 0.0 || order == Order::Size && size == 0.0 {
            continue;
        }
        let chosen = e.order == order;
        let galley = theme::set(ui.painter(), label, if chosen { theme::strong(12.0) } else { theme::body(12.0) }, look.soft, 120.0);
        let left = if to_right { x - galley.size().x } else { x };
        let spot = Rect::from_min_size(pos2(left - 6.0, head.top() + 1.0), vec2(galley.size().x + if chosen { 26.0 } else { 12.0 }, 24.0));
        let spot = if to_right && chosen { spot.translate(vec2(-14.0, 0.0)) } else { spot };
        let response = ui.interact(spot, list_id(which).with(("order", label)), Sense::click());
        describe(&response, chosen, &format!("Sort by {label}"));
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(spot, 6.0, look.fill.gamma_multiply(0.6));
        }
        let width = galley.size().x;
        ui.painter().galley(pos2(spot.left() + 6.0, spot.center().y - galley.size().y / 2.0), galley, look.soft);
        if chosen {
            // Points up while the smallest is at the top, as on every other system.
            let up = e.reversed != (order == Order::Name);
            let c = pos2(spot.left() + 6.0 + width + 8.0, spot.center().y + 0.5);
            let d = if up { -1.0 } else { 1.0 };
            ui.painter().line(vec![c + vec2(-3.0, -1.5 * d), c + vec2(0.0, 1.5 * d), c + vec2(3.0, -1.5 * d)], Stroke::new(1.2, look.soft));
        }
        if response.clicked() {
            e.reversed = chosen && !e.reversed;
            e.order = order;
        }
    }
    ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, look.line));

    // The keyboard belongs to the list as a whole.
    let id = list_id(which);
    let whole = ui.interact(body, id, Sense::focusable_noninteractive());
    whole.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "Files and folders"));
    if whole.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
    }
    let named = app.picker.as_ref().is_some_and(|p| p.pick.names_a_file());
    let Some(e) = app.explorer(which) else { return };
    if free && e.renaming.is_none() && !(which == Which::Sheet && named) && ui.memory(|m| m.focused().is_none()) {
        whole.request_focus();
    }
    if free && whole.has_focus() {
        keyboard(e, ui, which, (body.height() / ROW) as isize - 1, actions);
    }

    let mut inside = ui.new_child(UiBuilder::new().max_rect(body.with_max_x(body.right() + 6.0)));
    inside.spacing_mut().item_spacing.y = 0.0;
    if e.rows.is_empty() {
        let since = e.waiting.map(|t| ui.input(|i| i.time) - t);
        let text = match (&e.error, since) {
            (Some(error), _) => error.split(" (os error ").next().unwrap_or_default().to_owned(),
            // Quick answers need no announcement.
            (None, Some(waited)) if waited < 0.3 => String::new(),
            (None, Some(_)) if e.is_connecting() => format!("Connecting to {}…", e.machine.host().unwrap_or_default()),
            (None, Some(_)) => "Looking…".into(),
            (None, None) if !e.filter.trim().is_empty() => "Nothing with this name".into(),
            (None, None) if folders => "There are no folders in here".into(),
            (None, None) => "Empty".into(),
        };
        if since.is_some_and(|waited| waited < 0.3) {
            ui.request_repaint_after_secs(0.3);
        }
        let text = ui.painter().layout(text, theme::body(13.5), look.soft, (body.width() - 12.0).clamp(20.0, 460.0));
        let mut below = inside.new_child(UiBuilder::new().max_rect(Rect::from_min_max(body.left_top() + vec2(6.0, 15.0), body.right_bottom())));
        let (rect, response) = below.allocate_exact_size(text.size(), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text.text()));
        below.painter().galley(rect.min, text, look.soft);
        // A server may be back in a moment, and nothing else would look again.
        if e.error.is_some() && e.is_far() && since.is_none() {
            below.add_space(12.0);
            if button(&mut below, "Try Again", Kind::Plain).clicked() {
                actions.push(Box::new(move |app, ctx| app.look_again(ctx, which)));
            }
        }
    }
    let follow = std::mem::take(&mut e.follow).then(|| e.cursor_row()).flatten();
    let mut area = ScrollArea::vertical().id_salt(id.with("scroll")).auto_shrink(false);
    if let Some(row) = follow {
        // Only as far as needed to bring the row into view.
        let state = egui::scroll_area::State::load(ui.ctx(), inside.make_persistent_id(id.with("scroll"))).unwrap_or_default();
        let (top, height) = (row as f32 * ROW, body.height());
        let offset = state.unclamped_offset().y.min(top).max(top + ROW - height);
        area = area.vertical_scroll_offset(offset.max(0.0));
    }
    let cut: Vec<String> = app.carried.iter().filter(|c| c.0).flat_map(|c| c.1.clone()).collect();
    let count = app.explorer(which).map_or(0, |e| e.rows.len());
    let output = area.show_rows(&mut inside, ROW, count, |ui, range| {
        for at in range {
            line(app, ui, look, which, at, (changed, size), shared, &cut, actions);
        }
    });
    // Clicking below the last file selects nothing, and the menu there is for the folder.
    let used = (count as f32 * ROW).min(body.height());
    let empty = body.with_min_y(body.top() + used).intersect(output.inner_rect);
    if empty.height() > 4.0 {
        let response = ui.interact(empty, id.with("empty"), Sense::click());
        if response.clicked() && let Some(e) = app.explorer(which) {
            e.chosen.clear();
            ui.memory_mut(|m| m.request_focus(id));
        }
        if which == Which::Page {
            context_menu(&response, |ui| {
                new_menu(app, ui, actions);
                ui.separator();
                folder_menu(app, ui, actions);
            });
        }
    }
}

/// One file or folder.
#[allow(clippy::too_many_arguments)]
fn line(app: &mut App, ui: &mut Ui, look: &Look, which: Which, at: usize, (changed, size): (f32, f32), shared: bool, cut: &[String], actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2((ui.available_width() - 6.0).max(0.0), ROW), Sense::click_and_drag());
    let Some(e) = app.explorer(which) else { return };
    let Some(item) = e.item(at).cloned() else { return };
    let path = e.path(&item.name);
    let (machine, separator) = (e.machine.clone(), e.separator());
    let chosen = e.chosen.contains(&item.name);
    let cursor = e.cursor.as_ref() == Some(&item.name);
    describe(&response, chosen, &item.name);
    if which == Which::Page && machine.is_local() && response.drag_started() {
        if !chosen {
            e.select(at, false, false);
            e.follow = false;
        }
        response.dnd_set_drag_payload(Dragged(e.paths()));
    }
    let taking = item.folder && takes(app, &response, which, &machine, &path, actions);
    let Some(e) = app.explorer(which) else { return };
    let listening = ui.memory(|m| m.has_focus(list_id(which)));
    let p = ui.painter();
    let shape = rect.shrink2(vec2(0.0, 1.0));
    match () {
        () if taking => _ = p.rect_filled(shape, 7.0, look.selection),
        () if chosen => _ = p.rect_filled(shape, 7.0, if listening { look.selection } else { look.fill }),
        () if response.hovered() => _ = p.rect_filled(shape, 7.0, look.hover),
        () => {}
    }
    if cursor && !chosen && listening {
        p.rect_stroke(shape, 7.0, Stroke::new(1.0, look.line), egui::StrokeKind::Inside);
    }
    let faded = item.hidden || cut.contains(&path);
    let ink = |colour: Color32| if faded { colour.gamma_multiply(0.55) } else { colour };
    let y = rect.center().y;
    let icon = if item.folder { Icon::Folder } else { Icon::File };
    theme::draw_icon(p, pos2(rect.left() + 17.0, y), icon, ink(if item.folder { look.accent } else { look.soft }));
    let left = rect.left() + 34.0;
    let limit = rect.right() - changed - size - 14.0;
    if let Some((_, typed)) = e.renaming.as_mut().filter(|(name, _)| *name == item.name) {
        let id = list_id(which).with("rename");
        let field = Rect::from_min_max(pos2(left - 7.0, rect.top() + 2.0), pos2(limit.max(left + 60.0), rect.bottom() - 2.0));
        p.rect_filled(field, 6.0, look.page);
        p.rect_stroke(field, 6.0, Stroke::new(1.5, look.accent), egui::StrokeKind::Inside);
        let mut field = row(ui, field.shrink2(vec2(7.0, 0.0)), Layout::left_to_right(Align::Center));
        let first = !field.memory(|m| m.has_focus(id));
        let before = typed.clone();
        let input = field.add(TextEdit::singleline(typed).id(id).font(theme::body(13.5)).frame(Frame::NONE).desired_width(f32::INFINITY).align(Align2::LEFT_CENTER));
        if input.lost_focus() {
            let name = typed.trim().to_owned();
            e.renaming = None;
            let give_up = ui.input(|i| i.key_pressed(Key::Escape));
            if !give_up && name != item.name {
                actions.push(Box::new(move |app, ctx| app.work(ctx, which, Work::Rename { path, name })));
            }
            ui.memory_mut(|m| m.request_focus(list_id(which)));
        } else if first && !input.has_focus() {
            input.request_focus();
            select_stem(ui, id, &before);
        }
        return;
    }

    let name = item.name.rsplit(separator).next().unwrap_or(&item.name);
    let end = theme::write(p, pos2(left, y), name, theme::body(13.5), ink(look.text), limit - left);
    // Found below this folder, so say where.
    let below = item.name[..item.name.len() - name.len()].trim_end_matches(separator);
    if limit - end > 50.0 && !below.is_empty() {
        theme::write(p, pos2(end + 10.0, y), &below.replace(separator, " › "), theme::body(12.0), ink(look.soft), limit - end - 10.0);
    }
    if shared && let Some(company) = app.others_in(&path).first() {
        // Someone in the team has it open.
        theme::write(ui.painter(), pos2(end + 10.0, y), &company.name, theme::body(12.0), look.accent, limit - end - 10.0);
    }
    let p = ui.painter();
    if changed > 0.0 {
        theme::write(p, pos2(rect.right() - size - changed, y), &when(item.changed), theme::body(12.0), ink(look.soft), changed - 8.0);
    }
    // Of a file on a drive that doesn't answer, only the name is known.
    let is_known = machine.is_local() || item.changed != 0;
    if size > 0.0 && !item.folder && is_known {
        let galley = theme::set(p, &how_large(item.size), theme::body(12.0), ink(look.soft), size);
        p.galley(pos2(rect.right() - 8.0 - galley.size().x, y - galley.size().y / 2.0), galley, look.soft);
    }

    let modifiers = ui.input(|i| i.modifiers);
    let Some(e) = app.explorer(which) else { return };
    if response.clicked() {
        e.select(at, modifiers.command, modifiers.shift);
        e.follow = false;
        // Two quick clicks on different files are not a double click.
        let now = ui.input(|i| i.time);
        let twice = modifiers.is_none() && e.clicked.take().is_some_and(|(name, then)| name == item.name && now - then < 0.4);
        if twice {
            actions.push(Box::new(move |app, ctx| app.open_chosen(ctx, which)));
        } else {
            e.clicked = Some((item.name.clone(), now));
        }
        ui.memory_mut(|m| m.request_focus(list_id(which)));
        if let (Some(picker), false) = (app.picker.as_mut(), item.folder) {
            // Saving over a file starts with its name.
            picker.name = item.name.clone();
        }
    }
    if response.secondary_clicked() && !chosen && let Some(e) = app.explorer(which) {
        e.select(at, false, false);
        e.follow = false;
    }
    if which == Which::Page {
        context_menu(&response, |ui| if machine.is_local() { item_menu(app, ui, item.folder, &path, actions) } else { far_item_menu(app, ui, item.folder, &item.name, &path, actions) });
    }
    if response.dragged() && let Some(files) = egui::DragAndDrop::payload::<Dragged>(ui.ctx()) && let Some(at) = ui.ctx().pointer_latest_pos() {
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("dragged files")));
        let text = if files.0.len() == 1 { name_of(&files.0[0]).to_owned() } else { plural(files.0.len(), "item") };
        let galley = theme::set(&painter, &text, theme::strong(12.5), look.on_accent, 220.0);
        let tag = Rect::from_min_size(at + vec2(12.0, 6.0), galley.size() + vec2(20.0, 10.0));
        painter.rect_filled(tag, 9.0, look.accent);
        painter.galley(tag.min + vec2(10.0, 5.0), galley, look.on_accent);
    }
}

fn keyboard(e: &mut Explorer, ui: &Ui, which: Which, page: isize, actions: &mut Vec<Action>) {
    let last = e.rows.len() as isize;
    let page_of_files = which == Which::Page;
    let before = e.filter.len();
    ui.input_mut(|i| {
        for (shift, modifiers) in [(true, Modifiers::SHIFT), (false, Modifiers::NONE)] {
            for (key, by) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1), (Key::PageDown, page.max(1)), (Key::PageUp, -page.max(1)), (Key::Home, -last), (Key::End, last)] {
                if i.consume_key(modifiers, key) {
                    e.step(by, shift);
                }
            }
        }
        let mut on = |modifiers, key, action: Action| {
            if i.consume_key(modifiers, key) {
                actions.push(action);
            }
        };
        on(Modifiers::ALT, Key::ArrowUp, Box::new(move |app, ctx| app.go_up(ctx, which)));
        on(Modifiers::ALT, Key::ArrowLeft, Box::new(move |app, ctx| app.go(ctx, which, false)));
        on(Modifiers::ALT, Key::ArrowRight, Box::new(move |app, ctx| app.go(ctx, which, true)));
        on(Modifiers::NONE, Key::Backspace, Box::new(move |app, ctx| app.go_up(ctx, which)));
        on(Modifiers::NONE, Key::Enter, Box::new(move |app, ctx| app.open_chosen(ctx, which)));
        if page_of_files {
            on(Modifiers::NONE, Key::Delete, Box::new(move |app, ctx| put_in_bin(app, ctx)));
            if cfg!(target_os = "macos") {
                // The key that a Mac calls Delete is Backspace. The Finder uses it like this.
                on(Modifiers::COMMAND, Key::Backspace, Box::new(move |app, ctx| put_in_bin(app, ctx)));
            }
            on(Modifiers::COMMAND, Key::Z, Box::new(move |app, ctx| app.undo_work(ctx, which)));
            on(Modifiers::COMMAND, Key::D, Box::new(duplicate));
            on(Modifiers::NONE, Key::F2, Box::new(rename));
            on(Modifiers::NONE, Key::Space, Box::new(|app, _| app.explorer.previewing ^= true));
        }
        if i.consume_key(Modifiers::COMMAND, Key::A) && page_of_files {
            e.select_all();
        }
        for event in &i.events {
            match event {
                Event::Copy if page_of_files => actions.push(Box::new(|app, ctx| carry(app, ctx, false))),
                Event::Cut if page_of_files => actions.push(Box::new(|app, ctx| carry(app, ctx, true))),
                Event::Paste(text) if page_of_files => {
                    let text = text.clone();
                    // Something else may have been copied since then.
                    actions.push(Box::new(move |app, ctx| if as_text(app).is_some_and(|t| t.trim() == text.replace("\r\n", "\n").trim()) { app.paste(ctx, which) }));
                }
                // Anything else that is typed looks for a name.
                Event::Text(text) if !text.trim().is_empty() => {
                    e.filter.push_str(text);
                }
                _ => {}
            }
        }
    });
    if e.filter.len() > before {
        // At once, so that the next letter is not lost.
        into_filter(ui.ctx(), which, &e.filter);
    }
}

// ---- What can be done

/// The clipboard gets the paths, so that they can also be pasted elsewhere.
fn as_text(app: &App) -> Option<String> {
    app.carried.as_ref().map(|(_, files)| files.join("\n"))
}

fn carry(app: &mut App, ctx: &Context, cut: bool) {
    let files = app.explorer.paths();
    if files.is_empty() || !app.is_only_here(ctx) {
        return;
    }
    let text = if files.len() == 1 { name_of(&files[0]).to_owned() } else { plural(files.len(), "item") };
    app.carried = Some((cut, files));
    ctx.copy_text(as_text(app).unwrap_or_default());
    app.tell(ctx, if cut { format!("{text} will move to where you paste") } else { format!("Copied {text}. Paste it in any folder.") });
}

fn put_in_bin(app: &mut App, ctx: &Context) {
    let files = app.explorer.paths();
    if files.is_empty() || !app.is_only_here(ctx) {
        return;
    }
    if files.iter().any(|f| !has_bin(f)) {
        return app.fail(ctx, format!("There is no {BIN} on this drive. Chevron never deletes for good, so the files stay."));
    }
    app.work(ctx, Which::Page, Work::Bin(files));
}

fn duplicate(app: &mut App, ctx: &Context) {
    let from = app.explorer.paths();
    if !from.is_empty() && app.is_only_here(ctx) {
        let to = app.explorer.folder.clone();
        app.work(ctx, Which::Page, Work::Copy { from, to });
    }
}

fn rename(app: &mut App, _: &Context) {
    // The one with the cursor, if there are several.
    let e = &mut app.explorer;
    e.renaming = e.cursor.clone().filter(|_| !e.deep).map(|n| (n.clone(), n));
}

fn new_folder(app: &mut App, ctx: &Context, which: Which) {
    if let Some(parent) = app.explorer(which).map(|e| e.folder.clone()) {
        app.work(ctx, which, Work::NewFolder { parent });
    }
}

/// Entries of a menu, with their keys at the right.
fn entry(ui: &mut Ui, actions: &mut Vec<Action>, label: &str, keys: &str, action: impl FnOnce(&mut App, &Context) + 'static) {
    let button = egui::Button::new(label);
    if ui.add(if keys.is_empty() { button } else { button.shortcut_text(crate::view::keys_here(keys)) }).clicked() {
        actions.push(Box::new(action));
    }
}

fn new_menu(app: &App, ui: &mut Ui, actions: &mut Vec<Action>) {
    entry(ui, actions, "New Folder", "", |app, ctx| new_folder(app, ctx, Which::Page));
    entry(ui, actions, "New File…", "", |app, _| app.offer_new_file());
    if let Some(place) = app.explorer.far_place() {
        entry(ui, actions, "Upload Files…", "", move |app, ctx| app.choose_upload_to(ctx, place));
    }
}

fn folder_menu(app: &App, ui: &mut Ui, actions: &mut Vec<Action>) {
    if app.carried.is_some() {
        entry(ui, actions, "Paste", "Ctrl+V", |app, ctx| app.paste(ctx, Which::Page));
    }
    if !app.undo.is_empty() {
        entry(ui, actions, "Undo", "Ctrl+Z", |app, ctx| app.undo_work(ctx, Which::Page));
    }
    entry(ui, actions, "Select All", "Ctrl+A", |app, _| app.explorer.select_all());
    ui.separator();
    entry(ui, actions, if app.explorer.previewing { "Hide Preview" } else { "Show Preview" }, "Space", |app, _| app.explorer.previewing ^= true);
    entry(ui, actions, if app.explorer.hidden { "Hide Hidden Files" } else { "Show Hidden Files" }, "", |app, _| app.explorer.hidden ^= true);
    entry(ui, actions, "Refresh", "F5", |app, ctx| app.look_again(ctx, Which::Page));
    ui.separator();
    let folder = app.explorer.folder.clone();
    entry(ui, actions, "Copy Path", "", move |_, ctx| ctx.copy_text(folder));
}

fn item_menu(app: &App, ui: &mut Ui, folder: bool, path: &str, actions: &mut Vec<Action>) {
    ui.set_min_width(200.0);
    let several = app.explorer.chosen.len() > 1;
    entry(ui, actions, "Open", "Enter", |app, ctx| app.open_chosen(ctx, Which::Page));
    if folder && !several {
        let (project, shared) = (path.to_owned(), path.to_owned());
        entry(ui, actions, "Open as Project", "", move |app, ctx| app.open_folder(ctx, project));
        if !app.is_shared(path) {
            entry(ui, actions, "Share with Team…", "", move |app, ctx| app.share_folder(ctx, shared));
        }
    }
    if let Some(host) = app.host() {
        entry(ui, actions, &format!("Upload to {host}…"), "", |app, ctx| app.offer_upload(ctx, app.explorer.paths(), String::new(), false));
    }
    ui.separator();
    entry(ui, actions, "Cut", "Ctrl+X", |app, ctx| carry(app, ctx, true));
    entry(ui, actions, "Copy", "Ctrl+C", |app, ctx| carry(app, ctx, false));
    entry(ui, actions, "Duplicate", "Ctrl+D", duplicate);
    if !several {
        entry(ui, actions, "Rename", "F2", rename);
        let path = path.to_owned();
        entry(ui, actions, "Copy Path", "", move |_, ctx| ctx.copy_text(path));
    }
    ui.separator();
    entry(ui, actions, &format!("Move to {BIN}"), if cfg!(target_os = "macos") { "Cmd+Delete" } else { "Del" }, put_in_bin);
}

/// The menu for something on a server.
fn far_item_menu(app: &App, ui: &mut Ui, folder: bool, name: &str, path: &str, actions: &mut Vec<Action>) {
    ui.set_min_width(200.0);
    let several = app.explorer.chosen.len() > 1;
    entry(ui, actions, "Open", "Enter", |app, ctx| app.open_chosen(ctx, Which::Page));
    if several {
        return;
    }
    if folder {
        let (machine, project) = (app.explorer.machine.clone(), path.to_owned());
        entry(ui, actions, "Open as Project", "", move |app, ctx| app.open_folder_on(ctx, machine, project));
    }
    if let Some(place) = app.explorer.far_place() {
        let name = name.to_owned();
        entry(ui, actions, "Download…", "", move |app, ctx| app.choose_download_from(ctx, place, name, folder));
    }
    ui.separator();
    entry(ui, actions, "Rename", "F2", rename);
    let path = path.to_owned();
    entry(ui, actions, "Copy Path", "", move |_, ctx| ctx.copy_text(path));
}

// ---- Around the list

/// The folders of this computer that matter to Chevron.
fn own_places(app: &App) -> Vec<Place> {
    let own = |name: &str, path: String| Place { name: name.into(), path };
    let mut all = vec![own("Projects", app.projects_folder())];
    // Before its first project, the team's folder may not be there.
    all.extend(app.settings.team.clone().filter(|_| !app.team.projects.is_empty()).map(|t| own("Team", t)));
    all.extend(app.settings.notes.clone().map(|n| own("Notes", n)));
    all
}

/// The places on a server: the projects that are open there, the home of the account, and the drives.
fn places_on(app: &App, host: &str) -> Vec<Place> {
    let drives = app.servers.drives.get(host).map_or(&[][..], |d| d);
    let mut all: Vec<Place> = Vec::new();
    for root in app.all_workspaces().filter(|w| w.machine.host() == Some(host)).map(|w| &w.root) {
        if !all.iter().chain(drives).any(|p| p.path == *root) {
            all.push(Place { name: folder_name(root).to_owned(), path: root.clone() });
        }
    }
    all.extend(drives.iter().cloned());
    all
}

fn places(app: &mut App, ui: &mut Ui, look: &Look, which: Which, area: Rect, actions: &mut Vec<Action>) {
    let others = other_computers(app, which);
    let Some((there, folder)) = app.explorer(which).map(|e| (e.machine.clone(), e.folder.clone())) else { return };
    let (mine, usual) = (own_places(app), app.places.clone());
    let servers: Vec<(String, Option<Machine>, Vec<Place>)> = others.into_iter().map(|h| (h.clone(), app.known_remote(&h).map(Machine::Ssh), places_on(app, &h))).collect();
    // What is on show should be in sight here as well, also when a server has just said which drives it has.
    let count: usize = servers.iter().map(|s| s.2.len()).sum();
    let name = if which == Which::Page { "place on the page" } else { "place on the sheet" };
    let is_new = theme::changed(ui.ctx(), name, (there.host().map(str::to_owned), folder.clone(), count));
    let mut inside = ui.new_child(UiBuilder::new().max_rect(area.with_min_y(area.top() + 4.0)));
    inside.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical().id_salt(list_id(which).with("places")).auto_shrink(false).show(&mut inside, |ui| {
        if !servers.is_empty() {
            let home = places::home().to_string_lossy().into_owned();
            if computer(ui, look, HERE, true).clicked() {
                actions.push(Box::new(move |app, ctx| go_there(app, ctx, which, None, home)));
            }
        }
        let own = mine.len();
        for (i, place) in mine.into_iter().chain(usual).enumerate() {
            if i == own {
                ui.add_space(12.0);
            }
            let here = there.is_local() && same_path(&place.path, &folder);
            place_line(app, ui, look, which, None, &Machine::Local, place, here, here && is_new, actions);
        }
        let mut was_open = true;
        for (host, machine, places) in servers {
            if was_open || !places.is_empty() {
                ui.add_space(14.0);
            }
            was_open = !places.is_empty();
            if computer(ui, look, &host, was_open).clicked() {
                let host = host.clone();
                actions.push(Box::new(move |app, ctx| go_there(app, ctx, which, Some(&host), "~".into())));
            }
            for place in places {
                let here = there.host() == Some(&host) && place.path.trim_end_matches('/') == folder.trim_end_matches('/');
                place_line(app, ui, look, which, Some(&host), machine.as_ref().unwrap_or(&Machine::Local), place, here, here && is_new, actions);
            }
        }
        ui.add_space(8.0);
    });
}

/// The name of a computer above its places. Without any it is only a name to click.
fn computer(ui: &mut Ui, look: &Look, name: &str, is_open: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
    describe(&response, false, name);
    let shape = rect.shrink2(vec2(0.0, 0.5)).translate(vec2(-10.0, 0.0));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(shape, 7.0, look.hover);
    }
    let (font, colour) = if is_open { (theme::strong(13.0), look.text) } else { (theme::body(13.0), look.soft) };
    theme::write(ui.painter(), rect.left_center(), name, font, colour, shape.right() - rect.left() - 6.0);
    response.on_hover_text(format!("Go to {name}"))
}

/// A place to go to, on this computer or on the server `host`.
#[allow(clippy::too_many_arguments)]
fn place_line(app: &App, ui: &mut Ui, look: &Look, which: Which, host: Option<&str>, machine: &Machine, place: Place, here: bool, show: bool, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
    // Several computers have a “Home”.
    let label = host.map_or_else(|| place.name.clone(), |host| format!("{} on {host}", place.name));
    describe(&response, here, &label);
    let is_reachable = host.is_none() || !machine.is_local();
    let taking = is_reachable && takes(app, &response, which, machine, &place.path, actions);
    let shape = rect.shrink2(vec2(0.0, 0.5)).translate(vec2(-10.0, 0.0));
    if here || taking || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(shape, 7.0, if here || taking { look.fill } else { look.hover });
    }
    let font = if here { theme::strong(13.0) } else { theme::body(13.0) };
    theme::write(ui.painter(), rect.left_center(), &place.name, font, if here { look.text } else { look.soft }, shape.right() - rect.left() - 6.0);
    if show {
        ui.scroll_to_rect(rect, None);
    }
    if response.on_hover_text(&place.path).clicked() {
        let host = host.map(str::to_owned);
        actions.push(Box::new(move |app, ctx| go_there(app, ctx, which, host.as_deref(), place.path)));
    }
}

fn preview(app: &mut App, ui: &mut Ui, look: &Look, area: Rect) {
    let ctx = ui.ctx().clone();
    let area = area.with_max_y(area.bottom() - 4.0);
    ui.painter().rect_filled(area, 12.0, look.side);
    let area = area.shrink2(vec2(18.0, 14.0));
    let machine = app.explorer.machine.clone();
    let Some((path, preview)) = &mut app.explorer.preview else {
        theme::write(ui.painter(), pos2(area.left(), area.top() + 10.0), "Select a file to look at it", theme::body(13.0), look.soft, area.width());
        return;
    };
    theme::write(ui.painter(), pos2(area.left(), area.top() + 10.0), name_of(path), theme::strong(13.5), look.text, area.width());
    let area = area.with_min_y((area.top() + 32.0).min(area.bottom()));
    let mut inside = ui.new_child(UiBuilder::new().max_rect(area));
    let ui = &mut inside;
    match preview {
        Preview::Nothing(text) => _ = theme::write(ui.painter(), area.left_top() + vec2(0.0, 10.0), text, theme::body(13.0), look.soft, area.width()),
        Preview::Picture(image, texture) => {
            let texture = texture.get_or_insert_with(|| theme::texture(&ctx, "preview", image.clone()));
            let size = texture.resolution_vec2();
            let scale = (area.width() / size.x).min(area.height() / size.y).min(1.0).max(0.0);
            let place = Rect::from_min_size(area.min, size * scale);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), place, whole, Color32::WHITE);
        }
        Preview::Folder(names, count) => {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for name in names.iter() {
                    ui.label(RichText::new(name).font(theme::body(12.5)).color(look.soft));
                }
                if *count > names.len() {
                    ui.label(RichText::new(format!("and {} more", *count - names.len())).font(theme::body(12.5)).color(look.soft));
                } else if names.is_empty() {
                    ui.label(RichText::new("Empty").font(theme::body(12.5)).color(look.soft));
                }
            });
        }
        // The same page that opens, only smaller.
        Preview::Text(text) if matches!(ending(path).as_str(), "md" | "markdown") => {
            let place = path.clone();
            let salt = Id::unique(("page in preview", &*path));
            let set = Set::small(look, &app.syntaxes, 15.5);
            let mut clicks = Vec::new();
            ScrollArea::vertical().id_salt(salt).auto_shrink(false).show(ui, |ui| {
                ui.set_width((ui.available_width() - 8.0).max(20.0));
                clicks = reader_view::aside(ui, &set, &place, text, Taste::default());
                ui.add_space(20.0);
            });
            for click in clicks {
                if let Click::Link { to, note } = click {
                    app.follow_from(&ctx, machine.clone(), &place, &to, note);
                }
            }
        }
        Preview::Text(text) => {
            let salt = Id::unique(("preview", &*path));
            ScrollArea::both().id_salt(salt).auto_shrink(false).show(ui, |ui| {
                // Long lines are cut off by the edge, and can be scrolled into view.
                let lines: Vec<&str> = text.lines().collect();
                ui.spacing_mut().item_spacing.y = 0.0;
                let first = ui.clip_rect().top() - ui.cursor().top();
                let from = ((first / 17.0).max(0.0) as usize).min(lines.len());
                let shown = &lines[from..(from + (ui.clip_rect().height() / 17.0) as usize + 2).min(lines.len())];
                let mut widest = 0.0f32;
                let start = ui.cursor().min;
                for (i, text) in shown.iter().enumerate() {
                    let text: String = text.chars().take(400).collect::<String>().replace('\t', "    ");
                    let end = theme::write(ui.painter(), start + vec2(0.0, (from + i) as f32 * 17.0 + 8.0), &text, theme::code(12.0), look.text, f32::INFINITY);
                    widest = widest.max(end - start.x);
                }
                ui.allocate_space(vec2(widest, lines.len() as f32 * 17.0));
            });
        }
    }
}

fn status(app: &mut App, ui: &mut Ui, look: &Look, area: Rect, actions: &mut Vec<Action>) {
    ui.painter().hline(area.x_range(), area.top(), Stroke::new(1.0, look.line));
    let e = &app.explorer;
    let mut right = row(ui, area, Layout::right_to_left(Align::Center));
    // The folder that is selected, or the one on show.
    let mut chosen = e.selected();
    let folder = match (chosen.next().filter(|i| i.folder), chosen.next()) {
        (Some(item), None) => e.path(&item.name),
        _ => e.folder.clone(),
    };
    let open = app.workspace.as_ref().is_some_and(|w| w.machine.same(&e.machine) && e.same(&w.root, &folder));
    let root = e.trail_to(&folder).len() < 2;
    if !open && !root && e.error.is_none() && !folder.starts_with('~') {
        let hint = format!("Open {} as the project you work in", folder_name(&folder));
        let machine = e.machine.clone();
        if button(&mut right, "Open as Project", Kind::Plain).on_hover_text(hint).clicked() {
            actions.push(Box::new(move |app, ctx| app.open_folder_on(ctx, machine, folder)));
        }
    }
    let e = &app.explorer;
    let (count, size) = e.selected().fold((0, 0), |(n, s), i| (n + 1, s + if i.folder { 0 } else { i.size }));
    let text = match count {
        _ if e.error.is_some() => String::new(),
        0 if e.deep => format!("{} found{}", e.rows.len(), if e.more { "  ·  There may be more" } else { "" }),
        0 if e.rows.is_empty() && e.waiting.is_some() => String::new(),
        0 => {
            let hidden = e.hidden_count();
            let hidden = if hidden > 0 { format!("  ·  {hidden} hidden") } else { String::new() };
            format!("{}{hidden}{}", plural(e.rows.len(), "item"), if e.more { "  ·  There may be more" } else { "" })
        }
        n => format!("{n} of {} selected{}", e.rows.len(), if size > 0 { format!("  ·  {}", how_large(size)) } else { String::new() }),
    };
    theme::write(ui.painter(), area.left_center(), &text, theme::body(12.5), look.soft, right.min_rect().left() - area.left() - 10.0);
}

// ---- Words

/// A size as people read it.
pub fn how_large(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["bytes", "KB", "MB", "GB"] {
        if size < 1000.0 {
            return if unit == "bytes" || size >= 100.0 { format!("{size:.0} {unit}") } else { format!("{size:.1} {unit}") };
        }
        size /= 1024.0;
    }
    format!("{size:.1} TB")
}

fn when(seconds: i64) -> String {
    let Some(time) = DateTime::from_timestamp(seconds, 0).filter(|_| seconds > 0) else { return String::new() };
    let (time, now) = (time.with_timezone(&Local), Local::now());
    let days = (now.date_naive() - time.date_naive()).num_days();
    match days {
        0 => time.format("%-I:%M %p").to_string(),
        1 => "Yesterday".into(),
        _ if time.year() == now.year() => time.format("%b %-d").to_string(),
        _ => time.format("%b %-d, %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_times_are_easy_to_read() {
        for (bytes, text) in [(0, "0 bytes"), (999, "999 bytes"), (1024, "1.0 KB"), (150_000, "146 KB"), (5_000_000, "4.8 MB"), (3 << 40, "3.0 TB")] {
            assert_eq!(how_large(bytes), text);
        }
        let now = Local::now().timestamp();
        assert!(when(now).ends_with('M'));
        assert_eq!((when(now - 86_400).as_str(), when(0).as_str(), when(1_000_000_000).ends_with(", 2001")), ("Yesterday", "", true));
    }

    #[test]
    fn only_full_paths_are_places_to_go_to() {
        assert_eq!(as_path("plan c", false), None);
        if cfg!(windows) {
            assert_eq!(as_path("\"C:\\my tools\"", false).as_deref(), Some("C:\\my tools"));
            assert_eq!(as_path(r"\\server\share", false).as_deref(), Some(r"\\server\share"));
            assert_eq!(as_path("c:", false), None);
            assert_eq!(as_path("/data", false), None);
        }
        assert_eq!((as_path("/data/flu", true).as_deref(), as_path("~/flu", true).as_deref(), as_path("~", true).as_deref()), (Some("/data/flu"), Some("~/flu"), Some("~")));
        assert_eq!((as_path("flu", true), as_path("~old", true), as_path(r"C:\flu", true)), (None, None, None));
    }
}
