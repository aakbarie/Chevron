//! The column where you work with agents, and the page where you review what they propose.

use eframe::egui::{
    self, Align, Align2, Frame, Id, Key, Label, Layout, Modifiers, Panel, Rect, RichText, ScrollArea, Sense, TextEdit, Ui,
    UiBuilder, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};

use crate::explorer::name_of;
use crate::agent::{self, Change, Agent, Entry, Planned, Progress, Task, Verdict, Who};
use crate::app::{App, Command};
use crate::cloud::{self, Talk};
use crate::checks_view;
use crate::connect::State;
use crate::connect_view;
use crate::memory::Source;
use crate::document::file_name;
use crate::highlight::Syntaxes;
use crate::markdown::Taste;
use crate::reader_view::{self, Click, Set};
use crate::theme::{self, Icon, Kind, Look, button, describe, icon_button};
use crate::view::{Action, Tab, TOP, list_menu, marked_tab, menu, quiet, quiet_within, row, tip};

const PAD: f32 = 18.0;

fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// What a task is up to, in a word or two.
pub fn state(task: &Task) -> String {
    match task.waiting() {
        _ if task.working => "Working".into(),
        _ if task.asks => "Waits for your answer".into(),
        0 => "Done".into(),
        n => format!("{} to review", plural(n, "change")),
    }
}

pub fn panel(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let mut actions: Vec<Action> = Vec::new();
    let split = app.split();
    let panel = if split {
        // Half of what the files leave, and the code keeps enough to be read.
        let room = ui.available_width();
        Panel::right("agents side").default_size((room * 0.46).round()).size_range(300.0..=(room - 400.0).max(300.0))
    } else {
        Panel::right("agents").default_size(348.0).size_range(300.0..=560.0)
    };
    let panel = panel.show_separator_line(false);
    panel.frame(Frame::NONE.fill(look.side)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), TOP), Sense::hover());
        let mut icons = row(ui, header.shrink2(vec2(10.0, 0.0)), Layout::right_to_left(Align::Center));
        icons.spacing_mut().item_spacing.x = 0.0;
        if icon_button(&mut icons, Icon::Agents, "Hide Agents").on_hover_text(tip(Command::ToggleAgents)).clicked() {
            actions.push(Box::new(|app, ctx| app.run(ctx, Command::ToggleAgents)));
        }
        if split {
            put_away(app, &mut icons, &mut actions);
        }
        if app.agents.current.is_some() && !app.agents.connected.is_empty() && icon_button(&mut icons, Icon::Add, "New Task").on_hover_text("New Task").clicked() {
            actions.push(Box::new(|app, _| {
                app.agents.current = None;
                app.agents.focus = true;
            }));
        }
        if split && !app.agents.tasks.is_empty() {
            let rest = Rect::from_min_max(header.min + vec2(12.0, 0.0), pos2(icons.min_rect().left() - 8.0, header.bottom()));
            tabs(app, &mut row(ui, rest, Layout::top_down(Align::Min)), look, &mut actions);
        } else {
            theme::write(ui.painter(), header.left_center() + vec2(PAD, 0.0), "Agents", theme::title(22.0), look.text, 200.0);
        }

        if app.agents.connected.is_empty() && app.agents.tasks.is_empty() {
            introduction(app, ui, look, &mut actions);
            return;
        }
        let can_ask = app.can_ask();
        if can_ask {
            composer(app, ui, look, &mut actions);
        }
        // Tabs take the place of the list, unless there is nothing else to show.
        if !split || !can_ask && app.agents.current.is_none() {
            tasks(app, ui, look, &mut actions);
        }
        let moves = app.settings.animations;
        match app.agents.current.and_then(|id| app.agents.tasks.iter().find(|t| t.id == id)) {
            Some(task) => {
                if can_ask {
                    voice(ui, look, task, moves, &mut actions);
                }
                conversation(ui, look, &app.syntaxes, task, Around { can_keep: app.memory_is_on(), reviewing: app.review == Some(task.id), has_cloud: can_ask }, &mut actions);
            }
            None if can_ask => nobody_yet(app, ui, look, moves),
            None => {}
        }
    });
    for action in actions {
        action(app, &ctx);
    }
}

/// The box for writing to an agent.
pub fn ask_id() -> Id {
    Id::unique("ask box")
}

fn column(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let area = ui.available_rect_before_wrap();
    let inner = Rect::from_x_y_ranges(area.left() + PAD..=area.right() - PAD, area.y_range());
    ui.scope_builder(UiBuilder::new().max_rect(inner), contents);
}

