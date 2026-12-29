//! VirtualAlloc's MEM_RESET and MEM_RESET_UNDO (#2340, #2384): a program
//! tells the system it no longer needs what is in a range of committed
//! pages, and may take that back. Allocators purge with it where
//! DiscardVirtualMemory is missing or fails (mozjemalloc, PartitionAlloc);
//! OTW answered success and kept every page.
//!
//! What Windows does (windows-oracle `reset2340.c`, runs 51922154454 and
//! 51922485213, and `reset2384.c`, run 52467402298, Server 2025 and 2022,
//! x86 and x64 alike but for addresses at the end of the address space;
//! replayed by `reset_tests` and `reset_more_tests` from
//! testdata/reset2340-windows.txt and reset2384-windows.txt):
//!
//! - Both take MEM_RESET or MEM_RESET_UNDO alone (with MEM_COMMIT,
//!   MEM_RESERVE, MEM_TOP_DOWN, each other...: ERROR_INVALID_PARAMETER,
//!   87) and a size (0: 87). The protection is not used but checked
//!   ([`checked`]): 87 for one that is none, ERROR_NOT_SUPPORTED (50) for
//!   the bits 0x800 to 0x40000.
//! - The range is the whole pages inside it: the address rounded up, the
//!   end rounded down, and that address returned. No whole page
//!   (unaligned by less than a page) or NULL: ERROR_INVALID_ADDRESS (487);
//!   an address below 64 KiB: 87. It has to lie in one allocation: freed
//!   memory, past the allocation or across two is 487. An image or a view
//!   of a file (read-only, copy-on-write) is ERROR_USER_MAPPED_FILE
//!   (1224); a view of the paging file mapped read-only 87, another one
//!   and the heap's pages are taken.
//! - MEM_RESET succeeds on pages of any protection (read-only, no access,
//!   guard: unchanged after) and on reserved or decommitted pages, which
//!   it leaves as they are. The pages keep their contents while the
//!   system has no need of the memory (read right after, after the
//!   working set was emptied: the same), and their commit charge.
//! - MEM_RESET_UNDO succeeds when every page of the range is reset, and
//!   the contents are then whole; else ERROR_BUSY (170). Either way the
//!   range is reset no longer (a second undo: 170; an undo of four pages
//!   of which two were reset: 170, and those two then 170 too). A page
//!   is reset no longer once it is written (not when read) or
//!   decommitted; a protection change or a commit of committed pages
//!   leaves it reset. And once the system took the pages (round p: as
//!   much memory taken as the machine has): the undo is 170, the block
//!   reads as zeros, a block not reset beside it kept its contents.
//! - DiscardVirtualMemory leaves its pages reset, over zeros, until they
//!   are written or read (a view's: written). So does
//!   OfferVirtualMemory, until the pages are reclaimed (`discard`).
//!
//! OTW takes the pages at the reset, where it can give them back
//! (`GuestMemory::discard_at`: the host's memory on the test runner, the
//! frames on the kernel, through the unmap that waits for readers,
//! #2339): committed, private, read-write pages of a reservation, not
//! offered. They read as zeros from then on and an undo of them answers
//! 170, as Windows does once it took them. The other committed pages
//! (another protection, a view, the heap, a stack; or memory that cannot
//! be given back) keep their contents and are remembered as reset
//! ([`Reset`]) with a hash of them: an undo finds a page written since
//! by its bytes. Of a page a discard took the kernel says whether
//! anything touched it since (`GuestMemory::page_made`).
//!
//! Where a program could still tell OTW from Windows (#2731): a kept page written
//! with the bytes it had counts as not written (the undo succeeds, and
//! the contents are whole); and a view of the paging file is looked at
//! alone, where Windows leaves a page reset that was written through
//! another view, and ends its state in every view when an undo through
//! one fails.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::vmem::spans::Spans;
use crate::win32::{discard, mapped_file, vmem, ApiContext, ApiOutcome, GuestMemory};

