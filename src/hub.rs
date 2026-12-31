//! GitHub over SSH: servers with repositories that know the key of this computer, so that Git never has to sign in.
//!
//! Chevron only ever reads the public half of a key. The private one is for `ssh` alone.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::Context;
use serde::{Deserialize, Serialize};

use crate::app::{App, Dialog, Event};
use crate::git::{Git, Repository};
use crate::machine::hidden;
use crate::repo::GITHUB;
use crate::ssh::{self, Askpass, FOR_GIT};

/// Somebody may have to look for a passphrase.
const PATIENCE: Duration = Duration::from_secs(300);
/// No public key is longer than this.
const LONGEST: u64 = 16 * 1024;

/// A server with repositories, and who signs in there.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Hub {
    pub host: String,
    /// The name for SSH. It is the same for everybody, because the key says who somebody is.
    pub user: String,
    /// The account that the key belongs to.
    pub account: String,
}

impl Hub {
    /// Read what people type: a name, an address from the browser, or one for SSH.
    pub fn read(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let text = ["https://", "http://", "ssh://"].iter().find_map(|p| text.strip_prefix(p)).unwrap_or(text);
        let text = text.split(['/', ':']).next().unwrap_or_default();
        let host = text.rsplit_once('@').map_or(text, |(_, host)| host).to_lowercase();
        // A dash at the start would be read as an option.
        let is_name = host.contains('.') && !host.starts_with(['-', '.']) && !host.ends_with('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
        if !is_name {
            return Err("Enter the server the way it stands in the browser, such as github.com or github.example.org.".into());
        }
        // A company's own part of ghe.com goes by its name there, and everybody else by "git".
        let user = host.strip_suffix(".ghe.com").filter(|name| !name.contains('.')).unwrap_or("git").to_owned();
        Ok(Self { host, user, account: String::new() })
    }

    /// The page on which people add their key.
    pub fn page_for_keys(&self) -> String {
        format!("https://{}/settings/keys", self.host)
    }

    /// Whether a repository is on this server. The port of a web address says nothing about SSH.
    pub fn has(&self, repository: &Repository) -> bool {
        repository.host.split(':').next() == Some(&self.host)
    }
}

/// The same repository by way of SSH, if its server is connected like that.
pub fn over_ssh(hubs: &[Hub], repository: &Repository) -> Option<Repository> {
    let hub = hubs.iter().find(|h| h.has(repository))?;
    let is_web = repository.address.starts_with("https://");
    is_web.then(|| Repository { address: format!("ssh://{}@{}/{}.git", hub.user, hub.host, repository.path), ..repository.clone() })
}

/// The public half of a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    pub kind: &'static str,
    /// What GitHub wants to have.
    pub line: String,
}

/// The keys of this account, the most modern kind first.
pub fn keys_in(folder: &Path) -> Vec<Key> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let mut keys: Vec<Key> = files.filter(|p| p.extension().is_some_and(|e| e == "pub")).filter_map(|p| read_key(&p)).collect();
    keys.sort_by_key(|k| (["Ed25519", "ECDSA", "RSA"].iter().position(|n| *n == k.kind), k.name.clone()));
    keys
}

