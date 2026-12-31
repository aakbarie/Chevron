//! Tasks from the board for agents that run somewhere else, such as on a server of the team (see `a2a`).
//!
//! Such an agent cannot look into the project. It gets the task and the files that the user chooses, through the same
//! rules as every other agent, and what it gives back becomes a proposal like any other. It may take hours, so what is
//! still on its way is written down, and the next window goes on with it.

use std::collections::HashSet;
use std::fs::{self, File};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dataflow::{Cleared, Flow, Kind, Refused};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

use crate::a2a::{self, Ask, Contact, Fault, Piece, Reply, Words};
use crate::agent::{Agent, Entry, Who};
use crate::app::{App, Dialog, Event};
use crate::audit::{Note, Sort};
use crate::board::{self, Board, State};
use crate::connect::Client;
use crate::explorer::name_of;
use crate::folder::Folder;
use crate::history::History;
use crate::machine::Machine;
use crate::mail::{Answer, Letter, Mailbox, What};
use crate::mcp;
use crate::memory::same_path;
use crate::memory_view::plural;
use crate::team::together;
use crate::web;

/// How long to wait before asking again how it goes, in milliseconds. The last one stays.
const PAUSES: [u64; 6] = if cfg!(test) { [20; 6] } else { [2_000, 3_000, 5_000, 10_000, 20_000, 30_000] };
/// No message is larger than this.
const LARGEST: usize = 1_000_000;

fn after(pauses: usize) -> Instant {
    Instant::now() + Duration::from_millis(PAUSES[pauses.min(PAUSES.len() - 1)])
}

#[derive(Default)]
pub struct Errands {
    /// Where they are written down. `None` keeps them in memory, which tests rely on.
    pub folder: Option<PathBuf>,
    all: Vec<Errand>,
    ticket: u64,
}

/// What it takes to go on with one in another window.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Kept {
    /// The same as that of the task in the window.
    token: String,
    contact: Contact,
    root: String,
    /// The task on the board.
    card: String,
    title: String,
    /// Its number and the conversation, as the agent calls them.
    task: Option<String>,
    context: Option<String>,
    /// The files as the agent has seen them.
    files: Vec<(String, String)>,
    /// What was said: whether the user did, and the text.
    said: Vec<(bool, String)>,
}

struct Errand {
    kept: Kept,
    /// Held for as long as this window looks after it.
    lock: Option<File>,
    /// An answer is on its way.
    asking: bool,
    /// When to ask again how it goes.
    due: Option<Instant>,
    pauses: usize,
    /// Counts what the user did. Answers from before do not count any more.
    round: usize,
    /// The rounds that the user stopped, and what was called off then. An agent gives a task its number only in its
    /// first answer, and that may still be on its way.
    stopped: Vec<(usize, Option<String>)>,
    calling_back: bool,
    /// The user knows that it cannot be reached.
    silent: bool,
    /// Something from the user is on its way, and not only a question how it goes.
    speaking: bool,
    /// Nobody knows whether the last answer of the user has arrived.
    unsure: bool,
    /// The last thing it said while it worked.
    step: String,
}

/// The sheet in which the user puts together what an agent gets.
#[derive(Default)]
pub struct Packing {
    ticket: u64,
    pub key: String,
    pub title: String,
    pub contact: Option<Contact>,
    /// Every file of the project, once they are known.
    pub all: Vec<String>,
    pub files: Vec<String>,
    pub search: String,
    pub words: String,
    /// Everything it would get, once the user wants to see it.
    pub preview: Option<String>,
    pub showing: bool,
    pub busy: bool,
    pub trouble: Option<String>,
}

/// The sheet for an agent: who it is, and the key for it.
#[derive(Default)]
pub struct Meeting {
    ticket: u64,
    pub address: String,
    pub found: Option<Contact>,
    pub key: String,
    /// It is in the list already.
    pub known: bool,
    pub removing: bool,
    pub busy: bool,
    pub trouble: Option<String>,
}

/// What goes to an agent, after the rules have looked at it.
pub struct Parcel {
    text: Cleared<String>,
    files: Vec<(String, Cleared<String>)>,
}

/// Something came back.
pub enum Happened {
    Found { ticket: u64, result: Result<Contact, String> },
    Tried { ticket: u64, key: String, result: Result<(), String> },
    Listed { ticket: u64, all: Vec<String>, named: Vec<String> },
    Seen { ticket: u64, result: Result<String, String> },
    Packed { ticket: u64, result: Result<Parcel, String> },
    /// The user wrote again, and this goes along.
    Refreshed { token: String, round: usize, text: String, result: Result<Parcel, String> },
    Answered { token: String, round: usize, result: Result<Reply, Fault> },
    Unpacked { token: String, letters: Vec<Letter>, trouble: Vec<(String, String)> },
    CalledBack { token: String, result: Result<Reply, Fault> },
    Reported(Result<(), String>),
    /// Those that no window looks after.
    Left(Vec<(Vec<u8>, File)>),
}

impl Parcel {
    /// Everything as one text, for the user to read before it goes.
    fn look(&self) -> String {
        let files: Vec<String> = self.files.iter().map(|(name, text)| a2a::shown(name, text.look())).collect();
        std::iter::once(self.text.look().clone()).chain(files).collect::<Vec<_>>().join("\n")
    }

    fn size(&self) -> usize {
        self.text.look().len() + self.files.iter().map(|f| f.1.look().len()).sum::<usize>()
    }

    /// What the agent will have seen.
    fn seen(&self) -> Vec<(String, String)> {
        self.files.iter().map(|(name, text)| (name.clone(), text.look().clone())).collect()
    }

    fn left_out(&self) -> Vec<&'static str> {
        let mut out: Vec<&str> = std::iter::once(&self.text).chain(self.files.iter().map(|f| &f.1)).flat_map(|c| c.left_out().keys().map(|w| w.name())).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Hand it over. From here on it counts as having left this computer.
    fn deliver(self, contact: &Contact) -> Result<Words, Refused> {
        let to = contact.place();
        let files = self.files.into_iter().map(|(name, text)| Ok((name, text.deliver(&to)?))).collect::<Result<_, Refused>>()?;
        Ok(Words { text: self.text.deliver(&to)?, files, ..Default::default() })
    }
}

/// How to answer, for an agent that has never heard of Chevron.
fn manners(files: &[String]) -> String {
    let has = match files {
        [] => "You have only what is in this message.".to_owned(),
        files => format!("You have what is in this message, and these files of the project after it, in this order: {}.", files.join(", ")),
    };
    format!(
        "\nHow to work on this:\n\
         - You cannot look into the project. {has} If you need another file or an answer, ask for it.\n\
         - Give back every file that you changed or added as an artifact part of its own: its complete new text, and its path in the project as the filename. \
         If you can only answer with text, write a line such as “File: R/load.R” and after it the complete file in a block of code.\n\
         - Leave a line with [left out] in it exactly as it is. Something private stands there that stays on the user's computer.\n\
         - Say in a few plain sentences what you did and why. The user reviews every change before it is saved.\n\
         - Never ask for passwords, keys or data about people.\n"
    )
}

/// Put together what an agent gets for a task. Nothing leaves yet.
fn pack(flow: &Flow, contact: &Contact, root: &str, key: &str, files: &[String], words: &str, history: Option<&History>) -> Result<Parcel, String> {
    let board = Board::load(root, &Board::default());
    let item = board.get(key).ok_or(format!("{key} is not on the board any more."))?;
    let mut text = format!("Please work on this task from the project “{}”.\n\n{}", name_of(root), board.brief(item));
    if let Some(before) = history.and_then(|h| h.for_agents(root, key)) {
        text += &before;
    }
    if !words.trim().is_empty() {
        text += &format!("\nThe user adds:\n\n{}\n", words.trim());
    }
    // It can't look things up, so it gets everything that an agent has to know here.
    let rules = format!("\nHow the user wants work to be done in this project:\n\n{}\n", crate::guide::instructions(root).1);
    clear(flow, contact, root, format!("{key} on the board"), text + &rules + &manners(files), files)
}

