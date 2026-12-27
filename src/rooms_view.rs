//! Draws the tabs of the projects that are open side by side, and the list to open one more.

use eframe::egui::{self, Align, Color32, Frame, Id, Layout, Panel, Popup, Rect, RichText, ScrollArea, Sense, Ui, pos2, vec2};

use crate::app::{App, Command};
use crate::memory::same_path;
use crate::rooms::{Doing, Tab};
use crate::theme::{self, Icon, Look, describe, icon_button};
use crate::view::{Action, folder_name, keys_here, menu_item, row};

/// Height of the row above everything else.
const HIGH: f32 = 36.0;

/// One tab for each project. With a single one there is nothing to choose, so the row is not there.
pub fn tabs(app: &mut App, ui: &mut Ui) {
    if !app.rooms.has_several() {
        return;
    }
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let tabs = app.project_tabs();
    Panel::top("open projects").exact_size(HIGH).show_separator_line(false).frame(Frame::NONE.fill(look.side)).show(ui, |ui| {
        let area = ui.max_rect().shrink2(vec2(10.0, 0.0));
        let mut right = row(ui, area, Layout::right_to_left(Align::Center));
        let add = icon_button(&mut right, Icon::Add, "Open Another Project");
        Popup::menu(&add).show(|ui| {
            ui.set_min_width(210.0);
            known(app, ui, &mut actions);
            ui.separator();
            for command in [Command::NewProject, Command::CopyProject, Command::OpenFolder, Command::OpenServer] {
                if menu_item(ui, command) {
                    actions.push(Box::new(move |app, ctx| app.run(ctx, command)));
                }
            }
        });
        add.on_hover_text("Open Another Project");
        let rest = Rect::from_min_max(area.min, pos2(right.min_rect().left() - 8.0, area.bottom()));
        let space = rest.width() as i32;
        let mut list = row(ui, rest, Layout::top_down(Align::Min));
        ScrollArea::horizontal().id_salt("open projects").auto_shrink([false, true]).show(&mut list, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (i, one) in tabs.iter().enumerate() {
                    tab(ui, look, i, one, space, &mut actions);
                }
            });
        });
    });
    for action in actions {
        action(app, &ctx);
    }
}

fn tab(ui: &mut Ui, look: &Look, number: usize, one: &Tab, space: i32, actions: &mut Vec<Action>) {
    // Measured at the heavier weight, so that nothing moves when another one comes to the front.
    let width = theme::set(ui.painter(), &one.name, theme::strong(13.0), look.text, 220.0).size().x;
    let (rect, tab) = ui.allocate_exact_size(vec2(width + 54.0, HIGH), Sense::click());
    let words = one.doing.words();
    describe(&tab, one.front, &if words.is_empty() { one.name.clone() } else { format!("{}, {words}", one.name) });
    let cross = Rect::from_center_size(pos2(rect.right() - 15.0, rect.center().y), vec2(20.0, 20.0));
    let close = ui.interact(cross, tab.id.with("close"), Sense::click());
    describe(&close, false, &format!("Close Project {}", one.name));
    let over = tab.hovered() || close.hovered() || tab.has_focus() || close.has_focus();
    let p = ui.painter();
    let shape = Rect::from_center_size(rect.center(), vec2(rect.width(), 27.0));
    p.rect_filled(shape, 8.0, if one.front { look.fill } else if over { look.fill.gamma_multiply(0.55) } else { Color32::TRANSPARENT });
    let dot = match one.doing {
        Doing::Nothing => None,
        Doing::Done => Some(look.soft),
        Doing::Working => Some(look.working),
        Doing::Waits => Some(look.spark),
    };
    if let Some(colour) = dot {
        p.circle_filled(rect.left_center() + vec2(13.0, 0.0), 3.0, colour);
    }
    let (font, colour) = if one.front { (theme::strong(13.0), look.text) } else { (theme::body(13.0), look.soft) };
    theme::write(p, rect.left_center() + vec2(24.0, 0.0), &one.name, font, colour, 220.0);
    if over {
        if close.hovered() || close.has_focus() {
            p.circle_filled(cross.center(), 9.0, look.line);
        }
        theme::draw_icon(p, cross.center(), Icon::Close, look.soft);
    }
    if one.front && theme::changed(ui.ctx(), "project in view", (one.id, space)) {
        ui.scroll_to_rect(rect, None);
    }
    let id = one.id;
    if close.clicked() || tab.middle_clicked() {
        actions.push(Box::new(move |app, ctx| app.close_project(ctx, id)));
    } else if tab.clicked() {
        // The one in front may be covered by a page about all projects.
        actions.push(Box::new(move |app, ctx| if app.rooms.front() == id { app.hide_shared_pages() } else { app.go_to(ctx, id) }));
    }
    tab.on_hover_ui(|ui| {
        ui.label(RichText::new(&one.path));
        for note in &one.notes {
            ui.label(RichText::new(note).color(look.soft));
        }
        if number < 9 {
            ui.label(RichText::new(keys_here(&format!("Ctrl+{}", number + 1))).color(look.soft));
        }
    });
}

/// The projects that Chevron knows, for a menu. Those that are open already say so.
pub fn known(app: &App, ui: &mut Ui, actions: &mut Vec<Action>) {
    let root = app.workspace.as_ref().map(|w| w.root.clone()).unwrap_or_default();
    for path in app.known_projects().into_iter().filter(|p| app.host().is_some() || !same_path(p, &root)).take(12) {
        let name = egui::Button::new(folder_name(&path));
        let open = app.room_of(&crate::machine::Machine::Local, &path).is_some();
        let name = if open { name.shortcut_text("Open") } else if app.is_shared(&path) { name.shortcut_text("Team") } else { name };
        if ui.add(name).on_hover_text(&path).clicked() {
            actions.push(Box::new(move |app, ctx| app.open_folder(ctx, path)));
        }
    }
    for spot in app.settings.servers.iter().filter(|s| app.host() != Some(&s.host) || s.folder != root).take(5).cloned() {
        if ui.add(egui::Button::new(folder_name(&spot.folder)).shortcut_text(&spot.host)).on_hover_text(&spot.folder).clicked() {
            actions.push(Box::new(move |app, ctx| app.return_to(ctx, spot)));
        }
    }
}

/// The place of something that each project has for itself, such as how far its list is scrolled.
pub fn own(app: &App, name: &str) -> Id {
    Id::unique((name, app.rooms.front()))
}
