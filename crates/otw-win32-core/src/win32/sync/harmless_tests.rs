//! What the slow look finds is counted as a lost wake only where one is
//! lost (#2323). No clock: the sleep is one of no length, said to be the
//! slow look's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A sleep of this thread that ran out at the slow look's limit.
fn runs_out() {
    assert!(!kobj::park(std::time::Duration::ZERO));
    slept(false, true);
}

/// (Lost wakes, harmless finds) counted by `find`.
fn counted(find: impl FnOnce()) -> (u32, u32) {
    let before = (fallbacks_of_this_thread().0, harmless_finds_of_this_thread());
    find();
    (fallbacks_of_this_thread().0 - before.0, harmless_finds_of_this_thread() - before.1)
}

const ADDRESS: u64 = 0x5000;

/// A process with the wakes of `ADDRESS` as given, and a wait on it that
/// began at none.
fn address(all: u64, single: u32) -> (ApiContext, Wait) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
    let mut wakes = super::super::wakes::Wakes::default();
    let arrival = wakes.arrive(1);
    for _ in 0..single {
        assert!(wakes.wake_one());
    }
    for _ in 0..all {
        wakes.wake_all();
    }
    ctx.shared.borrow_mut().sync.wakes.insert(ADDRESS, wakes);
    (ctx, Wait { address: ADDRESS, wake_key: ADDRESS, arrival, ..Wait::default() })
}

fn why(ctx: &ApiContext, wait: &Wait) -> Option<&'static str> {
    let shared = ctx.shared.borrow();
    address_harmless(&shared.sync, shared.pid, wait)
}

#[test]
fn a_find_no_wake_was_sent_for_is_a_lost_one() {
    let (ctx, _) = address(0, 0);
    runs_out();
    assert_eq!(counted(|| found_own(&ctx, 1, &Wait::default(), None, "an object")), (1, 0));
    // Once for a sleep.
    assert_eq!(counted(|| found_own(&ctx, 1, &Wait::default(), None, "an object")), (0, 0));
}

#[test]
fn a_find_whose_wake_came_as_the_sleep_ran_out_is_harmless() {
    let (ctx, _) = address(0, 0);
    let pid = ctx.shared.borrow().pid;
    let _waits = kobj::interest(pid, &[kobj::KEY_HANDLE | 4]);
    runs_out();
    kobj::wake(pid, kobj::KEY_HANDLE | 4);
    assert_eq!(counted(|| found_own(&ctx, 1, &Wait::default(), None, "an object")), (0, 1));
    // (The wake taken.)
    assert!(kobj::park(std::time::Duration::ZERO));
}

#[test]
fn a_timer_known_to_come_due_just_after_the_slow_look_is_harmless() {
    // Firefox's timer thread: an event and a timer, due 1 ms past the
    // slow look's second.
    let (ctx, _) = address(0, 0);
    let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
    let timer = create_timer(&ctx, false, None, false);
    let wait = Wait { handles: vec![event, timer], ..Wait::default() };
    assert!(timer_harmless(&ctx, &wait, 1, Some(5001), 5002).is_some());
    // Set to that time only in the sleep, its wake lost (#2323); not yet
    // due; and the event.
    assert_eq!(timer_harmless(&ctx, &wait, 1, None, 5002), None);
    assert_eq!(timer_harmless(&ctx, &wait, 1, Some(9000), 5002), None);
    assert_eq!(timer_harmless(&ctx, &wait, 0, Some(5001), 5002), None);
}

#[test]
fn a_changed_value_nobody_woke_the_address_for_is_harmless() {
    let (ctx, wait) = address(0, 0);
    assert_eq!(why(&ctx, &wait), None, "only after a slow look");
    runs_out();
    let harmless = why(&ctx, &wait);
    assert!(harmless.is_some());
    assert_eq!(counted(|| found_own(&ctx, 1, &wait, harmless, "its address's value")), (0, 1));
}

#[test]
fn a_wake_of_the_address_that_did_not_come_is_a_lost_one() {
    // Of all its waiters, and of one with no other waiter on its way.
    for (all, single) in [(1, 0), (0, 1)] {
        let (ctx, wait) = address(all, single);
        runs_out();
        assert_eq!(why(&ctx, &wait), None, "{all} {single}");
        assert_eq!(counted(|| found_own(&ctx, 1, &wait, None, "a wake-up of its address")), (1, 0));
    }
}

#[test]
fn a_single_wake_another_waiter_was_woken_for_is_harmless() {
    let (ctx, wait) = address(0, 1);
    let pid = ctx.shared.borrow().pid;
    let (ready, is_ready) = ::std::sync::mpsc::channel();
    let (go, goes) = ::std::sync::mpsc::channel::<()>();
    let other = ::std::thread::spawn(move || {
        let _waits = kobj::interest(pid, &[kobj::KEY_WAKE | ADDRESS]);
        kobj::errand::look_begins();
        ready.send(()).unwrap();
        // (Woken, it has not looked yet.)
        let _ = goes.recv();
    });
    is_ready.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    runs_out();
    assert_eq!(why(&ctx, &wait), None, "not woken");
    kobj::wake_one(pid, kobj::KEY_WAKE | ADDRESS);
    assert!(why(&ctx, &wait).is_some());
    go.send(()).unwrap();
    other.join().unwrap();
}
