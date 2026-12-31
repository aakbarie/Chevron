//! Talks to a web server, and keeps the keys for it.
//!
//! On Windows both are the system's own: WinHTTP knows the proxy and the certificates of the organisation,
//! and the Credential Manager keeps keys encrypted. Elsewhere, `curl` does the talking. A Mac keeps the keys in
//! its keychain, and on Linux they are only in memory.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::Arc;
use std::time::Duration;

/// What the server answered.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Address {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Address {
    /// Takes apart something like `https://host:3939/path`.
    pub fn new(url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        let secure = match scheme.to_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => return None,
        };
        let at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (place, path) = rest.split_at(at);
        // A name before the host could make one server look like another.
        if place.is_empty() || place.contains('@') || place.contains(char::is_whitespace) {
            return None;
        }
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) if !port.contains(']') => (host, port.parse().ok()?),
            _ => (place, if secure { 443 } else { 80 }),
        };
        Some(Self { secure, host: host.to_owned(), port, path: if path.starts_with('/') { path.to_owned() } else { format!("/{path}") } })
    }

    /// Whether this is a server on this computer.
    pub fn is_here(&self) -> bool {
        matches!(self.host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
    }
}

/// Ask a server and wait for the answer. Never goes on to another address by itself, so a key stays where it belongs.
pub fn send(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8], seconds: u32) -> Result<Reply, String> {
    system::send(method, &checked(url, headers)?, headers, body, seconds)
}

fn checked(url: &str, headers: &[(&str, &str)]) -> Result<Address, String> {
    if headers.iter().any(|(_, value)| value.contains(['\r', '\n'])) {
        return Err("the key contains a line break".into());
    }
    Address::new(url).ok_or_else(|| "this is not a web address".into())
}

/// What arrives of an answer, in this order.
enum Part {
    /// The status, and after how many seconds the server wants to be asked again.
    Head { status: u16, later: Option<u64> },
    More(Vec<u8>),
}

/// After how many seconds the server wants to be asked again, from the text of its headers.
fn seconds_to_wait(headers: &str) -> Option<u64> {
    headers.lines().find_map(|l| l.to_lowercase().strip_prefix("retry-after:")?.trim().parse().ok())
}

/// An answer that is read while the server still writes it. Letting go of it ends the connection.
pub struct Stream {
    pub status: u16,
    pub later: Option<u64>,
    parts: Receiver<Result<Part, String>>,
    stop: Arc<AtomicBool>,
    /// What does the talking, so that it ends together with this.
    _line: system::Line,
}

#[derive(Debug, PartialEq)]
pub enum Cut {
    /// The user does not want the rest.
    Stopped,
    Broken(String),
}

/// Ask a server, and read the answer bit by bit. Gives up when nothing arrives for this many seconds, or once `stop` is set.
pub fn stream(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8], silence: u32, stop: &Arc<AtomicBool>) -> Result<Stream, Cut> {
    let address = checked(url, headers).map_err(Cut::Broken)?;
    let (tell, parts) = channel();
    let line = system::listen(method, &address, headers, body, silence, tell).map_err(Cut::Broken)?;
    let mut stream = Stream { status: 0, later: None, parts, stop: stop.clone(), _line: line };
    match stream.part()? {
        Some(Part::Head { status, later }) => (stream.status, stream.later) = (status, later),
        _ => return Err(Cut::Broken("the server ended the connection".into())),
    }
    Ok(stream)
}

