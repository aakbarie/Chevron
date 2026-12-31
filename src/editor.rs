//! The page being edited. Code gets line numbers and highlighting; Markdown is set like a book.

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::text::{CCursor, CCursorRange, CharIndex, LayoutJob, LayoutSection};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{
    Align, Align2, Area, Color32, CursorIcon, EventFilter, FontId, Frame, Galley, Id, Key, Margin, Modifiers, Order, Pos2, Rect, Role, ScrollArea,
    Sense, Shape, Stroke, TextBuffer, TextEdit, TextFormat, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};

use crate::memory;
use crate::chunks::is_report;
use crate::document::Document;
use crate::editing::{self, Hit};
use crate::help::{Mark, Tongue, word_around};
use crate::highlight::{self, Cache, MAX_BYTES, Syntaxes};
use crate::lsp::Weight;
use crate::prose::Part;
use crate::debug::Breakpoint;
use crate::session::Language;
use crate::theme::{self, Look};
use crate::view::context_menu;

pub struct Marks<'a> {
    pub hits: &'a [Hit],
    pub current: Option<usize>,
    pub problems: &'a [Mark],
    pub breakpoints: &'a [Breakpoint],
    /// Where code is paused, and whether it goes on from there.
    pub paused: Option<(usize, bool)>,
}

/// What happened on the page in this frame, and where things are on it.
#[derive(Default)]
pub struct Seen {
    pub typed: bool,
    /// The letter that was typed, if it was only one.
    pub letter: Option<char>,
    pub moved: bool,
    /// The letter that the pointer has been resting on.
    pub resting: Option<usize>,
    /// The letter under the pointer.
    pub over: Option<usize>,
    /// A click with Ctrl on this letter.
    pub asked: Option<usize>,
    galley: Option<(Arc<Galley>, Vec2)>,
    pub page: Option<Rect>,
}

impl Seen {
    /// Where a letter is on the screen.
    pub fn place(&self, at: usize) -> Option<Rect> {
        self.galley.as_ref().map(|(galley, origin)| galley.pos_from_cursor(CCursor::new(at)).translate(*origin))
    }
}

/// What Memory Alpha knows about links.
pub struct Links<'a> {
    /// Names to offer while a link is typed.
    pub names: &'a [String],
    /// Notes that point at this page: their titles and paths.
    pub from: &'a [(String, String)],
}

/// Somewhere the user wants to go from here.
pub enum Go {
    Link(String),
    File(String),
    /// Run the chunk that starts at this line.
    Run(usize),
    /// Set or remove the breakpoint at a line.
    Breakpoint(usize),
    /// Say when to pause at this breakpoint.
    PauseWhen(usize),
    /// The keyboard came to this page from the one beside it.
    Here,
}

/// The list of names that appears after `[[`.
#[derive(Clone, Copy, Default)]
struct Offer {
    open: bool,
    selected: usize,
}

pub fn id(doc: &Document) -> Id {
    view(doc.id, doc.second)
}

/// The same document can be on show twice.
pub fn view(doc: u64, second: bool) -> Id {
    let id = Id::unique(("editor", doc));
    if second { id.with("second") } else { id }
}

/// Change the whole text at once, in a way that Undo takes back in one step.
pub fn change(ctx: &eframe::egui::Context, doc: &mut Document, text: String, cursor: Range<usize>) {
    let id = id(doc);
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    let mut undoer = state.undoer();
    let at = |r: &Range<usize>| CCursorRange::two(CCursor::new(r.start), CCursor::new(r.end));
    undoer.add_undo(&(at(&doc.cursor), std::mem::replace(&mut doc.text, text)));
    state.set_undoer(undoer);
    state.store(ctx, id);
    doc.cursor = cursor.clone();
    doc.jump = Some(cursor);
    doc.gentle = true;
    doc.touch();
}

/// Take back the last change of a page that is open for reading, or make it again. Whoever writes has the text box for that.
pub fn take_back(ctx: &eframe::egui::Context, doc: &mut Document, again: bool) {
    let id = id(doc);
    let Some(mut state) = TextEditState::load(ctx, id) else { return };
    let mut undoer = state.undoer();
    let now = (CCursorRange::two(CCursor::new(doc.cursor.start), CCursor::new(doc.cursor.end)), doc.text.clone());
    let before = if again { undoer.redo(&now) } else { undoer.undo(&now) }.cloned();
    state.set_undoer(undoer);
    state.store(ctx, id);
    if let Some((cursor, text)) = before {
        let cursor = cursor.as_sorted_char_range();
        doc.text = text;
        doc.cursor = usize::from(cursor.start)..usize::from(cursor.end);
        doc.jump = Some(doc.cursor.clone());
        doc.gentle = true;
        doc.touch();
    }
}

