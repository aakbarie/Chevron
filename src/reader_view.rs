//! Markdown as a finished page: files, the guide, what agents say, and the preview in the explorer are all set by this.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use eframe::egui::text::LayoutJob;
use eframe::egui::text_selection::LabelSelectionState;
use eframe::egui::{
    Align, Color32, CursorIcon, EventFilter, FontId, Frame, Galley, Id, Image, Key, Label, Layout, Modifiers, Rect, Role, ScrollArea, Sense, Stroke, StrokeKind, TextFormat,
    TextureHandle, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};

use crate::app::{App, Command};
use crate::board_view::{segments, tick};
use crate::editor::{self, Pane};
use crate::highlight::{Ink, Syntaxes};
use crate::markdown::{self, Block, Mark, Placed, Side, Span, Taste};
use crate::reader::Shown;
use crate::search::Finder;
use crate::theme::{self, Look, describe};
use crate::view::{Action, keys};

/// The size of the text that every other size on a page is measured against.
const USUAL: f32 = 18.5;
/// How far each list stands in from the one around it, and each quotation.
const STEP: f32 = 30.0;
const QUOTE: f32 = 18.0;
/// With more blocks than this, only those near the window are drawn.
const MANY: usize = 300;
/// The line above a page with its name and the switch.
const BAR: f32 = 54.0;
/// Room that a list of headings needs beside the page.
const OUTLINE: f32 = 190.0;

/// How a page is set.
pub struct Set<'a> {
    pub look: &'a Look,
    pub syntaxes: &'a Syntaxes,
    /// The size of the text. Everything else follows from it.
    pub size: f32,
    /// In a narrow column headings are smaller, and code goes on in the next line.
    pub small: bool,
    /// Whether points can be ticked off.
    pub ticks: bool,
    /// Go to this block.
    pub goal: Option<usize>,
    /// Go no further than needed, and stay if it can be seen already.
    pub gentle: bool,
    pub finder: Option<Finder>,
    /// Words of a block that stand out from what else was found, and which of their places it is.
    pub chosen: Option<(usize, String, usize)>,
}

impl<'a> Set<'a> {
    pub fn new(look: &'a Look, syntaxes: &'a Syntaxes, size: f32) -> Self {
        Self { look, syntaxes, size, small: false, ticks: false, goal: None, gentle: false, finder: None, chosen: None }
    }

    /// For a narrow column.
    pub fn small(look: &'a Look, syntaxes: &'a Syntaxes, size: f32) -> Self {
        Self { small: true, ..Self::new(look, syntaxes, size) }
    }

    fn heading(&self, level: u8) -> (FontId, f32) {
        let k = self.size / USUAL;
        match (level, self.small) {
            (1, false) => (theme::title(36.0 * k), 42.0 * k),
            (2, false) => (theme::title(25.0 * k), 32.0 * k),
            (3, false) => (theme::strong(16.0 * k), 23.0 * k),
            (1, true) => (theme::title(24.0 * k), 30.0 * k),
            (2, true) => (theme::title(20.5 * k), 27.0 * k),
            (3, true) => (theme::strong(14.5 * k), 21.0 * k),
            _ => (theme::strong(14.0 * k), 21.0 * k),
        }
    }
}

/// What the user did to a page.
pub enum Click {
    /// By its address, or by the name of a note.
    Link { to: String, note: bool },
    /// The brackets of this point are here in the text, and it is done from now on, or not any more.
    Tick { at: usize, done: bool },
    Picture(String),
}

/// How tall blocks are that were drawn before, so that those out of sight don't have to be drawn again.
#[derive(Default)]
pub struct Heights {
    set: (u32, u32),
    known: HashMap<u64, f32>,
}

impl Heights {
    /// Pictures that arrive change the height of their block.
    pub fn forget(&mut self) {
        self.known.clear();
    }
}

/// What decides about the height of each block, as a number.
pub fn prints(blocks: &[Placed]) -> Vec<u64> {
    let kind = |b: &Placed| (b.depth, b.quotes.len(), b.mark.is_some());
    let print = |(i, b): (usize, &Placed)| {
        let mut h = DefaultHasher::new();
        (i == 0, kind(b), &b.block, blocks.get(i + 1).map(kind)).hash(&mut h);
        h.finish()
    };
    blocks.iter().enumerate().map(print).collect()
}

/// Draws a picture: its address on the page, what it shows, where a click on it leads, and how wide it may be.
pub type Hang<'a> = &'a mut dyn FnMut(&mut Ui, (&str, &str, Option<&str>), f32, &mut Vec<Click>);