/// Shown until there is something to do with agents.
fn introduction(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    column(ui, |ui| {
        ui.add_space(10.0);
        let text = "What agents propose arrives here. You see each change before it is saved, and you decide.";
        ui.label(RichText::new(text).font(theme::prose(19.0)).line_height(Some(27.0)));
        ui.add_space(22.0);
        let links = app.outside.links.iter().map(|link| {
            let fits = agent::Agent::ALL.iter().any(|a| a.client() == Some(link.client)) && link.program.is_some();
            // This list shows only while no agent is switched on here, so a plain “Connected” would mislead.
            let text = match link.state {
                State::On => "Connected elsewhere",
                State::Off if fits => "Ready to use",
                _ => connect_view::state(link),
            };
            (link.client.name(), text)
        });
        let own = (agent::Agent::Own.name(), if app.settings.models.is_empty() { "Needs a model" } else { "Ready to use" });
        for (name, text) in links.chain([own]) {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {text}")));
            let p = ui.painter();
            p.hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, look.line));
            let end = theme::write(p, rect.left_center(), name, theme::strong(13.5), look.text, rect.width());
            let text = theme::set(p, text, theme::body(12.5), look.soft, rect.right() - end - 10.0);
            p.galley(pos2(rect.right() - text.size().x, rect.center().y - text.size().y / 2.0), text, look.soft);
        }
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), egui::Stroke::new(1.0, look.line));
        ui.add_space(16.0);
        // It is there all the time, next to the user's own work, so it does not call for attention.
        if button(ui, "Connect Agents…", Kind::Plain).clicked() {
            actions.push(Box::new(|app, ctx| app.run(ctx, Command::ConnectAgents)));
        }
        ui.add_space(14.0);
        let text = "To write to an agent here, switch it on under “In this window”. You talk to the others where you started them.";
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
    });
}

/// The list of tasks. With only one there is nothing to choose, so it is left out.
fn tasks(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    if app.agents.tasks.len() < 2 && app.agents.current.is_some() {
        return;
    }
    ScrollArea::vertical().id_salt("tasks").max_height(ui.available_height() * 0.36).auto_shrink([false, true]).show(ui, |ui| {
        // Those of the project in front come first. The others say where they are.
        let all = app.agents.tasks.iter().rev().map(|t| (t, app.elsewhere(t)));
        let (mine, others): (Vec<_>, Vec<_>) = all.partition(|(_, place)| place.is_none());
        for (task, place) in mine.into_iter().chain(others) {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
            let selected = app.agents.current == Some(task.id);
            describe(&response, selected, &task.title);
            let shape = rect.shrink2(vec2(8.0, 1.0));
            let p = ui.painter();
            if selected || response.hovered() {
                p.rect_filled(shape, 9.0, if selected { look.fill } else { look.fill.gamma_multiply(0.55) });
            }
            let x = rect.left() + PAD;
            let width = shape.right() - x - 10.0;
            theme::write(p, pos2(x, rect.center().y - 8.5), &task.title, theme::strong(13.0), look.text, width);
            let mut at = x;
            if task.working || task.asks || task.waiting() > 0 {
                p.circle_filled(pos2(x + 3.5, rect.center().y + 9.5), 3.0, if task.working { look.working } else { look.spark });
                at += 13.0;
            }
            let line = match place {
                None => format!("{}  ·  {}", task.who.name(), state(task)),
                Some(_) => format!("{}  ·  {}  ·  {}", name_of(&task.root), task.who.name(), state(task)),
            };
            theme::write(p, pos2(at, rect.center().y + 9.5), &line, theme::body(12.0), look.soft, shape.right() - at - 10.0);
            if response.clicked() {
                let id = task.id;
                actions.push(Box::new(move |app, ctx| app.go_to_task(ctx, Some(id))));
            }
        }
    });
    ui.add_space(8.0);
}

// ---- The split screen

/// A tab for each conversation, the newest last.
fn tabs(app: &App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let current = app.agents.current;
    let room = ui.available_width() as i32;
    ScrollArea::horizontal().id_salt("conversations").auto_shrink([false, true]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for task in app.task_tabs() {
                let id = task.id;
                let dot = task.is_open().then_some(if task.working && !task.asks { look.working } else { look.spark });
                let name = if task.is_open() { format!("{}, {}", task.title, state(task)) } else { task.title.clone() };
                let (tab, close) = marked_tab(ui, look, Tab { title: &task.title, name: &name, active: current == Some(id), dot, closes: !task.is_open(), width: 150.0 });
                if current == Some(id) && theme::changed(ui.ctx(), "conversation in view", (id, room)) {
                    ui.scroll_to_rect(tab.rect, None);
                }
                if close.is_some_and(|c| c.clicked()) || tab.middle_clicked() {
                    actions.push(Box::new(move |app, ctx| app.put_away(ctx, id)));
                } else if tab.clicked() {
                    actions.push(Box::new(move |app, ctx| app.go_to_task(ctx, Some(id))));
                }
                let place = app.elsewhere(task).map(|_| name_of(&task.root).to_owned());
                let about = [place, Some(task.who.name().to_owned()), Some(state(task))].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
                tab.on_hover_text(format!("{}\n{about}", task.title));
            }
            if current.is_none() && !app.agents.connected.is_empty() {
                let (tab, _) = marked_tab(ui, look, Tab { title: "New Task", name: "New Task", active: true, dot: None, closes: false, width: 150.0 });
                if theme::changed(ui.ctx(), "conversation in view", (0_u64, room)) {
                    ui.scroll_to_rect(tab.rect, None);
                }
            }
        });
    });
}

