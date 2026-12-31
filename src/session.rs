//! Runs R and Python code in the programs installed on this computer.
//!
//! Each language gets one lasting session, so variables stay around between runs. A small script
//! from `assets/run` runs inside R or Python. It takes code on standard input and reports back
//! on standard output.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::time::Duration;
use std::{fs, thread};

use eframe::egui::{ColorImage, TextureHandle, Vec2};
use serde::{Deserialize, Serialize};

use crate::document::file_name;
use crate::machine::{Machine, hidden};
use crate::maps;
use crate::ssh::{Remote, quote};
use crate::table::{self, Told, Variable};

const MAX_RUNS: usize = 200;
const MAX_TEXT: usize = 60_000;
/// Pieces of output to keep for one run.
const MAX_PARTS: usize = 200;
/// Plots to keep in one session. Each takes several megabytes.
const MAX_PICTURES: usize = 30;
/// How much news to take in at once, so that chatty code cannot freeze the window.
const MAX_EVENTS: usize = 500;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Language {
    Python,
    R,
}

impl Language {
    pub fn of(extension: &str) -> Option<Self> {
        match extension {
            "py" | "pyw" => Some(Self::Python),
            "r" => Some(Self::R),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Python => "Python",
            Self::R => "R",
        }
    }

    /// What it means for the user when a session is over.
    fn fresh_start(self) -> String {
        format!("{} starts again with the next run, without your variables.", self.name())
    }

    /// The script that runs inside, and those that it loads to look at variables, to read maps and to pause code.
    fn scripts(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Python => &[
                ("chevron_session.py", include_str!("../assets/run/chevron_session.py")),
                ("chevron_tables.py", include_str!("../assets/run/chevron_tables.py")),
                ("chevron_debug.py", include_str!("../assets/run/chevron_debug.py")),
            ],
            Self::R => &[
                ("chevron_session.R", include_str!("../assets/run/chevron_session.R")),
                ("chevron_tables.R", include_str!("../assets/run/chevron_tables.R")),
                ("chevron_maps.R", include_str!("../assets/run/chevron_maps.R")),
                ("chevron_debug.R", include_str!("../assets/run/chevron_debug.R")),
            ],
        }
    }
}

/// How much of a file some code is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Part,
    File,
    /// All of it, and it pauses at breakpoints.
    Debug,
}

/// Code to run, and where it came from.
#[derive(Clone, PartialEq, Debug)]
pub struct Code {
    pub text: String,
    /// The path of the file it belongs to, which shows up in error messages.
    pub file: String,
    /// The line of the file on which it starts, counted from 0.
    pub line: usize,
    pub scope: Scope,
}

pub struct Run {
    id: u64,
    pub code: Code,
    pub output: Vec<Output>,
    pub state: State,
    /// It was asked for while other code was paused, and runs as if it stood there.
    inside: bool,
    /// The rest of a run that is further up.
    pub continued: bool,
    /// How far it was when the audit log heard about it last.
    pub told: State,
    /// R or Python got it. What waits behind code that fails never gets there.
    pub begun: bool,
    /// It ended because the whole session did.
    pub cut: bool,
    /// How much room it took when it was last drawn, and at which width and text size.
    pub drawn: Option<([f32; 2], Vec2)>,
}

impl Run {
    /// Parts of the same run have the same number.
    pub fn id(&self) -> u64 {
        self.id
    }

    fn add(&mut self, output: Output) {
        self.drawn = None;
        add(&mut self.output, output);
    }
}

/// A line to pause at, counted from 0.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Mark {
    pub path: String,
    pub line: usize,
    /// Code that has to be true, or nothing.
    pub condition: String,
}