/// Draw a page. Returns the first block that can be seen.
pub fn draw(ui: &mut Ui, set: &Set, blocks: &[Placed], mut heights: Option<(&mut Heights, &[u64])>, hang: Hang, clicks: &mut Vec<Click>) -> Option<usize> {
    let look = set.look;
    let k = set.size / USUAL;
    ui.spacing_mut().item_spacing.y = 0.0;
    let whole = ui.available_width();
    if let Some((heights, _)) = &mut heights {
        let now = (whole.to_bits(), set.size.to_bits());
        if heights.set != now {
            heights.set = now;
            heights.known.clear();
        }
    }
    let base = ui.cursor().left();
    let clip = ui.clip_rect();
    let mut seen = None;
    for (i, placed) in blocks.iter().enumerate() {
        let start = ui.cursor().top();
        let known = heights.as_ref().and_then(|(h, prints)| h.known.get(prints.get(i)?).copied());
        let near = known.is_none_or(|h| start + h > clip.top() - 100.0 && start < clip.bottom() + 100.0);
        if set.goal == Some(i) {
            let height = known.unwrap_or(60.0);
            let place = Rect::from_min_size(pos2(base, start), vec2(1.0, height.min(clip.height() * 0.6)));
            let visible = place.top() >= clip.top() && place.bottom() <= clip.bottom();
            if set.gentle && !visible {
                ui.scroll_to_rect(place.expand2(vec2(0.0, 40.0)), None);
            } else if !set.gentle {
                ui.scroll_to_rect(place.expand2(vec2(0.0, 12.0)), Some(Align::Min));
            }
        }
        if blocks.len() > MANY && !near && set.goal != Some(i) {
            ui.add_space(known.unwrap_or_default());
            continue;
        }

        let left = placed.depth as f32 * STEP * k + placed.quotes.len() as f32 * QUOTE;
        let width = (whole - left).max(20.0);
        let before = match &placed.block {
            _ if i == 0 => 0.0,
            Block::Heading(1 | 2, _) => 30.0,
            Block::Heading(..) => 18.0,
            _ => 0.0,
        } * if set.small { 0.45 } else { k };
        ui.add_space(before);
        let at = ui.cursor().top();
        let place = Rect::from_min_size(pos2(base + left, at), vec2(width, 0.0));
        let line = 27.0 * k;
        let finished = matches!(placed.mark, Some(Mark::Task { done: true, .. }));
        let colour = if finished || !placed.quotes.is_empty() { look.soft } else { look.text };
        let chosen = set.chosen.as_ref().filter(|c| c.0 == i).map(|c| (c.1.as_str(), c.2));
        let next = blocks.get(i + 1);
        let after = ui.scope_builder(UiBuilder::new().id_salt(("block", i)).max_rect(place).layout(Layout::top_down(Align::Min)), |ui| {
            ui.set_width(width);
            let mut words = Words { set, font: theme::prose(set.size), colour, line, side: Side::Left, chosen, role: Role::Label };
            match &placed.block {
                Block::Heading(level, spans) => {
                    (words.font, words.line) = set.heading(*level);
                    // A heading without anything below it is a question that nobody has answered.
                    let empty = *level > 1 && match next.map(|b| &b.block) { None => true, Some(Block::Heading(below, _)) => below <= level, _ => false };
                    words.colour = if empty { look.faint } else { look.text };
                    words.role = Role::Heading;
                    said(ui, &words, spans, clicks);
                    k * match (level, set.small) { (_, true) => 4.0, (1 | 2, _) => 10.0, _ => 6.0 }
                }
                Block::Text(spans) => {
                    said(ui, &words, spans, clicks);
                    let close = placed.depth > 0 && next.is_some_and(|n| n.depth > 0 && n.mark.is_some());
                    k * if close { 6.0 } else { 12.0 }
                }
                Block::Small(text) => {
                    (words.font, words.line, words.colour) = (theme::body(13.0 * k), 20.0 * k, look.soft);
                    said(ui, &words, &[Span { text: text.clone(), ..Default::default() }], clicks);
                    16.0 * k
                }
                Block::Formula(spans) => {
                    ui.add_space(4.0 * k);
                    (words.font, words.line, words.side) = (theme::prose(set.size * 1.12), line * 1.15, Side::Middle);
                    said(ui, &words, spans, clicks);
                    18.0 * k
                }
                Block::Code { language, text } => {
                    code(ui, set, language, text);
                    14.0 * k
                }
                Block::Picture { file, about, link } => {
                    hang(ui, (file, about, link.as_deref()), width, clicks);
                    16.0 * k
                }
                Block::Table { sides, rows } => {
                    table(ui, set, sides, rows, width, chosen, clicks);
                    16.0 * k
                }
                Block::Rule => {
                    ui.add_space(12.0 * k);
                    ui.painter().hline(place.x_range(), ui.cursor().top(), Stroke::new(1.0, look.line));
                    24.0 * k
                }
            }
        }).inner;
        let bottom = ui.cursor().top();
        ui.add_space(after);
        let end = ui.cursor().top();
        if let Some((heights, prints)) = &mut heights
            && let Some(print) = prints.get(i)
        {
            heights.known.insert(*print, end - start);
        }
        if end > clip.top() + 1.0 && seen.is_none() && start < clip.bottom() {
            seen = Some(i);
        }
        if end < clip.top() || start > clip.bottom() {
            // Marks out of sight need no paint, but whoever listens to the page wants to know about them.
            if let Some(Mark::Task { done, at: brackets }) = placed.mark {
                task(ui, set, (i, placed), (done, brackets), pos2(place.left() - 16.0 * k, at + line / 2.0), clicks);
            }
            continue;
        }
        for (n, depth) in placed.quotes.iter().enumerate() {
            let x = base + *depth as f32 * STEP * k + n as f32 * QUOTE + 2.0;
            // The line goes on as long as the quotation does.
            let on = next.is_some_and(|b| b.quotes.get(n) == Some(depth));
            ui.painter().vline(x, at..=if on { end } else { bottom }, Stroke::new(2.0, look.line));
        }
        // A quotation inside of a point comes after the mark of that point.
        let left = base + placed.depth as f32 * STEP * k + placed.quotes.iter().filter(|d| **d < placed.depth).count() as f32 * QUOTE;
        let middle = at + match &placed.block { Block::Heading(level, _) => set.heading(*level).1, Block::Table { .. } | Block::Code { .. } => 40.0 * k, _ => line } / 2.0;
        match placed.mark {
            Some(Mark::Number(n)) => {
                let galley = theme::set(ui.painter(), &n.to_string(), theme::strong(14.0 * k), look.soft, f32::INFINITY);
                ui.painter().galley(pos2(left - 13.0 * k - galley.size().x, middle - galley.size().y / 2.0), galley, look.soft);
            }
            Some(Mark::Dot) => _ = ui.painter().circle_filled(pos2(left - 15.0 * k, middle + 1.0), 2.0, look.soft),
            Some(Mark::Task { done, at: brackets }) => task(ui, set, (i, placed), (done, brackets), pos2(left - 16.0 * k, middle), clicks),
            None => {}
        }
    }
    seen
}

