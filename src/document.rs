//! An open file. Loading and saving happen elsewhere; this keeps the contents faithful.

use std::ops::Range;

use crate::desk::Unsaved;
use crate::machine::{Machine, Stamp};
use crate::notebook::{Notebook, is_notebook};

pub struct Document {
    pub id: u64,
    /// What it is called while it has no name.
    pub number: usize,
    pub machine: Machine,
    pub path: Option<String>,
    /// Always uses `\n` internally. The file's own line endings are restored on save.
    pub text: String,
    /// Goes up with every change, so others can tell when to refresh.
    pub version: u64,
    saved: String,
    pub crlf: bool,
    saved_crlf: bool,
    bom: bool,
    /// The file behind a page that is a notebook. `text` is only what can be read of it.
    notebook: Option<Notebook>,
    pub stamp: Option<Stamp>,
    pub dirty: bool,
    pub saving: bool,
    /// Selection in characters, updated every frame.
    pub cursor: Range<usize>,
    /// Select and scroll to this range on the next frame.
    pub jump: Option<Range<usize>>,
    /// Also move the keyboard there.
    pub focus: bool,
    /// Scroll no further than needed, instead of putting it in the middle.
    pub gentle: bool,
    /// It is on show twice, and the keyboard is in the second one.
    pub second: bool,
    /// Which of its two views show Markdown as a finished page.
    pub reading: [bool; 2],
}

impl Document {
    pub fn untitled(id: u64, machine: Machine) -> Self {
        let crlf = cfg!(windows) && machine.is_local();
        Self {
            id,
            number: 1,
            crlf,
            saved_crlf: crlf,
            machine,
            path: None,
            text: String::new(),
            version: 0,
            saved: String::new(),
            bom: false,
            notebook: None,
            stamp: None,
            dirty: false,
            saving: false,
            cursor: 0..0,
            jump: None,
            focus: false,
            gentle: false,
            second: false,
            reading: [false; 2],
        }
    }

    pub fn load(id: u64, machine: Machine, path: String, bytes: Vec<u8>, stamp: Stamp) -> Result<Self, String> {
        let raw = String::from_utf8(bytes).map_err(|_| "it is not UTF-8 text")?;
        if raw.contains('\0') {
            return Err("it looks like a binary file".into());
        }
        let (bom, body) = match raw.strip_prefix('\u{feff}') {
            Some(rest) => (true, rest),
            None => (false, raw.as_str()),
        };
        let crlf = body.matches("\r\n").count() * 2 > body.matches('\n').count();
        let mut text = body.replace("\r\n", "\n");
        let notebook = if is_notebook(&path) { Notebook::open(&text) } else { None };
        if let Some(notebook) = &notebook {
            text = notebook.page();
        }
        Ok(Self {
            notebook,
            path: Some(path),
            saved: text.clone(),
            text,
            crlf,
            saved_crlf: crlf,
            bom,
            stamp: Some(stamp),
            ..Self::untitled(id, machine)
        })
    }

    /// Bring back a page that was never saved. The next save finds out whether the file has changed since.
    pub fn restore(id: u64, kept: Unsaved) -> Self {
        // What was on a server comes back as a page without a place, because nobody is connected yet.
        let here = kept.server.is_none();
        let mut doc = Self {
            path: kept.path.filter(|_| here),
            text: kept.text,
            notebook: kept.notebook.and_then(|n| Notebook::open(&n)),
            saved: if here { kept.base } else { String::new() },
            saved_crlf: kept.crlf,
            bom: kept.bom,
            stamp: kept.stamp.filter(|_| here),
            ..Self::untitled(id, Machine::Local)
        };
        doc.crlf = kept.crlf;
        doc.touch();
        doc
    }

    /// Everything that is needed to bring it back.
    pub fn unsaved(&self) -> Unsaved {
        Unsaved {
            path: self.path.clone(),
            server: self.machine.host().filter(|_| self.path.is_some()).map(str::to_owned),
            text: self.text.clone(),
            base: self.saved.clone(),
            crlf: self.crlf,
            bom: self.bom,
            stamp: self.stamp.clone(),
            notebook: self.notebook.as_ref().map(|n| n.file().to_owned()),
        }
    }

    /// The exact bytes to write to disk.
    pub fn encode(&self) -> Vec<u8> {
        match &self.notebook {
            Some(notebook) => bytes(&notebook.write(&self.text), self.crlf, self.bom),
            None => bytes(&self.text, self.crlf, self.bom),
        }
    }

    /// The same under another name, which can make it a notebook, or a text again.
    pub fn encode_as(&self, path: &str) -> Vec<u8> {
        match (&self.notebook, is_notebook(path)) {
            (Some(_), false) => bytes(&self.text, self.crlf, self.bom),
            (None, true) if self.is_page() => bytes(Notebook::from_page(&self.text).file(), self.crlf, self.bom),
            _ => self.encode(),
        }
    }

    /// Whether this is anything but the insides of a notebook, which some of them have to be shown as.
    fn is_page(&self) -> bool {
        !self.text.trim_start().starts_with('{')
    }

    /// Whether the view that commands are about is a finished page.
    pub fn is_read(&self) -> bool {
        self.reading[usize::from(self.second)]
    }

    pub fn is_notebook(&self) -> bool {
        self.notebook.is_some()
    }

