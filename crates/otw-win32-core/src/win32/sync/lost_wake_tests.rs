//! Waits only the slow look ended (#2323): the object was signalled, or
//! its due time came nearer, after the waiter's last look and before its
//! sleep, and no wake told it. Each is done from inside the wait, right
//! before its sleep, on a thread that takes no slow look (`Queues`, no
//! clock).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{kobj, Rc};
use ::std::sync::mpsc::channel;
use std::time::Duration;

/// Long enough that a wake lost fails the test, not hangs it.
const LOST: Duration = Duration::from_secs(10);

fn a_process() -> (ApiContext, u32) {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(1, false));
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().pid = pid;
    (ctx, pid)
}

/// How a wait for `handle` ended, `act` done right before its sleep; its
/// sleeps (ended by a wake, by time).
fn ends(ctx: &ApiContext, handle: u32, act: impl FnOnce(&ApiContext) + 'static) -> (bool, (u32, u32)) {
    let mut thread = Queues::new(ctx, u32::MAX, |_| {}, false);
    thread.in_sleep.push_back(Box::new(act));
    let outcome = wait_for(ctx, &mut thread, Wait { handles: vec![handle], ..Wait::default() }, INFINITE);
    (matches!(outcome, Outcome::Signaled(0)), thread.parks())
}

#[test]
fn a_timer_set_to_an_earlier_time_ends_the_sleep_of_its_waiter() {
    // Set before to an hour from now, and never set.
    for before in [Some(3_600_000), None] {
        let ended = on_a_thread("SetWaitableTimer", move || {
            let (ctx, _) = a_process();
            let timer = create_timer(&ctx, false, None, false);
            if let Some(delay) = before {
                assert!(set_timer(&ctx, timer, delay, 0));
            }
            ends(&ctx, timer, move |ctx| assert!(set_timer(ctx, timer, 0, 0)))
        });
        assert_eq!(ended, (true, (1, 0)), "due before: {before:?}");
    }
}

#[test]
fn the_end_of_another_processs_thread_ends_the_wait_on_a_handle_to_it() {
    // What OpenThread gives: the thread ends, then its whole process.
    for whole in [false, true] {
        let ended = on_a_thread("another process's thread", move || {
            let (a, _) = a_process();
            let (other, other_pid) = a_process();
            let worker = crate::win32::tid::new_thread(other_pid);
            let handle = create(&a, None, Object::RemoteThread { id: worker, pid: other_pid });
            ends(&a, handle, move |_| {
                if whole {
                    kobj::end(other_pid, 0);
                } else {
                    thread_exited(&other, worker, 0);
                }
            })
        });
        assert_eq!(ended, (true, (1, 0)), "the whole process: {whole}");
    }
}

#[test]
fn a_wake_for_the_process_given_to_a_thread_on_its_way_out_reaches_another() {
    // A looked at the shared objects; then B begins to wait for them, a
    // change of them is told to one thread of the process (A, the first),
    // and A's own event comes: A returns without another look at them.
    let (told, is_told) = channel();
    let (registered, is_registered) = channel();
    let (woken, is_woken) = channel();
    std::thread::spawn(move || {
        let pid: u32 = is_told.recv().unwrap();
        let _waits = kobj::interest(pid, &[kobj::KEY_SHARED]);
        registered.send(()).unwrap();
        woken.send(kobj::park(LOST)).unwrap();
    });
    let ended = on_a_thread("the thread's own event", move || {
        let (ctx, pid) = a_process();
        let (_other, other_pid) = a_process();
        let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
        // (Waited for too: it has the wait look at the shared objects.)
        let process = create(&ctx, None, Object::Process { pid: other_pid, exit: None, thread: None });
        // (Asked whether to stop after its look at them, and before the
        // one at its objects.)
        let act = Box::new(move |ctx: &ApiContext| {
            told.send(pid).unwrap();
            is_registered.recv_timeout(LOST).unwrap();
            kobj::wake_writers(&[pid]);
            signal(ctx, event);
        });
        let mut thread = Queues::doing(&ctx, 0, act, false);
        let outcome = wait_for(&ctx, &mut thread, Wait { handles: vec![event, process], ..Wait::default() }, INFINITE);
        (matches!(outcome, Outcome::Signaled(0)), thread.parks())
    });
    assert_eq!(ended, (true, (0, 0)), "it returned at that look, with no sleep");
    assert!(is_woken.recv_timeout(LOST).unwrap(), "the other thread looks in its place");
}

#[test]
fn a_suspended_thread_in_a_wait_takes_no_wake_for_the_process() {
    let (while_suspended, ended) = on_a_thread("ResumeThread", || {
        let (ctx, pid) = a_process();
        let (_other, other_pid) = a_process();
        let id = crate::win32::tid::new_thread(pid);
        let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
        let process = create(&ctx, None, Object::Process { pid: other_pid, exit: None, thread: None });
        crate::kernel::suspend::suspend(id);
        let seen = Rc::new(core::cell::Cell::new(None));
        let mut thread = Queues::new(&ctx, u32::MAX, |_| {}, false);
        thread.thread = id;
        let note = Rc::clone(&seen);
        thread.in_sleep.push_back(Box::new(move |ctx| {
            note.set(Some(kobj::waited_for(pid, kobj::KEY_SHARED)));
            signal(ctx, event);
            crate::kernel::suspend::resume(id);
            kobj::wake(pid, kobj::KEY_THREAD | u64::from(id));
        }));
        let outcome = wait_for(&ctx, &mut thread, Wait { handles: vec![event, process], ..Wait::default() }, INFINITE);
        (seen.get(), matches!(outcome, Outcome::Signaled(0)))
    });
    assert_eq!(while_suspended, Some(false), "asleep suspended, it is not there for the process's wakes");
    assert!(ended, "resumed, its wait goes on");
}
