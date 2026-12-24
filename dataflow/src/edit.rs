//! Changes to a text by someone who only saw it without its private parts.
//!
//! What was left out never has to be shown for that. A line with `[left out]` in it can stay or go, but it
//! cannot be changed: otherwise a private part could be moved to a place where it is not recognised any more.

use std::ops::Range;

use crate::find::{LEFT_OUT, without};
use crate::{Flow, find};

/// A text, and what an outsider sees of it.
pub struct Veiled<'a> {
    whole: &'a str,
    seen: String,
    gaps: Vec<Gap>,
}

/// The same place in both texts.
pub(crate) struct Gap {
    pub seen: Range<usize>,
    pub whole: Range<usize>,
}

impl Flow {
    pub fn veil<'a>(&self, whole: &'a str) -> Veiled<'a> {
        let mut found = find(whole);
        found.extend(self.finders.iter().flat_map(|f| f.find(whole)));
        let (clean, gaps) = without(whole, found);
        Veiled { whole, seen: clean.text, gaps }
    }
}

impl Veiled<'_> {
    pub fn seen(&self) -> &str {
        &self.seen
    }

    /// The whole text with `old` replaced by `new`. Both are in terms of what was seen.
    pub fn edit(&self, old: &str, new: &str) -> Result<String, String> {
        if old.is_empty() {
            return Err("The old text is empty. Give the exact lines to replace.".into());
        }
        // Overlapping places count as well, as they are just as unclear.
        let mut places = (0..self.seen.len()).filter(|i| self.seen.as_bytes()[*i..].starts_with(old.as_bytes()));
        let start = places.next().ok_or("The old text does not occur in the file. Read the file again, and copy the lines exactly.")?;
        if places.next().is_some() {
            return Err("The old text occurs more than once. Include more of the lines around it.".into());
        }
        self.put(start..start + old.len(), new)
    }

    /// The whole text, replaced by another one from top to bottom.
    pub fn replace(&self, new: &str) -> Result<String, String> {
        self.put(0..self.seen.len(), new)
    }

    fn put(&self, at: Range<usize>, new: &str) -> Result<String, String> {
        let (Some(start), Some(end)) = (self.behind(at.start), self.behind(at.end)) else {
            return Err(format!("The old text begins or ends in the middle of {LEFT_OUT}. Take whole lines."));
        };
        // The lines that were not shown completely, as they were seen and as they are.
        let mut kept = Vec::new();
        let mut from = at.start;
        for line in self.seen[at].split('\n') {
            let to = from + line.len();
            if line.contains(LEFT_OUT)
                && let (Some(a), Some(b)) = (self.behind(from), self.behind(to))
            {
                kept.push((line, &self.whole[a..b]));
            }
            from = to + 1;
        }
        let mut lines = Vec::new();
        for line in new.split('\n') {
            if !line.contains(LEFT_OUT) {
                lines.push(line);
                continue;
            }
            let i = kept.iter().position(|(seen, _)| *seen == line);
            let i = i.ok_or(format!("A line with {LEFT_OUT} has to stay exactly as it is, or go completely, because you have not seen all of it."))?;
            lines.push(kept.remove(i).1);
        }
        Ok(format!("{}{}{}", &self.whole[..start], lines.join("\n"), &self.whole[end..]))
    }

    /// The place in the whole text, or `None` inside something that was left out.
    fn behind(&self, seen: usize) -> Option<usize> {
        let before = self.gaps.iter().take_while(|g| g.seen.end <= seen).last();
        let next = self.gaps.iter().find(|g| g.seen.end > seen);
        if next.is_some_and(|g| g.seen.start < seen) {
            return None;
        }
        Some(before.map_or(seen, |g| g.whole.end + (seen - g.seen.end)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "library(DBI)\ncon <- connect(password = 'hunter2')\nx <- mrn == 1234567\nplot(x)\n";

    #[test]
    fn an_edit_keeps_what_was_not_shown() {
        let flow = Flow::default();
        let file = flow.veil(FILE);
        assert_eq!(file.seen(), "library(DBI)\ncon <- connect(password = '[left out]')\nx <- mrn == [left out]\nplot(x)\n");
        assert_eq!(file.edit("plot(x)", "plot(x, col = 2)").unwrap(), FILE.replace("plot(x)", "plot(x, col = 2)"));
        // Around such a line, and with it inside.
        let new = file.edit("library(DBI)\ncon <- connect(password = '[left out]')\n", "library(DBI)\n\n# Connect\ncon <- connect(password = '[left out]')\n").unwrap();
        assert_eq!(new, FILE.replace("con <-", "\n# Connect\ncon <-"));
        assert_eq!(file.edit("x <- mrn == [left out]\n", "").unwrap(), FILE.replace("x <- mrn == 1234567\n", ""), "a line may go");
        assert_eq!(file.replace(&file.seen().replace("plot", "lines")).unwrap(), FILE.replace("plot", "lines"));
    }

    #[test]
    fn a_private_part_cannot_be_moved_to_another_place() {
        let flow = Flow::default();
        let file = flow.veil(FILE);
        for (old, new) in [
            ("con <- connect(password = '[left out]')", "print('[left out]')"),
            ("plot(x)", "con <- connect(password = '[left out]')"),
            ("con <- connect(password = '[left out]')", "con <- connect(password = '[left out]')\ncon <- connect(password = '[left out]')"),
            ("out]')\nx", "y"),
        ] {
            assert!(file.edit(old, new).is_err(), "{old} -> {new}");
        }
        assert!(file.replace("print('[left out]')").is_err());
    }

    #[test]
    fn guessing_does_not_help() {
        let flow = Flow::default();
        let file = flow.veil(FILE);
        let (right, wrong) = (file.edit("password = 'hunter2'", "x"), file.edit("password = 'hunter3'", "x"));
        assert!(right.is_err());
        assert_eq!(right, wrong, "the answer does not tell whether it was right");
    }

    #[test]
    fn unclear_places_are_refused() {
        let flow = Flow::default();
        let file = flow.veil("a\na\né日本\n");
        assert!(file.edit("a", "b").unwrap_err().contains("more than once"));
        assert!(file.edit("", "b").is_err() && file.edit("c", "b").is_err());
        assert_eq!(file.edit("日", "x").unwrap(), "a\na\néx本\n");
        assert!(flow.veil("aaa").edit("aa", "b").is_err(), "overlapping places are unclear too");
    }

    #[test]
    fn keys_over_several_lines_come_back_whole() {
        let key = "a\n-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----\nb\n";
        let flow = Flow::default();
        let file = flow.veil(key);
        assert_eq!(file.seen(), "a\n[left out]\nb\n");
        assert_eq!(file.edit("a\n[left out]\nb", "a\n[left out]\nc").unwrap(), key.replace("\nb\n", "\nc\n"));
        assert_eq!(file.replace("[left out]\nc\n").unwrap(), key[2..].replace("\nb\n", "\nc\n"));
    }
}
