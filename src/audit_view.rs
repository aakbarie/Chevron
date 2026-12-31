//! The page with the audit log: what happened, who did it, and whether the log is still as it was written.

use chrono::{Local, NaiveDate};
use eframe::egui::{Align, Align2, Button, Color32, Context, Frame, Id, Key, Label, Layout, Painter, Popup, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2};
use serde_json::Value;

use crate::app::{App, Pick};
use crate::audit::{Checked, Entry, Sort, how_many};
use crate::audited::{PIECE, Since};
use crate::board_view::segments;
use crate::explorer::name_of;
use crate::explorer_view::how_large;
use crate::flow_view::day;
use crate::theme::{self, Icon, Kind, Look, describe};
use crate::view::{Action, quiet, row};

const HEIGHT: f32 = 50.0;
/// Below this, the page has room for one thing next to another only if both are short.
const NARROW: f32 = 560.0;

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
    if let Some(why) = &app.audit.unreadable {
        ui.add(Label::new(RichText::new(format!("The audit log cannot be read: {why}")).font(theme::body(13.5)).color(look.danger)).wrap());
    } else if app.audit.loaded && !app.audit.found.begun {
        welcome(ui, look, &mut actions);
    } else if app.audit.loaded {
        controls(app, ui, look, &mut actions);
        list(app, ui, look, &mut actions);
    }
    for action in actions {
        action(app, &ctx);
    }
    if app.audit.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

fn top(app: &mut App, ui: &mut Ui, look: &Look) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 88.0), Sense::hover());
    let mut end = rect.right();
    if app.workspace.is_some() && app.audit.found.begun && rect.width() > 480.0 {
        let place = Rect::from_min_size(pos2(rect.right() - 230.0, rect.top() + 24.0), vec2(230.0, 32.0));
        let names = [("All Projects", "Entries about all projects, and about Chevron itself".to_owned()), ("This Project", "Entries about this project".to_owned())];
        if let Some(i) = segments(ui, look, place, &names, usize::from(app.audit.only_here)) {
            (app.audit.only_here, app.audit.open, app.audit.most) = (i == 1, None, PIECE);
        }
        end = place.left() - 12.0;
    }
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 40.0), "Audit Log", theme::title(36.0), look.text, end - rect.left());
    let found = &app.audit.found;
    let about = if found.begun { format!("{}, {}. They stay on this computer.", how_many(found.all), how_large(found.bytes)) } else { "Who did what, and when.".into() };
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 72.0), &about, theme::body(13.0), look.soft, rect.width());
}

/// Nobody has turned it on yet. Say what it is before anybody does.
fn welcome(ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    ScrollArea::vertical().id_salt("about the log").auto_shrink(false).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(620.0));
        ui.add_space(8.0);
        let text = "Turn this on if somebody may ask you later what was done here. From then on, Chevron writes down everything that happens in it.";
        ui.add(Label::new(RichText::new(text).font(theme::prose(20.0)).line_height(Some(27.0))).wrap());
        ui.add_space(18.0);
        if theme::button(ui, "Turn On Audit Log", Kind::Main).clicked() {
            actions.push(Box::new(|app, _| app.turn_log(true)));
        }
        ui.add_space(24.0);
        for (name, text) in [
            ("Written down", "Files that you open, save, move or share, and a checksum of what you opened and saved. Code that you run, and whether it worked. What agents are asked, answer, do and propose, and what you decide. What leaves this computer. Commits, boards, settings and commands."),
            ("Not written down", "What you type in a terminal. What code prints, also in errors, and which files it reads by itself. Passwords and keys."),
            ("Where it is", "In a database on this computer. Nothing is sent anywhere. The code and the questions themselves are in it, so whoever can open your files here can read them."),
            ("Changes", "Chevron only adds entries, and never changes or deletes one. If somebody else does, Check for Changes finds it."),
        ] {
            ui.label(RichText::new(name).font(theme::strong(13.5)));
            ui.add_space(3.0);
            ui.add(Label::new(RichText::new(text).font(theme::body(13.5)).color(look.soft).line_height(Some(19.0))).wrap());
            ui.add_space(14.0);
        }
    });
}

