//! Finds keys by their exact value, such as everything that the user keeps in the program.
//!
//! Patterns can only guess. This one knows, also when a key is written in another way, as in a web address.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::find::{Finder, Found, What};

/// Shorter ones would be found in half of all words.
const SHORT: usize = 6;
/// From here on it cannot be a coincidence.
const SURE: usize = 12;
/// The part of a longer key, such as one line of a private key.
const LINE: usize = 16;
/// Keys may be added while the program runs.
const FRESH: Duration = Duration::from_secs(1);

type Load = Box<dyn Fn() -> Vec<String> + Send + Sync>;

pub struct Known {
    load: Load,
    last: Mutex<Option<(Instant, Arc<Vec<Needle>>)>>,
}

struct Needle {
    text: String,
    sure: bool,
}

impl Known {
    /// `load` returns the keys as they are now.
    pub fn new(load: impl Fn() -> Vec<String> + Send + Sync + 'static) -> Self {
        Self { load: Box::new(load), last: Mutex::new(None) }
    }

    fn needles(&self) -> Arc<Vec<Needle>> {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((when, needles)) = &*last
            && when.elapsed() < FRESH
        {
            return needles.clone();
        }
        let needles = Arc::new(needles((self.load)()));
        *last = Some((Instant::now(), needles.clone()));
        needles
    }
}

impl Finder for Known {
    fn find(&self, text: &str) -> Vec<Found> {
        let at = |n: &Needle| text.match_indices(&n.text).map(|(i, t)| Found { at: i..i + t.len(), what: What::Password }).collect::<Vec<_>>();
        self.needles().iter().flat_map(at).collect()
    }

    fn is_sure(&self, text: &str) -> bool {
        self.needles().iter().any(|n| n.sure && text.contains(&n.text))
    }
}

/// Everything that gives a key away.
fn needles(keys: Vec<String>) -> Vec<Needle> {
    let mut out: Vec<Needle> = Vec::new();
    let mut add = |text: String, least: usize| {
        if text.chars().count() >= least && !out.iter().any(|n| n.text == text) {
            out.push(Needle { sure: text.len() >= SURE, text });
        }
    };
    for key in keys {
        let key = key.trim();
        if key.chars().count() < SHORT {
            continue;
        }
        add(key.to_owned(), SHORT);
        // In a web address, in a text between quotes, and in the usual disguise.
        let coded = |b: u8, small: bool| match b {
            _ if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => (b as char).to_string(),
            _ if small => format!("%{b:02x}"),
            _ => format!("%{b:02X}"),
        };
        for small in [false, true] {
            add(key.bytes().map(|b| coded(b, small)).collect(), SHORT);
        }
        add(key.replace('\\', "\\\\").replace('"', "\\\"").replace("\r\n", "\\n").replace('\n', "\\n"), SHORT);
        for letters in [b"+/", b"-_"] {
            add(base64(key.as_bytes(), letters), SHORT);
        }
        if key.contains('\n') {
            key.lines().for_each(|l| add(l.trim().to_owned(), LINE));
        }
    }
    // These lines are the same in every private key.
    out.retain(|n| !n.text.starts_with("-----BEGIN") || n.text.contains('\n') || n.text.contains("\\n") || n.text.len() > 64);
    out.retain(|n| !(n.text.starts_with("-----END") && n.text.ends_with("-----")));
    out
}

