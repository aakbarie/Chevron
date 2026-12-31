//! The sheet that lets agents in: those that work in the window, and those that the user starts elsewhere.

use eframe::egui::{Align, Label, Layout, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::agent::Agent;
use crate::app::{App, Dialog};
use crate::connect::{Client, Link, State};
use crate::deploy_view::{Reaction, body, buttons, copyable, heading, small};
use crate::errand_view;
use crate::foundry;
use crate::models_view;
use crate::planner::Wish;
use crate::services_view::choice;
use crate::theme::{self, Kind, Look, button, describe};
use crate::view::{Action, row};

/// Works in every shell. Windows PowerShell drops the `""` that others use for this.
const ONLY_CHEVRON: &str = "claude --tools=";

const POLICIES: &str = "With a Copilot licence from your organisation, two of its policies have to be on: “Copilot CLI” and “MCP servers in Copilot”.";

pub fn state(link: &Link) -> &'static str {
    match (link.state, &link.program) {
        (State::On, _) => "Connected",
        (State::Other, _) => "Uses another copy of Chevron",
        (State::Off, Some(_)) => "Not connected",
        (State::Off, None) => "Not found here",
    }
}

pub fn sheet(app: &App, ui: &mut Ui, look: &Look) -> Reaction {
    let mut out = Reaction::Nothing;
    heading(ui, look, "Connect Agents", "Agents look into your projects through Chevron. What they propose arrives here, and you decide.");
    ui.add_space(12.0);
    body(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        part(ui, look, "In this window", "Claude Code and GitHub Copilot are the programs that are installed here, and they work with your own account. Chevron Agent is a part of Chevron, and works with a model that you connect. They get Chevron's tools and no others: no commands, and no files except through the data rules.");
        for agent in Agent::ALL {
            if let Some(action) = inside(app, ui, look, agent) {
                out = Reaction::Do(action);
            }
        }
        if models_view::way_in(app, ui, look, choice) {
            out = Reaction::Do(Box::new(|app, _| app.offer_models()));
        }
        let end = app.settings.foundry.as_ref().map_or("Connect", |f| &f.resource);
        if choice(ui, look, foundry::NAME, "Your organisation's own models, for Claude Code and GitHub Copilot", end) {
            out = Reaction::Do(Box::new(|app, _| app.offer_foundry()));
        }
        let (end, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(end.x_range(), end.top(), Stroke::new(1.0, look.line));
        ui.add_space(20.0);
        part(ui, look, "Started elsewhere", "Agents that you start in a terminal or in another editor can use Chevron as well. You talk to them there, not in this window.");
        for link in &app.outside.links {
            if let Some(action) = agent(app, ui, look, link) {
                out = Reaction::Do(action);
            }
        }
        let (end, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(end.x_range(), end.top(), Stroke::new(1.0, look.line));
        ui.add_space(12.0);
        let text = "Everything Chevron gives them goes through its data rules. Agents that you start yourself also have their own tools for files and commands, though, and what they do with those does not pass through Chevron.";
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.text)).wrap());
        ui.add_space(6.0);
        let text = "To start Claude Code with nothing but the tools from Chevron:";
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.text)).wrap());
        ui.add_space(4.0);
        if copyable(ui, look, "command", ONLY_CHEVRON) {
            ui.ctx().copy_text(ONLY_CHEVRON.into());
        }
        ui.add_space(24.0);
        part(ui, look, "On a server", "Agents that run somewhere else all the time, and speak A2A. You give them a task from the board together with the files for it, and their work comes back as a proposal.");
        if let Some(contact) = errand_view::list(app, ui, look, choice) {
            out = Reaction::Do(Box::new(move |app, _| app.look_at_contact(&contact)));
        }
        if choice(ui, look, "Add an Agent…", "You need its address, and maybe a key", "") {
            out = Reaction::Do(Box::new(|app, _| app.meet_agent()));
        }
    });
    match buttons(ui, None, "Done", vec![]) {
        Reaction::Nothing => out,
        other => other,
    }
}

/// Comes up when somebody wants a plan, and no agent may work here yet.
pub fn who(app: &App, ui: &mut Ui, look: &Look, plan: &Wish) -> Reaction {
    let mut out = Reaction::Nothing;
    let links = &app.outside.links;
    let there: Vec<_> = Agent::ALL.into_iter().filter_map(|a| Some((a, place(app, a)?))).collect();
    let text = match () {
        () if links.is_empty() && there.is_empty() => "Looking for Claude Code and GitHub Copilot…",
        () if there.is_empty() => "Neither Claude Code nor GitHub Copilot was found on this computer. Install one of them, or connect a model for Chevron Agent.",
        () => "It gets Chevron's tools and no others. You see each change before it is saved, and you decide. Claude Code and GitHub Copilot work with your own account.",
    };
    heading(ui, look, "Who should plan this?", text);
    ui.add_space(12.0);
    body(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (agent, place) in &there {
            let agent = *agent;
            if choice(ui, look, agent.name(), place, "") {
                let plan = plan.clone();
                out = Reaction::Do(Box::new(move |app, ctx| app.work_with(ctx, agent, plan)));
            }
        }
        if app.settings.models.is_empty() && models_view::way_in(app, ui, look, choice) {
            out = Reaction::Do(Box::new(|app, _| app.offer_models()));
        }
        if there.iter().any(|t| t.0 == Agent::Copilot) {
            ui.add_space(8.0);
            small(ui, POLICIES, look.soft);
        }
    });
    let more: Action = Box::new(|app, ctx| app.offer_agents(ctx));
    match buttons(ui, None, "Cancel", vec![("More Ways…", Kind::Plain, more)]) {
        Reaction::Nothing => out,
        other => other,
    }
}

