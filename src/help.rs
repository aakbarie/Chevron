//! Help with code: names while typing, mistakes, explanations, and where a name comes from or is used.
//! All of it comes from a language server on this computer, see `lsp`. This file decides when to ask it, and what
//! becomes of the answers. How they look is in `help_view`.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command as Program;

use eframe::egui::Context;
use serde_json::{Value, json};

use crate::app::{App, Dialog, Event};
use crate::bundle::{python_home, r_home, r_libraries, r_version};
use crate::cargo;
use crate::document::{Document, file_name};
use crate::editing::{self, byte_of};
use crate::editor::{self, Seen};
use crate::lsp::{self, Answer, Edit, Name, Place, Question, Reply, Server, Signature, Weight};
use crate::machine::{Machine, hidden, run_local};
use crate::memory::same_path;
use crate::search::{self, Before, InFile, number};
use crate::session::{self, Language};

/// Larger files get no help, because the whole text goes over after every letter.
const LARGEST: usize = 1 << 20;
/// How often a server may end by itself before it stays away.
const TRIES: u8 = 3;
/// How many places to go back to.
const TRAIL: usize = 50;

/// A language that there is help for. Rust has no sessions, so it is not a `session::Language`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tongue {
    Python,
    R,
    Rust,
}

impl From<Language> for Tongue {
    fn from(language: Language) -> Self {
        match language {
            Language::Python => Self::Python,
            Language::R => Self::R,
        }
    }
}

impl Tongue {
    pub fn of(extension: &str) -> Option<Self> {
        if extension == "rs" { Some(Self::Rust) } else { Language::of(extension).map(Self::from) }
    }

    pub fn name(self) -> &'static str {
        self.session().map_or("Rust", Language::name)
    }

    /// The same language, if it is one that runs line by line.
    fn session(self) -> Option<Language> {
        match self {
            Self::Python => Some(Language::Python),
            Self::R => Some(Language::R),
            Self::Rust => None,
        }
    }

    /// What servers call it.
    fn id(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::R => "r",
            Self::Rust => "rust",
        }
    }
}

/// What the sheet for Rust is about. R and Python only have the one that installs something.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Step {
    /// There is no Rust here.
    GetRust,
    /// The user has not agreed yet, because the project's own code runs.
    #[default]
    Agree,
    /// With this rustup. Without one, Rust came from somewhere else.
    Add(Option<PathBuf>),
}

#[derive(Default)]
pub struct Help {
    /// Where to put servers that the user installs from here.
    pub home: Option<PathBuf>,
    /// Another Cargo than the one of this computer, which tests rely on.
    pub cargo: Option<PathBuf>,
    pub step: Step,
    tools: Vec<Tool>,
    pages: Vec<Page>,
    /// What to ask as soon as the server knows the latest text.
    wants: Vec<(Question, u64, usize)>,
    pub names: Option<Names>,
    pub signature: Option<(u64, Signature)>,
    pub card: Option<Card>,
    /// The list of problems is open.
    pub listing: bool,
    /// Which language is being installed right now.
    pub installing: Option<Tongue>,
    /// Go on with the installation once a program was chosen.
    pub setting_up: bool,
    trail: Vec<(String, usize)>,
    /// How often each server has ended by itself.
    ended: HashMap<Tongue, u8>,
}

/// The server for a program in a folder.
struct Tool {
    language: Tongue,
    program: String,
    folder: String,
    state: State,
    /// The round of problems that was taken over.
    round: u64,
}

enum State {
    Looking,
    /// It is not installed.
    Missing,
    Running(Server),
    Broken(String),
}

/// What is known about an open document.
struct Page {
    doc: u64,
    version: u64,
    /// The text that `marks` belong to.
    text: String,
    marks: Vec<Mark>,
}

/// A problem, and where it is in the text as it is now.
#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    pub chars: Range<usize>,
    pub line: usize,
    pub cols: Range<usize>,
    pub weight: Weight,
    pub text: String,
    pub source: String,
}

/// Names to choose from while typing.
pub struct Names {
    pub doc: u64,
    /// Where the word starts that is being typed.
    pub start: usize,
    pub all: Vec<Name>,
    complete: bool,
    /// Which of them fit, the best first.
    pub fits: Vec<usize>,
    pub selected: usize,
}

/// What is known about one place in the code.
pub struct Card {
    pub doc: u64,
    pub chars: Range<usize>,
    pub problems: Vec<(Weight, String)>,
    pub about: Vec<Piece>,
    /// It was asked for with a key, so the pointer has nothing to do with it.
    pub held: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Piece {
    Title(String),
    Words(String),
    Code(String),
}

/// A new name for something.
#[derive(Clone, Default)]
pub struct Renaming {
    pub doc: u64,
    pub at: usize,
    pub old: String,
    pub new: String,
    pub asked: bool,
    pub trouble: Option<String>,
    pub fresh: bool,
}

pub enum Happened {
    /// A server has started, or there is none, or it did not work.
    Looked { language: Tongue, program: String, folder: String, result: Result<Option<Server>, String> },
    Installed { language: Tongue, result: Result<(), String> },
    Uses { name: String, found: Vec<InFile>, outside: usize },
    Changed { new: String, open: usize, before: Vec<Before>, trouble: Vec<String> },
}

/// How things stand for the page on show.
#[derive(Clone, PartialEq, Debug)]
pub enum Standing {
    /// Nothing to say, for example because it is on its way.
    Quiet,
    Ready,
    /// It still gets to know the project.
    Reading,
    /// It runs, but can't read the project, for this reason.
    Lost(String),
    /// It could be there after a click.
    Offer(Tongue),
    Broken(Tongue, String),
}

impl Help {
    #[cfg(test)]
    pub fn is_running(&self) -> bool {
        !self.tools.is_empty()
    }

    /// End every server, and forget what they said.
    pub fn rest(&mut self) {
        if !self.tools.is_empty() {
            *self = Self { home: self.home.take(), cargo: self.cargo.take(), trail: std::mem::take(&mut self.trail), ..Default::default() };
        }
    }
}

impl App {
    /// Everything that needs a look in every frame.
    pub fn follow_help(&mut self, ctx: &Context) {
        if !self.settings.code_help {
            self.help.rest();
            return;
        }
        for language in [Tongue::Python, Tongue::R, Tongue::Rust] {
            if self.docs.iter().any(|d| helped(d) == Some(language)) {
                self.provide(ctx, language);
            }
        }
        self.follow_pages();
        for (question, doc, at) in std::mem::take(&mut self.help.wants) {
            self.put(ctx, question, doc, at);
        }
        let mut replies = Vec::new();
        let Help { tools, ended, .. } = &mut self.help;
        tools.retain_mut(|tool| {
            let State::Running(server) = &mut tool.state else { return true };
            replies.extend(server.poll());
            let Some(why) = server.ended.take() else { return true };
            let times = ended.entry(tool.language).or_default();
            *times += 1;
            tool.state = State::Broken(why);
            // Without it here, the next frame starts another one.
            ctx.request_repaint();
            *times >= TRIES
        });
        self.take_problems();
        for reply in replies {
            self.answered(ctx, reply);
        }
    }

    /// The folder that help for a language is about.
    fn help_folder(&self, language: Tongue) -> Option<String> {
        match &self.workspace {
            Some(w) => w.machine.is_local().then(|| w.root.clone()),
            None => {
                // Several files from different places share a server.
                let running = self.help.tools.iter().find(|t| t.language == language).map(|t| t.folder.clone());
                running.or_else(|| {
                    let doc = self.docs.iter().find(|d| helped(d) == Some(language))?;
                    Some(Path::new(doc.path.as_ref()?).parent()?.to_string_lossy().into_owned())
                })
            }
        }
    }

    /// The program that the user has agreed to for this folder.
    fn agreed(&self, language: Tongue, folder: &str) -> Option<String> {
        match language.session() {
            Some(session) => self.settings.program(session, folder),
            None => self.settings.analyzed.iter().any(|f| same_path(f, folder)).then(|| "rust-analyzer".to_owned()),
        }
    }

