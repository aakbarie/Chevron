//! What was agreed for an app, as files in its project: the approved requirements with their examples, to check
//! it against before a release, and those examples that agents may see, as tests.
//!
//! The first file also has the examples that are kept from agents. So no agent gets it, it is in no copy that tests
//! run on, and nobody can propose a change to it. Its bytes stay as they were approved.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::machine::{Expect, Fault, Machine};
use crate::requests::is_id;

const FOLDER: &str = "delivery";
const TESTS: &str = "tests/testthat";
/// A larger one was not written by the rules.
const LARGEST: u64 = 1024 * 1024;
/// Stays in a file of tests when a later request has replaced everything in it.
const REPLACED: &str = "# Later requests have replaced every example that was in here.\n";

pub fn file_for(id: &str) -> String {
    format!("{FOLDER}/{id}.json")
}

pub fn tests_for(id: &str) -> String {
    format!("{TESTS}/test-agreed-{id}.R")
}

/// Whether a file has every example, also those that agents must not see. Some systems do not tell capitals apart.
pub fn is_kept(name: &str) -> bool {
    let name = format!("/{}", name.replace('\\', "/").to_lowercase());
    name.rsplit_once('/').is_some_and(|(folder, file)| folder.ends_with(&format!("/{FOLDER}")) && file.starts_with("rq-") && file.ends_with(".json"))
}

/// Whether a file says what was agreed, so that nobody should change it.
pub fn is_agreed(name: &str) -> bool {
    let lower = format!("/{}", name.replace('\\', "/").to_lowercase());
    is_kept(name) || lower.contains(&format!("/{TESTS}/test-agreed-rq-"))
}

pub fn seal(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

// ---- What is in a project

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Delivery {
    /// The requests with a file in here, each with the checksum of that file.
    pub files: BTreeMap<String, String>,
}

impl Delivery {
    pub fn load(root: &str) -> Self {
        let folder = fs::read_dir(Path::new(root).join(FOLDER)).into_iter().flatten().flatten();
        let one = |e: fs::DirEntry| {
            let id = e.file_name().to_str()?.strip_suffix(".json").filter(|id| is_id(id))?.to_owned();
            let small = e.metadata().is_ok_and(|m| m.len() <= LARGEST);
            // One that cannot be read is there, but it is not the right one.
            Some((id, Some(e.path()).filter(|_| small).and_then(|p| fs::read(p).ok()).map_or(String::new(), |b| seal(&b))))
        };
        Self { files: folder.filter_map(one).collect() }
    }
}

/// Changes as soon as one of the files does.
pub fn version(root: &str) -> Vec<(String, Option<SystemTime>, u64)> {
    let files = fs::read_dir(Path::new(root).join(FOLDER)).into_iter().flatten().flatten().map(|e| e.path());
    let mut out: Vec<_> = files.filter_map(|p| p.metadata().ok().map(|m| (p.to_string_lossy().into_owned(), m.modified().ok(), m.len()))).collect();
    out.sort();
    out
}

// ---- Putting it there

/// What the rules keep about one approved request.
#[derive(Clone, PartialEq, Debug)]
struct Paper {
    id: String,
    /// The file with every example, and its checksum from the day of the approval.
    file: String,
    seal: String,
    /// The examples that agents may see. Empty if there is none, or none that still counts.
    tests: String,
}

/// What was agreed for a request, and for the earlier ones that it changes.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Papers {
    all: Vec<Paper>,
    /// Earlier requests that are not there any more.
    lost: Vec<String>,
}

impl Papers {
    /// Read what the rules answered. Nothing is used that is not exactly what was approved.
    pub fn parse(answer: &Value) -> Result<Self, String> {
        let words = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let one = |v: &Value| {
            let paper = Paper { id: words(&v["id"]), file: words(&v["file"]), seal: words(&v["seal"]), tests: words(&v["tests"]) };
            match is_id(&paper.id) && seal(paper.file.as_bytes()) == paper.seal {
                true => Ok(paper),
                false => Err(format!("What was agreed for {} did not arrive as it was approved, so it was not used.", paper.id)),
            }
        };
        let all = answer["files"].as_array().into_iter().flatten().map(one).collect::<Result<_, _>>()?;
        Ok(Self { all, lost: answer["lost"].as_array().into_iter().flatten().map(words).filter(|id| is_id(id)).collect() })
    }

