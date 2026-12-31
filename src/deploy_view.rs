//! The sheet that puts an app on a server: who you are there, what goes, and how it went.

use eframe::egui::{Align, Context, Key, Layout, Margin, OpenUrl, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::app::{App, Dialog};
use crate::bundle::{Found, Plan, Sort};
use crate::deploy::Deploy;
use crate::document::file_name;
use crate::explorer::name_of;
use crate::explorer_view::how_large;
use crate::memory::same_path;
use crate::theme::{self, Kind, Look, button, describe};
use crate::view::{Action, quiet};
use crate::web::{self, Address};

/// What the user did in the sheet.
pub enum Reaction {
    Nothing,
    Close,
    Do(Action),
}

/// An action after which the sheet stays open.
fn stay(act: impl FnOnce(&mut App, &Context) + 'static) -> Action {
    Box::new(move |app, ctx| {
        act(app, ctx);
        if app.deploy.is_some() {
            app.dialog = Some(Dialog::Deploy);
        }
    })
}

pub fn sheet(app: &mut App, ui: &mut Ui, look: &Look) -> Reaction {
    let Some(deploy) = app.deploy.take() else { return Reaction::Close };
    let mut deploy = deploy;
    let reaction = if deploy.running.is_some() {
        progress(&deploy, ui, look)
    } else if deploy.signing_in {
        sign_in(app, &mut deploy, ui, look)
    } else if deploy.automating {
        automation(app, &deploy, ui, look)
    } else {
        plan(app, &mut deploy, ui, look)
    };
    app.deploy = Some(deploy);
    reaction
}

/// Everything between the title and the buttons. It scrolls if the window is small.
pub fn body<T>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> T) -> T {
    body_beside(ui, 210.0, content)
}

/// The same for a sheet that needs less room for everything else: its title, its buttons and the space around it.
pub fn body_beside<T>(ui: &mut Ui, rest: f32, content: impl FnOnce(&mut Ui) -> T) -> T {
    let tall = (ui.ctx().content_rect().height() - rest).max(60.0);
    ScrollArea::vertical().id_salt("sheet").max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui)
    }).inner
}

pub fn buttons(ui: &mut Ui, main: Option<(&str, bool, Action)>, close: &str, others: Vec<(&str, Kind, Action)>) -> Reaction {
    let mut out = Reaction::Nothing;
    ui.add_space(18.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
        let alone = main.is_none();
        if let Some((label, ready, action)) = main
            && ui.add_enabled_ui(ready, |ui| button(ui, label, Kind::Main)).inner.clicked()
        {
            out = Reaction::Do(action);
        }
        // Leaving is only the main thing to do where nothing else is left to do.
        if button(ui, close, if alone && close != "Cancel" { Kind::Main } else { Kind::Plain }).clicked() {
            out = Reaction::Close;
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            for (label, kind, action) in others {
                if button(ui, label, kind).clicked() {
                    out = Reaction::Do(action);
                }
            }
        });
    });
    out
}

pub fn heading(ui: &mut Ui, look: &Look, title: &str, text: &str) {
    ui.label(RichText::new(title).font(theme::strong(17.0)));
    ui.add_space(2.0);
    if !text.is_empty() {
        ui.label(RichText::new(text).color(look.soft));
    }
}

pub fn small(ui: &mut Ui, text: &str, colour: eframe::egui::Color32) {
    ui.label(RichText::new(text).font(theme::body(12.5)).color(colour));
}

// ---- Who you are

