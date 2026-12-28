//! What new projects in Rust start with. They work as they are, with an example in place of real data.
//!
//! A plain one is a library with its tests, and a program that uses it: see `assets/rust`. A scientific app has the
//! research in R, the same in Rust, and three ways to hand it out: see `assets/app`.

/// Every file of a plain project.
const PLAIN: [(&str, &str); 8] = [
    ("Cargo.toml", include_str!("../assets/rust/Cargo.toml")),
    ("Cargo.lock", include_str!("../assets/rust/Cargo.lock")),
    (".gitignore", include_str!("../assets/rust/gitignore")),
    // Both kinds need the same linker on a laptop without other tools.
    (".cargo/config.toml", include_str!("../assets/app/cargo-config.toml")),
    ("src/lib.rs", include_str!("../assets/rust/src/lib.rs")),
    ("src/main.rs", include_str!("../assets/rust/src/main.rs")),
    ("tests/example.rs", include_str!("../assets/rust/tests/example.rs")),
    ("tests/example.csv", include_str!("../assets/rust/tests/example.csv")),
];

pub const PLAIN_STEPS: &str = "\
## How to run it

In Chevron, the page **App** has a button for each of these steps. Elsewhere you need [Rust](https://rustup.rs).

1. `cargo test` runs the tests.
2. `cargo run -- path/to/table.csv` runs the program with a table. Without a path, it uses the example in `tests`.
3. `cargo build --release` builds the program for others. It is in `target/release` then, and needs nothing else.

";

pub const PLAIN_FOLDERS: &str = "\
## Folders

| File          | What belongs there                                                          |
|---------------|-----------------------------------------------------------------------------|
| `src/lib.rs`  | What the program can do. It reads no files and prints nothing, so it is easy to test. |
| `src/main.rs` | The program itself: it reads, calls the library, and prints.                |
| `tests`       | Tests that use the library as others would, with made-up examples.          |
| `Cargo.toml`  | The name of the program, and the packages that it uses.                     |

Git leaves out `data`, so original data can stay there.
";

/// What agents have to know about a project like this.
pub const PLAIN_RULES: &str = "\
## How this project is built

- `src/lib.rs` does the work. It reads no files, prints nothing and looks at no clock. `src/main.rs` does that, and hands over what it has read.
- A mistake that a user can make comes back as an `Err` with a sentence that helps. `unwrap` and `panic!` are only for tests.
- Whatever you add to the library gets a test. Examples in `tests` are made up, and never taken from real data.
- After a change, run `cargo test`. Nothing may fail, and Rust may have no warnings left.
- Before you add a package to `Cargo.toml`, say what it is for and why the standard library isn't enough.

";

/// Every file of a new project. The first one tells Chevron that the project has these parts.
const FILES: [(&str, &str); 20] = [
    ("Cargo.toml", include_str!("../assets/app/Cargo.toml")),
    ("Cargo.lock", include_str!("../assets/app/Cargo.lock")),
    (".gitignore", include_str!("../assets/app/gitignore")),
    (".cargo/config.toml", include_str!("../assets/app/cargo-config.toml")),
    ("research/estimate.R", include_str!("../assets/app/research/estimate.R")),
    ("research/example.csv", include_str!("../assets/app/research/example.csv")),
    ("core/Cargo.toml", include_str!("../assets/app/core/Cargo.toml")),
    ("core/src/lib.rs", include_str!("../assets/app/core/src/lib.rs")),
    ("core/tests/agrees_with_r.rs", include_str!("../assets/app/core/tests/agrees_with_r.rs")),
    ("core/tests/from_r.csv", include_str!("../assets/app/core/tests/from_r.csv")),
    ("shared/Cargo.toml", include_str!("../assets/app/shared/Cargo.toml")),
    ("shared/src/lib.rs", include_str!("../assets/app/shared/src/lib.rs")),
    ("shared/products/weekly-visits.toml", include_str!("../assets/app/shared/products/weekly-visits.toml")),
    ("app/Cargo.toml", include_str!("../assets/app/app/Cargo.toml")),
    ("app/src/main.rs", include_str!("../assets/app/app/src/main.rs")),
    ("app/style.css", include_str!("../assets/app/app/style.css")),
    ("app/index.html", include_str!("../assets/app/app/index.html")),
    ("app/title.txt", include_str!("../assets/app/app/title.txt")),
    ("server/Cargo.toml", include_str!("../assets/app/server/Cargo.toml")),
    ("server/src/main.rs", include_str!("../assets/app/server/src/main.rs")),
];

const BUILD: [(&str, &str); 2] = [
    ("build-app/Cargo.toml", include_str!("../assets/app/build-app/Cargo.toml")),
    ("build-app/src/main.rs", include_str!("../assets/app/build-app/src/main.rs")),
];

/// The folders, for whoever wants to know what a new project gets.
pub const FOLDERS_IN_SHORT: [(&str, &str); 5] = [
    ("research/", "What R finds"),
    ("core/", "The same in Rust, held to R"),
    ("app/", "The page, for browser and window"),
    ("server/", "Answers other programs"),
    ("shared/", "The data that it relies on"),
];

pub const STEPS: &str = "\
## How to run it

In Chevron, the page **App** has a button for each of these steps. Elsewhere you need [Rust](https://rustup.rs), and R for the research.

1. `Rscript research/estimate.R` does the research, and writes down what R finds.
2. `cargo test` checks that the core finds the same.
3. `cargo run -p build-app -- serve` builds the page for browsers, and starts the server. Open the address that it prints. Before the first time, run `rustup target add wasm32-unknown-unknown`.
4. `cargo run -p project-app --features desktop` shows the same page in a window of its own.

To hand the window to others, run `cargo run -p build-app -- desktop`, and give them the folder `desktop` together with `shared` and the data.

The first build takes some minutes, as every library is compiled once. On Linux, the window also needs the packages for WebKitGTK that [Dioxus lists](https://dioxuslabs.com/learn/0.7/getting_started/).

";

pub const FOLDERS: &str = "\
## Folders

| Folder            | What belongs there                                                             |
|-------------------|--------------------------------------------------------------------------------|
| `research`        | The method in R, and the example that it is tried with. It decides what is right. |
| `core`            | The same calculation in Rust. It only calculates, so it runs everywhere.       |
| `shared`          | A description of each table that the project relies on, and the code that reads them. |
| `app`             | The page that people see, in a browser or in a window.                         |
| `server`          | Hands out the page, and answers other programs.                                |
| `build-app`       | Puts together the folders `web` and `desktop`. Both can be made again at any time. |

## The data

The project starts with made-up numbers. To use real ones, change `shared/products/weekly-visits.toml`: say where the file is, who keeps it, and which columns it has. A CSV or Parquet file will do, also in a folder that is shared. If the file ever stops fitting its description, the app says so instead of showing a wrong number.

The server only answers programs on the same computer until `HOST` says otherwise. It has no sign-in of its own, so put it behind something that has one before others can reach it.

Tables are read with Arrow, which needs nothing else. For large tables, add Polars to `shared/Cargo.toml`. It is faster there, but it can only be built with a C compiler.
";

/// What agents have to know about a project like this.
pub const RULES: &str = "\
## How this project is built

- `research` decides what is right. `research/estimate.R` writes `core/tests/from_r.csv`, and `cargo test` fails if the core finds anything else. Never edit that file by hand, and never loosen the comparison so that a test passes.
- When the method changes, change it in R first. After R has run, change the core until `cargo test` passes.
- `core` only calculates. It reads no files, asks no server and looks at no clock, because it also runs in browsers.
- `app` only shows, and `server` only answers. Whatever both need belongs in `core`.
- Data comes in through `shared/products` and nowhere else. Describe a column there before you use it.
- `/api/weeks` answers everybody who can reach the server. It returns sums, and never anything about single people.
- After a change, run `cargo test`. If it touched `app`, also run `cargo run -p build-app -- web`.

";

/// The files for a plain project. `folder` is what its folder is called.
pub fn plain(folder: &str) -> Vec<(String, String)> {
    let mut slug = slug(folder);
    if is_taken(&slug) {
        slug += "-program";
    }
    let fill = |text: &str| text.replace("%slug%", &slug).replace("%crate%", &slug.replace('-', "_"));
    PLAIN.iter().map(|(path, text)| ((*path).to_owned(), fill(text))).collect()
}

/// Whether Rust or Windows needs a name for itself.
fn is_taken(slug: &str) -> bool {
    const TAKEN: [&str; 58] = [
        "abstract", "alloc", "as", "async", "await", "become", "box", "break", "build", "const", "continue", "core", "crate", "deps", "do", "doc", "dyn", "else", "enum",
        "examples", "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in", "incremental", "let", "loop", "macro", "match", "mod", "move", "mut", "override",
        "priv", "proc-macro", "pub", "ref", "return", "self", "static", "std", "struct", "super", "test", "trait", "true", "try", "type", "unsafe", "use", "where", "while", "yield",
    ];
    TAKEN.contains(&slug) || crate::project::is_device(slug)
}

/// The files for a scientific app with this name. `folder` is what its folder is called.
pub fn files(name: &str, folder: &str) -> Vec<(String, String)> {
    let slug = slug(folder);
    // A title with a line break would be two titles.
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let fill = |text: &str| text.replace("%slug%", &slug).replace("%name%", &name);
    FILES.iter().chain(&BUILD).map(|(path, text)| ((*path).to_owned(), fill(text))).collect()
}

/// A name for programs, which only have plain letters: “Flu Season 2026” becomes “flu-season-2026”.
pub fn slug(name: &str) -> String {
    let plain: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { ' ' }).collect();
    let mut slug: String = plain.split_whitespace().collect::<Vec<_>>().join("-").chars().take(40).collect();
    slug.truncate(slug.trim_end_matches('-').len());
    match slug.chars().next() {
        None => "project".into(),
        Some(c) if c.is_ascii_digit() => format!("project-{slug}"),
        Some(_) => slug,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_get_plain_names() {
        for (name, slug_) in [("Flu Season", "flu-season"), ("Rain- 2026", "rain-2026"), ("2026 Plan", "project-2026-plan"), ("日本", "project"), ("a_b.c", "a-b-c"), ("", "project")] {
            assert_eq!(slug(name), slug_);
        }
        assert!(slug(&"long name ".repeat(20)).len() <= 40);
    }

    #[test]
    fn a_plain_project_is_filled_in_as_well() {
        let files = plain("Clinic Totals");
        let text = |name: &str| &files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("{name} is missing")).1;
        assert!(text("Cargo.toml").contains("name = \"clinic-totals\"") && text("Cargo.lock").contains("name = \"clinic-totals\""));
        assert!(text("src/main.rs").contains("use clinic_totals::") && text("tests/example.rs").contains("use clinic_totals::"));
        assert!(files.iter().all(|(_, text)| !text.is_empty() && !text.contains("%slug%") && !text.contains("%crate%")));
        for (name, package) in [("Match", "match-program"), ("test", "test-program"), ("con-", "con-program"), ("matches", "matches")] {
            assert!(plain(name)[0].1.contains(&format!("name = \"{package}\"")), "{name}");
        }
    }

    #[test]
    fn every_file_is_there_and_filled_in() {
        let files = files("Rain: 2026\n", "Rain- 2026");
        let text = |name: &str| &files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("{name} is missing")).1;
        assert_eq!(text("app/title.txt").trim(), "Rain: 2026");
        assert!(text("server/Cargo.toml").contains("name = \"rain-2026-server\"") && text("build-app/src/main.rs").contains("\"rain-2026-app\""));
        for (name, text) in &files {
            assert!(!text.is_empty() && !text.contains("%slug%") && !text.contains("%name%"), "{name}");
        }
        // Nothing in the folder with the files was forgotten here.
        let mut folders = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/app"))];
        let mut count = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                if entry.path().is_dir() { folders.push(entry.path()) } else { count += 1 }
            }
        }
        assert_eq!(count, files.len());
        for member in ["project-core", "project-shared", "project-app", "project-server", "build-app"] {
            assert!(text("Cargo.lock").contains(&format!("name = \"{member}\"")), "{member} is not in Cargo.lock");
        }
    }
}
