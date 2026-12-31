//! The one way out of this computer.
//!
//! Whatever Chevron sends to an AI agent, to the team's folder, to a server for apps or over SSH goes through
//! a `Flow`. It decides by fixed rules what may leave, takes passwords and numbers that point at a person out
//! of texts, and writes down what left. The parts of the program that send something only accept `Cleared`
//! things, and only this library can make those.

mod edit;
mod find;
mod journal;
mod known;
mod rules;
mod sort;

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use edit::Veiled;
pub use find::{Cleaned, Finder, Found, LEFT_OUT, What, clean, find, warning};
pub use journal::{Entry, Journal};
pub use known::Known;
pub use rules::{Answer, Kind, Rules};
pub use sort::{Sort, has_results, sort, written, written_in};

/// Larger files are data, and nobody writes a key into those.
const MAX_LOOK: u64 = 5 * 1024 * 1024;

/// Where something goes.
#[derive(Clone, PartialEq, Debug)]
pub struct To {
    pub kind: Kind,
    /// The agent's name, the server's address or the folder.
    pub name: String,
}

impl To {
    pub fn new(kind: Kind, name: impl Into<String>) -> Self {
        Self { kind, name: name.into() }
    }
}

/// Something that stays here, and why.
#[derive(Clone, PartialEq, Debug)]
pub struct Refused {
    pub what: String,
    pub why: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.why)
    }
}

/// Hears of everything that leaves or has to stay, right after it was written down.
pub trait Witness: Send + Sync {
    fn see(&self, entry: &Entry);
}

/// Where it is written down what leaves.
#[derive(Clone, Default)]
struct Record {
    journal: Option<Journal>,
    witness: Option<Arc<dyn Witness>>,
}

impl Record {
    fn write(&self, entry: &mut Entry) -> Result<(), String> {
        let result = self.journal.as_ref().map_or(Ok(()), |j| j.write(entry));
        if let Some(witness) = &self.witness {
            if let Err(e) = &result {
                entry.refused.get_or_insert_with(|| format!("It could not be written down: {e}"));
            }
            witness.see(entry);
        }
        result
    }
}

#[derive(Clone, Default)]
pub struct Flow {
    rules: Rules,
    finders: Vec<Arc<dyn Finder>>,
    record: Record,
}

/// Something that may leave, to one place only. Nothing outside this library can make one.
#[derive(Clone)]
pub struct Cleared<T> {
    inside: T,
    to: To,
    entry: Entry,
    left_out: BTreeMap<What, usize>,
    record: Record,
}

/// Files to be copied as they are.
#[derive(Clone, PartialEq, Debug)]
pub struct Files {
    from: PathBuf,
    names: Vec<String>,
}

/// Files that travel together.
pub struct Parcel<'a> {
    flow: &'a Flow,
    to: To,
    entry: Entry,
    files: Vec<(String, Vec<u8>)>,
}

impl Flow {
    /// Without a journal nothing is written down. Only tests should do that.
    pub fn new(rules: Rules, journal: Option<Journal>) -> Self {
        Self { rules, finders: Vec::new(), record: Record { journal, witness: None } }
    }

    /// Tell somebody else as well from now on.
    pub fn witnessed(mut self, by: Arc<dyn Witness>) -> Self {
        self.record.witness = Some(by);
        self
    }

    /// Look with more than patterns from now on.
    pub fn with(mut self, finder: Arc<dyn Finder>) -> Self {
        self.finders.push(finder);
        self
    }

    pub fn journal(&self) -> Option<&Journal> {
        self.record.journal.as_ref()
    }

    /// Why nothing at all may leave, if the rules from outside could not be understood.
    pub fn broken(&self) -> Option<&str> {
        self.rules.broken.as_deref()
    }

    /// Whether a file may go somewhere, judged by its name.
    pub fn answer(&self, to: Kind, name: &str) -> Answer {
        self.rules.answer(to, sort(name))
    }

    /// Take out everything that must not leave.
    pub fn clean(&self, text: &str) -> Cleaned {
        let mut found = find(text);
        found.extend(self.finders.iter().flat_map(|f| f.find(text)));
        find::without(text, found).0
    }

