//! Maps from R: layers of places, what is wrong with them, and what they have to do with each other.
//!
//! R reads the files and knows the coordinate systems, see `assets/run/chevron_maps.R`. It answers one question at a
//! time, as it does about tables. The picture is made in `map_paint.rs`, on a thread of its own. Agents hear what is
//! wrong with a layer and what its columns are called, but never where anything is, see `Summary`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use eframe::egui::{Context, TextureHandle};
use serde::{Deserialize, Serialize};

use crate::app::{App, Event};
use crate::document::file_name;
use crate::machine::Machine;
use crate::map_paint::{self, Aim, Done, Drawn, Order, Placed, View};
use crate::memory::same_path;
use crate::session::Language;
use crate::table::many;

/// Stands for a missing value.
const NOTHING: &str = "\u{1f}";
/// How many classes a column with numbers is shown in.
pub const CLASSES: usize = 5;
/// How many words get a colour of their own. More of them cannot be told apart by everybody.
pub const WORDS: usize = 3;
/// The colour for all other words, and for places without a value.
pub const OTHERS: u8 = WORDS as u8;
pub const NONE: u8 = u8::MAX;

/// Files that open as a map.
pub fn is_map(path: &str) -> bool {
    let ending = path.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    matches!(ending.as_deref(), Some("geojson" | "gpkg" | "shp"))
}

// ---- Shapes

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartKind {
    Dot,
    Line,
    /// The outer border of an area.
    Ring,
    Hole,
}

impl PartKind {
    pub fn kind(self) -> Kind {
        match self {
            Self::Dot => Kind::Points,
            Self::Line => Kind::Lines,
            Self::Ring | Self::Hole => Kind::Areas,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Part {
    pub kind: PartKind,
    pub points: Range<u32>,
}

/// The places of a layer, in longitude and latitude if anybody knows them.
#[derive(Default, PartialEq, Debug)]
pub struct Shapes {
    pub points: Vec<[f64; 2]>,
    pub parts: Vec<Part>,
    /// The parts of each shape.
    pub shapes: Vec<Range<u32>>,
}

impl Shapes {
    /// Take in well-known binary, one shape after the other.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut out = Self::default();
        let mut from = Reader { bytes, at: 0, little: true };
        while from.at < bytes.len() {
            let start = out.parts.len() as u32;
            from.shape(&mut out, 0)?;
            out.shapes.push(start..out.parts.len() as u32);
        }
        Some(out)
    }

    /// Whether anything in it is of this kind. A layer can have areas, lines and points at once.
    pub fn has(&self, kind: Kind) -> bool {
        self.parts.iter().any(|p| p.kind.kind() == kind)
    }

    pub fn mixed(&self) -> bool {
        [Kind::Points, Kind::Lines, Kind::Areas].into_iter().filter(|k| self.has(*k)).count() > 1
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    little: bool,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let part = self.bytes.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        Some(part)
    }

    fn number(&mut self) -> Option<u32> {
        let part = self.take()?;
        Some(if self.little { u32::from_le_bytes(part) } else { u32::from_be_bytes(part) })
    }

    fn point(&mut self) -> Option<[f64; 2]> {
        let mut one = || {
            let part = self.take()?;
            Some(if self.little { f64::from_le_bytes(part) } else { f64::from_be_bytes(part) })
        };
        Some([one()?, one()?])
    }

    fn part(&mut self, out: &mut Shapes, kind: PartKind, count: u32) -> Option<()> {
        // A broken file must not ask for more memory than it has bytes.
        if count as usize > (self.bytes.len() - self.at) / 16 {
            return None;
        }
        let start = out.points.len() as u32;
        for _ in 0..count {
            let point = self.point()?;
            // A place without coordinates is written as one that is not a number.
            if point.iter().all(|p| p.is_finite()) {
                out.points.push(point);
            }
        }
        let end = out.points.len() as u32;
        if end > start {
            out.parts.push(Part { kind, points: start..end });
        }
        Some(())
    }

    fn shape(&mut self, out: &mut Shapes, depth: usize) -> Option<()> {
        self.little = self.take::<1>()? == [1];
        match self.number()? {
            1 => self.part(out, PartKind::Dot, 1),
            2 => {
                let count = self.number()?;
                self.part(out, PartKind::Line, count)
            }
            3 => {
                for ring in 0..self.number()? {
                    let count = self.number()?;
                    self.part(out, if ring == 0 { PartKind::Ring } else { PartKind::Hole }, count)?;
                }
                Some(())
            }
            4..=7 if depth < 8 => {
                for _ in 0..self.number()? {
                    self.shape(out, depth + 1)?;
                }
                Some(())
            }
            _ => None,
        }
    }
}

// ---- What R says about a layer

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum Level {
    /// What is calculated from it will be wrong.
    Wrong,
    /// It may be meant, but it is worth a look.
    Look,
    Note,
}

/// Something to know about a layer, and the code that helps.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub level: Level,
    pub say: String,
    #[serde(default)]
    pub code: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Points,
    Lines,
    Areas,
    Nothing,
}

/// How much is known about where a layer is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Where {
    Known,
    /// It has a system that is not the right one. It is shown where R takes it to be.
    Doubted,
    /// Longitude and latitude, as far as anybody can tell.
    Guessed,
    /// Some plane of its own.
    Plane,
    Nowhere,
}

pub struct About {
    pub edition: u64,
    pub place: Where,
    /// Areas if there are any, then lines, then points.
    pub kind: Kind,
    /// How many shapes were drawn, and how many there are.
    pub drawn: usize,
    pub all: usize,
    /// The coordinate system, its number, and what its numbers count.
    pub system: String,
    pub code: String,
    pub unit: String,
    /// The columns, and whether they hold numbers.
    pub columns: Vec<(String, bool)>,
    pub findings: Vec<Finding>,
    pub shapes: Arc<Shapes>,
}

