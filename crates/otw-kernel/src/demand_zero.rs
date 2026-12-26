//! Memory a process committed, made when first touched and given back
//! when decommitted (#2284): the bare-metal kernel's table of it.
//!
//! Windows charges a commit against the commit limit and takes a physical
//! page only when the page is first touched; a decommit (and
//! DiscardVirtualMemory, MEM_RESET) gives the pages back, and a page
//! touched again reads as zeros. V8 reserves cages of gigabytes and
//! commits and decommits pieces of them all the time, so every Chromium,
//! Electron and Firefox process counts on both.
//!
//! The kernel mapped a commit above 4 GiB whole (one zeroed allocation,
//! shared with its window below 4 GiB) and a decommit wrote zeros over
//! it: every frame of a commit was zeroed twice and none came back. Here
//! a commit is a [`DemandZero::commit`]ted chunk that holds no frame; the
//! page fault (and the kernel's own reads and writes of the program's
//! memory, which go the same way) asks [`DemandZero::touch`] for the
//! page's frame, taken zeroed then; [`DemandZero::discard`] takes the
//! frames of a range out for the kernel to unmap and hand back
//! ([`DemandZero::give_back`]).
//!
//! A chunk may be seen at a second address (its alias: the window below
//! 4 GiB through which the 32-bit parts of the subsystem reach it): both
//! addresses find the same frame.
//!
//! The commit charge ([`Usage::charged`]) is counted as Windows counts it
//! (windows-oracle `reset2340.c`, its COUNT lines: #2341): a commit
//! charges its pages whether touched or not, a discard and a reset
//! ([`DemandZero::discard`]) give the frames back and keep the charge, a
//! decommit ([`DemandZero::decommit`]) gives the frames back and takes
//! the charge off, a commit of decommitted pages
//! ([`DemandZero::recommit`]) charges them again when it is made, and a
//! release takes off what is charged. The subsystem keeps a decommitted
//! piece of a chunk mapped: a page of it touched with no commit before
//! takes a frame and is charged then.
//!
//! Committed memory that is no chunk (below 4 GiB, where a page is made
//! when touched by the kernel's own fault path) is charged here too, as
//! ranges of pages with no frames of this table's:
//! [`DemandZero::recommit`] of a range outside every chunk and
//! [`DemandZero::uncharge`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::memory::PageAccess;

#[cfg(test)]
mod tests;

const PAGE: u64 = 0x1000;

/// Runs of page numbers `[start, end)`, each with a value; none overlap,
/// and neighbours with the same value are one run.
struct Ranges<T> {
    runs: BTreeMap<u64, (u64, T)>,
}

impl<T: Copy + PartialEq> Ranges<T> {
    fn new() -> Self {
        Self { runs: BTreeMap::new() }
    }

    fn get(&self, page: u64) -> Option<T> {
        self.runs.range(..=page).next_back().filter(|(_, &(end, _))| page < end).map(|(_, &(_, value))| value)
    }

    /// How many pages of `[start, end)` have a value.
    fn held(&self, start: u64, end: u64) -> u64 {
        self.runs.range(..end).rev().take_while(|(_, &(e, _))| e > start).map(|(&s, &(e, _))| e.min(end) - s.max(start)).sum()
    }

    /// Give `[start, end)` `value` (None: no value).
    fn set(&mut self, start: u64, end: u64, value: Option<T>) {
        if start >= end {
            return;
        }
        let cut: Vec<(u64, u64, T)> = self.runs.range(..end).rev().take_while(|(_, &(e, _))| e > start).map(|(&s, &(e, v))| (s, e, v)).collect();
        for (s, e, v) in cut {
            self.runs.remove(&s);
            if s < start {
                self.runs.insert(s, (start, v));
            }
            if e > end {
                self.runs.insert(end, (e, v));
            }
        }
        let Some(value) = value else { return };
        let (mut start, mut end) = (start, end);
        if let Some((&s, _)) = self.runs.range(..start).next_back().filter(|(_, &(e, v))| e == start && v == value) {
            self.runs.remove(&s);
            start = s;
        }
        if let Some(&(e, _)) = self.runs.get(&end).filter(|&&(_, v)| v == value) {
            self.runs.remove(&end);
            end = e;
        }
        self.runs.insert(start, (end, value));
    }
}