    /// Put the files into a project. An approved file that is there and says something else stays, unless `again`.
    pub fn put(&self, root: &str, again: bool) -> Result<(), String> {
        let mut trouble = Vec::new();
        for paper in &self.all {
            let name = file_for(&paper.id);
            if let Err(why) = write(root, &name, &paper.file, again) {
                trouble.push(match why {
                    Fault::Exists | Fault::Changed => format!("{name} is there already, but it is not what was approved. It stayed as it was."),
                    Fault::Other(e) => format!("{name} could not be written: {e}"),
                });
            }
            // These say themselves that nobody should edit them, and what counts can change with a later request.
            let name = tests_for(&paper.id);
            let there = Path::new(root).join(&name).exists();
            let text = if paper.tests.is_empty() && there { REPLACED } else { &paper.tests };
            if !text.is_empty() && let Err(Fault::Other(e)) = write(root, &name, text, true) {
                trouble.push(format!("{name} could not be written: {e}"));
            }
        }
        for id in self.lost.iter().filter(|id| !Path::new(root).join(file_for(id)).exists()) {
            trouble.push(format!("The earlier request {id} is not there any more, so what was agreed for it is missing in the project."));
        }
        if trouble.is_empty() { Ok(()) } else { Err(trouble.join(" ")) }
    }
}

fn write(root: &str, name: &str, text: &str, again: bool) -> Result<(), Fault> {
    let path = Path::new(root).join(name);
    let full = path.to_string_lossy();
    let expect = match fs::read(&path) {
        Ok(old) if old == text.as_bytes() => return Ok(()),
        Ok(_) if !again => return Err(Fault::Exists),
        Ok(_) => Expect::Anything,
        Err(_) => Expect::New,
    };
    fs::create_dir_all(path.parent().unwrap_or(&path))?;
    Machine::Local.write(&full, text.as_bytes(), &expect).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;
    use serde_json::json;

    const FIRST: &str = "RQ-20261225-101500-3fa9";
    const SECOND: &str = "RQ-20261226-090000-00ab";

    fn paper(id: &str, file: &str, tests: &str) -> Value {
        json!({"id": id, "file": file, "seal": seal(file.as_bytes()), "tests": tests})
    }

    fn papers(files: Value) -> Papers {
        Papers::parse(&json!({"files": files, "lost": []})).unwrap()
    }

    #[test]
    fn names_tell_what_was_agreed() {
        for name in [&file_for(FIRST), "Delivery/rq-20261225-101500-3FA9.JSON", "apps/pay/delivery/RQ-1.json", "delivery\\RQ-1.json"] {
            assert!(is_kept(name) && is_agreed(name), "{name}");
        }
        assert!(!is_kept(&tests_for(FIRST)) && is_agreed(&tests_for(FIRST)) && is_agreed("tests/testthat/Test-Agreed-RQ-1.r"));
        for name in ["delivery/plan.md", "delivery/notes.json", "olddelivery/RQ-1.json", "RQ-1.json", "tests/testthat/test-pay.R", "R/rules.R"] {
            assert!(!is_agreed(name), "{name}");
        }
    }

    #[test]
    fn files_arrive_as_they_were_approved_or_not_at_all() {
        let dir = TempDir::new();
        let root = dir.0.to_string_lossy().into_owned();
        let read = |name: &str| fs::read_to_string(dir.0.join(name)).unwrap();
        let text = "{\n  \"by\": \"Zoë “Z” Ünal\"\n}\n";
        let first = papers(json!([paper(FIRST, text, "test 1\n")]));
        first.put(&root, false).unwrap();
        first.put(&root, false).unwrap();
        assert_eq!((read(&file_for(FIRST)).as_str(), read(&tests_for(FIRST)).as_str()), (text, "test 1\n"));
        let there = Delivery::load(&root);
        assert_eq!(there.files[FIRST], seal(text.as_bytes()));

        // Somebody changed it, or Git did with the ends of its lines.
        let before = version(&root);
        fs::write(dir.0.join(file_for(FIRST)), text.replace('\n', "\r\n")).unwrap();
        assert!(version(&root) != before && Delivery::load(&root).files[FIRST] != seal(text.as_bytes()));
        let why = first.put(&root, false).unwrap_err();
        assert!(why.contains("not what was approved") && read(&file_for(FIRST)).contains('\r'), "{why}");
        first.put(&root, true).unwrap();
        assert_eq!(read(&file_for(FIRST)), text);

        // A later request replaces the only example, and has none that agents may see.
        papers(json!([paper(SECOND, "{}\n", ""), paper(FIRST, text, "")])).put(&root, false).unwrap();
        assert!(read(&tests_for(FIRST)).starts_with("# Later requests") && !dir.0.join(tests_for(SECOND)).exists());
        assert_eq!(Delivery::load(&root).files.len(), 2);

        for (id, file, seal) in [(FIRST, "{ }", seal(b"{}")), ("../../x", "{}", seal(b"{}"))] {
            assert!(Papers::parse(&json!({"files": [{"id": id, "file": file, "seal": seal, "tests": ""}]})).is_err(), "{id}");
        }
        let lost = Papers::parse(&json!({"files": [], "lost": ["RQ-20261224-101500-3fa9", FIRST]})).unwrap().put(&root, false).unwrap_err();
        assert!(lost.contains("RQ-20261224") && !lost.contains(FIRST), "{lost}");
    }
}
