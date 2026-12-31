//! Rust's own tool, Cargo: where it is, how Chevron starts it, and what its tests say.

use std::io::{BufRead, BufReader, pipe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::checks::{Brake, Fault, Outcome, Test};
use crate::machine::hidden;

/// What browsers run.
pub const BROWSER: &str = "wasm32-unknown-unknown";
/// The first build of a project compiles every library.
const PATIENCE: Duration = Duration::from_secs(30 * 60);
/// A message of a test ends after this many letters.
const LONGEST: usize = 2_000;

/// Cargo on this computer, if it is there. Nothing is started.
pub fn find() -> Option<PathBuf> {
    let name = if cfg!(windows) { "cargo.exe" } else { "cargo" };
    let home = std::env::var_os("CARGO_HOME").map_or_else(|| crate::places::home().join(".cargo"), PathBuf::from);
    let paths = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    std::iter::once(home.join("bin")).chain(paths).map(|folder| folder.join(name)).find(|p| crate::session::usable(p))
}

/// Cargo with its own folder on the search path, where it looks for the tools that belong to it.
pub fn paths(cargo: &Path) -> Option<String> {
    let all = std::env::var_os("PATH").unwrap_or_default();
    let folders = cargo.parent().map(Path::to_path_buf).into_iter().chain(std::env::split_paths(&all));
    std::env::join_paths(folders).ok()?.into_string().ok()
}

fn command(program: &Path, folder: &str) -> Command {
    let mut command = Command::new(program);
    command.current_dir(folder).stdin(Stdio::null());
    if let Some(paths) = paths(program) {
        command.env("PATH", paths);
    }
    command.env("CARGO_TERM_COLOR", "never").env("CARGO_TERM_PROGRESS_WHEN", "always").env("CARGO_TERM_PROGRESS_WIDTH", "80");
    command
}

/// Whether a project brings a compiler of its own. Then even a look at its version would run a program of the project.
fn brings_compiler(folder: &str) -> bool {
    let names = |f: &Path| ["rust-toolchain.toml", "rust-toolchain"].map(|n| f.join(n));
    Path::new(folder).ancestors().flat_map(names).filter_map(|file| std::fs::read_to_string(file).ok()).any(|text| {
        toml::from_str::<toml::Table>(&text).is_ok_and(|t| t.get("toolchain").is_some_and(|t| t.get("path").is_some()))
    })
}

/// Whether Rust can build for browsers in this project. A part of its own has to be there for that. Chevron looks at
/// this before the user has started anything.
pub fn builds_for_browsers(cargo: &Path, folder: &str) -> bool {
    if brings_compiler(folder) {
        return false;
    }
    let rustc = cargo.with_file_name(if cfg!(windows) { "rustc.exe" } else { "rustc" });
    let said = hidden(command(&rustc, folder).args(["--print", "target-libdir", "--target", BROWSER])).output();
    said.is_ok_and(|o| Path::new(String::from_utf8_lossy(&o.stdout).trim()).is_dir())
}

/// The rustup that takes care of this Rust. Some come from the system's own packages instead.
pub fn rustup(cargo: &Path) -> Option<PathBuf> {
    Some(cargo.with_file_name(if cfg!(windows) { "rustup.exe" } else { "rustup" })).filter(|p| crate::session::usable(p))
}

/// The program that knows Rust code, as a part of the Rust that this project uses. It needs the source code of Rust's
/// own library beside it, and rustup can add both.
pub fn analyzer(cargo: &Path, folder: &str) -> Option<PathBuf> {
    let rustc = cargo.with_file_name(if cfg!(windows) { "rustc.exe" } else { "rustc" });
    let said = hidden(command(&rustc, folder).args(["--print", "sysroot"])).output().ok().filter(|o| o.status.success())?;
    let home = PathBuf::from(String::from_utf8_lossy(&said.stdout).trim());
    let program = home.join("bin").join(if cfg!(windows) { "rust-analyzer.exe" } else { "rust-analyzer" });
    let source = home.join("lib/rustlib/src/rust/library").is_dir();
    (crate::session::usable(&program) && (source || rustup(cargo).is_none())).then_some(program)
}

/// Such as “1.95.0”, for the Rust that this project uses.
pub fn version(cargo: &Path, folder: &str, set: &dyn Fn(&mut Command)) -> Option<String> {
    let mut command = command(cargo, folder);
    command.arg("--version");
    set(&mut command);
    let said = hidden(&mut command).output().ok()?;
    Some(String::from_utf8_lossy(&said.stdout).split_whitespace().nth(1)?.to_owned())
}

/// Run all tests of a project.
pub fn test(cargo: &Path, folder: &str, brake: &Brake, hear: &mut dyn FnMut(&str)) -> Result<(), String> {
    run(cargo, folder, &["test", "--no-fail-fast"], &|_| {}, brake, hear)
}

/// Run Cargo to its end, and hear every line in the order in which it was said.
pub fn run(cargo: &Path, folder: &str, args: &[&str], set: &dyn Fn(&mut Command), brake: &Brake, hear: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut command = command(cargo, folder);
    command.args(args);
    set(&mut command);
    let plain = |e: std::io::Error| format!("Cargo could not be started: {e}");
    // One pipe for both, so that a test never seems to come before the file it is in.
    let (from, to) = pipe().map_err(plain)?;
    command.stdout(to.try_clone().map_err(plain)?).stderr(to);
    let child = hidden(&mut command).spawn().map_err(plain)?;
    // The command keeps the other end of the pipe open for as long as it exists.
    drop(command);
    brake.hold(child);
    let (tell, lines) = channel();
    thread::spawn(move || {
        for line in BufReader::new(from).split(b'\n').map_while(Result::ok) {
            if tell.send(line).is_err() {
                break;
            }
        }
    });
    let began = Instant::now();
    let mut over: Option<Instant> = None;
    loop {
        match lines.recv_timeout(Duration::from_millis(100)) {
            // Cargo draws its progress again and again on the same line.
            Ok(line) => String::from_utf8_lossy(&line).split('\r').map(str::trim_end).filter(|l| !l.is_empty()).for_each(&mut *hear),
            Err(RecvTimeoutError::Disconnected) => break,
            // Something that the tests have started may live on, and nobody waits for that.
            Err(RecvTimeoutError::Timeout) if over.is_some_and(|when| when.elapsed() > Duration::from_secs(1)) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if began.elapsed() > PATIENCE {
            brake.pull();
            return Err(format!("This took longer than {} minutes.", PATIENCE.as_secs() / 60));
        }
        if over.is_none() && brake.is_over() {
            over = Some(Instant::now());
        }
    }
    if let Some(code) = brake.wait().filter(|s| !s.success() && !brake.is_pulled()).map(|s| s.code().unwrap_or(-1)) {
        hear(&format!("{ENDED}{code}"));
    }
    Ok(())
}

/// Chevron's own last line, if Cargo did not end well.
const ENDED: &str = "Cargo ended with exit code ";

/// Something new in what Cargo prints.
#[derive(Clone, PartialEq, Debug)]
pub enum News {
    /// So many of all parts are built.
    Progress(usize, usize),
    Test(Test),
    /// What the failed test with this name and file says, and where.
    Says { name: String, file: String, line: Option<usize>, at: Option<String>, text: String },
    /// Code that does not compile.
    Wrong(Fault),
    /// Code that compiles, and that Rust has a hint about.
    Remark(Fault),
    /// Something else is in the way, such as a missing tool.
    Trouble(String),
    /// All of it was understood, whatever the result.
    Ended,
}

/// Follows what Cargo prints while it builds and tests.
#[derive(Default)]
pub struct Listener {
    /// The file whose tests run now, as Cargo says it.
    file: String,
    /// The test that is saying something.
    says: Option<(String, Vec<String>)>,
    /// An error that waits for its place.
    error: Option<String>,
    /// The same for a hint.
    hint: Option<String>,
    /// Something was wrong, so nobody has to ask why Cargo did not end well.
    explained: bool,
}

impl Listener {
    pub fn hear(&mut self, line: &str) -> Vec<News> {
        let out = self.take(line);
        self.explained |= self.error.is_some() || out.iter().any(|n| matches!(n, News::Wrong(_) | News::Trouble(_)) || matches!(n, News::Test(t) if t.outcome == Outcome::Failed));
        out
    }

    fn take(&mut self, line: &str) -> Vec<News> {
        let mut out = Vec::new();
        let words = line.trim_start();
        if let Some((name, said)) = &mut self.says {
            // A block ends where the next one begins, or with the list of names below all of them.
            let over = line.starts_with("---- ") && line.ends_with(" stdout ----") || line == "failures:" || line.starts_with("test result: ");
            if !over {
                said.push(line.to_owned());
                return out;
            }
            out.push(words_of(name, &self.file, said));
            self.says = None;
        }
        if let Some(rest) = line.strip_prefix("---- ").and_then(|r| r.strip_suffix(" stdout ----")) {
            self.says = Some((rest.to_owned(), Vec::new()));
        } else if let Some((done, all)) = progress(line) {
            out.push(News::Progress(done, all));
        } else if let Some(rest) = words.strip_prefix("Running ").filter(|_| line.starts_with(' ')) {
            self.file = in_words(rest);
        } else if let Some(rest) = words.strip_prefix("Doc-tests ").filter(|_| line.starts_with(' ')) {
            self.file = format!("{rest}, examples in its documentation");
        } else if let Some((name, result)) = line.strip_prefix("test ").and_then(|t| t.rsplit_once(" ... ")) {
            let outcome = match result {
                "ok" => Outcome::Passed,
                "FAILED" => Outcome::Failed,
                r if r.starts_with("ignored") => Outcome::Skipped,
                _ => return out,
            };
            let name = name.trim_end_matches(" - should panic").to_owned();
            out.push(News::Test(Test { name, file: self.file.clone(), line: None, outcome, message: String::new(), before: false }));
        } else if line.starts_with("test result: ") {
            out.push(News::Ended);
        } else if line.starts_with(ENDED) {
            if !self.explained {
                out.push(News::Trouble(format!("{line}, and did not say why.")));
            }
        } else if let Some(place) = words.strip_prefix("--> ") {
            let (file, line) = place_of(place).unwrap_or((place.to_owned(), 1));
            if let Some(text) = self.error.take() {
                out.push(News::Wrong(Fault { file, line, text }));
            } else if let Some(text) = self.hint.take() {
                out.push(News::Remark(Fault { file, line, text }));
            }
        } else if let Some(text) = line.strip_prefix("warning: ") {
            self.hint = Some(text.to_owned());
        } else if let Some(text) = line.strip_prefix("error").and_then(|r| if r.starts_with('[') { r.split_once("]: ").map(|e| e.1) } else { r.strip_prefix(": ") }) {
            // These only sum up what was said already.
            let sum = ["could not compile", "test failed, to rerun", "doctest failed, to rerun", "aborting due to"].iter().any(|s| text.starts_with(s)) || text.ends_with("target failed:") || text.ends_with("targets failed:");
            if let Some(earlier) = self.error.take() {
                out.push(News::Trouble(earlier));
            }
            if !sum {
                self.error = Some(text.to_owned());
            }
        }
        out
    }

    /// Nothing more comes.
    pub fn end(&mut self) -> Vec<News> {
        let said = self.says.take().map(|(name, said)| words_of(&name, &self.file, &said));
        said.into_iter().chain(self.error.take().map(News::Trouble)).collect()
    }
}

/// `Building [====>    ] 120/231: arrow-cast` says how many parts are done.
pub fn progress(line: &str) -> Option<(usize, usize)> {
    let (_, rest) = line.trim_start().strip_prefix("Building [")?.split_once("] ")?;
    let (done, rest) = rest.split_once('/')?;
    let all = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    Some((done.parse().ok()?, all.parse().ok()?))
}

/// `unittests src\lib.rs (target\debug\deps\project_core-1a2b.exe)` is a file of the package `project_core`.
fn in_words(said: &str) -> String {
    let (file, program) = said.rsplit_once(" (").unwrap_or((said, ""));
    let file = file.trim_start_matches("unittests ").replace('\\', "/");
    let program = program.trim_end_matches(')').replace('\\', "/");
    let package = crate::document::file_name(&program).rsplit_once('-').map_or("", |p| p.0);
    if file.starts_with("src/") && !package.is_empty() { format!("{package}, {file}") } else { file }
}

/// `core\tests\agrees_with_r.rs:18:13`, with the line counted from 1.
fn place_of(said: &str) -> Option<(String, usize)> {
    let mut parts = said.trim().trim_end_matches(':').rsplitn(3, ':');
    let (_, line, file) = (parts.next()?.parse::<usize>().ok()?, parts.next()?.parse().ok()?, parts.next()?);
    Some((file.replace('\\', "/"), line))
}

/// What a test has said, without what is the same every time.
fn words_of(name: &str, file: &str, said: &[String]) -> News {
    let (mut at, mut line, mut kept) = (None, None, Vec::new());
    for words in said {
        let place = words.strip_prefix("thread '").and_then(|r| r.split_once(" panicked at ")).and_then(|(_, place)| place_of(place));
        match place {
            Some((file, number)) if at.is_none() => (at, line) = (Some(file), Some(number)),
            _ if words.starts_with("note: run with `RUST_BACKTRACE") => {}
            _ => kept.push(words.as_str()),
        }
    }
    let text = kept.join("\n");
    let mut text = text.trim().to_owned();
    if text.len() > LONGEST {
        text.truncate(text.floor_char_boundary(LONGEST));
        text += " …";
    }
    News::Says { name: name.to_owned(), file: file.to_owned(), line, at, text }
}

/// Take in the news about tests. The words of a failed test belong to the last one with its name in this file.
pub fn collect(tests: &mut Vec<Test>, news: &News) {
    match news {
        News::Test(test) => tests.push(test.clone()),
        News::Says { name, file, line, at, text } => {
            if let Some(test) = tests.iter_mut().rev().find(|t| t.name == *name && t.file == *file) {
                test.message.clone_from(text);
                if let Some(at) = at {
                    (test.file, test.line) = (at.clone(), *line);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// What Cargo has really printed when the core and R disagreed.
    pub const FAILING: &str = r"    Building [                           ] 0/154: proc-macro2(build.rs), vers…
    Building [====>                      ] 31/154: arrow-cast
   Compiling project-core v0.1.0 (C:\Flu Watch\core)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 3.02s
     Running unittests src\lib.rs (target\debug\build\project-core\46631eceb1f3b8ea\out\project_core-46631eceb1f3b8ea.exe)

running 2 tests
test tests::a_clear_change_is_found ... ok
test tests::what_cannot_be_computed_says_why ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

     Running tests\agrees_with_r.rs (target\debug\build\project-core\46631eceb1f3b8ea\out\agrees_with_r-46631eceb1f3b8ea.exe)

running 1 test
test the_core_finds_the_same_as_r ... FAILED

failures:

---- the_core_finds_the_same_as_r stdout ----

thread 'the_core_finds_the_same_as_r' (16548) panicked at core\tests\agrees_with_r.rs:17:13:
effect at level 0.95: the core has 16.83333333333333, R has 17.5
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    the_core_finds_the_same_as_r

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

error: test failed, to rerun pass `-p project-core --test agrees_with_r`
     Running unittests src\lib.rs (target\debug\build\project-shared\1ddb3a33878ac4b5\out\project_shared-1ddb3a33878ac4b5.exe)

running 2 tests
test tests::a_table_that_fits_is_read ... ok
test tests::the_core_gets_its_weeks ... ignored, takes long

test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.03s

   Doc-tests project_core

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

error: 1 target failed:
    `-p project-core --test agrees_with_r`
";

    pub const BROKEN: &str = r#"   Compiling project-core v0.1.0 (C:\Flu Watch\core)
warning: unused variable: `x`
  --> core\src\lib.rs:3:9
error[E0308]: mismatched types
  --> core\src\lib.rs:52:26
   |
52 | pub fn broken() -> f64 { "x" }
   |                    ---   ^^^ expected `f64`, found `&str`

For more information about this error, try `rustc --explain E0308`.
error: could not compile `project-core` (lib) due to 1 previous error
warning: build failed, waiting for other jobs to finish...
error: could not compile `project-core` (lib test) due to 1 previous error
"#;

    fn heard(text: &str) -> Vec<News> {
        let mut listener = Listener::default();
        let mut out: Vec<News> = text.lines().flat_map(|l| listener.hear(l)).collect();
        out.extend(listener.end());
        out
    }

    #[test]
    fn tests_are_followed_from_what_cargo_prints() {
        let news = heard(FAILING);
        assert_eq!(news[..2], [News::Progress(0, 154), News::Progress(31, 154)]);
        let mut tests = Vec::new();
        news.iter().for_each(|n| collect(&mut tests, n));
        let brief: Vec<_> = tests.iter().map(|t| (t.name.as_str(), t.file.as_str(), t.outcome)).collect();
        assert_eq!(brief, [
            ("tests::a_clear_change_is_found", "project_core, src/lib.rs", Outcome::Passed),
            ("tests::what_cannot_be_computed_says_why", "project_core, src/lib.rs", Outcome::Passed),
            ("the_core_finds_the_same_as_r", "core/tests/agrees_with_r.rs", Outcome::Failed),
            ("tests::a_table_that_fits_is_read", "project_shared, src/lib.rs", Outcome::Passed),
            ("tests::the_core_gets_its_weeks", "project_shared, src/lib.rs", Outcome::Skipped),
        ]);
        assert_eq!((tests[2].line, tests[2].message.as_str()), (Some(17), "effect at level 0.95: the core has 16.83333333333333, R has 17.5"));
        assert!(!news.iter().any(|n| matches!(n, News::Trouble(_) | News::Wrong(_))), "the sums say nothing new: {news:?}");
    }

    #[test]
    fn code_that_does_not_compile_has_a_place() {
        let fault = |line, text: &str| Fault { file: "core/src/lib.rs".into(), line, text: text.into() };
        assert_eq!(heard(BROKEN), [News::Remark(fault(3, "unused variable: `x`")), News::Wrong(fault(52, "mismatched types"))], "a warning is no error");
        for (said, trouble) in [
            ("error: linker `link.exe` not found\n  |\n  = note: program not found\n\nerror: could not compile `x` (bin \"x\") due to 1 previous error\n", "linker `link.exe` not found"),
            ("error: no matching package named `polar` found\nlocation searched: crates.io index\n", "no matching package named `polar` found"),
        ] {
            assert_eq!(heard(said), [News::Trouble(trouble.into())]);
        }
    }

    #[test]
    fn a_bad_end_is_never_taken_for_a_good_one() {
        let end = format!("{ENDED}101\n");
        assert_eq!(heard(&end), [News::Trouble("Cargo ended with exit code 101, and did not say why.".into())]);
        for said in [FAILING, BROKEN] {
            assert_eq!(heard(&format!("{said}{end}")), heard(said), "that is explained already");
        }
        let nested = "error: current package believes it's in a workspace when it's not:\ncurrent:   C:\\a\\Cargo.toml\n";
        assert_eq!(heard(&format!("{nested}{end}")), [News::Trouble("current package believes it's in a workspace when it's not:".into())]);
    }

    #[test]
    fn odd_lines_are_understood_or_left_alone() {
        assert_eq!(progress("    Building [=>  ] 7/154: a, b"), Some((7, 154)));
        for line in ["Building [=>", "    Building [] x/3", "Building a house", ""] {
            assert_eq!(progress(line), None, "{line}");
        }
        assert_eq!(place_of(r"core\src\lib.rs:52:26"), Some(("core/src/lib.rs".into(), 52)));
        assert_eq!(place_of(r"C:\a b\x.rs:5:1:"), Some(("C:/a b/x.rs".into(), 5)));
        assert_eq!(place_of("nowhere"), None);
        assert_eq!(in_words("tests/a.rs (target/debug/deps/a-1)"), "tests/a.rs");
        // A test that says nothing useful, and one that says far too much.
        let long = format!("test a ... FAILED\n---- a stdout ----\n{}\ntest result: FAILED.\n", "é".repeat(3_000));
        assert!(matches!(&heard(&long)[1], News::Says { text, line: None, .. } if text.len() < 2_010 && text.ends_with('…')));
        assert!(matches!(&heard("test b - should panic ... FAILED\n---- b stdout ----\nnote: x")[..], [News::Test(t), News::Says { text, .. }] if t.name == "b" && text == "note: x"));
    }
}