/// The box in front of something to do. Where the page can be changed, a click changes it.
fn task(ui: &mut Ui, set: &Set, (i, placed): (usize, &Placed), (done, brackets): (bool, usize), at: eframe::egui::Pos2, clicks: &mut Vec<Click>) {
    let sense = if set.ticks { Sense::click() } else { Sense::hover() };
    let response = ui.interact(Rect::from_center_size(at, vec2(24.0, 24.0)), ui.scope_id().with(("task", i)), sense);
    let words = match &placed.block { Block::Text(spans) | Block::Heading(_, spans) => markdown::plain(spans), _ => String::new() };
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, set.ticks, done, format!("Done: {words}")));
    if ui.is_rect_visible(response.rect) {
        if set.ticks && (response.hovered() || response.has_focus()) {
            ui.painter().rect_filled(response.rect, 7.0, set.look.fill);
        }
        tick(ui, set.look, at, done);
    }
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if response.clicked() {
        clicks.push(Click::Tick { at: brackets, done: !done });
    }
}

/// How words are set.
struct Words<'a> {
    set: &'a Set<'a>,
    font: FontId,
    colour: Color32,
    line: f32,
    side: Side,
    /// These words of it stand out, at the place with this number.
    chosen: Option<(&'a str, usize)>,
    role: Role,
}

/// Words with everything in them that looks different. They can be selected, and links can be clicked.
fn said(ui: &mut Ui, how: &Words, spans: &[Span], clicks: &mut Vec<Click>) -> Rect {
    let look = how.set.look;
    let size = how.font.size;
    let prose = how.font.family == theme::prose(1.0).family;
    let width = ui.available_width();
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    job.halign = match how.side { Side::Left => Align::Min, Side::Middle => Align::Center, Side::Right => Align::Max };
    for span in spans {
        let mut format = TextFormat {
            font_id: how.font.clone(),
            color: how.colour,
            line_height: Some(how.line),
            italics: span.slanted,
            extra_letter_spacing: if size > 20.0 { theme::tracking(size) } else { 0.0 },
            ..Default::default()
        };
        if span.strong {
            format.font_id = if prose { theme::prose_strong(size) } else if how.role == Role::Heading { how.font.clone() } else { theme::strong(size) };
        }
        if span.code {
            format.font_id = theme::code(size * if prose { 0.76 } else { 0.92 });
            format.background = look.side;
        }
        if span.raised != 0 {
            format.font_id.size *= 0.68;
            // Without a height of its own it can move up and down in the line.
            format.line_height = None;
            format.valign = if span.raised > 0 { Align::TOP } else { Align::BOTTOM };
        }
        if span.link.is_some() {
            format.color = look.accent;
        }
        if span.struck {
            format.strikethrough = Stroke::new(1.0, format.color);
        }
        job.append(&span.text, 0.0, format);
    }
    let galley = ui.painter().layout_job(job);
    // Words can be selected with the pointer, but the Tab key goes to links only.
    let mut sense = Sense::click_and_drag();
    sense -= Sense::FOCUSABLE;
    let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y), sense);
    let words = markdown::plain(spans);
    response.widget_info(|| WidgetInfo::labeled(how.role, true, &words));
    let origin = match how.side { Side::Left => rect.min, Side::Middle => rect.center_top(), Side::Right => rect.right_top() };
    let near = ui.is_rect_visible(rect);
    if near {
        let paint = |chars: &Range<usize>, colour| {
            for place in places(&galley, chars) {
                ui.painter().rect_filled(place.translate(origin.to_vec2()).shrink2(vec2(-1.0, 1.0)), 3.0, colour);
            }
        };
        if let Some(finder) = &how.set.finder {
            finder.find(&words).iter().for_each(|h| paint(&h.chars, look.hit));
        }
        if let Some((text, nth)) = how.chosen.filter(|c| !c.0.is_empty()) {
            let all: Vec<usize> = words.match_indices(text).map(|(at, _)| words[..at].chars().count()).collect();
            if let Some(at) = all.get(nth).or(all.last()) {
                paint(&(*at..at + text.chars().count()), look.hit_current);
            }
        }
        LabelSelectionState::label_text_selection(ui, &response, origin, galley.clone(), how.colour, Stroke::NONE);
    }

    let mut at = 0;
    let mut first = 0;
    while first < spans.len() {
        // Words of one link can look different from each other.
        let same = spans[first..].iter().take_while(|s| s.link == spans[first].link && s.note == spans[first].note).count();
        let part = &spans[first..first + same];
        let length: usize = part.iter().map(|s| s.text.chars().count()).sum();
        if let Some(to) = &part[0].link {
            let id = response.id.with(("link", first));
            link(ui, how, id, (to, part[0].note), &markdown::plain(part), places(&galley, &(at..at + length)).iter().map(|r| r.translate(origin.to_vec2())), clicks);
        }
        at += length;
        first += same;
    }
    rect
}

