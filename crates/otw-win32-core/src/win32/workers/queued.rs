//! A thread-pool wait's callback between its object's signal and its
//! start (#3021).
//!
//! On Windows the pool queues the callback once the object is signalled,
//! and from then on the wait's own calls know of it:
//! `WaitForThreadpoolWaitCallbacks` waits for it, or with its second
//! argument drops it; `CloseThreadpoolWait` drops it (measured, #2834);
//! `SetThreadpoolWait` leaves it and waits anew.
//!
//! In OTW the signal ends the wait of the wait's thread
//! (`sync::settle`), and the callback began to count only when that
//! thread next had the process's lock. Whatever another thread did
//! meanwhile came first: Qt's QWinEventNotifier, as its registry key is
//! closed (which signals its event), disarms the wait, waits for its
//! callbacks dropping the pending ones, closes it and frees itself, and
//! then the wait's thread called back into the freed object. Shotcut's
//! watchdog process ended so, now and then, on a machine with several
//! CPUs (where the thread wakes in its wait, the handles it began with
//! in hand).
//!
//! So a wait whose thread a signal has released and that has not gone
//! on yet has a callback queued ([`pending`]), and each of those calls
//! says what becomes of it; the thread reads that when it gets there
//! ([`signalled`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{busy, clear_wait, done, handle, is_pool, Kind, DUE_AT, IDLE};
use crate::win32::waits::{is_over, THREAD};
use crate::win32::{ApiContext, GuestMemory};

/// What the wait's calls have said of its queued callback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Queued {
    /// It is not to be made.
    dropped: bool,
    /// It counts as one of the object's callbacks already
    /// (`WaitForThreadpoolWaitCallbacks` waits for it).
    counted: bool,
    /// The wait was set again since: the object in its block is not the
    /// one that queued it.
    set_again: bool,
}

/// Whether the wait `block`'s object was signalled for its thread, which
/// has yet to go on from its wait: stop event, change event, object.
pub(super) fn pending(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> bool {
    // (Over, its thread and stop event are another's.)
    if !is_pool(ctx, memory, block, Kind::PoolWait) || is_over(memory, block) {
        return false;
    }
    let thread = memory.read_u64(block + THREAD).unwrap_or(0) as u32;
    let stop = handle(memory, block, 0);
    crate::win32::sync::released(ctx, thread).is_some_and(|(handles, index)| index == 2 && handles.len() == 3 && handles[0] == stop)
}

fn note(ctx: &ApiContext, block: u32, change: impl FnOnce(&mut Queued)) {
    if let Some(object) = ctx.shared.borrow_mut().timer_queues.pool.objects.get_mut(&block) {
        change(&mut object.queued);
    }
}

fn noted(ctx: &ApiContext, block: u32) -> Option<Queued> {
    ctx.shared.borrow().timer_queues.pool.objects.get(&block).filter(|object| !object.closed).map(|object| object.queued)
}

/// SetThreadpoolWait, before the block has its new object: a callback
/// queued stays, and the wait it came from is over. Whether one was
/// queued (the wait is not waiting any more then).
pub(super) fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> bool {
    let pending = pending(ctx, memory, block);
    if pending {
        note(ctx, block, |queued| queued.set_again = true);
    }
    pending
}

/// WaitForThreadpoolWaitCallbacks: the queued callback is dropped
/// (`cancel`), or waited for as one under way.
pub(super) fn wait_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, cancel: bool) {
    if !pending(ctx, memory, block) {
        return;
    }
    let Some(queued) = noted(ctx, block) else { return };
    if cancel {
        note(ctx, block, |queued| queued.dropped = true);
    } else if !queued.dropped && !queued.counted {
        busy(ctx, memory, block);
        note(ctx, block, |queued| queued.counted = true);
    }
}

/// The wait's thread is back from its wait with its object: whether it
/// calls back. The wait is not set any more, unless it was set again
/// meanwhile. (Closed, its stop event ends the thread at its next look.)
pub(super) fn signalled(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> bool {
    let queued = noted(ctx, block);
    if !queued.is_some_and(|queued| queued.set_again) {
        clear_wait(ctx, memory, block);
        let _ = memory.write_u64(block + DUE_AT, IDLE);
    }
    note(ctx, block, |queued| (queued.dropped, queued.set_again) = (false, false));
    let calls = queued.is_some_and(|queued| !queued.dropped);
    if !calls {
        not_made(ctx, memory, block);
    }
    calls
}

/// The wait's thread is back from its wait with something else, or will
/// not make the call after all: nothing is queued any more, and one
/// counted is counted no longer.
pub(super) fn not_made(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) {
    let counted = {
        let mut shared = ctx.shared.borrow_mut();
        shared.timer_queues.pool.objects.get_mut(&block).is_some_and(|object| std::mem::take(&mut object.queued).counted)
    };
    if counted {
        done(ctx, memory, block);
    }
}

/// The call is made: whether it counts as one of the object's already.
pub(super) fn made(ctx: &ApiContext, block: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    shared.timer_queues.pool.objects.get_mut(&block).is_some_and(|object| std::mem::take(&mut object.queued.counted))
}