/// Whether every byte of `[start, end)` lies in one of `ranges` (each
/// `[from, to)`, in any order, overlapping or not): the ranges a program
/// may use, asked before its own pages in a range are given back.
pub fn covered(ranges: &[(u64, u64)], start: u64, end: u64) -> bool {
    let mut at = start;
    while at < end {
        // The range holding `at` that reaches furthest.
        let Some(to) = ranges.iter().filter(|&&(from, to)| from <= at && at < to).map(|&(_, to)| to).max() else {
            return false;
        };
        at = to;
    }
    true
}

/// The whole pages `[first, last)` of `[va, end)` (none when `first` is
/// `last`), which are given back, and the parts of pages the range only
/// partly covers (address, length; at most one at each end), where
/// zeros are written.
pub fn whole_pages(va: u64, end: u64) -> (u64, u64, Vec<(u64, u64)>) {
    let first = va.saturating_add(PAGE - 1) & !(PAGE - 1);
    let last = end & !(PAGE - 1);
    let mut edges = Vec::new();
    if first > last {
        // Inside one page.
        if va < end {
            edges.push((va, end - va));
        }
        return (first, first, edges);
    }
    if va < first {
        edges.push((va, first - va));
    }
    if last < end {
        edges.push((last, end - last));
    }
    (first, last, edges)
}

/// A committed stretch of pages.
struct Chunk {
    pages: u64,
    /// Where the chunk is seen a second time.
    alias: Option<u64>,
    /// The pages touched: page number in the chunk → its frame.
    frames: BTreeMap<u64, u64>,
    /// What the program may do with the pages that are not read and write
    /// (`set_page_access` reaches only the pages mapped: kept here for
    /// those mapped later), at the chunk's own address.
    rights: Ranges<PageAccess>,
    /// The pages decommitted and neither committed nor touched since:
    /// not charged.
    decommitted: Ranges<()>,
}

/// What a process's committed memory costs (pages and frames of 4 KiB).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// The commit charge: pages committed and not decommitted (a
    /// discarded page stays charged), the committed pages outside the
    /// chunks included.
    pub charged: u64,
    /// Frames held now (pages touched and not given back).
    pub present: u64,
    /// Frames taken, each zeroed once when taken.
    pub zeroed: u64,
    /// Frames handed back to the kernel.
    pub given_back: u64,
}

/// What [`DemandZero::touch`] found at an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    /// No committed chunk holds the address.
    Elsewhere,
    /// The page has no frame yet and none could be taken.
    NoMemory,
    /// The page's frame, to map at the address touched with `access`;
    /// `fresh` when it was taken (zeroed) just now.
    Page { frame: u64, access: PageAccess, fresh: bool },
}

/// What [`DemandZero::discard`] took out: the kernel unmaps `runs`
/// (address, size: only pages that had a frame, at the chunk's address
/// and at its alias), then hands `frames` to [`DemandZero::give_back`].
/// `edges` (address, length) are the parts of pages the range only
/// partly covers: zeros are written there if the page has a frame.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dropped {
    pub runs: Vec<(u64, u64)>,
    pub frames: Vec<u64>,
    pub edges: Vec<(u64, u64)>,
}

/// What [`DemandZero::release`] took out: the chunk's size and alias (the
/// kernel unmaps both ranges), and its frames for
/// [`DemandZero::give_back`].
#[derive(Debug, PartialEq, Eq)]
pub struct Released {
    pub size: u64,
    pub alias: Option<u64>,
    pub frames: Vec<u64>,
}

/// A process's committed memory that is made when touched.
pub struct DemandZero {
    chunks: BTreeMap<u64, Chunk>,
    /// Alias address → its chunk's address.
    aliases: BTreeMap<u64, u64>,
    /// The committed pages outside the chunks: charged, with no frames
    /// here.
    plain: Ranges<()>,
    /// How many pages `plain` holds.
    plain_pages: u64,
    /// Hands a frame back to where frames come from.
    free: fn(u64),
    usage: Usage,
}

