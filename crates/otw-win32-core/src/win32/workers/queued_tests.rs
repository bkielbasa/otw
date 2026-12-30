//! A thread-pool wait whose object was signalled while its thread had
//! not gone on yet (#3021): what WaitForThreadpoolWaitCallbacks,
//! CloseThreadpoolWait and SetThreadpoolWait make of the callback then,
//! as Windows does with one queued (`pool2834.c`, run 52583977484, the
//! `wait-queued*` lines of testdata/pool2834-windows.txt: the event is
//! taken and the callback queued; it runs whatever is set then; waiting
//! with cancel or closing drops it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, HIGH};
use crate::win32::own_code::testing::Noting;
use crate::win32::sync;

const DATA: u64 = 0x1_0000_0042;
const ENTRY: u32 = 0x7000_0400;
/// The return address the wait's thread starts with: where it ends.
const END: u64 = 0x7000_0010;
const SP: u32 = 0x6ad0_ff38;
/// The id `Noting` gives the threads it is asked for: the wait's thread.
const POOL_THREAD: u32 = 7;

struct Bench {
    ctx: ApiContext,
    memory: Noting,
    main: u32,
    event: u32,
    wait: u32,
}

impl Bench {
    /// A wait set on an auto-reset event, its thread off the CPU in its
    /// wait for it.
    fn new() -> Self {
        use crate::kernel::syscall::SystemCalls;
        let (ctx, _) = x64();
        let ctx = ApiContext { builtin: std::rc::Rc::new([(TIMER_THREAD.to_string(), ENTRY)].into_iter().collect()), ..ctx };
        let mut memory = Noting::new(true);
        let main = ctx.new_thread_id(1);
        memory.thread = main;
        let event = sync::dispatch(&ctx, &mut memory, "CreateEventW", &[0, 0, 0, 0]).unwrap().value;
        let mut bench = Bench { ctx, memory, main, event, wait: 0 };
        bench.wait = bench.call("CreateThreadpoolWait", &[HIGH, DATA, 0]) as u32;
        bench.set(event);
        assert!(!bench.pool_runs(), "nothing to call back for yet");
        assert!(bench.off_cpu(POOL_THREAD));
        bench
    }

    /// The program's thread makes a call (and comes off the CPU if it
    /// has to wait in it).
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.memory.thread = self.main;
        self.memory.suspends = true;
        crate::win32::nt::call(&self.ctx, &mut self.memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap_or(0)
    }

    fn set(&mut self, object: u32) {
        self.call("SetThreadpoolWait", &[u64::from(self.wait), u64::from(object), 0]);
    }

    fn signal(&mut self) {
        self.memory.thread = self.main;
        sync::dispatch(&self.ctx, &mut self.memory, "SetEvent", &[self.event]).unwrap();
    }

    fn wait_for(&mut self, cancel: bool) {
        self.call("WaitForThreadpoolWaitCallbacks", &[u64::from(self.wait), u64::from(cancel)]);
    }

    fn close(&mut self) {
        self.call("CloseThreadpoolWait", &[u64::from(self.wait)]);
    }

    fn off_cpu(&self, thread: u32) -> bool {
        self.ctx.shared.borrow().sync.waits_for_thread(thread)
    }

    /// The wait's thread has its turn (at its start, with its call made
    /// again, or back from its callback): whether it went on in the
    /// callback.
    fn pool_runs(&mut self) -> bool {
        self.memory.thread = POOL_THREAD;
        self.memory.suspends = true;
        if own_code::running(&self.ctx, POOL_THREAD).is_none() {
            self.memory.at_entry(SP, END);
        } else {
            self.memory.returned(0);
        }
        self.memory.resumed = None;
        self.memory.resumed_full = None;
        crate::win32::nt::call(&self.ctx, &mut self.memory, TIMER_THREAD, &[u64::from(self.wait)]);
        let went = self.memory.resumed_full.as_ref().map(|full| full.rip);
        assert!(went.is_none_or(|rip| rip == HIGH || rip == END), "{went:x?}");
        went == Some(HIGH)
    }

    fn ended(&self) -> bool {
        self.memory.resumed_full.as_ref().is_some_and(|full| full.rip == END)
    }

    fn idle(&self) -> bool {
        let idle = self.ctx.shared.borrow().timer_queues.pool.objects.get(&self.wait).expect("the wait").idle;
        matches!(self.ctx.shared.borrow().sync.objects.get(&idle), Some(sync::Object::Event { signaled: true, .. }))
    }

    fn pending(&mut self) -> bool {
        queued::pending(&self.ctx, &mut self.memory, self.wait)
    }

    fn object(&mut self) -> u32 {
        handle(&mut self.memory, self.wait, 2)
    }
}

#[test]
fn a_signal_queues_the_callback_before_the_waits_thread_goes_on() {
    let mut b = Bench::new();
    assert!(!b.pending());
    b.signal();
    assert!(b.pending(), "signalled, the thread not there yet");
    assert!(b.pool_runs());
    assert!(!b.pending(), "under way");
    assert!(!b.idle());
    assert!(!b.pool_runs(), "back from it, it waits to be set again");
    assert!(b.idle());
    assert_eq!(b.object(), 0);
}