/// The list of conversations without a tab.
fn put_away(app: &App, ui: &mut Ui, actions: &mut Vec<Action>) {
    let shown: Vec<u64> = app.task_tabs().iter().map(|t| t.id).collect();
    let mut rest = app.agents.tasks.iter().rev().filter(|t| !shown.contains(&t.id)).peekable();
    if rest.peek().is_none() {
        return;
    }
    let button = icon_button(ui, Icon::Down, "Other Conversations");
    list_menu(&button, 420.0, |ui| {
        ui.set_min_width(210.0);
        for task in rest {
            let id = task.id;
            let place = app.elsewhere(task).map(|_| format!("{}  ·  ", name_of(&task.root))).unwrap_or_default();
            if ui.button(&task.title).on_hover_text(format!("{place}{}  ·  {}", task.who.name(), state(task))).clicked() {
                actions.push(Box::new(move |app, ctx| app.go_to_task(ctx, Some(id))));
            }
        }
    });
    button.on_hover_text("Other Conversations");
}

// ---- The cloud

/// Where the agent talks: right under its newest words, and above the box for the answer.
fn voice(ui: &mut Ui, look: &Look, task: &Task, moves: bool, actions: &mut Vec<Action>) {
    let room = ui.available_size();
    let large = room.x >= 420.0 && room.y >= 520.0;
    let (high, radius) = if large { (168.0, 52.0) } else { (70.0, 22.0) };
    if room.y < high + 90.0 {
        // The words matter more than the cloud.
        if task.is_busy() {
            Panel::bottom("voice line").exact_size(28.0).show_separator_line(false).frame(Frame::NONE).show(ui, |ui| {
                let line = ui.max_rect();
                let ui = &mut row(ui, line.shrink2(vec2(PAD, 0.0)), Layout::left_to_right(Align::Center));
                busy(ui, look, task, false, actions);
            });
        }
        return;
    }
    let letters = task.entries.iter().map(|e| if let Entry::Agent(text) = e { text.len() } else { 0 }).sum();
    let talk = Talk { task: Some(task.id), letters, works: task.working && !task.asks, waits: task.asks || task.waiting() > 0 };
    Panel::bottom(if large { "voice" } else { "small voice" }).exact_size(high).show_separator_line(false).frame(Frame::NONE).show(ui, |ui| {
        let area = ui.max_rect();
        let centre = if large { pos2(area.center().x, area.top() + 80.0) } else { pos2(area.left() + PAD + radius, area.center().y + 3.0) };
        let writes = cloud::show(ui, centre, radius, look, look.side, talk, moves);
        let line = if large {
            // The words and the button are in the middle together.
            let id = Id::unique("width of the voice");
            let width: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(180.0);
            let line = Rect::from_center_size(pos2(centre.x, area.bottom() - 16.0), vec2(width, 26.0));
            let mut line = row(ui, line, Layout::left_to_right(Align::Center));
            busy(&mut line, look, task, writes, actions);
            let now = line.min_rect().width();
            if (now - width).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(id, now));
                ui.ctx().request_repaint();
            }
            return;
        } else {
            Rect::from_min_max(pos2(centre.x + radius + 14.0, centre.y - 13.0), pos2(area.right() - PAD, centre.y + 13.0))
        };
        busy(&mut row(ui, line, Layout::left_to_right(Align::Center)), look, task, writes, actions);
    });
}

