//! The sheet that connects a model for Chevron's own agent.

use eframe::egui::{Align, Layout, RichText, Sense, Stroke, Ui, vec2};

use crate::agent::Agent;
use crate::app::App;
use crate::deploy_view::{Reaction, body, buttons, heading, small};
use crate::foundry_view::{Field, field, trouble};
use crate::models::{Joining, Model, Service};
use crate::services_view::choice;
use crate::theme::{self, Icon, Kind, Look, describe, icon_button};
use crate::view::{Action, row};
use crate::web;

pub fn sheet(app: &App, ui: &mut Ui, look: &Look, joining: &mut Joining) -> Reaction {
    match joining.service {
        Some(service) => form(ui, look, joining, service),
        None => list(app, ui, look, joining),
    }
}

/// The models that are there, and the places for another one.
fn list(app: &App, ui: &mut Ui, look: &Look, joining: &mut Joining) -> Reaction {
    let mut out = Reaction::Nothing;
    heading(ui, look, "Connect a Model", &format!("{} is a part of Chevron and works with a model that you choose. What it reads goes there.", Agent::Own.name()));
    ui.add_space(12.0);
    let used = app.settings.model_in_use();
    body(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, model) in app.settings.models.iter().enumerate() {
            if let Some(action) = connected(ui, look, i, model, used == Some(model)) {
                out = Reaction::Do(action);
            }
        }
        if used.is_some() {
            let (end, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().hline(end.x_range(), end.top(), Stroke::new(1.0, look.line));
            ui.add_space(20.0);
            small(ui, "Add another one", look.soft);
            ui.add_space(8.0);
        }
        for service in Service::ALL {
            let about = match service {
                Service::Foundry => "Claude in your organisation's own Azure resource",
                Service::Bedrock => "Claude in your organisation's own AWS account",
                Service::Ollama => "A model that runs on this computer",
            };
            if choice(ui, look, service.name(), about, "") {
                *joining = Joining { service: Some(service), ..Default::default() };
            }
        }
    });
    match buttons(ui, None, "Done", vec![]) {
        Reaction::Nothing => out,
        other => other,
    }
}

/// A model that is there. A click uses it from now on.
fn connected(ui: &mut Ui, look: &Look, i: usize, model: &Model, used: bool) -> Option<Action> {
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
    describe(&response, used, &format!("Use {} in {}", model.name, model.place()));
    let p = ui.painter();
    p.hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
    if response.hovered() || response.has_focus() {
        p.rect_filled(line.shrink2(vec2(0.0, 1.0)), 9.0, look.hover);
    }
    let mut right = row(ui, line.shrink2(vec2(6.0, 0.0)), Layout::right_to_left(Align::Center));
    let gone = icon_button(&mut right, Icon::Close, &format!("Disconnect {}", model.name)).on_hover_text("Disconnect").clicked();
    if used {
        right.add_space(4.0);
        right.label(RichText::new("In use").font(theme::body(12.5)).color(look.soft));
    }
    let limit = right.min_rect().left() - line.left() - 22.0;
    let p = ui.painter();
    theme::write(p, line.left_center() + vec2(10.0, -9.0), &model.name, theme::strong(14.0), look.text, limit);
    theme::write(p, line.left_center() + vec2(10.0, 10.0), &model.place(), theme::body(12.5), look.soft, limit);
    if gone {
        return Some(Box::new(move |app, ctx| {
            app.part_from_model(ctx, i);
            app.offer_models();
        }));
    }
    response.clicked().then(|| Box::new(move |app: &mut App, ctx: &_| {
        app.use_model(ctx, i);
        app.offer_models();
    }) as Action)
}

fn form(ui: &mut Ui, look: &Look, joining: &mut Joining, service: Service) -> Reaction {
    let (about, at, name) = match service {
        Service::Foundry => ("You need a resource in which somebody has deployed a Claude model, and its key.", ("Resource", "Its name, or its address from the portal"), ("Deployment", "The name that it got there")),
        Service::Bedrock => ("You need a region in which your account may use a Claude model, and an API key for Bedrock.", ("Region", "Such as us-east-1"), ("Model", "Such as anthropic.claude-opus-5-5")),
        Service::Ollama => ("Ollama has to be running, and the model has to be there already. Choose one that can use tools.", ("Address", "Empty: this computer"), ("Model", "Its name, as “ollama list” shows it")),
    };
    heading(ui, look, &format!("Connect a Model in {}", service.name()), about);
    ui.add_space(12.0);
    let free = !joining.busy;
    let mut enter = false;
    body(ui, |ui| {
        enter |= field(ui, look, Field { label: at.0, id: "model at", hint: at.1, hidden: false }, &mut joining.at, free);
        if service.needs_key() {
            let hint = match service {
                _ if joining.has_key() => "Kept. Type to replace it",
                Service::Foundry => "From “Endpoints and keys” in the portal",
                _ => "From “API keys” in the Bedrock console",
            };
            enter |= field(ui, look, Field { label: "Key", id: "model key", hint, hidden: true }, &mut joining.key, free);
        }
        enter |= field(ui, look, Field { label: name.0, id: "model name", hint: name.1, hidden: false }, &mut joining.name, free);
        let more = if service.needs_key() { web::KEEPER } else { "That can take a minute, because the model has to be loaded first." };
        small(ui, &format!("Connect asks the model one short question, to see whether it works. {more}"), look.soft);
    });
    if let Some(why) = &joining.trouble {
        trouble(ui, look, why);
    }
    let ready = free && !joining.name.trim().is_empty() && (service == Service::Ollama || !joining.at.trim().is_empty());
    let connect = |joining: &Joining| -> Action {
        let joining = joining.clone();
        Box::new(move |app, ctx| app.join_model(ctx, joining))
    };
    if enter && ready {
        return Reaction::Do(connect(joining));
    }
    let label = if joining.busy { "Checking…" } else { "Connect" };
    let back: Action = Box::new(|app, _| app.offer_models());
    buttons(ui, Some((label, ready, connect(joining))), "Cancel", vec![("Back", Kind::Plain, back)])
}

/// What an agent works with, in the list of agents.
pub fn state(app: &App) -> String {
    match app.settings.model_in_use() {
        Some(model) => format!("Uses {} in {}", model.name, model.place()),
        None => "Needs a model".into(),
    }
}

/// The line that leads here, where other ways to connect something are.
pub fn way_in(app: &App, ui: &mut Ui, look: &Look, line: impl Fn(&mut Ui, &Look, &str, &str, &str) -> bool) -> bool {
    let end = match app.settings.models.as_slice() {
        [] => "Connect".to_owned(),
        [one] => one.name.clone(),
        all => format!("{} models", all.len()),
    };
    line(ui, look, "Models for Chevron Agent", "Microsoft Foundry, Amazon Bedrock, or Ollama on this computer", &end)
}
