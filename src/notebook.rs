//! Shows a Jupyter notebook as a page of text with code between fences, and turns the page back into a notebook.
//!
//! Cells that stay the same keep every byte in the file, with their results. A cell with other code loses its
//! results, because they would be wrong. The results themselves are not on the page.

use std::collections::HashSet;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use similar::{Algorithm, DiffTag, capture_diff_slices};

use crate::chunks::fence;

/// Stands between two cells with text.
const BREAK: &str = "<!-- next cell -->";

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Kind {
    Text,
    Code,
    /// Goes into the finished document as it is.
    Raw,
}

struct Cell {
    what: (Kind, String),
    /// Its place in the file.
    raw: Range<usize>,
    /// Empty cells with text that follow it. They are not on the page, but stay in the file.
    tail: Vec<Range<usize>>,
}

pub struct Notebook {
    file: String,
    cells: Vec<Cell>,
    /// Empty cells before the first one that is not.
    lead: Vec<Range<usize>>,
    /// Between the brackets of the list of cells.
    list: Range<usize>,
    language: String,
    /// Cells have a name of their own in this version of the format.
    named: bool,
}

#[derive(Deserialize)]
struct Book<'a> {
    #[serde(borrow)]
    cells: &'a RawValue,
    nbformat: u32,
    #[serde(default)]
    nbformat_minor: u32,
    #[serde(default)]
    metadata: Value,
}

pub fn is_notebook(path: &str) -> bool {
    path.to_lowercase().ends_with(".ipynb")
}

/// What a file looks like in the window. Anything but a notebook is returned as it is.
pub fn as_page(path: &str, text: String) -> String {
    if !is_notebook(path) {
        return text;
    }
    Notebook::open(&text).map_or(text, |n| n.page())
}

