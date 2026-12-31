//! Tables from R and Python, and from files with values separated by commas or tabs.
//!
//! A session, or a thread that has read a file, answers one question at a time about a table. The window keeps only
//! the rows around the ones on show, so that millions of them are no trouble. Nothing here is shown to agents.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use eframe::egui::{Context, Vec2};

use crate::app::{App, Event};
use crate::document::file_name;
use crate::machine::Machine;
use crate::session::{Language, Session};

/// How many rows to ask for at once.
const BLOCK: usize = 100;
/// How many such blocks to keep.
const MAX_BLOCKS: usize = 24;
/// The columns that are shown. The scripts in `assets/run` have the same limit.
const MAX_COLUMNS: usize = 300;
const MAX_FILE: u64 = 1 << 30;
/// Stands for a missing value, and separates the names of columns.
const NOTHING: &str = "\u{1f}";

// ---- What a session has

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Table,
    /// Many values in a row, which can be looked at like a table.
    Values,
    Value,
    Function,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Variable {
    pub sort: Sort,
    pub name: String,
    pub kind: String,
    pub size: String,
    pub preview: String,
    pub columns: Vec<String>,
    /// It says where things are, so that it can be shown as a map.
    pub map: bool,
}

impl Variable {
    pub fn opens(&self) -> bool {
        matches!(self.sort, Sort::Table | Sort::Values)
    }
}

/// Takes in what a script found, tables first.
pub fn variables(text: &str, unescape: fn(&str) -> String) -> Vec<Variable> {
    let mut found: Vec<Variable> = text.lines().filter_map(|line| {
        let mut fields = line.split('\t').map(unescape);
        let sort = match fields.next()?.as_str() {
            "table" => Sort::Table,
            "values" => Sort::Values,
            "function" => Sort::Function,
            _ => Sort::Value,
        };
        let mut next = || fields.next().unwrap_or_default();
        let (name, kind, size, preview, columns, map) = (next(), next(), next(), next(), next(), next() == "map");
        let columns = columns.split(NOTHING).filter(|c| !c.is_empty()).map(str::to_owned).collect();
        (!name.is_empty()).then_some(Variable { sort, name, kind, size, preview, columns, map })
    }).collect();
    found.sort_by_cached_key(|v| {
        let group = match v.sort {
            Sort::Table => 0,
            Sort::Values | Sort::Value => 1,
            Sort::Function => 2,
        };
        (group, v.name.to_lowercase())
    });
    found
}

