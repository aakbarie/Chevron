//! The page that shows a table, and the list of variables beside the results.

use eframe::egui::{
    self, Align, Align2, Color32, EventFilter, Frame, Id, Key, Layout, Modifiers, PointerButton, Rect, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, UiBuilder, Vec2, pos2, vec2,
};

use crate::app::App;
use crate::maps;
use crate::session::Language;
use crate::table::{Head, Sort, Source, Viewer, many};
use crate::theme::{self, Icon, Look, describe};
use crate::view::{Action, context_menu, quiet, row};

const TITLE: f32 = 74.0;
const HEAD: f32 = 44.0;
const ROW: f32 = 26.0;
/// Room beside the text of a cell.
const PAD: f32 = 12.0;
/// The tallest that the scrolled area may be. Beyond this, places on the screen are no longer exact.
const TALLEST: f64 = 4_000_000.0;
const WIDEST: f32 = 340.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let free = app.dialog.is_none() && app.palette.is_none() && app.picker.is_none();
    let running = app.sessions.iter().find(|s| s.busy()).map(|s| s.language);
    let area = ui.available_rect_before_wrap();
    let Some(viewer) = app.table() else { return };
    let map = match &viewer.source {
        Source::Variable { language: Language::R, name } => Some(maps::Source::Variable(name.clone())),
        _ => None,
    };
    let map = map.filter(|m| app.is_known(m));
    let Some(viewer) = app.table() else { return };
    let waits = matches!(viewer.source, Source::Variable { language, .. } if running == Some(language));
    let side: f32 = if area.width() < 760.0 { 16.0 } else { 26.0 };
    let (head, body) = area.split_top_bottom_at_y((area.top() + TITLE).min(area.bottom()));
    top(viewer, ui, look, head.shrink2(vec2(side.min(area.width() / 2.0), 0.0)), waits, map, &mut actions);
    match (&viewer.head, &viewer.trouble) {
        (Some(_), _) => grid(viewer, ui, look, body, free),
        (None, trouble) => {
            let text = match trouble {
                Some(why) => why.clone(),
                None if waits => "This table appears as soon as the code is done.".into(),
                None => "Reading…".into(),
            };
            let since = ctx.animate_bool_with_time(Id::unique(("table is late", viewer.id)), true, 0.4);
            // Quick answers need no announcement.
            if trouble.is_some() || since >= 1.0 {
                ui.painter().text(body.center() - vec2(0.0, 20.0), Align2::CENTER_CENTER, text, theme::body(14.0), look.soft);
            }
        }
    }
    if free && ctx.input(|i| i.key_pressed(Key::Escape)) {
        let viewer = app.table();
        match viewer.filter(|v| !v.order.holding.is_empty()) {
            Some(viewer) => viewer.order.holding.clear(),
            None => app.back(),
        }
    }
    for action in actions {
        action(app, &ctx);
    }
}

