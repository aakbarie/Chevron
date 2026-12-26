//! The part of a request's page where the business owner says how to tell that a requirement is met, and which earlier
//! checks no longer count.

use eframe::egui::{Frame, Id, Margin, Popup, Response, RichText, ScrollArea, Sense, TextEdit, Ui, pos2, vec2};

use crate::agreed::{Check, OWNER};
use crate::app::App;
use crate::board_view::tick;
use crate::deploy_view::small;
use crate::requests::{Choice, Request, Requirement, shorten};
use crate::requests_view::{WIDE, field, section, words};
use crate::theme::{self, Kind as Style, Look, button, describe};
use crate::view::quiet;

/// A place to type, with its name above it.
fn named(ui: &mut Ui, look: &Look, name: &str, input: TextEdit) -> Response {
    let label = ui.label(RichText::new(name).font(theme::body(12.5)).color(look.soft));
    ui.add_space(3.0);
    ui.add(input).labelled_by(label.id)
}

/// Something to tick, in as many lines as it needs, with where it comes from below. Returns whether it was clicked.
fn option(ui: &mut Ui, look: &Look, on: bool, text: &str, below: &str) -> bool {
    let room = (ui.available_width().min(WIDE) - 28.0).max(20.0);
    let main = ui.painter().layout(text.to_owned(), theme::body(13.0), look.text, room);
    let more = ui.painter().layout(below.to_owned(), theme::code(11.5), look.soft, room);
    let under = if below.is_empty() { 0.0 } else { more.size().y + 2.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(main.size().x.max(more.size().x) + 28.0, main.size().y + under + 10.0), Sense::click());
    // Two earlier requests can have the same check, and only its name tells them apart.
    describe(&response, on, &if below.is_empty() { text.to_owned() } else { format!("{text} {below}") });
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect.expand2(vec2(5.0, 0.0)), 7.0, look.hover);
    }
    tick(ui, look, pos2(rect.left() + 9.0, rect.top() + 14.0), on);
    let at = pos2(rect.left() + 26.0, rect.top() + 5.0);
    let next = at + vec2(0.0, main.size().y + 2.0);
    ui.painter().galley(at, main, look.text);
    if !below.is_empty() {
        ui.painter().galley(next, more, look.soft);
    }
    response.clicked()
}

/// One of several things, which are in a list that opens. Returns the one that was chosen.
fn pick(ui: &mut Ui, look: &Look, name: &str, shown: &str, width: f32, all: &[(String, String)]) -> Option<String> {
    let (rect, response) = ui.allocate_exact_size(vec2(width.min(ui.available_width()), 34.0), Sense::click());
    describe(&response, false, &format!("{name}: {shown}"));
    let warm = response.hovered() || response.has_focus();
    ui.painter().rect_filled(rect, 8.0, if warm { look.hover } else { look.fill });
    theme::write(ui.painter(), pos2(rect.left() + 12.0, rect.center().y), shown, theme::body(13.5), look.text, (rect.width() - 38.0).max(0.0));
    theme::disclosure(ui.painter(), pos2(rect.right() - 15.0, rect.center().y + 1.0), 1.0, look.soft);
    let mut out = None;
    Popup::menu(&response).show(|ui| {
        ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            for (key, label) in all {
                if ui.button(label).clicked() {
                    out = Some(key.clone());
                }
            }
        });
    });
    out
}

// ---- The checks of one requirement

