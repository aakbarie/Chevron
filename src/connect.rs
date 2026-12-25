//! Makes Chevron known to agents that the user starts elsewhere, in a terminal or in another editor.
//!
//! Each of them has its own list of servers for the Model Context Protocol, and its own command to change it.
//! Chevron runs that command when the user asks for it, and only reads the list by itself.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::machine::hidden;
use crate::memory::same_path;

/// What Chevron is called in those lists.
const NAME: &str = "chevron";
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Client {
    Claude,
    Codex,
    Copilot,
    Code,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Link {
    pub client: Client,
    /// Where it is on this computer.
    pub program: Option<PathBuf>,
    pub state: State,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Off,
    On,
    /// It would start another copy of Chevron, which may be gone.
    Other,
}

/// What there is to know about a computer for this.
#[derive(Clone)]
pub struct Computer {
    pub home: PathBuf,
    /// Folders with programs.
    pub path: Vec<PathBuf>,
    pub var: fn(&str) -> Option<PathBuf>,
    /// The program that agents should start.
    pub chevron: PathBuf,
    pub run: fn(&Path, &[String]) -> Result<(), String>,
}

impl Computer {
    pub fn this() -> Option<Self> {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let mut path: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        if cfg!(target_os = "macos") {
            // VS Code is only on the search path if the user asked for that.
            path.push("/Applications/Visual Studio Code.app/Contents/Resources/app/bin".into());
        }
        Some(Self { home: crate::places::home(), path, var, chevron: std::env::current_exe().ok()?, run })
    }

    pub fn links(&self) -> Vec<Link> {
        Client::ALL.into_iter().map(|c| Link { client: c, program: c.program(self), state: c.state(self) }).collect()
    }

    pub fn program(&self, client: Client) -> Option<PathBuf> {
        client.program(self)
    }

    /// The names of all servers that an agent has in its list.
    pub fn servers(&self, client: Client) -> Vec<String> {
        let text = fs::read_to_string(client.list(self)).unwrap_or_default();
        let all: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
        all["mcpServers"].as_object().map(|s| s.keys().cloned().collect()).unwrap_or_default()
    }

    /// Add Chevron to the list of an agent.
    pub fn connect(&self, client: Client) -> Result<(), String> {
        let program = client.program(self).ok_or_else(|| format!("{} was not found on this computer.", client.name()))?;
        // A line for another copy has to go first. If that fails, adding will say why.
        if client.state(self) == State::Other
            && let Some(remove) = client.remove()
        {
            _ = (self.run)(&program, &remove);
        }
        (self.run)(&program, &client.add(&self.chevron))?;
        if client.state(self) == State::On { Ok(()) } else { Err(format!("{} did not say why, but Chevron is not in its list.", client.name())) }
    }

    pub fn disconnect(&self, client: Client) -> Result<(), String> {
        let program = client.program(self).ok_or_else(|| format!("{} was not found on this computer.", client.name()))?;
        let remove = client.remove().ok_or("Take Chevron out of the list in VS Code: run the command “MCP: List Servers” there.")?;
        (self.run)(&program, &remove)
    }
}

impl Client {
    pub const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Copilot, Self::Code];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Copilot => "GitHub Copilot",
            Self::Code => "Copilot in VS Code",
        }
    }

    /// The command as people type it.
    pub fn command(self, chevron: &Path) -> String {
        let quoted = |a: String| if a.contains(' ') { format!("\"{a}\"") } else { a };
        let program = match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Copilot => "copilot",
            // Every shell wants the quotes inside this one in another way.
            Self::Code => return format!("code --add-mcp, with the address of {}", chevron.display()),
        };
        [program.to_owned()].into_iter().chain(self.add(chevron)).map(quoted).collect::<Vec<_>>().join(" ")
    }

    fn add(self, chevron: &Path) -> Vec<String> {
        let chevron = chevron.to_string_lossy();
        let words: &[&str] = match self {
            Self::Claude => &["mcp", "add", "--scope", "user", NAME, "--", &chevron, "mcp"],
            Self::Codex | Self::Copilot => &["mcp", "add", NAME, "--", &chevron, "mcp"],
            // It starts servers in the user's own folder, so it has to say which project is open.
            Self::Code => return vec!["--add-mcp".into(), json!({ "name": NAME, "command": chevron, "args": ["mcp", "${workspaceFolder}"] }).to_string()],
        };
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    fn remove(self) -> Option<Vec<String>> {
        let words: &[&str] = match self {
            Self::Claude => &["mcp", "remove", "--scope", "user", NAME],
            Self::Codex | Self::Copilot => &["mcp", "remove", NAME],
            Self::Code => return None,
        };
        Some(words.iter().map(|w| (*w).to_owned()).collect())
    }

    fn program(self, on: &Computer) -> Option<PathBuf> {
        let name = |stem: &str| if cfg!(windows) { format!("{stem}.exe") } else { stem.to_owned() };
        let mut places: Vec<PathBuf> = Vec::new();
        let on_path = |stem: &str| on.path.iter().map(|f| f.join(name(stem))).collect::<Vec<_>>();
        let local = (on.var)("LOCALAPPDATA");
        match self {
            Self::Claude => {
                places.extend(on_path("claude"));
                places.push(on.home.join(".local/bin").join(name("claude")));
                places.extend(newest_extension(&on.home, "anthropic.claude-code-").map(|f| f.join("resources/native-binary").join(name("claude"))));
            }
            Self::Codex => {
                places.extend(on_path("codex"));
                // Installed with npm, it is a script on Windows.
                places.extend(on.path.iter().filter(|_| cfg!(windows)).map(|f| f.join("codex.cmd")));
            }
            Self::Copilot => {
                places.extend(on_path("copilot"));
                places.extend(local.map(|l| l.join("GitHubCopilotCLI").join(name("copilot"))));
            }
            Self::Code => {
                // The script on the PATH lies in a folder beside the program.
                let script = if cfg!(windows) { "code.cmd" } else { "code" };
                places.extend(on.path.iter().map(|f| f.join(script)));
                places.extend(local.map(|l| l.join("Programs/Microsoft VS Code/bin").join(script)));
            }
        }
        places.into_iter().find(|p| p.is_absolute() && fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0))
    }

    /// The file with its list of servers.
    fn list(self, on: &Computer) -> PathBuf {
        let own = |var: &str, folder: &str| (on.var)(var).unwrap_or_else(|| on.home.join(folder));
        match self {
            Self::Claude => (on.var)("CLAUDE_CONFIG_DIR").unwrap_or_else(|| on.home.clone()).join(".claude.json"),
            Self::Codex => own("CODEX_HOME", ".codex").join("config.toml"),
            Self::Copilot => own("COPILOT_HOME", ".copilot").join("mcp-config.json"),
            Self::Code if cfg!(windows) => own("APPDATA", "AppData/Roaming").join("Code/User/mcp.json"),
            Self::Code if cfg!(target_os = "macos") => on.home.join("Library/Application Support/Code/User/mcp.json"),
            Self::Code => own("XDG_CONFIG_HOME", ".config").join("Code/User/mcp.json"),
        }
    }

    fn state(self, on: &Computer) -> State {
        let text = fs::read_to_string(self.list(on)).unwrap_or_default();
        let started = match self {
            Self::Codex => in_toml(&text),
            _ => {
                let all: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
                let servers = &all[if self == Self::Code { "servers" } else { "mcpServers" }];
                servers[NAME].is_object().then(|| servers[NAME]["command"].as_str().unwrap_or_default().to_owned())
            }
        };
        match started {
            None => State::Off,
            Some(program) if same_path(&program, &on.chevron.to_string_lossy()) => State::On,
            Some(_) => State::Other,
        }
    }
}

