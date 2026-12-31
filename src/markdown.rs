//! Reads Markdown for people who only want to read it: as blocks to draw, or as a web page that stands alone.

use std::collections::HashMap;
use std::ops::Range;

use base64::Engine;
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, html};

use crate::tags::{self, Piece};
use crate::{maths, memory};

/// Words that look the same.
#[derive(Clone, PartialEq, Default, Debug, Hash)]
pub struct Span {
    pub text: String,
    pub strong: bool,
    pub slanted: bool,
    pub code: bool,
    pub struck: bool,
    /// Above the line, or below it.
    pub raised: i8,
    pub link: Option<String>,
    /// The link leads to a note or a tag, by its name.
    pub note: bool,
}

/// The side of a column on which its words are lined up.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Side {
    Left,
    Middle,
    Right,
}

#[derive(Clone, PartialEq, Debug, Hash)]
pub enum Block {
    /// Level 1 to 6.
    Heading(u8, Vec<Span>),
    Text(Vec<Span>),
    /// Who wrote the page, and when.
    Small(String),
    /// A formula with a line of its own.
    Formula(Vec<Span>),
    Code { language: String, text: String },
    /// A click on it can lead somewhere.
    Picture { file: String, about: String, link: Option<String> },
    /// The first row is the head.
    Table { sides: Vec<Side>, rows: Vec<Vec<Vec<Span>>> },
    Rule,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Dot,
    Number(u64),
    /// Something to do, and where its brackets are in the text.
    Task { done: bool, at: usize },
}

/// A block and where it stands.
#[derive(Clone, PartialEq, Debug)]
pub struct Placed {
    /// How many lists it is in.
    pub depth: usize,
    /// It begins a point of a list.
    pub mark: Option<Mark>,
    /// The quotations it is in: how many lists were around each of them.
    pub quotes: Vec<usize>,
    /// What links call this place.
    pub name: Option<String>,
    /// Where it is in the text.
    pub at: Range<usize>,
    pub block: Block,
}

/// Something that a text points at.
#[derive(Clone, PartialEq, Debug)]
pub struct Target {
    pub to: String,
    pub picture: bool,
    pub words: String,
}

/// What a page may contain besides Markdown.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Taste {
    /// `#tags` lead to the notes that have them.
    pub tags: bool,
    /// Quarto and R Markdown have signs of their own.
    pub report: bool,
    /// A new line starts a new line, as in a message.
    pub lines: bool,
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

fn parser(text: &str) -> Parser<'_> {
    Parser::new_ext(text, options())
}

pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// Take a page apart. Of HTML, words and pictures are left, and nothing else.
pub fn read(text: &str) -> Vec<Placed> {
    read_as(text, Taste::default())
}

pub fn read_as(text: &str, taste: Taste) -> Vec<Placed> {
    let wanted = options() | Options::ENABLE_WIKILINKS | Options::ENABLE_GFM | Options::ENABLE_MATH;
    let blanked;
    let mut text = text;
    if taste.report {
        blanked = without_fences(text);
        text = &blanked;
    }
    let mut out = Reader { taste, ..Default::default() };
    for (event, at) in Parser::new_ext(text, wanted).into_offset_iter() {
        out.now = at;
        out.take(event);
    }
    out.end()
}

/// Quarto puts `:::` around parts of a page. These lines turn into spaces, so that everything else stays where it is.
fn without_fences(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut code = false;
    for line in text.split_inclusive('\n') {
        code ^= line.trim_start().starts_with("```");
        if !code && line.trim_start().starts_with(":::") {
            out.extend(line.bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }));
        } else {
            out.push_str(line);
        }
    }
    out
}

#[derive(Default)]
struct Reader {
    taste: Taste,
    blocks: Vec<Placed>,
    spans: Vec<Span>,
    look: Span,
    /// The same, as far as HTML decides about it.
    dressed: Span,
    /// The next number of each list around this place, or nothing for one with dots.
    lists: Vec<Option<u64>>,
    mark: Option<Mark>,
    quotes: Vec<usize>,
    heading: Option<u8>,
    /// What the heading wants to be called.
    called: Option<String>,
    names: HashMap<String, usize>,
    code: Option<(String, String)>,
    picture: Option<(String, String)>,
    table: Option<(Vec<Side>, Vec<Vec<Vec<Span>>>)>,
    /// What the page says about itself, before it begins.
    front: Option<String>,
    settings: String,
    html: Option<String>,
    /// Footnotes in the order in which they are mentioned, and what they say. While one is read, the page waits.
    mentioned: Vec<String>,
    notes: Vec<(String, Vec<Placed>)>,
    note: Option<(String, Vec<Placed>)>,
    /// The place of the current event, and of the words so far.
    now: Range<usize>,
    from: Option<usize>,
    to: usize,
}