fn top(viewer: &mut Viewer, ui: &mut Ui, look: &Look, rect: Rect, waits: bool, map: Option<maps::Source>, actions: &mut Vec<Action>) {
    let mut right = row(ui, rect.with_min_y(rect.top() + 14.0).with_max_y(rect.bottom() - 16.0), Layout::right_to_left(Align::Center));
    let (field, _) = right.allocate_exact_size(vec2((rect.width() * 0.4).clamp(90.0, 230.0), 32.0), Sense::hover());
    right.painter().rect_filled(field, 9.0, look.side);
    theme::draw_icon(right.painter(), field.left_center() + vec2(16.0, 0.0), Icon::Search, look.soft);
    let id = filter_id(viewer);
    let place = Rect::from_min_max(field.min + vec2(30.0, 0.0), field.max - vec2(8.0, 0.0));
    let hint = RichText::new("Rows that contain…").font(theme::body(13.0)).color(look.soft);
    let input = TextEdit::singleline(&mut viewer.order.holding).id(id).font(theme::body(13.0)).hint_text(hint).frame(Frame::NONE);
    let input = row(&mut right, place, Layout::left_to_right(Align::Center)).add(input.desired_width(f32::INFINITY).align(Align2::LEFT_CENTER));
    if input.changed() {
        viewer.offset.y = 0.0;
        viewer.picked = None;
    }
    if std::mem::take(&mut viewer.focus) {
        into_filter(ui.ctx(), viewer);
    }
    if let Source::File { path, .. } = &viewer.source {
        right.add_space(6.0);
        if quiet(&mut right, look, "Open as Text").clicked() {
            let path = path.clone();
            actions.push(Box::new(move |app, ctx| app.open_as_text(ctx, path)));
        }
    }
    if let Some(map) = map {
        right.add_space(6.0);
        if quiet(&mut right, look, "Map").on_hover_text("Show where the rows are").clicked() {
            actions.push(Box::new(move |app, ctx| app.open_map(ctx, map)));
        }
    }
    let width = right.min_rect().left() - rect.left() - 14.0;
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 26.0), viewer.title(), theme::title(25.0), look.text, width);
    let text = match &viewer.head {
        Some(head) => {
            let count = |n: usize, what: &str| format!("{} {what}{}", many(n), if n == 1 { "" } else { "s" });
            let rows = if head.rows == head.all { count(head.all, "row") } else { format!("{} of {}", many(head.rows), count(head.all, "row")) };
            let columns = count(head.columns, "column");
            let columns = if head.columns > head.names.len() { format!("the first {} of {columns}", head.names.len()) } else { columns };
            let late = if waits && viewer.is_behind() { "  ·  Waits for the code that is running" } else { "" };
            format!("{rows}  ·  {columns}{late}")
        }
        None => String::new(),
    };
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 52.0), &text, theme::body(12.5), look.soft, width);
}

fn filter_id(viewer: &Viewer) -> Id {
    Id::unique(("rows with", viewer.id))
}

