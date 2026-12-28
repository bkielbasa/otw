//! The wake-ups of one condition variable or address (`WakeByAddress*`,
//! `WakeConditionVariable`) and the threads they are for (#2525).
//!
//! As measured on Windows (`scripts/windows-oracle/notes/wake2525.md`), a
//! wake-up made while no thread waits is lost, and one is never taken by a
//! thread that came to wait after it was made. OTW kept them: up to 64
//! single wakes of an address nobody waited on, each of which ended a
//! later `WaitOnAddress` at once with nothing changed, so that the program
//! looked at its lock, found it held and waited again. In Firefox's first
//! start one wait in six of its main process ended so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Who waits, and the wakes made for them and not yet taken.
///
/// Every single wake here can be given to a waiter of its own that was
/// there when it was made ([`Wakes::settle`]).
#[derive(Clone, Debug, Default)]
pub(super) struct Wakes {
    /// Wakes of all waiters so far: a wait that began at another count
    /// is over.
    pub(super) all: u64,
    /// How many waits have begun; the last one's number.
    arrived: u64,
    /// The waits under way, in the order they began: number and thread.
    /// (One whose thread came off the CPU and never made its call again
    /// may stay: it holds back one single wake at most, and no other
    /// waiter's.)
    waiters: Vec<(u64, u32)>,
    /// The single wakes not yet taken, the oldest first: each by the
    /// number of the last wait that had begun when it was made.
    singles: Vec<u64>,
}

impl Wakes {
    /// `thread` begins a wait: its number (from 1).
    pub(super) fn arrive(&mut self, thread: u32) -> u64 {
        self.arrived += 1;
        self.waiters.push((self.arrived, thread));
        self.arrived
    }

    /// `thread`'s wait is over, for whatever reason (the last it began, if
    /// it began another inside it).
    pub(super) fn leave(&mut self, thread: u32) {
        if let Some(at) = self.waiters.iter().rposition(|&(_, waiter)| waiter == thread) {
            self.waiters.remove(at);
            self.settle();
        }
    }

    pub(super) fn nobody_waits(&self) -> bool {
        self.waiters.is_empty()
    }

    /// A single wake: for one of the threads that wait now, if one of them
    /// has none yet. Whether there was one.
    pub(super) fn wake_one(&mut self) -> bool {
        let has_one = self.singles.len() < self.waiters.len();
        if has_one {
            self.singles.push(self.arrived);
        }
        has_one
    }

    /// A wake of all that wait now: the single ones go with it.
    pub(super) fn wake_all(&mut self) {
        self.all += 1;
        self.singles.clear();
    }

    /// Whether there is a single wake for the wait numbered `arrival`.
    pub(super) fn has_one_for(&self, arrival: u64) -> bool {
        self.singles.last().is_some_and(|&last| arrival <= last)
    }

    /// The wait numbered `arrival` takes a single wake, the oldest it may.
    pub(super) fn take(&mut self, arrival: u64) -> bool {
        let Some(at) = self.singles.iter().position(|&last| arrival <= last) else { return false };
        self.singles.remove(at);
        true
    }

    /// Whether single wakes are left, and if so whether any thread that
    /// waits may take each of them.
    pub(super) fn left(&self) -> Option<bool> {
        let oldest = *self.singles.first()?;
        Some(self.waiters.iter().all(|&(arrival, _)| arrival <= oldest))
    }

    /// Drop the single wakes no waiter is left for: both lists are in
    /// order, so the first wake goes to the first waiter, and so on; one
    /// made before its waiter came is for nobody.
    fn settle(&mut self) {
        let mut waiters = self.waiters.iter();
        let mut next = waiters.next();
        self.singles.retain(|&last| match next {
            Some(&(arrival, _)) if arrival <= last => {
                next = waiters.next();
                true
            }
            _ => false,
        });
    }
}

#[cfg(test)]
#[path = "wakes_tests.rs"]
mod tests;
