//! The sheets for Azure DevOps, TeamDynamix and Wrike: one brings projects in, the other sends changes back.

use eframe::egui::{Align, Key, Layout, Margin, OpenUrl, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::app::{App, Command};
use crate::board::State;
use crate::board_view::tick;
use crate::deploy_view::{Reaction, body, heading, small};
use crate::explorer::name_of;
use crate::memory_view::plural;
use crate::services::{Adding, Sending, whole_name};
use crate::source::{self, Place, Service};
use crate::tdx;
use crate::theme::{self, Kind, Look, button, describe};
use crate::view::{quiet, row};
use crate::web;

const LINE: f32 = 34.0;

/// Which button below a sheet was clicked.
#[derive(PartialEq)]
pub enum Foot {
    Nothing,
    Main,
    Close,
    /// One of those on the left.
    Other,
}

/// These sheets stay open while a service answers, so their buttons only say that they were clicked.
pub fn foot(ui: &mut Ui, main: Option<(&str, bool)>, other: Option<&str>) -> Foot {
    let mut out = Foot::Nothing;
    ui.add_space(18.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
        if let Some((label, ready)) = main
            && ui.add_enabled_ui(ready, |ui| button(ui, label, Kind::Main)).inner.clicked()
        {
            out = Foot::Main;
        }
        if button(ui, "Cancel", Kind::Plain).clicked() {
            out = Foot::Close;
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            if other.is_some_and(|label| button(ui, label, Kind::Plain).clicked()) {
                out = Foot::Other;
            }
        });
    });
    out
}

pub fn adding(app: &mut App, ui: &mut Ui, look: &Look, adding: &mut Adding) -> Reaction {
    match adding.service {
        None => choose_service(app, ui, look, adding),
        Some(service) if adding.signing_in => sign_in(app, ui, look, adding, service),
        Some(service) => choose_places(app, ui, look, adding, service),
    }
}

/// Something to choose, with a line about it and one at its right end.
pub fn choice(ui: &mut Ui, look: &Look, name: &str, about: &str, end: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
    describe(&response, false, name);
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    if response.hovered() || response.has_focus() {
        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 9.0, look.hover);
    }
    let end = theme::set(p, end, theme::body(12.5), look.soft, rect.width() * 0.5);
    let right = rect.right() - 26.0 - end.size().x;
    let limit = right - rect.left() - 22.0;
    p.galley(pos2(right, rect.center().y - end.size().y / 2.0), end, look.soft);
    theme::draw_icon(p, pos2(rect.right() - 13.0, rect.center().y), theme::Icon::Forward, look.faint);
    theme::write(p, pos2(rect.left() + 10.0, rect.top() + 18.0), name, theme::strong(14.0), look.text, limit);
    theme::write(p, pos2(rect.left() + 10.0, rect.top() + 37.0), about, theme::body(12.5), look.soft, limit);
    response.clicked()
}

