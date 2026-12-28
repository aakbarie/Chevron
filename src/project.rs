//! Creates projects, and keeps track of those in Chevron's own folder.

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::Context;

use crate::app::{App, Dialog, Event};
use crate::board::{self, Item};
use crate::git::Repository;
use crate::guide;
use crate::memory::same_path;
use crate::machine::Machine;
use crate::repo::GITHUB;
use crate::starter;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    R,
    Python,
    /// A library with its tests, and a program that uses it.
    Rust,
    /// The research in R, the same in Rust, and a page, a window and a server for it.
    App,
    Empty,
    /// A copy of a repository on GitHub.
    Repository,
}

/// A project that is about to be created.
#[derive(Clone, Default)]
pub struct Draft {
    /// For a copy: where it comes from, as the user typed it. The name is optional then.
    pub address: String,
    pub name: String,
    /// One sentence. It goes into the README, and from there to Memory Alpha.
    pub about: String,
    /// What should be ready first. It becomes the first milestone on the board.
    pub goal: String,
    pub kind: Kind,
    /// Create it in the team's folder.
    pub shared: bool,
    /// The approved request that it is for. Its plan goes on the board right away.
    pub request: Option<String>,
    /// Why it could not be copied.
    pub trouble: Option<String>,
}

impl Kind {
    pub const ALL: [Self; 6] = [Self::R, Self::Python, Self::Rust, Self::App, Self::Empty, Self::Repository];

    pub fn name(self) -> &'static str {
        match self {
            Self::R => "R Analysis",
            Self::Python => "Python Analysis",
            Self::Rust => "Rust Program",
            Self::App => "Scientific App",
            Self::Empty => "Empty Project",
            Self::Repository => "From GitHub",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::R => "Scripts, data and output",
            Self::Python => "Scripts and packages",
            Self::Rust => "Fast code with its tests",
            Self::App => "From R to web, desktop and server",
            Self::Empty => "Only a README and a guide",
            Self::Repository => "A copy with its history",
        }
    }
}

/// A name that can be used for a file or folder on any system.
pub fn safe_name(name: &str) -> String {
    let plain: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c }).collect();
    let plain: String = plain.trim_matches([' ', '.', '-']).chars().take(100).collect();
    let plain = plain.trim_end().to_owned();
    if is_device(&plain) { format!("{plain}-") } else { plain }
}

/// Windows keeps these names for devices, with or without an ending.
pub fn is_device(name: &str) -> bool {
    let device = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let numbered = device.len() == 4 && (device.starts_with("COM") || device.starts_with("LPT")) && device.ends_with(|c: char| c.is_ascii_digit());
    numbered || matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
}

/// Whether a file or folder can have exactly this name on any system.
pub fn usable(name: &str) -> bool {
    let wrong = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
    !name.is_empty() && !name.contains(wrong) && !name.starts_with(' ') && !name.ends_with(['.', ' ']) && !is_device(name)
}

impl Draft {
    pub fn folder_name(&self) -> String {
        match self.kind {
            Kind::Repository if self.name.trim().is_empty() => Repository::parse(&self.address, GITHUB).map(|r| safe_name(r.name())).unwrap_or_default(),
            _ => safe_name(&self.name),
        }
    }

    /// What will be created: folders end with a slash, files come with their text.
    pub fn files(&self) -> Vec<(String, String)> {
        if self.kind == Kind::Repository {
            return Vec::new();
        }
        let folder = |path: &str| (path.to_owned(), String::new());
        let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
        let mut out = Vec::new();
        let analysis = matches!(self.kind, Kind::R | Kind::Python);
        if analysis {
            out.extend([folder("data/raw/"), folder("data/clean/")]);
        }
        match self.kind {
            Kind::R => out.push(file("scripts/01-load.R", LOAD_R)),
            Kind::Python => out.push(file("scripts/01_load.py", LOAD_PYTHON)),
            Kind::App => out.extend(starter::files(self.name.trim(), &self.folder_name())),
            Kind::Rust => out.extend(starter::plain(&self.folder_name())),
            Kind::Empty | Kind::Repository => {}
        }
        if analysis {
            out.push(folder("output/"));
        }
        let readme = self.readme(&out);
        out.push((guide::README.into(), readme));
        out.push((guide::GUIDE.into(), guide::blank_guide(self.name.trim(), &self.sentence())));
        let special = match self.kind {
            Kind::App => starter::RULES,
            Kind::Rust => starter::PLAIN_RULES,
            _ => "",
        };
        out.push((guide::RULES.into(), guide::rules(self.name.trim(), &self.sentence(), special)));
        if !self.goal.trim().is_empty() {
            let item = Item { key: format!("{}-1", board::letters_for(&self.folder_name())), kind: board::Kind::Milestone, title: self.goal.trim().into(), order: 1.0, ..Default::default() };
            out.push((format!("{}/{}.md", board::FOLDER, item.key), item.print()));
        }
        match self.kind {
            Kind::R => out.extend([file(".gitignore", "# Data stays on this computer.\n/data/\n.Rhistory\n.RData\n")]),
            Kind::Python => out.extend([file(".gitignore", "# Data stays on this computer.\n/data/\n__pycache__/\n.venv/\n.ipynb_checkpoints/\n"), file("requirements.txt", "# One package on each line, such as pandas==3.0.0\n")]),
            Kind::App | Kind::Rust | Kind::Empty | Kind::Repository => {}
        }
        out
    }

