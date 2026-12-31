//! The page with keys for scripts and services, and the sheet that takes them.

use eframe::egui::{self, Align, Align2, Event, Id, Key, Layout, Margin, OpenUrl, Rect, Response, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, WidgetInfo, pos2, vec2};

use crate::app::{App, Command};
use crate::board_view::segments;
use crate::deploy_view::{Reaction, body, copyable, heading, small};
use crate::errand_view;
use crate::explorer::name_of;
use crate::foundry;
use crate::models_view;
use crate::integrations::{Integration, Kind, Reach, Setup, is_plain, usage};
use crate::memory::same_path;
use crate::memory_view::plural;
use crate::oauth;
use crate::services_view::{Foot, choice, foot};
use crate::source::Service;
use crate::theme::{self, Icon, Kind as Style, Look, button, describe, icon_button};
use crate::view::{Action, quiet, row};
use crate::web;

const ROW: f32 = 68.0;
const FIELD: f32 = 38.0;

// ---- The page

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    ScrollArea::vertical().id_salt("integrations").auto_shrink(false).show(ui, |ui| {
        let area = ui.available_rect_before_wrap();
        let side: f32 = if area.width() < 760.0 { 16.0 } else { 30.0 };
        let mut column = area.shrink2(vec2(side.min(area.width() / 2.0), 0.0));
        // Lines that are too long are hard to follow.
        column.max.x = column.max.x.min(column.left() + 980.0);
        ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            top(app, ui, look, &mut actions);
            section(ui, look, "For your scripts");
            if app.settings.integrations.is_empty() {
                start(ui, look, &mut actions);
            }
            for one in &app.settings.integrations {
                line(app, ui, look, one, &mut actions);
            }
            section(ui, look, "Services that Chevron uses itself");
            services(app, ui, look, &mut actions);
            about_agents(ui, look, &mut actions);
            ui.add_space(28.0);
        });
    });
    for action in actions {
        action(app, &ctx);
    }
    if app.integrations.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

fn top(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
    let mut right = row(ui, Rect::from_min_size(pos2(rect.left(), rect.top() + 22.0), vec2(rect.width(), 40.0)), Layout::right_to_left(Align::Center));
    if !app.settings.integrations.is_empty() && button(&mut right, if rect.width() < 560.0 { "Add…" } else { "Add Integration…" }, Style::Main).clicked() {
        actions.push(Box::new(|app, _| app.add_integration()));
    }
    let limit = right.min_rect().left() - rect.left() - 12.0;
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 40.0), "Integrations", theme::title(36.0), look.text, limit);
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 74.0), "Keys for your scripts and services. Coding agents don't see them.", theme::body(13.0), look.soft, rect.width());
}

fn section(ui: &mut Ui, look: &Look, title: &str) {
    ui.add_space(22.0);
    ui.label(RichText::new(title).font(theme::strong(13.5)).color(look.text));
    ui.add_space(8.0);
}

fn start(ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
    ui.add_space(16.0);
    ui.scope(|ui| {
        ui.set_max_width(560.0);
        ui.label(RichText::new("Enter a key once").font(theme::prose(24.0)));
        ui.add_space(6.0);
        let text = "Your R and Python scripts find it in their environment, in the projects you choose. It is never in a file, so it can't be shared, pushed or read by an agent by mistake.";
        ui.add(egui::Label::new(RichText::new(text).font(theme::body(13.5)).color(look.soft)).wrap());
        ui.add_space(18.0);
        if button(ui, "Add Integration…", Style::Main).clicked() {
            actions.push(Box::new(|app, _| app.add_integration()));
        }
    });
    ui.add_space(8.0);
}

/// Where scripts get it, in words.
fn reach(one: &Integration, here: Option<&str>) -> String {
    let others = one.projects.iter().filter(|p| here.is_none_or(|h| !same_path(p, h))).count();
    match one.projects.as_slice() {
        _ if one.everywhere => "Every project".into(),
        [] => "Off".into(),
        [only] => format!("Only in {}", name_of(only)),
        all if others < all.len() => format!("Here and in {}", plural(others, "other project")),
        all => format!("In {}", plural(all.len(), "project")),
    }
}