impl Reader {
    fn put_at(&mut self, block: Block, to: usize) {
        let from = self.from.take().unwrap_or(self.now.start);
        let name = match &block {
            Block::Heading(_, words) => {
                let name = self.called.take().unwrap_or_else(|| anchor(&plain(words)));
                // The second one with the same words gets a number, like on GitHub.
                let before = self.names.entry(name.clone()).or_default();
                *before += 1;
                Some(if *before > 1 { format!("{name}-{}", *before - 1) } else { name })
            }
            _ => None,
        };
        self.blocks.push(Placed { depth: self.lists.len(), mark: self.mark.take(), quotes: self.quotes.clone(), name, at: from..to.max(from), block });
    }

    fn put(&mut self, block: Block) {
        self.put_at(block, self.now.end);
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
        let spans = self.complete(spans);
        let block = match self.heading {
            Some(level) => Block::Heading(level, spans),
            None => Block::Text(spans),
        };
        self.put_at(block, self.to);
    }

    /// Find what only shows once all words are there.
    fn complete(&self, spans: Vec<Span>) -> Vec<Span> {
        let spans = linked(spans, self.taste.tags);
        if self.taste.report { raised(spans) } else { spans }
    }

    /// How words look at this place.
    fn dress(&self) -> Span {
        let (a, b) = (&self.look, &self.dressed);
        Span {
            text: String::new(),
            strong: a.strong || b.strong,
            slanted: a.slanted || b.slanted,
            code: a.code || b.code,
            struck: a.struck || b.struck,
            raised: if a.raised != 0 { a.raised } else { b.raised },
            link: a.link.clone().or_else(|| b.link.clone()),
            note: a.note,
        }
    }

    fn push(&mut self, span: Span) {
        self.from.get_or_insert(self.now.start);
        self.to = self.now.end;
        match self.spans.last_mut() {
            Some(last) if (Span { text: String::new(), ..last.clone() }) == (Span { text: String::new(), ..span.clone() }) => last.text.push_str(&span.text),
            _ => self.spans.push(span),
        }
    }

    fn say(&mut self, text: &str, code: bool) {
        if let Some(front) = &mut self.front {
            return front.push_str(text);
        }
        if let Some((_, about)) = &mut self.picture {
            return about.push_str(text);
        }
        if let Some((_, all)) = &mut self.code {
            return all.push_str(text);
        }
        let look = self.dress();
        self.push(Span { text: text.to_owned(), code: code || look.code, ..look });
    }

    fn list(&mut self, first: Option<u64>) {
        self.finish();
        self.lists.push(first);
    }

    fn item(&mut self) {
        self.finish();
        self.from = Some(self.now.start);
        self.mark = Some(match self.lists.last_mut() {
            Some(Some(next)) => {
                *next += 1;
                Mark::Number(*next - 1)
            }
            _ => Mark::Dot,
        });
    }

    fn leave_item(&mut self) {
        self.finish();
        self.mark = None;
        self.from = None;
    }

    fn leave_list(&mut self) {
        self.finish();
        self.lists.pop();
    }

    fn show_picture(&mut self, file: String, about: &str) {
        let about = about.trim().to_owned();
        let link = self.dress().link;
        // Pictures from elsewhere are not loaded. Those that are links are mostly small signs in a row, and they stay in their line.
        if self.table.is_some() || link.is_some() && is_web(&file) {
            let words = if about.is_empty() { file.rsplit('/').next().unwrap_or(&file).to_owned() } else { about };
            let look = self.dress();
            return self.push(Span { text: words, link: link.or(Some(file)), ..look });
        }
        // A picture stands alone, also in the middle of a sentence.
        self.finish();
        self.put(Block::Picture { file, about, link });
    }

    fn row(&mut self) {
        if let Some((_, rows)) = &mut self.table {
            rows.push(Vec::new());
        }
    }

    fn cell(&mut self) {
        let cell = std::mem::take(&mut self.spans);
        let cell = self.complete(cell);
        if let Some(row) = self.table.as_mut().and_then(|t| t.1.last_mut()) {
            row.push(cell);
        }
    }

    fn leave_table(&mut self) {
        if let Some((sides, mut rows)) = self.table.take() {
            rows.retain(|r| !r.is_empty());
            if !rows.is_empty() {
                self.put(Block::Table { sides, rows });
            }
        }
    }

