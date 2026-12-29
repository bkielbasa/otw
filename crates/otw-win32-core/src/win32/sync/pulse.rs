//! PulseEvent (#2536): it releases the threads that wait for the event at
//! that moment, all of them or, for an auto-reset event, one, and leaves
//! it unset.
//!
//! OTW set the event, woke the waiters and unset it again before any had
//! looked: a thread asleep on a CPU of its own found it unset and slept
//! on. A waiter's own look comes too late whatever the pulse leaves in
//! the event, so the pulse decides which waits it ends, and leaves each
//! its result ([`Active::pulsed`], [`Wait::pulsed`]).
//!
//! As measured on Windows (`scripts/windows-oracle/notes/pulse2536.md`):
//!
//! - the waits are gone through in the order they began;
//! - what was signalled before the pulse ended its waits before it: a
//!   wait for any of two events, the other one set just before, ends for
//!   that one, and the pulse is the next waiter's. OTW's waiters have not
//!   looked yet then, so the pulse first ends what is over ([`settle`]);
//! - a wait for all is never ended by a pulse, though everything else it
//!   waits for is signalled: the pulse passes it over;
//! - so it does a suspended thread, and an alertable wait with a call
//!   queued.
//!
//! The waits of other processes on an event they share cannot be decided
//! here (their locks are not held): `kobj::pulses` tells them. The
//! process's own come first, where Windows has one order for all.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj;

/// The wait a thread is in now, as a pulse looks at it.
#[derive(Debug)]
pub(super) struct Active {
    pub(super) handles: Vec<u32>,
    all: bool,
    messages: bool,
    asked: Option<asked::Asked>,
    alertable: bool,
    began: u64,
    /// The wait is over, by a pulse: the index of what ended it, and
    /// whether that was an abandoned mutex.
    pulsed: Option<(u32, bool)>,
}

/// `thread` is in `wait` from now on (its handles are held meanwhile,
/// #305).
pub(super) fn enter(sync: &mut SyncState, thread: u32, wait: &mut Wait) {
    sync.waits_begun += 1;
    wait.began = sync.waits_begun;
    let Wait { all, messages, asked, alertable, began, .. } = *wait;
    sync.active.insert(thread, Active { handles: wait.handles.clone(), all, messages, asked, alertable, began, pulsed: None });
}

/// `wait` of `thread` is a new one, or `previous` made again: that one
/// waited all along, also for a pulse.
pub(super) fn goes_on(sync: &mut SyncState, thread: u32, wait: &mut Wait, previous: Option<&Wait>) {
    let Some(previous) = previous else {
        wait.pulses_seen = kobj::pulses::made();
        return;
    };
    (wait.began, wait.pulses_seen, wait.pulsed) = (previous.began, previous.pulses_seen, previous.pulsed);
    if let Some(active) = sync.active.get_mut(&thread) {
        (active.began, active.pulsed) = (wait.began, wait.pulsed);
    }
}

/// `thread` comes off the CPU in `wait`, with what a pulse left it.
pub(super) fn comes_off(sync: &mut SyncState, thread: u32, mut wait: Wait) {
    if sync.pulsed {
        wait.pulsed = wait.pulsed.or_else(|| sync.active.get(&thread).and_then(|active| active.pulsed));
    }
    sync.waits.insert(thread, wait);
}

/// What a pulse made since `thread`'s `wait` began ended it with: the
/// index, and whether that is a mutex that was abandoned. `take`: the wait
/// ends now (else it is only looked at).
pub(super) fn ended(ctx: &ApiContext, thread: u32, wait: &Wait, take: bool) -> Option<(u32, bool)> {
    let shared = ctx.shared.borrow();
    let sync = &shared.sync;
    if sync.pulsed {
        let pulsed = wait.pulsed.or_else(|| sync.active.get(&thread).and_then(|active| active.pulsed));
        if pulsed.is_some() {
            return pulsed;
        }
    }
    if wait.pulses_seen == kobj::pulses::made() || !by_pulse(wait) {
        return None;
    }
    let events: Vec<(u32, u32, u32)> = (0u32..).zip(&wait.handles).filter_map(|(index, &handle)| sync.shared.get(&handle).map(|&pid| (index, pid, handle))).collect();
    if events.is_empty() {
        return None;
    }
    kobj::with(|k| events.iter().find(|&&(_, pid, handle)| k.pulsed_for(pid, handle, wait.pulses_seen, take)).map(|&(index, ..)| (index, false)))
}

/// Whether a pulse can end `wait`: not one for all of several things.
fn by_pulse(wait: &Wait) -> bool {
    !wait.all || (wait.handles.len() == 1 && !wait.needs_both())
}

