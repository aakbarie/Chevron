//! The page for a project in Rust: a fine line from one part to the next, with one thing to do at a time.
//!
//! A scientific app has four parts, from the research to the data. A plain project has its code and its programs.

use eframe::egui::{Align, Key, Label, Layout, Rect, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder, WidgetInfo, Role, pos2, vec2};

use crate::app::App;
use crate::chain::{self, Next, Phase, Way};
use crate::checks::Tone;
use crate::document::file_name;
use crate::explorer::name_of;
use crate::machine::Machine;
use crate::theme::{self, Kind, Look, button};
use crate::view::{Action, quiet, row};

const WIDTH: f32 = 680.0;
/// How far the words stand in from the line.
const STEP: f32 = 34.0;
/// No longer list than this. The rest is in the terminal.
const LISTED: usize = 6;

/// How a part is doing, as a point on the line. The words beside it say the same.
#[derive(Clone, Copy, PartialEq)]
enum Point {
    Done,
    Open,
    Wrong,
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let area = ui.available_rect_before_wrap();
    let width = (area.width() - 48.0).clamp(0.0, WIDTH);
    let left = area.left() + (area.width() - width) / 2.0;
    ScrollArea::vertical().id_salt("app page").auto_shrink(false).show(ui, |ui| {
        let column = Rect::from_min_size(pos2(left, ui.cursor().top()), vec2(width, ui.available_height()));
        ui.scope_builder(UiBuilder::new().max_rect(column).layout(Layout::top_down(Align::Min)), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_width(width);
            ui.add_space(34.0);
            let name = app.local_root().map(|r| name_of(&r).to_owned()).unwrap_or_default();
            ui.add(Label::new(RichText::new(name).font(theme::title(34.0))).truncate());
            ui.add_space(6.0);
            let about = match &app.chain.seen {
                Some(seen) if seen.parts.is_none() && seen.programs.is_empty() => "Code with its tests.",
                Some(seen) if seen.parts.is_none() => "Code with its tests, and what comes out of it.",
                _ => "One calculation, from the research to the people who use it.",
            };
            words(ui, about, theme::prose(18.0), look.soft);
            ui.add_space(30.0);
            steps(app, ui, look, &mut actions);
            ui.add_space(60.0);
        });
    });
    for action in actions {
        action(app, &ctx);
    }
    if app.chain.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

fn words(ui: &mut Ui, text: &str, font: eframe::egui::FontId, colour: eframe::egui::Color32) {
    ui.add(Label::new(RichText::new(text).font(font).color(colour)).wrap());
}

fn steps(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let line = ui.max_rect().left() + 6.0;
    let mut points = Vec::new();
    let next = app.chain.next(&app.terminals);
    let Some(seen) = &app.chain.seen else { return };
    type Part = fn(&App, &mut Ui, &Look, Next, &mut Vec<Action>) -> Point;
    let parts: &[Part] = match &seen.parts {
        Some(_) => &[research, core, ways, data],
        None if seen.programs.is_empty() => &[core],
        None => &[core, programs],
    };
    for part in parts {
        let top = ui.cursor().top();
        let place = Rect::from_min_size(pos2(line + STEP - 6.0, top), vec2((ui.available_width() - STEP).max(0.0), 0.0));
        let point = ui.scope_builder(UiBuilder::new().max_rect(place).layout(Layout::top_down(Align::Min)), |ui| {
            ui.set_width(place.width());
            part(app, ui, look, next, actions)
        }).inner;
        points.push((top + 17.0, point));
        ui.add_space(34.0);
    }
    let p = ui.painter();
    for two in points.windows(2) {
        p.vline(line, two[0].0 + 9.0..=two[1].0 - 9.0, Stroke::new(1.0, look.line));
    }
    for (y, point) in points {
        match point {
            Point::Done => _ = p.circle_filled(pos2(line, y), 4.0, look.text),
            Point::Wrong => _ = p.circle_filled(pos2(line, y), 4.0, look.danger),
            Point::Open => _ = p.circle_stroke(pos2(line, y), 3.5, Stroke::new(1.5, look.faint)),
        }
    }
}

/// The name of a part, and what can be done about it. The first of them stands at the right edge.
fn heading(ui: &mut Ui, look: &Look, name: &str, main: bool, choices: Vec<(String, &str, Action)>, actions: &mut Vec<Action>) {
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    let used = choose(ui, look, line, main, choices, actions);
    theme::write(ui.painter(), line.left_center(), name, theme::title(23.0), look.text, used - line.left() - 10.0);
}