pub const MEM_RESET: u32 = 0x8_0000;
pub const MEM_RESET_UNDO: u32 = 0x100_0000;
/// The allocation types this module answers.
pub const KINDS: u32 = MEM_RESET | MEM_RESET_UNDO;

const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_BUSY: u32 = 170;
const ERROR_INVALID_ADDRESS: u32 = 487;
const ERROR_USER_MAPPED_FILE: u32 = 1224;
const PAGE: u64 = 0x1000;
const MEM_COMMIT: u64 = 0x1000;
const MEM_FREE: u64 = 0x1_0000;
const MEM_PRIVATE: u64 = 0x2_0000;
const MEM_MAPPED: u64 = 0x4_0000;
const MEM_IMAGE: u64 = 0x100_0000;
const PAGE_NOACCESS: u32 = 1;
const PAGE_READWRITE: u64 = 4;
/// PAGE_READWRITE, PAGE_WRITECOPY and their executable forms.
const WRITABLE: u64 = 0xCC;
/// The executable page protections.
const EXECUTABLE: u32 = 0xF0;
/// PAGE_GUARD, PAGE_NOCACHE and PAGE_WRITECOMBINE.
const MODIFIERS: u32 = 0x700;
/// PAGE_TARGETS_INVALID, which only an executable protection takes.
const TARGETS_INVALID: u32 = 0x4000_0000;
/// The bits of a protection answered ERROR_NOT_SUPPORTED.
const NOT_SUPPORTED: u32 = 0x7_F800;
/// The first address a program may have, and the end of a 64-bit
/// program's.
const LOWEST: u64 = 0x1_0000;
const END_64: u64 = 0x7FFF_FFFF_0000;

/// The pages of this process an undo may succeed for (the offered ones
/// are `discard`'s).
#[derive(Debug, Default)]
pub struct Reset {
    /// Reset, their contents still there.
    kept: Spans,
    /// The hash of each of those that was not all zeros ([`contents`]).
    hashes: BTreeMap<u64, Option<u64>>,
    /// Discarded: zeros, and reset until something touches them.
    discarded: Spans,
}

impl Reset {
    fn is_empty(&self) -> bool {
        self.kept.is_empty() && self.discarded.is_empty()
    }

    fn remove(&mut self, start: u64, end: u64) {
        self.kept.remove(start, end);
        self.discarded.remove(start, end);
        let gone: Vec<u64> = self.hashes.range(start..end.max(start)).map(|(&page, _)| page).collect();
        for page in gone {
            self.hashes.remove(&page);
        }
    }
}

/// The hash of the contents of the page at `page`: 0 for a page of zeros
/// (one nothing touched yet is not made for it), None where it cannot be
/// read.
fn contents(memory: &mut dyn GuestMemory, page: u64) -> Option<u64> {
    if memory.page_made(page) == Some(false) {
        return Some(0);
    }
    let bytes = memory.read_bytes_at(page, PAGE as usize)?;
    Some(if bytes.iter().all(|&b| b == 0) { 0 } else { mapped_file::hash(&bytes) })
}

/// `[start, end)` is reset no longer.
fn remove(ctx: &ApiContext, start: u64, end: u64) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.ext.find::<Reset>().is_some_and(|reset| !reset.is_empty()) {
        shared.ext.get_mut::<Reset>().remove(start, end);
    }
}

/// `[start, end)` is decommitted, released or unmapped: neither reset nor
/// offered.
pub fn forget(ctx: &ApiContext, start: u64, end: u64) {
    remove(ctx, start, end);
    discard::forget(ctx, start, end);
}

/// The pages `[start, end)` are offered, which has its own state (`discard`).
pub(crate) fn offered(ctx: &ApiContext, start: u64, end: u64) {
    remove(ctx, start, end);
}

