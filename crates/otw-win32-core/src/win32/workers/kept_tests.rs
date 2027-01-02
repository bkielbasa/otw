//! The threads of timers and waits that are over, kept for the next one
//! (#3031), as `timer3031.c` found Windows' (`testdata/
//! timer3031-windows.txt`). The time passes on the test clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, x86, HIGH};
use crate::win32::own_code::testing::Noting;
use crate::win32::sync;
use crate::win32::sync::Object;

const WINDOWS: &str = include_str!("../testdata/timer3031-windows.txt");
const DATA: u64 = 0x1_0000_0042;
const ENTRY: u32 = 0x7000_0400;
const WAIT_ENTRY: u32 = 0x7000_0420;
/// The return address a thread starts with: where it ends.
const END: u64 = 0x7000_0010;
const SP: u32 = 0x6ad0_ff38;
/// The program's first thread, and the id `Noting` gives the threads it is
/// asked for.
const MAIN: u32 = 1;
const POOL_THREAD: u32 = 7;
const INVALID_HANDLE_VALUE: u64 = u64::MAX;
const AT: u32 = 0x9000;
const DUE_TIME: u32 = 0x9100;

/// Where a thread was sent by a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Went {
    /// On in a callback, with its first argument.
    Callback(u64, u64),
    /// Nowhere: it came off the CPU waiting.
    Waits,
    Ended,
}

struct Bench {
    ctx: ApiContext,
    memory: Noting,
}

impl Bench {
    fn new(wide: bool) -> Self {
        let (ctx, _) = if wide { x64() } else { x86() };
        let entries = [(TIMER_THREAD.to_string(), ENTRY), (WAIT_THREAD.to_string(), WAIT_ENTRY)];
        let ctx = ApiContext { builtin: std::rc::Rc::new(entries.into_iter().collect()), ..ctx };
        ctx.shared.borrow_mut().main_thread = MAIN;
        let mut memory = Noting::new(wide);
        memory.suspends = true;
        Bench { ctx, memory }
    }

    /// The program's first thread makes a call.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call_on(MAIN, name, args)
    }

    fn call_on(&mut self, thread: u32, name: &str, args: &[u64]) -> u64 {
        self.memory.thread = thread;
        self.memory.others = vec![if thread == MAIN { POOL_THREAD } else { MAIN }];
        crate::win32::nt::call(&self.ctx, &mut self.memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap_or(0)
    }

    fn sync(&mut self, name: &str, args: &[u32]) -> u32 {
        self.memory.thread = MAIN;
        sync::dispatch(&self.ctx, &mut self.memory, name, args).unwrap().value
    }

    fn event(&mut self) -> u32 {
        self.sync("CreateEventW", &[0, 1, 0, 0])
    }

    fn signaled(&self, event: u32) -> bool {
        matches!(self.ctx.shared.borrow().sync.objects.get(&event), Some(Object::Event { signaled: true, .. }))
    }

    /// CreateTimerQueueTimer: one-shot, `due` ms from now.
    fn timer(&mut self, parameter: u64, due: u64) -> u32 {
        assert_eq!(self.call("CreateTimerQueueTimer", &[AT.into(), 0, 0x0040_1000, parameter, due, 0, 0]), 1);
        self.memory.read_ptr(AT).unwrap() as u32
    }

    fn delete(&mut self, timer: u32, with: u64) -> u64 {
        self.call("DeleteTimerQueueTimer", &[0, timer.into(), with])
    }

    /// `thread` runs, at its start with `block` or from where it was, until
    /// it goes on in a callback, waits or ends.
    fn runs(&mut self, thread: u32, block: u32) -> Went {
        self.memory.thread = thread;
        self.memory.others = vec![MAIN];
        sync::runs_again(&self.ctx, thread);
        match own_code::running(&self.ctx, thread) {
            Some(running) if running.state[1] != 0 && running.state[1] != KEPT => self.memory.returned(0),
            _ => self.memory.at_entry(SP, END),
        }
        self.memory.resumed = None;
        self.memory.resumed_full = None;
        crate::win32::nt::call(&self.ctx, &mut self.memory, TIMER_THREAD, &[block.into()]).unwrap();
        let (to, first) = match (&self.memory.resumed_full, self.memory.resumed) {
            (Some(full), _) => (full.rip, full.gpr[1]),
            (None, Some(resume)) => (u64::from(resume.eip), u64::from(self.memory.read_u32(resume.esp + 4).unwrap_or(0))),
            (None, None) => {
                assert!(self.ctx.shared.borrow().sync.waits_for_thread(thread));
                return Went::Waits;
            }
        };
        if to == END {
            sync::thread_exited(&self.ctx, thread, 0);
            return Went::Ended;
        }
        Went::Callback(to, first)
    }

    /// A one-shot timer that called back on the pool's thread, which is
    /// kept since.
    fn fired(&mut self) -> u32 {
        let timer = self.timer(5, 0);
        assert_eq!(self.runs(POOL_THREAD, timer), Went::Callback(0x0040_1000, 5));
        assert_eq!(self.runs(POOL_THREAD, timer), Went::Waits);
        timer
    }

    fn kept(&self) -> usize {
        self.ctx.shared.borrow().timer_queues.kept.count()
    }

    fn handles(&self) -> usize {
        self.ctx.shared.borrow().sync.objects.len()
    }

    fn blocks(&self) -> usize {
        self.ctx.shared.borrow().heap.blocks().len()
    }
}

