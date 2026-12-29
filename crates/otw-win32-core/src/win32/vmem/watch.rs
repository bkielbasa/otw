//! Reservations whose writes are watched: VirtualAlloc with
//! MEM_WRITE_WATCH (#2571). Which pages were written the process's memory
//! knows (`GuestMemory::written_pages`); here are the reservations, for
//! GetWriteWatch and ResetWriteWatch (`smallapi::kernel32_watch`).
//!
//! The bare-metal kernel does not watch writes yet
//! (`GuestMemory::watch_writes` is false there): the allocation is then
//! ERROR_NOT_SUPPORTED, and a garbage collector does without (the .NET
//! runtimes ask for 64 KiB of it first, and collect without a background
//! thread where that fails).

use crate::win32::{ApiContext, GuestMemory};

const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_WRITE_WATCH: u32 = 0x20_0000;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// Whether VirtualAlloc's type `kind` asks for its writes to be watched,
/// or the error: only a reservation can be (and a commitment at no
/// address in a 32-bit process, which makes one).
pub fn asked(kind: u32, address: u64, x64: bool) -> Result<bool, u32> {
    if kind & MEM_WRITE_WATCH == 0 {
        return Ok(false);
    }
    if kind & MEM_RESERVE != 0 || (!x64 && address == 0 && kind & MEM_COMMIT != 0) {
        Ok(true)
    } else {
        Err(ERROR_INVALID_PARAMETER)
    }
}

/// Watch the reservation [start, start + size), just made. The error
/// where the memory cannot be watched: the caller releases it.
pub(super) fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u64, size: u64) -> Result<(), u32> {
    if !memory.watch_writes(start, size) {
        return Err(ERROR_NOT_SUPPORTED);
    }
    ctx.shared.borrow_mut().vmem.watched.insert(start, start + size);
    Ok(())
}

/// The reservation at `start` is released.
pub(super) fn end(ctx: &ApiContext, memory: &mut dyn GuestMemory, start: u64) {
    if ctx.shared.borrow_mut().vmem.watched.remove(&start).is_some() {
        memory.end_watch(start);
    }
}

/// Whether [address, address + size), not empty, is in one reservation
/// that is watched.
pub fn holds(ctx: &ApiContext, address: u64, size: u64) -> bool {
    let shared = ctx.shared.borrow();
    let Some(end) = address.checked_add(size).filter(|_| size != 0) else { return false };
    shared.vmem.watched.range(..=address).next_back().is_some_and(|(_, &last)| end <= last)
}
