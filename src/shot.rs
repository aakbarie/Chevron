//! Screenshots of the real window for acceptance testing (`--features shot`).
//!
//! `CHEVRON_SHOTS=<folder>` walks through the scenes below, saves a picture of each and quits.
//! Nothing is written except the pictures: the scenes only change documents in memory.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{Context, Id, vec2};

use crate::agent::{self, Agent, Message, Planned};
use crate::app::{App, Command, Dialog, Palette, Pick};
use crate::terminal::Terminal;
use crate::board::Idea;
use crate::connect::{Client, Computer, Link, State};
use crate::deploy::{self, Trouble};
use crate::explorer::Which;
use crate::git::Look;
use crate::help::{self, Tongue};
use crate::history;
use crate::integrations;
use crate::machine::Machine;
use crate::maps;
use crate::mail::{Answer, Letter, What};
use crate::oauth;
use crate::planner::Wish;
use crate::project::{Draft, Kind};
use crate::running::Starting;
use crate::server::{Door, Question, Spot};
use crate::session::{Code, Language, Output, recording};
use crate::source::{Account, Place, Service};

type Step = fn(&mut App, &Context);

/// A name, what to do, and how many seconds to wait before the picture.
const SCENES: &[(&str, Step, f64)] = &[
    ("01-welcome", |app, ctx| {
        app.settings.recent = vec![folder(), join(&folder(), "src"), join(&folder(), "scripts")];
        demo();
        app.settings.home = Some(in_demo(""));
        app.look_for_projects(ctx);
        app.run(ctx, Command::LightAppearance);
    }, 0.8),
    ("02-dialling", |app, ctx| app.open_folder(ctx, folder()), 0.6),
    ("03-ring-open", |_, _| {}, 0.1),
    ("04-folder", |_, _| {}, 1.2),
    ("05-working", |app, ctx| {
        app.busy += 1;
        app.open(ctx, join(&join(&folder(), "src"), "fx.rs"));
    }, 0.9),
    ("06-editing", |app, ctx| {
        app.busy -= 1;
        let src = join(&folder(), "src");
        app.toggle_folder(ctx, src.clone());
        app.open(ctx, join(&src, "editing.rs"));
    }, 1.5),
    ("07-unsaved", |app, _| {
        if let Some(doc) = app.active_doc() {
            doc.text.insert_str(0, "// An unsaved change\n");
            doc.touch();
            doc.jump = Some(400..400);
        }
    }, 0.6),
    ("08-find", |app, ctx| {
        app.run(ctx, Command::Find);
        app.find.as_mut().unwrap().query.text = "text".into();
        app.update_find();
        for _ in 0..3 {
            app.find_step(true);
        }
    }, 0.6),
    ("09-commands", |app, ctx| app.run(ctx, Command::Commands), 0.6),
    ("10-go-to-file", |app, ctx| {
        app.run(ctx, Command::GoToFile);
        app.palette = Some(Palette { query: "ed".into(), selected: 1, fresh: true });
    }, 1.0),
    ("11-close-unsaved", |app, _| {
        app.palette = None;
        let id = app.active.unwrap();
        app.close(id);
    }, 0.6),
    ("12-conflict", |app, _| app.dialog = Some(Dialog::Conflict(app.active.unwrap())), 0.4),
    ("13-new-file", |app, _| app.dialog = Some(Dialog::Create { machine: Machine::Local, parent: folder(), folder: false, name: "report.py".into() }), 0.4),
    ("14-error", |app, ctx| {
        app.dialog = None;
        app.find = None;
        app.open(ctx, join(&folder(), "missing.txt"));
    }, 0.6),
    ("15-markdown", |app, ctx| {
        app.notice = None;
        app.open(ctx, join(&folder(), "README.md"));
    }, 0.8),
    // The agent below is pretend. Its changes are only shown, never accepted.
    ("16-agent-new-task", |app, ctx| {
        app.agents.connected = Agent::ALL.to_vec();
        app.agents.draft = "Make the ring dial a little slower, and note it in the docs".into();
        app.run(ctx, Command::AskAgent);
        app.open(ctx, join(&join(&folder(), "src"), "fx.rs"));
    }, 0.8),
    ("17-agent-working", |app, ctx| {
        app.ask(ctx);
        app.hear(ctx, 1, Message::Say("I'll look at how the ring is timed first.".into()));
        app.hear(ctx, 1, Message::Step("Read src/fx.rs".into()));
        app.hear(ctx, 1, Message::Step("Searched for LOCK_TIME".into()));
    }, 0.9),
    ("18-agent-proposes", |app, ctx| {
        let file = std::fs::read_to_string(join(&join(&folder(), "src"), "fx.rs")).unwrap();
        let slower = file
            .replace("const LOCK_TIME: f32 = 0.1;", "/// Slow enough to see each mark light up.\nconst LOCK_TIME: f32 = 0.14;")
            .replace("const HOLD_TIME: f32 = 0.25;", "const HOLD_TIME: f32 = 0.3;");
        propose(app, ctx, "src/fx.rs", &slower);
        propose(app, ctx, "docs/ring.md", "# The ring\n\nEach mark takes 0.14 seconds to light up.\n");
        app.hear(ctx, 1, Message::Say("Each mark now takes 0.14 seconds instead of 0.1, and the open ring stays a moment longer.".into()));
        app.hear(ctx, 1, Message::Done);
    }, 0.9),
    ("19-review", |app, ctx| app.run(ctx, Command::ReviewChanges), 0.8),
    ("20-dark-review", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("21-dark-second-task", |app, ctx| {
        app.review = None;
        app.agents.current = None;
        app.agents.chosen = 1;
        app.agents.draft = "Explain the find bar".into();
        app.ask(ctx);
    }, 0.6),
    ("22-dark-markdown", |app, ctx| app.open(ctx, join(&folder(), "README.md")), 0.6),
    ("23-dark-commands", |app, ctx| app.run(ctx, Command::Commands), 0.6),
    // The programs offered here are the ones on this computer. None of them is started.
    ("24-r-start", |app, ctx| {
        app.palette = None;
        app.agents = Default::default();
        app.run(ctx, Command::LightAppearance);
        app.open(ctx, join(&folder(), recording::FILE));
    }, 0.8),
    ("25-r-asks-first", |app, ctx| app.run(ctx, Command::RunStatement), 0.8),
    // From here on a recorded R session is played back.
    ("26-r-results", |app, ctx| {
        app.dialog = None;
        let again = ctx.clone();
        app.sessions.push(recording::play(folder(), move || again.request_repaint()));
        app.active_doc().unwrap().jump = Some(0..0);
        app.results.shown = true;
    }, 0.4),
    ("27-r-table", |app, ctx| {
        for _ in 0..4 {
            app.run(ctx, Command::RunStatement);
            // The page would do this between two key presses.
            let doc = app.active_doc().unwrap();
            doc.cursor = doc.jump.clone().unwrap();
        }
    }, 1.0),
    ("28-r-plot", |app, _| {
        let doc = app.active_doc().unwrap();
        let find = |what: &str| doc.text[..doc.text.find(what).unwrap()].chars().count();
        doc.jump = Some(find("plot(")..find("\n\nmean"));
        doc.focus = true;
    }, 0.4),
    ("29-r-plot-done", |app, ctx| app.run(ctx, Command::RunStatement), 1.2),
    ("30-r-plot-large", |app, _| {
        let picture = app.sessions[0].runs.iter().flat_map(|r| &r.output).find_map(|o| match o {
            Output::Picture(p) => Some((p.image.clone(), p.texture.clone()?)),
            _ => None,
        });
        app.results.enlarged = picture;
    }, 0.6),
    ("31-r-error", |app, ctx| {
        app.results.enlarged = None;
        for line in ["mean(cars$price)", "stop(\"no such column\")", "x <- (1 +* 2)"] {
            app.results.prompt = line.into();
            app.run_prompt(ctx);
        }
    }, 1.2),
    ("32-r-typing-mistake", |app, ctx| {
        app.results.prompt = "x <- (1 +* 2)".into();
        app.run_prompt(ctx);
    }, 0.8),
    ("33-dark-r", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("34-python-missing", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.offer(Starting { language: Language::Python, programs: Vec::new(), chosen: 0, host: None, typed: String::new(), code: Vec::new() });
    }, 0.6),
    ("35-choose-version", |app, _| {
        app.dialog = None;
        let programs = [r"C:\Projects\weather\.venv\Scripts\python.exe", r"C:\Program Files\Python314\python.exe"].map(Into::into).to_vec();
        app.offer(Starting { language: Language::Python, programs, chosen: 0, host: None, typed: String::new(), code: Vec::new() });
    }, 0.6),
    ("36-small-r", |app, ctx| {
        app.dialog = None;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 1.2),
    ("37-small-window", |app, ctx| {
        app.results.shown = false;
        app.open(ctx, join(&join(&folder(), "src"), "fx.rs"));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 1.2),
    ("38-small-welcome", |app, ctx| {
        for doc in std::mem::take(&mut app.docs) {
            app.caches.remove(&doc.id);
        }
        app.active = None;
        app.workspace = None;
        app.agents = Default::default();
        app.run(ctx, Command::LightAppearance);
    }, 0.8),
    // Memory Alpha, with made-up projects.
    ("40-memory-off", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        demo();
        app.settings.home = Some(in_demo(""));
        app.settings.recent = ["Air Quality", "Station Map", "Weather Station"].map(|p| in_demo(p)).to_vec();
        app.open_folder(ctx, in_demo("Rain Forecast"));
        app.run(ctx, Command::ShowMemory);
    }, 3.0),
    ("41-memory-offer", |app, ctx| app.show_memory(ctx), 0.6),
    ("42-memory", |app, ctx| app.turn_on_memory(ctx, in_demo("Notes")), 1.6),
    ("43-memory-search", |app, _| app.memory.query = "stations report twice".into(), 0.8),
    ("44-memory-tag", |app, _| app.memory.query = "#data-quality".into(), 0.8),
    ("45-note", |app, ctx| app.open_at(ctx, join(&in_demo("Notes"), "Cleaning station data.md"), None), 0.8),
    ("46-note-linked", |app, ctx| app.open_at(ctx, join(&in_demo("Notes"), "Station rules.md"), Some(usize::MAX)), 0.8),
    // Only in memory, like every other change here.
    ("46-note-names", |app, ctx| {
        let doc = app.active_doc().unwrap();
        doc.text.push_str("\nCompare with [[a");
        doc.touch();
        let end = doc.text.chars().count();
        doc.cursor = end..end;
        doc.jump = Some(end..end);
        doc.focus = true;
        crate::editor::offer_names(ctx, doc);
    }, 0.5),
    // Markdown as a finished page.
    ("46a-page-read", |app, ctx| {
        app.settings.show_agents = false;
        let page = in_demo("Rain Forecast/docs/How the forecast works.md");
        let picture = in_demo("Rain Forecast/docs/rain by hour.png");
        let write = |path: &str, bytes: &[u8]| std::fs::create_dir_all(std::path::Path::new(path).parent().expect("a folder")).and_then(|()| std::fs::write(path, bytes));
        write(&picture, include_bytes!("../assets/run/samples/plot.png")).expect("the demo can be written");
        write(&page, PAGE.as_bytes()).expect("the demo can be written");
        app.open_at(ctx, page, None);
    }, 1.6),
    ("46b-page-further-down", |app, _| {
        let doc = app.active_doc().unwrap();
        let at = doc.text[..doc.text.find("## What the parts mean").unwrap()].chars().count();
        let id = doc.id;
        doc.jump = Some(at..at);
        app.shown.get_mut(&id).unwrap().goal = [Some((app.shown[&id].blocks.iter().position(|b| b.name.as_deref() == Some("what-the-parts-mean")).unwrap(), false)); 2];
    }, 1.2),
    ("46c-page-end", |app, _| {
        let id = app.active.unwrap();
        let last = app.shown[&id].blocks.len() - 1;
        app.shown.get_mut(&id).unwrap().goal = [Some((last, false)); 2];
    }, 1.2),
    ("46d-dark-page", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        let id = app.active.unwrap();
        app.shown.get_mut(&id).unwrap().goal = [Some((9, false)); 2];
    }, 1.2),
    ("46e-page-write", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        let id = app.active.unwrap();
        app.shown.get_mut(&id).unwrap().goal = [Some((0, false)); 2];
        app.run(ctx, Command::ReadOrWrite);
    }, 1.0),
    ("46f-page-write-and-read", |app, ctx| {
        app.run(ctx, Command::Beside);
        let doc = app.active_doc().unwrap();
        let at = doc.text[..doc.text.find("The forecast looks at").unwrap()].chars().count();
        doc.jump = Some(at..at);
    }, 1.2),
    ("46g-page-find", |app, ctx| {
        app.run(ctx, Command::Beside);
        app.run(ctx, Command::ReadOrWrite);
        app.run(ctx, Command::Find);
        app.find.as_mut().unwrap().query.text = "station".into();
        app.find_step(true);
        app.find_step(true);
    }, 1.0),
    ("46h-page-in-a-small-window", |app, ctx| {
        app.find = None;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(560.0, 620.0)));
    }, 1.2),
    ("46i-page-in-the-explorer", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.show_explorer(ctx);
        app.browse(ctx, Which::Page, in_demo("Rain Forecast/docs"));
    }, 1.2),
    ("46i-page-in-the-explorer-selected", |app, _| {
        let row = (0..app.explorer.rows.len()).find(|r| app.explorer.item(*r).is_some_and(|i| i.name.ends_with(".md"))).unwrap_or(0);
        app.explorer.select(row, false, false);
        app.explorer.previewing = true;
    }, 1.4),
    ("46j-answer-of-an-agent", |app, ctx| {
        app.explorer.previewing = false;
        app.front();
        app.settings.show_agents = true;
        app.agents.connected = Agent::ALL.to_vec();
        app.agents.draft = "Why does the forecast leave out some stations?".into();
        app.ask(ctx);
        let task = app.agents.tasks.last_mut().unwrap();
        task.entries.push(crate::agent::Entry::Agent(ANSWER.into()));
    }, 1.4),
    ("47-memory-agent", |app, ctx| {
        app.agents.tasks.pop();
        app.agents.current = None;
        app.open(ctx, join(&in_demo("Rain Forecast"), "forecast.py"));
        app.agents.connected = Agent::ALL.to_vec();
        app.settings.show_agents = true;
        app.agents.draft = "Load the station readings and drop the duplicates".into();
        app.ask(ctx);
    }, 1.0),
    ("48-memory-agent-text", |app, ctx| {
        let id = app.agents.current.unwrap();
        ctx.data_mut(|d| d.insert_temp(Id::unique(("shared", (id, 1usize), 0usize)), true));
        app.hear(ctx, id, Message::Say("In Weather Station you kept the first of two readings around midnight. I'll do the same here.".into()));
        app.hear(ctx, id, Message::Done);
    }, 1.0),
    ("49-keep-as-note", |app, ctx| {
        let project = "Keep the first of two readings around midnight.";
        app.offer_note(ctx, "Midnight readings".into(), project.into());
    }, 0.8),
    ("50-dark-memory", |app, ctx| {
        app.dialog = None;
        app.memory.query.clear();
        app.let_agents_use(ctx, &in_demo("Air Quality"), false);
        app.run(ctx, Command::DarkAppearance);
        app.show_memory(ctx);
    }, 1.0),
    ("51-small-memory", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 1.2),
    ("52-projects", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        app.settings.show_agents = false;
        app.run(ctx, Command::ShowMemory);
        app.docs.clear();
        app.run(ctx, Command::CloseFolder);
        app.look_for_projects(ctx);
    }, 1.2),
    ("53-new-project", |app, _| app.dialog = Some(Dialog::Project(flu_season(Kind::R))), 0.8),
    ("54-new-project-made", |app, ctx| {
        app.dialog = None;
        app.create_project(ctx, flu_season(Kind::R));
    }, 1.6),
    ("55-switcher", |_, ctx| eframe::egui::Popup::open_id(ctx, Id::unique("project switcher").with("popup")), 0.8),
    ("56-name-taken", |app, ctx| {
        eframe::egui::Popup::close_all(ctx);
        app.dialog = Some(Dialog::Project(flu_season(Kind::Python)));
    }, 0.8),
    ("56a-new-project-from-github", |app, _| app.dialog = Some(Dialog::Project(Draft { address: "github.com/example/flu-report".into(), goal: "A first report for three clinics".into(), kind: Kind::Repository, ..Default::default() })), 0.8),
    ("56b-getting-from-github", |app, _| {
        let progress = crate::git::Progress::default();
        *progress.step.lock().unwrap() = "Receiving: 45%".into();
        // Nothing is on its way. This only looks like it.
        app.repo.copying = Some(crate::repo::Copying { from: crate::git::Repository::parse("github.com/example/flu-report", "").unwrap(), progress: Arc::new(progress) });
        app.dialog = Some(Dialog::Copying);
    }, 0.6),
    ("57-dark-new-project", |app, ctx| {
        app.repo.copying = None;
        app.dialog = Some(Dialog::Project(Draft::default()));
        app.run(ctx, Command::DarkAppearance);
    }, 0.8),
    ("58-links", |app, ctx| {
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        app.show_memory(ctx);
        app.memory.links = true;
    }, 1.0),
    ("59-map-pointing", |_, ctx| ctx.memory_mut(|m| m.request_focus(Id::unique(("star", 0usize)))), 0.6),
    ("60-search-nothing", |app, _| app.memory.query = "Vaccination calendar".into(), 0.8),
    ("61-small-new-project", |app, ctx| {
        app.dialog = Some(Dialog::Project(flu_season(Kind::Python)));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 1.2),
    ("62-clusters", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 940.0)));
        app.dialog = None;
        app.memory.links = false;
        app.memory.query.clear();
        app.settings.projects.extend(MANY.iter().map(|(name, _)| in_demo(name)));
        app.learn(ctx, None);
    }, 2.0),
    ("63-clusters-pointing", |app, ctx| {
        let star = app.memory.network.between.first().copied().unwrap_or(0);
        ctx.memory_mut(|m| m.request_focus(Id::unique(("star", star))));
    }, 0.6),
    ("64-dark-clusters", |app, ctx| {
        ctx.memory_mut(|m| m.stop_text_input());
        app.run(ctx, Command::DarkAppearance);
    }, 0.8),
    ("65-small-clusters", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 700.0)));
    }, 1.2),
    // ---- The explorer, and projects of a team
    ("70-explorer", |app, ctx| {
        demo();
        app.settings.animations = false;
        app.settings.show_agents = false;
        app.settings.home = Some(in_demo(""));
        app.settings.team = Some(in_demo("Team"));
        app.run(ctx, Command::LightAppearance);
        app.look_for_projects(ctx);
        app.open_folder(ctx, in_demo("Weather Station"));
        app.places = crate::places::usual();
    }, 1.0),
    ("70-explorer", |app, ctx| {
        app.explorer.folder = in_demo("");
        app.show_explorer(ctx);
        app.explorer.arriving = Some((vec!["Rain Forecast".into()], false));
    }, 0.9),
    ("71-explorer-preview", |app, ctx| {
        app.show_explorer(ctx);
        app.browse(ctx, Which::Page, in_demo("Weather Station"));
        app.explorer.arriving = Some((vec!["clean.py".into()], false));
        app.explorer.previewing = true;
    }, 0.9),
    ("72-explorer-search", |app, ctx| {
        app.explorer.previewing = false;
        app.browse(ctx, Which::Page, in_demo("").replace("Projects", ""));
        app.explorer.filter = "station".into();
        app.explorer.deep = true;
        app.look_again(ctx, Which::Page);
    }, 0.9),
    ("73-explorer-rename", |app, ctx| {
        app.browse(ctx, Which::Page, in_demo("Air Quality"));
        app.explorer.arriving = Some((vec!["compare.R".into()], true));
    }, 0.9),
    ("74-dark-explorer", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.explorer.renaming = None;
        app.browse(ctx, Which::Page, folder());
        app.explorer.arriving = Some((vec!["src".into(), "assets".into(), "README.md".into()], false));
        app.explorer.previewing = true;
    }, 0.9),
    ("75-dark-open-file", |app, ctx| {
        app.explorer.previewing = false;
        app.back();
        app.start_picking(ctx, Pick::File);
    }, 0.9),
    ("76-save-as", |app, ctx| {
        app.cancel_picking(ctx);
        app.run(ctx, Command::LightAppearance);
        app.run(ctx, Command::NewFile);
        app.start_picking(ctx, Pick::SaveAs(app.active.unwrap()));
    }, 0.9),
    ("77-replace", |app, _| app.picker.as_mut().unwrap().name = "clean.py".into(), 0.5),
    ("78-team-folder", |app, ctx| {
        app.cancel_picking(ctx);
        app.settings.team = None;
        app.run(ctx, Command::TeamFolder);
    }, 0.7),
    ("79-share", |app, ctx| {
        app.dialog = None;
        app.settings.team = Some(in_demo("Team"));
        app.share_folder(ctx, in_demo("Many/Clinic Waiting Times"));
    }, 0.9),
    ("80-shared-project", |app, ctx| {
        app.dialog = None;
        let id = app.active.unwrap();
        app.remove(id);
        app.open_folder(ctx, in_demo("Team/Vaccine Uptake"));
        app.open(ctx, join(&in_demo("Team/Vaccine Uptake"), "uptake.R"));
    }, 2.5),
    ("81-same-lines", |app, _| app.dialog = Some(Dialog::Conflict(app.active.unwrap())), 0.6),
    ("82-new-shared-project", |app, _| app.dialog = Some(Dialog::Project(Draft { shared: true, ..flu_season(Kind::R) })), 0.7),
    ("83-dark-shared-project", |app, ctx| {
        app.dialog = None;
        app.run(ctx, Command::DarkAppearance);
    }, 0.7),
    ("84-small-explorer", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
        app.show_explorer(ctx);
        app.browse(ctx, Which::Page, folder());
    }, 1.2),
    ("85-small-save-as", |app, ctx| app.start_picking(ctx, Pick::SaveAs(app.active.unwrap())), 0.9),
    // The server in these pictures does not exist, and nothing is sent anywhere.
    ("89-what-left", |app, ctx| {
        app.cancel_picking(ctx);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        app.dialog = Some(Dialog::Left(made_up_journal()));
    }, 1.0),
    ("89-dark-what-left", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    // No agent is asked or changed here. The paths and the proposals are made up.
    ("89a-agents", |app, ctx| {
        app.dialog = None;
        demo();
        app.run(ctx, Command::LightAppearance);
        app.settings.show_agents = true;
        app.agents = Default::default();
        app.outside.links = made_up_links();
        let project = in_demo("Apps/Flu Watch");
        app.open_folder(ctx, project.clone());
        app.open(ctx, join(&project, "app.R"));
    }, 2.5),
    ("89b-connect-agents", |app, _| {
        app.outside.computer = Some(Computer { home: PathBuf::new(), path: vec![], var: |_| None, chevron: "C:/Users/sam/Apps/Chevron/chevron.exe".into(), run: |_, _| Ok(()) });
        app.dialog = Some(Dialog::Agents);
    }, 0.8),
    ("89c-dark-connect-agents", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("89d-outside-agent", |app, ctx| {
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        app.receive(ctx, made_up_letters());
    }, 0.9),
    ("89e-outside-review", |app, ctx| app.run(ctx, Command::ReviewChanges), 0.9),
    ("89f-dark-outside-review", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.7),
    ("90-deploy-button", |app, ctx| {
        app.dialog = None;
        app.cancel_picking(ctx);
        demo();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        app.run(ctx, Command::LightAppearance);
        let project = in_demo("Apps/Flu Watch");
        app.settings.use_program(Language::R, &project, &in_demo("R/bin/x64/Rterm.exe"));
        app.open_folder(ctx, project.clone());
        app.open(ctx, join(&project, "app.R"));
    }, 2.5),
    ("91-deploy-sign-in", |app, ctx| app.run(ctx, Command::Deploy), 0.9),
    ("92-deploy-wrong-key", |app, _| {
        if let Some(deploy) = &mut app.deploy {
            deploy.address = "connect.example.org".into();
            deploy.key = "a made-up key".into();
            deploy.trouble = Some("The server does not accept this API key.".into());
        }
    }, 0.5),
    ("93-deploy-files", |app, _| {
        app.settings.connect = Some(("https://connect.example.org".into(), "ana".into()));
        if let Some(deploy) = &mut app.deploy {
            (deploy.signing_in, deploy.trouble) = (false, None);
        }
    }, 0.9),
    ("94-deploying", |app, _| pretend_deployment(app, "The server is setting it up. The first time can take several minutes…", &SERVER_LOG[..4], None), 0.9),
    ("95-deployed", |app, _| {
        app.busy -= 1;
        pretend_deployment(app, "", &SERVER_LOG, Some(Ok(())));
    }, 1.5),
    ("96-deploy-failed", |app, _| {
        let text = "The server could not set it up: An error occurred while building the bundle. The lines below say more.".into();
        let log = [&SERVER_LOG[..4], &["Error: package 'sf' needs the system library GDAL, which is not on this server"]].concat();
        pretend_deployment(app, "", &log, Some(Err(Trouble { status: 0, text })));
    }, 0.9),
    ("97-dark-deploy-update", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        let folder = app.deploy.as_ref().unwrap().app().unwrap().folder.clone();
        app.settings.deployed(crate::settings::Deployment { folder, file: "app.R".into(), server: "https://connect.example.org".into(), title: "Flu Watch".into(), ..Default::default() });
        app.deploy_again(ctx);
    }, 0.9),
    ("98-dark-deploy-data", |app, _| {
        if let Some(Ok(plan)) = app.deploy.as_mut().and_then(|d| d.plan.as_mut()) {
            plan.files.iter_mut().filter(|f| f.name.ends_with(".csv")).for_each(|f| f.goes = true);
        }
    }, 0.5),
    ("98-dark-deploy-automation", |app, _| {
        if let Some(deploy) = &mut app.deploy {
            deploy.automating = true;
        }
    }, 0.6),
    ("99-small-deploy-files", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
        if let Some(deploy) = &mut app.deploy {
            deploy.automating = false;
        }
        app.choose_app(ctx, 0);
    }, 1.2),
    ("B1-board-start", |app, ctx| {
        demo_board();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        app.settings.show_agents = false;
        app.settings.name = Some("Ana".into());
        app.open_folder(ctx, in_demo("Apps/Empty Board"));
        app.planning.next = true;
    }, 2.5),
    ("B2-board", |app, ctx| {
        app.planning.next = true;
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
    }, 2.5),
    ("B3-dark-board", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("B4-dark-board-task", |app, _| app.open_card("FR-6"), 0.7),
    ("B5-board-task", |app, ctx| app.run(ctx, Command::LightAppearance), 0.7),
    ("B6-board-new-task", |app, ctx| {
        app.planning.only = Some("FR-3".into());
        app.run(ctx, Command::NewTask);
    }, 0.7),
    ("B7-board-epic", |app, _| app.dialog = None, 0.6),
    ("B8-board-plan", |app, ctx| {
        app.planning.only = None;
        app.settings.show_agents = true;
        app.outside.links = made_up_links();
        app.receive(ctx, vec![made_up_plan()]);
    }, 0.9),
    ("B9-dark-board-plan", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("BA-small-board", |app, ctx| {
        app.planning.plans.clear();
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 0.9),
    // An agent plans. It is pretend: nothing is started, and its answers are made up.
    ("BP0-plan-start", |app, ctx| {
        demo_board();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        (app.settings.show_agents, app.settings.show_files) = (false, true);
        app.agents = Default::default();
        app.agents.connected = vec![Agent::Claude];
        app.planning.next = true;
        std::fs::create_dir_all(in_demo("Apps/Clinic Report")).expect("the demo can be written");
        std::fs::write(in_demo("Apps/Clinic Report/README.md"), "# Clinic Report\n\nShows how many people visit the clinics with the flu.\n").expect("the demo can be written");
        app.open_folder(ctx, in_demo("Apps/Clinic Report"));
    }, 2.5),
    ("BP1-plan-under-way", |app, ctx| {
        app.plan_with_agent(ctx, Wish { text: "A first report for three clinics".into(), part: None });
        let id = app.agents.tasks[0].id;
        app.hear(ctx, id, Message::Step("Read README.md".into()));
        app.hear(ctx, id, Message::Step("Searched Memory Alpha for “weekly report for clinics”".into()));
    }, 0.8),
    ("BP2-plan-under-way-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("BP3-plan-question-dark", |app, ctx| {
        let id = app.agents.tasks[0].id;
        app.hear(ctx, id, Message::Say("Before I plan this: should the report show every clinic on its own, or all three in one picture? Both are possible with the data that the README describes.".into()));
        app.hear(ctx, id, Message::Done);
    }, 0.8),
    ("BP4-plan-question", |app, ctx| app.run(ctx, Command::LightAppearance), 0.6),
    ("BP5-plan-proposed", |app, ctx| {
        let task = &app.agents.tasks[0];
        let letter = Letter { by: Some(task.token.clone()), root: task.root.clone(), ..made_up_plan() };
        app.receive(ctx, vec![letter]);
    }, 0.8),
    ("BP6-plan-proposed-small", |_, ctx| ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0))), 0.9),
    ("BP7-milestones-only", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        app.planning.plans.clear();
        app.planning.planners.clear();
        std::fs::create_dir_all(in_demo("Apps/Only A Goal/board")).expect("the demo can be written");
        std::fs::write(in_demo("Apps/Only A Goal/board/OA-1.md"), "---\nkind: milestone\n---\n\n# A first report for three clinics\n").expect("the demo can be written");
        app.planning.next = true;
        app.open_folder(ctx, in_demo("Apps/Only A Goal"));
    }, 2.5),
    ("BP8-milestones-only-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("BP9-plan-next", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.planning.next = true;
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
    }, 2.5),
    ("BPA-plan-next-sheet", |app, ctx| app.offer_plan(ctx), 0.8),
    ("BPB-epic", |app, _| {
        app.dialog = None;
        app.planning.only = Some("FR-3".into());
    }, 0.7),
    ("BPC-new-project", |app, _| app.dialog = Some(Dialog::Project(flu_season(Kind::R))), 0.8),
    ("BPD-new-project-small", |_, ctx| ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0))), 0.9),
    ("BPE-board-small", |app, _| {
        app.dialog = None;
        app.planning.only = None;
        app.settings.show_files = false;
    }, 0.8),
    // Git is never started here. What the page shows is made up.
    ("C0-choose-a-file", |app, ctx| {
        demo_board();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        app.settings.show_agents = false;
        app.repo.git = Some(None);
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
    }, 2.5),
    ("C1-git-start", |app, _| made_up_git(app, Look::Nothing), 0.6),
    ("C2-git", |app, _| {
        made_up_git(app, Look::Here(Box::new(crate::repo::made_up(""))));
        app.repo.message = "FR-7 Plot visits for every week".into();
    }, 0.8),
    ("C3-git-changes", |app, _| {
        let before = "plot_weeks <- function(visits) {\n  ggplot(visits, aes(week, count)) +\n    geom_line()\n}\n";
        let after = "plot_weeks <- function(visits) {\n  ggplot(visits, aes(week, count, colour = clinic)) +\n    geom_line() +\n    label_lines(visits)\n}\n";
        app.repo.open = Some(("R/plot_weeks.R".into(), Some(crate::repo::Details::Lines(crate::agent::compare(before, after)))));
    }, 0.6),
    ("C4-dark-git", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("C5-git-before-pushing", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.dialog = Some(Dialog::Push(Box::new(crate::git::Outgoing {
            commits: 1,
            files: vec![("data/clinics.csv".into(), 14_000), ("R/connect.R".into(), 900)],
            data: vec!["data/clinics.csv".into()],
            warnings: vec!["R/connect.R: line 4 may hold a password or key".into()],
            ..Default::default()
        })));
    }, 0.7),
    ("C6-git-publish", |app, _| app.dialog = Some(Dialog::Publish { address: String::new(), trouble: None }), 0.7),
    ("C7-git-unsure", |app, _| {
        app.dialog = None;
        app.repo.open = None;
        made_up_git(app, Look::Unsure { programs: vec!["filter.tidy.clean: C:/Tools/tidy.exe".into(), "Hook: pre-commit".into()], mark: "x".into() });
    }, 0.6),
    ("C8-small-git", |app, ctx| {
        made_up_git(app, Look::Here(Box::new(crate::repo::made_up(""))));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 0.9),
    // No service is asked here. Its answers are made up, like the projects.
    ("D0-no-projects", |app, ctx| {
        app.settings.home = Some(in_demo("Nothing here"));
        app.settings.recent.clear();
        app.settings.team = None;
        app.projects.clear();
        app.run(ctx, Command::LightAppearance);
        app.run(ctx, Command::CloseFolder);
        app.show_overview(ctx);
    }, 0.8),
    ("D1-all-projects", |app, ctx| {
        demo_together(app);
        app.show_overview(ctx);
    }, 1.2),
    ("D2-all-tasks", |app, _| app.overview.as_board = true, 0.6),
    ("D3-add-projects", |app, ctx| {
        app.overview.as_board = false;
        app.offer_projects(ctx, None, None);
    }, 0.6),
    ("D4-sign-in", |app, _| {
        app.settings.accounts.clear();
        app.offer_sign_in(Service::Azure, None);
        if let Some(Dialog::Adding(adding)) = &mut app.dialog {
            adding.address = "dev.azure.com/example".into();
        }
    }, 0.6),
    ("D5-choose", |app, _| {
        app.settings.accounts = made_up_accounts();
        let place = |id: &str, name: &str, about: &str| Place { id: id.into(), name: name.into(), about: about.into(), parts: true };
        let team = |id: &str, name: &str| Place { id: id.into(), name: name.into(), about: "Vaccine Supply".into(), parts: false };
        if let Some(Dialog::Adding(adding)) = &mut app.dialog {
            adding.signing_in = false;
            adding.places = Some(vec![place("flu", "Flu Report", "Weekly counts for the clinics"), place("harbour", "Harbour Study", ""), place("lab", "Lab Orders", "Orders and results"), place("supply", "Vaccine Supply", "From the depot to the clinics"), place("waiting", "Waiting Times", "")]);
            adding.parts.insert("supply".into(), Some(vec![team("supply|team|Data", "Data Team"), team("supply|team|Web", "Web Team")]));
            adding.open.insert("supply".into());
            adding.chosen = vec![place("harbour", "Harbour Study", ""), Place { name: "Vaccine Supply - Data Team".into(), ..team("supply|team|Data", "Data Team") }];
        }
    }, 0.6),
    ("D6-send", |app, ctx| {
        app.dialog = None;
        app.offer_changes(ctx, None);
    }, 0.8),
    ("D7-linked-board", |app, ctx| {
        app.dialog = None;
        app.open_board_of(ctx, in_demo("Together/Flu Report"), None);
    }, 2.2),
    ("D8-linked-card", |app, _| app.open_card("FR-6"), 0.6),
    ("D9-connect", |app, ctx| {
        app.dialog = None;
        app.connect_plan(ctx);
    }, 0.6),
    ("DA-dark-projects", |app, ctx| {
        app.dialog = None;
        app.run(ctx, Command::DarkAppearance);
        app.settings.accounts.truncate(2);
        app.show_overview(ctx);
    }, 0.9),
    ("DB-dark-tasks", |app, _| app.overview.as_board = true, 0.6),
    ("DC-dark-send", |app, ctx| app.offer_changes(ctx, None), 0.8),
    ("DD-small-projects", |app, ctx| {
        app.dialog = None;
        app.overview.as_board = false;
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 0.9),
    ("DE-small-tasks", |app, _| app.overview.as_board = true, 0.6),
    ("DF-small-choose", |app, _| {
        app.offer_sign_in(Service::Wrike, None);
        app.settings.accounts = made_up_accounts();
        if let Some(Dialog::Adding(adding)) = &mut app.dialog {
            adding.signing_in = false;
            adding.places = Some((1..40).map(|i| Place { id: i.to_string(), name: format!("Project {i}"), about: "Project".into(), parts: false }).collect());
        }
    }, 0.6),
    ("DG-large-plan", |app, ctx| {
        app.dialog = None;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.open_board_of(ctx, demo_large(), None);
    }, 2.5),
    ("E0-list-of-pages", |app, ctx| {
        app.dialog = None;
        app.settings.accounts.clear();
        app.settings.connect = None;
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
    }, 2.6),
    ("E1-integrations-start", |app, _| app.show_integrations(), 0.6),
    ("E2-integrations", |app, _| {
        made_up_integrations(app);
        app.show_integrations();
    }, 0.6),
    ("E3-choose", |app, _| app.add_integration(), 0.6),
    ("E4-api-key", |app, _| {
        if let Some(Dialog::Integration(setup)) = &mut app.dialog {
            setup.choose(integrations::Kind::Key);
            setup.name = "Weather Archive".into();
            setup.renamed();
            setup.rows[0].value = "not a real key".into();
            setup.rows[1].value = "https://weather.example.org/api".into();
        }
    }, 0.6),
    ("E5-oauth", |app, _| {
        app.add_integration();
        if let Some(Dialog::Integration(setup)) = &mut app.dialog {
            setup.choose(integrations::Kind::OAuth);
            setup.name = "Microsoft Graph".into();
            setup.renamed();
            setup.provider.address = "login.microsoftonline.com/example.org/v2.0".into();
            setup.provider.client = "00000000-1111-2222-3333-444444444444".into();
            setup.provider.scopes = "User.Read offline_access".into();
        }
    }, 0.6),
    ("E6-waiting", |app, _| {
        if let Some(Dialog::Integration(setup)) = &mut app.dialog {
            (setup.page, setup.busy) = (Some("https://login.microsoftonline.com/example.org".into()), true);
        }
    }, 0.6),
    ("E7-edit", |app, _| app.edit_integration("redcap"), 0.6),
    ("E8-remove", |app, _| {
        if let Some(Dialog::Integration(setup)) = &mut app.dialog {
            setup.removing = true;
        }
    }, 0.6),
    ("E8a-foundry", |app, _| {
        app.dialog = Some(Dialog::Foundry(crate::foundry::Joining {
            resource: "flu-models".into(),
            key: "not a real key at all".into(),
            claude: "claude-sonnet".into(),
            small: "claude-haiku".into(),
            ..Default::default()
        }));
    }, 0.6),
    ("E8b-foundry-refuses", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        if let Some(Dialog::Foundry(joining)) = &mut app.dialog {
            (joining.copilot, joining.behind) = ("team-gpt".into(), "gpt-5.4".into());
            joining.trouble = Some("flu-models does not accept this key. Copy it again from “Endpoints and keys” in the Foundry portal.\n\nAccess denied due to invalid subscription key or wrong API endpoint.".into());
        }
    }, 0.8),
    ("E8c-agents-with-foundry", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.settings.foundry = Some(crate::foundry::Foundry { resource: "flu-models".into(), claude: "claude-sonnet".into(), ..Default::default() });
        app.settings.inside = vec![crate::agent::Agent::Claude];
        app.outside.links = crate::connect::Client::ALL.map(|client| crate::connect::Link { client, program: Some("C:/Programs/agent".into()), state: crate::connect::State::Off }).into();
        app.dialog = Some(Dialog::Agents);
    }, 0.8),
    ("E8d-foundry-in-a-small-window", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
        app.offer_foundry();
    }, 0.9),
    ("EM1-models", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        let model = |service, at: &str, name: &str| crate::models::Model { service, at: at.into(), name: name.into(), version: 1 };
        app.settings.models = vec![
            model(crate::models::Service::Foundry, "flu-models", "claude-opus-5-6"),
            model(crate::models::Service::Bedrock, "us-east-1", "anthropic.claude-opus-5-5"),
        ];
        app.settings.inside = Agent::ALL.to_vec();
        app.offer_models();
    }, 0.9),
    ("EM2-connect-model", |app, _| {
        app.dialog = Some(Dialog::Models(crate::models::Joining {
            service: Some(crate::models::Service::Foundry),
            at: "flu-models".into(),
            name: "claude-opus-5-6".into(),
            key: "not a real key at all".into(),
            ..Default::default()
        }));
    }, 0.6),
    ("EM3-model-refuses", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        if let Some(Dialog::Models(joining)) = &mut app.dialog {
            joining.trouble = Some("Microsoft Foundry (flu-models) has no model with the name “claude-opus-5-6”. Look at “Connect a Model…”.\n\nThe API deployment for this resource does not exist.".into());
        }
    }, 0.8),
    ("EM4-agents-with-models", |app, _| app.dialog = Some(Dialog::Agents), 0.6),
    ("EM5-models-in-a-small-window", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
        app.offer_models();
    }, 0.9),
    ("EM6-ollama-in-a-small-window", |app, _| {
        app.dialog = Some(Dialog::Models(crate::models::Joining { service: Some(crate::models::Service::Ollama), ..Default::default() }));
    }, 0.6),
    ("EM7-own-agent-plans", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.dialog = None;
        app.integrations.shown = false;
        app.agents = Default::default();
        app.agents.connected = Agent::ALL.to_vec();
        app.agents.chosen = 2;
        app.agents.plan_first = true;
        app.open(ctx, join(&in_demo("Apps/Flu Report"), "R/plot_weeks.R"));
        app.agents.draft = "Show the weeks with the most visits in the report".into();
        app.run(ctx, Command::AskAgent);
    }, 0.9),
    ("EM8-own-agent-works", |app, ctx| {
        app.ask(ctx);
        app.agents.plan_first = false;
        let steps = |states: [agent::Progress; 3]| {
            let texts = ["Read how the report is made", "Find the busiest weeks", "Add them to the report as a table"];
            Message::Steps(texts.into_iter().zip(states).map(|(text, state)| Planned { text: text.into(), state }).collect())
        };
        app.hear(ctx, 1, Message::Step("Uses claude-opus-5-6 in Microsoft Foundry (flu-models)".into()));
        app.hear(ctx, 1, Message::Say("I'll look at the report first.".into()));
        app.hear(ctx, 1, Message::Step("Read reports/weekly.qmd".into()));
        app.hear(ctx, 1, Message::Step("Searched the files for “visits”".into()));
        app.hear(ctx, 1, steps([agent::Progress::Done, agent::Progress::Doing, agent::Progress::Waiting]));
    }, 0.9),
    ("EM9-dark-own-agent-works", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("EMA-small-own-agent", |app, ctx| {
        app.settings.model = 1;
        app.settings.use_memory = true;
        app.settings.notes = Some(in_demo("Notes"));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 0.9),
    ("E9-dark-integrations", |app, ctx| {
        app.agents = Default::default();
        app.settings.models.clear();
        (app.settings.model, app.settings.notes) = (0, None);
        app.show_integrations();
        app.settings.foundry = None;
        app.settings.inside.clear();
        app.outside.links.clear();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.dialog = None;
        app.run(ctx, Command::DarkAppearance);
    }, 0.8),
    ("EA-dark-edit", |app, _| app.edit_integration("warehouse"), 0.6),
    ("EB-small-integrations", |app, ctx| {
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
    }, 0.9),
    ("EC-small-edit", |app, _| app.edit_integration("redcap"), 0.6),
    ("F0-list-of-files", |app, ctx| {
        demo_scripts();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        app.settings.show_agents = false;
        app.open_folder(ctx, in_demo("Apps/Weekly Visits"));
    }, 2.6),
    ("F1-open-files", |app, ctx| {
        app.open(ctx, in_demo("Apps/Weekly Visits/scripts/01-load.R"));
        app.open(ctx, in_demo("Apps/Weekly Visits/scripts/02-clean.R"));
    }, 0.6),
    ("F2-replace-in-file", |app, ctx| {
        app.run(ctx, Command::Replace);
        let find = app.find.as_mut().unwrap();
        (find.query.text, find.query.words, find.with) = ("visits".into(), true, Some("visits_all".into()));
        app.update_find();
        app.find_step(true);
    }, 0.6),
    ("F3-search", |app, ctx| {
        app.find = None;
        app.run(ctx, Command::SearchProject);
        app.search.query.text = "clinic".into();
    }, 1.0),
    ("F3a-search-all-projects", |app, _| {
        // Only these, whatever earlier pictures have found: two projects of the same name would show their folders.
        app.settings.recent = ["Apps/Weekly Visits", "Apps/Flu Report", "Apps/Flu Watch", "Team/Vaccine Uptake", "Air Quality"].map(in_demo).to_vec();
        app.projects.clear();
        app.team.projects.clear();
        app.search_in(true);
        app.search.query.text = "plot".into();
    }, 1.0),
    ("F3b-dark-search-all-projects", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("F4-replace-everywhere", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.look_for_projects(ctx);
        app.run(ctx, Command::ReplaceProject);
        app.search.query.text = "clinic".into();
        app.search.with = "site".into();
        app.search.spared.insert("README.md".into());
    }, 0.6),
    ("F5-two-pages", |app, ctx| {
        app.back();
        app.run(ctx, Command::Beside);
        app.open(ctx, in_demo("Apps/Weekly Visits/README.md"));
    }, 0.8),
    ("F6-dark-replace-everywhere", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.run(ctx, Command::ReplaceProject);
        app.search.query.text = "clinic".into();
    }, 1.0),
    ("F7-small-replace", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
        app.run(ctx, Command::LightAppearance);
        app.run(ctx, Command::Beside);
        app.run(ctx, Command::Replace);
        app.find.as_mut().unwrap().query.text = "clinic".into();
    }, 0.8),
    ("G0-project-again", |app, ctx| {
        demo_scripts();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.settings.show_agents = false;
        app.open_folder(ctx, in_demo("Apps/Weekly Visits"));
    }, 2.6),
    ("G1-code-with-help", |app, ctx| demo_help(app, ctx), 1.5),
    ("G2-names", |app, ctx| {
        type_at(app, "    return week", "    unused = weeks\n    return oops + hig\n");
        put_cursor(app, "+ hig");
        let doc = app.active_doc().unwrap();
        let at = doc.cursor.end + 2;
        (doc.cursor, doc.jump, doc.focus) = (at..at, Some(at..at), true);
        app.run(ctx, Command::OfferNames);
    }, 1.0),
    ("G3-call", |app, ctx| {
        app.help.names = None;
        type_at(app, "oops + hig", "her_than_usual(weeks, ");
        let (id, at) = app.active_doc().map(|d| (d.id, d.cursor.end)).unwrap();
        app.ask_again(ctx, crate::lsp::Question::Signature, id, at);
    }, 1.0),
    ("G4-explained", |app, ctx| {
        app.help.signature = None;
        app.problem_step(ctx, true);
        app.problem_step(ctx, true);
        app.run(ctx, Command::Explain);
    }, 1.0),
    ("G5-list-of-problems", |app, ctx| {
        app.leave_card();
        app.run(ctx, Command::ShowProblems);
    }, 0.8),
    ("G6-rename", |app, ctx| {
        app.help.listing = false;
        put_cursor(app, "higher_than");
        app.run(ctx, Command::RenameName);
    }, 0.8),
    ("G7-uses", |app, ctx| {
        app.dialog = None;
        app.run(ctx, Command::ShowUses);
    }, 1.0),
    ("G8-set-up", |app, ctx| {
        app.back();
        app.help.home = Some(std::path::PathBuf::from("C:\\Users\\areyes\\AppData\\Roaming\\Chevron\\Helpers"));
        let folder = app.workspace.as_ref().unwrap().root.clone();
        // Only its files matter here, and it is never started.
        let python = PathBuf::from(in_demo("Large/Python314"));
        std::fs::create_dir_all(python.join("include")).expect("the demo can be written");
        std::fs::write(python.join("include").join("patchlevel.h"), "#define PY_VERSION \"3.14.11\"\n").expect("the demo can be written");
        app.settings.use_program(Language::Python, &folder, &python.join("python.exe").to_string_lossy());
        app.dialog = Some(Dialog::CodeHelp { language: Language::Python.into(), trouble: None });
        let _ = ctx;
    }, 0.8),
    ("G9-dark-code", |app, ctx| {
        app.dialog = None;
        demo_help(app, ctx);
        app.run(ctx, Command::DarkAppearance);
        put_cursor(app, "higher_than");
    }, 1.0),
    ("GA-dark-explained", |app, ctx| app.run(ctx, Command::Explain), 0.8),
    // The real rust-analyzer stays out of this. A small pretend one answers.
    ("GB-rust-agree", |app, ctx| {
        demo();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 720.0)));
        app.run(ctx, Command::LightAppearance);
        app.settings.show_agents = false;
        app.chain.hands = Some(pretend_plain(true));
        _ = std::fs::remove_dir_all(in_demo("Apps/Clinic Totals"));
        let root = crate::project::create(&in_demo("Apps"), &clinic_totals()).expect("a project");
        app.open_folder(ctx, root.clone());
        app.help.step = help::Step::Agree;
        app.dialog = Some(Dialog::CodeHelp { language: Tongue::Rust, trouble: None });
    }, 1.6),
    ("GC-rust-add", |app, _| app.help.step = help::Step::Add(Some(PathBuf::from("C:\\Users\\areyes\\.cargo\\bin\\rustup.exe"))), 0.6),
    ("GD-rust-get", |app, _| app.help.step = help::Step::GetRust, 0.6),
    ("GE-rust-reads", |app, ctx| {
        app.dialog = None;
        let folder = app.workspace.as_ref().unwrap().root.clone();
        app.pretend_help(ctx, Tongue::Rust, &folder);
        app.open(ctx, join(&folder, "src/lib.rs"));
        app.pretend_state(true, None);
    }, 1.0),
    ("GF-rust-lost", |app, _| app.pretend_state(true, Some("Failed to load workspaces.")), 0.6),
    ("GG-rust", |app, _| {
        app.pretend_state(false, None);
        put_cursor(app, "totals(");
    }, 1.0),
    ("GG-rust-explained", |app, ctx| app.run(ctx, Command::Explain), 0.8),
    ("GH-low-menu", |app, ctx| {
        app.leave_card();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(900.0, 500.0)));
        eframe::egui::Popup::open_id(ctx, Id::unique("more menu"));
    }, 1.0),
    ("GI-low-menu-dark", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        eframe::egui::Popup::open_id(ctx, Id::unique("more menu"));
    }, 1.0),
    // ---- Agents in the window. What they say here is made up, and nothing is asked.
    ("H0-agents-ready", |app, ctx| {
        demo();
        eframe::egui::Popup::close_all(ctx);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 860.0)));
        app.run(ctx, Command::LightAppearance);
        app.settings.animations = false;
        app.settings.show_agents = true;
        app.agents = Default::default();
        app.docs.clear();
        app.open_folder(ctx, in_demo("Apps/Flu Watch"));
        app.outside.links = made_up_links();
        app.choose_agents();
    }, 1.2),
    ("H0a-who-should-answer", |app, _| app.dialog = Some(Dialog::AskWho { plan: Default::default() }), 0.8),
    ("H0b-who-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("H1-connect-agents", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.dialog = Some(Dialog::Agents);
    }, 0.8),
    ("H2-copilot-switched-on", |app, ctx| app.let_agent_in(ctx, Agent::Copilot, true), 0.6),
    ("H3-ask", |app, ctx| {
        app.dialog = None;
        app.open(ctx, join(&in_demo("Apps/Flu Watch"), "R/plot_weeks.R"));
        app.agents.draft = "Start the axis at zero and tell me how to check it".into();
        app.run(ctx, Command::AskAgent);
    }, 0.9),
    ("H4-copilot-works", |app, ctx| {
        app.ask(ctx);
        app.hear(ctx, 1, Message::Say("I'll look at how the plot is made.".into()));
        app.hear(ctx, 1, Message::Step("Read R/plot_weeks.R".into()));
        app.hear(ctx, 1, Message::Step("Searched the files for “geom_line”".into()));
    }, 0.9),
    ("H5-copilot-answers", |app, ctx| {
        let page = std::fs::read_to_string(join(&in_demo("Apps/Flu Watch"), "R/plot_weeks.R")).unwrap();
        propose(app, ctx, "R/plot_weeks.R", &page.replace("geom_line()", "geom_line() +\n    expand_limits(y = 0)"));
        app.hear(ctx, 1, Message::Step("Proposed a change to R/plot_weeks.R".into()));
        app.hear(ctx, 1, Message::Say("The axis starts at zero now. To check it:\n\n- Run the file and look at a quiet week.\n- Compare it with the plot from before.\n\n```r\nplot_weeks(weeks_of(\"North\"))\n```".into()));
        app.hear(ctx, 1, Message::Done);
    }, 0.9),
    ("H6-dark-review", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.run(ctx, Command::ReviewChanges);
    }, 0.9),
    ("H7-policy", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.review = None;
        app.hear(ctx, 1, Message::Failed("GitHub Copilot is not signed in. Run “copilot login” in a terminal and ask again. If your organisation has an address of its own at ghe.com, add --host and that address.".into()));
    }, 0.9),
    // ---- Variables, tables, reports and notebooks. The R session is the recorded one.
    ("I0-variables", |app, ctx| {
        demo();
        demo_values();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 860.0)));
        app.run(ctx, Command::LightAppearance);
        app.settings.animations = false;
        app.settings.show_agents = false;
        app.settings.show_files = true;
        app.agents = Default::default();
        app.docs.clear();
        app.sessions.clear();
        app.open_folder(ctx, in_demo("Apps/Flu Watch"));
        // A copy inside the project, so that the page shows no folder of this computer.
        let copy = in_demo("Apps/Flu Watch/R/analysis.R");
        std::fs::copy(join(&folder(), recording::FILE), &copy).expect("the demo can be written");
        app.open(ctx, copy);
    }, 1.2),
    ("I1-variables", |app, ctx| {
        let again = ctx.clone();
        app.sessions.push(recording::play(app.workspace.as_ref().unwrap().root.clone(), move || again.request_repaint()));
        app.results.shown = true;
        for _ in 0..4 {
            app.run(ctx, Command::RunStatement);
            let doc = app.active_doc().unwrap();
            doc.cursor = doc.jump.clone().unwrap();
        }
    }, 1.4),
    ("I1a-plot-chosen", |app, _| {
        let doc = app.active_doc().unwrap();
        let find = |what: &str| doc.text[..doc.text.find(what).unwrap()].chars().count();
        doc.jump = Some(find("plot(")..find("\n\nmean"));
        doc.focus = true;
    }, 0.4),
    ("I1b-plot", |app, ctx| app.run(ctx, Command::RunStatement), 1.2),
    ("I2-table-of-r", |app, _| {
        app.open_variable(Language::R, "cars");
        app.table().unwrap().picked = Some((2, 1));
    }, 1.2),
    ("I3-file-with-values", |app, ctx| {
        app.results.shown = false;
        app.open(ctx, join(&in_demo("Apps/Flu Watch"), "data/encounters.csv"));
    }, 1.6),
    ("I4-sorted-and-picked", |app, _| {
        let table = app.table().unwrap();
        table.sort(5);
        table.sort(5);
        table.order.holding = "harbour".into();
        table.picked = Some((4, 5));
    }, 1.2),
    ("I5-dark-table", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("I6-report", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.close_table(app.table.unwrap_or_default());
        app.docs.clear();
        app.open(ctx, join(&in_demo("Apps/Flu Watch"), "winter.qmd"));
    }, 1.2),
    ("I7-report-in-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("I8-notebook", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.open(ctx, join(&in_demo("Apps/Flu Watch"), "waiting-times.ipynb"));
    }, 1.2),
    ("J0-terminal", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.settings.animations = false;
        app.settings.show_agents = false;
        app.docs.clear();
        app.open(ctx, join(&in_demo("Apps/Flu Watch"), "R/plot_weeks.R"));
        app.settings.show_files = true;
        app.open_folder(ctx, in_demo("Apps/Flu Watch"));
        let mut terminal = Terminal::pretend(9001, "PowerShell");
        terminal.start.folder = Some(in_demo("Apps/Flu Watch"));
        terminal.print(SHELL);
        app.terminals = vec![terminal];
        app.go_to_terminal(9001);
    }, 1.2),
    ("J1-program-in-terminal", |app, _| {
        let mut terminal = Terminal::pretend(9002, "PowerShell");
        terminal.print(PROGRAM);
        app.terminals.push(terminal);
        app.go_to_terminal(9002);
    }, 1.0),
    ("J2-terminal-in-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("J3-shell-in-dark", |app, _| app.go_to_terminal(9001), 0.8),
    ("J4-paste-lines", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.paste_into_terminal("cd data\nRscript clean.R\nRscript weeks.R\n".into(), false);
    }, 0.8),
    // ---- Servers. A shell on this computer takes the place of one, and nothing connects anywhere.
    ("K0-open-on-a-server", |app, ctx| {
        demo();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 860.0)));
        app.run(ctx, Command::LightAppearance);
        app.settings.animations = false;
        app.settings.show_agents = false;
        app.docs.clear();
        app.terminals.clear();
        app.results.shown = false;
        app.open_folder(ctx, in_demo("Apps/Flu Watch"));
        app.servers.pretend = Some(|host| crate::ssh::fake(host).ok_or("no shell".into()));
        app.settings.servers = vec![Spot { host: "server01".into(), folder: "/srv/projects/flu-watch".into() }, Spot { host: "server02".into(), folder: "/srv/projects/air-quality".into() }];
        app.run(ctx, Command::OpenServer);
        app.servers.names = vec!["server02".into(), "connect-test".into(), "gpu-box".into()];
    }, 1.2),
    ("K1-password", |app, ctx| {
        ssh_asks(app, ctx, "ana@server01's password: ");
        app.servers.questions[0].typed = "made up".into();
    }, 0.9),
    ("K2-unknown-server", |app, ctx| {
        app.answer_ssh(Some("made up".into()));
        app.run(ctx, Command::DarkAppearance);
        ssh_asks(app, ctx, "The authenticity of host 'server01 (10.20.30.40)' can't be established.\nED25519 key fingerprint is SHA256:4YdQm1mB7vYk0iTzWcXo9sR2uJhNfLpAeGtKqVbDx8E.\nThis key is not known by any other names.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ");
    }, 0.9),
    ("K3-not-connected", |app, ctx| {
        app.answer_ssh(Some("yes".into()));
        app.run(ctx, Command::LightAppearance);
        app.servers.pretend = Some(|_| Err("ssh: connect to host server01 port 22: Connection timed out".into()));
        app.connect(ctx, Door { host: "server01".into(), folder: "/srv/projects/flu-watch".into(), ..Default::default() });
    }, 0.9),
    ("K4-folder-on-a-server", |app, ctx| {
        app.servers.pretend = Some(|host| crate::ssh::fake(host).ok_or("no shell".into()));
        app.connect(ctx, Door { host: "server01".into(), folder: in_demo("Apps/Flu Watch").replace('\\', "/"), ..Default::default() });
    }, 4.0),
    ("K5-page-on-a-server", |app, ctx| {
        let w = app.workspace.as_ref().unwrap();
        let path = w.machine.join(&w.root, "R/plot_weeks.R");
        app.open(ctx, path);
    }, 1.8),
    ("K5a-upload", |app, _| {
        let files = [("visits/2026-week-51.csv", 48_200), ("visits/2026-week-52.csv", 51_900), ("visits/README.md", 1_300)];
        let pack = crate::transfer::Pack {
            files: files.iter().map(|f| (f.0.to_owned(), f.1)).collect(),
            data: files[..2].iter().map(|f| f.0.to_owned()).collect(),
            left: vec![("visits/.env".into(), "holds passwords or keys".into())],
            ..Default::default()
        };
        let place = app.workspace.as_ref().map(crate::folder::Folder::from).unwrap();
        app.dialog = Some(Dialog::Upload(Box::new(crate::transfer::Upload { place, folder: "data/raw".into(), chosen: Vec::new(), pack: Some(Ok(pack)), taken: Vec::new(), trouble: None, dropped: false })));
    }, 0.8),
    ("K5b-upload-taken", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        if let Some(Dialog::Upload(upload)) = &mut app.dialog {
            upload.taken = vec!["visits/README.md".into()];
        }
    }, 0.8),
    ("K5c-uploading", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        let progress = crate::transfer::Progress::default();
        progress.total.store(101_400_000, std::sync::atomic::Ordering::Relaxed);
        progress.done.store(43_000_000, std::sync::atomic::Ordering::Relaxed);
        app.transfers.running = Some(crate::transfer::Transfer { label: "Uploading 3 files to server01".into(), progress: std::sync::Arc::new(progress) });
        app.dialog = Some(Dialog::Transfer);
    }, 0.6),
    ("K5d-uploading-hidden", |app, _| app.dialog = None, 0.6),
    ("K5e-downloaded", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.transfers.running = None;
        app.dialog = Some(Dialog::Arrived(crate::transfer::Arrived { text: "visits is in Downloads now, with 3 files.".into(), left: vec![(".env".into(), "holds passwords or keys".into())], show: Some("x".into()) }));
    }, 0.6),
    ("K5f-board-on-a-server", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.dialog = None;
        app.run(ctx, Command::ShowBoard);
    }, 5.0),
    ("K5g-git-on-a-server", |app, ctx| app.run(ctx, Command::ShowGit), 1.0),
    ("K5h-git-has-answered", |_, _| {}, 14.0),
    ("K6-start-r-there", |app, _| {
        let code = Code { text: "1".into(), file: "x.R".into(), line: 0, scope: crate::session::Scope::Part };
        app.offer(Starting { language: Language::R, programs: vec!["/opt/R/4.5.1/bin/R".into(), "/usr/bin/R".into()], chosen: 0, host: Some("server01".into()), typed: String::new(), code: vec![code] });
    }, 0.8),
    ("K7-welcome-with-servers", |app, ctx| {
        app.dialog = None;
        app.docs.clear();
        app.active = None;
        app.settings.servers = vec![Spot { host: "server01".into(), folder: "/srv/projects/flu-watch".into() }, Spot { host: "server02".into(), folder: "/srv/projects/air-quality".into() }];
        app.run(ctx, Command::CloseFolder);
    }, 0.9),
    // Nothing connects here. The server, its drives and its files are made up.
    ("K7b-explorer-on-a-server", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        made_up_server(app, "/shared");
    }, 0.9),
    ("K7c-explorer-on-a-server-selected", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.explorer.select(2, false, false);
    }, 0.6),
    ("K7d-explorer-on-a-server-narrow", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(460.0, 640.0)));
        app.run(ctx, Command::LightAppearance);
    }, 0.9),
    ("K7e-server-is-away", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 860.0)));
        app.explorer.pretend(Machine::Ssh(std::sync::Arc::new(crate::ssh::fake("server02").expect("a shell"))), "~", Vec::new());
        app.explorer.error = Some(crate::server::explain("server02", "ssh: connect to host server02 port 22: Connection timed out"));
    }, 0.9),
    ("K7f-save-on-a-server", |app, ctx| {
        made_up_server(app, "/shared/public-health/flu-watch");
        app.exploring = false;
        app.run(ctx, Command::NewFile);
        let id = app.active.expect("the new page");
        app.picker = Some(crate::explorer::Picker { pick: Pick::SaveAs(id), room: app.rooms.here(), explorer: std::mem::take(&mut app.explorer), name: "weeks.R".into() });
    }, 0.9),
    // The user guide shows two of these, so a page is behind them and not the list with folders of this computer.
    ("K8-connect-servers", |app, ctx| {
        app.picker = None;
        (app.explorer, app.exploring) = (Default::default(), false);
        (app.servers.visited, app.servers.drives) = Default::default();
        app.docs.clear();
        app.active = None;
        app.open_folder(ctx, in_demo("Apps/Flu Watch"));
        app.open(ctx, in_demo("Apps/Flu Watch/R/plot_weeks.R"));
        app.settings.steady = vec!["server01".into(), "gpu-box".into(), "server02".into()];
        app.keep_servers(ctx);
        app.servers.names = vec!["connect-test".into()];
        app.dialog = Some(Dialog::Servers);
    }, 2.5),
    ("K8a-some-need-you", |app, ctx| {
        app.pretend_held(ctx, "gpu-box", crate::steady::State::Away("ssh: connect to host gpu-box port 22: Connection timed out".into()));
        app.pretend_held(ctx, "server02", crate::steady::State::Needs("ana@server02: Permission denied (publickey,password).".into()));
    }, 0.8),
    ("K8b-servers-in-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("K9-add-a-server", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.offer_folder_on(None);
    }, 0.8),
    ("KA-connect-github", |app, _| {
        app.settings.hubs.clear();
        app.dialog = Some(Dialog::Github(crate::hub::Joining { host: "github.example.org".into(), keys: made_up_keys(), ..Default::default() }));
    }, 0.8),
    ("KB-key-not-known", |app, ctx| {
        app.hubs.pretend = Some(|hub| if hub.host == "github.com" { Ok("ana-reyes".into()) } else { Err(format!("git@{}: Permission denied (publickey).", hub.host)) });
        let Some(Dialog::Github(joining)) = app.dialog.take() else { return };
        app.join_github(ctx, joining);
    }, 0.9),
    ("KC-no-key-yet", |app, _| app.dialog = Some(Dialog::Github(crate::hub::Joining { host: "github.example.org".into(), ..Default::default() })), 0.8),
    ("KD-new-passphrase", |app, ctx| {
        let (reply, _) = std::sync::mpsc::channel();
        let question = Question::new("+1@new-key".into(), "", "Enter passphrase for \"C:\\Users\\ana/.ssh/id_ed25519\" (empty for no passphrase): ".into(), reply);
        app.server_happened(ctx, crate::server::Happened::Asked(question));
    }, 0.8),
    ("KE-github-connected", |app, ctx| {
        app.answer_ssh(Some(String::new()));
        app.hubs.pretend = Some(|_| Ok("ana-reyes".into()));
        for host in ["github.com", "github.example.org"] {
            app.settings.hubs.push(crate::hub::Hub { host: host.into(), user: "git".into(), account: "ana-reyes".into() });
        }
        app.run(ctx, Command::ConnectGithub);
    }, 0.8),
    ("KF-github-in-a-small-window", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 460.0)));
        app.dialog = Some(Dialog::Github(crate::hub::Joining { host: "github.example.org".into(), adding: true, keys: made_up_keys(), ..Default::default() }));
    }, 0.9),
    ("KG-servers-in-a-small-window", |app, ctx| app.run(ctx, Command::ConnectServers), 0.8),
    ("KH-both-on-the-page", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 860.0)));
        app.dialog = None;
        app.run(ctx, Command::ShowIntegrations);
    }, 1.0),
    ("KI-servers-put-away", |app, ctx| {
        app.run(ctx, Command::ShowIntegrations);
        for host in std::mem::take(&mut app.settings.steady) {
            app.servers.lines.retain(|l| l.host != host);
        }
        app.settings.hubs.clear();
        app.settings.github = None;
        app.hubs.pretend = None;
        app.docs.clear();
        app.active = None;
    }, 0.5),
    ("L0-breakpoints", |app, ctx| {
        demo_scripts();
        app.run(ctx, Command::LightAppearance);
        app.dialog = None;
        app.settings.show_agents = false;
        app.settings.show_files = true;
        app.open_folder(ctx, in_demo("Apps/Weekly Visits"));
        app.open(ctx, in_demo("Apps/Weekly Visits/scripts/02-clean.R"));
    }, 3.0),
    ("L1-paused", |app, ctx| {
        demo_debugging(app, ctx, Language::R, "02-clean.R", &[
            "\u{1e}paused stop\\n6\\tremove_twice\\t{here}\\n10\\t\\t{here}",
            "\u{1e}names table\\tvisits\\tdata.frame\\t5,210 × 4\\tdate, number, reason, clinic\\t\\nvalues\\tkey\\tcharacter\\t5,210\\t\"north 2026-10-05 1\", …\\t",
        ]);
        app.settings.show_variables = true;
        let id = app.active.unwrap();
        app.toggle_breakpoint(ctx, id, 5);
        app.toggle_breakpoint(ctx, id, 10);
        app.offer_condition(id, 10);
        if let Some(Dialog::Condition(mut to)) = app.dialog.take() {
            to.text = "before > 5000".into();
            app.set_condition(to);
        }
        app.run(ctx, Command::DebugFile);
    }, 1.4),
    ("L2-paused-dark", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.run_code(ctx, Language::R, Code { text: "sum(duplicated(key))".into(), file: "prompt".into(), line: 0, scope: crate::session::Scope::Part });
        app.choose_frame(ctx, Language::R, 1);
    }, 1.0),
    ("L3-condition", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        let id = app.active.unwrap();
        app.offer_condition(id, 10);
    }, 0.9),
    ("L4-error", |app, ctx| {
        app.dialog = None;
        app.end_sessions();
        app.debugging.files.clear();
        app.open(ctx, in_demo("Apps/Weekly Visits/scripts/03-count.py"));
    }, 0.9),
    ("L5-error", |app, ctx| {
        demo_debugging(app, ctx, Language::Python, "03-count.py", &[
            "\u{1e}error Traceback (most recent call last):\\n  File \"03-count.py\", line 22, in <module>\\n    print(higher_than_usual(count(visits), 40))\\n  File \"03-count.py\", line 10, in count\\n    weeks[visit[\"clinic\"], visit[\"week\"]] += 1\\nKeyError: 'week'\n\u{1e}paused error\\n10\\tcount\\t{here}\\n17\\t\\t{here}",
            "\u{1e}names value\\tvisits\\tlist\\t5210\\t{'clinic': 'north'}, …\\t\\nvalue\\tweeks\\tCounter\\t41\\t\\t\\nvalue\\tvisit\\tdict\\t2\\t'clinic', 'date'\\t",
        ]);
        app.run(ctx, Command::DebugFile);
    }, 1.2),
    ("L6-narrow", |app, ctx| {
        app.settings.show_files = false;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(eframe::egui::vec2(600.0, 760.0)));
    }, 1.2),
    ("M0-proposal", |app, ctx| {
        demo();
        let project = in_demo("Apps/Flu Watch");
        let tests = PathBuf::from(&project).join("tests/testthat");
        _ = std::fs::create_dir_all(&tests).and_then(|()| std::fs::write(tests.join("test-weeks.R"), "test_that(\"weeks start on Monday\", {})\n"));
        let r = PathBuf::from(in_demo("R/bin/x64/Rterm.exe"));
        _ = std::fs::create_dir_all(r.parent().expect("a folder")).and_then(|()| std::fs::write(&r, "not a program"));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.run(ctx, Command::LightAppearance);
        app.settings.show_files = true;
        app.settings.show_agents = true;
        app.settings.use_program(Language::R, &project, &in_demo("R/bin/x64/Rterm.exe"));
        app.open_folder(ctx, project);
        app.agents.tasks.clear();
        app.agents.current = None;
        app.checks.folder = Some(PathBuf::from(in_demo("Large/Copies")));
        app.checks.runner = Some(pretend_tests(&[]));
        app.receive(ctx, made_up_letters());
    }, 2.6),
    ("M1-not-tested", |app, ctx| app.run(ctx, Command::ReviewChanges), 1.2),
    ("M2-tests-pass", |app, ctx| press_tests(app, ctx, &[]), 1.6),
    ("M3-tests-fail", |app, ctx| press_tests(app, ctx, FAILING), 1.6),
    ("M4-tests-fail-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 1.0),
    ("M5-tests-pass-dark", |app, ctx| press_tests(app, ctx, &[]), 1.6),
    ("M6-mistake", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        if let Some(task) = app.agents.tasks.last_mut() {
            task.checks.tests = None;
            task.checks.wrong = vec![crate::checks::Fault { file: "R/weeks_of.R".into(), line: 4, text: "unexpected symbol".into() }];
        }
    }, 1.0),
    ("M7-tests-narrow", |app, ctx| {
        app.settings.show_files = false;
        app.settings.show_agents = false;
        if let Some(task) = app.agents.tasks.last_mut() {
            task.checks.wrong.clear();
        }
        press_tests(app, ctx, FAILING);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(620.0, 860.0)));
    }, 1.6),
    ("M8-hidden-characters", |app, ctx| {
        app.settings.show_files = true;
        app.settings.show_agents = true;
        if let Some(task) = app.agents.tasks.last_mut() {
            task.checks.tests = None;
            let root = task.root.clone();
            if let Some(old) = task.changes.iter_mut().find(|c| c.name == "R/weeks_of.R") {
                let after = old.after.replace("\"data/visits.csv\"", "\"data/visits\u{200b}.csv\"").replace("clinic, ]", "clinic, ] # \u{202e}all rows");
                *old = crate::agent::Change::new(crate::machine::Machine::Local, root, old.path.clone(), old.name.clone(), old.before.clone(), after);
            }
            // The one with the marks comes first.
            task.changes.reverse();
        }
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
    }, 1.2),
    ("M9-hidden-characters-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 1.0),
    // The specification of an epic
    ("N0-board-again", |app, ctx| {
        demo_board();
        let page = "# Report\n\n## What is it for?\n\nThe three clinics see on Monday morning how last week went, before they plan the next one.\n\n## What does it do?\n\n- One line for each clinic, and last winter in grey behind it\n- A sentence on top that says what changed\n- The number of visits that were entered twice and left out\n\n## What does it leave out?\n\n- No forecast\n- Nothing about single patients, not even as an example\n\n## What is still open?\n\n- Do weeks start on Sunday or on Monday?\n";
        _ = std::fs::write(in_demo("Apps/Flu Report/board/FR-4-spec.md"), page);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 860.0)));
        app.run(ctx, Command::LightAppearance);
        app.settings.show_files = true;
        app.settings.show_agents = false;
        app.planning.next = true;
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
    }, 2.5),
    ("N1-epic", |app, _| app.planning.only = Some("FR-4".into()), 0.7),
    ("N2-epic-without-a-page", |app, _| app.planning.only = Some("FR-3".into()), 0.7),
    ("N3-specification", |app, ctx| app.open_spec(ctx, "FR-4"), 1.2),
    ("N4-specification-dark", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.agents.connected = vec![Agent::Claude];
        app.say_to_agent(ctx, crate::spec::write_it("FR-4"));
    }, 0.9),
    ("N5-epic-dark", |app, _| {
        app.planning.shown = true;
        app.planning.only = Some("FR-4".into());
    }, 0.8),
    ("N6-epic-sheet", |app, _| app.open_card("FR-4"), 0.8),
    // What agents proposed, and what the user decided
    ("O0-history", |app, ctx| {
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        app.settings.show_agents = false;
        app.show_history(ctx, None);
        app.finish_looking_back(made_up_history());
    }, 0.8),
    ("O1-accepted", |app, _| app.past.open = Some(0), 0.7),
    ("O2-rejected-dark", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.past.open = Some(1);
    }, 0.7),
    ("O3-history-of-a-task", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.show_board(ctx);
        app.open_card("FR-7");
    }, 0.8),
    ("O4-all-narrow", |app, ctx| {
        app.dialog = None;
        app.show_history(ctx, None);
        app.finish_looking_back(made_up_history());
        app.past.everywhere = true;
        app.settings.show_files = false;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(620.0, 700.0)));
    }, 0.9),
    // What happens, for whoever has to account for it
    ("O5-before-the-log", |app, ctx| {
        demo_board();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.run(ctx, Command::LightAppearance);
        (app.settings.show_files, app.settings.show_agents) = (true, false);
        app.settings.name = Some("Ana Reyes".into());
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
        _ = std::fs::remove_dir_all(in_demo("Audit Log"));
        app.keep_log(ctx, crate::audit::Book { file: PathBuf::from(in_demo("Audit Log/audit.sqlite")), always: false });
    }, 2.0),
    ("O5a-audit-log-off", |app, ctx| app.show_log(ctx), 0.8),
    ("O6-audit-log", |app, _| {
        app.turn_log(true);
        made_up_log().into_iter().for_each(|note| app.record(note));
    }, 1.0),
    ("O7-audit-entry", |app, _| {
        app.audit.open = app.audit.found.entries.iter().find(|e| e.what == "Saved a file").map(|e| e.number);
    }, 0.7),
    ("O8-audit-checked", |app, ctx| {
        app.audit.open = None;
        app.check_log(ctx);
    }, 1.0),
    ("O8a-audit-log-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("O9-audit-log-narrow", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.audit.query = "agent".into();
        app.settings.show_files = false;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(520.0, 700.0)));
    }, 1.0),
    // An agent on a server
    ("P0-look-for-an-agent", |app, ctx| {
        // Nothing else is part of the made-up log.
        app.audit = Default::default();
        demo_board();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0)));
        app.run(ctx, Command::LightAppearance);
        app.settings.show_files = true;
        app.settings.show_agents = false;
        // The plot is there by now, so this one can begin.
        _ = std::fs::write(in_demo("Apps/Flu Report/board/FR-9.md"), "---\nkind: task\npart of: FR-4\norder: 1\n---\n\n# Compare with last winter\n\nStart from `scripts/01-load.R`.\n\n## Done when\n\n- [ ] Both winters are in one plot\n- [ ] Weeks line up\n");
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
        app.meet_agent();
        if let Some(Dialog::Meeting(meeting)) = &mut app.dialog {
            meeting.address = "agents.example.org".into();
        }
    }, 2.5),
    ("P1-its-card", |app, _| {
        if let Some(Dialog::Meeting(meeting)) = &mut app.dialog {
            meeting.found = Some(made_up_agent());
        }
    }, 0.7),
    ("P2-task", |app, _| {
        app.settings.elsewhere = vec![made_up_agent()];
        app.open_card("FR-9");
    }, 0.8),
    ("P3-what-it-gets", |app, ctx| app.offer_errand(ctx, "FR-9", made_up_agent()), 0.9),
    ("P4-word-by-word", |app, ctx| {
        if let Some(Dialog::Packing(mut packing)) = app.dialog.take() {
            packing.words = "Use the colours that the report has already.".into();
            packing.showing = true;
            app.preview_errand(ctx, &mut packing);
            app.dialog = Some(Dialog::Packing(packing));
        }
    }, 0.9),
    ("P5-word-by-word-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.6),
    ("P6-question-dark", |app, ctx| {
        app.dialog = None;
        app.agents.tasks.clear();
        app.settings.show_agents = true;
        let id = app.agents.begin(crate::agent::Who::Elsewhere(made_up_agent()), in_demo("Apps/Flu Report").into(), "FR-9 Compare with last winter".into());
        app.agents.current = Some(id);
        if let Some(task) = app.agents.task(id) {
            use crate::agent::Entry;
            task.card = Some("FR-9".into());
            task.entries = vec![
                Entry::You("FR-9 Compare with last winter\n\nUse the colours that the report has already.".into()),
                Entry::Step("Gets the task and its specification, with 01-load.R".into()),
                Entry::Agent("Last winter has 53 weeks and this one has 52. Should week 53 be left out, or should it stand alone at the end?".into()),
            ];
            (task.working, task.asks) = (false, true);
        }
        app.show_board(ctx);
    }, 0.9),
    ("P7-question", |app, ctx| app.run(ctx, Command::LightAppearance), 0.6),
    ("P8-integrations", |app, ctx| {
        app.settings.show_agents = false;
        app.run(ctx, Command::ShowIntegrations);
    }, 0.9),
    ("P9-what-it-gets-narrow", |app, ctx| {
        app.settings.show_files = false;
        app.show_board(ctx);
        app.offer_errand(ctx, "FR-9", made_up_agent());
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(620.0, 700.0)));
    }, 1.0),
    // The user guide and the README
    ("Q0-project", |app, ctx| {
        demo_board();
        demo_guide();
        app.dialog = None;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 1000.0)));
        app.run(ctx, Command::LightAppearance);
        app.settings.show_files = true;
        app.settings.show_agents = false;
        app.agents.connected = vec![Agent::Claude];
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
    }, 2.0),
    ("Q0a-guide", |app, ctx| app.show_guide(ctx), 1.0),
    ("Q1-guide-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.7),
    ("Q2-readme-dark", |app, _| app.guide.which = crate::guide::Which::Readme, 0.7),
    ("Q3-readme", |app, ctx| app.run(ctx, Command::LightAppearance), 0.7),
    ("Q4-add-a-picture", |app, _| {
        app.guide.which = crate::guide::Which::Guide;
        app.offer_picture("docs/images/one-clinic.png".into(), "The page with one clinic: its name on top, and only its line in colour".into(), Arc::new(drawn(1)));
    }, 0.8),
    ("Q5-add-a-picture-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.7),
    ("Q6-code-is-newer", |app, ctx| {
        app.dialog = None;
        app.run(ctx, Command::LightAppearance);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(90_000);
        _ = std::fs::File::options().write(true).open(in_demo("Apps/Flu Report/docs/user-guide.md")).and_then(|f| f.set_modified(old));
        _ = std::fs::write(in_demo("Apps/Flu Report/docs/images/one-clinic.png"), crate::guide::encode(&drawn(1)).expect("a picture"));
        app.show_guide(ctx);
    }, 1.2),
    ("Q7-another-project", |app, ctx| {
        let root = PathBuf::from(in_demo("Apps/Weekly Visits"));
        _ = std::fs::remove_dir_all(root.join("docs"));
        _ = std::fs::remove_file(root.join("AGENTS.md"));
        app.open_folder(ctx, in_demo("Apps/Weekly Visits"));
    }, 1.5),
    ("Q7a-no-guide", |app, ctx| app.show_guide(ctx), 1.0),
    ("Q8-not-written", |app, ctx| {
        app.start_guide(ctx);
    }, 1.5),
    ("Q9-proposal", |app, ctx| {
        _ = std::fs::create_dir_all(in_demo("Apps/Flu Watch/docs"));
        _ = std::fs::write(in_demo("Apps/Flu Watch/README.md"), "# Flu Watch\n");
        _ = std::fs::write(in_demo("Apps/Flu Watch/docs/user-guide.md"), "# How to Use Flu Watch\n");
        app.settings.show_agents = true;
        app.agents.tasks.clear();
        app.agents.current = None;
        app.checks.runner = Some(pretend_tests(&[]));
        app.open_folder(ctx, in_demo("Apps/Flu Watch"));
        app.receive(ctx, made_up_letters());
    }, 1.8),
    ("Q9a-review-remark", |app, ctx| app.run(ctx, Command::ReviewChanges), 1.0),
    ("QA-guide-narrow", |app, ctx| {
        app.settings.show_files = false;
        app.settings.show_agents = false;
        app.open_folder(ctx, in_demo("Apps/Flu Report"));
        _ = std::fs::remove_file(in_demo("Apps/Flu Report/docs/images/one-clinic.png"));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(520.0, 900.0)));
    }, 1.8),
    ("QB-guide-narrow", |app, ctx| app.show_guide(ctx), 1.0),
    // Only for Chevron's own user guide, where no folder of this computer should be seen.
    ("R0-project-again", |app, ctx| {
        app.dialog = None;
        app.docs.clear();
        app.active = None;
        app.settings.show_files = true;
        app.settings.recent.clear();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 720.0)));
        app.open_folder(ctx, in_demo("Apps/Weekly Visits"));
    }, 1.5),
    ("R1-new-project", |app, _| {
        app.settings.home = Some("C:\\Projects".into());
        app.dialog = Some(Dialog::Project(flu_season(Kind::R)));
    }, 0.9),
    // A scientific app, from the research to the data
    ("S0-new-app", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 720.0)));
        app.settings.home = Some("C:\\Projects".into());
        app.dialog = Some(Dialog::Project(flu_season(Kind::App)));
    }, 1.2),
    ("S1-app-project", |app, ctx| {
        app.dialog = None;
        app.settings.home = Some(in_demo("Apps"));
        app.settings.show_files = true;
        app.settings.show_agents = false;
        app.agents.connected = vec![Agent::Claude];
        app.chain.hands = Some(pretend_cargo(true));
        _ = std::fs::remove_dir_all(in_demo("Apps/Flu Season"));
        let root = crate::project::create(&in_demo("Apps"), &flu_season(Kind::App)).expect("a project");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(1_300);
        for name in ["core/tests/from_r.csv", "research/estimate.R", "research/example.csv"] {
            _ = std::fs::File::options().write(true).open(PathBuf::from(&root).join(name)).and_then(|f| f.set_modified(old));
        }
        app.open_folder(ctx, root);
    }, 1.8),
    ("S1a-app", |app, ctx| app.show_app(ctx), 1.0),
    ("S2-app-checks", |app, ctx| app.check_core(ctx), 0.6),
    ("S3-app-agrees", |_, _| {}, 1.6),
    ("S4-app-builds", |app, _| {
        app.pretend_way(crate::chain::Way::Browser, "   Compiling dioxus-web v0.7.10\r\n   Compiling project-app v0.1.0\r\n    Building [=========>       ] 187/231: project-app\r\n");
    }, 0.8),
    ("S5-app-answers", |app, _| {
        app.pretend_way(crate::chain::Way::Browser, "    Finished `web` profile [optimized] target(s) in 41.20s\r\nThe page is in the folder web. Visitors load 371 KB.\r\n     Running `target\\debug\\flu-season-server.exe`\r\nReady at http://127.0.0.1:3000\r\n");
    }, 0.8),
    ("S5a-app-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.7),
    ("S6-app-disagrees-dark", |app, ctx| {
        app.terminals.clear();
        app.chain.hands = Some(pretend_cargo(false));
        app.check_core(ctx);
    }, 2.4),
    ("S7-app-disagrees", |app, ctx| app.run(ctx, Command::LightAppearance), 0.7),
    ("S8-app-table-does-not-fit", |app, ctx| {
        let table = PathBuf::from(in_demo("Apps/Flu Season/shared/products/clinics.toml"));
        _ = std::fs::write(table, "name = \"Clinics\"\nowner = \"the data team\"\nrenewed = \"every Monday\"\nfile = \"research/example.csv\"\n[[columns]]\nname = \"beds\"\nkind = \"number\"\n");
        app.chain.tools = Some(crate::chain::Tools { cargo: Some("cargo".into()), browser: false });
        app.look_at_chain(ctx);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 900.0)));
    }, 1.0),
    ("S9-app-narrow", |app, ctx| {
        app.settings.show_files = false;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(520.0, 900.0)));
    }, 1.0),
    // A program in Rust
    ("T0-new-rust", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 720.0)));
        app.settings.home = Some("C:\\Projects".into());
        app.dialog = Some(Dialog::Project(clinic_totals()));
    }, 1.2),
    ("T1-rust-project", |app, ctx| {
        app.dialog = None;
        app.settings.home = Some(in_demo("Apps"));
        app.settings.show_files = true;
        app.settings.show_agents = false;
        app.agents.connected = vec![Agent::Claude];
        app.chain.hands = Some(pretend_plain(true));
        _ = std::fs::remove_dir_all(in_demo("Apps/Clinic Totals"));
        let root = crate::project::create(&in_demo("Apps"), &clinic_totals()).expect("a project");
        app.open_folder(ctx, root);
    }, 1.8),
    ("T1a-rust", |app, ctx| app.show_app(ctx), 1.0),
    ("T2-rust-checked", |app, ctx| app.check_core(ctx), 1.6),
    ("T3-rust-runs", |app, _| {
        let Some(id) = app.chain.seen.as_ref().and_then(|s| s.programs.first()).map(|p| p.id) else { return };
        let way = crate::chain::Way::Program(id);
        app.pretend_way(way, "   Compiling clinic-totals v0.1.0\r\n    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.71s\r\n     Running `target\\debug\\clinic-totals.exe`\r\n    31  Harbour\r\n    24  Hill\r\n     9  Market\r\n");
        if let Some(id) = app.chain.terminal_of(way) {
            app.go_to_terminal(id);
        }
    }, 0.9),
    ("T4-rust-broken-dark", |app, ctx| {
        app.results.shown = false;
        app.chain.hands = Some(pretend_plain(false));
        app.check_core(ctx);
        app.run(ctx, Command::DarkAppearance);
    }, 1.4),
    ("T5-rust-broken", |app, ctx| app.run(ctx, Command::LightAppearance), 0.7),
    ("T6-rust-proposal", |app, ctx| {
        let root = in_demo("Apps/Clinic Totals");
        app.settings.show_agents = true;
        app.settings.analyzed.push(root.clone());
        app.checks.folder = Some(PathBuf::from(in_demo("Large/Copies")));
        app.checks.runner = Some(pretend_tests(&[]));
        app.agents.tasks.clear();
        app.agents.current = None;
        let letter = |id: &str, name: &str, why: &str, text: &str| Letter { id: format!("rust-{id}"), agent: "Claude Code".into(), by: None, root: root.clone(), why: why.into(), task: None, what: What::File { name: name.into(), text: text.into() }, answer: Answer::Waiting, checks: None };
        app.receive(ctx, vec![
            letter("1", "build.rs", "The program should say from which week its list of clinics is.", "//! Keeps the week in which the program was built.\n\nfn main() {\n    println!(\"cargo::rustc-env=BUILT_IN_WEEK=31\");\n}\n"),
            letter("2", "src/names.rs", "The names of the clinics belong together.", "//! The clinics that are counted.\n\npub const CLINICS: [&str; 3] = [\"Harbour\", \"Hill\", \"Market\"];\n"),
        ]);
    }, 1.6),
    ("T6a-rust-runs-by-itself", |app, ctx| app.run(ctx, Command::ReviewChanges), 1.4),
    ("T7-rust-runs-by-itself-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 1.0),
    ("T8-rust-runs-by-itself-narrow", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.settings.show_files = false;
        app.settings.show_agents = false;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(620.0, 720.0)));
    }, 1.2),
    // The rules below are pretend, and so are the people. Nothing starts R.
    ("U0-requests-project", |app, ctx| {
        demo_requests();
        app.dialog = None;
        app.settings.home = Some(in_demo(""));
        app.settings.name = Some("Sam Rivera".into());
        app.settings.show_agents = false;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 760.0)));
        app.open_folder(ctx, in_demo("Requests/Projects/Visit Report"));
    }, 2.5),
    ("U0b-requests-start", |app, ctx| app.show_requests(ctx), 0.8),
    ("U1-requests", |app, ctx| {
        app.requests.ask = Some(Arc::new(pretend_rules));
        app.settings.requests = Some("/Users/sam/Projects/request-rules".into());
        app.show_requests(ctx);
    }, 1.2),
    ("U2-request-problem", |app, _| {
        app.write_request();
        let form = app.requests.unfinished.form.as_mut().unwrap();
        form.problem = "Every Monday I copy the visits of each clinic from five emails into one table. It takes two hours, and last month I mixed up two clinics.".into();
        form.requester = "Alex Morgan".into();
    }, 0.6),
    ("U3-request-question", |app, _| {
        let form = app.requests.unfinished.form.as_mut().unwrap();
        form.page = 3;
        form.answers.insert("Q2".into(), crate::requests::Answer { value: vec!["Email".into(), "Spreadsheets".into()], detail: String::new() });
    }, 0.6),
    ("U4-request-told", |app, _| {
        let form = app.requests.unfinished.form.as_mut().unwrap();
        (form.page, form.told) = (4, true);
    }, 0.6),
    ("U5-request-check", |app, _| app.requests.unfinished.form.as_mut().unwrap().page = 6, 0.6),
    ("U6-request-decide", |app, _| {
        app.requests.unfinished.form = None;
        app.requests.writing = false;
        app.requests.open = Some("RQ-20270112-091200-51c0".into());
    }, 0.8),
    ("U7-request-reword", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 1700.0)));
        app.requests.editing = vec!["REQ-003".into()];
    }, 1.0),
    ("U7a-request-example", |app, ctx| {
        use crate::agreed::Check;
        app.requests.editing.clear();
        app.requests.checking = vec!["RQ-20270112-091200-51c0/REQ-001".into()];
        let request = app.requests.get("RQ-20270112-091200-51c0").expect("the demo has it").clone();
        let review = app.requests.unfinished.reviews.entry(request.id.clone()).or_default();
        let first = &request.requirements[0];
        let example = Check { name: "Visits in a week".into(), inputs: "Monday = 12\nTuesday = 9".into(), answer: "21".into(), shown: false, ..Check::new(true) };
        review.set(first, crate::requests::Choice { checks: Some(vec![first.checks[0].clone(), example]), ..review.of(first) });
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 990.0)));
    }, 1.0),
    ("U7b-request-checks", |app, ctx| {
        use crate::agreed::Check;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 1700.0)));
        app.requests.checking = vec!["RQ-20270112-091200-51c0/REQ-001".into()];
        let request = app.requests.get("RQ-20270112-091200-51c0").expect("the demo has it").clone();
        let review = app.requests.unfinished.reviews.entry(request.id.clone()).or_default();
        let first = &request.requirements[0];
        let mut choice = review.of(first);
        let example = Check { name: "Visits in a week".into(), inputs: "Monday = 12\nTuesday = 9".into(), answer: "21".into(), ..Check::new(true) };
        choice.checks = Some(vec![first.checks[0].clone(), example.clone(), Check { inputs: "Monday = 40\nTuesday".into(), answer: "40".into(), shown: false, ..example }]);
        review.set(first, choice);
        app.requests.unclear.insert(("RQ-20270112-091200-51c0/REQ-001".into(), 2), "“Tuesday” needs a name and a value, such as: Hours = 45".into());
    }, 1.0),
    ("U7c-request-earlier", |app, ctx| {
        app.requests.checking.clear();
        app.requests.unclear.clear();
        let review = app.requests.unfinished.reviews.entry("RQ-20270112-091200-51c0".into()).or_default();
        review.follows = Some("RQ-20270111-140500-7be2".into());
        review.replaces = Some(vec!["RQ-20270111-140500-7be2/REQ-001/A1".into()]);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 1800.0)));
    }, 1.0),
    ("U7d-request-refused", |app, _| {
        let id = "RQ-20270112-091200-51c0";
        let review = app.requests.unfinished.reviews.get_mut(id).expect("it was changed");
        (review.follows, review.replaces) = (None, None);
        app.requests.refused = Some((id.into(), "REQ-001 still quotes or names the employee. Say what is needed in neutral words: agents read the approved wording.".into()));
        app.requests.hints = Some((id.into(), vec!["Agents can see every example of Visits in a week. Add one that they can't see. Otherwise the answers could simply be written into the code.".into()]));
        let request = app.requests.get(id).expect("the demo has it").clone();
        for one in &request.requirements {
            let review = app.requests.unfinished.reviews.get_mut(id).expect("it was changed");
            review.set(one, crate::requests::Choice { decision: crate::requests::Decision::Confirmed, ..review.of(one) });
        }
        app.requests.unfinished.reviews.get_mut(id).expect("it was changed").reviewer = Some("Sam Rivera".into());
    }, 1.0),
    ("U7e-request-checks-narrow", |app, ctx| {
        (app.requests.refused, app.requests.hints) = (None, None);
        app.requests.checking = vec!["RQ-20270112-091200-51c0/REQ-001".into()];
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(560.0, 1500.0)));
    }, 1.0),
    ("U8-request-plan", |app, ctx| {
        app.requests.checking.clear();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 1280.0)));
        app.requests.editing.clear();
        app.requests.open = Some("RQ-20270111-140500-7be2".into());
    }, 1.0),
    ("U9-request-placed", |app, ctx| {
        app.requests.name = Some("Visits of Each Clinic".into());
        app.place_request(ctx, "RQ-20270111-140500-7be2");
    }, 1.5),
    ("UA-request-tasks", |app, ctx| app.show_requests(ctx), 1.2),
    ("UB-card-meets", |app, ctx| app.open_board_of(ctx, in_demo("Requests/Projects/Visit Report"), Some("VR-3".into())), 1.2),
    ("UC-requests-dark", |app, ctx| {
        app.dialog = None;
        app.requests.open = None;
        app.run(ctx, Command::DarkAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 760.0)));
        app.show_requests(ctx);
    }, 1.2),
    ("UD-request-dark", |app, _| app.requests.open = Some("RQ-20270112-091200-51c0".into()), 0.8),
    ("UE-request-narrow", |_, ctx| ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(560.0, 900.0))), 1.0),
    ("UF-question-narrow", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.write_request();
        app.requests.unfinished.form.as_mut().unwrap().page = 2;
    }, 0.8),
    ("UG-requests-narrow", |app, _| app.requests.writing = false, 0.8),
    // ---- Several projects side by side. The agents are pretend.
    ("V0-one-project", |app, ctx| {
        demo();
        demo_board();
        demo_scripts();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        app.run(ctx, Command::LightAppearance);
        (app.settings.animations, app.settings.show_agents) = (false, true);
        app.requests.shown = false;
        app.dialog = None;
        app.docs.clear();
        app.sessions.clear();
        app.agents = Default::default();
        app.agents.connected = Agent::ALL.to_vec();
        app.settings.home = Some(in_demo(""));
        app.look_for_projects(ctx);
        app.run(ctx, Command::CloseFolder);
        app.rooms.single = false;
        app.enter(ctx, crate::machine::Machine::Local, in_demo("Weather Station"));
        app.open(ctx, in_demo("Weather Station/clean.py"));
        app.agents.draft = "Say in the README when the readings are cleaned".into();
        app.ask(ctx);
        app.hear(ctx, 1, Message::Step("Read clean.py".into()));
    }, 1.2),
    ("V1-projects-start", |app, ctx| {
        for (name, file, question) in [
            ("Apps/Flu Watch", "R/plot_weeks.R", "Start the axis at zero"),
            ("Apps/Weekly Visits", "scripts/02-clean.R", "Leave out visits that were cancelled"),
            ("Apps/Flu Report", "scripts/01-load.R", ""),
        ] {
            app.enter(ctx, crate::machine::Machine::Local, in_demo(name));
            app.open(ctx, join(&in_demo(name), file));
            if !question.is_empty() {
                app.agents.draft = question.into();
                app.ask(ctx);
            }
        }
        app.hear(ctx, 3, Message::Step("Read scripts/02-clean.R".into()));
    }, 6.0),
    ("V2-projects", |app, ctx| {
        app.hear(ctx, 1, Message::Say("The README says it now.".into()));
        app.hear(ctx, 1, Message::Done);
        let page = std::fs::read_to_string(in_demo("Apps/Flu Watch/R/plot_weeks.R")).unwrap();
        let task = app.agents.task(2).unwrap();
        let what = What::File { name: "R/plot_weeks.R".into(), text: page.replace("geom_line()", "geom_line() + expand_limits(y = 0)") };
        let letter = Letter { id: format!("0000000001-{}-plot", task.token), agent: task.who.name().into(), by: Some(task.token.clone()), root: task.root.clone(), why: String::new(), task: None, what, answer: Answer::Waiting, checks: None };
        app.receive(ctx, vec![letter]);
        app.hear(ctx, 2, Message::Done);
        app.notice = None;
    }, 1.2),
    ("V3-projects-dark", |app, ctx| app.run(ctx, Command::DarkAppearance), 0.8),
    ("V4-projects-waits", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        app.run(ctx, Command::ReviewChanges);
    }, 1.2),
    ("V5-projects-closing", |app, ctx| {
        app.review = None;
        if let Some(doc) = app.active_doc() {
            doc.text.push_str("# Not saved yet\n");
            doc.touch();
        }
        app.run(ctx, Command::CloseFolder);
    }, 0.8),
    ("V6-projects-narrow", |app, ctx| {
        app.dialog = None;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(560.0, 460.0)));
    }, 1.2),
    ("W0-split", |app, ctx| {
        demo();
        demo_board();
        demo_scripts();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1440.0, 900.0)));
        app.run(ctx, Command::LightAppearance);
        (app.settings.animations, app.settings.show_files, app.settings.show_agents) = (true, true, true);
        (app.requests.shown, app.dialog, app.review) = (false, None, None);
        app.docs.clear();
        app.sessions.clear();
        app.terminals.clear();
        app.agents = Default::default();
        app.agents.connected = Agent::ALL.to_vec();
        app.run(ctx, Command::CloseFolder);
        app.rooms.single = true;
        app.enter(ctx, crate::machine::Machine::Local, in_demo("Apps/Flu Watch"));
        app.open(ctx, in_demo("Apps/Flu Watch/R/plot_weeks.R"));
        let mut shell = crate::terminal::Terminal::pretend(app.new_id(), "zsh");
        shell.print("\x1b[32mFlu Watch\x1b[0m % Rscript tests/run.R\r\n\r\n\x1b[1mTesting the weeks\x1b[0m\r\n  weeks start on Monday   \x1b[32mok\x1b[0m\r\n  no week is counted twice   \x1b[32mok\x1b[0m\r\n\r\n42 tests passed\r\n\x1b[32mFlu Watch\x1b[0m % ");
        shell.start.folder = Some(in_demo("Apps/Flu Watch"));
        app.terminals.push(shell);
        app.settings.split = false;
        app.run(ctx, Command::SplitScreen);
        app.agents.draft = "Which clinics had the most visits last winter?".into();
        app.ask(ctx);
        app.hear(ctx, 1, Message::Say("Harbour and Old Town, with 412 and 388 visits.".into()));
        app.hear(ctx, 1, Message::Done);
        app.agents.current = None;
        app.agents.draft = "Why does the plot look like a collapse in week 9?".into();
        app.ask(ctx);
        app.hear(ctx, 2, Message::Step("Read R/plot_weeks.R".into()));
        app.hear(ctx, 2, Message::Step("Searched the files for “weeks_of”".into()));
        app.hear(ctx, 2, Message::Say("The axis starts at 180 visits and not at zero. So a week with 190 visits sits at the very bottom, although it is only a little below the week before.\n\nTwo lines would".into()));
        app.notice = None;
    }, 1.0),
    ("W1-split-writes", |app, ctx| app.hear(ctx, 2, Message::Say(" put this right. I can start the axis at zero, and".into())), 0.3),
    ("W2-split-dark", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        app.hear(ctx, 2, Message::Say(" mark the weeks in which a clinic was closed, as these are the ones that people ask about".into()));
    }, 0.35),
    ("W3-split-done-dark", |app, ctx| {
        app.hear(ctx, 2, Message::Say(".".into()));
        app.hear(ctx, 2, Message::Done);
    }, 5.0),
    ("W4-split-waits", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        let page = std::fs::read_to_string(in_demo("Apps/Flu Watch/R/plot_weeks.R")).unwrap();
        let task = app.agents.task(2).unwrap();
        let what = What::File { name: "R/plot_weeks.R".into(), text: page.replace("geom_line()", "geom_line() + expand_limits(y = 0)") };
        let letter = Letter { id: format!("0000000001-{}-axis", task.token), agent: task.who.name().into(), by: Some(task.token.clone()), root: task.root.clone(), why: String::new(), task: None, what, answer: Answer::Waiting, checks: None };
        app.receive(ctx, vec![letter]);
    }, 1.5),
    ("W5-split-new-task", |app, _| app.agents.current = None, 0.8),
    ("W6-split-board", |app, ctx| {
        app.go_to_task(ctx, Some(2));
        app.run(ctx, Command::ShowBoard);
    }, 1.2),
    ("W7-cloud-in-column", |app, ctx| {
        app.run(ctx, Command::ShowBoard);
        app.run(ctx, Command::SplitScreen);
        app.results.shown = false;
        app.agents.draft = "Yes, do both".into();
        app.ask(ctx);
        app.hear(ctx, 2, Message::Say("Both are ready. The closed weeks get a".into()));
    }, 0.3),
    ("W8-split-small", |app, ctx| {
        app.run(ctx, Command::SplitScreen);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1000.0, 560.0)));
        app.hear(ctx, 2, Message::Say(" light band behind them".into()));
    }, 0.5),
    ("W9-split-narrow", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(640.0, 520.0)));
        app.hear(ctx, 2, Message::Say(", so".into()));
    }, 0.6),
    // For the user guide: a project from its start page to a finished answer.
    ("Y0-start", |app, ctx| {
        demo();
        demo_values();
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1100.0, 720.0)));
        app.run(ctx, Command::LightAppearance);
        (app.settings.animations, app.settings.show_files, app.settings.show_agents, app.settings.split) = (false, true, true, false);
        (app.requests.shown, app.dialog, app.review, app.palette, app.find) = (false, None, None, None, None);
        app.docs.clear();
        app.sessions.clear();
        app.terminals.clear();
        app.agents = Default::default();
        app.outside.links.clear();
        while app.workspace.is_some() {
            app.run(ctx, Command::CloseFolder);
        }
        app.settings.team = None;
        app.settings.servers.clear();
        app.team.projects.clear();
        app.projects.clear();
        app.settings.recent = ["Flu Watch", "Weekly Visits", "Clinic Openings", "Air Quality"].map(|name| format!("/Users/sam/Projects/{name}")).to_vec();
        app.results.shown = false;
        app.notice = None;
    }, 1.0),
    ("Y1-start-r", |app, ctx| {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 860.0)));
        app.open_folder(ctx, in_demo("Apps/Flu Watch"));
        let copy = in_demo("Apps/Flu Watch/R/analysis.R");
        std::fs::copy(join(&folder(), recording::FILE), &copy).expect("the demo can be written");
        app.open(ctx, copy);
        let code = Code { text: "1".into(), file: "x.R".into(), line: 0, scope: crate::session::Scope::Part };
        app.offer(Starting { language: Language::R, programs: vec!["/usr/local/bin/R".into()], chosen: 0, host: None, typed: String::new(), code: vec![code] });
    }, 2.0),
    ("Y2-tour", |app, ctx| {
        app.dialog = None;
        app.agents.connected = vec![Agent::Claude];
        let again = ctx.clone();
        app.sessions.push(recording::play(app.workspace.as_ref().unwrap().root.clone(), move || again.request_repaint()));
        app.results.shown = true;
        app.active_doc().unwrap().jump = Some(0..0);
        for _ in 0..4 {
            app.run(ctx, Command::RunStatement);
            let doc = app.active_doc().unwrap();
            doc.cursor = doc.jump.clone().unwrap();
        }
        app.agents.draft = "Which column says how heavy a car is?".into();
        app.ask(ctx);
        app.hear(ctx, 1, Message::Step("Read R/analysis.R".into()));
        app.hear(ctx, 1, Message::Say("The column **wt**. Line 9 calls it “Weight (1000 lb)”, so 2.5 means 2,500 pounds.".into()));
        app.hear(ctx, 1, Message::Done);
    }, 1.6),
    ("Y3-commands", |app, ctx| app.run(ctx, Command::Commands), 0.8),
    ("Y4-connect-agents", |app, ctx| {
        app.palette = None;
        app.agents = Default::default();
        app.results.shown = false;
        let link = |client, program: &str| Link { client, program: Some(program).filter(|p| !p.is_empty()).map(PathBuf::from), state: State::Off };
        app.outside.links = vec![link(Client::Claude, "/Users/sam/.local/bin/claude"), link(Client::Codex, ""), link(Client::Copilot, "/Users/sam/.local/bin/copilot"), link(Client::Code, "")];
        app.outside.computer = Some(Computer { home: PathBuf::new(), path: vec![], var: |_| None, chevron: "/Applications/Chevron".into(), run: |_, _| Ok(()) });
        app.dialog = Some(Dialog::Agents);
        app.let_agent_in(ctx, Agent::Claude, true);
    }, 0.9),
    ("Y5-what-left", |app, _| app.dialog = Some(Dialog::Left(made_up_journal())), 0.8),
    // An island that does not exist. Its maps come from the pretend session.
    ("Z0-map", |app, ctx| {
        app.dialog = None;
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(1280.0, 860.0)));
        app.run(ctx, Command::LightAppearance);
        (app.settings.animations, app.settings.show_files, app.settings.show_agents, app.settings.split) = (false, true, false, false);
        let (folder, again) = (in_demo("Apps/Flu Watch"), ctx.clone());
        app.sessions.retain(|s| s.language != Language::R);
        app.sessions.push(recording::play(folder, move || again.request_repaint()));
        app.open_map(ctx, maps::Source::Variable("districts".into()));
        app.add_layer(ctx, maps::Source::Variable("clinics".into()));
    }, 1.5),
    ("Z1-map-shaded", |app, _| {
        let map = app.map().unwrap();
        map.layers[0].shade_by(Some("people".into()));
        map.pick(Some((map.layers[0].id, 7)));
    }, 1.5),
    ("Z2-map-words", |app, _| {
        let map = app.map().unwrap();
        map.pick(None);
        map.layers[0].shade_by(None);
        map.layers[1].shade_by(Some("kind".into()));
    }, 1.5),
    ("Z3-map-wrong", |app, ctx| {
        app.map().unwrap().layers[1].shade_by(None);
        app.add_layer(ctx, maps::Source::Variable("visits".into()));
    }, 1.5),
    ("Z4-dark-map", |app, ctx| {
        app.run(ctx, Command::DarkAppearance);
        let map = app.map().unwrap();
        map.layers.truncate(2);
        map.layers[0].shade_by(Some("people".into()));
        map.layers[1].shade_by(Some("beds".into()));
    }, 1.5),
    ("Z5-narrow-map", |app, ctx| {
        app.run(ctx, Command::LightAppearance);
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(vec2(720.0, 640.0)));
        app.map().unwrap().look_at(crate::map_paint::Aim::All);
    }, 1.5),
];

