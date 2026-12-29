//! One open file's contents (`open_files`), read from its drive a part at
//! a time and changed in pages kept here until they are written back
//! (#1806).
//!
//! The kernel's files were read whole when first opened and written back
//! whole: a program opening a 172 MB DLL to read its headers read all of
//! it from the disk (Firefox: 7.5 GB in its first three minutes, from a
//! USB stick). Here a read takes from the drive what it asks for, and
//! what handles write is kept in pages ([`PAGE`] bytes) over the drive's
//! bytes until it is written back: a small file whole, as a new copy, a
//! bigger one in the parts that changed ([`WHOLE`]).
//!
//! Built in both builds (with `std` only for its tests).

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

/// The bytes of a page of changes.
pub const PAGE: usize = 4096;

/// Where open files' contents are on their drives: read from there and
/// written back there (the kernel's files; a model in the tests).
pub trait Store {
    /// Up to `buffer.len()` bytes of the file at `path` from `offset`: how
    /// many (fewer at its end); None if it cannot be read.
    fn read_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize>;
    /// Make the file at `path` hold `data` (made, or replaced): whether
    /// it does.
    fn write_whole(&self, path: &str, data: &[u8]) -> bool;
    /// Change the file at `path` where it is: `size` bytes long (cut, or
    /// grown by zeros), then `parts` (offset, bytes) written over it:
    /// whether it was.
    fn write_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> bool;
    /// Whether the file at `path`, `on_drive` bytes long there, can be
    /// made `size` bytes long on its drive (room for it, #1828).
    fn can_hold(&self, _path: &str, _on_drive: u64, _size: u64) -> bool {
        true
    }
    /// What was written back to the drive of `path` is on its medium when
    /// this returns (its disk's cache flushed, #1833): whether it is.
    fn sync(&self, _path: &str) -> bool {
        true
    }
    /// Room for the file at `path` to grow from `from` bytes (on its
    /// drive, or as far as promised already) to `to`, kept for it until
    /// [`Store::unpromise`] (#1834): where the promise reaches (`to` or
    /// further: whole clusters), or None when the drive has no room.
    fn promise(&self, _path: &str, _from: u64, _to: u64) -> Option<u64> {
        Some(u64::MAX)
    }
    /// Give back what [`Store::promise`] kept between `from` and `to`
    /// bytes: the file written back (its clusters taken), cut or deleted.
    fn unpromise(&self, _path: &str, _from: u64, _to: u64) {}
}

/// Why a write was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The drive has no room for what it adds (ERROR_DISK_FULL, #1834).
    Full,
    /// What the file holds where it writes part of a page could not be
    /// read.
    Unreadable,
}

/// How long a change an open file holds may wait before it is written
/// back, whatever its handles do (#1826): Windows' lazy writer runs every
/// second and writes an eighth of the pages not written recently each
/// time ("File Caching", Microsoft Learn), so a change reaches the disk
/// within seconds of being made. A file written to all the time is still
/// written back this long after its first change.
pub const WRITE_BACK_AFTER_US: u64 = 4_000_000;

/// Files up to this size are written back whole, as a new copy that
/// replaces the old in one step: cut off part-way (the power), the file is
/// old or new, not part of each. Bigger ones are written back in the
/// parts that changed (`Store::write_parts`).
pub const WHOLE: u64 = 256 * 1024;

/// Changes a file over [`WHOLE`] keeps in memory at most: past this they
/// are written back (as Windows' lazy writer does), not only at a flush
/// or the last close (a 66 MB download held whole until it closed).
pub const HELD: usize = 8 << 20;

/// What the lazy writer writes back of a file per step, the file's lock
/// let go between two (#1837, `OpenFiles::write_back`): a program's read
/// of the file waits for one step, not for all of it (8 MiB held: a
/// second or more on a slow USB stick).
pub const SLICE: usize = 1 << 20;

/// `data` made `size` bytes long (cut, or grown by zeros), then `parts`
/// (offset, bytes) written over it, as far as `size` goes: a file's
/// `Store::write_parts` where its drive writes files whole. False if it
/// cannot be that long.
pub fn patch(data: &mut Vec<u8>, size: u64, parts: &[(u64, &[u8])]) -> bool {
    if crate::sized::resize(data, size).is_none() {
        return false;
    }
    for &(at, bytes) in parts {
        let start = at.min(size) as usize;
        let n = bytes.len().min(data.len() - start);
        data[start..start + n].copy_from_slice(&bytes[..n]);
    }
    true
}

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
    /// Changed since last written back.
    pub dirty: bool,
    /// Deleted while open: never written back.
    pub deleted: bool,
    /// When (the system's clock, microseconds) the first change not yet
    /// written back was made ([`Contents::changed`]): a while after, it
    /// is written back whatever the handles do (#1826, [`Contents::due`]).
    pub since: Option<u64>,
    /// How long the file is, as its handles have made it.
    size: u64,
    /// How long it is on its drive (as last looked up or written back).
    on_drive: u64,
    /// How long its drive has promised it room to be (#1834,
    /// [`Store::promise`]): what the clusters from `on_drive` to here are
    /// kept for until it is written back. At or below `on_drive`: none.
    promised: u64,
    /// How much of the file on its drive is still its: below, its bytes
    /// are the drive's where no page holds them; above, zeros (the file
    /// was cut shorter since, or is longer than on the drive).
    valid: u64,
    /// Pages changed since written back, by index; zeros past `size`.
    pages: BTreeMap<u64, Box<[u8]>>,
}

