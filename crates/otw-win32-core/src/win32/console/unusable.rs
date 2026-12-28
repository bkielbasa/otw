//! A read of the console's input into memory that is not there (#2300).
//!
//! As measured on Windows Server 2025 and 2022, x64 and x86
//! (scripts/windows-oracle/hang2300.c, testdata/hang2300-windows.txt,
//! `conread`): ReadFile of the console's input for more bytes than the
//! buffer's memory has (0xFFFFFF80 into a small one), or into no buffer
//! at all, does not wait for input: it fails at once with ERROR_NOACCESS
//! and the count 0. ReadConsoleA of that many characters fails the same
//! way and leaves the count as it was.
//!
//! ReadFile of it for no bytes does not wait either: it fails with error
//! 35, a number with no name, and the count 0, on both systems (#2350).
//! ReadConsole for none was not measured and waits as it did.
//!
//! Here the memory is looked at only for a read of a megabyte or more
//! (and for no buffer): the shorter ones go on as they did.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_NOACCESS: u32 = 998;
pub(super) const ERROR_INVALID_FUNCTION: u32 = 1;
/// What a ReadFile of the console's input for no bytes fails with.
const NO_BYTES: u32 = 35;
/// The shortest read whose buffer is looked at.
const LARGE: u64 = 0x10_0000;

/// A file call on a console handle fails with `error`: the count at
/// `count` (0: none) is 0. FALSE.
pub(super) fn fails(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: u64, error: u32) -> u64 {
    if count != 0 {
        let _ = memory.write_u32_at(count, 0);
    }
    ctx.shared.borrow_mut().last_error = error;
    0
}

/// Whether ReadFile, ReadConsoleA or ReadConsoleW (`name`) of the
/// console's input, with the call's arguments `a` (handle, buffer, bytes
/// or characters, &count), is refused for its buffer: then the last error
/// and ReadFile's count are set, and the call answers FALSE.
pub(super) fn refused(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> bool {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (buffer, asked) = (arg(1), arg(2) & 0xFFFF_FFFF);
    let size = if name == "ReadConsoleW" { asked * 2 } else { asked };
    let file = name == "ReadFile";
    let bad = match (buffer, size) {
        (_, 0) if file => {
            fails(ctx, memory, arg(3), NO_BYTES);
            return true;
        }
        (_, 0) => false,
        (0, _) => file,
        _ => size >= LARGE && !crate::win32::nt::own_memory::committed(ctx, memory, buffer, size),
    };
    if !bad {
        return false;
    }
    if file && arg(3) != 0 {
        let _ = memory.write_u32_at(arg(3), 0);
    }
    ctx.shared.borrow_mut().last_error = ERROR_NOACCESS;
    true
}

#[cfg(test)]
#[path = "unusable_tests.rs"]
mod tests;
