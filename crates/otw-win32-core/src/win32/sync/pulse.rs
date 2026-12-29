//! PulseEvent (#2536): it releases the threads that wait for the event at
//! that moment, all of them or, for an auto-reset event, one, and leaves
//! it unset.
//!
//! OTW set the event, woke the waiters and unset it again before any had
//! looked: a thread asleep on a CPU of its own found it unset and slept
//! on. A waiter's own look comes too late whatever the pulse leaves in
//! the event, so the pulse decides which waits it ends, and leaves each
//! its result, as every call that signals an object does (`settle`).
//!
//! As measured on Windows (`scripts/windows-oracle/notes/pulse2536.md`):
//!
//! - the waits are gone through in the order they began;
//! - what was signalled before the pulse ended its waits before it: a
//!   wait for any of two events, the other one set just before, ends for
//!   that one, and the pulse is the next waiter's;
//! - a wait for all is never ended by a pulse, though everything else it
//!   waits for is signalled: the pulse passes it over;
//! - so it does a suspended thread, and an alertable wait with a call
//!   queued.
//!
//! An event shared with other processes is pulsed in `kobj::waiting`, for
//! the waits of all of them in the one order they began.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj;

/// PulseEvent(`event`), an event of the process's own or a shared one.
pub(super) fn pulse(ctx: &ApiContext, event: u32) {
    if object_kind(ctx, event) != Some(ObjectKind::Event) {
        return;
    }
    let shared_with = ctx.shared.borrow().sync.shared.get(&event).copied();
    if let Some(pid) = shared_with {
        kobj::with(|k| k.pulse(pid, event));
        return;
    }
    let mut waits = settle::under_way(ctx, event);
    if !waits.is_empty() {
        let mut shared = ctx.shared.borrow_mut();
        shared.sync.now = shared.ticks();
    }
    // (Over already for what no call signalled, a timer that came due.)
    waits.retain(|(thread, wait)| !settle::passed_over(ctx, *thread, wait) && !settle::settle(ctx, *thread, wait));
    let (pid, manual) = {
        let mut shared = ctx.shared.borrow_mut();
        let pid = shared.pid;
        let Some(Object::Event { manual, signaled }) = shared.sync.objects.get_mut(&event) else { return };
        *signaled = false;
        (pid, *manual)
    };
    for (thread, wait) in &waits {
        let Some(index) = wait.handles.iter().position(|&handle| handle == event) else { continue };
        // (Another process may just have ended it with an object they
        // share.)
        if wait.shared.as_ref().is_some_and(|shared| kobj::waiting::leave(shared).is_some()) {
            continue;
        }
        settle::end(ctx, *thread, (index as u32, false));
        ctx.shared.borrow_mut().sync.pulsed = true;
        kobj::wake(pid, kobj::KEY_THREAD | u64::from(*thread));
        if !manual {
            break;
        }
    }
}

#[cfg(test)]
#[path = "pulse_tests.rs"]
mod tests;