/// Whether to set this as a page of prose instead of code.
pub fn is_prose(doc: &Document) -> bool {
    let ext = doc.extension();
    // A notebook that cannot be shown as a page is code.
    let page = matches!(ext.as_str(), "md" | "markdown") || is_report(&ext) && (ext != "ipynb" || doc.is_notebook());
    page && doc.text.len() <= MAX_BYTES
}

/// How a page is on show.
#[derive(Clone, Copy, PartialEq)]
pub enum Pane {
    /// The one that commands are about.
    Active,
    /// Beside it.
    Other,
    /// Beside it, and the same document.
    Mirror,
}

/// `detail` is the quiet line under the file's name.
#[expect(clippy::too_many_arguments)]
pub fn show(ui: &mut Ui, doc: &mut Document, detail: &str, cache: &mut Cache, syntaxes: &Syntaxes, marks: &Marks<'_>, links: &Links<'_>, size: f32, pane: Pane, seen: &mut Seen) -> Option<Go> {
    let look = theme::look(ui.ctx());
    let id = view(doc.id, doc.second != (pane == Pane::Mirror));
    // While the keyboard is on its way to the other view, it is still here for a moment.
    let entered = pane != Pane::Active && !(pane == Pane::Mirror && doc.focus) && ui.memory(|m| m.has_focus(id));
    // Whatever the commands are about has the cursor and the jumps.
    let live = pane != Pane::Mirror || entered;
    let ext = doc.extension();
    let prose = is_prose(doc);
    let font = if prose { theme::prose(size * PROSE) } else { theme::code(size) };

    let mut reveal = None;
    if let Some(range) = doc.jump.take_if(|_| pane != Pane::Mirror) {
        let length = doc.text.chars().count();
        // Set here as well, because the text box only reports its cursor while it has the keyboard.
        doc.cursor = range.start.min(length)..range.end.min(length);
        select(ui, id, doc.cursor.clone());
        reveal = Some(if std::mem::take(&mut doc.gentle) { None } else { Some(Align::Center) });
    }
    // While something lies over the page, the keyboard has to wait.
    if pane == Pane::Active && doc.focus && ui.memory(|m| m.allows_interaction(ui.layer_id())) {
        // A click on something else, such as a button that leads here, takes the keyboard away again in this frame.
        doc.focus = ui.input(|i| i.pointer.any_click());
        if doc.focus {
            ui.ctx().request_repaint();
        }
        ui.memory_mut(|m| m.request_focus(id));
    }
    let has_focus = ui.memory(|m| m.has_focus(id));
    let offer_id = id.with("offer");
    let mut offer: Offer = ui.data(|d| d.get_temp(offer_id)).unwrap_or_default();
    let typing = editing::open_link(&doc.text, doc.cursor.end).filter(|_| offer.open && prose);
    let offered = typing.clone().map_or(Vec::new(), |r| matching(links.names, &doc.text[bytes(&doc.text, &r)]));
    let mut picked = None;
    if has_focus && !offered.is_empty() {
        let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if pressed(Key::ArrowDown) {
            offer.selected += 1;
        }
        if pressed(Key::ArrowUp) {
            offer.selected = offer.selected.saturating_sub(1);
        }
        offer.selected = offer.selected.min(offered.len() - 1);
        if pressed(Key::Enter) || pressed(Key::Tab) {
            picked = Some(offer.selected);
        }
        offer.open = !pressed(Key::Escape);
    }
    if has_focus && keys(ui, doc, id, &ext) {
        reveal = Some(None);
    }

    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, Sense::hover());
    let digit = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    // Room on the left: line numbers for code, an even margin for prose.
    let left = if prose {
        // About 70 characters, which is comfortable to read.
        let measure = (font.size * 34.0).min(area.width() - 48.0);
        (area.width() - measure) / 2.0
    } else {
        let lines = doc.text.matches('\n').count() + 1;
        digit * (lines.to_string().len().max(3) + 4) as f32
    };
    let gutter = Rect::from_min_max(area.min, pos2(area.left() + left, area.bottom()));
    let mut body = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(gutter.right_top(), area.max)));

    let dark = ui.visuals().dark_mode;
    cache.update_chunks(&ext, &doc.text);
    let chunks = cache.chunks.clone();
    let mut layouter = |ui: &Ui, text: &dyn TextBuffer, wrap: f32| {
        let mut job = LayoutJob { text: text.as_str().to_owned(), ..Default::default() };
        if prose {
            cache.update_page(text.as_str());
            syntaxes.update_code(cache, &ext, dark, text.as_str());
            job.wrap.max_width = wrap;
            job.sections = page(cache, look, size);
        } else {
            syntaxes.update(cache, &ext, dark, text.as_str());
            job.wrap.max_width = f32::INFINITY;
            let section = |(ink, r): &(highlight::Ink, Range<usize>)| {
                let font = if ink.bold { theme::code_strong(size) } else { font.clone() };
                LayoutSection::new(r.start.into()..r.end.into(), format(font, ink.colour, size * CODE_LINE))
            };
            job.sections = cache.spans.iter().map(section).collect();
        }
        if job.sections.is_empty() {
            // Gives an empty document a cursor of the right height.
            let line = if prose { size * PROSE * PROSE_LINE } else { size * CODE_LINE };
            job.sections.push(LayoutSection::new(0.into()..0.into(), format(font.clone(), look.text, line)));
        }
        ui.fonts_mut(|f| f.layout_job(job))
    };

    let mut go = None;
    let mut anchor = None;
    // The lines on which chunks start and end, and the place of each start on the screen.
    let mut plays = Vec::new();
    let scroll = if prose { ScrollArea::vertical() } else { ScrollArea::both() };
    scroll.id_salt(id).auto_shrink(false).show(&mut body, |body| {
        let visible = body.clip_rect();
        go = heading(body, doc, detail, links.from, prose, look);
        let space = body.available_size();
        // Reserved now and filled in later, so that it ends up behind the text.
        let behind = body.painter().add(Shape::Noop);
        let text = TextEdit::multiline(&mut doc.text)
            .id(id)
            .font(font.clone())
            .frame(Frame::NONE)
            .margin(Margin { left: 0, right: if prose { 0 } else { 48 }, top: 0, bottom: 96 })
            .lock_focus(true)
            .desired_width(if prose { area.width() - left * 2.0 } else { f32::INFINITY })
            .min_size(vec2(if prose { 0.0 } else { space.x }, space.y))
            .layouter(&mut layouter);
        let output = text.show(body);
        if has_focus {
            // Escape closes things on top of the page, but the keyboard stays here.
            let filter = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            body.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        }

        let response = &output.response.response;
        let typed = response.changed();
        if typed {
            doc.touch();
        }
        let galley = &output.galley;
        let origin = output.galley_pos.to_vec2();
        seen.galley = Some((galley.clone(), origin));
        seen.page = Some(visible);
        if let Some(range) = output.cursor_range.filter(|_| live) {
            let chars = range.as_sorted_char_range();
            let cursor = chars.start.0..chars.end.0;
            seen.typed = typed;
            seen.moved = !typed && cursor != doc.cursor;
            if typed && cursor.start == doc.cursor.start + 1 {
                seen.letter = doc.text[..editing::byte_of(&doc.text, cursor.start)].chars().next_back();
            }
            if typed {
                let open = prose && !links.names.is_empty() && editing::open_link(&doc.text, cursor.end).is_some();
                offer = Offer { open, selected: 0 };
            } else if cursor != doc.cursor {
                offer.open = false;
            }
            doc.cursor = cursor;
            if let Some(align) = reveal {
                let mut target = galley.pos_from_cursor(range.primary).translate(origin).expand2(vec2(40.0, size * 2.0));
                if align.is_some() && target.right() < origin.x + visible.width() {
                    // Centre it from top to bottom only: keep the start of the lines in view if possible.
                    target = Rect::from_x_y_ranges(origin.x..=origin.x + visible.width(), target.y_range());
                }
                body.scroll_to_rect(target, align);
            }
        }

        if prose && ui.input(|i| i.modifiers.command) {
            let link = |pos: Pos2| memory::link_at(&doc.text, galley.cursor_from_pos((pos - origin).to_vec2()).index.0);
            if let Some(link) = response.hover_pos().and_then(link) {
                ui.set_cursor_icon(CursorIcon::PointingHand);
                go = go.take().or(response.clicked().then_some(Go::Link(link)));
            }
        }
        let under = response.hover_pos().filter(|_| !prose).and_then(|pos| letter_at(galley, pos - origin));
        seen.over = under;
        if let Some(at) = under {
            let (still, held, ctrl) = ui.input(|i| (i.pointer.time_since_last_movement(), i.pointer.any_down(), i.modifiers.command));
            if ctrl && let Some(language) = Tongue::of(&ext) {
                // The name is a link as long as the key is down.
                let word = word_around(&doc.text, at, language);
                if !word.is_empty() {
                    let place = |at| galley.pos_from_cursor(CCursor::new(at)).translate(origin);
                    let (from, to) = (place(word.start), place(word.end));
                    body.painter().hline(from.left()..=to.left(), from.bottom() - 2.0, Stroke::new(1.0, look.accent));
                    ui.set_cursor_icon(CursorIcon::PointingHand);
                    seen.asked = response.clicked().then_some(at);
                }
            } else if !held && still >= REST {
                seen.resting = Some(at);
            } else if !held {
                ui.ctx().request_repaint_after_secs(REST - still);
            }
        }
        if let Some(typing) = &typing {
            anchor = Some(galley.pos_from_cursor(CCursor::new(typing.start)).translate(origin).left_bottom());
        }

        let row = |i: usize| galley.rows.get(i).map(|r| r.rect().translate(origin));
        let first = galley.rows.partition_point(|r| r.rect().bottom() + origin.y < visible.top());
        let shown = (first..galley.rows.len()).take_while(|i| row(*i).is_some_and(|r| r.top() < visible.bottom()));
        let shown = first..shown.last().map_or(first, |i| i + 1);
        let cursor_row = galley.layout_from_cursor(CCursor::new(doc.cursor.end)).row;

        let mut shapes = Vec::new();
        if !prose
            && live
            && doc.cursor.is_empty()
            && let Some(r) = row(cursor_row)
        {
            let line = Rect::from_x_y_ranges(visible.x_range(), r.y_range());
            shapes.push(Shape::rect_filled(line, 0.0, look.side));
        }
        let starts = line_starts(galley);
        if let Some(r) = marks.paused.filter(|_| !prose).and_then(|(line, _)| row(*starts.get(line)?)) {
            let line = Rect::from_x_y_ranges(visible.x_range(), r.y_range());
            shapes.push(Shape::rect_filled(line, 0.0, look.spark.gamma_multiply(if marks.paused.is_some_and(|p| p.1) { 0.2 } else { 0.1 })));
        }
        if prose {
            // Code lies on a surface of its own.
            for chunk in &chunks {
                let last = starts.len() - 1;
                let (Some(top), Some(bottom)) = (row(starts[chunk.head.min(last)]), row(starts[chunk.lines.end.min(last)])) else { continue };
                if bottom.bottom() < visible.top() || top.top() > visible.bottom() {
                    continue;
                }
                let width = area.width() - left * 2.0;
                let band = Rect::from_min_max(pos2(origin.x - 14.0, top.top() - 3.0), pos2(origin.x + width + 14.0, bottom.bottom() + 3.0));
                shapes.push(Shape::rect_filled(band, 10.0, look.side));
                if chunk.language.is_some() {
                    plays.push((chunk.head, pos2(band.right() - 18.0, top.center().y), chunk.off));
                }
            }
        } else {
            for chunk in chunks.iter().filter(|c| c.lines.start > c.head) {
                if let Some(r) = starts.get(chunk.head).and_then(|i| row(*i)).filter(|r| r.bottom() > visible.top() && r.top() < visible.bottom()) {
                    plays.push((chunk.head, pos2((r.right() + 24.0).min(visible.right() - 20.0), r.center().y), false));
                }
            }
        }
        let from = marks.hits.partition_point(|h| starts.get(h.line + 1).is_some_and(|next| *next <= shown.start));
        for (i, hit) in marks.hits.iter().enumerate().skip(from) {
            if starts.get(hit.line).is_none_or(|r| *r >= shown.end) {
                break;
            }
            let colour = if marks.current == Some(i) { look.hit_current } else { look.hit };
            for mark in places(galley, &starts, hit) {
                shapes.push(Shape::rect_filled(mark.translate(origin).shrink2(vec2(-1.0, 1.0)), 3.0, colour));
            }
        }
        for mark in marks.problems.iter().filter(|m| starts.get(m.line).is_some_and(|r| *r < shown.end) && starts.get(m.line + 1).is_none_or(|r| *r > shown.start)) {
            for place in places(galley, &starts, &Hit { line: mark.line, cols: mark.cols.clone(), chars: mark.chars.clone() }) {
                underline(&mut shapes, place.translate(origin), mark.weight, look);
            }
        }
        body.painter().set(behind, Shape::Vec(shapes));
        for (line, at, off) in plays {
            let response = body.interact(Rect::from_center_size(at, vec2(26.0, 26.0)), id.with(("play", line)), Sense::click());
            theme::describe(&response, false, &format!("Run Chunk at Line {}", line + 1));
            let near = response.hovered() || response.has_focus();
            if near {
                body.painter().circle_filled(at, 13.0, look.fill);
            }
            theme::draw_icon(body.painter(), at, theme::Icon::Play, if near { look.text } else if off { look.faint } else { look.soft });
            let hint = if off { "Run this chunk. It is left out when the whole file runs.".to_owned() } else { format!("Run this chunk ({})", crate::view::keys(crate::app::Command::RunChunk)) };
            if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint).clicked() {
                go = Some(Go::Run(line));
            }
        }

        if !prose {
            let numbers = ui.painter_at(gutter);
            let points = Language::of(&ext).is_some().then(|| ui.interact(gutter, id.with("gutter"), Sense::click()));
            let over = points.as_ref().and_then(|r| r.hover_pos().or(r.interact_pointer_pos()));
            for i in shown {
                let Some(r) = row(i) else { break };
                let dot = pos2(gutter.left() + 10.0, r.center().y);
                let point = marks.breakpoints.iter().find(|p| p.line == i);
                let near = over.is_some_and(|pos| r.y_range().contains(pos.y));
                if let Some(point) = point {
                    let place = Rect::from_x_y_ranges(gutter.x_range(), r.y_range());
                    let response = ui.interact(place, id.with(("breakpoint", i)), Sense::click());
                    theme::describe(&response, false, &format!("Breakpoint at Line {}", i + 1));
                    numbers.circle_filled(dot, 4.5, if response.hovered() { look.danger.gamma_multiply(0.75) } else { look.danger });
                    if !point.condition.is_empty() {
                        // Two lines, like in "equal".
                        for y in [-1.3, 1.3] {
                            numbers.hline(dot.x - 2.0..=dot.x + 2.0, dot.y + y, Stroke::new(1.1, look.page));
                        }
                    }
                    let hint = if point.condition.is_empty() { "The code pauses here when it is debugged".to_owned() } else { format!("The code pauses here when {}", point.condition) };
                    let response = response.on_hover_text(format!("{hint}\nClick to remove. Right-click to say when it counts."));
                    if response.clicked() {
                        go = Some(Go::Breakpoint(i));
                    }
                    context_menu(&response, |ui| {
                        if ui.button("When to Pause…").clicked() {
                            go = Some(Go::PauseWhen(i));
                        }
                        if ui.button("Remove Breakpoint").clicked() {
                            go = Some(Go::Breakpoint(i));
                        }
                    });
                } else if near {
                    numbers.circle_filled(dot, 4.5, look.danger.gamma_multiply(0.3));
                    if points.as_ref().is_some_and(|r| r.clicked()) {
                        go = Some(Go::Breakpoint(i));
                    }
                }
                if let Some((_, first)) = marks.paused.filter(|p| p.0 == i) {
                    let colour = if first { look.spark } else { look.soft };
                    let tip = pos2(gutter.right() - digit * 0.5, r.center().y);
                    numbers.add(Shape::convex_polygon(vec![tip, tip + vec2(-6.0, -4.5), tip + vec2(-6.0, 4.5)], colour, Stroke::NONE));
                }
                let worst = marks.problems.iter().filter(|m| m.line == i && m.weight != Weight::Hint).map(|m| m.weight).min();
                let colour = match worst {
                    Some(weight) => shade(weight, look),
                    None if i == cursor_row && live => look.text,
                    None => look.faint,
                };
                let at = pos2(gutter.right() - digit * 2.0, r.center().y);
                numbers.text(at, Align2::RIGHT_CENTER, i + 1, theme::code(size * 0.86), colour);
            }
        }
    });

    if let (Some(typing), Some(anchor)) = (typing, anchor.filter(|_| offer.open && !offered.is_empty())) {
        let (clicked, inside) = names(ui, id, anchor, &offered, offer.selected, look);
        picked = picked.or(clicked);
        if let Some(name) = picked.and_then(|i| offered.get(i)) {
            let end = editing::finish_link(&mut doc.text, typing, name);
            doc.touch();
            doc.jump = Some(end);
            doc.gentle = true;
            doc.focus = true;
            offer.open = false;
        } else if !has_focus && !inside {
            offer.open = false;
        }
    }
    ui.data_mut(|d| d.insert_temp(offer_id, offer));
    if entered { Some(Go::Here) } else { go }
}

