//! The user guide and the README as people read them, with a place for every picture that is still missing.

use eframe::egui::{
    Align, CornerRadius, Frame, Image, Key, Label, Layout, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextFormat, Ui, UiBuilder,
    Role, WidgetInfo, pos2, text::LayoutJob, vec2,
};

use crate::app::{App, Pick};
use crate::board_view::segments;
use crate::deploy_view::{Reaction, body, buttons, heading};
use crate::guide::{self, Picturing, Which};
use crate::machine::Machine;
use crate::markdown::{self, Block, Mark, Placed, Span};
use crate::rooms_view;
use crate::theme::{self, Kind, Look, button};
use crate::view::{Action, quiet, row};

/// Lines longer than this are hard to follow.
const WIDTH: f32 = 680.0;
/// How far each list stands in from the one around it.
const STEP: f32 = 30.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let area = ui.available_rect_before_wrap();
    let width = (area.width() - 48.0).clamp(0.0, WIDTH);
    let left = area.left() + (area.width() - width) / 2.0;
    let mut whole = ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
    whole.spacing_mut().item_spacing.y = 0.0;
    let ui = &mut whole;
    top(app, ui, look, left, width, &mut actions);
    if app.guide.loaded {
        ScrollArea::vertical().id_salt((rooms_view::own(app, "guide"), app.guide.which as usize)).auto_shrink(false).show(ui, |ui| {
            let column = Rect::from_min_size(pos2(left, ui.cursor().top()), vec2(width, ui.available_height()));
            ui.scope_builder(UiBuilder::new().max_rect(column).layout(Layout::top_down(Align::Min)), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(width);
                match app.guide.page() {
                    Some(blocks) => {
                        news(app, ui, look, &mut actions);
                        draw(app, ui, look, blocks, &mut actions);
                        if app.guide.goal.is_some() {
                            actions.push(Box::new(|app, _| app.guide.goal = None));
                        }
                    }
                    None => nothing(ui, look, app.guide.which, &mut actions),
                }
                ui.add_space(60.0);
            });
        });
    }
    for action in actions {
        action(app, &ctx);
    }
    if app.guide.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

fn top(app: &App, ui: &mut Ui, look: &Look, left: f32, width: f32, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 68.0), Sense::hover());
    let line = Rect::from_min_size(pos2(left, rect.top() + 18.0), vec2(width, 32.0));
    let place = Rect::from_min_size(line.min, vec2((width - 46.0).clamp(0.0, 210.0), 32.0));
    let names = [("User Guide", "User Guide, for people who use it".to_owned()), ("README", "README, for people who work on it".to_owned())];
    if let Some(i) = segments(ui, look, place, &names, app.guide.which as usize) {
        actions.push(Box::new(move |app, _| app.guide.which = if i == 0 { Which::Guide } else { Which::Readme }));
    }
    if app.guide.page().is_none() {
        return;
    }
    let mut right = row(ui, line.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
    let file = app.guide.which.file();
    if quiet(&mut right, look, "Edit").on_hover_text(file).clicked() {
        actions.push(Box::new(move |app, ctx| {
            let Some(root) = app.local_root() else { return };
            app.open_at(ctx, Machine::Local.join(&root, file), None);
        }));
    }
    if width > 420.0 && quiet(&mut right, look, "Save as Web Page…").on_hover_text("One file with all pictures, for people who don't have the project").clicked() {
        actions.push(Box::new(|app, _| app.pick = Some(Pick::WebPage)));
    }
}

/// Nothing is there yet. The first step is small.
fn nothing(ui: &mut Ui, look: &Look, which: Which, actions: &mut Vec<Action>) {
    ui.add_space(30.0);
    let title = if which == Which::Guide { "This project has no user guide yet" } else { "This project has no README yet" };
    ui.add(Label::new(RichText::new(title).font(theme::title(30.0))).wrap());
    ui.add_space(10.0);
    let text = "Chevron adds a guide with the headings that every guide needs, a README, and AGENTS.md, which tells every agent to keep both up to date and how to write them. Files that you have already stay as they are.";
    ui.add(Label::new(RichText::new(text).font(theme::prose(18.0)).line_height(Some(27.0)).color(look.soft)).wrap());
    ui.add_space(20.0);
    if button(ui, "Start the Guide", Kind::Main).clicked() {
        actions.push(Box::new(|app, ctx| app.start_guide(ctx)));
    }
}

