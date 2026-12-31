//! Syntax highlighting that only re-reads the lines affected by an edit.

use std::ops::Range;
use std::str::FromStr;

use eframe::egui::Color32;
use syntect::highlighting::{
    Color, FontStyle, HighlightState, Highlighter, RangedHighlightIterator, ScopeSelectors, StyleModifier,
    Theme, ThemeItem, ThemeSettings,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

use crate::chunks::{self, Chunk};
use crate::prose::{self, Part};
use crate::session::Language;
use crate::theme::{DARK, LIGHT, Look};

/// Beyond this size files open as plain text, to keep typing responsive.
pub const MAX_BYTES: usize = 400_000;

pub struct Syntaxes {
    set: SyntaxSet,
    light: Theme,
    dark: Theme,
}

/// How a piece of code is set.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ink {
    pub colour: Color32,
    pub bold: bool,
}

#[derive(Clone, PartialEq)]
struct State {
    parse: ParseState,
    highlight: HighlightState,
}

struct Line {
    text: String,
    before: State,
    spans: Vec<(Ink, Range<usize>)>,
}

/// Highlighting results for one document.
#[derive(Default)]
pub struct Cache {
    ext: String,
    dark: bool,
    text: String,
    lines: Vec<Line>,
    /// Coloured byte ranges covering the whole text.
    pub spans: Vec<(Ink, Range<usize>)>,
    /// The same for a page of prose, and the text it belongs to.
    pub parts: Vec<(Part, Range<usize>)>,
    page: String,
    /// The pieces of code in the text, which `cut` belongs to.
    pub chunks: Vec<Chunk>,
    cut: (String, String),
    /// Coloured ranges of these pieces on a page of prose.
    pub code: Vec<(Ink, Range<usize>)>,
    inside: Vec<Cache>,
    /// Goes up when `chunks` is found again, and what `code` was made for.
    cuts: u64,
    coloured: Option<(u64, bool)>,
}

impl Syntaxes {
    pub fn load() -> Self {
        Self {
            set: SyntaxSet::load_defaults_newlines(),
            light: colours(&LIGHT),
            dark: colours(&DARK),
        }
    }

    fn syntax(&self, ext: &str) -> &SyntaxReference {
        // The bundled grammars miss some common languages, so borrow a close relative.
        let ext = match ext {
            "ts" | "tsx" | "jsx" | "mjs" | "cjs" => "js",
            "toml" | "ini" | "cfg" | "conf" => "properties",
            "jsonc" | "ipynb" => "json",
            "pyi" | "pyw" => "py",
            other => other,
        };
        self.set
            .find_syntax_by_extension(ext)
            .unwrap_or_else(|| self.set.find_syntax_plain_text())
    }

    pub fn language(&self, ext: &str) -> String {
        match ext {
            "ts" | "tsx" => "TypeScript".into(),
            "toml" => "TOML".into(),
            "ps1" => "PowerShell".into(),
            "qmd" => "Quarto".into(),
            "rmd" => "R Markdown".into(),
            _ => self.syntax(ext).name.clone(),
        }
    }

    /// The colours of a piece of code in a language that goes by any of its names.
    pub fn colour(&self, language: &str, dark: bool, text: &str) -> Vec<(Ink, Range<usize>)> {
        let ext = match language {
            "typescript" => "ts",
            "python3" | "py3" => "py",
            "shell" | "console" | "zsh" => "sh",
            "jsonc" | "json5" => "json",
            other => match self.set.find_syntax_by_token(other) {
                Some(syntax) => syntax.file_extensions.first().map_or("", String::as_str),
                None => other,
            },
        };
        let mut cache = Cache::default();
        self.update(&mut cache, ext, dark, text);
        cache.spans
    }

