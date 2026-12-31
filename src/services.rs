//! Connects projects to the plans they have in Azure DevOps, TeamDynamix and Wrike.
//!
//! Every plan becomes a project of its own, or joins one that exists. From then on the project's board is kept
//! in step with it. What changes on the board goes back only after the user has seen it and said yes.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use dataflow::{Flow, Kind as Where, To};
use eframe::egui::Context;

use crate::app::{App, Dialog, Event};
use crate::board::Board;
use crate::explorer::name_of;
use crate::memory::same_path;
use crate::memory_view::plural;
use crate::project::{self, Draft, free_name};
use crate::source::{self, Access, Account, Change, Fault, Outcome, Place, Service, Source};
use crate::web;

/// Projects are not updated by themselves more often than this.
const PAUSE: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct Services {
    /// Tells a sheet from the one before it, as an answer may come late.
    ticket: u64,
    /// The services that are being asked for news.
    pub running: Vec<Service>,
    /// What the user has to know about a service, since the last look.
    pub trouble: Vec<Trouble>,
    updated: HashMap<(Service, String), Instant>,
    /// The user waits for the news, and this is what came so far.
    news: Option<Outcome>,
}

pub struct Trouble {
    pub service: Service,
    pub text: String,
    /// The user can solve it by signing in again.
    pub sign_in: bool,
}

/// Something that a service answered, or that was done with it.
pub enum Happened {
    SignedIn { ticket: u64, key: String, result: Result<Account, String> },
    Places { ticket: u64, result: Result<Vec<Place>, Fault> },
    Parts { ticket: u64, place: String, result: Result<Vec<Place>, Fault> },
    Found { ticket: u64, result: Result<Place, Fault> },
    Added { ticket: u64, done: Vec<(String, Result<usize, String>)>, trouble: Option<Fault> },
    Updated { service: Service, roots: Vec<String>, news: Outcome, trouble: Option<Trouble> },
    ToSend(Vec<Outgoing>),
    Sent { ticket: u64, results: Vec<(String, String, Result<(), String>)> },
}

/// The sheet that brings projects in.
#[derive(Default)]
pub struct Adding {
    ticket: u64,
    /// Bring everything into this project, instead of making new ones.
    pub here: Option<String>,
    pub service: Option<Service>,
    pub signing_in: bool,
    /// The user only wants to sign in, and not to choose projects.
    pub only: bool,
    pub address: String,
    /// Only where a name belongs to the key.
    pub name: String,
    pub key: String,
    pub busy: bool,
    pub trouble: Option<String>,
    /// What there is to choose from, once the service has answered.
    pub places: Option<Vec<Place>>,
    /// The boards inside a place. `None` until they are there.
    pub parts: HashMap<String, Option<Vec<Place>>>,
    pub open: HashSet<String>,
    pub search: String,
    pub chosen: Vec<Place>,
    pub everything: bool,
}

impl Adding {
    pub fn is_chosen(&self, place: &Place) -> bool {
        self.chosen.iter().any(|c| c.id == place.id)
    }

    pub fn toggle(&mut self, place: Place) {
        if self.is_chosen(&place) {
            self.chosen.retain(|c| c.id != place.id);
        } else {
            self.chosen.push(place);
        }
    }

    /// What is in the list, and how deep.
    pub fn rows(&self) -> Vec<(&Place, usize)> {
        let search = self.search.trim().to_lowercase();
        let fits = |p: &Place| search.is_empty() || p.name.to_lowercase().contains(&search) || p.about.to_lowercase().contains(&search);
        let mut out = Vec::new();
        for place in self.places.iter().flatten() {
            let parts = self.parts.get(&place.id).and_then(Option::as_ref).filter(|_| self.open.contains(&place.id));
            let parts: Vec<&Place> = parts.into_iter().flatten().filter(|p| fits(p) || fits(place)).collect();
            if fits(place) || !parts.is_empty() {
                out.push((place, 0));
                out.extend(parts.into_iter().map(|p| (p, 1)));
            }
        }
        out
    }

    /// The search field takes a link from the browser too.
    pub fn link(&self) -> Option<&str> {
        Some(self.search.trim()).filter(|s| s.contains("://"))
    }
}

