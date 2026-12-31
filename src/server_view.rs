//! The sheet that opens a folder on a server, and the questions that `ssh` asks on the way.

use eframe::egui::{Align, Color32, Context, Frame, Id, Key, Label, Layout, Margin, Modal, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::app::{App, Dialog};
use crate::deploy_view::{Reaction, buttons, heading, small};
use crate::server::{Door, Kind as Asks};
use crate::theme::{self, Kind, Look, button};
use crate::view::{Action, quiet};

fn field(ui: &mut Ui, look: &Look, id: &'static str, text: &mut String, hint: &str) -> eframe::egui::Response {
    let hint = RichText::new(hint.to_owned()).color(look.soft);
    let input = TextEdit::singleline(text).id(Id::unique(id)).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
    ui.add(input.desired_width(f32::INFINITY))
}

pub fn sheet(app: &mut App, ui: &mut Ui, look: &Look, door: &mut Door) -> Reaction {
    heading(ui, look, "Open a Folder on a Server", "Chevron connects with this computer's own SSH, so your keys and settings apply. Nothing is installed on the server.");
    ui.add_space(12.0);
    let mut enter = false;
    ui.add_enabled_ui(!door.going, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        small(ui, "Server", look.soft);
        let host = field(ui, look, "server name", &mut door.host, "name or user@name");
        let earlier: Vec<String> = app.settings.servers.iter().map(|s| s.host.clone()).chain(app.servers.names.iter().cloned()).collect();
        let mut names: Vec<String> = Vec::new();
        for name in earlier {
            if name != door.host && !names.contains(&name) {
                names.push(name);
            }
        }
        if !names.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                for name in names.into_iter().take(8) {
                    if quiet(ui, look, &name).clicked() {
                        door.folder = app.folder_on(&name);
                        door.host = name;
                        // This one has its own answer.
                        door.stay = None;
                    }
                }
            });
        }
        ui.add_space(6.0);
        small(ui, "Folder", look.soft);
        let folder = field(ui, look, "server folder", &mut door.folder, "~");
        ui.add_space(8.0);
        let stays = door.stay.unwrap_or_else(|| app.stays_connected(door.host.trim()));
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        theme::write(ui.painter(), line.left_center(), "Stay connected", theme::body(13.5), look.text, line.width() - 50.0);
        if theme::switch(ui, pos2(line.right() - 19.0, line.center().y), stays, "Stay connected").clicked() {
            door.stay = Some(!stays);
        }
        small(ui, "Chevron connects by itself when it starts, and again after a break. Projects that were open there come back.", look.soft);
        enter = (host.lost_focus() || folder.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
        if !enter && ui.memory(|m| m.focused().is_none()) {
            if door.host.is_empty() { host.request_focus() } else { folder.request_focus() }
        }
    });
    if let Some(trouble) = &door.trouble {
        ui.add_space(12.0);
        ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
            for (i, part) in trouble.split("\n\n").enumerate() {
                // First what it means, then what `ssh` said about it.
                let text = RichText::new(part);
                ui.label(if i == 0 { text.color(look.danger) } else { text.font(theme::code(12.0)).color(look.soft) });
            }
        });
    }
    let ready = !door.going && !door.host.trim().is_empty();
    let connect = |door: &Door| -> Action {
        let door = door.clone();
        Box::new(move |app, ctx| app.connect(ctx, door))
    };
    if enter && ready {
        return Reaction::Do(connect(door));
    }
    buttons(ui, Some((if door.going { "Connecting…" } else { "Connect" }, ready, connect(door))), "Cancel", vec![])
}

/// Where a new page goes if the open folder is on a server.
pub fn save_there(app: &mut App, ui: &mut Ui, look: &Look, id: u64, path: &mut String) -> Reaction {
    let host = app.host().unwrap_or_default().to_owned();
    heading(ui, look, "Save As", &format!("On {host}"));
    ui.add_space(10.0);
    let input = field(ui, look, "path on the server", path, "/folder/name.R");
    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if !enter && ui.memory(|m| m.focused().is_none()) {
        input.request_focus();
    }
    let typed = path.trim().to_owned();
    let ready = typed.starts_with('/') && !typed.ends_with('/');
    let save: Action = Box::new(move |app, ctx| app.save_there(ctx, id, typed));
    if enter && ready {
        return Reaction::Do(save);
    }
    let here: Action = Box::new(move |app, _| app.pick = Some(crate::app::Pick::SaveAs(id)));
    buttons(ui, Some(("Save", ready, save)), "Cancel", vec![("This Computer…", Kind::Plain, here)])
}

