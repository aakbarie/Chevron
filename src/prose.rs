//! Sets Markdown like a page: real headings, body text in a serif, code in a monospace.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Body,
    Bold,
    /// The symbols that mark something up, such as `##` and `**`.
    Mark,
    /// Level 1 to 6.
    Heading(u8),
    Code,
    /// The line above or below a block of code.
    Fence,
    /// A tag, or the inside of `[[…]]`.
    Link,
}

/// Split the text into consecutive parts that cover all of it.
pub fn parts(text: &str) -> Vec<(Part, Range<usize>)> {
    let mut out: Vec<(Part, Range<usize>)> = Vec::new();
    let mut push = |part, range: Range<usize>| match out.last_mut() {
        _ if range.is_empty() => {}
        Some((last, r)) if *last == part => r.end = range.end,
        _ => out.push((part, range)),
    };
    // How many backticks close the block.
    let mut fenced = None;
    let mut at = 0;
    // A report starts with its settings.
    if let Some(end) = text.strip_prefix("---\n").and_then(|rest| rest.find("\n---\n")).map(|i| i + 5) {
        push(Part::Fence, 0..4);
        push(Part::Code, 4..end);
        push(Part::Fence, end..end + 4);
        at = end + 4;
    }
    for line in text[at..].split_inclusive('\n') {
        let end = at + line.len();
        let trimmed = line.trim_start();
        let hashes = line.bytes().take_while(|b| *b == b'#').count();
        let fence = crate::chunks::fence(line).filter(|(count, rest)| fenced.is_none_or(|open| *count >= open && rest.is_empty()));
        if let Some((count, _)) = fence {
            fenced = if fenced.is_some() { None } else { Some(count) };
            push(Part::Fence, at..end);
        } else if fenced.is_some() || trimmed.starts_with('|') {
            // Tables only line up when every character is equally wide.
            push(Part::Code, at..end);
        } else if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
            push(Part::Mark, at..at + hashes + 1);
            push(Part::Heading(hashes as u8), at + hashes + 1..end);
        } else {
            inline(line, at, &mut push);
        }
        at = end;
    }
    out
}

fn inline(line: &str, offset: usize, push: &mut impl FnMut(Part, Range<usize>)) {
    let tags = crate::memory::tags(line);
    let mut at = 0;
    while at < line.len() {
        let rest = &line[at..];
        let next = [("**", "**", Part::Bold), ("`", "`", Part::Code), ("[[", "]]", Part::Link)]
            .into_iter()
            .filter_map(|(mark, close, part)| {
                let start = rest.find(mark)?;
                let inner = start + mark.len();
                let length = rest[inner..].find(close).filter(|n| *n > 0)?;
                Some((start, inner, inner + length, mark.len(), part))
            })
            .chain(tags.iter().find(|(_, r)| r.start >= at).map(|(_, r)| (r.start - at, r.start - at, r.end - at, 0, Part::Link)))
            .min_by_key(|(start, ..)| *start);
        let Some((start, inner, end, mark, part)) = next else { break };
        let range = |a: usize, b: usize| offset + at + a..offset + at + b;
        push(Part::Body, range(0, start));
        push(Part::Mark, range(start, inner));
        push(part, range(inner, end));
        push(Part::Mark, range(end, end + mark));
        at += end + mark;
    }
    push(Part::Body, offset + at..offset + line.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(text: &str) -> Vec<(Part, &str)> {
        let parts = parts(text);
        let mut at = 0;
        for (_, r) in &parts {
            assert_eq!(r.start, at, "no gaps or overlaps");
            at = r.end;
        }
        assert_eq!(at, text.len());
        parts.into_iter().map(|(p, r)| (p, &text[r])).collect()
    }

    #[test]
    fn recognises_headings_bold_and_code() {
        use Part::*;
        assert_eq!(
            named("# Té\nA **b** `c`\n"),
            [(Mark, "# "), (Heading(1), "Té\n"), (Body, "A "), (Mark, "**"), (Bold, "b"), (Mark, "**"), (Body, " "), (Mark, "`"), (Code, "c"), (Mark, "`"), (Body, "\n")]
        );
        assert_eq!(named("```\n# x\n```\ny"), [(Fence, "```\n"), (Code, "# x\n"), (Fence, "```\n"), (Body, "y")]);
        assert_eq!(named("````\n```\n````\ny"), [(Fence, "````\n"), (Code, "```\n"), (Fence, "````\n"), (Body, "y")]);
        assert_eq!(named("---\n# a: 1\n---\ny"), [(Fence, "---\n"), (Code, "# a: 1\n"), (Fence, "---\n"), (Body, "y")]);
        assert_eq!(named("a #b, `#c`"), [(Body, "a "), (Link, "#b"), (Body, ", "), (Mark, "`"), (Code, "#c"), (Mark, "`")]);
        assert_eq!(named("[[a]] b"), [(Mark, "[["), (Link, "a"), (Mark, "]]"), (Body, " b")]);
        assert_eq!(named("|a|\nb"), [(Code, "|a|\n"), (Body, "b")]);
    }

    #[test]
    fn unfinished_markup_is_plain_text() {
        for text in ["", "a ** b", "`", "****", "#1", "####### seven", "[[open", "[[]]", "日本`語"] {
            assert!(named(text).iter().all(|(p, _)| *p == Part::Body), "{text:?}");
        }
    }
}