/// Go on typing behind what is there already.
fn into_filter(ctx: &egui::Context, viewer: &Viewer) {
    let id = filter_id(viewer);
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor::new(viewer.order.holding.chars().count());
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
    state.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

/// What stands in a cell, on one line.
fn words(text: &str) -> String {
    text.replace(['\r', '\n', '\t'], " ")
}

/// Wide enough for the name and the first rows, but no wider than needed to read on.
fn measure(viewer: &Viewer, ui: &Ui, look: &Look, head: &Head) -> Vec<f32> {
    let p = ui.painter();
    let rows: Vec<_> = (0..60).filter_map(|i| viewer.row(viewer.visible.start / 100 * 100 + i)).collect();
    head.names.iter().enumerate().map(|(j, name)| {
        let title = theme::set(p, name, theme::strong(12.5), look.text, WIDEST).size().x + 16.0;
        let kind = theme::set(p, &head.kinds.get(j).map_or("", |k| &k.0), theme::body(11.0), look.soft, WIDEST).size().x;
        let longest = rows.iter().filter_map(|r| r.get(j)?.as_ref()).max_by_key(|t| t.chars().count());
        let cell = longest.map_or(0.0, |t| theme::set(p, &words(t), theme::code(12.5), look.text, WIDEST).size().x);
        (title.max(kind).max(cell) + PAD * 2.0).clamp(56.0, WIDEST).round()
    }).collect()
}

fn grid(viewer: &mut Viewer, ui: &mut Ui, look: &Look, area: Rect, free: bool) {
    let Some(head) = viewer.head.clone() else { return };
    let ctx = ui.ctx().clone();
    if viewer.widths.len() != head.names.len() {
        viewer.widths = measure(viewer, ui, look, &head);
    }
    let figures = many(head.rows.max(1));
    let gutter = theme::set(ui.painter(), &figures, theme::body(11.5), look.soft, f32::INFINITY).size().x + 30.0;
    let body = Rect::from_min_max(pos2(area.left() + gutter, area.top() + HEAD), area.max);
    if body.width() < 40.0 || body.height() < ROW {
        return;
    }
    let mut lefts = vec![0.0];
    lefts.extend(viewer.widths.iter().scan(0.0, |x, w| {
        *x += w;
        Some(*x)
    }));
    let whole = lefts[lefts.len() - 1];

    // The keyboard belongs to the table as a whole.
    let id = Id::unique(("table", viewer.id));
    let list = ui.interact(body, id, Sense::focusable_noninteractive());
    list.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Table {}", viewer.title())));
    if list.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
    }
    if free && ui.memory(|m| m.focused().is_none()) {
        list.request_focus();
    }
    let page = ((body.height() / ROW) as usize).saturating_sub(2).max(1);
    if free && list.has_focus() && head.rows > 0 && !head.names.is_empty() {
        keyboard(viewer, ui, &head, page);
    }

    // With very many rows, scrolling a little goes a long way.
    let full = head.rows as f64 * ROW as f64 + 14.0;
    let tall = full.min(TALLEST);
    let stretch = if full > tall { (full - body.height() as f64) / (tall - body.height() as f64) } else { 1.0 };
    let mut scroll = ScrollArea::both().id_salt(("rows", viewer.id)).auto_shrink(false).scroll_offset(viewer.offset);
    if std::mem::take(&mut viewer.follow) && let Some((at, column)) = viewer.picked {
        let top = viewer.offset.y as f64 * stretch;
        let wanted = top.min(at as f64 * ROW as f64).max((at + 1) as f64 * ROW as f64 - body.height() as f64 + 14.0).max(0.0);
        let (left, right) = (lefts[column], lefts[column + 1]);
        let x = viewer.offset.x.max(right - body.width() + 14.0).min(left).max(0.0);
        scroll = scroll.scroll_offset(vec2(x, (wanted / stretch) as f32));
    }
    let mut inside = ui.new_child(UiBuilder::new().max_rect(body));
    let mut visible = 0..0;
    let output = scroll.show_viewport(&mut inside, |ui, view| {
        ui.set_min_size(vec2(whole + 40.0, tall as f32));
        let top = view.top().max(0.0) as f64 * stretch;
        let first = (top / ROW as f64) as usize;
        let last = (((top + body.height() as f64) / ROW as f64).ceil() as usize).min(head.rows);
        visible = first.min(last)..last;
        let p = ui.painter().clone();
        let columns = lefts.partition_point(|x| *x <= view.left()).saturating_sub(1)..lefts.partition_point(|x| *x < view.right()).min(head.names.len());
        for at in visible.clone() {
            let y = body.top() + (at as f64 * ROW as f64 - top) as f32;
            let line = Rect::from_min_size(pos2(body.left(), y), vec2(body.width(), ROW));
            let cells = viewer.row(at);
            let response = ui.interact(line, id.with(("row", at)), Sense::hover());
            response.widget_info(|| {
                let text = cells.map_or(String::new(), |c| c.iter().take(20).map(|c| c.as_deref().unwrap_or("missing")).collect::<Vec<_>>().join(", "));
                egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Row {}: {text}", at + 1))
            });
            let chosen = viewer.picked.is_some_and(|(r, _)| r == at);
            if chosen {
                p.rect_filled(line, 0.0, look.hover);
            }
            p.hline(line.x_range(), line.bottom() - 0.5, Stroke::new(1.0, look.line.gamma_multiply(0.45)));
            let Some(cells) = cells else { continue };
            for j in columns.clone() {
                let place = Rect::from_min_size(pos2(body.left() + lefts[j] - view.left(), y), vec2(viewer.widths[j], ROW));
                if chosen && viewer.picked.is_some_and(|(_, c)| c == j) {
                    p.rect_filled(place.shrink2(vec2(2.0, 1.5)), 6.0, look.selection);
                }
                let (text, colour) = match cells.get(j) {
                    Some(Some(text)) => (words(text), look.text),
                    // What is missing often matters most.
                    _ => ("NA".into(), look.soft),
                };
                let set = theme::set(&p, &text, theme::code(12.5), colour, place.width() - PAD * 2.0);
                let number = head.kinds.get(j).is_some_and(|k| k.1);
                let x = if number { place.right() - PAD - set.size().x } else { place.left() + PAD };
                p.galley(pos2(x, y + (ROW - set.size().y) / 2.0), set, colour);
            }
        }
    });
    viewer.offset = output.state.unclamped_offset();
    if viewer.visible != visible {
        viewer.visible = visible.clone();
        // The rows that just came into view may have to be fetched.
        ctx.request_repaint();
    }

    pointer(viewer, ui, &head, output.inner_rect, &lefts, full, stretch, id);
    beside_and_above(viewer, ui, look, &head, area, body, &lefts, stretch, visible);
    if head.rows == 0 {
        let text = if viewer.order.holding.is_empty() { "There are no rows." } else { "No row contains this." };
        ui.painter().text(pos2(body.center().x - gutter / 2.0, body.top() + 60.0), Align2::CENTER_CENTER, text, theme::body(13.5), look.soft);
    }
}