    /// The same for people: every file, or the folders of a larger project with what is in them.
    pub fn shown(&self) -> Vec<(String, &'static str)> {
        let files = self.files().into_iter().map(|f| f.0);
        if self.kind != Kind::App {
            return files.map(|name| (name, "")).collect();
        }
        let folders = starter::FOLDERS_IN_SHORT.map(|(name, about)| (name.to_owned(), about));
        let others = files.filter(|f| [guide::README, guide::RULES].contains(&f.as_str()) || f.starts_with(board::FOLDER));
        folders.into_iter().chain([("docs/".to_owned(), "The user guide")]).chain(others.map(|name| (name, ""))).collect()
    }

    /// What it is for, with a full stop.
    fn sentence(&self) -> String {
        match self.about.trim() {
            "" => String::new(),
            about if about.ends_with(['.', '!', '?']) => about.to_owned(),
            about => format!("{about}."),
        }
    }

    fn readme(&self, files: &[(String, String)]) -> String {
        let (steps, folders) = match self.kind {
            Kind::App => (starter::STEPS, starter::FOLDERS),
            Kind::Rust => (starter::PLAIN_STEPS, starter::PLAIN_FOLDERS),
            Kind::Empty => ("", ""),
            _ => (STEPS, FOLDERS),
        };
        guide::readme(self.name.trim(), &self.sentence(), steps, folders, files)
    }
}

const LOAD_R: &str = "\
# Load the original data. Paths start at the project's folder.

# visits <- read.csv(\"data/raw/visits.csv\")
";

const LOAD_PYTHON: &str = "\
# Load the original data. Paths start at the project's folder.

# import pandas as pd
# visits = pd.read_csv(\"data/raw/visits.csv\")
";

const STEPS: &str = "\
## How to run it

1. Copy the original data into `data/raw`.
2. Run the files in `scripts` in the order of their numbers.
3. Look for tables and plots in `output`.

";

const FOLDERS: &str = "\
## Folders

| Folder       | What belongs there                                 |
|--------------|----------------------------------------------------|
| `data/raw`   | Original data. Never edit it.                      |
| `data/clean` | Data made by the scripts.                          |
| `scripts`    | Numbered in the order they run.                    |
| `output`     | Tables and plots. The scripts can make them again. |

Git and Memory Alpha leave out everything in `data`.
";

/// Whether Chevron wrote this line into a new project.
pub fn is_template(line: &str) -> bool {
    !line.trim().is_empty() && ([STEPS, FOLDERS, LOAD_R, LOAD_PYTHON, starter::STEPS, starter::FOLDERS, starter::RULES, starter::PLAIN_STEPS, starter::PLAIN_FOLDERS, starter::PLAIN_RULES].iter().any(|t| t.lines().any(|l| l == line)) || guide::is_template(line))
}

/// Create a project. Nothing that exists already is touched.
pub fn create(home: &str, draft: &Draft) -> Result<String, String> {
    let plain = |e: std::io::Error| e.to_string();
    let root = Path::new(home).join(draft.folder_name());
    if draft.shared {
        crate::team::make(home)?;
    } else {
        fs::create_dir_all(home).map_err(plain)?;
    }
    fs::create_dir(&root).map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { "there is a folder with this name already".into() } else { e.to_string() })?;
    for (name, text) in draft.files() {
        // Built from its parts, so that the path looks right on Windows too.
        let path: PathBuf = name.split('/').filter(|p| !p.is_empty()).fold(root.clone(), |path, part| path.join(part));
        if name.ends_with('/') {
            fs::create_dir_all(path).map_err(plain)?;
        } else {
            fs::create_dir_all(path.parent().unwrap_or(&root)).map_err(plain)?;
            fs::write(path, text).map_err(plain)?;
        }
    }
    Ok(root.to_string_lossy().into_owned())
}

