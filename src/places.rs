//! What the computer offers around folders: its drives, the usual places and the Recycle Bin.

use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Place {
    pub name: String,
    pub path: String,
}

impl Place {
    fn new(name: &str, path: &Path) -> Self {
        Self { name: name.to_owned(), path: path.to_string_lossy().into_owned() }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}

/// The folders people know, wherever this computer keeps them, and then its drives.
pub fn usual() -> Vec<Place> {
    let known = [("Desktop", "Desktop"), ("Documents", "Personal"), ("Downloads", "{374DE290-123F-4565-9164-39C4925E467B}")];
    let known = known.map(|(name, key)| Place::new(name, &system::folder(key).unwrap_or_else(|| home().join(name))));
    let mut out = vec![Place::new("Home", &home())];
    out.extend(known);
    out.retain(|p| Path::new(&p.path).is_dir());
    out.extend(system::drives());
    out
}

/// What the bin is called here.
pub const BIN: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

/// Whether things deleted here can be brought back. Drives on the network have no bin.
pub fn has_bin(path: &str) -> bool {
    system::has_bin(path)
}

/// Give a file or folder another path on the same drive. Unlike the standard library, this never replaces what is there.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    system::rename(from, to)
}

/// Whether two names stand for one file, as "plan" and "Plan" do on most drives of a Mac.
pub fn only_case_differs(a: &Path, b: &Path) -> bool {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    a.parent() == b.parent() && name(a) == name(b) && system::is_one_file(a, b)
}

/// Move files and folders to the bin. Nothing is ever deleted for good.
pub fn to_bin(paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    if !paths.iter().all(|p| has_bin(p)) {
        return Err(format!("there is no {BIN} on this drive, and Chevron never deletes for good"));
    }
    system::to_bin(paths)
}

