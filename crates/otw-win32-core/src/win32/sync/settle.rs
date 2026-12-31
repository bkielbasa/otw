//! Who ends a wait (#2632): the call that signals the object, as on
//! Windows, not the waiter's own look later.
//!
//! OTW only woke the waiters, and each looked at the object once it had
//! the process's lock. Whatever the signalling thread did meanwhile came
//! first: ResetEvent, or a wait of its own for the semaphore, the mutex
//! or the auto-reset event it had just given up, left them asleep, and
//! an auto-reset event set twice released one of two.
//!
//! So each call that signals an object goes through the waits on it, in
//! the order they began ([`signalled`]), takes for each that is over what
//! it takes, and leaves it its result ([`Active::ended`], [`Wait::ended`]).
//! The waiter finds that first at its next look ([`ended`]), or on its way
//! out if its time ran out meanwhile ([`leaves`]): a wait once ended
//! returns so, whatever came after, and only once.
//!
//! As measured on Windows (`scripts/windows-oracle/notes/satisfied2632.md`
//! and `pulse2536.md`):
//!
//! - a wait for all of several objects is not ended so: its thread is
//!   woken and looks for itself, and finds nothing where the objects were
//!   unset or taken again at once ([`Wait::ended_by_calls`]);
//! - a suspended thread, and an alertable wait with a call queued, are
//!   passed over; resumed, a thread waits behind the others
//!   ([`begins_again`]).
//!
//! An object nobody waits on costs a look at a count ([`Waits::on`]).
//! All here happens with the process's lock held; the waits on objects
//! shared with other processes are ended in `kobj::waiting`, with the
//! kernel objects' lock, by whichever process signals them.
//!
//! Not ended here, but by their threads' own look, as before: the waits
//! on a completion port (its event says that packets are there, not how
//! many), and what no call signals: a waitable timer that comes due, a
//! console's input, a pipe's end.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj::{
    self,
    waiting::{self, SharedWait},
};
use std::sync::Arc;

impl Wait {
    /// Whether the call that signals one of its objects ends it: not a
    /// wait for all of several things.
    pub(super) fn ended_by_calls(&self) -> bool {
        (!self.all || self.handles.len() == 1) && !self.needs_both()
    }
}

/// The wait a thread is in now, as others look at it.
#[derive(Debug)]
pub(super) struct Active {
    pub(super) handles: Vec<u32>,
    all: bool,
    messages: bool,
    asked: Option<asked::Asked>,
    alertable: bool,
    began: u64,
    /// The wait is over: the index of what ended it, and whether that was
    /// an abandoned mutex.
    ended: Option<(u32, bool)>,
    /// The wait as other processes see it ([`Wait::shared`]).
    shared: Option<Arc<SharedWait>>,
}

#[cfg(test)]
impl Active {
    /// Whether a call ended the wait, and its thread is still in it.
    pub(super) fn over(&self) -> bool {
        self.ended.is_some()
    }
}

/// How many waits are on handles, by the handles' low bits.
#[derive(Debug)]
struct Counts([u32; Counts::LISTS]);

impl Default for Counts {
    fn default() -> Self {
        Counts([0; Counts::LISTS])
    }
}

impl Counts {
    const LISTS: usize = 128;

    fn of(&mut self, handle: u32) -> &mut u32 {
        &mut self.0[(handle / 4) as usize % Self::LISTS]
    }
}

/// The waits on handles the threads are in now, by thread.
#[derive(Debug, Default)]
pub(super) struct Waits {
    by_thread: HashMap<u32, Active>,
    counts: Counts,
}

impl Waits {
    /// `thread` is in `active` from now on; the one it was in before.
    fn insert(&mut self, thread: u32, active: Active) -> Option<Active> {
        let before = self.remove(thread);
        active.handles.iter().for_each(|&handle| *self.counts.of(handle) += 1);
        self.by_thread.insert(thread, active);
        before
    }

    /// `thread` is in no wait any more.
    pub(super) fn remove(&mut self, thread: u32) -> Option<Active> {
        let active = self.by_thread.remove(&thread)?;
        active.handles.iter().for_each(|&handle| *self.counts.of(handle) -= 1);
        Some(active)
    }

