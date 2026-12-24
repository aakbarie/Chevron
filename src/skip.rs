//! Remembers which files cannot have a text in them, so that the next search does not open them again.
//!
//! For each file that a search has read, there is a small filter: which three letters in a row occur in it. A file
//! whose filter lacks three letters of what is wanted is skipped. A filter can only say "perhaps" or "certainly not",
//! so every "perhaps" is still read, and what is on show always comes from the file itself.
//!
//! - A file that changed, or that nobody has read yet, is read. So an old filter never hides anything.
//! - Filters stay in memory and end with the program. On disk they would tell others which words a file has.
//!
//! The idea is that of the search index that Databricks has for large tables: skip what cannot match, and never
//! depend on being up to date.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Larger or smaller filters are possible: with 6 bits for each three letters, one in twelve says "perhaps" by mistake.
const BITS: usize = 6;
/// What all filters may take together.
const MOST: usize = 48 << 20;
/// A clock with coarse steps cannot tell two changes apart that follow each other closely.
const SETTLED: Duration = Duration::from_secs(3);

/// How a file looked from outside when it was read.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Version {
    pub size: u64,
    pub changed: SystemTime,
}

impl Version {
    pub fn of(meta: &std::fs::Metadata) -> Option<Self> {
        Some(Self { size: meta.len(), changed: meta.modified().ok()? })
    }
}

/// What is known about a file.
pub struct Known {
    version: Version,
    /// `None` for a file that is not a text.
    letters: Option<Box<[u64]>>,
}

/// The files of one folder, by their names below it.
pub type Folder = HashMap<String, Arc<Known>>;

/// Every three letters in a row that a text must have to match. Empty if nothing is certain.
pub struct Wanted(Vec<u32>);

impl Wanted {
    pub fn text(text: &str) -> Self {
        let mut out = Vec::new();
        each(text, |three| out.push(three));
        Self(out)
    }

    /// For a search where only reading helps.
    pub fn unknown() -> Self {
        Self(Vec::new())
    }
}

impl Known {
    /// `None` if the file is so new that it could change again without looking different.
    pub fn new(version: Version, text: Option<&str>, seen: &mut Seen) -> Option<Self> {
        if !SystemTime::now().duration_since(version.changed).is_ok_and(|age| age > SETTLED) {
            return None;
        }
        Some(Self { version, letters: text.map(|t| seen.filter(t)) })
    }

    pub fn is(&self, version: Version) -> bool {
        self.version == version
    }

    /// Whether this version of the file certainly does not have what is wanted.
    pub fn rules_out(&self, version: Version, wanted: &Wanted) -> bool {
        self.is(version)
            && match &self.letters {
                None => true,
                Some(filter) => wanted.0.iter().any(|three| places(*three, filter.len() * 64).iter().any(|bit| filter[bit / 64] & 1 << (bit % 64) == 0)),
            }
    }

    fn size(&self) -> usize {
        self.letters.as_ref().map_or(0, |l| l.len() * 8)
    }
}

