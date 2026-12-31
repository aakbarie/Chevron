//! The README and the user guide of a project: part of the work from the first day, and right again after every change.
//!
//! A new project starts with both, and with `AGENTS.md`, which tells every coding agent to keep them up to date and
//! how to write them. Agents that start in the folder read that file by themselves, and those that work through
//! Chevron get it with their first question. Chevron keeps the list of files in the README itself, and notices what
//! is wrong: links that lead nowhere, pictures that nobody has taken, and code that is newer than the guide.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use dataflow::Sort;
use eframe::egui::{ColorImage, Context, TextureHandle};

use crate::app::{App, Dialog, Event, Pick};
use crate::document::file_name;
use crate::explorer::name_of;
use crate::folder::{self, Folder};
use crate::machine::{Expect, Fault, Machine};
use crate::markdown::{self, Placed};
use crate::session::decode;
use crate::spec;

pub const README: &str = "README.md";
pub const GUIDE: &str = "docs/user-guide.md";
pub const RULES: &str = "AGENTS.md";

/// The parts that every guide has. What people want to do comes between the second and the third.
pub const PARTS: [&str; 4] = ["What you need", "First steps", "If something goes wrong", "What the words mean"];
const HOW: &str = "How to …";

/// Agents get no more than this of the file with instructions.
const LONGEST: usize = 12_000;
/// The list in the README ends after this many.
const LISTED: usize = 60;
/// What is saved together does not arrive at the same second.
const TOGETHER: Duration = Duration::from_secs(120);

const LINK: &str = "The [user guide](docs/user-guide.md) shows how to use it.";
pub const BEGIN: &str = "<!-- files: Chevron keeps this list up to date. Remove this line to write it yourself. -->";
pub const END: &str = "<!-- end of files -->";

// ---- What a new project starts with

/// What an agent is told in one breath, where there is no room for more.
pub const IN_SHORT: &str = "README.md and docs/user-guide.md are part of the work. When a change alters what people see, do or run, propose the new text for both together with the code, and if nothing in them has to change, say so in one sentence.";

/// How to keep the two up to date, and how to write them.
const WORK: &str = "\
## The README and the user guide are part of the work

A change is finished when both are right again. Propose the code and the text together, for the same task.

- `README.md` is for people who work on the project. It says what the project does and why, how to run it, and who looks after it. Two pages are enough.
- `docs/user-guide.md` is for people who use the result and never see the code.
- Before you finish, compare both with what you changed: names on the screen, files, commands, the order of steps, and pictures. If nothing has to change, say so in one sentence.
- Describe only what exists. Check every step and every name in the code.
- Begin each file of code with a comment that says in one sentence what the file does. Chevron makes the list of files in the README from these sentences, so leave that list alone.
";

pub const WRITING: &str = "\
## How to write the guide

- Write for someone who does not know the project. Say “you”, and use short sentences and everyday words.
- Give each thing that people want to do a section of its own, with a heading that says exactly what: “How to compare two clinics”.
- Start the section with one sentence on when it helps. Then number the steps, with one action in each.
- In a step, say where first, then what to do, then what they see: “On the **Trends** page, choose a clinic. The plot shows its visits for each week.”
- Write names on the screen in **bold**, exactly as they appear there. Write files, commands and code as `code`.
- Describe one way to do something, the best one. Explain reasons and background in a section of their own.
- “If something goes wrong” has each message word for word, and then what to do about it.
- Always use the same word for the same thing.
- Leave out a heading that has nothing to say yet.

## Pictures

- Show what the screen looks like in “First steps”, and wherever the screen changes so much that words alone are hard to follow. Never show text, code or a table as a picture.
- A picture stands on a line of its own, below the step it belongs to: `![The Trends page with two clinics chosen](images/two-clinics.png)`. The words describe what can be seen, for people who cannot see it.
- If you cannot take the picture yourself, write the line anyway. Chevron shows the user which pictures are still missing.
- If your change makes a picture wrong, give it a new file name in the guide. Chevron then asks for a new one.
- Pictures show made-up data only. No names, dates of birth or record numbers, and no real results.
- Show only the part that matters, in the light appearance.
";

// ---- What agents can look up about Chevron itself

/// The guide of Chevron. It is part of the program, so it always describes this version.
const OWN: &str = include_str!("../docs/user-guide.md");
/// So many sections answer one question.
const ANSWERS: usize = 2;
/// These say nothing about what somebody wants to know.
const SMALL: [&str; 34] = [
    "the", "and", "for", "how", "can", "you", "what", "with", "that", "this", "does", "from", "are", "use", "my", "do", "to", "in", "is", "it", "of", "on", "or", "an", "at", "as", "be", "chevron", "where", "when", "why", "which", "want", "user",
];

/// The sections of Chevron's guide, each with its heading.
fn sections() -> Vec<(String, String)> {
    let text = OWN.replace("\r\n", "\n");
    text.split("\n## ").skip(1).map(|part| {
        let (heading, body) = part.split_once('\n').unwrap_or((part, ""));
        (heading.trim().to_owned(), body.trim().to_owned())
    }).collect()
}

fn terms(text: &str) -> Vec<String> {
    let words = text.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase);
    // “projects” and “project” are the same to somebody who asks.
    words.filter(|w| w.len() > 1 && !SMALL.contains(&w.as_str())).map(|w| if w.len() > 3 { w.trim_end_matches('s').to_owned() } else { w }).collect()
}

/// What Chevron's guide says about a question. Without one, or if nothing fits, what there is to read.
pub fn explains(question: &str) -> String {
    let sections = sections();
    let asked = terms(question);
    // A word that is everywhere says little about where to look, and the heading says the most.
    let found: Vec<(Vec<String>, Vec<String>)> = sections.iter().map(|(heading, body)| (terms(heading), terms(body))).collect();
    let weight = |word: &String| {
        let places = found.iter().filter(|(heading, body)| heading.contains(word) || body.contains(word)).count();
        if places == 0 { 0.0 } else { (1.0 + sections.len() as f32 / places as f32).ln() }
    };
    let mut best: Vec<(f32, usize)> = found.iter().enumerate().map(|(i, (heading, body))| {
        let score = asked.iter().map(|word| {
            let often = body.iter().filter(|w| *w == word).count() as f32;
            weight(word) * (if heading.contains(word) { 3.0 } else { 0.0 } + often / (often + 2.0))
        }).sum();
        (score, i)
    }).filter(|(score, _)| *score > 0.0).collect();
    best.sort_by(|a, b| b.0.total_cmp(&a.0));
    let list = sections.iter().map(|(heading, _)| format!("- {heading}\n")).collect::<String>();
    if best.is_empty() {
        let why = if asked.is_empty() { "" } else { "The guide says nothing about that. Tell the user so, and do not guess.\n\n" };
        return format!("{why}What Chevron's user guide explains. Ask for one of these:\n\n{list}");
    }
    let answer: String = best.iter().take(ANSWERS).map(|(_, i)| format!("## {}\n\n{}\n\n", sections[*i].0, sections[*i].1)).collect();
    let keys = if cfg!(target_os = "macos") { "This computer is a Mac, so give the keys for a Mac.\n\n" } else { "This computer is not a Mac, so leave out the keys for a Mac.\n\n" };
    format!("From Chevron's user guide. Names in bold are exactly what the user sees. {keys}{answer}Other sections:\n\n{list}")
}

