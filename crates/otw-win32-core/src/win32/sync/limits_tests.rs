//! Whose time limit a call gets: its own, or the first call's if it is made
//! again (#2631). (The calls themselves: `limit_tests`.)

use super::super::limit_testing::{back_on_the_cpu, hold_clocks, pass, Worker};
use super::*;
use crate::win32::clock::uptime_ms;

/// A call with the limit `ms` that waits `piece` ms at most: whether it was
/// made again, and what was left of its limit as it began.
fn wait_in(ctx: &ApiContext, worker: &mut Worker, call: &'static str, args: &[u64], ms: u32, piece: u32) -> (bool, u32) {
    limited(ctx, worker, call, args, |_| ms, |memory, limit| {
        let left = limit.left();
        pause(ctx, memory, left.min(piece));
        (limit.again(), left)
    })
}

#[test]
fn the_call_made_again_has_the_first_ones_limit() {
    hold_clocks();
    let (ctx, mut worker) = (ApiContext::default(), Worker::new(4));
    let began = uptime_ms();
    assert_eq!(wait_in(&ctx, &mut worker, "a", &[1], 100, 10), (false, 100));
    back_on_the_cpu(&ctx, &mut worker);
    let took = uptime_ms() - began;
    assert!((10..=11).contains(&took), "{took} ms");
    // Off the CPU again in a later step (what `reckon` would say is not
    // asked).
    assert_eq!(wait_in(&ctx, &mut worker, "a", &[1], 7, 20), (true, 100 - took as u32));
    pass(1000);
    back_on_the_cpu(&ctx, &mut worker);
    // Long over: nothing left, never less than nothing.
    assert_eq!(wait_in(&ctx, &mut worker, "a", &[1], 7, 20), (true, 0));
}

#[test]
fn another_call_has_a_limit_of_its_own() {
    for (call, args) in [("b", [1]), ("a", [2])] {
        hold_clocks();
        let (ctx, mut worker) = (ApiContext::default(), Worker::new(4));
        wait_in(&ctx, &mut worker, "a", &[1], 100, 10);
        back_on_the_cpu(&ctx, &mut worker);
        assert_eq!(wait_in(&ctx, &mut worker, call, &args, 50, 10), (false, 50), "{call}{args:?}");
    }
}

#[test]
fn a_call_that_ended_leaves_nothing_to_the_next_one() {
    hold_clocks();
    let ctx = ApiContext::default();
    let thread = crate::win32::tid::next_id();
    let mut worker = Worker::of(4, thread);
    wait_in(&ctx, &mut worker, "a", &[1], 100, 10);
    back_on_the_cpu(&ctx, &mut worker);
    // Made again, it ends without waiting on.
    assert!(limited(&ctx, &mut worker, "a", &[1], |_| 0, |_, limit| limit.again()));
    assert!(ctx.shared.borrow().sync.limits.is_empty());
    assert_eq!(wait_in(&ctx, &mut worker, "a", &[1], 100, 10), (false, 100));
    // The thread ends off the CPU.
    assert!(!ctx.shared.borrow().sync.limits.is_empty());
    thread_exited(&ctx, thread, 0);
    assert!(ctx.shared.borrow().sync.limits.is_empty());
}

#[test]
fn a_call_made_by_another_keeps_both_limits() {
    // NtRemoveIoCompletion's wait is GetQueuedCompletionStatus'.
    hold_clocks();
    let (ctx, mut worker) = (ApiContext::default(), Worker::new(4));
    let both = |worker: &mut Worker| {
        limited(&ctx, worker, "outer", &[1], |_| 100, |memory, outer| {
            let inner = limited(&ctx, memory, "inner", &[2], |_| 60, |memory, inner| {
                pause(&ctx, memory, 10);
                (inner.again(), inner.left())
            });
            (outer.again(), outer.left(), inner)
        })
    };
    let began = uptime_ms();
    assert_eq!(both(&mut worker), (false, 100, (false, 60)));
    back_on_the_cpu(&ctx, &mut worker);
    let took = (uptime_ms() - began) as u32;
    assert_eq!(both(&mut worker), (true, 100 - took, (true, 60 - took)));
}

#[test]
fn a_wait_without_a_limit_never_ends_and_one_woken_goes_on_for_the_rest() {
    hold_clocks();
    let mut endless = Limit::new(INFINITE);
    let mut limit = Limit::new(100);
    let longest = Limit::new(INFINITE - 1);
    assert_eq!(longest.left(), INFINITE - 1, "the longest time is still a limit");
    pass(40);
    endless.go_on();
    limit.go_on();
    assert_eq!((endless.ms(), endless.over()), (INFINITE, false));
    assert_eq!((limit.ms(), limit.over()), (60, false));
    pass(59);
    assert!(!limit.over());
    pass(1);
    assert!(limit.over());
    assert_eq!(longest.left(), INFINITE - 1 - 100);
}
