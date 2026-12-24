//! The sheets for agents that run somewhere else: who one is, and what it gets for a task.

use eframe::egui::{Frame, Id, Key, Label, Margin, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, WidgetInfo, pos2, vec2};

use crate::a2a::{Contact, Need};
use crate::app::App;
use crate::board_view::tick;
use crate::deploy_view::{Reaction, body, heading, small};
use crate::document::file_name;
use crate::errand::{Meeting, Packing};
use crate::explorer::name_of;
use crate::services_view::{Foot, foot};
use crate::theme::{self, Kind, Look, describe};
use crate::view::quiet;
use crate::web;

const LINE: f32 = 30.0;

// ---- Who it is

pub fn meeting(app: &mut App, ui: &mut Ui, look: &Look, meeting: &mut Meeting) -> Reaction {
    let Some(contact) = meeting.found.clone() else { return look_for(app, ui, look, meeting) };
    if meeting.removing {
        return remove(ui, look, &contact, meeting);
    }
    let ctx = ui.ctx().clone();
    heading(ui, look, &contact.name, &contact.about);
    ui.add_space(14.0);
    let mut enter = false;
    body(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let skills = contact.skills.join(", ");
        let speaks = format!("A2A {}", contact.version());
        for (what, text) in [("Run by", contact.by.as_str()), ("Works at", &contact.host()), ("Speaks", &speaks), ("Can do", &skills)] {
            if !text.is_empty() {
                fact(ui, look, what, text);
            }
        }
        if contact.need != Need::Nothing {
            ui.add_space(14.0);
            small(ui, &match &contact.need {
                Need::Header(name) => format!("Your key for this agent, which it calls {name}"),
                _ => "Your access token for this agent".into(),
            }, look.soft);
            ui.add_space(4.0);
            let hint = if meeting.known && contact.key().is_some() { "Enter a new one to replace it" } else { "Those who run it give you one" };
            let id = Id::unique("key for agent");
            let field = input(ui, look, id, &mut meeting.key, hint, true, !meeting.busy);
            enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if meeting.key.is_empty() && !meeting.known && ui.memory(|m| m.focused().is_none()) {
                field.request_focus();
            }
            ui.add_space(6.0);
            small(ui, web::KEEPER, look.soft);
        }
        ui.add_space(14.0);
        let text = "It gets a task only when you give it one, with the files you choose for it. Chevron can't tell what it does with them there, so add agents only from people you trust with your code.";
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
        trouble(ui, look, meeting.trouble.as_deref());
    });
    let needs = contact.need != Need::Nothing;
    let ready = !meeting.busy && (!needs || !meeting.key.trim().is_empty());
    let label = if meeting.busy { "One Moment…" } else if meeting.known { "Save Key" } else { "Add" };
    let main = (needs || !meeting.known).then_some((label, ready));
    let clicked = foot(ui, main, Some(if meeting.known { "Remove…" } else { "Back" }));
    match clicked {
        Foot::Close => return Reaction::Close,
        Foot::Other if meeting.known => meeting.removing = true,
        Foot::Other => (meeting.found, meeting.trouble) = (None, None),
        _ if (clicked == Foot::Main || enter) && ready => {
            if !needs {
                return Reaction::Do(Box::new(move |app, ctx| app.keep_contact(ctx, contact, None)));
            }
            app.try_contact(&ctx, meeting);
        }
        _ => {}
    }
    Reaction::Nothing
}

fn look_for(app: &mut App, ui: &mut Ui, look: &Look, meeting: &mut Meeting) -> Reaction {
    let ctx = ui.ctx().clone();
    heading(ui, look, "Add an Agent on a Server", "It has to speak A2A, the common language of agents. Those who run it can tell you its address.");
    ui.add_space(14.0);
    let field = input(ui, look, Id::unique("address of agent"), &mut meeting.address, "agents.example.org", false, !meeting.busy);
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if meeting.address.is_empty() && ui.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
    trouble(ui, look, meeting.trouble.as_deref());
    let ready = !meeting.busy && !meeting.address.trim().is_empty();
    match foot(ui, Some((if meeting.busy { "Looking…" } else { "Find" }, ready)), None) {
        Foot::Close => return Reaction::Close,
        Foot::Main => app.find_agent(&ctx, meeting),
        _ if enter && ready => app.find_agent(&ctx, meeting),
        _ => {}
    }
    Reaction::Nothing
}