impl About {
    /// The coordinate system in words that say what it is about.
    pub fn system(&self) -> String {
        if self.system.is_empty() {
            return "No coordinate system".into();
        }
        let code = if self.code.is_empty() { String::new() } else { format!(" (EPSG {})", self.code) };
        let unit = if self.unit.is_empty() { String::new() } else { format!(", in {}", self.unit) };
        format!("{}{code}{unit}", self.system)
    }

    pub fn count(&self) -> String {
        let (one, more) = match self.kind {
            _ if self.shapes.mixed() => ("place", "places"),
            Kind::Points => ("point", "points"),
            Kind::Lines => ("line", "lines"),
            Kind::Areas => ("area", "areas"),
            Kind::Nothing => ("row", "rows"),
        };
        let all = format!("{} {}", many(self.all), if self.all == 1 { one } else { more });
        if self.drawn < self.all { format!("{all}, {} of them shown", many(self.drawn)) } else { all }
    }
}

pub type Cells = Vec<Option<String>>;

pub enum Told {
    /// Nothing is different.
    Same { ticket: u64 },
    Layer { ticket: u64, about: Box<About> },
    Values { ticket: u64, edition: u64, column: String, values: Cells },
    Place { ticket: u64, edition: u64, shape: usize, row: usize, values: Row },
    /// It did not work: why, and code that helps.
    Nothing { ticket: u64, why: String, code: String },
}

impl Told {
    fn ticket(&self) -> u64 {
        match self {
            Self::Same { ticket } | Self::Layer { ticket, .. } | Self::Values { ticket, .. } | Self::Place { ticket, .. } | Self::Nothing { ticket, .. } => *ticket,
        }
    }
}

/// Take in an answer. `fetch` reads the temporary file that has the shapes.
pub fn told(kind: &str, text: &str, unescape: fn(&str) -> String, fetch: impl Fn(&str) -> Result<Vec<u8>, String>) -> Option<Told> {
    let mut lines = text.split('\n');
    let first: Vec<String> = lines.next()?.split('\t').map(unescape).collect();
    let ticket = first.first()?.trim().parse().ok()?;
    let number = |at: usize| first.get(at)?.trim().parse::<u64>().ok();
    let cell = |text: &str| (text != NOTHING).then(|| unescape(text));
    match kind {
        "map" if first.get(1)? == "same" => Some(Told::Same { ticket }),
        "map" => {
            let shapes = fetch(first.get(3)?).and_then(|b| Shapes::read(&b).ok_or_else(|| "it is damaged".into()));
            let shapes = match shapes {
                Ok(shapes) => shapes,
                Err(why) => return Some(Told::Nothing { ticket, why: format!("The map could not be shown: {why}"), code: String::new() }),
            };
            let mut row = || lines.next().map_or(Vec::new(), |l| l.split('\t').map(unescape).collect::<Vec<_>>());
            let (system, names, kinds) = (row(), row(), row());
            let part = |at: usize| system.get(at).cloned().unwrap_or_default();
            let columns = names.into_iter().zip(kinds.iter().map(|k| k == "#").chain(std::iter::repeat(false))).filter(|(name, _)| !name.is_empty()).collect();
            let (system, code, unit) = (part(0), part(1), part(2));
            let findings = lines
                .filter_map(|line| {
                    let mut fields = line.split('\t').map(unescape);
                    let level = match fields.next()?.as_str() {
                        "wrong" => Level::Wrong,
                        "look" => Level::Look,
                        _ => Level::Note,
                    };
                    Some(Finding { level, say: fields.next()?, code: fields.next().unwrap_or_default() })
                })
                .collect();
            let about = About {
                edition: number(2)?,
                place: match first.get(4)?.as_str() {
                    "known" => Where::Known,
                    "doubted" => Where::Doubted,
                    "guessed" => Where::Guessed,
                    "flat" => Where::Plane,
                    _ => Where::Nowhere,
                },
                kind: match first.get(5)?.as_str() {
                    "points" => Kind::Points,
                    "lines" => Kind::Lines,
                    "areas" => Kind::Areas,
                    _ => Kind::Nothing,
                },
                drawn: number(6)? as usize,
                all: number(7)? as usize,
                system,
                code,
                unit,
                columns,
                findings,
                shapes: Arc::new(shapes),
            };
            Some(Told::Layer { ticket, about: Box::new(about) })
        }
        "values" => Some(Told::Values { ticket, edition: number(1)?, column: first.get(2)?.clone(), values: lines.map(cell).collect() }),
        "place" => {
            let values = lines.filter_map(|line| line.split_once('\t').map(|(name, value)| (unescape(name), cell(value)))).collect();
            Some(Told::Place { ticket, edition: number(1)?, shape: number(2)? as usize, row: number(3)? as usize, values })
        }
        _ => Some(Told::Nothing { ticket, why: lines.next().unwrap_or_default().to_owned(), code: lines.collect::<Vec<_>>().join("\n") }),
    }
}

// ---- Colours for values

/// The colour of each shape, as a number, and what the colours stand for.
#[derive(Debug, PartialEq)]
pub struct Shade {
    pub numbers: bool,
    pub of: Arc<Vec<u8>>,
    /// The colour, what it stands for, and how many shapes have it.
    pub legend: Vec<(u8, String, usize)>,
}

/// A number the way people write it, with no more digits than help.
fn plain(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let digits = (3 - value.abs().log10().floor() as i32).clamp(0, 9) as usize;
    if value.abs() >= 1e15 {
        return format!("{value:.3e}");
    }
    let text = format!("{:.digits$}", value.abs());
    let (whole, rest) = text.split_once('.').unwrap_or((&text, ""));
    let rest = rest.trim_end_matches('0');
    let whole = many(whole.parse().unwrap_or(0));
    format!("{}{whole}{}{rest}", if value < 0.0 { "−" } else { "" }, if rest.is_empty() { "" } else { "." })
}

impl Shade {
    pub fn new(values: &Cells, numbers: bool) -> Self {
        let (of, mut legend) = if numbers { Self::by_size(values) } else { Self::by_word(values) };
        let none = of.iter().filter(|c| **c == NONE).count();
        if none > 0 {
            legend.push((NONE, "No value".into(), none));
        }
        Self { numbers, of: Arc::new(of), legend }
    }