/// A change that the user may send.
#[derive(Clone, PartialEq, Debug)]
pub struct Outgoing {
    pub root: String,
    pub change: Change,
    pub chosen: bool,
    /// Why it did not work.
    pub trouble: Option<String>,
}

/// The sheet with everything that could go out.
pub struct Sending {
    ticket: u64,
    pub list: Vec<Outgoing>,
    pub busy: bool,
}

/// Get in with the key that was kept.
fn enter(account: &Account) -> Result<Access, Fault> {
    let key = web::key_for(account.service.name(), &account.server).ok_or(Fault::SignIn)?;
    Access::open(account.service, &account.server, &key)
}

/// A board of a team needs the name of its project too, if it does not say it itself.
pub fn whole_name(part: &Place) -> String {
    if part.about.is_empty() || part.name.to_lowercase().contains(&part.about.to_lowercase()) { part.name.clone() } else { format!("{} - {}", part.about, part.name) }
}

/// Bring in one plan. The service answers before anything is created, so that nothing empty stays behind.
fn add(home: &str, here: Option<&str>, access: &Access, place: &Place, everything: bool) -> Result<(String, usize), Fault> {
    let other = Fault::Other;
    let source = Source { service: access.service, server: access.server.clone(), id: place.id.clone(), name: place.name.clone(), everything, left_out: Vec::new() };
    let known: Vec<String> = here.map(|root| Board::load(root, &Board::default())).iter().flat_map(|b| &b.items).filter_map(|i| i.from.clone()).filter(|f| source.has(f)).collect();
    let all = access.pull(&place.id, everything, &known)?;
    let root = match here {
        Some(root) => root.to_owned(),
        None => {
            let draft = Draft { name: free_name(home, &place.name), about: format!("Planned in {}", access.service.name()), kind: project::Kind::Empty, ..Default::default() };
            project::create(home, &draft).map_err(other)?
        }
    };
    source::change_sources(&root, |sources| {
        if !sources.iter().any(|s| s.is(&source)) {
            sources.push(source.clone());
        }
    })
    .map_err(other)?;
    let source = source::sources(&root).into_iter().find(|s| s.is(&source)).unwrap_or(source);
    let news = source::bring(&root, name_of(&root), &source, &all).map_err(other)?;
    Ok((root, news.added))
}

/// Ask one service for news about all of these projects. Only its own server ever gets the key.
fn update(account: &Account, roots: &[String]) -> (Outcome, Option<Trouble>) {
    let mut news = Outcome::default();
    let locked = |fault: Fault| Some(Trouble { service: account.service, text: fault.text(account.service), sign_in: fault == Fault::SignIn });
    let work: Vec<(&String, Vec<Source>)> = roots
        .iter()
        .map(|root| (root, source::sources(root).into_iter().filter(|s| s.service == account.service && s.server == account.server).collect::<Vec<_>>()))
        .filter(|(_, sources)| !sources.is_empty())
        .collect();
    if work.is_empty() {
        return (news, None);
    }
    let access = match enter(account) {
        Ok(access) => access,
        Err(fault) => return (news, locked(fault)),
    };
    let one = |(root, sources): &(&String, Vec<Source>)| -> Vec<Result<Outcome, Fault>> {
        let mut out = Vec::new();
        for source in sources {
            out.push(source::update(root, name_of(root), &access, source));
            if out.last().is_some_and(|r| r.as_ref().is_err_and(|e| *e == Fault::SignIn)) {
                break;
            }
        }
        out
    };
    let mut trouble = None;
    // A few projects at a time, as every service limits how much it is asked.
    for some in work.chunks(3) {
        let results: Vec<_> = std::thread::scope(|scope| {
            let running: Vec<_> = some.iter().map(|w| scope.spawn(|| one(w))).collect();
            running.into_iter().map(|r| r.join().unwrap_or_default()).collect()
        });
        for ((root, _), results) in some.iter().zip(results) {
            for result in results {
                match result {
                    Ok(one) => {
                        news.added += one.added;
                        news.changed.extend(one.changed);
                        news.gone.extend(one.gone);
                    }
                    Err(Fault::SignIn) => return (news, locked(Fault::SignIn)),
                    Err(fault) => trouble = trouble.or(Some(Trouble { service: account.service, text: format!("{}: {}", name_of(root), fault.text(account.service)), sign_in: false })),
                }
            }
        }
    }
    (news, trouble)
}

