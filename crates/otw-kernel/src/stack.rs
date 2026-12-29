//! How large a thread's stack is and where a process's first one goes
//! (#2587, measured by `scripts/windows-oracle/stack2587.c`, Windows
//! Server 2025 and 2022, Windows 11 on ARM; x86, x64 and ARM64 alike).
//!
//! A program's header asks for a reserve and a commit
//! (SizeOfStackReserve, SizeOfStackCommit). They are the first thread's,
//! and the defaults of every thread and fiber made without a size of its
//! own. OTW maps a stack whole and says so (StackLimit is its bottom); the
//! memory behind it comes page by page when the program touches it, on
//! the bare-metal kernel (`Runner::fault_in`) as in the headless runner
//! (the host's anonymous memory), so a reserve costs addresses only.

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::layout::{SENTINEL_BASE, STACK_BASE, STACK_END};
use super::memory::{first_free, user_end, HEAP64_EXTRA_BASE, LARGE_ADDRESS_START, POOL_BASE};

const MEGABYTE: u64 = 0x10_0000;
/// Reservations are made of these.
const GRANULARITY: u64 = 0x1_0000;
/// The least a first thread's stack reserves.
const LEAST_FIRST: u64 = 0x4_0000;
/// What is committed when neither the caller nor the header says.
const NO_COMMIT: u64 = 0x4000;
/// The most a 64-bit program's stack gets. Windows gives it any size the
/// 128 TiB of user space hold; OTW keeps stacks below 4 GiB (its
/// subsystem reads many arguments as 32-bit addresses), where one stack
/// must not take the room of everything else.
pub const MOST_64: u64 = 0x1000_0000;
/// The bottom of the place a 64-bit program's first stack has; a 32-bit
/// one's is from `STACK_BASE`. Both end at `STACK_END`.
const HOME_LOW_64: u32 = 0x1_0000;
/// Where first stacks larger than that place are looked for, up.
const ELSEWHERE: u64 = 0x1000_0000;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// The stack sizes in a program's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub reserve: u64,
    pub commit: u64,
}

impl Default for Header {
    /// What linkers write.
    fn default() -> Self {
        Self { reserve: MEGABYTE, commit: 0x1000 }
    }
}

/// The first size that was given (is not 0).
fn given(sizes: [u64; 3]) -> u64 {
    sizes.into_iter().find(|&size| size != 0).unwrap_or(0)
}

impl Header {
    /// What the headers of the PE file `bytes` ask for, None if they end
    /// before the optional header does or are no PE program's.
    pub fn of(bytes: &[u8]) -> Option<Header> {
        let pe = u32::from_le_bytes(bytes.get(0x3C..0x40)?.try_into().ok()?) as usize;
        let optional = bytes.get(pe.checked_add(24)?..)?;
        let width = match optional.get(..2)? {
            [0x0B, 0x02] => 8,
            [0x0B, 0x01] => 4,
            _ => return None,
        };
        let size = |at: usize| {
            let mut value = [0u8; 8];
            value[..width].copy_from_slice(optional.get(at..at + width)?);
            Some(u64::from_le_bytes(value))
        };
        Some(Header { reserve: size(72)?, commit: size(72 + width)? })
    }

    /// The bytes committed at first of a stack asked for with this
    /// commit, 0 for the header's.
    pub fn commit_for(&self, commit: u64) -> u64 {
        given([commit, self.commit, NO_COMMIT])
    }

    /// The bytes reserved for a new thread's or fiber's stack asked for
    /// with these sizes, 0 for the header's: whole 64 KiB, or, when the
    /// commit is not less than the reserve, the commit in whole
    /// megabytes. (The two are compared as asked for, not rounded.)
    pub fn reserve_for(&self, commit: u64, reserve: u64) -> u64 {
        let commit = self.commit_for(commit);
        let reserve = given([reserve, self.reserve, MEGABYTE]);
        if commit >= reserve {
            commit.div_ceil(MEGABYTE).saturating_mul(MEGABYTE)
        } else {
            reserve.div_ceil(GRANULARITY).saturating_mul(GRANULARITY)
        }
    }

    /// The bytes reserved for the first thread's stack: as a thread's,
    /// from a reserve of at least 256 KiB.
    pub fn first(&self) -> u64 {
        Header { reserve: self.reserve.max(LEAST_FIRST), commit: self.commit }.reserve_for(0, 0)
    }

    /// The error CreateProcess fails with for a program whose first
    /// stack no address space holds: ERROR_INVALID_PARAMETER for one of
    /// the size of user space or more, ERROR_NOT_ENOUGH_MEMORY for one
    /// that leaves no room for the program (0x7FF00000 in a 32-bit
    /// process; 0x60000000 was given).
    pub fn refused(&self, x64: bool) -> Option<u32> {
        let size = self.first();
        if x64 {
            (size >= 1 << 47).then_some(ERROR_INVALID_PARAMETER)
        } else if size >= 0x8000_0000 {
            Some(ERROR_INVALID_PARAMETER)
        } else {
            (size > 0x6000_0000).then_some(ERROR_NOT_ENOUGH_MEMORY)
        }
    }
}

/// A first thread's stack, [low, end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstStack {
    /// Its allocation base: the TEB's DeallocationStack and StackLimit.
    pub low: u32,
    /// The TEB's StackBase.
    pub end: u32,
}

impl FirstStack {
    pub fn size(&self) -> u32 {
        self.end - self.low
    }

    /// The stack pointer the thread starts from.
    pub fn top(&self) -> u32 {
        self.end - 0x100
    }

    /// The first stack of a process whose memory has `taken` ([start,
    /// end) ranges: its images, its heap, its system images). One that
    /// fits ends at `STACK_END`, below the images, where a stack of 1 MiB
    /// always was; a larger one, or one whose place a program linked that
    /// low has (#2652), goes to the first place free from 256 MiB
    /// up (1 GiB, then 256 MiB in a 64-bit process), where other threads'
    /// stacks are. None: a 32-bit process has no
    /// room for it. (A 64-bit one gets [`MOST_64`] at most, and the
    /// default 1 MiB where even that has no room.)
    pub fn place(header: Header, x64: bool, large_address_aware: bool, taken: &[(u64, u64)]) -> Option<FirstStack> {
        let size = if x64 { header.first().min(MOST_64) } else { header.first() };
        let home = if x64 { HOME_LOW_64 } else { STACK_BASE };
        let at_home = |size: u64| FirstStack { low: STACK_END - size as u32, end: STACK_END };
        let end = u64::from(STACK_END);
        if size <= end - u64::from(home) && !taken.iter().any(|&(start, stop)| start < end && end - size < stop) {
            return Some(at_home(size));
        }
        let elsewhere = |from: u64, limit: u64| first_free(taken, from, size, limit).map(|low| FirstStack { low: low as u32, end: (low + size) as u32 });
        if x64 {
            // (Up to the larger heap; not across the start of the headless
            // runner's pool, whose memory is one range of the host's.)
            return Some(
                elsewhere(POOL_BASE.into(), HEAP64_EXTRA_BASE.into())
                    .or_else(|| elsewhere(ELSEWHERE, POOL_BASE.into()))
                    .unwrap_or_else(|| at_home(MEGABYTE)),
            );
        }
        elsewhere(ELSEWHERE, SENTINEL_BASE.into())
            .or_else(|| large_address_aware.then(|| elsewhere(LARGE_ADDRESS_START, user_end(false, true))).flatten())
    }
}

#[cfg(test)]
#[path = "stack_tests.rs"]
mod tests;
