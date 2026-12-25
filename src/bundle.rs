//! Works out what a server needs to run an app or a report: the files, the packages, and a list of both.
//!
//! No program is started for this. R and Python leave enough in their folders to see what is installed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use dataflow::{Answer, Cleared, Flow, To};
use serde_json::{Map, Value, json};

use crate::explorer::name_of;
use crate::explorer_view::how_large;
use crate::memory::readable;
use crate::session::{self, Language};
use crate::team::together;

const MAX_FILES: usize = 10_000;
const MAX_SIZE: u64 = 500 * 1024 * 1024;
/// Longer files are not looked at for the names of packages and files.
const MAX_TEXT: u64 = 1024 * 1024;
/// Folders that belong to tools, or that are made again from the rest.
const TOOLS: [&str; 17] = [
    ".git", ".svn", ".chevron", ".Rproj.user", ".quarto", ".ipynb_checkpoints", "__pycache__", "node_modules", "packrat", "renv",
    "rsconnect", "rsconnect-python", "venv", ".venv", ".vscode", "_site", "_book",
];

fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    crate::explorer::natural(&a.to_lowercase(), &b.to_lowercase())
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Shiny,
    ShinyPython,
    Streamlit,
    Dash,
    Gradio,
    Plumber,
    FastApi,
    Flask,
    QuartoShiny,
    MarkdownShiny,
    Quarto,
    Markdown,
    Page,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shiny => "Shiny app in R",
            Self::ShinyPython => "Shiny app in Python",
            Self::Streamlit => "Streamlit app",
            Self::Dash => "Dash app",
            Self::Gradio => "Gradio app",
            Self::Plumber => "Plumber API",
            Self::FastApi => "FastAPI",
            Self::Flask => "Flask app",
            Self::QuartoShiny => "Interactive Quarto report",
            Self::MarkdownShiny => "Interactive R Markdown report",
            Self::Quarto => "Quarto report",
            Self::Markdown => "R Markdown report",
            Self::Page => "Web page",
        }
    }

    /// What Posit Connect calls it.
    fn mode(self) -> &'static str {
        match self {
            Self::Shiny => "shiny",
            Self::ShinyPython => "python-shiny",
            Self::Streamlit => "python-streamlit",
            Self::Dash => "python-dash",
            Self::Gradio => "python-gradio",
            Self::Plumber => "api",
            Self::FastApi => "python-fastapi",
            Self::Flask => "python-api",
            Self::QuartoShiny => "quarto-shiny",
            Self::MarkdownShiny => "rmd-shiny",
            Self::Quarto => "quarto-static",
            Self::Markdown => "rmd-static",
            Self::Page => "static",
        }
    }

    fn is_quarto(self) -> bool {
        matches!(self, Self::Quarto | Self::QuartoShiny)
    }

    /// Reports and pages are one file each, and a folder may hold many. An app is its whole folder.
    pub fn is_single(self) -> bool {
        self >= Self::QuartoShiny
    }
}

/// Something in a project that can go to a server.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub folder: String,
    /// What it starts with, in that folder.
    pub file: String,
    pub kind: Kind,
    /// For Python: the module, and the object in it.
    entry: String,
    /// A website made of several pages.
    site: bool,
}

// ---- Finding apps

/// Apps and reports in a project, and in the folders directly inside it. The likeliest comes first.
pub fn find(root: &str) -> Vec<Found> {
    let mut folders: Vec<String> = fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    folders.retain(|n| !is_tool(&Path::new(root).join(n)) && !n.starts_with(['.', '_']) && !n.ends_with("_files") && !matches!(n.as_str(), "pages" | "tests" | "www"));
    folders.sort_by(|a, b| natural(a, b));
    let inside = folders.into_iter().take(40).map(|n| Path::new(root).join(n).to_string_lossy().into_owned());
    let mut out: Vec<Found> = std::iter::once(root.to_owned()).chain(inside).flat_map(|f| find_in(&f)).collect();
    out.sort_by_key(|f| match f.kind {
        Kind::Page => 2,
        kind if kind.is_single() => 1,
        _ => 0,
    });
    out.truncate(30);
    out
}

fn find_in(folder: &str) -> Vec<Found> {
    let mut names: Vec<String> = fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort_by(|a, b| natural(a, b));
    let named = |wanted: &str| names.iter().find(|n| n.eq_ignore_ascii_case(wanted)).cloned();
    let text = |name: &str| text_of(&Path::new(folder).join(name)).unwrap_or_default();
    let made = |file: String, kind| Found { folder: folder.into(), file, kind, entry: String::new(), site: false };
    let mut out = Vec::new();

    if let Some(file) = named("app.R").filter(|f| ["shiny", "run_app"].iter().any(|w| text(f).contains(w))).or_else(|| named("server.R")) {
        out.push(made(file, Kind::Shiny));
    }
    if let Some(file) = named("plumber.R").or_else(|| named("entrypoint.R").filter(|f| text(f).contains("plumb"))) {
        out.push(made(file, Kind::Plumber));
    }

    let ending = |end: &'static str| names.iter().filter(move |n| n.to_lowercase().ends_with(end)).cloned();
    let mut python: Vec<Found> = ending(".py")
        .filter_map(|file| {
            let (kind, entry) = python_app(&file, &text(&file))?;
            Some(Found { entry, ..made(file, kind) })
        })
        .collect();
    let usual = |f: &Found| ["app.py", "application.py", "main.py", "api.py", "streamlit_app.py"].contains(&f.file.as_str());
    if python.iter().any(usual) {
        // The others are parts of it.
        python.retain(usual);
    }
    out.extend(python);

    for (end, project, plain, shiny) in [(".qmd", "_quarto.yml", Kind::Quarto, Kind::QuartoShiny), (".rmd", "_site.yml", Kind::Markdown, Kind::MarkdownShiny)] {
        let index = names.iter().find(|n| n.to_lowercase() == format!("index{end}"));
        if let (Some(index), Some(_)) = (index, named(project)) {
            out.push(Found { site: true, ..made(index.clone(), plain) });
            continue;
        }
        for file in ending(end).filter(|f| !f.starts_with('_')) {
            let head = header(&text(&file));
            let live = head.lines().map(str::trim).any(|l| {
                let value = |name: &str| l.strip_prefix(name).map(|v| v.trim().trim_matches(['"', '\'']).to_owned());
                value("runtime:").is_some_and(|v| v.starts_with("shiny")) || value("server:").or_else(|| value("type:")).is_some_and(|v| v == "shiny")
            });
            out.push(made(file, if live { shiny } else { plain }));
        }
    }
    out.extend(ending(".html").map(|file| made(file, Kind::Page)));
    out
}

/// What is between the first two lines of dashes.
fn header(text: &str) -> String {
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return String::new();
    }
    lines.take_while(|l| l.trim_end() != "---").collect::<Vec<_>>().join("\n")
}

/// The title that a report gives itself.
pub fn title_in(found: &Found) -> Option<String> {
    let head = header(&text_of(&Path::new(&found.folder).join(&found.file))?);
    let title = head.lines().find_map(|l| l.strip_prefix("title:"))?.trim().trim_matches(['"', '\'']).trim().to_owned();
    // Something like `r Sys.Date()` is not a title yet.
    Some(title).filter(|t| !t.is_empty() && !t.contains(['`', '|', '>']))
}

/// Whether this file starts an app, which kind it is, and how the server finds it.
fn python_app(file: &str, text: &str) -> Option<(Kind, String)> {
    let module = file.strip_suffix(".py")?;
    let imports = python_imports(text);
    if imports.contains("streamlit") {
        return Some((Kind::Streamlit, file.to_owned()));
    }
    if imports.contains("shiny") && (text.contains("shiny.express") || text.contains("from shiny import express") || text.contains("# shiny_mode: express")) {
        return Some((Kind::ShinyPython, format!("shiny.express.app:{}", as_variable(file))));
    }
    let object = |line: &str| -> Option<(String, String)> {
        let (name, call) = match line.strip_prefix("with ") {
            Some(rest) => rest.rsplit_once(" as ").map(|(call, name)| (name.trim().trim_end_matches(':').to_owned(), call.to_owned()))?,
            None => line.split_once('=').map(|(name, call)| (name.split(':').next().unwrap_or(name).trim().to_owned(), call.trim().to_owned()))?,
        };
        let class = call.split_once('(')?.0.rsplit('.').next()?.trim().to_owned();
        is_word(&name).then_some((name, class))
    };
    let found = text.lines().filter(|l| !l.starts_with([' ', '\t', '#'])).filter_map(object).filter_map(|(name, class)| {
        let kind = match class.as_str() {
            "App" if imports.contains("shiny") => Kind::ShinyPython,
            "Dash" | "DashProxy" if imports.iter().any(|i| i.starts_with("dash")) => Kind::Dash,
            "Blocks" | "Interface" | "ChatInterface" | "TabbedInterface" if imports.contains("gradio") => Kind::Gradio,
            "FastAPI" if imports.contains("fastapi") => Kind::FastApi,
            "Flask" if imports.contains("flask") => Kind::Flask,
            _ => return None,
        };
        Some((kind, name))
    });
    // A Dash app may have a Flask app inside, so the first kind counts and not the first line.
    let (kind, name) = found.min_by_key(|(kind, _)| *kind)?;
    // The server looks for these names by itself.
    let known = matches!(name.as_str(), "app" | "application") || kind == Kind::Gradio && name == "demo";
    Some((kind, if known { module.to_owned() } else { format!("{module}:{name}") }))
}

