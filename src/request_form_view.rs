//! A new request, with one question on each page, so that nobody is put off by a long form.

use eframe::egui::{Id, Key, Margin, Modifiers, RichText, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::app::App;
use crate::board_view::tick;
use crate::deploy_view::small;
use crate::requests::{Answer, Form, Office, Question, Sort, Work};
use crate::requests_view::{dot, words};
use crate::theme::{self, Kind as Style, Look, button, describe};
use crate::view::{Action, quiet};

const WIDE: f32 = 640.0;

pub fn page(app: &mut App, ui: &mut Ui, look: &Look, office: &Office, actions: &mut Vec<Action>) {
    let focus = std::mem::take(&mut app.requests.focus);
    let saving = app.requests.does("", Work::Submit);
    let Some(form) = &mut app.requests.unfinished.form else { return app.requests.writing = false };
    let last = Form::pages(office) - 1;
    form.page = form.page.min(last);
    let question = form.page.checked_sub(2).and_then(|i| office.questions.get(i));

    ui.add_space(22.0);
    let part = match (form.page, question) {
        (0 | 1, _) => "In your own words",
        (_, Some(question)) => &question.section,
        _ => "Before the requirements are drafted",
    };
    small(ui, &format!("{} of {}  ·  {part}", form.page + 1, last + 1), look.soft);
    ui.add_space(8.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width().min(WIDE), 3.0), Sense::hover());
    ui.painter().rect_filled(line, 1.5, look.fill);
    ui.painter().rect_filled(line.with_max_x(line.left() + line.width() * (form.page + 1) as f32 / (last + 1) as f32), 1.5, look.accent);
    ui.add_space(26.0);

    let (title, help) = match (form.page, question) {
        (0, _) => ("What is the problem?", "Say it as you would to a colleague: what happens, how often, and what it costs you."),
        (1, _) => ("If you had one wish, what would it be?", "Imagine that anything is possible. What would your day look like then?"),
        (_, Some(question)) => (question.text.as_str(), question.help.as_str()),
        _ => ("Is everything right?", "You can still change each answer. Once it is submitted, your words stay as they are."),
    };
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width().min(WIDE));
        words(ui, title, theme::prose(28.0), look.text);
        if !help.is_empty() {
            ui.add_space(6.0);
            words(ui, help, theme::body(13.5), look.soft);
        }
        ui.add_space(18.0);
        match (form.page, question) {
            (0, _) => {
                long(ui, look, "problem", &mut form.problem, "Every Monday…", 7, focus);
                ui.add_space(14.0);
                small(ui, "Your name", look.soft);
                ui.add_space(3.0);
                short(ui, look, "requester", &mut form.requester, "", false);
            }
            (1, _) => long(ui, look, "wishlist", &mut form.wishlist, "I wish…", 7, focus),
            (_, Some(question)) => ask(ui, look, question, form.answers.entry(question.id.clone()).or_default(), focus),
            _ => everything(ui, look, office, form),
        }
    });

    let problem = form.problem(office, form.page);
    if form.told && let Some(problem) = &problem {
        ui.add_space(10.0);
        words(ui, problem, theme::body(13.0), look.danger);
    }
    ui.add_space(22.0);
    let page = form.page;
    let mut go = None;
    ui.horizontal_wrapped(|ui| {
        if page == last {
            if ui.add_enabled_ui(!saving, |ui| button(ui, if saving { "Submitting…" } else { "Submit Request" }, Style::Main)).inner.clicked() {
                actions.push(Box::new(|app, ctx| app.submit_request(ctx)));
            }
        } else if button(ui, "Continue", Style::Main).clicked() {
            go = Some(true);
        }
        if page > 0 && button(ui, "Back", Style::Plain).clicked() {
            go = Some(false);
        }
        if quiet(ui, look, "Finish Later").on_hover_text("What you wrote is kept on this computer").clicked() {
            actions.push(Box::new(|app, _| app.requests.writing = false));
        }
    });
    // In a field with several lines, Enter begins the next one.
    let on = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) || (ui.memory(|m| m.focused().is_none()) && ui.input(|i| i.key_pressed(Key::Enter)));
    if on && page < last {
        go = Some(true);
    }
    // What the rules said about it may be right now. They look at it again in the end.
    if go == Some(true) {
        form.wrong.remove(&Form::name(office, page));
    }
    match go {
        Some(true) if form.problem(office, page).is_some() => {
            // The place to put it right is where the next letter goes.
            (form.told, app.requests.focus) = (true, true);
            ui.ctx().request_repaint();
        }
        Some(on) => {
            form.page = if form.checking && on { last } else if on { page + 1 } else { page - 1 };
            (form.told, form.checking, app.requests.focus) = (false, form.checking && !on, true);
            ui.ctx().request_repaint();
        }
        None => {}
    }
}