/// One step of the work: a tick when it is done, a light while it goes on, and a ring before that.
fn planned(ui: &mut Ui, look: &Look, step: &Planned) {
    let (word, colour) = match step.state {
        Progress::Waiting => ("To do", look.soft),
        Progress::Doing => ("Doing", look.text),
        Progress::Done => ("Done", look.soft),
    };
    let wide = (ui.available_width() - 20.0).max(40.0);
    let text = ui.painter().layout(step.text.clone(), theme::body(13.0), colour, wide);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y + 6.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{word}: {}", step.text)));
    let p = ui.painter();
    let mark = pos2(rect.left() + 6.0, rect.top() + 3.0 + text.size().y.min(18.0) / 2.0);
    match step.state {
        Progress::Waiting => _ = p.circle_stroke(mark, 3.5, egui::Stroke::new(1.0, look.faint)),
        Progress::Doing => _ = p.circle_filled(mark, 3.5, look.working),
        Progress::Done => {
            let tick = vec![mark + vec2(-4.0, 0.0), mark + vec2(-1.2, 3.0), mark + vec2(4.0, -3.5)];
            p.add(egui::Shape::line(tick, egui::Stroke::new(1.5, look.soft)));
        }
    }
    p.galley(pos2(rect.left() + 20.0, rect.top() + 3.0), text, colour);
}

/// What the agent is doing, and the way to stop it. One that has finished is only named.
fn busy(ui: &mut Ui, look: &Look, task: &Task, writes: bool, actions: &mut Vec<Action>) {
    let id = task.id;
    let name = task.who.name();
    let text = match () {
        () if task.asks => format!("{name} waits for your answer"),
        () if writes => format!("{name} is writing"),
        () if task.working => format!("{name} is working"),
        () => name.to_owned(),
    };
    ui.label(RichText::new(text).font(theme::body(12.5)).color(look.soft));
    if task.is_busy() && quiet(ui, look, "Stop").clicked() {
        actions.push(Box::new(move |app, _| app.stop(id)));
    }
}

/// Before the first word: the cloud rests, and says who will answer.
fn nobody_yet(app: &App, ui: &mut Ui, look: &Look, moves: bool) {
    let area = ui.available_rect_before_wrap();
    if area.height() < 190.0 {
        return;
    }
    let radius = (area.width().min(area.height()) * 0.17).clamp(36.0, 76.0);
    let centre = area.center() - vec2(0.0, radius * 0.3);
    cloud::show(ui, centre, radius, look, look.side, Talk::default(), moves);
    if let Some(agent) = app.agents.connected.get(app.agents.chosen) {
        ui.painter().text(centre + vec2(0.0, radius + 26.0), Align2::CENTER_CENTER, agent.name(), theme::body(12.5), look.soft);
    }
}

/// What else is there around a conversation.
#[derive(Clone, Copy)]
struct Around {
    /// Answers can become notes.
    can_keep: bool,
    /// The changes are on show already.
    reviewing: bool,
    has_cloud: bool,
}

fn conversation(ui: &mut Ui, look: &Look, syntaxes: &Syntaxes, task: &Task, Around { can_keep, reviewing, has_cloud }: Around, actions: &mut Vec<Action>) {
    let id = task.id;
    ScrollArea::vertical().id_salt(("conversation", id)).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
        column(ui, |ui| {
            for (i, entry) in task.entries.iter().enumerate() {
                match entry {
                    Entry::You(text) => {
                        ui.add_space(10.0);
                        Frame::NONE.fill(look.fill).corner_radius(12.0).inner_margin(egui::Margin::symmetric(13, 10)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(text).line_height(Some(20.0)));
                        });
                        ui.add_space(12.0);
                    }
                    Entry::Agent(text) => {
                        let clicks = reader_view::aside(ui, &Set::small(look, syntaxes, 18.0), (id, i), text, Taste { lines: true, ..Default::default() });
                        for click in clicks {
                            if let Click::Link { to, note } = click {
                                actions.push(Box::new(move |app, ctx| app.follow_answer(ctx, &to, note)));
                            }
                        }
                        ui.add_space(2.0);
                    }
                    Entry::Step(text) => {
                        ui.label(RichText::new(text).font(theme::body(12.5)).color(look.soft));
                        ui.add_space(6.0);
                    }
                    Entry::Steps(steps) => {
                        ui.add_space(4.0);
                        steps.iter().for_each(|step| planned(ui, look, step));
                        ui.add_space(10.0);
                    }
                    Entry::Context { sources, projects } => {
                        background(ui, look, (id, i), sources, *projects, actions);
                        ui.add_space(12.0);
                    }
                    Entry::Problem(text) => {
                        ui.label(RichText::new(text).font(theme::body(13.0)).color(look.danger));
                        ui.add_space(8.0);
                    }
                }
            }
            let answer = task.entries.iter().rev().find_map(|e| if let Entry::Agent(text) = e { Some(text) } else { None });
            if let Some(answer) = answer.filter(|_| can_keep && !task.working && !task.asks && !matches!(task.who, Who::Outside(_))) {
                // Lines up with the text above it.
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                let ui = &mut row(ui, line.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
                if quiet(ui, look, "Keep as Note…").on_hover_text("Agents can use it in every project from then on").clicked() {
                    let (title, answer) = (task.title.clone(), answer.clone());
                    actions.push(Box::new(move |app, ctx| app.offer_note(ctx, title, answer)));
                }
            }
            if !task.changes.is_empty() {
                ui.add_space(4.0);
                for change in &task.changes {
                    summary(ui, look, change);
                }
                checks_view::line(ui, look, task);
                ui.add_space(12.0);
                let waiting = task.waiting();
                let label = match waiting {
                    0 => "Show Changes".to_owned(),
                    n => format!("Review {}", if n == 1 { "Change".into() } else { format!("{n} Changes") }),
                };
                // They are on show already, and only one button at a time asks to be pressed.
                if !reviewing && button(ui, &label, if waiting > 0 { Kind::Main } else { Kind::Plain }).clicked() {
                    actions.push(Box::new(move |app, _| {
                        app.front();
                        app.review = Some(id);
                    }));
                }
                ui.add_space(14.0);
            }
            // The cloud says this too. Those that nobody can answer have none.
            if task.is_busy() && !has_cloud {
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(8.0, 20.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.0, if task.asks { look.spark } else { look.working });
                    busy(ui, look, task, false, actions);
                });
            }
            ui.add_space(12.0);
        });
    });
}

