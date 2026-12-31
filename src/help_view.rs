//! What code help looks like: names and explanations over the page, the list of problems, and the two sheets.

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, Align2, Area, Color32, Context, Frame, Id, Key, Modifiers, Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::app::App;
use crate::editor::{self, Seen, shade};
use crate::help::{self, Piece, Renaming, Standing, Tongue};
use crate::lsp::Weight;
use crate::memory_view::plural;
use crate::theme::{self, Look, describe};
use crate::view::quiet;

/// How many names are on show at once.
const ROWS: usize = 8;
const ROW: f32 = 26.0;
/// The widest an explanation gets.
const CARD: f32 = 500.0;

fn frame(ctx: &Context, look: &Look) -> Frame {
    let shadow = ctx.global_style().visuals.popup_shadow;
    Frame::NONE.fill(look.card).stroke(Stroke::new(1.0, look.line)).corner_radius(12.0).shadow(shadow)
}

/// Keys that mean something else while a list of names is open. This comes before the page gets to see them.
pub fn keys(app: &mut App, ctx: &Context) {
    let Some((id, at, view)) = app.active_doc().map(|d| (d.id, d.cursor.end, editor::id(d))) else { return };
    if !ctx.memory(|m| m.has_focus(view)) || app.dialog.is_some() || app.palette.is_some() {
        return;
    }
    let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    if (app.help.names.is_some() || app.help.card.is_some() || app.help.signature.is_some()) && pressed(Key::Escape) {
        // One at a time, the one on top first.
        if app.help.names.take().is_none() && app.help.card.take().is_none() {
            app.help.signature = None;
        }
        return;
    }
    let text = app.docs.iter().find(|d| d.id == id).map(|d| d.text.as_str()).unwrap_or_default();
    let Some(names) = app.help.names.as_mut().filter(|n| n.doc == id) else { return };
    let last = names.fits.len().saturating_sub(1);
    for (key, step) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1), (Key::PageDown, ROWS as isize), (Key::PageUp, -(ROWS as isize))] {
        if pressed(key) {
            names.selected = names.selected.saturating_add_signed(step).min(last);
        }
    }
    if ctx.input(|i| i.modifiers.is_none() && (i.key_pressed(Key::Enter) || i.key_pressed(Key::Tab))) {
        if names.is_typed(text, at) {
            // The word is complete, so the key means what it always means.
            app.help.names = None;
        } else {
            let selected = names.selected;
            let _ = pressed(Key::Enter) || pressed(Key::Tab);
            app.use_name(selected);
        }
    }
}

/// Everything that lies over the active page.
pub fn over(app: &mut App, ctx: &Context, seen: &Seen) {
    app.page_was(ctx, seen);
    let look = theme::look(ctx);
    let Some((cursor, page)) = app.active_doc().map(|d| d.cursor.end).zip(seen.page) else { return };
    let flipped = names(app, ctx, seen, page, look);
    if let Some((_, signature)) = &app.help.signature
        && let Some(line) = seen.place(cursor).filter(|r| page.contains(r.center()))
    {
        let above = !flipped && line.top() - 44.0 > page.top();
        let (at, pivot) = if above { (line.left_top() - vec2(14.0, 6.0), Align2::LEFT_BOTTOM) } else { (line.left_bottom() + vec2(-14.0, 6.0), Align2::LEFT_TOP) };
        Area::new(Id::unique("signature")).order(Order::Foreground).fixed_pos(at).pivot(pivot).interactable(false).show(ctx, |ui| {
            frame(ctx, look).inner_margin(vec2(12.0, 7.0)).show(ui, |ui| {
                let mut job = LayoutJob::default();
                let current = signature.current.clone().filter(|r| signature.label.get(r.clone()).is_some()).unwrap_or(0..0);
                let soft = TextFormat::simple(theme::code(12.5), look.soft);
                job.append(&signature.label[..current.start], 0.0, soft.clone());
                job.append(&signature.label[current.clone()], 0.0, TextFormat::simple(theme::code_strong(12.5), look.accent));
                job.append(&signature.label[current.end..], 0.0, soft);
                job.wrap = TextWrapping { max_width: 560.0, max_rows: 4, ..Default::default() };
                ui.label(job);
            });
        });
    }
    card(app, ctx, seen, page, look);
}

