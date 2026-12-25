//! KERNEL32's VirtualLock and VirtualUnlock, and K32QueryWorkingSetEx
//! (#2197: VS Code's Code.exe imports them; Chromium asks the working set
//! of its pages for its memory metrics).
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, sections
//! `vlock` and `qws`, Server 2025 and 2022, x86 and x64 alike but for the
//! entry's size; `testdata/vsc2197-windows.txt`):
//!
//! - VirtualLock locks the pages the range touches (an address inside a
//!   page and one byte lock that page); locking a locked page again
//!   succeeds. Size 0: ERROR_INVALID_PARAMETER. A page that is not
//!   committed, or committed PAGE_NOACCESS (NULL too): ERROR_NOACCESS,
//!   nothing locked; a guard page: STATUS_GUARD_PAGE_VIOLATION
//!   (0x80000001) as the last error. Read-only pages lock. More pages
//!   than the working set allows (64 MiB with the default limits):
//!   ERROR_WORKING_SET_QUOTA. Microsoft documents the bound as the
//!   minimum working set's pages less a small overhead; OTW takes the
//!   minimum's pages whole.
//! - VirtualUnlock unlocks the range's pages only if each is locked: one
//!   that is not makes it ERROR_NOT_LOCKED and the others stay locked.
//!   Size 0: ERROR_INVALID_PARAMETER. A locked page decommitted is
//!   locked no more.
//! - QueryWorkingSetEx(process, entries, size): each entry's
//!   VirtualAttributes for its page (the address need not be aligned and
//!   is left as it is): a page in the working set is Valid (bit 0) with
//!   its PAGE_* protection in bits 4-14 and memory priority 2 in bits
//!   24-26 (0x2000000); locked pages have bit 22; an image's pages are
//!   Shared (bit 15) with ShareCount 1 (bits 1-3) and SharedOriginal (bit
//!   30). A page not in it (reserved, free, never touched): 0. A size
//!   under one entry (0 too): ERROR_BAD_LENGTH; the entries that fit are
//!   answered. NULL: ERROR_INVALID_HANDLE.
//!
//! OTW does not know which committed pages a program touched: every
//! committed page it may read is in its working set (Windows leaves a
//! page out until it is first read or written).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, own_process};
use crate::win32::{vmem, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOT_LOCKED: u32 = 158;
const ERROR_NOACCESS: u32 = 998;
const ERROR_WORKING_SET_QUOTA: u32 = 1453;
/// STATUS_GUARD_PAGE_VIOLATION, which VirtualLock leaves as the last
/// error for a guard page.
const GUARD_PAGE_VIOLATION: u32 = 0x8000_0001;

const PAGE: u64 = 0x1000;
const MEM_COMMIT: u32 = 0x1000;
const MEM_IMAGE: u32 = 0x100_0000;
const PAGE_NOACCESS: u32 = 0x01;
const PAGE_GUARD: u32 = 0x100;

/// QueryWorkingSetEx's VirtualAttributes bits.
const VALID: u64 = 1;
const SHARE_COUNT_ONE: u64 = 1 << 1;
const SHARED: u64 = 1 << 15;
const LOCKED: u64 = 1 << 22;
const PRIORITY_TWO: u64 = 2 << 24;
const SHARED_ORIGINAL: u64 = 1 << 30;

/// The pages VirtualLock locked (a process's, `SharedState::ext`).
#[derive(Default)]
pub struct Locked(pub std::collections::BTreeSet<u64>);

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "VirtualLock" | "VirtualUnlock" => 2,
        "K32QueryWorkingSetEx" | "QueryWorkingSetEx" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "VirtualLock" => match lock(ctx, memory, arg(0), arg(1)) {
            Ok(()) => 1,
            Err(error) => fail(ctx, error),
        },
        "VirtualUnlock" => match unlock(ctx, memory, arg(0), arg(1)) {
            Ok(()) => 1,
            Err(error) => fail(ctx, error),
        },
        _ => match query_working_set_ex(ctx, memory, arg(0), arg(1), arg(2)) {
            Ok(()) => 1,
            Err(error) => fail(ctx, error),
        },
    })
}

/// A page's state and protection, as VirtualQuery tells them.
fn page_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u64) -> (u32, u32, u32) {
    if page > u64::from(u32::MAX) {
        return vmem::query_high(ctx, page)
            .or_else(|| vmem::image_query_high(ctx, memory, page))
            .map_or((0, 0, 0), |v| (v[4] as u32, v[5] as u32, v[6] as u32));
    }
    let v = vmem::query(ctx, memory, page as u32);
    (v[4], v[5], v[6])
}

