//! Placeholders: address space reserved to be replaced, exactly, by an
//! allocation or a view, and given back as a placeholder again (#2801).
//!
//! V8 reserves its pointer tables, its cages and its sandbox (1 TiB) so
//! wherever VirtualAlloc2, MapViewOfFile3 and UnmapViewOfFile2 are there:
//! VirtualAlloc2(MEM_RESERVE | MEM_RESERVE_PLACEHOLDER), then
//! VirtualFree(MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) to split off the
//! part it wants, VirtualAlloc2(MEM_REPLACE_PLACEHOLDER) to use it, and
//! the way back with MEM_PRESERVE_PLACEHOLDER and MEM_COALESCE_PLACEHOLDERS.
//! A refused reservation is "Fatal process out of memory" there.
//!
//! As measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/hold2801.c`, `testdata/hold2801-windows.txt`):
//!
//! - a placeholder is reserved, private memory of its own (VirtualQuery's
//!   allocation base), of whole pages, PAGE_NOACCESS and nothing else;
//! - nothing but a replacement of exactly its address and size uses it:
//!   committing, reserving, protecting or decommitting there is
//!   ERROR_INVALID_ADDRESS, and so is a replacement of a part of it;
//! - MEM_PRESERVE_PLACEHOLDER splits a placeholder on any page, or turns
//!   an allocation that replaced one, or a part of it, into a placeholder;
//!   an allocation that replaced none is ERROR_INVALID_ADDRESS;
//! - MEM_COALESCE_PLACEHOLDERS joins two or more that lie side by side,
//!   from the first one's start to the last one's end, wherever they came
//!   from.
//!
//! A placeholder is kept as a reservation (`State::regions` or
//! `State::high`) with an entry in [`Holds`]. A 64-bit process's go above
//! 4 GiB, where Windows puts them, unless their address requirements say
//! otherwise. Such a reservation has no window in the low space: what is
//! committed in it is mirrored at its own low half where that is free
//! (`commit_high`).
//!
//! A view replaces a placeholder below 4 GiB, on 64 KiB (Windows: on any
//! page). Above, only a copy-on-write view does (`high_views`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

use super::{commit_high, find, find_high, guard, high_views, images, place, spans, HighRegion, Region, State, GRANULARITY, HIGH_THRESHOLD, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE};
use crate::win32::{ApiContext, GuestMemory};

/// VirtualAlloc2's and MapViewOfFile3's: replace a placeholder.
pub const MEM_REPLACE_PLACEHOLDER: u32 = 0x4000;
/// VirtualAlloc2's: reserve a placeholder.
pub const MEM_RESERVE_PLACEHOLDER: u32 = 0x4_0000;
/// VirtualFree's.
const MEM_COALESCE_PLACEHOLDERS: u32 = 1;
/// VirtualFree's, and the unmapping functions'.
pub const MEM_PRESERVE_PLACEHOLDER: u32 = 2;
const MEM_TOP_DOWN: u32 = 0x10_0000;
const PAGE_NOACCESS: u32 = 1;

const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_ADDRESS: u32 = 487;
const ERROR_MAPPED_ALIGNMENT: u32 = 1132;

const PAGE64: u64 = PAGE as u64;
const GRANULARITY64: u64 = GRANULARITY as u64;

/// What a reservation has to do with placeholders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    /// It is one.
    Placeholder,
    /// It replaced one, and can be one again.
    Allocation,
    /// A view of this many bytes that replaced one.
    View(u64),
}

/// The placeholders, and what replaced one, by address.
#[derive(Debug, Default)]
pub(super) struct Holds(BTreeMap<u64, Held>);

impl Holds {
    /// What was at `base` is gone.
    pub(super) fn forget(&mut self, base: u64) {
        self.0.remove(&base);
    }

    fn is(&self, base: u64, held: Held) -> bool {
        self.0.get(&base) == Some(&held)
    }
}