/// The file that tells agents how to work in this project. `special` is what only holds for this kind of project.
pub fn rules(name: &str, about: &str, special: &str) -> String {
    let about = if about.is_empty() { String::new() } else { format!("{about}\n\n") };
    format!("# Instructions for Coding Agents\n\nThese are for every agent that works on {name}. Agents read them before they start, so add what they should know here.\n\n{about}{special}{WORK}\n{WRITING}")
}

pub fn blank_guide(name: &str, about: &str) -> String {
    let about = if about.is_empty() { String::new() } else { format!("{about}\n") };
    let parts: String = PARTS.iter().map(|p| format!("\n## {p}\n")).collect();
    format!("# How to Use {name}\n\n{about}{parts}").replace("\n\n\n", "\n\n")
}

/// What Chevron writes by itself says nothing about a project.
pub fn is_template(line: &str) -> bool {
    line == LINK || line == BEGIN || line == END || line == "## Files" || line.starts_with("| File | What it does") || PARTS.iter().any(|p| line.strip_prefix("## ") == Some(p)) || [WORK, WRITING].iter().any(|t| t.lines().any(|l| l == line))
}

/// A page without the list of files. Those say the same about themselves.
pub fn without_list(text: &str) -> String {
    match text.find(BEGIN).and_then(|from| Some((from, from + text[from..].find(END)?))) {
        Some((from, to)) => format!("{}{}", &text[..from], &text[to + END.len()..]),
        None => text.to_owned(),
    }
}

// ---- The list of files in the README

/// Whether a file is there for people or agents only, and nothing runs with it.
pub fn is_part(name: &str) -> bool {
    [GUIDE, RULES, "CLAUDE.md"].iter().any(|n| name.eq_ignore_ascii_case(n)) || name.to_lowercase().starts_with("docs/images/")
}

/// Whether somebody runs this file or opens it, as opposed to tests, settings and texts.
fn is_listed(name: &str) -> bool {
    let lower = name.to_lowercase();
    let ending = lower.rsplit_once('.').map_or("", |n| n.1);
    let code = matches!(ending, "r" | "py" | "rmd" | "qmd" | "ipynb" | "sql" | "jl" | "rs" | "js" | "ts" | "sh" | "ps1" | "sas" | "do");
    code && !is_test(&lower) && !lower.split('/').any(|part| part.starts_with('.') || matches!(part, "docs" | "board" | "renv" | "packrat" | "node_modules" | "target" | "venv")) && matches!(dataflow::sort(name), Sort::Code | Sort::Notebook)
}

fn is_test(lower: &str) -> bool {
    let file = file_name(lower);
    lower.split('/').rev().skip(1).any(|f| matches!(f, "tests" | "test" | "testthat")) || file.starts_with("test_") || file.starts_with("test-") || file.contains("_test.")
}

/// What a file says about itself at its top, in one sentence.
pub fn purpose(name: &str, text: &str) -> String {
    let ending = name.rsplit_once('.').map_or(String::new(), |n| n.1.to_lowercase());
    let mut lines = text.lines().map(str::trim).skip_while(|l| l.is_empty() || l.starts_with("#!") || l.contains("-*-")).peekable();
    let first = lines.peek().copied().unwrap_or_default();
    let words: String = if matches!(ending.as_str(), "rmd" | "qmd") && first == "---" {
        let title = lines.skip(1).take_while(|l| *l != "---").find_map(|l| l.strip_prefix("title:"));
        title.unwrap_or_default().trim().trim_matches(['"', '\'']).to_owned()
    } else if ending == "ipynb" {
        lines.find_map(|l| l.strip_prefix('#')).unwrap_or_default().trim_start_matches('#').trim().to_owned()
    } else if let Some(quote) = ["\"\"\"", "'''"].into_iter().find(|q| ending == "py" && first.trim_start_matches(['r', 'R']).starts_with(q)) {
        let inside = text.split_once(quote).map_or("", |t| t.1);
        let inside = inside.split(quote).next().unwrap_or_default().trim();
        inside.split("\n\n").next().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        let marks: &[&str] = match ending.as_str() {
            "r" => &["#'", "#"],
            "sql" => &["--", "/*", "*"],
            "rs" => &["//!", "///", "//"],
            "js" | "ts" => &["//", "/*", "*"],
            "sas" | "do" => &["/*", "*", "//"],
            _ => &["#"],
        };
        let mut said: Vec<&str> = Vec::new();
        for line in lines {
            let Some(rest) = marks.iter().find_map(|m| line.strip_prefix(m)) else { break };
            let rest = rest.trim_end_matches("*/").trim().trim_matches(['-', '=', '#', '*']).trim();
            match rest {
                "" if said.is_empty() => {}
                "" => break,
                _ if rest.starts_with('@') => break,
                _ => said.push(rest),
            }
        }
        said.join(" ")
    };
    let end = words.char_indices().zip(words.chars().skip(1).chain([' '])).find(|((_, c), next)| matches!(c, '.' | '!' | '?') && next.is_whitespace()).map_or(words.len(), |((i, _), _)| i + 1);
    let one: String = words[..end].trim().chars().take(160).collect();
    // A line of code that is switched off is no description, and neither is a word or a password.
    let code = one.contains("<-") || one.contains("()") || one.contains(" = ") || one.starts_with("library(") || one.starts_with("import ");
    if code || one.split_whitespace().count() < 2 || dataflow::Flow::default().clean(&one).text != one {
        return String::new();
    }
    one.replace('|', "/")
}