fn remove(ui: &mut Ui, look: &Look, contact: &Contact, meeting: &mut Meeting) -> Reaction {
    heading(ui, look, &format!("Remove {}?", contact.name), "Chevron forgets its address and your key. What it proposed so far stays.");
    let mut out = Reaction::Nothing;
    ui.add_space(18.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), eframe::egui::Layout::right_to_left(eframe::egui::Align::Center), |ui| {
        if theme::button(ui, "Remove", Kind::Danger).clicked() {
            let contact = contact.clone();
            out = Reaction::Do(Box::new(move |app, ctx| app.forget_contact(ctx, &contact)));
        }
        if theme::button(ui, "Keep", Kind::Plain).clicked() {
            meeting.removing = false;
        }
    });
    out
}

/// What something is, and next to it how it is here. Long texts go on below.
fn fact(ui: &mut Ui, look: &Look, what: &str, text: &str) {
    const LEFT: f32 = 92.0;
    let galley = theme::set_whole(ui.painter(), text, theme::body(13.5), look.text, (ui.available_width() - LEFT).max(60.0));
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y + 14.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(eframe::egui::Role::Label, true, format!("{what}: {text}")));
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    theme::write(p, pos2(rect.left(), rect.top() + 7.0 + 8.0), what, theme::body(12.5), look.soft, LEFT);
    p.galley(pos2(rect.left() + LEFT, rect.top() + 7.0), galley, look.text);
}

fn input(ui: &mut Ui, look: &Look, id: Id, text: &mut String, hint: &str, hidden: bool, on: bool) -> eframe::egui::Response {
    let hint = RichText::new(hint.to_owned()).color(look.soft).font(theme::body(13.5));
    let edit = TextEdit::singleline(text).id(id).hint_text(hint).password(hidden).font(theme::body(14.0)).margin(Margin::symmetric(10, 8)).desired_width(f32::INFINITY);
    ui.add_enabled(on, edit)
}

fn trouble(ui: &mut Ui, look: &Look, text: Option<&str>) {
    if let Some(text) = text {
        ui.add_space(10.0);
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.danger)).wrap());
    }
}

// ---- What it gets

pub fn packing(app: &mut App, ui: &mut Ui, look: &Look, packing: &mut Packing) -> Reaction {
    let Some(contact) = packing.contact.clone() else { return Reaction::Close };
    let ctx = ui.ctx().clone();
    let text = format!("{} gets this task, what the board knows about it, and the files you choose. It can't see anything else of {}. What it proposes comes back here for you to review.", contact.host(), name_of(&app.planning.root));
    heading(ui, look, &format!("Give {} to {}", packing.key, contact.name), &text);
    ui.add_space(14.0);
    let before = (packing.files.clone(), packing.words.clone());
    body(ui, |ui| {
        ui.add_enabled_ui(!packing.busy, |ui| {
            small(ui, "Files that go with it", look.soft);
            ui.add_space(4.0);
            files(app, ui, look, packing);
            ui.add_space(14.0);
            let hint = RichText::new("Anything else it should know?").color(look.soft).font(theme::body(13.5));
            ui.add(TextEdit::multiline(&mut packing.words).id(Id::unique("words for agent")).hint_text(hint).desired_rows(2).font(theme::body(13.5)).margin(Margin::symmetric(10, 8)).desired_width(f32::INFINITY));
        });
        if packing.showing {
            ui.add_space(12.0);
            small(ui, "All that it gets, word for word", look.soft);
            ui.add_space(4.0);
            Frame::NONE.fill(look.side).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ScrollArea::vertical().id_salt("all it gets").max_height(220.0).min_scrolled_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                    let text = packing.preview.as_deref().unwrap_or("One moment…");
                    ui.add(Label::new(RichText::new(text).font(theme::code(11.5)).line_height(Some(17.0))).wrap());
                });
            });
        }
        trouble(ui, look, packing.trouble.as_deref());
    });
    // Whoever looks at it sees what is true now.
    if packing.showing && before != (packing.files.clone(), packing.words.clone()) {
        app.preview_errand(&ctx, packing);
    }
    let label = if packing.busy { "Sending…" } else { "Send" };
    match foot(ui, Some((label, !packing.busy)), Some(if packing.showing { "Hide the Text" } else { "Show What It Gets" })) {
        Foot::Close => return Reaction::Close,
        Foot::Main => app.send_errand(&ctx, packing),
        Foot::Other => {
            packing.showing ^= true;
            if packing.showing {
                app.preview_errand(&ctx, packing);
            }
        }
        Foot::Nothing => {}
    }
    Reaction::Nothing
}