    /// Make sure that there is a server, if the user has agreed to the program that it runs in.
    fn provide(&mut self, ctx: &Context, language: Tongue) {
        let Some(folder) = self.help_folder(language) else { return };
        let program = self.agreed(language, &folder);
        self.help.tools.retain(|t| t.language != language || t.folder == folder && Some(&t.program) == program.as_ref());
        let Some(program) = program else { return };
        if self.help.tools.iter().any(|t| t.language == language) || self.help.installing == Some(language) {
            return;
        }
        self.help.tools.push(Tool { language, program: program.clone(), folder: folder.clone(), state: State::Looking, round: 0 });
        let (home, scripts, wake) = (self.help.home.clone(), self.settings.scripts(), ctx.clone());
        let cargo = self.help.cargo.clone();
        self.quietly(ctx, move || {
            let wake = move || wake.request_repaint();
            let result = match language.session() {
                None => start_rust(cargo, &folder, wake),
                Some(session) => match find(session, &program, &folder, home.as_deref()) {
                    Some(own) => start(session, &program, &folder, own.as_deref(), &scripts, wake).map(Some),
                    None => Ok(None),
                },
            };
            Event::Help(Happened::Looked { language, program, folder, result })
        });
    }

    /// Tell the servers what the pages look like now.
    fn follow_pages(&mut self) {
        let App { docs, help, .. } = self;
        help.pages.retain(|p| docs.iter().any(|d| d.id == p.doc));
        for doc in docs.iter().filter(|d| helped(d).is_some()) {
            match help.pages.iter_mut().find(|p| p.doc == doc.id) {
                Some(page) if page.version == doc.version => {}
                Some(page) => {
                    page.marks = shifted(&page.text, &doc.text, std::mem::take(&mut page.marks));
                    (page.version, page.text) = (doc.version, doc.text.clone());
                }
                None => help.pages.push(Page { doc: doc.id, version: doc.version, text: doc.text.clone(), marks: Vec::new() }),
            }
        }
        for tool in &mut help.tools {
            let State::Running(server) = &mut tool.state else { continue };
            let mine: Vec<&Document> = docs.iter().filter(|d| helped(d) == Some(tool.language)).collect();
            for doc in &mine {
                // Rust looks for most mistakes when a file is saved. The others look at what is typed.
                let clean = tool.language == Tongue::Rust && !doc.dirty;
                server.follow(doc.path.as_deref().unwrap_or_default(), tool.language.id(), doc.version, &doc.text, clean);
            }
            server.keep_only(&mine.iter().filter_map(|d| d.path.as_deref()).collect::<Vec<_>>());
        }
    }

    fn take_problems(&mut self) {
        let App { docs, help, .. } = self;
        for tool in &mut help.tools {
            let State::Running(server) = &tool.state else { continue };
            if server.round == tool.round {
                continue;
            }
            tool.round = server.round;
            for page in &mut help.pages {
                let Some(doc) = docs.iter().find(|d| d.id == page.doc && helped(d) == Some(tool.language)) else { continue };
                let problems = server.problems.iter().find(|p| Some(&p.0) == doc.path.as_ref()).map_or(&[][..], |p| &p.1);
                // The compiler speaks of the file on disk, and what was typed since then may have moved the lines.
                let (checked, seen): (Vec<_>, Vec<_>) = problems.iter().cloned().partition(|p| tool.language == Tongue::Rust && p.source != ANALYZER);
                let mut all = marks(&page.text, &seen);
                all.extend(shifted(doc.on_disk(), &page.text, marks(doc.on_disk(), &checked)));
                all.sort_by_key(|m| (m.chars.start, m.weight));
                page.marks = all;
            }
        }
    }

    // ---- Asking

    /// How things stand for the page on show.
    pub fn standing(&mut self) -> Standing {
        let Some(language) = self.active_doc().and_then(|d| helped(d)).filter(|_| self.settings.code_help) else { return Standing::Quiet };
        if self.help.installing.is_some() {
            return Standing::Quiet;
        }
        match self.help.tools.iter().find(|t| t.language == language).map(|t| &t.state) {
            // Without a program for this folder, there is nothing to look with yet.
            None => if self.help_folder(language).is_some() { Standing::Offer(language) } else { Standing::Quiet },
            Some(State::Missing) => Standing::Offer(language),
            Some(State::Running(server)) => match &server.trouble {
                Some(why) => Standing::Lost(why.clone()),
                None if server.reading => Standing::Reading,
                None => Standing::Ready,
            },
            Some(State::Looking) => Standing::Quiet,
            Some(State::Broken(why)) => Standing::Broken(language, why.clone()),
        }
    }

    fn server(&mut self, doc: u64) -> Option<&mut Server> {
        let language = self.docs.iter().find(|d| d.id == doc).and_then(helped)?;
        self.help.tools.iter_mut().find(|t| t.language == language).and_then(|t| match &mut t.state {
            State::Running(server) => Some(server),
            _ => None,
        })
    }

    fn put(&mut self, ctx: &Context, question: Question, doc: u64, at: usize) {
        let Some((path, text, version)) = self.doc(doc).and_then(|d| Some((d.path.clone()?, d.text.clone(), d.version))) else { return };
        let Some(server) = self.server(doc) else { return };
        if server.can(&question) {
            server.ask(question, &path, &text, at, version);
        } else if !matches!(question, Question::Names | Question::Explain | Question::Signature) {
            self.tell(ctx, "The helper for this language cannot do that");
        }
    }

    #[cfg(feature = "shot")]
    pub fn ask_again(&mut self, ctx: &Context, question: Question, doc: u64, at: usize) {
        self.want(ctx, question, doc, at);
    }

    /// Ask in the next frame, when the server has the text as it is now.
    fn want(&mut self, ctx: &Context, question: Question, doc: u64, at: usize) {
        self.help.wants.retain(|w| std::mem::discriminant(&w.0) != std::mem::discriminant(&question));
        self.help.wants.push((question, doc, at));
        ctx.request_repaint();
    }

    /// Whether an answer is still to come that changes what is on show.
    #[cfg(any(test, feature = "shot"))]
    pub fn help_is_busy(&self) -> bool {
        const ALL: [Question; 6] = [Question::Names, Question::Explain, Question::Signature, Question::Definition, Question::Uses, Question::Tidy];
        let waits = |s: &Server| !s.ready || s.reading && s.trouble.is_none() || ALL.iter().any(|q| s.is_asked(q)) || s.is_asked(&Question::Rename(String::new()));
        !self.help.wants.is_empty() || self.help.tools.iter().any(|t| matches!(&t.state, State::Running(s) if waits(s)) || matches!(t.state, State::Looking))
    }

    /// Somebody pressed a key for something at the cursor.
    pub fn ask_at_cursor(&mut self, ctx: &Context, question: Question) {
        let Some((id, at, language)) = self.active_doc().map(|d| (d.id, d.cursor.end, helped(d))) else {
            return self.tell(ctx, "Open an R, Python or Rust file first");
        };
        if question == Question::Names && language.is_some_and(|l| self.offer_columns(id, at, l)) {
            return;
        }
        if self.server(id).is_none() {
            return match (question, language, self.standing()) {
                // Words that are in the file already are better than nothing.
                (Question::Names, _, _) => self.offer_words(id, at),
                (_, None, _) => self.tell(ctx, "This works in saved R, Python and Rust files"),
                (_, _, Standing::Offer(language)) => self.tell(ctx, format!("Set up code help for {} first. The link is below the page.", language.name())),
                (_, _, Standing::Broken(_, why)) => self.fail(ctx, format!("Code help has stopped: {why}")),
                _ => self.tell(ctx, "Code help is still starting"),
            };
        }
        if question != Question::Names && self.standing() == Standing::Reading {
            // It would answer that there is nothing, although it only has not got there yet.
            return self.tell(ctx, "Code help is still reading the project");
        }
        if question == Question::Explain {
            self.show_card(ctx, id, at, true);
        } else {
            self.want(ctx, question, id, at);
        }
    }

    // ---- While typing

