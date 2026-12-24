//! How an agent outside the window reaches the user: every proposal is a small file in Chevron's own folder.
//!
//! The agent's side writes a letter, and the window writes the user's answer into it. There is no port to
//! connect to, and a letter waits until Chevron is open.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::board::Idea;
use crate::memory::same_path;

/// Letters with an answer are kept this long, so that the agent can still read it.
const KEPT: Duration = Duration::from_secs(24 * 3600);

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Letter {
    /// Sorts by time.
    pub id: String,
    /// The agent's name.
    pub agent: String,
    /// The token of the task in the window that it works for. Agents that were started elsewhere have none.
    #[serde(default)]
    pub by: Option<String>,
    /// The project that it works in.
    pub root: String,
    /// What this is good for, in the agent's words.
    pub why: String,
    /// The task on the board that this is for.
    #[serde(default)]
    pub task: Option<String>,
    pub what: What,
    pub answer: Answer,
    /// What the checks say about it, as far as the agent may know.
    #[serde(default)]
    pub checks: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum What {
    /// Replace one part of a file, in terms of what the agent has seen.
    Edit { name: String, old: String, new: String },
    /// A new file, or a new text for one.
    File { name: String, text: String },
    /// A note for Memory Alpha.
    Note { title: String, text: String },
    /// Something for the board of the project.
    Plan { ideas: Vec<Idea> },
}

impl What {
    /// The file it is about, below the project. Notes are somewhere else.
    pub fn file(&self) -> Option<&str> {
        match self {
            Self::Edit { name, .. } | Self::File { name, .. } => Some(name),
            Self::Note { .. } | Self::Plan { .. } => None,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Edit { name, .. } | Self::File { name, .. } => name,
            Self::Note { title, .. } => title,
            Self::Plan { .. } => "The plan",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Waiting,
    Accepted,
    Rejected,
    /// It did not fit any more, and why.
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Mailbox {
    pub folder: PathBuf,
}

impl Mailbox {
    pub fn new_id() -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros());
        format!("{now:017}-{}", &crate::ssh::random_hex()[..8])
    }

    /// Put a letter there, or replace it. Nobody ever sees half of one.
    pub fn post(&self, letter: &Letter) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let target = self.folder.join(format!("{}.json", letter.id));
        let draft = self.folder.join(format!("{}.draft", letter.id));
        fs::write(&draft, serde_json::to_vec_pretty(letter)?)?;
        fs::rename(&draft, &target)
    }

    /// What tells whether anything has changed since the last look.
    pub fn versions(&self) -> Vec<(OsString, Option<SystemTime>)> {
        let files = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut out: Vec<_> = files.map(|e| (e.file_name(), e.metadata().and_then(|m| m.modified()).ok())).collect();
        out.sort();
        out
    }

    /// Every letter, oldest first. Anything else in the folder is left alone.
    pub fn all(&self) -> Vec<Letter> {
        let files = fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|e| e.path());
        let letters = files.filter(|p| p.extension().is_some_and(|e| e == "json")).filter_map(|path| {
            let letter: Letter = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            // The name of the file is where the answer goes.
            (path.file_stem()?.to_str()? == letter.id).then_some(letter)
        });
        let mut out: Vec<Letter> = letters.collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// The letters of one agent in one project.
    pub fn of(&self, agent: &str, by: Option<&str>, root: &str) -> Vec<Letter> {
        self.all().into_iter().filter(|l| l.agent == agent && l.by.as_deref() == by && same_path(&l.root, root)).collect()
    }

    fn sign(&self, token: &str) -> PathBuf {
        let name: String = token.chars().filter(char::is_ascii_alphanumeric).collect();
        self.folder.join(format!("{name}.here"))
    }

    /// Chevron's server says that an agent in the window has found it.
    pub fn arrive(&self, token: &str) {
        _ = fs::create_dir_all(&self.folder).and_then(|()| fs::write(self.sign(token), ""));
    }

    /// Whether it did. That is only asked once.
    pub fn has_arrived(&self, token: &str) -> bool {
        fs::remove_file(self.sign(token)).is_ok()
    }

    pub fn answer(&self, id: &str, answer: Answer) -> io::Result<()> {
        let Some(letter) = self.all().into_iter().find(|l| l.id == id && l.answer == Answer::Waiting) else { return Ok(()) };
        self.post(&Letter { answer, ..letter })
    }

    /// Write down what the checks say, for whoever proposed these.
    pub fn note(&self, ids: &[String], checks: Option<String>) -> io::Result<()> {
        for letter in self.all().into_iter().filter(|l| ids.contains(&l.id) && l.checks != checks) {
            self.post(&Letter { checks: checks.clone(), ..letter })?;
        }
        Ok(())
    }

    /// Take away letters that were answered a while ago.
    pub fn tidy(&self) {
        for letter in self.all().iter().filter(|l| l.answer != Answer::Waiting) {
            let path = self.folder.join(format!("{}.json", letter.id));
            let old = path.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > KEPT));
            if old {
                _ = fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    #[test]
    fn letters_arrive_in_order_and_get_one_answer() {
        let dir = TempDir::new();
        let mailbox = Mailbox { folder: dir.0.join("Agents") };
        assert!(mailbox.all().is_empty(), "nothing is there yet, not even the folder");
        let letter = |name: &str| Letter {
            id: Mailbox::new_id(),
            agent: "Codex".into(),
            by: None,
            root: "C:/Flu".into(),
            why: "Test".into(),
            task: None,
            what: What::File { name: name.into(), text: "é\n".into() },
            answer: Answer::Waiting,
            checks: None,
        };
        let (a, b) = (letter("a"), letter("b"));
        mailbox.post(&b).unwrap();
        mailbox.post(&a).unwrap();
        fs::write(mailbox.folder.join("other.json"), "{").unwrap();
        fs::write(mailbox.folder.join("wrong name.json"), serde_json::to_vec(&a).unwrap()).unwrap();
        assert_eq!(mailbox.all(), [a.clone(), b.clone()]);
        mailbox.answer(&a.id, Answer::Rejected).unwrap();
        mailbox.answer(&a.id, Answer::Accepted).unwrap();
        assert_eq!(mailbox.all()[0].answer, Answer::Rejected, "the first answer counts");
        assert_eq!(mailbox.all()[1], b);
        assert_eq!(mailbox.of("Codex", None, "C:/Flu/").len(), 2);
        assert!(mailbox.of("Claude Code", None, "C:/Flu").is_empty() && mailbox.of("Codex", Some("7"), "C:/Flu").is_empty());
        mailbox.tidy();
        assert_eq!(mailbox.all().len(), 2, "fresh answers stay");
    }
}