/// The pages `[start, end)` are reset, with the contents they have now.
pub(crate) fn keep(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u64, end: u64) {
    if start >= end {
        return;
    }
    let mut hashes = Vec::new();
    for page in (start..end).step_by(PAGE as usize) {
        let hash = contents(memory, page);
        if hash != Some(0) {
            hashes.push((page, hash));
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let reset = shared.ext.get_mut::<Reset>();
    reset.remove(start, end);
    reset.kept.add(start, end);
    reset.hashes.extend(hashes);
}

/// The pages `[start, end)` were discarded: zeros, and reset until
/// touched; a view's (`view`) until written.
pub(crate) fn discarded(ctx: &ApiContext, start: u64, end: u64, view: bool) {
    let mut shared = ctx.shared.borrow_mut();
    let reset = shared.ext.get_mut::<Reset>();
    reset.remove(start, end);
    if view { &mut reset.kept } else { &mut reset.discarded }.add(start, end);
}

/// Whether a discarded page was not touched since: where the memory does
/// not know, whether it is still zeros.
fn untouched(memory: &mut dyn GuestMemory, page: u64) -> bool {
    match memory.page_made(page) {
        Some(made) => !made,
        None => contents(memory, page) == Some(0),
    }
}

/// Whether an undo finds the page at `page` reset and whole.
fn whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u64) -> bool {
    enum State {
        Discarded,
        Kept(Option<u64>),
    }
    let state = {
        let shared = ctx.shared.borrow();
        let reset = shared.ext.find::<Reset>();
        if reset.is_some_and(|reset| reset.discarded.at(page).is_some()) {
            State::Discarded
        } else if let Some(reset) = reset.filter(|reset| reset.kept.at(page).is_some()) {
            State::Kept(reset.hashes.get(&page).copied().unwrap_or(Some(0)))
        } else {
            return discard::offered_whole(&shared, page);
        }
    };
    match state {
        State::Discarded => untouched(memory, page),
        State::Kept(hash) => contents(memory, page) == hash,
    }
}

/// Whether VirtualAlloc's arguments ask for a reset or its undo.
pub fn asked(a: &[u64]) -> bool {
    a.get(2).is_some_and(|&kind| kind as u32 & KINDS != 0)
}

/// VirtualAlloc(address, size, MEM_RESET or MEM_RESET_UNDO, protect) of
/// a 32- or 64-bit program, the address whole.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(ApiOutcome::wide(
        match virtual_alloc(ctx, memory, arg(0), arg(1), arg(2) as u32, arg(3) as u32) {
            Ok(at) => at,
            Err(code) => {
                ctx.shared.borrow_mut().last_error = code;
                0
            }
        },
        4,
    ))
}

/// The protection given is one: exactly one of the eight, at most one of
/// PAGE_GUARD, PAGE_NOCACHE and PAGE_WRITECOMBINE and none with
/// PAGE_NOACCESS, PAGE_TARGETS_INVALID with an executable one; else the
/// error.
pub(crate) fn checked(protect: u32) -> Result<(), u32> {
    if protect & NOT_SUPPORTED != 0 {
        return Err(ERROR_NOT_SUPPORTED);
    }
    let (base, modifiers, rest) = (protect & 0xFF, protect & MODIFIERS, protect & !(0xFF | MODIFIERS));
    let one = base.is_power_of_two() && modifiers.count_ones() <= 1 && (base != PAGE_NOACCESS || modifiers == 0);
    let rest_fits = rest == 0 || (rest == TARGETS_INVALID && base & EXECUTABLE != 0);
    if one && rest_fits { Ok(()) } else { Err(ERROR_INVALID_PARAMETER) }
}