    /// Something happened on the active page.
    pub fn page_was(&mut self, ctx: &Context, seen: &Seen) {
        let Some((id, cursor, language)) = self.active_doc().and_then(|d| Some((d.id, d.cursor.clone(), helped(d)?))) else {
            self.help.names = None;
            return self.leave_card();
        };
        if self.help.names.as_ref().is_some_and(|n| n.doc != id) {
            self.help.names = None;
        }
        if self.help.signature.as_ref().is_some_and(|s| s.0 != id) {
            self.help.signature = None;
        }
        if seen.typed || seen.moved {
            self.leave_card();
        }
        if seen.typed {
            self.typed(ctx, id, cursor.end, seen.letter, language);
        } else if seen.moved {
            self.help.names = None;
            if self.help.signature.is_some() {
                self.want(ctx, Question::Signature, id, cursor.end);
            }
        }
        if let Some(at) = seen.asked {
            self.want(ctx, Question::Definition, id, at);
        }
        if let Some(at) = seen.resting.filter(|_| self.help.names.is_none()) {
            self.show_card(ctx, id, at, false);
        }
    }

    fn typed(&mut self, ctx: &Context, id: u64, at: usize, letter: Option<char>, language: Tongue) {
        let Some(text) = self.doc(id).map(|d| d.text.clone()) else { return };
        if let Some(names) = &mut self.help.names {
            if !names.narrow(&text, at, language) {
                self.help.names = None;
            } else if !names.complete {
                self.want(ctx, Question::Names, id, at);
            }
        }
        let Some(letter) = letter else {
            if self.help.signature.is_some() {
                self.want(ctx, Question::Signature, id, at);
            }
            return;
        };
        let line = &text[..byte_of(&text, at)];
        let line = &line[line.rfind('\n').map_or(0, |i| i + 1)..];
        let quiet = in_words(line, language);
        let (names, signature) = self.server(id).map_or((false, false), |s| (s.starts(&Question::Names, letter), s.starts(&Question::Signature, letter)));
        // Rust also names letters that only sometimes begin a name, such as the first of two colons.
        let names = names && (language != Tongue::Rust || letter == '.' || line.ends_with("::"));
        // A word begins with a letter, so numbers are left alone.
        let word = word_before(&text, at, language);
        let starts = is_part(letter, language) && text[byte_of(&text, word)..].starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '.');
        if self.help.names.is_none() && !letter.is_whitespace() && self.offer_columns(id, at, language) {
            return;
        }
        if self.help.names.is_none() && !quiet && (starts || names) {
            self.want(ctx, Question::Names, id, at);
        }
        if self.help.signature.is_some() && ")(,".contains(letter) || !quiet && (signature || letter == '(') {
            self.want(ctx, Question::Signature, id, at);
        }
    }

    /// The columns of a table that is there already, after `visits$` or `visits["`. Returns whether there are any to offer.
    fn offer_columns(&mut self, id: u64, at: usize, language: Tongue) -> bool {
        let Some(session) = language.session() else { return false };
        let Some((table, start, quoted)) = self.doc(id).and_then(|d| column_after(&d.text, at, language)) else { return false };
        let known = self.columns_of(session, &table);
        let all: Vec<Name> = known.iter().map(|c| Name { label: c.clone(), kind: "column", insert: if quoted { c.clone() } else { by_name(c) }, ..Default::default() }).collect();
        if all.is_empty() {
            return false;
        }
        self.offer_from(id, start, all, true, at);
        self.help.names.is_some()
    }

    /// Words of this file, for languages without a server.
    fn offer_words(&mut self, id: u64, at: usize) {
        let Some(doc) = self.doc(id) else { return };
        let language = helped(doc).unwrap_or(Tongue::Python);
        let start = word_before(&doc.text, at, language);
        let typed: String = doc.text.chars().skip(start).take(at - start).collect();
        let mut known = HashSet::new();
        let words = doc.text.split(|c: char| !is_part(c, language)).filter(|w| w.chars().count() > 2 && *w != typed && !w.starts_with(|c: char| c.is_ascii_digit()));
        let all: Vec<Name> = words.filter(|w| known.insert(*w)).map(|w| Name { label: w.into(), insert: w.into(), ..Default::default() }).collect();
        self.offer_from(id, start, all, true, at);
    }

    fn offer_from(&mut self, id: u64, start: usize, all: Vec<Name>, complete: bool, at: usize) {
        let Some((text, language)) = self.doc(id).map(|d| (d.text.clone(), helped(d).unwrap_or(Tongue::Python))) else { return };
        let mut names = Names { doc: id, start, all, complete, fits: Vec::new(), selected: 0 };
        self.help.names = names.narrow(&text, at, language).then_some(names);
    }

    /// Put the chosen name where the word is.
    pub fn use_name(&mut self, which: usize) {
        let Some(names) = self.help.names.take() else { return };
        let Some(name) = names.fits.get(which).and_then(|i| names.all.get(*i)) else { return };
        let Some(doc) = self.doc(names.doc) else { return };
        let start = name.from.map_or(names.start, |s| s.char_in(&doc.text)).min(doc.cursor.end);
        let range = byte_of(&doc.text, start)..byte_of(&doc.text, doc.cursor.end);
        doc.text.replace_range(range, &name.insert);
        let end = start + name.insert.chars().count();
        doc.touch();
        doc.cursor = end..end;
        doc.jump = Some(end..end);
        (doc.gentle, doc.focus) = (true, true);
    }

    // ---- Explanations and problems

    pub fn marks_of(&self, doc: Option<u64>) -> &[Mark] {
        self.help.marks_of(doc)
    }

    /// Show what is known about a place, starting with its problems.
    fn show_card(&mut self, ctx: &Context, doc: u64, at: usize, held: bool) {
        if !held && self.help.card.as_ref().is_some_and(|c| c.doc == doc && (c.held || c.chars.contains(&at))) {
            return;
        }
        let problems: Vec<Mark> = self.marks_of(Some(doc)).iter().filter(|m| m.chars.contains(&at) || held && m.chars.end == at).cloned().collect();
        let Some((text, language)) = self.doc(doc).and_then(|d| Some((d.text.clone(), helped(d)?))) else { return };
        let word = word_around(&text, at, language);
        let chars = if word.is_empty() { problems.first().map_or(at..at, |m| m.chars.clone()) } else { word.clone() };
        if chars.is_empty() {
            return self.leave_card();
        }
        self.help.card = Some(Card { doc, chars, problems: problems.into_iter().map(|m| (m.weight, m.text)).collect(), about: Vec::new(), held });
        if !word.is_empty() {
            self.want(ctx, Question::Explain, doc, at.min(word.end - 1).max(word.start));
        }
    }

    pub fn leave_card(&mut self) {
        self.help.card = None;
    }

    /// Go to the next or previous problem on this page and say what it is.
    pub fn problem_step(&mut self, ctx: &Context, forward: bool) {
        let Some((id, at)) = self.active_doc().map(|d| (d.id, d.cursor.start)) else { return };
        // Matters of style are in the list, but nobody has to walk through them.
        let mut marks: Vec<Mark> = self.marks_of(Some(id)).iter().filter(|m| m.weight != Weight::Hint).cloned().collect();
        marks.sort_by_key(|m| m.chars.start);
        let next = if forward { marks.iter().find(|m| m.chars.start > at).or(marks.first()) } else { marks.iter().rev().find(|m| m.chars.start < at).or(marks.last()) };
        let Some(next) = next.cloned() else { return self.tell(ctx, "There are no problems on this page") };
        self.go_to_problem(id, &next);
    }

    pub fn go_to_problem(&mut self, doc: u64, mark: &Mark) {
        self.show(doc);
        let at = mark.chars.start;
        if let Some(doc) = self.doc(doc) {
            doc.cursor = at..at;
            doc.jump = Some(at..at);
        }
        let problems = self.marks_of(Some(doc)).iter().filter(|m| m.chars.contains(&at)).map(|m| (m.weight, m.text.clone())).collect();
        self.help.card = Some(Card { doc, chars: mark.chars.clone(), problems, about: Vec::new(), held: true });
    }

    /// How many errors and warnings a page has.
    pub fn problems_on(&self, doc: Option<u64>) -> usize {
        self.marks_of(doc).iter().filter(|m| m.weight != Weight::Hint).count()
    }

    // ---- Answers

