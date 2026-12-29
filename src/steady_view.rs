//! The sheet with the servers that Chevron stays connected to.

use eframe::egui::{Align, Id, Label, Layout, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{App, Dialog};
use crate::deploy_view::{Reaction, body, buttons, heading, small};
use crate::server::explain;
use crate::services_view::choice;
use crate::steady::State;
use crate::theme::{self, Look, describe};
use crate::view::{Action, quiet, row};

pub fn sheet(app: &App, ui: &mut Ui, look: &Look) -> Reaction {
    let mut out = Reaction::Nothing;
    heading(ui, look, "Connect Servers", "Chevron stays connected to the servers that you switch on. It uses this computer's own SSH, and installs nothing there.");
    ui.add_space(12.0);
    let hosts = app.known_servers();
    body(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for host in &hosts {
            if let Some(action) = server(app, ui, look, host) {
                out = Reaction::Do(action);
            }
        }
        if choice(ui, look, "Add a Server…", "You need its name, and an account there", "") {
            out = Reaction::Do(Box::new(|app, _| app.offer_folder_on(None)));
        }
        ui.add_space(12.0);
        let text = "Chevron connects when it starts, and again after a break. It asks for a password only then or when you click something here. With an SSH key, it doesn't have to ask at all.";
        ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft)).wrap());
    });
    match buttons(ui, None, "Done", vec![]) {
        Reaction::Nothing => out,
        other => other,
    }
}

/// An action after which this sheet is still there.
fn stay(act: impl FnOnce(&mut App, &eframe::egui::Context) + 'static) -> Action {
    Box::new(move |app, ctx| {
        act(app, ctx);
        app.dialog = Some(Dialog::Servers);
    })
}

fn server(app: &App, ui: &mut Ui, look: &Look, host: &str) -> Option<Action> {
    let mut out: Option<Action> = None;
    let on = app.stays_connected(host);
    let state = app.line(host).map(|l| &l.state);
    let folder = app.folder_on(host);
    let (text, colour) = match state {
        Some(State::On) => ("Connected".to_owned(), Some(look.code.string)),
        Some(State::Connecting) => ("Connecting…".to_owned(), Some(look.faint)),
        Some(State::Away(_)) => ("Can't be reached. Chevron tries again by itself".to_owned(), Some(look.faint)),
        Some(State::Needs(_)) => ("Needs you".to_owned(), Some(look.spark)),
        None if folder == "~" => ("Not connected".to_owned(), None),
        None => (folder, None),
    };
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, look.line));
    describe(&response, false, &format!("{host}: {text}"));
    if theme::switch(ui, pos2(line.right() - 19.0, line.center().y), on, &format!("Stay connected to {host}")).clicked() {
        let host = host.to_owned();
        out = Some(stay(move |app, ctx| app.stay_connected(ctx, &host, !on)));
    }
    let mut room = line;
    room.max.x -= 48.0;
    let mut right = row(ui, room, Layout::right_to_left(Align::Center));
    // Every line has the same button, so each needs a name of its own.
    right.push_id(Id::unique(("server", host)), |ui| match state {
        Some(State::Away(_) | State::Needs(_)) => {
            let response = quiet(ui, look, "Try Now");
            describe(&response, false, &format!("Try {host} now"));
            if response.clicked() {
                let host = host.to_owned();
                out = Some(stay(move |app, _| app.try_server(&host)));
            }
        }
        Some(State::Connecting) => {}
        _ => {
            let response = quiet(ui, look, "Open Folder…");
            describe(&response, false, &format!("Open a folder on {host}"));
            if response.clicked() {
                let host = host.to_owned();
                out = Some(Box::new(move |app, _| app.offer_folder_on(Some(host))));
            }
        }
    });
    let wide = (right.min_rect().left() - line.left() - 12.0).max(0.0);
    let p = ui.painter();
    theme::write(p, line.left_center() - vec2(0.0, 9.0), host, theme::strong(14.0), look.text, wide);
    let at = if colour.is_some() { 13.0 } else { 0.0 };
    if let Some(colour) = colour {
        p.circle_filled(line.left_center() + vec2(3.5, 10.0), 3.0, colour);
    }
    theme::write(p, line.left_center() + vec2(at, 10.0), &text, theme::body(12.5), look.soft, wide - at);
    if let Some(State::Away(why) | State::Needs(why)) = state {
        let why = explain(host, why);
        // The words of `ssh` are there for whoever points at it.
        let short = why.split("\n\n").next().unwrap_or_default();
        ui.scope(|ui| small(ui, short, look.soft)).response.on_hover_text(&why);
        ui.add_space(10.0);
    }
    out
}
