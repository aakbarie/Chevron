//! Keys for the services that the user's own scripts talk to.
//!
//! The system's keeper has them, and only the R and Python that Chevron starts get them. The settings know no more
//! than the names. Agents get neither: `keys` tells the data library what to look for in everything that leaves.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use eframe::egui::{Context, OpenUrl, ViewportCommand};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::app::{App, Dialog, Event};
use crate::audit::{Note, Sort};
use crate::memory::same_path;
use crate::oauth::{self, Fault, Provider, Tokens};
use crate::session::{Code, Language};
use crate::settings::Settings;
use crate::ssh::random_hex;
use crate::web;

/// How the keeper calls them, for the user who looks at its list.
const SERVICE: &str = "Integration";
/// A token that ends this soon is renewed before code runs, in seconds.
const SOON: i64 = 60;
/// How long to wait before the same service is asked again.
const PAUSE: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Key,
    Login,
    OAuth,
    #[serde(other)]
    Other,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Key, Self::Login, Self::OAuth, Self::Other];

    pub fn name(self) -> &'static str {
        match self {
            Self::Key => "API Key or Token",
            Self::Login => "User Name and Password",
            Self::OAuth => "OAuth",
            Self::Other => "Other Variables",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Key => "For a service that gives you a key",
            Self::Login => "For a database or a server",
            Self::OAuth => "You sign in with your browser, and Chevron keeps it up to date",
            Self::Other => "Anything else, also lines from a .Renviron or .env file",
        }
    }

    /// The variables that it usually needs: how their names end, and what belongs in them.
    fn rows(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Key => &[("API_KEY", "Key or token"), ("URL", "Address, if your scripts need it")],
            Self::Login => &[("USER", "User name"), ("PASSWORD", "Password"), ("SERVER", "Server, if your scripts need it")],
            Self::OAuth => &[("ACCESS_TOKEN", "")],
            Self::Other => &[("", "Value")],
        }
    }
}

/// What the settings know. There is no key in here.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Integration {
    /// Stays the same when the name changes.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// What the values are called in the environment of a script.
    pub variables: Vec<String>,
    pub provider: Option<Provider>,
    pub everywhere: bool,
    /// Where scripts get it, unless that is everywhere.
    pub projects: Vec<String>,
}

impl Integration {
    pub fn is_on(&self, project: &str) -> bool {
        self.everywhere || self.projects.iter().any(|p| same_path(p, project))
    }

    /// Whether some project gets both.
    fn meets(&self, other: &Self) -> bool {
        match (self.everywhere, other.everywhere) {
            (true, true) => true,
            (true, false) => !other.projects.is_empty(),
            (false, true) => !self.projects.is_empty(),
            (false, false) => self.projects.iter().any(|p| other.is_on(p)),
        }
    }
}