    fn answered(&mut self, ctx: &Context, reply: Reply) {
        let Some((id, version, cursor)) = self.docs.iter().find(|d| d.path.as_ref() == Some(&reply.path)).map(|d| (d.id, d.version, d.cursor.end)) else { return };
        let active = self.active == Some(id) && self.page_shown();
        match (reply.question, reply.answer) {
            (Question::Names, Answer::Names { mut names, complete }) if active => {
                let Some((start, now)) = self.doc(id).and_then(|d| Some((helped(d)?, &d.text))).map(|(l, t)| (word_before(t, reply.at, l), word_before(t, cursor, l))) else { return };
                if self.doc(id).and_then(|d| helped(d)) == Some(Tongue::Rust) {
                    for name in &mut names {
                        name.kind = match name.kind {
                            "interface" => "trait",
                            "member" => "variant",
                            kind => kind,
                        };
                    }
                }
                // The cursor may be in another word by now.
                if start == now && cursor >= reply.at {
                    let selected = self.help.names.as_ref().filter(|n| n.start == start && n.selected > 0).and_then(|n| n.all.get(*n.fits.get(n.selected)?)).map(|n| n.label.clone());
                    self.offer_from(id, start, names, complete, cursor);
                    // Whoever is choosing already keeps the place.
                    if let (Some(names), Some(label)) = (&mut self.help.names, selected) {
                        names.selected = names.fits.iter().position(|i| names.all[*i].label == label).unwrap_or(0);
                    }
                }
            }
            (Question::Explain, Answer::Explanation(text)) if version == reply.version => {
                if let Some(card) = self.help.card.as_mut().filter(|c| c.doc == id && c.chars.contains(&reply.at)) {
                    card.about = text.map_or(Vec::new(), |t| pieces(&t));
                    name_first(&mut card.about);
                    if card.about.is_empty() && card.problems.is_empty() {
                        let held = card.held;
                        self.leave_card();
                        if held {
                            self.tell(ctx, "Nothing is known about this name");
                        }
                    }
                }
            }
            (Question::Signature, Answer::Signature(signature)) if active => self.help.signature = signature.map(|s| (id, s)),
            (Question::Definition, Answer::Places(places)) if active => self.go_to_definition(ctx, id, reply.at, places),
            (Question::Uses, Answer::Places(places)) => self.show_uses(ctx, id, reply.at, places),
            (Question::Rename(new), Answer::Edits(_)) if version != reply.version => self.rename_failed("The page was changed in the meantime. Try again.", &new),
            (Question::Rename(new), Answer::Edits(edits)) => self.rename_with(ctx, new, edits),
            (Question::Rename(new), Answer::Trouble(why)) => self.rename_failed(&why, &new),
            (Question::Tidy, Answer::Edits(_)) if version != reply.version => self.tell(ctx, "The page was changed in the meantime, so it stays as it is"),
            (Question::Tidy, Answer::Edits(edits)) => self.tidy_with(ctx, id, &edits[0].1),
            (question, Answer::Trouble(why)) if !matches!(question, Question::Names | Question::Explain | Question::Signature) => self.fail(ctx, format!("That did not work: {why}")),
            _ => {}
        }
    }

    /// The path under which Chevron knows a file.
    fn own_name(&self, path: &str) -> String {
        let open = self.all_docs().filter(|d| d.machine.is_local()).filter_map(|d| d.path.as_ref()).find(|p| same_path(p, path));
        open.cloned().unwrap_or_else(|| path.to_owned())
    }

    fn go_to_definition(&mut self, ctx: &Context, doc: u64, at: usize, places: Vec<Place>) {
        let Some((name, path, here)) = self.doc(doc).and_then(|d| {
            let word = word_around(&d.text, at, helped(d)?);
            Some((d.text.chars().skip(word.start).take(word.len()).collect::<String>(), d.path.clone()?, d.cursor.start))
        }) else { return };
        let Some(place) = places.into_iter().next() else {
            return self.tell(ctx, if name.is_empty() { "There is no name at the cursor".into() } else { format!("It is not known where {name} comes from") });
        };
        let target = self.own_name(&place.path);
        // The way back starts in the project that the name leads to.
        let room = self.room_for(&Machine::Local, &target).unwrap_or(self.rooms.here());
        self.within(room, |app| app.leave_trail(path, here));
        let open = self.all_docs().find(|d| d.path.as_ref() == Some(&target));
        let col = open.and_then(|d| d.text.split('\n').nth(place.from.line)).map_or(place.from.col, |l| place.from.col_in(l));
        self.open_there(ctx, Machine::Local, target, place.from.line, col..col);
    }

    /// Remember a place to come back to.
    pub fn leave_trail(&mut self, path: String, at: usize) {
        self.help.trail.push((path, at));
        let extra = self.help.trail.len().saturating_sub(TRAIL);
        self.help.trail.drain(..extra);
    }

    /// Back to where the last jump started.
    pub fn go_back(&mut self, ctx: &Context) {
        let Some((path, at)) = self.help.trail.pop() else { return self.tell(ctx, "There is no earlier place to go back to") };
        self.go_where(ctx, &Machine::Local, &path);
        match self.showing(&Machine::Local, &path) {
            Some(id) => {
                self.show(id);
                if let Some(doc) = self.doc(id) {
                    doc.jump = Some(at..at);
                }
            }
            None => self.open(ctx, path),
        }
    }

    /// Show every use on the page for searching.
    fn show_uses(&mut self, ctx: &Context, doc: u64, at: usize, places: Vec<Place>) {
        let Some((name, root)) = self.doc(doc).and_then(|d| {
            let word = word_around(&d.text, at, helped(d)?);
            let folder = Path::new(d.path.as_ref()?).parent()?.to_string_lossy().into_owned();
            Some((d.text.chars().skip(word.start).take(word.len()).collect::<String>(), folder))
        }) else { return };
        if places.is_empty() || name.is_empty() {
            return self.tell(ctx, "No uses were found for what is at the cursor");
        }
        let root = self.workspace.as_ref().map_or(root, |w| w.root.clone());
        let mut files: Vec<(String, Option<String>, Vec<Place>)> = Vec::new();
        for place in places {
            let path = self.own_name(&place.path);
            match files.iter_mut().find(|f| f.0 == path) {
                Some(file) => file.2.push(place),
                None => {
                    let open = self.docs.iter().find(|d| d.path.as_ref() == Some(&path)).map(|d| d.text.clone());
                    files.push((path, open, vec![place]));
                }
            }
        }
        self.job(ctx, move || {
            let mut found = Vec::new();
            let mut outside = 0;
            for (path, open, places) in files {
                // Uses inside of packages are none of ours.
                let Some(name) = Machine::Local.relative(&root, &path) else {
                    outside += places.len();
                    continue;
                };
                let text = open.or_else(|| Some(String::from_utf8(Machine::Local.read(&path).ok()?.0).ok()?.replace("\r\n", "\n")));
                let Some(text) = text else { continue };
                let places: Vec<(usize, Range<usize>)> = places.iter().map(|p| (p.from.line, p.from.col..if p.to.line == p.from.line { p.to.col } else { usize::MAX })).collect();
                found.push(search::lines_at(name, &text, &places));
            }
            Event::Help(Happened::Uses { name, found, outside })
        });
    }

    // ---- Changes

    pub fn offer_renaming(&mut self, ctx: &Context) {
        let Some((id, at, word)) = self.active_doc().and_then(|d| {
            let word = word_around(&d.text, d.cursor.end, helped(d)?);
            Some((d.id, d.cursor.end, d.text.chars().skip(word.start).take(word.len()).collect::<String>()))
        }) else { return self.ask_at_cursor(ctx, Question::Rename(String::new())) };
        if self.server(id).is_none() {
            return self.ask_at_cursor(ctx, Question::Rename(String::new()));
        }
        if word.is_empty() {
            return self.tell(ctx, "Put the cursor on the name that should change");
        }
        self.dialog = Some(Dialog::Rename(Renaming { doc: id, at, new: word.clone(), old: word, fresh: true, ..Default::default() }));
    }

    /// The user typed a new name.
    pub fn rename(&mut self, ctx: &Context, mut renaming: Renaming) {
        renaming.new = renaming.new.trim().to_owned();
        renaming.trouble = None;
        renaming.asked = true;
        self.want(ctx, Question::Rename(renaming.new.clone()), renaming.doc, renaming.at);
        self.dialog = Some(Dialog::Rename(renaming));
    }

    fn rename_failed(&mut self, why: &str, new: &str) {
        if let Some(Dialog::Rename(renaming)) = &mut self.dialog
            && renaming.new == new
        {
            (renaming.asked, renaming.fresh) = (false, true);
            renaming.trouble = Some(why.to_owned());
        }
    }

