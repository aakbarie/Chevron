//! Chevron's own explorer: folders and files anywhere on this computer. The same list also takes the place of
//! the system's dialogs for opening and saving.
//!
//! Two rules: the window never waits for a disk, and nothing is ever replaced or deleted for good.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as Atomic};
use std::time::UNIX_EPOCH;

use eframe::egui::{ColorImage, Context, TextureHandle};

use crate::app::{App, Dialog, Event, Pick};
use crate::memory::same_path;
use crate::guide;
use crate::places::{self, BIN, Place};
use crate::project::{safe_name, usable};

/// How much of a file its preview shows.
const PREVIEW: u64 = 64 * 1024;
/// The largest picture to preview, in bytes.
const PICTURE: u64 = 20 * 1024 * 1024;
/// The most results of a search below a folder.
const FOUND: usize = 2_000;

#[derive(Clone, Debug)]
pub struct Item {
    /// Its name, or its path below the folder if it was found by a search.
    pub name: String,
    pub folder: bool,
    pub size: u64,
    /// In seconds since 1970.
    pub changed: i64,
    pub hidden: bool,
    /// The name in lowercase, for sorting and filtering.
    key: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Order {
    #[default]
    Name,
    Changed,
    Size,
}

/// The page, or the sheet that asks for a file or folder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Which {
    Page,
    Sheet,
}

#[derive(Default)]
pub struct Explorer {
    pub folder: String,
    items: Vec<Item>,
    /// What is on show, in order, as places in `items`.
    pub rows: Vec<usize>,
    pub error: Option<String>,
    /// Since when it waits for the disk.
    pub waiting: Option<f64>,
    /// The number of the last request. Answers to earlier ones are ignored.
    ticket: Arc<AtomicU64>,
    /// If the folder does not exist, show the one above it.
    climb: bool,
    back: Vec<String>,
    forward: Vec<String>,
    pub order: Order,
    pub reversed: bool,
    pub hidden: bool,
    pub filter: String,
    /// Look for the filter in all folders below, too.
    pub deep: bool,
    /// What `rows` was made from.
    arranged: Option<(String, Order, bool, bool)>,
    /// The names of the selected items.
    pub chosen: HashSet<String>,
    /// Where the keyboard is, and where a longer selection began.
    pub cursor: Option<String>,
    anchor: Option<String>,
    /// The item that was clicked last, and when.
    pub clicked: Option<(String, f64)>,
    /// Scroll to the cursor in the next frame.
    pub follow: bool,
    /// The item that gets a new name, and what was typed so far.
    pub renaming: Option<(String, String)>,
    /// To select, and perhaps rename, as soon as the folder has been read.
    pub arriving: Option<(Vec<String>, bool)>,
    /// Move the keyboard to the filter.
    pub focus: bool,
    pub previewing: bool,
    pub preview: Option<(String, Preview)>,
}

pub enum Preview {
    Text(String),
    Picture(std::sync::Arc<ColorImage>, Option<TextureHandle>),
    Folder(Vec<String>, usize),
    Nothing(String),
}

/// Asks the user for a file or folder.
pub struct Picker {
    pub pick: Pick,
    /// The project that it is for. Another one may come to the front in the meantime.
    pub room: u64,
    pub explorer: Explorer,
    /// The name to save as.
    pub name: String,
}

/// Something to do with files, in the background.
#[derive(Clone, Debug)]
pub enum Work {
    Copy { from: Vec<String>, to: String },
    Move { from: Vec<String>, to: String },
    Rename { path: String, name: String },
    NewFolder { parent: String },
    Bin(Vec<String>),
    Undo(Done),
}

/// What was done: from where to where.
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    Moved(Vec<(String, String)>),
    Copied(Vec<(String, String)>),
    Made(String),
    Binned(Vec<String>),
}

// ---- Folders

fn read_folder(folder: &str) -> Result<Vec<Item>, String> {
    let entries = fs::read_dir(folder).map_err(|e| if e.kind() == ErrorKind::NotFound { "This folder does not exist any more".into() } else { e.to_string() })?;
    Ok(entries.flatten().filter_map(|e| item(e.file_name().to_string_lossy().into_owned(), &e)).collect())
}

fn item(name: String, entry: &fs::DirEntry) -> Option<Item> {
    let mut meta = entry.metadata().ok()?;
    if meta.is_symlink() {
        // What a link points at matters more than the link.
        meta = fs::metadata(entry.path()).unwrap_or(meta);
    }
    let changed = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs() as i64);
    Some(Item { folder: meta.is_dir(), size: meta.len(), changed, hidden: is_hidden(&name, &meta), key: name.to_lowercase(), name })
}

#[cfg(windows)]
fn is_hidden(name: &str, meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // Hidden, belonging to the system, or Chevron's own notes about who is here.
    meta.file_attributes() & 0x6 != 0 || name == ".chevron"
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _: &fs::Metadata) -> bool {
    name.starts_with('.')
}

