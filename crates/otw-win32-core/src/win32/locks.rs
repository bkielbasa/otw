//! Byte-range locks on files (LockFile, LockFileEx, UnlockFile,
//! UnlockFileEx), as Windows keeps them: per file, owned by the open file
//! (and process) that took them, shared or exclusive.
//!
//! An exclusive lock may not overlap any other lock on the file; a shared
//! lock may overlap only shared ones (whoever holds them, the same handle
//! included). An unlock names exactly the range a lock of that open file
//! covers.
//!
//! The owner is the open file, not the handle (#1128): a duplicate of the
//! locking handle in the same process reads and writes in the range and
//! may unlock it, and the lock stays until the process's last handle of
//! that open file is closed (or the process ends). The same open file in
//! another process (DuplicateHandle into it, or a handle a child
//! inherited) is a stranger to the lock, and the other way round; the
//! process's lock goes when its own last handle closes, also by
//! DUPLICATE_CLOSE_SOURCE into another process, whoever else still has
//! the open file (#1182, lock1182.c).
//!
//! The locks are mandatory: ReadFile and WriteFile fail with
//! ERROR_LOCK_VIOLATION in a range an exclusive lock of another owner
//! covers, and WriteFile in a range any shared lock covers, the writer's
//! own included (#1126). So do the C runtime's `_read`, `_write`, `fread`
//! and a stream's flush (EACCES); a handle that appends is checked at the
//! end of the file, where it writes; no bytes meet no lock; and no lock
//! stops SetEndOfFile or a mapped view (#1179).
//!
//! A file is named by the key the share-mode table (`shares`) has for the
//! handle, not by the path the program wrote: every name of the file that
//! comes to the same host file (another case, the 8.3 name, `\\?\`, a
//! relative path, another drive letter for the same folder) meets the
//! same locks, and files of one name on two drives do not. A rename of
//! the open file takes its locks along, as on Windows (#1110). Where the
//! host tells files apart the key is the file itself, so a hard link and
//! a path through a symbolic link meet them too (#1127).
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

/// Who asks: a process and its handle. The table finds the open file the
/// handle is of.
pub type Owner = (u32, u32);