fn link(ui: &mut Ui, how: &Words, id: Id, (to, note): (&str, bool), words: &str, places: impl Iterator<Item = Rect>, clicks: &mut Vec<Click>) {
    let places: Vec<Rect> = places.collect();
    // A link over two lines is still one link, which the keyboard reaches once.
    let responses: Vec<_> = places.iter().enumerate().map(|(i, place)| {
        let mut sense = Sense::click();
        if i > 0 {
            sense -= Sense::FOCUSABLE;
        }
        ui.interact(*place, id.with(i), sense)
    }).collect();
    let Some(first) = responses.first() else { return };
    first.widget_info(|| WidgetInfo::labeled(Role::Link, true, words));
    if first.gained_focus() {
        first.scroll_to_me(None);
    }
    if responses.iter().any(|r| r.hovered() || r.has_focus()) {
        for place in &places {
            ui.painter().hline(place.x_range(), place.center().y + how.font.size * 0.42, Stroke::new(1.0, how.set.look.accent));
        }
    }
    for response in responses {
        let clicked = response.clicked();
        // Whoever is about to leave Chevron should see where that leads.
        let hint = if note || to.starts_with('#') { String::new() } else { to.to_owned() };
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        if !hint.is_empty() {
            response.on_hover_text(hint);
        }
        if clicked {
            clicks.push(Click::Link { to: to.to_owned(), note });
        }
    }
}

/// Where these letters are, line by line.
fn places(galley: &Galley, chars: &Range<usize>) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut at = 0;
    for row in &galley.rows {
        let length = row.char_count_excluding_newline().0;
        let (from, to) = (chars.start.max(at), chars.end.min(at + length));
        if from < to {
            let x = |i: usize| row.pos.x + row.x_offset((i - at).into());
            out.push(Rect::from_x_y_ranges(x(from)..=x(to), row.rect().y_range()));
        }
        at += row.char_count_including_newline().0;
    }
    out
}

/// Code on a surface of its own, in its colours.
fn code(ui: &mut Ui, set: &Set, language: &str, text: &str) {
    let look = set.look;
    let k = set.size / USUAL;
    let size = if set.small { 12.0 } else { 12.5 } * k;
    let inks = coloured(ui, set, language, text);
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let line = Some((size * if set.small { 1.5 } else { 1.6 }).round());
    for (ink, range) in inks.iter() {
        let font_id = if ink.bold { theme::code_strong(size) } else { theme::code(size) };
        job.append(&text[range.clone()], 0.0, TextFormat { font_id, color: ink.colour, line_height: line, ..Default::default() });
    }
    let fill = if set.small { look.page } else { look.side };
    let inside = Frame::NONE.fill(fill).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if set.small {
            ui.add(Label::new(job).wrap());
        } else {
            // Its lines stay whole, because in some languages they mean something.
            ScrollArea::horizontal().id_salt("code").show(ui, |ui| ui.add(Label::new(job).extend()));
        }
    });
    let whole = inside.response.rect;
    if text.is_empty() {
        return;
    }
    let done = ui.scope_id().with("copied");
    let copied = ui.data(|d| d.get_temp::<f64>(done)).is_some_and(|t| ui.input(|i| i.time) - t < 1.5);
    let label = if copied { "Copied" } else { "Copy" };
    let words = theme::set(ui.painter(), label, theme::body(12.0), look.soft, f32::INFINITY);
    let place = Rect::from_min_size(pos2(whole.right() - words.size().x - 20.0, whole.top() + 6.0), words.size() + vec2(14.0, 8.0));
    let response = ui.interact(place, ui.scope_id().with("copy"), Sense::click());
    describe(&response, false, "Copy Code");
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if copied || response.hovered() || response.has_focus() || ui.rect_contains_pointer(whole) {
        // It covers what is below it, so that both can be read.
        ui.painter().rect_filled(place, 6.0, if response.hovered() || response.has_focus() { look.fill } else { fill });
        ui.painter().galley(place.center() - words.size() / 2.0, words, look.soft);
    }
    if response.clicked() {
        ui.ctx().copy_text(text.to_owned());
        let now = ui.input(|i| i.time);
        ui.data_mut(|d| d.insert_temp(done, now));
        ui.ctx().request_repaint_after_secs(1.6);
    }
}

