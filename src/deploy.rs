//! Puts apps and reports on a Posit Connect server, with the user's own key and only when they ask for it.
//!
//! The server's interface is described at docs.posit.co/connect/api.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dataflow::{Cleared, Flow, To};
use eframe::egui::Context;
use serde_json::{Value, json};

use crate::app::{App, Dialog, Event};
use crate::audit::{Note, Outcome, Sort};
use crate::bundle::{self, Found, Kind, Plan, Programs, closest};
use crate::explorer::name_of;
use crate::explorer_view::how_large;
use crate::memory::same_path;
use crate::session::Language;
use crate::settings::{Deployment, Settings};
use crate::web::{self, Address};

const MAX_LOG: usize = 5000;

/// What went wrong, and the number that the server gave it. 0 if there was no answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub status: u16,
    pub text: String,
}

impl Trouble {
    fn new(text: impl Into<String>) -> Self {
        Self { status: 0, text: text.into() }
    }
}

// ---- The server

struct Server<'a> {
    url: &'a str,
    key: &'a str,
}

impl Server<'_> {
    fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Trouble> {
        let body = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        self.send(method, path, "application/json", &body, 60)
    }

    /// Files only go to a server through here, and only after `dataflow` let them.
    fn upload(&self, guid: &str, bundle: Cleared<Vec<u8>>) -> Result<Value, Trouble> {
        let bundle = bundle.deliver(&place(self.url)).map_err(|r| Trouble::new(r.why))?;
        self.send("POST", &format!("content/{guid}/bundles"), "application/gzip", &bundle, 900)
    }

    fn send(&self, method: &str, path: &str, kind: &str, body: &[u8], seconds: u32) -> Result<Value, Trouble> {
        let key = format!("Key {}", self.key);
        let mut headers = vec![("Authorization", key.as_str()), ("Accept", "application/json")];
        if !body.is_empty() {
            headers.push(("Content-Type", kind));
        }
        let reply = web::send(method, &format!("{}/__api__/v1/{path}", self.url), &headers, body, seconds);
        let reply = reply.map_err(|e| Trouble::new(format!("The server could not be reached: {e}.")))?;
        let value: Option<Value> = serde_json::from_slice(&reply.body).ok();
        let said = value.as_ref().and_then(|v| v["error"].as_str()).unwrap_or("").trim_end_matches('.').to_owned();
        let trouble = |text: String| Err(Trouble { status: reply.status, text });
        match (reply.status, value) {
            (200..=299, Some(value)) => Ok(value),
            (200..=299, None) if reply.body.is_empty() => Ok(Value::Null),
            (200..=299, None) => trouble("There is no Posit Connect at this address.".into()),
            (300..=399, _) => trouble("The server sends visitors to another address. Copy the one that your browser shows after you sign in.".into()),
            (401, _) => trouble("The server does not accept this API key.".into()),
            (403, _) => trouble(format!("Your account may not do this on the server{}.", if said.is_empty() { String::new() } else { format!(": {said}") })),
            (404, None) => trouble("There is no Posit Connect at this address.".into()),
            (status, _) if said.is_empty() => trouble(format!("The server answered with error {status}.")),
            _ => trouble(format!("The server says: {said}.")),
        }
    }
}

fn place(url: &str) -> To {
    To::new(dataflow::Kind::Server, url)
}

