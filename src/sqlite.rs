//! A small bridge to SQLite, the database that Windows, macOS and nearly every Linux bring along.
//!
//! Chevron loads it while it runs instead of having it built in. That way nobody needs a C compiler to build
//! Chevron, and mistakes in SQLite are mended together with the system. Only what the audit log needs is here.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

/// The answers of SQLite that matter here.
const OK: c_int = 0;
const ROW: c_int = 100;
const DONE: c_int = 101;

const READ_AND_WRITE: c_int = 0x2;
const CREATE: c_int = 0x4;
/// SQLite looks after threads itself.
const FULL_MUTEX: c_int = 0x1_0000;

/// The kinds of values in a column that are not text.
const NUMBER: c_int = 1;

/// How long to wait while another window writes, and how long until the next look. Both in thousandths of a second.
const PATIENCE: c_int = 30_000;
const STEP: c_int = 5;

type Raw = *mut c_void;
type Forget = isize;
/// SQLite makes a copy of a text, because ours is gone before it is written.
const COPY: Forget = -1;

/// What SQLite asks while somebody else has the file, together with how often it has asked before.
type Wait = unsafe extern "system" fn(*mut c_void, c_int) -> c_int;

/// Wait for whoever else has the file. SQLite's own way looks only every tenth of a second in the end. If several
/// windows write at once and the drive is slow, one of them never finds a gap like that, and gives up.
unsafe extern "system" fn wait_a_little(_: *mut c_void, times: c_int) -> c_int {
    std::thread::sleep(std::time::Duration::from_millis(u64::from(times.clamp(1, STEP).unsigned_abs())));
    c_int::from(times < PATIENCE / STEP)
}

macro_rules! functions {
    ($($name:ident: fn($($kind:ty),*) $(-> $out:ty)?;)*) => {
        /// The functions of SQLite. On 64-bit Windows they are called like everywhere else.
        struct Library { $($name: unsafe extern "system" fn($($kind),*) $(-> $out)?,)* }

        impl Library {
            fn load() -> Result<Self, String> {
                let library = open_library()?;
                // It stays loaded until the program ends, so that these are good for as long.
                let library = Box::leak(Box::new(library));
                Ok(Self {
                    $($name: {
                        let name = concat!("sqlite3_", stringify!($name), "\0");
                        // SAFETY: The types are those in SQLite's own description of these functions, which never change.
                        *unsafe { library.get(name.as_bytes()) }.map_err(|e| format!("The SQLite of this computer is too old: {e}"))?
                    },)*
                })
            }
        }
    };
}

functions! {
    open_v2: fn(*const c_char, *mut Raw, c_int, *const c_char) -> c_int;
    close_v2: fn(Raw) -> c_int;
    busy_handler: fn(Raw, Wait, *mut c_void) -> c_int;
    errmsg: fn(Raw) -> *const c_char;
    extended_errcode: fn(Raw) -> c_int;
    prepare_v2: fn(Raw, *const c_char, c_int, *mut Raw, *mut *const c_char) -> c_int;
    bind_text: fn(Raw, c_int, *const c_char, c_int, Forget) -> c_int;
    bind_int64: fn(Raw, c_int, i64) -> c_int;
    step: fn(Raw) -> c_int;
    column_type: fn(Raw, c_int) -> c_int;
    column_int64: fn(Raw, c_int) -> i64;
    column_text: fn(Raw, c_int) -> *const c_char;
    column_bytes: fn(Raw, c_int) -> c_int;
    finalize: fn(Raw) -> c_int;
}