/// The colours of a piece of code. They are kept, because it takes a while to find them.
fn coloured(ui: &Ui, set: &Set, language: &str, text: &str) -> Arc<Vec<(Ink, Range<usize>)>> {
    let dark = ui.visuals().dark_mode;
    let mut h = DefaultHasher::new();
    (language, text, dark).hash(&mut h);
    let print = h.finish();
    let id = ui.scope_id().with("inks");
    if let Some((_, inks)) = ui.data(|d| d.get_temp::<(u64, Arc<Vec<(Ink, Range<usize>)>>)>(id)).filter(|(p, _)| *p == print) {
        return inks;
    }
    let inks = Arc::new(set.syntaxes.colour(language, dark, text));
    ui.data_mut(|d| d.insert_temp(id, (print, inks.clone())));
    inks
}

fn table(ui: &mut Ui, set: &Set, sides: &[Side], rows: &[Vec<Vec<Span>>], width: f32, chosen: Option<(&str, usize)>, clicks: &mut Vec<Click>) {
    const GAP: f32 = 26.0;
    let k = set.size / USUAL;
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return;
    }
    let look = set.look;
    let font = theme::body(13.5 * k);
    let measure = |text: &str| theme::set(ui.painter(), text, font.clone(), look.text, f32::INFINITY).size().x;
    // Hundreds of rows look much like the first ones.
    let some = || rows.iter().take(200);
    let mut widths = vec![50.0f32; columns];
    let mut least = vec![50.0f32; columns];
    for row in some() {
        for (i, cell) in row.iter().enumerate() {
            let words = markdown::plain(cell);
            widths[i] = widths[i].max(measure(&words) + GAP);
            let longest = words.split_whitespace().max_by_key(|w| w.len()).unwrap_or_default();
            least[i] = least[i].max(measure(longest).min(160.0 * k) + GAP);
        }
    }
    let (sum, smallest) = (widths.iter().sum::<f32>(), least.iter().sum::<f32>());
    let total = if sum <= width { width } else { width.max(smallest) };
    if sum > total {
        // Every column gets the room that its longest word needs, and the rest goes to those with more to say.
        let spare = total - smallest;
        let want: f32 = widths.iter().zip(&least).map(|(w, l)| w - l).sum();
        for (w, l) in widths.iter_mut().zip(&least) {
            *w = l + (*w - l) * spare / want.max(1.0);
        }
    }
    let mut show = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut before = 0;
        for (n, cells) in rows.iter().enumerate() {
            let (top, left) = (ui.cursor().top(), ui.cursor().left());
            let mut bottom = top;
            let mut x = left;
            for (i, cell) in cells.iter().enumerate() {
                let side = sides.get(i).copied().unwrap_or(Side::Left);
                let place = Rect::from_min_size(pos2(x, top + 8.0), vec2((widths[i] - 16.0).max(20.0), 0.0));
                x += widths[i];
                if cell.is_empty() {
                    continue;
                }
                let mut child = ui.new_child(UiBuilder::new().id_salt(("cell", n, i)).max_rect(place).layout(Layout::top_down(Align::Min)));
                let words = markdown::plain(cell);
                // What was chosen is counted over the whole table.
                let here = chosen.map_or(0, |(text, _)| if text.is_empty() { 0 } else { words.matches(text).count() });
                let mine = chosen.filter(|(_, nth)| (before..before + here).contains(nth)).map(|(text, nth)| (text, nth - before));
                before += here;
                let (font, colour) = if n == 0 { (theme::strong(12.5 * k), look.soft) } else { (font.clone(), look.text) };
                let how = Words { set, font, colour, line: 20.0 * k, side, chosen: mine, role: Role::Label };
                bottom = bottom.max(said(&mut child, &how, cell, clicks).bottom());
            }
            let line = Rect::from_min_max(pos2(left, top), pos2(left + total, bottom.max(top + 20.0) + 8.0));
            ui.allocate_rect(line, Sense::hover());
            ui.painter().hline(line.x_range(), line.bottom(), Stroke::new(1.0, look.line));
        }
    };
    if total > width + 0.5 {
        ScrollArea::horizontal().id_salt("table").show(ui, show);
    } else {
        show(ui);
    }
}

