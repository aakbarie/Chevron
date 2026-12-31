//! Draws a terminal, and gives it what is typed and pointed at.

use std::sync::Arc;

use eframe::egui::emath::GuiRounding as _;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Event, EventFilter, FontId, Id, ImeEvent, Key, Layout, Modifiers, OpenUrl, Painter, PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui,
    pos2, vec2,
};

use crate::app::App;
use crate::terminal::{Size, Terminal, key_code, mouse_code};
use crate::theme::{self, Look};
use crate::view::{Action, context_menu, quiet, row};

/// Text that is harder to read than this gets another shade.
const LEAST_CONTRAST: f32 = 3.2;

pub fn id(terminal: u64) -> Id {
    Id::unique(("terminal", terminal))
}

pub fn show(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let size = (app.settings.font_size * 0.92).round();
    let dark = ui.ctx().theme() == egui::Theme::Dark;
    let covered = app.dialog.is_some() || app.palette.is_some();
    let Some(terminal) = app.terminal() else { return };
    let number = terminal.id;
    let area = ui.available_rect_before_wrap();
    // The panel keeps its height, whatever is in it.
    ui.expand_to_include_rect(area);
    let mut area = Rect::from_min_max(area.min + vec2(18.0, 2.0), area.max - vec2(8.0, 10.0));
    if let Some(ended) = &terminal.ended {
        let line = Rect::from_min_max(pos2(area.left(), area.bottom() - 26.0), area.max);
        area.max.y -= 30.0;
        let mut line = row(ui, line, Layout::left_to_right(Align::Center));
        line.label(RichText::new(ended).font(theme::body(13.0)).color(look.soft));
        if quiet(&mut line, look, "Start Again").clicked() {
            actions.push(Box::new(move |app, ctx| app.start_again(ctx, number)));
        }
    }
    let font = theme::code(size);
    let cell = vec2(ui.fonts_mut(|f| f.glyph_width(&font, '0')), (size * 1.36).round());
    let fits = Size { columns: ((area.width() - 10.0).max(0.0) / cell.x) as usize, lines: (area.height().max(0.0) / cell.y) as usize };
    if fits.columns < 2 || fits.lines < 1 {
        return;
    }
    terminal.resize(fits, cell.x, cell.y);

    let id = id(number);
    let response = ui.interact(area, id, Sense::click_and_drag());
    if std::mem::take(&mut terminal.focus) || response.is_pointer_button_down_on() && !response.has_focus() {
        response.request_focus();
    }
    let focused = response.has_focus() && !covered;
    if focused {
        // The program decides what these keys mean.
        let own = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, own));
        keys(ui, terminal, actions);
    }
    pointer(ui, terminal, &response, area, cell, actions);
    let place = paint(ui, terminal, look, dark, area, cell, size, focused);
    if focused && let Some(cursor_rect) = place {
        ui.output_mut(|o| o.ime = Some(egui::output::IMEOutput { purpose: Default::default(), rect: area, cursor_rect, should_interrupt_composition: false }));
    }
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(egui::accesskit::Role::Terminal);
        node.set_label(format!("Terminal {}", terminal.name()));
        node.set_value(terminal.text().join("\n"));
    });
    menu(&response, terminal, actions);
}

// ---- Input