/// Shiny for Python wants the name of the file as a variable: `app.py` is `app_2e_py`.
fn as_variable(file: &str) -> String {
    let mut out = String::new();
    for (i, c) in file.chars().enumerate() {
        if c.is_ascii_alphabetic() || i > 0 && c.is_ascii_digit() { out.push(c) } else { out += &format!("_{:x}_", c as u32) }
    }
    out
}

fn is_word(text: &str) -> bool {
    !text.is_empty() && !text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

// ---- Choosing files

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    /// It does not work without this one.
    Start,
    Plain,
    /// It may hold data or results.
    Data,
    /// It holds passwords or keys, and never goes anywhere.
    Secret,
    /// It may hold data, and the organisation's rules keep that here.
    Kept,
}

#[derive(Clone, Debug)]
pub struct File {
    pub name: String,
    pub size: u64,
    pub sort: Sort,
    pub goes: bool,
    /// Whether it would go without the user's say.
    usual: bool,
    /// The file with code that names this one.
    pub named_in: Option<String>,
}

#[derive(Clone)]
pub struct Plan {
    /// The project that this belongs to.
    pub root: String,
    pub found: Found,
    pub files: Vec<File>,
    pub needs: Needs,
    warnings: Vec<String>,
}

/// The programs whose packages count. Without one, the first that is installed.
#[derive(Clone, Default)]
pub struct Programs {
    pub r: Option<String>,
    pub python: Option<String>,
}

pub fn survey(root: &str, found: &Found, programs: &Programs, flow: &Flow) -> Result<Plan, String> {
    let folder = Path::new(&found.folder);
    let tracked: HashSet<String> = walk(folder, true)?.into_iter().map(|f| f.0).collect();
    let mut files: Vec<File> = walk(folder, false)?
        .into_iter()
        .filter(|(name, _)| !is_clutter(name))
        .map(|(name, size)| {
            let sort = match dataflow::sort(&name) {
                _ if name == found.file => Sort::Start,
                dataflow::Sort::Secret => Sort::Secret,
                dataflow::Sort::Code | dataflow::Sort::Part if tracked.contains(&name) => Sort::Plain,
                _ if flow.answer(dataflow::Kind::Server, &name) == Answer::Never => Sort::Kept,
                _ => Sort::Data,
            };
            File { name, size, sort, goes: matches!(sort, Sort::Start | Sort::Plain), usual: false, named_in: None }
        })
        .collect();
    let stem = found.file.rsplit_once('.').map_or(found.file.as_str(), |f| f.0);
    if found.kind == Kind::Page && stem != "index" {
        // A single page only needs the folder that was saved with it.
        let beside = format!("{stem}_files/");
        files.retain(|f| f.name == found.file || f.name.starts_with(&beside));
        files.iter_mut().filter(|f| !matches!(f.sort, Sort::Secret | Sort::Kept)).for_each(|f| f.goes = true);
    }
    files.sort_by(|a, b| (a.sort != Sort::Start).cmp(&(b.sort != Sort::Start)).then_with(|| natural(&a.name, &b.name)));

    let texts: HashMap<String, String> = files
        .iter()
        .filter(|f| f.size <= MAX_TEXT && matches!(f.sort, Sort::Start | Sort::Plain) && found.kind != Kind::Page)
        .filter_map(|f| Some((f.name.clone(), text_of(&folder.join(&f.name))?)))
        .collect();
    if found.kind.is_single() && !found.site && found.kind != Kind::Page {
        // A report only needs what it names, and what that names.
        let wanted = reach(&found.file, &files, &texts);
        files.iter_mut().filter(|f| f.sort == Sort::Plain).for_each(|f| f.goes = wanted.contains(&f.name));
    }
    // Texts for people and agents are not a part of the app. If its code does use one, the window says so.
    files.iter_mut().filter(|f| f.sort == Sort::Plain && crate::guide::is_part(&f.name)).for_each(|f| f.goes = false);
    files.iter_mut().for_each(|f| f.usual = f.goes);
    let going: Vec<(String, &String)> = files.iter().filter(|f| f.goes).filter_map(|f| Some((f.name.clone(), texts.get(&f.name)?))).collect();
    for file in files.iter_mut().filter(|f| !f.goes).take(1000) {
        file.named_in = going.iter().find(|(name, text)| *name != file.name && names(text, &file.name)).map(|(name, _)| name.clone());
    }
    let mut warnings = Vec::new();
    for (name, text) in &going {
        warnings.extend(remarks(flow, name, text, &files));
    }
    let needs = needs(root, found, &going.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect::<Vec<_>>(), programs);
    Ok(Plan { root: root.into(), found: found.clone(), files, needs, warnings })
}

impl Plan {
    /// How many files go, and their size.
    pub fn total(&self) -> (usize, u64) {
        self.files.iter().filter(|f| f.goes).fold((0, 0), |(n, size), f| (n + 1, size + f.size))
    }

    pub fn may_change(file: &File) -> bool {
        !matches!(file.sort, Sort::Start | Sort::Secret | Sort::Kept)
    }

    /// What the user decided about single files: those that go only because of that, and those that stay.
    pub fn decisions(&self) -> (Vec<String>, Vec<String>) {
        let names = |goes: bool| self.files.iter().filter(|f| f.goes != f.usual && f.goes == goes).map(|f| f.name.clone()).collect();
        (names(true), names(false))
    }

    /// Decide the same as last time. What is new since then goes or stays as usual.
    pub fn decide(&mut self, added: &[String], left: &[String]) {
        for file in self.files.iter_mut().filter(|f| Self::may_change(f)) {
            file.goes = (file.usual || added.contains(&file.name)) && !left.contains(&file.name);
        }
    }

    /// What the user should know before it goes.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let missing: Vec<&File> = self.files.iter().filter(|f| !f.goes && f.sort != Sort::Secret && f.named_in.is_some()).collect();
        if let Some(first) = missing.first() {
            let reader = first.named_in.as_deref().unwrap_or_default();
            let all: Vec<&str> = missing.iter().filter(|f| f.named_in == first.named_in).map(|f| name_of(&f.name)).collect();
            out.push(format!("{reader} uses {}, which will not be on the server.", together(&all)));
        }
        if self.files.iter().any(|f| f.sort == Sort::Secret) {
            out.push("Files with passwords or keys never go along. Set those as variables in the app's settings on the server.".into());
        }
        if self.files.iter().any(|f| f.sort == Sort::Kept) {
            out.push("Files that may hold data stay here, because your organisation's rules say so.".into());
        }
        let data = self.files.iter().filter(|f| f.goes && f.sort == Sort::Data).count();
        if data > 0 {
            let (which, it) = if data == 1 { ("1 file that may hold data goes along".into(), "it") } else { (format!("{data} files that may hold data go along"), "them") };
            out.push(format!("{which}. Everyone who may change the app on the server can download {it}."));
        }
        if self.found.kind == Kind::Page {
            out.push("The page goes as it is, with every number and name in it.".into());
        }
        out.extend(self.warnings.iter().take(4).cloned());
        out
    }

    /// Look again at what is needed, for exactly the files that go now.
    pub fn settle(&mut self, programs: &Programs) {
        let folder = Path::new(&self.found.folder);
        let going = self.files.iter().filter(|f| f.goes && f.size <= MAX_TEXT && readable(&f.name) && self.found.kind != Kind::Page);
        let texts: Vec<(String, String)> = going.filter_map(|f| Some((f.name.clone(), text_of(&folder.join(&f.name))?))).collect();
        let texts: Vec<(&str, &str)> = texts.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect();
        self.needs = needs(&self.root, &self.found, &texts, programs);
    }

    /// Everything in one compressed archive, with the list that the server works from.
    pub fn pack(&self, flow: &Flow, to: &To) -> Result<Cleared<Vec<u8>>, String> {
        let (_, size) = self.total();
        if size > MAX_SIZE {
            return Err(format!("the files are too large together ({}). Leave out what the app does not need", how_large(size)));
        }
        let mut parcel = flow.parcel(to, name_of(&self.root));
        for file in self.files.iter().filter(|f| f.goes && f.sort != Sort::Secret) {
            let bytes = fs::read(Path::new(&self.found.folder).join(&file.name)).map_err(|e| format!("{} could not be read: {e}", file.name))?;
            // The user has seen the whole list, and what they left in it is what they chose.
            parcel.add(&file.name, if file.name == ".Rprofile" { without_starters(&bytes) } else { bytes }, true).map_err(|r| r.why)?;
        }
        for (name, bytes) in &self.needs.made {
            parcel.made(name, bytes.clone());
        }
        parcel.close().try_map(|contents| self.compress(contents))
    }

    fn compress(&self, mut contents: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, String> {
        let list = serde_json::to_vec_pretty(&self.list(&contents)).map_err(|e| e.to_string())?;
        contents.insert(0, ("manifest.json".into(), list));
        let mut out = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default()));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        for (name, bytes) in &contents {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(now);
            out.append_data(&mut header, name, bytes.as_slice()).map_err(|e| format!("{name} could not be packed: {e}"))?;
        }
        out.into_inner().and_then(|zip| zip.finish()).map_err(|e| e.to_string())
    }

    /// `manifest.json`, as the server expects it.
    fn list(&self, contents: &[(String, Vec<u8>)]) -> Value {
        let Found { file, kind, entry, site, .. } = &self.found;
        let mut about = json!({ "appmode": kind.mode(), "content_category": if *site { json!("site") } else { Value::Null } });
        match kind {
            Kind::Page => about["primary_html"] = json!(file),
            _ if kind.is_single() => about["primary_rmd"] = json!(file),
            _ if !entry.is_empty() => about["entrypoint"] = json!(entry),
            _ => {}
        }
        if matches!(kind, Kind::Markdown | Kind::MarkdownShiny) {
            let text = text_of(&Path::new(&self.found.folder).join(file)).unwrap_or_default();
            about["has_parameters"] = json!(header(&text).lines().any(|l| l.starts_with("params:")));
        }
        let files: Map<String, Value> = contents.iter().map(|(name, bytes)| (name.clone(), json!({ "checksum": format!("{:x}", md5::compute(bytes)) }))).collect();
        let mut out = json!({ "version": 1, "locale": "en_US", "metadata": about, "files": files });
        let needs = &self.needs;
        if let Some(r) = &needs.r {
            out["platform"] = json!(r);
            out["packages"] = json!(needs.packages);
        }
        if let Some(python) = &needs.python {
            out["python"] = json!({ "version": python, "package_manager": { "name": "pip", "version": needs.pip, "package_file": "requirements.txt" } });
        }
        if kind.is_quarto() {
            out["quarto"] = json!({ "version": needs.quarto.as_deref().unwrap_or("99.9.9"), "engines": needs.engines });
        }
        out
    }
}

