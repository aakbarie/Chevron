//! The panel under the page: what the code printed and drew, and a prompt for one more line.

use eframe::egui::{
    self, Align, Align2, Context, CornerRadius, Frame, Id, Key, Label, Layout, Modal, Modifiers, Panel, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextWrapMode, TextureOptions, Ui, UiBuilder, pos2, vec2,
};

use crate::app::{App, Command};
use crate::document::file_name;
use crate::debug_view;
use crate::session::{Language, Output, Picture, Run, Scope, Session, State};
use crate::machine::Machine;
use crate::table_view;
use crate::terminal::shells;
use crate::terminal_view;
use crate::theme::{self, Icon, Look, describe, icon_button};
use crate::view::{Action, keys, quiet, row, tip};

const PAD: f32 = 18.0;
/// Room for the mark in front of each piece of code.
const INDENT: f32 = 17.0;
const HEADER: f32 = 40.0;
/// Below this width, the results need all the room.
const NARROW: f32 = 560.0;
/// Lines of code to repeat before leaving out the rest.
const ECHO: usize = 6;

pub fn panel(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let room = ui.available_height();
    if room < 200.0 || ui.available_width() < 240.0 {
        return;
    }
    // The page keeps enough room for a few lines.
    let most = (room - 180.0).max(140.0);
    let panel = Panel::bottom("results").default_size((room * 0.46).max(240.0).min(most)).size_range(140.0..=most).show_separator_line(false);
    panel.frame(Frame::NONE).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let edge = ui.max_rect();
        ui.painter().hline(edge.x_range(), edge.top(), Stroke::new(1.0, look.line));
        header(app, ui, look, &mut actions);
        if app.results.terminal.is_some() {
            return terminal_view::show(app, ui, look, &mut actions);
        }
        let Some(language) = app.results_language() else {
            return nothing_yet(ui, look, "Open an R or Python file and run it. What it prints and draws appears here.");
        };
        debug_view::strip(app, ui, look, language, &mut actions);
        prompt(app, ui, look, language, &mut actions);
        if app.settings.show_variables && ui.available_width() >= NARROW && app.session(language).is_some_and(|s| !s.runs.is_empty() || !s.variables.is_empty()) {
            let side = Panel::right("variables").default_size(250.0).size_range(170.0..=420.0).show_separator_line(false);
            side.frame(Frame::NONE).show(ui, |ui| {
                ui.painter().vline(ui.max_rect().left(), ui.max_rect().y_range().shrink(6.0), Stroke::new(1.0, look.line));
                table_view::variables(app, ui, look, language, &mut actions);
            });
        }
        let size = (app.settings.font_size * 0.92).round();
        // The scroll bar and the margins do not count.
        let width = ui.available_width() - PAD * 2.0 - INDENT;
        let letter = ui.fonts_mut(|f| f.glyph_width(&theme::code(size), '0'));
        app.results.columns = (width / letter).max(40.0) as usize;
        match app.session(language).filter(|s| !s.runs.is_empty()) {
            Some(session) => {
                if let Some(enlarged) = runs(ui, look, session, size) {
                    app.results.enlarged = Some(enlarged);
                }
            }
            None => {
                let run = format!("{} runs the line at the cursor, {} the whole file.", keys(Command::RunStatement), keys(Command::RunFile));
                nothing_yet(ui, look, &run);
            }
        }
    });
    for action in actions {
        action(app, &ctx);
    }
}

fn nothing_yet(ui: &mut Ui, look: &Look, text: &str) {
    let area = ui.available_rect_before_wrap();
    ui.painter().text(area.center() - vec2(0.0, 6.0), Align2::CENTER_CENTER, text, theme::body(13.5), look.soft);
}

