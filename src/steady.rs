//! Servers that Chevron stays connected to: it connects when it starts, and again after a break.
//!
//! One connection serves every folder that is open on such a server. Chevron looks after it twice a minute and tries
//! again by itself if it is gone, but it bothers nobody with a question in the middle of something else.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use eframe::egui::Context;

use crate::app::{App, Dialog, Event};
use crate::machine::Machine;
use crate::server::{Door, Happened, explain};
use crate::ssh::Remote;

/// How long a connection is left alone before Chevron looks whether it is still there.
const PULSE: Duration = Duration::from_secs(30);
/// How long to wait before the next try, in seconds. A laptop that wakes up needs a moment, and one that is somewhere
/// else for the whole day should not try all the time.
const PAUSES: [u64; 5] = [5, 15, 60, 120, 300];
/// More would be a list to read instead of one to choose from.
const MANY: usize = 12;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum State {
    Connecting,
    On,
    /// It can't be reached at the moment. Chevron goes on trying.
    Away(String),
    /// It said no, or wants to know something. Trying again without the user could lock their account.
    Needs(String),
}

pub struct Line {
    pub host: String,
    pub state: State,
    pub remote: Arc<Remote>,
    number: u64,
    /// It was away, and folders that are open there may have missed something.
    missed: bool,
    /// Tells the thread that the user wants a connection now. It ends when this is gone.
    wake: Sender<()>,
    stop: Arc<AtomicBool>,
}

impl Drop for Line {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Whether another try would only end the same way.
fn is_final(why: &str) -> bool {
    let why = why.to_lowercase();
    ["permission denied", "too many authentication", "host key verification failed", "identification has changed"].iter().any(|w| why.contains(w))
}

/// Look after one connection for as long as somebody wants it. Every change is passed on.
fn keep(remote: &Remote, stop: &AtomicBool, wake: &Receiver<()>, pulse: Duration, post: impl Fn(State) -> bool) {
    let (mut asks, mut tries, mut last) = (true, 0, None);
    loop {
        let (state, pause) = match remote.hold(asks, stop) {
            Ok(()) => {
                tries = 0;
                (State::On, Some(pulse))
            }
            Err(why) if is_final(&why) => (State::Needs(why), None),
            Err(why) => {
                let pause = PAUSES[tries.min(PAUSES.len() - 1)];
                tries += 1;
                (State::Away(why), Some(Duration::from_secs(pause).min(pulse * 10)))
            }
        };
        // After a click the answer is news, even if it is the same as before.
        if (asks || last.as_ref() != Some(&state)) && !post(state.clone()) {
            return;
        }
        last = Some(state);
        asks = match pause.map_or_else(|| wake.recv().map_err(|_| RecvTimeoutError::Disconnected), |p| wake.recv_timeout(p)) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Several clicks are one.
        while wake.try_recv().is_ok() {}
    }
}

impl App {
    /// Connect to everything that the user wants to stay connected to. This is for the start.
    pub fn keep_servers(&mut self, ctx: &Context) {
        for host in self.settings.steady.clone() {
            self.hold_server(ctx, &host);
        }
    }

    pub fn stays_connected(&self, host: &str) -> bool {
        self.settings.steady.iter().any(|h| h == host)
    }

    pub fn line(&self, host: &str) -> Option<&Line> {
        self.servers.lines.iter().find(|l| l.host == host)
    }

    pub fn line_with(&self, number: u64) -> Option<&Line> {
        self.servers.lines.iter().find(|l| l.number == number)
    }

    /// Whether a folder there can be used right now, as far as anybody knows.
    pub fn is_cut_off(&self, host: &str) -> bool {
        self.line(host).is_some_and(|l| l.state != State::On)
    }

    pub fn stay_connected(&mut self, ctx: &Context, host: &str, on: bool) {
        if on == self.stays_connected(host) {
            return;
        }
        if on {
            self.settings.steady.push(host.to_owned());
            self.hold_server(ctx, host);
        } else {
            self.settings.steady.retain(|h| h != host);
            // Folders that are open there keep their connection until they are closed.
            self.servers.lines.retain(|l| l.host != host);
            self.forget_passwords();
        }
        self.save_settings(ctx);
        self.remember_projects();
    }