/// Every file below a folder, except what belongs to tools.
fn walk(folder: &Path, git: bool) -> Result<Vec<(String, u64)>, String> {
    let walk = ignore::WalkBuilder::new(folder).standard_filters(false).git_ignore(git).require_git(false).filter_entry(|e| e.depth() == 0 || !e.path().is_dir() || !is_tool(e.path())).build();
    let mut out = Vec::new();
    for entry in walk {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().is_some_and(|t| t.is_file()) {
            let name = entry.path().strip_prefix(folder).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
            out.push((name, entry.metadata().map_or(0, |m| m.len())));
        }
        if out.len() > MAX_FILES {
            return Err("the folder has more than 10,000 files".into());
        }
    }
    Ok(out)
}

fn is_tool(folder: &Path) -> bool {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    TOOLS.iter().any(|t| name.eq_ignore_ascii_case(t)) || folder.join("pyvenv.cfg").is_file()
}

/// What nobody would miss.
fn is_clutter(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    crate::board::is_part(name) || matches!(name, "manifest.json" | "renv.lock") || matches!(file, ".DS_Store" | "Thumbs.db" | "desktop.ini" | ".RData" | ".Rhistory" | ".gitignore" | ".gitattributes") || file.ends_with(".Rproj") || file.ends_with(".pyc") || file.starts_with("~$")
}

/// Whether a text names a file.
fn names(text: &str, file: &str) -> bool {
    let name = name_of(file);
    // Python names its own files without their ending.
    let module = name.strip_suffix(".py").filter(|m| text.contains(*m));
    text.contains(name) || module.is_some_and(|m| python_imports(text).contains(m) || text.contains(&format!(".{m} import")))
}

/// Every file that a report needs, as far as the files name each other.
fn reach(start: &str, files: &[File], texts: &HashMap<String, String>) -> HashSet<String> {
    let mut out = HashSet::from([start.to_owned()]);
    // These count without being named.
    let quiet = ["_quarto.yml", "_brand.yml", "_output.yml", "_bookdown.yml", "requirements.txt", ".Rprofile", "DESCRIPTION"];
    out.extend(files.iter().filter(|f| quiet.contains(&f.name.as_str())).map(|f| f.name.clone()));
    let mut open: Vec<String> = out.iter().cloned().collect();
    while let Some(text) = open.pop().and_then(|name| texts.get(&name)) {
        for file in files.iter().filter(|f| f.sort == Sort::Plain) {
            if !out.contains(&file.name) && names(text, &file.name) {
                out.insert(file.name.clone());
                open.push(file.name.clone());
            }
        }
    }
    out
}

/// Text between quotes, in one line.
fn quoted(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find(['"', '\'']) {
        let quote = &rest[start..start + 1];
        let Some(length) = rest[start + 1..].find(quote) else { break };
        out.push(&rest[start + 1..start + 1 + length]);
        rest = &rest[start + length + 2..];
    }
    out
}

/// What will go wrong on the server, or should not be there.
fn remarks(flow: &Flow, name: &str, text: &str, files: &[File]) -> Vec<String> {
    let mut out = Vec::new();
    if let Some((line, what)) = flow.warning(text) {
        let better = if what.is_personal() { "" } else { " Better set it as a variable on the server." };
        out.push(format!("{name} may contain {} in line {}.{better}", what.name(), line + 1));
    }
    let code = name.to_lowercase();
    if ![".r", ".py", ".rmd", ".qmd"].iter().any(|e| code.ends_with(e)) {
        return out;
    }
    let lines = || text.lines().filter(|l| !l.trim_start().starts_with('#'));
    let elsewhere = |path: &&str| {
        let mut start = path.chars();
        let drive = start.next().is_some_and(|c| c.is_ascii_alphabetic()) && start.next() == Some(':') && matches!(start.next(), Some('/' | '\\'));
        path.len() > 3 && (drive || path.starts_with("\\\\") || path.starts_with("~/") || path.starts_with("../"))
    };
    if let Some(path) = lines().flat_map(quoted).find(elsewhere) {
        let path: String = path.replace("\\\\", "\\").chars().take(60).collect();
        out.push(format!("{name} uses {path}, which the server cannot see."));
    }
    let wrong_case = |path: &str| {
        let path = path.trim_start_matches("./");
        files.iter().find(|f| f.name != path && f.name.eq_ignore_ascii_case(path)).map(|f| (path.to_owned(), f.name.clone()))
    };
    if let Some((written, real)) = lines().flat_map(quoted).find_map(wrong_case) {
        out.push(format!("{name} says {written}, but the file is {real}. The server tells capital letters apart."));
    }
    out
}

/// Without the lines that start tools which stay behind.
fn without_starters(profile: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(profile);
    text.split_inclusive('\n').filter(|l| !l.contains("renv/activate.R") && !l.contains("packrat/init.R")).collect::<String>().into_bytes()
}

fn text_of(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok().filter(|b| b.len() as u64 <= MAX_TEXT && !b.contains(&0))?;
    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
    Some(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
}

// ---- Packages

/// Languages and packages that have to be on the server.
#[derive(Clone, Default, Debug)]
pub struct Needs {
    /// The version of R.
    r: Option<String>,
    packages: Map<String, Value>,
    /// The version of Python. Empty if any will do.
    pub python: Option<String>,
    pip: String,
    pub quarto: Option<String>,
    engines: Vec<&'static str>,
    /// Files that only exist for the server.
    made: Vec<(String, Vec<u8>)>,
    /// What there is to know about this, for the user.
    pub notes: Vec<String>,
    /// Why it cannot go like this.
    pub problems: Vec<String>,
}

fn needs(root: &str, found: &Found, texts: &[(&str, &str)], programs: &Programs) -> Needs {
    let mut out = Needs::default();
    let folder = Path::new(&found.folder);
    let ends = |name: &str, end: &str| name.to_lowercase().ends_with(end);
    let mut r = String::new();
    let mut python = String::new();
    for (name, text) in texts {
        if ends(name, ".r") || *name == ".Rprofile" {
            r += &format!("{text}\n");
        } else if ends(name, ".py") {
            python += &format!("{text}\n");
        } else if ends(name, ".qmd") || ends(name, ".rmd") {
            r += &chunks(text, "r");
            python += &chunks(text, "python");
        }
    }
    let mut own: BTreeSet<&str> = BTreeSet::new();
    let mut extra: BTreeSet<&str> = BTreeSet::new();
    let (mut with_r, mut with_python) = (false, false);
    match found.kind {
        Kind::Page => return out,
        Kind::Shiny => own.extend(["shiny"]),
        Kind::Plumber => own.extend(["plumber"]),
        Kind::Markdown => own.extend(["rmarkdown"]),
        Kind::MarkdownShiny => own.extend(["rmarkdown", "shiny"]),
        Kind::Quarto | Kind::QuartoShiny => {
            let live = found.kind == Kind::QuartoShiny;
            // Quarto runs everything through R as soon as there is any R.
            with_r = !r.trim().is_empty();
            with_python = !python.trim().is_empty();
            if with_r {
                own.extend(["knitr", "rmarkdown"]);
                own.extend(live.then_some("shiny"));
                out.engines = vec!["knitr"];
            } else if with_python {
                extra.insert("jupyter");
                extra.extend(live.then_some("shiny"));
                out.engines = vec!["jupyter"];
            } else {
                out.engines = vec!["markdown"];
            }
        }
        _ => with_python = true,
    }
    if !found.kind.is_quarto() && !with_python {
        with_r = true;
        with_python = matches!(found.kind, Kind::Markdown | Kind::MarkdownShiny) && !python.trim().is_empty();
    }
    if with_r {
        if with_python {
            own.insert("reticulate");
        }
        let mut wanted = r_packages(&r);
        wanted.extend(own.into_iter().map(str::to_owned));
        if let Some(own) = text_of(&folder.join("DESCRIPTION")) {
            wanted.extend(dependencies(&fields(&own)));
        }
        let program = programs.r.clone().or_else(|| session::find(Language::R, root).into_iter().next());
        // R itself is three folders above `bin/x64/Rterm.exe`, and elsewhere `R RHOME` is not one of its parents.
        let home = program.as_deref().and_then(r_home);
        match home.as_ref().and_then(|h| r_version(h)) {
            Some(version) => {
                let libraries = r_libraries(home.as_deref().expect("it has a version"), &version, folder, Path::new(root));
                let count = resolve(&mut out, wanted, &libraries, folder);
                out.notes.push(if count == 1 { format!("1 R package, for R {version}") } else { format!("{count} R packages, for R {version}") });
                out.r = Some(version);
            }
            None => out.problems.push("R was not found on this computer. Chevron needs it to see which packages the server has to install.".into()),
        }
    }
    if with_python {
        python_needs(&mut out, root, found, &python, extra, texts, programs);
    }
    out
}

/// The code of one language in a report.
fn chunks(text: &str, language: &str) -> String {
    let mut out = String::new();
    let mut inside: Option<bool> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            inside = match inside {
                Some(_) => None,
                None => {
                    let name = rest.trim_start_matches('`').trim_start().strip_prefix('{').map(|r| r.split([' ', ',', '}']).next().unwrap_or(""));
                    Some(name.is_some_and(|n| n.eq_ignore_ascii_case(language)))
                }
            };
        } else if inside == Some(true) {
            out += line;
            out.push('\n');
        } else if inside.is_none() {
            // Code in the middle of a sentence.
            for piece in line.split('`').skip(1).step_by(2) {
                if let Some(code) = piece.strip_prefix(language).and_then(|c| c.strip_prefix(' ')).or_else(|| piece.strip_prefix(&format!("{{{language}}} "))) {
                    out += &format!("{code}\n");
                }
            }
        }
    }
    out
}