    fn formula(&mut self, tex: &str, alone: bool) {
        let words = maths::spans(tex);
        if alone {
            self.finish();
            return self.put(match words {
                Some(spans) => Block::Formula(spans),
                None => Block::Code { language: "tex".into(), text: tex.trim().to_owned() },
            });
        }
        // Two prices in a sentence are no formula.
        let is_sentence = tex.starts_with(|c: char| c.is_ascii_digit()) && !tex.contains('\\') && tex.split_whitespace().any(|w| w.len() > 1 && w.chars().all(char::is_alphabetic));
        if is_sentence {
            return self.say(&format!("${tex}$"), false);
        }
        let look = self.dress();
        match words {
            Some(spans) => spans.into_iter().for_each(|s| self.push(Span { strong: s.strong || look.strong, link: look.link.clone(), struck: look.struck, ..s })),
            None => self.push(Span { text: tex.to_owned(), code: true, ..look }),
        }
    }

    fn take(&mut self, event: Event) {
        match event {
            Event::Text(text) => self.say(&text, false),
            Event::Code(text) => self.say(&text, true),
            Event::InlineMath(tex) => self.formula(&tex, false),
            Event::DisplayMath(tex) => self.formula(&tex, true),
            Event::SoftBreak => self.say(if self.taste.lines { "\n" } else { " " }, false),
            Event::HardBreak => self.say("\n", false),
            Event::Rule => {
                self.finish();
                self.put(Block::Rule);
            }
            Event::TaskListMarker(done) => self.mark = Some(Mark::Task { done, at: self.now.start }),
            Event::FootnoteReference(name) => {
                let known = self.mentioned.iter().position(|n| **n == *name);
                let number = known.unwrap_or_else(|| {
                    self.mentioned.push(name.to_string());
                    self.mentioned.len() - 1
                });
                let look = self.dress();
                self.push(Span { text: (number + 1).to_string(), raised: 1, link: Some(format!("#{}", note_name(&name))), ..look });
            }
            Event::Html(html) => match &mut self.html {
                Some(all) => all.push_str(&html),
                None => self.elements(&html),
            },
            Event::InlineHtml(html) => self.elements(&html),
            Event::Start(tag) => match tag {
                Tag::Paragraph => _ = self.from.get_or_insert(self.now.start),
                Tag::Heading { level, id, .. } => {
                    self.finish();
                    self.from.get_or_insert(self.now.start);
                    self.heading = Some(level as u8);
                    self.called = id.map(|id| id.to_string()).filter(|id| !id.is_empty());
                }
                Tag::List(first) => self.list(first),
                Tag::Item => self.item(),
                Tag::BlockQuote(kind) => {
                    self.finish();
                    self.quotes.push(self.lists.len());
                    if let Some(kind) = kind {
                        let word = match kind {
                            BlockQuoteKind::Note => "Note",
                            BlockQuoteKind::Tip => "Tip",
                            BlockQuoteKind::Important => "Important",
                            BlockQuoteKind::Warning => "Warning",
                            BlockQuoteKind::Caution => "Caution",
                        };
                        self.put_at(Block::Text(vec![Span { text: word.into(), strong: true, ..Default::default() }]), self.now.start);
                    }
                }
                Tag::CodeBlock(kind) => {
                    self.finish();
                    let language = match kind {
                        CodeBlockKind::Fenced(info) => language(&info),
                        CodeBlockKind::Indented => String::new(),
                    };
                    self.code = Some((language, String::new()));
                }
                Tag::HtmlBlock => {
                    self.finish();
                    self.html = Some(String::new());
                }
                Tag::Image { dest_url, .. } => self.picture = Some((dest_url.into_string(), String::new())),
                Tag::Link { dest_url, link_type, .. } => {
                    self.look.note = matches!(link_type, LinkType::WikiLink { .. });
                    self.look.link = Some(dest_url.into_string());
                }
                Tag::Strong => self.look.strong = true,
                Tag::Emphasis => self.look.slanted = true,
                Tag::Strikethrough => self.look.struck = true,
                Tag::Table(sides) => {
                    self.finish();
                    let side = |a: &Alignment| match a {
                        Alignment::Center => Side::Middle,
                        Alignment::Right => Side::Right,
                        Alignment::Left | Alignment::None => Side::Left,
                    };
                    self.table = Some((sides.iter().map(side).collect(), Vec::new()));
                }
                Tag::TableHead | Tag::TableRow => self.row(),
                Tag::FootnoteDefinition(name) => {
                    self.finish();
                    self.note = Some((name.to_string(), std::mem::take(&mut self.blocks)));
                }
                Tag::MetadataBlock(_) => self.front = Some(String::new()),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => {
                    self.finish();
                    self.dressed = Span::default();
                }
                TagEnd::Heading(_) => {
                    self.finish();
                    (self.heading, self.called, self.from) = (None, None, None);
                    self.dressed = Span::default();
                }
                TagEnd::Item => self.leave_item(),
                TagEnd::List(_) => self.leave_list(),
                TagEnd::BlockQuote(_) => {
                    self.finish();
                    self.quotes.pop();
                }
                TagEnd::CodeBlock => {
                    if let Some((language, code)) = self.code.take() {
                        self.put(Block::Code { language, text: code.trim_end_matches('\n').to_owned() });
                    }
                }
                TagEnd::HtmlBlock => {
                    if let Some(html) = self.html.take() {
                        self.elements(&html);
                        // A sentence can go on in Markdown after a tag that was opened, but no tag reaches further than that.
                        self.finish();
                        self.dressed = Span::default();
                        self.heading = None;
                    }
                }
                TagEnd::Image => {
                    if let Some((file, about)) = self.picture.take() {
                        self.show_picture(file, &about);
                    }
                }
                TagEnd::Link => (self.look.link, self.look.note) = (None, false),
                TagEnd::Strong => self.look.strong = false,
                TagEnd::Emphasis => self.look.slanted = false,
                TagEnd::Strikethrough => self.look.struck = false,
                TagEnd::TableCell => self.cell(),
                TagEnd::Table => self.leave_table(),
                TagEnd::FootnoteDefinition => {
                    self.finish();
                    if let Some((name, page)) = self.note.take() {
                        let note = std::mem::replace(&mut self.blocks, page);
                        self.notes.push((name, note));
                    }
                }
                TagEnd::MetadataBlock(_) => self.settings = self.front.take().unwrap_or_default(),
                _ => {}
            },
        }
    }

