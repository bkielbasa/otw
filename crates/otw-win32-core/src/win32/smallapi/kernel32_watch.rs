//! GetWriteWatch and ResetWriteWatch, which pages of a range were written
//! (#2260, #2571): of memory reserved with MEM_WRITE_WATCH
//! (`vmem::watch`), a whole number of pages of one reservation. What
//! counts as written is `otw_kernel::write_watch`'s.
//!
//! What Windows checks, and in which order (windows-oracle `watch2571.c`,
//! run 52416710401, and `kern2260.c`, section `watch`): the flags, the
//! count (0 is ERROR_INVALID_PARAMETER), then that the array, the count
//! and the granularity can be written (ERROR_NOACCESS), then the range.
//! An error is 0xFFFFFFFF and leaves the count and the granularity as they
//! were. Asking whether the array can be written writes it, so an array in
//! watched memory is itself reported.
//!
//! Where OTW differs: Windows asks this of every buffer a program hands
//! it, so all of a ReadFile's buffer counts as written, also past the end
//! of the file; here the bytes written do. And a page first touched by
//! the system's read of it (WriteFile from it) counts for nothing here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{set_error, whole};
use crate::kernel::memory::GuestMemoryAt;
use crate::win32::{vmem, ApiContext, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOACCESS: u32 = 998;
const WRITE_WATCH_FLAG_RESET: u64 = 1;
const PAGE: u64 = 0x1000;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        // (flags, address, size, addresses, count, granularity)
        "GetWriteWatch" => 6,
        "ResetWriteWatch" => 2,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let done = if name == "GetWriteWatch" {
        written(ctx, memory, args)
    } else {
        reset(ctx, memory, whole(ctx, args, 0), whole(ctx, args, 1))
    };
    Some(match done {
        Ok(()) => 0,
        Err(error) => {
            set_error(ctx, error);
            u32::MAX
        }
    })
}

/// The bytes at `va` can be written: a byte of each page is, as it was.
fn writable(memory: &mut dyn GuestMemory, va: u64, size: u64) -> Option<()> {
    let end = va.checked_add(size).filter(|_| va != 0)?;
    let mut at = va;
    while at < end {
        let byte = memory.read_bytes_at(at, 1)?;
        memory.write_bytes_at(at, &byte)?;
        at = (at & !(PAGE - 1)) + PAGE;
    }
    Some(())
}

fn written(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Result<(), u32> {
    let arg = |i: usize| whole(ctx, args, i);
    let (address, size, array, count, granularity) = (arg(1), arg(2), arg(3), arg(4), arg(5));
    let flags = u64::from(args.first().copied().unwrap_or(0));
    if flags & !WRITE_WATCH_FLAG_RESET != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let width = u64::from(memory.ptr_size());
    let most = if count == 0 { None } else { memory.read_ptr_at(count) }.ok_or(ERROR_NOACCESS)?;
    if most == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // (No more pages than the range has can be reported.)
    let most = most.min(size.div_ceil(PAGE) + 1);
    for (at, bytes) in [(array, most * width), (count, width), (granularity, 4)] {
        writable(memory, at, bytes).ok_or(ERROR_NOACCESS)?;
    }
    if !vmem::watch::holds(ctx, address, size) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let pages = memory.written_pages(address, size, usize::try_from(most).unwrap_or(usize::MAX), flags != 0);
    let bytes: Vec<u8> = pages.iter().flat_map(|page| page.to_le_bytes().into_iter().take(width as usize)).collect();
    memory.write_bytes_at(array, &bytes).ok_or(ERROR_NOACCESS)?;
    memory.write_ptr_at(count, pages.len() as u64).ok_or(ERROR_NOACCESS)?;
    memory.write_u32_at(granularity, PAGE as u32).ok_or(ERROR_NOACCESS)
}

fn reset(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> Result<(), u32> {
    if !vmem::watch::holds(ctx, address, size) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    memory.written_pages(address, size, usize::MAX, true);
    Ok(())
}

#[cfg(test)]
#[path = "kernel32_watch_tests.rs"]
mod tests;