/// The program behind `[mcp_servers.chevron]`.
fn in_toml(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|l| l.strip_prefix("[mcp_servers.").and_then(|l| l.strip_suffix(']')).is_some_and(|n| n.trim_matches(['"', '\'']) == NAME))?;
    let value = lines.take_while(|l| !l.starts_with('[')).find_map(|l| l.strip_prefix("command")?.trim_start().strip_prefix('='));
    let value = value.unwrap_or_default().trim();
    let plain = value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')).map(str::to_owned);
    Some(plain.or_else(|| serde_json::from_str(value).ok()).unwrap_or_default())
}

/// The latest version of a VS Code extension, whose folder ends in its version.
fn newest_extension(home: &Path, start: &str) -> Option<PathBuf> {
    let folders = fs::read_dir(home.join(".vscode/extensions")).ok()?.flatten();
    let version = |name: &str| -> Option<Vec<u32>> { name.strip_prefix(start)?.split('-').next()?.split('.').map(|n| n.parse().ok()).collect() };
    folders.filter_map(|f| Some((version(&f.file_name().to_string_lossy())?, f.path()))).max().map(|(_, path)| path)
}

/// What `code.cmd` would start: a program and a script for it. It loses the quotes inside of arguments, so it
/// cannot be used itself.
fn behind(script: &Path) -> Option<(PathBuf, PathBuf)> {
    let folder = script.parent().filter(|_| script.ends_with("code.cmd"))?;
    let text = fs::read_to_string(script).ok()?;
    let mut paths = text.split('"').filter_map(|part| part.strip_prefix("%~dp0")).map(|p| folder.join(p));
    Some((paths.next()?, paths.next()?))
}

