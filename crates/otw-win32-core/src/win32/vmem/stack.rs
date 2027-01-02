//! A thread's stack `[DeallocationStack, StackBase)` in `VirtualAlloc`,
//! `VirtualProtect`, `VirtualQuery` and `VirtualFree` (#2935, measured by
//! `scripts/windows-oracle/stack2935.c`, Windows Server 2025 and 2022,
//! x86 and x64).
//!
//! OTW maps a thread's own stack whole in the runner, outside
//! `vmem::State::regions` (so 32-bit SEH still recognises stack frames as
//! stack, and the runner can unmap ended threads' stacks). Windows treats
//! a stack as an ordinary `MEM_PRIVATE` reservation with
//! `AllocationBase = DeallocationStack` and `AllocationProtect =
//! PAGE_READWRITE (0x04)`. OpenJDK's HotSpot JVM commits guard pages at
//! the bottom of each thread's stack (`VirtualAlloc` `MEM_COMMIT`, then
//! `VirtualProtect` `PAGE_READWRITE | PAGE_GUARD`) when a thread starts,
//! and decommits them with `VirtualFree(..., MEM_DECOMMIT)` as the thread
//! ends.
//!
//! `State::stack_ranges` records page ranges on stacks whose commitment or
//! protection the program changed (`0` for `MEM_RESERVE`, otherwise the
//! committed protection); untouched pages answer from the TEB's bounds as
//! before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{find, guard, range_at, set_range, views::Refused, State, MEM_COMMIT, MEM_DECOMMIT, MEM_PRIVATE, MEM_RELEASE, MEM_RESERVE, PAGE, PAGE_GUARD, STACK_RESERVED};
use crate::win32::{ApiContext, GuestMemory};

/// A thread stack's bounds below 4 GiB, from its TEB (`base` rounded up
/// to a page boundary).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bounds {
    pub dealloc: u32,
    pub limit: u32,
    pub base: u32,
}

fn teb_bounds(memory: &mut dyn GuestMemory, teb: u32) -> Option<Bounds> {
    if teb == 0 {
        return None;
    }
    let (base, limit, dealloc) = if memory.ptr_size() == 8 {
        // Read in 32-bit halves so a 64-bit TEB pointing at a stack above
        // 4 GiB (`high != 0`) is left to `vmem::high`, while 32-bit-wide
        // test mocks still read cleanly.
        let base_lo = memory.read_u32(teb + 8)?;
        let base_hi = memory.read_u32(teb + 12).unwrap_or(0);
        let limit_lo = memory.read_u32(teb + 16)?;
        let limit_hi = memory.read_u32(teb + 20).unwrap_or(0);
        if base_hi != 0 || limit_hi != 0 {
            return None;
        }
        let dealloc_lo = memory.read_u32(teb + guard::TEB64_FIELDS[2]).unwrap_or(0);
        let dealloc_hi = memory.read_u32(teb + guard::TEB64_FIELDS[2] + 4).unwrap_or(0);
        let dealloc = if dealloc_hi == 0 && dealloc_lo != 0 && dealloc_lo <= limit_lo { dealloc_lo } else { limit_lo };
        (base_lo, limit_lo, dealloc)
    } else {
        let base = memory.read_u32(teb + 4)?;
        let limit = memory.read_u32(teb + 8)?;
        let raw_dealloc = memory.read_u32(teb + guard::TEB32_FIELDS[2]).unwrap_or(0);
        let dealloc = if raw_dealloc != 0 && raw_dealloc <= limit { raw_dealloc } else { limit };
        (base, limit, dealloc)
    };
    let base = base.checked_next_multiple_of(PAGE).unwrap_or(base & !(PAGE - 1));
    (dealloc < base && limit <= base).then_some(Bounds { dealloc, limit, base })
}

/// The kernel-mapped thread stack `[dealloc, base)` holding `address`
/// (`None` if `address` is in a `vmem` reservation of its own).
pub(super) fn bounds(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32) -> Option<Bounds> {
    let tebs = {
        let shared = ctx.shared.borrow();
        if find(&shared.vmem, address).is_some() {
            return None;
        }
        let mut list: Vec<u32> = shared.sync.tebs.values().copied().collect();
        list.push(memory.current_tib());
        list
    };
    tebs.into_iter().find_map(|teb| {
        let b = teb_bounds(memory, teb)?;
        (address >= b.dealloc && address < b.base).then_some(b)
    })
}