    /// The first line with something worth a warning, counted from 0.
    pub fn warning(&self, text: &str) -> Option<(usize, What)> {
        let mut found = find(text);
        found.extend(self.finders.iter().flat_map(|f| f.find(text)));
        let first = found.into_iter().filter(|f| f.what.is_serious()).min_by_key(|f| f.at.start)?;
        Some((text.as_bytes()[..first.at.start.min(text.len())].iter().filter(|b| **b == b'\n').count(), first.what))
    }

    /// Whether a text holds a key that the user keeps somewhere safe. Such a file never goes anywhere as it is.
    pub fn holds_key(&self, text: &str) -> bool {
        self.finders.iter().any(|f| f.is_sure(text))
    }

    /// Say no to a file with such a key, and write that down.
    pub fn refuse_key(&self, to: &To, project: &str, name: &str) -> Refused {
        self.refuse(self.entry(to, project, vec![name.to_owned()]), format!("{name} holds a key that you keep under Integrations. Take it out of the file first."))
    }

    /// Clear something that was typed or put together from what was cleaned already. It is cleaned here in any case.
    pub fn text(&self, to: &To, project: &str, what: Vec<String>, text: &str) -> Result<Cleared<String>, Refused> {
        let mut entry = self.entry(to, project, what);
        // Nothing goes to a service with plans unless the user has just agreed to it.
        let chosen = to.kind == Kind::Planner && self.rules.answer(to.kind, Sort::Code) == Answer::Ask;
        if self.rules.answer(to.kind, Sort::Code) != Answer::Yes && !chosen {
            return Err(self.refuse(entry, self.reason(to, Sort::Code, "This")));
        }
        let clean = self.clean(text);
        entry.size = clean.text.len() as u64;
        entry.left_out = clean.left_out.iter().map(|(what, n)| (what.name().to_owned(), *n)).collect();
        Ok(Cleared { inside: clean.text, to: to.clone(), entry, left_out: clean.left_out, record: self.record.clone() })
    }

    /// Whether a file may go somewhere without anybody choosing it. If not, that is written down.
    pub fn may(&self, to: &To, project: &str, name: &str) -> Result<(), Refused> {
        let sort = sort(name);
        if self.rules.answer(to.kind, sort) == Answer::Yes {
            return Ok(());
        }
        Err(self.refuse(self.entry(to, project, vec![name.to_owned()]), self.reason(to, sort, name)))
    }

    /// Clear what someone wrote in a file, without results and without what must not leave.
    pub fn page(&self, to: &To, project: &str, root: &Path, name: &str) -> Result<Cleared<String>, Refused> {
        self.may(to, project, name)?;
        let text = written(&root.join(name)).ok_or_else(|| Refused { what: name.into(), why: format!("{name} could not be read as text.") })?;
        self.text(to, project, vec![name.to_owned()], &text)
    }

    /// Clear files to be copied, given with whether the user chose them for this occasion.
    pub fn files(&self, to: &To, project: &str, from: &Path, files: &[(String, bool)]) -> Result<Cleared<Files>, Refused> {
        let mut entry = self.entry(to, project, Vec::new());
        for (name, chosen) in files {
            self.check(to, project, name, *chosen, || fs::read_to_string(from.join(name)).ok())?;
            let size = from.join(name).metadata().map_or(0, |m| m.len());
            if !self.finders.is_empty() && size <= MAX_LOOK && fs::read_to_string(from.join(name)).is_ok_and(|t| self.holds_key(&t)) {
                return Err(self.refuse_key(to, project, name));
            }
            entry.size += size;
        }
        let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
        (entry.count, entry.what) = (names.len(), names.iter().map(|n| self.clean(n).text).collect());
        Ok(Cleared { inside: Files { from: from.into(), names }, to: to.clone(), entry, left_out: BTreeMap::new(), record: self.record.clone() })
    }

