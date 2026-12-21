//! The contents of the files open on the bare-metal kernel, one copy per
//! file however many handles have it open.
//!
//! The kernel's files are read whole and written back whole
//! (`System::read_file`, `write_file`). Each open handle kept a copy of its
//! own, written back when it was closed: what one handle wrote, another
//! handle on the same file did not see. SQLite opens a database several
//! times (Firefox's Places has a connection for writing and others for
//! reading, IndexedDB's quota manager reads what it wrote), so the readers
//! found empty databases: "no such table: moz_places", IndexedDB's
//! NotReadableError. Here every handle of a file shares one copy, keyed by
//! the file's path without regard to case (as the drive's FAT names are),
//! and a file renamed or deleted while open takes its copy along or drops
//! it.
//!
//! A file with several names (an NTFS hard link) is one file: opened by
//! any of them it is the same copy, found by the file's identity on its
//! drive (volume, MFT record), and written back through one name (#1183).
//! Two copies would each be written back whole, the later one losing what
//! the other's handles wrote. Every name it is open by deleted, it lives
//! on through a name it still has on the disk, its copy written back
//! there (#1240); only with its last name gone are its writes dropped.
//!
//! Built in both builds (with `std` only for its tests).

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

/// One open file's contents, shared by its handles.
#[derive(Debug, Default)]
pub struct Contents {
    /// Where the contents are written back (the name they were first
    /// opened by, while it is there).
    pub path: String,
    /// The file itself on its drive, whatever name reaches it: its volume
    /// and its number there (NTFS: the MFT record). None where a file has
    /// one name (FAT), or one made by this open.
    pub file: Option<(u64, u64)>,
    pub data: Vec<u8>,
    /// Changed since last written back.
    pub dirty: bool,
    /// Deleted while open: never written back.
    pub deleted: bool,
}

impl Contents {
    /// Write `bytes` at `position`, or at the end of the file for a handle
    /// that appends (Windows' FILE_APPEND_DATA without FILE_WRITE_DATA,
    /// the C library's `_O_APPEND`: every write goes to the end, wherever
    /// the handle's position is, #580). The position after the write, or
    /// `None` if the file cannot grow that far.
    pub fn write_at(&mut self, position: u64, bytes: &[u8], append: bool) -> Option<u64> {
        let start = if append { self.data.len() as u64 } else { position };
        let end = start.checked_add(bytes.len() as u64)?;
        if (self.data.len() as u64) < end {
            crate::sized::resize(&mut self.data, end)?;
        }
        self.data[start as usize..end as usize].copy_from_slice(bytes);
        self.dirty = true;
        Some(end)
    }
}

pub type Shared = Arc<Mutex<Contents>>;

/// How many groups of paths `OpenFiles` counts writes in.
const WRITE_GROUPS: usize = 64;

/// The files open now, by path in lower case, and by the file itself
/// ([`file_key`]) for one its drive tells apart.
#[derive(Debug)]
pub struct OpenFiles {
    open: Mutex<BTreeMap<String, Weak<Mutex<Contents>>>>,
    /// Writes to the disk begun and ended, counted by group of paths (a
    /// path's hash). An open reads a file without `open` locked and keeps
    /// what it read only if no write to the file was under way when it
    /// began, and none began meanwhile.
    begun: [std::sync::atomic::AtomicU64; WRITE_GROUPS],
    ended: [std::sync::atomic::AtomicU64; WRITE_GROUPS],
}

impl Default for OpenFiles {
    fn default() -> Self {
        Self::new()
    }
}

fn key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// What a file is kept under beside its names: its identity on its drive
/// (`Contents::file`). No path starts with `\0`.
pub fn file_key((volume, file): (u64, u64)) -> String {
    format!("\0#{volume:x}:{file:x}")
}

