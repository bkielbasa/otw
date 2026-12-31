//! ReadProcessMemory, WriteProcessMemory and their native forms on the
//! process's own memory (#2299).
//!
//! As measured on Windows Server 2025 and 2022, x64 and x86
//! (scripts/windows-oracle/rpm2299.c, testdata/rpm2299-windows.txt):
//! - A read is all or nothing. A range that touches a reserved, a free, a
//!   no-access or a guard page fails with ERROR_PARTIAL_COPY
//!   (STATUS_PARTIAL_COPY), the count is 0 and the caller's buffer is not
//!   written; the guard stays. So does a read into a buffer that cannot be
//!   written. A whole committed range of any size is read whole.
//! - No bytes asked for succeeds at any address, with the count 0.
//! - A write stops at the first page it cannot write: the count is what
//!   was written before it, with ERROR_PARTIAL_COPY (STATUS_PARTIAL_COPY).
//!   When the first page is the one, WriteProcessMemory fails with
//!   ERROR_NOACCESS and leaves the count alone (ERROR_PARTIAL_COPY and 0
//!   for a guard page); the native form gives the count 0.
//! - A read-only page is one it cannot write. An execute-read page
//!   WriteProcessMemory writes, its protection the same afterwards, and
//!   NtWriteVirtualMemory does not (#2350). (PAGE_EXECUTE was not measured:
//!   taken as execute-read.)
//! - A write that starts at a guard page takes the guard off: the next one
//!   is done.
//! - A source that cannot be read: ERROR_PARTIAL_COPY, count 0.
//!
//! OTW's own writes go past the page protections: they are asked for here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const PAGE_NOACCESS: u32 = 0x01;
const PAGE_READONLY: u32 = 0x02;
const PAGE_EXECUTE: u32 = 0x10;
const PAGE_EXECUTE_READ: u32 = 0x20;
const PAGE_GUARD: u32 = 0x100;
const PAGE: u64 = 0x1000;
/// The most one call copies here (2 GiB).
const MOST: u64 = 0x8000_0000;
const ERROR_PARTIAL_COPY: u32 = 299;
const ERROR_NOACCESS: u32 = 998;
const STATUS_PARTIAL_COPY: u64 = 0x8000_000D;

/// Whether a page of `protect` can be read.
fn reads(protect: u32) -> bool {
    protect & (PAGE_NOACCESS | PAGE_GUARD) == 0
}

/// Whether NtWriteVirtualMemory writes a page of `protect`.
fn native_writes(protect: u32) -> bool {
    reads(protect) && !matches!(protect & 0xFF, PAGE_READONLY | PAGE_EXECUTE | PAGE_EXECUTE_READ)
}

/// Whether WriteProcessMemory does: code too, which debuggers, installers
/// and programs that hook functions write as it is.
fn writes(protect: u32) -> bool {
    reads(protect) && protect & 0xFF != PAGE_READONLY
}

/// The page at `at` is a guard page no more.
fn take_guard_off(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) {
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(48) else { return };
    if let Some(Region { protect, .. }) = region(ctx, memory, at, scratch) {
        let error = ctx.shared.borrow().last_error;
        super::call(ctx, memory, "VirtualProtect", &[at & !(PAGE - 1), PAGE, u64::from(protect & !PAGE_GUARD), u64::from(scratch)]);
        ctx.shared.borrow_mut().last_error = error;
    }
    ctx.shared.borrow_mut().heap.free(scratch);
}

