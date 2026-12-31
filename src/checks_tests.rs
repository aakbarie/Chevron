use super::*;
use crate::cargo;
use crate::machine::tests::TempDir;

/// A project in R and Python, with things that must not go along.
fn project() -> TempDir {
    let dir = TempDir::new();
    for (name, text) in [
        ("R/weeks.R", "week_of <- function(day) 1\n"),
        ("src/count.py", "def count(): return 1\n"),
        ("tests/testthat/test-weeks.R", "test_that('weeks', {})\n"),
        ("tests/testthat/visits.csv", "clinic\nmade up\n"),
        ("tests/test_count.py", "def test_count(): pass\n"),
        ("data/visits.csv", "name\nsomebody\n"),
        ("notes.xlsx", "not really\n"),
        ("pytest.ini", "[pytest]\n"),
        ("Flu.Rproj", "Version: 1.0\n"),
        ("renv/activate.R", "1\n"),
        ("renv/library/R-4.6/testthat/DESCRIPTION", "Package: testthat\n"),
        (".env", "KEY=1\n"),
        (".Renviron", "KEY=1\n"),
        (".git/HEAD", "ref\n"),
        ("venv/lib/x.py", "1\n"),
    ] {
        let path = dir.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

fn order(dir: &TempDir, copies: &TempDir, pieces: Vec<Piece>) -> Order {
    let programs = LANGUAGES.map(|l| (l, Some("pretend".to_owned()))).into();
    Order { root: dir.0.to_string_lossy().into_owned(), pieces, programs, rust: None, data: false, locked: false, folder: copies.0.clone() }
}

fn piece(name: &str, before: Option<&str>, after: &str) -> Piece {
    Piece { name: name.into(), before: before.map(str::to_owned), after: after.into() }
}

fn all_names(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = files(&root.to_string_lossy(), None).map(|f| f.0).collect();
    out.sort();
    out
}

#[test]
fn the_copy_has_the_changes_but_no_data_and_no_passwords() {
    let (dir, copies) = (project(), TempDir::new());
    let before = fs::read_to_string(dir.0.join("R/weeks.R")).unwrap();
    let mut order = order(&dir, &copies, vec![piece("R/weeks.R", Some(&before), "new\n"), piece("R/sub/more.R", None, "more\n")]);
    let copy = Copy::make(&order, Side::After, &Brake::default()).unwrap();
    assert_eq!(copy.left_out, ["data/visits.csv", "notes.xlsx"]);
    let mut there = all_names(&copy.at);
    there.retain(|n| n != ".here");
    let expected = ["Flu.Rproj", "R/sub/more.R", "R/weeks.R", "pytest.ini", "renv/activate.R", "src/count.py", "tests/test_count.py", "tests/testthat/test-weeks.R", "tests/testthat/visits.csv"];
    assert_eq!(there, expected);
    assert_eq!(copy.names, expected);
    assert_eq!(fs::read_to_string(copy.at.join("R/weeks.R")).unwrap(), "new\n");
    assert_eq!(fs::read_to_string(dir.0.join("R/weeks.R")).unwrap(), before, "the project stays as it is");
    copy.put(&order.pieces, Side::Before).unwrap();
    assert_eq!(fs::read_to_string(copy.at.join("R/weeks.R")).unwrap(), before);
    assert!(!copy.at.join("R/sub/more.R").exists());
    drop(copy);
    assert_eq!(fs::read_dir(&copies.0).unwrap().count(), 0, "nothing stays behind");

    order.data = true;
    let copy = Copy::make(&order, Side::After, &Brake::default()).unwrap();
    assert!(copy.left_out.is_empty() && copy.names.iter().any(|n| n == "data/visits.csv"));
    assert!(!copy.at.join(".env").exists() && !copy.at.join(".Renviron").exists(), "passwords never go along");
}

#[test]
fn copies_inside_the_project_do_not_copy_each_other() {
    let dir = project();
    let copies = TempDir(dir.0.join("cache"));
    let order = order(&dir, &copies, vec![]);
    let first = Copy::make(&order, Side::After, &Brake::default()).unwrap();
    let second = Copy::make(&order, Side::Before, &Brake::default()).unwrap();
    assert!(!second.names.is_empty() && first.names == second.names, "{:?}", second.names);
}

#[test]
fn a_package_brings_its_own_data() {
    for (name, package, goes) in [
        ("data/weeks.rda", false, Some(false)),
        ("data/weeks.rda", true, Some(true)),
        ("inst/extdata/a.csv", true, Some(true)),
        ("R/sysdata.rda", true, Some(true)),
        ("output/a.csv", true, Some(false)),
        ("test/data/a.json", false, Some(true)),
        ("attests/a.json", false, Some(false)),
        ("renv.lock", false, Some(true)),
        ("setup.cfg", false, Some(true)),
        ("id_rsa", true, None),
        ("tests/.env", true, None),
        ("delivery/RQ-20261225-101500-3fa9.json", true, None),
        ("tests/delivery/RQ-20261225-101500-3fa9.json", true, None),
    ] {
        assert_eq!(goes_along(name, package), goes, "{name} {package}");
    }
}

/// Stands for R and Python: a line in a test file is a test, and it fails if the code has the same line.
fn pretend(jobs: Arc<Mutex<Vec<Vec<String>>>>) -> Runner {
    Arc::new(move |job, _, hear| {
        jobs.lock().unwrap().push(job.lines.clone());
        let copy = job.copy.as_ref().unwrap();
        let (code, test) = match job.language {
            Language::R => ("R/weeks.R", "tests/testthat/test-weeks.R"),
            Language::Python => ("src/count.py", "tests/test_count.py"),
        };
        let code = fs::read_to_string(copy.join(code)).unwrap();
        hear(&format!("tool\t{} 1.0", job.language.name()));
        for (i, line) in fs::read_to_string(copy.join(test)).unwrap().lines().enumerate() {
            let state = if code.contains(line) { "failed" } else { "passed" };
            hear(&format!("test\t{state}\t{line}\t{test}\t{}\tnot\\nequal", i + 1));
        }
        Ok(())
    })
}

/// Everything that a run tells.
fn tell_of(order: &Order, runner: &Runner) -> (Vec<String>, Vec<Test>, Vec<(String, String)>) {
    let news = Mutex::new((Vec::new(), Vec::new(), Vec::new()));
    perform(order, runner, &Brake::default(), &|n| {
        let mut all = news.lock().unwrap();
        match n {
            News::Test(t) => all.1.push(t),
            News::Before(b) => all.2 = b,
            other => all.0.push(format!("{other:?}")),
        }
    })
    .unwrap();
    news.into_inner().unwrap()
}

#[test]
fn what_failed_before_is_told_apart() {
    let (dir, copies, jobs) = (project(), TempDir::new(), Arc::default());
    let runner = pretend(Arc::clone(&jobs));
    fs::write(dir.0.join("tests/testthat/test-weeks.R"), "old\nnew\nfine\n").unwrap();
    fs::write(dir.0.join("tests/test_count.py"), "fine\n").unwrap();
    fs::write(dir.0.join("R/weeks.R"), "old\n").unwrap();
    let (told, tests, before) = tell_of(&order(&dir, &copies, vec![piece("R/weeks.R", Some("old\n"), "old\nnew\n")]), &runner);
    let failed: Vec<&str> = tests.iter().filter(|t| t.outcome == Outcome::Failed).map(|t| t.name.as_str()).collect();
    assert_eq!((tests.len(), failed), (4, vec!["old", "new"]));
    assert_eq!(tests[1], Test { name: "new".into(), file: "tests/testthat/test-weeks.R".into(), line: Some(2), outcome: Outcome::Failed, message: "not\nequal".into(), before: false });
    assert_eq!(before, [("tests/testthat/test-weeks.R".to_owned(), "old".to_owned())]);
    assert_eq!(told, ["LeftOut([\"data/visits.csv\", \"notes.xlsx\"])", "State(Running)", "Tool(\"R 1.0\")", "Tool(\"Python 1.0\")", "State(Comparing)"]);
    assert_eq!(*jobs.lock().unwrap(), [vec!["tests", "changed\tR/weeks.R"], vec!["tests", "changed\tR/weeks.R"], vec!["tests", "only\ttests/testthat/test-weeks.R"]]);
    assert_eq!(fs::read_dir(&copies.0).unwrap().count(), 0);
}

/// What ran in a copy may have put a link in the place of a file. The old text must not go through it.
#[cfg(unix)]
#[test]
fn nothing_is_written_through_what_tests_leave_behind() {
    let (dir, copies, elsewhere) = (project(), TempDir::new(), TempDir::new());
    let (target, pretend) = (elsewhere.0.join("settings"), pretend(Arc::default()));
    fs::write(&target, "mine").unwrap();
    let link = target.clone();
    let runner: Runner = Arc::new(move |job, brake, hear| {
        pretend(job, brake, hear)?;
        if job.language == Language::R {
            return Ok(());
        }
        let code = job.copy.as_ref().unwrap().join("src/count.py");
        fs::remove_file(&code).unwrap();
        std::os::unix::fs::symlink(&link, code).unwrap();
        Ok(())
    });
    let order = order(&dir, &copies, vec![piece("src/count.py", Some("def count(): return 1\n"), "def test_count(): pass\n")]);
    let (_, tests, _) = tell_of(&order, &runner);
    assert!(tests.iter().any(|t| t.outcome == Outcome::Failed), "it was compared with the old text: {tests:?}");
    assert_eq!(fs::read_to_string(target).unwrap(), "mine");
}

#[test]
fn a_new_test_cannot_have_failed_before() {
    let (dir, copies, jobs) = (project(), TempDir::new(), Arc::default());
    fs::remove_file(dir.0.join("tests/test_count.py")).unwrap();
    fs::remove_file(dir.0.join("tests/testthat/test-weeks.R")).unwrap();
    let (told, ..) = tell_of(&order(&dir, &copies, vec![]), &pretend(Arc::clone(&jobs)));
    assert_eq!(told, ["Nothing"]);
    let pieces = vec![piece("tests/test_count.py", None, "return\n"), piece("R/weeks.R", Some("1\n"), "2\n")];
    let (_, tests, before) = tell_of(&order(&dir, &copies, pieces.clone()), &pretend(Arc::clone(&jobs)));
    assert_eq!((tests[0].outcome, before.len(), jobs.lock().unwrap().len()), (Outcome::Failed, 0, 1));
    let mut order = order(&dir, &copies, pieces);
    order.programs = vec![(Language::R, Some("R".into())), (Language::Python, None)];
    assert_eq!(tell_of(&order, &pretend(jobs)).0, ["Needs(Python)"]);
}

#[test]
fn the_sentence_says_what_matters() {
    let test = |outcome, before| Test { name: "a".into(), file: "t.R".into(), line: None, outcome, message: String::new(), before };
    let (good, bad, old, skip) = (test(Outcome::Passed, false), test(Outcome::Failed, false), test(Outcome::Failed, true), test(Outcome::Skipped, false));
    let say = |state: State, all: &[&Test]| {
        let mut tests = Tests {
            id: 1, about: vec![], state, tools: vec![], all: all.iter().map(|t| (*t).clone()).collect(), remarks: vec![], left_out: vec![], lacks: vec![], broken: vec![], broken_before: false, locked: false, compiles: false, built: None, began: Instant::now(), took: Duration::ZERO, brake: Arc::default(),
        };
        if all.is_empty() {
            tests.lacks = vec!["pytest".into()];
        }
        tests.verdict()
    };
    for (all, text, tone) in [
        (&[&good, &good, &skip][..], "All 2 tests pass with this change.", Tone::Good),
        (&[&good], "The only test passes with this change.", Tone::Good),
        (&[&good, &bad], "1 of 2 tests fails with this change.", Tone::Bad),
        (&[&bad, &bad, &good], "2 of 3 tests fail with this change.", Tone::Bad),
        (&[&bad, &old, &good], "1 of 3 tests fails because of this change, and 1 failed before.", Tone::Bad),
        (&[&old, &good], "Nothing new fails. 1 of 2 tests failed before, too.", Tone::Good),
        (&[&skip], "Every test was skipped.", Tone::Plain),
        (&[], "The tests need pytest, which is not installed.", Tone::Bad),
    ] {
        assert_eq!(say(State::Done, all), (text.to_owned(), tone));
    }
    assert_eq!(say(State::Running, &[&good, &bad]).0, "2 tests so far, 1 of them failed");
    assert_eq!(say(State::Stopped, &[&good, &bad]).1, Tone::Plain);
}

#[test]
fn code_in_reports_is_read_as_well() {
    let report = "# Title\n\n```{r}\nx <- 1\n```\n\n```{python}\n%matplotlib inline\ny = 1\n```\n\n```{r, eval=FALSE}\nx <-\n```\n";
    let code = code_of("a/b.qmd", report);
    assert_eq!(code.len(), 2);
    assert_eq!((code[0].0, code[0].1.lines().nth(3)), (Language::R, Some("x <- 1")), "lines keep their numbers");
    assert_eq!((code[1].0, code[1].1.lines().nth(8)), (Language::Python, Some("y = 1")));
    assert!(!code[1].1.contains('%'));
    assert_eq!(code_of("x.py", "1\n"), [(Language::Python, "1\n".to_owned())]);
    assert!(code_of("x.ipynb", "{}").is_empty() && code_of("README.md", "Text\n").is_empty() && code_of("Makefile", "all:\n").is_empty());
}

#[test]
fn code_of_an_agent_gets_no_keys() {
    for name in ["GITHUB_PAT", "GH_TOKEN", "CONNECT_API_KEY", "db_password", "AWS_SECRET_ACCESS_KEY"] {
        assert!(is_key(name), "{name}");
    }
    for name in ["PATH", "R_LIBS_USER", "PATHEXT", "KEYBOARD", "HOME"] {
        assert!(!is_key(name), "{name}");
    }
}

/// A workspace in Rust, with the core that `cargo::tests` has the output of.
fn rust_project() -> TempDir {
    let dir = TempDir::new();
    write(&dir, &[
        ("Cargo.toml", "[workspace]\nmembers = [\"core\"]\nresolver = \"3\"\n\n[workspace.package]\nedition = \"2024\"\n"),
        ("core/Cargo.toml", "[package]\nname = \"project-core\"\nversion = \"0.1.0\"\nedition.workspace = true\n"),
        ("core/src/lib.rs", "//! One.\npub fn one() -> f64 { 1.0 }\n"),
        ("core/tests/agrees_with_r.rs", "#[test]\nfn the_core_finds_the_same_as_r() { assert_eq!(project_core::one(), 1.0); }\n"),
        (".cargo/config.toml", "[build]\n"),
        ("target/debug/old.txt", "built\n"),
    ]);
    dir
}

type Jobs = Arc<Mutex<Vec<(Vec<String>, bool)>>>;

/// Stands for Cargo: says something of its own for each text of the core.
fn pretend_rust(said: &'static [(&'static str, &'static str)], jobs: &Jobs) -> rust::Hands {
    let jobs = Arc::clone(jobs);
    rust::Hands {
        read: Arc::new(|_, _| Vec::new()),
        run: Arc::new(move |job, _, hear| {
            jobs.lock().unwrap().push((job.args.clone(), job.offline));
            assert!(job.built.ends_with("target/checks") && !job.built.starts_with(&job.copy));
            let core = fs::read_to_string(job.copy.join("core/src/lib.rs")).unwrap();
            hear("cargo 1.95.0");
            said.iter().find(|s| core.contains(s.0)).map_or("", |s| s.1).lines().for_each(hear);
            Ok(())
        }),
    }
}

/// The core changes from one text to another. What the run tells, its failed tests, and those that failed before.
fn core_becomes(before: &str, after: &str, more: Vec<Piece>, said: &'static [(&'static str, &'static str)]) -> (Vec<String>, Vec<Test>, Vec<(String, String)>, Jobs) {
    let (dir, copies, jobs) = (rust_project(), TempDir::new(), Jobs::default());
    write(&dir, &[("core/src/lib.rs", before)]);
    let mut order = order(&dir, &copies, [vec![piece("core/src/lib.rs", Some(before), after)], more].concat());
    order.rust = Some(pretend_rust(said, &jobs));
    let (told, mut tests, earlier) = tell_of(&order, &pretend(Arc::default()));
    tests.retain(|t| t.outcome == Outcome::Failed);
    assert_eq!(fs::read_dir(&copies.0).unwrap().count(), 0);
    (told, tests, earlier, jobs)
}

const SAID: &[(&str, &str)] = &[("wrong", cargo::tests::FAILING), ("odd", cargo::tests::BROKEN), ("lacking", "error: no matching package named `polar` found\n")];

#[test]
fn rust_tests_that_fail_have_a_place_and_a_past() {
    let (told, tests, before, jobs) = core_becomes("fine", "wrong", vec![], SAID);
    let failed: Vec<_> = tests.iter().map(|t| (t.name.as_str(), t.place())).collect();
    assert_eq!(failed, [("the_core_finds_the_same_as_r", "core/tests/agrees_with_r.rs:17".to_owned())]);
    assert!(tests[0].message.starts_with("effect at level 0.95") && before.is_empty());
    assert!(told.contains(&"Tool(\"Cargo 1.95.0\")".into()) && told.contains(&"Progress(31, 154)".into()) && told.contains(&"Compiles".into()), "{told:?}");
    let words = |all: &[&str]| all.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    assert_eq!(*jobs.lock().unwrap(), [(words(&["test", "--no-fail-fast"]), false), (words(&["test", "--no-fail-fast", "--", "--exact", "the_core_finds_the_same_as_r"]), false)]);
    let (_, _, before, _) = core_becomes("wrong", "wrong as well", vec![], SAID);
    assert_eq!(before, [("core/tests/agrees_with_r.rs".to_owned(), "the_core_finds_the_same_as_r".to_owned())]);
}

#[test]
fn packages_come_before_the_door_is_shut() {
    let run = |more: Vec<Piece>| {
        let (dir, copies, jobs) = (rust_project(), TempDir::new(), Jobs::default());
        write(&dir, &[("core/src/lib.rs", "fine")]);
        let mut order = order(&dir, &copies, [vec![piece("core/src/lib.rs", Some("fine"), "wrong")], more].concat());
        let (hands, rooms) = (pretend_rust(SAID, &jobs), Arc::new(Mutex::new(Vec::new())));
        let (inner, seen) = (hands.run.clone(), Arc::clone(&rooms));
        let run = Arc::new(move |job: &rust::Job, brake: &Brake, hear: &mut dyn FnMut(&str)| {
            seen.lock().unwrap().push(job.room.is_some());
            inner(job, brake, hear)
        });
        (order.rust, order.locked) = (Some(rust::Hands { run, ..hands }), true);
        tell_of(&order, &pretend(Arc::default()));
        let steps: Vec<(String, bool)> = jobs.lock().unwrap().iter().map(|j| (j.0[0].clone(), j.1)).collect();
        (steps, rooms.lock().unwrap().clone())
    };
    let step = |what: &str, offline| (what.to_owned(), offline);
    assert_eq!(run(vec![]), (vec![step("fetch", false), step("test", true), step("test", true)], vec![false, true, true]));
    // Nothing that an agent has chosen is fetched, and no Rust either.
    for name in ["core/Cargo.toml", "rust-toolchain.toml"] {
        let old = (name == "core/Cargo.toml").then_some("[package]\nname = \"project-core\"\nversion = \"0.1.0\"\nedition.workspace = true\n");
        assert_eq!(run(vec![piece(name, old, "[package]\n")]), (vec![step("test", true), step("test", true)], vec![true, true]), "{name}");
    }
}

#[test]
fn rust_code_that_does_not_compile_is_told_apart_as_well() {
    let broken = |told: &[String]| told.iter().filter(|t| t.starts_with("Broken")).cloned().collect::<Vec<_>>();
    let (told, tests, _, jobs) = core_becomes("fine", "odd", vec![], SAID);
    assert_eq!(broken(&told), ["Broken(Fault { file: \"core/src/lib.rs\", line: 52, text: \"mismatched types\" })"]);
    assert!(tests.is_empty() && !told.contains(&"Compiles".into()));
    assert_eq!(jobs.lock().unwrap()[1].0, ["test", "--no-run"]);
    let (told, ..) = core_becomes("odd", "odd as well", vec![], SAID);
    assert_eq!(broken(&told).last().map(String::as_str), Some("BrokenBefore"));
}

#[test]
fn packages_that_an_agent_chose_are_not_fetched() {
    let (dir, copies, jobs) = (rust_project(), TempDir::new(), Jobs::default());
    for (name, offline) in [("core/Cargo.toml", true), ("Cargo.lock", true), (".cargo/config.toml", true), ("core/src/lib.rs", false)] {
        let mut order = order(&dir, &copies, vec![piece(name, Some(""), "lacking"), piece("core/src/lib.rs", Some(""), "lacking")]);
        order.rust = Some(pretend_rust(SAID, &jobs));
        let trouble = perform(&order, &pretend(Arc::default()), &Brake::default(), &|_| {}).unwrap_err();
        assert!(trouble.starts_with("no matching package named `polar` found"));
        assert_eq!((jobs.lock().unwrap().pop().unwrap().1, trouble.contains("does not fetch")), (offline, offline), "{name}");
    }
}

#[test]
fn the_copy_of_a_rust_project_is_new_for_cargo() {
    let (dir, copies) = (rust_project(), TempDir::new());
    let long_ago = SystemTime::now() - Duration::from_secs(7 * 24 * 3600);
    fs::File::options().append(true).open(dir.0.join("core/src/lib.rs")).unwrap().set_modified(long_ago).unwrap();
    let copy = Copy::make(&order(&dir, &copies, vec![]), Side::After, &Brake::default()).unwrap();
    assert_eq!(copy.names, [".cargo/config.toml", "Cargo.toml", "core/Cargo.toml", "core/src/lib.rs", "core/tests/agrees_with_r.rs"]);
    let changed = copy.at.join("core/src/lib.rs").metadata().unwrap().modified().unwrap();
    assert!(changed.elapsed().unwrap() < Duration::from_secs(60), "or it would test what it has built for other changes");
}

#[test]
fn a_file_is_read_in_the_edition_of_its_package() {
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\", \"c\"]\n[workspace.package]\nedition = \"2021\"\n"),
        ("a/Cargo.toml", "[package]\nname = \"a\"\nedition.workspace = true\n"),
        ("b/Cargo.toml", "[package]\nname = \"b\"\nedition = \"2018\"\n"),
        ("c/Cargo.toml", "[package]\nname = \"c\"\n"),
        ("d/Cargo.toml", "[package]\nname = \"d\"\nedition.workspace = true\n[workspace.package]\nedition = \"2024\"\n"),
    ];
    let text_of = |name: &str| files.iter().find(|f| f.0 == name).map(|f| f.1.to_owned());
    for (name, edition) in [("a/src/deep/x.rs", Some("2021")), ("b/build.rs", Some("2018")), ("c/src/lib.rs", Some("2015")), ("d/src/lib.rs", Some("2024")), ("loose.rs", None)] {
        assert_eq!(rust::edition(name, &text_of).as_deref(), edition, "{name}");
    }
    assert!(rust::is_test("core/tests/a.rs") && !rust::is_test("core/src/tests.rs") && !rust::is_test("tests/a.R"));
}