/// Every item below a folder with these words in its name. `stopped` ends it early.
fn search(folder: &str, words: &str, stopped: impl Fn() -> bool) -> Vec<Item> {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    let mut out = Vec::new();
    let mut folders = std::collections::VecDeque::from([(Path::new(folder).to_path_buf(), String::new())]);
    while let Some((path, prefix)) = folders.pop_front() {
        if stopped() || out.len() >= FOUND {
            break;
        }
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let full = format!("{prefix}{name}");
            let below = entry.file_type().is_ok_and(|t| t.is_dir());
            let lower = name.to_lowercase();
            if words.iter().all(|w| lower.contains(w)) {
                out.extend(item(full.clone(), &entry));
            }
            // Links are not followed, so a loop cannot trap the search.
            if below && name != ".git" && name != "node_modules" {
                folders.push_back((entry.path(), format!("{full}{}", std::path::MAIN_SEPARATOR)));
            }
        }
    }
    out.truncate(FOUND);
    out
}

/// The way people count: "plot 2" comes before "plot 10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let (Some(x), Some(y)) = (a.chars().next(), b.chars().next()) else { return a.len().cmp(&b.len()) };
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
            let ((n, rest_a), (m, rest_b)) = (a.split_at(digits(a)), b.split_at(digits(b)));
            let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
            match n.len().cmp(&m.len()).then_with(|| n.cmp(m)) {
                Ordering::Equal => (a, b) = (rest_a, rest_b),
                different => return different,
            }
        } else if x == y {
            (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
        } else {
            return x.cmp(&y);
        }
    }
}

/// The folders from the drive down to this one, with their names.
pub fn trail(folder: &str) -> Vec<Place> {
    let mut out: Vec<Place> = Path::new(folder)
        .ancestors()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| {
            let path = p.to_string_lossy().into_owned();
            let name = p.file_name().map_or_else(|| path.trim_end_matches('\\').to_owned(), |n| n.to_string_lossy().into_owned());
            Place { name: name.trim_start_matches(r"\\").to_owned(), path }
        })
        .collect();
    out.reverse();
    out
}

fn parent(path: &str) -> Option<String> {
    Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_string_lossy().into_owned())
}

/// Whether `path` is this folder or lies inside it.
pub fn within(folder: &str, path: &str) -> bool {
    Path::new(path).ancestors().any(|p| same_path(&p.to_string_lossy(), folder))
}

/// Where `path` is now that `from` has become `to`, if that concerns it.
pub fn moved(path: &str, from: &str, to: &str) -> Option<String> {
    if !within(from, path) {
        return None;
    }
    let depth = Path::new(from).components().count();
    let rest: std::path::PathBuf = Path::new(path).components().skip(depth).collect();
    Some(if rest.as_os_str().is_empty() { to.to_owned() } else { Path::new(to).join(rest).to_string_lossy().into_owned() })
}

// ---- Work with files

/// A name that is still free in this folder: "Plan.md", then "Plan 2.md".
pub fn free(folder: &Path, name: &str, is_folder: bool) -> std::path::PathBuf {
    let (stem, ending) = match name.rfind('.').filter(|at| *at > 0 && !is_folder) {
        Some(at) => name.split_at(at),
        None => (name, ""),
    };
    let names = std::iter::once(name.to_owned()).chain((2..).map(|n| format!("{stem} {n}{ending}")));
    let mut paths = names.map(|n| folder.join(n));
    paths.find(|p| fs::symlink_metadata(p).is_err()).expect("some number is free")
}

/// Copy a file or a whole folder. Links inside are left out; their number is returned.
fn copy(from: &Path, to: &Path) -> std::io::Result<usize> {
    let kind = fs::symlink_metadata(from)?;
    if kind.is_symlink() {
        return Ok(1);
    }
    if !kind.is_dir() {
        // Takes the name first, so that nothing that appears in the meantime is replaced.
        fs::File::create_new(to)?;
        fs::copy(from, to)?;
        return Ok(0);
    }
    fs::create_dir(to)?;
    let mut links = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        links += copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(links)
}

fn bin(paths: &[String]) -> Result<(), String> {
    #[cfg(test)]
    return places::bin_for_tests(paths);
    #[cfg(not(test))]
    places::to_bin(paths)
}