/// The addresses that may be meant by what was typed, or copied from the browser. The likeliest comes first.
fn addresses(typed: &str) -> Vec<String> {
    let typed = typed.trim();
    let whole = if typed.contains("://") { typed.to_owned() } else { format!("https://{typed}") };
    let plain = whole.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    let Some((scheme, rest)) = plain.split_once("://") else { return Vec::new() };
    let mut parts: Vec<&str> = rest.split('/').collect();
    let all = parts.clone();
    // These belong to the pages of the server, and not to its address.
    if let Some(at) = parts.iter().skip(1).position(|p| *p == "__api__" || *p == "content") {
        parts.truncate(at + 1);
    } else if let Some(at) = parts.iter().skip(1).rposition(|p| *p == "connect") {
        parts.truncate(at + 1);
    }
    let mut out = Vec::new();
    for parts in [parts, all] {
        let url = format!("{}://{}{}", scheme.to_lowercase(), parts[0].to_lowercase(), parts[1..].iter().map(|p| format!("/{p}")).collect::<String>());
        if Address::new(&url).is_some() && !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// Look for a server at this address that accepts this key. Returns its exact address and the user's name.
fn connect(typed: &str, key: &str) -> Result<(String, String), Trouble> {
    let mut trouble = Trouble::new("This is not a web address.");
    for (i, url) in addresses(typed).into_iter().enumerate() {
        match (Server { url: &url, key }).ask("GET", "user", None) {
            Ok(user) => {
                let Some(name) = user["username"].as_str() else {
                    trouble = Trouble::new("There is no Posit Connect at this address.");
                    continue;
                };
                if user["user_role"] == "viewer" {
                    return Err(Trouble::new(format!("{name} may only look at things on this server. Ask its administrator to make you a publisher.")));
                }
                return Ok((url, name.to_owned()));
            }
            // The first address is the likeliest, so its answer says most, unless a server only answers at the second.
            Err(e) if i == 0 || e.status == 401 => trouble = e,
            Err(_) => {}
        }
    }
    Err(trouble)
}

/// A name for the server's own use: only plain letters, digits, dots and lines.
fn plain_name(title: &str) -> String {
    let mut out = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut out: String = out.trim_matches(['-', '.', '_']).chars().take(56).collect();
    while out.len() < 3 {
        out += if out.is_empty() { "app" } else { "-app" };
    }
    out
}

// ---- Deploying

/// What happened so far, for the window to show.
#[derive(Default)]
pub struct Progress {
    pub step: String,
    pub log: Vec<String>,
    /// Where it is on the server, as soon as it has a place there.
    pub made: Option<Deployment>,
    pub end: Option<Result<(), Trouble>>,
}

struct Order {
    plan: Plan,
    title: String,
    server: String,
    key: String,
    /// What to replace.
    target: Option<Deployment>,
    programs: Programs,
    flow: Flow,
}

fn carry_out(mut order: Order, tell: &dyn Fn(&mut dyn FnMut(&mut Progress))) -> Result<(), Trouble> {
    let step = |text: String| tell(&mut |p| p.step.clone_from(&text));
    let log = |lines: &[String]| {
        tell(&mut |p| {
            p.log.extend(lines.iter().cloned());
            let extra = p.log.len().saturating_sub(MAX_LOG);
            p.log.drain(..extra);
        });
    };
    let server = Server { url: &order.server, key: &order.key };

    step("Collecting files and packages…".into());
    order.plan.settle(&order.programs);
    let needs = &mut order.plan.needs;
    if !needs.problems.is_empty() {
        return Err(Trouble::new(needs.problems.join(" ")));
    }
    // Ask which versions there are. An answer helps, but is not needed.
    let versions = |language: &str| -> Vec<String> {
        let answer = server.ask("GET", &format!("server_settings/{language}"), None).unwrap_or_default();
        answer["installations"].as_array().into_iter().flatten().filter_map(|i| i["version"].as_str().map(str::to_owned)).collect()
    };
    if let Some(mine) = needs.python.clone() {
        let best = closest(&mine, &versions("python")).unwrap_or_else(|| match mine.split('.').count() {
            // Without its headers, only the first two parts are known.
            2 => format!("{mine}.0"),
            _ if mine.is_empty() => "3.12.0".into(),
            _ => mine.clone(),
        });
        if !mine.is_empty() && mine != best {
            log(&[format!("This computer has Python {mine}. The server will use {best}.")]);
        }
        needs.python = Some(best);
    }
    if matches!(order.plan.found.kind, Kind::Quarto | Kind::QuartoShiny) {
        needs.quarto = closest("", &versions("quarto"));
    }
    let bundle = order.plan.pack(&order.flow, &place(&order.server)).map_err(|e| Trouble::new(format!("It could not be packed: {}.", e.trim_end_matches('.'))))?;
    let (added, left) = order.plan.decisions();

    let gone = |e: Trouble| if e.status == 404 { Trouble { text: "It is not on the server any more. Someone may have deleted it there.".into(), ..e } } else { e };
    let place = match order.target {
        Some(mut target) => {
            (target.added, target.left) = (added, left);
            target.project.clone_from(&order.plan.root);
            tell(&mut |p| p.made = Some(target.clone()));
            if target.title != order.title {
                server.ask("PATCH", &format!("content/{}", target.guid), Some(&json!({ "title": order.title }))).map_err(gone)?;
                target.title.clone_from(&order.title);
            }
            target
        }
        None => {
            step("Making a place for it on the server…".into());
            let name = plain_name(&order.title);
            let mut n = 1;
            let made = loop {
                let name = if n == 1 { name.clone() } else { format!("{name}-{n}") };
                // Nobody else can open it until the user says so on the server.
                match server.ask("POST", "content", Some(&json!({ "name": name, "title": order.title, "access_type": "acl" }))) {
                    // The name is taken.
                    Err(e) if e.status == 409 && n < 50 => n += 1,
                    result => break result?,
                }
            };
            let text = |field: &str| made[field].as_str().unwrap_or("").to_owned();
            let guid = text("guid");
            if guid.is_empty() || !guid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(Trouble::new("The server gave an answer that Chevron does not understand."));
            }
            let web = |url: String, otherwise: String| if Address::new(&url).is_some() { url } else { otherwise };
            Deployment {
                project: order.plan.root.clone(),
                folder: order.plan.found.folder.clone(),
                file: order.plan.found.file.clone(),
                server: order.server.clone(),
                title: order.title.clone(),
                url: web(text("content_url"), format!("{}/content/{guid}/", order.server)),
                page: web(text("dashboard_url"), format!("{}/connect/#/apps/{guid}", order.server)),
                guid,
                added,
                left,
            }
        }
    };
    // From here on it exists, so the next try has to go to the same place.
    tell(&mut |p| p.made = Some(place.clone()));

    let guid = &place.guid;
    step(format!("Uploading {}…", how_large(bundle.look().len() as u64)));
    let uploaded = server.upload(guid, bundle).map_err(gone)?;
    let id = uploaded["id"].as_str().map(str::to_owned).unwrap_or_else(|| uploaded["id"].to_string());
    step("The server is setting it up. The first time can take several minutes…".into());
    let task = server.ask("POST", &format!("content/{guid}/deploy"), Some(&json!({ "bundle_id": id })))?;
    let task = task["task_id"].as_str().ok_or_else(|| Trouble::new("The server gave an answer that Chevron does not understand."))?.to_owned();

    let (mut first, mut misses) = (0, 0);
    loop {
        // The server answers when there is something new, or after a second.
        let news = match server.ask("GET", &format!("tasks/{task}?first={first}&wait=1"), None) {
            Ok(news) => news,
            // A short break in the network does not stop the server.
            Err(e) if e.status == 0 && misses < 10 => {
                misses += 1;
                std::thread::sleep(Duration::from_secs(if cfg!(test) { 0 } else { 2 }));
                continue;
            }
            Err(e) => return Err(e),
        };
        misses = 0;
        let lines: Vec<String> = news["output"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(|l| l.trim_end().to_owned())).collect();
        if !lines.is_empty() {
            log(&lines);
        }
        first = news["last"].as_i64().unwrap_or(first);
        if news["finished"] == true {
            let said = news["error"].as_str().unwrap_or("").trim_end_matches('.');
            if news["code"].as_i64().unwrap_or(0) != 0 || !said.is_empty() {
                let said = if said.is_empty() { "it did not say why" } else { said };
                return Err(Trouble::new(format!("The server could not set it up: {said}. The lines below say more.")));
            }
            return Ok(());
        }
    }
}

// ---- Without the window

/// What `chevron deploy` can do, in its own words.
const USAGE: &str = "Usage: chevron deploy <folder> [--file <name>] [--content <guid>]

Updates an app or report on Posit Connect, with the files that were chosen in the window last time.
CONNECT_SERVER and CONNECT_API_KEY take the place of the server and the key that Chevron knows.
On another computer, --content names the app on the server.";

/// Update an app from a scheduled task or a build server. Returns 0 if it worked.
pub fn without_window(arguments: &[String], settings: &Settings, flow: &Flow, var: &dyn Fn(&str) -> Option<String>, say: &dyn Fn(&str)) -> i32 {
    match update(arguments, settings, flow, var, say) {
        Ok(url) => {
            say(&format!("Done. {url}"));
            0
        }
        Err(text) => {
            say(&text);
            1
        }
    }
}

fn update(arguments: &[String], settings: &Settings, flow: &Flow, var: &dyn Fn(&str) -> Option<String>, say: &dyn Fn(&str)) -> Result<String, String> {
    let (mut folder, mut file, mut content) = (None, None, None);
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        match argument.as_str() {
            "--file" => file = Some(rest.next().ok_or(USAGE)?.clone()),
            "--content" => content = Some(rest.next().ok_or(USAGE)?.clone()),
            other if other.starts_with('-') || folder.is_some() => return Err(USAGE.into()),
            path => folder = std::path::absolute(path).ok(),
        }
    }
    let folder = folder.ok_or(USAGE)?.to_string_lossy().into_owned();
    if content.as_ref().is_some_and(|c| c.is_empty() || !c.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) {
        return Err("--content needs the GUID of the app, as the server shows it.".into());
    }

    let server = var("CONNECT_SERVER").or_else(|| settings.connect.as_ref().map(|c| c.0.clone()));
    let server = server.ok_or("No server is known. Sign in with the Deploy button first, or set CONNECT_SERVER.")?;
    let key = var("CONNECT_API_KEY").or_else(|| web::key_for(web::CONNECT, &server));
    let key = key.ok_or("No key is known for this server. Sign in with the Deploy button first, or set CONNECT_API_KEY.")?;
    let (server, user) = connect(&server, key.trim()).map_err(|e| e.text)?;
    say(&format!("{server} as {user}"));

    let known: Vec<&Deployment> = settings.deployments.iter().filter(|d| d.server == server && same_path(&d.folder, &folder) && file.as_ref().is_none_or(|f| *f == d.file)).collect();
    let target = match (content, known.as_slice()) {
        (Some(guid), all) => {
            let known = all.iter().find(|d| d.guid == guid).map(|d| (*d).clone());
            known.unwrap_or_else(|| Deployment { guid: guid.clone(), url: format!("{server}/content/{guid}/"), file: file.unwrap_or_default(), ..Default::default() })
        }
        (None, [one]) => (*one).clone(),
        (None, []) => return Err("This was not deployed from here before. Use the Deploy button the first time, or name the app with --content.".into()),
        (None, several) => {
            let names: Vec<&str> = several.iter().map(|d| d.file.as_str()).collect();
            return Err(format!("Several things in this folder are on the server: {}. Choose one with --file.", names.join(", ")));
        }
    };
    let all = bundle::find(&folder);
    let mut there = all.iter().filter(|f| same_path(&f.folder, &folder));
    let found = there.find(|f| target.file.is_empty() || f.file == target.file).ok_or("There is no app or report here to deploy.")?;
    let project = if target.project.is_empty() { folder.clone() } else { target.project.clone() };
    let programs = Programs { r: settings.program(Language::R, &project), python: settings.program(Language::Python, &project) };
    let mut plan = bundle::survey(&project, found, &programs, flow)?;
    plan.decide(&target.added, &target.left);
    for warning in plan.warnings() {
        say(&format!("Note: {warning}"));
    }
    let title = if target.title.is_empty() { name_of(&folder).to_owned() } else { target.title.clone() };
    // The name on the server belongs to whoever set it there.
    let target = Deployment { title: title.clone(), ..target };
    let url = target.url.clone();
    let order = Order { plan, title, server, key: key.trim().to_owned(), target: Some(target), programs, flow: flow.clone() };
    let progress = Mutex::new((Progress::default(), 0, String::new()));
    let tell = |change: &mut dyn FnMut(&mut Progress)| {
        let (progress, said, step) = &mut *progress.lock().unwrap();
        change(progress);
        if *step != progress.step {
            step.clone_from(&progress.step);
            say(step);
        }
        for line in &progress.log[(*said).min(progress.log.len())..] {
            say(&format!("  {line}"));
        }
        *said = progress.log.len();
    };
    carry_out(order, &tell).map_err(|e| e.text)?;
    Ok(url)
}