type Map = BTreeMap<String, Weak<Mutex<Contents>>>;

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Contents> {
    shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The open file `key` names, else the one that is the file `id` (opened
/// by another of its names), then known by this name too if `name`.
fn find(map: &mut Map, key: &str, id: Option<&str>, name: bool) -> Option<Shared> {
    if let Some(shared) = map.get(key).and_then(Weak::upgrade) {
        return Some(shared);
    }
    let shared = map.get(id?).and_then(Weak::upgrade)?;
    if name {
        map.insert(key.into(), Arc::downgrade(&shared));
    }
    Some(shared)
}

/// The name `key` is gone (deleted, or replaced by a rename): its file's
/// copy is no longer found by it. If its copy was written back through
/// it, another name the file is open by takes that over; else `remaining`,
/// a name the file still has on its drive (a hard link not open: the file
/// lives on, and its handles' writes go there, #1240); with neither, the
/// copy is deleted (never written back) and the file no longer found.
fn forget(map: &mut Map, key: &str, remaining: Option<&str>) {
    let Some(weak) = map.remove(key) else { return };
    let Some(shared) = weak.upgrade() else { return };
    let mut contents = lock(&shared);
    if self::key(&contents.path) != key {
        // Another of the file's names went.
        return;
    }
    if let Some((name, _)) = map.iter().find(|(name, other)| !name.starts_with('\0') && Weak::ptr_eq(other, &weak)) {
        contents.path = name.clone();
        return;
    }
    match remaining.filter(|_| contents.file.is_some()) {
        // (Still its name: another of its names renamed over it.)
        Some(name) if self::key(name) == key => {
            map.insert(key.into(), weak);
        }
        Some(name) => {
            contents.path = name.into();
            map.insert(self::key(name), weak);
        }
        None => {
            contents.deleted = true;
            if let Some(file) = contents.file {
                map.remove(&file_key(file));
            }
        }
    }
}

/// The group of paths `key` counts its writes in.
fn group(key: &str) -> usize {
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    (hash % WRITE_GROUPS as u64) as usize
}

impl OpenFiles {
    pub const fn new() -> Self {
        Self {
            open: Mutex::new(BTreeMap::new()),
            begun: [const { std::sync::atomic::AtomicU64::new(0) }; WRITE_GROUPS],
            ended: [const { std::sync::atomic::AtomicU64::new(0) }; WRITE_GROUPS],
        }
    }

    fn map(&self) -> std::sync::MutexGuard<'_, Map> {
        self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Writes to the groups of `keys` begun so far, if none is under way
    /// now.
    fn quiet(&self, keys: &[&str]) -> Option<u64> {
        let mut begun = 0u64;
        for key in keys {
            let group = group(key);
            let ended = self.ended[group].load(std::sync::atomic::Ordering::SeqCst);
            let started = self.begun[group].load(std::sync::atomic::Ordering::SeqCst);
            if started != ended {
                return None;
            }
            begun = begun.wrapping_add(started);
        }
        Some(begun)
    }

    fn begun(&self, keys: &[&str]) -> u64 {
        keys.iter().fold(0u64, |begun, key| begun.wrapping_add(self.begun[group(key)].load(std::sync::atomic::Ordering::SeqCst)))
    }

    /// The contents of `path` if a handle has it open.
    pub fn get(&self, path: &str) -> Option<Shared> {
        self.map().get(&key(path)).and_then(Weak::upgrade)
    }

    /// The contents of the file at `path` if a handle has it open, by this
    /// name or, the file being `file` (`Contents::file`), by another.
    pub fn get_file(&self, path: &str, file: Option<(u64, u64)>) -> Option<Shared> {
        find(&mut self.map(), &key(path), file.map(file_key).as_deref(), false)
    }

    /// The contents of `path` for a new handle: those of the handles that
    /// have it open, else what `load` reads (`None`: no such file).
    ///
    /// `load` reads the whole file from the disk, which takes a while for
    /// a big one, and runs without the list of open files locked: every
    /// other file's open, and every question about an open file's size,
    /// would wait for it (while their callers hold their processes'
    /// locks). If another handle opened the file meanwhile, its contents
    /// win (they may have been written to already); if the file was
    /// written meanwhile (`writing`), it is read again.
    ///
    /// `file`: the file itself on its drive (`Contents::file`), when it
    /// is there and its drive tells files apart: opened by another of its
    /// names (a hard link), it is the copy that name has open.
    pub fn open(&self, path: &str, file: Option<(u64, u64)>, mut load: impl FnMut() -> Option<Vec<u8>>) -> Option<Shared> {
        let key = key(path);
        let id = file.map(file_key);
        let keys: Vec<&str> = core::iter::once(key.as_str()).chain(id.as_deref()).collect();
        let publish = |map: &mut Map, data: Vec<u8>| {
            let shared = Arc::new(Mutex::new(Contents { path: path.into(), file, data, dirty: false, deleted: false }));
            map.retain(|_, weak| weak.strong_count() > 0);
            map.insert(key.clone(), Arc::downgrade(&shared));
            if let Some(id) = &id {
                map.insert(id.clone(), Arc::downgrade(&shared));
            }
            shared
        };
        for _ in 0..3 {
            if let Some(shared) = find(&mut self.map(), &key, id.as_deref(), true) {
                return Some(shared);
            }
            let Some(before) = self.quiet(&keys) else {
                // Being written now.
                std::thread::yield_now();
                continue;
            };
            let data = load();
            let mut map = self.map();
            if let Some(shared) = find(&mut map, &key, id.as_deref(), true) {
                return Some(shared);
            }
            if self.begun(&keys) == before {
                return data.map(|data| publish(&mut map, data));
            }
        }
        // Written again and again: read with the list locked (no other
        // open of it can come in between).
        let mut map = self.map();
        if let Some(shared) = find(&mut map, &key, id.as_deref(), true) {
            return Some(shared);
        }
        load().map(|data| publish(&mut map, data))
    }

    /// Run `write`, which writes the files at `paths` on the disk (written
    /// back, renamed, deleted), so that an open reading one of them
    /// meanwhile reads it again (`open`).
    pub fn writing<R>(&self, paths: &[&str], write: impl FnOnce() -> R) -> R {
        let mut groups: Vec<usize> = paths.iter().map(|path| group(&key(path))).collect();
        groups.sort_unstable();
        groups.dedup();
        for &group in &groups {
            self.begun[group].fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        let result = write();
        for &group in &groups {
            self.ended[group].fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        result
    }

    /// `from` was renamed `to`: its open handles now write to `to`, and an
    /// open file that was at `to` (replaced) is gone, unless it was the
    /// same file by another name. `replaced`: a name the file replaced
    /// still has on its drive (another hard link of it), where its handles
    /// write from now on (`remove`).
    pub fn rename(&self, from: &str, to: &str, replaced: Option<&str>) {
        let (from_key, to_key) = (key(from), key(to));
        let mut map = self.map();
        let moving = if from_key == to_key { map.get(&from_key).cloned() } else { map.remove(&from_key) };
        if from_key != to_key {
            match (&moving, map.get(&to_key)) {
                (Some(moving), Some(there)) if Weak::ptr_eq(moving, there) => {
                    map.remove(&to_key);
                }
                _ => forget(&mut map, &to_key, replaced),
            }
        }
        if let Some(weak) = moving {
            if let Some(shared) = weak.upgrade() {
                let mut contents = lock(&shared);
                // (Written back through another of its names: that name
                // stays.)
                if [&from_key, &to_key].contains(&&key(&contents.path)) {
                    contents.path = to.into();
                }
            }
            map.insert(to_key, weak);
        }
    }

    /// `path` was deleted: its open handles keep their contents (as on
    /// Windows and Linux) but no longer write them back, and opening the
    /// path again finds a new file. (One of a file's names: its other
    /// names the file is open by keep it, else `remaining`, a name it
    /// still has on its drive (a hard link not open): Windows' handles
    /// keep writing to the file, which lives on through it, #1240.)
    pub fn remove(&self, path: &str, remaining: Option<&str>) {
        forget(&mut self.map(), &key(path), remaining);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate as std;
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Contents> {
        shared.lock().unwrap()
    }

    #[test]
    fn a_write_goes_where_the_position_is_unless_it_appends() {
        // #580: a handle that appends writes at the end whatever its
        // position; one that does not, over what is there.
        let mut contents = Contents { data: b"start\n".to_vec(), ..Contents::default() };
        assert_eq!(contents.write_at(0, b"loop\n", true), Some(11));
        assert_eq!(contents.data, b"start\nloop\n");
        assert!(contents.dirty);
        assert_eq!(contents.write_at(0, b"S", false), Some(1));
        assert_eq!(contents.data, b"Start\nloop\n");
        // Past the end, not appending: the gap is zeros.
        assert_eq!(contents.write_at(13, b"!", false), Some(14));
        assert_eq!(contents.data, b"Start\nloop\n\0\0!");
    }

    #[test]
    fn handles_of_one_file_share_its_contents() {
        // SQLite's second connection reads what the first wrote, before
        // either closes the file.
        let files = OpenFiles::new();
        let writer = files.open("/C/Profile/places.sqlite", None, || Some(Vec::new())).unwrap();
        lock(&writer).data.extend_from_slice(b"SQLite format 3\0");
        lock(&writer).dirty = true;
        let reader = files.open("/C/PROFILE/Places.sqlite", None, || panic!("read from the disk again")).unwrap();
        assert_eq!(&lock(&reader).data[..6], b"SQLite");
        assert!(Arc::ptr_eq(&writer, &reader));
    }

    #[test]
    fn a_file_closed_by_every_handle_is_read_again() {
        let files = OpenFiles::new();
        drop(files.open("/C/a.txt", None, || Some(b"old".to_vec())).unwrap());
        let again = files.open("/C/a.txt", None, || Some(b"new".to_vec())).unwrap();
        assert_eq!(lock(&again).data, b"new");
        assert!(files.open("/C/missing.txt", None, || None).is_none());
    }

    #[test]
    fn a_file_is_read_without_the_list_of_open_files_locked() {
        // Reading a big file takes a while: another thread asking about
        // an open file meanwhile (GetFileSize, metadata) does not wait for
        // it (#89). Here the read itself asks, which would wait for good
        // with the list locked.
        let files = Arc::new(OpenFiles::new());
        let other = files.open("/C/open.txt", None, || Some(b"open".to_vec())).unwrap();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        {
            let files = files.clone();
            std::thread::spawn(move || {
                let big = files.open("/C/big.bin", None, || {
                    assert!(files.get("/C/open.txt").is_some());
                    Some(vec![7; 1000])
                });
                done_tx.send(big.map(|b| b.lock().unwrap().data.len())).unwrap();
            });
        }
        let read = done_rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the read waited for the list of open files");
        assert_eq!(read, Some(1000));
        drop(other);
    }

    #[test]
    fn an_open_while_another_opens_the_same_file_shares_its_contents() {
        // Two threads open one file at once: the one that comes second
        // takes what the first published (perhaps written to already),
        // not its own copy.
        let files = OpenFiles::new();
        let mut inner = None;
        let outer = files
            .open("/C/places.sqlite", None, || {
                inner = files.open("/C/places.sqlite", None, || Some(b"first".to_vec()));
                lock(inner.as_ref().unwrap()).data.push(b'!');
                Some(b"second".to_vec())
            })
            .unwrap();
        assert!(Arc::ptr_eq(&outer, inner.as_ref().unwrap()));
        assert_eq!(lock(&outer).data, b"first!");
    }

    #[test]
    fn a_file_written_while_it_was_read_is_read_again() {
        // A handle's contents written back (closed) while another open
        // was reading the file: what that open read may be the old file.
        let files = OpenFiles::new();
        let mut reads = 0;
        let mut disk = b"old".to_vec();
        let opened = files
            .open("/C/prefs.js", None, || {
                reads += 1;
                let read = disk.clone();
                if reads == 1 {
                    files.writing(&["/C/PREFS.JS"], || disk = b"new".to_vec());
                }
                Some(read)
            })
            .unwrap();
        assert_eq!(reads, 2);
        assert_eq!(lock(&opened).data, b"new");
        // Another file's write does not make it read again (unless the
        // two happen to count their writes together).
        drop(opened);
        let mut reads = 0;
        let other = (0..).map(|n| format!("/C/other{n}.txt")).find(|p| group(&key(p)) != group(&key("/C/prefs.js"))).unwrap();
        files.open("/C/prefs.js", None, || {
            reads += 1;
            files.writing(&[other.as_str()], || ());
            Some(Vec::new())
        });
        assert_eq!(reads, 1);
    }

    #[test]
    fn rename_and_delete_follow_open_files() {
        let files = OpenFiles::new();
        let temp = files.open("/C/data.safe.tmp", None, || Some(b"new".to_vec())).unwrap();
        let old = files.open("/C/data.safe.bin", None, || Some(b"old".to_vec())).unwrap();
        files.rename("/C/data.safe.tmp", "/C/data.safe.bin", None);
        assert_eq!(lock(&temp).path, "/C/data.safe.bin");
        assert!(lock(&old).deleted, "the file replaced is not written back");
        assert!(Arc::ptr_eq(&files.get("/C/DATA.SAFE.BIN").unwrap(), &temp));
        assert!(files.get("/C/data.safe.tmp").is_none());
        // (A file its drive does not tell apart (FAT) has no other name.)
        files.remove("/C/data.safe.bin", Some("/C/elsewhere.bin"));
        assert!(lock(&temp).deleted);
        assert!(files.get("/C/data.safe.bin").is_none());
    }

    /// A drive with hard links: names to MFT records, records to data.
    struct Drive {
        names: std::collections::BTreeMap<&'static str, u64>,
        records: std::collections::BTreeMap<u64, Vec<u8>>,
    }

    impl Drive {
        fn new() -> Self {
            let names = [("/d/data.db", 40), ("/d/link.db", 40), ("/d/plain.db", 41)].into_iter().collect();
            let records = [(40, b"one file".to_vec()), (41, b"plain".to_vec())].into_iter().collect();
            Self { names, records }
        }
        fn file(&self, path: &str) -> Option<(u64, u64)> {
            self.names.get(key(path).as_str()).map(|&record| (u64::from(b'D'), record))
        }
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            self.records.get(&self.file(path)?.1).cloned()
        }
        /// A handle's close: what it changed written back whole, through
        /// the name its copy is written back by.
        fn close(&mut self, shared: Shared) {
            let mut contents = lock(&shared);
            if contents.dirty && !contents.deleted {
                let record = self.names[key(&contents.path).as_str()];
                self.records.insert(record, contents.data.clone());
            }
            contents.dirty = false;
        }
        /// The name `path` deleted: a name its file still has (as the
        /// kernel's `name_of` finds one by the MFT record), if any.
        fn remove(&mut self, path: &str) -> Option<&'static str> {
            let record = self.names.remove(key(path).as_str()).unwrap();
            let remaining = self.names.iter().find(|(_, &r)| r == record).map(|(&name, _)| name);
            if remaining.is_none() {
                self.records.remove(&record);
            }
            remaining
        }
    }

    fn open(files: &OpenFiles, drive: &Drive, path: &str) -> Shared {
        files.open(path, drive.file(path), || drive.read(path)).unwrap()
    }

    #[test]
    fn hard_links_of_one_file_open_at_once_are_one_copy() {
        // #1183: two names of one NTFS file (its MFT record) opened at
        // once. Two copies would each be written back whole, the later
        // close losing the other's writes; one copy keeps both.
        let (files, mut drive) = (OpenFiles::new(), Drive::new());
        let first = open(&files, &drive, "/D/data.db");
        let second = files.open("/D/LINK.db", drive.file("/D/link.db"), || panic!("read from the disk again")).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        lock(&first).write_at(0, b"ONE", false);
        lock(&second).write_at(4, b"FILE", false);
        assert_eq!(lock(&first).data, b"ONE FILE");
        // Now known by both names.
        assert!(Arc::ptr_eq(&files.get("/d/link.db").unwrap(), &first));
        assert_eq!(lock(&first).path, "/D/data.db");
        drive.close(first);
        drive.close(second);
        assert_eq!(drive.read("/D/data.db").unwrap(), b"ONE FILE");
        assert_eq!(drive.read("/D/link.db").unwrap(), b"ONE FILE");
        // Another file, and a file its drive does not tell apart, are
        // copies of their own.
        let (link, plain) = (open(&files, &drive, "/D/link.db"), open(&files, &drive, "/D/plain.db"));
        let fat = files.open("/C/data.db", None, || Some(b"fat".to_vec())).unwrap();
        assert!(!Arc::ptr_eq(&link, &plain) && !Arc::ptr_eq(&link, &fat));
        assert_eq!(lock(&plain).data, b"plain");
        // Asked about by a name not open, through the file itself.
        assert!(Arc::ptr_eq(&files.get_file("/D/data.db", drive.file("/D/data.db")).unwrap(), &link));
        assert!(files.get("/D/data.db").is_none(), "only asked, not opened by it");
    }

    #[test]
    fn one_name_of_a_file_open_by_two_renamed_or_deleted() {
        let (files, drive) = (OpenFiles::new(), Drive::new());
        let shared = open(&files, &drive, "/D/data.db");
        open(&files, &drive, "/D/link.db");
        // The other name renamed: written back through the first still.
        files.rename("/D/link.db", "/D/moved.db", None);
        assert_eq!(lock(&shared).path, "/D/data.db");
        // Renamed over another of its names: the same file, not replaced.
        files.rename("/D/moved.db", "/D/data.db", None);
        assert!(!lock(&shared).deleted);
        assert!(Arc::ptr_eq(&files.get("/D/data.db").unwrap(), &shared));
        open(&files, &drive, "/D/link.db");
        // The name it is written back by deleted: the other takes over.
        files.remove("/D/data.db", None);
        assert!(!lock(&shared).deleted);
        assert_eq!(lock(&shared).path, "/d/link.db");
        // Its last open name deleted, no other name told: never written
        // back, and the file read again when opened by another name.
        files.remove("/D/link.db", None);
        assert!(lock(&shared).deleted);
        let again = open(&files, &drive, "/D/data.db");
        assert!(!Arc::ptr_eq(&again, &shared));
    }

    #[test]
    fn a_file_whose_open_names_are_deleted_lives_on_through_its_others() {
        // #1240: every name the file is open by deleted while it has
        // another on the disk: Windows' handles keep writing to the file,
        // which lives on through that name.
        let (files, mut drive) = (OpenFiles::new(), Drive::new());
        let shared = open(&files, &drive, "/D/data.db");
        lock(&shared).write_at(0, b"ONE", false);
        let remaining = drive.remove("/D/data.db");
        assert_eq!(remaining, Some("/d/link.db"));
        files.remove("/D/data.db", remaining);
        assert!(!lock(&shared).deleted);
        assert_eq!(lock(&shared).path, "/d/link.db");
        lock(&shared).write_at(4, b"FILE", false);
        // Opened by that name now, the same copy; not by the name gone.
        assert!(Arc::ptr_eq(&files.open("/D/LINK.DB", drive.file("/D/link.db"), || panic!("read again")).unwrap(), &shared));
        assert!(files.get("/D/data.db").is_none());
        drive.close(shared.clone());
        assert_eq!(drive.read("/D/link.db").unwrap(), b"ONE FILE");
        // Its last name deleted too: now its writes are dropped.
        lock(&shared).write_at(0, b"one", false);
        let remaining = drive.remove("/D/link.db");
        assert_eq!(remaining, None);
        files.remove("/D/link.db", remaining);
        assert!(lock(&shared).deleted);
        drive.close(shared);
        assert!(drive.records.get(&40).is_none());
    }

    #[test]
    fn a_file_of_one_name_deleted_still_drops_its_writes() {
        let (files, mut drive) = (OpenFiles::new(), Drive::new());
        let shared = open(&files, &drive, "/D/plain.db");
        lock(&shared).write_at(0, b"PLAIN", false);
        let remaining = drive.remove("/D/plain.db");
        assert_eq!(remaining, None);
        files.remove("/D/plain.db", remaining);
        assert!(lock(&shared).deleted);
        assert!(files.open("/D/plain.db", None, || None).is_none(), "the file is gone");
        drive.close(shared);
        assert!(drive.records.get(&41).is_none());
    }

    #[test]
    fn a_file_replaced_by_a_rename_lives_on_through_its_other_names() {
        // Renamed over one name of a file open by it alone: its handles
        // write to its other name from then on.
        let (files, mut drive) = (OpenFiles::new(), Drive::new());
        let replaced = open(&files, &drive, "/D/data.db");
        let moving = open(&files, &drive, "/D/plain.db");
        let remaining = drive.remove("/D/data.db");
        files.rename("/D/plain.db", "/D/data.db", remaining);
        assert!(!lock(&replaced).deleted);
        assert_eq!(lock(&replaced).path, "/d/link.db");
        assert!(Arc::ptr_eq(&files.get("/D/data.db").unwrap(), &moving));
        assert!(Arc::ptr_eq(&files.get("/D/link.db").unwrap(), &replaced));
    }
}
