#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod a2a;
mod cargo;
mod chain;
mod chain_view;
mod starter;
mod agent;
mod agent_view;
mod agreed;
mod agreed_view;
mod app;
mod audit;
mod audited;
mod audit_view;
mod azure;
mod board;
mod board_view;
mod chunks;
mod cloud;
mod notebook;
mod bundle;
mod connect;
mod connect_view;
mod debug;
mod delivery;
mod debug_view;
mod deploy;
mod deploy_view;
mod desk;
// Pictures and tests keep their keys in memory, and only one test looks at the real keychain.
#[cfg(all(target_os = "macos", any(test, not(feature = "shot"))))]
mod keychain;
mod locked;
mod lsp;
#[cfg(target_os = "macos")]
mod mac;
mod folder;
mod foundry;
mod foundry_view;
mod guide;
mod guide_view;
mod handover;
mod machine;
mod maps;
mod map_paint;
mod map_view;
mod markdown;
mod maths;
mod mail;
mod mcp;
mod memory;
mod memory_view;
mod document;
mod editing;
mod editor;
mod errand;
mod errand_view;
mod explorer;
mod explorer_far;
mod explorer_view;
mod flow_view;
mod checks;
mod checks_view;
mod git;
mod git_view;
mod fx;
mod help;
mod help_view;
mod highlight;
mod history;
mod history_view;
mod integrations;
mod integrations_view;
mod html;
mod hub;
mod hub_view;
mod network;
mod network_view;
mod models;
mod models_view;
mod oauth;
mod outside;
mod own;
mod overview;
mod overview_view;
mod places;
mod planner;
mod planner_view;
mod planning;
mod project;
mod prose;
mod tags;
mod reader;
mod reader_view;
mod recall;
mod relay;
mod repo;
mod request_form_view;
mod requests;
mod requests_view;
mod results;
mod rooms;
mod rooms_view;
mod running;
mod search;
mod search_view;
mod server;
mod server_view;
mod services;
mod services_view;
mod session;
mod settings;
mod skip;
mod source;
mod spec;
mod split;
mod sqlite;
mod ssh;
mod statement;
mod steady;
mod steady_view;
mod table;
mod table_view;
mod terminal;
mod terminal_view;
mod talk;
mod tdx;
mod team;
mod theme;
mod transfer;
mod transfer_view;
mod view;
mod web;
mod worker;
mod wrike;

#[cfg(feature = "shot")]
mod shot;
#[cfg(test)]
mod tests;

use app::App;
use eframe::egui;
use settings::Settings;

struct Window(App);

impl eframe::App for Window {
    /// Runs before each `ui`, and alone while no one can see the window.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().visible()) == Some(false) {
            view::behind(&mut self.0, ctx);
            self.0.tend(ctx);
            // Pictures can be taken while someone works in another window.
            #[cfg(feature = "shot")]
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            #[cfg(feature = "shot")]
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        view::draw(&mut self.0, ui);
        self.0.tend(ui.ctx());
        #[cfg(feature = "shot")]
        shot::tick(&mut self.0, ui.ctx());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // There is nobody left to tell if it fails.
        _ = self.0.requests.keep();
        // If the system closes the window without a question, everything stays where it is safe.
        if self.0.may_quit || !self.0.has_unsaved() {
            self.0.clear_desk();
        }
        self.0.end_log();
    }

    /// Pictures show the window in use, also while another one is in front.
    #[cfg(feature = "shot")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        input.focused |= shot::wanted();
    }
}