/// Buttons at the right end of a line. Returns where they begin.
fn choose(ui: &mut Ui, look: &Look, line: Rect, main: bool, choices: Vec<(String, &str, Action)>, actions: &mut Vec<Action>) -> f32 {
    let strong = main && !choices.is_empty();
    let mut right = row(ui, line.translate(vec2(if strong { 0.0 } else { 7.0 }, 0.0)), Layout::right_to_left(Align::Center));
    for (i, (label, hint, action)) in choices.into_iter().enumerate() {
        let response = if strong && i == 0 { button(&mut right, &label, Kind::Main) } else { quiet(&mut right, look, &label) };
        let response = if hint.is_empty() { response } else { response.on_hover_text(hint) };
        if response.clicked() {
            actions.push(action);
        }
        if strong && i == 0 {
            right.add_space(4.0);
        }
    }
    right.min_rect().left()
}

/// Opens a file of the project.
fn open(app: &App, file: &str, line: Option<usize>) -> Action {
    let path = app.local_root().map(|root| Machine::Local.join(&root, file));
    Box::new(move |app, ctx| if let Some(path) = path { app.open_at(ctx, path, line) })
}

fn said(ui: &mut Ui, text: &str, colour: eframe::egui::Color32) {
    ui.add_space(2.0);
    words(ui, text, theme::body(14.0), colour);
}

fn research(app: &App, ui: &mut Ui, look: &Look, next: Next, actions: &mut Vec<Action>) -> Point {
    let Some((seen, parts)) = app.chain.seen.as_ref().and_then(|s| Some((s, s.parts.as_ref()?))) else { return Point::Open };
    let mut choices: Vec<(String, &str, Action)> = Vec::new();
    if let Some(script) = &seen.script {
        if !app.chain.running {
            choices.push((format!("Run {}", file_name(script)), "Runs it in the usual session, below this page", Box::new(|app, ctx| app.run_research(ctx))));
        }
        choices.push(("Open".into(), "", open(app, script, None)));
    }
    heading(ui, look, "Research", next == Next::Research, choices, actions);
    let now = std::time::SystemTime::now();
    let (text, point) = match (&seen.script, seen.found) {
        _ if app.chain.running => ("It runs now.".to_owned(), Point::Open),
        (None, _) => (format!("There is no R or Python script in the folder {} yet.", parts.research), Point::Open),
        (Some(_), None) => ("It has not run yet. Whatever it finds decides what is right.".into(), Point::Open),
        (Some(script), Some(_)) if app.chain.is_older() => (format!("Something in {} has changed since {} ran.", parts.research, file_name(script)), Point::Open),
        (Some(_), Some(found)) => (format!("It decides what is right. {} wrote down what it finds {}.", language(seen), chain::ago(found, now)), Point::Done),
    };
    said(ui, &text, look.soft);
    if seen.others > 0 {
        said(ui, &format!("{} more script{} in {}.", seen.others, if seen.others == 1 { " is" } else { "s are" }, parts.research), look.soft);
    }
    point
}

fn language(seen: &chain::Seen) -> &'static str {
    if seen.script.as_ref().is_some_and(|s| s.ends_with(".py")) { "Python" } else { "R" }
}