    fn get(&self, thread: u32) -> Option<&Active> {
        self.by_thread.get(&thread)
    }

    fn get_mut(&mut self, thread: u32) -> Option<&mut Active> {
        self.by_thread.get_mut(&thread)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, &Active)> {
        self.by_thread.iter().map(|(&thread, active)| (thread, active))
    }

    /// Whether a thread may be in a wait on `handle` (no: surely not).
    fn on(&self, handle: u32) -> bool {
        self.counts.0[(handle / 4) as usize % Counts::LISTS] != 0
    }
}

/// `thread` is in `wait` from now on (its handles are held meanwhile,
/// #305). The wait it was in already, if it is in a callback made inside
/// that one: to be given to [`leaves`].
pub(super) fn enter(sync: &mut SyncState, thread: u32, wait: &mut Wait) -> Option<Active> {
    sync.waits_begun += 1;
    wait.began = sync.waits_begun;
    let Wait { all, messages, asked, alertable, began, .. } = *wait;
    sync.active.insert(thread, Active { handles: wait.handles.clone(), all, messages, asked, alertable, began, ended: None, shared: None })
}

/// `wait` of `thread` is `previous` made again: that one waited all
/// along.
pub(super) fn goes_on(sync: &mut SyncState, thread: u32, wait: &mut Wait, previous: &Wait) {
    (wait.began, wait.ended) = (previous.began, previous.ended);
    wait.shared.clone_from(&previous.shared);
    if let Some(active) = sync.active.get_mut(thread) {
        (active.began, active.ended) = (wait.began, wait.ended);
        active.shared.clone_from(&wait.shared);
    }
}

/// `thread` comes off the CPU in `wait`, with what was left it.
pub(super) fn comes_off(sync: &mut SyncState, thread: u32, mut wait: Wait) {
    if let Some(active) = sync.active.get(thread) {
        (wait.began, wait.ended) = (active.began, active.ended);
        wait.shared.clone_from(&active.shared);
    }
    sync.waits.insert(thread, wait);
}

/// What ended `thread`'s `wait`, if a call that signalled one of its
/// objects did: the index, and whether that is a mutex that was abandoned.
pub(super) fn ended(ctx: &ApiContext, thread: u32, wait: &Wait) -> Option<(u32, bool)> {
    let elsewhere = |shared: &Option<Arc<SharedWait>>| shared.as_ref().and_then(|shared| shared.result());
    if let Some(result) = wait.ended.or_else(|| elsewhere(&wait.shared)) {
        return Some(result);
    }
    let shared = ctx.shared.borrow();
    let sync = &shared.sync;
    if !(sync.settled || sync.pulsed) {
        return None;
    }
    sync.active.get(thread).and_then(|active| active.ended.or_else(|| elsewhere(&active.shared)))
}

/// The wait a call has ended for the thread `handle` names, which that
/// thread has not taken up yet (it is asleep still, or on its way back
/// to the CPU): the wait's handles and the index of the one that ended
/// it. A thread-pool wait's callback is queued from then on (`workers`,
/// #3021).
pub(crate) fn released(ctx: &ApiContext, handle: u32) -> Option<(Vec<u32>, u32)> {
    let elsewhere = |shared: &Option<Arc<SharedWait>>| shared.as_ref().and_then(|shared| shared.result());
    let shared = ctx.shared.borrow();
    let sync = &shared.sync;
    let Some(&Object::Thread { id, .. }) = sync.objects.get(&handle) else { return None };
    if let Some(active) = sync.active.get(id) {
        return active.ended.or_else(|| elsewhere(&active.shared)).map(|(index, _)| (active.handles.clone(), index));
    }
    let wait = sync.waits.get(&id).or_else(|| sync.resumed.get(&id))?;
    wait.ended.or_else(|| elsewhere(&wait.shared)).map(|(index, _)| (wait.handles.clone(), index))
}