    /// Clear files that another program is going to send, such as the commits that Git pushes: their names and
    /// sizes, and whether the user chose to send those that may hold data. `results` says whether a notebook
    /// has results in it.
    pub fn others(&self, to: &To, project: &str, files: &[(String, u64)], chosen: bool, results: impl Fn(&str) -> bool) -> Result<Cleared<Vec<String>>, Refused> {
        for (name, _) in files {
            let answer = match sort(name) {
                Sort::Notebook if !results(name) => self.rules.answer(to.kind, Sort::Code),
                sort => self.rules.answer(to.kind, sort),
            };
            if !(answer == Answer::Yes || answer == Answer::Ask && chosen) {
                return Err(self.refuse(self.entry(to, project, vec![name.clone()]), self.reason(to, sort(name), name)));
            }
        }
        let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
        let mut entry = self.entry(to, project, names.clone());
        entry.size = files.iter().map(|f| f.1).sum();
        Ok(Cleared { inside: names, to: to.clone(), entry, left_out: BTreeMap::new(), record: self.record.clone() })
    }

    pub fn parcel(&self, to: &To, project: &str) -> Parcel<'_> {
        Parcel { flow: self, to: to.clone(), entry: self.entry(to, project, Vec::new()), files: Vec::new() }
    }

    /// Whether a file may go somewhere, judged by its name and, for a notebook, by what is in it.
    pub fn answer_with(&self, to: Kind, name: &str, text: impl FnOnce() -> Option<String>) -> Answer {
        let sort = match sort(name) {
            Sort::Notebook if to != Kind::Agent && text().is_some_and(|t| !has_results(&t)) => Sort::Code,
            sort => sort,
        };
        self.rules.answer(to, sort)
    }

    fn check(&self, to: &To, project: &str, name: &str, chosen: bool, text: impl FnOnce() -> Option<String>) -> Result<(), Refused> {
        match self.answer_with(to.kind, name, text) {
            Answer::Yes => Ok(()),
            Answer::Ask if chosen => Ok(()),
            _ => Err(self.refuse(self.entry(to, project, vec![name.to_owned()]), self.reason(to, sort(name), name))),
        }
    }

    fn reason(&self, to: &To, sort: Sort, name: &str) -> String {
        let strict = self.rules.answer(to.kind, sort) == Answer::Never;
        let usual = Rules::default().answer(to.kind, sort) == Answer::Never;
        match (self.broken(), sort) {
            (Some(why), _) if to.kind == Kind::Here => format!("Nothing may be downloaded, because the rules for it cannot be read: {why}."),
            (_, Sort::Secret) if to.kind == Kind::Here => format!("{name} holds passwords or keys. Those stay where they are."),
            (Some(why), _) => format!("Nothing may leave this computer, because the rules for it cannot be read: {why}."),
            (_, Sort::Secret) => format!("{name} holds passwords or keys. Those never leave this computer."),
            _ if strict && usual => format!("{name} may hold data. That never goes to {}.", to.kind.plural()),
            _ if strict && to.kind == Kind::Here => format!("{name} stays where it is. Your organisation's rules keep it from this computer."),
            _ if strict => format!("{name} stays here. Your organisation's rules keep it from {}.", to.kind.plural()),
            _ => format!("{name} may hold data, and was not chosen."),
        }
    }

    fn entry(&self, to: &To, project: &str, what: Vec<String>) -> Entry {
        let what: Vec<String> = what.iter().map(|w| self.clean(w).text).collect();
        let count = what.len();
        Entry { when: String::new(), kind: to.kind, to: to.name.clone(), project: project.into(), what, count, size: 0, left_out: BTreeMap::new(), refused: None }
    }

    /// Write down that something was asked for and stays here.
    fn refuse(&self, mut entry: Entry, why: String) -> Refused {
        let what = entry.what.first().cloned().unwrap_or_default();
        entry.refused = Some(why.clone());
        // Nothing leaves, so it does not matter much if this fails.
        _ = self.record.write(&mut entry);
        Refused { what, why }
    }
}