// ---- Questions and answers

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Order {
    /// The column to sort by, counted from 0.
    pub by: Option<usize>,
    pub down: bool,
    /// Only rows that contain this.
    pub holding: String,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Question {
    Page { ticket: u64, start: usize, order: Order },
    About { ticket: u64, column: usize },
    /// Whether the file is different now. Sessions are never asked this.
    Fresh,
}

impl Question {
    /// The way the scripts expect it.
    fn words(&self) -> Option<(&'static str, String)> {
        match self {
            Self::Page { ticket, start, order } => {
                let by = order.by.map_or(-1, |by| by as i64);
                // Lines of their own would be taken for other questions.
                Some(("table", format!("{ticket}\n{start}\n{BLOCK}\n{by}\n{}\n{}", order.down as u8, order.holding.replace('\n', " "))))
            }
            Self::About { ticket, column } => Some(("about", format!("{ticket}\n{column}"))),
            Self::Fresh => None,
        }
    }
}

pub type Cells = Vec<Option<String>>;

#[derive(Clone, PartialEq, Debug)]
pub enum Told {
    Page { ticket: u64, start: usize, head: Head, rows: Vec<Cells> },
    About { ticket: u64, column: usize, text: String },
    Nothing { ticket: u64, why: String },
    /// The file was read again, because it was different.
    Changed,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Head {
    /// Rows that contain what was asked for, and all of them.
    pub rows: usize,
    pub all: usize,
    /// All columns, even if there are too many to show.
    pub columns: usize,
    pub names: Vec<String>,
    /// The type of each column, and whether it holds numbers.
    pub kinds: Vec<(String, bool)>,
}

pub fn told(kind: &str, text: &str, unescape: fn(&str) -> String) -> Option<Told> {
    let mut lines = text.split('\n');
    match kind {
        "table" => {
            let mut numbers = lines.next()?.split('\t').map(|n| n.trim().parse::<u64>());
            let mut next = || numbers.next()?.ok();
            let (ticket, start) = (next()?, next()? as usize);
            let (rows, all, columns) = (next()? as usize, next()? as usize, next()? as usize);
            let words = |line: Option<&str>| line.filter(|_| columns > 0).map_or(Vec::new(), |l| l.split('\t').map(unescape).collect::<Vec<_>>());
            let names = words(lines.next());
            let kinds = words(lines.next()).into_iter().map(|k| k.strip_prefix('#').map(|k| (k.to_owned(), true)).unwrap_or((k, false))).collect();
            let head = Head { rows, all, columns, names, kinds };
            let cell = |text: &str| (text != NOTHING).then(|| unescape(text));
            let rows = lines.filter(|_| columns > 0).map(|line| line.split('\t').map(cell).collect()).collect();
            Some(Told::Page { ticket, start, head, rows })
        }
        "about" => {
            let ticket = lines.next()?.trim().parse().ok()?;
            let column = lines.next()?.trim().parse().ok()?;
            Some(Told::About { ticket, column, text: lines.collect::<Vec<_>>().join("\n") })
        }
        _ => Some(Told::Nothing { ticket: lines.next()?.trim().parse().ok()?, why: lines.collect::<Vec<_>>().join("\n") }),
    }
}

// ---- A table on show

pub enum Source {
    Variable { language: Language, name: String },
    File { path: String, questions: Sender<Question> },
}

/// One table with a tab of its own.
pub struct Viewer {
    pub id: u64,
    pub source: Source,
    pub order: Order,
    pub head: Option<Head>,
    /// Why there is nothing to see.
    pub trouble: Option<String>,
    /// The cell that was clicked: its row, counted after sorting, and its column.
    pub picked: Option<(usize, usize)>,
    /// Bring that cell into view.
    pub follow: bool,
    pub focus: bool,
    pub widths: Vec<f32>,
    pub offset: Vec2,
    /// What a column holds, for the ones that were pointed at.
    pub about: HashMap<usize, String>,
    pub wonder: Option<usize>,
    /// The rows that are on the screen.
    pub visible: Range<usize>,
    /// Goes up when the values may be different.
    edition: u64,
    /// What the rows below belong to.
    held: Option<(Order, u64)>,
    blocks: HashMap<usize, Vec<Cells>>,
    waiting: Option<(u64, (Order, u64))>,
    /// What could not be answered, so that it is not asked again and again.
    refused: Option<(Order, u64)>,
    /// The state of the session that it has seen.
    seen: u64,
}

impl Viewer {
    pub fn new(id: u64, source: Source) -> Self {
        Self {
            id,
            source,
            order: Order::default(),
            head: None,
            trouble: None,
            picked: None,
            follow: false,
            focus: false,
            widths: Vec::new(),
            offset: Vec2::ZERO,
            about: HashMap::new(),
            wonder: None,
            visible: 0..1,
            edition: 0,
            held: None,
            blocks: HashMap::new(),
            waiting: None,
            refused: None,
            seen: 0,
        }
    }

    pub fn title(&self) -> &str {
        match &self.source {
            Source::Variable { name, .. } => name,
            Source::File { path, .. } => file_name(path),
        }
    }

    pub fn row(&self, at: usize) -> Option<&Cells> {
        self.blocks.get(&(at / BLOCK))?.get(at % BLOCK)
    }

    /// Whether what is on show is older than what was asked for.
    pub fn is_behind(&self) -> bool {
        self.trouble.is_none() && self.held.as_ref() != Some(&(self.order.clone(), self.edition))
    }

    /// The next click sorts up, down and then not at all.
    pub fn sort(&mut self, column: usize) {
        (self.order.by, self.order.down) = match (self.order.by == Some(column), self.order.down) {
            (false, _) => (Some(column), false),
            (true, false) => (Some(column), true),
            (true, true) => (None, false),
        };
        self.picked = None;
        self.offset.y = 0.0;
    }

    /// Look again, because the values may be different.
    fn renew(&mut self) {
        self.edition += 1;
        self.waiting = None;
        self.about.clear();
    }

    /// What it has to know next. There is never more than one question on its way, so typing fast does no harm.
    fn question(&mut self, ticket: u64) -> Option<Question> {
        let key = (self.order.clone(), self.edition);
        if self.waiting.is_some() || self.refused.as_ref() == Some(&key) {
            return None;
        }
        let rows = self.head.as_ref().map_or(0, |h| h.rows);
        let question = if self.held.as_ref() != Some(&key) {
            let same = self.held.as_ref().is_some_and(|(order, _)| *order == self.order);
            // The same table with other values stays where it is.
            let start = if same { self.visible.start.min(rows.saturating_sub(1)) / BLOCK * BLOCK } else { 0 };
            Some(Question::Page { ticket, start, order: self.order.clone() })
        } else {
            let blocks = self.visible.start / BLOCK..=self.visible.end.min(rows).saturating_sub(1) / BLOCK;
            let missing = blocks.into_iter().find(|b| b * BLOCK < rows && !self.blocks.contains_key(b));
            let page = missing.map(|b| Question::Page { ticket, start: b * BLOCK, order: self.order.clone() });
            page.or_else(|| self.wonder.filter(|c| !self.about.contains_key(c)).map(|column| Question::About { ticket, column }))
        }?;
        self.waiting = Some((ticket, key));
        Some(question)
    }

    fn take(&mut self, told: Told) {
        let ticket = match &told {
            Told::Page { ticket, .. } | Told::About { ticket, .. } | Told::Nothing { ticket, .. } => *ticket,
            Told::Changed => return self.renew(),
        };
        // Older answers are about something else.
        let Some((_, key)) = self.waiting.take_if(|(t, _)| *t == ticket) else { return };
        match told {
            Told::Page { start, head, rows, .. } => {
                self.trouble = None;
                if self.held.as_ref() != Some(&key) {
                    self.held = Some(key);
                    self.blocks.clear();
                }
                if self.head.as_ref().is_none_or(|h| h.names != head.names) {
                    self.widths.clear();
                    self.about.clear();
                }
                self.picked = self.picked.filter(|(row, column)| *row < head.rows && *column < head.names.len());
                self.head = Some(head);
                self.blocks.insert(start / BLOCK, rows);
                while self.blocks.len() > MAX_BLOCKS {
                    let here = self.visible.start / BLOCK;
                    let Some(far) = self.blocks.keys().copied().max_by_key(|b| b.abs_diff(here)) else { break };
                    self.blocks.remove(&far);
                }
            }
            Told::About { column, text, .. } => _ = self.about.insert(column, text),
            Told::Nothing { why, .. } => match self.wonder.filter(|c| self.held.as_ref() == Some(&key) && !self.about.contains_key(c)) {
                // Only the summary is missing.
                Some(column) => _ = self.about.insert(column, String::new()),
                None => {
                    self.trouble = Some(why);
                    self.refused = Some(key);
                    self.head = None;
                    self.held = None;
                    self.blocks.clear();
                }
            },
            Told::Changed => {}
        }
    }
}

/// Files that open as a table.
pub fn is_table(path: &str) -> bool {
    let ending = path.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    matches!(ending.as_deref(), Some("csv" | "tsv" | "tab"))
}

impl App {
    pub fn table(&mut self) -> Option<&mut Viewer> {
        let id = self.table?;
        self.tables.iter_mut().find(|t| t.id == id)
    }

    pub fn show_table(&mut self, id: u64) {
        self.front();
        self.table = Some(id);
    }

    pub fn close_table(&mut self, id: u64) {
        self.tables.retain(|t| t.id != id);
        if self.table == Some(id) {
            self.back();
        }
    }

    /// Show a variable of a session.
    pub fn open_variable(&mut self, language: Language, name: &str) {
        let known = self.tables.iter().find(|t| matches!(&t.source, Source::Variable { language: l, name: n } if *l == language && n == name));
        let id = known.map(|t| t.id).unwrap_or_else(|| {
            let id = self.new_id();
            self.tables.push(Viewer::new(id, Source::Variable { language, name: name.to_owned() }));
            id
        });
        self.show_table(id);
    }

    /// The same, with one of its rows in view. Rows are counted from 1.
    pub fn open_row(&mut self, language: Language, name: &str, row: usize) {
        self.open_variable(language, name);
        if let Some(viewer) = self.table() {
            // Sorted or filtered, it would be another row.
            viewer.order = Order::default();
            (viewer.picked, viewer.follow) = (Some((row.saturating_sub(1), 0)), true);
        }
    }

    /// Show a file on this computer as a table. It is read on a thread of its own, which then answers questions.
    pub fn open_table(&mut self, ctx: &Context, path: String) {
        let known = self.tables.iter().find(|t| matches!(&t.source, Source::File { path: p, .. } if *p == path));
        if let Some(id) = known.map(|t| t.id) {
            return self.show_table(id);
        }
        self.witness_table(&path);
        let id = self.new_id();
        let (questions, asked) = channel();
        let post = self.posting(ctx);
        let file = path.clone();
        thread::spawn(move || answer(Path::new(&file), asked, |told| post(Event::Told(id, told))));
        self.tables.push(Viewer::new(id, Source::File { path, questions }));
        self.show_table(id);
    }

    /// The same file as text.
    pub fn open_as_text(&mut self, ctx: &Context, path: String) {
        self.read(ctx, Machine::Local, path, crate::app::Purpose::Open);
    }

    pub fn finish_table(&mut self, id: u64, told: Told) {
        if let Some(viewer) = self.tables.iter_mut().find(|t| t.id == id) {
            viewer.take(told);
        }
    }

    /// Whether files on show are different now.
    pub fn check_tables(&mut self) {
        for viewer in &self.tables {
            if let Source::File { questions, .. } = &viewer.source {
                _ = questions.send(Question::Fresh);
            }
        }
    }

    /// Ask what the table on show has to know, and take in the answers.
    pub fn follow_tables(&mut self) {
        for session in &mut self.sessions {
            for told in std::mem::take(&mut session.told) {
                for viewer in self.tables.iter_mut().filter(|t| matches!(t.source, Source::Variable { language, .. } if language == session.language)) {
                    viewer.take(told.clone());
                }
            }
        }
        let ticket = self.new_id();
        let Some(id) = self.table else { return };
        let Some(viewer) = self.tables.iter_mut().find(|t| t.id == id) else { return };
        match &viewer.source {
            Source::File { questions, .. } => {
                let questions = questions.clone();
                if let Some(question) = viewer.question(ticket) {
                    _ = questions.send(question);
                }
            }
            Source::Variable { language, name } => {
                let (language, name) = (*language, name.clone());
                let session = self.sessions.iter().find(|s| s.language == language).filter(|s| s.is_open());
                let Some(session) = session else {
                    viewer.trouble.get_or_insert_with(|| format!("{} was started afresh. Run the code that makes this table again.", language.name()));
                    (viewer.waiting, viewer.held, viewer.head) = (None, None, None);
                    return;
                };
                if viewer.seen != session.looked {
                    viewer.seen = session.looked;
                    viewer.trouble = None;
                    viewer.renew();
                }
                if let Some((kind, words)) = viewer.question(ticket).and_then(|q| q.words()) {
                    session.look(kind, &name, &words);
                }
            }
        }
    }

    /// The names of the columns of a variable, for whoever types them.
    pub fn columns_of(&self, language: Language, name: &str) -> &[String] {
        let session = self.sessions.iter().find(|s| s.language == language);
        session.and_then(|s: &Session| s.variables.iter().find(|v| v.name == name)).map_or(&[], |v| &v.columns)
    }
}

// ---- Files

/// A file with values, held as text with the place of every cell.
struct Sheet {
    text: String,
    cells: Vec<Range<u32>>,
    /// Where each row starts in `cells`, and where the last one ends.
    rows: Vec<usize>,
    names: Vec<String>,
    numbers: Vec<bool>,
}

impl Sheet {
    fn read(path: &Path) -> Result<Self, String> {
        let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        if size > MAX_FILE {
            return Err("The file is larger than 1 GB".into());
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        Ok(Self::new(decode(bytes), path.extension().is_some_and(|e| !e.eq_ignore_ascii_case("csv"))))
    }

    fn new(text: String, tabs: bool) -> Self {
        let by = if tabs { b'\t' } else { separator(&text) };
        let (cells, rows) = split(&text, by);
        let mut sheet = Self { text, cells, rows, names: Vec::new(), numbers: Vec::new() };
        if sheet.rows.len() < 2 {
            return sheet;
        }
        let first: Vec<String> = (0..sheet.rows[1]).map(|j| sheet.cell(0, j).unwrap_or_default()).collect();
        // Without names at the top, the first row is a row like any other.
        let named = first.iter().all(|n| number(n).is_none()) && first.iter().any(|n| !n.is_empty());
        let width = sheet.rows.windows(2).take(1000).map(|w| w[1] - w[0]).max().unwrap_or(0);
        sheet.names = (0..width).map(|j| first.get(j).filter(|n| named && !n.is_empty()).cloned().unwrap_or_else(|| format!("Column {}", j + 1))).collect();
        if named {
            sheet.rows.remove(0);
        }
        sheet.numbers = (0..width.min(MAX_COLUMNS)).map(|j| {
            let mut any = false;
            let all = (0..sheet.len()).all(|i| match sheet.raw(i, j) {
                None | Some("NA" | "NaN" | "nan" | "NULL") => true,
                Some(text) => {
                    any = true;
                    number(text).is_some()
                }
            });
            any && all
        }).collect();
        sheet
    }

    fn len(&self) -> usize {
        self.rows.len().saturating_sub(1)
    }

    /// The text between the quotes, or `None` if there is none.
    fn raw(&self, row: usize, column: usize) -> Option<&str> {
        let at = self.rows[row] + column;
        let place = self.cells.get(at).filter(|_| at < self.rows[row + 1])?;
        Some(&self.text[place.start as usize..place.end as usize]).filter(|t| !t.is_empty())
    }

    fn cell(&self, row: usize, column: usize) -> Option<String> {
        let text = self.raw(row, column)?;
        let start = self.cells[self.rows[row] + column].start as usize;
        let quoted = start > 0 && self.text.as_bytes()[start - 1] == b'"';
        Some(if quoted { text.replace("\"\"", "\"") } else { text.to_owned() })
    }

    fn arrange(&self, order: &Order) -> Vec<u32> {
        let mut rows: Vec<u32> = (0..self.len() as u32).collect();
        if !order.holding.is_empty() {
            let wanted = order.holding.to_lowercase();
            rows.retain(|i| (0..self.numbers.len()).any(|j| self.raw(*i as usize, j).is_some_and(|t| t.to_lowercase().contains(&wanted))));
        }
        let Some(by) = order.by.filter(|by| *by < self.numbers.len()) else { return rows };
        // What is missing comes last, whichever way.
        let turn = |o: Ordering| if order.down { o.reverse() } else { o };
        if self.numbers[by] {
            let keys: Vec<Option<f64>> = (0..self.len()).map(|i| self.raw(i, by).and_then(number)).collect();
            rows.sort_by(|a, b| match (keys[*a as usize], keys[*b as usize]) {
                (Some(a), Some(b)) => turn(a.total_cmp(&b)),
                (a, b) => b.is_some().cmp(&a.is_some()),
            });
        } else {
            rows.sort_by(|a, b| match (self.raw(*a as usize, by), self.raw(*b as usize, by)) {
                (Some(a), Some(b)) => turn(a.cmp(b)),
                (a, b) => b.is_some().cmp(&a.is_some()),
            });
        }
        rows
    }

    fn about(&self, column: usize) -> String {
        let mut lines = Vec::new();
        let mut missing = 0;
        if self.numbers.get(column) == Some(&true) {
            let mut known: Vec<f64> = (0..self.len()).filter_map(|i| self.raw(i, column).and_then(number)).collect();
            missing = self.len() - known.len();
            known.sort_by(f64::total_cmp);
            let half = known.len() / 2;
            let middle = if known.len() % 2 == 0 { (known[half - 1] + known[half]) / 2.0 } else { known[half] };
            let mean = known.iter().sum::<f64>() / known.len() as f64;
            for (what, value) in [("Smallest", known[0]), ("Mean", mean), ("Median", middle), ("Largest", known[known.len() - 1])] {
                lines.push(format!("{what}: {}", short(value)));
            }
        } else {
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for i in 0..self.len() {
                match self.raw(i, column) {
                    Some(text) => *counts.entry(text).or_default() += 1,
                    None => missing += 1,
                }
            }
            lines.push(format!("{} different values", many(counts.len())));
            let mut counts: Vec<_> = counts.into_iter().collect();
            counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
            lines.extend(counts.iter().take(6).map(|(text, n)| format!("{}: {}", text.replace(['\r', '\n'], " "), many(*n))));
        }
        lines.push(format!("Missing: {}", many(missing)));
        lines.join("\n")
    }
}

/// Reads the file, and answers questions until nobody wants to know more.
fn answer(path: &Path, questions: Receiver<Question>, mut tell: impl FnMut(Told) -> bool) {
    let state = || std::fs::metadata(path).ok().map(|m| (m.len(), m.modified().ok()));
    let mut read = (state(), Sheet::read(path));
    let mut arranged: Option<(Order, Vec<u32>)> = None;
    while let Ok(question) = questions.recv() {
        let told = match (question, &read.1) {
            (Question::Fresh, _) => {
                let now = state();
                if now == read.0 {
                    continue;
                }
                read = (now, Sheet::read(path));
                arranged = None;
                Told::Changed
            }
            (Question::Page { ticket, .. } | Question::About { ticket, .. }, Err(why)) => Told::Nothing { ticket, why: why.clone() },
            (Question::About { ticket, column }, Ok(sheet)) => Told::About { ticket, column, text: sheet.about(column) },
            (Question::Page { ticket, start, order }, Ok(sheet)) => {
                if arranged.as_ref().is_none_or(|(o, _)| *o != order) {
                    arranged = Some((order.clone(), sheet.arrange(&order)));
                }
                let rows = arranged.as_ref().map_or(&[][..], |(_, rows)| rows);
                let width = sheet.numbers.len();
                let part = rows.iter().skip(start).take(BLOCK).map(|i| (0..width).map(|j| sheet.cell(*i as usize, j).map(cut)).collect());
                let kinds = sheet.numbers.iter().map(|n| (if *n { "number" } else { "text" }.to_owned(), *n)).collect();
                let head = Head { rows: rows.len(), all: sheet.len(), columns: sheet.names.len(), names: sheet.names[..width].to_vec(), kinds };
                Told::Page { ticket, start, head, rows: part.collect() }
            }
        };
        if !tell(told) {
            return;
        }
    }
}

/// Nobody reads more than this in a cell.
fn cut(mut text: String) -> String {
    if let Some((at, _)) = text.char_indices().nth(500) {
        text.truncate(at);
        text.push('…');
    }
    text
}

/// Files from Excel and older programs are often not in UTF-8. Western ones can still be read.
fn decode(bytes: Vec<u8>) -> String {
    let text = String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|b| *b as char).collect());
    text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text)
}

