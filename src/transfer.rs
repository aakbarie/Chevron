//! Upload and download: files on their way between this computer and a project on a server. The sheets for it are in
//! `transfer_view`.
//!
//! A connection of its own carries them, so that a large file holds nothing else up. Each file goes into a temporary one
//! beside its place first, so nobody ever finds half of it, and nothing is replaced unless the user says so.

use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dataflow::{Answer, Flow, To};
use eframe::egui::Context;

use crate::app::{App, Dialog, Event, Pick};
use crate::explorer::{Which, free, name_of};
use crate::folder::{self, Folder};
use crate::machine::{MAX_BYTES, Machine, hidden};
use crate::project::{safe_name, usable};
use crate::ssh::{FIRST, Remote, quote, random_hex};

/// As many files as one look at a folder finds. Then some may be missing.
const MOST: usize = 20_000;
pub const STOPPED: &str = "Stopped.";

/// Runs on a server. Makes the folder `$1`, and in it the files that come in: the name, the size and then exactly so many
/// bytes. `$2` is the name of the temporary file, and `$3` says whether files may be replaced. It prints 0 for a file
/// that is there now, and 2 if another one was there. A file that is replaced keeps its owner and who may read it.
///
/// Only the `head` of GNU leaves what comes after a file for the next one. Others, such as the one of a Mac, take more
/// than they need. So there, pieces are read until the file has its size.
const TAKE: &str = concat!(
    r#"case $(head --version 2>/dev/null) in *"GNU coreutils"*) take() { head -c "$1" > "$2"; };; *) take() { : > "$2" && h=0; "#,
    r#"while [ "$h" -lt "$1" ]; do b=$(($1 - h)); [ "$b" -le 65536 ] || b=65536; dd bs="$b" count=1 2>/dev/null >> "$2" || return 1; "#,
    r#"o=$h; h=$(($(wc -c < "$2"))); [ "$h" -gt "$o" ] || return 1; done; };; esac; "#,
    r#"mkdir -p -- "$1" && cd -- "$1" || exit 1; while IFS= read -r n && IFS= read -r s; do "#,
    r#"case $n in */*) d=${n%/*}/; mkdir -p -- "$d" || exit 1;; *) d=;; esac; t=$d$2; "#,
    r#"if [ "$s" -gt 0 ]; then take "$s" "$t"; else : > "$t"; fi || { rm -f -- "$t"; exit 1; }; "#,
    r#"[ "$(wc -c < "$t")" -eq "$s" ] || { rm -f -- "$t"; echo "cut short" >&2; exit 1; }; "#,
    r#"if [ -d "$n" ]; then r=2; elif [ -e "$n" ] || [ -L "$n" ]; then if [ "$3" = yes ]; then cat < "$t" > "$n"; r=$?; else r=2; fi; "#,
    // Of two people who bring the same file at the same moment, only one may succeed. Some drives have no links.
    r#"elif ln -- "$t" "$n" 2>/dev/null; then r=0; elif [ -e "$n" ]; then r=2; else mv -- "$t" "$n"; r=$?; fi; "#,
    r#"rm -f -- "$t"; [ "$r" -ne 1 ] || exit 1; printf "%s\n" "$r"; done"#,
);

/// Runs on a server. Prints the files that are named line by line in the folder `$1`: a line with `$2` and the size, so
/// many bytes, and `$2` again. A file may have changed in between.
const GIVE: &str = concat!(
    r#"cd -- "$1" || exit 1; while IFS= read -r n; do if [ -f "$n" ] && [ -r "$n" ]; then s=$(($(wc -c < "$n"))); "#,
    r#"printf "%s %s\n" "$2" "$s"; [ "$s" -eq 0 ] || head -c "$s" < "$n"; printf "\n%s\n" "$2"; else printf "%s no\n" "$2"; fi; done"#,
);

/// How far it is, in bytes.
#[derive(Default)]
pub struct Progress {
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub stop: AtomicBool,
}

impl Progress {
    fn add(&self, n: usize) {
        self.done.fetch_add(n as u64, Ordering::Relaxed);
    }

    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Between 0 and 1.
    pub fn part(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 { 0.0 } else { (self.done.load(Ordering::Relaxed) as f64 / total as f64).min(1.0) as f32 }
    }
}

/// Files on this computer that the user wants to upload, after a look at them.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Pack {
    /// The folder that all names start in.
    pub from: PathBuf,
    pub files: Vec<(String, u64)>,
    pub data: Vec<String>,
    /// What stays here, and why.
    pub left: Vec<(String, String)>,
}

/// The question before an upload.
#[derive(Clone)]
pub struct Upload {
    /// The project that it is for.
    pub place: Folder,
    /// The folder in that project.
    pub folder: String,
    pub chosen: Vec<String>,
    pub pack: Option<Result<Pack, String>>,
    /// What is in that folder already.
    pub taken: Vec<String>,
    pub trouble: Option<String>,
    /// The files were dropped into the window, so perhaps they should only be opened.
    pub dropped: bool,
}

/// What to do with files that are there already.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Taken {
    Ask,
    Replace,
    KeepBoth,
}

/// Something that is on its way right now.
pub struct Transfer {
    /// Such as “Uploading 3 files to lab”.
    pub label: String,
    pub progress: Arc<Progress>,
}

