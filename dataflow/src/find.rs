//! What must not leave inside a text: passwords and keys, and numbers that point at a person.
//!
//! All of this goes by patterns, so it errs on the side of finding too much. Names of people have no
//! pattern. Finding those takes a `Finder`.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::edit::Gap;

/// What stands in the place of anything that was taken out.
pub const LEFT_OUT: &str = "[left out]";

/// The most serious comes first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum What {
    PrivateKey,
    Password,
    Social,
    Record,
    Member,
    Birth,
    Name,
    Phone,
    Email,
}

impl What {
    pub fn name(self) -> &'static str {
        match self {
            Self::PrivateKey => "a private key",
            Self::Password => "a password or key",
            Self::Social => "a Social Security number",
            Self::Record => "a medical record number",
            Self::Member => "a health plan number",
            Self::Birth => "a date of birth",
            Self::Name => "a person's name",
            Self::Phone => "a phone number",
            Self::Email => "an email address",
        }
    }

    pub fn is_personal(self) -> bool {
        !matches!(self, Self::PrivateKey | Self::Password)
    }

    /// Whether it is worth a warning. Many files have a phone number or an email address for good reason.
    pub fn is_serious(self) -> bool {
        !matches!(self, Self::Phone | Self::Email)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    /// Where it is, in bytes.
    pub at: Range<usize>,
    pub what: What,
}

/// Finds more than patterns can, such as names with the help of a language model on this computer.
pub trait Finder: Send + Sync {
    fn find(&self, text: &str) -> Vec<Found>;

    /// Whether the text holds a key of the user beyond doubt. A file like that does not leave as it is.
    fn is_sure(&self, _text: &str) -> bool {
        false
    }
}

/// A text without what was found in it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Cleaned {
    pub text: String,
    pub left_out: BTreeMap<What, usize>,
}

/// Everything that must not leave, in order and without overlaps.
pub fn find(text: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut key = None;
    let mut list = None;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        if key.is_none() && line.contains("-----BEGIN") && line.contains("PRIVATE KEY") {
            key = Some(at);
        }
        if let Some(from) = key {
            if line.contains("-----END") {
                out.push(Found { at: from..at + line.len(), what: What::PrivateKey });
                key = None;
            }
            continue;
        }
        out.extend(in_line(line, &mut list).into_iter().map(|f| Found { at: f.at.start + at..f.at.end + at, what: f.what }));
    }
    if let Some(from) = key {
        out.push(Found { at: from..text.trim_end_matches(['\n', '\r']).len(), what: What::PrivateKey });
    }
    out
}

/// The text without everything that `find` finds.
pub fn clean(text: &str) -> Cleaned {
    without(text, find(text)).0
}

/// The first line with something worth a warning, counted from 0.
pub fn warning(text: &str) -> Option<(usize, What)> {
    let first = find(text).into_iter().find(|f| f.what.is_serious())?;
    Some((text[..first.at.start].matches('\n').count(), first.what))
}

