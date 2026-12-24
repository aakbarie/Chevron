//! Pure text-editing operations. They know nothing about the UI, so they are easy to test.
//!
//! Selections are measured in characters (like egui's cursors), not bytes.

use std::ops::Range;

/// The text after an edit is changed in place; this is where the selection should end up.
pub type Selection = Range<usize>;

pub const INDENT: &str = "    ";

pub fn byte_of(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map_or(text.len(), |(b, _)| b)
}

fn line_start(text: &str, byte: usize) -> usize {
    text[..byte].rfind('\n').map_or(0, |i| i + 1)
}

/// Character index of the first character on a (zero-based) line, clamped to the last line.
pub fn char_of_line(text: &str, line: usize) -> usize {
    let mut start = 0;
    let mut seen = 0;
    for (i, c) in text.chars().enumerate() {
        if seen == line {
            break;
        }
        if c == '\n' {
            seen += 1;
            start = i + 1;
        }
    }
    start
}

/// Zero-based (line, column) of a character index.
pub fn line_col(text: &str, char_idx: usize) -> (usize, usize) {
    let (mut line, mut col) = (0, 0);
    for c in text.chars().take(char_idx) {
        if c == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Files that already indent with tabs keep using tabs.
fn indent_unit(text: &str) -> &'static str {
    if text.lines().any(|l| l.starts_with('\t')) {
        "\t"
    } else {
        INDENT
    }
}

/// Enter: start a new line with the same indentation, one level deeper after an opening bracket.
pub fn newline(text: &mut String, sel: Selection) -> Selection {
    let unit = indent_unit(text);
    let (start, end) = (byte_of(text, sel.start), byte_of(text, sel.end));
    let before = &text[line_start(text, start)..start];
    let base: String = before
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let opener = before.trim_end().chars().last();
    let mut insert = format!("\n{base}");
    if matches!(opener, Some('{' | '(' | '[' | ':')) {
        insert.push_str(unit);
    }
    let cursor = sel.start + insert.chars().count();
    let closes = matches!(
        (opener, text[end..].chars().next()),
        (Some('{'), Some('}')) | (Some('('), Some(')')) | (Some('['), Some(']'))
    );
    if closes {
        insert.push('\n');
        insert.push_str(&base);
    }
    text.replace_range(start..end, &insert);
    cursor..cursor
}

/// Tab: insert spaces to the next tab stop, or indent every selected line.
pub fn tab(text: &mut String, sel: Selection) -> Selection {
    let unit = indent_unit(text);
    let (start, end) = (byte_of(text, sel.start), byte_of(text, sel.end));
    if text[start..end].contains('\n') {
        return map_lines(text, sel, |line| {
            if line.trim().is_empty() {
                line.to_owned()
            } else {
                format!("{unit}{line}")
            }
        });
    }
    let insert = if unit == "\t" {
        "\t".to_owned()
    } else {
        let col = text[line_start(text, start)..start].chars().count();
        " ".repeat(INDENT.len() - col % INDENT.len())
    };
    text.replace_range(start..end, &insert);
    let cursor = sel.start + insert.len();
    cursor..cursor
}

/// Shift+Tab: remove one level of indentation from every selected line.
pub fn outdent(text: &mut String, sel: Selection) -> Selection {
    map_lines(text, sel, |line| {
        if let Some(rest) = line.strip_prefix('\t') {
            return rest.to_owned();
        }
        let spaces = line.chars().take(INDENT.len()).take_while(|c| *c == ' ');
        line[spaces.count()..].to_owned()
    })
}

/// Ctrl+/: comment the selected lines out, or back in if they all are commented already.
pub fn toggle_comment(text: &mut String, sel: Selection, marker: &str) -> Selection {
    let (from, to) = line_span(text, &sel);
    let full = |l: &&str| !l.trim().is_empty();
    let all = text[from..to]
        .split('\n')
        .filter(full)
        .all(|l| l.trim_start().starts_with(marker));
    let depth = text[from..to]
        .split('\n')
        .filter(full)
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    map_lines(text, sel, |line| {
        if line.trim().is_empty() {
            line.to_owned()
        } else if all {
            let at = line.len() - line.trim_start().len();
            let rest = &line[at + marker.len()..];
            format!("{}{}", &line[..at], rest.strip_prefix(' ').unwrap_or(rest))
        } else if line.is_char_boundary(depth) {
            format!("{}{marker} {}", &line[..depth], &line[depth..])
        } else {
            format!("{marker} {line}")
        }
    })
}

/// Bytes covering every whole line touched by the selection, without the final newline.
fn line_span(text: &str, sel: &Selection) -> (usize, usize) {
    let (start, mut end) = (byte_of(text, sel.start), byte_of(text, sel.end));
    // A selection that stops at the very start of a line does not include that line.
    if end > start && text[..end].ends_with('\n') {
        end -= 1;
    }
    let to = text[end..].find('\n').map_or(text.len(), |i| end + i);
    (line_start(text, start), to)
}

fn map_lines(text: &mut String, sel: Selection, f: impl Fn(&str) -> String) -> Selection {
    let (from, to) = line_span(text, &sel);
    let old = text[from..to].to_owned();
    let lines: Vec<String> = old.split('\n').map(f).collect();
    let new = lines.join("\n");
    let from_char = text[..from].chars().count();
    text.replace_range(from..to, &new);
    if sel.is_empty() {
        // Keep the cursor next to the same character.
        let delta = new.chars().count() as isize - old.chars().count() as isize;
        let at = (sel.start as isize + delta).max(from_char as isize) as usize;
        at..at
    } else {
        from_char..from_char + new.chars().count()
    }
}

/// A search hit: a (zero-based) line and the characters it covers on that line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub line: usize,
    pub cols: Range<usize>,
    pub chars: Range<usize>,
}