/// Code that waits in the middle of something.
#[derive(Clone, PartialEq, Debug)]
pub struct Paused {
    pub why: Why,
    /// The functions that are underway, the one that it waits in first.
    pub frames: Vec<Place>,
    /// Whose variables are on show.
    pub chosen: usize,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Why {
    Breakpoint,
    Step,
    Error,
    /// The condition of a breakpoint could not be checked, for this reason.
    Unclear(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub path: String,
    /// Counted from 0.
    pub line: usize,
    /// Empty for what is not in a function.
    pub function: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Continue,
    Over,
    Into,
    Out,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Waiting,
    Running,
    Done,
}

pub enum Output {
    Text(String),
    /// Messages and warnings, from the code or from Chevron.
    Note(String),
    Error(String),
    Picture(Picture),
}

pub struct Picture {
    pub image: Arc<ColorImage>,
    /// The copy on the graphics card, made when it is first shown.
    pub texture: Option<TextureHandle>,
}

pub struct Session {
    pub language: Language,
    pub program: String,
    /// The folder the code runs in.
    pub folder: String,
    /// The server that the folder and the program are on.
    pub remote: Option<Arc<Remote>>,
    /// Empty until it has started for the first time.
    pub version: String,
    pub runs: Vec<Run>,
    /// How many characters fit on a line, for tables that adapt to it.
    pub columns: usize,
    /// What scripts find in their environment, from the next run on.
    pub given: Vec<(String, String)>,
    /// Where to put the script that runs inside.
    scripts: PathBuf,
    link: Option<Link>,
    next_id: u64,
    /// It was asked to stop, but has not done so yet.
    pub stopping: bool,
    pub paused: Option<Paused>,
    /// How often it has paused.
    pub pauses: u64,
    /// Where to pause.
    marks: Vec<Mark>,
    /// What there was after the last run.
    pub variables: Vec<Variable>,
    /// Goes up whenever that may be different.
    pub looked: u64,
    /// Answers about tables, for whoever asked.
    pub told: Vec<Told>,
    /// The same about maps.
    pub mapped: Vec<maps::Told>,
}

impl Session {
    pub fn new(language: Language, program: String, folder: String, scripts: PathBuf) -> Self {
        Self {
            language,
            program,
            folder,
            remote: None,
            version: String::new(),
            runs: Vec::new(),
            columns: 100,
            given: Vec::new(),
            scripts,
            link: None,
            next_id: 1,
            stopping: false,
            paused: None,
            pauses: 0,
            marks: Vec::new(),
            variables: Vec::new(),
            looked: 0,
            told: Vec::new(),
            mapped: Vec::new(),
        }
    }

    /// The server it runs on.
    pub fn host(&self) -> Option<&str> {
        self.remote.as_ref().map(|r| r.target.as_str())
    }

    pub fn busy(&self) -> bool {
        self.runs.iter().any(|r| r.state != State::Done)
    }

    /// Whether it is paused and nothing else runs in the meantime.
    pub fn waits(&self) -> bool {
        self.paused.is_some() && !self.stopping && !self.runs.iter().any(|r| r.inside && r.state != State::Done)
    }

    /// Whether code is at work right now.
    pub fn works(&self) -> bool {
        self.busy() && !self.waits()
    }

    /// Run code after everything that is still waiting. `wake` is called when there is news.
    pub fn run(&mut self, code: Code, wake: impl Fn() + Send + Clone + 'static) {
        let inside = self.paused.is_some() && code.scope == Scope::Part;
        self.runs.push(Run { id: self.next_id, code, output: Vec::new(), state: State::Waiting, inside, continued: false, told: State::Waiting, begun: false, cut: false, drawn: None });
        self.next_id += 1;
        let extra = self.runs.len().saturating_sub(MAX_RUNS);
        let settled = self.runs.iter().take_while(|r| r.state == State::Done).count();
        self.runs.drain(..extra.min(settled));
        if self.link.is_none() {
            match self.start(wake) {
                Ok(link) => self.link = Some(link),
                Err(e) => self.end(Output::Error(e)),
            }
        }
        self.send_marks();
        self.advance();
    }

    /// Have the program ready, without running anything. It is only there to answer questions then.
    pub fn open(&mut self, wake: impl Fn() + Send + Clone + 'static) -> Result<(), String> {
        if self.link.is_none() {
            self.link = Some(self.start(wake)?);
            self.look("names", "", "");
        }
        Ok(())
    }

    fn start(&self, wake: impl Fn() + Send + Clone + 'static) -> Result<Link, String> {
        if let Some(remote) = &self.remote {
            return self.start_there(remote, wake);
        }
        let scripts = self.language.scripts();
        let script = self.scripts.join(scripts[0].0);
        let problem = |e| format!("{} could not be started: {e}", self.language.name());
        for (name, contents) in scripts {
            let path = self.scripts.join(name);
            if fs::read_to_string(&path).ok().as_deref() != Some(contents) {
                fs::create_dir_all(&self.scripts).and_then(|()| fs::write(&path, contents)).map_err(problem)?;
            }
        }
        let mut command = Command::new(&self.program);
        match self.language {
            Language::Python => command.arg("-u").arg(&script),
            Language::R => {
                let file = format!("--file={}", script.display());
                command.args(["--no-echo", "--no-restore", "--no-save", &file])
            }
        };
        command.envs(self.given.iter().map(|(name, value)| (name, value)));
        command.current_dir(&self.folder);
        let mut link = connect(command, b"", Machine::Local, wake).map_err(problem)?;
        link.given.clone_from(&self.given);
        Ok(link)
    }

    /// Start it on a server. The scripts go there first, over the same connection.
    fn start_there(&self, remote: &Arc<Remote>, wake: impl Fn() + Send + Clone + 'static) -> Result<Link, String> {
        // `head` takes exactly as much as it is told, and leaves the rest of the input for the program. The one on a
        // Mac reads ahead, so `dd` does it there, letter by letter.
        let mut steps = String::from(
            r#"umask 077; d="${XDG_CACHE_HOME:-$HOME/.cache}/chevron/run"; mkdir -p "$d" || exit 1; part() { if [ "$(uname)" = Darwin ]; then dd bs=1 count="$1" 2>/dev/null; else head -c "$1"; fi; }; take() { part "$1" > "$d/$2.$$" && mv -f "$d/$2.$$" "$d/$2"; }; "#,
        );
        let mut first = Vec::new();
        for (name, contents) in self.language.scripts() {
            steps += &format!("take {} {name} && ", contents.len());
            first.extend_from_slice(contents.as_bytes());
        }
        let name = self.language.scripts()[0].0;
        let words = match self.language {
            Language::Python => format!(r#"-u "$d/{name}""#),
            Language::R => format!(r#"--no-echo --no-restore --no-save --file="$d/{name}""#),
        };
        // If the connection goes, whatever still runs has to go as well. R only looks at its input between two runs.
        steps += &format!(
            "cd {} || exit 1; {{ cat; exec >&-; sleep 5; kill -HUP 0; }} | {{ {} {words}; kill -HUP 0; }}",
            quote(&self.folder),
            quote(&self.program)
        );
        let command = remote.start(&format!("exec sh -lc {}", quote(&steps)));
        connect(command, &first, Machine::Ssh(remote.clone()), wake).map_err(|e| format!("{} could not be started on {}: {e}", self.language.name(), remote.target))
    }

    /// Say where to pause. Code that is running already gets to know it, too.
    pub fn mark(&mut self, marks: Vec<Mark>) {
        if self.marks != marks {
            self.marks = marks;
            self.send_marks();
        }
    }

    fn send_marks(&mut self) {
        let Some(link) = self.link.as_mut().filter(|l| l.marks != self.marks) else { return };
        let line = |m: &Mark| format!("{}\t{}\t{}", m.line + 1, m.condition.replace(['\n', '\r', '\t'], " "), m.path);
        let text = self.marks.iter().map(line).collect::<Vec<_>>().join("\n");
        _ = link.requests.send(format!("0\tmarks\t\t{}\t{}\n", self.columns, escape(&text)));
        link.marks.clone_from(&self.marks);
    }

    /// Let paused code go on.
    pub fn go(&mut self, step: Step) {
        let Some(link) = self.link.as_ref().filter(|_| self.waits()) else { return };
        let how = match step {
            Step::Continue => "on",
            Step::Over => "over",
            Step::Into => "into",
            Step::Out => "out",
        };
        _ = link.requests.send(format!("0\tgo\t\t{}\t{how}\n", self.columns));
        self.paused = None;
        // What it prints from now on comes after whatever was looked at in the meantime.
        if let Some(at) = self.runs.iter().position(|r| r.state == State::Running)
            && self.runs[at + 1..].iter().any(|r| r.state == State::Done)
        {
            let old = &mut self.runs[at];
            (old.state, old.drawn) = (State::Done, None);
            let rest = Run { id: old.id, code: old.code.clone(), output: Vec::new(), state: State::Running, inside: false, continued: true, told: old.told, begun: true, cut: false, drawn: None };
            let end = self.runs.iter().rposition(|r| r.state == State::Done).map_or(at, |i| i) + 1;
            self.runs.insert(end, rest);
        }
    }

    /// Look at the variables of another function that is underway.
    pub fn choose(&mut self, frame: usize) {
        if !self.waits() {
            return;
        }
        let (Some(paused), Some(link)) = (&mut self.paused, &self.link) else { return };
        paused.chosen = frame.min(paused.frames.len().saturating_sub(1));
        _ = link.requests.send(format!("0\tframe\t\t{}\t{}\n", self.columns, paused.chosen));
        self.look("names", "", "");
    }

    /// Hand over the next piece of code, unless one is still running. While code is paused, only what was asked
    /// for since then can run.
    fn advance(&mut self) {
        let inside = self.paused.is_some();
        let Some(link) = &mut self.link else { return };
        link.busy = self.runs.iter().any(|r| r.state == State::Running);
        if self.runs.iter().any(|r| r.state == State::Running && r.inside == inside) {
            return;
        }
        if let Some(run) = self.runs.iter_mut().find(|r| r.state == State::Waiting && r.inside == inside) {
            (run.state, run.begun) = (State::Running, true);
            link.busy = true;
            if link.given != self.given {
                let news = escape(&changes(&link.given, &self.given, |name| std::env::var(name).ok()));
                let _ = link.requests.send(format!("0\tgiven\t\t{}\t{news}\n", self.columns));
                link.given.clone_from(&self.given);
            }
            let kind = match run.code.scope {
                Scope::Part => "part",
                Scope::File => "file",
                Scope::Debug => "debug",
            };
            // Empty lines in front make the line numbers in error messages match the file.
            let code = "\n".repeat(run.code.line) + &run.code.text;
            // Python needs to know where the file is. R only mentions it, unless it has to find breakpoints.
            let file = if self.language == Language::R && run.code.scope != Scope::Debug { file_name(&run.code.file) } else { &run.code.file };
            let _ = link.requests.send(format!("{}\t{kind}\t{}\t{}\t{}\n", run.id, escape(file), self.columns, escape(&code)));
        }
    }

    pub fn is_open(&self) -> bool {
        self.link.is_some()
    }

    /// Ask for something about the variables. It waits until the code before it is done. Nothing is changed by it.
    pub fn look(&self, kind: &str, name: &str, asked: &str) {
        if let Some(link) = &self.link {
            _ = link.requests.send(format!("0\t{kind}\t{}\t{}\t{}\n", escape(name), self.columns, escape(asked)));
        }
    }

    /// Take in what happened since the last time. Returns whether there may be more.
    pub fn poll(&mut self) -> bool {
        let Some(link) = &self.link else { return false };
        let news: Vec<Event> = link.events.try_iter().take(MAX_EVENTS).collect();
        let more = news.len() == MAX_EVENTS;
        for event in news {
            match event {
                Event::Ready(version) => self.version = version,
                Event::Variables(variables) => {
                    self.variables = variables;
                    self.looked += 1;
                }
                Event::Told(told) => self.told.push(told),
                Event::Mapped(told) => self.mapped.push(told),
                Event::Ended => {
                    let name = self.language.name();
                    self.link = None;
                    self.variables.clear();
                    self.stopping = false;
                    self.paused = None;
                    if self.busy() {
                        self.end(Output::Error(gone(name)));
                    } else if let Some(run) = self.runs.last_mut() {
                        run.add(Output::Note(format!("{name} has ended. {}", self.language.fresh_start())));
                    }
                }
                Event::Paused(paused) => {
                    self.paused = Some(paused);
                    self.pauses += 1;
                    self.look("names", "", "");
                }
                Event::Done(id) => {
                    let mut failed = false;
                    let mut inside = false;
                    // One that went on after a pause has several parts. The last one counts.
                    if let Some(run) = self.runs.iter_mut().rfind(|r| r.id == id) {
                        run.state = State::Done;
                        failed = run.output.iter().any(|o| matches!(o, Output::Error(_)));
                        inside = run.inside;
                    }
                    self.stopping = false;
                    if !inside {
                        self.paused = None;
                    }
                    if failed {
                        self.skip_waiting(inside);
                    }
                    self.advance();
                    if !self.works() {
                        self.look("names", "", "");
                    }
                }
                Event::Output(output) => {
                    // Something may still arrive after the code that caused it is done.
                    let at = self.runs.iter().rposition(|r| r.state == State::Running).or(self.runs.iter().rposition(|r| r.state == State::Done));
                    let picture = matches!(output, Output::Picture(_));
                    if let Some(run) = at.map(|i| &mut self.runs[i]) {
                        run.add(output);
                    }
                    if picture {
                        self.drop_old_pictures();
                    }
                }
            }
        }
        more
    }

    fn drop_old_pictures(&mut self) {
        let is_picture = |o: &Output| matches!(o, Output::Picture(_));
        let count: usize = self.runs.iter().map(|r| r.output.iter().filter(|o| is_picture(o)).count()).sum();
        if count > MAX_PICTURES
            && let Some(run) = self.runs.iter_mut().find(|r| r.output.iter().any(is_picture))
            && let Some(old) = run.output.iter_mut().find(|o| is_picture(o))
        {
            *old = Output::Note("An earlier plot was here.\n".into());
            run.drawn = None;
        }
    }

    fn skip_waiting(&mut self, inside: bool) {
        for run in self.runs.iter_mut().filter(|r| r.state == State::Waiting && (r.inside || !inside)) {
            run.state = State::Done;
            run.add(Output::Note("Skipped, because the code before it did not finish.".into()));
        }
    }

    /// Nothing is running any more, for the reason given.
    fn end(&mut self, reason: Output) {
        self.paused = None;
        // What was asked for at a pause ends together with the code around it.
        let current = self.runs.iter().rposition(|r| r.state == State::Running);
        if let Some(run) = current.or(self.runs.iter().position(|r| r.state == State::Waiting)).map(|i| &mut self.runs[i]) {
            run.add(reason);
            (run.state, run.cut) = (State::Done, true);
        }
        for run in self.runs.iter_mut().filter(|r| r.state == State::Running) {
            (run.state, run.cut, run.drawn) = (State::Done, true, None);
        }
        self.skip_waiting(false);
    }

    /// Ask the code to stop. R on Windows cannot be interrupted from outside, and code may not
    /// listen, so then the whole session ends. Code that is paused does listen.
    pub fn stop(&mut self) {
        if !self.busy() {
            return;
        }
        match &self.link {
            Some(link) if self.can_stop() => {
                let _ = link.requests.send("stop\n".into());
                self.stopping = true;
            }
            _ => self.restart(),
        }
    }

    /// Whether the code can stop without ending the session.
    pub fn can_stop(&self) -> bool {
        !self.stopping && (self.language == Language::Python || self.waits())
    }

    /// End the session. The next run starts a new one.
    pub fn restart(&mut self) {
        let running = self.link.take().is_some();
        self.variables.clear();
        self.stopping = false;
        if self.busy() {
            self.end(Output::Note(format!("Stopped. {}", self.language.fresh_start())));
        } else if let Some(run) = self.runs.last_mut().filter(|_| running) {
            run.add(Output::Note(self.language.fresh_start()));
        }
    }

    /// Connect to something other than a real program.
    #[cfg(any(test, feature = "shot"))]
    pub fn pretend(language: Language, folder: String, input: impl Write + Send + 'static, output: impl Read + Send + 'static, wake: impl Fn() + Send + Clone + 'static) -> Self {
        let mut session = Self::new(language, "pretend".into(), folder, PathBuf::new());
        session.link = Some(Link::new(input, output, std::io::empty(), None, Machine::Local, wake));
        session
    }
}

// ---- Talking to the program

enum Event {
    Ready(String),
    Output(Output),
    Done(u64),
    Variables(Vec<Variable>),
    Told(Told),
    Mapped(maps::Told),
    Paused(Paused),
    Ended,
}

/// What is different in the environment: a line for each variable, with a name only for one that has to go.
/// `own` tells what a variable was before somebody was given something else.
fn changes(before: &[(String, String)], after: &[(String, String)], own: impl Fn(&str) -> Option<String>) -> String {
    let line = |name: &str, value: Option<&str>| value.map_or(name.to_owned(), |v| format!("{name}={}", escape(v)));
    let gone = before.iter().filter(|b| !after.iter().any(|a| a.0 == b.0)).map(|b| line(&b.0, own(&b.0).as_deref()));
    gone.chain(after.iter().filter(|a| !before.contains(a)).map(|a| line(&a.0, Some(&a.1)))).collect::<Vec<_>>().join("\n")
}

struct Link {
    requests: Sender<String>,
    events: Receiver<Event>,
    /// The environment that it knows about.
    given: Vec<(String, String)>,
    /// The breakpoints that it knows about.
    marks: Vec<Mark>,
    child: Option<Child>,
    busy: bool,
}

/// Start the program. It gets `first` before anything else.
fn connect(mut command: Command, first: &[u8], machine: Machine, wake: impl Fn() + Send + Clone + 'static) -> std::io::Result<Link> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = hidden(&mut command).spawn()?;
    let input = Begins { first: first.to_vec(), then: child.stdin.take().expect("stdin is piped") };
    let output = child.stdout.take().expect("stdout is piped");
    let errors = child.stderr.take().expect("stderr is piped");
    Ok(Link::new(input, output, errors, Some(child), machine, wake))
}

/// Something that is written before the rest, once anything is written at all. That may take a while, so the window
/// does not wait for it.
struct Begins<W> {
    first: Vec<u8>,
    then: W,
}

impl<W: Write> Write for Begins<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let first = std::mem::take(&mut self.first);
        self.then.write_all(&first)?;
        self.then.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.then.flush()
    }
}

impl Link {
    fn new(
        mut input: impl Write + Send + 'static,
        output: impl Read + Send + 'static,
        errors: impl Read + Send + 'static,
        child: Option<Child>,
        machine: Machine,
        wake: impl Fn() + Send + Clone + 'static,
    ) -> Self {
        let (requests, queue) = channel::<String>();
        // On its own thread, because the program does not read while it is busy.
        thread::spawn(move || {
            while let Ok(request) = queue.recv() {
                if input.write_all(request.as_bytes()).and_then(|()| input.flush()).is_err() {
                    break;
                }
            }
        });
        // With room for little, code that prints without end has to wait for the window.
        let (news, events) = sync_channel(256);
        let (other, other_wake) = (news.clone(), wake.clone());
        // Messages come this way as well when the code keeps what is printed for itself.
        let mut parser = Parser { machine: machine.clone(), notes: true, kept: Vec::new(), in_message: false };
        thread::spawn(move || follow(errors, other, other_wake, move |bytes, emit| parser.feed(bytes, emit)));
        thread::spawn(move || {
            let mut parser = Parser { machine, notes: false, kept: Vec::new(), in_message: false };
            follow(output, news.clone(), wake.clone(), move |bytes, emit| parser.feed(bytes, emit));
            let _ = news.send(Event::Ended);
            wake();
        });
        Self { requests, events, given: Vec::new(), marks: Vec::new(), child, busy: false }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        if self.busy {
            let _ = child.kill();
        }
        // An idle program notices that its input is closed, and tidies up before it ends.
        thread::spawn(move || {
            for _ in 0..50 {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

fn follow(mut from: impl Read, to: SyncSender<Event>, wake: impl Fn(), mut read: impl FnMut(&[u8], &mut dyn FnMut(Event))) {
    let mut buffer = [0; 16 * 1024];
    while let Ok(n @ 1..) = from.read(&mut buffer) {
        let mut open = true;
        read(&buffer[..n], &mut |event| {
            open &= match to.try_send(event) {
                Err(TrySendError::Full(event)) => {
                    // Someone has to come and make room.
                    wake();
                    to.send(event).is_ok()
                }
                sent => sent.is_ok(),
            }
        });
        if !open {
            break;
        }
        wake();
    }
}

/// Tells messages from the script apart from what the code prints by itself.
struct Parser {
    /// Where the program runs, and leaves its plots.
    machine: Machine,
    /// Everything else is a note, and not what the code printed.
    notes: bool,
    kept: Vec<u8>,
    in_message: bool,
}

const MARK: u8 = 0x1e;

impl Parser {
    fn feed(&mut self, bytes: &[u8], emit: &mut dyn FnMut(Event)) {
        self.kept.extend_from_slice(bytes);
        loop {
            if self.in_message {
                let Some(end) = self.kept.iter().position(|b| *b == b'\n') else { return };
                let line: Vec<u8> = self.kept.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line);
                self.in_message = false;
                if let Some(event) = message(line.trim_end_matches(['\r', '\n']), &self.machine) {
                    emit(event);
                }
                continue;
            }
            let mark = self.kept.iter().position(|b| *b == MARK);
            let end = mark.unwrap_or_else(|| match std::str::from_utf8(&self.kept) {
                // The rest of the last character has not arrived yet.
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                _ => self.kept.len(),
            });
            if end > 0 {
                let text: Vec<u8> = self.kept.drain(..end).collect();
                let text = String::from_utf8_lossy(&text).into_owned();
                emit(Event::Output(if self.notes { Output::Note(text) } else { Output::Text(text) }));
            }
            if mark.is_none() {
                return;
            }
            self.kept.remove(0);
            self.in_message = true;
        }
    }
}

/// What a run says if its program went away.
pub fn gone(language: &str) -> String {
    format!("{language} ended before the code was done.")
}

/// What a run says if the user stopped it. The programs in `assets/run` send this word.
pub const STOPPED: &str = "Stopped";

fn message(line: &str, machine: &Machine) -> Option<Event> {
    let (kind, text) = line.split_once(' ').unwrap_or((line, ""));
    let text = unescape(text);
    Some(match kind {
        "ready" => Event::Ready(text),
        "done" => Event::Done(text.parse().ok()?),
        "out" => Event::Output(Output::Text(text)),
        "note" => Event::Output(Output::Note(text)),
        "error" => Event::Output(Output::Error(text)),
        "names" => Event::Variables(table::variables(&text, unescape)),
        "paused" => Event::Paused(paused(&text)?),
        "table" | "about" | "nothing" => Event::Told(table::told(kind, &text, unescape)?),
        "map" | "values" | "place" | "mapless" => Event::Mapped(maps::told(kind, &text, unescape, |path| fetch(path, "chevron-map-", machine))?),
        "image" => Event::Output(match fetch(&text, "chevron-plot-", machine).and_then(|b| decode(&b).map_err(|e| e.to_string())) {
            Ok(image) => Output::Picture(Picture { image: Arc::new(image), texture: None }),
            Err(e) => Output::Error(format!("The plot could not be shown: {e}")),
        }),
        _ => return None,
    })
}

/// Read why and where code is paused: the reason, then a line for each function that is underway.
fn paused(text: &str) -> Option<Paused> {
    let mut lines = text.lines();
    let first = lines.next()?;
    let why = match first.split_once(' ').unwrap_or((first, "")) {
        ("step", _) => Why::Step,
        ("error", _) => Why::Error,
        ("unclear", reason) => Why::Unclear(reason.to_owned()),
        _ => Why::Breakpoint,
    };
    let frames: Vec<Place> = lines
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let line = fields.next()?.parse::<usize>().ok()?.saturating_sub(1);
            Some(Place { line, function: fields.next()?.to_owned(), path: fields.next()?.to_owned() })
        })
        .collect();
    (!frames.is_empty()).then_some(Paused { why, frames, chosen: 0 })
}

/// Read a plot or a map, then delete the temporary file it came in.
fn fetch(path: &str, begins: &str, machine: &Machine) -> Result<Vec<u8>, String> {
    if !file_name(path).starts_with(begins) {
        return Err("it is not one of Chevron's temporary files".into());
    }
    if machine.is_local() {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(path);
        Ok(bytes)
    } else {
        let bytes = machine.read(path)?.0;
        let _ = machine.run("/", &["rm", "-f", "--", path], b"");
        Ok(bytes)
    }
}

pub fn decode(bytes: &[u8]) -> Result<ColorImage, png::DecodingError> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or(png::DecodingError::LimitsExceeded)?];
    let info = reader.next_frame(&mut pixels)?;
    pixels.truncate(info.buffer_size());
    let mut rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => pixels.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        // Palettes have been turned into plain colours by now.
        _ => pixels.iter().flat_map(|p| [*p, *p, *p, 255]).collect(),
    };
    // Plots often have no background of their own. They are meant for white paper.
    for p in rgba.chunks_exact_mut(4) {
        let opacity = p[3] as u32;
        for part in &mut p[..3] {
            *part = ((*part as u32 * opacity + 255 * (255 - opacity) + 127) / 255) as u8;
        }
        p[3] = 255;
    }
    Ok(ColorImage::from_rgba_unmultiplied([info.width as usize, info.height as usize], &rgba))
}

pub fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}

pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some(other) => other,
                None => break,
            },
            c => c,
        });
    }
    out
}

/// Add to what is there already, joining text of the same kind.
fn add(output: &mut Vec<Output>, new: Output) {
    match (output.last_mut(), new) {
        (Some(Output::Text(old)), Output::Text(new)) | (Some(Output::Note(old)), Output::Note(new)) => print(old, &new),
        (_, Output::Text(new)) => {
            let mut text = String::new();
            print(&mut text, &new);
            output.push(Output::Text(text));
        }
        (_, Output::Note(new)) => {
            let mut text = String::new();
            print(&mut text, &new);
            output.push(Output::Note(text));
        }
        (_, new) => output.push(new),
    }
    if output.len() > MAX_PARTS {
        output.drain(..MAX_PARTS / 4);
        output.insert(0, Output::Note(LEFT_OUT.into()));
    }
}

const LEFT_OUT: &str = "… earlier output is left out\n";

/// Add text the way a terminal would: progress bars go back to the start of the line and
/// write over it, and colour codes are left out.
fn print(to: &mut String, new: &str) {
    let mut chars = new.chars().peekable();
    while let Some(c) = chars.next() {
        // A return at the very end is kept, as it only matters once something follows it.
        if to.ends_with('\r') {
            to.pop();
            if c != '\n' {
                to.truncate(to.rfind('\n').map_or(0, |i| i + 1));
            }
        }
        match c {
            '\u{1b}' if chars.peek() == Some(&'[') => {
                chars.next();
                while chars.next().is_some_and(|c| !c.is_ascii_alphabetic()) {}
            }
            c => to.push(c),
        }
    }
    if to.len() > MAX_TEXT {
        let mut from = to.len() - MAX_TEXT * 3 / 4;
        while !to.is_char_boundary(from) {
            from += 1;
        }
        let from = to[from..].find('\n').map_or(from, |i| from + i + 1);
        *to = format!("{LEFT_OUT}{}", &to[from..]);
    }
}

// ---- Finding the programs

