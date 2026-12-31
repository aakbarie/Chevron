//! Draws the window: files on the left, the page in the middle, agents on the right.

use eframe::egui::{Label, 
    self, Align, Align2, Area, CentralPanel, Color32, Context, Frame, Id, Key, Layout, Margin, Modal, Modifiers, ModifierNames,
    Order, Panel, Popup, Rect, Response, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};

use crate::agent_view;
use crate::memory::Target;
use crate::memory_view;
use crate::app::{App, Choice, Command, Dialog, Pick};
use crate::debug_view;
use crate::deploy::Deploy;
use crate::deploy_view::{self, Reaction};
use crate::board_view;
use crate::integrations_view;
use crate::overview_view;
use crate::requests_view;
use crate::server_view;
use crate::steady_view;
use crate::services_view;
use crate::connect_view;
use crate::planner_view;
use crate::flow_view;
use crate::foundry_view;
use crate::models_view;
use crate::git::Repository;
use crate::git_view;
use crate::chain_view;
use crate::guide_view;
use crate::help::{Step, Tongue};
use crate::help_view;
use crate::audit_view;
use crate::hub_view;
use crate::history_view;
use crate::document::{Document, file_name};
use crate::editing;
use crate::editor::{self, Go, Links, Marks, Pane, Seen};
use crate::errand_view;
use crate::explorer_view::{self, how_large};
use crate::fx::{self, Ring};
use crate::machine::Machine;
use crate::map_view;
use crate::project::{self, Draft};
use crate::results;
use crate::rooms_view;
use crate::running::Starting;
use crate::search_view;
use crate::table_view;
use crate::session::Language;
use crate::team::{Sharing, together};
use crate::reader_view;
use crate::theme::{self, Icon, Kind, Look, button, describe, icon_button};
use crate::transfer_view;

/// Height of the row along the top, shared by all three columns.
pub const TOP: f32 = 48.0;
/// How long an ordinary message stays at the bottom.
const NOTICE_SECONDS: f64 = 4.0;

pub type Action = Box<dyn FnOnce(&mut App, &Context)>;

/// If the window is about to close and something would be lost, keep it open and say what. True if it stays.
fn stay(app: &mut App, ctx: &Context) -> bool {
    if app.may_quit || !ctx.input(|i| i.viewport().close_requested()) {
        return false;
    }
    if app.working > 0 || app.transfers.running.is_some() {
        app.leaving = true;
        app.tell(ctx, "Files are still being copied. The window closes as soon as that is done.");
    } else if !app.may_end && app.all_terminals().any(|t| t.is_working()) {
        app.dialog = Some(Dialog::EndTerminals);
    } else if app.has_unsaved() {
        app.dialog = Some(Dialog::Quit);
    } else {
        return false;
    }
    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
    true
}

/// In place of `draw` while the window is minimized or another one covers it. Agents and running code go
/// on working then, and the window can still be told to close.
pub fn behind(app: &mut App, ctx: &Context) {
    app.unseen = true;
    app.poll(ctx);
    if stay(app, ctx) {
        // A question that no one sees would look as if nothing had happened.
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }
}

pub fn draw(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    // A message that came while no one could see it starts to count now.
    if std::mem::take(&mut app.unseen) && let Some(notice) = &mut app.notice {
        notice.since = ctx.input(|i| i.time);
    }
    app.poll(&ctx);
    if theme::changed(&ctx, "looked for projects", true) {
        app.look_for_projects(&ctx);
    }
    app.look_around_everywhere(&ctx);
    app.notice_typing(&ctx);
    if let Some(pick) = app.pick.take() {
        app.start_picking(&ctx, pick);
    }
    let asking = server_view::asks(app);
    if app.dialog.is_none() && app.picker.is_none() && !asking {
        app.shortcuts(&ctx);
    }
    stay(app, &ctx);
    if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
        app.check_files(&ctx);
    }
    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
    // Whoever is choosing a file finishes that first.
    if app.picker.is_none() && !dropped.is_empty() {
        app.take_dropped(&ctx, dropped.iter().map(|f| f.path().to_string_lossy().into_owned()).collect());
    }

    let look = theme::look(&ctx);
    let window = ui.max_rect();
    ui.painter().rect_filled(window, 0.0, look.page);
    rooms_view::tabs(app, ui);
    let in_folder = app.workspace.is_some();
    let show_files = in_folder && app.settings.show_files;
    let show_agents = app.agents_shown(&ctx);
    if show_files {
        files(app, ui);
    }
    if show_agents {
        agent_view::panel(app, ui);
    }
    status(app, ui);
    if in_folder || !app.docs.is_empty() || app.memory.shown || app.exploring || app.overview.shown || app.requests.shown || app.integrations.shown || app.search.shown || app.past.shown || app.audit.shown || !app.tables.is_empty() || !app.maps.is_empty() {
        top(app, ui, show_files, show_agents);
    }
    if app.results_shown() {
        results::panel(app, ui);
    }
    CentralPanel::no_frame().show(ui, |ui| match () {
        () if app.review.is_some() => agent_view::review(app, ui),
        () if app.planning.shown => board_view::page(app, ui),
        () if app.guide.shown => guide_view::page(app, ui),
        () if app.chain.shown => chain_view::page(app, ui),
        () if app.overview.shown => overview_view::page(app, ui),
        () if app.requests.shown => requests_view::page(app, ui),
        () if app.integrations.shown => integrations_view::page(app, ui),
        () if app.repo.shown => git_view::page(app, ui),
        () if app.search.shown => search_view::page(app, ui),
        () if app.past.shown => history_view::page(app, ui),
        () if app.audit.shown => audit_view::page(app, ui),
        () if app.memory.shown => memory_view::page(app, ui),
        () if app.exploring => explorer_view::page(app, ui),
        () if app.table.is_some() => table_view::page(app, ui),
        () if app.map.is_some() => map_view::page(app, ui),
        () if !app.docs.is_empty() => work_area(app, ui),
        () if in_folder => choose_a_file(ui),
        () => welcome(app, ui),
    });

    results::enlarged(app, &ctx);
    palette(app, &ctx);
    if asking {
        server_view::question(app, &ctx);
    } else {
        dialog(app, &ctx);
    }
    explorer_view::sheet(app, &ctx);
    dial(app, &ctx);
    working_light(app, &ctx, window);

    let title = match app.active_doc() {
        Some(d) => format!("{}{}", d.title(), if d.dirty { " — Edited" } else { "" }),
        None => "Chevron".into(),
    };
    if theme::changed(&ctx, "window title", title.clone()) {
        ctx.send_viewport_cmd(ViewportCommand::Title(title));
    }
}

/// A thin red light along the top edge, only while the editor, an agent or code is working.
fn working_light(app: &App, ctx: &Context, window: Rect) {
    let working = app.busy > 0 || app.dial.is_some() || app.agents.working() || app.code_is_running();
    // Fades out slowly, so that even quick work can be seen.
    let level = ctx.animate_bool_with_time(Id::unique("working light"), working, if working { 0.1 } else { 0.9 });
    if level > 0.0 {
        let p = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("working light")));
        let strip = Rect::from_min_size(window.min, vec2(window.width(), 2.5));
        let time = app.settings.animations.then(|| ctx.input(|i| i.time as f32));
        fx::sweep(&p, strip, theme::look(ctx), time, level);
        ctx.request_repaint();
    }
}

pub fn keys(command: Command) -> String {
    command.shortcut().map(|s| s.format(&ModifierNames::NAMES, cfg!(target_os = "macos"))).unwrap_or_default()
}

/// Keys that belong to no command, by the names they have on this keyboard.
pub fn keys_here(keys: &str) -> String {
    if cfg!(target_os = "macos") { keys.replace("Ctrl+", "Cmd+") } else { keys.to_owned() }
}

/// A command in a menu, with its shortcut if it has one.
pub fn menu_item(ui: &mut Ui, command: Command) -> bool {
    let button = egui::Button::new(command.label());
    let button = if command.shortcut().is_some() { button.shortcut_text(keys(command)) } else { button };
    ui.add(button).clicked()
}

/// The menu of a button. In a low window it scrolls, so that everything in it can be reached.
pub fn menu<R>(button: &Response, content: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    low_menu(Popup::menu(button), f32::INFINITY, content)
}

/// A menu with a list that can get long, so it is never higher than `most`.
pub fn list_menu<R>(button: &Response, most: f32, content: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    low_menu(Popup::menu(button), most, content)
}

/// The menu for the other mouse button.
pub fn context_menu<R>(place: &Response, content: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    low_menu(Popup::context_menu(place), f32::INFINITY, content)
}

/// Any menu, in the space that there is.
pub fn low_menu<R>(popup: Popup, most: f32, content: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let ctx = popup.ctx().clone();
    let screen = ctx.content_rect();
    // It goes to the side of its button that has more room, and leaves the button in sight. The pointer needs no such
    // care, so a menu there may cover its place.
    let room = match popup.get_anchor() {
        egui::PopupAnchor::ParentRect(button) => (screen.bottom() - button.bottom()).max(button.top() - screen.top()),
        _ => screen.height(),
    };
    let around = ctx.global_style().spacing.menu_margin.sum().y + 16.0;
    let shown = popup.show(|ui| {
        let moved = ui.scope_id().with("moved");
        let mut area = ScrollArea::vertical().max_height((room - around).clamp(60.0, most));
        if let Some(at) = ui.data_mut(|d| d.remove_temp(moved)) {
            area = area.vertical_scroll_offset(at);
        }
        let out = area.show(ui, |ui| {
            let out = content(ui);
            // The arrow keys also reach what is out of sight.
            if let Some(chosen) = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).filter(|r| r.layer_id == ui.layer_id() && r.gained_focus()) {
                ui.scroll_to_rect(chosen.rect.expand2(vec2(0.0, MORE)), None);
            }
            out
        });
        // Where something is cut off, an arrow says so. The menu moves for as long as the pointer is on it.
        let look = theme::look(ui.ctx());
        let (view, at) = (out.inner_rect, out.state.clamped_offset().y);
        let below = out.content_size.y - view.height() - at;
        for (hidden, strip, turn, way) in [(at, view.with_max_y(view.top() + MORE), -0.5, -1.0), (below, view.with_min_y(view.bottom() - MORE), 0.5, 1.0)] {
            if hidden < 1.0 || ui.is_sizing_pass() {
                continue;
            }
            let strip = strip.expand2(vec2(2.0, 0.0));
            ui.painter().rect_filled(strip, 0.0, ui.visuals().window_fill);
            arrow(ui.painter(), strip.center(), turn, look.soft);
            // It takes clicks away from what is below it, but not the arrow keys.
            let response = ui.interact(strip, moved.with(way > 0.0), Sense::CLICK);
            describe(&response, false, if way > 0.0 { "More Below" } else { "More Above" });
            if response.contains_pointer() {
                let step = ui.input(|i| i.stable_dt.min(0.05)) * 420.0;
                ui.data_mut(|d| d.insert_temp(moved, at + way * step.min(hidden)));
                ui.ctx().request_repaint();
            }
        }
        out.inner
    });
    shown.map(|s| s.inner)
}

/// How high the arrows are that say that a menu goes on.
const MORE: f32 = 20.0;