    /// Five classes with about as many places in each.
    fn by_size(values: &Cells) -> (Vec<u8>, Vec<(u8, String, usize)>) {
        let values: Vec<Option<f64>> = values.iter().map(|v| v.as_deref()?.trim().parse().ok().filter(|v: &f64| v.is_finite())).collect();
        let mut sorted: Vec<f64> = values.iter().flatten().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let mut different = sorted.clone();
        different.dedup();
        // The largest value of each class.
        let mut ends: Vec<f64> = if different.len() <= CLASSES {
            different
        } else {
            (1..=CLASSES).map(|i| sorted[(sorted.len() * i).div_ceil(CLASSES) - 1]).collect()
        };
        ends.dedup();
        let class = |value: f64| ends.partition_point(|end| *end < value);
        // With few classes, the colours are further apart.
        let colour = |class: usize| match ends.len() {
            0 | 1 => 2,
            n => (class * (CLASSES - 1)).div_ceil(n - 1).min(CLASSES - 1) as u8,
        };
        let mut found = vec![(f64::INFINITY, f64::NEG_INFINITY, 0); ends.len()];
        let of = values
            .iter()
            .map(|value| {
                let Some(value) = value else { return NONE };
                let (least, most, count) = &mut found[class(*value)];
                (*least, *most, *count) = (least.min(*value), most.max(*value), *count + 1);
                colour(class(*value))
            })
            .collect();
        let legend = found.iter().enumerate().map(|(i, (least, most, count))| {
            let (least, most) = (plain(*least), plain(*most));
            (colour(i), if least == most { least } else { format!("{least} – {most}") }, *count)
        });
        (of, legend.collect())
    }

    /// The words that are there most often, and all others together.
    fn by_word(values: &Cells) -> (Vec<u8>, Vec<(u8, String, usize)>) {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for value in values.iter().flatten() {
            *counts.entry(value).or_default() += 1;
        }
        let mut words: Vec<(&str, usize)> = counts.into_iter().collect();
        words.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let place: HashMap<&str, u8> = words.iter().take(WORDS).enumerate().map(|(i, (word, _))| (*word, i as u8)).collect();
        let of = values.iter().map(|v| v.as_deref().map_or(NONE, |v| place.get(v).copied().unwrap_or(OTHERS))).collect();
        let mut legend: Vec<(u8, String, usize)> = words.iter().take(WORDS).enumerate().map(|(i, (word, count))| (i as u8, (*word).to_owned(), *count)).collect();
        let rest = words.len().saturating_sub(WORDS);
        if rest > 0 {
            legend.push((OTHERS, format!("{} others", many(rest)), words[WORDS..].iter().map(|w| w.1).sum()));
        }
        (of, legend)
    }
}

// ---- Maps

#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    Variable(String),
    File(String),
}

impl Source {
    pub fn title(&self) -> &str {
        match self {
            Self::Variable(name) => name,
            Self::File(path) => file_name(path),
        }
    }

    pub fn file(&self) -> Option<&str> {
        match self {
            Self::Variable(_) => None,
            Self::File(path) => Some(path),
        }
    }

    /// The way the script expects it.
    fn words(&self) -> (&'static str, &str) {
        match self {
            Self::Variable(name) => ("variable", name),
            Self::File(path) => ("file", path),
        }
    }

    /// What the layer is called in R code.
    fn in_code(&self) -> String {
        match self {
            Self::Variable(name) => name.clone(),
            Self::File(path) => {
                let name = file_name(path);
                let name = name.rsplit_once('.').map_or(name, |n| n.0);
                let name: String = name.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '.' }).collect();
                if name.starts_with(|c: char| c.is_alphabetic() || c == '.') { name } else { format!("X{name}") }
            }
        }
    }
}

pub struct Layer {
    pub id: u64,
    pub source: Source,
    pub shown: bool,
    pub about: Option<About>,
    /// Why there is nothing to see, and code that helps.
    pub trouble: Option<(String, String)>,
    /// The column that gives the colours.
    pub by: Option<String>,
    pub shade: Option<Shade>,
    values: HashMap<String, Cells>,
    /// Columns that could not be had.
    refused: HashSet<String>,
    waiting: Option<u64>,
    /// It may be different now.
    stale: bool,
    /// The state of the session that it has seen.
    seen: Option<u64>,
}

impl Layer {
    fn new(id: u64, source: Source) -> Self {
        Self { id, source, shown: true, about: None, trouble: None, by: None, shade: None, values: HashMap::new(), refused: HashSet::new(), waiting: None, stale: true, seen: None }
    }

    /// The column that says what a place is called.
    pub fn names(&self) -> Option<&str> {
        self.about.as_ref()?.columns.iter().find(|(_, numbers)| !numbers).map(|(name, _)| name.as_str())
    }

    pub fn value(&self, column: &str, shape: usize) -> Option<&str> {
        self.values.get(column)?.get(shape)?.as_deref()
    }

    /// Forget what R said, because it is gone.
    fn clear(&mut self) {
        (self.about, self.shade, self.waiting, self.stale, self.seen) = (None, None, None, true, None);
        self.values.clear();
        self.refused.clear();
    }

    /// Give its places colours by a column, or all the same one.
    pub fn shade_by(&mut self, column: Option<String>) {
        self.by = column;
        self.refused.clear();
        self.colour();
    }

    fn colour(&mut self) {
        let numbers = |about: &About, by: &str| about.columns.iter().any(|(name, numbers)| name == by && *numbers);
        self.shade = self.by.as_ref().and_then(|by| Some(Shade::new(self.values.get(by)?, numbers(self.about.as_ref()?, by))));
    }
}

/// What two layers have to do with each other.
#[derive(Clone, PartialEq, Debug)]
pub enum Between {
    /// So many of the points of the first are in none of the areas of the second.
    Outside { points: u64, areas: u64, count: usize, of: usize },
    /// They are so many kilometres apart. The first one may have its numbers in the wrong order. Being far apart is a mistake.
    Apart { one: u64, other: u64, kilometres: f64, turned: bool, far: bool },
}