/// A picture as large as it is, if there is room. A click shows all of it.
pub fn picture(ui: &mut Ui, look: &Look, texture: &TextureHandle, (file, about, link): (&str, &str, Option<&str>), width: f32, clicks: &mut Vec<Click>) -> Rect {
    let size = texture.resolution_vec2() / ui.ctx().pixels_per_point();
    let shrinks = size.x > width;
    let size = size * (width / size.x).min(1.0);
    let sense = if link.is_some() || shrinks { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, if about.is_empty() { file } else { about }));
    Image::from_texture(texture).corner_radius(10.0).paint_at(ui, rect);
    ui.painter().rect_stroke(rect, 10.0, Stroke::new(if response.has_focus() { 2.0 } else { 1.0 }, if response.has_focus() { look.accent } else { look.line }), StrokeKind::Outside);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if link.is_some() || shrinks {
        let clicked = response.clicked();
        response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(link.unwrap_or("Show it larger"));
        if clicked {
            clicks.push(match link {
                Some(to) => Click::Link { to: to.to_owned(), note: false },
                None => Click::Picture(file.to_owned()),
            });
        }
    }
    rect
}

/// A quiet line in the place of a picture that is not here.
pub fn no_picture(ui: &mut Ui, set: &Set, text: String, link: Option<String>, clicks: &mut Vec<Click>) {
    let k = set.size / USUAL;
    let how = Words { set, font: theme::body(13.0 * k), colour: set.look.soft, line: 20.0 * k, side: Side::Left, chosen: None, role: Role::Label };
    said(ui, &how, &[Span { text, link, ..Default::default() }], clicks);
}

/// Where nothing is loaded, a picture is what it shows, in words.
pub fn in_words<'a>(set: &'a Set<'a>) -> impl FnMut(&mut Ui, (&str, &str, Option<&str>), f32, &mut Vec<Click>) + 'a {
    move |ui, (file, about, _), _, clicks| {
        let about = if about.is_empty() { file } else { about };
        no_picture(ui, set, format!("Picture: {about}"), Some(file.to_owned()), clicks);
    }
}

// ---- A file

/// The name of a Markdown file, what else is known about it, and the switch between the finished page and its text.
/// Returns what was chosen.
pub fn bar(ui: &mut Ui, look: &Look, title: &str, detail: &str, reading: bool, measure: f32) -> Option<bool> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), BAR), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, detail));
    let line = Rect::from_center_size(rect.center() + vec2(0.0, 2.0), vec2(measure.min(rect.width() - 24.0).max(0.0), 28.0));
    let switch = Rect::from_min_max(pos2(line.right() - line.width().min(136.0), line.top()), line.max);
    let key = keys(Command::ReadOrWrite);
    let names = [("Read", format!("Read the finished page ({key})")), ("Write", format!("Write in the text of the page ({key})"))];
    let chosen = segments(ui, look, switch, &names, usize::from(!reading));
    let room = switch.left() - line.left() - 16.0;
    let end = theme::write(ui.painter(), line.left_center(), title, theme::strong(13.0), look.soft, room);
    let room = switch.left() - end - 26.0;
    if room > 40.0 {
        theme::write(ui.painter(), pos2(end + 10.0, line.center().y), detail, theme::body(13.0), look.soft, room);
    }
    chosen.map(|i| i == 0).filter(|r| *r != reading)
}

/// How wide the text is. About 70 letters are comfortable to read.
pub fn measure(size: f32, room: f32) -> f32 {
    (size * 34.0).min(room - 48.0).max(0.0)
}

/// A Markdown file as a finished page.
pub fn page(app: &mut App, ui: &mut Ui, id: u64, pane: Pane, size: f32) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut shown = app.shown.remove(&id).unwrap_or_default();
    app.bring_up_to_date(&ctx, id, &mut shown);
    let from = app.doc(id).filter(|d| d.machine.is_local()).and_then(|d| d.path.clone()).map_or(Vec::new(), |path| app.linked_from(&path).to_vec());
    let mut actions: Vec<Action> = Vec::new();
    if let Some(at) = app.docs.iter().position(|d| d.id == id) {
        content(app, ui, look, at, pane, size, &mut shown, &from, &mut actions);
    }
    app.shown.insert(id, shown);
    for action in actions {
        action(app, &ctx);
    }
}