fn sign_in(app: &App, deploy: &mut Deploy, ui: &mut Ui, look: &Look) -> Reaction {
    heading(ui, look, "Sign In to Posit Connect", "Apps go up under your own name, with an API key. To make one, open the server in your browser, click your name and choose API Keys.");
    let mut enter = false;
    body(ui, |ui| {
        ui.add_space(12.0);
        let mut field = |ui: &mut Ui, label: &str, text: &mut String, hint: &str, hidden: bool| {
            small(ui, label, look.soft);
            let hint = RichText::new(hint).color(look.soft);
            let input = TextEdit::singleline(text).hint_text(hint).password(hidden).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
            let input = ui.add_enabled(!deploy.checking, input.desired_width(f32::INFINITY));
            enter |= input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            input
        };
        let address = field(ui, "Server address", &mut deploy.address, "connect.example.org", false);
        ui.add_space(6.0);
        let key = field(ui, "API key", &mut deploy.key, "", true);
        if !enter && ui.memory(|m| m.focused().is_none()) {
            if deploy.address.is_empty() { address.request_focus() } else { key.request_focus() }
        }
        ui.add_space(4.0);
        small(ui, web::KEEPER, look.soft);
        let open = deploy.address.trim().to_lowercase().starts_with("http://") && Address::new(deploy.address.trim()).is_none_or(|a| !a.is_here());
        if open {
            small(ui, "This address starts with http, so others on the network could read your key. Use https if the server has it.", look.danger);
        }
        if let Some(trouble) = &deploy.trouble {
            small(ui, trouble, look.danger);
        }
    });
    let ready = !deploy.checking && !deploy.address.trim().is_empty() && !deploy.key.trim().is_empty();
    let go = || stay(|app, ctx| app.sign_in(ctx));
    let mut others: Vec<(&str, Kind, Action)> = Vec::new();
    if app.settings.connect.is_some() {
        others.push(("Forget This Server", Kind::Plain, stay(|app, ctx| app.forget_server(ctx))));
    }
    let reaction = buttons(ui, Some((if deploy.checking { "Checking…" } else { "Continue" }, ready, go())), "Cancel", others);
    if enter && ready { Reaction::Do(go()) } else { reaction }
}

// ---- What goes

fn plan(app: &App, deploy: &mut Deploy, ui: &mut Ui, look: &Look) -> Reaction {
    let mut out = Reaction::Nothing;
    let earlier = deploy.app().and_then(|f| app.earlier(f));
    ui.label(RichText::new("Deploy to Posit Connect").font(theme::strong(17.0)));
    if let Some((server, user)) = &app.settings.connect {
        let (line, place) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let server = server.split_once("://").map_or(server.as_str(), |s| s.1);
        let text = format!("{server} as {user}");
        place.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Label, true, &text));
        let mut change = crate::view::row(ui, line.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
        if quiet(&mut change, look, "Change…").clicked() {
            out = Reaction::Do(stay(|app, _| app.change_server()));
        }
        theme::write(ui.painter(), line.left_center(), &text, theme::body(14.0), look.soft, (change.min_rect().left() - line.left() - 10.0).max(0.0));
    }
    body(ui, |ui| {
        ui.add_space(10.0);
        if let Some(at) = choices(deploy, ui, look) {
            out = Reaction::Do(stay(move |app, ctx| app.choose_app(ctx, at)));
        }
        ui.add_space(8.0);
        small(ui, "Name on the server", look.soft);
        let input = TextEdit::singleline(&mut deploy.title).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
        ui.add(input.desired_width(f32::INFINITY));
        ui.add_space(10.0);
        match &mut deploy.plan {
            None => small(ui, "Looking at the files…", look.soft),
            Some(Err(e)) => small(ui, &format!("The files could not be read: {e}"), look.danger),
            Some(Ok(plan)) => {
                // First of all, why it cannot go yet.
                for problem in &plan.needs.problems {
                    small(ui, problem, look.danger);
                    ui.add_space(4.0);
                }
                files(plan, ui, look);
                ui.add_space(6.0);
                if !plan.needs.notes.is_empty() {
                    small(ui, &format!("{}.", plan.needs.notes.join(". ")), look.soft);
                    ui.add_space(4.0);
                }
                let unsaved = app.all_docs().filter(|d| d.dirty).filter_map(|d| d.path.as_ref());
                let unsaved = unsaved.filter(|p| plan.files.iter().any(|f| f.goes && same_path(&crate::machine::Machine::Local.join(&plan.found.folder, &f.name), p)));
                for path in unsaved {
                    remark(ui, look, &format!("{} has changes that are not saved. Only what is saved goes up.", file_name(path)));
                }
                for warning in plan.warnings() {
                    remark(ui, look, &warning);
                }
                if earlier.is_none() {
                    remark(ui, look, "At first, only you can open it. You decide on the server who else may.");
                }
            }
        }
    });
    let ready = !deploy.title.trim().is_empty() && matches!(&deploy.plan, Some(Ok(plan)) if plan.needs.problems.is_empty());
    let mut others: Vec<(&str, Kind, Action)> = Vec::new();
    if earlier.is_some() && ready {
        others.push(("Deploy as New", Kind::Plain, stay(|app, ctx| app.start_deploying(ctx, true))));
    }
    others.push(("Automation…", Kind::Plain, stay(|app, _| set_automating(app, true))));
    let label = if earlier.is_some() { "Update" } else { "Deploy" };
    match buttons(ui, Some((label, ready, stay(|app, ctx| app.start_deploying(ctx, false)))), "Cancel", others) {
        Reaction::Nothing => out,
        reaction => reaction,
    }
}