/// Everything in these projects that could go out. New tasks may be meant only for this computer, so they
/// start without a tick.
fn to_send(roots: &[String]) -> Vec<Outgoing> {
    let mut out = Vec::new();
    for root in roots {
        let changes = source::waiting(&Board::load(root, &Board::default()));
        out.extend(changes.into_iter().map(|change| Outgoing { root: root.clone(), chosen: change.url.is_some(), change, trouble: None }));
    }
    out
}

/// Send one change that the user agreed to. A password or a patient's number in it stops all of it, as a text with
/// a hole would replace the right one there.
fn send(flow: &Flow, access: &Access, one: &Outgoing, me: &str) -> Result<(), String> {
    let to = To::new(Where::Planner, access.service.name());
    let words = one.change.words();
    let cleared = flow.text(&to, name_of(&one.root), vec![format!("{} {}", one.change.key, one.change.title)], &words).map_err(|r| r.why)?;
    if let Some(what) = cleared.left_out().keys().next() {
        return Err(format!("This may hold {}. Take it out, and send it again.", what.name()));
    }
    cleared.deliver(&to).map_err(|r| r.why)?;
    source::send(&one.root, access, &one.change, me)
}

impl App {
    fn next_ticket(&mut self) -> u64 {
        self.services.ticket += 1;
        self.services.ticket
    }

    /// Whether the user can work with this plan right now.
    pub fn is_signed_in(&self, service: Service, server: &str) -> bool {
        self.settings.account(service).is_some_and(|a| a.server == server)
    }

    // ---- Bringing projects in

    pub fn offer_projects(&mut self, ctx: &Context, here: Option<String>, service: Option<Service>) {
        let mut adding = Adding { ticket: self.next_ticket(), here, ..Default::default() };
        // The list shows what is here already.
        self.look_at_projects(ctx);
        if let Some(service) = service {
            self.choose_service(ctx, &mut adding, service);
        }
        self.dialog = Some(Dialog::Adding(Box::new(adding)));
    }

    /// Give the open project a plan that exists already.
    pub fn connect_plan(&mut self, ctx: &Context) {
        match self.local_root() {
            Some(root) => self.offer_projects(ctx, Some(root), None),
            None if self.is_here(ctx, "Plans from other services work") => self.tell(ctx, "Open a project first. Its board comes with it."),
            None => {}
        }
    }

    /// Ask for the address and the key again, for example because the key has expired.
    pub fn offer_sign_in(&mut self, service: Service, server: Option<String>) {
        let address = server.or_else(|| self.settings.account(service).map(|a| a.server.clone())).unwrap_or_default();
        let adding = Adding { address, ticket: self.next_ticket(), service: Some(service), signing_in: true, ..Default::default() };
        self.dialog = Some(Dialog::Adding(Box::new(adding)));
    }

    /// Sign in, without bringing in projects.
    pub fn offer_only_sign_in(&mut self, service: Service) {
        self.offer_sign_in(service, None);
        if let Some(Dialog::Adding(adding)) = &mut self.dialog {
            adding.only = true;
        }
    }

    pub fn choose_service(&mut self, ctx: &Context, adding: &mut Adding, service: Service) {
        *adding = Adding { ticket: adding.ticket, here: adding.here.take(), service: Some(service), ..Default::default() };
        match self.settings.account(service).cloned() {
            Some(account) => self.ask_for_places(ctx, adding, account),
            None => adding.signing_in = true,
        }
    }

    fn ask_for_places(&mut self, ctx: &Context, adding: &mut Adding, account: Account) {
        (adding.signing_in, adding.places, adding.trouble) = (false, None, None);
        adding.address = account.server.clone();
        let ticket = adding.ticket;
        self.job(ctx, move || Event::Services(Happened::Places { ticket, result: enter(&account).and_then(|a| a.places()) }));
    }