#[expect(clippy::too_many_arguments)]
fn content(app: &mut App, ui: &mut Ui, look: &Look, at: usize, pane: Pane, size: f32, shown: &mut Shown, from: &[(String, String)], actions: &mut Vec<Action>) {
    let free = app.palette.is_none() && app.dialog.is_none();
    let App { docs, syntaxes, find, .. } = app;
    let doc = &mut docs[at];
    let view = usize::from(doc.second != (pane == Pane::Mirror));
    let id = editor::view(doc.id, view == 1);
    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, Sense::hover());
    ui.interact(area, id, Sense::focusable_noninteractive());

    // The keyboard goes where the user clicks, and where a command wants it.
    let entered = pane != Pane::Active && ui.memory(|m| m.has_focus(id));
    let clicked = ui.input(|i| (i.pointer.any_pressed() || i.pointer.any_click()) && i.pointer.press_origin().or(i.pointer.interact_pos()).is_some_and(|p| area.contains(p)));
    if clicked && free && ui.rect_contains_pointer(area) {
        ui.memory_mut(|m| m.request_focus(id));
    }
    if pane == Pane::Active && doc.focus && ui.memory(|m| m.allows_interaction(ui.layer_id())) {
        doc.focus = ui.input(|i| i.pointer.any_click());
        if doc.focus {
            ui.ctx().request_repaint();
        }
        ui.memory_mut(|m| m.request_focus(id));
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if entered {
        actions.push(Box::new(|app, _| if !app.active_doc().is_some_and(|d| d.focus) { app.swap() }));
    }

    if focused {
        let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
            editor::take_back(ui.ctx(), doc, true);
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            editor::take_back(ui.ctx(), doc, false);
        }
    }

    let mut set = Set { ticks: true, gentle: true, ..Set::new(look, syntaxes, size) };
    // A command leads somewhere, or the other view of this page went on.
    let mut goal = shown.goal[view].take();
    if pane != Pane::Mirror
        && let Some(range) = doc.jump.take()
    {
        let length = doc.text.chars().count();
        doc.cursor = range.start.min(length)..range.end.min(length);
        doc.gentle = false;
        goal = goal.or(Some((shown.block_of(doc), true)));
    }
    if pane == Pane::Mirror && !doc.reading[1 - view] {
        let now = shown.block_of(doc);
        if shown.followed.replace(now) != Some(now) {
            goal = Some((now, true));
        }
    }
    let moves = ui.input(|i| i.smooth_scroll_delta().y != 0.0 || i.pointer.any_down());
    if let Some((block, gentle)) = goal {
        (set.goal, set.gentle) = (Some(block), gentle);
        shown.held[view] = goal;
    } else if moves && ui.rect_contains_pointer(area) {
        shown.held[view] = None;
    }
    if pane != Pane::Other {
        set.finder = find.as_ref().and_then(|f| f.query.finder().ok().flatten());
        set.chosen = shown.chosen(doc);
    }

    let width = measure(size, area.width());
    let left = area.left() + (area.width() - width) / 2.0;
    let mut clicks = Vec::new();
    let mut whole = ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
    // Otherwise a place that a key leads to would be off by this much.
    whole.spacing_mut().item_spacing.y = 0.0;
    let (mut first, mut go, mut to) = (None, None, None);
    let scrolled = ScrollArea::vertical().id_salt((id, "read")).auto_shrink(false).show(&mut whole, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let top = ui.cursor().top();
        ui.add_space(if from.is_empty() { 22.0 } else { 14.0 });
        let column = Rect::from_min_size(pos2(left, ui.cursor().top()), vec2(width, ui.available_height()));
        ui.scope_builder(UiBuilder::new().max_rect(column).layout(Layout::top_down(Align::Min)), |ui| {
            ui.set_width(width);
            if !from.is_empty() {
                let (line, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                go = editor::backlinks(ui, line.left_center() - vec2(0.0, 6.0), from, look, line.right());
            }
            if shown.blocks.is_empty() {
                no_picture(ui, &set, "There is nothing on this page yet.".into(), None, &mut clicks);
            }
            let Shown { blocks, prints, heights, pictures, .. } = shown;
            let set = &set;
            let mut hang = |ui: &mut Ui, picture: (&str, &str, Option<&str>), width: f32, clicks: &mut Vec<Click>| crate::reader::hang(ui, set, pictures, picture, width, clicks);
            first = draw(ui, set, blocks, Some((&mut heights[view], prints)), &mut hang, &mut clicks);
        });
        ui.add_space(80.0);
        let bottom = ui.cursor().top();
        if focused {
            to = scrolled_by_keys(ui, id, (top, bottom), &mut shown.glide[view]);
        }
    });
    if let Some(editor::Go::File(path)) = go {
        actions.push(Box::new(move |app, ctx| app.open_at(ctx, path, None)));
    }
    outline(ui, look, shown, view, first, Rect::from_min_max(pos2(left + width, area.top()), area.max));

    // Whoever goes on to write, or comes back later, starts from what they were reading.
    let moved = (scrolled.state.clamped_offset().y - shown.offset[view]).abs() > 1.0;
    shown.offset[view] = scrolled.state.clamped_offset().y;
    if moves || goal.is_some() || shown.glide[view].is_some_and(|y| (y - shown.offset[view]).abs() < 1.0) {
        shown.glide[view] = None;
    }
    if moved && goal.is_none() && pane != Pane::Mirror && to.is_none()
        && let Some(block) = first.and_then(|i| shown.blocks.get(i))
        && moves
    {
        let start = doc.text[..block.at.start.min(doc.text.len())].chars().count();
        doc.cursor = start..start;
    }
    if to.is_some() {
        shown.held[view] = None;
    }
    if focused && ui.input(|i| i.events.iter().any(|e| matches!(e, eframe::egui::Event::Text(t) if !t.trim().is_empty()))) {
        let key = keys(Command::ReadOrWrite);
        actions.push(Box::new(move |app, ctx| app.tell(ctx, format!("This page is open for reading. Choose Write to change it, or press {key}."))));
    }
    let doc = doc.id;
    for click in clicks {
        actions.push(match click {
            Click::Link { to, note } => Box::new(move |app, ctx| app.follow_link(ctx, doc, view, &to, note)),
            Click::Tick { at, done } => Box::new(move |app, ctx| app.tick_off(ctx, doc, at, done)),
            Click::Picture(file) => Box::new(move |app, ctx| app.show_larger(ctx, doc, &file)),
        });
    }
}