#[cfg(windows)]
fn open_library() -> Result<libloading::Library, String> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
    // SAFETY: It comes from the folder of Windows and nowhere else, and does nothing when it is loaded.
    unsafe { Library::load_with_flags("winsqlite3.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) }.map(Into::into).map_err(|_| "This Windows has no SQLite. It comes with Windows 10 and later.".into())
}

#[cfg(target_os = "macos")]
fn open_library() -> Result<libloading::Library, String> {
    // SAFETY: It is a part of macOS, and does nothing when it is loaded.
    unsafe { libloading::Library::new("/usr/lib/libsqlite3.dylib") }.map_err(|e| format!("The SQLite of this Mac could not be loaded: {e}"))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn open_library() -> Result<libloading::Library, String> {
    // SAFETY: It is a package of the system, and does nothing when it is loaded.
    unsafe { libloading::Library::new("libsqlite3.so.0") }.map_err(|_| "This computer has no SQLite. Install the package libsqlite3-0, or sqlite-libs on Fedora.".into())
}

fn library() -> Result<&'static Library, String> {
    static LIBRARY: OnceLock<Result<Library, String>> = OnceLock::new();
    LIBRARY.get_or_init(Library::load).as_ref().map_err(Clone::clone)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Open {
    Read,
    /// Only tests change a log that is there without making one.
    #[cfg(test)]
    Write,
    /// Make the file if there is none.
    Create,
}

/// Something to put in the place of a question mark.
#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    Number(i64),
    Text(&'a str),
}

/// An open database. Only the thread that opened it uses it.
pub struct Database {
    raw: Raw,
    library: &'static Library,
}

impl Database {
    pub fn open(path: &Path, how: Open) -> Result<Self, String> {
        let library = library()?;
        let name = path.to_str().and_then(|p| CString::new(p).ok()).ok_or("The name of the folder has letters that SQLite cannot read.")?;
        let flags = FULL_MUTEX
            | match how {
                Open::Read => READ_AND_WRITE,
                #[cfg(test)]
                Open::Write => READ_AND_WRITE,
                Open::Create => READ_AND_WRITE | CREATE,
            };
        let mut raw = null_mut();
        // SAFETY: The name ends with a zero, and `raw` lives longer than the call. SQLite gives a handle back even if
        // it fails, and dropping `out` closes that one too. Closing nothing is allowed.
        let code = unsafe { (library.open_v2)(name.as_ptr(), &mut raw, flags, null()) };
        let out = Self { raw, library };
        if code != OK {
            return Err(out.trouble());
        }
        // SAFETY: The database is open.
        unsafe { (library.busy_handler)(raw, wait_a_little, null_mut()) };
        // SQLite has a mode for reading only. But if one thread uses it while another one writes, the SQLite of macOS 27
        // now and then loses its lock on the file, and then nothing can be written. So this one just promises it.
        if how == Open::Read {
            out.run("PRAGMA query_only = ON", &[])?;
        }
        Ok(out)
    }

    /// What went wrong last, in SQLite's words and with its number, which says more to somebody who looks it up.
    fn trouble(&self) -> String {
        // SAFETY: SQLite always has a text here, also without a database. It is copied before anything changes it.
        let words = unsafe { CStr::from_ptr((self.library.errmsg)(self.raw)) }.to_string_lossy().into_owned();
        // SAFETY: This only reads a number, also without a database.
        format!("{words} (SQLite {})", unsafe { (self.library.extended_errcode)(self.raw) })
    }

    /// Do something that has no answer.
    pub fn run(&self, command: &str, values: &[Value]) -> Result<(), String> {
        self.each(command, values, |_| true)
    }

    /// Go through the rows of an answer, for as long as `see` wants more.
    pub fn each(&self, question: &str, values: &[Value], mut see: impl FnMut(&Row) -> bool) -> Result<(), String> {
        let asked = Asked::new(self, question, values)?;
        loop {
            // SAFETY: The question is prepared, and goes away only after this.
            match unsafe { (self.library.step)(asked.raw) } {
                ROW if see(&Row(&asked)) => {}
                ROW | DONE => return Ok(()),
                _ => return Err(self.trouble()),
            }
        }
    }

    /// One number, such as how many there are.
    pub fn number(&self, question: &str, values: &[Value]) -> Result<Option<i64>, String> {
        let mut out = None;
        self.each(question, values, |row| {
            out = row.number(0);
            false
        })?;
        Ok(out)
    }

    /// Everything that `work` does counts, or nothing of it. Nobody else writes in the meantime.
    pub fn together<T>(&self, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        self.run("BEGIN IMMEDIATE", &[])?;
        let result = work().and_then(|out| self.run("COMMIT", &[]).map(|()| out));
        if result.is_err() {
            // If SQLite has done that already, it says so, and nobody needs to know.
            _ = self.run("ROLLBACK", &[]);
        }
        result
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: Every question is gone by now, because each borrows the database.
        unsafe { (self.library.close_v2)(self.raw) };
    }
}

/// A question that SQLite has understood.
struct Asked<'a> {
    raw: Raw,
    database: &'a Database,
}

impl<'a> Asked<'a> {
    fn new(database: &'a Database, question: &str, values: &[Value]) -> Result<Self, String> {
        let library = database.library;
        let text = CString::new(question).map_err(|e| e.to_string())?;
        let mut raw = null_mut();
        // SAFETY: The text ends with a zero, and both live longer than the call.
        let code = unsafe { (library.prepare_v2)(database.raw, text.as_ptr(), -1, &mut raw, null_mut()) };
        let out = Self { raw, database };
        if code != OK {
            return Err(database.trouble());
        }
        for (at, value) in (1..).zip(values) {
            // SAFETY: The question is prepared. SQLite copies the text, whose length is the right one.
            let code = unsafe {
                match *value {
                    Value::Number(n) => (library.bind_int64)(raw, at, n),
                    Value::Text(t) => (library.bind_text)(raw, at, t.as_ptr().cast(), c_int::try_from(t.len()).map_err(|_| "This text is too long.")?, COPY),
                }
            };
            if code != OK {
                return Err(database.trouble());
            }
        }
        Ok(out)
    }
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        // SAFETY: Nobody uses it after this. Ending nothing is allowed.
        unsafe { (self.database.library.finalize)(self.raw) };
    }
}