    fn rename_with(&mut self, ctx: &Context, new: String, edits: Vec<(String, Vec<Edit>)>) {
        // Whoever closed the sheet has changed their mind.
        if !matches!(&self.dialog, Some(Dialog::Rename(r)) if r.new == new && r.asked) {
            return;
        }
        if edits.is_empty() {
            return self.rename_failed("There is nothing to change for this name.", &new);
        }
        let inside = |path: &str| match &self.workspace {
            Some(w) => w.machine.relative(&w.root, path).is_some(),
            None => self.docs.iter().any(|d| d.path.as_deref().is_some_and(|p| same_path(p, path))),
        };
        if let Some((path, _)) = edits.iter().find(|(path, _)| !inside(path)) {
            let why = format!("This name also belongs to {}, which is not part of this project.", file_name(path));
            return self.rename_failed(&why, &new);
        }
        self.dialog = None;
        if let Some(id) = self.active {
            self.activate(id);
        }
        let mut open = 0;
        let mut closed = Vec::new();
        for (path, edits) in edits {
            let path = self.own_name(&path);
            match self.docs.iter_mut().find(|d| d.machine.is_local() && d.path.as_ref() == Some(&path)) {
                Some(doc) => {
                    let text = lsp::apply(&doc.text, &edits);
                    let at = crate::team::follow(&doc.text, &text, doc.cursor.start);
                    editor::change(ctx, doc, text, at..at);
                    open += 1;
                }
                None => closed.push((path, edits)),
            }
        }
        self.job(ctx, move || {
            let (mut before, mut trouble) = (Vec::new(), Vec::new());
            for (path, edits) in closed {
                match search::change_file(&Machine::Local, &path, |text| lsp::apply(text, &edits)) {
                    Ok(old) => before.push(old),
                    Err(e) => trouble.push(format!("{} still has the old name: {e}", file_name(&path))),
                }
            }
            Event::Help(Happened::Changed { new, open, before, trouble })
        });
    }

    fn tidy_with(&mut self, ctx: &Context, id: u64, edits: &[Edit]) {
        let Some(doc) = self.doc(id) else { return };
        let text = lsp::apply(&doc.text, edits);
        if text == doc.text {
            let mistake = self.marks_of(Some(id)).iter().any(|m| m.weight == Weight::Error);
            return self.tell(ctx, if mistake { "Nothing changed. Code with a mistake in it cannot be tidied." } else { "It is tidy already" });
        }
        let at = crate::team::follow(&doc.text, &text, doc.cursor.start);
        editor::change(ctx, doc, text, at..at);
        self.tell(ctx, "Tidied up");
    }

    // ---- Setting up

    /// Show the sheet that installs what is missing.
    pub fn offer_help(&mut self, ctx: &Context) {
        let Some(language) = self.active_doc().and_then(|d| Tongue::of(&d.extension())) else {
            return self.tell(ctx, "Open an R, Python or Rust file first");
        };
        if !self.settings.code_help {
            self.settings.code_help = true;
            self.save_settings(ctx);
        }
        let Some(folder) = self.help_folder(language) else { return self.tell(ctx, "Save the file in a folder on this computer first") };
        match language.session() {
            Some(session) if self.settings.program(session, &folder).is_none_or(|p| !session::usable(Path::new(&p))) => {
                // The server runs in the user's own program, and nobody has said which one that is.
                self.help.setting_up = true;
                return self.find_programs(ctx, session, Vec::new());
            }
            None => {
                let cargo = self.help.cargo.clone().or_else(cargo::find);
                self.help.step = match &cargo {
                    None => Step::GetRust,
                    Some(_) if self.agreed(language, &folder).is_none() => Step::Agree,
                    Some(cargo) => Step::Add(cargo::rustup(cargo)),
                };
                if !matches!(self.help.step, Step::Add(_)) {
                    return self.dialog = Some(Dialog::CodeHelp { language, trouble: None });
                }
            }
            _ => {}
        }
        match self.help.tools.iter().find(|t| t.language == language).map(|t| &t.state) {
            Some(State::Running(server)) if server.trouble.is_none() => self.tell(ctx, format!("Code help for {} is on", language.name())),
            Some(State::Running(_) | State::Broken(_)) => {
                self.help.tools.retain(|t| t.language != language);
                self.help.ended.remove(&language);
            }
            Some(State::Missing) => {
                let trouble = (self.help.step == Step::Add(None) && language == Tongue::Rust).then(|| "This Rust did not come from rustup. Add rust-analyzer in the way that you installed Rust, and try again.".to_owned());
                self.dialog = Some(Dialog::CodeHelp { language, trouble });
            }
            // The answer is on its way.
            Some(State::Looking) | None => self.help.setting_up = true,
        }
    }

    /// The user agrees that the code of this project runs, so that rust-analyzer gets to know it.
    pub fn agree_to_analyzer(&mut self, ctx: &Context) {
        let Some(folder) = self.help_folder(Tongue::Rust) else { return };
        if self.agreed(Tongue::Rust, &folder).is_none() {
            self.settings.analyzed.insert(0, folder);
            self.save_settings(ctx);
        }
        self.help.setting_up = true;
        self.dialog = None;
        if let Some(id) = self.active {
            self.activate(id);
        }
    }

    /// What Install would run, for the user to read.
    pub fn installation(&self, language: Tongue) -> Option<(String, PathBuf, Vec<String>)> {
        let folder = self.help_folder(language)?;
        let words = |all: &[&str]| all.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        let Some(session) = language.session() else {
            // rustup adds it to the Rust that this project uses.
            let Step::Add(Some(rustup)) = &self.help.step else { return None };
            return Some((rustup.to_string_lossy().into_owned(), PathBuf::from(folder), words(&["component", "add", "rust-analyzer", "rust-src"])));
        };
        let program = self.settings.program(session, &folder)?;
        let place = helper(session, &program, self.help.home.as_deref()?)?;
        let arguments = match session {
            Language::Python => {
                let mut all = words(&["-m", "pip", "install", "--disable-pip-version-check", "--no-input", "--target"]);
                all.push(place.to_string_lossy().into_owned());
                all.extend(words(&["python-lsp-server", "pyflakes", "python-lsp-black"]));
                all
            }
            Language::R => {
                let mut all = words(&["--no-echo", "--no-restore", "--no-save"]);
                all.push(format!("--file={}", self.settings.scripts().join("chevron_add_code_help.R").display()));
                all.extend(["--args".to_owned(), place.to_string_lossy().into_owned()]);
                all
            }
        };
        Some((program, place, arguments))
    }

    pub fn install_help(&mut self, ctx: &Context, language: Tongue) {
        let Some((program, place, arguments)) = self.installation(language) else {
            return self.dialog = Some(Dialog::CodeHelp { language, trouble: Some(format!("It is not clear which version of {} this is.", language.name())) });
        };
        self.help.installing = Some(language);
        self.help.tools.retain(|t| t.language != language);
        let scripts = self.settings.scripts();
        self.job(ctx, move || {
            let install = || {
                let Some(session) = language.session() else {
                    let mut command = Program::new(&program);
                    command.args(&arguments).current_dir(&place);
                    return run_local(&mut command, b"").map(drop).map_err(|e| reason(&e));
                };
                std::fs::create_dir_all(place.parent().unwrap_or(&place)).map_err(|e| e.to_string())?;
                if session == Language::R {
                    keep_script(&scripts, "chevron_add_code_help.R", include_str!("../assets/run/chevron_add_code_help.R"))?;
                }
                let mut command = Program::new(&program);
                command.args(&arguments).current_dir(place.parent().unwrap_or(&place));
                run_local(&mut command, b"").map_err(|e| reason(&e))?;
                if has_server(session, &place) { Ok(()) } else { Err("it ended without a message, but the helper is not there".into()) }
            };
            Event::Help(Happened::Installed { language, result: install() })
        });
    }

    pub fn toggle_help(&mut self, ctx: &Context) {
        self.settings.code_help ^= true;
        self.tell(ctx, if self.settings.code_help { "Code help is on" } else { "Code help is off" });
        self.save_settings(ctx);
    }

