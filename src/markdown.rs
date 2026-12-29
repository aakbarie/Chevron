//! Reads Markdown for people who only want to read it: as blocks to draw, or as a web page that stands alone.

use std::ops::Range;

use base64::Engine;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};

/// Words that look the same.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Span {
    pub text: String,
    pub strong: bool,
    pub slanted: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Block {
    /// Level 1 to 6.
    Heading(u8, Vec<Span>),
    Text(Vec<Span>),
    Code(String),
    Picture { file: String, about: String },
    /// The first row is the head.
    Table(Vec<Vec<Vec<Span>>>),
    Rule,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Dot,
    Number(u64),
}

/// A block and where it stands.
#[derive(Clone, PartialEq, Debug)]
pub struct Placed {
    /// How many lists it is in.
    pub depth: usize,
    /// It begins a point of a list.
    pub mark: Option<Mark>,
    pub quoted: bool,
    pub block: Block,
}

/// Something that a text points at.
#[derive(Clone, PartialEq, Debug)]
pub struct Target {
    pub to: String,
    pub picture: bool,
    pub words: String,
}

fn parser(text: &str) -> Parser<'_> {
    Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS)
}

pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// Take a page apart. What isn't Markdown, such as HTML and comments, is left out.
pub fn read(text: &str) -> Vec<Placed> {
    let mut out = Reader::default();
    for event in parser(text) {
        out.take(event);
    }
    out.finish();
    out.blocks
}

#[derive(Default)]
struct Reader {
    blocks: Vec<Placed>,
    spans: Vec<Span>,
    look: Span,
    /// The next number of each list around this place, or nothing for one with dots.
    lists: Vec<Option<u64>>,
    mark: Option<Mark>,
    quotes: usize,
    heading: Option<u8>,
    code: Option<String>,
    picture: Option<(String, String)>,
    table: Option<Vec<Vec<Vec<Span>>>>,
    hidden: bool,
}

impl Reader {
    fn put(&mut self, block: Block) {
        self.blocks.push(Placed { depth: self.lists.len(), mark: self.mark.take(), quoted: self.quotes > 0, block });
    }

    /// The words so far become a block.
    fn finish(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        while let Some(last) = spans.last_mut() {
            last.text.truncate(last.text.trim_end().len());
            if !last.text.is_empty() {
                break;
            }
            spans.pop();
        }
        if spans.is_empty() {
            return;
        }
        self.put(match self.heading {
            Some(level) => Block::Heading(level, spans),
            None => Block::Text(spans),
        });
    }

    fn say(&mut self, text: &str, code: bool) {
        if self.hidden {
            return;
        }
        if let Some((_, about)) = &mut self.picture {
            return about.push_str(text);
        }
        if let Some(all) = &mut self.code {
            return all.push_str(text);
        }
        let look = Span { text: String::new(), code, ..self.look.clone() };
        match self.spans.last_mut() {
            Some(last) if (Span { text: String::new(), ..last.clone() }) == look => last.text.push_str(text),
            _ => self.spans.push(Span { text: text.to_owned(), ..look }),
        }
    }