fn windows(line: &str) {
    assert!(WINDOWS.lines().any(|l| l == line), "{line}");
}

#[test]
fn one_shot_timers_one_after_another_call_back_on_one_thread() {
    for wide in [true, false] {
        let mut bench = Bench::new(wide);
        let first = bench.fired();
        assert_eq!(bench.delete(first, INVALID_HANDLE_VALUE), 1);
        let (handles, blocks) = (bench.handles(), bench.blocks());
        for i in 0..20 {
            let timer = bench.timer(100 + i, 0);
            assert_eq!(bench.runs(POOL_THREAD, 0), Went::Callback(0x0040_1000, 100 + i));
            assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits, "kept for the next");
            assert_eq!(bench.delete(timer, INVALID_HANDLE_VALUE), 1);
            assert!(!bench.ctx.shared.borrow().sync.waits_for_thread(MAIN), "nothing to wait for");
        }
        assert_eq!(bench.memory.threads.len(), 1);
        assert_eq!((bench.handles(), bench.blocks()), (handles, blocks), "nothing is left of a timer");
    }
    windows("ids default calls=20 distinct=1");
}

#[test]
fn a_thousand_timers_and_waits_of_the_pool_make_one_thread_and_leave_nothing() {
    for kind in ["timer", "wait", "registered"] {
        let mut bench = Bench::new(true);
        let object = bench.event();
        bench.sync("SetEvent", &[object]);
        bench.memory.write_u64(DUE_TIME, 0).unwrap();
        let mut left = None;
        for i in 0..1000 {
            let made = match kind {
                "timer" => bench.call("CreateThreadpoolTimer", &[HIGH, DATA, 0]),
                "wait" => bench.call("CreateThreadpoolWait", &[HIGH, DATA, 0]),
                _ => {
                    bench.call("RegisterWaitForSingleObject", &[AT.into(), object.into(), HIGH, DATA, INFINITE.into(), EXECUTE_ONLY_ONCE]);
                    bench.memory.read_ptr(AT).unwrap()
                }
            };
            match kind {
                "timer" => bench.call("SetThreadpoolTimer", &[made, DUE_TIME.into(), 0, 0]),
                "wait" => bench.call("SetThreadpoolWait", &[made, object.into(), 0]),
                _ => 0,
            };
            assert!(matches!(bench.runs(POOL_THREAD, made as u32), Went::Callback(HIGH, _)), "{kind} {i}");
            // Closed as it calls back.
            match kind {
                "timer" => bench.call("CloseThreadpoolTimer", &[made]),
                "wait" => bench.call("CloseThreadpoolWait", &[made]),
                _ => bench.call("UnregisterWait", &[made]),
            };
            assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
            let now = (bench.handles(), bench.blocks());
            assert_eq!(*left.get_or_insert(now), now, "{kind} {i}");
        }
        assert_eq!(bench.memory.threads.len(), 1, "{kind}");
    }
}