// ---- What the keeper has. None of this can be printed, so that it cannot end up in a message by mistake.

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Value {
    name: String,
    value: String,
    /// It is a key, and not only an address or a name.
    hidden: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Kept {
    values: Vec<Value>,
    /// The secret of the app, for OAuth.
    secret: String,
    access: String,
    refresh: Option<String>,
    until: Option<i64>,
}

impl Kept {
    fn of(id: &str) -> Option<Self> {
        serde_json::from_str(&web::key_for(SERVICE, id)?).ok()
    }

    fn keep(&self, id: &str) -> Result<(), String> {
        web::keep_key(SERVICE, id, &serde_json::to_string(self).map_err(|e| e.to_string())?)
    }

    fn take(&mut self, tokens: Tokens) {
        (self.access, self.refresh, self.until) = (tokens.access, tokens.refresh, tokens.until);
    }

    fn renews(&self, provider: &Provider) -> bool {
        provider.alone || self.refresh.is_some()
    }
}

/// Every key that Chevron keeps, for the data library to look for.
pub fn keys(settings: &Settings) -> Vec<String> {
    let mut out = Vec::new();
    for kept in settings.integrations.iter().filter_map(|i| Kept::of(&i.id)) {
        out.extend(kept.values.into_iter().filter(|v| v.hidden).flat_map(|v| parts(v.value)));
        out.extend([kept.secret, kept.access]);
        out.extend(kept.refresh);
    }
    // A name may stand in the line above the key.
    let last = |service: &str, server: &str| web::key_for(service, server).and_then(|k| k.lines().last().map(str::to_owned));
    out.extend(settings.accounts.iter().filter_map(|a| last(a.service.name(), &a.server)));
    out.extend(settings.connect.iter().filter_map(|c| last(web::CONNECT, &c.0)));
    out.extend(settings.elsewhere.iter().filter_map(|c| c.key()));
    out.extend(settings.foundry.iter().filter_map(|f| f.key().ok()?));
    out.extend(settings.models.iter().filter_map(|m| m.key()));
    out
}

/// A key may be a whole file with JSON. Most of its lines are the same for everybody and give nothing away.
fn parts(value: String) -> Vec<String> {
    fn collect(json: &Json, name: &str, all: &mut Vec<(bool, String)>) {
        match json {
            Json::Object(fields) => fields.iter().for_each(|(name, value)| collect(value, name, all)),
            Json::Array(values) => values.iter().for_each(|value| collect(value, name, all)),
            Json::String(text) => {
                let name = name.to_lowercase();
                all.push((["key", "secret", "token", "password"].iter().any(|w| name.contains(w)) && !text.contains("://"), text.clone()));
            }
            _ => {}
        }
    }
    let Some(json) = serde_json::from_str::<Json>(&value).ok().filter(|j| j.is_object() || j.is_array()) else { return vec![value] };
    let mut all = Vec::new();
    collect(&json, "", &mut all);
    let any = all.iter().any(|a| a.0);
    all.into_iter().filter(|a| a.0 || !any).map(|a| a.1).collect()
}

/// Fill one for a picture. Nothing here is a real key.
#[cfg(feature = "shot")]
pub fn made_up(one: &Integration, plain: &[(&str, &str)], until: Option<i64>, renews: bool) {
    let value = |name: &String| {
        let known = plain.iter().find(|p| p.0 == name);
        Value { name: name.clone(), value: known.map_or("not a real key", |p| p.1).into(), hidden: known.is_none() }
    };
    let token = one.provider.is_some();
    let values = if token { Vec::new() } else { one.variables.iter().map(value).collect() };
    let kept = Kept { values, access: if token { "not a real token".into() } else { String::new() }, refresh: renews.then(|| "not a real token".into()), until, ..Default::default() };
    kept.keep(&one.id).expect("this only stays in memory");
}

// ---- Names of variables

/// Make a name such as `REDCAP_API_KEY`.
fn variable(name: &str, end: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_uppercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_');
    // Not CENSUS_API_API_KEY.
    let out = if end.starts_with("API") { out.strip_suffix("_API").unwrap_or(out) } else { out };
    let out = [out, end].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
    if out.starts_with(|c: char| c.is_ascii_digit()) { format!("_{out}") } else { out }
}

fn is_name(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_ascii_digit()) && !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Names that the system, R or Python use for themselves. Changing one of those could break them, or make them load
/// something else.
fn is_taken(name: &str) -> bool {
    const TAKEN: [&str; 32] = [
        "PATH", "PATHEXT", "HOME", "USERPROFILE", "USERNAME", "TEMP", "TMP", "TMPDIR", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC", "APPDATA", "LOCALAPPDATA", "PROGRAMDATA",
        "PROGRAMFILES", "SHELL", "LANG", "TZ", "COLUMNS", "MPLBACKEND", "LD_PRELOAD", "LD_LIBRARY_PATH", "R_HOME", "R_USER", "R_LIBS", "R_LIBS_USER", "R_LIBS_SITE", "R_PROFILE", "R_PROFILE_USER",
        "R_ENVIRON", "R_ENVIRON_USER",
    ];
    let name = name.to_uppercase();
    TAKEN.contains(&name.as_str()) || name.starts_with("DYLD_") || name.strip_prefix("PYTHON").is_some_and(|rest| !rest.starts_with('_'))
}

/// Whether a value may be shown. That needs a name which says so, and no password inside the address.
pub fn is_plain(name: &str, value: &str) -> bool {
    let name = name.to_uppercase();
    let end = name.rsplit('_').next().unwrap_or_default();
    let harmless = ["URL", "URI", "HOST", "SERVER", "USER", "USERNAME", "PORT", "DATABASE", "DB", "REGION", "ENDPOINT", "ADDRESS", "DOMAIN", "SCHEMA"].contains(&end);
    let inside = value.split_once("://").is_some_and(|(_, rest)| rest.split('/').next().is_some_and(|place| place.contains('@')));
    harmless && !inside && !value.contains(['?', ';', '\n']) && !["KEY", "SECRET", "TOKEN", "PASSWORD"].iter().any(|w| name.contains(w))
}

/// Lines such as `NAME=value`, as they are in files called .Renviron or .env. `None` if there is anything else.
fn lines(text: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (name, value) = line.strip_prefix("export ").unwrap_or(line).split_once('=')?;
        let (name, value) = (name.trim(), value.trim());
        if !is_name(name) {
            return None;
        }
        let quoted = ['"', '\''].into_iter().find_map(|q| value.strip_prefix(q)?.strip_suffix(q));
        let value = match quoted {
            // A private key in a single line.
            Some(inside) if inside.starts_with("-----BEGIN") => inside.replace("\\n", "\n"),
            Some(inside) => inside.to_owned(),
            None => value.split(" #").next().unwrap_or_default().trim_end().to_owned(),
        };
        out.push((name.to_owned(), value));
    }
    Some(out).filter(|o| !o.is_empty())
}

