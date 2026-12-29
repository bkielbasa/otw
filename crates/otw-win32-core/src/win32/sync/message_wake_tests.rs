//! A wait for messages sleeps until its message comes, with no look on a
//! timer (#2319): each thing a message loop takes, queued after the
//! wait's last look and before its sleep, ends that sleep by its wake.
//! No clock: the wait runs on a host thread of its own whose sleeps take
//! no slow look (a missing wake leaves it asleep, and the test's bounded
//! wait for its answer fails); what comes is queued from inside the
//! wait, where it asks whether to stop just before it sleeps, as another
//! thread of the program does it while holding the process's lock; and
//! sleeps are counted, not timed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SentMessage};

/// What another process does (#2374).
#[path = "process_wake_tests.rs"]
mod another_process;

/// Objects whose signal reached no waiter (#2323).
#[path = "lost_wake_tests.rs"]
mod lost_wakes;

/// Only what a wake mask asks for (#2497).
#[path = "mask_wake_tests.rs"]
mod wake_masks;

/// An event pulsed (#2536).
#[path = "asleep_pulse_tests.rs"]
mod pulses;

/// The waiting thread, another of its process, and the first's window.
const WAITER: u32 = 5;
const OTHER: u32 = 6;
const WINDOW: u32 = 0x40;

type Act = fn(&mut GuiState);

/// A thread on a CPU of its own whose waits for messages park (as on the
/// desktop). At its `at`-th question whether to stop it does `act` to
/// its process's window system, as another thread would meanwhile; once
/// a sleep of its ended, by a wake or not, it says stop (`stop`).
struct Queues {
    /// The program's memory: anywhere, 0 until written.
    memory: std::collections::BTreeMap<u32, u8>,
    ctx: ApiContext,
    act: core::cell::Cell<Option<Box<dyn FnOnce(&ApiContext)>>>,
    at: u32,
    /// What happens in its sleeps, one after another.
    in_sleep: std::collections::VecDeque<Box<dyn FnOnce(&ApiContext)>>,
    asked: core::cell::Cell<u32>,
    /// The waiting thread's id: `WAITER`, unless a test gives another.
    thread: u32,
    /// The program's pointer size: 8, unless a test gives another.
    ptr: u32,
    stop: bool,
    /// How often it asked since a sleep of its ended.
    after: core::cell::Cell<u32>,
    before: (u32, u32),
}

impl Queues {
    fn new(ctx: &ApiContext, at: u32, act: Act, stop: bool) -> Self {
        Self::doing(ctx, at, Box::new(move |ctx: &ApiContext| act(&mut ctx.shared.borrow_mut().gui)), stop)
    }

    /// `act` is given the waiting process.
    fn doing(ctx: &ApiContext, at: u32, act: Box<dyn FnOnce(&ApiContext)>, stop: bool) -> Self {
        Queues {
            memory: Default::default(),
            ctx: ctx.clone(),
            act: core::cell::Cell::new(Some(act)),
            at,
            in_sleep: Default::default(),
            asked: core::cell::Cell::new(0),
            thread: WAITER,
            ptr: 8,
            stop,
            after: core::cell::Cell::new(0),
            before: crate::win32::kobj::parks_of_this_thread(),
        }
    }

    /// Its sleeps a wake ended, and those that ran out.
    fn parks(&self) -> (u32, u32) {
        let (by_wake, ran_out) = crate::win32::kobj::parks_of_this_thread();
        (by_wake - self.before.0, ran_out - self.before.1)
    }
}

impl GuestMemory for Queues {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((va..).take(len).map(|at| self.memory.get(&at).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.extend((va..).zip(bytes.iter().copied()));
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.ptr
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn is_worker(&self) -> bool {
        true
    }
    fn others_running(&self) -> bool {
        true
    }
    fn has_host(&self) -> bool {
        true
    }
    fn parks_for_messages(&self) -> bool {
        true
    }
    fn pump(&mut self, _block: bool) {
        panic!("a wait for messages pumped");
    }
    /// (The last thing before the sleep itself, past every look.)
    fn sync_memory(&mut self) {
        if let Some(act) = self.in_sleep.pop_front() {
            act(&self.ctx);
        }
    }
    fn stopping(&self) -> bool {
        let asked = self.asked.get();
        self.asked.set(asked + 1);
        if asked == self.at {
            if let Some(act) = self.act.take() {
                act(&self.ctx);
            }
        }
        // (The second time it asks after a sleep: the look in between
        // takes what came.)
        if self.parks() != (0, 0) {
            self.after.set(self.after.get() + 1);
        }
        self.stop && self.after.get() >= 2
    }
}

/// A process whose thread `WAITER` has a visible window.
fn process() -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: WINDOW, thread: WAITER, visible: true, width: 100, height: 100, ..Default::default() });
    ctx
}

