//! PulseEvent releases a thread asleep on a CPU of its own (#2536): the
//! event is pulsed from inside the wait's sleep, after its last look, by
//! another thread of the program or another process (`Queues`: no slow
//! look, sleeps counted, not timed). Which waits of several a pulse
//! releases is in `pulse_tests`.

use super::super::run_tests::Flat;
use super::*;
use crate::win32::kobj;

/// Every other call that signals an object (#2632).
#[path = "asleep_settle_tests.rs"]
mod signalled;

const HANDLES: u32 = 0x1000;
const TIMEOUT: u32 = 0x102;

/// A process of `ptr`-byte pointers.
fn sized(ptr: u32) -> ApiContext {
    let ctx = process();
    let pid = kobj::with(|k| k.new_pid(1, false));
    ctx.shared.borrow_mut().x64 = ptr == 8;
    ctx.shared.borrow_mut().pid = pid;
    ctx
}

/// The process ends: one that runs holds a slot in window handles, of
/// which there are few.
fn ends(pid: u32) {
    kobj::end(pid, 0);
}

/// `name(args)` by another thread of `ctx`'s process.
fn other(ctx: &ApiContext, name: &str, args: &[u32]) -> u32 {
    dispatch(ctx, &mut Flat(vec![0; 0x100], OTHER, 0), name, args).expect("a call").value
}

fn event(ctx: &ApiContext, name: Option<&str>, manual: bool) -> u32 {
    create(ctx, name.map(str::to_owned), Object::Event { manual, signaled: false })
}

/// What `call` returns when `act` is done in its sleep, and its sleeps
/// (ended by a wake, by time). `handles` are at `HANDLES`.
fn asleep(ctx: &ApiContext, ptr: u32, call: (&str, &[u32]), handles: &[u32], act: impl FnOnce(&ApiContext) + 'static) -> (u32, (u32, u32)) {
    let mut thread = Queues::new(ctx, u32::MAX, |_| {}, false);
    thread.ptr = ptr;
    for (at, handle) in (0u32..).zip(handles) {
        thread.write_u32(HANDLES + at * ptr, *handle).unwrap();
    }
    thread.in_sleep.push_back(Box::new(act));
    let result = dispatch(ctx, &mut thread, call.0, call.1).expect("a wait").value;
    (result, thread.parks())
}

/// The waits a pulse of their one event ends.
const WAITS: [&str; 6] = ["WaitForSingleObject", "WaitForSingleObjectEx", "WaitForMultipleObjects", "WaitForMultipleObjectsEx", "MsgWaitForMultipleObjects", "MsgWaitForMultipleObjectsEx"];

fn arguments(name: &str, event: u32) -> Vec<u32> {
    match name {
        "WaitForSingleObject" => vec![event, INFINITE],
        "WaitForSingleObjectEx" => vec![event, INFINITE, 1],
        "WaitForMultipleObjects" => vec![1, HANDLES, 0, INFINITE],
        "WaitForMultipleObjectsEx" => vec![1, HANDLES, 1, INFINITE, 1],
        "MsgWaitForMultipleObjects" => vec![1, HANDLES, 0, INFINITE, 0x1CFF],
        _ => vec![1, HANDLES, INFINITE, 0x1CFF, 2],
    }
}

/// What comes right after the pulse, still in the waiter's sleep, does
/// not change how its wait ended.
#[test]
fn a_pulsed_wait_is_over_whatever_comes_before_the_waiter_looks() {
    type After = fn(&ApiContext, u32, u32);
    let after: [(&str, After); 5] = [
        ("the other event set", |ctx, first, _| assert_eq!(other(ctx, "SetEvent", &[first]), 1)),
        ("the event reset", |ctx, _, second| assert_eq!(other(ctx, "ResetEvent", &[second]), 1)),
        ("a message", |ctx, _, _| ctx.shared.borrow_mut().gui.posted.push_back(message(0x8000))),
        ("a call queued", |ctx, _, _| {
            ctx.shared.borrow_mut().sync.apcs.queue_native(WAITER, 0x4000, [0; 3]);
            wake_key(ctx, kobj::KEY_APC | u64::from(WAITER));
        }),
        ("a second pulse", |ctx, _, second| assert_eq!(other(ctx, "PulseEvent", &[second]), 1)),
    ];
    for ptr in [4, 8] {
        for (what, act) in after {
            let (ended, first_left) = on_a_thread(what, move || {
                let ctx = sized(ptr);
                let (first, second) = (event(&ctx, None, false), event(&ctx, None, false));
                let pulse = move |ctx: &ApiContext| {
                    assert_eq!(other(ctx, "PulseEvent", &[second]), 1);
                    act(ctx, first, second);
                };
                // (Two events or input, alertable.)
                let ended = asleep(&ctx, ptr, ("MsgWaitForMultipleObjectsEx", &[2, HANDLES, INFINITE, 0x1CFF, 2]), &[first, second], pulse);
                let first_left = other(&ctx, "WaitForSingleObject", &[first, 0]) == 0;
                ends(ctx.shared.borrow().pid);
                (ended, first_left)
            });
            assert_eq!(ended, (1, (1, 0)), "{what}, {ptr}-byte pointers: the second event ended it");
            assert_eq!(first_left, what == "the other event set", "{what}: the first event is as it was left");
        }
    }
}

/// Whose the event is, and who pulses it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Whose {
    /// The process's own.
    Own,
    /// Shared with another process; pulsed by this one.
    Shared,
    /// Pulsed by the other process.
    Others,
}

#[test]
fn a_pulse_ends_the_sleep_of_a_thread_that_waits_for_the_event() {
    for ptr in [4, 8] {
        for whose in [Whose::Own, Whose::Shared, Whose::Others] {
            for manual in [true, false] {
                for name in WAITS {
                    let (first, again) = on_a_thread("PulseEvent", move || {
                        let ctx = sized(ptr);
                        let (theirs, called) = (sized(ptr), format!("pulse2536-{}", ctx.shared.borrow().pid));
                        let pids = [ctx.shared.borrow().pid, theirs.shared.borrow().pid];
                        let event_name =(whose != Whose::Own).then_some(called.as_str());
                        let handle = event(&ctx, event_name, manual);
                        let their_handle = event_name.map(|name| event(&theirs, Some(name), manual));
                        let pulse = move |ctx: &ApiContext| match whose {
                            Whose::Others => assert_eq!(other(&theirs, "PulseEvent", &[their_handle.unwrap()]), 1),
                            _ => assert_eq!(other(ctx, "PulseEvent", &[handle]), 1),
                        };
                        let first = asleep(&ctx, ptr, (name, &arguments(name, handle)), &[handle], pulse);
                        // It is over: the event is unset, and a wait begun
                        // after it finds nothing.
                        let again = other(&ctx, "WaitForSingleObject", &[handle, 0]);
                        pids.into_iter().for_each(ends);
                        (first, again)
                    });
                    let case = format!("{name}, {ptr}-byte pointers, {whose:?}, manual {manual}");
                    assert_eq!(first, (0, (1, 0)), "{case}: released, by the one wake");
                    assert_eq!(again, TIMEOUT, "{case}: nothing is left");
                }
            }
        }
    }
}
