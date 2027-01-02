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

/// The limit of a sleeper's own sleep: longer than any test. At `LOST` a
/// sleep could end before `asleep` had seen it, its test's thread kept off
/// the CPU that long, and `asleep` waited for ever for a sleep that was over.
const SLEEPS: Duration = Duration::from_secs(24 * 60 * 60);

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
        let woken = if hold.is_some() { unlocked(|| park(SLEEPS)) } else { park(SLEEPS) };
        drop(waiting);
        drop(hold);
        done.send(woken).unwrap();
    })
}

/// Wait until the thread of `parker` sleeps for good (it has said which
/// lock it takes back). Nobody has woken it yet: a sleep that is over
/// (`done`) fails the test.
fn asleep(parker: &Parker, done: &Receiver<bool>) {
    while parker.needs().is_none() {
        if let Ok(woken) = done.try_recv() {
            panic!("the sleep ended before any wake, woken {woken}");
        }
        std::thread::yield_now();
    }
}

fn ended(done: &Receiver<bool>) -> bool {
    done.recv_timeout(LOST).expect("a sleeper that was not woken")
}

fn new_pid() -> u32 {
    crate::win32::tid::next_id()
}

#[test]
fn a_single_wake_wakes_one_of_the_threads_waiting_and_a_wake_all_of_them() {
    let (pid, key) = (new_pid(), super::super::KEY_WAKE | 0x40);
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
    let (pid, other) = (new_pid(), new_pid());
    let key = super::super::KEY_WAKE | 0x40;
    let keys = [super::super::KEY_ANY];
    let _ = park(Duration::ZERO);
    let _runner = interest(pid, &keys);
    wake_one(pid, key);
    assert!(park(Duration::ZERO));
    wake_one(other, key);
    assert!(!park(Duration::ZERO), "not another process's");
}

#[test]
fn a_thread_woken_under_the_lock_it_takes_back_is_woken_when_the_lock_is_given_up() {
    let (pid, key) = (new_pid(), super::super::KEY_WAKE | 0x40);
    let lock = BigLock::new();
    let (ready, is_ready) = channel();
    let (done, is_done) = channel();
    let thread = sleeper(pid, key, Some(lock.clone()), ready, done);
    asleep(&is_ready.recv_timeout(LOST).unwrap(), &is_done);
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

/// #1545: another process's request is for a thread that sleeps, not one
/// that waits on paper only (it looks, or a callback made from its look
/// runs the program's code).
#[test]
fn a_wake_for_a_process_goes_to_a_thread_that_sleeps_before_one_that_does_not() {
    let (pid, key) = (new_pid(), super::super::KEY_WAKE | 0x40);
    let _ = park(Duration::ZERO);
    // This thread's waits, awake: on so many keys that the first one
    // found would be one of them.
    let keys: Vec<u64> = (1..=64).map(|n| key + n).collect();
    let awake = interest(pid, &keys);
    let lock = BigLock::new();
    let (ready, is_ready) = channel();
    let (done, is_done) = channel();
    let thread = sleeper(pid, key, Some(lock), ready, done);
    asleep(&is_ready.recv_timeout(LOST).unwrap(), &is_done);
    wake_one_of_process(pid);
    assert!(ended(&is_done));
    thread.join().unwrap();
    // Nobody sleeps: one that waits is told, and does not sleep past it.
    wake_one_of_process(pid);
    assert!(park(LOST), "told before it slept");
    drop(awake);
}

/// #1545: the thread woken for a request may be leaving its wait: the
/// request is then another's, that sleeps.
#[test]
fn what_another_process_asked_is_handed_on_by_a_thread_that_leaves_its_wait() {
    use crate::win32::remote::{self, testing::{a_process, ask_from_another}};
    let ctx = crate::win32::ApiContext::default();
    let pid = a_process(&ctx);
    let key = super::super::KEY_WAKE | 0x40;
    let asked = ask_from_another(pid);
    let (ready, is_ready) = channel();
    let (done, is_done) = channel();
    let thread = sleeper(pid, key, Some(BigLock::new()), ready, done);
    asleep(&is_ready.recv_timeout(LOST).unwrap(), &is_done);
    remote::hand_on(&ctx);
    assert!(ended(&is_done), "the one that sleeps was woken for it");
    thread.join().unwrap();
    remote::serve_synced(&ctx, &mut crate::win32::nt6::testing::Sparse::new(4));
    assert!(asked.wait());
    // Nothing is asked of it any more: nobody is woken.
    let before = now();
    remote::hand_on(&ctx);
    assert_eq!(notified(before), 0);
    remote::close(pid);
}

/// #3029: `ask_from_another` returns only once the ask's own wake of the
/// process has been made, so a waiter registered after it is not woken
/// before `hand_on`.
#[test]
fn ask_from_another_has_made_its_wake_when_it_returns() {
    use crate::win32::remote::{self, testing::{a_process, ask_from_another}};
    let key = super::super::KEY_WAKE | 0x40;
    let keys = [key];
    let _ = park(Duration::ZERO);
    for _ in 0..32 {
        let ctx = crate::win32::ApiContext::default();
        let pid = a_process(&ctx);
        let leaving = interest(pid, &keys);
        let asked = ask_from_another(pid);
        let woke_before_return = park(Duration::ZERO);
        drop(leaving);
        remote::serve_synced(&ctx, &mut crate::win32::nt6::testing::Sparse::new(4));
        assert!(asked.wait());
        remote::close(pid);
        assert!(woke_before_return, "ask_from_another returned before the ask's wake");
    }
}

#[test]
fn a_thread_woken_under_another_lock_or_none_is_woken_at_once() {
    let (pid, key) = (new_pid(), super::super::KEY_WAKE | 0x40);
    let (theirs, mine) = (BigLock::new(), BigLock::new());
    for held in [true, false] {
        let (ready, is_ready) = channel();
        let (done, is_done) = channel();
        let thread = sleeper(pid, key, Some(theirs.clone()), ready, done);
        asleep(&is_ready.recv_timeout(LOST).unwrap(), &is_done);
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