/// Up or down, in the same strokes as the other icons.
fn arrow(p: &egui::Painter, at: egui::Pos2, turn: f32, colour: Color32) {
    let down = turn.signum() * 2.5;
    let points = [vec2(-5.0, -down), vec2(0.0, down), vec2(5.0, -down)].map(|v| at + v).to_vec();
    p.add(egui::Shape::line(points, Stroke::new(1.5, colour)));
}

pub fn tip(command: Command) -> String {
    match keys(command) {
        keys if keys.is_empty() => command.label().into(),
        keys => format!("{} ({keys})", command.label()),
    }
}

pub fn row(ui: &mut Ui, rect: Rect, layout: Layout) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    child.spacing_mut().item_spacing.x = 4.0;
    child
}

// ---- Along the top

fn top(app: &mut App, ui: &mut Ui, files_shown: bool, agents_shown: bool) {
    Panel::top("top").exact_size(TOP).show_separator_line(false).frame(Frame::NONE).show(ui, |ui| {
        let ctx = ui.ctx().clone();
        let look = theme::look(&ctx);
        let area = ui.max_rect().shrink2(vec2(12.0, 0.0));
        let mut run = None;
        let runnable = app.page_language().is_some() && app.page_shown();

        let mut right = row(ui, area, Layout::right_to_left(Align::Center));
        if !agents_shown && app.workspace.is_some() {
            let response = icon_button(&mut right, Icon::Agents, "Show Agents");
            if app.agents.waiting() > 0 {
                right.painter().circle_filled(response.rect.right_top() + vec2(-6.0, 6.0), 3.5, look.spark);
            }
            if response.on_hover_text(tip(Command::ToggleAgents)).clicked() {
                run = Some(Command::ToggleAgents);
            }
        }
        if app.workspace.is_some() && (app.split() || area.width() > 420.0) && theme::icon_switch(&mut right, Icon::Split, "Split Screen", app.split()).on_hover_text(tip(Command::SplitScreen)).clicked() {
            run = Some(Command::SplitScreen);
        }
        let more = icon_button(&mut right, Icon::More, "More");
        low_menu(Popup::menu(&more).id(Id::unique("more menu")), f32::INFINITY, |ui| {
            ui.set_min_width(210.0);
            if runnable {
                for command in [Command::RunStatement, Command::RunChunk, Command::RunFile, Command::DebugFile, Command::ToggleBreakpoint] {
                    if menu_item(ui, command) {
                        run = Some(command);
                    }
                }
                ui.separator();
            }
            for command in [
                Some(Command::NewProject),
                Some(Command::NewFile),
                Some(Command::OpenFile),
                Some(Command::OpenFolder),
                Some(Command::OpenServer),
                None,
                Some(Command::Save),
                Some(Command::SaveAs),
                Some(Command::Find),
                Some(Command::SearchProject),
                Some(Command::ReadOrWrite),
                Some(Command::Beside),
                Some(Command::SplitScreen),
                None,
                Some(Command::AskAgent),
                Some(Command::ConnectAgents),
                Some(Command::ConnectServers),
                Some(Command::ConnectGithub),
                Some(Command::ShowHistory),
                Some(Command::ShowIntegrations),
                Some(Command::NewNote),
                Some(Command::ShowOverview),
                Some(Command::ShowRequests),
                Some(Command::ShowBoard),
                Some(Command::ShowApp),
                Some(Command::ShowGit),
                Some(Command::ShowMemory),
                Some(Command::ShowExplorer),
                Some(Command::ShareProject),
                Some(Command::Deploy),
                Some(Command::WhatLeft),
                Some(Command::ShowAuditLog),
                Some(Command::Commands),
            ] {
                match command {
                    None => _ = ui.separator(),
                    Some(Command::ShowApp) if app.chain.seen.is_none() => {}
                    Some(Command::ReadOrWrite) if !app.page_shown() || !app.active_doc().is_some_and(|d| editor::is_prose(d)) => {}
                    Some(c) => {
                        if menu_item(ui, c) {
                            run = Some(c);
                        }
                    }
                }
            }
        });
        let label = "Search Files and Commands";
        let search = if area.width() > 560.0 {
            right.add_space(4.0);
            let (rect, response) = right.allocate_exact_size(vec2(190.0, 30.0), Sense::click());
            describe(&response, false, label);
            let p = right.painter();
            p.rect_filled(rect, 9.0, if response.hovered() { look.fill } else { look.side });
            theme::draw_icon(p, rect.left_center() + vec2(16.0, 0.0), Icon::Search, look.soft);
            theme::write(p, rect.left_center() + vec2(30.0, 0.0), "Search", theme::body(13.0), look.soft, 90.0);
            p.text(rect.right_center() - vec2(12.0, 0.0), Align2::RIGHT_CENTER, keys(Command::GoToFile), theme::body(12.0), look.soft);
            response
        } else {
            icon_button(&mut right, Icon::Search, label)
        };
        if search.clicked() {
            run = Some(Command::GoToFile);
        }
        if let Some(session) = app.sessions.iter().find(|s| s.busy()) {
            if icon_button(&mut right, Icon::Stop, "Stop").on_hover_text(results::stop_hint(session)).clicked() {
                run = Some(Command::StopCode);
            }
        } else if runnable {
            let hint = format!("{}\n{}", tip(Command::RunFile), tip(Command::RunStatement));
            if icon_button(&mut right, Icon::Play, "Run File").on_hover_text(hint).clicked() {
                run = Some(Command::RunFile);
            }
        }

        if app.workspace.as_ref().is_some_and(|w| !w.apps.is_empty()) {
            let running = app.deploy.as_ref().is_some_and(Deploy::is_running);
            let label = if running { "Deploying…" } else { "Deploy" };
            let button = if area.width() > 620.0 { labelled(&mut right, look, Icon::Deploy, label) } else { icon_button(&mut right, Icon::Deploy, label) };
            if button.on_hover_text(tip(Command::Deploy)).clicked() {
                run = Some(Command::Deploy);
            }
        }

        let rest = Rect::from_min_max(area.min, pos2(right.min_rect().left() - 12.0, area.bottom()));
        let mut start = rest.left();
        if !files_shown && app.workspace.is_some() {
            let mut left = row(ui, rest, Layout::left_to_right(Align::Center));
            if icon_button(&mut left, Icon::Sidebar, "Show Files").on_hover_text(tip(Command::ToggleFiles)).clicked() {
                run = Some(Command::ToggleFiles);
            }
            start = left.min_rect().right() + 8.0;
        }
        let rest = Rect::from_min_max(pos2(start, rest.top()), rest.max);
        tabs(app, &mut row(ui, rest, Layout::top_down(Align::Min)));
        if let Some(command) = run {
            app.run(&ctx, command);
        }
    });
}

/// A button in the top row that says what it is for.
fn labelled(ui: &mut Ui, look: &Look, icon: Icon, label: &str) -> egui::Response {
    let text = theme::set(ui.painter(), label, theme::body(13.0), look.text, f32::INFINITY);
    let (rect, response) = ui.allocate_exact_size(vec2(text.size().x + 44.0, 30.0), Sense::click());
    describe(&response, false, label);
    let p = ui.painter();
    p.rect_filled(rect, 9.0, if response.hovered() || response.has_focus() { look.fill } else { look.side });
    theme::draw_icon(p, rect.left_center() + vec2(17.0, 0.0), icon, look.text);
    p.galley(pos2(rect.left() + 31.0, rect.center().y - text.size().y / 2.0), text, look.text);
    response
}