impl Contents {
    /// The file at `path` on its drive, `size` bytes long there.
    pub fn on_drive(path: &str, file: Option<(u64, u64)>, size: u64) -> Self {
        Self { path: path.into(), file, size, on_drive: size, valid: size, promised: size, ..Self::default() }
    }

    /// How long the file may be with no more room asked of its drive.
    fn room(&self) -> u64 {
        self.promised.max(self.on_drive)
    }

    /// Room on its drive for the file to be `size` bytes long: what it was
    /// promised, or promised now (#1834, [`Store::promise`]: asked only
    /// past what was promised before, which is whole clusters, so a log
    /// written a line at a time asks once a cluster). False, nothing
    /// changed, if the drive has none.
    fn make_room(&mut self, store: &dyn Store, size: u64) -> bool {
        if size <= self.room() {
            return true;
        }
        match store.promise(&self.path, self.room(), size) {
            Some(reach) => {
                self.promised = reach.max(size);
                true
            }
            None => false,
        }
    }

    /// The file went from `old` bytes long on its drive to `on_drive`
    /// (written back): what the drive kept for it settled (#1834). Grown,
    /// the clusters it took are no longer promised; cut, it is promised
    /// again what it is to grow to (the clusters it gave back may go to
    /// another file meanwhile).
    fn settle(&mut self, store: &dyn Store, old: u64) {
        let new = self.on_drive;
        if new >= old {
            let taken = new.min(self.promised);
            if taken > old {
                store.unpromise(&self.path, old, taken);
            }
            self.promised = self.promised.max(new);
        } else {
            if self.promised > old {
                store.unpromise(&self.path, old, self.promised);
            }
            self.promised = new;
            if self.size > new {
                if let Some(reach) = store.promise(&self.path, new, self.size) {
                    self.promised = reach.max(self.size);
                }
            }
        }
    }

    /// What the drive still keeps for the file past `keep` bytes, given
    /// back: it will not need it (written back whole, or deleted).
    fn give_back(&mut self, store: &dyn Store, keep: u64) {
        let keep = keep.max(self.on_drive);
        if self.promised > keep {
            store.unpromise(&self.path, keep, self.promised);
        }
        self.promised = keep;
    }

    /// How long the file is.
    pub fn len(&self) -> u64 {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// Up to `buffer.len()` bytes from `offset`: how many (0 at or past
    /// the end); None if the drive could not be read.
    pub fn read_at(&self, store: &dyn Store, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        if offset >= self.size {
            return Some(0);
        }
        let n = (buffer.len() as u64).min(self.size - offset) as usize;
        let page = PAGE as u64;
        let mut done = 0;
        while done < n {
            let at = offset + done as u64;
            let index = at / page;
            // The next page of changes from here.
            let next = self.pages.range(index..).next();
            if let Some((&first, bytes)) = next.filter(|(&first, _)| first == index) {
                let within = (at - first * page) as usize;
                let take = (PAGE - within).min(n - done);
                buffer[done..done + take].copy_from_slice(&bytes[within..within + take]);
                done += take;
                continue;
            }
            // Up to that page: the drive's bytes, then zeros.
            let until = next.map_or(u64::MAX, |(&first, _)| first * page);
            let take = (until - at).min((n - done) as u64) as usize;
            let from_drive = if at < self.valid { ((self.valid - at) as usize).min(take) } else { 0 };
            if from_drive > 0 {
                let got = store.read_at(&self.path, at, &mut buffer[done..done + from_drive])?;
                // (Shorter on the drive than it was: the rest zeros.)
                buffer[done + got..done + from_drive].fill(0);
            }
            buffer[done + from_drive..done + take].fill(0);
            done += take;
        }
        Some(n)
    }

    /// The whole file.
    pub fn read_all(&self, store: &dyn Store) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        crate::sized::resize(&mut data, self.size)?;
        self.read_at(store, 0, &mut data)?;
        Some(data)
    }