#[test]
fn what_runs_in_a_build_is_found() {
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"d\", \"e\"]\n"),
        ("a/Cargo.toml", "[package]\nname = \"a\"\n"),
        ("b/Cargo.toml", "[package]\nname = \"b\"\nbuild = \"./steps/main.rs\"\n"),
        ("c/Cargo.toml", "[package]\nname = \"c\"\n[lib]\nproc-macro = true\n"),
        ("d/Cargo.toml", "[package]\nname = \"d\"\nbuild = false\n"),
        ("e/Cargo.toml", "[package]\nname = \"e\"\nbuild = \"src/made.rs\"\n"),
        ("f/Cargo.toml", "[package]\nname = \"f\"\nbuild = \"tools/prepare\"\n"),
    ];
    let text_of = |name: &str| files.iter().find(|f| f.0 == name).map(|f| f.1.to_owned());
    for name in ["Cargo.toml", "a/Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml", "a/.cargo/config.toml", "a/build.rs", "b/steps/main.rs", "b/steps/more/files.rs", "c/src/lib.rs", "c/src/deep/names.rs", "e/src/made.rs", "f/tools/prepare", "f/tools/more.rs", "elsewhere/build.rs"] {
        assert!(rust::runs_in_build(name, &text_of), "{name}");
    }
    for name in ["a/src/lib.rs", "a/src/build.rs", "a/README.md", "b/build.rs", "b/stepsister.rs", "c/tests/all.rs", "d/build.rs", "e/src/lib.rs", "f/tools/notes.md", "c/src/names.csv", "plot.R", "loose.rs"] {
        assert!(!rust::runs_in_build(name, &text_of), "{name}");
    }
}