const HANDOFF: &str = "{ \"format\": 1 }\n";

/// Answers as the rules would, about files that are there already.
fn pretend_rules(question: &serde_json::Value) -> Result<serde_json::Value, String> {
    use serde_json::json;
    if question["verb"] == "papers" {
        let tests = "test_that(\"Four visits in one week\", expect_equal(visits_in_week(1, 3), 4))\n";
        return Ok(json!({"files": [{"id": question["id"], "file": HANDOFF, "seal": crate::delivery::seal(HANDOFF.as_bytes()), "tests": tests}], "lost": []}));
    }
    if question["verb"] != "about" {
        return Ok(json!({"id": question["id"]}));
    }
    let one = |id: &str, about: &str, section: &str, text: &str, help: &str, sort: &str, options: &[&str]| json!({"qid": id, "key": about, "section": section, "text": text, "help": help, "type": sort, "options": options, "required": true, "detail_options": [], "detail_label": ""});
    Ok(json!({"name": "pretend", "data": in_demo("Requests/Files"), "model": "small:9b", "state": "ready", "checks": true, "roles": ["Requester", "Business owner", "Business analyst", "QA"], "questions": [
        one("Q1", "often", "How it is done today", "How often do you do this work?", "", "single", &["Several times a day", "Every day", "Every week", "Every month", "Not sure"]),
        one("Q2", "systems", "How it is done today", "Where is the information that you need?", "Think of everything that you open while you do it.", "multi", &["Email", "Spreadsheets", "The patient record", "Paper", "Not sure"]),
        one("Q3", "steps", "How it is done today", "What do you do, step by step?", "Write it down as you would for somebody who does it for you next week.", "text", &[]),
        one("Q4", "approver", "Who decides", "Who owns this work?", "They will decide about the requirements.", "name", &[]),
    ]}))
}