    /// The page `index` to change: kept, or made from what the file holds
    /// there now.
    fn page(&mut self, store: &dyn Store, index: u64) -> Option<&mut Box<[u8]>> {
        if !self.pages.contains_key(&index) {
            let mut bytes = crate::sized::zeroed(PAGE)?.into_boxed_slice();
            let start = index * PAGE as u64;
            if start < self.valid.min(self.size) {
                self.read_at(store, start, &mut bytes)?;
            }
            self.pages.insert(index, bytes);
        }
        self.pages.get_mut(&index)
    }

    /// Write `bytes` at `position`, or at the end of the file for a handle
    /// that appends (Windows' FILE_APPEND_DATA without FILE_WRITE_DATA,
    /// the C library's `_O_APPEND`: every write goes to the end, wherever
    /// the handle's position is, #580); past the end, the gap is zeros.
    /// The position after the write, or `None` if the file cannot grow
    /// that far or what it holds could not be read ([`Contents::write`]).
    pub fn write_at(&mut self, store: &dyn Store, position: u64, bytes: &[u8], append: bool) -> Option<u64> {
        self.write(store, position, bytes, append).ok()
    }

    /// [`Contents::write_at`], saying why not: a write that makes the
    /// file longer than its drive has room for is refused before anything
    /// is written (#1834, [`Refused::Full`]), as Windows' WriteFile fails
    /// with ERROR_DISK_FULL then (FAT: the clusters are taken before the
    /// data is written, fastfat's FatCommonWrite).
    pub fn write(&mut self, store: &dyn Store, position: u64, bytes: &[u8], append: bool) -> Result<u64, Refused> {
        let start = if append { self.size } else { position };
        let end = start.checked_add(bytes.len() as u64).ok_or(Refused::Full)?;
        if end > self.size && !self.make_room(store, end) {
            return Err(Refused::Full);
        }
        let page = PAGE as u64;
        let mut done = 0;
        while done < bytes.len() {
            let at = start + done as u64;
            let (index, within) = (at / page, (at % page) as usize);
            let take = (PAGE - within).min(bytes.len() - done);
            // A whole page written needs nothing of what was there.
            if within == 0 && take == PAGE {
                self.pages.insert(index, bytes[done..done + PAGE].to_vec().into_boxed_slice());
            } else {
                self.page(store, index).ok_or(Refused::Unreadable)?[within..within + take].copy_from_slice(&bytes[done..done + take]);
            }
            done += take;
        }
        self.size = self.size.max(end);
        self.dirty = true;
        // Much held: written back now (kept if that fails).
        if self.size > WHOLE && self.held() > HELD {
            self.flush(store);
        }
        Ok(end)
    }

    /// [`Contents::set_len`], if the file's drive can hold it (#1828):
    /// made longer, room for it is promised first (#1834,
    /// [`Store::promise`]), and false (nothing changed) if there is none,
    /// as Windows refuses SetEndOfFile then (it takes the clusters at
    /// once). What is promised is kept for it until it is written back:
    /// another file cannot take it meanwhile.
    pub fn resize(&mut self, store: &dyn Store, size: u64) -> bool {
        if size > self.size && !self.make_room(store, size) {
            return false;
        }
        self.set_len(size);
        true
    }

    /// Whether the file could be `size` bytes long: no longer than now or
    /// than promised, or its drive has room beyond that (an allocation
    /// asked for, #1828; asked, not promised).
    pub fn can_hold(&self, store: &dyn Store, size: u64) -> bool {
        size <= self.size.max(self.room()) || store.can_hold(&self.path, self.room(), size)
    }

    /// Make the file `size` bytes long: cut, or grown by zeros.
    pub fn set_len(&mut self, size: u64) {
        if size < self.size {
            let page = PAGE as u64;
            self.valid = self.valid.min(size);
            self.pages.retain(|&index, _| index * page < size);
            if let Some(bytes) = self.pages.get_mut(&(size / page)) {
                bytes[(size % page) as usize..].fill(0);
            }
        }
        self.size = size;
        self.dirty = true;
    }

    /// Hold everything here, nothing on the drive: the file is about to
    /// go from it (deleted, or replaced by a rename) while its handles
    /// still read it (as on Windows). Whether it could be read, and there
    /// was memory for it (a running program's file is open, 240 MiB of an
    /// Electron one, #2853); if not, it is as it was.
    pub fn detach(&mut self, store: &dyn Store) -> bool {
        let pages = self.size.div_ceil(PAGE as u64);
        let Some(mut read) = crate::sized::with_capacity(pages as usize) else { return false };
        for index in 0..pages {
            if self.pages.contains_key(&index) {
                continue;
            }
            if self.page(store, index).is_none() {
                for index in read {
                    self.pages.remove(&index);
                }
                return false;
            }
            read.push(index);
        }
        self.valid = 0;
        true
    }

