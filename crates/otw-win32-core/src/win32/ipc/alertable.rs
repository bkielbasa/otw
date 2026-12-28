//! GetOverlappedResultEx's alertable wait (#2493): the user APCs queued to
//! the calling thread (QueueUserAPC, a completion routine, a timer's) end
//! it, as they end WaitForSingleObjectEx's.
//!
//! As measured (`scripts/windows-oracle/pipe2493.c`, Server 2025 and 2022,
//! x86 and x64 alike), with bAlertable TRUE and a time to wait:
//!
//! - APCs queued before the call or while it waits all run, and the call
//!   is FALSE with WAIT_IO_COMPLETION (192) as the last error, its count
//!   untouched: also when the operation is done already or its event set.
//!   Whatever the routine did, the operation itself goes on.
//! - A thread alert (NtAlertThread) alone does not end it.
//!
//! With no time (0), or bAlertable FALSE, and in GetOverlappedResult, the
//! APCs stay queued and the call answers as without them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::apc::WAIT_IO_COMPLETION;

/// Between looks while a ReadFileEx's or WriteFileEx's operation is under
/// way, whose routine would end the wait (milliseconds, as `sync::wait`).
const ROUTINE_LOOK_MS: u32 = 3;

/// Whether `name` with the arguments `a` waits alertably.
fn asked(name: &str, a: &[u64]) -> bool {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    name == "GetOverlappedResultEx" && arg(3) != 0 && arg(4) != 0
}

/// The error the call `name` ends with because the calling thread has APCs
/// to make: they are made on the call's way out. None: it goes on.
pub(super) fn ended(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u32> {
    if !asked(name, a) {
        return None;
    }
    let thread = memory.current_thread();
    // (Completion routines of I/O that ended meanwhile, #1530.)
    crate::win32::io_routines::look(ctx, &mut *memory);
    // (An alert is used up, as by KERNEL32's other alertable waits, #1412.)
    ctx.shared.borrow_mut().sync.apcs.take_alert(thread);
    if !sync::apc_pending(ctx, thread) {
        return None;
    }
    woken::forget(ctx, memory);
    woken::result_over(ctx, memory, a.get(1).copied().unwrap_or(0));
    crate::win32::apc::alerted_with_error(ctx, memory, thread, WAIT_IO_COMPLETION);
    Some(WAIT_IO_COMPLETION)
}

/// The calling thread, whose operation is still under way, comes off the
/// CPU until `until`, an APC to make if the call is alertable, or `left`
/// milliseconds are over; true when it came off.
pub(super) fn off_cpu(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], until: woken::Until, left: u32) -> bool {
    let alertable = asked(name, a);
    let ms = left.min(if alertable && crate::win32::io_routines::busy(ctx) { ROUTINE_LOOK_MS } else { woken::FALLBACK_MS });
    woken::off_cpu_as(ctx, memory, until, ms, alertable)
}

/// The same for a thread that cannot come off the CPU: it waits where it
/// is, for a change since `since`, `event`, and, for a socket's operation,
/// activity after `sockets`. False when its process ends.
#[allow(clippy::too_many_arguments)]
pub(super) fn wait_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], pipe: bool, event: u32, (since, sockets): (u64, Option<u64>), left: u32) -> bool {
    if !asked(name, a) {
        return if pipe {
            woken::wait_here(ctx, memory, woken::Until::Change { since }, left)
        } else {
            woken::sleep_here(ctx, memory, &[kobj::KEY_HANDLE | u64::from(event)], since, sockets)
        };
    }
    if sync::ending(ctx, memory) {
        return false;
    }
    if !sync::run_ready_threads(ctx, memory) {
        let thread = memory.current_thread();
        // (A timer's routine comes due by time alone.)
        let due = {
            let shared = ctx.shared.borrow();
            shared.sync.apcs.next_due(thread).map(|at| at.saturating_sub(shared.ticks()))
        };
        let routines = crate::win32::io_routines::busy(ctx).then_some(u64::from(ROUTINE_LOOK_MS));
        let limit = [(left != u32::MAX).then_some(u64::from(left)), due, routines].into_iter().flatten().min();
        sync::wait_in_place(ctx, memory, &[kobj::KEY_APC | u64::from(thread), kobj::KEY_HANDLE | u64::from(event)], Some(since), sockets, limit);
    }
    !sync::ending(ctx, memory)
}

#[cfg(test)]
#[path = "alertable_tests.rs"]
mod tests;
