//! Finds text in a file or in the whole project, and replaces it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::Context;
use regex::{Captures, Regex, RegexBuilder};

use crate::app::{App, Event};
use crate::document::Document;
use crate::editing::Hit;
use crate::editor;
use crate::explorer::{name_of, within};
use crate::lsp::Spot;
use crate::machine::{Expect, Machine, Stamp};
use crate::skip::{Known, Seen, Skips, Version, Wanted};

/// A search that finds more than this says so and stops.
const MOST: usize = 5_000;
/// How much of a long line to show.
const EXCERPT: usize = 200;
/// Wait this long after the last letter.
const PAUSE: Duration = Duration::from_millis(250);

/// What to look for.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Query {
    pub text: String,
    /// Large and small letters are different.
    pub case: bool,
    /// Only whole words.
    pub words: bool,
    /// The text is a regular expression.
    pub pattern: bool,
}

impl Query {
    /// `None` if there is nothing to look for. The error says what is wrong with a pattern.
    pub fn finder(&self) -> Result<Option<Finder>, String> {
        if self.text.is_empty() {
            return Ok(None);
        }
        let mut wanted = if self.pattern { self.text.clone() } else { regex::escape(&self.text) };
        if self.words {
            wanted = format!(r"\b{{start-half}}(?:{wanted})\b{{end-half}}");
        }
        let regex = RegexBuilder::new(&wanted).case_insensitive(!self.case).size_limit(4 << 20).build();
        regex.map(|regex| Some(Finder { regex, pattern: self.pattern })).map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => "This pattern is too large".into(),
            // The last line of the explanation has the reason, the ones before it draw an arrow.
            e => format!("Not a valid pattern: {}", e.to_string().lines().last().unwrap_or_default().trim_start_matches("error: ")),
        })
    }
}

#[derive(Clone)]
pub struct Finder {
    regex: Regex,
    pattern: bool,
}

impl Finder {
    /// Every occurrence. Each one is within a line.
    pub fn find(&self, text: &str) -> Vec<Hit> {
        let mut hits = Vec::new();
        let mut line_char = 0;
        for (line, content) in text.split('\n').enumerate() {
            // Counting on from the last one keeps long lines fast.
            let (mut byte, mut col) = (0, 0);
            for m in self.regex.find_iter(content).filter(|m| !m.is_empty()) {
                col += content[byte..m.start()].chars().count();
                let end = col + m.as_str().chars().count();
                hits.push(Hit { line, cols: col..end, chars: line_char + col..line_char + end });
                (byte, col) = (m.end(), end);
            }
            line_char += content.chars().count() + 1;
        }
        hits
    }

    /// Replace every occurrence. Returns the new text and how many there were.
    pub fn replace_all(&self, text: &str, with: &str) -> (String, usize) {
        let mut out = String::with_capacity(text.len());
        let mut count = 0;
        for (i, content) in text.split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let mut from = 0;
            for found in self.regex.captures_iter(content) {
                let all = found.get_match();
                if all.is_empty() {
                    continue;
                }
                out.push_str(&content[from..all.start()]);
                self.expand(&found, with, &mut out);
                from = all.end();
                count += 1;
            }
            out.push_str(&content[from..]);
        }
        (out, count)
    }

    /// What takes the place of one occurrence.
    pub fn replacement(&self, text: &str, hit: &Hit, with: &str) -> Option<String> {
        let line = text.split('\n').nth(hit.line)?;
        let found = self.regex.captures_iter(line).find(|c| line[..c.get_match().start()].chars().count() == hit.cols.start && !c.get_match().is_empty())?;
        let mut out = String::new();
        self.expand(&found, with, &mut out);
        Some(out)
    }

    /// `$1` stands for the first group of a pattern. In plain text it means nothing special.
    fn expand(&self, found: &Captures<'_>, with: &str, out: &mut String) {
        if self.pattern { found.expand(with, out) } else { out.push_str(with) }
    }
}

// ---- The whole project

