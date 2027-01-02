#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, x86, Calls, HIGH};
use crate::win32::own_code::testing::Noting;
use crate::win32::sync::Object;

/// A pointer above 4 GiB whose low half, 0x42, is a value of its own.
const DATA: u64 = 0x1_0000_0042;
/// Where the timers' threads start (`OTW_TimerQueueTimer`).
const ENTRY: u32 = 0x7000_0400;
/// The return address a timer's thread starts with: where it ends.
const END: u64 = 0x7000_0010;
const SP: u32 = 0x6ad0_ff38;
const INVALID_HANDLE_VALUE: u64 = 0xFFFF_FFFF_FFFF_FFFF;

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap_or(0)
}

fn sleep_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, alertable: u32) -> u32 {
    crate::win32::sync::dispatch(ctx, memory, "SleepEx", &[0, alertable]).unwrap().value
}

// ── QueueUserAPC ──

#[test]
fn a_queued_apc_runs_on_the_threads_next_alertable_wait_with_its_data_whole() {
    let (ctx, sparse) = x64();
    let mut memory = Calls::new(sparse);
    // GetCurrentThread(), sign-extended as a 64-bit program passes it.
    assert_eq!(api(&ctx, &mut memory, "QueueUserAPC", &[HIGH, 0xFFFF_FFFF_FFFF_FFFE, DATA]), 1);
    assert_eq!(api(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, 0xFFFF_FFFF_FFFF_FFFE, 7]), 1);
    // A wait that is not alertable makes no call.
    assert_eq!(sleep_ex(&ctx, &mut memory, 0), 0);
    assert!(memory.calls.is_empty());
    // An alertable one makes both, in order, and ends for them.
    assert_eq!(sleep_ex(&ctx, &mut memory, 1), crate::win32::apc::WAIT_IO_COMPLETION);
    assert_eq!(memory.calls, [(HIGH, vec![DATA]), (0x0040_1000, vec![7])]);
    // Made once.
    assert_eq!(sleep_ex(&ctx, &mut memory, 1), 0);
    assert_eq!(memory.calls.len(), 2);
}

#[test]
fn a_queued_apc_is_another_threads_and_ends_with_it() {
    let (ctx, sparse) = x86();
    let mut memory = Calls::new(sparse);
    let (thread, ended) = (0x5000_0008, 0x5000_000C);
    ctx.shared.borrow_mut().sync.objects.insert(thread, Object::Thread { id: 9, exit: None });
    ctx.shared.borrow_mut().sync.objects.insert(ended, Object::Thread { id: 10, exit: Some(0) });
    assert_eq!(api(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, u64::from(thread), 0xFFFF_FFF0]), 1);
    assert!(ctx.shared.borrow().sync.apcs.pending(9, 0));
    // Not this thread's (1).
    assert_eq!(sleep_ex(&ctx, &mut memory, 1), 0);
    assert!(memory.calls.is_empty());
    // A thread that ended, or no thread: refused.
    assert_eq!(api(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, u64::from(ended), 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_GEN_FAILURE);
    assert_eq!(api(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, 0x1234, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_HANDLE);
    // Thread 9 ends: its call is never made.
    crate::win32::sync::thread_exited(&ctx, 9, 0);
    assert!(!ctx.shared.borrow().sync.apcs.pending(9, 0));
}

#[test]
fn a_32_bit_apc_gets_its_one_argument() {
    let (ctx, sparse) = x86();
    let mut memory = Calls::new(sparse);
    assert_eq!(api(&ctx, &mut memory, "QueueUserAPC", &[0x0040_1000, 0xFFFF_FFFE, 0xFFFF_FFF0]), 1);
    assert_eq!(sleep_ex(&ctx, &mut memory, 1), crate::win32::apc::WAIT_IO_COMPLETION);
    assert_eq!(memory.calls, [(0x0040_1000, vec![0xFFFF_FFF0])]);
}

// ── QueueUserWorkItem ──

#[test]
fn a_work_item_is_a_thread_that_starts_in_its_function_with_its_context_whole() {
    let (ctx, sparse) = x64();
    let mut memory = Calls::new(sparse);
    assert_eq!(api(&ctx, &mut memory, "QueueUserWorkItem", &[HIGH, DATA, 0]), 1);
    let (start, parameter) = ctx.shared.borrow().sync.starts.values().copied().next().expect("a thread");
    assert_eq!(crate::win32::x64::code_target(&ctx, start), HIGH, "its function, through a thunk");
    assert_eq!(parameter, DATA);
    assert_eq!(memory.threads.len(), 1);
    // A 32-bit program's.
    let (ctx, sparse) = x86();
    let mut memory = Calls::new(sparse);
    assert_eq!(api(&ctx, &mut memory, "QueueUserWorkItem", &[0x0040_1000, 0xFFFF_FFF0, 0]), 1);
    assert_eq!(ctx.shared.borrow().sync.starts.values().copied().next(), Some((0x0040_1000, 0xFFFF_FFF0)));
}

#[test]
fn a_work_items_context_reaches_createthread_by_its_place() {
    // #2365: (function, context, flags), the flags a ULONG with something
    // in their upper half: no context is none, and a context is itself.
    let (ctx, sparse) = x64();
    let mut memory = Calls::new(sparse);
    assert_eq!(api(&ctx, &mut memory, "QueueUserWorkItem", &[0x0040_1000, 0, 0x5348_0000_0000]), 1);
    assert_eq!(ctx.shared.borrow().sync.starts.values().copied().next(), Some((0x0040_1000, 0)));
    ctx.shared.borrow_mut().sync.starts.clear();
    assert_eq!(api(&ctx, &mut memory, "QueueUserWorkItem", &[0x0040_1000, DATA, 0x5348_0000_0000 | (DATA & 0xFFFF_FFFF)]), 1);
    assert_eq!(ctx.shared.borrow().sync.starts.values().copied().next(), Some((0x0040_1000, DATA)));
}

// ── Timer queues ──

fn timer_ctx(wide: bool) -> (ApiContext, Noting) {
    let (ctx, _) = if wide { x64() } else { x86() };
    let ctx = ApiContext { builtin: std::rc::Rc::new([(TIMER_THREAD.to_string(), ENTRY)].into_iter().collect()), ..ctx };
    (ctx, Noting::new(wide))
}

/// CreateTimerQueueTimer into `queue`: the timer, its thread started at
/// [`ENTRY`] with the timer as its argument.
fn create(ctx: &ApiContext, memory: &mut Noting, queue: u64, callback: u64, parameter: u64, due: u64, period: u64, flags: u64) -> u32 {
    let at: u32 = 0x9000;
    assert_eq!(api(ctx, memory, "CreateTimerQueueTimer", &[u64::from(at), queue, callback, parameter, due, period, flags]), 1);
    let timer = memory.read_ptr(at).unwrap() as u32;
    assert_eq!(memory.threads.last().copied(), Some((ENTRY, timer)));
    timer
}

/// The timer's thread runs (at its start, or back from its callback).
fn run(ctx: &ApiContext, memory: &mut Noting, timer: u32) {
    if own_code::running(ctx, memory.thread).is_none() {
        memory.at_entry(SP, END);
    } else {
        memory.returned(0);
    }
    memory.resumed = None;
    memory.resumed_full = None;
    api(ctx, memory, TIMER_THREAD, &[u64::from(timer)]);
}

/// Where a 64-bit timer thread went on: (rip, rcx, rdx).
fn went_to(memory: &Noting) -> (u64, u64, u64) {
    let full = memory.resumed_full.clone().expect("the thread goes on");
    (full.rip, full.gpr[1], full.gpr[2])
}

fn signaled(ctx: &ApiContext, event: u32) -> bool {
    matches!(ctx.shared.borrow().sync.objects.get(&event), Some(Object::Event { signaled: true, .. }))
}

#[test]
fn a_timer_goes_on_in_its_callback_as_its_threads_own_code_with_the_parameter_whole() {
    let (ctx, mut memory) = timer_ctx(true);
    let timer = create(&ctx, &mut memory, 0, HIGH, DATA, 0, 0, 0);
    run(&ctx, &mut memory, timer);
    // WAITORTIMERCALLBACK(parameter, TRUE), returning into the entry.
    assert_eq!(went_to(&memory), (HIGH, DATA, 1));
    let rsp = memory.resumed_full.clone().unwrap().gpr[4];
    assert_eq!(memory.read_u64(rsp as u32), Some(u64::from(ENTRY)));
    assert!(memory.calls.is_empty(), "nothing called from inside OTW");
    // Back from it: a one-shot timer's thread ends.
    run(&ctx, &mut memory, 0);
    assert_eq!(went_to(&memory).0, END);
    assert_eq!(own_code::running(&ctx, memory.thread), None);
    // Deleting it now still works, and ChangeTimerQueueTimer does not set
    // it again.
    assert_eq!(api(&ctx, &mut memory, "ChangeTimerQueueTimer", &[0, u64::from(timer), 0, 10]), 1);
    assert_eq!(memory.read_u64(timer + DUE_AT), Some(NEVER));
    assert_eq!(api(&ctx, &mut memory, "DeleteTimerQueueTimer", &[0, u64::from(timer), 0]), 1);
    assert_eq!(api(&ctx, &mut memory, "DeleteTimerQueueTimer", &[0, u64::from(timer), 0]), 0, "gone");
}

#[test]
fn a_periodic_timer_calls_back_each_period_until_deleted_and_then_sets_the_completion_event() {
    let (ctx, mut memory) = timer_ctx(true);
    let timer = create(&ctx, &mut memory, 0, 0x0040_1000, 5, 0, 10, 0);
    for _ in 0..3 {
        run(&ctx, &mut memory, timer);
        assert_eq!(went_to(&memory), (0x0040_1000, 5, 1));
    }
    // Deleted with an event (from another thread): FALSE with
    // ERROR_IO_PENDING while the callback is under way (#3039); the
    // timer's thread sets the event once its callback has returned.
    let event = crate::win32::sync::dispatch(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]).unwrap().value;
    memory.thread = 8;
    assert_eq!(api(&ctx, &mut memory, "DeleteTimerQueueTimer", &[0, u64::from(timer), u64::from(event)]), 0);
    assert_eq!(ctx.shared.borrow().last_error, timers::ERROR_IO_PENDING);
    assert!(!signaled(&ctx, event), "a callback may still be under way");
    memory.thread = 7;
    run(&ctx, &mut memory, timer);
    assert_eq!(went_to(&memory).0, END, "stopped, though due");
    assert!(signaled(&ctx, event));
}

