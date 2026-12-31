//! Lets an agent work in a project on a server: `chevron mcp ssh://<server>/<folder>`.
//!
//! The agent still runs on this computer and starts Chevron as usual. That copy has no connection to the server and
//! could not ask for a password. So it passes every message on to the window that is open, where the project is, and
//! the window answers them as `mcp` always does: with the data rules, and without a way to write to a file.
//!
//! The window listens only on this computer, and only while an agent works for a task there. Where, and the secret
//! that opens it, is in a file that only the user's own account can read. Nobody sees it in a list of programs.

use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::mcp::Server;
use crate::ssh::random_hex;

/// How long whoever knocks may take to say who they are.
const PATIENCE: Duration = Duration::from_secs(5);

/// The way in for the agent of one task. It closes when this is dropped.
pub struct Door {
    port: u16,
    file: PathBuf,
    shut: Arc<AtomicBool>,
    guests: Arc<Mutex<Vec<TcpStream>>>,
}

fn hold<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// The file for the agent with this token. It gets the token from the window, together with its task.
fn file(folder: &Path, token: &str) -> PathBuf {
    folder.join(token.chars().filter(char::is_ascii_alphanumeric).collect::<String>())
}

/// Write something that nobody else on this computer may read. On Windows the folder sees to that.
fn keep(file: &Path, text: &str) -> io::Result<()> {
    let mut open = fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    open.open(file)?.write_all(text.as_bytes())
}

impl Door {
    /// Answer the agent with this token, for as long as it works. `server` makes what answers.
    pub fn open(folder: &Path, token: &str, server: impl Fn() -> Server + Send + Sync + 'static) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let (port, secret, file) = (listener.local_addr()?.port(), random_hex(), file(folder, token));
        fs::create_dir_all(folder)?;
        // One from before a crash is of no use to anybody.
        _ = fs::remove_file(&file);
        keep(&file, &format!("{port} {secret}"))?;
        let door = Self { port, file, shut: Arc::default(), guests: Arc::default() };
        let (shut, guests, server) = (door.shut.clone(), door.guests.clone(), Arc::new(server));
        thread::spawn(move || {
            for line in listener.incoming().flatten() {
                if shut.load(Ordering::Relaxed) {
                    return;
                }
                let (secret, shut, guests, server) = (secret.clone(), shut.clone(), guests.clone(), server.clone());
                thread::spawn(move || attend(line, &secret, &shut, &guests, &*server));
            }
        });
        Ok(door)
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.shut.store(true, Ordering::Relaxed);
        _ = fs::remove_file(&self.file);
        for guest in hold(&self.guests).drain(..) {
            hang_up(&guest);
        }
        // The one that listens only looks up when somebody comes.
        _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

/// End both directions, one after the other. A Mac refuses to do it in one go if the other side has ended one already,
/// and then that side would wait for ever.
fn hang_up(line: &TcpStream) {
    _ = line.shutdown(Shutdown::Write);
    _ = line.shutdown(Shutdown::Read);
}

/// Talk with whoever knows the secret, until they hang up.
fn attend(line: TcpStream, secret: &str, shut: &AtomicBool, guests: &Mutex<Vec<TcpStream>>, server: &dyn Fn() -> Server) -> Option<()> {
    line.set_read_timeout(Some(PATIENCE)).ok()?;
    let mut input = BufReader::new(line.try_clone().ok()?);
    let mut said = String::new();
    (&mut input).take(200).read_line(&mut said).ok()?;
    if said.trim_end() != secret {
        return None;
    }
    line.set_read_timeout(None).ok()?;
    {
        let mut guests = hold(guests);
        if shut.load(Ordering::Relaxed) {
            return None;
        }
        guests.push(line.try_clone().ok()?);
    }
    server().serve(input, BufWriter::new(&line));
    hang_up(&line);
    Some(())
}

/// The window that the agent with this token works for.
fn knock(folder: Option<PathBuf>, token: Option<&str>) -> Result<TcpStream, String> {
    let gone = || "This project is on a server. Only agents that work in Chevron's window can use it, while that window is open.".to_owned();
    let said = fs::read_to_string(file(&folder.ok_or_else(gone)?, token.filter(|t| !t.is_empty()).ok_or_else(gone)?)).map_err(|_| gone())?;
    let (port, secret) = said.split_once(' ').ok_or_else(gone)?;
    let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse().map_err(|_| gone())?)).map_err(|_| gone())?;
    writeln!(line, "{secret}").map_err(|_| gone())?;
    Ok(line)
}

