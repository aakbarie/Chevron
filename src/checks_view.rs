//! What the checks say, above the changes they are about: a sentence first, and what is behind it below.

use eframe::egui::{Align, Label, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::agent::{Task, Who};
use crate::app::App;
use crate::checks::{Fault, State, Test, Tests, Tone, hidden_in};
use crate::document::file_name;
use crate::explorer::name_of;
use crate::theme::{self, Kind, Look, button, describe};
use crate::view::{Action, quiet, row};

/// More than this many failures are not worth reading one by one.
const SHOWN: usize = 12;

fn colour(look: &Look, tone: Tone) -> eframe::egui::Color32 {
    if tone == Tone::Bad { look.danger } else { look.text }
}

/// One line for the column with agents, once there is something to say.
pub fn line(ui: &mut Ui, look: &Look, task: &Task) {
    if let Some((text, tone)) = task.checked() {
        ui.add_space(10.0);
        ui.add(Label::new(RichText::new(text).font(theme::body(13.0)).color(if tone == Tone::Bad { look.danger } else { look.soft })).wrap());
    }
}

/// The section above the changes.
pub fn section(app: &App, ui: &mut Ui, look: &Look, task: &Task, actions: &mut Vec<Action>) {
    let id = task.id;
    let report = &task.checks;
    let tests = report.fits(&task.stands());
    let hidden = task.hidden();
    let runs = app.runs_once_accepted(task);
    if report.wrong.is_empty() && hidden.is_empty() && runs.is_empty() && tests.is_none() && report.has_tests != Some(true) && task.folder.is_local() {
        return about_guide(ui, look, task, actions);
    }
    if !report.wrong.is_empty() {
        let (first, n) = (&report.wrong[0], report.wrong.len());
        let text = if n == 1 { format!("{} has a mistake in it.", file_name(&first.file)) } else { format!("The new code has {n} mistakes in it.") };
        sentence(ui, look, &text, Tone::Bad, |_| {});
        ui.add_space(4.0);
        faults(ui, look, task, &report.wrong, actions);
        ui.add_space(12.0);
    }
    if let Some(text) = hidden_in(&hidden) {
        sentence(ui, look, &text, Tone::Bad, |_| {});
        fact(ui, look, "They don't show in most programs, and can make code look different from what it does. Each has a red mark in the changes below.");
        ui.add_space(4.0);
        faults(ui, look, task, &hidden, actions);
        ui.add_space(12.0);
    }
    if !runs.is_empty() {
        sentence(ui, look, "Some of this can run by itself once you accept it.", Tone::Plain, |_| {});
        fact(ui, look, &about_running(&runs));
        ui.add_space(16.0);
    }
    if let Some(tests) = tests {
        result(app, ui, look, task, tests, actions);
    } else if report.has_tests == Some(true) {
        sentence(ui, look, "Not tested yet.", Tone::Plain, |ui| {
            if button(ui, "Run Tests", Kind::Plain).clicked() {
                actions.push(Box::new(move |app, ctx| app.test_changes(ctx, id)));
            }
        });
        let reach = if app.tests_are_locked(&task.root) { "It gets no network and none of your other files." } else { "It can use the network and all your files." };
        fact(ui, look, &format!("Tests run what {} wrote, on a copy of {}. {reach}", task.who.name(), name_of(&task.root)));
    } else if !task.folder.is_local() && task.waiting() > 0 {
        fact(ui, look, "Chevron has looked whether the new code can be read. It runs tests only for projects on this computer, so run them in a terminal once you have accepted this.");
        ui.add_space(12.0);
    }
    let news = !report.wrong.is_empty() || !hidden.is_empty() || tests.is_some_and(|t| (t.failures().iter().any(|t| !t.before) || !t.broken.is_empty() && !t.broken_before) && !t.runs());
    if news && !task.working {
        ui.add_space(12.0);
        let label = match &task.who {
            Who::Inside(agent) => format!("Ask {} to Correct It", agent.name()),
            Who::Outside(name) => format!("Copy for {name}"),
            Who::Elsewhere(contact) => format!("Ask {} to Correct It", contact.name),
        };
        if button(ui, &label, Kind::Plain).clicked() {
            actions.push(Box::new(move |app, ctx| app.ask_to_correct(ctx, id)));
        }
    }
    ui.add_space(26.0);
    about_guide(ui, look, task, actions);
}

/// What it means that some files run without another click.
fn about_running(files: &[String]) -> String {
    let (names, decide, them) = match files {
        [one] => (one.clone(), "decides", "it"),
        [one, other] => (format!("{one} and {other}"), "decide", "them"),
        [one, other, rest @ ..] => (format!("{one}, {other} and {} more", rest.len()), "decide", "them"),
        [] => return String::new(),
    };
    format!("{names} {decide} what runs when Rust builds this project. Code help does that in the background, at the latest when you save a Rust file again. Read {them} closely, because what runs can use the network and all your files.")
}

/// Code has changed, and the texts about it have not. That can be right, so it is only a remark.
fn about_guide(ui: &mut Ui, look: &Look, task: &Task, actions: &mut Vec<Action>) {
    if task.working || task.asked_about_guide || !crate::guide::forgets_guide(task) {
        return;
    }
    let id = task.id;
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let mut place = row(ui, line.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
    if quiet(&mut place, look, &format!("Ask {} About Them", task.who.name())).on_hover_text("It compares both with its changes, and proposes what has to change.").clicked() {
        actions.push(Box::new(move |app, ctx| app.ask_about_guide(ctx, id)));
    }
    let room = place.min_rect().left() - line.left() - 10.0;
    let text = "The README and the user guide stay as they are.";
    theme::write(ui.painter(), line.left_center(), text, theme::body(13.0), look.soft, room);
    let spot = ui.interact(line.with_max_x(line.left() + room.max(0.0)), ui.scope_id().with("about guide"), Sense::hover());
    spot.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Label, true, text));
    ui.add_space(20.0);
}

