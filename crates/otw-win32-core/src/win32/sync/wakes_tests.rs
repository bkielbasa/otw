//! A wake-up is for a thread that waits when it is made, or for nobody
//! (#2525). The replay takes turns on one CPU: a wait that nothing ends
//! comes off the CPU, and one that was woken is over when its call is
//! made again. No clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::run_tests::{Flat, Threads};
use super::super::*;
use super::Wakes;

const WINDOWS: &str = include_str!("../testdata/wake2525-windows.txt");
const ADDRESS: u64 = 0x40;
const CONDITION: u64 = 0x60;
const LATER: u32 = 9;

/// `thread` waits (or makes its wait again); whether it waits still.
fn waits(ctx: &ApiContext, thread: u32, key: u64) -> bool {
    let mut threads = Threads { memory: Flat(vec![0; 0x100], thread, 0), ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
    if key == ADDRESS {
        assert!(wait_on_address(ctx, &mut threads, key, vec![0; 4], INFINITE));
    } else {
        nap(ctx, &mut threads, key, INFINITE);
    }
    ctx.shared.borrow().sync.waits.contains_key(&thread)
}

#[test]
fn wakes_reach_whom_they_reach_on_windows() {
    let mut waits_checked = 0;
    let mut woke_checked = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let ctx = ApiContext::default();
        let key = if line.starts_with("address") { ADDRESS } else { CONDITION };
        let words: Vec<&str> = line.split(' ').collect();
        // `KIND N waiters M wakes later = 0 1460` / `... woke W of N`
        if let Ok(waiters) = words[1].parse::<u32>() {
            let wakes: u32 = words[3].parse().unwrap();
            for thread in 2..2 + waiters {
                assert!(waits(&ctx, thread, key), "{line}");
            }
            for _ in 0..wakes {
                wake(&ctx, key, false);
            }
            if words[5] == "later" {
                assert_eq!(words[7], "0", "{line}");
                assert!(waits(&ctx, LATER, key), "{line}: a wake made before it is not its own");
                waits_checked += 1;
            }
            let woken = (2..2 + waiters).filter(|&thread| !waits(&ctx, thread, key)).count();
            if words[5] == "woke" {
                assert_eq!(woken.to_string(), words[6], "{line}");
                woke_checked += 1;
            }
            continue;
        }
        // Wakes with nobody waiting, then a wait.
        match line.split(" = ").next().unwrap() {
            "address none" => {}
            "address another's" => wake(&ctx, ADDRESS + 4, false),
            what if what.ends_with("five singles") => (0..5).for_each(|_| wake(&ctx, key, false)),
            what if what.ends_with("all") => wake(&ctx, key, true),
            _ => wake(&ctx, key, false),
        }
        assert!(ctx.shared.borrow().sync.wakes.is_empty(), "{line}: nothing is kept");
        assert!(waits(&ctx, 2, key), "{line}");
        waits_checked += 1;
    }
    assert_eq!((waits_checked, woke_checked), (16, 6));
}

#[test]
fn a_thread_that_came_later_leaves_the_wake_to_the_one_it_is_for() {
    // Thread 2 is woken and has not run yet; thread 3 comes to wait. It
    // took the wake: it went on for nothing, and thread 2 slept on.
    let ctx = ApiContext::default();
    assert!(waits(&ctx, 2, ADDRESS));
    wake(&ctx, ADDRESS, false);
    assert!(waits(&ctx, 3, ADDRESS), "thread 3 sleeps");
    assert!(!waits(&ctx, 2, ADDRESS), "thread 2 is woken");
    // The next is thread 3's.
    wake(&ctx, ADDRESS, false);
    assert!(!waits(&ctx, 3, ADDRESS));
    assert!(ctx.shared.borrow().sync.wakes.is_empty());
}

#[test]
fn a_thread_that_ends_in_its_wait_holds_no_wake_back() {
    let ctx = ApiContext::default();
    assert!(waits(&ctx, 2, ADDRESS));
    assert!(waits(&ctx, 3, ADDRESS));
    thread_exited(&ctx, 2, 0);
    wake(&ctx, ADDRESS, false);
    wake(&ctx, ADDRESS, false);
    assert!(!waits(&ctx, 3, ADDRESS));
    assert!(ctx.shared.borrow().sync.wakes.is_empty());
}

#[test]
fn a_thread_that_goes_on_to_another_wait_is_counted_there_only() {
    let ctx = ApiContext::default();
    assert!(waits(&ctx, 2, ADDRESS));
    assert!(waits(&ctx, 2, CONDITION));
    let counted: Vec<u64> = ctx.shared.borrow().sync.wakes.keys().copied().collect();
    assert_eq!(counted, [CONDITION]);
}

#[test]
fn a_wake_left_behind_stays_only_for_a_waiter_that_may_take_it() {
    let mut wakes = Wakes::default();
    assert!(!wakes.wake_one(), "nobody waits");
    let first = wakes.arrive(1);
    assert!(wakes.wake_one());
    assert!(!wakes.wake_one(), "its one waiter has a wake");
    let second = wakes.arrive(2);
    assert!(wakes.has_one_for(first) && !wakes.has_one_for(second));
    assert_eq!(wakes.left(), Some(false), "not for all that wait");
    // The first ends for another reason (its time was up): its wake goes.
    wakes.leave(1);
    assert_eq!(wakes.left(), None);
    // The second is still woken by the next: nothing holds it back.
    assert!(wakes.wake_one());
    assert_eq!(wakes.left(), Some(true));
    assert!(wakes.take(second));
    wakes.leave(2);
    assert!(wakes.nobody_waits());

    // Two that waited, two wakes: the one that ends early leaves the
    // other's.
    let (third, fourth) = (wakes.arrive(3), wakes.arrive(4));
    assert!(wakes.wake_one() && wakes.wake_one());
    wakes.leave(3);
    assert!(wakes.has_one_for(fourth));
    assert!(third < fourth);
    // A wake of all takes the single ones with it.
    wakes.wake_all();
    assert_eq!((wakes.all, wakes.left()), (1, None));
}
