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
//! Built in both builds (with `std` only for its tests).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

/// One open file's contents, shared by its handles.
#[derive(Debug, Default)]
pub struct Contents {
    /// Where the contents are written back.
    pub path: String,
    pub data: Vec<u8>,
    /// Changed since last written back.
    pub dirty: bool,
    /// Deleted while open: never written back.
    pub deleted: bool,
}

pub type Shared = Arc<Mutex<Contents>>;

/// The files open now, by path in lower case.
#[derive(Debug, Default)]
pub struct OpenFiles {
    open: Mutex<BTreeMap<String, Weak<Mutex<Contents>>>>,
}

fn key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

impl OpenFiles {
    pub const fn new() -> Self {
        Self { open: Mutex::new(BTreeMap::new()) }
    }

    fn map(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Weak<Mutex<Contents>>>> {
        self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The contents of `path` if a handle has it open.
    pub fn get(&self, path: &str) -> Option<Shared> {
        self.map().get(&key(path)).and_then(Weak::upgrade)
    }

    /// The contents of `path` for a new handle: those of the handles that
    /// have it open, else what `load` reads (`None`: no such file).
    pub fn open(&self, path: &str, load: impl FnOnce() -> Option<Vec<u8>>) -> Option<Shared> {
        let mut map = self.map();
        let key = key(path);
        if let Some(shared) = map.get(&key).and_then(Weak::upgrade) {
            return Some(shared);
        }
        let data = load()?;
        let shared = Arc::new(Mutex::new(Contents { path: path.into(), data, dirty: false, deleted: false }));
        map.retain(|_, weak| weak.strong_count() > 0);
        map.insert(key, Arc::downgrade(&shared));
        Some(shared)
    }

    /// `from` was renamed `to`: its open handles now write to `to`, and an
    /// open file that was at `to` (replaced) is gone.
    pub fn rename(&self, from: &str, to: &str) {
        let mut map = self.map();
        if let Some(replaced) = map.remove(&key(to)).and_then(|w| w.upgrade()) {
            replaced.lock().unwrap_or_else(std::sync::PoisonError::into_inner).deleted = true;
        }
        if let Some(weak) = map.remove(&key(from)) {
            if let Some(shared) = weak.upgrade() {
                shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).path = to.into();
            }
            map.insert(key(to), weak);
        }
    }

    /// `path` was deleted: its open handles keep their contents (as on
    /// Windows and Linux) but no longer write them back, and opening the
    /// path again finds a new file.
    pub fn remove(&self, path: &str) {
        if let Some(shared) = self.map().remove(&key(path)).and_then(|w| w.upgrade()) {
            shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).deleted = true;
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Contents> {
        shared.lock().unwrap()
    }

    #[test]
    fn handles_of_one_file_share_its_contents() {
        // SQLite's second connection reads what the first wrote, before
        // either closes the file.
        let files = OpenFiles::new();
        let writer = files.open("/C/Profile/places.sqlite", || Some(Vec::new())).unwrap();
        lock(&writer).data.extend_from_slice(b"SQLite format 3\0");
        lock(&writer).dirty = true;
        let reader = files.open("/C/PROFILE/Places.sqlite", || panic!("read from the disk again")).unwrap();
        assert_eq!(&lock(&reader).data[..6], b"SQLite");
        assert!(Arc::ptr_eq(&writer, &reader));
    }

    #[test]
    fn a_file_closed_by_every_handle_is_read_again() {
        let files = OpenFiles::new();
        drop(files.open("/C/a.txt", || Some(b"old".to_vec())).unwrap());
        let again = files.open("/C/a.txt", || Some(b"new".to_vec())).unwrap();
        assert_eq!(lock(&again).data, b"new");
        assert!(files.open("/C/missing.txt", || None).is_none());
    }

    #[test]
    fn rename_and_delete_follow_open_files() {
        let files = OpenFiles::new();
        let temp = files.open("/C/data.safe.tmp", || Some(b"new".to_vec())).unwrap();
        let old = files.open("/C/data.safe.bin", || Some(b"old".to_vec())).unwrap();
        files.rename("/C/data.safe.tmp", "/C/data.safe.bin");
        assert_eq!(lock(&temp).path, "/C/data.safe.bin");
        assert!(lock(&old).deleted, "the file replaced is not written back");
        assert!(Arc::ptr_eq(&files.get("/C/DATA.SAFE.BIN").unwrap(), &temp));
        assert!(files.get("/C/data.safe.tmp").is_none());
        files.remove("/C/data.safe.bin");
        assert!(lock(&temp).deleted);
        assert!(files.get("/C/data.safe.bin").is_none());
    }
}