/// All of them, to change. The rules read what was typed when it is saved.
pub fn editor(app: &mut App, ui: &mut Ui, look: &Look, full: &str, requirement: &Requirement, choice: &mut Choice) {
    let mut all = choice.checks(requirement).to_vec();
    let before = all.clone();
    let roles = app.requests.office.as_ref().map(|o| o.roles.clone()).unwrap_or_default();
    let place = |i: usize| Id::unique(("first field of a check", requirement.id.as_str(), i));
    ui.add_space(10.0);
    small(ui, "Done when", look.soft);
    let mut gone = None;
    for (i, check) in all.iter_mut().enumerate() {
        ui.add_space(8.0);
        let unclear = app.requests.unclear.get(&(full.to_owned(), i)).cloned();
        ui.push_id(("check", i), |ui| {
            Frame::new().fill(look.side).corner_radius(11.0).inner_margin(Margin { left: 16, right: 16, top: 8, bottom: 14 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if head(ui, look, requirement, check) {
                    gone = Some(i);
                }
                if check.example { example(ui, look, check, place(i)) } else { question(ui, look, check, &roles, place(i)) }
                if let Some(why) = unclear {
                    ui.add_space(8.0);
                    words(ui, &why_of(&why), theme::body(13.0), look.danger);
                }
            });
        });
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        for (label, is_example) in [("Add an Example", true), ("Add a Question", false)] {
            if button(ui, label, Style::Plain).on_hover_text(format!("For {}", requirement.id)).clicked() {
                ui.memory_mut(|m| m.request_focus(place(all.len())));
                all.push(Check::new(is_example));
            }
        }
    });
    ui.add_space(8.0);
    words(ui, "Use an example where the answer is a number or a text, and make up its values: nothing about real people. A question is for what only a person can judge.", theme::body(12.5), look.soft);
    if let Some(i) = gone {
        all.remove(i);
        app.requests.unclear.retain(|(name, _), _| name != full);
    }
    if all != before {
        // What the rules said about a check is about how it was.
        let same = |i: usize| all.get(i) == before.get(i);
        app.requests.unclear.retain(|(name, i), _| name != full || same(*i));
        choice.checks = Some(all);
    }
}

/// The rules say "the answer is empty". On its own, that is a sentence.
fn why_of(why: &str) -> String {
    let mut letters = why.trim().chars();
    let why: String = letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect());
    if why.ends_with(['.', '?', '!']) { why } else { why + "." }
}

/// What it is, and a way to take it away again. Returns whether somebody did.
fn head(ui: &mut Ui, look: &Look, requirement: &Requirement, check: &Check) -> bool {
    let (name, spoken) = match (check.example, check.id.as_str()) {
        (true, "") => ("New example".to_owned(), "the new example".to_owned()),
        (false, "") => ("New question".into(), "the new question".into()),
        (true, id) => (format!("Example {id}"), format!("example {id}")),
        (false, id) => (format!("Question {id}"), format!("question {id}")),
    };
    let mut gone = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(&name).font(theme::strong(12.5)).color(look.text));
        let remove = quiet(ui, look, "Remove");
        describe(&remove, false, &format!("Remove {spoken} of {}", requirement.id));
        gone = remove.clicked();
    });
    ui.add_space(6.0);
    gone
}

fn line<'a>(look: &Look, text: &'a mut String, hint: &str) -> TextEdit<'a> {
    let hint = RichText::new(hint.to_owned()).color(look.soft).font(theme::body(13.5));
    TextEdit::singleline(text).hint_text(hint).font(theme::body(13.5)).margin(Margin::symmetric(12, 8)).desired_width(f32::INFINITY)
}

fn example(ui: &mut Ui, look: &Look, check: &mut Check, first: Id) {
    named(ui, look, "What is worked out", line(look, &mut check.name, "Gross pay").id(first));
    ui.add_space(10.0);
    let Check { inputs, answer, within, .. } = check;
    let values = |ui: &mut Ui, inputs: &mut String| {
        named(ui, look, "From these values, one on each line", field(look, inputs, "Hours = 45\nRate = 48", 4, 13.5));
    };
    let result = |ui: &mut Ui, answer: &mut String, within: &mut String| {
        named(ui, look, "The right answer", line(look, answer, "2280"));
        ui.add_space(10.0);
        named(ui, look, "May be off by", line(look, within, "0, or 0.005 for money"));
    };
    if ui.available_width() < 460.0 {
        values(ui, inputs);
        ui.add_space(10.0);
        result(ui, answer, within);
    } else {
        ui.columns(2, |sides| {
            values(&mut sides[0], inputs);
            result(&mut sides[1], answer, within);
        });
    }
    ui.add_space(8.0);
    if option(ui, look, check.shown, "Agents may see this example", "") {
        check.shown = !check.shown;
    }
    if !check.shown {
        words(ui, "It is only used to check the finished app, so nobody can write the answer into the code.", theme::body(12.5), look.soft);
    }
}