    /// Write what changed back to the drive (nothing if it was deleted):
    /// whether it was. A file up to [`WHOLE`] bytes is written whole (a
    /// new copy for the old); a bigger one, the pages that changed and
    /// its length.
    pub fn flush(&mut self, store: &dyn Store) -> bool {
        self.write_back(store, usize::MAX) == Some(true)
    }

    /// [`Contents::flush`] a step at a time (#1837): at most `most` bytes
    /// of the pages that changed this step (at least one page), the first
    /// ones first. Some(true) once everything is on the drive, Some(false)
    /// with more left for the next step, None if it could not be written
    /// (it is kept). A file up to [`WHOLE`] bytes is written whole, in one
    /// step.
    ///
    /// Each step leaves the file whole on the drive as far as it goes:
    /// its length there is where the pages written reach (or what it was),
    /// the rest held as before; it is the length its handles made it only
    /// after the last step. Between two steps the file may be read and
    /// changed again (the lazy writer lets go of it, `OpenFiles::write_back`):
    /// a page changed after its step was written is simply held again,
    /// for the next write-back.
    pub fn write_back(&mut self, store: &dyn Store, most: usize) -> Option<bool> {
        if self.deleted {
            // (Never written back: what was promised for it given back.)
            self.give_back(store, 0);
        }
        if !self.dirty || self.deleted {
            self.dirty = false;
            self.since = None;
            return Some(true);
        }
        if self.size <= WHOLE {
            let data = self.read_all(store)?;
            if !store.write_whole(&self.path, &data) {
                return None;
            }
            self.pages.clear();
            return Some(self.written_back(store, self.size));
        }
        // Cut since, then grown again: cut on the drive first (what is
        // past the cut is zeros now, not its bytes).
        if self.valid < self.on_drive {
            if !store.write_parts(&self.path, self.valid, &[]) {
                return None;
            }
            let old = self.on_drive;
            self.on_drive = self.valid;
            self.settle(store, old);
        }
        // The pages that changed, up to `most` bytes of them, neighbours
        // joined.
        let page = PAGE as u64;
        let mut runs: Vec<(u64, Vec<u8>)> = Vec::new();
        let (mut taken, mut last) = (0usize, None);
        for (&index, bytes) in &self.pages {
            if taken >= most {
                break;
            }
            let start = index * page;
            let n = (self.size - start).min(page) as usize;
            match runs.last_mut() {
                Some((at, run)) if *at + run.len() as u64 == start => run.extend_from_slice(&bytes[..n]),
                _ => runs.push((start, bytes[..n].to_vec())),
            }
            taken += PAGE;
            last = Some(index);
        }
        let more = last.is_some_and(|last| self.pages.range(last + 1..).next().is_some());
        // (Not the last step: as long as the pages written reach.)
        let size = match last {
            Some(last) if more => ((last + 1) * page).min(self.size).max(self.on_drive),
            _ => self.size,
        };
        let parts: Vec<(u64, &[u8])> = runs.iter().map(|(at, run)| (*at, run.as_slice())).collect();
        if !store.write_parts(&self.path, size, &parts) {
            return None;
        }
        if let Some(last) = last {
            self.pages = self.pages.split_off(&(last + 1));
        }
        if more {
            self.valid = size;
            let old = self.on_drive;
            self.on_drive = size;
            self.settle(store, old);
            return Some(false);
        }
        Some(self.written_back(store, size))
    }

    /// The last step of a write-back wrote the file `size` bytes long on
    /// its drive, all of it: nothing held, what its drive kept settled.
    fn written_back(&mut self, store: &dyn Store, size: u64) -> bool {
        self.valid = size;
        let old = self.on_drive;
        self.on_drive = size;
        self.settle(store, old);
        // (All of it on the drive: nothing more to keep.)
        self.give_back(store, size);
        self.dirty = false;
        self.since = None;
        true
    }

    /// A handle changed the file at `now_us`: the first change since it
    /// was last written back starts its time (`due`).
    pub fn changed(&mut self, now_us: u64) {
        if self.dirty && self.since.is_none() {
            self.since = Some(now_us);
        }
    }

    /// Whether it should be written back at `now_us`: it has changes
    /// (and is not deleted), the first made `after_us` ago or more; with
    /// no time given (the machine stopping), any changes at all.
    pub fn due(&self, now_us: u64, after_us: Option<u64>) -> bool {
        self.dirty
            && !self.deleted
            && match after_us {
                None => true,
                Some(after) => self.since.is_some_and(|since| now_us.saturating_sub(since) >= after),
            }
    }

    /// The bytes held in pages of changes.
    pub fn held(&self) -> usize {
        self.pages.len() * PAGE
    }
}