fn keys(ui: &mut Ui, terminal: &mut Terminal, actions: &mut Vec<Action>) {
    let mut events = Vec::new();
    ui.input_mut(|i| {
        i.events.retain(|e| {
            let ours = matches!(e, Event::Copy | Event::Cut | Event::Paste(_) | Event::Text(_) | Event::Ime(_) | Event::Key { .. });
            if ours {
                events.push(e.clone());
            }
            !ours
        });
    });
    let shift = ui.input(|i| i.modifiers.shift);
    // A key that was understood may come as a letter, too.
    let mut done = false;
    for event in events {
        match event {
            Event::Copy => match terminal.selected() {
                Some(text) => {
                    ui.ctx().copy_text(text);
                    terminal.screen.lock().selection = None;
                }
                // Ctrl+C stops what runs, unless something is selected. On a Mac this was Cmd+C, and Ctrl+C is a key.
                None if !shift && !cfg!(target_os = "macos") => terminal.typed([3]),
                None => {}
            },
            Event::Cut if !cfg!(target_os = "macos") => terminal.typed([24]),
            Event::Paste(text) => actions.push(Box::new(move |app, _| app.paste_into_terminal(text, false))),
            Event::Text(text) if !done => terminal.typed(text),
            Event::Ime(ImeEvent::Commit(text)) => terminal.typed(text),
            Event::Key { key, pressed: true, modifiers, .. } => {
                let page = match key {
                    Key::PageUp => Some(Scroll::PageUp),
                    Key::PageDown => Some(Scroll::PageDown),
                    Key::Home => Some(Scroll::Top),
                    Key::End => Some(Scroll::Bottom),
                    _ => None,
                };
                let mode = terminal.mode();
                match page.filter(|_| modifiers.shift && !modifiers.ctrl && !mode.contains(TermMode::ALT_SCREEN)) {
                    Some(page) => terminal.scroll(page),
                    None => {
                        if let Some(code) = key_code(key, modifiers, mode) {
                            done = modifiers.alt;
                            terminal.typed(code);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn pointer(ui: &mut Ui, terminal: &mut Terminal, response: &egui::Response, area: Rect, cell: egui::Vec2, actions: &mut Vec<Action>) {
    let (held, delta) = ui.input(|i| (i.modifiers, i.smooth_scroll_delta().y));
    let mode = terminal.mode();
    let size = terminal.size;
    let back = terminal.screen.lock().grid().display_offset() as i32;
    // The column and row under a place, and which half of the letter it is.
    let at = |pos: Pos2| {
        let x = ((pos.x - area.left()) / cell.x).clamp(0.0, size.columns as f32 - 0.01);
        let y = ((pos.y - area.top()) / cell.y).clamp(0.0, size.lines as f32 - 0.01);
        ((x as usize, y as usize), if x.fract() > 0.5 { Side::Right } else { Side::Left })
    };
    let point = |(column, line): (usize, usize)| Point::new(Line(line as i32 - back), Column(column));
    let Some(pos) = response.interact_pointer_pos().or(response.hover_pos()) else { return };
    let (place, side) = at(pos);

    if response.hovered() && delta != 0.0 {
        terminal.scrolled += delta / cell.y;
        let lines = terminal.scrolled.trunc() as i32;
        terminal.scrolled -= lines as f32;
        let up = lines > 0;
        for _ in 0..lines.unsigned_abs().min(200) {
            if let Some(code) = mouse_code(if up { 64 } else { 65 }, true, false, place, held, mode).filter(|_| !held.shift) {
                terminal.send(code);
            } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                let code = key_code(if up { Key::ArrowUp } else { Key::ArrowDown }, Modifiers::NONE, mode);
                terminal.send(code.unwrap_or_default());
            } else {
                terminal.scroll(Scroll::Delta(if up { 1 } else { -1 }));
            }
        }
    }

    // Programs that ask for it get the mouse. Shift keeps it.
    if mode.intersects(TermMode::MOUSE_MODE) && !held.shift {
        for (number, button) in [(0, PointerButton::Primary), (1, PointerButton::Middle), (2, PointerButton::Secondary)] {
            let (pressed, released) = ui.input(|i| (i.pointer.button_pressed(button), i.pointer.button_released(button)));
            let moved = response.dragged_by(button) && response.drag_delta() != egui::Vec2::ZERO;
            if pressed && response.hovered() {
                terminal.send(mouse_code(number, true, false, place, held, mode).unwrap_or_default());
            } else if released && (response.hovered() || response.drag_stopped()) {
                terminal.send(mouse_code(number, false, false, place, held, mode).unwrap_or_default());
            } else if moved {
                terminal.send(mouse_code(number, true, true, place, held, mode).unwrap_or_default());
            }
        }
        return;
    }

    if response.triple_clicked() {
        terminal.select(SelectionType::Lines, point(place), side);
    } else if response.double_clicked() {
        terminal.select(SelectionType::Semantic, point(place), side);
    } else if response.drag_started_by(PointerButton::Primary) {
        let (place, side) = at(ui.input(|i| i.pointer.press_origin()).unwrap_or(pos));
        terminal.select(SelectionType::Simple, point(place), side);
    } else if response.dragged_by(PointerButton::Primary) {
        // Beyond the edge there is more to select.
        if pos.y < area.top() || pos.y > area.bottom() {
            terminal.scroll(Scroll::Delta(if pos.y < area.top() { 1 } else { -1 }));
            ui.ctx().request_repaint();
        }
        terminal.select_to(point(place), side);
    } else if response.clicked() {
        terminal.screen.lock().selection = None;
        if held.command {
            let word = terminal.word_at(point(place));
            if word.starts_with("https://") || word.starts_with("http://") {
                ui.ctx().open_url(OpenUrl::new_tab(word));
            } else if !word.is_empty() {
                actions.push(Box::new(move |app, ctx| app.follow_word(ctx, &word)));
            }
        }
    }
    if response.hovered() {
        let link = held.command && !terminal.word_at(point(place)).is_empty();
        ui.ctx().set_cursor_icon(if link { CursorIcon::PointingHand } else { CursorIcon::Text });
    }
}

fn menu(response: &egui::Response, terminal: &mut Terminal, actions: &mut Vec<Action>) {
    if terminal.mode().intersects(TermMode::MOUSE_MODE) {
        return;
    }
    let number = terminal.id;
    context_menu(&response, |ui| {
        let selected = terminal.selected();
        if ui.add_enabled(selected.is_some(), egui::Button::new("Copy")).clicked()
            && let Some(text) = selected
        {
            ui.ctx().copy_text(text);
        }
        if ui.button("Paste").clicked() {
            // The answer comes as an event, for whoever has the keyboard then.
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            terminal.focus = true;
        }
        if ui.button("Select All").clicked() {
            terminal.select_all();
        }
        ui.separator();
        if ui.button("Close Terminal").clicked() {
            actions.push(Box::new(move |app, _| app.close_terminal(number, false)));
        }
    });
}

// ---- Drawing

/// How one letter looks.
#[derive(Clone, Copy, PartialEq)]
struct Ink {
    colour: Color32,
    behind: Option<Color32>,
    bold: bool,
    italic: bool,
    under: bool,
    through: bool,
}

/// Returns where the cursor is.
#[allow(clippy::too_many_arguments)]
fn paint(ui: &Ui, terminal: &Terminal, look: &Look, dark: bool, area: Rect, cell: egui::Vec2, size: f32, focused: bool) -> Option<Rect> {
    let p = ui.painter().with_clip_rect(area.expand(2.0));
    let screen = terminal.screen.lock();
    let content = screen.renderable_content();
    let back = content.display_offset as i32;
    let corner = |line: i32, column: usize| pos2(area.left() + column as f32 * cell.x, area.top() + (line + back) as f32 * cell.y);
    let colours = Colours { look, dark, own: content.colors };

    // Letters that look alike are set together.
    let mut run: Option<(Point, String, Ink)> = None;
    let finish = |run: &mut Option<(Point, String, Ink)>| {
        if let Some((at, text, ink)) = run.take() {
            letters(&p, corner(at.line.0, at.column.0), &text, ink, cell, size);
        }
    };
    let mut backs: Vec<Shape> = Vec::new();
    let place = p.add(Shape::Noop);
    for found in content.display_iter {
        let (at, c) = (found.point, found.cell);
        if c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let wide = if c.flags.contains(Flags::WIDE_CHAR) { 2.0 } else { 1.0 };
        let chosen = content.selection.is_some_and(|s| s.contains(at));
        let ink = colours.ink(c.fg, c.bg, c.flags, chosen);
        let rect = Rect::from_min_size(corner(at.line.0, at.column.0), vec2(cell.x * wide, cell.y));
        if let Some(behind) = ink.behind {
            // One colour over several letters is one shape, without seams.
            match backs.last_mut() {
                Some(Shape::Rect(last)) if last.fill == behind && last.rect.top() == rect.top() && (last.rect.right() - rect.left()).abs() < 0.1 => last.rect.max.x = rect.right(),
                _ => backs.push(Shape::rect_filled(rect, 0.0, behind)),
            }
        }
        let blank = c.c == ' ' && !ink.under && !ink.through || c.flags.contains(Flags::HIDDEN);
        if blank || frame(&p, rect, c.c, ink.colour) {
            finish(&mut run);
            continue;
        }
        // Other alphabets may come from a font with other widths, so each letter gets its own place.
        let usual = c.c.is_ascii() || ('\u{a1}'..='\u{17f}').contains(&c.c);
        let extra = c.zerowidth().unwrap_or_default();
        match &mut run {
            Some((from, text, before)) if usual && extra.is_empty() && *before == ink && from.line == at.line && from.column.0 + text.chars().count() == at.column.0 => text.push(c.c),
            _ => {
                finish(&mut run);
                run = Some((at, std::iter::once(c.c).chain(extra.iter().copied()).collect(), ink));
                if !usual || !extra.is_empty() {
                    finish(&mut run);
                }
            }
        }
    }
    finish(&mut run);
    p.set(place, Shape::Vec(backs));

    // The cursor lies over the letters, and shows the one below it again.
    let cursor = content.cursor;
    let at = corner(cursor.point.line.0, cursor.point.column.0);
    let rect = Rect::from_min_size(at, cell);
    let seen = cursor.shape != CursorShape::Hidden && terminal.ended.is_none() && area.expand(1.0).contains(rect.center());
    if seen {
        match cursor.shape {
            _ if !focused => _ = p.rect_stroke(rect.shrink(0.5), 1.0, Stroke::new(1.0, look.soft), StrokeKind::Inside),
            CursorShape::Block => {
                p.rect_filled(rect, 1.0, look.accent);
                let letter = &screen.grid()[cursor.point];
                if letter.c != ' ' {
                    let ink = Ink { colour: look.on_accent, behind: None, bold: false, italic: false, under: false, through: false };
                    letters(&p, at, &letter.c.to_string(), ink, cell, size);
                }
            }
            CursorShape::Underline => _ = p.rect_filled(rect.with_min_y(rect.bottom() - 2.0), 0.0, look.accent),
            _ => _ = p.rect_filled(rect.with_max_x(rect.left() + 2.0).translate(vec2(-0.5, 0.0)), 0.0, look.accent),
        }
    }

    // How far back this is.
    let (lines, history) = (screen.screen_lines() as f32, screen.history_size() as f32);
    if back > 0 {
        let track = Rect::from_min_max(pos2(area.right() - 4.0, area.top()), pos2(area.right(), area.bottom()));
        let share = lines / (lines + history);
        let height = (track.height() * share).max(24.0);
        let top = track.top() + (track.height() - height) * (1.0 - back as f32 / history.max(1.0));
        p.rect_filled(Rect::from_min_size(pos2(track.left(), top), vec2(4.0, height)), 2.0, look.faint);
    }
    seen.then(|| rect.with_max_x(rect.left() + 1.0))
}

fn letters(p: &Painter, at: Pos2, text: &str, ink: Ink, cell: egui::Vec2, size: f32) {
    let font: FontId = if ink.bold { theme::code_strong(size) } else { theme::code(size) };
    let format = TextFormat { font_id: font, color: ink.colour, italics: ink.italic, ..Default::default() };
    let galley = p.fonts_mut(|f| f.layout_job(LayoutJob::single_section(text.into(), format)));
    let top = at.y + (cell.y - galley.size().y) / 2.0;
    let width = text.chars().count() as f32 * cell.x;
    p.galley(pos2(at.x, top), Arc::clone(&galley), ink.colour);
    let line = |y: f32| p.hline(at.x..=at.x + width, at.y + y, Stroke::new(1.0, ink.colour));
    if ink.under {
        line(cell.y - 2.5);
    }
    if ink.through {
        line(cell.y * 0.53);
    }
}

/// Lines and blocks have to touch their neighbours, which letters from a font don't. Returns whether it was one.
fn frame(p: &Painter, rect: Rect, c: char, colour: Color32) -> bool {
    // On whole pixels, or thin upright lines get pale.
    let middle = rect.center().round_to_pixel_center(p.pixels_per_point());
    // Which ways the lines go: left, right, up, down.
    let ways = match c {
        '─' | '╌' | '┄' | '┈' | '━' => 0b1100,
        '│' | '╎' | '┆' | '┊' | '┃' => 0b0011,
        '┌' | '╭' | '┏' => 0b0101,
        '┐' | '╮' | '┓' => 0b1001,
        '└' | '╰' | '┗' => 0b0110,
        '┘' | '╯' | '┛' => 0b1010,
        '├' | '┣' => 0b0111,
        '┤' | '┫' => 0b1011,
        '┬' | '┳' => 0b1101,
        '┴' | '┻' => 0b1110,
        '┼' | '╋' => 0b1111,
        '╴' => 0b1000,
        '╶' => 0b0100,
        '╵' => 0b0010,
        '╷' => 0b0001,
        _ => 0,
    };
    if ways != 0 {
        let pen = Stroke::new(if "━┃┏┓┗┛┣┫┳┻╋".contains(c) { 2.0 } else { 1.0 }, colour);
        let round = "╭╮╰╯".contains(c);
        let gap = if round { (rect.width() * 0.5).min(4.0) } else { 0.0 };
        let (mut across, mut down) = (None, None);
        for (bit, end) in [(8, pos2(rect.left(), middle.y)), (4, pos2(rect.right(), middle.y)), (2, pos2(middle.x, rect.top())), (1, pos2(middle.x, rect.bottom()))] {
            if ways & bit == 0 {
                continue;
            }
            let start = middle + (end - middle).normalized() * gap;
            p.line_segment([start, end], pen);
            if bit > 2 { across = Some(start) } else { down = Some(start) }
        }
        if let (true, Some(a), Some(b)) = (round, across, down) {
            p.add(egui::epaint::QuadraticBezierShape::from_points_stroke([a, middle, b], false, Color32::TRANSPARENT, pen));
        }
        return true;
    }
    if matches!(c, '═' | '║') {
        let pen = Stroke::new(1.0, colour);
        for off in [-1.5, 1.5] {
            if c == '═' { p.hline(rect.x_range(), middle.y + off, pen) } else { p.vline(middle.x + off, rect.y_range(), pen) };
        }
        return true;
    }
    let part = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(rect.lerp_inside(vec2(x0, y0)), rect.lerp_inside(vec2(x1, y1)));
    let (part, strength) = match c {
        '█' => (rect, 1.0),
        '▀' => (part(0.0, 0.0, 1.0, 0.5), 1.0),
        '▁'..='▇' => (part(0.0, 1.0 - (c as u32 - 0x2580) as f32 / 8.0, 1.0, 1.0), 1.0),
        '▉'..='▏' => (part(0.0, 0.0, 1.0 - (c as u32 - 0x2588) as f32 / 8.0, 1.0), 1.0),
        '▐' => (part(0.5, 0.0, 1.0, 1.0), 1.0),
        '░' => (rect, 0.25),
        '▒' => (rect, 0.5),
        '▓' => (rect, 0.75),
        _ => return false,
    };
    p.rect_filled(part, 0.0, colour.gamma_multiply(strength));
    true
}

// ---- Colours

struct Colours<'a> {
    look: &'a Look,
    dark: bool,
    /// Those that the program has set itself.
    own: &'a alacritty_terminal::term::color::Colors,
}

impl Colours<'_> {
    fn ink(&self, front: Color, behind: Color, flags: Flags, chosen: bool) -> Ink {
        let mut back = Some(behind).filter(|b| *b != Color::Named(NamedColor::Background)).map(|b| self.colour(b));
        // On a colour of their own, black and white are what they say they are.
        let mut colour = match front {
            Color::Named(NamedColor::Black) if back.is_some() => Color32::from_gray(0x1d),
            Color::Named(NamedColor::White | NamedColor::BrightWhite) if back.is_some() => Color32::WHITE,
            _ => self.colour(front),
        };
        if flags.contains(Flags::INVERSE) {
            (colour, back) = (back.unwrap_or(self.look.page), Some(colour));
        }
        if chosen {
            back = Some(self.look.selection);
        }
        let ground = back.unwrap_or(self.look.page);
        if flags.contains(Flags::DIM) {
            colour = colour.lerp_to_gamma(ground, 0.35);
        }
        Ink {
            colour: readable(colour, ground),
            behind: back,
            bold: flags.contains(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
            under: flags.intersects(Flags::ALL_UNDERLINES),
            through: flags.contains(Flags::STRIKEOUT),
        }
    }

    fn colour(&self, colour: Color) -> Color32 {
        match colour {
            Color::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            Color::Named(name) => self.number(name as usize),
            Color::Indexed(number) => self.number(number.into()),
        }
    }

    fn number(&self, number: usize) -> Color32 {
        match self.own[number] {
            Some(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            None => usual(number, self.look, self.dark),
        }
    }
}

/// What a program gets when it asks for a colour.
pub fn answer(number: usize, look: &Look, dark: bool) -> Rgb {
    let c = usual(number, look, dark);
    Rgb { r: c.r(), g: c.g(), b: c.b() }
}

/// The colours of the page, in the roles that programs expect.
fn usual(number: usize, look: &Look, dark: bool) -> Color32 {
    const LIGHT: [u32; 16] = [
        0x1d1d1f, 0xb33538, 0x1f7a45, 0x7d6020, 0x255ea7, 0x7c4b90, 0x1d6c7c, 0x66666c, 0x75757b, 0xc2484a, 0x027453, 0x8a6a1c, 0x0066cc, 0x8f5fa8, 0x2a7780, 0x3a3a3d,
    ];
    const DARK: [u32; 16] = [
        0x4a4a50, 0xf68a84, 0x7fcf9c, 0xe6c07f, 0x8bbcf7, 0xcfa9ec, 0x84d2de, 0xd5d5da, 0x8f8f96, 0xfaa39d, 0x9fdeb8, 0xf0d199, 0xacd0f8, 0xdcc2f5, 0xa9e3eb, 0xf0f0f3,
    ];
    let hex = |hex: u32| Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
    match number {
        0..16 => hex(if dark { DARK[number] } else { LIGHT[number] }),
        16..=231 => {
            let part = |n: usize| if n == 0 { 0 } else { (55 + n * 40) as u8 };
            let n = number - 16;
            Color32::from_rgb(part(n / 36), part(n / 6 % 6), part(n % 6))
        }
        232..=255 => Color32::from_gray((8 + (number - 232) * 10) as u8),
        // Background, cursor, and the dim ones after them.
        257 => look.page,
        258 => look.accent,
        259..267 => hex(if dark { DARK[number - 259] } else { LIGHT[number - 259] }).lerp_to_gamma(look.page, 0.35),
        _ => look.text,
    }
}

/// Programs choose colours for a dark or a light screen without knowing which one this is.
fn readable(colour: Color32, ground: Color32) -> Color32 {
    if contrast(colour, ground) >= LEAST_CONTRAST {
        return colour;
    }
    let (black, white) = (Color32::from_gray(0x1d), Color32::from_gray(0xf5));
    let target = if contrast(black, ground) > contrast(white, ground) { black } else { white };
    let steps = (1..=4).map(|i| colour.lerp_to_gamma(target, i as f32 / 4.0));
    steps.into_iter().find(|c| contrast(*c, ground) >= LEAST_CONTRAST).unwrap_or(target)
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |c: Color32| {
        let part = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
    };
    let (a, b) = (light(a) + 0.05, light(b) + 0.05);
    a.max(b) / a.min(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_can_be_read_on_every_ground() {
        for (look, dark) in [(&theme::LIGHT, false), (&theme::DARK, true)] {
            for front in 0..269 {
                for back in (0..256).step_by(5).chain([257]) {
                    let (front, back) = (usual(front, look, dark), usual(back, look, dark));
                    assert!(contrast(readable(front, back), back) >= LEAST_CONTRAST, "{front:?} on {back:?}");
                }
            }
            // The usual ones are good as they are.
            for front in 1..16 {
                let colour = usual(front, look, dark);
                assert_eq!(readable(colour, look.page), colour, "{front} {dark}");
            }
        }
        assert_eq!(usual(196, &theme::LIGHT, false), Color32::from_rgb(255, 0, 0));
        assert_eq!(usual(255, &theme::LIGHT, false), Color32::from_gray(238));
    }
}