/// The pages `[address, address + size)` touches.
fn pages(address: u64, size: u64) -> impl Iterator<Item = u64> {
    let first = address & !(PAGE - 1);
    let end = address.saturating_add(size).saturating_add(PAGE - 1) & !(PAGE - 1);
    (first..end).step_by(PAGE as usize)
}

/// Forget the locks of pages no longer committed.
fn forget_decommitted(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let locked: Vec<u64> = ctx.shared.borrow().ext.get::<Locked>().0.iter().copied().collect();
    for page in locked {
        if page_state(ctx, memory, page).0 != MEM_COMMIT {
            ctx.shared.borrow_mut().ext.get_mut::<Locked>().0.remove(&page);
        }
    }
}

fn lock(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> Result<(), u32> {
    if size == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    forget_decommitted(ctx, memory);
    let wanted: Vec<u64> = pages(address, size).collect();
    for &page in &wanted {
        let (state, protect, _) = page_state(ctx, memory, page);
        if state != MEM_COMMIT || protect & 0xFF == PAGE_NOACCESS || protect == 0 {
            return Err(ERROR_NOACCESS);
        }
        if protect & PAGE_GUARD != 0 {
            return Err(GUARD_PAGE_VIOLATION);
        }
    }
    let limit = ctx.shared.borrow().nt6.working_set.unwrap_or_default().min / PAGE;
    let mut shared = ctx.shared.borrow_mut();
    let locked = &mut shared.ext.get_mut::<Locked>().0;
    let new = wanted.iter().filter(|p| !locked.contains(p)).count() as u64;
    if locked.len() as u64 + new > limit {
        return Err(ERROR_WORKING_SET_QUOTA);
    }
    locked.extend(wanted);
    Ok(())
}

fn unlock(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> Result<(), u32> {
    if size == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    forget_decommitted(ctx, memory);
    let wanted: Vec<u64> = pages(address, size).collect();
    let mut shared = ctx.shared.borrow_mut();
    let locked = &mut shared.ext.get_mut::<Locked>().0;
    if !wanted.iter().all(|p| locked.contains(p)) {
        return Err(ERROR_NOT_LOCKED);
    }
    for page in wanted {
        locked.remove(&page);
    }
    Ok(())
}

/// One page's VirtualAttributes (`state`, `protect`, `kind` as
/// VirtualQuery tells them; `locked` by VirtualLock).
pub fn attributes(state: u32, protect: u32, kind: u32, locked: bool) -> u64 {
    if state != MEM_COMMIT || protect == 0 || protect & 0xFF == PAGE_NOACCESS || protect & PAGE_GUARD != 0 {
        return 0;
    }
    let mut flags = VALID | u64::from(protect & 0x7FF) << 4 | PRIORITY_TWO;
    if kind == MEM_IMAGE {
        flags |= SHARE_COUNT_ONE | SHARED | SHARED_ORIGINAL;
    }
    if locked {
        flags |= LOCKED;
    }
    flags
}

fn query_working_set_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, process: u64, entries: u64, size: u64) -> Result<(), u32> {
    match own_process(ctx, process) {
        Some(true) if process != 0 => {}
        Some(false) => return Err(ERROR_ACCESS_DENIED),
        _ => return Err(ERROR_INVALID_HANDLE),
    }
    let width = u64::from(memory.ptr_size());
    let entry = 2 * width;
    let count = (size & u64::from(u32::MAX)) / entry;
    if count == 0 {
        return Err(ERROR_BAD_LENGTH);
    }
    forget_decommitted(ctx, memory);
    for index in 0..count {
        let at = entries + index * entry;
        let address = memory.read_ptr_at(at).ok_or(ERROR_NOACCESS)?;
        let page = address & !(PAGE - 1);
        let (state, protect, kind) = page_state(ctx, memory, page);
        let locked = ctx.shared.borrow().ext.get::<Locked>().0.contains(&page);
        let flags = attributes(state, protect, kind, locked);
        let flags = if width == 4 { flags & u64::from(u32::MAX) } else { flags };
        memory.write_ptr_at(at + width, flags).ok_or(ERROR_NOACCESS)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "memlock_tests.rs"]
mod tests;