/// The command that does the same as the button.
pub fn as_command(program: &str, found: &Found) -> String {
    format!("\"{program}\" deploy \"{}\" --file \"{}\"", found.folder, found.file)
}

// ---- The app

/// The sheet for deploying, and the deployment that is running.
pub struct Deploy {
    pub root: String,
    pub found: Vec<Found>,
    pub chosen: usize,
    /// Empty until the files were looked at.
    pub plan: Option<Result<Plan, String>>,
    pub title: String,
    /// The server and its key are being asked for.
    pub signing_in: bool,
    /// The page for scripts and scheduled tasks is open.
    pub automating: bool,
    /// The user only wants to sign in, and has no app in mind.
    pub only: bool,
    pub address: String,
    pub key: String,
    pub checking: bool,
    pub trouble: Option<String>,
    pub running: Option<Arc<Mutex<Progress>>>,
    /// Where it is on the server.
    pub place: Option<Deployment>,
    /// Whether the user has seen how it ended.
    seen: bool,
}

impl Deploy {
    /// What was chosen. Nothing, if the project has no app and only its scripts use the server.
    pub fn app(&self) -> Option<&Found> {
        self.found.get(self.chosen)
    }

    pub fn is_running(&self) -> bool {
        self.running.as_ref().is_some_and(|p| p.lock().unwrap().end.is_none())
    }