/// How a download or upload went.
#[derive(Clone, PartialEq, Debug)]
pub struct Arrived {
    pub text: String,
    /// What did not come, and why.
    pub left: Vec<(String, String)>,
    /// Where it is, if that is on this computer.
    pub show: Option<String>,
}

#[derive(Default)]
pub struct Transfers {
    pub running: Option<Transfer>,
    /// The folder for the files that the user is choosing, and the project or folder that it is in.
    to: Option<(Folder, String)>,
    /// The file or folder for which the user is choosing a place.
    wanted: Option<(Folder, String, bool)>,
}

pub enum Happened {
    Packed { chosen: Vec<String>, result: Result<Pack, String> },
    /// Some files are there already, or it did not work. Nothing was changed.
    Back(Box<Upload>),
    Uploaded { place: Folder, folder: String, result: Result<Arrived, String> },
    Downloaded { place: Folder, path: String, result: Result<Arrived, String> },
}

fn files(count: usize) -> String {
    if count == 1 { "1 file".into() } else { format!("{count} files") }
}

/// The place of a file on the server, for the rules and the journal.
fn to_server(remote: &Remote) -> To {
    To::new(dataflow::Kind::Remote, &remote.target)
}

/// Why something is not for the way that the user has in mind.
fn reason(name: &str) -> &'static str {
    if dataflow::sort(name) == dataflow::Sort::Secret { "holds passwords or keys" } else { "your organization's rules" }
}

// ---- Upload

/// Look at what the user chose, all of it from one folder. Whatever may not leave is left out here.
pub fn pack(chosen: &[String], flow: &Flow) -> Result<Pack, String> {
    let from = chosen.first().and_then(|c| Path::new(c).parent()).ok_or("There is nothing to upload.")?.to_owned();
    if chosen.iter().any(|c| Path::new(c).parent() != Some(&from)) {
        return Err("Take files from one folder at a time.".into());
    }
    let mut names = Vec::new();
    for path in chosen {
        let name = name_of(path).to_owned();
        if Path::new(path).is_dir() {
            let inside = Machine::Local.walk(path)?;
            if inside.len() >= MOST {
                return Err(format!("There are more than {MOST} files in {name}. Pack them into one file first, such as a ZIP file."));
            }
            names.extend(inside.into_iter().map(|n| format!("{name}/{n}")));
        } else {
            names.push(name);
        }
    }
    names.sort();
    let mut out = Pack { from, ..Default::default() };
    for name in names {
        let path = out.from.join(&name);
        let meta = match fs::metadata(&path) {
            Ok(meta) if meta.is_file() => meta,
            // A link that leads to a folder, or nowhere.
            Ok(_) => continue,
            Err(e) => {
                out.left.push((name, e.to_string()));
                continue;
            }
        };
        if name.contains(['\n', '\r']) {
            out.left.push((name.replace(['\n', '\r'], " "), "its name has a line break".into()));
            continue;
        }
        let text = (meta.len() <= MAX_BYTES).then(|| fs::read_to_string(&path).ok()).flatten();
        match flow.answer_with(dataflow::Kind::Remote, &name, || text.clone()) {
            Answer::Never => out.left.push((name.clone(), reason(&name).into())),
            _ if text.as_ref().is_some_and(|t| flow.holds_key(t)) => out.left.push((name, "holds a key from Integrations".into())),
            answer => {
                if answer == Answer::Ask {
                    out.data.push(name.clone());
                }
                out.files.push((name, meta.len()));
            }
        }
    }
    if out.files.is_empty() && out.left.is_empty() {
        return Err("There are no files in it.".into());
    }
    Ok(out)
}

/// Names that are free in a folder on a server, for those that are not: "Plan.md", then "Plan 2.md".
fn free_there(place: &Folder, names: &[String], taken: &[String]) -> Result<Vec<String>, String> {
    let taken: HashSet<&String> = taken.iter().collect();
    let mut out: Vec<String> = names.to_vec();
    let mut open: Vec<usize> = (0..names.len()).filter(|i| taken.contains(&names[*i])).collect();
    let mut used: HashSet<String> = names.iter().cloned().collect();
    for number in 2..1_000 {
        if open.is_empty() {
            return Ok(out);
        }
        let tried: Vec<String> = open.iter().map(|i| numbered(&names[*i], number)).collect();
        let there = place.versions(&tried)?;
        open = open.into_iter().zip(tried).filter_map(|(i, name)| {
            if there.contains_key(&name) || !used.insert(name.clone()) {
                return Some(i);
            }
            out[i] = name;
            None
        }).collect();
    }
    Err("There are too many files with the same name.".into())
}

fn numbered(name: &str, number: usize) -> String {
    let file = name_of(name);
    let (stem, ending) = match file.rfind('.').filter(|at| *at > 0) {
        Some(at) => file.split_at(at),
        None => (file, ""),
    };
    format!("{}{stem} {number}{ending}", &name[..name.len() - file.len()])
}

/// What went wrong on the server, for somebody who does not know its programs.
pub fn why(says: &str, host: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|w| says.contains(w));
    if has(&["Permission denied", "Read-only file system", "Operation not permitted"]) && !says.contains("publickey") {
        format!("Your account may not write there on {host}.")
    } else if has(&["No space left", "Disk quota", "quota exceeded"]) {
        format!("There is no room left on {host}.")
    } else if says.trim().is_empty() || has(&["cut short"]) {
        format!("The connection to {host} ended before everything was there.")
    } else {
        says.trim().to_owned()
    }
}