/// `thread` leaves its wait, which came to `outcome`: that, unless one of
/// its objects had ended it before (its time ran out, or a call was
/// queued to it, once it was released). `outer`: the wait it is still in.
pub(super) fn leaves(ctx: &ApiContext, thread: u32, outcome: Outcome, outer: Option<Active>) -> Outcome {
    let active = {
        let mut shared = ctx.shared.borrow_mut();
        let sync = &mut shared.sync;
        match outer {
            Some(outer) => sync.active.insert(thread, outer),
            None => sync.active.remove(thread),
        }
    };
    // (Off the CPU, the wait goes on.)
    let Some(active) = active.filter(|_| !matches!(outcome, Outcome::Suspended)) else { return outcome };
    match active.ended.or_else(|| active.shared.and_then(|shared| waiting::leave(&shared))) {
        Some((index, true)) => Outcome::Abandoned(index),
        Some((index, false)) => Outcome::Signaled(index),
        None => outcome,
    }
}

/// `thread` of process `pid` looks at the objects of its `wait`: how it
/// ends, if it does. If not, a wait on objects shared with other
/// processes is theirs to end from here on.
pub(super) fn look(sync: &mut SyncState, wait: &mut Wait, thread: u32, pid: u32) -> Option<(u32, bool)> {
    if wait.shared.is_none() && wait.timeout != 0 && wait.ended_by_calls() && wait.handles.iter().any(|handle| sync.shared.contains_key(handle)) {
        if let Some(active) = sync.active.get_mut(thread) {
            wait.shared = Some(active.shared.get_or_insert_with(|| SharedWait::new(pid, thread, wait.handles.clone())).clone());
        }
    }
    try_wait(sync, wait, thread)
}

/// Where `thread`'s wait is kept as other processes see it.
fn shared_of(sync: &mut SyncState, thread: u32) -> Option<&mut Option<Arc<SharedWait>>> {
    if let Some(active) = sync.active.get_mut(thread) {
        return Some(&mut active.shared);
    }
    sync.waits.get_mut(&thread).map(|wait| &mut wait.shared)
}