/// How a script gets at a value.
pub fn usage(variable: &str) -> [(&'static str, String); 2] {
    [("R", format!("Sys.getenv(\"{variable}\")")), ("Python", format!("os.environ[\"{variable}\"]"))]
}

// ---- The sheet

pub struct Row {
    pub name: String,
    pub value: String,
    pub hint: &'static str,
    /// The name follows the one of the integration, until the user writes another one.
    end: Option<&'static str>,
    /// Under which name the keeper has a value for it, which is not shown.
    pub kept: Option<String>,
}

impl Row {
    fn free(name: String, value: String) -> Self {
        Self { name, value, hint: "Value", end: None, kept: None }
    }

    /// The user wrote the name. A whole line, as from a .env file, is taken apart.
    pub fn named(&mut self) {
        self.end = None;
        if self.name.contains('=')
            && let Some([(name, value)]) = lines(&self.name).as_deref()
        {
            (self.name, self.value) = (name.clone(), value.clone());
        }
    }

    fn is_empty(&self) -> bool {
        self.value.trim().is_empty() && self.kept.is_none()
    }
}

/// Where scripts get it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reach {
    Here,
    Everywhere,
    Off,
}

pub struct Setup {
    /// Tells this sheet from the one before it, as an answer may come late.
    ticket: u64,
    /// The one that is being changed.
    pub id: Option<String>,
    /// `None` until the user has chosen what it is.
    pub kind: Option<Kind>,
    pub name: String,
    pub rows: Vec<Row>,
    pub provider: Provider,
    pub secret: String,
    /// The keeper has a secret for the app.
    pub has_secret: bool,
    /// How the user got in the last time.
    before: Option<Provider>,
    pub reach: Reach,
    /// The open project.
    pub here: Option<String>,
    pub projects: Vec<String>,
    pub busy: bool,
    /// The page in the browser on which the user is signing in.
    pub page: Option<String>,
    pub trouble: Option<String>,
    /// It is new, so the user has to see it.
    pub show_trouble: bool,
    pub removing: bool,
    /// Ends the wait for the browser.
    stop: Arc<AtomicBool>,
}

/// Without the sheet, nobody waits for the browser any more.
impl Drop for Setup {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Setup {
    fn refuse(&mut self, why: String) {
        (self.busy, self.show_trouble, self.trouble) = (false, true, Some(why));
    }

    pub fn choose(&mut self, kind: Kind) {
        self.kind = Some(kind);
        self.rows = kind.rows().iter().map(|(end, hint)| Row { name: String::new(), value: String::new(), hint, end: Some(*end).filter(|e| !e.is_empty()), kept: None }).collect();
        self.renamed();
    }

    /// The names of the variables follow.
    pub fn renamed(&mut self) {
        for row in &mut self.rows {
            if let Some(end) = row.end {
                row.name = variable(&self.name, end);
            }
        }
    }

    pub fn add_row(&mut self) {
        self.rows.push(Row::free(String::new(), String::new()));
    }

    /// Something with several lines was pasted into a field.
    pub fn paste(&mut self, at: usize, text: &str) {
        match lines(text) {
            Some(all) => {
                self.rows.retain(|r| !r.is_empty());
                for (name, value) in all {
                    match self.rows.iter_mut().find(|r| r.name.eq_ignore_ascii_case(&name)) {
                        Some(row) => row.value = value,
                        None => self.rows.push(Row::free(name, value)),
                    }
                }
            }
            None => {
                if let Some(row) = self.rows.get_mut(at) {
                    row.value = text.trim_end().to_owned();
                }
            }
        }
    }

    /// The variable that a script needs most.
    pub fn main_variable(&self) -> Option<&str> {
        let named = || self.rows.iter().filter(|r| is_name(&r.name));
        named().find(|r| !is_plain(&r.name, "")).or_else(|| named().next()).map(|r| r.name.as_str())
    }

    /// Whether the browser has to be asked before this can be saved.
    pub fn needs_sign_in(&self) -> bool {
        let same = |a: &Provider, b: &Provider| {
            let typed = |p: &Provider| (p.address.trim().to_owned(), p.client.trim().to_owned(), p.scopes.trim().to_owned(), p.alone, p.by_hand);
            typed(a) == typed(b) && (!a.by_hand || (&a.authorize, &a.token) == (&b.authorize, &b.token))
        };
        self.kind == Some(Kind::OAuth) && (!self.secret.trim().is_empty() || self.before.as_ref().is_none_or(|b| !same(b, &self.provider)))
    }
}

// ---- The app

/// How it is with one of them.
#[derive(Clone, Default, Debug, PartialEq)]
struct Health {
    missing: bool,
    until: Option<i64>,
    renews: bool,
}

#[derive(Default)]
pub struct Integrations {
    pub shown: bool,
    ticket: u64,
    health: HashMap<String, Health>,
    /// Sign-ins that are being renewed.
    renewing: Vec<String>,
    /// When a service was asked last.
    tried: HashMap<String, Instant>,
    /// Code that waits for a fresh token, and the open project that it is for.
    held: Vec<(u64, Language, Code)>,
}

pub enum Happened {
    Discovered { ticket: u64, result: Result<Provider, String> },
    Tokens { ticket: u64, result: Result<Tokens, Fault> },
    Renewed { id: String, result: Result<(), Fault> },
}

/// Get the next token, and keep it right away. The one before may not work any more.
fn renew(one: &Integration) -> Result<(), Fault> {
    let gone = || Fault::Ended("The sign-in has ended.".into());
    let (provider, before) = (one.provider.as_ref().ok_or_else(gone)?, Kept::of(&one.id).ok_or_else(gone)?);
    let result = oauth::renew(provider, &before.secret, before.refresh.as_deref());
    // The user may have changed it in the meantime, or another window was faster.
    let Some(mut kept) = Kept::of(&one.id).filter(|k| k.access == before.access) else { return Ok(()) };
    match result {
        Ok(tokens) => {
            kept.take(tokens);
            kept.keep(&one.id).map_err(Fault::Other)
        }
        Err(fault) => {
            if matches!(fault, Fault::Ended(_)) {
                (kept.access, kept.refresh) = (String::new(), None);
                kept.keep(&one.id).map_err(Fault::Other)?;
            }
            Err(fault)
        }
    }
}

fn time_of(until: i64) -> String {
    let time = DateTime::from_timestamp(until, 0).unwrap_or_default().with_timezone(&Local);
    time.format(if time.date_naive() == Local::now().date_naive() { "%-I:%M %p" } else { "%b %-d" }).to_string()
}

impl App {
    pub fn show_integrations(&mut self) {
        self.front();
        self.integrations.shown = true;
        self.look_at_integrations();
    }

