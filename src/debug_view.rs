//! What there is to see while code is paused: a strip above the results with the steps and the functions that are
//! underway, and the question when a breakpoint counts.

use eframe::egui::{Align, Key, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::app::{App, Command};
use crate::debug::Condition;
use crate::deploy_view::{Reaction, buttons, heading};
use crate::document::file_name;
use crate::session::{Language, Place, Why};
use crate::theme::{self, Kind, Look, describe};
use crate::view::{Action, quiet, row, tip};

const ROW: f32 = 30.0;

/// Says where the code waits, and lets it go on.
pub fn strip(app: &App, ui: &mut Ui, look: &Look, language: Language, actions: &mut Vec<Action>) {
    let Some(session) = app.sessions.iter().find(|s| s.language == language) else { return };
    let Some(paused) = &session.paused else { return };
    let wide = ui.available_width() > 620.0;
    let calls = paused.frames.len() > 1;
    let height = ROW * (1 + !wide as u8 + calls as u8) as f32 + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height + 6.0), Sense::hover());
    let card = Rect::from_min_size(rect.min + vec2(5.0, 0.0), vec2(rect.width() - 10.0, height));
    // The dot says that it waits. A line below is enough to set it apart.
    ui.painter().hline(card.x_range().shrink(13.0), rect.bottom() - 3.0, Stroke::new(1.0, look.line));
    let line = |n: usize| Rect::from_min_size(card.min + vec2(12.0, 1.0 + ROW * n as f32), vec2(card.width() - 18.0, ROW));

    let place = &paused.frames[0];
    let mut text = match &paused.why {
        Why::Error => "Paused at this error, at ".to_owned(),
        _ => "Paused at ".to_owned(),
    };
    text += &spot(place);
    let ready = session.waits();
    let mut steps = if wide { row(ui, line(0), Layout::right_to_left(Align::Center)) } else { row(ui, line(1).translate(vec2(10.0, 0.0)), Layout::left_to_right(Align::Center)) };
    steps.spacing_mut().item_spacing.x = 2.0;
    let mut commands = vec![(Command::DebugFile, "Continue"), (Command::StepOver, "Step Over"), (Command::StepInto, "Step Into"), (Command::StepOut, "Step Out")];
    // The code ends where an error does, so there is nothing to go through.
    commands.truncate(if paused.why == Why::Error { 1 } else { 4 });
    if wide {
        commands.reverse();
    }
    for (command, label) in commands {
        let hint = if command == Command::DebugFile { "Let the code go on to the next breakpoint (F5)".to_owned() } else { tip(command) };
        let button = steps.add_enabled_ui(ready, |ui| quiet(ui, look, label)).inner;
        if button.on_hover_text(hint).clicked() {
            actions.push(Box::new(move |app, ctx| app.run(ctx, command)));
        }
    }
    let end = if wide { steps.min_rect().left() - 10.0 } else { card.right() - 10.0 };

    let left = line(0);
    let middle = pos2(left.left() + 4.0, left.center().y);
    ui.painter().circle_filled(middle, 4.0, look.spark);
    let start = pos2(left.left() + 17.0, left.center().y);
    let used = theme::write(ui.painter(), start, &text, theme::strong(12.5), look.text, end - start.x);
    if let Why::Unclear(reason) = &paused.why {
        let at = pos2(used + 10.0, start.y);
        theme::write(ui.painter(), at, &format!("Its condition could not be checked: {reason}"), theme::body(12.0), look.danger, end - at.x);
    }

    if calls {
        let mut path = row(ui, line(1 + !wide as usize).translate(vec2(10.0, -3.0)), Layout::left_to_right(Align::Center));
        path.spacing_mut().item_spacing.x = 0.0;
        // Read like a sentence: the file, what it called, and so on. With many, the last ones count.
        let first = paused.frames.len().saturating_sub(if wide { 6 } else { 3 });
        for (i, frame) in paused.frames.iter().enumerate().rev().filter(|(i, _)| *i < paused.frames.len() - first) {
            if i + 1 < paused.frames.len() - first {
                let (gap, _) = path.allocate_exact_size(vec2(9.0, ROW), Sense::hover());
                theme::disclosure(path.painter(), gap.center(), 0.0, look.faint);
            } else if first > 0 {
                let (gap, _) = path.allocate_exact_size(vec2(18.0, ROW), Sense::hover());
                theme::write(path.painter(), pos2(gap.left() + 4.0, gap.center().y), "…", theme::body(12.0), look.soft, 14.0);
            }
            if function(&mut path, look, frame, i == paused.chosen).clicked() {
                actions.push(Box::new(move |app, ctx| app.choose_frame(ctx, language, i)));
            }
        }
    }
}

fn spot(place: &Place) -> String {
    let line = place.line + 1;
    if place.function.is_empty() { format!("line {line} of {}", file_name(&place.path)) } else { format!("line {line} of {}, in {}", file_name(&place.path), place.function) }
}

/// One of the functions that are underway.
fn function(ui: &mut Ui, look: &Look, place: &Place, chosen: bool) -> eframe::egui::Response {
    let name = if place.function.is_empty() { file_name(&place.path) } else { &place.function };
    let (font, colour) = if chosen { (theme::strong(12.0), look.text) } else { (theme::body(12.0), look.soft) };
    let name = theme::set(ui.painter(), name, font, colour, 180.0);
    let line = theme::set(ui.painter(), &(place.line + 1).to_string(), theme::body(11.0), look.soft, 60.0);
    let (rect, response) = ui.allocate_exact_size(vec2(name.size().x + line.size().x + 19.0, 23.0), Sense::click());
    describe(&response, chosen, &format!("Look at {}", spot(place)));
    if chosen || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 6.0, if chosen { look.fill } else { look.fill.gamma_multiply(0.6) });
    }
    let at = |x: f32, height: f32| Pos2::new(rect.left() + x, rect.center().y - height / 2.0);
    let (first, second) = (at(7.0, name.size().y), at(12.0 + name.size().x, line.size().y));
    ui.painter().galley(first, name, colour);
    ui.painter().galley(second, line, look.soft);
    response.on_hover_text(format!("{}\nClick to see its variables", spot(place)))
}

/// Asks when to pause at a breakpoint.
pub fn condition(ui: &mut Ui, look: &Look, to: &mut Condition) -> Reaction {
    heading(ui, look, &format!("When to pause at line {}", to.line + 1), &format!("Write {} code that is either true or not. The code pauses only when it is true. Without any, it always pauses.", to.language.name()));
    ui.add_space(10.0);
    let hint = if to.language == Language::R { "i == 500 || is.na(total)" } else { "i == 500 or total is None" };
    let hint = RichText::new(format!("Such as: {hint}")).color(look.soft).font(theme::body(13.5));
    let input = TextEdit::singleline(&mut to.text).hint_text(hint).font(theme::code(13.0)).margin(Margin::symmetric(12, 9));
    let input = ui.add(input.desired_width(f32::INFINITY));
    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if !enter && ui.memory(|m| m.focused().is_none()) {
        input.request_focus();
    }
    let to = to.clone();
    let save: Action = Box::new(move |app, _| app.set_condition(to));
    if enter {
        return Reaction::Do(save);
    }
    buttons(ui, Some(("Done", true, save)), "Cancel", Vec::<(&str, Kind, Action)>::new())
}