/// Everything the agent got from Memory Alpha. Each passage opens to show the exact text.
fn background(ui: &mut Ui, look: &Look, id: (u64, usize), sources: &[Source], projects: usize, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    theme::draw_icon(ui.painter(), rect.left_center() + vec2(8.0, 0.0), Icon::Memory, look.soft);
    theme::write(ui.painter(), rect.left_center() + vec2(22.0, 0.0), "Shared from Memory Alpha", theme::strong(12.5), look.soft, rect.width() - 22.0);
    for (i, source) in sources.iter().enumerate() {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
        let key = Id::unique(("shared", id, i));
        let mut open = ui.data(|d| d.get_temp(key)).unwrap_or(false);
        let name = format!("{}/{}", source.place, source.name);
        describe(&response, open, &name);
        if response.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(key, open));
        }
        let turn = ui.ctx().animate_bool_with_time(key, open, 0.12);
        let p = ui.painter();
        theme::disclosure(p, rect.left_center() + vec2(8.0, 0.0), turn, look.soft);
        let near = response.hovered() || response.has_focus();
        let end = theme::write(p, rect.left_center() + vec2(22.0, 0.0), file_name(&source.name), theme::body(13.0), if near { look.accent } else { look.text }, rect.width() * 0.62);
        // How old it is tells the user whether the agent builds on something that has changed since.
        let place = [Some(source.place.clone()), source.age()].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
        theme::write(p, pos2(end + 8.0, rect.center().y), &place, theme::body(12.5), look.soft, rect.right() - end - 8.0);
        if open {
            Frame::NONE.fill(look.page).corner_radius(10.0).inner_margin(10.0).show(ui, |ui| {
                ScrollArea::vertical().id_salt(key).max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(Label::new(RichText::new(&source.text).font(theme::code(11.5)).line_height(Some(17.0))).wrap());
                });
                ui.add_space(4.0);
                if quiet(ui, look, "Open File").clicked() {
                    let (path, line) = (source.path.clone(), source.line.map(|l| l + source.best));
                    actions.push(Box::new(move |app, ctx| app.open_at(ctx, path, line)));
                }
            });
            ui.add_space(4.0);
        }
    }
    if projects > 0 {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let text = format!("Names and descriptions of {}", plural(projects, "project"));
        theme::write(ui.painter(), rect.left_center() + vec2(22.0, 0.0), &text, theme::body(12.5), look.soft, rect.width() - 22.0);
    }
}

/// One changed file in a line: its name and how much changes.
fn summary(ui: &mut Ui, look: &Look, change: &Change) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, look.line));
    let right = match change.verdict {
        Verdict::Waiting | Verdict::Saving => counts(p, rect.right_center(), look, change),
        Verdict::Accepted => p.text(rect.right_center(), Align2::RIGHT_CENTER, "Accepted", theme::body(12.0), look.soft).left(),
        Verdict::Rejected => p.text(rect.right_center(), Align2::RIGHT_CENTER, "Rejected", theme::body(12.0), look.soft).left(),
    };
    theme::write(p, rect.left_center(), file_name(&change.name), theme::body(13.0), look.text, right - rect.left() - 12.0);
}

/// Lines added and removed, ending at `right`. Returns where they start.
fn counts(p: &egui::Painter, right: egui::Pos2, look: &Look, change: &Change) -> f32 {
    let mut at = right;
    for (n, sign, colour) in [(change.removed, '−', look.danger), (change.added, '+', look.code.string)] {
        if n > 0 {
            at.x = p.text(at, Align2::RIGHT_CENTER, format!("{sign}{n}"), theme::strong(12.0), colour).left() - 7.0;
        }
    }
    at.x
}