fn clear(flow: &Flow, contact: &Contact, root: &str, what: String, text: String, files: &[String]) -> Result<Parcel, String> {
    let (to, project) = (contact.place(), name_of(root));
    let text = flow.text(&to, project, vec![what], &text).map_err(|r| r.why)?;
    let files = files.iter().map(|name| {
        let name = mcp::file_in(root, name)?;
        Ok((name.clone(), flow.page(&to, project, Path::new(root), &name).map_err(|r| r.why)?))
    });
    let parcel = Parcel { text, files: files.collect::<Result<_, String>>()? };
    if parcel.size() > LARGEST {
        return Err("This is too much for one message. Choose fewer or smaller files.".into());
    }
    Ok(parcel)
}

/// Files of the project that a text speaks of. Those of the board are in the text already.
fn named_in<'a>(text: &str, files: &'a [String]) -> Vec<&'a String> {
    let words: HashSet<&str> = text.split(|c: char| c.is_whitespace() || "`'\"“”‘’(),;:<>[]*".contains(c)).map(|w| w.trim_end_matches(['.', '!', '?'])).collect();
    let last = |f: &str| f.rsplit('/').next().unwrap_or_default().to_owned();
    let only = |name: &str| files.iter().filter(|f| last(f) == name).count() == 1;
    files.iter().filter(|f| !f.starts_with("board/")).filter(|f| words.contains(f.as_str()) || { let name = last(f); name.contains('.') && words.contains(name.as_str()) && only(&name) }).collect()
}

// ---- What comes back

/// Where a text is different: the place in the old one, and the new lines.
type Hunk = (Range<usize>, Vec<String>);

/// The lines of the old text, and what is different in the new one.
fn hunks(old: &str, new: &str) -> (Vec<String>, Vec<Hunk>) {
    let diff = TextDiff::configure().timeout(Duration::from_millis(800)).diff_lines(old, new);
    let (mut lines, mut out): (Vec<String>, Vec<Hunk>) = (Vec::new(), Vec::new());
    let mut open = false;
    for change in diff.iter_all_changes() {
        let tag = change.tag();
        if tag != ChangeTag::Equal && !open {
            out.push((lines.len()..lines.len(), Vec::new()));
        }
        open = tag != ChangeTag::Equal;
        if tag != ChangeTag::Insert {
            lines.push(change.value().to_owned());
        }
        match (tag, out.last_mut()) {
            (ChangeTag::Delete, Some(last)) => last.0.end = lines.len(),
            (ChangeTag::Insert, Some(last)) => last.1.push(change.value().to_owned()),
            _ => {}
        }
    }
    (lines, out)
}

/// Bring two changes of the same text together. `None` if they are about the same lines.
fn merge(base: &str, mine: &str, theirs: &str) -> Option<String> {
    let (lines, mut all) = hunks(base, mine);
    for one in hunks(base, theirs).1 {
        if all.contains(&one) {
            continue;
        }
        // Lines that touch each other may well belong together, so that is left to the user as well.
        if all.iter().any(|other| one.0.start <= other.0.end && other.0.start <= one.0.end) {
            return None;
        }
        all.push(one);
    }
    all.sort_by_key(|h| h.0.start);
    let mut out = String::new();
    let mut at = 0;
    for (place, new) in all {
        out.extend(lines[at..place.start].iter().cloned().chain(new));
        at = place.end;
    }
    out.extend(lines[at..].iter().cloned());
    Some(out)
}

/// The files in an answer, and why the agent changed them. The same file may come twice, then the last one counts.
fn files_of(reply: &Reply) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    let mut add = |name: &str, text: String, why: &str| {
        let name = name.replace('\\', "/").trim_start_matches("./").to_owned();
        out.retain(|o| o.0 != name);
        out.push((name, text, why.to_owned()));
    };
    let said = reply.said.iter().map(|p| (p, ""));
    for (piece, why) in reply.work.iter().flat_map(|w| w.pieces.iter().map(|p| (p, w.about.as_str()))).chain(said) {
        match piece {
            Piece::Text { name: Some(name), text } => add(name, text.clone(), why),
            Piece::Text { name: None, text } => a2a::files_in(text).1.into_iter().for_each(|(name, text)| add(&name, text, why)),
            _ => {}
        }
    }
    out
}

/// What it says besides the files. What cannot be shown gets a line of its own.
fn talk_of(reply: &Reply) -> (String, Vec<String>) {
    let (mut said, mut steps): (Vec<String>, _) = (Vec::new(), Vec::new());
    for piece in reply.said.iter().chain(reply.work.iter().flat_map(|w| &w.pieces)) {
        match piece {
            Piece::Text { name: None, text } => {
                let rest = a2a::files_in(text).0;
                // Many agents say the same in their answer and in what they made.
                if !rest.is_empty() && !said.contains(&rest) {
                    said.push(rest);
                }
            }
            Piece::Text { .. } => {}
            Piece::Bytes { name } => steps.push(format!("It sent {}, which is not a text. Chevron leaves that out.", name.as_deref().unwrap_or("a file"))),
            Piece::Link(url) => steps.push(format!("It points to a file at {url}. Chevron does not fetch it.")),
            Piece::Data(data) => said.push(format!("```json\n{data}\n```")),
        }
    }
    (said.join("\n\n"), steps)
}

/// The first words, for a line on the board or in the history.
fn short(text: &str) -> String {
    let first = text.split("\n\n").find(|p| !p.trim().is_empty() && !p.trim_start().starts_with("```")).unwrap_or_default().trim().replace('\n', " ");
    match first.char_indices().nth(300) {
        Some((at, _)) => format!("{}…", &first[..at]),
        None => first,
    }
}

/// Turn the files that came back into proposals. `open` has the texts of files that are open in the window.
fn unpack(flow: &Flow, kept: &Kept, reply: &Reply, open: &[(String, String)]) -> (Vec<Letter>, Vec<(String, String)>) {
    let (mut letters, mut trouble) = (Vec::new(), Vec::new());
    let otherwise = short(&talk_of(reply).0);
    for (name, text, why) in files_of(reply) {
        match proposal(flow, kept, &name, &text, open) {
            Ok(None) => {}
            Ok(Some((name, text))) => letters.push(Letter {
                id: Mailbox::new_id(),
                agent: kept.contact.name.clone(),
                by: Some(kept.token.clone()),
                root: kept.root.clone(),
                why: if why.is_empty() { otherwise.clone() } else { why },
                task: Some(kept.card.clone()),
                what: What::File { name, text },
                answer: Answer::Waiting,
                checks: None,
            }),
            Err(why) => trouble.push((why, a2a::shown(&name, &text))),
        }
    }
    (letters, trouble)
}