impl DemandZero {
    /// A table whose frames go back through `free` (after the kernel
    /// unmapped them: `give_back`; all that are left when the table is
    /// dropped).
    pub fn new(free: fn(u64)) -> Self {
        Self { chunks: BTreeMap::new(), aliases: BTreeMap::new(), plain: Ranges::new(), plain_pages: 0, free, usage: Usage::default() }
    }

    pub fn usage(&self) -> Usage {
        self.usage
    }

    /// How many of the pages charged are outside the chunks (no frame of
    /// this table's is ever behind those).
    pub fn plain(&self) -> u64 {
        self.plain_pages
    }

    /// Commit `[va, va + size)` (whole pages), seen at `alias` too: no
    /// frame is taken. False when it is not whole pages or overlaps a
    /// chunk.
    pub fn commit(&mut self, va: u64, size: u64, alias: Option<u64>) -> bool {
        let Some(end) = va.checked_add(size) else { return false };
        if size == 0 || va % PAGE != 0 || size % PAGE != 0 || alias.is_some_and(|low| low % PAGE != 0) {
            return false;
        }
        if self.chunks.range(..end).next_back().is_some_and(|(&start, chunk)| start + chunk.pages * PAGE > va) {
            return false;
        }
        let pages = size / PAGE;
        // (What was charged there as plain pages is the chunk's now.)
        self.uncharge(va, size);
        self.chunks.insert(va, Chunk { pages, alias, frames: BTreeMap::new(), rights: Ranges::new(), decommitted: Ranges::new() });
        if let Some(low) = alias {
            self.aliases.insert(low, va);
        }
        self.usage.charged += pages;
        true
    }

    /// The chunk holding `address` (at its own address or its alias): its
    /// address, the page's number in it, and whether through the alias.
    fn find(&self, address: u64) -> Option<(u64, u64, bool)> {
        if let Some((&start, chunk)) = self.chunks.range(..=address).next_back() {
            if address - start < chunk.pages * PAGE {
                return Some((start, (address - start) / PAGE, false));
            }
        }
        let (&low, &start) = self.aliases.range(..=address).next_back()?;
        let chunk = self.chunks.get(&start)?;
        (address - low < chunk.pages * PAGE).then(|| (start, (address - low) / PAGE, true))
    }

    /// Whether a committed chunk holds `address` (or its alias does).
    pub fn holds(&self, address: u64) -> bool {
        self.find(address).is_some()
    }

    /// Whether some of `[start, end)` lies in a chunk or in a chunk's
    /// alias.
    pub fn overlaps(&self, start: u64, end: u64) -> bool {
        let size = |chunk: &Chunk| chunk.pages * PAGE;
        self.chunks.range(..end).next_back().is_some_and(|(&at, chunk)| at + size(chunk) > start)
            || self.aliases.range(..end).rev().any(|(&low, at)| self.chunks.get(at).is_some_and(|chunk| low + size(chunk) > start))
    }

    /// The frame of the page at `address`, if it was touched.
    pub fn frame(&self, address: u64) -> Option<u64> {
        let (start, page, _) = self.find(address)?;
        self.chunks.get(&start)?.frames.get(&page).copied()
    }

    /// The page at `address` is touched (a page fault, or the kernel
    /// about to read or write there): its frame, taken from `zeroed` (a
    /// frame of zeros, or None when there is none) the first time.
    pub fn touch(&mut self, address: u64, zeroed: impl FnOnce() -> Option<u64>) -> Touch {
        let Some((start, page, through_alias)) = self.find(address) else { return Touch::Elsewhere };
        let chunk = self.chunks.get_mut(&start).expect("found chunk");
        // (The alias is the subsystem's way in: the rights are the
        // program's, at the address it was given.)
        let access = if through_alias { PageAccess::ReadWrite } else { chunk.rights.get(page).unwrap_or(PageAccess::ReadWrite) };
        if let Some(&frame) = chunk.frames.get(&page) {
            return Touch::Page { frame, access, fresh: false };
        }
        let Some(frame) = zeroed() else { return Touch::NoMemory };
        chunk.frames.insert(page, frame);
        // (A decommitted page the subsystem left mapped, used with no
        // commit before: it holds a frame, so it is charged.)
        if chunk.decommitted.get(page).is_some() {
            chunk.decommitted.set(page, page + 1, None);
            self.usage.charged += 1;
        }
        self.usage.present += 1;
        self.usage.zeroed += 1;
        Touch::Page { frame, access, fresh: true }
    }