/// What a table says about one place: the names of its columns, and their values.
pub type Row = Vec<(String, Option<String>)>;

/// The place that was clicked.
pub struct Picked {
    pub layer: u64,
    pub shape: usize,
    /// Its row, counted from 1, and what the table says about it.
    pub row: Option<(usize, Row)>,
    refused: bool,
}

/// One map with a tab of its own.
pub struct Map {
    pub id: u64,
    pub layers: Vec<Layer>,
    pub picked: Option<Picked>,
    /// What to look at. The painter turns anything else into a view.
    pub aim: Aim,
    /// Goes up whenever the map should show something else. Pictures that were ordered before do not count then.
    pub aimed: u64,
    pub picture: Option<Picture>,
    /// Where every layer is on the picture.
    pub placed: Vec<Placed>,
    pub between: Vec<Between>,
    /// The order that was given last.
    ordered: Option<Order>,
    painter: Sender<Order>,
}

pub struct Picture {
    pub texture: TextureHandle,
    pub view: View,
    pub size: [f32; 2],
    pub projection: map_paint::Projection,
}

impl Map {
    pub fn title(&self) -> &str {
        self.layers.first().map_or("Map", |l| l.source.title())
    }

    pub fn layer(&self, id: u64) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    /// What there is to know about the layers together. Agents do not hear how far apart they are.
    pub fn findings(&self, for_agents: bool) -> Vec<Finding> {
        let mut out = Vec::new();
        let source = |id: u64| self.layer(id).map(|l| (l.source.title(), l.source.in_code()));
        for between in &self.between {
            match between {
                Between::Apart { one, other, kilometres, turned, far: wrong } => {
                    let (Some((one, _)), Some((other, _))) = (source(*one), source(*other)) else { continue };
                    let far = if for_agents { String::new() } else if *kilometres >= 1.0 { format!(" They are {} km apart.", many(kilometres.round() as usize)) } else { " They are close, but do not touch.".into() };
                    let turned = if *turned { " With longitude and latitude the other way round, they would fit." } else { "" };
                    out.push(Finding { level: if *wrong { Level::Wrong } else { Level::Look }, say: format!("{one} and {other} have no place in common.{far}{turned}"), code: String::new() });
                }
                Between::Outside { points, areas, count, of } => {
                    let (Some((points, points_in_code)), Some((areas, areas_in_code))) = (source(*points), source(*areas)) else { continue };
                    let some = if count == of { "None".into() } else { format!("{} of {}", many(*count), many(*of)) };
                    let say = if count == of { format!("{some} of the points in {points} is in an area of {areas}.") } else { format!("{some} points in {points} are in none of the areas of {areas}. A match leaves them without one.") };
                    out.push(Finding { level: Level::Look, say, code: format!("{points_in_code}[lengths(sf::st_intersects({points_in_code}, sf::st_transform({areas_in_code}, sf::st_crs({points_in_code})))) == 0, ]") });
                }
            }
        }
        // Layers in different systems are drawn together without trouble, but R does not calculate with them.
        let known: Vec<&Layer> = self.layers.iter().filter(|l| l.about.as_ref().is_some_and(|a| a.place == Where::Known)).collect();
        if let Some((first, rest)) = known.split_first() {
            let system = |l: &Layer| l.about.as_ref().map(|a| (a.system.clone(), a.code.clone()));
            if let Some(other) = rest.iter().find(|l| system(l) != system(first)) {
                let (one, two) = (first.source.in_code(), other.source.in_code());
                let say = format!("{} and {} use different coordinate systems. That is fine to look at. Before you match or measure them, bring them into one.", first.source.title(), other.source.title());
                out.push(Finding { level: Level::Note, say, code: format!("{two} <- sf::st_transform({two}, sf::st_crs({one}))") });
            }
        }
        out.sort_by_key(|f| f.level);
        out
    }

    /// How many things are wrong, and how many are worth a look.
    pub fn count(&self) -> (usize, usize) {
        let mut all = self.findings(false);
        all.extend(self.layers.iter().filter_map(|l| l.about.as_ref()).flat_map(|a| a.findings.clone()));
        let of = |level| all.iter().filter(|f| f.level == level).count();
        (of(Level::Wrong), of(Level::Look))
    }

    pub fn look_at(&mut self, aim: Aim) {
        self.aim = aim;
        self.aimed += 1;
    }

    pub fn pick(&mut self, at: Option<(u64, usize)>) {
        self.picked = at.map(|(layer, shape)| Picked { layer, shape, row: None, refused: false });
    }

    fn take(&mut self, told: Told) {
        let ticket = told.ticket();
        // Older answers are about something else.
        let Some(layer) = self.layers.iter_mut().find(|l| l.waiting == Some(ticket)) else { return };
        layer.waiting = None;
        let id = layer.id;
        match told {
            Told::Same { .. } => (layer.stale, layer.trouble) = (false, None),
            Told::Layer { about, .. } => {
                (layer.stale, layer.trouble) = (false, None);
                layer.values.clear();
                layer.refused.clear();
                layer.by = layer.by.take().filter(|by| about.columns.iter().any(|(name, _)| name == by));
                layer.shade = None;
                if layer.about.replace(*about).is_none() {
                    // Something new has come up, so show all of it.
                    self.look_at(Aim::All);
                }
                if self.picked.as_ref().is_some_and(|p| p.layer == id) {
                    self.picked = None;
                }
            }
            Told::Values { edition, column, values, .. } => {
                if layer.about.as_ref().is_some_and(|a| a.edition == edition) {
                    layer.values.insert(column, values);
                    layer.colour();
                } else {
                    layer.stale = true;
                }
            }
            Told::Place { edition, shape, row, values, .. } => {
                if layer.about.as_ref().is_none_or(|a| a.edition != edition) {
                    layer.stale = true;
                } else if let Some(picked) = self.picked.as_mut().filter(|p| p.layer == id && p.shape == shape) {
                    picked.row = Some((row, values));
                }
            }
            Told::Nothing { why, code, .. } => {
                if layer.stale || layer.about.is_none() {
                    let seen = layer.seen;
                    layer.clear();
                    // It asks again once something has changed in R. Otherwise it would do so without end.
                    (layer.stale, layer.seen) = (false, seen);
                    layer.trouble = Some((why, code));
                } else if let Some(column) = layer.wanted_column() {
                    layer.refused.insert(column);
                } else if let Some(picked) = &mut self.picked {
                    picked.refused = true;
                }
            }
        }
    }
}