/// What is wrong, in a sentence, and who can do something about it.
fn news(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let report = &app.guide.report;
    let on_guide = app.guide.which == Which::Guide;
    let text = match (on_guide, report.unwritten) {
        (true, true) => Some("Nobody has written this guide yet.".to_owned()),
        (true, false) => report.sentence(),
        // What the guide needs is said where the guide is.
        (false, _) => Some(report.remarks.iter().filter(|r| r.contains(guide::README)).take(2).cloned().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()),
    };
    let Some(text) = text else { return };
    said(ui, look, &[Span { text, ..Default::default() }], theme::body(13.0), look.soft, 20.0, ui.available_width(), actions);
    let only_pictures = on_guide && report.newer.is_empty() && report.remarks.is_empty() && !report.unwritten;
    if !only_pictures {
        ui.add_space(8.0);
        ask(app, ui, look, report, on_guide, actions);
    }
    ui.add_space(14.0);
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, look.line));
    ui.add_space(22.0);
}

/// An agent can bring the texts up to date, or the user says that nothing has to change.
fn ask(app: &App, ui: &mut Ui, look: &Look, report: &guide::Report, on_guide: bool, actions: &mut Vec<Action>) {
    let width = ui.available_width();
    // Without a frame, words start where the text above them does.
    let shift = vec2(if report.unwritten { 0.0 } else { -7.0 }, 0.0);
    let (line, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    let mut place = row(ui, line.translate(shift), Layout::left_to_right(Align::Center));
    let label = match app.agent_at_hand() {
        Some(name) => format!("Ask {name} to {}", if report.unwritten { "Write It" } else { "Update It" }),
        None => "Copy a Request for Your Agent".into(),
    };
    let asked = if report.unwritten { button(&mut place, &label, Kind::Plain) } else { quiet(&mut place, look, &label) };
    if asked.on_hover_text("Puts the request into the agents' column. You send it.").clicked() {
        let words = guide::update_it(report);
        actions.push(Box::new(move |app, ctx| app.say_to_agent(ctx, words)));
    }
    if !on_guide || report.newer.is_empty() || report.unwritten {
        return;
    }
    if width < 340.0 {
        let (line, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
        place = row(ui, line.translate(shift), Layout::left_to_right(Align::Center));
    }
    if quiet(&mut place, look, "It Is Still Right").on_hover_text("You have compared them, and nothing in the guide has to change").clicked() {
        actions.push(Box::new(|app, ctx| app.guide_is_right(ctx)));
    }
}

fn draw(app: &App, ui: &mut Ui, look: &Look, blocks: &[Placed], actions: &mut Vec<Action>) {
    let file = app.guide.which.file();
    let mut first = true;
    for (i, placed) in blocks.iter().enumerate() {
        let left = placed.depth as f32 * STEP + if placed.quoted { 18.0 } else { 0.0 };
        let width = (ui.available_width() - left).max(20.0);
        let start = ui.cursor().top();
        let before = match &placed.block {
            _ if first => 0.0,
            Block::Heading(1 | 2, _) => 30.0,
            Block::Heading(..) => 18.0,
            _ => 0.0,
        };
        first = false;
        ui.add_space(before);
        let at = ui.cursor().top();
        let place = Rect::from_min_size(pos2(ui.cursor().left() + left, at), vec2(width, 0.0));
        ui.scope_builder(UiBuilder::new().id_salt(("block", i)).max_rect(place).layout(Layout::top_down(Align::Min)), |ui| {
            ui.set_width(width);
            match &placed.block {
                Block::Heading(level, spans) => {
                    let (font, height) = match level {
                        1 => (theme::title(36.0), 42.0),
                        2 => (theme::title(25.0), 32.0),
                        _ => (theme::strong(16.0), 23.0),
                    };
                    // A heading without anything below it is a question that nobody has answered.
                    let below = blocks.get(i + 1).map(|b| &b.block);
                    let empty = *level > 1 && match below { None => true, Some(Block::Heading(next, _)) => next <= level, _ => false };
                    let response = said(ui, look, spans, font, if empty { look.faint } else { look.text }, height, width, actions);
                    if app.guide.goal.as_ref().is_some_and(|goal| *goal == markdown::anchor(&markdown::plain(spans))) {
                        ui.scroll_to_rect(response.rect.expand2(vec2(0.0, 12.0)), Some(Align::Min));
                    }
                    ui.add_space(if *level < 3 { 10.0 } else { 6.0 });
                }
                Block::Text(spans) => {
                    let response = said(ui, look, spans, theme::prose(18.5), if placed.quoted { look.soft } else { look.text }, 27.0, width, actions);
                    let next = blocks.get(i + 1);
                    let close = placed.depth > 0 && next.is_some_and(|n| n.depth > 0 && n.mark.is_some());
                    ui.add_space(if close { 6.0 } else { 12.0 });
                    if placed.quoted {
                        ui.painter().vline(response.rect.left() - 16.0, response.rect.y_range(), Stroke::new(2.0, look.line));
                    }
                }
                Block::Code(code) => {
                    Frame::NONE.fill(look.side).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(Label::new(RichText::new(code).font(theme::code(12.5)).line_height(Some(20.0))).wrap());
                    });
                    ui.add_space(14.0);
                }
                Block::Picture { file: name, about } => {
                    picture(app, ui, look, file, name, about, width, actions);
                    ui.add_space(16.0);
                }
                Block::Table(rows) => {
                    table(ui, look, rows, width, actions);
                    ui.add_space(16.0);
                }
                Block::Rule => {
                    ui.add_space(12.0);
                    ui.painter().hline(place.x_range(), ui.cursor().top(), Stroke::new(1.0, look.line));
                    ui.add_space(24.0);
                }
            }
        });
        if ui.is_rect_visible(Rect::from_min_max(pos2(place.left(), start), pos2(place.right(), ui.cursor().top()))) {
            match placed.mark {
                Some(Mark::Number(n)) => {
                    let galley = theme::set(ui.painter(), &n.to_string(), theme::strong(14.0), look.soft, f32::INFINITY);
                    ui.painter().galley(pos2(place.left() - 13.0 - galley.size().x, at + 13.5 - galley.size().y / 2.0), galley, look.soft);
                }
                Some(Mark::Dot) => _ = ui.painter().circle_filled(pos2(place.left() - 15.0, at + 14.5), 2.0, look.soft),
                None => {}
            }
        }
    }
}

