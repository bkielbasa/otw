//! A test's temporary folder that does not outlive the test (#747).
//!
//! Tests make `$TMPDIR/otw-NAME-PID` folders (drives C:, unpacked
//! programs, screenshots), up to 2 GB each. Removed only at a test's end,
//! they stayed behind whenever the test failed, panicked, ran out of time
//! (a timeout thread's `process::exit`), the scripted program ended OTW
//! with `q`, or the process was killed: h13's 31 GB tmpfs `/tmp` filled
//! with 291 of them and a whole check failed with "Disk quota exceeded";
//! the Mac had 11,537.
//!
//! [`TestDir`] guards one: it is removed when the guard is dropped (the
//! test's end, or unwinding from a panic), and as the process exits
//! (`process::exit` and libtest's own exit run the C library's exit
//! handlers) if the guard was never dropped. With `OTW_KEEP_TEST_DIRS=1`
//! it is kept, to look into. A test that fails prints the folder's path
//! either way. Folders of processes killed outright (SIGKILL, a host's
//! timeout) are swept: the first [`TestDir`] of a process removes every
//! `otw-NAME-PID` folder of the temp folder whose process is gone, that
//! belongs to this user and that nothing has changed for
//! [`SWEEP_AFTER`] (other `otw-...-N` names end in a number that is not
//! a process: a counter, a version).
//!
//! Include it with `#[path = "common/test_dir.rs"] mod test_dir;`.

#![allow(dead_code)]

use std::{
    ffi::OsStr,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Mutex, Once},
};

/// Keep the test folders (`OTW_KEEP_TEST_DIRS=1`) rather than remove them.
pub const KEEP: &str = "OTW_KEEP_TEST_DIRS";

/// How long a dead process's folder is left alone before a sweep
/// removes it.
pub const SWEEP_AFTER: std::time::Duration = std::time::Duration::from_secs(600);

/// The folders of this process still to be removed (and whether quietly:
/// a folder meant to last until the process ends).
static LIVE: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());
static START: Once = Once::new();

/// A test's temporary folder, removed when this is dropped or the process
/// exits (kept with `OTW_KEEP_TEST_DIRS=1`).
#[derive(Debug)]
pub struct TestDir {
    path: PathBuf,
    /// The user's own folder (given in a test's environment): used as it
    /// is and never removed.
    users: bool,
}

impl TestDir {
    /// `$TMPDIR/otw-NAME-PID`, gone (a process with the same id may have
    /// left one). The test makes it as it needs (`create_dir_all`, a copy).
    pub fn new(name: &str) -> TestDir {
        TestDir::at(path(name, std::process::id()))
    }

    /// The same for a folder elsewhere (e.g. under `CARGO_TARGET_TMPDIR`).
    pub fn at(path: PathBuf) -> TestDir {
        start();
        let _ = std::fs::remove_dir_all(&path);
        LIVE.lock().unwrap_or_else(|e| e.into_inner()).push((path.clone(), false));
        TestDir { path, users: false }
    }

    /// A folder the user named for the test to use (and keep).
    pub fn users(path: PathBuf) -> TestDir {
        TestDir { path, users: true }
    }