/// The page that searches every file.
#[derive(Default)]
pub struct Search {
    pub shown: bool,
    pub focus: bool,
    pub query: Query,
    pub with: String,
    pub replacing: bool,
    /// Look in all projects on this computer. Nothing can be replaced there.
    pub everywhere: bool,
    pub found: Vec<InFile>,
    /// Files whose lines are folded away.
    pub closed: HashSet<String>,
    /// Files that stay as they are when the rest is changed.
    pub spared: HashSet<String>,
    pub trouble: Option<String>,
    /// There are more places than fit here.
    pub limited: bool,
    /// What `found` was made from.
    pub answered: Option<Query>,
    /// These are the uses of a name, and not every place where it is written.
    pub uses: bool,
    /// The query that is being typed, and since when.
    waiting: Option<(Query, Instant)>,
    asked: Option<Query>,
    latest: Arc<AtomicU64>,
    /// The search that `found` is from, as long as only some projects have answered.
    partly: Option<u64>,
    skips: Skips,
    /// What the last change replaced, so that it can be taken back.
    pub before: Vec<Before>,
    pub working: bool,
}

impl Search {
    /// What is known about files is the same for every project.
    pub fn share_with(&mut self, other: &Self) {
        self.skips = other.skips.clone();
    }
}

/// A project that was searched.
#[derive(Debug, PartialEq)]
pub struct Home {
    pub root: String,
    pub name: String,
}

/// What one file has.
#[derive(Clone, Debug, PartialEq)]
pub struct InFile {
    /// Only if all projects were searched.
    pub home: Option<Arc<Home>>,
    /// The path below the project, with forward slashes.
    pub name: String,
    pub lines: Vec<Line>,
    pub count: usize,
}

impl InFile {
    /// Tells it apart from files of other projects.
    pub fn key(&self) -> String {
        self.home.as_ref().map_or_else(|| self.name.clone(), |h| Machine::Local.join(&h.root, &self.name))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub line: usize,
    /// The line, or the part of it with the first hit.
    pub text: String,
    /// In bytes of `text`.
    pub marks: Vec<Range<usize>>,
    /// The first hit in characters of the whole line.
    pub cols: Range<usize>,
}

/// A file as it was before something was replaced in it.
pub struct Before {
    path: String,
    bytes: Vec<u8>,
    /// How it was left. If it is different by now, somebody else changed it.
    stamp: Stamp,
}

impl Before {
    pub fn path(&self) -> &str {
        &self.path
    }
}

pub enum Happened {
    /// One of several projects is done.
    Partly { ticket: u64, found: Vec<InFile> },
    Found { ticket: u64, query: Query, found: Vec<InFile>, limited: bool },
    Replaced { before: Vec<Before>, places: usize, trouble: Vec<String> },
    Restored { files: usize, trouble: Vec<String> },
}

impl App {
    pub fn show_search(&mut self, replacing: bool) {
        // What is selected is probably what somebody wants to look for.
        let picked = self.active_doc().filter(|d| !d.cursor.is_empty()).map(|d| d.text.chars().skip(d.cursor.start).take(d.cursor.len()).collect::<String>());
        self.front();
        self.search.shown = true;
        self.search.focus = true;
        self.search.replacing |= replacing;
        if replacing {
            self.search_in(false);
        } else if self.workspace.is_none() {
            self.search_in(true);
        }
        if let Some(picked) = picked.filter(|p| !p.contains('\n')) {
            self.search.query.text = picked;
        }
        // Files may have changed since the last time.
        self.search.asked = None;
    }

    /// Search this project, or all of them.
    pub fn search_in(&mut self, everywhere: bool) {
        if self.search.everywhere == everywhere {
            return;
        }
        let search = &mut self.search;
        // An answer that is still on its way is about something else.
        search.latest.fetch_add(1, Ordering::Relaxed);
        (search.everywhere, search.asked, search.answered, search.uses, search.limited) = (everywhere, None, None, false, false);
        search.replacing &= !everywhere;
        search.found.clear();
        search.closed.clear();
    }

    /// Whether there are other projects to look in. A server cannot be searched together with this computer.
    pub fn can_search_everywhere(&self) -> bool {
        self.workspace.as_ref().is_none_or(|w| w.machine.is_local())
    }