/// The colour of a problem.
pub fn shade(weight: Weight, look: &Look) -> Color32 {
    match weight {
        Weight::Error => look.danger,
        Weight::Warning => look.spark,
        Weight::Hint => look.faint,
    }
}

/// A fine wave under a mistake, and dots under what is only a matter of style.
fn underline(shapes: &mut Vec<Shape>, place: Rect, weight: Weight, look: &Look) {
    let colour = shade(weight, look);
    let y = place.bottom() - 2.5;
    if weight == Weight::Hint {
        shapes.extend(Shape::dotted_line(&[pos2(place.left(), y), pos2(place.right(), y)], colour, 4.0, 0.8));
        return;
    }
    let steps = ((place.width() / 2.5).ceil() as usize).clamp(2, 400);
    let wave = (0..=steps).map(|i| pos2(place.left() + place.width() * i as f32 / steps as f32, y + if i % 2 == 0 { 1.2 } else { -1.2 }));
    shapes.push(Shape::line(wave.collect(), Stroke::new(1.2, colour)));
}

/// The letter at a place, if there is one and not only the empty space behind a line.
fn letter_at(galley: &Galley, at: Pos2) -> Option<usize> {
    let row = galley.rows.iter().find(|r| r.rect().y_range().contains(at.y))?;
    if !row.rect().x_range().contains(at.x) {
        return None;
    }
    let index = galley.cursor_from_pos(at.to_vec2()).index.0;
    // That is the nearest gap between letters, which can be the one behind it.
    let gap = galley.pos_from_cursor(CCursor::new(index)).left();
    Some(if gap > at.x { index.saturating_sub(1) } else { index })
}

