//! Folders on servers: connecting to one, and the questions that come with it.
//!
//! The system's `ssh` does the connecting. When it needs a password, or does not know a server yet, it starts Chevron
//! once more to ask (see SSH_ASKPASS in its manual). That copy has no window. It passes the question on to the one
//! that is open, and gives the answer to `ssh`.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use eframe::egui::Context;
use serde::{Deserialize, Serialize};

use crate::app::{App, Dialog, Event};
use crate::machine::Machine;
use crate::places::Place;
use crate::session::{escape, unescape};
use crate::ssh::{Askpass, FOR_GIT, QUIET, Remote, configured_hosts, random_hex};
use crate::steady::{Line, State};

/// Tells the copy that asks where the window is: a port, a token and a name for the `ssh` that wants to know.
pub const ASKPASS: &str = "CHEVRON_ASKPASS";
const MANY: usize = 8;
/// No question is longer than this.
const LONGEST: u64 = 64 * 1024;

/// A folder that was open before.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Spot {
    pub host: String,
    pub folder: String,
}

#[derive(Default)]
pub struct Servers {
    /// Names from the user's own SSH settings, and where those are.
    pub names: Vec<String>,
    pub config: Option<PathBuf>,
    /// Those that Chevron stays connected to.
    pub lines: Vec<Line>,
    /// What `ssh` wants to know, the oldest first.
    pub questions: Vec<Question>,
    /// Those that the explorer went to. Their connections stay for as long as Chevron runs.
    pub visited: Vec<Arc<Remote>>,
    /// The home of the account on each server, and the drives that it has.
    pub drives: HashMap<String, Vec<Place>>,
    ask: Option<Askpass>,
    /// What was asked already, and by which `ssh`.
    asked: HashSet<(String, String)>,
    /// Those that do not get any more answers.
    given_up: HashSet<String>,
    /// Passwords that the user lets Chevron remember for a while, by the question.
    kept: HashMap<String, Kept>,
    ticket: u64,
    stop: Arc<AtomicBool>,
    /// Takes the place of a real connection.
    #[cfg(any(test, feature = "shot"))]
    pub pretend: Option<fn(&str) -> Result<Remote, String>>,
}

struct Kept {
    answer: String,
    /// The `ssh` that wanted to know it.
    process: String,
    /// The user knew that it stays until Chevron is closed.
    for_long: bool,
}

/// What the sheet asks for.
#[derive(Clone, Default)]
pub struct Door {
    pub host: String,
    pub folder: String,
    /// Whether to stay connected, if the user said so here.
    pub stay: Option<bool>,
    /// The user does not want to type the folder, but to look for it.
    pub browses: bool,
    pub trouble: Option<String>,
    pub going: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A password, or a code from a phone.
    Secret,
    /// Whether to trust a server that this computer does not know yet.
    Stranger,
    /// Yes or no.
    Agree,
}

pub struct Question {
    pub process: String,
    pub text: String,
    pub kind: Kind,
    /// The last answer was not right.
    pub again: bool,
    pub typed: String,
    pub keep: bool,
    /// It has not been on show yet.
    pub fresh: bool,
    reply: Sender<Option<String>>,
}

pub enum Happened {
    Asked(Question),
    /// Nobody waits for this answer any more.
    Withdrawn { process: String, text: String },
    News(String),
    Connected { ticket: u64, spot: Spot, result: Result<(Machine, String), String> },
    /// How it is with a server that Chevron stays connected to.
    Held { number: u64, state: State },
}

impl Question {
    pub fn new(process: String, hint: &str, text: String, reply: Sender<Option<String>>) -> Self {
        let kind = if text.contains("(yes/no") { Kind::Stranger } else if hint == "confirm" { Kind::Agree } else { Kind::Secret };
        Self { keep: kind == Kind::Secret && lasts(&text), process, text, kind, again: false, typed: String::new(), fresh: true, reply }
    }