impl Layer {
    /// The next column whose values are needed: what the places are called, then the one for the colours.
    fn wanted_column(&self) -> Option<String> {
        let wanted = self.names().into_iter().chain(self.by.as_deref());
        wanted.into_iter().find(|c| !self.values.contains_key(*c) && !self.refused.contains(*c)).map(str::to_owned)
    }

    /// What it has to know next, as kind and words. There is never more than one question on its way.
    fn question(&mut self, ticket: u64, picked: Option<&Picked>) -> Option<(&'static str, String)> {
        if self.waiting.is_some() {
            return None;
        }
        let (from, _) = self.source.words();
        let question = if self.stale {
            ("map", format!("{ticket}\n{from}\n{}", self.about.as_ref().map_or(0, |a| a.edition)))
        } else if self.about.is_none() {
            return None;
        } else if let Some(column) = self.wanted_column() {
            ("values", format!("{ticket}\n{from}\n{column}"))
        } else {
            let picked = picked.filter(|p| p.layer == self.id && p.row.is_none() && !p.refused)?;
            ("place", format!("{ticket}\n{from}\n{}", picked.shape))
        };
        self.waiting = Some(ticket);
        Some(question)
    }
}

impl App {
    pub fn map(&mut self) -> Option<&mut Map> {
        let id = self.map?;
        self.maps.iter_mut().find(|m| m.id == id)
    }

    pub fn show_map(&mut self, id: u64) {
        self.front();
        self.map = Some(id);
    }

    pub fn close_map(&mut self, id: u64) {
        self.maps.retain(|m| m.id != id);
        if self.map == Some(id) {
            self.back();
        }
    }

    /// Whether R can read a map from there: it has to run on the same computer.
    pub fn can_map(&self, machine: &Machine, path: &str) -> bool {
        is_map(path) && self.workspace.as_ref().map_or(machine.is_local(), |w| w.machine.same(machine))
    }

    /// Show a file or a variable of R as a map of its own.
    pub fn open_map(&mut self, ctx: &Context, source: Source) {
        if let Some(id) = self.maps.iter().find(|m| m.layers.first().is_some_and(|l| l.source == source)).map(|m| m.id) {
            return self.show_map(id);
        }
        self.witness_map(&source);
        let (id, layer) = (self.new_id(), self.new_id());
        let post = self.posting(ctx);
        let painter = map_paint::painter(move |done| post(Event::Drawn(id, Box::new(done))));
        self.maps.push(Map {
            id,
            layers: vec![Layer::new(layer, source)],
            picked: None,
            aim: Aim::All,
            aimed: 0,
            picture: None,
            placed: Vec::new(),
            between: Vec::new(),
            ordered: None,
            painter,
        });
        self.show_map(id);
        self.find_files(ctx);
        self.wake(ctx, Language::R);
    }

    /// Put one more layer on the map that is on show.
    pub fn add_layer(&mut self, ctx: &Context, source: Source) {
        self.witness_map(&source);
        let id = self.new_id();
        let Some(map) = self.map() else { return };
        match map.layers.iter_mut().find(|l| l.source == source) {
            Some(layer) => layer.shown = true,
            None => map.layers.push(Layer::new(id, source)),
        }
        self.wake(ctx, Language::R);
    }

    /// What could become a layer: maps in R, and map files of the project.
    pub fn sources(&self) -> Vec<Source> {
        let there = |s: &Source| self.maps.iter().find(|m| Some(m.id) == self.map).is_some_and(|m| m.layers.iter().any(|l| l.source == *s));
        let variables = self.variables_with_places().map(|name| Source::Variable(name.to_owned()));
        let files = self.workspace.iter().flat_map(|w| w.files.iter().filter(|f| is_map(f)).map(|f| Source::File(w.machine.join(&w.root, f))));
        variables.chain(files).filter(|s| !there(s)).take(40).collect()
    }

    /// The tables of R that know where their rows are.
    fn variables_with_places(&self) -> impl Iterator<Item = &str> {
        self.sessions.iter().filter(|s| s.language == Language::R).flat_map(|s| &s.variables).filter(|v| v.map).map(|v| v.name.as_str())
    }

    /// Whether R has a variable that can be shown as a map.
    pub fn is_known(&self, source: &Source) -> bool {
        matches!(source, Source::Variable(name) if self.variables_with_places().any(|n| n == name))
    }

    /// The text behind a map.
    pub fn open_map_as_text(&mut self, ctx: &Context, path: String) {
        let machine = self.workspace.as_ref().map_or(Machine::Local, |w| w.machine.clone());
        self.read(ctx, machine, path, crate::app::Purpose::Open);
    }

    /// Files may be different now, and R finds out whether they are.
    pub fn check_maps(&mut self) {
        for layer in self.maps.iter_mut().flat_map(|m| &mut m.layers).filter(|l| matches!(l.source, Source::File(_))) {
            layer.stale = true;
        }
    }

    /// Without R there is nothing that could read them.
    pub fn close_maps(&mut self) {
        self.maps.clear();
        self.map = None;
    }

