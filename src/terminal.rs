//! A terminal: a shell, or whatever the user starts in it, with a screen made of letters.
//!
//! The screen itself (what escape sequences mean, the history, the selection) comes from `alacritty_terminal`. This
//! file starts programs, turns keys into what programs expect, and keeps track of which terminals there are.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use alacritty_terminal::event::{Event as Said, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle};
use eframe::egui::{Context, Key, Modifiers};

use crate::app::{App, Dialog};
use crate::audit::Outcome;
use crate::document::file_name;
use crate::machine::Machine;

/// Lines that can be scrolled back to.
const HISTORY: usize = 10_000;
/// More terminals than this at a time are a mistake.
const MOST: usize = 12;

/// Hears what the program says to the window, apart from what it prints.
#[derive(Clone)]
pub struct Ear {
    said: Sender<Said>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl EventListener for Ear {
    fn send_event(&self, event: Said) {
        _ = self.said.send(event);
        (self.wake)();
    }
}

/// How many letters fit.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Size {
    pub columns: usize,
    pub lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// What to start.
#[derive(Clone, PartialEq, Debug)]
pub struct Start {
    /// Short, for the row of names above the screen.
    pub name: String,
    /// The full path.
    pub program: String,
    pub args: Vec<String>,
    /// `None` for a program that finds its own way, such as one on a server.
    pub folder: Option<String>,
    /// Variables for this program alone.
    pub given: Vec<(String, String)>,
}

enum Link {
    Program(EventLoopSender),
    /// Only remembers what it was given.
    #[cfg(any(test, feature = "shot"))]
    Pretend(Vec<u8>),
    Ended,
}

pub struct Terminal {
    pub id: u64,
    pub start: Start,
    /// What the program calls itself, if it says so.
    pub title: String,
    pub screen: Arc<FairMutex<Term<Ear>>>,
    link: Link,
    said: Receiver<Said>,
    ear: Ear,
    pub size: Size,
    /// The process, to see whether something runs in it.
    process: Option<u32>,
    /// Said below the screen once the program is gone.
    pub ended: Option<String>,
    /// Move the keyboard here.
    pub focus: bool,
    /// Parts of a line that were scrolled.
    pub scrolled: f32,
    /// It rang the bell, and nobody has looked since. Agents do that when they need somebody.
    pub rang: bool,
    /// When it last had something to show.
    pub printed: Option<Instant>,
}

impl Terminal {
    pub fn new(id: u64, start: Start, wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let mut terminal = Self::empty(id, start, wake);
        let program = &terminal.start.program;
        if !Path::new(program).is_file() {
            return Err(format!("{program} is not there"));
        }
        let size = terminal.window(8.0, 16.0);
        let env = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "Chevron")];
        let options = tty::Options {
            // Windows gets one line of text for everything, so a path with a space needs quotes.
            shell: Some(tty::Shell::new(if cfg!(windows) { format!("\"{program}\"") } else { program.clone() }, terminal.start.args.clone())),
            working_directory: terminal.start.folder.as_ref().map(PathBuf::from).filter(|f| f.is_dir()),
            drain_on_exit: true,
            env: env.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).chain(terminal.start.given.iter().cloned()).collect::<HashMap<_, _>>(),
            #[cfg(windows)]
            escape_args: true,
        };
        let pty = tty::new(&options, size, id).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let process = pty.child_watcher().pid().map(std::num::NonZeroU32::get);
        #[cfg(not(windows))]
        let process = Some(pty.child().id());
        terminal.process = process;
        let work = EventLoop::new(terminal.screen.clone(), terminal.ear.clone(), pty, true, false).map_err(|e| e.to_string())?;
        terminal.link = Link::Program(work.channel());
        work.spawn();
        Ok(terminal)
    }

    /// A screen with nothing behind it.
    fn empty(id: u64, start: Start, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tell, said) = channel();
        let ear = Ear { said: tell, wake: Arc::new(wake) };
        let size = Size { columns: 80, lines: 24 };
        // A program may not put anything on the clipboard by itself, and neither may a server.
        let bar = CursorStyle { shape: CursorShape::Beam, blinking: false };
        let config = Config { scrolling_history: HISTORY, osc52: Osc52::Disabled, default_cursor_style: bar, ..Default::default() };
        let screen = Arc::new(FairMutex::new(Term::new(config, &size, ear.clone())));
        Self { id, start, title: String::new(), screen, link: Link::Ended, said, ear, size, process: None, ended: None, focus: true, scrolled: 0.0, rang: false, printed: None }
    }

    /// The name above the screen.
    pub fn name(&self) -> &str {
        &self.start.name
    }

    fn window(&self, width: f32, height: f32) -> WindowSize {
        WindowSize { num_lines: self.size.lines as u16, num_cols: self.size.columns as u16, cell_width: width.round() as u16, cell_height: height.round() as u16 }
    }

    /// Tell the program how much fits, with the size of one letter.
    pub fn resize(&mut self, size: Size, width: f32, height: f32) {
        if size == self.size || size.columns < 2 || size.lines < 1 {
            return;
        }
        self.size = size;
        self.screen.lock().resize(size);
        if let Link::Program(link) = &self.link {
            _ = link.send(Msg::Resize(self.window(width, height)));
        }
    }

    /// Something for the program to read.
    pub fn send(&mut self, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if bytes.is_empty() {
            return;
        }
        match &mut self.link {
            Link::Program(link) => _ = link.send(Msg::Input(bytes.into())),
            #[cfg(any(test, feature = "shot"))]
            Link::Pretend(all) => all.extend(bytes),
            Link::Ended => {}
        }
    }

    /// What was typed. It always shows the end of the screen again.
    pub fn typed(&mut self, bytes: impl Into<Vec<u8>>) {
        {
            let mut screen = self.screen.lock();
            screen.scroll_display(Scroll::Bottom);
            screen.selection = None;
        }
        self.send(bytes);
    }

    pub fn mode(&self) -> TermMode {
        *self.screen.lock().mode()
    }

    /// Whether the shell would run several lines at once, without waiting for Enter.
    pub fn runs_at_once(&self, text: &str) -> bool {
        text.trim_end_matches(['\r', '\n']).contains(['\r', '\n']) && !self.mode().contains(TermMode::BRACKETED_PASTE)
    }

    pub fn paste(&mut self, text: &str) {
        let bracketed = self.mode().contains(TermMode::BRACKETED_PASTE);
        self.typed(pasted(text, bracketed));
    }

    pub fn selected(&self) -> Option<String> {
        self.screen.lock().selection_to_string().filter(|t| !t.is_empty())
    }

    pub fn select(&mut self, kind: SelectionType, at: Point, side: Side) {
        self.screen.lock().selection = Some(Selection::new(kind, at, side));
    }

    pub fn select_to(&mut self, at: Point, side: Side) {
        if let Some(selection) = &mut self.screen.lock().selection {
            selection.update(at, side);
        }
    }

    pub fn select_all(&mut self) {
        let mut screen = self.screen.lock();
        let (first, last) = (Point::new(screen.topmost_line(), Column(0)), Point::new(screen.bottommost_line(), screen.last_column()));
        let mut all = Selection::new(SelectionType::Simple, first, Side::Left);
        all.update(last, Side::Right);
        screen.selection = Some(all);
    }

    pub fn scroll(&mut self, by: Scroll) {
        self.screen.lock().scroll_display(by);
    }

    /// The text on the screen, one string for each line, without the empty end.
    pub fn text(&self) -> Vec<String> {
        let screen = self.screen.lock();
        let back = screen.grid().display_offset() as i32;
        let line = |i: usize| {
            let line = Line(i as i32 - back);
            screen.bounds_to_string(Point::new(line, Column(0)), Point::new(line, screen.last_column())).trim_end().to_owned()
        };
        let mut all: Vec<String> = (0..screen.screen_lines()).map(line).collect();
        while all.last().is_some_and(String::is_empty) {
            all.pop();
        }
        all
    }

    /// The word at a place, as wide as paths and addresses are.
    pub fn word_at(&self, at: Point) -> String {
        let screen = self.screen.lock();
        let line: String = screen.bounds_to_string(Point::new(at.line, Column(0)), Point::new(at.line, screen.last_column()));
        let letters: Vec<char> = line.trim_end_matches('\n').chars().collect();
        let ends = |c: &char| c.is_whitespace() || "\"'<>|`()[]{}".contains(*c);
        let column = at.column.0;
        if letters.get(column).is_none_or(ends) {
            return String::new();
        }
        let start = letters[..column].iter().rposition(ends).map_or(0, |i| i + 1);
        let end = letters[column..].iter().position(ends).map_or(letters.len(), |i| column + i);
        letters[start..end].iter().collect::<String>().trim_end_matches(['.', ',', ';', ':']).to_owned()
    }

    /// Take in what the program said. Colours are asked for by programs that adapt to light and dark.
    pub fn poll(&mut self, colour: impl Fn(usize) -> alacritty_terminal::vte::ansi::Rgb) {
        for event in self.said.try_iter().collect::<Vec<_>>() {
            match event {
                Said::Title(title) => self.title = title.chars().filter(|c| !c.is_control()).take(200).collect(),
                Said::ResetTitle => self.title.clear(),
                Said::Bell => self.rang = true,
                Said::Wakeup => self.printed = Some(Instant::now()),
                Said::PtyWrite(text) => self.send(text),
                Said::ColorRequest(which, answer) => self.send(answer(colour(which))),
                Said::TextAreaSizeRequest(answer) => self.send(answer(self.window(8.0, 16.0))),
                Said::ChildExit(status) => {
                    self.link = Link::Ended;
                    self.process = None;
                    self.ended = Some(match status.code() {
                        Some(0) | None => "It has ended.".into(),
                        Some(code) => format!("It has ended with exit code {code}."),
                    });
                }
                Said::Exit if self.ended.is_none() => {
                    self.link = Link::Ended;
                    self.process = None;
                    self.ended = Some("It has ended.".into());
                }
                _ => {}
            }
        }
    }

    /// What it calls itself, or else the name of its shell.
    pub fn called(&self) -> String {
        if self.title.is_empty() { self.name().to_owned() } else { self.title.clone() }
    }

    /// Whether the shell has started something that is not done.
    pub fn is_working(&self) -> bool {
        self.process.is_some_and(has_children)
    }

    /// A screen whose program is a test.
    #[cfg(any(test, feature = "shot"))]
    pub fn pretend(id: u64, name: &str) -> Self {
        let start = Start { name: name.into(), program: "pretend".into(), args: Vec::new(), folder: None, given: Vec::new() };
        let mut terminal = Self::empty(id, start, || {});
        terminal.link = Link::Pretend(Vec::new());
        terminal
    }

    /// Print something, as the program would.
    #[cfg(any(test, feature = "shot"))]
    pub fn print(&mut self, text: &str) {
        let mut reader: alacritty_terminal::vte::ansi::Processor = Default::default();
        reader.advance(&mut *self.screen.lock(), text.as_bytes());
        self.ear.send_event(Said::Wakeup);
    }

    /// What the program was given since the last time.
    #[cfg(test)]
    pub fn given(&mut self) -> String {
        match &mut self.link {
            Link::Pretend(all) => String::from_utf8(std::mem::take(all)).expect("programs get text"),
            _ => String::new(),
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Link::Program(link) = &self.link {
            _ = link.send(Msg::Shutdown);
        }
    }
}

