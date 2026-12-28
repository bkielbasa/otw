//! GetWriteWatch and ResetWriteWatch, which pages of a range were written
//! (#2260). OTW does not watch writes yet: VirtualAlloc with
//! MEM_WRITE_WATCH is ERROR_NOT_SUPPORTED ([`refused`]), which is what a
//! garbage collector asks first (the .NET runtimes and the Boehm
//! collector allocate a page with it, and do without the watch when that
//! fails). So no range here is a watched one, and the two answer what
//! Windows does for one that is not (`kern2260.c`, section `watch`):
//! 0xFFFFFFFF and ERROR_INVALID_PARAMETER, the count and the granularity
//! as they were; ERROR_NOACCESS where there is nothing to write to.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{set_error, whole};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOACCESS: u32 = 998;
const MEM_RESERVE: u32 = 0x2000;
const MEM_COMMIT: u32 = 0x1000;
const MEM_WRITE_WATCH: u32 = 0x20_0000;

/// VirtualAlloc's error for an allocation of type `kind` that asks for
/// its writes to be watched; None for one that does not. (One that
/// reserves nothing is wrong on Windows too, but for a commitment in a
/// 32-bit process.)
pub fn refused(kind: u32, x64: bool) -> Option<u32> {
    let reserves = kind & MEM_RESERVE != 0 || (!x64 && kind & MEM_COMMIT != 0);
    (kind & MEM_WRITE_WATCH != 0).then_some(if reserves { ERROR_NOT_SUPPORTED } else { ERROR_INVALID_PARAMETER })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        // (flags, address, size, addresses, count, granularity)
        "GetWriteWatch" => 6,
        "ResetWriteWatch" => 2,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, _memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let nowhere = name == "GetWriteWatch" && (3..6).any(|i| whole(ctx, args, i) == 0);
    set_error(ctx, if nowhere { ERROR_NOACCESS } else { ERROR_INVALID_PARAMETER });
    Some(u32::MAX)
}

#[cfg(test)]
#[path = "kernel32_watch_tests.rs"]
mod tests;