// ---- R

/// Every package that R code names.
fn r_packages(code: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let part = |c: char| c.is_ascii_alphanumeric() || c == '.';
    let is_name = |n: &str| n.len() > 1 && n.starts_with(|c: char| c.is_ascii_alphabetic()) && n.chars().all(part);
    for line in code.lines() {
        let line = without_comment(line);
        for (at, _) in line.match_indices("::") {
            let name = &line[line[..at].rfind(|c| !part(c)).map_or(0, |i| i + 1)..at];
            if is_name(name) {
                out.insert(name.to_owned());
            }
        }
        for call in ["library", "require", "requireNamespace", "loadNamespace", "p_load"] {
            for (at, _) in line.match_indices(call) {
                if line[..at].ends_with(|c: char| part(c) || c == '_') {
                    continue;
                }
                let Some(inside) = line[at + call.len()..].trim_start().strip_prefix('(') else { continue };
                let inside = inside.split(')').next().unwrap_or(inside);
                if inside.contains("character.only") {
                    continue;
                }
                for argument in inside.split(',').take(if call == "p_load" { usize::MAX } else { 1 }) {
                    let argument = argument.trim();
                    let argument = argument.strip_prefix("package").and_then(|a| a.trim_start().strip_prefix('=')).unwrap_or(argument).trim();
                    let name = argument.trim_matches(['"', '\'']);
                    // Without quotes, these two take a variable.
                    if is_name(name) && (name.len() < argument.len() || !call.ends_with("Namespace")) {
                        out.insert(name.to_owned());
                    }
                }
            }
        }
    }
    out
}

fn without_comment(line: &str) -> &str {
    let mut quote = None;
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '#') => return &line[..at],
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if q == c => quote = None,
            _ => {}
        }
    }
    line
}

pub fn r_home(program: &str) -> Option<PathBuf> {
    let mut parents = Path::new(program).ancestors().skip(1);
    parents.find(|p| p.join("library").join("base").is_dir()).map(Path::to_owned).or_else(|| {
        let usual = ["/usr/lib/R", "/usr/lib64/R", "/usr/local/lib/R", "/opt/R/current/lib/R", "/Library/Frameworks/R.framework/Resources", "/opt/homebrew/lib/R"].map(PathBuf::from);
        usual.into_iter().find(|p| !cfg!(windows) && p.join("library").join("base").is_dir())
    })
}

pub fn r_version(home: &Path) -> Option<String> {
    fields(&text_of(&home.join("library").join("base").join("DESCRIPTION"))?).remove("Version")
}

/// Every folder in which this R looks for packages, as far as files can tell.
pub fn r_libraries(home: &Path, version: &str, folder: &Path, root: &Path) -> Vec<PathBuf> {
    let minor = version.rsplit_once('.').map_or(version, |v| v.0);
    let mut out = Vec::new();
    // A library that belongs to the project counts first. It is a few folders down, by system and version.
    for project in [folder, root] {
        let mut level = vec![project.join("renv").join("library")];
        for _ in 0..4 {
            out.extend(level.iter().filter(|p| p.join("renv").join("DESCRIPTION").is_file()).cloned());
            level = level.iter().flat_map(|p| fs::read_dir(p).into_iter().flatten().flatten()).map(|e| e.path()).filter(|p| p.is_dir() && !p.join("DESCRIPTION").exists()).take(50).collect();
        }
    }
    for name in ["R_LIBS", "R_LIBS_USER", "R_LIBS_SITE"] {
        out.extend(std::env::var_os(name).iter().flat_map(std::env::split_paths));
    }
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        out.extend(var("LOCALAPPDATA").map(|p| p.join("R").join("win-library").join(minor)));
        out.extend(crate::places::usual().into_iter().filter(|p| p.name == "Documents").map(|p| Path::new(&p.path).join("R").join("win-library").join(minor)));
    } else {
        let own = var("HOME").map(|h| h.join("R"));
        out.extend(own.into_iter().flat_map(|h| fs::read_dir(h).into_iter().flatten().flatten()).map(|e| e.path().join(minor)));
        // On a Mac, by the kind of processor since R 4.1.
        let own = var("HOME").filter(|_| cfg!(target_os = "macos")).map(|h| h.join("Library/R"));
        out.extend(own.into_iter().flat_map(|r| [r.join("arm64"), r.join("x86_64"), r]).map(|r| r.join(minor).join("library")));
        out.extend(["/usr/local/lib/R/site-library", "/usr/lib/R/site-library", "/usr/share/R/library"].map(PathBuf::from));
    }
    out.push(home.join("site-library"));
    out.push(home.join("library"));
    out
}

/// The fields of a DESCRIPTION file.
fn fields(text: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut last = String::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(value) = out.get_mut(&last) {
                *value += &format!("\n{}", line.trim());
            }
        } else if let Some((name, value)) = line.split_once(':') {
            last = name.to_owned();
            out.insert(last.clone(), value.trim().to_owned());
        }
    }
    out
}

fn dependencies(fields: &BTreeMap<String, String>) -> Vec<String> {
    let lists = ["Depends", "Imports", "LinkingTo"].iter().filter_map(|f| fields.get(*f));
    let names = lists.flat_map(|l| l.split(',')).map(|d| d.split(['(', '\n', ' ']).find(|p| !p.is_empty()).unwrap_or("").to_owned());
    names.filter(|n| !n.is_empty() && n != "R").collect()
}

/// Find these packages, and everything that they need themselves. Returns how many there are.
fn resolve(out: &mut Needs, wanted: BTreeSet<String>, libraries: &[PathBuf], folder: &Path) -> usize {
    // A list from another tool knows packages that are not installed here.
    let earlier: Option<Value> = text_of(&folder.join("manifest.json")).and_then(|t| serde_json::from_str(&t).ok());
    let mut open: Vec<String> = wanted.into_iter().collect();
    let mut seen: HashSet<String> = open.iter().cloned().collect();
    let (mut missing, mut local) = (Vec::new(), Vec::new());
    while let Some(name) = open.pop() {
        let place = libraries.iter().map(|l| l.join(&name).join("DESCRIPTION")).find(|p| p.is_file());
        let known = place.and_then(|p| text_of(&p)).map(|t| fields(&t));
        let (about, entry) = match known {
            Some(about) if about.get("Priority").is_some_and(|p| p == "base") => continue,
            Some(about) => {
                let entry = source(&about);
                (about, entry)
            }
            None => {
                let entry = earlier.as_ref().map(|e| e["packages"][&name].clone()).filter(Value::is_object);
                let about = entry.as_ref().and_then(|e| e["description"].as_object()).map(|d| d.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect());
                match (about, entry) {
                    (Some(about), entry) => (about, entry),
                    _ => {
                        missing.push(name);
                        continue;
                    }
                }
            }
        };
        open.extend(dependencies(&about).into_iter().filter(|d| seen.insert(d.clone())));
        match entry {
            Some(entry) => _ = out.packages.insert(name, entry),
            None => local.push(name),
        }
    }
    missing.sort();
    local.sort();
    let (them, one) = |n: &[String]| -> (String, bool) { (together(&n.iter().map(String::as_str).collect::<Vec<_>>()), n.len() == 1) }(&missing);
    if !missing.is_empty() {
        out.problems.push(format!("{them} {} not installed on this computer. Install {} in R first, so that the server gets the same version.", if one { "is" } else { "are" }, if one { "it" } else { "them" }));
    }
    if !local.is_empty() {
        let names = together(&local.iter().map(String::as_str).collect::<Vec<_>>());
        out.problems.push(format!("{names} came from a file on this computer, so the server cannot get {}. Install from CRAN, Bioconductor or GitHub.", if local.len() == 1 { "it" } else { "them" }));
    }
    out.packages.len()
}

