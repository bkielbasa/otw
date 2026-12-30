//! timeSetEvent and timeKillEvent (#1884) as `api1884.c` round `tse-*`
//! and `r2-tse` printed (`testdata/api1884-windows.txt`): a timer thread
//! that calls `callback(id, 0, user, 0, 0)` once due, again each period
//! of a periodic timer, never after timeKillEvent; the events set or
//! pulsed; the arguments that make no timer. The time passes on the test
//! clock (`clock::pass`), not the host's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, x86, HIGH};
use crate::win32::own_code::testing::Noting;
use crate::win32::sync::Object;

const WINDOWS: &str = include_str!("../testdata/api1884-windows.txt");
/// Where the timers' threads start (`OTW_TimerQueueTimer`).
const ENTRY: u32 = 0x7000_0400;
/// The return address a timer's thread starts with: where it ends.
const END: u64 = 0x7000_0010;
const SP: u32 = 0x6ad0_ff38;
const USER: u64 = 0x1234;
const TIME_PERIODIC: u64 = 1;

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap_or(0)
}

fn timer_ctx(wide: bool) -> (ApiContext, Noting) {
    let (ctx, _) = if wide { x64() } else { x86() };
    let ctx = ApiContext { builtin: std::rc::Rc::new([(TIMER_THREAD.to_string(), ENTRY)].into_iter().collect()), ..ctx };
    // (A thread that waits comes off the CPU: the timers' thread with no
    // timer due, a synchronous kill made by another thread.)
    (ctx, Noting { suspends: true, ..Noting::new(wide) })
}

/// timeSetEvent: its id, and the block its thread was started with.
fn set(ctx: &ApiContext, memory: &mut Noting, delay: u64, callback: u64, flags: u64) -> (u32, u32) {
    let id = api(ctx, memory, "timeSetEvent", &[delay, 1, callback, USER, flags]) as u32;
    assert_ne!(id, 0);
    let (entry, block) = memory.threads.last().copied().expect("a timer thread");
    assert_eq!(entry, ENTRY);
    (id, block)
}

/// The timer's thread runs (at its start, or back from its callback).
fn run(ctx: &ApiContext, memory: &mut Noting, block: u32) {
    if own_code::running(ctx, memory.thread).is_none() {
        memory.at_entry(SP, END);
    } else {
        memory.returned(0);
    }
    memory.resumed = None;
    memory.resumed_full = None;
    api(ctx, memory, TIMER_THREAD, &[u64::from(block)]);
}

/// Where a 64-bit timer thread went on: (rip, rcx, rdx, r8, r9).
fn went_to(memory: &Noting) -> (u64, u64, u64, u64, u64) {
    let full = memory.resumed_full.clone().expect("the thread goes on");
    (full.rip, full.gpr[1], full.gpr[2], full.gpr[8], full.gpr[9])
}

/// The timers' thread went nowhere: it waits for the next timer due (it
/// neither calls a function nor ends).
fn waits(memory: &Noting) -> bool {
    memory.resumed_full.is_none() && memory.resumed.is_none()
}

/// How many kernel objects the process has (events, threads).
fn objects(ctx: &ApiContext) -> usize {
    ctx.shared.borrow().sync.objects.len()
}

/// MuseScore 4.7.8 (Qt 6.2) set 1,946 timers before its window was drawn
/// and killed all but one, each for a precise `QTimer` started and
/// stopped; each was a thread, two events and a block of its own, none
/// given back (#2860). Windows calls every timer back on one thread
/// (`tse-two same_thread=1 both=1`).
#[test]
fn a_thousand_timers_set_and_killed_make_one_thread_and_no_more_objects() {
    assert!(WINDOWS.lines().any(|line| line == "tse-two same_thread=1 both=1"));
    let (ctx, mut memory) = timer_ctx(true);
    let (first, block) = set(&ctx, &mut memory, 16, HIGH, TIME_PERIODIC | 0x100);
    assert_eq!(kill(&ctx, &mut memory, first), 0);
    let blocks = |ctx: &ApiContext| ctx.shared.borrow().heap.blocks().len();
    let (threads, kept, heap) = (memory.threads.len(), objects(&ctx), blocks(&ctx));
    assert_eq!(threads, 1);
    for _ in 0..1000 {
        let (id, same) = set(&ctx, &mut memory, 16, HIGH, TIME_PERIODIC | 0x100);
        assert_eq!(same, block, "the one thread's");
        assert_eq!(kill(&ctx, &mut memory, id), 0);
    }
    assert_eq!(memory.threads.len(), threads, "no thread for a timer");
    assert_eq!(objects(&ctx), kept, "no event or thread handle for a timer");
    assert_eq!(blocks(&ctx), heap, "no block for a timer");
}