#[test]
fn a_timer_not_due_waits_on_the_kept_thread_until_it_is() {
    let mut bench = Bench::new(true);
    bench.fired();
    let timer = bench.timer(6, 1000);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    assert_eq!(bench.kept(), 0, "the timer's, not kept");
    crate::win32::clock::pass(1000);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Callback(0x0040_1000, 6));
    // Under way, another one has a thread of its own; deleting with NULL
    // while under way answers FALSE with ERROR_IO_PENDING (#3039).
    bench.timer(7, 0);
    assert_eq!(bench.memory.threads.len(), 2);
    assert_eq!(bench.delete(timer, 0), 0);
    assert_eq!(bench.ctx.shared.borrow().last_error, timers::ERROR_IO_PENDING);
}

#[test]
fn a_kept_thread_serves_timers_and_waits_of_every_kind() {
    let mut bench = Bench::new(true);
    // A registered wait's thread first: it has no change event.
    let object = bench.event();
    bench.sync("SetEvent", &[object]);
    let once = EXECUTE_ONLY_ONCE;
    assert_eq!(bench.call("RegisterWaitForSingleObject", &[AT.into(), object.into(), HIGH, DATA, INFINITE.into(), once]), 1);
    let wait = bench.memory.read_ptr(AT).unwrap();
    assert_eq!(bench.runs(POOL_THREAD, wait as u32), Went::Callback(HIGH, DATA));
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    assert_eq!(bench.call("UnregisterWaitEx", &[wait, INVALID_HANDLE_VALUE]), 1);
    // A thread-pool timer, which stays its thread's until it is closed.
    let timer = bench.call("CreateThreadpoolTimer", &[HIGH, DATA, 0]);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    bench.memory.write_u64(DUE_TIME, 0).unwrap();
    bench.call("SetThreadpoolTimer", &[timer, DUE_TIME.into(), 0, 0]);
    assert!(matches!(bench.runs(POOL_THREAD, 0), Went::Callback(HIGH, _)));
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    assert_eq!(bench.kept(), 0);
    bench.call("CloseThreadpoolTimer", &[timer]);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    assert_eq!(bench.kept(), 1);
    // A thread-pool wait.
    let wait = bench.call("CreateThreadpoolWait", &[HIGH, DATA, 0]);
    bench.call("SetThreadpoolWait", &[wait, object.into(), 0]);
    assert!(matches!(bench.runs(POOL_THREAD, 0), Went::Callback(HIGH, _)));
    bench.call("CloseThreadpoolWait", &[wait]);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    // A registered wait again: its callback returns into its own entry.
    assert_eq!(bench.call("RegisterWaitForSingleObject", &[AT.into(), object.into(), HIGH, 9, INFINITE.into(), once]), 1);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Callback(HIGH, 9));
    let rsp = bench.memory.resumed_full.clone().unwrap().gpr[4];
    assert_eq!(bench.memory.read_u64(rsp as u32), Some(WAIT_ENTRY.into()));
    assert_eq!(bench.memory.threads.len(), 1);
    windows("ids pool calls=20 distinct=1");
    windows("ids wait calls=20 distinct=1");
}

#[test]
fn deleting_a_timer_that_is_over_leaves_the_next_on_its_thread_alone() {
    for with in ["null", "event", "invalid"] {
        let mut bench = Bench::new(true);
        let old = bench.fired();
        let new = bench.timer(6, 1000);
        assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
        let done = bench.event();
        let completion = match with {
            "null" => 0,
            "event" => u64::from(done),
            _ => INVALID_HANDLE_VALUE,
        };
        assert_eq!(bench.delete(old, completion), 1, "{with}");
        assert!(!bench.ctx.shared.borrow().sync.waits_for_thread(MAIN), "{with}: it has long returned");
        assert_eq!(bench.signaled(done), with == "event");
        assert_eq!(bench.call("ChangeTimerQueueTimer", &[0, new.into(), 0, 0]), 1);
        assert_eq!(bench.runs(POOL_THREAD, 0), Went::Callback(0x0040_1000, 6), "{with}");
    }
}

#[test]
fn a_change_of_a_timer_that_is_over_sets_nothing_on_its_thread() {
    let mut bench = Bench::new(true);
    let old = bench.fired();
    assert_eq!(bench.call("ChangeTimerQueueTimer", &[0, old.into(), 0, 10]), 1);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits, "it is not set again");
    assert_eq!(bench.kept(), 1);
}