/// Words with everything in them that looks different. Links can be clicked.
#[allow(clippy::too_many_arguments)]
fn said(ui: &mut Ui, look: &Look, spans: &[Span], font: eframe::egui::FontId, colour: eframe::egui::Color32, height: f32, width: f32, actions: &mut Vec<Action>) -> Response {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    for span in spans {
        let prose = font.family == theme::prose(1.0).family;
        let mut format = TextFormat { font_id: font.clone(), color: colour, line_height: Some(height), italics: span.slanted, extra_letter_spacing: if font.size > 20.0 { theme::tracking(font.size) } else { 0.0 }, ..Default::default() };
        if span.strong {
            format.font_id = if prose { theme::prose_strong(font.size) } else { theme::strong(font.size) };
        }
        if span.code {
            format.font_id = theme::code(font.size * 0.76);
            format.background = look.side;
        }
        if span.link.is_some() {
            format.color = look.accent;
        }
        job.append(&span.text, 0.0, format);
    }
    let galley = ui.painter().layout_job(job);
    let links = spans.iter().any(|s| s.link.is_some());
    let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y), if links { Sense::click() } else { Sense::hover() });
    let words = markdown::plain(spans);
    response.widget_info(|| WidgetInfo::labeled(if links { Role::Link } else { Role::Label }, true, &words));
    if links {
        let point = response.interact_pointer_pos().or(response.hover_pos());
        let link = point.and_then(|p| {
            let local = p - rect.min;
            let index = galley.rows.iter().any(|r| r.rect().contains(local.to_pos2())).then(|| galley.cursor_from_pos(local))?.index;
            let byte = words.char_indices().nth(index.0).map_or(words.len(), |c| c.0);
            spans.iter().zip(markdown::ranges(spans)).find(|(_, r)| r.contains(&byte))?.0.link.clone()
        });
        if let Some(link) = link {
            ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
            if response.clicked() {
                actions.push(Box::new(move |app, ctx| app.follow_guide(ctx, &link)));
            } else {
                response.clone().on_hover_text(link);
            }
        }
    }
    ui.painter().galley(rect.min, galley, colour);
    response
}

