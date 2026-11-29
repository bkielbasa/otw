//! Byte-range locks on files (LockFile, LockFileEx, UnlockFile,
//! UnlockFileEx), as Windows keeps them: per file, owned by the handle
//! (and process) that took them, shared or exclusive.
//!
//! An exclusive lock may not overlap any other lock on the file; a shared
//! lock may overlap only shared ones (whoever holds them, the same handle
//! included). An unlock names exactly the range a lock of that handle
//! covers. Closing a handle gives up its locks.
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

/// The locks on every file, by the file's full path in lower case.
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
        let locks = self.files.entry(file.to_lowercase()).or_default();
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
        let key = file.to_lowercase();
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
}