    /// The projects to search, the open one first and those on a network drive last.
    pub fn searched_projects(&self) -> Vec<String> {
        let open = self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone());
        let mut out: Vec<String> = open.iter().cloned().collect();
        let mut others: Vec<String> = self.known_projects().into_iter().filter(|p| !open.as_ref().is_some_and(|o| crate::memory::same_path(o, p))).collect();
        others.sort_by_cached_key(|p| crate::places::is_far(p));
        out.append(&mut others);
        out
    }

    /// Show the uses of a name, which somebody else has found.
    pub fn show_found(&mut self, name: String, found: Vec<InFile>) {
        self.front();
        let query = Query { text: name, case: true, words: true, pattern: false };
        self.search.latest.fetch_add(1, Ordering::Relaxed);
        let search = &mut self.search;
        (search.shown, search.focus, search.replacing, search.uses, search.limited, search.everywhere) = (true, true, false, true, false, false);
        (search.query, search.asked, search.answered, search.found, search.trouble) = (query.clone(), Some(query.clone()), Some(query), found, None);
        self.search.closed.clear();
    }

    /// Search as soon as nobody types any more.
    pub fn follow_search(&mut self, ctx: &Context) {
        if !self.search.shown || self.search.working {
            return;
        }
        let query = self.search.query.clone();
        if self.search.asked.as_ref() == Some(&query) {
            return;
        }
        let since = match &self.search.waiting {
            Some((waiting, since)) if *waiting == query => *since,
            // The first search does not have to wait.
            _ if self.search.asked.is_none() => Instant::now().checked_sub(PAUSE).unwrap_or_else(Instant::now),
            _ => Instant::now(),
        };
        self.search.waiting = Some((query.clone(), since));
        if since.elapsed() < PAUSE {
            return ctx.request_repaint_after(PAUSE.saturating_sub(since.elapsed()));
        }
        self.search_now(ctx, query);
    }

    /// Whether an answer is still to come.
    pub fn search_is_busy(&self) -> bool {
        self.search.shown && (self.search.working || self.search.answered.as_ref() != Some(&self.search.query))
    }

    fn search_now(&mut self, ctx: &Context, query: Query) {
        self.search.asked = Some(query.clone());
        self.search.uses = false;
        let ticket = self.search.latest.fetch_add(1, Ordering::Relaxed) + 1;
        let finder = match query.finder() {
            Ok(finder) => {
                self.search.trouble = None;
                finder
            }
            Err(e) => {
                self.search.trouble = Some(e);
                None
            }
        };
        let (latest, skips) = (self.search.latest.clone(), self.search.skips.clone());
        let stale = move || latest.load(Ordering::Relaxed) != ticket;
        if self.search.everywhere && let Some(finder) = &finder {
            let unsaved = self.all_docs().filter(|d| d.dirty && d.machine.is_local());
            let open: Vec<(String, String)> = unsaved.filter_map(|d| Some((d.path.clone()?, d.text.clone()))).collect();
            let (projects, post, finder) = (self.searched_projects(), self.posting(ctx), finder.clone());
            return self.job(ctx, move || {
                let (found, limited) = look_everywhere(&skips, projects, &finder, &query, &open, &stale, |found| _ = post(Event::Search(Happened::Partly { ticket, found })));
                Event::Search(Happened::Found { ticket, query, found, limited })
            });
        }
        let place = self.workspace.as_ref().map(|w| (w.machine.clone(), w.root.clone()));
        let (Some(finder), Some((machine, root))) = (finder, place) else {
            self.search.found.clear();
            self.search.answered = Some(query);
            return;
        };
        // What is on the page counts, also if it is not saved yet.
        let open: HashMap<String, String> = self.all_docs().filter(|d| d.dirty && d.machine.same(&machine)).filter_map(|d| Some((machine.relative(&root, d.path.as_ref()?)?, d.text.clone()))).collect();
        self.job(ctx, move || {
            let place = Place { machine: &machine, root: &root, without: &[] };
            let (found, limited) = look_through(&skips, &place, &finder, &query, &open, MOST, &stale);
            Event::Search(Happened::Found { ticket, query, found, limited })
        });
    }