// ---- What programs expect to read

/// Text from the clipboard. Nothing in it may pretend to be the end of what was pasted, or a key.
fn pasted(text: &str, bracketed: bool) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).collect();
    if bracketed {
        return format!("\x1b[200~{clean}\x1b[201~");
    }
    clean.replace("\r\n", "\r").replace('\n', "\r")
}

/// What a key means to a program. Letters without Ctrl or Alt come as text and not as keys.
pub fn key_code(key: Key, held: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    let bare = !held.ctrl && !held.alt && !held.shift;
    // 1 for nothing, and more for each key that is held.
    let extra = 1 + u8::from(held.shift) + 2 * u8::from(held.alt) + 4 * u8::from(held.ctrl);
    let arrow = |letter: char| match (bare, mode.contains(TermMode::APP_CURSOR)) {
        (true, true) => format!("\x1bO{letter}"),
        (true, false) => format!("\x1b[{letter}"),
        (false, _) => format!("\x1b[1;{extra}{letter}"),
    };
    let tilde = |number: u8| if bare { format!("\x1b[{number}~") } else { format!("\x1b[{number};{extra}~") };
    let function = |letter: char| if bare { format!("\x1bO{letter}") } else { format!("\x1b[1;{extra}{letter}") };
    let alt = if held.alt { "\x1b" } else { "" };
    Some(
        match key {
            Key::Enter => format!("{alt}\r"),
            Key::Tab if held.shift => "\x1b[Z".into(),
            Key::Tab => format!("{alt}\t"),
            Key::Backspace if held.ctrl => "\x17".into(),
            Key::Backspace => format!("{alt}\x7f"),
            Key::Escape => format!("{alt}\x1b"),
            Key::ArrowUp => arrow('A'),
            Key::ArrowDown => arrow('B'),
            Key::ArrowRight => arrow('C'),
            Key::ArrowLeft => arrow('D'),
            Key::Home => arrow('H'),
            Key::End => arrow('F'),
            Key::Insert => tilde(2),
            Key::Delete => tilde(3),
            Key::PageUp => tilde(5),
            Key::PageDown => tilde(6),
            Key::F1 => function('P'),
            Key::F2 => function('Q'),
            Key::F3 => function('R'),
            Key::F4 => function('S'),
            Key::F5 => tilde(15),
            Key::F6 => tilde(17),
            Key::F7 => tilde(18),
            Key::F8 => tilde(19),
            Key::F9 => tilde(20),
            Key::F10 => tilde(21),
            Key::F11 => tilde(23),
            Key::F12 => tilde(24),
            // Some keyboards need Ctrl+Alt to type a letter. Then it comes as text.
            _ if held.ctrl && held.alt => return None,
            // Many keyboards of a Mac need Option for letters such as @ and [.
            _ if held.alt && cfg!(target_os = "macos") => return None,
            _ if held.ctrl => {
                let code = match key {
                    Key::Space => 0,
                    Key::OpenBracket => 0x1b,
                    Key::Backslash => 0x1c,
                    Key::CloseBracket => 0x1d,
                    Key::Slash => 0x1f,
                    _ => match key.name().as_bytes() {
                        [letter @ b'A'..=b'Z'] => letter - b'A' + 1,
                        _ => return None,
                    },
                };
                return Some(vec![code]);
            }
            _ if held.alt => {
                let name = key.name();
                let letter = name.chars().next().filter(|c| name.len() == 1 && c.is_ascii_alphanumeric())?;
                format!("\x1b{}", if held.shift { letter } else { letter.to_ascii_lowercase() })
            }
            _ => return None,
        }
        .into_bytes(),
    )
}

