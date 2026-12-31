//! What the editor knows and does. How it looks is in `view`.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use dataflow::Flow;
use eframe::egui::{ColorImage, Context, Key, KeyboardShortcut, Modifiers, ViewportCommand};

use crate::agent::{Agents, Change};
use crate::audit::Sort;
use crate::audited::{self, Audit};
use crate::board::{Board, Kind};
use crate::chain::{self, Chain};
use crate::checks::{self, Checks};
use crate::connect::{Client, Link};
use crate::git::Outgoing;
use crate::guide::{self, Guide, Picturing};
use crate::help::{self, Help, Renaming, Tongue};
use crate::foundry;
use crate::models;
use crate::hub::{self, Hubs, Joining};
use crate::history::{self, Past};
use crate::lsp::Question;
use crate::mail::Letter;
use crate::memory::{Index, Map, Source};
use crate::bundle::{Found, Plan};
use crate::debug::{Condition, Debugging};
use crate::deploy::{Deploy, Trouble};
use crate::desk::{Again, Desk, Keeper};
use crate::document::Document;
use crate::editing::{self, Hit};
use crate::highlight::{Cache, Syntaxes};
use crate::integrations::{self, Integrations, Setup};
use crate::machine::{Entry, Expect, Fault, Machine, Stamp};
use crate::editor;
use crate::errand::{self, Errands, Meeting, Packing};
use crate::explorer::{Done, Explorer, Item, Picker, Preview, Which};
use crate::network::Network;
use crate::places::Place;
use crate::planner::Wish;
use crate::planning::{Card, Planning};
use crate::repo::{self, Happened, Repo};
use crate::project::{Draft, app_folder};
use crate::recall::{Asked, Memory};
use crate::reader::Shown;
use crate::rooms::Rooms;
use crate::running::{Results, Starting};
use crate::session::{Language, Session, Step};
use crate::search::{self, Query, Search};
use crate::settings::Settings;
use crate::terminal::Terminal;
use crate::transfer::{self, Arrived, Transfers, Upload};
use crate::outside::Outside;
use crate::overview::{Overview, Project};
use crate::requests::{self, Requests};
use crate::server::{self, Door, Servers};
use crate::services::{self, Adding, Sending, Services};
use crate::map_paint;
use crate::maps;
use crate::table::{self, Told, Viewer};
use crate::team::{Glance, Near, Sharing, Team, merge, save_together, together};
use crate::theme::Appearance;

pub struct App {
    pub settings: Settings,
    /// Decides what may leave this computer.
    pub flow: Flow,
    pub syntaxes: Syntaxes,
    /// The other open projects. What this one has for itself is listed there.
    pub rooms: Rooms,
    pub workspace: Option<Workspace>,
    pub docs: Vec<Document>,
    pub active: Option<u64>,
    /// The page beside the active one, which may be the same.
    pub beside: Option<u64>,
    /// The active page is the one on the right.
    pub right: bool,
    /// How much of the width the left one has.
    pub share: f32,
    pub keeper: Keeper,
    pub search: Search,
    pub past: Past,
    /// What happens, for whoever has to account for it.
    pub audit: Audit,
    pub help: Help,
    pub caches: HashMap<u64, Cache>,
    /// Markdown files as finished pages.
    pub shown: HashMap<u64, Shown>,
    pub find: Option<Find>,
    pub palette: Option<Palette>,
    pub dialog: Option<Dialog>,
    pub notice: Option<Notice>,
    pub dial: Option<Dial>,
    pub agents: Agents,
    pub outside: Outside,
    pub checks: Checks,
    pub errands: Errands,
    /// The README and the user guide of the open project.
    pub guide: Guide,
    /// The parts of the open project, if it is a scientific app.
    pub chain: Chain,
    pub planning: Planning,
    pub overview: Overview,
    pub requests: Requests,
    pub services: Services,
    pub integrations: Integrations,
    pub servers: Servers,
    pub hubs: Hubs,
    pub foundry: foundry::Asking,
    pub models: models::Asking,
    pub repo: Repo,
    pub transfers: Transfers,
    /// The task whose changes are on show in place of a document.
    pub review: Option<u64>,
    pub memory: Memory,
    /// Where notes would go, until Memory Alpha is turned on.
    pub notes_folder: String,
    /// The projects in Chevron's own folder.
    pub projects: Vec<String>,
    /// A file to open, and the line to go to once it is there.
    pub arrive: Option<(String, usize, Range<usize>)>,
    /// The same for a page that a link leads to: its file, and the part of it.
    pub part_next: Option<(String, String)>,
    /// A page that opens to write on it.
    pub write_next: Option<String>,
    /// R and Python, once they have been used in this folder.
    pub sessions: Vec<Session>,
    pub terminals: Vec<Terminal>,
    /// The user agreed to end what still runs in terminals.
    pub may_end: bool,
    pub results: Results,
    pub debugging: Debugging,
    /// Tables with a tab, and the one on show in place of a document.
    pub tables: Vec<Viewer>,
    pub table: Option<u64>,
    /// Maps with a tab, and the one on show in place of a document.
    pub maps: Vec<maps::Map>,
    pub map: Option<u64>,
    /// What agents may know about them was written down like this.
    pub maps_written: u64,
    /// Waits for the user to point at a program.
    pub starting: Option<Starting>,
    /// Ask for a file or folder in the next frame.
    pub pick: Option<Pick>,
    pub picker: Option<Picker>,
    pub explorer: Explorer,
    /// The explorer is on show in place of a document.
    pub exploring: bool,
    /// The usual places on this computer.
    pub places: Vec<Place>,
    /// Files that were cut or copied. Cut ones will move.
    pub carried: Option<(bool, Vec<String>)>,
    /// What can be taken back in the explorer, the latest at the end.
    pub undo: Vec<Done>,
    /// Files that are being copied or moved, which must not be cut short.
    pub working: usize,
    /// Close the window once that is done.
    pub leaving: bool,
    /// The window was minimized or covered since it was last drawn.
    pub unseen: bool,
    pub team: Team,
    pub near: Near,
    pub deploy: Option<Deploy>,
    /// Open the page for scripts, as soon as the project was looked at.
    pub automating_next: bool,
    /// Background jobs still running.
    pub busy: usize,
    next_id: u64,
    /// Documents to close as soon as they are saved.
    closing: HashSet<u64>,
    quitting: bool,
    pub may_quit: bool,
    /// Results of background work.
    events: (Sender<News>, Receiver<News>),
}

struct News {
    /// The project that it was started for.
    room: u64,
    /// Whether the work counts as `busy`.
    counts: bool,
    event: Event,
}

pub struct Workspace {
    pub machine: Machine,
    pub root: String,
    pub entries: HashMap<String, Result<Vec<Entry>, String>>,
    pub expanded: HashSet<String>,
    pub files: Vec<String>,
    /// What could go to a server.
    pub apps: Vec<Found>,
}

#[derive(Default)]
pub struct Find {
    pub query: Query,
    pub hits: Vec<Hit>,
    pub current: Option<usize>,
    pub focus: bool,
    /// What takes the place of the results, if somebody wants that.
    pub with: Option<String>,
    /// What is wrong with the query.
    pub trouble: Option<String>,
    /// What `hits` was computed from.
    source: Option<(u64, u64, Query)>,
}

pub struct Palette {
    pub query: String,
    pub selected: usize,
    /// Opened during this frame.
    pub fresh: bool,
}