/// Open the list of names, as if the page had just been typed in.
#[cfg(feature = "shot")]
pub fn offer_names(ctx: &eframe::egui::Context, doc: &Document) {
    ctx.data_mut(|d| d.insert_temp(id(doc).with("offer"), Offer { open: true, selected: 1 }));
}

fn bytes(text: &str, chars: &Range<usize>) -> Range<usize> {
    editing::byte_of(text, chars.start)..editing::byte_of(text, chars.end)
}

/// The names that fit what was typed, best first.
fn matching(names: &[String], typed: &str) -> Vec<String> {
    const MOST: usize = 7;
    let mut found: Vec<(i32, &String)> = names.iter().filter_map(|n| Some((editing::fuzzy(typed, n)?, n))).collect();
    if !typed.is_empty() {
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    }
    found.into_iter().take(MOST).map(|(_, n)| n.clone()).collect()
}

/// Shows names below the link being typed. Returns the one that was clicked, and whether the pointer is over them.
fn names(ui: &Ui, id: Id, at: Pos2, names: &[String], selected: usize, look: &Look) -> (Option<usize>, bool) {
    let mut clicked = None;
    let area = Area::new(id.with("names")).order(Order::Foreground).fixed_pos(at + vec2(-14.0, 6.0));
    let response = area.show(ui.ctx(), |ui| {
        let shadow = ui.visuals().popup_shadow;
        Frame::NONE.fill(look.card).stroke(Stroke::new(1.0, look.line)).corner_radius(12.0).inner_margin(5.0).shadow(shadow).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, name) in names.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(vec2(260.0, 30.0), Sense::click());
                theme::describe(&response, i == selected, name);
                if i == selected || response.hovered() {
                    ui.painter().rect_filled(rect, 8.0, if i == selected { look.fill } else { look.hover });
                }
                theme::write(ui.painter(), rect.left_center() + vec2(10.0, 0.0), name, theme::body(13.5), look.text, 240.0);
                if response.clicked() {
                    clicked = Some(i);
                }
            }
        });
    });
    (clicked, response.response.contains_pointer())
}