    fn elements(&mut self, html: &str) {
        for piece in tags::pieces(html) {
            self.element(piece);
        }
    }

    /// The few elements of HTML that say something about words. The words of all others stay.
    fn element(&mut self, piece: Piece) {
        let (name, on) = match &piece {
            Piece::Text(words) => {
                if self.code.is_some() {
                    return self.say(words, false);
                }
                // A line break means nothing here.
                let mut words = words.split_whitespace().collect::<Vec<_>>().join(" ");
                let Piece::Text(whole) = &piece else { return };
                if whole.starts_with(char::is_whitespace) && self.spans.last().is_some_and(|s| !s.text.ends_with(char::is_whitespace)) {
                    words.insert(0, ' ');
                }
                if whole.ends_with(char::is_whitespace) && !words.is_empty() && !words.ends_with(' ') {
                    words.push(' ');
                }
                if !words.trim().is_empty() || !self.spans.is_empty() && !words.is_empty() {
                    self.say(&words, false);
                }
                return;
            }
            Piece::Open(name, _) => (name.as_str(), true),
            Piece::Close(name) => (name.as_str(), false),
        };
        let own = |name: &str| if let Piece::Open(_, all) = &piece { tags::value(all, name).map(str::to_owned) } else { None };
        match name {
            "b" | "strong" => self.dressed.strong = on,
            "i" | "em" | "cite" | "var" => self.dressed.slanted = on,
            "code" | "kbd" | "samp" | "tt" if self.code.is_none() => self.dressed.code = on,
            "s" | "del" | "strike" => self.dressed.struck = on,
            "sup" => self.dressed.raised = i8::from(on),
            "sub" => self.dressed.raised = -i8::from(on),
            "a" => self.dressed.link = own("href").filter(|h| !h.is_empty()),
            "br" => self.say("\n", false),
            "img" if on => {
                if let Some(file) = own("src").filter(|f| !f.is_empty()) {
                    self.show_picture(file, &own("alt").unwrap_or_default());
                }
            }
            "hr" => {
                self.finish();
                self.put(Block::Rule);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.finish();
                self.called = own("id").filter(|i| !i.is_empty());
                self.heading = on.then(|| name.as_bytes()[1] - b'0');
            }
            "p" | "div" | "center" | "details" | "section" | "dl" | "dt" | "dd" | "figure" | "figcaption" if self.table.is_none() => self.finish(),
            "summary" => {
                self.finish();
                self.dressed.strong = on;
            }
            "ul" if on => self.list(None),
            "ol" if on => self.list(Some(1)),
            "ul" | "ol" if !self.lists.is_empty() => self.leave_list(),
            "li" if on => self.item(),
            "li" => self.leave_item(),
            "blockquote" => {
                self.finish();
                if on {
                    self.quotes.push(self.lists.len());
                } else {
                    self.quotes.pop();
                }
            }
            "pre" if on => {
                self.finish();
                self.code = Some(Default::default());
            }
            "pre" => {
                if let Some((language, text)) = self.code.take() {
                    self.put(Block::Code { language, text: text.trim_matches('\n').to_owned() });
                }
            }
            "table" if on => {
                self.finish();
                self.table = Some(Default::default());
            }
            "table" => self.leave_table(),
            "tr" if on => self.row(),
            "td" | "th" => {
                if !on && self.table.is_some() {
                    self.cell();
                }
            }
            _ => {}
        }
    }

