//! The explorer on a server: its folders, the drives it has, and what can be done with files there.
//!
//! A drive on the network may leave everybody waiting for minutes. So whatever is asked here gives up after some
//! seconds, and the connection stays free for everything else.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use eframe::egui::Context;

use crate::app::{App, Event};
use crate::explorer::{Amiss, Done, Explorer, Item, PREVIEW, Preview, Seen, Which, Work, inside, name_of, text_of};
use crate::machine::Machine;
use crate::places::Place;
use crate::project::usable;
use crate::server::explain;
use crate::ssh::{NOT_NOW, Remote, Script};

/// Runs on a server. `$1` is for how many seconds, `$2` how many bytes may come back, and `$3` the script for the words
/// after that. Two zeros and the exit status come last. If they are missing, there was more to say.
const WITHIN: &str = concat!(
    r#"T=; if command -v timeout >/dev/null 2>&1; then T="timeout -s KILL $1"; fi; n=$2; s=$3; shift 3; "#,
    r#"{ $T sh -c "$s" sh "$@" 2>/dev/null; printf "\0\0%s" "$?"; } | head -c "$n""#,
);

const CLOSED: i32 = 43;
const GONE: i32 = 44;
const FOLDER: i32 = 45;
const TAKEN: i32 = 46;
/// What `timeout` leaves behind.
const LATE: [i32; 2] = [124, 137];

/// Goes to the folder `$1`, and says where that is.
macro_rules! go {
    () => {
        r#"p=$1; shift; case $p in "~") p=$HOME;; "~/"*) p=$HOME/${p#??};; esac; [ -d "$p" ] || exit 44; cd -- "$p" && [ -r . ] || exit 43; printf "%s\0" "$(pwd)"; "#
    };
}

/// Says about the file `$f` what the `find` of GNU says at once: the kind, the size, the time and the name.
macro_rules! line {
    () => {
        concat!(
            r#"if [ -d "$f" ]; then k=d; elif [ -e "$f" ] || [ -L "$f" ]; then k=f; else continue; fi; "#,
            r#"s=$(stat -L -c "%s %Y" -- "$f" 2>/dev/null || stat -L -f "%z %m" -- "$f" 2>/dev/null) || s="0 0"; printf "%s %s %s\0" "$k" "$s" "$f"; "#,
        )
    };
}

/// Everything in a folder. Links count for what they point at.
const LOOK: &str = concat!(
    go!(),
    r#"if find -L . -maxdepth 0 -printf "" >/dev/null 2>&1; then exec find -L . -mindepth 1 -maxdepth 1 -printf "%y %s %T@ %f\0"; fi; "#,
    r#"for f in * .*; do case $f in .|..) continue;; esac; "#,
    line!(),
    "done",
);

/// Only the names. That needs no answer from the drives in this folder, one of which may be gone.
const NAMES: &str = concat!(go!(), "exec ls -1Ap");

/// Everything below a folder that the remaining words describe to `find`. What was found so far is there at once.
const FIND: &str = concat!(
    go!(),
    r#"if find . -maxdepth 0 -printf "" >/dev/null 2>&1; then "#,
    r#"exec find . -mindepth 1 \( -name .git -o -name node_modules \) -prune -o \( "$@" \) -printf "%Y %s %T@ %P\0\c"; fi; "#,
    r#"find . \( -name .git -o -name node_modules \) -prune -o \( "$@" \) -print | while IFS= read -r f; do f=${f#./}; "#,
    line!(),
    "done",
);

/// The beginning of the file `$1`, with `$2` bytes at most.
const PEEK: &str = r#"if [ -d "$1" ]; then exit 45; fi; [ -f "$1" ] && [ -r "$1" ] || exit 43; exec head -c "$2" < "$1""#;

/// The home of the account, and then a line for each drive.
const DRIVES: &str = r#"printf "%s\n" "$HOME"; if [ -r /proc/mounts ]; then exec cat /proc/mounts; fi; exec mount"#;

const NEW_FOLDER: &str = r#"cd -- "$1" || exit 1; n=$2; k=1; while [ -e "$n" ] || [ -L "$n" ]; do k=$((k+1)); n="$2 $k"; done; mkdir -- "$n" && printf "%s" "$n""#;

/// Gives `$2` in the folder `$1` the name `$3`, unless something has it already.
const RENAME: &str = r#"cd -- "$1" || exit 1; if [ -e "$3" ] || [ -L "$3" ]; then exit 46; fi; mv -n -- "$2" "$3" && [ ! -e "$2" ] && [ ! -L "$2" ]"#;