/// Do it. Returns what was really done, and what went wrong if anything did.
pub fn work(work: Work) -> (Option<Done>, Option<String>) {
    let text = |p: &Path| p.to_string_lossy().into_owned();
    match work {
        Work::Copy { from, to } | Work::Move { from, to } if from.iter().any(|f| within(f, &to)) => {
            _ = from;
            (None, Some("A folder cannot go inside itself".into()))
        }
        Work::Copy { from, to } => {
            let (mut done, mut links) = (Vec::new(), 0);
            for from in from {
                let path = Path::new(&from);
                let target = free(Path::new(&to), &path.file_name().unwrap_or_default().to_string_lossy(), path.is_dir());
                let result = copy(path, &target);
                if fs::symlink_metadata(&target).is_ok() {
                    done.push((from.clone(), text(&target)));
                }
                match result {
                    Ok(n) => links += n,
                    Err(e) => return (Some(Done::Copied(done)), Some(format!("Could not copy all of {}: {e}", name_of(&from)))),
                }
            }
            (Some(Done::Copied(done)), (links > 0).then(|| format!("Links are not copied, so {links} were left out")))
        }
        Work::Move { from, to } => {
            let mut done = Vec::new();
            for from in from {
                let path = Path::new(&from);
                if path.parent().is_some_and(|p| same_path(&p.to_string_lossy(), &to)) {
                    continue;
                }
                let target = free(Path::new(&to), &path.file_name().unwrap_or_default().to_string_lossy(), path.is_dir());
                let mut result = places::rename(path, &target).map_err(|e| (e.kind(), e.to_string()));
                if result.as_ref().is_err_and(|(kind, _)| *kind == ErrorKind::CrossesDevices) {
                    // Another drive: copy first, and only then put the original into the bin.
                    result = match copy(path, &target) {
                        Ok(0) => bin(std::slice::from_ref(&from)).map_err(|e| (ErrorKind::Other, format!("it was copied, but the original is still there because {e}"))),
                        Ok(_) => Err((ErrorKind::Other, "it was copied without the links in it, so the original is still there".into())),
                        Err(e) => Err((e.kind(), format!("{e}. The original is still there"))),
                    };
                }
                match result {
                    Ok(()) => done.push((from, text(&target))),
                    Err((_, e)) => return (Some(Done::Moved(done)), Some(format!("Could not move {}: {e}", name_of(&from)))),
                }
            }
            (Some(Done::Moved(done)), None)
        }
        Work::Rename { path, name } => {
            let name = name.trim();
            if !usable(name) {
                return (None, Some(r#"A name cannot contain < > : " / \ | ? * or end with a dot"#.into()));
            }
            let target = Path::new(&path).with_file_name(name);
            // On Windows and on a Mac, "plan" and "Plan" are the same file.
            if fs::symlink_metadata(&target).is_ok() && !same_path(&text(&target), &path) && !places::only_case_differs(&target, Path::new(&path)) {
                return (None, Some(format!("There is something called {name} already")));
            }
            match places::rename(Path::new(&path), &target) {
                Ok(()) => (Some(Done::Moved(vec![(path, text(&target))])), None),
                Err(e) => (None, Some(format!("Could not rename {}: {e}", name_of(&path)))),
            }
        }
        Work::NewFolder { parent } => {
            let target = free(Path::new(&parent), "New Folder", true);
            match fs::create_dir(&target) {
                Ok(()) => (Some(Done::Made(text(&target))), None),
                Err(e) => (None, Some(format!("Could not create a folder here: {e}"))),
            }
        }
        Work::Bin(paths) => match bin(&paths) {
            Ok(()) => (Some(Done::Binned(paths)), None),
            Err(e) => {
                let gone: Vec<String> = paths.into_iter().filter(|p| fs::symlink_metadata(p).is_err()).collect();
                ((!gone.is_empty()).then_some(Done::Binned(gone)), Some(format!("Could not move it to the {BIN}: {e}")))
            }
        },
        Work::Undo(Done::Moved(all)) => {
            let mut back = Vec::new();
            for (from, to) in all.into_iter().rev() {
                if fs::symlink_metadata(&from).is_ok() && !same_path(&from, &to) && !places::only_case_differs(Path::new(&from), Path::new(&to)) {
                    return (Some(Done::Moved(back)), Some(format!("{} cannot go back, as there is a new one", name_of(&from))));
                }
                match places::rename(Path::new(&to), Path::new(&from)) {
                    Ok(()) => back.push((to, from)),
                    Err(e) => return (Some(Done::Moved(back)), Some(format!("Could not undo that: {e}"))),
                }
            }
            (Some(Done::Moved(back)), None)
        }
        Work::Undo(Done::Copied(all)) => self::work(Work::Bin(all.into_iter().map(|(_, to)| to).collect())),
        Work::Undo(Done::Made(path)) => self::work(Work::Bin(vec![path])),
        Work::Undo(Done::Binned(_)) => (None, None),
    }
}

pub fn name_of(path: &str) -> &str {
    crate::view::folder_name(path)
}

fn look_inside(path: &str) -> Preview {
    let nothing = |text: &str| Preview::Nothing(text.into());
    let Ok(meta) = fs::metadata(path) else { return nothing("This cannot be read") };
    if meta.is_dir() {
        return match read_folder(path) {
            Ok(mut items) => {
                items.retain(|i| !i.hidden);
                items.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| natural(&a.key, &b.key)));
                Preview::Folder(items.iter().take(200).map(|i| i.name.clone()).collect(), items.len())
            }
            Err(e) => Preview::Nothing(e),
        };
    }
    if path.to_lowercase().ends_with(".png") && meta.len() <= PICTURE {
        return match fs::read(path).ok().and_then(|bytes| crate::session::decode(&bytes).ok()) {
            Some(picture) => Preview::Picture(picture.into(), None),
            None => nothing("This picture cannot be shown"),
        };
    }
    let mut bytes = Vec::new();
    if fs::File::open(path).and_then(|f| f.take(PREVIEW).read_to_end(&mut bytes)).is_err() {
        return nothing("This cannot be read");
    }
    match bytes.contains(&0) {
        true => nothing("There is no preview for this kind of file"),
        false if bytes.is_empty() => nothing("This file is empty"),
        false => Preview::Text(String::from_utf8_lossy(&bytes).replace("\r\n", "\n")),
    }
}

// ---- What is selected

impl Explorer {
    pub fn item(&self, row: usize) -> Option<&Item> {
        self.items.get(*self.rows.get(row)?)
    }