    /// Ask the keeper which of them are complete.
    pub fn look_at_integrations(&mut self) {
        let health = |one: &Integration| match (Kept::of(&one.id), &one.provider) {
            (None, _) => Health { missing: true, ..Default::default() },
            (Some(_), None) => Health::default(),
            (Some(kept), Some(provider)) => Health { missing: kept.access.is_empty(), until: kept.until, renews: kept.renews(provider) },
        };
        self.integrations.health = self.settings.integrations.iter().map(|i| (i.id.clone(), health(i))).collect();
    }

    /// What the user has to do before scripts can use it.
    pub fn trouble_with(&self, one: &Integration) -> Option<&'static str> {
        let health = self.integrations.health.get(&one.id)?;
        let over = health.until.is_some_and(|u| u <= oauth::now()) && !health.renews;
        match () {
            () if one.provider.is_some() && (health.missing || over) => Some("Sign in again"),
            () if health.missing => Some("The keys are missing"),
            () => None,
        }
    }

    /// When a sign-in ends that nobody can renew.
    pub fn ends(&self, one: &Integration) -> Option<String> {
        let health = self.integrations.health.get(&one.id).filter(|h| !h.renews && !h.missing)?;
        health.until.filter(|u| *u > oauth::now()).map(|u| format!("Signed in until {}", time_of(u)))
    }

    // ---- Adding and changing

    fn new_setup(&mut self) -> Setup {
        self.integrations.ticket += 1;
        let here = self.local_root();
        Setup {
            ticket: self.integrations.ticket,
            id: None,
            kind: None,
            name: String::new(),
            rows: Vec::new(),
            provider: Provider::default(),
            secret: String::new(),
            has_secret: false,
            before: None,
            // A key is only given away where somebody asked for it.
            reach: if here.is_some() { Reach::Here } else { Reach::Everywhere },
            here,
            projects: Vec::new(),
            busy: false,
            page: None,
            trouble: None,
            show_trouble: false,
            removing: false,
            stop: Arc::default(),
        }
    }

    pub fn add_integration(&mut self) {
        self.dialog = Some(Dialog::Integration(Box::new(self.new_setup())));
    }

    pub fn edit_integration(&mut self, id: &str) {
        let Some(one) = self.settings.integrations.iter().find(|i| i.id == id).cloned() else { return };
        let kept = Kept::of(id);
        let mut setup = self.new_setup();
        let values = kept.as_ref().map(|k| k.values.as_slice()).unwrap_or_default();
        for name in &one.variables {
            let mut row = Row::free(name.clone(), String::new());
            if let Some(known) = values.iter().find(|v| v.name == *name) {
                (row.value, row.kept) = if known.hidden { (String::new(), Some(name.clone())) } else { (known.value.clone(), None) };
            }
            setup.rows.push(row);
        }
        setup.reach = match &setup.here {
            _ if one.everywhere => Reach::Everywhere,
            Some(here) if one.is_on(here) => Reach::Here,
            _ => Reach::Off,
        };
        (setup.id, setup.kind) = (Some(one.id.clone()), Some(one.kind));
        (setup.name, setup.projects) = (one.name.clone(), one.projects.clone());
        if let Some(provider) = &one.provider {
            setup.provider = provider.clone();
            setup.has_secret = kept.as_ref().is_some_and(|k| !k.secret.is_empty());
            // One that has ended needs the browser again.
            setup.before = Some(provider.clone()).filter(|_| self.trouble_with(&one).is_none() && kept.is_some_and(|k| !k.access.is_empty()));
        }
        self.dialog = Some(Dialog::Integration(Box::new(setup)));
    }

