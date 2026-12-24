//! Finds text in a file or in the whole project, and replaces it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::Context;
use regex::{Captures, Regex, RegexBuilder};

use crate::app::{App, Event};
use crate::document::Document;
use crate::editing::Hit;
use crate::editor;
use crate::lsp::Spot;
use crate::machine::{Expect, Machine, Stamp};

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
    /// What the last change replaced, so that it can be taken back.
    pub before: Vec<Before>,
    pub working: bool,
}

/// What one file has.
#[derive(Clone, Debug, PartialEq)]
pub struct InFile {
    /// The path below the project, with forward slashes.
    pub name: String,
    pub lines: Vec<Line>,
    pub count: usize,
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

pub enum Happened {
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
        if let Some(picked) = picked.filter(|p| !p.contains('\n')) {
            self.search.query.text = picked;
        }
        // Files may have changed since the last time.
        self.search.asked = None;
    }

    /// Show the uses of a name, which somebody else has found.
    pub fn show_found(&mut self, name: String, found: Vec<InFile>) {
        self.front();
        let query = Query { text: name, case: true, words: true, pattern: false };
        self.search.latest.fetch_add(1, Ordering::Relaxed);
        let search = &mut self.search;
        (search.shown, search.focus, search.replacing, search.uses, search.limited) = (true, true, false, true, false);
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
        let place = self.workspace.as_ref().map(|w| (w.machine.clone(), w.root.clone()));
        let (Some(finder), Some((machine, root))) = (finder, place) else {
            self.search.found.clear();
            self.search.answered = Some(query);
            return;
        };
        // What is on the page counts, also if it is not saved yet.
        let open: HashMap<String, String> = self.docs.iter().filter(|d| d.dirty && d.machine.same(&machine)).filter_map(|d| Some((machine.relative(&root, d.path.as_ref()?)?, d.text.clone()))).collect();
        let latest = self.search.latest.clone();
        self.job(ctx, move || {
            let (found, limited) = look_through(&machine, &root, &finder, &query, &open, &|| latest.load(Ordering::Relaxed) != ticket);
            Event::Search(Happened::Found { ticket, query, found, limited })
        });
    }

    pub fn search_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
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
        if self.search_is_busy() || self.search.limited {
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

/// Search all files with several threads. `stale` says when nobody wants the answer any more.
fn look_through(machine: &Machine, root: &str, finder: &Finder, query: &Query, open: &HashMap<String, String>, stale: &(dyn Fn() -> bool + Sync)) -> (Vec<InFile>, bool) {
    let names = machine.searchable(root, &query.text, query.pattern).unwrap_or_default();
    let (next, total) = (AtomicUsize::new(0), AtomicUsize::new(0));
    // A server answers one question at a time.
    let threads = if machine.is_local() { std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2)).min(8) } else { 1 };
    let mut found: Vec<InFile> = std::thread::scope(|scope| {
        let work = || {
            let mut out = Vec::new();
            while let Some(name) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                if stale() || total.load(Ordering::Relaxed) > MOST {
                    break;
                }
                let text = match open.get(name) {
                    Some(text) => text.clone(),
                    None => match machine.read(&machine.join(root, name)).ok().and_then(|(bytes, _)| String::from_utf8(bytes).ok()).filter(|t| !t.contains('\0')) {
                        Some(text) => crate::notebook::as_page(name, text.replace("\r\n", "\n")),
                        None => continue,
                    },
                };
                let lines = lines_with(&text, finder);
                if !lines.is_empty() {
                    let count = lines.iter().map(|l| l.1).sum();
                    total.fetch_add(count, Ordering::Relaxed);
                    out.push(InFile { name: name.clone(), lines: lines.into_iter().map(|l| l.0).collect(), count });
                }
            }
            out
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    // Files beside each other in a folder stay together, and code at the top comes first.
    found.sort_by_cached_key(|f| (f.name.rsplit_once('/').map(|(folder, _)| folder.to_lowercase()), f.name.to_lowercase()));
    let limited = total.load(Ordering::Relaxed) > MOST;
    let mut left = MOST;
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
    InFile { name, count: places.len(), lines }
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
    fn long_lines_are_cut_around_the_hit() {
        let text = format!("    short needle\n{}needle{}", "é".repeat(3_000), "x".repeat(3_000));
        let lines = lines_with(&text, &finder("needle", |_| {}));
        assert_eq!((lines[0].0.text.as_str(), &lines[0].0.marks[0]), ("short needle", &(6..12)));
        let long = &lines[1].0;
        assert_eq!((&long.text[long.marks[0].clone()], long.cols.clone()), ("needle", 3_000..3_006));
        assert!(long.text.len() <= EXCERPT * 2);
    }
}
