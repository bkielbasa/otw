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
//! file ([`key`]): the file itself where the host tells files apart (a
//! hard link, or a path through a symbolic link, is the same file, #1127),
//! else its host path in lower case. Opens that ask only for attributes (no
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
/// ERROR_ACCESS_DENIED.
pub const ERROR_ACCESS_DENIED: u32 = 5;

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

#[derive(Clone, Debug, PartialEq, Eq)]
struct Open {
    owner: Owner,
    /// The name it opened the file by ([`File::name`]).
    name: String,
    /// What it does ([`uses`]).
    uses: u32,
    /// What it lets others do.
    share: u32,
}

/// The handles open on every file, by the file's [`key`].
#[derive(Debug, Default)]
pub struct Shares {
    files: BTreeMap<String, Vec<Open>>,
}

/// What starts every key ([`key`]): no path has it, so a key is told from
/// a path.
const KEY: char = '\0';

/// The file itself, whatever name reaches it: its volume and its number
/// there (the host's device and inode). Every hard link of a file, and
/// every path to it through a symbolic link, has the same; a file made
/// anew under an old name has another. On the bare-metal kernel: the
/// drive and the file's number there (NTFS: the MFT record, #1183). None
/// where files are not told apart so (FAT, whose files have one name).
pub fn identity(metadata: &std::fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(all(feature = "std", unix))]
    {
        use std::os::unix::fs::MetadataExt;
        Some((metadata.dev(), metadata.ino()))
    }
    #[cfg(not(feature = "std"))]
    {
        metadata.file()
    }
    #[cfg(all(feature = "std", not(unix)))]
    {
        let _ = metadata;
        None
    }
}

/// How many names (hard links) a file has; 1 where the host does not say.
pub fn links(metadata: &std::fs::Metadata) -> u32 {
    #[cfg(all(feature = "std", unix))]
    {
        std::os::unix::fs::MetadataExt::nlink(metadata).try_into().unwrap_or(u32::MAX)
    }
    #[cfg(not(feature = "std"))]
    {
        metadata.links()
    }
    #[cfg(all(feature = "std", not(unix)))]
    {
        let _ = metadata;
        1
    }
}

/// A file's key ([`key`]) from what tells it ([`identity`]), else from
/// its path.
fn key_of(path: &str, identity: Option<(u64, u64)>) -> String {
    match identity {
        Some((volume, file)) => format!("{KEY}#{volume:x}:{file:x}"),
        None => path_key(path),
    }
}

/// What a file is kept under, here and in `locks`: the file itself
/// ([`identity`]) when `path`, a host path, names a file that is there and
/// the host tells files apart, else its path ([`path_key`]). Windows
/// keeps share modes and byte-range locks with the file, not with the
/// name it was opened by: a hard link meets them (#1127). A key is its
/// own key.
pub fn key(path: &str) -> String {
    if path.starts_with(KEY) {
        return path.to_owned();
    }
    // (Not asked of a host that never says. The bare-metal kernel asks
    // only a drive that tells files apart, an open file first: FAT's
    // folders would be walked for nothing at every open.)
    #[cfg(feature = "std")]
    let told = cfg!(unix).then(|| std::fs::metadata(path).ok()).flatten().as_ref().and_then(identity);
    #[cfg(not(feature = "std"))]
    let told = std::fs::identity(path);
    key_of(path, told)
}

/// The key of a file by its name alone: the path, with `/` for `\\`, in
/// lower case (a file not there yet, or one of a host that does not tell
/// files apart).
pub fn path_key(path: &str) -> String {
    if path.starts_with(KEY) {
        return path.to_owned();
    }
    format!("{KEY}{}", path.replace('\\', "/").to_lowercase())
}

/// A file as the table knows it: what it is kept under and the name that
/// reached it. Taken of a path before the file is moved, it still finds
/// the file's handles and locks afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Its [`key`].
    pub key: String,
    /// Which of the file's names (hard links) `path` is: the path with
    /// symbolic links followed, as [`path_key`] spells it. Two paths to
    /// one name (through a symbolic link to its folder) are one name; a
    /// hard link is another.
    name: String,
}