fn composer(app: &mut App, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    // Not while a sheet lies over it, or the keyboard would be behind that.
    let free = app.dialog.is_none();
    let agents = &mut app.agents;
    let current = agents.current.and_then(|id| agents.tasks.iter().find(|t| t.id == id));
    let far = current.and_then(|t| if let Who::Elsewhere(contact) = &t.who { Some((format!("{}  ·  {}", contact.name, contact.host()), t.working)) } else { None });
    // Those that run elsewhere only get what the user gives them.
    let memory = (app.settings.notes.is_some() && far.is_none()).then_some(app.settings.use_memory);
    let (hint, fixed) = match (current, &far) {
        (Some(_), Some((name, _))) => ("Reply…", Some(name.as_str())),
        (Some(task), None) => ("Reply…", Some(task.who.name())),
        (None, _) => ("Ask for a change…", None),
    };
    let busy = far.as_ref().is_some_and(|f| f.1);
    let own = match current {
        Some(task) => task.who == Who::Inside(Agent::Own),
        None => agents.connected.get(agents.chosen) == Some(&Agent::Own),
    };
    // Who can answer. With several models, each of them is a choice of its own, also in the middle of a conversation.
    let models = &app.settings.models;
    let several = models.len() > 1;
    let mut answering: Vec<(String, usize, Option<usize>)> = Vec::new();
    for (i, agent) in agents.connected.iter().enumerate().filter(|a| fixed.is_none() || own && several && *a.1 == Agent::Own) {
        if *agent == Agent::Own && several {
            answering.extend(models.iter().enumerate().map(|(m, model)| (titled(agent.name(), &model.name), i, Some(m))));
        } else {
            answering.push((agent.name().to_owned(), i, None));
        }
    }
    Panel::bottom("composer").show_separator_line(false).frame(Frame::NONE.inner_margin(12.0)).show(ui, |ui| {
        let frame = Frame::NONE.fill(look.page).stroke(egui::Stroke::new(1.0, look.line)).corner_radius(14.0).inner_margin(12.0);
        frame.show(ui, |ui| {
            let id = ask_id();
            let has_focus = ui.memory(|m| m.has_focus(id));
            // Enter sends. Shift+Enter starts a new line.
            let mut send = has_focus
                && ui.input_mut(|i| {
                    !i.modifiers.shift && (i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::COMMAND, Key::Enter))
                });
            let limit = ui.ctx().content_rect().height() * 0.3;
            ScrollArea::vertical().id_salt("ask").max_height(limit).show(ui, |ui| {
                let hint = RichText::new(hint).color(look.soft);
                let input = TextEdit::multiline(&mut agents.draft).id(id).hint_text(hint).frame(Frame::NONE).desired_rows(2);
                let input = ui.add(input.desired_width(f32::INFINITY));
                if free && std::mem::take(&mut agents.focus) {
                    input.request_focus();
                }
            });
            ui.add_space(6.0);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            let limit = {
                let ui = &mut row(ui, line, Layout::right_to_left(Align::Center));
                let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                describe(&response, false, "Send");
                let ready = !agents.draft.trim().is_empty() && !busy;
                ui.painter().circle_filled(rect.center(), 14.0, if ready { look.accent } else { look.fill });
                theme::draw_icon(ui.painter(), rect.center(), Icon::Up, if ready { look.on_accent } else { look.soft });
                send |= response.clicked();
                if let Some(on) = memory {
                    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                    describe(&response, on, "Use Memory Alpha");
                    if response.hovered() || response.has_focus() {
                        ui.painter().rect_filled(rect, 8.0, look.fill);
                    }
                    theme::draw_icon(ui.painter(), rect.center(), Icon::Memory, if on { look.accent } else { look.faint });
                    let hint = if on { "Agents get what fits from Memory Alpha" } else { "Agents get nothing from Memory Alpha" };
                    if response.on_hover_text(hint).clicked() {
                        actions.push(Box::new(move |app, ctx| {
                            app.settings.use_memory = !on;
                            app.save_settings(ctx);
                        }));
                    }
                }
                if own {
                    let on = agents.plan_first;
                    let hint = if on { "It looks around and says what it would do, and can't propose changes yet" } else { "It may propose changes, and you decide about each" };
                    if plan_first(ui, look, on).on_hover_text(hint).clicked() {
                        agents.plan_first = !on;
                    }
                }
                ui.min_rect().left()
            };
            {
                // The name lines up with the text above it, not with the edge of its button.
                let ui = &mut row(ui, line.translate(vec2(-7.0, 0.0)), Layout::left_to_right(Align::Center));
                let name = |i: usize| agents.connected.get(i).map_or("", |a| a.name());
                if let Some(name) = fixed.filter(|_| answering.is_empty()) {
                    ui.add_space(7.0);
                    ui.label(RichText::new(name).font(theme::body(12.0)).color(look.soft));
                } else {
                    let who = fixed.unwrap_or(name(agents.chosen));
                    // The model matters more than whose it is, and there is seldom room for both.
                    let model = app.settings.model_in_use().filter(|_| own && several).map(|m| m.name.as_str());
                    let label = model.map_or(who.to_owned(), |m| titled(who, m));
                    let chosen = quiet_within(ui, look, model.unwrap_or(who), &label, limit - ui.max_rect().left() - 6.0);
                    menu(&chosen, |ui| {
                        for (name, i, model) in answering {
                            if ui.button(name).clicked() {
                                actions.push(Box::new(move |app, ctx| {
                                    if let Some(model) = model {
                                        app.use_model(ctx, model);
                                    }
                                    app.agents.chosen = i;
                                    app.agents.focus = true;
                                }));
                            }
                        }
                    });
                }
            }
            if send {
                actions.push(Box::new(|app, ctx| app.ask(ctx)));
            }
        });
    });
}

