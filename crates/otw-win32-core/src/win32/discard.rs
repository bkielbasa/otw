//! DiscardVirtualMemory, OfferVirtualMemory and ReclaimVirtualMemory
//! (#2132): what a program tells the system of memory whose contents it
//! no longer needs. Chromium's PartitionAlloc discards the free pages of
//! its slot spans, hundreds of times while VS Code starts.
//!
//! What Windows answers (windows-oracle `vsc2132.c`, run 51767167001,
//! Server 2025 and 2022, x86 and x64 alike; replayed by `discard_tests`
//! from testdata/vsc2132-windows.txt). Each returns its error code itself
//! (0, ERROR_SUCCESS), the last error left as it was on a failure:
//!
//! - DiscardVirtualMemory takes a page-aligned range of pages, a whole
//!   number of them, each committed and read-write (PAGE_READWRITE, not
//!   execute-read-write, not read-only, no guard): private memory, the
//!   heap's, a mapped view's alike; anything else (an unaligned address
//!   or size, a size of 0, NULL, a range running past its region into
//!   reserved or decommitted pages, freed or reserved memory, an image)
//!   is ERROR_INVALID_PARAMETER (87). Done, it returns 0 with the last
//!   error ERROR_NOT_LOCKED (158), and the pages read back as zeros
//!   (2 MiB alike, and pages never touched).
//! - OfferVirtualMemory takes the same ranges and a priority from
//!   VmOfferPriorityVeryLow (1) to VmOfferPriorityNormal (4) (0 or 5 and
//!   more: 87); the pages become PAGE_NOACCESS (still committed, and a
//!   read of them an access violation). A range already offered, or one
//!   not read-write, is 87.
//! - ReclaimVirtualMemory takes back a range offered (each of its pages):
//!   0, its contents as they were (the system did not need them), and
//!   PAGE_READWRITE again; one not offered (or unaligned, reserved,
//!   freed) is 87.
//!
//! And of offered pages and MEM_RESET_UNDO (`reset2384.c`, run
//! 52467402298, #2384; replayed by `reset_more_tests` from
//! testdata/reset2384-windows.txt):
//!
//! - Offered pages count as reset: an undo of them succeeds, once. The
//!   pages stay PAGE_NOACCESS and offered, but a reclaim of a range with
//!   one of them in it is then ERROR_BUSY (170), as if the system had
//!   taken the pages: they are read-write and offered no longer all the
//!   same, their contents still there. An undo that fails ends the state
//!   too; a reset brings it back (the reclaim is 0).
//! - VirtualProtect takes offered pages back: a reclaim is then 87, and
//!   an undo finds them reset if no undo did before.
//! - A discard of offered pages is 87 (their contents kept).
//! - A writable view of a file: both answer ERROR_USER_MAPPED_FILE
//!   (1224). The offer does nothing; the discard writes zeros all the
//!   same, which reach the file.
//!
//! A discard keeps the pages' commit charge (windows-oracle
//! `reset2340.c`, #2341: only a decommit takes it off), so it goes to
//! the kernel as a discard (`discard_at`), not as a decommit.
//!
//! OTW discards by giving the pages back to the host, which hands out
//! zero pages again (`zero_pages_at`, #2208; written with zeros where the
//! memory cannot be given back), and offers by protecting them
//! (`vmem::virtual_protect`), which neither VirtualAlloc nor VirtualFree
//! sees otherwise. Memory above 4 GiB keeps no protection of its own
//! (#522): an offered page there stays readable, and only this module's
//! list of offered pages tells it is offered. The heap's pages, which
//! VirtualQuery calls PAGE_EXECUTE_READWRITE here, are refused (87, #2730).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::{reset, vmem, ApiContext, ApiOutcome, GuestMemory, SharedState};