/// The name in a link that is still being typed, such as `[[Wea`: from the brackets up to the cursor.
pub fn open_link(text: &str, cursor: usize) -> Option<Selection> {
    let end = byte_of(text, cursor);
    let from = line_start(text, end);
    let start = from + text[from..end].rfind("[[")? + 2;
    let name = &text[start..end];
    (!name.contains("]]")).then(|| cursor - name.chars().count()..cursor)
}

/// Finish that link. Returns the cursor, after the closing brackets.
pub fn finish_link(text: &mut String, open: Selection, name: &str) -> Selection {
    let (start, end) = (byte_of(text, open.start), byte_of(text, open.end));
    let end = if text[end..].starts_with("]]") { end + 2 } else { end };
    text.replace_range(start..end, &format!("{name}]]"));
    let at = open.start + name.chars().count() + 2;
    at..at
}

/// Score a fuzzy match: `None` if the query's letters do not appear in order. Higher is better.
pub fn fuzzy(query: &str, candidate: &str) -> Option<i32> {
    let mut wanted = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .peekable();
    let mut score = 0;
    let mut run = 0;
    let mut prev = '/';
    for c in candidate.chars() {
        let Some(want) = wanted.peek() else { break };
        if c.to_lowercase().next() == Some(*want) {
            run += 1;
            score += run * 2;
            if !prev.is_alphanumeric() {
                score += 8;
            }
            wanted.next();
        } else {
            run = 0;
        }
        prev = c;
    }
    if wanted.peek().is_some() {
        return None;
    }
    Some(score * 4 - candidate.chars().count() as i32 / 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_finished_where_it_was_started() {
        let finish = |text: &str, cursor: usize| {
            let mut text = text.to_owned();
            let open = open_link(&text, cursor)?;
            let cursor = finish_link(&mut text, open, "Té x");
            Some((text, cursor.start))
        };
        assert_eq!(finish("é [[we", 6), Some(("é [[Té x]]".into(), 10)));
        assert_eq!(finish("[[we]] b", 4), Some(("[[Té x]] b".into(), 8)));
        assert_eq!(finish("[[a]] [[", 8), Some(("[[a]] [[Té x]]".into(), 14)));
        for (text, cursor) in [("[[a]] b", 6), ("[[\na", 4), ("[a", 2), ("", 0)] {
            assert_eq!(finish(text, cursor), None, "{text:?}");
        }
    }

    fn edit(src: &str, sel: Selection, f: impl Fn(&mut String, Selection) -> Selection) -> (String, Selection) {
        let mut text = src.to_owned();
        let sel = f(&mut text, sel);
        (text, sel)
    }

    #[test]
    fn newline_keeps_and_deepens_indent() {
        assert_eq!(edit("  a", 3..3, newline), ("  a\n  ".into(), 6..6));
        assert_eq!(edit("fn a() {}", 8..8, newline), ("fn a() {\n    \n}".into(), 13..13));
        assert_eq!(edit("\tif x:", 6..6, newline), ("\tif x:\n\t\t".into(), 9..9));
    }

    #[test]
    fn newline_replaces_a_unicode_selection() {
        assert_eq!(edit("héllo wörld", 5..11, newline), ("héllo\n".into(), 6..6));
    }

    #[test]
    fn tab_aligns_to_stop_or_indents_lines() {
        assert_eq!(edit("ab", 2..2, tab), ("ab  ".into(), 4..4));
        assert_eq!(edit("a\n\nb\nc", 0..4, tab), ("    a\n\n    b\nc".into(), 0..12));
    }

    #[test]
    fn a_selection_ending_at_a_line_start_leaves_that_line_alone() {
        assert_eq!(edit("a\nb\n", 0..2, tab).0, "    a\nb\n");
    }

    #[test]
    fn outdent_undoes_indent() {
        assert_eq!(edit("    a\n  b\n\tc", 0..11, outdent).0, "a\nb\nc");
        assert_eq!(edit("    é", 5..5, outdent), ("é".into(), 1..1));
        assert_eq!(edit("x\n    ", 2..2, outdent), ("x\n".into(), 2..2));
    }

    #[test]
    fn comments_toggle_both_ways() {
        let c = |t: &mut String, s| toggle_comment(t, s, "//");
        let (on, sel) = edit("  a\n\n    b", 0..10, c);
        assert_eq!(on, "  // a\n\n  //   b");
        assert_eq!(edit(&on, sel, c).0, "  a\n\n    b");
    }

    #[test]
    fn line_positions_round_trip() {
        let t = "ab\né\n\nz";
        for line in 0..4 {
            assert_eq!(line_col(t, char_of_line(t, line)), (line, 0));
        }
        assert_eq!(line_col(t, char_of_line(t, 99)).0, 3);
    }

    #[test]
    fn fuzzy_prefers_word_starts() {
        assert!(fuzzy("xyz", "main.rs").is_none());
        assert!(fuzzy("mr", "main.rs") > fuzzy("mr", "xmxrxxx"));
    }
}
