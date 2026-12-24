//! One open file's contents (`open_files`), read from its drive a part at
//! a time and changed in pages kept here until they are written back
//! (#1806).
//!
//! The kernel's files were read whole when first opened and written back
//! whole: a program opening a 172 MB DLL to read its headers read all of
//! it from the disk (Firefox: 7.5 GB in its first three minutes, from a
//! USB stick). Here a read takes from the drive what it asks for, and
//! what handles write is kept in pages ([`PAGE`] bytes) over the drive's
//! bytes until it is written back.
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
    /// How long the file is, as its handles have made it.
    size: u64,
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
        Self { path: path.into(), file, size, valid: size, ..Self::default() }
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
            let mut bytes = vec![0u8; PAGE].into_boxed_slice();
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
    /// that far or what it holds could not be read.
    pub fn write_at(&mut self, store: &dyn Store, position: u64, bytes: &[u8], append: bool) -> Option<u64> {
        let start = if append { self.size } else { position };
        let end = start.checked_add(bytes.len() as u64)?;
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
                self.page(store, index)?[within..within + take].copy_from_slice(&bytes[done..done + take]);
            }
            done += take;
        }
        self.size = self.size.max(end);
        self.dirty = true;
        Some(end)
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
    /// still read it (as on Windows). Whether it could be read.
    pub fn detach(&mut self, store: &dyn Store) -> bool {
        let pages = self.size.div_ceil(PAGE as u64);
        for index in 0..pages {
            if self.page(store, index).is_none() {
                return false;
            }
        }
        self.valid = 0;
        true
    }

    /// Write what changed back to the drive (nothing if it was deleted):
    /// whether it was.
    pub fn flush(&mut self, store: &dyn Store) -> bool {
        if self.dirty && !self.deleted {
            let Some(data) = self.read_all(store) else { return false };
            if !store.write_whole(&self.path, &data) {
                return false;
            }
            self.pages.clear();
            self.valid = self.size;
        }
        self.dirty = false;
        true
    }

    /// The bytes held in pages of changes.
    pub fn held(&self) -> usize {
        self.pages.len() * PAGE
    }
}
