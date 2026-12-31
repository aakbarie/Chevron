//! Runs code from the page or the prompt, and decides which program to use for it.

use std::path::Path;
use std::sync::Arc;

use crate::machine::Machine;

use eframe::egui::{ColorImage, Context, TextureHandle};

use crate::app::{App, Dialog, Event, Pick};
use crate::chunks::{self, Chunk};
use crate::document::Document;
use crate::editing;
use crate::notebook;
use crate::session::{self, Code, Language, Scope, Session};
use crate::statement;
use crate::table::Source;

/// The panel under the page.
#[derive(Default)]
pub struct Results {
    pub shown: bool,
    /// Whose results are on show. `None` until something has run.
    pub language: Option<Language>,
    /// The terminal on show, in place of any results.
    pub terminal: Option<u64>,
    /// This project has been seen in the split screen, and got its terminal there.
    pub laid: bool,
    /// What is typed at the prompt.
    pub prompt: String,
    /// How far back in earlier code the prompt is.
    pub back: usize,
    /// Move the keyboard to the prompt.
    pub focus: bool,
    /// How many characters fit on a line.
    pub columns: usize,
    /// A program to ask about as soon as the question about another one is answered.
    pub next: Option<Starting>,
    /// A plot shown large.
    pub enlarged: Option<(Arc<ColorImage>, TextureHandle)>,
}

/// A program that is about to be started, once the user agrees to it.
#[derive(Clone)]
pub struct Starting {
    pub language: Language,
    pub programs: Vec<String>,
    pub chosen: usize,
    /// The server that these are on.
    pub host: Option<String>,
    /// The path of another one there.
    pub typed: String,
    /// What to run as soon as it has started.
    pub code: Vec<Code>,
}