/// Prose is larger than code at the same setting, because Garamond is a small, light face.
pub const PROSE: f32 = 1.36;
const PROSE_LINE: f32 = 1.45;
const CODE_LINE: f32 = 1.55;
/// How long the pointer has to rest on a name before it is explained, in seconds.
const REST: f32 = 0.45;

fn format(font_id: FontId, color: Color32, line: f32) -> TextFormat {
    TextFormat { extra_letter_spacing: theme::tracking(font_id.size), font_id, color, line_height: Some(line.round()), ..Default::default() }
}

fn page(cache: &Cache, look: &Look, size: f32) -> Vec<LayoutSection> {
    let body = size * PROSE;
    let line = body * PROSE_LINE;
    let heading = |level: u8, colour| {
        let size = body * [1.9, 1.5, 1.25][(level as usize - 1).min(2)];
        format(theme::title(size), colour, size * 1.3)
    };
    let mut sections = Vec::with_capacity(cache.parts.len() + cache.code.len());
    // Lines are centred on their height, so this puts both typefaces on one baseline.
    let small = size * 0.98;
    let mono = |font, colour| format(font, colour, line - 0.71 * (body - small));
    let mut code = cache.code.iter().peekable();
    for (i, (part, r)) in cache.parts.iter().enumerate() {
        while code.next_if(|(_, c)| c.end <= r.start).is_some() {}
        if *part == Part::Code && code.peek().is_some_and(|(_, c)| c.start < r.end) {
            // The colours of a chunk cover all of it.
            let mut at = r.start;
            while let Some((ink, c)) = code.next_if(|(_, c)| c.start < r.end) {
                if at < c.start {
                    sections.push(LayoutSection::new(at.into()..c.start.into(), mono(theme::code(small), look.text)));
                }
                let font = if ink.bold { theme::code_strong(small) } else { theme::code(small) };
                at = c.end.min(r.end);
                sections.push(LayoutSection::new(c.start.max(r.start).into()..at.into(), mono(font, ink.colour)));
            }
            if at < r.end {
                sections.push(LayoutSection::new(at.into()..r.end.into(), mono(theme::code(small), look.text)));
            }
            continue;
        }
        let format = match (part, cache.parts.get(i + 1)) {
            (Part::Mark, Some((Part::Heading(level), _))) => heading(*level, look.faint),
            (Part::Heading(level), _) => heading(*level, look.text),
            (Part::Body, _) => format(theme::prose(body), look.text, line),
            (Part::Bold, _) => format(theme::prose_strong(body), look.text, line),
            (Part::Mark, _) => format(theme::prose(body), look.faint, line),
            (Part::Link, _) => format(theme::prose(body), look.accent, line),
            (Part::Code, _) => mono(theme::code(small), look.text),
            (Part::Fence, _) => mono(theme::code(small), look.faint),
        };
        sections.push(LayoutSection::new(r.start.into()..r.end.into(), format));
    }
    sections
}

