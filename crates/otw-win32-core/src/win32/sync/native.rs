//! NTDLL's waits and thread alerts (#1412), through the one wait of
//! KERNEL32's waits (`wait`): NtWaitForSingleObject,
//! NtWaitForMultipleObjects and NtDelayExecution, alertable or not;
//! NtAlertThread, NtTestAlert and NtQueueApcThread.
//!
//! As measured on Windows (scripts/windows-oracle/apc1412.c, the same for
//! 64-bit and 32-bit programs, Server 2025 and 2022):
//! - An alertable wait with calls queued (QueueUserAPC, NtQueueApcThread,
//!   before or during the wait) makes them all and ends with
//!   STATUS_USER_APC (0xC0, KERNEL32's WAIT_IO_COMPLETION), also when its
//!   object is signalled and with a zero timeout. A wait that is not
//!   alertable leaves them queued.
//! - NtAlertThread's alert ends an alertable NT wait with STATUS_ALERTED
//!   (0x101), before the calls queued (they stay queued) and before a
//!   signalled object. Not alertable, the wait does not see it: the alert
//!   is kept, for the next alertable wait or NtTestAlert. KERNEL32's
//!   alertable waits (WaitForSingleObjectEx, WaitForMultipleObjectsEx,
//!   SleepEx) take the alert and go on waiting; it never reaches their
//!   caller.
//! - NtTestAlert: STATUS_ALERTED if the thread was alerted (the alert
//!   taken, the calls queued left queued); else 0, the calls queued made
//!   on its way out.
//! - NtDelayExecution: STATUS_SUCCESS when its time is up;
//!   STATUS_NO_YIELD_PERFORMED (0x40000024) for an interval of 0 that ran
//!   no other thread (a system time already past: STATUS_SUCCESS).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// STATUS_ALERTED: NtAlertThread ended an alertable NT wait.
pub const STATUS_ALERTED: u32 = 0x101;
/// STATUS_NO_YIELD_PERFORMED: NtDelayExecution of 0 had no other thread to run.
pub const STATUS_NO_YIELD_PERFORMED: u32 = 0x4000_0024;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;

/// An NT wait for `handles` (any or `all`), `timeout` in milliseconds:
/// STATUS_WAIT_0 + index, STATUS_ABANDONED_WAIT_0 + index, STATUS_TIMEOUT,
/// STATUS_USER_APC or STATUS_ALERTED as KERNEL32's waits number them;
/// WAIT_FAILED (u32::MAX) with the last error set for a handle refused.
pub fn wait_objects(ctx: &ApiContext, memory: &mut dyn GuestMemory, handles: Vec<u32>, all: bool, alertable: bool, timeout: u32) -> u32 {
    let spec = Wait { handles, all, alertable, native: true, ..Wait::default() };
    let outcome = wait(ctx, memory, spec, timeout);
    finish(ctx, memory, outcome)
}

/// NtDelayExecution for `timeout` milliseconds: the NTSTATUS. An
/// interval of 0 (`yield_only`) gives the CPU up, as Sleep(0); a system
/// time already past only looks for an alert or calls queued (measured:
/// STATUS_SUCCESS, not STATUS_NO_YIELD_PERFORMED).
pub fn delay(ctx: &ApiContext, memory: &mut dyn GuestMemory, alertable: bool, timeout: u32, yield_only: bool) -> u32 {
    let spec = Wait { alertable, native: true, ..Wait::default() };
    if yield_only {
        // Alerted or calls queued: as any wait. Else Sleep(0)'s yield.
        if alertable {
            let outcome = wait(ctx, memory, spec, 0);
            if matches!(outcome, Outcome::Alerted | Outcome::ThreadAlerted) {
                return finish(ctx, memory, outcome);
            }
        }
        if yield_cpu(ctx, memory) {
            return 0;
        }
        let ran = run_ready_threads(ctx, memory);
        crate::kernel::lock::unlocked(std::thread::yield_now);
        return if ran { 0 } else { STATUS_NO_YIELD_PERFORMED };
    }
    match wait(ctx, memory, spec, timeout) {
        outcome @ (Outcome::Alerted | Outcome::ThreadAlerted) => finish(ctx, memory, outcome),
        // Its time up (or nothing else could ever end it, or the call is
        // made again once the thread is back on a CPU).
        _ => 0,
    }
}

/// The thread a thread handle names (the pseudo handle: the caller).
fn thread_of(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> Option<u32> {
    if handle == 0xFFFF_FFFE {
        return Some(memory.current_thread());
    }
    thread_of_handle(ctx, handle)
}

/// NtAlertThread(thread): its next alertable NT wait ends with
/// STATUS_ALERTED, or the one it is in.
pub fn alert_thread(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> u32 {
    let Some(thread) = thread_of(ctx, memory, handle) else {
        return STATUS_INVALID_HANDLE;
    };
    ctx.shared.borrow_mut().sync.apcs.alert(thread);
    wake_key(ctx, crate::win32::kobj::KEY_APC | u64::from(thread));
    0
}

/// NtQueueApcThread(thread, routine, first, second, third).
pub fn queue_apc(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32, routine: u64, args: [u64; 3]) -> u32 {
    let Some(thread) = thread_of(ctx, memory, handle) else {
        return STATUS_INVALID_HANDLE;
    };
    ctx.shared.borrow_mut().sync.apcs.queue_native(thread, routine, args);
    wake_key(ctx, crate::win32::kobj::KEY_APC | u64::from(thread));
    0
}

/// NtTestAlert(): STATUS_ALERTED if the caller was alerted (taken), else
/// 0; the calls queued to it are made on the way out.
pub fn test_alert(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let thread = memory.current_thread();
    if ctx.shared.borrow_mut().sync.apcs.take_alert(thread) {
        // (The calls stay queued, as on Windows.)
        return STATUS_ALERTED;
    }
    forget_closed_timers(ctx);
    let pending = {
        let shared = ctx.shared.borrow();
        shared.sync.apcs.pending(thread, shared.ticks())
    };
    if pending {
        crate::win32::apc::alerted(ctx, memory, thread);
    }
    0
}