    /// Something was sent, and nobody knows yet how it ended.
    pub fn is_untold(&self) -> bool {
        self.running.is_some() && !self.seen
    }
}

impl App {
    /// Look for something in the project that could go to a server.
    pub fn look_for_apps(&mut self, ctx: &Context, open: bool) {
        if open && !self.is_here(ctx, "Deploying works") {
            return;
        }
        let Some(root) = self.workspace.as_ref().filter(|w| w.machine.is_local()).map(|w| w.root.clone()) else {
            if open {
                self.tell(ctx, "Open the project that you want to deploy first");
            }
            return;
        };
        let work = move || Event::Apps { found: bundle::find(&root), root, open };
        if open { self.job(ctx, work) } else { self.quietly(ctx, work) }
    }

    /// Open the page for scripts and scheduled tasks.
    pub fn automate(&mut self, ctx: &Context) {
        if let Some(deploy) = self.deploy.as_mut().filter(|d| d.is_running()) {
            deploy.automating = false;
            self.dialog = Some(Dialog::Deploy);
            return;
        }
        self.automating_next = true;
        self.look_for_apps(ctx, true);
    }

    /// Whether R and Python get the address and the key in this project.
    pub fn is_automated(&self, folder: &str) -> bool {
        self.settings.automated.iter().any(|f| same_path(f, folder))
    }

    pub fn set_automated(&mut self, ctx: &Context, folder: &str, on: bool) {
        if let Some(Err(e)) = on.then(|| self.may_automate(folder)) {
            return self.fail(ctx, e);
        }
        self.settings.automated.retain(|f| !same_path(f, folder));
        if on {
            self.settings.automated.push(folder.to_owned());
        }
        self.save_settings(ctx);
    }

    pub fn finish_looking_for_apps(&mut self, ctx: &Context, root: String, found: Vec<Found>, open: bool) {
        let automating = open && std::mem::take(&mut self.automating_next);
        let Some(w) = self.workspace.as_mut().filter(|w| w.root == root) else { return };
        w.apps.clone_from(&found);
        if !open {
            return;
        }
        if found.is_empty() && !automating {
            return self.tell(ctx, "There is no app or report here yet. Chevron looks for files like app.R, app.py, plumber.R, a .qmd, .Rmd or .html");
        }
        // Start with the file on show, or with what went to the server last.
        let on_show = self.active_doc().and_then(|d| d.path.clone());
        let is = |f: &Found, path: &str| same_path(&crate::machine::Machine::Local.join(&f.folder, &f.file), path);
        let last = self.settings.deployments.iter().find_map(|d| found.iter().position(|f| same_path(&f.folder, &d.folder) && f.file == d.file));
        let chosen = on_show.and_then(|path| found.iter().position(|f| is(f, &path))).or(last).unwrap_or(0);
        let server = self.settings.connect.clone();
        let signing_in = server.as_ref().is_none_or(|s| web::key_for(web::CONNECT, &s.0).is_none());
        self.deploy = Some(Deploy {
            root,
            found,
            chosen,
            plan: None,
            title: String::new(),
            signing_in,
            automating,
            only: false,
            address: server.map(|s| s.0).unwrap_or_default(),
            key: String::new(),
            checking: false,
            trouble: None,
            running: None,
            place: None,
            seen: false,
        });
        self.dialog = Some(Dialog::Deploy);
        self.choose_app(ctx, chosen);
    }

    /// Show the sheet, or bring back the one that is at work.
    pub fn offer_deploy(&mut self, ctx: &Context) {
        if self.deploy.as_ref().is_some_and(Deploy::is_running) {
            self.dialog = Some(Dialog::Deploy);
        } else {
            self.look_for_apps(ctx, true);
        }
    }

    /// Sign in to the server, without deploying anything.
    pub fn offer_connect(&mut self) {
        // What is on its way there goes on.
        if !self.deploy.as_ref().is_some_and(Deploy::is_running) {
            self.deploy = Some(Deploy {
                root: String::new(),
                found: Vec::new(),
                chosen: 0,
                plan: None,
                title: String::new(),
                signing_in: true,
                automating: false,
                only: true,
                address: self.settings.connect.as_ref().map(|c| c.0.clone()).unwrap_or_default(),
                key: String::new(),
                checking: false,
                trouble: None,
                running: None,
                place: None,
                seen: false,
            });
        }
        self.dialog = Some(Dialog::Deploy);
    }