fn demo_requests() {
    use serde_json::{Value, json};
    let top = in_demo("Requests");
    _ = std::fs::remove_dir_all(&top);
    let write = |name: &str, text: &str| {
        let path = PathBuf::from(join(&top, name));
        std::fs::create_dir_all(path.parent().expect("a folder")).and_then(|()| std::fs::write(&path, text)).expect("the demo can be written");
    };
    write("Projects/Visit Report/README.md", "# Visit Report\n\nShows the visits of each clinic, week by week.\n");
    write("Projects/Visit Report/R/read_visits.R", "read_visits <- function(path) read.csv(path)\n");
    let requirement = |n: usize, origin: &str, kind: &str, statement: &str, check: [&str; 3], why: &str, flags: &[&str]| json!({
        "id": format!("REQ-00{n}"), "statement": statement, "original_statement": statement, "type": kind, "origin": origin, "priority": if n == 1 { "High" } else { "Medium" }, "rationale": why,
        "employee_words": "", "flags": flags, "acceptance": [{"given": check[0], "when": check[1], "then": check[2]}], "decision": "pending", "review_note": "", "history": [],
    });
    let requirements = [
        requirement(1, "explicit", "Functional", "The report must show the visits of each clinic for each week.", ["visits from five clinics", "the report is made", "it has one row for each clinic and week."], "", &[]),
        requirement(2, "derived", "Data", "The report must read the numbers from the clinics' own files.", ["a new file from a clinic", "the report is made", "its numbers are in the report."], "", &["Which files the clinics can send is not clear yet."]),
        requirement(3, "proposed", "Quality", "The report must name each clinic whose numbers are missing.", ["a week without numbers from one clinic", "the report is made", "it says which clinic is missing."], "A clinic that is left out looks like a clinic without visits.", &[]),
    ];
    let request = |id: &str, when: &str, who: &str, problem: &str, status: &str, more: Value| {
        let mut file = json!({
            "id": id, "org": "pretend", "created_at": when, "requester": who, "status": status, "narrative": {"problem": problem, "wishlist": "I open one page on Monday, and everything is there."},
            "answers": {"Q1": {"value": "Every week", "detail": ""}, "Q2": {"value": ["Email", "Spreadsheets"], "detail": ""}, "Q3": {"value": "I open each email and copy the numbers.", "detail": ""}, "Q4": {"value": "Sam Rivera", "detail": ""}},
            "classification": {"project_level": 4, "level_label": "Small change", "priority": "High"},
            "draft": {"summary": "The visits of all clinics are put together by hand every week, which is slow and leads to mistakes.", "note": "", "requirements": requirements, "open_issues": [{"question": "Which files can the clinics send?", "why": "The report reads them.", "owner": "Business owner", "blocks": ["REQ-002"]}]},
            "approval": null, "events": [{"at": when, "type": "submitted", "actor": who, "detail": ""}, {"at": when, "type": "drafted", "actor": "the local model", "detail": ""}],
        });
        for (name, value) in more.as_object().expect("an object") {
            file[name] = value.clone();
        }
        write(&format!("Files/{id}.json"), &file.to_string());
    };
    request("RQ-20270112-100300-d2a9", "2027-01-12T10:03:00-0800", "Robin Chen", "Nobody knows which waiting rooms are full.", "drafting", json!({"draft": null}));
    write("Files/RQ-20270112-100300-d2a9.progress.json", r#"{"stage": 2, "label": "Finding what is missing"}"#);
    request("RQ-20270112-091200-51c0", "2027-01-12T09:12:00-0800", "Alex Morgan", "Every Monday I copy the visits of each clinic from five emails into one table. It takes two hours.", "drafted", json!({}));
    let mut decided = requirements.to_vec();
    for (one, decision) in decided.iter_mut().zip(["confirmed", "confirmed", "rejected"]) {
        one["decision"] = decision.into();
    }
    decided[2]["review_note"] = "Good idea, but not in the first version.".into();
    decided[0]["checks"] = json!([
        {"id": "A1", "kind": "example", "function": "visits_in_week", "inputs": {"monday": 1, "tuesday": 3}, "expect": 4, "tolerance": 0, "shown": true},
        {"id": "A2", "kind": "example", "function": "visits_in_week", "inputs": {"monday": 12, "tuesday": 0}, "expect": 12, "tolerance": 0, "shown": false},
        {"id": "A3", "kind": "person", "who": "Business owner", "question": "Can you find every clinic on the page?"},
    ]);
    let plan = json!({"summary": "One report that shows the visits of each clinic, week by week.", "discovery": [], "risks": [], "policies": [], "tasks": [
        {"n": 1, "title": "Read the files of the clinics", "goal": "The numbers of every clinic are in one table.", "requirements": ["REQ-002"], "depends_on": [], "blocked_by": [1], "steps": ["Read each file", "Put them together"], "done_when": ["REQ-002: Given a new file from a clinic, when the report is made, then its numbers are in the report."], "policies": []},
        {"n": 2, "title": "Show the visits of each week", "goal": "Everybody sees them on one page.", "requirements": ["REQ-001"], "depends_on": [1], "blocked_by": [], "steps": ["Add up the visits", "Draw the table"], "done_when": ["REQ-001: Given visits from five clinics, when the report is made, then it has one row for each clinic and week."], "policies": []},
    ]});
    let draft = json!({"summary": "The visits of all clinics are put together by hand every week.", "note": "", "requirements": decided, "open_issues": [{"question": "Which files can the clinics send?", "why": "The report reads them.", "owner": "Business owner", "blocks": ["REQ-002"]}]});
    request("RQ-20270111-140500-7be2", "2027-01-11T14:05:00-0800", "Kim Novak", "The visits of our clinics are in five different places.", "approved", json!({"draft": draft, "plan": plan, "approval": {"by": "Sam Rivera", "at": "2027-01-11T16:20:00-0800", "handoff_sha256": crate::delivery::seal(HANDOFF.as_bytes())}}));
}

/// Cargo as it would answer, in the time that a person needs to read it.
fn pretend_plain(right: bool) -> crate::chain::Hands {
    crate::chain::Hands {
        test: std::sync::Arc::new(move |_, _, _, hear| {
            if right {
                hear("     Running unittests src\\lib.rs (target\\debug\\deps\\clinic_totals-1.exe)");
                hear("test tests::a_mistake_in_the_table_is_told_with_its_line ... ok");
                hear("     Running tests\\example.rs (target\\debug\\deps\\example-1.exe)");
                hear("test the_example_is_added_up ... ok");
            } else {
                hear("error[E0308]: mismatched types");
                hear("  --> src\\lib.rs:34:45");
            }
            Ok(())
        }),
        ..pretend_cargo(right)
    }
}

fn clinic_totals() -> crate::project::Draft {
    crate::project::Draft { name: "Clinic Totals".into(), about: "Adds up the visits of each clinic".into(), goal: String::new(), kind: Kind::Rust, ..Default::default() }
}

fn pretend_cargo(right: bool) -> crate::chain::Hands {
    crate::chain::Hands {
        look: Arc::new(|_| crate::chain::Tools { cargo: Some("cargo".into()), browser: true }),
        test: Arc::new(move |_, _, _, hear| {
            hear("    Building [========>        ] 87/154: arrow-cast");
            std::thread::sleep(std::time::Duration::from_millis(1_200));
            hear("     Running unittests src\\lib.rs (target\\debug\\deps\\project_core-1.exe)");
            hear("test tests::a_clear_change_is_found ... ok");
            hear("test tests::what_cannot_be_computed_says_why ... ok");
            hear("     Running tests\\agrees_with_r.rs (target\\debug\\deps\\agrees_with_r-1.exe)");
            hear(&format!("test the_core_finds_the_same_as_r ... {}", if right { "ok" } else { "FAILED" }));
            if !right {
                hear("---- the_core_finds_the_same_as_r stdout ----");
                hear("thread 'the_core_finds_the_same_as_r' (1) panicked at core\\tests\\agrees_with_r.rs:17:13:");
                hear("standard_error at level 0.95: the core has 3.51, R has 3.667183159215302");
                hear("test result: FAILED.");
            }
            Ok(())
        }),
    }
}

/// A guide as it should be, with one picture that is there and one that is missing.
fn demo_guide() {
    let guide = "# How to Use Flu Report\n\nFlu Report shows the visits of three clinics, week by week, and last winter behind them. It is for everybody who plans the coming week.\n\n## First steps\n\n1. Open **Flu Report** in the browser. The page starts with the last full week.\n\n   ![The start page with one line for each clinic, and last winter in grey](images/start.png)\n\n2. Read the sentence on top. It says what has changed since the week before.\n\n## How to look at one clinic\n\n1. Under **Clinic**, select a name. Only its line keeps its colour.\n\n   ![The page with one clinic: its name on top, and only its line in colour](images/one-clinic.png)\n\n2. To see all of them again, select **All Clinics**.\n\n## If something goes wrong\n\n| What you see | What to do |\n|---|---|\n| A line ends early | The clinic has not sent its visits yet. Look again after Monday noon. |\n| The page stays empty | Load it again. If that doesn't help, write to the data team. |\n\n## What the words mean\n\n- **Week**: Monday to Sunday\n- **Visit**: somebody came because of the flu, counted once a day\n";
    let readme = "# Flu Report\n\nThree clinics, one page, every Monday morning.\n\nThe [user guide](docs/user-guide.md) shows how to use it.\n\n## How to work on it\n\n1. Open the folder in Chevron.\n2. Run `scripts/01-load.R`. It reads the visits and writes `data/weeks.csv`.\n\n";
    let root = PathBuf::from(in_demo("Apps/Flu Report"));
    let write = |name: &str, bytes: &[u8]| {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).and_then(|()| std::fs::write(path, bytes)).expect("the demo can be written");
    };
    _ = std::fs::remove_file(root.join("docs/images/one-clinic.png"));
    write("scripts/01-load.R", b"# Read the visits of the three clinics and count them for every week.\nvisits <- read.csv(\"data/visits.csv\")\n");
    write("R/plot_weeks.R", b"# Draw one line for each clinic, and last winter in grey behind them.\nplot_weeks <- function(visits) {\n}\n");
    write("README.md", format!("{readme}{}\n{}\n", crate::guide::BEGIN, crate::guide::END).as_bytes());
    write("docs/images/start.png", &crate::guide::encode(&drawn(3)).expect("a picture"));
    write("docs/user-guide.md", guide.as_bytes());
    _ = crate::guide::keep_list(&root.to_string_lossy());
}