/// Something to say, and what can be done about it on the right.
fn sentence(ui: &mut Ui, look: &Look, text: &str, tone: Tone, right: impl FnOnce(&mut Ui)) {
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let mut place = row(ui, line, Layout::right_to_left(Align::Center));
    place.spacing_mut().item_spacing.x = 4.0;
    right(&mut place);
    let end = place.min_rect().left().min(line.right()) - 14.0;
    let galley = theme::set_whole(ui.painter(), text, theme::prose(21.0), colour(look, tone), end - line.left());
    let first = galley.rows.first().map_or(galley.size().y, |r| r.size.y);
    let at = pos2(line.left(), line.center().y - first / 2.0);
    let more = galley.size().y - first;
    if more > 1.0 {
        ui.add_space(more);
    }
    // Screen readers and the tests hear it as well.
    let spot = ui.interact(Rect::from_min_size(at, galley.size()), ui.scope_id().with(("sentence", text)), Sense::hover());
    spot.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Label, true, text));
    ui.painter().galley(at, galley, look.text);
}

fn fact(ui: &mut Ui, look: &Look, text: &str) {
    ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
}

/// Something that is good to know, and below it what can be done about it.
fn remark(ui: &mut Ui, look: &Look, text: &str, label: &str, hint: &str, act: impl FnOnce(&mut App, &eframe::egui::Context) + 'static, actions: &mut Vec<Action>) {
    ui.add_space(4.0);
    fact(ui, look, text);
    let (place, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let ui = &mut row(ui, place.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
    if quiet(ui, look, label).on_hover_text(hint).clicked() {
        actions.push(Box::new(act));
    }
}

fn result(app: &App, ui: &mut Ui, look: &Look, task: &Task, tests: &Tests, actions: &mut Vec<Action>) {
    let id = task.id;
    let (text, tone) = tests.verdict();
    let alone = app.tests_run_alone(&task.root);
    sentence(ui, look, &text, tone, |ui| {
        if tests.runs() {
            if quiet(ui, look, "Stop").clicked() {
                actions.push(Box::new(move |app, _| app.stop_tests(id)));
            }
            return;
        }
        if quiet(ui, look, "Run Again").clicked() {
            actions.push(Box::new(move |app, ctx| app.test_changes(ctx, id)));
        }
        let project = name_of(&task.root);
        let (label, hint) = if alone {
            ("Ask First", format!("Wait for you before the tests of {project} run"))
        } else {
            ("Always Run", format!("Run the tests of {project} by themselves whenever an agent proposes something.\nThat runs what it wrote before you have read it."))
        };
        if quiet(ui, look, label).on_hover_text(hint).clicked() {
            let root = task.root.clone();
            actions.push(Box::new(move |app, ctx| app.let_tests_run_alone(ctx, &root, !alone)));
        }
    });

    let mut facts = Vec::new();
    if !tests.tools.is_empty() {
        facts.push(tests.tools.join(" and "));
    }
    if !tests.runs() && !tests.all.is_empty() {
        facts.push(match tests.took.as_secs() {
            0 => "less than a second".to_owned(),
            1 => "1 second".into(),
            n @ ..120 => format!("{n} seconds"),
            n => format!("{} minutes", (n + 30) / 60),
        });
    }
    match tests.skipped() {
        0 => {}
        n => facts.push(format!("{n} skipped")),
    }
    if tests.locked {
        facts.push("no network, no other files".into());
    }
    if !facts.is_empty() {
        fact(ui, look, &facts.join("  ·  "));
    }
    if let State::Failed(why) = &tests.state {
        ui.add_space(6.0);
        ui.add(Label::new(RichText::new(why).font(theme::code(12.0)).line_height(Some(18.0)).color(look.soft)).wrap());
    }
    // Nobody else would notice that.
    if !tests.runs() && !tests.lacks.is_empty() && !tests.all.is_empty() {
        fact(ui, look, &format!("Some tests did not run, because {} is not installed.", tests.lacks.join(" and ")));
    }
    let changed = task.changed_tests();
    if !changed.is_empty() && !tests.runs() {
        let names: Vec<&str> = changed.iter().map(String::as_str).collect();
        fact(ui, look, &format!("{} changed {} as well, so look at {} yourself.", task.who.name(), crate::team::together(&names), if names.len() == 1 { "it" } else { "them" }));
    }
    if tests.runs() {
        return;
    }
    if tests.locked && tests.may_miss_something() {
        let hint = format!("Run the tests of {} as if you ran them yourself, now and from now on.\nWhat an agent wrote can then use the network and all your files.", name_of(&task.root));
        remark(ui, look, "Tests that need the network or your other files can't work like this.", "Give Them Access", &hint, move |app, ctx| app.lock_tests(ctx, id, false), actions);
    } else if !tests.locked && crate::locked::CAN {
        let hint = format!("Run the tests of {} without the network and without your other files, now and from now on", name_of(&task.root));
        remark(ui, look, "These tests could use the network and all your files.", "Keep Them In", &hint, move |app, ctx| app.lock_tests(ctx, id, true), actions);
    }

    let failures = tests.failures();
    if !tests.broken.is_empty() || !failures.is_empty() {
        ui.add_space(12.0);
        faults(ui, look, task, &tests.broken, actions);
        for test in failures.iter().take(SHOWN) {
            failure(ui, look, task, test, actions);
        }
        rule(ui, look);
        if failures.len() > SHOWN {
            ui.add_space(6.0);
            fact(ui, look, &format!("And {} more.", failures.len() - SHOWN));
        }
        if !tests.left_out.is_empty() {
            ui.add_space(4.0);
            let names: Vec<&str> = tests.left_out.iter().take(3).map(|n| file_name(n)).collect();
            let more = tests.left_out.len() - names.len();
            let names = if more > 0 { format!("{} and {more} more", names.join(", ")) } else { crate::team::together(&names) };
            let hint = "The copy stays on this computer, and goes away after the tests";
            remark(ui, look, &format!("The copy does not have {names}, which may hold data."), "Copy These Too", hint, move |app, ctx| app.copy_data_too(ctx, id), actions);
        }
    }
    if !tests.remarks.is_empty() {
        ui.add_space(12.0);
        ui.label(RichText::new("About the style of the new lines").font(theme::strong(12.5)).color(look.soft));
        ui.add_space(4.0);
        faults(ui, look, task, &tests.remarks, actions);
    }
}

fn rule(ui: &mut Ui, look: &Look) {
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, look.line));
}