fn part(ui: &mut Ui, look: &Look, title: &str, text: &str) {
    ui.label(RichText::new(title).font(theme::strong(14.0)).color(look.text));
    ui.add_space(3.0);
    ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
    ui.add_space(10.0);
}

/// Where an agent is on this computer, or which model it uses. `None` if it can't work here yet.
fn place(app: &App, agent: Agent) -> Option<String> {
    match agent.client() {
        Some(client) => app.outside.links.iter().find(|l| l.client == client)?.program.as_ref().map(|p| p.to_string_lossy().into_owned()),
        None => app.settings.model_in_use().map(|_| models_view::state(app)),
    }
}

/// An agent that can work here. Switching it on is what allows Chevron to start it, so its path is on show.
fn inside(app: &App, ui: &mut Ui, look: &Look, agent: Agent) -> Option<Action> {
    let found = place(app, agent);
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
    let place = found.clone().unwrap_or_else(|| if agent == Agent::Own { models_view::state(app) } else { "Not found here".into() });
    describe(&response, false, &format!("{} in this window: {place}", agent.name()));
    let p = ui.painter();
    let wide = line.width() - 56.0;
    theme::write(p, line.left_center() - vec2(0.0, 9.0), agent.name(), theme::strong(14.0), look.text, wide);
    theme::write(p, line.left_center() + vec2(0.0, 10.0), &place, theme::body(12.5), look.soft, wide);
    response.on_hover_text(place);
    found?;
    let on = app.settings.inside.contains(&agent);
    let clicked = theme::switch(ui, pos2(line.right() - 19.0, line.center().y), on, &format!("Use {} in this window", agent.name())).clicked();
    if let Some(foundry) = app.foundry_for(agent) {
        small(ui, &format!("Uses {} in {}, not your own account", foundry.for_agent(agent).unwrap_or_default(), foundry::NAME), look.soft);
        ui.add_space(12.0);
    } else if on && agent == Agent::Copilot {
        small(ui, POLICIES, look.soft);
        ui.add_space(12.0);
    }
    clicked.then(|| Box::new(move |app: &mut App, ctx: &_| {
        app.let_agent_in(ctx, agent, !on);
        app.dialog = Some(Dialog::Agents);
    }) as Action)
}

fn agent(app: &App, ui: &mut Ui, look: &Look, link: &Link) -> Option<Action> {
    let client = link.client;
    let changing = app.outside.changing == Some(client);
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
    let text = if changing { "One moment…" } else { state(link) };
    describe(&response, false, &format!("{}: {text}", client.name()));
    let mut out = None;
    let mut right = row(ui, line, Layout::right_to_left(Align::Center));
    let choice = match (link.state, &link.program) {
        // VS Code has a command to add a server, but none to take it away.
        (State::On, _) if client == Client::Code => None,
        (State::On, Some(_)) => Some(("Disconnect", Kind::Plain, false)),
        // Plain, because most people want the switch above. A blue button here led them past it.
        (_, Some(_)) => Some(("Connect", Kind::Plain, true)),
        _ => None,
    };
    if let Some((label, kind, connect)) = choice {
        let response = right.add_enabled_ui(app.outside.changing.is_none(), |ui| button(ui, label, kind)).inner;
        describe(&response, false, &format!("{label} {}", client.name()));
        if response.clicked() {
            out = Some(Box::new(move |app: &mut App, ctx: &_| {
                app.change_link(ctx, client, connect);
                app.dialog = Some(Dialog::Agents);
            }) as Action);
        }
    }
    let wide = right.min_rect().left() - line.left() - 12.0;
    let p = ui.painter();
    theme::write(p, line.left_center() - vec2(0.0, 9.0), client.name(), theme::strong(14.0), look.text, wide);
    if link.state == State::On {
        p.circle_filled(line.left_center() + vec2(3.5, 10.0), 3.0, look.code.string);
    }
    let at = if link.state == State::On { 13.0 } else { 0.0 };
    theme::write(p, line.left_center() + vec2(at, 10.0), text, theme::body(12.5), look.soft, wide - at);
    if let (State::Off | State::Other, Some(program), Some(computer)) = (link.state, &link.program, &app.outside.computer) {
        let text = format!("Connect runs: {}", client.command(&computer.chevron));
        ui.add(Label::new(RichText::new(text).font(theme::code(11.5)).color(look.soft)).wrap()).on_hover_text(program.to_string_lossy());
        ui.add_space(10.0);
    }
    if let Some((_, why)) = app.outside.trouble.as_ref().filter(|t| t.0 == client) {
        small(ui, why, look.danger);
        ui.add_space(10.0);
    }
    out
}