#[allow(clippy::too_many_arguments)]
fn pointer(viewer: &mut Viewer, ui: &mut Ui, head: &Head, inner: Rect, lefts: &[f32], full: f64, stretch: f64, id: Id) {
    let cells = ui.interact(inner, id.with("cells"), Sense::click());
    let at = |p: egui::Pos2| {
        let y = viewer.offset.y as f64 * stretch + (p.y - inner.top()) as f64;
        let x = viewer.offset.x + p.x - inner.left();
        let column = lefts.partition_point(|l| *l <= x).checked_sub(1).filter(|j| *j < head.names.len())?;
        (y < full - 14.0).then_some(((y / ROW as f64) as usize, column))
    };
    let spot = cells.hover_pos().and_then(at);
    if cells.clicked() || cells.clicked_by(PointerButton::Secondary) {
        viewer.picked = spot;
        ui.memory_mut(|m| m.request_focus(id));
    }
    // What does not fit can be read in full.
    if let Some((r, c)) = spot
        && let Some(Some(text)) = viewer.row(r).and_then(|cells| cells.get(c))
        && (text.contains('\n') || theme::set(ui.painter(), text, theme::code(12.5), Color32::BLACK, f32::INFINITY).size().x > viewer.widths[c] - PAD * 2.0 + 0.5)
    {
        cells.clone().on_hover_text_at_pointer(RichText::new(text).font(theme::code(12.5)));
    }
    let Some((r, c)) = viewer.picked else { return };
    context_menu(&cells, |ui| {
        let Some(cells) = viewer.row(r) else { return };
        let text = |cell: &Option<String>| cell.clone().unwrap_or_default();
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(cells.get(c).map(text).unwrap_or_default());
        }
        if ui.button("Copy Row").clicked() {
            ui.ctx().copy_text(cells.iter().map(|c| words(&text(c))).collect::<Vec<_>>().join("\t"));
        }
        if ui.button("Copy Column Name").clicked() {
            ui.ctx().copy_text(head.names[c].clone());
        }
    });
}

fn keyboard(viewer: &mut Viewer, ui: &Ui, head: &Head, page: usize) {
    let (rows, columns) = (head.rows, head.names.len());
    let (mut copy, mut typed) = (false, false);
    let before = viewer.picked;
    ui.input_mut(|i| {
        let (r, c) = viewer.picked.unwrap_or((viewer.visible.start, 0));
        let fresh = viewer.picked.is_none();
        let mut go = |modifiers, key, to: (usize, usize)| {
            if i.consume_key(modifiers, key) {
                // The first key only shows where one is.
                viewer.picked = Some(if fresh && modifiers == Modifiers::NONE && !matches!(key, Key::PageDown | Key::PageUp) { (r, c) } else { to });
            }
        };
        go(Modifiers::COMMAND, Key::Home, (0, 0));
        go(Modifiers::COMMAND, Key::End, (rows - 1, columns - 1));
        go(Modifiers::NONE, Key::ArrowDown, ((r + 1).min(rows - 1), c));
        go(Modifiers::NONE, Key::ArrowUp, (r.saturating_sub(1), c));
        go(Modifiers::NONE, Key::PageDown, ((r + page).min(rows - 1), c));
        go(Modifiers::NONE, Key::PageUp, (r.saturating_sub(page), c));
        go(Modifiers::NONE, Key::ArrowRight, (r, (c + 1).min(columns - 1)));
        go(Modifiers::NONE, Key::ArrowLeft, (r, c.saturating_sub(1)));
        go(Modifiers::NONE, Key::Home, (r, 0));
        go(Modifiers::NONE, Key::End, (r, columns - 1));
        copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
        // Anything that is typed looks for rows.
        for event in &i.events {
            if let egui::Event::Text(text) = event && !text.trim().is_empty() {
                viewer.order.holding.push_str(text);
                (viewer.offset.y, viewer.picked, typed) = (0.0, None, true);
            }
        }
    });
    if typed {
        into_filter(ui.ctx(), viewer);
    }
    viewer.follow |= viewer.picked != before && viewer.picked.is_some();
    if copy && let Some((r, c)) = viewer.picked && let Some(Some(text)) = viewer.row(r).and_then(|cells| cells.get(c)) {
        ui.ctx().copy_text(text.clone());
    }
}