/// A ring with one lit mark, the same as `packaging/chevron.svg`.
fn icon() -> egui::IconData {
    const SIZE: u32 = 64;
    const FINE: u32 = 4;
    let look = &theme::LIGHT;
    let colour = |x: f32, y: f32| {
        let corner = egui::vec2((x - 32.0).abs() - 18.0, (y - 32.0).abs() - 18.0).max(egui::Vec2::ZERO).length();
        // Twice the triangle: once a little larger, as a gap between it and the ring.
        let mark = |edge: f32| y > 8.0 - edge && (x - 32.0).abs() < (21.0 + edge * 1.6 - y) * 0.615;
        match () {
            () if corner > 14.0 => [0; 4],
            () if mark(0.0) => look.spark.to_array(),
            () if mark(1.5) => look.side.to_array(),
            () if (egui::vec2(x - 32.0, y - 34.0).length() - 17.0).abs() < 1.5 => look.text.to_array(),
            () => look.side.to_array(),
        }
    };
    let pixel = |i: u32| {
        // Averaging a few points inside each pixel gives smooth edges.
        let mut sum = [0u32; 4];
        for n in 0..FINE * FINE {
            let at = |whole: u32, part: u32| whole as f32 + (part as f32 + 0.5) / FINE as f32;
            let c = colour(at(i % SIZE, n % FINE), at(i / SIZE, n / FINE));
            for k in 0..3 {
                sum[k] += c[k] as u32 * c[3] as u32;
            }
            sum[3] += c[3] as u32;
        }
        let [r, g, b, a] = sum;
        [r, g, b].map(|v| (v / a.max(1)) as u8).into_iter().chain([(a / (FINE * FINE)) as u8])
    };
    egui::IconData { rgba: (0..SIZE * SIZE).flat_map(pixel).collect(), width: SIZE, height: SIZE }
}

/// Print into the terminal that started us. A program with a window has none by itself.
fn join_terminal() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetStdHandle(which: u32) -> isize;
            fn AttachConsole(process: u32) -> i32;
        }
        const OUTPUT: u32 = -11i32 as u32;
        const PARENT: u32 = u32::MAX;
        // SAFETY: both calls only take numbers. Output that already goes somewhere stays there.
        unsafe {
            if matches!(GetStdHandle(OUTPUT), 0 | -1) {
                AttachConsole(PARENT);
            }
        }
    }
}

/// Libraries come from Windows and from the folder of this program, never from the folder somebody works in.
#[cfg(windows)]
fn only_known_libraries() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDefaultDllDirectories(which: u32) -> i32;
    }
    const USUAL: u32 = 0x1000;
    // SAFETY: the call takes a number and changes nothing that was loaded before.
    unsafe {
        SetDefaultDllDirectories(USUAL);
    }
}