/// A word that opens a list. Returns the place of what was chosen.
fn choose(ui: &mut Ui, look: &Look, about: &str, shown: &str, names: impl IntoIterator<Item = &'static str>) -> Option<usize> {
    let galley = theme::set(ui.painter(), shown, theme::strong(12.5), look.text, f32::INFINITY);
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(28.0, 10.0), Sense::click());
    describe(&response, false, &format!("{about}: {shown}"));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 7.0, look.fill);
    }
    let at = pos2(rect.left() + 7.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, look.text);
    theme::disclosure(ui.painter(), pos2(rect.right() - 11.0, rect.center().y + 1.0), 1.0, look.soft);
    let mut out = None;
    Popup::menu(&response).show(|ui| {
        for (i, name) in names.into_iter().enumerate() {
            if ui.add(Button::selectable(name == shown, name)).clicked() {
                out = Some(i);
            }
        }
    });
    out
}

fn controls(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    if !app.audit.found.on {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let mut inside = row(ui, rect, Layout::left_to_right(Align::Center));
        inside.spacing_mut().item_spacing.x = 14.0;
        if theme::button(&mut inside, "Turn On Again", Kind::Main).clicked() {
            actions.push(Box::new(|app, _| app.turn_log(true)));
        }
        inside.add(Label::new(RichText::new("The audit log is off. Nothing new is written down.").font(theme::body(13.5)).color(look.soft)).truncate());
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(720.0), 40.0), Sense::hover());
    ui.painter().rect_filled(rect, 11.0, look.side);
    theme::draw_icon(ui.painter(), rect.left_center() + vec2(18.0, 0.0), Icon::Search, look.soft);
    let mut inside = row(ui, Rect::from_min_max(pos2(rect.left() + 34.0, rect.top()), rect.max - vec2(8.0, 0.0)), Layout::left_to_right(Align::Center));
    let hint = RichText::new("A file, a person, an agent or any other word").color(look.soft);
    let input = TextEdit::singleline(&mut app.audit.query).id(Id::unique("audit box")).hint_text(hint).frame(Frame::NONE).desired_width(f32::INFINITY);
    let response = inside.add(input.align(Align2::LEFT_CENTER));
    if response.changed() {
        (app.audit.open, app.audit.most) = (None, PIECE);
    }
    if std::mem::take(&mut app.audit.focus) {
        response.request_focus();
    }
    ui.add_space(6.0);

    let narrow = ui.available_width() < NARROW;
    let line = |ui: &mut Ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        // The words begin where the text above them does.
        let mut inside = row(ui, rect.with_min_x(rect.left() - 7.0), Layout::left_to_right(Align::Center));
        inside.spacing_mut().item_spacing.x = 2.0;
        inside
    };
    let mut first = line(ui);
    let everything = std::iter::once("Everything");
    if let Some(i) = choose(&mut first, look, "Show", app.audit.sort.map_or("Everything", Sort::name), everything.chain(Sort::ALL.map(Sort::name))) {
        (app.audit.sort, app.audit.open, app.audit.most) = (i.checked_sub(1).map(|i| Sort::ALL[i]), None, PIECE);
    }
    if let Some(i) = choose(&mut first, look, "Time", app.audit.days.name(), Since::ALL.map(Since::name)) {
        (app.audit.days, app.audit.open, app.audit.most) = (Since::ALL[i], None, PIECE);
    }
    let mut second = if narrow { line(ui) } else { first.new_child(UiBuilder::new().max_rect(first.max_rect()).layout(Layout::right_to_left(Align::Center))) };
    let book = app.audit.log.book().cloned();
    let mut buttons: Vec<(&str, Action)> = vec![
        ("Export…", Box::new(|app, _| app.pick = Some(Pick::AuditLog))),
        (if app.audit.checking { "Checking…" } else { "Check for Changes" }, Box::new(|app, ctx| app.check_log(ctx))),
    ];
    if app.audit.found.on && book.as_ref().is_some_and(|b| !b.always) {
        buttons.insert(0, ("Turn Off", Box::new(|app, _| app.turn_log(false))));
    }
    if narrow {
        buttons.reverse();
    }
    for (name, action) in buttons {
        if quiet(&mut second, look, name).clicked() {
            actions.push(action);
        }
    }
    if app.audit.found.on && book.is_some_and(|b| b.always) {
        second.label(RichText::new("Your organisation keeps it on").font(theme::body(12.0)).color(look.soft));
    }
    if let Some(checked) = &app.audit.checked {
        verdict(ui, look, checked);
    }
    ui.add_space(4.0);
}