impl Palette {
    fn new(query: &str) -> Self {
        Self { query: query.into(), selected: 0, fresh: true }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Choice {
    Run(Command),
    File(String),
    Line(usize),
    /// Look for this in every file.
    Search(String),
}

pub enum Dialog {
    Close(u64),
    Quit,
    Conflict(u64),
    Create { parent: String, folder: bool, name: String },
    /// Asks before a program is started in a folder for the first time.
    Start(Starting),
    Note { name: String, body: String },
    Project(Draft),
    /// Where the projects of the team are, and what the others call us.
    Team { name: String },
    /// Shows what the others would get.
    Share(Sharing),
    /// Shows what would go to a server, and then how it goes.
    Deploy,
    /// What left this computer, newest first.
    Left(Vec<dataflow::Entry>),
    /// Nobody may work here yet, so the user says who should. What they wanted planned waits for that.
    AskWho { plan: Wish },
    /// What an agent should plan next.
    Wish(Wish),
    /// Connects agents that are started elsewhere.
    Agents,
    /// Something on the board.
    Card(Box<Card>),
    /// Projects from a service such as Azure DevOps.
    Adding(Box<Adding>),
    /// Changes that go back to such a service.
    Sending(Box<Sending>),
    /// Keys for scripts.
    Integration(Box<Setup>),
    /// An agent that runs somewhere else.
    Meeting(Box<Meeting>),
    /// What such an agent gets for a task.
    Packing(Box<Packing>),
    /// A picture for the user guide.
    Picture(Box<Picturing>),
    /// A repository is on its way.
    Copying,
    /// What would go to a server, and where to.
    Upload(Box<Upload>),
    /// Files are on their way from or to a server.
    Transfer,
    /// They are there.
    Arrived(Arrived),
    /// What a push would send, because some of it needs a yes.
    Push(Box<Outgoing>),
    /// The address of an empty repository for this project.
    Publish { address: String, trouble: Option<String> },
    Branch(String),
    /// Another name for something in the code.
    Rename(Renaming),
    /// Installs a language server.
    CodeHelp { language: Tongue, trouble: Option<String> },
    /// Something still runs in a terminal that is about to be closed.
    EndTerminal(u64),
    /// The same, for the whole window.
    EndTerminals,
    /// A project closes, and something in it is not saved or still running.
    CloseProject,
    /// Several lines that a shell would run at once.
    PasteLines(String),
    /// Opens a folder on a server.
    Server(Door),
    /// Servers to stay connected to.
    Servers,
    /// Servers with repositories, which know the SSH key of this computer.
    Github(Joining),
    /// Models from Microsoft Foundry for the agents.
    Foundry(foundry::Joining),
    /// Models for Chevron's own agent.
    Models(models::Joining),
    /// Where to save on the server that the folder is on.
    SaveThere { id: u64, path: String },
    /// When to pause at a breakpoint.
    Condition(Condition),
}

pub struct Notice {
    pub text: String,
    pub error: bool,
    pub since: f64,
}

pub struct Dial {
    pub name: String,
    pub since: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pick {
    File,
    Folder,
    SaveAs(u64),
    /// Where the user guide goes as a web page.
    WebPage,
    /// Where the audit log goes as a table.
    AuditLog,
    /// A picture for the user guide.
    Picture,
    Program(Language),
    /// A folder for notes.
    Notes,
    /// A project, or a folder full of them.
    Projects,
    /// Where new projects go.
    Home,
    /// Where the projects of the team are.
    Team,
    /// The questions and rules for requests.
    Rules,
    /// Files and folders for a server.
    Upload,
    /// Where something from a server should go.
    Download,
}

pub enum Event {
    Folder { machine: Machine, result: Result<String, String> },
    Listed { machine: Machine, dir: String, result: Result<Vec<Entry>, String> },
    Indexed { machine: Machine, root: String, files: Vec<String> },
    Read { machine: Machine, path: String, result: Result<(Vec<u8>, Stamp), String>, purpose: Purpose },
    /// A picture of a page that is open to be read.
    Hung { doc: u64, file: String, result: Result<(std::sync::Arc<eframe::egui::ColorImage>, Stamp), String> },
    /// `written` is what went to the disk, unless it is `both`: this text together with somebody else's.
    Saved { id: u64, machine: Machine, path: String, text: String, crlf: bool, both: Option<String>, written: Vec<u8>, result: Result<Stamp, Fault> },
    Created { path: String, folder: bool, result: Result<(), Fault> },
    Places(Vec<Place>),
    /// A folder was read, or searched.
    Browsed { which: Which, ticket: u64, result: Result<Vec<Item>, String> },
    Previewed { path: String, preview: Preview },
    /// Files were copied, moved, renamed or put into the bin.
    Worked { which: Which, undo: bool, done: Option<Done>, error: Option<String> },
    Team { folder: String, found: Option<Vec<String>> },
    Glanced { root: String, glance: Glance },
    Surveyed(Result<Sharing, String>),
    Shared(Result<String, String>),
    /// What a project has for a server. `open` shows the sheet for it.
    Apps { root: String, found: Vec<Found>, open: bool },
    Planned { found: Found, result: Result<Plan, String> },
    /// The server's address and the user's name there.
    SignedIn { key: String, result: Result<(String, String), Trouble> },
    Deployed,
    /// An answer about a table, from the thread that has read the file.
    Told(u64, Told),
    /// The picture of a map, from the thread that draws it.
    Drawn(u64, Box<map_paint::Done>),
    /// A picture to show large.
    Picture { path: String, result: Result<ColorImage, String> },
    Accepted { task: u64, index: usize, result: Result<(), Fault> },
    Found(Starting),
    Learned { index: Index, map: Map, network: Network },
    /// The projects in Chevron's folder.
    Projects(Vec<String>),
    /// A new project, and the folder it is in.
    Started { draft: Draft, result: Result<String, String> },
    Searched { query: String, found: Vec<Source> },
    Gathered { asked: Asked, sources: Vec<Source>, projects: usize, context: String },
    /// A new note: its name and text, and where it is now.
    Noted { name: String, body: String, result: Result<String, Fault> },
    Left(Vec<dataflow::Entry>),
    /// What agents proposed so far, and what was decided. Newest first.
    Past(Vec<history::Entry>),
    WrittenDown(Result<(), String>),
    Audit(audited::Happened),
    /// Everything that agents outside have sent, whenever that changes.
    Mail(Vec<Letter>),
    /// A letter turned into a change. `base` is the text it was applied to.
    Opened { letter: Letter, path: String, base: Option<String>, change: Result<Box<Change>, String> },
    /// The file that a letter is about could not be read at the moment, and why.
    Unopened(Letter, String),
    /// What an agent gets before the first question of a task, and which file that is from.
    Primed { task: u64, primer: Result<(String, String), String> },
    /// What the checks say about proposals.
    Checked(checks::Happened),
    Links(Vec<Link>),
    Board { root: String, version: u64, board: Result<Board, String> },
    /// The page about an epic is there now, whether it is new or not. `line` is where to begin to write.
    SpecMade { path: String, line: Option<usize>, trouble: Option<String> },
    /// The boards of these projects have different files now.
    BoardTouched(Vec<String>),
    /// The boards of all projects.
    Boards { projects: Vec<Project>, version: u64 },
    BoardsTouched,
    /// A folder that has the rules for requests, before anybody has chosen one.
    RulesFound(Option<String>),
    RulesChosen(requests::Setup),
    RequestsRead(requests::Shelf),
    RequestsTouched,
    /// What the rules answered.
    Requested { id: String, work: requests::Work, result: Result<serde_json::Value, String> },
    RequestPlaced { id: String, root: String, result: Result<Vec<String>, String> },
    /// What was agreed for a request is in a project.
    Delivered { id: String, root: String, result: Result<(), String> },
    /// A task of any project is in another column now.
    Moved(Result<(), String>),
    Services(services::Happened),
    Keys(integrations::Happened),
    Errand(errand::Happened),
    Server(server::Happened),
    Hub(hub::Happened),
    Foundry(foundry::Answered),
    Model(models::Answered),
    Transfer(transfer::Happened),
    Git(Happened),
    Search(search::Happened),
    Guide(guide::Happened),
    Chain(chain::Happened),
    Help(help::Happened),
    /// The files of a project that was opened again.
    Again { desk: Desk, files: Vec<Again> },
    /// One of our own changes is saved, and what to say about it.
    BoardSaved(Result<Option<String>, String>),
    /// An agent that should plan has finished, and these are all letters there are.
    PlannerDone { task: u64, letters: Vec<Letter> },
    Linked { client: Client, result: Result<(), String>, links: Vec<Link> },
}

impl Event {
    /// Whether it is about the window or every project, and not only about the one that it was started for.
    fn is_about_all(&self) -> bool {
        matches!(
            self,
            Self::Places(_) | Self::Browsed { .. } | Self::Previewed { .. } | Self::Worked { .. } | Self::Team { .. } | Self::Past(_) | Self::WrittenDown(_) | Self::Mail(_)
                | Self::Opened { .. } | Self::Checked(_) | Self::Links(_) | Self::Linked { .. } | Self::BoardTouched(_) | Self::Boards { .. } | Self::BoardsTouched | Self::RulesFound(_)
                | Self::RulesChosen(_) | Self::RequestsRead(_) | Self::RequestsTouched | Self::Requested { .. } | Self::Delivered { .. } | Self::Moved(_)
                | Self::Services(_) | Self::Keys(_) | Self::Errand(_) | Self::Server(_) | Self::Hub(_) | Self::Foundry(_) | Self::Model(_) | Self::Transfer(_) | Self::Learned { .. } | Self::Projects(_) | Self::Searched { .. } | Self::Audit(_)
        )
    }
}

pub enum Purpose {
    Open,
    /// Throw away the changes in this document.
    Reload(u64),
    /// Pick up changes made by other programs, unless there are unsaved ones here.
    Refresh(u64),
}

macro_rules! commands {
    ($($name:ident $label:literal $shortcut:expr;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Command { $($name),* }

        impl Command {
            pub const ALL: &[Self] = &[$(Self::$name),*];

            pub fn label(self) -> &'static str {
                match self { $(Self::$name => $label),* }
            }

            pub fn shortcut(self) -> Option<KeyboardShortcut> {
                match self { $(Self::$name => $shortcut),* }
            }
        }
    };
}

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
/// Commands use Cmd on a Mac. The system keeps Cmd+Tab, Cmd+Space, Cmd+` and Cmd+H for itself, so these stay with Ctrl.
const REAL_CTRL: Modifiers = if cfg!(target_os = "macos") { Modifiers::CTRL } else { CTRL };
const REPLACE: Option<KeyboardShortcut> = if cfg!(target_os = "macos") { key(CTRL.plus(Modifiers::ALT), Key::F) } else { key(CTRL, Key::H) };
/// Option with an arrow goes to the next word on a Mac.
const GO_BACK: Option<KeyboardShortcut> = if cfg!(target_os = "macos") { key(REAL_CTRL, Key::Minus) } else { key(Modifiers::ALT, Key::ArrowLeft) };

const fn key(modifiers: Modifiers, key: Key) -> Option<KeyboardShortcut> {
    Some(KeyboardShortcut::new(modifiers, key))
}

commands! {
    // A shortcut with Shift has to come before the same one without it.
    Commands "Show All Commands" key(CTRL_SHIFT, Key::P);
    ShowOverview "Show or Hide All Projects" key(CTRL_SHIFT, Key::K);
    ShowRequests "Show or Hide Requests" key(CTRL_SHIFT, Key::R);
    NewRequest "New Request…" None;
    GoToFile "Go to File…" key(CTRL, Key::P);
    ShowGit "Show or Hide Git" key(CTRL_SHIFT, Key::G);
    GoToLine "Go to Line…" key(CTRL, Key::G);
    NewProject "New Project…" None;
    CopyProject "New Project from GitHub…" None;
    Pull "Pull from GitHub" None;
    Push "Push to GitHub" None;
    ReadOrWrite "Read or Write This Page" key(CTRL_SHIFT, Key::E);
    ShowExplorer "Show or Hide Explorer" key(CTRL, Key::E);
    OpenFolder "Open Folder…" key(CTRL_SHIFT, Key::O);
    OpenServer "Open Folder on a Server…" None;
    Upload "Upload Files…" None;
    Download "Download…" None;
    OpenFile "Open File…" key(CTRL, Key::O);
    NewNote "New Note…" key(CTRL_SHIFT, Key::N);
    NewFile "New File" key(CTRL, Key::N);
    SaveAs "Save As…" key(CTRL_SHIFT, Key::S);
    Save "Save" key(CTRL, Key::S);
    CloseFolder "Close Folder" key(CTRL_SHIFT, Key::W);
    CloseTab "Close Tab" key(CTRL, Key::W);
    PreviousTab "Show Previous Tab" key(REAL_CTRL.plus(Modifiers::SHIFT), Key::Tab);
    NextTab "Show Next Tab" key(REAL_CTRL, Key::Tab);
    PreviousProject "Show Previous Project" key(CTRL_SHIFT, Key::PageUp);
    NextProject "Show Next Project" key(CTRL_SHIFT, Key::PageDown);
    FindPrevious "Find Previous" key(Modifiers::SHIFT, Key::F3);
    FindNext "Find Next" key(Modifiers::NONE, Key::F3);
    SearchProject "Search in Project…" key(CTRL_SHIFT, Key::F);
    SearchEverywhere "Search in All Projects…" None;
    ReplaceProject "Replace in Project…" key(CTRL_SHIFT, Key::H);
    Replace "Replace in File…" REPLACE;
    Find "Find in File…" key(CTRL, Key::F);
    OtherPage "Go to the Other Page" key(CTRL_SHIFT, Key::Backslash);
    Beside "Show One or Two Pages" key(CTRL, Key::Backslash);
    OfferNames "Offer Names" key(REAL_CTRL, Key::Space);
    Explain "Explain Name at Cursor" key(Modifiers::NONE, Key::F1);
    ShowUses "Find All Uses of Name" key(Modifiers::SHIFT, Key::F12);
    Definition "Go to Definition" key(Modifiers::NONE, Key::F12);
    GoBack "Go Back to Where I Was" GO_BACK;
    RenameName "Rename Name Everywhere…" key(Modifiers::NONE, Key::F2);
    TidyUp "Tidy Up File" key(CTRL_SHIFT, Key::T);
    ShowProblems "Show or Hide Problems" key(CTRL_SHIFT, Key::M);
    PreviousProblem "Go to Previous Problem" key(Modifiers::SHIFT, Key::F8);
    NextProblem "Go to Next Problem" key(Modifiers::NONE, Key::F8);
    SetUpHelp "Set Up Code Help…" None;
    ToggleHelp "Code Help: On or Off" None;
    TakeBack "Undo Last Change in Closed Files" None;
    RunChunk "Run Chunk" key(CTRL.plus(Modifiers::ALT), Key::Enter);
    RunFile "Run File" key(CTRL_SHIFT, Key::Enter);
    RunStatement "Run Selection or Statement" key(CTRL, Key::Enter);
    StopCode "Stop Running Code" key(CTRL, Key::Period);
    // Before the other one with this key, which is for pages without code.
    DebugFile "Debug File, or Continue" key(Modifiers::NONE, Key::F5);
    PauseWhen "Set When to Pause Here…" key(Modifiers::SHIFT, Key::F9);
    ToggleBreakpoint "Set or Remove Breakpoint" key(Modifiers::NONE, Key::F9);
    ClearBreakpoints "Remove All Breakpoints" None;
    StepOver "Step Over" key(Modifiers::NONE, Key::F10);
    StepOut "Step Out" key(Modifiers::SHIFT, Key::F11);
    StepInto "Step Into" key(Modifiers::NONE, Key::F11);
    ShowTerminal "Go to Terminal" key(REAL_CTRL.plus(Modifiers::SHIFT), Key::Backtick);
    ToggleResults "Show or Hide Results" key(REAL_CTRL, Key::Backtick);
    NewTerminal "New Terminal" None;
    CloseTerminal "Close Terminal" None;
    ToggleVariables "Show or Hide Variables" None;
    RestartSession "Restart R or Python" None;
    ChooseProgram "Choose R or Python Version…" None;
    Deploy "Deploy to Posit Connect…" key(CTRL_SHIFT, Key::D);
    Automate "Automate Posit Connect…" None;
    ShareProject "Share Project with Team…" None;
    TeamFolder "Team Folder…" None;
    WhatLeft "What Left This Computer…" None;
    ShowHistory "Show or Hide History" None;
    ShowAuditLog "Show or Hide Audit Log" None;
    ConnectAgents "Connect Agents…" None;
    ConnectModel "Connect a Model…" None;
    ConnectFoundry "Connect Microsoft Foundry…" None;
    AgentsHere "Let Agents Use This Project: On or Off" None;
    ConnectServers "Connect Servers…" None;
    ConnectGithub "Connect GitHub…" None;
    ShowIntegrations "Show or Hide Integrations" key(CTRL_SHIFT, Key::I);
    AskAgent "Ask an Agent…" key(CTRL, Key::L);
    ReviewChanges "Review Changes" key(CTRL, Key::R);
    SplitScreen "Split Screen: On or Off" key(CTRL_SHIFT, Key::J);
    ToggleAgents "Show or Hide Agents" key(CTRL, Key::J);
    PreviousPane "Go to Previous Pane" key(Modifiers::SHIFT, Key::F6);
    NextPane "Go to Next Pane" key(Modifiers::NONE, Key::F6);
    ShowGuide "Show or Hide Guide" key(CTRL_SHIFT, Key::U);
    ShowApp "Show or Hide App" key(CTRL_SHIFT, Key::A);
    ShowBoard "Show or Hide Board" key(CTRL, Key::K);
    PlanProject "Plan with an Agent…" None;
    NewTask "New Task…" key(CTRL, Key::T);
    BringProjects "Add Projects from Azure DevOps, TeamDynamix or Wrike…" None;
    ConnectPlan "Connect a Plan to This Board…" None;
    UpdatePlans "Update All Plans" None;
    SendChanges "Send Changes to Services…" None;
    ShowMemory "Show or Hide Memory Alpha" key(CTRL_SHIFT, Key::B);
    AddProjects "Add Projects to Memory Alpha…" None;
    FollowLink "Open Link at Cursor" key(Modifiers::ALT, Key::Enter);
    ToggleFiles "Show or Hide Files" key(CTRL, Key::B);
    RefreshFiles "Refresh Files" key(Modifiers::NONE, Key::F5);
    LargerText "Make Text Larger" key(CTRL, Key::Equals);
    SmallerText "Make Text Smaller" key(CTRL, Key::Minus);
    LightAppearance "Use Light Appearance" None;
    DarkAppearance "Use Dark Appearance" None;
    SystemAppearance "Match the System Appearance" None;
    ToggleAnimations "Turn Animations On or Off" None;
    ToggleReopening "Reopen Files with Their Project: On or Off" None;
    ToggleReading "Open Markdown as a Finished Page: On or Off" None;
}

impl App {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            flow: Flow::default(),
            syntaxes: Syntaxes::load(),
            rooms: Rooms::default(),
            workspace: None,
            docs: Vec::new(),
            active: None,
            beside: None,
            right: false,
            share: 0.5,
            keeper: Keeper::default(),
            search: Search::default(),
            past: Past::default(),
            audit: Audit::default(),
            help: Help::default(),
            caches: HashMap::new(),
            shown: HashMap::new(),
            find: None,
            palette: None,
            dialog: None,
            notice: None,
            dial: None,
            agents: Agents::default(),
            errands: Errands::default(),
            guide: Guide::default(),
            chain: Chain::default(),
            outside: Outside::default(),
            checks: Checks::default(),
            planning: Planning::default(),
            overview: Overview::default(),
            requests: Requests::default(),
            services: Services::default(),
            integrations: Integrations::default(),
            servers: Servers::default(),
            hubs: Hubs::default(),
            foundry: foundry::Asking::default(),
            models: models::Asking::default(),
            repo: Repo::default(),
            transfers: Transfers::default(),
            review: None,
            memory: Memory::default(),
            notes_folder: app_folder().join("Notes").to_string_lossy().into_owned(),
            projects: Vec::new(),
            arrive: None,
            part_next: None,
            write_next: None,
            sessions: Vec::new(),
            terminals: Vec::new(),
            may_end: false,
            results: Results::default(),
            debugging: Debugging::default(),
            tables: Vec::new(),
            table: None,
            maps: Vec::new(),
            map: None,
            maps_written: 0,
            starting: None,
            pick: None,
            picker: None,
            explorer: Explorer::default(),
            exploring: false,
            places: Vec::new(),
            carried: None,
            undo: Vec::new(),
            working: 0,
            leaving: false,
            unseen: false,
            team: Team::default(),
            near: Near::default(),
            deploy: None,
            automating_next: false,
            busy: 0,
            next_id: 1,
            closing: HashSet::new(),
            quitting: false,
            may_quit: false,
            events: channel(),
        }
    }

    // ---- Background work

    pub fn job(&mut self, ctx: &Context, work: impl FnOnce() -> Event + Send + 'static) {
        self.busy += 1;
        self.in_background(ctx, true, work);
    }

    /// Like `job`, for work that nobody is waiting for. The light at the top stays off.
    pub fn quietly(&mut self, ctx: &Context, work: impl FnOnce() -> Event + Send + 'static) {
        self.in_background(ctx, false, work);
    }

    fn in_background(&mut self, ctx: &Context, counts: bool, work: impl FnOnce() -> Event + Send + 'static) {
        let (tx, ctx, room) = (self.events.0.clone(), ctx.clone(), self.rooms.here());
        thread::spawn(move || {
            let _ = tx.send(News { room, counts, event: work() });
            ctx.request_repaint();
        });
    }

    /// A way to send news from a thread that keeps running. It says whether anybody still listens.
    pub fn posting(&self, ctx: &Context) -> impl Fn(Event) -> bool + Send + 'static {
        let (tx, ctx, room) = (self.events.0.clone(), ctx.clone(), self.rooms.here());
        move |event| {
            let sent = tx.send(News { room, counts: false, event }).is_ok();
            ctx.request_repaint();
            sent
        }
    }