/// `tse-two same_thread=1 both=1`: two timers due together are called one
/// after the other by the one thread, the one set first first.
#[test]
fn two_timers_due_together_are_called_in_turn_by_the_one_thread() {
    let (ctx, mut memory) = timer_ctx(true);
    let (a, block) = set(&ctx, &mut memory, 10, HIGH, 0);
    let (b, same) = set(&ctx, &mut memory, 10, HIGH + 0x100, 0);
    assert_eq!(block, same);
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory), (HIGH, u64::from(a), 0, USER, 0));
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory), (HIGH + 0x100, u64::from(b), 0, USER, 0));
    run(&ctx, &mut memory, block);
    assert!(waits(&memory), "both made their one call");
    assert_eq!((kill(&ctx, &mut memory, a), kill(&ctx, &mut memory, b)), (97, 97));
}

/// A timer set while the thread waits for a later one is called when it
/// is due, not when the later one is; a periodic one goes on beside it.
#[test]
fn a_timer_set_later_and_due_sooner_is_called_first() {
    let (ctx, mut memory) = timer_ctx(true);
    let (slow, block) = set(&ctx, &mut memory, 100, HIGH, TIME_PERIODIC);
    run(&ctx, &mut memory, block);
    assert!(waits(&memory));
    let (fast, _) = set(&ctx, &mut memory, 10, HIGH + 0x100, 0);
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory), (HIGH + 0x100, u64::from(fast), 0, USER, 0));
    run(&ctx, &mut memory, block);
    assert!(waits(&memory), "the periodic one is not due yet");
    crate::win32::clock::pass(90);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory), (HIGH, u64::from(slow), 0, USER, 0));
    assert_eq!(kill(&ctx, &mut memory, slow), 0);
}

/// TIME_KILL_SYNCHRONOUS from another thread while the timer's function
/// is under way: the timer is gone at once, and its killer is done only
/// when the function has returned.
#[test]
fn a_synchronous_kill_from_another_thread_waits_for_the_function_under_way() {
    let (ctx, mut memory) = timer_ctx(true);
    let (id, block) = set(&ctx, &mut memory, 10, HIGH, TIME_PERIODIC | 0x100);
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory).0, HIGH);
    let killing = |ctx: &ApiContext| ctx.shared.borrow().timer_queues.mm.killing.contains(&id);
    // Another thread's kill: it waits (the call is made again later).
    let timers = memory.thread;
    memory.thread = timers + 1;
    assert_eq!(kill(&ctx, &mut memory, id), 0);
    assert!(killing(&ctx), "waiting for the function");
    assert_eq!(kill(&ctx, &mut memory, id), 0, "made again: still waiting");
    assert!(killing(&ctx));
    // The function returns; the timer makes no more calls.
    memory.thread = timers;
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert!(waits(&memory));
    // The kill made again is done; the id is no timer's now.
    memory.thread = timers + 1;
    assert_eq!(kill(&ctx, &mut memory, id), 0);
    assert!(!killing(&ctx));
    assert_eq!(kill(&ctx, &mut memory, id), 97);
}

