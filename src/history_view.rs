//! The page with what agents proposed and what the user decided.

use chrono::{Local, NaiveDate};
use eframe::egui::{
    Align, Align2, Color32, Frame, Id, Key, Label, Layout, Painter, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2,
};

use crate::agent_view::lines;
use crate::app::App;
use crate::board_view::segments;
use crate::document::file_name;
use crate::explorer::name_of;
use crate::flow_view::day;
use crate::history::{Decision, Entry, Sort};
use crate::memory::same_path;
use crate::memory_view::plural;
use crate::theme::{self, Icon, Look, describe};
use crate::view::{Action, quiet, row};

const HEIGHT: f32 = 54.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let area = ui.available_rect_before_wrap();
    let side = if area.width() < 760.0 { 16.0 } else { 30.0 };
    let column = area.shrink2(vec2(f32::min(side, area.width() / 2.0), 0.0));
    let mut page = ui.new_child(UiBuilder::new().max_rect(column).layout(Layout::top_down(Align::Min)));
    page.spacing_mut().item_spacing.y = 0.0;
    let ui = &mut page;
    top(app, ui, look);
    list(app, ui, look, &mut actions);
    for action in actions {
        action(app, &ctx);
    }
    if app.past.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

fn top(app: &mut App, ui: &mut Ui, look: &Look) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 88.0), Sense::hover());
    let mut end = rect.right();
    if app.workspace.is_some() && rect.width() > 480.0 {
        let place = Rect::from_min_size(pos2(rect.right() - 230.0, rect.top() + 24.0), vec2(230.0, 32.0));
        let names = [("This Project", "Decisions in this project".to_owned()), ("All Projects", "Decisions in all projects".to_owned())];
        if let Some(i) = segments(ui, look, place, &names, usize::from(app.past.everywhere)) {
            (app.past.everywhere, app.past.open) = (i == 1, None);
        }
        end = place.left() - 12.0;
    }
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 40.0), "History", theme::title(36.0), look.text, end - rect.left());
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 72.0), "What agents proposed, and what you decided. It stays on this computer.", theme::body(13.0), look.soft, rect.width());

    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(720.0), 40.0), Sense::hover());
    ui.painter().rect_filled(rect, 11.0, look.side);
    theme::draw_icon(ui.painter(), rect.left_center() + vec2(18.0, 0.0), Icon::Search, look.soft);
    let mut inside = row(ui, Rect::from_min_max(pos2(rect.left() + 34.0, rect.top()), rect.max - vec2(8.0, 0.0)), Layout::left_to_right(Align::Center));
    let hint = RichText::new("A file, an agent, a task or a word from the reasons").color(look.soft);
    let input = TextEdit::singleline(&mut app.past.query).id(Id::unique("history box")).hint_text(hint).frame(Frame::NONE).desired_width(f32::INFINITY);
    let response = inside.add(input.align(Align2::LEFT_CENTER));
    if response.changed() {
        app.past.open = None;
    }
    if std::mem::take(&mut app.past.focus) {
        response.request_focus();
    }
    ui.add_space(10.0);
}

fn list(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let past = &app.past;
    let words: Vec<String> = past.query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let root = app.past_of();
    let here = |e: &Entry| root.as_ref().is_none_or(|r| same_path(&e.root, r));
    let all: Vec<(usize, &Entry)> = past.entries.iter().enumerate().filter(|(_, e)| here(e) && e.is_about(&words)).collect();
    if all.is_empty() {
        if past.loaded {
            ui.add_space(14.0);
            let text = if past.entries.iter().any(here) { "Nothing like this." } else { "Nothing yet. What you accept or reject is written down here." };
            ui.add(Label::new(RichText::new(text).font(theme::prose(20.0)).color(look.soft)).wrap());
        }
        return;
    }
    ScrollArea::vertical().id_salt("history").auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let today = Local::now().date_naive();
        let mut last: Option<NaiveDate> = None;
        for (i, entry) in all {
            let Some(time) = entry.time() else { continue };
            if last.replace(time.date_naive()) != Some(time.date_naive()) {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
                theme::write(ui.painter(), pos2(line.left(), line.bottom() - 13.0), &day(time.date_naive(), today), theme::strong(12.5), look.soft, line.width());
            }
            let open = past.open == Some(i);
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click());
            describe(&response, open, &format!("{}, {}, {}", entry.name, entry.decided(), entry.agent));
            if ui.is_rect_visible(rect) {
                paint(ui.painter(), look, rect, entry, root.is_none(), &time.format("%-I:%M %p").to_string(), response.hovered() || response.has_focus());
            }
            if response.clicked() {
                actions.push(Box::new(move |app, _| app.past.open = Some(i).filter(|_| !open)));
            }
            if open {
                details(app, ui, look, entry, i, actions);
            }
        }
        ui.add_space(30.0);
    });
}