    /// Bring `rows` up to date with the filter and the order. `folders` leaves out files.
    pub fn arrange(&mut self, folders: bool) {
        let filter = if self.deep { String::new() } else { self.filter.trim().to_lowercase() };
        let wanted = (filter, self.order, self.reversed, self.hidden);
        if self.arranged.as_ref() == Some(&wanted) {
            return;
        }
        let words: Vec<&str> = wanted.0.split_whitespace().collect();
        let fits = |i: &Item| (self.hidden || !i.hidden) && (i.folder || !folders) && words.iter().all(|w| i.key.contains(w));
        let mut rows: Vec<usize> = (0..self.items.len()).filter(|i| fits(&self.items[*i])).collect();
        rows.sort_by(|a, b| {
            let (a, b) = (&self.items[*a], &self.items[*b]);
            let by_name = natural(&a.key, &b.key);
            let order = match self.order {
                Order::Name => by_name,
                // The latest and the largest are what people look for.
                Order::Changed => b.changed.cmp(&a.changed).then(by_name),
                Order::Size => b.size.cmp(&a.size).then(by_name),
            };
            b.folder.cmp(&a.folder).then(if self.reversed { order.reverse() } else { order })
        });
        self.rows = rows;
        let there: HashSet<&str> = self.rows.iter().map(|i| self.items[*i].name.as_str()).collect();
        self.chosen.retain(|n| there.contains(n.as_str()));
        self.cursor = self.cursor.take().filter(|n| there.contains(n.as_str()));
        self.arranged = Some(wanted);
    }

    /// How many files are left out because they are hidden.
    pub fn hidden_count(&self) -> usize {
        if self.hidden { 0 } else { self.items.iter().filter(|i| i.hidden).count() }
    }

    fn row_of(&self, name: &str) -> Option<usize> {
        self.rows.iter().position(|i| self.items[*i].name == name)
    }

    pub fn cursor_row(&self) -> Option<usize> {
        self.row_of(self.cursor.as_ref()?)
    }

    pub fn path(&self, name: &str) -> String {
        Path::new(&self.folder).join(name).to_string_lossy().into_owned()
    }

    /// The full paths of everything selected, from top to bottom.
    pub fn paths(&self) -> Vec<String> {
        self.selected().map(|i| self.path(&i.name)).collect()
    }

    pub fn selected(&self) -> impl Iterator<Item = &Item> {
        self.rows.iter().map(|i| &self.items[*i]).filter(|i| self.chosen.contains(&i.name))
    }

    /// Select a row: alone, in addition to others, or everything from the anchor to it.
    pub fn select(&mut self, row: usize, add: bool, extend: bool) {
        let Some(name) = self.item(row).map(|i| i.name.clone()) else { return };
        self.follow = true;
        if extend && let Some(from) = self.anchor.clone().and_then(|a| self.row_of(&a)) {
            if !add {
                self.chosen.clear();
            }
            let all: Vec<String> = (from.min(row)..=from.max(row)).filter_map(|r| self.item(r)).map(|i| i.name.clone()).collect();
            self.chosen.extend(all);
            self.cursor = Some(name);
            return;
        }
        if add && self.chosen.contains(&name) {
            self.chosen.remove(&name);
        } else {
            if !add {
                self.chosen.clear();
            }
            self.chosen.insert(name.clone());
        }
        self.anchor = Some(name.clone());
        self.cursor = Some(name);
    }

    pub fn select_all(&mut self) {
        self.chosen = self.rows.iter().map(|i| self.items[*i].name.clone()).collect();
    }

    /// Move with the keyboard.
    pub fn step(&mut self, by: isize, extend: bool) {
        let last = self.rows.len().saturating_sub(1);
        let row = match self.cursor_row() {
            Some(row) => row.saturating_add_signed(by).min(last),
            None if by < 0 => last,
            None => (by.max(1) as usize - 1).min(last),
        };
        self.select(row, false, extend);
    }

    pub fn can_go(&self, forward: bool) -> bool {
        !if forward { &self.forward } else { &self.back }.is_empty()
    }
}

// ---- The app

impl App {
    pub fn explorer(&mut self, which: Which) -> Option<&mut Explorer> {
        match which {
            Which::Page => Some(&mut self.explorer),
            Which::Sheet => self.picker.as_mut().map(|p| &mut p.explorer),
        }
    }