    pub fn sign_in_to_service(&mut self, ctx: &Context, adding: &mut Adding) {
        let Some(service) = adding.service else { return };
        (adding.busy, adding.trouble) = (true, None);
        let (ticket, address, name, key) = (adding.ticket, adding.address.clone(), adding.name.trim().to_owned(), adding.key.trim().to_owned());
        let key = if service == Service::Tdx && !name.is_empty() { format!("{name}\n{key}") } else { key };
        self.job(ctx, move || Event::Services(Happened::SignedIn { ticket, result: source::sign_in(service, &address, &key), key }));
    }

    pub fn forget_service(&mut self, ctx: &Context, service: Service) {
        self.settings.accounts.retain(|a| {
            if a.service == service {
                web::forget_key(service.name(), &a.server);
            }
            a.service != service
        });
        self.services.trouble.retain(|t| t.service != service);
        self.save_settings(ctx);
    }

    /// Show or hide the boards inside a place.
    pub fn open_place(&mut self, ctx: &Context, adding: &mut Adding, place: Place) {
        if !adding.open.remove(&place.id) {
            adding.open.insert(place.id.clone());
            if let (false, Some(account)) = (adding.parts.contains_key(&place.id), adding.service.and_then(|s| self.settings.account(s)).cloned()) {
                adding.parts.insert(place.id.clone(), None);
                let ticket = adding.ticket;
                self.job(ctx, move || Event::Services(Happened::Parts { ticket, result: enter(&account).and_then(|a| a.parts(&place)), place: place.id }));
            }
        }
    }

    /// Look for the plan on a page in the browser.
    pub fn find_place(&mut self, ctx: &Context, adding: &mut Adding) {
        let (Some(link), Some(account)) = (adding.link().map(str::to_owned), adding.service.and_then(|s| self.settings.account(s)).cloned()) else { return };
        (adding.busy, adding.trouble) = (true, None);
        let ticket = adding.ticket;
        self.job(ctx, move || Event::Services(Happened::Found { ticket, result: enter(&account).and_then(|a| a.find(&link)) }));
    }

    pub fn add_projects_from_service(&mut self, ctx: &Context, adding: &mut Adding) {
        let Some(account) = adding.service.and_then(|s| self.settings.account(s)).cloned() else { return };
        (adding.busy, adding.trouble) = (true, None);
        let (ticket, here, places, everything, home) = (adding.ticket, adding.here.clone(), adding.chosen.clone(), adding.everything, self.projects_folder());
        self.job(ctx, move || {
            let mut done = Vec::new();
            let mut trouble = None;
            match enter(&account) {
                Err(fault) => trouble = Some(fault),
                Ok(access) => {
                    for place in &places {
                        match add(&home, here.as_deref(), &access, place, everything) {
                            Ok((root, count)) => done.push((root, Ok(count))),
                            Err(Fault::SignIn) => {
                                trouble = Some(Fault::SignIn);
                                break;
                            }
                            Err(fault) => done.push((place.id.clone(), Err(format!("{}: {}", place.name, fault.text(account.service))))),
                        }
                    }
                }
            }
            Event::Services(Happened::Added { ticket, done, trouble })
        });
    }

    /// The sheet that asked, if it is still there.
    fn adding(&mut self, ticket: u64) -> Option<&mut Adding> {
        match &mut self.dialog {
            Some(Dialog::Adding(adding)) if adding.ticket == ticket => Some(adding),
            _ => None,
        }
    }

    /// A service refused the sheet something. If that was because of the key, ask for a new one.
    fn refused(&mut self, ticket: u64, fault: &Fault) {
        let Some(adding) = self.adding(ticket) else { return };
        adding.busy = false;
        adding.signing_in |= *fault == Fault::SignIn;
        adding.trouble = adding.service.map(|s| fault.text(s));
    }