fn header(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let terminal = app.results.terminal;
    let language = app.results_language();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::hover());
    let mut right = row(ui, rect.shrink2(vec2(12.0, 0.0)), Layout::right_to_left(Align::Center));
    if icon_button(&mut right, Icon::Close, "Hide Results").on_hover_text(tip(Command::ToggleResults)).clicked() {
        actions.push(Box::new(|app, ctx| app.run(ctx, Command::ToggleResults)));
    }
    // What follows is about the results on show.
    let mut names: Vec<Language> = app.sessions.iter().map(|s| s.language).collect();
    if let Some(language) = language.filter(|l| !names.contains(l)) {
        names.push(language);
    }
    let language = language.filter(|_| terminal.is_none());
    if let Some(id) = terminal {
        if quiet(&mut right, look, "Close Terminal").on_hover_text("End the shell and what runs in it").clicked() {
            actions.push(Box::new(move |app, _| app.close_terminal(id, false)));
        }
        if rect.width() > 460.0 {
            new_terminal(app, &mut right, look, actions);
        }
    }
    let on = app.settings.show_variables;
    if right.max_rect().width() + 24.0 >= NARROW && language.is_some_and(|l| app.session(l).is_some())
        && quiet(&mut right, look, "Variables").on_hover_text(if on { "Hide the variables" } else { "Show the variables beside the results" }).clicked()
    {
        actions.push(Box::new(|app, ctx| app.run(ctx, Command::ToggleVariables)));
    }
    if let Some(session) = language.and_then(|l| app.session(l)) {
        let language = session.language;
        if !session.runs.is_empty() && !session.busy() {
            if quiet(&mut right, look, "Clear").on_hover_text("Clear what is shown here. Your variables stay.").clicked() {
                actions.push(Box::new(move |app, _| {
                    if let Some(session) = app.session(language) {
                        session.runs.clear();
                    }
                }));
            }
            let hint = format!("Start {} afresh, without your variables", language.name());
            if quiet(&mut right, look, "Restart").on_hover_text(hint).clicked() {
                actions.push(Box::new(|app, ctx| app.run(ctx, Command::RestartSession)));
            }
        }
        if session.busy() {
            // The first press is a request. If the code does not listen, the second one ends it.
            let label = if session.stopping { "End Session" } else { "Stop" };
            if quiet(&mut right, look, label).on_hover_text(stop_hint(session)).clicked() {
                actions.push(Box::new(|app, _| app.stop_code()));
            }
        }
    }

    let left = Rect::from_min_max(rect.min + vec2(PAD - 7.0, 0.0), pos2(right.min_rect().left(), rect.bottom()));
    let mut left = row(ui, left, Layout::left_to_right(Align::Center));
    left.spacing_mut().item_spacing.x = 0.0;
    if names.is_empty() && terminal.is_none() {
        left.add_space(7.0);
        left.label(RichText::new("Results").font(theme::strong(13.0)));
        left.add_space(7.0);
    }
    let one = |ui: &mut Ui, name: &str, label: &str, selected: bool| {
        let (font, colour) = if selected { (theme::strong(13.0), look.text) } else { (theme::body(13.0), look.soft) };
        let galley = theme::set(ui.painter(), name, font, colour, 200.0);
        let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 14.0, 26.0), Sense::click());
        describe(&response, selected, label);
        if response.hovered() && !selected {
            ui.painter().rect_filled(rect, 6.0, look.fill);
        }
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, colour);
        response
    };
    for name in names {
        let selected = language == Some(name);
        if one(&mut left, name.name(), &format!("{} Results", name.name()), selected).clicked() {
            actions.push(Box::new(move |app, _| {
                app.results.terminal = None;
                app.results.language = Some(name);
            }));
        }
        if let Some(session) = app.sessions.iter().find(|s| selected && s.language == name)
            && !session.version.is_empty()
            && quiet(&mut left, look, &session.host().map_or(session.version.clone(), |host| format!("{} on {host}", session.version))).on_hover_text(format!("{}\nClick to use another version", session.program)).clicked()
        {
            actions.push(Box::new(|app, ctx| app.run(ctx, Command::ChooseProgram)));
        }
    }
    for (i, open) in app.terminals.iter().enumerate() {
        // Several with the same name get numbers.
        let same = app.terminals[..i].iter().filter(|t| t.name() == open.name()).count();
        let name = if same == 0 { open.name().to_owned() } else { format!("{} {}", open.name(), same + 1) };
        let id = open.id;
        let response = one(&mut left, &name, &name, terminal == Some(id));
        let folder = open.start.folder.clone().unwrap_or_default();
        let about = [open.title.as_str(), folder.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        let response = if about.is_empty() { response } else { response.on_hover_text(about) };
        if response.clicked() {
            actions.push(Box::new(move |app, _| app.go_to_terminal(id)));
        }
    }
    if app.terminals.is_empty() && one(&mut left, "Terminal", "Terminal", false).on_hover_text(tip(Command::ShowTerminal)).clicked() {
        actions.push(Box::new(|app, ctx| app.run(ctx, Command::ShowTerminal)));
    }
}

