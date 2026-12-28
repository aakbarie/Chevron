//! The page of Memory Alpha: a search over everything, a map, the projects and the notes.

use eframe::egui::epaint::QuadraticBezierShape;
use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, Frame, Id, Key, Label, Layout, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit,
    Ui, UiBuilder, Vec2, pos2, vec2,
};

use crate::app::{App, Command};
use crate::memory::{Kind as Is, Map, Page, Place, Source, Star, same_path};
use crate::network_view;
use crate::theme::{self, Icon, Kind, Look, button, describe};
use crate::view::{Action, context_menu, keys, quiet, row};

const SIDE: f32 = 40.0;
const WIDEST: f32 = 860.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    ScrollArea::vertical().id_salt("memory").auto_shrink(false).show(ui, |ui| {
        let area = ui.available_rect_before_wrap();
        let width = (area.width() - SIDE * 2.0).clamp(120.0, WIDEST);
        let column = Rect::from_min_size(area.min + vec2(SIDE, 0.0), vec2(width, area.height()));
        ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if app.memory_is_on() {
                contents(app, ui, look, &mut actions);
            } else {
                offer(app, ui, look, &mut actions);
            }
            ui.add_space(48.0);
        });
    });
    for action in actions {
        action(app, &ctx);
    }
    if app.memory.shown && app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        if app.memory.query.is_empty() {
            app.back();
        } else {
            app.memory.query.clear();
            app.memory.focus = true;
        }
    }
}

fn heading(ui: &mut Ui, look: &Look, detail: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 46.0), "Memory Alpha", theme::title(38.0), look.text, rect.width());
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 81.0), detail, theme::body(13.0), look.soft, rect.width());
}

// ---- Before it is turned on

fn offer(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    heading(ui, look, "Off");
    ui.add_space(6.0);
    let text = "What you learn in one project helps with the next. Chevron reads your projects and notes, so that an agent can use them wherever you work.";
    ui.scope(|ui| {
        ui.set_max_width(560.0);
        ui.label(RichText::new(text).font(theme::prose(21.0)).line_height(Some(30.0)));
    });
    ui.add_space(24.0);
    for (name, text) in [
        ("What agents see", "For each task, the few passages that fit it, and a list of your projects. With most agents, that leaves this computer. You always see what was shared."),
        ("What is never read", "Data files, the output of notebooks, and anything listed in .gitignore. Passwords, Social Security numbers, dates of birth and medical record numbers are taken out where they can be recognised. Names cannot be."),
        ("What you control", "Every project has a switch. Turn it off, and agents see nothing of it."),
        ("Where it lives", "Your notes are ordinary Markdown files, the kind that Obsidian and Nevisel use. The search runs on this computer."),
    ] {
        let left = ui.cursor().min;
        ui.painter().hline(left.x..=left.x + ui.available_width(), left.y, Stroke::new(1.0, look.line));
        ui.add_space(11.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(168.0, 20.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(160.0);
                ui.label(RichText::new(name).font(theme::strong(13.5)));
            });
            ui.add(Label::new(RichText::new(text).font(theme::body(13.5)).color(look.soft).line_height(Some(20.0))).wrap());
        });
        ui.add_space(11.0);
    }
    ui.add_space(14.0);
    let folder = app.notes_folder.clone();
    ui.label(RichText::new("Your notes will be kept in").font(theme::body(13.0)).color(look.soft));
    ui.add_space(4.0);
    ui.label(RichText::new(&folder).font(theme::code(13.0)));
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        if button(ui, "Turn On", Kind::Main).clicked() {
            actions.push(Box::new(move |app, ctx| app.turn_on_memory(ctx, folder)));
        }
        if button(ui, "Choose Another Folder…", Kind::Plain).clicked() {
            actions.push(Box::new(|app, _| app.pick = Some(crate::app::Pick::Notes)));
        }
    });
}

// ---- Everything it knows