impl App {
    pub fn session(&mut self, language: Language) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.language == language)
    }

    /// Whether code is running, in any language. Code that is paused is not.
    pub fn code_is_running(&self) -> bool {
        self.code_is_held() || self.sessions.iter().any(Session::works)
    }

    /// The language of the current page, if it is one that can run. In a report it is the one at the cursor.
    pub fn page_language(&mut self) -> Option<Language> {
        let doc = self.active_doc()?;
        let ending = doc.extension();
        if !chunks::is_report(&ending) {
            return Language::of(&ending);
        }
        let line = editing::line_col(&doc.text, doc.cursor.start).0;
        chunks::near(&chunks::find(&ending, &doc.text), line)?.language
    }

    /// The language that the results panel is about.
    pub fn results_language(&mut self) -> Option<Language> {
        self.results.language.or_else(|| self.page_language())
    }

    /// The page and its language, or an explanation why it cannot run.
    pub fn page(&mut self, ctx: &Context) -> Option<(Language, &mut Document)> {
        if !self.page_shown() {
            // Show first what is going to run.
            self.front();
            return None;
        }
        // Code goes nowhere that its file is not.
        let elsewhere = match (&self.workspace, self.docs.iter().find(|d| Some(d.id) == self.active)) {
            (Some(w), Some(doc)) if doc.path.is_some() && !w.machine.same(&doc.machine) => Some(doc.machine.host().map_or("this computer".to_owned(), str::to_owned)),
            _ => None,
        };
        if let Some(place) = elsewhere {
            self.tell(ctx, format!("This file is on {place}, and the open folder is not. Open its folder to run it"));
            return None;
        }
        let Some(language) = self.page_language() else {
            let text = match self.active_doc() {
                None => "Open an R or Python file to run it",
                Some(doc) if doc.path.is_none() => "Save the file as .R or .py first, so that Chevron knows its language",
                Some(doc) if chunks::is_report(&doc.extension()) => "There is no R or Python code on this page. A chunk starts with ```{r} or ```{python}",
                Some(doc) if doc.extension() == "rs" => "Rust runs as a whole. Press Ctrl+Shift+Enter",
                Some(_) => "Only R, Python and Rust files can run",
            };
            self.tell(ctx, text);
            return None;
        };
        self.active_doc().map(|doc| (language, doc))
    }

    /// Run what is selected, or else the statement at the cursor, and go on to the next one.
    pub fn run_statement(&mut self, ctx: &Context) {
        let Some((language, doc)) = self.page(ctx) else { return };
        let file = doc.path.clone().unwrap_or_default();
        let (text, line) = if doc.cursor.is_empty() {
            let (line, _) = editing::line_col(&doc.text, doc.cursor.start);
            let ending = doc.extension();
            let report = chunks::is_report(&ending).then(|| chunks::find(&ending, &doc.text));
            // The statement at a line, or the next one. In a report it can be in another chunk.
            let at = |line: usize| match &report {
                None => statement::at(language, &doc.text, line),
                Some(chunks) => {
                    let below = chunks.iter().filter(|c| c.language == Some(language) && c.lines.end > line);
                    below.into_iter().find_map(|c| statement::at(language, &chunks::only(&doc.text, &c.lines), line))
                }
            };
            let Some(lines) = at(line) else {
                return self.tell(ctx, "There is no code below the cursor");
            };
            let text = doc.text.lines().skip(lines.start).take(lines.len()).collect::<Vec<_>>().join("\n");
            let next = at(lines.end).map_or(lines.end, |next| next.start);
            let next = editing::char_of_line(&doc.text, next);
            doc.jump = Some(next..next);
            doc.gentle = true;
            (text, lines.start)
        } else {
            let bytes = editing::byte_of(&doc.text, doc.cursor.start)..editing::byte_of(&doc.text, doc.cursor.end);
            statement::selected(language, &doc.text, bytes)
        };
        self.run_code(ctx, language, Code { text, file, line, scope: Scope::Part });
    }

    pub fn run_file(&mut self, ctx: &Context) {
        // Rust has no session. It builds the whole program, and that runs in a terminal.
        if let Some(path) = self.active_doc().filter(|d| d.machine.is_local() && d.extension() == "rs").and_then(|d| d.path.clone()) {
            return self.run_rust(ctx, &path);
        }
        let Some((language, doc)) = self.page(ctx) else { return };
        let ending = doc.extension();
        if chunks::is_report(&ending) {
            let chunks: Vec<Chunk> = chunks::find(&ending, &doc.text).into_iter().filter(|c| !c.off).collect();
            return self.run_chunks(ctx, chunks);
        }
        let code = Code { text: doc.text.clone(), file: doc.path.clone().unwrap_or_default(), line: 0, scope: Scope::File };
        self.run_code(ctx, language, code);
    }

    /// Run the chunk that starts at a line, or the one at the cursor and go on to the next.
    pub fn run_chunk(&mut self, ctx: &Context, head: Option<usize>) {
        let Some((_, doc)) = self.page(ctx) else { return };
        let chunks = chunks::find(&doc.extension(), &doc.text);
        let line = editing::line_col(&doc.text, doc.cursor.start).0;
        let found = match head {
            Some(head) => chunks.iter().find(|c| c.head == head),
            None => chunks::near(&chunks, line),
        };
        let Some(chunk) = found.cloned() else {
            return self.tell(ctx, "This file has no chunks. A line that starts with # %% begins one");
        };
        if head.is_none() && let Some(next) = chunks.iter().find(|c| c.head > chunk.head && c.language.is_some()) {
            let start = editing::char_of_line(&doc.text, next.lines.start);
            (doc.jump, doc.gentle) = (Some(start..start), true);
        }
        self.run_chunks(ctx, vec![chunk]);
    }

    fn run_chunks(&mut self, ctx: &Context, chunks: Vec<Chunk>) {
        let Some(doc) = self.active_doc() else { return };
        let (file, notebook) = (doc.path.clone().unwrap_or_default(), doc.is_notebook());
        let mut codes: Vec<(Language, Vec<Code>)> = Vec::new();
        let (mut magic, mut foreign) = (false, 0);
        for chunk in chunks {
            let Some(language) = chunk.language else { continue };
            let lines: Vec<&str> = doc.text.split('\n').skip(chunk.lines.start).take(chunk.lines.len()).collect();
            let mut text = lines.join("\n");
            if notebook && language == Language::Python {
                let Some((plain, any)) = notebook::without_magic(&text) else {
                    foreign += 1;
                    continue;
                };
                magic |= any;
                text = plain;
            }
            if text.trim().is_empty() {
                continue;
            }
            let code = Code { text, file: file.clone(), line: chunk.lines.start, scope: Scope::Part };
            match codes.iter_mut().find(|(l, _)| *l == language) {
                Some((_, codes)) => codes.push(code),
                None => codes.push((language, vec![code])),
            }
        }
        match (foreign, magic) {
            (1.., _) => self.tell(ctx, "Cells that start with %% only run in Jupyter, so they were left out"),
            (0, true) => self.tell(ctx, "Lines that start with % or ! only work in Jupyter, so they were left out"),
            _ if codes.is_empty() => self.tell(ctx, "There is no code to run"),
            _ => {}
        }
        // The first language is the one on show.
        for (language, codes) in codes.into_iter().rev() {
            self.run_all(ctx, language, codes);
        }
    }

    pub fn run_prompt(&mut self, ctx: &Context) {
        let Some(language) = self.results_language() else { return };
        self.results.back = 0;
        let text = std::mem::take(&mut self.results.prompt);
        if !text.trim().is_empty() {
            self.run_code(ctx, language, Code { text, file: "prompt".into(), line: 0, scope: Scope::Part });
        }
    }

    /// Bring earlier code back to the prompt.
    pub fn recall(&mut self, older: bool) {
        let Some(language) = self.results_language() else { return };
        let mut earlier: Vec<String> = Vec::new();
        for run in self.session(language).iter().flat_map(|s| &s.runs) {
            let text = run.code.text.trim();
            if !text.contains('\n') && earlier.last().is_none_or(|last| last != text) {
                earlier.push(text.to_owned());
            }
        }
        let back = if older { (self.results.back + 1).min(earlier.len()) } else { self.results.back.saturating_sub(1) };
        self.results.back = back;
        self.results.prompt = if back == 0 { String::new() } else { earlier.swap_remove(earlier.len() - back) };
    }

    /// The folder that code runs in, and the computer it is on.
    fn place(&mut self) -> Option<(Machine, String)> {
        if let Some(w) = &self.workspace {
            return Some((w.machine.clone(), w.root.clone()));
        }
        // A map can be open without any page.
        let map = self.maps.iter().flat_map(|m| &m.layers).find_map(|l| l.source.file()).map(|path| (Machine::Local, path.to_owned()));
        let (machine, path) = self.active_doc().and_then(|d| Some((d.machine.clone(), d.path.clone()?))).or(map)?;
        let folder = match &machine {
            Machine::Local => Path::new(&path).parent()?.to_string_lossy().into_owned(),
            Machine::Ssh(_) => path[..path.rfind('/')?.max(1)].to_owned(),
        };
        Some((machine, folder))
    }

    pub fn run_code(&mut self, ctx: &Context, language: Language, code: Code) {
        self.run_all(ctx, language, vec![code]);
    }

    /// Get a session, unless there is one. If nobody knows which program to use, the user decides first, and gets
    /// the code back afterwards.
    fn prepare(&mut self, ctx: &Context, language: Language, codes: Vec<Code>) -> Option<Vec<Code>> {
        if self.session(language).is_none() {
            let Some((machine, folder)) = self.place() else {
                self.tell(ctx, format!("Open a folder to run {} code", language.name()));
                return None;
            };
            let known = self.settings.program(language, &whole(&machine, &folder));
            let Some(program) = known.filter(|p| !machine.is_local() || session::usable(Path::new(p))) else {
                self.find_programs(ctx, language, codes);
                return None;
            };
            let mut session = Session::new(language, program, folder, self.settings.scripts());
            if let Machine::Ssh(remote) = machine {
                session.remote = Some(remote);
            }
            self.sessions.push(session);
        }
        Some(codes)
    }

    /// Start a program that only has to answer questions, such as R for a map.
    pub fn wake(&mut self, ctx: &Context, language: Language) {
        if self.prepare(ctx, language, Vec::new()).is_none() {
            return;
        }
        // The keys of integrations stay on this computer.
        let folder = self.session(language).filter(|s| s.remote.is_none()).map(|s| s.folder.clone());
        let given = folder.map_or(Vec::new(), |folder| self.given_to(&folder));
        let Some(session) = self.session(language).filter(|s| !s.is_open()) else { return };
        session.given = given;
        let later = ctx.clone();
        if let Err(why) = session.open(move || later.request_repaint()) {
            self.fail(ctx, why);
        }
    }

    /// Run pieces of code one after the other.
    fn run_all(&mut self, ctx: &Context, language: Language, codes: Vec<Code>) {
        let Some(codes) = self.prepare(ctx, language, codes) else { return };
        self.results.shown = true;
        self.results.terminal = None;
        self.results.language = Some(language);
        let columns = self.results.columns;
        // The keys of integrations stay on this computer.
        let folder = self.session(language).filter(|s| s.remote.is_none()).map(|s| s.folder.clone());
        for code in codes {
            let held = match &folder {
                Some(folder) => self.hold(ctx, folder, language, code),
                None => Some(code),
            };
            let Some(code) = held else { continue };
            let given = folder.as_ref().map_or(Vec::new(), |folder| self.given_to(folder));
            let marks = self.sessions.iter().find(|s| s.language == language).map(|s| self.marks_for(s));
            if let Some(session) = self.session(language) {
                session.mark(marks.unwrap_or_default());
                session.given = given;
                if columns > 0 {
                    session.columns = columns;
                }
                let ctx = ctx.clone();
                session.run(code, move || ctx.request_repaint());
            }
        }
    }

    /// Show a picture over the whole window.
    pub fn enlarge(&mut self, ctx: &Context, image: ColorImage) {
        let image = Arc::new(image);
        self.results.enlarged = Some((image.clone(), crate::theme::texture(ctx, "picture", image)));
    }

    // ---- Choosing a program

    /// Look for installed versions, then let the user choose.
    pub fn find_programs(&mut self, ctx: &Context, language: Language, code: Vec<Code>) {
        let Some((machine, folder)) = self.place() else {
            return self.tell(ctx, format!("Open a folder to run {} code", language.name()));
        };
        // Tests that waited for an answer to an earlier question must not start with this one.
        self.checks.wanted = None;
        let current = self.session(language).map(|s| s.program.clone());
        self.job(ctx, move || {
            let host = machine.host().map(str::to_owned);
            let mut programs = match machine {
                Machine::Local => session::find(language, &folder),
                // If that does not work, its path can still be typed.
                machine => session::find_there(language, &machine, &folder).unwrap_or_default(),
            };
            let chosen = current.map_or(0, |current| {
                programs.iter().position(|p| *p == current).unwrap_or_else(|| {
                    programs.insert(0, current);
                    0
                })
            });
            Event::Found(Starting { language, programs, chosen, host, typed: String::new(), code })
        });
    }

    pub fn offer(&mut self, starting: Starting) {
        match &mut self.dialog {
            // More code was run while the search was still on.
            Some(Dialog::Start(already)) if already.language == starting.language => already.code.extend(starting.code),
            // A report can have code in both languages. One question at a time.
            Some(Dialog::Start(_)) => self.results.next = Some(starting),
            _ => self.dialog = Some(Dialog::Start(starting)),
        }
    }

    /// Let the user point at a program that was not found.
    pub fn look_elsewhere(&mut self, starting: Starting) {
        self.pick = Some(Pick::Program(starting.language));
        self.starting = Some(starting);
    }

    pub fn finish_looking(&mut self, path: Option<String>) {
        let Some(mut starting) = self.starting.take() else { return };
        if let Some(path) = path {
            let path = session::settle(starting.language, &path);
            starting.programs.retain(|p| *p != path);
            starting.programs.insert(0, path);
            starting.chosen = 0;
        }
        self.dialog = Some(Dialog::Start(starting));
    }

    /// The user agreed to the program.
    pub fn start(&mut self, ctx: &Context, starting: Starting) {
        let typed = Some(starting.typed.trim().to_owned()).filter(|t| !t.is_empty());
        let (Some(program), Some((machine, folder))) = (typed.or_else(|| starting.programs.get(starting.chosen).cloned()), self.place()) else { return };
        // The folder may be another one by now.
        if machine.host() != starting.host.as_deref() {
            return;
        }
        self.settings.use_program(starting.language, &whole(&machine, &folder), &program);
        self.save_settings(ctx);
        if let Some(session) = self.session(starting.language).filter(|s| s.program != program) {
            session.restart();
            session.program = program;
            session.version.clear();
        }
        if starting.code.is_empty() {
            self.go_on_testing(ctx);
        }
        if self.map.is_some() && starting.language == Language::R {
            self.wake(ctx, Language::R);
        }
        for code in starting.code {
            self.run_code(ctx, starting.language, code);
        }
        if let Some(id) = self.active {
            self.activate(id);
        }
        if let Some(next) = self.results.next.take() {
            self.offer(next);
        } else if self.help.setting_up {
            self.offer_help(ctx);
        }
    }

    // ---- Stopping

    pub fn stop_code(&mut self) {
        self.drop_held();
        // What is on show first, then whatever else is running.
        let shown = self.results.language;
        let running = self.sessions.iter_mut().filter(|s| s.busy());
        if let Some(session) = running.min_by_key(|s| Some(s.language) != shown) {
            session.stop();
        }
    }

    /// End every session, because the folder they belong to is closed.
    pub fn end_sessions(&mut self) {
        self.drop_held();
        self.sessions.iter_mut().for_each(Session::restart);
        self.follow_runs();
        self.sessions.clear();
        self.tables.retain(|t| matches!(t.source, Source::File { .. }));
        if self.table().is_none() {
            self.table = None;
        }
        self.close_maps();
        self.results.language = None;
        self.results.enlarged = None;
    }
}

/// The path of a folder, together with the server that it is on.
fn whole(machine: &Machine, folder: &str) -> String {
    machine.host().map_or(folder.to_owned(), |host| format!("{host}:{folder}"))
}