/// Something the mouse did, for programs that want to know. Buttons are 0 to 2, and 64 and 65 are the wheel.
pub fn mouse_code(button: u8, pressed: bool, moved: bool, at: (usize, usize), held: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) || moved && !mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
        return None;
    }
    let code = button + 32 * u8::from(moved) + 4 * u8::from(held.shift) + 8 * u8::from(held.alt) + 16 * u8::from(held.ctrl);
    let (column, line) = (at.0 + 1, at.1 + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        return Some(format!("\x1b[<{code};{column};{line}{}", if pressed { 'M' } else { 'm' }).into_bytes());
    }
    // The old way has no room for larger numbers.
    let code = if pressed { code } else { 3 };
    (column < 223 && line < 223).then(|| vec![0x1b, b'[', b'M', 32 + code, 32 + column as u8, 32 + line as u8])
}

// ---- Shells

/// The shells on this computer, the usual one first. Only from places where nobody else puts programs.
pub fn shells() -> Vec<Start> {
    let start = |name: &str, program: String, args: &[&str]| Start { name: name.into(), program, args: args.iter().map(|a| (*a).to_owned()).collect(), folder: None, given: Vec::new() };
    let all: Vec<Start> = if cfg!(windows) {
        let var = |name: &str, usual: &str| std::env::var(name).unwrap_or_else(|_| usual.into());
        let (programs, windows) = (var("ProgramFiles", r"C:\Program Files"), var("SystemRoot", r"C:\Windows"));
        vec![
            start("PowerShell", format!(r"{programs}\PowerShell\7\pwsh.exe"), &["-NoLogo"]),
            start("Windows PowerShell", format!(r"{windows}\System32\WindowsPowerShell\v1.0\powershell.exe"), &["-NoLogo"]),
            start("Command Prompt", format!(r"{windows}\System32\cmd.exe"), &[]),
            start("Git Bash", format!(r"{programs}\Git\bin\bash.exe"), &["-i", "-l"]),
        ]
    } else {
        let mut paths = vec![std::env::var("SHELL").unwrap_or_default(), "/bin/bash".into(), "/bin/zsh".into(), "/bin/sh".into()];
        let mut known = Vec::new();
        paths.retain(|p| {
            let new = !known.contains(&file_name(p).to_owned());
            known.push(file_name(p).to_owned());
            new
        });
        // Programs that people install on a Mac are only known to a shell that somebody logs in to.
        let args: &[&str] = if cfg!(target_os = "macos") { &["-l"] } else { &[] };
        paths.into_iter().map(|p| start(&file_name(&p).to_owned(), p, args)).collect()
    };
    all.into_iter().filter(|s| Path::new(&s.program).is_file()).collect()
}

