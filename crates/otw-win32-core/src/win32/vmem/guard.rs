//! Guard pages (PAGE_GUARD), and a thread's stack growing through them,
//! as Windows does (#2073, measured by
//! `scripts/windows-oracle/stack2073.c`, Windows Server 2025 and 2022,
//! x86 and x64).
//!
//! A page committed or protected with PAGE_GUARD is kept from the
//! program (`GuestMemory::set_page_access`, no access). The program's
//! first read or write there faults, and the runners ask
//! `SystemCalls::guard_page`, which ends here ([`fault`]): the page loses
//! its guard bit and then, deciding by the current thread's TEB alone
//! ([`taken`]):
//!
//! - a page in [DeallocationStack, StackBase) is the stack growing: the
//!   page becomes StackLimit (above the old one too), the pages under it
//!   (three in a 64-bit process, two in a 32-bit one, or the
//!   SetThreadStackGuarantee size and one more) are committed as guard
//!   pages, and the access is made again; the program sees nothing. The
//!   stack pointer plays no part: a stack the program reserved, committed
//!   and wrote into the TEB (the MSYS2 runtime's) grows the same, with
//!   DeallocationStack still the old stack's when that one lies below.
//! - where those guard pages would reach the stack's bottom page: the
//!   guard pages left lose their guard bit, StackLimit is the page above
//!   the bottom one and the program gets STATUS_STACK_OVERFLOW (read or
//!   write, and the address, as an access violation's parameters); a
//!   read below then is an access violation.
//! - anywhere else: STATUS_GUARD_PAGE_VIOLATION, once (the page is
//!   ordinary from then on).
//!
//! OTW maps a thread's own stack whole, with StackLimit at its bottom
//! (as fully grown), so it never faults; what grows here is a stack the
//! program made, or one it put guard pages in.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{find, range_at, set_range, PAGE};
use crate::kernel::memory::{GuestMemoryAt, PageAccess};
use crate::win32::{ApiContext, GuestMemory};

pub const PAGE_GUARD: u32 = 0x100;
pub const STATUS_GUARD_PAGE_VIOLATION: u32 = 0x8000_0001;
pub const STATUS_STACK_OVERFLOW: u32 = 0xC000_00FD;

const PAGE64: u64 = PAGE as u64;

/// A TEB's stack fields: NT_TIB's StackBase and StackLimit,
/// DeallocationStack and GuaranteedStackBytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StackFields {
    pub base: u64,
    pub limit: u64,
    pub deallocation: u64,
    pub guarantee: u32,
}

/// Where a TEB keeps them, for a 64-bit and a 32-bit thread:
/// StackBase, StackLimit, DeallocationStack, GuaranteedStackBytes.
pub const TEB64_FIELDS: [u32; 4] = [0x08, 0x10, 0x1478, 0x1748];
pub const TEB32_FIELDS: [u32; 4] = [0x04, 0x08, 0xE0C, 0xF78];

/// What touching a guard page comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The stack grew: StackLimit is `limit` (the page touched), and
    /// [guard.0, guard.1) are guard pages.
    Grown { limit: u64, guard: (u64, u64) },
    /// The stack is at its end: [unguard.0, unguard.1) lose their guard
    /// bit, StackLimit is `limit`; STATUS_STACK_OVERFLOW.
    Overflow { limit: u64, unguard: (u64, u64) },
    /// Not the thread's stack: STATUS_GUARD_PAGE_VIOLATION.
    Violation,
}

/// How many guard pages a stack keeps under StackLimit: three in a 64-bit
/// process and two in a 32-bit one, or the thread's
/// SetThreadStackGuarantee size and a page more when that is more (0x5000
/// makes six, both).
pub fn guard_pages(x64: bool, guarantee: u32) -> u64 {
    let default = if x64 { 3 } else { 2 };
    u64::max(default, u64::from(guarantee).div_ceil(PAGE64) + 1)
}