fn line(app: &App, ui: &mut Ui, look: &Look, one: &Integration, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let here = app.local_root();
    let (trouble, ends) = (app.trouble_with(one), app.ends(one));
    let mut parts = vec![reach(one, here.as_deref()), one.variables.join(", ")];
    parts.extend(ends);
    let label = format!("{}, {}", one.name, trouble.map(str::to_owned).into_iter().chain(parts.iter().cloned()).collect::<Vec<_>>().join(", "));
    describe(&response, false, &label);
    if response.clicked() {
        let id = one.id.clone();
        actions.push(Box::new(move |app, _| app.edit_integration(&id)));
    }
    let p = ui.painter().clone();
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    if response.hovered() || response.has_focus() {
        p.rect_filled(rect.expand2(vec2(12.0, 0.0)).shrink2(vec2(0.0, 1.0)), 11.0, look.hover);
    }
    let mut right = rect.right();
    if let Some(here) = here.filter(|_| !one.everywhere) {
        let on = one.is_on(&here);
        let project = name_of(&here).to_owned();
        if theme::switch(ui, pos2(right - 19.0, rect.center().y), on, &format!("Use {} in {project}", one.name)).on_hover_text(format!("For scripts in {project}")).clicked() {
            let id = one.id.clone();
            actions.push(Box::new(move |app, ctx| app.use_integration(ctx, &id, &here, !on)));
        }
        right -= 56.0;
    }
    if let Some(text) = trouble {
        let text = theme::set(&p, text, theme::body(12.5), look.text, 160.0);
        right -= text.size().x;
        p.galley(pos2(right, rect.center().y - text.size().y / 2.0), text, look.text);
        p.circle_filled(pos2(right - 9.0, rect.center().y), 3.0, look.spark);
        right -= 24.0;
    }
    let limit = (right - rect.left() - 10.0).max(0.0);
    theme::write(&p, pos2(rect.left(), rect.top() + 25.0), &one.name, theme::prose(21.0), look.text, limit);
    theme::write(&p, pos2(rect.left(), rect.top() + 48.0), &parts.join("  ·  "), theme::body(12.5), look.soft, limit);
}

fn service_line(ui: &mut Ui, look: &Look, name: &str, about: &str, end: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
    describe(&response, false, name);
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    if response.hovered() || response.has_focus() {
        p.rect_filled(rect.expand2(vec2(12.0, 0.0)).shrink2(vec2(0.0, 1.0)), 11.0, look.hover);
    }
    theme::draw_icon(p, pos2(rect.right() - 4.0, rect.center().y), Icon::Forward, look.faint);
    let end = theme::set(p, end, theme::body(12.5), look.soft, (rect.width() * 0.5).max(0.0));
    let right = rect.right() - 16.0 - end.size().x;
    p.galley(pos2(right, rect.center().y - end.size().y / 2.0), end, look.soft);
    let limit = (right - rect.left() - 12.0).max(0.0);
    theme::write(p, pos2(rect.left(), rect.top() + 18.0), name, theme::strong(14.0), look.text, limit);
    theme::write(p, pos2(rect.left(), rect.top() + 37.0), about, theme::body(12.5), look.soft, limit);
    response.clicked()
}