/// Something that looks like the page of the made-up app: lines on white, with as many of them in colour as asked for.
fn drawn(coloured: usize) -> eframe::egui::ColorImage {
    use eframe::egui::{Color32, ColorImage};
    let (width, height) = (1280, 640);
    let mut image = ColorImage::filled([width, height], Color32::WHITE);
    let mut line = |colour: Color32, thick: f32, at: &dyn Fn(f32) -> f32| {
        for x in 90..width - 50 {
            let (y, next) = (at(x as f32), at(x as f32 + 1.0));
            let half = thick / 2.0 * (1.0 + (next - y).powi(2)).sqrt();
            for row in (y - half - 1.0).max(0.0) as usize..((y + half + 2.0) as usize).min(height) {
                let cover = (half + 0.5 - (row as f32 - y).abs()).clamp(0.0, 1.0);
                let pixel = &mut image.pixels_mut()[row * width + x];
                *pixel = pixel.lerp_to_gamma(colour, cover);
            }
        }
    };
    for i in 0..5 {
        line(Color32::from_gray(232), 2.0, &move |_| 90.0 + 110.0 * i as f32);
    }
    let wave = |top: f32, middle: f32, wide: f32| move |x: f32| 528.0 - top * (-((x - middle) / wide).powi(2)).exp() - 9.0 * (x / 37.0).sin() - 14.0;
    line(Color32::from_gray(200), 5.0, &wave(300.0, 560.0, 230.0));
    let colours = [Color32::from_rgb(0, 99, 200), Color32::from_rgb(196, 98, 28), Color32::from_rgb(40, 130, 90)];
    let waves = [wave(400.0, 700.0, 210.0), wave(270.0, 790.0, 260.0), wave(150.0, 640.0, 330.0)];
    for i in (0..3).rev() {
        line(if i < coloured { colours[i] } else { Color32::from_gray(215) }, 5.0, &waves[i]);
    }
    image
}

