//! One page about each epic: what it is for, what it does, what it leaves out, and what is still open.
//!
//! The page is written before the work starts. A plan is made from it, and an agent gets it with every task of
//! the epic. So it doesn't have to be told again, and doesn't make up what nobody has decided.
//! It is a Markdown file beside the others of the board, such as `board/FW-3-spec.md`.

use eframe::egui::Context;

use crate::app::{App, Event};
use crate::board::{self, Board, Item, Kind};
use crate::machine::{Expect, Fault};

/// What a specification answers.
pub const QUESTIONS: [&str; 4] = ["What is it for?", "What does it do?", "What does it leave out?", "What is still open?"];
/// About two printed pages, in bytes. Agents get no more than this with a task, and a longer one is not read by people either.
pub const LONGEST: usize = 6_000;

/// A page with only the questions, and what is known about the epic already.
pub fn blank(item: &Item) -> String {
    let mut out = format!("# {}\n", item.title);
    for (i, question) in QUESTIONS.iter().enumerate() {
        let known = if i == 0 { item.text.trim() } else { "" };
        out += &format!("\n## {question}\n\n{known}{}", if known.is_empty() { "" } else { "\n" });
    }
    out
}

/// The line below the first question that nobody has answered.
fn gap(text: &str) -> Option<usize> {
    let first = *unanswered(text).first()?;
    text.lines().position(|l| l.trim_start_matches('#').trim() == first).map(|i| i + 1)
}

/// A heading with its level, and what is below it up to the next one.
struct Section<'a> {
    level: usize,
    heading: &'a str,
    whole: String,
    empty: bool,
}

fn sections(text: &str) -> Vec<Section<'_>> {
    let mut out: Vec<Section> = Vec::new();
    let mut code = false;
    for line in text.lines() {
        code ^= line.trim_start().starts_with("```");
        let level = line.bytes().take_while(|b| *b == b'#').count();
        let heading = (!code && (1..=6).contains(&level)).then(|| line[level..].strip_prefix(' ')).flatten();
        if heading.is_some() || out.is_empty() {
            out.push(Section { level: heading.map_or(0, |_| level), heading: heading.unwrap_or("").trim(), whole: String::new(), empty: true });
        }
        let now = out.last_mut().expect("one was just added");
        now.whole += &format!("{line}\n");
        now.empty &= heading.is_some() || line.trim().is_empty();
    }
    out
}

/// Which sections say something, themselves or in a section below them.
fn say_something(all: &[Section]) -> Vec<bool> {
    let below = |i: usize| all[i + 1..].iter().take_while(move |s| s.level > all[i].level);
    (0..all.len()).map(|i| !all[i].empty || below(i).any(|s| !s.empty)).collect()
}

/// What the page says, without headings that have nothing below them. `None` if nobody has written anything yet.
pub fn written(text: &str) -> Option<String> {
    let all = sections(text);
    let keep = say_something(&all);
    // Everybody who gets this knows the title.
    let text: String = all.iter().zip(&keep).filter(|(s, keep)| **keep && !(s.empty && s.level == 1)).map(|(s, _)| s.whole.as_str()).collect();
    Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

/// The questions on the page that nobody has answered.
fn unanswered(text: &str) -> Vec<&'static str> {
    unanswered_of(text, &QUESTIONS)
}

