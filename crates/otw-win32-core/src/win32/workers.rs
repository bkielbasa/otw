//! Work a program hands to other threads, and calls it queues to its own
//! (#309, #312): `QueueUserWorkItem`, the timer queues (`CreateTimerQueue`,
//! `CreateTimerQueueTimer`, `ChangeTimerQueueTimer`,
//! `DeleteTimerQueueTimer`, `DeleteTimerQueueEx`, ...), `QueueUserAPC`, and
//! the thread pool of Vista and later: work (`CreateThreadpoolWork`,
//! `SubmitThreadpoolWork`, `TrySubmitThreadpoolCallback`), timers
//! (`CreateThreadpoolTimer`, `SetThreadpoolTimer`) and waits
//! (`CreateThreadpoolWait`, `SetThreadpoolWait`), with their
//! `WaitForThreadpool*Callbacks` and `CloseThreadpool*`. Its I/O objects
//! are `pool_io`'s; a program's own pools, its cleanup groups and callback
//! environments `pools`'.
//!
//! On Windows these run their callbacks on the thread pool's worker
//! threads. OTW gives each its own thread, which runs the callback as its
//! own code (`own_code`, #245): nothing of OTW's is under a callback, so
//! one that waits for a lock another thread holds comes off the CPU like
//! any thread.
//!
//! - A work item is a thread whose start routine is the item's function:
//!   `WORKERCALLBACKFUNC` and `LPTHREAD_START_ROUTINE` are the same type.
//! - Thread-pool work, and a callback submitted on its own, is a thread
//!   (`OTW_ThreadpoolCallback`) per submission, which goes on in the
//!   callback, `(instance, context, work)`, and ends when it returns.
//! - A timer-queue timer, a thread-pool timer and a thread-pool wait are a
//!   thread (`OTW_TimerQueueTimer`) that waits until the timer is due (or
//!   the wait's object is signalled), or for its stop or change event, and
//!   goes on in the callback, which returns into it: a timer-queue timer's
//!   `WAITORTIMERCALLBACK(parameter, TRUE)`, a thread-pool timer's
//!   `(instance, context, timer)`, a thread-pool wait's `(instance,
//!   context, wait, WAIT_OBJECT_0 or WAIT_TIMEOUT)`. One-shot timer-queue
//!   timers (period 0, or `WT_EXECUTEONLYONCE`) are over after their call; a
//!   thread-pool timer or wait waits to be set again. Periodic timers whose
//!   callback outlasts the period dispatch further periods on other threads
//!   up to seven at once; `WT_EXECUTEINTIMERTHREAD` timers share one timer
//!   thread; timers due together fire in reverse creation order (`timers`,
//!   #3039). A thread whose timer or wait is over is kept a while for the
//!   next one (`kept`, #3031). Deleting a timer or timer queue with `NULL`
//!   or an event while a callback runs answers `FALSE` with
//!   `ERROR_IO_PENDING` (`997`) at once and sets the event once the last
//!   callback has returned; with `INVALID_HANDLE_VALUE` the caller waits.
//! - These threads wait on small stacks and are lent one of the size the
//!   program's header asks for while a callback runs (`callback_stacks`,
//!   #2595).
//! - Each thread-pool object has an event that is set while none of its
//!   callbacks is queued or under way: `WaitForThreadpool*Callbacks` waits
//!   for it.
//! - A registered wait (`RegisterWaitForSingleObject`, `waits`) is the
//!   same thread (`OTW_WaitThread`) waiting on its object, with its
//!   timeout, calling `WAITORTIMERCALLBACK(context, timed out)` (#313).
//! - BindIoCompletionCallback (#1246) binds a file, pipe end or socket to
//!   one completion port of the process's, with the callback as the key.
//!   No thread waits on that port: each packet posted to it is taken as it
//!   comes (`ipc::post`) and its callback called on a thread of its own,
//!   as a submitted callback's, with `(status, bytes, OVERLAPPED)`.
//! - A queued APC waits in `apc` for the thread's next alertable wait.
//! - Each call of a thread-pool callback gets an instance of its own
//!   (`PTP_CALLBACK_INSTANCE`, #362): a block OTW allocates, which the
//!   callback hands to `SetEventWhenCallbackReturns`,
//!   `ReleaseSemaphoreWhenCallbackReturns`,
//!   `ReleaseMutexWhenCallbackReturns`,
//!   `LeaveCriticalSectionWhenCallbackReturns`,
//!   `FreeLibraryWhenCallbackReturns`, `CallbackMayRunLong` and
//!   `DisassociateCurrentThreadFromCallback`. What those ask for is done on
//!   the callback's thread once the callback has returned, before its
//!   object counts the callback as done (and so before
//!   `WaitForThreadpool*Callbacks` returns).
//! - Calling `ExitThread` (or `RtlExitUserThread`, `_endthreadex`,
//!   `_endthread`, `FreeLibraryAndExitThread`) in any thread-pool callback
//!   ends the process at once with `0xC000071C` (`STATUS_INVALID_THREAD`,
//!   `leave2655.c`, #2677), whereas `timeSetEvent` (`mmtimer`) ends only
//!   its thread.
//!
//! A 64-bit program's callbacks and their context arguments arrive here
//! whole (this module is reached through `nt`, which has the program's own
//! arguments), and are kept and passed whole.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};

use crate::kernel::pe::ImportName;
use crate::win32::waits::{is_over, BLOCK_SIZE, CALLBACK, COMPLETION, CONTEXT, EXITED, FLAGS, GONE, STOP, THREAD, TIMEOUT};
use crate::win32::{callback_stacks, own_code, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// WT_EXECUTEONLYONCE.
const EXECUTE_ONLY_ONCE: u64 = 8;
/// The thread function of a timer-queue timer, a thread-pool timer and a
/// thread-pool wait.
pub const TIMER_THREAD: &str = "OTW_TimerQueueTimer";
/// The thread function of a registered wait (RegisterWaitForSingleObject,
/// #313).
pub const WAIT_THREAD: &str = "OTW_WaitThread";
/// The thread function of a thread-pool callback submitted
/// (`SubmitThreadpoolWork`, `TrySubmitThreadpoolCallback`).
pub const POOL_CALL: &str = "OTW_ThreadpoolCallback";
/// The size of a callback instance's block (opaque to the program).
const INSTANCE_SIZE: u32 = 16;

/// A timer's block past `waits`' fields: when it is next due (ticks; NEVER:
/// it is over, IDLE: not due), ...
const DUE_AT: u32 = BLOCK_SIZE;
/// ... its period (ms, 0: once), ...
const PERIOD: u32 = BLOCK_SIZE + 8;
/// ... what it is ([`Kind`]), ...
const KIND: u32 = BLOCK_SIZE + 0xC;
/// ... and the handles its thread waits on, pointer-sized and side by
/// side for WaitForMultipleObjects (#309): the stop event, the change
/// event (a registered wait's: its object), and a thread-pool wait's
/// object (0: none set).
const HANDLES: u32 = BLOCK_SIZE + 0x10;
/// A timeSetEvent timer's id (`mmtimer`).
const MM_ID: u32 = BLOCK_SIZE + 0x28;
/// The event of its thread's that a new timer wakes it with (`kept`): the
/// change event, or for a registered wait one it has no use for (0: none).
const WAKE: u32 = BLOCK_SIZE + 0x2C;
const TIMER_BLOCK: u32 = BLOCK_SIZE + 0x30;
const NEVER: u64 = u64::MAX;
const IDLE: u64 = u64::MAX - 1;
/// A timer thread's state (`own_code::Running`) while it is kept.
const KEPT: u64 = u64::MAX;

const INFINITE: u32 = u32::MAX;
const WAIT_TIMEOUT: u32 = 0x102;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_GEN_FAILURE: u32 = 31;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// What a timer thread's block is, and so what its callback is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// CreateTimerQueueTimer: `callback(parameter, TRUE)`; ends after its
    /// one call if one-shot.
    QueueTimer = 0,
    /// CreateThreadpoolTimer: `callback(instance, context, timer)`.
    PoolTimer = 1,
    /// CreateThreadpoolWait: `callback(instance, context, wait, result)`.
    PoolWait = 2,
    /// RegisterWaitForSingleObject: `callback(context, timed out)` each
    /// time the object is signalled or the timeout runs out, until
    /// unregistered (or once, with WT_EXECUTEONLYONCE).
    RegisteredWait = 3,
    /// timeSetEvent (#1884): the one thread of a process's timers, which
    /// calls the one due, `callback(id, 0, user, 0, 0)`, or sets or pulses
    /// its event (`mmtimer`); it is kept.
    MmTimer = 4,
    /// WT_EXECUTEINTIMERTHREAD (#3039): one shared timer thread per process.
    InTimer = 5,
    /// Watcher thread for periodic timers whose primary thread is busy in a callback (#3039).
    OverlapWatcher = 6,
    /// One-shot worker block for an overlapping periodic callback (#3039).
    OverlapCall = 7,
}