/// The reservation `address` is in: where it starts, and its size.
fn reservation(state: &State, address: u64) -> Option<(u64, u64)> {
    match u32::try_from(address) {
        Ok(low) => find(state, low).map(|(base, region)| (u64::from(base), u64::from(region.size))),
        Err(_) => find_high(state, address).map(|base| (base, state.high[&base].size)),
    }
}

/// Whether `address` is in a placeholder.
pub(super) fn is_in(state: &State, address: u64) -> bool {
    !state.holds.0.is_empty() && reservation(state, address).is_some_and(|(base, _)| state.holds.is(base, Held::Placeholder))
}

/// Whether `address` is in a placeholder.
pub fn contains(ctx: &ApiContext, address: u64) -> bool {
    is_in(&ctx.shared.borrow().vmem, address)
}

/// Whether VirtualFree(`address`, .., `kind`) is [`free`]'s to answer.
pub fn frees(ctx: &ApiContext, address: u64, kind: u32) -> bool {
    kind & (MEM_PRESERVE_PLACEHOLDER | MEM_COALESCE_PLACEHOLDERS) != 0 || contains(ctx, address)
}

/// What VirtualAlloc2 refuses of a placeholder to be reserved
/// (MEM_RESERVE_PLACEHOLDER in `kind`), before it looks for a place.
pub fn refused(size: u64, kind: u32, protect: u32) -> bool {
    size == 0 || kind & MEM_RESERVE == 0 || kind & !(MEM_RESERVE | MEM_RESERVE_PLACEHOLDER | MEM_TOP_DOWN) != 0 || protect != PAGE_NOACCESS
}

/// Whether something is in [base, end), above 4 GiB.
fn taken_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64, end: u64) -> bool {
    let reserved = ctx.shared.borrow().vmem.high.range(..end).next_back().is_some_and(|(&b, r)| b + r.size > base);
    // (The program at the address it was linked at, as `reserve_high`.)
    reserved
        || images::high_base(memory, ctx.image_base).is_some_and(|high| high < end && base < high + (1 << 32))
        || memory.mapped().iter().any(|&(begin, last)| begin < end && last >= base)
}

