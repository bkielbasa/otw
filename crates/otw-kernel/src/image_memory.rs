//! A module's memory as the loader makes it for a starting process
//! (#2853): the image's pages, shared by every process that has the same
//! file at the same base, and what is this process's own, the pages the
//! loader writes import slots into and what it puts after the image (the
//! command line, the variables the program imports).
//!
//! An Electron program's eight processes each held its 240 MiB image as
//! pages of their own. Now they map the shared ones copy-on-write, as they
//! do a big DLL's (`module::shared_image`): a page is read from the file
//! when a process first touches it, once for all of them, and a process
//! that writes one gets a copy.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::loader::{self, LoadError};
use crate::memory::{shared_pages, SharedPages};
use crate::pe::PeImage;

const PAGE: usize = 0x1000;

/// The memory of one module, from its base up.
#[derive(Clone, Default)]
pub struct ImageMemory {
    /// The image's pages, as every process with this file here has them.
    shared: Option<Arc<SharedPages>>,
    /// The pages of them this process has otherwise, by number, whole.
    changed: BTreeMap<usize, Vec<u8>>,
    /// What follows the shared pages; all of the memory without them.
    own: Vec<u8>,
    /// Bytes inside it could not be had ([`Self::missed`]).
    missed: core::cell::Cell<bool>,
}

impl core::fmt::Debug for ImageMemory {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ImageMemory({:#x} bytes, {:#x} shared, {} pages changed)", self.len(), self.shared_len(), self.changed.len())
    }
}

/// Memory no other process shares.
impl From<Vec<u8>> for ImageMemory {
    fn from(own: Vec<u8>) -> Self {
        Self { own, ..Self::default() }
    }
}

impl ImageMemory {
    /// `image` laid out and relocated for its `image_base`. One read in
    /// parts is shared: the pages under its file's identity and that base
    /// while some process has them, else new ones, filled as they are
    /// touched. Any other is laid out now, for this process alone.
    pub fn of(name: &str, image: &PeImage) -> Result<Self, LoadError> {
        let Some(parts) = &image.parts else {
            return loader::map_image(name, image).map(Self::from);
        };
        let mut error = None;
        let key = format!("program image {} at {:#x}", parts.identity(), image.image_base);
        let shared = shared_pages(&key, || match crate::image_file::source(name, image) {
            Ok(source) => SharedPages::lazy(image.size_of_image as usize, Box::new(source?)),
            Err(wrong) => {
                error = Some(wrong);
                None
            }
        });
        match shared {
            Some(shared) => Ok(Self { shared: Some(shared), ..Self::default() }),
            None => Err(error.unwrap_or_else(|| LoadError::NoMemory(name.to_owned()))),
        }
    }

