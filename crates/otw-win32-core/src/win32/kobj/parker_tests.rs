//! How many host threads a wake wakes, and when (#2318): counted by the
//! notifies the waking thread made (`platform::blocks`), no clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{interest, park, wake, PARKER};
use super::*;
use crate::kernel::lock::{unlocked, BigLock, Hold};
use std::blocks::{of_this_thread, Kind};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

/// Long enough that a wake lost fails the test, not hangs it.
const LOST: Duration = Duration::from_secs(20);

/// The notifies this thread made since `before`.
fn notified(before: u64) -> u64 {
    of_this_thread(Kind::NotifyOne) + of_this_thread(Kind::NotifyAll) - before
}

fn now() -> u64 {
    std::blocks::switch_on();
    notified(0)
}

/// A thread that waits for `key` of process `pid`: says when it is
/// registered, then sleeps; says how its sleep ended once it no longer
/// waits. With a lock, it is in the system for it and sleeps without it,
/// as a thread of a program in a wait.
fn sleeper(pid: u32, key: u64, lock: Option<Arc<BigLock>>, ready: Sender<Arc<Parker>>, done: Sender<bool>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let hold = lock.as_ref().map(Hold::new);
        let keys = [key];
        let waiting = interest(pid, &keys);
        ready.send(PARKER.with(Arc::clone)).unwrap();
        let woken = if hold.is_some() { unlocked(|| park(LOST)) } else { park(LOST) };
        drop(waiting);
        drop(hold);
        done.send(woken).unwrap();
    })
}

/// Wait until the thread of `parker` sleeps for good (it has said which
/// lock it takes back).
fn asleep(parker: &Parker) {
    while parker.needs().is_none() {
        std::thread::yield_now();
    }
}

fn ended(done: &Receiver<bool>) -> bool {
    done.recv_timeout(LOST).expect("a sleeper that was not woken")
}

#[test]
fn a_single_wake_wakes_one_of_the_threads_waiting_and_a_wake_all_of_them() {
    let (pid, key) = (0x2318_0001, super::super::KEY_WAKE | 0x40);
    let (ready, is_ready) = channel();
    let (done, is_done) = channel();
    let threads: Vec<_> = (0..3).map(|_| sleeper(pid, key, None, ready.clone(), done.clone())).collect();
    for _ in 0..3 {
        is_ready.recv_timeout(LOST).unwrap();
    }
    let before = now();
    wake_one(pid, key);
    assert_eq!(notified(before), 1, "one thread woken for a single wake");
    assert!(ended(&is_done));
    // The two left: a wake of the key wakes both.
    let before = now();
    wake(pid, key);
    assert_eq!(notified(before), 2);
    assert!(ended(&is_done) && ended(&is_done));
    // Nobody waits: nobody is woken.
    let before = now();
    wake_one(pid, key);
    wake(pid, key);
    assert_eq!(notified(before), 0);
    for thread in threads {
        thread.join().unwrap();
    }
}

#[test]
fn a_single_wake_also_wakes_the_thread_that_waits_for_any_key() {
    // (It runs the process's threads that are off the CPU.)
    let pid = 0x2318_0002;
    let key = super::super::KEY_WAKE | 0x40;
    let keys = [super::super::KEY_ANY];
    let _runner = interest(pid, &keys);
    wake_one(pid, key);
    assert!(park(Duration::ZERO));
    wake_one(pid + 1, key);
    assert!(!park(Duration::ZERO), "not another process's");
}

#[test]
fn a_thread_woken_under_the_lock_it_takes_back_is_woken_when_the_lock_is_given_up() {
    let (pid, key) = (0x2318_0003, super::super::KEY_WAKE | 0x40);
    let lock = BigLock::new();
    let (ready, is_ready) = channel();
    let (done, is_done) = channel();
    let thread = sleeper(pid, key, Some(lock.clone()), ready, done);
    asleep(&is_ready.recv_timeout(LOST).unwrap());
    // Another thread of its process, in a call (it holds their lock).
    let hold = Hold::new(&lock);
    let before = now();
    wake(pid, key);
    wake(pid, key);
    assert_eq!(notified(before), 0, "not woken while its waker holds the lock it needs");
    drop(hold);
    assert_eq!(notified(before), 1, "woken once, as the lock went free");
    assert!(ended(&is_done));
    thread.join().unwrap();
}

#[test]
fn a_thread_woken_under_another_lock_or_none_is_woken_at_once() {
    let (pid, key) = (0x2318_0004, super::super::KEY_WAKE | 0x40);
    let (theirs, mine) = (BigLock::new(), BigLock::new());
    for held in [true, false] {
        let (ready, is_ready) = channel();
        let (done, is_done) = channel();
        let thread = sleeper(pid, key, Some(theirs.clone()), ready, done);
        asleep(&is_ready.recv_timeout(LOST).unwrap());
        // A thread of another process (its own lock held), or of none.
        let hold = held.then(|| Hold::new(&mine));
        let before = now();
        wake(pid, key);
        assert_eq!(notified(before), 1);
        assert!(ended(&is_done));
        drop(hold);
        thread.join().unwrap();
    }
}