/// The text without these parts, and where they were.
pub(crate) fn without(text: &str, found: Vec<Found>) -> (Cleaned, Vec<Gap>) {
    let mut out = Cleaned { text: String::with_capacity(text.len()), ..Default::default() };
    let mut gaps = Vec::new();
    let mut from = 0;
    for one in merged(found) {
        // A finder may be wrong about where letters begin and end.
        let start = (from..=one.at.start.min(text.len())).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(from);
        let end = (one.at.end.min(text.len())..=text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
        out.text.push_str(&text[from..start]);
        let seen = out.text.len();
        out.text.push_str(LEFT_OUT);
        from = end.max(start);
        gaps.push(Gap { seen: seen..out.text.len(), whole: start..from });
        *out.left_out.entry(one.what).or_default() += 1;
    }
    out.text.push_str(&text[from..]);
    (out, gaps)
}

fn merged(mut all: Vec<Found>) -> Vec<Found> {
    all.retain(|f| f.at.start < f.at.end);
    all.sort_by_key(|f| (f.at.start, f.at.end));
    let mut out: Vec<Found> = Vec::new();
    for one in all {
        match out.last_mut() {
            Some(last) if one.at.start < last.at.end => {
                last.at.end = last.at.end.max(one.at.end);
                last.what = last.what.min(one.what);
            }
            _ => out.push(one),
        }
    }
    out
}

/// `list` is set while a list of someone's numbers goes on over several lines.
fn in_line(line: &str, list: &mut Option<What>) -> Vec<Found> {
    let lower = line.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    if let Some(what) = *list {
        from = numbers_in_list(&lower, 0, what, list, &mut out);
    }
    named_values(line, &lower, &mut out);
    social(line, &mut out);
    labelled(&lower, from, list, &mut out);
    keys(line, &mut out);
    health_plan(line, &mut out);
    phones(line, &mut out);
    let known = merged(std::mem::take(&mut out));
    let mut emails = Vec::new();
    addresses(line, &mut emails);
    emails.retain(|e| !known.iter().any(|k| k.at.start < e.at.end && e.at.start < k.at.end));
    merged(known.into_iter().chain(emails).collect())
}

// ---- Passwords and keys

/// `password = "…"` and the like, in the ways that many languages write it.
fn named_values(line: &str, lower: &str, out: &mut Vec<Found>) {
    const NAMES: [&str; 14] = [
        "password", "passwd", "pwd", "secret", "token", "apikey", "api_key", "api-key", "accesskey", "access_key", "private_key",
        "account_key", "accountkey", "passphrase",
    ];
    // From the end, so that a value stops where the next name has begun.
    let mut places: Vec<usize> = NAMES.iter().flat_map(|n| lower.match_indices(n).map(|(i, _)| i + n.len())).collect();
    places.sort_unstable();
    places.dedup();
    let mut limit = line.len();
    for end in places.into_iter().rev() {
        let after = &line[end..limit.max(end)];
        let gap = after.len() - after.trim_start_matches(['"', '\'', ']', ')', ' ', '\t']).len();
        let operator = ["<-", ":=", "=>", "=", ":"].iter().find(|o| after[gap..].starts_with(**o));
        let Some(operator) = operator.filter(|_| !after[gap..].starts_with("==")) else { continue };
        let start = end + gap + operator.len();
        let start = start + line[start..].len() - line[start..].trim_start_matches([' ', '\t']).len();
        let value = &line[start..limit.max(start)];
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'));
        let (from, to) = match quote {
            Some(q) => (start + 1, value[1..].find(q).map_or(limit, |i| start + 1 + i)),
            // Without quotes it is only a value if it is not code, such as a call or another variable's field.
            None => {
                let length = value.find([' ', '\t', ',', ';', ')', '&']).unwrap_or(value.len());
                let word = &value[..length];
                if word.contains(['(', '[', '{', '$']) || !word.contains(|c: char| c.is_ascii_digit()) {
                    continue;
                }
                (start, start + length)
            }
        };
        if to > from {
            out.push(Found { at: from..to, what: What::Password });
            limit = end;
        }
    }
}

/// Runs of letters that belong together, and where they are.
fn runs(line: &str, part: impl Fn(char) -> bool) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(start) = line[from..].find(&part).map(|i| from + i) {
        let end = line[start..].find(|c| !part(c)).map_or(line.len(), |i| start + i);
        out.push((start, &line[start..end]));
        from = end;
    }
    out
}

/// Keys that can be told by how they begin, and passwords in web addresses.
fn keys(line: &str, out: &mut Vec<Found>) {
    const STARTS: [&str; 14] =
        ["AKIA", "ASIA", "ghp_", "gho_", "ghs_", "ghu_", "github_pat_", "glpat-", "sk-", "sk_live_", "xoxb-", "xoxp-", "AIza", "eyJ"];
    let mut after_bearer = false;
    for (at, word) in runs(line, |c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+' | ':' | '@' | '%' | '~')) {
        if let Some(start) = word.find("://").map(|i| i + 3)
            && let Some(end) = word[start..].find('@')
            && word[start..start + end].contains(':')
        {
            out.push(Found { at: at + start..at + start + end, what: What::Password });
        } else if word.len() >= 20 && (after_bearer || STARTS.iter().any(|s| word.starts_with(s))) {
            out.push(Found { at: at..at + word.len(), what: What::Password });
        }
        after_bearer = word.eq_ignore_ascii_case("bearer");
    }
}

