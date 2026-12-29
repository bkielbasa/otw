//! The waits under way on objects processes share, and who ends them
//! (#2632): the call that signals the object does, in whichever process,
//! as on Windows. It goes through the waits in the order they began,
//! gives each that its object ends its result and takes for it what it
//! takes. The waiter finds the result when it next looks; whatever was
//! done to the object since (ResetEvent, a semaphore's count taken again,
//! a mutex owned again) changes nothing.
//!
//! A wait is filed here by its first look that finds nothing, under the
//! same hold of the kernel objects' lock as that look: nothing signalled
//! after it is missed. All that ends it is decided under that lock:
//!
//! - signalled here: [`SharedWait::result`] has the answer from then on;
//! - by its own thread's look, or by one of its process's own objects
//!   (`sync::settle`): it is [`SharedWait::over`], and takes nothing here
//!   any more;
//! - on its way out for any other reason (its time ran out, a call queued
//!   to its thread, a message): [`leave`] withdraws it, or finds that it
//!   was signalled first, and then that is how the wait ended.
//!
//! A wait for all of several objects is not filed: Windows too only wakes
//! its thread, which looks for itself (`sync::settle`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{HashMap, Kernel, Object};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

/// The state of a wait: under way, over by something else than the
/// objects here, or [`ended_with`] a result.
const UNDER_WAY: u32 = 0;
const OVER: u32 = 1;

/// The state of a wait ended by its object `index`, whether that is a
/// mutex that was abandoned: 2 and up.
fn ended_with(index: u32, abandoned: bool) -> u32 {
    2 + index * 2 + u32::from(abandoned)
}

/// A wait for any of several objects, some of them shared.
#[derive(Debug)]
pub struct SharedWait {
    pid: u32,
    thread: u32,
    handles: Vec<u32>,
    /// Changed only with the kernel objects' lock held; read without.
    state: AtomicU32,
    /// The handles it is filed under, a bit each.
    filed: AtomicU64,
    /// A call is queued to its thread, for which it ends (it is
    /// alertable): what is signalled now is for others.
    called: AtomicBool,
}

impl SharedWait {
    pub fn new(pid: u32, thread: u32, handles: Vec<u32>) -> Arc<Self> {
        Arc::new(SharedWait { pid, thread, handles, state: AtomicU32::new(UNDER_WAY), filed: AtomicU64::new(0), called: AtomicBool::new(false) })
    }

    /// What ended it, if an object did: its index, and whether it is a
    /// mutex that was abandoned.
    pub fn result(&self) -> Option<(u32, bool)> {
        let state = self.state.load(Ordering::SeqCst);
        state.checked_sub(2).map(|ended| (ended / 2, ended % 2 != 0))
    }

    /// Whether a call queued to its thread ends it now.
    pub fn set_called(&self, called: bool) {
        self.called.store(called, Ordering::SeqCst);
    }

    fn under_way(&self) -> bool {
        self.state.load(Ordering::SeqCst) == UNDER_WAY
    }

    /// It ended otherwise (the kernel objects' lock is held).
    pub fn over(&self, _: &Kernel) {
        if self.under_way() {
            self.state.store(OVER, Ordering::SeqCst);
        }
    }

    /// Whether nothing here ends it for now, though its object is
    /// signalled.
    fn passed_over(&self) -> bool {
        self.called.load(Ordering::SeqCst) || crate::kernel::suspend::asked(self.thread)
    }
}

/// `wait`, of the calling thread, ends for something else than the
/// objects here: what one of them ended it with, if one did before.
pub fn leave(wait: &SharedWait) -> Option<(u32, bool)> {
    if wait.under_way() {
        super::with(|k| wait.over(k));
    }
    wait.result()
}

/// The waits by object, each with the index the object has in it, in the
/// order they began. (Weak: a thread that is gone, or was made to go on
/// elsewhere, dropped its wait, and nothing is given to it.)
#[derive(Default)]
pub(super) struct Waits(HashMap<u64, Vec<(Weak<SharedWait>, u32)>>);

impl Waits {
    /// The object is gone.
    pub(super) fn forget(&mut self, id: u64) {
        if !self.0.is_empty() {
            self.0.remove(&id);
        }
    }

