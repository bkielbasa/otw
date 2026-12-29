//! A lock its owner gives back and takes again at once: the thread that
//! waits for it has its turn (#2762).
//!
//! Many programs carry a mutex of their own: a word they change with an
//! interlocked instruction, and an auto-reset event for the threads that
//! found the word taken (w32-pthreads, which OBS Studio uses, is one).
//! The owner frees the word and sets the event; the woken thread tries
//! the word again, and if someone has it, waits for the event again. No
//! one gives it the lock: it has to be there before the owner comes back.
//!
//! On Windows it nearly always is (`scripts/windows-oracle/notes/
//! relock2762.md`): with a processor free it runs some 20 microseconds
//! after SetEvent, and with none free its priority boost puts it on the
//! owner's processor at once, before the owner's next instruction. OTW
//! wakes a thread in 100 microseconds or more and boosts nobody. A thread
//! that does all its work with the lock held and gives it back for a few
//! microseconds between two pieces of it, as OBS' drawing thread does once
//! a frame takes longer than a thirtieth of a second, then has it for
//! good, and the program's window never comes.
//!
//! So the thread that sets such an event lets the thread it released go
//! first: it waits, without the process's lock, until that one's wait has
//! returned ([`set`]). Only for an event seen to be used so: a thread it
//! released was back waiting for it within [`BEATEN_US`], having waited
//! for nothing else and set no event meanwhile, so it found the lock
//! taken. Any other SetEvent costs what it did.
//!
//! Only among threads that run at once, each on a processor of its own:
//! where they take turns, one that sets an event keeps the processor
//! anyway until its slice ends.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::sync::{Arc, Condvar, Mutex};

/// A released thread that waits for the same event again this soon (in
/// microseconds) did nothing but look at a lock and find it taken.
const BEATEN_US: u64 = 200;

/// The longest a thread that set an event lets the released one go first,
/// in milliseconds: that one may be kept from running (a busy machine),
/// and a turn missed only means another try at the next SetEvent. (In the
/// unit tests longer than any busy machine takes.)
const LETS_GO_FIRST_MS: u64 = if cfg!(test) { 60_000 } else { 5 };

/// The locks made of events, and whose turn it is.
#[derive(Debug, Default)]
pub(super) struct Turns {
    /// The event that ended each thread's last wait, and when (in
    /// microseconds), until the thread waits again or sets an event.
    released: HashMap<u32, (u32, u64)>,
    /// The events a released thread was beaten to the lock of.
    locks: HashSet<u32>,
    /// By released thread: the one that set the event waits for it to go.
    expected: HashMap<u32, Arc<Gone>>,
}

/// Whether a released thread went on.
#[derive(Debug, Default)]
struct Gone {
    went: Mutex<bool>,
    changed: Condvar,
}

impl Turns {
    /// `thread` begins to wait, at `now` microseconds: for event `event`
    /// alone, or for something else.
    pub(super) fn begins(&mut self, thread: u32, event: Option<u32>, now: u64) {
        if self.released.is_empty() {
            return;
        }
        if let Some((by, when)) = self.released.remove(&thread) {
            if event == Some(by) && now.saturating_sub(when) <= BEATEN_US {
                self.locks.insert(by);
            }
        }
    }

    /// `thread`'s wait is over, at `now` microseconds, ended by `event`
    /// if that was all it waited for: whoever let it go first goes on too.
    pub(super) fn ends(&mut self, thread: u32, event: Option<u32>, now: u64) {
        if let Some(event) = event {
            self.released.insert(thread, (event, now));
        }
        self.went(thread);
    }

    /// `thread` is no longer to be waited for.
    pub(super) fn went(&mut self, thread: u32) {
        if let Some(gone) = self.expected.remove(&thread) {
            *gone.went.lock().unwrap_or_else(|p| p.into_inner()) = true;
            gone.changed.notify_all();
        }
    }

    /// `thread` ended.
    pub(super) fn ended(&mut self, thread: u32) {
        self.released.remove(&thread);
        self.went(thread);
    }

    /// The event `handle` is closed: its value may be another's next.
    pub(super) fn closed(&mut self, handle: u32) {
        self.locks.remove(&handle);
    }

    /// `thread` sets `event`, which released `released`: what to wait on
    /// for that one to go first, if the event is a lock's.
    fn sets(&mut self, thread: u32, event: u32, released: Option<u32>) -> Option<Arc<Gone>> {
        // (It had the lock: it was not beaten to it.)
        self.released.remove(&thread);
        let released = released.filter(|&other| other != thread && self.locks.contains(&event))?;
        Some(self.expected.entry(released).or_default().clone())
    }
}

/// The auto-reset event of the process's own that is all `wait` is for.
pub(super) fn lone_event(sync: &SyncState, wait: &Wait) -> Option<u32> {
    let &[handle] = wait.handles.as_slice() else { return None };
    let alone = !wait.messages && !wait.alertable;
    (alone && matches!(sync.objects.get(&handle), Some(Object::Event { manual: false, .. }))).then_some(handle)
}

/// SetEvent on the process's own event `handle`, just set: the waits it
/// ends are over and their threads woken. If it is a lock's, the released
/// thread goes first.
pub(super) fn set(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) {
    let thread = memory.current_thread();
    let released = super::settle::signalled(ctx, handle);
    wake_key(ctx, crate::win32::kobj::KEY_HANDLE | u64::from(handle));
    let gone = ctx.shared.borrow_mut().sync.turns.sets(thread, handle, released);
    let Some(gone) = gone.filter(|_| memory.others_running() && !ending(ctx, memory)) else { return };
    // (Its waiter was woken only as the lock is given up here, and is out
    // of its call before this thread has the lock back.)
    crate::kernel::lock::unlocked(|| {
        let _doing = std::doing("SetEvent: the released thread goes first");
        let went = gone.went.lock().unwrap_or_else(|p| p.into_inner());
        if !*went {
            drop(gone.changed.wait_timeout(went, std::time::Duration::from_millis(LETS_GO_FIRST_MS)));
        }
    });
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