/// Shotcut's end (#2860): its process ends while the timers' thread waits
/// for the next one due. A wait then says at once that its time is out;
/// no timer was due, so the thread waited again, and again, and its
/// process waited for it for good.
#[test]
fn the_timers_thread_leaves_as_its_process_ends() {
    // (No timer set any more, one due later, and one that sets an event.)
    for left in [None, Some((HIGH, TIME_PERIODIC)), Some((0x44, TIME_PERIODIC | 0x10))] {
        let (ctx, mut memory) = timer_ctx(true);
        let (first, block) = set(&ctx, &mut memory, 1000, HIGH, TIME_PERIODIC);
        run(&ctx, &mut memory, block);
        assert!(waits(&memory));
        if let Some((callback, flags)) = left {
            set(&ctx, &mut memory, 1000, callback, flags);
        }
        assert_eq!(kill(&ctx, &mut memory, first), 0);
        // As on a CPU of its own, where a wait does not come off it.
        memory.suspends = false;
        memory.ends = Some(std::cell::Cell::new(100));
        run(&ctx, &mut memory, block);
        assert!(waits(&memory), "back to its runner, which ends it: no call");
    }
}

/// A DLL told that the process ends kills its timer, whose function was
/// under way as the timers' thread was stopped for good: it never returns,
/// and is not waited for.
#[test]
fn a_synchronous_kill_does_not_wait_for_a_thread_that_is_gone() {
    let (ctx, mut memory) = timer_ctx(true);
    let (id, block) = set(&ctx, &mut memory, 10, HIGH, TIME_PERIODIC | 0x100);
    let (waited, _) = set(&ctx, &mut memory, 1000, HIGH, TIME_PERIODIC | 0x100);
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory).0, HIGH);
    let timers = memory.thread;
    crate::win32::sync::seen_ended(&ctx, timers, 0);
    memory.thread = timers + 1;
    for timer in [id, waited] {
        assert_eq!(kill(&ctx, &mut memory, timer), 0);
        assert!(!ctx.shared.borrow().sync.waits_for_thread(timers + 1), "it does not wait");
    }
    assert_eq!(kill(&ctx, &mut memory, id), 97);
}

/// A timer due each millisecond beside the one killed: the killer goes on
/// although the thread is in the other's function by the time it looks.
#[test]
fn a_synchronous_kill_ends_though_another_timer_calls_all_the_time() {
    let (ctx, mut memory) = timer_ctx(true);
    let (id, block) = set(&ctx, &mut memory, 1, HIGH, TIME_PERIODIC | 0x100);
    let (other, _) = set(&ctx, &mut memory, 1, HIGH + 0x100, TIME_PERIODIC | 0x100);
    crate::win32::clock::pass(1);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory).1, u64::from(id));
    let timers = memory.thread;
    let killer = timers + 1;
    memory.thread = killer;
    assert_eq!(kill(&ctx, &mut memory, id), 0);
    let waiting = |ctx: &ApiContext| ctx.shared.borrow().sync.waits_for_thread(killer);
    assert!(waiting(&ctx), "for the function under way");
    // It returns, and the thread is in the other timer's at once, and
    // again each millisecond, before the killer has the CPU.
    memory.thread = timers;
    for _ in 0..5 {
        run(&ctx, &mut memory, block);
        if waits(&memory) {
            crate::win32::clock::pass(1);
            run(&ctx, &mut memory, block);
        }
        assert_eq!(went_to(&memory).1, u64::from(other));
    }
    memory.thread = killer;
    assert_eq!(kill(&ctx, &mut memory, id), 0);
    assert!(!waiting(&ctx), "the kill is done");
    assert_eq!(kill(&ctx, &mut memory, id), 97);
}

