//! What a waiting thread sleeps on, and how it is woken.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Parker {
    /// The wakes sent to its thread, counted as each is made (one kept
    /// for a lock's release is made after); the count as its last look at
    /// its process's state began (`errand`).
    pub(super) sent: AtomicU64,
    pub(super) seen: AtomicU64,
    /// The wakes it was given for its whole process and has not looked
    /// for yet, a bit each; and whether it looks for the process
    /// (`errand`).
    pub(super) errands: AtomicU32,
    pub(super) watches: AtomicBool,
    pub(super) woken: Mutex<bool>,
    pub(super) wake: std::sync::Condvar,
    /// The process's lock its thread takes back when it wakes, while it
    /// sleeps (`kernel::lock::active`; none, or not asleep).
    needs: Mutex<Option<Arc<crate::kernel::lock::BigLock>>>,
    /// Whether its thread sleeps now.
    sleeps: AtomicBool,
}

impl Parker {
    fn unpark(&self) {
        *self.woken.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.wake.notify_one();
    }

    /// Its thread sleeps from now (`true`) until it is woken (`false`).
    pub(super) fn asleep(&self, asleep: bool) {
        let needs = if asleep { crate::kernel::lock::active() } else { None };
        *self.needs.lock().unwrap_or_else(|p| p.into_inner()) = needs;
        self.sleeps.store(asleep, Ordering::SeqCst);
    }

    /// The lock its thread takes back when it wakes, if it sleeps.
    fn needs(&self) -> Option<Arc<crate::kernel::lock::BigLock>> {
        self.needs.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl crate::kernel::lock::after::Wake for Parker {
    fn wake(&self) {
        self.unpark();
    }
}

/// Wake the thread that sleeps on `parker`: at once, unless the waking
/// thread holds the lock the sleeper takes back when it wakes (they are
/// threads of one process); then as soon as the waker gives its lock up.
/// Woken while its waker still held the lock, the sleeper only went to
/// sleep again, for the lock (#2318: `kernel::lock::after`).
pub(super) fn unpark(parker: Arc<Parker>) {
    parker.sent.fetch_add(1, Ordering::SeqCst);
    match parker.needs() {
        Some(lock) => lock.wake(parker),
        None => parker.unpark(),
    }
}

/// Wake one of the threads waiting for `key` of process `pid`, whichever,
/// and the one that waits for any of its keys (`KEY_ANY`: it runs the
/// threads off the CPU). For what one waiter alone can take (a single
/// wake of a condition or an address): woken all, each took the
/// process's lock in turn to find that another had taken it (#2318).
pub fn wake_one(pid: u32, key: u64) {
    let n = super::unpark_picked(|registry, unpark| {
        let one = registry.get(&(pid, key)).and_then(|parkers| parkers.first());
        one.into_iter().chain(registry.get(&(pid, super::KEY_ANY)).into_iter().flatten()).for_each(unpark)
    });
    woke(key, n);
}

/// Wake one thread of process `pid` that sleeps in a wait, whichever: it
/// looks again, and serves what another process asked of its memory
/// before it sleeps again (`remote::serve`, #1528). One is enough: it
/// serves every request waiting; waking all of a process's hundred
/// threads for each ReadProcessMemory was a hundred looks for one answer.
///
/// One asleep now, if any is: a thread is registered as waiting while it
/// looks too, and while a callback made from its look (a sound's, a
/// hook's) runs the program's code, for as long as that takes. Given to
/// one of those, the wake reached nobody who could answer soon (#1545).
pub fn wake_one_of_process(pid: u32) {
    let n = super::unpark_picked(|registry, unpark| {
        let mut waiting = registry.iter().filter(|((p, _), _)| *p == pid).flat_map(|(_, parkers)| parkers);
        let first = waiting.next();
        let asleep = first.into_iter().chain(waiting).find(|parker| parker.sleeps.load(Ordering::SeqCst));
        if let Some(parker) = asleep.or(first) {
            unpark(parker);
        }
    });
    super::count(2, n as u64);
}

/// A wake of `key` woke `n` threads: counted, and with
/// `OTW_TRACE_BLOCKS=1` noted at a line of its own for a wake that woke
/// nobody, one thread, or several by what the key is for (a herd, where
/// one of them alone could go on).
pub(super) fn woke(key: u64, n: usize) {
    super::count(2, n as u64);
    match (n, key >> 56) {
        (0, _) => std::blocks::note(),
        (1, _) => std::blocks::note(),
        // An object's handle, a critical section, an SRW lock.
        (_, 1) => std::blocks::note(),
        (_, 2) => std::blocks::note(),
        (_, 3) => std::blocks::note(),
        // A condition or an address, the messages, a thread's own key.
        (_, 4) => std::blocks::note(),
        (_, 5) => std::blocks::note(),
        (_, 8) => std::blocks::note(),
        _ => std::blocks::note(),
    }
}

#[cfg(test)]
#[path = "parker_tests.rs"]
mod tests;