/// A shell on this computer can be chosen. The one that was chosen last is the usual one from then on.
fn new_terminal(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let button = quiet(ui, look, "New Terminal");
    if app.workspace.as_ref().is_some_and(|w| matches!(w.machine, Machine::Ssh(_))) {
        if button.clicked() {
            actions.push(Box::new(|app, ctx| app.run(ctx, Command::NewTerminal)));
        }
        return;
    }
    egui::Popup::menu(&button).show(|ui| {
        for shell in shells() {
            if ui.button(&shell.name).on_hover_text(&shell.program).clicked() {
                actions.push(Box::new(move |app, ctx| {
                    app.settings.shell = Some(shell.name.clone());
                    app.save_settings(ctx);
                    app.new_terminal(ctx, Some(shell));
                }));
            }
        }
    });
}

pub fn stop_hint(session: &Session) -> String {
    let keys = keys(Command::StopCode);
    match session.language {
        _ if session.can_stop() => format!("Stop the code. Your variables stay. ({keys})"),
        language => format!("Stop the code and end the {} session, with its variables ({keys})", language.name()),
    }
}

pub fn prompt_id() -> Id {
    Id::unique("prompt box")
}

// ---- The prompt

fn prompt(app: &mut App, ui: &mut Ui, look: &Look, language: Language, actions: &mut Vec<Action>) {
    Panel::bottom("prompt").show_separator_line(false).frame(Frame::NONE.inner_margin(egui::Margin::symmetric(12, 10))).show(ui, |ui| {
        let frame = Frame::NONE.fill(look.side).corner_radius(10.0).inner_margin(egui::Margin { left: 23, right: 12, top: 8, bottom: 8 });
        let frame = frame.show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 0.0;
            let id = prompt_id();
            let one_line = !app.results.prompt.contains('\n');
            if ui.memory(|m| m.has_focus(id)) {
                // Read these before the text box does. Shift+Enter starts a new line.
                let (mut send, mut recall) = (false, None);
                ui.input_mut(|i| {
                    send = !i.modifiers.shift && (i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::COMMAND, Key::Enter));
                    if one_line && i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                        recall = Some(true);
                    } else if one_line && i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                        recall = Some(false);
                    }
                });
                if send {
                    actions.push(Box::new(|app, ctx| app.run_prompt(ctx)));
                }
                if let Some(older) = recall {
                    app.recall(older);
                    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                    let end = egui::text::CCursor::new(app.results.prompt.chars().count());
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                    state.store(ui.ctx(), id);
                }
            }
            let paused = app.sessions.iter().find(|s| s.language == language).and_then(|s| s.paused.as_ref());
            let hint = match paused.and_then(|p| p.frames.get(p.chosen)).filter(|f| !f.function.is_empty()) {
                Some(frame) => format!("Type {} code that sees the variables of {}", language.name(), frame.function),
                None => format!("Type {} code", language.name()),
            };
            let hint = RichText::new(hint).font(theme::code(13.0)).color(look.soft);
            ScrollArea::vertical().id_salt("typed").max_height(110.0).show(ui, |ui| {
                let input = TextEdit::multiline(&mut app.results.prompt).id(id).font(theme::code(13.0)).hint_text(hint);
                let input = ui.add(input.frame(Frame::NONE).desired_rows(1).desired_width(f32::INFINITY));
                if std::mem::take(&mut app.results.focus) {
                    input.request_focus();
                }
                if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                    actions.push(Box::new(|app, _| {
                        if let Some(id) = app.active {
                            app.activate(id);
                        }
                    }));
                }
            });
        });
        let line = ui.fonts_mut(|f| f.row_height(&theme::code(13.0)));
        mark(ui, frame.response.rect.min + vec2(13.0, 8.0 + line / 2.0), look.soft);
    });
}

