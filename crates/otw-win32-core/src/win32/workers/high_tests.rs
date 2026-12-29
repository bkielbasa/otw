//! A 64-bit program's timer-queue and thread-pool calls take its pointers
//! above 4 GiB whole (#1963): Chromium and the 64-bit MSYS2 runtime keep
//! the out for a new timer or wait, and the FILETIME a thread-pool timer
//! or wait is due at, on stacks and heaps above 4 GiB whose low half may
//! be 0. Cut, the handle went to the low half and the due time was read
//! as NULL (no timer set, a wait with no timeout). Callbacks and their
//! contexts come back whole when the timer's thread calls them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::x64;
use crate::win32::own_code::testing::Noting;

/// A heap above 4 GiB with a low half of 0.
const HEAP: u64 = 0x8_0000_0000;
/// A callback and a context above 4 GiB, their low halves 0.
const FUNCTION: u64 = 0x7FF6_0000_0000;
const DATA: u64 = 0xA_0000_0000;
const ENTRY: u32 = 0x7000_0400;
const POOL_ENTRY: u32 = 0x7000_0410;
const WAIT_ENTRY: u32 = 0x7000_0420;
const END: u64 = 0x7000_0010;
const SP: u32 = 0x6ad0_ff38;

fn setup() -> (ApiContext, Noting) {
    use crate::kernel::syscall::SystemCalls;
    let (ctx, _) = x64();
    let entries = [(TIMER_THREAD.to_string(), ENTRY), (POOL_CALL.to_string(), POOL_ENTRY), (WAIT_THREAD.to_string(), WAIT_ENTRY)];
    let ctx = ApiContext { builtin: std::rc::Rc::new(entries.into_iter().collect()), ..ctx };
    let mut memory = Noting::new(true);
    memory.thread = ctx.new_thread_id(1);
    (ctx, memory)
}

fn api(ctx: &ApiContext, memory: &mut Noting, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap_or(0)
}

/// The timer's (or wait's) thread at its start: (rip, RCX, RDX, R8).
fn run_from_start(ctx: &ApiContext, memory: &mut Noting, name: &str, block: u32) -> (u64, [u64; 3]) {
    memory.at_entry(SP, END);
    memory.resumed = None;
    memory.resumed_full = None;
    api(ctx, memory, name, &[u64::from(block)]);
    let full = memory.resumed_full.clone().expect("the thread goes on");
    (full.rip, [full.gpr[1], full.gpr[2], full.gpr[8]])
}

fn written_low(memory: &Noting) -> Vec<u32> {
    (0..0x1_0000u32).filter(|a| memory.memory.0.contains_key(a)).take(4).collect()
}

fn event(ctx: &ApiContext, memory: &mut Noting, signaled: u32) -> u64 {
    u64::from(crate::win32::sync::dispatch(ctx, memory, "CreateEventW", &[0, 1, signaled, 0]).unwrap().value)
}

#[test]
fn a_timer_queue_timer_is_handed_out_above_4_gib_and_calls_back_whole() {
    let (ctx, mut memory) = setup();
    let _ = memory.write_bytes_at(HEAP, &[0xAA; 16]);
    // CreateTimerQueueTimer(&timer, queue, callback, parameter, due, period, flags)
    assert_eq!(api(&ctx, &mut memory, "CreateTimerQueueTimer", &[HEAP, 0, FUNCTION, DATA, 0, 0, 0]), 1);
    let timer = memory.read_u64_at(HEAP).unwrap();
    assert_ne!(timer, 0);
    assert_eq!(memory.read_bytes_at(HEAP + 8, 1).unwrap(), [0xAA], "a pointer-sized out");
    assert_eq!(memory.threads.last().copied(), Some((ENTRY, timer as u32)));
    // WAITORTIMERCALLBACK(parameter, TRUE).
    let (rip, [rcx, rdx, _]) = run_from_start(&ctx, &mut memory, TIMER_THREAD, timer as u32);
    assert_eq!((rip, rcx, rdx), (FUNCTION, DATA, 1));
    assert!(written_low(&memory).is_empty(), "written at the low halves: {:x?}", written_low(&memory));
}

