//! A wake made by the holder of the lock its sleeper takes back is made
//! when that lock is given up (#2318): counted, no clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::sync::atomic::AtomicU32;

/// A sleeper that counts its wakes.
#[derive(Default)]
struct Counted(AtomicU32);

impl Wake for Counted {
    fn wake(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn woken(sleeper: &Arc<Counted>) -> u32 {
    sleeper.0.load(Ordering::SeqCst)
}

#[test]
fn a_thread_that_does_not_hold_the_lock_wakes_at_once() {
    let lock = BigLock::new();
    let sleeper = Arc::new(Counted::default());
    lock.wake(sleeper.clone());
    assert_eq!((woken(&sleeper), lock.kept()), (1, 0));
    // Nor does a thread hold it that another does.
    lock.acquire();
    let (theirs, their_lock) = (sleeper.clone(), lock.clone());
    std::thread::spawn(move || their_lock.wake(theirs)).join().unwrap();
    assert_eq!((woken(&sleeper), lock.kept()), (2, 0));
    lock.release();
    assert_eq!(woken(&sleeper), 2);
}

#[test]
fn a_wake_by_the_holder_of_the_lock_is_made_when_the_lock_is_given_up() {
    let lock = BigLock::new();
    let sleeper = Arc::new(Counted::default());
    lock.acquire();
    lock.wake(sleeper.clone());
    assert_eq!((woken(&sleeper), lock.kept()), (0, 1), "kept while its waker holds the lock");
    // A hold within the hold is the same hold.
    lock.acquire();
    lock.release();
    assert_eq!((woken(&sleeper), lock.kept()), (0, 1));
    lock.release();
    assert_eq!((woken(&sleeper), lock.kept()), (1, 0), "woken as the lock went free");
    // And nothing more at the next release.
    lock.acquire();
    lock.release();
    assert_eq!(woken(&sleeper), 1);
}

#[test]
fn a_sleeper_that_takes_back_another_lock_is_woken_at_once() {
    // A thread of another process goes on while its waker's call lasts.
    let (mine, theirs) = (BigLock::new(), BigLock::new());
    let sleeper = Arc::new(Counted::default());
    mine.acquire();
    theirs.wake(sleeper.clone());
    assert_eq!((woken(&sleeper), mine.kept(), theirs.kept()), (1, 0, 0));
    mine.release();
    assert_eq!(woken(&sleeper), 1);
}

#[test]
fn a_sleeper_woken_several_times_in_one_hold_is_woken_once() {
    let lock = BigLock::new();
    let (one, other) = (Arc::new(Counted::default()), Arc::new(Counted::default()));
    lock.acquire();
    for _ in 0..5 {
        lock.wake(one.clone());
    }
    lock.wake(other.clone());
    assert_eq!(lock.kept(), 2);
    lock.release();
    assert_eq!((woken(&one), woken(&other)), (1, 1));
}

#[test]
fn a_lock_given_up_for_a_wait_makes_the_wakes_kept() {
    // A call that wakes a thread and then waits for it (a message sent
    // to another thread) gives the lock up to wait: the wake goes then.
    let lock = BigLock::new();
    let sleeper = Arc::new(Counted::default());
    lock.acquire();
    lock.acquire();
    lock.wake(sleeper.clone());
    let depth = lock.release_all();
    assert_eq!((depth, woken(&sleeper), lock.kept()), (2, 1, 0));
    lock.reacquire(depth);
    // Held again: kept again.
    lock.wake(sleeper.clone());
    assert_eq!((woken(&sleeper), lock.kept()), (1, 1));
    lock.release();
    lock.release();
    assert_eq!(woken(&sleeper), 2);
}

#[test]
fn with_two_locks_held_each_keeps_the_wakes_of_its_own_sleepers() {
    // (A program started inside another's call runs on its parent's
    // thread, with a lock of its own.)
    let (outer, inner) = (BigLock::new(), BigLock::new());
    let (of_outer, of_inner) = (Arc::new(Counted::default()), Arc::new(Counted::default()));
    outer.acquire();
    inner.acquire();
    inner.wake(of_inner.clone());
    outer.wake(of_outer.clone());
    assert_eq!((woken(&of_inner), woken(&of_outer)), (0, 0));
    inner.release();
    assert_eq!((woken(&of_inner), woken(&of_outer)), (1, 0));
    // The inner one is no longer held: its sleeper is woken at once.
    inner.wake(of_inner.clone());
    assert_eq!(woken(&of_inner), 2);
    outer.release();
    assert_eq!((woken(&of_inner), woken(&of_outer)), (2, 1));
}