/// The process's waits on objects that are under way and not known to be
/// over, on a CPU, off it or on the way back to it, in the order they
/// began.
fn under_way(ctx: &ApiContext) -> Vec<(u32, Wait)> {
    let mut found: Vec<(u32, Wait)> = {
        let shared = ctx.shared.borrow();
        let sync = &shared.sync;
        let off = sync.waits.iter().chain(&sync.resumed).filter(|(thread, wait)| !sync.active.contains_key(*thread) && !wait.handles.is_empty() && wait.pulsed.is_none());
        let on = sync.active.iter().filter(|(_, active)| active.pulsed.is_none()).map(|(&thread, active)| {
            let &Active { all, messages, asked, alertable, began, .. } = active;
            (thread, Wait { handles: active.handles.clone(), all, messages, asked, alertable, began, ..Wait::default() })
        });
        on.chain(off.map(|(&thread, wait)| (thread, wait.clone()))).collect()
    };
    found.sort_by_key(|(_, wait)| wait.began);
    let pid = ctx.shared.borrow().pid;
    for (_, wait) in &mut found {
        wait.never = wait.handles.iter().copied().filter(|&h| refuse::never_signalled(ctx, h)).collect();
        let shared = ctx.shared.borrow();
        let other = |h: &u32| !shared.sync.objects.contains_key(h) && !shared.sync.shared.contains_key(h);
        wait.inputs = wait.handles.iter().copied().filter(other).filter_map(|h| crate::win32::console::input_of(pid, h).map(|console| (h, console))).collect();
    }
    found
}

/// Whether something other than an object keeps `thread` from ending
/// `wait` for one: it is suspended, or its wait is over already for a call
/// queued to it or for its input.
fn passed_over(ctx: &ApiContext, thread: u32, wait: &Wait) -> bool {
    if crate::kernel::suspend::asked(thread) || (wait.alertable && apc_pending(ctx, thread)) {
        return true;
    }
    wait.messages && asked::input_ends(ctx, wait, thread) != wait.needs_both()
}

/// `thread`'s wait is over, with `result`.
fn end(ctx: &ApiContext, thread: u32, result: (u32, bool)) {
    let pid = {
        let mut shared = ctx.shared.borrow_mut();
        let sync = &mut shared.sync;
        sync.pulsed = true;
        if let Some(active) = sync.active.get_mut(&thread) {
            active.pulsed = Some(result);
        } else if let Some(wait) = sync.waits.get_mut(&thread) {
            wait.pulsed = Some(result);
        } else if let Some(wait) = sync.resumed.get_mut(&thread) {
            wait.pulsed = Some(result);
        }
        shared.pid
    };
    kobj::wake(pid, kobj::KEY_THREAD | u64::from(thread));
}

/// End the waits whose objects are signalled now, each taking what it
/// takes, and leave those that go on in `waits`.
fn settle(ctx: &ApiContext, waits: &mut Vec<(u32, Wait)>) {
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.sync.now = shared.ticks();
    }
    waits.retain(|(thread, wait)| {
        if passed_over(ctx, *thread, wait) {
            return false;
        }
        let over = try_wait(&mut ctx.shared.borrow_mut().sync, wait, *thread);
        if let Some(result) = over {
            end(ctx, *thread, result);
        }
        over.is_none()
    });
}

/// PulseEvent(`event`), an event of the process's own or a shared one.
pub(super) fn pulse(ctx: &ApiContext, event: u32) {
    if object_kind(ctx, event) != Some(ObjectKind::Event) {
        return;
    }
    let mut waits = under_way(ctx);
    settle(ctx, &mut waits);
    let shared_with = ctx.shared.borrow().sync.shared.get(&event).copied();
    // (A shared one by any of the process's handles to it.)
    let (unset, names) = match shared_with {
        Some(pid) => kobj::with(|k| (k.unset(pid, event), k.handles_to_same(pid, event))),
        None => {
            let unset = match ctx.shared.borrow_mut().sync.objects.get_mut(&event) {
                Some(Object::Event { manual, signaled }) => Some((*manual, std::mem::replace(signaled, false))),
                _ => None,
            };
            (unset, vec![event])
        }
    };
    let Some((manual, was_set)) = unset else { return };
    let mut released = 0;
    for (thread, wait) in &waits {
        let Some(index) = wait.handles.iter().position(|handle| names.contains(handle)).filter(|_| by_pulse(wait)) else { continue };
        end(ctx, *thread, (index as u32, false));
        released += 1;
        if !manual {
            break;
        }
    }
    let Some(pid) = shared_with else { return };
    // (Set until now, and none of the process's own waits took that:
    // another process's may be about to.)
    let singles = usize::from(released == 0) + usize::from(was_set);
    if manual || singles > 0 {
        kobj::with(|k| k.pulse_others(pid, event, (!manual).then_some(singles)));
    }
}

#[cfg(test)]
#[path = "pulse_tests.rs"]
mod tests;