/// A picture, or the place where one is missing.
#[allow(clippy::too_many_arguments)]
fn picture(app: &App, ui: &mut Ui, look: &Look, page: &str, link: &str, about: &str, width: f32, actions: &mut Vec<Action>) {
    let Some(file) = markdown::file_of(page, link) else {
        // Nothing is loaded from elsewhere just because a page is on show.
        let span = Span { text: format!("Picture elsewhere: {}", if about.is_empty() { link } else { about }), link: markdown::is_web(link).then(|| link.to_owned()), ..Default::default() };
        said(ui, look, &[span], theme::body(13.0), look.soft, 20.0, width, actions);
        return;
    };
    if let Some(texture) = app.guide.pictures.get(&file) {
        let size = texture.resolution_vec2() / ui.ctx().pixels_per_point();
        let size = size * (width / size.x).min(1.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, about));
        Image::from_texture(texture).corner_radius(10.0).paint_at(ui, rect);
        ui.painter().rect_stroke(rect, 10.0, Stroke::new(1.0, look.line), StrokeKind::Outside);
        if ui.rect_contains_pointer(rect) {
            let foot = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 40.0), rect.max);
            ui.painter().rect_filled(foot, CornerRadius { sw: 10, se: 10, ..Default::default() }, look.card.gamma_multiply(0.94));
            ways(app, ui, look, foot.shrink2(vec2(10.0, 4.0)), &file, about, actions);
        }
        return;
    }
    if app.guide.report.pictures.iter().any(|p| p.file == file && p.there) || !file.to_lowercase().ends_with(".png") {
        let text = format!("{about} ({file} can only be seen outside of Chevron)");
        said(ui, look, &[Span { text, ..Default::default() }], theme::body(13.0), look.soft, 20.0, width, actions);
        return;
    }
    let text = if about.is_empty() { file.clone() } else { about.to_owned() };
    let galley = theme::set_whole(ui.painter(), &text, theme::prose(17.0), look.soft, width - 48.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y + 96.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("Missing picture: {text}")));
    ui.painter().rect_filled(rect, 10.0, look.side);
    ui.painter().galley(pos2(rect.left() + 24.0, rect.top() + 24.0), galley, look.soft);
    ways(app, ui, look, Rect::from_min_max(pos2(rect.left() + 17.0, rect.bottom() - 52.0), rect.max - vec2(12.0, 20.0)), &file, about, actions);
}

/// How a picture gets into the guide.
fn ways(app: &App, ui: &mut Ui, look: &Look, place: Rect, file: &str, about: &str, actions: &mut Vec<Action>) {
    let place = &mut row(ui, place, Layout::left_to_right(Align::Center));
    let given = || (file.to_owned(), about.to_owned());
    if quiet(place, look, "Paste Picture").on_hover_text(format!("Take it with {} first", crate::guide::TAKE_PICTURE)).clicked() {
        let (file, about) = given();
        actions.push(Box::new(move |app, ctx| app.paste_picture(ctx, file, about)));
    }
    if quiet(place, look, "Choose File…").clicked() {
        let (file, about) = given();
        actions.push(Box::new(move |app, _| app.choose_picture(file, about)));
    }
    if let Some(plot) = app.last_plot()
        && quiet(place, look, "Use Last Plot").on_hover_text("The plot that R or Python drew last").clicked()
    {
        let (file, about) = given();
        actions.push(Box::new(move |app, _| app.offer_picture(file, about, plot)));
    }
}

