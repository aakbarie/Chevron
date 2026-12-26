//! Turns an approved request into work: an epic with its specification, and tasks that keep the names of the
//! requirements they are for.
//!
//! Those names are the thread through everything that follows. A task has them, so an agent reads them, its tests
//! can carry them, and the history says which requirement a change was for.

use crate::board::{self, Board, Idea, Kind};
use crate::delivery;
use crate::explorer::name_of;
use crate::machine::{Expect, Fault, Machine};
use crate::requests::{Decision, Outline, Request, Requirement, first_sentence, moment, shorten};
use crate::spec::QUESTIONS;

const TITLE: usize = 120;
/// So many of the same words in a row are no accident.
const RUN: usize = 5;

/// The full name of a requirement, which no other request has as well.
fn full(request: &Request, requirement: &str) -> String {
    format!("{}/{requirement}", request.id)
}

fn list(lines: impl IntoIterator<Item = String>) -> String {
    lines.into_iter().map(|l| format!("- {l}\n")).collect()
}

fn no_full_stop(text: &str) -> &str {
    text.trim_end_matches('.')
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Whether a text names or quotes the person who asked. Fixed rules quote them to sum up a request, and a model
/// may do the same. What they said is for the people who decide, and not for every agent.
fn quotes(request: &Request, text: &str) -> bool {
    let has = |all: &[String], some: &[String]| !some.is_empty() && all.windows(some.len()).any(|w| w == some);
    let here = words(text);
    if has(&here, &words(&request.requester)) {
        return true;
    }
    let answers = request.answers.values().flat_map(|a| a.value.iter().chain([&a.detail]));
    let said: Vec<Vec<String>> = [&request.problem, &request.wishlist].into_iter().chain(answers).map(|t| words(t)).collect();
    let marked = text.split('“').skip(1).filter_map(|t| t.split_once('”')).map(|(t, _)| words(t));
    let runs = here.windows(RUN).map(<[String]>::to_vec);
    marked.chain(runs).any(|some| said.iter().any(|all| has(all, &some)))
}

/// A text for agents, or `instead` if it has the words of the person who asked.
fn unless_quoted(request: &Request, text: &str, instead: &str) -> String {
    if quotes(request, text) { instead.into() } else { text.into() }
}

/// Stands for words that agents do not get.
const ASK: &str = "(This repeats the words of the person who asked, so ask the user.)";

/// What it is about, in one sentence. Agents see this, so it is empty if only the person's own words are there.
pub fn about(request: &Request, plan: &Outline) -> String {
    let sentence = first_sentence(&plan.summary, 200);
    if quotes(request, &sentence) { String::new() } else { sentence }
}

/// A name for the epic to begin with. The user can change it.
pub fn name(request: &Request, plan: &Outline) -> String {
    shorten(no_full_stop(&about(request, plan)), 60)
}

/// What an approved request would put on a board, with the epic first.
pub fn ideas(request: &Request, plan: &Outline, name: &str) -> Vec<Idea> {
    let day = request.approval.as_ref().and_then(|(_, when)| moment(when)).map_or(String::new(), |t| t.format(", approved on %Y-%m-%d").to_string());
    let mut out = vec![Idea {
        id: "epic".into(),
        kind: Kind::Epic,
        title: shorten(name.trim(), TITLE),
        text: format!("From request {}{day}.", request.id),
        meets: vec![request.id.clone()],
        ..Default::default()
    }];
    let question = |n: usize| request.open.get(n.wrapping_sub(1)).map(|o| (format!("question {n}"), o));
    // A question that work waits for is a task as well. It belongs to a person, so no agent can take it.
    let mut asked: Vec<usize> = plan.steps.iter().flat_map(|s| s.waits_for.iter().copied()).filter(|n| question(*n).is_some()).collect();
    asked.sort();
    asked.dedup();
    for (id, open) in asked.iter().filter_map(|n| question(*n)) {
        out.push(Idea {
            id: id.clone(),
            title: shorten(&format!("Decide: {}", unless_quoted(request, &open.question, &format!("{id} of the request"))), TITLE),
            text: [unless_quoted(request, &open.question, ASK).as_str(), &unless_quoted(request, &open.why, ""), "Only a person can answer this. Work that depends on it waits until this is done."].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n"),
            done_when: vec!["The answer is written here as a comment".into()],
            part_of: Some("epic".into()),
            who: Some(if open.owner.is_empty() { "Business owner".into() } else { open.owner.clone() }),
            ..Default::default()
        });
    }
    let step = |n: usize| format!("step {n}");
    for (i, one) in plan.steps.iter().enumerate() {
        let mut text = vec![one.goal.clone()];
        text.push(one.steps.iter().enumerate().map(|(i, s)| format!("{}. {s}\n", i + 1)).collect());
        if !one.prepares.is_empty() {
            text.push(format!("This also prepares {}, which a later task completes.", one.prepares.join(", ")));
        }
        if !one.policies.is_empty() {
            text.push(format!("The organization's own policies apply here. Ask the user what they say:\n{}", list(one.policies.iter().cloned())));
        }
        let before = one.after.iter().filter(|n| (1..=i).contains(*n)).map(|n| step(*n));
        out.push(Idea {
            id: step(i + 1),
            title: shorten(&one.title, TITLE),
            text: text.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n"),
            done_when: one.done_when.clone(),
            part_of: Some("epic".into()),
            after: before.chain(one.waits_for.iter().filter_map(|n| Some(question(*n)?.0))).collect(),
            meets: one.meets.iter().map(|r| full(request, r)).collect(),
            ..Default::default()
        });
    }
    out
}

/// Where agents find the agreed examples, and whether there are more. Without that, an agent could write the answers
/// that it sees right into the code.
fn examples(request: &Request) -> String {
    let mut out = String::new();
    if request.seal.is_some() && request.shown {
        out += &format!("\nExamples of this were agreed as well. They are tests in {}, and stay as they are.\n", delivery::tests_for(&request.id));
    }
    if request.seal.is_some() && request.kept {
        out += "\nBefore a release, the app is also checked against examples that agents don't get. So work out every answer, also for other numbers.\n";
    }
    out
}

/// The page about the epic. Agents get it with every task, so it has what was approved, and not what the person
/// who asked had said in their own words.
pub fn page(request: &Request, plan: &Outline, name: &str) -> String {
    let some = |decision: Decision| request.requirements.iter().filter(move |r| r.decision == decision);
    let note = |r: &Requirement| Some(unless_quoted(request, &r.note, "")).filter(|n| !n.is_empty()).map_or(String::new(), |n| format!(" Note: {n}"));
    let line = |r: &Requirement| format!("{}: {}{}", r.id, r.statement, note(r));
    // Nobody has approved this wording, so it may still be that of the person who asked.
    let rejected = |r: &Requirement| format!("{}: {}{}", r.id, unless_quoted(request, &r.statement, ASK), note(r));
    let mut open: Vec<String> = request.open.iter().map(|o| (unless_quoted(request, &o.question, ASK), &o.owner)).map(|(q, owner)| if owner.is_empty() { q } else { format!("{q} ({owner})") }).collect();
    let (quoted, plain): (Vec<&String>, Vec<&String>) = plan.discovery.iter().partition(|d| quotes(request, d));
    open.extend(plain.iter().map(|d| format!("To find out first: {d}")));
    if !quoted.is_empty() {
        open.push("To find out first: How is this done today, step by step, and where is it recorded? The request describes it, so ask the user.".into());
    }
    open.extend(plan.risks.iter().map(|(risk, help)| if help.is_empty() { format!("Risk: {risk}") } else { format!("Risk: {}. {help}", no_full_stop(risk)) }));
    let summary = [&plan.summary, &request.summary].into_iter().find(|s| !s.is_empty() && !quotes(request, s));
    let or_nothing = |text: String| if text.is_empty() { "Nothing.\n".to_owned() } else { text };
    let answers = [
        format!("{}\n", summary.map_or("To meet the approved requirements below.", String::as_str)),
        format!("These requirements of request {} are approved. Their wording is binding.\n\n{}{}", request.id, list(some(Decision::Confirmed).map(line)), examples(request)),
        or_nothing(list(some(Decision::Rejected).map(rejected))),
        or_nothing(list(open)),
    ];
    let mut out = format!("# {}\n", shorten(name.trim(), TITLE));
    for (question, answer) in QUESTIONS.iter().zip(answers) {
        out += &format!("\n## {question}\n\n{answer}");
    }
    out
}

/// Put all of it on the board of a project. Returns the keys, with that of the epic first.
pub fn place(root: &str, request: &Request, name: &str) -> Result<Vec<String>, String> {
    let plan = request.plan.as_ref().filter(|_| request.approval.is_some()).ok_or("Only an approved request with a plan can go on the board.")?;
    let board = Board::load(root, &Board::default());
    if let Some(epic) = board.items.iter().find(|i| i.meets.contains(&request.id)) {
        return Err(format!("It is there already, as {} {}.", epic.key, epic.title));
    }
    let ideas = ideas(request, plan, name);
    if let Some(problem) = board::problem(&board, &ideas) {
        return Err(problem);
    }
    let keys = board::accept(root, name_of(root), &ideas, &vec![true; ideas.len()])?;
    let epic = keys.first().ok_or("Nothing was added.")?;
    match Machine::Local.write(&board::spec_file(root, epic), page(request, plan, name).as_bytes(), &Expect::New) {
        Ok(_) => Ok(keys),
        Err(Fault::Exists | Fault::Changed) => Err(format!("The tasks are on the board. The page about {epic} was there already, and stayed as it was.")),
        Err(Fault::Other(e)) => Err(format!("The tasks are on the board, but the page about {epic} could not be written: {e}")),
    }
}