/// The character that comes up equally often in the first lines.
fn separator(text: &str) -> u8 {
    let score = |by: u8| {
        let lines: Vec<usize> = text.lines().take(20).filter(|l| !l.trim().is_empty()).map(|line| {
            let mut quoted = false;
            line.bytes().filter(|b| {
                quoted ^= *b == b'"';
                !quoted && *b == by
            }).count()
        }).collect();
        let first = lines.first().copied().unwrap_or(0);
        (lines.iter().filter(|n| first > 0 && **n == first).count(), first)
    };
    // The first one wins if two are as good.
    [b',', b';', b'\t', b'|'].into_iter().rev().max_by_key(|by| score(*by)).unwrap_or(b',')
}

fn split(text: &str, by: u8) -> (Vec<Range<u32>>, Vec<usize>) {
    let bytes = text.as_bytes();
    let (mut cells, mut rows) = (Vec::new(), vec![0]);
    let mut at = 0;
    while at < bytes.len() {
        let place = if bytes[at] == b'"' {
            let start = at + 1;
            at = start;
            while at < bytes.len() && (bytes[at] != b'"' || bytes.get(at + 1) == Some(&b'"')) {
                at += if bytes[at] == b'"' { 2 } else { 1 };
            }
            let end = at.min(bytes.len());
            // Whatever follows the quotes does not belong there.
            while at < bytes.len() && bytes[at] != by && bytes[at] != b'\n' {
                at += 1;
            }
            start..end
        } else {
            let start = at;
            while at < bytes.len() && bytes[at] != by && bytes[at] != b'\n' {
                at += 1;
            }
            let end = if at > start && bytes[at - 1] == b'\r' && bytes.get(at).is_none_or(|b| *b == b'\n') { at - 1 } else { at };
            start..end
        };
        let first = rows[rows.len() - 1] == cells.len();
        let over = bytes.get(at) != Some(&by);
        at += 1;
        // Empty lines are not rows.
        if !(first && over && place.is_empty() && bytes.get(place.start.wrapping_sub(1)) != Some(&b'"')) {
            cells.push(place.start as u32..place.end as u32);
            if !over && at >= bytes.len() {
                cells.push(bytes.len() as u32..bytes.len() as u32);
            }
        }
        if (over || at >= bytes.len()) && rows[rows.len() - 1] != cells.len() {
            rows.push(cells.len());
        }
    }
    (cells, rows)
}