    /// Bring the cache up to date.
    pub fn update(&self, cache: &mut Cache, ext: &str, dark: bool, text: &str) {
        if cache.ext != ext || cache.dark != dark {
            cache.lines.clear();
        } else if cache.text == text {
            return;
        }
        let (theme, look) = if dark { (&self.dark, &DARK) } else { (&self.light, &LIGHT) };
        let plain = Ink { colour: look.text, bold: false };
        cache.dark = dark;
        ext.clone_into(&mut cache.ext);
        text.clone_into(&mut cache.text);
        cache.spans.clear();
        if text.len() > MAX_BYTES {
            cache.lines.clear();
            cache.spans.push((plain, 0..text.len()));
            return;
        }

        let highlighter = Highlighter::new(theme);
        let mut state = State {
            parse: ParseState::new(self.syntax(ext)),
            highlight: HighlightState::new(&highlighter, ScopeStack::new()),
        };
        let new: Vec<&str> = text.split_inclusive('\n').collect();
        let old = std::mem::take(&mut cache.lines);
        let same_start = new.iter().zip(&old).take_while(|(n, o)| **n == o.text).count();
        // How far a line moved from its old index, for lines after the edit.
        let shift = new.len() as isize - old.len() as isize;
        let mut old: Vec<Option<Line>> = old.into_iter().map(Some).collect();
        let mut lines = Vec::with_capacity(new.len());

        for (i, text) in new.iter().enumerate() {
            let source = if i < same_start { i as isize } else { i as isize - shift };
            let reusable = usize::try_from(source)
                .ok()
                .and_then(|s| old.get_mut(s))
                .and_then(|slot| slot.take_if(|l| l.text == *text && (i < same_start || l.before == state)));
            let line = match reusable {
                Some(line) => {
                    // The state after this line is the state before the next old one.
                    let next = old.get(source as usize + 1).and_then(Option::as_ref);
                    match next {
                        Some(next) => state = next.before.clone(),
                        None => {
                            self.line(&highlighter, &mut state, text, plain);
                        }
                    }
                    line
                }
                None => {
                    let before = state.clone();
                    let spans = self.line(&highlighter, &mut state, text, plain);
                    Line { text: (*text).to_owned(), before, spans }
                }
            };
            lines.push(line);
        }

        let mut offset = 0;
        for line in &lines {
            for (ink, r) in &line.spans {
                let r = r.start + offset..r.end + offset;
                match cache.spans.last_mut() {
                    Some((i, last)) if i == ink => last.end = r.end,
                    _ => cache.spans.push((*ink, r)),
                }
            }
            offset += line.text.len();
        }
        cache.lines = lines;
    }

    /// Bring the colours of the code on a page of prose up to date.
    pub fn update_code(&self, cache: &mut Cache, ext: &str, dark: bool, text: &str) {
        cache.update_chunks(ext, text);
        if cache.coloured.replace((cache.cuts, dark)) == Some((cache.cuts, dark)) {
            return;
        }
        cache.code.clear();
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        cache.inside.resize_with(cache.chunks.len(), Cache::default);
        for (chunk, inside) in cache.chunks.iter().zip(&mut cache.inside) {
            let ext = match chunk.language {
                Some(Language::R) => "r",
                Some(Language::Python) => "py",
                None => continue,
            };
            let place = |line: usize| starts.get(line).copied().unwrap_or(text.len());
            let (from, to) = (place(chunk.lines.start), place(chunk.lines.end));
            self.update(inside, ext, dark, &text[from..to]);
            cache.code.extend(inside.spans.iter().map(|(ink, r)| (*ink, r.start + from..r.end + from)));
        }
    }

    fn line(&self, h: &Highlighter<'_>, state: &mut State, text: &str, plain: Ink) -> Vec<(Ink, Range<usize>)> {
        let Ok(ops) = state.parse.parse_line(text, &self.set) else {
            return vec![(plain, 0..text.len())];
        };
        RangedHighlightIterator::new(&mut state.highlight, &ops, text, h)
            .map(|(style, _, range)| {
                let c = style.foreground;
                let ink = Ink { colour: Color32::from_rgb(c.r, c.g, c.b), bold: style.font_style.contains(FontStyle::BOLD) };
                (ink, range)
            })
            .collect()
    }
}

/// The comment marker used by Ctrl+/.
pub fn comment_marker(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "rs" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "c" | "h" | "cpp" | "hpp" | "cs" | "go"
        | "java" | "kt" | "swift" | "php" | "scala" | "jsonc" => "//",
        "py" | "pyi" | "rb" | "sh" | "bash" | "ps1" | "psm1" | "yaml" | "yml" | "toml" | "r"
        | "jl" | "pl" | "conf" => "#",
        "sql" | "lua" | "hs" => "--",
        "ini" => ";",
        _ => return None,
    })
}