fn files(app: &App, ui: &mut Ui, look: &Look, packing: &mut Packing) {
    input(ui, look, Id::unique("files for agent"), &mut packing.search, "Find a file in the project", false, true);
    ui.add_space(4.0);
    let offered = app.files_to_offer(packing);
    let between = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut toggled = None;
    for (name, on) in packing.files.iter().map(|f| (f, true)).chain(offered.iter().map(|f| (f, false))) {
        let may = app.may_go(name);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), if may { Sense::click() } else { Sense::hover() });
        let why = if may { "" } else { "May hold data, so it stays here" };
        describe(&response, on, &if may { name.clone() } else { format!("{name}: {why}") });
        let p = ui.painter();
        if may && (response.hovered() || response.has_focus()) {
            p.rect_filled(rect, 8.0, look.hover);
        }
        if may {
            tick(ui, look, pos2(rect.left() + 16.0, rect.center().y), on);
        }
        let why = theme::set(p, why, theme::body(12.0), look.soft, rect.width() * 0.5);
        let right = rect.right() - 8.0 - why.size().x;
        p.galley(pos2(right, rect.center().y - why.size().y / 2.0), why, look.soft);
        let last = file_name(name);
        let end = theme::write(p, pos2(rect.left() + 34.0, rect.center().y), last, theme::body(13.5), if may { look.text } else { look.soft }, right - rect.left() - 44.0);
        if let Some(folder) = name.strip_suffix(last).map(|f| f.trim_end_matches('/')).filter(|f| !f.is_empty()) {
            theme::write(p, pos2(end + 8.0, rect.center().y), folder, theme::body(12.0), look.soft, right - end - 16.0);
        }
        if response.clicked() {
            toggled = Some(name.clone());
        }
    }
    ui.spacing_mut().item_spacing.y = between;
    if let Some(name) = toggled {
        if packing.files.contains(&name) {
            packing.files.retain(|f| *f != name);
        } else {
            packing.files.push(name);
        }
    } else if packing.files.is_empty() && offered.is_empty() {
        small(ui, if packing.search.trim().is_empty() { "None so far. It works better when it sees the code that the task is about." } else { "No file has this name." }, look.soft);
    }
}

/// The agents elsewhere, as lines in a list that open the sheet of one.
pub fn list(app: &App, ui: &mut Ui, look: &Look, line: impl Fn(&mut Ui, &Look, &str, &str, &str) -> bool) -> Option<Contact> {
    let mut out = None;
    for contact in &app.settings.elsewhere {
        let end = if contact.need != Need::Nothing && contact.key().is_none() { "Needs a key" } else { "Ready" };
        if line(ui, look, &contact.name, &format!("Agent at {}", contact.host()), end) {
            out = Some(contact.clone());
        }
    }
    out
}

/// For the sheet of a task: a way to give it to each of the agents elsewhere.
pub fn offers(app: &App, ui: &mut Ui, look: &Look) -> Option<Contact> {
    let mut out = None;
    for contact in &app.settings.elsewhere {
        let place = eframe::egui::Rect::from_min_size(ui.cursor().min - vec2(7.0, 0.0), vec2(ui.available_width() + 7.0, 26.0));
        let line = &mut crate::view::row(ui, place, eframe::egui::Layout::left_to_right(eframe::egui::Align::Center));
        if quiet(line, look, &format!("Give It to {}…", contact.name)).on_hover_text(format!("It runs at {}. You see first what it gets.", contact.host())).clicked() {
            out = Some(contact.clone());
        }
        ui.add_space(28.0);
    }
    out
}