/// The part of the README between the two marks.
fn list(root: &str, files: &[String]) -> String {
    let mut files: Vec<&String> = files.iter().filter(|f| is_listed(f)).collect();
    files.sort_by_key(|f| (f.matches('/').count(), f.to_lowercase()));
    let mut out = format!("{BEGIN}\n");
    if !files.is_empty() {
        out += "## Files\n\n| File | What it does |\n|---|---|\n";
    }
    for name in files.iter().take(LISTED) {
        let what = dataflow::written(&Path::new(root).join(name)).map(|t| purpose(name, &t)).unwrap_or_default();
        out += &format!("| `{name}` | {what} |\n");
    }
    if files.len() > LISTED {
        out += &format!("\nAnd {} more.\n", files.len() - LISTED);
    }
    if files.is_empty() { out + END } else { format!("{out}\n{END}") }
}

/// The README with this list in it, or `None` if it is right already or nobody wants one.
fn with_list(readme: &str, list: &str) -> Option<String> {
    let from = readme.find(BEGIN)?;
    let to = from + readme[from..].find(END)? + END.len();
    (readme[from..to] != *list).then(|| format!("{}{list}{}", &readme[..from], &readme[to..]))
}

/// The files of a project, without those that Git leaves out.
fn files_of(at: &Folder) -> Vec<String> {
    if at.is_local() { at.machine.searchable(&at.root, "", true) } else { at.names() }.unwrap_or_default()
}

/// Bring the list in the README up to date. Returns whether anything was wrong with it.
pub fn keep_list(root: &str) -> Result<bool, Fault> {
    let path = Machine::Local.join(root, README);
    let Ok((bytes, stamp)) = Machine::Local.read(&path) else { return Ok(false) };
    let Ok(text) = String::from_utf8(bytes) else { return Ok(false) };
    if !text.contains(BEGIN) {
        return Ok(false);
    }
    let lines = text.contains("\r\n");
    let new = with_list(&text.replace("\r\n", "\n"), &list(root, &files_of(&root.into())));
    let Some(new) = new else { return Ok(false) };
    let new = if lines { new.replace('\n', "\r\n") } else { new };
    Machine::Local.write(&path, new.as_bytes(), &Expect::Version(stamp)).map(|_| true)
}

/// The README of a new project.
pub fn readme(name: &str, about: &str, steps: &str, folders: &str, first: &[(String, String)]) -> String {
    let rows: String = first.iter().filter(|(name, _)| is_listed(name)).map(|(name, text)| format!("| `{name}` | {} |\n", purpose(name, text))).collect();
    let list = if rows.is_empty() { format!("{BEGIN}\n{END}\n") } else { format!("{BEGIN}\n## Files\n\n| File | What it does |\n|---|---|\n{rows}\n{END}\n") };
    let about = if about.is_empty() { String::new() } else { format!("{about}\n\n") };
    let folders = if folders.is_empty() { String::new() } else { format!("\n{}\n", folders.trim_end()) };
    format!("# {name}\n\n{about}{LINK}\n\n{steps}{list}{folders}")
}

// ---- What is wrong with them

#[derive(Clone, PartialEq, Debug)]
pub struct Picture {
    /// Its path in the project.
    pub file: String,
    pub about: String,
    pub there: bool,
}

/// What can be said about the two without understanding them.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Report {
    pub readme: bool,
    pub guide: bool,
    /// Parts of the guide with nothing below their heading.
    pub blank: Vec<&'static str>,
    pub pictures: Vec<Picture>,
    /// Whole sentences about anything else.
    pub remarks: Vec<String>,
    /// Code that has changed since somebody looked at the guide.
    pub newer: Vec<String>,
    /// Nobody has written anything into the guide yet.
    pub unwritten: bool,
}

impl Report {
    pub fn missing(&self) -> impl Iterator<Item = &Picture> {
        self.pictures.iter().filter(|p| !p.there)
    }

    /// What an agent should do something about.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.readme {
            out.push(format!("There is no {README} yet."));
        }
        if !self.guide {
            out.push(format!("There is no {GUIDE} yet. Its parts are: {}.", with_how().join(", ")));
        }
        if !self.blank.is_empty() {
            out.push(format!("Nothing is written below these headings in {GUIDE}: {}.", self.blank.join(", ")));
        }
        if !self.newer.is_empty() {
            out.push(format!("This code is newer than {GUIDE}. Compare them: {}.", some(&self.newer, 12)));
        }
        out.extend(self.remarks.iter().cloned());
        for picture in self.missing() {
            out.push(format!("The user still has to take this picture: {} ({}).", picture.file, picture.about));
        }
        out
    }

    /// The same for the user, who sees the missing pictures in their places.
    pub fn sentence(&self) -> Option<String> {
        let missing = self.missing().count();
        let mut parts = Vec::new();
        match missing {
            0 => {}
            1 => parts.push("One picture is missing.".to_owned()),
            n => parts.push(format!("{n} pictures are missing.")),
        }
        if !self.newer.is_empty() && !self.unwritten {
            let names: Vec<&str> = self.newer.iter().map(|n| file_name(n)).collect();
            let (what, has) = match names.as_slice() {
                [one] => ((*one).to_owned(), "has"),
                [one, two] => (format!("{one} and {two}"), "have"),
                [one, two, rest @ ..] => (format!("{one}, {two} and {} more", rest.len()), "have"),
                [] => unreachable!("there is at least one"),
            };
            parts.push(format!("{what} {has} changed since the guide was written."));
        }
        parts.extend(self.remarks.iter().take(2).cloned());
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

fn with_how() -> Vec<&'static str> {
    let mut out = PARTS.to_vec();
    out.insert(2, HOW);
    out
}

fn some(names: &[String], most: usize) -> String {
    let mut out = names.iter().take(most).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > most {
        out += &format!(" and {} more", names.len() - most);
    }
    out
}