    /// The program's rights to the pages of `[va, va + size)` that lie in
    /// chunks (at their own addresses), for the pages mapped later.
    pub fn set_access(&mut self, va: u64, size: u64, access: PageAccess) {
        let end = va.saturating_add(size).saturating_add(PAGE - 1) & !(PAGE - 1);
        let va = va & !(PAGE - 1);
        let value = (access != PageAccess::ReadWrite).then_some(access);
        for (&start, chunk) in self.chunks.range_mut(..end).rev() {
            let chunk_end = start + chunk.pages * PAGE;
            if chunk_end <= va {
                break;
            }
            chunk.rights.set((va.max(start) - start) / PAGE, (end.min(chunk_end) - start) / PAGE, value);
        }
    }

    /// Whether every byte of `[va, end)` lies in a chunk (at its own
    /// address), the chunks one after another.
    fn in_chunks(&self, va: u64, end: u64) -> bool {
        let mut at = va;
        while at < end {
            match self.find(at) {
                Some((start, _, false)) => at = start + self.chunks[&start].pages * PAGE,
                _ => return false,
            }
        }
        true
    }

    /// Take the frames of `[va, va + len)` out (DiscardVirtualMemory,
    /// MEM_RESET): its whole pages read as zeros when next touched, and
    /// stay charged. None when some of the range lies in no chunk
    /// (nothing is changed then).
    pub fn discard(&mut self, va: u64, len: u64) -> Option<Dropped> {
        self.take_out(va, len, false)
    }

    /// Decommit `[va, va + len)` (MEM_DECOMMIT): as [`Self::discard`],
    /// and its whole pages are no longer charged, until
    /// [`Self::recommit`] (or a touch) charges them again.
    pub fn decommit(&mut self, va: u64, len: u64) -> Option<Dropped> {
        self.take_out(va, len, true)
    }

    /// How many pages a commit of `[va, va + len)` (the pages it
    /// reaches) would charge: those decommitted, where the range lies in
    /// chunks; those not yet charged, where it lies outside every chunk
    /// and alias; none of a range that is partly in a chunk.
    pub fn uncharged(&self, va: u64, len: u64) -> u64 {
        let Some(end) = va.checked_add(len).and_then(|end| end.checked_add(PAGE - 1)) else { return 0 };
        let (first, last) = (va & !(PAGE - 1), end & !(PAGE - 1));
        if first >= last {
            return 0;
        }
        if self.in_chunks(first, last) {
            let mut pages = 0;
            for (&start, chunk) in self.chunks.range(..last).rev() {
                let chunk_end = start + chunk.pages * PAGE;
                if chunk_end <= first {
                    break;
                }
                pages += chunk.decommitted.held((first.max(start) - start) / PAGE, (last.min(chunk_end) - start) / PAGE);
            }
            return pages;
        }
        if self.overlaps(first, last) {
            return 0;
        }
        (last - first) / PAGE - self.plain.held(first / PAGE, last / PAGE)
    }

    /// `[va, va + len)` is committed (again): the pages
    /// [`Self::uncharged`] counts are charged. Their number.
    pub fn recommit(&mut self, va: u64, len: u64) -> u64 {
        let pages = self.uncharged(va, len);
        if pages == 0 {
            return 0;
        }
        let (first, last) = (va & !(PAGE - 1), (va + len + PAGE - 1) & !(PAGE - 1));
        if self.in_chunks(first, last) {
            for (&start, chunk) in self.chunks.range_mut(..last).rev() {
                let chunk_end = start + chunk.pages * PAGE;
                if chunk_end <= first {
                    break;
                }
                chunk.decommitted.set((first.max(start) - start) / PAGE, (last.min(chunk_end) - start) / PAGE, None);
            }
        } else {
            self.plain.set(first / PAGE, last / PAGE, Some(()));
            self.plain_pages += pages;
        }
        self.usage.charged += pages;
        pages
    }

