//! What of a high reservation is committed: its pieces less the parts of
//! them decommitted since (#2341).
//!
//! A piece (`HighRegion::chunks`) stays mapped once it was committed: a
//! decommit gives its pages back and they read as zeros when committed
//! again, as on Windows (`va1995-windows-x64.txt`: "recommit"; CoreCLR's
//! GC and PartitionAlloc count on it). The decommitted parts were still
//! told as committed (VirtualQuery, the working set), and a commit of
//! them was nothing the kernel heard of. They are kept here: reserved
//! for a query, outside the working set, and a commit of them tells the
//! kernel (`GuestMemory::commit_at`), which counts the commit charge
//! (windows-oracle `reset2340.c`: a decommit takes the charge off, the
//! commit after it charges the pages again at once).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{find_high, HighRegion, PAGE};
use crate::win32::{ApiContext, GuestMemory};

#[cfg(test)]
#[path = "high_pieces_tests.rs"]
mod tests;

impl HighRegion {
    /// `size` bytes reserved with `protect`, nothing committed, with no
    /// window in the low space.
    pub(super) fn reserved(size: u64, protect: u32) -> Self {
        Self { size, alias: None, chunks: Default::default(), protect, mirrored: Default::default(), decommitted: Default::default() }
    }

    /// The end of the piece holding `at`.
    fn piece_end(&self, at: u64) -> Option<u64> {
        self.chunks.range(..=at).next_back().filter(|(&chunk, &length)| at < chunk + length).map(|(&chunk, &length)| chunk + length)
    }

    /// The committed stretches `[start, end)`, by address.
    pub(super) fn committed(&self) -> Vec<(u64, u64)> {
        let mut stretches = Vec::new();
        for (&start, &length) in &self.chunks {
            stretches.extend(self.decommitted.outside(start, start + length));
        }
        stretches
    }

    /// The run of pages alike that `page` starts, in the reservation at
    /// `base`: where it ends, and whether it is committed.
    pub(super) fn run_at(&self, base: u64, page: u64) -> (u64, bool) {
        let limit = base + self.size;
        if let Some(mut end) = self.piece_end(page).filter(|_| self.decommitted.at(page).is_none()) {
            // Adjacent pieces form one run, up to a decommitted part.
            while let Some(&next) = self.chunks.get(&end).filter(|&&length| length > 0) {
                end += next;
            }
            let stop = self.decommitted.within(page, end).first().map(|&(start, _)| start);
            return (stop.unwrap_or(end), true);
        }
        // Reserved, up to the next committed page.
        let mut at = page;
        loop {
            if let Some((_, end)) = self.decommitted.at(at) {
                at = end;
            }
            if at >= limit {
                return (limit, false);
            }
            if self.piece_end(at).is_some() {
                if self.decommitted.at(at).is_none() {
                    return (at, false);
                }
                continue;
            }
            match self.chunks.range(at..).find(|(_, &length)| length > 0) {
                Some((&chunk, _)) => at = chunk,
                None => return (limit, false),
            }
        }
    }
}

/// The decommitted parts of `[start, end)` in the reservation at `base`
/// are committed again: the kernel charges them. ERROR_NOT_ENOUGH_MEMORY
/// when it has no memory left to commit (as for a new piece).
pub(super) fn recommit(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64, start: u64, end: u64) -> Result<(), u32> {
    let parts = ctx.shared.borrow().vmem.high.get(&base).map(|region| region.decommitted.within(start, end)).unwrap_or_default();
    for (from, to) in parts {
        if !memory.commit_at(from, to - from) {
            return Err(8);
        }
        if let Some(region) = ctx.shared.borrow_mut().vmem.high.get_mut(&base) {
            region.decommitted.remove(from, to);
        }
    }
    Ok(())
}

/// Validate and decommit pages of a high reservation (`size == 0`: only
/// at `AllocationBase`, else `ERROR_INVALID_ADDRESS` 487; `size != 0`
/// past the reservation's end: `ERROR_INVALID_PARAMETER` 87; #2935).
/// Returns `[start, end)` on page boundaries.
pub fn checked_decommit_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> Result<(u64, u64), u32> {
    let page = PAGE as u64;
    let (start, end) = {
        let shared = ctx.shared.borrow();
        let base = find_high(&shared.vmem, address).ok_or(487u32)?;
        let region = &shared.vmem.high[&base];
        if size == 0 {
            if address != base {
                return Err(487);
            }
            (base, base + region.size)
        } else {
            let end = address.checked_add(size).ok_or(87u32)?.next_multiple_of(page);
            if end > base + region.size {
                return Err(87);
            }
            (address & !(page - 1), end)
        }
    };
    decommit_high(ctx, memory, address, size);
    super::guard::forget(ctx, memory, start, end);
    Ok((start, end))
}

/// Decommit pages of a high reservation (`size` 0: to its end): they stay
/// mapped, but what was written there is gone, and they are committed no
/// longer. Only the committed stretches are touched.
pub fn decommit_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) {
    let page = PAGE as u64;
    let (base, start, end, pieces) = {
        let shared = ctx.shared.borrow();
        let Some(base) = find_high(&shared.vmem, address) else { return };
        let region = &shared.vmem.high[&base];
        let start = address & !(page - 1);
        let end = if size == 0 { base + region.size } else { (address + size + page - 1) & !(page - 1) }.min(base + region.size);
        let pieces: Vec<(u64, u64)> = region.committed().into_iter().map(|(from, to)| (from.max(start), to.min(end))).filter(|&(from, to)| from < to).collect();
        (base, start, end, pieces)
    };
    for &(from, to) in &pieces {
        // Given back (#2208, #2284) and charged no longer; written a few
        // MiB at a time where the memory cannot be given back.
        if memory.decommit_at(from, (to - from) as usize) {
            continue;
        }
        let mut at = from;
        while at < to {
            let n = (to - at).min(0x40_0000);
            let _ = memory.fill_bytes_at(at, 0, n as usize);
            at += n;
        }
    }
    if let Some(region) = ctx.shared.borrow_mut().vmem.high.get_mut(&base) {
        for &(from, to) in &pieces {
            region.decommitted.add(from, to);
        }
    }
    // (Pages reset are reset no longer, #2340.)
    crate::win32::reset::forget(ctx, start, end);
}