/// Look at both, with what `read` says is in them. That may be more than what is saved.
pub fn check(at: impl Into<Folder>, read: impl Fn(&str) -> Option<String>) -> Report {
    let at = at.into();
    let (readme, guide) = (read(README), read(GUIDE));
    let mut out = Report { readme: readme.is_some(), guide: guide.is_some(), ..Default::default() };
    let targets = [(README, &readme), (GUIDE, &guide)].into_iter().filter_map(|(page, text)| Some((page, text.as_ref()?)));
    let targets: Vec<String> = targets.flat_map(|(page, text)| markdown::targets(text).into_iter().filter_map(move |t| markdown::file_of(page, &t.to))).collect();
    let saved = at.versions(&targets).unwrap_or_default();
    let there = |name: &str| saved.contains_key(name) || read(name).is_some();
    for (page, text) in [(README, &readme), (GUIDE, &guide)] {
        let Some(text) = text else { continue };
        for target in markdown::targets(text) {
            let Some(file) = markdown::file_of(page, &target.to) else { continue };
            let about = target.words.split_whitespace().collect::<Vec<_>>().join(" ");
            if target.picture {
                if about.is_empty() {
                    out.remarks.push(format!("The picture {file} in {page} has no description."));
                }
                if page == GUIDE {
                    out.pictures.push(Picture { there: there(&file), file, about });
                    continue;
                }
            }
            if !there(&file) {
                out.remarks.push(format!("{page} points to {file}, which does not exist."));
            }
        }
    }
    if let (Some(text), Some(_)) = (&readme, &guide)
        && !markdown::targets(text).iter().any(|t| markdown::file_of(README, &t.to).as_deref() == Some(GUIDE))
    {
        out.remarks.push(format!("{README} has no link to {GUIDE}."));
    }
    let Some(guide) = guide else { return out };
    out.blank = spec::unanswered_of(&guide, &PARTS);
    out.unwritten = out.blank.len() == PARTS.len() && !guide.lines().any(|l| l.starts_with("## How to"));
    let mut code: Vec<String> = files_of(&at).into_iter().filter(|f| is_listed(f)).collect();
    code.push(GUIDE.into());
    let mut versions = at.versions(&code).unwrap_or_default();
    if let Some(then) = versions.remove(GUIDE).and_then(|v| folder::changed(&v)) {
        out.newer = versions.into_iter().filter(|(_, v)| folder::changed(v).is_some_and(|t| t > then + TOGETHER)).map(|(name, _)| name).collect();
        out.newer.sort();
    }
    out
}

/// What a project tells its agents: the file for them, or what Chevron tells them if there is none.
pub fn instructions(at: impl Into<Folder>) -> (Option<&'static str>, String) {
    find_instructions(&at.into()).unwrap_or_else(|_| (None, format!("{WORK}\n{WRITING}")))
}

/// The same, but it fails if the project can't be reached.
fn find_instructions(at: &Folder) -> Result<(Option<&'static str>, String), String> {
    const NAMES: [&str; 3] = [RULES, "CLAUDE.md", ".github/copilot-instructions.md"];
    let files = at.read_all(&NAMES.map(str::to_owned))?;
    for name in NAMES {
        let text = files.get(name).and_then(|(_, bytes)| dataflow::written_in(name, bytes));
        let Some(mut text) = text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) else { continue };
        if text.len() > LONGEST {
            let end = (0..=LONGEST).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
            text.truncate(end);
            text += "\n… It goes on in the file.";
        }
        if !text.contains("user-guide.md") {
            text += &format!("\n\n{WORK}\n{WRITING}");
        }
        return Ok((Some(name), text));
    }
    Ok((None, format!("{WORK}\n{WRITING}")))
}

/// What an agent in the window gets before the first question, and which file that is from.
pub fn primer(at: &Folder) -> Result<(String, String), String> {
    let (file, text) = find_instructions(at)?;
    let from = file.map_or("how to keep the README and the user guide up to date".to_owned(), |f| f.to_owned());
    Ok((from, format!("The user's instructions for work in this project{}:\n\n{text}\n\nEnd of the instructions. What the user wants now follows.", file.map(|f| format!(", from {f}")).unwrap_or_default())))
}

// ---- The page

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Which {
    #[default]
    Guide,
    Readme,
}

impl Which {
    pub fn file(self) -> &'static str {
        match self {
            Self::Guide => GUIDE,
            Self::Readme => README,
        }
    }
}

/// What the background found out about a project.
pub struct Seen {
    root: String,
    pages: [Option<Vec<Placed>>; 2],
    report: Report,
    pictures: Vec<(String, Arc<ColorImage>)>,
}

pub enum Happened {
    Seen(Box<Seen>),
    /// The list in the README was looked at.
    Listed(bool),
    Started(Result<(), String>),
    /// A picture that the user chose, or why it can't be used.
    Chosen { file: String, about: String, result: Result<ColorImage, String> },
    Kept(Result<(), String>),
    Exported(Result<String, String>),
}

/// A picture on its way into the guide.
pub struct Picturing {
    pub file: String,
    pub about: String,
    pub image: Arc<ColorImage>,
    pub shown: Option<TextureHandle>,
    /// There is one with this name already.
    pub replaces: bool,
}

#[derive(Default)]
pub struct Guide {
    pub shown: bool,
    pub which: Which,
    /// The project that all of this is about.
    pub root: String,
    pub loaded: bool,
    looking: bool,
    again: bool,
    listing: bool,
    pages: [Option<Vec<Placed>>; 2],
    pub report: Report,
    pub pictures: HashMap<String, TextureHandle>,
    /// The heading that a link led to, until the page has gone there.
    pub goal: Option<String>,
    /// The picture that a file is being chosen for.
    wanted: Option<(String, String)>,
}

/// Files that a page can show as text.
fn opens(name: &str) -> bool {
    matches!(dataflow::sort(name), Sort::Code | Sort::Notebook | Sort::Part) && !name.to_lowercase().ends_with(".png")
}

impl Guide {
    pub fn page(&self) -> Option<&[Placed]> {
        self.pages[self.which as usize].as_deref()
    }
}

fn see(root: String) -> Seen {
    let read = |name: &str| dataflow::written(&Path::new(&root).join(name));
    let report = check(&root, read);
    let pages = [GUIDE, README].map(|name| read(name).map(|text| markdown::read(&text)));
    let mut pictures: Vec<(String, Arc<ColorImage>)> = Vec::new();
    for (page, blocks) in [GUIDE, README].iter().zip(&pages) {
        for block in blocks.iter().flatten() {
            let markdown::Block::Picture { file, .. } = &block.block else { continue };
            if markdown::is_web(file) {
                continue;
            }
            let Some(file) = markdown::file_of(page, file).filter(|f| !pictures.iter().any(|p| p.0 == *f)) else { continue };
            if let Some(image) = Machine::Local.read(&Machine::Local.join(&root, &file)).ok().and_then(|(bytes, _)| crate::reader::decode(&bytes).ok()) {
                pictures.push((file, Arc::new(image)));
            }
        }
    }
    Seen { root, pages, report, pictures }
}