/// Nobody is asked for this card: it stands here.
fn made_up_agent() -> crate::a2a::Contact {
    let card = serde_json::json!({
        "name": "Plot Agent",
        "description": "Draws and checks plots in R for reports about public health.",
        "version": "2.1.0",
        "provider": { "organization": "Data Team", "url": "https://example.org" },
        "supportedInterfaces": [{ "url": "https://agents.example.org/a2a", "protocolBinding": "JSONRPC", "protocolVersion": "1.0" }],
        "capabilities": {},
        "securitySchemes": { "token": { "httpAuthSecurityScheme": { "scheme": "Bearer" } } },
        "securityRequirements": [{ "schemes": { "token": { "list": [] } } }],
        "defaultInputModes": ["text/plain"],
        "defaultOutputModes": ["text/plain"],
        "skills": [{ "id": "r", "name": "Draw plots", "description": "", "tags": [] }, { "id": "t", "name": "Write tests", "description": "", "tags": [] }],
    });
    crate::a2a::read_card(&card, "https://agents.example.org/.well-known/agent-card.json").expect("a card")
}

/// A morning with the made-up app, from its first entry to its last.
fn made_up_log() -> Vec<crate::audit::Note> {
    use crate::audit::{Note, Outcome, Sort};
    let root = in_demo("Apps/Flu Report");
    let file = |name: &str| join(&root, name);
    let note = |minutes: i64, sort, what: &str, about: String| Note::new(sort, what).about(about).of(&root).ago(minutes);
    let before = "plot_weeks <- function(visits) {\n}\n";
    let after = "plot_weeks <- function(visits) {\n  ggplot(visits, aes(week, count, colour = clinic)) +\n    geom_line()\n}\n";
    vec![
        note(1_490, Sort::Program, "Opened a project", "Flu Report".into()),
        note(1_488, Sort::Files, "Opened a file", file("scripts/01-load.R")).sum(before.into()),
        note(1_475, Sort::Code, "Ran code", file("scripts/01-load.R")).text("code", "visits <- read.csv(\"data/visits.csv\")").ended(Outcome::Started),
        note(1_475, Sort::Code, "Finished code", file("scripts/01-load.R")).ended(Outcome::Failed("The code ended with an error.".into())),
        note(1_460, Sort::Settings, "Changed a setting", "code help".into()).with("change", serde_json::json!({ "was": false, "is": true })),
        note(58, Sort::Agents, "Asked an agent", "Plot visits for every week".into()).with("agent", "Claude Code").text("question", "Draw one line for each clinic."),
        note(57, Sort::Left, "Sent to agents", "Claude Code".into()).with("what", serde_json::json!(["R/plot_weeks.R"])).with("bytes", 612),
        note(55, Sort::Agents, "Did a step", "Read R/plot_weeks.R".into()).by("Claude Code"),
        note(52, Sort::Agents, "Accepted what an agent proposed", "R/plot_weeks.R".into()).with("agent", "Claude Code").with("lines added", 3).with("lines removed", 1),
        note(41, Sort::Files, "Saved a file", file("R/plot_weeks.R")).lines(before, after).sum(after.into()),
        note(38, Sort::Code, "Ran code", file("R/plot_weeks.R")).text("code", after).ended(Outcome::Started),
        note(38, Sort::Code, "Finished code", file("R/plot_weeks.R")).with("plots", 1),
        note(30, Sort::Left, "Kept from agents", "Claude Code".into()).with("what", serde_json::json!(["data/visits.csv"])).ended(Outcome::Refused("It holds data, and data stays here.".into())),
        note(22, Sort::Plans, "Changed the board", "FR-7 Plot visits for every week".into()).with("changes", serde_json::json!(["− state: doing", "+ state: done"])),
        note(12, Sort::Git, "Committed files", "FR-7 Plot visits for every week".into()).with("commit", "3f9c1d7e0b52a86f4d1c9e7702b8a5d64e13f0aa").with("files", serde_json::json!(["R/plot_weeks.R", "board/FR-7.md"])),
        note(11, Sort::Git, "Pushed to the server", "Everything is on git.example.org/team/flu-report".into()),
    ]
}

