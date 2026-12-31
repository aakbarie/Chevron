//! Keeps code that an agent wrote in a room of its own while its tests run: without the network, and without any file
//! but the copy, the programs that run it and their packages.
//!
//! macOS has a sandbox for that. Whatever is not named here is refused, and that counts for every program that the
//! tests start as well. Windows and Linux have something like it, which Chevron does not use yet.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Whether tests can be kept in on this computer.
pub const CAN: bool = cfg!(target_os = "macos");

const SANDBOX: &str = "/usr/bin/sandbox-exec";
/// Where a Mac keeps programs for everybody. What belongs to a person is in other places.
const SYSTEM: [&str; 9] = ["/System", "/usr", "/bin", "/sbin", "/opt", "/nix", "/Library", "/Applications", "/private/etc"];
/// These are inside of those, but hold more than programs. The first one is a second way to everything on the disk.
const NOT_THESE: [&str; 5] = ["/System/Volumes", "/Library/Keychains", "/opt/homebrew/var", "/usr/local/var", "/opt/local/var"];
/// The parts of a folder with a program that the program needs. The folder may be somebody's home.
const PARTS: [&str; 11] = ["bin", "lib", "lib64", "libexec", "include", "share", "etc", "ssl", "Frameworks", "Resources", "pyvenv.cfg"];

/// The rules that need no names. Without the services of macOS, nothing can ask another program to do something
/// outside: open a page, read the clipboard, or start a program that is not kept in.
const BASIS: &str = r#"(version 1)
(deny default)
(allow process-exec* process-fork)
(allow signal process-info* (target same-sandbox))
(allow sysctl-read)
(allow file-read-metadata)
(allow file-read* (literal "/") (subpath "/private/var/db/timezone") (subpath "/private/var/select") (literal "/dev/random") (literal "/dev/urandom"))
(allow file-read* file-write-data (literal "/dev/null") (literal "/dev/zero") (subpath "/dev/fd"))
(allow ipc-posix-sem ipc-posix-shm*)
(allow mach-lookup (global-name "com.apple.system.opendirectoryd.libinfo"))
"#;

/// What the tests can reach.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Room {
    /// Everything is allowed in here. The first one is for files that are not kept.
    own: Vec<PathBuf>,
    /// Programs and packages, which can be read and started.
    readable: BTreeSet<PathBuf>,
    /// The project itself, of which the tests only get a copy.
    project: PathBuf,
    settings: Vec<(String, String)>,
}