    pub fn help_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Looked { language, program, folder, result } => {
                let Some(tool) = self.help.tools.iter_mut().find(|t| t.language == language && t.program == program && t.folder == folder) else { return };
                tool.state = match result {
                    Ok(Some(server)) => State::Running(server),
                    Ok(None) => State::Missing,
                    Err(e) => State::Broken(e),
                };
                if std::mem::take(&mut self.help.setting_up) {
                    self.offer_help(ctx);
                }
            }
            Happened::Installed { language, result } => {
                self.help.installing = None;
                match result {
                    Ok(()) => {
                        if self.dialog.take_if(|d| matches!(d, Dialog::CodeHelp { language: l, .. } if *l == language)).is_some()
                            && let Some(id) = self.active
                        {
                            self.activate(id);
                        }
                        self.tell(ctx, format!("Code help for {} is installed", language.name()));
                    }
                    Err(e) => match &mut self.dialog {
                        Some(Dialog::CodeHelp { trouble, .. }) => *trouble = Some(e),
                        _ => self.fail(ctx, format!("Code help for {} could not be installed: {e}", language.name())),
                    },
                }
            }
            Happened::Uses { name, found, outside } => {
                if found.is_empty() {
                    return self.tell(ctx, format!("{name} is only used outside this project, in {}", number(outside, "place")));
                }
                self.show_found(name, found);
            }
            Happened::Changed { new, open, before, trouble } => {
                let files = open + before.len();
                let closed = before.len();
                if closed > 0 {
                    self.search.before = before;
                }
                self.look_at_git(ctx);
                match trouble.first() {
                    Some(first) => self.fail(ctx, first.clone()),
                    None if closed == 0 => self.tell(ctx, format!("Renamed to {new}")),
                    None => self.tell(ctx, format!("Renamed to {new} in {}. The ones that were not open are saved.", number(files, "file"))),
                }
            }
        }
    }

    /// Let the server for Rust say how far it is.
    #[cfg(any(test, feature = "shot"))]
    pub fn pretend_state(&mut self, reading: bool, trouble: Option<&str>) {
        for tool in &mut self.help.tools {
            if let State::Running(server) = &mut tool.state {
                (server.reading, server.trouble) = (reading, trouble.map(str::to_owned));
            }
        }
    }

    /// A small server that knows a few things, for tests and pictures.
    #[cfg(any(test, feature = "shot"))]
    pub fn pretend_help(&mut self, ctx: &Context, language: impl Into<Tongue>, folder: &str) {
        let language = language.into();
        match language.session() {
            Some(session) => self.settings.use_program(session, folder, "pretend"),
            None => self.settings.analyzed.push(folder.into()),
        }
        let program = self.agreed(language, folder).unwrap_or_default();
        let wake = ctx.clone();
        let server = lsp::pretend::server(folder, move || wake.request_repaint());
        self.help.tools.retain(|t| t.language != language);
        self.help.tools.push(Tool { language, program, folder: folder.into(), state: State::Running(server), round: 0 });
    }
}

impl Help {
    pub fn marks_of(&self, doc: Option<u64>) -> &[Mark] {
        self.pages.iter().find(|p| Some(p.doc) == doc).map_or(&[], |p| &p.marks)
    }
}

impl Names {
    /// Keep what fits the word at the cursor. Returns whether there is anything left to offer.
    fn narrow(&mut self, text: &str, at: usize, language: Tongue) -> bool {
        if at < self.start || word_before(text, at, language) > self.start {
            return false;
        }
        let typed: String = text.chars().skip(self.start).take(at - self.start).collect();
        if !typed.chars().all(|c| is_part(c, language)) {
            return false;
        }
        let small = typed.to_lowercase();
        let rank = |name: &Name| {
            let label = name.label.to_lowercase();
            match () {
                () if name.label.starts_with(&typed) => Some(0),
                () if label.starts_with(&small) => Some(1),
                // Names of parameters end like this, and other names in the middle of a word are rarely meant.
                () if label.split(['_', '.']).any(|w| w.starts_with(&small)) => Some(2),
                () if small.chars().count() > 1 => editing::fuzzy(&small, &label).map(|_| 3),
                () => None,
            }
        };
        let mut fits: Vec<(i32, usize)> = self.all.iter().enumerate().filter_map(|(i, n)| Some((rank(n)?, i))).collect();
        fits.sort();
        self.fits = fits.into_iter().map(|f| f.1).collect();
        self.selected = 0;
        // A word that is complete needs no help.
        match self.fits.as_slice() {
            [] => false,
            [only] => self.all[*only].insert != typed,
            _ => true,
        }
    }

    /// Whether choosing would change nothing.
    pub fn is_typed(&self, text: &str, at: usize) -> bool {
        let Some(name) = self.fits.get(self.selected).map(|i| &self.all[*i]) else { return true };
        text.chars().skip(self.start).take(at.saturating_sub(self.start)).eq(name.insert.chars())
    }
}

// ---- Words

/// The language of a document that can have help.
fn helped(doc: &Document) -> Option<Tongue> {
    let fits = doc.machine.is_local() && doc.path.is_some() && doc.text.len() <= LARGEST;
    Tongue::of(&doc.extension()).filter(|_| fits)
}

fn is_part(c: char, language: Tongue) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' && language == Tongue::R
}

/// Where the word starts that ends at the cursor.
pub fn word_before(text: &str, at: usize, language: Tongue) -> usize {
    let before = &text[..byte_of(text, at)];
    at - before.chars().rev().take_while(|c| is_part(*c, language)).count()
}

pub fn word_around(text: &str, at: usize, language: Tongue) -> Range<usize> {
    let start = word_before(text, at, language);
    start..at + text[byte_of(text, at)..].chars().take_while(|c| is_part(*c, language)).count()
}

/// The table whose column is being typed at the cursor, where the name of the column starts, and whether it is in quotes.
fn column_after(text: &str, at: usize, language: Tongue) -> Option<(String, usize, bool)> {
    let before = &text[..byte_of(text, at)];
    let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
    let word = |s: &str| -> String { s[s.char_indices().rev().take_while(|(_, c)| is_part(*c, language)).last().map_or(s.len(), |(i, _)| i)..].into() };
    let typed = word(line);
    let rest = &line[..line.len() - typed.len()];
    let (rest, quoted) = match rest.strip_suffix(['"', '\'']) {
        // Only an opening quote is followed by a name.
        Some(r) if !in_words(r, language) => (r.strip_suffix("[[").or(r.strip_suffix('['))?, true),
        Some(_) => return None,
        None => (rest.strip_suffix('$').filter(|r| language == Tongue::R && !in_words(r, language))?, false),
    };
    let table = word(rest);
    (!table.is_empty()).then(|| (table, at - typed.chars().count(), quoted))
}

/// How R wants the name of a column after `$`.
fn by_name(column: &str) -> String {
    let plain = column.chars().all(|c| is_part(c, Tongue::R)) && column.starts_with(|c: char| c.is_alphabetic() || c == '.');
    if plain { column.into() } else { format!("`{}`", column.replace('`', "\\`")) }
}

/// Whether the end of this line is inside of a comment or a string, where names are only in the way.
fn in_words(line: &str, language: Tongue) -> bool {
    let mut quote = None;
    let mut letters = line.chars();
    let rust = language == Tongue::Rust;
    while let Some(c) = letters.next() {
        match quote {
            Some(_) if c == '\\' => _ = letters.next(),
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if rust && c == '/' && letters.as_str().starts_with(['/', '*']) => return true,
            None if rust && c == '\'' => {
                // A letter in quotes ends soon. Otherwise it is the name of a lifetime, which has no second quote.
                let mut rest = letters.clone();
                let escaped = rest.next() == Some('\\');
                if escaped {
                    rest.next();
                }
                if escaped || rest.as_str().starts_with('\'') {
                    let end = rest.as_str().find('\'').map_or(rest.as_str().len(), |i| i + 1);
                    letters = rest.as_str()[end..].chars();
                }
            }
            None if rust && c == '#' => {}
            None if c == '#' => return true,
            None if c == '"' || c == '\'' => quote = Some(c),
            None => {}
        }
    }
    quote.is_some()
}