/// A place in the code that opens with a click, at the end of a line. Returns where it starts.
fn place(ui: &mut Ui, look: &Look, line: Rect, task: &Task, file: &str, number: Option<usize>, actions: &mut Vec<Action>) -> f32 {
    let mut right = row(ui, line.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
    let label = number.map_or(file_name(file).to_owned(), |n| format!("{}, line {n}", file_name(file)));
    let response = quiet(&mut right, look, &label).on_hover_text(file);
    if response.clicked() {
        let (path, line) = (crate::machine::Machine::Local.join(&task.root, file), number.map(|n| n - 1));
        actions.push(Box::new(move |app, ctx| app.open_at(ctx, path, line)));
    }
    response.rect.left()
}

fn failure(ui: &mut Ui, look: &Look, task: &Task, test: &Test, actions: &mut Vec<Action>) {
    rule(ui, look);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let end = place(ui, look, line, task, &test.file, test.line, actions) - 8.0;
    let ink = if test.before { look.soft } else { look.text };
    let spot = ui.interact(line.with_max_x(end), ui.scope_id().with(("test", &test.file, &test.name)), Sense::hover());
    describe(&spot, false, &test.name);
    let used = theme::write(ui.painter(), line.left_center(), &test.name, theme::strong(13.5), ink, end - line.left());
    if test.before {
        theme::write(ui.painter(), pos2(used + 10.0, line.center().y), "failed before", theme::body(12.5), look.soft, end - used - 10.0);
        return;
    }
    if !test.message.is_empty() {
        let lines: Vec<&str> = test.message.lines().take(8).collect();
        ui.add(Label::new(RichText::new(lines.join("\n")).font(theme::code(12.0)).line_height(Some(18.0)).color(look.soft)).wrap());
        ui.add_space(10.0);
    }
}

fn faults(ui: &mut Ui, look: &Look, task: &Task, faults: &[Fault], actions: &mut Vec<Action>) {
    for fault in faults.iter().take(SHOWN) {
        rule(ui, look);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        let end = place(ui, look, line, task, &fault.file, Some(fault.line), actions) - 8.0;
        theme::write(ui.painter(), line.left_center(), &fault.text, theme::body(13.0), look.text, end - line.left());
    }
    rule(ui, look);
}
