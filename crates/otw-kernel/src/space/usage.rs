//! What a process's address space holds of the host's memory (#2208), and
//! memory given back to the host while it stays mapped.
//!
//! Every mapped range is host memory (`SharedMemory`): the pool, which
//! every CPU maps whole, and the rest (views, high reservations' pieces).
//! A range the program no longer needs the contents of (VirtualFree's
//! MEM_DECOMMIT, DiscardVirtualMemory) is given back with
//! [`AddressSpace::discard`]: its whole host pages go back to the host and
//! read as zeros again, without one being touched, where writing zeros
//! made every page of it resident (PartitionAlloc and V8 decommit and
//! recommit all the time).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;

use super::{AddressSpace, SharedMemory};

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;

/// A range of the address space and the host memory behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappedUsage {
    pub start: u64,
    pub size: u64,
    /// Bytes of it the host holds pages for.
    pub resident: u64,
    /// Part of the pool.
    pub pool: bool,
    /// The host address of its first byte.
    pub host: usize,
}

/// The host memory an address space holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostUsage {
    /// The pool's size, and what the host holds of it in all, mapped or
    /// given back to the pool (a range released stays the pool's).
    pub pool_size: u64,
    pub pool_resident: u64,
    /// The mapped ranges, the pool's included, by start.
    pub ranges: Vec<MappedUsage>,
    /// What the host holds of the memory outside the pool, each block of
    /// memory counted once however many ranges map it.
    pub other_resident: u64,
}

impl HostUsage {
    pub fn mapped(&self) -> u64 {
        self.ranges.iter().map(|r| r.size).sum()
    }

    /// What the host holds for this address space in all.
    pub fn resident(&self) -> u64 {
        self.pool_resident + self.other_resident
    }
}

impl AddressSpace {
    /// The host memory this address space maps, and how much of it the
    /// host holds pages for.
    pub fn host_usage(&self) -> HostUsage {
        let inner = self.lock();
        let mut usage = HostUsage::default();
        let pool_memory = inner.pool.as_ref().map(|pool| {
            usage.pool_size = pool.end - pool.start;
            usage.pool_resident = pool.memory.resident(0, pool.memory.len()) as u64;
            pool.memory.clone()
        });
        let mut counted: Vec<(Arc<SharedMemory>, usize, usize)> = Vec::new();
        let mappings: Vec<(u64, super::Mapping)> = inner.mappings.iter().map(|(&s, m)| (s, m.clone())).collect();
        drop(inner);
        for (start, mapping) in mappings {
            let pool = pool_memory.as_ref().is_some_and(|p| Arc::ptr_eq(p, &mapping.memory));
            let resident = mapping.memory.resident(mapping.offset, mapping.size as usize) as u64;
            usage.ranges.push(MappedUsage { start, size: mapping.size, resident, pool, host: mapping.memory.pointer(mapping.offset) as usize });
            if !pool {
                counted.push((mapping.memory.clone(), mapping.offset, mapping.offset + mapping.size as usize));
            }
        }
        // Ranges of one block that overlap (a section mapped twice, or in
        // two places) count once.
        counted.sort_by_key(|(memory, from, _)| (Arc::as_ptr(memory) as usize, *from));
        let mut index = 0;
        while index < counted.len() {
            let memory = counted[index].0.clone();
            let (mut from, mut to) = (counted[index].1, counted[index].2);
            let mut next = index + 1;
            while next < counted.len() && Arc::ptr_eq(&counted[next].0, &memory) {
                let (start, end) = (counted[next].1, counted[next].2);
                if start <= to {
                    to = to.max(end);
                } else {
                    usage.other_resident += memory.resident(from, to - from) as u64;
                    (from, to) = (start, end);
                }
                next += 1;
            }
            usage.other_resident += memory.resident(from, to - from) as u64;
            index = next;
        }
        usage
    }

    /// Give the host back the memory of `[start, start + size)`: what was
    /// there reads as zeros, as committed pages do after a decommit, and
    /// whole host pages are no longer held. False where some of the range
    /// is not mapped (nothing is changed then).
    pub fn discard(&self, start: u64, size: u64) -> bool {
        let end = start.saturating_add(size);
        let inner = self.lock();
        let pieces: Vec<(Arc<SharedMemory>, usize, usize)> = inner
            .mappings
            .range(..end)
            .filter(|(&s, m)| s + m.size > start)
            .map(|(&s, m)| {
                let from = start.max(s);
                let to = end.min(s + m.size);
                (m.memory.clone(), m.offset + (from - s) as usize, (to - from) as usize)
            })
            .collect();
        let covered: u64 = pieces.iter().map(|p| p.2 as u64).sum();
        if covered != size {
            return false;
        }
        // Under the lock: the range may not be unmapped and given out again
        // before its memory is zeroed.
        for (memory, offset, len) in pieces {
            memory.zero(offset, len);
        }
        true
    }
}