/// One row of an answer. Columns count from 0.
pub struct Row<'a>(&'a Asked<'a>);

impl Row<'_> {
    pub fn number(&self, column: c_int) -> Option<i64> {
        let library = self.0.database.library;
        // SAFETY: There is a row. SQLite answers with nothing for a column that does not exist.
        unsafe { ((library.column_type)(self.0.raw, column) == NUMBER).then(|| (library.column_int64)(self.0.raw, column)) }
    }

    /// The text in a column. Somebody else may have put anything there, so it may not be text at all.
    pub fn text(&self, column: c_int) -> String {
        let library = self.0.database.library;
        // SAFETY: There is a row. The text stays until the next step, and is copied before that. Its length is
        // asked for after the text, as SQLite wants it.
        unsafe {
            let text = (library.column_text)(self.0.raw, column);
            if text.is_null() {
                return String::new();
            }
            let length = usize::try_from((library.column_bytes)(self.0.raw, column)).unwrap_or_default();
            String::from_utf8_lossy(std::slice::from_raw_parts(text.cast(), length)).into_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::tests::TempDir;

    #[test]
    fn what_is_written_comes_back() {
        let dir = TempDir::new();
        let file = dir.0.join("Bücher 📚.sqlite");
        assert!(Database::open(&file, Open::Write).is_err(), "there is none yet");
        let base = Database::open(&file, Open::Create).unwrap();
        base.run("CREATE TABLE thing (n INTEGER PRIMARY KEY, t TEXT)", &[]).unwrap();
        for text in ["", "one\n'two' \"three\"", "日本語 🚀", "with a \0 inside", "?1; DROP TABLE thing"] {
            base.run("INSERT INTO thing (t) VALUES (?)", &[Value::Text(text)]).unwrap();
        }
        base.run("INSERT INTO thing (n, t) VALUES (?, NULL)", &[Value::Number(i64::MAX)]).unwrap();
        drop(base);

        let base = Database::open(&file, Open::Read).unwrap();
        let mut all = Vec::new();
        base.each("SELECT n, t FROM thing ORDER BY n", &[], |row| {
            all.push((row.number(0).unwrap(), row.text(1), row.number(1)));
            true
        })
        .unwrap();
        let texts: Vec<&str> = all.iter().map(|r| r.1.as_str()).collect();
        assert_eq!(texts, ["", "one\n'two' \"three\"", "日本語 🚀", "with a \0 inside", "?1; DROP TABLE thing", ""]);
        assert!(all[5].0 == i64::MAX && all.iter().all(|r| r.2.is_none()));
        assert_eq!(base.number("SELECT count(*) FROM thing WHERE n < ?", &[Value::Number(3)]).unwrap(), Some(2));
        assert_eq!(base.number("SELECT n FROM thing WHERE n = -1", &[]).unwrap(), None);
        assert!(base.run("DELETE FROM thing", &[]).unwrap_err().contains("readonly"));
    }

    #[test]
    fn mistakes_have_words_and_change_nothing() {
        let dir = TempDir::new();
        let base = Database::open(&dir.0.join("a.sqlite"), Open::Create).unwrap();
        base.run("CREATE TABLE thing (n INTEGER UNIQUE)", &[]).unwrap();
        assert!(base.run("SELEKT 1", &[]).unwrap_err().contains("syntax error"));
        assert!(base.run("SELECT 1", &[Value::Number(1)]).is_err(), "there is no question mark");
        let both = base.together(|| {
            base.run("INSERT INTO thing VALUES (1)", &[])?;
            base.run("INSERT INTO thing VALUES (1)", &[])
        });
        assert!(both.unwrap_err().contains("UNIQUE"));
        assert_eq!(base.number("SELECT count(*) FROM thing", &[]).unwrap(), Some(0));
        base.together(|| base.run("INSERT INTO thing VALUES (1)", &[])).unwrap();
        assert_eq!(base.number("SELECT count(*) FROM thing", &[]).unwrap(), Some(1));
        // A folder, and something that is not a database.
        assert!(Database::open(&dir.0, Open::Write).is_err());
        std::fs::write(dir.0.join("b.sqlite"), "This is a letter and no database. ".repeat(40)).unwrap();
        let other = Database::open(&dir.0.join("b.sqlite"), Open::Write).unwrap();
        assert!(other.run("CREATE TABLE thing (n)", &[]).unwrap_err().contains("not a database"));
    }

    #[test]
    fn reading_does_not_get_in_the_way_of_writing() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = TempDir::new();
        let file = dir.0.join("a.sqlite");
        Database::open(&file, Open::Create).unwrap().run("CREATE TABLE thing (n INTEGER)", &[]).unwrap();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        Database::open(&file, Open::Read).unwrap().number("SELECT count(*) FROM thing", &[]).unwrap();
                    }
                });
            }
            let write = |n| Database::open(&file, Open::Create)?.together(|| Ok(())).and_then(|()| Database::open(&file, Open::Create)?.run("INSERT INTO thing VALUES (?)", &[Value::Number(n)]));
            let trouble: Vec<String> = (0..500).filter_map(|n| write(n).err()).collect();
            done.store(true, Ordering::Relaxed);
            assert!(trouble.is_empty(), "{} {trouble:?}", trouble.len());
        });
    }

    #[test]
    fn nobody_waits_in_vain_on_a_slow_drive() {
        let dir = TempDir::new();
        let file = dir.0.join("a.sqlite");
        Database::open(&file, Open::Create).unwrap().run("CREATE TABLE thing (n INTEGER)", &[]).unwrap();
        let write = || {
            let base = Database::open(&file, Open::Write)?;
            base.together(|| {
                // Each keeps the others out for most of the time, as if saving took that long.
                std::thread::sleep(std::time::Duration::from_millis(80));
                base.run("INSERT INTO thing VALUES (1)", &[])
            })
        };
        let trouble: Vec<String> = std::thread::scope(|scope| {
            let all: Vec<_> = (0..4).map(|_| scope.spawn(|| (0..25).filter_map(|_| write().err()).collect::<Vec<_>>())).collect();
            all.into_iter().flat_map(|writer| writer.join().unwrap()).collect()
        });
        assert!(trouble.is_empty(), "{trouble:?}");
    }

    #[test]
    fn several_can_write_at_once() {
        let dir = TempDir::new();
        let file = dir.0.join("a.sqlite");
        Database::open(&file, Open::Create).unwrap().run("CREATE TABLE thing (n INTEGER PRIMARY KEY, last INTEGER)", &[]).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..25 {
                        let base = Database::open(&file, Open::Write).unwrap();
                        base.together(|| {
                            let last = base.number("SELECT coalesce(max(n), 0) FROM thing", &[])?.unwrap();
                            base.run("INSERT INTO thing VALUES (?, ?)", &[Value::Number(last + 1), Value::Number(last)])
                        })
                        .unwrap();
                    }
                });
            }
        });
        let base = Database::open(&file, Open::Read).unwrap();
        assert_eq!(base.number("SELECT count(*) FROM thing WHERE last = n - 1", &[]).unwrap(), Some(100));
    }
}