/// Returns whether the list is above the cursor, because there is no room below.
fn names(app: &mut App, ctx: &Context, seen: &Seen, page: Rect, look: &Look) -> bool {
    let Some(names) = app.help.names.as_ref().filter(|n| Some(n.doc) == app.active) else { return false };
    let Some(line) = seen.place(names.start).filter(|r| page.contains(r.center())) else { return false };
    let shown = names.fits.len().min(ROWS);
    let height = shown as f32 * ROW + 10.0;
    let flipped = line.bottom() + height + 10.0 > ctx.content_rect().bottom() && line.top() - height > page.top();
    let (at, pivot) = if flipped { (line.left_top() - vec2(14.0, 6.0), Align2::LEFT_BOTTOM) } else { (line.left_bottom() + vec2(-14.0, 6.0), Align2::LEFT_TOP) };
    // The selected one stays in view.
    let first = names.selected.saturating_sub(ROWS - 1).min(names.fits.len() - shown);
    let typed = app.docs.iter().find(|d| d.id == names.doc).map_or(0, |d| d.cursor.end.saturating_sub(names.start));
    let mut chosen = None;
    let response = Area::new(Id::unique("names")).order(Order::Foreground).fixed_pos(at).pivot(pivot).show(ctx, |ui| {
        frame(ctx, look).inner_margin(5.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, which) in names.fits.iter().enumerate().skip(first).take(shown) {
                let name = &names.all[*which];
                let (rect, response) = ui.allocate_exact_size(vec2(330.0, ROW), Sense::click());
                describe(&response, i == names.selected, &name.label);
                if i == names.selected || response.hovered() {
                    ui.painter().rect_filled(rect, 7.0, if i == names.selected { look.fill } else { look.hover });
                }
                let kind = theme::set(ui.painter(), name.kind, theme::body(12.0), look.soft, 90.0);
                let right = rect.right() - 9.0 - kind.size().x;
                ui.painter().galley(pos2(right, rect.center().y - kind.size().y / 2.0), kind, look.soft);
                // What was typed already is heavier, if the name starts with it.
                let mut job = LayoutJob::default();
                let begins = name.label.char_indices().nth(typed).map_or(name.label.len(), |c| c.0);
                let same = names.selected == i || name.label.is_char_boundary(begins);
                let split = if same { begins } else { 0 };
                job.append(&name.label[..split], 0.0, TextFormat::simple(theme::code_strong(12.5), look.text));
                job.append(&name.label[split..], 0.0, TextFormat::simple(theme::code(12.5), look.text));
                job.wrap = TextWrapping::truncate_at_width((right - rect.left() - 20.0).max(0.0));
                let label = ui.painter().layout_job(job);
                ui.painter().galley(pos2(rect.left() + 9.0, rect.center().y - label.size().y / 2.0), label, look.text);
                if response.clicked() {
                    chosen = Some(i);
                }
            }
        });
    });
    if let Some(i) = chosen {
        app.use_name(i);
    } else if ctx.input(|i| i.pointer.any_pressed()) && !response.response.contains_pointer() {
        app.help.names = None;
    }
    flipped
}

fn card(app: &mut App, ctx: &Context, seen: &Seen, page: Rect, look: &Look) {
    let Some(card) = app.help.card.as_ref().filter(|c| Some(c.doc) == app.active) else { return };
    // The answer may still be on its way.
    let empty = card.problems.is_empty() && card.about.is_empty();
    let Some(line) = seen.place(card.chars.start).filter(|r| page.expand(4.0).contains(r.center())) else { return app.leave_card() };
    let end = seen.place(card.chars.end).filter(|e| (e.top() - line.top()).abs() < 1.0).map_or(page.right(), |r| r.right());
    let word = Rect::from_min_max(line.min, pos2(end.max(line.right()), line.bottom()));
    let mut over = seen.over.is_some_and(|at| card.chars.contains(&at));
    if !empty {
        let (below, above) = (ctx.content_rect().bottom() - 40.0 - line.bottom(), line.top() - page.top());
        let flipped = below < 160.0 && above > below;
        let room = (if flipped { above } else { below } - 30.0).clamp(60.0, 340.0);
        let (at, pivot) = if flipped { (line.left_top() - vec2(12.0, 6.0), Align2::LEFT_BOTTOM) } else { (line.left_bottom() + vec2(-12.0, 6.0), Align2::LEFT_TOP) };
        // With more to say it is another card, because an area only grows slowly.
        let area = Area::new(Id::unique(("explanation", card.chars.start, card.problems.len(), card.about.len()))).order(Order::Foreground).fixed_pos(at).pivot(pivot).constrain(true);
        let response = area.show(ctx, |ui| {
            frame(ctx, look).inner_margin(14.0).show(ui, |ui| {
                ui.set_max_width(CARD.min(ctx.content_rect().width() - 80.0).max(0.0));
                ScrollArea::vertical().max_height(room).show(ui, |ui| about(ui, look, &card.problems, &card.about));
            });
        });
        let place = response.response.rect;
        // From the name to its explanation there is a small gap.
        over |= ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| place.expand(8.0).contains(p) || word.expand(6.0).contains(p));
    }
    let clicked = ctx.input(|i| i.pointer.any_pressed()) && !over;
    if clicked || !card.held && !over {
        app.leave_card();
    }
}