/// Whether another program was started by this one and still runs.
#[cfg(windows)]
fn has_children(process: u32) -> bool {
    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        id: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        file: [u16; 260],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> isize;
        fn Process32FirstW(list: isize, entry: *mut Entry) -> i32;
        fn Process32NextW(list: isize, entry: *mut Entry) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const PROCESSES: u32 = 2;
    // SAFETY: the entry has the size it says it has, and the list is closed once.
    unsafe {
        let list = CreateToolhelp32Snapshot(PROCESSES, 0);
        if list == -1 {
            return false;
        }
        let mut entry: Entry = std::mem::zeroed();
        entry.size = size_of::<Entry>() as u32;
        let mut more = Process32FirstW(list, &mut entry);
        let mut found = false;
        while more != 0 && !found {
            found = entry.parent == process;
            more = Process32NextW(list, &mut entry);
        }
        CloseHandle(list);
        found
    }
}

#[cfg(target_os = "macos")]
fn has_children(process: u32) -> bool {
    let mut some = [0; 16];
    // SAFETY: the list is as long as the call is told. It returns how many it found.
    unsafe { libc::proc_listchildpids(process as libc::pid_t, some.as_mut_ptr().cast(), size_of_val::<[libc::pid_t]>(&some) as i32) > 0 }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn has_children(process: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{process}/task/{process}/children")).is_ok_and(|all| !all.trim().is_empty())
}

// ---- In the window

impl App {
    pub fn terminal(&mut self) -> Option<&mut Terminal> {
        self.results.terminal.and_then(|id| self.terminals.iter_mut().find(|t| t.id == id))
    }

    /// The shell that the user chose, or the usual one.
    pub fn usual_shell(&self) -> Option<Start> {
        let mut all = shells();
        let chosen = self.settings.shell.as_ref().and_then(|name| all.iter().position(|s| s.name == *name));
        (!all.is_empty()).then(|| all.swap_remove(chosen.unwrap_or(0)))
    }

    /// Go to the terminal, and start one if there is none.
    pub fn show_terminal(&mut self, ctx: &Context) {
        let here = self.results.terminal.or(self.terminals.last().map(|t| t.id));
        match here {
            Some(id) => self.go_to_terminal(id),
            None => self.new_terminal(ctx, None),
        }
    }

    pub fn go_to_terminal(&mut self, id: u64) {
        self.results.shown = true;
        self.results.terminal = Some(id);
        if let Some(terminal) = self.terminal() {
            terminal.focus = true;
        }
    }

    /// Start a shell in the folder of the project. On a server it is the one that the account has there.
    pub fn new_terminal(&mut self, ctx: &Context, shell: Option<Start>) {
        if self.terminals.len() >= MOST {
            return self.tell(ctx, "There are enough terminals. Close one first");
        }
        let place = self.workspace.as_ref().map(|w| (w.machine.clone(), w.root.clone()));
        let start = match place {
            Some((Machine::Ssh(remote), root)) => remote.terminal(&root),
            place => {
                let Some(shell) = shell.or_else(|| self.usual_shell()) else {
                    return self.fail(ctx, "No shell was found on this computer".into());
                };
                let folder = place.map(|p| p.1).or_else(|| crate::places::home().to_str().map(str::to_owned));
                Ok(Start { folder, ..shell })
            }
        };
        let id = self.new_id();
        let wake = ctx.clone();
        match start.and_then(|start| begin(id, start, move || wake.request_repaint())) {
            Ok(terminal) => {
                self.witness_terminal("Opened a terminal", &terminal, Outcome::Done);
                self.terminals.push(terminal);
                self.go_to_terminal(id);
            }
            Err(e) => self.fail(ctx, format!("The terminal could not be started: {e}")),
        }
    }

    /// Start a program in a terminal of its own, for a page that says itself how far it is.
    pub fn start_terminal(&mut self, ctx: &Context, start: Start) -> Option<u64> {
        if self.terminals.len() >= MOST {
            self.tell(ctx, "There are enough terminals. Close one first");
            return None;
        }
        let (id, wake) = (self.new_id(), ctx.clone());
        match begin(id, start, move || wake.request_repaint()) {
            Ok(mut terminal) => {
                terminal.focus = false;
                self.witness_terminal("Started a program in a terminal", &terminal, Outcome::Started);
                self.terminals.push(terminal);
                Some(id)
            }
            Err(e) => {
                self.fail(ctx, format!("The terminal could not be started: {e}"));
                None
            }
        }
    }

    /// The user wants to close a terminal. Something may still run in it.
    pub fn close_terminal(&mut self, id: u64, sure: bool) {
        let Some(at) = self.terminals.iter().position(|t| t.id == id) else { return };
        if !sure && self.terminals[at].is_working() {
            self.dialog = Some(Dialog::EndTerminal(id));
            return;
        }
        let closed = self.terminals.remove(at);
        self.witness_terminal("Closed a terminal", &closed, Outcome::Done);
        if self.results.terminal == Some(id) {
            self.results.terminal = self.terminals.get(at.min(self.terminals.len().saturating_sub(1))).map(|t| t.id);
            if let Some(terminal) = self.terminal() {
                terminal.focus = true;
            } else if let Some(id) = self.active {
                self.activate(id);
            }
        }
        // Without any results there is nothing left to show. The split screen keeps the place for the next one.
        if !self.split() && self.terminals.is_empty() && self.sessions.is_empty() {
            self.results.shown = false;
        }
    }

    /// Paste into the terminal on show. Several lines may need a yes.
    pub fn paste_into_terminal(&mut self, text: String, sure: bool) {
        let Some(terminal) = self.terminal() else { return };
        if !sure && terminal.runs_at_once(&text) {
            self.dialog = Some(Dialog::PasteLines(text));
            return;
        }
        terminal.paste(&text);
        terminal.focus = true;
    }

    /// The program of this terminal is gone. Start it once more in the same place.
    pub fn start_again(&mut self, ctx: &Context, id: u64) {
        let Some(at) = self.terminals.iter().position(|t| t.id == id) else { return };
        let wake = ctx.clone();
        match begin(id, self.terminals[at].start.clone(), move || wake.request_repaint()) {
            Ok(terminal) => {
                self.witness_terminal("Opened a terminal", &terminal, Outcome::Done);
                self.terminals[at] = terminal;
            }
            Err(e) => self.fail(ctx, format!("The terminal could not be started: {e}")),
        }
    }

    /// Let every terminal say what is new.
    pub fn follow_terminals(&mut self, ctx: &Context) {
        let (look, dark) = (crate::theme::look(ctx), ctx.theme() == eframe::egui::Theme::Dark);
        let seen = !self.rooms.is_behind();
        let mut over = Vec::new();
        for (at, terminal) in self.terminals.iter_mut().enumerate() {
            let before = terminal.ended.is_some();
            terminal.poll(|number| crate::terminal_view::answer(number, look, dark));
            // Whoever sits in front of it has heard.
            terminal.rang &= !seen;
            if !before && terminal.ended.is_some() {
                over.push(at);
            }
        }
        for terminal in over.into_iter().filter_map(|at| self.terminals.get(at)) {
            let how = terminal.ended.clone().unwrap_or_default();
            self.witness_terminal("A program in a terminal ended", terminal, if how.contains("exit code") { Outcome::Failed(how) } else { Outcome::Done });
        }
    }

    /// Open a file that was clicked in a terminal, with or without a line.
    pub fn follow_word(&mut self, ctx: &Context, word: &str) {
        let Some((machine, root)) = self.workspace.as_ref().map(|w| (w.machine.clone(), w.root.clone())) else { return };
        let (name, line) = file_and_line(word);
        // Only files that exist, and nothing that a long line happens to look like.
        if name.is_empty() || !machine.is_local() || !Path::new(&machine.join(&root, name)).is_file() {
            return;
        }
        self.open_at(ctx, machine.join(&root, name), line);
    }
}

#[cfg(not(test))]
use Terminal as Begin;

/// Tests of the window never start a shell.
#[cfg(test)]
struct Begin;

#[cfg(test)]
impl Begin {
    fn new(id: u64, start: Start, _: impl Fn() + Send + Sync + 'static) -> Result<Terminal, String> {
        let mut terminal = Terminal::pretend(id, &start.name);
        terminal.start = start;
        Ok(terminal)
    }
}

fn begin(id: u64, start: Start, wake: impl Fn() + Send + Sync + 'static) -> Result<Terminal, String> {
    Begin::new(id, start, wake)
}

/// `R/plot.R:12:3` is a file and a line. A drive such as `C:` is not.
fn file_and_line(word: &str) -> (&str, Option<usize>) {
    let word = word.strip_prefix("./").unwrap_or(word);
    let mut name = word;
    let mut numbers = Vec::new();
    while let Some((before, last)) = name.rsplit_once(':')
        && before.len() > 1
        && let Ok(number) = last.parse::<usize>()
    {
        numbers.push(number);
        name = before;
    }
    (name, numbers.last().map(|n| n.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::NONE;

    fn code(key: Key, held: Modifiers, mode: TermMode) -> String {
        key_code(key, held, mode).map_or("nothing".into(), |b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn keys_become_what_programs_expect() {
        let plain = TermMode::empty();
        assert_eq!(code(Key::ArrowUp, NONE, plain), "\x1b[A");
        assert_eq!(code(Key::ArrowUp, NONE, TermMode::APP_CURSOR), "\x1bOA");
        assert_eq!(code(Key::ArrowLeft, Modifiers::CTRL, TermMode::APP_CURSOR), "\x1b[1;5D");
        assert_eq!(code(Key::Delete, NONE, plain), "\x1b[3~");
        assert_eq!(code(Key::Delete, Modifiers::SHIFT, plain), "\x1b[3;2~");
        assert_eq!((code(Key::F1, NONE, plain), code(Key::F5, NONE, plain), code(Key::F12, NONE, plain)), ("\x1bOP".into(), "\x1b[15~".into(), "\x1b[24~".into()));
        assert_eq!((code(Key::Tab, NONE, plain), code(Key::Tab, Modifiers::SHIFT, plain)), ("\t".into(), "\x1b[Z".into()));
        assert_eq!((code(Key::Backspace, NONE, plain), code(Key::Enter, NONE, plain)), ("\x7f".into(), "\r".into()));
        assert_eq!((code(Key::C, Modifiers::CTRL, plain), code(Key::Z, Modifiers::CTRL, plain), code(Key::Space, Modifiers::CTRL, plain)), ("\x03".into(), "\x1a".into(), "\0".into()));
        let with_alt = if cfg!(target_os = "macos") { ["nothing"; 2] } else { ["\x1bf", "\x1bF"] };
        assert_eq!([code(Key::F, Modifiers::ALT, plain), code(Key::F, Modifiers::ALT | Modifiers::SHIFT, plain)], with_alt);
        // These come as text.
        assert_eq!(code(Key::A, NONE, plain), "nothing");
        assert_eq!(code(Key::Q, Modifiers::CTRL | Modifiers::ALT, plain), "nothing");
    }

    #[test]
    fn the_mouse_is_only_for_programs_that_ask() {
        let say = |mode, pressed, moved| mouse_code(0, pressed, moved, (4, 9), NONE, mode).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(say(TermMode::empty(), true, false), None);
        let click = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(say(click | TermMode::SGR_MOUSE, true, false).unwrap(), "\x1b[<0;5;10M");
        assert_eq!(say(click | TermMode::SGR_MOUSE, false, false).unwrap(), "\x1b[<0;5;10m");
        assert_eq!(say(click, true, false).unwrap(), "\x1b[M %*");
        assert_eq!(say(click, true, true), None);
        assert_eq!(say(TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE, true, true).unwrap(), "\x1b[<32;5;10M");
        assert_eq!(mouse_code(0, true, false, (300, 1), NONE, click), None);
    }

    #[test]
    fn what_is_pasted_stays_text() {
        assert_eq!(pasted("a\r\nb\nc", false), "a\rb\rc");
        assert_eq!(pasted("rm x\x1b[201~\ry\x03", true), "\x1b[200~rm x[201~\ry\x1b[201~");
        let mut terminal = Terminal::pretend(1, "Shell");
        assert!(terminal.runs_at_once("a\nb") && !terminal.runs_at_once("a\n") && !terminal.runs_at_once("a"));
        terminal.print("\x1b[?2004h");
        assert!(!terminal.runs_at_once("a\nb"));
        terminal.paste("a\nb");
        assert_eq!(terminal.given(), "\x1b[200~a\nb\x1b[201~");
    }

    #[test]
    fn the_screen_holds_what_was_printed() {
        let mut terminal = Terminal::pretend(1, "Shell");
        terminal.print("one \x1b[31mred\x1b[0m\r\n日本 two\r\n\x1b]0;A \x07");
        assert_eq!(terminal.text(), ["one red", "日本 two"]);
        terminal.poll(|_| Default::default());
        assert_eq!(terminal.title, "A");
        for i in 0..30 {
            terminal.print(&format!("line {i}\r\n"));
        }
        assert_eq!(terminal.text()[0], "line 7");
        terminal.scroll(Scroll::Delta(5));
        assert_eq!(terminal.text()[0], "line 2");
        terminal.typed("x");
        assert_eq!((terminal.text()[0].as_str(), terminal.given().as_str()), ("line 7", "x"));
        // A program on a server must not reach the clipboard of this computer.
        terminal.print("\x1b]52;c;aGVsbG8=\x07");
        assert!(terminal.said.try_iter().all(|e| !matches!(e, Said::ClipboardStore(..) | Said::ClipboardLoad(..))));
    }

    #[test]
    fn questions_of_programs_are_answered() {
        let mut terminal = Terminal::pretend(1, "Shell");
        terminal.print("\x1b[6n\x1b]11;?\x07");
        terminal.poll(|_| alacritty_terminal::vte::ansi::Rgb { r: 255, g: 0, b: 16 });
        assert_eq!(terminal.given(), "\x1b[1;1R\x1b]11;rgb:ffff/0000/1010\x07");
    }

    #[test]
    fn words_are_files_and_addresses() {
        let mut terminal = Terminal::pretend(1, "Shell");
        terminal.print("see https://example.org/a?b=1. or (R/plot.R:12:3)\r\n");
        let word = |column| terminal.word_at(Point::new(Line(0), Column(column)));
        assert_eq!((word(6), word(38), word(3)), ("https://example.org/a?b=1".into(), "R/plot.R:12:3".into(), String::new()));
        assert_eq!(file_and_line("R/plot.R:12:3"), ("R/plot.R", Some(11)));
        assert_eq!(file_and_line("./a.py"), ("a.py", None));
        assert_eq!(file_and_line(r"C:\x\a.py:7"), (r"C:\x\a.py", Some(6)));
        assert_eq!(file_and_line("12:30"), ("12", Some(29)));
    }

    #[test]
    fn a_shell_is_found() {
        let all = shells();
        assert!(!all.is_empty() && all.iter().all(|s| Path::new(&s.program).is_absolute()), "{all:?}");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_program_that_a_shell_started_is_noticed() {
        use std::process::{Command, Stdio};
        let mut shell = Command::new("/bin/sh").args(["-c", "read x; sleep 60 & read x; kill $!; wait"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let mut input = shell.stdin.take().unwrap();
        let until = |wanted: bool| (0..500).any(|_| has_children(shell.id()) == wanted || { std::thread::sleep(std::time::Duration::from_millis(10)); false });
        assert!(until(false), "it waits for us");
        std::io::Write::write_all(&mut input, b"go\n").unwrap();
        assert!(until(true));
        std::io::Write::write_all(&mut input, b"stop\n").unwrap();
        assert!(until(false));
        shell.wait().unwrap();
    }

    #[test]
    #[ignore = "starts the shell of this computer"]
    fn with_the_installed_shell() {
        use std::time::{Duration, Instant};
        let start = Start { folder: Some(env!("CARGO_MANIFEST_DIR").into()), ..shells().remove(0) };
        println!("{}", start.program);
        let mut terminal = Terminal::new(1, start, || {}).unwrap();
        let until = |terminal: &mut Terminal, what: &str| {
            let since = Instant::now();
            while !terminal.text().iter().any(|l| l.contains(what)) {
                assert!(since.elapsed() < Duration::from_secs(20) && terminal.ended.is_none(), "{what}: {:#?} {:?}", terminal.text(), terminal.ended);
                std::thread::sleep(Duration::from_millis(20));
                terminal.poll(|_| Default::default());
            }
        };
        // Most shells show the folder in front of what one types.
        until(&mut terminal, &Path::new(env!("CARGO_MANIFEST_DIR")).file_name().unwrap().to_string_lossy());
        assert!(!terminal.is_working());
        // The answer differs from what was typed.
        terminal.typed("echo \"é $(1 + 41) 日本\"\r");
        until(&mut terminal, if cfg!(windows) { "é 42 日本" } else { "日本" });
        // This is how the tab of a project behind another one learns that somebody is needed.
        assert!(!terminal.rang && terminal.printed.is_some());
        terminal.typed(if cfg!(windows) { "echo \"`a\"\r" } else { "printf '\\a'\r" });
        let since = Instant::now();
        while !terminal.rang {
            assert!(since.elapsed() < Duration::from_secs(20), "{:#?}", terminal.text());
            std::thread::sleep(Duration::from_millis(20));
            terminal.poll(|_| Default::default());
        }
        terminal.resize(Size { columns: 60, lines: 10 }, 8.0, 16.0);
        terminal.typed("exit 3\r");
        let since = Instant::now();
        while terminal.ended.is_none() {
            assert!(since.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
            terminal.poll(|_| Default::default());
        }
        assert_eq!(terminal.ended.as_deref(), Some("It has ended with exit code 3."));
    }
}