    /// The committed pages outside the chunks that `[va, va + len)`
    /// reaches are committed no longer (decommitted, or their region
    /// released): their number, taken off the charge.
    pub fn uncharge(&mut self, va: u64, len: u64) -> u64 {
        let Some(end) = va.checked_add(len).and_then(|end| end.checked_add(PAGE - 1)) else { return 0 };
        let (first, last) = (va / PAGE, end / PAGE);
        let pages = self.plain.held(first, last);
        if pages != 0 {
            self.plain.set(first, last, None);
            self.plain_pages -= pages;
            self.usage.charged -= pages;
        }
        pages
    }

    fn take_out(&mut self, va: u64, len: u64, decommit: bool) -> Option<Dropped> {
        let end = va.checked_add(len)?;
        if !self.in_chunks(va, end) {
            return None;
        }
        let (first, last, edges) = whole_pages(va, end);
        let mut dropped = Dropped { edges, ..Dropped::default() };
        if first >= last {
            return Some(dropped);
        }
        for (&start, chunk) in self.chunks.range_mut(..last).rev() {
            let chunk_end = start + chunk.pages * PAGE;
            if chunk_end <= first {
                break;
            }
            let (from, to) = ((first.max(start) - start) / PAGE, (last.min(chunk_end) - start) / PAGE);
            if decommit {
                let newly = (to - from) - chunk.decommitted.held(from, to);
                chunk.decommitted.set(from, to, Some(()));
                self.usage.charged -= newly;
            }
            let pages: Vec<u64> = chunk.frames.range(from..to).map(|(&page, _)| page).collect();
            // Runs of pages one after another, unmapped together.
            let mut index = 0;
            while index < pages.len() {
                let mut next = index + 1;
                while next < pages.len() && pages[next] == pages[next - 1] + 1 {
                    next += 1;
                }
                let (offset, size) = (pages[index] * PAGE, (next - index) as u64 * PAGE);
                dropped.runs.push((start + offset, size));
                if let Some(low) = chunk.alias {
                    dropped.runs.push((low + offset, size));
                }
                index = next;
            }
            for page in pages {
                dropped.frames.extend(chunk.frames.remove(&page));
            }
        }
        self.usage.present -= dropped.frames.len() as u64;
        Some(dropped)
    }

    /// The chunk committed at `va` goes: no longer charged.
    pub fn release(&mut self, va: u64) -> Option<Released> {
        let chunk = self.chunks.remove(&va)?;
        if let Some(low) = chunk.alias {
            self.aliases.remove(&low);
        }
        let frames: Vec<u64> = chunk.frames.into_values().collect();
        self.usage.charged -= chunk.pages - chunk.decommitted.held(0, chunk.pages);
        self.usage.present -= frames.len() as u64;
        Some(Released { size: chunk.pages * PAGE, alias: chunk.alias, frames })
    }

    /// Hand back frames taken out by `discard` or `release`, once no
    /// page table and no processor's translation cache names them.
    pub fn give_back(&mut self, frames: Vec<u64>) {
        self.usage.given_back += frames.len() as u64;
        for frame in frames {
            (self.free)(frame);
        }
    }

    /// Every chunk goes and its frames are handed back (the process's
    /// page tables are gone, or going with it).
    pub fn clear(&mut self) {
        let starts: Vec<u64> = self.chunks.keys().copied().collect();
        for start in starts {
            if let Some(released) = self.release(start) {
                self.give_back(released.frames);
            }
        }
        self.usage.charged -= self.plain_pages;
        self.plain = Ranges::new();
        self.plain_pages = 0;
    }
}

impl Drop for DemandZero {
    fn drop(&mut self) {
        self.clear();
    }
}