/// The file's name and details. They scroll away with the page, but not sideways.
/// Returns a note that was clicked, if this page is linked from any.
fn heading(ui: &mut Ui, doc: &Document, detail: &str, from: &[(String, String)], prose: bool, look: &Look) -> Option<Go> {
    // The page brings its own title, and its name stands above it.
    let height = match prose {
        true if from.is_empty() => 22.0,
        true => 48.0,
        false => 122.0,
    };
    let (rect, response) = ui.allocate_exact_size(vec2(1.0, height), Sense::hover());
    // Code can be scrolled sideways, so its heading holds on to the edge that is visible.
    let left = if prose { rect.left() } else { ui.clip_rect().left() };
    let width = ui.clip_rect().right() - left - 24.0;
    let p = ui.painter();
    if prose {
        if !from.is_empty() {
            return backlinks(ui, pos2(left, rect.top() + 25.0), from, look, left + width);
        }
    } else {
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, detail));
        theme::write(p, pos2(left, rect.top() + 46.0), &doc.title(), theme::title(38.0), look.text, width);
        theme::write(p, pos2(left, rect.top() + 81.0), detail, theme::body(13.0), look.soft, width);
    }
    None
}

pub fn backlinks(ui: &mut Ui, at: Pos2, from: &[(String, String)], look: &Look, right: f32) -> Option<Go> {
    let mut go = None;
    let mut x = theme::write(ui.painter(), at, "Linked from", theme::body(13.0), look.soft, right - at.x) + 8.0;
    for (title, path) in from {
        let galley = theme::set(ui.painter(), title, theme::body(13.0), look.accent, 240.0);
        let rect = Align2::LEFT_CENTER.anchor_size(pos2(x, at.y), galley.size());
        if rect.right() > right {
            break;
        }
        let response = ui.interact(rect.expand2(vec2(3.0, 4.0)), ui.scope_id().with(("from", path)), Sense::click());
        theme::describe(&response, false, &format!("Linked from {title}"));
        if response.hovered() || response.has_focus() {
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, look.accent));
        }
        ui.painter().galley(rect.min, galley, look.accent);
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            go = Some(Go::File(path.clone()));
        }
        x = rect.right() + 14.0;
    }
    go
}