fn message(number: u32) -> GuestMessage {
    GuestMessage { hwnd: WINDOW, message: number, wparam: 0, lparam: 0 }
}

/// What a host thread of its own made of `run`, or a failure after ten
/// seconds: the thread's sleeps take no slow look.
fn on_a_thread<T: Send + 'static>(what: &'static str, run: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = ::std::sync::mpsc::channel();
    ::std::thread::spawn(move || {
        idle::no_slow_look_on_this_thread();
        let _ = tx.send(run());
    });
    rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or_else(|_| panic!("{what}: the wait slept on (no wake came)"))
}

/// What ends a wait for messages (MsgWaitForMultipleObjects), each
/// queued the way the code that brings it does.
const ENDS_A_WAIT: [(&str, Act); 11] = [
    ("the screen's new size", |gui| crate::win32::user::screen_changed(gui, 1234, 777)),
    ("a message posted to its window", |gui| gui.posted.push_back(message(0x400))),
    ("a message posted to the thread", |gui| gui.thread_posted.push_back((WAITER, message(0x401)))),
    ("an input message", |gui| gui.queue.push_back(message(0x100))),
    ("an input message of the state's own", |gui| gui.enqueue(message(0x006))),
    ("a message another thread sent its window", |gui| gui.sent.push(SentMessage { id: 1, from: OTHER, to: WAITER, hwnd: WINDOW, message: 0x400, ..Default::default() })),
    ("raw input", |gui| gui.push_input(RawInput::Move { x: 1, y: 1 })),
    ("a window timer already due", |gui| gui.timers.push(GuestTimer { hwnd: WINDOW, thread: WAITER, id: 1, interval: 50, proc_va: 0, due: 0 })),
    ("a quit", |gui| {
        gui.quit = true;
        gui.arrived()
    }),
    ("the taskbar's activation of its window", |gui| crate::win32::user::activate_from_taskbar(gui, WINDOW)),
    ("the loss of the foreground", |gui| {
        gui.active_hwnd = WINDOW;
        gui.pending_deactivate = true;
        gui.arrived()
    }),
];

#[test]
fn a_wait_for_messages_ends_at_each_thing_queued_just_before_its_sleep() {
    for (what, act) in ENDS_A_WAIT {
        let (signaled, parks, fallbacks, asked) = on_a_thread(what, move || {
            let ctx = process();
            let before = idle::fallbacks_of_this_thread();
            // Asked whether to stop at its look, then before its sleep:
            // there the thing is queued.
            let mut thread = Queues::new(&ctx, 1, act, false);
            let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, INFINITE);
            let after = idle::fallbacks_of_this_thread();
            (matches!(outcome, Outcome::Signaled(0)), thread.parks(), (after.0 - before.0, after.1 - before.1), thread.asked.get())
        });
        assert!(signaled, "{what}: the wait ends for a message");
        assert_eq!(parks, (1, 0), "{what}: one sleep, ended by the wake (by a wake, by time)");
        assert_eq!(fallbacks, (0, 0), "{what}: no slow look");
        assert_eq!(asked, 3, "{what}: one look after the sleep");
    }
}

#[test]
fn a_wait_for_messages_with_nothing_queued_sleeps_until_its_timeout() {
    // The other side: nothing comes, the one sleep runs out at the
    // wait's own deadline (no look in between), and that is no slow look.
    let (timed_out, parks, fallbacks) = on_a_thread("nothing queued", || {
        let ctx = process();
        let before = idle::fallbacks_of_this_thread();
        let mut thread = Queues::new(&ctx, 1, |_| {}, false);
        let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, 30);
        let after = idle::fallbacks_of_this_thread();
        (matches!(outcome, Outcome::Timeout), thread.parks(), (after.0 - before.0, after.1 - before.1))
    });
    assert!(timed_out);
    assert_eq!(parks.0, 0, "no wake came");
    assert_eq!(fallbacks, (0, 0));
}

