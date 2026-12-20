//! Byte-range locks on files (LockFile, LockFileEx, UnlockFile,
//! UnlockFileEx), as Windows keeps them: per file, owned by the handle
//! (and process) that took them, shared or exclusive.
//!
//! An exclusive lock may not overlap any other lock on the file; a shared
//! lock may overlap only shared ones (whoever holds them, the same handle
//! included). An unlock names exactly the range a lock of that handle
//! covers. Closing a handle gives up its locks.
//!
//! A file is named by the host path the share-mode table (`shares`) has
//! for the handle, not by the path the program wrote: every name of the
//! file that comes to the same host file (another case, the 8.3 name,
//! `\\?\`, a relative path, another drive letter for the same folder)
//! meets the same locks, and files of one name on two drives do not. A
//! rename of the open file takes its locks along, as on Windows (#1110).
//!
//! OTW granted every lock: two SQLite connections to one database each
//! believed itself alone (SQLite takes these locks even between
//! connections of one process). On the bare-metal kernel, where they run
//! at the same time on several CPUs, one connection checkpointed and
//! emptied the write-ahead log the other was still reading, and Firefox's
//! IndexedDB read back damaged values (NotReadableError).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

/// ERROR_LOCK_VIOLATION.
pub const ERROR_LOCK_VIOLATION: u32 = 33;
/// ERROR_NOT_LOCKED.
pub const ERROR_NOT_LOCKED: u32 = 158;

/// Who holds a lock: a process and its handle.
pub type Owner = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lock {
    owner: Owner,
    start: u64,
    length: u64,
    exclusive: bool,
}

impl Lock {
    fn overlaps(&self, start: u64, length: u64) -> bool {
        // Empty ranges overlap nothing.
        length != 0 && self.length != 0 && start < self.start.saturating_add(self.length) && self.start < start.saturating_add(length)
    }
}

/// The locks on every file, by the file's host path as `shares::key`
/// spells it.
#[derive(Debug, Default)]
pub struct FileLocks {
    files: BTreeMap<String, Vec<Lock>>,
}

impl FileLocks {
    pub const fn new() -> Self {
        Self { files: BTreeMap::new() }
    }

    /// Lock `length` bytes from `start` of `file` for `owner`: granted, or
    /// ERROR_LOCK_VIOLATION when another lock is in the way.
    pub fn lock(&mut self, file: &str, owner: Owner, start: u64, length: u64, exclusive: bool) -> Result<(), u32> {
        let locks = self.files.entry(crate::win32::shares::key(file)).or_default();
        let blocked = locks.iter().any(|held| held.overlaps(start, length) && (exclusive || held.exclusive));
        if blocked {
            return Err(ERROR_LOCK_VIOLATION);
        }
        locks.push(Lock { owner, start, length, exclusive });
        Ok(())
    }

    /// Give up the lock of `owner` on exactly that range: ERROR_NOT_LOCKED
    /// when it holds none.
    pub fn unlock(&mut self, file: &str, owner: Owner, start: u64, length: u64) -> Result<(), u32> {
        let key = crate::win32::shares::key(file);
        let locks = self.files.get_mut(&key).ok_or(ERROR_NOT_LOCKED)?;
        let at = locks
            .iter()
            .position(|l| l.owner == owner && l.start == start && l.length == length)
            .ok_or(ERROR_NOT_LOCKED)?;
        locks.remove(at);
        if locks.is_empty() {
            self.files.remove(&key);
        }
        Ok(())
    }

    /// `from` was renamed `to`: its locks are now on `to` (Windows keeps
    /// them with the open file, whatever it is called).
    pub fn rename(&mut self, from: &str, to: &str) {
        let (from, to) = (crate::win32::shares::key(from), crate::win32::shares::key(to));
        if from == to {
            return;
        }
        if let Some(locks) = self.files.remove(&from) {
            self.files.entry(to).or_default().extend(locks);
        }
    }

    /// The handle is closed (or its process ended, `handle` None): its
    /// locks go.
    pub fn release(&mut self, process: u32, handle: Option<u32>) {
        for locks in self.files.values_mut() {
            locks.retain(|l| l.owner.0 != process || handle.is_some_and(|h| l.owner.1 != h));
        }
        self.files.retain(|_, locks| !locks.is_empty());
    }
}