/// An agent with one of its models.
fn titled(agent: &str, model: &str) -> String {
    let short: String = model.chars().take(40).collect();
    format!("{agent}  ·  {short}{}", if short.len() < model.len() { "…" } else { "" })
}

/// Whether Chevron's own agent describes what it would do before it proposes anything.
fn plan_first(ui: &mut Ui, look: &Look, on: bool) -> egui::Response {
    let colour = if on { look.accent } else { look.soft };
    let text = theme::set(ui.painter(), "Plan First", theme::body(12.0), colour, f32::INFINITY);
    let (rect, response) = ui.allocate_exact_size(text.size() + vec2(14.0, 8.0), Sense::click());
    describe(&response, on, "Plan First");
    if on || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 6.0, look.fill);
    }
    ui.painter().galley(rect.center() - text.size() / 2.0, text, colour);
    response
}

// ---- Reviewing

pub fn review(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let size = app.settings.font_size;
    let Some(task) = app.review.and_then(|id| app.agents.tasks.iter().find(|t| t.id == id)) else {
        app.review = None;
        return;
    };
    let id = task.id;
    let mut decisions: Vec<(usize, bool)> = Vec::new();
    let mut actions: Vec<Action> = Vec::new();
    let waiting: Vec<usize> = (0..task.changes.len()).filter(|i| task.changes[*i].verdict == Verdict::Waiting).collect();

    ScrollArea::vertical().id_salt(("review", id)).auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let area = ui.available_rect_before_wrap();
        let inner = Rect::from_x_y_ranges(area.left() + 40.0..=area.right() - 28.0, area.y_range());
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.add_space(24.0);
            let text = theme::title(34.0);
            ui.add(Label::new(RichText::new(&task.title).font(text).extra_letter_spacing(theme::tracking(34.0))).wrap());
            ui.add_space(6.0);
            let sum = |f: fn(&Change) -> usize| task.changes.iter().map(f).sum::<usize>();
            let (added, removed) = (sum(|c| c.added), sum(|c| c.removed));
            let files = plural(task.changes.len(), "file");
            let detail = format!("{}  ·  {files}  ·  {} added, {removed} removed", task.who.name(), plural(added, "line"));
            ui.label(RichText::new(detail).font(theme::body(13.0)).color(look.soft));
            ui.add_space(18.0);
            checks_view::section(app, ui, look, task, &mut actions);
            ui.horizontal(|ui| match waiting.len() {
                0 => _ = ui.label(RichText::new("You have decided on every change.").color(look.soft)),
                1 => {}
                _ => {
                    for (label, kind, accept) in [("Accept All", Kind::Main, true), ("Reject All", Kind::Plain, false)] {
                        if button(ui, label, kind).clicked() {
                            decisions.extend(waiting.iter().map(|i| (*i, accept)));
                        }
                    }
                }
            });
            ui.add_space(20.0);
            for (index, change) in task.changes.iter().enumerate() {
                if let Some(accept) = file(ui, look, change, waiting.len() == 1, size) {
                    decisions.push((index, accept));
                }
                ui.add_space(34.0);
            }
        });
    });
    for (index, accept) in decisions {
        app.decide(&ctx, id, index, accept);
    }
    for action in actions {
        action(app, &ctx);
    }
    if app.palette.is_none() && app.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.back();
    }
}

