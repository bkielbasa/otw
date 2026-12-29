//! NtQueryInformationThread (#1327), as measured on Windows
//! (`scripts/windows-oracle/tid1327.c`, Server 2025 and 2022 alike; kept
//! as `testdata/tid1327-windows-x64.txt` and `-x86.txt`):
//!
//! - ThreadBasicInformation (0), 48 bytes (28 for a 32-bit program):
//!   ExitStatus (STATUS_PENDING while the thread runs, its exit code
//!   after), TebBaseAddress (0 once it ended), ClientId (its process's id
//!   and its own, the ids GetProcessIdOfThread and GetThreadId give),
//!   AffinityMask (the process's, or its own), Priority and BasePriority.
//! - ThreadQuerySetWin32StartAddress (9), pointer-sized: the routine
//!   CreateThread was given; the program's entry point for its first
//!   thread.
//! - ThreadIsIoPending (16), 4 bytes: 0 (OTW finishes every I/O request
//!   before the call that made it returns).
//! - Any other length: STATUS_INFO_LENGTH_MISMATCH, nothing written;
//!   another class: STATUS_INVALID_INFO_CLASS. NULL or a closed handle:
//!   STATUS_INVALID_HANDLE; a process, event or file: STATUS_OBJECT_TYPE_MISMATCH.
//! - Through WOW64 (a 32-bit program) a failed class 0 call still sets
//!   the returned length to 28 and a failed class 9 call to -4; a length
//!   of 0 for class 0 is STATUS_INVALID_PARAMETER there.
//!
//! Not measured: which check comes first when two fail (the length is
//! checked here before the handle). Priority: 6 and 7 on the runner,
//! whose priority class was not printed; OTW's threads run at normal
//! priority, 8.
//!
//! A thread handle without THREAD_QUERY_LIMITED_INFORMATION (class 0) or
//! THREAD_QUERY_INFORMATION (classes 9 and 16): STATUS_ACCESS_DENIED
//! (`access1336.c`, #1336: `sync::access`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

const STATUS_SUCCESS: u32 = 0;
const STATUS_PENDING: u32 = 0x103;
const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;
const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;

const BASIC: u32 = 0;
const START_ADDRESS: u32 = 9;
const IO_PENDING: u32 = 16;

/// NtQueryInformationThread(thread, class, buffer, length, &returned):
/// its status.
pub(super) fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let (class, buffer, returned) = (arg(1), arg(2), arg(4));
    let wide = memory.ptr_size() == 8;
    match answer(ctx, memory, arg(0), class, arg(3)) {
        Ok(bytes) => {
            let _ = memory.write_bytes(buffer, &bytes);
            if returned != 0 {
                let _ = memory.write_u32(returned, bytes.len() as u32);
            }
            STATUS_SUCCESS
        }
        Err(status) => {
            // WOW64's thunk tells the length even of a failed call.
            let told = match class {
                BASIC => Some(28),
                START_ADDRESS => Some(0xFFFF_FFFC),
                _ => None,
            };
            if let (false, Some(told), true) = (wide, told, returned != 0) {
                let _ = memory.write_u32(returned, told);
            }
            status
        }
    }
}

/// What the call writes, or its failure.
fn answer(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, class: u32, length: u32) -> Result<Vec<u8>, u32> {
    let width = memory.ptr_size();
    let wide = width == 8;
    let needed = match class {
        BASIC if wide => 48,
        BASIC => 28,
        START_ADDRESS => width,
        IO_PENDING => 4,
        _ => return Err(STATUS_INVALID_INFO_CLASS),
    };
    if length != needed {
        return Err(if length == 0 && class == BASIC && !wide { STATUS_INVALID_PARAMETER } else { STATUS_INFO_LENGTH_MISMATCH });
    }
    if crate::win32::no_handle::is_no_handle(ctx, handle) {
        return Err(STATUS_INVALID_HANDLE);
    }
    let Some(thread) = crate::win32::sync::thread_of(ctx, memory, handle) else {
        return Err(STATUS_OBJECT_TYPE_MISMATCH);
    };
    // The right each class needs (#1336: `sync::access`).
    use crate::win32::sync::access;
    let right = if class == BASIC { access::THREAD_QUERY_LIMITED_INFORMATION } else { access::THREAD_QUERY_INFORMATION };
    if access::denies(ctx, handle, right) {
        return Err(STATUS_ACCESS_DENIED);
    }
    let ptr = |value: u64| if wide { value.to_le_bytes().to_vec() } else { (value as u32).to_le_bytes().to_vec() };
    Ok(match class {
        BASIC => {
            let (teb, _) = facts(ctx, memory, thread);
            let affinity = crate::win32::procs::affinity::of_thread(ctx, thread.pid, thread.id, wide);
            let mut bytes = thread.exit.unwrap_or(STATUS_PENDING).to_le_bytes().to_vec();
            bytes.resize(width as usize, 0);
            for value in [teb, u64::from(thread.pid), u64::from(thread.id), affinity] {
                bytes.extend(ptr(value));
            }
            // Priority (normal), BasePriority (the increment over it).
            bytes.extend(8i32.to_le_bytes());
            bytes.extend(0i32.to_le_bytes());
            bytes
        }
        START_ADDRESS => ptr(facts(ctx, memory, thread).1),
        _ => vec![0; 4],
    })
}

/// A thread's TEB (0 once it ended) and start address: this process's
/// own, else asked of its process while that runs (`remote`).
fn facts(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: crate::win32::sync::ThreadOf) -> (u64, u64) {
    let me = ctx.shared.borrow().pid;
    let (teb, start) = if thread.pid == me {
        crate::win32::sync::thread_facts(ctx, memory, thread.id)
    } else if thread.exit.is_none() && crate::win32::tid::alive(thread.id) {
        match crate::win32::remote::ask(ctx, memory, thread.pid,crate::win32::remote::Request::Thread { id: thread.id }) {
            Some(crate::win32::remote::Reply::Bytes(bytes)) if bytes.len() == 16 => {
                (u64::from_le_bytes(bytes[..8].try_into().unwrap()), u64::from_le_bytes(bytes[8..].try_into().unwrap()))
            }
            _ => (0, 0),
        }
    } else {
        (0, 0)
    };
    (if thread.exit.is_some() { 0 } else { teb }, start)
}