fn services(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    for service in Service::ALL {
        let end = match app.settings.account(service) {
            _ if app.services.trouble.iter().any(|t| t.service == service && t.sign_in) => "Sign in again".to_owned(),
            Some(a) if a.user.is_empty() => "Signed in".to_owned(),
            Some(a) => format!("Signed in as {}", a.user),
            None => "Sign in".to_owned(),
        };
        if service_line(ui, look, service.name(), "Project plans and boards", &end) {
            actions.push(Box::new(move |app, _| app.offer_only_sign_in(service)));
        }
    }
    let end = app.settings.connect.as_ref().map_or("Sign in".to_owned(), |c| format!("Signed in as {}", c.1));
    if service_line(ui, look, web::CONNECT, "Apps and reports", &end) {
        actions.push(Box::new(|app, _| app.offer_connect()));
    }
    if let Some(contact) = errand_view::list(app, ui, look, service_line) {
        actions.push(Box::new(move |app, _| app.look_at_contact(&contact)));
    }
    if service_line(ui, look, "Agent on a Server", "Gets tasks from the board, and speaks A2A", "Add") {
        actions.push(Box::new(|app, _| app.meet_agent()));
    }
    if models_view::way_in(app, ui, look, service_line) {
        actions.push(Box::new(|app, _| app.offer_models()));
    }
    let end = app.settings.foundry.as_ref().map_or("Connect", |f| &f.resource);
    if service_line(ui, look, foundry::NAME, "Models for Claude Code and GitHub Copilot in this window", end) {
        actions.push(Box::new(|app, _| app.offer_foundry()));
    }
    let end = match app.settings.hubs.as_slice() {
        [] => "Connect".to_owned(),
        [one] => format!("{} as {}", one.host, one.account),
        all => plural(all.len(), "server"),
    };
    if service_line(ui, look, "GitHub", "Copy, push and pull with this computer's SSH key", &end) {
        actions.push(Box::new(|app, _| app.offer_github()));
    }
    let on = app.settings.steady.iter().filter(|h| !app.is_cut_off(h)).count();
    let end = match (on, app.settings.steady.len()) {
        (_, 0) => "Connect".to_owned(),
        (on, all) if on == all => format!("{} connected", plural(on, "server")),
        (on, all) => format!("{on} of {} connected", plural(all, "server")),
    };
    if service_line(ui, look, "Servers", "Folders, R and Python on Linux, over SSH", &end) {
        actions.push(Box::new(|app, _| app.offer_servers()));
    }
}

fn about_agents(ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    section(ui, look, "What coding agents get");
    ui.scope(|ui| {
        ui.set_max_width(620.0);
        let mut text = |t: &str| {
            ui.add(egui::Label::new(RichText::new(t).font(theme::body(13.5)).color(look.soft)).wrap());
            ui.add_space(8.0);
        };
        text(if cfg!(windows) {
            "No keys, and not the names of your variables. Before a file or a text goes to an agent, Chevron looks for every key that it keeps and takes it out. Files with such a key can't be pushed, shared or deployed either. For keys shorter than 12 characters it only warns you."
        } else {
            // Agents talk to a program of their own, which cannot look into this window.
            "No keys, and not the names of your variables. Files with a key that Chevron keeps can't be pushed, shared or deployed. For keys shorter than 12 characters it only warns you. What goes to an agent is only checked for lines that look like a key, so don't write yours into a file."
        });
        text("Two things are up to you. Read a script from an agent before you run it, because your scripts do get the keys. And give agents only Chevron's tools: one that runs commands in a terminal of its own works under your account, and could look for keys there.");
        if quiet(&mut row(ui, Rect::from_min_size(ui.cursor().min - vec2(7.0, 0.0), vec2(200.0, 26.0)), Layout::left_to_right(Align::Center)), look, "Connect Agents…").clicked() {
            actions.push(Box::new(|app, ctx| app.run(ctx, Command::ConnectAgents)));
        }
    });
}

// ---- The sheet

pub fn sheet(app: &mut App, ui: &mut Ui, look: &Look, setup: &mut Setup) -> Reaction {
    match setup.kind {
        _ if setup.removing => remove(ui, look, setup),
        _ if setup.page.is_some() => waiting(app, ui, look, setup),
        None => choose(ui, look, setup),
        Some(kind) => fields(app, ui, look, setup, kind),
    }
}

fn choose(ui: &mut Ui, look: &Look, setup: &mut Setup) -> Reaction {
    heading(ui, look, "Add Integration", "What do you want to keep?");
    body(ui, |ui| {
        ui.add_space(12.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for kind in Kind::ALL {
            if choice(ui, look, kind.name(), kind.about(), "") {
                setup.choose(kind);
            }
        }
    });
    if foot(ui, None, None) == Foot::Close { Reaction::Close } else { Reaction::Nothing }
}

/// The user is in the browser. Nothing else can be done here meanwhile.
fn waiting(app: &mut App, ui: &mut Ui, look: &Look, setup: &mut Setup) -> Reaction {
    let page = setup.page.clone().unwrap_or_default();
    let host = web::Address::new(&page).map(|a| a.host).unwrap_or_default();
    heading(ui, look, "Sign in with your browser", &format!("{host} asks you there. This sheet closes by itself as soon as you are done."));
    match foot(ui, None, Some("Open the Page Again")) {
        Foot::Close => app.stop_waiting(setup),
        Foot::Other => ui.ctx().open_url(OpenUrl::new_tab(page)),
        _ => {}
    }
    Reaction::Nothing
}

fn remove(ui: &mut Ui, look: &Look, setup: &mut Setup) -> Reaction {
    let name = setup.name.trim().to_owned();
    heading(ui, look, &format!("Remove {name}?"), "Chevron forgets its keys, and scripts that use them stop working. The service itself still accepts them, until you end them there.");
    let mut out = Reaction::Nothing;
    ui.add_space(18.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
        if button(ui, "Remove for Good", Style::Danger).clicked() {
            let id = setup.id.clone().unwrap_or_default();
            out = Reaction::Do(Box::new(move |app, ctx| app.remove_integration(ctx, &id)));
        }
        if button(ui, "Keep", Style::Plain).clicked() {
            setup.removing = false;
        }
    });
    out
}