/// Where the server can get a package from.
fn source(about: &BTreeMap<String, String>) -> Option<Value> {
    let get = |name: &str| about.get(name).map(String::as_str).filter(|v| !v.is_empty());
    let mut entry = json!({ "Source": "CRAN", "Repository": "https://cloud.r-project.org", "description": about });
    if get("RemoteType") == Some("github") || get("GithubRepo").is_some() {
        entry["Source"] = json!("github");
        entry["Repository"] = Value::Null;
        for (ours, theirs) in [("GithubRepo", "RemoteRepo"), ("GithubUsername", "RemoteUsername"), ("GithubRef", "RemoteRef"), ("GithubSha1", "RemoteSha")] {
            let value = get(ours).or_else(|| get(theirs))?;
            entry[ours] = json!(value);
            entry["description"][ours] = json!(value);
        }
    } else if get("biocViews").is_some() {
        entry["Source"] = json!("Bioconductor");
        entry["Repository"] = json!("https://bioconductor.org/packages/release/bioc");
    } else if get("Repository").is_none() && get("Priority") != Some("recommended") {
        return None;
    }
    Some(entry)
}

// ---- Python

/// The names of all packages that Python code imports, without what comes after a dot.
fn python_imports(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut in_text = false;
    for line in text.lines() {
        let marks = line.matches("\"\"\"").count() + line.matches("'''").count();
        let was = in_text;
        in_text ^= marks % 2 == 1;
        if was || marks > 0 {
            continue;
        }
        let line = line.trim_start().split('#').next().unwrap_or("").trim_end();
        let mut add = |name: &str| {
            let top = name.split('.').next().unwrap_or("");
            if is_word(top) {
                out.insert(top.to_owned());
            }
        };
        if let Some(rest) = line.strip_prefix("import ") {
            for part in rest.split([',', ';']) {
                let words: Vec<&str> = part.split_whitespace().collect();
                if matches!(words[..], [_] | [_, "as", _]) {
                    add(words[0]);
                }
            }
        } else if let Some(rest) = line.strip_prefix("from ") {
            let mut words = rest.split_whitespace();
            if let (Some(name), Some("import")) = (words.next(), words.next()) {
                add(name);
            }
        }
    }
    out
}

/// Packages whose name is not the one in the code, and others that are safe to ask for by name.
/// Asking for just any name would be dangerous: anyone can publish a package that is called like your own file.
fn well_known(import: &str) -> Option<&'static str> {
    const OTHERS: [(&str, &str); 14] = [
        ("PIL", "pillow"), ("bs4", "beautifulsoup4"), ("cv2", "opencv-python-headless"), ("dash_bootstrap_components", "dash-bootstrap-components"),
        ("dateutil", "python-dateutil"), ("docx", "python-docx"), ("dotenv", "python-dotenv"), ("great_tables", "great-tables"), ("pptx", "python-pptx"),
        ("psycopg2", "psycopg2-binary"), ("skimage", "scikit-image"), ("sklearn", "scikit-learn"), ("streamlit_folium", "streamlit-folium"), ("yaml", "PyYAML"),
    ];
    const SAME: [&str; 50] = [
        "altair", "anthropic", "bokeh", "dash", "duckdb", "faicons", "fastapi", "flask", "folium", "geopandas", "gradio", "htmltools", "httpx",
        "itables", "jinja2", "joblib", "jupyter", "lightgbm", "lxml", "matplotlib", "networkx", "numpy", "openai", "openpyxl", "pandas",
        "plotly", "plotnine", "polars", "psycopg", "pyarrow", "pydantic", "pymssql", "pyodbc", "pyreadr", "requests", "scipy", "seaborn", "shapely",
        "shiny", "shinyswatch", "shinywidgets", "sqlalchemy", "starlette", "statsmodels", "streamlit", "tabulate", "tqdm", "uvicorn", "xgboost", "xlsxwriter",
    ];
    OTHERS.iter().find(|o| o.0 == import).map(|o| o.1).or_else(|| SAME.iter().find(|s| **s == import).copied())
}

/// What comes with Python itself.
const STANDARD: &str = " __future__ abc argparse array ast asyncio atexit base64 bdb binascii bisect builtins bz2 calendar cgi cmath cmd code codecs collections \
    colorsys compileall concurrent configparser contextlib contextvars copy copyreg csv ctypes curses dataclasses datetime dbm decimal difflib dis doctest \
    email encodings ensurepip enum errno faulthandler fcntl filecmp fileinput fnmatch fractions ftplib functools gc getopt getpass gettext glob graphlib \
    grp gzip hashlib heapq hmac html http imaplib importlib inspect io ipaddress itertools json keyword linecache locale logging lzma mailbox marshal math \
    mimetypes mmap msvcrt multiprocessing netrc numbers operator optparse os pathlib pdb pickle pickletools pkgutil platform plistlib poplib posixpath \
    pprint profile pstats pwd py_compile pyclbr pydoc queue quopri random re readline reprlib resource rlcompleter runpy sched secrets select selectors \
    shelve shlex shutil signal site smtplib socket socketserver sqlite3 ssl stat statistics string stringprep struct subprocess symtable sys sysconfig \
    syslog tabnanny tarfile tempfile textwrap threading time timeit tkinter token tokenize tomllib trace traceback tracemalloc tty turtle types typing \
    unicodedata unittest urllib uuid venv warnings wave weakref webbrowser winreg winsound wsgiref xml xmlrpc zipapp zipfile zipimport zlib zoneinfo ";

/// The first two parts of a version, such as 3.12.
fn minor(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// The version of a Python, and the folders with its packages. What is in an earlier folder counts.
pub fn python_home(program: &str) -> Option<(String, Vec<PathBuf>)> {
    let folder = Path::new(program).parent()?;
    let own = folder.parent().filter(|p| p.join("pyvenv.cfg").is_file());
    if let Some(own) = own {
        let text = text_of(&own.join("pyvenv.cfg"))?;
        let version = text.lines().filter_map(|l| l.split_once('=')).find(|(name, _)| name.trim().starts_with("version")).map(|(_, v)| v.trim().to_owned())?;
        // Uv and others write more than the number, such as "3.12.4.final.0".
        let version = version.split('.').take(3).collect::<Vec<_>>().join(".");
        let packages = if cfg!(windows) { own.join("Lib").join("site-packages") } else { own.join("lib").join(format!("python{}", minor(&version))).join("site-packages") };
        return Some((version, vec![packages]));
    }
    let from_header = |path: PathBuf| text_of(&path)?.lines().find_map(|l| l.strip_prefix("#define PY_VERSION ").map(|v| v.trim().trim_matches('"').to_owned()));
    if cfg!(windows) {
        return Some((from_header(folder.join("include").join("patchlevel.h"))?, vec![folder.join("Lib").join("site-packages")]));
    }
    let mut places = vec![folder.parent()?.to_owned()];
    // It may be a link to where its files are, as from Homebrew.
    let real = fs::canonicalize(program).ok();
    places.extend(real.as_ref().and_then(|p| Some(p.parent()?.parent()?.to_owned())));
    if cfg!(target_os = "macos") && folder == Path::new("/usr/bin") {
        // This one only starts the Python in Apple's tools for developers.
        let tools = ["/var/db/xcode_select_link", "/Library/Developer/CommandLineTools"].map(Path::new);
        places.extend(tools.map(|t| t.join("Library/Frameworks/Python3.framework/Versions/Current")));
    }
    // The file is often named after its version. There may be headers of others next to it.
    let named = real.as_ref().and_then(|p| p.file_name()?.to_str()?.strip_prefix("python")).filter(|v| v.starts_with("3.") && v[2..].parse::<u32>().is_ok());
    let packages = |place: &Path, version: &str| {
        if cfg!(target_os = "linux") && place == Path::new("/usr") {
            let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
            return system_packages(place, home.as_deref(), &minor(version));
        }
        vec![place.join("lib").join(format!("python{}", minor(version))).join("site-packages")]
    };
    let known = places.iter().find_map(|place| {
        let mut versions: Vec<_> = fs::read_dir(place.join("include")).ok()?.flatten().filter_map(|e| from_header(e.path().join("patchlevel.h"))).collect();
        versions.retain(|v| named.is_none_or(|n| minor(v) == n));
        versions.sort_by(|a, b| natural(a, b));
        let version = versions.pop()?;
        let packages = packages(place, &version);
        Some((version, packages))
    });
    // Most Linux systems have the headers only for developers.
    known.or_else(|| {
        let version = named?;
        places.iter().map(|place| packages(place, version)).find(|all| all.iter().any(|p| p.is_dir())).map(|all| (version.to_owned(), all))
    })
}

/// Where the Python of a Linux system looks for packages, in its order: the user's own, those for this
/// computer, and those of the system. Debian and Ubuntu have their own name for the last two.
fn system_packages(usr: &Path, home: Option<&Path>, minor: &str) -> Vec<PathBuf> {
    let python = format!("python{minor}");
    let mut out: Vec<PathBuf> = home.map(|h| h.join(".local/lib").join(&python).join("site-packages")).into_iter().collect();
    if usr.join("lib/python3/dist-packages").is_dir() {
        out.extend([usr.join("local/lib").join(&python), usr.join("lib/python3"), usr.join("lib").join(&python)].map(|p| p.join("dist-packages")));
    } else {
        out.extend(["local/lib64", "local/lib", "lib64", "lib"].map(|lib| usr.join(lib).join(&python).join("site-packages")));
    }
    out.retain(|p| p.is_dir());
    out
}

/// Installed packages by what one imports: their names and versions.
fn installed(folders: &[PathBuf]) -> HashMap<String, Vec<(String, String)>> {
    let mut out: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut seen = BTreeSet::new();
    // Those that came with a Linux system often have the older kind of notes.
    let notes = |name: &str| name.ends_with(".dist-info") || name.ends_with(".egg-info");
    for entry in folders.iter().flat_map(|f| fs::read_dir(f).into_iter().flatten().flatten()).filter(|e| notes(&e.file_name().to_string_lossy())) {
        let read = |name: &str| fs::read(entry.path().join(name)).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
        let Some(about) = read("METADATA").or_else(|| read("PKG-INFO")) else { continue };
        let about = fields(about.split("\n\n").next().unwrap_or(""));
        let (Some(name), Some(version)) = (about.get("Name"), about.get("Version")) else { continue };
        // Python uses the first one it comes to.
        if !seen.insert(name.to_lowercase().replace(['_', '.'], "-")) {
            continue;
        }
        let mut modules: BTreeSet<String> = match read("top_level.txt") {
            Some(list) => list.split_whitespace().map(str::to_owned).collect(),
            None => {
                let files = read("RECORD").unwrap_or_default();
                files.lines().filter_map(|l| l.split(['/', ',']).next()).map(|m| m.split('.').next().unwrap_or(m).to_owned()).filter(|m| is_word(m)).collect()
            }
        };
        // Debian and Ubuntu take the list of files away. Most packages are imported by their own name.
        if modules.is_empty() {
            let module = name.to_lowercase().replace(['-', '.'], "_");
            modules.extend(Some(module).filter(|m| [m.clone(), format!("{m}.py")].iter().any(|f| entry.path().with_file_name(f).exists())));
        }
        for module in modules {
            out.entry(module).or_default().push((name.clone(), version.clone()));
        }
    }
    out
}

fn python_needs(out: &mut Needs, root: &str, found: &Found, code: &str, extra: BTreeSet<&str>, texts: &[(&str, &str)], programs: &Programs) {
    let folder = Path::new(&found.folder);
    let program = programs.python.clone().or_else(|| session::find(Language::Python, root).into_iter().next());
    let home = program.as_deref().and_then(python_home);
    out.python = Some(home.as_ref().map(|h| h.0.clone()).unwrap_or_default());
    let installed = home.as_ref().map(|h| installed(&h.1)).unwrap_or_default();
    out.pip = installed.get("pip").and_then(|p| p.first()).map_or("24.0".into(), |p| p.1.clone());
    if folder.join("requirements.txt").is_file() {
        if !texts.iter().any(|(name, _)| *name == "requirements.txt") {
            out.problems.push("requirements.txt has to go along, because it names the packages for the server.".into());
        }
        return out.notes.push("Python packages from requirements.txt".into());
    }
    if let Some(text) = text_of(&Path::new(root).join("requirements.txt")) {
        out.made.push(("requirements.txt".into(), text.into_bytes()));
        return out.notes.push("Python packages from the project's requirements.txt".into());
    }
    let own = |name: &str| ["", "src"].iter().any(|f| folder.join(f).join(format!("{name}.py")).is_file() || folder.join(f).join(name).is_dir());
    let mut lines = BTreeSet::new();
    let mut unknown = Vec::new();
    for import in python_imports(code).iter().map(String::as_str).chain(extra) {
        if STANDARD.contains(&format!(" {import} ")) || own(import) {
            continue;
        }
        match (installed.get(import), well_known(import)) {
            (Some(all), _) => lines.extend(all.iter().map(|(name, version)| format!("{name}=={version}"))),
            (None, Some(name)) => _ = lines.insert(name.to_owned()),
            (None, None) => unknown.push(import.to_owned()),
        }
    }
    if !unknown.is_empty() {
        let names = together(&unknown.iter().map(String::as_str).collect::<Vec<_>>());
        let (is, it) = if unknown.len() == 1 { ("is", "it") } else { ("are", "them") };
        out.problems.push(format!("{names} {is} not installed on this computer. Install {it} first, or name {it} in a requirements.txt."));
    }
    let list: Vec<&str> = lines.iter().map(String::as_str).collect();
    out.notes.push(if list.len() < 4 { format!("Python packages: {}", together(&list)) } else { format!("{} Python packages, found in your imports", list.len()) });
    out.made.push(("requirements.txt".into(), format!("{}\n", list.join("\n")).into_bytes()));
}

/// The version on the server that comes closest to this one.
pub fn closest(wanted: &str, there: &[String]) -> Option<String> {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).chain([0, 0, 0]).take(3).collect::<Vec<_>>();
    let mut there: Vec<&String> = there.iter().collect();
    there.sort_by_key(|v| parts(v));
    let want = parts(wanted);
    let same = there.iter().rfind(|v| parts(v)[..2] == want[..2]);
    let later = there.iter().find(|v| parts(v) > want);
    there.iter().find(|v| **v == wanted).or(same).or(later.filter(|_| !wanted.is_empty())).or(there.last()).map(|v| (*v).clone())
}