// ---- Numbers that point at a person

/// 123-45-6789, not as part of something longer.
fn social(line: &str, out: &mut Vec<Found>) {
    let bytes = line.as_bytes();
    let digits = |r: Range<usize>| bytes[r].iter().all(u8::is_ascii_digit);
    let alone = |i: Option<usize>| i.and_then(|i| bytes.get(i)).is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'-');
    for i in 0..(bytes.len() + 1).saturating_sub(11) {
        let shape = digits(i..i + 3) && bytes[i + 3] == b'-' && digits(i + 4..i + 6) && bytes[i + 6] == b'-' && digits(i + 7..i + 11);
        if shape && alone(i.checked_sub(1)) && alone(Some(i + 11)) {
            out.push(Found { at: i..i + 11, what: What::Social });
        }
    }
}

const LABELS: [(&str, What); 29] = [
    ("date of birth", What::Birth),
    ("date_of_birth", What::Birth),
    ("birth date", What::Birth),
    ("birth_date", What::Birth),
    ("birthdate", What::Birth),
    ("dob", What::Birth),
    ("medical record number", What::Record),
    ("medical_record_number", What::Record),
    ("mrn", What::Record),
    ("patient id", What::Record),
    ("patient_id", What::Record),
    ("patientid", What::Record),
    ("social security number", What::Social),
    ("social_security_number", What::Social),
    ("ssn", What::Social),
    ("member id", What::Member),
    ("member_id", What::Member),
    ("memberid", What::Member),
    ("member number", What::Member),
    ("member_number", What::Member),
    ("subscriber id", What::Member),
    ("subscriber_id", What::Member),
    ("medi-cal id", What::Member),
    ("medi-cal number", What::Member),
    ("medicare number", What::Member),
    ("policy number", What::Member),
    ("policy_number", What::Member),
    ("cin", What::Member),
    ("mbi", What::Member),
];

/// Numbers and dates that follow a word such as "MRN", one by one or in a list.
fn labelled(lower: &str, from: usize, list: &mut Option<What>, out: &mut Vec<Found>) {
    for (label, what) in LABELS {
        for (at, _) in lower.match_indices(label).filter(|(at, _)| *at >= from) {
            let end = at + label.len();
            if lower[..at].ends_with(|c: char| c.is_alphanumeric()) {
                continue;
            }
            let after = &lower[end..];
            let whole = |s: &str| !s.starts_with(|c: char| c.is_alphanumeric() || c == '_');
            let many = after.strip_prefix('s').filter(|rest| whole(rest)).map(|_| end + 1);
            if !whole(after) && many.is_none() {
                continue;
            }
            if let Some(inside) = list_after(lower, many.unwrap_or(end)) {
                numbers_in_list(lower, inside, what, list, out);
            } else if many.is_none()
                && let Some(value) = value_after(lower, end)
            {
                out.push(Found { at: value, what });
            }
        }
    }
}

/// The number or date that belongs to a label ending at `from`.
fn value_after(line: &str, from: usize) -> Option<Range<usize>> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let mut value: Option<Range<usize>> = None;
    let mut digits = 0;
    let mut at = from;
    loop {
        let gap = line[at..].find(char::is_alphanumeric).filter(|gap| *gap <= 6);
        let Some(start) = gap.map(|gap| at + gap) else { break };
        let end = line[start..].find(|c: char| !c.is_alphanumeric()).map_or(line.len(), |n| start + n);
        let word = &line[start..end];
        let count = word.bytes().filter(u8::is_ascii_digit).count();
        if count > 0 || word.get(..3).is_some_and(|m| MONTHS.contains(&m)) {
            digits += count;
            value = Some(value.map_or(start, |v| v.start)..end);
        } else if value.is_some() || !["is", "was", "no", "number", "on", "of", "as", "to", "date", "ymd", "mdy", "dmy"].contains(&word) {
            break;
        }
        at = end;
    }
    value.filter(|_| digits >= 4)
}

