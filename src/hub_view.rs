//! The sheet that connects GitHub with the SSH key of this computer.

use eframe::egui::{Align, Id, Key as Press, Label, Layout, Margin, OpenUrl, RichText, Sense, Stroke, TextEdit, Ui, vec2};

use crate::app::{App, Dialog};
use crate::deploy_view::{Reaction, body, buttons, heading, small};
use crate::hub::{Hub, Joining, Key};
use crate::services_view::choice;
use crate::theme::{self, Kind, Look, button, describe};
use crate::view::{Action, quiet, row};

pub fn sheet(app: &App, ui: &mut Ui, look: &Look, joining: &mut Joining) -> Reaction {
    heading(ui, look, "Connect GitHub", "Git copies, pushes and pulls over SSH with the key of this computer, so nobody has to sign in. This works with github.com and with GitHub Enterprise.");
    ui.add_space(12.0);
    if app.settings.hubs.is_empty() || joining.adding { form(ui, look, joining) } else { connected(app, ui, look, joining) }
}

/// Those that are connected already.
fn connected(app: &App, ui: &mut Ui, look: &Look, joining: &mut Joining) -> Reaction {
    let mut out = Reaction::Nothing;
    body(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for hub in &app.settings.hubs {
            let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
            ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
            let text = format!("Connected as {}", hub.account);
            describe(&response, false, &format!("{}: {text}", hub.host));
            let mut right = row(ui, line, Layout::right_to_left(Align::Center));
            let response = right.push_id(Id::unique(("hub", &hub.host)), |ui| button(ui, "Disconnect", Kind::Plain)).inner;
            describe(&response, false, &format!("Disconnect {}", hub.host));
            if response.clicked() {
                let host = hub.host.clone();
                out = Reaction::Do(Box::new(move |app, ctx| app.part_from(ctx, &host)));
            }
            let wide = (right.min_rect().left() - line.left() - 12.0).max(0.0);
            let p = ui.painter();
            theme::write(p, line.left_center() - vec2(0.0, 9.0), &hub.host, theme::strong(14.0), look.text, wide);
            p.circle_filled(line.left_center() + vec2(3.5, 10.0), 3.0, look.code.string);
            theme::write(p, line.left_center() + vec2(13.0, 10.0), &text, theme::body(12.5), look.soft, wide - 13.0);
        }
        if choice(ui, look, "Add a Server…", "Such as the GitHub Enterprise of your company", "") {
            joining.adding = true;
            joining.host.clear();
        }
        ui.add_space(12.0);
        let text = "Projects that have a web address from one of these servers go over SSH as well. Their own settings stay as they are.";
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
    });
    match buttons(ui, None, "Done", vec![]) {
        Reaction::Nothing => out,
        other => other,
    }
}

fn form(ui: &mut Ui, look: &Look, joining: &mut Joining) -> Reaction {
    let mut out = Reaction::Nothing;
    let mut enter = false;
    body(ui, |ui| {
        small(ui, "Server", look.soft);
        ui.add_space(2.0);
        let hint = RichText::new("github.com, or the address of your GitHub Enterprise").color(look.soft);
        let input = TextEdit::singleline(&mut joining.host).id(Id::unique("github server")).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
        let input = ui.add_enabled(!joining.busy, input.desired_width(f32::INFINITY));
        enter = input.lost_focus() && ui.input(|i| i.key_pressed(Press::Enter));
        if !enter && !joining.busy && ui.memory(|m| m.focused().is_none()) {
            input.request_focus();
        }
        if let Some(trouble) = &joining.trouble {
            ui.add_space(8.0);
            for (i, part) in trouble.split("\n\n").enumerate() {
                // First what it means, then what `ssh` said about it.
                let text = RichText::new(part);
                ui.add(Label::new(if i == 0 { text.font(theme::body(13.5)).color(look.danger) } else { text.font(theme::code(12.0)).color(look.soft) }).wrap());
            }
        }
        ui.add_space(16.0);
        ui.label(RichText::new("The key of this computer").font(theme::strong(14.0)).color(look.text));
        ui.add_space(3.0);
        let text = if joining.keys.is_empty() {
            "There is none yet. A key has two halves: the private one stays on this computer, and GitHub gets the public one."
        } else {
            "GitHub has to know one of these. If it doesn't yet: copy the key, open the page, choose New SSH key there, and paste it. Only the public half is copied."
        };
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
        ui.add_space(10.0);
        if joining.keys.is_empty() {
            if ui.add_enabled_ui(!joining.busy, |ui| button(ui, "Make a Key…", Kind::Plain)).inner.clicked() {
                let joining = joining.clone();
                out = Reaction::Do(Box::new(move |app, ctx| app.make_key(ctx, joining)));
            }
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for key in &joining.keys {
            if let Some(action) = line(ui, look, key, joining) {
                out = Reaction::Do(action);
            }
        }
        let (end, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(end.x_range(), end.top(), Stroke::new(1.0, look.line));
        ui.add_space(8.0);
        let page = Hub::read(&joining.host).map(|h| h.page_for_keys());
        ui.add_enabled_ui(page.is_ok(), |ui| {
            let page = page.unwrap_or_default();
            if quiet(ui, look, "Open the Page for Keys").on_hover_text(&page).clicked() {
                ui.ctx().open_url(OpenUrl::new_tab(&page));
            }
        });
    });
    if !matches!(out, Reaction::Nothing) {
        return out;
    }
    let ready = !joining.busy && !joining.host.trim().is_empty();
    let connect = |joining: &Joining| -> Action {
        let joining = joining.clone();
        Box::new(move |app, ctx| app.join_github(ctx, joining))
    };
    if enter && ready {
        return Reaction::Do(connect(joining));
    }
    buttons(ui, Some((if joining.busy { "Connecting…" } else { "Connect" }, ready, connect(joining))), "Cancel", vec![])
}

fn line(ui: &mut Ui, look: &Look, key: &Key, joining: &Joining) -> Option<Action> {
    let mut out: Option<Action> = None;
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
    describe(&response, false, &format!("{}, {}", key.name, key.kind));
    let mut right = row(ui, line, Layout::right_to_left(Align::Center));
    let response = right.push_id(Id::unique(("key", &key.name)), |ui| quiet(ui, look, "Copy")).inner;
    describe(&response, false, &format!("Copy {}", key.name));
    if response.clicked() {
        ui.ctx().copy_text(key.line.clone());
        let joining = joining.clone();
        out = Some(Box::new(move |app, ctx| {
            app.dialog = Some(Dialog::Github(joining));
            app.tell(ctx, "The public half of your key is copied. Paste it on GitHub");
        }));
    }
    let wide = (right.min_rect().left() - line.left() - 12.0).max(0.0);
    let end = theme::write(ui.painter(), line.left_center(), &key.name, theme::code(13.0), look.text, wide * 0.7);
    theme::write(ui.painter(), eframe::egui::pos2(end + 12.0, line.center().y), key.kind, theme::body(12.5), look.soft, (line.left() + wide - end - 12.0).max(0.0));
    out
}