    pub fn finish_map(&mut self, ctx: &Context, id: u64, done: Done) {
        let Some(map) = self.maps.iter_mut().find(|m| m.id == id) else { return };
        if let Some((placed, between)) = done.facts {
            (map.placed, map.between) = (placed, between);
        }
        // Whoever has moved on in the meantime is not taken back.
        if map.aimed == done.aimed && map.aim == done.aim {
            map.aim = Aim::At(done.view);
            if let Some(order) = &mut map.ordered {
                order.aim = map.aim;
            }
        }
        let texture = ctx.load_texture("map", done.image, eframe::egui::TextureOptions::LINEAR);
        map.picture = Some(Picture { texture, view: done.view, size: done.size, projection: done.projection });
    }

    /// Ask what the map on show has to know, take in the answers, and have it drawn.
    pub fn follow_maps(&mut self) {
        let told: Vec<Told> = self.sessions.iter_mut().flat_map(|s| std::mem::take(&mut s.mapped)).collect();
        for told in told {
            let ticket = told.ticket();
            if let Some(map) = self.maps.iter_mut().find(|m| m.layers.iter().any(|l| l.waiting == Some(ticket))) {
                map.take(told);
            }
        }
        self.write_maps();
        let Some(id) = self.map else { return };
        let (session, gone) = self.sessions.iter().find(|s| s.language == Language::R).map_or((false, false), |s| (s.is_open(), !s.version.is_empty()));
        // Each question has a number of its own, whatever it is about.
        let count = self.map().map_or(0, |m| m.layers.len());
        let mut tickets: Vec<u64> = (0..count).map(|_| self.new_id()).collect();
        let session = session.then(|| self.sessions.iter().find(|s| s.language == Language::R)).flatten();
        let Some(map) = self.maps.iter_mut().find(|m| m.id == id) else { return };
        let picked = map.picked.take();
        for layer in &mut map.layers {
            let Some(session) = session else {
                // Files are read again as soon as R is back. Variables have to be made again first.
                if layer.waiting.take().is_some() {
                    layer.stale = true;
                }
                if gone && matches!(layer.source, Source::Variable(_)) && layer.trouble.is_none() {
                    layer.clear();
                    layer.trouble = Some(("R was started afresh. Run the code that makes this layer again.".into(), String::new()));
                }
                continue;
            };
            if layer.seen != Some(session.looked) {
                let first = layer.seen.replace(session.looked).is_none();
                if matches!(layer.source, Source::Variable(_)) || first || layer.trouble.is_some() {
                    layer.stale = true;
                }
            }
            if let Some((kind, words)) = tickets.pop().and_then(|ticket| layer.question(ticket, picked.as_ref())) {
                session.look(kind, layer.source.words().1, &words);
            }
        }
        map.picked = picked;
    }

    /// Have the map drawn as it should be now, unless that is on its way.
    pub fn draw_map(&mut self, id: u64, order: impl FnOnce(&Map) -> Order) {
        let Some(map) = self.maps.iter_mut().find(|m| m.id == id) else { return };
        let order = order(map);
        if map.ordered.as_ref() != Some(&order) {
            _ = map.painter.send(order.clone());
            map.ordered = Some(order);
        }
    }

    // ---- For agents

    /// Write down what agents may know about the open maps, whenever that is different.
    fn write_maps(&mut self) {
        let Some(root) = self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone()) else { return };
        let Some(mailbox) = self.outside.mailbox.clone() else { return };
        let mut summary = Summary { root: root.clone(), when: 0, layers: self.maps.iter().flat_map(|m| &m.layers).filter_map(LayerSummary::of).collect(), together: self.maps.iter().flat_map(|m| m.findings(true)).collect() };
        let mut hasher = DefaultHasher::new();
        serde_json::to_string(&summary).unwrap_or_default().hash(&mut hasher);
        let now = if summary.layers.is_empty() { 0 } else { hasher.finish() };
        if now == self.maps_written {
            return;
        }
        self.maps_written = now;
        summary.when = chrono::Utc::now().timestamp();
        let text = serde_json::to_string_pretty(&summary).unwrap_or_default();
        let path = Summary::path(&mailbox.folder, &root);
        std::thread::spawn(move || {
            if now == 0 {
                _ = fs::remove_file(path);
            } else {
                _ = path.parent().map(fs::create_dir_all);
                _ = fs::write(path, text);
            }
        });
    }
}

/// What agents may know about the maps of a project. It says what is wrong with them, and never where anything is.
#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Summary {
    pub root: String,
    /// When it was written, in seconds.
    pub when: i64,
    pub layers: Vec<LayerSummary>,
    pub together: Vec<Finding>,
}

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(default)]
pub struct LayerSummary {
    pub name: String,
    pub what: String,
    pub system: String,
    /// The names of the columns, and whether they hold numbers.
    pub columns: Vec<(String, bool)>,
    pub findings: Vec<Finding>,
}

impl LayerSummary {
    fn of(layer: &Layer) -> Option<Self> {
        let about = layer.about.as_ref()?;
        let what = match &layer.source {
            Source::Variable(_) => format!("a variable in R, {}", about.count()),
            Source::File(_) => format!("a file, {}", about.count()),
        };
        Some(Self { name: layer.source.title().to_owned(), what, system: about.system(), columns: about.columns.clone(), findings: about.findings.clone() })
    }
}

impl Summary {
    /// Beside the letters of the agents, with a file for each project.
    pub fn path(mailbox: &Path, root: &str) -> PathBuf {
        let mut hasher = DefaultHasher::new();
        root.trim_end_matches(['/', '\\']).to_lowercase().hash(&mut hasher);
        mailbox.with_file_name("Maps").join(format!("{:016x}.json", hasher.finish()))
    }

    /// The last thing that Chevron wrote about this project.
    pub fn read(mailbox: &Path, root: &str) -> Option<Self> {
        let summary: Self = serde_json::from_slice(&fs::read(Self::path(mailbox, root)).ok()?).ok()?;
        same_path(&summary.root, root).then_some(summary)
    }