impl Notebook {
    /// `None` for a file that would not survive being shown as a page.
    pub fn open(file: &str) -> Option<Self> {
        if file.trim().is_empty() {
            return Self::open(&blank("python"));
        }
        let book: Book<'_> = serde_json::from_str(file).ok().filter(|b: &Book<'_>| b.nbformat == 4)?;
        let place = |raw: &RawValue| {
            let start = raw.get().as_ptr() as usize - file.as_ptr() as usize;
            start..start + raw.get().len()
        };
        let list = place(book.cells);
        let meta = &book.metadata;
        let language = [&meta["kernelspec"]["language"], &meta["language_info"]["name"]].into_iter().find_map(Value::as_str).unwrap_or("python").to_lowercase();
        let mut this = Self { file: file.to_owned(), cells: Vec::new(), lead: Vec::new(), list: list.start + 1..list.end - 1, language, named: book.nbformat_minor >= 5 };
        for raw in serde_json::from_str::<Vec<&RawValue>>(book.cells.get()).ok()? {
            let cell: Value = serde_json::from_str(raw.get()).ok()?;
            let kind = match cell["cell_type"].as_str()? {
                "markdown" => Kind::Text,
                "code" => Kind::Code,
                "raw" => Kind::Raw,
                _ => return None,
            };
            let source = match &cell["source"] {
                Value::String(text) => text.clone(),
                Value::Array(lines) => lines.iter().map(|l| l.as_str().unwrap_or_default()).collect(),
                _ => return None,
            };
            let source = source.replace("\r\n", "\n");
            if kind == Kind::Text && source.trim().is_empty() {
                this.cells.last_mut().map_or(&mut this.lead, |c| &mut c.tail).push(place(raw));
            } else {
                this.cells.push(Cell { what: (kind, source), raw: place(raw), tail: Vec::new() });
            }
        }
        // Text can look like code. Then the page would turn into another notebook.
        let safe = this.read(&this.page()).iter().eq(this.cells.iter().map(|c| &c.what));
        safe.then_some(this)
    }

    /// A new notebook for a page that was something else before.
    pub fn from_page(page: &str) -> Self {
        let r = page.contains("```{r}") && !page.contains("```{python}");
        let new = Self::open(&blank(if r { "r" } else { "python" })).expect("a new notebook is a notebook");
        new.with(page)
    }

    /// The same notebook after a page was written to it.
    pub fn with(&self, page: &str) -> Self {
        Self::open(&self.write(page)).unwrap_or_else(|| Self {
            file: self.file.clone(),
            cells: self.cells.iter().map(|c| Cell { what: c.what.clone(), raw: c.raw.clone(), tail: c.tail.clone() }).collect(),
            lead: self.lead.clone(),
            list: self.list.clone(),
            language: self.language.clone(),
            named: self.named,
        })
    }

    pub fn file(&self) -> &str {
        &self.file
    }

    pub fn page(&self) -> String {
        let mut blocks: Vec<String> = Vec::new();
        let mut text_before = false;
        for Cell { what: (kind, source), .. } in &self.cells {
            if *kind == Kind::Text {
                if text_before {
                    blocks.push(BREAK.into());
                }
                blocks.push(source.clone());
            } else {
                // Longer than any fence inside.
                let longest = source.lines().filter_map(fence).map(|(n, _)| n + 1).max().unwrap_or(3);
                let ticks = "`".repeat(longest);
                let name = if *kind == Kind::Raw { "raw" } else { &self.language };
                blocks.push(format!("{ticks}{{{name}}}\n{source}\n{ticks}"));
            }
            text_before = *kind == Kind::Text;
        }
        let mut page = blocks.join("\n\n");
        if !page.is_empty() {
            page.push('\n');
        }
        page
    }

    /// The cells that a page stands for.
    fn read(&self, page: &str) -> Vec<(Kind, String)> {
        let mut lines = Vec::new();
        let mut at = 0;
        for line in page.split_inclusive('\n') {
            lines.push((at, line));
            at += line.len();
        }
        let mut out = Vec::new();
        let mut start = 0;
        let text = |out: &mut Vec<_>, range: Range<usize>| {
            let mut part = &page[range.clone()];
            if range.start > 0 {
                part = part.strip_prefix('\n').unwrap_or(part);
            }
            let gap = if range.end < page.len() { "\n\n" } else { "\n" };
            part = part.strip_suffix(gap).or(part.strip_suffix('\n')).unwrap_or(part);
            if !part.trim().is_empty() {
                out.push((Kind::Text, part.to_owned()));
            }
        };
        let mut i = 0;
        while let Some((at, line)) = lines.get(i).copied() {
            if line.trim_end() == BREAK {
                text(&mut out, start..at);
                start = at + line.len();
            }
            let opens = |line: &str| {
                let (count, rest) = fence(line).filter(|_| line.starts_with('`'))?;
                let name = rest.strip_prefix('{')?.strip_suffix('}')?;
                let kind = if name == self.language { Kind::Code } else { Some(Kind::Raw).filter(|_| name == "raw")? };
                Some((count, kind))
            };
            if let Some((count, kind)) = opens(line) {
                // One that is not closed before the next one opens is only text.
                let next = lines[i + 1..].iter().position(|(_, l)| fence(l).is_some_and(|(n, _)| n >= count && l.starts_with('`')));
                if let Some(end) = next.map(|n| i + 1 + n).filter(|end| fence(lines[*end].1).is_some_and(|(_, rest)| rest.is_empty())) {
                    text(&mut out, start..at);
                    let code = &page[at + line.len()..lines[end].0];
                    out.push((kind, code.strip_suffix('\n').unwrap_or(code).to_owned()));
                    start = lines[end].0 + lines[end].1.len();
                    i = end;
                }
            }
            i += 1;
        }
        text(&mut out, start..page.len());
        out
    }

    /// The file for a page.
    pub fn write(&self, page: &str) -> String {
        let new = self.read(page);
        let old: Vec<(Kind, String)> = self.cells.iter().map(|c| c.what.clone()).collect();
        if new == old {
            return self.file.clone();
        }
        let raw = |place: &Range<usize>| self.file[place.clone()].to_owned();
        let mut out: Vec<String> = self.lead.iter().map(raw).collect();
        let mut names: HashSet<String> = self.cells.iter().filter_map(|c| serde_json::from_str::<Value>(&raw(&c.raw)).ok()?["id"].as_str().map(str::to_owned)).collect();
        for op in capture_diff_slices(Algorithm::Patience, &old, &new) {
            let (before, after) = (op.old_range(), op.new_range());
            for (n, (kind, source)) in new[after.clone()].iter().enumerate() {
                let cell = self.cells[before.clone()].get(n);
                match cell {
                    Some(cell) if op.tag() == DiffTag::Equal => out.push(raw(&cell.raw)),
                    Some(cell) if cell.what.0 == *kind => out.push(changed(&raw(&cell.raw), *kind, source)),
                    _ => out.push(self.fresh(*kind, source, &mut names)),
                }
                out.extend(cell.iter().flat_map(|c| &c.tail).map(raw));
            }
        }
        let list = if out.is_empty() { String::new() } else { format!("\n  {}\n ", out.join(",\n  ")) };
        format!("{}{list}{}", &self.file[..self.list.start], &self.file[self.list.end..])
    }

    fn fresh(&self, kind: Kind, source: &str, names: &mut HashSet<String>) -> String {
        let mut cell = match kind {
            Kind::Text => json!({ "cell_type": "markdown", "metadata": {} }),
            Kind::Raw => json!({ "cell_type": "raw", "metadata": {} }),
            Kind::Code => json!({ "cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [] }),
        };
        if self.named {
            // Made from the text, so that saving twice gives the same file.
            let name = (0..).map(|n| format!("{:x}", md5::compute(format!("{n} {source}")))[..8].to_owned()).find(|n| !names.contains(n)).expect("some name is free");
            names.insert(name.clone());
            cell["id"] = name.into();
        }
        cell["source"] = lines(source);
        pretty(&cell)
    }
}

/// The same cell with another source. Results do not belong to it any more.
fn changed(raw: &str, kind: Kind, source: &str) -> String {
    let mut cell: Value = serde_json::from_str(raw).unwrap_or_default();
    cell["source"] = lines(source);
    if kind == Kind::Code {
        cell["outputs"] = json!([]);
        cell["execution_count"] = Value::Null;
    }
    pretty(&cell)
}

fn lines(source: &str) -> Value {
    source.split_inclusive('\n').collect()
}

/// Set the way Jupyter does it, two levels deep.
fn pretty(cell: &Value) -> String {
    let mut out = Vec::new();
    let mut writer = serde_json::Serializer::with_formatter(&mut out, serde_json::ser::PrettyFormatter::with_indent(b" "));
    cell.serialize(&mut writer).expect("it can be written to memory");
    String::from_utf8(out).expect("it is text").replace('\n', "\n  ")
}

fn blank(language: &str) -> String {
    let kernel = if language == "r" { r#""display_name": "R", "language": "R", "name": "ir""# } else { r#""display_name": "Python 3", "language": "python", "name": "python3""# };
    let kernel = kernel.replace(", ", ",\n   ");
    format!("{{\n \"cells\": [],\n \"metadata\": {{\n  \"kernelspec\": {{\n   {kernel}\n  }}\n }},\n \"nbformat\": 4,\n \"nbformat_minor\": 5\n}}\n")
}

/// Python without what only Jupyter understands. `None` for a cell that is written in something else altogether.
pub fn without_magic(code: &str) -> Option<(String, bool)> {
    if code.trim_start().starts_with("%%") {
        return None;
    }
    let mut any = false;
    let kept: Vec<&str> = code.split('\n').map(|line| {
        let magic = line.starts_with(['%', '!']);
        any |= magic;
        if magic { "" } else { line }
    }).collect();
    Some((kept.join("\n"), any))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOK: &str = r##"{
 "cells": [
  {
   "cell_type": "markdown",
   "id": "aaaa",
   "metadata": {},
   "source": []
  },
  {
   "cell_type": "markdown",
   "id": "bbbb",
   "metadata": {"kept": true},
   "source": [
    "# Flu\n",
    "\n",
    "Text\n"
   ]
  },
  {
   "cell_type": "markdown",
   "id": "cccc",
   "metadata": {},
   "source": "More"
  },
  {
   "cell_type": "code",
   "execution_count": 3,
   "id": "dddd",
   "metadata": {
    "tags": [
     "x"
    ]
   },
   "outputs": [
    {
     "data": {
      "text/plain": [
       "1e-05"
      ],
      "number": 1.0e-05
     },
     "output_type": "execute_result"
    }
   ],
   "source": [
    "x = 1\n",
    "x"
   ]
  },
  {
   "cell_type": "markdown",
   "id": "eeee",
   "metadata": {},
   "source": ["  "]
  },
  {
   "cell_type": "code",
   "execution_count": null,
   "id": "ffff",
   "metadata": {},
   "outputs": [],
   "source": []
  }
 ],
 "metadata": {
  "kernelspec": {
   "display_name": "Python 3",
   "language": "python",
   "name": "python3"
  }
 },
 "nbformat": 4,
 "nbformat_minor": 5
}
"##;

    #[test]
    fn a_notebook_becomes_a_page_and_stays_the_same() {
        let n = Notebook::open(BOOK).unwrap();
        let page = "# Flu\n\nText\n\n\n<!-- next cell -->\n\nMore\n\n```{python}\nx = 1\nx\n```\n\n```{python}\n\n```\n";
        assert_eq!(n.page(), page);
        assert_eq!(n.write(page), BOOK);
        assert_eq!(as_page("a.IPYNB", BOOK.into()), page);
        assert_eq!(as_page("a.json", BOOK.into()), BOOK);
        // Somewhat different spaces around the cells do not matter.
        assert_eq!(n.write(&page.replace("x\n```\n\n", "x\n```\n")), BOOK);
    }

    #[test]
    fn only_what_changes_is_written() {
        let n = Notebook::open(BOOK).unwrap();
        let text = n.write(&n.page().replace("More", "Much more\n\nIndeed"));
        assert_eq!(text, BOOK.replace("\"source\": \"More\"", "\"source\": [\n    \"Much more\\n\",\n    \"\\n\",\n    \"Indeed\"\n   ]"), "nothing else, not even a number, looks different");
        // Other code makes the old results wrong, but the cell stays the same one.
        let text = n.write(&n.page().replace("x = 1", "x = 2"));
        let cells = serde_json::from_str::<Value>(&text).unwrap()["cells"].clone();
        assert_eq!((&cells[3]["id"], &cells[3]["metadata"]["tags"][0], &cells[3]["outputs"], &cells[3]["execution_count"]), (&json!("dddd"), &json!("x"), &json!([]), &Value::Null));
        assert_eq!(cells[3]["source"], json!(["x = 2\n", "x"]));
        assert_eq!(cells.as_array().unwrap().len(), 6, "empty cells are still there");
        // A new cell in between leaves the others alone.
        let text = n.write(&n.page().replace("More\n", "More\n\n```{python}\nprint('new')\n```\n"));
        let cells = serde_json::from_str::<Value>(&text).unwrap()["cells"].clone();
        assert_eq!((&cells[3]["source"][0], &cells[4]["execution_count"]), (&json!("print('new')"), &json!(3)));
        assert_eq!(cells[3]["id"].as_str().unwrap().len(), 8);
        assert_eq!(text, n.write(&n.with(&text_page(&text)).page()), "saving twice gives the same");
        // And one that is taken away is gone.
        let text = n.write("Only this\n");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["cells"].as_array().unwrap().len(), 2, "with the empty one at the top");
    }

    fn text_page(file: &str) -> String {
        Notebook::open(file).unwrap().page()
    }

    fn book(cells: Value) -> String {
        json!({ "cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 2 }).to_string()
    }

    #[test]
    fn odd_cells_survive_or_are_left_alone() {
        let cell = |kind: &str, source: &str| json!({ "cell_type": kind, "metadata": {}, "source": source });
        for cells in [
            json!([]),
            json!([cell("code", "'''\n```\n'''"), cell("raw", "\\newpage"), cell("markdown", "\n\nlots of\n\n\nspace \n\n")]),
            json!([cell("markdown", "```python\nshown\n```"), cell("markdown", "b"), cell("code", "\n\n"), cell("code", " x\n")]),
            json!([cell("markdown", "Not closed:\n```{python}\nx"), cell("code", "y")]),
            json!([cell("markdown", "Windows\r\nlines"), cell("code", "a\r\nb")]),
        ] {
            let file = book(cells.clone());
            let n = Notebook::open(&file).unwrap_or_else(|| panic!("{cells}"));
            assert_eq!(n.write(&n.page()), file);
            let more = n.with(&format!("{}\nThe end\n", n.page()));
            assert_eq!(more.cells.len(), n.cells.len() + usize::from(n.cells.last().is_none_or(|c| c.what.0 != Kind::Text)), "{cells}");
        }
        // These would turn into something else.
        assert!(Notebook::open(&book(json!([cell("markdown", "```{python}\nx\n```")]))).is_none());
        assert!(Notebook::open(&book(json!([cell("markdown", BREAK)]))).is_none());
        assert!(Notebook::open(&book(json!([cell("sound", "")]))).is_none());
        for broken in ["{", "[]", "{\"cells\":[]}", "{\"cells\":[],\"nbformat\":3}", "{\"cells\":3,\"nbformat\":4}", "{\"cells\":[1],\"nbformat\":4}"] {
            assert!(Notebook::open(broken).is_none(), "{broken}");
        }
    }

    #[test]
    fn new_notebooks_start_empty() {
        let n = Notebook::open("").unwrap();
        assert_eq!(n.page(), "");
        let n = n.with("# Hello\n\n```{python}\n1\n```\n");
        assert_eq!(n.page(), "# Hello\n\n```{python}\n1\n```\n");
        assert_eq!(Notebook::from_page("```{r}\n1\n```\n").language, "r");
        assert_eq!(Notebook::from_page("```{r}\n1\n```\n").page(), "```{r}\n1\n```\n");
        assert!(serde_json::from_str::<Value>(n.file()).unwrap()["cells"][1]["id"].is_string());
    }

    #[test]
    fn jupyter_only_lines_are_left_out() {
        assert_eq!(without_magic("%matplotlib inline\nx\n!pip list\ny = 5 % 2"), Some(("\nx\n\ny = 5 % 2".into(), true)));
        assert_eq!(without_magic("x"), Some(("x".into(), false)));
        assert_eq!(without_magic("%%bash\nls"), None);
    }
}