/// Where the list begins in `mrn %in% c(…)`, `member_id in (…)` or `mrns = […]`.
fn list_after(line: &str, from: usize) -> Option<usize> {
    let bracket = from + line[from..].find(['(', '['])?;
    let between = &line[from..bracket];
    let words = between.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let fits = between.len() <= 16 && words.into_iter().all(|w| matches!(w, "in" | "not" | "c" | "list" | "set" | "isin" | "any" | "is"));
    // `mrn(` alone is a call, and not a list.
    (fits && !between.is_empty()).then_some(bracket + 1)
}

/// Numbers up to the end of the list. Returns where it went on from, and leaves `list` set if the list is still open.
fn numbers_in_list(line: &str, from: usize, what: What, list: &mut Option<What>, out: &mut Vec<Found>) -> usize {
    let end = line[from..].find([')', ']']).map(|i| from + i);
    let items = runs(&line[from..end.unwrap_or(line.len())], |c| c.is_ascii_alphanumeric() || matches!(c, '-' | '/'));
    let mut all = items.iter().map(|(at, word)| (from + at, *word, word.bytes().filter(u8::is_ascii_digit).count() >= 5)).peekable();
    // Something like `in (select …)` is code.
    if all.peek().is_some_and(|(_, _, fits)| !fits) {
        *list = None;
        return from;
    }
    out.extend(all.filter(|(_, _, fits)| *fits).map(|(at, word, _)| Found { at: at..at + word.len(), what }));
    *list = end.is_none().then_some(what);
    end.unwrap_or(line.len())
}

/// Medicare and Medi-Cal numbers, which have a shape of their own.
fn health_plan(line: &str, out: &mut Vec<Found>) {
    for (at, word) in runs(line, |c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
        let bytes: Vec<u8> = match word.split('-').map(str::len).collect::<Vec<_>>()[..] {
            [4, 3, 4] => word.bytes().filter(|b| *b != b'-').collect(),
            _ => word.bytes().collect(),
        };
        let digit = |i: usize| bytes[i].is_ascii_digit();
        let letter = |i: usize| bytes[i].is_ascii_uppercase() && !b"SLOIBZ".contains(&bytes[i]);
        let medicare = bytes.len() == 11
            && bytes[0] != b'0'
            && [0, 3, 6, 9, 10].into_iter().all(digit)
            && [1, 4, 7, 8].into_iter().all(letter)
            && [2, 5].into_iter().all(|i| digit(i) || letter(i));
        let medi_cal = matches!(bytes.len(), 9 | 14) && bytes[0] == b'9' && (0..bytes.len()).all(|i| if i == 8 { bytes[8].is_ascii_uppercase() } else { digit(i) });
        if medicare || medi_cal {
            out.push(Found { at: at..at + word.len(), what: What::Member });
        }
    }
}

/// Phone numbers in the American way, with their area code.
fn phones(line: &str, out: &mut Vec<Found>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let before = i.checked_sub(1).map(|b| bytes[b]);
        let alone = before.is_none_or(|b| !b.is_ascii_alphanumeric() && !b"-./_$#%".contains(&b));
        match phone(bytes, i).filter(|_| alone) {
            Some(end) => {
                out.push(Found { at: i..end, what: What::Phone });
                i = end;
            }
            None => i += 1,
        }
    }
}