/// The new text of one file, as it would be now. `None` if there is nothing to change.
fn proposal(flow: &Flow, kept: &Kept, name: &str, text: &str, open: &[(String, String)]) -> Result<Option<(String, String)>, String> {
    let name = mcp::file_in(&kept.root, name)?;
    mcp::may_propose(flow, &kept.contact.place(), &kept.root, &name)?;
    let full = Machine::Local.join(&kept.root, &name);
    let now = open.iter().find(|o| same_path(&o.0, &full)).map(|o| o.1.clone()).or_else(|| dataflow::written(Path::new(&full)));
    let before = kept.files.iter().find(|f| f.0 == name).map(|f| &f.1);
    let Some(now) = now else {
        return match before {
            _ if Path::new(&full).exists() => Err(format!("{name} is not a text.")),
            Some(_) => Err(format!("{name} is not there any more, so this does not fit.")),
            None => Ok(Some((name, text.to_owned()))),
        };
    };
    let Some(before) = before else {
        return Err(format!("There is a {name} already, which it was not given. So it could not know what it would replace."));
    };
    if text == before {
        return Ok(None);
    }
    let seen = flow.veil(&now).seen().to_owned();
    let new = if seen == *before { Some(text.to_owned()) } else { merge(before, &seen, text) };
    let new = new.ok_or(format!("{name} has changed since it was sent, in the same lines. So this does not fit any more."))?;
    Ok((new != seen).then_some((name, new)))
}

// ---- Keeping them

impl Errand {
    fn new(kept: Kept) -> Self {
        Self { kept, lock: None, asking: false, due: None, pauses: 0, round: 0, stopped: Vec::new(), calling_back: false, silent: false, speaking: false, unsure: false, step: String::new() }
    }
}

impl Errands {
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.all.iter().any(|e| e.asking)
    }

    fn find(&mut self, token: &str) -> Option<&mut Errand> {
        self.all.iter_mut().find(|e| e.kept.token == token)
    }

    fn next_ticket(&mut self) -> u64 {
        self.ticket += 1;
        self.ticket
    }

    /// Write one down, once the agent has given it a number.
    fn keep(&mut self, token: &str) {
        let Some(folder) = self.folder.clone() else { return };
        let Some(errand) = self.find(token).filter(|e| e.kept.task.is_some()) else { return };
        let write = || -> Option<File> {
            fs::create_dir_all(&folder).ok()?;
            let lock = File::create(folder.join(format!("{token}.lock"))).ok()?;
            lock.try_lock().ok().map(|()| lock)
        };
        if errand.lock.is_none() {
            errand.lock = write();
        }
        // Nobody ever sees half of one.
        let draft = folder.join(format!("{token}.draft"));
        if serde_json::to_vec(&errand.kept).is_ok_and(|text| fs::write(&draft, text).is_ok()) {
            _ = fs::rename(&draft, folder.join(format!("{token}.json")));
        }
    }

    /// It is over, and nobody has to go on with it.
    fn let_go(&mut self, token: &str) {
        let folder = self.folder.clone();
        let Some(errand) = self.find(token) else { return };
        (errand.due, errand.lock) = (None, None);
        if let Some(folder) = folder {
            _ = fs::remove_file(folder.join(format!("{token}.json")));
            _ = fs::remove_file(folder.join(format!("{token}.lock")));
        }
    }
}

/// How often to try a lock, a hundredth of a second apart.
const PATIENCE: usize = 30;

/// Take over what no other window looks after.
fn left(folder: &Path) -> Vec<(Vec<u8>, File)> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json"));
    files.filter_map(|path| {
        let lock = File::create(path.with_extension("lock")).ok()?;
        // A window that has just closed can hold it for a moment longer, and nobody looks a second time.
        let free = (0..PATIENCE).any(|_| lock.try_lock().is_ok() || { std::thread::sleep(Duration::from_millis(10)); false });
        free.then(|| fs::read(&path).ok()).flatten().map(|text| (text, lock))
    }).collect()
}

fn same(one: &Contact, other: &Contact) -> bool {
    one.url == other.url && one.tenant == other.tenant
}

impl App {
    // ---- Who there is

    pub fn meet_agent(&mut self) {
        let ticket = self.errands.next_ticket();
        self.dialog = Some(Dialog::Meeting(Box::new(Meeting { ticket, ..Default::default() })));
    }

    /// Look at one that is in the list, for example to give it another key.
    pub fn look_at_contact(&mut self, contact: &Contact) {
        let ticket = self.errands.next_ticket();
        self.dialog = Some(Dialog::Meeting(Box::new(Meeting { ticket, address: contact.card.clone(), found: Some(contact.clone()), known: true, ..Default::default() })));
    }

    pub fn find_agent(&mut self, ctx: &Context, meeting: &mut Meeting) {
        (meeting.busy, meeting.trouble) = (true, None);
        let (ticket, address) = (meeting.ticket, meeting.address.clone());
        self.job(ctx, move || Event::Errand(Happened::Found { ticket, result: a2a::find(&address) }));
    }

    /// Nobody can be mistaken for somebody else.
    fn name_for(&self, contact: &Contact) -> String {
        let taken = |name: &str| {
            let programs = Client::ALL.iter().map(|c| c.name()).chain(Agent::ALL.iter().map(|a| a.name()));
            let others = self.settings.elsewhere.iter().filter(|c| !same(c, contact)).map(|c| c.name.as_str());
            programs.chain(others).any(|other| other.eq_ignore_ascii_case(name)) || self.settings.mine().iter().any(|m| m == name) || self.near.people.iter().any(|p| p.name == name)
        };
        if taken(&contact.name) { format!("{} ({})", contact.name, contact.host()) } else { contact.name.clone() }
    }

    /// The user wants to work with this agent, and first the key is tried out.
    pub fn try_contact(&mut self, ctx: &Context, meeting: &mut Meeting) {
        let Some(contact) = meeting.found.clone() else { return };
        let key = meeting.key.trim().to_owned();
        (meeting.busy, meeting.trouble) = (true, None);
        let ticket = meeting.ticket;
        self.job(ctx, move || Event::Errand(Happened::Tried { ticket, result: a2a::try_key(&contact, &key), key }));
    }

    pub fn keep_contact(&mut self, ctx: &Context, mut contact: Contact, key: Option<String>) {
        let new = key.is_some();
        if let Some(Err(why)) = key.map(|key| web::keep_key(a2a::SERVICE, &contact.url, &key)) {
            return self.fail(ctx, why);
        }
        if new {
            self.record(Note::new(Sort::Settings, "Kept a new key for an agent on another computer").about(&contact.url));
        }
        contact.name = self.name_for(&contact);
        let name = contact.name.clone();
        let list = &mut self.settings.elsewhere;
        match list.iter_mut().find(|c| same(c, &contact)) {
            Some(old) => *old = contact.clone(),
            None => list.push(contact.clone()),
        }
        self.save_settings(ctx);
        self.dialog = None;
        // Those that waited for a key go on.
        for errand in self.errands.all.iter_mut().filter(|e| same(&e.kept.contact, &contact) && e.kept.task.is_some() && e.silent) {
            errand.due = Some(Instant::now());
            if let Some(task) = self.agents.tasks.iter_mut().find(|t| t.token == errand.kept.token) {
                task.working = !task.asks;
            }
        }
        self.tell(ctx, format!("{name} is ready. Open a task on the board to give it something to do"));
    }

    pub fn forget_contact(&mut self, ctx: &Context, contact: &Contact) {
        self.settings.elsewhere.retain(|c| !same(c, contact));
        if !self.settings.elsewhere.iter().any(|c| c.url == contact.url) {
            web::forget_key(a2a::SERVICE, &contact.url);
        }
        self.save_settings(ctx);
    }

    // ---- Giving a task

