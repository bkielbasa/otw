//! Which pages of a process's watched memory (VirtualAlloc with
//! MEM_WRITE_WATCH) were written since they were last reset (#2571): the
//! table behind `GuestMemory::written_pages`, with no CPU in it.
//!
//! What counts as written, as Windows counts it (windows-oracle
//! `watch2571.c`, run 52416710401, and `kern2260.c`):
//!
//! - a page the program writes, or the system for it (ReadFile);
//! - a page touched for the first time since it was committed or its
//!   contents were given up, read or written: it is made then;
//! - not a write that faults (a read-only page).
//!
//! A page whose contents are given up (decommitted, discarded, MEM_RESET)
//! is not written any more, unless its protection was changed after it was
//! written: that keeps what was known of it until a reset.
//!
//! A back end keeps the program's translations of a watched page that is
//! not written read-only, so that its first write comes here
//! ([`WriteWatch::store`]) and only then runs free. After
//! [`WriteWatch::pages`] with `reset` or [`WriteWatch::lose`] it must drop
//! every CPU's translations of the pages. OTW's own writes for the program
//! are noted after they are made ([`WriteWatch::note`]): one noted before
//! could be reported, and looked at, before it is there.
//!
//! Memory above 4 GiB is also seen at an alias below (`map_shared`): both
//! addresses are the same page here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

pub const PAGE: u64 = 0x1000;

/// A set of pages: 64 to a word by their numbers, words of zeros left out
/// (a garbage collector reserves 256 GiB and touches little of it).
#[derive(Debug, Default)]
struct Pages(BTreeMap<u64, u64>);

impl Pages {
    fn has(&self, page: u64) -> bool {
        let number = page / PAGE;
        self.0.get(&(number / 64)).is_some_and(|word| word >> (number % 64) & 1 != 0)
    }

    fn add(&mut self, page: u64) {
        let number = page / PAGE;
        *self.0.entry(number / 64).or_insert(0) |= 1 << (number % 64);
    }

    fn remove(&mut self, page: u64) {
        let number = page / PAGE;
        if let Some(word) = self.0.get_mut(&(number / 64)) {
            *word &= !(1 << (number % 64));
            if *word == 0 {
                self.0.remove(&(number / 64));
            }
        }
    }

    /// The first `most` pages that [start, end) touches, in order.
    fn within(&self, start: u64, end: u64, most: usize) -> Vec<u64> {
        let (first, last) = (start / PAGE, end.div_ceil(PAGE));
        let mut found = Vec::new();
        for (&index, &word) in self.0.range(first / 64..=last / 64) {
            let mut rest = word;
            while rest != 0 && found.len() < most {
                let number = index * 64 + u64::from(rest.trailing_zeros());
                rest &= rest - 1;
                if (first..last).contains(&number) {
                    found.push(number * PAGE);
                }
            }
        }
        found
    }
}

/// The watched ranges of one process.
#[derive(Debug, Default)]
pub struct WriteWatch {
    /// Start to end, whole pages.
    ranges: BTreeMap<u64, u64>,
    written: Pages,
    /// Of the pages written, those that stay so when their contents are
    /// given up (their protection was changed since).
    kept: Pages,
    /// The pages touched since they were made.
    present: Pages,
    /// Second addresses of watched memory: start to (end, the first
    /// address of what is there).
    aliases: BTreeMap<u64, (u64, u64)>,
    /// Pages the program may not write now (read-only, no access, guard):
    /// an access of its there may fault, and counts for nothing.
    refused: BTreeSet<u64>,
}

impl WriteWatch {
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Watch [start, start + size), whole pages, none written yet. False
    /// where some of it is watched already.
    pub fn watch(&mut self, start: u64, size: u64) -> bool {
        let Some(end) = start.checked_add(size) else { return false };
        if size == 0 || (start | size) % PAGE != 0 || self.ranges.range(..end).next_back().is_some_and(|(_, &e)| e > start) {
            return false;
        }
        self.ranges.insert(start, end);
        true
    }

    /// The range that starts at `start` is watched no longer.
    pub fn forget(&mut self, start: u64) {
        let Some(end) = self.ranges.remove(&start) else { return };
        for set in [&mut self.written, &mut self.kept, &mut self.present] {
            for page in set.within(start, end, usize::MAX) {
                set.remove(page);
            }
        }
        self.aliases.retain(|_, &mut (_, of)| of < start || of >= end);
        self.refused.retain(|&page| page < start || page >= end);
    }