fn table(ui: &mut Ui, look: &Look, rows: &[Vec<Vec<Span>>], width: f32, actions: &mut Vec<Action>) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return;
    }
    let font = theme::body(13.5);
    let natural = |i: usize| rows.iter().filter_map(|r| r.get(i)).map(|c| theme::set(ui.painter(), &markdown::plain(c), font.clone(), look.text, f32::INFINITY).size().x + 26.0).fold(50.0, f32::max);
    let mut widths: Vec<f32> = (0..columns).map(natural).collect();
    let sum: f32 = widths.iter().sum();
    if sum > width {
        // Narrow columns keep what they need, and the others share the rest.
        let fair = width / columns as f32;
        let small: f32 = widths.iter().filter(|w| **w <= fair).sum();
        let large: f32 = widths.iter().filter(|w| **w > fair).sum();
        widths.iter_mut().filter(|w| **w > fair).for_each(|w| *w *= (width - small) / large);
    }
    for (n, cells) in rows.iter().enumerate() {
        let (top, left) = (ui.cursor().top(), ui.cursor().left());
        let mut bottom = top;
        let mut x = left;
        for (i, cell) in cells.iter().enumerate() {
            let place = Rect::from_min_size(pos2(x, top + 8.0), vec2((widths[i] - 16.0).max(20.0), 0.0));
            let mut child = ui.new_child(UiBuilder::new().id_salt(("cell", n, i)).max_rect(place).layout(Layout::top_down(Align::Min)));
            if !cell.is_empty() {
                let (font, colour) = if n == 0 { (theme::strong(12.5), look.soft) } else { (font.clone(), look.text) };
                bottom = bottom.max(said(&mut child, look, cell, font, colour, 20.0, place.width(), actions).rect.bottom());
            }
            x += widths[i];
        }
        let line = Rect::from_min_max(pos2(left, top), pos2(left + width, bottom.max(top + 20.0) + 8.0));
        ui.allocate_rect(line, Sense::hover());
        ui.painter().hline(line.x_range(), line.bottom(), Stroke::new(1.0, look.line));
    }
}

/// A picture goes to everybody who gets the project, so somebody looks at it first.
pub fn sheet(ui: &mut Ui, look: &Look, picture: &mut Picturing) -> Reaction {
    let title = if picture.replaces { "Replace This Picture?" } else { "Add This Picture?" };
    heading(ui, look, title, "Everyone who gets the project can see it. Check that it shows made-up data only: no names, no dates of birth, no record numbers, no real results.");
    ui.add_space(14.0);
    let texture = picture.shown.get_or_insert_with(|| theme::texture(ui.ctx(), "picture for guide", picture.image.clone())).clone();
    body(ui, |ui| {
        let size = texture.resolution_vec2() / ui.ctx().pixels_per_point();
        let tall = (ui.ctx().content_rect().height() - 330.0).clamp(80.0, 380.0);
        let size = size * (ui.available_width() / size.x).min(tall / size.y).min(1.0);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), size.y), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, &picture.about));
        let place = Rect::from_center_size(rect.center(), size);
        Image::from_texture(&texture).corner_radius(8.0).paint_at(ui, place);
        ui.painter().rect_stroke(place, 8.0, Stroke::new(1.0, look.line), StrokeKind::Outside);
        ui.add_space(12.0);
        if !picture.about.is_empty() {
            ui.add(Label::new(RichText::new(&picture.about).font(theme::body(13.0))).wrap());
        }
        ui.add(Label::new(RichText::new(&picture.file).font(theme::code(11.5)).color(look.soft)).wrap());
    });
    let (file, image, replaces) = (picture.file.clone(), picture.image.clone(), picture.replaces);
    let keep: Action = Box::new(move |app, ctx| app.keep_picture(ctx, file, image, replaces));
    buttons(ui, Some((if replaces { "Replace" } else { "Add to Guide" }, true, keep)), "Cancel", vec![])
}
