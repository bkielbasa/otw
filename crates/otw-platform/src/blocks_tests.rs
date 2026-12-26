//! The blocking primitives count themselves per place and per thread
//! (#2318).

use super::*;
use crate::sync::{Condvar, Mutex};

/// What the calling thread counted of each kind.
fn own() -> [u64; KINDS] {
    KIND_OF.map(of_this_thread)
}

fn since(before: [u64; KINDS], kind: Kind) -> u64 {
    of_this_thread(kind) - before[kind as usize]
}

/// How many of `kind` were counted at line `line` of this file.
fn at(kind: Kind, line: u32) -> u64 {
    counted().into_iter().filter(|(k, place, _)| *k == kind && place.file().ends_with("blocks_tests.rs") && place.line() == line).map(|(_, _, n)| n).sum()
}

#[test]
fn a_notify_and_a_wait_are_counted_at_their_callers_place_and_for_their_thread() {
    switch_on();
    let before = own();
    let condition = Condvar::new();
    let lock = Mutex::new(());
    let line = line!() + 1;
    condition.notify_one();
    condition.notify_all();
    let (guard, _) = condition.wait_timeout(lock.lock().unwrap(), core::time::Duration::ZERO).unwrap();
    drop(guard);
    assert_eq!(since(before, Kind::NotifyOne), 1);
    assert_eq!(since(before, Kind::NotifyAll), 1);
    assert_eq!(since(before, Kind::TimedWait), 1);
    assert_eq!(since(before, Kind::Wait), 0);
    assert_eq!(since(before, Kind::Contended), 0, "a free lock is not a contended one");
    // (Its place: this file's line, not the library's own.)
    assert_eq!(at(Kind::NotifyOne, line), 1);
    assert_eq!(at(Kind::NotifyAll, line + 1), 1);
    assert_eq!(at(Kind::TimedWait, line + 2), 1);
}

#[test]
fn a_sleep_a_yield_and_a_park_are_counted() {
    switch_on();
    let before = own();
    crate::thread::sleep(core::time::Duration::ZERO);
    crate::thread::yield_now();
    crate::thread::park_timeout(core::time::Duration::ZERO);
    assert_eq!((since(before, Kind::Sleep), since(before, Kind::Yield), since(before, Kind::Park)), (1, 1, 1));
}

#[test]
fn a_lock_another_thread_holds_is_counted_as_contended() {
    switch_on();
    let lock = std::sync::Arc::new(Mutex::new(0));
    let held = lock.lock().unwrap();
    let other = lock.clone();
    let line = line!() + 3;
    let waiter = std::thread::spawn(move || {
        let before = own();
        let mut guard = other.lock().unwrap();
        *guard += 1;
        since(before, Kind::Contended)
    });
    // The lock is kept until the waiter's place shows its wait (counted
    // before it sleeps): no clock, a bound of looks.
    let mut waited = false;
    for _ in 0..200_000 {
        if at(Kind::Contended, line) != 0 {
            waited = true;
            break;
        }
        std::thread::yield_now();
    }
    drop(held);
    assert_eq!(waiter.join().unwrap(), 1);
    assert!(waited, "the wait was counted while the lock was held");
    assert_eq!(*lock.lock().unwrap(), 1);
}

#[test]
fn nothing_is_counted_for_a_thread_that_did_nothing() {
    switch_on();
    assert_eq!(std::thread::spawn(own).join().unwrap(), [0; KINDS]);
}