/// The keys that move a page, which begins and ends at these heights. Returns whether one of them did.
fn scrolled_by_keys(ui: &mut Ui, id: Id, (top, bottom): (f32, f32), glide: &mut Option<f32>) -> Option<()> {
    ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
    let height = ui.clip_rect().height();
    let offset = ui.clip_rect().top() - top;
    let screen = (height - 60.0).max(40.0);
    let end = (bottom - top - height).max(0.0);
    let from = glide.unwrap_or(offset);
    let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
    let to = if pressed(Modifiers::COMMAND, Key::Home) || pressed(Modifiers::COMMAND, Key::ArrowUp) || pressed(Modifiers::NONE, Key::Home) {
        0.0
    } else if pressed(Modifiers::COMMAND, Key::End) || pressed(Modifiers::COMMAND, Key::ArrowDown) || pressed(Modifiers::NONE, Key::End) {
        end
    } else if pressed(Modifiers::NONE, Key::ArrowDown) {
        from + 60.0
    } else if pressed(Modifiers::NONE, Key::ArrowUp) {
        from - 60.0
    } else if pressed(Modifiers::SHIFT, Key::Space) || pressed(Modifiers::NONE, Key::PageUp) {
        from - screen
    } else if pressed(Modifiers::NONE, Key::Space) || pressed(Modifiers::NONE, Key::PageDown) {
        from + screen
    } else {
        return None;
    }.clamp(0.0, end);
    *glide = Some(to);
    // A place and not a distance, because the page may still be on its way from something else.
    ui.scroll_to_rect(Rect::from_min_size(pos2(ui.clip_rect().left(), top + to), vec2(1.0, 0.0)), Some(Align::Min));
    Some(())
}

/// The headings of a long page, in the empty room beside it.
fn outline(ui: &mut Ui, look: &Look, shown: &mut Shown, view: usize, first: Option<usize>, room: Rect) {
    const LINE: f32 = 24.0;
    let headings: Vec<(usize, u8, String)> = shown.blocks.iter().enumerate().filter_map(|(i, b)| match &b.block {
        Block::Heading(level @ 2..=3, words) => Some((i, *level, markdown::plain(words))),
        _ => None,
    }).collect();
    if room.width() < OUTLINE || headings.len() < 3 {
        return;
    }
    let here = headings.iter().rposition(|h| first.is_some_and(|f| h.0 <= f + 1));
    let place = Rect::from_min_max(pos2(room.left() + 34.0, room.top() + 24.0), pos2((room.left() + 34.0 + 220.0).min(room.right() - 14.0), room.bottom() - 16.0));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place).layout(Layout::top_down(Align::Min)));
    let mut goal = None;
    ScrollArea::vertical().id_salt(("outline", view)).auto_shrink([false, true]).show(&mut ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (n, (block, level, words)) in headings.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), Sense::click());
            describe(&response, here == Some(n), &format!("Go to {words}"));
            let current = here == Some(n);
            let colour = if current || response.hovered() || response.has_focus() { look.text } else { look.soft };
            let left = rect.left() + f32::from(*level - 2) * 14.0;
            theme::write(ui.painter(), pos2(left, rect.center().y), words, if current { theme::strong(12.5) } else { theme::body(12.5) }, colour, rect.right() - left);
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                goal = Some(*block);
            }
        }
    });
    if let Some(block) = goal {
        shown.goal[view] = Some((block, false));
    }
}

/// What an agent says, or the beginning of a file, in a narrow column. `id` tells one text from another.
pub fn aside(ui: &mut Ui, set: &Set, id: impl Hash + std::fmt::Debug, text: &str, taste: Taste) -> Vec<Click> {
    let mut h = DefaultHasher::new();
    (text, taste.tags, taste.report, taste.lines).hash(&mut h);
    let print = h.finish();
    // Taken apart once, and again when more of it has arrived.
    let id = Id::unique(("aside", id));
    let kept = ui.data(|d| d.get_temp::<(u64, Arc<Vec<Placed>>)>(id)).filter(|(p, _)| *p == print);
    let blocks = kept.map_or_else(|| {
        let blocks = Arc::new(markdown::read_as(text, taste));
        ui.data_mut(|d| d.insert_temp(id, (print, blocks.clone())));
        blocks
    }, |(_, blocks)| blocks);
    let mut clicks = Vec::new();
    ui.scope_builder(UiBuilder::new().id_salt(id), |ui| draw(ui, set, &blocks, None, &mut in_words(set), &mut clicks));
    clicks
}