impl Room {
    pub fn new(project: &Path, spare: &Path, copy: &Path) -> Self {
        let own = [spare, copy].into_iter().filter_map(|p| fs::canonicalize(p).ok()).collect();
        Self { own, project: fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf()), ..Self::default() }
    }

    /// Let the code write into one more folder, which has to be there.
    pub fn also_write(&mut self, folder: &Path) {
        self.own.extend(fs::canonicalize(folder).ok().filter(|p| self.is_narrow(p)));
    }

    /// Let the code read a folder or a file with programs or packages. One that has more in it is left out.
    pub fn also_read(&mut self, place: &Path) {
        self.readable.extend(fs::canonicalize(place).ok().filter(|p| self.is_narrow(p)));
    }

    /// The same for a library of R. The package renv keeps packages in one place for all projects, and only points to
    /// them. A project says itself where its library is, so there have to be packages in it.
    pub fn also_read_library(&mut self, library: &Path) {
        let inside = fs::read_dir(library).into_iter().flatten().flatten().filter(|e| e.path().join("DESCRIPTION").is_file());
        let packages: Vec<_> = inside.map(|e| (e.path(), e.file_type().is_ok_and(|t| t.is_symlink()))).collect();
        if !packages.is_empty() {
            self.also_read(library);
        }
        packages.iter().filter(|(_, points)| *points).for_each(|(path, _)| self.also_read(path));
    }

    /// The same for the folder that a program was installed into.
    pub fn also_run(&mut self, installed: &Path) {
        let is_home = fs::canonicalize(installed).is_ok_and(|p| crate::places::home().starts_with(p));
        if !is_home {
            PARTS.iter().for_each(|part| self.also_read(&installed.join(part)));
        }
    }

    pub fn set(&mut self, name: &str, value: String) {
        self.settings.push((name.to_owned(), value));
    }

    /// Whether a place is not a whole home, a whole disk or the whole project.
    fn is_narrow(&self, place: &Path) -> bool {
        let home = fs::canonicalize(crate::places::home()).unwrap_or_default();
        let is_root = ["/Users", "/Volumes"].iter().any(|top| place.strip_prefix(top).is_ok_and(|rest| rest.components().count() < 2));
        !is_root && place.parent().is_some() && !home.starts_with(place) && !self.project.starts_with(place)
    }

    /// The rules in the language of the sandbox. The last one that fits counts, but only among those that say
    /// `file-read*` in the same way: one about a part of that, such as `file-read-metadata`, always goes first.
    fn rules(&self) -> String {
        let quoted = |p: &Path| format!("(subpath \"{}\")", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""));
        let all = |places: &mut dyn Iterator<Item = &Path>| places.map(quoted).collect::<Vec<_>>().join(" ");
        let own = all(&mut self.own.iter().map(PathBuf::as_path));
        let mut out = BASIS.to_owned();
        out += &format!("(allow file-read* file-map-executable {})\n", all(&mut SYSTEM.iter().map(Path::new)));
        out += &format!("(deny file-read* {} {})\n", all(&mut NOT_THESE.iter().map(Path::new)), quoted(&self.project));
        if !self.readable.is_empty() {
            out += &format!("(allow file-read* file-map-executable {})\n", all(&mut self.readable.iter().map(PathBuf::as_path)));
        }
        if !self.own.is_empty() {
            out += &format!("(allow file-read* file-write* file-map-executable {own})\n");
            // Programs that work together talk through files as well.
            out += &format!("(allow network* {})\n", self.own.iter().flat_map(|p| ["local", "remote"].map(|side| format!("({side} unix-socket {})", quoted(p)))).collect::<Vec<_>>().join(" "));
        }
        out
    }

    /// Whether a folder with programs can be read in here. Otherwise a program in it would be found, but not start.
    fn reaches(&self, folder: &Path) -> bool {
        let Ok(folder) = fs::canonicalize(folder) else { return false };
        let named = self.readable.iter().chain(&self.own).any(|p| folder.starts_with(p));
        let system = SYSTEM.iter().any(|p| folder.starts_with(p)) && !NOT_THESE.iter().any(|p| folder.starts_with(p)) && !folder.starts_with(&self.project);
        named || system
    }

    /// The same command, kept in. What goes in and comes out has to be set again.
    pub fn shut(&self, command: &Command) -> Command {
        let mut out = Command::new(SANDBOX);
        out.arg("-p").arg(self.rules()).arg(command.get_program()).args(command.get_args());
        let mut path = std::env::var_os("PATH");
        for (name, value) in command.get_envs() {
            if name == "PATH" {
                path = value.map(Into::into);
            }
            match value {
                Some(value) => out.env(name, value),
                None => out.env_remove(name),
            };
        }
        if let Some(folder) = command.get_current_dir() {
            out.current_dir(folder);
        }
        let folders = path.iter().flat_map(std::env::split_paths).filter(|p| self.reaches(p));
        out.env("PATH", std::env::join_paths(folders).unwrap_or_default());
        if let Some(spare) = self.own.first() {
            // Programs keep things for the next time in the home of the user, which is not there for them.
            for name in ["TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "MPLCONFIGDIR"] {
                out.env(name, spare);
            }
        }
        for (name, value) in tools() {
            out.env(name, value);
        }
        out.envs(self.settings.iter().map(|(name, value)| (name, value)));
        out
    }
}