#[cfg(test)]
pub mod tests {
    use std::io::Read;

    use super::*;
    use crate::machine::tests::TempDir;

    fn write(dir: &TempDir, name: &str, text: &str) {
        let path = dir.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// An R that is only made of files: with shiny from CRAN, one package from GitHub, and one from a file.
    pub fn pretend_r(dir: &TempDir) -> String {
        let add = |name: &str, more: &str| write(dir, &format!("R/library/{name}/DESCRIPTION"), &format!("Package: {name}\nVersion: 1.2.3\n{more}"));
        write(dir, "R/library/base/DESCRIPTION", "Package: base\nVersion: 4.6.2\nPriority: base\n");
        add("utils", "Priority: base\n");
        add("shiny", "Depends: R (>= 3.0.2),\n    utils\nImports: htmltools (>= 0.5),\n    R6\nRepository: CRAN\nDescription: Makes it\n  easy.\n");
        add("htmltools", "LinkingTo: Rcpp\nRepository: RSPM\n");
        add("Rcpp", "Repository: CRAN\n");
        add("R6", "Repository: CRAN\n");
        add("limma", "biocViews: Software\n");
        add("ours", "RemoteType: github\nRemoteRepo: ours\nRemoteUsername: team\nRemoteRef: HEAD\nRemoteSha: abc123\n");
        add("private", "");
        // Only the place matters, so there is no such file.
        dir.0.join("R/bin/x64/Rterm.exe").to_string_lossy().into_owned()
    }

    /// The same for Python, with pandas and one package that nobody else has.
    pub fn pretend_python(dir: &TempDir) -> String {
        let packages = if cfg!(windows) { "py/Lib/site-packages" } else { "py/lib/python3.12/site-packages" };
        write(dir, if cfg!(windows) { "py/include/patchlevel.h" } else { "py/include/python3.12/patchlevel.h" }, "/* x */\n#define PY_VERSION              \"3.12.4\"\n");
        write(dir, &format!("{packages}/pandas-2.2.0.dist-info/METADATA"), "Metadata-Version: 2.1\nName: pandas\nVersion: 2.2.0\n\nLong text\nName: wrong\n");
        write(dir, &format!("{packages}/pandas-2.2.0.dist-info/RECORD"), "pandas/__init__.py,sha256=x,1\npandas-2.2.0.dist-info/METADATA,,\n");
        write(dir, &format!("{packages}/Our_Tools-0.1.dist-info/METADATA"), "Name: Our-Tools\nVersion: 0.1\n");
        write(dir, &format!("{packages}/Our_Tools-0.1.dist-info/top_level.txt"), "ourtools\n");
        write(dir, &format!("{packages}/pip-26.3.dist-info/METADATA"), "Name: pip\nVersion: 26.3\n");
        write(dir, &format!("{packages}/pip-26.3.dist-info/top_level.txt"), "pip\n");
        let program = if cfg!(windows) { "py/python.exe" } else { "py/bin/python" };
        dir.0.join(program).to_string_lossy().into_owned()
    }

    fn server() -> To {
        To::new(dataflow::Kind::Server, "https://connect.example.org")
    }

    fn programs(dir: &TempDir) -> Programs {
        Programs { r: Some(pretend_r(dir)), python: Some(pretend_python(dir)) }
    }

    fn found(dir: &TempDir) -> Vec<(String, Kind, String)> {
        let root = dir.0.join("p");
        let shown = |f: &Found| Path::new(&f.folder).strip_prefix(&root).unwrap().join(&f.file).to_string_lossy().replace('\\', "/");
        find(&root.to_string_lossy()).iter().map(|f| (shown(f), f.kind, f.entry.clone())).collect()
    }

    fn plan(dir: &TempDir, at: usize) -> Plan {
        let root = dir.0.join("p").to_string_lossy().into_owned();
        survey(&root, &find(&root)[at], &programs(dir), &Flow::default()).unwrap()
    }

    fn going(plan: &Plan) -> Vec<&str> {
        plan.files.iter().filter(|f| f.goes).map(|f| f.name.as_str()).collect()
    }

    /// What the server would unpack.
    pub fn unpack(bundle: &[u8]) -> BTreeMap<String, Vec<u8>> {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bundle));
        let files = archive.entries().unwrap().map(|entry| {
            let mut entry = entry.unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (entry.path().unwrap().to_string_lossy().into_owned(), bytes)
        });
        files.collect()
    }

    fn list(files: &BTreeMap<String, Vec<u8>>) -> Value {
        serde_json::from_slice(&files["manifest.json"]).unwrap()
    }

    #[test]
    fn apps_and_reports_are_recognised() {
        let dir = TempDir::new();
        for (name, text) in [
            ("one/app.R", "library(shiny)\nshinyApp(ui, server)\n"),
            ("two/server.R", "function(input, output) {}\n"),
            ("three/plumber.R", "#* @get /\n"),
            ("four/app.py", "import streamlit as st\nst.write(1)\n"),
            ("four/helpers.py", "import streamlit as st\n"),
            ("four/pages/more.py", "import streamlit as st\n"),
            ("five/app.py", "from flask import Flask\nfrom dash import Dash\nserver = Flask(__name__)\nvisits: Dash = Dash(server=server)\n"),
            ("six/main.py", "from fastapi import FastAPI\n\napp = FastAPI()\n"),
            ("seven/serve.py", "import flask\napplication = flask.Flask(__name__)\n"),
            ("eight/my-app.py", "from shiny.express import ui\n"),
            ("eight/core.py", "from shiny import App, ui\napp = App(page, server)\n"),
            ("nine/app.py", "import gradio as gr\nwith gr.Blocks() as demo:\n    gr.Markdown('x')\n"),
            ("report.qmd", "---\ntitle: \"Flu visits\"\nformat: html\n---\n"),
            ("live.qmd", "---\ntitle: Live\nserver: shiny\n---\n"),
            ("old.Rmd", "---\nruntime: shiny_prerendered\n---\n"),
            ("plain.Rmd", "Text\n"),
            ("_part.qmd", "Text\n"),
            ("site/_quarto.yml", "project:\n  type: website\n"),
            ("site/index.qmd", "---\ntitle: Home\n---\n"),
            ("site/other.qmd", "---\ntitle: Other\n---\n"),
            ("report.html", "<p>12</p>"),
            // None of these is one.
            ("ten/app.R", "x <- 1\n"),
            ("ten/tool.py", "import os\nclass App: pass\napp = App()\n"),
            ("ten/notes.md", "app.R\n"),
            ("node_modules/x/index.html", ""),
            ("ten/deep/app.R", "library(shiny)\n"),
        ] {
            write(&dir, &format!("p/{name}"), text);
        }
        let found = found(&dir);
        let plain = |file: &str, kind| (file.to_owned(), kind, String::new());
        let with = |file: &str, kind, entry: &str| (file.to_owned(), kind, entry.to_owned());
        for wanted in [
            plain("one/app.R", Kind::Shiny),
            plain("two/server.R", Kind::Shiny),
            plain("three/plumber.R", Kind::Plumber),
            with("four/app.py", Kind::Streamlit, "app.py"),
            with("five/app.py", Kind::Dash, "app:visits"),
            with("six/main.py", Kind::FastApi, "main"),
            with("seven/serve.py", Kind::Flask, "serve"),
            with("eight/my-app.py", Kind::ShinyPython, "shiny.express.app:my_2d_app_2e_py"),
            with("eight/core.py", Kind::ShinyPython, "core"),
            with("nine/app.py", Kind::Gradio, "app"),
            plain("report.qmd", Kind::Quarto),
            plain("live.qmd", Kind::QuartoShiny),
            plain("old.Rmd", Kind::MarkdownShiny),
            plain("plain.Rmd", Kind::Markdown),
            plain("site/index.qmd", Kind::Quarto),
            plain("report.html", Kind::Page),
        ] {
            assert!(found.contains(&wanted), "{wanted:?} is missing in {found:#?}");
        }
        assert_eq!(found.len(), 16, "{found:#?}");
        assert_eq!(found.last().unwrap().1, Kind::Page, "finished pages come last");
        let root = dir.0.join("p").to_string_lossy().into_owned();
        let title = |file: &str| title_in(find(&root).iter().find(|f| f.file == file).unwrap());
        assert_eq!((title("report.qmd").as_deref(), title("plain.Rmd")), (Some("Flu visits"), None));
    }

    #[test]
    fn data_and_passwords_stay_unless_the_user_decides() {
        let dir = TempDir::new();
        for (name, text) in [
            ("app.R", "library(shiny)\nvisits <- read.csv(\"data/visits.csv\")\nlogo <- \"Logo.png\"\nsource('R/plots.R')\nother <- readRDS(\"C:/Users/me/x.rds\")\n"),
            ("R/plots.R", "ours::plot_it()\n"),
            ("data/visits.csv", "id,name\n"),
            ("data/other.csv", "id,name\n"),
            ("config.yml", "db:\n  password: \"hunter2hunter2\"\n"),
            ("www/logo.png", "x"),
            ("plot.png", "x"),
            ("ignored.R", "x\n"),
            (".gitignore", "ignored.R\n"),
            (".Renviron", "KEY=1\n"),
            (".env", "KEY=1\n"),
            (".streamlit/secrets.toml", "x\n"),
            ("server.key", "x"),
            (".RData", "x"),
            ("renv/activate.R", "x\n"),
            ("renv.lock", "{}"),
            (".Rprofile", "options(x = 1)\nsource(\"renv/activate.R\")\n"),
            ("env/pyvenv.cfg", "x\n"),
            ("env/lib/x.py", "x\n"),
            (".git/config", "x"),
            ("manifest.json", "{}"),
        ] {
            write(&dir, &format!("p/{name}"), text);
        }
        let mut plan = plan(&dir, 0);
        assert_eq!(going(&plan), ["app.R", ".Rprofile", "config.yml", "R/plots.R", "www/logo.png"]);
        let file = |plan: &Plan, name: &str| plan.files.iter().find(|f| f.name == name).cloned();
        assert_eq!(file(&plan, "data/visits.csv").unwrap().named_in.as_deref(), Some("app.R"));
        assert_eq!(file(&plan, "data/other.csv").unwrap().named_in, None);
        assert_eq!(file(&plan, "ignored.R").unwrap().sort, Sort::Data, "git was told to leave it out as well");
        for gone in [".RData", "renv/activate.R", "renv.lock", "env/lib/x.py", ".git/config", "manifest.json"] {
            assert!(file(&plan, gone).is_none(), "{gone}");
        }
        for secret in [".Renviron", ".env", ".streamlit/secrets.toml", "server.key"] {
            assert!(!Plan::may_change(&file(&plan, secret).unwrap()), "{secret}");
        }
        let warnings = plan.warnings().join("\n");
        for part in ["app.R uses visits.csv, which will not", "never go along", "config.yml may contain a password or key in line 2", "app.R uses C:/Users/me/x.rds, which the server cannot see"] {
            assert!(warnings.contains(part), "{part} is missing in {warnings}");
        }

        // The user wants this one, and even a mistake in the window cannot send a password.
        for file in &mut plan.files {
            file.goes |= file.name == "data/visits.csv" || file.sort == Sort::Secret;
        }
        assert!(plan.warnings().join("\n").contains("1 file that may hold data goes along"));
        let files = unpack(&plan.pack(&Flow::default(), &server()).unwrap().look());
        assert_eq!(files.keys().map(String::as_str).collect::<Vec<_>>(), [".Rprofile", "R/plots.R", "app.R", "config.yml", "data/visits.csv", "manifest.json", "www/logo.png"]);
        assert_eq!(files[".Rprofile"], b"options(x = 1)\n");
        let list = list(&files);
        assert_eq!(list["files"].as_object().unwrap().len(), 6);
        assert_eq!(list["files"]["data/visits.csv"]["checksum"], format!("{:x}", md5::compute("id,name\n")));
        assert_eq!((&list["version"], &list["metadata"]["appmode"], &list["platform"]), (&json!(1), &json!("shiny"), &json!("4.6.2")));
    }

    #[test]
    fn capital_letters_that_only_matter_on_the_server_are_noticed() {
        let dir = TempDir::new();
        write(&dir, "p/app.R", "library(shiny)\n# source(\"r/other.R\")\nsource(\"r/Plots.R\")\n");
        write(&dir, "p/R/plots.R", "x\n");
        write(&dir, "p/R/other.R", "x\n");
        let warnings = plan(&dir, 0).warnings();
        assert_eq!(warnings, ["app.R says r/Plots.R, but the file is R/plots.R. The server tells capital letters apart."]);
    }

    #[test]
    fn a_report_takes_only_what_it_names() {
        let dir = TempDir::new();
        for (name, text) in [
            ("report.qmd", "---\ntitle: Flu\nbibliography: refs.bib\n---\nText with other::words that is not code.\n\n```{r}\n#| label: x\nsource(\"R/load.R\")\nlibrary(ours)\n```\n\nMean `r htmltools::x()`.\n"),
            ("R/load.R", "source(here::here(\"R\", \"deeper.R\"))\n"),
            ("R/deeper.R", "x\n"),
            ("R/unrelated.R", "library(private)\n"),
            ("second.qmd", "Text\n"),
            ("refs.bib", "x\n"),
        ] {
            write(&dir, &format!("p/{name}"), text);
        }
        write(&dir, "R/library/knitr/DESCRIPTION", "Package: knitr\nVersion: 1\nRepository: CRAN\n");
        write(&dir, "R/library/rmarkdown/DESCRIPTION", "Package: rmarkdown\nVersion: 1\nRepository: CRAN\n");
        write(&dir, "R/library/here/DESCRIPTION", "Package: here\nVersion: 1\nRepository: CRAN\n");
        let plan = plan(&dir, 0);
        assert_eq!(going(&plan), ["report.qmd", "R/deeper.R", "R/load.R", "refs.bib"]);
        assert!(plan.needs.problems.is_empty(), "{:?}", plan.needs.problems);
        let list = list(&unpack(&plan.pack(&Flow::default(), &server()).unwrap().look()));
        assert_eq!(list["metadata"], json!({ "appmode": "quarto-static", "content_category": null, "primary_rmd": "report.qmd" }));
        assert_eq!(list["quarto"], json!({ "version": "99.9.9", "engines": ["knitr"] }));
        assert_eq!(list["packages"].as_object().unwrap().keys().collect::<Vec<_>>(), ["Rcpp", "here", "htmltools", "knitr", "ours", "rmarkdown"]);
    }

    #[test]
    fn a_finished_page_goes_alone() {
        let dir = TempDir::new();
        write(&dir, "p/report.html", "<p>x</p>");
        write(&dir, "p/report_files/x.js", "x");
        write(&dir, "p/data.csv", "x");
        let plan = plan(&dir, 0);
        assert_eq!(going(&plan), ["report.html", "report_files/x.js"]);
        assert_eq!(plan.files.len(), 2);
        let list = list(&unpack(&plan.pack(&Flow::default(), &server()).unwrap().look()));
        assert_eq!(list["metadata"], json!({ "appmode": "static", "content_category": null, "primary_html": "report.html" }));
        assert!(list.get("packages").is_none() && list.get("python").is_none());
    }

    #[test]
    fn r_packages_are_found_in_code_and_followed() {
        let code = "library(shiny); library(\"limma\")\nsuppressPackageStartupMessages(library(package = 'dplyr'))\nif (!requireNamespace('ours', quietly = TRUE)) stop()\n\
            requireNamespace(name)\nlibrary(p, character.only = TRUE)\nR6::R6Class(\"x::y\")  # old::thing\npacman::p_load(tidyr, \"purrr\")\nmylibrary(no)\nx <- \"a#b\"; stats:::q\n";
        let found: Vec<String> = r_packages(code).into_iter().collect();
        assert_eq!(found, ["R6", "dplyr", "limma", "ours", "pacman", "purrr", "shiny", "stats", "tidyr"]);

        let dir = TempDir::new();
        write(&dir, "p/app.R", "library(shiny)\nlibrary(ours)\nlimma::x()\n");
        let first = plan(&dir, 0);
        assert!(first.needs.problems.is_empty(), "{:?}", first.needs.problems);
        assert_eq!(first.needs.notes, ["6 R packages, for R 4.6.2"]);
        let list = list(&unpack(&first.pack(&Flow::default(), &server()).unwrap().look()));
        let packages = &list["packages"];
        assert_eq!(packages.as_object().unwrap().keys().collect::<Vec<_>>(), ["R6", "Rcpp", "htmltools", "limma", "ours", "shiny"]);
        assert_eq!(packages["shiny"]["Source"], "CRAN");
        assert_eq!(packages["shiny"]["description"]["Description"], "Makes it\neasy.");
        assert_eq!(packages["limma"]["Source"], "Bioconductor");
        assert_eq!(packages["ours"], json!({
            "Source": "github", "Repository": null, "GithubRepo": "ours", "GithubUsername": "team", "GithubRef": "HEAD", "GithubSha1": "abc123",
            "description": {
                "Package": "ours", "Version": "1.2.3", "RemoteType": "github", "RemoteRepo": "ours", "RemoteUsername": "team", "RemoteRef": "HEAD", "RemoteSha": "abc123",
                "GithubRepo": "ours", "GithubUsername": "team", "GithubRef": "HEAD", "GithubSha1": "abc123"
            }
        }));

        write(&dir, "p/app.R", "library(shiny)\nlibrary(private)\nlibrary(absent)\nlibrary(gone)\n");
        let problems = plan(&dir, 0).needs.problems;
        assert_eq!(problems.len(), 2);
        assert!(problems[0].starts_with("absent and gone are not installed on this computer."), "{problems:?}");
        assert!(problems[1].starts_with("private came from a file on this computer"), "{problems:?}");
        // A list made elsewhere fills the gaps.
        write(&dir, "p/manifest.json", r#"{"packages":{"absent":{"Source":"CRAN","description":{"Version":"1"}},"gone":{"Source":"CRAN","description":{"Imports":"R6"}}}}"#);
        assert_eq!(plan(&dir, 0).needs.problems.len(), 1);
    }

    #[test]
    fn python_packages_come_from_the_list_or_from_imports() {
        let dir = TempDir::new();
        write(&dir, "p/app.py", "\"\"\"Shows\nimport nothing from this text\n\"\"\"\nimport os, sys\nimport pandas as pd\nimport streamlit as st\nimport helpers\nfrom PIL import Image\nfrom ourtools.x import y\nfrom . import z\n");
        write(&dir, "p/helpers.py", "from datetime import date\nimport numpy.linalg\n");
        let first = plan(&dir, 0);
        assert!(first.needs.problems.is_empty(), "{:?}", first.needs.problems);
        let files = unpack(&first.pack(&Flow::default(), &server()).unwrap().look());
        assert_eq!(String::from_utf8_lossy(&files["requirements.txt"]), "Our-Tools==0.1\nnumpy\npandas==2.2.0\npillow\nstreamlit\n");
        assert!(!dir.0.join("p/requirements.txt").exists(), "the project stays as it is");
        let list = list(&files);
        assert_eq!(list["metadata"]["entrypoint"], "app.py");
        assert_eq!(list["python"], json!({ "version": "3.12.4", "package_manager": { "name": "pip", "version": "26.3", "package_file": "requirements.txt" } }));
        assert!(list["files"].get("requirements.txt").is_some());

        // Anyone could publish a package with this name.
        write(&dir, "p/helpers.py", "import colleague_tools\n");
        let problems = plan(&dir, 0).needs.problems;
        assert_eq!(problems, ["colleague_tools is not installed on this computer. Install it first, or name it in a requirements.txt."]);
        write(&dir, "p/requirements.txt", "streamlit==1.40\n");
        let last = plan(&dir, 0);
        assert!(last.needs.problems.is_empty());
        assert_eq!(unpack(&last.pack(&Flow::default(), &server()).unwrap().look())["requirements.txt"], b"streamlit==1.40\n");
    }

    #[test]
    fn the_closest_version_on_the_server_is_used() {
        let there = ["3.9.18", "3.12.1", "3.12.10", "3.13.0"].map(str::to_owned);
        for (mine, best) in [("3.12.4", "3.12.10"), ("3.12.1", "3.12.1"), ("3.14.11", "3.13.0"), ("3.10.2", "3.12.1"), ("", "3.13.0")] {
            assert_eq!(closest(mine, &there).as_deref(), Some(best), "{mine}");
        }
        assert_eq!(closest("3.12.4", &[]), None);
    }

    /// Looks at the R and Python on this computer, if there are any. Nothing is started.
    #[test]
    fn the_installed_languages_can_be_read_without_starting_them() {
        for program in session::find(Language::R, "") {
            let home = r_home(&program).unwrap_or_else(|| panic!("no home for {program}"));
            let version = r_version(&home).unwrap();
            let mut needs = Needs::default();
            resolve(&mut needs, BTreeSet::from(["stats".into()]), &r_libraries(&home, &version, Path::new("none"), Path::new("none")), Path::new("none"));
            assert!(needs.problems.is_empty() && needs.packages.is_empty(), "{:?}", needs.problems);
        }
        for program in session::find(Language::Python, "") {
            let (version, packages) = python_home(&program).unwrap_or_else(|| panic!("no home for {program}"));
            assert!(version.starts_with('3') && !packages.is_empty() && packages.iter().all(|p| p.is_dir()), "{program} {version} {packages:?}");
        }
    }

    #[test]
    fn packages_of_a_linux_system_are_found_in_all_its_folders() {
        let dir = TempDir::new();
        let package = |folder: &str, notes: &str, name: &str, version: &str| {
            let file = if notes == "egg-info" { "PKG-INFO" } else { "METADATA" };
            write(&dir, &format!("{folder}/{name}-{version}.{notes}/{file}"), &format!("Name: {name}\nVersion: {version}\n"));
            write(&dir, &format!("{folder}/{name}-{version}.{notes}/top_level.txt"), &format!("{}\n", name.to_lowercase()));
        };
        let found = |usr: &str| {
            let folders = system_packages(&dir.0.join(usr), Some(&dir.0.join("home")), "3.12");
            let mut all: Vec<String> = installed(&folders).into_values().flatten().map(|(name, version)| format!("{name} {version}")).collect();
            all.sort();
            all.join(", ")
        };
        // Ubuntu: the older kind of notes, and one package that was installed again since.
        package("ubuntu/lib/python3/dist-packages", "egg-info", "Mako", "1.3.2");
        package("ubuntu/lib/python3/dist-packages", "dist-info", "requests", "2.31.0");
        package("ubuntu/local/lib/python3.12/dist-packages", "dist-info", "Requests", "2.32.3");
        // Without a list of its files.
        write(&dir, "ubuntu/lib/python3/dist-packages/wheel-0.42.0.dist-info/METADATA", "Name: wheel\nVersion: 0.42.0\n");
        write(&dir, "ubuntu/lib/python3/dist-packages/wheel/__init__.py", "");
        // This belongs to another Python.
        package("ubuntu/local/lib/python3.12/site-packages", "dist-info", "other", "1.0");
        assert_eq!(found("ubuntu"), "Mako 1.3.2, Requests 2.32.3, wheel 0.42.0");
        // Fedora
        package("fedora/lib64/python3.12/site-packages", "dist-info", "numpy", "2.1.0");
        package("fedora/lib/python3.12/site-packages", "dist-info", "idna", "3.7");
        package("fedora/lib/python3.11/site-packages", "dist-info", "old", "1.0");
        assert_eq!(found("fedora"), "idna 3.7, numpy 2.1.0");
        // What the user installed counts first on both.
        package("home/.local/lib/python3.12/site-packages", "dist-info", "requests", "2.33.0");
        assert_eq!(found("ubuntu"), "Mako 1.3.2, requests 2.33.0, wheel 0.42.0");
        assert_eq!(found("fedora"), "idna 3.7, numpy 2.1.0, requests 2.33.0");
    }
}