/// What the program's touch of the guard page `page` comes to, for the
/// thread whose TEB says `teb`.
pub fn taken(page: u64, teb: StackFields, x64: bool) -> Taken {
    if page < teb.deallocation || page >= teb.base {
        return Taken::Violation;
    }
    let bottom = teb.deallocation + PAGE64;
    match page.checked_sub(guard_pages(x64, teb.guarantee) * PAGE64) {
        Some(low) if low >= bottom => Taken::Grown { limit: page, guard: (low, page) },
        _ => Taken::Overflow { limit: bottom, unguard: (bottom, page) },
    }
}

/// The running thread's stack fields.
pub fn stack_fields(memory: &mut dyn GuestMemory) -> Option<StackFields> {
    let teb = memory.current_tib();
    if teb == 0 {
        return None;
    }
    if memory.ptr_size() == 8 {
        let [base, limit, deallocation, guarantee] = TEB64_FIELDS;
        Some(StackFields {
            base: memory.read_u64(teb + base)?,
            limit: memory.read_u64(teb + limit)?,
            deallocation: memory.read_u64(teb + deallocation)?,
            guarantee: memory.read_u32(teb + guarantee)?,
        })
    } else {
        let [base, limit, deallocation, guarantee] = TEB32_FIELDS;
        Some(StackFields {
            base: u64::from(memory.read_u32(teb + base)?),
            limit: u64::from(memory.read_u32(teb + limit)?),
            deallocation: u64::from(memory.read_u32(teb + deallocation)?),
            guarantee: memory.read_u32(teb + guarantee)?,
        })
    }
}

fn set_limit(memory: &mut dyn GuestMemory, limit: u64) {
    let teb = memory.current_tib();
    if memory.ptr_size() == 8 {
        let _ = memory.write_bytes(teb + TEB64_FIELDS[1], &limit.to_le_bytes());
    } else {
        let _ = memory.write_u32(teb + TEB32_FIELDS[1], limit as u32);
    }
}