    /// Show what an agent would get for a task on the board.
    pub fn offer_errand(&mut self, ctx: &Context, key: &str, contact: Contact) {
        let Some(item) = self.planning.board.get(key).cloned() else { return };
        let (text, root, flow) = (self.planning.board.brief(&item), self.planning.root.clone(), self.flow.clone());
        let ticket = self.errands.next_ticket();
        self.dialog = Some(Dialog::Packing(Box::new(Packing { ticket, key: key.to_owned(), title: item.title, contact: Some(contact), ..Default::default() })));
        self.job(ctx, move || {
            let all: Vec<String> = Machine::Local.walk(&root).unwrap_or_default().into_iter().map(|f| f.replace('\\', "/")).collect();
            // Those that the task speaks of are chosen already, for the user to see.
            // Both texts about the project go along, because they have to be right again afterwards.
            let texts = all.iter().filter(|f| [crate::guide::README, crate::guide::GUIDE].contains(&f.as_str()));
            let mut chosen = named_in(&text, &all);
            chosen.extend(texts);
            let mut seen = HashSet::new();
            let named = chosen.into_iter().filter(|f| seen.insert(*f)).filter(|f| flow.answer(Kind::Agent, f) == dataflow::Answer::Yes).take(20).cloned().collect();
            Event::Errand(Happened::Listed { ticket, all, named })
        });
    }

    /// Whether an agent may get this file at all.
    pub fn may_go(&self, name: &str) -> bool {
        self.flow.answer(Kind::Agent, name) == dataflow::Answer::Yes
    }

    /// What to offer in the sheet: what fits the search, or else the files that the user has open.
    pub fn files_to_offer(&self, packing: &Packing) -> Vec<String> {
        let search = packing.search.trim().to_lowercase();
        let fits: Vec<&String> = if search.is_empty() {
            let open = self.docs.iter().filter(|d| d.machine.is_local()).filter_map(|d| Machine::Local.relative(&self.planning.root, d.path.as_ref()?)).map(|n| n.replace('\\', "/"));
            let open: Vec<String> = open.collect();
            packing.all.iter().filter(|f| open.contains(f)).collect()
        } else {
            packing.all.iter().filter(|f| f.to_lowercase().contains(&search)).collect()
        };
        fits.into_iter().filter(|f| !packing.files.contains(f)).take(6).cloned().collect()
    }

