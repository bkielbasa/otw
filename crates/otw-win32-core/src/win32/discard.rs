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
//! list of offered pages tells it is offered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use crate::win32::{vmem, ApiContext, ApiOutcome, GuestMemory};

const ERROR_SUCCESS: u64 = 0;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_NOT_LOCKED: u32 = 158;
const PAGE: u64 = 0x1000;
const MEM_COMMIT: u64 = 0x1000;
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

/// The pages of this process offered and not reclaimed.
#[derive(Debug, Default)]
pub struct Offered(BTreeSet<u64>);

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

/// Its base, size, state and protection.
fn region(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Option<(u64, u64, u64, u64)> {
    let values = values(ctx, memory, address)?;
    Some((values[0], values[3], values[4], values[5]))
}

/// Whether a page of `[start, end)` is offered.
pub(crate) fn any_offered(ctx: &ApiContext, start: u64, end: u64) -> bool {
    ctx.shared.borrow().ext.find::<Offered>().is_some_and(|offered| offered.0.range(start..end).next().is_some())
}

/// Whether `[address, address + size)` is pages Windows takes: aligned, a
/// whole number of them, each committed and exactly PAGE_READWRITE.
pub fn takes(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> bool {
    if address == 0 || size == 0 || address % PAGE != 0 || size % PAGE != 0 {
        return false;
    }
    let Some(end) = address.checked_add(size) else {
        return false;
    };
    let mut at = address;
    while at < end {
        match region(ctx, memory, at) {
            Some((base, length, MEM_COMMIT, PAGE_READWRITE)) if length > 0 => at = base + length,
            _ => return false,
        }
    }
    true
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
            if !takes(ctx, memory, address, size) {
                return done(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.zero_pages_at(address, size as usize);
            // (Their contents are gone: not pages a reset left whole.)
            crate::win32::reset::forget(ctx, address, address + size);
            ctx.shared.borrow_mut().last_error = ERROR_NOT_LOCKED;
            done(ERROR_SUCCESS)
        }
        // (address, size, priority)
        "OfferVirtualMemory" => {
            let offered = ctx.shared.borrow_mut().ext.get_mut::<Offered>().0.range(address..address.saturating_add(size)).next().is_some();
            if !PRIORITIES.contains(&arg(2)) || offered || !takes(ctx, memory, address, size) {
                return done(ERROR_INVALID_PARAMETER);
            }
            if address + size <= u64::from(u32::MAX) {
                let _ = vmem::virtual_protect(ctx, memory, address as u32, size as u32, PAGE_NOACCESS);
            }
            ctx.shared.borrow_mut().ext.get_mut::<Offered>().0.extend(pages(address, size));
            // (Offered pages are reset no longer: `reset2340.c`.)
            crate::win32::reset::forget(ctx, address, address + size);
            done(ERROR_SUCCESS)
        }
        // (address, size)
        "ReclaimVirtualMemory" => {
            if address == 0 || size == 0 || address % PAGE != 0 || size % PAGE != 0 || address.checked_add(size).is_none() {
                return done(ERROR_INVALID_PARAMETER);
            }
            let all = {
                let shared = ctx.shared.borrow();
                let offered = &shared.ext.get::<Offered>().0;
                pages(address, size).all(|page| offered.contains(&page))
            };
            if !all {
                return done(ERROR_INVALID_PARAMETER);
            }
            {
                let mut shared = ctx.shared.borrow_mut();
                let offered = &mut shared.ext.get_mut::<Offered>().0;
                for page in pages(address, size) {
                    offered.remove(&page);
                }
            }
            if address + size <= u64::from(u32::MAX) {
                let _ = vmem::virtual_protect(ctx, memory, address as u32, size as u32, PAGE_READWRITE as u32);
            }
            done(ERROR_SUCCESS)
        }
        _ => None,
    }
}