/// Text that was pasted into this field, if it has several lines. The field itself could only hold one.
fn pasted(ui: &Ui, id: Id) -> Option<String> {
    if !ui.memory(|m| m.has_focus(id)) {
        return None;
    }
    let mut out = None;
    ui.input_mut(|i| {
        i.events.retain(|e| match e {
            Event::Paste(text) if text.trim().contains('\n') => {
                out = Some(text.clone());
                false
            }
            _ => true,
        });
    });
    out
}

fn field(ui: &mut Ui, look: &Look, rect: Rect, id: Id, text: &mut String, hint: &str, code: bool, hidden: bool) -> Response {
    // Tiny windows have no room at all.
    let rect = Rect::from_min_size(rect.min, rect.size().max(egui::Vec2::ZERO));
    let font = if code { theme::code(12.5) } else { theme::body(14.0) };
    let hint = RichText::new(hint.to_owned()).color(look.soft).font(theme::body(13.5));
    let edit = TextEdit::singleline(text).id(id).hint_text(hint).password(hidden).font(font).margin(Margin::symmetric(10, 8)).align(Align2::LEFT_CENTER);
    row(ui, rect, Layout::left_to_right(Align::Center)).add_sized(rect.size(), edit)
}

fn labelled(ui: &mut Ui, look: &Look, label: &str, name: &'static str, text: &mut String, hint: &str, hidden: bool) -> Response {
    small(ui, label, look.soft);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), FIELD), Sense::hover());
    let response = field(ui, look, rect, Id::unique(("integration", name)), text, hint, false, hidden);
    ui.add_space(6.0);
    response
}

fn fields(app: &mut App, ui: &mut Ui, look: &Look, setup: &mut Setup, kind: Kind) -> Reaction {
    let ctx = ui.ctx().clone();
    let new = setup.id.is_none();
    let text = match kind {
        Kind::OAuth => "The provider asks you in your browser. Chevron then has a token for your scripts, and gets the next one before it runs out.",
        Kind::Other => "Scripts find these in their environment. You can paste all lines of a .Renviron or .env file at once.",
        _ => "Scripts find these in their environment, under the names on the left.",
    };
    let title = if new { format!("Add {}", if kind == Kind::OAuth { "OAuth Sign-In" } else { kind.name() }) } else { setup.name.clone() };
    heading(ui, look, &title, text);
    let mut enter = false;
    let mut copied = None;
    body(ui, |ui| {
        ui.add_space(12.0);
        ui.add_enabled_ui(!setup.busy, |ui| {
            let name = labelled(ui, look, "Name", "name", &mut setup.name, "What you call this service", false);
            if name.changed() {
                setup.renamed();
            }
            if new && setup.name.is_empty() && ui.memory(|m| m.focused().is_none()) {
                name.request_focus();
            }
            enter |= name.lost_focus();
            if kind == Kind::OAuth {
                provider(ui, look, setup, &mut enter, &mut copied);
            }
            values(ui, look, setup, kind, &mut enter);
            who(ui, look, setup);
        });
        if let Some(name) = setup.main_variable().map(str::to_owned) {
            ui.add_space(10.0);
            small(ui, "In your scripts", look.soft);
            ui.add_space(2.0);
            for (language, code) in usage(&name) {
                if copyable(ui, look, language, &code) {
                    copied = Some(code);
                }
                ui.add_space(4.0);
            }
        }
        let keeper = web::KEEPER.replace("the key ", "the keys ");
        small(ui, &format!("{keeper} Agents get neither the keys nor their names."), look.soft);
        if let Some(trouble) = &setup.trouble {
            ui.add_space(6.0);
            let said = ui.label(RichText::new(trouble).font(theme::body(12.5)).color(look.danger));
            // The sheet may be longer than the window.
            if setup.show_trouble {
                said.scroll_to_me(Some(Align::BOTTOM));
            }
        }
        setup.show_trouble = false;
    });
    if let Some(text) = copied {
        ctx.copy_text(text);
        app.tell(&ctx, "Copied");
    }
    enter &= ui.input(|i| i.key_pressed(Key::Enter));
    let label = match (setup.busy, setup.needs_sign_in()) {
        (true, _) => "Asking…",
        (_, true) if setup.provider.alone => "Connect",
        (_, true) => "Sign In…",
        _ => "Save",
    };
    match foot(ui, Some((label, !setup.busy)), Some(if new { "Back" } else { "Remove…" })) {
        Foot::Close => return Reaction::Close,
        Foot::Other if new => {
            let (name, reach) = (std::mem::take(&mut setup.name), setup.reach);
            app.add_integration();
            // The same sheet from the beginning, without a wait for the browser that may still be on.
            if let Some(crate::app::Dialog::Integration(mut again)) = app.dialog.take() {
                (again.name, again.reach) = (name, reach);
                std::mem::swap(setup, &mut again);
            }
        }
        Foot::Other => setup.removing = true,
        Foot::Main if app.save_integration(&ctx, setup) => return Reaction::Close,
        Foot::Nothing if enter && !setup.busy && app.save_integration(&ctx, setup) => return Reaction::Close,
        _ => {}
    }
    Reaction::Nothing
}