impl File {
    pub fn of(path: &str) -> Self {
        let key = key(path);
        // (Kept by its path: the path is its one name.)
        let name = if key == path_key(path) {
            key.clone()
        } else {
            std::path::Path::new(path).canonicalize().map_or_else(|_| path_key(path), |real| path_key(&real.to_string_lossy()))
        };
        Self { key, name }
    }

    /// The file `identity` tells (None: its path) reached by `path`, one
    /// of its names: what `of` finds on the bare-metal kernel, where a
    /// path is no symbolic link.
    #[cfg(test)]
    fn told(path: &str, identity: Option<(u64, u64)>) -> Self {
        Self { key: key_of(path, identity), name: path_key(path) }
    }
}

/// Whether an open that `uses` the file and lets others do `share` and
/// one already there are in each other's way. Reading and writing are
/// shared (or not) by the whole file, whatever name opened it; deleting
/// is a matter of one name: a hard link is opened for deleting, moved
/// and deleted while another name of the file is open without
/// FILE_SHARE_DELETE (`share1127.c`'s run on Windows, #1127), and a
/// holder with delete access through one name does not stop an open of
/// another that does not share delete (`lock1182.c`, #1182).
fn conflict(open: &Open, name: &str, uses: u32, share: u32) -> bool {
    let matters = if open.name == name { !0 } else { !FILE_SHARE_DELETE };
    ((uses & !open.share) | (open.uses & !share)) & matters != 0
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
        // (The file is not asked about when nothing is in its way.)
        self.check_file(&File::of(path), uses, share, except)
    }

    fn check_file(&self, file: &File, uses: u32, share: u32, except: Option<Owner>) -> Result<(), u32> {
        if uses == 0 {
            return Ok(());
        }
        let Some(opens) = self.files.get(&file.key) else { return Ok(()) };
        let conflict = opens.iter().filter(|open| Some(open.owner) != except && open.uses != 0).any(|open| conflict(open, &file.name, uses, share));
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
        // (Asked again: a file made by this open is there now, and is
        // kept as itself.)
        self.note(File::of(path), owner, uses, share);
        Ok(())
    }

    fn note(&mut self, file: File, owner: Owner, uses: u32, share: u32) {
        self.files.entry(file.key).or_default().push(Open { owner, name: file.name, uses, share });
    }

    /// `owner`'s handle was duplicated as `copy` (the same open file: it
    /// is in the way of others as the first, but not of it).
    pub fn duplicate(&mut self, owner: Owner, copy: Owner) {
        for opens in self.files.values_mut() {
            if let Some(open) = opens.iter().find(|o| o.owner == owner).cloned() {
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
    /// when given): `from`'s handles must allow deleting
    /// (ERROR_SHARING_VIOLATION), and the file it replaces must have no
    /// handle open at all, whatever it shares and even for its
    /// attributes only (ERROR_ACCESS_DENIED: `move1199.c`, #1199).
    pub fn may_move(&self, from: &str, to: Option<&str>) -> Result<(), u32> {
        self.may_delete(from, None)?;
        match to {
            Some(to) if key(to) != key(from) && self.files.get(&key(to)).is_some_and(|opens| !opens.is_empty()) => Err(ERROR_ACCESS_DENIED),
            _ => Ok(()),
        }
    }

    /// The file that was `from` (taken before the move: its name is gone
    /// now) was renamed `to`: the handles that opened it by that name
    /// are now on `to`. (A file kept as itself, not by its name, stays
    /// where it is: only the name changes.)
    pub fn rename(&mut self, from: &File, to: &str) {
        let to = File::of(to);
        if from.key != to.key {
            if let Some(opens) = self.files.remove(&from.key) {
                self.files.entry(to.key.clone()).or_default().extend(opens);
            }
        }
        for open in self.files.get_mut(&to.key).into_iter().flatten().filter(|open| open.name == from.name) {
            open.name.clone_from(&to.name);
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

    /// The file `owner`'s handle has open: its [`key`].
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
        s.rename(&File::of("old"), "new");
        assert_eq!(s.open("new", (1, 2), uses(READ), RW), Err(ERROR_SHARING_VIOLATION));
        assert_eq!(s.open("old", (1, 3), uses(READ), 0), Ok(()));
        assert_eq!(s.path_of((1, 1)), Some(key("new").as_str()));
        assert_eq!(s.may_delete("new", None), Ok(()), "by its new name");
        assert_eq!(s.open("new", (1, 4), uses(DELETE), ALL), Ok(()));
    }

    #[test]
    fn moving_needs_the_file_to_share_delete_and_the_one_it_replaces_closed() {
        let mut s = Shares::new();
        assert_eq!(s.open("from", (1, 1), uses(READ), ALL), Ok(()));
        assert_eq!(s.open("to", (1, 2), uses(READ), RW), Ok(()));
        assert_eq!(s.open("free", (1, 3), 0, ALL), Ok(()));
        assert_eq!(s.may_move("from", None), Ok(()));
        assert_eq!(s.may_move("from", Some("to")), Err(ERROR_ACCESS_DENIED), "the file it replaces is open");
        assert_eq!(s.may_move("from", Some("free")), Err(ERROR_ACCESS_DENIED), "open for its attributes, sharing everything");
        assert_eq!(s.may_move("to", Some("from")), Err(ERROR_SHARING_VIOLATION), "the moved file's own handles first");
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

    #[test]
    fn hard_links_on_a_drive_that_tells_files_apart_meet_in_shares_and_locks() {
        // #1183: on the bare-metal kernel an NTFS file is told by its
        // drive and MFT record (`std::fs::identity`). Its two names are
        // one file to share modes and byte-range locks, as on Windows
        // (share1127.c, lock1110.c); deleting stays a matter of one name.
        let file = |path: &str, record| File::told(path, Some((u64::from(b'D'), record)));
        let (data, link, plain) = (file("/D/data.db", 40), file("/D/Link.db", 40), file("/D/plain.db", 41));
        assert_eq!(data.key, link.key);
        assert_ne!(data.name, link.name);
        assert_ne!(data.key, plain.key);
        // A drive that does not tell files apart (FAT): its path.
        assert_eq!(File::told("/C/data.db", None).key, path_key("/C/data.db"));

        let mut s = Shares::new();
        s.note(data.clone(), (1, 0x10), uses(READ | WRITE), FILE_SHARE_READ);
        assert_eq!(s.check_file(&link, uses(WRITE), ALL, None), Err(ERROR_SHARING_VIOLATION), "the first does not let the file be written, by any name");
        assert_eq!(s.check_file(&link, uses(READ), FILE_SHARE_READ, None), Err(ERROR_SHARING_VIOLATION), "the first writes it");
        assert_eq!(s.check_file(&link, uses(READ), RW, None), Ok(()));
        assert_eq!(s.check_file(&link, uses(DELETE), ALL, None), Ok(()), "deleting the other name");
        assert_eq!(s.check_file(&data, uses(DELETE), ALL, None), Err(ERROR_SHARING_VIOLATION));
        assert_eq!(s.check_file(&plain, uses(READ | WRITE), 0, None), Ok(()), "another file");

        // Locks are kept by the same key: one name's lock is in the way
        // of the other's.
        let mut locks = crate::win32::locks::FileLocks::new();
        assert_eq!(locks.lock(&data.key, (1, 0x10), 0, 10, true), Ok(()));
        assert_eq!(locks.lock(&link.key, (2, 0x20), 5, 1, false), Err(crate::win32::locks::ERROR_LOCK_VIOLATION));
        assert_eq!(locks.lock(&plain.key, (2, 0x24), 5, 1, true), Ok(()));
    }
}
