//! NTDLL's NtQueryEvent (#2210): the MSYS2 runtime's bash, started by
//! mintty on a pseudo terminal, asks whether its pty's events are set;
//! without it bash stopped at once.
//!
//! What Windows answers is `scripts/windows-oracle/ntevent2210.c`
//! (`testdata/ntevent2210-windows.txt`; Server 2025 and 2022, x64 and
//! x86 alike): EventBasicInformation (class 0) is EventType (0 a
//! manual-reset, notification event, 1 an auto-reset, synchronization
//! one) and EventState (1 set, 0 not), 8 bytes; the query resets
//! nothing. Another length is STATUS_INFO_LENGTH_MISMATCH, another class
//! STATUS_INVALID_INFO_CLASS, the return length may be NULL; a mutex's
//! handle is STATUS_OBJECT_TYPE_MISMATCH, no handle STATUS_INVALID_HANDLE,
//! one opened without EVENT_QUERY_STATE STATUS_ACCESS_DENIED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;
const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const EVENT_QUERY_STATE: u32 = 0x0001;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
/// EVENT_BASIC_INFORMATION: EventType, EventState.
const BASIC_SIZE: u32 = 8;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtQueryEvent" => 5,
        // (NtQueryMutant and NtQuerySemaphore, #2370: asked here too.)
        _ => return crate::win32::ntmutant::arg_count(name),
    })
}

/// NtQueryEvent's status for `handle` asked for `class` into `length`
/// bytes, and the information when it is STATUS_SUCCESS.
pub fn query(ctx: &ApiContext, handle: u32, class: u32, length: u32) -> (u32, Option<[u8; 8]>) {
    let Some((manual, signalled)) = crate::win32::sync::event_state(&ctx.shared.borrow().sync, handle) else {
        let status = if crate::win32::no_handle::is_no_handle(ctx, handle) { STATUS_INVALID_HANDLE } else { STATUS_OBJECT_TYPE_MISMATCH };
        return (status, None);
    };
    // A handle without EVENT_QUERY_STATE. (A duplicate's access is kept;
    // OpenEvent's is not yet.)
    if crate::win32::sync::access::denies(ctx, handle, EVENT_QUERY_STATE) {
        return (STATUS_ACCESS_DENIED, None);
    }
    if class != 0 {
        return (STATUS_INVALID_INFO_CLASS, None);
    }
    if length != BASIC_SIZE {
        return (STATUS_INFO_LENGTH_MISMATCH, None);
    }
    let mut info = [0u8; 8];
    info[..4].copy_from_slice(&u32::from(!manual).to_le_bytes());
    info[4..].copy_from_slice(&u32::from(signalled).to_le_bytes());
    (STATUS_SUCCESS, Some(info))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if name != "NtQueryEvent" {
        return crate::win32::ntmutant::call(ctx, memory, name, a);
    }
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    // (event, class, buffer, length, &returned)
    let (mut status, info) = query(ctx, arg(0) as u32, arg(1) as u32, arg(3) as u32);
    if let Some(info) = info {
        if memory.write_bytes_at(arg(2), &info).is_none() {
            status = STATUS_ACCESS_VIOLATION;
        } else if arg(4) != 0 {
            let _ = memory.write_u32_at(arg(4), BASIC_SIZE);
        }
    }
    Some(ApiOutcome::wide(u64::from(status), count))
}

#[cfg(all(test, feature = "std"))]
#[path = "ntevent_tests.rs"]
mod tests;