impl Kind {
    /// Its thread's function.
    fn entry(self) -> &'static str {
        if self == Kind::RegisteredWait { WAIT_THREAD } else { TIMER_THREAD }
    }
}

fn kind_of(memory: &mut dyn GuestMemory, block: u32) -> Kind {
    match memory.read_u32(block + KIND) {
        Some(1) => Kind::PoolTimer,
        Some(2) => Kind::PoolWait,
        Some(3) => Kind::RegisteredWait,
        Some(4) => Kind::MmTimer,
        Some(5) => Kind::InTimer,
        Some(6) => Kind::OverlapWatcher,
        Some(7) => Kind::OverlapCall,
        _ => Kind::QueueTimer,
    }
}

/// The timer queues of a process, the queue of each timer (0: the
/// default queue), and its thread-pool objects.
#[derive(Debug, Default)]
pub struct Queues {
    queues: HashSet<u32>,
    timers: HashMap<u32, u32>,
    pool: Pool,
    /// The handle a registered or thread-pool wait waits on, by its block:
    /// its value is pinned (`handle_values::pin`) while the wait holds it,
    /// so that a program closing it under the wait leaves it closed, never
    /// another object's (#1480).
    pins: HashMap<u32, u32>,
    /// The completion port BindIoCompletionCallback binds handles to (0:
    /// none made yet), the key of each binding its callback.
    io_port: u32,
    /// CreateThreadpoolIo's objects (`pool_io`, #2705).
    ios: pool_io::Ios,
    /// The program's own pools and its cleanup groups (`pools`, #2834).
    pools: pools::Pools,
    /// The timeSetEvent timers and their one thread (`mmtimer`, #1884).
    mm: mmtimer::Timers,
    /// Timer-queue ordering, WT_EXECUTEINTIMERTHREAD, overlap and deletion (#3039).
    tq: timers::State,
    /// The threads of timers and waits that are over (`kept`, #3031).
    kept: kept::Kept,
    /// The threads currently in a thread-pool callback (`ExitThread` there
    /// ends the process with `STATUS_INVALID_THREAD`, #2677).
    pool_threads: HashSet<u32>,
}

impl Queues {
    /// Thread `id` ended.
    pub(crate) fn thread_ended(&mut self, id: u32) {
        self.kept.ended(id);
        self.tq.ended(id);
        self.pool_threads.remove(&id);
    }

    /// Whether `thread` is running a thread-pool callback (#2677).
    pub(crate) fn in_pool_callback(&self, thread: u32) -> bool {
        self.pool_threads.contains(&thread)
    }
}

pub(super) fn enter_pool_callback(ctx: &ApiContext, thread: u32) {
    ctx.shared.borrow_mut().timer_queues.pool_threads.insert(thread);
}

pub(crate) fn leave_pool_callback(ctx: &ApiContext, thread: u32) {
    ctx.shared.borrow_mut().timer_queues.pool_threads.remove(&thread);
}

/// The program's functions the timers, waits and work not yet closed or
/// done call (a DLL one is in keeps its memory: `unload`).
pub(crate) fn callbacks(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u64> {
    let (blocks, mut found) = {
        let shared = ctx.shared.borrow();
        let queues = &shared.timer_queues;
        let blocks: Vec<u32> = queues.timers.keys().chain(queues.pins.keys()).copied().collect();
        let objects = queues.pool.objects.values().flat_map(|object| [object.callback, object.env.cancel]);
        (
            blocks,
            objects
                .chain(queues.pool.calls.values().map(|call| call.callback))
                .chain(queues.mm.callbacks())
                .chain(queues.tq.in_timer_callbacks())
                .filter(|&at| at != 0)
                .collect::<Vec<u64>>(),
        )
    };
    found.extend(blocks.into_iter().filter_map(|block| memory.read_u64(block + CALLBACK))); // guard: values (OTW's own block, under 4 GiB)
    found
}

/// The wait `block` waits on `value` from now on (0: none): its value is
/// pinned, the one it waited on before let go (#1480).
pub(crate) fn pin_wait(ctx: &ApiContext, block: u32, value: u32) {
    let before = {
        let mut shared = ctx.shared.borrow_mut();
        let pins = &mut shared.timer_queues.pins;
        if value == 0 { pins.remove(&block) } else { pins.insert(block, value) }
    };
    crate::win32::handle_values::pin(ctx, value);
    if let Some(before) = before {
        crate::win32::handle_values::unpin(ctx, before);
    }
}

/// The handle a wait pinned, if it still holds one ([`pin_wait`]).
#[cfg(test)]
pub(crate) fn pinned_by(ctx: &ApiContext, block: u32) -> Option<u32> {
    ctx.shared.borrow().timer_queues.pins.get(&block).copied()
}

/// The thread-pool objects (work, timers, waits) by their address, and
/// the callbacks submitted and not yet returned.
#[derive(Debug, Default)]
struct Pool {
    objects: HashMap<u32, PoolObject>,
    calls: HashMap<u32, Call>,
    next_call: u32,
    /// How many objects were made.
    made: u32,
    /// The instances of the callbacks under way, by their address.
    instances: HashMap<u32, Instance>,
}

/// A callback under way (`PTP_CALLBACK_INSTANCE`, #362): its object and
/// what is to be done once it returns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Instance {
    /// The thread-pool object it was called for (0: none).
    object: u32,
    /// DisassociateCurrentThreadFromCallback: the object no longer waits
    /// for it (counted as done already).
    disassociated: bool,
    /// SetEventWhenCallbackReturns.
    event: u32,
    /// ReleaseSemaphoreWhenCallbackReturns: the semaphore and the count.
    semaphore: (u32, u32),
    /// ReleaseMutexWhenCallbackReturns.
    mutex: u32,
    /// LeaveCriticalSectionWhenCallbackReturns (whole: a 64-bit
    /// program's section may be above 4 GiB).
    section: u64,
    /// FreeLibraryWhenCallbackReturns.
    library: u32,
    /// The callback library, loaded while the callback runs (#2834).
    held: u32,
}

#[derive(Debug)]
struct PoolObject {
    callback: u64,
    context: u64,
    /// Callbacks queued or under way.
    outstanding: u32,
    /// Set while `outstanding` is 0 (manual reset).
    idle: u32,
    /// Closed with callbacks outstanding: forgotten once they are done.
    closed: bool,
    /// Work or an I/O object (its address is OTW's to free), not a timer or
    /// wait block.
    work: bool,
    /// A timer: SetThreadpoolTimer was last given a due time (it stays set
    /// once it has come).
    set: bool,
    /// What its callback environment says (#2834).
    env: Env,
    /// Which of the process's objects it was to be made.
    made: u32,
    /// A wait's: what was said of the callback its object's signal
    /// queued, before its thread got to it (`queued`, #3021).
    queued: queued::Queued,
}

/// A callback submitted, made by a thread of its own.
#[derive(Clone, Copy, Debug)]
struct Call {
    callback: u64,
    args: [u64; 6],
    count: usize,
    /// The work it was submitted for (0: on its own).
    object: u32,
    /// Its thread has gone on in it (a pending one can be cancelled).
    started: bool,
    /// Its instance, once started.
    instance: u32,
    /// Called with its arguments as they are, no instance first (an I/O
    /// completion's callback).
    plain: bool,
    /// Its callback environment, its object's if it has one (#2834).
    env: Env,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateTimerQueue" | "OTW_ApcReturn" => 0,
        "DeleteTimerQueue" | "OTW_TimerQueueTimer" | "OTW_WaitThread" | "OTW_ThreadpoolCallback" | "SubmitThreadpoolWork"
        | "CloseThreadpoolWork" | "CloseThreadpoolTimer" | "CloseThreadpoolWait" | "IsThreadpoolTimerSet"
        | "CallbackMayRunLong" | "DisassociateCurrentThreadFromCallback" => 1,
        "DeleteTimerQueueEx" | "CancelTimerQueueTimer" | "WaitForThreadpoolWorkCallbacks"
        | "WaitForThreadpoolTimerCallbacks" | "WaitForThreadpoolWaitCallbacks" | "SetEventWhenCallbackReturns"
        | "ReleaseMutexWhenCallbackReturns" | "LeaveCriticalSectionWhenCallbackReturns" | "FreeLibraryWhenCallbackReturns" => 2,
        "QueueUserAPC" | "QueueUserWorkItem" | "DeleteTimerQueueTimer" | "CreateThreadpoolWork"
        | "TrySubmitThreadpoolCallback" | "CreateThreadpoolTimer" | "CreateThreadpoolWait" | "SetThreadpoolWait"
        | "ReleaseSemaphoreWhenCallbackReturns" | "BindIoCompletionCallback" => 3,
        "ChangeTimerQueueTimer" | "SetThreadpoolTimer" | "SetThreadpoolTimerEx" | "SetThreadpoolWaitEx" => 4,
        "CreateTimerQueueTimer" => 7,
        _ => return pool_io::arg_count(name).or_else(|| mmtimer::arg_count(name)).or_else(|| pools::arg_count(name)),
    })
}

fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // WINMM's timers (#1884).
    if let Some(outcome) = mmtimer::call(ctx, memory, name, a) {
        return Some(outcome);
    }
    // The I/O objects (#2705).
    if let Some(outcome) = pool_io::call(ctx, memory, name, a) {
        return Some(outcome);
    }
    // The program's own pools and cleanup groups (#2834).
    if let Some(outcome) = pools::call(ctx, memory, name, a) {
        return Some(outcome);
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(0, count))
    };
    match name {
        // (routine, thread, data)
        "QueueUserAPC" => {
            let thread = if p(1) == 0xFFFF_FFFE {
                memory.current_thread()
            } else {
                match crate::win32::sync::thread_of_handle(ctx, p(1)) {
                    Some(_) if crate::win32::sync::thread_handle_ended(ctx, p(1)) => return fail(ERROR_GEN_FAILURE),
                    Some(id) => id,
                    None => return fail(ERROR_INVALID_HANDLE),
                }
            };
            if arg(0) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            ctx.shared.borrow_mut().sync.apcs.queue(thread, arg(0), arg(2));
            // Its alertable wait, if it is in one, ends to make the call.
            crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_APC | u64::from(thread));
            ok(1)
        }
        // (function, context, flags): a thread of its own, the function
        // its start routine and the context its parameter, whole.
        "QueueUserWorkItem" => {
            let start = crate::win32::x64::code(ctx, memory, arg(0));
            let thread = crate::win32::x64::with_whole(ctx, &[0, 0, u64::from(start), arg(1), 0, 0], || win32(ctx, memory, "CreateThread", &[0, 0, start, p(1), 0, 0]));
            if thread == 0 {
                return ok(0);
            }
            if let Some(id) = crate::win32::sync::thread_of_handle(ctx, thread) {
                enter_pool_callback(ctx, id);
            }
            win32(ctx, memory, "CloseHandle", &[thread]);
            ok(1)
        }
        // (handle, function, flags): the handle bound to the pool's port,
        // its function the key ([`io_completion`]). As measured
        // (`bind1246.c`, #1246): flags other than 0 and a NULL handle are
        // ERROR_INVALID_PARAMETER, INVALID_HANDLE_VALUE is
        // ERROR_INVALID_HANDLE, a NULL function binds; the rest is what
        // CreateIoCompletionPort answers for the handle (a handle opened
        // without overlapped I/O, or bound already, by either:
        // ERROR_INVALID_PARAMETER; one that is no file, pipe or socket:
        // ERROR_INVALID_HANDLE). Success leaves the last error alone.
        "BindIoCompletionCallback" => {
            if arg(2) != 0 || p(0) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            ok(u64::from(bind(ctx, memory, p(0), arg(1))))
        }
        "CreateTimerQueue" => {
            let mut shared = ctx.shared.borrow_mut();
            let queue = shared.alloc_handle();
            shared.timer_queues.queues.insert(queue);
            ok(u64::from(queue))
        }
        // (&timer, queue, callback, parameter, due time, period, flags)
        "CreateTimerQueueTimer" => {
            let period = if arg(6) & EXECUTE_ONLY_ONCE != 0 { 0 } else { p(5) };
            match timers::create_queue_timer(ctx, memory, arg(0), p(1), arg(2), arg(3), p(4), period, arg(6)) {
                Ok(()) => ok(1),
                Err(code) => fail(code),
            }
        }
        // (queue, timer, due time, period)
        "ChangeTimerQueueTimer" => match timers::change_queue_timer(ctx, memory, p(1), p(2), p(3)) { // guard: values (OTW's own block, under 4 GiB)
            Ok(()) => ok(1),
            Err(code) => fail(code),
        },
        // (queue, timer, completion event); CancelTimerQueueTimer(queue,
        // timer) does not wait.
        "DeleteTimerQueueTimer" | "CancelTimerQueueTimer" => {
            let completion = if name == "DeleteTimerQueueTimer" { p(2) } else { 0 };
            match timers::delete_queue_timer(ctx, memory, p(1), completion) { // guard: values (OTW's own block, an event)
                Ok(Deleted::OffCpu) => ok(0),
                Ok(Deleted::Done) => ok(1),
                Err(code) => fail(code),
            }
        }
        // (queue, completion event): each of its timers.
        "DeleteTimerQueueEx" | "DeleteTimerQueue" => {
            let completion = if name == "DeleteTimerQueueEx" { p(1) } else { 0 };
            match timers::delete_timer_queue(ctx, memory, p(0), completion) { // guard: values (OTW's own queue, an event)
                Ok(Deleted::OffCpu) => ok(0),
                Ok(Deleted::Done) => ok(1),
                Err(code) => fail(code),
            }
        }
        TIMER_THREAD | WAIT_THREAD => match timer_thread(ctx, memory, p(0)) {
            Ok(code) => ok(u64::from(code)),
            Err(raised) => Some(raised),
        },
        POOL_CALL => ok(u64::from(pool_call(ctx, memory, p(0)))),
        crate::win32::apc::APC_RETURN => {
            crate::win32::apc::apc_return(ctx, memory);
            ok(0)
        }
        // ── The thread pool (#312) ──
        // (callback, context, environment)
        "CreateThreadpoolWork" => {
            if arg(0) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let Some(env) = pools::environment(ctx, memory, arg(2)) else { return fail(ERROR_INVALID_PARAMETER) };
            let Some(work) = ctx.shared.borrow_mut().heap.alloc(16) else {
                return fail(ERROR_NOT_ENOUGH_MEMORY);
            };
            let _ = memory.write_bytes(work, &[0; 16]);
            new_object(ctx, memory, work, arg(0), arg(1), true, env);
            ok(u64::from(work))
        }
        // (work): `callback(instance, context, work)` on a thread of its own.
        "SubmitThreadpoolWork" => {
            let work = p(0);
            if let Some((callback, context)) = object(ctx, work) {
                let object = u64::from(work);
                submit(ctx, memory, callback, &[object, context, object], work); // guard: values (OTW's own block, under 4 GiB)
            }
            ok(0)
        }
        // (callback, context, environment): `callback(instance, context)`.
        "TrySubmitThreadpoolCallback" => {
            if arg(0) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let Some(env) = pools::environment(ctx, memory, arg(2)) else { return fail(ERROR_INVALID_PARAMETER) };
            ok(u64::from(submit_in(ctx, memory, arg(0), &[0, arg(1)], 0, false, env)))
        }
        // (work, cancel pending callbacks)
        "WaitForThreadpoolWorkCallbacks" => {
            if p(1) != 0 {
                cancel_pending(ctx, memory, p(0)); // guard: values (OTW's own block, under 4 GiB)
            }
            wait_idle(ctx, memory, p(0));
            ok(0)
        }
        "CloseThreadpoolWork" => {
            close(ctx, memory, p(0)); // guard: values (OTW's own block, under 4 GiB)
            ok(0)
        }
        // (callback, context, environment): a thread that waits to be set.
        "CreateThreadpoolTimer" | "CreateThreadpoolWait" => {
            if arg(0) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let kind = if name == "CreateThreadpoolTimer" { Kind::PoolTimer } else { Kind::PoolWait };
            let Some(env) = pools::environment(ctx, memory, arg(2)) else { return fail(ERROR_INVALID_PARAMETER) };
            let Some(block) = create_block(ctx, memory, Block::new(kind, arg(0), arg(1), IDLE)) else {
                return fail(ERROR_NOT_ENOUGH_MEMORY);
            };
            new_object(ctx, memory, block, arg(0), arg(1), false, env);
            ok(u64::from(block))
        }
        // (timer, &due time or NULL, period, window length): due at a
        // FILETIME (negative: relative), every `period` ms; NULL: no more
        // callbacks. The window is not used. A callback queued in a pool of
        // the program's is one still to come: it is dropped. Ex: whether
        // one was still to come, by its time or its next period (#2834).
        "SetThreadpoolTimer" | "SetThreadpoolTimerEx" => {
            let timer = p(0);
            if timer == 0 && name == "SetThreadpoolTimerEx" {
                return Some(pools::raise_invalid(ctx, memory, count));
            }
            let mut was_set = false;
            if is_pool(ctx, memory, timer, Kind::PoolTimer) { // guard: values (OTW's own block, under 4 GiB)
                was_set = memory.read_u64(timer + DUE_AT).is_some_and(|due| due < IDLE); // guard: values (OTW's own block)
                was_set |= cancel_calls(ctx, memory, |call| call.object == timer) != 0;
                was_set |= timers::cancel_overlap_pending(ctx, memory, timer); // guard: values (OTW's own block)
                let due_at = due_at(ctx, memory, arg(1));
                set_due(ctx, memory, timer, due_at, p(2)); // guard: values (OTW's own block)
                if let Some(object) = ctx.shared.borrow_mut().timer_queues.pool.objects.get_mut(&timer) {
                    object.set = arg(1) != 0;
                }
                timers::refresh_overlap(ctx, memory);
            }
            ok(if name == "SetThreadpoolTimerEx" { u64::from(was_set) } else { 0 })
        }
        // Set until SetThreadpoolTimer is given NULL, also once its one
        // callback was made (measured, #2834).
        "IsThreadpoolTimerSet" => {
            let set = ctx.shared.borrow().timer_queues.pool.objects.get(&p(0)).is_some_and(|object| object.set);
            ok(u64::from(set))
        }
        // (wait, object or NULL, &timeout or NULL): one callback, when the
        // object is signalled or the time is out; NULL: no wait. A callback
        // queued already stays. Ex (with a reserved argument): whether it
        // was waiting (#2834).
        "SetThreadpoolWait" | "SetThreadpoolWaitEx" => {
            let wait = p(0);
            if name == "SetThreadpoolWaitEx" && arg(3) != 0 {
                return Some(pools::raise_invalid(ctx, memory, count));
            }
            // A handle the pool cannot wait on: the wait is not set, and
            // STATUS_THREADPOOL_HANDLE_EXCEPTION is raised in the caller,
            // as RegisterWaitForSingleObject's (#1382, measured).
            if let Some(status) = (p(1) != 0).then(|| crate::win32::waits::refused(ctx, p(1))).flatten() {
                let callback = memory.read_u64(wait + CALLBACK).unwrap_or(0); // guard: values (OTW's own block, under 4 GiB)
                let raised = crate::win32::waits::HandleException { status, handle: p(1), wait, callback };
                return Some(crate::win32::waits::raise_in_call(ctx, memory, raised, 0, count));
            }
            let mut was_set = false;
            if is_pool(ctx, memory, wait, Kind::PoolWait) { // guard: values (OTW's own block, under 4 GiB)
                // (Signalled, its thread not there yet: the callback is
                // queued and stays, the wait waits no more, #3021.)
                let queued = queued::set(ctx, memory, wait); // guard: values (OTW's own block)
                was_set = handle(memory, wait, 2) != 0 && !queued; // guard: values (OTW's own block)
                let due_at = if p(1) == 0 { IDLE } else { due_at(ctx, memory, arg(2)) };
                set_handle(memory, wait, 2, p(1)); // guard: values (OTW's own block)
                pin_wait(ctx, wait, p(1));
                set_due(ctx, memory, wait, due_at, 0); // guard: values (OTW's own block)
            }
            ok(if name == "SetThreadpoolWaitEx" { u64::from(was_set) } else { 0 })
        }
        // (timer or wait, cancel pending callbacks): one is queued without
        // having started only in a pool of the program's; the one under way
        // is waited for.
        "WaitForThreadpoolTimerCallbacks" | "WaitForThreadpoolWaitCallbacks" => {
            if p(1) != 0 {
                cancel_pending(ctx, memory, p(0)); // guard: values (OTW's own block, under 4 GiB)
                timers::cancel_overlap_pending(ctx, memory, p(0)); // guard: values (OTW's own block, under 4 GiB)
            }
            // (A wait signalled whose thread is not there yet, #3021.)
            queued::wait_for(ctx, memory, p(0), p(1) != 0); // guard: values (OTW's own block, under 4 GiB)
            wait_idle(ctx, memory, p(0));
            ok(0)
        }
        "CloseThreadpoolTimer" | "CloseThreadpoolWait" => {
            let block = p(0);
            if object(ctx, block).is_some() {
                // Its thread stops; a callback under way goes on, one still
                // queued is dropped (#2834).
                crate::win32::waits::unregister(ctx, memory, block, 0); // guard: values (OTW's own block, under 4 GiB)
                cancel_pending(ctx, memory, block); // guard: values (OTW's own block, under 4 GiB)
                close(ctx, memory, block); // guard: values (OTW's own block, under 4 GiB)
            }
            ok(0)
        }
        // ── Callback instances (#362) ──
        // (instance): another thread is there for the pool's other
        // callbacks (each has a thread of its own), so it may.
        "CallbackMayRunLong" => ok(1),
        // (instance): its object no longer waits for this callback.
        "DisassociateCurrentThreadFromCallback" => {
            let (object, group) = {
                let mut shared = ctx.shared.borrow_mut();
                let pool = &mut shared.timer_queues.pool;
                match pool.instances.get_mut(&p(0)) {
                    Some(instance) if !instance.disassociated => {
                        instance.disassociated = true;
                        let object = instance.object;
                        // (A callback of no object: its group's.)
                        let group = pool.calls.values().find(|call| call.instance == p(0) && call.object == 0).map_or(0, |call| call.env.group);
                        (object, group)
                    }
                    _ => (0, 0),
                }
            };
            done(ctx, memory, object);
            pools::signal(ctx, memory, group);
            ok(0)
        }
        // (instance, object[, count]): done once the callback returns.
        "SetEventWhenCallbackReturns"
        | "ReleaseSemaphoreWhenCallbackReturns"
        | "ReleaseMutexWhenCallbackReturns"
        | "LeaveCriticalSectionWhenCallbackReturns"
        | "FreeLibraryWhenCallbackReturns" => {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(instance) = shared.timer_queues.pool.instances.get_mut(&p(0)) {
                match name {
                    "SetEventWhenCallbackReturns" => instance.event = p(1),
                    "ReleaseSemaphoreWhenCallbackReturns" => instance.semaphore = (p(1), p(2)),
                    "ReleaseMutexWhenCallbackReturns" => instance.mutex = p(1),
                    "LeaveCriticalSectionWhenCallbackReturns" => instance.section = arg(1),
                    _ => instance.library = p(1),
                }
            }
            ok(0)
        }
        _ => None,
    }
}