fn made_up_history() -> Vec<history::Entry> {
    use crate::history::{Decision, Entry, Sort};
    let now = chrono::Local::now();
    let entry = |hours: i64, agent: &str, task: Option<(&str, &str)>, sort, name: &str, why: &str, before: &str, after: &str, checks: Option<&str>, decision| {
        let lines = crate::agent::compare(before, after);
        let count = |kind| lines.iter().filter(|l| l.kind == kind).count();
        let sign = |kind| match kind {
            crate::agent::Kind::Added => '+',
            crate::agent::Kind::Removed => '-',
            crate::agent::Kind::Same => '=',
            crate::agent::Kind::Gap => '~',
        };
        Entry {
            when: (now - chrono::Duration::hours(hours)).to_rfc3339(),
            root: in_demo("Apps/Flu Report"),
            agent: agent.into(),
            task: task.map(|(k, t)| (k.into(), t.into())),
            meets: Vec::new(),
            sort,
            name: name.into(),
            why: vec![why.into()],
            added: count(crate::agent::Kind::Added),
            removed: count(crate::agent::Kind::Removed),
            lines: lines.iter().map(|l| (sign(l.kind), l.number, l.text.clone())).collect(),
            checks: checks.map(str::to_owned),
            decision,
            by: "Ana".into(),
        }
    };
    let plot = "plot_weeks <- function(visits) {\n  ggplot(visits, aes(week, count, colour = clinic)) +\n    geom_line()\n}\n";
    let seven = Some(("FR-7", "Plot visits for every week"));
    let six = Some(("FR-6", "Remove visits that were entered twice"));
    vec![
        entry(0, "Codex", seven, Sort::Change, "R/plot_weeks.R", "The lines have names now, so nobody has to look for a colour in the legend.", plot, &plot.replace("geom_line()\n", "geom_line() +\n    label_lines(visits)\n"), Some("All 42 tests pass with this change."), Decision::Accepted),
        entry(1, "Codex", seven, Sort::NewFile, "R/theme_flu.R", "A theme of its own makes all plots look alike.", "", "theme_flu <- function() {\n  theme_dark() + theme(legend.position = \"none\")\n}\n", Some("3 of 42 tests fail with this change."), Decision::Rejected),
        entry(26, "Claude Code", six, Sort::Change, "scripts/02-clean.R", "Some visits arrive again on Mondays. This keeps the first entry.", "visits <- load()\n", "visits <- load()\nvisits <- visits[!duplicated(visits$id), ]\n", Some("All 41 tests pass with this change."), Decision::Accepted),
        entry(27, "Claude Code", six, Sort::Change, "scripts/01-load.R", "Read the third clinic too.", "a\n", "b\n", None, Decision::Unfit("You wanted this, but the file had changed since.".into())),
        entry(27, "Claude Code", None, Sort::Note, "Visits that arrive twice", "The next project with data from this clinic will meet them as well.", "", "The clinic in the north sends some visits again on Mondays.\n", None, Decision::Accepted),
        entry(52, "Claude Code", None, Sort::Plan, "Plan with 6 items", "Data first, and a first page after one week.", "", "Milestone: A first report\nEpic: Data\nEpic: Report\nTask: Load the visits of three clinics\n", None, Decision::Accepted),
    ]
}

const FAILING: &[&str] = &[
    "test\tfailed\ta week without visits stays in the plot\ttests/testthat/test-weeks.R\t18\t`rows` (`actual`) is not equal to 52 (`expected`).\\n\\n  `actual`: 51\\n`expected`: 52",
    "test\tfailed\tthe north clinic counts once\ttests/testthat/test-weeks.R\t31\t1 is not 2",
];

fn press_tests(app: &mut App, ctx: &Context, failing: &'static [&'static str]) {
    app.checks.runner = Some(pretend_tests(failing));
    if let Some(id) = app.review {
        app.test_changes(ctx, id);
    }
}

/// Tests with results that are made up. The last one of those that fail has failed before.
fn pretend_tests(failing: &'static [&'static str]) -> crate::checks::Runner {
    Arc::new(move |job, _, hear| {
        if job.copy.is_none() {
            return Ok(());
        }
        hear("tool\ttestthat 3.3.2, R 4.6.2");
        if job.lines.iter().any(|l| l.starts_with("only")) {
            failing.last().into_iter().for_each(|f| hear(f));
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        for i in 0..42 - failing.len() {
            hear(&format!("test\tpassed\ttest {i}\ttests/testthat/test-weeks.R\t{i}\t"));
        }
        failing.iter().for_each(|f| hear(f));
        if !failing.is_empty() {
            hear("remark\tR/weeks_of.R\t3\tKeep lines shorter than 80 characters.");
        }
        Ok(())
    })
}

/// A session that is about to pause, with what it says then and what variables there are.
fn demo_debugging(app: &mut App, ctx: &Context, language: Language, file: &str, says: &'static [&'static str]) {
    use std::io::{BufRead, BufReader, Write, pipe};
    let (requests, input) = pipe().expect("a pipe can be made");
    let (output, mut replies) = pipe().expect("a pipe can be made");
    let folder = in_demo("Apps/Weekly Visits");
    let here = app.docs.iter().filter_map(|d| d.path.clone()).find(|p| p.ends_with(file)).unwrap_or_default().replace('\\', "\\\\");
    std::thread::spawn(move || {
        _ = writeln!(replies, "\u{1e}ready {}", if language == Language::R { "4.6.2" } else { "3.14.11" });
        for request in BufReader::new(requests).lines().map_while(Result::ok) {
            let fields: Vec<&str> = request.split('\t').collect();
            _ = match fields.get(1).copied() {
                Some("debug") => writeln!(replies, "{}", says[0].replace("{here}", &here)),
                Some("names") => writeln!(replies, "{}", says[1]),
                Some("part") => writeln!(replies, "[1] 41\n\u{1e}done {}", fields[0]),
                _ => Ok(()),
            };
        }
    });
    let ctx = ctx.clone();
    app.sessions.retain(|s| s.language != language);
    app.sessions.push(crate::session::Session::pretend(language, folder, input, output, move || ctx.request_repaint()));
}

/// A file with made-up visits to made-up clinics.
fn demo_values() {
    let mut text = String::from("visit,week,clinic,reason,age group,waited (min),comes back\n");
    let mut seed = 7u32;
    let mut roll = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) % n
    };
    for i in 1..=48_210 {
        let clinic = ["North", "Harbour", "Old Town", "Riverside", "University"][roll(5) as usize];
        let reason = ["Flu shot", "Fever", "Cough", "Check-up", "Flu, suspected"][roll(5) as usize];
        let reason = if reason.contains(',') { format!("\"{reason}\"") } else { reason.into() };
        let age = ["0–4", "5–17", "18–49", "50–64", "65+"][roll(5) as usize];
        let waited = if roll(20) == 0 { String::new() } else { (3 + roll(40) + roll(60)).to_string() };
        text += &format!("{i},{},{clinic},{reason},{age},{waited},{}\n", 1 + i / 928, ["yes", "no"][roll(2) as usize]);
    }
    std::fs::write(in_demo("Apps/Flu Watch/data/encounters.csv"), text).expect("the demo can be written");
    let report = "---\ntitle: Flu This Winter\nformat: html\n---\n\n# Flu this winter\n\nEvery week the clinics report how many people came with a fever. This page shows where the season stands.\n\n```{r}\n#| label: weeks\nvisits <- read.csv(\"data/encounters.csv\")\nweeks <- aggregate(visit ~ week, visits, length)\n```\n\nThe number of visits per week says more than any single day:\n\n```{r, fig.height=3}\nplot(weeks, type = \"l\", col = \"steelblue\")\n```\n\nThe forecast takes a few minutes, so it only runs by hand.\n\n```{r, eval=FALSE}\nsource(\"R/forecast.R\")\n```\n";
    std::fs::write(in_demo("Apps/Flu Watch/winter.qmd"), report).expect("the demo can be written");
    let cell = |kind: &str, text: &str| {
        let mut cell = serde_json::json!({ "cell_type": kind, "metadata": {}, "source": text.split_inclusive('\n').collect::<Vec<_>>() });
        if kind == "code" {
            cell["outputs"] = serde_json::json!([]);
            cell["execution_count"] = serde_json::Value::Null;
        }
        cell
    };
    let cells = [
        cell("markdown", "# Waiting times\n\nHow long do people wait, and does it differ between the clinics?"),
        cell("code", "import pandas as pd\n\nvisits = pd.read_csv(\"data/encounters.csv\")\nvisits.shape"),
        cell("markdown", "Half of all people wait shorter than the **median**, so a few very long waits don't change it."),
        cell("code", "waits = visits.groupby(\"clinic\")[\"waited (min)\"].median()\nwaits.sort_values()"),
        cell("code", "waits.plot.barh(color=\"steelblue\")"),
    ];
    let python = serde_json::json!({ "language_info": { "name": "python" } });
    let notebook = serde_json::json!({ "cells": cells, "metadata": python, "nbformat": 4, "nbformat_minor": 5 });
    std::fs::write(in_demo("Apps/Flu Watch/waiting-times.ipynb"), serde_json::to_string_pretty(&notebook).unwrap()).expect("the demo can be written");
}