fn tabs(app: &mut App, ui: &mut Ui) {
    let look = theme::look(ui.ctx());
    let mut chosen = None;
    let mut closed = None;
    let mut done = false;
    let room = ui.available_width() as i32;
    ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if app.review.is_some() {
                let (tab, close) = tab(ui, look, "Changes", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.overview.shown {
                let (tab, close) = tab(ui, look, "All Projects", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.requests.shown {
                let (tab, close) = tab(ui, look, "Requests", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.integrations.shown {
                let (tab, close) = tab(ui, look, "Integrations", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.planning.shown {
                let (tab, close) = tab(ui, look, "Board", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.guide.shown {
                let (tab, close) = tab(ui, look, "Guide", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.repo.shown {
                let (tab, close) = tab(ui, look, "Git", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.search.shown {
                let (tab, close) = tab(ui, look, "Search", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.past.shown {
                let (tab, close) = tab(ui, look, "History", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.audit.shown {
                let (tab, close) = tab(ui, look, "Audit Log", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.memory.shown {
                let (tab, close) = tab(ui, look, "Memory Alpha", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            if app.exploring {
                let (tab, close) = tab(ui, look, "Explorer", true, false);
                done = close.clicked() || tab.middle_clicked();
            }
            for doc in &app.docs {
                let active = app.active == Some(doc.id) && app.page_shown();
                let beside = app.beside == Some(doc.id) && app.page_shown();
                let (tab, close) = tab(ui, look, &doc.title(), active, doc.dirty);
                if beside && !active {
                    // On show, but not where the keyboard is.
                    let line = tab.rect.shrink2(vec2(12.0, 8.0));
                    ui.painter().hline(line.x_range(), line.bottom(), Stroke::new(1.5, look.faint));
                }
                if active && theme::changed(ui.ctx(), "tab in view", (doc.id, room)) {
                    ui.scroll_to_rect(tab.rect, None);
                }
                if close.clicked() || tab.middle_clicked() {
                    closed = Some(doc.id);
                } else if tab.clicked() {
                    chosen = Some(doc.id);
                }
                if let Some(path) = &doc.path {
                    tab.on_hover_text(doc.machine.host().map_or(path.clone(), |host| format!("{path}\non {host}")));
                }
            }
            let tables = app.tables.iter().map(|t| (t.id, t.title(), app.table));
            for (id, title, shown) in tables.chain(app.maps.iter().map(|m| (m.id, m.title(), app.map))) {
                let active = shown == Some(id);
                let (tab, close) = tab(ui, look, title, active, false);
                if active && theme::changed(ui.ctx(), "tab in view", (id, room)) {
                    ui.scroll_to_rect(tab.rect, None);
                }
                if close.clicked() || tab.middle_clicked() {
                    closed = Some(id);
                } else if tab.clicked() {
                    chosen = Some(id);
                }
            }
        });
    });
    if done {
        app.back();
    }
    let is_table = |app: &App, id: u64| app.tables.iter().any(|t| t.id == id);
    let is_map = |app: &App, id: u64| app.maps.iter().any(|m| m.id == id);
    match chosen {
        Some(id) if is_table(app, id) => app.show_table(id),
        Some(id) if is_map(app, id) => app.show_map(id),
        Some(id) => app.show(id),
        None => {}
    }
    match closed {
        Some(id) if is_table(app, id) => app.close_table(id),
        Some(id) if is_map(app, id) => app.close_map(id),
        Some(id) => app.close(id),
        None => {}
    }
}

/// A tab and its close button. The place of the button shows a dot while there are unsaved changes.
fn tab(ui: &mut Ui, look: &Look, title: &str, active: bool, edited: bool) -> (egui::Response, egui::Response) {
    let dot = edited.then_some(if active { look.text } else { look.soft });
    let (tab, close) = marked_tab(ui, look, Tab { title, name: title, active, dot, closes: true, width: 220.0 });
    let close = close.unwrap_or_else(|| tab.clone());
    (tab, close)
}

pub struct Tab<'a> {
    pub title: &'a str,
    /// What a screen reader says.
    pub name: &'a str,
    pub active: bool,
    /// Shown in the place of the close button.
    pub dot: Option<Color32>,
    pub closes: bool,
    /// How much of the title there is room for.
    pub width: f32,
}

pub fn marked_tab(ui: &mut Ui, look: &Look, Tab { title, name, active, dot, closes, width: most }: Tab<'_>) -> (egui::Response, Option<egui::Response>) {
    // Measured at the heavier weight, so that nothing moves when a tab becomes active.
    let width = theme::set(ui.painter(), title, theme::strong(13.0), look.text, most).size().x;
    let (rect, tab) = ui.allocate_exact_size(vec2(width + 42.0, TOP), Sense::click());
    describe(&tab, active, name);
    let cross = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(20.0, 20.0));
    let close = closes.then(|| ui.interact(cross, tab.id.with("close"), Sense::click()));
    if let Some(close) = &close {
        describe(close, false, &format!("Close {title}"));
    }
    let on_cross = close.as_ref().is_some_and(egui::Response::hovered);
    let over = tab.hovered() || on_cross;
    let p = ui.painter();
    let shape = Rect::from_center_size(rect.center(), vec2(rect.width(), 30.0));
    p.rect_filled(shape, 8.0, if active { look.fill } else if over { look.hover } else { Color32::TRANSPARENT });
    let (font, colour) = if active { (theme::strong(13.0), look.text) } else { (theme::body(13.0), look.soft) };
    theme::write(p, rect.left_center() + vec2(12.0, 0.0), title, font, colour, most);
    if let Some(dot) = dot.filter(|_| !on_cross) {
        p.circle_filled(cross.center(), 3.5, dot);
    } else if over && closes {
        if on_cross {
            p.circle_filled(cross.center(), 9.0, look.line);
        }
        theme::draw_icon(p, cross.center(), Icon::Close, look.soft);
    }
    (tab, close)
}

// ---- Along the bottom

fn status(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let now = ctx.input(|i| i.time);
    if let Some(n) = app.notice.as_ref().filter(|n| !n.error) {
        let left = NOTICE_SECONDS - (now - n.since);
        if left <= 0.0 {
            app.notice = None;
        } else {
            ctx.request_repaint_after_secs(left as f32);
        }
    }
    Panel::bottom("status").exact_size(32.0).show_separator_line(false).frame(Frame::NONE).show(ui, |ui| {
        let area = ui.max_rect().shrink2(vec2(16.0, 0.0));
        let mut right = row(ui, area, Layout::right_to_left(Align::Center));
        let shown = app.page_shown();
        let mut go_to_line = false;
        // A finished page has no lines and no endings of lines.
        if let Some(doc) = app.active_doc().filter(|d| shown && !d.is_read()) {
            let (line, col) = editing::line_col(&doc.text, doc.cursor.end);
            let endings = if doc.crlf { "CRLF" } else { "LF" };
            if quiet(&mut right, look, endings).on_hover_text("Line endings used when saving. Click to switch.").clicked() {
                doc.crlf ^= true;
                doc.touch();
            }
            let place = format!("Line {}, Column {}", line + 1, col + 1);
            go_to_line = quiet(&mut right, look, &place).on_hover_text(tip(Command::GoToLine)).clicked();
        }
        if go_to_line {
            app.run(&ctx, Command::GoToLine);
        }
        if shown && app.active.is_some() {
            help_view::status(app, &mut right, look);
        }
        audit_view::status(app, &mut right, look, &ctx);
        if let Some(text) = transfer_view::in_short(app) {
            ctx.request_repaint_after_secs(0.2);
            if quiet(&mut right, look, &text).clicked() && app.dialog.is_none() {
                app.dialog = Some(Dialog::Transfer);
            }
        }
        let rest = Rect::from_min_max(area.min, pos2(right.min_rect().left() - 12.0, area.bottom()));
        if let Some(n) = &app.notice {
            let colour = if n.error { look.danger } else { look.soft };
            let mut left = row(ui, rest, Layout::left_to_right(Align::Center));
            let text = RichText::new(&n.text).color(colour).font(theme::body(12.5));
            let response = left.add(egui::Label::new(text).truncate().sense(Sense::click()));
            if response.on_hover_text("Click to dismiss").clicked() {
                app.notice = None;
            }
        }
    });
}

/// A small piece of text that can be clicked.
pub fn quiet(ui: &mut Ui, look: &Look, label: &str) -> egui::Response {
    quiet_within(ui, look, label, label, f32::INFINITY)
}

/// The same with a shorter text than its name, and no wider than there is room for.
pub fn quiet_within(ui: &mut Ui, look: &Look, text: &str, label: &str, width: f32) -> egui::Response {
    let galley = theme::set(ui.painter(), text, theme::body(12.0), look.soft, width - 14.0);
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(14.0, 8.0), Sense::click());
    describe(&response, false, label);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 6.0, look.fill);
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, look.soft);
    response
}

// ---- Files

struct Row {
    path: String,
    name: String,
    dir: bool,
    depth: usize,
    /// A message shown in place of a file, such as an error.
    note: bool,
}

fn rows(app: &App) -> Vec<Row> {
    fn add(app: &App, dir: &str, depth: usize, out: &mut Vec<Row>) {
        let Some(w) = &app.workspace else { return };
        let note = |name: String| Row { path: dir.into(), name, dir: false, depth, note: true };
        match w.entries.get(dir) {
            None => out.push(note("Loading…".into())),
            Some(Err(e)) => out.push(note(e.clone())),
            Some(Ok(entries)) if entries.is_empty() => out.push(note("Empty".into())),
            Some(Ok(entries)) => {
                for e in entries {
                    let path = w.machine.join(dir, &e.name);
                    let open = e.dir && w.expanded.contains(&path);
                    out.push(Row { path: path.clone(), name: e.name.clone(), dir: e.dir, depth, note: false });
                    if open {
                        add(app, &path, depth + 1, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    if let Some(w) = &app.workspace {
        add(app, &w.root, 0, &mut out);
    }
    out
}

/// The last part of a folder's path.
pub fn folder_name(path: &str) -> &str {
    match file_name(path.trim_end_matches(['/', '\\'])) {
        "" => path,
        name => name,
    }
}

fn files(app: &mut App, ui: &mut Ui) {
    let mut actions: Vec<Action> = Vec::new();
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let panel = Panel::left("files").default_size(248.0).size_range(180.0..=480.0).show_separator_line(false);
    panel.frame(Frame::NONE.fill(look.side)).show(ui, |ui| {
        let Some(root) = app.workspace.as_ref().map(|w| w.root.clone()) else { return };
        let is_far = app.host().is_some();
        let mut create = |ui: &mut Ui, parent: &str| {
            for (folder, label) in [(false, "New File…"), (true, "New Folder…")] {
                if ui.button(label).clicked() {
                    let parent = parent.to_owned();
                    actions.push(Box::new(move |app, _| app.dialog = Some(Dialog::Create { parent, folder, name: String::new() })));
                }
            }
            if is_far && ui.button("Upload Files…").clicked() {
                let parent = parent.to_owned();
                actions.push(Box::new(move |app, ctx| app.choose_upload(ctx, Some(parent))));
            }
        };

        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), TOP), Sense::hover());
        let mut icons = row(ui, header.shrink2(vec2(10.0, 0.0)), Layout::right_to_left(Align::Center));
        icons.spacing_mut().item_spacing.x = 0.0;
        let hide = icon_button(&mut icons, Icon::Sidebar, "Hide Files").on_hover_text(tip(Command::ToggleFiles)).clicked();
        let add = icon_button(&mut icons, Icon::Add, "Add");
        menu(&add, |ui| create(ui, &root));
        let width = icons.min_rect().left() - header.left() - 24.0;
        // The project's name opens a list of all of them.
        let place = Rect::from_min_size(header.min + vec2(8.0, 7.0), vec2(width.max(20.0) + 14.0, TOP - 14.0));
        let name = ui.interact(place, Id::unique("project switcher"), Sense::click());
        describe(&name, false, "Switch Project");
        if name.hovered() || name.has_focus() || Popup::is_id_open(ui.ctx(), Popup::default_response_id(&name)) {
            ui.painter().rect_filled(place, 9.0, look.fill.gamma_multiply(0.7));
        }
        let end = theme::write(ui.painter(), header.left_center() + vec2(18.0, 0.0), folder_name(&root), theme::title(22.0), look.text, width - 16.0);
        theme::disclosure(ui.painter(), pos2(end + 10.0, header.center().y + 2.0), 1.0, look.soft);
        let mut switch: Vec<Action> = Vec::new();
        menu(&name, |ui| {
            ui.set_min_width(210.0);
            rooms_view::known(app, ui, &mut switch);
            ui.separator();
            for command in [Command::ShowOverview, Command::NewProject, Command::CopyProject, Command::BringProjects, Command::OpenFolder, Command::OpenServer, Command::ShareProject, Command::CloseFolder] {
                if command == Command::ShareProject && (app.is_shared(&root) || app.host().is_some()) {
                    continue;
                }
                if menu_item(ui, command) {
                    switch.push(Box::new(move |app, ctx| app.run(ctx, command)));
                }
            }
        });

        if let Some(host) = app.host() {
            let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            let away = app.is_cut_off(host);
            let text = if away { format!("On {host}  ·  not connected") } else { format!("On {host}") };
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
            ui.painter().circle_filled(pos2(line.left() + 22.0, line.top() + 6.0), 3.0, if away { look.faint } else { look.accent });
            theme::write(ui.painter(), pos2(line.left() + 32.0, line.top() + 6.0), &text, theme::body(12.0), look.soft, line.width() - 44.0);
            response.on_hover_text(format!("This folder is on a server: {root}"));
        } else if app.is_shared(&root) {
            // Who else is here.
            let names: Vec<&str> = { let mut n: Vec<&str> = app.near.people.iter().map(|p| p.name.as_str()).collect(); n.dedup(); n };
            let text = match names.len() {
                0 => "Shared with your team".to_owned(),
                1 => format!("{} is here too", names[0]),
                _ => format!("{} are here too", together(&names)),
            };
            let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
            let y = line.top() + 6.0;
            ui.painter().circle_filled(pos2(line.left() + 22.0, y), 3.0, if names.is_empty() { look.faint } else { look.accent });
            theme::write(ui.painter(), pos2(line.left() + 32.0, y), &text, theme::body(12.0), look.soft, line.width() - 44.0);
            let where_they_are: Vec<String> = app.near.people.iter().map(|p| match &p.file {
                Some(file) => format!("{} {} {file}", p.name, if p.editing { "is editing" } else { "is looking at" }),
                None => p.name.clone(),
            }).collect();
            if !where_they_are.is_empty() {
                response.on_hover_text(where_they_are.join("\n"));
            }
        }

        const HEIGHT: f32 = 28.0;
        let rows = rows(app);
        let active = if app.page_shown() { app.active_doc().and_then(|d| d.path.clone()) } else { None };
        let expanded = app.workspace.as_ref().map(|w| &w.expanded);
        let mut clicked = None;
        let local = app.workspace.as_ref().is_some_and(|w| w.machine.is_local());
        let mut show: Vec<Action> = Vec::new();
        ui.spacing_mut().item_spacing.y = 0.0;
        let area = ui.available_rect_before_wrap();
        let mut pages = vec![
            ("All Projects", Icon::Projects, Command::ShowOverview, app.overview.shown),
            ("Requests", Icon::Requests, Command::ShowRequests, app.requests.shown),
            ("Board", Icon::Board, Command::ShowBoard, app.planning.shown),
            ("Guide", Icon::Guide, Command::ShowGuide, app.guide.shown),
            ("Git", Icon::Git, Command::ShowGit, app.repo.shown),
            ("Explorer", Icon::Folder, Command::ShowExplorer, app.exploring),
            ("Memory Alpha", Icon::Memory, Command::ShowMemory, app.memory.shown),
            ("Integrations", Icon::Key, Command::ShowIntegrations, app.integrations.shown),
        ];
        // Only some projects have parts to show there.
        if app.chain.seen.is_some() {
            pages.insert(2, ("App", Icon::App, Command::ShowApp, app.chain.shown));
        }
        // In a low window they move together, so that there is room for files.
        let tall = (area.height() * 0.6 / pages.len() as f32).clamp(24.0, 37.0);
        let (area, footer) = area.split_top_bottom_at_y((area.bottom() - 8.0 - tall * pages.len() as f32).max(area.top()));
        let mut list = ui.new_child(UiBuilder::new().max_rect(area));
        ScrollArea::vertical().id_salt(rooms_view::own(app, "files")).auto_shrink(false).show_rows(&mut list, HEIGHT, rows.len(), |ui, range| {
            for row in &rows[range] {
                let sense = if row.note { Sense::hover() } else { Sense::click() };
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), sense);
                let selected = !row.dir && !row.note && active.as_deref() == Some(&row.path);
                if !row.note {
                    describe(&response, selected, &row.name);
                }
                let p = ui.painter();
                let shape = rect.shrink2(vec2(8.0, 1.0));
                if selected {
                    p.rect_filled(shape, 7.0, look.fill);
                } else if (response.hovered() || response.has_focus()) && !row.note {
                    p.rect_filled(shape, 7.0, look.fill.gamma_multiply(0.55));
                }
                let x = rect.left() + 18.0 + row.depth as f32 * 14.0;
                if row.dir {
                    let open = expanded.is_some_and(|e| e.contains(&row.path));
                    let open = ui.ctx().animate_bool_with_time(Id::unique(("folder", &row.path)), open, 0.12);
                    theme::disclosure(p, pos2(x + 4.0, rect.center().y), open, look.soft);
                }
                let font = if selected { theme::strong(13.5) } else { theme::body(13.5) };
                let colour = if row.note { look.soft } else { look.text };
                let end = theme::write(p, pos2(x + 15.0, rect.center().y), &row.name, font, colour, shape.right() - x - 22.0);
                if let Some(other) = app.others_in(&row.path).first().filter(|_| !row.dir && shape.right() - end > 40.0) {
                    let name = theme::set(p, &other.name, theme::body(11.5), look.accent, shape.right() - end - 18.0);
                    p.galley(pos2(shape.right() - 10.0 - name.size().x, rect.center().y - name.size().y / 2.0), name, look.accent);
                }
                if response.clicked() {
                    clicked = Some((row.path.clone(), row.dir));
                }
                if !row.note {
                    context_menu(&response, |ui| {
                        if row.dir {
                            create(ui, &row.path);
                        }
                        if is_far && ui.button("Download…").clicked() {
                            let (path, dir) = (row.path.clone(), row.dir);
                            show.push(Box::new(move |app, ctx| app.choose_download(ctx, &path, dir)));
                        }
                        if ui.button("Copy Path").clicked() {
                            ui.ctx().copy_text(row.path.clone());
                        }
                        if local && ui.button("Show in Explorer").clicked() {
                            let path = row.path.clone();
                            show.push(Box::new(move |app, ctx| app.reveal(ctx, &path)));
                        }
                    });
                }
            }
        });
        actions.append(&mut switch);
        actions.append(&mut show);
        if let Some((path, dir)) = clicked {
            actions.push(Box::new(move |app, ctx| if dir { app.toggle_folder(ctx, path) } else { app.open(ctx, path) }));
        }
        if hide {
            actions.push(Box::new(|app, ctx| app.run(ctx, Command::ToggleFiles)));
        }
        ui.allocate_rect(footer, Sense::hover());
        let footer = footer.with_min_y(footer.top() + 3.0);
        for (i, (label, icon, command, shown)) in pages.into_iter().enumerate() {
            let line = Rect::from_min_size(footer.min + vec2(0.0, i as f32 * tall), vec2(footer.width(), tall));
            let response = ui.interact(line, Id::unique(("page", label)), Sense::click());
            describe(&response, shown, label);
            let p = ui.painter();
            let shape = line.shrink2(vec2(8.0, 1.5));
            if shown || response.hovered() || response.has_focus() {
                p.rect_filled(shape, 9.0, if shown { look.fill } else { look.fill.gamma_multiply(0.55) });
            }
            theme::draw_icon(p, line.left_center() + vec2(24.0, 0.0), icon, look.soft);
            let font = if shown { theme::strong(13.5) } else { theme::body(13.5) };
            theme::write(p, line.left_center() + vec2(40.0, 0.0), label, font, look.text, shape.width() - 50.0);
            if response.on_hover_text(tip(command)).clicked() {
                actions.push(Box::new(move |app, ctx| app.run(ctx, command)));
            }
        }
    });
    for action in actions {
        action(app, &ctx);
    }
}

// ---- With nothing open

fn welcome(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let area = ui.max_rect();
    let large = area.width() > 900.0 && area.height() > 560.0;
    let size = if large { 84.0 } else { 54.0 };
    const ROW: f32 = 40.0;
    let room = ((area.height() - size * 1.2 - 130.0) / ROW).max(0.0) as usize;
    let room = room.min(7);
    // A few places are for folders on servers.
    let servers: Vec<_> = app.settings.servers.iter().take(room.min(2)).cloned().collect();
    let recent: Vec<_> = app.known_projects().into_iter().take(room - servers.len()).collect();

    let left = area.left() + (area.width() * 0.09).clamp(28.0, 130.0);
    let rows = recent.len() + servers.len();
    let height = size * 1.2 + 26.0 + rows as f32 * ROW + if rows == 0 { 0.0 } else { 26.0 } + 32.0;
    let top = area.top() + ((area.height() - height) * 0.46).max(8.0);
    let ring_shown = area.width() > 860.0;
    let right = if ring_shown { area.left() + area.width() * 0.56 } else { area.right() - 28.0 };
    theme::write(ui.painter(), pos2(left - size * 0.04, top + size * 0.6), "Where to?", theme::title(size), look.text, right - left + 40.0);

    let mut warm = false;
    let column = Rect::from_min_max(pos2(left, top + size * 1.2 + 26.0), pos2(right, area.bottom()));
    let mut column = ui.new_child(UiBuilder::new().max_rect(column));
    column.spacing_mut().item_spacing = vec2(10.0, 0.0);
    let here = recent.iter().map(|path| (path, if app.is_shared(path) { format!("Team  ·  {path}") } else { path.clone() }, None));
    let there = servers.iter().map(|spot| (&spot.folder, format!("{}  ·  {}", spot.host, spot.folder), Some(spot)));
    let mut go: Option<Action> = None;
    for (path, place, spot) in here.chain(there) {
        let (rect, response) = column.allocate_exact_size(vec2(column.available_width(), ROW), Sense::click());
        describe(&response, false, if spot.is_some() { &place } else { path });
        let near = response.hovered() || response.has_focus();
        warm |= near;
        let colour = if near { look.accent } else { look.text };
        let p = column.painter();
        let end = theme::write(p, rect.left_center(), folder_name(path), theme::prose(25.0), colour, rect.width() * 0.6);
        theme::write(p, pos2(end + 14.0, rect.center().y + 3.0), &place, theme::body(12.5), look.soft, rect.right() - end - 14.0);
        if response.clicked() {
            let (path, spot) = (path.clone(), spot.cloned());
            go = Some(Box::new(move |app, ctx| match spot {
                Some(spot) => app.return_to(ctx, spot),
                None => app.open_folder(ctx, path),
            }));
        }
    }
    if rows > 0 {
        column.add_space(26.0);
    }
    if let Some(go) = go {
        go(app, &ctx);
    }
    column.horizontal(|ui| {
        for (command, kind) in [(Command::NewProject, Kind::Main), (Command::ShowOverview, Kind::Plain), (Command::OpenFolder, Kind::Plain), (Command::ShowExplorer, Kind::Plain), (Command::ShowMemory, Kind::Plain)] {
            let label = match command {
                Command::ShowOverview => "All Projects",
                Command::ShowMemory => "Memory Alpha",
                Command::ShowExplorer => "Explorer",
                _ => command.label(),
            };
            let response = button(ui, label, kind);
            warm |= response.hovered() && command == Command::NewProject;
            if response.on_hover_text(tip(command)).clicked() {
                app.run(&ctx, command);
            }
        }
    });
    column.add_space(12.0);
    column.horizontal(|ui| {
        // Its text lines up with the buttons.
        ui.add_space(1.0);
        if quiet(ui, look, Command::OpenServer.label()).clicked() {
            app.run(&ctx, Command::OpenServer);
        }
        if quiet(ui, look, "Requests").on_hover_text(tip(Command::ShowRequests)).clicked() {
            app.run(&ctx, Command::ShowRequests);
        }
    });

    // Pointing at a destination starts to wake the ring up.
    let power = if app.settings.animations { ctx.animate_bool_with_time(Id::unique("ring power"), warm, 0.9) } else { 0.0 };
    if ring_shown {
        let lit = power * (fx::LOCKS - 1) as f32;
        let radius = (area.width() * 0.185).min(area.height() * 0.34);
        let centre = pos2(area.left() + area.width() * 0.77, area.center().y);
        fx::ring(ui.painter(), centre, radius, look, &Ring { lit, turn: fx::turn(lit), open: 0.0 });
    }
}

fn choose_a_file(ui: &mut Ui) {
    let look = theme::look(ui.ctx());
    let centre = ui.max_rect().center() - vec2(0.0, 24.0);
    let p = ui.painter();
    if ui.max_rect().height() > 280.0 {
        fx::ring(p, centre - vec2(0.0, 62.0), 46.0, look, &Ring::default());
    }
    p.text(centre + vec2(0.0, 26.0), Align2::CENTER_CENTER, "Choose a file", theme::title(30.0), look.text);
    let hint = format!("or press {} to find one by name", keys(Command::GoToFile));
    p.text(centre + vec2(0.0, 58.0), Align2::CENTER_CENTER, hint, theme::body(13.5), look.soft);
}

// ---- The page

fn detail(app: &App, doc: &Document) -> String {
    let ext = doc.extension();
    let place = doc.path.as_ref().map_or("Not saved yet".into(), |path| {
        let inside = app.workspace.as_ref().and_then(|w| w.machine.relative(&w.root, path));
        // A page from another project says which one.
        let place = app.memory.index.places.iter().filter(|_| inside.is_none() && doc.machine.is_local());
        let place = place.filter_map(|p| Some((p, Machine::Local.relative(&p.path, path)?))).max_by_key(|(p, _)| p.path.len());
        if let Some((place, name)) = place {
            let folder = name[..name.len() - file_name(&name).len()].trim_end_matches('/');
            return if folder.is_empty() { place.name.clone() } else { format!("{} › {}", place.name, folder.replace('/', " › ")) };
        }
        let path = inside.as_deref().unwrap_or(path);
        let folder = path[..path.len() - file_name(path).len()].trim_end_matches(['/', '\\']);
        match (folder, &app.workspace) {
            ("", Some(w)) => folder_name(&w.root).to_owned(),
            _ => folder.replace(['/', '\\'], " › "),
        }
    });
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let size = if editor::is_prose(doc) {
        count(doc.text.split_whitespace().count(), "word")
    } else {
        // The empty line after a final line break is not worth counting.
        count(doc.text.lines().count().max(1), "line")
    };
    let edited = if doc.dirty { "  ·  Edited" } else { "" };
    let company = doc.path.as_ref().filter(|_| doc.machine.is_local()).and_then(|p| app.company(p));
    let company = company.map_or(String::new(), |c| format!("  ·  {c}"));
    let kind = if doc.is_notebook() { "Notebook".into() } else { app.syntaxes.language(&ext) };
    if let Some(epic) = doc.path.as_ref().filter(|_| doc.machine.same(&app.planning.folder.machine)).and_then(|p| app.epic_of(p)) {
        let long = crate::spec::written(&doc.text).is_some_and(|t| t.len() > crate::spec::LONGEST);
        let who = if long { "Too long for one page: agents get the beginning with every task" } else { "Agents get it with every task" };
        return format!("Specification of {} {}  ·  {size}{edited}  ·  {who}", epic.key, epic.title);
    }
    format!("{place}  ·  {kind}  ·  {size}{edited}{company}")
}

fn work_area(app: &mut App, ui: &mut Ui) {
    if app.find.is_some() {
        search_view::bar(app, ui);
    }
    app.update_find();
    let area = ui.available_rect_before_wrap();
    // Two narrow columns help nobody.
    let Some(beside) = app.beside.filter(|_| area.width() >= 640.0) else { return page(app, ui, true) };
    let middle = (area.left() + area.width() * app.share).round();
    let grip = Rect::from_x_y_ranges(middle - 4.0..=middle + 4.0, area.y_range());
    let (left, right) = area.split_left_right_at_x(middle);
    for (area, active) in [(left.with_max_x(middle - 1.0), !app.right), (right, app.right)] {
        let mut half = ui.new_child(UiBuilder::new().id_salt(("half", active != app.right)).max_rect(area).layout(Layout::top_down(Align::Min)));
        half.set_clip_rect(area.intersect(ui.clip_rect()));
        page(app, &mut half, active);
        // The other page may have become the active one, and then the rest has to wait for the next frame.
        if app.beside != Some(beside) {
            break;
        }
    }
    let look = theme::look(ui.ctx());
    ui.painter().vline(middle, area.y_range(), Stroke::new(1.0, look.line));
    let grip = ui.interact(grip, Id::unique("between the pages"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    if let Some(pos) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
        app.share = ((pos.x - area.left()) / area.width().max(1.0)).clamp(0.2, 0.8);
    }
}

/// One of the pages that are on show.
fn page(app: &mut App, ui: &mut Ui, active: bool) {
    let shown = if active { app.active } else { app.beside };
    let pane = if active { Pane::Active } else if app.beside == app.active { Pane::Mirror } else { Pane::Other };
    let detail = app.docs.iter().find(|d| Some(d.id) == shown).map(|d| detail(app, d)).unwrap_or_default();
    let size = app.settings.font_size;
    if let Some(doc) = app.docs.iter().find(|d| Some(d.id) == shown).filter(|d| editor::is_prose(d)) {
        let look = theme::look(ui.ctx());
        let view = doc.second != (pane == Pane::Mirror);
        let (id, title, reading) = (doc.id, doc.title(), doc.reading[usize::from(view)]);
        let text = size * editor::PROSE;
        if let Some(reading) = reader_view::bar(ui, look, &title, &detail, reading, reader_view::measure(text, ui.available_width())) {
            if !active {
                app.swap();
            }
            app.set_reading(id, reading);
            return ui.ctx().request_repaint();
        }
        if reading {
            return reader_view::page(app, ui, id, pane, text);
        }
    }
    let path = app.docs.iter().find(|d| Some(d.id) == shown).filter(|d| d.machine.is_local()).and_then(|d| d.path.clone());
    let from = path.map_or(Vec::new(), |path| app.linked_from(&path).to_vec());
    if active {
        help_view::keys(app, ui.ctx());
    }
    let (breakpoints, paused) = app.docs.iter().find(|d| Some(d.id) == shown).map_or((Vec::new(), None), |d| (app.breakpoints(d).to_vec(), app.paused_line(d)));
    let App { docs, caches, syntaxes, find, memory, help, .. } = app;
    let Some(doc) = docs.iter_mut().find(|d| Some(d.id) == shown) else { return };
    let id = doc.id;
    let find = find.as_ref().filter(|_| pane != Pane::Other);
    let marks = Marks { hits: find.map_or(&[], |f| f.hits.as_slice()), current: find.and_then(|f| f.current), problems: help.marks_of(Some(doc.id)), breakpoints: &breakpoints, paused };
    let links = Links { names: &memory.names, from: &from };
    let mut seen = Seen::default();
    let go = editor::show(ui, doc, &detail, caches.entry(doc.id).or_default(), syntaxes, &marks, &links, size, pane, &mut seen);
    let ctx = ui.ctx().clone();
    if active {
        help_view::over(app, &ctx, &seen);
    }
    match go {
        Some(Go::Link(link)) => app.follow(&ctx, &link),
        Some(Go::File(path)) => app.open_at(&ctx, path, None),
        Some(Go::Run(line)) => {
            if !active {
                app.swap();
            }
            app.run_chunk(&ctx, Some(line));
        }
        Some(Go::Breakpoint(line)) => {
            app.toggle_breakpoint(&ctx, id, line);
            if active {
                app.keep_typing();
            }
        }
        Some(Go::PauseWhen(line)) => app.offer_condition(id, line),
        Some(Go::Here) if !app.active_doc().is_some_and(|d| d.focus) => app.swap(),
        Some(Go::Here) => {}
        None => {}
    }
}

// ---- On top of everything

fn palette(app: &mut App, ctx: &Context) {
    if app.palette.is_none() {
        return;
    }
    let look = theme::look(ctx);
    let choices = app.choices();
    let has_folder = app.workspace.is_some();
    let Some(palette) = &mut app.palette else { return };
    // The click that opened the palette must not close it again, and the Enter key must not choose something right away.
    let fresh = std::mem::take(&mut palette.fresh);
    let last = choices.len().saturating_sub(1);
    let (mut close, mut accept) = (false, false);
    let before = palette.selected;
    ctx.input_mut(|i| {
        close = i.consume_key(Modifiers::NONE, Key::Escape);
        accept = i.consume_key(Modifiers::NONE, Key::Enter) && !fresh;
        if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
            palette.selected += 1;
        }
        if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
            palette.selected = palette.selected.saturating_sub(1);
        }
    });
    palette.selected = palette.selected.min(last);
    let moved = palette.selected != before;
    let mut chosen = accept.then_some(palette.selected);

    let screen = ctx.content_rect();
    let width = (screen.width() - 64.0).min(640.0);
    let area = Area::new(Id::unique("palette")).order(Order::Foreground);
    let response = area.anchor(Align2::CENTER_TOP, vec2(0.0, (screen.height() * 0.13).max(16.0))).show(ctx, |ui| {
        let shadow = ui.visuals().window_shadow;
        let frame = Frame::NONE.fill(look.card).stroke(Stroke::new(1.0, look.line)).corner_radius(18.0).shadow(shadow);
        frame.show(ui, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (top, _) = ui.allocate_exact_size(vec2(width, 60.0), Sense::hover());
            theme::draw_icon(ui.painter(), top.left_center() + vec2(28.0, 0.0), Icon::Search, look.soft);
            let place = Rect::from_min_max(top.min + vec2(48.0, 0.0), top.max - vec2(20.0, 0.0));
            let mut line = row(ui, place, Layout::left_to_right(Align::Center));
            let id = Id::unique("palette box");
            let hint = if has_folder { "Find a file, or type > for commands" } else { "Find a command" };
            let hint = RichText::new(hint).color(look.soft);
            let input = TextEdit::singleline(&mut palette.query).id(id).font(theme::body(20.0)).hint_text(hint);
            let input = line.add(input.frame(Frame::NONE).desired_width(f32::INFINITY).align(Align2::LEFT_CENTER));
            if fresh || !input.has_focus() {
                input.request_focus();
                let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                let end = egui::text::CCursor::new(palette.query.chars().count());
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                state.store(ui.ctx(), id);
            }
            if input.changed() {
                palette.selected = 0;
            }
            ui.painter().hline(top.x_range(), top.bottom(), Stroke::new(1.0, look.line));
            ui.add_space(8.0);
            if choices.is_empty() {
                let text = match palette.query.chars().next() {
                    Some(':') => "Type a line number",
                    Some('>') => "No matching commands",
                    _ if !has_folder => "No matching commands",
                    _ if app.busy > 0 => "Looking for files…",
                    _ => "No matching files",
                };
                let (rect, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
                theme::write(ui.painter(), rect.left_center() + vec2(22.0, 0.0), text, theme::body(14.0), look.soft, width);
            }
            const ROW: f32 = 36.0;
            // Whole rows only.
            let height = (screen.height() * 0.52 / ROW).floor().max(2.0) * ROW;
            ScrollArea::vertical().max_height(height).show(ui, |ui| {
                for (i, (label, choice)) in choices.iter().enumerate() {
                    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    let selected = i == palette.selected;
                    describe(&row, selected, label);
                    let shape = rect.shrink2(vec2(8.0, 0.0));
                    let p = ui.painter();
                    if selected {
                        p.rect_filled(shape, 9.0, look.fill);
                    } else if row.hovered() {
                        p.rect_filled(shape, 9.0, look.hover);
                    }
                    if selected && moved {
                        row.scroll_to_me(None);
                    }
                    let shortcut = if let Choice::Run(c) = choice { keys(*c) } else { String::new() };
                    let shortcut = theme::set(p, &shortcut, theme::body(12.5), look.soft, f32::INFINITY);
                    let limit = shape.right() - 14.0 - shortcut.size().x;
                    let start = shape.left_center() + vec2(14.0, 0.0);
                    let name = if matches!(choice, Choice::File(_)) { file_name(label) } else { label };
                    let end = theme::write(p, start, name, theme::body(14.5), look.text, limit - start.x - 12.0);
                    // Files show where they are after their name.
                    let folder = label[..label.len() - name.len()].trim_end_matches('/');
                    if limit - end > 40.0 {
                        theme::write(p, pos2(end + 10.0, start.y), folder, theme::body(12.5), look.soft, limit - end - 22.0);
                    }
                    p.galley(pos2(limit, start.y - shortcut.size().y / 2.0), shortcut, look.soft);
                    if row.clicked() {
                        chosen = Some(i);
                    }
                }
            });
            ui.add_space(8.0);
        });
    });
    if let Some((_, choice)) = chosen.and_then(|i| choices.into_iter().nth(i)) {
        app.choose(ctx, choice);
    } else if close || !fresh && response.response.clicked_elsewhere() {
        app.palette = None;
        if let Some(id) = app.active {
            app.activate(id);
        }
    }
}

fn dialog(app: &mut App, ctx: &Context) {
    let Some(mut dialog) = app.dialog.take() else { return };
    let look = theme::look(ctx);
    let title_of = |app: &mut App, id| app.doc(id).map_or(String::new(), |d| d.title());
    let mut action: Option<Action> = None;
    let mut cancel = false;

    let shadow = ctx.global_style().visuals.window_shadow;
    let frame = Frame::NONE.fill(look.card).stroke(Stroke::new(1.0, look.line)).corner_radius(16.0).inner_margin(24.0).shadow(shadow);
    let dimmed = Color32::from_black_alpha(if ctx.theme() == egui::Theme::Dark { 130 } else { 60 });
    let response = Modal::new(Id::unique("dialog")).frame(frame).backdrop_color(dimmed).show(ctx, |ui| {
        let width = if matches!(dialog, Dialog::Project(_) | Dialog::Share(_) | Dialog::Deploy | Dialog::Left(_) | Dialog::Agents | Dialog::Servers | Dialog::Github(_) | Dialog::Foundry(_) | Dialog::Models(_) | Dialog::AskWho { .. } | Dialog::Wish(_) | Dialog::Card(_) | Dialog::Push(_) | Dialog::Upload(_) | Dialog::Adding(_) | Dialog::Sending(_) | Dialog::Integration(_) | Dialog::Packing(_) | Dialog::Picture(_) | Dialog::CodeHelp { .. }) { 560.0f32 } else { 440.0 };
        ui.set_width(width.min(ctx.content_rect().width() - 80.0).max(0.0));
        let heading = |ui: &mut Ui, title: &str, text: &str| {
            ui.label(RichText::new(title).font(theme::strong(17.0)));
            ui.add_space(2.0);
            ui.label(RichText::new(text).color(look.soft));
        };
        // The main action sits at the far right, with Cancel beside it and the risky one apart.
        let mut buttons = |ui: &mut Ui, main: (&str, Action), ready: bool, enter: bool, others: Vec<(&str, Kind, Action)>| {
            ui.add_space(18.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                let clicked = ui.add_enabled_ui(ready, |ui| button(ui, main.0, Kind::Main)).inner.clicked();
                if clicked || enter && ready {
                    action = Some(main.1);
                }
                cancel = button(ui, "Cancel", Kind::Plain).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    for (label, kind, act) in others {
                        if button(ui, label, kind).clicked() {
                            action = Some(act);
                        }
                    }
                });
            });
        };
        match &mut dialog {
            Dialog::Close(id) => {
                let id = *id;
                heading(ui, &format!("Save changes to {}?", title_of(app, id)), "Your changes will be lost if you don't save them.");
                let save: Action = Box::new(move |app, ctx| app.save_and_close(ctx, id));
                buttons(ui, ("Save", save), true, false, vec![("Don't Save", Kind::Danger, Box::new(move |app, _| app.remove(id)))]);
            }
            Dialog::Quit => {
                heading(ui, "Save your changes before closing?", &format!("Not saved yet: {}", app.unsaved_names().join(", ")));
                let save: Action = Box::new(|app, ctx| app.save_all_and_quit(ctx));
                buttons(ui, ("Save All", save), true, false, vec![("Don't Save", Kind::Danger, Box::new(|app, ctx| app.quit(ctx)))]);
            }
            Dialog::EndTerminal(id) => {
                let id = *id;
                heading(ui, "End what runs in this terminal?", "A program is still running in it. Closing the terminal stops it.");
                buttons(ui, ("Close Terminal", Box::new(move |app, _| app.close_terminal(id, true))), true, false, vec![]);
            }
            Dialog::EndTerminals => {
                heading(ui, "End what runs in your terminals?", &format!("Closing Chevron stops it: {}", app.working_terminals().join(", ")));
                let close: Action = Box::new(|app, ctx| {
                    app.may_end = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                });
                buttons(ui, ("Close Anyway", close), true, false, vec![]);
            }
            Dialog::CloseProject => {
                let name = app.workspace.as_ref().map_or(String::new(), |w| folder_name(&w.root).to_owned());
                let (unsaved, running) = (app.unsaved_here(), app.running_here());
                let mut lines = Vec::new();
                if !unsaved.is_empty() {
                    lines.push(format!("Not saved yet: {}", unsaved.join(", ")));
                }
                if !running.is_empty() {
                    lines.push(format!("Closing it stops what is running: {}", running.join(", ")));
                }
                heading(ui, &format!("Close {name}?"), &lines.join("\n"));
                let save: Action = Box::new(|app, ctx| app.save_all_and_leave(ctx));
                let leave = || -> Action { Box::new(|app, ctx| app.leave_project(ctx, app.rooms.front())) };
                match unsaved.is_empty() {
                    true => buttons(ui, ("Close Project", leave()), true, false, vec![]),
                    false => buttons(ui, ("Save All", save), true, false, vec![("Don't Save", Kind::Danger, leave())]),
                }
            }
            Dialog::PasteLines(text) => {
                let lines = text.trim_end().lines().count();
                heading(ui, &format!("Paste {lines} Lines?"), "This shell runs each line as soon as it arrives, before you can look at it.");
                ui.add_space(8.0);
                egui::Frame::NONE.fill(look.side).corner_radius(10.0).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for line in text.trim_end().lines().take(8).chain((lines > 8).then_some("…")) {
                        ui.add(egui::Label::new(RichText::new(line).font(theme::code(12.5))).truncate());
                    }
                });
                let text = text.clone();
                let paste: Action = Box::new(move |app, _| app.paste_into_terminal(text, true));
                buttons(ui, ("Paste", paste), true, false, vec![]);
            }
            Dialog::Conflict(id) if app.doc(*id).and_then(|d| d.path.clone()).is_some_and(|p| app.is_shared(&p)) => {
                let id = *id;
                let path = app.doc(id).and_then(|d| d.path.clone()).unwrap_or_default();
                let names: Vec<String> = app.others_in(&path).iter().map(|p| p.name.clone()).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let who = if names.is_empty() { "Someone else".to_owned() } else { together(&names) };
                let text = format!("{who} saved changes to the same lines of {} before you. Nothing is lost: Keep Both saves your version beside theirs, with your name in the file's name.", title_of(app, id));
                heading(ui, "You both changed the same lines", &text);
                let both: Action = Box::new(move |app, ctx| app.keep_both(ctx, id));
                let theirs: Action = Box::new(move |app, ctx| app.reload(ctx, id));
                let mine: Action = Box::new(move |app, ctx| app.save(ctx, id, true));
                buttons(ui, ("Keep Both", both), true, false, vec![("Use Theirs", Kind::Danger, theirs), ("Use Mine", Kind::Danger, mine)]);
            }
            Dialog::Conflict(id) => {
                let id = *id;
                let text = "Another program changed this file after you opened it. Nothing has been saved yet.";
                heading(ui, &format!("{} changed on disk", title_of(app, id)), text);
                let keep: Action = Box::new(move |app, ctx| app.save(ctx, id, true));
                let other: Action = Box::new(move |app, ctx| app.reload(ctx, id));
                buttons(ui, ("Keep My Version", keep), true, false, vec![("Use the One on Disk", Kind::Danger, other)]);
            }
            Dialog::Create { parent, folder, name } => {
                heading(ui, if *folder { "New Folder" } else { "New File" }, &format!("In {}", folder_name(parent)));
                ui.add_space(8.0);
                let hint = RichText::new("Name").color(look.soft);
                let input = TextEdit::singleline(name).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
                let input = ui.add(input.desired_width(f32::INFINITY));
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if !enter && ui.memory(|m| m.focused().is_none()) {
                    input.request_focus();
                }
                let (parent, typed, folder) = (parent.clone(), name.trim().to_owned(), *folder);
                let ready = !typed.is_empty();
                let create: Action = Box::new(move |app, ctx| app.create(ctx, &parent, &typed, folder));
                buttons(ui, ("Create", create), ready, enter, vec![]);
            }
            Dialog::Note { name, body } => {
                let project = app.project_name().map_or(String::new(), |p| format!(", linked to {p}"));
                heading(ui, "New Note", &format!("In Memory Alpha{project}"));
                ui.add_space(8.0);
                let hint = RichText::new("Name").color(look.soft);
                let input = TextEdit::singleline(name).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
                let input = ui.add(input.desired_width(f32::INFINITY));
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if !enter && ui.memory(|m| m.focused().is_none()) {
                    input.request_focus();
                }
                let typed = name.trim().to_owned();
                let taken = !typed.is_empty() && matches!(app.memory.index.follow(&typed), Some(Target::Note(_)));
                if taken {
                    ui.add_space(6.0);
                    ui.label(RichText::new("There is a note with this name already").font(theme::body(12.5)).color(look.danger));
                }
                if !body.trim().is_empty() {
                    ui.add_space(12.0);
                    ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(body.trim()).font(theme::prose(17.0)).line_height(Some(24.0)));
                    });
                }
                let text = body.clone();
                let ready = !typed.is_empty() && !taken;
                let create: Action = Box::new(move |app, ctx| app.create_note(ctx, typed, text));
                buttons(ui, ("Create Note", create), ready, enter, vec![]);
            }
            Dialog::Project(draft) => {
                ui.label(RichText::new("New Project").font(theme::strong(17.0)));
                ui.add_space(10.0);
                let enter = deploy_view::body_beside(ui, 170.0, |ui| project_fields(app, ui, look, draft));
                // Beside the button that it switches off, and not in the part that may scroll.
                if let Some(problem) = app.problem_with(draft).or(draft.trouble.clone()) {
                    ui.label(RichText::new(problem).font(theme::body(12.5)).color(look.danger));
                }
                let ready = !draft.folder_name().is_empty() && app.problem_with(draft).is_none();
                let ready = ready && (draft.kind != project::Kind::Repository || !draft.address.trim().is_empty());
                let create: Action = { let draft = draft.clone(); Box::new(move |app, ctx| app.create_project(ctx, draft)) };
                let existing: Action = Box::new(|app, ctx| app.run(ctx, Command::OpenFolder));
                buttons(ui, ("Create Project", create), ready, enter, vec![("Use Existing Folder…", Kind::Plain, existing)]);
            }
            Dialog::Team { name } => {
                heading(ui, "Team Folder", "A folder that everyone in your team can open, for example on a shared drive. Whole projects live there: you work on the same files, and see who else is in them.");
                ui.add_space(14.0);
                let folder = app.settings.team.clone();
                let label = |ui: &mut Ui, text: &str| ui.label(RichText::new(text).font(theme::body(12.5)).color(look.soft));
                if let Some(folder) = &folder {
                    label(ui, "Projects are in");
                    ui.label(RichText::new(folder).font(theme::code(12.5)));
                    if app.team.away {
                        ui.label(RichText::new("This folder cannot be reached right now").font(theme::body(12.5)).color(look.danger));
                    }
                    ui.add_space(10.0);
                }
                label(ui, "The others see you as");
                let input = TextEdit::singleline(name).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
                ui.add(input.desired_width(f32::INFINITY));
                let typed = name.clone();
                let ready = !typed.trim().is_empty();
                let choose = { let typed = typed.clone(); move |app: &mut App, ctx: &Context| { app.set_name(ctx, &typed); app.choose_team(); } };
                if folder.is_some() {
                    let done: Action = Box::new(move |app, ctx| app.set_name(ctx, &typed));
                    let stop: Action = Box::new(|app, ctx| app.leave_team(ctx));
                    buttons(ui, ("Done", done), ready, false, vec![("Change Folder…", Kind::Plain, Box::new(choose)), ("Stop Using It", Kind::Plain, stop)]);
                } else {
                    buttons(ui, ("Choose Folder…", Box::new(choose)), ready, false, vec![]);
                }
            }
            Dialog::Share(sharing) => {
                share_fields(app, ui, look, sharing);
                let go: Action = { let sharing = sharing.clone(); Box::new(move |app, ctx| app.share(ctx, sharing)) };
                let folder: Action = Box::new(|app, ctx| app.run(ctx, Command::TeamFolder));
                buttons(ui, ("Share", go), sharing.total().0 > 0, false, vec![("Team Folder…", Kind::Plain, folder)]);
            }
            Dialog::Deploy => match deploy_view::sheet(app, ui, look) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Left(entries) => match flow_view::sheet(app, ui, look, entries) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Copying => match git_view::copying(app, ui, look) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Upload(upload) => match transfer_view::upload(ui, look, upload) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Transfer => match transfer_view::moving(app, ui, look) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Arrived(arrived) => match transfer_view::arrived(ui, look, arrived) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Push(outgoing) => match git_view::sending(app, ui, look, outgoing) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Publish { address, trouble } => match git_view::publish(app, ui, look, address, trouble.as_deref()) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Branch(name) => {
                heading(ui, "New Branch", "A line of work of its own. The others keep what they have until you put it together.");
                ui.add_space(8.0);
                let hint = RichText::new("Such as: weekly-plot").color(look.soft);
                let input = TextEdit::singleline(name).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
                let input = ui.add(input.desired_width(f32::INFINITY));
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if !enter && ui.memory(|m| m.focused().is_none()) {
                    input.request_focus();
                }
                let typed = name.split_whitespace().collect::<Vec<_>>().join("-");
                let ready = !typed.is_empty();
                let create: Action = Box::new(move |app, ctx| app.switch_branch(ctx, typed, true));
                buttons(ui, ("Create Branch", create), ready, enter, vec![]);
            }
            Dialog::Adding(adding) => match services_view::adding(app, ui, look, adding) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Sending(sending) => match services_view::sending(app, ui, look, sending) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Integration(setup) => match integrations_view::sheet(app, ui, look, setup) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Meeting(meeting) => match errand_view::meeting(app, ui, look, meeting) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Packing(packing) => match errand_view::packing(app, ui, look, packing) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Picture(picture) => match guide_view::sheet(ui, look, picture) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Card(card) => match board_view::sheet(app, ui, look, card) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Server(door) => match server_view::sheet(app, ui, look, door) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Servers => match steady_view::sheet(app, ui, look) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Github(joining) => match hub_view::sheet(app, ui, look, joining) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Models(joining) => match models_view::sheet(app, ui, look, joining) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Foundry(joining) => match foundry_view::sheet(app, ui, look, joining) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::SaveThere { id, path } => match server_view::save_there(app, ui, look, *id, path) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Condition(to) => match debug_view::condition(ui, look, to) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Wish(wish) => match planner_view::sheet(app, ui, look, wish) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::AskWho { plan } => match connect_view::who(app, ui, look, plan) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Agents => match connect_view::sheet(app, ui, look) {
                Reaction::Nothing => {}
                Reaction::Close => cancel = true,
                Reaction::Do(act) => action = Some(act),
            },
            Dialog::Rename(renaming) => {
                heading(ui, &format!("Rename {}", renaming.old), "Changes the name everywhere in this project where the code means the same thing.");
                let enter = help_view::rename_fields(ui, look, renaming);
                let ready = !renaming.asked && !renaming.new.trim().is_empty() && renaming.new.trim() != renaming.old;
                let rename: Action = { let renaming = renaming.clone(); Box::new(move |app, ctx| app.rename(ctx, renaming)) };
                buttons(ui, ("Rename", rename), ready, enter, vec![]);
            }
            Dialog::CodeHelp { language, trouble } => {
                let language = *language;
                const ABOUT: &str = "It offers names while you type, marks mistakes, explains functions, finds where they are used, and tidies up.";
                let what = match (language, &app.help.step) {
                    (Tongue::Rust, Step::GetRust) => {
                        heading(ui, "Rust is not on this computer", "Code help for Rust is a part of Rust itself, which needs no administrator. Install it from its own page, and try again.");
                        let get: Action = Box::new(|app, ctx| {
                            app.dialog = None;
                            ctx.open_url(egui::OpenUrl::new_tab("https://rustup.rs"));
                        });
                        return buttons(ui, ("Get Rust", get), true, false, vec![]);
                    }
                    (Tongue::Rust, Step::Agree) => {
                        heading(ui, "Start code help for Rust?", ABOUT);
                        help_view::agree_fields(ui, look);
                        return buttons(ui, ("Start", Box::new(|app, ctx| app.agree_to_analyzer(ctx))), true, false, vec![]);
                    }
                    (Tongue::Rust, Step::Add(_)) => "This adds rust-analyzer and the source code of Rust's own library.",
                    (Tongue::R, _) => "This installs languageserver, lintr and styler.",
                    (Tongue::Python, _) => "This installs python-lsp-server, pyflakes and black.",
                };
                heading(ui, &format!("Set up code help for {}?", language.name()), &format!("{ABOUT} {what}"));
                help_view::install_fields(app, ui, look, language, trouble.as_deref());
                let ready = app.help.installing.is_none() && !(language == Tongue::Rust && app.help.step == Step::Add(None));
                buttons(ui, ("Install", Box::new(move |app, ctx| {
                    app.dialog = Some(Dialog::CodeHelp { language, trouble: None });
                    app.install_help(ctx, language);
                })), ready, false, vec![]);
            }
            Dialog::Start(starting) => {
                let name = starting.language.name();
                let choosing = starting.code.is_empty();
                if let Some(host) = starting.host.clone() {
                    let title = if choosing { format!("Which {name} should run your code?") } else { format!("Start {name} on {host}?") };
                    let what = if starting.programs.is_empty() { format!("{name} was not found there. If you know where it is, enter its path.") } else { "This program will run your code on the server, in the open folder. It stays open, so that your variables stay too. Keys from Integrations stay on this computer.".into() };
                    heading(ui, &title, &what);
                    ui.add_space(10.0);
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| programs(ui, look, starting));
                    ui.add_space(8.0);
                    let hint = if starting.language == Language::R { "/opt/R/4.5.1/bin/R" } else { "/opt/python/3.13.1/bin/python3" };
                    let hint = RichText::new(format!("Another one, such as {hint}")).color(look.soft).font(theme::body(13.5));
                    let input = TextEdit::singleline(&mut starting.typed).hint_text(hint).font(theme::code(12.5)).margin(Margin::symmetric(12, 9));
                    let input = ui.add(input.desired_width(f32::INFINITY));
                    let typed = starting.typed.trim();
                    let enter = ui.input(|i| {
                        let answer = |e: &egui::Event| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none());
                        i.events.iter().any(answer)
                    }) && (input.lost_focus() || !input.has_focus());
                    let ready = if typed.is_empty() { !starting.programs.is_empty() } else { typed.starts_with('/') };
                    let start: Action = { let starting = starting.clone(); Box::new(move |app, ctx| app.start(ctx, starting)) };
                    let label = if choosing { "Use This One".to_owned() } else { format!("Start {name}") };
                    buttons(ui, (&label, start), ready, enter, vec![]);
                } else if starting.programs.is_empty() {
                    let site = if starting.language == Language::R { "cran.r-project.org" } else { "python.org" };
                    let text = format!("Install it from {site} and try again. If you have it already, show Chevron where it is.");
                    heading(ui, &format!("{name} was not found on this computer"), &text);
                    let look: Action = { let starting = starting.clone(); Box::new(move |app, _| app.look_elsewhere(starting)) };
                    buttons(ui, ("Choose Program…", look), true, false, vec![]);
                } else {
                    let folder = app.workspace.as_ref().map_or("the folder of this file".into(), |w| format!("the folder {}", folder_name(&w.root)));
                    if choosing && app.checks.wanted.is_some() {
                        heading(ui, &format!("Which {name} should run the tests?"), &format!("They run on a copy of {folder}. The same program runs your code from now on."));
                    } else {
                        let title = if choosing { format!("Which {name} should run your code?") } else { format!("Start {name}?") };
                        heading(ui, &title, &format!("This program will run your code in {folder}. It stays open, so that your variables stay too."));
                    }
                    ui.add_space(10.0);
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| programs(ui, look, starting));
                    // Holding down the keys that ran the code must not answer the question as well.
                    let enter = ui.input(|i| {
                        let answer = |e: &egui::Event| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none());
                        i.events.iter().any(answer)
                    });
                    let start: Action = { let starting = starting.clone(); Box::new(move |app, ctx| app.start(ctx, starting)) };
                    let look: Action = { let starting = starting.clone(); Box::new(move |app, _| app.look_elsewhere(starting)) };
                    let label = if choosing { "Use This One".to_owned() } else { format!("Start {name}") };
                    buttons(ui, (&label, start), true, enter, vec![("Choose Another…", Kind::Plain, look)]);
                }
            }
        }
    });
    if let Some(action) = action {
        action(app, ctx);
    } else if !cancel && !response.should_close() {
        app.dialog = Some(dialog);
    } else if matches!(dialog, Dialog::Team { .. }) && std::mem::take(&mut app.team.sharing_next) {
        // Changed their mind about sharing.
    } else if matches!(dialog, Dialog::Start(_)) && let Some(next) = app.results.next.take() {
        app.offer(next);
    } else if matches!(dialog, Dialog::PasteLines(_) | Dialog::EndTerminal(_)) && let Some(terminal) = app.terminal() {
        terminal.focus = true;
    } else if matches!(dialog, Dialog::Server(_)) {
        app.stop_connecting();
    } else if matches!(dialog, Dialog::Github(_)) {
        app.leave_github();
    } else if matches!(dialog, Dialog::Foundry(_)) {
        app.leave_foundry();
    } else if matches!(dialog, Dialog::Models(_)) {
        app.leave_models();
    } else if let Dialog::SaveThere { id, .. } = dialog {
        app.save_no_more(id);
        app.activate(id);
    } else if matches!(dialog, Dialog::Deploy) {
        app.leave_deploy();
        if let Some(id) = app.active {
            app.activate(id);
        }
    } else if let Some(id) = app.active {
        app.activate(id);
    }
}

/// Exactly what the others will get, and what stays here.
fn share_fields(app: &App, ui: &mut Ui, look: &Look, sharing: &mut Sharing) {
    let (count, size) = sharing.total();
    let name = folder_name(&sharing.from).to_owned();
    ui.label(RichText::new(format!("Share {name} with Your Team")).font(theme::strong(17.0)));
    ui.add_space(2.0);
    let files = if count == 1 { "1 file".to_owned() } else { format!("{count} files") };
    let text = format!("Copies {files} ({}) to the team's folder and opens the copy. Your own project stays as it is.", how_large(size));
    ui.label(RichText::new(text).color(look.soft));
    ui.add_space(6.0);
    let folder = app.settings.team.clone().unwrap_or_default();
    ui.label(RichText::new(crate::machine::Machine::Local.join(&folder, &name)).font(theme::code(12.5)));
    let data = sharing.data();
    if data > 0 {
        ui.add_space(12.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
        ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
        theme::write(ui.painter(), line.left_center() - vec2(0.0, 1.0), "Leave out data and results", theme::strong(13.5), look.text, line.width() - 60.0);
        if sharing.kept {
            theme::write(ui.painter(), line.right_center() - vec2(42.0, 1.0), "Always", theme::body(13.5), look.soft, 60.0);
        } else if theme::switch(ui, pos2(line.right() - 19.0, line.center().y), sharing.careful, "Leave out data and results").clicked() {
            sharing.careful ^= true;
        }
        if !sharing.careful && !sharing.kept {
            let text = if data == 1 { "1 file that may hold data goes along. Everyone who can open the folder can read it.".to_owned() } else { format!("{data} files that may hold data go along. Everyone who can open the folder can read them.") };
            ui.label(RichText::new(text).font(theme::body(12.5)).color(look.danger));
        }
    }
    if !sharing.remarks.is_empty() {
        ui.add_space(8.0);
        for remark in sharing.remarks.iter().take(3) {
            ui.label(RichText::new(remark).font(theme::body(12.5)).color(look.danger));
        }
        if sharing.remarks.len() > 3 {
            ui.label(RichText::new(format!("The same goes for {} more.", sharing.remarks.len() - 3)).font(theme::body(12.5)).color(look.danger));
        }
    }
    let left = sharing.left_out();
    if !left.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new("Stays with you").font(theme::body(12.5)).color(look.soft));
        ScrollArea::vertical().id_salt("left out").max_height(120.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            for name in left.iter().take(200) {
                ui.label(RichText::new(*name).font(theme::code(12.0)));
            }
            if left.len() > 200 {
                ui.label(RichText::new(format!("and {} more", left.len() - 200)).font(theme::body(12.0)).color(look.soft));
            }
        });
    }
}

