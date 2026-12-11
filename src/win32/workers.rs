//! Work a program hands to other threads, and calls it queues to its own
//! (#309): `QueueUserWorkItem`, the timer queues (`CreateTimerQueue`,
//! `CreateTimerQueueTimer`, `ChangeTimerQueueTimer`,
//! `DeleteTimerQueueTimer`, `DeleteTimerQueueEx`, ...) and `QueueUserAPC`.
//!
//! On Windows the first two run their callbacks on the thread pool's
//! worker threads. OTW gives each its own thread, which runs the callback
//! as its own code (`own_code`, #245): nothing of OTW's is under a
//! callback, so one that waits for a lock another thread holds comes off
//! the CPU like any thread.
//!
//! - A work item is a thread whose start routine is the item's function:
//!   `WORKERCALLBACKFUNC` and `LPTHREAD_START_ROUTINE` are the same type.
//! - A timer-queue timer is a thread (`OTW_TimerQueueTimer`) that waits
//!   until the timer is due, or for its stop or change event, and goes on in
//!   the callback, `WAITORTIMERCALLBACK(parameter, TRUE)`, which returns into
//!   it; one-shot timers (period 0, or `WT_EXECUTEONLYONCE`) end the thread
//!   after their call. Its block has `waits`' layout, so that deleting a
//!   timer is `UnregisterWaitEx` (`waits::unregister`): with
//!   `INVALID_HANDLE_VALUE` the caller waits for a callback under way, with
//!   an event the thread sets it on its way out.
//! - A queued APC waits in `apc` for the thread's next alertable wait.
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
use crate::win32::waits::{BLOCK_SIZE, CALLBACK, COMPLETION, CONTEXT, EXITED, OBJECT, STOP, THREAD};
use crate::win32::{own_code, ApiContext, ApiOutcome, GuestMemory};

/// WT_EXECUTEONLYONCE.
const EXECUTE_ONLY_ONCE: u64 = 8;
/// The thread function of a timer-queue timer.
pub const TIMER_THREAD: &str = "OTW_TimerQueueTimer";

/// A timer's block past `waits`' fields: when it is next due (ticks; NEVER
/// once a one-shot timer has made its call), ...
const DUE_AT: u32 = BLOCK_SIZE;
/// ... its period (ms, 0: once), ...
const PERIOD: u32 = BLOCK_SIZE + 8;
/// ... and, in a 32-bit process, the stop and change events side by side
/// as its 4-byte HANDLEs (a 64-bit process's 8-byte ones are STOP and
/// OBJECT), for WaitForMultipleObjects.
const HANDLES32: u32 = BLOCK_SIZE + 0x10;
const TIMER_BLOCK: u32 = BLOCK_SIZE + 0x18;
const NEVER: u64 = u64::MAX;