    /// The page is over: footnotes go to its end, and a title from its settings to the start.
    fn end(mut self) -> Vec<Placed> {
        self.elements("</pre></table>");
        self.finish();
        let mut notes = std::mem::take(&mut self.notes);
        notes.sort_by_key(|(name, _)| self.mentioned.iter().position(|n| n == name).unwrap_or(usize::MAX));
        if let Some((_, first)) = notes.first() {
            let at = first.first().map_or(self.now.clone(), |b| b.at.start..b.at.start);
            self.blocks.push(Placed { depth: 0, mark: None, quotes: Vec::new(), name: None, at, block: Block::Rule });
        }
        for (i, (name, blocks)) in notes.into_iter().enumerate() {
            for (n, block) in blocks.into_iter().enumerate() {
                let first = n == 0;
                self.blocks.push(Placed { depth: block.depth + 1, mark: if first { Some(Mark::Number(i as u64 + 1)) } else { block.mark }, name: first.then(|| note_name(&name)), ..block });
            }
        }
        let titled = self.blocks.iter().any(|b| matches!(b.block, Block::Heading(1, _)));
        let start = |block| Placed { depth: 0, mark: None, quotes: Vec::new(), name: None, at: 0..0, block };
        if let Some(title) = setting(&self.settings, "title").filter(|_| !titled) {
            let by: Vec<String> = ["author", "date"].iter().filter_map(|name| setting(&self.settings, name)).collect();
            let small = [setting(&self.settings, "subtitle"), Some(by.join("  ·  ")).filter(|b| !b.is_empty())];
            let name = Some(anchor(&title));
            let mut top = vec![Placed { name, ..start(Block::Heading(1, vec![Span { text: title, ..Default::default() }])) }];
            top.extend(small.into_iter().flatten().map(|text| start(Block::Small(text))));
            self.blocks.splice(0..0, top);
        }
        self.blocks
    }
}

fn note_name(name: &str) -> String {
    format!("note-{}", anchor(name))
}

/// A setting at the start of a page, if it is a single line of words.
fn setting(all: &str, name: &str) -> Option<String> {
    let value = all.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?.trim();
    let inside = |quote: char| value.strip_prefix(quote).and_then(|v| v.strip_suffix(quote));
    let words = inside('"').or(inside('\'')).unwrap_or(value).trim();
    // Lists, blocks and code are not words. The date can be made when the report is.
    (!words.is_empty() && !words.starts_with(['[', '{', '|', '>', '`', '!', '-'])).then(|| words.to_owned())
}

/// `{r, echo=FALSE}`, `{.python}` and `rust,ignore` all begin with a language.
fn language(info: &str) -> String {
    let info = info.trim_start_matches(['{', '.', ' ', '=']);
    info.split([',', ' ', '}', '{', ':']).next().unwrap_or_default().to_lowercase()
}

/// In reports, `H~2~O` and `x^2^` have small letters below and above the line.
fn raised(spans: Vec<Span>) -> Vec<Span> {
    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        if span.code || span.raised != 0 || !span.text.contains(['^', '~']) {
            out.push(span);
            continue;
        }
        let piece = |text: &str, raised| Span { text: text.to_owned(), raised, ..span.clone() };
        let mut rest = span.text.as_str();
        // Text before the sign, what is between two of them, and what comes after.
        let next = |text: &str| {
            text.char_indices().filter(|(_, c)| matches!(c, '^' | '~')).find_map(|(at, sign)| {
                let length = text[at + 1..].find(sign).filter(|n| *n > 0)?;
                let inside = &text[at + 1..at + 1 + length];
                (!inside.contains(char::is_whitespace)).then_some((at, length, if sign == '^' { 1 } else { -1 }))
            })
        };
        while let Some((at, length, raised)) = next(rest) {
            if at > 0 {
                out.push(piece(&rest[..at], 0));
            }
            out.push(piece(&rest[at + 1..at + 1 + length], raised));
            rest = &rest[at + length + 2..];
        }
        if !rest.is_empty() {
            out.push(piece(rest, 0));
        }
    }
    out
}