/// `handle` bound to the pool's completion port with `key`; false and the
/// last error where CreateIoCompletionPort refuses it (INVALID_HANDLE_VALUE
/// too, which would make a port of its own). Bound, the last error is as
/// it was.
fn bind(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, key: u64) -> bool {
    if handle == u32::MAX {
        set_error(ctx, ERROR_INVALID_HANDLE);
        return false;
    }
    let before = ctx.shared.borrow().last_error;
    let Some(port) = io_port(ctx, memory) else { return false };
    let args = [u64::from(handle), u64::from(port), key, 0];
    let bound = crate::win32::ipc::call(ctx, memory, "CreateIoCompletionPort", &args)
        .or_else(|| crate::win32::nt::call(ctx, memory, "CreateIoCompletionPort", &args))
        .is_some_and(|outcome| outcome.value != 0);
    if bound {
        set_error(ctx, before);
    }
    bound
}

/// The completion port of BindIoCompletionCallback's handles (and the I/O
/// objects', `pool_io`), made the first time (`None`: it could not be, the
/// last error says why).
fn io_port(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    let port = ctx.shared.borrow().timer_queues.io_port;
    if port != 0 && !crate::win32::sync::was_closed(ctx, port) {
        return Some(port);
    }
    let port = crate::win32::nt::call(ctx, memory, "CreateIoCompletionPort", &[u64::from(u32::MAX), 0, 0, 0])?.value as u32;
    if port == 0 {
        return None;
    }
    ctx.shared.borrow_mut().timer_queues.io_port = port;
    Some(port)
}

/// A packet for `port` (`ipc::post`): if it is BindIoCompletionCallback's,
/// no thread waits on the port for it; it is taken at once and its
/// callback, the key, called on a thread of the pool's own (#1246) with
/// `(dwErrorCode, dwNumberOfBytesTransfered, lpOverlapped)`. As measured
/// (`bind1246.c`), the error is the OVERLAPPED's NTSTATUS as it is:
/// STATUS_END_OF_FILE (0xC0000011) for a read at or past the end,
/// STATUS_FILE_LOCK_CONFLICT for one a lock refuses, STATUS_CANCELLED for
/// a cancelled read, STATUS_PIPE_BROKEN for a pipe's other end or this
/// handle closed under a read; 0 for success. Whether it was this port's.
pub(crate) fn io_completion(ctx: &ApiContext, memory: &mut dyn GuestMemory, port: u32, bytes: u32, key: u64, overlapped: u64) -> bool {
    if port == 0 || ctx.shared.borrow().timer_queues.io_port != port || crate::win32::sync::was_closed(ctx, port) {
        return false;
    }
    // A file's read waiting for its packet gets its status now (#1238).
    let status = crate::win32::kernel32::packet_taken(ctx, memory, overlapped)
        .unwrap_or_else(|| if overlapped == 0 { 0 } else { memory.read_ptr_at(overlapped).unwrap_or(0) });
    // An I/O object's (#2705).
    if pool_io::completed(ctx, memory, key, status as u32, bytes, overlapped) {
        return true;
    }
    // (A NULL function binds, as on Windows, where a completion then
    // calls address 0; here none is made.)
    if key != 0 {
        submit_as(ctx, memory, key, &[status & 0xFFFF_FFFF, u64::from(bytes), overlapped], 0, true);
    }
    true
}

