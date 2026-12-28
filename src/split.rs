//! The split screen: code, a terminal and the agents, each with a place and tabs of its own that stay.

use eframe::egui::{Context, FocusDirection};

use crate::agent::{Task, Who};
use crate::agent_view::ask_id;
use crate::app::App;
use crate::memory::same_path;
use crate::results::prompt_id;

/// The parts of the window that the keyboard can be in.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pane {
    Page,
    Below,
    Agents,
}

impl App {
    /// Whether the window is split. Without a project there is nothing to put beside each other.
    pub fn split(&self) -> bool {
        self.settings.split && self.workspace.is_some()
    }

    pub fn toggle_split(&mut self, ctx: &Context) {
        self.settings.split ^= true;
        if self.split() {
            // It was asked for just now, so nothing stays hidden from before.
            self.results.laid = false;
            self.show_agents(ctx, true);
            self.lay_split(ctx);
        }
        // A click on the button took the keyboard away from the page.
        if let Some(id) = self.active.filter(|_| self.pane(ctx) == Pane::Page && self.page_shown()) {
            self.activate(id);
        }
        self.save_settings(ctx);
    }

    /// Every project gets its terminal once, when it is first seen in the split screen. What the user hides after that
    /// stays hidden.
    pub fn lay_split(&mut self, ctx: &Context) {
        let Some(project) = self.workspace.as_ref().filter(|_| self.split() && !self.results.laid) else { return };
        // The only project leaves its terminals in the window when it is closed. Those are about another folder.
        let local = project.machine.is_local();
        let mut here: Vec<u64> = self.terminals.iter().filter(|t| !local || t.start.folder.as_ref().is_some_and(|f| same_path(f, &project.root))).map(|t| t.id).collect();
        // The one that the user is looking at stays.
        here.sort_by_key(|id| self.results.terminal == Some(*id));
        (self.results.laid, self.results.shown) = (true, true);
        let before = self.results.terminal;
        let results = self.sessions.iter().any(|s| !s.runs.is_empty());
        if let Some(id) = here.last() {
            self.results.terminal = if results { before } else { Some(*id) };
        } else if local && self.usual_shell().is_some() {
            // One on a server may ask for a password, so it waits until the user wants it.
            self.new_terminal(ctx, None);
            // Nobody has asked for the keyboard to go there.
            if let Some(terminal) = self.terminal() {
                terminal.focus = false;
            }
            if results {
                self.results.terminal = before;
            }
        }
    }

    /// Whether the panel under the page is there. In the split screen it stays, whatever page is open.
    pub fn results_shown(&self) -> bool {
        // The research of a scientific app says something there while its page is open.
        let page = self.page_shown() || self.table.is_some() || self.chain.shown;
        self.results.shown && (self.split() || page && (self.workspace.is_some() || !self.docs.is_empty() || self.results.terminal.is_some()))
    }

    /// Whether there is somebody to write to in the column with agents.
    pub fn can_ask(&self) -> bool {
        match self.agents.current.and_then(|id| self.agents.tasks.iter().find(|t| t.id == id)).map(|t| &t.who) {
            None | Some(Who::Inside(_)) => !self.agents.connected.is_empty(),
            Some(Who::Elsewhere(_)) => true,
            Some(Who::Outside(_)) => false,
        }
    }

    // ---- The tabs of the agents

    /// The conversations with a tab. Those of other open projects have theirs there.
    pub fn task_tabs(&self) -> Vec<&Task> {
        let has_tab = |t: &&Task| {
            self.agents.current == Some(t.id)
                || match self.elsewhere(t) {
                    None => !t.put_away || t.is_open(),
                    // No other tab would say that this one waits.
                    Some(None) => t.asks || t.waiting() > 0,
                    Some(Some(_)) => false,
                }
        };
        self.agents.tasks.iter().filter(has_tab).collect()
    }

    /// Bring a conversation to the front, with its project if that is open. `None` begins a new one.
    pub fn go_to_task(&mut self, ctx: &Context, id: Option<u64>) {
        let Some(task) = id.and_then(|id| self.agents.tasks.iter().find(|t| t.id == id)) else {
            (self.agents.current, self.agents.focus) = (None, true);
            return;
        };
        let id = task.id;
        if let Some(Some(room)) = self.elsewhere(task) {
            self.go_to(ctx, room);
        }
        self.agents.current = Some(id);
        if let Some(task) = self.agents.task(id) {
            task.put_away = false;
        }
        // Keep showing the changes that belong to the conversation.
        self.review = self.review.map(|_| id);
    }

    /// Take away the tab of a conversation that is over. It stays in the list.
    pub fn put_away(&mut self, ctx: &Context, id: u64) {
        let tabs: Vec<u64> = self.task_tabs().iter().map(|t| t.id).collect();
        let Some(at) = tabs.iter().position(|t| *t == id) else { return };
        let Some(task) = self.agents.task(id).filter(|t| !t.is_open()) else { return };
        task.put_away = true;
        if self.agents.current == Some(id) {
            let next = tabs.get(at + 1).or(at.checked_sub(1).and_then(|at| tabs.get(at)));
            self.agents.current = None;
            if let Some(next) = next {
                self.go_to_task(ctx, Some(*next));
            }
        }
    }

    // ---- The keyboard

    fn pane(&self, ctx: &Context) -> Pane {
        match ctx.memory(|m| m.focused()) {
            Some(id) if id == ask_id() => Pane::Agents,
            Some(id) if id == prompt_id() || self.results.terminal.map(crate::terminal_view::id) == Some(id) => Pane::Below,
            _ => Pane::Page,
        }
    }

    /// Move the keyboard to the next part of the window that is on screen.
    pub fn next_pane(&mut self, ctx: &Context, back: bool) {
        let mut all = vec![Pane::Page];
        if self.results_shown() && (self.results.terminal.is_some() || self.results_language().is_some()) {
            all.push(Pane::Below);
        }
        if self.agents_shown(ctx) && self.can_ask() {
            all.push(Pane::Agents);
        }
        let here = self.pane(ctx);
        let at = all.iter().position(|p| *p == here).unwrap_or(0);
        match all[(at + if back { all.len() - 1 } else { 1 }) % all.len()] {
            Pane::Agents => self.agents.focus = true,
            Pane::Below => match self.terminal() {
                Some(terminal) => terminal.focus = true,
                None => self.results.focus = true,
            },
            Pane::Page => {
                ctx.memory_mut(|m| m.stop_text_input());
                if let Some(id) = self.active.filter(|_| self.page_shown()) {
                    self.activate(id);
                }
            }
        }
    }

    /// While the user writes to an agent, the keys for tabs are about conversations.
    pub fn next_task(&mut self, ctx: &Context, back: bool) -> bool {
        if !self.split() || self.pane(ctx) != Pane::Agents {
            return false;
        }
        let tabs: Vec<u64> = self.task_tabs().iter().map(|t| t.id).collect();
        // The new one comes last, as on screen, if there is an agent for it.
        let at = self.agents.current.and_then(|id| tabs.iter().position(|t| *t == id)).unwrap_or(tabs.len());
        let count = tabs.len() + usize::from(!self.agents.connected.is_empty());
        let next = (at + if back { count - 1 } else { 1 }) % count;
        self.go_to_task(ctx, tabs.get(next).copied());
        self.agents.focus = true;
        // The key with Tab in it would move the keyboard on as well.
        ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        true
    }
}