fn long(ui: &mut Ui, look: &Look, name: &'static str, text: &mut String, hint: &str, rows: usize, focus: bool) {
    let hint = RichText::new(hint.to_owned()).color(look.soft).font(theme::body(15.0));
    let input = TextEdit::multiline(text).id(Id::unique(("request", name))).desired_rows(rows).hint_text(hint).font(theme::body(15.0));
    let input = ui.add(input.margin(Margin::symmetric(14, 11)).desired_width(f32::INFINITY));
    if focus {
        input.request_focus();
    }
}

fn short(ui: &mut Ui, look: &Look, name: &'static str, text: &mut String, hint: &str, focus: bool) {
    let hint = RichText::new(hint.to_owned()).color(look.soft).font(theme::body(15.0));
    let input = TextEdit::singleline(text).id(Id::unique(("request", name))).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(14, 10));
    let input = ui.add(input.desired_width(ui.available_width().min(360.0)));
    if focus {
        input.request_focus();
    }
}

fn ask(ui: &mut Ui, look: &Look, question: &Question, answer: &mut Answer, focus: bool) {
    if matches!(question.sort, Sort::Text | Sort::Name) {
        let mut text = answer.value.join(" ");
        match question.sort {
            Sort::Text => long(ui, look, "answer", &mut text, "", 5, focus),
            _ => short(ui, look, "answer", &mut text, "", focus),
        }
        answer.value = if text.is_empty() { Vec::new() } else { vec![text] };
        return;
    }
    if question.sort == Sort::Many {
        small(ui, "Choose all that fit", look.soft);
        ui.add_space(4.0);
    }
    for option in &question.options {
        let on = answer.value.contains(option);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
        describe(&response, on, option);
        let p = ui.painter();
        p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
        if on || response.hovered() || response.has_focus() {
            p.rect_filled(rect.shrink2(vec2(0.0, 1.5)), 9.0, if on { look.fill } else { look.hover });
        }
        let at = pos2(rect.left() + 18.0, rect.center().y);
        match question.sort {
            Sort::Many => tick(ui, look, at, on),
            _ => dot(ui, look, at, on),
        }
        theme::write(ui.painter(), pos2(rect.left() + 40.0, rect.center().y), option, if on { theme::strong(14.0) } else { theme::body(14.0) }, look.text, rect.width() - 50.0);
        if response.clicked() {
            question.choose(answer, option);
        }
    }
    if question.wants_detail(answer) {
        ui.add_space(12.0);
        small(ui, &question.detail, look.soft);
        ui.add_space(3.0);
        short(ui, look, "detail", &mut answer.detail, "", false);
    }
}

/// The last page, with everything that was said.
fn everything(ui: &mut Ui, look: &Look, office: &Office, form: &mut Form) {
    let mut change = None;
    for page in 0..Form::pages(office) - 1 {
        let (title, said) = match page {
            0 => ("The problem", form.problem.clone()),
            1 => ("The wish", form.wishlist.clone()),
            _ => {
                let question = &office.questions[page - 2];
                (question.text.as_str(), form.answers.get(&question.id).map(Answer::said).unwrap_or_default())
            }
        };
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
        ui.add_space(9.0);
        ui.horizontal_top(|ui| {
            let width = ui.available_width() - 78.0;
            ui.vertical(|ui| {
                ui.set_width(width.max(40.0));
                words(ui, title, theme::body(12.5), look.soft);
                ui.add_space(2.0);
                match form.problem(office, page) {
                    Some(problem) => words(ui, &problem, theme::body(13.5), look.danger),
                    None if said.trim().is_empty() => words(ui, "No answer", theme::body(13.5), look.faint),
                    None => words(ui, said.trim(), theme::body(13.5), look.text),
                }
            });
            if ui.push_id(page, |ui| quiet(ui, look, "Change")).inner.on_hover_text(title).clicked() {
                change = Some(page);
            }
        });
        ui.add_space(9.0);
    }
    if let Some(page) = change {
        (form.page, form.checking, form.told) = (page, true, false);
    }
}
