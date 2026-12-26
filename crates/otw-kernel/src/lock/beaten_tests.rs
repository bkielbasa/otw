//! A thread woken for a lock that another took first spins for it
//! rather than sleeps again (#2318): counted by its sleeps, no clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::blocks::{of_this_thread, Kind};
use std::sync::atomic::Ordering;

/// Wait until `n` threads sleep for the lock.
fn asleep_for(lock: &BigLock, n: usize) {
    while lock.owner.lock().unwrap().queue.len() != n {
        std::thread::yield_now();
    }
}

#[test]
fn a_thread_woken_for_a_lock_taken_again_spins_for_it_and_sleeps_no_more() {
    let lock = BigLock::new();
    // The thread that comes for it sleeps at once.
    lock.spin_us.store(1, Ordering::Relaxed);
    lock.acquire();
    let other = lock.clone();
    let waiter = std::thread::spawn(move || {
        std::blocks::switch_on();
        let before = of_this_thread(Kind::Wait);
        other.acquire();
        other.release();
        of_this_thread(Kind::Wait) - before
    });
    asleep_for(&lock, 1);
    let spun = lock.times_spun();
    // From here a spin lasts until the lock is free.
    lock.spin_us.store(60_000_000, Ordering::Relaxed);
    // As a release does, with the lock taken again before the thread it
    // woke got to it (this thread never gave it up).
    {
        let mut owner = lock.owner.lock().unwrap();
        owner.next().expect("a waiter to wake").notify_one();
    }
    while lock.times_spun() == spun {
        std::thread::yield_now();
    }
    // It spins, awake: the release has nobody to wake.
    std::blocks::switch_on();
    let before = of_this_thread(Kind::NotifyOne);
    lock.release();
    assert_eq!(of_this_thread(Kind::NotifyOne), before, "a release woke a thread that was awake");
    assert_eq!(waiter.join().unwrap(), 1, "slept once for the lock: beaten, it spun");
    assert!(!lock.held() && lock.holder().is_none());
}

#[test]
fn a_thread_woken_while_the_lock_is_still_held_and_not_freed_in_its_spin_sleeps_again() {
    // (The spin has an end: a long hold is slept through.)
    // (The profiler's counts tell when it goes to sleep a second time.)
    PROFILING.store(true, Ordering::Relaxed);
    let lock = BigLock::new();
    lock.spin_us.store(1, Ordering::Relaxed);
    lock.acquire();
    let other = lock.clone();
    let waiter = std::thread::spawn(move || {
        std::blocks::switch_on();
        let before = of_this_thread(Kind::Wait);
        other.acquire();
        other.release();
        of_this_thread(Kind::Wait) - before
    });
    asleep_for(&lock, 1);
    {
        let mut owner = lock.owner.lock().unwrap();
        owner.next().expect("a waiter to wake").notify_one();
    }
    // Its spin of a microsecond over, it sleeps again (it goes to sleep
    // under the lock's mutex: seen with the mutex held, it sleeps).
    loop {
        let owner = lock.owner.lock().unwrap();
        if lock.stats[SLEPT].load(Ordering::Relaxed) >= 2 {
            break;
        }
        drop(owner);
        std::thread::yield_now();
    }
    // Still in the queue: the release wakes it.
    lock.release();
    assert!(waiter.join().unwrap() >= 2);
}