/// The program's read or write of `va` faulted on a page it may not
/// touch. If that is a guard page it is taken (see the module): Some(0)
/// when the stack grew and the access is to be made again, else the
/// exception to raise for it (STATUS_GUARD_PAGE_VIOLATION,
/// STATUS_STACK_OVERFLOW). None: not a guard page (an access violation).
pub fn fault(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> Option<u32> {
    let page = va & !(PAGE64 - 1);
    // Asked from a page fault, which may come in a callback made while
    // the subsystem has its state out: then it is not one of these.
    if !ctx.shared.try_borrow().ok()?.vmem.guards.contains(&page) {
        return None;
    }
    unguard(ctx, memory, page, page + PAGE64);
    let x64 = memory.ptr_size() == 8;
    let outcome = match stack_fields(memory) {
        Some(teb) => taken(page, teb, x64),
        None => Taken::Violation,
    };
    if std::env::var_os("OTW_TRACE_VMEM").is_some() {
        eprintln!("[vmem] guard page {page:#x} taken: {outcome:x?}");
    }
    match outcome {
        Taken::Grown { limit, guard: (from, to) } => {
            super::stack::preserve_layout(ctx, memory, page);
            set_guard(ctx, memory, from, to);
            set_limit(memory, limit);
            Some(0)
        }
        Taken::Overflow { limit, unguard: (from, to) } => {
            super::stack::preserve_layout(ctx, memory, page);
            unguard(ctx, memory, from, to);
            set_limit(memory, limit);
            Some(STATUS_STACK_OVERFLOW)
        }
        Taken::Violation => Some(STATUS_GUARD_PAGE_VIOLATION),
    }
}

/// Make [from, to) committed PAGE_READWRITE | PAGE_GUARD pages, as a
/// stack's guard pages are: committed first where only reserved.
fn set_guard(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u64, to: u64) {
    if from >= to {
        return;
    }
    if let Ok(low) = u32::try_from(from) {
        let end_low = to.min(1 << 32) as u32;
        if super::stack::bounds(ctx, memory, low).is_some() {
            set_range(&mut ctx.shared.borrow_mut().vmem.stack_ranges, low, end_low, Some(0x04 | PAGE_GUARD));
        } else {
            let mut shared = ctx.shared.borrow_mut();
            for page in (u64::from(low)..to.min(1 << 32)).step_by(PAGE as usize) {
                let page = page as u32;
                if let Some((base, _)) = find(&shared.vmem, page) {
                    let region = shared.vmem.regions.get_mut(&base).expect("found region");
                    region.pages[((page - base) / PAGE) as usize] = 0x04 | PAGE_GUARD;
                }
            }
        }
    } else if super::owns_high(ctx, from) {
        let _ = super::commit_high(ctx, memory, from, to - from);
    }
    mark(ctx, memory, from, to, 0x04 | PAGE_GUARD);
}

/// [from, to) are no guard pages any more.
fn unguard(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u64, to: u64) {
    let pages: Vec<u64> = ctx.shared.borrow().vmem.guards.range(from..to).copied().collect();
    for page in pages {
        if let Ok(low) = u32::try_from(page) {
            let mut shared = ctx.shared.borrow_mut();
            if let Some((base, _)) = find(&shared.vmem, low) {
                let region = shared.vmem.regions.get_mut(&base).expect("found region");
                let slot = &mut region.pages[((low - base) / PAGE) as usize];
                *slot &= !PAGE_GUARD;
            } else if let Some(protect) = range_at(&shared.vmem.stack_ranges, low).filter(|p| p & PAGE_GUARD != 0) {
                set_range(&mut shared.vmem.stack_ranges, low, low + PAGE, Some(protect & !PAGE_GUARD));
            } else if let Some(protect) = range_at(&shared.vmem.ranges, low).filter(|p| p & PAGE_GUARD != 0) {
                set_range(&mut shared.vmem.ranges, low, low + PAGE, Some(protect & !PAGE_GUARD));
            }
        }
        ctx.shared.borrow_mut().vmem.guards.remove(&page);
        memory.set_page_access(page, PAGE64, PageAccess::ReadWrite);
    }
}

/// [start, end) were given `protect` (VirtualAlloc's MEM_COMMIT,
/// VirtualProtect): with PAGE_GUARD they are guard pages, kept from the
/// program; without, those that were are not any more.
pub fn mark(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u64, end: u64, protect: u32) {
    let (start, end) = (start & !(PAGE64 - 1), end.saturating_add(PAGE64 - 1) & !(PAGE64 - 1));
    if start >= end {
        return;
    }
    if protect & PAGE_GUARD != 0 {
        let mut shared = ctx.shared.borrow_mut();
        // (A reservation of gigabytes is not asked for whole: guard
        // pages are a few.)
        for page in (start..end).step_by(PAGE as usize).take(0x1_0000) {
            shared.vmem.guards.insert(page);
        }
        drop(shared);
        memory.set_page_access(start, end - start, PageAccess::NoAccess);
    } else {
        forget(ctx, memory, start, end);
    }
}

/// [start, end) are decommitted, released or given a protection without
/// PAGE_GUARD: no guard pages there.
pub fn forget(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u64, end: u64) {
    let pages: Vec<u64> = match ctx.shared.try_borrow() {
        Ok(shared) => shared.vmem.guards.range(start..end).copied().collect(),
        Err(_) => return,
    };
    for page in pages {
        ctx.shared.borrow_mut().vmem.guards.remove(&page);
        memory.set_page_access(page, PAGE64, PageAccess::ReadWrite);
    }
}

/// SetThreadStackGuarantee(&size): the previous size written back; a
/// larger one is kept in the TEB (a smaller one changes nothing) and the
/// guard pages under StackLimit grow to it. TRUE.
pub fn set_stack_guarantee(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u64) -> u64 {
    let teb = memory.current_tib();
    let x64 = memory.ptr_size() == 8;
    let field = teb + if x64 { TEB64_FIELDS[3] } else { TEB32_FIELDS[3] };
    let current = memory.read_u32(field).unwrap_or(0);
    let asked = memory.read_u32_at(size).unwrap_or(0);
    let _ = memory.write_u32_at(size, current);
    if asked > current {
        let _ = memory.write_u32(field, asked);
        if let Some(teb) = stack_fields(memory) {
            let low = teb.limit.saturating_sub(guard_pages(x64, asked) * PAGE64).max(teb.deallocation + PAGE64);
            set_guard(ctx, memory, low, teb.limit);
        }
    }
    1
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