    /// It is saved under this name from now on.
    pub fn rename(&mut self, path: String) {
        match (&self.notebook, is_notebook(&path)) {
            (Some(_), false) => self.notebook = None,
            (None, true) if self.is_page() => self.notebook = Some(Notebook::from_page(&self.text)),
            _ => {}
        }
        self.path = Some(path);
        self.version += 1;
    }

    /// The text on disk, as far as we know.
    pub fn saved_text(&self) -> &str {
        &self.saved
    }

    pub fn bom(&self) -> bool {
        self.bom
    }

    /// Record a finished save. The text may have changed again while it was being written.
    pub fn saved(&mut self, text: String, crlf: bool, stamp: Stamp) {
        self.notebook = self.notebook.take().map(|n| n.with(&text));
        self.saved = text;
        self.saved_crlf = crlf;
        self.stamp = Some(stamp);
        self.dirty = self.text != self.saved || self.crlf != self.saved_crlf;
    }

    /// The text of the file, as it was opened or saved the last time.
    pub fn on_disk(&self) -> &str {
        &self.saved
    }

    pub fn title(&self) -> String {
        match &self.path {
            Some(p) => file_name(p).to_owned(),
            None => format!("Untitled {}", self.number),
        }
    }

    pub fn extension(&self) -> String {
        let title = self.title();
        title.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
    }

    pub fn touch(&mut self) {
        self.version += 1;
        self.dirty = self.text != self.saved || self.crlf != self.saved_crlf;
    }
}

/// Text the way a file holds it.
pub fn bytes(text: &str, crlf: bool, bom: bool) -> Vec<u8> {
    let mut out = String::with_capacity(text.len() + 3);
    if bom {
        out.push('\u{feff}');
    }
    if crlf {
        out.push_str(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
    } else {
        out.push_str(text);
    }
    out.into_bytes()
}

/// The last part of a path from any system.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The part after the last dot, in small letters.
pub fn ending(path: &str) -> String {
    file_name(path).rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(bytes: &[u8]) -> Result<Document, String> {
        Document::load(1, Machine::Local, "a/b.RS".into(), bytes.to_vec(), "1".into())
    }

    #[test]
    fn keeps_line_endings_and_bom() {
        for bytes in ["a\r\nb\r\n", "a\nb\n", "\u{feff}a\r\nb", ""] {
            let d = doc(bytes.as_bytes()).unwrap();
            assert!(!d.text.contains('\r') && !d.text.contains('\u{feff}'));
            assert_eq!(d.encode(), bytes.as_bytes());
        }
    }

    #[test]
    fn notebooks_are_pages_in_the_window_only() {
        let load = |path: &str, text: &str| Document::load(1, Machine::Local, path.into(), text.into(), "1".into()).unwrap();
        let file = "{\"cells\":[{\"cell_type\":\"code\",\"metadata\":{},\"outputs\":[1],\"source\":\"x\"}],\r\n\"nbformat\":4}\r\n";
        let mut d = load("a.ipynb", file);
        assert_eq!((d.text.as_str(), d.dirty, d.is_notebook()), ("```{python}\nx\n```\n", false, true));
        assert_eq!(d.encode(), file.as_bytes());
        d.text = d.text.replace('x', "y");
        d.touch();
        // Work that was not saved comes back as the same notebook.
        let back = Document::restore(2, d.unsaved());
        assert!(back.dirty && back.encode() == d.encode());
        let written = String::from_utf8(d.encode()).unwrap();
        assert!(written.contains("\"y\"") && written.contains("\"outputs\": []") && written.ends_with("\r\n\"nbformat\":4}\r\n"));
        d.saved(d.text.clone(), d.crlf, "2".into());
        assert!(!d.dirty && d.encode() == written.as_bytes());
        // Another name can make it a text, and a text a notebook.
        assert_eq!(d.encode_as("b.md"), b"```{python}\r\ny\r\n```\r\n");
        d.rename("b.md".into());
        assert!(!d.is_notebook());
        assert!(d.encode_as("c.ipynb").starts_with(b"{\r\n \"cells\""));
        d.rename("c.ipynb".into());
        assert!(d.is_notebook());
        // What cannot be shown as a page is shown as it is.
        let d = load("old.ipynb", "{\"nbformat\":3}");
        assert_eq!((d.text.as_str(), d.encode_as("new.ipynb").as_slice()), ("{\"nbformat\":3}", &b"{\"nbformat\":3}"[..]));
        assert_eq!(load("new.ipynb", "").text, "");
    }

    #[test]
    fn refuses_binary_files() {
        assert!(doc(&[0xff, 0xfe, 0, 1]).is_err());
        assert!(doc(b"abc\0def").is_err());
    }

    #[test]
    fn dirty_follows_the_saved_text() {
        let mut d = doc(b"abc").unwrap();
        assert_eq!((d.title().as_str(), d.extension().as_str()), ("b.RS", "rs"));
        d.text.push('d');
        d.touch();
        assert!(d.dirty);
        d.text.pop();
        d.touch();
        assert!(!d.dirty);
        // Typing while a save is in progress must leave the document unsaved.
        d.text.push('x');
        d.touch();
        d.saved("abc".into(), d.crlf, "2".into());
        assert!(d.dirty);
        d.text.pop();
        d.touch();
        assert!(!d.dirty);
        d.crlf ^= true;
        d.touch();
        assert!(d.dirty, "new line endings need saving too");
    }
}
