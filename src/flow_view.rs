//! The sheet that shows what left this computer.

use chrono::{DateTime, Local, NaiveDate};
use dataflow::Entry;
use eframe::egui::{Rect, ScrollArea, Sense, Stroke, Ui, vec2};

use crate::app::App;
use crate::deploy_view::{Reaction, buttons, heading, small};
use crate::explorer_view::how_large;
use crate::team::together;
use crate::theme::{self, Kind, Look};

/// The day and the time of an entry, as people write them.
fn when(entry: &Entry) -> Option<(NaiveDate, String)> {
    let time = DateTime::parse_from_rfc3339(&entry.when).ok()?.with_timezone(&Local);
    Some((time.date_naive(), time.format("%-I:%M %p").to_string()))
}

pub fn day(date: NaiveDate, today: NaiveDate) -> String {
    match (today - date).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => date.format("%A, %B %-d, %Y").to_string(),
    }
}

/// What it was, in one line.
fn what(entry: &Entry) -> String {
    let short: Vec<&str> = entry.what.iter().map(String::as_str).take(2).collect();
    match entry.count.saturating_sub(short.len()) {
        0 => together(&short),
        more => format!("{} and {more} more", short.join(", ")),
    }
}

/// Everything else worth knowing about it.
fn more(entry: &Entry) -> String {
    let mut parts = Vec::new();
    if !entry.project.is_empty() {
        parts.push(format!("from {}", entry.project));
    }
    if entry.size > 0 {
        parts.push(how_large(entry.size));
    }
    if !entry.left_out.is_empty() {
        let left: Vec<String> = entry.left_out.iter().map(|(what, n)| if *n == 1 { what.clone() } else { format!("{what} ({n} times)") }).collect();
        parts.push(format!("left out {}", left.join(", ")));
    }
    parts.join(", ")
}

pub fn sheet(app: &App, ui: &mut Ui, look: &Look, entries: &[Entry]) -> Reaction {
    heading(ui, look, "What Left This Computer", "Chevron writes down where files and messages went and what they were called, but not what was in them. Downloads from a server are in the list, too.");
    ui.add_space(12.0);
    if entries.is_empty() {
        small(ui, "Nothing so far.", look.soft);
    }
    let tall = (ui.ctx().content_rect().height() - 270.0).clamp(60.0, 380.0);
    ScrollArea::vertical().id_salt("left").max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let today = Local::now().date_naive();
        let mut last = None;
        for entry in entries {
            let Some((date, time)) = when(entry) else { continue };
            if last.replace(date) != Some(date) {
                ui.add_space(10.0);
                small(ui, &day(date, today), look.soft);
                ui.add_space(4.0);
            }
            row(ui, look, entry, &time);
        }
    });
    let folder = app.flow.journal().map(|j| j.folder.to_string_lossy().into_owned()).filter(|_| !entries.is_empty());
    let others = folder.map(|folder| ("Show the Files", Kind::Plain, Box::new(move |app: &mut App, ctx: &_| app.reveal(ctx, &folder)) as crate::view::Action));
    buttons(ui, None, "Done", others.into_iter().collect())
}

fn row(ui: &mut Ui, look: &Look, entry: &Entry, time: &str) {
    const TIME: f32 = 74.0;
    let wide = ui.available_width() - 8.0;
    let (body, soft) = (theme::body(13.5), theme::body(12.0));
    let p = ui.painter().clone();
    let texts = [
        (entry.to.clone(), theme::strong(13.5), look.text),
        (what(entry), body.clone(), look.text),
        match &entry.refused {
            Some(why) => (format!("Stayed here. {why}"), soft, look.danger),
            None => (more(entry), soft, look.soft),
        },
    ];
    let texts: Vec<_> = texts.into_iter().filter(|t| !t.0.is_empty()).map(|(text, font, colour)| (theme::set(&p, &text, font, colour, (wide - TIME).max(40.0)), colour)).collect();
    let tall = texts.iter().map(|t| t.0.size().y + 1.0).sum::<f32>() + 14.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    let said = format!("{time}, {}: {}{}", entry.to, what(entry), if entry.refused.is_some() { ", stayed here" } else { "" });
    response.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Label, true, &said));
    if !ui.is_rect_visible(rect) {
        return;
    }
    p.hline(Rect::from_min_size(rect.min, vec2(wide, tall)).x_range(), rect.top(), Stroke::new(1.0, look.line));
    let mut at = rect.min + vec2(0.0, 7.0);
    let clock = theme::set(&p, time, body, look.soft, TIME);
    p.galley(at, clock, look.soft);
    at.x += TIME;
    for (text, colour) in texts {
        let step = text.size().y + 1.0;
        p.galley(at, text, colour);
        at.y += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn an_entry_reads_like_a_sentence() {
        let mut entry = Entry {
            when: "2026-12-23T21:40:05-08:00".into(),
            kind: dataflow::Kind::Agent,
            to: "Claude Code".into(),
            project: "Flu".into(),
            what: vec!["a.R".into(), "b.R".into(), "c.R".into()],
            count: 400,
            size: 1300,
            left_out: BTreeMap::from([("a date of birth".into(), 2)]),
            refused: None,
        };
        assert_eq!(what(&entry), "a.R, b.R and 398 more");
        assert_eq!(more(&entry), format!("from Flu, {}, left out a date of birth (2 times)", how_large(1300)));
        entry.what.truncate(2);
        entry.count = 2;
        assert_eq!(what(&entry), "a.R and b.R");
        assert!(when(&entry).is_some());
        let date = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        assert_eq!((day(date(23), date(23)), day(date(22), date(23)), day(date(21), date(23))), ("Today".into(), "Yesterday".into(), "Monday, December 21, 2026".to_owned()));
    }
}