fn choose_service(app: &mut App, ui: &mut Ui, look: &Look, adding: &mut Adding) -> Reaction {
    let mut out = Reaction::Nothing;
    match &adding.here {
        Some(root) => heading(ui, look, "Connect a Plan", &format!("Where is the plan for {}?", name_of(root))),
        None => heading(ui, look, "Add Projects", "Where are they planned?"),
    }
    let ctx = ui.ctx().clone();
    body(ui, |ui| {
        ui.add_space(12.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for service in Service::ALL {
            let about = match service {
                Service::Azure => "Projects, the boards of teams, and saved queries",
                Service::Tdx => "Project plans and card walls",
                Service::Wrike => "Projects, folders and spaces",
            };
            let end = match app.settings.account(service) {
                Some(a) if a.user.is_empty() => "Signed in".to_owned(),
                Some(a) => format!("Signed in as {}", a.user),
                None => String::new(),
            };
            if choice(ui, look, service.name(), about, &end) {
                app.choose_service(&ctx, adding, service);
            }
        }
        if adding.here.is_none() {
            for (name, about, command) in [("GitHub", "A copy of a repository with its history", Command::CopyProject), ("Not Yet Anywhere", "A new project that starts here", Command::NewProject)] {
                if choice(ui, look, name, about, "") {
                    out = Reaction::Do(Box::new(move |app, ctx| app.run(ctx, command)));
                }
            }
        }
    });
    if foot(ui, None, None) == Foot::Close { Reaction::Close } else { out }
}

/// The page on which the user gets a key, once the address is known.
fn key_page(service: Service, typed: &str) -> Option<String> {
    match service {
        Service::Azure if !typed.trim().is_empty() => source::servers(service, typed).ok()?.first().map(|s| format!("{s}/_usersSettings/tokens")),
        Service::Azure => None,
        Service::Tdx => tdx::token_page(typed),
        Service::Wrike => Some("https://www.wrike.com/frontend/apps/index.html#api".into()),
    }
}

fn sign_in(app: &mut App, ui: &mut Ui, look: &Look, adding: &mut Adding, service: Service) -> Reaction {
    let text = match service {
        Service::Azure => "Chevron needs a personal access token for your organization, with the scope Work Items: Read & write. You make one in Azure DevOps under User Settings.",
        Service::Tdx => "Get a token with your company account. It works for one day. For longer, ask for a service account, and enter its name and password.",
        Service::Wrike => "Chevron needs a permanent access token. You make one in Wrike under Apps & Integrations, in the settings of an API app of your own.",
    };
    heading(ui, look, &format!("Sign In to {}", service.name()), text);
    let ctx = ui.ctx().clone();
    let mut enter = false;
    body(ui, |ui| {
        ui.add_space(12.0);
        let busy = adding.busy;
        let mut field = |ui: &mut Ui, label: &str, text: &mut String, hint: &str, hidden: bool| {
            small(ui, label, look.soft);
            let hint = RichText::new(hint.to_owned()).color(look.soft);
            let input = TextEdit::singleline(text).hint_text(hint).password(hidden).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
            let input = ui.add_enabled(!busy, input.desired_width(f32::INFINITY));
            enter |= input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(6.0);
            input
        };
        let address = match service {
            Service::Azure => Some(field(ui, "Address of your organization", &mut adding.address, "dev.azure.com/company", false)),
            Service::Tdx => Some(field(ui, "Address", &mut adding.address, "company.teamdynamix.com", false)),
            // All of it is in one place.
            Service::Wrike => None,
        };
        if service == Service::Tdx {
            field(ui, "Name or BEID of a service account, if you use one", &mut adding.name, "", false);
        }
        let label = match service {
            Service::Tdx if adding.name.trim().is_empty() => "Token",
            Service::Tdx => "Password or key",
            _ => "Token",
        };
        let key = field(ui, label, &mut adding.key, "", true);
        if !enter && ui.memory(|m| m.focused().is_none()) {
            match address.filter(|_| adding.address.is_empty()) {
                Some(address) => address.request_focus(),
                None => key.request_focus(),
            }
        }
        if let Some(page) = key_page(service, &adding.address).filter(|_| adding.name.trim().is_empty()) {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            let mut left = row(ui, line.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
            let label = if service == Service::Tdx { "Get a Token…" } else { "Open the Page for Tokens…" };
            if quiet(&mut left, look, label).on_hover_text(&page).clicked() {
                ui.ctx().open_url(OpenUrl::new_tab(&page));
            }
            ui.add_space(4.0);
        }
        small(ui, web::KEEPER, look.soft);
        if let Some(trouble) = &adding.trouble {
            ui.add_space(6.0);
            small(ui, trouble, look.danger);
        }
    });
    let ready = !adding.busy && !adding.key.trim().is_empty() && (service == Service::Wrike || !adding.address.trim().is_empty());
    let known = app.settings.account(service).is_some();
    match foot(ui, Some((if adding.busy { "Checking…" } else { "Continue" }, ready)), known.then_some("Sign Out")) {
        Foot::Close => return Reaction::Close,
        Foot::Other => {
            app.forget_service(&ctx, service);
            adding.address.clear();
            adding.trouble = None;
        }
        Foot::Main => app.sign_in_to_service(&ctx, adding),
        Foot::Nothing if enter && ready => app.sign_in_to_service(&ctx, adding),
        Foot::Nothing => {}
    }
    Reaction::Nothing
}

fn choose_places(app: &mut App, ui: &mut Ui, look: &Look, adding: &mut Adding, service: Service) -> Reaction {
    let ctx = ui.ctx().clone();
    let name = service.name();
    let title = adding.here.as_ref().map_or(format!("Add Projects from {name}"), |root| format!("Connect {} to {name}", name_of(root)));
    ui.label(RichText::new(title).font(theme::strong(17.0)));
    if let Some(account) = app.settings.account(service) {
        let host = source::host(&account.server);
        let text = if account.user.is_empty() { format!("Signed in at {host}") } else { format!("Signed in as {} at {host}", account.user) };
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let mut right = row(ui, line.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
        if quiet(&mut right, look, "Change…").clicked() {
            adding.signing_in = true;
        }
        theme::write(ui.painter(), line.left_center(), &text, theme::body(13.5), look.soft, right.min_rect().left() - line.left() - 10.0);
    }
    ui.add_space(12.0);
    let hint = RichText::new(if service == Service::Tdx { "Search" } else { "Search, or paste a link from your browser" }).color(look.soft);
    let input = ui.add(TextEdit::singleline(&mut adding.search).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9)).desired_width(f32::INFINITY));
    if ui.memory(|m| m.focused().is_none()) && !ui.input(|i| i.key_pressed(Key::Enter)) {
        input.request_focus();
    }
    ui.add_space(8.0);
    let linked = adding.link().is_some();
    let wanted = (ui.ctx().content_rect().height() - 370.0).clamp(LINE * 2.0, LINE * 9.0);
    if linked {
        let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let label = if adding.busy { "Looking…" } else { "Use This Page" };
        if ui.add_enabled_ui(!adding.busy, |ui| button(ui, label, Kind::Plain)).inner.clicked() || enter && !adding.busy {
            app.find_place(&ctx, adding);
        }
        ui.add_space(wanted - 32.0);
    } else {
        places(app, ui, look, adding, wanted);
    }
    // TeamDynamix always sends the whole plan.
    if service != Service::Tdx {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let label = "Everything that is finished";
        theme::write(ui.painter(), line.left_center() - vec2(0.0, 8.0), label, theme::body(13.5), look.text, line.width() - 60.0);
        theme::write(ui.painter(), line.left_center() + vec2(0.0, 10.0), "Otherwise only what was finished in the last 90 days", theme::body(12.0), look.soft, line.width() - 60.0);
        if theme::switch(ui, pos2(line.right() - 19.0, line.center().y), adding.everything, label).clicked() {
            adding.everything ^= true;
        }
    }
    if let Some(trouble) = &adding.trouble {
        ui.add_space(6.0);
        small(ui, trouble, look.danger);
    }
    let count = adding.chosen.len();
    let label = match &adding.here {
        _ if adding.busy && !linked => "Adding…".to_owned(),
        Some(_) => "Connect".to_owned(),
        None => format!("Add {}", if count == 0 { "Projects".to_owned() } else { plural(count, "Project") }),
    };
    match foot(ui, Some((&label, count > 0 && !adding.busy)), Some("Back")) {
        Foot::Close => return Reaction::Close,
        Foot::Main => app.add_projects_from_service(&ctx, adding),
        Foot::Other => {
            adding.service = None;
            adding.chosen.clear();
            (adding.places, adding.trouble, adding.busy) = (None, None, false);
        }
        Foot::Nothing => {}
    }
    Reaction::Nothing
}

fn places(app: &mut App, ui: &mut Ui, look: &Look, adding: &mut Adding, tall: f32) {
    if adding.places.is_none() {
        small(ui, if adding.trouble.is_some() { "" } else { "Asking for your projects…" }, look.soft);
        ui.add_space(tall - 16.0);
        return;
    }
    let ctx = ui.ctx().clone();
    let rows: Vec<(Place, usize)> = adding.rows().into_iter().map(|(p, depth)| (p.clone(), depth)).collect();
    if rows.is_empty() {
        small(ui, if adding.search.is_empty() { "There is nothing that you may see" } else { "Nothing fits this search" }, look.soft);
        ui.add_space(tall - 16.0);
        return;
    }
    let account = adding.service.and_then(|s| app.settings.account(s)).cloned();
    // Where a plan is already.
    let known = |place: &Place| {
        let account = account.as_ref()?;
        let has = |p: &&crate::overview::Project| p.board.sources.iter().any(|s| s.service == account.service && s.server == account.server && s.id == place.id);
        app.overview.projects.iter().find(has).map(|p| p.name().to_owned())
    };
    let mut toggled = None;
    let mut opened = None;
    let between = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical().id_salt("places").max_height(tall).min_scrolled_height(tall).auto_shrink(false).show_rows(ui, LINE, rows.len(), |ui, range| {
        for (place, depth) in &rows[range] {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), Sense::click());
            let place = if *depth > 0 { &Place { name: whole_name(place), ..place.clone() } } else { place };
            let (on, there) = (adding.is_chosen(place), known(place));
            describe(&response, on, &place.name);
            let p = ui.painter();
            if there.is_none() && (response.hovered() || response.has_focus()) {
                p.rect_filled(rect, 8.0, look.hover);
            }
            let left = rect.left() + 8.0 + *depth as f32 * 22.0;
            if there.is_none() {
                tick(ui, look, pos2(left + 8.0, rect.center().y), on);
            }
            let mut right = rect.right() - 8.0;
            if place.parts {
                let arrow = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(28.0, 28.0));
                let open = adding.open.contains(&place.id);
                let press = ui.interact(arrow, ui.scope_id().with(("parts", &place.id)), Sense::click());
                describe(&press, open, &format!("Boards in {}", place.name));
                theme::disclosure(ui.painter(), arrow.center(), open as u8 as f32, if press.hovered() || press.has_focus() { look.text } else { look.soft });
                if press.clicked() {
                    opened = Some(place.clone());
                }
                right = arrow.left() - 6.0;
            }
            let about = match &there {
                Some(name) => format!("In {name}"),
                None if place.parts && adding.open.contains(&place.id) && adding.parts.get(&place.id).is_some_and(Option::is_none) => "Asking…".into(),
                None if *depth > 0 => String::new(),
                None => place.about.lines().next().unwrap_or_default().to_owned(),
            };
            let about = theme::set(ui.painter(), &about, theme::body(12.0), look.soft, rect.width() * 0.42);
            let start = right - about.size().x;
            ui.painter().galley(pos2(start, rect.center().y - about.size().y / 2.0), about, look.soft);
            theme::write(ui.painter(), pos2(left + 26.0, rect.center().y), &place.name, theme::body(13.5), if there.is_some() { look.soft } else { look.text }, start - left - 40.0);
            if response.clicked() && there.is_none() {
                toggled = Some(place.clone());
            }
        }
    });
    ui.spacing_mut().item_spacing.y = between;
    ui.add_space(6.0);
    if let Some(place) = toggled {
        adding.toggle(place);
    }
    if let Some(place) = opened {
        app.open_place(&ctx, adding, place);
    }
}