    /// Posit Connect gives scripts two variables too, where the user turned that on.
    fn connect_as_integration(&self) -> Option<Integration> {
        let variables = vec!["CONNECT_SERVER".into(), "CONNECT_API_KEY".into()];
        self.settings.connect.as_ref().map(|_| Integration { id: "connect".into(), name: web::CONNECT.into(), variables, projects: self.settings.automated.clone(), ..Default::default() })
    }

    /// Two of them cannot fill the same variable in one project.
    fn conflict(&self, one: &Integration) -> Result<(), String> {
        let connect = self.connect_as_integration();
        for other in self.settings.integrations.iter().chain(&connect).filter(|o| o.id != one.id && o.meets(one)) {
            if let Some(name) = one.variables.iter().find(|v| other.variables.iter().any(|o| o.eq_ignore_ascii_case(v))) {
                return Err(format!("{name} already comes from {}. Give it another name, or turn one of them off.", other.name));
            }
        }
        Ok(())
    }

    /// Whether the switch for Posit Connect may be turned on in this project.
    pub fn may_automate(&self, project: &str) -> Result<(), String> {
        let Some(connect) = self.connect_as_integration() else { return Ok(()) };
        let connect = Integration { projects: vec![project.to_owned()], ..connect };
        let other = self.settings.integrations.iter().filter(|o| o.meets(&connect)).find(|o| o.variables.iter().any(|v| connect.variables.iter().any(|c| c.eq_ignore_ascii_case(v))));
        other.map_or(Ok(()), |o| Err(format!("{} already fills these variables. Turn it off first.", o.name)))
    }

    /// Take in what was typed, or say what is wrong with it.
    fn read_setup(&self, setup: &Setup) -> Result<(Integration, Vec<Value>), String> {
        let kind = setup.kind.unwrap_or_default();
        let oauth = kind == Kind::OAuth;
        let name = setup.name.trim().to_owned();
        if name.is_empty() {
            return Err("Give it a name first.".into());
        }
        if self.settings.integrations.iter().any(|i| Some(&i.id) != setup.id.as_ref() && i.name.eq_ignore_ascii_case(&name)) {
            return Err(format!("There is an integration called {name} already."));
        }
        let used: Vec<&Row> = setup.rows.iter().filter(|r| oauth || !r.is_empty()).collect();
        if used.is_empty() {
            return Err("Enter a key first.".into());
        }
        let known = setup.id.as_ref().and_then(|id| Kept::of(id)).unwrap_or_default().values;
        let mut variables: Vec<String> = Vec::new();
        let mut values = Vec::new();
        for row in used {
            let name = row.name.trim().to_owned();
            match () {
                () if name.is_empty() => return Err("Every value needs a name.".into()),
                () if !is_name(&name) => return Err(format!("“{name}” cannot be the name of a variable. Use letters, digits and _.")),
                () if is_taken(&name) => return Err(format!("{name} belongs to the system. Take another name.")),
                () if variables.iter().any(|v| v.eq_ignore_ascii_case(&name)) => return Err(format!("{name} is there twice.")),
                () if row.value.contains('\0') => return Err(format!("The value for {name} cannot be used.")),
                () => {}
            }
            if !oauth {
                let value = match &row.kept {
                    Some(kept) if row.value.is_empty() => known.iter().find(|v| v.name == *kept).map(|v| v.value.clone()).ok_or("The key is not there any more. Enter it again.")?,
                    // A space at the end of a password may be a part of it.
                    _ if kind == Kind::Login => row.value.clone(),
                    _ => row.value.trim().to_owned(),
                };
                // What was a key once stays one, whatever it is called now.
                let hidden = !is_plain(&name, &value) || row.kept.is_some() && row.value.is_empty();
                values.push(Value { name: name.clone(), hidden, value });
            }
            variables.push(name);
        }
        let mut projects = setup.projects.clone();
        if let Some(here) = &setup.here {
            projects.retain(|p| !same_path(p, here));
            if setup.reach == Reach::Here {
                projects.push(here.clone());
            }
        }
        let provider = oauth.then(|| {
            let p = &setup.provider;
            Provider { address: p.address.trim().into(), client: p.client.trim().into(), scopes: p.scopes.trim().into(), ..p.clone() }
        });
        if let Some(p) = &provider {
            let addresses = if p.by_hand { !p.token.trim().is_empty() && (p.alone || !p.authorize.trim().is_empty()) } else { !p.address.is_empty() };
            match () {
                () if !addresses => return Err("Enter the address of the provider first.".into()),
                () if p.client.is_empty() => return Err("Enter the client ID first. The provider gives you one for your app.".into()),
                () if p.alone && setup.secret.trim().is_empty() && !setup.has_secret => return Err("An app that signs in by itself needs a client secret.".into()),
                () => {}
            }
        }
        let one = Integration { id: setup.id.clone().unwrap_or_default(), name, kind, variables, provider, everywhere: setup.reach == Reach::Everywhere, projects };
        self.conflict(&one)?;
        Ok((one, values))
    }