/// One file's changes. Returns the decision, if one was just made.
fn file(ui: &mut Ui, look: &Look, change: &Change, only: bool, size: f32) -> Option<bool> {
    let mut decision = None;
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let mut right = row(ui, header, Layout::right_to_left(Align::Center));
    right.spacing_mut().item_spacing.x = 8.0;
    let name = file_name(&change.name);
    match change.verdict {
        Verdict::Waiting => {
            for (label, kind, accept) in [("Accept", if only { Kind::Main } else { Kind::Plain }, true), ("Reject", Kind::Plain, false)] {
                let response = button(&mut right, label, kind);
                // Several files have the same buttons, so say which is which.
                describe(&response, false, &format!("{label} {name}"));
                if response.clicked() {
                    decision = Some(accept);
                }
            }
        }
        verdict => {
            let text = match verdict {
                Verdict::Saving => "Saving…",
                Verdict::Accepted => "Accepted",
                _ => "Rejected",
            };
            right.label(RichText::new(text).color(look.soft).font(theme::body(13.0)));
        }
    }
    right.add_space(6.0);
    let p = ui.painter();
    let limit = counts(p, pos2(right.min_rect().left(), header.center().y), look, change) - 10.0;
    let end = theme::write(p, header.left_center(), name, theme::strong(15.0), look.text, limit - header.left());
    let place = match (&change.before, change.name.rsplit_once('/')) {
        (None, Some((folder, _))) => format!("New file in {}", folder.replace('/', " › ")),
        (None, None) => "New file".to_owned(),
        (_, Some((folder, _))) => folder.replace('/', " › "),
        _ => String::new(),
    };
    theme::write(p, pos2(end + 10.0, header.center().y), &place, theme::body(12.5), look.soft, limit - end - 10.0);

    for why in &change.why {
        ui.add(Label::new(RichText::new(why).font(theme::prose(17.0)).line_height(Some(23.0))).wrap());
        ui.add_space(8.0);
    }

    lines(ui, look, &change.path, &change.lines, size, change.verdict == Verdict::Rejected);
    decision
}

/// A line with a mark for each character that would not show, or `None` if there is none.
fn marked(look: &Look, text: &str, size: f32, colour: egui::Color32) -> Option<LayoutJob> {
    let hidden = agent::hidden(text);
    let mut job = LayoutJob::default();
    let mut from = 0;
    for (at, c) in &hidden {
        job.append(&text[from..*at], 0.0, TextFormat::simple(theme::code(size), colour));
        job.append(&format!("<U+{:04X}>", u32::from(*c)), 0.0, TextFormat::simple(theme::code_strong(size), look.danger));
        from = at + c.len_utf8();
    }
    job.append(&text[from..], 0.0, TextFormat::simple(theme::code(size), colour));
    (!hidden.is_empty()).then_some(job)
}

/// Changed lines, as they are in the file.
pub fn lines(ui: &mut Ui, look: &Look, id: &str, lines: &[agent::Line], size: f32, settled: bool) {
    let line = (size * 1.55).round();
    let digit = ui.fonts_mut(|f| f.glyph_width(&theme::code(size), '0'));
    let gutter = digit * 6.0;
    // Long lines scroll sideways together, under one bar.
    ScrollArea::horizontal().id_salt(("changes", id)).show(ui, |ui| {
        // A mark for a hidden character is up to nine letters long.
        let longest = lines.iter().map(|l| l.text.chars().count() + agent::hidden(&l.text).len() * 9).max().unwrap_or(0);
        let width = (gutter + digit * (longest + 2) as f32).max(ui.available_width());
        for l in lines {
            let height = if l.kind == agent::Kind::Gap { line * 0.8 } else { line };
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let (paper, sign, ink) = match l.kind {
                agent::Kind::Added => (look.added, "+", look.code.string),
                agent::Kind::Removed => (look.removed, "−", look.danger),
                agent::Kind::Same => (look.page, "", look.soft),
                agent::Kind::Gap => {
                    theme::draw_icon(ui.painter(), pos2(rect.left() + digit * 3.0, rect.center().y), Icon::More, look.faint);
                    continue;
                }
            };
            let p = ui.painter();
            if !settled {
                p.rect_filled(rect, 0.0, paper);
            }
            let y = rect.center().y;
            p.text(pos2(rect.left() + digit * 3.6, y), Align2::RIGHT_CENTER, l.number, theme::code(size * 0.86), look.soft);
            p.text(pos2(rect.left() + digit * 4.6, y), Align2::LEFT_CENTER, sign, theme::code_strong(size), ink);
            let colour = if settled { look.soft } else { look.text };
            let at = pos2(rect.left() + gutter + digit * 0.6, y);
            if let Some(job) = marked(look, &l.text, size, colour) {
                let galley = p.layout_job(job);
                p.galley(at - vec2(0.0, galley.size().y / 2.0), galley, colour);
                continue;
            }
            p.text(at, Align2::LEFT_CENTER, &l.text, theme::code(size), colour);
        }
    });
}
