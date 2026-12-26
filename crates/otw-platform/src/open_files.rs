//! The contents of the files open on the bare-metal kernel, one copy per
//! file however many handles have it open.
//!
//! The kernel's files are read from their drives a part at a time and what
//! handles write is kept in memory until written back (`file_pages`, #1806).
//! Each open handle kept a copy of its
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

pub use crate::file_pages::{Contents, Store};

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
    /// have it open, else the file on its drive, `load` its size there
    /// (`None`: no such file); its bytes are read when asked for.
    ///
    /// `load` looks the file up on the disk, which may take a while, and
    /// runs without the list of open files locked: every
    /// other file's open, and every question about an open file's size,
    /// would wait for it (while their callers hold their processes'
    /// locks). If another handle opened the file meanwhile, its contents
    /// win (they may have been written to already); if the file was
    /// written meanwhile (`writing`), it is read again.
    ///
    /// `file`: the file itself on its drive (`Contents::file`), when it
    /// is there and its drive tells files apart: opened by another of its
    /// names (a hard link), it is the copy that name has open.
    pub fn open(&self, path: &str, file: Option<(u64, u64)>, mut load: impl FnMut() -> Option<u64>) -> Option<Shared> {
        let key = key(path);
        let id = file.map(file_key);
        let keys: Vec<&str> = core::iter::once(key.as_str()).chain(id.as_deref()).collect();
        let publish = |map: &mut Map, size: u64| {
            let shared = Arc::new(Mutex::new(Contents::on_drive(path, file, size)));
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
            let size = load();
            let mut map = self.map();
            if let Some(shared) = find(&mut map, &key, id.as_deref(), true) {
                return Some(shared);
            }
            if self.begun(&keys) == before {
                return size.map(|size| publish(&mut map, size));
            }
        }
        // Written again and again: looked up with the list locked (no
        // other open of it can come in between).
        let mut map = self.map();
        if let Some(shared) = find(&mut map, &key, id.as_deref(), true) {
            return Some(shared);
        }
        load().map(|size| publish(&mut map, size))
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

    /// Write back what `contents`' handles changed (`Contents::flush`), as
    /// a write of the file on the disk (`writing`: of its name and of the
    /// file itself, so that an open of another of its names reading it
    /// meanwhile reads it again): whether it was.
    pub fn flush(&self, contents: &mut Contents, store: &dyn Store) -> bool {
        self.step(contents, store, usize::MAX) == Some(true)
    }

    /// A step of `contents`' write-back (`Contents::write_back`, at most
    /// `most` bytes of its pages), as a write of the file ([`OpenFiles::flush`]).
    fn step(&self, contents: &mut Contents, store: &dyn Store, most: usize) -> Option<bool> {
        if !contents.dirty || contents.deleted {
            return contents.write_back(store, most);
        }
        let file = contents.file.map(file_key);
        let path = contents.path.clone();
        let keys: Vec<&str> = core::iter::once(path.as_str()).chain(file.as_deref()).collect();
        self.writing(&keys, || contents.write_back(store, most))
    }

    /// The lazy writer's write-back of `shared` (#1837): [`OpenFiles::flush`]
    /// in steps of at most `slice` bytes of its pages, each with the file's
    /// lock, which is let go between two (`between` runs there: the kernel
    /// gives the processor to the threads waiting for the file), so that a
    /// program's read or write of the file waits for one step, not for the
    /// whole write-back of a big file. `first`: the file's lock, taken
    /// already, for the first step. No more steps than the pages held at
    /// the start need, and one: what is changed meanwhile past that is
    /// left for the next time (still held, still due). Whether no step
    /// failed (one that does leaves the rest held).
    pub fn write_back<'a>(&self, shared: &'a Shared, store: &dyn Store, slice: usize, first: Option<std::sync::MutexGuard<'a, Contents>>, between: &mut dyn FnMut()) -> bool {
        let slice = slice.max(1);
        let mut first = first;
        let mut steps: Option<usize> = None;
        loop {
            let mut contents = first.take().unwrap_or_else(|| lock(shared));
            let left = steps.get_or_insert(contents.held() / slice + 2);
            match self.step(&mut contents, store, slice) {
                None => return false,
                Some(true) => return true,
                Some(false) => {}
            }
            *left -= 1;
            if *left == 0 {
                return true;
            }
            drop(contents);
            between();
        }
    }

    /// FlushFileBuffers of the open file `shared` (#1833): what its
    /// handles changed written back ([`OpenFiles::flush`]), then its
    /// drive's cache flushed (`Store::sync`) with the file's lock let go,
    /// so that its other handles go on meanwhile. Whether both were: then
    /// every change made before the call is on the medium.
    pub fn sync(&self, shared: &Shared, store: &dyn Store) -> bool {
        let path = {
            let mut contents = lock(shared);
            if !self.flush(&mut contents, store) {
                return false;
            }
            contents.path.clone()
        };
        store.sync(&path)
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

    /// The open files due to be written back at `now_us`
    /// ([`Contents::due`]: changes held `after_us` or more; any, if None),
    /// each once whatever names it is open by. One busy now (a handle
    /// reading or writing it) is left for the next time asked (the list
    /// is not kept locked waiting for it), or, with no time given (the
    /// machine stopping), given for the caller to wait for.
    pub fn due(&self, now_us: u64, after_us: Option<u64>) -> Vec<Shared> {
        let map = self.map();
        let mut due: Vec<Shared> = Vec::new();
        for weak in map.values() {
            let Some(shared) = weak.upgrade() else { continue };
            if due.iter().any(|other| Arc::ptr_eq(other, &shared)) {
                continue;
            }
            let wanted = match shared.try_lock() {
                Ok(contents) => contents.due(now_us, after_us),
                Err(_) => after_us.is_none(),
            };
            if wanted {
                due.push(shared);
            }
        }
        due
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

    /// The paths (in lower case) of the files a handle has open now: to
    /// say what keeps a drive from being closed (#2275).
    pub fn paths(&self) -> Vec<String> {
        self.map().iter().filter(|(path, contents)| !path.starts_with('\0') && contents.strong_count() > 0).map(|(path, _)| path.clone()).collect()
    }
}

#[cfg(test)]
mod tests;