/// Whether `timer` is a timer-queue timer of this process.
#[cfg(test)]
fn is_timer(ctx: &ApiContext, timer: u32) -> bool {
    ctx.shared.borrow().timer_queues.timers.contains_key(&timer)
}

/// Whether `block` is a thread-pool timer or wait (`kind`) of this process.
fn is_pool(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, kind: Kind) -> bool {
    let known = ctx.shared.borrow().timer_queues.pool.objects.get(&block).is_some_and(|object| !object.work);
    known && kind_of(memory, block) == kind
}

/// The handle at `index` of the block's handles.
fn handle(memory: &mut dyn GuestMemory, block: u32, index: u32) -> u32 {
    let size = memory.ptr_size();
    memory.read_ptr(block + HANDLES + index * size).unwrap_or(0) as u32
}

fn set_handle(memory: &mut dyn GuestMemory, block: u32, index: u32, value: u32) {
    let size = memory.ptr_size();
    let _ = memory.write_ptr(block + HANDLES + index * size, u64::from(value));
}

/// A thread-pool wait waits on its object no more (it fired, or the object
/// was refused): the object's value is let go (#1480).
fn clear_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) {
    set_handle(memory, block, 2, 0);
    pin_wait(ctx, block, 0);
}

/// When a FILETIME at `at` comes (NULL: never): negative, in that many
/// 100 ns from now; else at that time since 1601.
/// `at` whole: a 64-bit program's FILETIME may be above 4 GiB (#1963).
fn due_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) -> u64 {
    if at == 0 {
        return IDLE;
    }
    let time = memory.read_u64_at(at).unwrap_or(0) as i64;
    let delay = if time < 0 { time.unsigned_abs() } else { (time as u64).saturating_sub(crate::win32::apc::file_time_now()) };
    ctx.shared.borrow().ticks() + delay.div_ceil(10_000)
}

/// Set the timer's next due time and period; its thread waits for them.
fn set_due(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, due_at: u64, period: u32) {
    // (Closed, and its thread gone on: the change event is another's.)
    if is_over(memory, block) {
        return;
    }
    let _ = memory.write_u64(block + DUE_AT, due_at);
    let _ = memory.write_u32(block + PERIOD, period);
    let change = handle(memory, block, 1);
    win32(ctx, memory, "SetEvent", &[change]);
}

/// What a timer's block is made with.
struct Block {
    kind: Kind,
    callback: u64,
    context: u64,
    /// When it is first due (NEVER, IDLE: see DUE_AT).
    due_at: u64,
    /// A timer's period (ms).
    period: u32,
    /// A registered wait's object, timeout (ms) and WT_* flags.
    object: u32,
    timeout: u32,
    flags: u32,
}

impl Block {
    fn new(kind: Kind, callback: u64, context: u64, due_at: u64) -> Self {
        Self { kind, callback, context, due_at, period: 0, object: 0, timeout: INFINITE, flags: 0 }
    }
}

/// RegisterWaitForSingleObject(&wait, object, callback, context, timeout,
/// flags): the wait's handle (its block), or `None` (#313). Its thread is
/// a built-in entry, as a timer's: it waits in OTW and goes on in the
/// callback as its own code, on any of the three architectures. (It ran
/// x64 or i386 code OTW wrote into the process, which an ARM64 program's
/// thread could not run.)
pub fn register_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, callback: u64, context: u64, timeout: u32, flags: u32) -> Option<u32> {
    let due_at = deadline(ctx, timeout);
    let block = create_block(ctx, memory, Block { object, timeout, flags, ..Block::new(Kind::RegisteredWait, callback, context, due_at) })?;
    // Its object's value stays out of use until the wait ends (#1480).
    pin_wait(ctx, block, object);
    Some(block)
}

/// When a wait of `timeout` ms from now times out (IDLE: never).
fn deadline(ctx: &ApiContext, timeout: u32) -> u64 {
    if timeout == INFINITE { IDLE } else { ctx.shared.borrow().ticks() + u64::from(timeout) }
}

/// A timer's block and its thread: one kept from a timer or wait that is
/// over (#3031), or a new one.
fn create_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, spec: Block) -> Option<u32> {
    create_block_with(ctx, memory, spec, true)
}

/// [`create_block`] on a new thread of its own (for shared helper threads
/// such as `WT_EXECUTEINTIMERTHREAD` and the overlap watcher).
fn create_own_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, spec: Block) -> Option<u32> {
    create_block_with(ctx, memory, spec, false)
}

fn create_block_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, spec: Block, take_kept: bool) -> Option<u32> {
    let Block { kind, callback, context, due_at, period, .. } = spec;
    let entry = ctx.builtin_proc(kind.entry());
    if entry == 0 {
        return None;
    }
    let block = ctx.shared.borrow_mut().heap.alloc(TIMER_BLOCK)?;
    let kept = take_kept.then(|| kept::take(ctx, memory)).flatten();
    let stop = kept.map_or_else(|| win32(ctx, memory, "CreateEventW", &[0, 1, 0, 0]), |thread| thread.stop);
    // A registered wait waits on its object where a timer waits on its
    // change event.
    let wake = match kept {
        Some(thread) => thread.wake,
        None if kind == Kind::RegisteredWait => 0,
        None => win32(ctx, memory, "CreateEventW", &[0, 0, 0, 0]),
    };
    let change = if kind == Kind::RegisteredWait { spec.object } else { wake };
    let size = memory.ptr_size() as usize;
    let mut bytes = vec![0u8; TIMER_BLOCK as usize];
    let mut put = |at: u32, value: u64, width: usize| bytes[at as usize..at as usize + width].copy_from_slice(&value.to_le_bytes()[..width]);
    put(STOP, u64::from(stop), 8);
    put(CALLBACK, callback, 8);
    put(CONTEXT, context, 8);
    put(DUE_AT, due_at, 8);
    put(PERIOD, u64::from(period), 4);
    put(KIND, kind as u64, 4);
    put(TIMEOUT, u64::from(spec.timeout), 4);
    put(FLAGS, u64::from(spec.flags), 4);
    put(HANDLES, u64::from(stop), size);
    put(HANDLES + size as u32, u64::from(change), size);
    put(WAKE, u64::from(wake), 4);
    put(THREAD, u64::from(kept.map_or(0, |thread| thread.handle)), 8);
    memory.write_bytes(block, &bytes)?;
    if let Some(thread) = kept {
        ctx.shared.borrow_mut().waits.insert(block);
        timers::note_seat(ctx, block, stop, false);
        kept::give(ctx, memory, thread, block);
        return Some(block);
    }
    let Some(id) = crate::win32::dll_notices::own_thread(ctx, memory, entry, block, callback_stacks::WAITING_STACK) else {
        ctx.shared.borrow_mut().heap.free(block);
        return None;
    };
    let thread = crate::win32::sync::new_thread_handle(ctx, id);
    let _ = memory.write_u64(block + THREAD, u64::from(thread));
    ctx.shared.borrow_mut().waits.insert(block);
    timers::note_seat(ctx, block, stop, true);
    if std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[thread] {id}: {kind:?} {block:#x} calls {callback:#x}({context:#x}), due at {due_at:#x}, every {period} ms");
    }
    Some(block)
}

enum Deleted {
    Done,
    /// The caller came off the CPU waiting for the timer's thread; the
    /// call is made again.
    OffCpu,
}

/// What a timer's thread does next.
enum Next {
    /// Call the callback; a thread-pool wait's result (WAIT_OBJECT_0 or
    /// WAIT_TIMEOUT).
    Fire(u32),
    /// It is over: the timer is deleted, or a one-shot timer made its call.
    Stop,
    /// The thread came off the CPU waiting; the call is made again.
    OffCpu,
    /// A registered wait's object is no longer one the pool can wait on
    /// (its handle was closed under the wait): the pool raises
    /// STATUS_THREADPOOL_HANDLE_EXCEPTION in its thread, for this reason
    /// (#1382).
    Raise(u32),
}