/// The numbers of the rows and the names of the columns, which stay where they are.
#[allow(clippy::too_many_arguments)]
fn beside_and_above(viewer: &mut Viewer, ui: &mut Ui, look: &Look, head: &Head, area: Rect, body: Rect, lefts: &[f32], stretch: f64, visible: std::ops::Range<usize>) {
    let p = ui.painter().with_clip_rect(Rect::from_min_max(pos2(area.left(), body.top()), pos2(body.left(), body.bottom())));
    let top = viewer.offset.y as f64 * stretch;
    for at in visible {
        let y = body.top() + (at as f64 * ROW as f64 - top) as f32 + ROW / 2.0;
        let colour = if viewer.picked.is_some_and(|(r, _)| r == at) { look.text } else { look.soft };
        let set = theme::set(&p, &many(at + 1), theme::body(11.5), colour, f32::INFINITY);
        p.galley(pos2(body.left() - 14.0 - set.size().x, y - set.size().y / 2.0), set, colour);
    }

    let band = Rect::from_min_max(pos2(body.left(), area.top()), pos2(area.right(), body.top()));
    let mut above = ui.new_child(UiBuilder::new().max_rect(band));
    above.set_clip_rect(band.intersect(ui.clip_rect()));
    ui.painter().hline(area.x_range(), body.top() - 0.5, Stroke::new(1.0, look.line));
    let mut sorted = None;
    let mut pointed = None;
    for (j, name) in head.names.iter().enumerate() {
        let place = Rect::from_min_size(pos2(band.left() + lefts[j] - viewer.offset.x, band.top()), vec2(viewer.widths[j], HEAD));
        if place.right() < band.left() || place.left() > band.right() {
            continue;
        }
        let id = Id::unique(("column", viewer.id, j));
        let response = above.interact(place.with_max_x(place.right() - 4.0), id, Sense::click());
        let by = viewer.order.by == Some(j);
        describe(&response, by, &format!("Sort by {name}"));
        let p = above.painter();
        if response.hovered() || response.has_focus() {
            p.rect_filled(place.shrink2(vec2(2.0, 3.0)), 8.0, look.hover);
        }
        let (kind, number) = head.kinds.get(j).map_or(("", false), |k| (&k.0, k.1));
        let room = place.width() - PAD * 2.0;
        let title = theme::set(p, name, theme::strong(12.5), look.text, room - if by { 14.0 } else { 0.0 });
        let kind = theme::set(p, kind, theme::body(11.0), look.soft, room);
        let start = |width: f32| if number { place.right() - PAD - width } else { place.left() + PAD };
        let x = start(title.size().x);
        if by {
            let end = if number { x - 9.0 } else { x + title.size().x + 9.0 };
            let (c, rise) = (pos2(end, place.top() + 15.0), if viewer.order.down { 2.0 } else { -2.0 });
            p.line(vec![c + vec2(-3.6, -rise), c + vec2(0.0, rise), c + vec2(3.6, -rise)], Stroke::new(1.5, look.accent));
        }
        p.galley(pos2(x, place.top() + 15.0 - title.size().y / 2.0), title, look.text);
        p.galley(pos2(start(kind.size().x), place.top() + 31.0 - kind.size().y / 2.0), kind, look.soft);

        let edge = above.interact(Rect::from_center_size(place.right_center(), vec2(8.0, HEAD)), id.with("edge"), Sense::click_and_drag());
        if edge.hovered() || edge.dragged() {
            above.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            above.painter().vline(place.right() - 0.5, place.y_range().shrink(10.0), Stroke::new(1.0, look.faint));
        }
        if edge.dragged() {
            viewer.widths[j] = (viewer.widths[j] + edge.drag_delta().x).clamp(40.0, 1200.0);
        }
        if response.clicked() {
            sorted = Some(j);
        }
        if response.hovered() {
            pointed = Some(j);
            let text = viewer.about.get(&j).filter(|t| !t.is_empty());
            response.on_hover_ui(|ui| {
                ui.label(RichText::new(name).font(theme::strong(13.0)));
                for line in text.iter().flat_map(|t| t.lines()) {
                    ui.horizontal(|ui| {
                        // “Mean: 5” is easier to read with the names in a quieter tone.
                        let (what, value) = line.rsplit_once(": ").unwrap_or(("", line));
                        ui.label(RichText::new(what).font(theme::body(12.5)).color(look.soft));
                        ui.label(RichText::new(value).font(theme::body(12.5)));
                    });
                }
            });
        }
    }
    viewer.wonder = pointed;
    if let Some(column) = sorted {
        viewer.sort(column);
    }
}