/// Addresses in the text become links, and so do tags in notes.
fn linked(spans: Vec<Span>, with_tags: bool) -> Vec<Span> {
    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        if span.link.is_some() || span.code || !(span.text.contains("://") || with_tags && span.text.contains('#')) {
            out.push(span);
            continue;
        }
        let mut found: Vec<(Range<usize>, String, bool)> = addresses(&span.text).into_iter().map(|r| (r.clone(), span.text[r].to_owned(), false)).collect();
        if with_tags {
            let tags = memory::tags(&span.text).into_iter().filter(|(_, r)| !found.iter().any(|f| f.0.contains(&r.start))).collect::<Vec<_>>();
            found.extend(tags.into_iter().map(|(tag, r)| (r, format!("#{tag}"), true)));
            found.sort_by_key(|f| f.0.start);
        }
        let mut at = 0;
        let piece = |r: Range<usize>| Span { text: span.text[r].to_owned(), ..span.clone() };
        for (r, link, note) in found {
            if r.start > at {
                out.push(piece(at..r.start));
            }
            at = r.end;
            out.push(Span { link: Some(link), note, ..piece(r) });
        }
        if at < span.text.len() {
            out.push(piece(at..span.text.len()));
        }
    }
    out
}

/// Where addresses of web pages are in a text.
fn addresses(text: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (colon, _) in text.match_indices("://") {
        let start = colon - text[..colon].bytes().rev().take_while(u8::is_ascii_alphabetic).count();
        if !matches!(text[start..colon].to_ascii_lowercase().as_str(), "http" | "https") || out.last().is_some_and(|r| r.end > start) {
            continue;
        }
        let rest = &text[start..];
        let mut end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '“' | '”')).unwrap_or(rest.len());
        // What ends the sentence does not belong to the address, and neither does a bracket that was opened before it.
        while let Some(last) = rest[..end].chars().next_back() {
            let open = last == ')' && rest[..end].matches('(').count() < rest[..end].matches(')').count();
            if !open && !matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '’') {
                break;
            }
            end -= last.len_utf8();
        }
        if end > colon - start + 3 {
            out.push(start..start + end);
        }
    }
    out
}

