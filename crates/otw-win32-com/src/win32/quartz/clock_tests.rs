#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::iface::{self, Iface};
use super::super::test_support::*;
use super::*;

fn advise(cookie: u32, when: i64, period: i64) -> Advise {
    Advise { cookie, when, period, handle: u64::from(cookie) }
}

#[test]
fn what_is_due_is_signalled_once_or_every_period() {
    let mut clock = Clock { advises: vec![advise(1, 50 * MS, 0), advise(2, 20 * MS, 30 * MS)], ..Default::default() };
    assert_eq!(clock.due(10 * MS), (vec![], 10));
    assert_eq!(clock.due(20 * MS), (vec![(2, true)], 30));
    assert_eq!(clock.due(50 * MS), (vec![(1, false), (2, true)], 30));
    // Three periods slept through are one signal.
    assert_eq!(clock.due(175 * MS), (vec![(2, true)], 25));
    // Part of a millisecond is waited for whole.
    assert_eq!(clock.due(199 * MS + 1).1, 1);
    clock.advises.clear();
    assert_eq!(clock.due(200 * MS), (vec![], INFINITE));
}

#[test]
fn the_clock_takes_and_refuses_what_windows_does() {
    // Round clock, run 52491452954.
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut world = World::new(&ctx, ptr);
        let clock = world.create("E436EBB1-524F-11CE-9F53-0020AF0BA770", 0, iface::IID_IREFERENCE_CLOCK).unwrap();
        let mut call = |method: &str, args: &[u64]| world.call(clock, Iface::Clock, method, args);
        let cookie = AT + 0x50;
        assert_eq!(call("AdviseTime", &[0, 0, 5, cookie]), E_INVALIDARG);
        assert_eq!(call("AdviseTime", &[u64::MAX, 0, 5, cookie]), E_INVALIDARG);
        assert_eq!(call("AdviseTime", &[i64::MAX as u64, 0, 5, cookie]), E_INVALIDARG);
        assert_eq!(call("AdviseTime", &[1, 0, 5, 0]), E_POINTER);
        assert_eq!(call("AdvisePeriodic", &[0, 10, 5, cookie]), E_INVALIDARG);
        assert_eq!(call("AdvisePeriodic", &[10, 0, 5, cookie]), E_INVALIDARG);
        assert_eq!(call("Unadvise", &[0]), S_FALSE);
        // Far off (a base above 32 bits), then taken back.
        assert_eq!(call("AdviseTime", &[1 << 62, 1 << 40, 5, cookie]), S_OK);
        let number = world.ptr_at(cookie);
        assert_ne!(number, 0);
        assert_eq!(world.call(clock, Iface::Clock, "Unadvise", &[number]), S_OK);
        assert_eq!(world.call(clock, Iface::Clock, "Unadvise", &[number]), S_FALSE);
    }
}

#[test]
fn the_clocks_thread_signals_a_time_past_at_once_and_ends_with_the_clock() {
    let ctx = context(8);
    let mut world = World::new(&ctx, 8);
    let clock = world.create("E436EBB1-524F-11CE-9F53-0020AF0BA770", 0, iface::IID_IREFERENCE_CLOCK).unwrap();
    let event = Mem::new(&ctx, &mut world).new_event(false, false);
    assert_eq!(world.call(clock, Iface::Clock, "AdviseTime", &[1, 0, u64::from(event), AT + 0x50]), S_OK);
    assert_eq!(world.call(clock, Iface::Clock, "AdvisePeriodic", &[1, 1 << 60, 0x500, AT + 0x58]), S_OK);
    assert_eq!(world.threads.len(), 1, "one thread for both");
    world.waiting = Some(Box::new(move |world| {
        assert_eq!(world.waits, 1, "it ends");
        world.call(clock, Iface::Clock, "Release", &[]);
    }));
    world.run_threads();
    assert!(world.events[&u64::from(event)].0);
    assert_eq!(world.released, [0x500]);
    assert_eq!(world.events.len(), 1, "the thread's own event is closed");
}