    /// For an agent to read.
    pub fn text(&self) -> String {
        let when = chrono::DateTime::from_timestamp(self.when, 0).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string());
        let mut out = when.map_or(String::new(), |when| format!("The maps that were open in Chevron on {when}:\n\n"));
        let findings = |out: &mut String, all: &[Finding]| {
            for finding in all {
                let level = match finding.level {
                    Level::Wrong => "Wrong",
                    Level::Look => "Worth a look",
                    Level::Note => "Note",
                };
                *out += &format!("- {level}: {}\n", finding.say);
                for line in finding.code.lines() {
                    *out += &format!("      {line}\n");
                }
            }
        };
        for layer in &self.layers {
            out += &format!("{}: {}\nCoordinate system: {}\n", layer.name, layer.what, layer.system);
            let columns: Vec<String> = layer.columns.iter().map(|(name, numbers)| if *numbers { format!("{name} (numbers)") } else { name.clone() }).collect();
            if !columns.is_empty() {
                out += &format!("Columns: {}\n", columns.join(", "));
            }
            findings(&mut out, &layer.findings);
            out.push('\n');
        }
        if !self.together.is_empty() {
            out += "The layers together:\n";
            findings(&mut out, &self.together);
        }
        if self.layers.iter().all(|l| l.findings.is_empty()) && self.together.is_empty() {
            out += "Chevron found nothing wrong with them. It looks for coordinate systems that are missing or do not fit, swapped coordinates, broken borders, repeated shapes and layers that do not meet.\n";
        }
        out
    }
}

/// Everything the painter needs to know about one layer, if it is shown or in any case.
pub fn drawn(layer: &Layer, palette: map_paint::Colours, hidden: bool) -> Option<Drawn> {
    let about = layer.about.as_ref().filter(|a| (layer.shown || hidden) && a.kind != Kind::Nothing && a.place != Where::Nowhere)?;
    Some(Drawn { id: layer.id, edition: about.edition, plane: about.place == Where::Plane, kind: about.kind, shapes: about.shapes.clone(), shade: layer.shade.as_ref().map(|s| s.of.clone()), colours: palette })
}

/// Answers for a session that is not there. They were recorded with assets/run/samples/maps.R.
#[cfg(any(test, feature = "shot"))]
pub mod pretend {
    use super::*;
    use crate::session::unescape;

    /// The lines about the maps in the list of variables.
    pub const VARIABLES: &str = "table\tdistricts\tsf\t19 × 3\tdistrict, people, geometry\tdistrict\u{1f}people\u{1f}geometry\tmap\ntable\tclinics\tsf\t32 × 4\tclinic, beds, kind, geometry\tclinic\u{1f}beds\u{1f}kind\u{1f}geometry\tmap\ntable\tvisits\tsf\t24 × 2\tweek, geometry\tweek\u{1f}geometry\tmap";