    fn take(&mut self, event: Event) {
        match event {
            Event::Text(text) => self.say(&text, false),
            Event::Code(text) => self.say(&text, true),
            Event::SoftBreak => self.say(" ", false),
            Event::HardBreak => self.say("\n", false),
            Event::Rule => self.put(Block::Rule),
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    self.finish();
                    self.heading = Some(match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        _ => 4,
                    });
                }
                Tag::List(first) => {
                    self.finish();
                    self.lists.push(first);
                }
                Tag::Item => {
                    self.finish();
                    self.mark = Some(match self.lists.last_mut() {
                        Some(Some(next)) => {
                            *next += 1;
                            Mark::Number(*next - 1)
                        }
                        _ => Mark::Dot,
                    });
                }
                Tag::BlockQuote(_) => {
                    self.finish();
                    self.quotes += 1;
                }
                Tag::CodeBlock(_) => {
                    self.finish();
                    self.code = Some(String::new());
                }
                Tag::Image { dest_url, .. } => self.picture = Some((dest_url.into_string(), String::new())),
                Tag::Link { dest_url, .. } => self.look.link = Some(dest_url.into_string()),
                Tag::Strong => self.look.strong = true,
                Tag::Emphasis => self.look.slanted = true,
                Tag::Table(_) => {
                    self.finish();
                    self.table = Some(Vec::new());
                }
                Tag::TableHead | Tag::TableRow => self.table.iter_mut().for_each(|t| t.push(Vec::new())),
                Tag::MetadataBlock(_) => self.hidden = true,
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => self.finish(),
                TagEnd::Heading(_) => {
                    self.finish();
                    self.heading = None;
                }
                TagEnd::Item => {
                    self.finish();
                    self.mark = None;
                }
                TagEnd::List(_) => {
                    self.finish();
                    self.lists.pop();
                }
                TagEnd::BlockQuote(_) => {
                    self.finish();
                    self.quotes = self.quotes.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    let code = self.code.take().unwrap_or_default();
                    self.put(Block::Code(code.trim_end_matches('\n').to_owned()));
                }
                // A picture stands alone, also in the middle of a sentence.
                TagEnd::Image => {
                    if let Some((file, about)) = self.picture.take() {
                        self.finish();
                        self.put(Block::Picture { file, about: about.trim().to_owned() });
                    }
                }
                TagEnd::Link => self.look.link = None,
                TagEnd::Strong => self.look.strong = false,
                TagEnd::Emphasis => self.look.slanted = false,
                TagEnd::TableCell => {
                    let cell = std::mem::take(&mut self.spans);
                    if let Some(row) = self.table.as_mut().and_then(|t| t.last_mut()) {
                        row.push(cell);
                    }
                }
                TagEnd::Table => {
                    if let Some(rows) = self.table.take() {
                        self.put(Block::Table(rows));
                    }
                }
                TagEnd::MetadataBlock(_) => self.hidden = false,
                _ => {}
            },
            _ => {}
        }
    }
}

/// Every link and picture, in the order in which they appear.
pub fn targets(text: &str) -> Vec<Target> {
    let mut out: Vec<Target> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for event in parser(text) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                open.push(out.len());
                out.push(Target { to: dest_url.into_string(), picture: true, words: String::new() });
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                open.push(out.len());
                out.push(Target { to: dest_url.into_string(), picture: false, words: String::new() });
            }
            Event::End(TagEnd::Image | TagEnd::Link) => _ = open.pop(),
            Event::Text(text) | Event::Code(text) => open.iter().for_each(|i| out[*i].words.push_str(&text)),
            _ => {}
        }
    }
    out
}

/// Where a link inside of a project leads, as a path from its top. `None` for what is elsewhere.
pub fn file_of(page: &str, to: &str) -> Option<String> {
    let to = to.split(['#', '?']).next().unwrap_or_default();
    if to.is_empty() || to.starts_with(['/', '\\']) || to.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = page.rsplit_once('/').map(|(folder, _)| folder.split('/').collect()).unwrap_or_default();
    let to = decoded(to);
    for part in to.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            part => parts.push(part),
        }
    }
    Some(parts.join("/")).filter(|p| !p.is_empty())
}