/// So much of a list comes over, which is some hundred thousand files.
const LIST: usize = 48 * 1024 * 1024;
/// And so much of what a search finds.
const FOUND: usize = 400 * 1024;
const SEARCH_SECONDS: u32 = 20;

struct Said {
    body: Vec<u8>,
    /// `None` if there was more.
    status: Option<i32>,
}

/// Take the end off that `WITHIN` puts there.
fn end(mut body: Vec<u8>) -> Said {
    let at = body.len() - body.iter().rev().take_while(|b| b.is_ascii_digit()).count();
    let status = std::str::from_utf8(&body[at..]).ok().and_then(|s| s.parse().ok()).filter(|_| body[..at].ends_with(b"\0\0"));
    if status.is_some() {
        body.truncate(at - 2);
    }
    Said { body, status }
}

struct Wish<'a> {
    text: &'a str,
    words: &'a [&'a str],
    seconds: u32,
    most: usize,
    slow: bool,
    /// Whether the user is there to answer if the server wants to know something.
    asks: bool,
}

fn ask(remote: &Remote, wish: &Wish<'_>) -> Result<Said, Amiss> {
    let (seconds, most) = (wish.seconds.to_string(), wish.most.to_string());
    let words: Vec<&str> = [seconds.as_str(), &most, wish.text].into_iter().chain(wish.words.iter().copied()).collect();
    let timeout = Duration::from_secs(u64::from(wish.seconds) + 20);
    let script = Script { folder: "/", text: WITHIN, words: &words, timeout, slow: wish.slow, quiet: !wish.asks, ..Default::default() };
    let had = remote.has_connection(wish.slow);
    let mut reply = remote.answer(&script);
    // A connection that nobody used for a while may be gone. Looking twice does no harm.
    if had && wish.asks && reply.is_err() {
        reply = remote.answer(&script);
    }
    match reply {
        Ok(reply) if reply.status == 0 => Ok(end(reply.body)),
        Ok(reply) => Err(Amiss::Other(String::from_utf8_lossy(&reply.body).trim().to_owned())),
        Err(why) if why == NOT_NOW => Err(Amiss::NotNow),
        Err(why) => Err(Amiss::Away { host: remote.target.clone(), said: why }),
    }
}

/// What a status means for whoever wanted to see a folder.
fn check(said: &Said) -> Result<(), Amiss> {
    match said.status {
        Some(GONE) => Err(Amiss::Gone),
        Some(CLOSED) => Err(Amiss::Other("Your account can't open this folder".into())),
        Some(status) if LATE.contains(&status) => Err(Amiss::Other("This folder doesn't answer. The drive that it is on may be gone.".into())),
        _ => Ok(()),
    }
}

/// The folder that was read, and then one item after the other.
fn items(body: &[u8]) -> (Option<String>, Vec<Item>) {
    let mut parts = body.split(|b| *b == 0);
    let folder = parts.next().map(|f| String::from_utf8_lossy(f).into_owned()).filter(|f| f.starts_with('/'));
    let item = |part: &[u8]| {
        let line = String::from_utf8_lossy(part).into_owned();
        let [kind, size, time, name] = line.splitn(4, ' ').collect::<Vec<_>>()[..] else { return None };
        let time = time.split('.').next().and_then(|t| t.parse().ok()).unwrap_or(0);
        (!name.is_empty()).then(|| Item::new(name.to_owned(), kind == "d", size.parse().unwrap_or(0), time))
    };
    (folder, parts.filter_map(item).collect())
}

/// Read a folder on a server.
pub fn look(remote: &Remote, folder: &str, asks: bool) -> Result<Seen, Amiss> {
    let mut wish = Wish { text: LOOK, words: &[folder], seconds: 10, most: LIST, slow: false, asks };
    let said = ask(remote, &wish)?;
    if said.status.is_none_or(|s| !LATE.contains(&s)) {
        check(&said)?;
        let (folder, items) = items(&said.body);
        return Ok(Seen { folder, items, more: said.status.is_none() });
    }
    (wish.text, wish.seconds) = (NAMES, 5);
    let said = ask(remote, &wish)?;
    check(&said)?;
    let (folder, names) = said.body.split_at(said.body.iter().position(|b| *b == 0).unwrap_or(0));
    let names = String::from_utf8_lossy(names).into_owned();
    let item = |line: &str| {
        let name = line.trim_end_matches('/');
        (!name.is_empty()).then(|| Item::new(name.to_owned(), name.len() < line.len(), 0, 0))
    };
    Ok(Seen { folder: Some(String::from_utf8_lossy(folder).into_owned()), items: names.trim_start_matches('\0').lines().filter_map(item).collect(), more: false })
}

