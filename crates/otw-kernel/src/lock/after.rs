//! A thread woken by one that holds the lock it needs is woken once that
//! lock is given up (#2318).
//!
//! Everything that ends a wait (SetEvent, a message posted, a lock
//! released) is done inside a system call, with the process's lock held,
//! and the thread it wakes sleeps without that lock and takes it back
//! first thing. Woken at once it found the lock still held by its waker:
//! it spun for it, went to sleep for it, and was woken a second time by
//! the release. Idle Firefox with a host thread per guest thread did that
//! 268,000 times a minute. So a wake made by the holder of the lock its
//! sleeper takes back is kept by that lock until it is free: the woken
//! thread finds it so.
//!
//! Only such a wake is kept: the sleeper says which lock it takes back
//! when it wakes (the one it gave up to sleep), and its waker asks that
//! lock ([`BigLock::wake`]). A waker that does not hold it wakes at once
//! (a thread of another process, which may go on while its waker's call
//! lasts; a thread that holds no lock). The wakes are kept with the lock,
//! under the mutex its release takes anyway: no cost to a hold that
//! wakes nobody, here or on bare metal.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::BigLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// What a sleeping thread is woken through.
pub trait Wake: Send + Sync {
    fn wake(&self);
}

/// How many wakes were kept for a release, and how many made at once.
pub static WAKES: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

impl BigLock {
    /// Wake `sleeper`, a thread that takes this lock back when it wakes:
    /// at once, unless this thread holds the lock; then when it gives it
    /// up (a sleeper woken several times in one hold is woken once).
    pub fn wake(&self, sleeper: Arc<dyn Wake>) {
        {
            let mut owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
            if owner.depth > 0 && owner.thread == Some(std::thread::current().id()) {
                if !owner.kept.iter().any(|kept| core::ptr::addr_eq(Arc::as_ptr(kept), Arc::as_ptr(&sleeper))) {
                    owner.kept.push(sleeper);
                    WAKES[0].fetch_add(1, Ordering::Relaxed);
                }
                return;
            }
        }
        WAKES[1].fetch_add(1, Ordering::Relaxed);
        sleeper.wake();
    }

    /// How many wakes this lock keeps for its release.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> usize {
        self.owner.lock().unwrap_or_else(|p| p.into_inner()).kept.len()
    }
}

/// Make the wakes a lock kept, now that it is free (its release took
/// them out under the lock's own mutex, and makes them outside it).
pub(super) fn make(kept: Vec<Arc<dyn Wake>>) {
    for sleeper in kept {
        sleeper.wake();
    }
}

#[cfg(test)]
#[path = "after_tests.rs"]
mod tests;