/// `wait-queued-close-calls [H1 H.]`: the queued callback is not made.
/// (It was: into whatever the program had freed after closing the wait.)
#[test]
fn closing_drops_the_queued_callback() {
    let mut b = Bench::new();
    b.signal();
    b.close();
    assert!(!b.pool_runs());
    assert!(b.ended(), "its thread ends");
}

/// `wait-queued-wait-cancel-calls [H1 H.]`.
#[test]
fn waiting_with_cancel_drops_the_queued_callback_and_the_wait_is_set_no_more() {
    let mut b = Bench::new();
    b.signal();
    b.wait_for(true);
    assert!(!b.off_cpu(b.main), "nothing under way to wait for");
    assert!(!b.pool_runs());
    assert!(!b.ended());
    assert_eq!(b.object(), 0);
    // Set again, it calls back as ever.
    let event = b.event;
    b.set(event);
    assert!(!b.pool_runs());
    b.signal();
    assert!(b.pool_runs());
}

#[test]
fn waiting_without_cancel_waits_for_the_queued_callback() {
    let mut b = Bench::new();
    b.signal();
    b.wait_for(false);
    assert!(b.off_cpu(b.main), "the queued callback is waited for");
    assert!(!b.idle());
    // (Asked again, it counts once.)
    b.wait_for(false);
    assert!(b.pool_runs());
    assert!(!b.idle());
    assert!(!b.pool_runs());
    assert!(b.idle(), "one callback was counted, and it is done");
}

/// What Qt's QWindowsPipeReader does as it goes
/// (WaitForThreadpoolWaitCallbacks(FALSE), CloseThreadpoolWait), from
/// one thread; and closed by another while the first waits: the callback
/// is not made, and who waits for it waits no longer.
#[test]
fn a_queued_callback_waited_for_and_then_closed_is_not_made_and_not_counted() {
    let mut b = Bench::new();
    b.signal();
    b.wait_for(false);
    b.close();
    assert!(b.ctx.shared.borrow().timer_queues.pool.objects.contains_key(&b.wait), "kept while one counts");
    assert!(!b.pool_runs());
    assert!(!b.ctx.shared.borrow().timer_queues.pool.objects.contains_key(&b.wait));
}

/// `wait-queued-null ret=0`, `wait-queued-null-calls [.. w01 w0.]`: set
/// to nothing after the signal, the wait was no longer waiting, and the
/// callback is made.
#[test]
fn setting_the_wait_leaves_the_queued_callback() {
    let mut b = Bench::new();
    b.signal();
    let wait = u64::from(b.wait);
    assert_eq!(b.call("SetThreadpoolWaitEx", &[wait, 0, 0, 0]), 0);
    // (The thread wakes in its wait, on a CPU of its own, with the
    // object it began with.)
    assert!(b.pending());
    assert!(queued::signalled(&b.ctx, &mut b.memory, b.wait));
}

/// `wait-queued-event ret=0`: set on another object after the signal,
/// the callback is made and the wait stays set on that object.
#[test]
fn a_wait_set_again_after_the_signal_keeps_its_new_object() {
    let mut b = Bench::new();
    b.signal();
    let other = sync::dispatch(&b.ctx, &mut b.memory, "CreateEventW", &[0, 0, 0, 0]).unwrap().value;
    let wait = u64::from(b.wait);
    assert_eq!(b.call("SetThreadpoolWaitEx", &[wait, u64::from(other), 0, 0]), 0);
    assert!(queued::signalled(&b.ctx, &mut b.memory, b.wait));
    assert_eq!(b.object(), other);
}

/// What Qt's QWinEventNotifier does as its registry key is closed (the
/// close signals the event): SetThreadpoolWait(NULL),
/// WaitForThreadpoolWaitCallbacks(TRUE), CloseThreadpoolWait, and the
/// notifier is freed. The wait's thread, woken in its wait with the
/// object's index, makes no call (Shotcut's first process crashed in
/// it as it ended, #3021).
#[test]
fn a_wait_disarmed_waited_for_and_closed_after_the_signal_makes_no_call() {
    let mut b = Bench::new();
    b.signal();
    b.set(0);
    b.wait_for(true);
    // Before it is closed: dropped, and nothing of it is left behind.
    let mut early = Bench::new();
    early.signal();
    early.set(0);
    early.wait_for(true);
    assert!(!queued::signalled(&early.ctx, &mut early.memory, early.wait));
    assert_eq!(early.ctx.shared.borrow().timer_queues.pool.objects[&early.wait].queued, queued::Queued::default());
    // Closed too.
    b.close();
    assert!(!queued::signalled(&b.ctx, &mut b.memory, b.wait));
    // (A thread that takes turns makes its call again, with the block's
    // handles as they are now: stopped.)
    assert!(!b.pool_runs());
    assert!(b.ended());
}

/// What was said of a queued callback does not outlive it: a thread
/// that makes its call again after the wait was set to nothing finds
/// the change, not the object, and the next signal calls back.
#[test]
fn what_was_said_of_a_queued_callback_is_forgotten_with_it() {
    let mut b = Bench::new();
    b.signal();
    b.set(0);
    b.wait_for(true);
    assert!(!b.pool_runs());
    assert_eq!(b.ctx.shared.borrow().timer_queues.pool.objects[&b.wait].queued, queued::Queued::default());
    let event = b.event;
    b.set(event);
    b.signal();
    assert!(b.pool_runs(), "a new signal of a wait set anew");
}