/// A line with a dot, for something to think about.
fn remark(ui: &mut Ui, look: &Look, text: &str) {
    ui.horizontal_top(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(6.0, 18.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 2.5, look.soft);
        ui.vertical(|ui| small(ui, text, look.text));
    });
}

/// The apps and reports of the project. Returns the one that was clicked.
fn choices(deploy: &Deploy, ui: &mut Ui, look: &Look) -> Option<usize> {
    let label = |f: &Found| {
        let folder = if same_path(&f.folder, &deploy.root) { String::new() } else { format!("{}/", name_of(&f.folder)) };
        format!("{folder}{}", f.file)
    };
    let mut out = None;
    let tall = 32.0;
    ScrollArea::vertical().id_salt("apps").max_height(tall * 3.6).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (i, found) in deploy.found.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::click());
            let chosen = i == deploy.chosen;
            let name = label(found);
            describe(&response, chosen, &name);
            let p = ui.painter();
            p.rect_filled(rect, 9.0, if chosen { look.fill } else if response.hovered() || response.has_focus() { look.hover } else { look.card });
            let kind = theme::set(p, found.kind.name(), theme::body(12.5), look.soft, f32::INFINITY);
            let limit = rect.right() - 14.0 - kind.size().x;
            theme::write(p, rect.left_center() + vec2(14.0, 0.0), &name, theme::code(13.0), look.text, (limit - rect.left() - 26.0).max(0.0));
            p.galley(pos2(limit, rect.center().y - kind.size().y / 2.0), kind, look.soft);
            if response.clicked() && !chosen {
                out = Some(i);
            }
        }
    });
    out
}

/// Every file, with a tick if it goes. The user has the last word, except about passwords.
fn files(plan: &mut Plan, ui: &mut Ui, look: &Look) {
    let between = ui.spacing().item_spacing.y;
    let (count, size) = plan.total();
    let which = if count == 1 { "1 file goes".to_owned() } else { format!("{count} files go") };
    let (line, place) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let text = format!("{which} to the server, {}", how_large(size));
    place.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Label, true, &text));
    theme::write(ui.painter(), line.left_center(), &text, theme::strong(13.5), look.text, line.width() - 110.0);
    // With many files, one click for all of them.
    let data = plan.files.iter().filter(|f| f.sort == Sort::Data);
    let (all, going) = data.fold((0, 0), |(n, g), f| (n + 1, g + f.goes as usize));
    if all > 8 {
        let mut right = crate::view::row(ui, line.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
        if quiet(&mut right, look, if going > 0 { "Leave Out Data" } else { "Include All" }).clicked() {
            plan.files.iter_mut().filter(|f| f.sort == Sort::Data).for_each(|f| f.goes = going == 0);
        }
    }
    let tall = 25.0;
    let rows = plan.files.len();
    let shown = (rows as f32 * tall).min(tall * 7.5);
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical().id_salt(("files", &plan.found.file, &plan.found.folder)).max_height(shown).auto_shrink([false, true]).show_rows(ui, tall, rows, |ui, range| {
        for file in &mut plan.files[range] {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::click());
            let may = Plan::may_change(file);
            describe(&response, file.goes, &file.name);
            let p = ui.painter();
            if may && (response.hovered() || response.has_focus()) {
                p.rect_filled(rect, 7.0, look.hover);
            }
            tick(p, pos2(rect.left() + 14.0, rect.center().y), file.goes, may, look);
            let note = match (&file.named_in, file.sort) {
                (_, Sort::Secret) => "passwords or keys stay here".to_owned(),
                (_, Sort::Kept) => "data stays here".to_owned(),
                (Some(name), _) if !file.goes => format!("{} uses it", name_of(name)),
                (_, Sort::Data) => format!("may hold data, {}", how_large(file.size)),
                _ => how_large(file.size),
            };
            let colour = if !file.goes && file.named_in.is_some() && file.sort != Sort::Secret { look.danger } else { look.soft };
            let note = theme::set(p, &note, theme::body(12.0), colour, f32::INFINITY);
            let limit = rect.right() - 10.0 - note.size().x;
            let text = if file.goes { look.text } else { look.soft };
            theme::write(p, rect.left_center() + vec2(30.0, 0.0), &file.name, theme::code(12.0), text, (limit - rect.left() - 42.0).max(0.0));
            p.galley(pos2(limit, rect.center().y - note.size().y / 2.0), note, colour);
            if may && response.clicked() {
                file.goes ^= true;
            }
        }
    });
    ui.spacing_mut().item_spacing.y = between;
}