/// Who holds a lock: a process and one of its open files (the open file
/// all of the process's duplicates of a handle name).
type Holder = (u32, u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lock {
    holder: Holder,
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

/// The locks on every file, by the file's `shares::key`.
#[derive(Debug, Default)]
pub struct FileLocks {
    files: BTreeMap<String, Vec<Lock>>,
    /// The open file of each handle that locked something or was
    /// duplicated in its process (any other handle is an open file of its
    /// own, with no locks).
    opens: BTreeMap<Owner, u64>,
    /// The last open file numbered.
    last_open: u64,
}

impl FileLocks {
    pub const fn new() -> Self {
        Self { files: BTreeMap::new(), opens: BTreeMap::new(), last_open: 0 }
    }

    /// The open file `owner`'s handle is of, numbered now if it had no
    /// number.
    fn open_of(&mut self, owner: Owner) -> Holder {
        let last = &mut self.last_open;
        let open = *self.opens.entry(owner).or_insert_with(|| {
            *last += 1;
            *last
        });
        (owner.0, open)
    }

    /// The open file `owner`'s handle is of, if it could hold a lock.
    fn holder(&self, owner: Owner) -> Option<Holder> {
        self.opens.get(&owner).map(|&open| (owner.0, open))
    }

    /// Lock `length` bytes from `start` of `file` for `owner`: granted, or
    /// ERROR_LOCK_VIOLATION when another lock is in the way.
    pub fn lock(&mut self, file: &str, owner: Owner, start: u64, length: u64, exclusive: bool) -> Result<(), u32> {
        let key = crate::win32::shares::key(file);
        let blocked = self.files.get(&key).is_some_and(|locks| locks.iter().any(|held| held.overlaps(start, length) && (exclusive || held.exclusive)));
        if blocked {
            return Err(ERROR_LOCK_VIOLATION);
        }
        let holder = self.open_of(owner);
        self.files.entry(key).or_default().push(Lock { holder, start, length, exclusive });
        Ok(())
    }

    /// Give up the lock of `owner`'s open file on exactly that range
    /// (through the handle that took it or a duplicate of it):
    /// ERROR_NOT_LOCKED when it holds none.
    pub fn unlock(&mut self, file: &str, owner: Owner, start: u64, length: u64) -> Result<(), u32> {
        let key = crate::win32::shares::key(file);
        let holder = self.holder(owner).ok_or(ERROR_NOT_LOCKED)?;
        let locks = self.files.get_mut(&key).ok_or(ERROR_NOT_LOCKED)?;
        let at = locks
            .iter()
            .position(|l| l.holder == holder && l.start == start && l.length == length)
            .ok_or(ERROR_NOT_LOCKED)?;
        locks.remove(at);
        if locks.is_empty() {
            self.files.remove(&key);
        }
        Ok(())
    }

    /// Whether a lock keeps `owner` from reading (`write` false) or
    /// writing `length` bytes from `start` of `file`: an exclusive lock of
    /// another open file (or of the same one in another process) keeps it
    /// from both, a shared lock keeps everyone, its own holder too, from
    /// writing (#1126).
    pub fn blocks(&self, file: &str, owner: Owner, start: u64, length: u64, write: bool) -> bool {
        let Some(locks) = self.files.get(&crate::win32::shares::key(file)) else { return false };
        let holder = self.holder(owner);
        locks.iter().any(|held| held.overlaps(start, length) && if held.exclusive { Some(held.holder) != holder } else { write })
    }

    /// No file has a lock.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// `owner`'s handle was duplicated as `copy` in the same process: the
    /// same open file, so the same locks (#1128). A copy in another
    /// process is not told here: Windows keeps a lock for the process
    /// that took it, and the copy there meets it as any stranger does.
    pub fn duplicate(&mut self, owner: Owner, copy: Owner) {
        if owner.0 == copy.0 && owner != copy {
            let open = self.open_of(owner).1;
            self.opens.insert(copy, open);
        }
    }

    /// The file that was `from` (its `shares::key` as it was before the
    /// move) was renamed `to`: its locks are now on `to` (Windows keeps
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

    /// The handle is closed (or its process ended, `handle` None): the
    /// locks of its open file go when that was the process's last handle
    /// of it.
    pub fn release(&mut self, process: u32, handle: Option<u32>) {
        let gone = match handle {
            Some(handle) => {
                let Some(open) = self.opens.remove(&(process, handle)) else { return };
                if self.opens.range((process, 0)..=(process, u32::MAX)).any(|(_, &other)| other == open) {
                    return;
                }
                Some(open)
            }
            None => {
                self.opens.retain(|owner, _| owner.0 != process);
                None
            }
        };
        if self.files.is_empty() {
            return;
        }
        for locks in self.files.values_mut() {
            locks.retain(|l| l.holder.0 != process || gone.is_some_and(|open| l.holder.1 != open));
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

    /// The rest of the line that starts with `prefix` in the section of
    /// Windows' output whose heading starts with `section`.
    fn windows_rest(section: &str, prefix: &str) -> &'static str {
        rest_in(WINDOWS, section, prefix)
    }

    /// The same of any kept output of Windows.
    fn rest_in(output: &'static str, section: &str, prefix: &str) -> &'static str {
        let mut lines = output.lines().skip_while(|l| !l.starts_with(&format!("== {section}"))).skip(1);
        let line = lines
            .by_ref()
            .take_while(|l| !l.starts_with("=="))
            .find(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("no `{prefix}` in `{section}`"));
        &line[prefix.len()..]
    }

    /// What LockFile gave on Windows on the line `who what:` of the
    /// section whose heading starts with `section` ("ok", "err 33").
    fn windows(section: &str, who_what: &str) -> String {
        windows_rest(section, &format!("{who_what}: lock ")).split(',').next().unwrap().to_string()
    }

    /// What ReadFile and WriteFile gave on that line, in the range and
    /// beside it ("read err 33, write err 33, read-beside ok,
    /// write-beside ok").
    fn windows_io(section: &str, who_what: &str) -> String {
        windows_rest(section, &format!("{who_what}: lock ")).split_once(", ").unwrap().1.to_string()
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
            use crate::kernel::syscall::{Args, SystemCalls};
            use crate::win32::GuestMemory;
            let mut args = Vec::new();
            for (i, text) in strings.iter().enumerate() {
                let at = 0x0001_0000 + 0x4000 * i as u32;
                self.m.write_bytes(at, &crate::win32::nt6::testing::guest_string(name, text)).unwrap();
                args.push(at);
            }
            args.extend_from_slice(rest);
            self.ctx.shared.borrow_mut().last_error = 0;
            let name_ = crate::win32::ImportName::ByName(name.into());
            // (As a program's call comes in: a handle another process
            // passed here is found.)
            let value = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &name_, &Args::narrow(&args), 0).unwrap_or_else(|| panic!("{name}")).value;
            (value, self.ctx.shared.borrow().last_error)
        }

        /// "ok" or "err N", as `lock1110.c`'s res prints a BOOL.
        fn res(&mut self, name: &str, args: &[u32]) -> String {
            match self.call(name, &[], args) {
                (0, code) => format!("err {code}"),
                _ => "ok".to_string(),
            }
        }

        /// DuplicateHandle of `handle` into the process `into` is a
        /// handle of here (this one: GetCurrentProcess's), with the same
        /// access: the copy.
        fn duplicate(&mut self, handle: u32, into: u32) -> u32 {
            use crate::win32::GuestMemory;
            let out = 0x2C00;
            assert_eq!(self.call("DuplicateHandle", &[], &[u32::MAX, handle, into, out, 0, 0, 2]).0, 1);
            let copy = self.m.read_u32(out).unwrap();
            assert_ne!(copy, handle);
            copy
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

        /// `lock1110.c`'s read_at and write_at: ReadFile or WriteFile of
        /// 4 bytes at `at` (an OVERLAPPED's offset), "ok" or "err N". A
        /// call that fails moved no bytes.
        fn io(&mut self, name: &str, handle: u32, at: u32) -> String {
            use crate::win32::GuestMemory;
            let (buffer, count, overlapped) = (0x2000, 0x2800, 0x3000);
            self.m.write_bytes(buffer, b"WXYZ").unwrap();
            self.m.write_bytes(overlapped, &[0; 32]).unwrap();
            self.m.write_u32(overlapped + 8, at).unwrap();
            self.m.write_u32(count, 0xAAAA).unwrap();
            match self.call(name, &[], &[handle, buffer, 4, count, overlapped]) {
                (0, code) => {
                    assert_eq!(self.m.read_u32(count), Some(0), "{name}");
                    format!("err {code}")
                }
                _ => {
                    // (A new, empty file has nothing to read.)
                    assert!(self.m.read_u32(count) == Some(4) || name == "ReadFile", "{name}");
                    "ok".to_string()
                }
            }
        }

        /// `lock1110.c`'s try_path, the rest of it: ReadFile and
        /// WriteFile in the locked range (byte 4) and beside it (byte
        /// 100) through `path`, as Windows' output says it.
        fn try_io(&mut self, path: &str) -> String {
            let handle = self.open(path);
            let (read, write) = (self.io("ReadFile", handle, 4), self.io("WriteFile", handle, 4));
            let (read_beside, write_beside) = (self.io("ReadFile", handle, 100), self.io("WriteFile", handle, 100));
            assert_eq!(self.call("CloseHandle", &[], &[handle]).0, 1);
            format!("read {read}, write {write}, read-beside {read_beside}, write-beside {write_beside}")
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
        ::std::fs::hard_link(dir.join("LockTargetFile1110.data"), dir.join("hardlink.data")).unwrap();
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
            ("hard-link", "C:\\Lock1110Dir\\hardlink.data".to_string()),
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
            // The holder's own handle reads; it writes only under its
            // exclusive lock (#1126).
            let own = format!("ok; its own read {}, write {}", me.io("ReadFile", holder, 4), me.io("WriteFile", holder, 4));
            assert_eq!(own, windows_rest(section, "holder: lock "), "{section}");
            for (what, path) in &names {
                for (who, process) in [("same-process", &mut me), ("other-process", &mut other)] {
                    let who_what = format!("{who} {what}");
                    assert_eq!(process.try_lock(path), windows(section, &who_what), "{section}: {who_what} ({path})");
                    assert_eq!(process.try_io(path), windows_io(section, &who_what), "{section}: {who_what} ({path})");
                }
            }
            let what = "same-process same-name-other-folder";
            assert_eq!(me.try_lock("C:\\Lock1110Dir\\other\\LockTargetFile1110.data"), windows(section, what), "{section}: {what}");
            assert_eq!(me.try_io("C:\\Lock1110Dir\\other\\LockTargetFile1110.data"), windows_io(section, what), "{section}: {what}");
            assert_eq!(me.call("CloseHandle", &[], &[holder]).0, 1);
        }
    }

    // Share modes, locks and the file's index through a hard link and
    // through a symbolic link to the file's folder, against what Windows
    // did (`share1127.c`'s run, `testdata/share1127-windows.txt`): the
    // file is one file, but deleting is a matter of the name (#1127).

    const SHARE1127: &str = include_str!("testdata/share1127-windows.txt");
    const S_DIR: &str = "C:\\Share1127Dir";
    const S_FILE: &str = "C:\\Share1127Dir\\target.data";
    const S_NAMES: [(&str, &str); 5] = [
        ("same-path", S_FILE),
        ("hard-link", "C:\\Share1127Dir\\hardlink.data"),
        ("symlinked-folder", "C:\\Share1127Via\\target.data"),
        ("hard-link-in-symlinked-folder", "C:\\Share1127Via\\hardlink.data"),
        ("other-file", "C:\\Share1127Dir\\other.data"),
    ];

    /// `share1127.c`'s files on the test's drive C:; the folder on the
    /// host.
    fn share1127_drive() -> (crate::win32::crt::TestDir, ::std::path::PathBuf) {
        let drive = crate::win32::crt::TestDir::drive("share1127");
        let dir = drive.join("Share1127Dir");
        ::std::fs::create_dir_all(&dir).unwrap();
        ::std::fs::write(dir.join("target.data"), [0u8; 4096]).unwrap();
        ::std::fs::write(dir.join("other.data"), [0u8; 4096]).unwrap();
        ::std::fs::hard_link(dir.join("target.data"), dir.join("hardlink.data")).unwrap();
        ::std::os::unix::fs::symlink(&dir, drive.join("Share1127Via")).unwrap();
        (drive, dir)
    }

    impl Process {
        /// `share1127.c`'s try_open: CreateFile of an existing file with
        /// `access`, sharing everything.
        fn try_open(&mut self, path: &str, access: u32) -> String {
            match self.call("CreateFileA", &[path], &[access, 7, 0, 3, 0, 0]) {
                (u32::MAX, code) => format!("err {code}"),
                (handle, _) => {
                    assert_eq!(self.call("CloseHandle", &[], &[handle]).0, 1);
                    "ok".to_string()
                }
            }
        }

        /// "ok" or "err N" of a call that names files.
        fn res_of(&mut self, name: &str, paths: &[&str]) -> String {
            match self.call(name, paths, &[]) {
                (0, code) => format!("err {code}"),
                _ => "ok".to_string(),
            }
        }
    }

    #[test]
    fn share_modes_are_the_files_and_deleting_is_the_names_as_on_windows() {
        let (_drive, dir) = share1127_drive();
        let mut me = Process::new();
        let holders = [
            ("read, sharing nothing", 0x8000_0000, 0),
            ("read and write, sharing read", 0xC000_0000, 1),
            ("read, sharing read and write (not delete)", 0x8000_0000, 3),
            ("read, sharing everything", 0x8000_0000, 7),
            ("attributes only, sharing nothing", 0, 0),
        ];
        let (spare, moved) = (format!("{S_DIR}\\spare.data"), format!("{S_DIR}\\moved.data"));
        for (what, access, share) in holders {
            let section = format!("holder opens the file to {what}");
            let holder = me.call("CreateFileA", &[S_FILE], &[access, share, 0, 3, 0, 0]).0;
            assert_ne!(holder, u32::MAX, "{section}");
            for (name, path) in S_NAMES {
                let got = format!(
                    "read {}, write {}, attributes {}, delete-access {}",
                    me.try_open(path, 0x8000_0000),
                    me.try_open(path, 0x4000_0000),
                    me.try_open(path, 0),
                    me.try_open(path, 0x0001_0000)
                );
                assert_eq!(got, rest_in(SHARE1127, &section, &format!("{name}: ")), "{section}: {name}");
            }
            // A second hard link (made on the host: OTW makes none),
            // moved and deleted while the holder has the file open.
            ::std::fs::hard_link(dir.join("target.data"), dir.join("spare.data")).unwrap();
            let got = format!(
                "make ok, move {}, delete {}, delete unmoved {}",
                me.res_of("MoveFileA", &[&spare, &moved]),
                me.res_of("DeleteFileA", &[&moved]),
                me.res_of("DeleteFileA", &[&spare])
            );
            assert_eq!(got, rest_in(SHARE1127, &section, "spare hard link: "), "{section}");
            // The name the holder opened.
            let mut got = format!("move {}", me.res_of("MoveFileA", &[S_FILE, &moved]));
            if got == "move ok" {
                got += &format!(", move back {}", me.res_of("MoveFileA", &[&moved, S_FILE]));
            }
            let deleted = me.res_of("DeleteFileA", &[S_FILE]);
            got += &format!(", delete {deleted}");
            assert_eq!(got, rest_in(SHARE1127, &section, "own name: "), "{section}");
            assert_eq!(me.call("CloseHandle", &[], &[holder]).0, 1);
            if deleted == "ok" {
                // (The file again, as it was.)
                let _ = ::std::fs::remove_file(dir.join("target.data"));
                ::std::fs::remove_file(dir.join("hardlink.data")).unwrap();
                ::std::fs::write(dir.join("target.data"), [0u8; 4096]).unwrap();
                ::std::fs::hard_link(dir.join("target.data"), dir.join("hardlink.data")).unwrap();
            }
        }
    }

    #[test]
    fn a_lock_meets_a_hard_link_and_a_symlinked_folder_as_on_windows() {
        let (_drive, _dir) = share1127_drive();
        let mut me = Process::new();
        let section = "an exclusive lock on bytes 0-15 through the file's path";
        let holder = me.open(S_FILE);
        assert_eq!(me.call("LockFile", &[], &[holder, 0, 0, 16, 0]).0, 1);
        for (name, path) in S_NAMES {
            let handle = me.open(path);
            let lock = me.res("LockFile", &[handle, 0, 0, 16, 0]);
            if lock == "ok" {
                assert_eq!(me.call("UnlockFile", &[], &[handle, 0, 0, 16, 0]).0, 1);
            }
            let got = format!("lock {lock}, read {}", me.io("ReadFile", handle, 4));
            assert_eq!(me.call("CloseHandle", &[], &[handle]).0, 1);
            assert_eq!(got, rest_in(SHARE1127, section, &format!("{name}: ")), "{name}");
        }
        assert_eq!(me.call("CloseHandle", &[], &[holder]).0, 1);
    }

    #[test]
    fn a_files_index_and_links_are_the_same_by_every_name_as_on_windows() {
        use crate::win32::GuestMemory;
        let (_drive, _dir) = share1127_drive();
        let mut me = Process::new();
        let section = "GetFileInformationByHandle, against the file's own";
        // BY_HANDLE_FILE_INFORMATION: the volume at 28, the links at 40,
        // the index at 44 and 48.
        fn info(me: &mut Process, path: &str) -> (u32, u32, (u32, u32)) {
            let (handle, out) = (me.call("CreateFileA", &[path], &[0x8000_0000, 7, 0, 3, 0, 0]).0, 0x2400);
            assert_ne!(handle, u32::MAX, "{path}");
            assert_eq!(me.call("GetFileInformationByHandle", &[], &[handle, out]).0, 1);
            let mut word = |at| me.m.read_u32(out + at).unwrap();
            // (The handle stays open, as the probe's first does: a second
            // handle is the same file.)
            (word(28), word(40), (word(44), word(48)))
        }
        let own = info(&mut me, S_FILE);
        assert_eq!(format!("ok, links {}", own.1), rest_in(SHARE1127, section, "own: "));
        let said = |me: &mut Process, path: &str| {
            let (volume, links, index) = info(me, path);
            let same = |same| if same { "same" } else { "other" };
            format!("ok, volume {}, index {}, links {links}", same(volume == own.0), same(index == own.2))
        };
        for (name, path) in S_NAMES {
            assert_eq!(said(&mut me, path), rest_in(SHARE1127, section, &format!("{name}: ")), "{name}");
        }
        assert_eq!(said(&mut me, S_FILE), rest_in(SHARE1127, section, "second handle while the first is open: "));
        assert_eq!(me.res_of("DeleteFileA", &[S_NAMES[1].1]), rest_in(SHARE1127, section, "delete the hard link: "));
        assert_eq!(said(&mut me, S_FILE), rest_in(SHARE1127, section, "same-path after the link is deleted: "));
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
        assert_eq!(me.try_io(renamed), windows_io(section, "same-process new-name"));
        assert_eq!(other.try_lock(renamed), windows(section, "other-process new-name"));
        assert_eq!(other.try_io(renamed), windows_io(section, "other-process new-name"));
        // A new file under the old name: CREATE_NEW, 256 bytes of 0 (as
        // the probe writes: a read at 4 of an empty one is ERROR_HANDLE_EOF,
        // #1191).
        let new = me.call("CreateFileA", &[FILE], &[0x4000_0000, 7, 0, 1, 0, 0]).0;
        assert_ne!(new, u32::MAX);
        crate::win32::GuestMemory::write_bytes(&mut me.m, 0x4000, &[0; 256]).unwrap();
        assert_eq!(me.call("WriteFile", &[], &[new, 0x4000, 256, 0x2800, 0]).0, 1);
        assert_eq!(me.call("CloseHandle", &[], &[new]).0, 1);
        assert_eq!(me.try_lock(FILE), windows(section, "same-process new-file-under-old-name"));
        assert_eq!(me.try_io(FILE), windows_io(section, "same-process new-file-under-old-name"));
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
            assert_eq!(me.try_io(FILE), "read err 33, write err 33, read-beside ok, write-beside ok", "while it runs");
        }
        let section = "process end";
        assert_eq!(me.try_lock(FILE), windows(section, "same-process after-the-holder-ended"));
        assert_eq!(me.try_io(FILE), windows_io(section, "same-process after-the-holder-ended"));
    }

    #[test]
    fn a_lock_is_its_open_files_whichever_handle_of_the_process_names_it() {
        let mut locks = FileLocks::new();
        let (first, copy, other, child) = ((1, 0x10), (1, 0x20), (1, 0x30), (2, 0x10));
        assert_eq!(locks.lock("f", first, 0, 16, true), Ok(()));
        locks.duplicate(first, copy);
        // Another process's copy is no part of it.
        locks.duplicate(first, child);
        for write in [false, true] {
            assert!(!locks.blocks("f", copy, 4, 4, write), "the duplicate");
            assert!(locks.blocks("f", other, 4, 4, write), "another open of the file");
            assert!(locks.blocks("f", child, 4, 4, write), "the copy in another process");
        }
        assert_eq!(locks.lock("f", copy, 0, 16, true), Err(ERROR_LOCK_VIOLATION), "locked is locked");
        assert_eq!(locks.unlock("f", child, 0, 16), Err(ERROR_NOT_LOCKED));
        assert_eq!(locks.unlock("f", other, 0, 16), Err(ERROR_NOT_LOCKED));
        // Closing either handle keeps the lock; the last one gives it up.
        locks.release(1, Some(first.1));
        assert!(locks.blocks("f", other, 4, 4, false), "the duplicate is open");
        assert_eq!(locks.unlock("f", copy, 0, 16), Ok(()), "the duplicate unlocks");
        assert!(locks.is_empty());
        // Taken through the duplicate, with a duplicate of the duplicate.
        let third = (1, 0x40);
        locks.duplicate(copy, third);
        assert_eq!(locks.lock("f", third, 0, 16, true), Ok(()));
        locks.release(1, Some(third.1));
        assert!(locks.blocks("f", other, 4, 4, false) && !locks.blocks("f", copy, 4, 4, true));
        // A handle that names nothing here changes nothing.
        locks.release(1, Some(0x99));
        locks.release(2, Some(child.1));
        assert!(!locks.is_empty());
        locks.release(1, Some(copy.1));
        assert!(locks.is_empty(), "the last handle of the open file");
        // The handle's number, used again, is a new open file.
        assert_eq!(locks.lock("f", other, 0, 16, true), Ok(()));
        assert!(locks.blocks("f", first, 4, 4, false) && locks.blocks("f", copy, 4, 4, false));
        // A process that ends takes its locks and its handles with it.
        locks.duplicate(other, first);
        locks.release(1, None);
        assert!(locks.is_empty());
        assert_eq!(locks.lock("f", other, 0, 16, true), Ok(()));
        assert!(locks.blocks("f", first, 4, 4, false), "no duplicate any more");
    }

    #[test]
    fn a_duplicate_of_the_locking_handle_shares_its_lock_as_on_windows() {
        let _drive = lock1110_drive();
        let section = "close: a duplicate of the locking handle";
        let mut me = Process::new();
        let lock = [0, 0, 16, 0];
        let args = |handle: u32| [&[handle][..], &lock[..]].concat();
        let after = |me: &mut Process, what: &str| {
            let who_what = format!("same-process {what}");
            assert_eq!(me.try_lock(FILE), windows(section, &who_what), "{who_what}");
            assert_eq!(me.try_io(FILE), windows_io(section, &who_what), "{who_what}");
        };
        // The locking handle is closed first, then the duplicate unlocks.
        let holder = me.open(FILE);
        assert_eq!(me.res("LockFile", &args(holder)), windows_rest(section, "lock "));
        let copy = me.duplicate(holder, u32::MAX);
        let io = format!("read {}, write {}", me.io("ReadFile", copy, 4), me.io("WriteFile", copy, 4));
        assert_eq!(io, windows_rest(section, "duplicate: "));
        assert_eq!(me.res("LockFile", &args(copy)), windows_rest(section, "duplicate: lock again "));
        assert_eq!(me.res("CloseHandle", &[holder]), windows_rest(section, "close the locking handle "));
        after(&mut me, "after-close-with-duplicate-open");
        assert_eq!(me.res("UnlockFile", &args(copy)), windows_rest(section, "unlock through the duplicate "));
        after(&mut me, "after-unlock-through-duplicate");
        assert_eq!(me.res("CloseHandle", &[copy]), "ok");
        // The duplicate unlocks while the locking handle is open.
        let holder = me.open(FILE);
        assert_eq!(me.res("LockFile", &args(holder)), "ok");
        let copy = me.duplicate(holder, u32::MAX);
        assert_eq!(me.res("UnlockFile", &args(copy)), windows_rest(section, "unlock through the duplicate (locking handle open) "));
        after(&mut me, "after-unlock-through-duplicate-first");
        assert_eq!(me.res("UnlockFile", &args(holder)), "err 158", "unlocked once");
        for handle in [copy, holder] {
            assert_eq!(me.res("CloseHandle", &[handle]), "ok");
        }
        // The duplicate is closed: the lock stays until the other is.
        let holder = me.open(FILE);
        assert_eq!(me.res("LockFile", &args(holder)), "ok");
        let copy = me.duplicate(holder, u32::MAX);
        assert_eq!(me.res("CloseHandle", &[copy]), windows_rest(section, "close the duplicate "));
        after(&mut me, "after-closing-the-duplicate");
        assert_eq!(me.res("CloseHandle", &[holder]), "ok");
        after(&mut me, "after-closing-both");
        // DUPLICATE_CLOSE_SOURCE: the copy is all that is left of the
        // open file, and has its lock.
        let holder = me.open(FILE);
        assert_eq!(me.res("LockFile", &args(holder)), "ok");
        assert_eq!(me.call("DuplicateHandle", &[], &[u32::MAX, holder, u32::MAX, 0x2C00, 0, 0, 3]).0, 1);
        let copy = crate::win32::GuestMemory::read_u32(&mut me.m, 0x2C00).unwrap();
        assert_eq!(me.try_lock(FILE), "err 33");
        assert_eq!(me.io("WriteFile", copy, 4), "ok");
        assert_eq!(me.res("UnlockFile", &args(copy)), "ok");
        assert_eq!(me.res("CloseHandle", &[copy]), "ok");
        assert!(with(|locks| locks.opens.keys().all(|owner| owner.0 != me.ctx.shared.borrow().pid)), "nothing kept of closed handles");
    }

    #[test]
    fn a_handle_duplicated_into_another_process_is_a_stranger_to_the_lock_as_on_windows() {
        let _drive = lock1110_drive();
        let section = "a handle duplicated into another process";
        let mut me = Process::new();
        let holder = me.open(FILE);
        assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), windows_rest(section, "lock "));
        // The child closes its copy, or ends with it open.
        for (closes, what) in [(true, "after-the-child-closed-the-duplicate"), (false, "after-the-child-ended-holding-the-duplicate")] {
            {
                let mut child = Process::new();
                let process = crate::win32::sync::open_process(&me.ctx, child.ctx.shared.borrow().pid);
                let copy = me.duplicate(holder, process);
                let prefix = "duplicated-into-child: ";
                let io = format!("read {}, write {}, read-beside {}", child.io("ReadFile", copy, 4), child.io("WriteFile", copy, 4), child.io("ReadFile", copy, 100));
                assert_eq!(io, windows_rest(section, prefix), "{what}");
                assert_eq!(child.res("LockFile", &[copy, 0, 0, 16, 0]), windows_rest(section, &format!("{prefix}lock again ")), "{what}");
                assert_eq!(child.res("UnlockFile", &[copy, 0, 0, 16, 0]), windows_rest(section, &format!("{prefix}unlock ")), "{what}");
                assert_eq!(child.res("LockFile", &[copy, 32, 0, 16, 0]), windows_rest(section, &format!("{prefix}lock beside ")), "{what}");
                if closes {
                    assert_eq!(child.res("CloseHandle", &[copy]), windows_rest(section, &format!("{prefix}close ")));
                }
                assert_eq!(me.res("CloseHandle", &[process]), "ok");
            }
            let who_what = format!("same-process {what}");
            assert_eq!(me.try_lock(FILE), windows(section, &who_what), "{what}");
            assert_eq!(me.try_io(FILE), windows_io(section, &who_what), "{what}");
            // The child's own lock beside went with its handle or with it.
            let beside = me.open(FILE);
            assert_eq!(me.res("LockFile", &[beside, 32, 0, 16, 0]), windows_rest(section, "same-process: lock beside (bytes 32-47) "), "{what}");
            assert_eq!(me.res("CloseHandle", &[beside]), "ok");
        }
        assert_eq!(me.res("UnlockFile", &[holder, 0, 0, 16, 0]), windows_rest(section, "holder unlock "));
        assert_eq!(me.res("CloseHandle", &[holder]), "ok");
    }

    /// The C runtime's rename is a move as MoveFile's is: the locks of
    /// the open file are on its new name (and its share modes: the lock
    /// is found through them).
    #[test]
    fn the_c_runtimes_rename_takes_the_locks_along() {
        let _drive = lock1110_drive();
        let (mut me, mut other) = (Process::new(), Process::new());
        let renamed = "C:\\Lock1110Dir\\crt-renamed.data";
        let holder = me.open(FILE);
        assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), "ok");
        for (at, path) in [(0x1_0000, FILE), (0x1_4000, renamed)] {
            crate::win32::GuestMemory::write_bytes(&mut me.m, at, &[path.as_bytes(), &[0]].concat()).unwrap();
        }
        assert_eq!(crate::win32::ucrt::call(&me.ctx, &mut me.m, "rename", &[0x1_0000, 0x1_4000]).unwrap().wide, Some(0));
        for process in [&mut me, &mut other] {
            assert_eq!(process.try_lock(renamed), "err 33");
            assert_eq!(process.try_io(renamed), "read err 33, write err 33, read-beside ok, write-beside ok");
        }
        // A new file under the old name (CREATE_NEW) has no locks.
        let new = me.call("CreateFileA", &[FILE], &[0x4000_0000, 7, 0, 1, 0, 0]).0;
        assert_ne!(new, u32::MAX);
        assert_eq!(me.res("CloseHandle", &[new]), "ok");
        assert_eq!(me.try_lock(FILE), "ok");
        assert_eq!(me.io("WriteFile", holder, 4), "ok");
        assert_eq!(me.res("UnlockFile", &[holder, 0, 0, 16, 0]), "ok");
        assert_eq!(other.try_lock(renamed), "ok");
        assert_eq!(me.res("CloseHandle", &[holder]), "ok");
    }

    #[test]
    fn a_lock_keeps_reads_and_writes_out_of_its_range() {
        let mut locks = FileLocks::new();
        let (a, b) = ((1, 0x10), (1, 0x20));
        assert!(locks.is_empty());
        assert_eq!(locks.lock("f", a, 16, 16, true), Ok(()));
        assert!(!locks.is_empty());
        for write in [false, true] {
            assert!(locks.blocks("F", b, 20, 4, write), "another handle, in the range");
            assert!(locks.blocks("f", b, 0, 17, write), "reaching into the range");
            assert!(locks.blocks("f", b, 31, 100, write), "from its last byte on");
            assert!(!locks.blocks("f", b, 0, 16, write), "ending where it starts");
            assert!(!locks.blocks("f", b, 32, 4, write), "starting where it ends");
            assert!(!locks.blocks("f", b, 20, 0, write), "no bytes");
            assert!(!locks.blocks("f", a, 20, 4, write), "its owner");
            assert!(!locks.blocks("g", b, 20, 4, write), "another file");
        }
        assert_eq!(locks.unlock("f", a, 16, 16), Ok(()));
        assert_eq!(locks.lock("f", a, 16, 16, false), Ok(()));
        for owner in [a, b] {
            assert!(!locks.blocks("f", owner, 20, 4, false), "a shared lock lets everyone read");
            assert!(locks.blocks("f", owner, 20, 4, true), "and no one write, its owner neither");
            assert!(!locks.blocks("f", owner, 32, 4, true));
        }
        locks.release(1, Some(0x10));
        assert!(!locks.blocks("f", b, 20, 4, true));
    }

    /// The read or write is refused where the file's position is, the
    /// position stays, and the old (_lread, _lwrite) and native calls
    /// say it their way.
    #[test]
    fn a_refused_read_or_write_leaves_the_position_and_names_the_lock() {
        use crate::win32::GuestMemory;
        let _drive = lock1110_drive();
        let mut me = Process::new();
        let (holder, reader) = (me.open(FILE), me.open(FILE));
        assert_eq!(me.call("LockFile", &[], &[holder, 16, 0, 16, 0]).0, 1);
        let (buffer, count) = (0x2000, 0x2800);
        me.m.write_bytes(buffer, b"WXYZ").unwrap();
        // Bytes 12-15 are free; the position is then 16, in the range.
        assert_eq!(me.call("SetFilePointer", &[], &[reader, 12, 0, 0]).0, 12);
        assert_eq!(me.call("ReadFile", &[], &[reader, buffer, 4, count, 0]), (1, 0));
        for name in ["ReadFile", "WriteFile"] {
            assert_eq!(me.call(name, &[], &[reader, buffer, 4, count, 0]), (0, ERROR_LOCK_VIOLATION), "{name}");
            assert_eq!(me.call(name, &[], &[reader, buffer, 0, count, 0]), (1, 0), "{name} of no bytes");
        }
        for name in ["_lread", "_lwrite"] {
            assert_eq!(me.call(name, &[], &[reader, buffer, 4]), (u32::MAX, ERROR_LOCK_VIOLATION), "{name}");
        }
        assert_eq!(me.call("SetFilePointer", &[], &[reader, 0, 0, 1]).0, 16, "where it was");
        // NtReadFile/NtWriteFile(file, 0, 0, 0, &status block, buffer, 4,
        // &offset, 0): STATUS_FILE_LOCK_CONFLICT.
        let (status_block, offset) = (0x2900, 0x2A00);
        me.m.write_bytes(offset, &20u64.to_le_bytes()).unwrap();
        for name in ["NtReadFile", "NtWriteFile"] {
            let args = [reader, 0, 0, 0, status_block, buffer, 4, offset, 0].map(u64::from);
            let status = crate::win32::nt::call(&me.ctx, &mut me.m, name, &args).unwrap().wide;
            assert_eq!(status, Some(0xC000_0054), "{name}");
            assert_eq!(me.m.read_u32(status_block), Some(0xC000_0054), "{name}");
        }
        // Unlocked, both go through.
        assert_eq!(me.call("UnlockFile", &[], &[holder, 16, 0, 16, 0]).0, 1);
        assert_eq!(me.io("ReadFile", reader, 16), "ok");
        assert_eq!(me.io("WriteFile", reader, 16), "ok");
        for handle in [holder, reader] {
            assert_eq!(me.call("CloseHandle", &[], &[handle]).0, 1);
        }
    }

    // What lock1110.c left out (#1179), as lock1179.c saw it on Windows
    // Server 2025 and 2022 (run 50805920567): the C runtime's own I/O, a
    // handle that appends, no bytes, ranges that only reach into a lock or
    // lie past the end of the file, where a refused call leaves the
    // position, and SetEndOfFile (which no lock stops).

    const LOCK1179: &str = include_str!("testdata/lock1179-windows.txt");
    const FILE1179: &str = "C:\\Lock1179Dir\\target.data";

    /// Every line of `section` of lock1179's output that starts with
    /// `  label: `, the rest of each.
    fn lock1179(section: &str, label: &str) -> Vec<&'static str> {
        let prefix = format!("  {label}: ");
        let lines = LOCK1179.lines().skip_while(|l| !l.starts_with(&format!("== {section}"))).skip(1);
        let found: Vec<_> = lines.take_while(|l| !l.starts_with("==")).filter_map(|l| l.strip_prefix(&prefix)).collect();
        assert!(!found.is_empty(), "no `{label}` in `{section}`");
        found
    }

    /// The first of them.
    fn lock1179_one(section: &str, label: &str) -> &'static str {
        lock1179(section, label)[0]
    }

    /// `lock1179.c`'s file, 4096 zero bytes, on the test's drive C:.
    fn lock1179_drive() -> crate::win32::crt::TestDir {
        let drive = crate::win32::crt::TestDir::drive("lock1179");
        let dir = drive.join("Lock1179Dir");
        ::std::fs::create_dir_all(&dir).unwrap();
        ::std::fs::write(dir.join("target.data"), [0u8; 4096]).unwrap();
        drive
    }

    const COUNT: u32 = 0x2800;
    const OVERLAPPED: u32 = 0x3000;
    const BUFFER: u32 = 0x8000;
    /// What `lock1179.c` leaves in the count a call does not write.
    const UNTOUCHED: u32 = 12345;

    impl Process {
        /// `lock1179.c`'s STEP: `name(args)`, then "ok" or "err N", the
        /// bytes moved, the file's size (through `holder`) and `h`'s
        /// position.
        fn step(&mut self, holder: u32, h: u32, name: &str, args: &[u32]) -> String {
            use crate::win32::GuestMemory;
            self.m.write_u32(COUNT, UNTOUCHED).unwrap();
            let got = match self.call(name, &[], args) {
                (0, code) => format!("err {code}"),
                _ => "ok".to_string(),
            };
            let moved = self.m.read_u32(COUNT).unwrap();
            let size = self.call("GetFileSize", &[], &[holder, 0]).0;
            let position = self.call("SetFilePointer", &[], &[h, 0, 0, 1]).0;
            format!("{got}, moved {moved}, size {size}, position {position}")
        }

        /// ReadFile or WriteFile of `length` bytes of `h`, at an
        /// OVERLAPPED's offset `at` (high and low) or, with none, at its
        /// position: the arguments.
        fn rw(&mut self, h: u32, length: u32, at: Option<(u32, u32)>) -> Vec<u32> {
            use crate::win32::GuestMemory;
            self.m.write_bytes(BUFFER, &[b'W'; 8192]).unwrap();
            let overlapped = match at {
                Some((high, low)) => {
                    self.m.write_bytes(OVERLAPPED, &[0; 32]).unwrap();
                    self.m.write_u32(OVERLAPPED + 8, low).unwrap();
                    self.m.write_u32(OVERLAPPED + 12, high).unwrap();
                    OVERLAPPED
                }
                None => 0,
            };
            vec![h, BUFFER, length, COUNT, overlapped]
        }

        fn seek(&mut self, h: u32, to: u32) {
            assert_eq!(self.call("SetFilePointer", &[], &[h, to, 0, 0]).0, to);
        }

        /// `lock1179.c`'s resize, through the holder.
        fn resize(&mut self, holder: u32, to: u32) {
            self.seek(holder, to);
            assert_eq!(self.call("SetEndOfFile", &[], &[holder]).0, 1);
        }

        /// A C runtime call (the UCRT's): its value.
        fn ucrt(&mut self, name: &str, args: &[u64]) -> i64 {
            crate::win32::ucrt::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() as i64
        }

        /// errno and _doserrno.
        fn errno(&mut self) -> (u32, u32) {
            use crate::win32::GuestMemory;
            let at = self.ucrt("_errno", &[]) as u32;
            (self.m.read_u32(at).unwrap(), self.m.read_u32(at + 4).unwrap())
        }

        fn clear_errno(&mut self) {
            use crate::win32::GuestMemory;
            let at = self.ucrt("_errno", &[]) as u32;
            self.m.write_bytes(at, &[0; 8]).unwrap();
        }

        /// `lock1179.c`'s crt line of a call's value `r`.
        fn crt_line(&mut self, r: i64) -> String {
            let (errno, doserrno) = if r < 0 { self.errno() } else { (0, 0) };
            format!("{r}, errno {errno}, _doserrno {doserrno}")
        }

        /// `path` and `mode` written out (at 0x10000 and 0x14000).
        fn strings(&mut self, path: &str, mode: &str) {
            use crate::win32::GuestMemory;
            self.m.write_bytes(0x1_0000, &[path.as_bytes(), &[0]].concat()).unwrap();
            self.m.write_bytes(0x1_4000, &[mode.as_bytes(), &[0]].concat()).unwrap();
        }

        /// `_open(FILE1179, flags)`.
        fn crt_open(&mut self, flags: u64) -> u64 {
            self.strings(FILE1179, "");
            let fd = self.ucrt("_open", &[0x1_0000, flags, 0]);
            assert!(fd >= 3, "{fd}");
            fd as u64
        }

        /// `fopen(FILE1179, mode)`.
        fn crt_fopen(&mut self, mode: &str) -> u64 {
            self.strings(FILE1179, mode);
            let file = self.ucrt("fopen", &[0x1_0000, 0x1_4000]);
            assert_ne!(file, 0);
            file as u64
        }

        /// `_read` or `_write` of `bytes.len()` bytes of `fd` at `at`
        /// (`bytes` written out to write): `crt_line` of it.
        fn crt_io(&mut self, name: &str, fd: u64, at: u64, bytes: &[u8]) -> String {
            use crate::win32::GuestMemory;
            self.m.write_bytes(BUFFER, bytes).unwrap();
            self.clear_errno();
            assert_eq!(self.ucrt("_lseek", &[fd, at, 0]), at as i64);
            let r = self.ucrt(name, &[fd, u64::from(BUFFER), bytes.len() as u64]);
            self.crt_line(r)
        }

        /// fread or fwrite of 4 bytes of `file` (fseek'd to `at` first,
        /// unless None): what it gave, ferror, errno, _doserrno and ftell.
        fn crt_stream(&mut self, name: &str, file: u64, at: Option<u64>) -> String {
            use crate::win32::GuestMemory;
            self.m.write_bytes(BUFFER, b"WXYZ").unwrap();
            self.clear_errno();
            if let Some(at) = at {
                assert_eq!(self.ucrt("fseek", &[file, at, 0]), 0);
            }
            let got = self.ucrt(name, &[u64::from(BUFFER), 1, 4, file]);
            let (errno, doserrno) = self.errno();
            let error = self.ucrt("ferror", &[file]);
            let told = self.ucrt("ftell", &[file]);
            format!("{got}, ferror {error}, errno {errno}, _doserrno {doserrno}, ftell {told}")
        }
    }

    const BINARY: u64 = 0x8000;
    const TEXT: u64 = 0x4000;
    const RDWR: u64 = 2;

    #[test]
    fn the_c_runtimes_reads_and_writes_meet_a_lock_as_on_windows() {
        let _drive = lock1179_drive();
        let mut me = Process::new();
        let section = "the C runtime";
        let holder = me.open(FILE1179);
        assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), "ok");
        assert_eq!(me.res("LockFile", &[holder, 1000, 0, 16, 0]), "ok");

        // Descriptors, binary and text: -1, EACCES and
        // ERROR_LOCK_VIOLATION in the lock (or reaching into it), the
        // position where it was; no bytes and beside it go through.
        let fd = me.crt_open(RDWR | BINARY);
        for (label, name, at, bytes) in [
            ("_read 4 at 4", "_read", 4, &b"...."[..]),
            ("_write 4 at 4", "_write", 4, b"WXYZ"),
            ("_read 0 at 4", "_read", 4, b""),
            ("_write 0 at 4", "_write", 4, b""),
            ("_read 4 at 100", "_read", 100, b"...."),
            ("_write 4 at 100", "_write", 100, b"WXYZ"),
            ("_read 8 at 12 (bytes 12-19, partly locked)", "_read", 12, b"........"),
        ] {
            assert_eq!(me.crt_io(name, fd, at, bytes), lock1179_one(section, label), "{label}");
            if at == 4 && !bytes.is_empty() {
                assert_eq!(me.ucrt("_lseek", &[fd, 0, 1]).to_string(), lock1179_one(section, "position after"), "{label}");
                assert_eq!(me.ctx.shared.borrow().last_error, ERROR_LOCK_VIOLATION, "{label}: as ReadFile and WriteFile say it");
            }
        }
        assert_eq!(me.ucrt("_close", &[fd]), 0);
        let fd = me.crt_open(RDWR | TEXT);
        assert_eq!(me.crt_io("_read", fd, 4, b"...."), lock1179_one(section, "text mode: _read 4 at 4"));
        assert_eq!(me.crt_io("_write", fd, 4, b"WX\nZ"), lock1179_one(section, "text mode: _write 4 at 4"));
        assert_eq!(me.ucrt("_close", &[fd]), 0);

        // Streams: a fill reads a whole buffer (4096 bytes), so a lock
        // anywhere in it fails the fread (the error flag, not the end);
        // a buffered fwrite fails when it is flushed.
        let file = me.crt_fopen("r+b");
        assert_eq!(me.crt_stream("fread", file, Some(4)), lock1179_one(section, "fread 4 at 4"));
        me.ucrt("clearerr", &[file]);
        assert_eq!(me.crt_stream("fread", file, Some(100)), lock1179_one(section, "fread 4 at 100"));
        me.ucrt("clearerr", &[file]);
        assert_eq!(
            me.crt_stream("fread", file, Some(900)),
            lock1179_one(section, "fread 4 at 900 (its buffer would reach the lock at 1000)")
        );
        me.ucrt("clearerr", &[file]);
        let fwrite = me.crt_stream("fwrite", file, Some(4));
        // (Windows' line has the first three.)
        let windows = lock1179_one(section, "fwrite 4 at 4");
        assert!(fwrite.starts_with(windows), "{fwrite} / {windows}");
        let flushed = me.ucrt("fflush", &[file]);
        let ((errno, doserrno), error, told) = (me.errno(), me.ucrt("ferror", &[file]), me.ucrt("ftell", &[file]));
        assert_eq!(format!("{flushed}, ferror {error}, errno {errno}, _doserrno {doserrno}, ftell {told}"), lock1179_one(section, "then fflush"));
        me.ucrt("clearerr", &[file]);
        let fwrite = me.crt_stream("fwrite", file, Some(200));
        let (flushed, error) = (me.ucrt("fflush", &[file]), me.ucrt("ferror", &[file]));
        let written = fwrite.split(',').next().unwrap();
        assert_eq!(format!("{written}, fflush {flushed}, ferror {error}"), lock1179_one(section, "fwrite 4 at 200"));
        me.ucrt("clearerr", &[file]);
        assert_eq!(me.ucrt("setvbuf", &[file, 0, 4, 0]), 0); // _IONBF
        assert_eq!(me.crt_stream("fwrite", file, Some(4)), lock1179_one(section, "unbuffered: fwrite 4 at 4"));
        me.ucrt("clearerr", &[file]);
        assert_eq!(me.crt_stream("fread", file, Some(4)), lock1179_one(section, "unbuffered: fread 4 at 4"));
        me.clear_errno();
        let closed = me.ucrt("fclose", &[file]);
        assert_eq!(format!("{closed}, errno {}", me.errno().0), lock1179_one(section, "fclose"));
        // fclose of a stream whose buffered write a lock refuses.
        let file = me.crt_fopen("r+b");
        me.crt_stream("fwrite", file, Some(4));
        me.clear_errno();
        let closed = me.ucrt("fclose", &[file]);
        let (errno, doserrno) = me.errno();
        assert_eq!(
            format!("{closed}, errno {errno}, _doserrno {doserrno}"),
            rest_in(LOCK1179, section, "fclose with a buffered write at 4 not flushed: ")
        );
        assert_eq!(me.res("CloseHandle", &[holder]), "ok");
    }

    #[test]
    fn a_handle_that_appends_meets_a_lock_at_the_end_of_the_file_as_on_windows() {
        let _drive = lock1179_drive();
        let mut me = Process::new();
        let section = "append-only writes";
        let holder = me.open(FILE1179);
        assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), "ok");
        // FILE_APPEND_DATA alone, sharing everything, OPEN_EXISTING.
        let app = me.call("CreateFileA", &[FILE1179], &[4, 7, 0, 3, 0, 0]).0;
        assert_ne!(app, u32::MAX);
        let rw = me.open(FILE1179);
        assert_eq!(me.res("LockFile", &[holder, 4096, 0, 16, 0]), "ok");
        // Refused at the end, wherever its position (0) or an OVERLAPPED
        // offset puts it, and left at the end.
        for (label, at) in [
            ("append-only WriteFile 4", None),
            ("append-only WriteFile 4 with an OVERLAPPED offset of 200", Some((0, 200))),
            ("append-only WriteFile 4 with an OVERLAPPED offset of 4 (locked)", Some((0, 4))),
        ] {
            let args = me.rw(app, 4, at);
            assert_eq!(me.step(holder, app, "WriteFile", &args), lock1179_one(section, label), "{label}");
        }
        // FILE_WRITE_TO_END_OF_FILE: the end, too.
        let args = me.rw(rw, 4, Some((u32::MAX, u32::MAX)));
        let label = "read-write handle, WriteFile 4 at OVERLAPPED 0xFFFFFFFF:0xFFFFFFFF (the end)";
        assert_eq!(me.step(holder, rw, "WriteFile", &args), lock1179_one(section, label));
        me.seek(rw, 200);
        let args = me.rw(rw, 4, None);
        assert_eq!(me.step(holder, rw, "WriteFile", &args), lock1179_one(section, "read-write handle at 200, WriteFile 4"));
        // The C runtime's _O_APPEND and fopen's "a".
        let fd = me.crt_open(1 | 8 | BINARY); // _O_WRONLY | _O_APPEND
        me.clear_errno();
        let r = me.ucrt("_write", &[fd, u64::from(BUFFER), 4]);
        assert_eq!(me.crt_line(r), lock1179_one(section, "_O_APPEND _write 4"));
        assert_eq!(me.call("GetFileSize", &[], &[holder, 0]).0.to_string(), rest_in(LOCK1179, section, "  size "));
        assert_eq!(me.ucrt("_close", &[fd]), 0);
        let file = me.crt_fopen("ab");
        assert_eq!(me.ucrt("fwrite", &[u64::from(BUFFER), 1, 4, file]), 4);
        me.clear_errno();
        let flushed = me.ucrt("fflush", &[file]);
        let ((errno, doserrno), error, size) = (me.errno(), me.ucrt("ferror", &[file]), me.call("GetFileSize", &[], &[holder, 0]).0);
        assert_eq!(
            format!("4, fflush {flushed}, ferror {error}, errno {errno}, _doserrno {doserrno}, size {size}"),
            lock1179_one(section, "fopen ab: fwrite 4")
        );
        me.ucrt("clearerr", &[file]);
        me.ucrt("fclose", &[file]);
        // Unlocked at the end, it appends (bytes 0-15, where its position
        // is, are no matter).
        assert_eq!(me.res("UnlockFile", &[holder, 4096, 0, 16, 0]), "ok");
        let args = me.rw(app, 4, None);
        let label = "then append-only WriteFile 4 (bytes 0-15 still locked, the position 0)";
        assert_eq!(me.step(holder, app, "WriteFile", &args), lock1179_one(section, label));
        for handle in [rw, app] {
            assert_eq!(me.res("CloseHandle", &[handle]), "ok");
        }
        me.resize(holder, 4096);

        // Its own shared lock at the end keeps it from appending, its own
        // exclusive one not.
        let app = me.call("CreateFileA", &[FILE1179], &[5, 7, 0, 3, 0, 0]).0;
        let windows = lock1179(section, "its WriteFile 4");
        for (exclusive, windows) in [(0, windows[0]), (2, windows[1])] {
            // (The OVERLAPPED says 4096 to LockFileEx and UnlockFileEx.)
            me.rw(app, 4, Some((0, 4096)));
            assert_eq!(me.res("LockFileEx", &[app, exclusive, 0, 16, 0, OVERLAPPED]), "ok");
            let write = me.rw(app, 4, None);
            assert_eq!(me.step(holder, app, "WriteFile", &write), windows, "exclusive {exclusive}");
            assert_eq!(me.res("UnlockFileEx", &[app, 0, 16, 0, OVERLAPPED]), "ok");
            me.resize(holder, 4096);
        }
        for handle in [app, holder] {
            assert_eq!(me.res("CloseHandle", &[handle]), "ok");
        }
    }

    #[test]
    fn no_bytes_part_of_a_lock_and_the_bytes_past_the_end_as_on_windows() {
        let _drive = lock1179_drive();
        let mut me = Process::new();
        let section = "zero bytes, partial overlaps, past the end";
        let (holder, other) = (me.open(FILE1179), me.open(FILE1179));
        assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), "ok");
        assert_eq!(me.res("LockFile", &[holder, 5000, 0, 16, 0]), "ok");
        // (label, ReadFile or WriteFile, length, OVERLAPPED offset or the
        // position to seek to first)
        let steps: [(&str, &str, u32, Result<u32, u32>); 13] = [
            // No bytes meet no lock, and an OVERLAPPED offset leaves the
            // position where it was.
            ("ReadFile 0 at 4", "ReadFile", 0, Ok(4)),
            ("WriteFile 0 at 4", "WriteFile", 0, Ok(4)),
            ("ReadFile 0 at the position 4 (no OVERLAPPED)", "ReadFile", 0, Err(4)),
            ("WriteFile 0 at the position 4 (no OVERLAPPED)", "WriteFile", 0, Err(4)),
            // Reaching into a lock is refused.
            ("ReadFile 8 at 12 (12-19)", "ReadFile", 8, Ok(12)),
            ("WriteFile 8 at 12 (12-19)", "WriteFile", 8, Ok(12)),
            ("ReadFile 4 at 16 (just past)", "ReadFile", 4, Ok(16)),
            // The whole length asked is checked, past the end too.
            ("ReadFile 4 at 5000 (locked, past the end at 4096)", "ReadFile", 4, Ok(5000)),
            ("ReadFile 8192 at 0 (starting in the lock)", "ReadFile", 8192, Ok(0)),
            ("ReadFile 8000 at 100 (free bytes, then past the end over the lock at 5000)", "ReadFile", 8000, Ok(100)),
            ("ReadFile 900 at 100 (free bytes, then the lock at 1000... none: free)", "ReadFile", 900, Ok(100)),
            ("WriteFile 4 at 5000 (locked, past the end)", "WriteFile", 4, Ok(5000)),
            ("WriteFile 4 at 4500 (free, past the end)", "WriteFile", 4, Ok(4500)),
        ];
        for (label, name, length, at) in steps {
            let args = match at {
                Ok(offset) => me.rw(other, length, Some((0, offset))),
                Err(position) => {
                    me.seek(other, position);
                    me.rw(other, length, None)
                }
            };
            assert_eq!(me.step(holder, other, name, &args), lock1179_one(section, label), "{label}");
        }
        me.resize(holder, 4096);
        assert_eq!(me.res("UnlockFile", &[holder, 5000, 0, 16, 0]), "ok");

        // A refused call moved the position to its OVERLAPPED's offset,
        // and left it without one.
        let section = "where a refused read or write leaves the position";
        for (label, name, from, at) in [
            ("at 1000, ReadFile 4 with an OVERLAPPED offset of 4", "ReadFile", 1000, Some((0, 4))),
            ("at 1000, WriteFile 4 with an OVERLAPPED offset of 4", "WriteFile", 1000, Some((0, 4))),
            ("at 4, ReadFile 4", "ReadFile", 4, None),
            ("at 4, WriteFile 4", "WriteFile", 4, None),
            ("at 1000, ReadFile 4 with an OVERLAPPED offset of 200 (free)", "ReadFile", 1000, Some((0, 200))),
        ] {
            me.seek(other, from);
            let args = me.rw(other, 4, at);
            assert_eq!(me.step(holder, other, name, &args), lock1179_one(section, label), "{label}");
        }
        for handle in [other, holder] {
            assert_eq!(me.res("CloseHandle", &[handle]), "ok");
        }
    }

    #[test]
    fn set_end_of_file_goes_across_locks_as_on_windows() {
        let _drive = lock1179_drive();
        let mut me = Process::new();
        let section = "SetEndOfFile across a lock";
        let (holder, other) = (me.open(FILE1179), me.open(FILE1179));
        assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), "ok");
        let end_at = |me: &mut Process, h: u32, label: &str, at: u32| {
            me.seek(h, at);
            assert_eq!(me.step(holder, h, "SetEndOfFile", &[h]), lock1179_one(section, label), "{label}");
            me.resize(holder, 4096);
        };
        end_at(&mut me, other, "to 8 (inside the lock 0-15)", 8);
        end_at(&mut me, other, "to 0 (cutting off the whole lock 0-15)", 0);
        assert_eq!(me.res("LockFile", &[holder, 1000, 0, 16, 0]), "ok");
        end_at(&mut me, other, "to 500 (cutting off the lock 1000-1015)", 500);
        assert_eq!(me.res("UnlockFile", &[holder, 1000, 0, 16, 0]), "ok");
        assert_eq!(me.res("LockFile", &[holder, 5000, 0, 16, 0]), "ok");
        end_at(&mut me, other, "to 8192 (growing over the lock 5000-5015)", 8192);
        end_at(&mut me, other, "to 5008 (growing into it)", 5008);
        assert_eq!(me.res("UnlockFile", &[holder, 5000, 0, 16, 0]), "ok");
        // Under a shared lock: anyone's, its holder's too; and the
        // holder's own write of no bytes goes, of four not.
        assert_eq!(me.res("UnlockFile", &[holder, 0, 0, 16, 0]), "ok");
        crate::win32::GuestMemory::write_bytes(&mut me.m, OVERLAPPED, &[0; 32]).unwrap();
        assert_eq!(me.res("LockFileEx", &[holder, 0, 0, 16, 0, OVERLAPPED]), "ok");
        end_at(&mut me, other, "other handle, to 8", 8);
        end_at(&mut me, holder, "the holder itself, to 8", 8);
        let args = me.rw(holder, 0, Some((0, 4)));
        assert_eq!(me.step(holder, holder, "WriteFile", &args), lock1179_one(section, "the holder's own WriteFile 0 at 4"));
        let args = me.rw(holder, 4, Some((0, 4)));
        assert_eq!(me.step(holder, holder, "WriteFile", &args), lock1179_one(section, "the holder's own WriteFile 4 at 4"));
        for handle in [other, holder] {
            assert_eq!(me.res("CloseHandle", &[handle]), "ok");
        }
    }

    // An inherited handle, DuplicateHandle with DUPLICATE_CLOSE_SOURCE into
    // another process, the C runtime's rename of an open file and delete
    // access through one name of a file against another name, against what
    // Windows did (`lock1182.c`'s run, `testdata/lock1182-windows.txt`,
    // #1182).

    const LOCK1182: &str = include_str!("testdata/lock1182-windows.txt");
    const FILE1182: &str = "C:\\Lock1182Dir\\target.data";
    const MOVED1182: &str = "C:\\Lock1182Dir\\moved.data";
    const LINK1182: &str = "C:\\Lock1182Dir\\hardlink.data";

    /// The lines of `section` of lock1182's output, each with its newline.
    fn lock1182(section: &str) -> String {
        let lines = LOCK1182.lines().skip_while(|l| *l != format!("== {section}")).skip(1);
        let found: String = lines.take_while(|l| !l.is_empty()).map(|l| format!("{l}\n")).collect();
        assert!(!found.is_empty(), "no `{section}`");
        found
    }

    /// `lock1182.c`'s file, 4096 zero bytes, on the test's drive C:; the
    /// folder on the host.
    fn lock1182_drive() -> (crate::win32::crt::TestDir, ::std::path::PathBuf) {
        let drive = crate::win32::crt::TestDir::drive("lock1182");
        let dir = drive.join("Lock1182Dir");
        ::std::fs::create_dir_all(&dir).unwrap();
        ::std::fs::write(dir.join("target.data"), [0u8; 4096]).unwrap();
        (drive, dir)
    }

    impl Process {
        /// `lock1182.c`'s stranger: a read at `at` through a handle of
        /// this process opened now.
        fn stranger(&mut self, at: u32) -> String {
            let handle = self.open(FILE1182);
            let read = self.io("ReadFile", handle, at);
            assert_eq!(self.res("CloseHandle", &[handle]), "ok");
            read
        }

        /// DuplicateHandle of `handle` into the process `into` (a handle
        /// of here) with `options`: its result and the copy.
        fn duplicate_with(&mut self, handle: u32, into: u32, options: u32) -> (String, u32) {
            use crate::win32::GuestMemory;
            let got = self.res("DuplicateHandle", &[u32::MAX, handle, into, 0x2C00, 0, 0, options]);
            (got, self.m.read_u32(0x2C00).unwrap())
        }
    }

    #[test]
    fn an_inherited_handle_is_a_stranger_to_its_parents_lock_as_on_windows() {
        use ::std::fmt::Write;
        use crate::win32::GuestMemory;
        let _drive = lock1182_drive();
        let mut parent = Process::new();
        // SECURITY_ATTRIBUTES { 12, NULL, bInheritHandle TRUE }
        let sa = 0x2E00;
        for (i, value) in [12, 0, 1].into_iter().enumerate() {
            parent.m.write_u32(sa + 4 * i as u32, value).unwrap();
        }
        let h = parent.call("CreateFileA", &[FILE1182], &[0xC000_0000, 7, sa, 3, 0, 0]).0;
        assert_ne!(h, u32::MAX);
        let range = |at: u32| [h, at, 0, 16, 0];
        let mut out = String::new();
        writeln!(out, "parent: lock 0 {}", parent.res("LockFile", &range(0))).unwrap();
        // CreateProcess with bInheritHandles: the child has the handle by
        // its number.
        let options = crate::win32::LaunchOptions { inherit: true, ..Default::default() };
        let mut started = crate::win32::spawn::prepare(&parent.ctx, b"C:\\LOCK1182.EXE", b"LOCK1182.EXE child", b"", options, true);
        let ctx = crate::win32::ApiContext { shared: started.state(), ..Default::default() };
        let mut child = Process { ctx, m: crate::win32::nt6::testing::Sparse::new(4) };
        assert_ne!(child.ctx.shared.borrow().pid, parent.ctx.shared.borrow().pid);
        writeln!(out, "child: start ok").unwrap();
        writeln!(out, "child: read 4 {}, write 4 {}", child.io("ReadFile", h, 4), child.io("WriteFile", h, 4)).unwrap();
        writeln!(out, "parent's own handle: read 4 {}, write 4 {}", parent.io("ReadFile", h, 4), parent.io("WriteFile", h, 4)).unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        writeln!(out, "child: unlock 0 {}", child.res("UnlockFile", &range(0))).unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        writeln!(out, "parent: unlock 0 {}", parent.res("UnlockFile", &range(0))).unwrap();
        writeln!(out, "child: lock 64 {}", child.res("LockFile", &range(64))).unwrap();
        writeln!(out, "parent's own handle: read 68 {}, write 68 {}", parent.io("ReadFile", h, 68), parent.io("WriteFile", h, 68)).unwrap();
        writeln!(out, "parent stranger: read 68 {}", parent.stranger(68)).unwrap();
        writeln!(out, "parent: unlock 64 {}", parent.res("UnlockFile", &range(64))).unwrap();
        writeln!(out, "parent: lock 128 {}", parent.res("LockFile", &range(128))).unwrap();
        // The parent's lock goes with its handle; the child's stays.
        writeln!(out, "parent: close {}", parent.res("CloseHandle", &[h])).unwrap();
        writeln!(out, "parent stranger: read 132 {}, read 68 {}", parent.stranger(132), parent.stranger(68)).unwrap();
        writeln!(out, "child: read 132 {}, read 68 {}", child.io("ReadFile", h, 132), child.io("ReadFile", h, 68)).unwrap();
        writeln!(out, "child: unlock 128 {}", child.res("UnlockFile", &range(128))).unwrap();
        writeln!(out, "child: close {}", child.res("CloseHandle", &[h])).unwrap();
        writeln!(out, "parent stranger: read 132 {}, read 68 {}", parent.stranger(132), parent.stranger(68)).unwrap();
        assert_eq!(out, lock1182("an inherited handle of a locked file"));
    }

    #[test]
    fn duplicate_close_source_into_another_process_gives_the_lock_up_as_on_windows() {
        use ::std::fmt::Write;
        let _drive = lock1182_drive();
        let (mut parent, mut child) = (Process::new(), Process::new());
        let process = crate::win32::sync::open_process(&parent.ctx, child.ctx.shared.borrow().pid);
        let range = |h: u32, at: u32| [h, at, 0, 16, 0];
        let (same_access, close_source) = (2, 1);

        let mut out = String::new();
        let g = parent.open(FILE1182);
        writeln!(out, "parent: lock 0 {}", parent.res("LockFile", &range(g, 0))).unwrap();
        let (got, c) = parent.duplicate_with(g, process, same_access | close_source);
        writeln!(out, "parent: duplicate {got}").unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        writeln!(out, "child: read 4 {}, write 4 {}", child.io("ReadFile", c, 4), child.io("WriteFile", c, 4)).unwrap();
        writeln!(out, "child: unlock 0 {}", child.res("UnlockFile", &range(c, 0))).unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        writeln!(out, "child: lock 64 {}", child.res("LockFile", &range(c, 64))).unwrap();
        writeln!(out, "parent stranger: read 68 {}", parent.stranger(68)).unwrap();
        writeln!(out, "child: close {}", child.res("CloseHandle", &[c])).unwrap();
        writeln!(out, "parent stranger: read 4 {}, read 68 {}", parent.stranger(4), parent.stranger(68)).unwrap();
        assert_eq!(out, lock1182("DuplicateHandle with DUPLICATE_CLOSE_SOURCE into the child"));

        let mut out = String::new();
        let g = parent.open(FILE1182);
        writeln!(out, "parent: lock 0 {}", parent.res("LockFile", &range(g, 0))).unwrap();
        let (got, c) = parent.duplicate_with(g, process, same_access);
        writeln!(out, "parent: duplicate {got}").unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        writeln!(out, "parent: close {}", parent.res("CloseHandle", &[g])).unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        let read = child.io("ReadFile", c, 4);
        let unlock = child.res("UnlockFile", &range(c, 0));
        writeln!(out, "child: read 4 {read}, unlock 0 {unlock}, close {}", child.res("CloseHandle", &[c])).unwrap();
        assert_eq!(out, lock1182("DuplicateHandle into the child, then the parent closes its handle"));

        let mut out = String::new();
        let g = parent.open(FILE1182);
        writeln!(out, "parent: lock 0 {}", parent.res("LockFile", &range(g, 0))).unwrap();
        let (got, g2) = parent.duplicate_with(g, u32::MAX, same_access);
        writeln!(out, "parent: own duplicate {got}").unwrap();
        let (got, c) = parent.duplicate_with(g, process, same_access | close_source);
        writeln!(out, "parent: duplicate {got}").unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        writeln!(out, "parent's own duplicate: read 4 {}", parent.io("ReadFile", g2, 4)).unwrap();
        writeln!(out, "parent: close its duplicate {}", parent.res("CloseHandle", &[g2])).unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        let read = child.io("ReadFile", c, 4);
        let unlock = child.res("UnlockFile", &range(c, 0));
        writeln!(out, "child: read 4 {read}, unlock 0 {unlock}, close {}", child.res("CloseHandle", &[c])).unwrap();
        writeln!(out, "parent stranger: read 4 {}", parent.stranger(4)).unwrap();
        assert_eq!(out, lock1182("DUPLICATE_CLOSE_SOURCE into the child while the parent keeps a duplicate of its own"));
        assert_eq!(parent.res("CloseHandle", &[process]), "ok");
    }

    #[test]
    fn the_c_runtimes_rename_of_a_file_open_without_share_delete_fails_as_on_windows() {
        use ::std::fmt::Write;
        use crate::win32::GuestMemory;
        let (_drive, dir) = lock1182_drive();
        let mut me = Process::new();
        let line = |me: &mut Process, what: &str| {
            let mut line = format!("{what}: ");
            for (name, from, to) in [("rename", 0x1_0000, 0x1_4000), ("_wrename", 0x1_8000, 0x1_C000)] {
                // rename's and _wrename's paths: narrow at 0x10000 and
                // 0x14000, wide at 0x18000 and 0x1C000 (where `call`
                // writes its strings too).
                for (at, path) in [(0x1_0000, FILE1182), (0x1_4000, MOVED1182)] {
                    me.m.write_bytes(at, &[path.as_bytes(), &[0]].concat()).unwrap();
                    let wide: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                    me.m.write_bytes(at + 0x8000, &wide).unwrap();
                }
                me.clear_errno();
                let r = me.ucrt(name, &[from, to]);
                write!(line, "{}{name} {}", if name == "rename" { "" } else { "; " }, me.crt_line(r)).unwrap();
                if r == 0 {
                    write!(line, ", back {}", me.ucrt(name, &[to, from])).unwrap();
                }
            }
            let moved = me.res_of("MoveFileA", &[FILE1182, MOVED1182]);
            write!(line, "; MoveFile {moved}").unwrap();
            if moved == "ok" {
                write!(line, ", back {}", me.res_of("MoveFileA", &[MOVED1182, FILE1182])).unwrap();
            }
            line + "\n"
        };
        let holders = [
            ("read, sharing read and write (not delete)", 0x8000_0000, 3),
            ("read and write, sharing nothing", 0xC000_0000, 0),
            ("read, sharing everything", 0x8000_0000, 7),
            ("attributes only, sharing nothing", 0, 0),
            ("delete, sharing read and write", 0x0001_0000, 3),
        ];
        let mut out = line(&mut me, "not open");
        for (what, access, share) in holders {
            let holder = me.call("CreateFileA", &[FILE1182], &[access, share, 0, 3, 0, 0]).0;
            assert_ne!(holder, u32::MAX, "{what}");
            writeln!(out, "holder ({what}): open ok").unwrap();
            out += &line(&mut me, what);
            assert_eq!(me.res("CloseHandle", &[holder]), "ok");
        }
        ::std::fs::write(dir.join("moved.data"), [0u8; 4096]).unwrap();
        out += &line(&mut me, "the new name is there");
        let holder = me.call("CreateFileA", &[MOVED1182], &[0x8000_0000, 3, 0, 3, 0, 0]).0;
        assert_ne!(holder, u32::MAX);
        writeln!(out, "holder of the new name (read, sharing read and write): open ok").unwrap();
        out += &line(&mut me, "the new name is there and open");
        assert_eq!(me.res("CloseHandle", &[holder]), "ok");
        // The file's handles are asked before the new name is found taken.
        let holder = me.call("CreateFileA", &[FILE1182], &[0x8000_0000, 3, 0, 3, 0, 0]).0;
        assert_ne!(holder, u32::MAX);
        writeln!(out, "holder of the file (read, sharing read and write): open ok").unwrap();
        out += &line(&mut me, "the new name is there and the file is open");
        assert_eq!(me.res("CloseHandle", &[holder]), "ok");
        assert_eq!(out, lock1182("the C runtime's rename while the file is open"));
    }

    #[test]
    fn delete_access_through_one_name_meets_only_that_name_as_on_windows() {
        use ::std::fmt::Write;
        let (_drive, dir) = lock1182_drive();
        ::std::fs::hard_link(dir.join("target.data"), dir.join("hardlink.data")).unwrap();
        let mut me = Process::new();
        let (all, rw, delete, read) = (7, 3, 0x0001_0000, 0x8000_0000);
        let holders = [
            ("target, delete, sharing everything", FILE1182, delete, all),
            ("target, delete, sharing read and write", FILE1182, delete, rw),
            ("target, read and delete, sharing everything", FILE1182, read | delete, all),
            ("target, read and delete, sharing read and write", FILE1182, read | delete, rw),
            ("hard link, delete, sharing everything", LINK1182, delete, all),
            ("target, read, sharing everything", FILE1182, read, all),
        ];
        let opens = [
            ("hard-link read sharing read+write", LINK1182, read, rw),
            ("hard-link read sharing all", LINK1182, read, all),
            ("hard-link attributes sharing nothing", LINK1182, 0, 0),
            ("hard-link read sharing nothing", LINK1182, read, 0),
            ("hard-link delete sharing read+write", LINK1182, delete, rw),
            ("hard-link delete sharing all", LINK1182, delete, all),
            ("target read sharing read+write", FILE1182, read, rw),
            ("target delete sharing all", FILE1182, delete, all),
        ];
        let mut out = "hard link: ok\n".to_string();
        for (what, path, access, share) in holders {
            let holder = me.call("CreateFileA", &[path], &[access, share, 0, 3, 0, 0]).0;
            assert_ne!(holder, u32::MAX, "{what}");
            writeln!(out, "holder ({what}): open ok").unwrap();
            for (what, path, access, share) in opens {
                let got = match me.call("CreateFileA", &[path], &[access, share, 0, 3, 0, 0]) {
                    (u32::MAX, code) => format!("err {code}"),
                    (handle, _) => {
                        assert_eq!(me.res("CloseHandle", &[handle]), "ok");
                        "ok".to_string()
                    }
                };
                writeln!(out, "  {what}: {got}").unwrap();
            }
            assert_eq!(me.res("CloseHandle", &[holder]), "ok");
        }
        assert_eq!(out, lock1182("a holder with delete access through one name, new opens through the other"));
    }

    // MoveFile, MoveFileEx and MoveFileWithProgress onto a name that is
    // taken, against what Windows did (`move1199.c`'s run,
    // `testdata/move1199-windows.txt`, #1199).

    const MOVE1199: &str = include_str!("testdata/move1199-windows.txt");

    #[test]
    fn moving_onto_a_taken_name_fails_or_replaces_as_on_windows() {
        use ::std::fmt::Write;
        use crate::win32::GuestMemory;
        const DIR: &str = "C:\\Move1199Dir";
        let (from, to, inner) = (format!("{DIR}\\from.data"), format!("{DIR}\\to.data"), format!("{DIR}\\to.data\\inner.data"));
        let (from_dir, from_upper) = (format!("{DIR}\\fromdir"), format!("{DIR}\\FROM.DATA"));
        let drive = crate::win32::crt::TestDir::drive("move1199");
        // (Directories made and removed on the host: a unit test's calls
        // reach KERNEL32's file functions, not its directory ones.)
        let host = |path: &str| drive.join(path.trim_start_matches("C:\\").replace('\\', "/"));
        ::std::fs::create_dir_all(host(DIR)).unwrap();
        let mut me = Process::new();
        let write_file = |me: &mut Process, path: &str, c: u8| {
            let h = me.call("CreateFileA", &[path], &[0x4000_0000, 0, 0, 2, 0, 0]).0;
            assert_ne!(h, u32::MAX, "{path}");
            me.m.write_bytes(0x2_0000, &[c]).unwrap();
            assert_eq!(me.res("WriteFile", &[h, 0x2_0000, 1, 0x2_0010, 0]), "ok");
            assert_eq!(me.res("CloseHandle", &[h]), "ok");
        };
        // `move1199.c`'s clear, setup and what.
        let clear = |me: &mut Process| {
            for file in [&from, &inner, &format!("{to}\\x.data"), &to, &format!("{from_dir}\\x.data")] {
                me.call("SetFileAttributesA", &[file], &[0x80]);
                me.call("DeleteFileA", &[file], &[]);
            }
            for dir in [&to, &from_dir, &from] {
                let _ = ::std::fs::remove_dir(host(dir));
            }
        };
        let what = |me: &mut Process, path: &str| -> String {
            let attributes = me.call("GetFileAttributesA", &[path], &[]).0;
            if attributes == u32::MAX {
                return "-".into();
            }
            if attributes & 0x10 != 0 {
                return "dir".into();
            }
            let h = me.call("CreateFileA", &[path], &[0x8000_0000, 7, 0, 3, 0, 0]).0;
            me.m.write_bytes(0x2_0000, b"?").unwrap();
            if h != u32::MAX {
                me.res("ReadFile", &[h, 0x2_0000, 1, 0x2_0010, 0]);
                me.res("CloseHandle", &[h]);
            }
            let c = char::from(me.m.read_bytes(0x2_0000, 1).unwrap()[0]);
            format!("{c}{}", if attributes & 1 != 0 { "(ro)" } else { "" })
        };
        // (MoveFileWithProgress by its W function: the one programs call,
        // wrapped onto the A function with its flags.)
        let wide = |me: &mut Process, path: &str, at: u32| {
            let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            me.m.write_bytes(at, &units).unwrap();
        };
        let calls: [(&str, &str, Option<u32>); 6] = [
            ("MoveFile", "MoveFileA", None),
            ("MoveFileEx 0", "MoveFileExA", Some(0)),
            ("MoveFileEx REPLACE", "MoveFileExA", Some(1)),
            ("MoveFileEx COPY", "MoveFileExA", Some(2)),
            ("MoveFileWithProgress 0", "MoveFileWithProgressW", Some(0)),
            ("MoveFileWithProgress REPLACE", "MoveFileWithProgressW", Some(1)),
        ];
        // What is at the new name: nothing, a file, a read-only one, a
        // hidden one, an empty directory, one with a file in it.
        #[derive(Clone, Copy, PartialEq)]
        enum At { None, File, ReadOnly, Hidden, EmptyDir, FullDir }
        // Who holds what open: (the new name or the moved one, access, share).
        let (read, delete, attributes) = (0x8000_0000, 0x0001_0000, 0x80);
        let cases: [(&str, bool, At, Option<(bool, u32, u32)>, Option<&str>); 18] = [
            ("a file onto a free name", false, At::None, None, None),
            ("a file onto a file", false, At::File, None, None),
            ("a file onto a read-only file", false, At::ReadOnly, None, None),
            ("a file onto a hidden file", false, At::Hidden, None, None),
            ("a file onto an empty directory", false, At::EmptyDir, None, None),
            ("a file onto a directory with a file in it", false, At::FullDir, None, None),
            ("a file onto a file open for read, sharing read and write", false, At::File, Some((true, read, 3)), None),
            ("a file onto a file open for read, sharing everything", false, At::File, Some((true, read, 7)), None),
            ("a file onto a file open for delete, sharing everything", false, At::File, Some((true, delete, 7)), None),
            ("a file onto a file open for attributes only, sharing nothing", false, At::File, Some((true, attributes, 0)), None),
            ("a file open for read, sharing read and write, onto a free name", false, At::None, Some((false, read, 3)), None),
            ("a file open for read, sharing read and write, onto a file", false, At::File, Some((false, read, 3)), None),
            ("a file open for read, sharing everything, onto a file", false, At::File, Some((false, read, 7)), None),
            ("a directory onto a free name", true, At::None, None, None),
            ("a directory onto a file", true, At::File, None, None),
            ("a directory onto an empty directory", true, At::EmptyDir, None, None),
            ("a file onto its own name", false, At::None, None, Some(from.as_str())),
            ("a file onto its own name in capitals", false, At::None, None, Some(from_upper.as_str())),
        ];
        let mut out = String::new();
        for (title, directory, at, holder, to_override) in cases {
            writeln!(out, "{title}").unwrap();
            let source = if directory { from_dir.as_str() } else { from.as_str() };
            let target = to_override.unwrap_or(&to);
            for (column, name, flags) in calls {
                clear(&mut me);
                if directory {
                    ::std::fs::create_dir(host(&from_dir)).unwrap();
                    write_file(&mut me, &format!("{from_dir}\\x.data"), b'S');
                } else {
                    write_file(&mut me, &from, b'S');
                }
                match at {
                    At::None => {}
                    At::File | At::ReadOnly | At::Hidden => write_file(&mut me, &to, b'T'),
                    At::EmptyDir | At::FullDir => ::std::fs::create_dir(host(&to)).unwrap(),
                }
                match at {
                    At::ReadOnly => assert_eq!(me.call("SetFileAttributesA", &[&to], &[1]).0, 1),
                    At::Hidden => assert_eq!(me.call("SetFileAttributesA", &[&to], &[2]).0, 1),
                    At::FullDir => write_file(&mut me, &inner, b'T'),
                    _ => {}
                }
                let held = holder.map(|(on_target, access, share)| {
                    let (h, code) = me.call("CreateFileA", &[if on_target { &to } else { &from }], &[access, share, 0, 3, 0, 0]);
                    if h == u32::MAX {
                        writeln!(out, "  (holder not open: {code})").unwrap();
                    }
                    h
                });
                let result = match (name, flags) {
                    ("MoveFileWithProgressW", Some(flags)) => {
                        wide(&mut me, source, 0x2_1000);
                        wide(&mut me, target, 0x2_3000);
                        me.res(name, &[0x2_1000, 0x2_3000, 0, 0, flags])
                    }
                    (_, Some(flags)) => match me.call(name, &[source, target], &[flags]) {
                        (0, code) => format!("err {code}"),
                        _ => "ok".to_string(),
                    },
                    (_, None) => me.res_of(name, &[source, target]),
                };
                if let Some(h) = held.filter(|&h| h != u32::MAX) {
                    assert_eq!(me.res("CloseHandle", &[h]), "ok");
                }
                let (a, b) = (what(&mut me, source), what(&mut me, target));
                writeln!(out, "  {column}: {result}; from {a}, to {b}").unwrap();
            }
        }
        clear(&mut me);
        let windows: String = MOVE1199.lines().skip(1).map(|l| format!("{l}\n")).collect();
        assert_eq!(out, windows);
    }

    // The share modes of a handle a child holds once its parent closed
    // its own (inherited, passed as a standard handle, duplicated into
    // it), against what Windows did (`share1198.c`'s run,
    // `testdata/share1198-windows.txt`, #1198).

    const SHARE1198: &str = include_str!("testdata/share1198-windows.txt");
    const FILE1198: &str = "C:\\Share1198Dir\\target.data";
    const OTHER1198: &str = "C:\\Share1198Dir\\other.data";
    const MOVED1198: &str = "C:\\Share1198Dir\\moved.data";

    /// `share1198.c`'s two files, on the test's drive C:; the folder on
    /// the host.
    fn share1198_drive() -> (crate::win32::crt::TestDir, ::std::path::PathBuf) {
        let drive = crate::win32::crt::TestDir::drive("share1198");
        let dir = drive.join("Share1198Dir");
        ::std::fs::create_dir_all(&dir).unwrap();
        for name in ["target.data", "other.data"] {
            ::std::fs::write(dir.join(name), [0u8; 64]).unwrap();
        }
        (drive, dir)
    }

    /// The lines of `section` of share1198's output, each with its
    /// newline.
    fn share1198(section: &str) -> String {
        let lines = SHARE1198.lines().skip_while(|l| *l != format!("== {section}")).skip(1);
        let found: String = lines.take_while(|l| !l.is_empty()).map(|l| format!("{l}\n")).collect();
        assert!(!found.is_empty(), "no `{section}`");
        found
    }

    impl Process {
        /// `share1198.c`'s tries: what this process may do with `path`
        /// now (a file it deleted is made again in `dir`).
        fn tries(&mut self, when: &str, path: &str, dir: &::std::path::Path) -> String {
            let open = |me: &mut Self, access: u32, share: u32| match me.call("CreateFileA", &[path], &[access, share, 0, 3, 0, 0]) {
                (u32::MAX, code) => format!("err {code}"),
                (handle, _) => {
                    assert_eq!(me.res("CloseHandle", &[handle]), "ok");
                    "ok".to_string()
                }
            };
            let (all, rw, attributes) = (open(self, 0x8000_0000, 7), open(self, 0x8000_0000, 3), open(self, 0, 0));
            let mut moved = self.res_of("MoveFileA", &[path, MOVED1198]);
            if moved == "ok" {
                moved = format!("ok (back {})", self.res_of("MoveFileA", &[MOVED1198, path]));
            }
            let deleted = self.res_of("DeleteFileA", &[path]);
            if deleted == "ok" {
                ::std::fs::write(dir.join(path.rsplit('\\').next().unwrap()), [0u8; 64]).unwrap();
            }
            format!("  {when}: open read sharing all {all}, sharing read+write {rw}, attributes sharing nothing {attributes}, MoveFile {moved}, DeleteFile {deleted}\n")
        }

        /// Opened with `access` and `share`, inheritable or not, as
        /// `share1198.c`'s open_file.
        fn open_inheritable(&mut self, path: &str, access: u32, share: u32, inheritable: bool) -> u32 {
            use crate::win32::GuestMemory;
            // SECURITY_ATTRIBUTES { 12, NULL, bInheritHandle }
            let sa = 0x2E00;
            for (i, value) in [12, 0, u32::from(inheritable)].into_iter().enumerate() {
                self.m.write_u32(sa + 4 * i as u32, value).unwrap();
            }
            let handle = self.call("CreateFileA", &[path], &[access, share, sa, 3, 0, 0]).0;
            assert_ne!(handle, u32::MAX, "{path}");
            handle
        }

        /// The child CreateProcess starts with `options`.
        fn start(&self, options: crate::win32::LaunchOptions) -> Process {
            let mut started = crate::win32::spawn::prepare(&self.ctx, b"C:\\SHARE1198.EXE", b"SHARE1198.EXE child", b"", options, true);
            let ctx = crate::win32::ApiContext { shared: started.state(), ..Default::default() };
            Process { ctx, m: crate::win32::nt6::testing::Sparse::new(4) }
        }

        /// `share1198.c`'s child's size: GetFileSizeEx of `handle`.
        fn size(&mut self, handle: u32) -> String {
            self.res("GetFileSizeEx", &[handle, 0x2C00])
        }

        /// The process ended: its handles are closed.
        fn end(&self) {
            let pid = self.ctx.shared.borrow().pid;
            crate::win32::kobj::with(|k| k.close_all(pid));
        }
    }

    const READ_WRITE: u32 = 0xC000_0000;
    const READ: u32 = 0x8000_0000;

    #[test]
    fn an_inherited_handle_keeps_its_share_mode_after_its_parent_closes_its_own_as_on_windows() {
        use ::std::fmt::Write;
        let (_drive, dir) = share1198_drive();
        let inherit = || crate::win32::LaunchOptions { inherit: true, ..Default::default() };

        let mut parent = Process::new();
        let mut out = String::new();
        let h = parent.open_inheritable(FILE1198, READ_WRITE, 0, true);
        writeln!(out, "parent: open ok\nchild: start ok").unwrap();
        let mut child = parent.start(inherit());
        out += &parent.tries("both hold it", FILE1198, &dir);
        writeln!(out, "parent: close {}", parent.res("CloseHandle", &[h])).unwrap();
        out += &parent.tries("the child holds it", FILE1198, &dir);
        writeln!(out, "child: size {}, close {}", child.size(h), child.res("CloseHandle", &[h])).unwrap();
        out += &parent.tries("nobody holds it", FILE1198, &dir);
        child.end();
        writeln!(out, "child: ended ok").unwrap();
        assert_eq!(out, share1198("inherited, read and write, sharing nothing"));

        let mut out = String::new();
        let h = parent.open_inheritable(FILE1198, READ, 3, true);
        writeln!(out, "parent: open ok\nchild: start ok").unwrap();
        let mut child = parent.start(inherit());
        writeln!(out, "parent: close {}", parent.res("CloseHandle", &[h])).unwrap();
        out += &parent.tries("the child holds it", FILE1198, &dir);
        writeln!(out, "child: size {}", child.size(h)).unwrap();
        child.end();
        writeln!(out, "child: ended ok").unwrap();
        out += &parent.tries("the child ended", FILE1198, &dir);
        assert_eq!(out, share1198("inherited, read, sharing read and write; the child ends"));

        let mut out = String::new();
        let h = parent.open_inheritable(FILE1198, READ_WRITE, 0, true);
        writeln!(out, "parent: open ok\nchild: start ok").unwrap();
        let child = parent.start(crate::win32::LaunchOptions::default());
        writeln!(out, "parent: close {}", parent.res("CloseHandle", &[h])).unwrap();
        out += &parent.tries("only the parent held it", FILE1198, &dir);
        child.end();
        assert_eq!(out, share1198("inheritable, but bInheritHandles FALSE"));
    }

    #[test]
    fn only_the_listed_handles_keep_their_share_modes_in_the_child_as_on_windows() {
        use ::std::fmt::Write;
        let (_drive, dir) = share1198_drive();
        let mut parent = Process::new();
        let mut out = String::new();
        let h = parent.open_inheritable(FILE1198, READ_WRITE, 0, true);
        let h2 = parent.open_inheritable(OTHER1198, READ_WRITE, 0, true);
        writeln!(out, "parent: open ok, other ok\nchild: start ok").unwrap();
        // PROC_THREAD_ATTRIBUTE_HANDLE_LIST naming the other file only.
        let mut child = parent.start(crate::win32::LaunchOptions { inherit: true, handles: Some(vec![h2]), ..Default::default() });
        writeln!(out, "parent: close {}, other {}", parent.res("CloseHandle", &[h]), parent.res("CloseHandle", &[h2])).unwrap();
        out += &parent.tries("not listed", FILE1198, &dir);
        out += &parent.tries("listed", OTHER1198, &dir);
        writeln!(out, "child: size {}, other {}", child.size(h), child.size(h2)).unwrap();
        writeln!(out, "child: close other {}", child.res("CloseHandle", &[h2])).unwrap();
        out += &parent.tries("listed, closed by the child", OTHER1198, &dir);
        child.end();
        writeln!(out, "child: ended ok").unwrap();
        assert_eq!(out, share1198("a handle list naming the other file only"));
    }

    #[test]
    fn a_standard_handle_keeps_its_share_mode_in_the_child_only_when_inherited_as_on_windows() {
        use ::std::fmt::Write;
        let (_drive, dir) = share1198_drive();
        let mut parent = Process::new();
        let with_error = |h: u32| crate::win32::LaunchOptions { inherit: true, std_handles: Some([0, 0, h]), ..Default::default() };

        let mut out = String::new();
        let h = parent.open_inheritable(FILE1198, READ_WRITE, 0, true);
        writeln!(out, "parent: open ok\nchild: start ok").unwrap();
        let mut child = parent.start(with_error(h));
        let error = child.ctx.shared.borrow().std_handles[2];
        assert_eq!(error, h);
        writeln!(out, "parent: close {}", parent.res("CloseHandle", &[h])).unwrap();
        out += &parent.tries("the child holds it", FILE1198, &dir);
        writeln!(out, "child: size {}, close {}", child.size(error), child.res("CloseHandle", &[error])).unwrap();
        out += &parent.tries("nobody holds it", FILE1198, &dir);
        child.end();
        writeln!(out, "child: ended ok").unwrap();
        assert_eq!(out, share1198("standard error, inheritable"));

        // Not inheritable: the child's standard error is the value, with no
        // handle of its own behind it (#1209).
        let mut out = String::new();
        let h = parent.open_inheritable(FILE1198, READ_WRITE, 0, false);
        writeln!(out, "parent: open ok\nchild: start ok").unwrap();
        let mut child = parent.start(with_error(h));
        let error = child.ctx.shared.borrow().std_handles[2];
        assert_eq!(error, h);
        out += &parent.tries("both hold it", FILE1198, &dir);
        writeln!(out, "parent: close {}", parent.res("CloseHandle", &[h])).unwrap();
        out += &parent.tries("the parent closed it", FILE1198, &dir);
        writeln!(out, "child: size {}", child.size(error)).unwrap();
        child.end();
        writeln!(out, "child: ended ok").unwrap();
        assert_eq!(out, share1198("standard error, not inheritable"));
    }

    #[test]
    fn a_handle_duplicated_into_the_child_keeps_its_share_mode_as_on_windows() {
        use ::std::fmt::Write;
        let (_drive, dir) = share1198_drive();
        let mut parent = Process::new();
        let mut out = String::new();
        let h = parent.open_inheritable(FILE1198, READ_WRITE, 0, false);
        writeln!(out, "parent: open ok\nchild: start ok").unwrap();
        let mut child = parent.start(crate::win32::LaunchOptions { inherit: true, ..Default::default() });
        let process = crate::win32::sync::open_process(&parent.ctx, child.ctx.shared.borrow().pid);
        let (got, c) = parent.duplicate_with(h, process, 2);
        writeln!(out, "parent: duplicate {got}").unwrap();
        writeln!(out, "parent: close {}", parent.res("CloseHandle", &[h])).unwrap();
        out += &parent.tries("the child holds it", FILE1198, &dir);
        writeln!(out, "child: size {}, close {}", child.size(c), child.res("CloseHandle", &[c])).unwrap();
        out += &parent.tries("nobody holds it", FILE1198, &dir);
        child.end();
        writeln!(out, "child: ended ok").unwrap();
        assert_eq!(out, share1198("DuplicateHandle into the child"));
    }
}