impl Stream {
    fn part(&self) -> Result<Option<Part>, Cut> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(Cut::Stopped);
            }
            match self.parts.recv_timeout(Duration::from_millis(100)) {
                Ok(part) => return part.map(Some).map_err(Cut::Broken),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
            }
        }
    }

    /// The next bit. `None` at the end.
    pub fn more(&mut self) -> Result<Option<Vec<u8>>, Cut> {
        Ok(self.part()?.and_then(|p| if let Part::More(bytes) = p { Some(bytes) } else { None }))
    }

    /// All that is left, for an answer that is short.
    pub fn rest(&mut self) -> Result<Vec<u8>, Cut> {
        let mut out = Vec::new();
        while let Some(bytes) = self.more()? {
            out.extend(bytes);
            if out.len() > 1024 * 1024 {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::mpsc::Sender;

    use super::{Address, Part, Reply, seconds_to_wait};

    #[link(name = "winhttp", kind = "raw-dylib")]
    unsafe extern "system" {
        fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
        fn WinHttpConnect(session: *mut c_void, server: *const u16, port: u16, reserved: u32) -> *mut c_void;
        fn WinHttpOpenRequest(connection: *mut c_void, verb: *const u16, path: *const u16, version: *const u16, referrer: *const u16, types: *const *const u16, flags: u32) -> *mut c_void;
        fn WinHttpSetOption(handle: *mut c_void, option: u32, value: *const c_void, length: u32) -> i32;
        fn WinHttpSetTimeouts(handle: *mut c_void, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
        fn WinHttpSendRequest(request: *mut c_void, headers: *const u16, headers_length: u32, body: *const c_void, body_length: u32, total: u32, context: usize) -> i32;
        fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(request: *mut c_void, level: u32, name: *const u16, buffer: *mut c_void, length: *mut u32, index: *mut u32) -> i32;
        fn WinHttpQueryDataAvailable(request: *mut c_void, available: *mut u32) -> i32;
        fn WinHttpReadData(request: *mut c_void, buffer: *mut c_void, length: u32, read: *mut u32) -> i32;
        fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
    }

    /// Closes itself.
    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle is ours and is closed only here.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn problem() -> String {
        let error = std::io::Error::last_os_error();
        match error.raw_os_error().unwrap_or_default() {
            12002 => "the server took too long to answer".into(),
            12007 => "there is no server with this name".into(),
            12029 => "the server does not answer".into(),
            12030 | 12152 => "the server ended the connection".into(),
            12044 | 12185 => "the server asks for a certificate from this computer".into(),
            12175 => "the server's certificate is not trusted on this computer".into(),
            12180 => "the proxy settings could not be found".into(),
            code => format!("the connection failed (WinHTTP {code})"),
        }
    }

    fn open(handle: *mut c_void) -> Result<Handle, String> {
        if handle.is_null() { Err(problem()) } else { Ok(Handle(handle)) }
    }

    fn done(result: i32) -> Result<(), String> {
        if result == 0 { Err(problem()) } else { Ok(()) }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn send(method: &str, address: &Address, headers: &[(&str, &str)], body: &[u8], seconds: u32) -> Result<Reply, String> {
        let mut reply = Reply { status: 0, body: Vec::new() };
        ask(method, address, headers, body, seconds, &mut |part| match part {
            Part::Head { status, .. } => {
                reply.status = status;
                true
            }
            Part::More(bytes) => {
                reply.body.extend(bytes);
                reply.body.len() <= 32 * 1024 * 1024
            }
        })?;
        if reply.body.len() > 32 * 1024 * 1024 { Err("the answer is too long".into()) } else { Ok(reply) }
    }

    /// There is no program to end. The thread notices when the next bit arrives, or when none does for too long.
    pub struct Line;

    pub fn listen(method: &str, address: &Address, headers: &[(&str, &str)], body: &[u8], silence: u32, tell: Sender<Result<Part, String>>) -> Result<Line, String> {
        let (method, address, body) = (method.to_owned(), address.clone(), body.to_owned());
        let headers: Vec<(String, String)> = headers.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        std::thread::spawn(move || {
            let headers: Vec<(&str, &str)> = headers.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
            if let Err(why) = ask(&method, &address, &headers, &body, silence, &mut |part| tell.send(Ok(part)).is_ok()) {
                _ = tell.send(Err(why));
            }
        });
        Ok(Line)
    }

    /// Give each part of the answer to `take` as soon as it is there, until that wants no more.
    fn ask(method: &str, address: &Address, headers: &[(&str, &str)], body: &[u8], seconds: u32, take: &mut dyn FnMut(Part) -> bool) -> Result<(), String> {
        const NO_PROXY: u32 = 1;
        const AUTOMATIC_PROXY: u32 = 4;
        const SECURE: u32 = 0x0080_0000;
        const REDIRECTS: u32 = 88;
        const LOG_ON: u32 = 77;
        const AS_NUMBER: u32 = 0x2000_0000;
        const STATUS: u32 = 19;
        const ALL_HEADERS: u32 = 22;
        let length = u32::try_from(body.len()).map_err(|_| "it is too large")?;
        let headers = wide(&headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect::<String>());
        let milliseconds = seconds as i32 * 1000;
        // SAFETY: every text ends with a zero, every buffer is as long as stated, and all of them outlive the
        // calls that use them. The handles close in the opposite order, as WinHTTP asks for.
        unsafe {
            let access = if address.is_here() { NO_PROXY } else { AUTOMATIC_PROXY };
            let session = open(WinHttpOpen(wide("Chevron").as_ptr(), access, null(), null(), 0))?;
            done(WinHttpSetTimeouts(session.0, 15_000, 15_000, milliseconds, milliseconds))?;
            let connection = open(WinHttpConnect(session.0, wide(&address.host).as_ptr(), address.port, 0))?;
            let flags = if address.secure { SECURE } else { 0 };
            let request = open(WinHttpOpenRequest(connection.0, wide(method).as_ptr(), wide(&address.path).as_ptr(), null(), null(), null(), flags))?;
            // Never follow the server elsewhere, and never offer the password of the Windows account.
            for (option, value) in [(REDIRECTS, 0u32), (LOG_ON, 2u32)] {
                done(WinHttpSetOption(request.0, option, (&raw const value).cast(), 4))?;
            }
            done(WinHttpSendRequest(request.0, headers.as_ptr(), headers.len() as u32 - 1, body.as_ptr().cast(), length, length, 0))?;
            done(WinHttpReceiveResponse(request.0, null_mut()))?;
            let (mut status, mut size) = (0u32, 4u32);
            done(WinHttpQueryHeaders(request.0, STATUS | AS_NUMBER, null(), (&raw mut status).cast(), &mut size, null_mut()))?;
            // The seconds to wait come from the text, because Windows does not give them out as a number.
            // The first call only says how many bytes there are.
            let mut size = 0u32;
            WinHttpQueryHeaders(request.0, ALL_HEADERS, null(), null_mut(), &mut size, null_mut());
            let mut text = vec![0u16; size as usize / 2];
            let there = done(WinHttpQueryHeaders(request.0, ALL_HEADERS, null(), text.as_mut_ptr().cast(), &mut size, null_mut()));
            let later = there.ok().and_then(|()| seconds_to_wait(&String::from_utf16_lossy(&text)));
            if !take(Part::Head { status: status as u16, later }) {
                return Ok(());
            }
            loop {
                // Reading alone would wait until the buffer is full, and an answer may come word by word.
                let mut there = 0u32;
                done(WinHttpQueryDataAvailable(request.0, &mut there))?;
                if there == 0 {
                    return Ok(());
                }
                let mut part = vec![0u8; there.min(64 * 1024) as usize];
                let mut read = 0u32;
                done(WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut read))?;
                part.truncate(read as usize);
                if read == 0 || !take(Part::More(part)) {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod system {
    use std::io::{Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex, PoisonError};

    use super::{Address, Part, Reply, seconds_to_wait};

    /// What to send, in a file that no other user may look into. It goes away together with this.
    struct Upload(PathBuf);

    impl Upload {
        fn new(body: &[u8]) -> Result<Self, String> {
            let mut name = [0u8; 16];
            getrandom::fill(&mut name).map_err(|e| e.to_string())?;
            let file = std::env::temp_dir().join(format!("chevron upload {:x}", u128::from_le_bytes(name)));
            let mut open = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).map_err(|e| e.to_string())?;
            let upload = Self(file);
            open.write_all(body).map_err(|e| e.to_string())?;
            Ok(upload)
        }
    }

    impl Drop for Upload {
        fn drop(&mut self) {
            _ = std::fs::remove_file(&self.0);
        }
    }

    /// The headers go through the input, and the body through a file. Both may hold keys, and everybody on this
    /// computer can see how a program was started.
    fn curl(method: &str, address: &Address, headers: &[(&str, &str)], body: &[u8]) -> Result<(Command, String, Upload), String> {
        let url = format!("{}://{}:{}{}", if address.secure { "https" } else { "http" }, address.host, address.port, address.path);
        let upload = Upload::new(body)?;
        let mut curl = Command::new("curl");
        curl.args(["--silent", "--show-error", "--connect-timeout", "15", "--request", method, "--header", "@-"]);
        if !body.is_empty() {
            curl.arg("--data-binary").arg(format!("@{}", upload.0.display()));
        }
        curl.args(["--url", &url]);
        Ok((curl, headers.iter().map(|(name, value)| format!("{name}: {value}\n")).collect(), upload))
    }

    pub fn send(method: &str, address: &Address, headers: &[(&str, &str)], body: &[u8], seconds: u32) -> Result<Reply, String> {
        let (mut curl, lines, _upload) = curl(method, address, headers, body)?;
        curl.args(["--max-time", &seconds.to_string(), "--write-out", "\n%{http_code}"]);
        let mut body = crate::machine::run_local(&mut curl, lines.as_bytes())?;
        let at = body.iter().rposition(|b| *b == b'\n').ok_or("curl gave no answer")?;
        let status = std::str::from_utf8(&body[at + 1..]).ok().and_then(|s| s.parse().ok()).ok_or("curl gave no answer")?;
        body.truncate(at);
        Ok(Reply { status, body })
    }

    /// The program that reads the answer. It ends when nobody wants the rest.
    pub struct Line(Arc<Mutex<Option<Child>>>);

    impl Drop for Line {
        fn drop(&mut self) {
            // Its thread waits for the end, so that nothing of it stays behind.
            if let Some(child) = self.0.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
                _ = child.kill();
            }
        }
    }

    pub fn listen(method: &str, address: &Address, headers: &[(&str, &str)], body: &[u8], silence: u32, tell: Sender<Result<Part, String>>) -> Result<Line, String> {
        let (mut curl, lines, upload) = curl(method, address, headers, body)?;
        // The status comes before the answer this way. What a proxy says before that is left out.
        curl.args(["--no-buffer", "--include", "--suppress-connect-headers", "--speed-limit", "1", "--speed-time", &silence.to_string()]);
        let mut child = curl.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("Could not start curl: {e}"))?;
        let (input, output, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let child = Arc::new(Mutex::new(Some(child)));
        let line = Line(child.clone());
        std::thread::spawn(move || {
            // All of these are short, so none of the pipes can fill up.
            _ = input.map(|mut i| i.write_all(lines.as_bytes()));
            let mut wanted = true;
            let headed = output.is_some_and(|o| {
                read(o, &mut |part| {
                    wanted = tell.send(Ok(part)).is_ok();
                    wanted
                })
            });
            let hold = || child.lock().unwrap_or_else(PoisonError::into_inner);
            if !wanted {
                _ = hold().as_mut().map(Child::kill);
            }
            let mut said = String::new();
            _ = errors.map(|e| e.take(4_000).read_to_string(&mut said));
            let ended = hold().take().map(|mut c| c.wait());
            drop(upload);
            if !headed || !matches!(ended, Some(Ok(status)) if status.success()) {
                let said = said.trim();
                _ = tell.send(Err(if said.is_empty() { "the server ended the connection".into() } else { said.to_owned() }));
            }
        });
        Ok(line)
    }

    /// Take the headers apart, and pass on what follows them as it comes. Says whether it got as far as that.
    fn read(mut output: impl Read, take: &mut dyn FnMut(Part) -> bool) -> bool {
        let mut part = vec![0u8; 64 * 1024];
        let mut head = Some(Vec::new());
        loop {
            let size = match output.read(&mut part) {
                Ok(0) => return head.is_none(),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return false,
                Ok(size) => size,
            };
            let mut more = part[..size].to_vec();
            if let Some(all) = &mut head {
                all.extend(more);
                let Some((status, later, rest)) = headers(all) else { continue };
                more = rest;
                head = None;
                if !take(Part::Head { status, later }) {
                    return true;
                }
            }
            if !more.is_empty() && !take(Part::More(more)) {
                return true;
            }
        }
    }

    /// The status, the seconds to wait, and what comes after the headers. `None` while some are missing.
    fn headers(mut all: &[u8]) -> Option<(u16, Option<u64>, Vec<u8>)> {
        loop {
            let end = all.windows(4).position(|w| w == b"\r\n\r\n")?;
            let text = String::from_utf8_lossy(&all[..end]).into_owned();
            all = &all[end + 4..];
            let status: u16 = text.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            // “Go on” is not the answer yet.
            if !(100..200).contains(&status) {
                return Some((status, seconds_to_wait(&text), all.to_vec()));
            }
        }
    }
}

// ---- Keys

/// Where keys are kept, in words for the user.
pub const KEEPER: &str = if cfg!(windows) {
    "Windows keeps the key in its Credential Manager, not in a file."
} else if cfg!(target_os = "macos") {
    "Your Mac keeps the key in its keychain, not in a file."
} else {
    "Chevron forgets the key when you close it."
};

pub const CONNECT: &str = "Posit Connect";

/// Keep the key for a service at some address. Both names are for the user, who may look at the list.
pub fn keep_key(service: &str, server: &str, key: &str) -> Result<(), String> {
    keys::keep(&target(service, server), key)
}

pub fn key_for(service: &str, server: &str) -> Option<String> {
    keys::find(&target(service, server))
}

/// Whether there is a key, for drawing. On a Mac, this only knows what was read since the start, so it never waits.
pub fn has_key(service: &str, server: &str) -> bool {
    keys::has(&target(service, server))
}

pub fn forget_key(service: &str, server: &str) {
    keys::forget(&target(service, server));
}

fn target(service: &str, server: &str) -> String {
    format!("Chevron: {service} at {server}")
}

/// Windows keeps no more than this in one entry. Longer keys take several.
#[cfg(any(test, feature = "shot", not(target_os = "macos")))]
const PART: usize = 5 * 512;
#[cfg(any(test, feature = "shot", not(target_os = "macos")))]
const PARTS: usize = 16;

#[cfg(any(test, feature = "shot", not(target_os = "macos")))]
fn part_of(target: &str, i: usize) -> String {
    if i == 0 { target.to_owned() } else { format!("{target} ({})", i + 1) }
}

#[cfg(any(test, feature = "shot", not(target_os = "macos")))]
fn keep_in_parts(target: &str, key: &str, write: impl Fn(&str, &[u8]) -> Result<(), String>, forget: impl Fn(&str) -> bool) -> Result<(), String> {
    let parts: Vec<&[u8]> = if key.is_empty() { vec![b""] } else { key.as_bytes().chunks(PART).collect() };
    if parts.len() > PARTS {
        return Err("This key is too long to be kept.".into());
    }
    for (i, part) in parts.iter().enumerate() {
        write(&part_of(target, i), part)?;
    }
    // What is left of a longer one.
    (parts.len()..PARTS).take_while(|i| forget(&part_of(target, *i))).for_each(drop);
    Ok(())
}

#[cfg(any(test, feature = "shot", not(target_os = "macos")))]
fn find_in_parts(target: &str, read: impl Fn(&str) -> Option<Vec<u8>>) -> Option<String> {
    let mut out = read(target)?;
    for i in 1..PARTS {
        // Only a full one has another behind it.
        if out.len() < i * PART {
            break;
        }
        let Some(next) = read(&part_of(target, i)) else { break };
        out.extend(next);
    }
    String::from_utf8(out).ok()
}

/// Only in memory: for systems without a keeper of their own, and for tests and pictures, which must not touch the real one.
#[cfg(any(test, feature = "shot", not(any(windows, target_os = "macos"))))]
mod keys {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};

    static KEYS: LazyLock<Mutex<HashMap<String, Vec<u8>>>> = LazyLock::new(Default::default);

    pub fn keep(target: &str, key: &str) -> Result<(), String> {
        let write = |target: &str, part: &[u8]| {
            assert!(part.len() <= super::PART);
            KEYS.lock().unwrap().insert(target.into(), part.into());
            Ok(())
        };
        super::keep_in_parts(target, key, write, |target| KEYS.lock().unwrap().remove(target).is_some())
    }

    pub fn find(target: &str) -> Option<String> {
        super::find_in_parts(target, |target| KEYS.lock().unwrap().get(target).cloned())
    }

    pub fn has(target: &str) -> bool {
        find(target).is_some_and(|k| !k.is_empty())
    }

    pub fn forget(target: &str) {
        (0..super::PARTS).take_while(|i| KEYS.lock().unwrap().remove(&super::part_of(target, *i)).is_some()).for_each(drop);
    }
}

#[cfg(all(windows, not(any(test, feature = "shot"))))]
use credentials as keys;

#[cfg(all(target_os = "macos", not(any(test, feature = "shot"))))]
use crate::keychain as keys;

#[cfg(windows)]
#[cfg_attr(any(test, feature = "shot"), allow(dead_code))]
mod credentials {
    use std::ptr::{null, null_mut};

    const GENERIC: u32 = 1;
    const THIS_COMPUTER: u32 = 2;

    /// `CREDENTIALW`
    #[repr(C)]
    struct Credential {
        flags: u32,
        kind: u32,
        target: *const u16,
        comment: *const u16,
        written: [u32; 2],
        size: u32,
        secret: *const u8,
        persist: u32,
        attribute_count: u32,
        attributes: *const u8,
        alias: *const u16,
        user: *const u16,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn CredWriteW(credential: *const Credential, flags: u32) -> i32;
        fn CredReadW(target: *const u16, kind: u32, flags: u32, credential: *mut *mut Credential) -> i32;
        fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
        fn CredFree(credential: *mut Credential);
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn keep(target: &str, key: &str) -> Result<(), String> {
        super::keep_in_parts(target, key, write, delete)
    }

    pub fn find(target: &str) -> Option<String> {
        super::find_in_parts(target, read)
    }

    pub fn has(target: &str) -> bool {
        find(target).is_some_and(|k| !k.is_empty())
    }

    pub fn forget(target: &str) {
        (0..super::PARTS).take_while(|i| delete(&super::part_of(target, *i))).for_each(drop);
    }

    fn write(target: &str, key: &[u8]) -> Result<(), String> {
        let (target, user) = (wide(target), wide("API key"));
        let credential = Credential {
            flags: 0,
            kind: GENERIC,
            target: target.as_ptr(),
            comment: null(),
            written: [0; 2],
            size: key.len() as u32,
            secret: key.as_ptr(),
            persist: THIS_COMPUTER,
            attribute_count: 0,
            attributes: null(),
            alias: null(),
            user: user.as_ptr(),
        };
        // SAFETY: the structure matches the system's, and everything it points at lives until the call returns.
        match unsafe { CredWriteW(&credential, 0) } {
            0 => Err(format!("Windows could not keep the key: {}", std::io::Error::last_os_error())),
            _ => Ok(()),
        }
    }

    fn read(target: &str) -> Option<Vec<u8>> {
        let mut found: *mut Credential = null_mut();
        // SAFETY: the system fills in the pointer only when it returns something, and we give it back after copying.
        unsafe {
            if CredReadW(wide(target).as_ptr(), GENERIC, 0, &mut found) == 0 || found.is_null() {
                return None;
            }
            let size = (*found).size as usize;
            let secret = if size == 0 { Vec::new() } else { std::slice::from_raw_parts((*found).secret, size).to_vec() };
            CredFree(found);
            Some(secret)
        }
    }

    /// Returns whether there was anything to forget.
    fn delete(target: &str) -> bool {
        // SAFETY: the text ends with a zero.
        unsafe { CredDeleteW(wide(target).as_ptr(), GENERIC, 0) != 0 }
    }

    /// Puts a made-up key into the real Credential Manager, and takes it out again.
    #[cfg(test)]
    #[test]
    #[ignore = "uses the real Credential Manager"]
    fn a_key_is_really_kept_and_forgotten() {
        let target = "Chevron: test";
        keep(target, "not a real key ü").unwrap();
        assert_eq!(find(target).as_deref(), Some("not a real key ü"));
        let long = "not a real key ü ".repeat(400);
        keep(target, &long).unwrap();
        assert_eq!(find(target), Some(long));
        forget(target);
        assert_eq!((find(target), read(&super::part_of(target, 1))), (None, None));
    }
}

#[cfg(test)]
pub mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use super::*;

    /// A request as the pretend server saw it: method and path, the headers, the body.
    #[derive(Clone, Debug)]
    pub struct Asked {
        pub line: String,
        pub headers: Vec<String>,
        pub body: Vec<u8>,
    }

    /// A pretend server on this computer. `answer` gets each request and returns a status and some text.
    pub fn pretend(answer: impl Fn(&Asked) -> (u16, String) + Send + 'static) -> (String, Arc<Mutex<Vec<Asked>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let all = Arc::new(Mutex::new(Vec::new()));
        let seen = all.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let mut reader = BufReader::new(&stream);
                let mut lines = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    lines.push(line.trim().to_owned());
                }
                if lines.is_empty() {
                    continue;
                }
                let length = lines.iter().find_map(|l| l.to_lowercase().strip_prefix("content-length:")?.trim().parse().ok());
                let mut body = vec![0; length.unwrap_or(0)];
                reader.read_exact(&mut body).unwrap();
                let asked = Asked { line: lines[0].trim_end_matches(" HTTP/1.1").into(), headers: lines[1..].to_vec(), body };
                let (status, text) = answer(&asked);
                seen.lock().unwrap().push(asked);
                let place = if status == 302 { "Location: http://127.0.0.1:9/elsewhere\r\n" } else { "" };
                _ = write!(&stream, "HTTP/1.1 {status} x\r\nContent-Type: application/json\r\n{place}Content-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
            }
        });
        (url, all)
    }

    /// A pretend server that sends each piece when `next` says so, and keeps the line open until then.
    fn slow(pieces: &'static [&'static str]) -> (String, std::sync::mpsc::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/x", listener.local_addr().unwrap().port());
        let (next, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 && !line.trim().is_empty() {
                line.clear();
            }
            for piece in pieces {
                if stream.write_all(piece.as_bytes()).and_then(|()| stream.flush()).is_err() || wait.recv().is_err() {
                    return;
                }
            }
        });
        (url, next)
    }

    const HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";

    #[test]
    fn an_answer_arrives_piece_by_piece() {
        let (url, next) = slow(&["HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\none\n", "two\n", "three\n"]);
        // The first piece comes with the headers, because curl keeps those back until there is something to read.
        let mut stream = stream("GET", &url, &[], &[], 30, &Arc::default()).unwrap();
        assert_eq!((stream.status, stream.later), (200, None));
        for piece in ["one\n", "two\n", "three\n"] {
            assert_eq!(stream.more().unwrap().as_deref(), Some(piece.as_bytes()));
            // The server waits for this before it goes on, so nobody has collected the pieces on the way.
            next.send(()).unwrap();
        }
        assert_eq!(stream.more(), Ok(None));
    }

    #[test]
    fn an_answer_can_be_stopped_at_any_time() {
        // Before the server says anything, and in the middle.
        for pieces in [&[""][..], &[HEAD]] {
            let (url, _next) = slow(pieces);
            let stop: Arc<AtomicBool> = Arc::default();
            let later = stop.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                later.store(true, Ordering::Relaxed);
            });
            let start = Instant::now();
            let end = stream("GET", &url, &[], &[], 60, &stop).and_then(|mut s| s.more());
            assert_eq!(end, Err(Cut::Stopped));
            assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
        }
    }

    #[test]
    fn a_silent_server_is_given_up() {
        let (url, _next) = slow(&[HEAD]);
        let start = Instant::now();
        let end = stream("GET", &url, &[], &[], 2, &Arc::default()).and_then(|mut s| s.more());
        assert!(matches!(end, Err(Cut::Broken(_))), "{end:?}");
        assert!(start.elapsed() < Duration::from_secs(30), "{:?}", start.elapsed());
        let gone = stream("GET", "http://127.0.0.1:9/", &[], &[], 5, &Arc::default()).map(|_| ());
        assert!(matches!(gone, Err(Cut::Broken(_))), "{gone:?}");
    }

    #[test]
    fn a_busy_server_says_when_to_come_back() {
        let (url, next) = slow(&["HTTP/1.1 429 Too Many\r\nRetry-After: 7\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy"]);
        let mut stream = stream("GET", &url, &[], &[], 30, &Arc::default()).unwrap();
        assert_eq!((stream.status, stream.later), (429, Some(7)));
        next.send(()).unwrap();
        assert_eq!(stream.rest().unwrap(), b"busy");
    }

    #[test]
    fn the_seconds_to_wait_are_found_in_the_headers() {
        for (headers, seconds) in [
            ("HTTP/1.1 429 Too Many\r\nRetry-After: 7\r\nContent-Length: 4\r\n\r\n\0", Some(7)),
            ("HTTP/1.1 503 x\r\nretry-after:120", Some(120)),
            ("HTTP/1.1 503 x\r\nRetry-After: Fri, 01 Jan 2027 00:00:00 GMT\r\n", None),
            ("HTTP/1.1 200 OK\r\nX-Retry-After: 7\r\n", None),
            ("", None),
        ] {
            assert_eq!(seconds_to_wait(headers), seconds, "{headers}");
        }
    }

    #[test]
    fn addresses_are_taken_apart() {
        let a = Address::new("https://connect.example.org/rsc/x?y=1").unwrap();
        assert_eq!((a.secure, a.host.as_str(), a.port, a.path.as_str()), (true, "connect.example.org", 443, "/rsc/x?y=1"));
        let a = Address::new("http://127.0.0.1:3939").unwrap();
        assert_eq!((a.secure, a.port, a.path.as_str(), a.is_here()), (false, 3939, "/", true));
        for wrong in ["connect.example.org", "ftp://x", "https://", "https://good.org@bad.org/", "https://a b/", "https://x:port/"] {
            assert_eq!(Address::new(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn long_keys_are_kept_whole() {
        let server = "the test with long keys";
        let long = "né12".repeat(1600);
        for key in [long.as_str(), &long[..PART * 2], "short", "", &long[..PART], &long[..PART + 3]] {
            keep_key("Test", server, key).unwrap();
            assert_eq!(key_for("Test", server).as_deref(), Some(key));
        }
        assert!(keep_key("Test", server, &"x".repeat(PART * PARTS + 1)).is_err());
        assert_eq!(key_for("Test", server).as_deref(), Some(&long[..PART + 3]), "the old one is still there");
        forget_key("Test", server);
        assert_eq!((key_for("Test", server), keys::find(&part_of(&target("Test", server), 1))), (None, None));
    }

    #[test]
    fn requests_and_answers_arrive_unchanged() {
        let (url, asked) = pretend(|a| if a.line.ends_with("/far") { (302, String::new()) } else { (201, "né 日本".into()) });
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let reply = send("POST", &format!("{url}/a/b?c=d"), &[("Authorization", "Key abc"), ("Content-Type", "application/gzip")], &body, 20).unwrap();
        assert_eq!((reply.status, reply.body), (201, "né 日本".as_bytes().to_vec()));
        let reply = send("GET", &format!("{url}/far"), &[("Authorization", "Key abc")], &[], 20).unwrap();
        assert_eq!(reply.status, 302, "the key is not carried elsewhere");
        let asked = asked.lock().unwrap();
        assert_eq!(asked[0].line, "POST /a/b?c=d");
        assert!(asked[0].headers.contains(&"Authorization: Key abc".into()), "{:?}", asked[0].headers);
        assert!(asked[0].body == body);
        assert_eq!(asked[1].line, "GET /far");
        assert!(send("GET", &url, &[("Authorization", "Key a\r\nX: y")], &[], 5).is_err());
    }

    #[test]
    fn a_server_that_is_not_there_is_explained() {
        // Nothing listens on this port of this computer.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let error = send("GET", &format!("http://127.0.0.1:{port}/"), &[], &[], 5).unwrap_err();
        assert!(!cfg!(windows) || error == "the server does not answer", "{error}");
    }
}