impl Parcel<'_> {
    /// Add a file as it is.
    pub fn add(&mut self, name: &str, bytes: Vec<u8>, chosen: bool) -> Result<(), Refused> {
        self.flow.check(&self.to, &self.entry.project, name, chosen, || String::from_utf8(bytes.clone()).ok())?;
        if bytes.len() as u64 <= MAX_LOOK && std::str::from_utf8(&bytes).is_ok_and(|t| self.flow.holds_key(t)) {
            return Err(self.flow.refuse_key(&self.to, &self.entry.project, name));
        }
        self.put(name, bytes);
        Ok(())
    }

    /// Add something that the program itself made for this occasion, such as a list of packages.
    pub fn made(&mut self, name: &str, bytes: Vec<u8>) {
        self.put(name, bytes);
    }

    fn put(&mut self, name: &str, bytes: Vec<u8>) {
        self.files.retain(|f| f.0 != name);
        self.files.push((name.to_owned(), bytes));
    }

    pub fn close(mut self) -> Cleared<Vec<(String, Vec<u8>)>> {
        self.entry.count = self.files.len();
        self.entry.what = self.files.iter().map(|f| self.flow.clean(&f.0).text).collect();
        self.entry.size = self.files.iter().map(|f| f.1.len() as u64).sum();
        Cleared { inside: self.files, to: self.to, entry: self.entry, left_out: BTreeMap::new(), record: self.flow.record.clone() }
    }
}

impl<T> Cleared<T> {
    /// Look at it here, for example to show the user what is about to leave.
    pub fn look(&self) -> &T {
        &self.inside
    }

    pub fn left_out(&self) -> &BTreeMap<What, usize> {
        &self.left_out
    }

    /// Put it into another form, or send less of it.
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Cleared<U> {
        Cleared { inside: change(self.inside), to: self.to, entry: self.entry, left_out: self.left_out, record: self.record }
    }

    pub fn try_map<U, E>(self, change: impl FnOnce(T) -> Result<U, E>) -> Result<Cleared<U>, E> {
        Ok(Cleared { inside: change(self.inside)?, to: self.to, entry: self.entry, left_out: self.left_out, record: self.record })
    }

    /// Take it out in order to send it now. What cannot be written down does not leave.
    pub fn deliver(mut self, to: &To) -> Result<T, Refused> {
        let what = self.entry.what.first().cloned().unwrap_or_default();
        if self.to != *to {
            return Err(Refused { what, why: format!("This was meant for {}, and not for {}.", self.to.name, to.name) });
        }
        self.record.write(&mut self.entry).map_err(|e| Refused { what, why: format!("Nothing was sent, because Chevron could not write down what leaves this computer: {e}") })?;
        Ok(self.inside)
    }
}

impl Cleared<String> {
    /// Send only a part of a text.
    pub fn part(mut self, take: impl FnOnce(&str) -> String) -> Self {
        self.inside = take(&self.inside);
        self.entry.size = self.inside.len() as u64;
        self
    }
}

impl Files {
    /// The folder they are in, and their names there.
    pub fn parts(&self) -> (&Path, &[String]) {
        (&self.from, &self.names)
    }
}

impl Cleared<Files> {
    /// Copy the files. The folders for them are made as needed.
    pub fn copy_into(self, to: &To, folder: &Path) -> Result<(), String> {
        let files = self.deliver(to).map_err(|r| r.why)?;
        for name in &files.names {
            let target = folder.join(name);
            let copy = || {
                target.parent().map_or(Ok(()), fs::create_dir_all)?;
                fs::copy(files.from.join(name), &target)
            };
            copy().map_err(|e| format!("{name} could not be copied: {e}"))?;
        }
        Ok(())
    }
}

impl<T: PartialEq> PartialEq for Cleared<T> {
    fn eq(&self, other: &Self) -> bool {
        self.inside == other.inside && self.to == other.to
    }
}

