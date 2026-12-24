//! Finds the statement around the cursor, so that it can be run without selecting it first.

use std::ops::Range;

use crate::session::Language;

/// What matters about a line, with strings and comments out of the way.
#[derive(Default)]
struct Line {
    /// It begins inside brackets or a string.
    inside: bool,
    /// The code on it. Strings are reduced to their quotes.
    code: String,
    /// It ends right after the brackets of `if (…)`, `for (…)`, `while (…)` or `function(…)`.
    awaits_body: bool,
}

/// The lines of the statement at a line, or of the next one if there is nothing on that line.
pub fn at(language: Language, text: &str, line: usize) -> Option<Range<usize>> {
    statements(language, text).into_iter().find(|s| s.end > line)
}

/// The selected code and the line it starts on, counted from 0. `range` is in bytes.
pub fn selected(language: Language, text: &str, range: Range<usize>) -> (String, usize) {
    let line = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    // Selecting from the first word of a line means the whole line.
    let start = if text[line..range.start].trim().is_empty() { line } else { range.start };
    let code = &text[start..range.end];
    let number = text[..start].matches('\n').count();
    let first = code.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let indent = &first[..first.len() - first.trim_start().len()];
    if language == Language::R || indent.is_empty() {
        return (code.to_owned(), number);
    }
    // Python does not accept code that starts out indented, such as part of a function.
    let line = |l: &str| l.strip_prefix(indent).unwrap_or(if l.trim().is_empty() { "" } else { l }).to_owned();
    (code.split('\n').map(line).collect::<Vec<_>>().join("\n"), number)
}

/// The lines of every statement at the top level.
pub fn statements(language: Language, text: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut unfinished = false;
    let mut decorating = false;
    for (i, line) in read(language, text).iter().enumerate() {
        let code = line.code.trim_end();
        if code.trim().is_empty() && !line.inside {
            continue;
        }
        let first_word = code.split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or_default();
        let belongs = match language {
            Language::Python => code.starts_with([' ', '\t']) || matches!(first_word, "else" | "elif" | "except" | "finally"),
            Language::R => false,
        };
        match out.last_mut() {
            Some(last) if line.inside || unfinished || belongs => last.end = i + 1,
            _ => out.push(i..i + 1),
        }
        unfinished = match language {
            Language::Python => {
                // A decorator belongs to the definition below it.
                decorating = if line.inside { decorating } else { code.starts_with('@') };
                decorating || code.ends_with('\\')
            }
            Language::R => {
                let last_word = code.rsplit(|c: char| !c.is_alphanumeric() && c != '_' && c != '.').next().unwrap_or_default();
                line.awaits_body
                    || code.ends_with(['+', '-', '*', '/', '^', '=', '~', ',', '<', '>', '&', '|', '!', '?', ':', '$', '@', '%'])
                    || matches!(last_word, "else" | "repeat" | "in" | "function")
            }
        };
    }
    out
}

fn read(language: Language, text: &str) -> Vec<Line> {
    let r = language == Language::R;
    let mut lines = vec![Line::default()];
    // For every open bracket: whether a body has to follow once it closes.
    let mut brackets: Vec<bool> = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let line = lines.last_mut().expect("there is always a line");
        let word_before = || line.code.trim_end().rsplit(|c: char| !c.is_alphanumeric() && c != '_' && c != '.').next().unwrap_or_default();
        let mut taken = c.len_utf8();
        match c {
            '\n' => {
                let inside = !brackets.is_empty();
                lines.push(Line { inside, ..Default::default() });
            }
            '#' => taken = rest.find('\n').unwrap_or(rest.len()),
            '"' | '\'' | '`' if r || c != '`' => {
                let raw = matches!(word_before(), "r" | "R") && line.code.ends_with(['r', 'R']);
                taken = if r && raw { raw_string(rest) } else { string(rest, c, r) };
                line.code.push(c);
                line.code.push(c);
                line.awaits_body = false;
                for _ in rest[..taken].matches('\n') {
                    lines.push(Line { inside: true, ..Default::default() });
                }
                // Something has to show that the last line of a long string is not empty.
                lines.last_mut().expect("there is always a line").code.push(c);
            }
            _ => {
                if matches!(c, '(' | '[' | '{') {
                    let control = r && c == '(' && (matches!(word_before(), "if" | "for" | "while" | "function") || line.code.ends_with('\\'));
                    brackets.push(control);
                }
                if !c.is_whitespace() {
                    line.awaits_body = matches!(c, ')' | ']' | '}') && brackets.pop().unwrap_or(false);
                }
                line.code.push(c);
            }
        }
        rest = &rest[taken..];
    }
    lines
}

