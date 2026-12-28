//! KERNEL32's HeapLock, HeapUnlock and HeapWalk (#2197: VS Code's
//! Code.exe, vk_swiftshader.dll and dxcompiler.dll import them; the C
//! runtime's `_heapwalk` and Chromium's heap dumps walk a heap).
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, section
//! `heap`, Server 2025 and 2022, x86 and x64 alike but for the sizes;
//! `testdata/vsc2197-windows.txt`):
//!
//! - HeapLock and HeapUnlock answer TRUE, the last error left alone, for
//!   the process heap, a HEAP_NO_SERIALIZE one, twice, and an unlock of a
//!   heap not locked.
//! - HeapWalk(heap, &entry), entry.lpData NULL to begin: first a region
//!   (PROCESS_HEAP_REGION, 1) whose lpData is the region's start and
//!   whose Region part tells its committed and uncommitted bytes and its
//!   first and last block; then its blocks in address order, each in use
//!   PROCESS_HEAP_ENTRY_BUSY (4) with the size asked for as cbData and
//!   what the block takes beyond it as cbOverhead, each free one flags 0;
//!   then its uncommitted range (PROCESS_HEAP_UNCOMMITTED_RANGE, 2); then
//!   FALSE with ERROR_NO_MORE_ITEMS, and so again. A block freed between
//!   two in use is a free entry where it was. A NULL heap or an lpData
//!   that is no entry's: an access violation.
//!
//! OTW's heaps are one heap (each handle answers for all, as HeapSize
//! does): a walk of any of them lists every block. Its regions are the
//! heap's ranges as its blocks lie, with no header of their own (cbData 0)
//! and nothing uncommitted. HeapLock holds nothing: OTW's heap calls are
//! each whole under the heap's own lock. Where Windows faults, OTW
//! answers FALSE with ERROR_INVALID_PARAMETER.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fail;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_INVALID_PARAMETER: u32 = 87;

const REGION: u16 = 1;
const BUSY: u16 = 4;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "HeapLock" | "HeapUnlock" => 1,
        "HeapWalk" => 2,
        "HeapSummary" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "HeapLock" | "HeapUnlock" => 1,
        "HeapSummary" => {
            if summary(ctx, memory, arg(2)).is_none() {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            1
        }
        _ => {
            if arg(0) == 0 || arg(1) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let entries = ctx.shared.borrow().heap.entries();
            let wide = memory.ptr_size() == 8;
            let Some(previous) = read_entry(memory, arg(1), wide) else { return Some(fail(ctx, ERROR_INVALID_PARAMETER)) };
            match next(&entries, previous) {
                Ok(Some(entry)) => {
                    if write_entry(memory, arg(1), &entry, wide).is_none() {
                        return Some(fail(ctx, ERROR_INVALID_PARAMETER));
                    }
                    1
                }
                Ok(None) => fail(ctx, ERROR_NO_MORE_ITEMS),
                Err(error) => fail(ctx, error),
            }
        }
    })
}

/// HeapSummary's HEAP_SUMMARY at `out`: its size, and the bytes the heap's
/// blocks in use, its regions, its reservations and the most it may
/// reserve take. None for a structure of another size (on Windows too
/// ERROR_INVALID_PARAMETER: `kern2260.c`, section `misc`, #2260) or none
/// (Windows faults).
fn summary(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64) -> Option<()> {
    let word = u64::from(memory.ptr_size());
    if out == 0 || memory.read_u32_at(out)? != 5 * word as u32 {
        return None;
    }
    let blocks = ctx.shared.borrow().heap.entries();
    let allocated: u64 = blocks.iter().filter_map(|&(_, _, asked)| asked.map(u64::from)).sum();
    let committed: u64 = blocks.iter().map(|&(_, length, _)| u64::from(length)).sum();
    // (Nothing is reserved without being there, and nothing says what the
    // most is but what there is.)
    for (index, value) in [allocated.min(committed), committed, committed, committed].into_iter().enumerate() {
        let at = out + word * (index as u64 + 1);
        if word == 8 { memory.write_u64_at(at, value)? } else { memory.write_u32_at(at, value as u32)? }
    }
    Some(())
}