/// The names of the variables and what is in them.
fn values(ui: &mut Ui, look: &Look, setup: &mut Setup, kind: Kind, enter: &mut bool) {
    let oauth = kind == Kind::OAuth;
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let split = (head.width() * 0.42).round();
    theme::write(ui.painter(), pos2(head.left(), head.center().y), if oauth { "The token goes into the variable" } else { "Variable" }, theme::body(12.5), look.soft, head.width());
    if !oauth {
        theme::write(ui.painter(), pos2(head.left() + split + 8.0, head.center().y), "Value", theme::body(12.5), look.soft, split);
    }
    let free = !oauth && (setup.id.is_some() || kind == Kind::Other) && setup.rows.len() > 1;
    let mut gone = None;
    let mut paste = None;
    for i in 0..setup.rows.len() {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), FIELD), Sense::hover());
        let entry = &mut setup.rows[i];
        let left = if oauth { rect } else { rect.with_max_x(rect.left() + split) };
        let ids = (Id::unique(("integration variable", i)), Id::unique(("integration value", i)));
        if let Some(text) = pasted(ui, ids.0).or_else(|| pasted(ui, ids.1)) {
            paste = Some((i, text));
        }
        let name = field(ui, look, left, ids.0, &mut entry.name, "NAME", true, false);
        if name.changed() {
            entry.named();
        }
        *enter |= name.lost_focus();
        if oauth {
            continue;
        }
        let right = rect.with_min_x(left.right() + 8.0).with_max_x(rect.right() - if free { 34.0 } else { 0.0 });
        let count = entry.value.lines().count();
        if count > 1 {
            // A whole file, such as a private key.
            let text = format!("{count} lines");
            let (inside, _) = (right.shrink2(vec2(10.0, 0.0)), theme::write(ui.painter(), right.left_center() + vec2(10.0, 0.0), &text, theme::body(14.0), look.text, right.width() - 80.0));
            ui.interact(right, ids.1.with("lines"), Sense::hover()).widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &text));
            if quiet(&mut row(ui, inside, Layout::right_to_left(Align::Center)), look, "Clear").clicked() {
                entry.value.clear();
            }
        } else {
            let hint = if entry.kept.is_some() { "Kept. Type to replace it" } else { entry.hint };
            let hidden = !is_plain(&entry.name, &entry.value);
            *enter |= field(ui, look, right, ids.1, &mut entry.value, hint, false, hidden).lost_focus();
        }
        if free {
            let mut end = row(ui, rect.with_min_x(rect.right() - 28.0), Layout::right_to_left(Align::Center));
            if icon_button(&mut end, Icon::Close, &format!("Remove {}", if entry.name.is_empty() { "This Line" } else { &entry.name })).clicked() {
                gone = Some(i);
            }
        }
    }
    if let Some((i, text)) = paste {
        setup.paste(i, &text);
    }
    if let Some(i) = gone {
        setup.rows.remove(i);
    }
    if !oauth {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        if quiet(&mut row(ui, line.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center)), look, "Add a Variable").clicked() {
            setup.add_row();
        }
    }
    ui.add_space(6.0);
}