    /// Whether the same answer will do the next time as well.
    pub fn lasts(&self) -> bool {
        self.kind == Kind::Secret && lasts(&self.text)
    }

    /// It is about a key that does not exist yet, which may do without a passphrase.
    pub fn is_for_new_key(&self) -> bool {
        is_for_new_key(&self.text)
    }
}

fn is_for_new_key(text: &str) -> bool {
    text.contains("empty for no passphrase") || text.contains("same passphrase again")
}

/// Codes from a phone only work once.
fn lasts(text: &str) -> bool {
    let known = is_for_new_key(text);
    let text = text.to_lowercase();
    !known && (text.contains("password") || text.contains("passphrase")) && !["one-time", "verification", "code", "otp", "token"].iter().any(|w| text.contains(w))
}

/// `ssh` started this copy to ask something. Prints the answer. Returns the exit code.
pub fn pass_on(setting: &str, hint: &str, text: &str) -> i32 {
    // Git has its own way to sign in to web addresses, and that is not in this window.
    if text.contains(" for 'http") {
        return 1;
    }
    match ask(setting, hint, text) {
        Some(answer) => {
            println!("{answer}");
            0
        }
        None => 1,
    }
}

fn ask(setting: &str, hint: &str, text: &str) -> Option<String> {
    let [port, token, process] = setting.split(' ').collect::<Vec<_>>()[..] else { return None };
    let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse().ok()?)).ok()?;
    writeln!(line, "{token}\t{process}\t{}\t{}", escape(hint), escape(text)).ok()?;
    let mut answer = String::new();
    BufReader::new(line).read_line(&mut answer).ok()?;
    answer.strip_prefix('+').map(|a| unescape(a.trim_end_matches('\n')))
}

/// Wait for questions, on a port that only this computer can reach. Without the token nobody gets through.
fn listen(post: impl Fn(Happened) -> bool + Send + Sync + 'static) -> Result<Askpass, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let (token, post) = (random_hex(), Arc::new(post));
    let expected = token.clone();
    thread::spawn(move || {
        for line in listener.incoming().flatten() {
            let (expected, post) = (expected.clone(), post.clone());
            thread::spawn(move || attend(line, &expected, &*post));
        }
    });
    Ok(Askpass { port, token })
}

/// Pass one question on, and wait for its answer.
fn attend(mut line: TcpStream, expected: &str, post: &dyn Fn(Happened) -> bool) -> Option<()> {
    line.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut asked = String::new();
    BufReader::new((&line).take(LONGEST)).read_line(&mut asked).ok()?;
    let [token, process, hint, text] = asked.trim_end_matches('\n').splitn(4, '\t').collect::<Vec<_>>()[..] else { return None };
    if token != expected {
        return None;
    }
    let (process, hint, text) = (process.to_owned(), unescape(hint), tidy(&unescape(text)));
    if hint == "none" {
        // It only wants to say something, such as that a security key waits for a touch.
        post(Happened::News(text));
        return line.write_all(b"+\n").ok();
    }
    let (reply, answer) = channel();
    post(Happened::Asked(Question::new(process.clone(), &hint, text.clone(), reply)));
    line.set_read_timeout(Some(Duration::from_millis(1))).ok()?;
    loop {
        match answer.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(answer)) => return writeln!(line, "+{}", escape(&answer)).ok(),
            Ok(None) | Err(RecvTimeoutError::Disconnected) => return line.write_all(b"-\n").ok(),
            Err(RecvTimeoutError::Timeout) => {
                let gone = match line.peek(&mut [0]) {
                    Ok(0) => true,
                    Ok(_) => false,
                    Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
                };
                if gone {
                    post(Happened::Withdrawn { process, text });
                    return None;
                }
            }
        }
    }
}

