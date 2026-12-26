//! VirtualAlloc's MEM_RESET and MEM_RESET_UNDO (#2340): a program tells
//! the system it no longer needs what is in a range of committed pages,
//! and may take that back. Allocators purge with it where
//! DiscardVirtualMemory is missing or fails (mozjemalloc, PartitionAlloc);
//! OTW answered success and kept every page.
//!
//! What Windows does (windows-oracle `reset2340.c`, runs 51922154454 and
//! 51922485213, Server 2025 and 2022, x86 and x64 alike; replayed by
//! `reset_tests` from testdata/reset2340-windows.txt):
//!
//! - Both take MEM_RESET or MEM_RESET_UNDO alone (with MEM_COMMIT,
//!   MEM_RESERVE, MEM_TOP_DOWN, each other...: ERROR_INVALID_PARAMETER,
//!   87) and a size (0: 87). The protection is not used but checked: 0 is
//!   87, 0x12345 ERROR_NOT_SUPPORTED (50), any of the page protections is
//!   taken and changes nothing.
//! - The range is the whole pages inside it: the address rounded up, the
//!   end rounded down, and that address returned. No whole page
//!   (unaligned by less than a page, NULL): ERROR_INVALID_ADDRESS (487).
//!   It has to lie in one allocation: freed memory, past the allocation
//!   or across two is 487. An image or a view of a file is
//!   ERROR_USER_MAPPED_FILE (1224); a view of the paging file and the
//!   heap's pages are taken.
//! - MEM_RESET succeeds on pages of any protection (read-only, no access,
//!   guard: unchanged after) and on reserved or decommitted pages, which
//!   it leaves as they are. The pages keep their contents while the
//!   system has no need of the memory (read right after, after the
//!   working set was emptied: the same), and their commit charge.
//! - MEM_RESET_UNDO succeeds when every page of the range is reset, and
//!   the contents are then whole; else ERROR_BUSY (170). Either way the
//!   range is reset no longer (a second undo: 170; an undo of four pages
//!   of which two were reset: 170, and those two then 170 too). A page
//!   is reset no longer once it is written (not when read), decommitted
//!   or offered; a protection change or a commit of committed pages
//!   leaves it reset. And once the system took the pages (round p: as
//!   much memory taken as the machine has): the undo is 170, the block
//!   reads as zeros, a block not reset beside it kept its contents.
//!
//! OTW takes the pages at the reset, where it can give them back
//! (`GuestMemory::discard_at`: the host's memory on the test runner, the
//! frames on the kernel, through the unmap that waits for readers,
//! #2339): committed, private, read-write pages of a reservation, not
//! offered. They read as zeros from then on and an undo of them answers
//! 170, as Windows does once it took them. The other committed pages
//! (another protection, a view, the heap, a stack; or memory that cannot
//! be given back) keep their contents and are remembered as reset
//! ([`Reset`]) for the undo. Where OTW differs: a write does not end a
//! page's reset state (OTW does not see it), so an undo after one still
//! succeeds; a view of a file is taken like one of the paging file; and
//! DiscardVirtualMemory leaves no reset state (on Windows an undo right
//! after a discard succeeds, over pages of zeros).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::vmem::spans::Spans;
use crate::win32::{discard, vmem, ApiContext, ApiOutcome, GuestMemory};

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
const MEM_IMAGE: u64 = 0x100_0000;
const PAGE_READWRITE: u64 = 4;
/// Every bit of the page protections (the eight, PAGE_GUARD,
/// PAGE_NOCACHE, PAGE_WRITECOMBINE).
const PROTECTIONS: u32 = 0x7FF;

/// The pages of this process reset whose contents are still there.
#[derive(Debug, Default)]
pub struct Reset(Spans);

/// `[start, end)` is reset no longer (decommitted, released, discarded,
/// offered).
pub fn forget(ctx: &ApiContext, start: u64, end: u64) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.ext.find::<Reset>().is_some_and(|reset| !reset.0.is_empty()) {
        shared.ext.get_mut::<Reset>().0.remove(start, end);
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

/// The committed stretches of the whole pages `[start, end)` and whether
/// each may be given back, or the error Windows answers for the range.
fn committed(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u64, end: u64) -> Result<Vec<(u64, u64, bool)>, u32> {
    let mut stretches = Vec::new();
    let mut allocation = None;
    let mut at = start;
    while at < end {
        let Some([base, allocation_base, _, length, state, protect, kind]) = discard::values(ctx, memory, at) else {
            return Err(ERROR_INVALID_ADDRESS);
        };
        // One allocation, none of it free.
        if state == MEM_FREE || length == 0 || *allocation.get_or_insert(allocation_base) != allocation_base {
            return Err(ERROR_INVALID_ADDRESS);
        }
        if kind == MEM_IMAGE {
            return Err(ERROR_USER_MAPPED_FILE);
        }
        let to = (base + length).min(end);
        if state == MEM_COMMIT {
            let reservation = if at > u64::from(u32::MAX) { vmem::owns_high(ctx, at) } else { vmem::owns(ctx, at as u32) };
            let plain = protect == PAGE_READWRITE && kind == MEM_PRIVATE && reservation && !discard::any_offered(ctx, at, to);
            stretches.push((at, to, plain));
        }
        at = base + length;
    }
    Ok(stretches)
}

/// VirtualAlloc with MEM_RESET or MEM_RESET_UNDO: the first whole page
/// of the range, or the error.
pub fn virtual_alloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64, kind: u32, protect: u32) -> Result<u64, u32> {
    if size == 0 || protect == 0 || (kind != MEM_RESET && kind != MEM_RESET_UNDO) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if protect & !PROTECTIONS != 0 {
        return Err(ERROR_NOT_SUPPORTED);
    }
    let Some(end) = address.checked_add(size) else {
        return Err(ERROR_INVALID_PARAMETER);
    };
    // The whole pages inside the range.
    let (start, end) = (address.saturating_add(PAGE - 1) & !(PAGE - 1), end & !(PAGE - 1));
    if address == 0 || start >= end {
        return Err(ERROR_INVALID_ADDRESS);
    }
    let stretches = committed(ctx, memory, start, end)?;
    if kind == MEM_RESET_UNDO {
        // Whole only if every page is reset and still there; reset no
        // longer either way.
        let mut shared = ctx.shared.borrow_mut();
        let reset = &mut shared.ext.get_mut::<Reset>().0;
        let whole = reset.covers(start, end);
        reset.remove(start, end);
        return if whole { Ok(start) } else { Err(ERROR_BUSY) };
    }
    for (from, to, plain) in stretches {
        // Given back: zeros from now on, and not reset for an undo.
        let gone = plain && memory.discard_at(from, (to - from) as usize);
        let mut shared = ctx.shared.borrow_mut();
        let reset = &mut shared.ext.get_mut::<Reset>().0;
        if gone {
            reset.remove(from, to);
        } else {
            reset.add(from, to);
        }
    }
    Ok(start)
}