fn about(ui: &mut Ui, look: &Look, problems: &[(Weight, String)], about: &[Piece]) {
    ui.spacing_mut().item_spacing.y = 7.0;
    for (weight, text) in problems {
        ui.horizontal_top(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 18.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.5, shade(*weight, look));
            ui.label(RichText::new(text).font(theme::body(13.0)).color(look.text));
        });
    }
    if !problems.is_empty() && !about.is_empty() {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width().min(CARD), 1.0), Sense::hover());
        ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, look.line));
    }
    for (i, piece) in about.iter().enumerate() {
        match piece {
            Piece::Title(text) => {
                if i > 0 {
                    ui.add_space(4.0);
                }
                ui.label(RichText::new(text).font(theme::strong(13.0)).color(look.text));
            }
            Piece::Words(text) => _ = ui.label(RichText::new(text).font(theme::body(13.0)).color(look.soft)),
            // What a function looks like stands for itself, and examples get a quiet background.
            Piece::Code(text) if i == 0 => _ = ui.label(RichText::new(text).font(theme::code(12.5)).color(look.text)),
            Piece::Code(text) => {
                Frame::NONE.fill(look.side).corner_radius(8.0).inner_margin(vec2(10.0, 7.0)).show(ui, |ui| ui.label(RichText::new(text).font(theme::code(12.0)).color(look.text)));
            }
        }
    }
}

// ---- Below the page

/// Says how many problems there are, or that there could be help.
pub fn status(app: &mut App, ui: &mut Ui, look: &Look) {
    let ctx = ui.ctx().clone();
    let count = app.problems_on(app.active);
    match app.standing() {
        Standing::Offer(_) => {
            if quiet(ui, look, "Set Up Code Help…").on_hover_text("Names while you type, mistakes, explanations and more").clicked() {
                app.offer_help(&ctx);
            }
        }
        Standing::Broken(language, why) => {
            let hint = format!("The helper for {} ended: {why}\nClick to start it again.", language.name());
            if quiet(ui, look, "Code Help Has Stopped").on_hover_text(hint).clicked() {
                app.offer_help(&ctx);
            }
        }
        Standing::Lost(why) => {
            let hint = format!("The helper says: {why}\nThe page App shows what is wrong with the project. Click to try again.");
            if quiet(ui, look, "Code Help Can't Read This Project").on_hover_text(hint).clicked() {
                app.offer_help(&ctx);
            }
        }
        Standing::Reading => _ = ui.label(RichText::new("Reading the project…").font(theme::body(12.0)).color(look.soft)),
        Standing::Quiet | Standing::Ready => {}
    }
    if count == 0 && !app.help.listing {
        return;
    }
    let text = if count == 0 { "No Problems".to_owned() } else { plural(count, "Problem") };
    let label = quiet(ui, look, &text).on_hover_text(crate::view::tip(crate::app::Command::ShowProblems));
    let clicked = label.clicked();
    if clicked {
        app.help.listing ^= true;
    }
    if app.help.listing {
        list(app, &ctx, look, label.rect.right_top() + vec2(8.0, -8.0), clicked || label.contains_pointer());
    }
}

