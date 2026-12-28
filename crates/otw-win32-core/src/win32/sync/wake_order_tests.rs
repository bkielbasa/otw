//! A wake is for the threads asleep when it is made (#2003), as Windows
//! does it (probe `condwake2003`), through the calls. The rules
//! themselves are pinned in `wakes_tests.rs` (#2525).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::run_tests::{Flat, Threads};
use super::*;
use crate::win32::native::SRW_EXCLUSIVE;

const CV: u32 = 0x60;
const LOCK: u32 = 0x40;
/// Where thread 2 counts the sleeps it was woken from.
const WOKEN: u32 = 0x80;

fn sleep(ctx: &ApiContext, threads: &mut Threads<'_>, timeout: u32) -> u32 {
    crate::win32::modern::dispatch(ctx, threads, "SleepConditionVariableSRW", &[CV, LOCK, timeout, 0]).unwrap().value
}

/// Thread 2 took the lock and sleeps on the condition variable, off the
/// CPU; whenever woken it counts that, gives the lock up and sleeps on.
/// Thread 1 runs, with the lock.
fn thread_2_asleep(ctx: &ApiContext) -> Threads<'_> {
    let mut threads = Threads {
        memory: Flat(vec![0; 0x100], 2, 0),
        ctx,
        waiting: vec![2],
        run: |ctx, threads| {
            while sleep(ctx, threads, INFINITE) != 0 {
                let count = threads.read_u32(WOKEN).unwrap();
                threads.write_u32(WOKEN, count + 1).unwrap();
            }
            ThreadRun::Waiting
        },
    };
    threads.write_u32(LOCK, SRW_EXCLUSIVE).unwrap();
    sleep(ctx, &mut threads, INFINITE);
    threads.memory.1 = 1;
    threads.write_u32(LOCK, SRW_EXCLUSIVE).unwrap();
    threads
}

#[test]
fn a_thread_that_wakes_another_and_sleeps_does_not_take_its_own_wake() {
    // GIMP 3's end of a stroke: its first thread wakes the paint thread
    // and sleeps on the same condition variable, 10 ms at a time, until
    // that is done. It took the wake itself, and the paint thread slept
    // for good.
    let ctx = ApiContext::default();
    let mut threads = thread_2_asleep(&ctx);
    wake(&ctx, CV, false);
    assert_eq!(sleep(&ctx, &mut threads, 10), 0, "nobody woke thread 1");
    assert_eq!(ctx.shared.borrow().last_error, 1460, "ERROR_TIMEOUT");
    assert_eq!(threads.read_u32(WOKEN), Some(1), "thread 2 was woken, once");
}

#[test]
fn a_wake_nobody_waits_for_is_not_kept() {
    let ctx = ApiContext::default();
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 1, 0), ctx: &ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
    threads.write_u32(LOCK, SRW_EXCLUSIVE).unwrap();
    wake(&ctx, CV, false);
    assert_eq!(sleep(&ctx, &mut threads, 0), 0);
    assert_eq!(threads.read_u32(LOCK), Some(SRW_EXCLUSIVE), "the lock taken back");
}

#[test]
fn two_wakes_of_one_sleeper_wake_it_once() {
    let ctx = ApiContext::default();
    let mut threads = thread_2_asleep(&ctx);
    wake(&ctx, CV, false);
    wake(&ctx, CV, false);
    assert_eq!(sleep(&ctx, &mut threads, 10), 0, "the second is not thread 1's");
    assert_eq!(threads.read_u32(WOKEN), Some(1), "nor thread 2's next sleep's");
}