    /// Its length in bytes (the shared pages whole).
    pub fn len(&self) -> usize {
        self.shared_len() + self.own.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn shared_len(&self) -> usize {
        self.shared.as_ref().map_or(0, |shared| shared.len())
    }

    /// The pages shared with other processes, to map at the base.
    pub fn shared(&self) -> Option<&Arc<SharedPages>> {
        self.shared.as_ref()
    }

    /// What this process has of its own: (offset, bytes) in order, the
    /// changed pages of the shared ones, then what follows them.
    pub fn own(&self) -> impl Iterator<Item = (usize, &[u8])> {
        let changed = self.changed.iter().map(|(index, bytes)| (index * PAGE, bytes.as_slice()));
        changed.chain((!self.own.is_empty()).then(|| (self.shared_len(), self.own.as_slice())))
    }

    /// The bytes this process's list of it takes (for the shared pages:
    /// `SharedPages::filled_count`).
    pub fn own_bytes(&self) -> usize {
        self.changed.values().map(Vec::capacity).sum::<usize>() + self.own.capacity()
    }

    /// `len` bytes from `at`: None past its end, or when they cannot be
    /// had (the file cannot be read, no memory: [`Self::missed`]).
    pub fn read(&self, at: usize, len: usize) -> Option<Vec<u8>> {
        if at.checked_add(len)? > self.len() {
            return None;
        }
        let Some(mut out) = crate::sized::zeroed(len) else {
            self.missed.set(true);
            return None;
        };
        self.copy(at, &mut out).then_some(out)
    }

    /// The pointer (or number) of `width` bytes, at most 8, at `at`: None
    /// as [`Self::read`].
    pub fn number(&self, at: usize, width: usize) -> Option<u64> {
        let mut bytes = [0u8; 8];
        let within = at.checked_add(width)? <= self.len();
        (within && self.copy(at, bytes.get_mut(..width)?)).then(|| u64::from_le_bytes(bytes))
    }

    /// Whether some bytes inside it that were asked for could not be had:
    /// what was made of them is not to be used.
    pub fn missed(&self) -> bool {
        self.missed.get()
    }

    /// Fill `out` from `at` (in it): whether all of it could be had.
    fn copy(&self, at: usize, out: &mut [u8]) -> bool {
        let had = self.copy_pages(at, out);
        if !had {
            self.missed.set(true);
        }
        had
    }

    fn copy_pages(&self, at: usize, out: &mut [u8]) -> bool {
        let shared_len = self.shared_len();
        let mut done = 0;
        while done < out.len() {
            let from = at + done;
            if from >= shared_len {
                let rest = &mut out[done..];
                rest.copy_from_slice(&self.own[from - shared_len..][..rest.len()]);
                return true;
            }
            let within = from % PAGE;
            let n = (out.len() - done).min(PAGE - within);
            let part = &mut out[done..done + n];
            match self.changed.get(&(from / PAGE)) {
                Some(page) => part.copy_from_slice(&page[within..within + n]),
                None if self.shared.as_ref().is_some_and(|shared| shared.copy(from, part)) => {}
                None => return false,
            }
            done += n;
        }
        true
    }

    /// Put `bytes` at `at`, for this process alone: None past the end, or
    /// when there is no memory for a page of its own.
    pub fn write(&mut self, at: usize, bytes: &[u8]) -> Option<()> {
        if at.checked_add(bytes.len())? > self.len() {
            return None;
        }
        let shared_len = self.shared_len();
        let mut done = 0;
        while done < bytes.len() {
            let to = at + done;
            if to >= shared_len {
                self.own[to - shared_len..][..bytes.len() - done].copy_from_slice(&bytes[done..]);
                return Some(());
            }
            let (index, within) = (to / PAGE, to % PAGE);
            let n = (bytes.len() - done).min(PAGE - within);
            if !self.changed.contains_key(&index) {
                let page = self.read(index * PAGE, PAGE)?;
                self.changed.insert(index, page);
            }
            self.changed.get_mut(&index)?[within..within + n].copy_from_slice(&bytes[done..done + n]);
            done += n;
        }
        Some(())
    }

    /// Make it at least `len` bytes long (zeros), or None and leave it be.
    /// Never by doubling, as a list grows: the memory of a 240 MiB program
    /// asked for 480 MiB more to hold its command line (#2853).
    pub fn grow(&mut self, len: usize) -> Option<()> {
        const SPARE: usize = 0x1_0000;
        let len = len.saturating_sub(self.shared_len());
        if self.own.len() >= len {
            return Some(());
        }
        if self.own.capacity() < len {
            let more = len - self.own.len() + SPARE;
            crate::sized::reserve(&mut self.own, more)?;
        }
        self.own.resize(len, 0);
        Some(())
    }

    /// All of it in order, a part at a time, to `take` (offset, bytes):
    /// whether it took all and all could be had. (For a CPU that has the
    /// process's memory apart: the emulator's.)
    pub fn all(&self, mut take: impl FnMut(usize, &[u8]) -> bool) -> bool {
        const PART: usize = 1 << 20;
        let shared_len = self.shared_len();
        let Some(mut part) = crate::sized::zeroed(PART.min(shared_len)) else { return false };
        for at in (0..shared_len).step_by(PART) {
            part.truncate(shared_len - at);
            if !self.copy(at, &mut part) || !take(at, &part) {
                return false;
            }
        }
        self.own.is_empty() || take(shared_len, &self.own)
    }
}

#[cfg(test)]
#[path = "image_memory_tests.rs"]
mod tests;