const WAIT_TIMEOUT: u32 = 0x102;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_GEN_FAILURE: u32 = 31;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// The timer queues of a process and the queue of each timer (0: the
/// default queue).
#[derive(Debug, Default)]
pub struct Queues {
    queues: HashSet<u32>,
    timers: HashMap<u32, u32>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateTimerQueue" => 0,
        "DeleteTimerQueue" | "OTW_TimerQueueTimer" => 1,
        "DeleteTimerQueueEx" | "CancelTimerQueueTimer" => 2,
        "QueueUserAPC" | "QueueUserWorkItem" | "DeleteTimerQueueTimer" => 3,
        "ChangeTimerQueueTimer" => 4,
        "CreateTimerQueueTimer" => 7,
        _ => return None,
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
            let thread = crate::win32::x64::with_whole(ctx, &[arg(1)], || win32(ctx, memory, "CreateThread", &[0, 0, start, p(1), 0, 0]));
            if thread == 0 {
                return ok(0);
            }
            win32(ctx, memory, "CloseHandle", &[thread]);
            ok(1)
        }
        "CreateTimerQueue" => {
            let mut shared = ctx.shared.borrow_mut();
            let queue = shared.alloc_handle();
            shared.timer_queues.queues.insert(queue);
            ok(u64::from(queue))
        }
        // (&timer, queue, callback, parameter, due time, period, flags)
        "CreateTimerQueueTimer" => {
            if p(0) == 0 || arg(2) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            if p(1) != 0 && !ctx.shared.borrow().timer_queues.queues.contains(&p(1)) {
                return fail(ERROR_INVALID_HANDLE);
            }
            let period = if arg(6) & EXECUTE_ONLY_ONCE != 0 { 0 } else { p(5) };
            let Some(timer) = create_timer(ctx, memory, arg(2), arg(3), p(4), period) else {
                return fail(ERROR_NOT_ENOUGH_MEMORY);
            };
            ctx.shared.borrow_mut().timer_queues.timers.insert(timer, p(1));
            let _ = memory.write_ptr(p(0), u64::from(timer));
            ok(1)
        }
        // (queue, timer, due time, period)
        "ChangeTimerQueueTimer" => {
            let timer = p(1);
            if !ctx.shared.borrow().waits.contains(&timer) || !is_timer(ctx, timer) {
                return fail(ERROR_INVALID_PARAMETER);
            }
            // A one-shot timer that made its call is not set again.
            if memory.read_u64(timer + DUE_AT) != Some(NEVER) {
                let now = ctx.shared.borrow().ticks();
                let _ = memory.write_u64(timer + DUE_AT, now + u64::from(p(2)));
                let _ = memory.write_u32(timer + PERIOD, p(3));
                let change = memory.read_u64(timer + OBJECT).unwrap_or(0) as u32;
                win32(ctx, memory, "SetEvent", &[change]);
            }
            ok(1)
        }
        // (queue, timer, completion event); CancelTimerQueueTimer(queue,
        // timer) does not wait.
        "DeleteTimerQueueTimer" | "CancelTimerQueueTimer" => {
            let timer = p(1);
            if !is_timer(ctx, timer) {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let completion = if name == "DeleteTimerQueueTimer" { p(2) } else { 0 };
            match delete_timer(ctx, memory, timer, completion) {
                Deleted::OffCpu => ok(0),
                Deleted::Done => ok(1),
            }
        }
        // (queue, completion event): each of its timers.
        "DeleteTimerQueueEx" | "DeleteTimerQueue" => {
            let queue = p(0);
            if !ctx.shared.borrow().timer_queues.queues.contains(&queue) {
                return fail(ERROR_INVALID_HANDLE);
            }
            let completion = if name == "DeleteTimerQueueEx" { p(1) } else { 0 };
            // An event is set once every callback under way has returned:
            // waited for here, as INVALID_HANDLE_VALUE is.
            let each = if completion == 0 { 0 } else { u32::MAX };
            let timers: Vec<u32> = {
                let shared = ctx.shared.borrow();
                let mut timers: Vec<u32> = shared.timer_queues.timers.iter().filter(|&(_, &q)| q == queue).map(|(&t, _)| t).collect();
                timers.sort_unstable();
                timers
            };
            for timer in timers {
                if let Deleted::OffCpu = delete_timer(ctx, memory, timer, each) {
                    return ok(0);
                }
            }
            ctx.shared.borrow_mut().timer_queues.queues.remove(&queue);
            if completion != 0 && completion != u32::MAX {
                win32(ctx, memory, "SetEvent", &[completion]);
            }
            ok(1)
        }
        TIMER_THREAD => ok(u64::from(timer_thread(ctx, memory, p(0)))),
        _ => None,
    }
}

/// Whether `timer` is a timer-queue timer of this process.
fn is_timer(ctx: &ApiContext, timer: u32) -> bool {
    ctx.shared.borrow().timer_queues.timers.contains_key(&timer)
}

/// A timer's block and thread: due in `due` ms, then every `period` ms.
fn create_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, callback: u64, parameter: u64, due: u32, period: u32) -> Option<u32> {
    let entry = ctx.builtin_proc(TIMER_THREAD);
    if entry == 0 {
        return None;
    }
    let block = ctx.shared.borrow_mut().heap.alloc(TIMER_BLOCK)?;
    let stop = win32(ctx, memory, "CreateEventW", &[0, 1, 0, 0]);
    let change = win32(ctx, memory, "CreateEventW", &[0, 0, 0, 0]);
    let now = ctx.shared.borrow().ticks();
    let mut bytes = vec![0u8; TIMER_BLOCK as usize];
    let mut put = |at: u32, value: u64| bytes[at as usize..at as usize + 8].copy_from_slice(&value.to_le_bytes());
    put(STOP, u64::from(stop));
    put(OBJECT, u64::from(change));
    put(CALLBACK, callback);
    put(CONTEXT, parameter);
    put(DUE_AT, now + u64::from(due));
    put(PERIOD, u64::from(period));
    put(HANDLES32, u64::from(stop) | u64::from(change) << 32);
    memory.write_bytes(block, &bytes)?;
    let Some(id) = memory.create_thread(entry, block, 0x1_0000) else {
        ctx.shared.borrow_mut().heap.free(block);
        return None;
    };
    let thread = crate::win32::sync::new_thread_handle(ctx, id);
    let _ = memory.write_u64(block + THREAD, u64::from(thread));
    ctx.shared.borrow_mut().waits.insert(block);
    if std::env::var_os("OTW_TRACE_THREADS").is_some() {
        eprintln!("[thread] {id}: timer {block:#x} calls {callback:#x}({parameter:#x}) in {due} ms, every {period} ms");
    }
    Some(block)
}