fn read_key(path: &Path) -> Option<Key> {
    // A public half alone opens nothing.
    if !path.with_extension("").is_file() || fs::metadata(path).ok()?.len() > LONGEST {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let line = text.lines().next()?.trim();
    let kind = match line.split(' ').next()? {
        "ssh-ed25519" | "sk-ssh-ed25519@openssh.com" => "Ed25519",
        "ssh-rsa" => "RSA",
        kind if kind.starts_with("ecdsa-") || kind.starts_with("sk-ecdsa-") => "ECDSA",
        _ => return None,
    };
    Some(Key { name: path.file_stem()?.to_string_lossy().into_owned(), kind, line: line.to_owned() })
}

/// The account in "Hi ana! You've successfully authenticated, but GitHub does not provide shell access."
fn greeted(said: &str) -> Option<String> {
    let line = said.lines().find(|l| l.contains("successfully authenticated"))?;
    Some(line.trim().strip_prefix("Hi ")?.split('!').next()?.to_owned())
}

/// Run a program that may ask something in Chevron's window, and return everything that it says.
fn listen_to(command: &mut Command, stop: &AtomicBool) -> Result<String, String> {
    let mut child = hidden(command).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("It could not be started: {e}"))?;
    let (out, says) = (child.stdout.take(), child.stderr.take());
    let read = |from: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            _ = from.map(|f| f.take(64 * 1024).read_to_end(&mut text));
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let readers = [read(out.map(|o| Box::new(o) as _)), read(says.map(|s| Box::new(s) as _))];
    let since = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if stop.load(Ordering::Relaxed) || since.elapsed() > PATIENCE => {
                _ = child.kill();
                _ = child.wait();
                return Err(if stop.load(Ordering::Relaxed) { "Stopped" } else { "The server did not respond." }.into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(readers.map(|r| r.join().unwrap_or_default()).join("\n"))
}

/// Ask the server whose key this is. GitHub answers with a greeting, and closes the door again.
fn knock(program: &str, ask: Option<&Askpass>, hub: &Hub, stop: &AtomicBool) -> Result<String, String> {
    let mut command = Command::new(program);
    command.args(["-T", "-o", "ConnectTimeout=15", "-o", "ClearAllForwardings=yes"]);
    match ask {
        Some(ask) => _ = command.envs(ask.lend(Some(FOR_GIT), &hub.host)),
        None => _ = command.args(["-o", "BatchMode=yes"]),
    }
    let said = listen_to(command.args(["--", &format!("{}@{}", hub.user, hub.host)]), stop)?;
    greeted(&said).ok_or(said)
}

/// Why it did not work, with the words of `ssh` after that.
fn explain(host: &str, said: &str) -> String {
    if said.to_lowercase().contains("permission denied") {
        return format!("{host} does not know the key of this computer yet. Add it there, and try again.\n\n{}", said.trim());
    }
    let has_words = ["resolve", "refused", "timed out", "unreachable", "verification failed", "has changed", "route"].iter().any(|w| said.to_lowercase().contains(w));
    if has_words { crate::server::explain(host, said) } else { format!("{host} did not answer the way GitHub does, or your network does not let SSH through.\n\n{}", said.trim()).trim().to_owned() }
}

/// What the sheet is about.
#[derive(Clone, Default)]
pub struct Joining {
    pub host: String,
    /// The user wants one more, beside those that are connected.
    pub adding: bool,
    pub keys: Vec<Key>,
    pub busy: bool,
    pub trouble: Option<String>,
}

pub enum Happened {
    Greeted { ticket: u64, hub: Hub, result: Result<String, String> },
    KeyMade(Result<(), String>),
}

/// What is going on for the sheet. It goes on for as long as the sheet is open.
#[derive(Default)]
pub struct Hubs {
    ticket: u64,
    stop: Arc<AtomicBool>,
    /// Takes the place of a real server.
    #[cfg(any(test, feature = "shot"))]
    pub pretend: Option<fn(&Hub) -> Result<String, String>>,
}

impl Hubs {
    /// Whether the sheet that asked this is still there.
    pub fn waits_for(&self, ticket: u64) -> bool {
        self.ticket == ticket
    }
}

impl App {
    fn folder_for_keys(&self) -> Option<PathBuf> {
        self.servers.config.as_ref()?.parent().map(Path::to_owned)
    }

    pub fn keys_here(&self) -> Vec<Key> {
        self.folder_for_keys().map(|f| keys_in(&f)).unwrap_or_default()
    }

    pub fn offer_github(&mut self) {
        let usual = self.usual_host();
        let is_known = self.settings.hubs.iter().any(|h| h.host == usual);
        self.dialog = Some(Dialog::Github(Joining { host: if is_known { GITHUB.into() } else { usual }, keys: self.keys_here(), ..Default::default() }));
    }

    /// Find out whether a server knows the key of this computer. If it does, Git goes there over SSH from now on.
    pub fn join_github(&mut self, ctx: &Context, mut joining: Joining) {
        self.leave_github();
        let hub = match Hub::read(&joining.host) {
            Ok(hub) => hub,
            Err(why) => {
                joining.trouble = Some(why);
                self.dialog = Some(Dialog::Github(joining));
                return;
            }
        };
        (joining.busy, joining.trouble) = (true, None);
        self.dialog = Some(Dialog::Github(joining));
        let (ticket, stop) = (self.hubs.ticket, self.hubs.stop.clone());
        #[cfg(any(test, feature = "shot"))]
        if let Some(pretend) = self.hubs.pretend {
            return self.job(ctx, move || Event::Hub(Happened::Greeted { ticket, result: pretend(&hub), hub }));
        }
        let ask = if cfg!(test) { Err("Tests do not connect to servers.".into()) } else { self.may_ask(ctx) };
        self.job(ctx, move || {
            let result = ask.and_then(|ask| knock(&ssh::program().ok_or(ssh::MISSING)?, Some(&ask), &hub, &stop));
            Event::Hub(Happened::Greeted { ticket, hub, result })
        });
    }

    /// The sheet was closed, or something else is asked now.
    pub fn leave_github(&mut self) {
        self.hubs.ticket += 1;
        std::mem::take(&mut self.hubs.stop).store(true, Ordering::Relaxed);
    }

    /// Let Git sign in by itself again. Projects that were copied over SSH go on like that, because their address says so.
    pub fn part_from(&mut self, ctx: &Context, host: &str) {
        self.settings.hubs.retain(|h| h.host != host);
        self.save_settings(ctx);
        self.offer_github();
    }

    /// `ssh-keygen` asks for a passphrase in this window, and never replaces a key.
    pub fn make_key(&mut self, ctx: &Context, mut joining: Joining) {
        self.leave_github();
        let Some(folder) = self.folder_for_keys() else { return };
        (joining.busy, joining.trouble) = (true, None);
        self.dialog = Some(Dialog::Github(joining));
        let ask = if cfg!(test) { Err("Tests do not make keys.".into()) } else { self.may_ask(ctx) };
        let stop = self.hubs.stop.clone();
        self.job(ctx, move || Event::Hub(Happened::KeyMade(ask.and_then(|ask| new_key(&folder, &ask.lend(Some(FOR_GIT), "new-key"), &stop)))));
    }

    pub fn hub_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Greeted { ticket, .. } if !self.hubs.waits_for(ticket) => {}
            Happened::Greeted { mut hub, result, .. } => match result {
                Ok(account) => {
                    hub.account = account;
                    let host = hub.host.clone();
                    self.settings.hubs.retain(|h| h.host != host);
                    self.settings.hubs.push(hub);
                    // Short addresses such as team/project are there from now on.
                    self.settings.github = Some(host);
                    self.save_settings(ctx);
                    if matches!(self.dialog, Some(Dialog::Github(_))) {
                        self.offer_github();
                    }
                }
                Err(said) => {
                    if let Some(Dialog::Github(joining)) = &mut self.dialog {
                        (joining.busy, joining.trouble) = (false, Some(explain(&hub.host, &said)));
                    }
                }
            },
            Happened::KeyMade(result) => {
                let keys = self.keys_here();
                if let Some(Dialog::Github(joining)) = &mut self.dialog {
                    (joining.busy, joining.keys, joining.trouble) = (false, keys, result.err());
                }
            }
        }
    }

    /// Git with everything that it needs on its way to a server with repositories.
    pub fn on_its_way(&mut self, ctx: &Context, mut git: Git) -> Git {
        git.hubs.clone_from(&self.settings.hubs);
        // Tests bring a pretend `ssh` of their own.
        if !cfg!(test) {
            git.ssh = ssh::program().map(|program| (program, self.may_ask(ctx).ok()));
        }
        git
    }
}