fn core(app: &App, ui: &mut Ui, look: &Look, next: Next, actions: &mut Vec<Action>) -> Point {
    let Some(seen) = &app.chain.seen else { return Point::Open };
    let check = app.chain.check.as_ref();
    let runs = check.is_some_and(chain::Check::runs);
    let cargo = app.chain.tools.as_ref().map(|t| t.cargo.is_some());
    let mut choices: Vec<(String, &str, Action)> = Vec::new();
    match cargo {
        Some(true) if runs => choices.push(("Stop".into(), "", Box::new(|app, _| app.stop_check()))),
        Some(true) => choices.push(("Check".into(), "Runs all tests of the project with cargo test", Box::new(|app, ctx| app.check_core(ctx)))),
        Some(false) => choices.push(("Get Rust".into(), "Opens the page of Rust in your browser", Box::new(|_, ctx| ctx.open_url(eframe::egui::OpenUrl::new_tab("https://rustup.rs"))))),
        None => {}
    }
    if let Some(code) = &seen.code {
        choices.push(("Open".into(), "", open(app, code, None)));
    }
    let name = if seen.parts.is_some() { "Core" } else { "Code" };
    heading(ui, look, name, matches!(next, Next::Check | Next::GetRust), choices, actions);
    if cargo == Some(false) {
        said(ui, "Rust is not installed on this computer. It needs no administrator.", look.soft);
        return Point::Open;
    }
    let Some(check) = check else {
        let text = match seen.parts {
            Some(_) => "The same calculation in Rust, which runs everywhere. Nobody has checked yet whether it finds the same as R.",
            None => "Its tests have not run since you opened the project.",
        };
        said(ui, text, look.soft);
        return Point::Open;
    };
    let (text, tone) = check.verdict();
    let stale = app.chain.is_stale();
    said(ui, &text, if tone == Tone::Bad && !stale { look.danger } else { look.soft });
    if stale {
        said(ui, "Something has changed since these tests ran.", look.soft);
    }
    let failures: Vec<_> = check.failures().collect();
    for fault in check.wrong.iter().take(LISTED) {
        problem(app, ui, look, &fault.text, "", Some((&fault.file, fault.line)), actions);
    }
    for test in failures.iter().take(LISTED) {
        problem(app, ui, look, &test.name.replace('_', " "), &test.message, test.line.map(|line| (test.file.as_str(), line)), actions);
    }
    let more = check.wrong.len().saturating_sub(LISTED) + failures.len().saturating_sub(LISTED);
    if more > 0 {
        said(ui, &format!("And {more} more."), look.soft);
    }
    if !runs && !(failures.is_empty() && check.wrong.is_empty()) {
        let label = app.agent_at_hand().map_or("Copy a Request for Your Agent".to_owned(), |name| format!("Ask {name} to Fix It"));
        ui.add_space(6.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let mut place = row(ui, line.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
        if quiet(&mut place, look, &label).on_hover_text("Puts the request into the agents' column. You send it.").clicked() {
            actions.push(Box::new(|app, ctx| app.ask_to_fix_core(ctx)));
        }
    }
    match tone {
        Tone::Bad if !stale => Point::Wrong,
        Tone::Good if app.chain.is_right() => Point::Done,
        _ => Point::Open,
    }
}

/// Something that is wrong, and the line it is about.
fn problem(app: &App, ui: &mut Ui, look: &Look, name: &str, message: &str, place: Option<(&str, usize)>, actions: &mut Vec<Action>) {
    ui.add_space(8.0);
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    let choices = place.map(|(file, line)| (format!("{}, line {line}", file_name(file)), "Open it there", open(app, file, Some(line.saturating_sub(1)))));
    let used = choose(ui, look, line, false, choices.into_iter().collect(), actions);
    theme::write(ui.painter(), line.left_center(), name, theme::strong(13.5), look.text, used - line.left() - 10.0);
    if !message.is_empty() {
        let short: Vec<&str> = message.lines().take(4).collect();
        ui.add(Label::new(RichText::new(short.join("\n")).font(theme::code(12.0)).color(look.soft)).wrap());
    }
}

fn ways(app: &App, ui: &mut Ui, look: &Look, next: Next, actions: &mut Vec<Action>) -> Point {
    let Some((seen, parts)) = app.chain.seen.as_ref().and_then(|s| Some((s, s.parts.as_ref()?))) else { return Point::Open };
    heading(ui, look, "App", false, vec![("Open".into(), "", open(app, &format!("{}/src/main.rs", parts.app), None))], actions);
    said(ui, "The core in the hands of others. The first build takes some minutes.", look.soft);
    ui.add_space(6.0);
    let ready = app.chain.tools.as_ref().is_some_and(|t| t.cargo.is_some());
    let page_is_up = matches!(app.chain.phase(Way::Browser, &app.terminals), Phase::Ready(_));
    let mut any = false;
    for way in Way::SHOWN {
        let phase = app.chain.phase(way, &app.terminals);
        any |= matches!(phase, Phase::Ready(_) | Phase::Open);
        let handing = if way == Way::Window { app.chain.phase(Way::Folder, &app.terminals) } else { Phase::Idle };
        let lacks_part = way == Way::Browser && app.chain.tools.as_ref().is_some_and(|t| t.cargo.is_some() && !t.browser) && !phase.runs();
        let mut choices: Vec<(String, &str, Action)> = Vec::new();
        if lacks_part {
            choices.push(("Get It".into(), "rustup target add wasm32-unknown-unknown", Box::new(|app, ctx| app.get_browser_part(ctx))));
        } else if phase.runs() {
            choices.push(("Stop".into(), "", Box::new(move |app, _| app.end_way(way))));
            if let Phase::Ready(address) = &phase {
                let address = address.clone();
                choices.push(("Open".into(), "", Box::new(move |_, ctx| ctx.open_url(eframe::egui::OpenUrl::new_tab(address)))));
            }
        } else if ready && !(way == Way::Server && page_is_up) {
            let (label, hint) = match way {
                Way::Browser => ("Open in Browser", "Builds the page, starts the server, and opens the page as soon as it is there"),
                Way::Server => ("Start Server", "Builds the server and starts it, only for this computer"),
                _ => ("Open Window", "Builds the program and opens it"),
            };
            choices.push((label.into(), hint, Box::new(move |app, ctx| app.start_way(ctx, way))));
        }
        if way == Way::Window && ready && !handing.runs() {
            choices.push(("Build for Others".into(), "Puts the program into the folder desktop, with everything that it needs", Box::new(|app, ctx| app.start_way(ctx, Way::Folder))));
        }
        let (name, about) = match way {
            Way::Browser => ("In a browser", "For everybody who has the address."),
            Way::Server => ("On a server", "Answers other programs."),
            _ => ("In a window", "The same page as a program of its own."),
        };
        let text = match (&phase, &handing) {
            _ if lacks_part => "Rust still needs its part for browsers.".to_owned(),
            (Phase::Idle, _) if way == Way::Server && page_is_up => "The server behind the page answers other programs, too.".to_owned(),
            (Phase::Building(_), _) => building(&phase),
            (Phase::Ready(address), _) => format!("It answers at {address}, only on this computer."),
            (Phase::Open, _) => "It is open.".into(),
            (Phase::Broken, _) => "It did not work. The terminal says why.".into(),
            (_, Phase::Building(_)) => format!("For others: {}", building(&handing).to_lowercase()),
            (_, Phase::Broken) => "It could not be built. The terminal says why.".into(),
            _ => match seen.handed.filter(|_| way == Way::Window) {
                Some(when) => format!("{about} The folder desktop has one for others, built {}.", chain::ago(when, std::time::SystemTime::now())),
                None => about.to_owned(),
            },
        };
        let bad = phase == Phase::Broken || handing == Phase::Broken && !phase.runs();
        let told = |phase: &Phase| matches!(phase, Phase::Building(_) | Phase::Broken);
        let which = [(way, &phase), (Way::Folder, &handing)].into_iter().find(|w| told(w.1)).and_then(|w| app.chain.terminal_of(w.0));
        if let Some(id) = which {
            choices.push(("Show Terminal".into(), "", Box::new(move |app, _| app.go_to_terminal(id))));
        }
        entry(ui, look, name, &text, if bad { look.danger } else { look.soft }, next == Next::Open && way == Way::Browser, choices, actions);
    }
    if any { Point::Done } else { Point::Open }
}

/// What comes out of a plain project. No longer list than others, as a workspace can have dozens.
fn programs(app: &App, ui: &mut Ui, look: &Look, next: Next, actions: &mut Vec<Action>) -> Point {
    let Some(seen) = &app.chain.seen else { return Point::Open };
    let all = &seen.programs;
    heading(ui, look, if all.len() == 1 { "Program" } else { "Programs" }, false, Vec::new(), actions);
    let ready = app.chain.tools.as_ref().is_some_and(|t| t.cargo.is_some());
    let mut any = false;
    for (i, program) in all.iter().take(LISTED * 2).enumerate() {
        let (way, release) = (Way::Program(program.id), Way::Release(program.id));
        let (phase, handing) = (app.chain.phase(way, &app.terminals), app.chain.phase(release, &app.terminals));
        let terminal = app.chain.terminal_of(way);
        any |= terminal.is_some() && phase != Phase::Broken;
        let mut choices: Vec<(String, &str, Action)> = Vec::new();
        if phase.runs() {
            choices.push(("Stop".into(), "", Box::new(move |app, _| app.end_way(way))));
        } else if ready {
            choices.push(("Run".into(), "Builds the program and runs it in the terminal, with cargo run", Box::new(move |app, ctx| app.start_way(ctx, way))));
        }
        if ready && !handing.runs() && !phase.runs() {
            choices.push(("Build for Others".into(), "Builds the fast version, with cargo build --release", Box::new(move |app, ctx| app.start_way(ctx, release))));
        }
        choices.push(("Open".into(), &program.source, open(app, &program.source, None)));
        let told = if matches!(handing, Phase::Building(_) | Phase::Broken) { app.chain.terminal_of(release) } else { terminal };
        if let Some(id) = told {
            choices.push(("Show Terminal".into(), "", Box::new(move |app, _| app.go_to_terminal(id))));
        }
        let text = match (&phase, &handing) {
            (_, Phase::Building(_)) => format!("For others: {}", building(&handing).to_lowercase()),
            (Phase::Building(_), _) => building(&phase),
            (Phase::Open, _) => "It runs in the terminal.".into(),
            (Phase::Broken, _) => "It ended with a problem. The terminal says which one.".into(),
            (_, Phase::Broken) => "It could not be built. The terminal says why.".into(),
            _ => match program.built {
                Some(when) => format!("{} The one for others is {}, built {}.", program.about, program.release, chain::ago(when, std::time::SystemTime::now())).trim_start().to_owned(),
                None if program.about.is_empty() => program.source.clone(),
                None => program.about.clone(),
            },
        };
        let bad = phase == Phase::Broken || handing == Phase::Broken && !phase.runs();
        entry(ui, look, &program.name, &text, if bad { look.danger } else { look.soft }, next == Next::Open && i == 0, choices, actions);
    }
    if all.len() > LISTED * 2 {
        said(ui, &format!("And {} more.", all.len() - LISTED * 2), look.soft);
    }
    if any { Point::Done } else { Point::Open }
}

fn building(phase: &Phase) -> String {
    match phase {
        Phase::Building(Some((done, all))) => format!("Building, {done} of {all} parts are done…"),
        _ => "Building…".into(),
    }
}

/// One line of a list: a name with a sentence below it, and what can be done.
#[allow(clippy::too_many_arguments)]
fn entry(ui: &mut Ui, look: &Look, name: &str, text: &str, colour: eframe::egui::Color32, main: bool, choices: Vec<(String, &str, Action)>, actions: &mut Vec<Action>) {
    ui.add_space(10.0);
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    let used = choose(ui, look, line, main, choices, actions);
    theme::write(ui.painter(), line.left_center(), name, theme::strong(14.5), look.text, used - line.left() - 10.0);
    words(ui, text, theme::body(13.0), colour);
}

fn data(app: &App, ui: &mut Ui, look: &Look, _: Next, actions: &mut Vec<Action>) -> Point {
    let Some(seen) = &app.chain.seen else { return Point::Open };
    heading(ui, look, "Shared Data", false, Vec::new(), actions);
    if seen.products.is_empty() {
        let folder = seen.parts.as_ref().map_or("", |p| &p.shared);
        said(ui, &format!("Nothing is described in {folder} yet. The app only reads tables that have a description there."), look.soft);
        return Point::Open;
    }
    said(ui, "What the app relies on. A table that stops fitting its description is refused.", look.soft);
    ui.add_space(6.0);
    let now = std::time::SystemTime::now();
    for product in &seen.products {
        let mut choices: Vec<(String, &str, Action)> = vec![("Description".into(), &product.description, open(app, &product.description, None))];
        if product.changed.is_some() {
            choices.insert(0, ("Open".into(), &product.file, open(app, &product.file, None)));
        }
        let keeper = match (product.owner.trim(), product.renewed.trim()) {
            ("", _) => "Nobody is named as its owner yet.".to_owned(),
            (owner, "") => format!("Kept by {owner}."),
            (owner, renewed) => format!("Kept by {owner}, renewed {renewed}."),
        };
        let (text, colour) = match (&product.trouble, product.changed) {
            (Some(trouble), _) => (trouble.clone(), if product.unsure { look.soft } else { look.danger }),
            (None, Some(changed)) => (format!("{keeper} The file changed {}.", chain::ago(changed, now)), look.soft),
            (None, None) => (keeper, look.soft),
        };
        entry(ui, look, &product.name, &text, colour, false, choices, actions);
    }
    if seen.products.iter().any(|p| p.trouble.is_some() && !p.unsure) { Point::Wrong } else { Point::Done }
}