pub fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn contents(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let index = app.memory.index.clone();
    let projects: Vec<&Place> = index.places.iter().map(|p| &**p).filter(|p| !p.notes).collect();
    let notes = index.notes();
    let open = projects.iter().filter(|p| app.may_agents_use(&p.path)).count();
    let detail = match (projects.len(), notes) {
        _ if index.places.is_empty() => "Reading your projects…".to_owned(),
        (n, notes) => format!(
            "{}  ·  {}  ·  {}",
            plural(n, "project"),
            plural(notes.map_or(0, |n| n.pages.len()), "note"),
            if open == n { "Agents can use all of them".to_owned() } else { format!("Agents can use {open} of {}", plural(n, "project")) },
        ),
    };
    heading(ui, look, &detail);
    search_field(app, ui, look);
    app.search_memory(ui.ctx());
    ui.add_space(18.0);
    if !app.memory.query.trim().is_empty() {
        return results(app, ui, look, actions);
    }

    let (map, network) = (app.memory.map.clone(), app.memory.network.clone());
    let current = app.workspace.as_ref().map(|w| w.root.clone());
    let clusters = !network.clusters.is_empty() && !app.memory.links;
    if !network.clusters.is_empty() {
        tabs(ui, look, clusters, actions);
    }
    if clusters {
        network_view::clusters(ui, look, &network, current.as_deref(), actions);
        ui.add_space(30.0);
    } else if map.stars.len() > 2 {
        chart(ui, look, &map, current.as_deref(), actions);
        ui.add_space(20.0);
    }

    if section(ui, look, "Projects", "Add Projects…") {
        actions.push(Box::new(|app, ctx| app.run(ctx, Command::AddProjects)));
    }
    if projects.is_empty() {
        ui.label(RichText::new("Folders you open appear here.").color(look.soft));
    }
    for place in projects {
        project(app, ui, look, place, actions);
    }
    ui.add_space(28.0);

    if section(ui, look, "Notes", "New Note…") {
        actions.push(Box::new(|app, ctx| app.run(ctx, Command::NewNote)));
    }
    let Some(notes) = notes else { return };
    if notes.pages.is_empty() {
        let text = format!("Write down what should not be forgotten: a decision, a habit, a lesson. {} starts a note from anywhere.", keys(Command::NewNote));
        ui.add(Label::new(RichText::new(text).color(look.soft)).wrap());
    }
    let mut pages: Vec<&Page> = notes.pages.iter().collect();
    pages.sort_by_key(|p| std::cmp::Reverse(p.changed));
    for page in pages {
        let path = notes.full(page);
        if line(ui, look, page.title(), &page.first, 0.0).clicked() {
            actions.push(Box::new(move |app, ctx| app.open_at(ctx, path, None)));
        }
    }
    ui.add_space(12.0);
    let path = notes.path.clone();
    let allowed = app.may_agents_use(&path);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    theme::write(ui.painter(), rect.left_center(), "Agents can use my notes", theme::body(13.5), look.text, rect.width() - 60.0);
    if theme::switch(ui, pos2(rect.right() - 19.0, rect.center().y), allowed, "Let agents use my notes").clicked() {
        actions.push(Box::new(move |app, ctx| app.let_agents_use(ctx, &path, !allowed)));
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    let end = theme::write(ui.painter(), rect.left_center(), "Kept in", theme::body(13.5), look.text, 80.0);
    theme::write(ui.painter(), pos2(end + 8.0, rect.center().y), &notes.path, theme::body(12.5), look.soft, rect.right() - end - 270.0);
    let mut right = row(ui, rect.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
    let path = notes.path.clone();
    let show = |ui: &mut Ui| quiet(ui, look, "Show in Explorer").on_hover_text("Every note is a file in this folder").clicked();
    let off = quiet(&mut right, look, "Turn Off Memory Alpha");
    if show(&mut right) {
        actions.push(Box::new(move |app, ctx| {
            app.show_explorer(ctx);
            app.browse(ctx, crate::explorer::Which::Page, path);
        }));
    }
    if off.on_hover_text("Your notes stay where they are").clicked() {
        actions.push(Box::new(|app, ctx| app.turn_off_memory(ctx)));
    }
}

fn search_field(app: &mut App, ui: &mut Ui, look: &Look) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    ui.painter().rect_filled(rect, 13.0, look.side);
    theme::draw_icon(ui.painter(), rect.left_center() + vec2(22.0, 0.0), Icon::Search, look.soft);
    let place = Rect::from_min_max(rect.min + vec2(40.0, 0.0), rect.max - vec2(12.0, 0.0));
    let ui = &mut row(ui, place, Layout::left_to_right(Align::Center));
    let id = Id::unique("memory box");
    let hint = RichText::new("Search all projects and notes").color(look.soft);
    let input = TextEdit::singleline(&mut app.memory.query).id(id).font(theme::body(16.0)).hint_text(hint).frame(Frame::NONE);
    let input = ui.add(input.desired_width(f32::INFINITY).align(Align2::LEFT_CENTER));
    if std::mem::take(&mut app.memory.focus) {
        input.request_focus();
    }
}

/// A title for part of the page, with something to do at its right. Returns whether that was clicked.
fn section(ui: &mut Ui, look: &Look, title: &str, action: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    theme::write(ui.painter(), rect.left_center(), title, theme::title(24.0), look.text, rect.width() * 0.6);
    let mut right = row(ui, rect.translate(vec2(7.0, 0.0)), Layout::right_to_left(Align::Center));
    quiet(&mut right, look, action).clicked()
}

/// A name with one quiet line below it. `reserved` keeps the right side free.
fn line(ui: &mut Ui, look: &Look, name: &str, text: &str, reserved: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
    describe(&response, false, name);
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
    let near = response.hovered() || response.has_focus();
    let width = rect.width() - reserved;
    let middle = rect.center().y;
    let y = if text.is_empty() { middle } else { middle - 9.5 };
    theme::write(p, pos2(rect.left(), y), name, theme::strong(14.0), if near { look.accent } else { look.text }, width);
    theme::write(p, pos2(rect.left(), middle + 10.0), text, theme::body(12.5), look.soft, width);
    response
}

fn project(app: &App, ui: &mut Ui, look: &Look, place: &Place, actions: &mut Vec<Action>) {
    let current = app.workspace.as_ref().is_some_and(|w| w.machine.is_local() && same_path(&w.root, &place.path));
    let about = match () {
        () if place.missing => "This folder cannot be found",
        () if place.about.is_empty() => "Nothing to read here yet",
        () => &place.about,
    };
    let response = line(ui, look, &place.name, about, 70.0);
    let rect = response.rect;
    if current {
        // The project you are in has the ring's amber light.
        ui.painter().circle_filled(pos2(rect.left() - 13.0, rect.center().y - 9.5), 3.0, look.spark);
    }
    let allowed = app.may_agents_use(&place.path);
    let label = format!("Let agents use {}", place.name);
    let hint = if allowed { "Agents can use this project" } else { "Agents see nothing of this project" };
    let path = place.path.clone();
    if theme::switch(ui, pos2(rect.right() - 19.0, rect.center().y), allowed, &label).on_hover_text(hint).clicked() {
        let path = path.clone();
        actions.push(Box::new(move |app, ctx| app.let_agents_use(ctx, &path, !allowed)));
    }
    let forget = path.clone();
    context_menu(&response, |ui| {
        if ui.button("Remove from Memory Alpha").on_hover_text("Its files stay where they are").clicked() {
            actions.push(Box::new(move |app, ctx| app.forget_project(ctx, &forget)));
        }
    });
    if response.on_hover_text(&place.path).clicked() {
        actions.push(Box::new(move |app, ctx| app.open_folder(ctx, path)));
    }
}

fn results(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    if app.memory.found.is_empty() {
        let text = if app.memory.answered() { "Nothing found. Try other words." } else { "Searching…" };
        ui.label(RichText::new(text).color(look.soft));
        if app.memory.answered() && !app.memory.query.starts_with('#') {
            ui.add_space(12.0);
            let name = app.memory.query.trim().to_owned();
            if button(ui, &format!("Write a Note Called “{name}”"), Kind::Plain).clicked() {
                actions.push(Box::new(move |app, ctx| app.offer_note(ctx, name, String::new())));
            }
        }
        return;
    }
    for source in &app.memory.found {
        let lines = excerpt(source);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0 + lines.len() as f32 * 19.0), Sense::click());
        describe(&response, false, &format!("{}/{}", source.place, source.name));
        let p = ui.painter();
        p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, look.line));
        let near = response.hovered() || response.has_focus();
        let y = rect.top() + 21.0;
        let name = crate::document::file_name(&source.name);
        let end = theme::write(p, pos2(rect.left(), y), name, theme::strong(14.0), if near { look.accent } else { look.text }, rect.width() * 0.6);
        let folder = source.name[..source.name.len() - name.len()].trim_end_matches('/').replace('/', " › ");
        let place = if folder.is_empty() { source.place.clone() } else { format!("{} › {folder}", source.place) };
        let mut right = rect.right();
        if let Some(age) = source.age().filter(|_| rect.width() > 420.0) {
            let age = theme::set(p, &age, theme::body(12.0), look.soft, 120.0);
            right -= age.size().x;
            p.galley(pos2(right, y - age.size().y / 2.0), age, look.soft);
        }
        theme::write(p, pos2(end + 10.0, y), &place, theme::body(12.5), look.soft, right - end - 24.0);
        for (i, text) in lines.iter().enumerate() {
            theme::write(p, pos2(rect.left(), y + 22.0 + i as f32 * 19.0), text, theme::code(12.5), look.soft, rect.width());
        }
        if response.clicked() {
            let (path, line) = (source.path.clone(), source.line.map(|l| l + source.best));
            actions.push(Box::new(move |app, ctx| app.open_at(ctx, path, line)));
        }
    }
}