fn paint(p: &Painter, look: &Look, rect: Rect, entry: &Entry, everywhere: bool, time: &str, hot: bool) {
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    if hot {
        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 0.0, look.hover);
    }
    // What was accepted is there, and what was not has faded.
    let ink = if entry.decision == Decision::Accepted { look.text } else { look.soft };
    let y = rect.top() + 19.0;
    let left = |right: f32, text: &str, font, colour: Color32| {
        let galley = theme::set(p, text, font, colour, f32::INFINITY);
        let at: Pos2 = pos2(right - galley.size().x, y - galley.size().y / 2.0);
        p.galley(at, galley, colour);
        at.x
    };
    left(rect.right() - 4.0, time, theme::body(12.0), look.soft);
    let mut end = left(rect.right() - 74.0, entry.decided(), theme::body(13.0), ink).min(rect.right() - 150.0) - 14.0;
    if entry.sort != Sort::Plan && rect.width() > 460.0 {
        for (sign, n, colour) in [("−", entry.removed, look.danger), ("+", entry.added, look.code.string)] {
            if n > 0 {
                end = left(end, &format!("{sign}{n}"), theme::strong(12.0), colour) - 6.0;
            }
        }
    }
    let x = theme::write(p, pos2(rect.left(), y), file_name(&entry.name), theme::strong(14.0), ink, end - rect.left() - 10.0);
    let what = match (entry.sort, entry.name.rsplit_once('/')) {
        (Sort::NewFile, Some((folder, _))) => format!("New file in {}", folder.replace('/', " › ")),
        (Sort::NewFile, None) => "New file".into(),
        (Sort::Note, _) => "Note for Memory Alpha".into(),
        (Sort::Change, Some((folder, _))) => folder.replace('/', " › "),
        _ => String::new(),
    };
    if end - x > 40.0 {
        theme::write(p, pos2(x + 9.0, y), &what, theme::body(12.5), look.soft, end - x - 20.0);
    }
    let mut facts = vec![entry.agent.clone()];
    if everywhere {
        facts.push(name_of(&entry.root).to_owned());
    }
    if let Some((key, title)) = &entry.task {
        facts.push(format!("{key} {title}").trim_end().to_owned());
    }
    facts.extend(entry.checks.clone());
    theme::write(p, pos2(rect.left(), rect.top() + 38.0), &facts.join("  ·  "), theme::body(12.5), look.soft, rect.width() - 4.0);
}

fn details(app: &App, ui: &mut Ui, look: &Look, entry: &Entry, index: usize, actions: &mut Vec<Action>) {
    ui.add_space(4.0);
    for why in &entry.why {
        ui.add(Label::new(RichText::new(why).font(theme::prose(17.0)).line_height(Some(23.0))).wrap());
        ui.add_space(8.0);
    }
    if let Decision::Unfit(why) = &entry.decision {
        ui.add(Label::new(RichText::new(why).font(theme::body(13.0)).color(look.soft)).wrap());
        ui.add_space(8.0);
    }
    let size = app.settings.font_size;
    lines(ui, look, &format!("history {index}"), &entry.shown(), size, entry.decision != Decision::Accepted);
    let missing = match entry.sort {
        Sort::Plan => 0,
        _ => (entry.added + entry.removed).saturating_sub(entry.lines.iter().filter(|l| matches!(l.0, '+' | '-')).count()),
    };
    if missing > 0 {
        ui.add_space(6.0);
        ui.label(RichText::new(format!("{} more are not kept.", plural(missing, "changed line"))).font(theme::body(12.5)).color(look.soft));
    }
    if !entry.meets.is_empty() {
        ui.add_space(6.0);
        ui.add(Label::new(RichText::new(format!("Meets {}", crate::board::met(&entry.meets))).font(theme::body(12.5)).color(look.soft)).wrap());
    }
    ui.add_space(6.0);
    let (place, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    // The words begin where the text above them does.
    let inside = &mut row(ui, place.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
    inside.spacing_mut().item_spacing.x = 2.0;
    if matches!(entry.sort, Sort::Change | Sort::NewFile) {
        // A file on a server can be opened while its project is.
        if let Some(folder) = app.folder_of(&entry.root).filter(|f| f.is_local() || app.is_open_here(&entry.root)) {
            let path = folder.path(&entry.name);
            if quiet(inside, look, "Open File").clicked() {
                actions.push(Box::new(move |app, ctx| app.open_at(ctx, path, None)));
            }
        }
    }
    // Tasks can be opened only on the board of the open project.
    if let Some((key, _)) = entry.task.as_ref().filter(|(key, _)| same_path(&app.planning.root, &entry.root) && app.planning.board.get(key).is_some()) {
        let key = key.clone();
        if quiet(inside, look, &format!("Open {key}")).clicked() {
            actions.push(Box::new(move |app, ctx| {
                app.show_board(ctx);
                app.open_card(&key);
            }));
        }
    }
    ui.add_space(16.0);
}