/// What GetMessage takes besides (it hands them out itself, or carries
/// them out and goes on waiting).
const ENDS_A_GET_MESSAGE_SLEEP: [(&str, Act); 3] = [
    ("its window invalidated by another thread", |gui| crate::win32::user::invalidate(gui, WINDOW, None, true, false)),
    ("its window asked to paint", |gui| {
        if let Some(window) = gui.window_mut(WINDOW) {
            window.internal_paint = true;
        }
    }),
    ("a timer set for its window, whichever thread set it", |gui| gui.timers.push(GuestTimer { hwnd: WINDOW, thread: 0, id: 9, interval: 50, proc_va: 0, due: 0 })),
];

#[test]
fn get_message_ends_its_sleep_at_each_thing_queued_just_before_it() {
    let all = ENDS_A_WAIT.iter().chain(&ENDS_A_GET_MESSAGE_SLEEP).copied();
    for (what, act) in all {
        let (parks, fallbacks, message) = on_a_thread(what, move || {
            let ctx = process();
            let before = idle::fallbacks_of_this_thread();
            // Asked whether to stop at the call's look, then by its
            // sleep after that one's look for messages: there the thing
            // is queued. Told to stop once a sleep ended (what GetMessage
            // carries out itself gives the program no message).
            let mut thread = Queues::new(&ctx, 1, act, true);
            let message = crate::win32::user::fetch_message(&ctx, &mut thread, 0, 0, 0, true, true).expect("a message");
            let after = idle::fallbacks_of_this_thread();
            (thread.parks(), (after.0 - before.0, after.1 - before.1), message.message)
        });
        assert_eq!(parks.1, 0, "{what}: no sleep ended by time (it got message {message:#x})");
        assert!(parks.0 <= 1, "{what}: at most the one sleep, ended by the wake");
        assert_eq!(fallbacks, (0, 0), "{what}: no slow look");
    }
}

#[test]
fn a_window_to_paint_seen_before_the_sleep_is_painted_without_one() {
    // Invalidated between GetMessage's look for a window to paint and
    // its sleep: the call hands out WM_PAINT with no sleep at all.
    let (parks, message) = on_a_thread("a window to paint", || {
        let ctx = process();
        let mut thread = Queues::new(&ctx, 1, |gui| crate::win32::user::invalidate(gui, WINDOW, None, true, false), true);
        let message = crate::win32::user::fetch_message(&ctx, &mut thread, 0, 0, 0, true, true).expect("a message");
        (thread.parks(), (message.hwnd, message.message))
    });
    assert_eq!(message, (WINDOW, 0x000F), "WM_PAINT for its window");
    assert_eq!(parks, (0, 0));
}

#[test]
fn the_sleep_of_a_wait_for_messages_is_the_slow_looks_or_its_next_timers() {
    let ctx = process();
    let gui = &mut ctx.shared.borrow_mut().gui;
    // No timer: the slow look's second, where it was 10 ms.
    assert_eq!(wait::MESSAGE_PARK_LIMIT_MS, 1000);
    assert_eq!(wait::message_park_ms(gui, &Wait::default(), WAITER, 5000), 1000);
    // Its timers: the earliest one's time, however far within that.
    gui.timers.push(GuestTimer { hwnd: WINDOW, thread: WAITER, id: 1, interval: 700, proc_va: 0, due: 5700 });
    gui.timers.push(GuestTimer { hwnd: WINDOW, thread: WAITER, id: 2, interval: 40, proc_va: 0, due: 5040 });
    assert_eq!(wait::message_park_ms(gui, &Wait::default(), WAITER, 5000), 40);
    assert_eq!(crate::win32::user::next_timer_due(gui, WAITER), Some(5040));
    // Another thread's timer is not this wait's.
    assert_eq!(wait::message_park_ms(gui, &Wait::default(), OTHER, 5000), 1000);
}