    pub fn show_explorer(&mut self, ctx: &Context) {
        self.front();
        self.exploring = true;
        self.find_places(ctx);
        if self.explorer.folder.is_empty() {
            let folder = self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone());
            let folder = folder.unwrap_or_else(|| places::home().to_string_lossy().into_owned());
            self.explorer.folder = folder;
        }
        self.look_again(ctx, Which::Page);
    }

    /// Show a file or folder where it is.
    pub fn reveal(&mut self, ctx: &Context, path: &str) {
        let Some(folder) = parent(path) else { return };
        self.show_explorer(ctx);
        self.browse(ctx, Which::Page, folder);
        self.explorer.arriving = Some((vec![name_of(path).to_owned()], false));
    }

    pub fn find_places(&mut self, ctx: &Context) {
        self.quietly(ctx, || Event::Places(places::usual()));
    }

    /// Go to a folder, and remember where we were.
    pub fn browse(&mut self, ctx: &Context, which: Which, folder: String) {
        let Some(e) = self.explorer(which) else { return };
        if !e.folder.is_empty() && !same_path(&e.folder, &folder) {
            // Going up leaves the cursor on the folder we came from.
            if parent(&e.folder).is_some_and(|p| same_path(&p, &folder)) {
                e.arriving = Some((vec![name_of(&e.folder).to_owned()], false));
            }
            let before = std::mem::replace(&mut e.folder, folder);
            e.back.push(before);
            e.forward.clear();
        } else {
            e.folder = folder;
        }
        self.arrive_in(ctx, which);
    }

    pub fn go(&mut self, ctx: &Context, which: Which, forward: bool) {
        let Some(e) = self.explorer(which) else { return };
        let (from, to) = if forward { (&mut e.forward, &mut e.back) } else { (&mut e.back, &mut e.forward) };
        let Some(folder) = from.pop() else { return };
        to.push(std::mem::replace(&mut e.folder, folder));
        self.arrive_in(ctx, which);
    }

    pub fn go_up(&mut self, ctx: &Context, which: Which) {
        if let Some(up) = self.explorer(which).and_then(|e| parent(&e.folder)) {
            self.browse(ctx, which, up);
        }
    }

    fn arrive_in(&mut self, ctx: &Context, which: Which) {
        if let Some(e) = self.explorer(which) {
            e.items.clear();
            e.rows.clear();
            e.chosen.clear();
            e.filter.clear();
            (e.deep, e.cursor, e.anchor, e.renaming, e.preview, e.error, e.arranged) = (false, None, None, None, None, None, None);
        }
        self.look_again(ctx, which);
    }

    /// Read the folder, or search below it. What is on show stays until the answer is there.
    pub fn look_again(&mut self, ctx: &Context, which: Which) {
        static TICKETS: AtomicU64 = AtomicU64::new(0);
        let Some(e) = self.explorer(which) else { return };
        let ticket = TICKETS.fetch_add(1, Atomic::Relaxed) + 1;
        e.ticket.store(ticket, Atomic::Relaxed);
        // Gone once the explorer is closed.
        let latest = Arc::downgrade(&e.ticket);
        e.waiting = Some(ctx.input(|i| i.time));
        let folder = e.folder.clone();
        let words = Some(e.filter.trim().to_owned()).filter(|w| e.deep && !w.is_empty());
        self.job(ctx, move || {
            let result = match words {
                Some(words) => Ok(search(&folder, &words, || latest.upgrade().is_none_or(|t| t.load(Atomic::Relaxed) != ticket))),
                None => read_folder(&folder),
            };
            Event::Browsed { which, ticket, result }
        });
    }

    pub fn finish_browsing(&mut self, ctx: &Context, which: Which, ticket: u64, result: Result<Vec<Item>, String>) {
        let folders = which == Which::Sheet && self.picker.as_ref().is_some_and(|p| p.pick.wants_folder());
        let Some(e) = self.explorer(which).filter(|e| e.ticket.load(Atomic::Relaxed) == ticket) else { return };
        e.waiting = None;
        if result.is_err() && e.climb && let Some(up) = parent(&e.folder) {
            e.folder = up;
            return self.look_again(ctx, which);
        }
        e.climb = false;
        (e.items, e.error) = match result {
            Ok(items) => (items, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        e.arranged = None;
        e.arrange(folders);
        if let Some((names, rename)) = e.arriving.take() {
            e.chosen = names.iter().filter(|n| e.row_of(n).is_some()).cloned().collect();
            e.cursor = names.first().filter(|n| e.chosen.contains(*n)).cloned();
            e.anchor = e.cursor.clone();
            e.follow = true;
            e.renaming = e.cursor.clone().filter(|_| rename).map(|n| (n.clone(), n));
        }
        ctx.request_repaint();
    }

    /// Open what is selected: a single folder here, files in the editor.
    pub fn open_chosen(&mut self, ctx: &Context, which: Which) {
        let Some(e) = self.explorer(which) else { return };
        let all: Vec<(String, bool)> = e.selected().map(|i| (e.path(&i.name), i.folder)).collect();
        match &all[..] {
            // Pictures are looked at here.
            [(file, false)] if which == Which::Page && file.to_lowercase().ends_with(".png") => e.previewing = true,
            [(folder, true)] => self.browse(ctx, which, folder.clone()),
            [] => {}
            _ if which == Which::Sheet => self.finish_picking(ctx),
            all => {
                for (path, _) in all.iter().filter(|(_, folder)| !folder).take(20) {
                    self.open_at(ctx, path.clone(), None);
                }
            }
        }
    }

    /// Show what is inside the item with the cursor, if the preview is on.
    pub fn update_preview(&mut self, ctx: &Context) {
        let e = &mut self.explorer;
        let wanted = e.cursor.as_ref().filter(|_| e.previewing).map(|n| e.path(n));
        match wanted {
            None => e.preview = None,
            Some(path) if e.preview.as_ref().is_some_and(|(p, _)| *p == path) => {}
            Some(path) => {
                // Holds the place, so that it is asked for only once.
                e.preview = Some((path.clone(), Preview::Nothing(String::new())));
                self.quietly(ctx, move || Event::Previewed { preview: look_inside(&path), path });
            }
        }
    }

    pub fn finish_preview(&mut self, path: String, preview: Preview) {
        if self.explorer.preview.as_ref().is_some_and(|(p, _)| *p == path) {
            self.explorer.preview = Some((path, preview));
        }
    }

    // ---- Changing things

    pub fn work(&mut self, ctx: &Context, which: Which, work: Work) {
        if let Work::Bin(paths) = &work {
            let open = self.all_workspaces().filter(|w| w.machine.is_local()).any(|w| paths.iter().any(|p| within(p, &w.root)));
            if open {
                return self.fail(ctx, "This project is open. Close it before you move it to the bin.".replace("the bin", &format!("the {BIN}")));
            }
        }
        let undo = matches!(work, Work::Undo(_));
        self.working += 1;
        self.job(ctx, move || {
            let (done, error) = self::work(work);
            Event::Worked { which, undo, done, error }
        });
    }

    /// Take the marked files along to the folder on show.
    pub fn paste(&mut self, ctx: &Context, which: Which) {
        let Some((cut, from)) = self.carried.clone() else { return };
        let Some(to) = self.explorer(which).map(|e| e.folder.clone()) else { return };
        if cut {
            self.carried = None;
        }
        self.work(ctx, which, if cut { Work::Move { from, to } } else { Work::Copy { from, to } });
    }

    pub fn undo_work(&mut self, ctx: &Context, which: Which) {
        match self.undo.pop() {
            Some(done) => self.work(ctx, which, Work::Undo(done)),
            None => self.tell(ctx, "There is nothing to undo here"),
        }
    }

    pub fn finish_work(&mut self, ctx: &Context, which: Which, undo: bool, done: Option<Done>, error: Option<String>) {
        self.working -= 1;
        let count = |n: usize| if n == 1 { "1 item".to_owned() } else { format!("{n} items") };
        let mut arriving = Vec::new();
        let mut told = None;
        match &done {
            Some(Done::Moved(all)) => {
                for (from, to) in all {
                    self.follow_move(ctx, from, to);
                }
                arriving = all.iter().map(|(_, to)| name_of(to).to_owned()).collect();
                told = match &all[..] {
                    [] => None,
                    _ if undo => Some("Back where it was".to_owned()),
                    [(from, to)] if parent(from) == parent(to) => Some(format!("Renamed to {}", name_of(to))),
                    all => Some(format!("Moved {}. {} takes it back.", count(all.len()), crate::view::keys_here("Ctrl+Z"))),
                };
            }
            Some(Done::Copied(all)) => {
                // A copy of what agents must not see is just as private.
                for (from, to) in all {
                    if self.settings.closed.iter().any(|c| within(c, from)) {
                        self.settings.closed.push(to.clone());
                    }
                }
                self.save_settings(ctx);
                arriving = all.iter().map(|(_, to)| name_of(to).to_owned()).collect();
                told = (!all.is_empty()).then(|| format!("Copied {}", count(all.len())));
            }
            Some(Done::Made(path)) => arriving = vec![name_of(path).to_owned()],
            Some(Done::Binned(all)) => told = Some(format!("Moved {} to the {BIN}", count(all.len()))),
            None => {}
        }
        let rename = matches!(done, Some(Done::Made(_)));
        if let Some(e) = self.explorer(which).filter(|_| !arriving.is_empty()) {
            e.arriving = Some((arriving, rename));
        }
        match (error, told) {
            (Some(error), _) => self.fail(ctx, error),
            (None, Some(told)) => self.tell(ctx, told),
            (None, None) => {}
        }
        if let Some(done) = done.filter(|d| !undo && !matches!(d, Done::Binned(_))) {
            let empty = matches!(&done, Done::Moved(all) | Done::Copied(all) if all.is_empty());
            if !empty {
                self.undo.push(done);
            }
        }
        if self.exploring {
            self.look_again(ctx, Which::Page);
        }
        if self.picker.is_some() {
            self.look_again(ctx, Which::Sheet);
        }
        self.refresh(ctx);
        self.look_for_projects(ctx);
        self.learn(ctx, None);
        self.finish_leaving(ctx);
    }

    /// Close the window if it was only waiting for files.
    pub fn finish_leaving(&mut self, ctx: &Context) {
        if self.working == 0 && self.transfers.running.is_none() && std::mem::take(&mut self.leaving) {
            if self.has_unsaved() {
                // Where the user sees it, whichever project the files were for.
                self.within(self.rooms.front(), |app| app.dialog = Some(Dialog::Quit));
            } else {
                self.quit(ctx);
            }
        }
    }

    /// Everything that knows a path learns the new one: open files, the open project and the settings.
    fn follow_move(&mut self, ctx: &Context, from: &str, to: &str) {
        if self.settings.follow_move(from, to) {
            self.save_settings(ctx);
        }
        self.keeper.follow_move(from, to);
        self.in_every_project(|app| {
            for doc in app.docs.iter_mut().filter(|d| d.machine.is_local()) {
                if let Some(new) = doc.path.as_ref().and_then(|p| moved(p, from, to)) {
                    doc.path = Some(new);
                    doc.version += 1;
                }
            }
            let root = app.workspace.as_ref().filter(|w| w.machine.is_local()).and_then(|w| moved(&w.root, from, to));
            if let Some(root) = root {
                app.change_root(ctx, root);
            }
        });
        self.remember_projects();
    }

    // ---- Asking for a file or folder

    pub fn start_picking(&mut self, ctx: &Context, pick: Pick) {
        let open = self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone());
        let home = places::home().to_string_lossy().into_owned();
        let start = match pick {
            Pick::File | Pick::SaveAs(_) | Pick::WebPage | Pick::AuditLog => open,
            // Windows saves what Windows+Shift+S takes in here.
            Pick::Picture => Some(places::home().join("Pictures").to_string_lossy().into_owned()),
            Pick::Folder | Pick::Projects | Pick::Home => Some(self.projects_folder()),
            Pick::Rules => self.settings.requests.clone().or_else(|| Some(self.projects_folder())),
            Pick::Notes => parent(&self.notes_folder),
            Pick::Team => self.settings.team.clone(),
            Pick::Program(_) => Some(if cfg!(windows) { "C:\\Program Files" } else { "/usr/bin" }.to_owned()),
            Pick::Upload => Some(home.clone()),
            Pick::Download => Some(places::home().join("Downloads").to_string_lossy().into_owned()),
        };
        let name = match pick {
            Pick::SaveAs(id) => {
                let title = self.doc(id).map(|d| d.title()).unwrap_or_default();
                if title.contains('.') { title } else { format!("{title}.txt") }
            }
            Pick::WebPage => format!("{}.html", safe_name(&format!("{} {}", self.local_root().as_deref().map_or("", name_of), if self.guide.which == guide::Which::Guide { "User Guide" } else { "README" }))),
            Pick::AuditLog => self.log_file_name(),
            _ => String::new(),
        };
        // The folder may not exist yet, but one above it does.
        self.picker = Some(Picker { pick, room: self.rooms.here(), explorer: Explorer { folder: start.unwrap_or(home), climb: true, ..Default::default() }, name });
        self.find_places(ctx);
        self.look_again(ctx, Which::Sheet);
    }

    /// What the sheet would return now.
    pub fn picked(&self) -> Option<String> {
        let picker = self.picker.as_ref()?;
        let e = &picker.explorer;
        match picker.pick {
            pick if pick.names_a_file() => {
                let name = picker.name.trim();
                let taken = e.items.iter().any(|i| i.folder && same_path(&i.name, name));
                (usable(name) && !taken).then(|| e.path(name))
            }
            Pick::Upload => e.selected().next().map(|i| e.path(&i.name)),
            pick if pick.wants_folder() => Some(e.selected().next().map_or_else(|| e.folder.clone(), |i| e.path(&i.name))).filter(|_| e.error.is_none()),
            _ => e.selected().find(|i| !i.folder).map(|i| e.path(&i.name)),
        }
    }

    /// Whether saving would replace a file. The user has to say so.
    pub fn would_replace(&self) -> bool {
        let Some(picker) = self.picker.as_ref().filter(|p| p.pick.names_a_file()) else { return false };
        picker.explorer.items.iter().any(|i| same_path(&i.name, picker.name.trim()))
    }

    pub fn finish_picking(&mut self, ctx: &Context) {
        let (path, replace) = (self.picked(), self.would_replace());
        if path.is_some() && let Some(picker) = self.picker.take() {
            self.go_to(ctx, picker.room);
            // The only one for which it can be several.
            if picker.pick == Pick::Upload {
                return self.chose_upload(ctx, picker.explorer.paths());
            }
            self.use_pick(ctx, picker.pick, path, replace);
        }
    }

    pub fn cancel_picking(&mut self, ctx: &Context) {
        if let Some(picker) = self.picker.take() {
            self.within(picker.room, |app| app.use_pick(ctx, picker.pick, None, false));
        }
    }

    /// Ask for the name of a new file in the folder on show.
    pub fn offer_new_file(&mut self) {
        self.dialog = Some(Dialog::Create { parent: self.explorer.folder.clone(), folder: false, name: String::new() });
    }
}