fn mark(ui: &Ui, at: Pos2, colour: egui::Color32) {
    theme::disclosure(ui.painter(), at, 0.0, colour);
}

// ---- What came out

type Large = (std::sync::Arc<egui::ColorImage>, egui::TextureHandle);

/// Returns a plot that should be shown large.
fn runs(ui: &mut Ui, look: &Look, session: &mut Session, size: f32) -> Option<Large> {
    let mut enlarged = None;
    let view = ui.available_size();
    let scroll = ScrollArea::both().id_salt(("runs", session.language)).auto_shrink(false).stick_to_bottom(true);
    scroll.show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let setting = [view.x, size];
        let waits = session.waits();
        for run in &mut session.runs {
            // Finished work that has scrolled away only needs its room.
            if let Some((_, room)) = run.drawn.filter(|(s, _)| *s == setting)
                && !ui.is_rect_visible(Rect::from_min_size(ui.cursor().min, room))
            {
                ui.allocate_space(room);
                continue;
            }
            let drawn = ui.scope(|ui| {
                ui.set_min_width(view.x);
                show_run(ui, look, run, waits, view, size, &mut enlarged);
            });
            run.drawn = (run.state == State::Done).then_some((setting, drawn.response.rect.size()));
        }
        ui.add_space(10.0);
    });
    enlarged
}

fn show_run(ui: &mut Ui, look: &Look, run: &mut Run, waits: bool, view: egui::Vec2, size: f32, enlarged: &mut Option<Large>) {
    let text = |text: &str, colour| RichText::new(text).font(theme::code(size)).color(colour).line_height(Some((size * 1.5).round()));
    // Everything lines up behind the mark.
    let line = |ui: &mut Ui, contents: &mut dyn FnMut(&mut Ui)| {
        let start = ui.cursor().min + vec2(PAD + INDENT, 0.0);
        let place = Rect::from_min_size(start, vec2(view.x - PAD * 2.0 - INDENT, f32::INFINITY));
        let rect = ui.scope_builder(UiBuilder::new().max_rect(place), contents).response.rect;
        ui.expand_to_include_x(rect.right() + PAD);
        rect
    };
    ui.add_space(8.0);
    let code = run.code.text.trim_matches('\n');
    let echo = if run.code.scope != Scope::Part {
        let name = file_name(&run.code.file);
        let words = if run.continued { format!("{name} goes on") } else { format!("All of {name}") };
        line(ui, &mut |ui| _ = ui.add(Label::new(RichText::new(&words).font(theme::strong(12.5)).color(look.soft)).wrap_mode(TextWrapMode::Extend)))
    } else {
        let count = code.lines().count();
        let mut shown = code.lines().take(if count > ECHO + 1 { ECHO } else { count }).collect::<Vec<_>>().join("\n");
        if count > ECHO + 1 {
            shown += &format!("\n… {} more lines", count - ECHO);
        }
        line(ui, &mut |ui| _ = ui.add(Label::new(text(&shown, look.soft)).wrap_mode(TextWrapMode::Extend)))
    };
    let at = pos2(echo.left() - INDENT + 4.0, echo.top() + (size * 1.5).round() / 2.0);
    match run.state {
        State::Done => mark(ui, at, look.faint),
        State::Running => _ = ui.painter().circle_filled(at, 3.5, if waits { look.spark } else { look.working }),
        State::Waiting => _ = ui.painter().circle_stroke(at, 3.0, Stroke::new(1.5, look.faint)),
    }
    for output in &mut run.output {
        ui.add_space(3.0);
        let (words, colour, wrap) = match output {
            Output::Text(words) => (words, look.text, false),
            Output::Note(words) => (words, look.soft, true),
            Output::Error(words) => (words, look.danger, true),
            Output::Picture(picture) => {
                line(ui, &mut |ui| {
                    if let Some(large) = plot(ui, look, picture, view) {
                        *enlarged = Some(large);
                    }
                });
                continue;
            }
        };
        let words = text(words.trim_end_matches(['\n', '\r']), colour);
        line(ui, &mut |ui| {
            // Tables keep their lines. Sentences wrap.
            ui.add(Label::new(words.clone()).wrap_mode(if wrap { TextWrapMode::Wrap } else { TextWrapMode::Extend }));
        });
    }
}