fn question(ui: &mut Ui, look: &Look, check: &mut Check, roles: &[String], first: Id) {
    named(ui, look, "What has to be true, or a question", field(look, &mut check.question, "Can you find every clinic on the page?", 2, 13.5).id(first));
    ui.add_space(10.0);
    small(ui, "Who answers before the app goes live", look.soft);
    ui.add_space(3.0);
    let shown = if check.who.is_empty() { OWNER.to_owned() } else { check.who.clone() };
    let mut all: Vec<(String, String)> = roles.iter().map(|r| (r.clone(), r.clone())).collect();
    if !roles.contains(&shown) {
        all.push((shown.clone(), shown.clone()));
    }
    if let Some(who) = pick(ui, look, "Who answers", &shown, 260.0, &all) {
        check.who = who;
    }
}

// ---- What was agreed on earlier

/// Which earlier request this one changes, and what ends with it.
pub fn earlier(app: &mut App, ui: &mut Ui, look: &Look, request: &Request) {
    let page = &app.requests;
    let mut review = page.unfinished.reviews.get(&request.id).cloned().unwrap_or_default();
    let mut all: Vec<(String, String)> = page.before(request).iter().map(|r| (r.id.clone(), format!("{}  ·  {}", shorten(&r.title, 60), r.id))).collect();
    let now = review.follows(request).map(str::to_owned);
    if !page.office.as_ref().is_some_and(|o| o.checks) || (all.is_empty() && now.is_none()) {
        return;
    }
    let before = review.clone();
    let shown = now.as_ref().map(|id| page.get(id).map_or(id.clone(), |r| format!("{}  ·  {id}", shorten(&r.title, 60))));
    let still: Vec<(String, String)> = now.iter().flat_map(|id| page.still_counts(id)).map(|(name, check)| (name, check.said())).collect();
    section(ui, look, "Earlier Requests");
    words(ui, "Does this change what was agreed in an earlier request?", theme::body(13.0), look.text);
    ui.add_space(6.0);
    const NEW: &str = "No, this is new";
    all.insert(0, (String::new(), NEW.into()));
    if let Some(id) = pick(ui, look, "The request that this one changes", shown.as_deref().unwrap_or(NEW), WIDE, &all) {
        review.follow(request, &id);
    }
    if !still.is_empty() {
        ui.add_space(10.0);
        words(ui, "Everything that was agreed there still counts, and is checked again before the app goes live. Tick what no longer counts.", theme::body(12.5), look.soft);
        ui.add_space(4.0);
        for (name, said) in &still {
            if option(ui, look, review.replaces(request).contains(name), said, name) {
                review.end(request, name);
            }
        }
    }
    if review != before {
        app.requests.unfinished.reviews.insert(request.id.clone(), review);
    }
}

/// What ended with a request that is approved.
pub fn ended(app: &App, ui: &mut Ui, look: &Look, request: &Request) {
    if request.replaces.is_empty() {
        return;
    }
    section(ui, look, "No Longer Counts");
    words(ui, "These were agreed on earlier, and ended with this request.", theme::body(13.0), look.soft);
    for name in &request.replaces {
        ui.add_space(8.0);
        if let Some(check) = app.requests.check(name) {
            words(ui, &check.said(), theme::body(13.0), look.text);
        }
        words(ui, name, theme::code(11.5), look.soft);
    }
}