/// Pass on what the agent says, and what the window answers, until one of them hangs up.
pub fn pass_on(folder: Option<PathBuf>, token: Option<&str>, mut input: impl Read + Send + 'static, mut output: impl Write) -> Result<(), String> {
    let line = knock(folder, token)?;
    let mut there = line.try_clone().map_err(|e| e.to_string())?;
    thread::spawn(move || {
        _ = io::copy(&mut input, &mut there);
        // The window hears that nothing more comes, and still sends what it has.
        _ = there.shutdown(Shutdown::Write);
    });
    let mut line = BufReader::new(line);
    loop {
        let more = line.fill_buf().map_err(|e| e.to_string())?;
        if more.is_empty() {
            return Ok(());
        }
        let n = more.len();
        // Without anybody listening there is nothing left to do.
        if output.write_all(more).and_then(|()| output.flush()).is_err() {
            return Ok(());
        }
        line.consume(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;
    use crate::mail::Mailbox;
    use crate::settings::Settings;
    use dataflow::Flow;
    use serde_json::{Value, json};

    fn door(dir: &TempDir, token: &str) -> Door {
        let (root, mailbox, by) = (dir.0.to_string_lossy().into_owned(), Mailbox { folder: dir.0.join("Agents") }, token.to_owned());
        fs::write(dir.0.join("load.R"), "flu <- 1\n").unwrap();
        Door::open(&dir.0.join("Window"), token, move || Server::new(Ok((root.clone().into(), mailbox.clone())), Flow::default(), Settings::default).for_task(Some(by.clone()))).unwrap()
    }

    fn ask(dir: &TempDir, token: Option<&str>) -> Result<Vec<Value>, String> {
        let asks = [
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "claude-code" } } }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "read_file", "arguments": { "path": "load.R" } } }),
        ];
        let input: String = asks.iter().map(|a| format!("{a}\n")).collect();
        let mut out = Vec::new();
        pass_on(Some(dir.0.join("Window")), token, io::Cursor::new(input), &mut out)?;
        Ok(String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect())
    }

    #[test]
    fn an_agent_reaches_the_window_only_with_its_token() {
        let dir = TempDir::new();
        let open = door(&dir, "a1b2");
        let said = ask(&dir, Some("a1b2")).unwrap();
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[1]["result"]["content"][0]["text"].as_str().unwrap().contains("flu <- 1"), "{said:?}");
        for token in [None, Some(""), Some("other"), Some("../Agents/x")] {
            assert!(ask(&dir, token).unwrap_err().contains("Only agents that work in Chevron's window"), "{token:?}");
        }
        drop(open);
        assert!(ask(&dir, Some("a1b2")).is_err(), "it is closed");
        assert_eq!(fs::read_dir(dir.0.join("Window")).unwrap().count(), 0, "nothing stays behind");
    }

    #[test]
    fn whoever_does_not_know_the_secret_hears_nothing() {
        let dir = TempDir::new();
        let door = door(&dir, "a1b2");
        let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, door.port)).unwrap();
        line.write_all(b"guess\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n").unwrap();
        let mut said = String::new();
        _ = line.read_to_string(&mut said);
        assert_eq!(said, "");
    }

    #[test]
    fn closing_the_door_ends_what_goes_on() {
        let dir = TempDir::new();
        let open = door(&dir, "a1b2");
        let mut line = knock(Some(dir.0.join("Window")), Some("a1b2")).unwrap();
        writeln!(line, "{}", json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).unwrap();
        let mut reader = BufReader::new(line.try_clone().unwrap());
        let mut said = String::new();
        reader.read_line(&mut said).unwrap();
        assert!(said.contains("result"), "{said}");
        drop(open);
        said.clear();
        assert_eq!(reader.read_line(&mut said).unwrap_or(0), 0);
    }
}