/// Run a command to its end, without a window. What it says only matters if it fails.
fn run(program: &Path, arguments: &[String]) -> Result<(), String> {
    let name = program.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut command = match behind(program) {
        Some((program, script)) => {
            let mut command = Command::new(program);
            command.arg(script).env("ELECTRON_RUN_AS_NODE", "1").env_remove("VSCODE_DEV");
            command
        }
        None => Command::new(program),
    };
    // Its own folder has nothing in it that could change what the command does.
    command.args(arguments).current_dir(program.parent().unwrap_or(Path::new("."))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = hidden(&mut command).spawn().map_err(|e| format!("{name} could not be started: {e}"))?;
    let start = Instant::now();
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if start.elapsed() > PATIENCE {
            _ = child.kill();
            return Err(format!("{name} did not answer within a minute."));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let said = [output.stderr, output.stdout].map(|b| String::from_utf8_lossy(&b).trim().to_owned());
    let said = said.into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| format!("{name} failed without saying why."));
    Err(said.chars().take(400).collect())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    fn claude() -> &'static str {
        if cfg!(windows) { ".local/bin/claude.exe" } else { ".local/bin/claude" }
    }

    /// A computer with nothing but Claude Code on it, which is a pretend one that only changes its list.
    pub fn made_up(dir: &TempDir) -> Computer {
        let home = dir.0.join("home");
        fs::create_dir_all(home.join(".local/bin")).unwrap();
        fs::write(home.join(claude()), "pretend").unwrap();
        fn run(program: &Path, arguments: &[String]) -> Result<(), String> {
            let list = program.ancestors().nth(3).unwrap().join(".claude.json");
            let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
            match words[..] {
                ["mcp", "add", "--scope", "user", name, "--", command, "mcp"] if !list.exists() => {
                    fs::write(list, json!({ "mcpServers": { name: { "command": command, "args": ["mcp"] } } }).to_string()).unwrap();
                    Ok(())
                }
                ["mcp", "add", ..] => Err("MCP server chevron already exists in user config".into()),
                ["mcp", "remove", "--scope", "user", "chevron"] => fs::remove_file(list).map_err(|e| e.to_string()),
                _ => panic!("{words:?}"),
            }
        }
        Computer { home, path: vec![], var: |_| None, chevron: dir.0.join("my apps").join("chevron.exe"), run }
    }

    #[test]
    fn chevron_is_added_to_the_list_of_an_agent_and_taken_out_again() {
        let dir = TempDir::new();
        let mut on = made_up(&dir);
        let state = |on: &Computer| on.links()[0].state;
        assert_eq!(on.links().iter().map(|l| l.program.is_some()).collect::<Vec<_>>(), [true, false, false, false]);
        assert_eq!(state(&on), State::Off);
        on.connect(Client::Claude).unwrap();
        assert_eq!(state(&on), State::On);
        // Another copy of Chevron takes over.
        on.chevron = dir.0.join("new").join("chevron.exe");
        assert_eq!(state(&on), State::Other);
        on.connect(Client::Claude).unwrap();
        assert_eq!(state(&on), State::On);
        on.disconnect(Client::Claude).unwrap();
        assert_eq!(state(&on), State::Off);
        assert_eq!(on.connect(Client::Codex).unwrap_err(), "Codex was not found on this computer.");
    }

    #[test]
    fn lists_are_read_the_way_each_agent_writes_them() {
        for (text, program) in [
            ("[mcp_servers.chevron]\ncommand = 'C:\\a b\\chevron.exe'\nargs = [\"mcp\"]\n", Some(r"C:\a b\chevron.exe")),
            ("model = \"x\"\n\n[mcp_servers.\"chevron\"]\nargs = [\"mcp\"]\ncommand = \"C:\\\\a\\\\chevron.exe\"\n", Some(r"C:\a\chevron.exe")),
            ("[mcp_servers.chevron]\n[mcp_servers.other]\ncommand = \"x\"\n", Some("")),
            ("[mcp_servers.other]\ncommand = \"chevron\"\n", None),
            ("", None),
        ] {
            assert_eq!(in_toml(text).as_deref(), program, "{text}");
        }
        let dir = TempDir::new();
        let on = made_up(&dir);
        let list = Client::Copilot.list(&on);
        fs::create_dir_all(list.parent().unwrap()).unwrap();
        fs::write(&list, json!({ "mcpServers": { "chevron": { "type": "local", "command": on.chevron.to_string_lossy() } } }).to_string()).unwrap();
        assert_eq!(Client::Copilot.state(&on), State::On);
        fs::write(&list, "not json").unwrap();
        assert_eq!(Client::Copilot.state(&on), State::Off);
    }

    #[test]
    fn the_program_behind_the_script_of_vs_code_is_found() {
        let dir = TempDir::new();
        let script = dir.0.join("code.cmd");
        fs::write(&script, "\"%~dp0..\\Code.exe\" \"%~dp0..\\8a14\\out\\cli.js\" %*\r\n").unwrap();
        let (program, cli) = behind(&script).unwrap();
        assert!(program.to_string_lossy().ends_with(r"..\Code.exe") && cli.to_string_lossy().ends_with(r"..\8a14\out\cli.js"));
        assert_eq!(behind(&dir.0.join("codex.cmd")), None);
    }

    #[test]
    fn the_newest_version_is_used() {
        let dir = TempDir::new();
        let on = made_up(&dir);
        fs::remove_file(on.home.join(claude())).unwrap();
        for version in ["2.1.99", "2.1.357", "2.0.400"] {
            let folder = on.home.join(format!(".vscode/extensions/anthropic.claude-code-{version}-win32-x64/resources/native-binary"));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(Path::new(claude()).file_name().unwrap()), "pretend").unwrap();
        }
        assert!(Client::Claude.program(&on).unwrap().to_string_lossy().contains("2.1.357"));
    }

    /// Runs the real programs, but only against lists that belong to the test: `scripts/test-agents.sh`.
    #[test]
    #[ignore = "starts the installed agents"]
    fn with_the_installed_agents() {
        let mut on = Computer::this().unwrap();
        let folder = PathBuf::from(std::env::var_os("CHEVRON_TEST_LISTS").expect("run this with scripts/test-agents.sh"));
        on.chevron = PathBuf::from(std::env::var_os("CHEVRON_TEST_PROGRAM").expect("run this with scripts/test-agents.sh"));
        for client in Client::ALL {
            assert!(client.list(&on).starts_with(&folder), "{} would change the user's own list", client.name());
            let found = client.program(&on);
            println!("{}: {found:?}", client.name());
            if found.is_none() {
                continue;
            }
            assert_eq!(client.state(&on), State::Off);
            on.connect(client).unwrap();
            println!("  connected");
            if client.remove().is_some() {
                let real = std::mem::replace(&mut on.chevron, folder.join("other copy").join("chevron.exe"));
                assert_eq!(client.state(&on), State::Other);
                on.connect(client).unwrap();
                on.disconnect(client).unwrap();
                assert_eq!(client.state(&on), State::Off);
                on.chevron = real;
                on.connect(client).unwrap();
                println!("  replaced, disconnected and connected again");
            }
        }
    }

    #[test]
    fn commands_read_as_people_type_them() {
        let chevron = Path::new("C:/my apps/chevron.exe");
        assert_eq!(Client::Claude.command(chevron), r#"claude mcp add --scope user chevron -- "C:/my apps/chevron.exe" mcp"#);
        assert_eq!(Client::Copilot.command(Path::new("/opt/chevron")), "copilot mcp add chevron -- /opt/chevron mcp");
    }
}
