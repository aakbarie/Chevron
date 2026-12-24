//! Finds the pieces of code in reports and notebooks, and in scripts that are divided by lines such as `# %%`.

use std::ops::Range;

use crate::session::Language;

#[derive(Clone, PartialEq, Debug)]
pub struct Chunk {
    /// `None` for a language that does not run here.
    pub language: Option<Language>,
    /// The line that opens it. All lines are counted from 0.
    pub head: usize,
    /// The lines of code.
    pub lines: Range<usize>,
    /// Its options say that it does not run together with the rest.
    pub off: bool,
}

/// Files that are prose with code in between.
pub fn is_report(ending: &str) -> bool {
    matches!(ending, "qmd" | "rmd" | "ipynb")
}

pub fn find(ending: &str, text: &str) -> Vec<Chunk> {
    if is_report(ending) {
        return fenced(text);
    }
    Language::of(ending).map_or(Vec::new(), |language| cells(language, text))
}

/// The chunk at a line, or else the next one, or else the last one.
pub fn near(chunks: &[Chunk], line: usize) -> Option<&Chunk> {
    let runs = || chunks.iter().filter(|c| c.language.is_some());
    runs().find(|c| c.lines.end >= line.max(c.head)).or_else(|| runs().last())
}

/// The text with only these lines, so that all of them keep their numbers.
pub fn only(text: &str, lines: &Range<usize>) -> String {
    text.split('\n').take(lines.end).enumerate().map(|(i, line)| if lines.contains(&i) { line } else { "" }).collect::<Vec<_>>().join("\n")
}

/// How many backticks a line starts with, if it opens or closes a block, and what follows them.
pub fn fence(line: &str) -> Option<(usize, &str)> {
    let line = line.trim_start();
    let count = line.bytes().take_while(|b| *b == b'`').count();
    (count >= 3).then(|| (count, line[count..].trim()))
}

fn fenced(text: &str) -> Vec<Chunk> {
    let lines: Vec<&str> = text.split('\n').collect();
    let everything_off = asks_not_to_run(&lines);
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some((count, rest)) = fence(lines[i]) else {
            i += 1;
            continue;
        };
        let end = (i + 1..lines.len()).find(|j| fence(lines[*j]).is_some_and(|(n, rest)| n >= count && rest.is_empty()));
        // One that is still being typed ends with the page.
        let end = end.unwrap_or(lines.len());
        // Two braces show a chunk without running it.
        if let Some(options) = rest.strip_prefix('{').filter(|r| !r.starts_with(['{', '=', '.'])).and_then(|r| r.strip_suffix('}')) {
            let name = options.split([' ', ',']).next().unwrap_or_default();
            let language = match name.to_lowercase().as_str() {
                "r" => Some(Language::R),
                "python" => Some(Language::Python),
                _ => None,
            };
            let off = says_no(options, '=') || everything_off && !lines[i + 1..end].iter().any(|l| option(l).is_some_and(|o| o.starts_with("eval") && !says_no(o, ':')));
            let off = off || lines[i + 1..end].iter().map_while(|l| option(l)).any(|o| says_no(o, ':'));
            out.push(Chunk { language, head: i, lines: i + 1..end, off });
        }
        i = end + 1;
    }
    out
}

/// What follows `#|` at the top of a chunk.
fn option(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("#|").map(str::trim)
}

/// Whether options such as `r, eval=FALSE` or `eval: false` switch the code off.
fn says_no(options: &str, sign: char) -> bool {
    options.split(',').filter_map(|o| o.rsplit_once(sign)).any(|(name, value)| {
        name.split_whitespace().next_back() == Some("eval") && matches!(value.trim(), "FALSE" | "F" | "False" | "false")
    })
}

/// Whether the block at the top of a report switches all code off.
fn asks_not_to_run(lines: &[&str]) -> bool {
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return false;
    }
    let mut within = false;
    lines[1..].iter().take_while(|l| l.trim_end() != "---").any(|line| {
        if !line.starts_with(' ') {
            within = line.trim_end() == "execute:";
        }
        within && says_no(line, ':')
    })
}

fn cells(language: Language, text: &str) -> Vec<Chunk> {
    let marks = |line: &str| line.strip_prefix('#').is_some_and(|l| l.trim_start().starts_with("%%") || l.trim_start().starts_with("In["));
    let count = text.split('\n').count();
    let heads: Vec<usize> = text.split('\n').enumerate().filter(|(_, l)| marks(l)).map(|(i, _)| i).collect();
    let Some(first) = heads.first().copied() else { return Vec::new() };
    let mut out = Vec::new();
    if text.split('\n').take(first).any(|l| !l.trim().is_empty()) {
        out.push(Chunk { language: Some(language), head: 0, lines: 0..first, off: false });
    }
    for (i, head) in heads.iter().enumerate() {
        out.push(Chunk { language: Some(language), head: *head, lines: head + 1..heads.get(i + 1).copied().unwrap_or(count), off: false });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "---\ntitle: Flu\n---\n\nText.\n\n```{r load, echo=FALSE}\nx <- 1\ny <- 2\n```\n\n```r\n# only shown\n```\n\n```{python}\n#| eval: false\nx = 1\n```\n\n````{r, eval = FALSE}\n```\n````\n\n```{{r}}\nz\n```\n\n```{mermaid}\nA --> B\n```\n\n```{r}\nlast";

    #[test]
    fn chunks_are_found_and_others_are_not() {
        let found: Vec<_> = find("qmd", REPORT).into_iter().map(|c| (c.language, c.head, c.lines, c.off)).collect();
        let (r, python) = (Some(Language::R), Some(Language::Python));
        assert_eq!(found, [(r, 6, 7..9, false), (python, 15, 16..18, true), (r, 20, 21..22, true), (None, 28, 29..30, false), (r, 32, 33..34, false)]);
        assert!(find("md", REPORT).is_empty());
        let off = "---\nformat: html\nexecute:\n  echo: true\n  eval: false\n---\n```{r}\n1\n```\n```{r}\n#| eval: true\n2\n```";
        assert_eq!(find("rmd", off).iter().map(|c| c.off).collect::<Vec<_>>(), [true, false]);
        assert!(!find("rmd", "---\neval: false\n---\n```{r}\n1\n```")[0].off, "that belongs to something else");
        for odd in ["", "```", "```{", "```{}", "```{r", "```{r}", "```{r}\n```", "---", "---\nexecute:"] {
            for chunk in find("qmd", odd) {
                only(odd, &chunk.lines);
            }
        }
    }

    #[test]
    fn the_nearest_chunk_runs() {
        let chunks = find("qmd", REPORT);
        let at = |line| near(&chunks, line).unwrap().head;
        assert_eq!([0, 6, 8, 9, 10, 16, 23, 30, 33, 99].map(at), [6, 6, 6, 6, 15, 15, 32, 32, 32, 32]);
        assert_eq!(only("a\nb\nc\nd", &(1..3)), "\nb\nc");
        assert!(near(&[], 0).is_none());
    }

    #[test]
    fn scripts_can_be_divided_too() {
        let text = "import a\n# %% first\nx\n#%%\ny\n\n# In[3]:\nz";
        let found: Vec<_> = find("py", text).into_iter().map(|c| (c.head, c.lines)).collect();
        assert_eq!(found, [(0, 0..1), (1, 2..3), (3, 4..6), (6, 7..8)]);
        assert_eq!(find("r", "# %%\n1").len(), 1);
        assert!(find("py", "x = 5 # %%\n# 100 %%").is_empty());
        assert!(find("rs", "# %%").is_empty());
    }
}