/// The installed versions of R or Python, the most fitting one first. Nothing is started.
pub fn find(language: Language, folder: &str) -> Vec<String> {
    let mut found = match language {
        Language::Python => pythons(folder),
        Language::R => rs(),
    };
    found.retain(|p| usable(p));
    let mut out: Vec<String> = Vec::new();
    for path in found {
        let path = path.to_string_lossy().into_owned();
        let same = |a: &String| if cfg!(windows) { a.eq_ignore_ascii_case(&path) } else { *a == path };
        if !out.iter().any(same) {
            out.push(path);
        }
    }
    out
}

/// The same on a server. Prints a line for each program that is there, in the words that `sh` understands.
const FIND: &str = concat!(
    r#"a() { [ -f "$1" ] && [ -x "$1" ] && printf "found %s\n" "$1"; }; w() { case $(command -v "$1") in /*) a "$(command -v "$1")";; esac; }; "#,
    r#"if [ "$1" = R ]; then [ -z "$R_HOME" ] || a "$R_HOME/bin/R"; w R; for p in /opt/R/*/bin/R /usr/local/bin/R /usr/bin/R; do a "$p"; done; else "#,
    r#"for p in .venv venv env; do a "$PWD/$p/bin/python"; done; for p in "$VIRTUAL_ENV" "$CONDA_PREFIX"; do [ -z "$p" ] || a "$p/bin/python"; done; w python3; w python; "#,
    r#"for p in /opt/python/*/bin/python3 "$HOME"/miniforge3/bin/python "$HOME"/miniconda3/bin/python "$HOME"/anaconda3/bin/python /opt/conda/bin/python /usr/local/bin/python3 /usr/bin/python3; do a "$p"; done; fi; true"#,
);

pub fn find_there(language: Language, machine: &Machine, folder: &str) -> Result<Vec<String>, String> {
    let printed = machine.run(folder, &["sh", "-lc", FIND, "sh", language.name()], b"")?;
    let mut out: Vec<String> = Vec::new();
    for path in String::from_utf8_lossy(&printed).lines().filter_map(|l| l.strip_prefix("found ")) {
        if !out.iter().any(|p| p == path) {
            out.push(path.to_owned());
        }
    }
    Ok(out)
}

pub fn usable(path: &Path) -> bool {
    // Windows puts empty links to its store in place of Python.
    path.is_absolute() && fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// The program that can hold a session, for whichever one of the R family was picked.
pub fn settle(language: Language, path: &str) -> String {
    settle_among(language, path, Path::is_file)
}

fn settle_among(language: Language, path: &str, exists: impl Fn(&Path) -> bool) -> String {
    let given = Path::new(path);
    let name = given.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if language == Language::R
        && matches!(name.as_str(), "r.exe" | "rscript.exe" | "rgui.exe" | "rterm.exe")
        && let Some(folder) = given.parent()
    {
        let real = [folder.join("Rterm.exe"), folder.join("x64").join("Rterm.exe")];
        if let Some(real) = real.iter().find(|p| exists(p)) {
            return real.to_string_lossy().into_owned();
        }
    }
    path.to_owned()
}

pub fn on_path(names: &[&str]) -> Vec<PathBuf> {
    let folders = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&folders).flat_map(|f| names.iter().map(move |n| f.join(n))).collect()
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn pythons(folder: &str) -> Vec<PathBuf> {
    let environment = |root: PathBuf| if cfg!(windows) { root.join("Scripts").join("python.exe") } else { root.join("bin").join("python") };
    let folder = Path::new(folder);
    // An environment inside the folder is there for the code in it.
    let mut out: Vec<_> = [".venv", "venv", "env"].iter().map(|n| environment(folder.join(n))).collect();
    out.extend(var("VIRTUAL_ENV").map(environment));
    let conda = |root: PathBuf| if cfg!(windows) { root.join("python.exe") } else { root.join("bin").join("python") };
    out.extend(var("CONDA_PREFIX").map(conda));
    #[cfg(windows)]
    {
        out.extend(registered("Software\\Python", 2).into_iter().map(|p| p.join("python.exe")));
        out.extend(on_path(&["python.exe"]));
        for home in ["LOCALAPPDATA", "USERPROFILE", "ProgramData"].iter().filter_map(|v| var(v)) {
            out.extend(["miniforge3", "miniconda3", "anaconda3"].map(|n| conda(home.join(n))));
        }
    }
    #[cfg(not(windows))]
    out.extend(on_path(&["python3", "python"]));
    out
}

fn rs() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut homes = registered("Software\\R-core\\R64", 1);
        homes.extend(registered("Software\\R-core\\R", 1));
        homes.extend(var("R_HOME"));
        let near_path = on_path(&["R.exe"]).into_iter().filter(|p| p.is_file()).map(|p| PathBuf::from(settle(Language::R, &p.to_string_lossy())));
        homes.into_iter().map(|h| h.join("bin").join("x64").join("Rterm.exe")).chain(near_path).collect()
    }
    #[cfg(not(windows))]
    {
        let mut out: Vec<_> = var("R_HOME").map(|h| h.join("bin").join("R")).into_iter().collect();
        out.extend(on_path(&["R"]));
        out
    }
}