/// Make a key with the name that `ssh` looks for by itself.
fn new_key(folder: &Path, lent: &[(&'static str, String)], stop: &AtomicBool) -> Result<(), String> {
    let path = folder.join("id_ed25519");
    if path.exists() {
        return Err(format!("There is a key at {} already.", path.display()));
    }
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let program = PathBuf::from(ssh::program().ok_or(ssh::MISSING)?).with_file_name(if cfg!(windows) { "ssh-keygen.exe" } else { "ssh-keygen" });
    let said = listen_to(Command::new(program).args(["-q", "-t", "ed25519", "-f"]).arg(&path).envs(lent.iter().map(|(n, v)| (n, v))), stop);
    if stop.load(Ordering::Relaxed) {
        // Without an answer, `ssh-keygen` makes a key that nothing protects. Nobody wanted that, and nobody has used it yet.
        for made in [path.with_extension("pub"), path] {
            _ = fs::remove_file(made);
        }
        return Err("No key was made.".into());
    }
    let said = said?;
    if path.is_file() { Ok(()) } else { Err(format!("No key was made.\n\n{}", said.trim()).trim().to_owned()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    #[test]
    fn servers_are_read_the_way_people_write_them() {
        for text in ["code.example.org", " https://Code.Example.org/ ", "https://code.example.org:8443/team/flu", "git@code.example.org:team/flu.git", "ssh://git@code.example.org/team/flu.git"] {
            let hub = Hub::read(text).unwrap();
            assert_eq!((hub.host.as_str(), hub.user.as_str()), ("code.example.org", "git"), "{text}");
        }
        assert_eq!(Hub::read("https://octocorp.ghe.com").unwrap().user, "octocorp", "a company's part of ghe.com has a name of its own");
        for wrong in ["", "code", "-oProxyCommand=calc.exe", "a b.org", ".org", "code.example.org.", "x@-a.org", "git@"] {
            assert!(Hub::read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn repositories_go_over_ssh_once_their_server_is_connected() {
        let hubs = [Hub::read("code.example.org").unwrap(), Hub::read("octocorp.ghe.com").unwrap()];
        let way = |text: &str| over_ssh(&hubs, &Repository::parse(text, "code.example.org").unwrap()).map(|r| r.address);
        assert_eq!(way("https://code.example.org/team/flu").as_deref(), Some("ssh://git@code.example.org/team/flu.git"));
        assert_eq!(way("team/flu").as_deref(), Some("ssh://git@code.example.org/team/flu.git"));
        assert_eq!(way("https://code.example.org:8443/team/flu").as_deref(), Some("ssh://git@code.example.org/team/flu.git"));
        assert_eq!(way("https://octocorp.ghe.com/team/flu").as_deref(), Some("ssh://octocorp@octocorp.ghe.com/team/flu.git"));
        assert_eq!(way("https://github.com/team/flu"), None);
        assert_eq!(way("git@code.example.org:team/flu.git"), None, "it goes there already");
    }

    #[test]
    fn only_the_public_half_of_a_key_is_read() {
        let dir = TempDir::new();
        let write = |name: &str, text: &str| fs::write(dir.0.join(name), text).unwrap();
        for (name, line) in [("id_rsa", "ssh-rsa AAAA ana"), ("id_ed25519", "ssh-ed25519 BBBB ana"), ("odd", "hello")] {
            write(name, "PRIVATE");
            write(&format!("{name}.pub"), &format!("{line}\n"));
        }
        write("alone.pub", "ssh-ed25519 CCCC nobody\n");
        write("known_hosts", "x\n");
        let keys = keys_in(&dir.0);
        assert_eq!(keys.iter().map(|k| (k.name.as_str(), k.kind)).collect::<Vec<_>>(), [("id_ed25519", "Ed25519"), ("id_rsa", "RSA")]);
        assert!(keys.iter().all(|k| !k.line.contains("PRIVATE") && k.line.ends_with("ana")));
        assert_eq!(keys_in(&dir.0.join("nowhere")), []);
    }

    /// The real programs, with a server that cannot exist and a key that is thrown away. Nothing connects anywhere.
    #[test]
    #[ignore = "starts the installed Git, ssh and ssh-keygen, and Chevron from the last cargo build"]
    fn with_the_installed_ssh_and_git() {
        let dir = TempDir::new();
        let hub = Hub::read("nowhere.invalid").unwrap();
        let program = ssh::program().unwrap();
        let go_on = AtomicBool::new(false);
        let said = knock(&program, None, &hub, &go_on).unwrap_err();
        assert!(explain(&hub.host, &said).starts_with("There is no server called nowhere.invalid"), "{said}");
        let mut git = Git::find().unwrap();
        git.ssh = Some((program, None));
        let from = over_ssh(std::slice::from_ref(&hub), &Repository::parse("nowhere.invalid/team/flu", "").unwrap()).unwrap();
        let said = git.clone(&from.address, &dir.0.join("flu"), &Default::default()).unwrap_err();
        assert!(said.starts_with("The server cannot be reached"), "{said}");

        let name = if cfg!(windows) { "chevron.exe" } else { "chevron" };
        let chevron = std::env::current_exe().unwrap().ancestors().map(|f| f.join(name)).find(|p| p.is_file()).expect("run cargo build first");
        let mut app = App::new(Default::default());
        let ctx = Context::default();
        let ask = app.may_ask(&ctx).unwrap();
        for answer in [None, Some(String::new())] {
            let mut lent = ask.lend(Some(FOR_GIT), "new-key");
            lent[0].1 = chevron.to_string_lossy().into_owned();
            let folder = dir.0.join(format!("new {}", answer.is_some())).join(".ssh");
            app.dialog = Some(Dialog::Github(Joining::default()));
            let (same, stop) = (folder.clone(), app.hubs.stop.clone());
            let made = std::thread::spawn(move || new_key(&same, &lent, &stop));
            let since = Instant::now();
            let mut asked = Vec::new();
            while !made.is_finished() && since.elapsed() < Duration::from_secs(60) {
                app.poll(&ctx);
                if let Some(question) = app.servers.questions.first() {
                    assert!(question.is_for_new_key() && !question.lasts(), "{}", question.text);
                    asked.push(question.text.clone());
                    app.answer_ssh(answer.clone());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let made = made.join().unwrap();
            if answer.is_none() {
                assert!(asked.len() == 1 && made.is_err() && fs::read_dir(&folder).unwrap().next().is_none(), "{asked:?} {made:?}");
                continue;
            }
            assert!(asked.len() == 2 && made.is_ok(), "{asked:?} {made:?}");
            assert_eq!(keys_in(&folder).iter().map(|k| (k.name.as_str(), k.kind)).collect::<Vec<_>>(), [("id_ed25519", "Ed25519")]);
            assert!(new_key(&folder, &[], &go_on).unwrap_err().contains("already"), "a key is never replaced");
        }
    }

    #[test]
    fn a_greeting_says_whose_key_it_is() {
        assert_eq!(greeted("Welcome.\nHi ana-reyes! You've successfully authenticated, but GitHub does not provide shell access.\n").as_deref(), Some("ana-reyes"));
        assert_eq!(greeted("Hi ana! How are you?"), None);
        for (said, part) in [
            ("git@code.example.org: Permission denied (publickey).", "does not know the key of this computer yet"),
            ("ssh: Could not resolve hostname code.example.org: No such host is known.", "There is no server called"),
            ("Host key verification failed.", "you did not say that you trust it"),
            ("kex_exchange_identification: Connection closed by remote host", "does not let SSH through"),
            ("", "did not answer the way GitHub does"),
        ] {
            assert!(explain("code.example.org", said).contains(part), "{said}: {}", explain("code.example.org", said));
        }
    }
}