    pub fn search_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Partly { ticket, mut found } => {
                if self.search.latest.load(Ordering::Relaxed) == ticket {
                    if self.search.partly.replace(ticket) != Some(ticket) {
                        self.search.found.clear();
                    }
                    self.search.found.append(&mut found);
                }
            }
            Happened::Found { ticket, query, found, limited } => {
                if self.search.latest.load(Ordering::Relaxed) == ticket {
                    (self.search.found, self.search.limited, self.search.answered) = (found, limited, Some(query));
                }
            }
            Happened::Replaced { before, places, trouble } => {
                self.search.working = false;
                self.search.asked = None;
                let files = before.len();
                self.search.before = before;
                self.after_files_changed(ctx);
                match trouble.first() {
                    Some(first) => self.fail(ctx, format!("{first}{}", if trouble.len() > 1 { format!(" The same happened to {} more.", trouble.len() - 1) } else { String::new() })),
                    None => self.tell(ctx, format!("Replaced {} in {}", number(places, "place"), number(files.max(1), "file"))),
                }
            }
            Happened::Restored { files, trouble } => {
                self.search.working = false;
                self.search.asked = None;
                self.after_files_changed(ctx);
                match trouble.first() {
                    Some(first) => self.fail(ctx, first.clone()),
                    None => self.tell(ctx, format!("{} as before", number(files, "file"))),
                }
            }
        }
    }

    fn after_files_changed(&mut self, ctx: &Context) {
        let open: Vec<u64> = self.docs.iter().map(|d| d.id).collect();
        for id in open {
            self.follow_disk(ctx, id);
        }
        self.look_at_git(ctx);
    }

    /// The files that a replacement would change, and the places in them.
    pub fn to_replace(&self) -> (usize, usize) {
        let files = self.search.found.iter().filter(|f| !self.search.spared.contains(&f.name));
        files.fold((0, 0), |(files, places), f| (files + 1, places + f.count))
    }

    /// Replace in every file that has a tick. Open ones change on the page, the others on disk.
    pub fn replace_everywhere(&mut self, ctx: &Context) {
        let Some((machine, root)) = self.workspace.as_ref().map(|w| (w.machine.clone(), w.root.clone())) else { return };
        // Never something other than what is on show.
        if self.search_is_busy() || self.search.limited || self.search.everywhere {
            return;
        }
        let Ok(Some(finder)) = self.search.query.finder() else { return };
        let with = self.search.with.clone();
        let names: Vec<String> = self.search.found.iter().map(|f| f.name.clone()).filter(|n| !self.search.spared.contains(n)).collect();
        let mut places = 0;
        let mut closed = Vec::new();
        for name in names {
            let path = machine.join(&root, &name);
            // A page with changes of its own keeps them, and is saved by its owner.
            match self.docs.iter_mut().find(|d| d.dirty && d.machine.same(&machine) && d.path.as_ref() == Some(&path)) {
                Some(doc) => {
                    let (text, count) = finder.replace_all(&doc.text, &with);
                    let cursor = doc.cursor.start..doc.cursor.start;
                    editor::change(ctx, doc, text, cursor);
                    places += count;
                }
                None => closed.push((name, path)),
            }
        }
        self.search.working = true;
        self.job(ctx, move || {
            let (mut before, mut trouble) = (Vec::new(), Vec::new());
            for (name, path) in closed {
                match replace_in(&machine, &path, &finder, &with) {
                    Ok((0, _)) => {}
                    Ok((count, old)) => {
                        places += count;
                        before.push(old);
                    }
                    Err(e) => trouble.push(format!("{name} stayed as it was: {e}.")),
                }
            }
            Event::Search(Happened::Replaced { before, places, trouble })
        });
    }

    /// Bring the files back that the last replacement changed.
    pub fn take_back_replacement(&mut self, ctx: &Context) {
        let Some(machine) = self.workspace.as_ref().map(|w| w.machine.clone()) else { return };
        let before = std::mem::take(&mut self.search.before);
        self.search.working = true;
        self.job(ctx, move || {
            let mut trouble = Vec::new();
            let mut files = 0;
            for old in before {
                match machine.write(&old.path, &old.bytes, &Expect::Version(old.stamp)) {
                    Ok(_) => files += 1,
                    Err(_) => trouble.push(format!("{} has other changes by now, so it stays as it is", crate::document::file_name(&old.path))),
                }
            }
            Event::Search(Happened::Restored { files, trouble })
        });
    }
}