/// The committed stretches of the whole pages `[start, end)` and whether
/// each may be given back, or the error Windows answers for the range.
fn committed(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u64, end: u64) -> Result<Vec<(u64, u64, bool)>, u32> {
    let mut stretches = Vec::new();
    let mut allocation = None;
    let mut refused = None;
    let mut at = start;
    while at < end {
        let Some([base, allocation_base, allocated, length, state, protect, kind]) = discard::values(ctx, memory, at) else {
            return Err(ERROR_INVALID_ADDRESS);
        };
        // One allocation, none of it free.
        if state == MEM_FREE || length == 0 || *allocation.get_or_insert(allocation_base) != allocation_base {
            return Err(ERROR_INVALID_ADDRESS);
        }
        // (Said once the whole range is known to be in it.)
        if kind == MEM_IMAGE || (kind == MEM_MAPPED && vmem::shows_file(ctx, at)) {
            refused = Some(ERROR_USER_MAPPED_FILE);
        } else if kind == MEM_MAPPED && allocated & WRITABLE == 0 {
            refused = Some(ERROR_INVALID_PARAMETER);
        }
        let to = (base + length).min(end);
        if state == MEM_COMMIT {
            let reservation = if at > u64::from(u32::MAX) { vmem::owns_high(ctx, at) } else { vmem::owns(ctx, at as u32) };
            let plain = protect == PAGE_READWRITE && kind == MEM_PRIVATE && reservation && !discard::any_offered(ctx, at, to);
            stretches.push((at, to, plain));
        }
        at = base + length;
    }
    refused.map_or(Ok(stretches), Err)
}

/// VirtualAlloc with MEM_RESET or MEM_RESET_UNDO: the first whole page
/// of the range, or the error.
pub fn virtual_alloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64, kind: u32, protect: u32) -> Result<u64, u32> {
    if kind != MEM_RESET && kind != MEM_RESET_UNDO {
        return Err(ERROR_INVALID_PARAMETER);
    }
    checked(protect)?;
    if size == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if address == 0 {
        return Err(ERROR_INVALID_ADDRESS);
    }
    let x64 = ctx.shared.borrow().x64;
    let Some(end) = address.checked_add(size).filter(|&end| address >= LOWEST && (!x64 || end <= END_64)) else {
        return Err(ERROR_INVALID_PARAMETER);
    };
    // The whole pages inside the range.
    let (start, end) = (address.next_multiple_of(PAGE), end & !(PAGE - 1));
    if start >= end {
        return Err(ERROR_INVALID_ADDRESS);
    }
    let stretches = committed(ctx, memory, start, end)?;
    if kind == MEM_RESET_UNDO {
        // Whole only if every page is reset and still there; reset no
        // longer either way.
        let whole = (start..end).step_by(PAGE as usize).all(|page| whole(ctx, memory, page));
        remove(ctx, start, end);
        discard::undone(ctx, start, end);
        return if whole { Ok(start) } else { Err(ERROR_BUSY) };
    }
    for (from, to, plain) in stretches {
        if plain {
            // Pages a discard took and nothing touched since: as they
            // were, the rest given back: zeros from now on, and not reset
            // for an undo.
            let zeros = still_discarded(ctx, memory, from, to);
            if memory.discard_at(from, (to - from) as usize) {
                let mut shared = ctx.shared.borrow_mut();
                let reset = shared.ext.get_mut::<Reset>();
                reset.remove(from, to);
                for page in zeros {
                    reset.discarded.add(page, page + PAGE);
                }
                continue;
            }
        }
        // (An offered page's state is `discard`'s.)
        let mut at = from;
        for page in discard::reset_offered(ctx, from, to) {
            keep(ctx, memory, at, page);
            at = page + PAGE;
        }
        keep(ctx, memory, at, to);
    }
    Ok(start)
}

/// The discarded pages of `[from, to)` nothing touched since.
fn still_discarded(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u64, to: u64) -> Vec<u64> {
    let parts = ctx.shared.borrow().ext.find::<Reset>().map(|reset| reset.discarded.within(from, to)).unwrap_or_default();
    parts.into_iter().flat_map(|(start, end)| (start..end).step_by(PAGE as usize)).filter(|&page| untouched(memory, page)).collect()
}