/// The row on which each line starts. Long lines of prose take up several rows.
fn line_starts(galley: &Galley) -> Vec<usize> {
    let after = galley.rows.iter().enumerate().filter(|(_, r)| r.ends_with_newline).map(|(i, _)| i + 1);
    std::iter::once(0).chain(after).collect()
}

/// Where a search result is within the galley: one rectangle for each row it touches.
fn places(galley: &Galley, starts: &[usize], hit: &Hit) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut offset = 0;
    for row in galley.rows.iter().skip(starts.get(hit.line).copied().unwrap_or(usize::MAX)) {
        let end = offset + row.glyphs.len();
        let (from, to) = (hit.cols.start.max(offset), hit.cols.end.min(end));
        if from < to {
            let x = |col: usize| row.rect().left() + row.x_offset(CharIndex(col - offset));
            out.push(Rect::from_x_y_ranges(x(from)..=x(to), row.rect().y_range()));
        }
        if row.ends_with_newline || end >= hit.cols.end {
            break;
        }
        offset = end;
    }
    out
}

fn select(ui: &Ui, id: Id, range: Range<usize>) {
    let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end))));
    state.store(ui.ctx(), id);
}

/// Keys that need to know about code. Returns whether anything was edited.
fn keys(ui: &Ui, doc: &mut Document, id: Id, ext: &str) -> bool {
    let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
    // Shift+Tab first, because plain Tab would match it too.
    let edit: Box<dyn Fn(&mut String, Range<usize>) -> Range<usize>> = if pressed(Modifiers::SHIFT, Key::Tab) {
        Box::new(editing::outdent)
    } else if pressed(Modifiers::NONE, Key::Tab) {
        Box::new(editing::tab)
    } else if pressed(Modifiers::NONE, Key::Enter) {
        Box::new(editing::newline)
    } else if let Some(marker) = highlight::comment_marker(ext)
        && pressed(Modifiers::COMMAND, Key::Slash)
    {
        Box::new(move |text, range| editing::toggle_comment(text, range, marker))
    } else {
        return false;
    };
    let range = TextEditState::load(ui.ctx(), id)
        .and_then(|s| s.cursor.char_range())
        .map_or(doc.cursor.clone(), |r| r.as_sorted_char_range().start.0..r.as_sorted_char_range().end.0);
    let range = edit(&mut doc.text, range);
    select(ui, id, range);
    doc.touch();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Appearance;
    use eframe::egui::Context;

    #[test]
    fn results_are_marked_in_the_right_place_when_lines_wrap() {
        let ctx = Context::default();
        theme::install(&ctx, Appearance::Light);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let text = "one two three four five six seven\nshort\nthe end";
            let galley = ui.painter().layout(text.into(), theme::code(10.0), Color32::BLACK, 90.0);
            let starts = line_starts(&galley);
            assert_eq!(starts.len(), 3);
            assert!(starts[1] > 1, "the first line has to wrap for this test");
            for (query, rows) in [("two", 1), ("seven", 1), ("short", 1), ("end", 1), ("one two three four", 2)] {
                let hit = &crate::search::Query { text: query.into(), ..Default::default() }.finder().unwrap().unwrap().find(text)[0];
                let found = places(&galley, &starts, hit);
                assert!(found.len() >= rows, "{query}: {found:?}");
                let start = galley.pos_from_cursor(CCursor { index: hit.chars.start.into(), prefer_next_row: true });
                assert!((found[0].left() - start.left()).abs() < 1.0 && (found[0].top() - start.top()).abs() < 1.0, "{query}");
            }
        });
        output.textures_delta.clear();
    }
}