/// Default protection of `page` in `b` (`0` = `MEM_RESERVE`) when no
/// explicit commit, protect or decommit touched it.
pub(super) fn region_default(dealloc: u32, limit: u32, base: u32, page: u32) -> u32 {
    if dealloc < limit {
        return if page < limit { 0 } else { 0x04 };
    }
    let guard_at = dealloc.saturating_add(STACK_RESERVED);
    if guard_at.saturating_add(2 * PAGE) > base {
        0x04
    } else if page < guard_at {
        0
    } else if page == guard_at {
        0x04 | PAGE_GUARD
    } else {
        0x04
    }
}

fn page_protect(vmem: &State, b: Bounds, page: u32) -> u32 {
    let guarded = vmem.guards.contains(&u64::from(page));
    match range_at(&vmem.stack_ranges, page) {
        Some(0) => 0,
        Some(prot) => if guarded { prot | PAGE_GUARD } else { prot & !PAGE_GUARD },
        None if guarded => 0x04 | PAGE_GUARD,
        None => region_default(b.dealloc, b.limit, b.base, page),
    }
}

/// `MEMORY_BASIC_INFORMATION` values for `page` in a thread's stack.
pub(super) fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32) -> Option<[u32; 7]> {
    let page = page & !(PAGE - 1);
    let b = bounds(ctx, memory, page)?;
    let shared = ctx.shared.borrow();
    let prot = page_protect(&shared.vmem, b, page);

    let mut stops = vec![b.base];
    for candidate in [
        b.limit,
        b.dealloc.saturating_add(STACK_RESERVED),
        b.dealloc.saturating_add(STACK_RESERVED.saturating_add(PAGE)),
    ] {
        if candidate > page && candidate < b.base {
            stops.push(candidate);
        }
    }
    for (&s, &(e, _)) in shared.vmem.stack_ranges.range(..b.base) {
        if s > page && s < b.base {
            stops.push(s);
        }
        if e > page && e < b.base {
            stops.push(e);
        }
    }
    if shared.vmem.guards.contains(&u64::from(page)) {
        if let Some(off) = (u64::from(page) + u64::from(PAGE)..u64::from(b.base))
            .step_by(PAGE as usize)
            .find(|p| !shared.vmem.guards.contains(p))
        {
            stops.push(off as u32);
        }
    } else if let Some(&next_guard) = shared.vmem.guards.range((u64::from(page) + 1)..u64::from(b.base)).next() {
        stops.push(next_guard as u32);
    }
    stops.sort_unstable();
    stops.dedup();

    let mut end = b.base;
    for stop in stops {
        if stop < b.base && page_protect(&shared.vmem, b, stop) == prot {
            continue;
        }
        end = stop;
        break;
    }
    Some([
        page,
        b.dealloc,
        0x04,
        end - page,
        if prot == 0 { MEM_RESERVE } else { MEM_COMMIT },
        prot,
        MEM_PRIVATE,
    ])
}

/// `VirtualAlloc` (`MEM_COMMIT`) inside a thread's stack.
pub(super) fn commit(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    address: u32,
    size: u32,
    kind: u32,
    protect: u32,
) -> Option<Result<u32, u32>> {
    let b = bounds(ctx, memory, address)?;
    if kind & MEM_COMMIT == 0 || kind & MEM_RESERVE != 0 {
        return Some(Err(487));
    }
    let start = address & !(PAGE - 1);
    let end = (u64::from(address) + u64::from(size)).next_multiple_of(u64::from(PAGE));
    if end > u64::from(b.base) {
        return Some(Err(487));
    }
    let end32 = end as u32;
    set_range(&mut ctx.shared.borrow_mut().vmem.stack_ranges, start, end32, Some(protect.max(1)));
    let _ = memory.commit_at(u64::from(start), end - u64::from(start));
    memory.protection_changed(u64::from(start), end - u64::from(start));
    guard::mark(ctx, memory, u64::from(start), end, protect);
    Some(Ok(start))
}