/// Wait until the timer is due (it then is set for its next period), its
/// object is signalled, or it is stopped; a change (ChangeTimerQueueTimer,
/// SetThreadpoolTimer, SetThreadpoolWait) starts the wait again.
fn next(ctx: &ApiContext, memory: &mut dyn GuestMemory, block_ref: &mut u32) -> Next {
    let mut block = *block_ref;
    let kind = kind_of(memory, block);
    loop {
        let due_at = memory.read_u64(block + DUE_AT).unwrap_or(NEVER);
        if due_at == NEVER {
            return Next::Stop;
        }
        let now = ctx.shared.borrow().ticks();
        let remaining = if due_at == IDLE { INFINITE } else { due_at.saturating_sub(now).min(0xFFFF_FFFE) as u32 };
        let object = if kind == Kind::PoolWait { handle(memory, block, 2) } else { 0 };
        // The stop event first: a stopped timer makes no more calls, even
        // when it is due.
        let count = if object != 0 { 3 } else { 2 };
        let result = win32(ctx, memory, "WaitForMultipleObjects", &[count, block + HANDLES, 0, remaining]);
        // (Not its object after all: no callback of it is queued, #3021.)
        if kind == Kind::PoolWait && result != 2 {
            queued::not_made(ctx, memory, block);
        }
        match result {
            // Its handle closed under the wait: on Windows the wait goes on
            // until its time is out, then the pool raises instead of
            // calling back; with no timeout it never calls (measured,
            // `wait1382.c` `closepend`, `closepend1000`).
            WAIT_TIMEOUT if kind == Kind::RegisteredWait && crate::win32::waits::refused(ctx, handle(memory, block, 1)).is_some() => {
                return Next::Raise(crate::win32::waits::refused(ctx, handle(memory, block, 1)).unwrap_or(0));
            }
            WAIT_TIMEOUT | 1 if kind == Kind::RegisteredWait => {
                // Waited for again once the callback returns (`rearm`),
                // unless only once.
                let once = memory.read_u32(block + FLAGS).unwrap_or(0) & EXECUTE_ONLY_ONCE as u32 != 0;
                let _ = memory.write_u64(block + DUE_AT, if once { NEVER } else { IDLE });
                return Next::Fire(if result == WAIT_TIMEOUT { WAIT_TIMEOUT } else { 0 });
            }
            WAIT_TIMEOUT => {
                if kind == Kind::QueueTimer {
                    block = timers::claim_due_queue_timer(ctx, memory, block);
                    *block_ref = block;
                }
                let due_at = memory.read_u64(block + DUE_AT).unwrap_or(due_at);
                let period = u64::from(memory.read_u32(block + PERIOD).unwrap_or(0));
                let next = if kind == Kind::PoolWait {
                    clear_wait(ctx, memory, block);
                    IDLE
                } else if period == 0 {
                    // A thread-pool timer waits to be set again; shared
                    // helper threads for the next of theirs.
                    if matches!(kind, Kind::PoolTimer | Kind::MmTimer | Kind::InTimer | Kind::OverlapWatcher) { IDLE } else { NEVER }
                } else {
                    // Periods missed are not made up for.
                    let now = ctx.shared.borrow().ticks();
                    let next = due_at + period;
                    if next <= now { now + period } else { next }
                };
                let _ = memory.write_u64(block + DUE_AT, next);
                return Next::Fire(WAIT_TIMEOUT);
            }
            // Changed: wait for the new due time.
            1 => continue,
            // A thread-pool wait's object: one callback, then set again;
            // none if the wait was closed, or waited for dropping it,
            // since the signal (`queued`, #3021).
            2 => {
                if queued::signalled(ctx, memory, block) {
                    return Next::Fire(0);
                }
            }
            0 if ctx.shared.borrow().sync.waits_for_thread(memory.current_thread()) => return Next::OffCpu,
            0 => return Next::Stop,
            // Its object cannot be waited on: the wait is no longer set.
            _ if object != 0 => {
                clear_wait(ctx, memory, block);
                let _ = memory.write_u64(block + DUE_AT, IDLE);
            }
            // A registered wait whose handle was closed (the wait refused
            // it): with a timeout, the pool raises (on Windows when the
            // time is out; here when the wait fails); with none, the wait
            // just never calls again.
            _ if kind == Kind::RegisteredWait && remaining != INFINITE => match crate::win32::waits::refused(ctx, handle(memory, block, 1)) {
                Some(status) => return Next::Raise(status),
                None => return Next::Stop,
            },
            _ => return Next::Stop,
        }
    }
}

/// The timer's thread is done with it: the completion event
/// UnregisterWaitEx handed it is set, and one that waits is let go; a later
/// one is set by the deleting call itself.
fn exited(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) {
    // It waits on its object no more (#1480).
    pin_wait(ctx, block, 0);
    let event = memory.read_u32(block + COMPLETION).unwrap_or(0);
    let _ = memory.write_u32(block + COMPLETION, EXITED);
    if event != 0 && event != EXITED {
        win32(ctx, memory, "SetEvent", &[event]);
    }
    let gone = memory.read_ptr(block + GONE).unwrap_or(0) as u32;
    if gone != 0 {
        win32(ctx, memory, "SetEvent", &[gone]);
    }
}

/// Call `callback(args)` from here (where the runner cannot say where the
/// thread is).
fn call_back(memory: &mut dyn GuestMemory, callback: u64, args: &[u64]) {
    if memory.ptr_size() == 8 {
        let _ = memory.call_guest_at(callback, args);
    } else {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let _ = memory.call_guest(callback as u32, &narrow);
    }
}

/// The arguments of a timer's callback (a thread-pool one's `instance`).
fn callback_args(memory: &mut dyn GuestMemory, block: u32, result: u32, instance: u32) -> Vec<u64> {
    let context = memory.read_u64(block + CONTEXT).unwrap_or(0);
    let object = u64::from(block);
    let instance = u64::from(instance);
    match kind_of(memory, block) {
        Kind::QueueTimer | Kind::InTimer => vec![context, 1],
        Kind::PoolTimer => vec![instance, context, object],
        Kind::PoolWait => vec![instance, context, object, u64::from(result)],
        Kind::RegisteredWait => vec![context, u64::from(result == WAIT_TIMEOUT)],
        Kind::MmTimer => vec![u64::from(memory.read_u32(block + MM_ID).unwrap_or(0)), 0, context, 0, 0],
        Kind::OverlapWatcher => Vec::new(),
        Kind::OverlapCall => {
            let is_pool = memory.read_u32(block + FLAGS).unwrap_or(0) != 0;
            if is_pool {
                let parent = u64::from(memory.read_u32(block + MM_ID).unwrap_or(0));
                vec![instance, context, parent]
            } else {
                vec![context, 1]
            }
        }
    }
}

/// The timer's callback returned: what its instance asked for is done (a
/// thread-pool timer's or wait's), and one less is under way; a registered
/// wait waits again, for its whole timeout.
fn returned(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, instance: u32) {
    let kind = kind_of(memory, block);
    if matches!(kind, Kind::InTimer | Kind::OverlapCall | Kind::QueueTimer | Kind::PoolTimer) {
        let thread = memory.current_thread();
        timers::callback_returned(ctx, memory, block, thread, instance);
        return;
    }
    if kind == Kind::MmTimer {
        mmtimer::returned(ctx, memory);
    }
    if instance <= 1 || end_instance(ctx, memory, instance) {
        done(ctx, memory, block);
    }
    if kind == Kind::RegisteredWait && memory.read_u64(block + DUE_AT) != Some(NEVER) {
        let timeout = memory.read_u32(block + TIMEOUT).unwrap_or(INFINITE);
        let _ = memory.write_u64(block + DUE_AT, deadline(ctx, timeout));
    }
}

/// Whether the running thread ends, with its process or alone
/// (TerminateThread): its call returns, and its runner ends it there. A
/// wait then says at once that its time is out (`sync::ending`), so a
/// thread that goes round for the next timer when none is due after all
/// went round for good, and its process never ended (#2860: Shotcut).
fn ends(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    crate::win32::sync::end_if_ended_by_another(ctx, memory) || memory.stopping()
}