#[test]
fn a_delete_that_waits_ends_with_the_callback_though_the_thread_goes_on() {
    let mut bench = Bench::new(true);
    let timer = bench.timer(5, 0);
    assert_eq!(bench.runs(POOL_THREAD, timer), Went::Callback(0x0040_1000, 5));
    bench.delete(timer, INVALID_HANDLE_VALUE);
    assert!(bench.ctx.shared.borrow().sync.waits_for_thread(MAIN), "the callback is under way");
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    // The thread has another timer before the first thread runs again.
    assert_eq!(bench.call_on(9, "CreateTimerQueueTimer", &[AT.into(), 0, 0x0040_2000, 6, 0, 0, 0]), 1);
    let next = bench.memory.read_ptr(AT).unwrap() as u32;
    assert_ne!(next, timer, "its memory is not another's while the delete is under way");
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Callback(0x0040_2000, 6));
    assert_eq!(bench.delete(timer, INVALID_HANDLE_VALUE), 1);
    let shared = bench.ctx.shared.borrow();
    assert!(!shared.waits_stopping.contains(&timer));
    assert!(!shared.timer_queues.timers.contains_key(&timer));
    assert!(shared.timer_queues.timers.contains_key(&next));
}

#[test]
fn a_timer_deleted_in_its_own_callback_leaves_its_thread_for_the_next() {
    for with in [0, INVALID_HANDLE_VALUE] {
        let mut bench = Bench::new(true);
        let timer = bench.timer(5, 0);
        bench.runs(POOL_THREAD, timer);
        assert_eq!(bench.call_on(POOL_THREAD, "DeleteTimerQueueTimer", &[0, timer.into(), with]), u64::from(with == INVALID_HANDLE_VALUE));
        assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
        bench.timer(6, 0);
        assert_eq!(bench.runs(POOL_THREAD, 0), Went::Callback(0x0040_1000, 6));
        assert_eq!(bench.memory.threads.len(), 1);
    }
}

#[test]
fn the_next_callback_finds_no_last_error_and_no_impersonation() {
    use crate::win32::security::handles::{set_thread_token, thread_token};
    let mut bench = Bench::new(true);
    let timer = bench.timer(5, 0);
    bench.runs(POOL_THREAD, timer);
    let pid = bench.ctx.shared.borrow().pid;
    let token = crate::win32::security::Token::default();
    set_thread_token(pid, POOL_THREAD, Some(token));
    bench.runs(POOL_THREAD, 0);
    bench.timer(6, 0);
    bench.ctx.shared.borrow_mut().last_error = 1234;
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Callback(0x0040_1000, 6));
    assert_eq!(bench.ctx.shared.borrow().last_error, 0);
    assert!(thread_token(pid, POOL_THREAD).is_none());
    windows("state after 0 error=0");
    windows("state after 12 error=0 token=0");
}

#[test]
fn a_thread_nothing_comes_for_ends_and_the_next_timer_has_a_new_one() {
    let mut bench = Bench::new(true);
    let timer = bench.fired();
    bench.delete(timer, 0);
    crate::win32::clock::pass(29_000);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    // (A wait ends at a whole millisecond past its time.)
    crate::win32::clock::pass(1_010);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Ended);
    assert_eq!(bench.kept(), 0);
    bench.timer(6, 0);
    assert_eq!(bench.memory.threads.len(), 2);
    windows("idle at=29 threads=5");
}

#[test]
fn a_timer_made_as_the_time_runs_out_is_not_lost() {
    let mut bench = Bench::new(true);
    bench.fired();
    crate::win32::clock::pass(30_010);
    bench.timer(6, 0);
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Callback(0x0040_1000, 6));
}

#[test]
fn only_a_few_threads_are_kept() {
    let mut bench = Bench::new(true);
    let timers: Vec<u32> = (0..6).map(|i| bench.timer(i, 0)).collect();
    for (i, &timer) in timers.iter().enumerate() {
        assert_eq!(bench.runs(POOL_THREAD + i as u32, timer), Went::Callback(0x0040_1000, 5 - i as u64));
    }
    let went: Vec<Went> = (0..6).map(|i| bench.runs(POOL_THREAD + i, 0)).collect();
    assert_eq!(went.iter().filter(|&&went| went == Went::Waits).count(), kept::MOST);
    assert_eq!(went[kept::MOST..], [Went::Ended, Went::Ended]);
    assert_eq!(bench.kept(), kept::MOST);
}

