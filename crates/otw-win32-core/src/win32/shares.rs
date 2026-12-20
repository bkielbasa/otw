//! Share modes of open files (CreateFile's `dwShareMode`), as Windows
//! checks them: a file opened for reading, writing or deleting by one
//! handle can be opened again only by a caller that lets the handles
//! already open do what they do, and only for what all of them let
//! others do. Else the open fails with ERROR_SHARING_VIOLATION.
//!
//! OTW ignored share modes, so a second Firefox started on a profile
//! the first one still had open: Firefox keeps `parent.lock` open with no
//! sharing at all, and a second instance is meant to fail to open it
//! ("Firefox is already running").
//!
//! Each handle is one entry, keyed by its process and handle, under the
//! file's host path in lower case. Opens that ask only for attributes (no
//! reading, writing or deleting) neither conflict nor are in the way, as
//! on Windows. Deleting or renaming a file asks for delete access: the
//! handles open on it must allow FILE_SHARE_DELETE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

/// ERROR_SHARING_VIOLATION.
pub const ERROR_SHARING_VIOLATION: u32 = 32;

pub const FILE_SHARE_READ: u32 = 1;
pub const FILE_SHARE_WRITE: u32 = 2;
pub const FILE_SHARE_DELETE: u32 = 4;

/// What an open does to the file: reads, writes, deletes (the same bits
/// as the share mode that allows it).
pub fn uses(access: u32) -> u32 {
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const GENERIC_EXECUTE: u32 = 0x2000_0000;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    const DELETE: u32 = 0x0001_0000;
    const FILE_READ_DATA: u32 = 1;
    const FILE_WRITE_DATA: u32 = 2;
    const FILE_APPEND_DATA: u32 = 4;
    const FILE_EXECUTE: u32 = 0x20;
    let mut uses = 0;
    if access & (GENERIC_READ | GENERIC_EXECUTE | GENERIC_ALL | MAXIMUM_ALLOWED | FILE_READ_DATA | FILE_EXECUTE) != 0 {
        uses |= FILE_SHARE_READ;
    }
    if access & (GENERIC_WRITE | GENERIC_ALL | MAXIMUM_ALLOWED | FILE_WRITE_DATA | FILE_APPEND_DATA) != 0 {
        uses |= FILE_SHARE_WRITE;
    }
    if access & (DELETE | GENERIC_ALL) != 0 {
        uses |= FILE_SHARE_DELETE;
    }
    uses
}

/// Who has a file open: a process and its handle.
pub type Owner = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    owner: Owner,
    /// What it does ([`uses`]).
    uses: u32,
    /// What it lets others do.
    share: u32,
}

/// The handles open on every file, by host path in lower case.
#[derive(Debug, Default)]
pub struct Shares {
    files: BTreeMap<String, Vec<Open>>,
}

/// The name a file is kept under, here and in `locks`: its host path,
/// with `/` for `\\`, in lower case.
pub fn key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

impl Shares {
    pub const fn new() -> Self {
        Self { files: BTreeMap::new() }
    }

    /// Whether an open that `uses` the file and lets others do `share`
    /// may be made while the file's other handles are open (those of
    /// `except` aside): ERROR_SHARING_VIOLATION if not.
    pub fn check(&self, path: &str, uses: u32, share: u32) -> Result<(), u32> {
        self.check_except(path, uses, share, None)
    }

    fn check_except(&self, path: &str, uses: u32, share: u32, except: Option<Owner>) -> Result<(), u32> {
        if uses == 0 {
            return Ok(());
        }
        let Some(opens) = self.files.get(&key(path)) else { return Ok(()) };
        let conflict = opens
            .iter()
            .filter(|open| Some(open.owner) != except && open.uses != 0)
            .any(|open| uses & !open.share != 0 || open.uses & !share != 0);
        if conflict {
            Err(ERROR_SHARING_VIOLATION)
        } else {
            Ok(())
        }
    }

    /// Open `path` for `owner`: granted (and noted), or
    /// ERROR_SHARING_VIOLATION.
    pub fn open(&mut self, path: &str, owner: Owner, uses: u32, share: u32) -> Result<(), u32> {
        self.check(path, uses, share)?;
        self.files.entry(key(path)).or_default().push(Open { owner, uses, share });
        Ok(())
    }