// ---- The variables of a session

/// The list beside the results, tables first.
pub fn variables(app: &App, ui: &mut Ui, look: &Look, language: Language, actions: &mut Vec<Action>) {
    let Some(session) = app.sessions.iter().find(|s| s.language == language) else { return };
    let area = ui.available_rect_before_wrap();
    if session.variables.is_empty() {
        let text = if session.busy() { "" } else { "No variables yet" };
        ui.painter().text(area.center() - vec2(0.0, 6.0), Align2::CENTER_CENTER, text, theme::body(12.5), look.soft);
        // The panel keeps its width.
        ui.expand_to_include_rect(area);
        return;
    }
    const HEIGHT: f32 = 25.0;
    let group = |s: Sort| match s {
        Sort::Table => "Tables",
        Sort::Values | Sort::Value => "Values",
        Sort::Function => "Functions",
    };
    let mut lines = Vec::new();
    for (i, v) in session.variables.iter().enumerate() {
        if i == 0 || group(session.variables[i - 1].sort) != group(v.sort) {
            lines.push(Err(group(v.sort)));
        }
        lines.push(Ok(v));
    }
    let shown = app.tables.iter().find(|t| Some(t.id) == app.table);
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    ScrollArea::vertical().id_salt(("variables", language)).auto_shrink(false).show_rows(ui, HEIGHT, lines.len(), |ui, range| {
        for line in &lines[range] {
            let opens = line.is_ok_and(|v| v.opens());
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), if opens { Sense::click() } else { Sense::hover() });
            let p = ui.painter();
            let v = match line {
                Err(title) => {
                    theme::write(p, pos2(rect.left() + 14.0, rect.center().y + 3.0), title, theme::strong(11.0), look.soft, rect.width());
                    continue;
                }
                Ok(v) => v,
            };
            let selected = shown.is_some_and(|t| matches!(&t.source, Source::Variable { language: l, name } if *l == language && *name == v.name));
            describe(&response, selected, &format!("Variable {}", v.name));
            let shape = rect.shrink2(vec2(6.0, 0.5));
            if selected || opens && (response.hovered() || response.has_focus()) {
                p.rect_filled(shape, 7.0, if selected { look.fill } else { look.hover });
            }
            let y = rect.center().y;
            let size = match v.sort {
                Sort::Function => theme::set(p, "", theme::body(11.5), look.soft, 0.0),
                Sort::Value if !v.preview.is_empty() => theme::set(p, &v.preview, theme::code(11.5), look.soft, rect.width() * 0.5),
                _ => theme::set(p, if v.size.is_empty() { &v.kind } else { &v.size }, theme::body(11.5), look.soft, rect.width() * 0.5),
            };
            let end = shape.right() - 8.0 - size.size().x;
            p.galley(pos2(end, y - size.size().y / 2.0), size, look.soft);
            theme::write(p, pos2(rect.left() + 14.0, y), &v.name, theme::code(12.5), look.text, end - rect.left() - 24.0);
            if response.clicked() {
                let name = v.name.clone();
                actions.push(Box::new(move |app, _| app.open_variable(language, &name)));
            }
            let mut about = vec![v.kind.clone(), v.size.clone()];
            about.retain(|t| !t.is_empty());
            let mut text = about.join(", ");
            if !v.preview.is_empty() {
                text += &format!("\n{}", v.preview);
            }
            if opens {
                text += "\nClick to look inside";
            }
            response.on_hover_text(text);
        }
    });
}