/// A 1 ms timer: one call, then one wait, each millisecond; and run a tick
/// early (woken for something else), the thread waits on.
#[test]
fn the_thread_waits_once_for_each_call() {
    crate::win32::clock::hold_uptime();
    let (ctx, mut memory) = timer_ctx(true);
    let (id, block) = set(&ctx, &mut memory, 2, HIGH, TIME_PERIODIC);
    let begun = |ctx: &ApiContext| ctx.shared.borrow().sync.waits_begun();
    run(&ctx, &mut memory, block);
    assert!(waits(&memory));
    for _ in 0..50 {
        crate::win32::clock::pass(1);
        let before = begun(&ctx);
        run(&ctx, &mut memory, block);
        assert!(waits(&memory), "a tick early");
        assert_eq!(begun(&ctx) - before, 1);
        crate::win32::clock::pass(1);
        let before = begun(&ctx);
        run(&ctx, &mut memory, block);
        assert_eq!(went_to(&memory).1, u64::from(id));
        assert_eq!(begun(&ctx) - before, 1, "one turn of the thread for the call");
        let before = begun(&ctx);
        run(&ctx, &mut memory, block);
        assert!(waits(&memory), "one call a period");
        assert_eq!(begun(&ctx) - before, 1);
    }
}

fn signaled(ctx: &ApiContext, event: u32) -> bool {
    matches!(ctx.shared.borrow().sync.objects.get(&event), Some(Object::Event { signaled: true, .. }))
}

fn kill(ctx: &ApiContext, memory: &mut Noting, id: u32) -> u64 {
    api(ctx, memory, "timeKillEvent", &[u64::from(id)])
}

#[test]
fn a_periodic_timer_calls_back_each_period_with_its_id_and_user_value_until_killed() {
    let (ctx, mut memory) = timer_ctx(true);
    let (id, block) = set(&ctx, &mut memory, 10, HIGH, TIME_PERIODIC);
    for _ in 0..3 {
        crate::win32::clock::pass(10);
        run(&ctx, &mut memory, block);
        // (id, TIME message 0, user, 0, 0): `tse-periodic ... msg=0 user=0x1234 dw1=0 dw2=0`.
        assert_eq!(went_to(&memory), (HIGH, u64::from(id), 0, USER, 0));
        let rsp = memory.resumed_full.clone().unwrap().gpr[4];
        assert_eq!(memory.read_u64(rsp as u32), Some(u64::from(ENTRY)), "returns into the timer's thread");
        assert_eq!(memory.read_u64(rsp as u32 + 40), Some(0), "dw2");
    }
    assert_eq!(kill(&ctx, &mut memory, id), 0);
    assert_eq!(kill(&ctx, &mut memory, id), 97, "killed already");
    // Back from its callback: no call after the kill.
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert!(waits(&memory));
}

#[test]
fn a_one_shot_timer_calls_once_and_is_then_gone() {
    let (ctx, mut memory) = timer_ctx(true);
    let (id, block) = set(&ctx, &mut memory, 10, HIGH, 0);
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory).0, HIGH);
    run(&ctx, &mut memory, block);
    assert!(waits(&memory));
    // `tse-oneshot-fired kill ret=97`.
    assert_eq!(kill(&ctx, &mut memory, id), 97);
}

#[test]
fn a_one_shot_timer_killed_before_it_is_due_never_calls() {
    let (ctx, mut memory) = timer_ctx(true);
    let (id, block) = set(&ctx, &mut memory, 50, HIGH, 0);
    assert_eq!(kill(&ctx, &mut memory, id), 0);
    crate::win32::clock::pass(50);
    run(&ctx, &mut memory, block);
    assert!(waits(&memory));
}

#[test]
fn the_arguments_that_make_no_timer_are_windows() {
    let (ctx, mut memory) = timer_ctx(true);
    let refused = |memory: &mut Noting, delay: u64, flags: u64| api(&ctx, memory, "timeSetEvent", &[delay, 1, HIGH, USER, flags]) == 0;
    // Delay 0, over 1,000,000 ms; flags 0x2, 0x4, 0x8, 0x200, 0x8000.
    assert!(refused(&mut memory, 0, 0));
    assert!(refused(&mut memory, 1_000_001, 0));
    for flags in [0x2, 0x4, 0x8, 0x200, 0x8000] {
        assert!(refused(&mut memory, 1000, flags), "{flags:#x}");
    }
    // The largest delay, 0x40, 0x80 and TIME_KILL_SYNCHRONOUS | periodic
    // make one; a NULL callback too.
    for (delay, callback, flags) in [(1_000_000, HIGH, 0), (1000, HIGH, 0x40), (1000, HIGH, 0x80), (1000, HIGH, 0x101), (1000, 0, 0)] {
        let id = api(&ctx, &mut memory, "timeSetEvent", &[delay, 1, callback, USER, flags]) as u32;
        assert_ne!(id, 0, "{delay} {flags:#x}");
        assert_eq!(kill(&ctx, &mut memory, id), 0);
    }
    assert_eq!(kill(&ctx, &mut memory, 0), 0);
    assert_eq!(kill(&ctx, &mut memory, 0x7777), 97);
    for line in ["tse-make delay0 ", "tse-make delay-over ", "tse-make flags-junk "] {
        assert!(WINDOWS.lines().any(|l| l.starts_with(line) && l.contains("nonzero=0")), "{line}");
    }
}