/// Event, mutex, semaphore or timer `handle` was the process's own until
/// now, and is shared (`share`): the waits under way on it are other
/// processes' to end too.
pub(super) fn now_shared(ctx: &ApiContext, handle: u32) {
    if !waited_for(&ctx.shared.borrow().sync, handle) {
        return;
    }
    let waits = under_way(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    let sync = &mut shared.sync;
    for (thread, wait) in waits {
        let Some(kept) = shared_of(sync, thread) else { continue };
        let filed = kept.get_or_insert_with(|| SharedWait::new(pid, thread, wait.handles)).clone();
        sync.settled = true;
        kobj::with(|k| k.file(&filed, |handle| sync.shared.contains_key(&handle)));
    }
}

/// `thread` was suspended in its wait and goes on: it waits behind those
/// that wait already.
pub(super) fn begins_again(ctx: &ApiContext, thread: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let sync = &mut shared.sync;
    sync.waits_begun += 1;
    if let Some(active) = sync.active.get_mut(thread) {
        active.began = sync.waits_begun;
    } else if let Some(wait) = sync.waits.get_mut(&thread) {
        wait.began = sync.waits_begun;
    }
    if let Some(Some(wait)) = shared_of(sync, thread) {
        kobj::with(|k| k.file_last(wait));
    }
}

/// Whether a wait on `handle` may be under way.
fn waited_for(sync: &SyncState, handle: u32) -> bool {
    sync.active.on(handle) || !sync.waits.is_empty() || !sync.resumed.is_empty()
}

/// The process's waits on `handle` that a call ends
/// ([`Wait::ended_by_calls`]), under way and not known to be over, on a
/// CPU, off it or on the way back to it, in the order they began.
pub(super) fn under_way(ctx: &ApiContext, handle: u32) -> Vec<(u32, Wait)> {
    let (pid, mut found) = {
        let shared = ctx.shared.borrow();
        let sync = &shared.sync;
        let off = sync.waits.iter().chain(&sync.resumed).filter(|(thread, wait)| wait.ended.is_none() && wait.handles.contains(&handle) && sync.active.get(**thread).is_none());
        let active = sync.active.iter().filter(|(_, active)| active.ended.is_none() && active.handles.contains(&handle)).map(|(thread, active)| {
            let &Active { all, messages, asked, alertable, began, .. } = active;
            (thread, Wait { handles: active.handles.clone(), all, messages, asked, alertable, began, shared: active.shared.clone(), ..Wait::default() })
        });
        let found: Vec<(u32, Wait)> = active.chain(off.map(|(&thread, wait)| (thread, wait.clone()))).filter(|(_, wait)| wait.ended_by_calls()).collect();
        (shared.pid, found)
    };
    found.sort_by_key(|(_, wait)| wait.began);
    for (_, wait) in &mut found {
        wait.never = wait.handles.iter().copied().filter(|&h| refuse::never_signalled(ctx, h)).collect();
        let shared = ctx.shared.borrow();
        let other = |h: &u32| !shared.sync.objects.contains_key(h) && !shared.sync.shared.contains_key(h);
        wait.inputs = wait.handles.iter().copied().filter(other).filter_map(|h| crate::win32::dlls::registry::console().input_of(pid, h).map(|console| (h, console))).collect();
    }
    found
}

/// Whether something other than an object keeps `thread` from ending
/// `wait` for one: it is suspended, or its wait is over already for a call
/// queued to it or for its input.
pub(super) fn passed_over(ctx: &ApiContext, thread: u32, wait: &Wait) -> bool {
    crate::kernel::suspend::asked(thread) || (wait.alertable && apc_pending(ctx, thread)) || (wait.messages && asked::input_ends(ctx, wait, thread))
}

/// `thread`'s wait is over, with `result`. (Who calls this wakes it.)
pub(super) fn end(ctx: &ApiContext, thread: u32, result: (u32, bool)) {
    let mut shared = ctx.shared.borrow_mut();
    let sync = &mut shared.sync;
    sync.settled = true;
    if let Some(active) = sync.active.get_mut(thread) {
        active.ended = Some(result);
    } else if let Some(wait) = sync.waits.get_mut(&thread) {
        wait.ended = Some(result);
    } else if let Some(wait) = sync.resumed.get_mut(&thread) {
        wait.ended = Some(result);
    }
}

/// End `thread`'s `wait` if one of its objects is signalled now, taking
/// what it takes; whether it is over.
pub(super) fn settle(ctx: &ApiContext, thread: u32, wait: &Wait) -> bool {
    let over = try_wait(&mut ctx.shared.borrow_mut().sync, wait, thread);
    if let Some(result) = over {
        end(ctx, thread, result);
    }
    over.is_some()
}

/// The process's own object `handle` may be signalled now: the waits it
/// ends are over. Their threads are to be woken by whoever calls this.
/// The first thread released, if any was.
pub(super) fn signalled(ctx: &ApiContext, handle: u32) -> Option<u32> {
    {
        let shared = ctx.shared.borrow();
        if !waited_for(&shared.sync, handle) || shared.sync.shared.contains_key(&handle) || shared.nt.ports.contains_key(&handle) {
            return None;
        }
    }
    let waits = under_way(ctx, handle);
    if waits.is_empty() {
        return None;
    }
    let mut released = None;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.sync.now = shared.ticks();
    }
    for (thread, wait) in waits {
        // (Taken by the waits before: nothing is left for this one. A
        // mutex is looked at as by a thread that does not own it.)
        if !local_signaled(&ctx.shared.borrow().sync, handle, 0) {
            break;
        }
        if !passed_over(ctx, thread, &wait) && settle(ctx, thread, &wait) {
            released.get_or_insert(thread);
        }
    }
    released
}

/// A call was queued to `thread` (`called`), or its wait went on without
/// one: other processes' signals pass over its alertable wait, or not.
pub(super) fn called(sync: &SyncState, thread: u32, called: bool) {
    let shared = match (sync.active.get(thread), sync.waits.get(&thread)) {
        (Some(active), _) if active.alertable => active.shared.as_ref(),
        (None, Some(wait)) if wait.alertable => wait.shared.as_ref(),
        _ => None,
    };
    if let Some(shared) = shared {
        shared.set_called(called);
    }
}
// (Its tests are with `pulse`'s, whose waiters they use: `settle_tests`;
// and `asleep_settle_tests`.)