static LOCKS: std::sync::Mutex<FileLocks> = std::sync::Mutex::new(FileLocks::new());

/// The locks of every process (one table, as the files are shared).
pub fn with<R>(f: impl FnOnce(&mut FileLocks) -> R) -> R {
    f(&mut LOCKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// SQLite's lock bytes on Windows: PENDING at 1 GiB, RESERVED after it,
    /// then the SHARED range.
    const PENDING: u64 = 0x4000_0000;
    const SHARED_FIRST: u64 = PENDING + 2;
    const SHARED_SIZE: u64 = 510;

    #[test]
    fn a_reader_keeps_a_second_connection_from_an_exclusive_lock() {
        let mut locks = FileLocks::new();
        let (reader, closer) = ((1, 0x10), (1, 0x20));
        let db = "C:\\Profile\\idb\\x.sqlite";
        assert_eq!(locks.lock(db, reader, SHARED_FIRST, SHARED_SIZE, false), Ok(()));
        assert_eq!(locks.lock(db, closer, SHARED_FIRST, SHARED_SIZE, false), Ok(()), "readers share");
        // The closing connection may not checkpoint and empty the log
        // while the other reads.
        assert_eq!(locks.unlock(db, closer, SHARED_FIRST, SHARED_SIZE), Ok(()));
        assert_eq!(locks.lock(db, closer, SHARED_FIRST, SHARED_SIZE, true), Err(ERROR_LOCK_VIOLATION));
        assert_eq!(locks.unlock(&db.to_uppercase(), reader, SHARED_FIRST, SHARED_SIZE), Ok(()));
        assert_eq!(locks.lock(db, closer, SHARED_FIRST, SHARED_SIZE, true), Ok(()));
        assert_eq!(locks.lock(db, reader, SHARED_FIRST + 7, 1, false), Err(ERROR_LOCK_VIOLATION));
        // Other ranges and other files are free.
        assert_eq!(locks.lock(db, reader, PENDING, 1, true), Ok(()));
        assert_eq!(locks.lock("C:\\other.sqlite", reader, SHARED_FIRST, SHARED_SIZE, true), Ok(()));
    }

    #[test]
    fn an_exclusive_lock_blocks_its_own_handle_too() {
        let mut locks = FileLocks::new();
        let me = (1, 0x10);
        assert_eq!(locks.lock("f", me, 0, 10, true), Ok(()));
        assert_eq!(locks.lock("f", me, 5, 1, false), Err(ERROR_LOCK_VIOLATION));
        assert_eq!(locks.lock("f", me, 10, 1, true), Ok(()), "ranges that only touch do not overlap");
    }

    #[test]
    fn unlock_names_a_lock_exactly_and_close_gives_locks_up() {
        let mut locks = FileLocks::new();
        let (a, b) = ((1, 0x10), (2, 0x10));
        assert_eq!(locks.lock("f", a, 0, 10, true), Ok(()));
        assert_eq!(locks.unlock("f", a, 0, 5), Err(ERROR_NOT_LOCKED));
        assert_eq!(locks.unlock("f", b, 0, 10), Err(ERROR_NOT_LOCKED), "another process's handle");
        locks.release(1, Some(0x10));
        assert_eq!(locks.lock("f", b, 0, 10, true), Ok(()));
        locks.release(2, None);
        assert_eq!(locks.lock("f", a, 0, 10, true), Ok(()));
    }

    #[test]
    fn a_rename_takes_the_locks_along() {
        let mut locks = FileLocks::new();
        let (a, b) = ((1, 0x10), (2, 0x10));
        assert_eq!(locks.lock("/c/dir/old.db", a, 0, 16, true), Ok(()));
        locks.rename("/c/dir/old.db", "/c/DIR/New.db");
        assert_eq!(locks.lock("/c/dir/new.db", b, 0, 16, true), Err(ERROR_LOCK_VIOLATION));
        assert_eq!(locks.lock("/c/dir/old.db", b, 0, 16, true), Ok(()), "a new file under the old name");
        assert_eq!(locks.unlock("/c/dir/new.db", a, 0, 16), Ok(()));
        locks.rename("/c/dir/old.db", "/c/dir/old.db");
        assert_eq!(locks.lock("/c/dir/old.db", a, 0, 16, false), Err(ERROR_LOCK_VIOLATION), "a rename onto itself keeps them");
    }

    // Through the API, against what Windows did (`lock1110.c`'s run,
    // `testdata/lock1110-windows.txt`): a file is one file whatever name
    // reaches it, and files of one name in two places are two (#1110).

    const WINDOWS: &str = include_str!("testdata/lock1110-windows.txt");

    /// What LockFile gave on Windows on the line `who what:` of the
    /// section whose heading starts with `section` ("ok", "err 33").
    fn windows(section: &str, who_what: &str) -> String {
        let mut lines = WINDOWS.lines().skip_while(|l| !l.starts_with(&format!("== {section}"))).skip(1);
        let line = lines
            .by_ref()
            .take_while(|l| !l.starts_with("=="))
            .find(|l| l.starts_with(&format!("{who_what}: lock ")))
            .unwrap_or_else(|| panic!("no `{who_what}` in `{section}`"));
        line[who_what.len() + ": lock ".len()..].split(',').next().unwrap().to_string()
    }

    /// A process of a unit test's own (a default context: #1096) and its
    /// memory.
    struct Process {
        ctx: crate::win32::ApiContext,
        m: crate::win32::nt6::testing::Sparse,
    }

    impl Process {
        fn new() -> Self {
            Self { ctx: crate::win32::ApiContext::default(), m: crate::win32::nt6::testing::Sparse::new(4) }
        }

        /// KERNEL32's `name` with `strings` first (each written out),
        /// then `rest`: its value and last error.
        fn call(&mut self, name: &str, strings: &[&str], rest: &[u32]) -> (u32, u32) {
            use crate::win32::GuestMemory;
            let mut args = Vec::new();
            for (i, text) in strings.iter().enumerate() {
                let at = 0x0001_0000 + 0x4000 * i as u32;
                self.m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
                args.push(at);
            }
            args.extend_from_slice(rest);
            self.ctx.shared.borrow_mut().last_error = 0;
            let name_ = crate::win32::ImportName::ByName(name.into());
            let value = crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, "KERNEL32.dll", &name_, &args, 0).unwrap_or_else(|| panic!("{name}")).value;
            (value, self.ctx.shared.borrow().last_error)
        }

        /// Opened to read and write, sharing everything (as `lock1110.c`).
        fn open(&mut self, path: &str) -> u32 {
            let handle = self.call("CreateFileA", &[path], &[0xC000_0000, 7, 0, 3, 0, 0]).0;
            assert_ne!(handle, u32::MAX, "{path}");
            handle
        }

        /// `lock1110.c`'s try_path, the LockFile of it: bytes 0-15 locked
        /// (and unlocked again) through `path`, as Windows' output says it.
        fn try_lock(&mut self, path: &str) -> String {
            let handle = self.open(path);
            let got = match self.call("LockFile", &[], &[handle, 0, 0, 16, 0]) {
                (0, code) => format!("err {code}"),
                _ => {
                    assert_eq!(self.call("UnlockFile", &[], &[handle, 0, 0, 16, 0]).0, 1);
                    "ok".to_string()
                }
            };
            assert_eq!(self.call("CloseHandle", &[], &[handle]).0, 1);
            got
        }
    }

    const DIR: &str = "C:\\Lock1110Dir";
    const FILE: &str = "C:\\Lock1110Dir\\LockTargetFile1110.data";

    /// `lock1110.c`'s folder on the test's drive C:, with drive Q: the
    /// same folder (its SUBST drive).
    fn lock1110_drive() -> crate::win32::crt::TestDir {
        let drive = crate::win32::crt::TestDir::drive("lock1110");
        let dir = drive.join("Lock1110Dir");
        ::std::fs::create_dir_all(dir.join("other")).unwrap();
        for file in [dir.join("LockTargetFile1110.data"), dir.join("other").join("LockTargetFile1110.data")] {
            ::std::fs::write(file, [0u8; 4096]).unwrap();
        }
        crate::win32::crt::TEST_DRIVES.with(|d| d.borrow_mut().push((b'Q', dir, None)));
        drive
    }

    #[test]
    fn a_lock_meets_every_name_of_its_file_as_on_windows() {
        let _drive = lock1110_drive();
        let names = [
            ("same-path", FILE.to_string()),
            ("other-case", "c:\\LOCK1110DIR\\locktargetfile1110.DATA".to_string()),
            ("short-name", "C:\\LOCK11~1\\LOCKTA~1.DAT".to_string()),
            ("long-prefix", format!("\\\\?\\{FILE}")),
            ("subst-drive", "Q:\\LockTargetFile1110.data".to_string()),
            // (A hard link is another host path: not met yet.)
            ("relative", "LockTargetFile1110.data".to_string()),
        ];
        let (mut me, mut other) = (Process::new(), Process::new());
        assert_ne!(me.ctx.shared.borrow().pid, other.ctx.shared.borrow().pid);
        for process in [&mut me, &mut other] {
            assert_eq!(process.call("SetCurrentDirectoryA", &[DIR], &[]).0, 1);
        }
        for (section, exclusive) in [("a exclusive lock", true), ("a shared lock", false)] {
            let holder = me.open(FILE);
            // LockFileEx(holder, shared or exclusive, 0, 16, 0, &overlapped)
            let overlapped = 0x3000;
            crate::win32::GuestMemory::write_bytes(&mut me.m, overlapped, &[0; 32]).unwrap();
            let flags = if exclusive { 2 } else { 0 };
            let args = [holder, flags, 0, 16, 0, overlapped].map(u64::from);
            assert_eq!(crate::win32::nt::call(&me.ctx, &mut me.m, "LockFileEx", &args).unwrap().wide, Some(1), "{section}");
            for (what, path) in &names {
                for (who, process) in [("same-process", &mut me), ("other-process", &mut other)] {
                    let who_what = format!("{who} {what}");
                    assert_eq!(process.try_lock(path), windows(section, &who_what), "{section}: {who_what} ({path})");
                }
            }
            let what = "same-process same-name-other-folder";
            assert_eq!(me.try_lock("C:\\Lock1110Dir\\other\\LockTargetFile1110.data"), windows(section, what), "{section}: {what}");
            assert_eq!(me.call("CloseHandle", &[], &[holder]).0, 1);
        }
    }

    #[test]
    fn a_locked_files_rename_takes_its_locks_along_as_on_windows() {
        let _drive = lock1110_drive();
        let (mut me, mut other) = (Process::new(), Process::new());
        let section = "rename of the open, locked file";
        let renamed = "C:\\Lock1110Dir\\renamed.data";
        let holder = me.open(FILE);
        assert_eq!(me.call("LockFile", &[], &[holder, 0, 0, 16, 0]).0, 1);
        assert_eq!(me.call("MoveFileExA", &[FILE, renamed], &[0]), (1, 0));
        assert_eq!(me.try_lock(renamed), windows(section, "same-process new-name"));
        assert_eq!(other.try_lock(renamed), windows(section, "other-process new-name"));
        // A new file under the old name: CREATE_NEW.
        let new = me.call("CreateFileA", &[FILE], &[0x4000_0000, 7, 0, 1, 0, 0]).0;
        assert_ne!(new, u32::MAX);
        assert_eq!(me.call("CloseHandle", &[], &[new]).0, 1);
        assert_eq!(me.try_lock(FILE), windows(section, "same-process new-file-under-old-name"));
        assert!(WINDOWS.contains("holder unlock after the rename ok"));
        assert_eq!(me.call("UnlockFile", &[], &[holder, 0, 0, 16, 0]), (1, 0));
        assert_eq!(me.call("CloseHandle", &[], &[holder]).0, 1);
    }

    #[test]
    fn a_process_that_ends_gives_up_its_locks_as_on_windows() {
        let _drive = lock1110_drive();
        let mut me = Process::new();
        {
            // It locks and ends without closing its handle.
            let mut holder = Process::new();
            let handle = holder.open(FILE);
            assert_eq!(holder.call("LockFile", &[], &[handle, 0, 0, 16, 0]).0, 1);
            assert_eq!(me.try_lock(FILE), "err 33", "while it runs");
        }
        let section = "process end";
        assert_eq!(me.try_lock(FILE), windows(section, "same-process after-the-holder-ended"));
    }
}