fn provider(ui: &mut Ui, look: &Look, setup: &mut Setup, enter: &mut bool, copied: &mut Option<String>) {
    let provider = &mut setup.provider;
    if provider.by_hand {
        if !provider.alone {
            *enter |= labelled(ui, look, "Address for signing in", "authorize", &mut provider.authorize, "https://…/authorize", false).lost_focus();
        }
        *enter |= labelled(ui, look, "Address for tokens", "token", &mut provider.token, "https://…/token", false).lost_focus();
    } else {
        *enter |= labelled(ui, look, "Address of the provider", "address", &mut provider.address, "login.microsoftonline.com/your-tenant/v2.0", false).lost_focus();
    }
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let label = if provider.by_hand { "Find the Addresses for Me" } else { "Enter Both Addresses Instead" };
    if quiet(&mut row(ui, line.translate(vec2(-7.0, -5.0)), Layout::left_to_right(Align::Center)), look, label).clicked() {
        provider.by_hand ^= true;
    }
    *enter |= labelled(ui, look, "Client ID", "client", &mut provider.client, "The provider gives you one for your app", false).lost_focus();
    let hint = if setup.has_secret { "Kept. Type to replace it" } else if provider.alone { "" } else { "Only if the provider gave you one" };
    *enter |= labelled(ui, look, "Client secret", "secret", &mut setup.secret, hint, true).lost_focus();
    *enter |= labelled(ui, look, "Scopes", "scopes", &mut provider.scopes, "openid offline_access", false).lost_focus();
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let label = "Sign in as the app, and not as a person";
    theme::write(ui.painter(), line.left_center() - vec2(0.0, 8.0), label, theme::body(13.5), look.text, line.width() - 60.0);
    theme::write(ui.painter(), line.left_center() + vec2(0.0, 10.0), "For scripts that run without you. The provider has to allow it.", theme::body(12.0), look.soft, line.width() - 60.0);
    if theme::switch(ui, pos2(line.right() - 19.0, line.center().y), provider.alone, label).clicked() {
        provider.alone ^= true;
    }
    ui.add_space(8.0);
    if !provider.alone {
        small(ui, "Register this address for your app with the provider, as a redirect for a desktop app", look.soft);
        ui.add_space(2.0);
        let address = oauth::usual_redirect();
        if copyable(ui, look, "redirect", &address) {
            *copied = Some(address);
        }
        ui.add_space(8.0);
    }
}

/// Which scripts get it.
fn who(ui: &mut Ui, look: &Look, setup: &mut Setup) {
    small(ui, "Scripts get this in", look.soft);
    ui.add_space(2.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let here = setup.here.as_deref().map(name_of);
    let mut names = Vec::new();
    names.extend(here.map(|h| (Reach::Here, h.to_owned(), format!("Only in {h}"))));
    names.push((Reach::Everywhere, "Every Project".to_owned(), "In every project".to_owned()));
    let others = setup.projects.iter().filter(|p| setup.here.as_ref().is_none_or(|h| !same_path(p, h))).count();
    names.push(if here.is_none() && others > 0 { (Reach::Off, plural(others, "Project"), "Only where it is on".to_owned()) } else { (Reach::Off, "None".to_owned(), "In no project".to_owned()) });
    let current = names.iter().position(|n| n.0 == setup.reach).unwrap_or(names.len() - 1);
    let shown: Vec<(&str, String)> = names.iter().map(|(_, name, about)| (name.as_str(), about.clone())).collect();
    if let Some(chosen) = segments(ui, look, rect, &shown, current) {
        setup.reach = names[chosen].0;
    }
    if others > 0 && here.is_some() && setup.reach != Reach::Everywhere {
        ui.add_space(4.0);
        small(ui, &format!("It is also on in {}.", plural(others, "other project")), look.soft);
    }
}