fn main() -> eframe::Result {
    #[cfg(windows)]
    only_known_libraries();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let (Ok(setting), [text]) = (std::env::var(server::ASKPASS), arguments.as_slice()) {
        // `ssh` started this to ask for a password. The window that is open does the asking.
        std::process::exit(server::pass_on(&setting, &std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default(), text));
    }
    if let [first, rest @ ..] = arguments.as_slice()
        && first == "deploy"
        && !rest.is_empty()
    {
        join_terminal();
        let settings = Settings::load();
        let (log, flow) = audited::without_window(settings::audit_log(), settings.my_name(), settings::flow());
        let note = |outcome| audit::Note::new(audit::Sort::Program, "Deployed an app without a window").list("arguments", rest.to_vec()).ended(outcome);
        log.add(note(audit::Outcome::Started));
        let code = deploy::without_window(rest, &settings, &flow, &|name| std::env::var(name).ok().filter(|v| !v.is_empty()), &|text| println!("{text}"));
        log.add(note(if code == 0 { audit::Outcome::Done } else { audit::Outcome::Failed(String::new()) }));
        log.finish(std::time::Duration::from_secs(5));
        std::process::exit(code);
    }
    if let [first, rest @ ..] = arguments.as_slice()
        && first == "mcp"
        && rest.len() < 2
    {
        // An agent started this. It reads and writes messages, and there is no window.
        let task = std::env::var(worker::TASK).ok();
        let (log, flow) = audited::without_window(settings::audit_log(), Settings::load().my_name(), settings::flow());
        if rest.first().is_some_and(|key| folder::is_far(key)) {
            // Only the window has a connection to the server. Without it, the agent and the user hear why.
            if let Err(why) = relay::pass_on(settings::doors(), task.as_deref(), std::io::stdin(), std::io::stdout()) {
                mcp::Server::new(Err(why), flow, Settings::load).with_log(log).serve(std::io::stdin().lock(), std::io::stdout());
            }
            return Ok(());
        }
        let project = settings::mailbox().ok_or("Chevron's own folder was not found.".into()).and_then(|m| Ok((mcp::project(rest.first().map(String::as_str))?.into(), m)));
        mcp::Server::new(project, flow, Settings::load).with_log(log).with_history(settings::history()).for_task(task).serve(std::io::stdin().lock(), std::io::stdout());
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    mac::find_programs();
    // An app on a Mac brings its icon in all sizes, and an empty one here leaves that alone.
    let packed = cfg!(target_os = "macos") && std::env::current_exe().is_ok_and(|p| project::is_in_app(&p));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Chevron")
            .with_app_id("chevron")
            .with_icon(if packed { egui::IconData::default() } else { icon() })
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([720.0, 460.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Chevron",
        options,
        Box::new(|cc| {
            #[cfg(feature = "shot")]
            let settings = if shot::wanted() { Settings::default() } else { Settings::load() };
            #[cfg(not(feature = "shot"))]
            let settings = Settings::load();
            theme::install(&cc.egui_ctx, settings.appearance);
            #[cfg(target_os = "macos")]
            mac::ask_before_quitting();
            // A Mac may ask the user about each key after an update. In the background, that doesn't stop the window.
            #[cfg(all(target_os = "macos", not(feature = "shot")))]
            {
                let ctx = cc.egui_ctx.clone();
                std::thread::spawn(move || {
                    integrations::keys(&Settings::load());
                    ctx.request_repaint();
                });
            }
            let mut app = App::new(settings);
            app.flow = settings::flow();
            if let Some(why) = app.flow.broken() {
                app.fail(&cc.egui_ctx, format!("Nothing may leave this computer, because the rules for it cannot be read: {why}"));
            }
            #[cfg(feature = "shot")]
            let alone = shot::wanted();
            #[cfg(not(feature = "shot"))]
            let alone = false;
            if !alone {
                if let Some(mailbox) = settings::mailbox() {
                    app.watch_mail(&cc.egui_ctx, mailbox);
                }
                if let Some(book) = settings::audit_log() {
                    app.keep_log(&cc.egui_ctx, book);
                }
                app.past.history = settings::history();
                app.errands.folder = settings::errands();
                app.resume_errands(&cc.egui_ctx);
                app.servers.config = Some(places::home().join(".ssh").join("config"));
                app.keep_servers(&cc.egui_ctx);
                app.outside.computer = connect::Computer::this();
                app.chain.hands = Some(chain::Hands::real());
                if let Some(copies) = checks::folder() {
                    app.checks = checks::Checks::new(checks::runner(app.settings.scripts()), copies);
                }
                app.look_for_agents(&cc.egui_ctx);
                app.watch_board(&cc.egui_ctx);
                app.watch_projects(&cc.egui_ctx);
                app.requests.remember(settings::unfinished_requests());
                app.watch_requests(&cc.egui_ctx);
                if let Some(folder) = settings::folder() {
                    app.keep_safe(&cc.egui_ctx, &folder);
                    app.help.home = Some(folder.join("Helpers"));
                    app.agents.start = Some(agent::start(folder.join("Agent Desk")));
                }
                if arguments.is_empty() {
                    app.open_last(&cc.egui_ctx);
                }
            }
            for path in arguments {
                if std::path::Path::new(&path).is_dir() {
                    app.open_folder(&cc.egui_ctx, path);
                } else {
                    let full = std::path::absolute(&path).map_or(path, |p| p.to_string_lossy().into_owned());
                    app.open(&cc.egui_ctx, full);
                }
            }
            Ok(Box::new(Window(app)))
        }),
    )
}