pub fn encode(image: &ColorImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let plain = |e: png::EncodingError| e.to_string();
    let mut encoder = png::Encoder::new(&mut out, image.resolution()[0] as u32, image.resolution()[1] as u32);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().map_err(plain)?;
    let pixels: Vec<u8> = image.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
    writer.write_image_data(&pixels).map_err(plain)?;
    writer.finish().map_err(plain)?;
    Ok(out)
}

/// Write a file below the project, together with the folders that it needs.
fn put(root: &str, name: &str, bytes: &[u8], expect: &Expect) -> Result<(), Fault> {
    let path = name.split('/').fold(Path::new(root).to_path_buf(), |path, part| path.join(part));
    fs::create_dir_all(path.parent().unwrap_or(Path::new(root)))?;
    Machine::Local.write(&path.to_string_lossy(), bytes, expect).map(drop)
}

/// Write what is missing in a project that exists already. Nothing is replaced.
fn begin(root: &str) -> Result<(), String> {
    let name = name_of(root);
    let read = |name: &str| dataflow::written(&Path::new(root).join(name));
    let about = read(README).map(|t| markdown::read(&t)).unwrap_or_default().into_iter().find_map(|p| match p.block {
        markdown::Block::Text(spans) => Some(markdown::plain(&spans).replace('\n', " ")),
        _ => None,
    });
    let about = about.unwrap_or_default();
    for (file, text) in [(README, readme(name, "", "", "", &[])), (GUIDE, blank_guide(name, &about)), (RULES, rules(name, "", ""))] {
        match put(root, file, text.as_bytes(), &Expect::New) {
            Ok(()) | Err(Fault::Exists | Fault::Changed) => {}
            Err(Fault::Other(e)) => return Err(e),
        }
    }
    keep_list(root).map(drop).or(Ok(()))
}

/// The keys with which this system puts a part of the screen on the clipboard.
pub const TAKE_PICTURE: &str = if cfg!(target_os = "macos") { "Ctrl+Shift+Cmd+4" } else { "Windows+Shift+S" };

/// The picture on the clipboard. Tests have one of their own.
#[cfg(not(test))]
fn copied() -> Result<ColorImage, String> {
    let nothing = || format!("There is no picture to paste. Take one with {TAKE_PICTURE} first, or copy a picture.");
    let image = arboard::Clipboard::new().and_then(|mut c| c.get_image()).map_err(|_| nothing())?;
    Ok(on_white(image.width, image.height, &image.bytes))
}

#[cfg(test)]
fn copied() -> Result<ColorImage, String> {
    Ok(on_white(2, 1, &[255, 0, 0, 255, 0, 0, 0, 0]))
}

/// A page is white, so nothing in a picture is see-through.
fn on_white(width: usize, height: usize, rgba: &[u8]) -> ColorImage {
    let blend = |part: u8, opacity: u8| ((part as u32 * opacity as u32 + 255 * (255 - opacity as u32) + 127) / 255) as u8;
    let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [blend(p[0], p[3]), blend(p[1], p[3]), blend(p[2], p[3])]).collect();
    ColorImage::from_rgb([width, height], &rgb)
}

/// What to say to an agent that should bring both up to date.
pub fn update_it(report: &Report) -> String {
    if !report.guide || report.unwritten {
        return format!("Use Chevron to write the user guide of this project in {GUIDE}, and to bring {README} up to date: look at the code first, use check_guide, and then propose both.");
    }
    let what = if report.newer.is_empty() { "the code".to_owned() } else { some(&report.newer, 6) };
    format!("Use Chevron to bring {GUIDE} and {README} up to date: compare them with {what}, use check_guide, and then propose what has to change.")
}

impl App {
    pub fn show_guide(&mut self, ctx: &Context) {
        if !self.is_here(ctx, "There are guides") {
            return;
        }
        if self.local_root().is_none() {
            return self.tell(ctx, "Open a project first. Its guide comes with it.");
        }
        self.front();
        self.guide.shown = true;
        self.look_at_guide(ctx);
    }

    /// Read both again, and see what is wrong with them.
    pub fn look_at_guide(&mut self, ctx: &Context) {
        let Some(root) = self.local_root().filter(|_| self.guide.shown) else { return };
        if self.guide.looking {
            self.guide.again = true;
            return;
        }
        if self.guide.root != root {
            let which = self.guide.which;
            self.guide = Guide { shown: true, which, root: root.clone(), ..Default::default() };
        }
        self.guide.looking = true;
        self.quietly(ctx, move || Event::Guide(Happened::Seen(Box::new(see(root)))));
    }

    /// Something in this project may have changed, so the list in its README may be wrong.
    pub fn keep_files_listed(&mut self, ctx: &Context) {
        let Some(root) = self.local_root().filter(|_| !self.guide.listing) else { return };
        let path = Machine::Local.join(&root, README);
        // The user is writing in it right now. Saving it leads here again.
        if self.all_docs().any(|d| d.machine.is_local() && d.dirty && d.path.as_ref().is_some_and(|p| crate::memory::same_path(p, &path))) {
            return;
        }
        self.guide.listing = true;
        self.quietly(ctx, move || Event::Guide(Happened::Listed(keep_list(&root).unwrap_or(false))));
    }

    pub fn start_guide(&mut self, ctx: &Context) {
        let Some(root) = self.local_root() else { return };
        self.job(ctx, move || Event::Guide(Happened::Started(begin(&root))));
    }

    /// The user has read the guide and nothing has to change. It counts as new from now on, also for agents.
    pub fn guide_is_right(&mut self, ctx: &Context) {
        let Some(root) = self.local_root() else { return };
        self.job(ctx, move || {
            let touch = |name: &str| fs::File::options().write(true).open(Path::new(&root).join(name)).and_then(|f| f.set_modified(SystemTime::now()));
            Event::Guide(Happened::Started(touch(GUIDE).map_err(|e| e.to_string())))
        });
    }

    pub fn paste_picture(&mut self, ctx: &Context, file: String, about: String) {
        self.job(ctx, move || Event::Guide(Happened::Chosen { file, about, result: copied() }));
    }

    pub fn choose_picture(&mut self, file: String, about: String) {
        self.guide.wanted = Some((file, about));
        self.pick = Some(Pick::Picture);
    }

    pub fn use_picture(&mut self, ctx: &Context, path: Option<String>) {
        let Some(((file, about), path)) = self.guide.wanted.take().zip(path) else { return };
        self.job(ctx, move || {
            let read = Machine::Local.read(&path).map(|r| r.0);
            let result = read.and_then(|bytes| decode(&bytes).map_err(|_| "Only PNG pictures can go into a guide.".into()));
            Event::Guide(Happened::Chosen { file, about, result })
        });
    }

