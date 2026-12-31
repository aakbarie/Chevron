//! The sheets for upload and download.

use std::collections::HashSet;

use eframe::egui::{Label, Margin, Rect, RichText, Sense, TextEdit, Ui, WidgetInfo, vec2};

use crate::app::{App, Dialog};
use crate::deploy_view::{Reaction, body, buttons, heading, small};
use crate::explorer::name_of;
use crate::explorer_view::how_large;
use crate::memory_view::plural;
use crate::theme::{self, Kind, Look};
use crate::transfer::{Arrived, Progress, Taken, Upload};
use crate::view::Action;

/// So many names of one kind are enough to see what it is about.
const SHOWN: usize = 100;

fn paragraph(ui: &mut Ui, text: &str, colour: eframe::egui::Color32) {
    ui.add(Label::new(RichText::new(text).color(colour)).wrap());
}

fn list(ui: &mut Ui, look: &Look, title: &str, lines: impl ExactSizeIterator<Item = String>) {
    let count = lines.len();
    if count == 0 {
        return;
    }
    ui.add_space(14.0);
    ui.label(RichText::new(title).font(theme::strong(13.5)));
    ui.add_space(4.0);
    for line in lines.take(SHOWN) {
        ui.add(Label::new(RichText::new(line).font(theme::code(12.5))).wrap());
        ui.add_space(3.0);
    }
    if count > SHOWN {
        small(ui, &format!("and {} more", count - SHOWN), look.soft);
    }
}

fn reasons(left: &[(String, String)]) -> impl ExactSizeIterator<Item = String> {
    left.iter().map(|(name, why)| format!("{name}: {why}"))
}

/// What would go to the server, and where to.
pub fn upload(ui: &mut Ui, look: &Look, upload: &mut Upload) -> Reaction {
    let host = upload.place.machine.host().unwrap_or_default().to_owned();
    let project = name_of(&upload.place.root).to_owned();
    heading(ui, look, &format!("Upload to {host}"), "");
    let Some(pack) = &upload.pack else {
        ui.ctx().request_repaint_after_secs(0.1);
        paragraph(ui, "Looking at the files…", look.soft);
        return buttons(ui, None, "Cancel", vec![]);
    };
    let pack = match pack {
        Ok(pack) => pack.clone(),
        Err(why) => {
            paragraph(ui, why, look.danger);
            return buttons(ui, None, "Cancel", vec![]);
        }
    };
    let size = pack.files.iter().map(|f| f.1).sum();
    if pack.files.is_empty() {
        paragraph(ui, &format!("None of this can go to {host}."), look.danger);
    } else {
        let (go, them) = if pack.files.len() == 1 { ("goes", "it") } else { ("go", "them") };
        paragraph(ui, &format!("{} ({}) {go} to {project}. Everybody who may open that folder on {host} can see {them}.", plural(pack.files.len(), "file"), how_large(size)), look.soft);
    }
    let mut enter = false;
    body(ui, |ui| {
        if !pack.files.is_empty() {
            ui.add_space(14.0);
            let label = ui.label(RichText::new(format!("Folder in {project}")).font(theme::body(12.5)).color(look.soft)).id;
            ui.add_space(3.0);
            let hint = RichText::new("Not in a folder").color(look.soft);
            let field = TextEdit::singleline(&mut upload.folder).hint_text(hint).font(theme::body(15.0)).margin(Margin::symmetric(12, 9)).desired_width(f32::INFINITY);
            let input = ui.add(field).labelled_by(label);
            enter = input.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
        }
        if let Some(trouble) = &upload.trouble {
            ui.add_space(10.0);
            paragraph(ui, trouble, look.danger);
        }
        list(ui, look, "Already there", upload.taken.iter().cloned());
        list(ui, look, "May hold data", pack.data.iter().cloned());
        list(ui, look, "Stays here", reasons(&pack.left));
        // A set, because there can be thousands of files, and this is drawn again and again.
        let named: HashSet<&String> = pack.data.iter().chain(&upload.taken).collect();
        let others: Vec<&String> = pack.files.iter().map(|f| &f.0).filter(|n| !named.contains(n)).collect();
        list(ui, look, if pack.data.is_empty() { "Files" } else { "Other files" }, others.into_iter().cloned());
    });
    let go = |taken: Taken, upload: &Upload| -> Action {
        let upload = Box::new(upload.clone());
        Box::new(move |app, ctx| app.start_upload(ctx, upload, taken))
    };
    let ready = !pack.files.is_empty();
    if !upload.taken.is_empty() {
        return buttons(ui, Some(("Keep Both", ready, go(Taken::KeepBoth, upload))), "Cancel", vec![("Replace", Kind::Danger, go(Taken::Replace, upload))]);
    }
    if enter && ready {
        return Reaction::Do(go(Taken::Ask, upload));
    }
    let mut others: Vec<(&str, Kind, Action)> = Vec::new();
    if upload.dropped {
        let chosen = upload.chosen.clone();
        others.push(("Open Instead", Kind::Plain, Box::new(move |app, ctx| chosen.into_iter().for_each(|path| app.open_dropped(ctx, path)))));
    }
    buttons(ui, Some(("Upload", ready, go(Taken::Ask, upload))), "Cancel", others)
}

fn how_far(progress: &Progress) -> String {
    use std::sync::atomic::Ordering::Relaxed;
    let (done, total) = (progress.done.load(Relaxed), progress.total.load(Relaxed));
    if done == 0 { "Connecting…".into() } else { format!("{} of {}", how_large(done.min(total)), how_large(total)) }
}

/// In a few words, for the line at the bottom of the window.
pub fn in_short(app: &App) -> Option<String> {
    let transfer = app.transfers.running.as_ref()?;
    let verb = transfer.label.split(' ').next().unwrap_or_default();
    Some(format!("{verb}…  {:.0} %", transfer.progress.part() * 100.0))
}

/// Files on their way.
pub fn moving(app: &App, ui: &mut Ui, look: &Look) -> Reaction {
    let Some(transfer) = &app.transfers.running else { return Reaction::Close };
    ui.ctx().request_repaint_after_secs(0.1);
    heading(ui, look, &transfer.label, "");
    ui.add_space(16.0);
    let text = how_far(&transfer.progress);
    let (line, response) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(eframe::egui::Role::Label, true, &text));
    ui.painter().rect_filled(line, 1.5, look.line);
    ui.painter().rect_filled(Rect::from_min_size(line.min, vec2(line.width() * transfer.progress.part(), 3.0)), 1.5, look.accent);
    ui.add_space(8.0);
    small(ui, &text, look.soft);
    let stop: Action = Box::new(|app, _| {
        app.stop_transfer();
        app.dialog = Some(Dialog::Transfer);
    });
    buttons(ui, None, "Hide", vec![("Stop", Kind::Plain, stop)])
}

/// How it went.
pub fn arrived(ui: &mut Ui, look: &Look, arrived: &Arrived) -> Reaction {
    heading(ui, look, if arrived.show.is_some() { "Downloaded" } else { "Uploaded" }, "");
    paragraph(ui, &arrived.text, look.soft);
    if !arrived.left.is_empty() {
        body(ui, |ui| list(ui, look, if arrived.show.is_some() { "Not downloaded" } else { "Not uploaded" }, reasons(&arrived.left)));
    }
    let others = arrived.show.clone().map(|path| ("Show in Explorer", Kind::Plain, Box::new(move |app: &mut App, ctx: &_| app.reveal(ctx, &path)) as Action));
    buttons(ui, None, "Done", others.into_iter().collect())
}