#[test]
fn a_thread_the_program_ended_gets_no_timer() {
    let mut bench = Bench::new(true);
    bench.fired();
    sync::thread_exited(&bench.ctx, POOL_THREAD, 1);
    assert_eq!(bench.kept(), 0);
    bench.timer(6, 0);
    assert_eq!(bench.memory.threads.len(), 2, "a thread of its own");
}

#[test]
fn the_programs_last_thread_ends_after_the_kept_ones() {
    let mut bench = Bench::new(true);
    bench.fired();
    bench.memory.thread = MAIN;
    bench.memory.others = vec![POOL_THREAD];
    assert!(!gone_before(&bench.ctx, &mut bench.memory), "it waits for the kept one");
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Ended);
    bench.memory.thread = MAIN;
    bench.memory.others.clear();
    assert!(gone_before(&bench.ctx, &mut bench.memory));
    assert!(crate::win32::dll_notices::others(&bench.ctx, &bench.memory).is_empty(), "the last");
    windows("leave1 wait=0 seconds=0 code=5");
    windows("leave2 wait=0 seconds=0 code=5");
}

#[test]
fn the_time_set_event_timers_thread_keeps_the_process_only_while_one_is_set() {
    let mut bench = Bench::new(true);
    let id = bench.call("timeSetEvent", &[10, 1, HIGH, DATA, 1]);
    assert_eq!(bench.runs(POOL_THREAD, bench.memory.threads[0].1), Went::Waits);
    bench.memory.thread = MAIN;
    bench.memory.others = vec![POOL_THREAD];
    assert!(gone_before(&bench.ctx, &mut bench.memory));
    assert!(!bench.ctx.shared.borrow().sync.waits_for_thread(MAIN), "a timer is set");
    assert_eq!(bench.call("timeKillEvent", &[id]), 0);
    assert!(!gone_before(&bench.ctx, &mut bench.memory), "it waits for the timers' thread");
    // (Told to end; kept first, as the first thread is still there.)
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    bench.memory.thread = MAIN;
    assert!(!gone_before(&bench.ctx, &mut bench.memory));
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Ended);
    bench.memory.thread = MAIN;
    bench.memory.others.clear();
    assert!(gone_before(&bench.ctx, &mut bench.memory));
    assert!(crate::win32::dll_notices::others(&bench.ctx, &bench.memory).is_empty(), "the last");
}

#[test]
fn a_thread_that_ends_with_a_timer_still_set_waits_for_nothing() {
    let mut bench = Bench::new(true);
    bench.fired();
    bench.timer(6, 1000);
    bench.memory.thread = MAIN;
    bench.memory.others = vec![POOL_THREAD];
    assert!(gone_before(&bench.ctx, &mut bench.memory));
    assert!(!bench.ctx.shared.borrow().sync.waits_for_thread(MAIN));
}

#[test]
fn a_timers_thread_is_not_kept_when_no_thread_of_the_programs_is_left() {
    let mut bench = Bench::new(true);
    let timers = [bench.timer(5, 0), bench.timer(6, 0)];
    for (i, &timer) in timers.iter().enumerate() {
        bench.runs(POOL_THREAD + i as u32, timer);
    }
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Waits);
    // The first thread has ended meanwhile; the second timer's is back
    // from its callback.
    sync::thread_exited(&bench.ctx, MAIN, 0);
    bench.memory.thread = POOL_THREAD + 1;
    bench.memory.others = vec![POOL_THREAD];
    bench.memory.returned(0);
    bench.memory.resumed_full = None;
    crate::win32::nt::call(&bench.ctx, &mut bench.memory, TIMER_THREAD, &[0]).unwrap();
    assert_eq!(bench.memory.resumed_full.as_ref().map(|full| full.rip), Some(END), "it ends");
    assert_eq!(bench.runs(POOL_THREAD, 0), Went::Ended, "and so does the kept one");
}