    fn forget_where(&mut self, gone: impl Fn(&SharedWait) -> bool) {
        if self.0.is_empty() {
            return;
        }
        self.0.retain(|_, waits| {
            waits.retain(|(wait, _)| {
                let Some(wait) = wait.upgrade() else { return false };
                let gone = gone(&wait);
                if gone && wait.under_way() {
                    wait.state.store(OVER, Ordering::SeqCst);
                }
                !gone
            });
            !waits.is_empty()
        });
    }

    /// Process `pid` ended.
    pub(super) fn forget_process(&mut self, pid: u32) {
        self.forget_where(|wait| wait.pid == pid);
    }
}

impl Kernel {
    /// `wait` looked and found nothing: from now on it is ended by who
    /// signals one of its objects here (`shared(handle)`: it is one).
    pub fn file(&mut self, wait: &Arc<SharedWait>, shared: impl Fn(u32) -> bool) {
        if !wait.under_way() {
            return;
        }
        let mut filed = wait.filed.load(Ordering::SeqCst);
        for (index, &handle) in (0u32..64).zip(&wait.handles) {
            if filed & 1 << index != 0 || !shared(handle) || !self.waitable(wait.pid, handle) {
                continue;
            }
            let Some(id) = self.object_id(wait.pid, handle) else { continue };
            filed |= 1 << index;
            let waits = self.waits.0.entry(id).or_default();
            waits.retain(|(wait, _)| wait.upgrade().is_some_and(|wait| wait.under_way()));
            waits.push((Arc::downgrade(wait), index));
        }
        wait.filed.store(filed, Ordering::SeqCst);
    }

    /// `wait`'s thread was suspended and goes on: it waits behind those
    /// that wait already.
    pub fn file_last(&mut self, wait: &Arc<SharedWait>) {
        for &handle in &wait.handles {
            let waits = self.object_id(wait.pid, handle).and_then(|id| self.waits.0.get_mut(&id));
            // (Kept in order, but for this one, a stable sort.)
            if let Some(waits) = waits {
                waits.sort_by_key(|(other, _)| core::ptr::eq(other.as_ptr(), Arc::as_ptr(wait)));
            }
        }
    }

    /// End the waits on object `id` that `ends` says it ends (given the
    /// wait and the object's index in it), in the order they began. Those
    /// passed over stay.
    fn end_waits(&mut self, id: u64, mut ends: impl FnMut(&mut Kernel, &SharedWait, u32) -> Option<bool>) {
        let Some(mut waits) = self.waits.0.remove(&id) else { return };
        waits.retain(|(wait, index)| {
            let Some(wait) = wait.upgrade().filter(|wait| wait.under_way()) else { return false };
            if wait.passed_over() {
                return true;
            }
            let Some(abandoned) = ends(self, &wait, *index) else { return true };
            wait.state.store(ended_with(*index, abandoned), Ordering::SeqCst);
            false
        });
        if !waits.is_empty() {
            self.waits.0.insert(id, waits);
        }
    }

    /// Object `id` may be signalled: the waits it ends are over, and what
    /// they take is taken. (Who calls this wakes them.)
    pub(super) fn satisfy(&mut self, id: u64) {
        if self.waits.0.is_empty() {
            return;
        }
        self.end_waits(id, |k, wait, index| {
            let handle = wait.handles[index as usize];
            let set = k.sync_signaled(wait.pid, handle, wait.thread) == Some(true);
            set.then(|| k.sync_take(wait.pid, handle, wait.thread))
        });
    }

    /// Thread `thread` ended: nothing is given to a wait of its any more.
    pub fn waits_no_more(&mut self, thread: u32) {
        self.waits.forget_where(|wait| wait.thread == thread);
    }

    /// PulseEvent on `pid`'s shared event `handle` (#2536): the waits for
    /// any that are under way on it end, all of them or, for an auto-reset
    /// event, one; the event is unset.
    pub fn pulse(&mut self, pid: u32, handle: u32) {
        let Some(id) = self.object_id(pid, handle) else { return };
        let Some(Object::Event { manual, signaled }) = self.objects.get_mut(&id) else { return };
        // (Set until now, nobody waits for it but who was passed over.)
        *signaled = false;
        let mut left = if *manual { usize::MAX } else { 1 };
        self.end_waits(id, |_, _, _| {
            left = left.checked_sub(1)?;
            Some(false)
        });
        self.wake_waiters(id);
    }
}
// (Its tests are `sync`'s, on its real waits: `settle_tests`.)