/// Start a script of its own on the server.
fn start(remote: &Remote, script: &str, words: &[&str]) -> Result<(Child, String), String> {
    let mut command = remote.start(FIRST);
    let child = hidden(&mut command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let words: Vec<String> = words.iter().map(|w| quote(w)).collect();
    Ok((child.map_err(|e| format!("Could not start ssh: {e}"))?, format!("set -- {}; {script}\n", words.join(" "))))
}

/// Wait until it is over, or stop it. It gets a moment to take away what is not finished.
fn finish(child: &mut Child, progress: &Progress) -> Result<bool, String> {
    let mut since: Option<Instant> = None;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) => {}
            Err(e) => return Err(e.to_string()),
        }
        if progress.is_stopped() && since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3) {
            _ = child.kill();
            _ = child.wait();
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Copy files to a server. `names` are the names that they get there. Says which ones were not needed, because another
/// one was there first.
fn send(remote: &Remote, folder: &str, from: &Path, names: &[(String, String)], replace: bool, progress: &Progress) -> Result<Vec<String>, String> {
    let part = format!(".chevron-{}.part", random_hex());
    let (mut child, line) = start(remote, TAKE, &[folder, &part, if replace { "yes" } else { "no" }])?;
    let (mut input, output, mut errors) = (child.stdin.take().expect("stdin is piped"), child.stdout.take().expect("stdout is piped"), child.stderr.take().expect("stderr is piped"));
    let (sent, said, says, is_well) = std::thread::scope(|scope| {
        let feeder = scope.spawn(move || -> Result<(), String> {
            let gone = |e: std::io::Error| e.to_string();
            input.write_all(line.as_bytes()).map_err(gone)?;
            let mut bytes = vec![0; 256 * 1024];
            for (name, there) in names {
                let mut file = fs::File::open(from.join(name)).map_err(|e| format!("{name} can't be read: {e}"))?;
                let mut left = file.metadata().map_err(gone)?.len();
                input.write_all(format!("{there}\n{left}\n").as_bytes()).map_err(gone)?;
                while left > 0 {
                    if progress.is_stopped() {
                        return Err(STOPPED.into());
                    }
                    let most = left.min(bytes.len() as u64) as usize;
                    // Ending the connection here makes the server throw away what it has of this file.
                    let n = file.read(&mut bytes[..most]).map_err(|e| format!("{name} can't be read: {e}"))?;
                    if n == 0 {
                        return Err(format!("{name} changed while it was copied. Try again."));
                    }
                    input.write_all(&bytes[..n]).map_err(gone)?;
                    left -= n as u64;
                    progress.add(n);
                }
            }
            Ok(())
        });
        let answers = scope.spawn(move || BufReader::new(output).lines().map_while(Result::ok).filter(|l| matches!(l.as_str(), "0" | "2")).collect::<Vec<_>>());
        let errors = scope.spawn(move || {
            let mut text = Vec::new();
            _ = (&mut errors).take(64 * 1024).read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        let is_well = finish(&mut child, progress);
        (feeder.join(), answers.join().unwrap_or_default(), errors.join().unwrap_or_default(), is_well)
    });
    if progress.is_stopped() {
        return Err(STOPPED.into());
    }
    if !is_well? || said.len() < names.len() {
        // What this computer has to say about its own files is the better reason.
        let own = sent.unwrap_or(Ok(())).err().filter(|e| e.contains("Try again") || e.contains("can't be read"));
        return Err(own.unwrap_or_else(|| why(&says, &remote.target)));
    }
    Ok(names.iter().zip(said).filter(|(_, r)| r == "2").map(|((name, _), _)| name.clone()).collect())
}

/// Upload what was packed. `Err` holds the files that are there already, if nobody has decided about them yet.
pub fn upload(upload: &Upload, pack: &Pack, taken: Taken, flow: &Flow, project: &str, progress: &Progress) -> Result<Result<Arrived, Vec<String>>, String> {
    let remote = upload.place.remote().ok_or("This project is not on a server.")?;
    let folder = upload.place.machine.join(&upload.place.root, &upload.folder);
    let place = Folder::new(upload.place.machine.clone(), folder.clone());
    let names: Vec<String> = pack.files.iter().map(|f| f.0.clone()).collect();
    let there: Vec<String> = match place.versions(&names) {
        Ok(versions) => names.iter().filter(|n| versions.contains_key(*n)).cloned().collect(),
        // The folder is new.
        Err(_) if !upload.place.has(&upload.folder) => Vec::new(),
        Err(e) => return Err(e),
    };
    if taken == Taken::Ask && !there.is_empty() {
        return Ok(Err(there));
    }
    let new = if taken == Taken::KeepBoth { free_there(&place, &names, &there)? } else { names.clone() };
    let to = to_server(remote);
    // The user saw what may hold data before they said yes.
    let cleared = flow.files(&to, project, &pack.from, &names.iter().map(|n| (n.clone(), true)).collect::<Vec<_>>()).map_err(|r| r.why)?;
    let cleared = cleared.deliver(&to).map_err(|r| r.why)?;
    let (from, names) = cleared.parts();
    let pairs: Vec<(String, String)> = names.iter().cloned().zip(new).collect();
    let late = send(remote, &folder, from, &pairs, taken == Taken::Replace, progress)?;
    let count = pairs.len() - late.len();
    let mut left = pack.left.clone();
    left.extend(late.into_iter().map(|name| (name, "another one is there already".into())));
    let what = if count == 1 { name_of(&pairs[0].1).to_owned() } else { files(count) };
    let place = if upload.folder.is_empty() { format!("{project} on {}", remote.target) } else { format!("{} on {}", upload.folder, remote.target) };
    Ok(Ok(Arrived { text: format!("{what} {} in {place} now.", if count == 1 { "is" } else { "are" }), left, show: None }))
}

// ---- Download

/// A name from a server as this computer can have it. It never leads out of the folder.
fn own_name(name: &str) -> PathBuf {
    let parts = name.split('/').filter(|p| !matches!(*p, "" | "."));
    parts.map(|part| if usable(part) { part.to_owned() } else { Some(safe_name(part)).filter(|n| !n.is_empty()).unwrap_or_else(|| "file".into()) }).collect()
}

/// Copy files from a server into a folder here. Says which ones could not be read there.
fn fetch(remote: &Remote, folder: &str, names: &[String], into: &Path, progress: &Progress) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let mark = random_hex();
    let (mut child, line) = start(remote, GIVE, &[folder, &mark])?;
    let (mut input, output, mut errors) = (child.stdin.take().expect("stdin is piped"), child.stdout.take().expect("stdout is piped"), child.stderr.take().expect("stderr is piped"));
    let part = into.join(format!(".chevron-{}.part", random_hex()));
    let (result, says, is_well) = std::thread::scope(|scope| {
        let list = format!("{line}{}\n", names.join("\n"));
        scope.spawn(move || _ = input.write_all(list.as_bytes()));
        let (mark, part) = (&mark, &part);
        let reader = scope.spawn(move || -> Result<(Vec<PathBuf>, Vec<String>), String> {
            let lost = || String::new();
            let (mut output, mut done, mut missed) = (BufReader::with_capacity(256 * 1024, output), Vec::new(), Vec::new());
            for name in names {
                // The server may greet with something first.
                let size = loop {
                    let mut line = Vec::new();
                    if output.read_until(b'\n', &mut line).map_err(|_| lost())? == 0 {
                        return Err(lost());
                    }
                    if let Some(size) = String::from_utf8_lossy(&line).trim().strip_prefix(mark.as_str()).map(|s| s.trim().to_owned()) {
                        break size;
                    }
                };
                let Ok(size) = size.parse::<u64>() else {
                    missed.push(name.clone());
                    continue;
                };
                let here = |e: std::io::Error| format!("{name} can't be written here: {e}");
                let mut file = fs::File::create(part).map_err(here)?;
                let (mut left, mut bytes) = (size, vec![0; 256 * 1024]);
                while left > 0 {
                    let most = left.min(bytes.len() as u64) as usize;
                    let n = output.read(&mut bytes[..most]).map_err(|_| lost())?;
                    if n == 0 {
                        return Err(lost());
                    }
                    file.write_all(&bytes[..n]).map_err(here)?;
                    left -= n as u64;
                    progress.add(n);
                }
                drop(file);
                let end = format!("\n{mark}\n");
                let mut seen = vec![0; end.len()];
                output.read_exact(&mut seen).map_err(|_| lost())?;
                if seen != end.as_bytes() {
                    return Err(format!("{name} changed while it was copied. Try again."));
                }
                let target = into.join(own_name(name));
                let (parent, last) = (target.parent().unwrap_or(into), target.file_name().unwrap_or_default().to_string_lossy());
                fs::create_dir_all(parent).map_err(here)?;
                let target = free(parent, &last, false);
                crate::places::rename(part, &target).map_err(here)?;
                done.push(target);
            }
            Ok((done, missed))
        });
        let errors = scope.spawn(move || {
            let mut text = Vec::new();
            _ = (&mut errors).take(64 * 1024).read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        // Whoever reads cannot see that it should stop, so the connection ends.
        loop {
            if progress.is_stopped() || reader.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if progress.is_stopped() {
            _ = child.kill();
        }
        let result = reader.join().unwrap_or(Err(String::new()));
        if result.as_ref().is_err_and(|e| !e.is_empty()) {
            // Nobody takes what the server still has to say.
            _ = child.kill();
        }
        let is_well = finish(&mut child, progress);
        (result, errors.join().unwrap_or_default(), is_well)
    });
    _ = fs::remove_file(&part);
    if progress.is_stopped() {
        return Err(STOPPED.into());
    }
    match result {
        Ok(all) if is_well? => Ok(all),
        Err(e) if !e.is_empty() => Err(e),
        _ => Err(why(&says, &remote.target)),
    }
}

/// Download a file, or a folder with everything in it. `path` starts at the top of the project.
pub fn download(place: &Folder, path: &str, is_folder: bool, into: &Path, flow: &Flow, project: &str, progress: &Progress) -> Result<Arrived, String> {
    let remote = place.remote().ok_or("This project is not on a server.")?;
    let (from, names) = if is_folder {
        let from = place.machine.join(&place.root, path);
        let names = place.machine.walk(&from)?;
        if names.len() >= MOST {
            return Err(format!("There are more than {MOST} files in {path}. Pack them into one file on the server first."));
        }
        (Folder::new(place.machine.clone(), from), names)
    } else {
        let (above, name) = path.rsplit_once('/').unwrap_or(("", path));
        (Folder::new(place.machine.clone(), place.machine.join(&place.root, above)), vec![name.to_owned()])
    };
    let versions = from.versions(&names)?;
    let mut left = Vec::new();
    let mut wanted = Vec::new();
    for name in names {
        let Some(size) = versions.get(&name).map(|v| folder::size(v)) else {
            left.push((name, "it can't be found any more".to_owned()));
            continue;
        };
        if flow.answer(dataflow::Kind::Here, &name) == Answer::Never { left.push((name.clone(), reason(&name).into())) } else { wanted.push((name, size)) }
    }
    if wanted.is_empty() {
        return Err(left.first().map_or("There are no files in it.".into(), |(name, why)| format!("{name} stays on {}: {why}.", remote.target)));
    }
    progress.total.store(wanted.iter().map(|w| w.1).sum(), Ordering::Relaxed);
    let to = To::new(dataflow::Kind::Here, format!("This computer, from {}", remote.target));
    let names = flow.others(&to, project, &wanted, true, |_| true).and_then(|c| c.deliver(&to)).map_err(|r| r.why)?;
    let target = if is_folder {
        let name = own_name(name_of(path)).to_string_lossy().into_owned();
        let target = free(into, if name.is_empty() { project } else { &name }, true);
        fs::create_dir(&target).map_err(|e| format!("The folder can't be made here: {e}"))?;
        target
    } else {
        into.to_owned()
    };
    let result = fetch(remote, &from.root, &names, &target, progress);
    if is_folder {
        // Only if it is empty.
        _ = fs::remove_dir(&target);
    }
    let (done, missed) = result?;
    left.extend(missed.into_iter().map(|name| (name, "your account can't read it".into())));
    let show = match &done[..] {
        [] => return Err(left.first().map_or(String::new(), |(name, why)| format!("{name} could not be downloaded: {why}."))),
        [file] if !is_folder => file.clone(),
        _ => target,
    };
    let shown = show.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let text = if is_folder { format!("{shown} is in {} now, with {}.", into.display(), files(done.len())) } else { format!("{shown} is in {} now.", into.display()) };
    Ok(Arrived { text, left, show: Some(show.to_string_lossy().into_owned()) })
}

// ---- In the window

impl App {
    /// The project in front, if it is on a server. Otherwise this says what is missing.
    fn far_place(&mut self, ctx: &Context) -> Option<Folder> {
        let place = self.folder_here().filter(|f| f.remote().is_some());
        if place.is_none() {
            self.tell(ctx, "This is for projects on a server. Open one with Open Folder on a Server… first.");
        }
        place.filter(|_| !self.is_moving(ctx))
    }

    fn is_moving(&mut self, ctx: &Context) -> bool {
        let is = self.transfers.running.is_some();
        if is {
            self.dialog = Some(Dialog::Transfer);
            self.tell(ctx, "Other files are still on their way.");
        }
        is
    }

    /// Ask which files should go to the server. `folder` is a path there.
    pub fn choose_upload(&mut self, ctx: &Context, folder: Option<String>) {
        let Some(place) = self.far_place(ctx) else { return };
        let folder = folder.and_then(|f| place.machine.relative(&place.root, &f)).unwrap_or_default();
        self.transfers.to = Some((place, folder));
        self.pick = Some(Pick::Upload);
    }

    /// The same for any folder on a server.
    pub fn choose_upload_to(&mut self, ctx: &Context, place: Folder) {
        if !self.is_moving(ctx) {
            self.transfers.to = Some((place, String::new()));
            self.pick = Some(Pick::Upload);
        }
    }

    /// The user chose files on this computer.
    pub fn chose_upload(&mut self, ctx: &Context, chosen: Vec<String>) {
        if let Some((place, folder)) = self.transfers.to.take() {
            self.show_upload(ctx, place, chosen, folder, false);
        }
    }

    /// Show what would go to the project.
    pub fn offer_upload(&mut self, ctx: &Context, chosen: Vec<String>, folder: String, dropped: bool) {
        if let Some(place) = self.far_place(ctx) {
            self.show_upload(ctx, place, chosen, folder, dropped);
        }
    }

    /// Show what would go to any folder on a server.
    pub fn offer_upload_to(&mut self, ctx: &Context, place: Folder, chosen: Vec<String>) {
        if !self.is_moving(ctx) {
            self.show_upload(ctx, place, chosen, String::new(), false);
        }
    }

    fn show_upload(&mut self, ctx: &Context, place: Folder, chosen: Vec<String>, folder: String, dropped: bool) {
        if chosen.is_empty() {
            return;
        }
        let flow = self.flow.clone();
        self.dialog = Some(Dialog::Upload(Box::new(Upload { place, folder, chosen: chosen.clone(), pack: None, taken: Vec::new(), trouble: None, dropped })));
        self.job(ctx, move || Event::Transfer(Happened::Packed { result: pack(&chosen, &flow), chosen }));
    }

    /// The user has seen it and said yes.
    pub fn start_upload(&mut self, ctx: &Context, mut asked: Box<Upload>, taken: Taken) {
        let Some(Ok(pack)) = asked.pack.clone() else { return };
        if self.is_moving(ctx) {
            return;
        }
        asked.folder = asked.folder.trim().replace('\\', "/").trim_matches('/').to_owned();
        if asked.folder.split('/').any(|p| p == "..") || asked.folder.chars().any(char::is_control) {
            asked.trouble = Some(format!("The folder has to be inside of {}.", name_of(&asked.place.root)));
            self.dialog = Some(Dialog::Upload(asked));
            return;
        }
        (asked.trouble, asked.taken) = (None, Vec::new());
        let progress = Arc::new(Progress::default());
        progress.total.store(pack.files.iter().map(|f| f.1).sum(), Ordering::Relaxed);
        let host = asked.place.machine.host().unwrap_or_default().to_owned();
        let what = match &pack.files[..] {
            [(name, _)] => name_of(name).to_owned(),
            all => files(all.len()),
        };
        self.transfers.running = Some(Transfer { label: format!("Uploading {what} to {host}"), progress: progress.clone() });
        self.dialog = Some(Dialog::Transfer);
        let (flow, project) = (self.flow.clone(), name_of(&asked.place.root).to_owned());
        self.job(ctx, move || {
            Event::Transfer(match upload(&asked, &pack, taken, &flow, &project, &progress) {
                Ok(Ok(arrived)) => Happened::Uploaded { place: asked.place, folder: asked.folder, result: Ok(arrived) },
                Ok(Err(taken)) => {
                    asked.taken = taken;
                    Happened::Back(asked)
                }
                Err(e) if e == STOPPED => Happened::Uploaded { place: asked.place, folder: asked.folder, result: Err(e) },
                Err(e) => {
                    asked.trouble = Some(e);
                    Happened::Back(asked)
                }
            })
        });
    }

    /// Ask where a file or folder from the server should go.
    pub fn choose_download(&mut self, ctx: &Context, path: &str, is_folder: bool) {
        let Some(place) = self.far_place(ctx) else { return };
        let Some(path) = place.machine.relative(&place.root, path) else {
            return self.tell(ctx, "This file is not in the project.");
        };
        self.transfers.wanted = Some((place, path, is_folder));
        self.pick = Some(Pick::Download);
    }

    /// The same for something in any folder on a server.
    pub fn choose_download_from(&mut self, ctx: &Context, place: Folder, name: String, is_folder: bool) {
        if !self.is_moving(ctx) {
            self.transfers.wanted = Some((place, name, is_folder));
            self.pick = Some(Pick::Download);
        }
    }

    /// The same for the file on show.
    pub fn download_shown(&mut self, ctx: &Context) {
        let Some(place) = self.far_place(ctx) else { return };
        let shown = self.active_doc().filter(|d| d.machine.same(&place.machine)).and_then(|d| Some((d.path.clone()?, d.dirty)));
        match shown {
            Some((_, true)) => self.tell(ctx, "Save this file first."),
            Some((path, false)) => self.choose_download(ctx, &path, false),
            None => self.tell(ctx, "Open a file first. Or right-click one in the list of files."),
        }
    }

    pub fn start_download(&mut self, ctx: &Context, into: Option<String>) {
        let (Some(into), Some((place, path, is_folder))) = (into, self.transfers.wanted.take()) else { return };
        if self.is_moving(ctx) {
            return;
        }
        let progress = Arc::new(Progress::default());
        let project = name_of(&place.root).to_owned();
        let what = if path.is_empty() { project.clone() } else { name_of(&path).to_owned() };
        self.transfers.running = Some(Transfer { label: format!("Downloading {what} from {}", place.machine.host().unwrap_or_default()), progress: progress.clone() });
        self.dialog = Some(Dialog::Transfer);
        let flow = self.flow.clone();
        self.job(ctx, move || {
            let result = download(&place, &path, is_folder, Path::new(&into), &flow, &project, &progress);
            Event::Transfer(Happened::Downloaded { place, path, result })
        });
    }

    pub fn stop_transfer(&mut self) {
        if let Some(transfer) = &self.transfers.running {
            transfer.progress.stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn on_transfer(&mut self, ctx: &Context, happened: Happened) {
        match happened {
            Happened::Packed { chosen, result } => {
                if let Some(Dialog::Upload(upload)) = &mut self.dialog
                    && upload.chosen == chosen
                {
                    upload.pack = Some(result);
                }
            }
            Happened::Back(upload) => {
                self.transfers.running = None;
                self.leaving = false;
                // Whatever else the user is doing comes first.
                if matches!(self.dialog, None | Some(Dialog::Transfer)) {
                    self.dialog = Some(Dialog::Upload(upload));
                } else {
                    self.fail(ctx, upload.trouble.unwrap_or_else(|| "Nothing was uploaded, because some of the files are there already.".into()));
                }
            }
            Happened::Uploaded { place, folder, result } => {
                self.arrived(ctx, result);
                if let Some(room) = self.room_of(&place.machine, &place.root) {
                    self.within(room, |app| app.show_folder(ctx, &place, &folder));
                }
                if self.exploring && self.explorer.is_far() {
                    self.look_by_the_way(ctx, Which::Page);
                }
            }
            Happened::Downloaded { result, .. } => self.arrived(ctx, result),
        }
    }

    fn arrived(&mut self, ctx: &Context, result: Result<Arrived, String>) {
        self.transfers.running = None;
        // Nobody should find out tomorrow that something did not work.
        self.leaving &= result.is_ok();
        self.finish_leaving(ctx);
        let is_seen = matches!(self.dialog, Some(Dialog::Transfer));
        if is_seen {
            self.dialog = None;
        }
        match result {
            Ok(arrived) if is_seen && (arrived.show.is_some() || !arrived.left.is_empty()) => self.dialog = Some(Dialog::Arrived(arrived)),
            Ok(arrived) => self.tell(ctx, arrived.text),
            Err(e) if e == STOPPED => self.tell(ctx, "Stopped. Files that were there by then stay there."),
            Err(e) => self.fail(ctx, e),
        }
    }

    /// Files were dropped into the window. If the project is on a server, or the folder on show in the explorer, they
    /// are probably meant for it.
    pub fn take_dropped(&mut self, ctx: &Context, paths: Vec<String>) {
        if self.dialog.is_none() && self.transfers.running.is_none() {
            if let Some(place) = self.explorer.far_place().filter(|_| self.exploring) {
                return self.show_upload(ctx, place, paths, String::new(), true);
            }
            if self.host().is_some() {
                return self.offer_upload(ctx, paths, String::new(), true);
            }
        }
        paths.into_iter().for_each(|path| self.open_dropped(ctx, path));
    }

    pub fn open_dropped(&mut self, ctx: &Context, path: String) {
        if Path::new(&path).is_dir() { self.open_folder(ctx, path) } else { self.open_here(ctx, path) }
    }

    /// Read a folder of the project again, and open it in the list of files.
    fn show_folder(&mut self, ctx: &Context, place: &Folder, folder: &str) {
        let mut path = place.root.clone();
        self.list(ctx, path.clone());
        for part in folder.split('/').filter(|p| !p.is_empty()) {
            path = place.machine.join(&path, part);
            if let Some(w) = &mut self.workspace {
                w.expanded.insert(path.clone());
            }
            self.list(ctx, path.clone());
        }
        self.find_files(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::{TempDir, machines};

    /// A folder here, and a project on a pretend server.
    fn both() -> Option<(TempDir, TempDir, Folder)> {
        let far = machines().into_iter().nth(1)?;
        let (here, there) = (TempDir::new(), TempDir::new());
        let place = Folder::new(far.clone(), there.on(&far));
        Some((here, there, place))
    }

    fn put(dir: &TempDir, name: &str, text: impl AsRef<[u8]>) -> String {
        let path = dir.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn asked(place: &Folder, folder: &str) -> Upload {
        Upload { place: place.clone(), folder: folder.into(), chosen: Vec::new(), pack: None, taken: Vec::new(), trouble: None, dropped: false }
    }

    fn every_byte() -> Vec<u8> {
        (0..=255).cycle().take(1_500_000).collect()
    }

    fn all_in(dir: &Path) -> Vec<String> {
        let mut names = Machine::Local.walk(&dir.to_string_lossy()).unwrap();
        names.sort();
        names
    }

    #[test]
    fn files_and_folders_go_to_a_server() {
        let Some((here, there, place)) = both() else { return };
        let bytes = every_byte();
        let chosen = [put(&here, "visits é's.csv", &bytes), put(&here, "raw/empty.txt", "")];
        put(&here, "raw/2024/a b.R", "x\r\ny\n");
        put(&here, "raw/.env", "KEY=1");
        put(&here, "raw/keys.R", "k <- 'quiet-river-under-the-bridge'");
        put(&here, "raw/node_modules/a.js", "1");
        let chosen = [chosen[0].clone(), here.0.join("raw").to_string_lossy().into_owned()];
        let flow = Flow::default().with(Arc::new(dataflow::Known::new(|| vec!["quiet-river-under-the-bridge".into()])));
        let pack = pack(&chosen, &flow).unwrap();
        assert_eq!(pack.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["raw/2024/a b.R", "raw/empty.txt", "visits é's.csv"]);
        assert_eq!(pack.data, ["raw/empty.txt", "visits é's.csv"]);
        assert_eq!(pack.left, [("raw/.env".into(), "holds passwords or keys".to_owned()), ("raw/keys.R".into(), "holds a key from Integrations".into())]);
        let progress = Progress::default();
        progress.total.store(pack.files.iter().map(|f| f.1).sum(), Ordering::Relaxed);
        let arrived = upload(&asked(&place, "data/new one"), &pack, Taken::Ask, &flow, "Flu", &progress).unwrap().unwrap();
        assert_eq!((arrived.text.as_str(), arrived.left.len()), ("3 files are in data/new one on test now.", 2));
        assert!((progress.part() - 1.0).abs() < f32::EPSILON);
        let target = there.0.join("data/new one");
        assert_eq!(all_in(&target), ["raw/2024/a b.R", "raw/empty.txt", "visits é's.csv"]);
        assert!(fs::read(target.join("visits é's.csv")).unwrap() == bytes);
        assert_eq!(fs::read(target.join("raw/2024/a b.R")).unwrap(), b"x\r\ny\n");
    }

    #[test]
    fn an_upload_replaces_only_what_the_user_wants() {
        let Some((here, there, place)) = both() else { return };
        let chosen = [put(&here, "a.R", "new"), put(&here, "b.R", "b")];
        for (name, text) in [("a.R", "old"), ("a 2.R", "older")] {
            put(&there, name, text);
        }
        let flow = Flow::default();
        let pack = pack(&chosen, &flow).unwrap();
        let go = |taken| upload(&asked(&place, ""), &pack, taken, &flow, "Flu", &Progress::default()).unwrap();
        assert_eq!(go(Taken::Ask), Err(vec!["a.R".into()]));
        assert!(!there.0.join("b.R").exists(), "nothing happens before the answer");
        assert_eq!(go(Taken::KeepBoth).unwrap().text, "2 files are in Flu on test now.");
        let read = |name: &str| fs::read_to_string(there.0.join(name)).unwrap();
        assert_eq!((read("a.R").as_str(), read("a 2.R").as_str(), read("a 3.R").as_str()), ("old", "older", "new"));
        go(Taken::Replace).unwrap();
        assert_eq!((read("a.R").as_str(), read("b.R").as_str()), ("new", "b"));
        assert_eq!(all_in(&there.0), ["a 2.R", "a 3.R", "a.R", "b.R"], "no parts stay behind");
    }

    #[test]
    fn an_upload_that_fails_leaves_nothing_half_done() {
        let Some((here, there, place)) = both() else { return };
        let flow = Flow::default();
        let pack = pack(&[put(&here, "large.bin", every_byte())], &flow).unwrap();
        put(&there, "blocked", "a file where the folder should be");
        let why = upload(&asked(&place, "blocked"), &pack, Taken::Ask, &flow, "Flu", &Progress::default()).unwrap_err();
        assert!(!why.is_empty());
        let progress = Progress::default();
        progress.stop.store(true, Ordering::Relaxed);
        assert_eq!(upload(&asked(&place, "data"), &pack, Taken::Ask, &flow, "Flu", &progress).unwrap_err(), STOPPED);
        assert_eq!(all_in(&there.0), ["blocked"]);
        let strict = Flow::new(dataflow::Rules::default().stricter(&serde_json::json!({ "ssh": { "data": "never" } })), None);
        assert_eq!(super::pack(&[here.0.join("large.bin").to_string_lossy().into_owned()], &strict).unwrap().left, [("large.bin".into(), "your organization's rules".to_owned())]);
        assert!(upload(&asked(&place, "data"), &pack, Taken::Ask, &strict, "Flu", &Progress::default()).is_err(), "the library has the last word");
    }

    #[test]
    fn files_and_folders_come_from_a_server() {
        let Some((here, there, place)) = both() else { return };
        let bytes = every_byte();
        for (name, content) in [("data/visits é's.csv", &bytes[..]), ("data/empty", b""), ("data/raw/a.R", b"x\r\n"), ("data/.env", b"KEY=1"), ("data/.git/config", b"1")] {
            put(&there, name, content);
        }
        let flow = Flow::default();
        let progress = Progress::default();
        let get = |path: &str, is_folder: bool| download(&place, path, is_folder, &here.0, &flow, "Flu", &progress);
        let first = get("data/visits é's.csv", false).unwrap();
        assert_eq!(first.show.as_deref(), Some(&*here.0.join("visits é's.csv").to_string_lossy()));
        assert!(first.text.starts_with("visits é's.csv is in ") && (progress.part() - 1.0).abs() < f32::EPSILON);
        assert!(fs::read(here.0.join("visits é's.csv")).unwrap() == bytes);
        assert!(get("data/visits é's.csv", false).unwrap().show.unwrap().ends_with("visits é's 2.csv"), "nothing is replaced");
        let all = get("data", true).unwrap();
        assert_eq!(all.left, [("data/.env".rsplit('/').next().unwrap().to_owned(), "holds passwords or keys".to_owned())]);
        assert!(all.text.ends_with("now, with 3 files."), "{}", all.text);
        assert_eq!(all_in(&here.0.join("data")), ["empty", "raw/a.R", "visits é's.csv"]);
        assert!(get("data", true).unwrap().show.unwrap().ends_with("data 2"));
        assert!(get("gone.csv", false).unwrap_err().contains("can't be found"));
        assert_eq!(get("data/.env", false).unwrap_err(), ".env stays on test: holds passwords or keys.");
        progress.stop.store(true, Ordering::Relaxed);
        assert_eq!(get("data", true).unwrap_err(), STOPPED);
        assert!(!here.0.join("data 3").exists() && fs::read_dir(&here.0).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains("chevron")));
    }

    #[test]
    fn a_name_from_a_server_never_leads_out_of_the_folder() {
        for (name, safe) in [("a.csv", "a.csv"), ("raw/a b.csv", "raw/a b.csv"), ("../../.ssh/config", "file/file/.ssh/config"), ("/etc/passwd", "etc/passwd"), ("C:\\Windows\\x", "C--Windows-x"), ("aux.csv", "aux.csv-"), ("a:b/c?.R", "a-b/c-.R")] {
            assert_eq!(own_name(name).to_string_lossy().replace('\\', "/"), safe, "{name}");
        }
    }

    #[test]
    fn the_scripts_stay_on_one_line() {
        assert!(!TAKE.contains('\n') && !GIVE.contains('\n'));
        assert_eq!(numbered("raw/a.b.csv", 2), "raw/a.b 2.csv");
        assert_eq!(numbered(".Rprofile", 3), ".Rprofile 3");
        assert!(why("sh: 1: cannot create x: Permission denied", "lab").contains("may not write"));
        assert!(why("sam@lab: Permission denied (publickey).", "lab").contains("publickey"));
    }
}