/// A pattern for `find` that fits every name with this word in it. The server knows only the capital letters of
/// English, so it leaves out no name because of any others.
fn pattern(word: &str) -> String {
    let inner: String = word.chars().flat_map(|c| if !c.is_ascii() { vec!['*'] } else if r"*?[]\".contains(c) { vec!['\\', c] } else { vec![c] }).collect();
    format!("*{inner}*")
}

/// Every item below a folder on a server with these words in its name. `stopped` says that nobody waits for it any more.
pub fn search(remote: &Remote, folder: &str, words: &str, stopped: impl Fn() -> bool) -> Result<Seen, Amiss> {
    // One at a time. Those that were typed over in the meantime never start.
    static ONE: Mutex<()> = Mutex::new(());
    thread::sleep(Duration::from_millis(250));
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    if stopped() {
        return Err(Amiss::NotNow);
    }
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    let patterns: Vec<String> = words.iter().map(|w| pattern(w)).collect();
    let all: Vec<&str> = std::iter::once(folder).chain(patterns.iter().flat_map(|p| ["-iname", p.as_str()])).collect();
    let said = ask(remote, &Wish { text: FIND, words: &all, seconds: SEARCH_SECONDS, most: FOUND, slow: true, asks: true })?;
    let more = said.status.is_none_or(|s| LATE.contains(&s));
    if !more {
        check(&said)?;
    }
    // The last one may have been cut off.
    let whole = if more { said.body.iter().rposition(|b| *b == 0).unwrap_or(0) } else { said.body.len() };
    let (folder, mut items) = items(&said.body[..whole]);
    items.retain(|i| words.iter().all(|w| i.last_part().to_lowercase().contains(w)));
    Ok(Seen { folder, items, more })
}

/// What is in a file or folder on a server, for the preview.
pub fn look_inside(remote: &Arc<Remote>, path: &str, stopped: impl Fn() -> bool) -> Preview {
    let nothing = |text: &str| Preview::Nothing(text.into());
    // Whoever holds an arrow key only wants to see the last one.
    thread::sleep(Duration::from_millis(150));
    if stopped() {
        return nothing("");
    }
    if crate::reader::is_picture(path) {
        return match Machine::Ssh(remote.clone()).read(path) {
            Ok((bytes, _)) => crate::reader::decode(&bytes).map_or_else(|_| nothing("This picture cannot be shown"), |picture| Preview::Picture(picture.into(), None)),
            Err(why) if why.contains("larger than") => nothing("This picture is larger than 5 MB. Download it to see it."),
            Err(_) => nothing("This cannot be read"),
        };
    }
    let most = PREVIEW.to_string();
    let said = ask(remote, &Wish { text: PEEK, words: &[path, &most], seconds: 10, most: PREVIEW as usize + 64, slow: false, asks: false });
    match said {
        Ok(Said { status: Some(0), body }) => text_of(&body),
        Ok(Said { status: Some(FOLDER), .. }) => match look(remote, path, false) {
            Ok(seen) => inside(seen.items),
            Err(amiss) => Preview::Nothing(amiss.text()),
        },
        Ok(Said { status: Some(status), .. }) if LATE.contains(&status) => nothing("This file doesn't answer. The drive that it is on may be gone."),
        Ok(_) => nothing("This cannot be read"),
        Err(amiss) => Preview::Nothing(amiss.text()),
    }
}

// ---- Drives

/// Those that hold files of people. Everything else that a system mounts is its own business.
const DISKS: [&str; 20] = ["ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "jfs", "f2fs", "bcachefs", "reiserfs", "ntfs", "ntfs3", "fuseblk", "vfat", "exfat", "hfs", "apfs", "ufs", "iso9660", "udf"];
const NETWORK: [&str; 29] = [
    "nfs", "nfs3", "nfs4", "cifs", "smb", "smb2", "smb3", "smbfs", "afs", "afpfs", "webdav", "davfs", "ncpfs", "ceph", "glusterfs", "lustre", "gpfs", "beegfs", "panfs", "pvfs2", "orangefs", "wekafs", "ocfs2",
    "gfs2", "9p", "virtiofs", "vboxsf", "drvfs",
    // Connects a drive as soon as somebody goes there.
    "autofs",
];
/// Programs can offer a drive as well. These are not about files of people.
const HELPERS: [&str; 5] = ["fuse.gvfsd-fuse", "fuse.portal", "fuse.lxcfs", "fuse.snapfuse", "fuse.fuse-overlayfs"];
/// Where a system keeps its own things.
const SYSTEM: [&str; 6] = ["/proc", "/sys", "/dev", "/run", "/snap", "/private"];
const SYSTEM_DISKS: [&str; 10] = ["/boot", "/efi", "/var", "/usr", "/etc", "/tmp", "/home", "/nix", "/System", "/lib"];
/// More would be a list to read. All of them can be reached from the top, too.
const MANY: usize = 40;
/// So many drives beside the home of the account are the homes of others.
const HOMES: usize = 5;

fn is_below(folder: &str, path: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Spaces and the like have a number there, such as `\040`.
fn plain(path: &str) -> String {
    let (mut out, bytes, mut at) = (Vec::new(), path.as_bytes(), 0);
    while let Some(byte) = bytes.get(at) {
        let number = (*byte == b'\\').then(|| path.get(at + 1..at + 4)).flatten().and_then(|n| u8::from_str_radix(n, 8).ok());
        out.push(number.unwrap_or(*byte));
        at += if number.is_some() { 4 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where a drive is, and of what kind. Linux writes such a line in a file, and a Mac prints another one.
fn drive(line: &str) -> Option<(String, String)> {
    if let (Some((_, rest)), true) = (line.split_once(" on "), line.ends_with(')')) {
        let (place, about) = rest.rsplit_once(" (")?;
        return Some(match place.rsplit_once(" type ") {
            Some((place, kind)) => (place.to_owned(), kind.to_owned()),
            None => (place.to_owned(), about.split([',', ')']).next()?.to_owned()),
        });
    }
    let mut words = line.split(' ');
    let (_, place, kind) = (words.next()?, words.next()?, words.next()?);
    Some((plain(place), kind.to_owned()))
}

/// The places on a server, from what `DRIVES` prints: the home of the account, the whole server, and its drives.
fn places(said: &str) -> Vec<Place> {
    let (home, rest) = said.split_once('\n').unwrap_or((said, ""));
    let is_wanted = |path: &str, kind: &str| {
        let is_network = NETWORK.contains(&kind) || kind.starts_with("fuse.") && !HELPERS.contains(&kind);
        let is_system = SYSTEM.iter().any(|s| is_below(s, path)) && !path.starts_with("/run/media/");
        path.len() > 1 && path != home && !is_system && (is_network || DISKS.contains(&kind) && !SYSTEM_DISKS.iter().any(|s| is_below(s, path)))
    };
    let mut drives: Vec<String> = rest.lines().filter_map(drive).filter(|(path, kind)| is_wanted(path, kind)).map(|(path, _)| path).collect();
    drives.sort();
    drives.dedup();
    let homes = home.rsplit_once('/').map_or("", |(above, _)| above);
    let is_home = |path: &String| !homes.is_empty() && path.rsplit_once('/').is_some_and(|(above, _)| above == homes);
    if drives.iter().filter(|p| is_home(p)).count() > HOMES {
        drives.retain(|p| !is_home(p));
    }
    drives.truncate(MANY);
    let named = |path: &String| {
        let name = name_of(path);
        // Two with one name need more than that.
        let is_alone = drives.iter().filter(|p| name_of(p) == name).count() == 1;
        Place { name: if is_alone { name } else { path.trim_start_matches('/') }.to_owned(), path: path.clone() }
    };
    let mut out = vec![Place { name: "Home".into(), path: home.to_owned() }, Place { name: "All Folders".into(), path: "/".into() }];
    out.extend(drives.iter().map(named));
    out
}

// ---- Changing things

/// Do something with files on a server. Says what was done, and what went wrong if anything did.
pub fn work(remote: &Remote, work: Work) -> (Option<Done>, Option<String>) {
    let host = &remote.target;
    let run = |text: &str, words: &[&str]| remote.answer(&Script { folder: "/", text, words, ..Default::default() });
    let failed = |what: String, reply: Result<crate::ssh::Reply, String>| {
        let said = reply.map_or_else(|why| why, |r| String::from_utf8_lossy(&r.body).into_owned());
        (None, Some(format!("{what}. {}", crate::transfer::why(&said, host))))
    };
    let rename = |from: &str, to: &str| {
        let (folder, name) = from.rsplit_once('/').unwrap_or(("", from));
        run(RENAME, &[if folder.is_empty() { "/" } else { folder }, name, name_of(to)])
    };
    match work {
        Work::NewFolder { parent } => match run(NEW_FOLDER, &[&parent, "New Folder"]) {
            Ok(reply) if reply.status == 0 => (Some(Done::Made(join(&parent, &String::from_utf8_lossy(&reply.body)))), None),
            reply => failed("Could not create a folder here".into(), reply),
        },
        Work::Rename { path, name } => {
            let name = name.trim();
            if !usable(name) {
                return (None, Some(r#"A name cannot contain < > : " / \ | ? * or end with a dot"#.into()));
            }
            let to = join(path.rsplit_once('/').map_or("", |(above, _)| above), name);
            match rename(&path, &to) {
                Ok(reply) if reply.status == 0 => (Some(Done::Moved(vec![(path, to)])), None),
                Ok(reply) if reply.status == TAKEN => (None, Some(format!("There is something called {name} already"))),
                reply => failed(format!("Could not rename {}", name_of(&path)), reply),
            }
        }
        Work::Undo(Done::Moved(all)) => {
            let mut back = Vec::new();
            for (from, to) in all {
                match rename(&to, &from) {
                    Ok(reply) if reply.status == 0 => back.push((to, from)),
                    Ok(reply) if reply.status == TAKEN => return (Some(Done::Moved(back)), Some(format!("{} cannot go back, as there is a new one", name_of(&from)))),
                    reply => return (Some(Done::Moved(back)), failed("Could not undo that".into(), reply).1),
                }
            }
            (Some(Done::Moved(back)), None)
        }
        // Only if it is empty, so nothing is lost.
        Work::Undo(Done::Made(path)) => match run(r#"rmdir -- "$1""#, &[&path]) {
            Ok(reply) if reply.status == 0 => (Some(Done::Made(path)), None),
            _ => (None, Some(format!("{} stays, because it isn't empty any more", name_of(&path)))),
        },
        Work::Copy { .. } | Work::Move { .. } | Work::Bin(_) | Work::Undo(_) => (None, Some(not_there(host))),
    }
}

/// A server has no bin for everybody, and Chevron never deletes for good.
fn not_there(host: &str) -> String {
    format!("Chevron doesn't move, copy or delete files on {host}. Use a terminal for that.")
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

/// Where `path` is now that `from` has become `to`, if that concerns it.
fn moved(path: &str, from: &str, to: &str) -> Option<String> {
    is_below(from, path).then(|| format!("{to}{}", &path[from.len()..]))
}

// ---- The app

impl App {
    /// The connection to this server that is there already, whoever made it.
    pub fn known_remote(&self, host: &str) -> Option<Arc<Remote>> {
        let open = || {
            self.all_workspaces().find_map(|w| match &w.machine {
                Machine::Ssh(remote) if remote.target == host => Some(remote.clone()),
                _ => None,
            })
        };
        let visited = || self.servers.visited.iter().find(|r| r.target == host).cloned();
        self.line(host).map(|l| l.remote.clone()).or_else(open).or_else(visited)
    }

    /// All servers that the explorer can go to.
    pub fn computers(&self) -> Vec<String> {
        let mut out = self.known_servers();
        for host in self.all_workspaces().filter_map(|w| w.machine.host()).chain(self.servers.visited.iter().map(|r| r.target.as_str())) {
            if !out.iter().any(|h| h == host) {
                out.push(host.to_owned());
            }
        }
        out
    }

    /// Go to a server in the explorer. Without a folder that is the home of the account.
    pub fn visit(&mut self, ctx: &Context, which: Which, host: &str, folder: Option<String>) {
        let known = self.known_remote(host);
        match known.map_or_else(|| self.reach(ctx, host).map(Arc::new), Ok) {
            Ok(remote) => {
                self.remember_visit(&remote);
                self.browse_on(ctx, which, Machine::Ssh(remote), folder.unwrap_or_else(|| "~".into()));
            }
            Err(why) => self.fail(ctx, explain(host, &why)),
        }
    }

    /// Keep the connection for as long as Chevron runs, so that nobody types a password twice.
    pub fn remember_visit(&mut self, remote: &Arc<Remote>) {
        if !self.servers.visited.iter().any(|r| r.target == remote.target) {
            self.servers.visited.push(remote.clone());
        }
    }

    /// Find out which drives the servers have that are connected right now.
    pub fn look_for_drives(&mut self, ctx: &Context) {
        for host in self.computers() {
            if let Some(remote) = self.known_remote(&host).filter(|r| r.has_connection(false)) {
                self.look_for_drives_on(ctx, remote);
            }
        }
    }

    pub fn look_for_drives_on(&mut self, ctx: &Context, remote: Arc<Remote>) {
        self.quietly(ctx, move || {
            let said = ask(&remote, &Wish { text: DRIVES, words: &[], seconds: 5, most: 1024 * 1024, slow: false, asks: false });
            let places = said.map(|s| places(&String::from_utf8_lossy(&s.body))).unwrap_or_default();
            Event::Drives { host: remote.target.clone(), places }
        });
    }

    pub fn finish_drives(&mut self, host: String, places: Vec<Place>) {
        // Without an answer, what was known stays.
        if !places.is_empty() {
            self.servers.drives.insert(host, places);
        }
    }

    /// Open a folder of any computer as a project.
    pub fn open_folder_on(&mut self, ctx: &Context, machine: Machine, folder: String) {
        if machine.is_local() {
            return self.open_folder(ctx, folder);
        }
        self.job(ctx, move || Event::Folder { result: machine.folder(&folder), machine });
    }

    /// Say that this can't be done with files on a server, if the explorer is on one.
    pub fn is_only_here(&mut self, ctx: &Context) -> bool {
        let Some(host) = self.explorer.machine.host().map(str::to_owned) else { return true };
        self.tell(ctx, not_there(&host));
        false
    }

    /// Whether a project is open that would lose its folder, because this one gets another name.
    pub fn is_open_below(&self, machine: &Machine, folder: &str) -> bool {
        self.all_workspaces().any(|w| w.machine.same(machine) && is_below(folder.trim_end_matches('/'), &w.root))
    }

    /// Open files learn the new name of what they are in.
    pub fn follow_move_on(&mut self, machine: &Machine, from: &str, to: &str) {
        self.in_every_project(|app| {
            for doc in app.docs.iter_mut().filter(|d| d.machine.same(machine)) {
                if let Some(new) = doc.path.as_ref().and_then(|p| moved(p, from, to)) {
                    doc.path = Some(new);
                    doc.version += 1;
                }
            }
        });
    }
}

impl Explorer {
    /// Whether it waits for a server that it has not reached yet.
    pub fn is_connecting(&self) -> bool {
        matches!(&self.machine, Machine::Ssh(remote) if !remote.was_reached())
    }

    /// Says for a preview in the background whether another one is wanted by now.
    pub fn next_glance(&self) -> impl Fn() -> bool + Send + 'static {
        let turn = self.glances.fetch_add(1, Ordering::Relaxed) + 1;
        let latest = self.glances.clone();
        move || latest.load(Ordering::Relaxed) != turn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;
    use std::fs;

    /// A folder on a pretend server, with the name that it has there.
    fn there() -> Option<(TempDir, Arc<Remote>, String)> {
        let remote = Arc::new(crate::ssh::fake("lab")?);
        let dir = TempDir::new();
        let root = dir.on(&Machine::Ssh(remote.clone()));
        Some((dir, remote, root))
    }

    fn names(seen: &Seen) -> Vec<(&str, bool, u64)> {
        let mut out: Vec<_> = seen.items.iter().map(|i| (i.name.as_str(), i.folder, if i.folder { 0 } else { i.size })).collect();
        out.sort();
        out
    }

    #[test]
    fn a_folder_on_a_server_looks_like_one_here() {
        let Some((dir, remote, root)) = there() else { return };
        fs::create_dir_all(dir.0.join("raw data/deep")).unwrap();
        for (name, text) in [("it's é.csv", "a,b\n"), (".hidden", ""), ("raw data/Rain plot.png", "x"), ("raw data/deep/plot [1] of RAIN é.R", "xy")] {
            fs::write(dir.0.join(name), text).unwrap();
        }
        let seen = look(&remote, &root, true).unwrap();
        assert_eq!(names(&seen), [(".hidden", false, 0), ("it's é.csv", false, 4), ("raw data", true, 0)]);
        assert_eq!((seen.folder.as_deref(), seen.more), (Some(root.as_str()), false));
        assert!(seen.items.iter().all(|i| i.changed > 1_700_000_000), "{:?}", seen.items);
        assert!(seen.items.iter().find(|i| i.name == ".hidden").unwrap().hidden);
        assert!(look(&remote, "~", true).unwrap().folder.is_some_and(|f| f.starts_with('/') && !f.contains('~')));
        assert!(matches!(look(&remote, &format!("{root}/gone"), true), Err(Amiss::Gone)));
        assert!(matches!(look(&remote, &format!("{root}/a\nb"), true), Err(Amiss::Gone)));
        assert!(look(&remote, "/", true).unwrap().items.len() > 1, "the whole server can be seen");

        let found = search(&remote, &root, "RAIN plot", || false).unwrap();
        assert_eq!(names(&found), [("raw data/Rain plot.png", false, 1), ("raw data/deep/plot [1] of RAIN é.R", false, 2)]);
        for (words, count) in [("[1]", 1), ("É", 2), ("*", 0), ("deep", 1), ("nothing", 0)] {
            assert_eq!(search(&remote, &root, words, || false).unwrap().items.len(), count, "{words}");
        }
        assert!(matches!(search(&remote, &root, "rain", || true), Err(Amiss::NotNow)), "a newer search stops it");
    }

    #[test]
    fn a_drive_that_does_not_answer_holds_nothing_up() {
        let Some((dir, remote, root)) = there() else { return };
        fs::create_dir(dir.0.join("nas")).unwrap();
        fs::write(dir.0.join("a.R"), "x").unwrap();
        // Waits for a while instead of a drive that is gone.
        let wish = |text, most| Wish { text, words: &[], seconds: 1, most, slow: false, asks: true };
        let said = ask(&remote, &wish("printf early; sleep 30", 1000)).unwrap();
        assert!(LATE.contains(&said.status.unwrap()) && said.body == b"early", "{:?}", said.status);
        let said = ask(&remote, &wish("printf 123456", 4)).unwrap();
        assert_eq!((said.body.as_slice(), said.status), (&b"1234"[..], None), "there was more");
        assert_eq!(end(b"a\0\0\x007".to_vec()).body, b"a\0");
        // Without looking at each of them, the names are still there.
        let said = ask(&remote, &Wish { text: NAMES, words: &[&root], seconds: 10, ..wish("", 1000) }).unwrap();
        assert_eq!(String::from_utf8_lossy(&said.body), format!("{root}\0a.R\nnas/\n"));
        // The other way to look, for servers without the tools of GNU.
        let plain = LOOK.replace("-printf \"\"", "-chevron");
        let said = ask(&remote, &Wish { text: &plain, words: &[&root], seconds: 10, ..wish("", 1000) }).unwrap();
        let seen = Seen { items: items(&said.body).1, ..Default::default() };
        assert_eq!(names(&seen), [("a.R", false, 1), ("nas", true, 0)]);
        assert!(seen.items[0].changed > 1_700_000_000);
        let plain = FIND.replace("-printf \"\"", "-chevron");
        let said = ask(&remote, &Wish { text: &plain, words: &[&root, "-iname", "*a*"], seconds: 10, ..wish("", 1000) }).unwrap();
        assert_eq!(names(&Seen { items: items(&said.body).1, ..Default::default() }), [("a.R", false, 1), ("nas", true, 0)]);
    }

    #[test]
    fn the_preview_shows_what_is_on_the_server() {
        let Some((dir, remote, root)) = there() else { return };
        fs::write(dir.0.join("a.R"), "x <- 1\r\n").unwrap();
        fs::write(dir.0.join("long.csv"), "1,2\n".repeat(40_000)).unwrap();
        fs::write(dir.0.join("zeros.bin"), [0; 5000]).unwrap();
        let inside = |name: &str| look_inside(&remote, &format!("{root}/{name}"), || false);
        look(&remote, &root, true).unwrap();
        assert!(matches!(inside("a.R"), Preview::Text(t) if t == "x <- 1\n"));
        assert!(matches!(inside("long.csv"), Preview::Text(t) if t.len() == PREVIEW as usize));
        assert!(matches!(inside("zeros.bin"), Preview::Nothing(t) if t.contains("no preview")));
        assert!(matches!(inside("gone"), Preview::Nothing(t) if t == "This cannot be read"));
        assert!(matches!(inside(""), Preview::Folder(names, 3) if names == ["a.R", "long.csv", "zeros.bin"]));
        assert!(matches!(look_inside(&remote, "/", || true), Preview::Nothing(t) if t.is_empty()));
    }

    #[test]
    fn drives_on_the_network_have_a_place_of_their_own() {
        let linux = r"/home/ana
sysfs /sys sysfs rw 0 0
proc /proc proc rw 0 0
/dev/sda2 / ext4 rw 0 0
/dev/sda1 /boot/efi vfat rw 0 0
/dev/sdb1 /scratch xfs rw 0 0
/dev/loop1 /snap/core/1 squashfs ro 0 0
tmpfs /run/user/1000 tmpfs rw 0 0
systemd-1 /proc/sys/fs/binfmt_misc autofs rw 0 0
nas01:/export/data /data nfs4 rw,vers=4.2 0 0
nas01:/export/data /data nfs4 rw,vers=4.2 0 0
//files/flu\040counts /mnt/flu\040counts cifs rw 0 0
//files/archive /mnt/old/archive cifs rw 0 0
/etc/auto.net /net autofs rw 0 0
nas02:/archive /net/nas02/archive nfs rw 0 0
gvfsd-fuse /home/ana/.gvfs fuse.gvfsd-fuse rw 0 0
lab:/x /home/ana/lab fuse.sshfs rw 0 0
nas01:/home/ana /home/ana nfs4 rw 0 0
nas01:/home/bo /home/bo nfs4 rw 0 0
";
        let list = |said: &str| places(said).into_iter().map(|p| format!("{} {}", p.name, p.path)).collect::<Vec<_>>();
        assert_eq!(list(linux), [
            "Home /home/ana", "All Folders /", "data /data", "lab /home/ana/lab", "bo /home/bo", "flu counts /mnt/flu counts", "mnt/old/archive /mnt/old/archive", "net /net", "net/nas02/archive /net/nas02/archive", "scratch /scratch",
        ].map(str::to_owned).into_iter().collect::<Vec<_>>());
        // A server where everybody has a home on the network.
        let many: String = (0..30).map(|i| format!("nas01:/home/u{i} /home/u{i} nfs4 rw 0 0\n")).collect();
        assert!(!list(&format!("{linux}{many}")).iter().any(|p| p.contains("/home/u") || p.contains("/home/bo")));
        let mac = "/Users/ana\n/dev/disk3s1 on / (apfs, sealed, local)\n//ana@files/flu%20data on /Volumes/flu data (smbfs, nodev, nosuid)\nnas:/data on /data type nfs4 (rw)\n";
        assert_eq!(list(mac), ["Home /Users/ana", "All Folders /", "flu data /Volumes/flu data", "data /data"].map(str::to_owned));
        assert_eq!(list("/root\n"), ["Home /root", "All Folders /"].map(str::to_owned));
        let Some((_dir, remote, _)) = there() else { return };
        remote.connect(&std::sync::atomic::AtomicBool::new(false)).unwrap();
        let said = ask(&remote, &Wish { text: DRIVES, words: &[], seconds: 5, most: 1 << 20, slow: false, asks: false }).unwrap();
        assert!(places(&String::from_utf8_lossy(&said.body)).len() > 1);
    }

    #[test]
    fn new_folders_and_names_on_a_server_can_be_taken_back() {
        let Some((dir, remote, root)) = there() else { return };
        fs::write(dir.0.join("plan é.md"), "one").unwrap();
        fs::write(dir.0.join("other.md"), "two").unwrap();
        let (first, _) = work(&remote, Work::NewFolder { parent: root.clone() });
        let (second, error) = work(&remote, Work::NewFolder { parent: root.clone() });
        assert_eq!((first, second.clone(), error), (Some(Done::Made(format!("{root}/New Folder"))), Some(Done::Made(format!("{root}/New Folder 2"))), None));
        assert_eq!(work(&remote, Work::Undo(second.unwrap())).1, None);
        assert!(dir.0.join("New Folder").is_dir() && !dir.0.join("New Folder 2").exists());
        fs::write(dir.0.join("New Folder/a"), "").unwrap();
        assert!(work(&remote, Work::Undo(Done::Made(format!("{root}/New Folder")))).1.unwrap().contains("isn't empty any more"));

        let rename = |to: &str| work(&remote, Work::Rename { path: format!("{root}/plan é.md"), name: to.into() });
        assert_eq!(rename("other.md").1.unwrap(), "There is something called other.md already");
        assert!(rename("a/b").1.unwrap().starts_with("A name cannot contain"));
        let (done, error) = rename("it's new.md");
        assert_eq!((error, fs::read_to_string(dir.0.join("it's new.md")).unwrap().as_str()), (None, "one"));
        work(&remote, Work::Undo(done.unwrap()));
        assert!(dir.0.join("plan é.md").exists() && !dir.0.join("it's new.md").exists());
        assert!(work(&remote, Work::Rename { path: format!("{root}/gone"), name: "x".into() }).1.unwrap().starts_with("Could not rename gone"));
        // Nothing is deleted, moved elsewhere or copied.
        for work in [Work::Bin(vec![format!("{root}/other.md")]), Work::Copy { from: vec![format!("{root}/other.md")], to: root.clone() }] {
            assert!(super::work(&remote, work).1.unwrap().contains("Use a terminal"));
        }
        assert_eq!(fs::read_to_string(dir.0.join("other.md")).unwrap(), "two");
        assert_eq!(moved("/a/b/c.txt", "/a/b", "/x").as_deref(), Some("/x/c.txt"));
        assert_eq!((moved("/a/b", "/a/b", "/x").as_deref(), moved("/a/bc", "/a/b", "/x")), (Some("/x"), None));
    }
}