fn phone(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start;
    let is = |at: usize, set: &[u8]| bytes.get(at).is_some_and(|b| set.contains(b));
    let digits = |at: usize, n: usize| bytes.get(at..at + n).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    let three = |at: usize| digits(at, 3) && bytes[at] >= b'2';
    let country = is(at, b"+") && is(at + 1, b"1");
    if country {
        at += 2;
        at += is(at, b" -.") as usize;
    } else if is(at, b"1") && is(at + 1, b"-.") {
        at += 2;
    }
    let round = is(at, b"(");
    at += round as usize;
    if !three(at) {
        return None;
    }
    at += 3;
    if round {
        if !is(at, b")") {
            return None;
        }
        at += 1;
        at += is(at, b" -") as usize;
    } else if is(at, b"-.") || country && is(at, b" ") {
        at += 1;
    } else {
        return None;
    }
    if !three(at) || !is(at + 3, b"-. ") || !(round || country) && bytes[at + 3] != bytes[at - 1] || !digits(at + 4, 4) {
        return None;
    }
    at += 8;
    let ends = bytes.get(at).is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_') && !(is(at, b"-.") && bytes.get(at + 1).is_some_and(u8::is_ascii_digit));
    ends.then_some(at)
}

/// Email addresses. The list of endings keeps `object@slot.name` in R and `git@…` out of it.
fn addresses(line: &str, out: &mut Vec<Found>) {
    const ENDINGS: [&str; 22] = [
        "com", "org", "net", "edu", "gov", "mil", "us", "io", "co", "info", "biz", "health", "care", "ai", "dev", "ca", "uk", "de", "fr", "mx", "in", "au",
    ];
    for (at, word) in runs(line, |c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-' | '@')) {
        let word = word.trim_end_matches(['.', '-']);
        let Some((who, place)) = word.split_once('@') else { continue };
        let ending = place.rsplit_once('.').map_or("", |p| p.1).to_ascii_lowercase();
        if !who.is_empty() && who != "git" && !place.contains('@') && ENDINGS.contains(&ending.as_str()) {
            out.push(Found { at: at..at + word.len(), what: What::Email });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(text: &str) -> String {
        clean(text).text
    }

    #[test]
    fn passwords_and_keys_are_left_out() {
        for (line, expected) in [
            (r#"con <- dbConnect(d, user = "me", password = "hunter2")"#, r#"con <- dbConnect(d, user = "me", password = "[left out]")"#),
            ("api_key: 'abc def'  # note", "api_key: '[left out]'  # note"),
            (r#"{"apiKey": "x1", "b": 1}"#, r#"{"apiKey": "[left out]", "b": 1}"#),
            ("export DB_PASSWORD=hunter2", "export DB_PASSWORD=[left out]"),
            ("Sys.setenv(TOKEN = \"é1\")", "Sys.setenv(TOKEN = \"[left out]\")"),
            ("Server=x;Pwd=ab1;Port=1", "Server=x;Pwd=[left out];Port=1"),
            ("postgres://me:pw@host/db", "postgres://[left out]@host/db"),
            ("see ghp_0123456789abcdefghij now", "see [left out] now"),
            ("Authorization: Bearer 0123456789abcdef0123", "Authorization: Bearer [left out]"),
        ] {
            assert_eq!(cleaned(line), expected);
        }
        let key = "a\n-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----\nb\n";
        assert_eq!(cleaned(key), "a\n[left out]\nb\n");
        assert_eq!(cleaned("a\n-----BEGIN PRIVATE KEY-----\nMIIE\n"), "a\n[left out]\n", "also without an end");
    }

    #[test]
    fn numbers_that_point_at_a_person_are_left_out() {
        for (line, expected) in [
            ("id 123-45-6789, born", "id [left out], born"),
            ("ssn: 123456789", "ssn: [left out]"),
            ("DOB: 03/14/1950, female", "DOB: [left out], female"),
            ("Date of birth is March 14, 1950.", "Date of birth is [left out]."),
            ("patient_mrn = \"00123456\"", "patient_mrn = \"[left out]\""),
            ("dob <- as.Date('1950-03-14'); mrn: 0012345", "dob <- as.Date('[left out]'); mrn: [left out]"),
            ("filter(member_id == 123456)", "filter(member_id == [left out])"),
            ("for 91234567A today", "for [left out] today"),
            ("card 91234567A51234", "card [left out]"),
            ("MBI 1EG4-TE5-MK73 or 1EG4TE5MK73.", "MBI [left out] or [left out]."),
            ("call (831) 555-0123 or 831-555-0123.", "call [left out] or [left out]."),
            ("+1 831 555 0123", "[left out]"),
            ("write to ana.lee@example.org.", "write to [left out]."),
        ] {
            assert_eq!(cleaned(line), expected);
        }
    }

    #[test]
    fn lists_of_numbers_are_left_out_too() {
        for (text, expected) in [
            ("filter(mrn %in% c(1234567, 2345678), age > 65)", "filter(mrn %in% c([left out], [left out]), age > 65)"),
            ("where member_id in ('1234567','2345678') and year = 2024", "where member_id in ('[left out]','[left out]') and year = 2024"),
            ("mrns = [\n    1234567,\n    2345678,\n]\ny = 1234567", "mrns = [\n    [left out],\n    [left out],\n]\ny = 1234567"),
            ("df[df.mrn.isin([1234567])]", "df[df.mrn.isin([[left out]])]"),
        ] {
            assert_eq!(cleaned(text), expected);
        }
        for code in ["member_id in (select id from t where year = 20241)", "mrn = c(name, 1234567)", "mrns <- unique(x$mrn)"] {
            assert_eq!(cleaned(code), code);
        }
    }

    #[test]
    fn ordinary_code_stays_as_it_is() {
        for line in [
            "token = next_token()", "if password == other:", "tokens = tokenizer(text)", "2024-12-23 and 555-1234", "https://a.b/c?d=e@f",
            "é 日本 secret", "password = getpass()", "", "mrn_count = 12345", "dob column, 2024 rows", "age <- year(today) - year(dob)",
            "12-123-45-6789", "order MRN", "seurat@meta.data$x", "git@github.com:a/b.git", "@app.route('/')", "a@b.T", "x <- 100.300.4000",
            "version 2.10.300.4000", "123-456-7890", "std::cin >> n", "rgb(255, 255, 2550)", "900000000", "PARTNUMBER1", "id-831-555-0123",
        ] {
            assert_eq!(cleaned(line), line);
        }
    }

    #[test]
    fn a_warning_names_the_line_and_only_serious_things() {
        assert_eq!(warning("# Case\n\nSSN 123-45-6789 goes in box 4."), Some((2, What::Social)));
        assert_eq!(warning("a\nMRN #0012345"), Some((1, What::Record)));
        assert_eq!(warning("Ask ana@example.org or call 831-555-0123."), None);
    }

    #[test]
    fn what_was_left_out_is_counted() {
        let all = clean("ssn 123-45-6789, mrn 1234567, mrn 7654321");
        assert_eq!(all.left_out, BTreeMap::from([(What::Social, 1), (What::Record, 2)]));
    }

    #[test]
    fn no_text_breaks_it() {
        let pieces = ["é", "日本", "\u{1F600}", "password=", "\"", "mrn", " c(", "12345", "@", ".org", "-", "(831)", "\n", "\r\n", "-----BEGIN PRIVATE KEY", "-----END", "://", ":", " ", "9", "A"];
        let mut seed = 7u32;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..9 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                text.push_str(pieces[(seed >> 16) as usize % pieces.len()]);
            }
            let found = find(&text);
            assert!(found.windows(2).all(|w| w[0].at.end <= w[1].at.start), "{text:?}: {found:?}");
            assert!(found.iter().all(|f| text.get(f.at.clone()).is_some()), "{text:?}: {found:?}");
            clean(&text);
        }
        // Not even a finder that is wrong about everything.
        let wrong = [3..1, 1..2, 0..99, 50..60].map(|at| Found { at, what: What::Name }).to_vec();
        assert_eq!(without("é日本", wrong).0.text, LEFT_OUT);
    }
}
