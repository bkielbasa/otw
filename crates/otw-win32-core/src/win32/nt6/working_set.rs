//! KERNEL32's SetProcessWorkingSetSizeEx, GetProcessWorkingSetSize and
//! GetProcessWorkingSetSizeEx (#1906: qBittorrent sets its working set's
//! limits at start). OTW does not trim a process's pages; it keeps the
//! limits a program set, as Windows reports them back.
//!
//! As measured on Windows (`api1906.c`, `ws-*` and `r2` `ws-r2-*`,
//! Server 2025 and 2022, x86 and x64):
//!
//! - A process starts with 204800 and 1413120 bytes and flags
//!   QUOTA_LIMITS_HARDWS_MIN_DISABLE | MAX_DISABLE (10).
//! - (-1, -1) empties the working set and changes neither the limits
//!   nor the flags, whatever the flags asked. Otherwise -1 for the
//!   minimum, 0 for either, or a maximum below the minimum is
//!   ERROR_INVALID_PARAMETER; a minimum under 20 pages is taken as 20
//!   pages; -1 for the maximum alone is the end of the user address
//!   space (0x7FFFFFFF0000 in a 64-bit process, 0xFFFFFFFF in a 32-bit
//!   one).
//! - The flags: MIN_ENABLE 1, MIN_DISABLE 2, MAX_ENABLE 4, MAX_DISABLE 8;
//!   enabling and disabling the same limit, or another bit, is
//!   ERROR_INVALID_PARAMETER; one given replaces its limit's other one,
//!   0 leaves them.
//! - NULL or a handle that is no process is ERROR_INVALID_HANDLE. A
//!   success leaves the last error alone. A child's limits are its own
//!   (the defaults).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, own_process};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;

const MIN_ENABLE: u32 = 1;
const MIN_DISABLE: u32 = 2;
const MAX_ENABLE: u32 = 4;
const MAX_DISABLE: u32 = 8;

/// A process's working-set limits: minimum, maximum (bytes), flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub min: u64,
    pub max: u64,
    pub flags: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { min: 204_800, max: 1_413_120, flags: MIN_DISABLE | MAX_DISABLE }
    }
}

const PAGE: u64 = 4096;

/// The limits SetProcessWorkingSetSizeEx(min, max, flags) leaves, or its
/// error. `wide`: a 64-bit process (whose SIZE_T -1 is 64 bits).
pub fn set_limits(now: Limits, min: u64, max: u64, flags: u32, wide: bool) -> Result<Limits, u32> {
    let all = if wide { u64::MAX } else { u64::from(u32::MAX) };
    if flags & !(MIN_ENABLE | MIN_DISABLE | MAX_ENABLE | MAX_DISABLE) != 0
        || flags & (MIN_ENABLE | MIN_DISABLE) == MIN_ENABLE | MIN_DISABLE
        || flags & (MAX_ENABLE | MAX_DISABLE) == MAX_ENABLE | MAX_DISABLE
    {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if min == all && max == all {
        return Ok(now);
    }
    if min == all || min == 0 || max == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let min = min.max(20 * PAGE);
    let max = if max == all { if wide { 0x7FFF_FFFF_0000 } else { all } } else { max };
    if max < min {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut flags_now = now.flags;
    if flags & (MIN_ENABLE | MIN_DISABLE) != 0 {
        flags_now = flags_now & !(MIN_ENABLE | MIN_DISABLE) | flags & (MIN_ENABLE | MIN_DISABLE);
    }
    if flags & (MAX_ENABLE | MAX_DISABLE) != 0 {
        flags_now = flags_now & !(MAX_ENABLE | MAX_DISABLE) | flags & (MAX_ENABLE | MAX_DISABLE);
    }
    Ok(Limits { min, max, flags: flags_now })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SetProcessWorkingSetSizeEx" | "GetProcessWorkingSetSizeEx" => 4,
        "GetProcessWorkingSetSize" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if arg_count(name).is_none() {
        return None;
    }
    let own = match own_process(ctx, a[0]) {
        Some(own) if a[0] != 0 => own,
        _ => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
    };
    let now = if own { ctx.shared.borrow().nt6.working_set.unwrap_or_default() } else { Limits::default() };
    Some(match name {
        // (process, minimum, maximum, flags)
        "SetProcessWorkingSetSizeEx" => match set_limits(now, a[1], a[2], a[3] as u32, memory.ptr_size() == 8) {
            Ok(limits) => {
                if own {
                    ctx.shared.borrow_mut().nt6.working_set = Some(limits);
                }
                1
            }
            Err(code) => fail(ctx, code),
        },
        // (process, &minimum, &maximum[, &flags])
        _ => {
            let _ = memory.write_ptr(a[1] as u32, now.min);
            let _ = memory.write_ptr(a[2] as u32, now.max);
            if name.ends_with("Ex") {
                let _ = memory.write_u32(a[3] as u32, now.flags);
            }
            1
        }
    })
}

#[cfg(test)]
#[path = "working_set_tests.rs"]
mod tests;