pub fn number(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn replace_in(machine: &Machine, path: &str, finder: &Finder, with: &str) -> Result<(usize, Before), String> {
    let mut count = 0;
    let before = change_file(machine, path, |text| {
        let (new, places) = finder.replace_all(text, with);
        count = places;
        new
    })?;
    Ok((count, before))
}

/// Change the text of a file that is not open. Returns what it was before.
pub fn change_file(machine: &Machine, path: &str, change: impl FnOnce(&str) -> String) -> Result<Before, String> {
    let (bytes, stamp) = machine.read(path)?;
    let mut doc = Document::load(0, machine.clone(), path.to_owned(), bytes.clone(), stamp.clone())?;
    let text = change(&doc.text);
    if text == doc.text {
        return Ok(Before { path: path.to_owned(), bytes, stamp });
    }
    doc.text = text;
    let stamp = machine.write(path, &doc.encode(), &Expect::Version(stamp)).map_err(|f| match f {
        crate::machine::Fault::Changed => "another program is changing it".to_owned(),
        crate::machine::Fault::Exists => "it is in the way".to_owned(),
        crate::machine::Fault::Other(e) => e,
    })?;
    Ok(Before { path: path.to_owned(), bytes, stamp })
}

/// Search one project after the other. `open` has pages that are not saved yet, by their full paths.
/// `partly` gets what each project has as soon as it is known, so that nobody has to wait for a slow drive.
fn look_everywhere(skips: &Skips, projects: Vec<String>, finder: &Finder, query: &Query, open: &[(String, String)], stale: &(dyn Fn() -> bool + Sync), mut partly: impl FnMut(Vec<InFile>)) -> (Vec<InFile>, bool) {
    let mut all: Vec<InFile> = Vec::new();
    for root in &projects {
        let room = MOST - all.iter().map(|f| f.lines.len()).sum::<usize>();
        if stale() || !Path::new(root).is_dir() {
            continue;
        }
        // A project inside another one is searched by itself.
        let inner: Vec<String> = projects.iter().filter(|p| *p != root && within(root, p)).filter_map(|p| Some(Machine::Local.relative(root, p)? + "/")).filter(|p| p != "/").collect();
        let open = open.iter().filter_map(|(path, text)| Some((Machine::Local.relative(root, path)?, text.clone()))).collect();
        let (mut found, limited) = look_through(skips, &Place { machine: &Machine::Local, root, without: &inner }, finder, query, &open, room, stale);
        let home = Arc::new(Home { root: root.clone(), name: name_of(root).to_owned() });
        found.iter_mut().for_each(|f| f.home = Some(home.clone()));
        if !found.is_empty() {
            partly(found.clone());
        }
        all.append(&mut found);
        if limited {
            return (all, true);
        }
    }
    (all, false)
}

/// Where to look.
struct Place<'a> {
    machine: &'a Machine,
    root: &'a str,
    /// Folders in it that do not count, each with a slash at the end.
    without: &'a [String],
}