    /// The plot that R or Python drew last, if there is one.
    pub fn last_plot(&self) -> Option<Arc<ColorImage>> {
        self.sessions.iter().flat_map(|s| &s.runs).flat_map(|r| &r.output).filter_map(|o| match o {
            crate::session::Output::Picture(picture) => Some(picture.image.clone()),
            _ => None,
        }).last()
    }

    /// Follow a link on the page: to the other page, to a file of the project, or in the browser.
    pub fn follow_guide(&mut self, ctx: &Context, link: &str) {
        if markdown::is_web(link) {
            return ctx.open_url(eframe::egui::OpenUrl::new_tab(link));
        }
        let goal = markdown::part_of(link).map(str::to_owned);
        if link.starts_with('#') {
            self.guide.goal = goal;
            return;
        }
        let Some((root, file)) = self.local_root().zip(markdown::file_of(self.guide.which.file(), link)) else { return };
        match file.as_str() {
            GUIDE => (self.guide.which, self.guide.goal) = (Which::Guide, goal),
            README => (self.guide.which, self.guide.goal) = (Which::Readme, goal),
            _ if opens(&file) => self.open_at(ctx, Machine::Local.join(&root, &file), None),
            _ => self.tell(ctx, format!("{file} opens in another program")),
        }
    }

    /// Show a picture of the guide as large as it is.
    pub fn show_guide_picture(&mut self, ctx: &Context, file: String) {
        let Some(root) = self.local_root() else { return };
        let path = Machine::Local.join(&root, &file);
        self.job(ctx, move || Event::Picture { result: Machine::Local.read(&path).and_then(|(bytes, _)| crate::reader::decode(&bytes)), path });
    }

    /// Ask whether this picture may go into the guide.
    pub fn offer_picture(&mut self, file: String, about: String, image: Arc<ColorImage>) {
        let replaces = self.guide.pictures.contains_key(&file);
        self.dialog = Some(Dialog::Picture(Box::new(Picturing { file, about, image, shown: None, replaces })));
    }

    pub fn keep_picture(&mut self, ctx: &Context, file: String, image: Arc<ColorImage>, replaces: bool) {
        let Some(root) = self.local_root() else { return };
        self.job(ctx, move || {
            let expect = if replaces { Expect::Anything } else { Expect::New };
            let result = encode(&image).map_err(Fault::Other).and_then(|bytes| put(&root, &file, &bytes, &expect));
            Event::Guide(Happened::Kept(result.map_err(|e| match e {
                Fault::Other(e) => format!("The picture could not be saved: {e}"),
                _ => format!("There is a file with the name {file} already."),
            })))
        });
    }

    /// One file for people who don't have the project.
    pub fn export_guide(&mut self, ctx: &Context, path: String, replace: bool) {
        let Some(root) = self.local_root() else { return };
        let page = self.guide.which.file();
        self.job(ctx, move || {
            let read = |file: &str| {
                let name = markdown::file_of(page, file)?;
                Machine::Local.read(&Machine::Local.join(&root, &name)).ok().map(|r| r.0).filter(|b| b.starts_with(b"\x89PNG"))
            };
            let text = dataflow::written(&Path::new(&root).join(page)).ok_or(format!("{page} could not be read."));
            let result = text.and_then(|text| {
                let html = markdown::web_page(name_of(&root), &text, read);
                let expect = if replace { Expect::Anything } else { Expect::New };
                Machine::Local.write(&path, html.as_bytes(), &expect).map_err(|e| match e {
                    Fault::Other(e) => format!("The page could not be saved: {e}"),
                    _ => "There is a file with this name already.".into(),
                })
            });
            Event::Guide(Happened::Exported(result.map(|_| path)))
        });
    }

    pub fn guide_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Seen(seen) => {
                self.guide.looking = false;
                if std::mem::take(&mut self.guide.again) || self.local_root().as_ref() != Some(&seen.root) {
                    return self.look_at_guide(ctx);
                }
                let Seen { pages, report, pictures, .. } = *seen;
                self.guide.pictures = pictures.into_iter().map(|(name, image)| {
                    let texture = crate::theme::texture(ctx, &name, image);
                    (name, texture)
                }).collect();
                (self.guide.pages, self.guide.report, self.guide.loaded) = (pages, report, true);
            }
            Happened::Listed(changed) => {
                self.guide.listing = false;
                if changed {
                    self.check_files(ctx);
                }
            }
            Happened::Started(Ok(())) => self.check_files(ctx),
            Happened::Chosen { file, about, result: Ok(image) } => self.offer_picture(file, about, Arc::new(image)),
            Happened::Kept(Ok(())) => {
                self.dialog = None;
                self.check_files(ctx);
            }
            Happened::Exported(Ok(path)) => self.tell(ctx, format!("Saved {}. It opens in any browser", file_name(&path))),
            Happened::Started(Err(e)) | Happened::Chosen { result: Err(e), .. } | Happened::Kept(Err(e)) | Happened::Exported(Err(e)) => self.fail(ctx, e),
        }
    }

    /// Ask an agent whether the README and the guide are still right after its own changes.
    pub fn ask_about_guide(&mut self, ctx: &Context, id: u64) {
        let Some(task) = self.agents.task(id) else { return };
        task.asked_about_guide = true;
        let files: Vec<String> = task.changes.iter().map(|c| c.name.clone()).collect();
        let text = format!("You changed {}. Compare {README} and {GUIDE} with that, and propose what has to change in them. If nothing has to, say so in one sentence.", some(&files, 8));
        self.say_to_task(ctx, id, text);
    }
}