    /// [at, at + size) is the memory at `of` too. Nothing where that is
    /// not watched.
    pub fn alias(&mut self, at: u64, size: u64, of: u64) {
        if self.watched(of) {
            self.aliases.insert(at, (at + size, of));
        }
    }

    /// The alias at `at` is gone.
    pub fn unalias(&mut self, at: u64) {
        self.aliases.remove(&at);
    }

    /// The program may write the pages of [start, start + size), or not.
    pub fn refuse(&mut self, start: u64, size: u64, refused: bool) {
        for page in pages(start, size) {
            let Some(page) = self.page(page) else { continue };
            if refused {
                self.refused.insert(page);
            } else {
                self.refused.remove(&page);
            }
        }
    }

    /// The protection of [start, start + size) was changed: its pages
    /// written stay so until a reset.
    pub fn keep(&mut self, start: u64, size: u64) {
        for page in pages(start, size) {
            if let Some(page) = self.page(page).filter(|&page| self.written.has(page)) {
                self.kept.add(page);
            }
        }
    }

    fn watched(&self, address: u64) -> bool {
        self.ranges.range(..=address).next_back().is_some_and(|(_, &end)| address < end)
    }

    /// Whether some of [start, start + size) is watched.
    pub fn overlaps(&self, start: u64, size: u64) -> bool {
        let end = start.saturating_add(size);
        self.ranges.range(..end).next_back().is_some_and(|(_, &e)| e > start) || self.aliases.range(..end).next_back().is_some_and(|(_, &(e, _))| e > start)
    }

    /// The watched page `address` is in, by its first address; None where
    /// nothing is watched.
    fn page(&self, address: u64) -> Option<u64> {
        let page = address & !(PAGE - 1);
        if self.watched(page) {
            return Some(page);
        }
        let (&start, &(end, of)) = self.aliases.range(..=page).next_back()?;
        (page < end).then(|| of + (page - start))
    }

    fn mark(&mut self, page: u64) {
        self.written.add(page);
        self.present.add(page);
    }

    /// OTW wrote [start, start + size) for the program.
    pub fn note(&mut self, start: u64, size: u64) {
        if self.is_empty() {
            return;
        }
        for page in pages(start, size) {
            if let Some(page) = self.page(page) {
                self.mark(page);
            }
        }
    }

    /// The program writes the page at `address` (the first write since its
    /// translations were dropped).
    pub fn store(&mut self, address: u64) {
        if let Some(page) = self.page(address).filter(|page| !self.refused.contains(page)) {
            self.mark(page);
        }
    }

    /// The program reads the page at `address`: written, if that makes it.
    pub fn load(&mut self, address: u64) {
        if let Some(page) = self.page(address).filter(|&page| !self.present.has(page) && !self.refused.contains(&page)) {
            self.mark(page);
        }
    }

    /// Whether the program's writes of the page at `address` need not be
    /// seen: it is not watched, or known as written.
    pub fn free(&self, address: u64) -> bool {
        self.page(address).is_none_or(|page| self.written.has(page))
    }

    /// The first `most` pages written in [start, start + size), in order;
    /// with `reset`, those are not written any more (the others stay).
    pub fn pages(&mut self, start: u64, size: u64, most: usize, reset: bool) -> Vec<u64> {
        let found = self.written.within(start, start.saturating_add(size), most);
        if reset {
            for &page in &found {
                self.written.remove(page);
                self.kept.remove(page);
            }
        }
        found
    }

    /// The contents of the whole pages [start, start + size) are given up:
    /// each is made again when next touched.
    pub fn lose(&mut self, start: u64, size: u64) {
        for page in pages(start, size) {
            let Some(page) = self.page(page) else { continue };
            self.present.remove(page);
            if !self.kept.has(page) {
                self.written.remove(page);
            }
        }
    }
}

/// The pages [start, start + size) touches: none without a size.
fn pages(start: u64, size: u64) -> impl Iterator<Item = u64> {
    let end = if size == 0 { 0 } else { start.saturating_add(size) };
    (start & !(PAGE - 1)..end).step_by(PAGE as usize)
}

#[cfg(test)]
#[path = "write_watch_tests.rs"]
mod tests;
