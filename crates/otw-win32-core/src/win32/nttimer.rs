//! NTDLL's timer objects (#1894): NtCreateTimer, NtSetTimer, NtQueryTimer
//! and NtCancelTimer, over the waitable timers of `sync` (KERNEL32's
//! CreateWaitableTimer and SetWaitableTimer). The MSYS2 runtime (Git for
//! Windows' bash) times its sleeps, select and signal waits with them;
//! without them `sleep 1` returned at once.
//!
//! What Windows answers is `scripts/windows-oracle/msys1894.c timer`
//! (`testdata/msys1894-windows.txt`; Server 2025 and 2022, x64 and x86
//! alike): a notification timer (type 0) stays signalled once it fired, a
//! synchronization timer (type 1) is reset by the wait it ends, another
//! type is STATUS_INVALID_PARAMETER_4; NtSetTimer and NtCancelTimer give
//! the state before them; a timer that fired stays signalled when it is
//! cancelled; TIMER_BASIC_INFORMATION (16 bytes, class 0 only, any other
//! length STATUS_INFO_LENGTH_MISMATCH) has a positive RemainingTime, at
//! most the due time, while the timer runs, and a negative one beyond the
//! due time otherwise; an event's handle is STATUS_OBJECT_TYPE_MISMATCH,
//! no handle STATUS_INVALID_HANDLE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;
const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_INVALID_PARAMETER_4: u32 = 0xC000_00F2;
/// TIMER_BASIC_INFORMATION: RemainingTime (LARGE_INTEGER), TimerState
/// (BOOLEAN), padded to 16 in both widths.
const BASIC_SIZE: u64 = 16;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtCreateTimer" => 4,
        "NtSetTimer" => 7,
        "NtQueryTimer" => 5,
        "NtCancelTimer" => 2,
        _ => return None,
    })
}

/// Whether `handle` is a timer: Ok, else the status for it.
fn timer(ctx: &ApiContext, handle: u32) -> Result<(bool, Option<u64>), u32> {
    if let Some(state) = crate::win32::sync::timer_state(ctx, handle) {
        return Ok(state);
    }
    Err(if crate::win32::no_handle::is_no_handle(ctx, handle) { STATUS_INVALID_HANDLE } else { STATUS_OBJECT_TYPE_MISMATCH })
}

/// The BOOLEAN state out (`previous`), when the program gave one.
fn write_state(memory: &mut dyn GuestMemory, at: u64, signalled: bool) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &[u8::from(signalled)]);
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    match name {
        // (&handle, access, attributes, type: 0 notification, 1
        // synchronization): CreateWaitableTimer's, named as the other
        // objects are (`ntobject::make`).
        "NtCreateTimer" => {
            let manual = match p(3) {
                0 => 1,
                1 => 0,
                _ => return done(STATUS_INVALID_PARAMETER_4),
            };
            if crate::win32::ntnative::object(memory, arg(2)).1.is_some_and(|name| !name.is_empty()) {
                return done(crate::win32::ntobject::make(ctx, memory, "CreateWaitableTimerW", arg(0), arg(2), &[manual], true));
            }
            // (No name: the MSYS2 runtime's.)
            let inherit = arg(2) != 0 && memory.read_u32_at(arg(2) + 3 * u64::from(memory.ptr_size())).unwrap_or(0) & 2 != 0;
            let handle = crate::win32::sync::create_timer(ctx, manual != 0, None, inherit);
            if handle == 0 {
                return done(0xC000_009A); // STATUS_INSUFFICIENT_RESOURCES
            }
            let _ = memory.write_ptr_at(arg(0), u64::from(handle));
            done(STATUS_SUCCESS)
        }
        // (timer, &due time, APC routine, APC argument, resume, period
        // ms, &previous state): SetWaitableTimer's (the routine's
        // arguments are the same), the state before it out.
        "NtSetTimer" => {
            let before = match timer(ctx, p(0)) {
                Ok((signalled, _)) => signalled,
                Err(status) => return done(status),
            };
            let set = crate::win32::nt::call(ctx, memory, "SetWaitableTimer", &[arg(0), arg(1), u64::from(p(5)), arg(2), arg(3), u64::from(p(4) & 0xFF)]);
            if set.is_none_or(|o| o.value == 0) {
                return done(STATUS_INVALID_HANDLE);
            }
            write_state(memory, arg(6), before);
            done(STATUS_SUCCESS)
        }
        // (timer, &previous state): CancelWaitableTimer's.
        "NtCancelTimer" => {
            let before = match timer(ctx, p(0)) {
                Ok((signalled, _)) => signalled,
                Err(status) => return done(status),
            };
            crate::win32::sync::cancel_timer_routine(ctx, p(0));
            crate::win32::sync::cancel_timer(ctx, p(0));
            write_state(memory, arg(1), before);
            done(STATUS_SUCCESS)
        }
        // (timer, class, buffer, length, &returned).
        "NtQueryTimer" => {
            let (signalled, left) = match timer(ctx, p(0)) {
                Ok(state) => state,
                Err(status) => return done(status),
            };
            if p(1) != 0 {
                return done(STATUS_INVALID_INFO_CLASS);
            }
            if u64::from(p(3)) != BASIC_SIZE {
                return done(STATUS_INFO_LENGTH_MISMATCH);
            }
            // In 100 ns units: what is left while it runs; else negative,
            // as for a timer due when the clock started.
            let remaining = match left {
                Some(ms) => (ms as i64).saturating_mul(10_000),
                None => -(crate::win32::clock::uptime_ms() as i64).saturating_mul(10_000) - 1,
            };
            let mut info = remaining.to_le_bytes().to_vec();
            info.push(u8::from(signalled));
            if memory.write_bytes_at(arg(2), &info).is_none() {
                return done(0xC000_0005); // STATUS_ACCESS_VIOLATION
            }
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), BASIC_SIZE as u32);
            }
            done(STATUS_SUCCESS)
        }
        _ => None,
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "nttimer_tests.rs"]
mod tests;