/// Two places in a filter for three letters.
fn places(three: u32, bits: usize) -> [usize; 2] {
    let mixed = (u64::from(three) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    [mixed >> 32, mixed & 0xFFFF_FFFF].map(|part| (part as usize * bits) >> 32)
}

/// Calls `found` with every three letters in a row, as a number of 21 bits. Large and small letters are the same.
/// Other alphabets are left out, except for the two signs that count as an "s" and a "k" when case does not matter.
fn each(text: &str, mut found: impl FnMut(u32)) {
    let (mut last, mut length) = (0u32, 0);
    for c in text.chars() {
        let c = match c {
            'ſ' => 's',
            '\u{212A}' => 'k',
            c => c.to_ascii_lowercase(),
        };
        if !c.is_ascii() || c == '\n' {
            length = 0;
            continue;
        }
        last = (last << 7 | c as u32) & 0x1F_FFFF;
        length += 1;
        if length >= 3 {
            found(last);
        }
    }
}

/// Paper to work on, one sheet for each thread.
pub struct Seen {
    marks: Box<[u64]>,
    all: Vec<u32>,
}

impl Default for Seen {
    fn default() -> Self {
        Self { marks: vec![0; (1 << 21) / 64].into(), all: Vec::new() }
    }
}

impl Seen {
    fn filter(&mut self, text: &str) -> Box<[u64]> {
        let (marks, all) = (&mut self.marks, &mut self.all);
        each(text, |three| {
            let (word, bit) = (three as usize / 64, 1 << (three % 64));
            if marks[word] & bit == 0 {
                marks[word] |= bit;
                all.push(three);
            }
        });
        let mut filter = vec![0u64; (all.len() * BITS).div_ceil(64).max(1)].into_boxed_slice();
        let bits = filter.len() * 64;
        for three in all.drain(..) {
            marks[three as usize / 64] = 0;
            places(three, bits).iter().for_each(|bit| filter[bit / 64] |= 1 << (bit % 64));
        }
        filter
    }
}

/// Everything that is known, folder by folder.
#[derive(Clone, Default)]
pub struct Skips(Arc<Mutex<HashMap<String, Arc<Folder>>>>);

impl Skips {
    pub fn of(&self, root: &str) -> Arc<Folder> {
        self.0.lock().unwrap().get(root).cloned().unwrap_or_default()
    }

    /// Keep what a search has learned. Files that are not in `there` any more are forgotten.
    pub fn learn(&self, root: &str, there: &[String], new: Vec<(String, Known)>) {
        if new.is_empty() {
            return;
        }
        let mut all = self.0.lock().unwrap();
        let before = all.remove(root).unwrap_or_default();
        let mut now: Folder = there.iter().filter_map(|name| Some((name.clone(), before.get(name)?.clone()))).collect();
        now.extend(new.into_iter().map(|(name, known)| (name, Arc::new(known))));
        let mut room = MOST.saturating_sub(all.values().flat_map(|f| f.values()).map(|k| k.size()).sum());
        now.retain(|_, known| {
            let fits = known.size() <= room;
            room -= if fits { known.size() } else { 0 };
            fits
        });
        all.insert(root.to_owned(), Arc::new(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Query;

    const OLD: Version = Version { size: 1, changed: SystemTime::UNIX_EPOCH };

    fn known(text: &str) -> Known {
        Known::new(OLD, Some(text), &mut Seen::default()).unwrap()
    }

    #[test]
    fn a_file_with_a_hit_is_never_skipped() {
        // Few different letters, so that many texts almost match. Two of them count as "s" and "k" for a search.
        let letters: Vec<char> = "aAbkKsS ſ\u{212A}éÉİ_.\n".chars().collect();
        let mut state = 7u64;
        let mut next = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let (mut skipped, mut hits) = (0, 0);
        for _ in 0..20_000 {
            let mut word = |most: usize| (0..next(most) + 1).map(|_| letters[next(letters.len())]).collect::<String>();
            let (text, wanted) = (word(40), word(4).replace('\n', "a"));
            let query = Query { text: wanted.clone(), case: next(2) == 0, words: next(4) == 0, pattern: false };
            let hit = !query.finder().unwrap().unwrap().find(&text).is_empty();
            let skip = known(&text).rules_out(OLD, &Wanted::text(&wanted));
            assert!(!(hit && skip), "{wanted:?} in {text:?}");
            // The search for agents makes everything small first.
            let (text, wanted) = (text.to_lowercase(), wanted.to_lowercase());
            assert!(!(text.contains(&wanted) && known(&text).rules_out(OLD, &Wanted::text(&wanted))), "{wanted:?} in {text:?}");
            (skipped, hits) = (skipped + usize::from(skip), hits + usize::from(hit));
        }
        assert!(skipped > 5_000 && hits > 2_000, "{skipped} skipped, {hits} hits");
    }

    #[test]
    fn long_texts_are_skipped_as_well() {
        let text: String = (0..20_000).map(|i| format!("word{} ", i * 7919 % 100_003)).collect();
        let (mut perhaps, known) = (0, known(&text));
        for i in 0..1_000 {
            let wanted = format!("{}{}{}", char::from(b'a' + (i % 26) as u8), char::from(b'a' + (i / 26 % 26) as u8), char::from(b'a' + (i / 676) as u8));
            perhaps += usize::from(!known.rules_out(OLD, &Wanted::text(&wanted)));
        }
        assert!(perhaps < 200, "{perhaps} of 1,000 words that are not there");
        assert!(known.size() < text.len() / 10, "{} of {}", known.size(), text.len());
    }

    #[test]
    fn only_the_same_version_is_skipped() {
        let wanted = Wanted::text("harbour");
        let known = known("nothing like it");
        assert!(known.rules_out(OLD, &wanted));
        assert!(!known.rules_out(Version { size: 2, ..OLD }, &wanted));
        assert!(!known.rules_out(Version { changed: SystemTime::now(), ..OLD }, &wanted));
        assert!(!known.rules_out(OLD, &Wanted::text("ha")), "two letters say too little");
        assert!(!known.rules_out(OLD, &Wanted::unknown()));
        let mut seen = Seen::default();
        assert!(Known::new(OLD, None, &mut seen).unwrap().rules_out(OLD, &Wanted::unknown()), "a picture never has a text");
        for changed in [SystemTime::now(), SystemTime::now() + Duration::from_secs(60)] {
            assert!(Known::new(Version { size: 1, changed }, Some("a"), &mut seen).is_none(), "it may change again right now");
        }
    }

    #[test]
    fn what_is_known_stays_small() {
        let skips = Skips::default();
        let large = || Known { version: OLD, letters: Some(vec![0; MOST / 16 + 1].into()) };
        let names = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        skips.learn("a", &names(&["1", "2"]), vec![("1".into(), known("x")), ("2".into(), known("x"))]);
        skips.learn("a", &names(&["2", "3"]), vec![("3".into(), known("x"))]);
        assert_eq!(skips.of("a").len(), 2, "1 is gone");
        skips.learn("b", &names(&["4", "5"]), vec![("4".into(), large()), ("5".into(), large())]);
        assert_eq!((skips.of("b").len(), skips.of("a").len(), skips.of("c").len()), (1, 2, 0), "only one of the large ones has room");
    }
}