/// Problems as places in the text.
fn marks(text: &str, problems: &[lsp::Problem]) -> Vec<Mark> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for line in &lines {
        starts.push(at);
        at += line.chars().count() + 1;
    }
    let mark = |p: &lsp::Problem| {
        // Text that has become shorter in the meantime puts them at its end.
        let line = p.from.line.min(lines.len() - 1);
        let length = lines[line].chars().count();
        let from = p.from.col_in(lines[line]).min(length.saturating_sub(1));
        let to = if p.to.line > line { length } else { p.to.col_in(lines[line]) };
        let cols = from..to.max(from + 1);
        Mark { chars: starts[line] + cols.start..starts[line] + cols.end, line, cols, weight: p.weight, text: p.text.clone(), source: p.source.clone() }
    };
    let mut out: Vec<Mark> = problems.iter().map(mark).collect();
    out.sort_by_key(|m| (m.chars.start, m.weight));
    // R's two checkers can find the same thing.
    out.dedup_by(|b, a| a.chars == b.chars && a.text == b.text);
    out
}

/// Move problems along with an edit, until the server has looked at the new text.
fn shifted(old: &str, new: &str, marks: Vec<Mark>) -> Vec<Mark> {
    if marks.is_empty() {
        return marks;
    }
    let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let (olds, news) = (old.chars().count(), new.chars().count());
    let tail = old.chars().rev().zip(new.chars().rev()).take_while(|(a, b)| a == b).count().min(olds.min(news) - same);
    let changed = same..olds - tail;
    let kept = marks.into_iter().filter_map(|mut m| {
        if m.chars.start >= changed.end {
            m.chars = m.chars.start + news - olds..m.chars.end + news - olds;
        } else if m.chars.end > changed.start {
            // The edit is in the middle of it.
            return None;
        }
        Some(m)
    });
    let mut kept: Vec<Mark> = kept.collect();
    for m in &mut kept {
        let (line, col) = editing::line_col(new, m.chars.start);
        (m.line, m.cols) = (line, col..col + m.chars.len());
    }
    kept
}

/// Split an explanation into what is set differently. It is Markdown, or a page of R's own help.
pub fn pieces(text: &str) -> Vec<Piece> {
    let text = text.replace("\r\n", "\n");
    if text.lines().next().is_some_and(|l| l.contains("package:") && l.trim_end().ends_with("R Documentation")) {
        return r_page(&text);
    }
    let mut out = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let flush = |words: &mut Vec<&str>, out: &mut Vec<Piece>| {
        let text = words.join(" ");
        words.clear();
        if !text.trim().is_empty() {
            out.push(Piece::Words(plain(&text)));
        }
    };
    for line in text.lines() {
        match &mut code {
            Some(lines) if line.trim_start().starts_with("```") => {
                out.push(Piece::Code(lines.join("\n")));
                code = None;
            }
            Some(lines) => lines.push(line),
            None if line.trim_start().starts_with("```") => {
                flush(&mut words, &mut out);
                code = Some(Vec::new());
            }
            None if line.trim().is_empty() || line.trim() == "---" => flush(&mut words, &mut out),
            None if line.starts_with('#') => {
                flush(&mut words, &mut out);
                out.push(Piece::Title(plain(line.trim_start_matches('#').trim())));
            }
            None => {
                // Every point of a list has a line of its own.
                let start = line.trim_start().trim_start_matches(|c: char| c.is_ascii_digit());
                if ["- ", "* ", ":"].iter().any(|p| line.trim_start().starts_with(p)) || start.len() < line.trim_start().len() && start.starts_with(". ") {
                    flush(&mut words, &mut out);
                }
                words.push(line.trim());
            }
        }
    }
    if let Some(lines) = code {
        out.push(Piece::Code(lines.join("\n")));
    }
    flush(&mut words, &mut out);
    out
}

/// Rust begins with the module in which something is. What it looks like matters more, so that comes first.
fn name_first(all: &mut [Piece]) {
    if let [Piece::Code(module), Piece::Code(_), ..] = all
        && !module.is_empty()
        && module.chars().all(|c| c.is_alphanumeric() || "_:".contains(c))
    {
        let place = Piece::Words(format!("In {module}"));
        all.swap(0, 1);
        all[1] = place;
    }
}

/// Markdown without its marks. Inside of names they are part of the name.
fn plain(text: &str) -> String {
    text.replace("**", "").replace('`', "").replace("\\_", "_").replace("\\*", "*").replace("&nbsp;", " ")
}

/// R sets its help pages with spaces. Usage and examples are code, the rest is prose.
fn r_page(text: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut heading = "";
    let mut block: Vec<&str> = Vec::new();
    let flush = |block: &mut Vec<&str>, heading: &str, out: &mut Vec<Piece>| {
        while block.last().is_some_and(|l| l.trim().is_empty()) {
            block.pop();
        }
        if block.is_empty() {
            return;
        }
        if matches!(heading, "Usage" | "Examples") {
            let indent = block.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
            out.push(Piece::Code(block.iter().map(|l| l.get(indent..).unwrap_or("").trim_end()).collect::<Vec<_>>().join("\n")));
        } else {
            for part in block.split(|l| l.trim().is_empty()).filter(|p| !p.is_empty()) {
                let words = part.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
                out.push(if heading.is_empty() { Piece::Title(words) } else { Piece::Words(words) });
            }
        }
        block.clear();
    };
    for line in text.lines().skip(1) {
        match line.strip_suffix(':') {
            Some(title) if !line.starts_with(' ') => {
                flush(&mut block, heading, &mut out);
                heading = title;
                // The first section says what it is anyway.
                if title != "Description" {
                    out.push(Piece::Title(title.to_owned()));
                }
            }
            _ if block.is_empty() && line.trim().is_empty() => {}
            _ => block.push(line),
        }
    }
    flush(&mut block, heading, &mut out);
    out
}

// ---- The servers

/// What rust-analyzer says that it has found by itself. Everything else comes from the compiler.
const ANALYZER: &str = "rust-analyzer";

/// Start rust-analyzer, if the Rust of this project has it. The user has agreed to that before.
fn start_rust(cargo: Option<PathBuf>, folder: &str, wake: impl Fn() + Send + Clone + 'static) -> Result<Option<Server>, String> {
    let Some(cargo) = cargo.or_else(cargo::find) else { return Ok(None) };
    let Some(program) = cargo::analyzer(&cargo, folder) else { return Ok(None) };
    let mut command = Program::new(program);
    if let Some(paths) = cargo::paths(&cargo) {
        command.env("PATH", paths);
    }
    Server::start(&mut command, folder, rust_wishes(), wake).map(Some)
}

/// The folder for a server that was installed from here. Each version of a language has its own.
fn helper(language: Language, program: &str, home: &Path) -> Option<PathBuf> {
    let version = match language {
        Language::Python => python_home(program)?.0,
        Language::R => r_version(&r_home(program)?)?,
    };
    let minor = version.split('.').take(2).collect::<Vec<_>>().join(".");
    Some(home.join(format!("{} {minor}", language.name())))
}

fn has_server(language: Language, folder: &Path) -> bool {
    match language {
        Language::Python => folder.join("pylsp").join("__main__.py").is_file(),
        Language::R => folder.join("languageserver").join("DESCRIPTION").is_file(),
    }
}

/// Where the server is. `Some(None)` means among the program's own packages.
fn find(language: Language, program: &str, folder: &str, home: Option<&Path>) -> Option<Option<PathBuf>> {
    let own = match language {
        Language::Python => python_home(program).is_some_and(|(_, packages)| packages.iter().any(|p| has_server(language, p))),
        Language::R => r_home(program).is_some_and(|home| {
            let version = r_version(&home).unwrap_or_default();
            r_libraries(&home, &version, Path::new(folder), Path::new(folder)).iter().any(|l| has_server(language, l))
        }),
    };
    if own {
        return Some(None);
    }
    helper(language, program, home?).filter(|h| has_server(language, h)).map(Some)
}

fn keep_script(scripts: &Path, name: &str, contents: &str) -> Result<PathBuf, String> {
    let script = scripts.join(name);
    if std::fs::read_to_string(&script).ok().as_deref() != Some(contents) {
        std::fs::create_dir_all(scripts).and_then(|()| std::fs::write(&script, contents)).map_err(|e| e.to_string())?;
    }
    Ok(script)
}