/// `OTW_TimerQueueTimer(block)`, `OTW_WaitThread(block)`: a timer's or a
/// registered wait's thread, at its start and each time its callback
/// returns into it. It goes on in the callback as its own code, returning
/// here, until the timer is deleted or has made its one call; then it is
/// kept for the next timer or wait made (`kept`, #3031), or ends. Err: the
/// exception the pool raises in it (`Next::Raise`).
pub fn timer_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> Result<u32, ApiOutcome> {
    let thread = memory.current_thread();
    // The state kept while the callback runs: `(stop << 32) | block`, and
    // the call's instance (a timer-queue timer's or registered wait's call
    // has none: 1 then); while the thread waits for its next timer, KEPT.
    let (start, mut stop_ev, mut block, state) = match own_code::running(ctx, thread) {
        Some(running) => {
            let stop_ev = (running.state[0] >> 32) as u32;
            let saved = running.state[0] as u32;
            let st = running.state[1];
            let resolved = if st == 0 { timers::resolve_seat(ctx, stop_ev, saved) } else { saved };
            (Some(running.start), stop_ev, resolved, st)
        }
        None => {
            let (stop_ev, resolved) = timers::resolve_initial(ctx, memory, block);
            (own_code::start(memory), stop_ev, resolved, 0)
        }
    };
    let keep = |stop_ev: u32, block: u32, state: u64| {
        if let Some(start) = start {
            let packed = (u64::from(stop_ev) << 32) | u64::from(block);
            own_code::keep(ctx, thread, own_code::Running { start, state: [packed, state] });
        }
    };
    let mut is_kept = state == KEPT;
    if !is_kept {
        // (Back from the callback.)
        if state != 0 {
            leave_pool_callback(ctx, thread);
            returned(ctx, memory, block, state as u32);
        }
        keep(stop_ev, block, 0);
        // It waits on its own small stack: back from the callback on the
        // stack lent for it, it comes here once more for that (#2595).
        let back = u64::from(ctx.builtin_proc(kind_of(memory, block).entry()));
        if start.is_some_and(|start| callback_stacks::leave(ctx, memory, start, back, block)) {
            return Ok(0);
        }
    }
    loop {
        if ends(ctx, memory) {
            return Ok(0);
        }
        if is_kept {
            match kept::wait(ctx, memory) {
                kept::Step::OffCpu => return Ok(0),
                kept::Step::Go(next_stop, next) => {
                    stop_ev = next_stop;
                    block = timers::resolve_seat(ctx, stop_ev, next);
                    is_kept = false;
                    keep(stop_ev, block, 0);
                }
                kept::Step::End => {
                    if let Some(start) = start {
                        own_code::forget(ctx, thread);
                        own_code::finish(memory, start, 0);
                    }
                    return Ok(0);
                }
            }
        }
        let back = u64::from(ctx.builtin_proc(kind_of(memory, block).entry()));
        match next(ctx, memory, &mut block) {
            Next::OffCpu => {
                keep(stop_ev, block, 0);
                return Ok(0);
            }
            Next::Raise(status) => {
                // Nothing of the program's is under the pool's thread:
                // its vectored handlers and unhandled-exception filter see
                // it, and the process ends with the code (measured); a
                // handler that continues it ends the thread.
                timers::clear_seat(ctx, stop_ev);
                exited(ctx, memory, block);
                own_code::forget(ctx, thread);
                let Some(start) = start else { return Ok(0) };
                // (Its handlers are the program's code too, #2595.)
                let start = callback_stacks::lend(ctx, memory, start);
                let raised = crate::win32::waits::HandleException { status, handle: handle(memory, block, 1), wait: block, callback: memory.read_u64(block + CALLBACK).unwrap_or(0) };
                return Err(crate::win32::waits::raise_in_thread(ctx, memory, start, raised));
            }
            Next::Fire(result) => {
                let kind = kind_of(memory, block);
                if kind == Kind::OverlapWatcher {
                    timers::step_overlap(ctx, memory, block);
                    continue;
                }
                if kind == Kind::InTimer {
                    if !timers::take_in_timer(ctx, memory, block) {
                        continue;
                    }
                }
                if kind == Kind::OverlapCall {
                    let Some((parent, is_pool, library)) = timers::begin_overlap_call(ctx, memory, block, thread) else {
                        continue;
                    };
                    let callback = memory.read_u64(block + CALLBACK).unwrap_or(0);
                    let instance = if is_pool { new_instance(ctx, memory, parent, library) } else { 0 };
                    let args = callback_args(memory, block, result, instance);
                    enter_pool_callback(ctx, thread);
                    if let Some(start) = start {
                        keep(stop_ev, block, u64::from(instance.max(1)));
                        if back != 0 && callback_stacks::enter(ctx, memory, start, callback, &args, back) {
                            return Ok(0);
                        }
                        keep(stop_ev, block, 0);
                    }
                    call_back(memory, callback, &args);
                    leave_pool_callback(ctx, thread);
                    if ends(ctx, memory) || crate::win32::sync::leaving(memory) {
                        return Ok(0);
                    }
                    returned(ctx, memory, block, instance);
                    continue;
                }
                // The timeSetEvent timers' thread: the one of them due.
                let mm = kind == Kind::MmTimer;
                if mm && !mmtimer::take_due(ctx, memory, block) {
                    continue;
                }
                let callback = memory.read_u64(block + CALLBACK).unwrap_or(0);
                // A timeSetEvent timer's event, or no function: nothing of
                // the program's runs (#1884).
                if mmtimer::fired_without_call(ctx, memory, block, callback) {
                    continue;
                }
                // In a pool of the program's: one of its workers makes the
                // call when its turn comes (#2834).
                if pools::fired(ctx, memory, block, |memory| callback_args(memory, block, result, 0)) {
                    queued::not_made(ctx, memory, block);
                    continue;
                }
                let library = ctx.shared.borrow().timer_queues.pool.objects.get(&block).map_or(0, |object| object.env.library);
                if !pools::take_library(ctx, library) {
                    queued::not_made(ctx, memory, block);
                    continue;
                }
                if mm {
                    mmtimer::calls(ctx, memory, block);
                }
                // (Counted already by who waited for it, #3021.)
                if !queued::made(ctx, block) {
                    busy(ctx, memory, block);
                }
                timers::primary_enters(ctx, memory, block, thread);
                let pooled = matches!(kind, Kind::PoolTimer | Kind::PoolWait);
                let instance = if pooled { new_instance(ctx, memory, block, library) } else { 0 };
                let args = callback_args(memory, block, result, instance);
                if !mm {
                    enter_pool_callback(ctx, thread);
                }
                if let Some(start) = start {
                    keep(stop_ev, block, u64::from(instance.max(1)));
                    if back != 0 && callback_stacks::enter(ctx, memory, start, callback, &args, back) {
                        return Ok(0);
                    }
                    keep(stop_ev, block, 0);
                }
                call_back(memory, callback, &args);
                leave_pool_callback(ctx, thread);
                if ends(ctx, memory) || crate::win32::sync::leaving(memory) {
                    return Ok(0);
                }
                returned(ctx, memory, block, instance);
            }
            Next::Stop => {
                let mine = kept::of_block(memory, block);
                timers::clear_seat(ctx, mine.stop);
                exited(ctx, memory, block);
                forget_block(ctx, memory, block);
                if start.is_some() && kept::stay(ctx, memory, mine) {
                    is_kept = true;
                    keep(mine.stop, 0, KEPT);
                    continue;
                }
                kept::leaves(ctx, memory, mine);
                if let Some(start) = start {
                    own_code::forget(ctx, thread);
                    own_code::finish(memory, start, 0);
                }
                return Ok(0);
            }
        }
    }
}

// ── Thread-pool objects and callbacks (#312) ──

/// A thread-pool object (work, a timer or a wait), idle.
fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, callback: u64, context: u64, work: bool, env: Env) {
    // (Making one leaves the last error as it was, #2834.)
    let before = ctx.shared.borrow().last_error;
    let idle = win32(ctx, memory, "CreateEventW", &[0, 1, 1, 0]);
    set_error(ctx, before);
    let mut shared = ctx.shared.borrow_mut();
    let pool = &mut shared.timer_queues.pool;
    pool.made += 1;
    let object = PoolObject { callback, context, outstanding: 0, idle, closed: false, work, set: false, env, made: pool.made, queued: Default::default() };
    pool.objects.insert(at, object);
}

/// A thread-pool object's callback and context.
fn object(ctx: &ApiContext, at: u32) -> Option<(u64, u64)> {
    let shared = ctx.shared.borrow();
    let object = shared.timer_queues.pool.objects.get(&at).filter(|object| !object.closed)?;
    Some((object.callback, object.context))
}

/// One more of the object's callbacks queued or under way.
fn busy(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    let idle = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(object) = shared.timer_queues.pool.objects.get_mut(&at) else { return };
        object.outstanding += 1;
        (object.outstanding == 1).then_some(object.idle)
    };
    if let Some(idle) = idle {
        win32(ctx, memory, "ResetEvent", &[idle]);
    }
}

/// One of the object's callbacks returned (or was cancelled).
fn done(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    let (idle, closed, group) = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(object) = shared.timer_queues.pool.objects.get_mut(&at) else { return };
        object.outstanding = object.outstanding.saturating_sub(1);
        if object.outstanding != 0 {
            return;
        }
        (object.idle, object.closed, object.env.group)
    };
    win32(ctx, memory, "SetEvent", &[idle]);
    if closed {
        release(ctx, memory, at);
    }
    pools::signal(ctx, memory, group);
}

/// CloseThreadpool*: forgotten now, or once its callbacks are done.
fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    let is_timer_or_wait = ctx.shared.borrow().timer_queues.pool.objects.get(&at).is_some_and(|o| !o.work);
    if is_timer_or_wait {
        timers::cancel_overlap_pending(ctx, memory, at);
    }
    let now = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(object) = shared.timer_queues.pool.objects.get_mut(&at) else { return };
        object.closed = true;
        object.outstanding == 0
    };
    if now {
        release(ctx, memory, at);
    }
}

fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    let Some(object) = ctx.shared.borrow_mut().timer_queues.pool.objects.remove(&at) else { return };
    win32(ctx, memory, "CloseHandle", &[object.idle]);
    if object.work {
        let mut shared = ctx.shared.borrow_mut();
        shared.timer_queues.ios.forget(at);
        shared.heap.free(at);
    } else {
        forget_block(ctx, memory, at);
    }
    pools::tidy(ctx, memory, object.env.pool);
}