impl<T: fmt::Debug> fmt::Debug for Cleared<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} for {}", self.inside, self.to.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A folder that goes away again.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("chevron dataflow {name} {}", std::process::id()));
            _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn flow(&self) -> Flow {
            Flow::new(Rules::default(), Some(Journal { folder: self.0.join("journal") }))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    fn agent() -> To {
        To::new(Kind::Agent, "Claude Code")
    }

    #[test]
    fn an_agent_gets_clean_code_and_never_data() {
        let folder = Folder::new("agent");
        folder.write("load.R", "key <- 1\npassword = \"hunter2\"\nmrn == 1234567\n");
        folder.write("data/patients.csv", "name,dob\nA,1950-03-14\n");
        folder.write("a.ipynb", r#"{"cells":[{"source":["load()"],"outputs":[{"text":["Ana, 1950"]}]}]}"#);
        folder.write(".env", "KEY=1");
        let flow = folder.flow();
        let page = |name: &str| flow.page(&agent(), "Flu", &folder.0, name);
        let code = page("load.R").unwrap();
        assert_eq!(code.look(), "key <- 1\npassword = \"[left out]\"\nmrn == [left out]\n");
        assert_eq!(code.left_out().len(), 2);
        assert_eq!(page("a.ipynb").unwrap().look(), "load()\n\n", "without results");
        assert_eq!(page("data/patients.csv").unwrap_err().to_string(), "data/patients.csv may hold data. That never goes to agents.");
        assert_eq!(page(".env").unwrap_err().to_string(), ".env holds passwords or keys. Those never leave this computer.");
        assert!(page("gone.R").is_err());
        code.deliver(&agent()).unwrap();

        let told = flow.journal().unwrap().recent(10);
        let short: Vec<(&str, bool)> = told.iter().map(|e| (e.what[0].as_str(), e.refused.is_some())).collect();
        assert_eq!(short, [("load.R", false), (".env", true), ("data/patients.csv", true)], "newest first");
        assert_eq!(told[0].left_out, BTreeMap::from([("a medical record number".to_owned(), 1), ("a password or key".to_owned(), 1)]));
        assert!(told[0].when.len() == 25 || told[0].when.ends_with('Z'), "{}", told[0].when);
        assert_eq!(flow.journal().unwrap().recent(1).len(), 1);
        let all: String = fs::read_dir(folder.0.join("journal")).unwrap().map(|f| fs::read_to_string(f.unwrap().path()).unwrap()).collect();
        assert!(!all.contains("hunter2") && !all.contains("1234567") && !all.contains("key <-"), "only names are written down: {all}");
    }

    #[test]
    fn data_travels_only_when_it_was_chosen() {
        let folder = Folder::new("files");
        for (name, text) in [("app.R", "1"), ("data/a.csv", "x"), ("keys.pem", "k"), ("clean.ipynb", r#"{"cells":[]}"#), ("full.ipynb", r#"{"cells":[{"outputs":[1]}]}"#)] {
            folder.write(name, text);
        }
        let flow = folder.flow();
        let team = To::new(Kind::Team, "S:/Team");
        let clear = |names: &[(&str, bool)]| {
            let names: Vec<(String, bool)> = names.iter().map(|(n, c)| ((*n).to_owned(), *c)).collect();
            flow.files(&team, "Flu", &folder.0, &names)
        };
        assert_eq!(clear(&[("app.R", false), ("data/a.csv", false)]).unwrap_err().what, "data/a.csv");
        assert!(clear(&[("full.ipynb", false)]).is_err());
        assert!(clear(&[("keys.pem", true)]).is_err(), "not even then");
        let target = folder.0.join("team");
        clear(&[("app.R", false), ("data/a.csv", true), ("clean.ipynb", false)]).unwrap().copy_into(&team, &target).unwrap();
        assert_eq!(fs::read_to_string(target.join("data/a.csv")).unwrap(), "x");
        let last = &flow.journal().unwrap().recent(1)[0];
        assert_eq!((last.count, last.size, last.what.len()), (3, 14, 3));

        let server = To::new(Kind::Server, "https://connect.example.org");
        let mut parcel = flow.parcel(&server, "Flu");
        parcel.add("app.R", b"1".to_vec(), false).unwrap();
        assert!(parcel.add("data/a.csv", b"x".to_vec(), false).is_err());
        assert!(parcel.add(".Renviron", b"x".to_vec(), true).is_err());
        parcel.made("manifest.json", b"{}".to_vec());
        let packed = parcel.close().map(|files| files.len());
        assert_eq!(packed.deliver(&server), Ok(2));
    }

    #[test]
    fn nothing_goes_anywhere_else_or_unrecorded() {
        let folder = Folder::new("elsewhere");
        let flow = folder.flow();
        let text = flow.text(&agent(), "Flu", vec!["Your message".into()], "hello").unwrap();
        assert!(text.clone().deliver(&To::new(Kind::Agent, "Codex")).is_err());
        assert_eq!(text.deliver(&agent()), Ok("hello".into()));
        // A file is where the folder should be.
        folder.write("blocked", "");
        let flow = Flow::new(Rules::default(), Some(Journal { folder: folder.0.join("blocked") }));
        let refused = flow.text(&agent(), "Flu", vec![], "hello").unwrap().deliver(&agent()).unwrap_err();
        assert!(refused.why.starts_with("Nothing was sent"), "{refused}");
    }

    #[test]
    fn a_witness_hears_what_left_and_what_did_not() {
        #[derive(Default)]
        struct Listener(std::sync::Mutex<Vec<Entry>>);
        impl Witness for Listener {
            fn see(&self, entry: &Entry) {
                self.0.lock().unwrap().push(entry.clone());
            }
        }
        let folder = Folder::new("witness");
        folder.write("blocked", "");
        let listener = Arc::new(Listener::default());
        for (journal, works) in [("journal", true), ("blocked", false)] {
            let flow = Flow::new(Rules::default(), Some(Journal { folder: folder.0.join(journal) })).witnessed(listener.clone());
            let text = flow.text(&agent(), "Flu", vec!["Your message".into()], "hello, password = 'hunter2'").unwrap();
            assert!(listener.0.lock().unwrap().is_empty(), "nothing has left yet");
            assert_eq!(text.deliver(&agent()).is_ok(), works);
            assert!(flow.may(&agent(), "Flu", "data/a.csv").is_err());
            let heard = std::mem::take(&mut *listener.0.lock().unwrap());
            let refused: Vec<bool> = heard.iter().map(|e| e.refused.is_some()).collect();
            assert_eq!(refused, [!works, true]);
            assert!(heard[0].to == "Claude Code" && heard[0].left_out.len() == 1 && !format!("{heard:?}").contains("hunter2"), "{heard:?}");
        }
    }

    #[test]
    fn rules_of_the_organisation_count_everywhere() {
        let folder = Folder::new("rules");
        folder.write("app.R", "1");
        let flow = Flow::new(Rules::default().stricter(&json!({"agents": "never", "team": {"data": "never"}})), None);
        assert_eq!(flow.page(&agent(), "", &folder.0, "app.R").unwrap_err().to_string(), "app.R stays here. Your organisation's rules keep it from agents.");
        assert!(flow.text(&agent(), "", vec![], "hello").is_err());
        assert!(flow.files(&To::new(Kind::Team, "t"), "", &folder.0, &[("a.csv".into(), true)]).is_err());
        let broken = Flow::new(Rules::default().stricter(&json!({"agnets": "never"})), None);
        let why = broken.text(&agent(), "", vec![], "hello").unwrap_err().to_string();
        assert!(why.starts_with("Nothing may leave this computer"), "{why}");
        let here = To::new(Kind::Here, "This computer");
        let download = |flow: &Flow, name: &str| flow.others(&here, "Flu", &[(name.to_owned(), 3)], true, |_| true).map(drop).map_err(|r| r.why);
        assert!(download(&broken, "a.R").unwrap_err().starts_with("Nothing may be downloaded"));
        assert_eq!(download(&Flow::default(), "a.csv"), Ok(()));
        assert_eq!(download(&Flow::default(), ".env").unwrap_err(), ".env holds passwords or keys. Those stay where they are.");
        let strict = Flow::new(Rules::default().stricter(&json!({"downloads": {"data": "never"}})), None);
        assert_eq!(download(&strict, "a.csv").unwrap_err(), "a.csv stays where it is. Your organisation's rules keep it from this computer.");
    }

    #[test]
    fn a_finder_adds_what_patterns_miss() {
        struct Names;
        impl Finder for Names {
            fn find(&self, text: &str) -> Vec<Found> {
                text.match_indices("Ana Lee").map(|(i, n)| Found { at: i..i + n.len(), what: What::Name }).collect()
            }
        }
        let flow = Flow::default().with(Arc::new(Names));
        let text = flow.text(&agent(), "", vec![], "Ana Lee, 831-555-0123").unwrap();
        assert_eq!(text.look(), "[left out], [left out]");
        assert_eq!(text.left_out().len(), 2);
    }
}