/// Whether a task changes code and leaves the texts about it as they are.
pub fn forgets_guide(task: &crate::agent::Task) -> bool {
    let names = || task.changes.iter().filter(|c| c.verdict != crate::agent::Verdict::Rejected && !c.goes_elsewhere(&task.root)).map(|c| c.name.as_str());
    names().any(is_listed) && !names().any(|n| n.starts_with("docs/") || n.eq_ignore_ascii_case(README))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    /// Chevron keeps to its own rules, and its guide names what is on the screen.
    #[test]
    fn our_own_guide_is_right() {
        let root = env!("CARGO_MANIFEST_DIR");
        let read = |name: &str| fs::read_to_string(Path::new(root).join(name)).ok();
        let report = check(root, read);
        assert!(report.guide && report.readme && report.blank.is_empty(), "{:?}", report.blank);
        assert!(report.remarks.is_empty() && !report.pictures.is_empty() && report.pictures.iter().all(|p| p.there), "{:?}", report.lines());
        let code: String = fs::read_dir(Path::new(root).join("src")).unwrap().flatten().filter(|f| f.file_name() != "tests.rs" && f.file_name() != "guide.rs").filter_map(|f| fs::read_to_string(f.path()).ok()).collect();
        let guide = read(GUIDE).unwrap();
        let (steps, _) = guide.split_once("## What the words mean").unwrap();
        for name in steps.split("**").skip(1).step_by(2).filter(|n| !["Start R", "Start Python", "important"].contains(n)) {
            assert!(code.contains(&format!("\"{name}\"")), "nothing on the screen is called {name:?}");
        }
    }

    /// The table has every command, with the shortcut that the screen shows here.
    #[test]
    fn our_own_guide_lists_every_command() {
        for command in crate::app::Command::ALL {
            let keys = Some(crate::view::keys(*command)).filter(|k| !k.is_empty()).unwrap_or("–".into());
            let start = format!("| {} | ", command.label());
            let line = OWN.lines().find(|l| l.starts_with(&start)).unwrap_or_else(|| panic!("the guide leaves out {:?}", command.label()));
            let cells: Vec<&str> = line.trim_matches(['|', ' ']).split(" | ").collect();
            assert_eq!(cells[if cfg!(target_os = "macos") { 2 } else { 1 }], keys, "{line}");
        }
    }

    /// Links inside of the guide lead to its headings.
    #[test]
    fn the_contents_of_our_own_guide_lead_somewhere() {
        let there: Vec<String> = markdown::read(OWN).iter().filter_map(|p| match &p.block { markdown::Block::Heading(_, words) => Some(markdown::anchor(&markdown::plain(words))), _ => None }).collect();
        for target in markdown::targets(OWN).iter().filter(|t| t.to.starts_with('#')) {
            assert!(there.iter().any(|t| Some(t.as_str()) == markdown::part_of(&target.to)), "no heading is called {}", target.to);
        }
        // Nobody can find a section that the contents leave out.
        for (heading, _) in sections().iter().filter(|(h, _)| !["About this guide", "Contents"].contains(&h.as_str())) {
            assert!(OWN.contains(&format!("](#{})", markdown::anchor(heading))), "the contents leave out {heading:?}");
        }
    }

    #[test]
    fn agents_find_the_right_part_of_our_guide() {
        for (question, heading) in [
            ("How do I ask an agent?", "How to ask an agent and let it change your code"),
            ("publish my app to Posit Connect", "How to publish an app or a report"),
            ("stop code that runs too long", "How to run code"),
            ("work on several projects at once", "How to work on several projects at once"),
            ("where do I put an API key or a password", "How to keep keys and passwords out of your code"),
            ("open a terminal", "How to use a terminal"),
            ("sort a table", "How to look at a table"),
            ("keyboard shortcuts", "Commands and shortcuts"),
        ] {
            let said = explains(question);
            let first = said.lines().find(|l| l.starts_with("## ")).unwrap_or_default();
            assert_eq!(first, format!("## {heading}"), "{question}");
            assert!(said.contains("Other sections:"));
        }
        assert!(explains("").contains("- How to run code\n") && !explains("").contains("## "));
        assert!(explains("zeppelins").contains("do not guess"));
    }

    fn project(files: &[(&str, &str)]) -> (TempDir, String) {
        let dir = TempDir::new();
        let root = dir.0.join("Flu Watch").to_string_lossy().into_owned();
        for (name, text) in files {
            put(&root, name, text.as_bytes(), &Expect::New).unwrap();
        }
        (dir, root)
    }

    fn look(root: &str) -> Report {
        check(root, |name| dataflow::written(&Path::new(root).join(name)))
    }

    #[test]
    fn a_file_says_what_it_does_at_its_top() {
        for (name, text, what) in [
            ("a.R", "\n# Load the visits. Paths start here.\nx <- 1\n", "Load the visits."),
            ("a.R", "#' Count visits for\n#' every week\n#' @param x A table\n", "Count visits for every week"),
            ("a.R", "# ---- Setup ----\nx <- 1\n", ""),
            ("a.R", "x <- 1\n# Too late\n", ""),
            ("a.R", "# x <- read.csv('a.csv')\n", ""),
            ("a.R", "# password: hunter22 opens it\n", ""),
            ("a.py", "#!/usr/bin/env python\n# -*- coding: utf-8 -*-\n\"\"\"Count visits | by week.\n\nMore.\"\"\"\n", "Count visits / by week."),
            ("a.py", "\"\"\"\nWrite the report\nfor Monday\n\"\"\"\nimport os\n", "Write the report for Monday"),
            ("a.sql", "-- All visits of version 1.2 clinics\nselect 1", "All visits of version 1.2 clinics"),
            ("a.rs", "//! Counts visits.\n//! Slowly.\n", "Counts visits."),
            ("a.qmd", "---\nauthor: x\ntitle: \"The weekly report\"\n---\n# One\n", "The weekly report"),
            ("a.ipynb", "# Look at the visits\n\nx\n", "Look at the visits"),
            ("a.py", "", ""),
        ] {
            assert_eq!(purpose(name, text), what, "{name} {text:?}");
        }
    }

    #[test]
    fn the_readme_lists_the_files_by_itself() {
        let start = readme("Flu Watch", "Counts visits.", "", "", &[("scripts/01-load.R".into(), "# Load the visits.\n".into())]);
        assert!(start.starts_with("# Flu Watch\n\nCounts visits.\n\nThe [user guide](docs/user-guide.md) shows how to use it.\n\n"), "{start}");
        let (_dir, root) = project(&[
            ("README.md", &start), ("scripts/01-load.R", "# Load the visits.\n"), (".gitignore", "/data/\n"), ("data/x.R", "# Not this one\n"),
            ("tests/testthat/test-a.R", "# Nor this one\n"), ("docs/user-guide.md", "# Guide\n"), ("AGENTS.md", "x"),
        ]);
        let read = || fs::read_to_string(Path::new(&root).join(README)).unwrap();
        assert!(!keep_list(&root).unwrap(), "it is right from the start: {}", read());

        put(&root, "app.R", b"# Shows the visits of each clinic.\nlibrary(shiny)\n", &Expect::New).unwrap();
        fs::write(Path::new(&root).join(README), read().replace("shows how to use it.", "shows how to use it. My own words.")).unwrap();
        assert!(keep_list(&root).unwrap() && !keep_list(&root).unwrap());
        let text = read();
        assert!(text.contains("| `app.R` | Shows the visits of each clinic. |\n| `scripts/01-load.R` | Load the visits. |\n\n<!-- end"), "{text}");
        assert!(text.contains("My own words.") && !text.contains("this one"), "{text}");

        // Windows line endings stay, and without the mark the list belongs to the user.
        fs::write(Path::new(&root).join(README), read().replace('\n', "\r\n")).unwrap();
        fs::remove_file(Path::new(&root).join("app.R")).unwrap();
        assert!(keep_list(&root).unwrap());
        assert!(!read().contains("app.R") && read().matches('\n').count() == read().matches("\r\n").count());
        let own = read().replace(BEGIN, "");
        fs::write(Path::new(&root).join(README), &own).unwrap();
        put(&root, "b.R", b"# Another one here\n", &Expect::New).unwrap();
        assert!(!keep_list(&root).unwrap());
        assert_eq!(read(), own);
    }

    #[test]
    fn what_is_wrong_with_a_guide_is_noticed() {
        let guide = "# How to Use Flu Watch\n\n## What you need\n\nA browser. See [this](missing.md) and [the web](https://example.org).\n\n## First steps\n\n1. Open the page.\n\n   ![The start page](images/start.png)\n\n![](images/two.png)\n\n## If something goes wrong\n\n## What the words mean\n";
        let (_dir, root) = project(&[("README.md", "# Flu Watch\n"), (GUIDE, guide), ("docs/images/two.png", "x"), ("app.R", "# Shows the visits\n"), ("notes.csv", "1")]);
        let report = look(&root);
        assert!(report.readme && report.guide && !report.unwritten);
        assert_eq!(report.blank, ["If something goes wrong", "What the words mean"]);
        assert_eq!(report.pictures, [Picture { file: "docs/images/start.png".into(), about: "The start page".into(), there: false }, Picture { file: "docs/images/two.png".into(), about: String::new(), there: true }]);
        assert_eq!(report.remarks, ["docs/user-guide.md points to docs/missing.md, which does not exist.", "The picture docs/images/two.png in docs/user-guide.md has no description.", "README.md has no link to docs/user-guide.md."]);
        assert!(report.newer.is_empty(), "they came together");
        assert!(report.sentence().unwrap().starts_with("One picture is missing. docs/user-guide.md points"), "{:?}", report.sentence());

        // The code has changed since.
        let touch = |name: &str, ago: u64| fs::File::options().write(true).open(Path::new(&root).join(name)).unwrap().set_modified(SystemTime::now() - Duration::from_secs(ago)).unwrap();
        touch(GUIDE, 3600);
        touch("notes.csv", 0);
        let report = look(&root);
        assert_eq!(report.newer, ["app.R"]);
        assert!(report.sentence().unwrap().contains("app.R has changed since the guide was written."), "{:?}", report.sentence());
        assert!(report.lines().iter().any(|l| l == "The user still has to take this picture: docs/images/start.png (The start page)."), "{:?}", report.lines());
        assert!(update_it(&report).contains("compare them with app.R"));

        let (_dir, empty) = project(&[("app.R", "x")]);
        let report = look(&empty);
        assert_eq!(report.lines()[0], "There is no README.md yet.");
        assert!(report.lines()[1].contains("What you need, First steps, How to …, If something goes wrong"), "{:?}", report.lines());
        assert!(update_it(&report).contains("write the user guide"));
    }

    #[test]
    fn a_project_that_exists_gets_what_is_missing_and_keeps_the_rest() {
        let (_dir, root) = project(&[("README.md", "# Mine\n\nCounts *visits*.\n"), ("app.R", "# Shows the visits\n")]);
        begin(&root).unwrap();
        begin(&root).unwrap();
        let read = |name: &str| fs::read_to_string(Path::new(&root).join(name)).unwrap();
        assert_eq!(read(README), "# Mine\n\nCounts *visits*.\n");
        assert_eq!(read(GUIDE), blank_guide("Flu Watch", "Counts visits."));
        assert!(read(GUIDE).starts_with("# How to Use Flu Watch\n\nCounts visits.\n\n## What you need\n"));
        assert!(look(&root).unwritten);
        let (file, text) = instructions(&root);
        assert_eq!((file, text.trim()), (Some(RULES), read(RULES).trim()));

        let (_dir, root) = project(&[("app.R", "# Shows the visits\n")]);
        begin(&root).unwrap();
        assert!(fs::read_to_string(Path::new(&root).join(README)).unwrap().contains("| `app.R` | Shows the visits |"));
    }

    #[test]
    fn agents_learn_how_to_work_here_whatever_the_project_says() {
        let (_dir, root) = project(&[]);
        let (file, text) = instructions(&root);
        assert!(file.is_none() && text.contains("part of the work") && text.contains("## Pictures"));
        put(&root, "CLAUDE.md", b"Weeks start on Monday.", &Expect::New).unwrap();
        let (file, text) = instructions(&root);
        assert!(file == Some("CLAUDE.md") && text.starts_with("Weeks start on Monday.") && text.contains("part of the work"));
        put(&root, RULES, rules("Flu", "", "").replace("## Pictures", "## Pictures of mine").as_bytes(), &Expect::New).unwrap();
        let (file, text) = instructions(&root);
        assert!(file == Some(RULES) && text.contains("Pictures of mine") && text.matches("part of the work").count() == 1);
        fs::write(Path::new(&root).join(RULES), "é".repeat(20_000)).unwrap();
        assert!(instructions(&root).1.contains("It goes on in the file."));
        for text in [rules("Flu", "Counts visits.", ""), blank_guide("Flu", "Counts visits."), readme("Flu", "", "", "", &[])] {
            let own: Vec<&str> = text.lines().filter(|l| !l.is_empty() && !is_template(l) && !l.contains("Flu")).collect();
            assert!(own.len() <= 2, "Memory Alpha would learn this from every project: {own:?}");
        }
    }

    #[test]
    fn pictures_are_kept_as_they_were() {
        let image = on_white(2, 1, &[255, 0, 0, 255, 0, 0, 0, 0]);
        let again = decode(&encode(&image).unwrap()).unwrap();
        assert_eq!(again.pixels(), image.pixels());
        assert_eq!(again.pixels()[1], eframe::egui::Color32::WHITE);
    }
}