/// Without the signs that only fill up the end.
fn base64(bytes: &[u8], last: &[u8; 2]) -> String {
    let letter = |n: u32| match n & 63 {
        n @ 0..26 => (b'A' + n as u8) as char,
        n @ 26..52 => (b'a' + n as u8 - 26) as char,
        n @ 52..62 => (b'0' + n as u8 - 52) as char,
        n => last[n as usize - 62] as char,
    };
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - three.len()));
        out.extend((0..=three.len()).map(|i| letter(n >> (18 - 6 * i))));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Flow, Kind, LEFT_OUT, Rules, To};

    fn flow(keys: &[&str]) -> Flow {
        let keys: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
        Flow::new(Rules::default(), None).with(Arc::new(Known::new(move || keys.clone())))
    }

    #[test]
    fn letters_are_the_usual_ones() {
        for (text, wanted) in [("f", "Zg"), ("fo", "Zm8"), ("foo", "Zm9v"), ("foob", "Zm9vYg"), ("Ana:open sesame?>", "QW5hOm9wZW4gc2VzYW1lPz4")] {
            assert_eq!(base64(text.as_bytes(), b"+/"), wanted);
        }
        assert_eq!((base64(&[251, 255], b"+/"), base64(&[251, 255], b"-_")), ("+/8".into(), "-_8".into()));
    }

    #[test]
    fn a_kept_key_is_taken_out_wherever_it_turns_up() {
        // Nothing about it looks like a key.
        let flow = flow(&["blue harbour/42 \"x\"", "-----BEGIN KEY-----\nMIIEowIBAAKCAQEA0123\nabcdefghijklmnopqrst\n-----END KEY-----"]);
        let clean = |text: &str| flow.clean(text).text;
        assert_eq!(clean("He said blue harbour/42 \"x\" twice"), format!("He said {LEFT_OUT} twice"));
        assert_eq!(clean("GET /a?k=blue%20harbour%2F42%20%22x%22&b=1"), format!("GET /a?k={LEFT_OUT}&b=1"));
        assert_eq!(clean(r#"{"k": "blue harbour/42 \"x\""}"#), format!(r#"{{"k": "{LEFT_OUT}"}}"#));
        assert_eq!(clean("Ymx1ZSBoYXJib3VyLzQyICJ4Ig=="), format!("{LEFT_OUT}=="));
        assert_eq!(clean("see abcdefghijklmnopqrst there"), format!("see {LEFT_OUT} there"));
        assert_eq!(clean("-----END KEY-----"), "-----END KEY-----");
        assert_eq!(clean("a blue harbour"), "a blue harbour");
        assert!(flow.holds_key("x <- 'blue%20harbour%2F42%20%22x%22'") && !flow.holds_key("a blue harbour"));
    }

    #[test]
    fn short_words_do_not_make_holes_everywhere() {
        let flow = flow(&["", "data", " ", "winter26"]);
        assert_eq!(flow.clean("the data of winter").text, "the data of winter");
        assert_eq!(flow.clean("log in with winter26").text, format!("log in with {LEFT_OUT}"));
        // It may just be a word, so it does not stop a whole file.
        assert!(!flow.holds_key("winter26"));
        assert_eq!(flow.warning("a\nwinter26").map(|w| w.0), Some(1));
    }

    #[test]
    fn a_file_with_a_kept_key_goes_nowhere() {
        let flow = flow(&["correct horse battery"]);
        for kind in Kind::ALL.into_iter().filter(|k| *k != Kind::Agent) {
            let to = To::new(kind, "there");
            let mut parcel = flow.parcel(&to, "Flu");
            let why = parcel.add("a.R", b"p <- 'correct horse battery'".to_vec(), true).unwrap_err().why;
            assert!(why.starts_with("a.R holds a key") || kind == Kind::Planner, "{why}");
            assert!(parcel.add("b.R", b"p <- 'correct horse'".to_vec(), true).is_ok());
        }
    }

    #[test]
    fn new_keys_count_soon() {
        let keys = Arc::new(Mutex::new(vec![]));
        let known = Known::new({ let keys = keys.clone(); move || keys.lock().unwrap().clone() });
        assert!(!known.is_sure("a new long secret"));
        keys.lock().unwrap().push("new long secret".to_owned());
        std::thread::sleep(FRESH + Duration::from_millis(20));
        assert!(known.is_sure("a new long secret"));
    }
}