    /// The user's folder if given, else [`TestDir::new`].
    pub fn users_or_new(users: Option<PathBuf>, name: &str) -> TestDir {
        users.map_or_else(|| TestDir::new(name), TestDir::users)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Deref for TestDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<OsStr> for TestDir {
    fn as_ref(&self) -> &OsStr {
        self.path.as_os_str()
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if self.users {
            return;
        }
        LIVE.lock().unwrap_or_else(|e| e.into_inner()).retain(|(p, _)| p != &self.path);
        let failed = std::thread::panicking();
        if keep() {
            if failed || self.path.exists() {
                say(format_args!("test folder kept ({KEEP}): {}", self.path.display()));
            }
        } else {
            if failed && self.path.exists() {
                say(format_args!("test folder removed ({KEEP}=1 keeps it): {}", self.path.display()));
            }
            remove(&self.path);
        }
    }
}

/// Where the folder `name` of process `pid` is.
pub fn path(name: &str, pid: u32) -> PathBuf {
    std::env::temp_dir().join(format!("otw-{name}-{pid}"))
}

/// Whether test folders are kept (`OTW_KEEP_TEST_DIRS=1`).
pub fn keep() -> bool {
    std::env::var_os(KEEP).is_some_and(|v| !v.is_empty() && v != "0")
}

/// A folder meant to last as long as the process (e.g. a drive all its
/// tests share): swept first like a [`TestDir`]'s, removed (without a
/// word) as the process exits.
pub fn remove_at_exit(path: PathBuf) {
    start();
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).push((path, true));
}

/// The first use in a process: sweep the folders of processes that are
/// gone, and remove this one's as it exits.
fn start() {
    START.call_once(|| {
        let gone = sweep(&std::env::temp_dir(), alive, uid(), SWEEP_AFTER);
        if let Some(first) = gone.first() {
            say(format_args!("removed {} test folders of processes that are gone ({}{})", gone.len(), first.display(), if gone.len() > 1 { ", ..." } else { "" }));
        }
        extern "C" {
            fn atexit(callback: extern "C" fn()) -> std::os::raw::c_int;
        }
        // SAFETY: atexit is the C library's; `at_exit` does not unwind.
        unsafe { atexit(at_exit) };
    });
}

/// As the process exits (`process::exit`: a test's timeout, a script's
/// `q`, libtest's end): the folders whose guards were not dropped.
extern "C" fn at_exit() {
    let live = match LIVE.lock() {
        Ok(mut live) => std::mem::take(&mut *live),
        Err(_) => return,
    };
    for (path, quiet) in live.iter().filter(|(p, _)| p.exists()) {
        if keep() {
            say(format_args!("test folder kept ({KEEP}): {}", path.display()));
        } else {
            if !quiet {
                say(format_args!("test folder removed as the process exits ({KEEP}=1 keeps it): {}", path.display()));
            }
            remove(path);
        }
    }
}

/// A line on stderr (never a panic: this runs as the process exits, and
/// while a panic unwinds).
fn say(line: std::fmt::Arguments) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// Remove a folder; again if something running in it (a program still
/// writing as the process exits) put a file in meanwhile.
fn remove(path: &Path) {
    for _ in 0..5 {
        if std::fs::remove_dir_all(path).is_ok() || !path.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// The process id a test folder's name ends in (`otw-NAME-PID`), None
/// for other names.
pub fn pid_of(name: &str) -> Option<u32> {
    let (name, pid) = name.strip_prefix("otw-")?.rsplit_once('-')?;
    if name.is_empty() || pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid.parse().ok().filter(|&pid| pid != 0)
}

/// Remove the test folders in `dir` (`otw-NAME-PID` folders, not files
/// nor links) that belong to user `uid`, whose process is gone (not
/// `alive`) and that have not changed for `min_age`; never this
/// process's own. Returns what was removed.
pub fn sweep(dir: &Path, alive: impl Fn(u32) -> bool, uid: Option<u32>, min_age: std::time::Duration) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return removed;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(pid_of) else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.is_dir() || uid.is_none() || owner(&meta) != uid {
            continue;
        }
        // (A time ahead of the clock: changed just now.)
        let age = meta.modified().ok().map(|m| m.elapsed().unwrap_or_default());
        if age.is_none_or(|age| age < min_age) || alive(pid) {
            continue;
        }
        let path = entry.path();
        if std::fs::remove_dir_all(&path).is_ok() {
            removed.push(path);
        }
    }
    removed
}

#[cfg(unix)]
fn owner(meta: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    Some(meta.uid())
}

#[cfg(not(unix))]
fn owner(_: &std::fs::Metadata) -> Option<u32> {
    None
}

/// This user's id (None where there is none: nothing is swept).
#[cfg(unix)]
pub fn uid() -> Option<u32> {
    extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: getuid cannot fail.
    Some(unsafe { getuid() })
}

#[cfg(not(unix))]
pub fn uid() -> Option<u32> {
    None
}

/// Whether process `pid` is running (a process of another user too:
/// `kill(pid, 0)` refused is one that exists).
#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    let Ok(pid) = i32::try_from(pid) else {
        return true;
    };
    // SAFETY: signal 0 only checks that the process exists.
    if unsafe { kill(pid, 0) } == 0 {
        return true;
    }
    // ESRCH (3 on Linux and macOS): no such process. Anything else (EPERM)
    // is one that exists.
    std::io::Error::last_os_error().raw_os_error() != Some(3)
}

#[cfg(not(unix))]
pub fn alive(_: u32) -> bool {
    true
}
