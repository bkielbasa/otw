//! KERNEL32's SetThreadIdealProcessor and `_hwrite` (#2229), as Windows
//! answered `conf2229.c` (testdata/conf2229-windows-x64.txt and -x86):
//!
//! - SetThreadIdealProcessor(thread, processor): the thread's previous
//!   ideal processor; MAXIMUM_PROCESSORS (64, a 32-bit program's 32)
//!   asks without changing it. A processor past the system's 64, or a
//!   NULL thread: -1, the last error left as it was (a 32-bit program's
//!   33 is still below the system's 64: 0). OTW runs a thread on no
//!   processor of its choosing, so the ideal one stays 0 and is what it
//!   gives back.
//! - `_hwrite(file, buffer, count)` is `_lwrite` with a LONG count.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

use super::{forward_all, whole_all};

/// The system's processors a thread's ideal one can be (x64's
/// MAXIMUM_PROCESSORS).
const SYSTEM_PROCESSORS: u32 = 64;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SetThreadIdealProcessor" => 2,
        "_hwrite" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    Some(match name {
        "SetThreadIdealProcessor" => {
            if args[0] == 0 || args[1] > SYSTEM_PROCESSORS {
                u32::MAX
            } else {
                0
            }
        }
        "_hwrite" => forward_all(ctx, memory, "KERNEL32.dll", "_lwrite", &whole_all(ctx, args)[..3]),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "kernel32_thread_tests.rs"]
mod tests;