/// Everything a new project needs, on one page. Returns whether Enter was pressed.
fn project_fields(app: &mut App, ui: &mut Ui, look: &Look, draft: &mut Draft) -> bool {
    let mut enter = false;
    let mut field = |ui: &mut Ui, text: &mut String, hint: &str, first: bool| {
        let hint = RichText::new(hint).color(look.soft);
        let input = TextEdit::singleline(text).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
        let input = ui.add(input.desired_width(f32::INFINITY));
        enter |= input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if first && ui.memory(|m| m.focused().is_none()) && !ui.input(|i| i.key_pressed(Key::Enter)) {
            input.request_focus();
        }
    };
    let copy = draft.kind == project::Kind::Repository;
    if copy {
        let hint = format!("The address of its page, such as {}/team/project", app.usual_host());
        field(ui, &mut draft.address, &hint, true);
        ui.add_space(4.0);
        let name = draft.folder_name();
        field(ui, &mut draft.name, if name.is_empty() { "Name" } else { &name }, false);
    } else {
        field(ui, &mut draft.name, "Name", true);
        ui.add_space(4.0);
        field(ui, &mut draft.about, "What is it for? One sentence helps you and your agents later.", false);
    }
    ui.add_space(4.0);
    field(ui, &mut draft.goal, "What should be ready first? This becomes the first milestone.", false);
    if let Some(agent) = app.agent_at_hand().filter(|_| draft.request.is_none()) {
        ui.add_space(6.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let (text, on) = (format!("{agent} proposes epics and tasks for it"), app.settings.plan_projects);
        theme::write(ui.painter(), line.left_center() + vec2(2.0, 0.0), &text, theme::body(13.5), look.text, line.width() - 60.0);
        if theme::switch(ui, pos2(line.right() - 19.0, line.center().y), on, &text).on_hover_text("You see the plan on the board, and choose what is added").clicked() {
            app.settings.plan_projects = !on;
            app.save_settings(ui.ctx());
        }
        ui.add_space(6.0);
    } else {
        ui.add_space(12.0);
    }

    // What kind on the left, and exactly what that creates on the right.
    let tall = if ui.ctx().content_rect().height() < 700.0 { 38.0 } else { 48.0 };
    let kinds = project::Kind::ALL.len() as f32;
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall * kinds + 4.0 * (kinds - 1.0)), Sense::hover());
    let (left, right) = area.split_left_right_at_x(area.left() + area.width() * 0.46);
    for (i, kind) in project::Kind::ALL.into_iter().enumerate() {
        let rect = Rect::from_min_size(left.min + vec2(0.0, i as f32 * (tall + 4.0)), vec2(left.width() - 14.0, tall));
        let response = ui.interact(rect, ui.scope_id().with(("kind", i)), Sense::click());
        let chosen = draft.kind == kind;
        describe(&response, chosen, kind.name());
        let p = ui.painter();
        p.rect_filled(rect, 10.0, if chosen { look.fill } else if response.hovered() || response.has_focus() { look.hover } else { look.side });
        theme::write(p, rect.left_center() + vec2(14.0, -9.0), kind.name(), theme::strong(13.5), look.text, rect.width() - 24.0);
        theme::write(p, rect.left_center() + vec2(14.0, 9.5), kind.about(), theme::body(12.0), look.soft, rect.width() - 24.0);
        if response.clicked() {
            (draft.kind, draft.trouble) = (kind, None);
        }
    }
    if copy {
        about_copy(app, ui, look, draft, right);
    }
    let parts = draft.shown();
    let list = ui.interact(right, ui.scope_id().with("preview"), Sense::hover());
    if !copy {
        list.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Creates {}", parts.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", "))));
    }
    let step = (right.height() / parts.len().max(8) as f32).min(20.0);
    for (i, (name, about)) in parts.iter().enumerate() {
        let at = pos2(right.left() + 6.0, right.top() + 10.0 + i as f32 * step);
        let room = if about.is_empty() { right.width() - 6.0 } else { 72.0 };
        theme::write(ui.painter(), at, name, theme::code(12.0), look.soft, room);
        theme::write(ui.painter(), at + vec2(80.0, 0.0), about, theme::body(12.5), look.soft, right.width() - 86.0);
    }

    ui.add_space(10.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    if copy {
        // The others get a copy of their own from the same place.
        draft.shared = false;
        theme::write(ui.painter(), line.left_center(), "Your team shares it on GitHub. Everyone has a copy of their own.", theme::body(13.0), look.soft, line.width());
    } else {
        theme::write(ui.painter(), line.left_center(), "Share it with my team", theme::body(13.5), look.text, line.width() - 60.0);
    }
    if !copy && theme::switch(ui, pos2(line.right() - 19.0, line.center().y), draft.shared, "Share it with my team").clicked() {
        draft.shared ^= true;
        if draft.shared && app.settings.team.is_none() {
            app.choose_team();
        }
    }
    if draft.shared && app.settings.team.is_none() && app.pick.is_none() && app.picker.is_none() {
        // No folder was chosen after all.
        draft.shared = false;
    }
    let folder = app.home_of(draft);
    let (line, place) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    place.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Goes in {folder}")));
    let mut change = row(ui, line.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
    let hint = if draft.shared { "Use another folder for the projects of your team" } else { "Keep all new projects in another folder" };
    if quiet(&mut change, look, "Change…").on_hover_text(hint).clicked() {
        app.pick = Some(if draft.shared { Pick::Team } else { Pick::Home });
    }
    let limit = change.min_rect().left() - 10.0;
    let end = theme::write(ui.painter(), line.left_center(), "Goes in", theme::body(13.0), look.soft, 80.0);
    theme::write(ui.painter(), pos2(end + 8.0, line.center().y), &folder, theme::code(12.0), look.text, limit - end - 8.0);
    enter
}

/// What happens when a project is copied, beside the choice of what kind it is.
fn about_copy(app: &App, ui: &mut Ui, look: &Look, draft: &Draft, area: Rect) {
    // A part of its own: the space for it is already taken, whatever the text needs.
    let mut ui = ui.new_child(UiBuilder::new().max_rect(area.with_min_x(area.left() + 6.0)));
    ui.add_space(6.0);
    if let Ok(from) = Repository::parse(&draft.address, &app.usual_host()) {
        ui.add(Label::new(RichText::new(from.place()).font(theme::code(12.0))).truncate());
        ui.add_space(6.0);
    }
    for text in ["You get every file, and the history of all versions.", "If you have to sign in, Git opens a window of its own. Chevron never sees your password."] {
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
        ui.add_space(6.0);
    }
}

/// The programs to choose from, with their full paths, so that it is clear what will start.
fn programs(ui: &mut Ui, look: &Look, starting: &mut Starting) {
    ui.spacing_mut().item_spacing.y = 4.0;
    for (i, path) in starting.programs.iter().enumerate() {
        let width = ui.available_width();
        let galley = ui.painter().layout(path.clone(), theme::code(12.5), look.text, width - 46.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y + 18.0), Sense::click());
        let chosen = i == starting.chosen;
        describe(&response, chosen, path);
        let p = ui.painter();
        p.rect_filled(rect, 9.0, if chosen { look.fill } else if response.hovered() { look.hover } else { look.side });
        let dot = pos2(rect.left() + 18.0, rect.top() + 17.0);
        if chosen {
            p.circle_filled(dot, 6.0, look.accent);
            p.circle_filled(dot, 2.3, look.on_accent);
        } else {
            p.circle_stroke(dot, 5.5, Stroke::new(1.2, look.soft));
        }
        p.galley(pos2(rect.left() + 34.0, rect.top() + 9.0), galley, look.text);
        if response.clicked() {
            starting.chosen = i;
        }
    }
}