/// Install folders written down in the Windows registry, `depth` levels below a key.
#[cfg(windows)]
fn registered(root: &str, depth: usize) -> Vec<PathBuf> {
    use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};
    fn visit(key: &Key, depth: usize, out: &mut Vec<PathBuf>) {
        let given = key.get_string("InstallPath").or_else(|_| key.open("InstallPath")?.get_string(""));
        out.extend(given.map(PathBuf::from));
        if depth > 0 {
            // Newer versions sort last.
            let mut names: Vec<String> = key.keys().into_iter().flatten().collect();
            names.sort();
            for name in names.iter().rev() {
                if let Ok(key) = key.open(name) {
                    visit(&key, depth - 1, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    for hive in [CURRENT_USER, LOCAL_MACHINE] {
        if let Ok(key) = hive.open(root) {
            visit(&key, depth, &mut out);
        }
    }
    out
}

/// A real R session, recorded with `assets/run/chevron_session.R` and played back.
#[cfg(any(test, feature = "shot"))]
pub mod recording {
    use super::*;
    use std::io::{BufRead, BufReader, pipe};

    /// The code that was recorded, one statement after the other, with the plot and its line as one.
    #[cfg(feature = "shot")]
    pub const FILE: &str = "assets/run/samples/analysis.R";

    /// Answers each request with the next part of the recording, whatever the code is.
    pub fn play(folder: String, wake: impl Fn() + Send + Clone + 'static) -> Session {
        let (requests, input) = pipe().expect("a pipe can be made");
        let (output, mut replies) = pipe().expect("a pipe can be made");
        thread::spawn(move || {
            let text = include_str!("../assets/run/samples/r-session.txt").replace("\r\n", "\n");
            let mut parts = text.split_inclusive("\u{1e}done ").peekable();
            let mut requests = BufReader::new(requests).lines();
            let mut start = String::new();
            if let Some((ready, rest)) = parts.next().and_then(|p| p.split_once('\n')) {
                let _ = replies.write_all(format!("{ready}\n").as_bytes());
                start = rest.to_owned();
            }
            // The table that the recorded code makes.
            let desk = crate::table::pretend::Desk::new(include_str!("../assets/run/samples/cars.csv"));
            while let Some(Ok(request)) = requests.next() {
                let fields: Vec<String> = request.split('\t').map(unescape).collect();
                let id = fields[0].clone();
                if matches!(fields[1].as_str(), "names" | "table" | "about" | "map" | "values" | "place") {
                    let (kind, text) = match fields[1].as_str() {
                        "names" => ("names", include_str!("../assets/run/samples/r-variables.txt").replace("\r\n", "\n") + maps::pretend::VARIABLES),
                        kind @ ("map" | "values" | "place") => maps::pretend::answer(kind, &fields[2], &fields[4]),
                        kind => desk.answer(kind, &fields[4]),
                    };
                    if replies.write_all(format!("\u{1e}{kind} {}\n", escape(text.trim_end())).as_bytes()).is_err() {
                        return;
                    }
                    continue;
                }
                let answer: String = start.lines().map(|line| play_line(line, &id) + "\n").collect();
                if replies.write_all(answer.as_bytes()).is_err() {
                    return;
                }
                let Some((_, next)) = parts.next().and_then(|p| p.split_once('\n')) else { return };
                start = next.to_owned();
            }
        });
        Session::pretend(Language::R, folder, input, output, wake)
    }

    fn play_line(line: &str, id: &str) -> String {
        if line.starts_with("\u{1e}done") {
            return format!("\u{1e}done {id}");
        }
        if line.starts_with("\u{1e}image") {
            // The recorded path is long gone.
            static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let file = std::env::temp_dir().join(format!("chevron-plot-{}-{n}.png", std::process::id()));
            fs::write(&file, include_bytes!("../assets/run/samples/plot.png")).expect("the temporary folder is writable");
            return format!("\u{1e}image {}", escape(&file.to_string_lossy()));
        }
        line.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;
    use std::io::{BufRead, BufReader, PipeWriter, pipe};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    fn code(text: &str) -> Code {
        Code { text: text.into(), file: "a.R".into(), line: 0, scope: Scope::Part }
    }

    fn wait(session: &mut Session, what: impl Fn(&Session) -> bool) {
        let start = Instant::now();
        while !what(session) {
            assert!(start.elapsed() < Duration::from_secs(20), "nothing happened");
            thread::sleep(Duration::from_millis(1));
            session.poll();
        }
    }

    fn texts(session: &Session) -> Vec<Vec<String>> {
        let text = |o: &Output| match o {
            Output::Text(t) => t.clone(),
            Output::Note(t) => format!("note: {t}"),
            Output::Error(t) => format!("error: {t}"),
            Output::Picture(p) => format!("picture {}x{}", p.image.width(), p.image.height()),
        };
        session.runs.iter().map(|r| r.output.iter().map(text).collect()).collect()
    }

    /// A program that does what the test says. Returns the requests it got, too.
    fn pretend(answer: impl Fn(&str, &mut PipeWriter) + Send + 'static) -> (Session, Arc<Mutex<Vec<String>>>) {
        let (requests, input) = pipe().unwrap();
        let (output, mut replies) = pipe().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        thread::spawn(move || {
            for request in BufReader::new(requests).lines().map_while(Result::ok) {
                log.lock().unwrap().push(request.clone());
                answer(&request, &mut replies);
            }
        });
        (Session::pretend(Language::Python, ".".into(), input, output, || {}), seen)
    }

    #[test]
    fn a_recorded_r_session_is_understood() {
        let mut session = recording::play(".".into(), || {});
        for _ in 0..8 {
            session.run(code("recorded"), || {});
            wait(&mut session, |s| !s.busy());
        }
        assert_eq!(session.version, "4.6.2");
        let output = texts(&session);
        assert!(output[0].is_empty());
        assert!(output[1][0].contains("Toyota Corolla 33.9 1.835   4\n") && !output[1][0].contains('\r'));
        assert_eq!(output[4], ["picture 1400x1000"]);
        assert!(output[5][0].starts_with("note: Warning in mean.default(cars$price): argument is not numeric"));
        assert_eq!(output[5][1], "[1] NA\n");
        assert_eq!(output[6], ["error: Error: no such column"]);
        assert!(output[7][0].starts_with("error: Error: prompt:1:10: unexpected '*'\n"));
    }

    #[test]
    fn code_waits_its_turn_and_is_skipped_after_an_error() {
        let (mut session, seen) = pretend(|request, replies| {
            let id = request.split('\t').next().unwrap();
            if request.contains("\tnames") {
                return write!(replies, "\u{1e}names \n").unwrap();
            }
            let end = if request.contains("bad") { "\u{1e}error it broke\n" } else { "fine\n" };
            write!(replies, "{end}\u{1e}done {id}\n").unwrap();
        });
        for text in ["a\tb\\n\nc", "bad", "never"] {
            session.run(Code { line: 2, ..code(text) }, || {});
        }
        wait(&mut session, |s| !s.busy());
        let expected = [vec!["fine\n"], vec!["error: it broke"], vec!["note: Skipped, because the code before it did not finish."]];
        assert_eq!(texts(&session), expected);
        assert_eq!(seen.lock().unwrap()[0], "1\tpart\ta.R\t100\t\\n\\na\\tb\\\\n\\nc");
        assert_eq!(seen.lock().unwrap().iter().filter(|r| r.contains("\tpart\t")).count(), 2, "skipped code never leaves the editor");
        session.run(code("again"), || {});
        wait(&mut session, |s| !s.busy());
        assert_eq!(texts(&session)[3], ["fine\n"], "the session goes on after an error");
    }

    #[test]
    fn a_session_hears_what_is_new_in_its_environment() {
        let own = |all: &[(&str, &str)]| all.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect::<Vec<_>>();
        let (before, after) = (own(&[("A", "1"), ("B", "2"), ("C", "3")]), own(&[("B", "2"), ("C", "a\nb\\"), ("D", "=")]));
        assert_eq!(changes(&before, &after, |_| None), "A\nC=a\\nb\\\\\nD==");
        assert_eq!(changes(&before, &[], |name| (name == "B").then(|| "as before".into())), "A\nB=as before\nC");
        let (mut session, seen) = pretend(|request, replies| {
            if !request.contains("given") {
                write!(replies, "\u{1e}done {}\n", request.split('\t').next().unwrap()).unwrap();
            }
        });
        for given in [own(&[]), own(&[("KEY", "x\ty")]), own(&[("KEY", "x\ty")]), own(&[])] {
            session.given = given;
            session.run(code("1"), || {});
            wait(&mut session, |s| !s.busy());
        }
        let seen = seen.lock().unwrap().iter().filter(|r| r.contains("given")).cloned().collect::<Vec<_>>();
        assert_eq!(seen, ["0\tgiven\t\t100\tKEY=x\\\\ty", "0\tgiven\t\t100\tKEY"]);
    }

    #[test]
    fn stopping_asks_first() {
        let (mut session, seen) = pretend(|request, replies| {
            if request == "stop" {
                write!(replies, "\u{1e}error Stopped\n\u{1e}done 1\n").unwrap();
            }
        });
        session.run(code("while True: pass"), || {});
        session.stop();
        wait(&mut session, |s| !s.busy());
        assert_eq!(texts(&session), [["error: Stopped"]]);
        let seen = seen.lock().unwrap();
        // Then the session asks which variables there are now, which may have arrived already.
        assert!(seen[0].starts_with("1\t") && seen[1] == "stop" && seen[2..].iter().all(|r| r.starts_with("0\tnames")), "{seen:?}");
    }

    #[test]
    fn a_program_that_ends_by_itself_is_reported() {
        let (requests, input) = pipe().unwrap();
        let (output, replies) = pipe().unwrap();
        thread::spawn(move || {
            let _ = BufReader::new(requests).lines().next();
            drop(replies);
        });
        let mut session = Session::pretend(Language::R, ".".into(), input, output, || {});
        session.run(code("q()"), || {});
        wait(&mut session, |s| !s.busy());
        assert_eq!(texts(&session), [["error: R ended before the code was done."]]);
        assert!(session.link.is_none());
    }

    #[test]
    fn a_missing_program_is_explained() {
        let dir = TempDir::new();
        let mut session = Session::new(Language::R, "no such program".into(), ".".into(), dir.0.clone());
        session.run(code("1"), || {});
        assert!(!session.busy());
        assert!(texts(&session)[0][0].starts_with("error: R could not be started: "));
    }

    #[test]
    fn messages_survive_being_cut_anywhere() {
        let stream = "é\u{1e}note a\\\\n\\nb\r\nplain 日本\n\u{1e}done 7\n";
        for size in 1..stream.len() {
            let mut parser = Parser { machine: Machine::Local, notes: false, kept: Vec::new(), in_message: false };
            let mut out = Vec::new();
            let mut done = 0;
            for chunk in stream.as_bytes().chunks(size) {
                parser.feed(chunk, &mut |event| match event {
                    Event::Output(o) => add(&mut out, o),
                    Event::Done(n) => done = n,
                    _ => panic!("unexpected"),
                });
            }
            assert!(matches!(&out[..], [Output::Text(a), Output::Note(b), Output::Text(c)] if a == "é" && b == "a\\n\nb" && c == "plain 日本\n"), "{size}");
            assert_eq!(done, 7);
        }
    }

    #[test]
    fn printing_works_like_a_terminal() {
        let mut text = String::new();
        for part in ["a\r\nb\r", "\n10%", "\r20%\r", "100%\n", "\u{1b}[31mred\u{1b}[0m"] {
            print(&mut text, part);
        }
        assert_eq!(text, "a\nb\n100%\nred");
        print(&mut text, &"0123456789é\n".repeat(20_000));
        assert!(text.len() < MAX_TEXT && text.starts_with("… earlier output is left out\n0123") && text.ends_with("9é\n"));
    }

    #[test]
    fn only_chevrons_own_pictures_are_read_and_deleted() {
        let dir = TempDir::new();
        let (own, other) = (dir.0.join("chevron-plot-1.png"), dir.0.join("holiday.png"));
        for file in [&own, &other] {
            fs::write(file, include_bytes!("../assets/run/samples/plot.png")).unwrap();
        }
        let image = decode(&fetch(&own.to_string_lossy(), "chevron-plot-", &Machine::Local).unwrap()).unwrap();
        assert_eq!([image.width(), image.height()], [1400, 1000]);
        assert_eq!(image.pixels()[0], eframe::egui::Color32::WHITE, "the paper is white");
        assert!(fetch(&other.to_string_lossy(), "chevron-plot-", &Machine::Local).is_err());
        assert!(!own.exists() && other.exists());
    }

    #[test]
    fn an_environment_in_the_folder_comes_first() {
        let place = if cfg!(windows) { ["Scripts", "python.exe"] } else { ["bin", "python"] };
        let expected = Path::new("project").join(".venv").join(place[0]).join(place[1]);
        assert_eq!(pythons("project")[0], expected);
        for language in [Language::Python, Language::R] {
            assert!(find(language, ".").iter().all(|p| usable(Path::new(p))), "links to the Windows store do not count");
        }
    }

    #[test]
    #[cfg(windows)]
    fn any_program_from_the_r_family_leads_to_the_right_one() {
        let real = r"C:\R\bin\x64\Rterm.exe";
        for given in [r"C:\R\bin\R.exe", r"C:\R\bin\Rscript.exe", r"C:\R\bin\x64\Rgui.exe", real] {
            assert_eq!(settle_among(Language::R, given, |p| p == Path::new(real)), real);
        }
        assert_eq!(settle_among(Language::Python, "python.exe", |_| true), "python.exe");
    }

    #[test]
    fn endless_output_does_not_fill_the_memory() {
        let (mut session, _) = pretend(|_, replies| {
            for i in 0..3000 {
                write!(replies, "{i}\n\u{1e}note n\n").unwrap();
            }
            write!(replies, "\u{1e}done 1\n").unwrap();
        });
        session.run(code("loop"), || {});
        wait(&mut session, |s| !s.busy());
        let output = &texts(&session)[0];
        assert!(output.len() <= MAX_PARTS && output[0].contains("left out") && output.contains(&"2999\n".into()));
        let image = Arc::new(ColorImage::filled([1, 1], eframe::egui::Color32::RED));
        for _ in 0..MAX_PICTURES + 5 {
            session.runs[0].add(Output::Picture(Picture { image: image.clone(), texture: None }));
            session.drop_old_pictures();
        }
        let left = texts(&session)[0].iter().filter(|t| t.starts_with("picture")).count();
        assert_eq!(left, MAX_PICTURES);
    }

    #[test]
    fn stopping_twice_ends_the_session() {
        let (mut session, _) = pretend(|_, _| {});
        session.run(code("while True: pass"), || {});
        session.stop();
        assert!(session.busy() && session.stopping);
        session.stop();
        assert!(!session.busy() && session.link.is_none());
        assert_eq!(texts(&session), [["note: Stopped. Python starts again with the next run, without your variables."]]);
    }

    // ---- With the real programs. These start R or Python, so they only run when asked for:
    // cargo test -- --ignored with_the_installed

    fn installed(language: Language) -> (Session, TempDir) {
        let dir = TempDir::new();
        let program = find(language, ".").into_iter().next().unwrap_or_else(|| panic!("{} is not installed", language.name()));
        println!("using {program}");
        (Session::new(language, program, dir.0.to_string_lossy().into_owned(), dir.0.join("run")), dir)
    }

    fn all(session: &mut Session, codes: &[&str]) -> Vec<Vec<String>> {
        for text in codes {
            session.run(code(text), || {});
            wait(session, |s| !s.works());
        }
        texts(session)
    }

    #[test]
    #[ignore = "starts the installed R"]
    fn with_the_installed_r() {
        let (mut session, dir) = installed(Language::R);
        let output = all(&mut session, &["x <- 'é 日本'\nx", "nchar(x)", "plot(1:3)", "stop('no')", "basename(getwd())", "Sys.sleep(0)"]);
        assert_eq!(output[..2], [["[1] \"é 日本\"\n"], ["[1] 4\n"]]);
        assert_eq!(output[2..4], [["picture 1400x1000"], ["error: Error: no"]]);
        assert!(output[4][0].contains(&*dir.0.file_name().unwrap().to_string_lossy()));
        session.run(code("Sys.sleep(600)"), || {});
        thread::sleep(Duration::from_millis(300));
        session.stop();
        wait(&mut session, |s| !s.busy());
        assert!(texts(&session)[6][0].starts_with("note: Stopped. R starts again"));
        assert_eq!(all(&mut session, &["exists('x')"])[7], ["[1] FALSE\n"]);
        environment(session, "Sys.getenv('CHEVRON_TEST', 'gone')", ["[1] \"é = \\\\n\\n日本\"\n", "[1] \"gone\"\n"]);
    }

    /// Git's shell plays the server, and starts the real programs the way a server would.
    fn installed_there(language: Language) -> Option<(Session, TempDir)> {
        let (mut session, dir) = installed(language);
        let remote = Arc::new(crate::ssh::fake("lab")?);
        let there = |path: &str| Machine::Ssh(remote.clone()).folder(&path.replace('\\', "/")).unwrap();
        let (folder, name) = session.program.rsplit_once(['/', '\\']).unwrap();
        session.program = format!("{}/{name}", there(folder));
        session.folder = there(&session.folder);
        session.remote = Some(remote);
        println!("as {} in {}", session.program, session.folder);
        Some((session, dir))
    }

    #[test]
    #[ignore = "starts the installed Python"]
    fn with_the_installed_python_as_on_a_server() {
        let Some((mut session, dir)) = installed_there(Language::Python) else { return };
        let output = all(&mut session, &["x = 'é 日本'\nx", "import os\nos.path.basename(os.getcwd())", "1/0"]);
        assert_eq!(output[0], ["'é 日本'\n"]);
        assert!(output[1][0].contains(&*dir.0.file_name().unwrap().to_string_lossy()), "{output:?}");
        assert!(output[2][0].contains("ZeroDivisionError"));
        session.run(code("while True: pass"), || {});
        thread::sleep(Duration::from_millis(300));
        session.stop();
        wait(&mut session, |s| !s.busy());
        assert_eq!(texts(&session)[3], ["error: Stopped"]);
        assert_eq!(all(&mut session, &["x"])[4], ["'é 日本'\n"], "the variables are still there");
    }

    #[test]
    #[ignore = "starts the installed R"]
    fn with_the_installed_r_as_on_a_server() {
        let Some((mut session, _dir)) = installed_there(Language::R) else { return };
        let output = all(&mut session, &["x <- 41\nx + 1", "plot(1:3)", "stop('no')"]);
        assert_eq!(output, [["[1] 42\n"], ["picture 1400x1000"], ["error: Error: no"]]);
        wait(&mut session, |s| !s.variables.is_empty());
        assert_eq!(session.variables[0].name, "x");
    }

    /// A file in the session's folder. The programs on the pretend server know it by the same path.
    fn file_in(dir: &TempDir, name: &str, text: &str) -> String {
        fs::write(dir.0.join(name), text).unwrap();
        dir.0.join(name).to_string_lossy().into_owned()
    }

    fn debug(session: &mut Session, file: &str, text: &str, marks: &[(&str, usize, &str)]) {
        session.runs.clear();
        session.mark(marks.iter().map(|(path, line, condition)| Mark { path: (*path).to_owned(), line: line - 1, condition: (*condition).to_owned() }).collect());
        session.run(Code { text: text.into(), file: file.into(), line: 0, scope: Scope::Debug }, || {});
        settle(session);
    }

    /// Wait until the code is paused, or done.
    fn settle(session: &mut Session) {
        wait(session, |s| !s.works());
    }

    fn go(session: &mut Session, step: Step) -> String {
        session.go(step);
        settle(session);
        at(session)
    }

    /// Where the code waits: lines with functions, and files other than this one.
    fn at(session: &Session) -> String {
        let Some(paused) = &session.paused else { return "done".into() };
        let one = |p: &Place| format!("{}{}{}", p.line + 1, if p.function.is_empty() { "" } else { " " }, p.function);
        paused.frames.iter().map(one).collect::<Vec<_>>().join(" < ")
    }

    fn seen(session: &mut Session) -> String {
        // Answers come in order, so once this one is here, so are all before it.
        session.told.clear();
        session.look("about", "nothing", "77\n0");
        wait(session, |s| !s.told.is_empty());
        session.variables.iter().filter(|v| v.sort != table::Sort::Function).map(|v| format!("{}={}", v.name, if v.preview.is_empty() { &v.kind } else { &v.preview })).collect::<Vec<_>>().join(" ")
    }

    fn debugging_python(mut session: Session, dir: &TempDir) {
        let helper = file_in(dir, "helper.py", "def double(x):\n    r = x * 2\n    return r\n");
        let text = "import helper\ntotal = 0\nfor i in range(3):\n    total += helper.double(i)\n\ndef outer(x):\n    # a comment\n    y = [\n        x,\n        x + 1,\n    ]\n    return inner(y)\n\ndef inner(y):\n    return sum(y) / 0\n\nouter(5)\n";
        let main = file_in(dir, "main.py", text);
        debug(&mut session, &main, text, &[(&helper, 2, "x == 1"), (&main, 7, "")]);
        assert_eq!(at(&session), "2 double < 4");
        let paused = session.paused.clone().unwrap();
        assert_eq!((paused.why, &paused.frames[0].path, &paused.frames[1].path), (Why::Breakpoint, &helper, &main));
        assert_eq!(seen(&mut session), "x=1");
        assert_eq!(go(&mut session, Step::Over), "3 double < 4");
        assert_eq!(seen(&mut session), "r=2 x=1");
        // Code at the prompt can change what the function goes on with.
        all(&mut session, &["r = 40"]);
        assert_eq!(go(&mut session, Step::Out), "3");
        assert_eq!(seen(&mut session), "i=1 total=40");
        assert_eq!(go(&mut session, Step::Continue), "8 outer < 17");
        assert_eq!(go(&mut session, Step::Over), "12 outer < 17", "a statement on several lines is one step");
        assert_eq!(go(&mut session, Step::Into), "15 inner < 12 outer < 17");
        assert_eq!(seen(&mut session), "y=5, 6");
        session.choose(2);
        assert_eq!(seen(&mut session), "i=2 total=44");
        // An error pauses once more, where it happened.
        assert_eq!(go(&mut session, Step::Continue), "15 inner < 12 outer < 17");
        assert_eq!(session.paused.as_ref().unwrap().why, Why::Error);
        assert!(texts(&session).concat().last().unwrap().ends_with("ZeroDivisionError: division by zero"));
        assert!(!texts(&session).concat().concat().contains("chevron_"), "none of Chevron's own lines show up");
        assert_eq!(go(&mut session, Step::Continue), "done");
        // Stopping keeps the variables.
        debug(&mut session, &main, text, &[(&main, 12, "")]);
        session.stop();
        settle(&mut session);
        assert_eq!((at(&session).as_str(), texts(&session).concat().last().unwrap().as_str()), ("done", "error: Stopped"));
        assert_eq!(all(&mut session, &["total"]).last().unwrap(), &["6\n"]);
        // A file that has changed since is read again, and breakpoint() works without the debugger.
        file_in(dir, "helper.py", "def double(x):\n    breakpoint()\n    return x * 3\n");
        debug(&mut session, &main, text, &[(&main, 5, "i > 9")]);
        assert_eq!(at(&session), "2 double < 4");
        assert_eq!(go(&mut session, Step::Over), "3 double < 4");
        session.stop();
        settle(&mut session);
        session.run(code("import helper; helper.double(2)"), || {});
        settle(&mut session);
        assert_eq!(at(&session), "2 double");
        assert_eq!(go(&mut session, Step::Continue), "done");
        assert_eq!(texts(&session).concat().last().unwrap(), "6\n");
    }

    fn debugging_r(mut session: Session, dir: &TempDir) {
        let helper = file_in(dir, "helper.R", "double <- function(x) {\n  r <- x * 2\n  r\n}\n");
        let text = "source(\"helper.R\")\ntotal <- 0\nfor (i in 0:2) {\n  total <- total + double(i)\n}\nouter <- function(x, unused = stop(\"looked\")) {\n  # a comment\n  y <- c(\n    x,\n    x + 1\n  )\n  sapply(y, function(v)\n    v * 2)\n  inner(y)\n}\ninner <- function(y) {\n  stop(\"no: \", sum(y))\n}\nkept <- capture.output({\n  message(\"hello\")\n  print(1)\n})\nouter(5)\n";
        let main = file_in(dir, "main.R", text);
        debug(&mut session, &main, text, &[(&helper, 2, "x == 1"), (&main, 7, ""), (&main, 21, "")]);
        assert_eq!(at(&session), "2 double < 4");
        let paused = session.paused.clone().unwrap();
        assert_eq!((&paused.why, &paused.frames[1].path), (&Why::Breakpoint, &main));
        assert!(crate::memory::same_path(&paused.frames[0].path, &helper), "{paused:?}");
        assert_eq!(seen(&mut session), "x=1");
        assert_eq!(go(&mut session, Step::Over), "3 double < 4");
        all(&mut session, &["r <- 40"]);
        assert_eq!(go(&mut session, Step::Out), "4");
        assert_eq!(seen(&mut session), "i=2 total=40");
        // Code that keeps what is printed for itself keeps only its own.
        assert_eq!(go(&mut session, Step::Continue), "21");
        all(&mut session, &["i + 1"]);
        assert_eq!(texts(&session).concat().last().unwrap(), "[1] 3\n");
        assert_eq!(go(&mut session, Step::Over), "23");
        all(&mut session, &["kept"]);
        assert_eq!(texts(&session).concat().last().unwrap(), "[1] \"[1] 1\"\n");
        assert_eq!(go(&mut session, Step::Continue), "8 outer < 23");
        assert_eq!(go(&mut session, Step::Over), "12 outer < 23", "a statement on several lines is one step");
        assert_eq!(seen(&mut session), "unused=not used yet x=5 y=5, 6");
        assert_eq!(go(&mut session, Step::Into), "13 FUN < 12 outer < 23");
        assert_eq!(go(&mut session, Step::Out), "14 outer < 23");
        assert_eq!(go(&mut session, Step::Into), "17 inner < 14 outer < 23");
        session.choose(1);
        assert!(seen(&mut session).ends_with("y=5, 6"));
        assert_eq!(go(&mut session, Step::Continue), "17 inner < 14 outer < 23");
        assert_eq!(session.paused.as_ref().unwrap().why, Why::Error);
        assert_eq!(texts(&session).concat().last().unwrap(), "error: Error in inner(y): no: 11");
        all(&mut session, &["stop('at the prompt')"]);
        assert_eq!(texts(&session).concat().last().unwrap(), "error: Error: at the prompt");
        assert_eq!(go(&mut session, Step::Continue), "done");
        assert_eq!(texts(&session).concat().iter().filter(|t| t.contains("no: 11")).count(), 1, "the error is shown once");
        // Stopping keeps the variables. Functions from this file still work when another one is debugged.
        debug(&mut session, &main, text, &[(&main, 14, "")]);
        session.stop();
        settle(&mut session);
        assert_eq!((at(&session).as_str(), texts(&session).concat().last().unwrap().as_str()), ("done", "error: Stopped"));
        let other = file_in(dir, "other.R", "a <- double(4)\nbrowser()\na\n");
        debug(&mut session, &other, "a <- double(4)\nbrowser()\na\n", &[(&other, 1, "nonsense(")]);
        assert!(matches!(&session.paused.as_ref().unwrap().why, Why::Unclear(reason) if reason.contains("unexpected end of input")));
        assert_eq!(go(&mut session, Step::Into), "2 double < 1");
        assert_eq!(go(&mut session, Step::Continue), "2");
        assert_eq!(go(&mut session, Step::Continue), "done");
        assert_eq!(all(&mut session, &["total", "search()[2]", "double"])[session.runs.len() - 3..][..2], [["[1] 6\n"], ["[1] \"package:stats\"\n"]]);
        assert!(texts(&session).concat().last().unwrap().starts_with("function(x) {\n  r <- x * 2\n  r\n}\n"), "functions print the way they were written");
    }

    #[test]
    #[ignore = "starts the installed Python"]
    fn debugging_with_the_installed_python() {
        let (session, dir) = installed(Language::Python);
        debugging_python(session, &dir);
        let Some((session, dir)) = installed_there(Language::Python) else { return };
        debugging_python(session, &dir);
    }

    #[test]
    #[ignore = "starts the installed R"]
    fn debugging_with_the_installed_r() {
        let (session, dir) = installed(Language::R);
        debugging_r(session, &dir);
        let Some((session, dir)) = installed_there(Language::R) else { return };
        debugging_r(session, &dir);
    }

    /// A key arrives in a session that runs already, and goes again.
    fn environment(mut session: Session, look: &str, wanted: [&str; 2]) {
        session.runs.clear();
        for given in [vec![("CHEVRON_TEST".to_owned(), "é = \\n\n日本".to_owned())], Vec::new()] {
            session.given = given;
            all(&mut session, &[look]);
        }
        assert_eq!(texts(&session), wanted.map(|w| [w]));
    }

    /// Ask about a table and wait for the answer.
    fn ask(session: &mut Session, kind: &str, name: &str, asked: &str) -> Told {
        session.told.clear();
        session.look(kind, name, asked);
        wait(session, |s| !s.told.is_empty());
        session.told.remove(0)
    }

    /// What R says about a map: how many shapes there are to see, where it is, and what is wrong with it.
    fn mapped(session: &mut Session, from: &str, name: &str) -> (usize, maps::Where, String) {
        session.mapped.clear();
        session.look("map", name, &format!("7\n{from}\n0"));
        wait(session, |s| !s.mapped.is_empty());
        match session.mapped.remove(0) {
            maps::Told::Layer { about, .. } => {
                let found: Vec<String> = about.findings.iter().map(|f| format!("{:?}: {}", f.level, f.say)).collect();
                (about.drawn, about.place, found.join("\n"))
            }
            maps::Told::Nothing { why, .. } => panic!("{name}: {why}"),
            _ => panic!("{name}: another answer was expected"),
        }
    }

    /// The mistakes that people make most often with maps, and that R says nothing about.
    #[test]
    #[ignore = "starts the installed R, with the package sf"]
    fn maps_with_the_installed_r() {
        let (mut session, dir) = installed(Language::R);
        let make = "library(sf); set.seed(4)
            box <- st_as_sfc(st_bbox(c(xmin = -200000, ymin = -50000, xmax = 0, ymax = 100000), crs = 3310))
            plain <- data.frame(people = 1:3)
            areas <- st_sf(district = paste('District', 1:12), people = 1:12, geometry = st_make_grid(box, n = c(4, 3)))
            xy <- st_coordinates(st_transform(st_sample(box, 25), 4326))
            clinics <- data.frame(clinic = 1:25, lon = xy[, 1], lat = xy[, 2])
            right <- st_as_sf(clinics, coords = c('lon', 'lat'), crs = 4326)
            swapped <- st_as_sf(clinics, coords = c('lat', 'lon'), crs = 4326)
            nowhere <- st_as_sf(clinics, coords = c('lon', 'lat'))
            wrong <- st_as_sf(clinics, coords = c('lon', 'lat'), crs = 3310)
            web <- st_transform(areas, 3857)
            joined <- st_join(areas, st_transform(right, 3310))
            mixed <- st_sf(what = c('area', 'line', 'point'), geometry = st_sfc(st_geometry(areas)[[1]], st_linestring(rbind(c(-1e5, 0), c(0, 1e5))), st_point(c(-5e4, 5e4)), crs = 3310))
            bow <- st_sf(a = 1, geometry = st_sfc(st_polygon(list(rbind(c(0, 0), c(1e4, 1e4), c(1e4, 0), c(0, 1e4), c(0, 0)))), crs = 3310))
            for (end in c('gpkg', 'geojson', 'shp')) st_write(st_transform(areas, if (end == 'geojson') 4326 else 3310), paste0('areas.', end), quiet = TRUE)";
        all(&mut session, &[make]);
        assert!(!texts(&session).concat().iter().any(|t| t.starts_with("error")), "{:?}", texts(&session));
        known(&mut session);
        let maps: Vec<&str> = session.variables.iter().filter(|v| v.map).map(|v| v.name.as_str()).collect();
        assert!(maps.contains(&"areas") && maps.contains(&"right") && maps.contains(&"clinics") && !maps.contains(&"plain"), "{maps:?}");

        for (name, count) in [("areas", 12), ("right", 25), ("mixed", 3)] {
            assert_eq!(mapped(&mut session, "variable", name), (count, maps::Where::Known, String::new()));
        }
        for (name, place, words) in [
            // A table with columns for longitude and latitude is enough.
            ("clinics", maps::Where::Known, ""),
            ("swapped", maps::Where::Nowhere, "Wrong: Latitude and longitude are swapped"),
            ("nowhere", maps::Where::Guessed, "coordinate system"),
            ("wrong", maps::Where::Doubted, "Wrong: Its numbers look like longitude and latitude"),
            ("web", maps::Where::Known, "Look: Areas measured in this coordinate system come out 62% too large"),
            ("joined", maps::Where::Known, "more than once"),
            ("bow", maps::Where::Known, "border"),
        ] {
            let (_, there, found) = mapped(&mut session, "variable", name);
            println!("{name}: {there:?}\n{found}\n");
            assert!(found.contains(words), "{name}: {found}");
            assert_eq!(there, place, "{name}: {found}");
        }
        for end in ["gpkg", "geojson", "shp"] {
            let path = dir.0.join(format!("areas.{end}")).to_string_lossy().into_owned();
            assert_eq!(mapped(&mut session, "file", &path).0, 12, "{end}");
        }
        // Nothing that says where a place is stays behind.
        let left = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("chevron-map-")).count();
        println!("{left} files of maps are in the temporary folder");
        // The code that Chevron offers does what it says.
        session.look("map", "swapped", "8\nvariable\n0");
        wait(&mut session, |s| !s.mapped.is_empty());
        let maps::Told::Layer { about, .. } = session.mapped.remove(0) else { panic!() };
        let fix = about.findings[0].code.clone();
        all(&mut session, &[&fix]);
        assert_eq!(mapped(&mut session, "variable", "swapped"), (25, maps::Where::Known, String::new()));
    }

    fn page(told: Told) -> (table::Head, Vec<String>) {
        let Told::Page { head, rows, .. } = told else { panic!("{told:?}") };
        (head, rows.into_iter().map(|r| r.into_iter().map(|c| c.unwrap_or("NA".into())).collect::<Vec<_>>().join(" ")).collect())
    }

    /// A line for each variable: its sort, name, kind, size and preview.
    fn known(session: &mut Session) -> Vec<String> {
        let before = session.looked;
        session.look("names", "", "");
        wait(session, |s| s.looked > before);
        session.variables.iter().map(|v| format!("{:?} {} {} [{}] {}", v.sort, v.name, v.kind, v.size, v.preview)).collect()
    }

    #[test]
    #[ignore = "starts the installed R"]
    fn tables_of_the_installed_r() {
        let (mut session, _dir) = installed(Language::R);
        all(&mut session, &[
            "d <- data.frame(id = 1:250, score = c(NA, 249:1) / 2, ward = rep(c('b\tx', NA, 'Ä'), length.out = 250), day = as.Date('2024-01-01') + 0:249)",
            "m <- matrix(1:4, 2); f <- function(x, y = 2) x; n <- c(a = 1.5, b = NaN); s <- 'one\ntwo'; l <- list(p = 1, q = 2); big <- data.frame(x = seq_len(2e6))",
            "makeActiveBinding('trap', function() stop('was read'), environment()); e <- factor(c('u', 'v', 'u')); nothing <- NULL; empty <- d[0, ]; cars <- head(mtcars, 3)",
            "library(stats); w <- d; w$inner <- I(lapply(1:250, function(i) 1:i))",
        ]);
        assert!(session.runs.iter().all(|r| !r.output.iter().any(|o| matches!(o, Output::Error(_)))));
        assert_eq!(known(&mut session), [
            "Table big data.frame [2,000,000 × 1] x",
            "Table cars data.frame [3 × 11] mpg, cyl, disp, hp, drat, wt, qsec, vs, am, gear, carb",
            "Table d data.frame [250 × 4] id, score, ward, day",
            "Table empty data.frame [0 × 4] id, score, ward, day",
            "Table m matrix [2 × 2] ",
            "Table w data.frame [250 × 5] id, score, ward, day, inner",
            "Values e factor [3] u, v, u",
            "Value l list [2] p, q",
            "Values n number [2] 1.5, NaN",
            "Value nothing NULL [] ",
            "Value s character [] \"one\\ntwo\"",
            "Value trap active binding [] ",
            "Function f function [] (x, y)",
        ]);
        assert_eq!(session.variables[2].columns, ["id", "score", "ward", "day"]);
        let (head, rows) = page(ask(&mut session, "table", "d", "1\n0\n2\n-1\n0\n"));
        assert_eq!((head.rows, head.all, head.columns), (250, 250, 4));
        assert_eq!(head.kinds, [("integer", true), ("number", true), ("character", false), ("Date", false)].map(|(k, n)| (k.to_owned(), n)));
        assert_eq!(rows, ["1 NA b\tx 2024-01-01", "2 124.5 NA 2024-01-02"]);
        let (_, rows) = page(ask(&mut session, "table", "d", "1\n0\n1\n1\n0\n"));
        assert_eq!(rows, ["250 0.5 b\tx 2024-09-06"], "missing values are last");
        let (head, rows) = page(ask(&mut session, "table", "d", "1\n80\n100\n0\n1\nä"));
        assert_eq!((head.rows, rows), (83, vec!["9 121 Ä 2024-01-09".into(), "6 122.5 Ä 2024-01-06".into(), "3 124 Ä 2024-01-03".into()]));
        assert_eq!(ask(&mut session, "about", "d", "4\n1"), Told::About { ticket: 4, column: 1, text: "Smallest: 0.5\nMean: 62.5\nMedian: 62.5\nLargest: 124.5\nMissing: 1".into() });
        let Told::About { text, .. } = ask(&mut session, "about", "d", "5\n2") else { panic!() };
        assert_eq!(text, "2 different values\nb\tx: 84\nÄ: 83\nMissing: 83");
        assert_eq!(page(ask(&mut session, "table", "cars", "1\n0\n1\n-1\n0\n")).1[0], "Mazda RX4 21 6 160 110 3.9 2.62 16.46 0 1 4 4");
        assert_eq!(page(ask(&mut session, "table", "n", "1\n0\n5\n-1\n0\n")).1, ["a 1.5", "b NaN"]);
        assert_eq!(page(ask(&mut session, "table", "m", "1\n0\n5\n-1\n0\n")).1, ["1 3", "2 4"]);
        assert_eq!(page(ask(&mut session, "table", "w", "1\n1\n1\n-1\n0\n")).1, ["2 124.5 NA 2024-01-02 integer of 2"]);
        assert_eq!(page(ask(&mut session, "table", "empty", "1\n0\n5\n0\n0\n")).0.rows, 0);
        // Two million rows, the end first.
        let start = Instant::now();
        assert_eq!(page(ask(&mut session, "table", "big", "1\n1999998\n5\n0\n1\n")).1, ["2", "1"]);
        println!("sorted two million rows in {:?}", start.elapsed());
        for name in ["gone", "f", "l"] {
            assert!(matches!(ask(&mut session, "table", name, "9\n0\n5\n-1\n0\n"), Told::Nothing { ticket: 9, .. }), "{name}");
        }
        // Looking changes nothing, not even random numbers or the list of variables.
        let output = all(&mut session, &["set.seed(1); a <- runif(1)", "set.seed(1)"]);
        assert!(output.len() >= 6);
        known(&mut session);
        ask(&mut session, "table", "d", "1\n0\n5\n1\n0\nä");
        assert_eq!(all(&mut session, &["identical(a, runif(1))"]).last().unwrap(), &["[1] TRUE\n"]);
        assert_eq!(all(&mut session, &["ls()"]).last().unwrap()[0].matches('"').count(), 2 * 14);
    }

    #[test]
    #[ignore = "starts the installed R"]
    fn a_variable_that_cannot_be_read_hides_no_others_in_the_installed_r() {
        let (mut session, _dir) = installed(Language::R);
        all(&mut session, &["a <- 1; delayedAssign('broken', stop('unavailable')); z <- 2"]);
        let names = |lines: Vec<String>| lines.iter().map(|l| l.split(' ').nth(1).unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(names(known(&mut session)), ["a", "broken", "z"]);
        // R cannot always tell which variables are still waiting to be made. Then each of them is read.
        all(&mut session, &["try(broken, silent = TRUE)"]);
        assert_eq!(names(known(&mut session)), ["a", "broken", "z"]);
    }

    #[test]
    #[ignore = "starts the installed Python with the packages in target/tables"]
    fn tables_of_the_installed_python() {
        let dir = TempDir::new();
        let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/tables/python/Scripts/python.exe");
        let mut session = Session::new(Language::Python, program.to_string_lossy().into_owned(), dir.0.to_string_lossy().into_owned(), dir.0.join("run"));
        all(&mut session, &["x = 1\ndef f(a, b=2): pass\nwords = ['a', 'b']\n_hidden = 3\nclass C: pass\nc = C()\nlong = 'x' * 500"]);
        assert_eq!(known(&mut session), [
            "Value c C [] ",
            format!("Value long str [500] '{}'…", "x".repeat(80)).as_str(),
            "Value words list [2] 'a', 'b'",
            "Value x int [] 1",
            "Function C class [] ",
            "Function f function [] f(a, b)",
        ]);
        all(&mut session, &[
            "import numpy as np, pandas as pd, polars as pl",
            "d = pd.DataFrame({'id': range(1, 251), 'score': [None] + [i / 2 for i in range(249, 0, -1)], 'ward': (['b\tx', None, 'Ä'] * 84)[:250], 'day': pd.date_range('2024-01-01', periods=250)})",
            "p = pl.DataFrame({'id': range(1, 251), 'score': [None] + [i / 2 for i in range(249, 0, -1)], 'ward': (['b\tx', None, 'Ä'] * 84)[:250]})",
            "n = np.arange(6.0).reshape(3, 2); n[0, 0] = np.nan; v = np.array([3, 1, 2]); k = d.set_index('ward').tail(2); g = d['score']; big = pd.DataFrame({'x': np.arange(2_000_000)})",
        ]);
        assert!(session.runs.iter().all(|r| !r.output.iter().any(|o| matches!(o, Output::Error(_)))), "{:?}", texts(&session));
        let found = known(&mut session);
        assert_eq!(found[..5], [
            "Table big DataFrame [2,000,000 × 1] x",
            "Table d DataFrame [250 × 4] id, score, ward, day",
            "Table k DataFrame [2 × 3] id, score, day",
            "Table n ndarray [3 × 2] ",
            "Table p DataFrame [250 × 3] id, score, ward",
        ]);
        assert!(found.contains(&"Values v ndarray [3] int64".to_owned()) && found.contains(&"Values g Series [250] float64".to_owned()), "{found:?}");
        for name in ["d", "p"] {
            let (head, rows) = page(ask(&mut session, "table", name, "1\n0\n2\n-1\n0\n"));
            assert_eq!((head.rows, head.all), (250, 250));
            assert_eq!(head.kinds.iter().map(|k| k.1).collect::<Vec<_>>()[..3], [true, true, false]);
            assert!(rows[0].starts_with("1 NA b\tx") && rows[1].starts_with("2 124.5 NA"), "{rows:?}");
            for (down, first) in [("0", "250 0.5 b\tx"), ("1", "2 124.5 NA")] {
                let (_, rows) = page(ask(&mut session, "table", name, &format!("1\n0\n250\n1\n{down}\n")));
                assert!(rows[0].starts_with(first) && rows[249].starts_with("1 NA"), "{rows:?}");
            }
            let (head, rows) = page(ask(&mut session, "table", name, "1\n80\n100\n0\n1\nä"));
            assert_eq!((head.rows, rows.len()), (83, 3));
            assert!(rows[0].starts_with("9 121 Ä"), "{rows:?}");
            assert_eq!(ask(&mut session, "about", name, "4\n1"), Told::About { ticket: 4, column: 1, text: "Smallest: 0.5\nMean: 62.5\nMedian: 62.5\nLargest: 124.5\nMissing: 1".into() });
            let Told::About { text, .. } = ask(&mut session, "about", name, "5\n2") else { panic!() };
            assert_eq!(text, "2 different values\nb\tx: 84\nÄ: 83\nMissing: 83");
        }
        assert_eq!(page(ask(&mut session, "table", "n", "1\n0\n5\n0\n1\n")).1, ["4 5", "2 3", "NA 1"]);
        assert_eq!(page(ask(&mut session, "table", "v", "1\n0\n5\n0\n0\n")).1, ["1", "2", "3"]);
        assert_eq!(page(ask(&mut session, "table", "g", "1\n1\n1\n-1\n0\n")).1, ["124.5"]);
        assert!(page(ask(&mut session, "table", "k", "1\n0\n1\n-1\n0\n")).1[0].starts_with("Ä 249 1"));
        let start = Instant::now();
        assert_eq!(page(ask(&mut session, "table", "big", "1\n1999998\n5\n0\n1\n")).1, ["1", "0"]);
        println!("sorted two million rows in {:?}", start.elapsed());
        for name in ["gone", "f", "words"] {
            assert!(matches!(ask(&mut session, "table", name, "9\n0\n5\n-1\n0\n"), Told::Nothing { ticket: 9, .. }), "{name}");
        }
    }

    #[test]
    #[ignore = "starts the installed Python"]
    fn with_the_installed_python() {
        let (mut session, dir) = installed(Language::Python);
        let output = all(
            &mut session,
            &[
                "x = 'é 日本'\nx",
                "len(x)",
                "print('a', end='')\nprint('b')",
                "def f():\n    return 1 / 0\nf()",
                "import os\nos.path.basename(os.getcwd())",
                "import subprocess, sys\nsubprocess.run([sys.executable, '-c', 'print(input())'])",
                "import sys\nprint('careful', file=sys.stderr)",
                "input()",
                "display(x, 2)",
            ],
        );
        assert_eq!(output[..3], [["'é 日本'\n"], ["4\n"], ["ab\n"]]);
        assert!(output[3][0].contains("line 2, in f\n    return 1 / 0") && output[3][0].ends_with("ZeroDivisionError: division by zero"), "{:?}", output[3]);
        assert!(!output[3][0].contains("chevron_session"));
        assert!(output[4][0].contains(&*dir.0.file_name().unwrap().to_string_lossy()));
        assert_eq!(output[6], ["note: careful\n"]);
        assert!(output[7][0].contains("can't ask for input"));
        assert_eq!(output[8], ["'é 日本'\n2\n"]);
        session.run(code("while True: pass"), || {});
        thread::sleep(Duration::from_millis(300));
        session.stop();
        wait(&mut session, |s| !s.busy());
        assert_eq!(texts(&session)[9], ["error: Stopped"]);
        assert_eq!(all(&mut session, &["x"])[10], ["'é 日本'\n"], "variables survive being stopped");
        environment(session, "os.environ.get('CHEVRON_TEST', 'gone')", ["'é = \\\\n\\n日本'\n", "'gone'\n"]);
    }
}