/// The block at a place in the text, or the one before it.
pub fn block_at(blocks: &[Placed], byte: usize) -> usize {
    // Footnotes stand at the end of a page, wherever they are in the text.
    let near = blocks.iter().enumerate().filter(|(_, b)| b.at.start <= byte).max_by_key(|(i, b)| (b.at.start, *i));
    near.map_or(0, |(i, _)| i)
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
pub fn decoded(text: &str) -> String {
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
    let mut names: HashMap<String, usize> = HashMap::new();
    for i in 0..events.len() {
        match &events[i] {
            Event::Start(Tag::Heading { .. }) => (start, words) = (Some(i), String::new()),
            Event::Text(text) | Event::Code(text) if start.is_some() => words.push_str(text),
            Event::End(TagEnd::Heading(_)) => {
                if let Some(Event::Start(Tag::Heading { id, .. })) = start.take().map(|at| &mut events[at]) {
                    let name = id.take().map_or_else(|| anchor(&words), |id| id.to_string());
                    let before = names.entry(name.clone()).or_default();
                    *before += 1;
                    *id = Some(if *before > 1 { format!("{name}-{}", *before - 1) } else { name }.into());
                }
            }
            _ => {}
        }
    }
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
        told_as(text, Taste::default())
    }

    fn told_as(text: &str, taste: Taste) -> Vec<String> {
        let mark = |p: &Placed| match p.mark {
            Some(Mark::Dot) => "• ".to_owned(),
            Some(Mark::Number(n)) => format!("{n}. "),
            Some(Mark::Task { done, at }) => {
                assert_eq!(&text[at..at + 3], if done { "[x]" } else { "[ ]" });
                format!("{} ", if done { "☑" } else { "☐" })
            }
            None => String::new(),
        };
        let block = |b: &Block| match b {
            Block::Heading(level, s) => format!("h{level} {}", plain(s)),
            Block::Text(s) => plain(s),
            Block::Small(s) => format!("small {s}"),
            Block::Formula(s) => format!("formula {}", plain(s)),
            Block::Code { language, text } => format!("code {language}: {text}"),
            Block::Picture { file, about, .. } => format!("picture {file}: {about}"),
            Block::Table { rows, .. } => format!("table {}", rows.iter().map(|r| r.iter().map(|c| plain(c)).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join(" / ")),
            Block::Rule => "rule".into(),
        };
        let blocks = read_as(text, taste);
        for b in &blocks {
            assert!(text.get(b.at.clone()).is_some(), "{b:?} is not in {text:?}");
        }
        blocks.iter().map(|p| format!("{}{}{}{}", "  ".repeat(p.depth), "> ".repeat(p.quotes.len()), mark(p), block(&p.block))).collect()
    }

    fn words(text: &str) -> Vec<Span> {
        match &read(text)[0].block {
            Block::Text(spans) => spans.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_page_is_taken_apart() {
        let text = "---\ntitle: x\n---\n# A *b*\n\nOne\ntwo **three**.\n\n<!-- hidden -->\n\n1. First\n\n   ![What is seen](images/a.png)\n\n   Then this.\n2. Second\n   - deep\n\n> Quoted\n\n```r\nx <- 1\n```\n\n| a | `b` |\n|---|---|\n| 1 | 2 |\n\n---\n";
        assert_eq!(told(text), [
            "h1 A b", "One two three.", "  1. First", "  picture images/a.png: What is seen", "  Then this.", "  2. Second", "    • deep",
            "> Quoted", "code r: x <- 1", "table a|b / 1|2", "rule",
        ]);
        let Block::Text(spans) = &read("a **b** `c` [d](e)")[0].block else { panic!() };
        let looks: Vec<_> = spans.iter().map(|s| (s.text.as_str(), s.strong, s.code, s.link.as_deref())).collect();
        assert_eq!(looks, [("a ", false, false, None), ("b", true, false, None), (" ", false, false, None), ("c", false, true, None), (" ", false, false, None), ("d", false, false, Some("e"))]);
        assert!(read("").is_empty() && read("<div>\n</div>").is_empty());
    }

    #[test]
    fn everything_that_people_write_is_understood() {
        assert_eq!(told("- [ ] Ask\n- [x] Done\n  1. [ ] deep\n"), ["  ☐ Ask", "  ☑ Done", "    ☐ deep"]);
        assert_eq!(told("> one\n>\n> > two\n\n> [!WARNING]\n> Hot\n"), ["> one", "> > two", "> Warning", "> Hot"]);
        assert_eq!(told("A[^b] B[^a]\n\n[^a]: First\n\n[^b]: Second\n\n    more\n\nThe end\n"), ["A1 B2", "The end", "rule", "  1. Second", "  more", "  2. First"]);
        assert_eq!(told("$a^2$ is\n\n$$\\frac{1}{n}$$\n\n$$\\mystery{x}$$\n\nIt costs $5 and 10$, or $5 to $10.\n"), ["a2 is", "formula 1/n", "code tex: \\mystery{x}", "It costs $5 and 10$, or $5 to $10."]);
        assert_eq!(told("#### Four\n\n###### Six"), ["h4 Four", "h6 Six"]);
        let Block::Table { sides, .. } = &read("|a|b|c|d|\n|---|:--|:-:|--:|\n|1|2|3|4|").remove(0).block.clone() else { panic!() };
        assert_eq!(sides, &[Side::Left, Side::Left, Side::Middle, Side::Right]);
        let looks: Vec<_> = words("~~a~~ ***b*** [[Note|the note]] x[^1]\n\n[^1]: y").iter().map(|s| (s.text.clone(), s.struck, s.strong && s.slanted, s.link.clone(), s.note, s.raised)).collect();
        let told = |t: &str, struck, both, link: Option<&str>, note, raised| (t.to_owned(), struck, both, link.map(str::to_owned), note, raised);
        assert_eq!(looks, [told("a", true, false, None, false, 0), told(" ", false, false, None, false, 0), told("b", false, true, None, false, 0), told(" ", false, false, None, false, 0),
            told("the note", false, false, Some("Note"), true, 0), told(" x", false, false, None, false, 0), told("1", false, false, Some("#note-1"), false, 1)]);
    }

    #[test]
    fn addresses_and_tags_are_links() {
        let links = |text: &str, with_tags| -> Vec<(String, bool)> {
            let blocks = read_as(text, Taste { tags: with_tags, ..Default::default() });
            blocks.iter().flat_map(|b| if let Block::Text(s) = &b.block { s.clone() } else { Vec::new() }).filter_map(|s| Some((s.link?, s.note))).collect()
        };
        for (text, address) in [
            ("See https://a.org/b_c?d=e#f.", "https://a.org/b_c?d=e#f"),
            ("(http://a.org/x_(y))", "http://a.org/x_(y)"),
            ("**https://a.org**, and more", "https://a.org"),
            ("“https://a.org/ü”", "https://a.org/ü"),
            ("<https://a.org>", "https://a.org"),
        ] {
            assert_eq!(links(text, true), [(address.to_owned(), false)], "{text}");
        }
        for text in ["https://", "ftp://a.b", "`https://a.org`", "a://b", "#tag"] {
            assert!(links(text, false).is_empty(), "{text}");
        }
        assert_eq!(links("About #flu and https://a.org/#x, not #1", true), [("#flu".to_owned(), true), ("https://a.org/#x".to_owned(), false)]);
    }

    #[test]
    fn words_and_pictures_of_html_are_left() {
        assert_eq!(
            told("<p align=\"center\">\n  <img src=\"a.png\" alt=\"Logo\">\n</p>\n\n<h1 id=top>The <i>app</i></h1>\n\nPress <kbd>F5</kbd><br>twice.\n\n<details>\n<summary>More</summary>\n\nInside.\n\n</details>\n\n<ul><li>one</li><li>two</li></ul>\n\nAfter."),
            ["picture a.png: Logo", "h1 The app", "Press F5\ntwice.", "More", "Inside.", "  • one", "  • two", "After."]
        );
        assert_eq!(told("<table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table>"), ["table a|b / 1|2"]);
        assert_eq!(told("<script>alert(1)</script>\n\n<b>open\n\nnot bold"), ["open", "not bold"]);
        assert!(!read("<b>open\n\nnot bold").iter().skip(1).any(|b| matches!(&b.block, Block::Text(s) if s[0].strong)));
        // Small signs from elsewhere stay in one line, as links.
        let signs = words("[![build](https://a.org/b.svg)](https://a.org) [![docs](https://a.org/d.svg)](https://b.org)");
        assert_eq!(signs.iter().map(|s| (s.text.as_str(), s.link.as_deref())).collect::<Vec<_>>(), [("build", Some("https://a.org")), (" ", None), ("docs", Some("https://b.org"))]);
        assert_eq!(read("[![x](a.png)](b.md)")[0].block, Block::Picture { file: "a.png".into(), about: "x".into(), link: Some("b.md".into()) });
        assert_eq!(told("| a |\n|---|\n| ![x](a.png) |"), ["table a / x"]);
    }

    #[test]
    fn reports_begin_with_their_title() {
        let text = "---\ntitle: \"Flu: weekly\"\nauthor: A. Doe\ndate: 2027-01-02\nformat: html\n---\n\n::: {.callout-note}\nMind the gap.\n:::\n\n## Data {#sec-data}\n\nH~2~O is x^2^.\n\n```{r, echo=FALSE}\n::: x\n```\n";
        assert_eq!(told_as(text, Taste { report: true, ..Default::default() }), ["h1 Flu: weekly", "small A. Doe  ·  2027-01-02", "Mind the gap.", "h2 Data", "H2O is x2.", "code r: ::: x"]);
        assert_eq!(told("---\ntitle: x\nauthor:\n  - a\n---\nText"), ["h1 x", "Text"]);
        assert_eq!(told("---\ntitle: x\n---\n# Own\n"), ["h1 Own"]);
        for value in ["", "[a]", "|", "`r x`"] {
            assert_eq!(setting(&format!("a: b\ntitle: {value}\n"), "title"), None);
        }
    }

    #[test]
    fn places_have_names_and_can_be_found() {
        let text = "# A\n\nOne\n\n## A\n\n## B {#own}\n\nTwo[^n]\n\n[^n]: Note\n\nThree\n";
        let blocks = read(text);
        assert_eq!(blocks.iter().filter_map(|b| b.name.as_deref()).collect::<Vec<_>>(), ["a", "a-1", "own", "note-n"]);
        for (words, block) in [("# A", 0), ("One", 1), ("## A", 2), ("## B", 3), ("Two", 4), ("Three", 5), ("Note", 7)] {
            assert_eq!(block_at(&blocks, text.find(words).unwrap()), block, "{words}");
        }
        assert_eq!((block_at(&[], 5), block_at(&blocks, 9999)), (0, 5));
    }

    /// Nobody knows what is in a file, and every place has to be one in the text.
    #[test]
    fn no_text_is_too_strange() {
        let pieces = ["# ", "- [ ] ", "> ", "```", "\n", "\n\n", "<b>", "</table>", "<td>", "<img src=x>", "|a|\n|-|\n", "[^1]", "[^1]: ", "$x^2$", "$$", "é", "[[", "]]", "![", "](a.png)", "https://ü.org", "---\n", "    ", "<pre>", "1. ", "#t", "</li>", "<li>", "&amp;", ":::"];
        let mut seed = 7u64;
        for _ in 0..4000 {
            let text: String = (0..12).map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                pieces[(seed >> 33) as usize % pieces.len()]
            }).collect();
            for block in read_as(&text, Taste { tags: true, report: seed & 1 << 40 > 0, lines: seed & 1 << 41 > 0 }) {
                assert!(text.get(block.at.clone()).is_some(), "{block:?} in {text:?}");
            }
        }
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