/// Search all files of a folder with several threads, up to `most` places. `stale` says when nobody wants the answer any more.
fn look_through(skips: &Skips, place: &Place<'_>, finder: &Finder, query: &Query, open: &HashMap<String, String>, most: usize, stale: &(dyn Fn() -> bool + Sync)) -> (Vec<InFile>, bool) {
    let Place { machine, root, without } = *place;
    // On a network drive a folder tells about all of its files at once, and asking for each one takes long.
    let far = machine.is_local() && crate::places::is_far(root);
    let (names, versions): (Vec<String>, Vec<Option<Version>>) = if machine.is_local() {
        let here = crate::machine::listed(root).filter(|(name, _)| !without.iter().any(|w| name.starts_with(w)));
        here.map(|(name, e)| (name, if far { e.metadata().ok().and_then(|m| Version::of(&m)) } else { None })).unzip()
    } else {
        machine.searchable(root, &query.text, query.pattern).unwrap_or_default().into_iter().map(|name| (name, None)).unzip()
    };
    let known = skips.of(root);
    let wanted = if query.pattern { Wanted::unknown() } else { Wanted::text(&query.text) };
    let learned = Mutex::new(Vec::new());
    let (next, total) = (AtomicUsize::new(0), AtomicUsize::new(0));
    // A server answers one question at a time.
    let threads = if machine.is_local() { std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2)).min(8) } else { 1 };
    let mut found: Vec<InFile> = std::thread::scope(|scope| {
        let work = || {
            let (mut out, mut new, mut seen) = (Vec::new(), Vec::new(), Seen::default());
            loop {
                let at = next.fetch_add(1, Ordering::Relaxed);
                let Some(name) = names.get(at) else { break };
                if stale() || total.load(Ordering::Relaxed) > most {
                    break;
                }
                let text = match open.get(name) {
                    Some(text) => text.clone(),
                    None => {
                        let path = machine.join(root, name);
                        let version = versions[at].or_else(|| std::fs::metadata(&path).ok().filter(|_| machine.is_local()).and_then(|m| Version::of(&m)));
                        let before = version.and_then(|v| known.get(name).filter(|k| k.is(v)));
                        if before.zip(version).is_some_and(|(k, v)| k.rules_out(v, &wanted)) {
                            continue;
                        }
                        let Ok((bytes, _)) = machine.read(&path) else { continue };
                        let text = String::from_utf8(bytes).ok().filter(|t| !t.contains('\0')).map(|t| crate::notebook::as_page(name, t.replace("\r\n", "\n")));
                        if before.is_none() {
                            new.extend(version.and_then(|v| Known::new(v, text.as_deref(), &mut seen)).map(|k| (name.clone(), k)));
                        }
                        let Some(text) = text else { continue };
                        text
                    }
                };
                let lines = lines_with(&text, finder);
                if !lines.is_empty() {
                    let count = lines.iter().map(|l| l.1).sum();
                    total.fetch_add(count, Ordering::Relaxed);
                    out.push(InFile { home: None, name: name.clone(), lines: lines.into_iter().map(|l| l.0).collect(), count });
                }
            }
            learned.lock().unwrap().append(&mut new);
            out
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    skips.learn(root, &names, learned.into_inner().unwrap_or_default());
    // Files beside each other in a folder stay together, and code at the top comes first.
    found.sort_by_cached_key(|f| (f.name.rsplit_once('/').map(|(folder, _)| folder.to_lowercase()), f.name.to_lowercase()));
    let limited = total.load(Ordering::Relaxed) > most;
    let mut left = most;
    found.retain_mut(|f| {
        f.lines.truncate(left);
        left -= f.lines.len();
        !f.lines.is_empty()
    });
    (found, limited)
}

/// The lines with something in them, and how often.
fn lines_with(text: &str, finder: &Finder) -> Vec<(Line, usize)> {
    let mut out = Vec::new();
    for (line, content) in text.split('\n').enumerate() {
        let hits: Vec<Range<usize>> = finder.regex.find_iter(content).filter(|m| !m.is_empty()).map(|m| m.range()).collect();
        if !hits.is_empty() {
            out.push((excerpt(line, content, &hits), hits.len()));
        }
    }
    out
}

/// A line, and what was found in it. There has to be at least one hit, in bytes of the line.
fn excerpt(line: usize, content: &str, hits: &[Range<usize>]) -> Line {
    let first = &hits[0];
    let start = content[..first.start].chars().count();
    let cols = start..start + content[first.clone()].chars().count();
    // Spaces in front say nothing here. In a very long line, begin shortly before the first hit.
    let indent = content.len() - content.trim_start().len();
    let mut from = indent.min(first.start);
    if first.start - from > EXCERPT / 2 {
        from = content.floor_char_boundary(first.start - EXCERPT / 4);
        // Rather begin with a whole word, unless words are very long here.
        from += content[from..first.start].find(' ').filter(|space| *space < EXCERPT / 8).map_or(0, |space| space + 1);
    }
    let to = content.floor_char_boundary((from + EXCERPT * 2).min(content.len()));
    let marks = hits.iter().filter(|h| h.start >= from && h.end <= to).map(|h| h.start - from..h.end - from).collect();
    Line { line, text: content[from..to].to_owned(), marks, cols }
}

/// What a file has at these places: lines, and columns counted in UTF-16.
pub fn lines_at(name: String, text: &str, places: &[(usize, Range<usize>)]) -> InFile {
    let mut places = places.to_vec();
    places.sort_by_key(|p| (p.0, p.1.start));
    places.dedup();
    let mut lines = Vec::new();
    for (line, content) in text.split('\n').enumerate() {
        let byte = |col| crate::editing::byte_of(content, Spot { line, col }.col_in(content));
        let hits: Vec<Range<usize>> = places.iter().filter(|p| p.0 == line).map(|p| byte(p.1.start)..byte(p.1.end)).collect();
        if !hits.is_empty() {
            lines.push(excerpt(line, content, &hits));
        }
    }
    InFile { home: None, name, count: places.len(), lines }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finder(text: &str, change: impl Fn(&mut Query)) -> Finder {
        let mut query = Query { text: text.into(), ..Default::default() };
        change(&mut query);
        query.finder().unwrap().unwrap()
    }

    #[test]
    fn hits_report_character_positions() {
        let hits = finder("FOO", |_| {}).find("é Foo\nfoo foo");
        assert_eq!(hits[0], Hit { line: 0, cols: 2..5, chars: 2..5 });
        assert_eq!(hits[2], Hit { line: 1, cols: 4..7, chars: 10..13 });
        assert!(Query::default().finder().unwrap().is_none());
    }

    #[test]
    fn case_words_and_patterns_can_be_asked_for() {
        let text = "Rate rate_2 (rate) crate rate";
        let count = |f: Finder| f.find(text).len();
        assert_eq!(count(finder("rate", |_| {})), 5);
        assert_eq!(count(finder("rate", |q| q.case = true)), 4);
        assert_eq!(count(finder("rate", |q| q.words = true)), 3);
        assert_eq!(count(finder("(rate)", |_| {})), 1, "brackets are only brackets");
        assert_eq!(count(finder("(rate)", |q| q.words = true)), 1);
        assert_eq!(count(finder(r"rate_\d", |q| q.pattern = true)), 1);
        assert_eq!(count(finder("x*", |q| q.pattern = true)), 0, "nothing at all is not a hit");
        let trouble = Query { text: "a(".into(), pattern: true, ..Default::default() }.finder().err().unwrap();
        assert_eq!(trouble, "Not a valid pattern: unclosed group");
    }

    #[test]
    fn replacing_can_use_groups_of_a_pattern_only() {
        let plain = finder("a.b", |_| {});
        assert_eq!(plain.replace_all("a.b axb\nA.B", "$0"), ("$0 axb\n$0".into(), 2));
        let pattern = finder(r"(\w+)\.csv", |q| q.pattern = true);
        assert_eq!(pattern.replace_all("read(flu.csv)", "$1.parquet"), ("read(flu.parquet)".into(), 1));
        let text = "é flu.csv, rsv.csv";
        let hits = pattern.find(text);
        assert_eq!(pattern.replacement(text, &hits[1], "${1}_new"), Some("rsv_new".into()));
    }

    #[test]
    fn a_second_search_finds_the_same_as_the_first() {
        // The program's own code is as good as any.
        let root = env!("CARGO_MANIFEST_DIR").to_owned() + "/src";
        let place = Place { machine: &Machine::Local, root: &root, without: &[] };
        // Without a limit: which files come before it depends on which thread is faster, and this code grows.
        let search = |skips: &Skips, query: &Query| look_through(skips, &place, &query.finder().unwrap().unwrap(), query, &HashMap::new(), usize::MAX, &|| false);
        let used = Skips::default();
        for (text, case, words, pattern) in [("zyzz", false, false, false), ("fn ", false, false, false), ("KELVIN", false, false, false), ("Machine", true, true, false), ("é", false, false, false), ("a", true, true, false), (r"Skips?::\w+\(", false, false, true)] {
            let query = Query { text: text.into(), case, words, pattern };
            assert_eq!(search(&used, &query), search(&Skips::default(), &query), "{text}");
        }
        assert!(used.of(&root).len() > 50);
    }

    #[test]
    fn all_projects_are_searched_one_by_one() {
        let dir = crate::machine::tests::TempDir::new();
        let at = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
        for (name, text) in [("Outer/a.R", "needle"), ("Outer/Inner/b.R", "needle\nneedle"), ("Outer/Innermost/c.R", "needle"), ("Other/d.R", "nothing")] {
            std::fs::create_dir_all(dir.0.join(name).parent().unwrap()).unwrap();
            std::fs::write(dir.0.join(name), text).unwrap();
        }
        let query = Query { text: "needle".into(), ..Default::default() };
        let mut steps = Vec::new();
        let open = [(at("Other/d.R"), "a needle, not saved yet".to_owned())];
        let projects = vec![at("Outer"), at("Gone"), at("Other"), at("Outer/Inner")];
        let (found, limited) = look_everywhere(&Skips::default(), projects, &query.finder().unwrap().unwrap(), &query, &open, &|| false, |part| steps.push(part.len()));
        let names: Vec<_> = found.iter().map(|f| (f.home.as_ref().unwrap().name.as_str(), f.name.as_str(), f.count)).collect();
        assert_eq!(names, [("Outer", "a.R", 1), ("Outer", "Innermost/c.R", 1), ("Other", "d.R", 1), ("Inner", "b.R", 2)], "each file once");
        assert_eq!((steps, limited), (vec![2, 1, 1], false));
        assert_eq!(found[3].key(), Machine::Local.join(&at("Outer/Inner"), "b.R"));
    }

    /// How long searches take in the sources of all packages that cargo has downloaded.
    #[test]
    #[ignore = "reads thousands of files, and only prints"]
    fn how_long_searches_take() {
        let home = std::env::var("CARGO_HOME").or(std::env::var("USERPROFILE").map(|h| h + "/.cargo")).unwrap();
        let root = std::fs::read_dir(home + "/registry/src").unwrap().flatten().next().unwrap().path().to_string_lossy().into_owned();
        let time = |what: &str, n: usize, start: Instant| println!("{what}: {n} in {:?}", start.elapsed());
        let skips = Skips::default();
        for round in 1..=2 {
            let start = Instant::now();
            let names = Machine::Local.searchable(&root, "", false).unwrap();
            time(&format!("round {round}, names of files"), names.len(), start);
            let start = Instant::now();
            let size: u64 = names.iter().filter_map(|n| std::fs::metadata(Machine::Local.join(&root, n)).ok()).map(|m| m.len()).sum();
            time("  size and date", size as usize, start);
            for text in ["zyzzyva", "fontconfig", "unsafe impl"] {
                let query = Query { text: text.into(), ..Default::default() };
                let start = Instant::now();
                let place = Place { machine: &Machine::Local, root: &root, without: &[] };
                let (found, _) = look_through(&skips, &place, &query.finder().unwrap().unwrap(), &query, &HashMap::new(), MOST, &|| false);
                time(&format!("  search for {text}, files"), found.len(), start);
            }
        }
    }

    #[test]
    fn long_lines_are_cut_around_the_hit() {
        let text = format!("    short needle\n{}needle{}", "é".repeat(3_000), "x".repeat(3_000));
        let lines = lines_with(&text, &finder("needle", |_| {}));
        assert_eq!((lines[0].0.text.as_str(), &lines[0].0.marks[0]), ("short needle", &(6..12)));
        let long = &lines[1].0;
        assert_eq!((&long.text[long.marks[0].clone()], long.cols.clone()), ("needle", 3_000..3_006));
        assert!(long.text.len() <= EXCERPT * 2);
        let words = lines_with(&("several words ".repeat(20) + "needle"), &finder("needle", |_| {}));
        assert!(words[0].0.text.starts_with("several ") || words[0].0.text.starts_with("words "), "{}", words[0].0.text);
        assert_eq!(&words[0].0.text[words[0].0.marks[0].clone()], "needle");
    }
}