    fn programs_for(&self, root: &str) -> Programs {
        Programs { r: self.settings.program(Language::R, root), python: self.settings.program(Language::Python, root) }
    }

    pub fn choose_app(&mut self, ctx: &Context, at: usize) {
        let Some(deploy) = &mut self.deploy else { return };
        let Some(found) = deploy.found.get(at).cloned() else { return };
        deploy.chosen = at;
        deploy.plan = None;
        deploy.trouble = None;
        let root = deploy.root.clone();
        let title = match self.earlier(&found) {
            Some(earlier) => earlier.title,
            None if found.kind.is_single() && !matches!(found.file.as_str(), "index.html") => {
                bundle::title_in(&found).unwrap_or_else(|| found.file.rsplit_once('.').map_or(found.file.as_str(), |f| f.0).replace(['-', '_'], " "))
            }
            // Many projects keep their app in a folder that is just called so.
            None if matches!(name_of(&found.folder).to_lowercase().as_str(), "app" | "shiny" | "src" | "api" | "dashboard") => name_of(&root).to_owned(),
            None => name_of(&found.folder).to_owned(),
        };
        if let Some(deploy) = &mut self.deploy {
            deploy.title = title;
        }
        let programs = self.programs_for(&root);
        let flow = self.flow.clone();
        self.job(ctx, move || Event::Planned { result: bundle::survey(&root, &found, &programs, &flow), found });
    }

    pub fn finish_plan(&mut self, found: Found, result: Result<Plan, String>) {
        let earlier = self.earlier(&found);
        if let Some(deploy) = self.deploy.as_mut().filter(|d| d.app() == Some(&found) && d.running.is_none()) {
            let mut result = result;
            if let (Ok(plan), Some(earlier)) = (&mut result, earlier) {
                plan.decide(&earlier.added, &earlier.left);
            }
            deploy.plan = Some(result);
        }
    }

    /// Where this app is on the current server, if it went there before.
    pub fn earlier(&self, found: &Found) -> Option<Deployment> {
        let (server, _) = self.settings.connect.as_ref()?;
        self.settings.deployments.iter().find(|d| d.server == *server && d.file == found.file && same_path(&d.folder, &found.folder)).cloned()
    }

    /// Try the address and the key that were typed.
    pub fn sign_in(&mut self, ctx: &Context) {
        let Some(deploy) = &mut self.deploy else { return };
        deploy.checking = true;
        deploy.trouble = None;
        let (address, key) = (deploy.address.clone(), deploy.key.trim().to_owned());
        self.job(ctx, move || Event::SignedIn { result: connect(&address, &key), key });
    }

    pub fn finish_sign_in(&mut self, ctx: &Context, key: String, result: Result<(String, String), Trouble>) {
        // The sheet may have been closed in the meantime. Then nothing is kept.
        let Some(deploy) = self.deploy.as_mut().filter(|d| d.checking) else { return };
        deploy.checking = false;
        match result {
            Ok((server, user)) => {
                deploy.key.clear();
                deploy.signing_in = false;
                let only = deploy.only;
                let kept = web::keep_key(web::CONNECT, &server, &key);
                if only {
                    (self.deploy, self.dialog) = (None, None);
                    self.tell(ctx, format!("Signed in to Posit Connect as {user}"));
                }
                self.settings.connect = Some((server, user));
                self.save_settings(ctx);
                if let Err(e) = kept {
                    self.fail(ctx, e);
                }
                // The name may be known on this server.
                if let Some(deploy) = &self.deploy {
                    self.choose_app(ctx, deploy.chosen);
                }
            }
            Err(e) => deploy.trouble = Some(e.text),
        }
    }

    /// Ask for the server and the key again.
    pub fn change_server(&mut self) {
        if let Some(deploy) = &mut self.deploy {
            deploy.signing_in = true;
            deploy.running = None;
            deploy.trouble = None;
        }
    }

    pub fn forget_server(&mut self, ctx: &Context) {
        if let Some((server, _)) = self.settings.connect.take() {
            web::forget_key(web::CONNECT, &server);
            self.save_settings(ctx);
        }
        self.change_server();
        if let Some(deploy) = &mut self.deploy {
            deploy.address.clear();
            deploy.key.clear();
        }
    }

    /// The user said yes. `new` leaves what is there already as it is.
    pub fn start_deploying(&mut self, ctx: &Context, new: bool) {
        let Some((server, _)) = self.settings.connect.clone() else { return self.change_server() };
        let Some(key) = web::key_for(web::CONNECT, &server) else { return self.change_server() };
        let Some(deploy) = self.deploy.as_ref().filter(|d| !d.is_running()) else { return };
        let Some(Ok(plan)) = &deploy.plan else { return };
        let target = if new { None } else { deploy.app().and_then(|f| self.earlier(f)) };
        let order = Order { plan: plan.clone(), title: deploy.title.trim().to_owned(), server, key, target, programs: self.programs_for(&deploy.root), flow: self.flow.clone() };
        self.record(Note::new(Sort::Program, "Started to deploy an app").about(&order.title).of(&deploy.root).with("server", order.server.as_str()).with("in place of", order.target.as_ref().map(|t| t.url.clone())).ended(Outcome::Started));
        let progress = Arc::new(Mutex::new(Progress::default()));
        if let Some(deploy) = &mut self.deploy {
            deploy.running = Some(progress.clone());
            deploy.place = None;
            deploy.seen = false;
        }
        let again = ctx.clone();
        self.job(ctx, move || {
            let tell = |change: &mut dyn FnMut(&mut Progress)| {
                change(&mut progress.lock().unwrap());
                again.request_repaint();
            };
            let end = carry_out(order, &tell);
            tell(&mut |p| p.end = Some(end.clone()));
            Event::Deployed
        });
    }