fn verdict(ui: &mut Ui, look: &Look, checked: &Checked) {
    ui.add_space(6.0);
    if let Some(wrong) = &checked.wrong {
        ui.add(Label::new(RichText::new(wrong.sentence()).font(theme::strong(13.5)).color(look.danger)).wrap());
        ui.add_space(3.0);
        let text = "Keep the file as it is, and tell whoever is responsible for the log.";
        ui.add(Label::new(RichText::new(text).font(theme::body(13.0)).color(look.soft)).wrap());
        ui.add_space(8.0);
        return;
    }
    let Some((number, seal)) = &checked.last else { return };
    ui.add(Label::new(RichText::new(format!("Nothing was changed. All {} are as they were written.", how_many(checked.count))).font(theme::strong(13.5))).wrap());
    ui.add_space(3.0);
    let text = "Note the last number and its seal somewhere else. If a later check finds nothing and this entry still has the same seal, nobody has changed anything up to here, not even somebody who can write in the file.";
    ui.add(Label::new(RichText::new(text).font(theme::body(13.0)).color(look.soft)).wrap());
    let text = format!("Entry {number}, seal {seal}");
    ui.add_space(3.0);
    ui.add(Label::new(RichText::new(&text).font(theme::code(12.0))).wrap());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let mut inside = row(ui, rect.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
    if quiet(&mut inside, look, "Copy Number and Seal").clicked() {
        ui.ctx().copy_text(format!("Chevron audit log, {}: {text}", Local::now().format("%Y-%m-%d %H:%M")));
    }
    ui.add_space(4.0);
}

fn list(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let audit = &app.audit;
    if audit.found.entries.is_empty() {
        ui.add_space(14.0);
        let anything = audit.query.trim().is_empty() && audit.sort.is_none() && audit.days == Since::All;
        ui.add(Label::new(RichText::new(if anything { "Nothing yet. What happens in this project is written down here." } else { "Nothing like this." }).font(theme::prose(20.0)).color(look.soft)).wrap());
        return;
    }
    let everywhere = !audit.only_here || app.workspace.is_none();
    ScrollArea::vertical().id_salt("audit").auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let today = Local::now().date_naive();
        let mut last: Option<NaiveDate> = None;
        for entry in &audit.found.entries {
            let Some(time) = entry.time() else { continue };
            if last.replace(time.date_naive()) != Some(time.date_naive()) {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
                theme::write(ui.painter(), pos2(line.left(), line.bottom() - 13.0), &day(time.date_naive(), today), theme::strong(12.5), look.soft, line.width());
            }
            let (number, open) = (entry.number, audit.open == Some(entry.number));
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click());
            let time = time.format("%-I:%M:%S %p").to_string();
            describe(&response, open, &format!("{}, {}, {}, {}, {time}", entry.what, about(entry), ending(entry), entry.who));
            if ui.is_rect_visible(rect) {
                paint(ui.painter(), look, rect, entry, everywhere, &time, response.hovered() || response.has_focus());
            }
            if response.clicked() {
                actions.push(Box::new(move |app, _| app.audit.open = Some(number).filter(|_| !open)));
            }
            if open {
                details(ui, look, entry);
            }
        }
        let shown = audit.found.entries.len() as i64;
        if audit.found.fitting > shown {
            ui.add_space(12.0);
            ui.label(RichText::new(format!("These are the newest {shown} of {}.", how_many(audit.found.fitting))).font(theme::body(13.0)).color(look.soft));
            ui.add_space(8.0);
            if theme::button(ui, "Show More", Kind::Plain).clicked() {
                actions.push(Box::new(|app, _| app.audit.most += PIECE));
            }
        }
        ui.add_space(30.0);
    });
}

/// What it was about, as short as the project allows.
fn about(entry: &Entry) -> &str {
    let inside = entry.about.strip_prefix(entry.project.as_str()).filter(|_| !entry.project.is_empty());
    inside.map(|rest| rest.trim_start_matches(['/', '\\'])).filter(|rest| !rest.is_empty()).unwrap_or(&entry.about)
}

/// Worth saying only if it did not simply work.
fn ending(entry: &Entry) -> &str {
    if ["Failed", "Refused"].contains(&entry.outcome.as_str()) { &entry.outcome } else { "" }
}

