//! The sheet that connects agents with Microsoft Foundry.

use eframe::egui::{Id, Key, Label, Margin, RichText, TextEdit, Ui, vec2};

use crate::app::App;
use crate::deploy_view::{Reaction, body, buttons, heading, small};
use crate::foundry::{Joining, NAME};
use crate::theme::{self, Kind, Look};
use crate::view::Action;
use crate::web;

pub struct Field<'a> {
    pub label: &'a str,
    pub id: &'static str,
    pub hint: &'a str,
    pub hidden: bool,
}

/// Says whether the user pressed Enter in it.
pub fn field(ui: &mut Ui, look: &Look, field: Field, text: &mut String, free: bool) -> bool {
    small(ui, field.label, look.soft);
    ui.add_space(2.0);
    let hint = RichText::new(field.hint).color(look.soft);
    let input = TextEdit::singleline(text).id(Id::unique(("foundry", field.id))).hint_text(hint).password(field.hidden).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
    let input = ui.add_enabled(free, input.desired_width(f32::INFINITY));
    ui.add_space(8.0);
    input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

/// First what it means, then what the service said about it.
pub fn trouble(ui: &mut Ui, look: &Look, why: &str) {
    ui.add_space(10.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
        for (i, part) in why.split("\n\n").enumerate() {
            let text = RichText::new(part);
            ui.add(Label::new(if i == 0 { text.font(theme::body(13.5)).color(look.danger) } else { text.font(theme::code(12.0)).color(look.soft) }).wrap());
        }
    });
}

fn title(ui: &mut Ui, look: &Look, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).font(theme::strong(14.0)).color(look.text));
    ui.add_space(6.0);
}

pub fn sheet(app: &App, ui: &mut Ui, look: &Look, joining: &mut Joining) -> Reaction {
    let there = app.settings.foundry.is_some();
    heading(ui, look, &format!("Connect {NAME}"), "Claude Code and GitHub Copilot then use models from your organisation's own resource, and what they are told goes there. They stay the programs that are installed here.");
    ui.add_space(12.0);
    let free = !joining.busy;
    let mut enter = false;
    body(ui, |ui| {
        enter |= field(ui, look, Field { label: "Resource", id: "resource", hint: "Its name, or its address from the portal", hidden: false }, &mut joining.resource, free);
        if free && !enter && joining.resource.is_empty() && ui.memory(|m| m.focused().is_none()) {
            ui.memory_mut(|m| m.request_focus(Id::unique(("foundry", "resource"))));
        }
        let hint = if joining.has_key() { "Kept. Type to replace it" } else { "From “Endpoints and keys” in the portal" };
        enter |= field(ui, look, Field { label: "Key", id: "key", hint, hidden: true }, &mut joining.key, free);
        small(ui, &format!("Without a key, Claude Code uses the Microsoft account of the Azure CLI. {}", web::KEEPER), look.soft);
        ui.add_space(8.0);
        title(ui, look, "Claude Code");
        enter |= field(ui, look, Field { label: "Deployment of a Claude model", id: "claude", hint: "Empty: it keeps your own account", hidden: false }, &mut joining.claude, free);
        if !joining.claude.trim().is_empty() {
            enter |= field(ui, look, Field { label: "A smaller one for quick steps", id: "small", hint: "Empty: the same", hidden: false }, &mut joining.small, free);
        }
        title(ui, look, "GitHub Copilot");
        enter |= field(ui, look, Field { label: "Deployment", id: "copilot", hint: "Empty: it keeps your own account", hidden: false }, &mut joining.copilot, free);
        if !joining.copilot.trim().is_empty() {
            enter |= field(ui, look, Field { label: "Which model that is", id: "behind", hint: "Such as gpt-5.4. Empty: its name says so", hidden: false }, &mut joining.behind, free);
        }
    });
    if let Some(why) = &joining.trouble {
        trouble(ui, look, why);
    }
    let ready = free && !joining.resource.trim().is_empty() && !(joining.claude.trim().is_empty() && joining.copilot.trim().is_empty());
    let connect = |joining: &Joining| -> Action {
        let joining = joining.clone();
        Box::new(move |app, ctx| app.join_foundry(ctx, joining))
    };
    if enter && ready {
        return Reaction::Do(connect(joining));
    }
    let label = match () {
        () if joining.busy => "Checking…",
        () if there => "Save",
        () => "Connect",
    };
    let part: Action = Box::new(|app, ctx| app.part_from_foundry(ctx));
    buttons(ui, Some((label, ready, connect(joining))), "Cancel", if there { vec![("Disconnect", Kind::Plain, part)] } else { vec![] })
}
