//! The run-time library's bit maps (RTL_BITMAP: the number of bits, then
//! a pointer to them in ULONGs), as Windows answered `conf2255 bits`:
//!
//! - RtlNumberOfClearBits counts within the size (RtlNumberOfSetBits is
//!   `nt`'s).
//! - RtlFindMostSignificantBit / RtlFindLeastSignificantBit: the bit's
//!   number in a 64-bit value, -1 for 0.
//! - RtlFindLongestRunClear: the first longest run of clear bits.
//! - RtlFindNextForwardRunClear(map, from, &start): the first run of
//!   clear bits at or after `from`; none: 0, the start the map's size
//!   (or `from` when it is past it).
//! - RtlFindClearRuns(map, runs, count, longest first): up to `count`
//!   runs in the map's order, or the `count` longest, longest first.
//! - RtlFindSetBitsAndClear(map, count, hint): the first run of `count`
//!   set bits from the hint on, then from the start; cleared; -1 when
//!   there is none; a hint past the map is 0; a count of 0 finds bit 0
//!   and clears nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlNumberOfClearBits" | "RtlFindMostSignificantBit" | "RtlFindLeastSignificantBit" => 1,
        "RtlFindLongestRunClear" => 2,
        "RtlFindNextForwardRunClear" | "RtlFindSetBitsAndClear" => 3,
        "RtlFindClearRuns" => 4,
        _ => return None,
    })
}

/// The map's bits (`true`: set) and where they are.
pub(super) fn read(memory: &mut dyn GuestMemory, map: u64) -> (Vec<bool>, u64) {
    let size = memory.read_u32_at(map).unwrap_or(0).min(1 << 27) as usize;
    let buffer = memory.read_ptr_at(map + u64::from(memory.ptr_size())).unwrap_or(0);
    let bytes = memory.read_bytes_at(buffer, size.div_ceil(8)).unwrap_or_default();
    ((0..size).map(|bit| bytes.get(bit / 8).is_some_and(|byte| byte >> (bit % 8) & 1 != 0)).collect(), buffer)
}

/// The runs of clear bits, in order: (start, length).
pub fn clear_runs(bits: &[bool]) -> Vec<(u32, u32)> {
    let mut runs = Vec::new();
    let mut start = None;
    for (index, &set) in bits.iter().enumerate() {
        match (set, start) {
            (false, None) => start = Some(index),
            (true, Some(from)) => {
                runs.push((from as u32, (index - from) as u32));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        runs.push((from as u32, (bits.len() - from) as u32));
    }
    runs
}

/// Where `count` set bits in a row start, looking from `hint` on and then
/// from the start.
pub fn find_set(bits: &[bool], count: usize, hint: usize) -> Option<usize> {
    if count == 0 {
        return Some(0);
    }
    if count > bits.len() {
        return None;
    }
    let hint = if hint >= bits.len() { 0 } else { hint };
    let found = |from: usize, to: usize| (from..=to.checked_sub(count)?).find(|&at| bits[at..at + count].iter().all(|&set| set));
    found(hint, bits.len()).or_else(|| found(0, (hint + count - 1).min(bits.len())))
}

pub fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    Some(match name {
        "RtlNumberOfClearBits" => read(memory, arg(0)).0.iter().filter(|&&set| !set).count() as u64,
        "RtlFindMostSignificantBit" => if arg(0) == 0 { u64::MAX } else { u64::from(63 - arg(0).leading_zeros()) },
        "RtlFindLeastSignificantBit" => if arg(0) == 0 { u64::MAX } else { u64::from(arg(0).trailing_zeros()) },
        "RtlFindLongestRunClear" => {
            let (bits, _) = read(memory, arg(0));
            let mut best = (0u32, 0u32);
            for run in clear_runs(&bits) {
                if run.1 > best.1 {
                    best = run;
                }
            }
            if arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), best.0);
            }
            u64::from(best.1)
        }
        "RtlFindNextForwardRunClear" => {
            let (bits, _) = read(memory, arg(0));
            let from = arg(1) as u32;
            let (start, length) = if from as usize >= bits.len() {
                (from, 0)
            } else {
                match bits[from as usize..].iter().position(|&set| !set) {
                    Some(skip) => {
                        let start = from as usize + skip;
                        (start as u32, bits[start..].iter().take_while(|&&set| !set).count() as u32)
                    }
                    None => (bits.len() as u32, 0),
                }
            };
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), start);
            }
            u64::from(length)
        }
        "RtlFindClearRuns" => {
            let (bits, _) = read(memory, arg(0));
            let mut runs = clear_runs(&bits);
            if arg(3) as u8 != 0 {
                // (Stable: equal runs stay in the map's order.)
                runs.sort_by(|a, b| b.1.cmp(&a.1));
            }
            runs.truncate(arg(2) as u32 as usize);
            for (index, (start, length)) in runs.iter().enumerate() {
                let at = arg(1) + 8 * index as u64;
                let _ = memory.write_u32_at(at, *start);
                let _ = memory.write_u32_at(at + 4, *length);
            }
            runs.len() as u64
        }
        "RtlFindSetBitsAndClear" => {
            let (bits, buffer) = read(memory, arg(0));
            let count = arg(1) as u32 as usize;
            match find_set(&bits, count, arg(2) as u32 as usize) {
                Some(at) => {
                    for bit in at..at + count {
                        let byte = buffer + (bit / 8) as u64;
                        let old = memory.read_bytes_at(byte, 1).map_or(0, |b| b[0]);
                        let _ = memory.write_bytes_at(byte, &[old & !(1 << (bit % 8))]);
                    }
                    at as u64
                }
                None => u64::from(u32::MAX),
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "bitmaps_tests.rs"]
mod tests;