/// A change that the agent of the first task proposes.
fn propose(app: &mut App, ctx: &Context, name: &str, text: &str) {
    let task = &app.agents.tasks[0];
    let what = What::File { name: name.into(), text: text.into() };
    let letter = Letter { id: format!("0000000001-{}-{name}", task.token), agent: task.who.name().into(), by: Some(task.token.clone()), root: task.root.clone(), why: String::new(), task: None, what, answer: Answer::Waiting, checks: None };
    app.receive(ctx, vec![letter]);
}

fn made_up_keys() -> Vec<crate::hub::Key> {
    [("id_ed25519", "Ed25519"), ("id_rsa", "RSA")].map(|(name, kind)| crate::hub::Key { name: name.into(), kind, line: "made up".into() }).into()
}

/// A pretend language server for the small project.
fn demo_help(app: &mut App, ctx: &Context) {
    app.run(ctx, Command::LightAppearance);
    app.find = None;
    app.beside = None;
    let folder = app.workspace.as_ref().unwrap().root.clone();
    app.pretend_help(ctx, Language::Python, &folder);
    app.open(ctx, in_demo("Apps/Weekly Visits/scripts/03-count.py"));
}

fn put_cursor(app: &mut App, before: &str) {
    let doc = app.active_doc().expect("a document is open");
    let at = doc.text.find(before).map_or(0, |b| doc.text[..b].chars().count()) + 3;
    doc.cursor = at..at;
    doc.jump = Some(at..at);
}

/// Write something behind a text, as if somebody had typed it.
fn type_at(app: &mut App, after: &str, new: &str) {
    let doc = app.active_doc().expect("a document is open");
    let byte = doc.text.find(after).expect("the text is there") + after.len();
    let byte = if new.starts_with(' ') { doc.text[..byte].rfind('\n').expect("not the first line") + 1 } else { byte };
    doc.text.insert_str(byte, new);
    let at = doc.text[..byte + new.len()].chars().count();
    doc.touch();
    doc.cursor = at..at;
    doc.jump = Some(at..at);
    doc.focus = true;
}

/// A small project with a few scripts. The numbers in it are made up.
fn demo_scripts() {
    let files = [
        ("README.md", "# Weekly Visits\n\nCounts the visits of every clinic for each week, and marks weeks that are higher than usual.\n\n## Steps\n\n1. `01-load.R` reads the files that the clinics send.\n2. `02-clean.R` removes visits that a clinic sent twice.\n3. `03-count.py` counts them for each week.\n"),
        ("scripts/01-load.R", "# Read one file for each clinic.\nread_clinic <- function(name) {\n  path <- file.path(\"data\", \"raw\", paste0(name, \".csv\"))\n  visits <- read.csv(path)\n  visits$clinic <- name\n  visits\n}\n\nclinics <- c(\"north\", \"harbour\", \"hill\")\nvisits <- do.call(rbind, lapply(clinics, read_clinic))\n"),
        ("scripts/02-clean.R", "source(\"scripts/01-load.R\")\n\n# The clinic in the north sends some visits again on Mondays.\nremove_twice <- function(visits) {\n  key <- paste(visits$clinic, visits$date, visits$number)\n  visits[!duplicated(key), ]\n}\n\nbefore <- nrow(visits)\nvisits <- remove_twice(visits)\nmessage(before - nrow(visits), \" visits were there twice\")\n\nvisits$week <- as.integer(format(as.Date(visits$date), \"%V\"))\nby_clinic <- aggregate(number ~ clinic + week, data = visits, FUN = length)\n"),
        ("scripts/03-count.py", "\"\"\"Count the visits of each clinic for every week.\"\"\"\n\nfrom collections import Counter\n\n\ndef count(visits):\n    \"\"\"Return the number of visits for each clinic and week.\"\"\"\n    weeks = Counter()\n    for visit in visits:\n        weeks[visit[\"clinic\"], visit[\"week\"]] += 1\n    return weeks\n\n\ndef higher_than_usual(weeks, usual):\n    \"\"\"Find weeks with more than one and a half times the usual visits.\"\"\"\n    return [week for week, visits in weeks.items() if visits > 1.5 * usual]\n"),
    ];
    for (name, text) in files {
        let path = PathBuf::from(in_demo("Apps/Weekly Visits")).join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).and_then(|()| std::fs::write(&path, text)).expect("the demo can be written");
    }
}

/// Every kind once, in every state. None of the services exists.
fn made_up_integrations(app: &mut App) {
    use integrations::{Integration, Kind::{Key, Login, OAuth, Other}, made_up};
    let here = in_demo("Apps/Flu Report");
    let other = in_demo("Together/Vaccine Uptake");
    let names = |all: &[&str]| all.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let one = |id: &str, name: &str, kind, variables: &[&str], everywhere: bool, projects: &[&String]| Integration {
        id: id.into(),
        name: name.into(),
        kind,
        variables: names(variables),
        provider: (kind == OAuth).then(|| oauth::Provider { address: "https://login.example.org".into(), client: "chevron".into(), ..Default::default() }),
        everywhere,
        projects: projects.iter().map(|p| (*p).clone()).collect(),
    };
    let day = 24 * 60 * 60;
    let redcap = one("redcap", "REDCap", Key, &["REDCAP_API_KEY", "REDCAP_URL"], false, &[&here, &other]);
    made_up(&redcap, &[("REDCAP_URL", "https://redcap.example.org/api/")], None, false);
    let warehouse = one("warehouse", "Data Warehouse", Login, &["WAREHOUSE_USER", "WAREHOUSE_PASSWORD", "WAREHOUSE_SERVER"], true, &[]);
    made_up(&warehouse, &[("WAREHOUSE_USER", "areyes"), ("WAREHOUSE_SERVER", "warehouse.example.org")], None, false);
    let graph = one("graph", "Microsoft Graph", OAuth, &["GRAPH_ACCESS_TOKEN"], false, &[&here]);
    made_up(&graph, &[], Some(oauth::now() + 3000), true);
    let census = one("census", "Census", Other, &["CENSUS_API_KEY"], false, &[&other]);
    made_up(&census, &[], None, false);
    let survey = one("survey", "Survey Tool", OAuth, &["SURVEY_ACCESS_TOKEN"], false, &[&here]);
    made_up(&survey, &[], Some(oauth::now() - day), false);
    app.settings.integrations = vec![redcap, warehouse, graph, census, survey];
    app.settings.accounts = made_up_accounts();
    app.settings.accounts.pop();
    app.settings.connect = Some(("https://connect.example.org".into(), "areyes".into()));
}

/// A plan as large as they get in a department that has used the same tool for years.
fn demo_large() -> String {
    let root = in_demo("Large/Warehouse");
    // Made by an earlier round of pictures.
    _ = std::fs::remove_dir_all(&root);
    let board = PathBuf::from(&root).join("board");
    std::fs::create_dir_all(&board).expect("the demo can be written");
    let write = |number: usize, head: String, title: String| std::fs::write(board.join(format!("WA-{number}.md")), format!("---\n{head}\norder: {number}\n---\n\n# {title}\n")).expect("the demo can be written");
    let topics = ["Claims", "Members", "Providers", "Pharmacy", "Laboratory", "Referrals", "Quality", "Finance"];
    (1..=9).for_each(|i| write(i, format!("kind: milestone\ndue: 2027-0{i}-15"), format!("Release {i}")));
    (0..60).for_each(|i| write(i + 10, format!("kind: epic\npart of: WA-{}", i % 9 + 1), format!("{} {}", topics[i % 8], ["loading", "checks", "history", "reports"][i / 8 % 4])));
    for i in 0..500 {
        let state = ["to do", "done", "doing", "done", "review", "done", "done"][i % 7];
        write(i + 70, format!("kind: task\nstate: {state}\npart of: WA-{}\nwho: {}", i % 60 + 10, ["Ana Reyes", "Bo Li", "Sam Okafor"][i % 3]), format!("{} table {}", topics[i % 8], i / 8 + 1));
    }
    root
}

fn made_up_accounts() -> Vec<Account> {
    let account = |service, server: &str| Account { service, server: server.into(), user: "Ana Reyes".into() };
    vec![account(Service::Azure, "https://dev.azure.com/example"), account(Service::Wrike, "https://www.wrike.com"), account(Service::Tdx, "https://example.teamdynamix.com/TDWebApi")]
}

/// A few projects with plans in different places. Everything about them is invented.
fn demo_together(app: &mut App) {
    use crate::board::{self, Item, Kind::{self, Epic, Milestone, Task}, State::{self, Doing, Done, Review, ToDo}};
    use crate::source::{self, Source};
    let top = in_demo("Together");
    // Made by an earlier round of pictures.
    _ = std::fs::remove_dir_all(&top);
    let day = |days: i64| (chrono::Local::now().date_naive() + chrono::Duration::days(days)).to_string();
    let service = |service: Service, id: &str, name: &str| {
        let server = made_up_accounts().into_iter().find(|a| a.service == service).unwrap().server;
        Some(Source { service, server, id: id.into(), name: name.into(), everything: false, left_out: Vec::new() })
    };
    type Line<'a> = (Kind, State, &'a str, &'a str, Option<i64>, &'a str);
    let make = |project: &str, letters: &str, from: Option<Source>, lines: &[Line]| {
        let root = join(&top, project);
        std::fs::create_dir_all(&root).expect("the demo can be written");
        std::fs::write(PathBuf::from(&root).join("README.md"), format!("# {project}\n")).expect("the demo can be written");
        for (i, (kind, state, title, who, due, part_of)) in lines.iter().enumerate() {
            let number = i + 1;
            let url = from.as_ref().map(|s| match s.service {
                Service::Azure => format!("{}/{}/_workitems/edit/{}", s.server, source::escape(&s.name), 4100 + number),
                Service::Tdx => format!("{}/api/projects/7/plans/{}/tasks/{}", s.server, s.id, 900 + number),
                Service::Wrike => format!("https://www.wrike.com/open.htm?id={}#IEAA{number}", 7000 + number),
            });
            let mut item = Item { kind: *kind, state: *state, title: (*title).into(), order: number as f64, from: url, ..Default::default() };
            item.who = Some((*who).to_owned()).filter(|w| !w.is_empty());
            item.part_of = Some((*part_of).to_owned()).filter(|p| !p.is_empty());
            item.due = due.map(|d| day(d).parse().unwrap());
            item.seen = if from.is_some() { source::marks(&item).join(" ") } else { String::new() };
            board::put(&root, &format!("{letters}-{number}"), &item).expect("the demo can be written");
        }
        if let Some(from) = from {
            source::change_sources(&root, |all| all.push(from.clone())).expect("the demo can be written");
        }
        root
    };
    let flu = make("Flu Report", "FR", service(Service::Azure, "flu", "Flu Report"), &[
        (Milestone, ToDo, "A first report", "", Some(18), ""),
        (Epic, ToDo, "Data", "", None, "FR-1"),
        (Epic, ToDo, "Report", "", None, "FR-1"),
        (Task, Done, "Load the visits of three clinics", "Ana Reyes", None, "FR-2"),
        (Task, Review, "Remove visits that were entered twice", "Claude Code", None, "FR-2"),
        (Task, Doing, "Plot visits for every week", "Codex", Some(9), "FR-3"),
        (Task, ToDo, "Compare with last winter", "", None, "FR-3"),
        (Task, ToDo, "Write the first paragraph", "Ana Reyes", Some(12), "FR-3"),
    ]);
    make("Clinic Openings", "CO", service(Service::Wrike, "folders/A1", "Clinic Openings"), &[
        (Milestone, ToDo, "Harbour clinic opens", "", Some(40), ""),
        (Task, Done, "Agree on the opening hours", "Maria Santos", None, "CO-1"),
        (Task, Done, "Order the furniture", "Maria Santos", None, "CO-1"),
        (Task, Done, "Hire two nurses", "Sam Okafor", None, "CO-1"),
        (Task, Doing, "Connect the phones", "Sam Okafor", Some(-2), "CO-1"),
        (Task, ToDo, "Tell the neighbours", "Maria Santos", Some(20), "CO-1"),
    ]);
    let uptake = make("Vaccine Uptake", "VU", service(Service::Tdx, "20", "Uptake 2027"), &[
        (Milestone, ToDo, "Numbers for the board meeting", "", Some(-1), ""),
        (Task, Done, "Collect the counts", "Ana Reyes", None, "VU-1"),
        (Task, Doing, "Check them against last year", "Ana Reyes", None, "VU-1"),
        (Task, ToDo, "Make the slides", "Bo Li", None, "VU-1"),
    ]);
    make("Weather Station", "WS", None, &[
        (Milestone, ToDo, "Hourly readings without gaps", "", Some(66), ""),
        (Task, Done, "Drop readings that came twice", "Claude Code", None, "WS-1"),
        (Task, Review, "Fill short gaps", "Claude Code", None, "WS-1"),
        (Task, ToDo, "Mark stations that are silent", "", None, "WS-1"),
    ]);
    make("Station Map", "SM", None, &[]);
    // What the user and an agent changed since then.
    let change = |root: &str, key: &str, act: &dyn Fn(&mut Item)| board::change(root, key, |i| { act(i); Ok(()) }).expect("the demo can be written");
    change(&flu, "FR-5", &|i| i.state = Done);
    change(&flu, "FR-6", &|i| (i.state, i.due) = (Review, Some(day(7).parse().unwrap())));
    change(&uptake, "VU-4", &|i| i.state = Doing);
    let new = Item { title: "Add the clinic at the harbour".into(), text: "It opens soon, and its first weeks should not look like a gap.".into(), order: 9.0, part_of: Some("FR-2".into()), points: vec![(false, "It appears in every plot".into())], ..Default::default() };
    board::add(&flu, "FR", &new).expect("the demo can be written");
    app.settings.home = Some(top);
    app.settings.recent.clear();
    app.settings.name = Some("Ana Reyes".into());
    app.settings.accounts = made_up_accounts();
    let roots: Vec<String> = ["Flu Report", "Clinic Openings", "Vaccine Uptake", "Weather Station", "Station Map"].iter().map(|n| in_demo(&format!("Together/{n}"))).collect();
    app.pretend_updated(&roots);
    app.projects = roots;
}

fn made_up_git(app: &mut App, look: Look) {
    app.front();
    app.repo.shown = true;
    app.repo.root = in_demo("Apps/Flu Report");
    app.repo.look = Some(Ok(look));
}

/// A project in the middle of its work. Everything on this board is invented.
fn demo_board() {
    let items = [
        ("FR-1", "kind: milestone\ndue: 2027-01-29", "A first report", "Three clinics, one page. Good enough to show at the Monday meeting."),
        ("FR-2", "kind: milestone\ndue: 2027-03-12", "Every clinic, every week", "It updates itself, and nobody has to start it."),
        ("FR-3", "kind: epic\npart of: FR-1", "Data", ""),
        ("FR-4", "kind: epic\npart of: FR-1", "Report", ""),
        ("FR-5", "kind: task\nstate: done\npart of: FR-3\nwho: Claude Code\norder: 1", "Load the visits of three clinics", ""),
        ("FR-6", "kind: task\nstate: review\npart of: FR-3\nwho: Claude Code\norder: 2", "Remove visits that were entered twice", "The clinic in the north sends some visits again on Mondays. Keep the first entry.\n\n## Done when\n\n- [x] No visit is there twice\n- [x] A test shows it with ten made-up visits\n- [ ] The report says how many were removed\n\n## Log\n\n- 2026-12-21 09:12 Claude Code: Started\n- 2026-12-21 09:31 Claude Code: Duplicates are gone. 41 of 5,210 visits were entered twice.\n- 2026-12-21 10:05 Ana: Please also say so in the report."),
        ("FR-7", "kind: task\nstate: doing\npart of: FR-4\nwho: Codex\norder: 1", "Plot visits for every week", "\n## Done when\n\n- [x] One line for each clinic\n- [ ] The lines have labels"),
        ("FR-8", "kind: task\nstate: doing\npart of: FR-4\nwho: Ana\ndue: 2027-01-15\norder: 2", "Write the first paragraph", ""),
        ("FR-9", "kind: task\npart of: FR-4\nafter: FR-7\norder: 1", "Compare with last winter", "\n## Done when\n\n- [ ] Both winters are in one plot\n- [ ] Weeks line up"),
        ("FR-10", "kind: task\npart of: FR-3\norder: 2", "Add the clinic at the harbour", ""),
        ("FR-11", "kind: task\npart of: FR-2\nafter: FR-10\norder: 3", "Run the report every Monday morning", ""),
        ("FR-12", "kind: task\nstate: done\npart of: FR-3\nwho: Ana\norder: 2", "Agree on which visits count", ""),
    ];
    let files = items.iter().map(|(key, head, title, text)| (format!("Apps/Flu Report/board/{key}.md"), format!("---\n{head}\n---\n\n# {title}\n\n{text}\n")));
    let others = [("Apps/Flu Report/README.md", "# Flu Report\n\nShows how many people visit the clinics with the flu.\n"), ("Apps/Flu Report/scripts/01-load.R", "visits <- read.csv(\"data/raw/visits.csv\")\n"), ("Apps/Empty Board/README.md", "# Empty Board\n")];
    for (name, text) in files.chain(others.map(|(name, text)| (name.to_owned(), text.to_owned()))) {
        let path = PathBuf::from(in_demo(&name));
        let written = std::fs::create_dir_all(path.parent().expect("a folder")).and_then(|()| std::fs::write(&path, text));
        written.expect("the demo can be written");
    }
}

fn made_up_plan() -> Letter {
    let idea = |id: &str, kind, title: &str, part_of: &str, points: &[&str]| Idea {
        id: id.into(),
        kind,
        title: title.into(),
        part_of: Some(part_of.to_owned()).filter(|p| !p.is_empty()),
        done_when: points.iter().map(|p| (*p).to_owned()).collect(),
        ..Default::default()
    };
    use crate::board::Kind::{Epic, Milestone, Task};
    let ideas = vec![
        idea("alert", Milestone, "The clinics hear of a wave early", "", &[]),
        idea("signal", Epic, "Signal", "alert", &[]),
        idea("normal", Task, "Work out how many visits are normal for each week", "signal", &["It uses the last five winters", "Holidays do not count as quiet weeks"]),
        idea("above", Task, "Mark the weeks that are clearly above that", "signal", &["Last winter's wave is marked in its first two weeks"]),
        idea("mail", Task, "Write to the clinics when a week is marked", "alert", &["The text says what to do", "Nobody gets it twice"]),
    ];
    Letter { id: "0000000009-plan".into(), agent: "Claude Code".into(), by: None, root: in_demo("Apps/Flu Report"), why: "The report shows a wave when it is over. These steps warn the clinics when one begins.".into(), task: None, what: What::Plan { ideas }, answer: Answer::Waiting, checks: None }
}

/// More made-up projects, to see clusters. They are kept apart from the others.
const MANY: &[(&str, &str)] = &[
    ("Many/Vaccination Reminders", "Reminds patients of flu vaccinations at the clinic. Nurses check each appointment before visits."),
    ("Many/Clinic Waiting Times", "Measures how long patients wait at the clinic between appointment and nurse. Mornings have the most visits."),
    ("Many/Missed Appointments", "Finds out which patients miss an appointment at the clinic, and whether reminders and shorter waiting help. Rain matters too."),
    ("Many/Referral Tracker", "Follows referrals from the clinic to hospitals until patients had their appointment. Nurses close each referral."),
    ("Many/Bus Arrivals", "Predicts when buses reach each stop on their route. Traffic and road repairs cause most delays."),
    ("Many/Bike Counts", "Counts bikes on each road from sensors. Traffic falls when it rains, and weather stations explain most of it."),
    ("Many/Route Planner", "Plans the shortest route by bus and bike. Uses traffic, delays and closed roads."),
    ("Many/Road Repairs", "Lists road repairs, their budget and the traffic delays they cause. Payments to vendors follow the invoice."),
    ("Many/Monthly Ledger", "Closes the ledger each month. Compares the budget with payments and expenses."),
    ("Many/Vendor Payments", "Matches each invoice with payments to vendors, and posts them to the ledger."),
    ("Many/Travel Expenses", "Checks travel expenses against the budget, one invoice at a time, before they reach the ledger."),
    ("Many/Grant Budget", "Splits the grant budget over quarters. Expenses and payments come from the ledger."),
];

/// The sheet as it looks while a server that does not exist is at work.
fn pretend_deployment(app: &mut App, step: &str, log: &[&str], end: Option<Result<(), Trouble>>) {
    let progress = deploy::Progress { step: step.into(), log: log.iter().map(|l| (*l).to_owned()).collect(), end, ..Default::default() };
    app.busy += progress.end.is_none() as usize;
    if let Some(deploy) = &mut app.deploy {
        deploy.running = Some(Arc::new(Mutex::new(progress)));
    }
}

const SERVER_LOG: [&str; 6] = [
    "Building Shiny application...",
    "Bundle created with R version 4.6.2 is compatible with environment Local with R version 4.6.2",
    "Installing shiny (1.11.1) ...",
    "Installing bslib (0.9.0) ...",
    "Installing ggplot2 (4.0.0) ...",
    "Completed packages build",
];

fn flu_season(kind: Kind) -> Draft {
    Draft { name: "Flu Season".into(), about: "Shows how flu visits changed from week to week".into(), goal: "A first report for three clinics".into(), kind, ..Default::default() }
}

/// The folder of a made-up project, or of the notes.
fn in_demo(name: &str) -> String {
    let top = join(&join(&folder(), "target"), "uat-demo");
    match name {
        "" => join(&top, "Projects"),
        name if ["Notes", "Many/", "Team", "Apps", "R/", "Requests", "Together", "Large/", "Nothing here"].iter().any(|n| name.starts_with(n)) => join(&top, name),
        name => join(&join(&top, "Projects"), name),
    }
}

/// Writes the made-up projects. Everything in them is invented.
/// A page with everything that a page can have.
const PAGE: &str = "# How the forecast works

The model reads **twelve stations** every hour and says how likely rain is in the next six. It is described in [the plan](../README.md), and its code is in `forecast.py`.

> [!NOTE]
> All numbers on this page are made up. They show what the page looks like, and nothing else.

## What happens every hour

1. The readings of the last day are loaded.
2. Stations that report twice are counted once.
   - The later reading stays.
   - A station that is silent for ~~two~~ three hours is left out.
3. The model is fitted again[^fit].

![Rain in the last day, by hour](<rain by hour.png>)

## What the parts mean