enum Deleted {
    Done,
    /// The caller came off the CPU waiting for the timer's thread; the
    /// call is made again.
    OffCpu,
}

/// Stop a timer (`waits::unregister`, with its completion semantics) and,
/// once its thread is stopped (or not waited for), forget it.
fn delete_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, timer: u32, completion: u32) -> Deleted {
    crate::win32::waits::unregister(ctx, memory, timer, completion);
    if ctx.shared.borrow().waits_stopping.contains(&timer) {
        return Deleted::OffCpu;
    }
    ctx.shared.borrow_mut().timer_queues.timers.remove(&timer);
    Deleted::Done
}

/// What a timer's thread does next.
enum Next {
    /// Call the callback.
    Fire,
    /// End: the timer is deleted, or a one-shot timer made its call.
    Stop,
    /// The thread came off the CPU waiting; the call is made again.
    OffCpu,
}

/// Wait until the timer is due (it then is set for its next period) or
/// stopped; a change (ChangeTimerQueueTimer) starts the wait again.
fn next(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> Next {
    loop {
        let due_at = memory.read_u64(block + DUE_AT).unwrap_or(NEVER);
        if due_at == NEVER {
            return Next::Stop;
        }
        let now = ctx.shared.borrow().ticks();
        let remaining = due_at.saturating_sub(now).min(0xFFFF_FFFE) as u32;
        // The stop event first: a stopped timer makes no more calls, even
        // when it is due.
        let handles = if memory.ptr_size() == 8 { block + STOP } else { block + HANDLES32 };
        let result = win32(ctx, memory, "WaitForMultipleObjects", &[2, handles, 0, remaining]);
        match result {
            WAIT_TIMEOUT => {
                let period = u64::from(memory.read_u32(block + PERIOD).unwrap_or(0));
                let next = if period == 0 {
                    NEVER
                } else {
                    // Periods missed are not made up for.
                    let now = ctx.shared.borrow().ticks();
                    let next = due_at + period;
                    if next <= now { now + period } else { next }
                };
                let _ = memory.write_u64(block + DUE_AT, next);
                return Next::Fire;
            }
            // Changed: wait for the new due time.
            1 => continue,
            0 if ctx.shared.borrow().sync.waits_for_thread(memory.current_thread()) => return Next::OffCpu,
            _ => return Next::Stop,
        }
    }
}

/// The timer's thread on its way out: the completion event UnregisterWaitEx
/// handed it is set; a later one is set by the deleting call itself.
fn exited(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) {
    let event = memory.read_u32(block + COMPLETION).unwrap_or(0);
    let _ = memory.write_u32(block + COMPLETION, EXITED);
    if event != 0 && event != EXITED {
        win32(ctx, memory, "SetEvent", &[event]);
    }
}

/// Call the timer's callback from here (where the runner cannot say where
/// the thread is): `(parameter, TRUE)`.
fn call_back(memory: &mut dyn GuestMemory, callback: u64, parameter: u64) {
    if memory.ptr_size() == 8 {
        let _ = memory.call_guest_at(callback, &[parameter, 1]);
    } else {
        let _ = memory.call_guest(callback as u32, &[parameter as u32, 1]);
    }
}

/// `OTW_TimerQueueTimer(block)`: a timer's thread, at its start and each
/// time its callback returns into it. It goes on in the callback as its own
/// code, returning here, until the timer is deleted or has made its one
/// call; then it ends.
pub fn timer_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> u32 {
    let thread = memory.current_thread();
    let (start, block) = match own_code::running(ctx, thread) {
        Some(running) => (Some(running.start), running.state[0] as u32),
        None => (own_code::start(memory), block),
    };
    if let Some(start) = start {
        own_code::keep(ctx, thread, own_code::Running { start, state: [u64::from(block), 0] });
    }
    let back = u64::from(ctx.builtin_proc(TIMER_THREAD));
    loop {
        match next(ctx, memory, block) {
            Next::OffCpu => return 0,
            Next::Fire => {
                let callback = memory.read_u64(block + CALLBACK).unwrap_or(0);
                let parameter = memory.read_u64(block + CONTEXT).unwrap_or(0);
                if let Some(start) = start {
                    if back != 0 && own_code::enter(memory, start, callback, &[parameter, 1], back) {
                        return 0;
                    }
                }
                call_back(memory, callback, parameter);
            }
            Next::Stop => {
                exited(ctx, memory, block);
                if let Some(start) = start {
                    own_code::forget(ctx, thread);
                    own_code::finish(memory, start, 0);
                }
                return 0;
            }
        }
    }
}

#[cfg(test)]
mod tests;
