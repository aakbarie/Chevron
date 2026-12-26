use super::*;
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
    Order { root: dir.0.to_string_lossy().into_owned(), pieces, programs, data: false, folder: copies.0.clone() }
}

fn piece(name: &str, before: Option<&str>, after: &str) -> Piece {
    Piece { name: name.into(), before: before.map(str::to_owned), after: after.into() }
}

fn all_names(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = files(&root.to_string_lossy()).map(|f| f.0).collect();
    out.sort();
    out
}

#[test]
fn the_copy_has_the_changes_but_no_data_and_no_passwords() {
    let (dir, copies) = (project(), TempDir::new());
    let before = fs::read_to_string(dir.0.join("R/weeks.R")).unwrap();
    let mut order = order(&dir, &copies, vec![piece("R/weeks.R", Some(&before), "new\n"), piece("R/sub/more.R", None, "more\n")]);
    let copy = Copy::make(&order, &Brake::default()).unwrap();
    assert_eq!(copy.left_out, ["data/visits.csv", "notes.xlsx"]);
    let mut there = all_names(&copy.at);
    there.retain(|n| n != ".here");
    let expected = ["Flu.Rproj", "R/sub/more.R", "R/weeks.R", "pytest.ini", "renv/activate.R", "src/count.py", "tests/test_count.py", "tests/testthat/test-weeks.R", "tests/testthat/visits.csv"];
    assert_eq!(there, expected);
    assert_eq!(copy.names, expected);
    assert_eq!(fs::read_to_string(copy.at.join("R/weeks.R")).unwrap(), "new\n");
    assert_eq!(fs::read_to_string(dir.0.join("R/weeks.R")).unwrap(), before, "the project stays as it is");
    copy.put(&order.pieces, |p| p.before.clone()).unwrap();
    assert_eq!(fs::read_to_string(copy.at.join("R/weeks.R")).unwrap(), before);
    assert!(!copy.at.join("R/sub/more.R").exists());
    drop(copy);
    assert_eq!(fs::read_dir(&copies.0).unwrap().count(), 0, "nothing stays behind");

    order.data = true;
    let copy = Copy::make(&order, &Brake::default()).unwrap();
    assert!(copy.left_out.is_empty() && copy.names.iter().any(|n| n == "data/visits.csv"));
    assert!(!copy.at.join(".env").exists() && !copy.at.join(".Renviron").exists(), "passwords never go along");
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
            id: 1, about: vec![], state, tools: vec![], all: all.iter().map(|t| (*t).clone()).collect(), remarks: vec![], left_out: vec![], lacks: vec![], began: Instant::now(), took: Duration::ZERO, brake: Arc::default(),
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

// ---- With the real programs. These need `target/checks`, see the README.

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

fn with(language: Language, program: String, files: &[(&str, &str)], pieces: Vec<Piece>) -> (Vec<String>, Vec<Test>, Vec<(String, String)>) {
    let (dir, copies, scripts) = (TempDir::new(), TempDir::new(), TempDir::new());
    write(&dir, files);
    let mut order = order(&dir, &copies, pieces);
    order.programs = vec![(language, Some(program))];
    let out = tell_of(&order, &runner(scripts.0.clone()));
    assert_eq!(fs::read_dir(&copies.0).unwrap().count(), 0, "the copy is gone");
    out
}

fn reads(language: Language, program: String, files: &[(&str, &str)]) -> Vec<String> {
    let scripts = TempDir::new();
    let lines = std::iter::once("syntax".to_owned()).chain(files.iter().map(|(name, text)| format!("{name}\t{}", escape(text).replace('\t', "\\t")))).collect();
    let mut out = Vec::new();
    let job = Job { language, program, copy: None, project: String::new(), lines };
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