#[test]
fn a_timer_killed_from_its_own_callback_calls_no_more() {
    for flags in [TIME_PERIODIC, TIME_PERIODIC | 0x100] {
        let (ctx, mut memory) = timer_ctx(true);
        let (id, block) = set(&ctx, &mut memory, 10, HIGH, flags);
        crate::win32::clock::pass(10);
        run(&ctx, &mut memory, block);
        assert_eq!(went_to(&memory).0, HIGH);
        // In the callback, on the timer's thread (`tse-self-kill ret=0`,
        // TIME_KILL_SYNCHRONOUS too: it does not wait for itself).
        assert_eq!(kill(&ctx, &mut memory, id), 0, "{flags:#x}");
        crate::win32::clock::pass(10);
        run(&ctx, &mut memory, block);
        assert!(waits(&memory));
        assert_eq!(kill(&ctx, &mut memory, id), 97, "`tse-kill after-self`");
    }
}

#[test]
fn ids_are_nonzero_and_each_timers_own() {
    let (ctx, mut memory) = timer_ctx(true);
    let a = set(&ctx, &mut memory, 1000, HIGH, 0).0;
    let b = set(&ctx, &mut memory, 1000, HIGH, 0).0;
    assert_ne!(a, b);
    assert_eq!(kill(&ctx, &mut memory, a), 0);
    let c = set(&ctx, &mut memory, 1000, HIGH, 0).0;
    assert!(c != a && c != b);
}

#[test]
fn the_event_flags_set_or_pulse_the_event_and_call_nothing() {
    let (ctx, mut memory) = timer_ctx(true);
    let event = |memory: &mut Noting, manual: u32| crate::win32::sync::dispatch(&ctx, memory, "CreateEventW", &[0, manual, 0, 0]).unwrap().value;
    // (flags, manual reset, signaled after): SET sets it; PULSE leaves a
    // manual one no one waits on unsignaled; both flags neither.
    for (flags, manual, after) in [(0x10, 1, true), (0x10, 0, true), (0x20, 1, false), (0x30, 0, false)] {
        let e = event(&mut memory, manual);
        let (_, block) = set(&ctx, &mut memory, 10, u64::from(e), flags);
        crate::win32::clock::pass(10);
        run(&ctx, &mut memory, block);
        assert!(waits(&memory), "{flags:#x}: no call");
        assert_eq!(signaled(&ctx, e), after, "{flags:#x} manual={manual}");
    }
    assert!(WINDOWS.contains("tse-event-pulse"));
}

#[test]
fn a_32_bit_callback_finds_its_five_arguments_on_the_stack() {
    let (ctx, mut memory) = timer_ctx(false);
    let (id, block) = set(&ctx, &mut memory, 10, 0x0040_1000, 0);
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    let resume = memory.resumed.expect("the thread goes on");
    assert_eq!(resume.eip, 0x0040_1000);
    assert_eq!(memory.read_u32(resume.esp), Some(ENTRY));
    let args: Vec<u32> = (1..=5).map(|i| memory.read_u32(resume.esp + 4 * i).unwrap()).collect();
    assert_eq!(args, [id, 0, USER as u32, 0, 0]);
}