/// `a%20b` means `a b`.
fn decoded(text: &str) -> String {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let digits = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten().and_then(|d| u8::from_str_radix(d, 16).ok());
        out.push(digits.unwrap_or(bytes[i]));
        i += if digits.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// Whether a link may be opened in the browser.
pub fn is_web(to: &str) -> bool {
    let to = to.trim().to_ascii_lowercase();
    to.starts_with("https://") || to.starts_with("http://") || to.starts_with("mailto:")
}

/// What links call a heading: `#how-to-run-code`. GitHub makes the same names.
pub fn anchor(words: &str) -> String {
    let kept = |c: &char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_');
    words.trim().to_lowercase().chars().filter(kept).map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// The part of a page that a link leads to.
pub fn part_of(to: &str) -> Option<&str> {
    to.split_once('#').map(|(_, part)| part).filter(|part| !part.is_empty())
}

/// Headings get their names, so that the list of contents works outside of Chevron as well.
fn name_headings(events: &mut [Event]) {
    let mut start = None;
    let mut words = String::new();
    for i in 0..events.len() {
        match &events[i] {
            Event::Start(Tag::Heading { .. }) => (start, words) = (Some(i), String::new()),
            Event::Text(text) | Event::Code(text) if start.is_some() => words.push_str(text),
            Event::End(TagEnd::Heading(_)) => {
                if let Some(Event::Start(Tag::Heading { id, .. })) = start.take().map(|at| &mut events[at]) {
                    *id = Some(anchor(&words).into());
                }
            }
            _ => {}
        }
    }
}

/// The byte range of the words of each span, once they follow each other.
pub fn ranges(spans: &[Span]) -> Vec<Range<usize>> {
    let mut at = 0;
    spans.iter().map(|s| { let start = at; at += s.text.len(); start..at }).collect()
}

const STYLE: &str = "\
:root{color-scheme:light dark}
body{max-width:42rem;margin:4rem auto;padding:0 1.5rem;font:1.1rem/1.6 'EB Garamond',Georgia,serif;color:#1d1d1f;background:#fff}
h1,h2,h3{line-height:1.2;font-weight:500;margin:2.6rem 0 .8rem}h1{font-size:2.6rem;margin-top:0}h2{font-size:1.7rem}h3{font-size:1.25rem}
code,pre{font:.85em/1.6 ui-monospace,Consolas,monospace}pre{background:#f5f5f7;border-radius:10px;padding:1rem;overflow:auto}
img{display:block;max-width:100%;border:1px solid #e3e3e8;border-radius:10px;margin:1.4rem 0}
table{border-collapse:collapse;width:100%}td,th{text-align:left;padding:.45rem .8rem .45rem 0;border-bottom:1px solid #e3e3e8;vertical-align:top}
li{margin:.35rem 0}a{color:#0057b8}
@media(prefers-color-scheme:dark){body{color:#d5d5da;background:#1c1c1e}pre{background:#2a2a2d}img,td,th{border-color:#3a3a3e}a{color:#7ab0f0}}
@media print{body{margin:0 auto}h2,h3{break-after:avoid}img,pre{break-inside:avoid}}
";

fn safe(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One file that anybody can open: the pictures are inside, and nothing in it runs or loads from elsewhere.
/// `picture` gives the bytes of a PNG for an address on the page.
pub fn web_page(title: &str, text: &str, picture: impl Fn(&str) -> Option<Vec<u8>>) -> String {
    let mut missing = 0;
    let mut lost: Vec<String> = Vec::new();
    let mut events: Vec<Event> = Vec::new();
    // Links that lead nowhere outside of the project keep their words only.
    let mut dead = Vec::new();
    for event in parser(text) {
        match event {
            Event::Html(_) | Event::InlineHtml(_) | Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock) => {}
            Event::Start(Tag::Image { link_type, dest_url, id, .. }) => match picture(&dest_url) {
                Some(bytes) => {
                    let inside = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
                    events.push(Event::Start(Tag::Image { link_type, dest_url: inside.into(), title: CowStr::from(""), id }));
                }
                None => {
                    missing += 1;
                    lost.push(String::new());
                }
            },
            Event::End(TagEnd::Image) if missing > 0 => {
                missing -= 1;
                let words = lost.pop().unwrap_or_default();
                events.push(Event::Start(Tag::Emphasis));
                events.push(Event::Text(format!("[Picture: {}]", words.trim()).into()));
                events.push(Event::End(TagEnd::Emphasis));
            }
            Event::Text(words) | Event::Code(words) if missing > 0 => lost.iter_mut().for_each(|l| l.push_str(&words)),
            Event::Start(Tag::Link { ref dest_url, .. }) => {
                dead.push(!is_web(dest_url) && !dest_url.starts_with('#'));
                if dead.last() == Some(&false) {
                    events.push(event);
                }
            }
            Event::End(TagEnd::Link) => {
                if dead.pop() == Some(false) {
                    events.push(event);
                }
            }
            Event::Start(Tag::CodeBlock(_)) => events.push(Event::Start(Tag::CodeBlock(CodeBlockKind::Indented))),
            event => events.push(event),
        }
    }
    name_headings(&mut events);
    let mut body = String::new();
    html::push_html(&mut body, events.into_iter());
    format!("<!DOCTYPE html>\n<html lang=\"en\">\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width\">\n<title>{}</title>\n<style>\n{STYLE}</style>\n{body}</html>\n", safe(title))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(text: &str) -> Vec<String> {
        let mark = |p: &Placed| match p.mark {
            Some(Mark::Dot) => "• ".to_owned(),
            Some(Mark::Number(n)) => format!("{n}. "),
            None => String::new(),
        };
        let block = |b: &Block| match b {
            Block::Heading(level, s) => format!("h{level} {}", plain(s)),
            Block::Text(s) => plain(s),
            Block::Code(c) => format!("code {c}"),
            Block::Picture { file, about } => format!("picture {file}: {about}"),
            Block::Table(rows) => format!("table {}", rows.iter().map(|r| r.iter().map(|c| plain(c)).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join(" / ")),
            Block::Rule => "rule".into(),
        };
        read(text).iter().map(|p| format!("{}{}{}{}", "  ".repeat(p.depth), if p.quoted { "> " } else { "" }, mark(p), block(&p.block))).collect()
    }

    #[test]
    fn a_page_is_taken_apart() {
        let text = "---\ntitle: x\n---\n# A *b*\n\nOne\ntwo **three**.\n\n<!-- hidden -->\n\n1. First\n\n   ![What is seen](images/a.png)\n\n   Then this.\n2. Second\n   - deep\n\n> Quoted\n\n```r\nx <- 1\n```\n\n| a | `b` |\n|---|---|\n| 1 | 2 |\n\n---\n";
        assert_eq!(told(text), [
            "h1 A b", "One two three.", "  1. First", "  picture images/a.png: What is seen", "  Then this.", "  2. Second", "    • deep",
            "> Quoted", "code x <- 1", "table a|b / 1|2", "rule",
        ]);
        let Block::Text(spans) = &read("a **b** `c` [d](e)")[0].block else { panic!() };
        let looks: Vec<_> = spans.iter().map(|s| (s.text.as_str(), s.strong, s.code, s.link.as_deref())).collect();
        assert_eq!(looks, [("a ", false, false, None), ("b", true, false, None), (" ", false, false, None), ("c", false, true, None), (" ", false, false, None), ("d", false, false, Some("e"))]);
        assert!(read("").is_empty() && read("<div>\n</div>").is_empty());
    }

    #[test]
    fn links_lead_to_files_inside_the_project_only() {
        assert_eq!(file_of("docs/user-guide.md", "images/a%20b.png#x").as_deref(), Some("docs/images/a b.png"));
        assert_eq!(file_of("docs/user-guide.md", "../README.md").as_deref(), Some("README.md"));
        assert_eq!(file_of("README.md", "./docs/user-guide.md").as_deref(), Some("docs/user-guide.md"));
        for elsewhere in ["https://example.org/a.png", "#part", "../secret.txt", "/etc/passwd", "C:/x", "\\\\server\\x", "mailto:a@b.c", ""] {
            assert_eq!(file_of("README.md", elsewhere), None, "{elsewhere}");
        }
        assert!(is_web("HTTPS://a.b") && is_web("mailto:a@b.c") && !is_web("javascript:alert(1)") && !is_web("file:///c:/x"));
        let found = targets("[a `b`](c.md) and ![d](e.png)");
        assert_eq!(found, [Target { to: "c.md".into(), picture: false, words: "a b".into() }, Target { to: "e.png".into(), picture: true, words: "d".into() }]);
    }

    #[test]
    fn links_lead_to_a_heading() {
        assert_eq!(anchor("How to run `code`, step by step"), "how-to-run-code-step-by-step");
        assert_eq!(anchor(" What’s new? Größe "), "whats-new-größe");
        assert_eq!((part_of("a.md#b"), part_of("#b"), part_of("a.md"), part_of("a.md#")), (Some("b"), Some("b"), None, None));
        let page = web_page("A", "[Go](#how-to-run-code)\n\n## How to run `code`\n\nText\n", |_| None);
        assert!(page.contains("href=\"#how-to-run-code\"") && page.contains("<h2 id=\"how-to-run-code\">"), "{page}");
    }

    #[test]
    fn a_web_page_stands_alone_and_runs_nothing() {
        let text = "# Guide\n\n<script>alert(1)</script>\n\nHi <b onclick=\"x\">you</b> [bad](javascript:alert(2)) [good](https://example.org) [file](../a.md)\n\n![Start page](images/a.png)\n![Not there](images/b.png)\n";
        let page = web_page("A <Guide>", text, |f| (f == "images/a.png").then(|| b"png".to_vec()));
        assert!(page.contains("<title>A &lt;Guide&gt;</title>"));
        assert!(page.contains("<img src=\"data:image/png;base64,cG5n\" alt=\"Start page\""), "{page}");
        assert!(page.contains("[Picture: Not there]") && page.contains("href=\"https://example.org\""), "{page}");
        for bad in ["<script", "onclick", "javascript:", "images/", "../a.md"] {
            assert!(!page.contains(bad), "{bad}: {page}");
        }
    }
}