/// Which of these headings are on a page and have nothing below them.
pub fn unanswered_of(text: &str, headings: &[&'static str]) -> Vec<&'static str> {
    let all = sections(text);
    let answered = say_something(&all);
    headings.iter().copied().filter(|q| all.iter().zip(&answered).any(|(s, answered)| !answered && s.heading == *q)).collect()
}

/// The first thing it says, for a look from far away.
pub fn purpose(text: &str) -> Option<String> {
    let text = written(text)?;
    let lines = text.lines().skip_while(|l| l.trim().is_empty() || l.starts_with('#')).take_while(|l| !l.trim().is_empty() && !l.starts_with('#'));
    let first = lines.map(|l| l.trim().trim_start_matches("- ")).collect::<Vec<_>>().join(" ").replace("**", "").replace('`', "");
    Some(first).filter(|t| !t.is_empty())
}

/// What an agent is told about an epic, below everything else.
pub fn for_agents(epic: &Item, page: Option<&str>) -> String {
    let file = format!("{}/{}{}.md", board::FOLDER, epic.key, board::SPEC);
    let Some((page, mut text)) = page.and_then(|p| Some((p, written(p)?))) else {
        return format!("\nThere is no specification of {} yet. You can propose one page with propose_file as {file}, with these headings: {}\n", epic.key, QUESTIONS.join(" "));
    };
    let long = text.len() > LONGEST;
    if long {
        let end = (0..=LONGEST).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
        let end = text[..end].rfind('\n').unwrap_or(end);
        text.truncate(end);
    }
    let mut out = format!("\nSpecification of {} {} ({file}):\n\n{text}\n", epic.key, epic.title);
    if long {
        out += &format!("\n… It goes on in {file}.\n");
    }
    let open = unanswered(page);
    if !open.is_empty() {
        out += &format!("\nNobody has answered this yet, so ask the user if it matters: {}\n", open.join(" "));
    }
    out
}

/// What an agent is told to do.
pub fn write_it(key: &str) -> String {
    format!("Use Chevron to write the specification of {key}: read it on the board, look at the code, ask me what you cannot find there, and then propose {}/{key}{}.md.", board::FOLDER, board::SPEC)
}

impl App {
    /// Open the page about an epic. The first time, it has only the questions.
    pub fn open_spec(&mut self, ctx: &Context, key: &str) {
        let Some(item) = self.planning.board.get(key).filter(|i| i.kind == Kind::Epic) else { return };
        let (folder, text) = (self.planning.folder.clone(), blank(item));
        let path = board::spec_file(&folder, key);
        self.dialog = None;
        self.job(ctx, move || {
            let result = folder.machine.write(&path, text.as_bytes(), &Expect::New);
            // A new one is ready to write on.
            let line = gap(&text).filter(|_| result.is_ok());
            Event::SpecMade { path, line, trouble: if let Err(Fault::Other(e)) = result { Some(e) } else { None } }
        });
    }

    pub fn finish_spec(&mut self, ctx: &Context, path: String, line: Option<usize>, trouble: Option<String>) {
        if let Some(why) = trouble {
            return self.fail(ctx, format!("The specification could not be created: {why}"));
        }
        self.look_at_board(ctx);
        if line.is_some() {
            self.write_next = Some(path.clone());
        }
        self.open_at(ctx, path, line);
    }

    /// The agent in this window that would get a question now.
    pub fn agent_at_hand(&self) -> Option<&'static str> {
        self.agents.connected.get(self.agents.chosen).map(|a| a.name())
    }

    /// Write something for an agent, for the user to read and send. Without one in the window, it can be pasted elsewhere.
    pub fn say_to_agent(&mut self, ctx: &Context, text: String) {
        if self.agent_at_hand().is_none() {
            ctx.copy_text(text);
            return self.tell(ctx, "Copied. Paste it where your agent works");
        }
        self.agents.current = None;
        self.agents.draft = text;
        self.agents.focus = true;
        self.settings.show_agents = true;
    }

    /// The epic that a page of the open project is the specification of.
    pub fn epic_of(&self, path: &str) -> Option<&Item> {
        let folder = &self.planning.folder;
        let name = folder.machine.relative(&folder.root, path).filter(|_| !folder.root.is_empty())?;
        let key = name.replace('\\', "/").strip_prefix("board/")?.strip_suffix(".md")?.strip_suffix(board::SPEC)?.to_owned();
        self.planning.board.get(&key)
    }
}

impl Board {
    pub fn spec(&self, key: &str) -> Option<&str> {
        self.specs.get(key).map(|(_, text)| text.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn epic(text: &str) -> Item {
        Item { key: "FW-3".into(), kind: Kind::Epic, title: "Report".into(), text: text.into(), ..Default::default() }
    }

    #[test]
    fn a_new_page_asks_and_says_nothing() {
        let page = blank(&epic(""));
        assert_eq!(page, "# Report\n\n## What is it for?\n\n\n## What does it do?\n\n\n## What does it leave out?\n\n\n## What is still open?\n\n");
        assert_eq!(gap(&page), Some(3));
        assert_eq!((written(&page), purpose(&page)), (None, None));
        assert!(for_agents(&epic(""), Some(&page)).starts_with("\nThere is no specification of FW-3 yet. You can propose one page with propose_file as board/FW-3-spec.md"));
        assert_eq!(for_agents(&epic(""), Some(&page)), for_agents(&epic(""), None));

        let page = blank(&epic("Clinics see\nthe week early.\n"));
        assert_eq!(written(&page).unwrap(), "## What is it for?\n\nClinics see\nthe week early.");
        assert_eq!(purpose(&page).unwrap(), "Clinics see the week early.");
        assert_eq!((page.lines().nth(7), gap(&page)), (Some("## What does it do?"), Some(8)));
    }

    #[test]
    fn agents_get_what_is_written_and_hear_what_is_open() {
        let page = "# Report\n\n## What is it for?\n\n## What does it do?\n\n### Every week\n\n- **One** page\n\n```r\n# no heading\n```\n\n## What does it leave out?\nForecasts.\n\n## What is still open?\n\n## Mine\n";
        let text = written(page).unwrap();
        assert_eq!(text, "## What does it do?\n\n### Every week\n\n- **One** page\n\n```r\n# no heading\n```\n\n## What does it leave out?\nForecasts.");
        assert_eq!(purpose(page).unwrap(), "One page");
        let told = for_agents(&epic(""), Some(page));
        assert!(told.starts_with("\nSpecification of FW-3 Report (board/FW-3-spec.md):\n\n## What does it do?"), "{told}");
        assert!(told.ends_with("ask the user if it matters: What is it for? What is still open?\n"), "{told}");
    }

    #[test]
    fn a_long_page_is_cut_at_the_end_of_a_line() {
        let page = format!("## What is it for?\n{}", "Every Monday, for läkare.\n".repeat(400));
        let told = for_agents(&epic(""), Some(&page));
        assert!(told.len() < LONGEST + 300 && told.ends_with("Every Monday, for läkare.\n\n… It goes on in board/FW-3-spec.md.\n"), "{}", &told[told.len() - 200..]);
    }

    #[test]
    fn pages_without_headings_count_as_well() {
        assert_eq!(written("\nJust a thought.\n").unwrap(), "Just a thought.");
        assert_eq!(purpose("Just a `thought`.\n\nMore.").unwrap(), "Just a thought.");
        assert_eq!((written(""), written("# Only a title\n")), (None, None));
    }
}
