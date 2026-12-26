//! NTDLL's NtQueryMutant and NtQuerySemaphore (#2370): the Cygwin and
//! MSYS2 runtime asks a mutex who owns it, .NET and Chromium's sandbox a
//! semaphore its count. OTW had neither call.
//!
//! As measured on Windows (`scripts/windows-oracle/obj2369.c`, Server
//! 2025 and 2022 alike; kept as `testdata/obj2369-query-windows.txt`):
//!
//! - NtQueryMutant, MutantBasicInformation (class 0, 8 bytes):
//!   CurrentCount (1 free, 0 owned once, -1 twice, …), OwnedByCaller (1
//!   for the owning thread only) and AbandonedState (1 once its owner
//!   ended holding it: free then, count 1; 0 again when it is taken).
//!   MutantOwnerInformation (class 1, two pointers): the owner's process
//!   and thread ids, zeros when it has none.
//! - NtQuerySemaphore, SemaphoreBasicInformation (class 0, 8 bytes):
//!   CurrentCount and MaximumCount; it has no other class.
//! - In this order: another class STATUS_INVALID_INFO_CLASS; another
//!   length STATUS_INFO_LENGTH_MISMATCH; no handle STATUS_INVALID_HANDLE,
//!   another kind's STATUS_OBJECT_TYPE_MISMATCH; a handle without the
//!   right 1 (MUTANT_QUERY_STATE, SEMAPHORE_QUERY_STATE)
//!   STATUS_ACCESS_DENIED; no buffer STATUS_ACCESS_VIOLATION. The
//!   returned length is written with the answer only, and may be NULL.
//! - A 32-bit program (under WOW64) whose class 1 query fails
//!   (STATUS_INFO_LENGTH_MISMATCH and STATUS_ACCESS_DENIED were the ones
//!   asked) has 0xFFFFFFF8 written to the returned length.
//! - NtReleaseMutant writes the count as it was before the release, and
//!   nothing when it fails (STATUS_MUTANT_NOT_OWNED).
//!
//! The two bytes after AbandonedState were not looked at: zeros here.
//!
//! The calls are reached through `ntevent` (NtQueryEvent's module, which
//! `nt` asks already).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::sync::ObjectKind;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;
const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
/// MUTANT_QUERY_STATE, SEMAPHORE_QUERY_STATE.
const QUERY_STATE: u32 = 0x1;
/// MUTANT_BASIC_INFORMATION, SEMAPHORE_BASIC_INFORMATION.
const BASIC_SIZE: u32 = 8;
/// What a 32-bit program's failed MutantOwnerInformation query leaves in
/// the returned length.
const WOW64_OWNER_LENGTH: u32 = 0xFFFF_FFF8;

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "NtQueryMutant" | "NtQuerySemaphore").then_some(5)
}

/// CurrentCount of a mutex held `count` times.
pub fn current_count(count: u32) -> i32 {
    1i32.wrapping_sub(count as i32)
}

/// The status of a query of `kind`'s `class` into `length` bytes through
/// `handle`, before the answer: Ok(the answer's size).
fn asked(ctx: &ApiContext, kind: ObjectKind, handle: u32, class: u32, length: u32, ptr: u32) -> Result<u32, u32> {
    let size = match (kind, class) {
        (_, 0) => BASIC_SIZE,
        (ObjectKind::Mutex, 1) => 2 * ptr,
        _ => return Err(STATUS_INVALID_INFO_CLASS),
    };
    if length != size {
        return Err(STATUS_INFO_LENGTH_MISMATCH);
    }
    let me = ctx.shared.borrow().pid;
    let found = crate::win32::sync::object_kind(ctx, handle).or_else(|| crate::win32::kobj::with(|k| k.sync_kind(me, handle)));
    if found != Some(kind) {
        return Err(if found.is_none() && crate::win32::no_handle::is_no_handle(ctx, handle) { STATUS_INVALID_HANDLE } else { STATUS_OBJECT_TYPE_MISMATCH });
    }
    if crate::win32::sync::access::denies(ctx, handle, QUERY_STATE) {
        return Err(STATUS_ACCESS_DENIED);
    }
    Ok(size)
}

/// The answer for the mutex or semaphore `handle`, asked by `thread`.
fn answer(ctx: &ApiContext, kind: ObjectKind, handle: u32, class: u32, thread: u32, ptr: u32) -> Option<Vec<u8>> {
    if kind == ObjectKind::Semaphore {
        let (count, maximum) = crate::win32::sync::semaphore_state(ctx, handle)?;
        return Some([count.to_le_bytes(), maximum.to_le_bytes()].concat());
    }
    let mutex = crate::win32::sync::mutex_state(ctx, handle)?;
    if class == 1 {
        let id = |value: u32| u64::from(value).to_le_bytes()[..ptr as usize].to_vec();
        return Some([id(mutex.owner_pid), id(mutex.owner)].concat());
    }
    let owned = mutex.owner != 0 && mutex.owner == thread && mutex.owner_pid == ctx.shared.borrow().pid;
    let mut info = current_count(mutex.count).to_le_bytes().to_vec();
    info.extend_from_slice(&[u8::from(owned), u8::from(mutex.abandoned), 0, 0]);
    Some(info)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    // (handle, class, buffer, length, &returned)
    let kind = if name == "NtQueryMutant" { ObjectKind::Mutex } else { ObjectKind::Semaphore };
    let (handle, class, buffer, returned) = (arg(0) as u32, arg(1) as u32, arg(2), arg(4));
    let ptr = memory.ptr_size();
    let thread = memory.current_thread();
    let status = match asked(ctx, kind, handle, class, arg(3) as u32, ptr) {
        Ok(size) => match answer(ctx, kind, handle, class, thread, ptr) {
            Some(info) if buffer != 0 && memory.write_bytes_at(buffer, &info).is_some() => {
                if returned != 0 {
                    let _ = memory.write_u32_at(returned, size);
                }
                STATUS_SUCCESS
            }
            Some(_) => STATUS_ACCESS_VIOLATION,
            None => STATUS_OBJECT_TYPE_MISMATCH,
        },
        Err(status) => status,
    };
    if status != STATUS_SUCCESS && kind == ObjectKind::Mutex && class == 1 && ptr == 4 && returned != 0 {
        let _ = memory.write_u32_at(returned, WOW64_OWNER_LENGTH);
    }
    Some(ApiOutcome::wide(u64::from(status), count))
}

#[cfg(all(test, feature = "std"))]
#[path = "ntmutant_tests.rs"]
mod tests;