#[test]
fn execute_only_once_calls_once_whatever_the_period() {
    let (ctx, mut memory) = timer_ctx(true);
    let timer = create(&ctx, &mut memory, 0, 0x0040_1000, 5, 0, 10, 8);
    run(&ctx, &mut memory, timer);
    assert_eq!(went_to(&memory).0, 0x0040_1000);
    run(&ctx, &mut memory, timer);
    assert_eq!(went_to(&memory).0, END);
}

#[test]
fn a_changed_timer_comes_due_at_its_new_time() {
    let (ctx, mut memory) = timer_ctx(true);
    // Due in an hour.
    let timer = create(&ctx, &mut memory, 0, 0x0040_1000, 5, 3_600_000, 0, 0);
    assert_eq!(api(&ctx, &mut memory, "ChangeTimerQueueTimer", &[0, u64::from(timer), 0, 0]), 1);
    let began = std::time::Instant::now();
    run(&ctx, &mut memory, timer);
    assert!(began.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(went_to(&memory).0, 0x0040_1000);
    assert_eq!(api(&ctx, &mut memory, "ChangeTimerQueueTimer", &[0, 0x1234, 0, 0]), 0, "no such timer");
}

#[test]
fn a_32_bit_timer_callback_finds_its_arguments_on_the_stack() {
    let (ctx, mut memory) = timer_ctx(false);
    let timer = create(&ctx, &mut memory, 0, 0x0040_1000, 0xFFFF_FFF0, 0, 0, 0);
    run(&ctx, &mut memory, timer);
    let resume = memory.resumed.expect("the thread goes on");
    assert_eq!(resume.eip, 0x0040_1000);
    assert_eq!(memory.read_u32(resume.esp), Some(ENTRY), "returns into the entry");
    assert_eq!((memory.read_u32(resume.esp + 4), memory.read_u32(resume.esp + 8)), (Some(0xFFFF_FFF0), Some(1)));
}

#[test]
fn a_timer_queue_deletes_its_timers() {
    let (ctx, mut memory) = timer_ctx(true);
    let queue = api(&ctx, &mut memory, "CreateTimerQueue", &[]);
    assert_ne!(queue, 0);
    let first = create(&ctx, &mut memory, queue, 0x0040_1000, 1, 3_600_000, 0, 0);
    let second = create(&ctx, &mut memory, queue, 0x0040_2000, 2, 3_600_000, 0, 0);
    let other = create(&ctx, &mut memory, 0, 0x0040_3000, 3, 3_600_000, 0, 0);
    assert_eq!(api(&ctx, &mut memory, "CreateTimerQueueTimer", &[0x9000, 0x1234, 0x0040_1000, 0, 0, 0, 0]), 0, "no such queue");
    // From the timers' own thread: nothing to wait for.
    assert_eq!(api(&ctx, &mut memory, "DeleteTimerQueueEx", &[queue, INVALID_HANDLE_VALUE]), 1);
    for timer in [first, second] {
        assert!(!is_timer(&ctx, timer));
        assert!(signaled(&ctx, memory.read_u64(timer + STOP).unwrap() as u32), "told to stop");
    }
    assert!(is_timer(&ctx, other), "another queue's");
    assert_eq!(api(&ctx, &mut memory, "DeleteTimerQueue", &[queue]), 0, "gone");
    assert_eq!(api(&ctx, &mut memory, "CreateTimerQueueTimer", &[0x9000, queue, 0x0040_1000, 0, 0, 0, 0]), 0);
}

#[test]
fn bad_arguments_are_refused() {
    let (ctx, mut memory) = timer_ctx(true);
    assert_eq!(api(&ctx, &mut memory, "CreateTimerQueueTimer", &[0, 0, 0x0040_1000, 0, 0, 0, 0]), 0);
    assert_eq!(api(&ctx, &mut memory, "CreateTimerQueueTimer", &[0x9000, 0, 0, 0, 0, 0, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_PARAMETER);
    assert!(memory.threads.is_empty());
}

// ── The thread pool (#312) ──

/// Where the threads of submitted callbacks start (`OTW_ThreadpoolCallback`).
const POOL_ENTRY: u32 = 0x7000_0410;
/// Where a FILETIME due time is.
const DUE_TIME: u32 = 0x9100;

fn pool_ctx(wide: bool) -> (ApiContext, Noting) {
    use crate::kernel::syscall::SystemCalls;
    let (ctx, _) = if wide { x64() } else { x86() };
    let entries = [(TIMER_THREAD.to_string(), ENTRY), (POOL_CALL.to_string(), POOL_ENTRY), (WAIT_THREAD.to_string(), WAIT_ENTRY)];
    let ctx = ApiContext { builtin: std::rc::Rc::new(entries.into_iter().collect()), ..ctx };
    let mut memory = Noting::new(wide);
    // Thread ids of its own (#354).
    memory.thread = ctx.new_thread_id(1);
    (ctx, memory)
}

fn other_thread(ctx: &ApiContext) -> u32 {
    use crate::kernel::syscall::SystemCalls;
    ctx.new_thread_id(2)
}

/// The parameters of the threads started at `OTW_ThreadpoolCallback`.
fn pool_calls(ctx: &ApiContext) -> Vec<u32> {
    let mut keys: Vec<u32> = ctx.shared.borrow().sync.starts.values().filter(|s| s.0 == POOL_ENTRY).map(|s| s.1 as u32).collect();
    keys.sort_unstable();
    keys
}

/// A submitted callback's thread at its start.
fn start_call(ctx: &ApiContext, memory: &mut Noting, key: u32) {
    memory.at_entry(SP, END);
    memory.resumed = None;
    memory.resumed_full = None;
    api(ctx, memory, POOL_CALL, &[u64::from(key)]);
}

/// Its callback returns into it.
fn return_call(ctx: &ApiContext, memory: &mut Noting) {
    memory.returned(0);
    memory.resumed = None;
    memory.resumed_full = None;
    api(ctx, memory, POOL_CALL, &[0]);
}

fn idle(ctx: &ApiContext, object: u32) -> bool {
    let idle = ctx.shared.borrow().timer_queues.pool.objects.get(&object).expect("a thread-pool object").idle;
    signaled(ctx, idle)
}

fn known(ctx: &ApiContext, object: u32) -> bool {
    ctx.shared.borrow().timer_queues.pool.objects.contains_key(&object)
}

/// The instance of the one callback under way (#362).
fn instance(ctx: &ApiContext) -> u64 {
    let instances: Vec<u32> = ctx.shared.borrow().timer_queues.pool.instances.keys().copied().collect();
    assert_eq!(instances.len(), 1, "one callback under way: {instances:x?}");
    u64::from(instances[0])
}

/// Where a 64-bit thread went on: rip and RCX, RDX, R8, R9.
fn went_to4(memory: &Noting) -> (u64, [u64; 4]) {
    let full = memory.resumed_full.clone().expect("the thread goes on");
    (full.rip, [full.gpr[1], full.gpr[2], full.gpr[8], full.gpr[9]])
}

#[test]
fn submitted_work_goes_on_in_its_callback_on_a_thread_of_its_own() {
    // SubmitThreadpoolWork called the callback at once, nested, on the
    // submitting thread: one that waited for something the submitter did
    // after submitting waited for good.
    let (ctx, mut memory) = pool_ctx(true);
    let submitter = memory.thread;
    let work = api(&ctx, &mut memory, "CreateThreadpoolWork", &[HIGH, DATA, 0]) as u32;
    assert_ne!(work, 0);
    assert!(idle(&ctx, work));
    api(&ctx, &mut memory, "SubmitThreadpoolWork", &[u64::from(work)]);
    assert!(memory.calls.is_empty(), "not called on the submitting thread");
    assert!(!idle(&ctx, work), "a callback is queued");
    let keys = pool_calls(&ctx);
    assert_eq!(keys.len(), 1, "a thread of its own");
    // WaitForThreadpoolWorkCallbacks waits (the submitter comes off the
    // CPU) until the callback has returned.
    memory.suspends = true;
    api(&ctx, &mut memory, "WaitForThreadpoolWorkCallbacks", &[u64::from(work), 0]);
    assert!(ctx.shared.borrow().sync.waits_for_thread(submitter));
    memory.suspends = false;
    memory.thread = other_thread(&ctx);
    start_call(&ctx, &mut memory, keys[0]);
    // PTP_WORK_CALLBACK(instance, context, work), returning into the entry;
    // the instance is the call's own (#362), not the work.
    let work64 = u64::from(work);
    let call = instance(&ctx);
    assert_ne!(call, work64);
    assert_eq!(went_to4(&memory), (HIGH, [call, DATA, work64, 0]));
    let rsp = memory.resumed_full.clone().unwrap().gpr[4];
    assert_eq!(memory.read_u64(rsp as u32), Some(u64::from(POOL_ENTRY)));
    assert!(memory.calls.is_empty(), "nothing called from inside OTW");
    assert!(!idle(&ctx, work), "under way");
    return_call(&ctx, &mut memory);
    assert_eq!(went_to(&memory).0, END, "the thread ends");
    assert_eq!(own_code::running(&ctx, memory.thread), None);
    assert!(ctx.shared.borrow().timer_queues.pool.instances.is_empty(), "the instance is gone with its call");
    assert!(idle(&ctx, work));
    api(&ctx, &mut memory, "CloseThreadpoolWork", &[work64]);
    assert!(!known(&ctx, work));
}

#[test]
fn a_called_function_gets_its_arguments_as_they_are_on_a_thread_of_its_own() {
    // A toast's handler, ITypedEventHandler::Invoke(this, sender, args)
    // (#1520): no instance in the place of `this`.
    let (ctx, mut memory) = pool_ctx(true);
    assert!(submit_call(&ctx, &mut memory, HIGH, &[0x7000, 0x1234, 0x5678]));
    assert!(memory.calls.is_empty(), "not called on the submitting thread");
    let keys = pool_calls(&ctx);
    assert_eq!(keys.len(), 1);
    memory.thread = other_thread(&ctx);
    start_call(&ctx, &mut memory, keys[0]);
    assert_eq!(went_to4(&memory), (HIGH, [0x7000, 0x1234, 0x5678, 0]));
    assert!(ctx.shared.borrow().timer_queues.pool.instances.is_empty(), "no instance made");
    return_call(&ctx, &mut memory);
    assert_eq!(went_to(&memory).0, END, "the thread ends");
}

#[test]
fn waiting_with_cancel_drops_the_callbacks_not_yet_started() {
    let (ctx, mut memory) = pool_ctx(true);
    let work = api(&ctx, &mut memory, "CreateThreadpoolWork", &[0x0040_1000, 5, 0]);
    api(&ctx, &mut memory, "SubmitThreadpoolWork", &[work]);
    api(&ctx, &mut memory, "SubmitThreadpoolWork", &[work]);
    let keys = pool_calls(&ctx);
    assert_eq!(keys.len(), 2);
    // The first has started; the second is cancelled.
    let submitter = memory.thread;
    memory.thread = other_thread(&ctx);
    start_call(&ctx, &mut memory, keys[0]);
    assert_eq!(went_to(&memory).0, 0x0040_1000);
    let worker = memory.thread;
    memory.thread = submitter;
    memory.suspends = true;
    api(&ctx, &mut memory, "WaitForThreadpoolWorkCallbacks", &[work, 1]);
    assert!(ctx.shared.borrow().sync.waits_for_thread(submitter), "the one under way is waited for");
    memory.suspends = false;
    // The cancelled one's thread makes no call.
    let mut later = Noting::new(true);
    later.thread = other_thread(&ctx);
    start_call(&ctx, &mut later, keys[1]);
    assert!(later.resumed_full.is_none() && later.calls.is_empty());
    memory.thread = worker;
    return_call(&ctx, &mut memory);
    assert!(idle(&ctx, work as u32));
}

#[test]
fn a_32_bit_simple_callback_finds_its_arguments_on_the_stack() {
    let (ctx, mut memory) = pool_ctx(false);
    assert_eq!(api(&ctx, &mut memory, "TrySubmitThreadpoolCallback", &[0x0040_1000, 0xFFFF_FFF0, 0]), 1);
    assert!(memory.calls.is_empty());
    let keys = pool_calls(&ctx);
    memory.thread = other_thread(&ctx);
    start_call(&ctx, &mut memory, keys[0]);
    let resume = memory.resumed.expect("the thread goes on");
    assert_eq!(resume.eip, 0x0040_1000);
    assert_eq!(memory.read_u32(resume.esp), Some(POOL_ENTRY), "returns into the entry");
    // PTP_SIMPLE_CALLBACK(instance, context): an instance, not NULL (#362).
    assert_eq!(memory.read_u32(resume.esp + 4).map(u64::from), Some(instance(&ctx)));
    assert_ne!(memory.read_u32(resume.esp + 4), Some(0));
    assert_eq!(memory.read_u32(resume.esp + 8), Some(0xFFFF_FFF0));
    assert_eq!(api(&ctx, &mut memory, "TrySubmitThreadpoolCallback", &[0, 0, 0]), 0);
}

#[test]
fn closed_work_is_forgotten_once_its_callbacks_are_done() {
    let (ctx, mut memory) = pool_ctx(true);
    let work = api(&ctx, &mut memory, "CreateThreadpoolWork", &[0x0040_1000, 5, 0]);
    api(&ctx, &mut memory, "SubmitThreadpoolWork", &[work]);
    memory.thread = other_thread(&ctx);
    start_call(&ctx, &mut memory, pool_calls(&ctx)[0]);
    api(&ctx, &mut memory, "CloseThreadpoolWork", &[work]);
    assert!(known(&ctx, work as u32), "a callback is under way");
    api(&ctx, &mut memory, "SubmitThreadpoolWork", &[work]);
    assert_eq!(pool_calls(&ctx).len(), 1, "closed: nothing more is submitted");
    return_call(&ctx, &mut memory);
    assert!(!known(&ctx, work as u32));
}

/// A thread-pool timer or wait's thread runs (at its start, or again).
fn run_pool(ctx: &ApiContext, memory: &mut Noting, block: u32) {
    run(ctx, memory, block);
}

#[test]
fn a_threadpool_timer_fires_when_set_and_waits_to_be_set_again() {
    // CreateThreadpoolTimer and SetThreadpoolTimer were accepted, and the
    // callback never ran.
    let (ctx, mut memory) = pool_ctx(true);
    let timer = api(&ctx, &mut memory, "CreateThreadpoolTimer", &[HIGH, DATA, 0]) as u32;
    assert_ne!(timer, 0);
    assert_eq!(memory.threads.last().copied(), Some((ENTRY, timer)));
    assert_eq!(api(&ctx, &mut memory, "IsThreadpoolTimerSet", &[u64::from(timer)]), 0);
    // Not set: its thread waits.
    memory.suspends = true;
    run_pool(&ctx, &mut memory, timer);
    assert!(memory.resumed_full.is_none());
    assert!(ctx.shared.borrow().sync.waits_for_thread(memory.thread));
    // Due at once (an absolute time long past).
    memory.write_u64(DUE_TIME, 0).unwrap();
    api(&ctx, &mut memory, "SetThreadpoolTimer", &[u64::from(timer), u64::from(DUE_TIME), 0, 0]);
    assert_eq!(api(&ctx, &mut memory, "IsThreadpoolTimerSet", &[u64::from(timer)]), 1);
    memory.suspends = false;
    run_pool(&ctx, &mut memory, timer);
    // PTP_TIMER_CALLBACK(instance, context, timer).
    let timer64 = u64::from(timer);
    assert_eq!(went_to4(&memory), (HIGH, [instance(&ctx), DATA, timer64, 0]));
    assert!(memory.calls.is_empty());
    assert!(!idle(&ctx, timer), "under way");
    // Back from it: the thread of a timer with no period waits for it to
    // be set again rather than ending. (It counts as set until it is given
    // NULL: `timer-due`, pool2834.c, #2834.)
    memory.suspends = true;
    run_pool(&ctx, &mut memory, timer);
    assert!(memory.resumed_full.is_none(), "waits");
    assert!(idle(&ctx, timer));
    assert_eq!(api(&ctx, &mut memory, "IsThreadpoolTimerSet", &[u64::from(timer)]), 1);
    api(&ctx, &mut memory, "SetThreadpoolTimer", &[u64::from(timer), 0, 0, 0]);
    assert_eq!(api(&ctx, &mut memory, "IsThreadpoolTimerSet", &[u64::from(timer)]), 0);
    // Every 5 ms from now.
    memory.suspends = false;
    api(&ctx, &mut memory, "SetThreadpoolTimer", &[u64::from(timer), u64::from(DUE_TIME), 5, 0]);
    for _ in 0..2 {
        run_pool(&ctx, &mut memory, timer);
        assert_eq!(went_to4(&memory).0, HIGH);
    }
    // Closed with its callback under way: its thread stops once it returns.
    let thread = memory.thread;
    memory.thread = other_thread(&ctx);
    api(&ctx, &mut memory, "CloseThreadpoolTimer", &[timer64]);
    assert!(known(&ctx, timer));
    memory.thread = thread;
    run_pool(&ctx, &mut memory, timer);
    assert_eq!(went_to(&memory).0, END, "stopped, though due");
    assert!(!known(&ctx, timer));
}

#[test]
fn a_threadpool_wait_calls_back_once_for_its_object_or_its_timeout() {
    let (ctx, mut memory) = pool_ctx(true);
    let event = crate::win32::sync::dispatch(&ctx, &mut memory, "CreateEventW", &[0, 0, 0, 0]).unwrap().value;
    let wait = api(&ctx, &mut memory, "CreateThreadpoolWait", &[HIGH, DATA, 0]) as u32;
    let wait64 = u64::from(wait);
    api(&ctx, &mut memory, "SetThreadpoolWait", &[wait64, u64::from(event), 0]);
    crate::win32::sync::dispatch(&ctx, &mut memory, "SetEvent", &[event]).unwrap();
    run_pool(&ctx, &mut memory, wait);
    // PTP_WAIT_CALLBACK(instance, context, wait, WAIT_OBJECT_0).
    assert_eq!(went_to4(&memory), (HIGH, [instance(&ctx), DATA, wait64, 0]));
    assert!(!signaled(&ctx, event), "the wait took the auto-reset event");
    // Once: back from the callback, it waits to be set again, though the
    // event is set.
    crate::win32::sync::dispatch(&ctx, &mut memory, "SetEvent", &[event]).unwrap();
    memory.suspends = true;
    run_pool(&ctx, &mut memory, wait);
    assert!(memory.resumed_full.is_none());
    assert!(signaled(&ctx, event));
    // Set again with a timeout (relative, 1 ms) on an object not
    // signalled: WAIT_TIMEOUT.
    crate::win32::sync::dispatch(&ctx, &mut memory, "ResetEvent", &[event]).unwrap();
    memory.write_u64(DUE_TIME, (-10_000i64) as u64).unwrap();
    api(&ctx, &mut memory, "SetThreadpoolWait", &[wait64, u64::from(event), u64::from(DUE_TIME)]);
    memory.suspends = false;
    run_pool(&ctx, &mut memory, wait);
    assert_eq!(went_to4(&memory), (HIGH, [instance(&ctx), DATA, wait64, u64::from(WAIT_TIMEOUT)]));
    // Waiting for its callbacks from another thread, then closing it.
    let thread = memory.thread;
    memory.thread = other_thread(&ctx);
    memory.suspends = true;
    api(&ctx, &mut memory, "WaitForThreadpoolWaitCallbacks", &[wait64, 0]);
    assert!(ctx.shared.borrow().sync.waits_for_thread(memory.thread), "a callback is under way");
    api(&ctx, &mut memory, "CloseThreadpoolWait", &[wait64]);
    memory.suspends = false;
    memory.thread = thread;
    run_pool(&ctx, &mut memory, wait);
    assert_eq!(went_to(&memory).0, END);
    assert!(!known(&ctx, wait));
}

#[test]
fn a_32_bit_threadpool_timer_callback_finds_its_arguments_on_the_stack() {
    let (ctx, mut memory) = pool_ctx(false);
    let timer = api(&ctx, &mut memory, "CreateThreadpoolTimer", &[0x0040_1000, 0xFFFF_FFF0, 0]) as u32;
    memory.write_u64(DUE_TIME, 0).unwrap();
    api(&ctx, &mut memory, "SetThreadpoolTimer", &[u64::from(timer), u64::from(DUE_TIME), 0, 0]);
    run_pool(&ctx, &mut memory, timer);
    let resume = memory.resumed.expect("the thread goes on");
    assert_eq!(resume.eip, 0x0040_1000);
    assert_eq!(memory.read_u32(resume.esp), Some(ENTRY));
    let args: Vec<u32> = (1..=3).map(|i| memory.read_u32(resume.esp + 4 * i).unwrap()).collect();
    assert_eq!(args, [instance(&ctx) as u32, 0xFFFF_FFF0, timer]);
}

#[test]
fn the_thread_pool_reaches_32_bit_programs_with_their_stack_slots() {
    // The 32-bit path had its own SubmitThreadpoolWork (`modern`), which
    // called the callback at once.
    for (name, slots) in [
        ("CreateThreadpoolWork", 3), ("SubmitThreadpoolWork", 1), ("TrySubmitThreadpoolCallback", 3),
        ("WaitForThreadpoolWorkCallbacks", 2), ("CloseThreadpoolWork", 1), ("CreateThreadpoolTimer", 3),
        ("SetThreadpoolTimer", 4), ("IsThreadpoolTimerSet", 1), ("CreateThreadpoolWait", 3), ("SetThreadpoolWait", 3),
        // #362
        ("CallbackMayRunLong", 1), ("DisassociateCurrentThreadFromCallback", 1), ("SetEventWhenCallbackReturns", 2),
        ("ReleaseSemaphoreWhenCallbackReturns", 3), ("ReleaseMutexWhenCallbackReturns", 2),
        ("LeaveCriticalSectionWhenCallbackReturns", 2), ("FreeLibraryWhenCallbackReturns", 2),
    ] {
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        assert_eq!(crate::win32::arg_count("KERNEL32.dll", &import), Some(slots), "{name}");
        assert_eq!(crate::win32::modern::arg_count(name), None, "{name}: workers', not modern's");
    }
}

#[test]
fn bad_thread_pool_arguments_are_refused() {
    let (ctx, mut memory) = pool_ctx(true);
    assert_eq!(api(&ctx, &mut memory, "CreateThreadpoolWork", &[0, 0, 0]), 0);
    assert_eq!(api(&ctx, &mut memory, "CreateThreadpoolTimer", &[0, 0, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_PARAMETER);
    // Not a timer: nothing happens.
    api(&ctx, &mut memory, "SetThreadpoolTimer", &[0x1234, 0, 0, 0]);
    assert_eq!(api(&ctx, &mut memory, "IsThreadpoolTimerSet", &[0x1234]), 0);
    assert!(memory.threads.is_empty());
}

// ── Callback instances (#362) ──

fn sync(ctx: &ApiContext, memory: &mut Noting, name: &str, args: &[u32]) -> u32 {
    crate::win32::sync::dispatch(ctx, memory, name, args).unwrap().value
}

fn object_of(ctx: &ApiContext, handle: u32) -> Object {
    ctx.shared.borrow().sync.objects.get(&handle).cloned().expect("an object")
}

/// A critical section at `at`, entered once by `thread`.
fn entered_section(memory: &mut Noting, at: u32, thread: u32) {
    use crate::win32::native::{CS_OWNER, CS_RECURSION};
    memory.write_bytes(at, &[0; 0x28]).unwrap();
    memory.write_u32(at + CS_RECURSION, 1).unwrap();
    memory.write_u32(at + CS_OWNER, thread).unwrap();
}

/// Submitted work whose callback is under way on a thread of its own:
/// (work, its instance, the callback's thread).
fn work_under_way(ctx: &ApiContext, memory: &mut Noting, callback: u64) -> (u64, u64, u32) {
    let work = api(ctx, memory, "CreateThreadpoolWork", &[callback, DATA, 0]);
    api(ctx, memory, "SubmitThreadpoolWork", &[work]);
    memory.thread = other_thread(ctx);
    start_call(ctx, memory, *pool_calls(ctx).last().unwrap());
    (work, instance(ctx), memory.thread)
}

/// Each `...WhenCallbackReturns` is done on the callback's thread once it
/// returns, not before; the work is idle after.
fn callback_returns_do_what_the_instance_asked(wide: bool) {
    let (ctx, mut memory) = pool_ctx(wide);
    let callback = if wide { HIGH } else { 0x0040_1000 };
    let (work, call, worker) = work_under_way(&ctx, &mut memory, callback);
    let event = sync(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
    let semaphore = sync(&ctx, &mut memory, "CreateSemaphoreW", &[0, 0, 5, 0]);
    let mutex = sync(&ctx, &mut memory, "CreateMutexW", &[0, 1, 0]);
    let section = 0x9200;
    entered_section(&mut memory, section, worker);
    // A 64-bit program's arguments come whole: the instance is a pointer.
    let section64 = u64::from(section);
    for (name, args) in [
        ("SetEventWhenCallbackReturns", vec![call, u64::from(event)]),
        ("ReleaseSemaphoreWhenCallbackReturns", vec![call, u64::from(semaphore), 2]),
        ("ReleaseMutexWhenCallbackReturns", vec![call, u64::from(mutex)]),
        ("LeaveCriticalSectionWhenCallbackReturns", vec![call, section64]),
        ("FreeLibraryWhenCallbackReturns", vec![call, 0x1000_0000]),
    ] {
        api(&ctx, &mut memory, name, &args);
    }
    assert_eq!(api(&ctx, &mut memory, "CallbackMayRunLong", &[call]), 1, "every callback has a thread of its own");
    // Nothing yet: the callback is still running.
    assert!(!signaled(&ctx, event));
    assert!(matches!(object_of(&ctx, semaphore), Object::Semaphore { count: 0, .. }));
    assert!(matches!(object_of(&ctx, mutex), Object::Mutex { owner, .. } if owner == worker));
    assert_eq!(memory.read_u32(section + crate::win32::native::CS_OWNER), Some(worker));
    assert!(!idle(&ctx, work as u32));
    return_call(&ctx, &mut memory);
    assert!(signaled(&ctx, event));
    assert!(matches!(object_of(&ctx, semaphore), Object::Semaphore { count: 2, .. }));
    assert!(matches!(object_of(&ctx, mutex), Object::Mutex { owner: 0, .. }), "released by its owner, the callback's thread");
    assert_eq!(memory.read_u32(section + crate::win32::native::CS_OWNER), Some(0));
    assert!(idle(&ctx, work as u32));
    assert!(ctx.shared.borrow().timer_queues.pool.instances.is_empty());
}

#[test]
fn a_callback_returning_does_what_its_instance_asked() {
    callback_returns_do_what_the_instance_asked(true);
}

#[test]
fn a_32_bit_callback_returning_does_what_its_instance_asked() {
    callback_returns_do_what_the_instance_asked(false);
}

#[test]
fn a_disassociated_callback_is_no_longer_waited_for() {
    for wide in [true, false] {
        let (ctx, mut memory) = pool_ctx(wide);
        let submitter = memory.thread;
        let (work, call, first) = work_under_way(&ctx, &mut memory, 0x0040_1000);
        memory.thread = submitter;
        api(&ctx, &mut memory, "SubmitThreadpoolWork", &[work]);
        memory.thread = other_thread(&ctx);
        start_call(&ctx, &mut memory, *pool_calls(&ctx).last().unwrap());
        let second = memory.thread;
        // The first lets go of its work: only the second is waited for.
        memory.thread = first;
        api(&ctx, &mut memory, "DisassociateCurrentThreadFromCallback", &[call]);
        api(&ctx, &mut memory, "DisassociateCurrentThreadFromCallback", &[call]);
        assert!(!idle(&ctx, work as u32), "the second is under way");
        memory.thread = second;
        return_call(&ctx, &mut memory);
        assert!(idle(&ctx, work as u32), "the first, disassociated, is not waited for");
        memory.thread = submitter;
        assert_eq!(api(&ctx, &mut memory, "WaitForThreadpoolWorkCallbacks", &[work, 0]), 0);
        assert!(!ctx.shared.borrow().sync.waits_for_thread(submitter));
        // It returns later: not counted a second time, and its
        // `...WhenCallbackReturns` still happen then.
        let event = sync(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
        memory.thread = first;
        api(&ctx, &mut memory, "SetEventWhenCallbackReturns", &[call, u64::from(event)]);
        api(&ctx, &mut memory, "SubmitThreadpoolWork", &[work]);
        assert!(!idle(&ctx, work as u32), "a third is queued");
        return_call(&ctx, &mut memory);
        assert!(signaled(&ctx, event));
        assert!(!idle(&ctx, work as u32), "the third is still queued: the first's return took nothing off");
        let outstanding = ctx.shared.borrow().timer_queues.pool.objects[&(work as u32)].outstanding;
        assert_eq!(outstanding, 1);
    }
}

#[test]
fn a_threadpool_timer_callback_has_an_instance_whose_asks_are_done_when_it_returns() {
    let (ctx, mut memory) = pool_ctx(true);
    let timer = api(&ctx, &mut memory, "CreateThreadpoolTimer", &[HIGH, DATA, 0]) as u32;
    memory.write_u64(DUE_TIME, 0).unwrap();
    api(&ctx, &mut memory, "SetThreadpoolTimer", &[u64::from(timer), u64::from(DUE_TIME), 0, 0]);
    run_pool(&ctx, &mut memory, timer);
    let call = went_to4(&memory).1[0];
    assert_eq!(call, instance(&ctx));
    assert_ne!(call, u64::from(timer), "the call's own, not the timer");
    let event = sync(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
    api(&ctx, &mut memory, "SetEventWhenCallbackReturns", &[call, u64::from(event)]);
    assert!(!signaled(&ctx, event));
    memory.suspends = true;
    run_pool(&ctx, &mut memory, timer);
    assert!(signaled(&ctx, event));
    assert!(idle(&ctx, timer));
    assert!(ctx.shared.borrow().timer_queues.pool.instances.is_empty());
}

#[test]
fn a_timer_queue_timers_callback_has_no_instance() {
    let (ctx, mut memory) = pool_ctx(true);
    let at: u32 = 0x9000;
    assert_eq!(api(&ctx, &mut memory, "CreateTimerQueueTimer", &[u64::from(at), 0, HIGH, DATA, 0, 0, 0]), 1);
    let timer = memory.read_ptr(at).unwrap() as u32;
    run(&ctx, &mut memory, timer);
    assert_eq!(went_to(&memory), (HIGH, DATA, 1));
    assert!(ctx.shared.borrow().timer_queues.pool.instances.is_empty());
    run(&ctx, &mut memory, timer);
    assert_eq!(went_to(&memory).0, END);
}

#[test]
fn instance_helpers_given_no_instance_do_nothing() {
    let (ctx, mut memory) = pool_ctx(true);
    let event = sync(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
    for (name, args) in [
        ("SetEventWhenCallbackReturns", vec![0, u64::from(event)]),
        ("SetEventWhenCallbackReturns", vec![0x1234, u64::from(event)]),
        ("DisassociateCurrentThreadFromCallback", vec![0]),
        ("FreeLibraryWhenCallbackReturns", vec![0, 0x1000_0000]),
    ] {
        api(&ctx, &mut memory, name, &args);
    }
    assert!(!signaled(&ctx, event));
    assert!(ctx.shared.borrow().timer_queues.pool.instances.is_empty());
}

// ── RegisterWaitForSingleObject (#313) ──

/// Where registered waits' threads start (`OTW_WaitThread`).
const WAIT_ENTRY: u32 = 0x7000_0420;

/// RegisterWaitForSingleObject(&wait, object, callback, context, timeout,
/// flags): the wait, its thread started at [`WAIT_ENTRY`].
fn register(ctx: &ApiContext, memory: &mut Noting, object: u32, callback: u64, context: u64, timeout: u32, flags: u32) -> u32 {
    let at: u32 = 0x9000;
    let args = [u64::from(at), u64::from(object), callback, context, u64::from(timeout), u64::from(flags)];
    assert_eq!(api(ctx, memory, "RegisterWaitForSingleObject", &args), 1);
    let wait = memory.read_ptr(at).unwrap() as u32;
    assert_eq!(memory.threads.last().copied(), Some((WAIT_ENTRY, wait)), "a built-in entry, no code of OTW's in the process");
    wait
}

fn event(ctx: &ApiContext, memory: &mut Noting, manual: u32) -> u32 {
    crate::win32::sync::dispatch(ctx, memory, "CreateEventW", &[0, manual, 0, 0]).unwrap().value
}

fn set_event(ctx: &ApiContext, memory: &mut Noting, event: u32) {
    crate::win32::sync::dispatch(ctx, memory, "SetEvent", &[event]).unwrap();
}

#[test]
fn a_registered_wait_goes_on_in_its_callback_each_time_its_object_is_signalled() {
    let (ctx, mut memory) = pool_ctx(true);
    let object = event(&ctx, &mut memory, 0);
    let wait = register(&ctx, &mut memory, object, HIGH, DATA, INFINITE, 0);
    set_event(&ctx, &mut memory, object);
    run(&ctx, &mut memory, wait);
    // WAITORTIMERCALLBACK(context, FALSE): signalled, not timed out;
    // returning into the entry.
    assert_eq!(went_to(&memory), (HIGH, DATA, 0));
    let rsp = memory.resumed_full.clone().unwrap().gpr[4];
    assert_eq!(memory.read_u64(rsp as u32), Some(u64::from(WAIT_ENTRY)));
    assert!(memory.calls.is_empty(), "nothing called from inside OTW");
    // Back from it: it waits again.
    memory.suspends = true;
    run(&ctx, &mut memory, wait);
    assert!(memory.resumed_full.is_none());
    assert!(ctx.shared.borrow().sync.waits_for_thread(memory.thread));
    memory.suspends = false;
    set_event(&ctx, &mut memory, object);
    run(&ctx, &mut memory, wait);
    assert_eq!(went_to(&memory), (HIGH, DATA, 0), "again");
    // UnregisterWaitEx(wait, event) from another thread, the callback
    // under way: the thread sets the event on its way out (#128).
    let done = event(&ctx, &mut memory, 1);
    let thread = memory.thread;
    memory.thread = other_thread(&ctx);
    assert_eq!(api(&ctx, &mut memory, "UnregisterWaitEx", &[u64::from(wait), u64::from(done)]), 1);
    assert!(!signaled(&ctx, done));
    memory.thread = thread;
    set_event(&ctx, &mut memory, object);
    run(&ctx, &mut memory, wait);
    assert_eq!(went_to(&memory).0, END, "stopped, though its object is signalled");
    assert!(signaled(&ctx, done));
}

#[test]
fn a_registered_wait_that_times_out_says_so_and_once_calls_back_once() {
    let (ctx, mut memory) = pool_ctx(true);
    let object = event(&ctx, &mut memory, 0);
    let wait = register(&ctx, &mut memory, object, 0x0040_1000, 5, 0, EXECUTE_ONLY_ONCE as u32);
    run(&ctx, &mut memory, wait);
    assert_eq!(went_to(&memory), (0x0040_1000, 5, 1), "timed out: TRUE");
    run(&ctx, &mut memory, wait);
    assert_eq!(went_to(&memory).0, END, "WT_EXECUTEONLYONCE");
    assert_eq!(memory.read_u32(wait + COMPLETION), Some(EXITED));
}

/// A handle closed under a registered wait (#1382, `wait1382.c`
/// `closepend`, `closepend1000`): with no timeout the wait never calls and
/// nothing is raised; with one, the pool raises
/// STATUS_THREADPOOL_HANDLE_EXCEPTION in the wait's own thread instead of
/// calling back, and the process ends with it.
#[test]
fn a_handle_closed_under_a_registered_wait_ends_the_process_from_the_pools_thread_if_the_wait_has_a_timeout() {
    for wide in [true, false] {
        let (ctx, mut memory) = pool_ctx(wide);
        let object = event(&ctx, &mut memory, 0);
        let wait = register(&ctx, &mut memory, object, 0x0040_1000, 5, 1000, 0);
        win32(&ctx, &mut memory, "CloseHandle", &[object]);
        memory.at_entry(SP, END);
        let outcome = call(&ctx, &mut memory, WAIT_THREAD, &[u64::from(wait)]).unwrap();
        assert_eq!(outcome.exit_code, Some(0xC000_070A), "64-bit: {wide}");
        assert!(memory.calls.is_empty(), "no callback");
        assert!(memory.resumed_full.is_none() && memory.resumed.is_none(), "not on into the callback");
        assert_eq!(memory.read_u32(wait + COMPLETION), Some(EXITED));
        assert_eq!(own_code::running(&ctx, memory.thread), None);

        let (ctx, mut memory) = pool_ctx(wide);
        let object = event(&ctx, &mut memory, 0);
        let wait = register(&ctx, &mut memory, object, 0x0040_1000, 5, INFINITE, 0);
        win32(&ctx, &mut memory, "CloseHandle", &[object]);
        memory.at_entry(SP, END);
        let outcome = call(&ctx, &mut memory, WAIT_THREAD, &[u64::from(wait)]).unwrap();
        assert_eq!(outcome.exit_code, None, "no timeout: nothing raised");
        assert!(memory.calls.is_empty(), "no callback");
        assert_eq!(memory.read_u32(wait + COMPLETION), Some(EXITED), "the thread ends");
    }
}

#[test]
fn a_32_bit_registered_wait_finds_its_arguments_on_the_stack() {
    let (ctx, mut memory) = pool_ctx(false);
    let object = event(&ctx, &mut memory, 1);
    set_event(&ctx, &mut memory, object);
    let wait = register(&ctx, &mut memory, object, 0x0040_1000, 0xC0FFEE, 500, 0);
    run(&ctx, &mut memory, wait);
    let resume = memory.resumed.expect("the thread goes on");
    assert_eq!(resume.eip, 0x0040_1000);
    assert_eq!(memory.read_u32(resume.esp), Some(WAIT_ENTRY));
    assert_eq!((memory.read_u32(resume.esp + 4), memory.read_u32(resume.esp + 8)), (Some(0xC0FFEE), Some(0)));
}

#[test]
fn an_arm64_registered_wait_goes_on_in_its_callback_with_arm64_registers() {
    // #313: its thread ran x64 code OTW wrote into the process.
    let (ctx, mut memory) = pool_ctx(true);
    memory.arm64 = true;
    let object = event(&ctx, &mut memory, 1);
    set_event(&ctx, &mut memory, object);
    let wait = register(&ctx, &mut memory, object, HIGH, DATA, INFINITE, 0);
    let mut full = crate::kernel::memory::FullRegisters::default();
    full.arm64_sp = u64::from(SP);
    full.arm64_x[30] = END;
    memory.full = Some(full);
    api(&ctx, &mut memory, WAIT_THREAD, &[u64::from(wait)]);
    let full = memory.resumed_full.clone().expect("the thread goes on");
    assert_eq!((full.arm64_pc, full.arm64_x[0], full.arm64_x[1]), (HIGH, DATA, 0));
    assert_eq!((full.arm64_x[30], full.arm64_sp), (u64::from(WAIT_ENTRY), u64::from(SP)), "returns into the entry");
}

// ── A wait's handle value, held past a close (#1480) ──

/// 5,000 events made and closed (more than `handle_values::QUARANTINE`
/// values going back): whether `value` was handed out among them.
fn churn_hands_out(ctx: &ApiContext, memory: &mut Noting, value: u32) -> bool {
    let mut seen = false;
    for _ in 0..5_000 {
        let other = event(ctx, memory, 0);
        seen |= other == value;
        win32(ctx, memory, "CloseHandle", &[other]);
    }
    seen
}

#[test]
fn a_registered_waits_closed_object_keeps_its_value_until_the_wait_is_unregistered() {
    let (ctx, mut memory) = pool_ctx(true);
    let object = event(&ctx, &mut memory, 0);
    let wait = register(&ctx, &mut memory, object, HIGH, DATA, INFINITE, 0);
    // Signalled: the thread is in the callback, no wait of its under way;
    // it waits on the object's value again once the callback returns.
    set_event(&ctx, &mut memory, object);
    run(&ctx, &mut memory, wait);
    assert_eq!(went_to(&memory), (HIGH, DATA, 0));
    win32(&ctx, &mut memory, "CloseHandle", &[object]);
    assert_eq!(pinned_by(&ctx, wait), Some(object));
    assert!(!churn_hands_out(&ctx, &mut memory, object), "the wait's value, another object's");
    assert!(!ctx.shared.borrow().kernel_handles.is_back(object));
    // Unregistered: let go, and handed out again after the quarantine.
    assert_eq!(api(&ctx, &mut memory, "UnregisterWait", &[u64::from(wait)]), 1);
    assert_eq!(pinned_by(&ctx, wait), None);
    assert!(ctx.shared.borrow().kernel_handles.is_back(object));
    assert!(churn_hands_out(&ctx, &mut memory, object));
}

#[test]
fn a_registered_wait_lets_its_objects_value_go_as_its_thread_ends() {
    let (ctx, mut memory) = pool_ctx(true);
    let object = event(&ctx, &mut memory, 0);
    // WT_EXECUTEONLYONCE, timed out: one call, then the thread ends.
    let wait = register(&ctx, &mut memory, object, 0x0040_1000, 5, 0, EXECUTE_ONLY_ONCE as u32);
    run(&ctx, &mut memory, wait);
    win32(&ctx, &mut memory, "CloseHandle", &[object]);
    assert!(!ctx.shared.borrow().kernel_handles.is_back(object), "pinned");
    run(&ctx, &mut memory, wait);
    assert_eq!(went_to(&memory).0, END);
    assert_eq!(pinned_by(&ctx, wait), None);
    assert!(ctx.shared.borrow().kernel_handles.is_back(object));
}

#[test]
fn a_threadpool_waits_closed_object_keeps_its_value_until_the_wait_is_set_otherwise() {
    let (ctx, mut memory) = pool_ctx(true);
    let first = event(&ctx, &mut memory, 0);
    let second = event(&ctx, &mut memory, 0);
    let wait = api(&ctx, &mut memory, "CreateThreadpoolWait", &[HIGH, DATA, 0]);
    api(&ctx, &mut memory, "SetThreadpoolWait", &[wait, u64::from(first), 0]);
    win32(&ctx, &mut memory, "CloseHandle", &[first]);
    assert!(!churn_hands_out(&ctx, &mut memory, first));
    // Set on another object: the first is let go, the second held.
    api(&ctx, &mut memory, "SetThreadpoolWait", &[wait, u64::from(second), 0]);
    assert!(ctx.shared.borrow().kernel_handles.is_back(first));
    win32(&ctx, &mut memory, "CloseHandle", &[second]);
    assert!(!ctx.shared.borrow().kernel_handles.is_back(second));
    // Closed: let go.
    api(&ctx, &mut memory, "CloseThreadpoolWait", &[wait]);
    assert_eq!(pinned_by(&ctx, wait as u32), None);
    assert!(ctx.shared.borrow().kernel_handles.is_back(second));
    // Two holders of one value: held until both let go.
    let shared = event(&ctx, &mut memory, 0);
    let (a, b) = (api(&ctx, &mut memory, "CreateThreadpoolWait", &[HIGH, DATA, 0]), api(&ctx, &mut memory, "CreateThreadpoolWait", &[HIGH, DATA, 0]));
    for w in [a, b] {
        api(&ctx, &mut memory, "SetThreadpoolWait", &[w, u64::from(shared), 0]);
    }
    win32(&ctx, &mut memory, "CloseHandle", &[shared]);
    api(&ctx, &mut memory, "SetThreadpoolWait", &[a, 0, 0]);
    assert!(!ctx.shared.borrow().kernel_handles.is_back(shared), "the other wait holds it");
    api(&ctx, &mut memory, "SetThreadpoolWait", &[b, 0, 0]);
    assert!(ctx.shared.borrow().kernel_handles.is_back(shared));
}