    fn packer(&self, packing: &Packing) -> Result<impl FnOnce() -> Result<Parcel, String> + Send + 'static, String> {
        let root = self.planning.root.clone();
        if !self.may_agents_use(&root) {
            return Err(format!("You do not let agents use {}. You can change that in Memory Alpha.", name_of(&root)));
        }
        let contact = packing.contact.clone().ok_or("Choose an agent first.")?;
        let (flow, key, files, words, history) = (self.flow.clone(), packing.key.clone(), packing.files.clone(), packing.words.clone(), self.past.history.clone());
        Ok(move || pack(&flow, &contact, &root, &key, &files, &words, history.as_ref()))
    }

    /// Show everything that would go, word by word.
    pub fn preview_errand(&mut self, ctx: &Context, packing: &mut Packing) {
        packing.preview = None;
        packing.trouble = None;
        let ticket = packing.ticket;
        match self.packer(packing) {
            Ok(work) => self.job(ctx, move || Event::Errand(Happened::Seen { ticket, result: work().map(|p| p.look()) })),
            Err(why) => packing.trouble = Some(why),
        }
    }

    pub fn send_errand(&mut self, ctx: &Context, packing: &mut Packing) {
        (packing.busy, packing.trouble) = (true, None);
        let (ticket, root, key, mine) = (packing.ticket, self.planning.root.clone(), packing.key.clone(), self.settings.mine());
        let name = packing.contact.as_ref().map(|c| c.name.clone()).unwrap_or_default();
        match self.packer(packing) {
            // Only when everything may go does the task count as taken.
            Ok(work) => self.job(ctx, move || {
                let result = work().and_then(|parcel| board::take(&root, &key, &name, &mine).map(|_| parcel));
                Event::Errand(Happened::Packed { ticket, result })
            }),
            Err(why) => (packing.busy, packing.trouble) = (false, Some(why)),
        }
    }

    fn begin_errand(&mut self, ctx: &Context, packing: Packing, parcel: Parcel) {
        let Some(contact) = packing.contact else { return };
        let root = self.planning.root.clone();
        let title = format!("{} {}", packing.key, packing.title);
        let id = self.agents.begin(Who::Elsewhere(contact.clone()), Folder::from(&root), title.clone());
        let Some(task) = self.agents.task(id) else { return };
        task.card = Some(packing.key.clone());
        let words = self.flow.clean(packing.words.trim()).text;
        let said = if words.is_empty() { title.clone() } else { format!("{title}\n\n{words}") };
        task.entries.push(Entry::You(said.clone()));
        task.entries.extend(went(&parcel, true).into_iter().map(Entry::Step));
        let note = Note::new(Sort::Agents, "Gave a task to an agent on another computer").about(&title).of(&root).with("agent", contact.name.as_str()).with("address", contact.url.as_str()).text("message", &said).list("files", parcel.seen().into_iter().map(|f| f.0));
        let kept = Kept { token: task.token.clone(), contact, root, card: packing.key, title, task: None, context: None, files: Vec::new(), said: vec![(true, said)] };
        let token = kept.token.clone();
        self.record(note);
        self.errands.all.push(Errand::new(kept));
        self.agents.current = Some(id);
        self.settings.show_agents = true;
        self.look_at_board(ctx);
        self.deliver(ctx, &token, parcel);
    }

    fn deliver(&mut self, ctx: &Context, token: &str, parcel: Parcel) {
        let Some(errand) = self.errands.find(token) else { return };
        for (name, text) in parcel.seen() {
            errand.kept.files.retain(|f| f.0 != name);
            errand.kept.files.push((name, text));
        }
        errand.round += 1;
        (errand.asking, errand.due, errand.pauses) = (true, None, 0);
        (errand.speaking, errand.silent, errand.unsure) = (true, false, false);
        let (contact, round, token) = (errand.kept.contact.clone(), errand.round, token.to_owned());
        let (task, context) = (errand.kept.task.clone(), errand.kept.context.clone());
        self.goes_on(&token);
        self.quietly(ctx, move || {
            let result = match parcel.deliver(&contact) {
                Ok(words) => a2a::ask(&contact, contact.key().as_deref(), &Ask::Say(&Words { task, context, ..words })),
                Err(refused) => Err(Fault::Other(refused.why)),
            };
            Event::Errand(Happened::Answered { token, round, result })
        });
    }

    /// The user wrote something to an agent elsewhere.
    pub fn reply_elsewhere(&mut self, ctx: &Context, id: u64) {
        let text = self.agents.draft.trim().to_owned();
        let Some(task) = self.agents.tasks.iter().find(|t| t.id == id).filter(|t| !t.working && !text.is_empty()) else { return };
        let (token, asks, root) = (task.token.clone(), task.asks, task.root.clone());
        let made: Vec<String> = task.changes.iter().filter(|c| !c.goes_elsewhere(&task.root)).map(|c| c.name.clone()).collect();
        if !self.may_agents_use(&root) {
            return self.tell(ctx, format!("You do not let agents use {}. You can change that in Memory Alpha", name_of(&root)));
        }
        let clean = self.flow.clean(&text).text;
        let Some(errand) = self.errands.find(&token) else { return self.tell(ctx, "This is over. Give it the task again from the board") };
        self.agents.draft.clear();
        errand.kept.said.push((true, clean.clone()));
        // An answer to its question goes to the same task. Afterwards, the conversation goes on with a new one, and the
        // files may be different by then.
        let mut files: Vec<String> = Vec::new();
        if !asks {
            errand.kept.task = None;
            files = errand.kept.files.iter().map(|f| f.0.clone()).chain(made).collect();
            files.sort();
            files.dedup();
            files.retain(|f| Path::new(&root).join(f).exists());
        }
        let (contact, round, flow) = (errand.kept.contact.clone(), errand.round, self.flow.clone());
        let (card, name, mine) = (errand.kept.card.clone(), errand.kept.contact.name.clone(), self.settings.mine());
        if let Some(task) = self.agents.task(id) {
            task.entries.push(Entry::You(clean));
            task.working = true;
        }
        self.job(ctx, move || {
            let whole = if files.is_empty() { text.clone() } else { format!("{text}\n\nThese files of the project follow, as they are now: {}.\n", files.join(", ")) };
            let result = clear(&flow, &contact, &root, "Your message".into(), whole, &files);
            if result.is_ok() && !asks {
                // Somebody may have called it done by now. That is no reason not to talk about it.
                _ = board::take(&root, &card, &name, &mine);
            }
            Event::Errand(Happened::Refreshed { token, round, text, result })
        });
    }

    /// Call an agent off. The next look at the errands does it.
    pub fn call_back(&mut self, token: &str) {
        if let Some(errand) = self.errands.find(token) {
            errand.calling_back = true;
        }
    }

    // ---- Following them

    pub fn resume_errands(&mut self, ctx: &Context) {
        if let Some(folder) = self.errands.folder.clone() {
            self.quietly(ctx, move || Event::Errand(Happened::Left(left(&folder))));
        }
    }

    /// Ask those that are due, and call off what the user does not want any more.
    pub fn follow_errands(&mut self, ctx: &Context) {
        let now = Instant::now();
        let mut jobs = Vec::new();
        let mut next: Option<Duration> = None;
        for errand in &mut self.errands.all {
            let (contact, token) = (errand.kept.contact.clone(), errand.kept.token.clone());
            if std::mem::take(&mut errand.calling_back) {
                let task = errand.kept.task.take();
                if errand.asking {
                    errand.stopped.push((errand.round, task.clone()));
                }
                errand.round += 1;
                (errand.asking, errand.due) = (false, None);
                jobs.push((contact, token, task, None));
            } else if let (false, Some(due), Some(task)) = (errand.asking, errand.due, &errand.kept.task) {
                match due.checked_duration_since(now).filter(|d| !d.is_zero()) {
                    Some(wait) => next = Some(next.map_or(wait, |n| n.min(wait))),
                    None => {
                        (errand.asking, errand.due) = (true, None);
                        jobs.push((contact, token, Some(task.clone()), Some(errand.round)));
                    }
                }
            }
        }
        for (contact, token, task, round) in jobs {
            match (task, round) {
                (Some(task), Some(round)) => self.quietly(ctx, move || {
                    let result = a2a::ask(&contact, contact.key().as_deref(), &Ask::Look(&task));
                    Event::Errand(Happened::Answered { token, round, result })
                }),
                (Some(task), None) => {
                    self.give_back(ctx, &token, "Stopped by the user");
                    self.errands.let_go(&token);
                    self.quietly(ctx, move || {
                        let result = a2a::ask(&contact, contact.key().as_deref(), &Ask::Stop(&task));
                        Event::Errand(Happened::CalledBack { token, result })
                    });
                }
                // It has no number yet. Once its answer is there, it is called off (see `errand_answered`).
                (None, _) => {
                    self.give_back(ctx, &token, "Stopped by the user");
                    self.errands.let_go(&token);
                }
            }
        }
        if let Some(wait) = next {
            ctx.request_repaint_after(wait);
        }
    }

    /// The agent does not work on it any more, so somebody else can.
    fn give_back(&mut self, ctx: &Context, token: &str, why: &str) {
        self.report_errand(ctx, token, why, State::ToDo);
    }

    fn report_errand(&mut self, ctx: &Context, token: &str, text: &str, state: State) {
        let Some(errand) = self.errands.find(token) else { return };
        let (root, card, name, text) = (errand.kept.root.clone(), errand.kept.card.clone(), errand.kept.contact.name.clone(), self.flow.clean(text).text);
        self.job(ctx, move || {
            // If the task belongs to somebody else by now, or is gone, there is nothing to say.
            let whose = Board::load(&root, &Board::default()).get(&card).is_some_and(|i| i.who.as_ref() == Some(&name) && matches!(i.state, State::Doing | State::Review));
            Event::Errand(Happened::Reported(if whose { board::report(&root, &card, &name, &text, &[], Some(state)).map(drop) } else { Ok(()) }))
        });
    }

    fn add_entries(&mut self, token: &str, entries: impl IntoIterator<Item = Entry>) {
        let new: Vec<Entry> = entries.into_iter().collect();
        if let Some(errand) = self.errands.find(token) {
            errand.kept.said.extend(new.iter().filter_map(|e| if let Entry::Agent(text) = e { Some((false, text.clone())) } else { None }));
        }
        if let Some(task) = self.agents.tasks.iter_mut().find(|t| t.token == token) {
            task.entries.extend(new);
        }
    }

    fn goes_on(&mut self, token: &str) {
        if let Some(task) = self.agents.tasks.iter_mut().find(|t| t.token == token) {
            (task.working, task.asks) = (true, false);
        }
    }

    fn rest(&mut self, token: &str, asks: bool) {
        if let Some(task) = self.agents.tasks.iter_mut().find(|t| t.token == token) {
            (task.working, task.asks) = (false, asks);
        }
    }

    pub fn errand_happened(&mut self, ctx: &Context, what: Happened) {
        match what {
            Happened::Found { ticket, result } => {
                let Some(Dialog::Meeting(meeting)) = &mut self.dialog else { return };
                if meeting.ticket == ticket {
                    meeting.busy = false;
                    match result {
                        Ok(contact) => meeting.found = Some(contact),
                        Err(why) => meeting.trouble = Some(why),
                    }
                }
            }
            Happened::Tried { ticket, key, result } => {
                // If the sheet was closed in the meantime, nothing is kept.
                let Some(Dialog::Meeting(meeting)) = &mut self.dialog else { return };
                if meeting.ticket != ticket {
                    return;
                }
                meeting.busy = false;
                match (result, meeting.found.clone()) {
                    (Ok(()), Some(contact)) => self.keep_contact(ctx, contact, Some(key)),
                    (Err(why), _) => meeting.trouble = Some(why),
                    _ => {}
                }
            }
            Happened::Listed { ticket, all, named } => {
                let Some(Dialog::Packing(packing)) = &mut self.dialog else { return };
                if packing.ticket == ticket {
                    (packing.all, packing.files) = (all, named);
                }
            }
            Happened::Seen { ticket, result } => {
                let Some(Dialog::Packing(packing)) = &mut self.dialog else { return };
                if packing.ticket == ticket {
                    match result {
                        Ok(text) => packing.preview = Some(text),
                        Err(why) => packing.trouble = Some(why),
                    }
                }
            }
            Happened::Packed { ticket, result } => {
                let mine = matches!(&self.dialog, Some(Dialog::Packing(p)) if p.ticket == ticket);
                match (self.dialog.take(), result) {
                    (Some(Dialog::Packing(packing)), Ok(parcel)) if mine => self.begin_errand(ctx, *packing, parcel),
                    (Some(Dialog::Packing(mut packing)), Err(why)) if mine => {
                        (packing.busy, packing.trouble) = (false, Some(why));
                        self.dialog = Some(Dialog::Packing(packing));
                    }
                    (other, _) => self.dialog = other,
                }
            }
            Happened::Refreshed { token, round, text, result } => {
                if self.errands.find(&token).is_none_or(|e| e.round != round) {
                    return;
                }
                match result {
                    Ok(parcel) => {
                        self.add_entries(&token, went(&parcel, false).into_iter().map(Entry::Step));
                        self.look_at_board(ctx);
                        self.deliver(ctx, &token, parcel);
                    }
                    Err(why) => {
                        // It was not sent, so it is there to be sent again.
                        self.agents.draft = text;
                        let asks = self.errands.find(&token).is_some_and(|e| e.kept.task.is_some());
                        self.rest(&token, asks);
                        self.add_entries(&token, [Entry::Problem(why)]);
                    }
                }
            }
            Happened::Answered { token, round, result } => self.errand_answered(ctx, &token, round, result),
            Happened::Unpacked { token, letters, trouble } => self.unpacked(ctx, &token, letters, trouble),
            Happened::CalledBack { token, result } => {
                let Some(name) = self.errands.find(&token).map(|e| e.kept.contact.name.clone()) else { return };
                if let Err(fault @ (Fault::Key | Fault::Later(_))) = result {
                    self.add_entries(&token, [Entry::Problem(format!("It may go on with this over there, but nothing of it arrives here any more. {}", fault.text(&name)))]);
                }
            }
            Happened::Reported(result) => {
                if let Err(why) = result {
                    self.fail(ctx, why);
                }
                self.look_at_board(ctx);
            }
            Happened::Left(found) => found.into_iter().for_each(|(text, lock)| self.go_on(ctx, &text, lock)),
        }
        ctx.request_repaint();
    }

    /// Go on with something that another window began.
    fn go_on(&mut self, ctx: &Context, text: &[u8], lock: File) {
        let Ok(kept) = serde_json::from_slice::<Kept>(text) else { return };
        if self.errands.find(&kept.token).is_some() {
            return;
        }
        let id = self.agents.begin(Who::Elsewhere(kept.contact.clone()), Folder::from(&kept.root), kept.title.clone());
        let Some(task) = self.agents.task(id) else { return };
        task.token = kept.token.clone();
        task.card = Some(kept.card.clone());
        task.entries = kept.said.iter().map(|(mine, text)| if *mine { Entry::You(text.clone()) } else { Entry::Agent(text.clone()) }).collect();
        task.entries.push(Entry::Step("From the last time that Chevron was open".into()));
        task.working = true;
        // A question that it asked before is not asked again.
        let step = kept.said.last().filter(|s| !s.0).map(|s| s.1.clone()).unwrap_or_default();
        self.errands.all.push(Errand { lock: Some(lock), due: Some(Instant::now()), step, ..Errand::new(kept) });
        ctx.request_repaint();
    }

    fn errand_answered(&mut self, ctx: &Context, token: &str, round: usize, result: Result<Reply, Fault>) {
        let Some(errand) = self.errands.find(token) else { return };
        let contact = errand.kept.contact.clone();
        if errand.round != round {
            // An answer from before says nothing new. But if the user stopped a task before it had a number, it has one now.
            let Some(at) = errand.stopped.iter().position(|s| s.0 == round) else { return };
            let known = errand.stopped.remove(at).1;
            if let Ok(Reply { task: Some(task), state: a2a::State::Working | a2a::State::Asks | a2a::State::Waits, .. }) = result
                && known.as_ref() != Some(&task)
            {
                let token = token.to_owned();
                self.quietly(ctx, move || Event::Errand(Happened::CalledBack { token, result: a2a::ask(&contact, contact.key().as_deref(), &Ask::Stop(&task)) }));
            }
            return;
        }
        errand.asking = false;
        let name = contact.name.clone();
        let reply = match result {
            Ok(reply) => reply,
            Err(fault) => return self.no_answer(ctx, token, &fault, &name),
        };
        (errand.silent, errand.speaking) = (false, false);
        errand.kept.task = reply.task.clone();
        errand.kept.context = reply.context.clone().or(errand.kept.context.take());
        let (said, steps) = talk_of(&reply);
        match reply.state {
            a2a::State::Working => {
                errand.due = Some(after(errand.pauses));
                errand.pauses += 1;
                errand.unsure = false;
                let step = short(&said);
                let new = !step.is_empty() && step != errand.step;
                errand.step = step.clone();
                self.goes_on(token);
                self.errands.keep(token);
                if new {
                    self.add_entries(token, [Entry::Step(step)]);
                }
            }
            a2a::State::Asks | a2a::State::Waits => {
                let waits = reply.state == a2a::State::Waits;
                let new = said != errand.step;
                errand.step = said.clone();
                // Once somebody has allowed it, it goes on by itself.
                errand.due = waits.then(|| after(PAUSES.len()));
                let lost = std::mem::take(&mut errand.unsure);
                self.rest(token, true);
                if lost && !new {
                    self.add_entries(token, [Entry::Problem("Your answer has not arrived there. Please send it again.".into())]);
                }
                if new {
                    let said = if said.is_empty() { "It needs to know more, but does not say what.".to_owned() } else { said };
                    self.add_entries(token, [Entry::Agent(said)]);
                    if waits {
                        self.add_entries(token, [Entry::Step("It needs a permission first. Give it where the agent says, and never write a password or a key here.".into())]);
                    }
                    self.tell(ctx, format!("{name} has a question"));
                    self.call_the_user(ctx);
                }
                self.errands.keep(token);
            }
            a2a::State::Done => {
                let kept = errand.kept.clone();
                self.add_entries(token, Some(said).filter(|s| !s.is_empty()).map(Entry::Agent).into_iter().chain(steps.into_iter().map(Entry::Step)));
                let open = self.all_docs().filter(|d| d.machine.is_local()).filter_map(|d| Some((d.path.clone()?, d.text.clone()))).collect::<Vec<_>>();
                let flow = self.flow.clone();
                self.job(ctx, move || {
                    let (letters, trouble) = unpack(&flow, &kept, &reply, &open);
                    Event::Errand(Happened::Unpacked { token: kept.token, letters, trouble })
                });
            }
            a2a::State::Failed | a2a::State::Refused | a2a::State::Stopped => {
                let what = match reply.state {
                    a2a::State::Failed => format!("{name} could not finish this."),
                    a2a::State::Refused => format!("{name} did not take this on."),
                    _ => format!("Somebody stopped this at {}.", contact.host()),
                };
                let reason = short(&said);
                self.add_entries(token, Some(said).filter(|s| !s.is_empty()).map(Entry::Agent).into_iter().chain([Entry::Problem(what.clone())]));
                self.finish_errand(token);
                self.give_back(ctx, token, if reason.is_empty() { &what } else { &reason });
                self.tell(ctx, what);
                self.call_the_user(ctx);
            }
        }
    }

    fn no_answer(&mut self, ctx: &Context, token: &str, fault: &Fault, name: &str) {
        let Some(errand) = self.errands.find(token) else { return };
        let known = errand.kept.task.is_some();
        let first = !std::mem::replace(&mut errand.silent, true);
        errand.unsure |= std::mem::take(&mut errand.speaking);
        let asked = self.agents.tasks.iter().any(|t| t.token == token && t.asks);
        match fault {
            // It has the task, and Chevron only has to find out how it went.
            Fault::Later(_) if known => {
                errand.due = Some(after(PAUSES.len()));
                if first {
                    self.add_entries(token, [Entry::Step(format!("{} Chevron keeps trying.", fault.text(name)))]);
                }
            }
            Fault::Key if known => {
                errand.due = None;
                self.rest(token, asked);
                self.add_entries(token, [Entry::Problem(format!("{} Give it a new one under Integrations, and Chevron asks again how this went.", fault.text(name)))]);
            }
            _ => {
                let text = match fault {
                    Fault::Later(why) => format!("{name} did not answer: {why}. It may have got the task all the same."),
                    Fault::Key => format!("{} You can give it another one under Integrations.", fault.text(name)),
                    _ => fault.text(name),
                };
                self.add_entries(token, [Entry::Problem(text.clone())]);
                self.finish_errand(token);
                self.give_back(ctx, token, &text);
            }
        }
    }

    /// Nothing more comes from the agent. The user can still write to it.
    fn finish_errand(&mut self, token: &str) {
        self.rest(token, false);
        self.errands.let_go(token);
        if let Some(errand) = self.errands.find(token) {
            (errand.kept.task, errand.step) = (None, String::new());
        }
    }

    fn unpacked(&mut self, ctx: &Context, token: &str, letters: Vec<Letter>, trouble: Vec<(String, String)>) {
        let Some(name) = self.errands.find(token).map(|e| e.kept.contact.name.clone()) else { return };
        let files: Vec<&str> = letters.iter().map(|l| l.what.name()).collect();
        let said = self.agents.tasks.iter().find(|t| t.token == token).and_then(|t| t.entries.iter().rev().find_map(|e| if let Entry::Agent(text) = e { Some(short(text)) } else { None })).unwrap_or_default();
        let made = if files.is_empty() { String::new() } else { format!("Proposed {}: {}", if files.len() == 1 { "a change".into() } else { plural(files.len(), "change") }, together(&files)) };
        let report = [said, made].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n");
        self.add_entries(token, trouble.into_iter().flat_map(|(why, text)| [Entry::Problem(why), Entry::Agent(text)]));
        self.finish_errand(token);
        self.report_errand(ctx, token, if report.is_empty() { "Finished" } else { &report }, State::Review);
        if files.is_empty() {
            self.tell(ctx, format!("{name} has answered"));
            self.call_the_user(ctx);
        }
        // They wait in the mailbox as well, in case that the window is closed before the user has decided.
        if let Some(mailbox) = &self.outside.mailbox {
            for letter in &letters {
                _ = mailbox.post(letter);
            }
        }
        self.receive(ctx, letters);
    }
}