impl Pick {
    /// The user types the name of a file that may not exist yet.
    pub fn names_a_file(self) -> bool {
        matches!(self, Self::SaveAs(_) | Self::WebPage | Self::AuditLog)
    }

    pub fn wants_folder(self) -> bool {
        matches!(self, Self::Folder | Self::Notes | Self::Projects | Self::Home | Self::Team | Self::Rules | Self::Download)
    }

    pub fn title(self) -> String {
        match self {
            Self::File => "Open File".into(),
            Self::Folder => "Open Folder".into(),
            Self::SaveAs(_) => "Save As".into(),
            Self::WebPage => "Save as Web Page".into(),
            Self::AuditLog => "Export Audit Log".into(),
            Self::Picture => "Choose a PNG Picture".into(),
            Self::Program(language) => format!("Choose {}", language.name()),
            Self::Notes => "Choose a Folder for Your Notes".into(),
            Self::Projects => "Choose a Project, or a Folder Full of Them".into(),
            Self::Home => "Choose Where to Keep Your Projects".into(),
            Self::Team => "Choose a Folder That Your Team Can Open".into(),
            Self::Rules => "Choose the Folder with the Rules for Requests".into(),
            Self::Upload => "Choose Files or Folders to Upload".into(),
            Self::Download => "Choose Where to Put It".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    fn at(dir: &TempDir, name: &str) -> String {
        dir.0.join(name).to_string_lossy().into_owned()
    }

    fn make(dir: &TempDir, name: &str, text: &str) -> String {
        fs::create_dir_all(dir.0.join(name).parent().unwrap()).unwrap();
        fs::write(dir.0.join(name), text).unwrap();
        at(dir, name)
    }

    #[test]
    fn names_are_sorted_the_way_people_count() {
        let mut names = ["plot 10", "plot 2", "plot", "a1b", "a01a", "10", "9", "plot 2a"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["9", "10", "a01a", "a1b", "plot", "plot 2", "plot 2a", "plot 10"]);
        assert_eq!(natural("a01", "a1"), Ordering::Equal);
    }

    #[test]
    fn copies_never_replace_anything() {
        let dir = TempDir::new();
        let plan = make(&dir, "Plan.md", "one");
        make(&dir, "folder/deep/a.txt", "a");
        let (done, error) = work(Work::Copy { from: vec![plan.clone(), at(&dir, "folder")], to: at(&dir, "") });
        let Some(Done::Copied(pairs)) = done else { panic!() };
        assert_eq!((error, name_of(&pairs[0].1), name_of(&pairs[1].1)), (None, "Plan 2.md", "folder 2"));
        assert_eq!(fs::read_to_string(dir.0.join("folder 2/deep/a.txt")).unwrap(), "a");
        assert_eq!(fs::read_to_string(&plan).unwrap(), "one");
        // Taking it back removes the copies only.
        work(Work::Undo(Done::Copied(pairs)));
        assert!(!dir.0.join("Plan 2.md").exists() && !dir.0.join("folder 2").exists() && dir.0.join("folder").exists());
        for folder in ["folder", "folder/deep"] {
            for work in [Work::Copy { from: vec![at(&dir, "folder")], to: at(&dir, folder) }, Work::Move { from: vec![at(&dir, "folder")], to: at(&dir, folder) }] {
                assert_eq!(super::work(work).1.unwrap(), "A folder cannot go inside itself");
            }
        }
    }

    #[test]
    fn moving_and_renaming_can_be_taken_back() {
        let dir = TempDir::new();
        let (a, _) = (make(&dir, "a.txt", "a"), make(&dir, "to/a.txt", "other"));
        let (done, error) = work(Work::Move { from: vec![a.clone()], to: at(&dir, "to") });
        assert_eq!(error, None);
        assert_eq!(fs::read_to_string(dir.0.join("to/a 2.txt")).unwrap(), "a");
        assert_eq!(fs::read_to_string(dir.0.join("to/a.txt")).unwrap(), "other");
        work(Work::Undo(done.unwrap()));
        assert_eq!(fs::read_to_string(&a).unwrap(), "a");

        make(&dir, "b.txt", "b");
        for (name, problem) in [("b.txt", "There is something called b.txt already"), ("x/y", "A name cannot contain"), ("", "A name cannot"), ("..", "A name cannot")] {
            let (done, error) = work(Work::Rename { path: a.clone(), name: name.into() });
            assert!(done.is_none() && error.unwrap().starts_with(problem), "{name}");
        }
        // Only the case is different, which is still the same file on Windows and on a Mac.
        let (done, error) = work(Work::Rename { path: a.clone(), name: "A.txt".into() });
        assert!(done.is_some() && error.is_none());
        assert_eq!(work(Work::Undo(done.unwrap())).1, None);
        work(Work::Rename { path: a.clone(), name: "A.txt".into() });
        let names: Vec<_> = read_folder(&at(&dir, "")).unwrap().into_iter().map(|i| i.name).collect();
        assert!(names.contains(&"A.txt".into()) && !names.contains(&"a.txt".into()), "{names:?}");
        // Something new is in the way of going back.
        let (done, _) = work(Work::Rename { path: at(&dir, "b.txt"), name: "c.txt".into() });
        make(&dir, "b.txt", "new");
        assert!(work(Work::Undo(done.unwrap())).1.unwrap().contains("cannot go back"));
        assert_eq!(fs::read_to_string(dir.0.join("b.txt")).unwrap(), "new");
    }

    #[test]
    fn searching_below_a_folder_finds_every_word() {
        let dir = TempDir::new();
        make(&dir, "one/Rain plot.png", "");
        make(&dir, "one/two/plot of rain.R", "");
        make(&dir, "rain.txt", "");
        let found = search(&at(&dir, ""), "RAIN plot", || false);
        let names: Vec<_> = found.iter().map(|i| i.name.replace('\\', "/")).collect();
        assert_eq!(names, ["one/Rain plot.png", "one/two/plot of rain.R"]);
        assert!(search(&at(&dir, ""), "rain", || true).is_empty(), "a newer search stops it");
    }

    #[test]
    fn paths_follow_what_was_moved() {
        let sep = std::path::MAIN_SEPARATOR;
        let path = |s: &str| s.replace('/', &sep.to_string());
        assert_eq!(moved(&path("/a/b/c.txt"), &path("/a/b"), &path("/x")), Some(path("/x/c.txt")));
        assert_eq!(moved(&path("/a/b"), &path("/a/b"), &path("/x")), Some(path("/x")));
        assert_eq!(moved(&path("/a/bc"), &path("/a/b"), &path("/x")), None);
        assert!(within(&path("/a"), &path("/a/b")) && !within(&path("/a/b"), &path("/a")));
        let names = |p: &str| trail(p).into_iter().map(|p| p.name).collect::<Vec<_>>();
        if cfg!(windows) {
            assert_eq!(names(r"C:\my tools\x"), ["C:", "my tools", "x"]);
            assert_eq!(names(r"\\server\share\x").last().unwrap(), "x");
        }
    }

    /// Prints how long a large folder takes.
    #[test]
    #[ignore = "writes 20,000 small files"]
    fn a_large_folder_is_quick() {
        let dir = TempDir::new();
        (0..20_000).for_each(|i| fs::write(dir.0.join(format!("file {i}.txt")), "x").unwrap());
        let start = std::time::Instant::now();
        let items = read_folder(&at(&dir, "")).unwrap();
        let read = start.elapsed();
        let mut e = Explorer { items, ..Default::default() };
        let start = std::time::Instant::now();
        e.arrange(false);
        println!("read in {read:?}, sorted in {:?}", start.elapsed());
        assert_eq!((e.rows.len(), e.item(2).unwrap().name.as_str()), (20_000, "file 2.txt"));
    }
}