/// Tests must not fill the real bin, so they have one of their own beside each file.
#[cfg(test)]
pub fn bin_for_tests(paths: &[String]) -> Result<(), String> {
    for path in paths.iter().map(Path::new) {
        let bin = path.parent().unwrap().join(".test bin");
        std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        std::fs::rename(path, bin.join(path.file_name().unwrap())).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Whether a folder is on a network drive, where opening a file takes much longer than on this computer.
pub fn is_far(path: &str) -> bool {
    let mut letters = path.chars();
    match (letters.next(), letters.next()) {
        (Some('\\' | '/'), Some('\\' | '/')) => letters.next() != Some('?'),
        (Some(letter), Some(':')) => system::is_network(letter),
        _ => false,
    }
}

#[cfg(windows)]
mod system {
    use std::path::{Path, PathBuf};

    use super::Place;

    const FIXED: u32 = 3;
    const NETWORK: u32 = 4;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *const u8, kind: u32) -> i32;
        fn CoUninitialize();
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHFileOperationW(operation: *mut Operation) -> i32;
    }

    /// `SHFILEOPSTRUCTW`, as it is laid out on 64-bit Windows.
    #[repr(C)]
    struct Operation {
        window: *const u8,
        kind: u32,
        from: *const u16,
        to: *const u16,
        flags: u16,
        aborted: i32,
        names: *const u8,
        title: *const u16,
    }

    fn kind_of(letter: char) -> u32 {
        let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
        // SAFETY: the text ends with a zero and lives until the call returns.
        unsafe { GetDriveTypeW(root.as_ptr()) }
    }

    pub fn is_network(letter: char) -> bool {
        letter.is_ascii_alphabetic() && kind_of(letter) == NETWORK
    }

    /// Only asks which letters are in use. Looking inside could take long on a network drive.
    pub fn drives() -> Vec<Place> {
        // SAFETY: takes nothing and returns a number.
        let used = unsafe { GetLogicalDrives() };
        let letters = ('A'..='Z').enumerate().filter(|(i, _)| used & (1 << i) != 0).map(|(_, letter)| letter);
        letters
            .map(|letter| Place {
                name: if kind_of(letter) == NETWORK { format!("{letter}: Network") } else { format!("{letter}:") },
                path: format!("{letter}:\\"),
            })
            .collect()
    }

    /// Ends with a zero, and gets the prefix that long paths need.
    fn wide(path: &Path) -> Vec<u16> {
        let path = path.to_string_lossy().replace('/', "\\");
        let long = path.len() > 240 && !path.starts_with(r"\\?\");
        let path = match path.strip_prefix(r"\\") {
            Some(share) if long => format!(r"\\?\UNC\{share}"),
            None if long => format!(r"\\?\{path}"),
            _ => path,
        };
        path.encode_utf16().chain([0]).collect()
    }

    pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
        let (from, to) = (wide(from), wide(to));
        // SAFETY: both texts end with a zero and live until the call returns.
        match unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } {
            0 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    /// Windows compares names without their case itself.
    pub fn is_one_file(_: &Path, _: &Path) -> bool {
        false
    }

    pub fn has_bin(path: &str) -> bool {
        let mut start = path.chars();
        match (start.next(), start.next()) {
            (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => kind_of(letter) == FIXED,
            _ => false,
        }
    }

    pub fn to_bin(paths: &[String]) -> Result<(), String> {
        const DELETE: u32 = 3;
        // Quietly, and into the bin. If something is too large for the bin, Windows still asks first.
        const SILENT: u16 = 0x4;
        const NO_CONFIRMATION: u16 = 0x10;
        const ALLOW_UNDO: u16 = 0x40;
        const NO_ERROR_WINDOW: u16 = 0x400;
        const WARN_IF_LOST: u16 = 0x4000;
        if paths.iter().any(|p| p.encode_utf16().count() >= 260) {
            return Err("its path is too long for that".into());
        }
        // Every path ends with a zero, and the list with another one.
        let from: Vec<u16> = paths.iter().flat_map(|p| p.replace('/', "\\").encode_utf16().chain([0]).collect::<Vec<_>>()).chain([0]).collect();
        let mut operation = Operation {
            window: std::ptr::null(),
            kind: DELETE,
            from: from.as_ptr(),
            to: std::ptr::null(),
            flags: SILENT | NO_CONFIRMATION | ALLOW_UNDO | NO_ERROR_WINDOW | WARN_IF_LOST,
            aborted: 0,
            names: std::ptr::null(),
            title: std::ptr::null(),
        };
        // SAFETY: the structure matches the system's, and everything it points at lives until the call returns.
        let result = unsafe {
            let ready = CoInitializeEx(std::ptr::null(), 2) >= 0;
            let result = SHFileOperationW(&mut operation);
            if ready {
                CoUninitialize();
            }
            result
        };
        match result {
            0 if operation.aborted == 0 => Ok(()),
            0 => Err("some of it was left where it is".into()),
            // Anything that is open in another program cannot be moved.
            _ => Err("something in it may be in use".into()),
        }
    }

    /// A folder that may have been moved, for example to OneDrive.
    pub fn folder(key: &str) -> Option<PathBuf> {
        let folders = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders").ok()?;
        let mut path = folders.get_string(key).ok()?;
        while let Some((before, rest)) = path.split_once('%') {
            let (name, after) = rest.split_once('%')?;
            path = format!("{before}{}{after}", std::env::var(name).ok()?);
        }
        Some(PathBuf::from(path))
    }
}

#[cfg(not(windows))]
mod system {
    use std::fs;
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};

    use super::Place;

    pub fn is_network(_: char) -> bool {
        false
    }

    pub fn drives() -> Vec<Place> {
        let mut out = vec![Place::new("Computer", Path::new("/"))];
        if cfg!(target_os = "macos") {
            // The drive that the Mac started from is a link here, and is in the list already.
            let others = fs::read_dir("/Volumes").into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
            let mut others: Vec<_> = others.map(|e| Place::new(&e.file_name().to_string_lossy(), &e.path())).filter(|p| !p.name.starts_with('.')).collect();
            others.sort_by(|a, b| a.name.cmp(&b.name));
            out.extend(others);
        }
        out
    }

    pub fn folder(_: &str) -> Option<PathBuf> {
        None
    }

    pub fn is_one_file(a: &Path, b: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let id = |path: &Path| fs::symlink_metadata(path).ok().map(|m| (m.dev(), m.ino()));
        id(a).is_some() && id(a) == id(b)
    }

    pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
        if fs::symlink_metadata(to).is_ok() && !super::only_case_differs(from, to) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        fs::rename(from, to)
    }

    /// Every drive of a Mac has a bin of its own, except those on the network.
    #[cfg(target_os = "macos")]
    pub fn has_bin(path: &str) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let Some(there) = Path::new(path).ancestors().find(|p| fs::symlink_metadata(p).is_ok()) else { return false };
        let Ok(there) = std::ffi::CString::new(there.as_os_str().as_bytes()) else { return false };
        // SAFETY: the path ends with a zero, and the answer is only read if the call says that it filled it in.
        unsafe {
            let mut drive: libc::statfs = std::mem::zeroed();
            libc::statfs(there.as_ptr(), &mut drive) == 0 && drive.f_flags & libc::MNT_LOCAL as u32 != 0
        }
    }

    /// The Finder shows them in the Trash, and knows where each one belongs.
    #[cfg(target_os = "macos")]
    pub fn to_bin(paths: &[String]) -> Result<(), String> {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        objc2::rc::autoreleasepool(|_| {
            let files = NSFileManager::defaultManager();
            paths.iter().try_for_each(|path| {
                let place = NSURL::fileURLWithPath(&NSString::from_str(path));
                files.trashItemAtURL_resultingItemURL_error(&place, None).map_err(|e| e.localizedDescription().to_string())
            })
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn bin() -> PathBuf {
        std::env::var_os("XDG_DATA_HOME").map_or_else(|| super::home().join(".local/share"), PathBuf::from).join("Trash")
    }

    /// Only what is on the same drive as the bin can be moved there at once.
    #[cfg(not(target_os = "macos"))]
    pub fn has_bin(path: &str) -> bool {
        use std::os::unix::fs::MetadataExt;
        let drive = |path: &Path| path.ancestors().find_map(|p| fs::symlink_metadata(p).ok()).map(|m| m.dev());
        drive(Path::new(path)) == drive(&bin())
    }

    /// As described by freedesktop.org, so that other programs can restore things.
    #[cfg(not(target_os = "macos"))]
    pub fn to_bin(paths: &[String]) -> Result<(), String> {
        let plain = |e: std::io::Error| e.to_string();
        let (files, info) = (bin().join("files"), bin().join("info"));
        fs::create_dir_all(&files).and_then(|()| fs::create_dir_all(&info)).map_err(plain)?;
        for path in paths.iter().map(Path::new) {
            let name = path.file_name().ok_or("it has no name")?.to_string_lossy().into_owned();
            let place: String = path.to_string_lossy().bytes().map(|b| if b.is_ascii_alphanumeric() || b"/._-~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            let text = format!("[Trash Info]\nPath={place}\nDeletionDate={}\n", chrono::Local::now().format("%Y-%m-%dT%H:%M:%S"));
            for n in 1.. {
                let name = if n == 1 { name.clone() } else { format!("{name}.{n}") };
                match fs::File::create_new(info.join(format!("{name}.trashinfo"))) {
                    Ok(mut file) => {
                        std::io::Write::write_all(&mut file, text.as_bytes()).map_err(plain)?;
                        if let Err(e) = fs::rename(path, files.join(&name)) {
                            _ = fs::remove_file(info.join(format!("{name}.trashinfo")));
                            return Err(plain(e));
                        }
                        break;
                    }
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(plain(e)),
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    #[test]
    fn the_usual_places_exist() {
        let places = usual();
        assert!(places.iter().any(|p| p.name == "Home"));
        assert!(has_bin(&std::env::temp_dir().to_string_lossy()));
        if cfg!(windows) {
            assert!(places.iter().any(|p| p.path == "C:\\"), "{places:?}");
            assert!(!has_bin(r"\\server\share\file.txt") && !has_bin("relative.txt"));
            assert!(to_bin(&[r"\\server\share\file.txt".into()]).unwrap_err().contains("never deletes for good"));
        }
    }

    /// Puts one small file into the real bin of this computer.
    #[test]
    #[ignore = "uses the real bin"]
    fn a_file_really_goes_to_the_bin() {
        let dir = TempDir::new();
        let file = dir.0.join("Chevron bin test ü.txt");
        std::fs::write(&file, "from a test of Chevron").unwrap();
        to_bin(&[file.to_string_lossy().into_owned()]).unwrap();
        assert!(!file.exists());
        assert!(to_bin(&[file.to_string_lossy().into_owned()]).is_err(), "it is gone already");
    }
}