// ---- Changes that go back

pub fn sending(app: &mut App, ui: &mut Ui, look: &Look, sending: &mut Sending) -> Reaction {
    heading(ui, look, "Send Changes", "Only what has a tick goes out, and nothing else about your projects. Others may be told about it there.");
    let mut out = Reaction::Nothing;
    let mut locked: Vec<Service> = Vec::new();
    body(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut before: Option<(String, Service)> = None;
        for one in &mut sending.list {
            let service = one.change.service;
            let place = (one.root.clone(), service);
            if before.as_ref() != Some(&place) {
                ui.add_space(14.0);
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                let end = theme::write(ui.painter(), line.left_center(), name_of(&one.root), theme::strong(13.5), look.text, line.width() * 0.6);
                theme::write(ui.painter(), pos2(end + 8.0, line.center().y), &format!("to {}", service.name()), theme::body(12.5), look.soft, line.right() - end - 8.0);
                before = Some(place);
            }
            let signed_in = app.settings.account(service).is_some();
            if !signed_in && !locked.contains(&service) {
                locked.push(service);
            }
            let change = &one.change;
            // A new task goes with all of its words, so all of them are here.
            let words = change.new.as_ref().map(|i| i.text.clone() + &i.points.iter().map(|p| format!("\n•  {}", p.1)).collect::<String>()).filter(|t| !t.trim().is_empty());
            let width = ui.available_width() - 36.0;
            let words = words.map(|t| ui.painter().layout(t.trim().to_owned(), theme::body(12.0), look.soft, width));
            let trouble = one.trouble.as_ref().map(|t| ui.painter().layout(t.clone(), theme::body(12.5), look.danger, width));
            let more: f32 = [&words, &trouble].into_iter().flatten().map(|g| g.size().y + 5.0).sum();
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), LINE + more), Sense::click());
            let on = one.chosen && signed_in;
            describe(&response, on, &format!("Send {} {}, {}", change.key, change.title, change.says));
            let p = ui.painter();
            p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
            if response.hovered() || response.has_focus() {
                p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 8.0, look.hover);
            }
            let y = rect.top() + LINE / 2.0;
            tick(ui, look, pos2(rect.left() + 12.0, y), on);
            let p = ui.painter();
            let says = theme::set(p, &change.says, theme::body(12.5), if change.url.is_none() { look.soft } else { look.text }, rect.width() * 0.45);
            let start = rect.right() - 8.0 - says.size().x;
            p.galley(pos2(start, y - says.size().y / 2.0), says, look.text);
            let end = theme::write(p, pos2(rect.left() + 30.0, y), &change.key, theme::body(12.5), look.soft, 80.0);
            theme::write(p, pos2(end + 8.0, y), &change.title, theme::body(13.5), look.text, start - end - 22.0);
            let mut below = rect.top() + LINE - 3.0;
            for galley in [words, trouble].into_iter().flatten() {
                let tall = galley.size().y;
                p.galley(pos2(rect.left() + 30.0, below), galley, look.text);
                below += tall + 5.0;
            }
            if response.clicked() && !sending.busy && signed_in {
                one.chosen = !one.chosen;
                one.trouble = None;
            }
        }
        ui.add_space(12.0);
        for service in &locked {
            let service = *service;
            ui.horizontal(|ui| {
                small(ui, &format!("You are not signed in to {}.", service.name()), look.soft);
                if quiet(ui, look, "Sign In…").clicked() {
                    out = Reaction::Do(Box::new(move |app, _| app.offer_sign_in(service, None)));
                }
            });
        }
        let halves = |c: &source::Change| c.service == Service::Tdx && matches!(c.edit.state, Some(State::Doing | State::Review));
        if sending.list.iter().any(|o| o.chosen && halves(&o.change)) {
            small(ui, "In a plan of TeamDynamix, work that has started counts as 50% complete.", look.soft);
        }
    });
    let count = sending.list.iter().filter(|o| o.chosen && !locked.contains(&o.change.service)).count();
    let label = if sending.busy { "Sending…".to_owned() } else { format!("Send {}", plural(count, "Change")) };
    match foot(ui, Some((&label, count > 0 && !sending.busy)), None) {
        Foot::Close => return Reaction::Close,
        Foot::Main => {
            let ctx = ui.ctx().clone();
            for one in sending.list.iter_mut().filter(|o| locked.contains(&o.change.service)) {
                one.chosen = false;
            }
            app.send_changes(&ctx, sending);
        }
        _ => {}
    }
    out
}