    /// The button that keeps it. For OAuth, somebody may have to sign in first.
    pub fn save_integration(&mut self, ctx: &Context, setup: &mut Setup) -> bool {
        setup.trouble = None;
        if setup.needs_sign_in() {
            match self.read_setup(setup) {
                Err(e) => setup.refuse(e),
                Ok((one, _)) => {
                    setup.busy = true;
                    let (ticket, provider) = (setup.ticket, one.provider.unwrap_or_default());
                    self.job(ctx, move || Event::Keys(Happened::Discovered { ticket, result: oauth::discover(provider) }));
                }
            }
            return false;
        }
        match self.keep_setup(setup, None) {
            Ok(name) => self.tell(ctx, format!("{name} is ready for your scripts")),
            Err(e) => setup.refuse(e),
        }
        setup.trouble.is_none()
    }

    /// The settings learn about it first. A key that nobody knows about could not be taken out of what leaves.
    fn keep_setup(&mut self, setup: &Setup, tokens: Option<Tokens>) -> Result<String, String> {
        let (mut one, values) = self.read_setup(setup)?;
        let new = one.id.is_empty();
        if new {
            let short: String = variable(&one.name, "").to_lowercase().replace('_', "-").chars().take(24).collect();
            one.id = format!("{}-{}", short.trim_matches('-'), &random_hex()[..8]);
        }
        let mut kept = Kept::of(&one.id).unwrap_or_default();
        kept.values = values;
        if !setup.secret.trim().is_empty() {
            kept.secret = setup.secret.trim().to_owned();
        }
        if let Some(tokens) = tokens {
            kept.take(tokens);
        }
        let before = self.settings.integrations.clone();
        let name = one.name.clone();
        let id = one.id.clone();
        match self.settings.integrations.iter_mut().find(|i| i.id == id) {
            Some(old) => *old = one,
            None => self.settings.integrations.push(one),
        }
        if let Err(e) = self.settings.save().and_then(|()| kept.keep(&id)) {
            self.settings.integrations = before;
            if new {
                web::forget_key(SERVICE, &id);
            }
            _ = self.settings.save();
            return Err(e);
        }
        self.integrations.tried.remove(&id);
        self.look_at_integrations();
        self.record(Note::new(Sort::Settings, "Saved the keys of an integration").about(&name));
        self.witness_settings();
        Ok(name)
    }

    pub fn remove_integration(&mut self, ctx: &Context, id: &str) {
        web::forget_key(SERVICE, id);
        let name = self.settings.integrations.iter().find(|i| i.id == id).map(|i| i.name.clone()).unwrap_or_default();
        self.settings.integrations.retain(|i| i.id != id);
        self.save_settings(ctx);
        self.look_at_integrations();
        self.tell(ctx, format!("{name} was removed"));
    }

    /// Turn it on or off for one project.
    pub fn use_integration(&mut self, ctx: &Context, id: &str, project: &str, on: bool) {
        let Some(mut one) = self.settings.integrations.iter().find(|i| i.id == id).cloned() else { return };
        one.projects.retain(|p| !same_path(p, project));
        if on {
            one.projects.push(project.to_owned());
            if let Err(e) = self.conflict(&one) {
                return self.fail(ctx, e);
            }
        }
        if let Some(old) = self.settings.integrations.iter_mut().find(|i| i.id == id) {
            *old = one;
        }
        self.save_settings(ctx);
    }

    // ---- Signing in