/// BindIoCompletionCallback's callback has the status of an OVERLAPPED
/// above 4 GiB (#2246), not what is at its low half.
#[test]
fn a_bound_files_callback_gets_the_status_of_an_overlapped_above_4_gib() {
    let (ctx, mut memory) = setup();
    let port = event(&ctx, &mut memory, 0) as u32;
    ctx.shared.borrow_mut().timer_queues.io_port = port;
    memory.write_u64_at(HEAP, 0xC000_0011).unwrap(); // STATUS_END_OF_FILE
    assert!(io_completion(&ctx, &mut memory, port, 5, FUNCTION, HEAP));
    let shared = ctx.shared.borrow();
    let calls: Vec<_> = shared.timer_queues.pool.calls.values().map(|call| (call.callback, call.args)).collect();
    assert_eq!(calls, [(FUNCTION, [0xC000_0011, 5, HEAP, 0, 0, 0])]);
}

#[test]
fn a_threadpool_timers_due_time_above_4_gib_sets_it() {
    let (ctx, mut memory) = setup();
    let timer = api(&ctx, &mut memory, "CreateThreadpoolTimer", &[FUNCTION, DATA, 0]);
    assert_ne!(timer, 0);
    // A FILETIME long past at HEAP (whose low half, NULL, is "no more
    // callbacks"): due at once.
    memory.write_u64_at(HEAP, 0).unwrap();
    api(&ctx, &mut memory, "SetThreadpoolTimer", &[timer, HEAP, 0, 0]);
    assert_eq!(api(&ctx, &mut memory, "IsThreadpoolTimerSet", &[timer]), 1);
    // PTP_TIMER_CALLBACK(instance, context, timer).
    let (rip, [_, rdx, r8]) = run_from_start(&ctx, &mut memory, TIMER_THREAD, timer as u32);
    assert_eq!((rip, rdx, r8), (FUNCTION, DATA, timer));
    assert!(written_low(&memory).is_empty(), "written at the low halves: {:x?}", written_low(&memory));
}

#[test]
fn a_threadpool_waits_timeout_above_4_gib_is_read_whole() {
    let (ctx, mut memory) = setup();
    let object = event(&ctx, &mut memory, 0);
    let wait = api(&ctx, &mut memory, "CreateThreadpoolWait", &[FUNCTION, DATA, 0]);
    assert_ne!(wait, 0);
    // No timeout: it waits for the object alone.
    api(&ctx, &mut memory, "SetThreadpoolWait", &[wait, object, 0]);
    assert_eq!(memory.read_u64(wait as u32 + DUE_AT), Some(IDLE));
    // A timeout long past at HEAP: due at once.
    memory.write_u64_at(HEAP, 0).unwrap();
    api(&ctx, &mut memory, "SetThreadpoolWait", &[wait, object, HEAP]);
    assert!(memory.read_u64(wait as u32 + DUE_AT).is_some_and(|due| due < IDLE), "the timeout was read at its whole address");
    assert!(written_low(&memory).is_empty(), "written at the low halves: {:x?}", written_low(&memory));
}

#[test]
fn a_registered_wait_is_handed_out_above_4_gib_and_calls_back_whole() {
    let (ctx, mut memory) = setup();
    let object = event(&ctx, &mut memory, 1);
    let _ = memory.write_bytes_at(HEAP, &[0xAA; 16]);
    // RegisterWaitForSingleObject(&wait, object, callback, context, timeout, flags)
    assert_eq!(api(&ctx, &mut memory, "RegisterWaitForSingleObject", &[HEAP, object, FUNCTION, DATA, 0xFFFF_FFFF, 8]), 1);
    let wait = memory.read_u64_at(HEAP).unwrap();
    assert_ne!(wait, 0);
    assert_eq!(memory.read_bytes_at(HEAP + 8, 1).unwrap(), [0xAA], "a pointer-sized out");
    // WAITORTIMERCALLBACK(context, timed out): its object is signalled.
    let (rip, [rcx, rdx, _]) = run_from_start(&ctx, &mut memory, WAIT_THREAD, wait as u32);
    assert_eq!((rip, rcx, rdx), (FUNCTION, DATA, 0));
    assert!(written_low(&memory).is_empty(), "written at the low halves: {:x?}", written_low(&memory));
}
