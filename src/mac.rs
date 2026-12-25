//! What Chevron has to do itself to be at home on a Mac: find the user's programs, and ask before it quits.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// How long the user's shell may take to start. Without an answer the usual folders have to do.
const PATIENCE: Duration = Duration::from_secs(4);
/// Shells greet people, so the answer needs something around it.
const MARK: &str = "=chevron=";

/// The Finder starts programs with a short search path, on which R, Python and agents are missing. The user's shell
/// knows the whole one. A terminal has passed it on already.
///
/// Call this before anything else runs, because it changes the variables of this program.
pub fn find_programs() {
    if std::env::var_os("TERM").is_some() {
        return;
    }
    let shell = std::env::var("SHELL").ok().filter(|s| Path::new(s).is_file()).unwrap_or_else(|| "/bin/zsh".into());
    let asked = ask(&shell, PATIENCE).unwrap_or_default();
    let now = std::env::var_os("PATH").unwrap_or_default();
    let path = together(&asked, &now, &crate::places::home());
    // SAFETY: `main` calls this before it starts anything that could look at the variables at the same time.
    unsafe {
        std::env::set_var("PATH", path);
        // Terminals set this, too. Without it R does not read letters such as "é".
        if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|name| std::env::var_os(name).is_none_or(|v| v.is_empty())) {
            std::env::set_var("LANG", "en_US.UTF-8");
        }
    }
}

/// The search path that a shell has once it has read all its settings.
fn ask(shell: &str, patience: Duration) -> Option<String> {
    let mut child = Command::new(shell)
        .args(["-i", "-l", "-c", &format!("printf '%s' \"{MARK}$PATH{MARK}\"")])
        .current_dir(crate::places::home())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = child.stdout.take()?;
    let (send, answer) = mpsc::channel();
    // Something that the shell leaves running may keep the output open, so this stops at the second mark.
    std::thread::spawn(move || {
        let (mut all, mut part) = (Vec::new(), [0; 4096]);
        while let Ok(n @ 1..) = output.read(&mut part) {
            all.extend_from_slice(&part[..n]);
            if let Some(path) = between(&String::from_utf8_lossy(&all)) {
                _ = send.send(path);
                return;
            }
        }
    });
    let path = answer.recv_timeout(patience).ok();
    _ = child.kill();
    _ = child.wait();
    path
}

fn between(text: &str) -> Option<String> {
    let (_, rest) = text.split_once(MARK)?;
    Some(rest.split_once(MARK)?.0.to_owned())
}

/// What the shell says goes first, then what was there, and then where programs usually are. Each folder counts once.
fn together(asked: &str, now: &std::ffi::OsStr, home: &Path) -> OsString {
    let usual = ["/opt/homebrew/bin".into(), "/usr/local/bin".into(), home.join(".local/bin")];
    let mut all: Vec<PathBuf> = Vec::new();
    for folder in std::env::split_paths(asked).chain(std::env::split_paths(now)).chain(usual) {
        if folder.is_absolute() && !all.contains(&folder) {
            all.push(folder);
        }
    }
    std::env::join_paths(all).unwrap_or_else(|_| now.to_owned())
}

/// Quit in the menu ends a program at once. Let it close the window instead, which asks about work that is not saved
/// and about terminals that are busy.
pub fn ask_before_quitting() {
    use objc2::{MainThreadMarker, sel};
    let Some(main) = MainThreadMarker::new() else { return };
    let app = objc2_app_kit::NSApplication::sharedApplication(main);
    let menu = app.mainMenu().and_then(|all| all.itemAtIndex(0)).and_then(|first| first.submenu());
    let (Some(menu), Some(window)) = (menu, app.windows().firstObject()) else { return };
    for item in menu.itemArray().iter().filter(|i| i.action() == Some(sel!(terminate:))) {
        // SAFETY: every window understands `performClose:`, and this one stays until the program ends.
        unsafe {
            item.setTarget(Some(&window));
            item.setAction(Some(sel!(performClose:)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_found_among_greetings() {
        assert_eq!(between("Welcome!\n=chevron=/a:/b c=chevron=bye").as_deref(), Some("/a:/b c"));
        assert_eq!(between("=chevron=/a:/b"), None, "the rest is still on its way");
        assert_eq!(between("command not found"), None);
    }

    #[test]
    fn each_folder_counts_once_and_the_shell_goes_first() {
        let path = |asked: &str| together(asked, "/usr/bin:/bin".as_ref(), Path::new("/Users/sam")).into_string().unwrap();
        assert_eq!(path("/opt/R/bin:/usr/bin:relative::/opt/R/bin"), "/opt/R/bin:/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin:/Users/sam/.local/bin");
        assert_eq!(path(""), "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin:/Users/sam/.local/bin", "the shell did not answer");
    }

    #[test]
    fn a_shell_answers_and_one_that_hangs_is_left_behind() {
        assert!(ask("/bin/sh", PATIENCE).unwrap().contains("/usr/bin"));
        let start = std::time::Instant::now();
        // It takes these words for files and waits for none of them, so it ends without an answer.
        assert_eq!(ask("/bin/cat", PATIENCE), None);
        assert_eq!(ask("/nowhere/shell", PATIENCE), None);
        assert!(start.elapsed() < PATIENCE);
    }
}