    fn hold_server(&mut self, ctx: &Context, host: &str) {
        let stop = Arc::new(AtomicBool::new(false));
        let open = self.all_workspaces().find_map(|w| match &w.machine {
            Machine::Ssh(remote) if remote.target == host => Some(remote.clone()),
            _ => None,
        });
        let remote = match open.map_or_else(|| self.reach(ctx, host).map(Arc::new), Ok) {
            Ok(remote) => remote,
            Err(why) => return self.fail(ctx, explain(host, &why)),
        };
        let number = self.new_id();
        let (wake, woken) = channel();
        self.servers.lines.retain(|l| l.host != host);
        self.servers.lines.push(Line { host: host.to_owned(), state: State::Connecting, remote: remote.clone(), number, missed: false, wake, stop: stop.clone() });
        let post = self.posting(ctx);
        thread::spawn(move || keep(&remote, &stop, &woken, PULSE, |state| post(Event::Server(Happened::Held { number, state }))));
    }

    /// The user wants the connection now, and is there to answer.
    pub fn try_server(&mut self, host: &str) {
        if let Some(line) = self.servers.lines.iter_mut().find(|l| l.host == host) {
            line.state = State::Connecting;
            _ = line.wake.send(());
        }
    }

    pub fn server_held(&mut self, ctx: &Context, number: u64, state: State) {
        // It may be switched off by now.
        let Some(line) = self.servers.lines.iter_mut().find(|l| l.number == number) else { return };
        let before = std::mem::replace(&mut line.state, state.clone());
        let missed = std::mem::replace(&mut line.missed, state != State::On);
        let host = line.host.clone();
        let is_open = self.all_workspaces().any(|w| w.machine.host() == Some(&host));
        // The sheet says it already.
        let watched = matches!(self.dialog, Some(Dialog::Servers | Dialog::Server(_)));
        match state {
            State::On if missed => {
                self.refresh_on(ctx, &host);
                if is_open && !watched {
                    self.tell(ctx, format!("{host} is connected again"));
                }
            }
            State::Away(_) if before == State::On && is_open && !watched => self.tell(ctx, format!("{host} can't be reached. Chevron tries again by itself")),
            State::Needs(_) if !watched => self.fail(ctx, format!("{host} needs you. Choose Connect Servers… to see why.")),
            _ => {}
        }
    }

    /// News about a server that nobody looks after, for tests and pictures.
    #[cfg(any(test, feature = "shot"))]
    pub fn pretend_held(&mut self, ctx: &Context, host: &str, state: State) {
        let Some(number) = self.line(host).map(|l| l.number) else { return };
        self.witness(&Event::Server(Happened::Held { number, state: state.clone() }));
        self.server_held(ctx, number, state);
    }

    // ---- What the sheet shows

    pub fn offer_servers(&mut self) {
        self.read_server_names();
        self.dialog = Some(Dialog::Servers);
    }

    /// Those that are switched on, those that had a folder open before, and those in the user's own SSH settings.
    pub fn known_servers(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for host in self.settings.steady.iter().chain(self.settings.servers.iter().map(|s| &s.host)).chain(&self.servers.names) {
            if !out.contains(host) && (out.len() < MANY || self.stays_connected(host)) {
                out.push(host.clone());
            }
        }
        out
    }

    /// Ask for a folder on a server. One that is new here stays connected, unless the user switches that off.
    pub fn offer_folder_on(&mut self, host: Option<String>) {
        self.read_server_names();
        let stay = host.is_none().then_some(true);
        let host = host.unwrap_or_default();
        self.dialog = Some(Dialog::Server(Door { folder: self.folder_on(&host), host, stay, ..Default::default() }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn a_line_is_looked_after_until_nobody_wants_it() {
        let Some(remote) = crate::ssh::fake("lab") else { return };
        let remote = Arc::new(remote);
        let (wake, woken) = channel();
        let (post, heard) = channel();
        let post = Mutex::new(post);
        let same = remote.clone();
        let thread = thread::spawn(move || keep(&same, &AtomicBool::new(false), &woken, Duration::from_millis(50), |s| post.lock().unwrap().send(s).is_ok()));
        let wait = Duration::from_secs(20);
        assert_eq!(heard.recv_timeout(wait), Ok(State::On));
        assert!(heard.recv_timeout(Duration::from_millis(400)).is_err(), "nothing new is no news");
        remote.end();
        assert!(heard.recv_timeout(Duration::from_millis(1500)).is_err(), "it is back before anybody notices");
        wake.send(()).unwrap();
        assert_eq!(heard.recv_timeout(wait), Ok(State::On), "a click gets an answer");
        drop(wake);
        thread.join().unwrap();
    }

    #[test]
    fn a_server_that_says_no_is_not_asked_again() {
        for (why, last) in [
            ("ana@lab: Permission denied (publickey,password).", true),
            ("Host key verification failed.", true),
            ("@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @", true),
            ("ssh: connect to host lab port 22: Connection timed out", false),
            ("ssh: Could not resolve hostname lab: No such host is known.", false),
            ("The connection was closed.", false),
        ] {
            assert_eq!(is_final(why), last, "{why}");
        }
    }
}