fn plot(ui: &mut Ui, look: &Look, picture: &mut Picture, view: egui::Vec2) -> Option<Large> {
    let image = &picture.image;
    // Smaller copies made in advance keep thin lines smooth.
    let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
    let texture = picture.texture.get_or_insert_with(|| ui.ctx().load_texture("plot", image.clone(), options));
    let whole = vec2(image.width() as f32, image.height() as f32);
    let room = vec2((view.x - PAD * 2.0 - INDENT).min(whole.x / 2.0), (view.y - 40.0).clamp(180.0, whole.y.max(360.0) / 2.0));
    let scale = (room.x / whole.x).min(room.y / whole.y);
    let (rect, response) = ui.allocate_exact_size(whole * scale + vec2(0.0, 10.0), Sense::click());
    describe(&response, false, "Plot");
    let rect = Rect::from_min_size(rect.min + vec2(0.0, 5.0), whole * scale);
    paint(ui, look, texture, rect);
    response.context_menu(|ui| {
        if ui.button("Copy Image").clicked() {
            ui.ctx().copy_image((**image).clone());
        }
    });
    let response = response.on_hover_cursor(egui::CursorIcon::ZoomIn);
    response.clicked().then(|| (image.clone(), texture.clone()))
}

fn paint(ui: &Ui, look: &Look, texture: &egui::TextureHandle, rect: Rect) {
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let shape = egui::epaint::RectShape::filled(rect, CornerRadius::same(8), egui::Color32::WHITE).with_texture(texture.id(), uv);
    ui.painter().add(shape);
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, look.line), StrokeKind::Outside);
}

/// A plot over the whole window. Any click or Escape puts it back.
pub fn enlarged(app: &mut App, ctx: &Context) {
    let Some((image, texture)) = &app.results.enlarged else { return };
    let look = theme::look(ctx);
    let whole = vec2(image.width() as f32, image.height() as f32);
    let room = ctx.content_rect().size() * 0.88;
    // Never larger than it was drawn, or it would turn blurry.
    let scale = (room.x / whole.x).min(room.y / whole.y).min(1.0 / ctx.pixels_per_point());
    let dimmed = egui::Color32::from_black_alpha(140);
    let modal = Modal::new(Id::unique("large plot")).frame(Frame::NONE).backdrop_color(dimmed).show(ctx, |ui| {
        let (rect, response) = ui.allocate_exact_size(whole * scale, Sense::click());
        describe(&response, false, "Large Plot");
        paint(ui, look, texture, rect);
        response.context_menu(|ui| {
            if ui.button("Copy Image").clicked() {
                ui.ctx().copy_image((**image).clone());
            }
        });
        response.clicked()
    });
    if modal.inner || modal.should_close() {
        app.results.enlarged = None;
        if let Some(id) = app.active {
            app.activate(id);
        }
        if let Some(doc) = app.active_doc() {
            doc.gentle = true;
        }
    }
}