/// What `ssh` wants to know. It comes before everything else.
pub fn question(app: &mut App, ctx: &Context) {
    let long = app.servers.questions.first().is_some_and(|q| app.is_needed_again(&q.process));
    let Some(asked) = app.servers.questions.first_mut() else { return };
    let look = theme::look(ctx);
    let mut out: Option<Option<String>> = None;
    let shadow = ctx.global_style().visuals.window_shadow;
    let frame = Frame::NONE.fill(look.card).stroke(Stroke::new(1.0, look.line)).corner_radius(16.0).inner_margin(24.0).shadow(shadow);
    let dimmed = Color32::from_black_alpha(if ctx.theme() == eframe::egui::Theme::Dark { 130 } else { 60 });
    let response = Modal::new(Id::unique("question")).frame(frame).backdrop_color(dimmed).show(ctx, |ui| {
        ui.set_width(440.0f32.min(ctx.content_rect().width() - 80.0).max(0.0));
        let said = asked.text.to_lowercase();
        let (title, about, yes) = match asked.kind {
            Asks::Stranger => ("Do You Trust This Server?", "This computer has not connected to it before. Compare the fingerprint with the one that the people who run the server give you.", "Trust and Connect"),
            Asks::Agree => ("Allow This?", "", "Allow"),
            Asks::Secret if said.contains("again") && asked.is_for_new_key() => ("Repeat the Passphrase", "", "Continue"),
            Asks::Secret if asked.is_for_new_key() => ("Choose a Passphrase", "It protects the new key if somebody gets hold of this computer. You can leave it empty.", "Continue"),
            Asks::Secret if said.contains("passphrase") => ("Passphrase for Your Key", "", "Continue"),
            Asks::Secret if said.contains("password") => ("Your Password on the Server", "", "Continue"),
            Asks::Secret => ("The Server Asks", "", "Continue"),
        };
        heading(ui, look, title, about);
        ui.add_space(6.0);
        // The words of the server are quoted, so that nobody takes them for Chevron's.
        Frame::NONE.fill(look.side).corner_radius(10.0).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                let text = if asked.kind == Asks::Stranger { asked.text.split("\nAre you sure").next().unwrap_or_default() } else { &asked.text };
                ui.add(Label::new(RichText::new(text).font(theme::code(12.5))).wrap());
            });
        });
        let mut answer = String::from("yes");
        let mut enter = false;
        if asked.kind == Asks::Secret {
            ui.add_space(10.0);
            let input = TextEdit::singleline(&mut asked.typed).id(Id::unique("answer")).password(true).font(theme::body(15.0)).margin(Margin::symmetric(12, 9));
            let input = ui.add(input.desired_width(f32::INFINITY));
            enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if std::mem::take(&mut asked.fresh) || !enter && ui.memory(|m| m.focused().is_none()) {
                input.request_focus();
            }
            if asked.again {
                ui.add_space(4.0);
                small(ui, "That was not right. Try again.", look.danger);
            }
            if asked.lasts() {
                ui.add_space(8.0);
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                let label = if long { "Remember it until Chevron is closed" } else { "Remember it until the folder is closed" };
                theme::write(ui.painter(), line.left_center(), label, theme::body(13.5), look.text, line.width() - 50.0);
                if theme::switch(ui, pos2(line.right() - 19.0, line.center().y), asked.keep, label).clicked() {
                    asked.keep ^= true;
                }
                small(ui, "It is never saved. Without this, Chevron asks for every connection it needs.", look.soft);
            }
            answer.clone_from(&asked.typed);
        }
        let ready = asked.kind != Asks::Secret || !asked.typed.is_empty() || asked.is_for_new_key();
        ui.add_space(18.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
            if ui.add_enabled_ui(ready, |ui| button(ui, yes, Kind::Main)).inner.clicked() || enter && ready {
                out = Some(Some(answer));
            }
            if button(ui, "Cancel", Kind::Plain).clicked() {
                out = Some(None);
            }
        });
    });
    if out.is_none() && response.should_close() {
        out = Some(None);
    }
    if let Some(answer) = out {
        // What was typed stays nowhere, also not in the undo of the text box.
        ctx.data_mut(|d| d.remove::<eframe::egui::text_edit::TextEditState>(Id::unique("answer")));
        app.answer_ssh(answer);
        ctx.request_repaint();
    }
}

/// Whether a dialog has to wait for an answer.
pub fn asks(app: &App) -> bool {
    !app.servers.questions.is_empty() && !matches!(app.dialog, Some(Dialog::Quit))
}