fn dial(app: &mut App, ctx: &Context) {
    let Some(dial) = &mut app.dial else { return };
    let look = theme::look(ctx);
    let now = ctx.input(|i| i.time);
    let since = *dial.since.get_or_insert(now);
    // Any key or click skips it. Keys still reach the editor.
    let skip = now > since && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })));
    let Some((ring, opacity)) = fx::dial((now - since) as f32).filter(|_| !skip) else {
        app.dial = None;
        return;
    };
    let screen = ctx.content_rect();
    let area = Area::new(Id::unique("dial")).order(Order::Foreground).fixed_pos(screen.min).constrain(false);
    let clicked = area.show(ctx, |ui| {
        let (_, response) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.set_opacity(opacity);
        let p = ui.painter();
        p.rect_filled(screen, 0.0, look.page);
        let radius = (screen.size().min_elem() * 0.27).max(60.0);
        let centre = screen.center() - vec2(0.0, 36.0);
        fx::ring(p, centre, radius, look, &ring);
        p.text(pos2(centre.x, centre.y + radius * 1.1 + 40.0), Align2::CENTER_CENTER, &dial.name, theme::title(40.0), look.text);
        response.clicked()
    });
    if clicked.inner {
        app.dial = None;
    }
    ctx.request_repaint();
}