/// How many of the `size` bytes at `address` come before the first page
/// Windows would not copy (a reserved one, one `takes` says no to), as
/// VirtualQuery tells them, and whether that page is a guard page. A
/// page VirtualQuery knows nothing of counts as usable: the copy itself
/// finds out.
fn usable(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64, takes: fn(u32) -> bool) -> (u64, bool) {
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(48) else { return (size, false) };
    let end = address.saturating_add(size);
    let mut at = address;
    let mut guard = false;
    while at < end {
        let Some(Region { end: next, state, protect }) = region(ctx, memory, at, scratch) else {
            at = end;
            break;
        };
        if state == MEM_RESERVE || state == MEM_COMMIT && !takes(protect) {
            guard = state == MEM_COMMIT && protect & PAGE_GUARD != 0;
            break;
        }
        if next <= at {
            at = end;
            break;
        }
        at = next;
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    (at.min(end) - address, guard)
}

/// What VirtualQuery says of the pages at an address: where they end,
/// their state and protection.
struct Region {
    end: u64,
    state: u32,
    protect: u32,
}

/// The region at `at` (`scratch`: 48 bytes of the process's for the
/// answer); None when VirtualQuery has none.
fn region(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, scratch: u32) -> Option<Region> {
    let got = super::call(ctx, memory, "VirtualQuery", &[at, u64::from(scratch), 48]).map_or(0, |outcome| outcome.value);
    if got == 0 {
        return None;
    }
    // MEMORY_BASIC_INFORMATION: BaseAddress, RegionSize, State, Protect.
    let field = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u32(scratch + offset).unwrap_or(0);
    let (base, length, state, protect) = if memory.ptr_size() == 8 {
        let base = memory.read_ptr(scratch).unwrap_or(0);
        let length = memory.read_ptr(scratch + 24).unwrap_or(0);
        (base, length, field(memory, 32), field(memory, 36))
    } else {
        (u64::from(field(memory, 0)), u64::from(field(memory, 12)), field(memory, 16), field(memory, 20))
    };
    Some(Region { end: base.saturating_add(length), state, protect })
}

/// Whether every page of the `size` bytes at `address` is committed and
/// may be used, as VirtualQuery tells them: not one that is free,
/// reserved, no-access or a guard page, nor one past the address space.
/// For a caller that must know before it waits for something to put
/// there (`console_base::unusable`, #2300).
pub(crate) fn committed(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> bool {
    let top = if memory.ptr_size() == 8 { 1 << 47 } else { 1 << 32 };
    let Some(end) = address.checked_add(size).filter(|&end| end <= top) else { return false };
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(48) else { return true };
    let mut at = address;
    while at < end {
        match region(ctx, memory, at, scratch) {
            Some(Region { end: next, state, protect }) if state == MEM_COMMIT && protect & (PAGE_NOACCESS | PAGE_GUARD) == 0 && next > at => at = next,
            _ => break,
        }
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    at >= end
}

/// Write `bytes` at `to` a page at a time: how many were written before
/// the first page that took none.
fn write_pages(memory: &mut dyn GuestMemory, to: u64, bytes: &[u8]) -> u64 {
    let mut written = 0usize;
    while written < bytes.len() {
        let at = to + written as u64;
        let chunk = ((PAGE - at % PAGE) as usize).min(bytes.len() - written);
        if memory.write_bytes_at(at, &bytes[written..written + chunk]).is_none() {
            break;
        }
        written += chunk;
    }
    written as u64
}

/// (process, base, buffer, size, &count) for the process itself, every
/// address whole (#2007): TRUE or FALSE, a status for the native forms.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let native = name.starts_with("Nt");
    let reading = matches!(name, "ReadProcessMemory" | "NtReadVirtualMemory");
    let (from, to) = if reading { (arg(1), arg(2)) } else { (arg(2), arg(1)) };
    let (size, count_at) = (arg(3), arg(4));
    let count = |memory: &mut dyn GuestMemory, count: u64| {
        if count_at != 0 {
            let _ = memory.write_ptr_at(count_at, count);
        }
    };
    let success = if native { 0 } else { 1 };
    let failure = |code: u32| {
        if native {
            STATUS_PARTIAL_COPY
        } else {
            ctx.shared.borrow_mut().last_error = code;
            0
        }
    };
    if size == 0 {
        count(memory, 0);
        return success;
    }
    // The source, whole or not at all.
    // (A size that runs past the address space, or one no range of a
    // process has, is not looked at a page at a time: it fails.)
    let readable = size <= MOST && from.checked_add(size).is_some() && usable(ctx, memory, from, size, reads).0 == size;
    let bytes = if readable { usize::try_from(size).ok().and_then(|size| memory.read_bytes_at(from, size)) } else { None };
    let Some(bytes) = bytes else {
        count(memory, 0);
        return failure(ERROR_PARTIAL_COPY);
    };
    if reading {
        return match memory.write_bytes_at(to, &bytes) {
            Some(()) => {
                count(memory, size);
                success
            }
            None => {
                count(memory, 0);
                failure(ERROR_PARTIAL_COPY)
            }
        };
    }
    let (room, guard) = usable(ctx, memory, to, size, if native { native_writes } else { writes });
    let written = write_pages(memory, to, &bytes[..room as usize]);
    if written == size {
        count(memory, size);
        return success;
    }
    if written == 0 && !native && !guard {
        // (The count stays as it was.)
        return failure(ERROR_NOACCESS);
    }
    if written == 0 && guard {
        take_guard_off(ctx, memory, to);
    }
    count(memory, written);
    failure(ERROR_PARTIAL_COPY)
}

#[cfg(test)]
#[path = "own_memory_tests.rs"]
mod tests;