fn tick(p: &eframe::egui::Painter, c: eframe::egui::Pos2, on: bool, may: bool, look: &Look) {
    let rect = Rect::from_center_size(c, vec2(15.0, 15.0));
    if !on {
        let line = if may { look.soft } else { look.faint };
        p.rect_stroke(rect, 4.5, Stroke::new(1.2, line), eframe::egui::StrokeKind::Inside);
        return;
    }
    let (fill, line) = if may { (look.accent, look.on_accent) } else { (look.faint, look.text) };
    p.rect_filled(rect, 4.5, fill);
    p.line(vec![c + vec2(-3.4, 0.2), c + vec2(-0.9, 2.7), c + vec2(3.6, -2.6)], Stroke::new(1.7, line));
}

// ---- Scripts and scheduled tasks

fn set_automating(app: &mut App, on: bool) {
    if let Some(deploy) = &mut app.deploy {
        deploy.automating = on;
        if on {
            deploy.running = None;
        }
    }
}

fn automation(app: &App, deploy: &Deploy, ui: &mut Ui, look: &Look) -> Reaction {
    let mut out = Reaction::Nothing;
    let (server, user) = app.settings.connect.clone().unwrap_or_default();
    let host = server.split_once("://").map_or(server.as_str(), |s| s.1);
    heading(ui, look, "Automation", &format!("Work with {host} as {user}, without this window."));
    body(ui, |ui| {
        ui.add_space(12.0);
        let on = app.is_automated(&deploy.root);
        let label = "Let R and Python use this connection";
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        theme::write(ui.painter(), line.left_center(), label, theme::strong(13.5), look.text, line.width() - 60.0);
        if theme::switch(ui, pos2(line.right() - 19.0, line.center().y), on, label).clicked() {
            let root = deploy.root.clone();
            out = Reaction::Do(stay(move |app, ctx| app.set_automated(ctx, &root, !on)));
        }
        let project = name_of(&deploy.root);
        small(ui, &format!("Only in {project}, and from the next run. Every script that you run there can then do on the server what you can."), look.soft);
        ui.add_space(6.0);
        let mut copied = None;
        for (language, code) in [("R", "client <- connectapi::connect()"), ("Python", "from posit import connect; client = connect.Client()")] {
            if copyable(ui, look, language, code) {
                copied = Some(code.to_owned());
            }
            ui.add_space(4.0);
        }
        small(ui, "Both packages find the server in CONNECT_SERVER and the key in CONNECT_API_KEY. Don't write the key into a script.", look.soft);

        ui.add_space(16.0);
        ui.label(RichText::new("Deploy on a schedule").font(theme::strong(13.5)));
        ui.add_space(2.0);
        let found = deploy.app();
        match found.map(|f| (f, app.earlier(f))) {
            Some((found, Some(earlier))) => {
                small(ui, &format!("This command updates {} with the files you chose last time. New data files stay here until you choose them. It ends with 0 if it worked.", earlier.title), look.soft);
                ui.add_space(6.0);
                let program = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "chevron".into());
                let command = crate::deploy::as_command(&program, found);
                if copyable(ui, look, "Command", &command) {
                    copied = Some(command);
                }
                ui.add_space(4.0);
                small(ui, &format!("On another computer, set both variables there and add --content {}", earlier.guid), look.soft);
            }
            Some((found, None)) => small(ui, &format!("Deploy {} once with the button. After that, a command for scheduled tasks appears here.", found.file), look.soft),
            None => small(ui, "This project has no app or report yet. As soon as you have deployed one, a command for scheduled tasks appears here.", look.soft),
        }
        if let Some(text) = copied {
            out = Reaction::Do(stay(move |app, ctx| {
                ctx.copy_text(text);
                app.tell(ctx, "Copied");
            }));
        }
    });
    let back: Vec<(&str, Kind, Action)> = if deploy.found.is_empty() { vec![] } else { vec![("Back to Files", Kind::Plain, stay(|app, ctx| {
        set_automating(app, false);
        app.deploy_again(ctx);
    }))] };
    match buttons(ui, None, "Done", back) {
        Reaction::Nothing => out,
        reaction => reaction,
    }
}