/// A PROCESS_HEAP_ENTRY: where it is, its size and overhead, its region,
/// its flags and, for a region, its committed bytes and first and last
/// block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub data: u64,
    pub size: u32,
    pub overhead: u8,
    pub region: u8,
    pub flags: u16,
    pub committed: u32,
    pub first: u64,
    pub last: u64,
}

/// The regions of the heap's `blocks` (address, length, asked size):
/// runs of blocks that follow each other.
fn regions(blocks: &[(u32, u32, Option<u32>)]) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (index, &(address, _, _)) in blocks.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if blocks[run.1].0 as u64 + u64::from(blocks[run.1].1) == u64::from(address) => run.1 = index,
            _ => runs.push((index, index)),
        }
    }
    runs
}

fn region_entry(blocks: &[(u32, u32, Option<u32>)], (first, last): (usize, usize), index: usize) -> Entry {
    let start = u64::from(blocks[first].0);
    let end = u64::from(blocks[last].0) + u64::from(blocks[last].1);
    Entry {
        data: start,
        size: 0,
        overhead: 0,
        region: index as u8,
        flags: REGION,
        committed: (end - start) as u32,
        first: start,
        last: end,
    }
}

fn block_entry((address, length, asked): (u32, u32, Option<u32>), region: usize) -> Entry {
    let (size, overhead, flags) = match asked {
        Some(asked) => (asked, (length - asked.min(length)).min(255) as u8, BUSY),
        None => (length, 0, 0),
    };
    Entry { data: u64::from(address), size, overhead, region: region as u8, flags, committed: 0, first: 0, last: 0 }
}

/// The entry after `previous` (data, flags) in the heap of `blocks`; None
/// past the last; an error for a `previous` that is no entry's.
pub fn next(blocks: &[(u32, u32, Option<u32>)], previous: (u64, u16)) -> Result<Option<Entry>, u32> {
    let runs = regions(blocks);
    let (data, flags) = previous;
    if data == 0 {
        return Ok(runs.first().map(|&run| region_entry(blocks, run, 0)));
    }
    for (index, &(first, last)) in runs.iter().enumerate() {
        if flags & REGION != 0 && u64::from(blocks[first].0) == data {
            return Ok(Some(block_entry(blocks[first], index)));
        }
        if let Some(at) = (first..=last).find(|&i| u64::from(blocks[i].0) == data) {
            if flags & REGION != 0 {
                break;
            }
            if at < last {
                return Ok(Some(block_entry(blocks[at + 1], index)));
            }
            return Ok(runs.get(index + 1).map(|&run| region_entry(blocks, run, index + 1)));
        }
    }
    Err(ERROR_INVALID_PARAMETER)
}

fn read_entry(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Option<(u64, u16)> {
    let data = memory.read_ptr_at(at)?;
    let flags = memory.read_u16_at(at + if wide { 14 } else { 10 })?;
    Some((data, flags))
}

fn write_entry(memory: &mut dyn GuestMemory, at: u64, entry: &Entry, wide: bool) -> Option<()> {
    let ptr = if wide { 8 } else { 4 };
    let mut bytes = vec![0u8; if wide { 40 } else { 28 }];
    bytes[..ptr].copy_from_slice(&entry.data.to_le_bytes()[..ptr]);
    bytes[ptr..ptr + 4].copy_from_slice(&entry.size.to_le_bytes());
    bytes[ptr + 4] = entry.overhead;
    bytes[ptr + 5] = entry.region;
    bytes[ptr + 6..ptr + 8].copy_from_slice(&entry.flags.to_le_bytes());
    if entry.flags & REGION != 0 {
        let union = ptr + 8;
        bytes[union..union + 4].copy_from_slice(&entry.committed.to_le_bytes());
        bytes[union + 8..union + 8 + ptr].copy_from_slice(&entry.first.to_le_bytes()[..ptr]);
        bytes[union + 8 + ptr..union + 8 + 2 * ptr].copy_from_slice(&entry.last.to_le_bytes()[..ptr]);
    }
    memory.write_bytes_at(at, &bytes)
}

#[cfg(test)]
#[path = "heapwalk_tests.rs"]
mod tests;
