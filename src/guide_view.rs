//! The user guide and the README as people read them, with a place for every picture that is still missing.

use eframe::egui::{
    Align, CornerRadius, Image, Key, Label, Layout, Rect, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};

use crate::app::{App, Pick};
use crate::board_view::segments;
use crate::deploy_view::{Reaction, body, buttons, heading};
use crate::guide::{self, Picturing, Which};
use crate::machine::Machine;
use crate::markdown::{self, Placed};
use crate::reader_view::{self, Click, Set};
use crate::rooms_view;
use crate::theme::{self, Kind, Look, button};
use crate::view::{Action, quiet, row};

/// Lines longer than this are hard to follow.
const WIDTH: f32 = 680.0;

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
            app.open_to_write(ctx, Machine::Local, Machine::Local.join(&root, file));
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
    let mut clicks = Vec::new();
    reader_view::no_picture(ui, &Set::new(look, &app.syntaxes, 18.5), text, None, &mut clicks);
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
    let page = app.guide.which.file();
    let goal = app.guide.goal.as_ref().and_then(|goal| blocks.iter().position(|b| b.name.as_ref() == Some(goal)));
    let set = Set { goal, ..Set::new(look, &app.syntaxes, 18.5) };
    let mut clicks = Vec::new();
    let mut hang = |ui: &mut Ui, shown: (&str, &str, Option<&str>), width: f32, clicks: &mut Vec<Click>| picture(app, ui, &set, page, shown, width, clicks, actions);
    reader_view::draw(ui, &set, blocks, None, &mut hang, &mut clicks);
    follow(clicks, actions);
}

fn follow(clicks: Vec<Click>, actions: &mut Vec<Action>) {
    for click in clicks {
        if let Click::Link { to, note } = click {
            actions.push(Box::new(move |app, ctx| if note { app.follow(ctx, &to) } else { app.follow_guide(ctx, &to) }));
        }
    }
}

/// A picture, or the place where one is missing.
#[expect(clippy::too_many_arguments)]
fn picture(app: &App, ui: &mut Ui, set: &Set, page: &str, shown: (&str, &str, Option<&str>), width: f32, clicks: &mut Vec<Click>, actions: &mut Vec<Action>) {
    let (address, about, link) = shown;
    let look = set.look;
    let Some(file) = markdown::file_of(page, address) else {
        // Nothing is loaded from elsewhere just because a page is on show.
        let words = if about.is_empty() { address } else { about };
        let link = link.map(str::to_owned).or_else(|| markdown::is_web(address).then(|| address.to_owned()));
        return reader_view::no_picture(ui, set, format!("Picture elsewhere: {words}"), link, clicks);
    };
    if let Some(texture) = app.guide.pictures.get(&file) {
        let mut larger = Vec::new();
        let rect = reader_view::picture(ui, look, texture, shown, width, &mut larger);
        for click in larger {
            match click {
                Click::Picture(_) => {
                    let file = file.clone();
                    actions.push(Box::new(move |app, ctx| app.show_guide_picture(ctx, file)));
                }
                other => clicks.push(other),
            }
        }
        if ui.rect_contains_pointer(rect) {
            let foot = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 40.0), rect.max);
            ui.painter().rect_filled(foot, CornerRadius { sw: 10, se: 10, ..Default::default() }, look.card.gamma_multiply(0.94));
            ways(app, ui, look, foot.shrink2(vec2(10.0, 4.0)), &file, about, actions);
        }
        return;
    }
    if app.guide.report.pictures.iter().any(|p| p.file == file && p.there) || !file.to_lowercase().ends_with(".png") {
        return reader_view::no_picture(ui, set, format!("{about} ({file} can only be seen outside of Chevron)"), None, clicks);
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