/// What goes to the agent, in a line for the conversation.
fn went(parcel: &Parcel, first: bool) -> Vec<String> {
    let names: Vec<&str> = parcel.files.iter().map(|f| f.0.as_str()).collect();
    let mut out = match (first, names.as_slice()) {
        (true, []) => vec!["Gets the task and its specification, and no files".to_owned()],
        (true, names) => vec![format!("Gets the task and its specification, with {}", together(names))],
        (false, []) => vec![],
        (false, names) => vec![format!("Gets {} again, as {} now", together(names), if names.len() == 1 { "it is" } else { "they are" })],
    };
    let left_out = parcel.left_out();
    if !left_out.is_empty() {
        out.push(format!("Left out before sending: {}", together(&left_out)));
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::a2a::Work;
    use crate::machine::tests::TempDir;

    const LOAD: &str = "library(readr)\npassword <- 'hunter2'\nx <- read_csv('data/x.csv')\nplot(x)\n";

    fn project() -> (TempDir, String) {
        let dir = TempDir::new();
        for folder in ["Flu/R", "Flu/board", "Flu/data", "Flu/.git"] {
            fs::create_dir_all(dir.0.join(folder)).unwrap();
        }
        let write = |name: &str, text: &str| fs::write(dir.0.join("Flu").join(name), text).unwrap();
        write("R/load.R", LOAD);
        write("data/x.csv", "name,ssn\nAna,123-45-6789\n");
        write(".Renviron", "KEY=1\n");
        let root = dir.0.join("Flu").to_string_lossy().into_owned();
        let ideas = [("kind: epic", "Report"), ("kind: task\npart of: FW-1", "Read the data faster")];
        for (i, (head, title)) in ideas.iter().enumerate() {
            write(&format!("board/FW-{}.md", i + 1), &format!("---\n{head}\n---\n\n# {title}\n\nR/load.R takes a minute.\n"));
        }
        write("board/FW-1-spec.md", "# Report\n\n## What is it for?\n\nThe state sees the flu a week earlier.\n");
        (dir, root)
    }

    fn contact() -> Contact {
        a2a::read_card(&a2a::tests::card("https://agents.example.org"), "https://agents.example.org/x.json").unwrap()
    }

    fn packed(root: &str, files: &[&str], words: &str) -> Result<Parcel, String> {
        let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        pack(&Flow::default(), &contact(), root, "FW-2", &files, words, None)
    }

    /// An answer that arrives after the user did something else calls nothing off that is still wanted, and nothing twice.
    #[test]
    fn a_late_answer_calls_off_only_what_is_still_going_on() {
        let (_dir, root) = project();
        let (url, asked) = crate::web::tests::pretend(|_| (500, String::new()));
        let mut contact = contact();
        (contact.url, contact.need) = (url, a2a::Need::Nothing);
        let ctx = Context::default();
        let mut app = App::new(Default::default());
        let kept = |task: Option<&str>| Kept { token: "x".into(), contact: contact.clone(), root: root.clone(), card: "FW-2".into(), title: "x".into(), task: task.map(str::to_owned), context: None, files: vec![], said: vec![] };
        let late = |round: usize, task: &str| Happened::Answered {
            token: "x".into(),
            round,
            result: Ok(Reply { task: Some(task.into()), context: None, state: a2a::State::Working, said: vec![], work: vec![] }),
        };
        let called_off = |wanted: &[&str]| {
            let all = || {
                let mut all: Vec<String> = asked.lock().unwrap().iter().map(|a| serde_json::from_slice::<serde_json::Value>(&a.body).unwrap())
                    .filter(|v| v["method"] == "CancelTask").map(|v| v["params"]["id"].as_str().unwrap().to_owned()).collect();
                all.sort();
                all
            };
            let start = Instant::now();
            while all().len() < wanted.len() && start.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(2));
            }
            // One too many would come right after the others.
            std::thread::sleep(Duration::from_millis(150));
            assert_eq!(all(), wanted);
        };

        // Chevron asks how it goes, and the user stops it meanwhile.
        app.errands.all.push(Errand { asking: true, round: 3, ..Errand::new(kept(Some("t1"))) });
        app.call_back("x");
        app.follow_errands(&ctx);
        app.errand_happened(&ctx, late(3, "t1"));
        called_off(&["t1"]);

        // The user stops it before it has a number, and it gets one afterwards.
        app.errands.all = vec![Errand { asking: true, round: 1, ..Errand::new(kept(None)) }];
        app.call_back("x");
        app.follow_errands(&ctx);
        app.errand_happened(&ctx, late(1, "t2"));
        app.errand_happened(&ctx, late(1, "t2"));
        called_off(&["t1", "t2"]);

        // The user writes to it while Chevron asks how it goes. The task goes on.
        app.errands.all = vec![Errand { asking: true, round: 1, ..Errand::new(kept(Some("t3"))) }];
        let parcel = packed(&root, &[], "Go on").unwrap();
        app.deliver(&ctx, "x", parcel);
        app.errand_happened(&ctx, late(1, "t3"));
        called_off(&["t1", "t2"]);
    }

    #[test]
    fn it_gets_the_task_and_the_chosen_files_without_what_is_private() {
        let (_dir, root) = project();
        let parcel = packed(&root, &["R/load.R"], "My number is 123-45-6789. Use data.table.").unwrap();
        let text = parcel.look();
        for there in ["Read the data faster", "takes a minute", "The state sees the flu a week earlier", "Use data.table", "these files of the project after it, in this order: R/load.R", "library(readr)"] {
            assert!(text.contains(there), "{there} is missing in {text}");
        }
        assert!(!text.contains("hunter2") && !text.contains("6789"), "{text}");
        assert_eq!(parcel.left_out().len(), 2, "{:?}", parcel.left_out());
        assert_eq!(parcel.seen()[0].1, LOAD.replace("hunter2", "[left out]"));
        let words = parcel.deliver(&contact()).unwrap();
        assert_eq!(words.files.len(), 1);
    }

    #[test]
    fn data_and_keys_stay_here_whoever_asks() {
        let (_dir, root) = project();
        for (file, why) in [("data/x.csv", "may hold data"), (".Renviron", "never leave"), ("../other.R", "not inside"), (".git/config", "belongs to Git"), ("R/none.R", "could not be read")] {
            let error = packed(&root, &[file], "").err().unwrap_or_default();
            assert!(error.contains(why), "{file}: {error}");
        }
        let strict = Flow::new(dataflow::Rules::default().stricter(&json!({ "agents": "never" })), None);
        assert!(pack(&strict, &contact(), &root, "FW-2", &[], "", None).is_err());
        assert!(pack(&Flow::default(), &contact(), &root, "FW-9", &[], "", None).err().unwrap().contains("not on the board"));
    }

    #[test]
    fn a_text_names_the_files_it_is_about() {
        let files: Vec<String> = ["R/load.R", "R/plot.R", "old/plot.R", "README.md", "R/load.Rmd", "Makefile"].map(String::from).to_vec();
        assert_eq!(named_in("Look at `R/load.R`, then README.md. And the Makefile", &files), ["R/load.R", "README.md", "Makefile"]);
        assert!(named_in("plot.R is slow", &files).is_empty(), "there are two of them");
        assert_eq!(named_in("(old/plot.R)", &files), ["old/plot.R"]);
    }

    #[test]
    fn two_changes_of_a_text_come_together() {
        let base = "a\nb\nc\nd\ne\n";
        assert_eq!(merge(base, "a\nB\nc\nd\ne\n", "a\nb\nc\nd\nE\nf\n").unwrap(), "a\nB\nc\nd\nE\nf\n");
        assert_eq!(merge(base, "b\nc\nd\ne\n", "a\nb\nc\nnew\nd\ne").unwrap(), "b\nc\nnew\nd\ne");
        assert_eq!(merge(base, "a\nB\nc\nd\ne\n", "a\nB\nc\nd\ne\n").unwrap(), "a\nB\nc\nd\ne\n", "both had the same idea");
        assert_eq!(merge(base, base, "x\n").unwrap(), "x\n");
        for (mine, theirs) in [("a\nB\nc\nd\ne\n", "a\nX\nc\nd\ne\n"), ("a\nB\nc\nd\ne\n", "a\nb\nC\nd\ne\n"), ("", "a\nb\nc\nd\nE\n")] {
            assert_eq!(merge(base, mine, theirs), None, "{mine} {theirs}");
        }
    }

    fn kept(root: &str) -> Kept {
        let files = vec![("R/load.R".to_owned(), LOAD.replace("hunter2", "[left out]"))];
        Kept { token: "t".into(), contact: contact(), root: root.into(), card: "FW-2".into(), title: "FW-2 x".into(), task: Some("1".into()), context: None, files, said: vec![] }
    }

    fn unpacked(root: &str, files: &[(&str, &str)], open: &[(String, String)]) -> (Vec<Letter>, Vec<String>) {
        let pieces = files.iter().map(|(name, text)| Piece::Text { name: Some((*name).into()), text: (*text).into() }).collect();
        let said = vec![Piece::Text { name: None, text: "It is faster now.\n\nMore about it.".into() }];
        let reply = Reply { task: Some("1".into()), context: None, state: a2a::State::Done, said, work: vec![Work { about: String::new(), pieces }] };
        let (letters, trouble) = unpack(&Flow::default(), &kept(root), &reply, open);
        (letters, trouble.into_iter().map(|t| t.0).collect())
    }

    #[test]
    fn what_comes_back_is_a_proposal_and_keeps_what_the_user_did_meanwhile() {
        let (dir, root) = project();
        let theirs = LOAD.replace("hunter2", "[left out]").replace("read_csv", "vroom");
        let (letters, trouble) = unpacked(&root, &[("R\\load.R", &theirs), ("./R/new.R", "f <- 1\n")], &[]);
        assert!(trouble.is_empty(), "{trouble:?}");
        assert_eq!(letters.iter().map(|l| l.what.name()).collect::<Vec<_>>(), ["R/load.R", "R/new.R"]);
        assert_eq!((letters[0].why.as_str(), letters[0].by.as_deref(), letters[0].task.as_deref()), ("It is faster now.", Some("t"), Some("FW-2")));
        // The user has changed the last line on the disk, and the first one in the window.
        fs::write(dir.0.join("Flu/R/load.R"), LOAD.replace("plot(x)", "plot(x, col = 2)")).unwrap();
        let letters = unpacked(&root, &[("R/load.R", &LOAD.replace("hunter2", "[left out]").replace("library(readr)", "library(vroom)"))], &[]).0;
        let after = mcp::apply(&Flow::default(), Some(&fs::read_to_string(dir.0.join("Flu/R/load.R")).unwrap()), &letters[0].what).unwrap();
        assert_eq!(after, "library(vroom)\npassword <- 'hunter2'\nx <- read_csv('data/x.csv')\nplot(x, col = 2)\n");
        let open = [(Machine::Local.join(&root, "R/load.R"), LOAD.replace("library(readr)", "library(readxl)"))];
        let (letters, trouble) = unpacked(&root, &[("R/load.R", &theirs.replace("library(readr)", "library(vroom)"))], &open);
        assert!(letters.is_empty() && trouble[0].contains("in the same lines"), "{trouble:?}");
    }

    #[test]
    fn what_comes_back_cannot_go_anywhere() {
        let (_dir, root) = project();
        for (name, why) in [
            ("../../evil.R", "not inside"),
            ("C:/Windows/x.R", "not inside"),
            (".git/hooks/pre-commit", "belongs to Git"),
            (".Renviron", "for the user to make"),
            ("data/x.csv", "may hold data"),
            ("board/FW-2.md", "which it was not given"),
        ] {
            let (letters, trouble) = unpacked(&root, &[(name, "x\n")], &[]);
            assert!(letters.is_empty() && trouble.len() == 1 && trouble[0].contains(why), "{name}: {trouble:?}");
        }
        assert_eq!(unpacked(&root, &[("R/load.R", &LOAD.replace("hunter2", "[left out]"))], &[]), (vec![], vec![]), "nothing has changed");
    }

    #[test]
    fn only_one_window_goes_on_with_it() {
        let (dir, root) = project();
        let folder = dir.0.join("Tasks");
        let mut errands = Errands { folder: Some(folder.clone()), ..Default::default() };
        errands.all.push(Errand::new(Kept { task: None, ..kept(&root) }));
        errands.keep("t");
        assert!(!folder.exists(), "it has no number yet, so nobody could ask about it");
        errands.all[0].kept.task = Some("1".into());
        errands.keep("t");
        errands.keep("t");
        assert!(left(&folder).is_empty(), "this window looks after it");
        drop(errands);
        // Programs that other tests start hold on to the lock for a moment.
        let found = (0..100).map(|_| left(&folder)).find(|f| !f.is_empty() || { std::thread::sleep(Duration::from_millis(10)); false }).unwrap_or_default();
        assert_eq!(found.len(), 1);
        assert_eq!(serde_json::from_slice::<Kept>(&found[0].0).unwrap().task.as_deref(), Some("1"));
        assert!(!String::from_utf8_lossy(&found[0].0).contains("hunter2"));
        assert!(left(&folder).is_empty(), "and now the next one does");
    }
}