    /// Go back to the list of files, to change something and try again.
    pub fn deploy_again(&mut self, ctx: &Context) {
        let Some(deploy) = &mut self.deploy else { return };
        deploy.running = None;
        let chosen = deploy.chosen;
        self.choose_app(ctx, chosen);
    }

    /// What was on the server is gone, so start with a new one.
    pub fn deploy_as_new(&mut self, ctx: &Context) {
        if let Some(gone) = self.deploy.as_mut().and_then(|d| d.place.take()) {
            self.settings.deployments.retain(|d| d.guid != gone.guid);
            self.save_settings(ctx);
        }
        self.deploy_again(ctx);
    }

    /// Remember where it went, and say how it ended if nobody is watching. Runs in every frame.
    pub fn follow_deploy(&mut self, ctx: &Context) {
        let watched = matches!(self.dialog, Some(Dialog::Deploy));
        let Some(deploy) = &mut self.deploy else { return };
        let Some(progress) = deploy.running.clone() else { return };
        let mut progress = progress.lock().unwrap();
        let end = progress.end.clone().filter(|_| !std::mem::replace(&mut deploy.seen, progress.end.is_some()));
        let title = deploy.title.trim().to_owned();
        if let Some(made) = progress.made.take() {
            deploy.place = Some(made.clone());
            self.settings.deployed(made);
            self.save_settings(ctx);
        }
        match end {
            Some(Ok(())) if !watched => self.tell(ctx, format!("{title} is on Posit Connect now")),
            Some(Err(e)) if !watched => self.fail(ctx, format!("{title} could not be deployed. {}", e.text)),
            _ => {}
        }
    }