/// Servers can put anything into their questions, so only plain text is left of it.
fn tidy(text: &str) -> String {
    let text: String = text.replace("\r\n", "\n").chars().filter(|c| *c == '\n' || !c.is_control()).take(2000).collect();
    text.trim().to_owned()
}

/// Say what `ssh` means, with its own words after that.
pub fn explain(host: &str, said: &str) -> String {
    let has = |words: &str| said.to_lowercase().contains(words);
    let what = if has("remote host identification has changed") || has("host key verification failed") && has("changed") {
        format!("Something is different about {host}. It does not have the key that this computer knows, so Chevron did not connect. Ask the people who run the server whether they changed it, before you do anything else.")
    } else if has("could not resolve hostname") {
        format!("There is no server called {host}, or this computer is not on its network.")
    } else if has("permission denied") || has("too many authentication failures") {
        format!("{host} did not let you in. Check the user name, and the password or the key.")
    } else if has("timed out") || has("no route to host") || has("network is unreachable") {
        format!("{host} did not answer. Check whether this computer is on its network.")
    } else if has("connection refused") {
        format!("{host} does not take SSH connections.")
    } else if has("host key verification failed") {
        format!("Chevron did not connect to {host}, because you did not say that you trust it.")
    } else {
        String::new()
    };
    let said = said.lines().filter(|l| !l.contains("@@@")).collect::<Vec<_>>().join("\n");
    [what.as_str(), said.trim()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n")
}

impl App {
    /// The server that the open folder is on.
    pub fn host(&self) -> Option<&str> {
        self.workspace.as_ref()?.machine.host()
    }

    /// Whether the open folder is on this computer. If it is not, say that this part of Chevron needs one that is.
    pub fn is_here(&mut self, ctx: &Context, what: &str) -> bool {
        let Some(host) = self.host().map(str::to_owned) else { return true };
        self.tell(ctx, format!("{what} only for folders on this computer. This one is on {host}."));
        false
    }

    pub fn read_server_names(&mut self) {
        let config = self.servers.config.as_ref().and_then(|c| std::fs::read_to_string(c).ok());
        self.servers.names = configured_hosts(&config.unwrap_or_default());
    }

    pub fn offer_server(&mut self) {
        self.read_server_names();
        let last = self.settings.servers.first();
        let host = last.map(|s| s.host.clone()).unwrap_or_default();
        self.dialog = Some(Dialog::Server(Door { folder: self.folder_on(&host), host, ..Default::default() }));
    }

    /// The folder that was open last on a server.
    pub fn folder_on(&self, host: &str) -> String {
        self.settings.servers.iter().find(|s| s.host == host).map_or("~".into(), |s| s.folder.clone())
    }

    /// Open a folder on a server that was open before.
    pub fn return_to(&mut self, ctx: &Context, spot: Spot) {
        self.connect(ctx, Door { host: spot.host, folder: spot.folder, ..Default::default() });
    }

    /// Connect, and keep the sheet open until that is done.
    pub fn connect(&mut self, ctx: &Context, mut door: Door) {
        self.stop_connecting();
        let spot = Spot { host: door.host.trim().into(), folder: if door.folder.trim().is_empty() { "~".into() } else { door.folder.trim().into() } };
        (door.going, door.trouble) = (true, None);
        let browses = door.browses;
        self.dialog = Some(Dialog::Server(door));
        let stop = self.servers.stop.clone();
        // One connection is enough for every folder on a server.
        let held = self.known_remote(&spot.host);
        let remote = held.map_or_else(|| self.reach(ctx, &spot.host).map(Arc::new), Ok);
        let ticket = self.servers.ticket;
        self.job(ctx, move || {
            let result = remote.and_then(|remote| {
                remote.connect(&stop)?;
                let machine = Machine::Ssh(remote);
                let root = machine.folder(&spot.folder);
                // Whoever looks for a folder may have typed only a part of it.
                let root = if browses { root.or_else(|_| machine.folder("~")) } else { root };
                let root = root.map_err(|e| format!("There is no folder {} that you can open.\n\n{e}", spot.folder))?;
                Ok((machine, root))
            });
            Event::Server(Happened::Connected { ticket, spot, result })
        });
    }

    pub fn reach(&mut self, ctx: &Context, host: &str) -> Result<Remote, String> {
        #[cfg(any(test, feature = "shot"))]
        if let Some(pretend) = self.servers.pretend {
            return pretend(host);
        }
        // Nobody wants a test that connects somewhere.
        if cfg!(test) {
            return Err("Tests do not connect to servers.".into());
        }
        self.may_ask(ctx)?;
        Remote::new(host, self.servers.ask.clone())
    }

    /// Get ready for questions of any `ssh` that Chevron starts.
    pub fn may_ask(&mut self, ctx: &Context) -> Result<Askpass, String> {
        if self.servers.ask.is_none() {
            self.servers.ask = Some(self.listen(ctx)?);
        }
        self.servers.ask.clone().ok_or_else(String::new)
    }

    fn listen(&self, ctx: &Context) -> Result<Askpass, String> {
        let post = std::sync::Mutex::new(self.posting(ctx));
        listen(move |what| post.lock().unwrap_or_else(|e| e.into_inner())(Event::Server(what)))
    }

    /// The user changed their mind.
    pub fn stop_connecting(&mut self) {
        self.servers.ticket += 1;
        std::mem::take(&mut self.servers.stop).store(true, Ordering::Relaxed);
    }

    /// Whether an answer is of use for as long as Chevron runs: for Git, and for servers that it stays connected to.
    pub fn is_needed_again(&self, process: &str) -> bool {
        let is_visited = |host: &str| self.servers.visited.iter().any(|r| r.target == host);
        self.is_for_always(process) || process.split_once('@').is_some_and(|(_, host)| is_visited(host))
    }

    fn is_for_always(&self, process: &str) -> bool {
        process.starts_with(FOR_GIT) || process.split_once('@').is_some_and(|(_, host)| self.stays_connected(host))
    }

    /// Put a folder at the top of those that were open before.
    pub fn remember_spot(&mut self, ctx: &Context, spot: Spot) {
        self.settings.servers.retain(|s| *s != spot);
        self.settings.servers.insert(0, spot);
        self.settings.servers.truncate(MANY);
        self.save_settings(ctx);
    }

    /// Without anything open on a server, its password is not needed either.
    pub fn forget_passwords(&mut self) {
        if !self.is_on_a_server() {
            let mut kept = std::mem::take(&mut self.servers.kept);
            kept.retain(|_, k| self.is_for_always(&k.process) || k.for_long && self.is_needed_again(&k.process));
            self.servers.kept = kept;
        }
    }

    pub fn server_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Asked(mut question) => {
                // One key may be there for both Git and a server. Whoever needs its passphrase longer counts.
                let long = self.servers.kept.get(&question.text).is_some_and(|k| self.is_needed_again(&k.process));
                let servers = &mut self.servers;
                if servers.given_up.contains(&question.process) {
                    _ = question.reply.send(None);
                    return;
                }
                question.again = !servers.asked.insert((question.process.clone(), question.text.clone()));
                if question.again {
                    servers.kept.remove(&question.text);
                } else if let Some(known) = servers.kept.get_mut(&question.text) {
                    _ = question.reply.send(Some(known.answer.clone()));
                    if !long {
                        known.process = question.process;
                    }
                    return;
                }
                if question.process.starts_with(QUIET) {
                    // Nobody expects a question now. The list of servers says that this one needs the user.
                    servers.given_up.insert(question.process);
                    _ = question.reply.send(None);
                    return;
                }
                servers.questions.push(question);
            }
            Happened::Withdrawn { process, text } => self.servers.questions.retain(|q| q.process != process || q.text != text),
            Happened::News(text) => self.tell(ctx, text),
            Happened::Held { number, state } => self.server_held(ctx, number, state),
            Happened::Connected { ticket, result, .. } if ticket != self.servers.ticket => drop(result),
            Happened::Connected { spot, result, .. } => match result {
                Ok((machine, root)) => {
                    let (mut stay, mut browses) = (None, false);
                    if let Some(Dialog::Server(door)) = &self.dialog {
                        (stay, browses) = (door.stay, door.browses);
                        self.dialog = None;
                    }
                    let host = spot.host.clone();
                    if browses {
                        if let Machine::Ssh(remote) = &machine {
                            self.remember_visit(remote);
                        }
                        self.pick_folder_on(ctx, machine, root);
                    } else {
                        self.remember_spot(ctx, Spot { folder: root.clone(), ..spot });
                        self.enter(ctx, machine, root);
                    }
                    match stay {
                        Some(stay) if stay != self.stays_connected(&host) => self.stay_connected(ctx, &host, stay),
                        // The list may still say that it could not be reached.
                        _ if self.is_cut_off(&host) => self.try_server(&host),
                        _ => {}
                    }
                }
                Err(said) => {
                    if let Some(Dialog::Server(door)) = &mut self.dialog {
                        (door.going, door.browses) = (false, false);
                        door.trouble = Some(explain(&spot.host, &said));
                    }
                }
            },
        }
    }

    /// Answer the question on show. `None` stops the connection that needs to know.
    pub fn answer_ssh(&mut self, answer: Option<String>) {
        if self.servers.questions.is_empty() {
            return;
        }
        let question = self.servers.questions.remove(0);
        let for_long = self.is_needed_again(&question.process);
        match &answer {
            Some(answer) if question.keep && question.lasts() => _ = self.servers.kept.insert(question.text, Kept { answer: answer.clone(), process: question.process, for_long }),
            Some(_) => {}
            None => {
                let is_for_git = question.process.starts_with(FOR_GIT);
                self.servers.given_up.insert(question.process);
                match &mut self.dialog {
                    Some(Dialog::Server(door)) => {
                        door.going = false;
                        self.stop_connecting();
                    }
                    Some(Dialog::Github(joining)) if is_for_git => {
                        joining.busy = false;
                        self.leave_github();
                    }
                    _ => {}
                }
            }
        }
        _ = question.reply.send(answer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn a_question_finds_the_window_and_its_answer_the_way_back() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let notes = seen.clone();
        let to = listen(move |what| {
            if let Happened::Asked(q) = what {
                notes.lock().unwrap().push((q.process.clone(), q.text.clone(), q.kind));
                let answer = if q.text.contains("nobody") { None } else { Some("pass\tword\\ é".to_owned()) };
                q.reply.send(answer).unwrap();
            }
            true
        }).unwrap();
        let setting = format!("{} {} abc", to.port, to.token);
        assert_eq!(ask(&setting, "", "ana@lab's password: ").as_deref(), Some("pass\tword\\ é"));
        assert_eq!(ask(&setting, "confirm", "Use the\u{1b}[31m key?\r\nReally?"), Some("pass\tword\\ é".into()));
        assert_eq!(ask(&setting, "", "nobody knows"), None);
        assert_eq!(*seen.lock().unwrap(), [
            ("abc".into(), "ana@lab's password:".into(), Kind::Secret),
            ("abc".into(), "Use the[31m key?\nReally?".into(), Kind::Agree),
            ("abc".into(), "nobody knows".into(), Kind::Secret),
        ]);
        // Somebody else on this computer does not get through.
        assert_eq!(ask(&format!("{} {} abc", to.port, "0".repeat(32)), "", "Password?"), None);
        assert_eq!(ask("x", "", "Password?"), None);
        assert_eq!(seen.lock().unwrap().len(), 3);
    }

    #[test]
    fn git_does_not_ask_for_web_passwords_here() {
        assert_eq!(pass_on("1 t x", "", "Username for 'https://github.com': "), 1);
        assert_eq!(pass_on("1 t x", "", "Password for 'https://sam@github.com': "), 1);
        assert!(lasts("Enter passphrase for key 'C:\\Users\\ana/.ssh/id_ed25519': ") && !lasts("Enter passphrase for \"id_ed25519\" (empty for no passphrase): ") && !lasts("Enter same passphrase again: "));
    }

    #[test]
    fn a_question_that_nobody_waits_for_goes_away() {
        let (news, heard) = channel();
        let news = Mutex::new(news);
        let to = listen(move |what| news.lock().unwrap().send(what).is_ok()).unwrap();
        let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, to.port)).unwrap();
        writeln!(line, "{}\tabc\t\tPassword:", to.token).unwrap();
        let wait = Duration::from_secs(10);
        let Happened::Asked(question) = heard.recv_timeout(wait).unwrap() else { panic!() };
        drop(line);
        assert!(matches!(heard.recv_timeout(wait).unwrap(), Happened::Withdrawn { process, text } if process == "abc" && text == "Password:"));
        assert!(question.keep);
    }

    /// The real programs of OpenSSH ask in the same way, whatever it is about. This one only needs a key, no server.
    #[test]
    #[ignore = "starts the installed ssh-keygen, and Chevron from the last cargo build"]
    fn with_the_installed_ssh() {
        let keygen = PathBuf::from(crate::ssh::program().unwrap()).with_file_name(if cfg!(windows) { "ssh-keygen.exe" } else { "ssh-keygen" });
        let name = if cfg!(windows) { "chevron.exe" } else { "chevron" };
        let chevron = std::env::current_exe().unwrap().ancestors().map(|f| f.join(name)).find(|p| p.is_file()).expect("run cargo build first");
        let dir = crate::machine::tests::TempDir::new();
        let key = dir.0.join("key");
        let run = |args: &[&str], setting: &str| {
            let mut command = std::process::Command::new(&keygen);
            command.args(args).arg("-f").arg(&key).env("SSH_ASKPASS", &chevron).env("SSH_ASKPASS_REQUIRE", "force").env("DISPLAY", "chevron").env(ASKPASS, setting);
            crate::machine::run_local(&mut command, b"").map(|o| String::from_utf8_lossy(&o).into_owned())
        };
        run(&["-q", "-t", "ed25519", "-N", "open sesame", "-C", "chevron test"], "").unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let notes = asked.clone();
        let to = listen(move |what| {
            if let Happened::Asked(q) = what {
                notes.lock().unwrap().push((q.text.clone(), q.kind));
                q.reply.send(Some("open sesame".into())).unwrap();
            }
            true
        }).unwrap();
        let printed = run(&["-y"], &format!("{} {} abc", to.port, to.token)).unwrap();
        assert!(printed.starts_with("ssh-ed25519 "), "{printed}");
        let asked = asked.lock().unwrap();
        println!("{asked:?}");
        assert!(asked.len() == 1 && asked[0].1 == Kind::Secret && lasts(&asked[0].0));
    }

    #[test]
    fn what_ssh_says_is_put_into_words() {
        for (said, start) in [
            ("ssh: Could not resolve hostname lab: No such host is known.", "There is no server called lab"),
            ("ana@lab: Permission denied (publickey,password).", "lab did not let you in"),
            ("@@@@\n@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\n@@@@\nHost key verification failed.", "Something is different about lab"),
            ("ssh: connect to host lab port 22: Connection timed out", "lab did not answer"),
            ("ssh: connect to host lab port 22: Connection refused", "lab does not take"),
            ("Something new", "Something new"),
        ] {
            let text = explain("lab", said);
            assert!(text.starts_with(start) && text.contains(said.lines().last().unwrap()) && !text.contains("@@@"), "{text}");
        }
    }
}
