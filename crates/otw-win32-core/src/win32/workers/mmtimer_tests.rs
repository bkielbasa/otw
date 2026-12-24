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
    (ctx, Noting::new(wide))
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
    // Back from its callback: no call after the kill, the thread ends.
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory).0, END);
}

#[test]
fn a_one_shot_timer_calls_once_and_is_then_gone() {
    let (ctx, mut memory) = timer_ctx(true);
    let (id, block) = set(&ctx, &mut memory, 10, HIGH, 0);
    crate::win32::clock::pass(10);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory).0, HIGH);
    run(&ctx, &mut memory, block);
    assert_eq!(went_to(&memory).0, END);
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
    assert_eq!(went_to(&memory).0, END);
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
        assert_eq!(went_to(&memory).0, END);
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
        assert_eq!(went_to(&memory).0, END, "{flags:#x}: no call, the one-shot thread ends");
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