/// The length of the string at the start of the text, quotes included.
fn string(text: &str, quote: char, over_lines: bool) -> usize {
    let triple: String = [quote; 3].iter().collect();
    let long = !over_lines && text.starts_with(&triple);
    let open = if long { 3 } else { 1 };
    let mut escaped = false;
    for (i, c) in text.char_indices().skip(open) {
        match c {
            _ if escaped => escaped = false,
            '\\' if quote != '`' => escaped = true,
            // An ordinary Python string that is never closed ends with its line.
            '\n' if !long && !over_lines => return i,
            _ if long && text[i..].starts_with(&triple) => return i + 3,
            _ if !long && c == quote => return i + 1,
            _ => {}
        }
    }
    text.len()
}

/// The length of what follows the `r` in an R string such as `r"--(…)--"`.
fn raw_string(text: &str) -> usize {
    let quote = &text[..1];
    let dashes = text[1..].bytes().take_while(|b| *b == b'-').count();
    let close = match text[1 + dashes..].chars().next() {
        Some('(') => ')',
        Some('[') => ']',
        Some('{') => '}',
        _ => return string(text, quote.chars().next().unwrap_or('"'), true),
    };
    let end = format!("{close}{}{quote}", "-".repeat(dashes));
    text.find(&end).map_or(text.len(), |i| i + end.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line of the text carries the number of the statement it should belong to, or `.`.
    fn check(language: Language, marked: &str) {
        let marked: Vec<&str> = marked.lines().collect();
        let text = marked.iter().map(|l| l.get(2..).unwrap_or("")).collect::<Vec<_>>().join("\n");
        let found = statements(language, &text);
        for (i, line) in marked.iter().enumerate() {
            let expected = line.as_bytes()[0];
            let got = found.iter().position(|s| s.contains(&i)).map_or(b'.', |n| b'1' + n as u8);
            assert_eq!(got as char, expected as char, "line {}: {:?} in {found:?}", i + 1, &line[1..]);
        }
    }

    #[test]
    fn python_statements() {
        check(
            Language::Python,
            "\
. # a comment
1 import os
.
2 @decorator(
2     1)
2 @other
2 def f(a,
2       b):
2     x = '# not a comment ('
2
2     # inside
2     return a
.
. # between
3 if f(1, 2):
3     pass
3 elif x:
3     pass
3 else:
3     pass
4 text = \"\"\"one
4 two ( ' \"
4 \"\"\"
5 y = 1 + \\
5   2
6 z = 'it\\'s' ; w = [
6 1,
6 # note )
6 ]
7 elsewhere = 1
8 bad = 'never closed (
9 print(z)",
        );
    }

    #[test]
    fn r_statements() {
        check(
            Language::R,
            "\
. # a comment
1 library(stats)
2 fit <- lm(mpg ~ wt,
2           data = mtcars)
.
3 mtcars |>
3   subset(cyl == 4) |>
3   # why
3   head()
4 f <- function(a, b)
4 {
4   a + b
4 }
5 if (x) {
5   1
5 } else {
5   2
5 }
6 for (i in 1:3)
6   print(i)
7 path <- r\"(C:\\temp\\)\"
8 s <- \"two
8 lines ( \"
9 `odd name (` <- 5",
        );
        check(Language::R, "1 x <-\n1\n1   5\n2 g <- \\(x)\n2   x\n3 a %in%\n3   b\n4 y <- (1)\n5 z");
    }

    #[test]
    fn the_cursor_finds_its_statement_or_the_next() {
        let text = "a = 1\n\n# note\ndef f():\n    pass\n\n";
        assert_eq!(at(Language::Python, text, 0), Some(0..1));
        assert_eq!(at(Language::Python, text, 1), Some(3..5));
        assert_eq!(at(Language::Python, text, 4), Some(3..5));
        assert_eq!(at(Language::Python, text, 5), None);
        assert_eq!(at(Language::R, "", 0), None);
    }

    #[test]
    fn a_selection_inside_a_block_can_run_by_itself() {
        let text = "def f():\n    a = 1\n\n    if a:\n        b = 2\n";
        let from = |word: &str| text.find(word).unwrap();
        assert_eq!(selected(Language::Python, text, from("a = 1")..text.len()), ("a = 1\n\nif a:\n    b = 2\n".into(), 1));
        assert_eq!(selected(Language::Python, text, from("1")..from("1") + 1), ("1".into(), 1));
        assert_eq!(selected(Language::R, text, from("b = 2")..from("b = 2") + 5), ("        b = 2".into(), 4));
    }

    #[test]
    fn unfinished_or_odd_code_is_no_problem() {
        for text in ["(((", ")))", "'", "\"\"\"", "r\"(", "r\"---", "`", "\\", "é('ü", "@", "%", "日本 <- r\"[x"] {
            statements(Language::R, text);
            statements(Language::Python, text);
        }
    }
}