/// Where Apple's compiler is. It asks macOS otherwise, which takes long in here and prints a lot.
fn tools() -> &'static [(&'static str, String)] {
    static TOOLS: OnceLock<Vec<(&str, String)>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        let ask = |program: &str, wish: &str| {
            let said = Command::new(program).arg(wish).output().ok().filter(|o| o.status.success())?;
            Some(String::from_utf8_lossy(&said.stdout).trim().to_owned()).filter(|s| !s.is_empty())
        };
        // Without a compiler, asking for one opens a window that wants to install it.
        let Some(place) = ask("/usr/bin/xcode-select", "-p") else { return Vec::new() };
        let sdk = ask("/usr/bin/xcrun", "--show-sdk-path").map(|sdk| ("SDKROOT", sdk));
        [("DEVELOPER_DIR", place)].into_iter().chain(sdk).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    fn room(dir: &TempDir) -> Room {
        for name in ["project/venv/bin", "project/data", "spare", "copy", "packages"] {
            fs::create_dir_all(dir.0.join(name)).unwrap();
        }
        Room::new(&dir.0.join("project"), &dir.0.join("spare"), &dir.0.join("copy"))
    }

    #[test]
    fn whole_homes_disks_and_projects_stay_closed() {
        let dir = TempDir::new();
        let mut room = room(&dir);
        let home = crate::places::home();
        for place in [Path::new("/"), &home, home.parent().unwrap(), &dir.0, &dir.0.join("project"), &dir.0.join("not there")] {
            room.also_read(place);
            room.also_write(place);
        }
        assert!(room.readable.is_empty() && room.own.len() == 2, "{room:?}");
        room.also_run(&dir.0.join("project/venv"));
        let inside: Vec<&PathBuf> = room.readable.iter().collect();
        assert!(inside.len() == 1 && inside[0].ends_with("project/venv/bin"), "{room:?}");
    }

    #[test]
    fn names_cannot_break_out_of_the_rules() {
        let dir = TempDir::new();
        let mut room = room(&dir);
        room.readable.insert(PathBuf::from("/a\") (allow default) (\"\\"));
        assert!(room.rules().contains(r#"(subpath "/a\") (allow default) (\"\\")"#), "{}", room.rules());
    }

    #[cfg(target_os = "macos")]
    mod on_a_mac {
        use std::net::TcpListener;
        use std::os::unix::fs::symlink;

        use super::*;

        /// Whether a command of the shell works in there. `$OUT` is the folder around the room.
        fn works(room: &Room, dir: &TempDir, what: &str) -> bool {
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg(what).env("OUT", &dir.0).current_dir(dir.0.join("copy"));
            // Whoever runs these tests in a sandbox already cannot start another one.
            let done = room.shut(&command).output().unwrap();
            assert!(!String::from_utf8_lossy(&done.stderr).contains("sandbox_apply"), "{done:?}");
            done.status.success()
        }

        #[test]
        fn only_the_room_can_be_reached() {
            let dir = TempDir::new();
            let mut room = room(&dir);
            let port = TcpListener::bind("127.0.0.1:0").unwrap();
            for name in ["outside.csv", "project/data/visits.csv", "packages/one.py", "project/venv/bin/tool"] {
                fs::write(dir.0.join(name), "made up\n").unwrap();
            }
            symlink(dir.0.join("outside.csv"), dir.0.join("copy/link")).unwrap();
            room.also_read(&dir.0.join("packages"));
            room.also_run(&dir.0.join("project/venv"));
            let good = ["echo a > here && cat here", "echo a > \"$TMPDIR/a\"", "cat \"$OUT/packages/one.py\"", "cat \"$OUT/project/venv/bin/tool\"", "ls /usr/lib", "/bin/echo a | /usr/bin/grep a"];
            for what in good {
                assert!(works(&room, &dir, what), "should work: {what}");
            }
            let second = fs::canonicalize(&dir.0).unwrap().join("outside.csv");
            for what in [
                "cat \"$OUT/outside.csv\"",
                "cat link",
                "echo a > link",
                "ls \"$OUT\"",
                "ls ~",
                "echo a > \"$OUT/new\"",
                "ln \"$OUT/outside.csv\" hard",
                "cat \"$OUT/project/data/visits.csv\"",
                "echo a > \"$OUT/packages/one.py\"",
                &format!("cat \"/System/Volumes/Data{}\"", second.display()),
                &format!("/usr/bin/nc -z -w 2 127.0.0.1 {}", port.local_addr().unwrap().port()),
                &format!("kill -0 {}", std::process::id()),
            ] {
                assert!(!works(&room, &dir, what), "should be refused: {what}");
            }
            assert_eq!(fs::read_to_string(dir.0.join("outside.csv")).unwrap(), "made up\n");
        }

        #[test]
        fn programs_that_cannot_start_are_not_found() {
            let dir = TempDir::new();
            let room = room(&dir);
            let mut command = Command::new("/bin/sh");
            command.args(["-c", "echo $PATH"]).env("PATH", format!("{}:/usr/bin:{}:/bin", dir.0.join("packages").display(), dir.0.join("copy").display()));
            let said = String::from_utf8(room.shut(&command).output().unwrap().stdout).unwrap();
            assert_eq!(said.trim(), format!("/usr/bin:{}:/bin", dir.0.join("copy").display()));
        }
    }
}