    /// Look at something again and again, for as long as the window is open.
    pub fn keep_looking(&self, ctx: &Context, pause: Duration, mut look: impl FnMut() -> Option<Event> + Send + 'static) {
        let (tx, ctx, room) = (self.events.0.clone(), ctx.clone(), self.rooms.here());
        thread::spawn(move || loop {
            if let Some(event) = look() {
                if tx.send(News { room, counts: false, event }).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            thread::sleep(pause);
        });
    }

    /// Handle everything that finished since the last frame.
    pub fn poll(&mut self, ctx: &Context) {
        while let Ok(News { room, counts, event }) = self.events.1.try_recv() {
            self.busy -= counts as usize;
            if event.is_about_all() {
                self.handle(ctx, event);
            } else if let Event::Folder { .. } = event {
                // What to show first there goes along, as another project may be in front by now.
                let next = self.within(room, |app| (std::mem::take(&mut app.planning.next), app.planning.next_card.take(), app.planning.next_plan.take()));
                (self.planning.next, self.planning.next_card, self.planning.next_plan) = next;
                self.handle(ctx, event);
            } else {
                self.within(room, |app| app.handle(ctx, event));
            }
        }
        self.follow_help(ctx);
        self.follow_agents(ctx);
        self.follow_errands(ctx);
        self.follow_checks(ctx);
        self.follow_requests(ctx);
        self.follow_log(ctx);
        self.lay_split(ctx);
        self.follow_project(ctx);
        self.follow_others(ctx);
    }

    /// What goes on in one project, whether it is in front or not.
    pub fn follow_project(&mut self, ctx: &Context) {
        self.follow_deploy(ctx);
        self.follow_planners(ctx);
        for session in &mut self.sessions {
            if session.poll() {
                ctx.request_repaint();
            }
        }
        self.follow_runs();
        self.follow_debugging(ctx);
        self.follow_tables();
        self.follow_maps();
        self.follow_terminals(ctx);
        self.follow_chain(ctx);
    }

    fn handle(&mut self, ctx: &Context, event: Event) {
        self.witness(&event);
        match event {
            Event::Folder { machine, result: Ok(root) } => self.enter(ctx, machine, root),
            Event::Folder { result: Err(e), .. } => {
                (self.planning.next, self.planning.next_card, self.planning.next_plan, self.requests.next) = (false, None, None, None);
                self.fail(ctx, format!("Could not open the folder: {e}"));
            }
            Event::Listed { machine, dir, result } => {
                if let Some(w) = self.workspace.as_mut().filter(|w| w.machine.same(&machine)) {
                    w.entries.insert(dir, result);
                }
            }
            Event::Indexed { machine, root, files } => {
                if let Some(w) = self.workspace.as_mut().filter(|w| w.machine.same(&machine) && w.root == root) {
                    w.files = files;
                }
            }
            Event::Read { machine, path, result, purpose } => self.finish_read(ctx, machine, path, result, purpose),
            Event::Saved { id, machine, path, text, crlf, both, written: _, result } => self.finish_save(ctx, id, machine, path, (text, crlf, both), result),
            Event::Created { path, folder, result } => match result {
                Ok(()) => {
                    self.refresh(ctx);
                    self.noticed(ctx, &path);
                    match self.workspace.as_mut() {
                        Some(w) if folder => _ = w.expanded.insert(path),
                        None if folder => {}
                        _ => self.open(ctx, path),
                    }
                }
                Err(Fault::Exists) => self.fail(ctx, "Something with that name already exists".into()),
                Err(Fault::Changed) => {}
                Err(Fault::Other(e)) => self.fail(ctx, format!("Could not create it: {e}")),
            },
            Event::Places(places) => self.places = places,
            Event::Browsed { which, ticket, result } => self.finish_browsing(ctx, which, ticket, result),
            Event::Previewed { path, preview } => self.finish_preview(path, preview),
            Event::Worked { which, undo, done, error } => self.finish_work(ctx, which, undo, done, error),
            Event::Team { folder, found } => self.finish_looking_for_team(ctx, folder, found),
            Event::Glanced { root, glance } => self.finish_glance(ctx, root, glance),
            Event::Surveyed(result) => self.finish_survey(ctx, result),
            Event::Left(entries) => self.dialog = Some(Dialog::Left(entries)),
            Event::Past(entries) => self.finish_looking_back(entries),
            Event::WrittenDown(Ok(())) => {}
            Event::WrittenDown(Err(e)) => self.fail(ctx, format!("Your decision counts, but it could not be added to the history: {e}")),
            Event::Audit(what) => self.log_happened(ctx, what),
            Event::Mail(letters) => self.receive(ctx, letters),
            Event::Opened { letter, path, base, change } => self.finish_letter(ctx, letter, path, base, change),
            Event::Unopened(letter, why) => self.keep_letter(ctx, letter, &why),
            Event::Primed { task, primer } => self.finish_priming(task, primer),
            Event::SpecMade { path, line, trouble } => self.finish_spec(ctx, path, line, trouble),
            Event::Board { root, version, board } => self.finish_board(ctx, root, version, board),
            Event::Git(what) => self.git_happened(ctx, what),
            Event::Search(what) => self.search_happened(ctx, what),
            Event::Help(what) => self.help_happened(ctx, what),
            Event::Again { desk, files } => self.finish_laying_out(desk, files),
            Event::BoardTouched(roots) => self.look_at_boards(ctx, &roots),
            Event::Boards { projects, version } => self.finish_looking_at_projects(ctx, projects, version),
            Event::BoardsTouched if self.overview.shown || self.requests.shown => self.look_at_projects(ctx),
            Event::RulesFound(found) => self.finish_looking_for_rules(found),
            Event::RulesChosen(setup) => self.requests.setup = Some(setup),
            Event::RequestsRead(shelf) => self.finish_looking_at_requests(ctx, shelf),
            Event::RequestsTouched => self.look_at_requests(ctx),
            Event::Requested { id, work, result } => self.finish_asking(ctx, id, work, result),
            Event::RequestPlaced { id, root, result } => self.finish_placing(ctx, id, root, result),
            Event::Delivered { id, root, result } => self.finish_delivering_agreed(ctx, &id, &root, result),
            Event::BoardsTouched => {}
            Event::Moved(result) => self.finish_moving(ctx, result),
            Event::Services(what) => self.service_answered(ctx, what),
            Event::Keys(what) => self.keys_happened(ctx, what),
            Event::Errand(what) => self.errand_happened(ctx, what),
            Event::Guide(what) => self.guide_happened(ctx, what),
            Event::Chain(what) => self.chain_happened(ctx, what),
            Event::Server(what) => self.server_happened(ctx, what),
            Event::Hub(what) => self.hub_happened(ctx, what),
            Event::Foundry(answered) => self.foundry_answered(ctx, answered),
            Event::Model(answered) => self.model_answered(ctx, answered),
            Event::Transfer(what) => self.on_transfer(ctx, what),
            Event::BoardSaved(result) => self.finish_saving_board(ctx, result),
            Event::PlannerDone { task, letters } => self.finish_planner(ctx, task, letters),
            Event::Links(links) => {
                self.outside.links = links;
                self.choose_agents();
            }
            Event::Checked(happened) => self.checked(ctx, happened),
            Event::Linked { client, result, links } => self.finish_link(client, result, links),
            Event::Shared(result) => {
                self.working -= 1;
                self.finish_sharing(ctx, result);
            }
            Event::Apps { root, found, open } => self.finish_looking_for_apps(ctx, root, found, open),
            Event::Planned { found, result } => self.finish_plan(found, result),
            Event::SignedIn { key, result } => self.finish_sign_in(ctx, key, result),
            Event::Deployed => {}
            Event::Told(id, told) => self.finish_table(id, told),
            Event::Drawn(id, done) => self.finish_map(ctx, id, *done),
            Event::Picture { path, result } => match result {
                Ok(image) => self.enlarge(ctx, image),
                Err(e) => self.fail(ctx, format!("Could not show {}: {e}", crate::document::file_name(&path))),
            },
            Event::Hung { doc, file, result } => self.finish_hanging(ctx, doc, file, result),
            Event::Learned { index, map, network } => self.finish_learning(ctx, index, map, network),
            Event::Projects(found) => self.finish_looking_for_projects(ctx, found),
            Event::Started { draft, result } => self.finish_project(ctx, draft, result),
            Event::Searched { query, found } => self.finish_searching(query, found),
            Event::Gathered { asked, sources, projects, context } => self.finish_gathering(ctx, asked, sources, projects, context),
            Event::Noted { name, body, result } => self.finish_note(ctx, name, body, result),
            Event::Found(starting) => self.offer(starting),
            Event::Accepted { task, index, result } => self.finish_accept(ctx, task, index, result),
        }
    }

    /// Nobody gave a name. That also cancels what was waiting for it.
    pub fn save_no_more(&mut self, id: u64) {
        self.quitting = false;
        self.stay_in_project();
        self.closing.remove(&id);
    }

    /// The user chose a file or folder, or changed their mind. `replace` is their yes to replacing a file.
    pub fn use_pick(&mut self, ctx: &Context, pick: Pick, path: Option<String>, replace: bool) {
        match (pick, path) {
            (Pick::File, Some(path)) => self.open_on(ctx, Machine::Local, path),
            (Pick::Folder, Some(path)) => self.open_folder(ctx, path),
            (Pick::SaveAs(id), Some(path)) => self.write(ctx, id, Some((Machine::Local, path)), if replace { Expect::Anything } else { Expect::New }),
            (Pick::SaveAs(id), None) => {
                self.save_no_more(id);
            }
            (Pick::WebPage, Some(path)) => self.export_guide(ctx, path, replace),
            (Pick::AuditLog, Some(path)) => self.export_log(ctx, path, replace),
            (Pick::Picture, path) => self.use_picture(ctx, path),
            (Pick::Notes, Some(path)) => self.notes_folder = path,
            (Pick::Projects, Some(path)) => self.add_projects(ctx, &path),
            (Pick::Home, Some(path)) => {
                self.settings.home = Some(path);
                self.save_settings(ctx);
                self.look_for_projects(ctx);
            }
            (Pick::Team, Some(path)) => self.use_team(ctx, path),
            (Pick::Rules, Some(path)) => self.consider_rules(ctx, path),
            (Pick::Upload, Some(path)) => self.chose_upload(ctx, vec![path]),
            (Pick::Download, path) => self.start_download(ctx, path),
            (Pick::Program(_), path) => self.finish_looking(path),
            (_, None) => {}
        }
    }

    pub fn tell(&mut self, ctx: &Context, text: impl Into<String>) {
        let text = self.say_where(text.into());
        self.notice = Some(Notice { text, error: false, since: ctx.input(|i| i.time) });
    }

    /// News from a project that is not in front says which one it is about.
    fn say_where(&self, text: String) -> String {
        match self.name_behind() {
            Some(name) => format!("{name}: {text}"),
            None => text,
        }
    }

    pub fn fail(&mut self, ctx: &Context, mut text: String) {
        // Error numbers mean nothing to most people.
        if let Some(at) = text.find(" (os error ") {
            text.truncate(at);
        }
        let text = self.say_where(text);
        self.notice = Some(Notice { text, error: true, since: ctx.input(|i| i.time) });
    }

    pub fn save_settings(&mut self, ctx: &Context) {
        if let Err(e) = self.settings.save() {
            self.fail(ctx, e);
        }
        self.witness_settings();
    }

    // ---- Folders

    pub fn open_folder(&mut self, ctx: &Context, path: String) {
        self.job(ctx, move || Event::Folder { result: Machine::Local.folder(&path), machine: Machine::Local });
    }

    /// Open a folder. The project that is open already goes on in its own tab.
    pub fn enter(&mut self, ctx: &Context, machine: Machine, root: String) {
        let (board, card, plan) = (std::mem::take(&mut self.planning.next), self.planning.next_card.take(), self.planning.next_plan.take());
        match self.room_of(&machine, &root) {
            Some(room) if room != self.rooms.front() => self.go_to(ctx, room),
            known => {
                self.leave_desk();
                if known.is_none() && self.workspace.is_some() && self.rooms.has_place() {
                    self.add_room(ctx);
                }
                if self.settings.animations {
                    let name = root.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(&root).to_owned();
                    self.dial = Some(Dial { name, since: None });
                }
                self.settle_in(ctx, machine, root);
                self.remember_projects();
            }
        }
        if board {
            self.planning.next_card = card;
            self.show_board(ctx);
        }
        if let Some(wish) = plan {
            self.plan_with_agent(ctx, wish);
        }
        if let Some(id) = self.requests.next.take() {
            self.place_request(ctx, &id);
        }
    }

    /// Lay out a project in the place of the one that is in the window.
    pub fn settle_in(&mut self, ctx: &Context, machine: Machine, root: String) {
        if machine.is_local() {
            self.settings.remember(&root);
            // A new project changes what belongs to the ones around it.
            let new = self.memory_is_on() && self.settings.know(&root);
            self.learn(ctx, (!new).then(|| root.clone()));
            self.save_settings(ctx);
        }
        self.settings.show_files = true;
        if self.sessions.iter().any(|s| s.folder != root || s.host() != machine.host()) {
            self.end_sessions();
        }
        self.workspace = Some(Workspace::new(machine, root.clone()));
        self.forget_passwords();
        self.front();
        self.search_in(false);
        self.search.found.clear();
        self.search.before.clear();
        if self.workspace.as_ref().is_some_and(|w| w.machine.is_local()) {
            self.open_again(ctx, &root);
        }
        self.refresh(ctx);
        self.look_for_apps(ctx, false);
        self.open_kept_letters(ctx);
        self.look_at_board(ctx);
        self.look_at_git(ctx);
        self.keep_files_listed(ctx);
        self.look_at_chain(ctx);
    }

    /// Read the visible folders again.
    pub fn refresh(&mut self, ctx: &Context) {
        let Some(w) = &self.workspace else { return };
        for dir in w.expanded.clone() {
            self.list(ctx, dir);
        }
    }

    pub fn list(&mut self, ctx: &Context, dir: String) {
        let Some(machine) = self.workspace.as_ref().map(|w| w.machine.clone()) else { return };
        self.job(ctx, move || Event::Listed { result: machine.list(&dir), machine, dir });
    }

    pub fn toggle_folder(&mut self, ctx: &Context, dir: String) {
        let Some(w) = &mut self.workspace else { return };
        if !w.expanded.remove(&dir) {
            w.expanded.insert(dir.clone());
            self.list(ctx, dir);
        }
    }

    pub fn create(&mut self, ctx: &Context, parent: &str, name: &str, folder: bool) {
        let machine = self.workspace.as_ref().map_or(Machine::Local, |w| w.machine.clone());
        let path = machine.join(parent, name);
        self.job(ctx, move || {
            let result = if folder { machine.create_folder(&path) } else { machine.write(&path, b"", &Expect::New).map(drop) };
            Event::Created { path, folder, result }
        });
    }

    // ---- Documents

    pub fn doc(&mut self, id: u64) -> Option<&mut Document> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    pub fn active_doc(&mut self) -> Option<&mut Document> {
        self.active.and_then(|id| self.doc(id))
    }

    /// The lowest number that no other page without a name has.
    pub fn free_number(&self) -> usize {
        (1..).find(|n| !self.docs.iter().any(|d| d.path.is_none() && d.number == *n)).unwrap_or(1)
    }

    fn add(&mut self, mut doc: Document) {
        self.begin_page(&mut doc);
        doc.number = self.free_number();
        doc.jump = Some(0..0);
        doc.focus = true;
        self.leave_mirror();
        self.active = Some(doc.id);
        self.front();
        self.docs.push(doc);
        self.land();
        self.go_to_part();
    }

    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    /// Open a file from the current folder, or switch to it if it is open already.
    pub fn open(&mut self, ctx: &Context, path: String) {
        let machine = self.workspace.as_ref().map_or(Machine::Local, |w| w.machine.clone());
        self.open_on(ctx, machine, path);
    }

    /// Open a file of this computer, whatever the open folder is.
    pub fn open_here(&mut self, ctx: &Context, path: String) {
        self.open_on(ctx, Machine::Local, path);
    }

    /// Tables, maps and pictures are not opened as text, unless somebody wants a certain line of them.
    pub fn open_on(&mut self, ctx: &Context, machine: Machine, path: String) {
        // Whoever goes to a certain place in it has gone to its project already.
        if self.arrive.is_none() {
            self.go_where(ctx, &machine, &path);
        }
        if self.arrive.is_none() && self.showing(&machine, &path).is_none() && self.can_map(&machine, &path) {
            return self.open_map(ctx, maps::Source::File(path));
        }
        if machine.is_local() && self.arrive.is_none() && self.showing(&machine, &path).is_none() {
            if table::is_table(&path) {
                return self.open_table(ctx, path);
            }
            if crate::reader::is_picture(&path) {
                return self.job(ctx, move || {
                    let bytes = std::fs::read(&path).map_err(|e| e.to_string());
                    let result = bytes.and_then(|b| crate::reader::decode(&b));
                    Event::Picture { path, result }
                });
            }
        }
        self.read(ctx, machine, path, Purpose::Open);
    }

    pub fn read(&mut self, ctx: &Context, machine: Machine, path: String, purpose: Purpose) {
        if matches!(purpose, Purpose::Open)
            && let Some(id) = self.showing(&machine, &path)
        {
            return self.show(id);
        }
        // A server is only asked for the whole file if it is a different one now.
        let known = match purpose {
            Purpose::Refresh(id) if !machine.is_local() => self.doc(id).and_then(|d| d.stamp.clone()),
            _ => None,
        };
        self.job(ctx, move || {
            let same = known.filter(|k| machine.stamp(&path).as_ref() == Some(k));
            Event::Read { result: same.map_or_else(|| machine.read(&path), |stamp| Ok((Vec::new(), stamp))), machine, path, purpose }
        });
    }

    pub fn showing(&self, machine: &Machine, path: &str) -> Option<u64> {
        self.docs.iter().find(|d| d.machine.same(machine) && d.path.as_deref() == Some(path)).map(|d| d.id)
    }

    /// Bring a document to the front.
    pub fn show(&mut self, id: u64) {
        self.front();
        self.activate(id);
        self.land();
    }

    /// Whether documents are on show, and not something in place of them.
    pub fn page_shown(&self) -> bool {
        self.review.is_none() && !self.memory.shown && !self.exploring && !self.planning.shown && !self.guide.shown && !self.chain.shown && !self.overview.shown && !self.requests.shown && !self.repo.shown && !self.integrations.shown && !self.search.shown && !self.past.shown && !self.audit.shown && !self.data_shown()
    }

    /// Whether a table or a map is on show. Results and terminals have their place under these, too.
    pub fn data_shown(&self) -> bool {
        self.table.is_some() || self.map.is_some()
    }

    /// Close what lies over the documents, and go on typing.
    pub fn back(&mut self) {
        self.front();
        if let Some(doc) = self.active_doc() {
            doc.focus = true;
        }
    }

    /// Go back to the documents.
    pub fn front(&mut self) {
        self.review = None;
        self.planning.shown = false;
        self.guide.shown = false;
        self.chain.shown = false;
        self.repo.shown = false;
        self.search.shown = false;
        (self.table, self.map) = (None, None);
        // What happens in a project behind this one closes nothing that the user is looking at.
        if !self.rooms.is_behind() {
            self.hide_shared_pages();
        }
    }

    /// The pages that are not about one project.
    pub fn hide_shared_pages(&mut self) {
        self.memory.shown = false;
        self.exploring = false;
        self.hide_overview();
        self.hide_requests();
        self.integrations.shown = false;
        self.past.shown = false;
        self.audit.shown = false;
    }

    /// Open a file from anywhere on this computer, at a line counted from 0.
    pub fn open_at(&mut self, ctx: &Context, path: String, line: Option<usize>) {
        self.go_where(ctx, &Machine::Local, &path);
        self.arrive = line.map(|line| (path.clone(), line, 0..0));
        self.read(ctx, Machine::Local, path, Purpose::Open);
    }

    /// Open a file from the current folder and select something in one of its lines.
    pub fn open_to(&mut self, ctx: &Context, path: String, line: usize, cols: Range<usize>) {
        let machine = self.workspace.as_ref().map_or(Machine::Local, |w| w.machine.clone());
        self.open_there(ctx, machine, path, line, cols);
    }

    /// The same for a file that may belong to another project.
    pub fn open_there(&mut self, ctx: &Context, machine: Machine, path: String, line: usize, cols: Range<usize>) {
        self.go_where(ctx, &machine, &path);
        self.arrive = Some((path.clone(), line, cols));
        self.open_on(ctx, machine, path);
    }

    fn land(&mut self) {
        let Some((path, line, cols)) = self.arrive.take() else { return };
        if let Some(doc) = self.active_doc().filter(|d| d.path.as_ref() == Some(&path)) {
            let at = editing::char_of_line(&doc.text, line);
            doc.jump = Some(at + cols.start..at + cols.end);
        }
    }

    /// Make a document the current one and give it the keyboard.
    pub fn activate(&mut self, id: u64) {
        if self.beside == Some(id) && self.active != Some(id) {
            self.swap();
        } else if self.active != Some(id) {
            self.leave_mirror();
        }
        self.active = Some(id);
        if let Some(doc) = self.doc(id) {
            doc.focus = true;
            doc.jump = Some(doc.cursor.clone());
        }
    }

    fn finish_read(&mut self, ctx: &Context, machine: Machine, path: String, result: Result<(Vec<u8>, Stamp), String>, purpose: Purpose) {
        let replace = match purpose {
            Purpose::Open => {
                // It may have been requested twice, for example by a double click.
                if let Some(id) = self.showing(&machine, &path) {
                    return self.show(id);
                }
                None
            }
            Purpose::Refresh(id) => {
                let Some(doc) = self.docs.iter().find(|d| d.id == id) else { return };
                let same = result.as_ref().map_or(true, |(_, stamp)| doc.stamp.as_ref() == Some(stamp));
                if same || doc.dirty || doc.saving {
                    return;
                }
                Some(id)
            }
            Purpose::Reload(id) => Some(id),
        };
        let id = replace.unwrap_or_else(|| self.new_id());
        let loaded = result.and_then(|(bytes, stamp)| Document::load(id, machine, path.clone(), bytes, stamp));
        match (loaded, self.doc(id)) {
            (Ok(new), Some(old)) => {
                let (cursor, version, second, reading) = (old.cursor.clone(), old.version + 1, old.second, old.reading);
                *old = new;
                (old.version, old.second, old.reading) = (version, second, reading);
                old.jump = Some(cursor);
                self.tell(ctx, "Loaded the version on disk");
            }
            (Ok(new), None) => self.add(new),
            (Err(e), _) => self.fail(ctx, format!("Could not open {}: {e}", crate::document::file_name(&path))),
        }
    }

    /// Notice files that other programs changed while this window was in the background.
    pub fn check_files(&mut self, ctx: &Context) {
        let clean: Vec<_> = self
            .docs
            .iter()
            .filter(|d| !d.dirty && !d.saving)
            .filter_map(|d| Some((d.id, d.machine.clone(), d.path.clone()?)))
            .collect();
        for (id, machine, path) in clean {
            self.read(ctx, machine, path, Purpose::Refresh(id));
        }
        self.refresh(ctx);
        self.look_at_pictures();
        self.check_tables();
        self.check_maps();
        if self.exploring && self.explorer.renaming.is_none() {
            self.look_again(ctx, Which::Page);
        }
        self.look_at_git(ctx);
        self.keep_files_listed(ctx);
        self.look_at_guide(ctx);
        self.look_at_chain(ctx);
        self.look_for_projects(ctx);
        self.look_for_apps(ctx, false);
        self.learn_if_stale(ctx);
        self.look_at_log();
    }

    /// Load this document again if the file is different and nothing was typed.
    pub fn follow_disk(&mut self, ctx: &Context, id: u64) {
        if let Some((machine, path)) = self.doc(id).filter(|d| !d.dirty && !d.saving).and_then(|d| Some((d.machine.clone(), d.path.clone()?))) {
            self.read(ctx, machine, path, Purpose::Refresh(id));
        }
    }

    // ---- Saving

    pub fn save(&mut self, ctx: &Context, id: u64, overwrite: bool) {
        let Some(doc) = self.doc(id) else { return };
        if doc.path.is_none() {
            return self.save_as(id);
        }
        let expect = match &doc.stamp {
            Some(stamp) if !overwrite => Expect::Version(stamp.clone()),
            _ => Expect::Anything,
        };
        self.write(ctx, id, None, expect);
    }

    /// Ask where to save. A folder on a server is not one that the file picker can show.
    fn save_as(&mut self, id: u64) {
        let there = self.workspace.as_ref().filter(|w| !w.machine.is_local()).map(|w| (w.machine.clone(), w.root.clone()));
        let Some((machine, root)) = there else {
            self.pick = Some(Pick::SaveAs(id));
            return;
        };
        let Some(doc) = self.doc(id) else { return };
        let known = doc.path.clone().filter(|_| doc.machine.same(&machine));
        self.dialog = Some(Dialog::SaveThere { path: known.unwrap_or_else(|| machine.join(&root, "")), id });
    }

    pub fn save_there(&mut self, ctx: &Context, id: u64, path: String) {
        let Some(machine) = self.workspace.as_ref().map(|w| w.machine.clone()) else { return };
        self.write(ctx, id, Some((machine, path)), Expect::New);
        self.activate(id);
    }

    fn write(&mut self, ctx: &Context, id: u64, to: Option<(Machine, String)>, expect: Expect) {
        let Some(doc) = self.doc(id) else { return };
        if doc.saving {
            return;
        }
        let Some((machine, path)) = to.or_else(|| Some((doc.machine.clone(), doc.path.clone()?))) else { return };
        doc.saving = true;
        let (text, crlf, bytes) = (doc.text.clone(), doc.crlf, doc.encode_as(&path));
        let (base, form) = (doc.saved_text().to_owned(), (doc.crlf, doc.bom()));
        // Two notebooks are more than two texts, so nobody guesses there.
        let shared = !doc.is_notebook() && machine.is_local() && self.is_shared(&path) && matches!(expect, Expect::Version(_));
        self.job(ctx, move || {
            let result = machine.write(&path, &bytes, &expect);
            // In a shared project, it is probably someone from the team who was faster.
            let (result, both) = match result {
                Err(Fault::Changed) if shared => match save_together(&path, &base, &text, form) {
                    Ok((stamp, both)) => (Ok(stamp), Some(both)),
                    Err(fault) => (Err(fault), None),
                },
                result => (result, None),
            };
            Event::Saved { id, machine, path, text, crlf, both, written: bytes, result }
        });
    }

    /// Save this version beside the other one, under a name that says whose it is.
    pub fn keep_both(&mut self, ctx: &Context, id: u64) {
        let me = crate::project::safe_name(&self.my_name());
        let Some(doc) = self.doc(id).filter(|d| !d.saving) else { return };
        let Some(path) = doc.path.clone() else { return };
        doc.saving = true;
        let (text, crlf, bytes) = (doc.text.clone(), doc.crlf, doc.encode());
        self.job(ctx, move || {
            let name = crate::document::file_name(&path);
            let folder = &path[..path.len() - name.len()];
            let (stem, ending) = name.rfind('.').filter(|at| *at > 0).map_or((name, ""), |at| name.split_at(at));
            for n in 1.. {
                let number = if n == 1 { String::new() } else { format!(" {n}") };
                let path = format!("{folder}{stem} ({me}{number}){ending}");
                match Machine::Local.write(&path, &bytes, &Expect::New) {
                    Err(Fault::Exists) => {}
                    result => return Event::Saved { id, machine: Machine::Local, path, text, crlf, both: None, written: bytes, result },
                }
            }
            unreachable!("some number is free")
        });
    }

    fn finish_save(&mut self, ctx: &Context, id: u64, machine: Machine, path: String, (mut text, crlf, both): (String, bool, Option<String>), result: Result<Stamp, Fault>) {
        let company = if both.is_some() { Some(self.others_in(&path).iter().map(|p| p.name.as_str()).collect::<Vec<_>>()) } else { None };
        let company = company.map(|names| if names.is_empty() { "someone else".to_owned() } else { together(&names) });
        let warning = result.is_ok().then(|| self.warning(&path, &text)).flatten();
        let Some(doc) = self.doc(id) else { return };
        doc.saving = false;
        match result {
            Ok(stamp) => {
                if let Some(both) = both {
                    // Something may have been typed in the meantime.
                    let Some(new) = (if doc.text == text { Some(both.clone()) } else { merge(&text, &doc.text, &both) }) else {
                        // The next save finds out what to do.
                        self.quitting = false;
                        self.stay_in_project();
                        self.closing.remove(&id);
                        return;
                    };
                    let place = |at| crate::team::follow(&doc.text, &new, at);
                    doc.jump = Some(place(doc.cursor.start)..place(doc.cursor.end));
                    (doc.gentle, doc.text, text) = (true, new, both);
                    doc.version += 1;
                }
                if doc.path.as_ref() != Some(&path) || !doc.machine.same(&machine) {
                    doc.machine = machine;
                    doc.rename(path.clone());
                }
                doc.saved(text, crlf, stamp);
                let (title, dirty, local) = (doc.title(), doc.dirty, doc.machine.is_local());
                if local {
                    self.noticed(ctx, &path);
                    // It may be an app now, or none any more.
                    self.look_for_apps(ctx, false);
                }
                match (warning.filter(|_| local), company) {
                    (Some(warning), _) => self.tell(ctx, format!("Saved {title}. {warning}")),
                    (None, Some(who)) => self.tell(ctx, format!("Saved {title}, together with what {who} changed")),
                    (None, None) => self.tell(ctx, format!("Saved {title}")),
                }
                self.refresh(ctx);
                if self.closing.remove(&id) && !dirty {
                    self.remove(id);
                }
                if self.quitting {
                    self.save_all_and_quit(ctx);
                } else if self.is_leaving() {
                    self.save_all_and_leave(ctx);
                }
            }
            Err(fault) => {
                self.quitting = false;
                self.stay_in_project();
                self.closing.remove(&id);
                self.activate(id);
                match fault {
                    Fault::Changed => self.dialog = Some(Dialog::Conflict(id)),
                    Fault::Exists => self.fail(ctx, "A file with that name already exists".into()),
                    Fault::Other(e) => self.fail(ctx, format!("Could not save {}: {e}", crate::document::file_name(&path))),
                }
            }
        }
    }

    pub fn reload(&mut self, ctx: &Context, id: u64) {
        if let Some((machine, path)) = self.doc(id).and_then(|d| Some((d.machine.clone(), d.path.clone()?))) {
            self.read(ctx, machine, path, Purpose::Reload(id));
        }
    }

    // ---- Closing

    pub fn close(&mut self, id: u64) {
        match self.doc(id) {
            Some(doc) if doc.dirty || doc.saving => {
                self.activate(id);
                self.dialog = Some(Dialog::Close(id));
            }
            _ => self.remove(id),
        }
    }

    pub fn save_and_close(&mut self, ctx: &Context, id: u64) {
        self.closing.insert(id);
        self.save(ctx, id, false);
    }

    /// Close without asking.
    pub fn remove(&mut self, id: u64) {
        let Some(at) = self.docs.iter().position(|d| d.id == id) else { return };
        let doc = self.docs.remove(at);
        self.record(self.note(Sort::Files, if doc.dirty { "Closed a file without saving it" } else { "Closed a file" }).about(doc.path.clone().unwrap_or_else(|| doc.title())));
        self.caches.remove(&id);
        self.shown.remove(&id);
        // The page beside it takes all the room.
        let beside = self.beside.take_if(|b| *b == id || self.active == Some(id)).filter(|b| *b != id);
        if self.beside.is_none() {
            self.right = false;
        }
        if let Some(beside) = beside {
            self.activate(beside);
        } else if self.active == Some(id) {
            match self.docs.get(at.min(self.docs.len().saturating_sub(1))).map(|d| d.id) {
                Some(next) => self.activate(next),
                None => self.active = None,
            }
        }
    }

    /// Whether anything is not saved, in any project.
    pub fn has_unsaved(&self) -> bool {
        self.all_docs().any(|d| d.dirty || d.saving)
    }

    /// This document is gone, together with its project.
    pub fn forget_closing(&mut self, id: u64) {
        self.closing.remove(&id);
    }

    /// Save documents one at a time, then quit. Each finished save calls this again.
    pub fn save_all_and_quit(&mut self, ctx: &Context) {
        self.quitting = true;
        // The project in the window first, then the others.
        let next = self.all_docs().find(|d| d.dirty || d.saving).map(|d| d.id);
        match next.and_then(|id| Some((id, self.room_of_doc(id)?))) {
            Some((id, room)) => {
                self.go_to(ctx, room);
                self.activate(id);
                self.save(ctx, id, false);
            }
            None => self.quit(ctx),
        }
    }

    pub fn quit(&mut self, ctx: &Context) {
        self.may_quit = true;
        self.clear_desk();
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    // ---- Finding

    /// Bring the search results up to date with the document and the query.
    pub fn update_find(&mut self) {
        let (Some(find), Some(id)) = (&mut self.find, self.active) else { return };
        let Some(doc) = self.docs.iter().find(|d| d.id == id) else { return };
        let source = (id, doc.version, find.query.clone());
        if find.source.as_ref() == Some(&source) {
            return;
        }
        let edited = find.source.as_ref().is_some_and(|(i, _, q)| *i == id && *q == find.query);
        let finder = find.query.finder();
        find.hits = finder.as_ref().ok().and_then(|f| f.as_ref()).map_or(Vec::new(), |f| f.find(&doc.text));
        find.trouble = finder.err();
        find.source = Some(source);
        find.current = find.current.filter(|c| edited && *c < find.hits.len());
    }

    /// Go to the next or previous result, starting from the cursor.
    pub fn find_step(&mut self, forward: bool) {
        self.update_find();
        let Some(id) = self.active else { return };
        let (Some(find), Some(doc)) = (&mut self.find, self.docs.iter_mut().find(|d| d.id == id)) else { return };
        if find.hits.is_empty() {
            return;
        }
        let at: Range<usize> = doc.cursor.clone();
        let next = if forward {
            // Stay put if the cursor is at the start of a result that is not selected yet.
            let from = if at.is_empty() { at.start } else { at.start + 1 };
            find.hits.iter().position(|h| h.chars.start >= from).unwrap_or(0)
        } else {
            find.hits.iter().rposition(|h| h.chars.start < at.start).unwrap_or(find.hits.len() - 1)
        };
        find.current = Some(next);
        doc.cursor = find.hits[next].chars.clone();
        doc.jump = Some(doc.cursor.clone());
    }

    /// Replace the result that is selected and go on to the next one, or replace all of them.
    pub fn replace(&mut self, ctx: &Context, all: bool) {
        self.update_find();
        let Some(id) = self.active else { return };
        let (Some(find), Some(doc)) = (&self.find, self.docs.iter_mut().find(|d| d.id == id)) else { return };
        let (Some(with), Ok(Some(finder))) = (&find.with, find.query.finder()) else { return };
        if all {
            let (text, count) = finder.replace_all(&doc.text, with);
            if count > 0 {
                let line = editing::line_col(&doc.text, doc.cursor.start).0;
                let at = editing::char_of_line(&text, line);
                editor::change(ctx, doc, text, at..at);
            }
            return self.tell(ctx, format!("Replaced {}", search::number(count, "place")));
        }
        // Without one that is selected, show first what is going to change.
        if let Some(hit) = find.hits.iter().find(|h| h.chars == doc.cursor)
            && let Some(new) = finder.replacement(&doc.text, hit, with)
        {
            let mut text = doc.text.clone();
            text.replace_range(editing::byte_of(&text, hit.chars.start)..editing::byte_of(&text, hit.chars.end), &new);
            let at = hit.chars.start + new.chars().count();
            editor::change(ctx, doc, text, at..at);
        }
        self.find_step(true);
    }

    /// Look for every file of the project again.
    pub fn find_files(&mut self, ctx: &Context) {
        if let Some((machine, root)) = self.workspace.as_ref().map(|w| (w.machine.clone(), w.root.clone())) {
            self.job(ctx, move || Event::Indexed { files: machine.walk(&root).unwrap_or_default(), machine, root });
        }
    }

    // ---- Commands

    pub fn run(&mut self, ctx: &Context, command: Command) {
        self.witness_command(command);
        match command {
            Command::Commands => self.palette = Some(Palette::new(">")),
            Command::GoToFile => {
                self.palette = Some(Palette::new(""));
                self.find_files(ctx);
            }
            Command::GoToLine => self.palette = Some(Palette::new(":")),
            Command::NewProject => self.dialog = Some(Dialog::Project(Draft::default())),
            Command::OpenFolder => self.pick = Some(Pick::Folder),
            Command::OpenServer => self.offer_server(),
            Command::OpenFile => self.pick = Some(Pick::File),
            Command::NewFile => {
                let id = self.new_id();
                // It will probably be saved where the folder is.
                let machine = self.workspace.as_ref().map_or(Machine::Local, |w| w.machine.clone());
                self.add(Document::untitled(id, machine));
            }
            Command::Save => {
                if let Some(id) = self.active {
                    self.save(ctx, id, false);
                }
            }
            Command::SaveAs => {
                if let Some(id) = self.active {
                    self.save_as(id);
                }
            }
            Command::CloseTab if self.table.is_some() => self.table.into_iter().for_each(|id| self.close_table(id)),
            Command::CloseTab if self.map.is_some() => self.map.into_iter().for_each(|id| self.close_map(id)),
            // The first one closes what lies over the page.
            Command::CloseTab if !self.page_shown() => self.back(),
            Command::CloseTab => {
                if let Some(id) = self.active {
                    self.close(id);
                }
            }
            Command::NextTab | Command::PreviousTab if self.next_task(ctx, command == Command::PreviousTab) => {}
            Command::NextTab | Command::PreviousTab => {
                // Tables come after the documents, and maps after those.
                let tabs: Vec<u64> = self.docs.iter().map(|d| d.id).chain(self.tables.iter().map(|t| t.id)).chain(self.maps.iter().map(|m| m.id)).collect();
                if let Some(at) = tabs.iter().position(|id| Some(*id) == self.table.or(self.map).or(self.active)) {
                    let step = if command == Command::NextTab { 1 } else { tabs.len() - 1 };
                    match tabs[(at + step) % tabs.len()] {
                        id if self.tables.iter().any(|t| t.id == id) => self.show_table(id),
                        id if self.maps.iter().any(|m| m.id == id) => self.show_map(id),
                        id => self.show(id),
                    }
                }
            }
            Command::Find if self.exploring => self.explorer.focus = true,
            Command::Find if self.table.is_some() => self.table().into_iter().for_each(|t| t.focus = true),
            Command::Find | Command::Replace => {
                self.front();
                let Some(doc) = self.active_doc() else { return };
                let picked: String = doc.text.chars().skip(doc.cursor.start).take(doc.cursor.len()).collect();
                let find = self.find.get_or_insert_default();
                if !picked.is_empty() && !picked.contains('\n') {
                    find.query.text = picked;
                }
                find.focus = true;
                if command == Command::Replace {
                    find.with.get_or_insert_default();
                }
            }
            Command::ReplaceProject if self.workspace.is_none() => self.tell(ctx, "Open a folder first"),
            Command::SearchProject | Command::ReplaceProject => self.show_search(command == Command::ReplaceProject),
            Command::SearchEverywhere => {
                self.show_search(false);
                self.search_in(self.can_search_everywhere());
            }
            Command::Beside => self.toggle_beside(),
            Command::OtherPage => {
                self.swap();
                self.back();
            }
            Command::ToggleReopening => self.toggle_reopening(ctx),
            Command::ReadOrWrite => self.read_or_write(ctx),
            Command::ToggleReading => self.toggle_reading_first(ctx),
            Command::OfferNames => self.ask_at_cursor(ctx, Question::Names),
            Command::Explain => self.ask_at_cursor(ctx, Question::Explain),
            Command::Definition => self.ask_at_cursor(ctx, Question::Definition),
            Command::ShowUses => self.ask_at_cursor(ctx, Question::Uses),
            Command::TidyUp => self.ask_at_cursor(ctx, Question::Tidy),
            Command::RenameName => self.offer_renaming(ctx),
            Command::GoBack => self.go_back(ctx),
            Command::ShowProblems => self.help.listing ^= true,
            Command::NextProblem | Command::PreviousProblem => self.problem_step(ctx, command == Command::NextProblem),
            Command::SetUpHelp => self.offer_help(ctx),
            Command::ToggleHelp => self.toggle_help(ctx),
            Command::TakeBack if self.search.before.is_empty() => self.tell(ctx, "There is nothing to take back"),
            Command::TakeBack => self.take_back_replacement(ctx),
            Command::FindNext | Command::FindPrevious => self.find_step(command == Command::FindNext),
            Command::ToggleFiles => {
                self.settings.show_files ^= true;
                if self.settings.show_files && !room_for_both(ctx) {
                    self.settings.show_agents = false;
                }
                self.save_settings(ctx);
            }
            Command::SplitScreen if self.workspace.is_none() => self.tell(ctx, "Open a folder first"),
            Command::SplitScreen => self.toggle_split(ctx),
            Command::NextPane | Command::PreviousPane => self.next_pane(ctx, command == Command::PreviousPane),
            Command::ToggleAgents => {
                let show = !self.agents_shown(ctx);
                self.show_agents(ctx, show);
            }
            Command::ShowExplorer if self.exploring => self.back(),
            Command::ShowExplorer => self.show_explorer(ctx),
            Command::Deploy => self.offer_deploy(ctx),
            Command::Automate => self.automate(ctx),
            Command::ShareProject => self.offer_sharing(ctx),
            Command::TeamFolder => self.dialog = Some(Dialog::Team { name: self.my_name() }),
            Command::WhatLeft => {
                let journal = self.flow.journal().cloned();
                self.job(ctx, move || Event::Left(journal.map(|j| j.recent(300)).unwrap_or_default()));
            }
            Command::ConnectAgents => self.offer_agents(ctx),
            Command::ConnectServers => self.offer_servers(),
            Command::ConnectGithub => self.offer_github(),
            Command::ConnectModel => self.offer_models(),
            Command::ConnectFoundry => self.offer_foundry(),
            Command::ShowIntegrations if self.integrations.shown => self.back(),
            Command::ShowIntegrations => self.show_integrations(),
            Command::ShowOverview if self.overview.shown => self.back(),
            Command::ShowOverview => self.show_overview(ctx),
            Command::ShowRequests if self.requests.shown => self.back(),
            Command::ShowRequests => self.show_requests(ctx),
            Command::NewRequest => {
                self.show_requests(ctx);
                self.write_request();
            }
            Command::BringProjects => self.offer_projects(ctx, None, None),
            Command::ConnectPlan => self.connect_plan(ctx),
            Command::AgentsHere => self.toggle_agents_here(ctx),
            Command::UpdatePlans => self.update_plans(ctx, true),
            Command::SendChanges => self.offer_changes(ctx, None),
            Command::ShowGuide if self.guide.shown => self.back(),
            Command::ShowGuide => self.show_guide(ctx),
            Command::ShowApp if self.chain.shown => self.back(),
            Command::ShowApp => self.show_app(ctx),
            Command::ShowBoard if self.planning.shown => self.back(),
            Command::ShowBoard => self.show_board(ctx),
            Command::ShowGit if self.repo.shown => self.back(),
            Command::ShowGit => self.show_git(ctx),
            Command::ShowHistory if self.past.shown => self.back(),
            Command::ShowHistory => self.show_history(ctx, None),
            Command::ShowAuditLog if self.audit.shown => self.back(),
            Command::ShowAuditLog => self.show_log(ctx),
            Command::CopyProject => self.dialog = Some(Dialog::Project(repo::draft_from_github())),
            Command::Pull | Command::Push if !self.repo.shown || self.status().is_none() => {
                self.show_git(ctx);
            }
            Command::Pull => self.pull(ctx),
            Command::Push => self.push(ctx),
            Command::Upload => self.choose_upload(ctx, None),
            Command::Download => self.download_shown(ctx),
            Command::NewTask => self.offer_card(ctx, Kind::Task),
            Command::PlanProject => self.offer_plan(ctx),
            Command::ShowMemory if self.memory.shown => self.back(),
            Command::ShowMemory => self.show_memory(ctx),
            Command::AddProjects if self.memory_is_on() => self.pick = Some(Pick::Projects),
            Command::AddProjects => self.show_memory(ctx),
            Command::NewNote => self.offer_note(ctx, String::new(), String::new()),
            Command::FollowLink => self.follow_at_cursor(ctx),
            Command::RunStatement => self.run_statement(ctx),
            Command::RunFile => self.run_file(ctx),
            Command::RunChunk => self.run_chunk(ctx, None),
            Command::StopCode => self.stop_code(),
            Command::ShowTerminal | Command::NewTerminal => {
                if !self.page_shown() && !self.data_shown() && !self.split() {
                    self.front();
                }
                if command == Command::ShowTerminal { self.show_terminal(ctx) } else { self.new_terminal(ctx, None) }
            }
            Command::CloseTerminal => match self.results.terminal {
                Some(id) => self.close_terminal(id, false),
                None => self.tell(ctx, "There is no terminal on show"),
            },
            Command::ToggleVariables => {
                self.settings.show_variables ^= true;
                if self.settings.show_variables {
                    self.results.terminal = None;
                    self.results.shown = true;
                }
                self.save_settings(ctx);
            }
            Command::DebugFile => self.debug_or_continue(ctx),
            Command::StepOver => self.step(ctx, Step::Over),
            Command::StepInto => self.step(ctx, Step::Into),
            Command::StepOut => self.step(ctx, Step::Out),
            Command::ToggleBreakpoint | Command::PauseWhen => {
                self.front();
                let Some((id, line)) = self.active_doc().map(|d| (d.id, editing::line_col(&d.text, d.cursor.start).0)) else { return };
                let there = self.docs.iter().find(|d| d.id == id).is_some_and(|d| self.breakpoints(d).iter().any(|p| p.line == line));
                if command == Command::ToggleBreakpoint || !there {
                    self.toggle_breakpoint(ctx, id, line);
                }
                if command == Command::PauseWhen {
                    self.offer_condition(id, line);
                }
            }
            Command::ClearBreakpoints => self.clear_breakpoints(),
            Command::RestartSession => {
                if let Some(session) = self.results_language().and_then(|l| self.session(l)) {
                    session.restart();
                }
            }
            Command::ChooseProgram => match self.page_language().or(self.results.language) {
                Some(language) => self.find_programs(ctx, language, Vec::new()),
                None => self.tell(ctx, "Open an R or Python file first"),
            },
            Command::ToggleResults => {
                self.results.shown ^= true;
                self.results.focus = self.results.shown;
                if let Some(terminal) = self.terminal() {
                    terminal.focus = true;
                }
                if self.results.shown {
                    if !self.data_shown() && !self.split() {
                        self.front();
                    }
                } else if let Some(id) = self.active {
                    self.activate(id);
                }
            }
            Command::AskAgent => self.start_asking(ctx),
            Command::ReviewChanges => {
                // The current task first, then whichever is waiting.
                let current = self.agents.current;
                let waiting = self.agents.tasks.iter().filter(|t| t.waiting() > 0);
                // After that those of this project, then the ones of the others that are open.
                let next = waiting.map(|t| (t.id, self.elsewhere(t))).min_by_key(|(id, place)| (Some(*id) != current, place.is_some(), *place == Some(None)));
                let plans = !self.plans_here().is_empty();
                match next.filter(|(_, place)| place.is_none() || !plans) {
                    None if plans => self.show_board(ctx),
                    Some((id, place)) => {
                        if let Some(Some(room)) = place {
                            self.go_to(ctx, room);
                            self.agents.current = Some(id);
                        }
                        self.front();
                        self.review = Some(id);
                    }
                    None => self.tell(ctx, "There are no changes to review"),
                }
            }
            Command::LightAppearance | Command::DarkAppearance | Command::SystemAppearance => {
                self.settings.appearance = match command {
                    Command::LightAppearance => Appearance::Light,
                    Command::DarkAppearance => Appearance::Dark,
                    _ => Appearance::System,
                };
                self.settings.appearance.apply(ctx);
                self.save_settings(ctx);
            }
            Command::RefreshFiles => {
                self.refresh(ctx);
                if self.exploring {
                    self.look_again(ctx, Which::Page);
                }
            }
            Command::NextProject | Command::PreviousProject => self.go_along(ctx, command == Command::PreviousProject),
            Command::CloseFolder => self.close_project(ctx, self.rooms.front()),
            Command::LargerText | Command::SmallerText => {
                let step = if command == Command::LargerText { 1.0 } else { -1.0 };
                self.settings.font_size = (self.settings.font_size + step).clamp(8.0, 40.0);
                self.save_settings(ctx);
            }
            Command::ToggleAnimations => {
                self.settings.animations ^= true;
                self.tell(ctx, if self.settings.animations { "Animations are on" } else { "Animations are off" });
                self.save_settings(ctx);
            }
        }
    }

    /// Whether the agents are on screen. In a narrow window files go first.
    pub fn agents_shown(&self, ctx: &Context) -> bool {
        self.workspace.is_some() && self.settings.show_agents && (room_for_both(ctx) || !self.settings.show_files)
    }

    pub fn show_agents(&mut self, ctx: &Context, show: bool) {
        self.settings.show_agents = show;
        if show && !room_for_both(ctx) {
            self.settings.show_files = false;
        }
        self.save_settings(ctx);
    }

    pub fn shortcuts(&mut self, ctx: &Context) {
        // Ctrl+Enter means something else in a message box.
        let page = self.active_doc().map(|d| editor::id(d));
        let focused = ctx.memory(|m| m.focused());
        let elsewhere = self.palette.is_some() || focused.is_some_and(|id| Some(id) != page);
        // Programs in a terminal use most keys themselves, but never Cmd on a Mac.
        let terminal = focused.is_some() && focused == self.results.terminal.map(crate::terminal_view::id);
        // Every number is the tab of an open project, from wherever the keyboard is.
        if self.rooms.has_several() {
            const NUMBERS: [Key; 9] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
            // AltGr is Ctrl and Alt on Windows, and types brackets with these keys.
            if let Some(number) = NUMBERS.iter().position(|n| ctx.input_mut(|i| !i.modifiers.alt && i.consume_key(CTRL, *n))) {
                return self.go_to_number(ctx, number);
            }
        }
        for command in Command::ALL {
            let ours = |s: KeyboardShortcut| s.modifiers.shift && (s.modifiers.command || s.modifiers.ctrl) || s.logical_key == Key::Backtick || cfg!(target_os = "macos") && s.modifiers.command;
            // In the split screen the way out of the terminal is always the same.
            let leaves = self.split() && matches!(command, Command::NextPane | Command::PreviousPane);
            if terminal && !leaves && !command.shortcut().is_some_and(ours) {
                continue;
            }
            if elsewhere && matches!(command, Command::RunStatement | Command::RunChunk | Command::RunFile | Command::FollowLink) {
                continue;
            }
            // On the page with requests these keys go on to the next question, and run nothing in a file behind it.
            if self.requests.shown && matches!(command, Command::RunStatement | Command::RunChunk | Command::RunFile) {
                continue;
            }
            // Other pages have keys of their own.
            let about_code = matches!(command, Command::OfferNames | Command::Explain | Command::ShowUses | Command::Definition | Command::GoBack | Command::RenameName | Command::TidyUp);
            if about_code && (elsewhere || !self.page_shown()) {
                continue;
            }
            // While code is paused these work everywhere. Otherwise they are about the page.
            let steps = matches!(command, Command::DebugFile | Command::StepOver | Command::StepInto | Command::StepOut);
            if steps && self.paused().is_none() && !self.page_shown() || matches!(command, Command::ToggleBreakpoint | Command::PauseWhen) && !self.page_shown() {
                continue;
            }
            if command.shortcut().is_some_and(|s| ctx.input_mut(|i| i.consume_shortcut(&s))) {
                self.run(ctx, *command);
            }
        }
    }

    // ---- Palette

    /// What the palette offers for its current query, best match first.
    pub fn choices(&self) -> Vec<(String, Choice)> {
        const LIMIT: usize = 50;
        let Some(palette) = &self.palette else { return Vec::new() };
        if let Some(line) = palette.query.strip_prefix(':') {
            return match line.trim().parse::<usize>() {
                Ok(n) if n > 0 && self.active.is_some() => vec![(format!("Go to Line {n}"), Choice::Line(n))],
                _ => Vec::new(),
            };
        }
        let rank = |query: &str, all: &mut dyn Iterator<Item = (String, Choice)>| {
            let mut found: Vec<_> = all.filter_map(|(l, c)| Some((editing::fuzzy(query, &l)?, l, c))).collect();
            found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            found.into_iter().take(LIMIT).map(|(_, l, c)| (l, c)).collect()
        };
        // Without a folder there are no files to find, so go straight to commands.
        let commands = palette.query.strip_prefix('>').or(self.workspace.is_none().then_some(palette.query.as_str()));
        if let Some(query) = commands {
            // Offering the list from inside the list would go nowhere.
            let commands = Command::ALL.iter().filter(|c| **c != Command::Commands);
            let mut commands = commands.map(|c| (c.label().to_owned(), Choice::Run(*c)));
            return if query.trim().is_empty() { commands.collect() } else { rank(query, &mut commands) };
        }
        let files = self.workspace.iter().flat_map(|w| &w.files);
        let mut found: Vec<_> = rank(&palette.query, &mut files.map(|f| (f.clone(), Choice::File(f.clone()))));
        let query = palette.query.trim();
        if !query.is_empty() {
            found.push((format!("Find “{query}” in All Files"), Choice::Search(query.to_owned())));
        }
        found
    }

    pub fn choose(&mut self, ctx: &Context, choice: Choice) {
        self.palette = None;
        // Commands that do not move the focus themselves should leave it in the editor.
        if let Some(id) = self.active {
            self.activate(id);
        }
        match choice {
            Choice::Run(command) => {
                self.run(ctx, command);
                let elsewhere = self.agents.focus || self.results.focus || self.memory.focus || self.search.focus || self.find.as_ref().is_some_and(|f| f.focus);
                if let Some(doc) = self.active_doc().filter(|_| elsewhere) {
                    doc.focus = false;
                }
            }
            Choice::File(file) => {
                if let Some(path) = self.workspace.as_ref().map(|w| w.machine.join(&w.root, &file)) {
                    self.open(ctx, path);
                }
            }
            Choice::Search(text) => {
                self.show_search(false);
                self.search.query.text = text;
            }
            Choice::Line(n) => {
                if let Some(doc) = self.active_doc() {
                    let at = editing::char_of_line(&doc.text, n - 1);
                    doc.jump = Some(at..at);
                }
            }
        }
    }
}

/// Whether files and agents fit next to a page of a useful width.
fn room_for_both(ctx: &Context) -> bool {
    ctx.content_rect().width() >= 980.0
}