    pub fn service_answered(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::SignedIn { ticket, key, result } => {
                // If the sheet was closed in the meantime, nothing is kept.
                let Some(adding) = self.adding(ticket) else { return };
                adding.busy = false;
                match result {
                    Err(text) => adding.trouble = Some(text),
                    Ok(account) => {
                        adding.key.clear();
                        if adding.only {
                            let who = if account.user.is_empty() { String::new() } else { format!(" as {}", account.user) };
                            self.dialog = None;
                            self.tell(ctx, format!("Signed in to {}{who}", account.service.name()));
                            return self.keep_account(ctx, account, &key);
                        }
                        self.keep_account(ctx, account.clone(), &key);
                        let Some(Dialog::Adding(mut adding)) = self.dialog.take() else { return };
                        self.ask_for_places(ctx, &mut adding, account);
                        self.dialog = Some(Dialog::Adding(adding));
                    }
                }
            }
            Happened::Places { ticket, result: Ok(places) } => {
                if let Some(adding) = self.adding(ticket) {
                    adding.places = Some(places);
                }
            }
            Happened::Parts { ticket, place, result: Ok(parts) } => {
                if let Some(adding) = self.adding(ticket) {
                    adding.parts.insert(place, Some(parts));
                }
            }
            Happened::Found { ticket, result: Ok(place) } => {
                if let Some(adding) = self.adding(ticket) {
                    adding.busy = false;
                    adding.search.clear();
                    if !adding.is_chosen(&place) {
                        adding.chosen.push(place.clone());
                    }
                    let places = adding.places.get_or_insert_default();
                    if !places.iter().any(|p| p.id == place.id) {
                        places.insert(0, place);
                    }
                }
            }
            Happened::Parts { ticket, place, result: Err(fault) } => {
                if let Some(adding) = self.adding(ticket) {
                    adding.parts.remove(&place);
                    adding.open.remove(&place);
                }
                self.refused(ticket, &fault);
            }
            Happened::Places { ticket, result: Err(fault) } | Happened::Found { ticket, result: Err(fault) } => self.refused(ticket, &fault),
            Happened::Added { ticket, done, trouble } => self.finish_adding(ctx, ticket, done, trouble),
            Happened::Updated { service, roots, news, trouble } => self.finish_update(ctx, service, roots, news, trouble),
            Happened::ToSend(list) if list.is_empty() => self.tell(ctx, "There are no changes to send"),
            Happened::ToSend(list) => {
                let ticket = self.next_ticket();
                self.dialog = Some(Dialog::Sending(Box::new(Sending { ticket, list, busy: false })));
            }
            Happened::Sent { ticket, results } => self.finish_sending(ctx, ticket, results),
        }
    }

    fn keep_account(&mut self, ctx: &Context, account: Account, key: &str) {
        let service = account.service;
        if let Some(old) = self.settings.account(service).filter(|a| a.server != account.server) {
            web::forget_key(service.name(), &old.server);
        }
        let kept = web::keep_key(service.name(), &account.server, key);
        self.settings.accounts.retain(|a| a.service != service);
        self.settings.accounts.push(account);
        self.services.trouble.retain(|t| t.service != service);
        self.services.updated.retain(|k, _| k.0 != service);
        self.save_settings(ctx);
        if let Err(e) = kept {
            self.fail(ctx, e);
        }
        self.update_plans(ctx, false);
    }

    fn finish_adding(&mut self, ctx: &Context, ticket: u64, done: Vec<(String, Result<usize, String>)>, trouble: Option<Fault>) {
        let mut good: Vec<&String> = Vec::new();
        let mut count = 0;
        let mut bad: Vec<(&String, &String)> = Vec::new();
        for (what, result) in &done {
            match result {
                Ok(n) => {
                    if !good.contains(&what) {
                        good.push(what);
                    }
                    count += n;
                }
                Err(text) => bad.push((what, text)),
            }
        }
        if !good.is_empty() {
            // The page can show them right away, without looking for them first.
            let new = good.iter().filter(|r| !self.projects.contains(r)).map(|r| (*r).clone()).collect::<Vec<_>>();
            self.projects.extend(new);
            self.look_for_projects(ctx);
        }
        let here = self.adding(ticket).and_then(|a| a.here.clone());
        if let Some(adding) = self.adding(ticket) {
            adding.busy = false;
            // What worked must not be added a second time.
            adding.chosen.retain(|c| bad.iter().any(|b| *b.0 == c.id));
            adding.trouble = bad.first().map(|b| b.1.clone());
        }
        if let Some(fault) = trouble {
            return self.refused(ticket, &fault);
        }
        if let Some((_, text)) = bad.first() {
            if self.adding(ticket).is_none() {
                self.fail(ctx, (*text).clone());
            }
            return self.look_at_projects(ctx);
        }
        if self.adding(ticket).is_some() {
            self.dialog = None;
            if here.is_none() {
                self.show_overview(ctx);
            }
        }
        self.look_at_board(ctx);
        self.look_at_projects(ctx);
        let what = if here.is_some() { "the plan".to_owned() } else { plural(good.len(), "project") };
        self.tell(ctx, format!("Added {what} with {}", plural(count, "item")));
    }

    // ---- Keeping them in step

    /// Ask every service that the user is signed in to. `asked` means that they wait for the answer.
    pub fn update_plans(&mut self, ctx: &Context, asked: bool) {
        let mut roots = self.known_projects();
        if !self.planning.root.is_empty() && self.planning.folder.is_local() && !roots.iter().any(|r| same_path(r, &self.planning.root)) {
            roots.push(self.planning.root.clone());
        }
        self.update_these(ctx, roots, asked);
    }

    /// Without the user waiting, only what was not looked at for a while.
    pub fn update_these(&mut self, ctx: &Context, roots: Vec<String>, asked: bool) {
        let accounts: Vec<Account> = self.settings.accounts.iter().filter(|a| !self.services.running.contains(&a.service)).cloned().collect();
        if asked {
            if self.settings.accounts.is_empty() {
                return self.tell(ctx, "None of your projects gets its plan from a service yet");
            }
            self.services.news.get_or_insert_default();
        }
        for account in accounts {
            let old = |root: &&String| asked || self.services.updated.get(&(account.service, (*root).clone())).is_none_or(|at| at.elapsed() > PAUSE);
            let roots: Vec<String> = roots.iter().filter(old).cloned().collect();
            if roots.is_empty() {
                continue;
            }
            self.services.running.push(account.service);
            let work = move || {
                let (news, trouble) = update(&account, &roots);
                Event::Services(Happened::Updated { service: account.service, roots, news, trouble })
            };
            if asked { self.job(ctx, work) } else { self.quietly(ctx, work) }
        }
    }

    fn finish_update(&mut self, ctx: &Context, service: Service, roots: Vec<String>, news: Outcome, trouble: Option<Trouble>) {
        self.services.running.retain(|s| *s != service);
        self.services.trouble.retain(|t| t.service != service);
        if let Some(trouble) = trouble {
            self.services.trouble.push(trouble);
        } else {
            self.services.updated.extend(roots.into_iter().map(|r| ((service, r), Instant::now())));
        }
        if news != Outcome::default() {
            self.look_at_board(ctx);
            self.look_at_projects(ctx);
        }
        if let Some(all) = &mut self.services.news {
            all.added += news.added;
            all.changed.extend(news.changed);
            all.gone.extend(news.gone);
        }
        if !self.services.running.is_empty() {
            return;
        }
        let Some(news) = self.services.news.take() else { return };
        if let Some(trouble) = self.services.trouble.first() {
            return self.fail(ctx, trouble.text.clone());
        }
        let parts = [(news.added, "new"), (news.changed.len(), "changed"), (news.gone.len(), "gone")];
        let parts: Vec<String> = parts.iter().filter(|p| p.0 > 0).map(|(n, what)| format!("{n} {what}")).collect();
        self.tell(ctx, if parts.is_empty() { "Everything is up to date".to_owned() } else { format!("Updated: {}", parts.join(", ")) });
    }

    /// How long ago this project was updated, in words.
    pub fn updated(&self, service: Service, root: &str) -> Option<String> {
        let minutes = self.services.updated.get(&(service, root.to_owned()))?.elapsed().as_secs() / 60;
        Some(match minutes {
            0 => "Updated just now".into(),
            1..60 => format!("Updated {} ago", plural(minutes as usize, "minute")),
            _ => format!("Updated {} ago", plural(minutes as usize / 60, "hour")),
        })
    }

    /// Leave the plan as it is in the service, and go on without it here. Everything on the board stays.
    pub fn disconnect_plan(&mut self, ctx: &Context, root: String, plan: Source) {
        self.save_board(ctx, move || source::change_sources(&root, |all| all.retain(|s| !s.is(&plan))).map(|()| Some(format!("{} is not connected any more", plan.name))));
    }

    // ---- Sending changes

    /// Show what could go out: from one project, or from all of them.
    pub fn offer_changes(&mut self, ctx: &Context, root: Option<String>) {
        let roots = root.map_or_else(|| self.known_projects(), |r| vec![r]);
        self.job(ctx, move || Event::Services(Happened::ToSend(to_send(&roots))));
    }

    /// The user said yes to everything with a tick.
    pub fn send_changes(&mut self, ctx: &Context, sending: &mut Sending) {
        sending.busy = true;
        let ticket = sending.ticket;
        let list: Vec<Outgoing> = sending.list.iter().filter(|o| o.chosen).cloned().collect();
        let (accounts, flow, me) = (self.settings.accounts.clone(), self.flow.clone(), self.my_name());
        self.job(ctx, move || {
            let mut results = Vec::new();
            for service in Service::ALL {
                let mine: Vec<&Outgoing> = list.iter().filter(|o| o.change.service == service).collect();
                if mine.is_empty() {
                    continue;
                }
                let access = accounts.iter().find(|a| a.service == service).ok_or(Fault::SignIn).and_then(enter);
                for one in mine {
                    let result = access.as_ref().map_err(|e| e.text(service)).and_then(|a| send(&flow, a, one, &me));
                    results.push((one.root.clone(), one.change.key.clone(), result));
                }
            }
            Event::Services(Happened::Sent { ticket, results })
        });
    }

    fn finish_sending(&mut self, ctx: &Context, ticket: u64, results: Vec<(String, String, Result<(), String>)>) {
        self.look_at_board(ctx);
        self.look_at_projects(ctx);
        let sent = results.iter().filter(|r| r.2.is_ok()).count();
        let failed: Vec<&(String, String, Result<(), String>)> = results.iter().filter(|r| r.2.is_err()).collect();
        let open = match &mut self.dialog {
            Some(Dialog::Sending(sending)) if sending.ticket == ticket => {
                sending.busy = false;
                sending.list.retain(|o| !results.iter().any(|r| r.2.is_ok() && r.0 == o.root && r.1 == o.change.key));
                for one in &mut sending.list {
                    let result = failed.iter().find(|r| r.0 == one.root && r.1 == one.change.key);
                    one.trouble = result.and_then(|r| r.2.as_ref().err().cloned());
                }
                true
            }
            _ => false,
        };
        match failed.first() {
            None => {
                if open {
                    self.dialog = None;
                }
                self.tell(ctx, format!("Sent {}", plural(sent, "change")));
            }
            Some((_, key, Err(why))) if !open => self.fail(ctx, format!("{key} was not sent. {why}")),
            Some(_) => {}
        }
    }

    /// What was removed from a board must not come back with the next update.
    /// For pictures: as if all of them had just been asked, which never happens there.
    #[cfg(feature = "shot")]
    pub fn pretend_updated(&mut self, roots: &[String]) {
        let all = Service::ALL.into_iter().flat_map(|s| roots.iter().map(move |r| ((s, r.clone()), Instant::now())));
        self.services.updated.extend(all);
    }

    #[cfg(test)]
    pub fn services_are_busy(&self) -> bool {
        !self.services.running.is_empty()
    }
}

/// What was removed from a board must not come back with the next update.
pub fn leave_out(root: &str, url: &str) -> Result<(), String> {
    let Some(id) = source::id_of(url).map(source::unescape) else { return Ok(()) };
    source::change_sources(root, |all| {
        for one in all.iter_mut().filter(|s| s.has(url)) {
            if !one.left_out.contains(&id) {
                one.left_out.push(id.clone());
            }
        }
    })
}

/// How much on this board a service does not know yet. New tasks do not count, as they may be meant to stay here.
pub fn count_waiting(board: &Board) -> usize {
    if board.sources.is_empty() { 0 } else { source::waiting(board).iter().filter(|c| c.url.is_some()).count() }
}