// ---- With the real programs. These need `target/checks`, see the README.

#[test]
#[ignore = "starts the installed Rust"]
fn rust_reads_code_without_running_it() {
    let read = |edition: &str, text: &str| (rust::Hands::real().read)(edition, text).into_iter().map(|f| (f.line, f.text)).collect::<Vec<_>>();
    for (edition, text) in [
        ("2024", "mod missing;\nuse gone::Thing;\nfn main() { if let Some(x) = Some(1) && x > 0 { println!(\"{x}\") } }\n"),
        ("2021", "pub fn gen() {}\n"),
        ("2024", "#![no_such_thing]\nmacro_rules! m { () => { } }\nm!(anything );\n"),
        ("2024", ""),
    ] {
        assert_eq!(read(edition, text), [], "{text}");
    }
    let wrong = read("2024", "fn a() {}\n\nfn b( {\n");
    assert!(!wrong.is_empty() && wrong[0].0 == 3, "{wrong:?}");
    let long = format!("{}fn b() {{ let x = ; }}\n", "/// Words that go on for a while, to fill what lies between the two programs.\npub fn a() {}\n".repeat(20_000));
    assert_eq!(read("2024", &long).first().map(|f| f.0), Some(40_001));
}

/// Builds in `target/rust-check`, which is inside this project.
#[test]
#[ignore = "builds and runs a small project with the installed Rust"]
fn tests_with_cargo() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/rust-check");
    let project = base.join("small-project");
    _ = fs::create_dir_all(&project);
    let dir = TempDir(project.clone());
    let one = "pub fn one() -> f64 { 1.0 }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn it_is_small() { assert!(super::one() < 5.0); }\n    #[test]\n    fn it_was_wrong_before() { assert!(super::one() < 0.0, \"far too large\"); }\n}\n";
    write(&dir, &[
        ("Cargo.toml", "[workspace]\nmembers = [\"core\"]\nresolver = \"3\"\n\n[workspace.package]\nedition = \"2024\"\n"),
        ("core/Cargo.toml", "[package]\nname = \"small-core\"\nversion = \"0.1.0\"\nedition.workspace = true\n"),
        ("core/src/lib.rs", one),
        ("core/tests/agrees.rs", "#[test]\nfn it_is_one() { assert_eq!(small_core::one(), 1.0, \"it should be one\"); }\n"),
    ]);
    let linker = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/app/cargo-config.toml")).unwrap();
    write(&dir, &[(".cargo/config.toml", &linker)]);
    let copies = TempDir::new();
    let with = |after: &str, locked: bool| {
        let mut order = order(&dir, &copies, vec![piece("core/src/lib.rs", Some(one), after)]);
        (order.rust, order.locked) = (Some(rust::Hands::real()), locked);
        tell_of(&order, &pretend(Arc::default()))
    };
    // One after the other, so that each would find what the last one has built.
    for locked in [false, locked::CAN, locked::CAN] {
        let (told, tests, before) = with(&one.replace("1.0 }", "2.0 }\nfn unused() {}"), locked);
        let failed: Vec<String> = tests.iter().filter(|t| t.outcome == Outcome::Failed).map(|t| format!("{} {}", t.name, t.place())).collect();
        assert_eq!(failed, ["tests::it_was_wrong_before core/src/lib.rs:9", "it_is_one core/tests/agrees.rs:2"], "{told:?}");
        assert_eq!(before, [("core/src/lib.rs".to_owned(), "tests::it_was_wrong_before".to_owned())]);
        assert!(told.iter().any(|t| t.contains("Remark") && t.contains("`unused` is never used")) && told.iter().any(|t| t.starts_with("Tool(\"Cargo 1.")), "{told:?}");
        let (_, tests, _) = with(&format!("{one}\n"), locked);
        assert_eq!(tests.iter().filter(|t| t.outcome == Outcome::Passed).count(), 2, "nothing is left of the last change");
        let (told, tests, _) = with(&one.replace("1.0 }", "\"one\" }"), locked);
        assert!(tests.is_empty() && told.iter().any(|t| t.contains("Broken(Fault { file: \"core/src/lib.rs\", line: 1, text: \"mismatched types\"")), "{told:?}");
    }
    assert_eq!(fs::read_dir(&copies.0).unwrap().count(), 0);
    std::mem::forget(dir);
}