    /// `owner`'s handle was duplicated as `copy` (the same open file: it
    /// is in the way of others as the first, but not of it).
    pub fn duplicate(&mut self, owner: Owner, copy: Owner) {
        for opens in self.files.values_mut() {
            if let Some(open) = opens.iter().find(|o| o.owner == owner).copied() {
                opens.push(Open { owner: copy, ..open });
            }
        }
    }

    /// Whether `path` may be deleted or renamed (by a handle of `except`'s
    /// own, or by name with none): the handles open on it must allow it.
    pub fn may_delete(&self, path: &str, except: Option<Owner>) -> Result<(), u32> {
        self.check_except(path, FILE_SHARE_DELETE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, except)
    }

    /// Whether `from` may be moved to `to` (replacing the file there,
    /// when given): both must allow deleting.
    pub fn may_move(&self, from: &str, to: Option<&str>) -> Result<(), u32> {
        self.may_delete(from, None)?;
        match to {
            Some(to) if key(to) != key(from) => self.may_delete(to, None),
            _ => Ok(()),
        }
    }

    /// `from` was renamed `to`: its handles are now on `to`.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(opens) = self.files.remove(&key(from)) {
            self.files.entry(key(to)).or_default().extend(opens);
        }
    }

    /// The handle of `process` closed (or all of its handles, when it
    /// ended).
    pub fn release(&mut self, process: u32, handle: Option<u32>) {
        for opens in self.files.values_mut() {
            opens.retain(|o| o.owner.0 != process || handle.is_some_and(|h| o.owner.1 != h));
        }
        self.files.retain(|_, opens| !opens.is_empty());
    }

    /// The path `owner`'s handle has open.
    pub fn path_of(&self, owner: Owner) -> Option<&str> {
        self.files.iter().find(|(_, opens)| opens.iter().any(|o| o.owner == owner)).map(|(path, _)| path.as_str())
    }
}

static SHARES: std::sync::Mutex<Shares> = std::sync::Mutex::new(Shares::new());