/// Reserve a placeholder of the pages `address` and the `size` bytes after
/// it are in, from the 64 KiB boundary before it: where it starts.
pub fn hold(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> Result<u64, u32> {
    let base = address & !(GRANULARITY64 - 1);
    let end = address.checked_add(size).and_then(|end| end.checked_next_multiple_of(PAGE64)).ok_or(ERROR_INVALID_PARAMETER)?;
    if base == 0 || end > super::USER_END64 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    hold_pages(ctx, memory, base, end - base)?;
    Ok(base)
}

/// A placeholder of exactly `size` bytes at `base`, both whole pages.
fn hold_pages(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64, size: u64) -> Result<(), u32> {
    if base < HIGH_THRESHOLD {
        if base + size > HIGH_THRESHOLD {
            return Err(ERROR_INVALID_ADDRESS);
        }
        let length = u32::try_from(size).map_err(|_| ERROR_INVALID_ADDRESS)?;
        place(ctx, memory, base as u32, length)?;
        let region = Region { size: length, protect: PAGE_NOACCESS, pages: vec![0; (length / PAGE) as usize] };
        ctx.shared.borrow_mut().vmem.regions.insert(base as u32, region);
    } else {
        if taken_high(ctx, memory, base, base + size) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        let mut shared = ctx.shared.borrow_mut();
        // Later automatic placements go past this one.
        shared.vmem.next_slot = shared.vmem.next_slot.max(((base + size) >> 32) + 1);
        shared.vmem.high.insert(base, HighRegion::reserved(size, PAGE_NOACCESS));
    }
    ctx.shared.borrow_mut().vmem.holds.0.insert(base, Held::Placeholder);
    Ok(())
}

/// Whether there is a placeholder of exactly these pages.
fn is_exactly(state: &State, address: u64, size: u64) -> bool {
    state.holds.is(address, Held::Placeholder) && reservation(state, address) == Some((address, size))
}

/// VirtualAlloc2 with MEM_REPLACE_PLACEHOLDER: the placeholder of exactly
/// these bytes is an allocation from now on.
pub fn replace(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64, kind: u32, protect: u32) -> Result<u64, u32> {
    let whole = address % PAGE64 == 0 && size % PAGE64 == 0 && size != 0;
    if kind & MEM_RESERVE == 0 || kind & !(MEM_RESERVE | MEM_COMMIT | MEM_REPLACE_PLACEHOLDER | MEM_TOP_DOWN) != 0 || protect == 0 || !whole {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let commit = kind & MEM_COMMIT != 0;
    {
        let mut shared = ctx.shared.borrow_mut();
        let state = &mut shared.vmem;
        if !is_exactly(state, address, size) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        match u32::try_from(address) {
            Ok(low) => {
                let region = state.regions.get_mut(&low).ok_or(ERROR_INVALID_ADDRESS)?;
                region.protect = protect;
                region.pages.fill(if commit { protect } else { 0 });
            }
            Err(_) => state.high.get_mut(&address).ok_or(ERROR_INVALID_ADDRESS)?.protect = protect,
        }
        state.holds.0.insert(address, Held::Allocation);
    }
    if commit {
        if address >= HIGH_THRESHOLD {
            if let Err(code) = commit_high(ctx, memory, address, size) {
                // (No memory for its pages: the placeholder it was.)
                empty(ctx, memory, address, address, address + size);
                let mut shared = ctx.shared.borrow_mut();
                if let Some(region) = shared.vmem.high.get_mut(&address) {
                    region.protect = PAGE_NOACCESS;
                }
                shared.vmem.holds.0.insert(address, Held::Placeholder);
                return Err(code);
            }
        } else {
            let _ = memory.commit_at(address, size);
        }
        memory.protection_changed(address, size);
        guard::mark(ctx, memory, address, address + size, protect);
    }
    Ok(address)
}

/// VirtualFree with MEM_PRESERVE_PLACEHOLDER or MEM_COALESCE_PLACEHOLDERS,
/// or of any kind in a placeholder. None: VirtualFree's own to do (a
/// placeholder released whole).
pub fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64, kind: u32) -> Option<Result<(), u32>> {
    if kind & (MEM_PRESERVE_PLACEHOLDER | MEM_COALESCE_PLACEHOLDERS) == 0 {
        let shared = ctx.shared.borrow();
        if !is_in(&shared.vmem, address) {
            return None;
        }
        return match kind {
            MEM_RELEASE if size != 0 => Some(Err(ERROR_INVALID_PARAMETER)),
            MEM_RELEASE if shared.vmem.holds.is(address, Held::Placeholder) => None,
            // (Decommitted, or released from inside.)
            _ => Some(Err(ERROR_INVALID_ADDRESS)),
        };
    }
    let end = address.checked_add(size).filter(|_| size != 0 && address % PAGE64 == 0 && size % PAGE64 == 0);
    Some(match (kind & !MEM_RELEASE, end) {
        _ if kind & MEM_RELEASE == 0 => Err(ERROR_INVALID_PARAMETER),
        (MEM_PRESERVE_PLACEHOLDER, Some(end)) => preserve(ctx, memory, address, end),
        (MEM_COALESCE_PLACEHOLDERS, Some(end)) => coalesce(ctx, address, end),
        _ => Err(ERROR_INVALID_PARAMETER),
    })
}

/// [from, to) of one reservation, a placeholder or an allocation that
/// replaced one, is a placeholder of its own.
fn preserve(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u64, to: u64) -> Result<(), u32> {
    if high_views::base_of(ctx, from).is_some() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let (base, end, held) = {
        let shared = ctx.shared.borrow();
        let (base, size) = reservation(&shared.vmem, from).ok_or(ERROR_INVALID_ADDRESS)?;
        let held = *shared.vmem.holds.0.get(&base).ok_or(ERROR_INVALID_ADDRESS)?;
        (base, base + size, held)
    };
    if to > end {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if held == Held::Placeholder && (from, to) == (base, end) {
        return Err(ERROR_INVALID_ADDRESS);
    }
    if held == Held::Allocation {
        empty(ctx, memory, base, from, to);
    }
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.vmem;
    cut(state, base, from);
    cut(state, from, to);
    match u32::try_from(from) {
        Ok(low) => {
            if let Some(region) = state.regions.get_mut(&low) {
                region.protect = PAGE_NOACCESS;
            }
        }
        Err(_) => {
            if let Some(region) = state.high.get_mut(&from) {
                region.protect = PAGE_NOACCESS;
            }
        }
    }
    state.holds.0.insert(from, Held::Placeholder);
    Ok(())
}

/// The reservation at `base` ends at `at`, and another of its kind starts
/// there (nothing where `at` is its start or its end). No committed piece
/// lies across `at`.
fn cut(state: &mut State, base: u64, at: u64) {
    let Some((_, size)) = reservation(state, base).filter(|&(_, size)| at > base && at < base + size) else { return };
    if let Ok(low) = u32::try_from(base) {
        if let Some(region) = state.regions.get_mut(&low) {
            let pages = region.pages.split_off(((at - base) / PAGE64) as usize);
            let rest = Region { size: (base + size - at) as u32, protect: region.protect, pages };
            region.size = (at - base) as u32;
            state.regions.insert(at as u32, rest);
        }
    } else if let Some(region) = state.high.get_mut(&base) {
        let mut rest = HighRegion::reserved(base + size - at, region.protect);
        rest.chunks = region.chunks.split_off(&at);
        rest.mirrored = region.mirrored.split_off(&at);
        for (start, end) in region.decommitted.within(at, base + size) {
            region.decommitted.remove(start, end);
            rest.decommitted.add(start, end);
        }
        region.size = at - base;
        state.high.insert(at, rest);
    }
    if let Some(&held) = state.holds.0.get(&base) {
        state.holds.0.insert(at, held);
    }
}

/// Nothing of [from, to), a part of the allocation at `base`, is committed
/// any more; what was written there is gone.
fn empty(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64, from: u64, to: u64) {
    guard::forget(ctx, memory, from, to);
    crate::win32::reset::forget(ctx, from, to);
    if base < HIGH_THRESHOLD {
        let mut runs = spans::Spans::default();
        if let Some(region) = ctx.shared.borrow_mut().vmem.regions.get_mut(&(base as u32)) {
            let (first, last) = (((from - base) / PAGE64) as usize, ((to - base) / PAGE64) as usize);
            for (index, page) in region.pages[first..last].iter_mut().enumerate() {
                if ::core::mem::take(page) != 0 {
                    let at = from + index as u64 * PAGE64;
                    runs.add(at, at + PAGE64);
                }
            }
        }
        for (start, end) in runs.iter() {
            let _ = memory.decommit_pages_at(start, (end - start) as usize);
        }
    } else {
        empty_high(ctx, memory, base, from, to);
    }
    memory.protection_changed(from, to - from);
}

/// [`empty`] above 4 GiB, where a committed piece is mapped, and unmapped,
/// whole: of one that lies across an end, what stays is mapped again with
/// its bytes (V8 frees what it allocated, whole; this is for the rest).
fn empty_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64, from: u64, to: u64) {
    let (pieces, stays) = {
        let mut shared = ctx.shared.borrow_mut();
        let state = &mut shared.vmem;
        let Some(region) = state.high.get_mut(&base) else { return };
        let pieces: Vec<(u64, u64)> = region.chunks.range(..to).map(|(&at, &length)| (at, at + length)).filter(|&(_, end)| end > from).collect();
        let mut stays = Vec::new();
        for &(at, end) in &pieces {
            for (start, stop) in region.decommitted.outside(at, end) {
                stays.extend([(start, stop.min(from)), (start.max(to), stop)].into_iter().filter(|&(start, stop)| start < stop));
            }
            region.chunks.remove(&at);
            region.decommitted.remove(at, end);
            if region.mirrored.remove(&at) {
                state.extra_alias -= end - at;
            }
        }
        (pieces, stays)
    };
    let kept: Vec<_> = stays.iter().map(|&(start, stop)| memory.read_bytes_at(start, (stop - start) as usize)).collect();
    for (at, _) in pieces {
        memory.unmap_shared(at);
    }
    for (&(start, stop), bytes) in stays.iter().zip(kept) {
        if commit_high(ctx, memory, start, stop - start).is_ok() {
            if let Some(bytes) = bytes {
                let _ = memory.write_bytes_at(start, &bytes);
            }
        }
    }
}

/// The placeholders that fill [from, to), two or more, are one.
fn coalesce(ctx: &ApiContext, from: u64, to: u64) -> Result<(), u32> {
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.vmem;
    let mut parts = BTreeSet::new();
    let mut at = from;
    while at < to {
        let (base, size) = reservation(state, at).ok_or(ERROR_INVALID_ADDRESS)?;
        if base != at || !state.holds.is(base, Held::Placeholder) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        parts.insert(base);
        at = base + size;
    }
    if at != to || parts.len() < 2 {
        return Err(ERROR_INVALID_ADDRESS);
    }
    parts.remove(&from);
    for part in parts {
        state.holds.forget(part);
        match u32::try_from(part) {
            Ok(low) => drop(state.regions.remove(&low)),
            Err(_) => drop(state.high.remove(&part)),
        }
    }
    match u32::try_from(from) {
        Ok(low) => {
            if let Some(region) = state.regions.get_mut(&low) {
                region.size = (to - from) as u32;
                region.pages.resize(((to - from) / PAGE64) as usize, 0);
            }
        }
        Err(_) => {
            if let Some(region) = state.high.get_mut(&from) {
                region.size = to - from;
            }
        }
    }
    Ok(())
}

/// The placeholder at `base` gives its place up.
fn give_up(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64) -> Result<(), u32> {
    match u32::try_from(base) {
        Ok(low) => super::free(ctx, memory, low, 0, MEM_RELEASE),
        Err(_) => super::release_high(ctx, memory, base),
    }
}

/// MapViewOfFile3 with MEM_REPLACE_PLACEHOLDER: a view of `section` where
/// the placeholder of exactly these bytes is: its address.
pub fn map_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, section: u32, protect: u32, offset: u64, size: u64, address: u64) -> Result<u64, u32> {
    if address == 0 || size == 0 || address % PAGE64 != 0 || size % PAGE64 != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if !is_exactly(&ctx.shared.borrow().vmem, address, size) {
        return Err(ERROR_INVALID_ADDRESS);
    }
    if address % GRANULARITY64 != 0 || offset % GRANULARITY64 != 0 {
        return Err(ERROR_MAPPED_ALIGNMENT);
    }
    let length = u32::try_from(size).map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
    give_up(ctx, memory, address)?;
    let mapped = if address >= HIGH_THRESHOLD {
        high_views::map(ctx, memory, section, protect, offset, length, address)
    } else {
        crate::win32::ntfile::map_here(ctx, memory, section, protect, offset, size, address).map(|(view, _)| view)
    };
    match mapped {
        Ok(view) => {
            ctx.shared.borrow_mut().vmem.holds.0.insert(view, Held::View(size));
            Ok(view)
        }
        Err(code) => {
            // (The placeholder stays.)
            let _ = hold_pages(ctx, memory, address, size);
            Err(code)
        }
    }
}

/// Unmap the view at exactly `address`, one that replaced a placeholder,
/// and leave the placeholder there.
pub fn unmap_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Result<(), u32> {
    let held = ctx.shared.borrow().vmem.holds.0.get(&address).copied();
    let Some(Held::View(size)) = held else {
        return Err(ERROR_INVALID_ADDRESS);
    };
    let unmapped = match u32::try_from(address) {
        Ok(low) => crate::win32::ntfile::unmap_here(ctx, memory, low),
        Err(_) => high_views::unmap(ctx, memory, address),
    };
    ctx.shared.borrow_mut().vmem.holds.forget(address);
    if !unmapped {
        return Err(ERROR_INVALID_ADDRESS);
    }
    hold_pages(ctx, memory, address, size)
}

#[cfg(test)]
#[path = "placeholders_tests.rs"]
mod tests;
