//! Everything a message loop takes wakes the threads that sleep for
//! messages (#2319). No clock and no second thread: the test's thread
//! registers as a sleeper would (its interest and its count), the thing
//! is queued, and a park of no time tells whether a wake came for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{kobj, ApiContext, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SentMessage};

/// The thread that sleeps, and another of its process.
const SLEEPER: u32 = 5;
const OTHER: u32 = 6;
const WINDOW: u32 = 0x40;

/// Whether a wake came for this host thread since it last asked.
fn woken() -> bool {
    kobj::park(core::time::Duration::ZERO)
}

/// A process with a window of `SLEEPER`'s.
fn process() -> (ApiContext, u32) {
    let ctx = ApiContext::default();
    let pid = crate::win32::tid::next_id();
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: WINDOW, thread: SLEEPER, visible: true, width: 100, height: 100, ..Default::default() });
    (ctx, pid)
}

fn message(number: u32) -> GuestMessage {
    GuestMessage { hwnd: WINDOW, message: number, wparam: 0, lparam: 0 }
}

type Queued = (&'static str, fn(&mut GuiState));

/// Each way something comes for a message loop, as the code that brings
/// it does it.
fn arrivals() -> Vec<Queued> {
    vec![
        ("a message posted to a window", |gui| gui.posted.push_back(message(0x400))),
        ("a message put back first", |gui| gui.posted.push_front(message(0x401))),
        ("a message posted to a thread", |gui| gui.thread_posted.push_back((SLEEPER, message(0x402)))),
        ("a thread's message put back first", |gui| gui.thread_posted.push_front((SLEEPER, message(0x403)))),
        ("an input message", |gui| gui.queue.push_back(message(0x100))),
        ("an input message put first", |gui| gui.queue.push_front(message(0x101))),
        ("several input messages", |gui| gui.queue.extend([message(0x200), message(0x201)])),
        ("an input message of the state's own", |gui| gui.enqueue(message(0x006))),
        ("a message another thread sent", |gui| gui.sent.push(SentMessage { id: 1, from: OTHER, to: SLEEPER, hwnd: WINDOW, message: 0x400, ..Default::default() })),
        ("raw input", |gui| gui.push_input(RawInput::Move { x: 1, y: 1 })),
        ("raw input put back first", |gui| gui.input.push_front(RawInput::Move { x: 2, y: 2 })),
        ("a window timer set", |gui| gui.timers.push(GuestTimer { hwnd: WINDOW, thread: SLEEPER, id: 1, interval: 50, proc_va: 0, due: 50 })),
        ("a quit, or anything a queue does not tell of", |gui| {
            gui.quit = true;
            gui.arrived()
        }),
        ("the taskbar's activation", |gui| crate::win32::user::activate_from_taskbar(gui, WINDOW)),
        ("an activation again", |gui| assert!(crate::win32::user::activate_again(gui, WINDOW))),
        ("the screen's new size", |gui| crate::win32::user::screen_changed(gui, 1234, 777)),
    ]
}

#[test]
fn each_thing_a_message_loop_takes_wakes_a_thread_asleep_for_messages() {
    for (what, queue) in arrivals() {
        let (ctx, pid) = process();
        let _interest = kobj::interest(pid, &[kobj::KEY_MESSAGES]);
        let sleepers = ctx.shared.borrow().gui.sleepers.clone();
        let asleep = sleepers.sleeping(pid);
        assert!(!woken(), "{what}: nothing yet");
        queue(&mut ctx.shared.borrow_mut().gui);
        assert!(woken(), "{what}: no wake");
        // Awake again, the same thing wakes nobody.
        drop(asleep);
        assert_eq!(sleepers.asleep(), 0);
        queue(&mut ctx.shared.borrow_mut().gui);
        assert!(!woken(), "{what}: a wake with nobody asleep");
    }
}

#[test]
fn a_wake_goes_to_the_process_whose_thread_sleeps() {
    // Another process's queue wakes its own sleepers, not this one's.
    let (ctx, pid) = process();
    let (other, other_pid) = process();
    let _interest = kobj::interest(pid, &[kobj::KEY_MESSAGES]);
    let _asleep = ctx.shared.borrow().gui.sleepers.sleeping(pid);
    let _other_asleep = other.shared.borrow().gui.sleepers.sleeping(other_pid);
    other.shared.borrow_mut().gui.posted.push_back(message(0x400));
    assert!(!woken());
    ctx.shared.borrow_mut().gui.posted.push_back(message(0x400));
    assert!(woken());
}

#[test]
fn the_thread_that_runs_the_others_is_woken_for_their_messages() {
    // It waits for any key of its process (`KEY_ANY`), counted asleep.
    let (ctx, pid) = process();
    let _interest = kobj::interest(pid, &[kobj::KEY_ANY]);
    let _asleep = ctx.shared.borrow().gui.sleepers.sleeping(pid);
    ctx.shared.borrow_mut().gui.thread_posted.push_back((OTHER, message(0x400)));
    assert!(woken());
}

#[test]
fn a_window_another_thread_changes_wakes_its_thread_asleep_in_get_message() {
    let (ctx, pid) = process();
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: WINDOW + 4, thread: OTHER, visible: true, ..Default::default() });
    let keys = [kobj::KEY_MESSAGES, key_of(SLEEPER)];
    let _interest = kobj::interest(pid, &keys);
    let sleepers = ctx.shared.borrow().gui.sleepers.clone();
    let _asleep = sleepers.sleeping(pid);
    // Not yet in GetMessage's sleep: its own changes wake nobody.
    ctx.shared.borrow_mut().gui.window_mut(WINDOW).unwrap().nc_dirty = true;
    assert!(!woken());
    let getting = sleepers.getting(pid, SLEEPER);
    // Another thread's window: not this thread's to paint.
    ctx.shared.borrow_mut().gui.window_mut(WINDOW + 4).unwrap().nc_dirty = true;
    assert!(!woken());
    // Its own, invalidated by another thread.
    crate::win32::user::invalidate(&mut ctx.shared.borrow_mut().gui, WINDOW, None, true, false);
    assert!(woken(), "an invalidated window");
    assert!(crate::win32::user::paint_waits(&ctx.shared.borrow().gui, SLEEPER, Default::default()));
    assert!(!crate::win32::user::paint_waits(&ctx.shared.borrow().gui, SLEEPER, crate::win32::user::MessageFilter { hwnd: 0, min: 0x400, max: 0x401 }), "a range without WM_PAINT");
    assert!(!crate::win32::user::paint_waits(&ctx.shared.borrow().gui, 77, Default::default()), "another thread's call");
    drop(getting);
    ctx.shared.borrow_mut().gui.window_mut(WINDOW).unwrap().nc_dirty = true;
    assert!(!woken(), "awake again");
}

#[test]
fn nothing_waits_to_be_painted_in_a_window_with_nothing_invalid() {
    let (ctx, _) = process();
    assert!(!crate::win32::user::paint_waits(&ctx.shared.borrow().gui, SLEEPER, Default::default()));
    ctx.shared.borrow_mut().gui.window_mut(WINDOW).unwrap().internal_paint = true;
    assert!(crate::win32::user::paint_waits(&ctx.shared.borrow().gui, SLEEPER, Default::default()));
    // What `next_paint` hands out, it no longer waits.
    assert_eq!(crate::win32::user::next_paint_for_test(&ctx, SLEEPER), Some(WINDOW));
    assert!(!crate::win32::user::paint_waits(&ctx.shared.borrow().gui, SLEEPER, Default::default()));
    // Hidden: neither.
    ctx.shared.borrow_mut().gui.window_mut(WINDOW).unwrap().internal_paint = true;
    ctx.shared.borrow_mut().gui.window_mut(WINDOW).unwrap().visible = false;
    assert!(!crate::win32::user::paint_waits(&ctx.shared.borrow().gui, SLEEPER, Default::default()));
    assert_eq!(crate::win32::user::next_paint_for_test(&ctx, SLEEPER), None);
}