/// This name, or the same with a number if there is a folder like that already.
pub fn free_name(home: &str, name: &str) -> String {
    let name = safe_name(name);
    let name = if name.is_empty() { "Project".to_owned() } else { name };
    let free = |n: &String| !Path::new(home).join(n).exists();
    std::iter::once(name.clone()).chain((2..).map(|i| format!("{name} {i}"))).find(free).unwrap_or(name)
}

/// The projects in Chevron's folder, by name.
pub fn projects_in_home(home: &str) -> Vec<String> {
    let folders = fs::read_dir(home).into_iter().flatten().flatten().filter(|e| e.path().is_dir());
    let mut found: Vec<PathBuf> = folders.filter(|e| !e.file_name().to_string_lossy().starts_with('.')).map(|e| e.path()).collect();
    found.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    found.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// Whether a program is part of an app on a Mac. Installing a new version replaces everything in there.
pub fn is_in_app(program: &Path) -> bool {
    program.parent().is_some_and(|p| p.ends_with("Contents/MacOS"))
}

/// Chevron's own folder, where projects and notes are kept unless the user picks another place.
pub fn app_folder() -> PathBuf {
    let program = std::env::current_exe().unwrap_or_default();
    let mut folder = program.parent().unwrap_or(Path::new("")).to_path_buf();
    // While developing, the program is inside `target`, which may be emptied at any time.
    if let Some(target) = folder.ancestors().find(|p| p.join("CACHEDIR.TAG").exists() || p.ends_with("target")) {
        folder = target.parent().unwrap_or(target).to_path_buf();
    }
    // Places where programs are installed are not for documents.
    let installed = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os).any(|p| folder.starts_with(p));
    if installed || is_in_app(&folder.join("chevron")) || folder.ends_with("bin") || folder.starts_with("/usr") || folder.starts_with("/opt") {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
        return home.join("Chevron");
    }
    folder
}

impl App {
    /// The folder that holds all projects.
    pub fn projects_folder(&self) -> String {
        self.settings.home.clone().unwrap_or_else(|| app_folder().join("Projects").to_string_lossy().into_owned())
    }

    /// Look for projects that were added or removed outside Chevron.
    pub fn look_for_projects(&mut self, ctx: &Context) {
        let home = self.projects_folder();
        self.quietly(ctx, move || Event::Projects(projects_in_home(&home)));
        self.look_for_team(ctx);
    }

    /// Where this project will go.
    pub fn home_of(&self, draft: &Draft) -> String {
        self.settings.team.clone().filter(|_| draft.shared).unwrap_or_else(|| self.projects_folder())
    }

    pub fn finish_looking_for_projects(&mut self, ctx: &Context, found: Vec<String>) {
        let news = self.projects != found;
        self.projects = found;
        self.know_projects(ctx);
        if news && (self.overview.shown || self.requests.shown) {
            self.look_at_projects(ctx);
        }
    }

    pub fn know_projects(&mut self, ctx: &Context) {
        if !self.memory_is_on() {
            return;
        }
        // Memory Alpha knows every project here, except those the user took out.
        let wanted: Vec<String> = self.projects.iter().chain(&self.team.projects).filter(|p| self.may_agents_use(p)).cloned().collect();
        if wanted.iter().rev().filter(|p| self.settings.know(p)).count() > 0 {
            self.save_settings(ctx);
            self.learn(ctx, None);
        }
    }

    /// Every project worth offering: the latest first, then those of the team, then the others in Chevron's folder.
    pub fn known_projects(&self) -> Vec<String> {
        let mut out = self.settings.recent.clone();
        for project in self.team.projects.iter().chain(&self.projects) {
            if !out.iter().any(|p| same_path(p, project)) {
                out.push(project.clone());
            }
        }
        out
    }

    /// Why this project cannot be created yet, if there is something to say about it.
    pub fn problem_with(&mut self, draft: &Draft) -> Option<String> {
        if draft.kind == Kind::Repository {
            if self.git().is_none() {
                return Some(crate::repo::MISSING.into());
            }
            if !draft.address.trim().is_empty()
                && let Err(e) = Repository::parse(&draft.address, &self.usual_host())
            {
                return Some(e);
            }
        }
        let name = draft.folder_name();
        let path = Machine::Local.join(&self.home_of(draft), &name);
        (!name.is_empty() && self.projects.iter().chain(&self.team.projects).any(|p| same_path(p, &path))).then(|| "There is a project with this name already".into())
    }

    pub fn create_project(&mut self, ctx: &Context, draft: Draft) {
        if draft.kind == Kind::Repository {
            return self.copy_repository(ctx, draft);
        }
        let home = self.home_of(&draft);
        self.job(ctx, move || Event::Started { result: create(&home, &draft), draft });
    }

