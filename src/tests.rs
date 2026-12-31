//! Drives the real interface without a window: finds things by their label, clicks, types,
//! and checks what ends up on screen and on disk.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use dataflow::{Flow, Journal, Rules};
use eframe::egui::{self, Context, Event, Key, Modifiers, PointerButton, RawInput, Rect, ViewportCommand, ViewportEvent, ViewportId, pos2, vec2};

use crate::agent::{Agent, Entry, Message, Request, Verdict};
use crate::app::{App, Command, Dialog, Pick};
use crate::editor;
use crate::explorer::{Done, Order, Preview, Which, Work};
use crate::help::{Piece, Step, Tongue};
use crate::history::{self, History};
use crate::machine::Machine;
use crate::machine::tests::TempDir;
use crate::memory::same_path;
use crate::running::Starting;
use crate::session::{Language, Output, Session, State, recording};
use crate::settings::Settings;
use crate::mail::{Answer, Letter, Mailbox, What};
use crate::theme::Appearance;
use crate::{theme, view};

struct Ui {
    ctx: Context,
    app: App,
    time: f64,
    size: egui::Vec2,
    dir: TempDir,
    /// Labels and places of everything on screen in the last frame.
    nodes: Vec<(String, Rect)>,
    commands: Vec<ViewportCommand>,
    /// What was put on the clipboard last.
    copied: String,
    /// Every page that would have been opened in the browser.
    opened: Vec<String>,
}

impl Ui {
    /// An editor with a small project open: `main.rs`, `notes.txt` and `src/lib.rs`.
    fn new() -> Self {
        let mut ui = Self::empty();
        ui.write("main.rs", "fn main() {\n    let a = 1;\n    let b = a;\n}\n");
        ui.write("notes.txt", "alpha\nbeta\nAlpha beta\n");
        fs::create_dir(ui.dir.0.join("src")).unwrap();
        ui.write("src/lib.rs", "pub fn lib() {}\n");
        ui.app.open_folder(&ui.ctx, ui.dir.0.to_string_lossy().into());
        ui.settle();
        ui
    }

    fn empty() -> Self {
        let ctx = Context::default();
        theme::install(&ctx, Appearance::Light);
        ctx.enable_accesskit();
        let mut settings = Settings::default();
        settings.animations = false;
        let dir = TempDir::new();
        settings.home = Some(dir.0.join("Projects").to_string_lossy().into_owned());
        let mut ui = Self {
            ctx,
            app: App::new(settings),
            time: 0.0,
            size: vec2(1280.0, 800.0),
            dir,
            nodes: Vec::new(),
            commands: Vec::new(),
            copied: String::new(),
            opened: Vec::new(),
        };
        ui.settle();
        ui
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.dir.0.join(name), text).unwrap();
    }

    fn disk(&self, name: &str) -> String {
        fs::read_to_string(self.dir.0.join(name)).unwrap()
    }

    /// Change a file the way another program would, some time later.
    fn write_elsewhere(&self, name: &str, text: &str) {
        self.write(name, text);
        let file = fs::File::options().write(true).open(self.dir.0.join(name)).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.frame_with(events, false);
    }

    fn frame_with(&mut self, events: Vec<Event>, close: bool) {
        self.time += 1.0 / 60.0;
        let mut input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), self.size)), time: Some(self.time), events, ..Default::default() };
        if close {
            input.viewports.entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close);
        }
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| view::draw(app, ui));
        // Nothing is painted here, and egui complains if textures are ignored by accident.
        output.textures_delta.clear();
        for command in std::mem::take(&mut output.platform_output.commands) {
            match command {
                egui::OutputCommand::CopyText(text) => self.copied = text,
                egui::OutputCommand::OpenUrl(page) => self.opened.push(page.url),
                _ => {}
            }
        }
        self.commands = output.viewport_output.into_values().flat_map(|v| v.commands).collect();
        if let Some(update) = output.platform_output.accesskit_update {
            let place = |b: egui::accesskit::Rect| Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
            let text = |n: &egui::accesskit::Node| n.label().or(n.value()).map(str::to_owned);
            self.nodes = update.nodes.iter().filter_map(|(_, n)| Some((text(n)?, place(n.bounds()?)))).collect();
        }
    }

    /// What happens in place of a frame while another window covers this one.
    fn covered(&mut self, close: bool) {
        let mut input = RawInput::default();
        let window = input.viewports.entry(ViewportId::ROOT).or_default();
        (window.minimized, window.occluded) = (Some(false), Some(true));
        if close {
            window.events.push(ViewportEvent::Close);
        }
        let app = &mut self.app;
        let output = self.ctx.run_logic(&input, |ctx| view::behind(app, ctx));
        self.commands = output.viewport_commands.into_values().flatten().collect();
    }

    /// Let background work and focus changes finish.
    fn settle(&mut self) {
        let start = Instant::now();
        self.frame(vec![]);
        while self.app.busy > 0 || self.app.dial.is_some() || self.app.memory.busy() || self.app.team_is_busy() || self.app.board_is_busy() || self.app.overview_is_busy() || self.app.services_are_busy() || self.app.git_is_busy() || self.app.search_is_busy() || self.app.chain_is_busy() || self.app.requests.busy() || self.app.help_is_busy() || self.app.errands.busy() || self.app.others_are_busy() || self.previewing() || self.app.log_is_busy() {
            // Git on the pretend server takes many small steps, each with a shell of its own, and other tests run beside this one.
            assert!(start.elapsed() < Duration::from_secs(240), "background work did not finish");
            // Each frame counts as a moment for messages that go away again, so long waits need longer pauses.
            std::thread::sleep(if start.elapsed() < Duration::from_millis(200) { Duration::from_millis(1) } else { Duration::from_millis(25) });
            self.frame(vec![]);
        }
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }

    /// Whether the explorer still reads what it will show beside the list.
    fn previewing(&self) -> bool {
        matches!(&self.app.explorer.preview, Some((_, Preview::Nothing(text))) if text.is_empty())
    }

    fn asked_for(&self) -> Option<Pick> {
        self.app.picker.as_ref().map(|p| p.pick)
    }

    fn press(&mut self, modifiers: Modifiers, key: Key) {
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.frame(vec![event(true)]);
        self.frame(vec![event(false)]);
        self.settle();
    }

    fn ctrl(&mut self, key: Key) {
        self.press(Modifiers::COMMAND | Modifiers::CTRL, key);
    }

    /// Press the keys that a command has on this system.
    fn keys_of(&mut self, command: Command) {
        let keys = command.shortcut().unwrap();
        self.press(keys.modifiers, keys.logical_key);
    }

    fn typing(&mut self, text: &str) {
        for c in text.chars() {
            self.frame(vec![Event::Text(c.into())]);
        }
        self.settle();
    }

    fn sees(&self, label: &str) -> bool {
        self.nodes.iter().any(|(l, _)| l == label)
    }

    fn click(&mut self, label: &str) {
        let Some((_, rect)) = self.nodes.iter().rfind(|(l, _)| l == label) else {
            let all: Vec<_> = self.nodes.iter().map(|(l, _)| l).collect();
            panic!("nothing called {label:?} on screen, only {all:?}");
        };
        self.click_at(rect.center());
    }

    /// Wait until the page has stopped gliding.
    fn rest(&mut self) {
        let mut still = 0;
        for _ in 0..200 {
            let before: Vec<_> = self.nodes.iter().map(|n| n.1).collect();
            self.frame(vec![]);
            // It begins so slowly that nothing seems to move at first.
            still = if self.nodes.iter().map(|n| n.1).eq(before) { still + 1 } else { 0 };
            if still == 4 {
                return;
            }
        }
        panic!("the page never rests");
    }

    fn click_at(&mut self, pos: egui::Pos2) {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    fn open(&mut self, name: &str) {
        let path = Machine::Local.join(&self.dir.0.to_string_lossy(), name);
        self.app.open(&self.ctx, path);
        self.settle();
    }

    fn text(&mut self) -> String {
        self.app.active_doc().expect("a document is open").text.clone()
    }

    /// The document in front, for conditions that only look.
    fn front_doc(&self) -> Option<&crate::document::Document> {
        self.app.docs.iter().find(|d| Some(d.id) == self.app.active)
    }

    fn cursor(&mut self) -> std::ops::Range<usize> {
        self.app.active_doc().expect("a document is open").cursor.clone()
    }

    fn go(&mut self, at: usize) {
        let doc = self.app.active_doc().unwrap();
        doc.jump = Some(at..at);
        doc.focus = true;
        self.settle();
    }

    /// Connect a pretend agent and give it a task.
    fn ask(&mut self, text: &str) {
        if self.app.agents.connected.is_empty() {
            self.app.agents.connected = vec![Agent::Claude, Agent::Copilot];
        }
        self.app.run(&self.ctx.clone(), Command::AskAgent);
        self.settle();
        self.typing(text);
        self.press(Modifiers::NONE, Key::Enter);
    }

    /// Open a file and put a pretend session behind it, which repeats each request as its result.
    fn echo(&mut self, language: Language, name: &str, text: &str) {
        self.write(name, text);
        self.open(name);
        self.pretend(language);
    }

    /// A session that repeats each request as its result.
    fn pretend(&mut self, language: Language) {
        use std::io::{BufRead, BufReader, Write, pipe};
        let (requests, input) = pipe().unwrap();
        let (output, mut replies) = pipe().unwrap();
        // It only has maps where a test asks for them.
        let maps = self.dir.0.join("island.R").exists();
        std::thread::spawn(move || {
            let desk = crate::table::pretend::Desk::new(include_str!("../assets/run/samples/cars.csv"));
            let variables = if maps { format!("{}\n{}", desk.line("sample"), crate::maps::pretend::VARIABLES) } else { desk.line("sample") };
            // Code that is debugged pauses at its second line, in a function that the fifth line called.
            let mut debugged: Option<(String, String, usize)> = None;
            let mut frame = "0".to_owned();
            for request in BufReader::new(requests).lines().map_while(Result::ok) {
                let parts: Vec<&str> = request.split('\t').collect();
                if parts.get(1) == Some(&"debug") {
                    debugged = Some((parts[0].to_owned(), parts[2].to_owned(), 2));
                }
                let paused = |why: &str, (_, path, line): &(String, String, usize)| format!("\u{1e}paused {why}\\n{line}\\touter\\t{path}\\n5\\t\\t{path}\n", path = path.replace("\\\\", "\\\\"));
                let _ = match parts[..] {
                    [_, "marks", ..] => Ok(()),
                    [_, "debug", _, _, code] => {
                        let why = if code.contains("fail") { "\u{1e}error it broke\n" } else { "" };
                        write!(replies, "\u{1e}out before\\n\n{why}{}", paused(if why.is_empty() { "stop" } else { "error" }, debugged.as_ref().unwrap()))
                    }
                    [_, "frame", _, _, which] => {
                        frame = which.to_owned();
                        Ok(())
                    }
                    [_, "names", ..] if debugged.is_some() => {
                        let name = if frame == "0" { "inside" } else { "outside" };
                        write!(replies, "\u{1e}names value\\t{name}\\tint\\t\\t{}\\t\n", debugged.as_ref().unwrap().2)
                    }
                    [_, "go", _, _, how] => {
                        frame = "0".to_owned();
                        let (id, _, line) = debugged.as_mut().expect("nothing is paused");
                        *line += 1;
                        if how == "on" {
                            let end = format!("\u{1e}out after\\n\n\u{1e}done {id}\n");
                            debugged = None;
                            write!(replies, "{end}")
                        } else {
                            write!(replies, "{}", paused("step", debugged.as_ref().unwrap()))
                        }
                    }
                    ["stop"] if debugged.is_some() => write!(replies, "\u{1e}error Stopped\n\u{1e}done {}\n", debugged.take().unwrap().0),
                    // It knows of one table, and of a few maps.
                    [_, "names", ..] => write!(replies, "\u{1e}names {}\n", crate::session::escape(&variables)),
                    [_, kind @ ("table" | "about"), name, _, code] => {
                        let code = crate::session::unescape(code);
                        let nothing = || ("nothing", format!("{}\nIt is not there any more.", code.lines().next().unwrap_or_default()));
                        let (kind, text) = if name == "sample" { desk.answer(kind, &code) } else { nothing() };
                        write!(replies, "\u{1e}{kind} {}\n", crate::session::escape(&text))
                    }
                    [_, kind @ ("map" | "values" | "place"), name, _, code] => {
                        let name = crate::session::unescape(name);
                        let (kind, text) = crate::maps::pretend::answer(kind, &name, &crate::session::unescape(code));
                        if kind == "mapless" {
                            UNREADABLE.lock().unwrap().push(name);
                        }
                        write!(replies, "\u{1e}{kind} {}\n", crate::session::escape(&text))
                    }
                    // An error that quotes data.
                    [id, _, _, _, code] if code.contains("no_such_week") => write!(replies, "\u{1e}error Mira Holm has no such week\n\u{1e}done {id}\n"),
                    [id, kind, _, _, code] if code != "wait" => write!(replies, "\u{1e}out {kind} <{code}>\n\u{1e}done {id}\n"),
                    // Asked to stop what never answered.
                    [_] => write!(replies, "\u{1e}error Stopped\n\u{1e}done 1\n"),
                    _ => Ok(()),
                };
            }
        });
        let folder = self.dir.0.to_string_lossy().into_owned();
        self.app.sessions.push(Session::pretend(language, folder, input, output, || {}));
    }

    /// Let running code finish.
    fn finish(&mut self) {
        let start = Instant::now();
        while self.app.code_is_running() {
            assert!(start.elapsed() < Duration::from_secs(60), "the code did not finish");
            std::thread::sleep(Duration::from_millis(1));
            self.frame(vec![]);
        }
        self.settle();
    }

    /// Everything the pretend sessions printed.
    fn printed(&self) -> Vec<String> {
        let runs = self.app.sessions.iter().flat_map(|s| &s.runs);
        let text = |o: &Output| match o {
            Output::Text(t) | Output::Note(t) | Output::Error(t) => t.clone(),
            Output::Picture(_) => "a picture".into(),
        };
        runs.flat_map(|r| r.output.iter().map(text)).collect()
    }

    /// Three projects and Memory Alpha. The new project `fresh` is open.
    fn with_memory() -> Self {
        let mut ui = Self::empty();
        ui.make("weather/README.md", "# Weather\n\nForecasts for the coast.\n");
        ui.make("weather/clean.py", &format!("{}def drop_duplicate_stations(frame):\n    # Stations report twice around midnight.\n    return frame\n", "x = 1\n".repeat(60) + "\n"));
        ui.make("clinic/visits.R", "load_visits <- function() 1\n");
        ui.make("clinic/patients.csv", "zebra,1950-01-01\n");
        ui.make("fresh/main.py", "print(1)\n");
        ui.app.settings.recent = vec![ui.at("weather"), ui.at("clinic")];
        ui.app.turn_on_memory(&ui.ctx.clone(), ui.at("notes"));
        ui.app.open_folder(&ui.ctx.clone(), ui.at("fresh"));
        ui.settle();
        ui
    }

    /// Notice projects that were created by the test itself.
    fn look(&mut self) {
        self.app.look_for_projects(&self.ctx.clone());
        let there = fs::read_dir(self.dir.0.join("Projects")).unwrap().count();
        let start = Instant::now();
        while self.app.projects.len() != there {
            assert!(start.elapsed() < Duration::from_secs(60), "projects were not noticed");
            std::thread::sleep(Duration::from_millis(1));
            self.frame(vec![]);
        }
        self.settle();
    }

    fn at(&self, name: &str) -> String {
        self.dir.0.join(name).to_string_lossy().into_owned()
    }

    fn make(&self, name: &str, text: &str) {
        fs::create_dir_all(self.dir.0.join(name).parent().unwrap()).unwrap();
        self.write(name, text);
    }

    /// What was sent to an agent along with the last question.
    fn context(&self) -> &str {
        let last = self.app.agents.outbox.iter().rev().find_map(|r| if let Request::Ask { context, .. } = r { Some(context.as_ref().map_or("", |c| c.look())) } else { None });
        last.expect("something was asked")
    }

    /// Every question so far: its task, the agent, the text and whether Memory Alpha added something.
    fn asked(&self) -> Vec<(u64, Agent, &str, bool)> {
        let all = self.app.agents.outbox.iter();
        all.filter_map(|r| if let Request::Ask { task, agent, text, context, .. } = r { Some((*task, *agent, text.look().as_str(), context.is_some())) } else { None }).collect()
    }

    /// Something the agent says about the current task.
    fn hear(&mut self, message: Message) {
        let id = self.app.agents.current.unwrap();
        self.app.hear(&self.ctx.clone(), id, message);
        self.settle();
    }

    /// Something the agent proposes for the current task.
    fn propose(&mut self, path: &str, text: &str) {
        self.post(What::File { name: path.into(), text: text.into() });
    }

    fn post(&mut self, what: What) {
        let current = self.app.agents.current.unwrap();
        let task = self.app.agents.task(current).unwrap();
        let (agent, root, by) = (task.who.name().to_owned(), task.root.clone(), Some(task.token.clone()));
        self.send(Letter { id: Mailbox::new_id(), agent, by, root, why: String::new(), task: None, what, answer: Answer::Waiting, checks: None });
    }

    fn send(&mut self, letter: Letter) {
        let mailbox = self.app.outside.mailbox.get_or_insert_with(|| Mailbox { folder: self.dir.0.join("Agents") }).clone();
        mailbox.post(&letter).unwrap();
        self.app.receive(&self.ctx.clone(), mailbox.all());
        self.settle();
    }

    fn verdicts(&self) -> Vec<Verdict> {
        self.app.agents.tasks.iter().flat_map(|t| &t.changes).map(|c| c.verdict).collect()
    }

    fn titles(&self) -> Vec<String> {

        self.app.docs.iter().map(|d| d.title()).collect()
    }

    fn message(&self) -> &str {
        self.app.notice.as_ref().map_or("", |n| &n.text)
    }
}

// ---- Smoke tests: does everything open without crashing?

#[test]
fn smoke_every_screen_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let mut ui = Ui::empty();
        ui.size = size;
        ui.settle();
        let mut ui = Ui { size, ..Ui::new() };
        ui.open("main.rs");
        ui.ctrl(Key::F);
        ui.typing("a");
        for query in ["", ">", ":", "main", ">zzzz"] {
            ui.app.run(&ui.ctx.clone(), Command::GoToFile);
            ui.app.palette.as_mut().unwrap().query = query.into();
            ui.settle();
            ui.press(Modifiers::NONE, Key::Escape);
        }
        let id = ui.app.active.unwrap();
        ui.ask("Do something");
        for message in [Message::Say("Fine. ".repeat(80)), Message::Step("Read main.rs".into()), Message::Failed("It broke".into())] {
            ui.hear(message);
        }
        ui.propose("main.rs", &"long line ".repeat(500));
        ui.propose("new/file.rs", "a\nb\n");
        ui.app.run(&ui.ctx.clone(), Command::ReviewChanges);
        ui.settle();
        ui.press(Modifiers::NONE, Key::Escape);
        assert!(ui.app.review.is_none());
        for dialog in [Dialog::Close(id), Dialog::Quit, Dialog::Conflict(id), Dialog::Create { machine: Machine::Local, parent: "x".into(), folder: true, name: String::new() }, Dialog::Wish(Default::default()), Dialog::AskWho { plan: Default::default() }] {
            ui.app.dialog = Some(dialog);
            ui.settle();
            ui.app.dialog = None;
        }
        // An agent plans, first on an empty board and then with its last words on it.
        ui.app.plan_with_agent(&ui.ctx.clone(), Default::default());
        ui.settle();
        let id = ui.app.planning.planners[0].task;
        for message in [Message::Step("long ".repeat(200)), Message::Say("Why? ".repeat(200)), Message::Done] {
            ui.app.hear(&ui.ctx.clone(), id, message);
            ui.settle();
        }
        ui.wait_for(|ui| ui.app.planning.planners[0].stage == crate::planner::Stage::Silent);
    }
}

#[test]
fn smoke_every_command_with_and_without_a_file() {
    for command in Command::ALL {
        for with_file in [false, true] {
            let mut ui = if with_file { Ui::new() } else { Ui::empty() };
            if with_file {
                ui.open("main.rs");
            }
            ui.app.run(&ui.ctx.clone(), *command);
            ui.settle();
        }
    }
}

#[test]
fn smoke_odd_documents_can_be_shown_and_edited() {
    let long_line = "x".repeat(20_000);
    let many_lines = "let x = 1; // hello\n".repeat(5_000);
    for text in ["", "\n", "\n\n\n", "日本語 🚀 é\u{301}\nنص", "\t\ta\tb", &long_line, &many_lines] {
        let mut ui = Ui::new();
        ui.write("odd.rs", text);
        ui.open("odd.rs");
        let end = text.chars().count();
        ui.go(end);
        ui.typing("z");
        assert_eq!(ui.text(), format!("{text}z"));
        ui.go(0);
        ui.press(Modifiers::NONE, Key::Tab);
        assert!(ui.text().ends_with('z'));
    }
}

// ---- Regression tests: does it still do the right thing?

#[test]
fn open_from_the_palette_edit_and_save() {
    let mut ui = Ui::new();
    ui.ctrl(Key::P);
    ui.typing("notes");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.titles(), ["notes.txt"]);
    ui.typing("new ");
    assert!(ui.app.active_doc().unwrap().dirty);
    assert_eq!(ui.disk("notes.txt"), "alpha\nbeta\nAlpha beta\n", "nothing is written before saving");
    ui.ctrl(Key::S);
    assert_eq!(ui.disk("notes.txt"), "new alpha\nbeta\nAlpha beta\n");
    assert!(!ui.app.active_doc().unwrap().dirty);
    assert_eq!(ui.message(), "Saved notes.txt");
}

#[test]
fn enter_tab_and_comment_keys_understand_code() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.go(11);
    ui.press(Modifiers::NONE, Key::Enter);
    ui.typing("x");
    assert!(ui.text().starts_with("fn main() {\n    x\n    let a"), "{:?}", ui.text());
    ui.press(Modifiers::NONE, Key::Tab);
    assert!(ui.text().contains("    x   \n"), "tab goes to the next stop: {:?}", ui.text());
    ui.press(Modifiers::SHIFT, Key::Tab);
    assert!(ui.text().contains("{\nx   \n"), "{:?}", ui.text());
    ui.ctrl(Key::Slash);
    assert!(ui.text().contains("{\n// x   \n"), "{:?}", ui.text());
}

#[test]
fn undo_and_redo_cover_typing_and_smart_edits() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    let original = ui.text();
    ui.go(0);
    ui.time += 5.0;
    ui.settle();
    ui.ctrl(Key::Slash);
    let commented = ui.text();
    assert_ne!(commented, original);
    ui.time += 5.0;
    ui.settle();
    ui.ctrl(Key::Z);
    assert_eq!(ui.text(), original);
    assert!(!ui.app.active_doc().unwrap().dirty, "back to what is on disk");
    ui.ctrl(Key::Y);
    assert_eq!(ui.text(), commented);
}

#[test]
fn find_counts_steps_and_wraps_without_touching_the_text() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    let before = ui.text();
    ui.ctrl(Key::F);
    ui.typing("alpha");
    assert!(ui.sees("2 results"));
    for (place, range) in [("1 of 2", 0..5), ("2 of 2", 11..16), ("1 of 2", 0..5)] {
        ui.press(Modifiers::NONE, Key::Enter);
        assert!(ui.sees(place), "{place}");
        assert_eq!(ui.cursor(), range);
    }
    ui.press(Modifiers::SHIFT, Key::Enter);
    assert_eq!(ui.cursor(), 11..16);
    assert_eq!(ui.text(), before);
    ui.typing("zz");
    assert!(ui.sees("No results"));
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.find.is_none(), "escape closes the find bar");
    ui.typing("!");
    assert_ne!(ui.text(), before, "the keyboard is back in the editor");
}

#[test]
fn find_results_follow_edits() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.ctrl(Key::F);
    ui.typing("alpha");
    ui.go(0);
    ui.typing("alpha ");
    assert_eq!(ui.app.find.as_ref().unwrap().hits.len(), 3);
}

#[test]
fn replacing_goes_one_by_one_or_all_at_once_and_can_be_undone() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    let before = ui.text();
    ui.keys_of(Command::Replace);
    ui.typing("alpha");
    ui.app.find.as_mut().unwrap().with = Some("gamma".into());
    ui.click("Replace");
    assert_eq!(ui.text(), before, "the first click only shows what is going to change");
    ui.click("Replace");
    assert_eq!(ui.text(), "gamma\nbeta\nAlpha beta\n");
    assert_eq!(ui.cursor(), 11..16, "and goes on");
    ui.click("Match Large and Small Letters");
    assert!(ui.sees("No results"));
    ui.click("Match Large and Small Letters");
    ui.app.find.as_mut().unwrap().query.text = "a".into();
    ui.settle();
    ui.click("Replace All");
    assert_eq!(ui.text(), "ggammammgamma\nbetgamma\ngammalphgamma betgamma\n");
    assert_eq!(ui.message(), "Replaced 6 places");
    ui.press(Modifiers::NONE, Key::Escape);
    ui.click("Close Find");
    ui.ctrl(Key::Z);
    assert_eq!(ui.text(), "gamma\nbeta\nAlpha beta\n");
    ui.keys_of(Command::Replace);
    let find = ui.app.find.as_mut().unwrap();
    (find.query.text, find.query.pattern) = ("(".into(), true);
    ui.settle();
    assert!(ui.sees("Not a pattern"));
    ui.click("Replace All");
    assert_eq!(ui.text(), "gamma\nbeta\nAlpha beta\n");
}

/// The words in the row under the search box.
fn found(ui: &Ui) -> Vec<String> {
    ui.app.search.found.iter().flat_map(|f| f.lines.iter().map(|l| format!("{}:{} {}", f.name, l.line + 1, l.text))).collect()
}

#[test]
fn the_whole_project_can_be_searched_and_changed() {
    let mut ui = Ui::new();
    ui.write(".gitignore", "secret/\n");
    ui.make("secret/a.txt", "alpha\n");
    ui.make("sub/windows.txt", "one\r\nALPHA two alpha\r\n");
    ui.make("sub/picture.png", "alpha\0");
    ui.open("main.rs");
    let doc = ui.app.active_doc().unwrap();
    doc.text.push_str("// alpha, not saved\n");
    doc.touch();
    ui.press(Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT, Key::F);
    ui.typing("alpha");
    wait(&mut ui);
    assert_eq!(found(&ui), ["main.rs:5 // alpha, not saved", "notes.txt:1 alpha", "notes.txt:3 Alpha beta", "sub/windows.txt:2 ALPHA two alpha"]);
    assert!(ui.sees("5 places in 3 files"));
    ui.click("Line 2: ALPHA two alpha");
    assert_eq!(ui.titles(), ["main.rs", "windows.txt"]);
    assert_eq!(ui.cursor(), 4..9, "the word is selected");

    ui.press(Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT, Key::H);
    ui.app.search.query.text = "alpha".into();
    ui.app.search.with = "omega".into();
    wait(&mut ui);
    ui.click("Replace in notes.txt");
    ui.click("Replace 3 Places");
    wait(&mut ui);
    assert_eq!(ui.disk("sub/windows.txt"), "one\r\nomega two omega\r\n", "line endings stay");
    assert_eq!(ui.disk("notes.txt"), "alpha\nbeta\nAlpha beta\n", "it had no tick");
    assert!(!ui.disk("main.rs").contains("omega"), "a page with changes is not saved behind somebody's back");
    assert!(ui.app.docs[0].text.contains("// omega, not saved"));
    assert_eq!(ui.app.docs[1].text, "one\nomega two omega\n", "the open page follows");
    ui.click("Undo");
    wait(&mut ui);
    assert_eq!(ui.disk("sub/windows.txt"), "one\r\nALPHA two alpha\r\n");
}

#[test]
fn all_projects_can_be_searched_together() {
    let mut ui = Ui::new();
    ui.make("Projects/Flu Watch/R/load.R", "x <- 1\nalpha <- 2\n");
    ui.make("Projects/Clinic Map/notes.md", "alpha and Alpha\n");
    ui.make("Projects/Clinic Map/data.txt", "beta\n");
    ui.look();
    ui.app.run(&ui.ctx.clone(), Command::ReplaceProject);
    ui.settle();
    ui.typing("alpha");
    wait(&mut ui);
    assert!(ui.sees("5 places in 3 files"), "{:?}", found(&ui));
    assert!(ui.sees_part("Replace 5 Places"));
    ui.click("Search all projects");
    wait(&mut ui);
    let home = |ui: &Ui| ui.app.search.found.iter().map(|f| format!("{}/{}", f.home.as_ref().map_or("", |h| &h.name), f.name)).collect::<Vec<_>>();
    let mut seen = home(&ui);
    assert!(seen[0].ends_with("/notes.txt") && !seen[0].contains("Projects/"), "the open project comes first: {seen:?}");
    seen.remove(0);
    seen.sort();
    assert_eq!(seen, ["Clinic Map/notes.md", "Flu Watch/R/load.R"], "each file once");
    assert!(ui.sees("5 places in 3 files of 3 projects") && ui.sees("Project Flu Watch"));
    assert!(!ui.sees_part("Replace 5"), "nothing is replaced in several projects at once");
    // Lines of one file fold, and a line of another project opens there.
    ui.click("notes.md, 2 places");
    assert!(!ui.sees("Line 1: alpha and Alpha"));
    ui.click("Line 2: alpha <- 2");
    assert_eq!((ui.titles(), ui.cursor()), (vec!["load.R".to_owned()], 7..12));
    assert!(ui.app.workspace.as_ref().is_some_and(|w| same_path(&w.root, &ui.dir.0.to_string_lossy())), "the project stays open");

    // A page that is not saved yet counts there as well.
    ui.typing("omega");
    ui.app.run(&ui.ctx.clone(), Command::SearchProject);
    assert!(ui.app.search.everywhere, "it is still about all projects");
    ui.app.search.query.text = "omega".into();
    wait(&mut ui);
    assert_eq!(home(&ui), ["Flu Watch/R/load.R"]);
    ui.app.run(&ui.ctx.clone(), Command::ReplaceProject);
    wait(&mut ui);
    assert!(!ui.app.search.everywhere && ui.app.search.replacing);
    for size in [vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(40.0, 40.0)] {
        ui.app.run(&ui.ctx.clone(), Command::SearchEverywhere);
        ui.size = size;
        ui.settle();
    }
}

#[test]
fn projects_can_be_searched_before_one_is_open() {
    let mut ui = Ui::empty();
    ui.make("Projects/Flu Watch/load.R", "alpha <- 2\n");
    ui.look();
    ui.press(CTRL_SHIFT, Key::F);
    assert!(ui.sees_part("Looks in 1 project."));
    ui.typing("alpha");
    wait(&mut ui);
    assert!(ui.sees("1 place in 1 file of 1 project") && !ui.sees("Search this project"));
    ui.click("Line 1: alpha <- 2");
    assert_eq!(ui.text(), "alpha <- 2\n");
    ui.app.run(&ui.ctx.clone(), Command::ReplaceProject);
    ui.settle();
    assert!(ui.sees_part("Open a folder first"));
}

/// A search waits until nobody types any more.
fn wait(ui: &mut Ui) {
    std::thread::sleep(Duration::from_millis(260));
    ui.settle();
}

#[test]
fn the_palette_leads_to_the_search() {
    let mut ui = Ui::new();
    ui.ctrl(Key::P);
    ui.typing("lib()");
    ui.click("Find “lib()” in All Files");
    wait(&mut ui);
    assert_eq!(found(&ui), ["src/lib.rs:1 pub fn lib() {}"]);
    ui.press(Modifiers::NONE, Key::Escape);
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.page_shown());
}

#[test]
fn two_pages_can_be_beside_each_other() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.open("main.rs");
    ui.go(3);
    ui.ctrl(Key::Backslash);
    let names = |ui: &Ui| { let title = |id: Option<u64>| ui.app.docs.iter().find(|d| Some(d.id) == id).map(|d| d.title()); (title(ui.app.beside), title(ui.app.active)) };
    let both = |a: &str, b: &str| (Some(a.to_owned()), Some(b.to_owned()));
    assert_eq!(names(&ui), both("main.rs", "main.rs"), "first the same one, to see two places of it");
    ui.typing("X");
    assert!(ui.text().starts_with("fn Xmain"), "the keyboard is in the new one");
    // Another file takes the place of the second one.
    ui.click("notes.txt");
    assert_eq!(names(&ui), both("main.rs", "notes.txt"));
    assert!(ui.app.right);
    // A click in the left one goes there.
    ui.click_at(pos2(400.0, 300.0));
    assert_eq!(names(&ui), both("notes.txt", "main.rs"));
    ui.typing("Y");
    assert!(ui.text().contains('Y') && ui.app.active_doc().unwrap().title() == "main.rs");
    ui.press(Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT, Key::Backslash);
    assert_eq!(names(&ui), both("main.rs", "notes.txt"));
    ui.typing("Z");
    assert!(ui.text().contains('Z'));
    // Closing one leaves the other.
    ui.ctrl(Key::Z);
    let id = ui.app.active.unwrap();
    ui.app.remove(id);
    ui.settle();
    assert_eq!(names(&ui), (None, Some("main.rs".into())));
    for size in [vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(40.0, 40.0)] {
        ui.ctrl(Key::Backslash);
        ui.size = size;
        ui.settle();
    }
}

#[test]
fn a_project_opens_the_way_it_was_left() {
    let mut ui = Ui::new();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.open("main.rs");
    ui.open("notes.txt");
    ui.open("src/lib.rs");
    ui.click("notes.txt");
    ui.go(7);
    ui.ctrl(Key::Backslash);
    ui.click("lib.rs");
    fs::remove_file(ui.dir.0.join("main.rs")).unwrap();
    ui.app.clear_desk();

    let root = ui.dir.0.to_string_lossy().into_owned();
    let start = |root: Option<&str>| {
        let mut again = Ui::empty();
        again.app.keep_safe(&again.ctx.clone(), &keep);
        match root {
            Some(root) => again.app.open_folder(&again.ctx.clone(), root.into()),
            None => again.app.open_last(&again.ctx.clone()),
        }
        again.settle();
        again
    };
    for from in [None, Some(root.as_str())] {
        let mut again = start(from);
        assert_eq!(again.titles(), ["notes.txt", "lib.rs"], "a file that is gone is not mentioned");
        assert_eq!(again.app.active_doc().unwrap().title(), "lib.rs");
        assert_eq!(again.app.beside, Some(again.app.docs[0].id));
        assert_eq!(again.app.docs[0].cursor, 6..6, "at the same line");
        again.app.clear_desk();
    }
    let mut again = Ui::empty();
    again.app.settings.reopen = false;
    again.app.keep_safe(&again.ctx.clone(), &keep);
    again.app.open_last(&again.ctx.clone());
    again.settle();
    assert!(again.app.workspace.is_none());
}

#[test]
fn work_that_was_not_saved_comes_back_after_a_crash() {
    let mut ui = Ui::new();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.open("notes.txt");
    ui.typing("precious ");
    ui.ctrl(Key::N);
    ui.typing("never saved");
    // Everything is safe after a second.
    std::thread::sleep(Duration::from_millis(1_050));
    ui.app.tend(&ui.ctx.clone());
    let root = ui.dir.0.to_string_lossy().into_owned();
    // The program disappears without a word.
    drop(std::mem::take(&mut ui.app.keeper));

    let mut again = Ui::empty();
    again.app.keep_safe(&again.ctx.clone(), &keep);
    again.settle();
    assert_eq!(again.app.docs.len(), 2);
    assert!(again.message().starts_with("Here are the 2 pages again that had not been saved: notes.txt, Untitled"), "{}", again.message());
    let text = again.app.docs.iter().map(|d| (d.text.lines().next().unwrap().to_owned(), d.dirty)).collect::<Vec<_>>();
    assert_eq!(text, [("precious alpha".to_owned(), true), ("never saved".to_owned(), true)]);
    // Somebody else has changed the file since. That is noticed as always.
    ui.write_elsewhere("notes.txt", "other\n");
    again.app.open_folder(&again.ctx.clone(), root);
    again.settle();
    again.click("notes.txt");
    again.ctrl(Key::S);
    assert!(matches!(again.app.dialog, Some(Dialog::Conflict(_))));
    again.app.dialog = None;
    // Saving or closing takes the copy away.
    let copies = || fs::read_dir(keep.join("Unsaved")).unwrap().flatten().flat_map(|f| fs::read_dir(f.path()).unwrap().flatten()).filter(|f| f.path().extension().is_some()).count();
    std::thread::sleep(Duration::from_millis(1_050));
    again.app.tend(&again.ctx.clone());
    assert_eq!(copies(), 2);
    for id in again.app.docs.iter().map(|d| d.id).collect::<Vec<_>>() {
        again.app.remove(id);
    }
    std::thread::sleep(Duration::from_millis(1_050));
    again.app.tend(&again.ctx.clone());
    assert_eq!(copies(), 0);
    again.app.clear_desk();
    assert_eq!(fs::read_dir(keep.join("Unsaved")).unwrap().count(), 0);
}

#[test]
fn go_to_line() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.ctrl(Key::G);
    ui.typing("3");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.sees("Line 3, Column 1"));
    ui.typing("//");
    assert!(ui.text().contains("\n//    let b"));
}

#[test]
fn closing_an_unsaved_file_asks_first() {
    let mut ui = Ui::new();
    let start = |ui: &mut Ui| {
        ui.open("notes.txt");
        ui.typing("X");
        ui.ctrl(Key::W);
        assert!(ui.sees("Save changes to notes.txt?"));
    };
    start(&mut ui);
    ui.click("Cancel");
    assert_eq!(ui.titles(), ["notes.txt"]);
    ui.ctrl(Key::W);
    ui.click("Don't Save");
    assert!(ui.titles().is_empty());
    assert!(ui.disk("notes.txt").starts_with("alpha"));
    start(&mut ui);
    ui.click("Save");
    assert!(ui.titles().is_empty(), "{:?}", ui.message());
    assert!(ui.disk("notes.txt").starts_with("Xalpha"));
}

#[test]
fn quitting_with_unsaved_files_asks_first() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.frame_with(vec![], true);
    assert!(!ui.commands.contains(&ViewportCommand::CancelClose), "nothing to save, so just quit");
    ui.typing("X");
    ui.open("main.rs");
    ui.typing("Y");
    ui.frame_with(vec![], true);
    assert!(ui.commands.contains(&ViewportCommand::CancelClose));
    ui.settle();
    assert!(ui.sees("Not saved yet: notes.txt, main.rs"));
    ui.click("Cancel");
    assert!(!ui.app.may_quit);
    ui.frame_with(vec![], true);
    ui.settle();
    ui.click("Save All");
    assert!(ui.app.may_quit);
    assert!(ui.disk("notes.txt").starts_with('X') && ui.disk("main.rs").starts_with('Y'));
}

#[test]
fn a_covered_window_works_on_and_asks_before_closing() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.covered(true);
    assert!(!ui.commands.contains(&ViewportCommand::CancelClose), "nothing to save, so just quit");
    ui.typing("X");
    let (ctx, id) = (ui.ctx.clone(), ui.app.active_doc().unwrap().id);
    ui.app.save(&ctx, id, false);
    let start = Instant::now();
    while ui.app.busy > 0 {
        assert!(start.elapsed() < Duration::from_secs(60), "saving did not finish");
        ui.covered(false);
    }
    assert!(!ui.app.has_unsaved(), "the page knows that it was saved");
    // Much later the window is on show again, and what was said meanwhile can still be read.
    ui.app.tell(&ctx, "Done while you were away");
    ui.time += 60.0;
    ui.frame(vec![]);
    assert!(ui.sees("Done while you were away"));

    ui.typing("Y");
    ui.covered(true);
    assert!(ui.commands.contains(&ViewportCommand::CancelClose));
    assert!(ui.commands.contains(&ViewportCommand::Focus), "the question comes to the front");
    ui.settle();
    assert!(ui.sees("Not saved yet: notes.txt"));
}

#[test]
fn quitting_without_saving_leaves_files_alone() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.typing("X");
    ui.frame_with(vec![], true);
    ui.settle();
    ui.click("Don't Save");
    assert!(ui.app.may_quit);
    assert!(ui.disk("notes.txt").starts_with("alpha"));
}

#[test]
fn a_file_changed_elsewhere_is_never_overwritten_silently() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.typing("mine ");
    ui.write_elsewhere("notes.txt", "theirs");
    ui.ctrl(Key::S);
    assert!(ui.sees("notes.txt changed on disk"));
    assert_eq!(ui.disk("notes.txt"), "theirs");
    ui.click("Cancel");
    ui.ctrl(Key::S);
    ui.click("Keep My Version");
    assert!(ui.disk("notes.txt").starts_with("mine alpha"));
    ui.typing("again ");
    ui.write_elsewhere("notes.txt", "theirs 2");
    ui.ctrl(Key::S);
    ui.click("Use the One on Disk");
    assert_eq!(ui.text(), "theirs 2");
    assert!(!ui.app.active_doc().unwrap().dirty);
}

#[test]
fn returning_to_the_window_picks_up_outside_changes() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.open("main.rs");
    ui.typing("unsaved ");
    ui.write_elsewhere("notes.txt", "fresh");
    ui.write_elsewhere("main.rs", "also fresh");
    ui.write("added.txt", "");
    ui.frame(vec![Event::WindowFocused(true)]);
    ui.settle();
    assert!(ui.text().starts_with("unsaved fn main"), "unsaved work is kept");
    assert_eq!(ui.app.docs[0].text, "fresh");
    assert!(ui.sees("added.txt"));
}

#[test]
fn browse_folders_with_the_mouse() {
    let mut ui = Ui::new();
    assert!(!ui.sees("lib.rs"));
    ui.click("src");
    ui.click("lib.rs");
    assert_eq!(ui.text(), "pub fn lib() {}\n");
    ui.click("src");
    assert!(!ui.nodes.iter().any(|(l, r)| l == "lib.rs" && r.right() < 250.0));
    ui.click("main.rs");
    ui.click("Close lib.rs");
    assert_eq!(ui.titles(), ["main.rs"]);
}

#[test]
fn create_files_and_folders() {
    let mut ui = Ui::new();
    ui.click("Add");
    ui.click("New File…");
    ui.typing("fresh.py");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.titles(), ["fresh.py"], "{}", ui.message());
    assert_eq!(ui.disk("fresh.py"), "");
    ui.click("Add");
    ui.click("New Folder…");
    ui.typing("things");
    ui.click("Create");
    assert!(ui.dir.0.join("things").is_dir());
    ui.click("Add");
    ui.click("New File…");
    ui.typing("main.rs");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.message(), "Something with that name already exists");
    assert!(ui.disk("main.rs").starts_with("fn main"));
}

#[test]
fn the_same_file_opens_only_once_and_tabs_cycle() {
    let mut ui = Ui::new();
    for name in ["main.rs", "notes.txt", "main.rs"] {
        ui.open(name);
    }
    assert_eq!(ui.titles(), ["main.rs", "notes.txt"]);
    let active = |ui: &mut Ui| ui.app.active_doc().unwrap().title();
    assert_eq!(active(&mut ui), "main.rs");
    ui.ctrl(Key::Tab);
    assert_eq!(active(&mut ui), "notes.txt");
    ui.ctrl(Key::Tab);
    assert_eq!(active(&mut ui), "main.rs");
    assert_eq!(ui.text(), ui.disk("main.rs"), "switching tabs types nothing");
}

#[test]
fn switching_tabs_keeps_the_cursor_and_the_keyboard() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.go(5);
    ui.open("main.rs");
    ui.ctrl(Key::Tab);
    ui.typing("!");
    assert!(ui.text().starts_with("alpha!\n"), "{:?}", ui.text());
}

#[test]
fn line_endings_can_be_switched_and_are_saved() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.click("LF");
    assert!(ui.app.active_doc().unwrap().dirty);
    ui.ctrl(Key::S);
    assert_eq!(ui.disk("notes.txt"), "alpha\r\nbeta\r\nAlpha beta\r\n");
    assert!(ui.sees("CRLF"));
}

#[test]
fn problems_are_explained() {
    let mut ui = Ui::new();
    fs::write(ui.dir.0.join("photo.bin"), [0, 159, 146, 150]).unwrap();
    ui.open("photo.bin");
    assert!(ui.message().ends_with("it is not UTF-8 text"), "{}", ui.message());
    ui.open("missing.txt");
    assert!(ui.message().starts_with("Could not open"));
    assert!(ui.titles().is_empty());
    ui.app.open_folder(&ui.ctx.clone(), "no such folder".into());
    ui.settle();
    assert!(ui.message().starts_with("Could not open the folder"));
    assert!(ui.app.workspace.is_some(), "the current folder stays open");
}

#[test]
fn new_files_ask_where_to_go() {
    let mut ui = Ui::new();
    ui.ctrl(Key::N);
    ui.typing("hello");
    ui.ctrl(Key::S);
    let id = ui.app.active.unwrap();
    assert_eq!(ui.asked_for(), Some(Pick::SaveAs(id)));
    assert_eq!(ui.text(), "hello");
    // The name is selected without its ending, so typing replaces it.
    ui.typing("greeting");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!((ui.disk("greeting.txt").as_str(), ui.titles()), ("hello", vec!["greeting.txt".to_owned()]));
    assert!(ui.app.picker.is_none() && !ui.app.has_unsaved());
}

#[test]
fn every_page_can_be_reached_from_the_side() {
    let mut ui = Ui::new();
    for height in [360.0, 460.0, 600.0, 800.0, 1400.0] {
        ui.size.y = height;
        ui.settle();
        let mut top = 0.0;
        for page in ["README.md", "All Projects", "Board", "Guide", "Git", "Explorer", "Memory Alpha", "Integrations"] {
            let Some((_, rect)) = ui.nodes.iter().find(|(l, _)| l == page) else {
                assert_eq!(page, "README.md", "{height}: {:?}", ui.nodes);
                continue;
            };
            assert!(rect.top() >= top && rect.bottom() <= height, "{page} at {rect:?} in a window of {height}");
            top = rect.bottom() - 0.1;
        }
    }
}

#[test]
fn new_files_count_from_one() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.ctrl(Key::N);
    ui.ctrl(Key::N);
    assert_eq!(ui.titles(), ["notes.txt", "Untitled 1", "Untitled 2"]);
    // A number is free again when its page is closed.
    let first = ui.app.docs[1].id;
    ui.app.close(first);
    ui.ctrl(Key::N);
    assert_eq!(ui.titles(), ["notes.txt", "Untitled 2", "Untitled 1"]);
}

#[test]
fn the_ring_dials_once_and_any_key_skips_it() {
    let mut ui = Ui::empty();
    ui.app.settings.animations = true;
    let folder = ui.dir.0.to_string_lossy().into_owned();
    for skip in [false, true] {
        ui.app.open_folder(&ui.ctx.clone(), folder.clone());
        while ui.app.dial.is_none() {
            ui.frame(vec![]);
        }
        let start = ui.time;
        ui.frame(vec![]);
        if skip {
            let key = Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
            ui.frame(vec![key]);
            assert!(ui.app.dial.is_none());
        } else {
            ui.settle();
            assert!((1.2..2.0).contains(&(ui.time - start)), "took {}", ui.time - start);
        }
        ui.settle();
    }
}

#[test]
fn hiding_files_and_changing_text_size_are_remembered() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.ctrl(Key::B);
    assert!(!ui.sees("notes.txt"));
    ui.ctrl(Key::B);
    assert!(ui.sees("notes.txt"));
    ui.ctrl(Key::Equals);
    assert_eq!(ui.app.settings.font_size, 15.0);
    assert_eq!(ui.app.settings.recent.len(), 1);
}

#[test]
fn quick_steps_through_results_do_not_get_stuck() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.ctrl(Key::F);
    ui.typing("a");
    for _ in 0..3 {
        ui.app.find_step(true);
    }
    ui.settle();
    assert_eq!(ui.app.find.as_ref().unwrap().current, Some(2));
}

#[test]
fn the_command_list_runs_commands_with_the_keyboard() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.press(Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT, Key::P);
    assert!(ui.sees("Go to Line…") && !ui.sees("Show All Commands"));
    ui.typing("larger");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.app.settings.font_size, 15.0);
    assert!(ui.app.palette.is_none());
    ui.typing("!");
    assert!(ui.text().starts_with('!'), "the keyboard is back in the editor");
}

#[test]
fn errors_name_the_file_and_lead_with_what_matters() {
    let mut ui = Ui::new();
    ui.open("missing.txt");
    assert!(ui.message().starts_with("Could not open missing.txt: ") && !ui.message().contains("os error"), "{}", ui.message());
}

#[test]
fn switching_between_palettes_keeps_typing_in_the_right_place() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.ctrl(Key::P);
    ui.ctrl(Key::G);
    ui.typing("2");
    assert_eq!(ui.app.palette.as_ref().unwrap().query, ":2");
}

#[test]
fn appearance_follows_the_choice_and_is_remembered() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    for (command, theme) in [(Command::DarkAppearance, egui::Theme::Dark), (Command::LightAppearance, egui::Theme::Light)] {
        ui.app.run(&ui.ctx.clone(), command);
        ui.settle();
        assert_eq!(ui.ctx.theme(), theme);
    }
    assert_eq!(ui.app.settings.appearance, Appearance::Light);
}

#[test]
fn markdown_wraps_and_is_edited_like_any_other_file() {
    let mut ui = Ui::new();
    let long = "word ".repeat(200);
    ui.write("page.md", &format!("# Title\n\n{long}\nlast **bold** line\n"));
    ui.open("page.md");
    ui.click(&format!("Write in the text of the page ({})", crate::view::keys(Command::ReadOrWrite)));
    assert!(ui.nodes.iter().any(|(l, _)| l.contains("Markdown") && l.contains("205 words")));
    ui.ctrl(Key::F);
    ui.typing("last");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.sees("1 of 1"));
    assert!(ui.sees("Line 4, Column 5"), "wrapped rows do not count as lines");
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing("final");
    assert!(ui.text().ends_with("\nfinal **bold** line\n"));
}

#[test]
fn menus_and_the_search_field_work_with_the_mouse() {
    let mut ui = Ui::new();
    ui.click("More");
    ui.click(&format!("New File {}", crate::view::keys(Command::NewFile)));
    assert_eq!(ui.app.docs.len(), 1);
    ui.click("Search Files and Commands");
    ui.typing("lib");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.text(), "pub fn lib() {}\n");
}

#[test]
fn everything_in_a_menu_can_be_reached_in_a_low_window() {
    let last = |ui: &Ui| ui.nodes.iter().rfind(|(l, _)| l.starts_with(Command::Commands.label())).map(|n| n.1).expect("the last command is there");
    for size in [vec2(720.0, 460.0), vec2(720.0, 300.0), vec2(1280.0, 800.0)] {
        let mut ui = Ui::new();
        ui.size = size;
        ui.settle();
        ui.click("More");
        let button = ui.nodes.iter().find(|(l, _)| l == "More").unwrap().1;
        assert!(last(&ui).bottom() > size.y - 20.0, "it does not fit in {size}, or this test proves nothing");
        // An arrow says that there is more, and leads there while the pointer is on it.
        assert!(!ui.sees("More Above"));
        let arrow = ui.nodes.iter().find(|(l, _)| l == "More Below").unwrap().1.center();
        ui.frame(vec![Event::PointerMoved(arrow)]);
        for _ in 0..400 {
            ui.frame(vec![]);
        }
        assert!(last(&ui).bottom() < size.y, "{} in {size}", last(&ui));
        assert!(ui.sees("More Above") && !ui.sees("More Below"));
        ui.press(Modifiers::NONE, Key::Escape);
        ui.click("More");

        // With the wheel, over the menu.
        ui.frame(vec![Event::PointerMoved(pos2(last(&ui).center().x, button.bottom() + 80.0))]);
        for _ in 0..60 {
            ui.frame(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -40.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE }]);
        }
        ui.rest();
        let place = last(&ui);
        assert!(place.top() > button.bottom() && place.bottom() < size.y, "{place} in {size}");
        ui.click_at(place.center());
        assert!(ui.app.palette.is_some(), "and it works there");

        // With the arrow keys. Up goes to the end of the menu.
        ui.press(Modifiers::NONE, Key::Escape);
        ui.click("More");
        ui.press(Modifiers::NONE, Key::ArrowUp);
        ui.rest();
        assert!(last(&ui).bottom() < size.y, "{} in {size}", last(&ui));
        let chosen = ui.ctx.memory(|m| m.focused()).and_then(|id| ui.ctx.read_response(id)).map(|r| (r.rect, r.sense));
        ui.press(Modifiers::NONE, Key::Enter);
        assert!(ui.app.palette.is_some(), "{chosen:?}, not {} in {size}", last(&ui));
    }
}

#[test]
fn files_and_agents_make_room_for_each_other_in_a_narrow_window() {
    let mut ui = Ui::new();
    ui.size = vec2(760.0, 500.0);
    ui.settle();
    assert!(ui.sees("Hide Files") && !ui.sees("Hide Agents"));
    ui.click("Show Agents");
    assert!(ui.sees("Hide Agents") && !ui.sees("Hide Files"));
    ui.click("Show Files");
    assert!(ui.sees("Hide Files") && !ui.sees("Hide Agents"));
    ui.size = vec2(1280.0, 800.0);
    ui.settle();
    ui.click("Show Agents");
    assert!(ui.sees("Hide Files") && ui.sees("Hide Agents"));
}

// ---- Agents

#[test]
fn without_a_connection_nothing_pretends_to_work() {
    let mut ui = Ui::new();
    assert!(ui.sees("Connect Agents…") && !ui.sees("Send"));
    ui.app.agents.draft = "hello".into();
    ui.app.ask(&ui.ctx.clone());
    assert!(ui.app.agents.tasks.is_empty() && ui.app.agents.outbox.is_empty());
}

#[test]
fn asking_without_an_agent_shows_how_to_switch_one_on() {
    let mut ui = Ui::with_worker(|_, _, say| say(crate::worker::pretend::text("Hello")));
    ui.size = vec2(1280.0, 1100.0);
    let dir = TempDir::new();
    ui.app.agents.connected.clear();
    ui.app.outside.computer = Some(crate::connect::tests::made_up(&dir));
    ui.app.look_for_agents(&ui.ctx.clone());
    ui.wait_for(|ui| ui.sees("Claude Code: Ready to use"));
    // Connected for the terminal only, which is easy to take for the switch.
    ui.click("Connect Agents…");
    ui.click("Connect Claude Code");
    ui.wait_for(|ui| ui.sees("Claude Code: Connected"));
    ui.click("Done");
    assert!(ui.sees("Claude Code: Connected elsewhere") && !ui.sees("Send"));
    ui.ctrl(Key::L);
    assert!(ui.sees("Use Claude Code in this window"), "the command leads to the switch: {:?}", ui.nodes);
    ui.click("Use Claude Code in this window");
    ui.click("Done");
    assert!(ui.has_keyboard(crate::agent_view::ask_id()), "one can write at once");
    ui.typing("Hi");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.answered();
    assert!(ui.sees("Hello"));
}

#[test]
fn asking_without_a_folder_says_what_is_missing() {
    let mut ui = Ui::empty();
    ui.settle();
    ui.ctrl(Key::L);
    assert_eq!(ui.message(), "Open a folder first");
    assert!(ui.app.dialog.is_none());
}

#[test]
fn asking_beside_an_agent_from_a_terminal_starts_a_new_conversation() {
    let mut ui = Ui::new();
    let root = ui.dir.0.to_string_lossy().into_owned();
    ui.letter(&root, What::File { name: "new.txt".into(), text: "1\n".into() });
    ui.app.agents.current = Some(ui.app.agents.tasks[0].id);
    ui.app.agents.connected = vec![Agent::Claude];
    ui.settle();
    assert!(!ui.sees("Send"), "nobody can write to that one here");
    ui.ctrl(Key::L);
    assert!(ui.sees("Send") && ui.has_keyboard(crate::agent_view::ask_id()));
}

#[test]
fn asking_right_after_the_start_waits_for_the_search() {
    let mut ui = Ui::new();
    ui.app.settings.inside = vec![Agent::Claude];
    ui.ctrl(Key::L);
    assert!(ui.app.dialog.is_none(), "it is switched on already");
    ui.app.agents.connected = vec![Agent::Claude];
    ui.settle();
    assert!(ui.has_keyboard(crate::agent_view::ask_id()));
}

#[test]
fn ask_an_agent_and_follow_its_answer() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.ask("Rename a to count");
    assert_eq!(ui.asked(), [(1, Agent::Claude, "Rename a to count", false)]);
    assert!(ui.app.agents.working() && ui.sees("Claude Code is working"));
    assert!(ui.text().starts_with("fn main() {\n    let a"), "what you ask is not typed into the file");
    ui.hear(Message::Say("One ".into()));
    ui.hear(Message::Say("moment.".into()));
    ui.hear(Message::Step("Read main.rs".into()));
    ui.hear(Message::Done);
    let task = &ui.app.agents.tasks[0];
    let expected = [Entry::You("Rename a to count".into()), Entry::Step("Knows that you have main.rs open".into()), Entry::Agent("One moment.".into()), Entry::Step("Read main.rs".into())];
    assert_eq!(task.entries, expected);
    assert!(!ui.app.agents.working() && ui.sees("One moment."));

    // A reply goes to the same task, a new task can go to another agent.
    ui.ask("Thanks");
    ui.click("Stop");
    assert_eq!(ui.app.agents.outbox.last(), Some(&Request::Stop { task: 1 }));
    ui.click("New Task");
    ui.click("Claude Code");
    ui.click("GitHub Copilot");
    ui.typing("Second");
    ui.click("Send");
    assert_eq!(ui.asked().last(), Some(&(2, Agent::Copilot, "Second", false)));
    ui.click("Rename a to count");
    assert_eq!(ui.app.agents.current, Some(1));
}

#[test]
fn an_agent_changes_nothing_until_it_is_accepted() {
    let mut ui = Ui::new();
    let before = ui.disk("notes.txt");
    ui.ask("Improve my notes");
    ui.propose("notes.txt", "better\n");
    ui.propose("docs/deep/new.md", "# New\n");
    ui.propose("main.rs", "fn main() {}\n");
    ui.hear(Message::Done);
    assert_eq!(ui.disk("notes.txt"), before);
    assert!(!ui.dir.0.join("docs").exists());
    ui.click("Review 3 Changes");
    ui.click("Reject main.rs");
    assert_eq!(ui.disk("notes.txt"), before);
    ui.click("Accept notes.txt");
    assert_eq!(ui.disk("notes.txt"), "better\n");
    ui.click("Accept new.md");
    assert_eq!(ui.disk("docs/deep/new.md"), "# New\n");
    assert!(ui.disk("main.rs").contains("let a = 1;"), "rejected changes stay out");
    assert_eq!(ui.verdicts(), [Verdict::Accepted, Verdict::Accepted, Verdict::Rejected]);
    assert!(ui.titles().is_empty(), "accepting does not open files");
    assert!(ui.sees("You have decided on every change."));
}

#[test]
fn accepting_everything_keeps_line_endings_and_updates_open_files() {
    let mut ui = Ui::new();
    ui.write("windows.txt", "a\r\nb\r\n");
    ui.open("notes.txt");
    ui.typing("unsaved ");
    ui.ask("Do both");
    ui.propose("windows.txt", "a\nB\n");
    let mine = ui.text();
    ui.propose("notes.txt", &mine.replace("beta", "gamma"));
    ui.app.run(&ui.ctx.clone(), Command::ReviewChanges);
    ui.settle();
    ui.click("Accept All");
    assert_eq!(ui.disk("windows.txt"), "a\r\nB\r\n");
    assert_eq!(ui.disk("notes.txt"), "unsaved alpha\ngamma\nAlpha gamma\n");
    assert_eq!(ui.text(), "unsaved alpha\ngamma\nAlpha gamma\n");
    assert!(!ui.app.active_doc().unwrap().dirty);
}

#[test]
fn accepting_never_overwrites_newer_work() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.ask("Change both");
    ui.propose("main.rs", "fn main() {}\n");
    ui.propose("notes.txt", "theirs\n");
    ui.propose("new.txt", "theirs\n");
    ui.write("notes.txt", "mine, written later\n");
    ui.write("new.txt", "mine too\n");
    ui.go(0);
    ui.typing("// mine");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.app.run(&ui.ctx.clone(), Command::ReviewChanges);
    ui.settle();
    for name in ["main.rs", "notes.txt", "new.txt"] {
        ui.click(&format!("Accept {name}"));
        assert!(ui.message().starts_with(&format!("{name} has changed since")), "{}", ui.message());
    }
    assert!(ui.text().starts_with("// mine\nfn main() {\n    let a"));
    assert_eq!(ui.disk("notes.txt"), "mine, written later\n");
    assert_eq!(ui.disk("new.txt"), "mine too\n");
    assert_eq!(ui.verdicts(), [Verdict::Rejected; 3]);
    assert!(ui.answers().iter().all(|a| matches!(a, Answer::Failed(why) if why.contains("Read it again"))), "the agent learns why");
}

#[test]
fn an_agent_cannot_reach_outside_the_folder() {
    let mut ui = Ui::new();
    ui.ask("Escape");
    ui.propose("../outside.txt", "x");
    ui.propose("src/../../outside.txt", "x");
    let elsewhere = std::env::temp_dir().join("outside.txt").to_string_lossy().into_owned();
    ui.propose(&elsewhere, "x");
    assert!(ui.app.agents.tasks[0].changes.is_empty());
    assert_eq!(ui.answers(), vec![Answer::Failed("This file is not inside the project.".into()); 3]);
}

#[test]
fn a_task_stays_with_its_folder() {
    let mut ui = Ui::new();
    ui.ask("Change the notes");
    let task = ui.app.agents.current;
    let other = TempDir::new();
    fs::write(other.0.join("notes.txt"), "other").unwrap();
    ui.app.open_folder(&ui.ctx.clone(), other.0.to_string_lossy().into());
    ui.settle();
    assert_eq!(ui.app.agents.current, None, "every project has its own task on show");
    ui.app.agents.current = task;
    ui.propose("notes.txt", "better\n");
    ui.app.run(&ui.ctx.clone(), Command::ReviewChanges);
    ui.settle();
    ui.click("Accept notes.txt");
    assert_eq!(ui.disk("notes.txt"), "better\n");
    assert_eq!(fs::read_to_string(other.0.join("notes.txt")).unwrap(), "other");
}

#[test]
fn jumping_scrolls_sideways_only_when_it_has_to() {
    let mut ui = Ui::new();
    let text = format!("{}{}\n{}end\n", "x\n".repeat(200), "word ".repeat(12), "long ".repeat(100));
    ui.write("wide.txt", &text);
    ui.open("wide.txt");
    let left = |ui: &Ui| ui.nodes.iter().find(|(l, _)| *l == text).expect("the page is on screen").1.left();
    let start = left(&ui);
    ui.go(400 + 55);
    ui.time += 2.0;
    ui.settle();
    assert_eq!(left(&ui), start, "the start of the line stays in view");
    ui.go(text.len() - 2);
    ui.time += 2.0;
    ui.settle();
    assert!(left(&ui) < start - 500.0, "the end of a long line comes into view");
}

// ---- Running R and Python

const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..CTRL };

#[test]
fn ctrl_enter_runs_statement_after_statement() {
    let mut ui = Ui::new();
    let text = "# start\nf(1,\n  2)\n\ng(3)\n";
    ui.echo(Language::R, "a.R", text);
    ui.press(CTRL, Key::Enter);
    ui.finish();
    assert_eq!(ui.printed(), ["part <\nf(1,\n  2)>"], "the empty line in front keeps line numbers right");
    assert_eq!(ui.cursor(), 19..19, "the cursor went on to g(3)");
    ui.press(CTRL, Key::Enter);
    ui.finish();
    assert!(ui.printed()[1].ends_with("g(3)>"));
    ui.press(CTRL, Key::Enter);
    ui.finish();
    assert_eq!(ui.message(), "There is no code below the cursor");
    assert_eq!(ui.printed().len(), 2);
    assert_eq!(ui.text(), text, "nothing was typed into the file");
    assert!(ui.sees("part <\nf(1,\n  2)>"), "the result is on screen");
}

#[test]
fn a_selection_or_the_whole_file_can_run_without_saving() {
    let mut ui = Ui::new();
    ui.echo(Language::Python, "a.py", "def f():\n    a = 1\n    return a\n");
    let doc = ui.app.active_doc().unwrap();
    doc.jump = Some(13..18);
    ui.settle();
    ui.press(CTRL, Key::Enter);
    ui.finish();
    assert_eq!(ui.cursor(), 13..18, "the selection stays");
    ui.go(0);
    ui.typing("#");
    ui.press(CTRL_SHIFT, Key::Enter);
    ui.finish();
    assert_eq!(ui.printed(), ["part <\na = 1>", "file <#def f():\n    a = 1\n    return a\n>"]);
    assert!(ui.sees("All of a.py"));
    assert!(ui.disk("a.py").starts_with("def"), "running does not save");
    ui.click("Run File");
    ui.finish();
    assert_eq!(ui.printed().len(), 3);
}

#[test]
fn a_program_is_only_started_after_asking() {
    let mut ui = Ui::new();
    ui.write("a.R", "1 + 1\n");
    ui.open("a.R");
    ui.press(CTRL, Key::Enter);
    // What is offered depends on this computer, but something always is.
    assert!(matches!(&ui.app.dialog, Some(Dialog::Start(s)) if s.language == Language::R && s.code.len() == 1));
    assert!(ui.app.sessions.is_empty());
    ui.click("Cancel");
    assert!(ui.app.dialog.is_none() && ui.app.sessions.is_empty() && ui.app.settings.programs.is_empty());

    // A file that is no program at all, so that nothing starts here either.
    let program = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").to_owned();
    let offer = |ui: &mut Ui| {
        ui.app.dialog = None;
        ui.app.offer(Starting { language: Language::R, programs: vec!["other".into(), program.clone()], chosen: 0, host: None, typed: String::new(), code: Vec::new() });
        ui.settle();
    };
    offer(&mut ui);
    assert!(ui.sees("other") && ui.sees(&program), "the full path is on screen");
    ui.click(&program);
    ui.click("Use This One");
    assert!(ui.app.dialog.is_none() && ui.app.sessions.is_empty(), "choosing alone starts nothing");
    ui.go(0);
    ui.press(CTRL, Key::Enter);
    ui.finish();
    assert!(ui.app.dialog.is_none(), "the choice is remembered for this folder");
    assert!(ui.printed()[0].starts_with("R could not be started: "), "{:?}", ui.printed());
    offer(&mut ui);
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.dialog.is_none());
}

#[test]
fn enter_agrees_but_holding_it_down_does_not() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    let before = ui.text();
    let enter = |pressed, modifiers| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers };
    // The keys that ran the code are still down when the question appears, and Ctrl is let go first.
    ui.frame(vec![enter(true, CTRL)]);
    ui.app.offer(Starting { language: Language::R, programs: vec!["missing".into()], chosen: 0, host: None, typed: String::new(), code: Vec::new() });
    ui.settle();
    ui.frame(vec![enter(true, CTRL)]);
    ui.frame(vec![enter(true, Modifiers::NONE)]);
    assert!(ui.app.dialog.is_some());
    ui.frame(vec![enter(false, Modifiers::NONE)]);
    ui.frame(vec![enter(true, Modifiers::NONE)]);
    assert!(ui.app.dialog.is_none());
    ui.settle();
    assert_eq!(ui.text(), before);
}

#[test]
fn a_missing_language_is_explained_and_can_be_pointed_at() {
    let mut ui = Ui::new();
    ui.write("a.py", "1\n");
    ui.open("a.py");
    ui.app.offer(Starting { language: Language::Python, programs: Vec::new(), chosen: 0, host: None, typed: String::new(), code: Vec::new() });
    ui.settle();
    assert!(ui.sees("Python was not found on this computer"));
    ui.click("Choose Program…");
    assert_eq!(ui.asked_for(), Some(Pick::Program(Language::Python)));
    ui.make("tools/python-here", "");
    let folder = ui.at("tools");
    ui.app.browse(&ui.ctx.clone(), Which::Sheet, folder);
    ui.settle();
    ui.click("python-here");
    ui.click("Choose");
    assert!(ui.sees(&ui.at("tools/python-here").replace('/', std::path::MAIN_SEPARATOR_STR)) && ui.sees("Use This One"), "{:?}", ui.nodes);
}

#[test]
fn the_prompt_runs_code_and_remembers_it() {
    let mut ui = Ui::new();
    ui.echo(Language::R, "a.R", "x\n");
    ui.press(CTRL, Key::Backtick);
    ui.typing("one");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.typing("two");
    ui.press(CTRL, Key::Enter);
    ui.finish();
    assert_eq!(ui.printed(), ["part <one>", "part <two>"]);
    ui.press(Modifiers::NONE, Key::ArrowUp);
    ui.press(Modifiers::NONE, Key::ArrowUp);
    ui.press(Modifiers::NONE, Key::ArrowUp);
    assert_eq!(ui.app.results.prompt, "one");
    ui.typing("!");
    assert_eq!(ui.app.results.prompt, "one!", "typing goes on at the end");
    ui.press(Modifiers::NONE, Key::ArrowDown);
    assert_eq!(ui.app.results.prompt, "two");
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing("z");
    assert_eq!(ui.text(), "zx\n", "escape leads back to the page");
    ui.press(CTRL, Key::Backtick);
    assert!(!ui.sees("Hide Results"));
}

#[test]
fn ctrl_enter_in_the_ask_box_sends_instead_of_running() {
    let mut ui = Ui::new();
    ui.echo(Language::R, "a.R", "x\n");
    ui.app.agents.connected = vec![Agent::Claude];
    ui.app.run(&ui.ctx.clone(), Command::AskAgent);
    ui.settle();
    ui.typing("hello");
    ui.press(CTRL, Key::Enter);
    assert_eq!(ui.app.agents.tasks.len(), 1);
    assert!(ui.printed().is_empty());
}

#[test]
fn stop_restart_and_clear() {
    let mut ui = Ui::new();
    ui.echo(Language::Python, "a.py", "wait\nnext\n");
    ui.press(CTRL, Key::Enter);
    assert!(ui.app.code_is_running() && !ui.sees("Run File"));
    ui.click("Stop");
    ui.finish();
    assert_eq!(ui.printed(), ["Stopped"]);
    ui.press(CTRL, Key::Enter);
    ui.finish();
    assert_eq!(ui.printed().len(), 2, "the session goes on");
    ui.click("Restart");
    assert_eq!(ui.printed()[2], "Python starts again with the next run, without your variables.");
    ui.click("Clear");
    assert!(ui.printed().is_empty());
}

#[test]
fn sessions_end_with_their_folder() {
    let mut ui = Ui::new();
    ui.echo(Language::R, "a.R", "x\n");
    let own = ui.dir.0.to_string_lossy().into_owned();
    ui.app.open_folder(&ui.ctx.clone(), own);
    ui.settle();
    assert_eq!(ui.app.sessions.len(), 1, "opening the same folder again changes nothing");
    let other = TempDir::new();
    ui.app.open_folder(&ui.ctx.clone(), other.0.to_string_lossy().into());
    ui.settle();
    assert!(ui.app.sessions.is_empty(), "another project has its own");
    for left in [1, 0] {
        ui.app.run(&ui.ctx.clone(), Command::CloseFolder);
        ui.settle();
        assert_eq!(ui.app.sessions.len(), left);
    }
}

#[test]
fn files_that_cannot_run_say_why() {
    let mut ui = Ui::new();
    ui.press(CTRL, Key::Enter);
    assert_eq!(ui.message(), "Open an R or Python file to run it");
    ui.open("main.rs");
    ui.press(CTRL, Key::Enter);
    assert_eq!(ui.message(), "Rust runs as a whole. Press Ctrl+Shift+Enter");
    ui.press(CTRL_SHIFT, Key::Enter);
    assert_eq!(ui.message(), "To run this file, open the folder with its Cargo.toml");
    assert!(ui.text().starts_with("fn main() {\n    let a"), "no line break is typed instead");
    assert!(!ui.sees("Run File"));
    ui.ctrl(Key::N);
    ui.press(CTRL_SHIFT, Key::Enter);
    assert!(ui.message().starts_with("Save the file as .R or .py first"));
}

#[test]
fn a_recorded_r_session_looks_right_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let mut ui = Ui::new();
        ui.write("analysis.R", include_str!("../assets/run/samples/analysis.R"));
        ui.open("analysis.R");
        let folder = ui.dir.0.to_string_lossy().into_owned();
        ui.app.sessions.push(recording::play(folder, || {}));
        ui.size = size;
        ui.settle();
        for _ in 0..4 {
            ui.press(CTRL, Key::Enter);
            ui.finish();
        }
        assert!(ui.printed()[1].starts_with("(Intercept)"), "{:?}", ui.printed());
        if size.y > 500.0 {
            let left = |start: &str| ui.nodes.iter().find(|(l, r)| l.starts_with(start) && r.top() > 200.0).unwrap().1.left();
            // The code is on the page, too.
            let lowest = |start: &str| ui.nodes.iter().filter(|(l, _)| l.starts_with(start)).max_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap().1.left();
            assert_eq!(left("(Intercept)"), lowest("round(coef"), "results line up with their code");
        }
        let doc = ui.app.active_doc().unwrap();
        let text = doc.text.clone();
        doc.jump = Some(text.find("plot(").unwrap()..text.find("\n\nmean").unwrap());
        ui.settle();
        ui.press(CTRL, Key::Enter);
        ui.finish();
        assert_eq!(ui.printed().last().map(String::as_str), Some("a picture"));
        if size.y > 500.0 {
            ui.click("Plot");
            assert!(ui.sees("Large Plot"));
            ui.press(Modifiers::NONE, Key::Escape);
            assert!(!ui.sees("Large Plot") && ui.sees("4.6.2"));
            let bottom = ui.nodes.iter().filter(|(l, _)| l == "Plot").map(|(_, r)| r.bottom()).next().unwrap();
            assert!(bottom <= size.y, "the newest result is in view");
        }
        let id = editor::id(ui.app.active_doc().unwrap());
        assert!(ui.ctx.memory(|m| m.has_focus(id)), "the keyboard stays on the page at {size:?}");
        assert!(ui.app.sessions[0].runs.iter().all(|r| r.state == State::Done));
    }
}

#[test]
fn the_keyboard_goes_where_it_is_expected() {
    let mut ui = Ui::new();
    ui.open("notes.txt");
    ui.typing("a");
    ui.ctrl(Key::W);
    ui.click("Cancel");
    ui.typing("b");
    assert!(ui.text().starts_with("abalpha"), "back to the page after a dialog: {:?}", ui.text());

    // Commands that lead somewhere else, chosen from the list.
    ui.app.agents.connected = vec![Agent::Claude];
    let choose = |ui: &mut Ui, name: &str| {
        ui.press(CTRL_SHIFT, Key::P);
        ui.typing(name);
        ui.press(Modifiers::NONE, Key::Enter);
        ui.typing("x");
    };
    choose(&mut ui, "find in");
    assert_eq!(ui.app.find.as_ref().unwrap().query.text, "x");
    choose(&mut ui, "ask an");
    assert_eq!(ui.app.agents.draft, "x");
    ui.app.results.language = Some(Language::R);
    choose(&mut ui, "hide results");
    assert_eq!(ui.app.results.prompt, "x");
    assert!(ui.text().starts_with("abalpha"), "{:?}", ui.text());
}

// ---- Memory Alpha

#[test]
fn the_second_memory_is_off_until_it_is_turned_on() {
    let mut ui = Ui::empty();
    ui.make("weather/README.md", "Forecasts for the coast.\n");
    ui.app.settings.recent = vec![ui.at("weather")];
    ui.app.notes_folder = ui.at("my notes");
    ui.app.open_folder(&ui.ctx.clone(), ui.at("weather"));
    ui.settle();
    assert!(ui.app.memory.index.places.is_empty(), "nothing is read before the user agrees");
    ui.ask("Anything known?");
    assert_eq!(ui.context(), "");
    ui.click("Memory Alpha");
    assert!(ui.sees("Turn On") && !ui.dir.0.join("my notes").exists());
    ui.click("Turn On");
    assert!(ui.dir.0.join("my notes").is_dir());
    assert!(ui.sees("weather") && ui.sees("Let agents use weather"));
    ui.click("Turn Off Memory Alpha");
    assert!(ui.sees("Turn On") && ui.app.memory.index.places.is_empty());
    assert!(ui.dir.0.join("my notes").is_dir(), "notes are never deleted");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(!ui.sees("Turn On"));
}

#[test]
fn an_agent_in_a_new_project_gets_what_earlier_ones_know() {
    let mut ui = Ui::with_memory();
    ui.ask("How do I drop duplicate stations?");
    let context = ui.context().to_owned();
    assert!(context.contains("def drop_duplicate_stations") && context.contains("- weather: Forecasts for the coast."), "{context}");
    assert!(!context.contains("zebra") && !context.contains("- fresh"));
    // The user sees exactly what was shared.
    assert!(ui.sees("weather/clean.py"));
    ui.click("weather/clean.py");
    let Entry::Context { sources, projects } = &ui.app.agents.tasks[0].entries[1] else { panic!("the passages are shown") };
    assert_eq!((sources.len(), *projects), (1, 2));
    assert!(context.contains(&sources[0].text) && ui.sees(&sources[0].text.clone()));
    ui.click("Open File");
    assert_eq!(ui.titles(), ["clean.py"]);
    assert!(ui.sees("Line 62, Column 1"), "{:?}", ui.cursor());
    // What it knows already is not sent again.
    ui.ask("Which duplicate stations again?");
    assert_eq!(ui.context(), "");
}

#[test]
fn a_project_that_is_switched_off_stays_private() {
    let mut ui = Ui::with_memory();
    ui.click("Memory Alpha");
    ui.click("Let agents use weather");
    ui.ask("How do I drop duplicate stations?");
    assert!(!ui.context().contains("weather") && !ui.context().contains("duplicate"), "{}", ui.context());

    // Taken off the list and opened again, it is still private.
    ui.app.forget_project(&ui.ctx.clone(), &ui.at("weather"));
    ui.settle();
    assert_eq!(ui.app.memory.index.places.len(), 3);
    ui.app.open_folder(&ui.ctx.clone(), ui.at("weather"));
    ui.settle();
    assert!(!ui.app.may_agents_use(&ui.at("weather")));
    // The user finds everything, of course.
    ui.app.show_memory(&ui.ctx.clone());
    ui.settle();
    ui.typing("duplicate stations");
    assert!(ui.sees("weather/clean.py"));
}

#[test]
fn a_task_can_leave_the_second_memory_out() {
    let mut ui = Ui::with_memory();
    ui.app.agents.connected = vec![Agent::Claude];
    ui.settle();
    ui.click("Use Memory Alpha");
    ui.ask("How do I drop duplicate stations?");
    assert_eq!(ui.context(), "");
}

#[test]
fn what_leaves_is_cleaned_shown_and_written_down() {
    let mut ui = Ui::with_memory();
    let journal = Journal { folder: ui.dir.0.join("journal") };
    ui.app.flow = Flow::new(Rules::default(), Some(journal.clone()));
    ui.app.agents.connected = vec![Agent::Claude];
    ui.settle();
    ui.ask("Why does mrn 1234567 drop duplicate stations? password = 'hunter2'");
    let clean = "Why does mrn [left out] drop duplicate stations? password = '[left out]'";
    assert_eq!(ui.asked(), [(1, Agent::Claude, clean, true)]);
    assert!(ui.sees(clean), "the conversation shows what the agent gets");
    assert!(ui.sees("Left out before sending: a password or key and a medical record number"));
    assert!(journal.recent(9).is_empty(), "nothing has left yet");

    let Some(Request::Ask { agent, text, context, .. }) = ui.app.agents.outbox.last().cloned() else { panic!() };
    text.deliver(&agent.place()).unwrap();
    context.unwrap().deliver(&agent.place()).unwrap();
    ui.app.run(&ui.ctx.clone(), Command::WhatLeft);
    ui.settle();
    for part in ["Claude Code: Your message", "Claude Code: weather/clean.py and Names of other projects"] {
        assert!(ui.nodes.iter().any(|n| n.0.ends_with(part)), "{part}: {:?}", ui.nodes);
    }
    ui.click("Show the Files");
    assert!(ui.app.exploring && ui.app.dialog.is_none());
}

#[test]
fn the_organisation_can_keep_everything_from_agents() {
    let mut ui = Ui::new();
    ui.app.flow = Flow::new(Rules::default().stricter(&serde_json::json!({"agents": "never"})), None);
    ui.ask("Hello");
    assert!(ui.asked().is_empty() && !ui.app.agents.working());
    assert!(ui.sees("This stays here. Your organisation's rules keep it from agents."), "{:?}", ui.nodes);
}

#[test]
fn an_agent_cannot_replace_what_it_was_not_shown() {
    let mut ui = Ui::new();
    ui.write("db.R", "connect(password = 'hunter2')\n");
    ui.ask("Add a comment");
    ui.propose("db.R", "login('[left out]')\n");
    assert!(ui.app.agents.tasks[0].changes.is_empty());
    assert!(matches!(&ui.answers()[..], [Answer::Failed(_)]), "{:?}", ui.answers());
    ui.propose("db.R", "# Database\nconnect(password = '[left out]')\n");
    ui.ctrl(Key::R);
    ui.click("Accept db.R");
    assert_eq!(ui.disk("db.R"), "# Database\nconnect(password = 'hunter2')\n", "what was left out stays in its line");
}

// ---- Agents that work in the window

impl Ui {
    /// Let a pretend Claude Code work in the window. It has the real tools of Chevron, and does what the function
    /// says: with the text of each question, a way to use a tool, and a way to say something.
    fn with_worker(act: impl Fn(&str, &dyn Fn(&str, serde_json::Value) -> String, &mut dyn FnMut(serde_json::Value)) + Send + Sync + 'static) -> Self {
        let mut ui = Self::new();
        ui.let_work(act);
        ui
    }

    /// The same for a window that is there already.
    fn let_work(&mut self, act: impl Fn(&str, &dyn Fn(&str, serde_json::Value) -> String, &mut dyn FnMut(serde_json::Value)) + Send + Sync + 'static) {
        use serde_json::{Value, json};
        let mailbox = Mailbox { folder: self.dir.0.join("Agents") };
        self.app.watch_mail(&self.ctx.clone(), mailbox);
        self.app.agents.connected = vec![Agent::Claude];
        let act = std::sync::Arc::new(act);
        self.app.agents.start = Some(Box::new(move |app, ctx, agent, root, token| {
            let server = crate::agent::answers(app, root, token, Settings::default)?();
            let (ctx, act) = (ctx.clone(), act.clone());
            Ok(crate::worker::pretend::agent(agent, move || ctx.request_repaint(), move |m, say| {
                let Some(text) = crate::worker::pretend::question(m) else { return true };
                server.serve(&b""[..], std::io::sink());
                let tool = |name: &str, given: Value| {
                    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "claude-code" } } });
                    let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": given } });
                    let mut out = Vec::new();
                    server.serve(format!("{hello}\n{call}\n").as_bytes(), &mut out);
                    String::from_utf8(out).unwrap()
                };
                if text.ends_with("vanish") {
                    return false;
                }
                // What everybody hears first is the same in each test.
                let text = match text.split_once("What the user wants now follows.\n\n") {
                    Some((first, rest)) => {
                        assert!(first.contains("part of the work"), "{first}");
                        format!("[Instructions]\n\n{rest}")
                    }
                    None => text.to_owned(),
                };
                act(&text, &tool, say);
                say(crate::worker::pretend::done());
                true
            }))
        }));
    }

    /// Wait until no agent works any more.
    fn answered(&mut self) {
        self.wait_for(|ui| !ui.app.agents.working());
        self.settle();
    }
}

#[test]
fn an_agent_works_in_the_window_from_question_to_accepted_change() {
    use crate::worker::pretend::{text, tool};
    use serde_json::json;
    let mut ui = Ui::with_worker(|asked, act, say| {
        say(text("Asked: "));
        say(text(asked));
        if asked.contains("Rename") {
            say(tool("propose_edit", json!({ "path": "main.rs" })));
            let answer = act("propose_edit", json!({ "path": "main.rs", "old_text": "    let a = 1;", "new_text": "    let count = 1;", "why": "A better name." }));
            assert!(answer.contains("The user will see this in Chevron"), "{answer}");
        } else {
            say(text(if act("check_proposals", json!({})).contains("accepted and saved") { " And it is saved." } else { " Hm." }));
        }
    });
    ui.open("main.rs");
    ui.go(0);
    ui.press(Modifiers::SHIFT, Key::ArrowDown);
    ui.ask("Rename a to count");
    ui.answered();
    ui.wait_for(|ui| ui.sees("Review Change"));
    let task = &ui.app.agents.tasks[0];
    assert_eq!(ui.app.agents.tasks.len(), 1, "the proposal belongs to the task that asked for it");
    assert_eq!(
        task.entries,
        [
            Entry::You("Rename a to count".into()),
            Entry::Step("Knows that you have main.rs open, with lines 1 to 2 selected".into()),
            Entry::Step("Knows how to keep the README and the user guide up to date".into()),
            Entry::Agent("Asked: [Instructions]\n\nThe user has main.rs open, with lines 1 to 2 selected.\n\nRename a to count".into()),
            Entry::Step("Proposed a change to main.rs".into()),
        ]
    );
    ui.click("Review Change");
    assert!(ui.sees("A better name."));
    ui.click("Accept main.rs");
    assert!(ui.disk("main.rs").contains("let count = 1;"));
    // It is the same agent, and it knows how that went.
    ui.ask("Is it there?");
    ui.answered();
    assert!(matches!(ui.app.agents.tasks[0].entries.last(), Some(Entry::Agent(t)) if t.ends_with("Is it there? And it is saved.")), "{:?}", ui.app.agents.tasks[0].entries);
}

#[test]
fn an_agent_without_the_tools_of_chevron_is_noticed() {
    use crate::worker::pretend::{agent, done, text};
    let mut ui = Ui::with_worker(|_, _, _| ());
    ui.app.agents.connected = vec![Agent::Copilot];
    ui.app.agents.start = Some(Box::new(|_, ctx, _, _, _| {
        let ctx = ctx.clone();
        Ok(agent(Agent::Claude, move || ctx.request_repaint(), |_, say| {
            say(text("I have no tools."));
            say(done());
            true
        }))
    }));
    ui.ask("Hello");
    ui.answered();
    assert!(matches!(ui.app.agents.tasks[0].entries.last(), Some(Entry::Problem(p)) if p.contains("“MCP servers in Copilot”")), "{:?}", ui.app.agents.tasks[0].entries);
}

#[test]
fn an_agent_that_went_away_comes_back_with_what_was_said() {
    use crate::worker::pretend::text;
    let mut ui = Ui::with_worker(|asked, _, say| say(text(&format!("<{asked}>"))));
    ui.ask("One");
    ui.answered();
    ui.ask("Now vanish");
    ui.answered();
    assert!(ui.sees("Claude Code ended without saying why. Ask again to start it anew."));
    ui.ask("Two");
    ui.answered();
    let Some(Entry::Agent(said)) = ui.app.agents.tasks[0].entries.last() else { panic!() };
    assert_eq!(said, "<[Instructions]\n\nThis conversation goes on. What was said so far:\n\nUser: One\n\nYou: <[Instructions]\n\nOne>\n\nUser: Now vanish\n\nNow the user says:\n\nTwo>");
    // A new task knows nothing of that.
    ui.click("New Task");
    ui.ask("Three");
    ui.answered();
    assert_eq!(ui.app.agents.tasks[1].entries.last(), Some(&Entry::Agent("<[Instructions]\n\nThree>".into())));
}

#[test]
fn agents_in_the_window_are_switched_on_and_off_by_the_user() {
    let mut ui = Ui { size: vec2(1280.0, 1100.0), ..Ui::with_worker(|_, _, say| say(crate::worker::pretend::text("Hello"))) };
    let dir = TempDir::new();
    ui.app.agents.connected.clear();
    ui.app.outside.computer = Some(crate::connect::tests::made_up(&dir));
    ui.app.look_for_agents(&ui.ctx.clone());
    ui.wait_for(|ui| ui.sees("Claude Code: Ready to use"));
    assert!(!ui.sees("Send"));
    ui.click("Connect Agents…");
    ui.wait_for(|ui| ui.sees("GitHub Copilot in this window: Not found here"));
    assert!(!ui.sees("Use GitHub Copilot in this window"));
    let path = dir.0.join("home").join(".local/bin").join(if cfg!(windows) { "claude.exe" } else { "claude" });
    assert!(ui.sees(&format!("Claude Code in this window: {}", path.display())), "the user sees what will be started: {:?}", ui.nodes);
    ui.click("Use Claude Code in this window");
    ui.click("Done");
    assert_eq!(ui.app.settings.inside, [Agent::Claude]);
    ui.ask("Hi");
    ui.answered();
    assert!(ui.sees("Hello"));
    // Switched off, it stops, and nothing starts it again.
    ui.app.let_agent_in(&ui.ctx.clone(), Agent::Claude, false);
    ui.settle();
    assert!(ui.app.agents.connected.is_empty() && !ui.sees("Send"));
}

#[test]
fn planning_without_an_agent_on_this_computer_says_what_is_missing() {
    let mut ui = Ui::new();
    let dir = TempDir::new();
    let computer = crate::connect::tests::made_up(&dir);
    fs::remove_dir_all(&computer.home).unwrap();
    ui.app.outside.computer = Some(computer);
    ui.app.plan_with_agent(&ui.ctx.clone(), Default::default());
    ui.wait_for(|ui| ui.sees_part("Neither Claude Code nor GitHub Copilot was found"));
    ui.click("More Ways…");
    assert!(ui.sees("Connect Agents"));
}

#[test]
fn an_agent_is_not_even_asked_about_a_closed_project() {
    let mut ui = Ui::with_worker(|_, _, _| panic!("nobody should ask"));
    let root = ui.dir.0.to_string_lossy().into_owned();
    ui.app.let_agents_use(&ui.ctx.clone(), &root, false);
    ui.ask("Hello");
    ui.answered();
    assert!(matches!(ui.app.agents.tasks[0].entries.last(), Some(Entry::Problem(p)) if p.starts_with("You do not let agents use")));
}

#[test]
fn a_letter_for_a_task_that_is_gone_is_not_lost() {
    let mut ui = Ui::new();
    let root = ui.dir.0.to_string_lossy().into_owned();
    ui.send(Letter { id: Mailbox::new_id(), agent: "Claude Code".into(), by: Some("from yesterday".into()), root, why: "Later.".into(), task: None, what: What::File { name: "late.txt".into(), text: "1\n".into() }, answer: Answer::Waiting, checks: None });
    assert!(ui.sees("Later."));
    ui.ctrl(Key::R);
    ui.click("Accept late.txt");
    assert_eq!((ui.disk("late.txt").as_str(), &ui.answers()[..]), ("1\n", &[Answer::Accepted][..]));
}

// ---- Agents that were started elsewhere

impl Ui {
    /// Something that an agent outside the window proposes for a project.
    fn letter(&mut self, root: &str, what: What) -> String {
        let letter = Letter { id: Mailbox::new_id(), agent: "Claude Code".into(), by: None, root: root.into(), why: "Test it.".into(), task: None, what, answer: Answer::Waiting, checks: None };
        self.send(letter.clone());
        letter.id
    }

    fn edit_letter(&mut self, name: &str, old: &str, new: &str) -> String {
        let root = self.dir.0.to_string_lossy().into_owned();
        self.letter(&root, What::Edit { name: name.into(), old: old.into(), new: new.into() })
    }

    /// The user's answers, in the order of the letters.
    fn answers(&self) -> Vec<Answer> {
        self.app.outside.mailbox.as_ref().unwrap().all().into_iter().map(|l| l.answer).collect()
    }
}

#[test]
fn what_the_user_decided_can_be_found_later() {
    use crate::board::{Idea, Kind};
    let mut ui = Ui::with_board(&["kind: task|Plot the weeks", "kind: task|Something else"]);
    let root = ui.at("Flu Watch");
    let folder = ui.dir.0.join("History");
    ui.app.past.history = Some(History { folder: folder.clone() });
    ui.app.settings.name = Some("Ana".into());
    let file = |name: &str, text: &str| What::File { name: name.into(), text: text.into() };
    let propose = |ui: &mut Ui, what: What, why: &str| {
        ui.send(Letter { id: Mailbox::new_id(), agent: "Codex".into(), by: None, root: root.clone(), why: why.into(), task: Some("FW-1".into()), what, answer: Answer::Waiting, checks: None });
    };
    propose(&mut ui, file("plot.R", "plot(1:52)\n"), "A year has 52 weeks.");
    propose(&mut ui, file("extra.R", "key <- 'x'\npassword = 'hunter2'\n"), "It needs a password.");
    ui.ctrl(Key::R);
    ui.click("Accept plot.R");
    ui.wait_for(|ui| ui.disk("Flu Watch/plot.R") == "plot(1:52)\n");
    // Each decision is written down in the background, so the second one could overtake the first.
    ui.wait_for(|_| History { folder: folder.clone() }.recent(10, |_| true).len() == 1);
    ui.click("Reject extra.R");
    ui.letter(&root, What::Edit { name: "plot.R".into(), old: "nothing like it".into(), new: "x".into() });
    ui.letter(&root, What::Plan { ideas: vec![Idea { title: "Colours".into(), kind: Kind::Task, ..Default::default() }, Idea { title: "Sounds".into(), kind: Kind::Task, ..Default::default() }] });
    ui.app.show_board(&ui.ctx.clone());
    ui.settle();
    ui.click("Include Sounds");
    ui.click("Add 1 to Board");

    // Another window, or a later day.
    let history = History { folder };
    ui.wait_for(|_| history.recent(10, |_| true).len() == 4);
    (ui.app.past.entries, ui.app.past.loaded) = (Vec::new(), false);
    ui.app.run(&ui.ctx.clone(), Command::ShowHistory);
    ui.wait_for(|ui| ui.app.past.loaded);
    ui.settle();
    assert!(ui.app.past.shown && !ui.app.planning.shown);
    for name in ["Plan with 2 items, Accepted, Claude Code", "plot.R, Did not fit, Claude Code", "extra.R, Rejected, Codex", "plot.R, Accepted, Codex"] {
        assert!(ui.sees(name), "{name}: {:?}", ui.nodes);
    }
    ui.click("extra.R, Rejected, Codex");
    assert_eq!(ui.app.past.open, Some(2), "the third one from the top");
    let kept = &ui.app.past.entries.iter().find(|e| e.name == "extra.R").unwrap();
    assert!(kept.by == "Ana" && kept.lines.len() == 2 && !format!("{kept:?}").contains("hunter2"), "{kept:?}");
    ui.app.past.focus = true;
    ui.settle();
    ui.typing("fw-1 accepted");
    assert!(ui.sees("plot.R, Accepted, Codex") && !ui.sees("extra.R, Rejected, Codex") && ui.app.past.open.is_none());

    // From the task there and back again.
    ui.click("plot.R, Accepted, Codex");
    ui.click("Open FW-1");
    ui.click("2 decided");
    assert!(ui.app.past.shown && ui.app.past.query == "FW-1" && ui.sees("extra.R, Rejected, Codex") && !ui.sees("plot.R, Did not fit, Claude Code"));
    ui.click("plot.R, Accepted, Codex");
    ui.click("Open File");
    ui.wait_for(|ui| ui.app.active.is_some());
    assert_eq!((ui.text(), ui.app.past.shown), ("plot(1:52)\n".into(), false));
    // The next agent hears about it with the task.
    let told = history.for_agents(&root, "FW-1").unwrap();
    assert!(told.contains("Codex, extra.R: rejected. Its reason was: It needs a password."), "{told}");
    assert_eq!(history.for_agents(&root, "FW-2"), None);
}

#[test]
fn smoke_the_history_at_every_size() {
    let mut ui = Ui::with_board(&["kind: task|Plot the weeks"]);
    let root = ui.at("Flu Watch");
    ui.app.past.history = Some(History { folder: ui.dir.0.join("History") });
    let long = "word ".repeat(200);
    let entry = |i: usize| history::Entry { when: format!("2026-{:02}-11T09:30:00-08:00", 1 + i % 12), root: root.clone(), agent: long.clone(), task: Some(("FW-1".into(), long.clone())), meets: vec![long.clone()], sort: [history::Sort::Change, history::Sort::NewFile, history::Sort::Note, history::Sort::Plan][i % 4], name: format!("{}/{i}.R", long.trim()), why: vec![long.clone(); 2], added: 5_000, removed: i, lines: (0..50).map(|n| (['=', '+', '-', '~', '?'][n % 5], n, long.clone())).collect(), checks: Some(long.clone()), decision: [history::Decision::Accepted, history::Decision::Rejected, history::Decision::Unfit(long.clone())][i % 3].clone(), by: "Ana".into() };
    for count in [0, 300] {
        for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
            ui.size = size;
            ui.app.run(&ui.ctx.clone(), Command::ShowHistory);
            ui.settle();
            ui.app.finish_looking_back((0..count).map(entry).collect());
            ui.settle();
            for open in (0..count).take(4) {
                ui.app.past.open = Some(open);
                ui.settle();
            }
            ui.app.past.everywhere = true;
            ui.settle();
            assert!(ui.app.past.shown);
            ui.app.back();
        }
    }
}

// ---- The audit log

/// An editor that keeps an audit log somewhere outside of the project.
fn logging() -> (Ui, TempDir) {
    let (mut ui, place) = (Ui::new(), TempDir::new());
    ui.app.settings.name = Some("Ana".into());
    ui.app.keep_log(&ui.ctx.clone(), crate::audit::tests::book_in(&place));
    (ui, place)
}

impl Ui {
    /// Turn the log on for a window that is there already. It ends with the folder that this returns.
    fn keep_a_log(&mut self) -> TempDir {
        let place = TempDir::new();
        self.app.settings.name = Some("Ana".into());
        self.app.keep_log(&self.ctx.clone(), crate::audit::tests::book_in(&place));
        self.app.turn_log(true);
        place
    }

    /// All entries from the first to the last, once everything is written.
    fn log(&mut self) -> Vec<crate::audit::Entry> {
        assert!(self.app.audit.log.finish(Duration::from_secs(20)), "{:?}", self.app.audit.log.trouble());
        self.settle();
        let mut entries = self.app.audit.log.book().unwrap().find(&Default::default(), 10_000).unwrap().entries;
        entries.reverse();
        entries
    }

    /// What was written down about this kind of thing: what, about what (without the project), by whom and how it ended.
    fn logged(&mut self, sort: &str) -> Vec<String> {
        let root = self.dir.0.to_string_lossy().into_owned();
        let short = |e: crate::audit::Entry| format!("{}: {} ({}, {})", e.what, e.about.replace(&root, "").trim_start_matches(['/', '\\']), e.who, e.outcome);
        self.log().into_iter().filter(|e| e.sort == sort).map(short).collect()
    }
}

#[test]
fn the_audit_log_is_off_until_the_user_turns_it_on() {
    let (mut ui, _place) = logging();
    ui.open("main.rs");
    ui.app.run(&ui.ctx.clone(), Command::ShowAuditLog);
    ui.settle();
    assert!(ui.app.audit.shown && ui.log().is_empty() && !ui.sees("Audit log on"));
    ui.click("Turn On Audit Log");
    ui.log();
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("Turned on the audit log, ")), "{:?}", ui.nodes);
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(!ui.app.audit.shown && ui.sees("Audit log on"));
    // Nothing from before is in it.
    assert_eq!(ui.log().first().map(|e| e.what.clone()).as_deref(), Some("Turned on the audit log"));
    ui.click("Audit log on");
    assert!(ui.app.audit.shown);
    ui.click("Turn Off");
    let before = ui.log().len();
    assert!(ui.sees("Turn On Again"));
    ui.open("notes.txt");
    assert_eq!(ui.log().len(), before);
    assert!(!ui.sees("Audit log on"));
}

#[test]
fn the_audit_log_tells_what_happened_to_files() {
    let (mut ui, _place) = logging();
    ui.app.turn_log(true);
    ui.open("main.rs");
    ui.go(0);
    ui.typing("// By Ana\n");
    ui.ctrl(Key::S);
    let text = ui.disk("main.rs");
    assert!(text.starts_with("// By Ana"));
    ui.write_elsewhere("main.rs", "fn main() {}\n");
    let id = ui.app.active.unwrap();
    ui.app.follow_disk(&ui.ctx.clone(), id);
    ui.settle();
    ui.app.open(&ui.ctx.clone(), ui.at("missing.rs"));
    ui.settle();
    ui.ctrl(Key::W);
    let logged = ui.logged("Files");
    let expected = ["Opened a file: main.rs (Ana, Done)", "Saved a file: main.rs (Ana, Done)", "Loaded a file that another program has changed: main.rs (Ana, Done)", "Opened a file: missing.rs (Ana, Failed)", "Closed a file: main.rs (Ana, Done)"];
    assert_eq!(logged, expected);
    let saved = ui.log().into_iter().find(|e| e.what == "Saved a file").unwrap();
    let details = saved.details();
    assert_eq!(details["sha256"], crate::audit::checksum(text.as_bytes()).as_str());
    assert_eq!((&details["lines added"], &details["lines removed"], &details["bytes"]), (&1.into(), &1.into(), &text.len().into()));
    assert_eq!(saved.project, ui.dir.0.to_string_lossy());
}

#[test]
fn the_audit_log_tells_what_ran_and_what_the_user_chose() {
    let (mut ui, _place) = logging();
    ui.app.turn_log(true);
    ui.echo(Language::R, "plot.R", "token <- 'ghp_abcdefghijklmnopqrstuvwxyz0123456789'\nplot(1)\n");
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.finish();
    ui.app.settings.code_help ^= true;
    ui.app.save_settings(&ui.ctx.clone());
    assert_eq!(ui.logged("Code"), ["Ran code: plot.R (Ana, Started)", "Finished code: plot.R (Ana, Done)"]);
    let entries = ui.log();
    let ran = entries.iter().find(|e| e.what == "Ran code").unwrap();
    assert!(ran.details()["code"].as_str().unwrap().contains("plot(1)") && !ran.details.contains("ghp_abc"), "{}", ran.details);
    assert!(entries.iter().any(|e| e.what == "Chose a command" && e.about == Command::RunFile.label()));
    let changed: Vec<&str> = entries.iter().filter(|e| e.what == "Changed a setting").map(|e| e.about.as_str()).collect();
    assert_eq!(changed, ["code help"]);
    assert!(!entries.iter().any(|e| e.details.contains("<token")), "what code prints stays out");
}

#[test]
fn the_audit_log_does_not_keep_what_an_error_says() {
    let (mut ui, _place) = logging();
    ui.app.turn_log(true);
    ui.echo(Language::R, "weeks.R", "no_such_week(cases)\n");
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.finish();
    assert!(ui.printed().iter().any(|t| t.contains("Mira Holm")), "the page still says it");
    assert_eq!(ui.logged("Code"), ["Ran code: weeks.R (Ana, Started)", "Finished code: weeks.R (Ana, Failed)"]);
    let entries = ui.log();
    let ended = entries.iter().find(|e| e.what == "Finished code").unwrap();
    assert_eq!(ended.details()["why"], "The code ended with an error.");
    assert!(!entries.iter().any(|e| format!("{} {}", e.about, e.details).contains("Mira")), "an error may quote data");
}

#[test]
fn the_audit_log_does_not_say_that_code_ran_if_it_did_not() {
    let (mut ui, _place) = logging();
    ui.app.turn_log(true);
    ui.echo(Language::R, "slow.R", "wait");
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.write("next.R", "plot(2)\n");
    ui.open("next.R");
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.settle();
    assert_eq!(ui.logged("Code"), ["Ran code: slow.R (Ana, Started)"], "the other one waits");
    ui.app.stop_code();
    ui.settle();
    assert_eq!(ui.logged("Code")[1..], ["Finished code: slow.R (Ana, Refused)", "Did not run code: next.R (Ana, Refused)"]);
    let why: Vec<String> = ui.log().iter().filter(|e| e.outcome == "Refused").map(|e| e.details()["why"].as_str().unwrap().to_owned()).collect();
    assert!(why[0] == "It was stopped." && why[1].starts_with("Skipped, because"), "{why:?}");
}

#[test]
fn the_audit_log_tells_what_agents_did() {
    let (mut ui, _place) = logging();
    ui.app.turn_log(true);
    ui.ask("Improve my notes");
    ui.propose("notes.txt", "better\n");
    ui.propose("main.rs", "fn main() {}\n");
    ui.hear(Message::Step("Read notes.txt".into()));
    ui.hear(Message::Say("Here ".into()));
    ui.hear(Message::Say("you are.".into()));
    ui.hear(Message::Done);
    ui.click("Review 2 Changes");
    ui.click("Reject main.rs");
    ui.click("Accept notes.txt");
    let agents = ui.logged("Agents");
    let expected = [
        "Asked an agent: Improve my notes (Ana, Done)", "Did a step: Read notes.txt (Claude Code, Done)", "Answered: Improve my notes (Claude Code, Done)",
        "Rejected what an agent proposed: main.rs (Ana, Done)", "Accepted what an agent proposed: notes.txt (Ana, Done)",
    ];
    assert_eq!(agents, expected);
    let entries = ui.log();
    let answer = entries.iter().find(|e| e.what == "Answered").unwrap();
    assert_eq!(answer.details()["answer"], "Here you are.");
    let accepted = entries.iter().find(|e| e.what.starts_with("Accepted")).unwrap();
    assert!(accepted.details()["changed lines"].as_str().unwrap().contains("+ better"), "{}", accepted.details);
}

#[test]
fn the_audit_log_can_be_searched_checked_and_exported() {
    let (mut ui, place) = logging();
    ui.app.turn_log(true);
    ui.open("main.rs");
    ui.open("notes.txt");
    ui.app.run(&ui.ctx.clone(), Command::ShowAuditLog);
    ui.log();
    let shows = |ui: &Ui, start: &str| ui.nodes.iter().any(|(l, _)| l.starts_with(start));
    assert!(shows(&ui, "Opened a file, main.rs, , Ana, ") && shows(&ui, "Opened a file, notes.txt, "), "{:?}", ui.nodes);
    ui.app.audit.focus = true;
    ui.settle();
    ui.typing("notes ana");
    assert!(!shows(&ui, "Opened a file, main.rs") && shows(&ui, "Opened a file, notes.txt"));

    // The details of one entry are there once it is opened.
    let label = ui.nodes.iter().find(|(l, _)| l.starts_with("Opened a file, notes.txt")).unwrap().0.clone();
    ui.click(&label);
    let sum = crate::audit::checksum(b"alpha\nbeta\nAlpha beta\n");
    assert!(ui.sees(&sum), "{:?}", ui.nodes);

    // Only what the page shows goes into the table.
    ui.click("Export…");
    assert_eq!(ui.asked_for(), Some(Pick::AuditLog));
    assert!(ui.app.picker.as_ref().unwrap().name.starts_with("Chevron Audit Log 2"));
    ui.app.picker = None;
    let table = ui.at("log.csv");
    ui.app.use_pick(&ui.ctx.clone(), Pick::AuditLog, Some(table), false);
    ui.settle();
    let table = ui.disk("log.csv");
    assert!(table.contains("notes.txt") && !table.contains("main.rs") && ui.message() == "Saved 1 entry in log.csv", "{} {table}", ui.message());

    ui.click("Check for Changes");
    let seal = ui.app.audit.checked.as_ref().and_then(|c| c.last.clone()).unwrap().1;
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("Nothing was changed. ")), "{:?}", ui.nodes);
    ui.click("Copy Number and Seal");
    assert!(ui.copied.ends_with(&seal));
    let log = ui.logged("Log");
    assert_eq!(&log[1..], ["Exported the audit log: log.csv (Ana, Done)", "Checked the audit log for changes:  (Ana, Done)"]);

    // Somebody who gets around Chevron is found out.
    let base = crate::sqlite::Database::open(&crate::audit::tests::book_in(&place).file, crate::sqlite::Open::Write).unwrap();
    base.run("DROP TRIGGER no_update", &[]).unwrap();
    base.run("UPDATE entry SET who = 'Ben' WHERE number = 2", &[]).unwrap();
    ui.click("Check for Changes");
    assert!(ui.sees("Entry 2 is not as it was written."), "{:?}", ui.nodes);
}

#[test]
fn everything_an_organisation_wants_in_the_log_is_there() {
    let (mut ui, place) = (Ui::new(), TempDir::new());
    let book = crate::audit::Book { always: true, ..crate::audit::tests::book_in(&place) };
    ui.app.keep_log(&ui.ctx.clone(), book);
    ui.open("main.rs");
    ui.app.run(&ui.ctx.clone(), Command::ShowAuditLog);
    let whats: Vec<String> = ui.log().into_iter().map(|e| e.what).collect();
    assert_eq!(whats[..3], ["Turned on the audit log", "Started Chevron", "Opened a file"]);
    assert!(ui.sees("Your organisation keeps it on") && !ui.sees("Turn Off"));
    ui.app.turn_log(false);
    ui.open("notes.txt");
    assert!(ui.log().iter().any(|e| e.what == "Opened a file" && e.about.ends_with("notes.txt")));
    ui.app.end_log();
    assert_eq!(ui.log().last().unwrap().what, "Closed Chevron");
}

#[test]
fn smoke_the_audit_log_at_every_size() {
    let (mut ui, _place) = logging();
    let long = "word ".repeat(200);
    for begun in [false, true] {
        if begun {
            ui.app.turn_log(true);
            for i in 0..400 {
                let note = crate::audit::Note::new(crate::audit::Sort::ALL[i % 9], long.clone()).about(long.clone()).by(long.clone()).text("text", long.repeat(3)).list("files", vec![long.clone(); 4]);
                ui.app.record(note.of(if i % 2 == 0 { ui.dir.0.to_string_lossy().into_owned() } else { long.clone() }).ended(if i % 3 == 0 { crate::audit::Outcome::Failed(long.clone()) } else { Default::default() }));
            }
            ui.log();
        }
        for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
            ui.size = size;
            ui.app.show_log(&ui.ctx.clone());
            ui.settle();
            for open in 0..4 {
                ui.app.audit.open = ui.app.audit.found.entries.get(open).map(|e| e.number);
                ui.settle();
            }
            if begun {
                ui.app.check_log(&ui.ctx.clone());
                ui.settle();
            }
            ui.app.audit.only_here ^= true;
            ui.settle();
            assert!(ui.app.audit.shown);
            ui.app.back();
            ui.settle();
        }
    }
}

impl Ui {
    /// Add the agent at this address by its card, with this token.
    fn meet(&mut self, url: &str, token: &str) {
        self.app.run(&self.ctx.clone(), Command::ShowIntegrations);
        self.settle();
        self.click("Agent on a Server");
        self.app.show_board(&self.ctx.clone());
        self.settle();
        self.typing(url);
        self.press(Modifiers::NONE, Key::Enter);
        self.typing(token);
        self.press(Modifiers::NONE, Key::Enter);
    }

    fn said(&self) -> Vec<String> {
        let entries = self.app.agents.tasks.iter().flat_map(|t| &t.entries);
        entries.filter_map(|e| match e { Entry::You(t) | Entry::Agent(t) | Entry::Step(t) | Entry::Problem(t) => Some(t.clone()), Entry::Context { .. } | Entry::Steps(_) => None }).collect()
    }

    /// Click something that is not in the column with agents, although they have the same there.
    fn click_left(&mut self, label: &str) {
        let all = self.nodes.iter().filter(|n| n.0 == label).map(|n| n.1.center());
        let at = all.min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        self.click_at(at);
    }

    /// Open a task on the board, and send it to the pretend agent.
    fn send_away(&mut self, card: &str) {
        self.click_left(card);
        self.click("Give It to Flu Agent…");
        self.click_left("Send");
    }
}

#[test]
fn a_task_goes_to_an_agent_on_a_server_and_comes_back_as_a_proposal() {
    use crate::board::State as At;
    let (url, asked) = crate::web::tests::pretend(crate::a2a::tests::agent());
    let mut ui = Ui::with_board(&["kind: epic|Report", "kind: task; part of: FW-1|Colours in plot.R"]);
    ui.make("Flu Watch/data/x.csv", "a\n1\n");
    ui.make("Flu Watch/keys.R", "k <- 'right is the key'\n");
    ui.app.refresh(&ui.ctx.clone());
    ui.settle();
    let history = History { folder: ui.dir.0.join("History") };
    ui.app.past.history = Some(history.clone());

    ui.meet(&url, "wrong");
    let Some(Dialog::Meeting(meeting)) = &ui.app.dialog else { panic!("the sheet is still open") };
    assert_eq!(meeting.trouble.as_deref(), Some("Flu Agent does not accept your key."));
    for fact in ["Run by: Data Team", "Works at: 127.0.0.1", "Speaks: A2A 1.0", "Can do: Write R code"] {
        assert!(ui.sees(fact), "{fact}: {:?}", ui.nodes);
    }
    assert!(ui.app.settings.elsewhere.is_empty(), "nothing is kept that does not work");
    let Some(Dialog::Meeting(meeting)) = &mut ui.app.dialog else { panic!() };
    meeting.key = "right".into();
    ui.settle();
    ui.click("Add");
    assert!(ui.app.dialog.is_none() && ui.message().starts_with("Flu Agent is ready"), "{}", ui.message());
    let contact = ui.app.settings.elsewhere[0].clone();
    assert_eq!(contact.key().as_deref(), Some("right"));
    assert!(!serde_json::to_string(&ui.app.settings).unwrap().contains("right"), "the settings do not have the key");
    let before = asked.lock().unwrap().len();

    ui.click("FW-2 Colours in plot.R");
    ui.click("Give It to Flu Agent…");
    let Some(Dialog::Packing(packing)) = &ui.app.dialog else { panic!() };
    assert_eq!(packing.files, ["plot.R", "README.md"], "the task speaks of one, and the other has to be right afterwards");
    // Data can be found, but not chosen.
    ui.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("files for agent")));
    ui.settle();
    ui.typing("x.csv");
    assert!(ui.sees("data/x.csv: May hold data, so it stays here"), "{:?}", ui.nodes);
    ui.click("data/x.csv: May hold data, so it stays here");
    ui.click("Show What It Gets");
    let Some(Dialog::Packing(packing)) = &ui.app.dialog else { panic!() };
    assert_eq!(packing.files, ["plot.R", "README.md"]);
    let shown = packing.preview.clone().unwrap();
    assert!(shown.contains("How the user wants work to be done in this project") && shown.contains("part of the work"), "{shown}");
    assert!(shown.contains("FW-2") && shown.contains("Colours in plot.R") && shown.contains("File: plot.R\n```\nplot(1)\n```"), "{shown}");
    assert_eq!(asked.lock().unwrap().len(), before, "nothing has left so far");
    ui.click_left("Send");
    assert!(ui.app.dialog.is_none(), "{:?}", ui.nodes);

    ui.wait_for(|ui| ui.app.agents.tasks[0].asks);
    assert!(ui.sees("Flu Agent waits for your answer") && ui.sees_part("Which colour should it have?"), "{:?}", ui.nodes);
    assert!(ui.said().contains(&"Reading the code".to_owned()) && ui.said().contains(&"Gets the task and its specification, with plot.R and README.md".to_owned()), "{:?}", ui.said());
    assert_eq!((ui.item("FW-2").state, ui.item("FW-2").who.as_deref()), (At::Doing, Some("Flu Agent")));
    ui.app.agents.focus = true;
    ui.settle();
    ui.typing("Blue. My number is 123-45-6789");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.wait_for(|ui| ui.app.agents.waiting() > 0);
    let sent: Vec<String> = asked.lock().unwrap().iter().map(|a| String::from_utf8_lossy(&a.body).into_owned()).collect();
    assert!(sent.iter().any(|s| s.contains("Blue. My number is [left out]") && s.contains("\"taskId\":\"t0\"")), "{sent:?}");
    // Shorter parts of the number can also be in an identifier, by chance.
    assert!(!sent.concat().contains("45-6789") && !sent.concat().contains("123456789"));

    assert_eq!(ui.disk("Flu Watch/plot.R"), "plot(1)\n", "nothing is saved before the user has seen it");
    ui.wait_for(|ui| ui.item("FW-2").state == At::Review);
    assert!(ui.item("FW-2").log.iter().any(|l| l.contains("The points are blue now.") && l.contains("Proposed a change: plot.R")), "{:?}", ui.item("FW-2").log);
    ui.ctrl(Key::R);
    assert!(ui.sees_part("Blue is easy to see."), "{:?}", ui.nodes);
    ui.click("Accept plot.R");
    ui.wait_for(|ui| ui.disk("Flu Watch/plot.R") == "plot(1, col = 'blue')\n");
    ui.wait_for(|_| history.recent(9, |_| true).len() == 1);
    let entry = &history.recent(9, |_| true)[0];
    assert_eq!((entry.agent.as_str(), entry.why.as_slice(), entry.task.as_ref().map(|t| t.0.as_str())), ("Flu Agent", ["Blue is easy to see.".to_owned()].as_slice(), Some("FW-2")));

    // The conversation goes on, and now it gets the file as it is.
    ui.app.agents.focus = true;
    ui.settle();
    ui.typing("Thanks!");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.wait_for(|ui| ui.said().contains(&"You are welcome.".to_owned()));
    let last = String::from_utf8_lossy(&asked.lock().unwrap().last().unwrap().body).into_owned();
    assert!(last.contains("Thanks!") && last.contains("col = 'blue'") && last.contains("\"contextId\":\"c1\"") && !last.contains("taskId"), "{last}");

    // A file with its key goes nowhere, not even to itself.
    assert!(crate::integrations::keys(&ui.app.settings).contains(&"right".to_owned()));
    ui.app.look_at_contact(&contact);
    ui.settle();
    ui.click("Remove…");
    ui.click("Remove");
    assert!(ui.app.settings.elsewhere.is_empty() && contact.key().is_none());
}

#[test]
fn a_task_elsewhere_can_be_stopped_and_can_fail() {
    use crate::board::State as At;
    let (url, asked) = crate::web::tests::pretend(crate::a2a::tests::agent());
    let mut ui = Ui::with_board(&["kind: task|Something impossible", "kind: task|It takes forever"]);
    ui.meet(&url, "right");
    ui.send_away("FW-1 Something impossible");
    ui.wait_for(|ui| ui.said().contains(&"Flu Agent could not finish this.".to_owned()));
    ui.wait_for(|ui| ui.item("FW-1").state == At::ToDo);
    assert!(ui.item("FW-1").who.is_none() && ui.item("FW-1").log.iter().any(|l| l.contains("There is no such data.")), "{:?}", ui.item("FW-1").log);
    ui.send_away("FW-2 It takes forever");
    ui.wait_for(|ui| ui.item("FW-2").state == At::Doing);
    let calls = |what: &str| asked.lock().unwrap().iter().filter(|a| String::from_utf8_lossy(&a.body).contains(what)).count();
    ui.wait_for(|_| calls("GetTask") > 4);
    ui.click("Stop");
    ui.wait_for(|_| calls("CancelTask") == 1);
    ui.wait_for(|ui| ui.item("FW-2").state == At::ToDo);
    let so_far = calls("GetTask");
    std::thread::sleep(Duration::from_millis(80));
    ui.settle();
    assert!(calls("GetTask") <= so_far + 1, "nobody asks for it any more");
    assert_eq!(calls("CancelTask"), 1, "even if an answer was still on its way");
    // The user keeps agents out of this project.
    ui.app.settings.closed = vec![ui.at("Flu Watch")];
    let before = asked.lock().unwrap().len();
    ui.send_away("FW-1 Something impossible");
    let Some(Dialog::Packing(packing)) = &ui.app.dialog else { panic!() };
    assert!(packing.trouble.as_deref().unwrap().contains("do not let agents use"));
    assert_eq!((asked.lock().unwrap().len(), ui.item("FW-1").state), (before, At::ToDo));
}

#[test]
fn another_window_goes_on_with_a_task_elsewhere() {
    let (url, _) = crate::web::tests::pretend(crate::a2a::tests::agent());
    let mut ui = Ui::with_board(&["kind: task|Colours in plot.R"]);
    let folder = ui.dir.0.join("Tasks");
    ui.app.errands.folder = Some(folder.clone());
    ui.meet(&url, "right");
    ui.send_away("FW-1 Colours in plot.R");
    ui.wait_for(|ui| ui.app.agents.tasks[0].asks);
    let kept = |end: &str| fs::read_dir(&folder).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == end)).count();
    assert_eq!(kept("json"), 1);

    // The window closes, and the next one opens.
    let settings = ui.app.settings.clone();
    ui.app = App::new(settings);
    ui.app.errands.folder = Some(folder.clone());
    let root = ui.at("Flu Watch");
    ui.app.open_folder(&ui.ctx.clone(), root);
    ui.app.resume_errands(&ui.ctx.clone());
    ui.wait_for(|ui| ui.app.agents.tasks.first().is_some_and(|t| t.asks));
    assert_eq!(ui.said().iter().filter(|s| s.contains("Which colour")).count(), 1, "{:?}", ui.said());
    ui.app.agents.current = Some(ui.app.agents.tasks[0].id);
    ui.app.agents.focus = true;
    ui.settle();
    ui.typing("Blue");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.wait_for(|ui| ui.app.agents.waiting() == 1);
    assert_eq!((kept("json"), kept("lock")), (0, 0), "it is over");
}

#[test]
fn smoke_agents_elsewhere_at_every_size() {
    let mut ui = Ui::with_board(&["kind: task|Colours in plot.R"]);
    let long = "word ".repeat(80);
    let card = |name: &str| {
        let mut card = crate::a2a::tests::card("https://agents.example.org");
        (card["name"], card["description"]) = (name.into(), long.as_str().into());
        card["skills"] = serde_json::Value::Array(vec![serde_json::json!({ "name": long }); 20]);
        crate::a2a::read_card(&card, "https://agents.example.org/x.json").unwrap()
    };
    ui.app.settings.elsewhere = vec![card("Flu Agent"), card(&long)];
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
        ui.size = size;
        ui.app.run(&ui.ctx.clone(), Command::ConnectAgents);
        ui.settle();
        ui.app.meet_agent();
        ui.settle();
        let one = ui.app.settings.elsewhere[1].clone();
        ui.app.look_at_contact(&one);
        ui.settle();
        if let Some(Dialog::Meeting(meeting)) = &mut ui.app.dialog {
            (meeting.trouble, meeting.removing) = (Some(long.clone()), size.x > 1000.0);
        }
        ui.settle();
        ui.app.offer_errand(&ui.ctx.clone(), "FW-1", one);
        ui.settle();
        if let Some(Dialog::Packing(packing)) = &mut ui.app.dialog {
            (packing.trouble, packing.showing, packing.preview) = (Some(long.clone()), true, Some(long.repeat(20)));
            packing.files = (0..40).map(|i| format!("{}/{i}.R", long.trim())).collect();
        }
        ui.settle();
        ui.app.dialog = None;
        ui.app.run(&ui.ctx.clone(), Command::ShowIntegrations);
        ui.settle();
        ui.app.back();
    }
}

#[test]
fn an_agent_outside_the_window_proposes_and_the_user_decides() {
    let mut ui = Ui::new();
    ui.write("main.rs", "let password = \"hunter2\";\r\nlet a = 1;\r\n");
    ui.edit_letter("main.rs", "let a = 1;", "let a = 2;");
    assert!(ui.message().starts_with("Claude Code proposes a change to main.rs"), "{}", ui.message());
    assert!(ui.sees("Test it.") && !ui.sees("Send"), "it says why, but it cannot be asked here");
    assert_eq!(ui.answers(), [Answer::Waiting]);
    ui.ctrl(Key::R);
    ui.click("Accept main.rs");
    assert_eq!(ui.disk("main.rs"), "let password = \"hunter2\";\r\nlet a = 2;\r\n", "what the agent was not shown is still there");
    assert_eq!(ui.answers(), [Answer::Accepted]);
    // The next one starts a new page.
    ui.edit_letter("src/lib.rs", "lib()", "library()");
    assert_eq!(ui.verdicts(), [Verdict::Waiting]);
    ui.click("Reject lib.rs");
    assert_eq!(ui.disk("src/lib.rs"), "pub fn lib() {}\n");
    assert_eq!(ui.answers(), [Answer::Accepted, Answer::Rejected]);
}

#[test]
fn several_edits_of_a_file_are_one_change() {
    let mut ui = Ui::new();
    ui.edit_letter("notes.txt", "alpha\n", "one\n");
    ui.edit_letter("notes.txt", "one\nbeta\n", "one\ntwo\n");
    ui.edit_letter("notes.txt", "gamma", "three");
    assert_eq!(ui.verdicts(), [Verdict::Waiting]);
    assert!(matches!(&ui.answers()[..], [Answer::Waiting, Answer::Waiting, Answer::Failed(_)]), "{:?}", ui.answers());
    ui.ctrl(Key::R);
    ui.click("Accept notes.txt");
    assert_eq!(ui.disk("notes.txt"), "one\ntwo\nAlpha beta\n");
    assert_eq!(ui.answers()[..2], [Answer::Accepted, Answer::Accepted]);
    // Something and its opposite leave nothing to decide.
    ui.edit_letter("notes.txt", "one", "1");
    ui.edit_letter("notes.txt", "1", "one");
    assert!(ui.verdicts().is_empty() || ui.verdicts() == [Verdict::Accepted], "{:?}", ui.verdicts());
    assert!(matches!(&ui.answers()[3..], [Answer::Failed(_), Answer::Failed(_)]));
}

#[test]
fn an_agent_outside_hears_that_a_file_has_changed() {
    let mut ui = Ui::new();
    ui.edit_letter("notes.txt", "alpha", "one");
    ui.write("notes.txt", "alpha\nsomething newer\n");
    ui.ctrl(Key::R);
    ui.click("Accept notes.txt");
    assert_eq!(ui.disk("notes.txt"), "alpha\nsomething newer\n");
    assert!(ui.message().contains("has changed since"), "{}", ui.message());
    assert!(matches!(&ui.answers()[..], [Answer::Failed(why)] if why.contains("Read it again")));
}

#[test]
fn proposals_for_another_project_are_kept_apart() {
    let mut ui = Ui::with_memory();
    let weather = ui.at("weather");
    ui.letter(&weather, What::File { name: "R/new.R".into(), text: "f <- 1\n".into() });
    assert_eq!(ui.message(), "Claude Code proposes a change to R/new.R in weather");
    ui.letter(&weather, What::File { name: "../clinic/visits.R".into(), text: "".into() });
    assert!(matches!(&ui.answers()[1], Answer::Failed(why) if why.contains("not inside")));
    ui.app.run(&ui.ctx.clone(), Command::CloseFolder);
    ui.ctrl(Key::R);
    ui.click("Accept new.R");
    assert_eq!(ui.disk("weather/R/new.R"), "f <- 1\n");
    // Notes go to Memory Alpha, with a link to the project.
    ui.letter(&weather, What::Note { title: "Stations".into(), text: "They report twice.".into() });
    ui.click("Accept Stations.md");
    assert_eq!(ui.disk("notes/Stations.md"), "# Stations\n\nProject: [[weather]]\n\nThey report twice.\n");
    assert_eq!([&ui.answers()[0], &ui.answers()[2]], [&Answer::Accepted, &Answer::Accepted]);
}

#[test]
fn letters_are_noticed_and_can_be_answered_in_another_window() {
    let mut ui = Ui::new();
    let mailbox = Mailbox { folder: ui.dir.0.join("Agents") };
    ui.app.watch_mail(&ui.ctx.clone(), mailbox.clone());
    let root = ui.dir.0.to_string_lossy().into_owned();
    let letter = Letter { id: Mailbox::new_id(), agent: "Codex".into(), by: None, root, why: String::new(), task: None, what: What::File { name: "new.txt".into(), text: "1\n".into() }, answer: Answer::Waiting, checks: None };
    let wait = |ui: &mut Ui, verdict: Verdict| {
        let start = Instant::now();
        while ui.verdicts() != [verdict] {
            assert!(start.elapsed() < Duration::from_secs(60), "{:?}", ui.verdicts());
            std::thread::sleep(Duration::from_millis(5));
            ui.frame(vec![]);
        }
    };
    mailbox.post(&letter).unwrap();
    wait(&mut ui, Verdict::Waiting);
    mailbox.answer(&letter.id, Answer::Rejected).unwrap();
    wait(&mut ui, Verdict::Rejected);
}

#[test]
fn agents_are_connected_with_a_button() {
    let mut ui = Ui::new();
    let dir = TempDir::new();
    ui.app.outside.computer = Some(crate::connect::tests::made_up(&dir));
    ui.app.look_for_agents(&ui.ctx.clone());
    ui.wait_for(|ui| ui.sees("Claude Code: Ready to use"));
    // The whole sheet fits, so nobody has to scroll to its last lines.
    ui.size.y = 1200.0;
    ui.click("Connect Agents…");
    ui.wait_for(|ui| ui.sees("Codex: Not found here"));
    assert!(!dir.0.join("home/.claude.json").exists(), "nothing changes until the user says so");
    ui.click("Connect Claude Code");
    assert!(ui.sees("Claude Code: Connected"), "{:?}", ui.app.outside.trouble);
    ui.click("Copy");
    assert_eq!(ui.copied, "claude --tools=");
    ui.click("Disconnect Claude Code");
    assert!(ui.sees("Claude Code: Not connected"));
    ui.click("Done");
    assert!(ui.app.dialog.is_none());
}

#[test]
fn smoke_connecting_agents_at_every_size() {
    let mut ui = Ui::new();
    let dir = TempDir::new();
    ui.app.outside.computer = Some(crate::connect::tests::made_up(&dir));
    ui.app.run(&ui.ctx.clone(), Command::ConnectAgents);
    ui.app.outside.trouble = Some((crate::connect::Client::Codex, "word ".repeat(200)));
    ui.wait_for(|ui| ui.app.outside.links.len() == 4);
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0)] {
        ui.size = size;
        ui.settle();
        assert!(ui.app.dialog.is_some());
    }
}

#[test]
fn smoke_what_left_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(200.0, 120.0)] {
        let mut ui = Ui { size, ..Ui::new() };
        ui.app.dialog = Some(Dialog::Left(Vec::new()));
        ui.settle();
        assert!(size.x < 700.0 || ui.sees("Nothing so far."));
        let entry = |when: &str, refused: Option<&str>| dataflow::Entry {
            when: when.into(),
            kind: dataflow::Kind::Server,
            to: "https://a-very-long-name.example.org/".repeat(5),
            project: "é日本".into(),
            what: vec!["a/long/path/".repeat(20), String::new()],
            count: 9000,
            size: u64::MAX / 2,
            left_out: Default::default(),
            refused: refused.map(str::to_owned),
        };
        let some = [entry("2026-12-23T21:40:05-08:00", None), entry("nonsense", None), entry("1999-01-01T00:00:00Z", Some("Because"))];
        ui.app.dialog = Some(Dialog::Left(some.into_iter().cycle().take(300).collect()));
        ui.settle();
        ui.press(Modifiers::NONE, Key::Escape);
        assert!(ui.app.dialog.is_none());
    }
}

#[test]
fn questions_keep_their_order_and_stopped_ones_are_dropped() {
    let mut ui = Ui::with_memory();
    ui.app.agents.connected = vec![Agent::Claude];
    let ctx = ui.ctx.clone();
    for text in ["one stations", "two", "three"] {
        ui.app.agents.draft = text.into();
        ui.app.ask(&ctx);
    }
    ui.settle();
    let asked = |ui: &Ui| ui.asked().iter().map(|a| a.2.to_owned()).collect::<Vec<_>>();
    assert_eq!(asked(&ui), ["one stations", "two", "three"]);
    ui.app.agents.draft = "four".into();
    ui.app.ask(&ctx);
    ui.app.stop(1);
    ui.app.agents.draft = "five".into();
    ui.app.ask(&ctx);
    ui.settle();
    assert_eq!(asked(&ui)[3..], ["five"]);
}

#[test]
fn what_an_agent_wants_to_remember_needs_a_yes() {
    let mut ui = Ui::with_memory();
    ui.ask("Set up the project");
    ui.post(What::Note { title: "Station rules".into(), text: "Always drop the midnight rows.".into() });
    ui.hear(Message::Done);
    assert!(!ui.dir.0.join("notes/Station rules.md").exists());
    ui.click("Review Change");
    ui.click("Accept Station rules.md");
    assert_eq!(ui.disk("notes/Station rules.md"), "# Station rules\n\nProject: [[fresh]]\n\nAlways drop the midnight rows.\n");
    // It comes along with every later task in this project, whatever that is about.
    ui.click("New Task");
    ui.ask("Something unrelated");
    assert!(ui.context().contains("Always drop the midnight rows."), "{}", ui.context());
}

#[test]
fn a_good_answer_can_be_kept_as_a_note() {
    let mut ui = Ui::with_memory();
    ui.ask("Which style?");
    ui.hear(Message::Say("Use tabs.".into()));
    assert!(!ui.sees("Keep as Note…"), "not while it is still answering");
    ui.hear(Message::Done);
    ui.click("Keep as Note…");
    ui.press(CTRL, Key::A);
    ui.typing("House style");
    ui.click("Create Note");
    assert_eq!(ui.titles(), ["House style.md"]);
    assert_eq!(ui.text(), "# House style\n\nProject: [[fresh]]\n\nUse tabs.\n");
    ui.typing("More.");
    assert!(ui.text().ends_with("Use tabs.\nMore."), "ready to write on");
    // The same name cannot be used twice, and nothing is lost by trying.
    ui.press(CTRL_SHIFT, Key::N);
    ui.typing("house STYLE");
    assert!(ui.sees("There is a note with this name already"));
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.app.dialog.is_some());
}

#[test]
fn links_are_completed_followed_and_seen_from_the_other_side() {
    let mut ui = Ui::with_memory();
    ui.press(CTRL_SHIFT, Key::N);
    ui.typing("Plan");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.titles(), ["Plan.md"]);
    ui.typing("See [[wea");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.typing(" and [[Idea");
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing("s]]");
    assert!(ui.text().ends_with("See [[weather]] and [[Ideas]]"), "{:?}", ui.text());
    ui.ctrl(Key::S);

    // A note that does not exist yet can be started from its link.
    let end = ui.text().chars().count();
    ui.go(end - 3);
    ui.press(Modifiers::ALT, Key::Enter);
    ui.click("Create Note");
    assert_eq!(ui.titles(), ["Plan.md", "Ideas.md"]);
    ui.click("Linked from Plan");
    assert!(ui.text().starts_with("# Plan"));

    ui.go(end - 18);
    ui.press(Modifiers::ALT, Key::Enter);
    assert!(ui.app.workspace.as_ref().unwrap().root.ends_with("weather"));
    // The notes stay where they were, one tab away.
    assert!(ui.titles().is_empty());
    ui.click("fresh");
    ui.go(0);
    ui.press(Modifiers::ALT, Key::Enter);
    assert_eq!(ui.message(), "There is no link at the cursor");
}

#[test]
fn ctrl_click_opens_a_link() {
    let mut ui = Ui::with_memory();
    ui.make("notes/A.md", "[[B]]\n\nthe end");
    ui.make("notes/B.md", "This is B. #tagged");
    ui.app.settings.read_first = false;
    ui.app.open_at(&ui.ctx.clone(), ui.at("notes/A.md"), None);
    ui.app.learn(&ui.ctx.clone(), None);
    ui.settle();
    let click = |ui: &mut Ui, modifiers: Modifiers| {
        let page = ui.nodes.iter().find(|(l, _)| l.contains("[[B]]") || l.contains("#tagged")).expect("the page is on screen").1;
        let pos = page.left_top() + vec2(30.0, 14.0);
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        for events in [vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![Event::ModifiersChanged(Modifiers::NONE)]] {
            ui.time += 1.0 / 60.0;
            let app = &mut ui.app;
            let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), ui.size)), time: Some(ui.time), events, ..Default::default() };
            ui.ctx.run_ui(input, |ui| view::draw(app, ui)).textures_delta.clear();
        }
        ui.settle();
    };
    click(&mut ui, Modifiers::NONE);
    assert_eq!(ui.titles(), ["A.md"], "a plain click only moves the cursor");
    click(&mut ui, CTRL);
    assert_eq!(ui.titles(), ["A.md", "B.md"]);
    ui.go(15);
    ui.press(Modifiers::ALT, Key::Enter);
    assert!(ui.app.memory.shown && ui.app.memory.query == "#tagged" && ui.sees("notes/B.md"), "a tag shows its notes");
}

#[test]
fn searching_finds_everything_and_opens_it_at_the_line() {
    let mut ui = Ui::with_memory();
    ui.open("fresh/main.py");
    ui.press(CTRL_SHIFT, Key::B);
    ui.typing("midnight stations");
    ui.click("weather/clean.py");
    assert!(ui.sees("Line 63, Column 1"), "{:?}", ui.cursor());
    ui.press(CTRL_SHIFT, Key::B);
    assert!(ui.sees("weather/clean.py"), "the search is still there");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.memory.shown && ui.sees("clinic"), "the first Escape clears the search");
    ui.typing("zzzz");
    assert!(ui.sees("Nothing found. Try other words."));
    ui.press(Modifiers::NONE, Key::Escape);
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing("y");
    assert!(ui.text().contains("y    # Stations"), "the keyboard is back on the page");
}

#[test]
fn it_learns_while_you_work() {
    let mut ui = Ui::with_memory();
    ui.open("fresh/main.py");
    ui.typing("# giraffe ");
    ui.ctrl(Key::S);
    ui.app.open_folder(&ui.ctx.clone(), ui.at("clinic"));
    ui.settle();
    ui.ask("giraffe");
    assert!(ui.context().contains("# giraffe print(1)"), "{}", ui.context());
    // After a restart it reads everything again, before it answers the first question.
    let mut again = Ui::empty();
    again.app.settings = ui.app.settings.clone();
    again.app.agents.connected = vec![Agent::Claude];
    again.app.open_folder(&again.ctx.clone(), ui.at("clinic"));
    while again.app.workspace.is_none() {
        again.frame(vec![]);
    }
    again.app.agents.draft = "giraffe".into();
    again.app.ask(&again.ctx.clone());
    again.settle();
    assert!(again.context().contains("# giraffe print(1)"));
}

#[test]
fn personal_numbers_in_notes_are_pointed_out_and_never_shared() {
    let mut ui = Ui::with_memory();
    ui.make("notes/Case.md", "# Case\n\nSSN 123-45-6789 for the giraffe\n");
    ui.app.open_at(&ui.ctx.clone(), ui.at("notes/Case.md"), None);
    ui.settle();
    ui.typing(" ");
    ui.ctrl(Key::S);
    assert!(ui.message().starts_with("Saved Case.md. Line 3 has what looks like a Social Security number."), "{}", ui.message());
    ui.ask("What about the giraffe?");
    assert!(ui.context().contains("SSN [left out] for the giraffe"), "{}", ui.context());
}

#[test]
fn smoke_the_second_memory_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let mut ui = Ui::empty();
        ui.size = size;
        ui.app.show_memory(&ui.ctx.clone());
        ui.settle();
        let mut ui = Ui { size, ..Ui::with_memory() };
        for i in 0..30 {
            ui.make(&format!("notes/Note {i}.md"), &format!("[[Note {}]] [[Missing {i}]] #tag{} {}", i * 7 % 30, i % 4, "words ".repeat(90)));
        }
        ui.app.learn(&ui.ctx.clone(), None);
        ui.app.show_memory(&ui.ctx.clone());
        ui.settle();
        ui.app.memory.query = "words".into();
        ui.settle();
        ui.app.offer_note(&ui.ctx.clone(), "A name".into(), "text ".repeat(900));
        ui.settle();
        ui.app.dialog = None;
        ui.app.open_at(&ui.ctx.clone(), ui.at("notes/Note 1.md"), None);
        ui.settle();
        assert!(ui.sees_part("Linked from") || ui.sees("Note 7"), "{:?}", ui.nodes);
        ui.keys_of(Command::ReadOrWrite);
        ui.typing("[[");
        ui.press(Modifiers::NONE, Key::ArrowDown);
        ui.press(Modifiers::NONE, Key::Tab);
        assert!(ui.text().contains("]][[Note"), "{}", &ui.text()[..60]);
    }
}

// ---- Projects

#[test]
fn a_new_project_is_created_and_opened_from_one_page() {
    let mut ui = Ui::empty();
    ui.click("New Project…");
    ui.typing("Flu Season");
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("Creates data/raw/") && l.contains("scripts/01-load.R")), "{:?}", ui.nodes);
    ui.click("Python Analysis");
    assert!(ui.nodes.iter().any(|(l, _)| l.contains("scripts/01_load.py") && !l.contains("01-load.R")));
    let home = ui.at("Projects");
    assert!(ui.sees(&format!("Goes in {home}")));
    assert!(!ui.dir.0.join("Projects").exists(), "nothing is created before the user agrees");
    ui.click("Create Project");
    assert_eq!(ui.app.workspace.as_ref().unwrap().root, Machine::Local.join(&home, "Flu Season"));
    assert!(ui.disk("Projects/Flu Season/README.md").starts_with("# Flu Season\n\nThe [user guide](docs/user-guide.md)"));
    assert!(ui.app.planning.shown && ui.sees("What should be ready first?"), "a project starts with its plan");
    assert!(ui.app.dialog.is_none() && ui.dir.0.join("Projects/Flu Season/data/raw").is_dir());
    assert!(ui.app.sessions.is_empty(), "no program is started");
}

#[test]
fn a_new_project_can_be_created_in_the_smallest_window() {
    let mut ui = Ui::empty();
    ui.size = vec2(720.0, 460.0);
    ui.settle();
    ui.click("New Project…");
    ui.typing("Flu Season");
    let screen = Rect::from_min_size(pos2(0.0, 0.0), ui.size);
    for label in ["New Project", "Cancel", "Create Project", "Use Existing Folder…"] {
        let (_, rect) = ui.nodes.iter().rfind(|(l, _)| l == label).unwrap_or_else(|| panic!("{label} is missing: {:?}", ui.nodes));
        assert!(screen.contains_rect(*rect), "{label} is outside the window: {rect:?}");
    }
    ui.click("Create Project");
    assert!(ui.disk("Projects/Flu Season/README.md").starts_with("# Flu Season\n"));
    ui.app.run(&ui.ctx.clone(), Command::NewProject);
    ui.settle();
    ui.typing("Flu Season");
    let (_, why) = ui.nodes.iter().find(|(l, _)| l == "There is a project with this name already").expect("it says why the button is off");
    assert!(screen.contains_rect(*why), "{why:?}");

    // An ordinary window shows everything at once.
    let mut ui = Ui::empty();
    ui.size = vec2(1100.0, 720.0);
    ui.settle();
    ui.click("New Project…");
    let bottom = |ui: &Ui, start: &str| ui.nodes.iter().rfind(|(l, _)| l.starts_with(start)).unwrap().1.bottom();
    assert!(bottom(&ui, "Goes in ") < bottom(&ui, "Create Project") - 30.0, "{:?}", ui.nodes);
}

#[test]
fn a_new_project_has_a_guide_and_its_agents_know_that() {
    let mut ui = Ui::with_worker(|asked, _, say| say(crate::worker::pretend::text(&format!("<{asked}>"))));
    ui.app.settings.home = Some(ui.at("Projects"));
    ui.app.run(&ui.ctx.clone(), Command::NewProject);
    ui.settle();
    ui.typing("Flu Season");
    assert!(ui.nodes.iter().any(|(l, _)| l.contains("README.md, docs/user-guide.md, AGENTS.md")), "{:?}", ui.nodes);
    ui.click("Create Project");
    ui.click("Guide");
    ui.wait_for(|ui| ui.sees("How to Use Flu Season"));
    assert!(ui.app.guide.shown && ui.sees("What you need"), "{:?}", ui.nodes);
    assert!(ui.sees("Nobody has written this guide yet."));
    ui.click("Ask Claude Code to Write It");
    assert!(ui.app.agents.draft.contains("write the user guide of this project in docs/user-guide.md"), "{}", ui.app.agents.draft);
    ui.app.agents.focus = true;
    ui.settle();
    ui.press(Modifiers::NONE, Key::Enter);
    ui.answered();
    let entries = &ui.app.agents.tasks[0].entries;
    assert!(entries.contains(&Entry::Step("Knows AGENTS.md".into())), "{entries:?}");
    assert!(matches!(entries.last(), Some(Entry::Agent(t)) if t.starts_with("<[Instructions]\n\n")), "{entries:?}");
    ui.ask("And now?");
    ui.answered();
    assert!(matches!(ui.app.agents.tasks[0].entries.last(), Some(Entry::Agent(t)) if t == "<And now?>"), "once is enough: {:?}", ui.app.agents.tasks[0].entries);

    // The list of files follows what happens in the project, also on the page that is open.
    ui.click("README, for people who work on it");
    assert!(ui.sees("scripts/01-load.R") && ui.sees("Load the original data."), "{:?}", ui.nodes);
    let readme = ui.at("Projects/Flu Season/README.md");
    ui.app.open(&ui.ctx.clone(), readme);
    ui.settle();
    ui.make("Projects/Flu Season/app.R", "# Shows the visits of each clinic.\n");
    ui.app.check_files(&ui.ctx.clone());
    ui.wait_for(|ui| ui.front_doc().is_some_and(|d| d.text.contains("| `app.R` | Shows the visits of each clinic. |")));
    // While somebody writes in it, Chevron leaves it alone.
    ui.typing("Mine. ");
    assert!(ui.message().starts_with("This page is open for reading.") && !ui.text().contains("Mine"), "{}", ui.message());
    ui.keys_of(Command::ReadOrWrite);
    ui.typing("Mine. ");
    ui.make("Projects/Flu Season/b.R", "# Another one.\n");
    ui.app.check_files(&ui.ctx.clone());
    ui.settle();
    assert!(!ui.disk("Projects/Flu Season/README.md").contains("b.R"));
    ui.ctrl(Key::S);
    ui.wait_for(|ui| ui.front_doc().is_some_and(|d| d.text.contains("`b.R`") && d.text.contains("Mine. ")));
}

#[test]
fn a_guide_shows_its_pictures_and_where_one_is_missing() {
    let mut ui = Ui::with_board(&["kind: task|Start"]);
    ui.make("Flu Watch/docs/user-guide.md", "# How to Use Flu Watch\n\nShows the flu.\n\n## First steps\n\n1. Open the **Trends** page. See [the plan](plan.md) or [the README](../README.md).\n\n   ![The start page with two clinics](images/start.png)\n\n2. Choose a clinic.\n\n| Colour | Meaning |\n|---|---|\n| Blue | North |\n\n![Elsewhere](https://example.org/a.png)\n");
    ui.make("Flu Watch/docs/plan.md", "# Plan\n");
    ui.app.run(&ui.ctx.clone(), Command::ShowGuide);
    ui.wait_for(|ui| ui.sees("How to Use Flu Watch"));
    assert!(ui.sees("Missing picture: The start page with two clinics") && ui.sees("Blue"), "{:?}", ui.nodes);
    assert!(ui.sees_part("One picture is missing.") && ui.sees_part("README.md has no link to docs/user-guide.md."), "{:?}", ui.nodes);
    assert!(ui.sees("Picture elsewhere: Elsewhere"), "nothing is loaded from the network");

    ui.click("Paste Picture");
    assert!(ui.sees("Add This Picture?") && !ui.dir.0.join("Flu Watch/docs/images").exists(), "somebody has to look at it first");
    ui.click("Cancel");
    assert!(!ui.dir.0.join("Flu Watch/docs/images").exists());
    ui.click("Paste Picture");
    ui.click("Add to Guide");
    assert!(ui.dir.0.join("Flu Watch/docs/images/start.png").exists() && ui.app.dialog.is_none());
    ui.wait_for(|ui| ui.sees("The start page with two clinics"));
    assert!(!ui.sees_part("Missing picture") && !ui.sees_part("One picture is missing."), "{:?}", ui.nodes);

    // Another one from a file, but only a real picture.
    let file = ("docs/images/start.png".to_owned(), "The start page".to_owned());
    ui.app.choose_picture(file.0.clone(), file.1.clone());
    ui.settle();
    assert_eq!(ui.asked_for(), Some(Pick::Picture));
    ui.make("no.png", "text");
    let bad = ui.at("no.png");
    ui.app.picker = None;
    ui.app.use_pick(&ui.ctx.clone(), Pick::Picture, Some(bad), false);
    ui.settle();
    assert_eq!(ui.message(), "Only PNG pictures can go into a guide.");
    let good = ui.at("Flu Watch/docs/images/start.png");
    ui.app.choose_picture(file.0, file.1);
    ui.app.use_pick(&ui.ctx.clone(), Pick::Picture, Some(good), false);
    ui.app.pick = None;
    ui.settle();
    assert!(ui.sees("Replace This Picture?"));
    ui.click("Replace");
    assert!(ui.app.dialog.is_none(), "{}", ui.message());

    // One file for everybody else.
    ui.click("Save as Web Page…");
    assert_eq!(ui.asked_for(), Some(Pick::WebPage));
    assert_eq!(ui.app.picker.as_ref().unwrap().name, "Flu Watch User Guide.html");
    ui.app.picker = None;
    let page = ui.at("page.html");
    ui.app.use_pick(&ui.ctx.clone(), Pick::WebPage, Some(page), false);
    ui.settle();
    assert!(ui.disk("page.html").contains("<img src=\"data:image/png;base64,") && ui.message().starts_with("Saved page.html"), "{}", ui.message());

    // Links stay inside of the project, and the code can be newer than the guide.
    ui.app.follow_guide(&ui.ctx.clone(), "../README.md");
    assert_eq!(ui.app.guide.which, crate::guide::Which::Readme);
    ui.app.follow_guide(&ui.ctx.clone(), "../../secret.txt");
    ui.app.guide.which = Default::default();
    let old = std::time::SystemTime::now() - Duration::from_secs(9_000);
    std::fs::File::options().write(true).open(ui.dir.0.join("Flu Watch/docs/user-guide.md")).unwrap().set_modified(old).unwrap();
    ui.app.look_at_guide(&ui.ctx.clone());
    ui.wait_for(|ui| ui.sees_part("plot.R has changed since the guide was written."));
    ui.click("It Is Still Right");
    ui.wait_for(|ui| !ui.sees_part("plot.R has changed"));
    ui.app.follow_guide(&ui.ctx.clone(), "plan.md");
    ui.wait_for(|ui| ui.app.page_shown() && ui.front_doc().is_some_and(|d| d.title() == "plan.md"));
}

#[test]
fn the_contents_of_a_guide_lead_to_its_sections() {
    let mut ui = Ui::with_board(&["kind: task|Start"]);
    let middle = "Some words that take up room.\n\n".repeat(80);
    ui.make("Flu Watch/docs/user-guide.md", &format!("# How to Use Flu Watch\n\n[Go to the end](#how-to-stop)\n\n{middle}## How to stop\n\nClose the window.\n\n{middle}"));
    ui.app.run(&ui.ctx.clone(), Command::ShowGuide);
    ui.wait_for(|ui| ui.sees("Go to the end"));
    let top = |ui: &Ui| ui.nodes.iter().find(|n| n.0 == "How to stop").map(|n| n.1.top());
    assert!(top(&ui).is_none_or(|y| y > ui.size.y), "it is far below");
    // The line is as wide as the page, and only its words are a link.
    let line = ui.nodes.iter().find(|n| n.0 == "Go to the end").unwrap().1;
    ui.click_at(line.left_center() + eframe::egui::vec2(20.0, 0.0));
    ui.wait_for(|ui| top(ui).is_some_and(|y| (0.0..ui.size.y / 3.0).contains(&y)));
    assert!(ui.app.guide.goal.is_none());
    // A part that does not exist changes nothing.
    ui.app.follow_guide(&ui.ctx.clone(), "#nowhere");
    ui.settle();
    assert!(ui.app.guide.goal.is_none() && ui.app.guide.shown);
}

#[test]
fn every_part_of_our_own_guide_can_be_reached() {
    let mut ui = Ui::with_board(&["kind: task|Start"]);
    let guide = include_str!("../docs/user-guide.md");
    ui.make("Flu Watch/docs/user-guide.md", guide);
    ui.app.run(&ui.ctx.clone(), Command::ShowGuide);
    ui.wait_for(|ui| ui.sees("Contents"));
    let parts: Vec<(&str, &str)> = guide.lines().filter_map(|l| l.strip_prefix("- [")?.strip_suffix(')')?.split_once("](")).filter(|p| p.1.starts_with('#')).collect();
    assert!(parts.len() > 30, "{parts:?}");
    for (name, link) in parts {
        ui.app.follow_guide(&ui.ctx.clone(), link);
        // The last ones cannot come up to the top, because the page ends there.
        ui.wait_for(|ui| ui.app.guide.goal.is_none() && ui.nodes.iter().any(|n| n.0 == name && (0.0..ui.size.y).contains(&n.1.top())));
    }
}

#[test]
fn a_project_without_a_guide_can_start_one() {
    let mut ui = Ui::with_board(&["kind: task|Start"]);
    let before = ui.disk("Flu Watch/README.md");
    ui.press(CTRL_SHIFT, Key::U);
    ui.wait_for(|ui| ui.sees("This project has no user guide yet"));
    assert!(!ui.dir.0.join("Flu Watch/docs").exists() && !ui.dir.0.join("Flu Watch/AGENTS.md").exists(), "looking changes nothing");
    ui.click("Start the Guide");
    ui.wait_for(|ui| ui.sees("How to Use Flu Watch"));
    assert_eq!(ui.disk("Flu Watch/README.md"), before);
    assert!(ui.disk("Flu Watch/AGENTS.md").contains("part of the work"));
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(!ui.app.guide.shown);
}

#[test]
fn a_review_says_when_the_guide_was_left_out() {
    let mut ui = Ui::with_board(&["kind: task|Start"]);
    let root = ui.at("Flu Watch");
    ui.letter(&root, What::Edit { name: "plot.R".into(), old: "plot(1)".into(), new: "plot(2)".into() });
    ui.ctrl(Key::R);
    assert!(ui.sees("The README and the user guide stay as they are."), "{:?}", ui.nodes);
    ui.click("Ask Claude Code About Them");
    assert!(ui.copied.starts_with("You changed plot.R. Compare README.md and docs/user-guide.md"), "{:?}", ui.copied);
    assert!(!ui.sees("The README and the user guide stay as they are."), "it is said once");
}

#[test]
fn smoke_guides_at_every_size() {
    let mut ui = Ui::with_board(&["kind: task|Start"]);
    let long = "word ".repeat(120);
    let wide = "w".repeat(400);
    ui.make("Flu Watch/docs/user-guide.md", &format!("# {long}\n\n{long}\n\n{wide} `{wide}` [{long}](https://example.org)\n\n> {long}\n\n1. {long}\n   - {long}\n     - {wide}\n\n![{long}](images/{}.png)\n![](images/b.png)\n\n| {long} | b | {wide} |\n|---|---|---|\n| 1 | {long} |\n\n```\n{wide}\n```\n\n---\n\n## \n", "a".repeat(60)));
    ui.make("Flu Watch/docs/images/b.png", "broken");
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
        ui.size = size;
        ui.app.show_guide(&ui.ctx.clone());
        ui.wait_for(|ui| ui.app.guide.loaded);
        ui.app.guide.which = crate::guide::Which::Readme;
        ui.settle();
        ui.app.guide.which = Default::default();
        for image in [egui::ColorImage::filled([4000, 9], egui::Color32::RED), egui::ColorImage::filled([9, 4000], egui::Color32::RED)] {
            ui.app.offer_picture("docs/images/a.png".into(), long.clone(), std::sync::Arc::new(image));
            ui.settle();
        }
        ui.app.dialog = None;
        ui.app.back();
        ui.settle();
    }
}

#[test]
fn a_project_name_that_is_taken_is_noticed_while_typing() {
    let mut ui = Ui::empty();
    ui.make("Projects/Flu/README.md", "mine");
    ui.look();
    ui.app.run(&ui.ctx.clone(), Command::NewProject);
    ui.settle();
    ui.typing("flu");
    if cfg!(windows) {
        assert!(ui.sees("There is a project with this name already"));
        ui.press(Modifiers::NONE, Key::Enter);
        assert!(ui.app.dialog.is_some() && ui.app.workspace.is_none());
    }
    // Enter works from the keyboard as soon as the name is free.
    ui.click("R Analysis");
    ui.app.dialog = Some(Dialog::Project(Default::default()));
    ui.settle();
    ui.typing("Flu 2");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.dir.0.join("Projects/Flu 2/scripts/01-load.R").exists());
    assert_eq!(ui.disk("Projects/Flu/README.md"), "mine");
}

#[test]
fn a_project_that_cannot_be_created_keeps_what_was_typed() {
    let mut ui = Ui::empty();
    // A file where the folder should be.
    ui.write("Projects", "");
    ui.app.run(&ui.ctx.clone(), Command::NewProject);
    ui.settle();
    ui.typing("Flu");
    ui.click("Create Project");
    assert!(ui.message().starts_with("Could not create the project: "), "{}", ui.message());
    assert!(matches!(&ui.app.dialog, Some(Dialog::Project(d)) if d.name == "Flu"));
}

#[test]
fn projects_go_where_the_user_wants_them() {
    let mut ui = Ui::empty();
    ui.app.run(&ui.ctx.clone(), Command::NewProject);
    ui.settle();
    ui.typing("Flu");
    ui.click("Change…");
    assert_eq!(ui.asked_for(), Some(Pick::Home));
    // The folder does not exist yet, so it starts at the one above.
    assert!(same_path(&ui.app.picker.as_ref().unwrap().explorer.folder, &ui.at("")));
    ui.click("New Folder");
    ui.typing("elsewhere");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.click("Choose");
    let elsewhere = ui.at("elsewhere");
    assert!(ui.sees(&format!("Goes in {elsewhere}")));
    ui.click("Create Project");
    assert!(ui.dir.0.join("elsewhere/Flu/README.md").exists() && !ui.dir.0.join("Projects").exists());
}

#[test]
fn the_name_of_the_project_switches_to_another_one() {
    let mut ui = Ui::empty();
    ui.make("Projects/one/a.txt", "");
    ui.make("Projects/two/b.txt", "");
    ui.look();
    let projects = ["one", "two"].map(|p| Machine::Local.join(&ui.at("Projects"), p));
    assert!(projects.iter().all(|p| ui.sees(p)), "the welcome page lists them");
    ui.click(&projects[0]);
    ui.click("Switch Project");
    let close = format!("Close Folder {}", view::keys(Command::CloseFolder));
    assert!(ui.sees("two") && ui.sees("New Project…") && ui.sees(&close), "{:?}", ui.nodes);
    ui.click("two");
    assert!(ui.sees("b.txt") && !ui.sees("a.txt"));
    // The first one is still open, and there again once the second one is closed.
    ui.click("Switch Project");
    ui.click(&close);
    assert!(ui.sees("a.txt") && !ui.sees("b.txt"));
    ui.click("Switch Project");
    ui.click(&close);
    assert!(ui.app.workspace.is_none());
}

#[test]
fn the_second_memory_knows_every_project_in_the_folder() {
    let mut ui = Ui::with_memory();
    ui.make("Projects/tides/README.md", "# Tides\n\nPredicts the giraffe tide.\n");
    ui.make("Projects/private/README.md", "# Private\n\nAlso about a giraffe.\n");
    ui.app.forget_project(&ui.ctx.clone(), &ui.at("Projects/private"));
    ui.look();
    ui.ask("Where is the giraffe?");
    let context = ui.context().to_owned();
    assert!(context.contains("- tides: Predicts the giraffe tide.") && !context.contains("Also about"), "{context}");

    // Its data folder is left out, also when a text is in it.
    ui.app.run(&ui.ctx.clone(), Command::NewProject);
    ui.settle();
    ui.typing("Flu");
    ui.press(Modifiers::NONE, Key::Tab);
    ui.typing("Counts flu visits");
    ui.click("Create Project");
    ui.make("Projects/Flu/data/raw/notes.md", "a walrus\n");
    ui.app.learn(&ui.ctx.clone(), None);
    ui.settle();
    let flu = ui.app.memory.index.places.iter().find(|p| p.name == "Flu").expect("it is known at once");
    assert!(flu.pages.iter().any(|p| p.name == "README.md") && !flu.pages.iter().any(|p| p.name.starts_with("data/")));
    ui.app.open_folder(&ui.ctx.clone(), ui.at("fresh"));
    ui.settle();
    ui.ask("Which flu visits were there?");
    assert!(ui.context().contains("Flu/README.md") && ui.context().contains("Counts flu visits.") && !ui.context().contains("walrus"), "{}", ui.context());
}

#[test]
fn a_search_without_result_can_become_a_note() {
    // Tall enough to see the end of the page.
    let mut ui = Ui { size: vec2(1280.0, 1600.0), ..Ui::with_memory() };
    ui.settle();
    ui.click("Memory Alpha");
    ui.typing("Walrus counts");
    ui.click("Write a Note Called “Walrus counts”");
    assert!(matches!(&ui.app.dialog, Some(Dialog::Note { name, .. }) if name == "Walrus counts"));
    ui.app.dialog = None;
    ui.app.memory.query.clear();
    ui.settle();
    ui.click("Show in Explorer");
    assert!(ui.app.exploring && same_path(&ui.app.explorer.folder, &ui.at("notes")), "it does not leave the project");
}

#[test]
fn smoke_new_project_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let mut ui = Ui { size, ..Ui::new() };
        ui.app.run(&ui.ctx.clone(), Command::NewProject);
        ui.settle();
        ui.typing(&"A very long name ".repeat(20));
        for kind in crate::project::Kind::ALL {
            if let Some(Dialog::Project(draft)) = &mut ui.app.dialog {
                draft.kind = kind;
            }
            ui.settle();
        }
        ui.press(Modifiers::NONE, Key::Escape);
        assert!(ui.app.dialog.is_none());
    }
}

// ---- The board

impl Ui {
    /// A project called Flu Watch, with its board on show.
    fn with_board(items: &[&str]) -> Self {
        let mut ui = Self::empty();
        ui.make("Flu Watch/README.md", "# Flu Watch\n");
        ui.make("Flu Watch/plot.R", "plot(1)\n");
        for (i, text) in items.iter().enumerate() {
            ui.make(&format!("Flu Watch/board/FW-{}.md", i + 1), &format!("---\n{}\norder: {i}\n---\n\n# {}\n", text.split_once('|').unwrap().0.trim().replace("; ", "\n"), text.split_once('|').unwrap().1.trim()));
        }
        let folder = ui.at("Flu Watch");
        ui.app.open_folder(&ui.ctx, folder);
        ui.settle();
        ui.ctrl(Key::K);
        ui
    }

    fn item(&self, key: &str) -> crate::board::Item {
        crate::board::Item::parse(key, &self.disk(&format!("Flu Watch/board/{key}.md"))).unwrap()
    }

    /// The place of the first thing whose label starts like this.
    fn place(&self, start: &str) -> Rect {
        self.nodes.iter().find(|(l, _)| l.starts_with(start)).unwrap_or_else(|| panic!("nothing starts with {start:?}: {:?}", self.nodes)).1
    }

    fn drag_to(&mut self, from: egui::Pos2, to: egui::Pos2) {
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![button(from, true)]);
        for step in 1..=5 {
            self.frame(vec![Event::PointerMoved(from + (to - from) * (step as f32 / 5.0))]);
        }
        self.frame(vec![button(to, false)]);
        self.settle();
    }
}

#[test]
fn a_project_is_planned_from_its_first_milestone() {
    use crate::board::{Kind, State};
    let mut ui = Ui::empty();
    ui.click("New Project…");
    ui.typing("Flu Watch");
    if let Some(Dialog::Project(draft)) = &mut ui.app.dialog {
        draft.goal = "A first report".into();
    }
    ui.settle();
    ui.click("Create Project");
    assert!(ui.sees("Milestone A first report"), "{:?}", ui.nodes);
    let at = |name: &str| format!("Projects/Flu Watch/board/{name}.md");
    let item = |ui: &Ui, key: &str| crate::board::Item::parse(key, &ui.disk(&at(key))).unwrap();
    // One task after another from the keyboard, and each belongs to the milestone that is on show.
    ui.click("Milestone A first report");
    ui.app.planning.focus = true;
    ui.settle();
    for title in ["Load the visits", "Plot every week"] {
        ui.typing(title);
        ui.press(Modifiers::NONE, Key::Enter);
    }
    assert_eq!(ui.message(), "Added FW-3");
    let plot = item(&ui, "FW-3");
    assert_eq!((plot.title.as_str(), plot.part_of.as_deref(), plot.state), ("Plot every week", Some("FW-1"), State::ToDo));
    // Everything else has its place in the sheet.
    ui.click("FW-3 Plot every week");
    ui.click("Set to Review");
    if let Some(Dialog::Card(card)) = &mut ui.app.dialog {
        card.point = "It shows every week".into();
        card.comment = "Use the colours of the team.".into();
        card.item.after = vec!["FW-2".into()];
        card.due = "soon".into();
    }
    ui.settle();
    assert!(ui.sees("Write it like 2027-01-31"));
    ui.click("Save");
    assert!(ui.app.dialog.is_some(), "a day that is none is not saved");
    if let Some(Dialog::Card(card)) = &mut ui.app.dialog {
        card.due = "2027-01-31".into();
    }
    ui.settle();
    ui.click("Save");
    let plot = item(&ui, "FW-3");
    assert_eq!((plot.state, plot.after, plot.due.unwrap().to_string()), (State::Review, vec!["FW-2".to_owned()], "2027-01-31".into()));
    assert_eq!(plot.points, [(false, "It shows every week".into())]);
    assert!(plot.log.len() == 1 && plot.log[0].ends_with(&format!(" {}: Use the colours of the team.", ui.app.my_name())), "{:?}", plot.log);
    // An epic with the sheet.
    ui.click("New Epic…");
    ui.typing("Pictures");
    ui.press(Modifiers::NONE, Key::Enter);
    let epic = item(&ui, "FW-4");
    assert_eq!((epic.kind, epic.part_of.as_deref()), (Kind::Epic, Some("FW-1")));
    ui.click("Epic Pictures");
    assert!(!ui.nodes.iter().any(|(l, _)| l.starts_with("FW-3 ")), "only what belongs to the epic");
    ui.click("Show Everything");
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("FW-3 ")));
}

#[test]
fn cards_are_moved_with_the_mouse() {
    use crate::board::State;
    let mut ui = Ui::with_board(&["kind: task|One", "kind: task|Two", "kind: task; who: Sam|Three", "kind: task; state: doing|Four", "kind: task; state: done|Five"]);
    let order = |ui: &Ui| ui.app.planning.board.column(State::ToDo).map(|i| i.title.clone()).collect::<Vec<_>>();
    // Inside a column.
    let (one, three) = (ui.place("FW-1 One"), ui.place("FW-3 Three"));
    ui.drag_to(three.center(), one.left_top() + vec2(20.0, 3.0));
    assert_eq!(order(&ui), ["Three", "One", "Two"]);
    assert_eq!(ui.item("FW-3").who.as_deref(), Some("Sam"), "it still belongs to the same person");
    let (three, two) = (ui.place("FW-3 Three"), ui.place("FW-2 Two"));
    ui.drag_to(three.center(), two.center_bottom() - vec2(0.0, 2.0));
    assert_eq!(order(&ui), ["One", "Two", "Three"]);
    // To another one, where it lands below what is there.
    let (one, four) = (ui.place("FW-1 One"), ui.place("FW-4 Four"));
    ui.drag_to(one.center(), four.center_bottom() + vec2(0.0, 30.0));
    let moved = ui.item("FW-1");
    assert_eq!((moved.state, moved.who), (State::Doing, Some(ui.app.my_name())), "who starts something works on it");
    assert!(moved.order > ui.item("FW-4").order);
    // The last thing that was finished is on top.
    let five = ui.place("FW-5 Five");
    let one = ui.place("FW-1 One");
    ui.drag_to(one.center(), five.center_top() + vec2(0.0, 2.0));
    assert!(ui.item("FW-1").state == State::Done && ui.place("FW-1 One").top() < ui.place("FW-5 Five").top());
    // Let go elsewhere, and nothing happens.
    let two = ui.place("FW-2 Two");
    ui.drag_to(two.center(), pos2(900.0, 6.0));
    assert_eq!((order(&ui), ui.item("FW-2").state), (vec!["Two".to_owned(), "Three".into()], State::ToDo));
    assert!(ui.app.dialog.is_none(), "dragging is not a click");
}

#[test]
fn a_plan_from_an_agent_needs_a_yes() {
    use crate::board::{Idea, Kind};
    let mut ui = Ui::with_board(&["kind: milestone|First report"]);
    ui.app.back();
    ui.settle();
    let idea = |id: &str, kind, title: &str, part_of: &str| Idea { id: id.into(), kind, title: title.into(), part_of: Some(part_of.into()), done_when: vec!["It works".into()], ..Default::default() };
    let ideas = vec![idea("data", Kind::Epic, "Data", "FW-1"), idea("a", Kind::Task, "Load the visits", "data"), Idea { after: vec!["a".into()], ..idea("b", Kind::Task, "Clean the visits", "data") }, idea("c", Kind::Task, "Rewrite everything", "FW-1")];
    let root = ui.at("Flu Watch");
    ui.letter(&root, What::Plan { ideas: ideas.clone() });
    assert_eq!(ui.message(), "Claude Code proposes a plan. It is on the board.");
    assert_eq!(fs::read_dir(ui.dir.0.join("Flu Watch/board")).unwrap().count(), 1, "nothing is added yet");
    ui.ctrl(Key::R);
    assert!(ui.app.planning.shown && ui.sees("Test it."), "Review Changes leads there too");
    ui.click("Include Rewrite everything");
    ui.click("Details of Load the visits");
    assert!(ui.sees("•  It works"), "{:?}", ui.nodes);
    ui.click("Add 3 to Board");
    assert_eq!(ui.message(), "Added 3 items to the board");
    assert_eq!(ui.answers(), [Answer::Accepted]);
    assert_eq!((ui.item("FW-4").after, ui.item("FW-4").part_of.as_deref()), (vec!["FW-3".to_owned()], Some("FW-2")));
    assert!(ui.sees("FW-4 Clean the visits, Waits for FW-3"), "{:?}", ui.nodes);
    ui.letter(&root, What::Plan { ideas: vec![idea("x", Kind::Task, "Something else", "FW-1")] });
    ui.click("Reject Plan");
    assert_eq!(ui.answers(), [Answer::Accepted, Answer::Rejected]);
    assert!(ui.app.planning.plans.is_empty() && ui.app.planning.board.items.len() == 4);
    // Answered in another window.
    let id = ui.letter(&root, What::Plan { ideas: vec![idea("x", Kind::Task, "Something else", "FW-1")] });
    let mailbox = ui.app.outside.mailbox.clone().unwrap();
    mailbox.answer(&id, Answer::Rejected).unwrap();
    ui.app.receive(&ui.ctx.clone(), mailbox.all());
    assert!(ui.app.planning.plans.is_empty());
}

/// A plan as an agent sends it: an epic with two tasks, or only tasks for something that is there.
fn made_up_plan(below: Option<&str>) -> serde_json::Value {
    use serde_json::json;
    let task = |id: &str, title: &str, after: &[&str]| json!({ "id": id, "kind": "task", "title": title, "part_of": below.unwrap_or("data"), "done_when": ["It works"], "after": after });
    let mut items = vec![task("load", "Load the visits", &[]), task("clean", "Clean the visits", &["load"])];
    if below.is_none() {
        items.insert(0, json!({ "id": "first", "kind": "milestone", "title": "A first report" }));
        items.insert(1, json!({ "id": "data", "kind": "epic", "title": "Data", "part_of": "first" }));
    }
    json!({ "why": "Data first, as everything needs it.", "items": items })
}

#[test]
fn an_agent_plans_and_the_user_only_accepts() {
    use crate::worker::pretend::{text, tool};
    let mut ui = Ui::with_worker(|asked, act, say| {
        assert!(asked.contains("Plan this project for me. This is what I want: A report for three clinics.\n\n"), "{asked}");
        say(tool("propose_plan", serde_json::json!({})));
        let answer = act("propose_plan", made_up_plan(None));
        assert!(answer.contains("It takes the place of this one"), "{answer}");
        say(text("The plan is on your board."));
    });
    ui.make("Flu Watch/README.md", "# Flu Watch\n");
    let folder = ui.at("Flu Watch");
    ui.app.open_folder(&ui.ctx.clone(), folder);
    ui.settle();
    // What the user is writing to an agent stays there.
    ui.app.agents.draft = "Something else".into();
    ui.ctrl(Key::K);
    ui.typing("A report for three clinics");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(!ui.sees("What should be ready first?") && ui.app.planning.quick.is_empty(), "{:?}", ui.nodes);
    ui.wait_for(|ui| ui.sees("Add 4 to Board"));
    ui.answered();
    assert!(ui.sees("Data first, as everything needs it.") && !ui.sees("Stop"));
    assert!(!std::path::Path::new(&ui.at("Flu Watch/board")).exists(), "nothing is added yet");
    assert_eq!((ui.app.agents.current, ui.app.agents.draft.as_str(), ui.app.agents.tasks[0].title.as_str()), (None, "Something else", "Plan Flu Watch"));
    ui.click("Add 4 to Board");
    assert!(ui.sees("FW-4 Clean the visits, Waits for FW-3"), "{:?}", ui.nodes);
    assert!(ui.app.planning.planners.is_empty() && ui.sees("New Task…"));
}

#[test]
fn an_agent_that_asks_back_gets_an_answer_and_plans_again() {
    use crate::worker::pretend::text;
    let mut ui = Ui::with_worker(|asked, act, say| {
        let made = |plan| assert!(act("propose_plan", plan).contains("The user will see this"));
        if asked.ends_with("Per week") {
            made(made_up_plan(Some("FW-2")));
        } else if asked.ends_with("Only one") {
            let mut plan = made_up_plan(Some("FW-2"));
            plan["items"].as_array_mut().unwrap().pop();
            made(plan);
        } else {
            assert!(asked.contains("Plan FW-2 “Report” for me.\n\nRead it on the board together with its specification"), "{asked}");
            say(text("Is the report per week or per day?"));
        }
    });
    let _place = ui.keep_a_log();
    for (name, text) in [("README.md", "# Flu Watch\n"), ("board/FW-1.md", "---\nkind: milestone\n---\n\n# Spring\n"), ("board/FW-2.md", "---\nkind: epic\npart of: FW-1\n---\n\n# Report\n")] {
        ui.make(&format!("Flu Watch/{name}"), text);
    }
    let folder = ui.at("Flu Watch");
    ui.app.open_folder(&ui.ctx.clone(), folder);
    ui.settle();
    ui.ctrl(Key::K);
    // A board without tasks says what comes next, and an epic can be planned by itself.
    assert!(ui.sees("What has to be done for it?") && ui.sees("Plan with Claude Code"));
    ui.click("Epic Report");
    ui.click("Ask Claude Code to Plan It");
    ui.wait_for(|ui| ui.sees("Answer…"));
    assert!(ui.sees("Is the report per week or per day?"), "{:?}", ui.nodes);
    ui.click("Answer…");
    ui.typing("Per week");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.wait_for(|ui| ui.sees("Add 2 to Board"));
    ui.answered();
    assert!(!ui.sees("Answer…") && !ui.sees("Stop") && ui.app.agents.tasks.len() == 1);
    // The user wants it to be different. The new plan takes the place of the old one.
    ui.click("Ask for Changes…");
    ui.typing("Only one");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.wait_for(|ui| ui.sees("Add 1 to Board"));
    ui.answered();
    assert!(!ui.sees("Add 2 to Board"));
    ui.click("Add 1 to Board");
    assert_eq!(ui.answers(), [Answer::Failed("Your newer plan took its place.".into()), Answer::Accepted]);
    let decided: Vec<String> = ui.logged("Agents").into_iter().filter(|e| e.contains("what an agent proposed")).map(|e| e.split(':').next().unwrap().to_owned()).collect();
    assert_eq!(decided, ["Did not take what an agent proposed", "Accepted what an agent proposed"]);
    assert_eq!(ui.item("FW-3").part_of.as_deref(), Some("FW-2"));
    assert!(!ui.sees("What has to be done for it?"));
}

#[test]
fn a_new_project_is_planned_as_soon_as_it_is_there() {
    let mut ui = Ui::with_worker(|asked, act, _| {
        assert!(asked.contains("This is what I want: A first report."), "{asked}");
        assert!(act("read_board", serde_json::json!({})).contains("A first report"), "the milestone is there already");
        act("propose_plan", made_up_plan(Some("FW-1")));
    });
    let create = |ui: &mut Ui, name: &str| {
        ui.app.run(&ui.ctx.clone(), Command::NewProject);
        ui.settle();
        ui.typing(name);
        if let Some(Dialog::Project(draft)) = &mut ui.app.dialog {
            draft.goal = "A first report".into();
        }
        ui.settle();
    };
    create(&mut ui, "Flu Watch");
    assert!(ui.app.settings.plan_projects);
    ui.click("Create Project");
    ui.wait_for(|ui| ui.sees("Add 2 to Board"));
    ui.answered();
    ui.click("Add 2 to Board");
    assert!(ui.sees("FW-3 Clean the visits, Waits for FW-2"), "{:?}", ui.nodes);
    // Only as long as the user wants that.
    create(&mut ui, "Rain");
    ui.click("Claude Code proposes epics and tasks for it");
    assert!(!ui.app.settings.plan_projects);
    ui.click("Create Project");
    assert!(ui.sees("Milestone A first report") && ui.sees("Plan with Claude Code"), "{:?}", ui.nodes);
    assert_eq!(ui.app.agents.tasks.len(), 1);
}

#[test]
fn a_plan_waits_until_the_user_says_who_makes_it() {
    let mut ui = Ui::with_worker(|_, act, _| _ = act("propose_plan", made_up_plan(None)));
    let dir = TempDir::new();
    ui.app.agents.connected.clear();
    ui.app.outside.computer = Some(crate::connect::tests::made_up(&dir));
    ui.ctrl(Key::K);
    ui.typing("A first report");
    ui.click("Plan with an Agent…");
    ui.wait_for(|ui| ui.sees("Claude Code"));
    assert!(ui.sees("Who should plan this?") && ui.app.agents.tasks.is_empty());
    ui.click("Cancel");
    assert_eq!(ui.app.planning.quick, "A first report", "nothing that was typed is lost");
    ui.click("Plan with an Agent…");
    ui.click("Claude Code");
    ui.wait_for(|ui| ui.sees("Add 4 to Board"));
    ui.answered();
    ui.click("Reject Plan");
    assert!(ui.sees("What should be ready first?") && ui.app.planning.planners.is_empty());
}

#[test]
fn planning_can_be_stopped_and_says_when_it_fails() {
    let mut ui = Ui::with_worker(|_, _, _| {});
    let root = ui.dir.0.to_string_lossy().into_owned();
    ui.app.agents.start = None;
    ui.ctrl(Key::K);
    ui.click("Plan with Claude Code");
    assert!(ui.sees("Stop") && ui.sees("Show Conversation") && !ui.sees("Plan with Claude Code"), "{:?}", ui.nodes);
    ui.app.plan_with_agent(&ui.ctx.clone(), Default::default());
    ui.settle();
    assert_eq!((ui.message(), ui.app.agents.tasks.len()), ("Claude Code is planning this already", 1));
    ui.click("Stop");
    assert!(ui.sees("What should be ready first?") && !ui.app.agents.working());
    // The user does not let agents see this project.
    ui.app.agents.start = Some(Box::new(|_, _, _, _, _| Err("no".into())));
    ui.app.settings.closed.push(root);
    ui.click("Plan with Claude Code");
    ui.wait_for(|ui| ui.sees("Try Again"));
    assert!(ui.sees_part("You do not let agents use"), "{:?}", ui.nodes);
    ui.click("Try Again");
    ui.wait_for(|ui| ui.sees("Try Again"));
    assert_eq!(ui.app.planning.planners.len(), 1, "it takes the place of the first");
    ui.click("Hide");
    assert!(!ui.sees("Try Again") && ui.sees("What should be ready first?"));
    // With something on the board, the command asks what comes next.
    ui.app.planning.quick = "First".into();
    ui.app.add_quickly(&ui.ctx.clone(), crate::board::Kind::Milestone);
    ui.settle();
    ui.app.run(&ui.ctx.clone(), Command::PlanProject);
    ui.settle();
    assert!(ui.sees("What comes next?"));
    ui.typing("Faster");
    assert!(matches!(&ui.app.dialog, Some(Dialog::Wish(w)) if w.text == "Faster"));
    ui.click("Cancel");
    assert!(ui.app.dialog.is_none());
}

#[test]
fn an_epic_has_one_page_that_says_what_it_is_for() {
    let mut ui = Ui::with_board(&["kind: epic|Report", "kind: task; part of: FW-1|Plot them", "kind: milestone|Spring"]);
    ui.app.watch_board(&ui.ctx.clone());
    assert!(!ui.sees("Write Specification"));
    ui.click("Epic Report");
    assert!(ui.sees("What is Report for? One page answers that, and agents get it with every task."));
    // An agent can write it as well, and nothing is sent without the user.
    ui.click("Copy the Request for an Agent");
    assert!(ui.copied.contains("write the specification of FW-1") && ui.copied.ends_with("propose board/FW-1-spec.md."), "{}", ui.copied);

    ui.click("Write Specification");
    ui.wait_for(|ui| ui.app.active.is_some());
    assert_eq!(ui.text(), ui.disk("Flu Watch/board/FW-1-spec.md"));
    assert!(ui.sees_part("Specification of FW-1 Report"), "{:?}", ui.nodes);
    ui.typing("Clinics see the week on Monday.");
    assert!(ui.text().contains("## What is it for?\nClinics see the week on Monday.\n\n## What does it do?"), "{}", ui.text());
    ui.ctrl(Key::S);
    ui.ctrl(Key::K);
    ui.wait_for(|ui| ui.sees("Clinics see the week on Monday."));
    assert!(ui.sees("Open Specification") && ui.app.planning.board.items.len() == 3);
    let board = ui.app.planning.board.clone();
    assert!(board.brief(board.get("FW-2").unwrap()).contains("Clinics see the week on Monday."));

    // A page that is there is not written again.
    ui.app.agents.connected = vec![Agent::Claude];
    ui.settle();
    assert!(ui.sees("Ask Claude Code to Plan It") && !ui.sees("Ask Claude Code to Write It"));

    // The same page from the sheet, with what was changed there.
    ui.app.open_card("FW-1");
    ui.settle();
    ui.click("Open");
    assert!(ui.app.dialog.is_none() && !ui.app.planning.shown);
    ui.wait_for(|ui| ui.sees_part("Specification of FW-1 Report"));
    ui.ctrl(Key::K);
    ui.click("Milestone Spring");
    assert!(!ui.sees("Open Specification") && !ui.sees("Write Specification"), "only epics have one");
}

#[test]
fn the_board_follows_an_agent_at_work() {
    use crate::board::{self, State};
    let mut ui = Ui::with_board(&["kind: task|Load the visits", "kind: task|Plot them"]);
    ui.app.watch_board(&ui.ctx.clone());
    let root = ui.app.planning.root.clone();
    board::take(&root, "FW-1", "Claude Code", &[]).unwrap();
    ui.wait_for(|ui| ui.app.planning.board.get("FW-1").unwrap().state == State::Doing);
    assert!(ui.sees("FW-1 Load the visits, Claude Code"), "{:?}", ui.nodes);
    // Two tasks at the same time are two things to review.
    for (key, name) in [("FW-1", "load.R"), ("FW-2", "new.R")] {
        let mailbox = ui.app.outside.mailbox.get_or_insert_with(|| Mailbox { folder: ui.dir.0.join("Agents") }).clone();
        let what = What::File { name: name.into(), text: "visits <- 1\n".into() };
        mailbox.post(&Letter { id: Mailbox::new_id(), agent: "Claude Code".into(), by: None, root: root.clone(), why: "Test it.".into(), task: Some(key.into()), what, answer: Answer::Waiting, checks: None }).unwrap();
        ui.app.receive(&ui.ctx.clone(), mailbox.all());
        ui.settle();
    }
    let titles: Vec<&str> = ui.app.agents.tasks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["FW-1 Load the visits", "FW-2 Plot them"]);
    assert!(ui.sees("FW-1 Load the visits, 1 change to review, Claude Code"), "{:?}", ui.nodes);
    ui.click("FW-1 Load the visits, 1 change to review, Claude Code");
    ui.click("Review 1 Change");
    ui.click("Accept load.R");
    assert_eq!(ui.disk("Flu Watch/load.R"), "visits <- 1\n");
    // The user hears when it is finished, wherever they are.
    board::report(&root, "FW-1", "Claude Code", "All weeks are there.", &[], Some(State::Review)).unwrap();
    ui.wait_for(|ui| ui.message() == "Claude Code finished FW-1: Load the visits. Have a look.");
    // While the sheet is open, the agent goes on. Neither loses anything.
    ui.app.open_card("FW-1");
    ui.settle();
    board::report(&root, "FW-1", "Claude Code", "One more thing.", &[], None).unwrap();
    if let Some(Dialog::Card(card)) = &mut ui.app.dialog {
        card.comment = "The axis is wrong.".into();
        card.item.state = State::Doing;
    }
    ui.settle();
    ui.click("Save");
    let item = ui.item("FW-1");
    assert_eq!((item.state, item.who.as_deref(), item.log.len()), (State::Doing, Some("Claude Code"), 4), "{:?}", item.log);
}

#[test]
fn boards_belong_to_their_project() {
    let mut ui = Ui::with_board(&["kind: task|Load"]);
    ui.click("FW-1 Load");
    ui.click("Open as Page");
    assert_eq!(ui.titles(), ["FW-1.md"]);
    assert!(!ui.app.planning.shown);
    ui.make("Other/a.R", "1\n");
    let other = ui.at("Other");
    ui.app.open_folder(&ui.ctx.clone(), other);
    ui.settle();
    ui.ctrl(Key::K);
    assert!(ui.sees("What should be ready first?"));
    ui.app.run(&ui.ctx.clone(), Command::CloseFolder);
    ui.settle();
    assert_eq!((ui.app.planning.board.items.len(), ui.titles()), (1, vec!["FW-1.md".to_owned()]), "the other one is as it was");
    ui.app.run(&ui.ctx.clone(), Command::CloseFolder);
    ui.settle();
    ui.ctrl(Key::K);
    assert_eq!(ui.message(), "Open a project first. Its board comes with it.");
    ui.ctrl(Key::T);
    assert!(ui.app.dialog.is_none());
}

#[test]
fn smoke_the_board_at_every_size() {
    use crate::board::{Idea, Kind};
    let long = "word ".repeat(60);
    let items = [format!("kind: milestone; due: 2026-01-01|{long}"), format!("kind: epic; part of: FW-1|{long}"), format!("kind: task; part of: FW-2; who: Claude Code; state: doing; due: 2020-01-01|{long}"), format!("kind: task; after: FW-3|{}", "x".repeat(400)), "kind: task; state: done|Done".into()];
    let mut ui = Ui::with_board(&items.each_ref().map(String::as_str));
    let root = ui.at("Flu Watch");
    let deep = [("a", Kind::Milestone, None), ("b", Kind::Epic, Some("a")), ("c", Kind::Task, Some("b"))].map(|(id, kind, part_of)| Idea { id: id.into(), kind, title: long.trim()[..119].into(), text: long.clone(), part_of: part_of.map(Into::into), done_when: vec![long.clone()], ..Default::default() });
    for with_plan in [false, true] {
        if with_plan {
            ui.letter(&root, What::Plan { ideas: deep.to_vec() });
        }
        for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
            ui.size = size;
            ui.app.dialog = None;
            ui.settle();
            for key in ["FW-1", "FW-2", "FW-3", "FW-4"] {
                ui.app.open_card(key);
                ui.settle();
                assert!(ui.app.dialog.is_some());
            }
            ui.app.dialog = None;
            ui.app.planning.only = Some("FW-2".into());
            ui.settle();
            ui.app.planning.only = None;
            assert!(ui.app.planning.shown);
        }
    }
    let mut ui = Ui::with_board(&[]);
    for size in [vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0)] {
        ui.size = size;
        ui.settle();
    }
}

// ---- Git

impl Ui {
    /// A project on a pretend server, and a Git that knows no other. The project itself is not here yet.
    fn with_server() -> Self {
        let mut ui = Self::empty();
        let git = crate::git::tests::alone(&ui.dir);
        let address = crate::git::tests::serve(&git, &ui.dir, "flu-watch");
        ui.make("first/README.md", "# Flu Watch\n");
        ui.make("first/app.R", "one\ntwo\nthree\n");
        let first = ui.at("first");
        git.begin(&first).unwrap();
        let commit = |message: &str| {
            let crate::git::Look::Here(status) = git.look(&first, &Flow::default(), &[]).unwrap() else { panic!() };
            git.commit(&status, &status.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), message).unwrap();
        };
        commit("First version");
        git.connect(&first, &crate::git::Repository::parse(&address, "").unwrap()).unwrap();
        ui.app.repo.git = Some(Some(git));
        ui.push_first();
        ui
    }

    /// Whoever else works on it sends their commits.
    fn push_first(&mut self) {
        let git = self.app.git().unwrap();
        let crate::git::Look::Here(status) = git.look(&self.at("first"), &Flow::default(), &[]).unwrap() else { panic!() };
        let names: Vec<String> = status.files.iter().map(|f| f.name.clone()).collect();
        if !names.is_empty() {
            git.commit(&status, &names, "From someone else").unwrap();
        }
        let flow = Flow::default();
        let cleared = git.outgoing(&status, &flow).unwrap().clear(&flow, &status.to(), "x", false).unwrap();
        git.push(&status, &status.to(), cleared, &Default::default()).unwrap();
    }
}

#[test]
fn github_a_project_starts_from_a_repository() {
    use crate::board::State;
    let mut ui = Ui::with_server();
    let place = TempDir::new();
    ui.app.settings.name = Some("Ana".into());
    ui.app.keep_log(&ui.ctx.clone(), crate::audit::tests::book_in(&place));
    ui.app.turn_log(true);
    ui.app.run(&ui.ctx.clone(), Command::CopyProject);
    ui.settle();
    ui.typing("git.example.org/team/nowhere");
    ui.click("Create Project");
    assert!(ui.sees("There is no repository with this address, or your account may not see it."), "{:?}", ui.nodes);
    assert!(!ui.dir.0.join("Projects/nowhere").exists() && ui.app.workspace.is_none());
    if let Some(Dialog::Project(draft)) = &mut ui.app.dialog {
        assert_eq!(draft.address, "git.example.org/team/nowhere", "nothing that was typed is lost");
        (draft.address, draft.goal) = ("https://git.example.org/team/flu-watch".into(), "A first report".into());
    }
    ui.settle();
    ui.click("Create Project");
    assert_eq!(ui.app.workspace.as_ref().unwrap().root, ui.at("Projects/flu-watch").replace('/', std::path::MAIN_SEPARATOR_STR));
    assert_eq!(ui.disk("Projects/flu-watch/app.R").replace("\r\n", "\n"), "one\ntwo\nthree\n");
    assert!(ui.sees("Milestone A first report") && ui.app.dialog.is_none(), "it starts with its plan too");
    assert_eq!(ui.app.settings.github.as_deref(), Some("git.example.org"), "the next one needs only team/project");

    // A task by an agent becomes a commit with its name.
    ui.app.add_item(&ui.ctx.clone(), crate::board::Item { title: "Count to four".into(), ..Default::default() });
    ui.settle();
    let root = ui.app.planning.root.clone();
    crate::board::take(&root, "FW-2", "Claude Code", &[]).unwrap();
    let mailbox = ui.app.outside.mailbox.get_or_insert_with(|| Mailbox { folder: ui.dir.0.join("Agents") }).clone();
    let what = What::Edit { name: "app.R".into(), old: "three\n".into(), new: "three\nfour\n".into() };
    mailbox.post(&Letter { id: Mailbox::new_id(), agent: "Claude Code".into(), by: None, root: root.clone(), why: "Test it.".into(), task: Some("FW-2".into()), what, answer: Answer::Waiting, checks: None }).unwrap();
    ui.app.receive(&ui.ctx.clone(), mailbox.all());
    ui.settle();
    ui.ctrl(Key::R);
    ui.click("Accept app.R");
    ui.press(Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT, Key::G);
    assert_eq!(ui.app.repo.message, "FW-2 Count to four");
    ui.click("app.R");
    assert!(matches!(&ui.app.repo.open, Some((name, Some(crate::repo::Details::Lines(lines)))) if name == "app.R" && lines.iter().filter(|l| l.kind != crate::agent::Kind::Same).count() == 1));
    ui.click("Include FW-1.md");
    ui.click("Commit 2 Files");
    assert_eq!(ui.message(), "Committed 2 files");
    assert!(ui.app.repo.message.is_empty() && ui.sees("FW-2 Count to four, Sam, not pushed yet"), "{:?}", ui.nodes);
    let left: Vec<&str> = ui.app.status().unwrap().files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(left, ["board/FW-1.md"]);
    ui.click("Push 1");
    assert_eq!(ui.message(), "Everything is on git.example.org/team/flu-watch");
    assert!(ui.sees("FW-2 Count to four, Sam") && ui.sees("Push"));
    assert_eq!(ui.app.planning.board.get("FW-2").unwrap().state, State::Doing);

    // All of this is on record, with the number of the commit.
    let git = ui.logged("Git");
    let address = "https://git.example.org/team/flu-watch";
    let expected = [
        "Copied a project from a server: git.example.org/team/nowhere (Ana, Failed)".to_owned(), format!("Copied a project from a server: {address} (Ana, Done)"),
        "Committed files: FW-2 Count to four (Ana, Done)".into(), "Pushed to the server: Everything is on git.example.org/team/flu-watch (Ana, Done)".into(),
    ];
    assert_eq!(git, expected);
    let entries = ui.log();
    let details = entries.iter().find(|e| e.what == "Committed files").unwrap().details();
    assert!(details["commit"].as_str().unwrap().len() >= 40 && details["files"].as_array().unwrap().len() == 2, "{details:?}");
    assert!(entries.iter().any(|e| e.sort == "Plans"), "{:?}", ui.logged("Plans"));
}

#[test]
fn github_the_same_line_is_put_together_by_hand() {
    let mut ui = Ui::with_server();
    let folder = ui.at("Projects/flu-watch");
    let draft = crate::project::Draft { address: "git.example.org/team/flu-watch".into(), ..crate::repo::draft_from_github() };
    ui.app.create_project(&ui.ctx.clone(), draft);
    ui.settle();
    assert_eq!(ui.app.workspace.as_ref().unwrap().root, folder.replace('/', std::path::MAIN_SEPARATOR_STR));
    ui.make("first/app.R", "one\ntheirs\nthree\n");
    ui.push_first();
    // What is not saved is not seen by Git, so it has to be saved first.
    ui.app.open(&ui.ctx.clone(), Machine::Local.join(&folder, "app.R"));
    ui.settle();
    ui.go(0);
    ui.typing("# ");
    assert!(ui.app.docs[0].dirty);
    ui.app.run(&ui.ctx.clone(), Command::ShowGit);
    ui.settle();
    ui.app.run(&ui.ctx.clone(), Command::Pull);
    ui.settle();
    assert!(ui.app.repo.trouble.as_deref().is_some_and(|t| t.contains("Save app.R")), "{:?}", ui.app.repo.trouble);
    let doc = ui.app.docs[0].id;
    ui.app.save(&ui.ctx.clone(), doc, true);
    ui.settle();
    ui.make("Projects/flu-watch/app.R", "one\nmine\nthree\n");
    ui.app.check_files(&ui.ctx.clone());
    ui.settle();
    ui.app.repo.message = "Mine".into();
    ui.settle();
    ui.click("Commit 1 File");
    ui.click("Pull");
    assert!(ui.sees("app.R, Conflict") && ui.sees("Undo the Pull"), "{:?}", ui.nodes);
    ui.app.repo.message = "Both".into();
    ui.settle();
    ui.click("Finish");
    assert!(ui.app.repo.trouble.as_deref().is_some_and(|t| t.contains("<<<<<<<")), "{:?}", ui.app.repo.trouble);
    ui.make("Projects/flu-watch/app.R", "one\nboth\nthree\n");
    ui.click("Finish");
    assert!(ui.sees("Everything is committed.") && ui.sees("Push 2"), "{:?}", ui.nodes);
}

#[test]
fn github_a_project_gets_a_history_and_is_published() {
    let mut ui = Ui::with_board(&[]);
    let git = crate::git::tests::alone(&ui.dir);
    crate::git::tests::serve(&git, &ui.dir, "flu");
    ui.make("Flu Watch/visits.csv", "id\n1\n");
    ui.make("Flu Watch/.env", "KEY=1\n");
    ui.app.repo.git = Some(Some(git));
    ui.app.run(&ui.ctx.clone(), Command::ShowGit);
    ui.settle();
    assert!(!ui.dir.0.join("Flu Watch/.git").exists(), "looking changes nothing");
    ui.click("Start a History");
    assert!(ui.sees("visits.csv, New, May hold data") && ui.sees(".env, New, Stays on this computer"), "{:?}", ui.nodes);
    ui.app.repo.message = "First version".into();
    ui.settle();
    ui.click("Include visits.csv");
    ui.click("Commit 3 Files");
    ui.click("Publish to GitHub…");
    ui.typing("nonsense");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.sees("This does not look like the address of a repository."), "{:?}", ui.nodes);
    if let Some(Dialog::Publish { address, .. }) = &mut ui.app.dialog {
        *address = "https://git.example.org/team/flu".into();
    }
    ui.settle();
    ui.click("Publish");
    // Data only leaves after a second look.
    assert!(matches!(&ui.app.dialog, Some(Dialog::Push(o)) if o.data == ["visits.csv"]) && ui.sees("May hold data"));
    ui.click("Don't Push");
    assert!(ui.sees("Push 1") && ui.app.dialog.is_none());
    ui.click("Push 1");
    ui.click("Push Anyway");
    assert_eq!(ui.message(), "Everything is on git.example.org/team/flu");
    // A branch of its own.
    ui.click("Branch");
    ui.click("New Branch…");
    ui.typing("weekly plot");
    ui.click("Create Branch");
    assert_eq!(ui.app.status().unwrap().branch.as_deref(), Some("weekly-plot"));
    assert_eq!(ui.message(), "You are on weekly-plot now");
}

#[test]
fn smoke_git_at_every_size() {
    use crate::git::{Changed, Look};
    let mut ui = Ui::with_board(&[]);
    ui.app.repo.git = Some(None);
    ui.app.run(&ui.ctx.clone(), Command::ShowGit);
    ui.settle();
    assert!(ui.sees(crate::repo::MISSING));
    let long = "word ".repeat(60);
    let status = crate::repo::made_up(&long);
    let looks = [Look::Nothing, Look::Unsure { programs: vec![long.clone(); 30], mark: "x".into() }, Look::Here(Box::new(status.clone())), Look::Here(Box::new(crate::git::Status { merging: true, ..status.clone() }))];
    let first: &Changed = &status.files[0];
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
        ui.size = size;
        for look in &looks {
            ui.app.repo.look = Some(Ok(look.clone()));
            ui.app.repo.trouble = Some(long.clone());
            for details in [crate::repo::Details::Text(long.clone()), crate::repo::Details::Lines(crate::agent::compare("a\nb\n", &long))] {
                ui.app.repo.open = Some((first.name.clone(), Some(details)));
                ui.settle();
            }
            ui.app.repo.who = Some((long.clone(), String::new()));
            ui.settle();
            ui.app.repo.who = None;
        }
        for dialog in [Dialog::Push(Box::new(crate::git::Outgoing { commits: 2, data: vec![long.clone(); 120], warnings: vec![long.clone()], ..Default::default() })), Dialog::Publish { address: String::new(), trouble: Some(long.clone()) }, Dialog::Branch(long.clone()), Dialog::Project(crate::repo::draft_from_github())] {
            ui.app.dialog = Some(dialog);
            ui.settle();
            assert!(ui.app.dialog.is_some());
            ui.app.dialog = None;
        }
    }
}

// ---- Clusters

/// Three groups of projects, tied to each other here and there.
fn with_clusters(each: usize) -> Ui {
    let mut ui = Ui { size: vec2(1280.0, 1800.0), ..Ui::empty() };
    let subjects = [("weather", "rain wind storm pressure humidity coast"), ("clinic", "patients visits nurse triage referrals ward"), ("budget", "invoice ledger expenses vendor payments accrual")];
    for (subject, words) in subjects {
        for i in 0..each {
            let words: Vec<&str> = words.split(' ').cycle().skip(i % 6).take(4).collect();
            ui.make(&format!("Projects/{subject} {i}/README.md"), &format!("# {subject}\n\n{}.\n", words.join(" ")));
        }
    }
    ui.make("notes/Plan.md", "[[weather 0]] and [[clinic 0]]\n");
    ui.make("notes/Costs.md", "[[clinic 0]] and [[budget 0]]\n");
    ui.app.turn_on_memory(&ui.ctx.clone(), ui.at("notes"));
    ui.look();
    ui.app.show_memory(&ui.ctx.clone());
    ui.settle();
    ui
}

#[test]
fn the_second_memory_shows_which_projects_belong_together() {
    let mut ui = with_clusters(2);
    assert_eq!(ui.app.memory.network.clusters.len(), 3);
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("Whether your projects form a small world can be told from 12") && l.ends_with("So far 6 are connected.")), "{:?}", ui.nodes);
    // The other side shows notes and links, as before.
    assert!(!ui.sees("Plan on the map"));
    ui.click("Links");
    assert!(ui.sees("Plan on the map") && ui.sees("clinic 0 on the map"));
    ui.click("Clusters");
    ui.click("clinic 1 on the map");
    assert_eq!(ui.app.workspace.as_ref().unwrap().root, Machine::Local.join(&ui.at("Projects"), "clinic 1"));
}

#[test]
fn enough_projects_are_measured_as_a_network() {
    let mut ui = with_clusters(6);
    let network = ui.app.memory.network.clone();
    assert_eq!((network.clusters.len(), network.world.projects), (3, 18));
    let figures = ui.nodes.iter().find(|(l, _)| l.starts_with("Clustering 0.")).expect("the figures are there").0.clone();
    assert!(figures.contains("Steps between projects ") && figures.contains("Small-world index "), "{figures}");
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("Your projects ") && l.ends_with('.')));
    // Nothing changes when nothing has changed.
    ui.app.learn(&ui.ctx.clone(), None);
    ui.settle();
    let again = &ui.app.memory.network;
    assert!(network.ties == again.ties && network.stars.iter().zip(&again.stars).all(|(a, b)| a.at == b.at));
    // A project that agents may not use still shows up here, as this page is only for the user.
    ui.app.let_agents_use(&ui.ctx.clone(), &ui.at("Projects/clinic 0"), false);
    ui.settle();
    assert!(ui.sees("clinic 0 on the map"));
}

#[test]
fn smoke_clusters_at_every_size() {
    let mut ui = with_clusters(9);
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        ui.size = size;
        ui.settle();
        ui.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("star", 3usize))));
        ui.settle();
    }
}

// ---- The explorer

/// The explorer in a small folder, without the column of files beside it.
fn exploring() -> Ui {
    let mut ui = Ui::new();
    ui.app.settings.show_files = false;
    ui.ctrl(Key::E);
    assert!(ui.app.exploring && ui.sees("Explorer"));
    ui
}

impl Ui {
    /// What the explorer lists, from top to bottom.
    fn listed(&self) -> Vec<String> {
        let e = &self.app.explorer;
        (0..e.rows.len()).filter_map(|r| e.item(r)).map(|i| i.name.replace('\\', "/")).collect()
    }

    fn chosen(&self) -> Vec<String> {
        self.app.explorer.selected().map(|i| i.name.clone()).collect()
    }

    fn drag(&mut self, from: &str, to: &str) {
        // A tab may have the same name, but it is higher up.
        let place = |ui: &Ui, label: &str| ui.nodes.iter().filter(|(l, _)| l == label).map(|n| n.1.center()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        let (from, to) = (place(self, from), place(self, to));
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![button(from, true)]);
        for step in 1..=4 {
            self.frame(vec![Event::PointerMoved(from + (to - from) * step as f32 / 4.0)]);
        }
        self.frame(vec![]);
        self.frame(vec![button(to, false)]);
        self.settle();
    }
}

#[test]
fn the_explorer_is_moved_around_in_with_keys() {
    let mut ui = exploring();
    assert_eq!(ui.listed(), ["src", "main.rs", "notes.txt"]);
    ui.press(Modifiers::NONE, Key::ArrowDown);
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.listed(), ["lib.rs"]);
    ui.press(Modifiers::NONE, Key::Backspace);
    assert_eq!(ui.chosen(), ["src"], "it is clear where we came from");
    ui.press(Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(ui.listed(), ["lib.rs"]);
    ui.press(Modifiers::ALT, Key::ArrowRight);
    ui.press(Modifiers::NONE, Key::End);
    ui.press(Modifiers::SHIFT, Key::ArrowUp);
    assert_eq!(ui.chosen(), ["main.rs", "notes.txt"]);
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.titles().len(), 2);
    assert!(!ui.app.exploring, "the files are in front now");
    ui.ctrl(Key::E);
    assert_eq!(ui.chosen(), ["main.rs", "notes.txt"], "it remembers where we were");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(!ui.app.exploring);
    // Keys belong to the text again.
    ui.typing("x");
    assert!(ui.app.has_unsaved());
}

#[test]
fn the_explorer_works_with_the_mouse() {
    let mut ui = exploring();
    ui.click("src");
    ui.click("src");
    assert_eq!(ui.listed(), ["lib.rs"]);
    ui.click("Up");
    ui.click("Back");
    ui.click("Up");
    ui.click("notes.txt");
    assert!(ui.app.docs.is_empty(), "one click only selects");
    ui.click("notes.txt");
    assert_eq!(ui.titles(), ["notes.txt"]);
    ui.ctrl(Key::E);
    ui.drag("notes.txt", "src");
    assert_eq!(ui.listed(), ["src", "main.rs"]);
    assert_eq!(ui.disk("src/notes.txt"), "alpha\nbeta\nAlpha beta\n");
    // The open file knows where it is, and can still be saved.
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing("new ");
    ui.ctrl(Key::S);
    assert_eq!(ui.disk("src/notes.txt").replace("new ", ""), "alpha\nbeta\nAlpha beta\n");
    assert!(!ui.dir.0.join("notes.txt").exists());
    ui.ctrl(Key::E);
    ui.ctrl(Key::Z);
    assert!(ui.dir.0.join("notes.txt").exists() && !ui.dir.0.join("src/notes.txt").exists());
}

#[test]
fn folders_are_created_and_named_in_place() {
    let mut ui = exploring();
    ui.click("Add to This Folder");
    ui.click("New Folder");
    ui.typing("Plots");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.listed(), ["Plots", "src", "main.rs", "notes.txt"]);
    assert_eq!(ui.chosen(), ["Plots"]);
    // Renaming keeps the ending unless it is typed over, and Escape changes nothing.
    ui.click("main.rs");
    ui.press(Modifiers::NONE, Key::F2);
    ui.typing("start");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.dir.0.join("start.rs").exists() && !ui.dir.0.join("main.rs").exists());
    ui.press(Modifiers::NONE, Key::F2);
    ui.typing("never");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.dir.0.join("start.rs").exists() && ui.app.exploring);
    // A name that is taken is refused, and nothing is replaced.
    ui.press(Modifiers::NONE, Key::F2);
    ui.press(Modifiers::COMMAND | Modifiers::CTRL, Key::A);
    ui.typing("notes.txt");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.message(), "There is something called notes.txt already");
    assert_eq!(ui.disk("notes.txt"), "alpha\nbeta\nAlpha beta\n");
}

#[test]
fn files_are_copied_moved_and_put_into_the_bin() {
    let mut ui = exploring();
    ui.click("main.rs");
    ui.frame(vec![Event::Copy]);
    let copied = ui.commands_text();
    assert!(same_path(&copied, &ui.at("main.rs")), "the clipboard has the path: {copied}");
    ui.click("src");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.frame(vec![Event::Paste("something else".into())]);
    ui.settle();
    assert_eq!(ui.listed(), ["lib.rs"], "something else was copied since then");
    ui.frame(vec![Event::Paste(copied.clone())]);
    ui.settle();
    ui.frame(vec![Event::Paste(copied)]);
    ui.settle();
    assert_eq!(ui.listed(), ["lib.rs", "main 2.rs", "main.rs"]);
    assert_eq!(ui.chosen(), ["main 2.rs"]);

    ui.press(Modifiers::NONE, Key::Delete);
    assert_eq!(ui.listed().iter().filter(|n| *n != ".test bin").count(), 2);
    assert!(ui.dir.0.join("src/.test bin/main 2.rs").exists() && ui.message().starts_with("Moved 1 item to the "), "{}", ui.message());
    ui.click("lib.rs");
    ui.frame(vec![Event::Cut]);
    let cut = ui.commands_text();
    ui.press(Modifiers::NONE, Key::Backspace);
    ui.frame(vec![Event::Paste(cut)]);
    ui.settle();
    assert!(ui.dir.0.join("lib.rs").exists() && !ui.dir.0.join("src/lib.rs").exists());
    assert!(ui.app.carried.is_none(), "it moves once");
    ui.ctrl(Key::D);
    assert!(ui.dir.0.join("lib 2.rs").exists());
    // The project in which one works does not vanish by accident.
    let root = ui.at("");
    ui.app.work(&ui.ctx.clone(), Which::Page, Work::Bin(vec![root.trim_end_matches(['/', '\\']).to_owned()]));
    ui.settle();
    assert!(ui.message().starts_with("This project is open") && ui.dir.0.join("lib.rs").exists());
}

#[test]
fn typing_filters_and_can_look_into_folders_below() {
    let mut ui = exploring();
    ui.make("src/deep/notes on rain.md", "");
    ui.typing("not");
    assert_eq!(ui.listed(), ["notes.txt"]);
    ui.click("Search Folders Below Too");
    assert_eq!(ui.listed(), ["notes.txt", "src/deep/notes on rain.md"]);
    ui.typing("es rain");
    assert_eq!(ui.listed(), ["src/deep/notes on rain.md"]);
    ui.press(Modifiers::NONE, Key::ArrowDown);
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.titles(), ["notes on rain.md"]);
    ui.ctrl(Key::E);
    ui.press(Modifiers::NONE, Key::Escape);
    assert_eq!(ui.listed(), ["src", "main.rs", "notes.txt"], "Escape first clears the filter");
    assert!(ui.app.exploring);
    // A path goes straight there.
    ui.ctrl(Key::F);
    ui.app.explorer.filter = ui.at("src");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.listed(), ["deep", "lib.rs"]);
}

#[test]
fn files_are_sorted_and_looked_into() {
    let mut ui = exploring();
    ui.write("plot 10.txt", &"x".repeat(5000));
    ui.write("plot 9.txt", "");
    ui.press(Modifiers::NONE, Key::F5);
    assert_eq!(ui.listed(), ["src", "main.rs", "notes.txt", "plot 9.txt", "plot 10.txt"]);
    ui.click("Sort by Size");
    assert_eq!(ui.listed()[..2], ["src", "plot 10.txt"]);
    ui.click("Sort by Size");
    assert_eq!(ui.listed()[..2], ["src", "plot 9.txt"], "folders stay at the top");
    assert_eq!(ui.app.explorer.order, Order::Size);
    ui.click("notes.txt");
    ui.press(Modifiers::NONE, Key::Space);
    assert!(matches!(&ui.app.explorer.preview, Some((_, Preview::Text(t))) if t.starts_with("alpha")));
    ui.click("src");
    assert!(matches!(&ui.app.explorer.preview, Some((_, Preview::Folder(names, 1))) if names == &["lib.rs"]));
    ui.press(Modifiers::NONE, Key::Space);
    assert!(ui.app.explorer.preview.is_none());
    ui.click("More for This Folder");
    ui.click("Show Hidden Files");
    assert!(ui.app.explorer.hidden);
}

#[test]
fn renaming_the_open_project_keeps_it_open() {
    let mut ui = Ui::empty();
    ui.make("Projects/one/a.txt", "a");
    ui.look();
    let one = ui.at("Projects").to_owned() + std::path::MAIN_SEPARATOR_STR + "one";
    ui.app.open_folder(&ui.ctx.clone(), one.clone());
    ui.settle();
    ui.open("Projects/one/a.txt");
    ui.app.work(&ui.ctx.clone(), Which::Page, Work::Rename { path: one.clone(), name: "two".into() });
    ui.settle();
    let two = one.replace("one", "two");
    assert_eq!(ui.app.workspace.as_ref().unwrap().root, two);
    assert_eq!(ui.app.settings.recent, [two.clone()]);
    assert!(ui.app.docs[0].path.as_ref().unwrap().starts_with(&two), "{:?}", ui.app.docs[0].path);
    assert!(matches!(&ui.app.undo[..], [(Machine::Local, Done::Moved(all))] if *all == [(one, two)]));
}

#[test]
fn the_sheet_asks_for_exactly_what_is_needed() {
    let mut ui = Ui::new();
    let ctx = ui.ctx.clone();
    ui.app.settings.show_files = false;
    // A file: folders are only on the way there.
    ui.ctrl(Key::O);
    assert_eq!(ui.asked_for(), Some(Pick::File));
    ui.click("src");
    assert_eq!(ui.app.picked(), None);
    ui.click("src");
    ui.click("lib.rs");
    ui.click("Open");
    assert_eq!(ui.titles(), ["lib.rs"]);
    // A folder: files are not offered, and the one on show is good enough.
    for pick in [Pick::Folder, Pick::Notes, Pick::Projects, Pick::Home, Pick::Team, Pick::Rules] {
        ui.app.pick = Some(pick);
        ui.settle();
        ui.app.browse(&ctx, Which::Sheet, ui.dir.0.to_string_lossy().into_owned());
        ui.settle();
        assert!(ui.sees("src") && !ui.sees("main.rs"), "{pick:?}");
        assert!(same_path(&ui.app.picked().unwrap(), &ui.at("")));
        ui.click("src");
        assert!(same_path(&ui.app.picked().unwrap(), &ui.at("src")));
        ui.press(Modifiers::NONE, Key::Escape);
        assert!(ui.app.picker.is_none(), "Escape changes nothing");
    }
    assert!(ui.app.settings.team.is_none() && ui.app.settings.projects.is_empty());
}

#[test]
fn saving_over_a_file_takes_a_click() {
    let mut ui = Ui::new();
    ui.app.settings.show_files = false;
    ui.open("main.rs");
    ui.press(Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT, Key::S);
    assert!(ui.sees("Replace"), "it starts with the name it has");
    ui.click("notes.txt");
    ui.click("Replace");
    assert_eq!(ui.disk("notes.txt"), ui.disk("main.rs"));
    assert_eq!(ui.titles(), ["notes.txt"]);
    // Enter is not enough.
    ui.write("other.txt", "other");
    ui.press(Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT, Key::S);
    ui.typing("other");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.app.picker.is_some());
    assert_eq!(ui.disk("other.txt"), "other");
    for name in ["src", "a/b.txt", "a?.txt", ""] {
        ui.app.picker.as_mut().unwrap().name = name.into();
        assert_eq!(ui.app.picked(), None, "{name:?}");
    }
    // A file that appeared a moment ago is not replaced either.
    ui.app.picker.as_mut().unwrap().name = "late.txt".into();
    ui.write("late.txt", "late");
    ui.settle();
    ui.click("Save");
    assert_eq!((ui.disk("late.txt").as_str(), ui.message()), ("late", "A file with that name already exists"));
}

#[test]
fn closing_waits_until_files_are_copied() {
    let mut ui = Ui::new();
    ui.app.working = 1;
    ui.frame_with(vec![], true);
    assert!(ui.commands.contains(&ViewportCommand::CancelClose) && !ui.app.may_quit);
    let from = vec![ui.at("main.rs")];
    ui.app.working = 0;
    ui.app.work(&ui.ctx.clone(), Which::Page, Work::Copy { from, to: ui.at("src") });
    ui.settle();
    assert!(ui.app.may_quit && ui.dir.0.join("src/main.rs").exists());
}

#[test]
fn smoke_the_explorer_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let mut ui = Ui { size, ..Ui::new() };
        for i in 0..120 {
            ui.write(&format!("a rather long name for a file, number {i}.txt"), "x");
        }
        ui.write("strange \u{202e} é日本.txt", "\u{0}\u{1}");
        ui.ctrl(Key::E);
        ui.app.explorer.previewing = true;
        for _ in 0..4 {
            ui.press(Modifiers::NONE, Key::PageDown);
        }
        ui.press(Modifiers::NONE, Key::End);
        ui.press(Modifiers::NONE, Key::F2);
        ui.press(Modifiers::NONE, Key::Escape);
        ui.app.explorer.filter = "zzz".into();
        ui.settle();
        ui.press(Modifiers::NONE, Key::Escape);
        let nowhere = ui.at("gone");
        ui.app.browse(&ui.ctx.clone(), Which::Page, nowhere);
        ui.settle();
        assert_eq!(ui.app.explorer.error.as_deref(), Some("This folder does not exist any more"));
        let id = { ui.open("main.rs"); ui.app.active.unwrap() };
        for pick in [Pick::File, Pick::SaveAs(id), Pick::Home, Pick::Program(Language::R)] {
            ui.app.pick = Some(pick);
            ui.settle();
            ui.press(Modifiers::NONE, Key::Escape);
        }
    }
}

// ---- Shared projects

/// Two people with the same project of their team open.
fn two_people() -> (Ui, Ui) {
    let mut ana = Ui::empty();
    ana.make("team/Flu/load.R", "a <- 1\nb <- 2\nc <- 3\nd <- 4\n");
    ana.make("team/Flu/plot.R", "plot(1)\n");
    let mut ben = Ui::empty();
    let team = ana.at("team");
    for (ui, name) in [(&mut ana, "Ana"), (&mut ben, "Ben")] {
        ui.app.settings.team = Some(team.clone());
        ui.app.settings.name = Some(name.into());
        ui.app.team.key = format!("{name} pc 1");
        ui.app.open_folder(&ui.ctx.clone(), Machine::Local.join(&team, "Flu"));
        ui.settle();
    }
    (ana, ben)
}

impl Ui {
    /// Let some time pass, so that Chevron looks around again.
    fn later(&mut self) {
        self.time += 10.0;
        self.settle();
    }

    fn flu(&mut self, name: &str) {
        let root = self.app.shared_root().expect("the project is shared").to_owned();
        self.app.open(&self.ctx.clone(), Machine::Local.join(&root, name));
        self.settle();
    }

    /// The text that the last frame put on the clipboard.
    fn commands_text(&self) -> String {
        self.copied.clone()
    }
}

#[test]
fn people_see_who_else_is_there() {
    let (mut ana, mut ben) = two_people();
    ana.later();
    assert!(ana.sees("Ben is here too"), "{:?}", ana.nodes);
    ben.flu("load.R");
    ben.later();
    ana.later();
    ana.flu("load.R");
    assert_eq!(ana.app.company(ana.app.docs[0].path.as_ref().unwrap()).as_deref(), Some("Ben has this open"));
    ben.typing("x");
    ben.later();
    ana.later();
    assert_eq!(ana.app.company(ana.app.docs[0].path.as_ref().unwrap()).as_deref(), Some("Ben is editing this too"));
    // Notes about people are not part of the project.
    assert!(!ana.nodes.iter().any(|(l, _)| l.contains(".chevron")));
    ben.app.run(&ben.ctx.clone(), Command::CloseFolder);
    ben.settle();
    ana.later();
    assert!(ana.app.near.people.is_empty() && ana.sees("Shared with your team"));
}

#[test]
fn changes_by_two_people_are_combined_when_saving() {
    let (mut ana, mut ben) = two_people();
    ana.flu("load.R");
    ben.flu("load.R");
    ana.go(0);
    ana.typing("# Ana");
    ana.press(Modifiers::NONE, Key::Enter);
    ben.go(27);
    ben.typing(" # Ben");
    ana.ctrl(Key::S);
    ben.ctrl(Key::S);
    let there = ana.disk("team/Flu/load.R");
    assert_eq!(there, "# Ana\na <- 1\nb <- 2\nc <- 3\nd <- 4 # Ben\n");
    assert_eq!(ben.text(), there);
    assert_eq!(ben.cursor(), 39..39, "the cursor stays with the text around it");
    assert!(ben.message().starts_with("Saved load.R, together with what "), "{}", ben.message());
    assert!(!ben.app.has_unsaved() && ben.app.dialog.is_none());
    // Ana has no changes left, so her window simply follows.
    ana.later();
    assert_eq!(ana.text(), there);
    // And going on from there works in both directions.
    ana.go(0);
    ana.typing("1");
    ana.ctrl(Key::S);
    assert!(ana.disk("team/Flu/load.R").starts_with("1# Ana") && ana.app.dialog.is_none());
}

#[test]
fn the_same_line_is_never_decided_silently() {
    let (mut ana, mut ben) = two_people();
    for ui in [&mut ana, &mut ben] {
        ui.flu("load.R");
        ui.go(0);
    }
    ana.typing("ana");
    ben.typing("ben");
    ana.ctrl(Key::S);
    ben.ctrl(Key::S);
    assert!(matches!(ben.app.dialog, Some(Dialog::Conflict(_))) && ben.sees("Keep Both"));
    assert!(ana.disk("team/Flu/load.R").starts_with("anaa <- 1"));
    ben.click("Keep Both");
    assert!(ana.disk("team/Flu/load.R").starts_with("anaa <- 1"));
    assert!(ana.disk("team/Flu/load (Ben).R").starts_with("bena <- 1"));
    assert_eq!(ben.titles(), ["load (Ben).R"]);
    // New files of others appear by themselves.
    ana.later();
    assert!(ana.sees("load (Ben).R"));
}

#[test]
fn a_project_is_shared_without_its_data() {
    let mut ui = Ui::empty();
    ui.make("Projects/Flu/.gitignore", "/data/\n");
    ui.make("Projects/Flu/data/raw/visits.csv", "private");
    ui.make("Projects/Flu/results.csv", "private");
    ui.make("Projects/Flu/load.R", "x\n");
    fs::create_dir(ui.dir.0.join("team")).unwrap();
    ui.app.open_folder(&ui.ctx.clone(), ui.at("Projects/Flu"));
    ui.settle();
    ui.click("Switch Project");
    ui.click("Share Project with Team…");
    // There is no folder for the team yet, so this comes first.
    assert!(ui.sees("Choose Folder…") && fs::read_dir(ui.dir.0.join("team")).unwrap().count() == 0);
    ui.click("Choose Folder…");
    let team = ui.at("team");
    ui.app.browse(&ui.ctx.clone(), Which::Sheet, team.clone());
    ui.settle();
    ui.click("Choose");
    assert!(matches!(ui.app.dialog, Some(Dialog::Share(_))), "it goes on with sharing");
    assert!(ui.sees("data/") && ui.sees("results.csv") && !ui.sees("load.R (shared)"));
    assert_eq!(fs::read_dir(ui.dir.0.join("team")).unwrap().count(), 0, "nothing is shared before the user agrees");
    ui.click("Share");
    assert_eq!(ui.app.workspace.as_ref().unwrap().root, Machine::Local.join(&team, "Flu"));
    assert!(ui.dir.0.join("team/Flu/load.R").exists() && !ui.dir.0.join("team/Flu/results.csv").exists() && !ui.dir.0.join("team/Flu/data").exists());
    assert_eq!(ui.disk("Projects/Flu/results.csv"), "private", "the own project stays as it is");
    assert!(ui.sees("Shared with your team"));
}

#[test]
fn a_new_project_can_be_shared_from_the_start() {
    let mut ui = Ui::empty();
    fs::create_dir(ui.dir.0.join("team")).unwrap();
    ui.app.settings.team = Some(ui.at("team"));
    ui.app.run(&ui.ctx.clone(), Command::NewProject);
    ui.settle();
    ui.typing("Flu");
    ui.click("Share it with my team");
    assert!(ui.sees(&format!("Goes in {}", ui.at("team"))));
    ui.click("Create Project");
    assert!(ui.dir.0.join("team/Flu/README.md").exists() && !ui.dir.0.join("Projects").exists());
    assert_eq!(ui.app.team.projects.len(), 1);
    // Without a folder for the team, turning it on asks for one. Changing one's mind turns it off.
    ui.app.settings.team = None;
    ui.app.dialog = Some(Dialog::Project(Default::default()));
    ui.settle();
    ui.click("Share it with my team");
    assert_eq!(ui.asked_for(), Some(Pick::Team));
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(matches!(&ui.app.dialog, Some(Dialog::Project(d)) if !d.shared));
}

#[test]
fn a_team_folder_that_is_gone_stops_nothing() {
    let (mut ana, ben) = two_people();
    ana.flu("load.R");
    // Windows refuses this while something is reading in there, which ends by itself.
    ana.wait_for(|ana| fs::rename(ana.dir.0.join("team"), ana.dir.0.join("unplugged")).is_ok());
    ana.typing("x");
    ana.later();
    ana.app.look_for_projects(&ana.ctx.clone());
    ana.settle();
    assert!(ana.app.team.away);
    ana.ctrl(Key::S);
    assert!(ana.message().starts_with("Could not save load.R"), "{}", ana.message());
    assert!(ana.app.has_unsaved(), "nothing is lost");
    fs::rename(ana.dir.0.join("unplugged"), ana.dir.0.join("team")).unwrap();
    ana.ctrl(Key::S);
    assert!(!ana.app.has_unsaved() && ana.disk("team/Flu/load.R").contains('x'));
    drop(ben);
}

#[test]
fn smoke_the_team_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(200.0, 120.0)] {
        let (ana, ben) = two_people();
        let mut ana = Ui { size, ..ana };
        ana.flu("load.R");
        ana.later();
        let id = ana.app.active.unwrap();
        for dialog in [Dialog::Conflict(id), Dialog::Team { name: "Ana".into() }, Dialog::Project(Default::default())] {
            ana.app.dialog = Some(dialog);
            ana.settle();
            ana.app.dialog = None;
        }
        for i in 0..80 {
            ana.make(&format!("own/table {i}.csv"), "1");
        }
        ana.app.share_folder(&ana.ctx.clone(), ana.at("own"));
        ana.settle();
        assert!(matches!(ana.app.dialog, Some(Dialog::Share(_))));
        drop(ben);
    }
}

// ---- Putting apps on a server

impl Ui {
    /// A small Streamlit app with some data, and a pretend Python that is never started.
    fn with_app() -> Self {
        let mut ui = Self::empty();
        for (name, text) in [
            ("Flu Watch/app.py", "import pandas as pd\nimport streamlit as st\n\nvisits = pd.read_csv(\"visits.csv\")\n"),
            ("Flu Watch/visits.csv", "week,visits\n1,12\n"),
            ("Flu Watch/.env", "KEY=1\n"),
            ("Flu Watch/report.qmd", "---\ntitle: Flu in winter\n---\nText\n"),
        ] {
            ui.make(name, text);
        }
        let python = crate::bundle::tests::pretend_python(&ui.dir);
        let folder = ui.at("Flu Watch");
        ui.app.open_folder(&ui.ctx, folder);
        ui.settle();
        let root = ui.app.workspace.as_ref().unwrap().root.clone();
        ui.app.settings.use_program(Language::Python, &root, &python);
        ui.wait_for(|ui| ui.app.workspace.as_ref().is_some_and(|w| !w.apps.is_empty()));
        ui
    }

    #[track_caller]
    fn wait_for(&mut self, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(60), "it did not happen. The agents said {:?}, and on screen is {:?}", self.said(), self.nodes.iter().map(|n| &n.0).collect::<Vec<_>>());
            std::thread::sleep(Duration::from_millis(1));
            self.frame(vec![]);
        }
        self.settle();
    }

    /// Click something in the sheet, which may have the same name as something behind it.
    fn click_in_sheet(&mut self, label: &str, last: bool) {
        let middle = self.size.x / 2.0;
        let mut all: Vec<_> = self.nodes.iter().filter(|(l, r)| l == label && r.left() < middle && r.right() > middle).map(|n| n.1.center()).collect();
        all.sort_by(|a, b| a.y.total_cmp(&b.y));
        self.click_at(if last { all[all.len() - 1] } else { all[0] });
    }

    /// Whether a file has a tick in the sheet.
    fn goes(&self, name: &str) -> bool {
        let plan = self.app.deploy.as_ref().unwrap().plan.as_ref().unwrap().as_ref().unwrap();
        plan.files.iter().find(|f| f.name == name).unwrap().goes
    }
}

#[test]
fn an_app_goes_to_a_server_with_a_button() {
    let (url, asked) = crate::deploy::tests::connect_server(|_| None);
    let uploads = || asked.lock().unwrap().iter().filter(|a| a.line.starts_with("POST")).count();
    let mut ui = Ui::with_app();
    ui.click("Deploy");
    assert!(ui.sees("Sign In to Posit Connect"), "{:?}", ui.nodes);
    ui.typing(&url);
    ui.press(Modifiers::NONE, Key::Tab);
    ui.typing("wrong");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.sees("The server does not accept this API key."), "{:?}", ui.nodes);
    ui.app.deploy.as_mut().unwrap().key = "right".into();
    ui.settle();
    ui.click("Continue");

    // Now it shows what goes. Nothing has left yet.
    assert!(ui.sees("app.py") && ui.sees("report.qmd") && ui.sees("visits.csv"));
    assert!(ui.sees("At first, only you can open it. You decide on the server who else may."));
    assert!(ui.sees("app.py uses visits.csv, which will not be on the server."), "{:?}", ui.nodes);
    assert!(ui.goes("app.py") && !ui.goes("visits.csv") && !ui.goes(".env"));
    ui.click_in_sheet(".env", true);
    assert!(!ui.goes(".env"), "passwords never go along");
    ui.click_in_sheet("visits.csv", true);
    assert!(ui.goes("visits.csv"));
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("1 file that may hold data goes along.")));
    ui.click_in_sheet("visits.csv", true);
    assert_eq!(uploads(), 0);
    assert_eq!(ui.app.deploy.as_ref().unwrap().title, "Flu Watch");

    // The key is not in the settings, which are a file that anyone could read.
    let settings = serde_json::to_string(&ui.app.settings).unwrap();
    assert!(settings.contains("ana") && !settings.contains("right") && !settings.contains("wrong"), "{settings}");

    // The button in the sheet comes after the one at the top.
    let at = ui.nodes.iter().filter(|(l, _)| l == "Deploy").map(|(_, r)| r.center()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    ui.click_at(at);
    assert!(ui.sees("Flu Watch is on Posit Connect"), "{:?}", ui.nodes);
    assert!(ui.sees("Installing shiny") && ui.sees("Ready"), "{:?}", ui.nodes);
    ui.click("Copy Link");
    assert_eq!(ui.copied, "https://connect.example.org/content/11-aa/");
    ui.click("Done");
    assert!(ui.app.dialog.is_none() && ui.app.deploy.is_none(), "{:?}", ui.nodes);
    assert_eq!(uploads(), 3);

    // The next time it is an update, and the user is known.
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::D);
    assert!(ui.sees("Update") && ui.sees("Deploy as New") && !ui.sees("Sign In to Posit Connect"), "{:?}", ui.nodes);
    ui.click("Update");
    assert!(ui.sees("Flu Watch is on Posit Connect"));
    assert_eq!(uploads(), 5, "no second place was made");
    ui.click("Done");
    assert_eq!(ui.app.settings.deployments.len(), 1);
    crate::web::forget_key(crate::web::CONNECT, &url);
}

#[test]
fn scripts_get_the_connection_only_if_the_user_wants_it() {
    let url = "https://connect.example.org/automation-test".to_owned();
    let mut ui = Ui::new();
    let root = ui.app.workspace.as_ref().unwrap().root.clone();
    ui.app.settings.connect = Some((url.clone(), "ana".into()));
    crate::web::keep_key(crate::web::CONNECT, &url, "right").unwrap();
    // It works in a project without any app.
    ui.app.run(&ui.ctx.clone(), Command::Automate);
    ui.settle();
    assert!(ui.sees("Automation") && !ui.sees("Back to Files"), "{:?}", ui.nodes);
    assert!(ui.app.given_to(&root).is_empty());
    ui.click("Let R and Python use this connection");
    let given = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    assert_eq!(ui.app.given_to(&root), [given("CONNECT_SERVER", &url), given("CONNECT_API_KEY", "right")]);
    assert!(ui.app.given_to(&ui.at("src")).is_empty(), "only in this project");
    assert!(!serde_json::to_string(&ui.app.settings).unwrap().contains("right"));
    ui.click("Copy");
    assert!(ui.copied.contains("connect"), "{}", ui.copied);
    ui.click("Let R and Python use this connection");
    assert!(ui.app.given_to(&root).is_empty());
    ui.click("Done");
    assert!(ui.app.dialog.is_none() && ui.app.deploy.is_none());
    crate::web::forget_key(crate::web::CONNECT, &url);
}

#[test]
fn the_choice_of_files_is_remembered() {
    let (url, _) = crate::deploy::tests::connect_server(|_| None);
    let mut ui = Ui::with_app();
    ui.app.settings.connect = Some((url.clone(), "ana".into()));
    crate::web::keep_key(crate::web::CONNECT, &url, "right").unwrap();
    ui.app.run(&ui.ctx.clone(), Command::Deploy);
    ui.settle();
    ui.click_in_sheet("visits.csv", true);
    ui.click_in_sheet("report.qmd", true);
    ui.app.start_deploying(&ui.ctx.clone(), false);
    ui.settle();
    ui.click("Automation…");
    assert!(ui.nodes.iter().any(|(l, _)| l.contains("deploy \"") && l.ends_with("--file \"app.py\"")), "{:?}", ui.nodes);
    ui.make("Flu Watch/later.csv", "x\n");
    ui.click("Back to Files");
    assert!(ui.goes("visits.csv") && !ui.goes("report.qmd") && !ui.goes("later.csv"));
    crate::web::forget_key(crate::web::CONNECT, &url);
}

#[test]
fn a_deployment_goes_on_without_its_sheet() {
    let gate = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let open = gate.clone();
    let (url, _) = crate::deploy::tests::connect_server(move |line| {
        (line.contains("/tasks/") && !open.load(std::sync::atomic::Ordering::SeqCst)).then(|| {
            std::thread::sleep(Duration::from_millis(5));
            (200, r#"{"output":[],"last":0,"finished":false}"#.into())
        })
    });
    let mut ui = Ui::with_app();
    ui.app.settings.connect = Some((url.clone(), "ana".into()));
    crate::web::keep_key(crate::web::CONNECT, &url, "right").unwrap();
    ui.app.run(&ui.ctx.clone(), Command::Deploy);
    ui.settle();
    ui.click_in_sheet("report.qmd", false);
    assert_eq!(ui.app.deploy.as_ref().unwrap().title, "Flu in winter");
    ui.app.start_deploying(&ui.ctx.clone(), false);
    for _ in 0..3 {
        ui.frame(vec![]);
    }
    assert!(ui.sees("Deploying Flu in winter"), "{:?}", ui.nodes);
    let start = Instant::now();
    while ui.app.settings.deployments.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(60));
        ui.frame(vec![]);
    }
    let at = ui.nodes.iter().find(|(l, _)| l == "Continue in the Background").unwrap().1.center();
    ui.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        ui.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    ui.frame(vec![]);
    assert!(ui.app.dialog.is_none() && ui.sees("Deploying…"), "{:?}", ui.nodes);
    gate.store(true, std::sync::atomic::Ordering::SeqCst);
    ui.settle();
    assert_eq!(ui.message(), "Flu in winter is on Posit Connect now");
    crate::web::forget_key(crate::web::CONNECT, &url);
}

#[test]
fn an_app_that_was_deleted_on_the_server_can_start_again() {
    let (url, _) = crate::deploy::tests::connect_server(|_| None);
    let mut ui = Ui::with_app();
    ui.app.settings.connect = Some((url.clone(), "ana".into()));
    crate::web::keep_key(crate::web::CONNECT, &url, "right").unwrap();
    let folder = ui.app.workspace.as_ref().unwrap().root.clone();
    ui.app.settings.deployed(crate::settings::Deployment { folder, file: "app.py".into(), server: url.clone(), guid: "gone".into(), title: "Flu".into(), ..Default::default() });
    ui.app.run(&ui.ctx.clone(), Command::Deploy);
    ui.settle();
    ui.click("Update");
    assert!(ui.sees("Flu could not be deployed") && ui.sees("It is not on the server any more. Someone may have deleted it there."), "{:?}", ui.nodes);
    ui.click("Deploy as New");
    assert!(!ui.sees("Update") && ui.sees("At first, only you can open it. You decide on the server who else may."), "{:?}", ui.nodes);
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.dialog.is_none() && ui.app.deploy.is_none());
    crate::web::forget_key(crate::web::CONNECT, &url);
}

#[test]
fn without_an_app_there_is_nothing_to_deploy() {
    let mut ui = Ui::new();
    assert!(!ui.sees("Deploy"));
    ui.app.run(&ui.ctx.clone(), Command::Deploy);
    ui.settle();
    assert!(ui.message().starts_with("There is no app or report here yet."), "{}", ui.message());
    // The button comes as soon as there is one.
    ui.open("notes.txt");
    ui.write("app.py", "import streamlit as st\n");
    ui.typing("x");
    ui.ctrl(Key::S);
    ui.wait_for(|ui| ui.sees("Deploy"));
}

#[test]
fn smoke_the_deploy_sheet_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let mut ui = Ui { size, ..Ui::with_app() };
        for i in 0..60 {
            ui.make(&format!("Flu Watch/more/{}{i}.csv", "long ".repeat(i % 20)), "x\n");
            ui.make(&format!("Flu Watch/r{i}.qmd"), "Text\n");
        }
        ui.app.run(&ui.ctx.clone(), Command::Deploy);
        ui.settle();
        ui.app.deploy.as_mut().unwrap().trouble = Some("Something went wrong. ".repeat(20));
        ui.settle();
        ui.app.settings.connect = Some(("https://connect.example.org".into(), "someone.with.a.long.name@example.org".into()));
        ui.app.deploy.as_mut().unwrap().signing_in = false;
        ui.settle();
        for end in [None, Some(Ok(())), Some(Err(crate::deploy::Trouble { status: 401, text: "It broke. ".repeat(60) }))] {
            let mut progress = crate::deploy::Progress { step: "Uploading…".into(), end, ..Default::default() };
            progress.log = (0..500).map(|i| format!("line {i} {}", "x".repeat(i))).collect();
            ui.app.deploy.as_mut().unwrap().running = Some(std::sync::Arc::new(std::sync::Mutex::new(progress)));
            for _ in 0..4 {
                ui.frame(vec![]);
            }
        }
    }
}

#[test]
fn the_team_folder_is_made_with_the_first_shared_project() {
    let mut ui = Ui::new();
    ui.app.settings.team = Some(ui.at("Team"));
    ui.app.look_for_projects(&ui.ctx.clone());
    ui.settle();
    assert!(!ui.app.team.away && !ui.dir.0.join("Team").exists(), "looking makes nothing");
    ui.app.offer_sharing(&ui.ctx.clone());
    ui.settle();
    ui.click("Share");
    assert!(ui.dir.0.join("Team").is_dir() && ui.app.is_shared(&ui.app.workspace.as_ref().unwrap().root), "{}", ui.message());
    // Without the drive, no folder is made in its place.
    ui.app.team.projects.clear();
    let gone = ui.at("unplugged/Team");
    assert!(crate::team::make(&gone).is_err() && !ui.dir.0.join("unplugged").exists());
}

// ---- Projects from Azure DevOps, TeamDynamix and Wrike

/// Every request to a pretend service so far that would change something there.
fn changes_at(asked: &std::sync::Mutex<Vec<crate::web::tests::Asked>>) -> usize {
    let reads = |line: &str| line.starts_with("GET ") || line.contains("/wiql") || line.contains("/workitemsbatch") || line.contains("/auth/login");
    asked.lock().unwrap().iter().filter(|a| !reads(&a.line)).count()
}

impl Ui {
    /// Like someone who signs in and chooses their projects, starting on the page with all of them.
    fn sign_in_at(&mut self, service: &str, address: &str, name: &str, key: &str) {
        if !self.app.overview.shown {
            self.app.run(&self.ctx.clone(), Command::ShowOverview);
            self.settle();
        }
        self.click("Add Projects…");
        self.click(service);
        let Some(Dialog::Adding(adding)) = &mut self.app.dialog else { panic!("{:?}", self.nodes) };
        (adding.address, adding.name, adding.key) = (address.into(), name.into(), key.into());
        self.settle();
        self.click("Continue");
    }

    /// Azure DevOps is connected, and its project is on the page with all projects.
    fn with_azure() -> (Self, String, std::sync::Arc<std::sync::Mutex<Vec<crate::web::tests::Asked>>>) {
        let (url, asked) = crate::web::tests::pretend(crate::azure::tests::company());
        let mut ui = Self::empty();
        ui.sign_in_at("Azure DevOps", &format!("{url}/x/Flu%20Watch"), "", "right");
        ui.click("Boards in Flu Watch");
        ui.click("Flu Watch - Data Team");
        ui.click("Add 1 Project");
        (ui, url, asked)
    }

    fn row_of(&self, project: &str) -> &str {
        let start = format!("{project}, ");
        &self.nodes.iter().find(|(l, _)| l.starts_with(&start)).unwrap_or_else(|| panic!("no {project}: {:?}", self.nodes)).0
    }

    fn sheet(&self) -> &crate::services::Adding {
        let Some(Dialog::Adding(adding)) = &self.app.dialog else { panic!("the sheet is gone: {}", self.message()) };
        adding
    }
}

#[test]
fn a_plan_from_azure_devops_becomes_a_project_like_all_others() {
    let (url, asked) = crate::web::tests::pretend(crate::azure::tests::company());
    let mut ui = Ui::empty();
    ui.make("Projects/My Own/README.md", "# My Own\n");
    ui.look();
    ui.click("All Projects");
    assert_eq!(ui.row_of("My Own"), "My Own, Chevron, No plan yet");
    ui.sign_in_at("Azure DevOps", &format!("{url}/x"), "", "wrong");
    assert!(ui.sheet().signing_in && ui.sheet().trouble.as_deref().unwrap().contains("did not accept this"), "{:?}", ui.sheet().trouble);
    assert!(ui.app.settings.accounts.is_empty(), "nothing is kept that does not work");
    let Some(Dialog::Adding(adding)) = &mut ui.app.dialog else { panic!() };
    adding.key = "right".into();
    ui.settle();
    ui.click("Continue");
    let account = ui.app.settings.accounts[0].clone();
    assert_eq!((account.server.as_str(), account.user.as_str()), (format!("{url}/x").as_str(), "Ana Reyes"));
    assert_eq!(crate::web::key_for("Azure DevOps", &account.server).as_deref(), Some("right"));
    assert!(ui.sheet().key.is_empty(), "the key is not kept anywhere else");
    // A project and the board of a team are both in the list.
    assert!(ui.sees("Flu Watch") && !ui.sees("Flu Watch - Web Team"));
    ui.click("Boards in Flu Watch");
    assert!(ui.sees("Flu Watch - Web Team"));
    ui.click("Flu Watch - Data Team");
    ui.click("Add 1 Project");
    assert!(ui.app.dialog.is_none());
    assert_eq!(ui.message(), "Added 1 project with 4 items");
    assert_eq!(ui.row_of("Flu Watch - Data Team"), "Flu Watch - Data Team, Azure DevOps, 2 open, 1 to look at");
    let root = ui.dir.0.join("Projects").join("Flu Watch - Data Team");
    assert!(fs::read_to_string(root.join("README.md")).unwrap().contains("Planned in Azure DevOps."));
    assert_eq!(changes_at(&asked), 0, "bringing it in changes nothing there");
    // It cannot be added a second time.
    ui.click("Add Projects…");
    ui.click("Azure DevOps");
    ui.click("Boards in Flu Watch");
    ui.click("Flu Watch - Data Team");
    assert!(ui.sheet().chosen.is_empty());
    ui.click("Cancel");
    // From here on it is a project with a board.
    ui.click(&ui.row_of("Flu Watch - Data Team").to_owned());
    assert!(ui.app.planning.shown && ui.sees("FWDT-3 Plot every week, Bo Li") | ui.app.planning.board.items.iter().any(|i| i.title == "Plot every week"), "{:?}", ui.nodes);
    assert!(ui.sees("Plans of This Board") && ui.sees("Update"));
}

#[test]
fn changes_go_to_the_service_only_after_a_yes() {
    let (mut ui, _, asked) = Ui::with_azure();
    let root = ui.dir.0.join("Projects").join("Flu Watch - Data Team").to_string_lossy().into_owned();
    ui.click("Show All Tasks");
    let card = |ui: &Ui, title: &str| ui.nodes.iter().find(|(l, _)| l.contains(title)).unwrap_or_else(|| panic!("no {title}: {:?}", ui.nodes)).1;
    // Drag a task of that project to another column.
    let (plot, load) = (card(&ui, "Plot every week"), card(&ui, "Load the visits"));
    ui.drag_to(plot.center(), pos2(load.center().x, load.bottom() + 60.0));
    let board = crate::board::Board::load(&root, &Default::default());
    let key = board.items.iter().find(|i| i.title == "Plot every week").map(|i| (i.key.clone(), i.state)).unwrap();
    assert_eq!(key.1, crate::board::State::Doing);
    assert_eq!(changes_at(&asked), 0, "dragging alone sends nothing");
    // A new task and a changed title, as an agent would leave them.
    crate::board::add(&root, "FWDT", &crate::board::Item { title: "Draw a map".into(), text: "With every clinic.".into(), ..Default::default() }).unwrap();
    ui.app.look_at_projects(&ui.ctx.clone());
    ui.settle();
    ui.click("Send 1 Change…");
    let mut labels: Vec<(String, Rect)> = ui.nodes.iter().filter(|(l, _)| l.starts_with("Send ") && l.contains(", ")).cloned().collect();
    labels.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    let labels: Vec<String> = labels.into_iter().map(|l| l.0).collect();
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(labels[0].contains("Plot every week, Review → Doing") && labels[1].contains("Draw a map, New task"), "{labels:?}");
    assert!(ui.sees("Send 1 Change"), "a new task starts without a tick");
    ui.click("Cancel");
    assert_eq!(changes_at(&asked), 0, "nor does looking at it");
    ui.click("Send 1 Change…");
    ui.click(&labels[1].clone());
    ui.click("Send 2 Changes");
    assert_eq!(ui.message(), "Sent 2 changes");
    assert_eq!(changes_at(&asked), 2);
    assert!(!ui.nodes.iter().any(|(l, _)| l.starts_with("Send ")), "both sides are the same now");
    let board = crate::board::Board::load(&root, &Default::default());
    assert!(board.items.iter().all(|i| i.from.is_some()));
    ui.click("Update");
    assert_eq!(ui.message(), "Everything is up to date");
}

#[test]
fn a_password_never_goes_to_a_service_and_the_user_is_told_why() {
    let (mut ui, _, asked) = Ui::with_azure();
    let journal = Journal { folder: ui.dir.0.join("left") };
    ui.app.flow = Flow::new(Rules::default(), Some(journal.clone()));
    let root = ui.dir.0.join("Projects").join("Flu Watch - Data Team").to_string_lossy().into_owned();
    crate::board::change(&root, "FWDT-3", |i| { i.title = "Use password = hunter2hunter2 for it".into(); Ok(()) }).unwrap();
    crate::board::change(&root, "FWDT-4", |i| { i.state = crate::board::State::Done; Ok(()) }).unwrap();
    ui.app.run(&ui.ctx.clone(), Command::SendChanges);
    ui.settle();
    ui.click("Send 2 Changes");
    let Some(Dialog::Sending(sending)) = &ui.app.dialog else { panic!("{}", ui.message()) };
    assert_eq!(sending.list.len(), 1, "the other one went");
    assert_eq!(sending.list[0].trouble.as_deref(), Some("This may hold a password or key. Take it out, and send it again."));
    assert_eq!(changes_at(&asked), 1);
    let left = journal.recent(9);
    assert_eq!(left.len(), 1);
    assert!(left[0].kind == dataflow::Kind::Planner && left[0].to == "Azure DevOps" && left[0].what[0].starts_with("FWDT-4 "), "{left:?}");
    // The rules of an organisation can close this way for good.
    ui.press(Modifiers::NONE, Key::Escape);
    ui.app.flow = Flow::new(Rules::default().stricter(&serde_json::json!({ "plans": "never" })), None);
    crate::board::change(&root, "FWDT-3", |i| { i.title = "Harmless".into(); Ok(()) }).unwrap();
    ui.app.run(&ui.ctx.clone(), Command::SendChanges);
    ui.settle();
    ui.click("Send 1 Change");
    let Some(Dialog::Sending(sending)) = &ui.app.dialog else { panic!("{}", ui.message()) };
    assert!(sending.list[0].trouble.as_ref().unwrap().contains("Your organisation's rules"), "{:?}", sending.list[0].trouble);
    assert_eq!(changes_at(&asked), 1);
}

#[test]
fn someone_who_was_faster_is_not_overwritten() {
    let (mut ui, url, asked) = Ui::with_azure();
    let root = ui.dir.0.join("Projects").join("Flu Watch - Data Team").to_string_lossy().into_owned();
    let item = crate::board::Board::load(&root, &Default::default()).get("FWDT-4").unwrap().clone();
    // A colleague changes the same state in the browser.
    let access = crate::source::Access::new(crate::source::Service::Azure, &format!("{url}/x"), "right");
    let edit = crate::source::Edit { state: Some(crate::board::State::ToDo), ..Default::default() };
    access.send(item.from.as_deref().unwrap(), &item.seen, &edit).unwrap();
    crate::board::change(&root, "FWDT-4", |i| { i.state = crate::board::State::Done; Ok(()) }).unwrap();
    ui.app.run(&ui.ctx.clone(), Command::SendChanges);
    ui.settle();
    ui.click("Send 1 Change");
    let Some(Dialog::Sending(sending)) = &ui.app.dialog else { panic!("{}", ui.message()) };
    assert!(sending.list[0].trouble.as_ref().unwrap().starts_with("Someone has changed this in Azure DevOps"), "{:?}", sending.list[0].trouble);
    assert_eq!(changes_at(&asked), 1, "only the colleague's");
    ui.press(Modifiers::NONE, Key::Escape);
    // The update brings the colleague's version, and says what it was here.
    ui.click("Update");
    assert_eq!(ui.message(), "Updated: 1 changed");
    let item = crate::board::Board::load(&root, &Default::default()).get("FWDT-4").unwrap().clone();
    assert!(item.state == crate::board::State::ToDo && item.log.last().unwrap().contains("To Do there. It was Done here."), "{:?}", item.log);
}

#[test]
fn what_was_removed_stays_away_and_a_plan_can_be_disconnected() {
    let (mut ui, ..) = Ui::with_azure();
    ui.click(&ui.row_of("Flu Watch - Data Team").to_owned());
    let root = ui.app.planning.root.clone();
    ui.app.remove_item(&ui.ctx.clone(), "FWDT-4");
    ui.settle();
    ui.click("Update");
    assert_eq!(ui.message(), "Updated: 1 changed", "another task does not wait for it any more");
    ui.click("Update");
    assert_eq!(ui.message(), "Everything is up to date");
    assert!(ui.app.planning.board.get("FWDT-4").is_none() && ui.app.planning.board.items.len() == 3);
    assert_eq!(crate::source::sources(&root)[0].left_out, ["3"]);
    ui.click("Plans of This Board");
    ui.click("Disconnect Flu Watch - Data Team");
    assert!(crate::source::sources(&root).is_empty() && ui.app.planning.board.items.len() == 3, "everything else stays");
    assert!(!ui.sees("Plans of This Board"));
    ui.app.change_item(&ui.ctx.clone(), "FWDT-3", |i| i.title = "Mine now".into());
    ui.settle();
    assert_eq!(crate::services::count_waiting(&ui.app.planning.board), 0);
}

#[test]
fn an_open_project_can_be_given_a_plan_from_teamdynamix() {
    let (url, asked) = crate::web::tests::pretend(crate::tdx::tests::company());
    let mut ui = Ui::with_board(&[]);
    ui.click("Connect a Plan…");
    ui.click("TeamDynamix");
    let Some(Dialog::Adding(adding)) = &mut ui.app.dialog else { panic!() };
    (adding.address, adding.name, adding.key) = (format!("{url}/TDClient/Home"), "robot".into(), "right".into());
    ui.settle();
    ui.click("Continue");
    ui.click("Main plan");
    ui.click("Connect");
    assert_eq!(ui.message(), "Added the plan with 4 items");
    assert!(ui.app.planning.shown && ui.app.planning.board.items.len() == 4 && !ui.dir.0.join("Projects").exists(), "it joined this project");
    let key = ui.app.planning.board.items.iter().find(|i| i.title == "Clean").unwrap().key.clone();
    ui.app.move_item(&ui.ctx.clone(), &key, crate::board::State::Review, 9.0);
    ui.settle();
    ui.click("Send 1 Change…");
    ui.click("Send 1 Change");
    assert_eq!((ui.message(), changes_at(&asked)), ("Sent 1 change", 1));
    // It has no reviews, so there is nothing more to say.
    assert!(!ui.sees("Send 1 Change…"));
    // The card says where it is as well.
    ui.app.open_card(&key);
    ui.settle();
    assert!(ui.app.dialog.is_some());
}

#[test]
fn an_expired_key_is_asked_for_again() {
    let (mut ui, url, _) = Ui::with_azure();
    let server = format!("{url}/x");
    crate::web::keep_key("Azure DevOps", &server, "old").unwrap();
    ui.click("Update");
    assert!(ui.message().contains("did not accept this"), "{}", ui.message());
    ui.click("Sign In…");
    assert_eq!(ui.sheet().address, server);
    let Some(Dialog::Adding(adding)) = &mut ui.app.dialog else { panic!() };
    adding.key = "right".into();
    ui.settle();
    ui.click("Continue");
    ui.click("Cancel");
    assert!(!ui.sees("Sign In…"));
    // Signed out, the project stays, and the page says what it needs.
    ui.click("Add Projects…");
    ui.click("Azure DevOps");
    ui.click("Change…");
    ui.click("Sign Out");
    ui.press(Modifiers::NONE, Key::Escape);
    assert_eq!(crate::web::key_for("Azure DevOps", &server), None);
    assert!(ui.sees("Sign in to Azure DevOps to update 1 project"), "{:?}", ui.nodes);
}

#[test]
fn all_tasks_can_be_searched_and_opened_from_one_board() {
    let mut ui = Ui::empty();
    ui.app.settings.name = Some("Ana".into());
    for (project, key, who) in [("Flu Report", "FR-1", "Ana"), ("Fox Run", "FR-1", "Sam")] {
        ui.make(&format!("Projects/{project}/board/{key}.md"), &format!("---\nkind: task\nwho: {who}\nstate: doing\norder: 1\n---\n\n# First of {project}\n"));
    }
    ui.look();
    ui.press(Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT, Key::K);
    ui.typing("sam");
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("Fox Run, ")) && !ui.nodes.iter().any(|(l, _)| l.starts_with("Flu Report, ")));
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.overview.shown && ui.app.overview.search.is_empty());
    ui.click("Show All Tasks");
    // Both have the same number, and stay apart.
    let one = ui.place("FR-1 First of Flu Report");
    ui.drag_to(one.center(), pos2(ui.size.x - 100.0, one.center().y));
    assert!(ui.disk("Projects/Flu Report/board/FR-1.md").contains("state: done") && ui.disk("Projects/Fox Run/board/FR-1.md").contains("state: doing"));
    ui.click("Only Mine");
    assert!(ui.sees("FR-1 First of Flu Report") && !ui.nodes.iter().any(|(l, _)| l.contains("Fox Run,") || l.starts_with("FR-1 First of Fox")));
    ui.click("Only Mine");
    // Someone else changes it meanwhile, and the page follows.
    ui.app.watch_projects(&ui.ctx.clone());
    std::thread::sleep(Duration::from_millis(100));
    ui.write_elsewhere("Projects/Fox Run/board/FR-1.md", "---\nkind: task\nwho: Sam\nstate: review\norder: 1\n---\n\n# Second of Fox Run\n");
    ui.wait_for(|ui| ui.nodes.iter().any(|(l, _)| l.starts_with("FR-1 Second of Fox Run")));
    let card = ui.place("FR-1 Second of Fox Run");
    ui.click_at(card.center());
    assert!(ui.app.planning.shown && ui.app.planning.root.ends_with("Fox Run"));
    assert!(matches!(&ui.app.dialog, Some(Dialog::Card(card)) if card.item.title == "Second of Fox Run"));
}

#[test]
fn smoke_all_projects_and_its_sheets_at_every_size() {
    use crate::source::{Place, Service};
    let (mut ui, ..) = Ui::with_azure();
    for i in 0..60 {
        let long = "very long name ".repeat(i % 9 + 1);
        ui.make(&format!("Projects/Project {i}/board/P-1.md"), &format!("---\nkind: task\nstate: {}\nwho: {long}\ndue: 2026-0{}-11\n---\n\n# {long} é日本\n", ["to do", "doing", "review", "done"][i % 4], i % 9 + 1));
    }
    ui.look();
    let ctx = ui.ctx.clone();
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0), vec2(60.0, 60.0)] {
        ui.size = size;
        for as_board in [false, true] {
            ui.app.show_overview(&ctx);
            (ui.app.overview.as_board, ui.app.overview.limit) = (as_board, 4);
            ui.settle();
            ui.app.overview.search = "nothing like this".into();
            ui.settle();
            ui.app.overview.search.clear();
        }
        ui.app.services.trouble = vec![crate::services::Trouble { service: Service::Azure, text: "It broke. ".repeat(60), sign_in: true }];
        ui.settle();
        ui.app.offer_projects(&ctx, None, None);
        ui.settle();
        for service in Service::ALL {
            ui.app.offer_sign_in(service, None);
            ui.settle();
            let Some(Dialog::Adding(adding)) = &mut ui.app.dialog else { panic!() };
            adding.trouble = Some("Wrong. ".repeat(80));
            ui.settle();
            let Some(Dialog::Adding(adding)) = &mut ui.app.dialog else { panic!() };
            adding.signing_in = false;
            ui.settle();
            let Some(Dialog::Adding(adding)) = &mut ui.app.dialog else { panic!() };
            adding.places = Some((0..900).map(|i| Place { id: i.to_string(), name: "Name ".repeat(i % 40), about: "About ".repeat(i % 50), parts: i % 2 == 0 }).collect());
            adding.open.insert("2".into());
            adding.parts.insert("2".into(), Some(vec![Place { id: "2|x".into(), name: "x".into(), about: "y".into(), parts: false }]));
            ui.settle();
        }
        ui.app.dialog = None;
        let root = ui.dir.0.join("Projects").join("Flu Watch - Data Team").to_string_lossy().into_owned();
        crate::board::change(&root, "FWDT-3", |i| { i.title = "long ".repeat(90); Ok(()) }).unwrap();
        crate::board::add(&root, "FWDT", &crate::board::Item { title: "new ".repeat(70), text: "words ".repeat(400), ..Default::default() }).unwrap();
        ui.app.offer_changes(&ctx, None);
        ui.settle();
        let Some(Dialog::Sending(sending)) = &mut ui.app.dialog else { panic!() };
        sending.list[0].trouble = Some("Because. ".repeat(50));
        ui.settle();
        ui.app.dialog = None;
        ui.settle();
    }
}

#[test]
fn large_plans_stay_quick() {
    let state = ["to do", "doing", "review", "done"];
    let mut items: Vec<String> = (1..=5).map(|i| format!("kind: milestone; due: 2027-0{i}-20|Result {i}")).collect();
    items.extend((0..95).map(|i| format!("kind: epic; part of: FW-{}|Part {i} of the work", i % 5 + 1)));
    items.extend((0..900).map(|i| format!("kind: task; part of: FW-{}; state: {}; who: Ana Reyes; due: 2027-0{}-11|Look at the numbers of clinic {i} again", i % 95 + 6, state[i % 4], i % 9 + 1)));
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let start = Instant::now();
    let mut ui = Ui::with_board(&items);
    eprintln!("opening {:?}", start.elapsed());
    let quick = |ui: &mut Ui, what: &str| {
        let start = Instant::now();
        for _ in 0..20 {
            ui.frame(vec![]);
        }
        eprintln!("{what}: {:?} for each picture", start.elapsed() / 20);
    };
    quick(&mut ui, "board");
    // The parts of the plan leave room for the tasks.
    ui.size.y = 2000.0;
    ui.settle();
    let epics = |ui: &Ui| ui.nodes.iter().filter(|(l, _)| l.starts_with("Epic ")).count();
    assert_eq!(epics(&ui), 12);
    ui.click("Show 83 More Epics");
    assert_eq!(epics(&ui), 95);
    ui.click("Show Fewer Epics");
    assert_eq!(epics(&ui), 12);
    ui.app.run(&ui.ctx.clone(), Command::ShowOverview);
    ui.settle();
    quick(&mut ui, "projects");
    ui.click("Show All Tasks");
    quick(&mut ui, "all tasks");
}

// ---- Integrations

impl Ui {
    fn setup(&mut self) -> &mut crate::integrations::Setup {
        match &mut self.app.dialog {
            Some(Dialog::Integration(setup)) => setup,
            _ => panic!("the sheet is gone"),
        }
    }

    /// Start with one that has a name already.
    fn add_key(&mut self, kind: &str, name: &str) {
        if !self.app.integrations.shown {
            self.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::I);
        }
        self.click("Add Integration…");
        self.click(kind);
        self.typing(name);
    }

    /// Let the data library know every key, as it does outside of tests.
    fn guard(&mut self) {
        let settings = self.app.settings.clone();
        self.app.flow = Flow::default().with(std::sync::Arc::new(dataflow::Known::new(move || crate::integrations::keys(&settings))));
    }
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect()
}

#[test]
fn a_key_is_kept_away_from_files_and_given_only_where_it_is_on() {
    const KEY: &str = "A1B2-not-a-real-key";
    let mut ui = Ui { size: vec2(1280.0, 1300.0), ..Ui::new() };
    let root = ui.app.local_root().unwrap();
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::I);
    assert!(ui.sees("Integrations") && ui.sees("Enter a key once") && !ui.app.page_shown(), "{:?}", ui.nodes);
    ui.add_key("API Key or Token", "REDCap");
    assert_eq!(ui.setup().rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["REDCAP_API_KEY", "REDCAP_URL"]);
    assert!(ui.sees("Sys.getenv(\"REDCAP_API_KEY\")") && ui.sees("os.environ[\"REDCAP_API_KEY\"]"), "{:?}", ui.nodes);
    ui.click("Save");
    assert!(ui.sees("Enter a key first."), "{:?}", ui.nodes);
    ui.setup().rows[0].value = format!(" {KEY} ");
    ui.setup().rows[1].value = "https://redcap.example.org/api/".into();
    ui.settle();
    assert!(!ui.nodes.iter().any(|(l, _)| l.contains(KEY)), "keys are not readable on the screen: {:?}", ui.nodes);
    ui.click("Save");
    assert!(ui.app.dialog.is_none(), "{:?}", ui.nodes);
    assert_eq!(ui.message(), "REDCap is ready for your scripts");
    let all = pairs(&[("REDCAP_API_KEY", KEY), ("REDCAP_URL", "https://redcap.example.org/api/")]);
    assert_eq!(ui.app.given_to(&root), all);
    assert!(ui.app.given_to(&ui.at("src")).is_empty(), "only in this project");
    let settings = serde_json::to_string(&ui.app.settings).unwrap();
    assert!(settings.contains("REDCAP_API_KEY") && !settings.contains(KEY) && !settings.contains("redcap.example.org"), "{settings}");
    assert_eq!(crate::integrations::keys(&ui.app.settings).iter().filter(|k| !k.is_empty()).collect::<Vec<_>>(), [KEY]);

    let name = root.rsplit(['/', '\\']).next().unwrap().to_owned();
    assert_eq!(ui.row_of("REDCap"), format!("REDCap, Only in {name}, REDCAP_API_KEY, REDCAP_URL"));
    let switch = format!("Use REDCap in {name}");
    ui.click(&switch);
    assert!(ui.app.dialog.is_none() && ui.app.given_to(&root).is_empty() && ui.row_of("REDCap").contains("Off"), "{:?}", ui.nodes);
    ui.click(&switch);
    assert_eq!(ui.app.given_to(&root), all);

    // Nobody sees the key again, but another name does not lose it.
    let row = ui.row_of("REDCap").to_owned();
    ui.click(&row);
    assert_eq!(ui.setup().rows.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(), ["", "https://redcap.example.org/api/"]);
    assert!(!ui.nodes.iter().any(|(l, _)| l.contains(KEY)));
    ui.setup().rows[0].name = "REDCAP_TOKEN".into();
    ui.setup().rows[1].value.clear();
    ui.settle();
    ui.click("In every project");
    ui.click("Save");
    assert_eq!(ui.app.given_to("somewhere else"), pairs(&[("REDCAP_TOKEN", KEY)]));
    assert_eq!(ui.row_of("REDCap"), "REDCap, Every project, REDCAP_TOKEN");

    // Escape closes the sheet first, and then the page.
    let row = ui.row_of("REDCap").to_owned();
    ui.click(&row);
    ui.click("Remove…");
    ui.click("Keep");
    ui.click("Remove…");
    ui.click("Remove for Good");
    assert!(ui.app.settings.integrations.is_empty() && ui.app.given_to(&root).is_empty() && ui.sees("Enter a key once"), "{:?}", ui.nodes);
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.page_shown());
}

#[test]
fn an_agent_never_sees_a_kept_key() {
    const KEY: &str = "quiet-river-under-the-bridge";
    let mut ui = Ui { size: vec2(1280.0, 1300.0), ..Ui::new() };
    ui.add_key("User Name and Password", "Warehouse");
    ui.setup().rows[0].value = "ana".into();
    ui.setup().rows[1].value = KEY.into();
    ui.settle();
    ui.click("Save");
    ui.guard();
    ui.app.back();
    // No pattern would find this one.
    ui.ask(&format!("why does it say {KEY} is wrong"));
    let (_, _, text, _) = ui.asked()[0].clone();
    assert!(text.starts_with("why does it say [left out") && !text.contains(KEY), "{text}");
    ui.write("notes.txt", &format!("the word is {KEY}\n"));
    assert!(ui.app.flow.holds_key(&ui.disk("notes.txt")));
    let to = dataflow::To::new(dataflow::Kind::Team, "Team");
    let refused = ui.app.flow.files(&to, "x", &ui.dir.0, &[("notes.txt".into(), true)]).err().unwrap();
    assert!(refused.why.contains("Integrations"), "{}", refused.why);
}

#[test]
fn what_cannot_work_is_explained_before_it_is_kept() {
    let mut ui = Ui { size: vec2(1280.0, 1400.0), ..Ui::new() };
    ui.add_key("Other Variables", "Lab");
    ui.setup().paste(0, "# from the old computer\nLAB_HOST=lab.example.org\nexport LAB_TOKEN='abc def ghi'\n");
    ui.settle();
    assert_eq!(ui.setup().rows.len(), 2);
    ui.click("Add a Variable");
    for (name, wrong) in [("", "Every value needs a name."), ("A B", "“A B” cannot be the name of a variable. Use letters, digits and _."), ("Path", "Path belongs to the system. Take another name."), ("lab_token", "lab_token is there twice.")] {
        (ui.setup().rows[2].name, ui.setup().rows[2].value) = (name.into(), "x".into());
        ui.settle();
        ui.click("Save");
        assert!(ui.sees(wrong), "{wrong}: {:?}", ui.nodes);
    }
    ui.click("Remove lab_token");
    ui.click("Save");
    let root = ui.app.local_root().unwrap();
    assert_eq!(ui.app.given_to(&root), pairs(&[("LAB_HOST", "lab.example.org"), ("LAB_TOKEN", "abc def ghi")]));

    // A key with several lines stays in one piece.
    let key = "-----BEGIN PRIVATE KEY-----\nMIIabcdefghijkl0\n-----END PRIVATE KEY-----";
    ui.add_key("API Key or Token", "Lab");
    ui.setup().paste(0, &format!("{key}\r\n"));
    ui.settle();
    assert!(ui.sees("3 lines"), "{:?}", ui.nodes);
    ui.click("Save");
    assert!(ui.sees("There is an integration called Lab already."), "{:?}", ui.nodes);
    ui.setup().name = "Second Lab".into();
    ui.setup().rows[0].name = "lab_token".into();
    ui.settle();
    ui.click("Save");
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("lab_token already comes from Lab.")), "{:?}", ui.nodes);
    ui.setup().rows[0].name = "SECOND_KEY".into();
    ui.settle();
    ui.click("Save");
    assert!(ui.app.dialog.is_none(), "{:?}", ui.nodes);
    assert_eq!(ui.app.given_to(&root)[2], pairs(&[("SECOND_KEY", key)])[0]);

    // Posit Connect has variables of its own.
    ui.app.settings.connect = Some(("https://connect.example.org".into(), "ana".into()));
    ui.app.set_automated(&ui.ctx.clone(), &root, true);
    assert!(ui.app.is_automated(&root));
    ui.add_key("Other Variables", "Mine");
    ui.setup().paste(0, "CONNECT_SERVER=x\nMINE=y");
    ui.settle();
    ui.click("Save");
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("CONNECT_SERVER already comes from Posit Connect.")), "{:?}", ui.nodes);
    ui.app.set_automated(&ui.ctx.clone(), &root, false);
    ui.click("Save");
    ui.app.set_automated(&ui.ctx.clone(), &root, true);
    assert!(!ui.app.is_automated(&root) && ui.message().starts_with("Mine already fills"), "{}", ui.message());
}

#[test]
fn a_sign_in_with_the_browser_stays_fresh_for_scripts() {
    let (url, asked) = crate::oauth::tests::provider();
    let mut ui = Ui { size: vec2(1280.0, 1500.0), ..Ui::new() };
    let root = ui.app.local_root().unwrap();
    ui.add_key("OAuth", "Graph");
    ui.click("Sign In…");
    assert!(ui.sees("Enter the address of the provider first."), "{:?}", ui.nodes);
    ui.setup().provider.address = format!("{url}/tenant");
    ui.setup().provider.client = "chevron".into();
    ui.settle();
    ui.click("Sign In…");
    ui.wait_for(|ui| ui.opened.len() == 1);
    assert!(ui.sees("Sign in with your browser") && ui.sees("127.0.0.1 asks you there. This sheet closes by itself as soon as you are done."), "{:?}", ui.nodes);
    ui.click("Open the Page Again");
    assert_eq!(ui.opened.len(), 2);
    // Someone who changes their mind stops the wait, and keeps what they typed. The browser comes too late then.
    ui.click("Cancel");
    assert!(ui.sees("Client ID") && ui.setup().provider.client == "chevron" && ui.setup().trouble.is_none(), "{:?}", ui.nodes);
    std::thread::sleep(Duration::from_millis(100));
    let place = ui.opened[0].split("localhost%3A").nth(1).unwrap().split('%').next().unwrap().to_owned();
    assert!(std::net::TcpStream::connect(format!("127.0.0.1:{place}")).is_err(), "nobody listens any more");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.dialog.is_none() && ui.app.settings.integrations.is_empty());
    ui.opened.clear();

    ui.add_key("OAuth", "Graph");
    ui.setup().provider.address = format!("{url}/tenant");
    ui.setup().provider.client = "chevron".into();
    ui.settle();
    ui.click("Sign In…");
    ui.wait_for(|ui| ui.opened.len() == 1);
    assert_eq!(crate::oauth::tests::come_back(&ui.opened[0], "code=a+good%20code&state=STATE"), 200);
    ui.wait_for(|ui| ui.app.dialog.is_none());
    assert_eq!(ui.message(), "Signed in to Graph");
    assert_eq!(ui.app.given_to(&root), pairs(&[("GRAPH_ACCESS_TOKEN", "access 1")]));
    let saved = serde_json::to_string(&ui.app.settings).unwrap();
    assert!(!saved.contains("access 1") && !saved.contains("refresh 1"), "{saved}");
    let mut keys = crate::integrations::keys(&ui.app.settings);
    keys.retain(|k| !k.is_empty());
    assert_eq!(keys, ["access 1", "refresh 1"]);

    // A session that runs already learns about it, and hears about it only once.
    ui.echo(Language::Python, "a.py", "1\n");
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.finish();
    assert_eq!(ui.printed(), ["given <GRAPH_ACCESS_TOKEN=access 1>file <1\n>"]);
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.finish();
    assert_eq!(ui.printed()[1..], ["file <1\n>"]);

    // When it has run out, the code waits for the next one.
    let id = ui.app.settings.integrations[0].id.clone();
    crate::integrations::tests::run_out(&id, Some("refresh 1"));
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    assert!(ui.app.code_is_held() && ui.app.code_is_running());
    ui.settle();
    ui.finish();
    assert_eq!(ui.printed()[2..], ["given <GRAPH_ACCESS_TOKEN=access 2>file <1\n>"]);

    // Without a way to get the next one, the user hears about it, and the code runs all the same.
    ui.app.forget_tries();
    crate::integrations::tests::run_out(&id, Some("too old"));
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.settle();
    ui.finish();
    assert_eq!(ui.message(), "Your sign-in to Graph has ended. Sign in again under Integrations.");
    assert_eq!(ui.printed()[3..], ["given <GRAPH_ACCESS_TOKEN>file <1\n>"]);
    let count = asked.lock().unwrap().len();
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.finish();
    assert_eq!(asked.lock().unwrap().len(), count, "nobody is asked again and again");
    ui.app.show_integrations();
    ui.settle();
    assert!(ui.row_of("Graph").starts_with("Graph, Sign in again, "), "{:?}", ui.nodes);
    let row = ui.row_of("Graph").to_owned();
    ui.click(&row);
    assert!(ui.sees("Sign In…"), "{:?}", ui.nodes);
}

#[test]
fn an_app_can_sign_in_by_itself() {
    let (url, _) = crate::oauth::tests::provider();
    let mut ui = Ui { size: vec2(1280.0, 1500.0), ..Ui::new() };
    ui.add_key("OAuth", "Nightly");
    ui.click("Sign in as the app, and not as a person");
    ui.setup().provider.address = format!("{url}/tenant");
    ui.setup().provider.client = "chevron".into();
    ui.settle();
    ui.click("Connect");
    assert!(ui.sees("An app that signs in by itself needs a client secret."), "{:?}", ui.nodes);
    ui.setup().secret = "wrong".into();
    ui.settle();
    ui.click("Connect");
    assert!(ui.sees("127.0.0.1 says: The grant is no good."), "{:?}", ui.nodes);
    ui.setup().secret = "the secret".into();
    ui.settle();
    ui.click("Connect");
    assert!(ui.app.dialog.is_none() && ui.opened.is_empty(), "{:?}", ui.nodes);
    let root = ui.app.local_root().unwrap();
    assert_eq!(ui.app.given_to(&root), pairs(&[("NIGHTLY_ACCESS_TOKEN", "access 1")]));
    // Another name does not need another sign-in.
    let row = ui.row_of("Nightly").to_owned();
    ui.click(&row);
    ui.setup().name = "Every Night".into();
    ui.settle();
    ui.click("Save");
    assert!(ui.app.dialog.is_none() && ui.sees("Every Night is ready for your scripts"), "{:?}", ui.nodes);
    assert_eq!(ui.app.given_to(&root).len(), 1);
}

#[test]
fn services_are_signed_in_to_from_the_same_page() {
    let (url, _) = crate::web::tests::pretend(crate::azure::tests::company());
    let (connect, _) = crate::deploy::tests::connect_server(|_| None);
    let mut ui = Ui { size: vec2(1280.0, 1000.0), ..Ui::empty() };
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::I);
    ui.click("Azure DevOps");
    let Some(Dialog::Adding(adding)) = &mut ui.app.dialog else { panic!("{:?}", ui.nodes) };
    (adding.address, adding.key) = (format!("{url}/x"), "right".into());
    ui.settle();
    ui.click("Continue");
    assert!(ui.app.dialog.is_none() && ui.message().starts_with("Signed in to Azure DevOps"), "{:?}", ui.nodes);
    ui.click("Posit Connect");
    let deploy = ui.app.deploy.as_mut().unwrap();
    (deploy.address, deploy.key) = (connect.clone(), "right".into());
    ui.settle();
    ui.click("Continue");
    assert!(ui.app.dialog.is_none() && ui.app.deploy.is_none(), "{:?}", ui.nodes);
    assert_eq!(ui.message(), "Signed in to Posit Connect as ana");
    assert!(ui.sees("Integrations"));
    let keys = crate::integrations::keys(&ui.app.settings);
    assert_eq!(keys, ["right", "right"], "agents must not see these either");
    crate::web::forget_key(crate::web::CONNECT, &connect);
}

#[test]
fn smoke_integrations_at_every_size() {
    use crate::integrations::Kind;
    let mut ui = Ui::new();
    let root = ui.app.local_root().unwrap();
    let ctx = ui.ctx.clone();
    for size in [vec2(1280.0, 800.0), vec2(720.0, 460.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0), vec2(60.0, 60.0)] {
        ui.size = size;
        ui.app.settings.integrations.clear();
        ui.app.show_integrations();
        ui.settle();
        ui.app.settings.integrations = (0..40).map(|i| crate::integrations::Integration {
            id: format!("nothing-{i}"),
            name: "A long name é日本 ".repeat(i % 9 + 1),
            variables: (0..i).map(|n| format!("VARIABLE_{n}")).collect(),
            everywhere: i % 3 == 0,
            projects: (0..i % 4).map(|n| format!("{n}")).chain((i % 2 == 0).then(|| root.clone())).collect(),
            provider: (i % 5 == 0).then(Default::default),
            ..Default::default()
        }).collect();
        ui.app.show_integrations();
        ui.settle();
        for i in [0, 1, 5] {
            ui.app.edit_integration(&format!("nothing-{i}"));
            ui.settle();
            ui.setup().removing = true;
            ui.settle();
        }
        for kind in Kind::ALL {
            ui.app.add_integration();
            ui.settle();
            ui.setup().choose(kind);
            ui.settle();
            let setup = ui.setup();
            setup.name = "Name ".repeat(60);
            setup.renamed();
            for _ in 0..12 {
                setup.add_row();
            }
            setup.rows[0].value = "line\n".repeat(30);
            (setup.trouble, setup.page, setup.busy) = (Some("Wrong. ".repeat(60)), Some("https://example.org".into()), true);
            ui.settle();
            ui.setup().provider.by_hand = true;
            ui.settle();
            ui.setup().provider.alone = true;
            ui.settle();
        }
        ui.app.dialog = None;
        ctx.set_theme(egui::Theme::Dark);
        ui.settle();
        ctx.set_theme(egui::Theme::Light);
    }
}

// ---- Code help

const COUNTED: &str = "def higher_than_usual(weeks, usual):\n    unused = 1\n    return oops\n\nhigher_than_usual(weeks, 3)\n";

impl Ui {
    /// A Python file with a language server that knows a few things.
    fn with_help(text: &str) -> Self {
        let mut ui = Self::new();
        ui.write("count.py", text);
        ui.open("count.py");
        let folder = ui.dir.0.to_string_lossy().into_owned();
        ui.app.pretend_help(&ui.ctx.clone(), Language::Python, &folder);
        ui.settle();
        ui
    }

    /// The names on offer, as they are listed.
    fn offered(&self) -> Vec<&str> {
        self.app.help.names.iter().flat_map(|n| n.fits.iter().map(|i| n.all[*i].label.as_str())).collect()
    }

    /// Let the pointer rest on a letter.
    fn rest_on(&mut self, at: usize) {
        self.go(at);
        let place = self.spot(at);
        self.frame(vec![Event::PointerMoved(place)]);
        for _ in 0..40 {
            self.frame(vec![]);
        }
        self.settle();
    }

    /// Where a letter is on the screen, taken from the text box's own cursor.
    fn spot(&mut self, at: usize) -> egui::Pos2 {
        let doc = self.app.active_doc().unwrap();
        let (line, col) = crate::editing::line_col(&doc.text, at);
        let id = editor::id(doc);
        let text = self.ctx.read_response(id).expect("the page is on screen").rect;
        let (width, height) = self.ctx.fonts_mut(|f| (f.glyph_width(&theme::code(14.0), '0'), (14.0f32 * 1.55).round()));
        pos2(text.left() + (col as f32 + 0.5) * width, text.top() + (line as f32 + 0.5) * height)
    }
}

#[test]
fn names_are_offered_while_typing() {
    let mut ui = Ui::with_help("\n");
    ui.go(0);
    ui.typing("co");
    assert_eq!(ui.offered(), ["continue", "count", "Counter", "most_common"]);
    assert!(ui.sees("count") && ui.sees("Counter"));
    ui.press(Modifiers::NONE, Key::ArrowDown);
    ui.press(Modifiers::NONE, Key::ArrowDown);
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.text(), "Counter\n", "Enter takes the name instead of starting a line");
    assert!(ui.offered().is_empty());

    // Typing goes on right away, and Undo takes the name back.
    ui.typing(" + 1");
    assert_eq!(ui.text(), "Counter + 1\n");
    assert!(ui.offered().is_empty(), "numbers need no help");
    ui.typing(" + we");
    assert_eq!(ui.offered(), ["weeks"]);
    ui.click("weeks");
    assert_eq!(ui.text(), "Counter + 1 + weeks\n");

    // Escape closes the list, and then the keys mean what they always do.
    ui.typing(".co");
    assert!(!ui.offered().is_empty());
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.offered().is_empty());
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.text(), "Counter + 1 + weeks.co\n\n");

    // A word that is complete does not hold up Enter.
    ui.typing("count");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.text().ends_with("count\n\n"), "{:?}", ui.text());

    // Comments and strings are left alone.
    for quiet in ["# co", "\"co"] {
        ui.typing(quiet);
        assert!(ui.offered().is_empty(), "{quiet}");
        ui.press(Modifiers::NONE, Key::Enter);
    }
    ui.typing("co");
    ui.press(Modifiers::NONE, Key::ArrowLeft);
    assert!(ui.offered().is_empty(), "the cursor went somewhere else");
}

#[test]
fn without_a_server_the_words_of_the_file_are_offered() {
    let mut ui = Ui::new();
    ui.write("words.py", "visits_by_week = 1\nvi\n");
    ui.open("words.py");
    assert!(ui.sees("Set Up Code Help…"));
    ui.go(21);
    ui.ctrl(Key::Space);
    assert_eq!(ui.offered(), ["visits_by_week"]);
    ui.press(Modifiers::NONE, Key::Tab);
    assert_eq!(ui.text(), "visits_by_week = 1\nvisits_by_week\n");
    ui.press(Modifiers::NONE, Key::F12);
    assert!(ui.message().starts_with("Set up code help for Python first"), "{}", ui.message());
}

#[test]
fn mistakes_are_marked_listed_and_visited() {
    let mut ui = Ui::with_help(COUNTED);
    // They come without being asked for, so nothing else waits for them.
    ui.wait_for(|ui| ui.sees("2 Problems"));
    ui.go(0);
    ui.press(Modifiers::NONE, Key::F8);
    assert_eq!(ui.cursor().start, COUNTED.find("unused").unwrap());
    assert!(ui.sees("local variable 'unused' is assigned to but never used"));
    ui.press(Modifiers::NONE, Key::F8);
    assert!(ui.sees("undefined name 'oops'"));
    ui.press(Modifiers::NONE, Key::F8);
    assert_eq!(ui.cursor().start, COUNTED.find("unused").unwrap(), "around again");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(!ui.sees("local variable 'unused' is assigned to but never used"));

    ui.click("2 Problems");
    ui.click("Line 3: undefined name 'oops'");
    assert_eq!(ui.cursor().start, COUNTED.find("oops").unwrap());
    assert!(!ui.sees("Line 3: undefined name 'oops'"), "the list has done its work");

    // They follow the text, and go away once they are solved.
    ui.go(0);
    ui.press(Modifiers::NONE, Key::Enter);
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::M);
    assert!(ui.sees("Line 4: undefined name 'oops'"));
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::M);
    ui.app.active_doc().unwrap().text = "fine = 1\n".into();
    ui.app.active_doc().unwrap().touch();
    ui.settle();
    assert!(!ui.sees("2 Problems") && !ui.sees("1 Problem"));
}

#[test]
fn a_name_is_explained_under_the_pointer_or_with_a_key() {
    let mut ui = Ui::with_help(COUNTED);
    let at = COUNTED.rfind("usual").unwrap();
    ui.rest_on(at);
    let words = "Return the number of visits for each clinic and week.";
    assert!(ui.sees(words) && ui.sees("higher_than_usual(visits)"));
    ui.frame(vec![Event::PointerMoved(pos2(700.0, 790.0))]);
    ui.settle();
    assert!(!ui.sees(words));

    ui.go(COUNTED.find("oops").unwrap() + 1);
    ui.press(Modifiers::NONE, Key::F1);
    assert!(ui.sees(words) && ui.sees("undefined name 'oops'"), "what is wrong and what it is");
    ui.typing("x");
    assert!(!ui.sees(words), "typing makes room");
}

#[test]
fn the_parameters_of_a_call_are_shown_while_typing() {
    let mut ui = Ui::with_help("\n");
    ui.go(0);
    ui.typing("f(");
    let current = |ui: &Ui| ui.app.help.signature.as_ref().map(|(_, s)| s.label[s.current.clone().unwrap()].to_owned());
    assert_eq!(current(&ui).as_deref(), Some("weeks"));
    ui.typing("1, ");
    assert_eq!(current(&ui).as_deref(), Some("usual"));
    ui.press(Modifiers::NONE, Key::Escape);
    assert_eq!(current(&ui), None);
}

#[test]
fn a_name_leads_to_its_definition_and_back() {
    let mut ui = Ui::with_help(COUNTED);
    let used = COUNTED.rfind("higher").unwrap() + 3;
    ui.go(used);
    ui.press(Modifiers::NONE, Key::F12);
    assert_eq!(ui.cursor(), 4..4);
    ui.keys_of(Command::GoBack);
    assert_eq!(ui.cursor(), used..used);

    // The same with the mouse.
    let place = ui.spot(used);
    let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
    let button = |pressed| Event::PointerButton { pos: place, button: PointerButton::Primary, pressed, modifiers: ctrl };
    let held = |app: &mut Ui, events: Vec<Event>| {
        let mut all = vec![Event::ModifiersChanged(ctrl)];
        all.extend(events);
        app.frame(all);
    };
    held(&mut ui, vec![Event::PointerMoved(place)]);
    held(&mut ui, vec![button(true)]);
    held(&mut ui, vec![button(false)]);
    ui.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    ui.settle();
    assert_eq!(ui.cursor(), 4..4);
}

#[test]
fn uses_are_listed_and_renamed_in_one_step() {
    let mut ui = Ui::with_help(COUNTED);
    ui.go(5);
    ui.press(Modifiers::SHIFT, Key::F12);
    assert!(ui.app.search.shown);
    assert_eq!(found(&ui), ["count.py:1 def higher_than_usual(weeks, usual):", "count.py:5 higher_than_usual(weeks, 3)"]);
    assert!(ui.sees("2 uses of this name in 1 file"));
    ui.press(Modifiers::NONE, Key::Escape);

    ui.go(5);
    ui.press(Modifiers::NONE, Key::F2);
    assert!(ui.sees("Rename higher_than_usual"));
    ui.typing("above");
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.app.dialog.is_none());
    assert_eq!(ui.text(), COUNTED.replace("higher_than_usual", "above"));
    ui.ctrl(Key::Z);
    assert_eq!(ui.text(), COUNTED);
}

#[test]
fn tidying_up_keeps_the_place() {
    let mut ui = Ui::with_help("a = 1   \nb = 2\t\n");
    ui.go(10);
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::T);
    assert_eq!(ui.text(), "a = 1\nb = 2\n");
    assert_eq!(ui.cursor(), 7..7);
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::T);
    assert_eq!(ui.message(), "It is tidy already");
}

#[test]
fn code_help_is_set_up_after_a_click_and_can_be_turned_off() {
    let mut ui = Ui::new();
    ui.app.help.home = Some(ui.dir.0.join("Helpers"));
    // A Python without a server, as far as its files can tell.
    let program = if cfg!(windows) { "Python/python.exe" } else { "Python/bin/python3" };
    let header = if cfg!(windows) { "Python/include/patchlevel.h" } else { "Python/include/python3.14/patchlevel.h" };
    ui.make(program, "not a program");
    ui.make(header, "#define PY_VERSION \"3.14.11\"\n");
    ui.write("count.py", COUNTED);
    ui.open("count.py");
    let folder = ui.dir.0.to_string_lossy().into_owned();
    ui.app.settings.use_program(Language::Python, &folder, &ui.at(program));
    ui.settle();
    ui.click("Set Up Code Help…");
    assert!(ui.sees("Set up code help for Python?"));
    assert!(ui.nodes.iter().any(|(l, _)| l.contains("-m pip install") && l.contains("Python 3.14") && l.contains("python-lsp-server")), "the command is there to read");
    ui.click("Install");
    assert!(ui.sees("Set up code help for Python?") && matches!(&ui.app.dialog, Some(Dialog::CodeHelp { trouble: Some(_), .. })), "it cannot work with this one, and says so");
    ui.click("Cancel");

    ui.app.run(&ui.ctx.clone(), Command::ToggleHelp);
    ui.settle();
    assert!(!ui.sees("Set Up Code Help…"));
}

/// A page of Rust with a small server beside it.
fn with_rust_help(text: &str) -> Ui {
    let mut ui = Ui::new();
    ui.write("Cargo.toml", "[package]\nname = \"clinic-totals\"\n");
    ui.write("lib.rs", text);
    ui.open("lib.rs");
    let folder = ui.dir.0.to_string_lossy().into_owned();
    ui.app.pretend_help(&ui.ctx.clone(), Tongue::Rust, &folder);
    ui.settle();
    ui
}

#[test]
fn help_for_rust_waits_until_the_user_trusts_the_project() {
    let mut ui = Ui::new();
    ui.write("Cargo.toml", "[package]\nname = \"clinic-totals\"\n");
    ui.write("lib.rs", "fn totals() {}\n");
    // A Rust that is only there by name, so that nothing runs.
    let end = std::env::consts::EXE_SUFFIX;
    let (cargo, rustup) = (format!("Rust/cargo{end}"), format!("Rust/rustup{end}"));
    ui.make(&cargo, "not a program");
    ui.app.help.cargo = Some(PathBuf::from(ui.at(&cargo)));
    ui.open("lib.rs");
    assert!(!ui.app.help.is_running(), "nothing starts by itself");
    ui.click("Set Up Code Help…");
    assert!(ui.sees("Start code help for Rust?") && ui.sees_part("only for a project that you trust"));
    ui.click("Cancel");
    assert!(ui.app.settings.analyzed.is_empty() && !ui.app.help.is_running());

    // With the user's word it looks for the helper, which is not a part of this Rust.
    ui.click("Set Up Code Help…");
    ui.click("Start");
    ui.settle();
    assert_eq!(ui.app.settings.analyzed, [ui.dir.0.to_string_lossy().into_owned()]);
    assert!(ui.sees("Set up code help for Rust?") && ui.sees_part("did not come from rustup"));
    ui.click("Install");
    assert!(ui.app.help.installing.is_none(), "there is nothing to install it with");
    ui.click("Cancel");

    ui.make(&rustup, "not a program");
    ui.click("Set Up Code Help…");
    assert!(!ui.sees("Start code help for Rust?"), "it asks only once");
    assert!(ui.sees_part("component add rust-analyzer rust-src") && !ui.sees_part("did not come from rustup"));
    ui.click("Install");
    ui.settle();
    assert!(matches!(&ui.app.dialog, Some(Dialog::CodeHelp { trouble: Some(_), .. })), "this is no rustup, and it says so");
    ui.click("Cancel");

    // Another project needs a yes of its own.
    let other = ui.dir.0.join("Other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("main.rs"), "fn main() {}\n").unwrap();
    ui.app.open_folder(&ui.ctx.clone(), other.to_string_lossy().into_owned());
    ui.settle();
    ui.app.open(&ui.ctx.clone(), other.join("main.rs").to_string_lossy().into_owned());
    ui.settle();
    ui.click("Set Up Code Help…");
    assert!(ui.sees("Start code help for Rust?"));
}

#[test]
fn without_rust_the_sheet_leads_to_it() {
    let mut ui = with_rust_help("fn totals() {}\n");
    ui.app.help.step = Step::GetRust;
    ui.app.dialog = Some(Dialog::CodeHelp { language: Tongue::Rust, trouble: None });
    ui.settle();
    assert!(ui.sees("Rust is not on this computer") && ui.sees("Get Rust"), "{:?}", ui.nodes);
}

#[test]
fn rust_is_checked_when_it_is_saved() {
    let mut ui = with_rust_help("fn totals() {\n    oops();\n}\n");
    // A file that was just opened is as good as saved.
    ui.wait_for(|ui| ui.app.marks_of(ui.app.active).len() == 1);
    ui.go(0);
    ui.typing("// Counts");
    ui.press(Modifiers::NONE, Key::Enter);
    let mark = ui.app.marks_of(ui.app.active)[0].clone();
    assert_eq!((mark.line, mark.cols), (2, 4..8), "it moves with the text, although the compiler has not seen that yet");
    ui.go(0);
    ui.typing("fn more() { oops() }");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.app.marks_of(ui.app.active).len(), 1, "a new mistake shows after saving");
    ui.app.run(&ui.ctx.clone(), Command::Save);
    // The small server only looks for the first one.
    ui.wait_for(|ui| ui.app.marks_of(ui.app.active).first().is_some_and(|m| m.line == 0));
}

#[test]
fn rust_names_are_offered_after_a_dot_and_two_colons() {
    let mut ui = with_rust_help("fn totals() {\n    \n}\n");
    ui.go(18);
    ui.typing("weeks.");
    assert!(ui.app.help.names.is_some());
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing(" let all:");
    assert!(ui.app.help.names.is_none(), "one colon says what kind of thing it is");
    ui.typing(" Vec:");
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing(":");
    assert!(ui.app.help.names.is_some());
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing(" // co");
    assert!(ui.app.help.names.is_none(), "comments are left alone");
}

#[test]
fn the_line_below_a_rust_page_says_how_far_it_is() {
    let mut ui = with_rust_help("fn totals() {}\n");
    ui.go(4);
    ui.app.pretend_state(true, None);
    ui.app.run(&ui.ctx.clone(), Command::Definition);
    // It is busy for as long as it reads, so waiting for it would never end here.
    ui.frame(vec![]);
    ui.frame(vec![]);
    assert!(ui.sees("Reading the project…"));
    assert_eq!(ui.message(), "Code help is still reading the project");
    ui.app.pretend_state(true, Some("Failed to load workspaces."));
    ui.settle();
    assert!(ui.sees("Code Help Can't Read This Project") && !ui.sees("Reading the project…"));
    ui.app.pretend_state(false, None);
    ui.settle();
    assert!(!ui.sees("Code Help Can't Read This Project") && !ui.sees("Reading the project…"));
    // An explanation begins with what the thing looks like.
    ui.press(Modifiers::NONE, Key::F1);
    let about = ui.app.help.card.as_ref().map(|c| c.about.clone()).unwrap_or_default();
    assert_eq!(about[..2], [Piece::Code("fn totals(visits)".into()), Piece::Words("In clinic_totals".into())]);
}

/// The whole way with a real language: the sheet, the installation, the server and its answers.
fn with_a_real_server(language: Language, name: &str, text: &str, places: [&str; 2]) {
    let kept = std::env::current_dir().unwrap().join("target").join("servers");
    let mut ui = Ui::new();
    ui.app.help.home = Some(kept.join("home"));
    ui.app.settings.keep_in(&kept);
    let program = crate::session::find(language, "").into_iter().next().expect("it is installed");
    let folder = ui.dir.0.to_string_lossy().into_owned();
    ui.app.settings.use_program(language, &folder, &program);
    ui.write(name, text);
    ui.open(name);
    if ui.sees("Set Up Code Help…") {
        ui.click("Set Up Code Help…");
        ui.app.install_help(&ui.ctx.clone(), language.into());
        let start = Instant::now();
        while ui.app.help.installing.is_some() {
            assert!(start.elapsed() < Duration::from_secs(400), "the installation takes too long");
            std::thread::sleep(Duration::from_millis(100));
            ui.frame(vec![]);
        }
        println!("installed after {:?}: {}", start.elapsed(), ui.message());
        ui.app.dialog = None;
    }
    let until = |ui: &mut Ui, what: &str, done: &dyn Fn(&Ui) -> bool| {
        let start = Instant::now();
        while !done(ui) {
            assert!(start.elapsed() < Duration::from_secs(60), "{what}: {}", ui.message());
            std::thread::sleep(Duration::from_millis(10));
            ui.frame(vec![]);
        }
        println!("{what} after {:?}", start.elapsed());
    };
    until(&mut ui, "problems", &|ui| !ui.app.marks_of(ui.app.active).is_empty());
    println!("{:?}", ui.app.marks_of(ui.app.active).iter().map(|m| (m.line + 1, m.weight, m.text.as_str())).collect::<Vec<_>>());
    // The last line is there to be completed.
    let end = text.trim_end().chars().count();
    ui.go(end);
    ui.typing("e");
    until(&mut ui, "names", &|ui| ui.offered().contains(&"weeks"));
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.text().trim_end().ends_with("weeks"), "{:?}", ui.text());
    let used = ui.text().rfind(places[0]).unwrap() + 1;
    let used = ui.text()[..used].chars().count();
    ui.go(used);
    ui.press(Modifiers::NONE, Key::F1);
    until(&mut ui, "explanation", &|ui| ui.app.help.card.as_ref().is_some_and(|c| !c.about.is_empty()));
    println!("{:?}", ui.app.help.card.as_ref().unwrap().about);
    ui.press(Modifiers::NONE, Key::F12);
    let defined = ui.text()[..ui.text().find(places[0]).unwrap()].chars().count();
    until(&mut ui, "definition", &|ui| ui.app.docs[0].cursor.start == defined);
    ui.press(Modifiers::SHIFT, Key::F12);
    until(&mut ui, "uses", &|ui| ui.app.search.shown);
    assert_eq!(found(&ui).len(), 2, "{:?}", found(&ui));
    ui.press(Modifiers::NONE, Key::Escape);
    ui.go(defined + 1);
    ui.press(Modifiers::NONE, Key::F2);
    ui.typing(places[1]);
    ui.press(Modifiers::NONE, Key::Enter);
    until(&mut ui, "renaming", &|ui| ui.app.dialog.is_none());
    assert_eq!(ui.text().matches(places[1]).count(), 2);
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::T);
    until(&mut ui, "tidying", &|ui| ui.message() == "Tidied up");
    println!("{}", ui.text());
}

#[test]
#[ignore = "installs python-lsp-server into target/servers and starts Python"]
fn real_python_help_from_the_sheet_to_the_answers() {
    with_a_real_server(Language::Python, "tried.py", "import os\nweeks = [1, 2]\ndef unusual(a,  b):\n    \"\"\"Whether é is higher.\"\"\"\n    return sum(a) > b\nprint(unusual(weeks, 3))\nwe\n", ["unusual", "above"]);
}

#[test]
#[ignore = "installs languageserver into target/servers and starts R"]
fn real_r_help_from_the_sheet_to_the_answers() {
    with_a_real_server(Language::R, "tried.R", "weeks <- c(1, 2)\n# Whether é is higher.\nunusual <- function(a,b) {\n  sum(a)>b\n}\nprint(unusual(weeks, 3))\nx = 1; T\nwe\n", ["unusual", "above"]);
}

#[test]
#[ignore = "builds a small project in target/servers with the installed Rust and rust-analyzer"]
fn real_rust_help_from_the_sheet_to_the_answers() {
    let root = std::env::current_dir().unwrap().join("target/servers/tried-in-the-window");
    for (name, text) in crate::starter::plain("tried-in-the-window") {
        fs::create_dir_all(root.join(&name).parent().unwrap()).unwrap();
        fs::write(root.join(&name), text).unwrap();
    }
    let page = root.join("src/lib.rs").to_string_lossy().into_owned();
    let before = fs::read_to_string(&page).unwrap().replace("\r\n", "\n");
    let mut ui = Ui::empty();
    ui.app.open_folder(&ui.ctx.clone(), root.to_string_lossy().into_owned());
    ui.settle();
    ui.app.open(&ui.ctx.clone(), page.clone());
    ui.settle();
    ui.click("Set Up Code Help…");
    assert!(ui.sees("Start code help for Rust?"));
    let until = |ui: &mut Ui, what: &str, done: &dyn Fn(&Ui) -> bool| {
        let start = Instant::now();
        while !done(ui) {
            assert!(start.elapsed() < Duration::from_secs(60), "{what}: {}, {:?}", ui.message(), ui.app.marks_of(ui.app.active));
            std::thread::sleep(Duration::from_millis(10));
            ui.frame(vec![]);
        }
        println!("{what} after {:?}", start.elapsed());
    };
    // Waiting for quiet would take as long as the first reading.
    let place = ui.nodes.iter().rfind(|(l, _)| l == "Start").unwrap().1.center();
    let button = |pressed| Event::PointerButton { pos: place, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for event in [Event::PointerMoved(place), button(true), button(false)] {
        ui.frame(vec![event]);
    }
    until(&mut ui, "a word about reading", &|ui| ui.sees("Reading the project…"));
    until(&mut ui, "the end of reading", &|ui| !ui.app.help_is_busy());
    assert!(ui.app.dialog.is_none() && !ui.sees("Reading the project…"), "{:?}", ui.app.standing());

    // A file that Chevron has made is tidy.
    ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::T);
    until(&mut ui, "tidying", &|ui| !ui.message().is_empty());
    assert_eq!(ui.message(), "It is tidy already");
    assert_eq!(ui.text(), before);

    // Names while typing, also after two colons.
    ui.go(before.chars().count());
    ui.typing("\nfn tried(all: &[Visits]) -> String {");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.typing("let sums = tot");
    until(&mut ui, "names", &|ui| ui.offered().contains(&"totals"));
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing("als(all); sums.");
    until(&mut ui, "names after a dot", &|ui| ui.offered().contains(&"len"));
    ui.press(Modifiers::NONE, Key::Escape);
    ui.typing("len()");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.typing("}");

    // The compiler looks when the file is saved.
    ui.app.run(&ui.ctx.clone(), Command::Save);
    until(&mut ui, "a mistake from the compiler", &|ui| ui.app.marks_of(ui.app.active).iter().any(|m| m.source == "rustc" && m.text.contains("mismatched types")));
    let line = |ui: &Ui| ui.app.marks_of(ui.app.active).iter().find(|m| m.text.contains("mismatched types")).map(|m| m.line);
    let at = line(&ui).unwrap();
    ui.go(0);
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(line(&ui), Some(at + 1), "it moves with the text");

    // Explained, found, and renamed in the other files as well.
    let used = ui.text()[..ui.text().find("= totals(").unwrap()].chars().count() + 3;
    ui.go(used);
    ui.rest();
    ui.press(Modifiers::NONE, Key::F1);
    until(&mut ui, "explanation", &|ui| ui.app.help.card.as_ref().is_some_and(|c| !c.about.is_empty()));
    let about = &ui.app.help.card.as_ref().unwrap().about;
    assert!(matches!(&about[0], Piece::Code(c) if c.starts_with("pub fn totals(")), "{about:?}");
    let defined = ui.text()[..ui.text().find("fn totals(").unwrap()].chars().count() + 3;
    ui.press(Modifiers::NONE, Key::F12);
    until(&mut ui, "definition", &|ui| ui.app.docs[0].cursor.start == defined);
    ui.press(Modifiers::SHIFT, Key::F12);
    until(&mut ui, "uses", &|ui| ui.app.search.shown);
    assert!(found(&ui).len() > 3, "{:?}", found(&ui));
    ui.press(Modifiers::NONE, Key::Escape);
    ui.go(defined + 1);
    ui.press(Modifiers::NONE, Key::F2);
    ui.typing("sums_of");
    ui.press(Modifiers::NONE, Key::Enter);
    until(&mut ui, "renaming", &|ui| ui.app.dialog.is_none() && ui.app.docs[0].text.contains("fn sums_of("));
    until(&mut ui, "the other files", &|_| fs::read_to_string(root.join("src/main.rs")).unwrap().contains("sums_of"));
}

#[test]
fn smoke_code_help_at_every_size() {
    let mut ui = Ui::with_help(COUNTED);
    for size in [vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(1400.0, 900.0)] {
        ui.size = size;
        ui.go(COUNTED.len());
        ui.typing("co");
        ui.press(Modifiers::NONE, Key::Escape);
        ui.typing("(");
        ui.rest_on(6);
        ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::M);
        ui.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::M);
        ui.go(6);
        ui.press(Modifiers::NONE, Key::F2);
        ui.press(Modifiers::NONE, Key::Escape);
        ui.app.dialog = Some(Dialog::CodeHelp { language: Language::R.into(), trouble: Some("It is not there".into()) });
        ui.settle();
        ui.app.dialog = None;
    }
}

// ---- Variables and tables

/// The rows of the table on show, the way a screen reader hears them.
fn rows_on_show(ui: &Ui) -> Vec<String> {
    let table = ui.app.tables.iter().find(|t| Some(t.id) == ui.app.table).expect("a table is on show");
    (0..table.head.as_ref().map_or(0, |h| h.rows)).map_while(|i| table.row(i)).map(|r| r.iter().map(|c| c.as_deref().unwrap_or("NA")).collect::<Vec<_>>().join(" ")).collect()
}

#[test]
fn variables_are_listed_and_open_as_tables() {
    let mut ui = Ui::new();
    ui.app.results.shown = true;
    ui.echo(Language::R, "a.R", "one\ntwo\n");
    ui.ctrl(Key::Enter);
    ui.finish();
    ui.wait_for(|ui| ui.sees("Variable sample"));
    ui.click("Variable sample");
    ui.wait_for(|ui| ui.app.tables[0].head.is_some());
    assert_eq!(ui.app.tables[0].title(), "sample");
    assert!(!ui.app.page_shown());
    assert_eq!(rows_on_show(&ui)[..2], ["Toyota Corolla 33.9 1.835 4", "Fiat 128 32.4 2.2 4"]);
    assert!(ui.sees("Row 1: Toyota Corolla, 33.9, 1.835, 4"));
    // Sorting goes up, down and back.
    for first in ["Camaro Z28", "Toyota Corolla", "Toyota Corolla"] {
        ui.click("Sort by mpg");
        ui.wait_for(|ui| !ui.app.tables[0].is_behind());
        let row = &rows_on_show(&ui)[0];
        assert!(row.starts_with(first) || first == "Camaro Z28" && row.contains(" 10.4 "), "{row}");
    }
    // Typing picks rows.
    ui.typing("merc");
    ui.wait_for(|ui| !ui.app.tables[0].is_behind());
    assert_eq!(rows_on_show(&ui).len(), 7, "{:?}", ui.app.tables[0].order);
    ui.press(Modifiers::NONE, Key::Escape);
    ui.wait_for(|ui| !ui.app.tables[0].is_behind());
    assert_eq!(rows_on_show(&ui).len(), 32);
    // The page is one tab away, and running code from there brings the table up to date.
    ui.click("a.R");
    assert!(ui.app.page_shown() && ui.sees("sample"));
    ui.ctrl(Key::Enter);
    ui.finish();
    ui.click("sample");
    ui.wait_for(|ui| !ui.app.tables[0].is_behind());
    // A session that starts afresh has no table any more.
    ui.app.session(Language::R).unwrap().restart();
    ui.settle();
    assert!(ui.app.tables[0].trouble.as_ref().unwrap().contains("started afresh"));
    ui.click("Close sample");
    assert!(ui.app.tables.is_empty() && ui.app.page_shown());
}

#[test]
fn variables_can_be_hidden_and_go_when_the_folder_closes() {
    let mut ui = Ui::new();
    ui.app.results.shown = true;
    ui.echo(Language::Python, "a.py", "one\n");
    ui.ctrl(Key::Enter);
    ui.finish();
    ui.wait_for(|ui| ui.sees("Variable sample"));
    ui.click("Variables");
    assert!(!ui.sees("Variable sample") && !ui.app.settings.show_variables);
    ui.click("Variables");
    ui.click("Variable sample");
    ui.wait_for(|ui| ui.app.tables[0].head.is_some());
    ui.app.run(&ui.ctx.clone(), Command::CloseFolder);
    ui.settle();
    assert!(ui.app.tables.is_empty() && ui.app.table.is_none());
}

#[test]
fn files_with_values_open_as_tables() {
    let mut ui = Ui::new();
    let lines: String = (1..=5000).map(|i| format!("{i},{},\"ward {}\"\n", (i * 7919) % 5000, i % 3)).collect();
    ui.write("visits.csv", &format!("id,score,ward\n{lines}"));
    ui.open("visits.csv");
    ui.wait_for(|ui| ui.app.tables.first().is_some_and(|t| t.head.is_some()));
    assert!(ui.app.docs.is_empty() && ui.sees("Table visits.csv"));
    // The keyboard goes everywhere, and what comes into view is fetched.
    ui.press(Modifiers::COMMAND, Key::End);
    ui.wait_for(|ui| ui.app.tables[0].row(4999).is_some());
    assert!(ui.sees("Row 5,000: 5000, 0, ward 2") || ui.sees("Row 5000: 5000, 0, ward 2"));
    assert_eq!(ui.app.tables[0].picked, Some((4999, 2)));
    ui.press(Modifiers::NONE, Key::ArrowUp);
    ui.frame(vec![Event::Copy]);
    assert_eq!(ui.copied, "ward 1");
    ui.click("Sort by score");
    ui.wait_for(|ui| !ui.app.tables[0].is_behind());
    assert_eq!(rows_on_show(&ui)[0], "5000 0 ward 2");
    // Other programs may change it.
    ui.write("visits.csv", "id,score\n1,2\n");
    ui.frame(vec![Event::WindowFocused(true)]);
    ui.wait_for(|ui| ui.app.tables[0].head.as_ref().is_some_and(|h| h.all == 1));
    // It is still a text file for whoever wants that.
    ui.click("Open as Text");
    ui.wait_for(|ui| !ui.app.docs.is_empty());
    assert!(ui.app.page_shown());
    assert_eq!(ui.text(), "id,score\n1,2\n");
    ui.keys_of(Command::NextTab);
    assert!(ui.app.table.is_some(), "tables are among the tabs");
    ui.press(Modifiers::COMMAND, Key::W);
    assert!(ui.app.tables.is_empty() && ui.app.page_shown());
    // Text that is open stays text.
    ui.app.open(&ui.ctx.clone(), ui.at("visits.csv"));
    ui.settle();
    assert!(ui.app.tables.is_empty());
}

#[test]
fn odd_tables_do_no_harm() {
    let mut ui = Ui::new();
    let wide: String = (0..400).map(|i| format!("column {i}")).collect::<Vec<_>>().join(",");
    for (name, text, says) in [("empty.csv", "", None), ("one.csv", "a\n", None), ("wide.tsv", &*wide.replace(',', "\t"), None), ("gone.csv", "x\n1\n", Some("gone"))] {
        ui.write(name, text);
        if says.is_some() {
            std::fs::remove_file(ui.dir.0.join(name)).unwrap();
        }
        let path = ui.at(name);
        ui.app.open_table(&ui.ctx.clone(), path);
        ui.wait_for(|ui| ui.app.table.is_some_and(|id| ui.app.tables.iter().any(|t| t.id == id && !t.is_behind() || t.id == id && t.trouble.is_some())));
        let table = ui.app.table().unwrap();
        assert_eq!(table.trouble.is_some(), says.is_some(), "{name}");
        for key in [Key::ArrowDown, Key::End, Key::PageDown, Key::Home, Key::ArrowUp] {
            ui.press(Modifiers::NONE, key);
            ui.press(Modifiers::COMMAND, key);
        }
        for size in [egui::vec2(300.0, 200.0), egui::vec2(1200.0, 800.0)] {
            ui.size = size;
            ui.settle();
        }
    }
    assert_eq!(ui.app.tables[2].head.as_ref().map(|h| (h.columns, h.names.len())), Some((400, 300)));
}

#[test]
fn a_picture_opens_large() {
    let mut ui = Ui::new();
    std::fs::write(ui.dir.0.join("plot.PNG"), include_bytes!("../assets/run/samples/plot.png")).unwrap();
    ui.write("broken.png", "no picture");
    ui.app.open(&ui.ctx.clone(), ui.at("plot.PNG"));
    ui.wait_for(|ui| ui.app.results.enlarged.is_some());
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.results.enlarged.is_none() && ui.app.docs.is_empty());
    ui.app.open(&ui.ctx.clone(), ui.at("broken.png"));
    ui.wait_for(|ui| ui.app.notice.is_some());
    assert!(ui.message().contains("not a picture"));
}

// ---- Reports and notebooks

const REPORT: &str = "---\ntitle: Flu\n---\n\n# Flu\n\n```{r}\na <- 1\nb <- 2\n```\n\nText with x <- 0.\n\n```{r, eval=FALSE}\nslow()\n```\n\n```{r}\nc <- f(a,\n  b)\n```\n";

/// What reached the session, without what it says about it.
fn code_of(ui: &Ui) -> Vec<String> {
    ui.printed().iter().map(|p| p.replace("part <", "").trim_end().trim_end_matches('>').replace("\\n", "\n").trim_start_matches('\n').to_owned()).collect()
}

// ---- Terminals

#[test]
fn a_terminal_gets_the_keys_and_shows_what_is_printed() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.press(CTRL_SHIFT, Key::Backtick);
    assert_eq!(ui.app.terminals.len(), 1);
    assert_eq!(ui.app.terminals[0].start.folder.as_deref(), Some(&*ui.dir.0.to_string_lossy()), "it starts in the project");
    let name = ui.app.terminals[0].name().to_owned();
    assert!(ui.sees(&name));
    ui.typing("ls");
    ui.press(Modifiers::NONE, Key::Enter);
    // Chevron leaves these to the shell.
    let held = if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND | Modifiers::CTRL };
    for key in [Key::K, Key::R, Key::W, Key::L] {
        ui.press(held, key);
    }
    ui.press(Modifiers::NONE, Key::Tab);
    ui.press(Modifiers::NONE, Key::Escape);
    ui.press(Modifiers::NONE, Key::ArrowUp);
    assert_eq!(ui.app.terminals[0].given(), "ls\r\x0b\x12\x17\x0c\t\x1b\x1b[A");
    assert!(ui.app.page_shown() && ui.app.dialog.is_none());
    // Ctrl+C stops, unless something is selected. On a Mac it always does, and copying is Cmd+C.
    ui.frame(vec![Event::Copy]);
    if cfg!(target_os = "macos") {
        assert_eq!(ui.app.terminals[0].given(), "");
        ui.press(Modifiers::CTRL, Key::C);
    }
    assert_eq!(ui.app.terminals[0].given(), "\x03");
    // No program in a terminal ever gets Cmd, so all of its shortcuts still work. Option types letters.
    if cfg!(target_os = "macos") {
        let option = Event::Key { key: Key::L, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::ALT };
        ui.frame(vec![option, Event::Text("@".into())]);
        assert_eq!(ui.app.terminals[0].given(), "@");
        ui.press(Modifiers::COMMAND | Modifiers::MAC_CMD, Key::P);
        assert!(ui.app.palette.is_some());
        assert_eq!(ui.app.terminals[0].given(), "");
        ui.press(Modifiers::NONE, Key::Escape);
        ui.press(CTRL_SHIFT, Key::Backtick);
    }
    ui.app.terminals[0].print("first line\r\nsecond line\r\n");
    ui.app.terminals[0].select_all();
    ui.frame(vec![Event::Copy]);
    assert_eq!(ui.copied.trim_end(), "first line\nsecond line");
    assert_eq!(ui.app.terminals[0].given(), "");
    // These still work: all commands, and hiding the terminal.
    ui.press(CTRL_SHIFT, Key::P);
    assert!(ui.app.palette.is_some());
    ui.press(Modifiers::NONE, Key::Escape);
    ui.ctrl(Key::Backtick);
    assert!(!ui.app.results.shown);
    ui.typing("x");
    assert!(ui.text().contains('x'), "the page has the keyboard again");
    ui.ctrl(Key::Backtick);
    ui.typing("y");
    assert_eq!(ui.app.terminals[0].given(), "y");
}

#[test]
fn text_in_a_terminal_can_be_selected_and_followed() {
    let mut ui = Ui::new();
    ui.press(CTRL_SHIFT, Key::Backtick);
    ui.app.terminals[0].print("Error in main.rs:2:5, see above\r\n");
    ui.settle();
    let id = ui.app.terminals[0].id;
    let area = ui.ctx.read_response(crate::terminal_view::id(id)).unwrap().rect;
    let size = ui.app.terminals[0].size;
    assert!(size.columns > 60 && size.lines >= 4, "{size:?}");
    let width = (area.width() - 10.0) / size.columns as f32;
    let at = |column: f32| pos2(area.left() + column * width, area.top() + 9.0);
    let button = |pos, pressed, modifiers| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    // Drag over the first word.
    ui.frame(vec![Event::PointerMoved(at(0.1))]);
    ui.frame(vec![button(at(0.1), true, Modifiers::NONE)]);
    ui.frame(vec![Event::PointerMoved(at(3.0))]);
    ui.frame(vec![Event::PointerMoved(at(4.9))]);
    ui.frame(vec![button(at(4.9), false, Modifiers::NONE)]);
    assert_eq!(ui.app.terminals[0].selected().as_deref(), Some("Error"));
    // Ctrl+click opens the file at its line.
    ui.app.docs.clear();
    ui.app.active = None;
    ui.settle();
    let held = Modifiers::COMMAND | Modifiers::CTRL;
    let area = ui.ctx.read_response(crate::terminal_view::id(id)).unwrap().rect;
    let pos = pos2(area.left() + 14.0 * width, area.top() + 9.0);
    ui.frame(vec![Event::PointerMoved(pos)]);
    ui.frame(vec![Event::ModifiersChanged(held)]);
    ui.frame(vec![button(pos, true, held)]);
    ui.frame(vec![button(pos, false, held)]);
    ui.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    ui.settle();
    assert_eq!(ui.app.active_doc().map(|d| d.title()).as_deref(), Some("main.rs"));
    let line = ui.app.active_doc().map(|d| crate::editing::line_col(&d.text, d.cursor.start).0);
    assert_eq!(line, Some(1));
}

#[test]
fn pasting_several_lines_needs_a_yes() {
    let mut ui = Ui::new();
    ui.press(CTRL_SHIFT, Key::Backtick);
    ui.frame(vec![Event::Paste("one".into())]);
    assert_eq!(ui.app.terminals[0].given(), "one");
    ui.frame(vec![Event::Paste("rm a\nrm b\n".into())]);
    ui.settle();
    assert_eq!(ui.app.terminals[0].given(), "");
    assert!(ui.sees("Paste 2 Lines?"));
    ui.click("Cancel");
    assert_eq!(ui.app.terminals[0].given(), "");
    ui.frame(vec![Event::Paste("rm a\nrm b\n".into())]);
    ui.settle();
    ui.click("Paste");
    assert_eq!(ui.app.terminals[0].given(), "rm a\rrm b\r");
    ui.typing("x");
    assert_eq!(ui.app.terminals[0].given(), "x");
}

#[test]
fn terminals_have_names_and_can_be_closed() {
    let mut ui = Ui::new();
    ui.ctrl(Key::Backtick);
    ui.click("Terminal");
    let name = ui.app.terminals[0].name().to_owned();
    ui.app.run(&ui.ctx.clone(), Command::NewTerminal);
    ui.settle();
    assert_eq!(ui.app.terminals.len(), 2);
    ui.typing("b");
    ui.click(&name);
    ui.typing("a");
    assert_eq!((ui.app.terminals[0].given(), ui.app.terminals[1].given()), ("a".into(), "b".into()));
    // Results and terminals share the panel.
    ui.echo(Language::R, "a.R", "one\n");
    ui.click("a.R");
    ui.ctrl(Key::Enter);
    ui.finish();
    assert!(ui.app.results.terminal.is_none() && ui.sees("R Results"));
    ui.click(&format!("{name} 2"));
    assert_eq!(ui.app.results.terminal, Some(ui.app.terminals[1].id));
    ui.click("Close Terminal");
    assert_eq!((ui.app.terminals.len(), ui.app.results.terminal), (1, Some(ui.app.terminals[0].id)));
    ui.click("Close Terminal");
    assert!(ui.app.terminals.is_empty() && ui.app.results.terminal.is_none() && ui.app.results.shown);
}

#[test]
fn programs_that_fill_the_screen_get_the_mouse() {
    let mut ui = Ui::new();
    ui.press(CTRL_SHIFT, Key::Backtick);
    let id = ui.app.terminals[0].id;
    let area = ui.ctx.read_response(crate::terminal_view::id(id)).unwrap().rect;
    let pos = area.min + vec2(2.0, 2.0);
    ui.click_at(pos);
    assert_eq!(ui.app.terminals[0].given(), "");
    ui.app.terminals[0].print("\x1b[?1049h\x1b[?1000h\x1b[?1006h╭──╮\r\n│█ │\r\n╰──╯");
    ui.click_at(pos);
    assert_eq!(ui.app.terminals[0].given(), "\x1b[<0;1;1M\x1b[<0;1;1m");
}

#[test]
fn columns_are_offered_for_tables_that_exist() {
    let mut ui = Ui::new();
    ui.echo(Language::R, "look.R", "x <- 1\n");
    ui.ctrl(Key::Enter);
    ui.finish();
    ui.wait_for(|ui| ui.sees("Variable sample"));
    ui.click("look.R");
    ui.go(7);
    ui.typing("other$");
    assert!(ui.offered().is_empty(), "nothing is known about it");
    ui.typing(" + sample$");
    assert_eq!(ui.offered()[..2], ["name", "mpg"]);
    ui.typing("w");
    assert_eq!(ui.offered(), ["wt"]);
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.text().ends_with(" + sample$wt"), "{}", ui.text());
    // With the key, too.
    ui.typing(" + sample[['");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.offered().is_empty());
    ui.ctrl(Key::Space);
    assert_eq!(ui.offered()[..2], ["name", "mpg"]);
}

#[test]
fn chunks_of_a_report_run_like_scripts() {
    let mut ui = Ui::new();
    ui.echo(Language::R, "report.qmd", REPORT);
    assert!(ui.sees("Run Chunk at Line 7") && ui.sees("Run Chunk at Line 18"));
    // Statement by statement, from one chunk into the next that runs.
    ui.go(0);
    for _ in 0..4 {
        ui.ctrl(Key::Enter);
    }
    ui.finish();
    assert_eq!(code_of(&ui), ["a <- 1", "b <- 2", "slow()", "c <- f(a,\n  b)"]);
    let lines: Vec<usize> = ui.app.sessions[0].runs.iter().map(|r| r.code.line).collect();
    assert_eq!(lines, [7, 8, 14, 18], "error messages name the right lines");
    // The whole report leaves out what its options leave out.
    ui.app.sessions[0].runs.clear();
    ui.press(CTRL_SHIFT, Key::Enter);
    ui.finish();
    assert_eq!(code_of(&ui), ["a <- 1\nb <- 2", "c <- f(a,\n  b)"]);
    // One chunk with the keyboard goes on to the next, and with the mouse it is the one that was meant.
    ui.app.sessions[0].runs.clear();
    ui.go(REPORT.chars().count() / 2 - 40);
    ui.rest();
    ui.press(Modifiers::COMMAND.plus(Modifiers::ALT), Key::Enter);
    ui.rest();
    ui.click("Run Chunk at Line 14");
    ui.finish();
    assert_eq!(code_of(&ui), ["a <- 1\nb <- 2", "slow()"]);
    assert_eq!(ui.text(), REPORT);
}

#[test]
fn scripts_with_cells_run_one_at_a_time() {
    let mut ui = Ui::new();
    ui.echo(Language::Python, "steps.py", "import a\n# %% first\nx = 1\n\n# %% second\ny = 2\n");
    ui.go(20);
    let keys = Modifiers::COMMAND.plus(Modifiers::ALT);
    ui.press(keys, Key::Enter);
    ui.press(keys, Key::Enter);
    ui.rest();
    ui.click("Run Chunk at Line 2");
    ui.finish();
    assert_eq!(code_of(&ui), ["x = 1\n", "y = 2\n", "x = 1\n"]);
    ui.write("plain.py", "x\n");
    ui.open("plain.py");
    ui.press(keys, Key::Enter);
    assert!(ui.message().contains("# %%"));
}

#[test]
fn reports_without_code_say_so() {
    let mut ui = Ui::new();
    ui.write("words.qmd", "# Only words\n\n```{mermaid}\nA --> B\n```\n");
    ui.open("words.qmd");
    assert!(!ui.sees("Run File"));
    ui.press(CTRL_SHIFT, Key::Enter);
    assert!(ui.message().contains("no R or Python code"), "{}", ui.message());
}

#[test]
fn a_report_in_two_languages_asks_about_both() {
    let mut ui = Ui::new();
    ui.write("both.qmd", "```{python}\nx = 1\n```\n\n```{r}\ny <- 2\n```\n");
    ui.open("both.qmd");
    for language in [Language::R, Language::Python] {
        let code = |text: &str| crate::session::Code { text: text.into(), file: "both.qmd".into(), line: 1, scope: crate::session::Scope::Part };
        ui.app.offer(Starting { language, programs: vec!["pretend".into()], chosen: 0, host: None, typed: String::new(), code: vec![code("x")] });
    }
    ui.settle();
    assert!(ui.sees("Start R"));
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.sees("Start Python"), "no for one of them is not no for the other");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.dialog.is_none());
}

#[test]
fn a_notebook_is_edited_run_and_saved() {
    let mut ui = Ui::new();
    let file = "{\n \"cells\": [\n  {\n   \"cell_type\": \"markdown\",\n   \"metadata\": {},\n   \"source\": \"# Visits\"\n  },\n  {\n   \"cell_type\": \"code\",\n   \"execution_count\": 4,\n   \"metadata\": {},\n   \"outputs\": [{\"output_type\": \"stream\", \"name\": \"stdout\", \"text\": \"Ana\"}],\n   \"source\": \"%matplotlib inline\\nx = 1\"\n  },\n  {\n   \"cell_type\": \"code\",\n   \"execution_count\": 5,\n   \"metadata\": {},\n   \"outputs\": [{\"output_type\": \"stream\", \"name\": \"stdout\", \"text\": \"Ben\"}],\n   \"source\": \"%%bash\\nls\"\n  }\n ],\n \"metadata\": {},\n \"nbformat\": 4,\n \"nbformat_minor\": 4\n}\n";
    ui.echo(Language::Python, "visits.ipynb", file);
    assert_eq!(ui.text(), "# Visits\n\n```{python}\n%matplotlib inline\nx = 1\n```\n\n```{python}\n%%bash\nls\n```\n");
    ui.press(CTRL_SHIFT, Key::Enter);
    ui.finish();
    assert_eq!(code_of(&ui), ["x = 1"]);
    assert!(ui.message().contains("only run in Jupyter"));
    // Changing the words leaves both results alone.
    ui.go(8);
    ui.typing(" in 2024");
    ui.ctrl(Key::S);
    ui.wait_for(|ui| !ui.app.has_unsaved());
    assert_eq!(ui.disk("visits.ipynb"), file.replace("\"source\": \"# Visits\"", "\"source\": [\n    \"# Visits in 2024\"\n   ]"));
    // The search sees the page, not the results.
    ui.app.run(&ui.ctx.clone(), Command::SearchProject);
    ui.settle();
    ui.typing("x = 1");
    ui.wait_for(|ui| ui.app.search.found.iter().any(|f| f.name == "visits.ipynb"));
    assert_eq!(ui.app.search.found[0].lines[0].line, 4);
    ui.app.search.query.text = "Ana".into();
    ui.wait_for(|ui| ui.app.search.answered.as_ref().is_some_and(|q| q.text == "Ana"));
    assert!(ui.app.search.found.is_empty());
}

#[test]
fn a_new_notebook_starts_with_an_empty_page() {
    let mut ui = Ui::new();
    let root = ui.dir.0.to_string_lossy().into_owned();
    ui.app.create(&ui.ctx.clone(), Machine::Local, &root, "new.ipynb", false);
    ui.wait_for(|ui| !ui.app.docs.is_empty());
    ui.typing("# New");
    ui.ctrl(Key::S);
    ui.wait_for(|ui| !ui.app.has_unsaved());
    let file: serde_json::Value = serde_json::from_str(&ui.disk("new.ipynb")).unwrap();
    assert_eq!((&file["cells"][0]["source"][0], &file["nbformat"]), (&"# New".into(), &4.into()));
}

// ---- Servers. None of these connects to one: Git's own shell on this computer takes its place.

impl Ui {
    /// `None` if there is no shell that could play the server.
    fn with_a_server() -> Option<Self> {
        crate::ssh::fake("lab")?;
        let mut ui = Self::empty();
        ui.app.servers.pretend = Some(|host| match host {
            "lab" => crate::ssh::fake(host).ok_or("no shell".into()),
            "away" => crate::ssh::fake_away(host).ok_or("no shell".into()),
            _ => Err(format!("ssh: Could not resolve hostname {host}: No such host is known.")),
        });
        ui.make("trial/plot.R", "x <- 1\nx\n");
        ui.make("trial/notes/ideas.md", "Harbour and HARBOUR and é\n");
        Some(ui)
    }

    /// The same with its folder open.
    fn on_a_server() -> Option<Self> {
        let mut ui = Self::with_a_server()?;
        let folder = ui.there("trial");
        ui.app.connect(&ui.ctx.clone(), crate::server::Door { host: "lab".into(), folder, ..Default::default() });
        ui.settle();
        assert_eq!(ui.app.host(), Some("lab"), "{:?}", ui.message());
        Some(ui)
    }

    /// A path as the server writes it.
    fn there(&self, name: &str) -> String {
        let machine = Machine::Ssh(std::sync::Arc::new(crate::ssh::fake("lab").unwrap()));
        format!("{}/{name}", self.dir.on(&machine))
    }
}

#[test]
fn a_folder_on_a_server_opens_like_any_other() {
    let Some(mut ui) = Ui::with_a_server() else { return };
    let folder = ui.there("trial");
    ui.app.run(&ui.ctx.clone(), Command::OpenServer);
    ui.settle();
    ui.typing("labb");
    ui.click("Connect");
    assert!(ui.sees("There is no server called labb, or this computer is not on its network."));
    ui.press(CTRL, Key::A);
    ui.app.dialog = Some(Dialog::Server(crate::server::Door { host: "lab".into(), folder: format!("{folder}x"), ..Default::default() }));
    ui.settle();
    ui.click("Connect");
    assert!(ui.nodes.iter().any(|(l, _)| l.starts_with("There is no folder ")), "the sheet says so and stays");
    let Some(Dialog::Server(door)) = &mut ui.app.dialog else { panic!("the sheet is gone") };
    door.folder = folder.clone();
    ui.settle();
    ui.click("Connect");
    assert!(ui.app.dialog.is_none());
    assert!(ui.sees("On lab") && ui.sees("plot.R"));

    // Reading, changing and saving happens there, with the line breaks of a server.
    ui.click("plot.R");
    assert_eq!(ui.text(), "x <- 1\nx\n");
    ui.go(0);
    ui.press(Modifiers::NONE, Key::Enter);
    ui.ctrl(Key::S);
    assert_eq!((ui.disk("trial/plot.R"), ui.message()), ("\nx <- 1\nx\n".into(), "Saved plot.R"));
    ui.write_elsewhere("trial/plot.R", "changed\n");
    ui.app.check_files(&ui.ctx.clone());
    ui.settle();
    assert_eq!(ui.text(), "changed\n", "what others change shows up");
    ui.app.check_files(&ui.ctx.clone());
    ui.settle();
    assert_eq!(ui.text(), "changed\n");

    // It is easy to come back.
    assert_eq!(ui.app.settings.servers, [crate::server::Spot { host: "lab".into(), folder: folder.clone() }]);
    assert!(ui.app.settings.recent.is_empty(), "that list is for this computer");
    ui.app.docs.clear();
    ui.app.active = None;
    ui.app.run(&ui.ctx.clone(), Command::CloseFolder);
    ui.settle();
    ui.click(&format!("lab  ·  {folder}"));
    assert!(ui.sees("On lab"));
}

#[test]
fn new_pages_are_saved_on_the_server() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    ui.ctrl(Key::N);
    ui.typing("a");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.typing("b");
    ui.ctrl(Key::S);
    let folder = ui.there("trial");
    let picker = ui.app.picker.as_ref().unwrap();
    assert_eq!((picker.explorer.machine.host(), &picker.explorer.folder), (Some("lab"), &folder));
    assert!(ui.sees("notes") && ui.sees("plot.R"), "it shows the folder on the server");
    ui.ctrl(Key::A);
    ui.typing("new.R");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!((ui.disk("trial/new.R"), ui.message()), ("a\nb".into(), "Saved new.R"));
    assert_eq!(ui.app.active_doc().unwrap().machine.host(), Some("lab"));
    // Nothing is replaced by accident.
    ui.ctrl(Key::N);
    ui.typing("c");
    ui.ctrl(Key::S);
    ui.ctrl(Key::A);
    ui.typing("new.R");
    assert!(ui.sees("Replace"));
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(ui.app.picker.is_some(), "that takes a click");
    ui.app.picker.as_mut().unwrap().name = "late.R".into();
    ui.make("trial/late.R", "late");
    ui.settle();
    ui.click("Save");
    assert_eq!((ui.disk("trial/late.R"), ui.message()), ("late".into(), "A file with that name already exists"));
    // Any other folder of the server will do, and so will this computer.
    ui.make("shared/old.txt", "");
    ui.ctrl(Key::S);
    ui.click("Up");
    ui.click("shared");
    ui.click("shared");
    ui.ctrl(Key::A);
    ui.app.picker.as_mut().unwrap().name = "far.R".into();
    ui.settle();
    ui.click("Save");
    assert_eq!((ui.disk("shared/far.R"), ui.app.active_doc().unwrap().path.clone()), ("c".into(), Some(ui.there("shared/far.R"))));
    ui.ctrl(Key::N);
    ui.typing("d");
    ui.ctrl(Key::S);
    let here = ui.at("shared");
    ui.app.browse_on(&ui.ctx.clone(), Which::Sheet, Machine::Local, here);
    ui.settle();
    ui.app.picker.as_mut().unwrap().name = "near.R".into();
    ui.settle();
    ui.click("Save");
    assert!(ui.app.active_doc().unwrap().machine.is_local());
    assert_eq!(ui.disk("shared/near.R"), "d");
}

impl Ui {
    /// The explorer, with the project on the server in front.
    fn exploring_there() -> Option<Self> {
        let mut ui = Self::on_a_server()?;
        ui.app.settings.show_files = false;
        ui.ctrl(Key::E);
        ui.wait_for(|ui| ui.app.servers.drives.contains_key("lab"));
        Some(ui)
    }

    /// Where this is in the list. A tab may have the same name, but it is higher up.
    fn in_list(&self, label: &str) -> egui::Pos2 {
        self.nodes.iter().filter(|(l, _)| l == label).map(|n| n.1.center()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap()
    }

    fn menu_for(&mut self, label: &str) {
        self.right_click(self.in_list(label));
    }

    fn there_now(&self) -> (Option<&str>, &str) {
        (self.app.explorer.machine.host(), &self.app.explorer.folder)
    }
}

#[test]
fn the_explorer_shows_everything_on_a_server() {
    let Some(mut ui) = Ui::exploring_there() else { return };
    ui.make("elsewhere/data.csv", "a,b\n");
    ui.make("elsewhere/code.R", "y <- 2\n");
    let (trial, above, elsewhere) = (ui.there("trial"), ui.there("x").trim_end_matches("/x").to_owned(), ui.there("elsewhere"));
    // It begins with the project, but doesn't end there.
    assert_eq!(ui.there_now(), (Some("lab"), trial.as_str()));
    assert_eq!(ui.listed(), ["notes", "plot.R"]);
    ui.click("Up");
    assert_eq!((ui.there_now(), ui.listed()), ((Some("lab"), above.as_str()), vec!["elsewhere".to_owned(), "trial".into()]));
    assert_eq!(ui.chosen(), ["trial"], "the one that we came from");
    ui.click("elsewhere");
    ui.click("elsewhere");
    assert_eq!(ui.listed(), ["code.R", "data.csv"]);
    ui.click("Back");
    assert_eq!(ui.there_now().1, above);
    // The top of the server, and the home of the account.
    ui.click("All Folders on lab");
    assert_eq!(ui.there_now(), (Some("lab"), "/"));
    assert!(!ui.listed().is_empty() && !ui.sees("Open as Project"), "{:?}", ui.app.explorer.error);
    ui.click("Home on lab");
    let home = ui.app.servers.drives["lab"][0].path.clone();
    assert_eq!(ui.there_now().1, home);
    ui.click("trial on lab");
    assert_eq!(ui.there_now().1, trial);
    // A path can be typed as well.
    ui.typing(&elsewhere);
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!((ui.there_now().1, ui.listed().len()), (elsewhere.as_str(), 2));
    // A file from there opens and is saved there, although it is in no project.
    ui.click("code.R");
    ui.click("code.R");
    assert_eq!((ui.text(), ui.app.active_doc().unwrap().machine.host()), ("y <- 2\n".into(), Some("lab")));
    ui.go(0);
    ui.typing("# ");
    ui.ctrl(Key::S);
    assert_eq!(ui.disk("elsewhere/code.R"), "# y <- 2\n");
    // This computer is one click away, and so is the way back.
    ui.ctrl(Key::E);
    assert_eq!(ui.there_now().1, elsewhere, "it stays where it was");
    ui.click("This Computer");
    assert_eq!(ui.there_now().0, None);
    ui.click("lab");
    assert_eq!(ui.there_now(), (Some("lab"), home.as_str()));
}

#[test]
fn any_folder_on_a_server_can_become_a_project() {
    let Some(mut ui) = Ui::exploring_there() else { return };
    ui.make("elsewhere/code.R", "y <- 2\n");
    let elsewhere = ui.there("elsewhere");
    ui.click("Up");
    ui.click("elsewhere");
    ui.click("Open as Project");
    assert_eq!((ui.app.host(), ui.root()), (Some("lab"), elsewhere.as_str()));
    assert_eq!(ui.app.project_tabs().len(), 2, "the other one stays open");
    assert_eq!(ui.app.settings.servers[0], crate::server::Spot { host: "lab".into(), folder: elsewhere.clone() });
    assert_eq!(ui.app.settings.servers.len(), 2);

    // Whoever doesn't know the path looks for it.
    let Some(mut ui) = Ui::with_a_server() else { return };
    ui.make("elsewhere/code.R", "y <- 2\n");
    for typed in [ui.there("trial"), "/no/such/folder".into()] {
        ui.app.dialog = Some(Dialog::Server(crate::server::Door { host: "lab".into(), folder: typed.clone(), ..Default::default() }));
        ui.settle();
        ui.click("Browse…");
        assert_eq!(ui.asked_for(), Some(Pick::Folder));
        assert!(ui.app.dialog.is_none() && ui.app.workspace.is_none());
        assert_eq!(ui.app.picker.as_ref().unwrap().explorer.folder == typed, typed.ends_with("trial"));
        ui.press(Modifiers::NONE, Key::Escape);
    }
    let elsewhere = ui.there("elsewhere");
    ui.app.dialog = Some(Dialog::Server(crate::server::Door { host: "lab".into(), folder: ui.there("trial"), ..Default::default() }));
    ui.settle();
    ui.click("Browse…");
    ui.click("Up");
    ui.click("elsewhere");
    assert!(ui.sees("Open") && ui.app.picked().unwrap() == elsewhere);
    ui.click("Open");
    assert_eq!((ui.app.host(), ui.root()), (Some("lab"), elsewhere.as_str()));
    assert_eq!(ui.app.settings.servers.len(), 1, "only what was opened is remembered");
}

#[test]
fn files_come_and_go_from_any_folder_on_a_server() {
    let Some(mut ui) = Ui::exploring_there() else { return };
    let ctx = ui.ctx.clone();
    ui.make("elsewhere/code.R", "y <- 2\n");
    ui.make("here/new.R", "z <- 3\n");
    ui.click("Up");
    ui.click("elsewhere");
    ui.click("elsewhere");
    // To the server.
    ui.click("Add to This Folder");
    ui.click("Upload Files…");
    assert_eq!(ui.asked_for(), Some(Pick::Upload));
    assert!(ui.app.picker.as_ref().unwrap().explorer.machine.is_local());
    let here = ui.at("here");
    ui.app.browse(&ctx, Which::Sheet, here);
    ui.settle();
    ui.click("new.R");
    ui.click("Choose");
    assert!(ui.sees("Upload to lab") && ui.sees("Folder in elsewhere"));
    ui.click("Upload");
    assert_eq!(ui.disk("elsewhere/new.R"), "z <- 3\n");
    assert_eq!(ui.listed(), ["code.R", "new.R"], "it shows up at once");
    // And back.
    ui.menu_for("code.R");
    ui.click("Download…");
    assert_eq!(ui.asked_for(), Some(Pick::Download));
    let here = ui.at("here");
    ui.app.browse(&ctx, Which::Sheet, here);
    ui.settle();
    ui.click("Download");
    assert_eq!(ui.disk("here/code.R"), "y <- 2\n");
    ui.click("Done");
    // What was copied on this computer can be pasted there.
    ui.app.carried = Some((false, vec![ui.at("here/new.R")]));
    ui.app.paste(&ctx, Which::Page);
    ui.settle();
    assert!(ui.sees("Upload to lab"));
    ui.press(Modifiers::NONE, Key::Escape);
    // So can files that are dropped into the window.
    ui.make("here/drop.R", "d\n");
    ui.app.take_dropped(&ctx, vec![ui.at("here/drop.R")]);
    ui.settle();
    ui.click("Upload");
    assert_eq!(ui.disk("elsewhere/drop.R"), "d\n");
    assert!(!ui.dir.0.join("trial/drop.R").exists(), "it goes to the folder on show and not to the project");
}

#[test]
fn files_on_a_server_get_names_but_are_never_deleted() {
    let Some(mut ui) = Ui::exploring_there() else { return };
    let ctx = ui.ctx.clone();
    ui.make("elsewhere/code.R", "y <- 2\n");
    ui.click("Up");
    ui.click("elsewhere");
    ui.click("elsewhere");
    ui.click("code.R");
    ui.click("code.R");
    ui.ctrl(Key::E);
    ui.click_at(ui.in_list("code.R"));
    ui.press(Modifiers::NONE, Key::F2);
    ui.typing("model");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!((ui.disk("elsewhere/model.R"), ui.message()), ("y <- 2\n".into(), "Renamed to model.R"));
    assert_eq!((ui.titles(), ui.chosen()), (vec!["model.R".to_owned()], vec!["model.R".to_owned()]), "the open page knows");
    ui.ctrl(Key::Z);
    assert_eq!((ui.disk("elsewhere/code.R"), ui.titles()), ("y <- 2\n".into(), vec!["code.R".to_owned()]));
    // A new folder, and a new file in it.
    ui.click("Add to This Folder");
    ui.click("New Folder");
    ui.typing("plots");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.listed(), ["plots", "code.R"]);
    ui.app.browse(&ctx, Which::Page, ui.there("elsewhere/plots"));
    ui.settle();
    ui.click("Add to This Folder");
    ui.click("New File…");
    ui.typing("first.R");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!((ui.disk("elsewhere/plots/first.R"), ui.titles().last().cloned()), (String::new(), Some("first.R".into())));
    // Everything else is for a terminal, whichever key it is.
    ui.ctrl(Key::E);
    ui.click_at(ui.in_list("first.R"));
    for keys in [(Modifiers::NONE, Key::Delete), (Modifiers::COMMAND | Modifiers::CTRL, Key::D)] {
        ui.app.notice = None;
        ui.press(keys.0, keys.1);
        assert_eq!(ui.message(), "Chevron doesn't move, copy or delete files on lab. Use a terminal for that.");
    }
    for event in [Event::Copy, Event::Cut] {
        ui.app.notice = None;
        ui.frame(vec![event]);
        ui.settle();
        assert!(ui.message().starts_with("Chevron doesn't move") && ui.app.carried.is_none());
    }
    assert!(ui.dir.0.join("elsewhere/plots/first.R").exists());
    ui.menu_for("first.R");
    assert!(ui.sees_part("Rename") && ui.sees("Copy Path") && !ui.sees_part("Duplicate") && !ui.sees_part("Move to"), "{:?}", ui.nodes);
    ui.press(Modifiers::NONE, Key::Escape);
    // The open project keeps its name.
    ui.app.browse(&ctx, Which::Page, ui.there("x").trim_end_matches("/x").to_owned());
    ui.settle();
    ui.app.work(&ctx, Which::Page, Work::Rename { path: ui.there("trial"), name: "other".into() });
    ui.settle();
    assert_eq!(ui.message(), "This project is open. Close it before you give it another name.");
}

#[test]
fn a_server_that_is_away_says_so_and_can_be_tried_again() {
    let Some(mut ui) = Ui::with_a_server() else { return };
    let log = ui.keep_a_log();
    ui.app.settings.show_files = false;
    ui.app.settings.servers = vec![crate::server::Spot { host: "away".into(), folder: "~".into() }, crate::server::Spot { host: "lab".into(), folder: "~".into() }];
    ui.ctrl(Key::E);
    assert_eq!(ui.there_now().0, None);
    assert!(ui.sees("This Computer") && ui.sees("away") && !ui.sees("Home on away"), "nothing connects by itself");
    assert!(ui.app.servers.visited.is_empty());
    ui.click("away");
    assert!(ui.sees_part("away") && ui.sees("Try Again"), "{:?}", ui.app.explorer.error);
    assert!(ui.app.explorer.error.as_ref().unwrap().contains("away"));
    ui.click("Try Again");
    assert!(ui.sees("Try Again"));
    // News that can wait doesn't try it, and leaves the reason on show.
    let before = ui.app.explorer.error.clone();
    ui.app.check_files(&ui.ctx.clone());
    ui.settle();
    assert_eq!(ui.app.explorer.error, before);
    ui.click("lab");
    ui.wait_for(|ui| ui.app.servers.drives.contains_key("lab"));
    assert!(ui.app.explorer.error.is_none() && ui.sees("Home on lab"));
    ui.click("Back");
    assert_eq!(ui.there_now().0, Some("away"));
    let said = ui.logged("Program");
    assert!(said.iter().any(|l| l.starts_with("Connected to another computer: away (")), "{said:?}");
    assert_eq!(said.iter().filter(|l| l.starts_with("Connected to another computer: lab (")).count(), 1, "{said:?}");
    drop(log);
}

#[test]
fn only_what_can_be_on_a_server_is_asked_for_there() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    ui.app.settings.show_files = false;
    for (pick, is_far) in [(Pick::File, true), (Pick::Folder, true), (Pick::Home, false), (Pick::Upload, false), (Pick::Program(Language::R), false), (Pick::Notes, false)] {
        ui.app.pick = Some(pick);
        ui.settle();
        assert_eq!(ui.sees("lab"), is_far, "{pick:?}");
        assert_eq!(ui.sees("Choose a Computer"), is_far, "{pick:?}");
        ui.press(Modifiers::NONE, Key::Escape);
    }
    // Open File… looks where the project is.
    ui.ctrl(Key::O);
    assert_eq!(ui.app.picker.as_ref().unwrap().explorer.machine.host(), Some("lab"));
    ui.click("plot.R");
    assert_eq!(ui.app.picked(), Some(ui.there("trial/plot.R")));
    ui.click("Open");
    assert_eq!((ui.titles(), ui.app.active_doc().unwrap().machine.host()), (vec!["plot.R".to_owned()], Some("lab")));
}

#[test]
fn a_question_of_a_server_covers_the_sheet() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    ui.app.pick = Some(Pick::Folder);
    ui.settle();
    assert!(ui.sees("Choose a Computer"));
    let answer = ssh_asks(&mut ui, "1@other", "other's password: ");
    assert!(ui.sees("Your Password on the Server") && !ui.sees("Choose a Computer"));
    ui.typing("secret");
    ui.click("Continue");
    assert_eq!(answer.try_recv().unwrap().as_deref(), Some("secret"));
    assert!(ui.sees("Choose a Computer") && ui.app.picker.as_ref().unwrap().explorer.filter.is_empty());
}

#[test]
fn files_of_this_computer_can_be_dragged_to_a_server() {
    let Some(mut ui) = Ui::exploring_there() else { return };
    ui.make("here/new.R", "z <- 3\n");
    let here = ui.at("here");
    ui.app.show_in_explorer(&ui.ctx.clone(), Machine::Local, here);
    ui.settle();
    ui.drag("new.R", "trial on lab");
    assert!(ui.sees("Upload to lab") && ui.sees("Folder in trial"), "{:?}", ui.nodes);
    ui.click("Upload");
    assert_eq!((ui.disk("trial/new.R"), ui.disk("here/new.R")), ("z <- 3\n".into(), "z <- 3\n".into()), "it stays here, too");
}

#[test]
fn a_narrow_window_reaches_every_computer_too() {
    let Some(mut ui) = Ui::exploring_there() else { return };
    ui.size = vec2(460.0, 640.0);
    ui.settle();
    assert!(!ui.sees("Home on lab"), "no room for the list of places");
    ui.click("Choose a Computer");
    ui.click("All Folders");
    assert_eq!(ui.there_now(), (Some("lab"), "/"));
    ui.click("Choose a Computer");
    ui.click("This Computer");
    assert_eq!(ui.there_now().0, None);
    ui.click("Choose a Computer");
    ui.click("lab");
    assert_eq!(ui.there_now().0, Some("lab"));
}

#[test]
fn smoke_the_explorer_on_a_server_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let Some(mut ui) = Ui::on_a_server() else { return };
        ui.size = size;
        for i in 0..60 {
            ui.make(&format!("trial/a rather long name for a file, number {i}.txt"), "x");
        }
        ui.make("trial/README.md", "# Flu Watch\n\n![A plot](plot.png) and [more](notes/ideas.md)\n");
        ui.ctrl(Key::E);
        ui.app.explorer.previewing = true;
        ui.press(Modifiers::NONE, Key::End);
        ui.press(Modifiers::NONE, Key::PageUp);
        ui.press(Modifiers::NONE, Key::F2);
        ui.press(Modifiers::NONE, Key::Escape);
        ui.app.explorer.filter = "number 1".into();
        ui.settle();
        ui.press(Modifiers::NONE, Key::Escape);
        let nowhere = ui.there("gone");
        ui.app.browse(&ui.ctx.clone(), Which::Page, nowhere);
        ui.settle();
        assert_eq!(ui.app.explorer.error.as_deref(), Some("This folder does not exist any more"));
        ui.app.visit(&ui.ctx.clone(), Which::Page, "away", None);
        ui.settle();
        assert!(ui.app.explorer.error.is_some());
        for pick in [Pick::File, Pick::Folder] {
            ui.app.pick = Some(pick);
            ui.settle();
            ui.press(Modifiers::NONE, Key::Escape);
        }
    }
}

#[test]
fn searching_on_a_server_reads_only_files_with_the_text() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    ui.make("trial/.git/config", "harbour\n");
    for (text, case, words, pattern, files) in [("harbour", false, false, false, 1), ("harbour", true, false, false, 0), ("bour a", false, false, false, 1), ("bour", false, true, false, 0), ("^x", false, false, true, 1), ("é", false, false, false, 1), ("nowhere", false, false, false, 0)] {
        ui.app.show_search(false);
        ui.app.search.query = crate::search::Query { text: text.into(), case, words, pattern };
        ui.settle();
        assert_eq!(ui.app.search.found.len(), files, "{text} {case} {words} {pattern}");
    }
    ui.make("trial/odd.txt", r"it's $HOME [a.b]*\^");
    let machine = ui.app.workspace.as_ref().unwrap().machine.clone();
    assert_eq!(machine.searchable(&ui.there("trial"), r"S $home [A.B]*\^", false).unwrap(), ["odd.txt"]);
    assert_eq!(machine.searchable(&ui.there("trial"), "it's $HOMER", false).unwrap(), Vec::<String>::new());
    assert_eq!(machine.searchable(&ui.there("trial"), "HARBOUR", false).unwrap(), ["notes/ideas.md"], "the server looks by itself");
}

#[test]
fn code_runs_on_the_server_that_its_file_is_on() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    // It takes the place of R: says that it is ready, and repeats what it gets.
    ui.make("trial/bin/R", "#!/bin/sh\ncase $4 in --file=*) [ -s \"${4#--file=}\" ] || exit 1;; *) exit 1;; esac\nprintf '\\036ready 9.9\\n'\nwhile IFS='\t' read -r id kind name columns code; do [ $kind = part ] || continue; printf '\\036out <%s> in %s\\n\\036done %s\\n' \"$code\" \"${PWD##*/}\" \"$id\"; done\n");
    #[cfg(unix)]
    fs::set_permissions(ui.dir.0.join("trial/bin/R"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    ui.click("plot.R");
    ui.app.job(&ui.ctx.clone(), || crate::app::Event::Found(Starting { language: Language::R, programs: vec!["/opt/R/9.9/bin/R".into()], chosen: 0, host: Some("lab".into()), typed: String::new(), code: vec![crate::session::Code { text: "x".into(), file: "plot.R".into(), line: 0, scope: crate::session::Scope::Part }] }));
    ui.settle();
    assert!(ui.sees("Start R on lab?") && ui.sees("/opt/R/9.9/bin/R"));
    let program = ui.there("trial/bin/R");
    let Some(Dialog::Start(starting)) = &mut ui.app.dialog else { panic!() };
    starting.typed.clone_from(&program);
    ui.settle();
    ui.click("Start R");
    ui.finish();
    assert_eq!(ui.printed(), ["<x> in trial"]);
    assert!(ui.sees("9.9 on lab"));
    assert_eq!(ui.app.settings.program(Language::R, &format!("lab:{}", ui.there("trial"))), Some(program));
    // A file of this computer does not go there.
    ui.make("here.R", "secret <- 1\n");
    ui.app.open_here(&ui.ctx.clone(), ui.at("here.R"));
    ui.settle();
    ui.ctrl(Key::Enter);
    assert_eq!(ui.message(), "This file is on this computer, and the open folder is not. Open its folder to run it");
    assert_eq!(ui.printed().len(), 1);
    // The session belongs to the folder.
    ui.app.open_folder(&ui.ctx.clone(), ui.at("trial"));
    ui.settle();
    assert!(ui.app.sessions.is_empty() && ui.app.host().is_none());
}

#[test]
fn what_needs_this_computer_says_so() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    for command in [Command::Deploy, Command::ShareProject] {
        ui.app.run(&ui.ctx.clone(), command);
        ui.settle();
        assert!(ui.message().ends_with(" only for folders on this computer. This one is on lab."), "{command:?}: {}", ui.message());
        assert!(ui.app.page_shown() && ui.app.dialog.is_none(), "{command:?}");
    }
    ui.app.run(&ui.ctx.clone(), Command::NewTerminal);
    ui.settle();
    let start = &ui.app.terminals[0].start;
    assert!(start.program.contains("ssh") && start.args.iter().any(|a| a == "lab"), "the terminal is one on the server");
}

#[test]
fn a_project_on_a_server_has_a_board_and_agents() {
    use crate::worker::pretend::text;
    use serde_json::json;
    let Some(mut ui) = Ui::on_a_server() else { return };
    let _place = ui.keep_a_log();
    ui.make("trial/board/TR-1.md", "---\nkind: task\nstate: to do\norder: 1\n---\n\n# Plot them\n\n## Done when\n\n- [ ] It has a title\n");
    ui.app.run(&ui.ctx.clone(), Command::ShowBoard);
    ui.wait_for(|ui| ui.sees_part("Plot them"));
    ui.app.add_item(&ui.ctx.clone(), crate::board::Item { title: "Count to four".into(), ..Default::default() });
    ui.wait_for(|ui| ui.sees_part("Count to four"));
    assert!(ui.disk("trial/board/TR-2.md").contains("# Count to four"), "it is a file in the project");

    ui.let_work(|asked, act, say| {
        if asked.ends_with("Use two") {
            assert!(act("take_task", json!({ "task": "TR-1" })).contains("TR-1 is yours now"));
            let answer = act("propose_edit", json!({ "path": "plot.R", "old_text": "x <- 1", "new_text": "x <- 2", "why": "It has to be two.", "task": "TR-1" }));
            assert!(answer.contains("The user will see this in Chevron"), "{answer}");
        }
        say(text("Done."));
    });
    ui.click("plot.R");
    ui.ask("Use two");
    ui.answered();
    ui.wait_for(|ui| ui.sees("Review Change"));
    let where_it_works = format!("Works in {} on lab through this window", ui.there("trial"));
    assert!(ui.app.agents.tasks[0].entries.contains(&Entry::Step(where_it_works)), "{:?}", ui.app.agents.tasks[0].entries);
    ui.click("Review Change");
    assert!(ui.sees("It has to be two.") && ui.disk("trial/plot.R") == "x <- 1\nx\n", "nothing is saved before the yes");
    ui.click("Accept plot.R");
    assert_eq!(ui.disk("trial/plot.R"), "x <- 2\nx\n");
    ui.app.run(&ui.ctx.clone(), Command::ShowBoard);
    let task = |ui: &Ui| ui.app.planning.board.get("TR-1").map(|i| (i.state, i.who.clone()));
    ui.wait_for(|ui| task(ui).is_some_and(|t| t.1.as_deref() == Some("Claude Code")));
    assert_eq!(task(&ui).unwrap().0, crate::board::State::Doing);

    let of_agents: Vec<_> = ui.log().into_iter().filter(|e| e.sort == "Agents" && !e.what.starts_with("Did a step")).collect();
    let short: Vec<String> = of_agents.iter().map(|e| format!("{}: {} ({})", e.what, e.about, e.who)).collect();
    let expected = [
        "Asked an agent: Use two (Ana)", "Used the tool take_task: TR-1 (Claude Code)", "Used the tool propose_edit: plot.R (Claude Code)",
        "Answered: Use two (Claude Code)", "Accepted what an agent proposed: plot.R (Ana)",
    ];
    assert_eq!(short, expected, "the window answers for the agent, and writes it down");
    let project = format!("ssh://lab{}", ui.there("trial"));
    assert!(of_agents.iter().all(|e| e.project == project), "{of_agents:?}");
    ui.app.audit.only_here = true;
    let question = ui.app.log_question();
    assert_eq!(ui.app.audit.log.book().unwrap().find(&question, 100).unwrap().entries.iter().filter(|e| e.sort == "Agents").count(), of_agents.len());

    // The user takes the project back.
    ui.app.run(&ui.ctx.clone(), Command::AgentsHere);
    ui.settle();
    assert_eq!(ui.message(), "Agents get nothing from trial any more");
    ui.ask("And now?");
    ui.settle();
    assert!(ui.logged("Agents").last().unwrap().starts_with("Did not ask an agent: Use two (Ana, Refused"), "{:?}", ui.logged("Agents"));
    let entries = &ui.app.agents.tasks[0].entries;
    assert!(!matches!(entries.last(), Some(Entry::Agent(t)) if t.contains("Done.")) || entries.iter().filter(|e| matches!(e, Entry::Agent(_))).count() == 1, "{entries:?}");
}

#[test]
fn a_board_on_a_server_waits_for_the_connection() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    ui.make("trial/board/TR-1.md", "---\nkind: task\nstate: to do\norder: 1\n---\n\n# Plot them\n");
    ui.app.run(&ui.ctx.clone(), Command::ShowBoard);
    ui.wait_for(|ui| ui.sees_part("Plot them"));
    let Some(Machine::Ssh(remote)) = ui.app.workspace.as_ref().map(|w| w.machine.clone()) else { panic!() };
    remote.end();
    ui.app.look_at_board(&ui.ctx.clone());
    ui.settle();
    assert!(ui.sees_part("Plot them"), "what was there stays on show");
}

#[test]
fn github_works_for_a_project_on_a_server() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    let git = crate::git::tests::alone(&ui.dir);
    crate::git::tests::serve(&git, &ui.dir, "trial");
    ui.make("trial/.env", "KEY=1\n");
    ui.app.repo.git = Some(Some(git));
    ui.app.run(&ui.ctx.clone(), Command::ShowGit);
    ui.settle();
    ui.click("Start a History");
    assert!(ui.sees(".env, New, Stays on lab"), "{:?}", ui.nodes);
    ui.app.repo.message = "First version".into();
    ui.settle();
    ui.click("Commit 2 Files");
    assert!(ui.sees("First version, Sam") && ui.app.repo.trouble.is_none(), "{:?} {:?}", ui.app.repo.trouble, ui.nodes);
    ui.click("Publish to GitHub…");
    if let Some(Dialog::Publish { address, .. }) = &mut ui.app.dialog {
        *address = "https://git.example.org/team/trial".into();
    }
    ui.settle();
    ui.click("Publish");
    assert_eq!((ui.app.status().unwrap().ahead, ui.app.repo.trouble.as_deref()), (0, None));
    assert!(ui.dir.0.join("server/team/trial.git/refs/heads/main").exists());
    // Someone changes a file in a terminal on the server.
    ui.make("trial/plot.R", "x <- 2\nx\n");
    ui.app.look_at_git(&ui.ctx.clone());
    ui.settle();
    ui.click("plot.R");
    assert!(matches!(&ui.app.repo.open, Some((name, Some(crate::repo::Details::Lines(lines)))) if name == "plot.R" && lines.iter().filter(|l| l.kind != crate::agent::Kind::Same).count() == 2), "{:?}", ui.nodes);
}

#[test]
fn files_go_to_a_server_and_come_back() {
    use crate::app::Pick;
    let Some(mut ui) = Ui::on_a_server() else { return };
    let ctx = ui.ctx.clone();
    let _place = ui.keep_a_log();
    ui.make("mine/visits.csv", "id\n1\n");
    ui.make("mine/.env", "KEY=1\n");
    let visits = ui.at("mine/visits.csv");
    ui.app.run(&ctx, Command::Upload);
    ui.settle();
    assert_eq!(ui.asked_for(), Some(Pick::Upload));
    ui.app.picker = None;
    ui.app.use_pick(&ctx, Pick::Upload, Some(visits.clone()), false);
    ui.settle();
    assert!(ui.sees("Upload to lab") && ui.sees("May hold data") && ui.sees("visits.csv"), "{:?}", ui.nodes);
    let into = |ui: &mut Ui, name: &str| {
        let Some(Dialog::Upload(upload)) = &mut ui.app.dialog else { panic!("the sheet is gone: {:?}", ui.message()) };
        upload.folder = name.into();
    };
    into(&mut ui, "../elsewhere");
    ui.settle();
    ui.click("Upload");
    assert!(ui.sees("The folder has to be inside of trial."));
    into(&mut ui, "data/raw");
    ui.settle();
    ui.click("Upload");
    assert_eq!((ui.message(), ui.disk("trial/data/raw/visits.csv").as_str()), ("visits.csv is in data/raw on lab now.", "id\n1\n"));
    assert!(ui.app.dialog.is_none() && ui.sees("raw") && ui.sees("visits.csv"), "the list of files shows it: {:?}", ui.nodes);

    // The same file again needs a decision.
    ui.make("mine/visits.csv", "id\n1\n2\n");
    ui.app.offer_upload(&ctx, vec![visits.clone()], "data/raw".into(), false);
    ui.settle();
    ui.click("Upload");
    assert!(ui.sees("Already there") && ui.disk("trial/data/raw/visits.csv") == "id\n1\n");
    ui.click("Keep Both");
    assert_eq!((ui.disk("trial/data/raw/visits.csv").as_str(), ui.disk("trial/data/raw/visits 2.csv").as_str()), ("id\n1\n", "id\n1\n2\n"));

    // Something stays here, and the sheet says why.
    ui.app.offer_upload(&ctx, vec![ui.at("mine")], String::new(), false);
    ui.settle();
    assert!(ui.sees("mine/.env: holds passwords or keys"), "{:?}", ui.nodes);
    ui.click("Upload");
    assert!(ui.sees("Not uploaded") && !ui.dir.0.join("trial/mine/.env").exists());
    ui.click("Done");

    // Back to this computer.
    ui.app.choose_download(&ctx, &ui.there("trial/data"), true);
    ui.settle();
    assert_eq!(ui.asked_for(), Some(Pick::Download));
    ui.app.picker = None;
    ui.app.use_pick(&ctx, Pick::Download, Some(ui.at("mine")), false);
    ui.settle();
    assert!(ui.sees("Downloaded") && ui.sees("Show in Explorer"), "{:?} {:?}", ui.message(), ui.nodes);
    assert_eq!(ui.disk("mine/data/raw/visits 2.csv"), "id\n1\n2\n");
    ui.click("Done");
    let (there, entries) = (ui.there("trial"), ui.log());
    let moved: Vec<String> = entries.iter().filter(|e| e.what.contains("load")).map(|e| format!("{}: {} ({})", e.what, e.about.replace(&there, ""), e.outcome)).collect();
    let expected = [
        "Uploaded files: /data/raw (Done)", "Uploaded files: /data/raw (Done)", "Uploaded files:  (Done)",
        "Began a download: This computer, from lab (Done)", "Downloaded files: /data (Done)",
    ];
    assert_eq!(moved, expected, "a question about files that are there already is not worth an entry");
    let uploads: Vec<_> = entries.iter().filter(|e| e.what == "Uploaded files").collect();
    assert_eq!(uploads[2].details()["not uploaded"][0], "mine/.env: holds passwords or keys");
    assert!(uploads.iter().all(|e| e.project == format!("ssh://lab{there}") && e.sort == "Files"));
    let left: Vec<_> = entries.iter().filter(|e| e.sort == "What left this computer" || e.what.starts_with("Sent to")).collect();
    assert!(left.len() == 3 && left.iter().all(|e| e.what == "Sent to other computers"), "a download leaves nothing: {left:?}");
    ui.click("plot.R");
    ui.app.run(&ctx, Command::Download);
    ui.settle();
    assert_eq!(ui.asked_for(), Some(Pick::Download));
    ui.app.picker = None;

    // Dropped files may be meant for the server, or only to look at.
    ui.app.take_dropped(&ctx, vec![visits]);
    ui.settle();
    ui.click("Open Instead");
    assert!(ui.app.dialog.is_none() && ui.titles().contains(&"visits.csv".to_owned()) || !ui.app.tables.is_empty());
}

#[test]
fn uploads_are_for_projects_on_a_server() {
    let mut ui = Ui::new();
    for command in [Command::Upload, Command::Download] {
        ui.app.run(&ui.ctx.clone(), command);
        ui.settle();
        assert_eq!(ui.message(), "This is for projects on a server. Open one with Open Folder on a Server… first.");
        assert!(ui.asked_for().is_none() && ui.app.dialog.is_none());
    }
    assert!(!ui.sees("Upload Files…"));
}

#[test]
fn smoke_uploads_at_every_size() {
    use crate::transfer::{Arrived, Pack, Progress, Transfer, Upload};
    let mut ui = Ui::new();
    let long = "word ".repeat(60);
    let names: Vec<String> = (0..150).map(|i| format!("{long}{i}.csv")).collect();
    let left: Vec<(String, String)> = names.iter().map(|n| (n.clone(), long.clone())).collect();
    let pack = Pack { from: "x".into(), files: names.iter().map(|n| (n.clone(), 1 << 40)).collect(), data: names.clone(), left: left.clone() };
    let asked = |pack: Option<Result<Pack, String>>| Dialog::Upload(Box::new(Upload { place: "C:/x".into(), folder: long.clone(), chosen: names.clone(), pack, taken: names.clone(), trouble: Some(long.clone()), dropped: true }));
    ui.app.transfers.running = Some(Transfer { label: long.clone(), progress: std::sync::Arc::new(Progress::default()) });
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0)] {
        ui.size = size;
        for dialog in [asked(None), asked(Some(Err(long.clone()))), asked(Some(Ok(pack.clone()))), asked(Some(Ok(Pack::default()))), Dialog::Transfer, Dialog::Arrived(Arrived { text: long.clone(), left: left.clone(), show: Some(long.clone()) })] {
            ui.app.dialog = Some(dialog);
            ui.rest();
        }
        ui.app.dialog = None;
        ui.rest();
    }
}

#[test]
fn smoke_every_command_on_a_server() {
    let threads = 4;
    std::thread::scope(|scope| {
        for part in 0..threads {
            scope.spawn(move || {
                let commands: Vec<_> = Command::ALL.iter().skip(part).step_by(threads).collect();
                // Connecting takes longest, so a few commands share a window.
                for some in commands.chunks(6) {
                    let Some(mut ui) = Ui::on_a_server() else { return };
                    ui.click("plot.R");
                    for command in some {
                        ui.app.run(&ui.ctx.clone(), **command);
                        ui.settle();
                        ui.app.dialog = None;
                        ui.app.palette = None;
                        ui.app.picker = None;
                        ui.app.front();
                        ui.settle();
                    }
                }
            });
        }
    });
}

/// A question the way `ssh` would send it, and the answer to it.
fn ssh_asks(ui: &mut Ui, process: &str, text: &str) -> std::sync::mpsc::Receiver<Option<String>> {
    let (reply, answer) = std::sync::mpsc::channel();
    let question = crate::server::Question::new(process.into(), "", text.into(), reply);
    ui.app.server_happened(&ui.ctx.clone(), crate::server::Happened::Asked(question));
    ui.settle();
    answer
}

#[test]
fn passwords_are_asked_for_and_remembered_only_if_wanted() {
    let mut ui = Ui::new();
    let prompt = "ana@lab's password: ";
    let first = ssh_asks(&mut ui, "one", prompt);
    assert!(ui.sees("Your Password on the Server") && ui.sees(prompt));
    ui.typing("wrong");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(first.try_recv().unwrap().as_deref(), Some("wrong"));
    // The same `ssh` asks again, so it was not right.
    let second = ssh_asks(&mut ui, "one", prompt);
    assert!(ui.sees("That was not right. Try again."));
    ui.typing("secret");
    assert!(!ui.nodes.iter().any(|(l, _)| l.contains("secret")), "nobody can read it over a shoulder");
    ui.click("Continue");
    assert_eq!(second.try_recv().unwrap().as_deref(), Some("secret"));
    // The next connection does not have to ask.
    assert_eq!(ssh_asks(&mut ui, "two", prompt).try_recv().unwrap().as_deref(), Some("secret"));
    assert!(ui.app.servers.questions.is_empty());
    let known = serde_json::to_string(&ui.app.settings).unwrap();
    assert!(!known.contains("secret") && !known.contains("wrong"));
    ui.app.forget_passwords();
    let third = ssh_asks(&mut ui, "three", prompt);
    ui.click("Remember it until the folder is closed");
    ui.typing("secret");
    ui.click("Continue");
    assert!(third.try_recv().unwrap().is_some());
    let fourth = ssh_asks(&mut ui, "four", prompt);
    assert!(fourth.try_recv().is_err(), "it was not remembered");
    // No answer at all is final for this connection.
    ui.press(Modifiers::NONE, Key::Escape);
    assert_eq!(fourth.try_recv().unwrap(), None);
    assert_eq!(ssh_asks(&mut ui, "four", prompt).try_recv().unwrap(), None);
    // A code from a phone works once.
    let code = ssh_asks(&mut ui, "five", "Verification code: ");
    assert!(ui.sees("The Server Asks") && !ui.sees("Remember it until the folder is closed"));
    ui.typing("123456");
    ui.click("Continue");
    assert_eq!(code.try_recv().unwrap().as_deref(), Some("123456"));
    assert!(ssh_asks(&mut ui, "six", "Verification code: ").try_recv().is_err());
}

#[test]
fn passwords_for_git_and_steady_servers_are_kept_for_longer() {
    let mut ui = Ui::new();
    ui.app.settings.steady = vec!["ana@lab".into()];
    for (process, prompt) in [("1@ana@lab", "ana@lab's password: "), ("+2@git", "Enter passphrase for key 'id_ed25519': ")] {
        let first = ssh_asks(&mut ui, process, prompt);
        assert!(ui.sees("Remember it until Chevron is closed"), "{:?}", ui.nodes);
        ui.typing("secret");
        ui.click("Continue");
        assert_eq!(first.try_recv().unwrap().as_deref(), Some("secret"));
    }
    // Something else that needs the same passphrase for a shorter time changes nothing.
    assert!(ssh_asks(&mut ui, "3@other", "Enter passphrase for key 'id_ed25519': ").try_recv().unwrap().is_some());
    ui.app.forget_passwords();
    // Nobody is bothered in the middle of something else, but what is known helps.
    assert_eq!(ssh_asks(&mut ui, "~4@ana@lab", "ana@lab's password: ").try_recv().unwrap().as_deref(), Some("secret"));
    assert_eq!(ssh_asks(&mut ui, "~5@ana@lab", "Verification code: ").try_recv().unwrap(), None);
    assert_eq!(ssh_asks(&mut ui, "~5@ana@lab", "Verification code: ").try_recv().unwrap(), None);
    assert!(ui.app.servers.questions.is_empty());
    assert!(ssh_asks(&mut ui, "+6@git", "Enter passphrase for key 'id_ed25519': ").try_recv().unwrap().is_some());
    // The explorer goes to a server for as long as Chevron runs. But a promise for one folder is still kept.
    let folder_only = ssh_asks(&mut ui, "8@lab", "lab's password: ");
    ui.typing("first");
    ui.click("Continue");
    assert!(folder_only.try_recv().unwrap().is_some());
    ui.app.servers.pretend = Some(|host| crate::ssh::fake_away(host).ok_or("no shell".into()));
    ui.app.visit(&ui.ctx.clone(), Which::Page, "lab", None);
    ui.settle();
    ui.app.forget_passwords();
    let explorer = ssh_asks(&mut ui, "9@lab", "lab's password: ");
    assert!(explorer.try_recv().is_err() && ui.sees("Remember it until Chevron is closed"));
    ui.typing("second");
    ui.click("Continue");
    ui.app.forget_passwords();
    assert_eq!(ssh_asks(&mut ui, "10@lab", "lab's password: ").try_recv().unwrap().as_deref(), Some("second"));
    // Once it is switched off, its password goes too.
    ui.app.stay_connected(&ui.ctx.clone(), "ana@lab", false);
    let again = ssh_asks(&mut ui, "7@ana@lab", "ana@lab's password: ");
    assert!(again.try_recv().is_err() && ui.sees("Remember it until the folder is closed"));
    ui.press(Modifiers::NONE, Key::Escape);

    // A new key may do without a passphrase.
    let new = ssh_asks(&mut ui, "+8@new key", "Enter passphrase for \"id_ed25519\" (empty for no passphrase): ");
    assert!(ui.sees("Choose a Passphrase") && !ui.sees("Remember it until Chevron is closed"));
    ui.click("Continue");
    assert_eq!(new.try_recv().unwrap().as_deref(), Some(""));
    ssh_asks(&mut ui, "+8@new key", "Enter same passphrase again: ");
    assert!(ui.sees("Repeat the Passphrase"));
}

#[test]
fn servers_stay_connected_and_come_back_after_a_restart() {
    use crate::steady::State;
    let Some(mut ui) = Ui::with_a_server() else { return };
    let ctx = ui.ctx.clone();
    let keep = ui.dir.0.join("keep");
    let _place = ui.keep_a_log();
    ui.app.keep_safe(&ctx, &keep);
    let folder = ui.there("trial");
    ui.app.run(&ctx, Command::ConnectServers);
    ui.settle();
    ui.click("Add a Server…");
    ui.typing("lab");
    let Some(Dialog::Server(door)) = &mut ui.app.dialog else { panic!() };
    assert_eq!(door.stay, Some(true), "whoever adds one wants to keep it");
    door.folder.clone_from(&folder);
    ui.settle();
    ui.click("Connect");
    assert_eq!((ui.app.host(), ui.app.settings.steady.as_slice()), (Some("lab"), ["lab".to_owned()].as_slice()));
    ui.wait_for(|ui| ui.app.line("lab").is_some_and(|l| l.state == State::On));

    // Another folder on the same server uses the same connection.
    ui.app.run(&ctx, Command::ConnectServers);
    ui.settle();
    assert!(ui.sees("lab: Connected"), "{:?}", ui.nodes);
    ui.click("Open a folder on lab");
    let Some(Dialog::Server(door)) = &mut ui.app.dialog else { panic!() };
    assert_eq!((door.host.as_str(), door.stay), ("lab", None));
    door.folder = format!("{folder}/notes");
    ui.settle();
    ui.click("Connect");
    let line = ui.app.line("lab").unwrap().remote.clone();
    let shared = ui.app.all_workspaces().filter(|w| matches!(&w.machine, Machine::Ssh(r) if std::sync::Arc::ptr_eq(r, &line))).count();
    assert_eq!((ui.projects(), shared), (vec!["trial".to_owned(), "*notes".into()], 2));

    // A break is on show, and what is open there is read again after it.
    ui.app.pretend_held(&ctx, "lab", State::Away("ssh: connect to host lab port 22: Connection timed out".into()));
    ui.settle();
    assert!(ui.sees("On lab  ·  not connected") && ui.message() == "lab can't be reached. Chevron tries again by itself", "{}", ui.message());
    ui.make("trial/notes/new.md", "x\n");
    ui.app.pretend_held(&ctx, "lab", State::On);
    ui.frame(vec![]);
    assert_eq!(ui.message(), "lab is connected again");
    ui.wait_for(|ui| ui.sees("On lab") && ui.sees("new.md"));
    ui.app.pretend_held(&ctx, "lab", State::Needs("ana@lab: Permission denied (publickey,password).".into()));
    ui.app.run(&ctx, Command::ConnectServers);
    ui.settle();
    assert!(ui.sees("lab: Needs you") && ui.sees("lab did not let you in. Check the user name, and the password or the key."), "{:?}", ui.nodes);
    // The same news again is none.
    ui.app.pretend_held(&ctx, "lab", State::Needs("ana@lab: Permission denied (publickey,password).".into()));
    let held: Vec<String> = ui.log().iter().filter(|e| e.details().get("stays connected").is_some_and(|s| s == true)).map(|e| format!("{}: {} ({})", e.what, e.about, e.outcome)).collect();
    let expected = ["Connected to another computer: lab (Done)", "Lost the connection to another computer: lab (Failed)", "Connected to another computer: lab (Done)", "Connected to another computer: lab (Failed)"];
    assert_eq!(held, expected);
    ui.click("Try lab now");
    ui.wait_for(|ui| ui.sees("lab: Connected"));
    ui.click("Done");
    ui.app.clear_desk();

    // The next day.
    let start = |steady: bool| {
        let mut again = Ui::empty();
        again.app.servers.pretend = Some(|host| crate::ssh::fake(host).ok_or("no shell".into()));
        again.app.settings.steady = if steady { vec!["lab".into()] } else { vec![] };
        let ctx = again.ctx.clone();
        again.app.keep_servers(&ctx);
        again.app.keep_safe(&ctx, &keep);
        again.app.open_last(&ctx);
        again.settle();
        again
    };
    let mut again = start(true);
    assert_eq!((again.projects(), again.app.host()), (vec!["trial".to_owned(), "*notes".into()], Some("lab")));
    assert!(again.sees("new.md"));
    again.click("trial");
    assert!(again.sees("plot.R"));
    // What is open goes on when it is switched off, but does not come back any more.
    again.app.run(&again.ctx.clone(), Command::ConnectServers);
    again.settle();
    again.click("Stay connected to lab");
    assert!(again.app.settings.steady.is_empty() && again.app.line("lab").is_none());
    again.click("Done");
    again.click("plot.R");
    assert_eq!(again.text(), "x <- 1\nx\n");
    again.app.clear_desk();
    assert_eq!(start(false).app.host(), None);
}

#[test]
fn projects_here_and_on_a_server_keep_their_places() {
    let Some(mut ui) = Ui::with_a_server() else { return };
    let (ctx, keep) = (ui.ctx.clone(), ui.dir.0.join("keep"));
    ui.app.keep_safe(&ctx, &keep);
    ui.app.settings.steady = vec!["lab".into()];
    ui.app.keep_servers(&ctx);
    ui.make("one/a.txt", "");
    ui.make("two/b.txt", "");
    ui.app.open_folder(&ctx, ui.at("one"));
    ui.settle();
    ui.app.return_to(&ctx, crate::server::Spot { host: "lab".into(), folder: ui.there("trial") });
    ui.settle();
    ui.app.open_folder(&ctx, ui.at("two"));
    ui.settle();
    ui.app.clear_desk();
    for steady in [true, false] {
        let mut again = Ui::empty();
        again.app.servers.pretend = ui.app.servers.pretend;
        again.app.settings.steady = if steady { vec!["lab".into()] } else { vec![] };
        let ctx = again.ctx.clone();
        again.app.keep_servers(&ctx);
        again.app.keep_safe(&ctx, &keep);
        again.app.open_last(&ctx);
        again.settle();
        assert_eq!(again.projects(), if steady { vec!["one", "trial", "*two"] } else { vec!["one", "*two"] });
    }
}

#[test]
fn github_is_connected_with_the_key_of_this_computer() {
    let mut ui = Ui::with_server();
    let ctx = ui.ctx.clone();
    let _place = ui.keep_a_log();
    ui.make("ssh/config", "");
    ui.app.servers.config = Some(ui.dir.0.join("ssh/config"));
    ui.app.hubs.pretend = Some(|hub| if hub.host == "git.example.org" { Ok("ana-reyes".into()) } else { Err(format!("{}@{}: Permission denied (publickey).", hub.user, hub.host)) });
    ui.size = vec2(1280.0, 1000.0);
    ui.app.run(&ctx, Command::ShowIntegrations);
    ui.settle();
    ui.click("GitHub");
    assert!(ui.sees("Make a Key…"), "{:?}", ui.nodes);
    ui.make("ssh/id_ed25519", "PRIVATE");
    ui.make("ssh/id_ed25519.pub", "ssh-ed25519 AAAA ana\n");
    ui.app.run(&ctx, Command::ConnectGithub);
    ui.settle();
    ui.click("Copy id_ed25519");
    assert!(ui.sees("The key of this computer") && ui.message().starts_with("The public half of your key is copied"));
    for (typed, says) in [("nonsense", "Enter the server the way it stands in the browser, such as github.com or github.example.org."), ("code.example.org", "code.example.org does not know the key of this computer yet. Add it there, and try again.")] {
        let Some(Dialog::Github(joining)) = &mut ui.app.dialog else { panic!() };
        joining.host = typed.into();
        ui.settle();
        ui.click("Connect");
        assert!(ui.sees(says), "{:?}", ui.nodes);
        assert!(ui.app.settings.hubs.is_empty());
    }
    let Some(Dialog::Github(joining)) = &mut ui.app.dialog else { panic!() };
    joining.host = "https://git.example.org/".into();
    ui.settle();
    ui.click("Connect");
    assert!(ui.sees("git.example.org: Connected as ana-reyes"), "{:?}", ui.nodes);
    assert_eq!(ui.app.settings.github.as_deref(), Some("git.example.org"), "team/project is enough from now on");
    let with_key: Vec<String> = ui.logged("Settings").into_iter().filter(|e| e.contains("GitHub")).collect();
    assert_eq!(with_key, ["Connected GitHub with a key: code.example.org (Ana, Failed)", "Connected GitHub with a key: git.example.org (Ana, Done)"]);
    ui.click("Done");

    // A project comes over SSH, and goes back that way.
    let mut git = ui.app.git().unwrap();
    crate::git::tests::over_pretend_ssh(&mut git, &ui.dir);
    git.hubs.clear();
    ui.app.repo.git = Some(Some(git));
    let draft = crate::project::Draft { address: "team/flu-watch".into(), ..crate::repo::draft_from_github() };
    ui.app.create_project(&ctx, draft);
    ui.settle();
    ui.make("Projects/flu-watch/app.R", "one\nmine\nthree\n");
    ui.app.run(&ctx, Command::ShowGit);
    ui.settle();
    ui.app.repo.message = "Mine".into();
    ui.settle();
    ui.click("Commit 1 File");
    ui.click("Push 1");
    assert_eq!(ui.message(), "Everything is on git.example.org/team/flu-watch");
    ui.click("Pull");
    let asked = ui.disk("asked.txt");
    assert_eq!(asked.lines().map(|l| l.split(' ').nth(1).unwrap()).collect::<Vec<_>>(), ["git-upload-pack", "git-receive-pack", "git-upload-pack"], "{asked}");
    assert!(asked.lines().all(|l| l.starts_with("git@git.example.org ")));

    ui.app.run(&ctx, Command::ConnectGithub);
    ui.settle();
    ui.click("Disconnect git.example.org");
    assert!(ui.app.settings.hubs.is_empty() && ui.sees("The key of this computer"));
}

#[test]
fn agents_use_models_from_foundry() {
    use crate::foundry::{Joining, NAME};
    let mut ui = Ui::with_worker(|_, _, _| {});
    let _place = ui.keep_a_log();
    let ctx = ui.ctx.clone();
    ui.app.foundry.pretend = Some(|f, key| match key {
        Some("right") | None => Ok(()),
        Some(_) => Err(format!("{} does not accept this key.", f.resource)),
    });
    ui.app.run(&ctx, Command::ShowIntegrations);
    ui.settle();
    ui.click(NAME);
    let fill = |ui: &mut Ui, change: &dyn Fn(&mut Joining)| {
        let Some(Dialog::Foundry(joining)) = &mut ui.app.dialog else { panic!("{:?}", ui.nodes) };
        change(joining);
        ui.settle();
        ui.click("Connect");
    };
    let wrong: [(&dyn Fn(&mut Joining), &str); 4] = [
        (&|j| (j.resource, j.claude) = ("https://models.example.org".into(), "flu-claude".into()), "Enter the name of the resource, or its address, such as https://my-resource.services.ai.azure.com."),
        (&|j| (j.resource, j.claude) = ("https://flu-models.services.ai.azure.com/api/projects/flu".into(), "--help".into()), "“--help” is no name for a deployment. It has only letters, digits, hyphens, dots and underscores."),
        (&|j| (j.claude, j.copilot) = (String::new(), "team-gpt".into()), "GitHub Copilot needs a key. Only Claude Code can use your Microsoft account."),
        (&|j| (j.claude, j.key) = ("flu-claude".into(), "wrong".into()), "flu-models does not accept this key."),
    ];
    for (change, says) in wrong {
        fill(&mut ui, change);
        assert!(ui.sees(says), "{says}: {:?}", ui.nodes);
        assert!(ui.app.settings.foundry.is_none());
    }
    ui.app.settings.inside = vec![Agent::Claude];
    fill(&mut ui, &|j| (j.key, j.copilot) = ("right".into(), String::new()));
    assert_eq!(ui.message(), "Claude Code uses Microsoft Foundry from now on");
    let foundry = ui.app.settings.foundry.clone().unwrap();
    assert_eq!((foundry.resource.as_str(), foundry.key(), foundry.by_account), ("flu-models", Ok(Some("right".into())), false));
    assert!(!serde_json::to_string(&ui.app.settings).unwrap().contains("right"), "the settings are a file, and the key is not in there");
    assert!(crate::integrations::keys(&ui.app.settings).contains(&"right".to_owned()), "nothing with this key leaves");
    assert!(ui.app.foundry_for(Agent::Claude).is_some() && ui.app.foundry_for(Agent::Copilot).is_none());

    ui.ask("Which models?");
    ui.answered();
    let entries = ui.log();
    let connected: Vec<&str> = entries.iter().filter(|e| e.what == "Connected Microsoft Foundry").map(|e| e.outcome.as_str()).collect();
    assert_eq!(connected, ["Failed", "Done"], "a key that does not work is on record, too");
    let asked = entries.iter().find(|e| e.what == "Asked an agent").unwrap();
    assert_eq!(asked.details()["models from"], "flu-claude in Microsoft Foundry (flu-models)");
    assert!(!format!("{entries:?}").contains("right\"") && !format!("{entries:?}").contains("wrong"), "the keys are not: {entries:?}");

    // The key stays where it is unless somebody types another one, and only for this resource.
    ui.app.run(&ctx, Command::ConnectFoundry);
    ui.settle();
    let Some(Dialog::Foundry(joining)) = &mut ui.app.dialog else { panic!() };
    assert!(joining.has_key() && joining.key.is_empty());
    joining.small = "flu-quick".into();
    ui.settle();
    ui.click("Save");
    let next = ui.app.settings.foundry.clone().unwrap();
    assert_eq!((next.version, next.small.as_str(), next.key()), (foundry.version + 1, "flu-quick", Ok(Some("right".into()))));
    ui.app.run(&ctx, Command::ConnectFoundry);
    let Some(Dialog::Foundry(joining)) = &mut ui.app.dialog else { panic!() };
    joining.resource = "other-models".into();
    assert!(!joining.has_key());
    ui.settle();
    ui.click("Save");
    let next = ui.app.settings.foundry.clone().unwrap();
    assert!(next.by_account && next.key() == Ok(None) && crate::web::key_for(NAME, "flu-models").is_none(), "the old key is gone");

    // Agents that are on show where their models are.
    ui.app.outside.links = vec![crate::connect::Link { client: crate::connect::Client::Claude, program: Some("claude".into()), state: crate::connect::State::Off }];
    ui.app.dialog = Some(Dialog::Agents);
    ui.settle();
    assert!(ui.sees("Uses flu-claude in Microsoft Foundry, not your own account"), "{:?}", ui.nodes);
    ui.click(NAME);
    ui.click("Disconnect");
    assert_eq!(ui.message(), "Agents use your own accounts again");
    assert!(ui.app.settings.foundry.is_none() && crate::web::key_for(NAME, "other-models").is_none());
}

#[test]
fn an_agent_starts_again_when_its_models_move() {
    let mut ui = Ui::with_worker(|_, _, _| {});
    // Each start asks where the models are, as the real one does.
    let start = ui.app.agents.start.take().unwrap();
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = count.clone();
    ui.app.agents.start = Some(Box::new(move |app, ctx, agent, place, token| {
        counted.set(counted.get() + 1);
        let mut worker = start(app, ctx, agent, place, token)?;
        worker.foundry = app.foundry_for(agent).cloned();
        Ok(worker)
    }));
    ui.ask("One");
    ui.wait_for(|ui| !ui.app.agents.working());
    ui.ask("Two");
    ui.wait_for(|ui| !ui.app.agents.working());
    assert_eq!(count.get(), 1, "it only rested");
    let mut foundry = crate::foundry::Foundry { resource: "flu-models".into(), by_account: true, claude: "flu-claude".into(), ..Default::default() };
    for (question, starts) in [("Three", 2), ("Four", 2)] {
        ui.app.settings.foundry = Some(foundry.clone());
        ui.ask(question);
        ui.wait_for(|ui| !ui.app.agents.working());
        assert_eq!(count.get(), starts, "{question}");
    }
    assert!(ui.sees("Uses flu-claude in Microsoft Foundry"), "{:?}", ui.nodes);
    foundry.version += 1;
    ui.app.settings.foundry = Some(foundry);
    ui.ask("Five");
    ui.wait_for(|ui| !ui.app.agents.working());
    ui.app.settings.foundry = None;
    ui.ask("Six");
    ui.wait_for(|ui| !ui.app.agents.working());
    assert_eq!(count.get(), 4, "another key, and then none of it");
}

#[test]
fn smoke_foundry_at_every_size() {
    let mut ui = Ui::new();
    let long = "x".repeat(300);
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
        ui.size = size;
        for there in [false, true] {
            ui.app.settings.foundry = there.then(|| crate::foundry::Foundry { resource: long.clone(), claude: long.clone(), copilot: long.clone(), ..Default::default() });
            for (busy, trouble) in [(false, None), (true, None), (false, Some("word ".repeat(200) + "\n\n" + &long))] {
                ui.app.dialog = Some(Dialog::Foundry(crate::foundry::Joining { resource: long.clone(), claude: long.clone(), copilot: long.clone(), busy, trouble, ..Default::default() }));
                ui.settle();
            }
            ui.app.dialog = Some(Dialog::Agents);
            ui.settle();
        }
        ui.app.dialog = None;
    }
}

#[test]
fn smoke_connecting_servers_and_github_at_every_size() {
    use crate::steady::State;
    let Some(mut ui) = Ui::with_a_server() else { return };
    let ctx = ui.ctx.clone();
    let long = format!("server-{}", "x".repeat(300));
    ui.app.servers.pretend = Some(|host| crate::ssh::fake(host).ok_or("no shell".into()));
    ui.app.settings.steady = vec!["lab".into(), long.clone(), "third".into()];
    ui.app.settings.servers = (0..8).map(|n| crate::server::Spot { host: format!("before{n}"), folder: "/srv/".repeat(80) }).collect();
    ui.app.keep_servers(&ctx);
    let why = "word ".repeat(200);
    let hub = |host: &str| crate::hub::Hub { host: host.into(), user: "git".into(), account: "a".repeat(200) };
    let key = |name: &str| crate::hub::Key { name: name.into(), kind: "Ed25519", line: "ssh-ed25519 x".into() };
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
        ui.size = size;
        ui.app.pretend_held(&ctx, "lab", State::Away(why.clone()));
        ui.app.pretend_held(&ctx, &long, State::Needs(why.clone()));
        ui.app.run(&ctx, Command::ConnectServers);
        ui.settle();
        assert_eq!(ui.app.known_servers().len(), 11);
        for hubs in [vec![], vec![hub("github.com"), hub(&long)]] {
            ui.app.settings.hubs = hubs;
            for (adding, busy, keys, trouble) in [(false, false, vec![], None), (true, true, vec![key("id_ed25519"), key(&long)], Some(why.clone()))] {
                ui.app.dialog = Some(Dialog::Github(crate::hub::Joining { host: long.clone(), adding, keys, busy, trouble }));
                ui.settle();
            }
        }
        ui.app.dialog = None;
    }
}

#[test]
fn unknown_servers_need_a_yes() {
    let mut ui = Ui::new();
    let text = "The authenticity of host 'lab (10.0.0.7)' can't be established.\nED25519 key fingerprint is SHA256:abc.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
    let answer = ssh_asks(&mut ui, "one", text);
    assert!(ui.sees("Do You Trust This Server?"));
    assert!(ui.sees("The authenticity of host 'lab (10.0.0.7)' can't be established.\nED25519 key fingerprint is SHA256:abc."));
    ui.press(Modifiers::NONE, Key::Enter);
    assert!(answer.try_recv().is_err(), "a key press is not enough");
    ui.click("Trust and Connect");
    assert_eq!(answer.try_recv().unwrap().as_deref(), Some("yes"));
}

#[test]
fn pages_from_a_server_survive_a_crash_without_one() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    let home = ui.dir.0.join("home");
    ui.app.keep_safe(&ui.ctx.clone(), &home);
    ui.click("plot.R");
    ui.go(0);
    ui.typing("# mine ");
    ui.app.tend(&ui.ctx.clone());
    std::thread::sleep(Duration::from_millis(1100));
    ui.app.tend(&ui.ctx.clone());
    let trial = ui.dir.0.join("trial/plot.R");
    // The window is gone without closing. The next one has the page, but no place for it.
    ui.app = App::new(Settings::default());
    ui.app.keep_safe(&ui.ctx.clone(), &home);
    ui.settle();
    assert_eq!(ui.text(), "# mine x <- 1\nx\n");
    assert!(ui.message().ends_with("plot.R from lab"), "{}", ui.message());
    assert!(ui.app.active_doc().unwrap().path.is_none() && ui.app.active_doc().unwrap().dirty);
    assert_eq!(fs::read_to_string(trial).unwrap(), "x <- 1\nx\n");
}

// ---- Going through code step by step

const STEPS: &str = "def outer(x):\n    y = x + 1\n    return y\n\nouter(1)\n";

impl Ui {
    fn points(&self) -> Vec<(usize, &str)> {
        self.app.debugging.files.iter().flat_map(|f| f.points.iter().map(|p| (p.line, p.condition.as_str()))).collect()
    }

    /// The middle of the margin beside a line, which has no text of its own.
    fn margin(&mut self, line: usize) -> egui::Pos2 {
        let at = crate::editing::char_of_line(&self.text(), line);
        let spot = self.spot(at);
        pos2(self.ctx.read_response(editor::id(self.app.active_doc().unwrap())).unwrap().rect.left() - 40.0, spot.y)
    }

    fn right_click(&mut self, pos: egui::Pos2) {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    /// The line that is marked as the one where code waits.
    fn waits_at(&mut self) -> Option<usize> {
        self.app.active_doc()?;
        let doc = self.app.docs.iter().find(|d| Some(d.id) == self.app.active)?;
        self.app.paused_line(doc).map(|p| p.0 + 1)
    }
}

#[test]
fn breakpoints_are_set_in_the_margin_and_stay_with_their_lines() {
    let mut ui = Ui::new();
    ui.make("steps.py", STEPS);
    ui.open("steps.py");
    let at = ui.margin(1);
    ui.click_at(at);
    assert_eq!(ui.points(), [(1, "")]);
    assert!(ui.sees("Breakpoint at Line 2"));
    ui.typing("# ");
    assert!(ui.text().starts_with("# def"), "the keyboard stays on the page");
    ui.press(Modifiers::NONE, Key::Home);
    ui.press(Modifiers::NONE, Key::Enter);
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.points(), [(3, "")], "it moves down with its line");
    let third = crate::editing::char_of_line(&ui.text(), 4);
    ui.go(third);
    ui.press(Modifiers::NONE, Key::F9);
    assert_eq!(ui.points(), [(3, ""), (4, "")]);
    ui.press(Modifiers::NONE, Key::F9);
    ui.click("Breakpoint at Line 4");
    assert!(ui.points().is_empty(), "a second time removes it");
    // Text files have none.
    ui.open("notes.txt");
    ui.press(Modifiers::NONE, Key::F9);
    assert_eq!((ui.points().len(), ui.message()), (0, "Breakpoints work in R and Python files"));
}

#[test]
fn a_breakpoint_can_have_a_condition() {
    let mut ui = Ui::new();
    ui.make("steps.py", STEPS);
    ui.open("steps.py");
    let at = ui.margin(1);
    ui.click_at(at);
    ui.right_click(at);
    ui.click("When to Pause…");
    ui.typing("x > 1");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.points(), [(1, "x > 1")]);
    assert!(ui.app.dialog.is_none());
    ui.press(Modifiers::SHIFT, Key::F9);
    ui.typing("!");
    ui.press(Modifiers::NONE, Key::Escape);
    assert_eq!(ui.points(), [(0, ""), (1, "x > 1")], "a new one without a condition, as the question was not answered");
    ui.right_click(at);
    ui.click("Remove Breakpoint");
    ui.app.run(&ui.ctx.clone(), Command::ClearBreakpoints);
    assert!(ui.points().is_empty());
}

#[test]
fn breakpoints_come_back_with_their_project() {
    let mut ui = Ui::new();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.make("steps.py", STEPS);
    ui.open("steps.py");
    let at = ui.margin(1);
    ui.click_at(at);
    ui.app.clear_desk();
    let root = ui.dir.0.to_string_lossy().into_owned();
    let steps = ui.dir.0.join("steps.py").to_string_lossy().into_owned();
    ui.write("steps.py", &format!("{STEPS}# one more line\n"));
    let mut again = Ui::empty();
    again.app.settings.reopen = false;
    again.app.keep_safe(&again.ctx.clone(), &keep);
    again.app.open_folder(&again.ctx.clone(), root);
    again.settle();
    assert!(again.app.docs.is_empty());
    let open = |ui: &mut Ui| {
        ui.app.open_at(&ui.ctx.clone(), steps.clone(), None);
        ui.settle();
    };
    open(&mut again);
    assert!(again.sees("Breakpoint at Line 2"));
    // A file that has become shorter loses those beyond its end.
    again.app.debugging.files[0].points.push(crate::debug::Breakpoint { line: 99, condition: String::new() });
    again.ctrl(Key::W);
    open(&mut again);
    assert_eq!(again.points(), [(1, "")]);
}

#[test]
fn code_can_be_gone_through_step_by_step() {
    let mut ui = Ui::new();
    ui.echo(Language::Python, "steps.py", STEPS);
    let at = ui.margin(1);
    ui.click_at(at);
    ui.press(Modifiers::NONE, Key::F5);
    ui.finish();
    assert!(ui.app.sessions[0].busy() && !ui.app.code_is_running(), "it waits");
    assert_eq!(ui.waits_at(), Some(2));
    assert_eq!(ui.cursor(), crate::editing::char_of_line(STEPS, 1)..crate::editing::char_of_line(STEPS, 1));
    ui.wait_for(|ui| ui.sees("Variable inside"));
    ui.press(Modifiers::NONE, Key::F10);
    ui.finish();
    assert_eq!(ui.waits_at(), Some(3));
    // The function that called this one has other variables.
    ui.click("Look at line 5 of steps.py");
    ui.finish();
    ui.wait_for(|ui| ui.sees("Variable outside"));
    assert_eq!(ui.waits_at(), Some(5));
    // Code at the prompt runs in the middle of it.
    ui.app.results.focus = true;
    ui.settle();
    ui.typing("y");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.finish();
    assert_eq!(ui.printed(), ["before\n", "part <y>"]);
    assert!(ui.app.sessions[0].paused.is_some());
    ui.click("Step Into");
    ui.finish();
    ui.click("Continue");
    ui.finish();
    assert_eq!(ui.printed(), ["before\n", "part <y>", "after\n"], "the rest comes after what was asked in the meantime");
    assert!(ui.sees("Run File") && !ui.sees("Continue") && ui.waits_at().is_none());
    assert_eq!(ui.app.sessions[0].runs.len(), 3);
}

#[test]
fn a_paused_program_can_be_stopped_in_both_languages() {
    for (language, name) in [(Language::Python, "steps.py"), (Language::R, "steps.R")] {
        let mut ui = Ui::new();
        ui.echo(language, name, STEPS);
        ui.press(Modifiers::NONE, Key::F11);
        ui.finish();
        assert_eq!(ui.waits_at(), Some(2));
        ui.app.sessions[0].runs[0].output.clear();
        ui.ctrl(Key::Period);
        ui.finish();
        assert!(!ui.app.sessions[0].busy() && ui.app.sessions[0].is_open(), "the session and its variables stay");
        assert_eq!(ui.printed(), ["Stopped"]);
        ui.ctrl(Key::Enter);
        ui.finish();
        assert_eq!(ui.printed().len(), 2, "and it goes on being useful");
    }
}

#[test]
fn an_error_pauses_where_it_happened() {
    let mut ui = Ui::new();
    ui.echo(Language::Python, "steps.py", "def fail(x):\n    return x / 0\n\n\nfail(1)\n");
    ui.press(Modifiers::NONE, Key::F5);
    ui.finish();
    assert_eq!(ui.waits_at(), Some(2));
    assert!(ui.sees("Continue") && !ui.sees("Step Over"), "there is nothing to go through after an error");
    assert_eq!(ui.printed(), ["before\n", "it broke"]);
    ui.press(Modifiers::NONE, Key::F5);
    ui.finish();
    assert!(!ui.app.sessions[0].busy());
}

#[test]
fn only_code_files_can_be_debugged() {
    let mut ui = Ui::new();
    ui.echo(Language::Python, "report.qmd", "# Title\n\n```{python}\n1\n```\n");
    ui.go(20);
    ui.press(Modifiers::NONE, Key::F5);
    assert!(ui.message().starts_with("Reports can't be debugged"), "{}", ui.message());
    ui.open("notes.txt");
    ui.press(Modifiers::NONE, Key::F5);
    assert_eq!(ui.message(), "Only R, Python and Rust files can run");
    // Without a program to choose from yet, the first line still counts once there is one.
    assert!(ui.app.sessions[0].runs.is_empty());
}

#[test]
fn a_breakpoint_in_another_file_opens_it() {
    let mut ui = Ui::new();
    ui.make("other.py", "a = 1\nb = 2\nc = 3\n");
    let other = ui.dir.0.join("other.py").to_string_lossy().into_owned();
    ui.echo(Language::Python, "steps.py", STEPS);
    ui.press(Modifiers::NONE, Key::F5);
    ui.finish();
    ui.app.sessions[0].paused.as_mut().unwrap().frames[0].path = other.clone();
    ui.app.sessions[0].pauses += 1;
    ui.settle();
    assert_eq!(ui.titles(), ["steps.py", "other.py"]);
    assert_eq!((ui.app.active_doc().unwrap().path.clone(), ui.waits_at()), (Some(other), Some(2)));
    ui.click("Look at line 5 of steps.py");
    assert_eq!(ui.waits_at(), Some(5));
}

// ---- Checks before the review

/// What the pretend programs were asked, as the first line and the name of the language.
type Asked = std::sync::Arc<std::sync::Mutex<Vec<(Language, String)>>>;

impl Ui {
    /// A project with tests, and programs that only pretend. In code, “mistake” cannot be read. Each line of the test
    /// file is a test, and it fails if the code has the same line.
    fn with_checks() -> (Self, Asked) {
        let mut ui = Self::new();
        let program = if cfg!(windows) { "Tools/python.exe" } else { "Tools/python3" };
        ui.make(program, "not a program");
        ui.make("count.py", "one\n");
        ui.make("tests/test_count.py", "two\nthree\n");
        ui.make("visits.csv", "name\n");
        let root = ui.dir.0.to_string_lossy().into_owned();
        ui.app.settings.use_program(Language::Python, &root, &ui.at(program));
        ui.app.checks.folder = Some(ui.dir.0.join("Copies"));
        let asked = Asked::default();
        let jobs = asked.clone();
        ui.app.checks.runner = Some(std::sync::Arc::new(move |job, brake, hear| {
            jobs.lock().unwrap().push((job.language, job.lines[0].clone()));
            let Some(copy) = &job.copy else {
                for line in job.lines.iter().filter(|l| l.contains("mistake")) {
                    hear(&format!("wrong\t{}\t1\tthis makes no sense", line.split('\t').next().unwrap()));
                }
                return Ok(());
            };
            hear("tool\tpretend 1.0");
            let code = std::fs::read_to_string(copy.join("count.py")).unwrap();
            for (i, line) in std::fs::read_to_string(copy.join("tests/test_count.py")).unwrap().lines().enumerate() {
                let failed = code.contains(line) || line == "data" && !copy.join("visits.csv").exists();
                hear(&format!("test\t{}\ttest {line}\ttests/test_count.py\t{}\texpected something else", if failed { "failed" } else { "passed" }, i + 1));
            }
            while code.contains("forever") && !brake.is_pulled() {
                std::thread::sleep(Duration::from_millis(2));
            }
            if code.contains("breaks") { Err("ValueError: Mira Holm has no such week".into()) } else { Ok(()) }
        }));
        (ui, asked)
    }

    fn sees_part(&self, part: &str) -> bool {
        self.nodes.iter().any(|(l, _)| l.contains(part))
    }

    /// Something that an agent outside proposes for the file with code, and the page that shows it.
    fn count_becomes(&mut self, text: &str) {
        let root = self.dir.0.to_string_lossy().into_owned();
        self.letter(&root, What::File { name: "count.py".into(), text: text.into() });
        self.app.run(&self.ctx.clone(), Command::ReviewChanges);
        self.settle();
    }

    fn noted(&self) -> Option<String> {
        self.app.outside.mailbox.as_ref().unwrap().all().pop().unwrap().checks
    }
}

#[test]
fn tests_run_on_a_copy_and_only_after_a_click() {
    let (mut ui, asked) = Ui::with_checks();
    ui.count_becomes("one and a half\n");
    ui.wait_for(|ui| ui.sees("Not tested yet."));
    assert_eq!(*asked.lock().unwrap(), [(Language::Python, "syntax".to_owned())], "reading is all that happens by itself");
    assert_eq!(ui.noted(), None);
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("All 2 tests pass with this change."));
    assert_eq!(ui.disk("count.py"), "one\n", "nothing is saved before the user says so");
    assert_eq!(ui.noted().as_deref(), Some("All 2 tests pass with this change."));
    ui.click("Accept count.py");
    assert_eq!(ui.disk("count.py"), "one and a half\n");
    assert!(ui.sees("All 2 tests pass with this change."), "that still holds");
}

#[test]
fn failures_are_shown_and_go_back_to_the_agent() {
    let (mut ui, _) = Ui::with_checks();
    ui.write("count.py", "one\nthree\n");
    ui.count_becomes("one\ntwo\nthree\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("1 of 2 tests fails because of this change, and 1 failed before."));
    assert!(ui.sees("test two") && ui.sees("test three"));
    let note = ui.noted().unwrap();
    assert!(note.contains("Fails: test two (tests/test_count.py:1)") && !note.contains("test three") && !note.contains("expected something"), "{note}");
    ui.click("Copy for Claude Code");
    assert!(ui.copied.contains("test two (tests/test_count.py:1)\n  expected something else") && !ui.copied.contains("test three"), "{}", ui.copied);
    // A new proposal is not tested yet.
    ui.count_becomes("one\n2\nthree\n");
    ui.wait_for(|ui| ui.sees("Not tested yet."));
    assert!(!ui.sees("test two"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("Nothing new fails. 1 of 2 tests failed before, too."));
    assert!(!ui.sees("Copy for Claude Code"), "that is not the agent's fault");
    ui.click("test_count.py, line 2");
    assert_eq!(ui.app.active_doc().unwrap().title(), "test_count.py");
}

#[test]
fn tests_are_kept_in_until_the_user_gives_them_access() {
    use std::sync::{Arc, Mutex};
    let (mut ui, _) = Ui::with_checks();
    let inner = ui.app.checks.runner.clone().unwrap();
    let rooms: Arc<Mutex<Vec<bool>>> = Arc::default();
    let seen = Arc::clone(&rooms);
    ui.app.checks.runner = Some(Arc::new(move |job, brake, hear| {
        if job.copy.is_some() {
            seen.lock().unwrap().push(job.room.is_some());
        }
        inner(job, brake, hear)
    }));
    ui.count_becomes("two\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("1 of 2 tests fails with this change."));
    let can = crate::locked::CAN;
    assert_eq!(rooms.lock().unwrap().drain(..).collect::<Vec<_>>(), [can, can], "also when it looks what failed before");
    let line = "The tests ran without the network, and with no files but a copy of the project.";
    assert_eq!(ui.noted().unwrap().contains(line), can);
    assert_eq!(ui.sees("Give Them Access"), can);
    if !can {
        return assert!(!ui.sees("Keep Them In"), "nobody is promised what this computer cannot do");
    }
    ui.click("Give Them Access");
    ui.wait_for(|ui| ui.sees("Keep Them In"));
    assert!(ui.app.settings.unlocked.len() == 1 && !ui.sees("Give Them Access"));
    assert_eq!(rooms.lock().unwrap().drain(..).collect::<Vec<_>>(), [false, false]);
    assert!(!ui.noted().unwrap().contains(line));
    ui.click("Keep Them In");
    ui.wait_for(|ui| ui.sees("Give Them Access"));
    assert!(ui.app.settings.unlocked.is_empty() && rooms.lock().unwrap().iter().all(|r| *r));
    // Tests that pass need nothing else, so there is nothing to ask.
    ui.count_becomes("one and a half\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("All 2 tests pass with this change."));
    assert!(!ui.sees("Give Them Access") && !ui.sees("Keep Them In"));
}

#[test]
fn an_agent_in_the_window_is_asked_to_correct_its_work() {
    let (mut ui, _) = Ui::with_checks();
    ui.ask("Count better");
    ui.propose("count.py", "two\n");
    ui.app.hear(&ui.ctx.clone(), 1, Message::Done);
    ui.ctrl(Key::R);
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("1 of 2 tests fails with this change."));
    ui.click("Ask Claude Code to Correct It");
    assert!(ui.app.agents.draft.starts_with("These tests fail with your change:\n\ntest two (tests/test_count.py:1)\n  expected something else"), "{}", ui.app.agents.draft);
    assert_eq!(ui.app.agents.outbox.len(), 1, "the user reads it first");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.app.agents.outbox.len(), 2);
}

#[test]
fn tests_can_run_by_themselves_in_a_project() {
    let (mut ui, asked) = Ui::with_checks();
    ui.count_becomes("1\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("Always Run"));
    ui.click("Always Run");
    assert_eq!(ui.app.settings.tested.len(), 1);
    ui.count_becomes("2\ntwo\n");
    ui.wait_for(|ui| ui.sees("1 of 2 tests fails with this change."));
    ui.click("Ask First");
    asked.lock().unwrap().clear();
    ui.count_becomes("3\n");
    ui.wait_for(|ui| ui.sees("Not tested yet."));
    ui.wait_for(|_| !asked.lock().unwrap().is_empty());
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn code_that_cannot_be_read_is_said_at_once() {
    let (mut ui, _) = Ui::with_checks();
    ui.count_becomes("a mistake\n");
    ui.wait_for(|ui| ui.sees("count.py has a mistake in it."));
    assert_eq!(ui.noted().as_deref(), Some("count.py cannot be read: line 1, this makes no sense"));
    ui.count_becomes("fine\n");
    ui.wait_for(|ui| !ui.sees("count.py has a mistake in it.") && ui.sees("Not tested yet."));
    ui.wait_for(|ui| ui.noted().is_none());
}

#[test]
fn hidden_characters_in_a_proposal_are_said_and_marked() {
    let (mut ui, _) = Ui::with_checks();
    ui.ask("Count better");
    ui.propose("count.py", "one\nadmin\u{200b} = 1 # \u{202e}\n");
    ui.app.hear(&ui.ctx.clone(), 1, Message::Done);
    assert!(ui.sees("count.py has hidden characters in it."), "in the column, before anybody opens the review");
    ui.ctrl(Key::R);
    ui.wait_for(|ui| ui.sees("Run Tests"));
    assert!(ui.sees("count.py has hidden characters in it.") && ui.sees("count.py, line 2"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("All 2 tests pass with this change."));
    assert!(ui.sees("count.py has hidden characters in it."), "passing tests do not take it back");
    ui.click("Ask Claude Code to Correct It");
    let draft = &ui.app.agents.draft;
    assert!(draft.starts_with("Your change has characters in it that don't show:\n\ncount.py, line 2: 2 hidden characters: U+200B, U+202E"), "{draft}");
    assert!(crate::agent::hidden(&draft.replace('\n', " ")).is_empty(), "they are named, not repeated");
    // It is gone with the next proposal, or once the user has decided.
    ui.app.agents.draft.clear();
    ui.propose("count.py", "one\nadmin = 1\n");
    assert!(!ui.sees("count.py has hidden characters in it."));
    ui.propose("count.py", "one\nadmin\u{2060} = 1\n");
    assert!(ui.sees("count.py has hidden characters in it."));
    ui.click("Reject count.py");
    assert!(!ui.sees("count.py has hidden characters in it."));
}

#[test]
fn data_only_goes_into_the_copy_if_the_user_says_so() {
    let (mut ui, _) = Ui::with_checks();
    ui.write("tests/test_count.py", "data\n");
    ui.count_becomes("1\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees_part("The copy does not have"));
    assert!(ui.app.agents.tasks[0].checks.tests.as_ref().unwrap().left_out.contains(&"visits.csv".to_owned()));
    ui.click("Copy These Too");
    ui.wait_for(|ui| ui.sees("The only test passes with this change."));
    assert_eq!(ui.app.settings.copied.len(), 1);
    assert_eq!(std::fs::read_dir(ui.dir.0.join("Copies")).unwrap().count(), 0, "it does not stay there");
}

#[test]
fn running_tests_can_be_stopped() {
    let (mut ui, _) = Ui::with_checks();
    ui.count_becomes("forever\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("2 tests passed so far"));
    ui.click("Stop");
    assert!(ui.sees("You stopped the tests.") && ui.sees("Run Again"));
    ui.wait_for(|ui| std::fs::read_dir(ui.dir.0.join("Copies")).unwrap().count() == 0);
}

#[test]
fn the_audit_log_does_not_keep_why_tests_could_not_run() {
    let (mut ui, _) = Ui::with_checks();
    let _place = ui.keep_a_log();
    ui.count_becomes("breaks\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("The tests could not run."));
    assert!(ui.sees_part("Mira Holm"), "the page still says it");
    let entries = ui.log();
    let tested = entries.iter().find(|e| e.what == "Tested what an agent proposed").unwrap();
    assert_eq!(tested.details()["why"], "The tests could not run.");
    assert!(!entries.iter().any(|e| e.details.contains("Mira")), "the reason may quote data");
}

#[test]
fn what_runs_by_itself_is_said_before_it_is_accepted() {
    const SENTENCE: &str = "Some of this can run by itself once you accept it.";
    let (mut ui, _) = Ui::with_checks();
    ui.make("Cargo.toml", "[package]\nname = \"clinic-totals\"\n");
    ui.make("build.rs", "fn main() {}\n");
    ui.make("src/lib.rs", "pub fn totals() {}\n");
    let root = ui.dir.0.to_string_lossy().into_owned();
    ui.letter(&root, What::File { name: "build.rs".into(), text: "fn main() { println!(\"now\"); }\n".into() });
    ui.app.run(&ui.ctx.clone(), Command::ReviewChanges);
    ui.wait_for(|ui| ui.app.agents.tasks.iter().any(|t| t.checks.runs == ["build.rs"]));
    ui.settle();
    assert!(!ui.sees(SENTENCE), "nothing builds this project by itself");

    ui.app.settings.analyzed.push(root.clone());
    ui.settle();
    assert!(ui.sees(SENTENCE) && ui.sees_part("build.rs decides what runs when Rust builds this project."), "{:?}", ui.nodes);
    ui.app.settings.code_help = false;
    ui.settle();
    assert!(!ui.sees(SENTENCE), "no help, no builds");
    ui.app.settings.code_help = true;

    // Only the files that it is about are named, and only as long as they wait for an answer.
    ui.letter(&root, What::File { name: "Cargo.toml".into(), text: "[package]\nname = \"clinic-totals\"\nversion = \"0.2.0\"\n".into() });
    ui.letter(&root, What::File { name: "src/lib.rs".into(), text: "pub fn totals() -> u32 { 1 }\n".into() });
    ui.wait_for(|ui| ui.sees_part("build.rs and Cargo.toml decide what runs"));
    assert!(!ui.sees_part("src/lib.rs decide"));
    ui.click("Reject build.rs");
    assert!(ui.sees(SENTENCE) && ui.sees_part("Cargo.toml decides what runs"));
    ui.click("Accept Cargo.toml");
    ui.settle();
    assert!(!ui.sees(SENTENCE) && ui.sees("Not tested yet."), "{:?}", ui.nodes);
}

#[test]
fn a_rejected_list_of_packages_takes_no_warning_with_it() {
    let (mut ui, _) = Ui::with_checks();
    ui.make("Cargo.toml", "[package]\nname = \"clinic-totals\"\n");
    ui.make("build.rs", "fn main() {}\n");
    let root = ui.dir.0.to_string_lossy().into_owned();
    ui.app.settings.analyzed.push(root.clone());
    // With the first proposal, the second one would not run any more.
    ui.letter(&root, What::File { name: "Cargo.toml".into(), text: "[package]\nname = \"clinic-totals\"\nbuild = false\n".into() });
    ui.letter(&root, What::File { name: "build.rs".into(), text: "fn main() { println!(\"now\"); }\n".into() });
    ui.app.run(&ui.ctx.clone(), Command::ReviewChanges);
    ui.wait_for(|ui| ui.sees_part("Cargo.toml and build.rs decide what runs"));
    ui.click("Reject Cargo.toml");
    assert!(ui.sees_part("build.rs decides what runs"), "{:?}", ui.nodes);
}

#[test]
fn a_changed_test_is_pointed_out() {
    let (mut ui, _) = Ui::with_checks();
    let root = ui.dir.0.to_string_lossy().into_owned();
    ui.letter(&root, What::File { name: "tests/test_count.py".into(), text: "four\n".into() });
    ui.count_becomes("two\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    ui.click("Run Tests");
    ui.wait_for(|ui| ui.sees("The only test passes with this change."));
    assert!(ui.sees("Claude Code changed test_count.py as well, so look at it yourself."));
}

#[test]
fn the_user_chooses_the_program_for_the_tests() {
    let (mut ui, asked) = Ui::with_checks();
    let program = ui.app.settings.programs.pop().unwrap();
    ui.count_becomes("1\n");
    ui.wait_for(|ui| ui.sees("Run Tests"));
    assert!(asked.lock().unwrap().is_empty(), "nothing starts that the user has not agreed to");
    let path = serde_json::to_value(&program).unwrap()["path"].as_str().unwrap().to_owned();
    let answer = |ui: &mut Ui| {
        ui.wait_for(|ui| matches!(ui.app.dialog, Some(Dialog::Start(_))));
        let Some(Dialog::Start(starting)) = &mut ui.app.dialog else { panic!() };
        (starting.programs, starting.chosen) = (vec![path.clone()], 0);
        ui.settle();
    };
    ui.click("Run Tests");
    answer(&mut ui);
    assert!(ui.sees("Which Python should run the tests?"));
    ui.click("Cancel");
    // The same question for another reason runs no tests, although the user wanted some before.
    ui.app.find_programs(&ui.ctx.clone(), Language::Python, Vec::new());
    answer(&mut ui);
    assert!(ui.sees("Which Python should run your code?"));
    ui.click("Use This One");
    ui.wait_for(|ui| ui.app.dialog.is_none());
    assert!(ui.sees("Run Tests") && asked.lock().unwrap().iter().all(|(_, line)| !line.starts_with("tests")), "{:?}", asked.lock());

    ui.app.settings.programs.clear();
    ui.click("Run Tests");
    answer(&mut ui);
    ui.click("Use This One");
    ui.wait_for(|ui| ui.sees("All 2 tests pass with this change."));
}

#[test]
fn a_project_without_tests_is_left_in_peace() {
    let (mut ui, asked) = Ui::with_checks();
    std::fs::remove_file(ui.dir.0.join("tests/test_count.py")).unwrap();
    ui.count_becomes("1\n");
    ui.wait_for(|ui| ui.app.agents.tasks[0].checks.has_tests == Some(false));
    assert!(!ui.sees("Not tested yet.") && !ui.sees("Run Tests") && asked.lock().unwrap().len() == 1);
}

// ---- Requests

const ASKED: &str = "RQ-20261225-101500-3fa9";

impl Ui {
    /// A project in Chevron's folder is open, and the rules for requests are pretend.
    fn with_requests() -> (Self, crate::requests::tests::Pretend) {
        let mut ui = Self::empty();
        ui.make("Projects/Weekly Report/README.md", "# Weekly Report\n");
        ui.app.open_folder(&ui.ctx, ui.at("Projects/Weekly Report"));
        ui.settle();
        let rules = crate::requests::tests::Pretend::new(ui.dir.0.join("Requests"));
        ui.app.requests.ask = Some(rules.ask());
        ui.app.settings.name = Some("Sam Rivera".into());
        ui.app.show_requests(&ui.ctx.clone());
        ui.settle();
        (ui, rules)
    }

    /// Click something, wherever it is on a long page.
    fn click_below(&mut self, label: &str) {
        let size = std::mem::replace(&mut self.size, vec2(1280.0, 6000.0));
        self.settle();
        self.click(label);
        self.size = size;
        self.settle();
    }
}

#[test]
fn a_request_goes_all_the_way_to_the_board() {
    let (mut ui, rules) = Ui::with_requests();
    assert!(ui.sees("Requests") && ui.sees_part("Nobody has asked for anything yet"));
    ui.click("New Request");
    // Nobody can skip what is needed, and only hears about it when they try.
    assert!(!ui.sees_part("at least a couple of sentences"));
    ui.click("Continue");
    assert!(ui.sees_part("at least a couple of sentences"));
    ui.typing("Our weekly report has no languages in it. Somebody copies them every Monday.");
    ui.app.requests.unfinished.form.as_mut().unwrap().requester = "Alex Morgan".into();
    ui.click("Continue");
    ui.typing("A report that has each language in it.");
    ui.ctrl(Key::Enter);
    ui.click("Other");
    ui.click("Continue");
    assert!(ui.sees_part("Please fill in: Which one."));
    ui.click("Member Services");
    ui.click("Continue");
    ui.click("Spreadsheets");
    ui.click("Email");
    ui.click("Continue");
    // This one can stay empty.
    ui.click("Continue");
    ui.typing("Nobody");
    ui.click("Continue");
    assert!(ui.sees_part("Is everything right?") && ui.sees("Email, Spreadsheets") && ui.sees("No answer"));
    // The rules know more about answers than this page.
    ui.click("Submit Request");
    assert!(ui.sees("Nobody is not a name."));
    ui.app.requests.unfinished.form.as_mut().unwrap().answers.get_mut("Q4").unwrap().value = vec!["Sam Rivera".into()];
    ui.click("Continue");
    ui.click("Submit Request");

    // It was drafted right away, and is on show.
    assert!(ui.app.requests.unfinished.form.is_none() && ui.sees_part("Requirements") && ui.sees("The weekly report must show each caller's language."));
    let request = rules.file(ASKED);
    assert_eq!((request["requester"].as_str(), request["answers"]["Q2"]["value"].to_string()), (Some("Alex Morgan"), r#"["Email","Spreadsheets"]"#.into()));
    assert!(ui.sees_part("3 requirements still need a decision.") && ui.sees("REQ-003  ·  Functional  ·  High  ·  Nobody asked for this"));
    ui.click("Confirm the 2 That Come from the Request");
    assert!(ui.sees_part("One requirement still needs a decision."), "what nobody asked for needs a decision of its own");
    ui.click_below("Reject REQ-003");
    ui.app.requests.editing.push("REQ-001".into());
    ui.settle();
    let field = ui.place("The weekly report must show each caller's language.");
    ui.click_at(field.center());
    ui.press(Modifiers::COMMAND | Modifiers::CTRL, Key::A);
    ui.typing("The report must show the language of each caller.");
    ui.click_below("Approve Request");

    let request = rules.file(ASKED);
    assert_eq!((request["status"].as_str(), request["approval"]["by"].as_str()), (Some("approved"), Some("Sam Rivera")));
    let said = |i: usize| request["draft"]["requirements"][i]["decision"].as_str().unwrap().to_owned();
    assert_eq!([said(0), said(1), said(2)], ["confirmed", "confirmed", "rejected"]);
    assert_eq!(request["draft"]["requirements"][0]["statement"], "The report must show the language of each caller.");
    // The plan was written without another click.
    assert!(ui.sees("2. Show the languages") && ui.app.requests.unfinished.reviews.is_empty());
    assert!(ui.sees("Add the languages to the weekly report"), "agents see the name, so it has nobody's own words");
    ui.app.requests.name = Some("Languages".into());
    ui.click_below("Put on the Board of Weekly Report");
    assert!(ui.app.planning.shown && ui.sees_part("WR-4"));
    let task = ui.disk("Projects/Weekly Report/board/WR-4.md");
    assert!(task.contains(&format!("meets: {ASKED}/REQ-001, {ASKED}/REQ-002\n")) && task.contains("after: WR-3"), "{task}");
    assert!(ui.disk("Projects/Weekly Report/board/WR-1-spec.md").contains("REQ-001: The report must show the language of each caller."));
    assert_eq!(rules.file(ASKED)["events"].as_array().unwrap().last().unwrap()["detail"], "WR-1 in Weekly Report");

    // The way back: every requirement knows its tasks, and how far they are.
    ui.app.show_requests(&ui.ctx.clone());
    ui.settle();
    assert!(ui.sees("This is on the board of Weekly Report as WR-1. 0 of 3 tasks done.") && !ui.sees_part("Put on the Board"), "{:?}", ui.nodes);
    assert!(ui.sees("WR-4 Show the languages  ·  To Do"));
    ui.click("WR-4 Show the languages  ·  To Do");
    assert!(ui.app.planning.shown && matches!(&ui.app.dialog, Some(Dialog::Card(card)) if card.item.key == "WR-4"));
    // And back again, also from a task that only prepares something.
    ui.click("REQ-001, REQ-002 of RQ-20261225-101500-3fa9");
    assert!(ui.app.requests.shown && ui.app.dialog.is_none() && ui.sees("This is on the board of Weekly Report as WR-1. 0 of 3 tasks done."));
    assert_eq!(ui.app.request_of("WR-3").as_deref(), Some(ASKED));
}

#[test]
fn what_was_agreed_goes_into_the_project() {
    use crate::requests::tests::agreed;
    const LATER: &str = "RQ-20261226-090000-00ab";
    let (mut ui, rules) = Ui::with_requests();
    rules.put(&agreed(ASKED, None));
    ui.app.show_requests(&ui.ctx.clone());
    ui.app.requests.open = Some(ASKED.into());
    ui.settle();
    assert!(ui.sees_part("Agents only get the examples that they may see."));
    ui.app.requests.name = Some("Languages".into());
    ui.click_below("Put on the Board of Weekly Report");
    let file = format!("Projects/Weekly Report/delivery/{ASKED}.json");
    let approved = rules.file(ASKED)["approval"]["handoff"].as_str().unwrap().to_owned();
    assert_eq!((ui.disk(&file), ui.disk(&format!("Projects/Weekly Report/tests/testthat/test-agreed-{ASKED}.R"))), (approved.clone(), "# 45 hours are 2280\n".into()));
    assert!(ui.app.notice.as_ref().is_none_or(|n| !n.error));

    let look = |ui: &mut Ui, id: &str| {
        ui.app.show_requests(&ui.ctx.clone());
        ui.app.requests.open = Some(id.into());
        ui.settle();
    };
    look(&mut ui, ASKED);
    assert!(ui.sees("Before a Release") && ui.sees_part("just as it was approved"), "{:?}", ui.nodes);

    // Somebody changed it, and then somebody deleted it.
    ui.make(&file, "{}");
    look(&mut ui, ASKED);
    assert!(ui.sees_part("is not the file that was approved any more"));
    ui.click_below("Put the Approved File Back");
    assert_eq!(ui.disk(&file), approved);
    fs::remove_file(ui.dir.0.join(&file)).unwrap();
    look(&mut ui, ASKED);
    ui.click_below("Add the Approved File");
    assert!(ui.disk(&file) == approved && ui.sees_part("just as it was approved"));

    // A change to it needs the files of both.
    rules.put(&agreed(LATER, Some(ASKED)));
    look(&mut ui, LATER);
    ui.app.requests.name = Some("Later".into());
    ui.click_below("Put on the Board of Weekly Report");
    look(&mut ui, LATER);
    assert!(ui.disk(&format!("Projects/Weekly Report/delivery/{LATER}.json")).contains(LATER));
    assert!(ui.disk(&file) == approved && ui.sees_part("just as it was approved"));
    fs::remove_file(ui.dir.0.join(&file)).unwrap();
    look(&mut ui, LATER);
    assert!(ui.sees("Add the Approved File"), "the earlier one counts as well");
}

#[test]
fn the_owner_says_how_to_tell_that_it_is_right() {
    let (mut ui, rules) = Ui::with_requests();
    rules.put_drafted(ASKED);
    ui.app.show_requests(&ui.ctx.clone());
    ui.app.requests.open = Some(ASKED.into());
    ui.settle();
    ui.click("Confirm the 2 That Come from the Request");
    ui.click_below("Reject REQ-003");
    ui.app.requests.checking.push(format!("{ASKED}/REQ-001"));
    ui.click_below("Add an Example");
    assert!(ui.sees("New example") && ui.sees("Question A1") && ui.sees("Who answers: Business owner"), "{:?}", ui.nodes);
    // The first field is ready to type in.
    ui.typing("Pay");
    ui.click_below("Agents may see this example");
    let typed = |ui: &mut Ui| ui.app.requests.unfinished.reviews.get_mut(ASKED).unwrap().choices.get_mut("REQ-001").unwrap().checks.as_mut().unwrap()[1].clone();
    assert_eq!((typed(&mut ui).name.as_str(), typed(&mut ui).shown), ("Pay", false));
    let change = |ui: &mut Ui, answer: &str| {
        let review = ui.app.requests.unfinished.reviews.get_mut(ASKED).unwrap();
        let check = &mut review.choices.get_mut("REQ-001").unwrap().checks.as_mut().unwrap()[1];
        (check.inputs, check.answer) = ("Hours = 45\nNight rate = 48".into(), answer.into());
        ui.settle();
    };
    change(&mut ui, " ");
    assert!(ui.sees_part("Save your decisions first"), "nobody agrees on what was not read yet");
    ui.click_below("Approve Request");
    assert_eq!(rules.file(ASKED)["status"], "drafted");
    ui.click_below("Save Decisions");
    assert!(ui.sees("The answer is empty. If there should be nothing, write: nothing.") && ui.app.notice.as_ref().unwrap().text.contains("REQ-001"));
    assert_eq!(rules.file(ASKED)["draft"]["requirements"][0]["decision"], "pending", "nothing was saved");
    change(&mut ui, "2160");
    ui.click_below("Save Decisions");
    let saved = rules.file(ASKED)["draft"]["requirements"][0]["checks"].clone();
    assert_eq!((&saved[0]["id"], &saved[1]["inputs"], &saved[1]["expect"], &saved[1]["shown"]), (&"A1".into(), &serde_json::json!({"hours": 45.0, "night_rate": 48.0}), &2160.0.into(), &false.into()), "{saved}");
    assert!(ui.sees("Example for pay: with hours 45, night rate 48, the answer is 2160. Agents don't get to see this example."), "{:?}", ui.nodes);
    assert!(ui.sees_part("Agents can see every example of Pay.") && !ui.sees_part("Save your decisions first"));

    // Without a check, nobody could tell. A removed one is gone once it is saved.
    ui.app.requests.checking = vec![format!("{ASKED}/REQ-002")];
    ui.click_below("Remove question A1 of REQ-002");
    assert!(ui.sees("REQ-002 has no check yet. Add an example, or a question for a person."));
    ui.click_below("Add a Question");
    ui.typing("Is it there at 8?");
    ui.click_below("Save Decisions");
    let saved = rules.file(ASKED)["draft"]["requirements"][1]["checks"].clone();
    assert!(saved.as_array().unwrap().len() == 1 && saved[0]["question"] == "Is it there at 8?" && saved[0]["who"] == "Business owner", "{saved}");

    // Why the rules refuse something stays on the page.
    ui.app.requests.unfinished.reviews.entry(ASKED.into()).or_default().reviewer = Some("Refused".into());
    ui.click_below("Approve Request");
    assert!(ui.sees("REQ-001 still quotes or names the employee."));
    ui.app.requests.unfinished.reviews.clear();
    // Somebody else was faster, and nothing that was typed is lost.
    ui.app.requests.checking = vec![format!("{ASKED}/REQ-002")];
    ui.click_below("Add a Question");
    ui.typing("Mine");
    let mut file = rules.file(ASKED);
    file["draft"]["requirements"][1]["checks"][0]["question"] = "Theirs".into();
    rules.put(&file);
    ui.app.look_at_requests(&ui.ctx.clone());
    ui.settle();
    assert!(ui.sees_part("What you wrote is still here.") && ui.sees("Theirs"), "{:?}", ui.nodes);
    ui.click_below("Use Mine");
    assert!(ui.sees("Mine") && !ui.sees("Theirs"));
    ui.app.requests.unfinished.reviews.clear();
    ui.click_below("Approve Request");
    assert!(rules.file(ASKED)["status"] == "approved" && !ui.sees_part("still quotes") && !ui.sees("Change the Checks"));
}

#[test]
fn a_change_says_which_earlier_checks_no_longer_count() {
    use crate::requests::tests::agreed;
    const LATER: &str = "RQ-20261226-090000-00ab";
    let (mut ui, rules) = Ui::with_requests();
    rules.put(&agreed(ASKED, None));
    rules.put_drafted(LATER);
    ui.app.show_requests(&ui.ctx.clone());
    ui.app.requests.open = Some(LATER.into());
    ui.settle();
    assert!(ui.sees("The request that this one changes: No, this is new") && !ui.sees_part("Tick what no longer counts."));
    // Escape closes the list, and not the request.
    ui.size = vec2(1280.0, 3000.0);
    ui.settle();
    ui.click("The request that this one changes: No, this is new");
    let item = format!("  ·  {ASKED}");
    assert!(ui.sees_part(&item), "{:?}", ui.nodes);
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.requests.open.is_some() && !ui.sees_part(&item));
    ui.click("The request that this one changes: No, this is new");
    let found = ui.nodes.iter().find(|n| n.0.ends_with(&item)).unwrap().0.clone();
    ui.click(&found);
    assert!(ui.sees_part("Tick what no longer counts."));
    let first = "Example for pay: with hours 45, the answer is 2160.";
    ui.click_below(&format!("{first} {ASKED}/REQ-001/A1"));
    ui.click_below("Save Decisions");
    let file = rules.file(LATER);
    assert_eq!((&file["follows"], &file["replaces"]), (&ASKED.into(), &serde_json::json!([format!("{ASKED}/REQ-001/A1")])));
    assert!(ui.app.requests.unfinished.reviews.is_empty() && !ui.sees("Save Decisions"));
    ui.click("Confirm the 2 That Come from the Request");
    ui.click_below("Confirm REQ-003");
    ui.click_below("Approve Request");
    assert!(ui.sees("No Longer Counts") && ui.sees(first) && ui.sees(&format!("{ASKED}/REQ-001/A1")), "{:?}", ui.nodes);
}

#[test]
fn nobody_approves_their_own_request() {
    let (mut ui, rules) = Ui::with_requests();
    rules.put_drafted(ASKED);
    ui.app.settings.name = Some("alex morgan".into());
    ui.app.show_requests(&ui.ctx.clone());
    ui.settle();
    ui.app.requests.open = Some(ASKED.into());
    ui.settle();
    assert_eq!(ui.app.reviewer(&ui.app.requests.get(ASKED).unwrap().clone()), "", "their own name is not even offered");
    ui.click("Confirm the 2 That Come from the Request");
    ui.click_below("Confirm REQ-003");
    assert!(ui.sees("Enter your name."));
    ui.app.requests.unfinished.reviews.get_mut(ASKED).unwrap().reviewer = Some("Alex Morgan".into());
    ui.settle();
    assert!(ui.sees("Alex Morgan asked for this, so somebody else has to approve it."));
    ui.click_below("Approve Request");
    ui.click_below("Save Decisions");
    assert_eq!(rules.file(ASKED)["status"], "drafted");
    assert!(rules.asked.lock().unwrap().iter().all(|q| q["verb"] != "review"));
}

#[test]
fn decisions_are_only_about_what_was_on_show() {
    let (mut ui, rules) = Ui::with_requests();
    rules.put_drafted(ASKED);
    ui.app.show_requests(&ui.ctx.clone());
    ui.settle();
    ui.click("Our weekly report has no languages in it., Waits for a decision");
    ui.click("Confirm the 2 That Come from the Request");
    ui.click_below("Confirm REQ-003");
    // Somebody changes it in the browser, and nobody has seen that here yet.
    let mut file = rules.file(ASKED);
    file["draft"]["requirements"][2]["statement"] = "The report must be pink.".into();
    file["events"].as_array_mut().unwrap().push(serde_json::json!({"at": "", "type": "review_saved", "actor": "Kim", "detail": ""}));
    rules.put(&file);
    ui.click_below("Approve Request");
    assert!(ui.app.notice.as_ref().is_some_and(|n| n.error && n.text.contains("Somebody else has changed this request")));
    assert_eq!(rules.file(ASKED)["status"], "drafted");
    // Now it is on show, and needs a decision of its own. The others still count.
    assert!(ui.sees("The report must be pink.") && ui.sees("One requirement still needs a decision."));
    ui.click_below("Reject REQ-003");
    ui.click_below("Save Decisions");
    assert_eq!(rules.file(ASKED)["draft"]["requirements"][2]["decision"], "rejected");
    assert!(ui.app.requests.unfinished.reviews.is_empty());
}

#[test]
fn a_request_can_get_a_project_of_its_own() {
    let (mut ui, rules) = Ui::with_requests();
    rules.put_drafted(ASKED);
    let ask = rules.ask();
    let choose = |d: &str| serde_json::json!({"decision": d, "statement": "x", "note": ""});
    ask(&serde_json::json!({"verb": "review", "id": ASKED, "events": 2, "reviewer": "Sam", "approve": true, "decisions": {"REQ-001": choose("confirmed"), "REQ-002": choose("confirmed"), "REQ-003": choose("rejected")}})).unwrap();
    ui.app.run(&ui.ctx.clone(), Command::CloseFolder);
    ui.app.show_requests(&ui.ctx.clone());
    ui.settle();
    ui.click("Our weekly report has no languages in it., Has no plan yet");
    ui.click("Write the Plan");
    ui.app.requests.name = Some("Languages".into());
    ui.click_below("New Project…");
    assert!(matches!(&ui.app.dialog, Some(Dialog::Project(d)) if d.name == "Languages" && d.about == "Add the languages to the weekly report."));
    // Whoever thinks better of it finds nothing on the next board.
    ui.press(Modifiers::NONE, Key::Escape);
    ui.app.open_folder(&ui.ctx, ui.at("Projects/Weekly Report"));
    ui.settle();
    assert!(!ui.dir.0.join("Projects/Weekly Report/board").exists());
    ui.app.show_requests(&ui.ctx.clone());
    ui.settle();
    ui.app.requests.name = Some("Languages".into());
    ui.click_below("New Project…");
    ui.click("Create Project");
    ui.settle();
    assert!(ui.app.planning.shown && ui.app.planning.root.ends_with("Languages"));
    assert!(ui.disk("Projects/Languages/board/LAN-1.md").contains(&format!("meets: {ASKED}\n")));

    // What is approved is never changed. A new request says which one it is about, and knows the old answers.
    ui.app.show_requests(&ui.ctx.clone());
    ui.settle();
    ui.click_below("Ask for a Change");
    let form = ui.app.requests.unfinished.form.as_ref().unwrap();
    assert_eq!((form.follows.as_deref(), form.answers["Q4"].value.as_slice(), form.problem.as_str()), (Some(ASKED), ["Sam Rivera".to_owned()].as_slice(), ""));
}

#[test]
fn nothing_runs_in_a_folder_before_the_user_agrees() {
    let mut ui = Ui::empty();
    ui.make("Other/README.md", "x");
    for file in ["instrument.R", "storage.R", "review.R", "plan.R"] {
        ui.make(&format!("Rules/R/{file}"), "stop('this must not run')\n");
    }
    ui.make("Rules/config/org.csv", "x");
    ui.app.run(&ui.ctx.clone(), Command::ShowRequests);
    ui.settle();
    ui.click("Choose Folder…");
    assert_eq!(ui.asked_for(), Some(Pick::Rules));
    ui.app.picker = None;
    let choose = |ui: &mut Ui, name: &str| {
        let path = ui.at(name);
        ui.app.use_pick(&ui.ctx.clone(), Pick::Rules, Some(path), false);
        ui.settle();
    };
    choose(&mut ui, "Other");
    assert!(ui.sees_part("There are no rules for requests in Other.") && ui.app.settings.requests.is_none());
    choose(&mut ui, "Rules");
    ui.app.requests.setup.as_mut().unwrap().programs = vec!["/nothing/here/R".into(), "/nothing/there/R".into()];
    ui.settle();
    assert!(ui.sees("Use the rules in Rules?") && ui.app.settings.requests.is_none() && ui.app.settings.programs.is_empty());
    ui.click("/nothing/there/R");
    ui.click("Use This Folder");
    assert_eq!(ui.app.settings.requests, Some(ui.at("Rules")));
    assert_eq!(ui.app.settings.program_near(Language::R, &ui.at("Rules")).as_deref(), Some("/nothing/there/R"));
    assert!(ui.sees("The rules do not work") && ui.sees("Try Again"));
}

#[test]
#[ignore = "starts the installed R with the rules in CHEVRON_TEST_RULES"]
fn the_real_rules_in_the_window() {
    let mut ui = Ui::empty();
    crate::requests::tests::real_rules(&ui.dir.0.join("Rules"));
    ui.app.show_requests(&ui.ctx.clone());
    ui.settle();
    let rules = ui.at("Rules");
    ui.app.use_pick(&ui.ctx.clone(), Pick::Rules, Some(rules), false);
    ui.settle();
    ui.click("Use This Folder");
    assert!(ui.sees("The model is switched off, so fixed rules draft the requirements."), "{:?} {:?}", ui.app.requests.trouble, ui.nodes);
    ui.click("New Request");
    ui.typing("Our weekly report has no languages in it. Somebody copies them in by hand every Monday.");
    ui.app.requests.unfinished.form.as_mut().unwrap().requester = "Alex Morgan".into();
    ui.click("Continue");
    ui.typing("I wish the report had each language in it.");
    ui.click("Continue");
    let office = ui.app.requests.office.clone().unwrap();
    for question in &office.questions {
        assert!(ui.sees(&question.text), "{} is on show", question.text);
        let form = ui.app.requests.unfinished.form.as_mut().unwrap();
        let answer = question.options.iter().find(|o| !question.detail_for.contains(o)).cloned().unwrap_or_else(|| "Sam Rivera copies it by hand each week.".into());
        form.answers.insert(question.id.clone(), crate::requests::Answer { value: vec![answer], detail: String::new() });
        ui.settle();
        ui.click("Continue");
    }
    ui.click_below("Submit Request");
    assert!(ui.app.requests.unfinished.form.is_none(), "{:?}", ui.app.requests.unfinished.form);
    assert!(ui.sees("Requirements") && ui.sees("Confirm REQ-001"), "{:?}", ui.nodes);
    assert_eq!(ui.app.requests.shelf.all[0].status, crate::requests::Status::Drafted);
}

#[test]
fn an_unfinished_request_waits_for_its_writer() {
    let (mut ui, _) = Ui::with_requests();
    let file = ui.dir.0.join("Unfinished/unfinished.json");
    ui.app.requests.remember(Some(file.clone()));
    ui.click("New Request");
    ui.typing("Too slow");
    ui.press(Modifiers::NONE, Key::Escape);
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(!ui.app.requests.writing);
    ui.app.back();
    ui.settle();
    assert!(fs::read_to_string(&file).unwrap().contains("Too slow"), "leaving the page writes it down");
    ui.app.show_requests(&ui.ctx.clone());
    ui.settle();
    ui.click("Continue Request");
    assert!(ui.sees("Too slow"));
    ui.click("Finish Later");
    ui.click("Throw Away…");
    ui.click("Keep It");
    ui.click("Throw Away…");
    ui.click("Throw It Away for Good");
    assert!(ui.app.requests.unfinished.form.is_none() && ui.sees("New Request"));
}

#[test]
fn smoke_requests_at_every_size() {
    let (mut ui, rules) = Ui::with_requests();
    let long = "very long words é日本 ".repeat(60);
    for (i, status) in ["submitted", "drafting", "drafted", "approved", "approved"].iter().enumerate() {
        let id = format!("RQ-2026122{i}-101500-3fa9");
        rules.put_drafted(&id);
        let mut file = rules.file(&id);
        (file["status"], file["requester"], file["narrative"]["problem"]) = ((*status).into(), long.clone().into(), long.clone().into());
        (file["draft"]["summary"], file["draft"]["note"], file["priority"]) = (long.clone().into(), long.clone().into(), long.clone().into());
        for one in file["draft"]["requirements"].as_array_mut().unwrap() {
            (one["statement"], one["flags"], one["type"]) = (long.clone().into(), serde_json::json!([long, long]), long.clone().into());
        }
        if i < 2 {
            file["draft"] = serde_json::Value::Null;
        }
        if i == 4 {
            file["approval"] = serde_json::json!({"by": long, "at": "nonsense"});
            file["plan"] = serde_json::json!({"summary": long, "tasks": [{"title": long, "requirements": ["REQ-001", long]}]});
        }
        rules.put(&file);
    }
    fs::write(rules.data.join("RQ-20261221-101500-3fa9.progress.json"), r#"{"stage": 3, "label": "Comparing"}"#).unwrap();
    fs::write(rules.data.join("RQ-20261229-101500-3fa9.json"), "half").unwrap();
    let ctx = ui.ctx.clone();
    ui.app.show_requests(&ctx);
    ui.settle();
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0), vec2(60.0, 60.0)] {
        ui.size = size;
        ui.app.requests.open = None;
        ui.settle();
        for i in 0..5 {
            ui.app.requests.open = Some(format!("RQ-2026122{i}-101500-3fa9"));
            ui.app.requests.editing = vec!["REQ-001".into()];
            ui.app.requests.checking = ["REQ-001", "REQ-002"].map(|r| format!("RQ-2026122{i}-101500-3fa9/{r}")).to_vec();
            ui.app.requests.refused = ui.app.requests.open.clone().map(|id| (id, long.clone()));
            ui.settle();
        }
        ui.app.write_request();
        for page in 0..7 {
            let form = ui.app.requests.unfinished.form.as_mut().unwrap();
            (form.page, form.told, form.problem) = (page, true, long.repeat(page));
            ui.settle();
        }
        ui.app.requests.writing = false;
        ui.app.requests.trouble = Some(long.clone());
        ui.settle();
        ui.app.requests.setup = Some(crate::requests::Setup { root: long.clone(), programs: vec![long.clone(); 3], chosen: 1, trouble: None });
        ui.settle();
        ui.app.requests.setup = None;
        ui.app.requests.trouble = None;
    }
}

// ---- Several projects side by side

impl Ui {
    /// Two projects are open, and the second one is in front.
    fn with_two() -> Self {
        let mut ui = Self::empty();
        ui.make("one/notes.txt", "alpha\n");
        ui.make("one/a.R", "x\n");
        ui.make("two/notes.txt", "beta\n");
        for name in ["one", "two"] {
            ui.app.open_folder(&ui.ctx.clone(), ui.at(name));
            ui.settle();
        }
        ui
    }

    /// The tabs of the open projects as they are read out, in their order. The one in front has a star.
    fn projects(&self) -> Vec<String> {
        self.app.project_tabs().iter().map(|t| {
            let words = t.doing.words();
            format!("{}{}{}", if t.front { "*" } else { "" }, t.name, if words.is_empty() { String::new() } else { format!(", {words}") })
        }).collect()
    }

    fn root(&self) -> &str {
        &self.app.workspace.as_ref().expect("a project is open").root
    }
}

#[test]
fn every_project_keeps_what_is_open_in_it() {
    let mut ui = Ui::with_two();
    assert_eq!(ui.projects(), ["one", "*two"]);
    assert!(ui.sees("one") && ui.sees("Close Project two"));
    ui.click("one");
    assert_eq!(ui.root(), ui.at("one"));
    ui.open("one/notes.txt");
    ui.typing("not saved ");
    ui.app.run(&ui.ctx.clone(), Command::NewTerminal);
    ui.echo(Language::R, "one/a.R", "x\n");
    ui.press(CTRL, Key::Enter);
    ui.finish();
    assert!(!ui.printed().is_empty());

    // From the keyboard, by number and by going along.
    ui.ctrl(Key::Num2);
    assert_eq!((ui.root(), ui.titles().len(), ui.app.sessions.len(), ui.app.terminals.len()), (ui.at("two").as_str(), 0, 0, 0));
    ui.keys_of(Command::NextProject);
    assert_eq!(ui.projects(), ["*one", "two"]);
    ui.keys_of(Command::PreviousProject);
    assert_eq!(ui.projects(), ["one", "*two"]);
    ui.ctrl(Key::Num1);
    assert_eq!((ui.titles(), ui.app.sessions.len(), ui.app.terminals.len()), (vec!["notes.txt".to_owned(), "a.R".into()], 1, 1));
    assert!(!ui.printed().is_empty(), "the session is the same one");
    assert_eq!((ui.app.docs[0].text.as_str(), ui.app.docs[0].dirty), ("not saved alpha\n", true));
    assert_eq!(ui.disk("one/notes.txt"), "alpha\n");
    // There is no third one.
    ui.ctrl(Key::Num3);
    assert_eq!(ui.projects(), ["*one", "two"]);
    // Opening it again goes to its tab.
    ui.app.open_folder(&ui.ctx.clone(), ui.at("two"));
    ui.settle();
    assert_eq!(ui.projects(), ["one", "*two"]);
}

#[test]
fn results_reach_the_project_that_they_are_for() {
    let mut ui = Ui::with_two();
    ui.click("one");
    ui.open("one/notes.txt");
    ui.typing("x");
    let ctx = ui.ctx.clone();
    let id = ui.app.active.unwrap();
    ui.app.save(&ctx, id, false);
    ui.app.open(&ctx, Machine::Local.join(&ui.at("one"), "a.R"));
    // The other project comes to the front before either of them is done.
    ui.app.go_to_number(&ctx, 1);
    ui.settle();
    assert_eq!((ui.root(), ui.titles()), (ui.at("two").as_str(), vec![]));
    assert_eq!((ui.message(), ui.disk("one/notes.txt")), ("one: Saved notes.txt".into(), "xalpha\n".into()));
    ui.click("one");
    assert_eq!(ui.titles(), ["notes.txt", "a.R"]);
    assert!(ui.app.docs.iter().all(|d| !d.dirty && !d.saving));
}

#[test]
fn code_goes_on_and_pauses_behind_another_project() {
    let mut ui = Ui::with_two();
    ui.click("one");
    ui.echo(Language::R, "one/a.R", "first\nsecond\nthird\n");
    let ctx = ui.ctx.clone();
    ui.app.run(&ctx, Command::RunFile);
    ui.app.go_to_number(&ctx, 1);
    ui.wait_for(|ui| !ui.app.runs_in_number(0));
    assert!(ui.printed().is_empty() && !ui.app.results.shown, "nothing of it shows up here");
    ui.click("one");
    assert_eq!(ui.printed().len(), 1);

    ui.app.run(&ctx, Command::DebugFile);
    ui.app.go_to_number(&ctx, 1);
    ui.wait_for(|ui| ui.projects()[0] == "one, waits for you");
    assert_eq!((ui.root(), ui.titles().len(), ui.app.paused().is_some()), (ui.at("two").as_str(), 0, false));
    // The keys for going through code are about this project only.
    ui.keys_of(Command::StepOver);
    ui.keys_of(Command::StopCode);
    assert_eq!(ui.projects(), ["one, waits for you", "*two"]);
    ui.click("one, waits for you");
    assert!(ui.app.paused().is_some());
    let doc = &ui.app.docs[0];
    assert_eq!(ui.app.paused_line(doc).map(|p| p.0), Some(1));
}

#[test]
fn a_page_about_every_project_stays_while_one_behind_it_works() {
    let mut ui = Ui::with_two();
    ui.click("one");
    let ctx = ui.ctx.clone();
    ui.app.open(&ctx, Machine::Local.join(&ui.at("one"), "a.R"));
    ui.app.go_to_number(&ctx, 1);
    ui.app.show_overview(&ctx);
    ui.settle();
    assert!(ui.app.overview.shown);
    // The tab in front takes the user back to the project.
    ui.click("two");
    assert!(!ui.app.overview.shown);
    ui.click("one");
    assert_eq!(ui.titles(), ["a.R"]);
}

#[test]
fn a_file_is_open_in_one_project_only() {
    let mut ui = Ui::with_two();
    ui.app.open_at(&ui.ctx.clone(), ui.at("two/notes.txt"), None);
    ui.settle();
    ui.typing("mine ");
    ui.click("one");
    // From a search, a note or the explorer, it is the same page again.
    ui.app.open_at(&ui.ctx.clone(), ui.at("two/notes.txt"), Some(0));
    ui.settle();
    assert_eq!((ui.projects(), ui.text()), (vec!["one".to_owned(), "*two".into()], "mine beta\n".into()));
    ui.click("one");
    assert!(ui.titles().is_empty());
    ui.app.open_here(&ui.ctx.clone(), ui.at("two/notes.txt"));
    ui.settle();
    assert_eq!((ui.root(), ui.titles()), (ui.at("two").as_str(), vec!["notes.txt".to_owned()]));
}

#[test]
fn a_change_goes_to_the_page_of_its_own_project() {
    let mut ui = Ui::with_two();
    ui.click("one");
    ui.open("one/notes.txt");
    ui.typing("unsaved ");
    ui.click("two");
    // The agent proposes something for a page that the user has not saved, in a project that they do not see.
    let one = ui.at("one");
    ui.letter(&one, What::Edit { name: "notes.txt".into(), old: "alpha".into(), new: "omega".into() });
    assert_eq!(ui.message(), "Claude Code proposes a change to notes.txt in one");
    assert_eq!(ui.projects(), ["one, waits for you", "*two"]);
    assert_eq!(ui.app.agents.current, None, "nothing takes the place of the task in front");
    // Its own review shows it, and accepting it saves the page there.
    let id = ui.app.agents.tasks[0].id;
    ui.app.decide(&ui.ctx.clone(), id, 0, true);
    ui.settle();
    assert_eq!((ui.root(), ui.disk("one/notes.txt")), (ui.at("two").as_str(), "unsaved omega\n".into()));
    assert_eq!(ui.projects(), ["one", "*two"]);
    ui.click("one");
    assert_eq!((ui.text(), ui.app.docs[0].dirty), ("unsaved omega\n".into(), false));
}

#[test]
fn tasks_say_which_project_they_are_for() {
    let mut ui = Ui::with_two();
    ui.ask("Look at two");
    ui.click("one");
    ui.ask("Look at one");
    let ids: Vec<u64> = ui.app.agents.tasks.iter().map(|t| t.id).collect();
    assert_eq!(ui.projects(), ["*one, is working", "two, is working"]);
    assert_eq!(ui.app.agents.current, Some(ids[1]));
    // What is being written stays with its project, too.
    ui.typing("and then");
    // The conversation below the list has the same words.
    let places = ["Look at one", "Look at two"].map(|l| ui.nodes.iter().filter(|n| n.0 == l).map(|n| n.1.top()).fold(f32::MAX, f32::min));
    assert!(places[0] < places[1], "the ones of this project come first");
    ui.click("Look at two");
    assert_eq!((ui.root(), ui.app.agents.current, ui.app.agents.draft.as_str()), (ui.at("two").as_str(), Some(ids[0]), ""));
    ui.click("one, is working");
    assert_eq!((ui.app.agents.current, ui.app.agents.draft.as_str()), (Some(ids[1]), "and then"));
    // Going on to what waits also goes to its project.
    let two = ui.at("two");
    ui.letter(&two, What::File { name: "new.R".into(), text: "1\n".into() });
    ui.keys_of(Command::ReviewChanges);
    assert_eq!((ui.root(), ui.sees("Accept new.R")), (ui.at("two").as_str(), true));
}

#[test]
fn tabs_say_what_goes_on_behind() {
    let mut ui = Ui::with_two();
    ui.click("one");
    ui.app.run(&ui.ctx.clone(), Command::NewTerminal);
    ui.settle();
    ui.click("two");
    assert_eq!(ui.projects(), ["one", "*two"]);
    // It prints for a while, and then no more.
    let behind = |ui: &mut Ui, text: &str| {
        let text = text.to_owned();
        ui.app.within(0, |app| app.terminals[0].print(&text));
        ui.frame(vec![]);
    };
    std::thread::sleep(Duration::from_millis(600));
    behind(&mut ui, "thinking");
    assert_eq!(ui.projects(), ["one, is working", "*two"]);
    ui.app.long_ago(0, Duration::from_secs(20));
    std::thread::sleep(Duration::from_millis(2_100));
    ui.frame(vec![]);
    assert_eq!(ui.projects(), ["one, is done", "*two"]);
    assert!(ui.sees("one, is done"));
    // Agents ring the bell when they need somebody.
    behind(&mut ui, "Shall I go on? \u{7}");
    assert_eq!(ui.projects(), ["one, waits for you", "*two"]);
    ui.click("one, waits for you");
    assert_eq!(ui.projects(), ["*one", "two"]);
    ui.click("two");
    assert_eq!(ui.projects(), ["one", "*two"]);
}

#[test]
fn the_keyboard_goes_back_to_where_it_was() {
    let mut ui = Ui::with_two();
    ui.click("one");
    ui.open("one/notes.txt");
    ui.app.run(&ui.ctx.clone(), Command::NewTerminal);
    ui.settle();
    ui.typing("ls");
    ui.click("two");
    ui.open("two/notes.txt");
    ui.typing("page ");
    ui.click("one");
    ui.typing(" -l");
    assert_eq!(ui.app.terminals[0].given(), "ls -l");
    ui.click("two");
    ui.typing("again ");
    assert_eq!(ui.text(), "page again beta\n");
    assert_eq!(ui.disk("one/notes.txt"), "alpha\n");
}

#[test]
fn closing_a_project_asks_about_what_would_be_lost() {
    let mut ui = Ui::with_two();
    ui.open("two/notes.txt");
    ui.typing("precious ");
    ui.click("one");
    // It comes to the front, so that everybody sees what this is about.
    ui.click("Close Project two");
    assert!(matches!(ui.app.dialog, Some(Dialog::CloseProject)) && ui.root() == ui.at("two"));
    assert!(ui.sees("Close two?") && ui.sees("Not saved yet: notes.txt"));
    ui.click("Cancel");
    assert_eq!(ui.projects(), ["one", "*two"]);
    ui.keys_of(Command::CloseFolder);
    ui.click("Save All");
    assert_eq!((ui.projects(), ui.root()), (vec!["*one".to_owned()], ui.at("one").as_str()));
    assert_eq!(ui.disk("two/notes.txt"), "precious beta\n");
    assert!(!ui.sees("Close Project one"), "with a single project there are no tabs");

    // A page without a name is asked for one, and changing one's mind keeps the project.
    ui.app.open_folder(&ui.ctx.clone(), ui.at("two"));
    ui.settle();
    ui.ctrl(Key::N);
    ui.typing("idea");
    ui.keys_of(Command::CloseFolder);
    ui.click("Save All");
    let id = ui.app.active.unwrap();
    assert_eq!(ui.asked_for(), Some(Pick::SaveAs(id)));
    ui.click("Cancel");
    assert_eq!((ui.projects().len(), ui.text()), (2, "idea".into()));
    ui.ctrl(Key::S);
    ui.typing("idea.txt");
    ui.press(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.projects(), ["one", "*two"], "saving it later closes nothing");
    ui.app.active_doc().unwrap().dirty = true;
    ui.keys_of(Command::CloseFolder);
    ui.click("Don't Save");
    assert_eq!(ui.projects(), ["*one"]);
}

#[test]
fn an_agent_goes_on_after_its_project_is_closed() {
    let mut ui = Ui::with_two();
    ui.ask("Look at two");
    ui.click("Close Project two");
    assert_eq!(ui.projects(), ["*one"]);
    let task = ui.app.agents.tasks[0].id;
    assert!(ui.app.agents.tasks[0].working);
    let two = ui.at("two");
    ui.letter(&two, What::Edit { name: "notes.txt".into(), old: "beta".into(), new: "gamma".into() });
    assert_eq!(ui.disk("two/notes.txt"), "beta\n", "nothing is saved without a click");
    ui.keys_of(Command::ReviewChanges);
    ui.click("Accept notes.txt");
    assert_eq!((ui.disk("two/notes.txt"), ui.disk("one/notes.txt")), ("gamma\n".into(), "alpha\n".into()));
    assert!(ui.app.agents.task(task).is_some());
}

#[test]
fn closing_the_window_counts_every_project() {
    let mut ui = Ui::with_two();
    ui.open("two/notes.txt");
    ui.typing("second ");
    ui.click("one");
    ui.open("one/notes.txt");
    ui.typing("first ");
    ui.frame_with(vec![], true);
    ui.frame(vec![]);
    assert!(ui.sees("Not saved yet: notes.txt, notes.txt (two)"), "{:?}", ui.nodes);
    ui.click("Save All");
    assert!(ui.app.may_quit);
    assert_eq!((ui.disk("one/notes.txt"), ui.disk("two/notes.txt")), ("first alpha\n".into(), "second beta\n".into()));
}

#[test]
fn all_projects_open_again_and_start_when_they_are_looked_at() {
    let mut ui = Ui::with_two();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.make("three/c.txt", "gamma\n");
    ui.app.open_folder(&ui.ctx.clone(), ui.at("three"));
    ui.settle();
    ui.open("three/c.txt");
    ui.click("two");
    ui.open("two/notes.txt");
    ui.app.clear_desk();

    let start = || {
        let mut again = Ui::empty();
        again.app.keep_safe(&again.ctx.clone(), &keep);
        again.app.open_last(&again.ctx.clone());
        again.settle();
        again
    };
    let mut again = start();
    assert_eq!((again.projects(), again.titles()), (vec!["one".to_owned(), "*two".into(), "three".into()], vec!["notes.txt".to_owned()]));
    assert!(!again.app.within_number(2, |app| app.workspace.as_ref().unwrap().entries.contains_key(&app.workspace.as_ref().unwrap().root)), "nobody has looked at it yet");
    again.click("three");
    assert_eq!(again.titles(), ["c.txt"]);
    assert!(again.sees("c.txt"));
    // One that is closed or gone does not come back.
    again.click("Close Project two");
    fs::remove_dir_all(ui.dir.0.join("one")).unwrap();
    again.app.clear_desk();
    let mut again = start();
    assert_eq!(again.projects(), ["*three"]);
    again.app.clear_desk();
}

#[test]
fn what_was_not_saved_comes_back_to_its_own_project() {
    let mut ui = Ui::with_two();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.open("two/notes.txt");
    ui.typing("second ");
    ui.click("one");
    ui.open("one/notes.txt");
    ui.typing("first ");
    std::thread::sleep(Duration::from_millis(1_050));
    ui.app.tend(&ui.ctx.clone());
    // The program disappears without a word.
    drop(std::mem::take(&mut ui.app.keeper));

    let mut again = Ui::empty();
    again.app.keep_safe(&again.ctx.clone(), &keep);
    again.app.open_last(&again.ctx.clone());
    again.settle();
    assert_eq!((again.projects(), again.text()), (vec!["*one".to_owned(), "two".into()], "first alpha\n".into()));
    again.click("two");
    assert_eq!((again.titles().len(), again.text()), (1, "second beta\n".into()));
    again.app.clear_desk();
}

/// What was left in `keep` opens again, as at the next start.
fn started_again(keep: &std::path::Path) -> Ui {
    let mut again = Ui::empty();
    again.app.keep_safe(&again.ctx.clone(), keep);
    again.app.open_last(&again.ctx.clone());
    again.settle();
    again
}

#[test]
fn a_board_change_is_finished_after_its_project_was_closed() {
    let mut ui = Ui::with_board(&["kind: task|Load"]);
    ui.make("Other/board/OT-1.md", "---\nkind: task\n---\n\n# Draw\n");
    ui.app.open_folder(&ui.ctx.clone(), ui.at("Other"));
    ui.settle();
    let ctx = ui.ctx.clone();
    for file_is_there in [true, false] {
        ui.app.go_to_number(&ctx, 0);
        ui.settle();
        if !file_is_there {
            fs::remove_file(ui.dir.0.join("Flu Watch/board/FW-1.md")).unwrap();
        }
        ui.app.change_item(&ctx, "FW-1", |item| item.title = "Load it all".into());
        let id = ui.app.project_tabs()[0].id;
        ui.app.close_project(&ctx, id);
        ui.settle();
        assert_eq!(ui.projects(), ["*Other"]);
        if file_is_there {
            assert!(ui.disk("Flu Watch/board/FW-1.md").contains("# Load it all"));
            ui.app.open_folder(&ctx, ui.at("Flu Watch"));
            ui.settle();
            // Its tab is the second one now.
            ui.app.close_project(&ctx, ui.app.project_tabs()[0].id);
            ui.app.open_folder(&ctx, ui.at("Other"));
            ui.settle();
        } else {
            assert!(ui.message().starts_with("Flu Watch: The board could not be changed"), "{}", ui.message());
        }
    }
    // The board in front still follows its files.
    ui.make("Other/board/OT-2.md", "---\nkind: task\n---\n\n# Print\n");
    ui.app.look_at_board(&ctx);
    ui.settle();
    assert_eq!((ui.app.planning.board.items.len(), ui.app.board_is_busy()), (2, false));
}

#[test]
fn waiting_code_never_runs_in_another_project() {
    let mut ui = Ui::with_two();
    ui.echo(Language::R, "two/a.R", "x\n");
    ui.click("one");
    ui.echo(Language::R, "one/a.R", "x\n");
    let code = || crate::session::Code { text: "delete".into(), file: String::new(), line: 0, scope: crate::session::Scope::Part };
    ui.app.hold_code(Language::R, code());
    ui.click("two");
    ui.app.hold_code(Language::R, code());
    ui.click("Close Project one");
    assert_eq!(ui.app.renew(&ui.ctx.clone()), 1, "that of the closed one is gone");
    ui.finish();
    assert_eq!(ui.printed().len(), 1, "only its own: {:?}", ui.printed());
}

#[test]
fn a_project_never_closes_by_itself_later() {
    // The only other project is closed while this one is about to close.
    let mut ui = Ui::with_two();
    let ctx = ui.ctx.clone();
    ui.open("two/notes.txt");
    ui.typing("x");
    ui.app.save_all_and_leave(&ctx);
    ui.app.close_project(&ctx, ui.app.project_tabs()[0].id);
    ui.settle();
    assert!(ui.app.workspace.is_none(), "it was asked to close, and it was the only one");
    ui.app.open_folder(&ctx, ui.at("two"));
    ui.settle();
    ui.app.open_folder(&ctx, ui.at("one"));
    ui.settle();
    ui.ctrl(Key::Num1);
    ui.open("two/notes.txt");
    ui.typing("y");
    ui.ctrl(Key::S);
    assert_eq!(ui.projects(), ["*two", "one"]);

    // Nobody gives a name for a new page on a server.
    let Some(mut ui) = Ui::on_a_server() else { return };
    let ctx = ui.ctx.clone();
    ui.make("here/a.txt", "");
    ui.app.open_folder(&ctx, ui.at("here"));
    ui.settle();
    ui.ctrl(Key::Num1);
    ui.ctrl(Key::N);
    ui.typing("idea");
    ui.keys_of(Command::CloseFolder);
    ui.click("Save All");
    assert!(matches!(ui.asked_for(), Some(Pick::SaveAs(_))));
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.dialog.is_none() && ui.app.picker.is_none());
    ui.ctrl(Key::S);
    ui.app.picker.as_mut().unwrap().name = "idea.txt".into();
    ui.settle();
    ui.click("Save");
    assert_eq!((ui.projects().len(), ui.app.host(), ui.titles()), (2, Some("lab"), vec!["idea.txt".to_owned()]));
}

#[test]
fn a_place_that_was_found_opens_in_its_own_project() {
    let mut ui = Ui::with_two();
    ui.open("two/notes.txt");
    ui.typing("walrus ");
    ui.click("one");
    ui.app.run(&ui.ctx.clone(), Command::SearchEverywhere);
    ui.settle();
    ui.typing("walrus");
    wait(&mut ui);
    // It is found although it is not saved, and it is the same page.
    ui.click("Line 1: walrus beta");
    assert_eq!((ui.root(), ui.titles()), (ui.at("two").as_str(), vec!["notes.txt".to_owned()]));
    assert_eq!(ui.text(), "walrus beta\n");
    assert_eq!(ui.cursor(), 0..6);
    ui.click("one");
    assert!(ui.titles().is_empty());
}

#[test]
fn an_open_project_is_not_moved_to_the_bin() {
    let mut ui = Ui::with_two();
    let one = ui.at("one");
    ui.app.work(&ui.ctx.clone(), Which::Page, Work::Bin(vec![one]));
    ui.settle();
    assert!(ui.message().starts_with("This project is open.") && ui.dir.0.join("one/notes.txt").exists());
}

#[test]
fn closing_the_only_project_asks_about_running_code() {
    let mut ui = Ui::new();
    ui.echo(Language::R, "a.R", "wait");
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.keys_of(Command::CloseFolder);
    assert!(ui.sees("Closing it stops what is running: R"), "{:?}", ui.nodes);
    ui.click("Cancel");
    assert!(ui.app.workspace.is_some() && ui.app.code_is_running());
    ui.keys_of(Command::CloseFolder);
    ui.click("Close Project");
    assert!(ui.app.workspace.is_none() && ui.app.sessions.is_empty());
    assert_eq!(ui.titles(), ["a.R"], "the only project leaves its files in the window");
}

#[test]
fn a_name_is_for_the_project_that_asked() {
    let mut ui = Ui::with_two();
    let ctx = ui.ctx.clone();
    ui.ctrl(Key::N);
    ui.typing("idea");
    ui.ctrl(Key::S);
    // A folder that was still opening comes to the front now.
    ui.app.go_to_number(&ctx, 0);
    ui.settle();
    ui.app.picker.as_mut().unwrap().name = "idea.txt".into();
    ui.app.finish_picking(&ctx);
    ui.settle();
    assert_eq!((ui.root(), ui.disk("two/idea.txt")), (ui.at("two").as_str(), "idea".into()));
    assert!(ui.app.docs.iter().all(|d| !d.dirty));
}

#[test]
fn a_deployment_is_told_after_its_project_was_closed() {
    let mut ui = Ui::with_app();
    let ctx = ui.ctx.clone();
    ui.app.run(&ctx, Command::Deploy);
    ui.settle();
    let progress = std::sync::Arc::new(std::sync::Mutex::new(crate::deploy::Progress::default()));
    let deploy = ui.app.deploy.as_mut().unwrap();
    (deploy.running, deploy.title) = (Some(progress.clone()), "Visits".into());
    ui.app.dialog = None;
    ui.make("Other/a.R", "1\n");
    ui.app.open_folder(&ctx, ui.at("Other"));
    ui.settle();
    ui.app.close_project(&ctx, ui.app.project_tabs()[0].id);
    ui.settle();
    *progress.lock().unwrap() = crate::deploy::Progress { made: Some(crate::settings::Deployment { guid: "7".into(), ..Default::default() }), end: Some(Ok(())), ..Default::default() };
    ui.frame(vec![]);
    ui.settle();
    assert_eq!(ui.message(), "Flu Watch: Visits is on Posit Connect now");
    assert_eq!(ui.app.settings.deployments.len(), 1, "the next one replaces it");
    assert!(ui.app.deploy.is_none());
}

#[test]
fn projects_come_back_together_with_their_drive() {
    let mut ui = Ui::with_two();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.make("drive/three/c.txt", "gamma\n");
    ui.app.open_folder(&ui.ctx.clone(), ui.at("drive/three"));
    ui.settle();
    ui.app.clear_desk();
    let drive = |name: &str| ui.dir.0.join(name);
    fs::rename(drive("drive"), drive("unplugged")).unwrap();
    let mut again = started_again(&keep);
    assert_eq!(again.projects(), ["one", "*two"], "the closest one takes its place");
    again.click("one");
    again.app.clear_desk();
    fs::rename(drive("unplugged"), drive("drive")).unwrap();
    let mut again = started_again(&keep);
    assert_eq!(again.projects(), ["*one", "two", "three"]);
    again.app.clear_desk();
}

#[test]
fn files_that_arrive_late_stay_with_their_project() {
    let mut ui = Ui::with_two();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.open("two/notes.txt");
    ui.click("one");
    ui.open("one/a.R");
    ui.app.clear_desk();

    // Somebody goes through the tabs faster than their files are read.
    let mut again = started_again(&keep);
    let ctx = again.ctx.clone();
    again.app.go_to_number(&ctx, 1);
    again.app.go_to_number(&ctx, 0);
    again.app.clear_desk();
    let mut again = started_again(&keep);
    again.click("two");
    assert_eq!(again.titles(), ["notes.txt"]);
    again.click("one");
    again.app.clear_desk();

    let mut again = started_again(&keep);
    let ctx = again.ctx.clone();
    again.app.go_to_number(&ctx, 1);
    again.app.close_project(&ctx, again.app.project_tabs()[1].id);
    again.settle();
    assert_eq!((again.projects(), again.titles()), (vec!["*one".to_owned()], vec!["a.R".to_owned()]));
    again.app.clear_desk();
}

#[test]
fn unsaved_work_comes_back_to_the_closest_folder() {
    let mut ui = Ui::empty();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.make("outer/a.R", "1\n");
    ui.make("outer/inner/x.R", "2\n");
    for name in ["outer", "outer/inner"] {
        ui.app.open_folder(&ui.ctx.clone(), ui.at(name));
        ui.settle();
    }
    ui.open("outer/inner/x.R");
    ui.typing("precious ");
    std::thread::sleep(Duration::from_millis(1_050));
    ui.app.tend(&ui.ctx.clone());
    drop(std::mem::take(&mut ui.app.keeper));
    let mut again = started_again(&keep);
    assert_eq!((again.projects(), again.titles(), again.text()), (vec!["outer".to_owned(), "*inner".into()], vec!["x.R".to_owned()], "precious 2\n".into()));
    again.app.clear_desk();
}

#[test]
fn a_sleeping_project_that_moves_keeps_its_files() {
    let mut ui = Ui::with_two();
    let keep = ui.dir.0.join("keep");
    ui.app.keep_safe(&ui.ctx.clone(), &keep);
    ui.open("two/notes.txt");
    ui.click("one");
    ui.app.clear_desk();
    let mut again = started_again(&keep);
    again.app.work(&again.ctx.clone(), Which::Page, Work::Rename { path: ui.at("two"), name: "second".into() });
    again.settle();
    again.click("second");
    assert_eq!((again.projects(), again.titles()), (vec!["one".to_owned(), "*second".into()], vec!["notes.txt".to_owned()]));
    again.app.clear_desk();
}

#[test]
fn the_question_before_closing_is_where_the_user_is() {
    let mut ui = Ui::with_two();
    ui.open("two/notes.txt");
    ui.typing("x");
    // Files are still being copied for the other project when the window is asked to close.
    ui.app.working += 1;
    ui.frame_with(vec![], true);
    ui.app.working -= 1;
    let ctx = ui.ctx.clone();
    ui.app.within_number(0, |app| app.finish_leaving(&ctx));
    ui.settle();
    assert!(ui.sees("Save your changes before closing?"), "{:?}", ui.app.dialog.is_some());
}

#[test]
fn a_project_that_moves_keeps_its_tab() {
    let mut ui = Ui::with_two();
    ui.click("one");
    ui.open("one/notes.txt");
    ui.click("two");
    let one = ui.at("one");
    ui.app.work(&ui.ctx.clone(), Which::Page, Work::Rename { path: one, name: "first".into() });
    ui.settle();
    assert_eq!((ui.projects(), ui.root()), (vec!["first".to_owned(), "*two".into()], ui.at("two").as_str()));
    ui.click("first");
    ui.typing("x");
    ui.ctrl(Key::S);
    assert_eq!(ui.disk("first/notes.txt"), "xalpha\n");
}

#[test]
fn projects_with_the_same_name_say_where_they_are() {
    let mut ui = Ui::empty();
    for place in ["mine", "team"] {
        ui.make(&format!("{place}/Flu/a.R"), "1\n");
        ui.app.open_folder(&ui.ctx.clone(), ui.at(&format!("{place}/Flu")));
        ui.settle();
    }
    assert_eq!(ui.projects(), ["Flu in mine", "*Flu in team"]);
}

#[test]
fn boards_are_watched_behind_the_one_in_front() {
    let mut ui = Ui::with_board(&["kind: task|Load"]);
    ui.make("Other/a.R", "1\n");
    ui.app.watch_board(&ui.ctx.clone());
    ui.app.open_folder(&ui.ctx.clone(), ui.at("Other"));
    ui.settle();
    ui.make("Flu Watch/board/FW-2.md", "---\nkind: task\n---\n\n# Draw\n");
    ui.wait_for(|ui| ui.app.board_of_number(0) == 2);
    assert_eq!(ui.app.planning.board.items.len(), 0);
}

#[test]
fn language_servers_rest_after_a_while() {
    let mut ui = Ui::with_help("a = 1\n");
    assert!(ui.app.help.is_running());
    ui.make("other/a.txt", "");
    ui.app.open_folder(&ui.ctx.clone(), ui.at("other"));
    ui.settle();
    assert!(ui.app.within(0, |app| app.help.is_running()));
    ui.app.long_ago(0, Duration::from_secs(700));
    ui.frame(vec![]);
    assert!(!ui.app.within(0, |app| app.help.is_running()));
}

#[test]
fn smoke_many_projects_at_every_size() {
    let mut ui = Ui::empty();
    let long = "a very long name for a project ".repeat(6);
    let names: Vec<String> = (1..=12).map(|i| format!("{i} {}", if i % 3 == 0 { long.trim() } else { "short" })).collect();
    for name in &names {
        ui.make(&format!("{name}/a.txt"), "a\n");
        ui.app.open_folder(&ui.ctx.clone(), ui.at(name));
        ui.settle();
    }
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
        ui.size = size;
        ui.settle();
        for number in [0, 11, 5] {
            ui.app.go_to_number(&ui.ctx.clone(), number);
            ui.settle();
            ui.rest();
            if size.x >= 720.0 {
                let tab = ui.nodes.iter().find(|n| n.0.starts_with(&names[number][..names[number].len().min(8)])).expect("the tab in front is on screen").1;
                assert!(tab.left() >= 0.0 && tab.left() < size.x - 60.0, "{number} at {size}: {tab}");
            }
        }
    }
}

// ---- The split screen, and the cloud

impl Ui {
    /// The shells of the project in front, and whether the panel with them is on screen.
    fn below(&self) -> (Vec<u64>, bool) {
        (self.app.terminals.iter().map(|t| t.id).collect(), self.app.results_shown())
    }

    fn task_titles(&self) -> Vec<String> {
        self.app.task_tabs().iter().map(|t| t.title.clone()).collect()
    }

    fn has_keyboard(&self, id: eframe::egui::Id) -> bool {
        self.ctx.memory(|m| m.has_focus(id))
    }

    /// Start a conversation with an agent beside the others.
    fn ask_anew(&mut self, text: &str) {
        self.app.agents.current = None;
        self.ask(text);
    }
}

#[test]
fn the_split_screen_has_a_place_for_code_a_terminal_and_agents() {
    let mut ui = Ui::new();
    ui.open("main.rs");
    ui.app.settings.show_agents = false;
    ui.settle();
    ui.click("Split Screen");
    assert!(ui.app.settings.split && ui.sees("Hide Agents") && ui.sees("Hide Results") && ui.sees("main.rs"));
    assert_eq!((ui.below().0.len(), ui.below().1), (1, true), "a shell is ready");
    ui.typing("// ");
    assert!(ui.text().starts_with("// fn main()"), "what is typed still goes to the file");

    // The terminal stays, whatever page is open above it.
    ui.keys_of(Command::ShowBoard);
    assert!(ui.app.planning.shown && ui.below().1 && ui.sees("Close Terminal"));
    ui.keys_of(Command::ShowTerminal);
    assert!(ui.app.planning.shown, "going to the terminal closes nothing");
    ui.click("Close Terminal");
    assert_eq!(ui.below(), (vec![], true), "the place is kept for the next one");
    ui.click("Terminal");
    assert_eq!(ui.below().0.len(), 1);
    ui.click("Hide Results");
    assert!(!ui.below().1);
    ui.keys_of(Command::ToggleResults);
    assert!(ui.below().1 && ui.app.planning.shown);

    // Without it everything is as before.
    ui.keys_of(Command::SplitScreen);
    assert!(!ui.app.settings.split && !ui.below().1, "the board has the whole height again");
    assert_eq!(ui.app.terminals.len(), 1, "what runs goes on");
}

#[test]
fn without_a_folder_there_is_nothing_to_split() {
    let mut ui = Ui::empty();
    ui.app.run(&ui.ctx.clone(), Command::SplitScreen);
    ui.settle();
    assert_eq!((ui.message(), ui.app.settings.split), ("Open a folder first".into(), false));
    // It was on the last time, and no folder is open now.
    ui.app.settings.split = true;
    ui.settle();
    assert!(ui.app.terminals.is_empty() && !ui.sees("Hide Results"));
}

#[test]
fn every_project_has_its_own_terminal_in_the_split_screen() {
    let mut ui = Ui::with_two();
    ui.click("Split Screen");
    let two = ui.below().0;
    assert_eq!(ui.app.within_number(0, |app| app.terminals.len()), 0, "one that nobody has looked at starts nothing");
    ui.click("one");
    let one = ui.below().0;
    assert!(one.len() == 1 && one != two);
    ui.click("Hide Results");
    ui.click("two");
    assert_eq!(ui.below(), (two, true));
    ui.click("one");
    assert_eq!(ui.below(), (one, false), "what was hidden here stays hidden here");
    // Asking for the split screen again brings everything back.
    ui.click("Split Screen");
    ui.click("Split Screen");
    assert!(ui.below().1 && ui.below().0.len() == 1);

    // The only project is closed, and another one opened.
    for closes in [true, false] {
        let mut ui = Ui::new();
        ui.make("Other/a.R", "x\n");
        ui.click("Split Screen");
        let first = ui.below().0;
        if closes {
            ui.click("Close Terminal");
            ui.click("Hide Results");
        }
        ui.keys_of(Command::CloseFolder);
        ui.app.open_folder(&ui.ctx.clone(), ui.at("Other"));
        ui.settle();
        assert!(ui.below().1);
        let shell = ui.app.terminal().expect("a terminal is on show");
        assert!(!first.contains(&shell.id) && shell.start.folder.as_deref().is_some_and(|f| f.ends_with("Other")));
    }

    // The terminal that the user is looking at stays in front.
    let mut ui = Ui::new();
    ui.open("main.rs");
    for _ in 0..2 {
        ui.app.new_terminal(&ui.ctx.clone(), None);
    }
    let first = ui.app.terminals[0].id;
    ui.app.go_to_terminal(first);
    ui.settle();
    ui.click("Split Screen");
    assert_eq!((ui.app.results.terminal, ui.app.terminals.len()), (Some(first), 2));

    // Results that are on show are not covered.
    let mut ui = Ui::new();
    ui.echo(Language::R, "a.R", "x\n");
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.finish();
    ui.click("Split Screen");
    assert!(ui.app.results.terminal.is_none() && ui.app.terminals.len() == 1);
}

#[test]
fn a_server_is_only_asked_for_a_terminal_when_the_user_wants_one() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    ui.keys_of(Command::SplitScreen);
    assert_eq!(ui.below(), (vec![], true));
    assert!(ui.sees("Terminal"));
}

#[test]
fn conversations_have_tabs_in_the_split_screen() {
    let mut ui = Ui::new();
    ui.click("Split Screen");
    ui.ask("First");
    ui.hear(Message::Done);
    ui.ask_anew("Second");
    assert_eq!(ui.task_titles(), ["First", "Second"]);
    assert!(ui.sees("Second, Working") && !ui.sees("Close Second"), "one that works cannot be lost");
    assert!(!ui.sees("Other Conversations"));
    ui.click("First");
    assert_eq!(ui.app.agents.current, Some(1));
    ui.click("Close First");
    assert_eq!((ui.task_titles(), ui.app.agents.current), (vec!["Second".to_owned()], Some(2)), "the next one takes its place");
    // It is not gone.
    ui.click("Other Conversations");
    ui.click("First");
    assert_eq!((ui.task_titles(), ui.app.agents.current), (vec!["First".to_owned(), "Second".into()], Some(1)));
    ui.click("New Task");
    assert_eq!(ui.app.agents.current, None);
    assert!(ui.has_keyboard(crate::agent_view::ask_id()));

    // A change to decide on keeps the tab as well.
    ui.click("Second, Working");
    ui.propose("notes.txt", "better\n");
    ui.hear(Message::Done);
    assert!(ui.sees("Second, 1 change to review") && !ui.sees("Close Second"));
    ui.click("Review Change");
    ui.click("Accept notes.txt");
    ui.click("Close Second");
    assert_eq!(ui.task_titles(), ["First"]);
}

#[test]
fn whoever_only_has_agents_elsewhere_still_finds_their_conversations() {
    let mut ui = Ui::new();
    ui.click("Split Screen");
    ui.ask("First");
    ui.hear(Message::Done);
    ui.app.agents.connected.clear();
    ui.settle();
    ui.click("Close First");
    assert!(ui.app.agents.current.is_none() && !ui.sees("New Task"));
    ui.app.agents.task(1).unwrap().put_away = false;
    ui.settle();
    ui.click("First");
    assert_eq!(ui.app.agents.current, Some(1));
}

#[test]
fn conversations_of_other_projects_stay_with_them() {
    let mut ui = Ui::with_two();
    ui.click("Split Screen");
    ui.ask("Look at two");
    ui.click("one");
    ui.ask_anew("Look at one");
    assert_eq!(ui.task_titles(), ["Look at one"]);
    ui.click("Other Conversations");
    ui.click("Look at two");
    assert_eq!((ui.root(), ui.task_titles()), (ui.at("two").as_str(), vec!["Look at two".to_owned()]));

    // Its project is closed, and nothing else would say that it waits.
    ui.click("one, is working");
    ui.app.close_project(&ui.ctx.clone(), ui.app.project_tabs()[1].id);
    ui.settle();
    ui.app.go_to_task(&ui.ctx.clone(), Some(2));
    ui.settle();
    assert_eq!(ui.task_titles(), ["Look at one"]);
    ui.app.agents.task(1).unwrap().asks = true;
    assert_eq!(ui.task_titles(), ["Look at two", "Look at one"]);
}

#[test]
fn the_keyboard_goes_from_pane_to_pane() {
    let mut ui = Ui::new();
    ui.app.agents.connected = vec![Agent::Claude];
    ui.open("notes.txt");
    let page = crate::editor::id(ui.app.active_doc().unwrap());
    ui.click("Split Screen");
    let shell = crate::terminal_view::id(ui.below().0[0]);
    let ask = crate::agent_view::ask_id();
    assert!(ui.has_keyboard(page));
    for id in [shell, ask, page, shell] {
        ui.keys_of(Command::NextPane);
        assert!(ui.has_keyboard(id));
    }
    for id in [page, ask] {
        ui.keys_of(Command::PreviousPane);
        assert!(ui.has_keyboard(id));
    }
    assert_eq!(ui.app.terminals[0].given(), "", "the program got none of these keys");

    // Here the keys for tabs are about conversations.
    ui.ask("First");
    ui.ask_anew("Second");
    ui.click("Second, Working");
    ui.app.agents.focus = true;
    ui.settle();
    let mut seen = Vec::new();
    for _ in 0..3 {
        ui.keys_of(Command::NextTab);
        seen.push(ui.app.agents.current);
    }
    assert_eq!(seen, [None, Some(1), Some(2)]);
    ui.keys_of(Command::PreviousTab);
    assert_eq!((ui.app.agents.current, ui.has_keyboard(ask)), (Some(1), true));

    // Without the split screen the key belongs to the program in the terminal.
    ui.app.settings.split = false;
    ui.app.go_to_terminal(ui.below().0[0]);
    ui.settle();
    ui.keys_of(Command::NextPane);
    assert!(ui.has_keyboard(shell) && !ui.app.terminals[0].given().is_empty());
}

#[test]
fn the_cloud_says_when_an_agent_writes() {
    let mut ui = Ui::new();
    for split in [false, true] {
        ui.app.settings.split = split;
        ui.ask_anew("Explain it");
        assert!(ui.sees("Claude Code is working"));
        ui.app.hear(&ui.ctx.clone(), ui.app.agents.current.unwrap(), Message::Say("It begins".into()));
        ui.frame(vec![]);
        ui.frame(vec![]);
        assert!(ui.sees("Claude Code is writing"), "{:?}", ui.nodes);
        // Nothing comes for a while.
        for _ in 0..90 {
            ui.frame(vec![]);
        }
        assert!(ui.sees("Claude Code is working"));
        ui.app.agents.tasks.last_mut().unwrap().asks = true;
        ui.settle();
        assert!(ui.sees("Claude Code waits for your answer") && ui.sees("Stop"));
        ui.app.agents.tasks.last_mut().unwrap().asks = false;
        ui.hear(Message::Done);
        assert!(!ui.sees("Stop") && !ui.sees("Claude Code is working"));
    }
    // One that was switched off while it works can still be stopped.
    ui.ask("Go on");
    ui.app.agents.connected.clear();
    ui.settle();
    assert!(ui.sees("Claude Code is working") && ui.sees("Stop"));
    ui.app.agents.connected = vec![Agent::Claude];
    // In a low window the words matter more.
    ui.size = vec2(1280.0, 330.0);
    ui.ask("Go on");
    assert!(ui.sees("Claude Code is working") && ui.sees("Stop"));
}

// ---- A scientific app

impl Ui {
    /// A new project with a core and three ways to use it, and its page on show. Its tests print this.
    fn with_parts(said: &str, tools: crate::chain::Tools) -> Self {
        let mut ui = Self::empty();
        let home = ui.at("Projects");
        let draft = crate::project::Draft { name: "Flu Season".into(), kind: crate::project::Kind::App, ..Default::default() };
        let root = crate::project::create(&home, &draft).unwrap();
        let said = said.to_owned();
        ui.app.chain.hands = Some(crate::chain::Hands {
            look: std::sync::Arc::new(move |_| tools.clone()),
            test: std::sync::Arc::new(move |_, _, _, hear| {
                said.lines().for_each(hear);
                Ok(())
            }),
        });
        ui.app.open_folder(&ui.ctx, root);
        ui.settle();
        ui.click("App");
        ui
    }

    fn all_tools() -> crate::chain::Tools {
        crate::chain::Tools { cargo: Some("/tools/cargo".into()), browser: true }
    }

    /// The tests of the core, until they are over.
    fn check_core(&mut self) {
        self.click("Check");
        self.wait_for(|ui| ui.app.chain.check.as_ref().is_some_and(|c| !c.runs()));
    }
}

#[test]
fn a_scientific_app_is_shown_from_the_research_to_the_data() {
    let right = crate::cargo::tests::FAILING.replace("FAILED", "ok");
    let mut ui = Ui::with_parts(&right, Ui::all_tools());
    // Tall enough for all of it.
    ui.size.y = 1100.0;
    ui.settle();
    for name in ["Research", "Core", "In a browser", "In a window", "On a server", "Shared Data", "Weekly visits", "Run estimate.R"] {
        assert!(ui.sees(name), "{name}: {:?}", ui.nodes);
    }
    assert!(ui.sees("It decides what is right. R wrote down what it finds just now."), "{:?}", ui.nodes);
    assert!(ui.sees("Nobody is named as its owner yet. The file changed just now."), "{:?}", ui.nodes);

    // The core comes before anybody uses it.
    ui.check_core();
    assert!(ui.sees("It finds the same as R. All 4 tests pass."), "{:?}", ui.nodes);

    // The page opens as soon as the server answers, and only once.
    ui.click("Open in Browser");
    let terminal = ui.app.terminals.last_mut().unwrap();
    assert_eq!((terminal.name(), terminal.start.program.as_str(), terminal.start.args.join(" ").as_str()), ("Browser", "/tools/cargo", "run -p build-app -- serve"));
    assert!(terminal.start.given.contains(&("PORT".into(), "3000".into())), "{:?}", terminal.start.given);
    assert!(!terminal.focus, "the keyboard stays on the page");
    terminal.print("    Building [==>   ] 12/231: arrow\r\n");
    ui.settle();
    assert!(ui.sees("Building, 12 of 231 parts are done…") && ui.opened.is_empty(), "{:?}", ui.nodes);
    ui.app.terminals[0].print("Ready at http://127.0.0.1:3000\r\n");
    ui.settle();
    ui.settle();
    assert_eq!(ui.opened, ["http://127.0.0.1:3000"]);
    assert!(ui.sees("It answers at http://127.0.0.1:3000, only on this computer."), "{:?}", ui.nodes);

    // One server is enough for both.
    assert!(ui.sees("The server behind the page answers other programs, too.") && !ui.sees("Start Server"), "{:?}", ui.nodes);
    ui.click("Stop");
    assert!(ui.app.terminals.is_empty());
    ui.click("Start Server");
    ui.click("Open in Browser");
    assert_eq!(ui.app.terminals.iter().map(|t| t.name()).collect::<Vec<_>>(), ["Browser"], "it takes the place of the other");
    ui.click("Stop");

    ui.click("Open Window");
    ui.app.terminals[0].ended = Some("It has ended with exit code 101.".into());
    ui.settle();
    assert!(ui.sees("It did not work. The terminal says why.") && ui.sees("Show Terminal"), "{:?}", ui.nodes);
    ui.click("Build for Others");
    assert_eq!(ui.app.terminals.last().unwrap().start.args.last().unwrap(), "desktop");

    // Escape goes back, and the shortcut comes here again.
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(!ui.app.chain.shown);
    ui.press(CTRL_SHIFT, Key::A);
    assert!(ui.app.chain.shown && ui.sees("It finds the same as R. All 4 tests pass."), "the result is still there");
}

#[test]
fn a_core_that_disagrees_with_r_is_a_task_for_the_agent() {
    let mut ui = Ui::with_parts(crate::cargo::tests::FAILING, Ui::all_tools());
    ui.check_core();
    assert!(ui.sees("It does not find the same as R.") && ui.sees("the core finds the same as r"), "{:?}", ui.nodes);
    assert!(ui.sees("effect at level 0.95: the core has 16.83333333333333, R has 17.5"), "{:?}", ui.nodes);
    // The numbers may come from data, so they are not in the request.
    ui.click("Copy a Request for Your Agent");
    assert!(ui.copied.contains("the test the_core_finds_the_same_as_r fails (core/tests/agrees_with_r.rs:17)") && !ui.copied.contains("17.5"), "{}", ui.copied);
    assert!(ui.copied.contains("research decides what is right, so leave core/tests/from_r.csv as it is"), "{}", ui.copied);
    ui.click("agrees_with_r.rs, line 17");
    assert!(ui.app.page_shown() && ui.front_doc().unwrap().path.as_ref().unwrap().ends_with("agrees_with_r.rs"));
    let at = ui.cursor().start;
    assert_eq!(ui.text().chars().take(at).filter(|c| *c == '\n').count(), 16);

    let mut ui = Ui::with_parts(crate::cargo::tests::BROKEN, Ui::all_tools());
    ui.check_core();
    assert!(ui.sees("The code does not compile.") && ui.sees("mismatched types") && ui.sees("lib.rs, line 52"), "{:?}", ui.nodes);

    // A change to the core makes the result old.
    ui.app.chain.check = None;
    let mut ui = Ui::with_parts(&crate::cargo::tests::FAILING.replace("FAILED", "ok"), Ui::all_tools());
    ui.check_core();
    std::thread::sleep(Duration::from_millis(30));
    ui.make("Projects/Flu Season/core/src/lib.rs", "//! Another core.\n");
    let ctx = ui.ctx.clone();
    ui.app.check_files(&ctx);
    ui.settle();
    assert!(ui.sees("Something has changed since these tests ran."), "{:?}", ui.nodes);
}

#[test]
fn what_is_missing_for_an_app_is_one_click_away() {
    let mut ui = Ui::with_parts("", crate::chain::Tools::default());
    assert!(ui.sees("Rust is not installed on this computer. It needs no administrator.") && !ui.sees("Open in Browser"), "{:?}", ui.nodes);
    ui.click("Get Rust");
    assert_eq!(ui.opened, ["https://rustup.rs"]);

    let mut ui = Ui::with_parts("", crate::chain::Tools { browser: false, ..Ui::all_tools() });
    assert!(ui.sees("Rust still needs its part for browsers.") && ui.sees("Open Window"), "{:?}", ui.nodes);
    ui.click("Get It");
    let start = &ui.app.terminals[0].start;
    assert!(start.program.contains("rustup") && start.args == ["target", "add", "wasm32-unknown-unknown"], "{start:?}");

    // Other projects have no such page.
    let mut ui = Ui::new();
    assert!(!ui.sees("App"));
    ui.app.run(&ui.ctx.clone(), Command::ShowApp);
    ui.settle();
    assert!(!ui.app.chain.shown && ui.message().contains("Scientific App"), "{}", ui.message());
}

impl Ui {
    /// A new project of the kind Rust Program, and its page on show. Its tests print this.
    fn with_rust(said: &str, tools: crate::chain::Tools) -> Self {
        let mut ui = Self::empty();
        let home = ui.at("Projects");
        let draft = crate::project::Draft { name: "Clinic Totals".into(), kind: crate::project::Kind::Rust, ..Default::default() };
        let root = crate::project::create(&home, &draft).unwrap();
        let said = said.to_owned();
        ui.app.chain.hands = Some(crate::chain::Hands {
            look: std::sync::Arc::new(move |_| tools.clone()),
            test: std::sync::Arc::new(move |_, _, _, hear| {
                said.lines().for_each(hear);
                Ok(())
            }),
        });
        ui.app.open_folder(&ui.ctx, root);
        ui.settle();
        ui
    }
}

#[test]
fn a_rust_program_is_checked_and_run() {
    let mut ui = Ui::with_rust(&crate::cargo::tests::FAILING.replace("FAILED", "ok"), Ui::all_tools());
    ui.click("App");
    assert!(ui.sees("Code") && ui.sees("Program") && ui.sees("clinic-totals") && !ui.sees("Research") && !ui.sees("Shared Data"), "{:?}", ui.nodes);
    assert!(ui.sees("Its tests have not run since you opened the project."));
    ui.check_core();
    assert!(ui.sees("All 4 tests pass."), "{:?}", ui.nodes);
    ui.click("Run");
    let start = &ui.app.terminals[0].start;
    assert_eq!((start.name.as_str(), &start.args[..]), ("clinic-totals", &["run", "-p", "clinic-totals", "--bin", "clinic-totals"].map(str::to_owned)[..]));
    assert!(ui.app.results.shown && ui.app.results.terminal == Some(ui.app.terminals[0].id), "what it prints is on show");
    assert!(ui.app.chain.shown && ui.sees("Stop"), "{:?}", ui.nodes);
    ui.click("Stop");
    assert!(ui.app.terminals.is_empty());
    ui.click("Build for Others");
    assert_eq!(ui.app.terminals[0].start.args[..2], ["build", "--release"]);
    assert!(ui.sees("For others: building…"), "{:?}", ui.nodes);
}

#[test]
fn a_rust_file_runs_its_program() {
    let mut ui = Ui::with_rust("", Ui::all_tools());
    ui.open("Projects/Clinic Totals/src/lib.rs");
    ui.press(CTRL, Key::Enter);
    assert!(ui.message().contains("Rust runs as a whole"), "{}", ui.message());
    // Nobody has looked for Cargo yet, so that comes first.
    assert!(ui.app.chain.tools.is_none());
    ui.press(CTRL_SHIFT, Key::Enter);
    ui.settle();
    assert_eq!(ui.app.terminals.len(), 1);
    ui.press(CTRL_SHIFT, Key::Enter);
    ui.settle();
    assert_eq!(ui.app.terminals.len(), 1, "a second time takes the place of the first");
    ui.open("Projects/Clinic Totals/src/lib.rs");
    ui.typing("// not saved\n");
    ui.press(CTRL_SHIFT, Key::Enter);
    assert!(ui.message().contains("Save your work first"), "{}", ui.message());

    // Without Rust, the page says how to get it.
    let mut ui = Ui::with_rust("", crate::chain::Tools::default());
    ui.open("Projects/Clinic Totals/src/main.rs");
    ui.press(CTRL_SHIFT, Key::Enter);
    ui.settle();
    ui.press(CTRL_SHIFT, Key::Enter);
    ui.settle();
    assert!(ui.app.chain.shown && ui.sees("Get Rust") && ui.app.terminals.is_empty(), "{:?}", ui.nodes);
}

#[test]
fn smoke_a_rust_program_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let mut ui = Ui::with_rust(crate::cargo::tests::BROKEN, Ui::all_tools());
        ui.app.run(&ui.ctx.clone(), Command::ShowApp);
        ui.settle();
        ui.check_core();
        ui.size = size;
        ui.settle();
    }
}

#[test]
fn the_research_runs_in_the_usual_session() {
    let mut ui = Ui::with_parts("", Ui::all_tools());
    ui.pretend(Language::R);
    ui.click("Run estimate.R");
    ui.finish();
    let run = ui.app.sessions[0].runs.last().unwrap();
    assert!(run.code.text.contains("Difference in differences") && run.code.file.ends_with("estimate.R"), "{:?}", run.code);
    ui.settle();
    assert!(!ui.app.chain.running && ui.app.results.shown && ui.app.chain.shown);
}

#[test]
fn smoke_a_scientific_app_at_every_size() {
    for size in [vec2(720.0, 460.0), vec2(1280.0, 800.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0)] {
        let mut ui = Ui::with_parts(crate::cargo::tests::FAILING, Ui::all_tools());
        ui.check_core();
        ui.app.start_way(&ui.ctx.clone(), crate::chain::Way::Window);
        ui.size = size;
        ui.settle();
        ui.press(Modifiers::NONE, Key::Escape);
        assert!(!ui.app.chain.shown);
    }
}

// ---- Maps

/// Every question about a map that the pretended R could not answer.
static UNREADABLE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

impl Ui {
    /// Wait until the picture shows what the page asked for last.
    fn drawn(&mut self) {
        let start = Instant::now();
        loop {
            self.settle();
            let map = self.app.map().expect("a map is open");
            let ready = map.layers.iter().all(|l| l.about.is_some() || l.trouble.is_some()) && map.picture.is_some() && map.layers.iter().all(|l| l.by.is_none() || l.shade.is_some());
            if ready && map.picked.as_ref().is_none_or(|p| p.row.is_some()) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "the map did not appear: {:?}", self.nodes);
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(3));
            self.settle();
        }
    }

    /// Where the map is on the screen.
    fn canvas(&self) -> Rect {
        self.nodes.iter().find(|(l, _)| l.starts_with("Map ") && l.contains("Arrows move it")).unwrap_or_else(|| panic!("there is no map: {:?}", self.nodes)).1
    }

    /// A project with a file that holds a map, and R behind it.
    fn with_map() -> Self {
        let mut ui = Self::new();
        ui.echo(Language::R, "island.R", "library(sf)\n");
        ui.write("districts.gpkg", "SQLite format 3");
        ui.write("clinics.geojson", "{}");
        ui.size = vec2(1500.0, 1200.0);
        let folder = ui.dir.0.to_string_lossy().into_owned();
        ui.app.open_folder(&ui.ctx.clone(), folder);
        ui.settle();
        ui
    }
}

#[test]
fn a_file_with_a_map_opens_as_a_map() {
    let mut ui = Ui::with_map();
    ui.open("districts.gpkg");
    ui.drawn();
    assert!(ui.sees("19 areas") && ui.sees("Shade by a column…") || ui.sees_part("Shade by a column…"), "{:?}", ui.nodes);
    assert!(ui.sees("WGS 84 / UTM zone 7N, in meters") || ui.sees_part("UTM zone 7N"), "{:?}", ui.nodes);

    // Another layer from the menu.
    ui.click("Add Layer…");
    let menu = ui.nodes.iter().filter(|(l, _)| l == "clinics.geojson").map(|(_, r)| r.center()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    ui.click_at(menu);
    ui.drawn();
    assert_eq!(ui.app.map().unwrap().layers.len(), 2);
    assert!(ui.sees("32 points"), "{:?}", ui.nodes);

    // Colours for a column, with a legend that says what they mean.
    let label = ui.nodes.iter().map(|n| n.0.clone()).find(|l| l.starts_with("districts.gpkg: Shade")).unwrap();
    ui.click(&label);
    ui.click("people");
    ui.drawn();
    assert!(ui.sees("districts.gpkg: Shaded by people"), "{:?}", ui.nodes);
    let shade = ui.app.map().unwrap().layers[0].shade.as_ref().unwrap();
    assert_eq!((shade.legend.len(), shade.legend.iter().map(|l| l.2).sum::<usize>()), (5, 19));

    // The middle of the island is a district, and its row appears.
    let middle = ui.canvas().center();
    ui.click_at(middle);
    ui.drawn();
    assert!(ui.nodes.iter().any(|(l, _)| l == "district") && ui.sees("people"), "{:?}", ui.nodes);
    let picked = ui.app.map().unwrap().picked.as_ref().unwrap();
    let (row, values) = picked.row.as_ref().unwrap();
    assert_eq!(*row, picked.shape + 1);
    assert_eq!(values.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), ["district", "people"]);
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.map().is_some_and(|m| m.picked.is_none()), "the first Esc only lets go of the place");
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.map().is_none(), "the second one goes back");
}

#[test]
fn a_map_is_used_with_keys_alone() {
    let mut ui = Ui::with_map();
    ui.open("districts.gpkg");
    ui.drawn();
    let scale = |ui: &mut Ui| match ui.app.map().unwrap().aim {
        crate::map_paint::Aim::At(view) => view.scale,
        _ => panic!("the view should be known"),
    };
    ui.press(Modifiers::NONE, Key::Plus);
    let near = scale(&mut ui);
    ui.press(Modifiers::NONE, Key::Minus);
    assert!((scale(&mut ui) / near - 1.5).abs() < 1e-6);
    ui.press(Modifiers::NONE, Key::ArrowLeft);
    ui.press(Modifiers::NONE, Key::Enter);
    ui.drawn();
    assert!(ui.app.map().unwrap().picked.is_some(), "Enter chooses what is in the middle");
    ui.press(Modifiers::NONE, Key::Num0);
    ui.drawn();
    assert!(!ui.sees("Start R"));
}

#[test]
fn a_table_of_r_opens_as_a_map_and_leads_back_to_its_rows() {
    let mut ui = Ui::with_map();
    ui.open("island.R");
    ui.app.run(&ui.ctx.clone(), Command::RunFile);
    ui.finish();
    ui.app.open_row(Language::R, "clinics", 3);
    ui.settle();
    ui.click("Map");
    ui.drawn();
    let map = ui.app.map().unwrap();
    assert_eq!(map.title(), "clinics");
    map.pick(Some((map.layers[0].id, 4)));
    ui.drawn();
    assert!(ui.sees("Row 5 of clinics") || ui.sees_part("Clinic 5"), "{:?}", ui.nodes);
    ui.click("Show in Table");
    assert!(ui.app.map().is_none() && ui.app.table().is_some_and(|t| t.title() == "clinics" && t.picked == Some((4, 0))), "{:?}", ui.app.table().map(|t| t.picked));
}

#[test]
fn a_map_needs_r_and_says_so() {
    let mut ui = Ui::new();
    ui.write("districts.gpkg", "SQLite format 3");
    ui.open("districts.gpkg");
    // Which R it should be is asked once, and nothing starts before that.
    assert!(matches!(ui.app.dialog, Some(Dialog::Start(_))) && ui.app.map().is_some());
    ui.press(Modifiers::NONE, Key::Escape);
    assert!(ui.app.dialog.is_none() && ui.app.sessions.is_empty());
    assert!(ui.sees("Start R"), "{:?}", ui.nodes);
    ui.click("Start R");
    assert!(matches!(ui.app.dialog, Some(Dialog::Start(_))));
}

#[test]
fn a_map_that_cannot_be_read_is_asked_for_once() {
    let mut ui = Ui::with_map();
    ui.write("broken.geojson", "{");
    ui.open("broken.geojson");
    let start = Instant::now();
    while ui.app.map().unwrap().layers[0].trouble.is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "it should say that it cannot be read");
        ui.settle();
        std::thread::sleep(Duration::from_millis(2));
    }
    let folder = ui.dir.0.file_name().unwrap().to_string_lossy().into_owned();
    let asked = || UNREADABLE.lock().unwrap().iter().filter(|name| name.contains(&folder)).count();
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(2));
        ui.settle();
    }
    assert_eq!(asked(), 1, "nothing has changed since then");
    assert!(ui.sees_part("It is not there any more"), "{:?}", ui.nodes);
    // Code that ran may have made it readable, for example by installing a package.
    ui.app.sessions[0].look("names", "", "");
    let start = Instant::now();
    while asked() < 2 {
        assert!(start.elapsed() < Duration::from_secs(20), "it should try again");
        std::thread::sleep(Duration::from_millis(2));
        ui.settle();
    }
}

#[test]
fn agents_hear_what_is_wrong_with_the_maps_but_never_where_anything_is() {
    let mut ui = Ui::with_map();
    let mailbox = ui.app.outside.mailbox.get_or_insert_with(|| Mailbox { folder: ui.dir.0.join("Agents") }).clone();
    ui.open("districts.gpkg");
    ui.drawn();
    let root = ui.app.workspace.as_ref().unwrap().root.clone();
    let there = || crate::maps::Summary::read(&mailbox.folder, &root);
    let start = Instant::now();
    while there().is_none_or(|s| s.layers.is_empty()) {
        assert!(start.elapsed() < Duration::from_secs(20), "nothing was written");
        ui.settle();
    }
    let summary = there().unwrap();
    let text = summary.text();
    assert!(text.contains("districts.gpkg: a file, 19 areas") && text.contains("district, people (numbers)") && text.contains("UTM zone 7N"), "{text}");
    // Neither a value nor a coordinate of the sample is in there.
    let file = fs::read_to_string(crate::maps::Summary::path(&mailbox.folder, &root)).unwrap();
    for secret in ["Birch Bay", "11500", "-141", "-140", "30.1", "29.9"] {
        assert!(!text.contains(secret) && !file.contains(secret), "{secret}: {text}");
    }
    let id = ui.app.map().unwrap().id;
    ui.app.close_map(id);
    let start = Instant::now();
    while there().is_some() {
        assert!(start.elapsed() < Duration::from_secs(20), "it should be gone with the last map");
        ui.settle();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn smoke_a_map_at_every_size() {
    let mut ui = Ui::with_map();
    ui.open("districts.gpkg");
    ui.drawn();
    for size in [vec2(720.0, 460.0), vec2(3840.0, 2160.0), vec2(200.0, 120.0), vec2(1280.0, 800.0)] {
        ui.size = size;
        ui.settle();
    }
    ui.drawn();
}

/// From a real file, through the real R, onto the page and back to its script.
#[test]
#[ignore = "starts the installed R, with the package sf"]
fn a_map_file_goes_through_the_installed_r_onto_the_page() {
    let mut ui = Ui::new();
    ui.size = vec2(1500.0, 1200.0);
    let folder = ui.dir.0.to_string_lossy().into_owned();
    // A clinic inside of the square, and one whose latitude and longitude somebody has swapped.
    let feature = |name: &str, kind: &str, at: &str| format!("{{\"type\":\"Feature\",\"properties\":{{\"name\":\"{name}\"}},\"geometry\":{{\"type\":\"{kind}\",\"coordinates\":{at}}}}}");
    let collection = |features: &[String]| format!("{{\"type\":\"FeatureCollection\",\"features\":[{}]}}", features.join(","));
    ui.write("square.geojson", &collection(&[feature("Harbor", "Polygon", "[[[-141,30],[-140,30],[-140,31],[-141,31],[-141,30]]]")]));
    ui.write("clinics.geojson", &collection(&[feature("North", "Point", "[-140.5,30.5]")]));
    ui.write("turned.geojson", &collection(&[feature("South", "Point", "[30.5,-140.5]")]));
    let program = crate::session::find(Language::R, &folder).into_iter().next().expect("R is not installed");
    let session = Session::new(Language::R, program, folder, ui.app.settings.scripts());
    ui.app.sessions.push(session);

    ui.open("square.geojson");
    ui.drawn();
    let at = |ui: &Ui, name: &str| crate::maps::Source::File(Machine::Local.join(&ui.dir.0.to_string_lossy(), name));
    for name in ["clinics.geojson", "turned.geojson"] {
        let source = at(&ui, name);
        ui.app.add_layer(&ui.ctx.clone(), source);
        ui.drawn();
    }
    assert!(ui.sees("1 area") && ui.sees("1 point") && ui.sees_part("Latitude and longitude are swapped"), "{:?}", ui.nodes);
    let middle = ui.canvas().center();
    ui.click_at(middle);
    ui.drawn();
    assert!(ui.sees("North"), "{:?}", ui.nodes);

    // The file is put right by somebody else, and the page notices.
    ui.write_elsewhere("turned.geojson", &collection(&[feature("South", "Point", "[-140.2,30.2]")]));
    ui.app.check_maps();
    let start = Instant::now();
    while ui.sees_part("Latitude and longitude are swapped") {
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", ui.nodes);
        std::thread::sleep(Duration::from_millis(5));
        ui.settle();
    }
    ui.drawn();
    assert_eq!(ui.app.map().unwrap().count(), (0, 0), "{:?}", ui.nodes);
}

// ---- Markdown to read

impl Ui {
    /// A page with this text, open in the project.
    fn page(&mut self, name: &str, text: &str) {
        self.write(name, text);
        self.open(name);
    }

    /// Whether something with this name can be seen, and does not only exist further up or down.
    fn on_show(&self, label: &str) -> bool {
        let page = Rect::from_min_max(pos2(0.0, 100.0), pos2(self.size.x, self.size.y - 34.0));
        self.nodes.iter().any(|(l, r)| l == label && page.contains(r.center()))
    }
}

fn long_page() -> String {
    let parts: String = (1..=60).map(|n| format!("## Part {n}\n\nWhat part {n} says.\n\n")).collect();
    format!("# A long page\n\n{parts}")
}

#[test]
fn the_finished_page_follows_what_is_written_beside_it() {
    let mut ui = Ui::new();
    ui.page("long.md", &long_page());
    ui.app.run(&ui.ctx.clone(), Command::Beside);
    ui.settle();
    let at = ui.text().find("What part 40 says").unwrap();
    ui.go(at);
    ui.rest();
    assert!(ui.on_show("What part 40 says."), "{:?}", ui.nodes.iter().filter(|n| n.0.starts_with("What part 40")).collect::<Vec<_>>());
    ui.typing("Now: ");
    ui.rest();
    assert!(ui.on_show("Now: What part 40 says."));
}

const PLAN: &str = "# The plan\n\nSee [the end](#the-end), [the code](src/lib.rs#L1), [another page](other.md#second-part) and [the web](https://example.org/a).\n\n- [ ] Write it\n- [x] Think\n\n```r\nx <- 1\n```\n\n## Middle\n\nMore words, and an alpha.\n\n## The end\n\nLast alpha.\n";

#[test]
fn a_markdown_file_opens_as_a_finished_page_and_is_changed_after_a_click() {
    let mut ui = Ui::new();
    ui.page("plan.md", PLAN);
    assert!(ui.sees("The plan") && ui.sees("More words, and an alpha."), "{:?}", ui.nodes);
    assert!(!ui.sees_part("# The plan") && !ui.sees_part("Column"), "a finished page has no signs and no lines");
    ui.typing("x");
    assert_eq!(ui.text(), PLAN, "it cannot be changed by accident");
    assert!(ui.message().starts_with("This page is open for reading."), "{}", ui.message());

    ui.click(&format!("Write in the text of the page ({})", crate::view::keys(Command::ReadOrWrite)));
    assert!(ui.sees_part("# The plan") && ui.sees_part("Line 1, Column 1"), "{:?}", ui.nodes);
    ui.typing("x");
    assert_eq!(ui.text(), format!("x{PLAN}"));
    ui.press(CTRL_SHIFT, Key::E);
    assert!(ui.sees("Middle") && !ui.sees_part("## Middle"), "what was written is on the page before it is saved: {:?}", ui.nodes);
    assert_eq!(ui.disk("plan.md"), PLAN);

    // Whatever is empty or not Markdown is there to be written.
    ui.page("empty.md", "");
    assert!(!ui.app.active_doc().unwrap().is_read());
    ui.open("main.rs");
    ui.press(CTRL_SHIFT, Key::E);
    assert_eq!(ui.message(), "Only Markdown files, reports and notebooks can be read as a finished page");
}

#[test]
fn markdown_can_always_open_as_text() {
    let mut ui = Ui::new();
    ui.app.run(&ui.ctx.clone(), Command::ToggleReading);
    assert_eq!(ui.message(), "Markdown files open as text to write in");
    ui.page("plan.md", PLAN);
    assert!(ui.sees_part("# The plan"));
    ui.click(&format!("Read the finished page ({})", crate::view::keys(Command::ReadOrWrite)));
    assert!(ui.sees("The plan"));
}

#[test]
fn points_are_ticked_off_on_the_finished_page() {
    let mut ui = Ui::new();
    ui.page("plan.md", PLAN);
    ui.click("Done: Write it");
    assert_eq!(ui.text(), PLAN.replace("[ ] Write", "[x] Write"));
    ui.click("Done: Think");
    assert_eq!(ui.text(), PLAN.replace("[ ] Write", "[x] Write").replace("[x] Think", "[ ] Think"));
    assert!(ui.app.active_doc().unwrap().dirty && ui.disk("plan.md") == PLAN, "it is saved like any other change");
    ui.ctrl(Key::S);
    assert_eq!(ui.disk("plan.md"), PLAN.replace("[ ] Write", "[x] Write").replace("[x] Think", "[ ] Think"));
    ui.ctrl(Key::Z);
    assert_eq!(ui.text(), PLAN.replace("[ ] Write", "[x] Write"), "and taken back like any other");
    ui.ctrl(Key::Z);
    assert_eq!(ui.text(), PLAN);
    ui.ctrl(Key::Z);
    assert_eq!(ui.text(), PLAN, "there is nothing before that");
    ui.press(CTRL_SHIFT, Key::Z);
    assert_eq!(ui.text(), PLAN.replace("[ ] Write", "[x] Write"));
}

#[test]
fn links_on_a_page_lead_where_they_say() {
    let mut ui = Ui::new();
    let middle = "Some words that take up room.\n\n".repeat(80);
    ui.write("other.md", &format!("# Other\n\n{middle}## Second part\n\nHere it is.\n\n{middle}"));
    ui.page("plan.md", &PLAN.replace("More words", &format!("{middle}More words")));
    assert!(!ui.on_show("The end"));
    ui.click("the end");
    ui.rest();
    assert!(ui.on_show("The end") && ui.titles() == ["plan.md"], "{:?}", ui.nodes);

    ui.press(Modifiers::NONE, Key::Home);
    ui.rest();
    ui.click("the web");
    assert_eq!(ui.opened, ["https://example.org/a"]);
    ui.click("another page");
    ui.rest();
    assert_eq!(ui.titles(), ["plan.md", "other.md"]);
    assert!(ui.on_show("Second part") && ui.on_show("Here it is."), "it opens at the part that was meant");
    ui.keys_of(Command::GoBack);
    assert_eq!(ui.front_doc().unwrap().title(), "plan.md");
    ui.rest();
    assert!(ui.on_show("The plan"), "and back to where the link was");
    ui.click("the code");
    assert_eq!(ui.text(), "pub fn lib() {}\n");

    // A key counts from where the page is, even while it glides somewhere else.
    ui.click("plan.md");
    ui.click("the end");
    ui.press(Modifiers::NONE, Key::Home);
    ui.rest();
    assert!(ui.on_show("The plan"));

    // Nothing leads out of the places that belong to the page.
    ui.page("bad.md", "[a](file:///c:/x) [b](//server/share) [c](#nowhere) [d](missing.md)\n");
    ui.click("a");
    assert!(ui.message().starts_with("Chevron opens web pages, and files that are near this one."), "{}", ui.message());
    ui.click("c");
    assert_eq!(ui.message(), "There is no place called “nowhere” on this page");
    ui.click("d");
    assert!(ui.message().starts_with("Could not open missing.md"), "{}", ui.message());
    assert_eq!(ui.opened.len(), 1);
}

#[test]
fn links_and_points_can_be_reached_with_the_keyboard() {
    let mut ui = Ui::new();
    ui.page("plan.md", PLAN);
    let named = |ui: &Ui| ui.ctx.memory(|m| m.focused()).and_then(|id| ui.ctx.read_response(id)).map(|r| r.rect);
    let place = |ui: &Ui, name: &str| ui.nodes.iter().rfind(|n| n.0 == name).unwrap().1;
    let mut met = Vec::new();
    for _ in 0..40 {
        ui.press(Modifiers::NONE, Key::Tab);
        let Some(here) = named(&ui) else { continue };
        for name in ["the end", "the web", "Done: Write it", "Copy Code"] {
            if place(&ui, name).contains(here.center()) && !met.contains(&name) {
                met.push(name);
                if name == "the web" || name == "Done: Write it" {
                    ui.press(Modifiers::NONE, Key::Enter);
                }
            }
        }
    }
    met.sort_unstable();
    assert_eq!(met, ["Copy Code", "Done: Write it", "the end", "the web"]);
    assert_eq!(ui.opened, ["https://example.org/a"]);
    assert!(ui.text().contains("[x] Write it"));
}

#[test]
fn a_page_moves_with_the_keys() {
    let mut ui = Ui::new();
    ui.page("long.md", &long_page());
    ui.click("A long page");
    for (key, there) in [(Key::End, "What part 60 says."), (Key::Home, "A long page")] {
        ui.press(Modifiers::NONE, key);
        ui.rest();
        assert!(ui.on_show(there), "{key:?}");
    }
    let top = |ui: &Ui| ui.nodes.iter().find(|n| n.0 == "What part 5 says.").unwrap().1.top();
    let before = top(&ui);
    ui.press(Modifiers::NONE, Key::ArrowDown);
    ui.rest();
    assert!((before - top(&ui) - 60.0).abs() < 2.0, "{before} {}", top(&ui));
    ui.press(Modifiers::NONE, Key::Space);
    ui.rest();
    assert!(before - top(&ui) > 400.0);
    ui.press(Modifiers::SHIFT, Key::Space);
    ui.press(Modifiers::NONE, Key::ArrowUp);
    ui.rest();
    assert!((before - top(&ui)).abs() < 2.0, "{before} {}", top(&ui));
}

#[test]
fn writing_begins_where_somebody_was_reading() {
    let mut ui = Ui::new();
    ui.page("long.md", &long_page());
    let middle = pos2(ui.size.x / 2.0, ui.size.y / 2.0);
    ui.frame(vec![Event::PointerMoved(middle)]);
    for _ in 0..40 {
        ui.frame(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -100.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE }]);
    }
    ui.rest();
    let first = (1..=60).find(|n| ui.on_show(&format!("What part {n} says."))).unwrap();
    assert!(first > 10, "{first}");
    ui.press(CTRL_SHIFT, Key::E);
    let at = ui.cursor().start;
    let line = ui.text()[..at].matches("## Part").count();
    assert!(line.abs_diff(first) <= 1, "read {first}, and writes in {line}");
    // And back to the same place.
    ui.press(CTRL_SHIFT, Key::E);
    ui.rest();
    assert!(ui.on_show(&format!("What part {} says.", first + 1)));
}

#[test]
fn headings_beside_a_long_page_lead_to_its_parts() {
    let mut ui = Ui::new();
    ui.size = vec2(1700.0, 900.0);
    ui.app.settings.show_agents = false;
    ui.page("long.md", &long_page());
    ui.click("Go to Part 20");
    ui.rest();
    assert!(ui.on_show("What part 20 says."));
    ui.size = vec2(900.0, 700.0);
    ui.settle();
    assert!(!ui.sees("Go to Part 20"), "a narrow window has no room for them");
}

#[test]
fn a_search_marks_what_it_finds_on_the_finished_page() {
    let mut ui = Ui::new();
    ui.page("long.md", &long_page());
    ui.ctrl(Key::F);
    ui.typing("part 41 says");
    ui.press(Modifiers::NONE, Key::Enter);
    ui.rest();
    assert!(ui.sees("1 of 1") && ui.on_show("What part 41 says."), "{:?}", ui.nodes);
    let spot = ui.app.shown.values().next().unwrap().chosen(ui.front_doc().unwrap()).unwrap();
    assert_eq!((spot.1.as_str(), spot.2), ("part 41 says", 0));
}

#[test]
fn code_on_a_page_is_copied_with_a_click() {
    let mut ui = Ui::new();
    ui.page("plan.md", PLAN);
    ui.click("Copy Code");
    assert_eq!(ui.copied, "x <- 1");
}

#[test]
fn pictures_hang_on_the_page_and_none_comes_from_elsewhere() {
    let mut ui = Ui::new();
    fs::create_dir(ui.dir.0.join("images")).unwrap();
    fs::write(ui.dir.0.join("images/a b.png"), include_bytes!("../assets/run/samples/plot.png")).unwrap();
    ui.write("images/drawing.svg", "<svg></svg>");
    ui.page("p.md", "![A plot](<images/a b.png>)\n\n![Gone](images/gone.png)\n\n![Drawn](images/drawing.svg)\n\n![Far](https://example.org/a.png)\n\n![Out](../../../out.png)\n");
    ui.wait_for(|ui| ui.sees("A plot"));
    ui.wait_for(|ui| ui.sees("Picture: Gone (it is not there)"));
    ui.wait_for(|ui| ui.sees("Picture: Drawn (it can only be seen outside of Chevron)"));
    assert!(ui.sees("Picture elsewhere: Far") && ui.sees_part("Picture: Out ("), "{:?}", ui.nodes);
    assert!(ui.opened.is_empty());

    // Another program makes the one that was missing.
    fs::copy(ui.dir.0.join("images/a b.png"), ui.dir.0.join("images/gone.png")).unwrap();
    ui.app.look_at_pictures();
    ui.wait_for(|ui| ui.sees("Gone"));
    assert!(ui.sees("A plot"));
}

#[test]
fn a_part_stays_in_view_while_pictures_arrive_above_it() {
    let mut ui = Ui::new();
    fs::write(ui.dir.0.join("a.png"), include_bytes!("../assets/run/samples/plot.png")).unwrap();
    let words = "Words.\n\n".repeat(60);
    ui.write("p.md", &format!("# P\n\n![A plot](a.png)\n\n![A plot](a.png)\n\n## Here\n\nThis is it.\n\n{words}"));
    ui.page("start.md", "[go](p.md#here) there\n");
    ui.click("go");
    ui.wait_for(|ui| ui.sees("A plot"));
    ui.rest();
    assert!(ui.on_show("This is it."), "{:?}", ui.nodes.iter().filter(|n| n.0.starts_with("This is")).collect::<Vec<_>>());
}

#[test]
fn answers_of_agents_are_set_like_pages_and_their_links_lead_to_files() {
    let mut ui = Ui::new();
    ui.ask("Which file?");
    ui.hear(Message::Say("Look at **both**:\n\n| File | Lines |\n|---|--:|\n| lib | 1 |\n\n1. [the library](src/lib.rs#L1)\n2. [outside](../../../etc/passwd) of it\n\n```rust\nfn main() {}\n```\n".into()));
    ui.hear(Message::Done);
    assert!(ui.sees("Look at both:") && ui.sees("Lines") && !ui.sees_part("|---|"), "{:?}", ui.nodes);
    ui.click("Copy Code");
    assert_eq!(ui.copied, "fn main() {}");
    ui.click("the library");
    assert_eq!(ui.titles(), ["lib.rs"]);
    ui.click("outside");
    assert_eq!(ui.message(), "This link leads out of the project");
    assert_eq!(ui.titles(), ["lib.rs"]);
}

#[test]
fn a_link_in_an_answer_may_name_the_whole_path_and_a_line() {
    let mut ui = Ui::new();
    ui.write("src/long.rs", "// one\n// two\n// three\n");
    let whole = ui.at("src/long.rs").replace('\\', "/").replace(' ', "%20");
    ui.ask("Where?");
    ui.hear(Message::Say(format!("[whole]({whole}:3) and [short](src/long.rs:2)\n")));
    ui.hear(Message::Done);
    ui.click("whole");
    assert_eq!(ui.titles(), ["long.rs"], "{}", ui.message());
    assert!(ui.sees_part("Line 3, Column 1"), "{:?}", ui.nodes);
    ui.click("short");
    assert_eq!(ui.titles(), ["long.rs"]);
    assert!(ui.sees_part("Line 2, Column 1"), "{:?}", ui.nodes);
}

#[test]
fn the_explorer_shows_markdown_as_a_page_before_it_is_opened() {
    let mut ui = exploring();
    ui.write("plan.md", PLAN);
    fs::write(ui.dir.0.join("photo.webp"), {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(8, 4).write_to(&mut bytes, image::ImageFormat::WebP).unwrap();
        bytes.into_inner()
    }).unwrap();
    ui.press(Modifiers::NONE, Key::F5);
    ui.click("plan.md");
    ui.press(Modifiers::NONE, Key::Space);
    assert!(ui.sees("The plan") && ui.sees("Middle") && ui.titles().is_empty(), "{:?}", ui.nodes);
    ui.click("photo.webp");
    assert!(matches!(&ui.app.explorer.preview, Some((_, Preview::Picture(..)))));
    ui.click("plan.md");
    ui.click("the code");
    assert_eq!(ui.titles(), ["lib.rs"]);
    assert_eq!(ui.text(), "pub fn lib() {}\n");
}

#[test]
fn a_page_on_a_server_is_read_like_any_other() {
    let Some(mut ui) = Ui::on_a_server() else { return };
    ui.make("trial/notes/plan.md", "# On the server\n\n[ideas](ideas.md)\n\n![A plot](a.png)\n");
    fs::write(ui.dir.0.join("trial/notes/a.png"), include_bytes!("../assets/run/samples/plot.png")).unwrap();
    let (machine, path) = (ui.app.workspace.as_ref().unwrap().machine.clone(), ui.there("trial/notes/plan.md"));
    ui.app.open_on(&ui.ctx.clone(), machine, path);
    ui.settle();
    assert!(ui.sees("On the server"), "{:?} {}", ui.nodes, ui.message());
    ui.wait_for(|ui| ui.sees("A plot"));
    ui.click("ideas");
    assert_eq!(ui.titles(), ["plan.md", "ideas.md"]);
    assert!(ui.sees("Harbour and HARBOUR and é"));
}

#[test]
fn smoke_finished_pages_at_every_size() {
    let long = "word ".repeat(120);
    let wide = "w".repeat(400);
    let row = |n: usize| format!("| {n} | {long} | {wide} |\n");
    let strange = format!(
        "---\ntitle: \"{long}\"\n---\n\n# {long}\n\n{wide} `{wide}` [{long}](https://example.org) [](x.md) <b>{wide}</b>\n\n> [!WARNING]\n> {long}\n>\n> > 1. {long}\n> >    - [ ] {wide}\n\n- {long}\n  - {long}\n    - {wide}\n      - [x] `{wide}`\n\n![{long}](a.png)\n![](b.png)\n\n| {long} | b | {wide} |\n|---|:-:|--:|\n{}\n```python\n{wide}\n```\n\n```\n```\n\n$$\\frac{{{wide}}}{{2}}$$\n\n---\n\n## \n\n{long}[^1]\n\n[^1]: {long}\n\n<table><tr><td>{wide}</td></tr></table>\n\n| |\n|-|\n| |\n",
        (0..30).map(row).collect::<String>());
    for (name, text) in [("strange.md", strange), ("many.md", "- [ ] a **b** [c](#d)\n\n".repeat(2_000)), ("open.md", "```\n[a](\n**b\n| c\n$$x\n[^2]\n".into()), ("arabic.md", "# مرحبا\n\n日本語 **テスト** 🙂\n".into())] {
        let mut ui = Ui::new();
        fs::write(ui.dir.0.join("a.png"), include_bytes!("../assets/run/samples/plot.png")).unwrap();
        ui.write("b.png", "broken");
        ui.page(name, &text);
        for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
            ui.size = size;
            ui.settle();
            ui.press(Modifiers::NONE, Key::End);
            ui.press(Modifiers::NONE, Key::Home);
            ui.app.run(&ui.ctx.clone(), Command::Beside);
            ui.settle();
            ui.app.run(&ui.ctx.clone(), Command::Beside);
            ui.app.run(&ui.ctx.clone(), Command::ReadOrWrite);
            ui.settle();
            if !ui.app.active_doc().unwrap().is_read() {
                ui.app.run(&ui.ctx.clone(), Command::ReadOrWrite);
            }
        }
        assert_eq!(ui.text(), text, "looking at {name} changes nothing");
    }
}

#[test]
fn a_shortcut_with_more_keys_comes_before_the_same_one_with_fewer() {
    // egui lets the shorter one take the keys of the longer one, so the longer one has to be asked first.
    let all: Vec<_> = Command::ALL.iter().filter_map(|c| Some((c.label(), c.shortcut()?))).collect();
    for (i, (name, first)) in all.iter().enumerate() {
        for (later, second) in &all[i + 1..] {
            let taken = first.logical_key == second.logical_key && first.modifiers != second.modifiers && second.modifiers.matches_logically(first.modifiers);
            assert!(!taken, "“{name}” takes the keys of “{later}”");
        }
    }
}

#[test]
fn the_audit_log_tells_which_pictures_a_page_showed() {
    let (mut ui, _place) = logging();
    ui.app.turn_log(true);
    fs::write(ui.dir.0.join("a.png"), include_bytes!("../assets/run/samples/plot.png")).unwrap();
    ui.page("p.md", "# P\n\n![A plot](a.png)\n\n![Gone](gone.png)\n");
    ui.wait_for(|ui| ui.sees("A plot") && ui.sees("Picture: Gone (it is not there)"));
    assert_eq!(ui.logged("Files"), ["Opened a file: p.md (Ana, Done)", "Showed a picture on a page: p.md (Ana, Done)"]);
    let shown = ui.log().into_iter().find(|e| e.what == "Showed a picture on a page").unwrap();
    assert_eq!(shown.details()["picture"], "a.png");
}

// ---- Chevron's own agent

impl Ui {
    /// A window whose own agent works with a pretend model. That gives these answers in turn, and what it was asked is kept.
    fn with_own_agent(answers: Vec<String>) -> (Self, std::sync::Arc<std::sync::Mutex<Vec<crate::web::tests::Asked>>>) {
        let mut ui = Self::new();
        let left = std::sync::Mutex::new(answers.into_iter());
        let (url, asked) = crate::web::tests::pretend(move |a| match a.line.as_str() {
            "GET /api/ps" => (200, r#"{"models":[{"name":"kind:4b","context_length":65536}]}"#.into()),
            _ => left.lock().unwrap().next().map_or((500, String::new()), |answer| (200, answer)),
        });
        let mailbox = Mailbox { folder: ui.dir.0.join("Agents") };
        ui.app.watch_mail(&ui.ctx.clone(), mailbox);
        ui.app.settings.models = vec![crate::models::Model { service: crate::models::Service::Ollama, at: url, name: "kind:4b".into(), version: 1 }];
        ui.app.settings.inside = vec![Agent::Own];
        ui.app.choose_agents();
        assert_eq!(ui.app.agents.connected, [Agent::Own], "it needs no program");
        ui.app.agents.start = Some(Box::new(|app, ctx, agent, place, token| {
            assert_eq!(agent, Agent::Own);
            crate::agent::start_own(app, ctx, place, token, Settings::default)
        }));
        (ui, asked)
    }
}

/// What the model was asked, one request after the other.
fn bodies(asked: &std::sync::Mutex<Vec<crate::web::tests::Asked>>) -> Vec<serde_json::Value> {
    asked.lock().unwrap().iter().filter(|a| a.line == "POST /v1/messages").map(|a| serde_json::from_slice(&a.body).unwrap()).collect()
}

fn says(text: &str) -> String {
    crate::talk::pretend::events(&[serde_json::json!({ "type": "text", "text": text })], "end_turn")
}

fn uses(id: &str, name: &str, input: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "type": "tool_use", "id": id, "name": name, "input": input })
}

#[test]
fn chevrons_own_agent_works_from_question_to_accepted_change() {
    use crate::talk::pretend::events;
    use serde_json::json;
    let steps = |first: &str, second: &str| uses("s", "show_steps", json!({ "steps": [{ "text": "Find it", "state": first }, { "text": "Rename it", "state": second }] }));
    let (mut ui, asked) = Ui::with_own_agent(vec![
        events(&[steps("doing", "to do"), uses("r", "read_file", json!({ "path": "main.rs" }))], "tool_use"),
        events(&[uses("p", "propose_edit", json!({ "path": "main.rs", "old_text": "    let a = 1;", "new_text": "    let count = 1;", "why": "A better name." })), steps("done", "done")], "tool_use"),
        says("I renamed it."),
        says("You are welcome."),
    ]);
    let _place = ui.keep_a_log();
    ui.open("main.rs");
    ui.ask("Rename a to count");
    ui.wait_for(|ui| ui.sees("Review Change") && !ui.app.agents.working());
    let entries = &ui.app.agents.tasks[0].entries;
    assert!(ui.sees("Done: Find it") && ui.sees("Done: Rename it") && !ui.sees("Doing: Find it"), "{:?}", ui.nodes);
    assert_eq!(entries.iter().filter(|e| matches!(e, Entry::Steps(_))).count(), 1, "there is one list, which changes");
    assert!(entries.contains(&Entry::Step("Uses kind:4b in Ollama on this computer".into())) && entries.contains(&Entry::Step("Read main.rs".into())), "{entries:?}");
    assert_eq!(entries.last(), Some(&Entry::Agent("I renamed it.".into())));
    ui.click("Review Change");
    ui.click("Accept main.rs");
    assert!(ui.disk("main.rs").contains("let count = 1;"));
    ui.ask("Thanks");
    ui.answered();

    let bodies = bodies(&asked);
    assert_eq!(bodies.len(), 4);
    assert!(bodies[1]["messages"][2]["content"][1]["content"].to_string().contains("let a = 1;"), "{}", bodies[1]["messages"]);
    assert!(bodies[3]["messages"].as_array().unwrap().len() > bodies[2]["messages"].as_array().unwrap().len(), "it is the same conversation");
    let entries = ui.log();
    let whats: Vec<&str> = entries.iter().map(|e| e.what.as_str()).collect();
    for what in ["Asked an agent", "Planned its steps", "Did a step", "Answered"] {
        assert!(whats.contains(&what), "{what}: {whats:?}");
    }
    assert_eq!(entries.iter().find(|e| e.what == "Asked an agent").unwrap().details()["models from"], "kind:4b in Ollama on this computer");
}

#[test]
fn a_plan_comes_first_if_the_user_wants_one() {
    use crate::talk::pretend::events;
    use serde_json::json;
    let change = || events(&[uses("p", "propose_file", json!({ "path": "new.rs", "text": "// new\n", "why": "It is needed." }))], "tool_use");
    let (mut ui, _asked) = Ui::with_own_agent(vec![change(), says("I would add a file."), change(), says("There it is.")]);
    ui.app.run(&ui.ctx.clone(), Command::AskAgent);
    ui.settle();
    ui.click("Plan First");
    ui.ask("Add a file");
    ui.answered();
    assert!(ui.app.agents.tasks[0].changes.is_empty() && ui.sees_part("The user wants a plan first"), "{:?}", ui.nodes);
    ui.click("Plan First");
    ui.ask("Do it");
    ui.wait_for(|ui| !ui.app.agents.tasks[0].changes.is_empty() && !ui.app.agents.working());
    // Others have no such switch.
    ui.app.agents.current = None;
    ui.app.agents.connected = vec![Agent::Claude];
    ui.settle();
    assert!(!ui.sees("Plan First"));
}

#[test]
fn a_conversation_goes_on_with_another_model() {
    let (mut ui, asked) = Ui::with_own_agent(vec![says("One is odd."), says("Two is even.")]);
    let first = ui.app.settings.models[0].clone();
    ui.app.settings.models.push(crate::models::Model { name: "other:8b".into(), ..first });
    ui.ask("Is one odd?");
    ui.answered();
    let ctx = ui.ctx.clone();
    ui.click("Chevron Agent  ·  kind:4b");
    ui.settle();
    ui.click("Chevron Agent  ·  other:8b");
    assert_eq!(ui.message(), "Chevron Agent uses other:8b from now on");
    ui.ask("And two?");
    ui.answered();
    let all = bodies(&asked);
    assert_eq!((&all[0]["model"], &all[1]["model"]), (&"kind:4b".into(), &"other:8b".into()));
    let told = all[1]["messages"].to_string();
    assert!(told.contains("Is one odd?") && told.contains("One is odd."), "it knows what was said: {told}");
    assert!(ui.sees("Uses other:8b in Ollama on this computer"), "{:?}", ui.nodes);

    // The one that is gone is not asked any more.
    ui.app.part_from_model(&ctx, 1);
    assert_eq!(ui.app.settings.model_in_use().unwrap().name, "kind:4b");
    ui.app.part_from_model(&ctx, 0);
    ui.settle();
    assert!(ui.app.agents.connected.is_empty() && ui.app.settings.inside.is_empty());
}

#[test]
fn chevrons_own_agent_says_what_is_wrong() {
    let (mut ui, _asked) = Ui::with_own_agent(vec![]);
    ui.app.settings.models[0].at = "http://127.0.0.1:9".into();
    ui.ask("Hello");
    ui.answered();
    assert!(ui.sees_part("Ollama does not answer on this computer. Start it, and ask again."), "{:?}", ui.nodes);
    ui.app.settings.models = vec![crate::models::Model { service: crate::models::Service::Bedrock, at: "eu-west-9".into(), name: "opus".into(), version: 0 }];
    ui.ask("Hello again");
    ui.answered();
    assert!(ui.sees_part("The key for Amazon Bedrock (eu-west-9) is not here any more."), "{:?}", ui.nodes);
}

#[test]
fn the_user_can_stop_chevrons_own_agent() {
    let (mut ui, asked) = Ui::with_own_agent(vec![]);
    // It takes the question, and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let there = ui.app.settings.models[0].at.clone();
    ui.app.settings.models[0].at = format!("http://127.0.0.1:{}", silent.local_addr().unwrap().port());
    ui.ask("Think about it");
    let start = Instant::now();
    ui.click("Stop");
    ui.wait_for(|ui| ui.app.agents.workers.values().all(|w| !w.is_busy()));
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    assert!(ui.sees("Stopped"), "{:?}", ui.nodes);
    ui.app.settings.models[0].at = there;
    ui.ask("Never mind");
    ui.answered();
    assert!(!bodies(&asked).is_empty(), "the next question goes out");
}

#[test]
fn models_are_connected_and_disconnected() {
    use crate::models::{Joining, Service};
    let mut ui = Ui::new();
    let _place = ui.keep_a_log();
    let ctx = ui.ctx.clone();
    ui.app.models.pretend = Some(|m, key| match (m.service, key) {
        (Service::Ollama, None) | (_, Some("right")) => Ok(()),
        _ => Err(format!("{} does not accept this key.\n\nDenied", m.place())),
    });
    let fill = |ui: &mut Ui, change: &dyn Fn(&mut Joining)| {
        let Some(Dialog::Models(joining)) = &mut ui.app.dialog else { panic!("{:?}", ui.nodes) };
        change(joining);
        ui.settle();
        ui.click("Connect");
    };
    ui.app.run(&ctx, Command::ShowIntegrations);
    ui.settle();
    ui.click("Models for Chevron Agent");
    ui.click("Amazon Bedrock");
    let wrong: [(&dyn Fn(&mut Joining), &str); 4] = [
        (&|j| (j.at, j.name) = ("virginia".into(), "anthropic.claude-opus-5-5".into()), "Enter the region, such as us-east-1. The AWS console shows it at the top right."),
        (&|j| (j.at, j.name) = ("us-east-1".into(), "Opus 5.5".into()), "“Opus 5.5” is no name for a model. It has no spaces, and only letters, digits and - _ . : / @"),
        (&|j| j.name = "anthropic.claude-opus-5-5".into(), "Enter the key."),
        (&|j| j.key = "wrong".into(), "Amazon Bedrock (us-east-1) does not accept this key."),
    ];
    for (change, says) in wrong {
        fill(&mut ui, change);
        assert!(ui.sees(says), "{says}: {:?}", ui.nodes);
        assert!(ui.app.settings.models.is_empty() && ui.app.agents.connected.is_empty());
    }
    fill(&mut ui, &|j| j.key = " right ".into());
    assert_eq!(ui.message(), "Chevron Agent uses anthropic.claude-opus-5-5 from now on");
    assert_eq!((ui.app.agents.connected.as_slice(), ui.app.agents.chosen), (&[Agent::Own][..], 0));
    let first = ui.app.settings.models[0].clone();
    assert_eq!(first.key().as_deref(), Some("right"));
    assert!(!serde_json::to_string(&ui.app.settings).unwrap().contains("right"), "the settings are a file, and the key is not in there");
    assert!(crate::integrations::keys(&ui.app.settings).contains(&"right".to_owned()), "nothing with this key leaves");

    // A second one in the same place needs no key, and one on this computer never does.
    ui.app.run(&ctx, Command::ConnectModel);
    ui.settle();
    assert!(ui.sees("Use anthropic.claude-opus-5-5 in Amazon Bedrock (us-east-1)") && ui.sees("In use"), "{:?}", ui.nodes);
    ui.click("Amazon Bedrock");
    fill(&mut ui, &|j| (j.at, j.name) = ("us-east-1".into(), "anthropic.claude-haiku-5-5".into()));
    ui.app.run(&ctx, Command::ConnectModel);
    ui.settle();
    ui.click("Ollama");
    assert!(!ui.sees("Key"), "{:?}", ui.nodes);
    fill(&mut ui, &|j| j.name = "kind:4b".into());
    assert_eq!(ui.app.settings.models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["anthropic.claude-opus-5-5", "anthropic.claude-haiku-5-5", "kind:4b"]);
    assert_eq!(ui.app.settings.model_in_use().unwrap().place(), "Ollama on this computer");
    // The same one again takes the place of the old one.
    let version = ui.app.settings.models[1].version;
    ui.app.run(&ctx, Command::ConnectModel);
    ui.settle();
    ui.click("Amazon Bedrock");
    fill(&mut ui, &|j| (j.at, j.name, j.key) = ("us-east-1".into(), "anthropic.claude-opus-5-5".into(), "right".into()));
    assert_eq!((ui.app.settings.models.len(), ui.app.settings.model), (3, 0));
    assert!(ui.app.settings.models[1].version > version, "its neighbour has the new key, too");

    // The list of agents tells which one it is.
    ui.app.dialog = Some(Dialog::Agents);
    ui.settle();
    assert!(ui.sees_part("Uses anthropic.claude-opus-5-5 in Amazon Bedrock (us-east-1)"), "{:?}", ui.nodes);
    ui.click("Models for Chevron Agent");
    ui.click("Use kind:4b in Ollama on this computer");
    assert_eq!(ui.app.settings.model, 2);
    ui.click("Disconnect anthropic.claude-opus-5-5");
    assert_eq!((ui.app.settings.model_in_use().unwrap().name.as_str(), first.key().is_some()), ("kind:4b", true), "the other one still needs the key");
    ui.click("Disconnect anthropic.claude-haiku-5-5");
    assert_eq!(first.key(), None);
    ui.click("Disconnect kind:4b");
    assert!(ui.app.settings.models.is_empty() && ui.app.agents.connected.is_empty());
    ui.click("Done");
    let log = format!("{:?}", ui.log());
    assert!(log.contains("Connected a model") && log.contains("Disconnected a model") && !log.contains("wrong"), "{log}");
}

#[test]
fn smoke_models_at_every_size() {
    use crate::models::{Joining, Model, Service};
    let mut ui = Ui::new();
    let long = "x".repeat(300);
    for size in [vec2(1400.0, 900.0), vec2(720.0, 460.0), vec2(300.0, 200.0), vec2(80.0, 60.0), vec2(3840.0, 2160.0)] {
        ui.size = size;
        for count in [0, 1, 12] {
            ui.app.settings.models = (0..count).map(|i| Model { service: Service::ALL[i % 3], at: long.clone(), name: format!("{i}{long}"), version: 0 }).collect();
            for service in [None, Some(Service::Foundry), Some(Service::Bedrock), Some(Service::Ollama)] {
                for (busy, trouble) in [(false, None), (true, None), (false, Some("word ".repeat(200) + "\n\n" + &long))] {
                    ui.app.dialog = Some(Dialog::Models(Joining { service, at: long.clone(), name: long.clone(), key: long.clone(), busy, trouble }));
                    ui.settle();
                }
            }
            ui.app.dialog = Some(Dialog::Agents);
            ui.settle();
            ui.app.dialog = None;
            ui.app.settings.inside = vec![Agent::Own];
            ui.app.choose_agents();
            ui.app.run(&ui.ctx.clone(), Command::AskAgent);
            ui.settle();
        }
        ui.ask("Hello");
        let all = [crate::agent::Progress::Done, crate::agent::Progress::Doing, crate::agent::Progress::Waiting].map(|state| crate::agent::Planned { text: "word ".repeat(40), state });
        ui.hear(Message::Steps(all.to_vec()));
        ui.app.agents.current = None;
    }
}

/// Set `CHEVRON_TEST_MODEL` to the name of a model in Ollama that can use tools, and `CHEVRON_TEST_OLLAMA` to its
/// address if that is not the usual one. A small model may do something else than it should, so read what it says.
#[test]
#[ignore = "asks a real model on this computer"]
fn chevrons_own_agent_works_with_a_real_model() {
    use crate::models::Service;
    let Ok(name) = std::env::var("CHEVRON_TEST_MODEL") else { return };
    let (mut ui, _) = Ui::with_own_agent(vec![]);
    let at = std::env::var("CHEVRON_TEST_OLLAMA").unwrap_or("http://127.0.0.1:11434".into());
    let model = crate::models::Model { service: Service::Ollama, at, name, version: 1 };
    let nobody = crate::models::Model { name: "nobody-has-this".into(), ..model.clone() };
    println!("{}", nobody.check(None).unwrap_err());
    model.check(None).unwrap();
    ui.app.settings.models = vec![model];
    let wait = |ui: &mut Ui| {
        let start = Instant::now();
        while ui.app.agents.working() {
            assert!(start.elapsed() < Duration::from_secs(900), "{:?}", ui.said());
            std::thread::sleep(Duration::from_millis(20));
            ui.frame(vec![]);
        }
        println!("--- after {:?}", start.elapsed());
        ui.app.agents.tasks[0].entries.iter().for_each(|e| println!("{e:?}"));
    };
    ui.open("main.rs");
    ui.ask("Rename the variable a to count in main.rs, everywhere it is used. Propose the change.");
    wait(&mut ui);
    let changes = &ui.app.agents.tasks[0].changes;
    changes.iter().for_each(|c| println!("--- {}\n{}", c.name, c.after));
    assert!(changes.iter().any(|c| c.after.contains("let count = 1;") && c.after.contains("let b = count;")), "it proposed something else");
    assert!(ui.disk("main.rs").contains("let a = 1;"), "nothing is saved before the user agrees");
    ui.ask("In one short sentence: what did you change?");
    wait(&mut ui);
    // Stopping works while a real one writes.
    ui.ask("Explain every line of main.rs in great detail, in at least 500 words.");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) && ui.app.agents.working() {
        std::thread::sleep(Duration::from_millis(20));
        ui.frame(vec![]);
    }
    let id = ui.app.agents.tasks[0].id;
    ui.app.stop(id);
    ui.wait_for(|ui| ui.app.agents.workers.values().all(|w| !w.is_busy()));
}