    pub fn keys_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Discovered { ticket, result } => {
                let Some(mut setup) = self.take_setup(ticket) else { return };
                match result {
                    Ok(provider) => self.ask_provider(ctx, &mut setup, provider),
                    Err(e) => setup.refuse(e),
                }
                self.dialog = Some(Dialog::Integration(setup));
            }
            Happened::Tokens { ticket, result } => {
                // Without the sheet, nobody wants them any more.
                let Some(mut setup) = self.take_setup(ticket) else { return };
                if setup.page.take().is_some() {
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                setup.busy = false;
                let ends = result.as_ref().ok().filter(|t| t.refresh.is_none() && !setup.provider.alone).and_then(|t| t.until);
                match result.map_err(|f| f.text().to_owned()).and_then(|tokens| self.keep_setup(&setup, Some(tokens))) {
                    Ok(name) => match ends {
                        Some(until) => self.tell(ctx, format!("Signed in to {name} until {}. Many providers need offline_access in the scopes for longer.", time_of(until))),
                        None => self.tell(ctx, format!("Signed in to {name}")),
                    },
                    Err(e) => {
                        setup.refuse(e);
                        self.dialog = Some(Dialog::Integration(setup));
                    }
                }
            }
            Happened::Renewed { id, result } => self.finish_renewing(ctx, id, result),
        }
    }

    /// The user does not want to sign in now, but what they typed stays.
    pub fn stop_waiting(&mut self, setup: &mut Setup) {
        setup.stop.store(true, Ordering::Relaxed);
        self.integrations.ticket += 1;
        (setup.ticket, setup.stop) = (self.integrations.ticket, Arc::default());
        (setup.busy, setup.page) = (false, None);
    }

    /// The sheet that asked, if it is still there.
    fn take_setup(&mut self, ticket: u64) -> Option<Box<Setup>> {
        match self.dialog.take() {
            Some(Dialog::Integration(setup)) if setup.ticket == ticket => Some(setup),
            other => {
                self.dialog = other;
                None
            }
        }
    }

    /// The places are known now. Send the user to the browser, or let the app sign in by itself.
    fn ask_provider(&mut self, ctx: &Context, setup: &mut Setup, provider: Provider) {
        setup.provider = provider.clone();
        let typed = Some(setup.secret.trim().to_owned()).filter(|s| !s.is_empty());
        let secret = typed.or_else(|| Kept::of(setup.id.as_ref()?).map(|k| k.secret)).unwrap_or_default();
        let ticket = setup.ticket;
        if provider.alone {
            return self.job(ctx, move || Event::Keys(Happened::Tokens { ticket, result: oauth::renew(&provider, &secret, None) }));
        }
        match oauth::begin(&provider) {
            Err(e) => setup.refuse(e),
            Ok((page, waiting)) => {
                ctx.open_url(OpenUrl::new_tab(&page));
                setup.page = Some(page);
                let stop = setup.stop.clone();
                self.quietly(ctx, move || Event::Keys(Happened::Tokens { ticket, result: waiting.finish(&provider, &secret, &stop) }));
            }
        }
    }

    // ---- For scripts

    /// What R and Python find in their environment in this folder.
    pub fn given_to(&self, folder: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let server = self.settings.connect.as_ref().filter(|_| self.is_automated(folder)).map(|c| &c.0);
        if let Some((server, key)) = server.and_then(|s| Some((s, web::key_for(web::CONNECT, s)?))) {
            out.extend([("CONNECT_SERVER".into(), server.clone()), ("CONNECT_API_KEY".into(), key)]);
        }
        for one in self.settings.integrations.iter().filter(|i| i.is_on(folder)) {
            let Some(kept) = Kept::of(&one.id) else { continue };
            let token = one.provider.as_ref().and(one.variables.first()).map(|name| (name.clone(), kept.access));
            for (name, value) in kept.values.into_iter().map(|v| (v.name, v.value)).chain(token) {
                if !value.is_empty() && !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                    out.push((name, value));
                }
            }
        }
        out
    }

    /// Renew what has run out, before code runs that may need it. Gives the code back if it does not have to wait.
    pub fn hold(&mut self, ctx: &Context, folder: &str, language: Language, code: Code) -> Option<Code> {
        let tried = |id: &str| self.integrations.tried.get(id).is_some_and(|at| at.elapsed() < PAUSE);
        let due = |one: &&Integration| {
            let Some(provider) = one.provider.as_ref().filter(|_| one.is_on(folder) && !tried(&one.id) && !self.integrations.renewing.contains(&one.id)) else { return false };
            Kept::of(&one.id).is_some_and(|k| k.renews(provider) && k.until.is_some_and(|u| u - SOON <= oauth::now()))
        };
        let due: Vec<Integration> = self.settings.integrations.iter().filter(due).cloned().collect();
        for one in due {
            self.integrations.renewing.push(one.id.clone());
            self.job(ctx, move || Event::Keys(Happened::Renewed { result: renew(&one), id: one.id }));
        }
        if self.integrations.renewing.is_empty() {
            return Some(code);
        }
        self.integrations.held.push((self.rooms.here(), language, code));
        None
    }

    fn finish_renewing(&mut self, ctx: &Context, id: String, result: Result<(), Fault>) {
        self.integrations.renewing.retain(|r| *r != id);
        self.integrations.tried.insert(id.clone(), Instant::now());
        self.look_at_integrations();
        if let Err(fault) = result {
            let name = self.settings.integrations.iter().find(|i| i.id == id).map(|i| i.name.clone()).unwrap_or_default();
            self.fail(ctx, match fault {
                Fault::Ended(_) => format!("Your sign-in to {name} has ended. Sign in again under Integrations."),
                Fault::Other(text) => format!("The sign-in to {name} could not be renewed. {text}"),
            });
        }
        if self.integrations.renewing.is_empty() {
            for (room, language, code) in std::mem::take(&mut self.integrations.held) {
                self.within(room, |app| app.run_code(ctx, language, code));
            }
        }
    }

    /// Whether code of this project waits for a sign-in.
    pub fn code_is_held(&self) -> bool {
        self.integrations.held.iter().any(|h| h.0 == self.rooms.here())
    }

    /// Pretend that this code waits for a sign-in.
    #[cfg(test)]
    pub fn hold_code(&mut self, language: Language, code: Code) {
        self.integrations.held.push((self.rooms.here(), language, code));
    }

    /// Pretend that the sign-in was renewed. Returns how much code had waited for it.
    #[cfg(test)]
    pub fn renew(&mut self, ctx: &Context) -> usize {
        let count = self.integrations.held.len();
        self.finish_renewing(ctx, String::new(), Ok(()));
        count
    }

    /// Ask a service again right away.
    #[cfg(test)]
    pub fn forget_tries(&mut self) {
        self.integrations.tried.clear();
    }

    /// Forget the code of this project that waits.
    pub fn drop_held(&mut self) {
        let here = self.rooms.here();
        self.integrations.held.retain(|h| h.0 != here);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The tokens ran out a while ago. `refresh` takes the place of what would get the next ones.
    pub fn run_out(id: &str, refresh: Option<&str>) {
        let mut kept = Kept::of(id).unwrap();
        kept.until = Some(oauth::now() - 100);
        kept.refresh = refresh.map(str::to_owned);
        kept.keep(id).unwrap();
    }

    #[test]
    fn names_follow_the_service() {
        for (name, end, wanted) in [("REDCap", "API_KEY", "REDCAP_API_KEY"), ("Census API", "API_KEY", "CENSUS_API_KEY"), ("Census API", "URL", "CENSUS_API_URL"), (" Flu-Data (new) ", "USER", "FLU_DATA_NEW_USER"), ("3scale", "URL", "_3SCALE_URL"), ("", "URL", "URL"), ("Café", "", "CAF")] {
            assert_eq!(variable(name, end), wanted);
            assert!(is_name(wanted));
        }
        for wrong in ["", "1A", "A B", "A-B", "A=B", "É", "A\n"] {
            assert!(!is_name(wrong), "{wrong}");
        }
        for name in ["Path", "PYTHONPATH", "pythonstartup", "R_LIBS_USER", "LD_PRELOAD", "DYLD_INSERT_LIBRARIES", "HOME"] {
            assert!(is_taken(name), "{name}");
        }
        for name in ["PYTHON_REGISTRY_TOKEN", "R_HUB_KEY", "GITHUB_PAT", "MY_PATH"] {
            assert!(!is_taken(name), "{name}");
        }
    }

    #[test]
    fn only_harmless_values_are_shown() {
        for (name, value) in [("REDCAP_URL", "https://redcap.example.org/api/"), ("DB_USER", "ana"), ("host", "db.example.org"), ("DB_PORT", "5432")] {
            assert!(is_plain(name, value), "{name}");
        }
        for (name, value) in [("REDCAP_API_KEY", "x"), ("DATABASE_URL", "postgres://ana:secret@db.example.org/flu"), ("SHARE_URL", "https://x.org/a?sig=abc"), ("DB_SERVER", "Server=x;Pwd=y"), ("TOKEN_URL", ""), ("DSN", "a"), ("ANYTHING", "")] {
            assert!(!is_plain(name, value), "{name}");
        }
    }

    #[test]
    fn lines_from_files_are_understood() {
        let text = "# keys\nexport A=1\n\nB = \"two words # and more\"\nC='x=y'\r\nD=plain # a remark\nE=\"-----BEGIN KEY-----\\nabc\\n-----END KEY-----\"\nF=\n";
        let own = |all: &[(&str, &str)]| Some(all.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect::<Vec<_>>());
        assert_eq!(lines(text), own(&[("A", "1"), ("B", "two words # and more"), ("C", "x=y"), ("D", "plain"), ("E", "-----BEGIN KEY-----\nabc\n-----END KEY-----"), ("F", "")]));
        for other in ["", "# only this", "-----BEGIN KEY-----\nabc=\n-----END KEY-----", "{\n\"a\": 1\n}", "hello\nA=1"] {
            assert_eq!(lines(other), None, "{other}");
        }
    }

    #[test]
    fn a_key_in_json_is_found_without_the_lines_around_it() {
        let file = r#"{"type": "service_account", "private_key_id": "0123456789", "private_key": "-----BEGIN\nabc", "token_uri": "https://oauth2.example.org/token", "more": [{"client_secret": "xyz"}]}"#;
        let mut found = parts(file.into());
        found.sort();
        assert_eq!(found, ["-----BEGIN\nabc", "0123456789", "xyz"]);
        assert_eq!(parts(r#"{"a": "first", "b": ["second"]}"#.into()), ["first", "second"], "without a name that says more, all of it may be a key");
        for whole in ["12345678", "a key", "[broken"] {
            assert_eq!(parts(whole.into()), [whole]);
        }
    }

    #[test]
    fn two_can_only_meet_in_a_project() {
        let one = |everywhere: bool, projects: &[&str]| Integration { everywhere, projects: projects.iter().map(|p| (*p).to_owned()).collect(), ..Default::default() };
        for (a, b, wanted) in [
            (one(true, &[]), one(true, &[]), true),
            (one(true, &[]), one(false, &["a"]), true),
            (one(true, &[]), one(false, &[]), false),
            (one(false, &["a", "b"]), one(false, &["b"]), true),
            (one(false, &["a"]), one(false, &["b"]), false),
        ] {
            assert_eq!((a.meets(&b), b.meets(&a)), (wanted, wanted), "{a:?} {b:?}");
        }
    }

    #[test]
    fn settings_from_a_newer_version_are_not_lost() {
        let settings: Settings = serde_json::from_str(r#"{"font_size": 18, "integrations": [{"id": "x", "kind": "hologram", "variables": ["A"]}]}"#).unwrap();
        assert_eq!((settings.font_size, settings.integrations[0].kind), (18.0, Kind::Other));
    }
}