pub fn with<R>(f: impl FnOnce(&mut Shares) -> R) -> R {
    f(&mut SHARES.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const READ: u32 = 0x8000_0000;
    const WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    const RW: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;
    const ALL: u32 = RW | FILE_SHARE_DELETE;

    #[test]
    fn a_lock_file_opened_without_sharing_keeps_a_second_instance_out() {
        // Firefox's parent.lock: read and write, no sharing at all.
        let mut s = Shares::new();
        let lock = "/c/Profiles/x.default/parent.lock";
        assert_eq!(s.open(lock, (1, 0x10), uses(READ | WRITE), 0), Ok(()));
        assert_eq!(s.open(lock, (2, 0x10), uses(READ | WRITE), 0), Err(ERROR_SHARING_VIOLATION));
        assert_eq!(s.open(lock, (2, 0x10), uses(READ), ALL), Err(ERROR_SHARING_VIOLATION), "not even to read");
        assert_eq!(s.open(&lock.to_uppercase(), (2, 0x10), uses(READ | WRITE), 0), Err(ERROR_SHARING_VIOLATION), "names are not case-sensitive");
        s.release(1, Some(0x10));
        assert_eq!(s.open(lock, (2, 0x10), uses(READ | WRITE), 0), Ok(()), "free once the first closed it");
    }

    #[test]
    fn handles_that_share_read_and_write_open_together() {
        // SQLite: every connection reads and writes, sharing both.
        let mut s = Shares::new();
        let db = "/c/places.sqlite";
        assert_eq!(s.open(db, (1, 0x10), uses(READ | WRITE), RW), Ok(()));
        assert_eq!(s.open(db, (1, 0x14), uses(READ | WRITE), RW), Ok(()));
        assert_eq!(s.open(db, (1, 0x18), uses(READ), FILE_SHARE_READ), Err(ERROR_SHARING_VIOLATION), "the others write");
    }

    #[test]
    fn the_new_share_mode_must_allow_what_open_handles_do() {
        let mut s = Shares::new();
        assert_eq!(s.open("f", (1, 1), uses(WRITE), ALL), Ok(()));
        assert_eq!(s.open("f", (1, 2), uses(READ), FILE_SHARE_READ), Err(ERROR_SHARING_VIOLATION));
        assert_eq!(s.open("f", (1, 2), uses(READ), RW), Ok(()));
    }

    #[test]
    fn opens_for_attributes_only_never_conflict() {
        let mut s = Shares::new();
        assert_eq!(s.open("f", (1, 1), uses(READ | WRITE), 0), Ok(()));
        // FILE_READ_ATTRIBUTES, SYNCHRONIZE: no data.
        assert_eq!(s.open("f", (1, 2), uses(0x80 | 0x10_0000), 0), Ok(()));
        assert_eq!(s.open("g", (1, 3), uses(0x80), 0), Ok(()));
        assert_eq!(s.open("g", (1, 4), uses(READ | WRITE), 0), Ok(()), "an attributes handle is not in the way");
    }

    #[test]
    fn deleting_and_renaming_need_share_delete() {
        let mut s = Shares::new();
        assert_eq!(s.open("a", (1, 1), uses(READ), RW), Ok(()));
        assert_eq!(s.may_delete("a", None), Err(ERROR_SHARING_VIOLATION));
        assert_eq!(s.open("b", (1, 2), uses(READ), ALL), Ok(()));
        assert_eq!(s.may_delete("b", None), Ok(()));
        assert_eq!(s.may_delete("c", None), Ok(()), "not open");
        // A handle opened for delete access needs the others to share it.
        assert_eq!(s.open("a", (1, 3), uses(DELETE), ALL), Err(ERROR_SHARING_VIOLATION));
        // ... and keeps out those that do not share delete.
        assert_eq!(s.open("d", (1, 4), uses(DELETE), ALL), Ok(()));
        assert_eq!(s.open("d", (1, 5), uses(READ), RW), Err(ERROR_SHARING_VIOLATION));
        // A handle renaming its own file is not in its own way.
        assert_eq!(s.open("e", (1, 6), uses(READ | DELETE), FILE_SHARE_READ), Ok(()));
        assert_eq!(s.may_delete("e", Some((1, 6))), Ok(()));
    }

    #[test]
    fn a_renamed_file_keeps_its_handles() {
        let mut s = Shares::new();
        assert_eq!(s.open("old", (1, 1), uses(READ | WRITE | DELETE), FILE_SHARE_DELETE), Ok(()));
        s.rename("old", "new");
        assert_eq!(s.open("new", (1, 2), uses(READ), RW), Err(ERROR_SHARING_VIOLATION));
        assert_eq!(s.open("old", (1, 3), uses(READ), 0), Ok(()));
        assert_eq!(s.path_of((1, 1)), Some("new"));
    }

    #[test]
    fn moving_needs_both_files_to_share_delete() {
        let mut s = Shares::new();
        assert_eq!(s.open("from", (1, 1), uses(READ), ALL), Ok(()));
        assert_eq!(s.open("to", (1, 2), uses(READ), RW), Ok(()));
        assert_eq!(s.may_move("from", None), Ok(()));
        assert_eq!(s.may_move("from", Some("to")), Err(ERROR_SHARING_VIOLATION), "the file it replaces is in use");
        assert_eq!(s.may_move("to", None), Err(ERROR_SHARING_VIOLATION));
        assert_eq!(s.may_move("from", Some("FROM")), Ok(()), "a change of case only");
    }

    #[test]
    fn a_duplicate_is_the_same_open_and_a_process_end_closes_all() {
        let mut s = Shares::new();
        assert_eq!(s.open("f", (1, 1), uses(WRITE), 0), Ok(()));
        s.duplicate((1, 1), (2, 7));
        s.release(1, Some(1));
        assert_eq!(s.open("f", (3, 1), uses(READ), ALL), Err(ERROR_SHARING_VIOLATION), "the copy still has it open");
        s.release(2, None);
        assert_eq!(s.open("f", (3, 1), uses(READ), ALL), Ok(()));
    }
}