const ERROR_SUCCESS: u64 = 0;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_NOT_LOCKED: u32 = 158;
const PAGE: u64 = 0x1000;
const ERROR_BUSY: u64 = 170;
const ERROR_USER_MAPPED_FILE: u64 = 1224;
const MEM_COMMIT: u64 = 0x1000;
const MEM_MAPPED: u64 = 0x4_0000;
const PAGE_NOACCESS: u32 = 1;
const PAGE_READWRITE: u64 = 4;
/// VmOfferPriorityVeryLow to VmOfferPriorityNormal.
const PRIORITIES: core::ops::RangeInclusive<u64> = 1..=4;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DiscardVirtualMemory" | "ReclaimVirtualMemory" => 2,
        "OfferVirtualMemory" => 3,
        _ => return None,
    })
}

/// The pages of this process offered and not reclaimed, and whether each
/// still counts as reset (no undo took it back since).
#[derive(Debug, Default)]
pub struct Offered(BTreeMap<u64, bool>);

/// MEMORY_BASIC_INFORMATION's values at `address`, as VirtualQuery gives
/// them: base, allocation base, allocation protection, size, state,
/// protection, type.
pub(crate) fn values(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Option<[u64; 7]> {
    if address > u64::from(u32::MAX) {
        vmem::query_high(ctx, address).or_else(|| vmem::image_query_high(ctx, memory, address)).or_else(|| vmem::free_query_high(ctx, memory, address))
    } else {
        Some(vmem::query(ctx, memory, address as u32).map(u64::from))
    }
}

/// The offered pages of `[start, end)`.
fn offered_in(shared: &SharedState, start: u64, end: u64) -> Vec<u64> {
    shared.ext.find::<Offered>().map(|offered| offered.0.range(start..end.max(start)).map(|(&page, _)| page).collect()).unwrap_or_default()
}

/// Whether a page of `[start, end)` is offered.
pub(crate) fn any_offered(ctx: &ApiContext, start: u64, end: u64) -> bool {
    ctx.shared.borrow().ext.find::<Offered>().is_some_and(|offered| offered.0.range(start..end.max(start)).next().is_some())
}

/// Whether the page at `page` is offered and an undo finds it reset.
pub(crate) fn offered_whole(shared: &SharedState, page: u64) -> bool {
    shared.ext.find::<Offered>().is_some_and(|offered| offered.0.get(&page) == Some(&true))
}

fn mark(ctx: &ApiContext, start: u64, end: u64, reset: bool) -> Vec<u64> {
    let mut shared = ctx.shared.borrow_mut();
    let pages = offered_in(&shared, start, end);
    if let Some(offered) = shared.ext.find_mut::<Offered>() {
        for &page in &pages {
            offered.0.insert(page, reset);
        }
    }
    pages
}

/// An undo of `[start, end)`: its offered pages are reset no longer (and
/// a reclaim of one is ERROR_BUSY).
pub(crate) fn undone(ctx: &ApiContext, start: u64, end: u64) {
    mark(ctx, start, end, false);
}

/// A reset of `[start, end)`: the offered pages of it, reset again.
pub(crate) fn reset_offered(ctx: &ApiContext, start: u64, end: u64) -> Vec<u64> {
    mark(ctx, start, end, true)
}

/// `[start, end)` is offered no longer (decommitted, released): each page
/// that was, and whether an undo would have found it reset.
pub(crate) fn forget(ctx: &ApiContext, start: u64, end: u64) -> Vec<(u64, bool)> {
    let mut shared = ctx.shared.borrow_mut();
    let pages = offered_in(&shared, start, end);
    let Some(offered) = shared.ext.find_mut::<Offered>() else { return Vec::new() };
    pages.into_iter().filter_map(|page| offered.0.remove_entry(&page)).collect()
}

/// VirtualProtect made `[start, end)` `protect`: its offered pages are the
/// program's again, and still reset unless an undo took them back.
pub(crate) fn protected(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u64, end: u64, protect: u32) {
    if protect & 0xFF == PAGE_NOACCESS {
        return;
    }
    for (page, whole) in forget(ctx, start & !(PAGE - 1), end) {
        if whole {
            reset::keep(ctx, memory, page, page + PAGE);
        }
    }
}

/// `[address, address + size)` as pages Windows takes: aligned, a whole
/// number of them, each committed and exactly PAGE_READWRITE. Its regions,
/// whether each is a view's; else the error: ERROR_INVALID_PARAMETER, or
/// ERROR_USER_MAPPED_FILE for one that is only refused for the view of a
/// file in it.
fn taken(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> Result<Vec<(u64, u64, bool)>, u64> {
    if address == 0 || size == 0 || address % PAGE != 0 || size % PAGE != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let end = address.checked_add(size).ok_or(ERROR_INVALID_PARAMETER)?;
    if any_offered(ctx, address, end) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut regions = Vec::new();
    let mut file = false;
    let mut at = address;
    while at < end {
        match values(ctx, memory, at) {
            Some([base, _, _, length, MEM_COMMIT, PAGE_READWRITE, kind]) if length > 0 => {
                file |= kind == MEM_MAPPED && vmem::shows_file(ctx, at);
                let next = base + length;
                regions.push((at, next.min(end), kind == MEM_MAPPED));
                at = next;
            }
            _ => return Err(ERROR_INVALID_PARAMETER),
        }
    }
    if file { Err(ERROR_USER_MAPPED_FILE) } else { Ok(regions) }
}

fn pages(address: u64, size: u64) -> impl Iterator<Item = u64> {
    (address..address + size).step_by(PAGE as usize)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let done = |value: u64| Some(ApiOutcome::wide(value, count));
    let (address, size) = (arg(0), arg(1));
    match name {
        // (address, size)
        "DiscardVirtualMemory" => {
            let regions = taken(ctx, memory, address, size);
            if regions != Err(ERROR_INVALID_PARAMETER) {
                let _ = memory.zero_pages_at(address, size as usize);
            }
            match regions {
                Ok(regions) => {
                    for (from, to, view) in regions {
                        reset::discarded(ctx, from, to, view);
                    }
                    ctx.shared.borrow_mut().last_error = ERROR_NOT_LOCKED;
                    done(ERROR_SUCCESS)
                }
                Err(error) => done(error),
            }
        }
        // (address, size, priority)
        "OfferVirtualMemory" => {
            if !PRIORITIES.contains(&arg(2)) {
                return done(ERROR_INVALID_PARAMETER);
            }
            if let Err(error) = taken(ctx, memory, address, size) {
                return done(error);
            }
            if address + size <= u64::from(u32::MAX) {
                let _ = vmem::virtual_protect(ctx, memory, address as u32, size as u32, PAGE_NOACCESS);
            }
            ctx.shared.borrow_mut().ext.get_mut::<Offered>().0.extend(pages(address, size).map(|page| (page, true)));
            reset::offered(ctx, address, address + size);
            done(ERROR_SUCCESS)
        }
        // (address, size)
        "ReclaimVirtualMemory" => {
            if address == 0 || size == 0 || address % PAGE != 0 || size % PAGE != 0 || address.checked_add(size).is_none() {
                return done(ERROR_INVALID_PARAMETER);
            }
            if offered_in(&ctx.shared.borrow(), address, address + size).len() as u64 != size / PAGE {
                return done(ERROR_INVALID_PARAMETER);
            }
            let whole = forget(ctx, address, address + size).iter().all(|&(_, whole)| whole);
            if address + size <= u64::from(u32::MAX) {
                let _ = vmem::virtual_protect(ctx, memory, address as u32, size as u32, PAGE_READWRITE as u32);
            }
            // (An undo took a page back: said as if the system had taken
            // it, the pages the program's again all the same.)
            done(if whole { ERROR_SUCCESS } else { ERROR_BUSY })
        }
        _ => None,
    }
}