    fn recorded(kind: &str, name: &str, asked: &str) -> Option<String> {
        include_str!("../assets/run/samples/maps.txt").lines().find_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let same = fields.next() == Some(kind) && fields.next() == Some(name) && fields.next() == Some(asked);
            fields.next().filter(|_| same).map(unescape)
        })
    }

    /// The answer to a question: its kind and text.
    pub fn answer(kind: &str, name: &str, asked: &str) -> (&'static str, String) {
        let words: Vec<&str> = asked.splitn(3, '\n').collect();
        let (ticket, asked) = (words[0], words[2]);
        // A file is known by its name.
        let name = file_name(name).split('.').next().unwrap_or_default();
        let nothing = || ("mapless", format!("{ticket}\nIt is not there any more."));
        let with_ticket = |text: String| text.replacen('0', ticket, 1);
        let shapes: &[u8] = match name {
            "districts" => include_bytes!("../assets/run/samples/districts.wkb"),
            "clinics" => include_bytes!("../assets/run/samples/clinics.wkb"),
            "visits" => include_bytes!("../assets/run/samples/visits.wkb"),
            _ => return nothing(),
        };
        let Some(map) = recorded("map", name, "") else { return nothing() };
        let edition = map.split('\t').nth(2).unwrap_or_default();
        match kind {
            "map" if asked == edition => ("map", format!("{ticket}\tsame")),
            "map" => {
                static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let file = std::env::temp_dir().join(format!("chevron-map-{}-{n}.wkb", std::process::id()));
                fs::write(&file, shapes).expect("the temporary folder is writable");
                let file = file.to_string_lossy().replace('\\', "\\\\");
                ("map", with_ticket(map).replacen("FILE", &file, 1))
            }
            "values" => recorded("values", name, asked).map_or_else(nothing, |text| ("values", with_ticket(text))),
            _ => {
                let shape: usize = asked.parse().unwrap();
                let columns: Vec<&str> = map.lines().nth(2).unwrap_or_default().split('\t').collect();
                let value = |column: &&str| recorded("values", name, column).and_then(|v| v.lines().nth(shape + 1).map(str::to_owned));
                let lines: Vec<String> = columns.iter().map(|c| format!("{c}\t{}", value(c).unwrap_or(NOTHING.into()))).collect();
                ("place", format!("{ticket}\t{edition}\t{shape}\t{}\n{}", shape + 1, lines.join("\n")))
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Well-known binary, the way R writes it.
    pub fn point(x: f64, y: f64) -> Vec<u8> {
        [&[1, 1, 0, 0, 0][..], &x.to_le_bytes(), &y.to_le_bytes()].concat()
    }

    pub fn area(rings: &[&[[f64; 2]]]) -> Vec<u8> {
        let mut out = vec![1, 3, 0, 0, 0];
        out.extend((rings.len() as u32).to_le_bytes());
        for ring in rings {
            out.extend((ring.len() as u32).to_le_bytes());
            ring.iter().flatten().for_each(|v| out.extend(v.to_le_bytes()));
        }
        out
    }

    pub fn square(x: f64, y: f64, side: f64) -> Vec<u8> {
        area(&[&[[x, y], [x + side, y], [x + side, y + side], [x, y + side], [x, y]]])
    }

    #[test]
    fn shapes_are_read_one_after_the_other() {
        let hole = [[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 1.0]];
        let outer = [[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 0.0]];
        let two = [&[1, 6, 0, 0, 0, 2, 0, 0, 0][..], &area(&[&outer, &hole]), &square(20.0, 0.0, 1.0)].concat();
        let shapes = Shapes::read(&[point(3.0, 4.0), two, point(f64::NAN, f64::NAN)].concat()).unwrap();
        assert_eq!(shapes.shapes, [0..1, 1..4, 4..4], "a point, two areas together, and a row without a place");
        let kinds: Vec<_> = shapes.parts.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [PartKind::Dot, PartKind::Ring, PartKind::Hole, PartKind::Ring]);
        assert_eq!(shapes.points[0], [3.0, 4.0]);
        // The other order of bytes.
        let turned = [&[0, 0, 0, 0, 1][..], &3.0f64.to_be_bytes(), &4.0f64.to_be_bytes()].concat();
        assert_eq!(Shapes::read(&turned).unwrap().points, [[3.0, 4.0]]);
    }

    #[test]
    fn damaged_shapes_are_refused() {
        let whole = square(0.0, 0.0, 1.0);
        assert_eq!(Shapes::read(&whole[..whole.len() - 3]), None);
        // It says that it has four thousand million points.
        assert_eq!(Shapes::read(&[&[1, 2, 0, 0, 0][..], &[255; 4]].concat()), None);
        assert_eq!(Shapes::read(&[1, 99, 0, 0, 0]), None);
    }

    fn cells(values: &[&str]) -> Cells {
        values.iter().map(|v| (!v.is_empty()).then(|| (*v).to_owned())).collect()
    }

    #[test]
    fn numbers_get_five_classes_of_about_the_same_size() {
        let values: Vec<String> = (1..=10).map(|i| (i * 1000).to_string()).collect();
        let mut values: Cells = values.into_iter().map(Some).collect();
        values.push(None);
        let shade = Shade::new(&values, true);
        assert_eq!(*shade.of, [0, 0, 1, 1, 2, 2, 3, 3, 4, 4, NONE]);
        let words: Vec<_> = shade.legend.iter().map(|(c, text, n)| (*c, text.as_str(), *n)).collect();
        assert_eq!(words, [(0, "1,000 – 2,000", 2), (1, "3,000 – 4,000", 2), (2, "5,000 – 6,000", 2), (3, "7,000 – 8,000", 2), (4, "9,000 – 10,000", 2), (NONE, "No value", 1)]);
        // The same value never has two colours, however often it is there.
        let shade = Shade::new(&cells(&["0", "0", "0", "0", "0", "0", "0", "1", "2", "3", "4", "5"]), true);
        assert_eq!(shade.of[..7], [0; 7]);
        // One value for each place, and one for all of them.
        assert_eq!(*Shade::new(&cells(&["2", "1"]), true).of, [4, 0]);
        assert_eq!(*Shade::new(&cells(&["7", "7", "Inf"]), true).of, [2, 2, NONE]);
        assert!(Shade::new(&Vec::new(), true).legend.is_empty());
    }

    #[test]
    fn only_a_few_words_get_a_colour() {
        let shade = Shade::new(&cells(&["b", "a", "b", "c", "c", "c", "d", "e", ""]), false);
        assert_eq!(*shade.of, [1, 2, 1, 0, 0, 0, 3, 3, NONE]);
        let words: Vec<_> = shade.legend.iter().map(|l| l.1.as_str()).collect();
        assert_eq!(words, ["c", "b", "a", "2 others", "No value"]);
    }

    #[test]
    fn numbers_are_written_with_the_digits_that_help() {
        let all = [0.0, 1234567.0, 12.3456, 0.00012346, -3.5, 99.999].map(plain);
        assert_eq!(all, ["0", "1,234,567", "12.35", "0.0001235", "−3.5", "100"]);
    }

    #[test]
    fn an_answer_of_r_is_taken_in() {
        let text = "7\tnew\t3\t/tmp/chevron-map-1.wkb\tdoubted\tpoints\t2\t2\nNAD83 / California Albers\t3310\tmeters\nclinic\tbeds\n\t#\nwrong\tIt does not fit.\tone\\ntwo";
        let told = told("map", text, crate::session::unescape, |path| {
            assert_eq!(path, "/tmp/chevron-map-1.wkb");
            Ok([point(1.0, 2.0), point(3.0, 4.0)].concat())
        });
        let Some(Told::Layer { ticket: 7, about }) = told else { panic!() };
        assert_eq!((about.edition, about.place, about.kind, about.drawn, about.shapes.shapes.len()), (3, Where::Doubted, Kind::Points, 2, 2));
        assert_eq!(about.system(), "NAD83 / California Albers (EPSG 3310), in meters");
        assert_eq!(about.columns, [("clinic".to_owned(), false), ("beds".to_owned(), true)]);
        assert_eq!(about.findings, [Finding { level: Level::Wrong, say: "It does not fit.".into(), code: "one\ntwo".into() }]);
    }

    #[test]
    fn agents_never_read_where_something_is() {
        let shapes = Arc::new(Shapes::read(&point(-121.4944, 38.5816)).unwrap());
        let about = About { edition: 1, place: Where::Known, kind: Kind::Points, drawn: 1, all: 1, system: "WGS 84".into(), code: "4326".into(), unit: "degrees".into(), columns: vec![("clinic".into(), false), ("beds".into(), true)], findings: Vec::new(), shapes };
        let mut layer = Layer::new(1, Source::Variable("clinics".into()));
        layer.about = Some(about);
        layer.values.insert("clinic".into(), cells(&["Harbour Clinic"]));
        let summary = Summary { root: "/p".into(), when: 0, layers: LayerSummary::of(&layer).into_iter().collect(), together: Vec::new() };
        let text = summary.text();
        assert!(text.contains("clinics: a variable in R, 1 point") && text.contains("Columns: clinic, beds (numbers)"), "{text}");
        let written = serde_json::to_string(&summary).unwrap() + &text;
        assert!(!["121", "38.5", "Harbour"].iter().any(|private| written.contains(private)), "{written}");
    }
}