/// `VirtualProtect` inside a thread's stack: refuses `MEM_RESERVE` pages
/// with `ERROR_INVALID_ADDRESS` (487), as Windows does.
pub(super) fn protect(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    address: u32,
    size: u32,
    new_protect: u32,
) -> Option<Result<u32, Refused>> {
    let b = bounds(ctx, memory, address)?;
    if size == 0 {
        return Some(Err(Refused { error: 87, status: None }));
    }
    let start = address & !(PAGE - 1);
    let end = (u64::from(address) + u64::from(size)).next_multiple_of(u64::from(PAGE));
    if end > u64::from(b.base) {
        return Some(Err(Refused { error: 487, status: None }));
    }
    let end32 = end as u32;
    let mut old = 0x04;
    let mut cursor = start;
    while cursor < end32 {
        let [_, _, _, len, state, prot, _] = query(ctx, memory, cursor)?;
        if state != MEM_COMMIT {
            return Some(Err(Refused { error: 487, status: None }));
        }
        if cursor == start {
            old = prot;
        }
        cursor = cursor.saturating_add(len);
    }
    set_range(&mut ctx.shared.borrow_mut().vmem.stack_ranges, start, end32, Some(new_protect.max(1)));
    memory.protection_changed(u64::from(start), end - u64::from(start));
    guard::mark(ctx, memory, u64::from(start), end, new_protect);
    Some(Ok(old))
}

/// `VirtualFree` (`MEM_DECOMMIT` or `MEM_RELEASE`) inside a thread's stack.
pub(super) fn free(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    address: u32,
    size: u32,
    kind: u32,
) -> Option<Result<(), u32>> {
    let b = bounds(ctx, memory, address)?;
    if kind != MEM_DECOMMIT && kind != MEM_RELEASE {
        return Some(Err(87));
    }
    if kind == MEM_RELEASE {
        if size != 0 {
            return Some(Err(87));
        }
        if address != b.dealloc {
            return Some(Err(487));
        }
        forget(ctx, memory, b.dealloc, b.base);
        memory.unmap(b.dealloc, b.base - b.dealloc);
        return Some(Ok(()));
    }
    let (start, end) = if size == 0 {
        if address != b.dealloc {
            return Some(Err(487));
        }
        (b.dealloc, b.base)
    } else {
        let end = (u64::from(address) + u64::from(size)).next_multiple_of(u64::from(PAGE));
        if end > u64::from(b.base) {
            return Some(Err(87));
        }
        (address & !(PAGE - 1), end as u32)
    };
    let mut committed_runs = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let [_, _, _, len, state, _, _] = query(ctx, memory, cursor)?;
        let to = cursor.saturating_add(len).min(end);
        if state == MEM_COMMIT {
            match committed_runs.last_mut() {
                Some((_, prev_end)) if *prev_end == cursor => *prev_end = to,
                _ => committed_runs.push((cursor, to)),
            }
        }
        cursor = to;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        set_range(&mut shared.vmem.stack_ranges, start, end, Some(0));
        set_range(&mut shared.vmem.ranges, start, end, None);
    }
    guard::forget(ctx, memory, u64::from(start), u64::from(end));
    crate::win32::reset::forget(ctx, u64::from(start), u64::from(end));
    memory.protection_changed(u64::from(start), u64::from(end - start));
    for (from, to) in committed_runs {
        let _ = memory.decommit_pages_at(u64::from(from), (to - from) as usize);
    }
    Some(Ok(()))
}

/// Clear per-page stack state on `[start, end)` when the address range is
/// reused for a new allocation or thread stack.
pub fn forget(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u32, end: u32) {
    if start >= end {
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        set_range(&mut shared.vmem.stack_ranges, start, end, None);
        set_range(&mut shared.vmem.ranges, start, end, None);
    }
    guard::forget(ctx, memory, u64::from(start), u64::from(end));
    crate::win32::reset::forget(ctx, u64::from(start), u64::from(end));
}

/// Materialise a stack's untouched default regions into `stack_ranges`
/// before `guard::fault` overwrites `TEB.StackLimit`, so moving
/// `StackLimit` never retroactively marks reserved pages above it as
/// committed (#2935).
pub(super) fn preserve_layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) {
    let Ok(low) = u32::try_from(va) else { return };
    let Some(b) = bounds(ctx, memory, low) else { return };
    let mut runs = Vec::new();
    let mut cursor = b.dealloc;
    while cursor < b.base {
        let Some([_, _, _, len, _, prot, _]) = query(ctx, memory, cursor) else { break };
        let to = cursor.saturating_add(len).min(b.base);
        runs.push((cursor, to, prot));
        cursor = to;
    }
    let mut shared = ctx.shared.borrow_mut();
    for (from, to, prot) in runs {
        set_range(&mut shared.vmem.stack_ranges, from, to, Some(prot));
    }
}

/// Register a newly created thread's TEB and clear any stale stack state
/// on its stack range.
pub fn fresh_teb(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, teb: u32) {
    ctx.shared.borrow_mut().sync.tebs.insert(thread, teb);
    if let Some(b) = teb_bounds(memory, teb) {
        forget(ctx, memory, b.dealloc, b.base);
    }
}