/// Code with a button to copy it. Returns whether that was clicked.
pub fn copyable(ui: &mut Ui, look: &Look, what: &str, code: &str) -> bool {
    let galley = ui.painter().layout(code.to_owned(), theme::code(12.0), look.text, (ui.available_width() - 90.0).max(40.0));
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y + 18.0), Sense::hover());
    response.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Label, true, code));
    ui.painter().rect_filled(rect, 9.0, look.side);
    ui.painter().galley(rect.min + vec2(12.0, 9.0), galley, look.text);
    let mut right = crate::view::row(ui, rect.shrink2(vec2(6.0, 0.0)), Layout::right_to_left(Align::Center));
    right.push_id(what, |ui| quiet(ui, look, "Copy").on_hover_text(format!("Copy the {what} line"))).inner.clicked()
}

// ---- How it goes

fn progress(deploy: &Deploy, ui: &mut Ui, look: &Look) -> Reaction {
    let Some(progress) = &deploy.running else { return Reaction::Nothing };
    let progress = progress.lock().unwrap();
    let title = deploy.title.trim();
    match &progress.end {
        None => heading(ui, look, &format!("Deploying {title}"), &progress.step),
        Some(Ok(())) => heading(ui, look, &format!("{title} is on Posit Connect"), "Open it to see it, and to decide who else may."),
        Some(Err(e)) => heading(ui, look, &format!("{title} could not be deployed"), &e.text),
    }
    ui.add_space(10.0);
    body(ui, |ui| {
        let size = vec2(ui.available_width(), 220.0f32.min(ui.available_height().max(60.0)));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(rect, 10.0, look.side);
        let mut inside = ui.new_child(eframe::egui::UiBuilder::new().max_rect(rect.shrink2(vec2(12.0, 8.0))));
        ScrollArea::vertical().id_salt("log").stick_to_bottom(true).auto_shrink(false).show(&mut inside, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for line in &progress.log {
                ui.label(RichText::new(line).font(theme::code(12.0)));
            }
            if progress.log.is_empty() {
                small(ui, if progress.end.is_none() { "What the server says will appear here." } else { "The server said nothing more." }, look.soft);
            }
        });
    });
    match &progress.end {
        None => buttons(ui, None, "Continue in the Background", vec![]),
        Some(Ok(())) => {
            // The page for the owner first, and the address to send to others.
            let place = deploy.place.clone().unwrap_or_default();
            let copy: Action = stay(move |app, ctx| {
                ctx.copy_text(place.url.clone());
                app.tell(ctx, "Copied the address");
            });
            let place = deploy.place.clone().unwrap_or_default();
            let open: Action = stay(move |_, ctx| ctx.open_url(OpenUrl::new_tab(&place.page)));
            buttons(ui, Some(("Open in Browser", true, open)), "Done", vec![("Copy Link", Kind::Plain, copy), ("Automation…", Kind::Plain, stay(|app, _| set_automating(app, true)))])
        }
        Some(Err(e)) => {
            let again: Action = stay(|app, ctx| app.deploy_again(ctx));
            let others: Vec<(&str, Kind, Action)> = match e.status {
                401 => vec![("Use Another Key…", Kind::Plain, stay(|app, _| app.change_server()))],
                // It was deleted on the server.
                404 if deploy.place.is_some() => vec![("Deploy as New", Kind::Plain, stay(|app, ctx| app.deploy_as_new(ctx)))],
                _ => vec![],
            };
            buttons(ui, Some(("Back to Files", true, again)), "Close", others)
        }
    }
}