| Part | Unit | Weight |
|:-----|:----:|-------:|
| Pressure | hPa | 0.42 |
| Humidity | % | 0.31 |
| Wind from the west | m/s | 0.18 |

The chance of rain follows from all of them:

$$\\log\\left(\\frac{p}{1-p}\\right) = \\beta_0 + \\sum_{i=1}^{n} \\beta_i x_i$$

Here $x_i$ is the reading of a station, and $\\beta_i$ its weight.

```python
def chance(readings, weights):
    \"\"\"How likely rain is in the next six hours.\"\"\"
    score = sum(w * r for w, r in zip(weights, readings))
    return 1 / (1 + math.exp(-score))  # between 0 and 1
```

## What is still open

- [x] Drop the duplicates
- [x] Compare with last winter
- [ ] Ask the harbour for its readings
- [ ] Write about it on https://example.org/rain

### Words

The forecast looks at a *region*, which is a group of stations that are no more than 40 km apart.

[^fit]: Not from the start. It goes on from the weights of the hour before.
";

const ANSWER: &str = "## Three stations are left out

They were silent for more than **three hours**, and `drop_silent` in [forecast.py](forecast.py#L12) removes them before the model sees anything.

1. **Harbour**: no readings since 04:00
2. **North Pier**: sends the same value every hour

| Station | Last reading |
|:--|--:|
| Harbour | 04:00 |
| North Pier | 06:00 |

To keep them, raise the limit:

```python
readings = drop_silent(readings, hours=6)
```

- [x] Looked at the readings
- [ ] Ask who looks after them
";

fn demo() {
    // Made by scene 54 of an earlier run.
    _ = std::fs::remove_dir_all(in_demo("Flu Season"));
    let files = [
        ("Weather Station/README.md", "# Weather Station\n\nCollects hourly readings from the coastal stations. Runs every night.\n"),
        ("Weather Station/clean.py", "import pandas as pd\n\n\ndef drop_duplicate_readings(frame):\n    \"\"\"Stations report twice around midnight. Keep the first reading.\"\"\"\n    frame = frame.sort_values([\"station\", \"time\"])\n    return frame.drop_duplicates([\"station\", \"time\"], keep=\"first\")\n\n\ndef load_readings(path):\n    frame = pd.read_csv(path, parse_dates=[\"time\"])\n    return drop_duplicate_readings(frame)\n"),
        ("Air Quality/README.md", "# Air Quality\n\nCompares particle counts between neighbourhoods.\n"),
        ("Air Quality/compare.R", "library(ggplot2)\n\n# One row for each station and day.\ndaily <- aggregate(count ~ station + day, readings, median)\nggplot(daily, aes(day, count, colour = station)) + geom_line()\n"),
        ("Station Map/README.md", "# Station Map\n\nShows every station on a map, with its last reading.\n"),
        ("Station Map/map.js", "export function drawStation(map, station) {\n  return map.circle(station.at, { radius: 6 });\n}\n"),
        ("Rain Forecast/README.md", "# Rain Forecast\n\nPredicts tomorrow's rain from today's readings.\n"),
        ("Rain Forecast/forecast.py", "# Predict tomorrow's rain from the station readings.\n\nreadings = None\n"),
        ("Notes/Cleaning station data.md", "# Cleaning station data\n\nProject: [[Weather Station]]\n\nStations report **twice around midnight**, once for each day. Keep the first reading, never the average. #data-quality\n\nThe rule comes from [[Station rules]], and [[Air Quality]] needs it too.\n"),
        ("Notes/Station rules.md", "# Station rules\n\nA station that has been silent for six hours counts as closed. #data-quality #stations\n\nSee also [[Station Map]] and [[Calibration schedule]].\n"),
        ("Notes/Chart style.md", "# Chart style\n\nOne idea for each chart. Label the lines, and leave out the legend. #writing\n\nUsed in [[Air Quality]] and [[Rain Forecast]].\n"),
        ("Notes/Rain model.md", "# Rain model\n\nProject: [[Rain Forecast]]\n\nStart with yesterday's rain as the forecast. A model has to beat that first. #models\n"),
    ];
    for (name, text) in files {
        let path = PathBuf::from(in_demo(name));
        let written = std::fs::create_dir_all(path.parent().expect("a folder")).and_then(|()| std::fs::write(&path, text));
        written.expect("the demo can be written");
        // Some of it is not from today.
        let days = match name.split('/').next() {
            Some("Weather Station") => 900,
            Some("Air Quality") => 70,
            Some("Notes") => name.len() as u64,
            _ => continue,
        };
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 24 * 3600);
        _ = std::fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(then));
    }
    let team = [
        ("Team/Vaccine Uptake/README.md", "# Vaccine Uptake\n\nShows which neighbourhoods are behind with flu vaccinations.\n"),
        ("Team/Vaccine Uptake/uptake.R", "library(dplyr)\n\n# One row for each clinic and week.\nuptake <- visits |>\n  filter(kind == \"flu vaccination\") |>\n  count(clinic, week)\n\n# Compare with the same week last year.\nchange <- uptake |>\n  group_by(clinic) |>\n  mutate(change = n / lag(n, 52) - 1)\n"),
        ("Team/Vaccine Uptake/chart.R", "library(ggplot2)\n\nggplot(change, aes(week, change)) + geom_line()\n"),
        ("Team/Vaccine Uptake/report.qmd", "# Vaccine uptake\n\nWritten together.\n"),
        ("Team/Clinic Capacity/README.md", "# Clinic Capacity\n\nPlans how many nurses each clinic needs.\n"),
        ("Many/Clinic Waiting Times/.gitignore", "/data/\n"),
        ("Many/Clinic Waiting Times/data/waiting.csv", "minutes\n12\n"),
        ("Many/Clinic Waiting Times/waiting.R", "median(waiting$minutes)\n"),
        ("Many/Clinic Waiting Times/output/table.csv", "clinic,minutes\nNorth,12\n"),
        ("Many/Clinic Waiting Times/slides.pptx", "not really\n"),
        // Two colleagues who do not exist.
        ("Team/Vaccine Uptake/.chevron/people/maria example 1.json", "{\"name\":\"Maria\",\"file\":\"uptake.R\",\"editing\":true}"),
        ("Team/Vaccine Uptake/.chevron/people/sam example 1.json", "{\"name\":\"Sam\",\"file\":\"report.qmd\",\"editing\":false}"),
    ];
    for (name, text) in team {
        let path = PathBuf::from(in_demo(name));
        let written = std::fs::create_dir_all(path.parent().expect("a folder")).and_then(|()| std::fs::write(&path, text));
        written.expect("the demo can be written");
    }
    let app = [
        ("Apps/Flu Watch/app.R", "library(shiny)\nlibrary(bslib)\nlibrary(ggplot2)\n\nclinics <- read.csv(\"data/clinics.csv\")\n\nui <- page_sidebar(\n  title = \"Flu Watch\",\n  sidebar = sidebar(selectInput(\"clinic\", \"Clinic\", clinics$name)),\n  plotOutput(\"weeks\")\n)\n\nserver <- function(input, output) {\n  output$weeks <- renderPlot(plot_weeks(input$clinic))\n}\n\nshinyApp(ui, server)\n"),
        ("Apps/Flu Watch/R/plot_weeks.R", "plot_weeks <- function(clinic) {\n  ggplot(weeks_of(clinic), aes(week, visits)) + geom_line()\n}\n"),
        ("Apps/Flu Watch/www/style.css", "h1 { font-weight: 600; }\n"),
        ("Apps/Flu Watch/data/clinics.csv", "name\nNorth\nHarbour\n"),
        ("Apps/Flu Watch/data/visits.csv", "week,visits\n1,12\n"),
        ("Apps/Flu Watch/.Renviron", "DATABASE=example\n"),
        ("Apps/Flu Watch/summary.qmd", "---\ntitle: Flu This Winter\n---\n\nText.\n"),
        // Enough of an R library to see which packages the app needs. There is no R here.
        ("R/library/base/DESCRIPTION", "Package: base\nVersion: 4.6.2\nPriority: base\n"),
        ("R/library/shiny/DESCRIPTION", "Package: shiny\nVersion: 1.11.1\nImports: htmltools, R6\nRepository: CRAN\n"),
        ("R/library/bslib/DESCRIPTION", "Package: bslib\nVersion: 0.9.0\nImports: htmltools, sass\nRepository: CRAN\n"),
        ("R/library/ggplot2/DESCRIPTION", "Package: ggplot2\nVersion: 4.0.0\nImports: scales\nRepository: CRAN\n"),
        ("R/library/htmltools/DESCRIPTION", "Package: htmltools\nVersion: 0.5.8\nRepository: CRAN\n"),
        ("R/library/R6/DESCRIPTION", "Package: R6\nVersion: 2.6.1\nRepository: CRAN\n"),
        ("R/library/sass/DESCRIPTION", "Package: sass\nVersion: 0.4.10\nRepository: CRAN\n"),
        ("R/library/scales/DESCRIPTION", "Package: scales\nVersion: 1.4.0\nRepository: CRAN\n"),
    ];
    for (name, text) in app {
        let path = PathBuf::from(in_demo(name));
        let written = std::fs::create_dir_all(path.parent().expect("a folder")).and_then(|()| std::fs::write(&path, text));
        written.expect("the demo can be written");
    }
    for (name, about) in MANY {
        let path = PathBuf::from(in_demo(name));
        let title = name.trim_start_matches("Many/");
        let written = std::fs::create_dir_all(&path).and_then(|()| std::fs::write(path.join("README.md"), format!("# {title}\n\n{about}\n")));
        written.expect("the demo can be written");
    }
}

fn folder() -> String {
    env!("CARGO_MANIFEST_DIR").into()
}

fn join(dir: &str, name: &str) -> String {
    crate::machine::Machine::Local.join(dir, name)
}

fn target() -> Option<PathBuf> {
    std::env::var_os("CHEVRON_SHOTS").map(PathBuf::from)
}

pub fn wanted() -> bool {
    target().is_some()
}

/// `CHEVRON_FIRST=40` starts with scene 40.
fn first() -> usize {
    let wanted = std::env::var("CHEVRON_FIRST").unwrap_or_default();
    SCENES.iter().position(|(name, ..)| name.starts_with(&wanted)).unwrap_or(0)
}

/// `CHEVRON_LAST=39` stops after scene 39.
fn last() -> usize {
    let wanted = std::env::var("CHEVRON_LAST").unwrap_or_default();
    SCENES.iter().rposition(|(name, ..)| name.starts_with(&wanted)).unwrap_or(SCENES.len() - 1)
}

/// Numbers on a picture, which the guide explains one by one. Each has the middle of its circle.
const NUMBERS: &[(&str, &[(f32, f32)])] = &[
    ("Y2-tour", &[
        (135.0, 25.0), (160.0, 264.0), (175.0, 652.0), (385.0, 25.0), (582.0, 56.0), (645.0, 56.0), (759.0, 56.0), (874.0, 56.0),
        (907.0, 56.0), (480.0, 97.0), (600.0, 640.0), (800.0, 660.0), (1030.0, 25.0), (1110.0, 711.0), (1100.0, 799.0), (630.0, 846.0),
    ]),
];

fn write_numbers(ctx: &Context, scene: &str) {
    let Some((_, places)) = NUMBERS.iter().find(|(name, _)| *name == scene) else { return };
    let look = crate::theme::look(ctx);
    let painter = ctx.layer_painter(eframe::egui::LayerId::new(eframe::egui::Order::Tooltip, Id::unique("numbers")));
    for (i, (x, y)) in places.iter().enumerate() {
        let at = eframe::egui::pos2(*x, *y);
        painter.circle(at, 11.5, look.accent, eframe::egui::Stroke::new(2.0, look.on_accent));
        painter.text(at, eframe::egui::Align2::CENTER_CENTER, (i + 1).to_string(), crate::theme::strong(12.5), look.on_accent);
    }
}

/// Pictures that are not on the disk yet.
static UNSAVED: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
struct Progress {
    scene: usize,
    /// When to take the picture. `None` before the scene has started.
    due: Option<f64>,
}

fn save(file: &std::path::Path, width: u32, height: u32, rgba: &[u8]) {
    let out = std::fs::File::create(file).expect("the picture can be created");
    let mut png = png::Encoder::new(std::io::BufWriter::new(out), width, height);
    png.set_color(png::ColorType::Rgba);
    png.write_header().and_then(|mut p| p.write_image_data(rgba)).expect("the picture can be saved");
    println!("saved {}", file.display());
}

pub fn tick(app: &mut App, ctx: &Context) {
    let Some(target) = target() else { return };
    let id = Id::unique("screenshots");
    let mut progress = ctx.data(|d| d.get_temp(id)).unwrap_or_else(|| Progress { scene: first(), due: None });
    let now = ctx.input(|i| i.time);
    let Some((name, step, wait)) = SCENES.get(progress.scene).filter(|_| progress.scene <= last()) else {
        // The last picture may still be on its way to the disk.
        if UNSAVED.load(Ordering::Relaxed) > 0 {
            return ctx.request_repaint();
        }
        let icon = crate::icon();
        save(&target.join("icon.png"), icon.width, icon.height, &icon.rgba);
        app.quit(ctx);
        return;
    };
    // The picture is of the frame after the one that asks for it. By then, the next scene is about to begin.
    match progress.due {
        Some(due) if due.is_finite() => write_numbers(ctx, name),
        Some(_) if progress.scene > 0 => write_numbers(ctx, SCENES[progress.scene - 1].0),
        _ => {}
    }
    match progress.due {
        None => {
            // Wherever the pictures begin, projects that they make never go to the real folder.
            app.settings.home.get_or_insert_with(|| in_demo(""));
            step(app, ctx);
            progress.due = Some(now + wait);
        }
        Some(due) if now >= due => {
            let file = target.join(format!("{name}.png"));
            UNSAVED.fetch_add(1, Ordering::Relaxed);
            ctx.request_screenshot(move |image| {
                let [w, h] = image.resolution();
                let bytes: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
                std::thread::spawn(move || {
                    save(&file, w as u32, h as u32, &bytes);
                    UNSAVED.fetch_sub(1, Ordering::Relaxed);
                });
            });
            progress = Progress { scene: progress.scene + 1, due: None };
            // Leave a moment for the picture before the next scene changes anything.
            ctx.data_mut(|d| d.insert_temp(id, Progress { due: Some(f64::INFINITY), ..progress }));
            ctx.data_mut(|d| d.insert_temp(Id::unique("resume at"), now + 0.3));
            ctx.request_repaint();
            return;
        }
        Some(due) if due.is_infinite() && now >= ctx.data(|d| d.get_temp(Id::unique("resume at"))).unwrap_or(0.0) => {
            progress.due = None;
        }
        Some(_) => {}
    }
    ctx.data_mut(|d| d.insert_temp(id, progress));
    ctx.request_repaint();
}

fn made_up_links() -> Vec<Link> {
    let link = |client, program: &str, state| Link { client, program: Some(program).filter(|p| !p.is_empty()).map(PathBuf::from), state };
    vec![
        link(Client::Claude, "C:/Users/sam/.local/bin/claude.exe", State::On),
        link(Client::Codex, "", State::Off),
        link(Client::Copilot, "C:/Users/sam/Apps/copilot.exe", State::Off),
        link(Client::Code, "C:/Users/sam/Apps/VS Code/bin/code.cmd", State::On),
    ]
}

fn made_up_letters() -> Vec<Letter> {
    // Several scenes ask for them, and a letter that has arrived once is not new again.
    static SETS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let set = SETS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let letter = |id: &str, why: &str, what| Letter { id: format!("{set}-{id}"), agent: "Claude Code".into(), by: None, root: in_demo("Apps/Flu Watch"), why: why.into(), task: None, what, answer: Answer::Waiting, checks: None };
    vec![
        letter("1", "Start the axis at zero, so that a quiet week does not look like a collapse.", What::Edit {
            name: "R/plot_weeks.R".into(),
            old: "geom_line()\n".into(),
            new: "\n    geom_line() +\n    expand_limits(y = 0) +\n    labs(x = \"Week\", y = \"Visits\")\n".into(),
        }),
        letter("2", "The plot needs its data, and nothing read it yet.", What::File {
            name: "R/weeks_of.R".into(),
            text: "# Visits per week for one clinic.\nweeks_of <- function(clinic) {\n  visits <- read.csv(\"data/visits.csv\")\n  visits[visits$clinic == clinic, ]\n}\n".into(),
        }),
    ]
}

/// Made up, like everything else in these pictures.
fn made_up_journal() -> Vec<dataflow::Entry> {
    use dataflow::Kind::{Agent, Server, Team};
    let now = chrono::Local::now();
    let entry = |minutes: i64, kind, to: &str, project: &str, what: &[&str], count, size, left: &[(&str, usize)], refused: Option<&str>| dataflow::Entry {
        when: (now - chrono::Duration::minutes(minutes)).to_rfc3339(),
        kind,
        to: to.into(),
        project: project.into(),
        what: what.iter().map(|w| (*w).to_owned()).collect(),
        count,
        size,
        left_out: left.iter().map(|(w, n)| ((*w).to_owned(), *n)).collect(),
        refused: refused.map(str::to_owned),
    };
    vec![
        entry(2, Agent, "Claude Code", "Flu Watch", &["R/helpers.R"], 1, 2_140, &[], None),
        entry(3, Agent, "Claude Code", "Flu Watch", &["data/visits.csv"], 1, 0, &[], Some("data/visits.csv may hold data. That never goes to agents.")),
        entry(4, Agent, "Claude Code", "Flu Watch", &["Your message"], 1, 212, &[("a medical record number", 2)], None),
        entry(55, Server, "https://connect.example.org", "Flu Watch", &["app.R", "R/helpers.R", "manifest.json"], 6, 48_300, &[], None),
        entry(60 * 26, Team, "S:/Team/Chevron Projects", "Vaccine Uptake", &["README.md", "uptake.R"], 14, 91_000, &[], None),
    ]
}

/// What a shell looks like after some work. The colours are those that Git and PowerShell choose.
const SHELL: &str = "PS C:\\Projects\\Flu Watch> \x1b[93mgit\x1b[0m status\r\nOn branch main\r\nYour branch is ahead of 'origin/main' by 1 commit.\r\n\r\nChanges not staged for commit:\r\n        \x1b[31mmodified:   R/plot_weeks.R\x1b[m\r\n\r\nUntracked files:\r\n        \x1b[31mwinter.qmd\x1b[m\r\n\r\nPS C:\\Projects\\Flu Watch> \x1b[93mRscript\x1b[0m \x1b[90m-e\x1b[0m \x1b[36m\"testthat::test_local()\"\x1b[0m\r\n\x1b[32m✔\x1b[39m | \x1b[32mF\x1b[39m \x1b[33mW\x1b[39m  S  OK | Context\r\n\x1b[32m✔\x1b[39m |          14 | weeks\r\n\x1b[32m✔\x1b[39m |           6 | clinics\r\n\r\n\x1b[36m══ \x1b[39mResults \x1b[36m═══════════════════════════════════\x1b[39m\r\n[ FAIL 0 | WARN 0 | SKIP 0 | \x1b[32mPASS\x1b[39m 20 ]\r\n\r\nPS C:\\Projects\\Flu Watch> ";

/// A program that draws: frames, bars and colours of its own.
const PROGRAM: &str = "\x1b[2J\x1b[H\x1b[?25l\x1b[38;5;208m╭─ Tests ─────────────────────────────╮\x1b[0m\r\n\x1b[38;5;208m│\x1b[0m \x1b[1mweeks\x1b[0m     \x1b[32m██████████████████\x1b[90m░░\x1b[0m 90 % \x1b[38;5;208m│\x1b[0m\r\n\x1b[38;5;208m│\x1b[0m \x1b[1mclinics\x1b[0m   \x1b[34m████████████\x1b[90m░░░░░░░░\x1b[0m 60 % \x1b[38;5;208m│\x1b[0m\r\n\x1b[38;5;208m│\x1b[0m \x1b[1mforecast\x1b[0m  \x1b[31m████\x1b[90m░░░░░░░░░░░░░░░░\x1b[0m 20 % \x1b[38;5;208m│\x1b[0m\r\n\x1b[38;5;208m├─────────────────────────────────────┤\x1b[0m\r\n\x1b[38;5;208m│\x1b[0m ▁▂▃▄▅▆▇█▇▆▅▄▃▂▁  \x1b[3mper minute\x1b[0m         \x1b[38;5;208m│\x1b[0m\r\n\x1b[38;5;208m╰─────────────────────────────────────╯\x1b[0m\r\n\r\n\x1b[7m F1 \x1b[0m Help  \x1b[7m F10 \x1b[0m Quit   \x1b[30;43m warning \x1b[0m \x1b[97;41m failed \x1b[0m \x1b[4munderlined\x1b[0m \x1b[9mgone\x1b[0m \x1b[2mquiet\x1b[0m\r\n";

/// The explorer on a server with drives on the network, although nothing is connected.
fn made_up_server(app: &mut App, folder: &str) {
    let place = |name: &str, path: &str| crate::places::Place { name: name.into(), path: path.into() };
    app.places = [("Home", "/home/ana"), ("Desktop", "/home/ana/Desktop"), ("Documents", "/home/ana/Documents"), ("Downloads", "/home/ana/Downloads")].map(|(name, path)| place(name, path)).to_vec();
    app.servers.names = vec!["gpu-box".into()];
    let there = [("Home", "/home/ana"), ("All Folders", "/"), ("archive", "/mnt/archive"), ("scratch", "/scratch"), ("shared", "/shared")];
    app.servers.drives.insert("server01".into(), there.map(|(name, path)| place(name, path)).to_vec());
    let remote = Arc::new(crate::ssh::fake("server01").expect("a shell"));
    app.servers.visited = vec![remote.clone()];
    let now = chrono::Utc::now().timestamp();
    let item = |name: &str, is_folder: bool, size: u64, days: i64| crate::explorer::Item::new(name.into(), is_folder, size, now - days * 86_400 - 3_000);
    let items = vec![
        item("air-quality", true, 0, 3), item("flu-watch", true, 0, 0), item("reports", true, 0, 12), item("vaccine-uptake", true, 0, 1),
        item("README.md", false, 2_300, 5), item("clinics.csv", false, 18_400, 34), item("count-visits.R", false, 4_100, 0), item("visits-2026.csv", false, 48_800_000, 1), item("weekly-report.qmd", false, 6_900, 2),
    ];
    app.explorer.pretend(Machine::Ssh(remote), folder, items);
    app.exploring = true;
}

/// What `ssh` would want to know. The answer goes nowhere.
fn ssh_asks(app: &mut App, ctx: &Context, text: &str) {
    let question = Question::new("one".into(), "", text.into(), std::sync::mpsc::channel().0);
    app.server_happened(ctx, crate::server::Happened::Asked(question));
}