/// WaitForThreadpool*Callbacks: until none of the object's callbacks is
/// queued or under way. (Made again if the caller comes off the CPU.)
fn wait_idle(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    // (As the process ends the pool's threads are gone, and nothing is
    // waited for: `dll_notices`.)
    if crate::win32::dll_notices::shutting_down(ctx).is_some() {
        return;
    }
    let idle = ctx.shared.borrow().timer_queues.pool.objects.get(&at).map(|object| object.idle);
    if let Some(idle) = idle {
        win32(ctx, memory, "WaitForSingleObject", &[idle, INFINITE]);
    }
}

/// The object's callbacks whose threads have not gone on in them yet are
/// not made.
fn cancel_pending(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    cancel_calls(ctx, memory, |call| call.object == at);
}

/// Of the callbacks not yet started, those that are `which` are not made:
/// how many.
fn cancel_calls(ctx: &ApiContext, memory: &mut dyn GuestMemory, which: impl Fn(&Call) -> bool) -> usize {
    let cancelled: Vec<Call> = {
        let mut shared = ctx.shared.borrow_mut();
        let calls = &mut shared.timer_queues.pool.calls;
        let keys: Vec<u32> = calls.iter().filter(|(_, call)| !call.started && which(call)).map(|(&key, _)| key).collect();
        keys.iter().filter_map(|key| calls.remove(key)).collect()
    };
    if !cancelled.is_empty() {
        pools::forget_cancelled(ctx);
    }
    for call in &cancelled {
        call_done(ctx, memory, call);
    }
    cancelled.len()
}

/// The call was made, or will not be: its object has one less.
fn call_done(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &Call) {
    if call.object == 0 {
        pools::signal(ctx, memory, call.env.group);
    } else {
        done(ctx, memory, call.object);
    }
}

/// `function(args)` (at most three, `stdcall` for a 32-bit program) on a
/// thread of its own, as Windows calls a WinRT event's handlers on a
/// thread of its pool (a toast's, #584). False if no thread could be
/// made. The arguments arrive as they are: the function is a plain one (a
/// COM method, whose first is `this`), not a thread-pool callback with an
/// instance in the first (#1520).
pub fn submit_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, function: u64, args: &[u64]) -> bool {
    args.len() <= 3 && submit_as(ctx, memory, function, args, 0, true)
}

/// `callback(args)` on a thread of its own (`OTW_ThreadpoolCallback`),
/// for `object` (0: none). False if no thread could be made.
fn submit(ctx: &ApiContext, memory: &mut dyn GuestMemory, callback: u64, args: &[u64], object: u32) -> bool {
    submit_as(ctx, memory, callback, args, object, false)
}

/// [`submit`]; `plain`: the callback gets `args` as they are, with no
/// instance in the first.
fn submit_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, callback: u64, args: &[u64], object: u32, plain: bool) -> bool {
    let env = ctx.shared.borrow().timer_queues.pool.objects.get(&object).map_or_else(Env::default, |object| object.env);
    submit_in(ctx, memory, callback, args, object, plain, env)
}

/// [`submit_as`] in the environment `env`: by a worker of its pool when it
/// names one (#2834).
fn submit_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, callback: u64, args: &[u64], object: u32, plain: bool, env: Env) -> bool {
    // (Taken, and never made.)
    if env.pool != 0 && pools::is_closed(ctx, env.pool) {
        return true;
    }
    let entry = ctx.builtin_proc(POOL_CALL);
    if env.pool == 0 && entry == 0 {
        return false;
    }
    let (key, call) = {
        let mut shared = ctx.shared.borrow_mut();
        let pool = &mut shared.timer_queues.pool;
        pool.next_call += 1;
        let key = pool.next_call;
        let mut whole = [0; 6];
        whole[..args.len()].copy_from_slice(args);
        let call = Call { callback, args: whole, count: args.len(), object, started: false, instance: 0, plain, env };
        pool.calls.insert(key, call);
        (key, call)
    };
    busy(ctx, memory, object);
    if env.pool != 0 {
        let queued = pools::queue(ctx, memory, env.pool, key, &call);
        if !queued {
            ctx.shared.borrow_mut().timer_queues.pool.calls.remove(&key);
            done(ctx, memory, object);
        }
        return queued;
    }
    let thread = win32(ctx, memory, "CreateThread", &[0, 0, entry, key, 0, 0]);
    if thread == 0 {
        ctx.shared.borrow_mut().timer_queues.pool.calls.remove(&key);
        done(ctx, memory, object);
        return false;
    }
    win32(ctx, memory, "CloseHandle", &[thread]);
    true
}

/// `OTW_ThreadpoolCallback(key)`: the thread of a callback submitted. It
/// goes on in the callback as its own code, which returns here; the thread
/// then ends. A callback cancelled before it started is not made.
pub fn pool_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32) -> u32 {
    let thread = memory.current_thread();
    if let Some(running) = own_code::running(ctx, thread) {
        // Back from the callback.
        leave_pool_callback(ctx, thread);
        call_returned(ctx, memory, running.state[0] as u32);
        own_code::forget(ctx, thread);
        own_code::finish(memory, running.start, 0);
        return 0;
    }
    let Some(call) = begin(ctx, memory, key) else { return 0 };
    let args = &call.args[..call.count];
    let back = u64::from(ctx.builtin_proc(POOL_CALL));
    enter_pool_callback(ctx, thread);
    if let Some(start) = own_code::start(memory) {
        own_code::keep(ctx, thread, own_code::Running { start, state: [u64::from(key), 0] });
        if back != 0 && own_code::enter(memory, start, call.callback, args, back) {
            return 0;
        }
        own_code::forget(ctx, thread);
    }
    call_back(memory, call.callback, args);
    leave_pool_callback(ctx, thread);
    if ends(ctx, memory) || crate::win32::sync::leaving(memory) {
        return 0;
    }
    call_returned(ctx, memory, key);
    0
}

/// The call `key` starts on the running thread: what to call, its instance
/// in place. None: it was cancelled, or its callback library is gone
/// (#2834), and none is made.
fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32) -> Option<Call> {
    let call = {
        let mut shared = ctx.shared.borrow_mut();
        let call = shared.timer_queues.pool.calls.get_mut(&key)?;
        call.started = true;
        *call
    };
    if !pools::take_library(ctx, call.env.library) {
        ctx.shared.borrow_mut().timer_queues.pool.calls.remove(&key);
        call_done(ctx, memory, &call);
        return None;
    }
    // PTP_*_CALLBACK(instance, ...): an instance of its own.
    let instance = if call.plain { 0 } else { new_instance(ctx, memory, call.object, call.env.library) };
    let mut shared = ctx.shared.borrow_mut();
    let call = shared.timer_queues.pool.calls.get_mut(&key)?;
    if !call.plain {
        call.instance = instance;
        call.args[0] = u64::from(instance);
    }
    Some(*call)
}

fn call_returned(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32) {
    let call = ctx.shared.borrow_mut().timer_queues.pool.calls.remove(&key);
    if let Some(call) = call {
        if call.instance == 0 || end_instance(ctx, memory, call.instance) {
            call_done(ctx, memory, &call);
        }
    }
}

/// The instance of a callback about to be called for `object` (0: none),
/// with its callback library (0: none) loaded for it, or 0 if no memory was
/// left for one.
fn new_instance(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, library: u32) -> u32 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(INSTANCE_SIZE) else { return 0 };
    let _ = memory.write_bytes(at, &[0; INSTANCE_SIZE as usize]);
    ctx.shared.borrow_mut().timer_queues.pool.instances.insert(at, Instance { object, held: library, ..Instance::default() });
    at
}

/// The callback of `instance` returned: what it asked for is done, here on
/// its thread (a mutex it owns is released by its owner), the critical
/// section, mutex and semaphore first, the library last (the callback's
/// own code may be in it). Whether its object still counts it as under
/// way (not disassociated).
fn end_instance(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) -> bool {
    let Some(instance) = ctx.shared.borrow_mut().timer_queues.pool.instances.remove(&at) else { return true };
    ctx.shared.borrow_mut().heap.free(at);
    if instance.section != 0 {
        crate::win32::sync::leave_section(ctx, memory, instance.section);
    }
    if instance.mutex != 0 {
        win32(ctx, memory, "ReleaseMutex", &[instance.mutex]);
    }
    if instance.semaphore.0 != 0 {
        win32(ctx, memory, "ReleaseSemaphore", &[instance.semaphore.0, instance.semaphore.1, 0]);
    }
    if instance.event != 0 {
        win32(ctx, memory, "SetEvent", &[instance.event]);
    }
    for library in [instance.library, instance.held].into_iter().filter(|&library| library != 0) {
        win32(ctx, memory, "FreeLibrary", &[library]);
    }
    !instance.disassociated
}

mod kept;
mod mmtimer;
mod pool_io;
mod pools;
mod queued;
mod timers;

pub(crate) use kept::{forget_block, gone_before};
use pools::Env;
pub use pools::POOL_WORKER;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod pools_tests;
#[cfg(test)]
mod io_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod queued_tests;
#[cfg(test)]
mod kept_tests;
#[cfg(test)]
mod timers_tests;
#[cfg(test)]
mod leave_tests;
