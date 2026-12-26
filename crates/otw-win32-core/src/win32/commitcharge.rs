//! The system's commit limit and commit charge, as GlobalMemoryStatusEx
//! (its page file numbers) and GetPerformanceInfo tell them (#2341).
//!
//! On Windows (windows-oracle `reset2340.c`, the COUNT lines of
//! testdata/reset2340-windows.txt) the commit a process can still make
//! (`ullAvailPageFile`) falls by a block's size when the block is
//! committed, before a page of it is touched; touching, resetting,
//! discarding or offering the block changes nothing; a decommit gives it
//! back (half the block: half), and so does a release.
//!
//! The bare-metal kernel counts that charge (`platform::load::commit`):
//! what programs committed, and how much of it has no memory behind it
//! yet. The memory in use holds everything touched, so the system's
//! charge is the memory in use and the committed part with no memory
//! yet; with no paging file the limit is the machine's memory. Where
//! nothing counts (the test runner) the charge is the memory in use and
//! the limit 2 GiB over the memory, as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The page file told where no commit charge is counted.
const PAGE_FILE: u64 = 2 << 30;

/// The commit limit and the commit charge in bytes of a machine with
/// `total` bytes of memory, `free` of them free, whose kernel counted
/// `counted` (the limit, the programs' charge and its part with no
/// memory yet).
pub fn system(total: u64, free: u64, counted: Option<(u64, u64, u64)>) -> (u64, u64) {
    let used = total - free.min(total);
    match counted {
        // (Within the limit, as Windows' is: commits below 4 GiB are
        // counted and not refused, so the sum may pass it.)
        Some((limit, _, untouched)) => (limit, used.saturating_add(untouched).min(limit)),
        None => (total + PAGE_FILE, used),
    }
}

/// `system` of this machine.
pub fn now(total: u64, free: u64) -> (u64, u64) {
    system(total, free, crate::platform::load::commit())
}