fn list(app: &mut App, ctx: &Context, look: &Look, corner: Pos2, busy: bool) {
    let pages = help::by_page(app);
    let mut chosen = None;
    let area = Area::new(Id::unique("list of problems")).order(Order::Foreground).fixed_pos(corner).pivot(Align2::RIGHT_BOTTOM);
    let response = area.show(ctx, |ui| {
        frame(ctx, look).inner_margin(8.0).show(ui, |ui| {
            let width = 520.0f32.min(ctx.content_rect().width() - 60.0).max(0.0);
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            if pages.is_empty() {
                let (rect, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                theme::write(ui.painter(), rect.left_center() + vec2(10.0, 0.0), "Nothing was found on the open pages.", theme::body(13.0), look.soft, width - 20.0);
            }
            ScrollArea::vertical().max_height((ctx.content_rect().height() * 0.5).max(80.0)).show(ui, |ui| {
                for (doc, title, marks) in &pages {
                    let (rect, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
                    theme::write(ui.painter(), rect.left_center() + vec2(10.0, 0.0), title, theme::strong(13.0), look.text, width - 20.0);
                    // Matters of style come last.
                    let mut marks: Vec<_> = marks.iter().collect();
                    marks.sort_by_key(|m| (m.weight == Weight::Hint, m.line));
                    for mark in marks {
                        let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
                        describe(&response, false, &format!("Line {}: {}", mark.line + 1, mark.text));
                        if response.hovered() || response.has_focus() {
                            ui.painter().rect_filled(rect, 7.0, look.hover);
                        }
                        ui.painter().circle_filled(rect.left_center() + vec2(16.0, 0.0), 3.5, shade(mark.weight, look));
                        let line = theme::set(ui.painter(), &format!("Line {}", mark.line + 1), theme::body(12.0), look.soft, 80.0);
                        let right = rect.right() - 10.0 - line.size().x;
                        ui.painter().galley(pos2(right, rect.center().y - line.size().y / 2.0), line, look.soft);
                        let text = mark.text.split_whitespace().collect::<Vec<_>>().join(" ");
                        theme::write(ui.painter(), rect.left_center() + vec2(28.0, 0.0), &text, theme::body(13.0), if mark.weight == Weight::Hint { look.soft } else { look.text }, (right - rect.left() - 40.0).max(0.0));
                        if response.on_hover_text(if mark.source.is_empty() { mark.text.clone() } else { format!("{}\nFound by {}", mark.text, mark.source) }).clicked() {
                            chosen = Some((*doc, mark.clone()));
                        }
                    }
                }
            });
        });
    });
    if let Some((doc, mark)) = chosen {
        app.help.listing = false;
        app.go_to_problem(doc, &mark);
    } else if ctx.input(|i| i.pointer.any_pressed()) && !busy && !response.response.contains_pointer() || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        app.help.listing = false;
    }
}

// ---- Sheets

/// Returns whether Enter was pressed in the field.
pub fn rename_fields(ui: &mut Ui, look: &Look, renaming: &mut Renaming) -> bool {
    ui.add_space(12.0);
    let id = Id::unique("new name");
    let field = Frame::NONE.fill(look.side).corner_radius(10.0).inner_margin(vec2(12.0, 9.0)).show(ui, |ui| {
        ui.add(TextEdit::singleline(&mut renaming.new).id(id).font(theme::code(14.0)).frame(Frame::NONE).desired_width(f32::INFINITY))
    });
    if std::mem::take(&mut renaming.fresh) {
        field.inner.request_focus();
        let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&renaming.new)));
        state.store(ui.ctx(), id);
    }
    if field.inner.changed() {
        renaming.trouble = None;
    }
    let (text, colour) = match &renaming.trouble {
        Some(trouble) => (trouble.as_str(), look.danger),
        None if renaming.asked => ("Looking for every use…", look.soft),
        None => ("", look.soft),
    };
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(colour).font(theme::body(12.5)));
    field.inner.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

/// What the user should know before code of the project runs.
pub fn agree_fields(ui: &mut Ui, look: &Look) {
    ui.add_space(12.0);
    for (text, colour) in [
        ("It comes from rust-analyzer. To get to know your code, it builds the project in the background, and that runs the build scripts and macros of the project and its libraries. The same goes for what an agent changes in them, once you have accepted it. Start it only for a project that you trust.", look.text),
        ("What it builds goes to target/rust-analyzer, which can take several hundred megabytes. Libraries that are missing come from crates.io. Your code is only looked at on this computer.", look.soft),
    ] {
        ui.label(RichText::new(text).color(colour).font(theme::body(13.0)));
        ui.add_space(6.0);
    }
}

pub fn install_fields(app: &App, ui: &mut Ui, look: &Look, language: Tongue, trouble: Option<&str>) {
    let soft = |ui: &mut Ui, text: String, colour: Color32| _ = ui.label(RichText::new(text).color(colour).font(theme::body(13.0)));
    ui.add_space(12.0);
    if let Some((program, place, arguments)) = app.installation(language) {
        let quoted = |text: &str| if text.contains(' ') { format!("\"{text}\"") } else { text.to_owned() };
        let command = std::iter::once(&program).chain(&arguments).map(|a| quoted(a)).collect::<Vec<_>>().join(" ");
        Frame::NONE.fill(look.side).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(command).font(theme::code(11.5)).color(look.text));
        });
        ui.add_space(10.0);
        let packages = |from: &str| format!("The packages come from {from}. They go to {}, so your own packages stay as they are.", place.display());
        let text = match language {
            Tongue::R => packages("your usual CRAN mirror"),
            Tongue::Python => packages("the Python Package Index, or the one that pip is set up for"),
            Tongue::Rust => "Both come from the makers of Rust and become a part of your Rust, so other editors can use them too.".into(),
        };
        soft(ui, text, look.soft);
        ui.add_space(4.0);
        soft(ui, "Your code is only looked at on this computer.".into(), look.soft);
    }
    if app.help.installing.is_some() {
        ui.add_space(10.0);
        soft(ui, "Installing. This takes a minute or two, and you can go on working.".into(), look.text);
    } else if let Some(trouble) = trouble {
        ui.add_space(10.0);
        soft(ui, trouble.to_owned(), look.danger);
    }
}