    /// The sheet was closed. What is running goes on.
    pub fn leave_deploy(&mut self) {
        if !self.deploy.as_ref().is_some_and(Deploy::is_running) {
            self.deploy = None;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::bundle::tests::{pretend_python, pretend_r, unpack};
    use crate::machine::tests::TempDir;
    use crate::web::tests::{Asked, pretend};

    /// A pretend Posit Connect that keeps nothing and always says yes, except for `special` answers.
    pub fn connect_server(special: impl Fn(&str) -> Option<(u16, String)> + Send + 'static) -> (String, Arc<Mutex<Vec<Asked>>>) {
        pretend(move |asked| {
            if !asked.headers.contains(&"Authorization: Key right".into()) {
                return (401, r#"{"code":3,"error":"Key is not valid"}"#.into());
            }
            if let Some(answer) = special(&asked.line) {
                return answer;
            }
            let answer = match asked.line.replace("/__api__/v1", "").as_str() {
                "GET /user" => r#"{"username":"ana","user_role":"publisher"}"#,
                "GET /server_settings/python" => r#"{"installations":[{"version":"3.11.9"},{"version":"3.12.7"}]}"#,
                "GET /server_settings/quarto" => r#"{"installations":[{"version":"1.4.1"},{"version":"1.6.40"}]}"#,
                "POST /content" => r#"{"guid":"11-aa","content_url":"https://connect.example.org/content/11-aa/","dashboard_url":"javascript:bad()"}"#,
                "POST /content/11-aa/bundles" => r#"{"id":"7"}"#,
                "POST /content/11-aa/deploy" => r#"{"task_id":"t1"}"#,
                "GET /tasks/t1?first=0&wait=1" => r#"{"output":["Installing shiny","Installed "],"last":2,"finished":false}"#,
                "GET /tasks/t1?first=2&wait=1" => r#"{"output":["Ready"],"last":3,"finished":true,"code":0,"error":""}"#,
                "PATCH /content/11-aa" => "{}",
                _ => return (404, r#"{"code":4,"error":"The requested object does not exist."}"#.into()),
            };
            (200, answer.into())
        })
    }

    fn lines(asked: &Mutex<Vec<Asked>>) -> Vec<String> {
        asked.lock().unwrap().iter().map(|a| a.line.replace("/__api__/v1", "")).collect()
    }

    fn order(dir: &TempDir, server: &str, target: Option<Deployment>) -> Order {
        let folder = dir.0.join("Flu Watch");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("app.py"), "import streamlit as st\n").unwrap();
        std::fs::write(folder.join("people.csv"), "name\n").unwrap();
        let programs = Programs { r: Some(pretend_r(dir)), python: Some(pretend_python(dir)) };
        let root = folder.to_string_lossy().into_owned();
        let plan = bundle::survey(&root, &bundle::find(&root)[0], &programs, &Flow::default()).unwrap();
        Order { plan, title: "Flu Watch: 2026!".into(), server: server.into(), key: "right".into(), target, programs, flow: Flow::default() }
    }

    #[test]
    fn a_scheduled_task_updates_with_what_was_decided_in_the_window() {
        let dir = TempDir::new();
        let (url, asked) = connect_server(|_| None);
        let Order { mut plan, programs, .. } = order(&dir, &url, None);
        let folder = plan.found.folder.clone();
        std::fs::write(std::path::Path::new(&folder).join("notes.md"), "x").unwrap();
        plan = bundle::survey(&folder, &plan.found, &programs, &Flow::default()).unwrap();
        plan.files.iter_mut().for_each(|f| f.goes = f.name != "notes.md");
        assert_eq!(plan.decisions(), (vec!["people.csv".to_owned()], vec!["notes.md".to_owned()]));
        let (end, progress) = run(Order { plan, title: "Flu".into(), server: url.clone(), key: "right".into(), target: None, programs: programs.clone(), flow: Flow::default() });
        assert_eq!(end, Ok(()));

        let mut settings = Settings::default();
        settings.deployed(progress.made.unwrap());
        settings.use_program(Language::Python, &folder, programs.python.as_deref().unwrap());
        // This one came later, and nobody has looked at it.
        std::fs::write(std::path::Path::new(&folder).join("new people.csv"), "name\n").unwrap();
        let said = Mutex::new(String::new());
        let go = |arguments: &[&str], settings: &Settings, server: Option<&str>, key: Option<&str>| {
            said.lock().unwrap().clear();
            let arguments: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
            let var = |name: &str| if name == "CONNECT_SERVER" { server } else { key }.map(str::to_owned);
            without_window(&arguments, settings, &Flow::default(), &var, &|text| said.lock().unwrap().extend([text, "\n"]))
        };
        asked.lock().unwrap().clear();
        assert_eq!(go(&[&folder], &settings, Some(&url), Some("right")), 0, "{}", said.lock().unwrap());
        assert!(said.lock().unwrap().ends_with("Ready\nDone. https://connect.example.org/content/11-aa/\n"), "{}", said.lock().unwrap());
        assert!(!said.lock().unwrap().contains("right"), "the key is never printed");
        let bundle = asked.lock().unwrap().iter().find(|a| a.line.ends_with("/bundles")).unwrap().body.clone();
        assert_eq!(unpack(&bundle).keys().collect::<Vec<_>>(), ["app.py", "manifest.json", "people.csv", "requirements.txt"]);

        // On another computer, where nothing is known.
        assert_eq!(go(&[&folder], &Settings::default(), Some(&url), Some("right")), 1);
        assert!(said.lock().unwrap().contains("not deployed from here before"));
        asked.lock().unwrap().clear();
        assert_eq!(go(&[&folder, "--content", "11-aa"], &Settings::default(), Some(&url), Some("right")), 0);
        let bundle = asked.lock().unwrap().iter().find(|a| a.line.ends_with("/bundles")).unwrap().body.clone();
        assert!(!unpack(&bundle).contains_key("people.csv"), "data stays unless someone decided otherwise");

        for (arguments, server, key, part) in [
            (vec![], None, None, "Usage:"),
            (vec![folder.as_str(), "--what"], None, None, "Usage:"),
            (vec![folder.as_str()], None, None, "No server is known"),
            (vec![folder.as_str()], Some(url.as_str()), None, "No key is known"),
            (vec![folder.as_str()], Some(url.as_str()), Some("wrong"), "does not accept this API key"),
            (vec![folder.as_str(), "--content", "../x"], Some(url.as_str()), Some("right"), "needs the GUID"),
            (vec![folder.as_str(), "--file", "other.py"], Some(url.as_str()), Some("right"), "not deployed from here before"),
        ] {
            assert_eq!(go(&arguments, &settings, server, key), 1);
            assert!(said.lock().unwrap().contains(part), "{part}: {}", said.lock().unwrap());
        }
    }

    fn run(order: Order) -> (Result<(), Trouble>, Progress) {
        let progress = Mutex::new(Progress::default());
        let end = carry_out(order, &|change: &mut dyn FnMut(&mut Progress)| change(&mut progress.lock().unwrap()));
        (end, progress.into_inner().unwrap())
    }

    #[test]
    fn a_new_app_gets_a_place_and_everything_it_needs() {
        let dir = TempDir::new();
        let (url, asked) = connect_server(|_| None);
        let (end, progress) = run(order(&dir, &url, None));
        assert_eq!(end, Ok(()));
        assert_eq!(
            lines(&asked),
            ["GET /server_settings/python", "POST /content", "POST /content/11-aa/bundles", "POST /content/11-aa/deploy", "GET /tasks/t1?first=0&wait=1", "GET /tasks/t1?first=2&wait=1"]
        );
        let asked = asked.lock().unwrap();
        let body = |at: usize| serde_json::from_slice::<Value>(&asked[at].body).unwrap();
        assert_eq!(body(1), json!({ "name": "flu-watch-2026", "title": "Flu Watch: 2026!", "access_type": "acl" }));
        assert_eq!(body(3), json!({ "bundle_id": "7" }));
        let files = unpack(&asked[2].body);
        assert_eq!(files.keys().collect::<Vec<_>>(), ["app.py", "manifest.json", "requirements.txt"], "the data stays here");
        let list: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
        assert_eq!(list["python"]["version"], "3.12.7", "a version that the server has");
        assert_eq!(progress.log, ["This computer has Python 3.12.4. The server will use 3.12.7.", "Installing shiny", "Installed", "Ready"]);
        let made = progress.made.unwrap();
        assert_eq!((made.guid.as_str(), made.url.as_str()), ("11-aa", "https://connect.example.org/content/11-aa/"));
        assert_eq!(made.page, format!("{url}/connect/#/apps/11-aa"), "only web addresses are opened");
    }

    #[test]
    fn an_update_goes_to_the_same_place() {
        let dir = TempDir::new();
        let (url, asked) = connect_server(|_| None);
        let earlier = Deployment { guid: "11-aa".into(), title: "Old name".into(), ..Default::default() };
        let (end, progress) = run(order(&dir, &url, Some(earlier)));
        assert_eq!(end, Ok(()));
        assert_eq!(lines(&asked)[1..3], ["PATCH /content/11-aa", "POST /content/11-aa/bundles"]);
        assert_eq!(progress.made.unwrap().title, "Flu Watch: 2026!");

        let gone = Deployment { guid: "22-bb".into(), title: "Flu Watch: 2026!".into(), ..Default::default() };
        let (end, _) = run(order(&dir, &url, Some(gone)));
        assert_eq!(end.unwrap_err(), Trouble { status: 404, text: "It is not on the server any more. Someone may have deleted it there.".into() });
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let dir = TempDir::new();
        let count = std::sync::atomic::AtomicUsize::new(0);
        let (url, asked) = connect_server(move |line| {
            (line == "POST /__api__/v1/content" && count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 2).then(|| (409, r#"{"code":26,"error":"taken"}"#.into()))
        });
        assert_eq!(run(order(&dir, &url, None)).0, Ok(()));
        let asked = asked.lock().unwrap();
        let names: Vec<String> = asked.iter().filter(|a| a.line.ends_with("/content")).map(|a| serde_json::from_slice::<Value>(&a.body).unwrap()["name"].as_str().unwrap().to_owned()).collect();
        assert_eq!(names, ["flu-watch-2026", "flu-watch-2026-2", "flu-watch-2026-3"]);
    }

    #[test]
    fn what_goes_wrong_is_said_in_plain_words() {
        let dir = TempDir::new();
        let (url, asked) = connect_server(|line| {
            line.contains("/tasks/").then(|| (200, r#"{"output":["Error in library(sf)"],"last":1,"finished":true,"code":1,"error":"An error occurred while building."}"#.into()))
        });
        let (end, progress) = run(order(&dir, &url, None));
        assert_eq!(end.unwrap_err().text, "The server could not set it up: An error occurred while building. The lines below say more.");
        assert!(progress.made.is_some(), "the next try goes to the same place");
        assert_eq!(progress.log.last().unwrap(), "Error in library(sf)");

        let wrong = Order { key: "wrong".into(), ..order(&dir, &url, None) };
        let before = asked.lock().unwrap().len();
        let (end, progress) = run(wrong);
        assert_eq!(end.unwrap_err(), Trouble { status: 401, text: "The server does not accept this API key.".into() });
        assert!(progress.made.is_none());
        assert!(!lines(&asked)[before..].iter().any(|l| l.contains("bundles")), "nothing is uploaded");

        let mut missing = order(&dir, &url, None);
        std::fs::write(dir.0.join("Flu Watch/app.py"), "import streamlit\nimport colleague_tools\n").unwrap();
        missing.plan.settle(&missing.programs);
        assert!(run(missing).0.unwrap_err().text.starts_with("colleague_tools is not installed"));
    }

    #[test]
    fn addresses_from_the_browser_are_understood() {
        assert_eq!(addresses("connect.example.org"), ["https://connect.example.org"]);
        assert_eq!(addresses(" https://Connect.Example.org/connect/#/apps/11/access "), ["https://connect.example.org", "https://connect.example.org/connect"]);
        assert_eq!(addresses("https://example.org/rsc/connect/#/content"), ["https://example.org/rsc", "https://example.org/rsc/connect"]);
        assert_eq!(addresses("http://127.0.0.1:3939/content/11-aa/?x=1")[0], "http://127.0.0.1:3939");
        assert_eq!(addresses("https://example.org/rsc/"), ["https://example.org/rsc"]);
        for wrong in ["", "  ", "two words", "ftp://example.org", "https://good.org@bad.org"] {
            assert_eq!(addresses(wrong), [""; 0], "{wrong}");
        }
    }

    #[test]
    fn signing_in_checks_the_address_the_key_and_the_role() {
        let (url, _) = connect_server(|_| None);
        assert_eq!(connect(&format!("{url}/connect/#/apps"), "right"), Ok((url.clone(), "ana".into())));
        assert_eq!(connect(&url, "wrong").unwrap_err().text, "The server does not accept this API key.");
        let (below, _) = connect_server(|line| (!line.contains("/connect/__api__")).then(|| (404, "<html>".into())).or(Some((200, r#"{"username":"ana"}"#.into()))));
        assert_eq!(connect(&format!("{below}/connect"), "right"), Ok((format!("{below}/connect"), "ana".into())), "a server may live in such a folder");
        let (viewer, _) = connect_server(|_| Some((200, r#"{"username":"ana","user_role":"viewer"}"#.into())));
        assert!(connect(&viewer, "right").unwrap_err().text.contains("make you a publisher"));
        let (page, _) = connect_server(|_| Some((200, "<html>Welcome</html>".into())));
        assert_eq!(connect(&page, "right").unwrap_err().text, "There is no Posit Connect at this address.");
        let (away, _) = connect_server(|_| Some((302, String::new())));
        assert!(connect(&away, "right").unwrap_err().text.starts_with("The server sends visitors to another address."));
        assert_eq!(connect("two words", "right").unwrap_err().text, "This is not a web address.");
    }

    #[test]
    fn names_fit_the_rules_of_the_server() {
        for (title, name) in [("Flu Watch: 2026!", "flu-watch-2026"), ("Übersicht", "bersicht"), ("日本", "app"), ("x", "x-app"), ("a_b.c", "a_b.c")] {
            assert_eq!(plain_name(title), name);
        }
        assert!(plain_name(&"long ".repeat(40)).len() <= 60);
    }
}