fn start(language: Language, program: &str, folder: &str, helper: Option<&Path>, scripts: &Path, wake: impl Fn() + Send + Clone + 'static) -> Result<Server, String> {
    let mut command = Program::new(program);
    match language {
        Language::Python => {
            command.arg(keep_script(scripts, "chevron_code_help.py", include_str!("../assets/run/chevron_code_help.py"))?).args(helper);
        }
        Language::R => {
            let script = keep_script(scripts, "chevron_code_help.R", include_str!("../assets/run/chevron_code_help.R"))?;
            command.args(["--no-echo", "--no-restore", "--no-save"]).arg(format!("--file={}", script.display()));
            if let Some(helper) = helper {
                command.arg("--args").arg(helper);
            }
        }
    }
    Server::start(hidden(&mut command), folder, wishes(), wake)
}

/// What a server should do. Matters of style in Python are left to Tidy Up.
pub fn wishes() -> Value {
    let off = json!({ "enabled": false });
    json!({ "settings": {
        "pylsp": { "plugins": { "pycodestyle": off, "mccabe": off, "pylint": off, "flake8": off, "pydocstyle": off, "autopep8": off, "yapf": off, "black": { "enabled": true }, "pyflakes": { "enabled": true } } },
        "r": { "lsp": { "diagnostics": true, "max_completions": 200 } }
    } })
}

/// The same for Rust. It has a folder of its own for what it builds, so that it never has to wait for Cargo, nor Cargo
/// for it.
pub fn rust_wishes() -> Value {
    let rust = json!({
        "cargo": { "targetDir": true },
        "hover": { "actions": { "enable": false }, "links": { "enable": false }, "memoryLayout": { "enable": false } },
        "lens": { "enable": false }
    });
    json!({ "start": rust, "settings": { "rust-analyzer": rust } })
}

/// The line of a long message that says what went wrong.
fn reason(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let telling = lines.iter().rev().find(|l| l.to_lowercase().starts_with("error"));
    telling.or(lines.last()).map_or("it gave no reason".into(), |l| l.chars().take(300).collect())
}

/// Which files to keep beside each other in the list of problems.
pub fn by_page(app: &App) -> Vec<(u64, String, Vec<Mark>)> {
    let titles: HashMap<u64, String> = app.docs.iter().map(|d| (d.id, d.title())).collect();
    let mut out: Vec<_> = app.help.pages.iter().filter(|p| !p.marks.is_empty()).filter_map(|p| Some((p.doc, titles.get(&p.doc)?.clone(), p.marks.clone()))).collect();
    // The page on show comes first.
    out.sort_by_key(|p| (Some(p.0) != app.active, p.1.to_lowercase()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsp::Spot;

    #[test]
    fn words_end_where_the_language_says() {
        assert_eq!(word_before("x <- read.cs", 12, Tongue::R), 5);
        assert_eq!(word_before("é.cs", 4, Tongue::Python), 2);
        assert_eq!(word_around("sum(weeks)", 6, Tongue::Python), 4..9);
        assert_eq!(word_around("a + b", 2, Tongue::R), 2..2);
    }

    #[test]
    fn comments_and_strings_are_left_alone() {
        for line in ["# a na", "x = 'it", "print(\"a\\\"b", "x # 'a' b"] {
            assert!(in_words(line, Tongue::Python), "{line}");
        }
        for line in ["x = 'it' + na", "f(\"#\", na", ""] {
            assert!(!in_words(line, Tongue::Python), "{line}");
        }
        // Rust has its own comments. One quote is a lifetime, and two are a letter.
        for line in ["// a na", "x /* na", "f(\"a\\\"b", "let c = '\"'; \"na", "'\\'' // na", "/// na"] {
            assert!(in_words(line, Tongue::Rust), "{line}");
        }
        for line in ["#[der", "fn of<'a>(x: &'a st", "let c = '\"'; na", "let c = '\\''; na", "a / b", "'/' + na", "&'static st"] {
            assert!(!in_words(line, Tongue::Rust), "{line}");
        }
    }

    #[test]
    fn names_are_narrowed_while_typing() {
        let name = |label: &str| Name { label: label.into(), insert: label.into(), ..Default::default() };
        let mut names = Names { doc: 1, start: 4, all: ["sweep", "weekdays", "Weeks", "by_week", "mean"].map(name).into(), complete: true, fits: Vec::new(), selected: 0 };
        let mut left = |text: &str| names.narrow(text, text.len(), Tongue::R).then(|| names.fits.iter().map(|i| names.all[*i].label.clone()).collect::<Vec<_>>());
        assert_eq!(left("x = we").unwrap(), ["weekdays", "Weeks", "by_week", "sweep"]);
        assert_eq!(left("x = Week").unwrap()[0], "Weeks");
        assert_eq!(left("x = weekdays"), None, "it is there already");
        assert_eq!(left("x = we("), None);
        assert_eq!(left("x = ").unwrap().len(), 5, "everything fits before the first letter");
        assert_eq!(left("x ="), None, "the cursor left the word");
    }

    #[test]
    fn problems_move_along_with_the_text() {
        let problem = |line, from, to| lsp::Problem { from: Spot { line, col: from }, to: Spot { line, col: to }, weight: Weight::Error, text: "wrong".into(), source: String::new() };
        let text = "é = 1\nprint(oops)\nx";
        let all = marks(text, &[problem(1, 6, 10), problem(0, 0, 1), problem(9, 0, 5)]);
        let found: Vec<_> = all.iter().map(|m| (m.chars.clone(), m.line, m.cols.clone())).collect();
        assert_eq!(found, [(0..1, 0, 0..1), (12..16, 1, 6..10), (18..19, 2, 0..1)]);
        let after = shifted(text, "é = 1\n\nprint(oops)\nx", all.clone());
        assert_eq!(after[1].line, 2);
        assert_eq!(after[1].chars, 13..17);
        let after = shifted(text, "é = 1\nprint(oOps)\nx", all);
        assert_eq!(after.len(), 2, "whoever is changing it knows");
    }

    #[test]
    fn explanations_are_split_into_words_and_code() {
        let code = |t: &str| Piece::Code(t.into());
        let words = |t: &str| Piece::Words(t.into());
        let title = |t: &str| Piece::Title(t.into());
        assert_eq!(pieces("```python\nsum(a) -> int\n```\n\n\nReturn the **sum**\nof `a`.\n\nMore.\n- one\n- two"), [code("sum(a) -> int"), words("Return the sum of a."), words("More."), words("- one"), words("- two")]);
        let page = "sum      package:base      R Documentation\n\nSum of Vector Elements\n\nDescription:\n\n     'sum' returns\n     the sum.\n\nUsage:\n\n     sum(...,\n         na.rm = FALSE)\n     \nArguments:\n\n     ...: numbers\n";
        assert_eq!(pieces(page), [title("Sum of Vector Elements"), words("'sum' returns the sum."), title("Usage"), code("sum(...,\n    na.rm = FALSE)"), title("Arguments"), words("...: numbers")]);
    }

    #[test]
    fn columns_are_offered_where_a_column_is_named() {
        let at = |line: &str, language| column_after(&format!("é <- 1\n{line}"), line.chars().count() + 7, language).map(|(t, s, q)| (t, s - 7, q));
        let is = |t: &str, start, quoted| Some((t.to_owned(), start, quoted));
        assert_eq!(at("plot(my.cars$mp", Tongue::R), is("my.cars", 13, false));
        assert_eq!(at("cars$", Tongue::R), is("cars", 5, false));
        assert_eq!(at("cars[['w", Tongue::R), is("cars", 7, true));
        assert_eq!(at("sum(cars[\"", Tongue::Python), is("cars", 10, true));
        // The end of a text, a comment, something without a name and a list of names.
        for line in ["x = cars[\"mpg\"", "# cars[\"", "[\"", "f(1)[\"", "\"cars$", "cars$mpg + 1"] {
            assert_eq!(at(line, Tongue::R), None, "{line}");
        }
        assert_eq!(at("cars$m", Tongue::Python), None);
        assert_eq!((by_name("wt"), by_name("first name"), by_name("2nd")), ("wt".into(), "`first name`".into(), "`2nd`".into()));
    }

    #[test]
    fn a_failed_installation_gives_its_reason() {
        assert_eq!(reason("Collecting x\nERROR: No matching distribution found for x\n\nnotice"), "ERROR: No matching distribution found for x");
        assert_eq!(reason("trying\nExecution halted\n"), "Execution halted");
    }
}