/// The best line and what follows it.
fn excerpt(source: &Source) -> Vec<&str> {
    let lines: Vec<&str> = source.text.lines().skip(source.best).filter(|l| !l.trim().is_empty()).take(3).collect();
    let indent = lines.iter().map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    // Cutting by the smallest indent is safe only where every line starts with plain spaces or tabs.
    lines.into_iter().map(|l| l.get(indent..).unwrap_or(l)).collect()
}

// ---- The map

/// Two ways to look at the same projects.
fn tabs(ui: &mut Ui, look: &Look, clusters: bool, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let mut x = rect.left();
    for (name, chosen) in [("Clusters", clusters), ("Links", !clusters)] {
        let galley = theme::set(ui.painter(), name, theme::title(24.0), look.text, 200.0);
        let place = Rect::from_min_size(pos2(x, rect.center().y - 4.0 - galley.size().y / 2.0), galley.size());
        let response = ui.interact(place.expand(4.0), ui.scope_id().with(name), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        describe(&response, chosen, name);
        let colour = if chosen { look.text } else if response.hovered() || response.has_focus() { look.accent } else { look.soft.gamma_multiply(0.7) };
        ui.painter().galley_with_override_text_color(place.min, galley, colour);
        x = place.right() + 20.0;
        if response.clicked() {
            actions.push(Box::new(move |app, _| app.memory.links = name == "Links"));
        }
    }
}

fn chart(ui: &mut Ui, look: &Look, map: &Map, current: Option<&str>, actions: &mut Vec<Action>) {
    let height = (220.0 + map.stars.len() as f32 * 4.0).min(380.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let inner = rect.shrink2(vec2(70.0, 34.0)).translate(vec2(0.0, -8.0));
    let count = map.stars.len();
    let plan = Dots {
        stars: &map.stars,
        shown: vec![true; count],
        at: map.stars.iter().map(|s| inner.center() + s.at * inner.size() / 2.0).collect(),
        bounds: vec![rect; count],
        lines: map.lines.iter().map(|(a, b)| (*a, *b, false)).collect(),
        taken: Vec::new(),
        behind: look.page,
    };
    dots(ui, look, plan, current, actions);
    // What the shapes mean, for those that are on the map.
    let p = ui.painter();
    let mut x = rect.left();
    for (kind, name) in [(Is::Project, "Project"), (Is::Note, "Note"), (Is::Tag, "Tag"), (Is::Unwritten, "Not written yet")] {
        if map.stars.iter().any(|s| s.kind == kind) {
            mark(p, look.page, pos2(x + 5.0, rect.bottom() - 7.0), 3.5, kind, ink(look, kind));
            x = theme::write(p, pos2(x + 15.0, rect.bottom() - 7.0), name, theme::body(12.0), look.soft, 140.0) + 18.0;
        }
    }
}

fn ink(look: &Look, kind: Is) -> Color32 {
    match kind {
        Is::Project => look.text,
        Is::Note | Is::Unwritten => look.soft,
        Is::Tag => look.code.kind,
    }
}

fn mark(p: &egui::Painter, behind: Color32, centre: Pos2, size: f32, kind: Is, colour: Color32) {
    // A little of the background around each one, so that lines end before they touch it.
    p.circle_filled(centre, size + 3.0, behind);
    match kind {
        Is::Project | Is::Note => _ = p.circle_filled(centre, size, colour),
        Is::Tag => _ = p.rect_filled(Rect::from_center_size(centre, vec2(2.0, 2.0) * size), 2.0, colour),
        Is::Unwritten => _ = p.circle_stroke(centre, size, Stroke::new(1.5, colour)),
    }
}

/// Everything there is to draw for a map. The lists have an entry for each star.
pub struct Dots<'a> {
    pub stars: &'a [Star],
    pub shown: Vec<bool>,
    pub at: Vec<Pos2>,
    /// Where its name has to stay.
    pub bounds: Vec<Rect>,
    /// From, to, and whether it is less important than others.
    pub lines: Vec<(usize, usize, bool)>,
    /// Where no name may go.
    pub taken: Vec<Rect>,
    pub behind: Color32,
}

/// Dots with names and lines between them. Pointing at one shows what it is connected with, and a click opens it.
pub fn dots(ui: &mut Ui, look: &Look, plan: Dots, current: Option<&str>, actions: &mut Vec<Action>) {
    let Dots { stars, shown, at, bounds, lines, mut taken, behind } = plan;
    let all: Vec<usize> = (0..stars.len()).filter(|i| shown[*i]).collect();
    let mut links = vec![0usize; stars.len()];
    lines.iter().for_each(|(a, b, _)| {
        links[*a] += 1;
        links[*b] += 1;
    });
    let size = |i: usize| match stars[i].kind {
        Is::Project => 6.0 + (stars[i].pages as f32).sqrt().min(9.0) * 0.55,
        // The more a note is connected, the larger it is.
        Is::Note => 3.4 + (links[i] as f32).sqrt().min(4.0) * 0.7,
        Is::Tag | Is::Unwritten => 3.5,
    };
    let responses: Vec<(usize, egui::Response)> = all
        .iter()
        .map(|&i| {
            let near = Rect::from_center_size(at[i], vec2(1.0, 1.0) * (size(i) * 2.0 + 10.0));
            let response = ui.interact(near, Id::unique(("star", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            describe(&response, false, &format!("{} on the map", stars[i].name));
            (i, response)
        })
        .collect();
    let hovered = responses.iter().find(|(_, r)| r.hovered() || r.has_focus()).map(|(i, _)| *i);
    let mut linked = vec![false; stars.len()];
    if let Some(h) = hovered {
        linked[h] = true;
        lines.iter().filter(|(a, b, _)| *a == h || *b == h).for_each(|(a, b, _)| (linked[*a], linked[*b]) = (true, true));
    }
    let p = ui.painter();
    for (a, b, faint) in &lines {
        let stroke = match hovered {
            Some(h) if h == *a || h == *b => Stroke::new(1.5, look.accent),
            Some(_) => Stroke::new(1.0, look.line.gamma_multiply(0.4)),
            None if *faint => Stroke::new(1.0, look.soft.gamma_multiply(0.22)),
            None => Stroke::new(1.0, look.soft.gamma_multiply(0.55)),
        };
        // Long ways bend, so that they do not seem to stop at every dot in between.
        let (from, to) = (at[*a], at[*b]);
        let bend = if *faint { (to - from).rot90() * 0.16 } else { Vec2::ZERO };
        p.add(QuadraticBezierShape::from_points_stroke([from, from + (to - from) / 2.0 + bend, to], false, Color32::TRANSPARENT, stroke));
    }
    // Pointing at one of them quietens everything that has nothing to do with it.
    let quiet = |i: usize, colour: Color32| if hovered.is_none() || linked[i] { colour } else { colour.gamma_multiply(0.3) };
    // Names go where there is room: below, beside or above. Projects choose first. Without room, a name
    // only shows up when something it is linked to is pointed at.
    let few = all.len() <= 40;
    let project = |i: usize| stars[i].kind == Is::Project;
    taken.extend(all.iter().map(|i| Rect::from_center_size(at[*i], vec2(2.0, 2.0) * (size(*i) + 1.0))));
    let mut names = Vec::new();
    for &i in all.iter().filter(|i| project(**i)).chain(all.iter().filter(|i| !project(**i))) {
        if !(project(i) || few || linked[i]) {
            continue;
        }
        let (font, ink) = if project(i) { (theme::strong(12.5), look.text) } else { (theme::body(11.5), look.soft) };
        let galley = theme::set(p, &stars[i].name, font, ink, 150.0);
        let away = size(i) + 5.0;
        let spots = [
            (Align2::CENTER_TOP, vec2(0.0, away)),
            (Align2::LEFT_CENTER, vec2(away + 2.0, 0.0)),
            (Align2::RIGHT_CENTER, vec2(-away - 2.0, 0.0)),
            (Align2::CENTER_BOTTOM, vec2(0.0, -away)),
        ];
        let spots = spots.map(|(align, away)| align.anchor_size(at[i] + away, galley.size()));
        let free = |spot: &Rect| spot.left() >= bounds[i].left() && spot.right() <= bounds[i].right() && !taken.iter().any(|t| t.intersects(spot.shrink(1.0)));
        if let Some(spot) = spots.into_iter().find(free).or((project(i) || linked[i]).then_some(spots[0])) {
            taken.push(spot);
            names.push((i, spot, galley, ink));
        }
    }
    for (_, spot, ..) in &names {
        p.rect_filled(spot.expand2(vec2(3.0, 0.0)), 3.0, behind);
    }
    for &i in &all {
        let star = &stars[i];
        let here = current.is_some_and(|c| star.kind == Is::Project && same_path(c, &star.path));
        let colour = match () {
            () if here => look.spark,
            () if hovered == Some(i) => look.accent,
            () => ink(look, star.kind),
        };
        mark(p, behind, at[i], size(i), star.kind, quiet(i, colour));
    }
    for (i, spot, galley, ink) in names {
        p.galley_with_override_text_color(spot.min, galley, quiet(i, ink));
    }
    for (i, response) in &responses {
        if response.clicked() {
            let star = stars[*i].clone();
            actions.push(Box::new(move |app, ctx| match star.kind {
                Is::Project => app.open_folder(ctx, star.path),
                Is::Note => app.open_at(ctx, star.path, None),
                Is::Tag | Is::Unwritten => app.follow(ctx, &star.name),
            }));
        }
    }
}