fn number(text: &str) -> Option<f64> {
    let text = text.trim();
    // Words such as "inf" and "nan" are not numbers here.
    text.bytes().any(|b| b.is_ascii_digit()).then(|| text.parse().ok())?
}

/// Ten digits that count.
fn short(value: f64) -> String {
    format!("{value:.9e}").parse::<f64>().map_or(String::new(), |v| v.to_string())
}

pub fn many(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Answers for a session that is not there.
#[cfg(any(test, feature = "shot"))]
pub mod pretend {
    use super::*;

    /// Turns a file into something that answers like a script.
    pub struct Desk(Sheet);

    impl Desk {
        pub fn new(text: &str) -> Self {
            Self(Sheet::new(text.replace("\r\n", "\n"), false))
        }

        /// The answer to a question of this kind: its kind and text.
        pub fn answer(&self, kind: &str, asked: &str) -> (&'static str, String) {
            let words: Vec<&str> = asked.splitn(6, '\n').collect();
            let cell = |t: &str| t.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n");
            if kind == "about" {
                return ("about", format!("{asked}\n{}", self.0.about(words[1].parse().unwrap())));
            }
            let order = Order { by: words[3].parse().ok(), down: words[4] == "1", holding: words[5].into() };
            let rows = self.0.arrange(&order);
            let start: usize = words[1].parse().unwrap();
            let mut lines = vec![format!("{}\t{start}\t{}\t{}\t{}", words[0], rows.len(), self.0.len(), self.0.names.len())];
            lines.push(self.0.names.join("\t"));
            lines.push(self.0.numbers.iter().map(|n| if *n { "#number" } else { "character" }).collect::<Vec<_>>().join("\t"));
            for i in rows.iter().skip(start).take(BLOCK) {
                let cells = (0..self.0.numbers.len()).map(|j| self.0.cell(*i as usize, j).map_or(NOTHING.into(), |t| cell(&t)));
                lines.push(cells.collect::<Vec<_>>().join("\t"));
            }
            ("table", lines.join("\n"))
        }

        /// The line about it in the list of variables.
        pub fn line(&self, name: &str) -> String {
            let names = self.0.names.join("\u{1f}");
            format!("table\t{name}\tdata.frame\t{} × {}\t{}\t{names}", many(self.0.len()), self.0.names.len(), self.0.names.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(text: &str) -> Sheet {
        Sheet::new(text.into(), false)
    }

    fn all(sheet: &Sheet, order: Order) -> Vec<Vec<String>> {
        let rows = sheet.arrange(&order);
        rows.iter().map(|i| (0..sheet.names.len()).map(|j| sheet.cell(*i as usize, j).unwrap_or("-".into())).collect()).collect()
    }

    #[test]
    fn values_in_files_are_told_apart() {
        let s = sheet("id,name,note\r\n1,\"Li, Wei\",\"said \"\"yes\"\"\"\r\n\r\n2,Ana,\r\n3,\"two\nlines\",x");
        assert_eq!(s.names, ["id", "name", "note"]);
        assert_eq!(all(&s, Order::default()), [["1", "Li, Wei", "said \"yes\""], ["2", "Ana", "-"], ["3", "two\nlines", "x"]]);
        assert_eq!(s.numbers, [true, false, false]);
        // Semicolons, because the comma is in the numbers.
        let s = sheet("a;b\n1,5;x\n2,5;y\n");
        assert_eq!((s.names.len(), s.len()), (2, 2));
        // No names at the top, and rows of different lengths.
        let s = sheet("1,2\n3,4,5\n6\n");
        assert_eq!(s.names, ["Column 1", "Column 2", "Column 3"]);
        assert_eq!(all(&s, Order::default()), [["1", "2", "-"], ["3", "4", "5"], ["6", "-", "-"]]);
        // One column, and values that are empty but were written down.
        let s = sheet("word\n\"\"\nb\n");
        assert_eq!(all(&s, Order::default()), [["-"], ["b"]]);
        assert_eq!(sheet("a,b\n1,").rows.len(), 2, "a comma at the very end is followed by an empty value");
        for odd in ["", "\n\n", "\"", "\"a", "a", ",", "\"a\"\"", ",\n,"] {
            let s = sheet(odd);
            _ = all(&s, Order { holding: "a".into(), ..Order::default() });
        }
        assert_eq!(decode(vec![0xef, 0xbb, 0xbf, b'a']), "a");
        assert_eq!(decode(vec![b'J', 0xfc, b'r', b'g']), "Jürg");
    }

    #[test]
    fn rows_can_be_sorted_and_picked() {
        let s = sheet("n,w\n10,b\n9,B\n,a\nNA,c\n-1.5,ab\n");
        let first = |order: Order| all(&s, order).into_iter().map(|r| r[1].clone()).collect::<Vec<_>>();
        assert_eq!(first(Order { by: Some(0), ..Order::default() }), ["ab", "B", "b", "a", "c"], "numbers go by size, missing ones are last");
        assert_eq!(first(Order { by: Some(0), down: true, ..Order::default() }), ["b", "B", "ab", "a", "c"]);
        assert_eq!(first(Order { by: Some(1), ..Order::default() }), ["B", "a", "ab", "b", "c"]);
        assert_eq!(first(Order { holding: "B".into(), ..Order::default() }), ["b", "B", "ab"]);
        assert_eq!(s.about(0), "Smallest: -1.5\nMean: 5.833333333\nMedian: 9\nLargest: 10\nMissing: 2");
        assert_eq!(sheet("w\nx\ny\nx\n").about(0), "2 different values\nx: 2\ny: 1\nMissing: 0");
        assert_eq!((many(0), many(999), many(1_234_567)), ("0".into(), "999".into(), "1,234,567".into()));
    }

    fn page(viewer: &mut Viewer, ticket: u64) -> (usize, Order) {
        match viewer.question(ticket) {
            Some(Question::Page { start, order, .. }) => (start, order),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_viewer_asks_for_what_it_shows_and_nothing_else() {
        let mut v = Viewer::new(1, Source::Variable { language: Language::R, name: "x".into() });
        let head = Head { rows: 1000, all: 1000, columns: 1, names: vec!["a".into()], kinds: vec![("number".into(), true)] };
        let rows = |start: usize| (start..start + BLOCK).map(|i| vec![Some(i.to_string())]).collect::<Vec<_>>();
        assert_eq!(page(&mut v, 1), (0, Order::default()));
        assert!(v.question(2).is_none(), "one at a time");
        v.take(Told::Page { ticket: 1, start: 0, head: head.clone(), rows: rows(0) });
        assert_eq!(v.row(7).unwrap()[0].as_deref(), Some("7"));
        v.visible = 0..30;
        assert!(v.question(3).is_none(), "everything is there");
        v.visible = 390..420;
        assert_eq!(page(&mut v, 4).0, 300);
        // While that is on its way, the user sorts. The old rows stay until the new ones are there.
        v.sort(0);
        assert!(v.is_behind());
        v.take(Told::Page { ticket: 4, start: 300, head: head.clone(), rows: rows(300) });
        assert_eq!(page(&mut v, 5), (0, Order { by: Some(0), ..Order::default() }));
        assert!(v.row(7).is_some());
        v.take(Told::Page { ticket: 4, start: 0, head: head.clone(), rows: rows(500) });
        assert!(v.is_behind(), "that was an old answer");
        v.take(Told::Page { ticket: 5, start: 0, head: head.clone(), rows: rows(900) });
        assert_eq!(v.row(0).unwrap()[0].as_deref(), Some("900"));
        assert!(!v.is_behind() && v.row(310).is_none());
        // New values stay where they are.
        v.visible = 210..240;
        v.renew();
        assert_eq!(page(&mut v, 6).0, 200);
        v.take(Told::Nothing { ticket: 6, why: "It is not there any more.".into() });
        assert!(v.head.is_none() && v.trouble.is_some());
        assert!(v.question(7).is_none(), "it does not ask again and again");
        v.renew();
        assert!(v.question(8).is_some());
    }

    #[test]
    fn what_scripts_say_is_understood() {
        let same = |s: &str| s.replace("\\t", "\t").replace("\\n", "\n");
        let found = variables("value\tb\tnumber\t\t1\t\nfunction\ta\tfunction\t\t(x)\t\ntable\tz\tdata.frame\t2 × 2\tp, q\tp\u{1f}q\nvalues\tA\tnumber\t3\t1, 2, 3\t", same);
        assert_eq!(found.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["z", "A", "b", "a"]);
        assert_eq!(found[0].columns, ["p", "q"]);
        assert!(found[1].opens() && !found[2].opens());
        let page = told("table", "7\t0\t2\t5\t2\nid\tnote\n#number\tcharacter\n1\ta\\tb\n2\t\u{1f}", same).unwrap();
        let Told::Page { ticket: 7, start: 0, head, rows } = page else { panic!("{page:?}") };
        assert_eq!((head.rows, head.all, head.columns), (2, 5, 2));
        assert_eq!(head.kinds, [("number".into(), true), ("character".into(), false)]);
        assert_eq!(rows, [[Some("1".into()), Some("a\tb".into())], [Some("2".into()), None]]);
        assert_eq!(told("about", "8\n1\nMean: 2\nMissing: 0", same), Some(Told::About { ticket: 8, column: 1, text: "Mean: 2\nMissing: 0".into() }));
        assert_eq!(told("nothing", "9\nno", same), Some(Told::Nothing { ticket: 9, why: "no".into() }));
        assert!(told("table", "what", same).is_none());
        let asked = Question::Page { ticket: 3, start: 100, order: Order { by: Some(2), down: true, holding: "a\nb".into() } };
        assert_eq!(asked.words(), Some(("table", "3\n100\n100\n2\n1\na b".into())));
    }
}
