//! A wake one thread gets for its whole process is done or passed on
//! (#2323). The order is forced: every thread says when it is where the
//! test needs it. No clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{interest, park, wake, KEY_THREAD};
use super::*;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

/// Long enough that a wake lost fails the test, not hangs it.
const LOST: Duration = Duration::from_secs(10);

/// A thread of process `pid` that has looked for its process and waits
/// for `keys`: how its sleep ended.
fn sleeper(pid: u32, keys: Vec<u64>) -> Receiver<bool> {
    let (ready, is_ready) = channel();
    let (done, is_done): (Sender<bool>, _) = channel();
    std::thread::spawn(move || {
        let _waits = interest(pid, &keys);
        look_begins();
        ready.send(()).unwrap();
        let _ = done.send(park(LOST));
    });
    is_ready.recv_timeout(LOST).unwrap();
    is_done
}

fn woken(done: &Receiver<bool>) -> bool {
    done.recv_timeout(2 * LOST).expect("the sleep's end")
}

/// Whether a wake was sent to this thread since it last asked (its wake
/// taken).
fn woken_now() -> bool {
    park(Duration::ZERO)
}

fn give_to(pid: u32, key: u64) {
    unpark_picked(|registry, unpark| give(registry, pid, key, unpark));
}

#[test]
fn an_errand_not_done_is_another_threads_when_its_wait_ends() {
    for key in KEYS {
        let pid = crate::win32::tid::next_id();
        let errands = errands(pid);
        // (The keys registered for longer than its own: it is first.)
        let keys = [key];
        let own = interest(pid, &keys);
        look_begins();
        let other = sleeper(pid, vec![key]);
        give_to(pid, key);
        assert!(woken_now(), "given to the first that waits");
        assert!(has_errand());
        drop(own);
        drop(errands);
        assert!(!has_errand());
        assert!(woken(&other), "key {key:#x}");
    }
}

#[test]
fn an_errand_done_is_not_passed_on() {
    let pid = crate::win32::tid::next_id();
    let own = interest(pid, &[KEY_SOCKET]);
    look_begins();
    give_to(pid, KEY_SOCKET);
    assert!(woken_now());
    // Its next look, then its end: the one that would be next, this
    // thread again, gets nothing.
    look_begins();
    assert!(!has_errand());
    hand_on(pid);
    assert!(!woken_now());
    drop(own);
}

#[test]
fn a_sleeping_thread_is_woken_to_watch_only_where_none_does() {
    let pid = crate::win32::tid::next_id();
    // Asleep since before there was something to watch for.
    let other = sleeper(pid, vec![KEY_THREAD | 1]);
    let watcher = interest(pid, &[KEY_SOCKET]);
    watch(pid, KEY_SOCKET);
    assert!(other.try_recv().is_err(), "this thread watches");
    drop(watcher);
    watch(pid, KEY_SOCKET);
    assert!(woken(&other));
}

#[test]
fn a_thread_that_does_not_look_for_its_process_is_not_woken_to_watch() {
    // Suspended in its wait (`hand_on`): it would sleep on.
    let pid = crate::win32::tid::next_id();
    let own = interest(pid, &[KEY_THREAD | 1]);
    look_begins();
    watch(pid, KEY_SOCKET);
    assert!(woken_now());
    hand_on(pid);
    watch(pid, KEY_SOCKET);
    assert!(!woken_now());
    drop(own);
}

#[test]
fn a_thread_that_leaves_wakes_another_of_its_process_that_waits_never_itself() {
    // (The sound's keeper as its wait ends, #2929.)
    let pid = crate::win32::tid::next_id();
    let own = interest(pid, &[KEY_THREAD | 1]);
    look_begins();
    // It alone waits: nobody to wake.
    let elsewhere = crate::win32::tid::next_id();
    let stranger = sleeper(elsewhere, vec![KEY_THREAD | 1]);
    wake_watcher(pid);
    assert!(!woken_now());
    assert!(stranger.try_recv().is_err(), "another process's thread sleeps on");
    let other = sleeper(pid, vec![KEY_THREAD | 2]);
    wake_watcher(pid);
    assert!(woken(&other));
    assert!(!woken_now());
    drop(own);
    wake(elsewhere, KEY_THREAD | 1);
    assert!(woken(&stranger));
}

#[test]
fn a_wake_sent_as_the_sleep_ran_out_is_known_to_have_come() {
    let (pid, key) = (crate::win32::tid::next_id(), KEY_THREAD | 1);
    let keys = [key];
    let own = interest(pid, &keys);
    assert!(!woken_now());
    assert!(!woken_since_sleep(), "none came");
    wake(pid, key);
    assert!(woken_since_sleep());
    // It counts for that sleep alone.
    assert!(woken_now());
    assert!(!woken_now());
    assert!(!woken_since_sleep());
    drop(own);
}

#[test]
fn a_thread_woken_that_has_not_looked_is_told_from_one_that_has() {
    let (pid, key) = (crate::win32::tid::next_id(), KEY_THREAD | 1);
    let (woke, is_woken) = channel();
    let (look, looks) = channel::<()>();
    let (looked, has_looked) = channel();
    let (ready, is_ready) = channel();
    let other = std::thread::spawn(move || {
        let keys = [key];
        let _waits = interest(pid, &keys);
        look_begins();
        ready.send(()).unwrap();
        woke.send(park(LOST)).unwrap();
        looks.recv().unwrap();
        look_begins();
        looked.send(()).unwrap();
        looks.recv().unwrap();
    });
    is_ready.recv_timeout(LOST).unwrap();
    assert!(!another_woken(pid, key));
    wake(pid, key);
    assert!(is_woken.recv_timeout(2 * LOST).unwrap());
    assert!(another_woken(pid, key));
    look.send(()).unwrap();
    has_looked.recv_timeout(LOST).unwrap();
    assert!(!another_woken(pid, key));
    look.send(()).unwrap();
    other.join().unwrap();
}