fn installed(language: Language) -> String {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/checks");
    match language {
        Language::Python => here.join(if cfg!(windows) { "python/Scripts/python.exe" } else { "python/bin/python" }).to_string_lossy().into_owned(),
        Language::R => crate::session::find(Language::R, "").first().expect("R is installed").clone(),
    }
}

fn write(dir: &TempDir, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = dir.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

/// R wants no space in the name of the folder for what it keeps for a while.
fn without_space() -> TempDir {
    let dir = TempDir(std::env::temp_dir().join(crate::ssh::random_hex()));
    fs::create_dir(&dir.0).unwrap();
    dir
}

fn with(language: Language, program: String, files: &[(&str, &str)], pieces: Vec<Piece>) -> (Vec<String>, Vec<Test>, Vec<(String, String)>) {
    let (dir, copies, scripts) = (TempDir::new(), without_space(), TempDir::new());
    write(&dir, files);
    let mut order = order(&dir, &copies, pieces);
    order.programs = vec![(language, Some(program))];
    let out = tell_of(&order, &runner(scripts.0.clone()));
    if locked::CAN {
        // Being kept in changes nothing for tests that need nothing else.
        order.locked = true;
        assert_eq!(tell_of(&order, &runner(scripts.0.clone())), out);
    }
    assert_eq!(fs::read_dir(&copies.0).unwrap().count(), 0, "the copy is gone");
    out
}

fn reads(language: Language, program: String, files: &[(&str, &str)]) -> Vec<String> {
    let scripts = TempDir::new();
    let lines = std::iter::once("syntax".to_owned()).chain(files.iter().map(|(name, text)| format!("{name}\t{}", escape(text).replace('\t', "\\t")))).collect();
    let mut out = Vec::new();
    let job = Job { language, program, copy: None, project: String::new(), lines, room: None };
    runner(scripts.0.clone())(&job, &Brake::default(), &mut |line| out.push(line.to_owned())).unwrap();
    assert_eq!(out.pop().as_deref(), Some("done"));
    out
}

const COUNT: &str = "def count(days):\n    return len(days)\n";
const TESTS: &str = "import unittest\nimport pytest\nfrom count import count\n\ndef test_none():\n    print('loud', end='')\n    assert count([]) == 0\n\ndef test_two():\n    assert count([1, 2]) == 2, 'two\\tdays'\n\n@pytest.mark.skip\ndef test_later():\n    assert False\n\nclass Old(unittest.TestCase):\n    def test_wrong(self):\n        self.assertEqual(count([1]), 5)\n";

#[test]
#[ignore = "starts the Python in target/checks"]
fn tests_with_pytest() {
    let python = installed(Language::Python);
    let files = [("src/count.py", COUNT), ("tests/test_count.py", TESTS), ("ruff.toml", "lint.select = ['F']\n")];
    let (told, tests, before) = with(Language::Python, python.clone(), &files, vec![piece("src/count.py", Some(COUNT), "import os\ndef count(days):\n    return 0\n")]);
    let brief: Vec<_> = tests.iter().map(|t| (t.name.as_str(), t.outcome, t.line)).collect();
    assert_eq!(brief, [("test_none", Outcome::Passed, Some(5)), ("test_two", Outcome::Failed, Some(10)), ("test_later", Outcome::Skipped, Some(12)), ("Old › test_wrong", Outcome::Failed, Some(18))]);
    assert!(tests[1].message.contains("two\tdays"), "{:?}", tests[1]);
    assert_eq!(before, [("tests/test_count.py".to_owned(), "Old › test_wrong".to_owned())]);
    assert!(told.iter().any(|t| t.starts_with("Tool(\"pytest ")), "{told:?}");
    assert!(told.iter().any(|t| t.starts_with("Remark(Fault { file: \"src/count.py\", line: 1, text: \"`os` imported")), "{told:?}");
    let wrong = reads(Language::Python, python, &[("good.py", "async def f():\n\tawait g()\n"), ("bad.py", "x = 1\nif x\n    y\n")]);
    assert_eq!(wrong, ["wrong\tbad.py\t2\texpected ':'"]);
}

#[test]
#[ignore = "starts the installed Python"]
fn tests_without_pytest() {
    let python = crate::session::find(Language::Python, "").first().expect("Python is installed").clone();
    let files = [
        ("count.py", COUNT),
        ("tests/test_old.py", "import unittest\nfrom count import count\n\nclass Old(unittest.TestCase):\n    def test_right(self):\n        self.assertEqual(count([1]), 1)\n\n    def test_wrong(self):\n        x = 1\n        self.assertEqual(count([1]), 5)\n"),
        ("tests/test_new.py", "def test_new():\n    pass\n"),
        ("tests/test_gone.py", "import nothing_like_this\n"),
    ];
    let (told, tests, before) = with(Language::Python, python, &files, vec![]);
    let brief: Vec<_> = tests.iter().map(|t| (t.name.as_str(), t.outcome, t.line)).collect();
    assert_eq!(brief, [("This file could not be read", Outcome::Failed, None), ("Old › test_right", Outcome::Passed, None), ("Old › test_wrong", Outcome::Failed, Some(10))]);
    assert_eq!(before.len(), 2);
    assert!(told.iter().any(|t| t == "Lacks(\"pytest\")"), "{told:?}");
}

/// A test in R or Python that needs what only the user has.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "starts the installed R and Python"]
fn tests_that_are_kept_in_reach_nothing_else() {
    let (dir, copies, scripts, elsewhere) = (TempDir::new(), without_space(), TempDir::new(), TempDir::new());
    let (port, new) = (std::net::TcpListener::bind("127.0.0.1:0").unwrap(), elsewhere.0.join("new.txt"));
    let (at, project) = (port.local_addr().unwrap().port(), dir.0.display());
    write(&dir, &[
        ("data/visits.csv", "made up\n"),
        ("tests/test_all.py", &format!(
            "import os, socket, unittest\nclass T(unittest.TestCase):\n    def test_home(self): os.listdir(os.path.expanduser('~'))\n    def test_data(self): open('{project}/data/visits.csv').read()\n    def test_net(self): socket.create_connection(('127.0.0.1', {at}), 5).close()\n    def test_new(self): open('{}', 'w').close()\n    def test_plain(self): open('here.txt', 'w').close()\n", new.display())),
        ("tests/testthat/test-all.R", &format!(
            "test_that('data', expect_equal(readLines('{project}/data/visits.csv'), 'made up'))\ntest_that('net', close(socketConnection('127.0.0.1', {at}, open = 'r+', timeout = 5)))\ntest_that('new', file.create('{}') |> expect_true())\ntest_that('plain', {{ writeLines('a', f <- tempfile()); expect_equal(readLines(f), 'a') }})\n", new.display())),
    ]);
    let mut order = order(&dir, &copies, vec![]);
    order.programs = LANGUAGES.map(|l| (l, crate::session::find(l, "").first().cloned())).into();
    order.locked = true;
    let (told, mut tests, _) = tell_of(&order, &runner(scripts.0.clone()));
    tests.sort_by(|a, b| a.name.cmp(&b.name));
    let passed: Vec<&str> = tests.iter().filter(|t| t.outcome == Outcome::Passed).map(|t| t.name.as_str()).collect();
    assert_eq!((passed, tests.len()), (vec!["T › test_plain", "plain"], 9), "{told:?} {tests:?}");
    assert!(!new.exists());
}

/// The environment of Python is in the project, and the library of R only points to a place for all projects.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "starts the installed R and Python"]
fn packages_that_belong_to_a_project_are_found_from_inside() {
    let (dir, copies, scripts, shared) = (TempDir::new(), without_space(), TempDir::new(), TempDir::new());
    let done = |command: &mut Command| {
        let out = command.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let [r, python] = LANGUAGES.map(|l| crate::session::find(l, "").first().expect("it is installed").clone());
    done(Command::new(&python).args(["-m", "venv", "--without-pip"]).arg(dir.0.join(".venv")));
    let mut inside = fs::read_dir(dir.0.join(".venv/lib")).unwrap().flatten();
    fs::write(inside.next().unwrap().path().join("site-packages/made_up.py"), "two = 2\n").unwrap();
    let said = done(Command::new(&r).args(["--no-echo", "--vanilla", "-e", "cat(find.package('R6'), R.version$platform, paste(R.version$major, sub('[.].*', '', R.version$minor), sep = '.'), sep = '\\n')"]));
    let [package, platform, version] = said.lines().collect::<Vec<_>>()[..] else { panic!("{said}") };
    done(Command::new("/bin/cp").arg("-R").args([Path::new(package), &shared.0.join("R6")]));
    let library = dir.0.join(format!("renv/library/macos/R-{version}/{platform}"));
    fs::create_dir_all(&library).unwrap();
    std::os::unix::fs::symlink(shared.0.join("R6"), library.join("R6")).unwrap();
    write(&dir, &[
        ("tests/test_all.py", "import unittest, made_up\nclass T(unittest.TestCase):\n    def test_two(self): self.assertEqual(made_up.two, 2)\n"),
        ("tests/testthat/test-all.R", "test_that('linked', { expect_match(find.package('R6'), 'chevron test'); expect_true(is.function(R6::R6Class)) })\n"),
    ]);
    let mut order = order(&dir, &copies, vec![]);
    order.programs = vec![(Language::R, Some(r)), (Language::Python, Some(dir.0.join(".venv/bin/python").to_string_lossy().into_owned()))];
    order.locked = true;
    let (told, tests, _) = tell_of(&order, &runner(scripts.0.clone()));
    let brief: Vec<_> = tests.iter().map(|t| (t.name.as_str(), t.outcome)).collect();
    assert_eq!(brief, [("linked", Outcome::Passed), ("T › test_two", Outcome::Passed)], "{told:?} {tests:?}");
}

const WEEKS: &str = "week_of <- function(day) as.integer(format(as.Date(day), \"%V\"))\n";
const WEEK_TESTS: &str = "source(\"../../R/weeks.R\")\ncat(\"loud\")\ntest_that(\"weeks start on Monday\", {\n  expect_equal(week_of(\"2026-01-05\"), 2L)\n  expect_equal(week_of(\"2026-01-04\"), 1L)\n})\ntest_that(\"later\", skip(\"not now\"))\ndescribe(\"old\", {\n  it(\"fails\", {\n    out <- capture.output(expect_equal(1, 2))\n  })\n})\n";

fn with_libraries<T>(work: impl FnOnce() -> T) -> T {
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/checks/r");
    // SAFETY: these tests run alone, each in a process of its own.
    unsafe { std::env::set_var("R_LIBS_USER", library) };
    work()
}

#[test]
#[ignore = "starts the installed R with target/checks/r"]
fn tests_with_testthat() {
    let r = installed(Language::R);
    let files = [("R/weeks.R", WEEKS), ("tests/testthat/test-weeks.R", WEEK_TESTS), ("tests/testthat/test-other (1).R", "test_that(\"other\", expect_true(TRUE))\n"), (".lintr", "linters: linters_with_defaults(defaults = list(), assignment_linter())\n")];
    let after = "week_of = function(day) 2L\n";
    let (told, tests, before) = with_libraries(|| with(Language::R, r.clone(), &files, vec![piece("R/weeks.R", Some(WEEKS), after)]));
    let brief: Vec<_> = tests.iter().map(|t| (t.name.as_str(), t.outcome, t.line)).collect();
    assert_eq!(
        brief,
        [("other", Outcome::Passed, Some(1)), ("weeks start on Monday", Outcome::Failed, Some(5)), ("later", Outcome::Skipped, Some(7)), ("old / fails", Outcome::Failed, Some(10))]
    );
    assert!(tests[1].message.contains("week_of(\"2026-01-04\")"), "{:?}", tests[1]);
    assert_eq!(before, [("tests/testthat/test-weeks.R".to_owned(), "old / fails".to_owned())]);
    assert!(told.iter().any(|t| t.starts_with("Tool(\"testthat ")), "{told:?}");
    assert!(told.iter().any(|t| t.starts_with("Remark(Fault { file: \"R/weeks.R\", line: 1")), "{told:?}");
    let wrong = reads(Language::R, r, &[("good.R", "f <- function(x) {\n\tx |> g()\n}\n"), ("bad.R", "x <- 1\ny <- (2\nz <- 3\n"), ("é.R", "\"\\\"\n")]);
    assert_eq!(wrong[0], "wrong\tbad.R\t3\tunexpected symbol");
    assert!(wrong.len() == 2 && wrong[1].starts_with("wrong\té.R\t"), "{wrong:?}");
}

#[test]
#[ignore = "starts the installed R with target/checks/r"]
fn a_package_is_tested_from_its_source() {
    let r = installed(Language::R);
    let files = [
        ("DESCRIPTION", "Package: weeks\nTitle: Weeks\nVersion: 0.1.0\nConfig/testthat/edition: 3\nConfig/testthat/parallel: true\n"),
        ("NAMESPACE", "export(week_of)\n"),
        ("R/weeks.R", WEEKS),
        ("tests/testthat/test-weeks.R", "test_that(\"inside\", expect_equal(hidden(), 2))\ntest_that(\"weeks\", expect_equal(week_of(\"2026-01-05\"), 2L))\nstop(\"over here\")\n"),
    ];
    let (told, tests, _) = with_libraries(|| with(Language::R, r, &files, vec![piece("R/hidden.R", None, "hidden <- function() 2\n")]));
    let brief: Vec<_> = tests.iter().map(|t| (t.name.as_str(), t.outcome)).collect();
    assert_eq!(brief, [("inside", Outcome::Passed), ("weeks", Outcome::Passed), ("Code outside of a test", Outcome::Failed)], "{told:?}");
}

#[test]
#[ignore = "starts the installed Python"]
fn tests_without_end_can_be_stopped() {
    let (dir, copies, scripts) = (TempDir::new(), TempDir::new(), TempDir::new());
    write(&dir, &[("tests/test_long.py", "import time, unittest\nclass Long(unittest.TestCase):\n    def test_a(self): pass\n    def test_b(self): time.sleep(600)\n")]);
    let mut order = order(&dir, &copies, vec![]);
    order.programs = vec![(Language::Python, Some(crate::session::find(Language::Python, "").first().expect("Python is installed").clone()))];
    order.locked = locked::CAN;
    let (brake, began, runner) = (Brake::default(), Instant::now(), runner(scripts.0.clone()));
    thread::scope(|scope| {
        scope.spawn(|| {
            while !brake.is_pulled() {
                thread::sleep(Duration::from_millis(20));
                assert!(began.elapsed() < Duration::from_secs(60));
            }
        });
        perform(&order, &runner, &brake, &|news| {
            if matches!(news, News::Test(_)) {
                brake.pull();
            }
        })
        .unwrap();
    });
    assert!(began.elapsed() < Duration::from_secs(30));
    assert_eq!(fs::read_dir(&copies.0).unwrap().count(), 0);
}