fn paint(p: &Painter, look: &Look, rect: Rect, entry: &Entry, everywhere: bool, time: &str, hot: bool) {
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    if hot {
        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 0.0, look.hover);
    }
    let y = rect.top() + 17.0;
    let left = |right: f32, text: &str, font, colour: Color32| {
        let galley = theme::set(p, text, font, colour, f32::INFINITY);
        let at = pos2(right - galley.size().x, y - galley.size().y / 2.0);
        p.galley(at, galley, colour);
        at.x
    };
    let mut end = left(rect.right() - 4.0, time, theme::body(12.0), look.soft).min(rect.right() - 78.0) - 12.0;
    if !ending(entry).is_empty() {
        end = left(end, ending(entry), theme::strong(12.5), if entry.outcome == "Failed" { look.danger } else { look.text }) - 12.0;
    }
    let x = theme::write(p, pos2(rect.left(), y), &entry.what, theme::strong(13.5), look.text, end - rect.left());
    if end - x > 40.0 {
        theme::write(p, pos2(x + 9.0, y), about(entry).lines().next().unwrap_or_default(), theme::body(13.0), look.text, end - x - 14.0);
    }
    let mut facts = vec![entry.who.as_str()];
    if everywhere && !entry.project.is_empty() {
        facts.push(name_of(&entry.project));
    }
    let why = entry.details();
    facts.extend(why.get("why").and_then(Value::as_str).and_then(|w| w.lines().next()));
    theme::write(p, pos2(rect.left(), rect.top() + 35.0), &facts.join("  ·  "), theme::body(12.5), look.soft, rect.width() - 4.0);
}

/// A value the way a person would write it down.
fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(true) => "yes".into(),
        Value::Bool(false) => "no".into(),
        Value::Null => "nothing".into(),
        Value::Array(all) if all.iter().all(|v| v.is_string() || v.is_number()) => all.iter().map(plain).collect::<Vec<_>>().join("\n"),
        Value::Array(_) | Value::Object(_) => serde_json::to_string_pretty(value).unwrap_or_default(),
        Value::Number(n) => n.to_string(),
    }
}

/// Everything about one entry, also what makes it possible to prove that it is the one that was written.
fn details(ui: &mut Ui, look: &Look, entry: &Entry) {
    ui.add_space(4.0);
    let facts = [("about", &entry.about), ("project", &entry.project), ("outcome", &entry.outcome)];
    let facts = facts.into_iter().filter(|(_, v)| !v.is_empty()).map(|(name, value)| (name.to_owned(), value.clone()));
    let made = [
        ("time", format!("{} ({})", entry.at, entry.zone)),
        ("account", format!("{} on {}", entry.account, entry.computer)),
        ("program", format!("{}, start {}", entry.program, entry.run)),
        ("number", entry.number.to_string()),
        ("seal", entry.seal.clone()),
        ("seal before", entry.before.clone()),
    ];
    let more = entry.details().into_iter().map(|(name, value)| (name, plain(&value)));
    let made = made.into_iter().filter(|(_, v)| !v.is_empty()).map(|(name, value)| (name.to_owned(), value));
    let names = if ui.available_width() < NARROW { 110.0 } else { 150.0 };
    for (name, value) in facts.chain(more).chain(made) {
        let long = value.lines().count() > 1 || value.len() > 200;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let galley = theme::set(ui.painter(), &name, theme::body(12.5), look.soft, names - 10.0);
            let (rect, _) = ui.allocate_exact_size(vec2(names, 20.0), Sense::hover());
            ui.painter().galley(pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, look.soft);
            ui.vertical(|ui| {
                ui.add_space(2.0);
                let font = if long || name.contains("seal") || name == "sha256" { theme::code(12.0) } else { theme::body(12.5) };
                ui.add(Label::new(RichText::new(value).font(font)).wrap().selectable(true));
                ui.add_space(3.0);
            });
        });
    }
    ui.add_space(14.0);
}

/// Along the bottom, so that nobody forgets that it is on.
pub fn status(app: &mut App, ui: &mut Ui, look: &Look, ctx: &Context) {
    if app.audit.log.is_on() && !app.audit.shown && quiet(ui, look, "Audit log on").on_hover_text("Chevron writes down what happens. Click to look at it.").clicked() {
        app.show_log(ctx);
    }
}