    pub fn finish_project(&mut self, ctx: &Context, draft: Draft, result: Result<String, String>) {
        match result {
            Ok(path) => {
                self.look_for_projects(ctx);
                // A project starts with what it should reach.
                self.planning.next = true;
                self.planning.next_plan = self.first_wish(&draft);
                self.requests.next = draft.request;
                self.open_folder(ctx, path);
            }
            Err(e) => {
                self.fail(ctx, format!("Could not create the project: {e}"));
                // Nothing that was typed is lost.
                self.dialog = Some(Dialog::Project(draft));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    #[test]
    fn names_are_safe_on_every_system() {
        for (name, safe) in [("Plan", "Plan"), (" a/b: c? ", "a-b- c"), ("..", ""), ("Tél 日本", "Tél 日本"), (r"..\..\x", "x"), ("nul", "nul-"), ("Com1.x", "Com1.x-"), ("console", "console")] {
            assert_eq!(safe_name(name), safe);
        }
        for (name, fits) in [("a.txt", true), (".gitignore", true), ("draft-", true), ("", false), ("..", false), ("a/b", false), ("a:b", false), ("a.", false), ("nul.txt", false)] {
            assert_eq!(usable(name), fits, "{name}");
        }
    }

    #[test]
    fn a_project_gets_its_folders_and_never_replaces_anything() {
        let dir = TempDir::new();
        let home = dir.0.join("Projects").to_string_lossy().into_owned();
        let draft = Draft { name: "Rain: 2026".into(), about: "Predicts rain".into(), goal: " A first\nforecast ".into(), kind: Kind::R, ..Default::default() };
        let root = PathBuf::from(create(&home, &draft).unwrap());
        assert!(root.ends_with("Rain- 2026"));
        for (path, is_folder) in [("data/raw", true), ("data/clean", true), ("output", true), ("scripts/01-load.R", false), (".gitignore", false)] {
            assert_eq!(root.join(path).is_dir(), is_folder, "{path}");
            assert!(root.join(path).exists(), "{path}");
        }
        let readme = fs::read_to_string(root.join("README.md")).unwrap();
        assert!(readme.starts_with("# Rain: 2026\n\nPredicts rain.\n\nThe [user guide](docs/user-guide.md) shows how to use it.\n\n## How to run it\n\n1. Copy"), "{readme}");
        assert!(readme.contains("| `scripts/01-load.R` | Load the original data. |") && readme.contains("\n\n## Folders\n"), "{readme}");
        assert!(!guide::keep_list(&root.to_string_lossy()).unwrap(), "the list is right from the start");
        let guide = fs::read_to_string(root.join("docs/user-guide.md")).unwrap();
        assert!(guide.starts_with("# How to Use Rain: 2026\n\nPredicts rain.\n\n## What you need\n"), "{guide}");
        assert!(fs::read_to_string(root.join("AGENTS.md")).unwrap().contains("part of the work"));
        let first = Item::parse("R2-1", &fs::read_to_string(root.join("board/R2-1.md")).unwrap()).unwrap();
        assert_eq!((first.kind, first.title.as_str()), (board::Kind::Milestone, "A first forecast"));
        fs::write(root.join("README.md"), "mine").unwrap();
        assert_eq!(create(&home, &draft).unwrap_err(), "there is a folder with this name already");
        assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "mine");

        let empty = Draft { name: "b".into(), kind: Kind::Empty, ..Default::default() };
        let root = PathBuf::from(create(&home, &empty).unwrap());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
        assert!(fs::read_to_string(root.join("README.md")).unwrap().starts_with("# b\n\nThe [user guide]"));
        assert!(!guide::keep_list(&root.to_string_lossy()).unwrap());
        assert_eq!(projects_in_home(&home).len(), 2);
        assert!(projects_in_home(&dir.0.join("nowhere").to_string_lossy()).is_empty());
    }

    #[test]
    fn an_app_on_a_mac_is_no_place_for_projects() {
        assert!(is_in_app(Path::new("/Applications/Chevron.app/Contents/MacOS/chevron")));
        assert!(!is_in_app(Path::new("/Users/sam/tools/chevron")) && !is_in_app(Path::new("chevron")));
    }

    #[test]
    fn projects_are_never_kept_where_builds_are_cleaned_up() {
        let folder = app_folder();
        assert!(!folder.components().any(|c| c.as_os_str() == "target"), "{}", folder.display());
        assert_eq!(folder, Path::new(env!("CARGO_MANIFEST_DIR")));
    }
}