impl Cache {
    /// Bring `chunks` up to date.
    pub fn update_chunks(&mut self, ext: &str, text: &str) {
        if self.cut.0 != ext || self.cut.1 != text {
            self.chunks = chunks::find(ext, text);
            self.cut = (ext.to_owned(), text.to_owned());
            self.cuts += 1;
        }
    }

    /// Bring `parts` up to date.
    pub fn update_page(&mut self, text: &str) {
        if self.page != text || self.parts.is_empty() {
            self.parts = prose::parts(text);
            text.clone_into(&mut self.page);
        }
    }
}

/// Keywords stand out by weight. Colour marks the things a program is about: names and values.
fn colours(look: &Look) -> Theme {
    let colour = |c: Color32| Color { r: c.r(), g: c.g(), b: c.b(), a: 255 };
    let item = |scope: &str, c: Color32, style: FontStyle| ThemeItem {
        scope: ScopeSelectors::from_str(scope).expect("valid scope selector"),
        style: StyleModifier { foreground: Some(colour(c)), font_style: Some(style), ..Default::default() },
    };
    let (plain, bold, code) = (FontStyle::empty(), FontStyle::BOLD, &look.code);
    Theme {
        settings: ThemeSettings { foreground: Some(colour(look.text)), ..Default::default() },
        scopes: vec![
            item("comment, punctuation.definition.comment", code.comment, plain),
            item("string, punctuation.definition.string", code.string, plain),
            item("constant.numeric, constant.language, constant.character", code.number, plain),
            item("keyword, storage, entity.name.tag, keyword.other.name", look.text, bold),
            item("keyword.operator", look.text, plain),
            item("storage.type.function, storage.type.class, storage.type.struct", look.text, bold),
            item("entity.name.function, support.function, support.macro", code.function, plain),
            item("entity.name, support.type, support.class, entity.other.inherited-class", code.kind, plain),
            item("entity.name.tag", look.text, bold),
            item("entity.other.attribute-name", code.function, plain),
            item("meta.annotation, meta.attribute", code.comment, plain),
            item("markup.heading, entity.name.section", look.text, bold),
            item("markup.raw", code.string, plain),
            item("markup.underline.link", look.accent, plain),
        ],
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_result_matches_a_fresh_one() {
        let s = Syntaxes::load();
        let versions = [
            "fn main() {\n    let a = \"x\";\n    // hi\n}\n",
            "fn main() {\n    let a = \"x;\n    // hi\n}\n",
            "/* fn main() {\n    let a = \"x;\n    // hi\n}\n",
            "/* fn main() {\n    let */ a = 1;\n    // hi\n}\nstruct A;",
            "struct A;",
            "",
            "// é\nstruct A;\nfn b() {}\n",
            "// é\nfn b() {}\n",
        ];
        let mut cache = Cache::default();
        for (i, (text, dark)) in versions.iter().zip([false, false, false, true, true, true, false, false]).enumerate() {
            s.update(&mut cache, "rs", dark, text);
            let mut fresh = Cache::default();
            s.update(&mut fresh, "rs", dark, text);
            assert_eq!(cache.spans, fresh.spans, "version {i}");
            let covered: usize = cache.spans.iter().map(|(_, r)| r.len()).sum();
            assert_eq!(covered, text.len());
        }
    }

    #[test]
    fn code_is_coloured() {
        let (s, dark) = (Syntaxes::load(), false);
        for (ext, text) in [("rs", "let a = 1;"), ("py", "def f(): return 'a'"), ("ts", "const a = 1"), ("toml", "a = 1")] {
            let mut cache = Cache::default();
            s.update(&mut cache, ext, dark, text);
            assert!(cache.spans.len() > 1, "{ext} is not highlighted");
        }
    }

    #[test]
    fn keywords_are_heavier_not_coloured() {
        let s = Syntaxes::load();
        for (dark, look) in [(false, &LIGHT), (true, &DARK)] {
            for (ext, text) in [("rs", "return x"), ("py", "return x"), ("ts", "return x")] {
                let mut cache = Cache::default();
                s.update(&mut cache, ext, dark, text);
                assert_eq!(cache.spans[0], (Ink { colour: look.text, bold: true }, 0..6), "{ext}");
                assert!(cache.spans[1..].iter().all(|(ink, _)| !ink.bold), "{ext}");
            }
        }
    }
}
