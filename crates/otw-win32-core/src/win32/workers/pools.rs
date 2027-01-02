//! A program's own thread pools and its cleanup groups (#2834):
//! CreateThreadpool, CloseThreadpool, SetThreadpoolThreadMaximum and
//! -Minimum, SetThreadpoolStackInformation, QueryThreadpoolStackInformation,
//! CreateThreadpoolCleanupGroup, CloseThreadpoolCleanupGroupMembers and
//! CloseThreadpoolCleanupGroup, and the callback environments that name
//! them, as measured by `scripts/windows-oracle/pool2834.c`.
//!
//! The objects and callbacks are the default pool's (`Pool`); what differs
//! is the thread a callback runs on. The default pool has a thread for each
//! callback. A pool of the program's has workers (`OTW_ThreadpoolWorker`),
//! at most its maximum, that take one queued callback after another:
//!
//! - High priority first, then normal, then low, each in the order they
//!   came. Work submitted several times is in the queue once: it goes to
//!   the end again as each of its callbacks starts.
//! - A maximum of 0 runs nothing until it is raised. A minimum above the
//!   maximum raises it, a maximum below the minimum lowers that. The
//!   minimum's threads are made at once.
//! - A worker with nothing to do ends after 30 seconds, but for the
//!   minimum's.
//! - A timer's or wait's own thread (`timer_thread`) queues the callback
//!   instead of making it; a timer that comes due again while its callback
//!   is still queued adds none.
//! - CloseThreadpool is back at once. Callbacks under way go on, those
//!   queued are dropped, and what is submitted later is accepted and never
//!   called.
//!
//! CloseThreadpoolCleanupGroupMembers closes the group's timers and waits
//! (their queued callbacks dropped), drops the other queued callbacks too if
//! told to, waits for the rest, then calls the environment's cancel callback
//! on the caller's thread for each member the program had not closed itself,
//! in the order they were made, whether told to cancel or not.
//!
//! A callback library (SetThreadpoolCallbackLibrary) is loaded once more
//! while a callback is under way, not before; a callback whose library is
//! gone when its turn comes is not made.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use super::{
    begin, call_back, call_returned, cancel_calls, close, ends, enter_pool_callback, leave_pool_callback, own_code,
    pool_io, set_error, submit_in, win32, Call,
};
use super::{ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY, INFINITE, WAIT_TIMEOUT};
use crate::win32::{modrefs, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// The thread function of a private pool's worker.
pub const POOL_WORKER: &str = "OTW_ThreadpoolWorker";

const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STACK_SIZE_PARAM_IS_A_RESERVATION: u32 = 0x1_0000;
/// How long a worker above the minimum, or a timer's thread kept for the
/// next one (`kept`), waits for something to do before it ends.
pub(super) const IDLE_MS: u32 = 30_000;
/// A worker's state (`own_code::Running`) while it waits for a callback;
/// else the key of the call it is in, or 0.
const WAITING: u64 = u64::MAX;

/// What a callback environment (TP_CALLBACK_ENVIRON) says of an object or a
/// callback. (Its activation context and finalization callback, which only
/// NTDLL's inline functions set, are not used.)
#[derive(Clone, Copy, Debug)]
pub(super) struct Env {
    /// The program's pool (0: the default one).
    pub pool: u32,
    /// The cleanup group (0: none) and its cancel callback for this one.
    pub group: u32,
    pub cancel: u64,
    /// The DLL loaded while a callback is under way (0: none).
    pub library: u32,
    /// TP_CALLBACK_PRIORITY_HIGH (0), NORMAL or LOW.
    pub priority: u32,
}

impl Default for Env {
    fn default() -> Self {
        Self { pool: 0, group: 0, cancel: 0, library: 0, priority: 1 }
    }
}

/// The program's pools and cleanup groups, by address.
#[derive(Debug, Default)]
pub(super) struct Pools {
    pools: HashMap<u32, PrivatePool>,
    workers: HashMap<u32, Worker>,
    last_worker: u32,
    groups: HashMap<u32, Group>,
}

#[derive(Debug, Default)]
struct PrivatePool {
    max: u32,
    min: u32,
    /// SetThreadpoolStackInformation: the reserve and the commit.
    stack: Option<(u64, u64)>,
    /// The keys (`Pool::calls`) of the callbacks to be made, by priority.
    queues: [VecDeque<u32>; 3],
    /// Those of objects already in a queue.
    later: VecDeque<u32>,
    /// Set (manual reset) when there may be something for a worker to do.
    wake: u32,
    closed: bool,
}

#[derive(Clone, Copy, Debug)]
struct Worker {
    pool: u32,
    /// The call it is in (0: none).
    call: u32,
}

#[derive(Debug, Default)]
struct Group {
    /// Set when one of its callbacks is done.
    done: u32,
    /// CloseThreadpoolCleanupGroupMembers under way.
    closing: Option<Closing>,
}

#[derive(Debug, Default)]
struct Closing {
    /// The caller is in the wait for a callback (it may come off the CPU
    /// there, and then makes the call again).
    waiting: bool,
    /// The cancel callbacks left to call, each with its object's context.
    cancels: VecDeque<(u64, u64)>,
}

impl Pools {
    fn workers_of(&self, pool: u32) -> impl Iterator<Item = &Worker> {
        self.workers.values().filter(move |worker| worker.pool == pool)
    }

    /// Each pool's minimum and maximum.
    #[cfg(test)]
    pub(super) fn limits(&self) -> Vec<(u32, u32)> {
        self.pools.values().map(|pool| (pool.min, pool.max)).collect()
    }
}

/// The environment at `at` (0: none given). None: its priority is none
/// (looked at from version 3 on; other versions are taken as they are).
pub(super) fn environment(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) -> Option<Env> {
    if at == 0 {
        return Some(Env::default());
    }
    let size = u64::from(memory.ptr_size());
    let version = memory.read_u32_at(at).unwrap_or(0);
    // Version, pool, cleanup group, cancel callback, race DLL, activation
    // context, finalization callback, flags, priority, size.
    let mut field = |index: u64| memory.read_ptr_at(at + index * size).unwrap_or(0);
    let (pool, group, cancel, library) = (field(1), field(2), field(3), field(4));
    let priority = if version >= 3 { memory.read_u32_at(at + 7 * size + 4).unwrap_or(0) } else { 1 };
    if priority > 2 {
        return None;
    }
    let library = if library == 0 { 0 } else { crate::win32::vmem::images::internal_address(ctx, memory, library) };
    let shared = ctx.shared.borrow();
    let pools = &shared.timer_queues.pools;
    // (One of the program's own addresses is no pool's.)
    let known = |value: u64| u32::try_from(value).unwrap_or(0);
    let pool = Some(known(pool)).filter(|at| pools.pools.contains_key(at)).unwrap_or(0);
    let group = Some(known(group)).filter(|at| pools.groups.contains_key(at)).unwrap_or(0);
    Some(Env { pool, group, cancel, library, priority })
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateThreadpoolCleanupGroup" => 0,
        "CreateThreadpool" | "CloseThreadpool" | "CloseThreadpoolCleanupGroup" | "OTW_ThreadpoolWorker" => 1,
        "SetThreadpoolThreadMaximum" | "SetThreadpoolThreadMinimum" | "SetThreadpoolStackInformation"
        | "QueryThreadpoolStackInformation" => 2,
        "CloseThreadpoolCleanupGroupMembers" => 3,
        _ => return None,
    })
}

/// STATUS_INVALID_PARAMETER raised in the caller of a function of `count`
/// arguments, as the pool answers a NULL object or a reserved argument.
pub(super) fn raise_invalid(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: usize) -> ApiOutcome {
    crate::win32::waits::raise_code_in_call(ctx, memory, STATUS_INVALID_PARAMETER, 0, &[], 0, count)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let at = arg(0) as u32;
    let refused = match name {
        "CreateThreadpoolCleanupGroup" | POOL_WORKER => false,
        // (reserved)
        "CreateThreadpool" => arg(0) != 0,
        _ => arg(0) == 0,
    };
    if refused {
        return Some(raise_invalid(ctx, memory, count));
    }
    let value = match name {
        POOL_WORKER => worker(ctx, memory, at), // guard: values (a worker's number)
        "CreateThreadpool" => create_pool(ctx, memory),
        "CloseThreadpool" => {
            close_pool(ctx, memory, at); // guard: values (OTW's own block, under 4 GiB)
            0
        }
        // (pool, most)
        "SetThreadpoolThreadMaximum" => {
            limit(ctx, memory, at, |pool| { // guard: values (OTW's own block, under 4 GiB)
                pool.max = arg(1) as u32;
                pool.min = pool.min.min(pool.max);
            });
            0
        }
        // (pool, least): FALSE when a thread of them could not be made.
        "SetThreadpoolThreadMinimum" => {
            let made = limit(ctx, memory, at, |pool| { // guard: values (OTW's own block, under 4 GiB)
                pool.min = arg(1) as u32;
                pool.max = pool.max.max(pool.min);
            });
            if !made {
                set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
            }
            u32::from(made)
        }
        // (pool, &{ reserve, commit }): kept as they are given.
        "SetThreadpoolStackInformation" | "QueryThreadpoolStackInformation" => {
            if arg(1) == 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(ApiOutcome::wide(0, count));
            }
            let size = u64::from(memory.ptr_size());
            if name == "SetThreadpoolStackInformation" {
                let sizes = (memory.read_ptr_at(arg(1)).unwrap_or(0), memory.read_ptr_at(arg(1) + size).unwrap_or(0));
                if let Some(pool) = ctx.shared.borrow_mut().timer_queues.pools.pools.get_mut(&at) {
                    pool.stack = Some(sizes);
                }
            } else {
                let (reserve, commit) = {
                    let shared = ctx.shared.borrow();
                    let set = shared.timer_queues.pools.pools.get(&at).and_then(|pool| pool.stack);
                    set.unwrap_or((shared.stack.reserve, shared.stack.commit))
                };
                let _ = memory.write_ptr_at(arg(1), reserve);
                let _ = memory.write_ptr_at(arg(1) + size, commit);
            }
            1
        }
        "CreateThreadpoolCleanupGroup" => create_group(ctx, memory),
        // (group, cancel pending callbacks, cleanup context)
        "CloseThreadpoolCleanupGroupMembers" => {
            close_members(ctx, memory, at, arg(1) as u32 != 0, arg(2)); // guard: values (OTW's own block, under 4 GiB)
            0
        }
        // CloseThreadpoolCleanupGroup. (Its members, if it has any left,
        // go on without it.)
        _ => {
            let group = ctx.shared.borrow_mut().timer_queues.pools.groups.remove(&at);
            if let Some(group) = group {
                win32(ctx, memory, "CloseHandle", &[group.done]);
                ctx.shared.borrow_mut().heap.free(at);
            }
            0
        }
    };
    Some(ApiOutcome::wide(u64::from(value), count))
}

// ── Pools ──

/// A block for a pool or a group, opaque to the program, and its event.
fn new_block(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<(u32, u32)> {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(16) else {
        set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
        return None;
    };
    let _ = memory.write_bytes(at, &[0; 16]);
    let before = ctx.shared.borrow().last_error;
    let event = win32(ctx, memory, "CreateEventW", &[0, 1, 0, 0]);
    set_error(ctx, before);
    Some((at, event))
}

fn create_pool(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let Some((at, wake)) = new_block(ctx, memory) else { return 0 };
    let pool = PrivatePool { max: u32::MAX, wake, ..PrivatePool::default() };
    ctx.shared.borrow_mut().timer_queues.pools.pools.insert(at, pool);
    at
}

/// CloseThreadpool: what is queued is dropped, its workers end.
fn close_pool(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    let wake = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(pool) = shared.timer_queues.pools.pools.get_mut(&at).filter(|pool| !pool.closed) else { return };
        pool.closed = true;
        pool.wake
    };
    cancel_calls(ctx, memory, |call| call.env.pool == at);
    win32(ctx, memory, "SetEvent", &[wake]);
    tidy(ctx, memory, at);
}

/// A closed pool nothing refers to any more is forgotten.
pub(super) fn tidy(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    let wake = {
        let mut shared = ctx.shared.borrow_mut();
        let queues = &mut shared.timer_queues;
        let used = queues.pools.workers_of(at).next().is_some()
            || queues.pool.objects.values().any(|object| object.env.pool == at)
            || queues.pool.calls.values().any(|call| call.env.pool == at);
        match queues.pools.pools.get(&at) {
            Some(pool) if pool.closed && !used => {}
            _ => return,
        }
        queues.pools.pools.remove(&at).map_or(0, |pool| pool.wake)
    };
    win32(ctx, memory, "CloseHandle", &[wake]);
    ctx.shared.borrow_mut().heap.free(at);
}

/// The pool's limits changed: whether it has its minimum of threads.
fn limit(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, change: impl FnOnce(&mut PrivatePool)) -> bool {
    match ctx.shared.borrow_mut().timer_queues.pools.pools.get_mut(&at) {
        Some(pool) => change(pool),
        None => return true,
    }
    // (Workers past the new maximum end as they look for their next call.)
    staff(ctx, memory, at)
}

/// The threads the pool needs now: its minimum, and one for each callback
/// queued that no free worker is there for, up to its maximum. Those free
/// are woken. False when one of the minimum could not be made. The last
/// error is left as it was.
fn staff(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) -> bool {
    let before = ctx.shared.borrow().last_error;
    let staffed = make_threads(ctx, memory, at);
    set_error(ctx, before);
    staffed
}

fn make_threads(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) -> bool {
    loop {
        let (id, reserve) = {
            let mut shared = ctx.shared.borrow_mut();
            let header = shared.stack;
            let pools = &mut shared.timer_queues.pools;
            let count = pools.workers_of(at).count();
            let free = pools.workers_of(at).filter(|worker| worker.call == 0).count();
            let Some(pool) = pools.pools.get(&at).filter(|pool| !pool.closed) else { return true };
            let queued: usize = pool.queues.iter().map(VecDeque::len).sum();
            if count >= pool.min as usize && (count >= pool.max as usize || queued <= free) {
                let wake = pool.wake;
                drop(shared);
                if queued != 0 {
                    win32(ctx, memory, "SetEvent", &[wake]);
                }
                return true;
            }
            let (reserve, commit) = pool.stack.unwrap_or((0, 0));
            pools.last_worker += 1;
            let id = pools.last_worker;
            pools.workers.insert(id, Worker { pool: at, call: 0 });
            (id, header.reserve_for(commit, reserve))
        };
        let entry = ctx.builtin_proc(POOL_WORKER);
        let whole = [0, reserve, u64::from(entry), u64::from(id), u64::from(STACK_SIZE_PARAM_IS_A_RESERVATION), 0];
        let thread = if entry == 0 { 0 } else { crate::win32::x64::with_whole(ctx, &whole, || win32(ctx, memory, "CreateThread", &whole.map(|value| value as u32))) };
        if thread == 0 {
            let mut shared = ctx.shared.borrow_mut();
            let pools = &mut shared.timer_queues.pools;
            pools.workers.remove(&id);
            let count = pools.workers_of(at).count();
            return pools.pools.get(&at).is_none_or(|pool| count >= pool.min as usize);
        }
        win32(ctx, memory, "CloseHandle", &[thread]);
    }
}

/// Whether the pool is one that takes no more callbacks.
pub(super) fn is_closed(ctx: &ApiContext, at: u32) -> bool {
    ctx.shared.borrow().timer_queues.pools.pools.get(&at).is_none_or(|pool| pool.closed)
}

/// The call `key` is to be made by the pool `at`. False: there is no
/// thread for it and none could be made.
pub(super) fn queue(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, key: u32, call: &Call) -> bool {
    {
        let mut shared = ctx.shared.borrow_mut();
        let queues = &mut shared.timer_queues;
        let Some(pool) = queues.pools.pools.get_mut(&at) else { return false };
        let calls = &queues.pool.calls;
        // Work is queued once however often it was submitted; each I/O of
        // an I/O object is a callback of its own.
        let there = call.object != 0
            && !queues.ios.contains(call.object)
            && pool.queues.iter().flatten().any(|other| calls.get(other).is_some_and(|other| other.object == call.object));
        if there { pool.later.push_back(key) } else { pool.queues[call.env.priority as usize].push_back(key) }
    }
    staff(ctx, memory, at);
    let mut shared = ctx.shared.borrow_mut();
    let pools = &mut shared.timer_queues.pools;
    if pools.workers_of(at).next().is_some() || pools.pools.get(&at).is_some_and(|pool| pool.max == 0) {
        return true;
    }
    if let Some(pool) = pools.pools.get_mut(&at) {
        pool.queues.iter_mut().chain([&mut pool.later]).for_each(|queue| queue.retain(|&other| other != key));
    }
    false
}

/// Whether a callback of the object is queued and has not started.
pub(super) fn is_queued(ctx: &ApiContext, object: u32) -> bool {
    ctx.shared.borrow().timer_queues.pool.calls.values().any(|call| call.object == object && !call.started)
}

/// Calls were cancelled: they are in no queue any more.
pub(super) fn forget_cancelled(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    let queues = &mut shared.timer_queues;
    let calls = &queues.pool.calls;
    for pool in queues.pools.pools.values_mut() {
        pool.queues.iter_mut().chain([&mut pool.later]).for_each(|queue| queue.retain(|key| calls.contains_key(key)));
    }
}

/// The timer or wait `block`, of a pool of the program's, fired: its
/// callback `(instance, context, block[, result])` is queued there, unless
/// it is already. False: it is the default pool's, and is to be called.
pub(super) fn fired(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, args: impl FnOnce(&mut dyn GuestMemory) -> Vec<u64>) -> bool {
    let found = ctx.shared.borrow().timer_queues.pool.objects.get(&block).map(|object| (object.callback, object.env, object.closed));
    let Some((callback, env, closed)) = found.filter(|(_, env, _)| env.pool != 0) else { return false };
    if !closed && !is_queued(ctx, block) {
        let args = args(memory);
        submit_in(ctx, memory, callback, &args, block, false, env);
    }
    true
}

// ── Workers ──

/// What a worker does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Make this call.
    Run(u32),
    /// Nothing: wait for this event of the pool's.
    Wait(u32),
    End,
}

/// The next step of a worker that is in no call; `idle`: it has waited
/// [`IDLE_MS`] for nothing.
pub(super) fn step(ctx: &ApiContext, id: u32, idle: bool) -> Step {
    let mut shared = ctx.shared.borrow_mut();
    let queues = &mut shared.timer_queues;
    let Some(at) = queues.pools.workers.get(&id).map(|worker| worker.pool) else { return Step::End };
    let count = queues.pools.workers_of(at).count();
    let Some(pool) = queues.pools.pools.get_mut(&at).filter(|pool| !pool.closed) else { return Step::End };
    if count > pool.max as usize {
        return Step::End;
    }
    let calls = &queues.pool.calls;
    if let Some(key) = pool.queues.iter_mut().find_map(VecDeque::pop_front) {
        // Submitted more than once: at the end of the queue again.
        let object = calls.get(&key).map_or(0, |call| call.object);
        let again = pool.later.iter().position(|other| calls.get(other).is_some_and(|call| call.object == object));
        if let Some(again) = again.and_then(|again| pool.later.remove(again)) {
            let priority = calls.get(&again).map_or(1, |call| call.env.priority);
            pool.queues[priority as usize].push_back(again);
        }
        if let Some(worker) = queues.pools.workers.get_mut(&id) {
            worker.call = key;
        }
        return Step::Run(key);
    }
    if idle && count > pool.min as usize {
        return Step::End;
    }
    Step::Wait(pool.wake)
}

/// The worker is in no call any more.
fn free(ctx: &ApiContext, id: u32) {
    if let Some(worker) = ctx.shared.borrow_mut().timer_queues.pools.workers.get_mut(&id) {
        worker.call = 0;
    }
}

/// `OTW_ThreadpoolWorker(id)`: a worker's thread, at its start and each
/// time a callback returns into it. It goes on in each callback as its own
/// code (`own_code`), as a submitted callback's thread does.
fn worker(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> u32 {
    let thread = memory.current_thread();
    let (start, id, state) = match own_code::running(ctx, thread) {
        Some(running) => (Some(running.start), running.state[0] as u32, running.state[1]),
        None => (own_code::start(memory), id, 0),
    };
    let keep = |state: u64| {
        if let Some(start) = start {
            own_code::keep(ctx, thread, own_code::Running { start, state: [u64::from(id), state] });
        }
    };
    let mut waiting = state == WAITING;
    if !waiting && state != 0 {
        leave_pool_callback(ctx, thread);
        free(ctx, id);
        call_returned(ctx, memory, state as u32);
    }
    let mut idle = false;
    loop {
        // (One of the pool's least number of threads waits again each time
        // its wait is over: for good, in a process that ends, #2860.)
        if ends(ctx, memory) {
            return 0;
        }
        // (Made again out of its wait, it goes on with that first.)
        if !waiting {
            match step(ctx, id, idle) {
                Step::Run(key) => {
                    idle = false;
                    let at = ctx.shared.borrow().timer_queues.pools.workers.get(&id).map_or(0, |worker| worker.pool);
                    // (For work that went to the end of the queue again.)
                    staff(ctx, memory, at);
                    let Some(call) = begin(ctx, memory, key) else {
                        free(ctx, id);
                        continue;
                    };
                    keep(u64::from(key));
                    enter_pool_callback(ctx, thread);
                    let args = &call.args[..call.count];
                    let back = u64::from(ctx.builtin_proc(POOL_WORKER));
                    if start.is_some_and(|start| back != 0 && own_code::enter(memory, start, call.callback, args, back)) {
                        return 0;
                    }
                    call_back(memory, call.callback, args);
                    leave_pool_callback(ctx, thread);
                    if ends(ctx, memory) || crate::win32::sync::leaving(memory) {
                        return 0;
                    }
                    free(ctx, id);
                    call_returned(ctx, memory, key);
                    continue;
                }
                Step::Wait(wake) => {
                    win32(ctx, memory, "ResetEvent", &[wake]);
                }
                Step::End => break,
            }
        }
        let wake = {
            let shared = ctx.shared.borrow();
            let pools = &shared.timer_queues.pools;
            pools.workers.get(&id).and_then(|worker| pools.pools.get(&worker.pool)).map(|pool| pool.wake)
        };
        let Some(wake) = wake else { break };
        waiting = false;
        keep(WAITING);
        let result = win32(ctx, memory, "WaitForSingleObject", &[wake, IDLE_MS]);
        if ctx.shared.borrow().sync.waits_for_thread(thread) {
            return 0;
        }
        keep(0);
        idle = match result {
            0 => false,
            WAIT_TIMEOUT => true,
            _ => break,
        };
    }
    let gone = ctx.shared.borrow_mut().timer_queues.pools.workers.remove(&id);
    if let Some(gone) = gone {
        tidy(ctx, memory, gone.pool);
    }
    if let Some(start) = start {
        own_code::forget(ctx, thread);
        own_code::finish(memory, start, 0);
    }
    0
}

// ── Callback libraries ──

/// `library` is loaded once more for a callback about to be made (0: none
/// to be). False: it is gone.
pub(super) fn take_library(ctx: &ApiContext, library: u32) -> bool {
    if library == 0 {
        return true;
    }
    if !crate::win32::unload::is_module(ctx, library) {
        return false;
    }
    modrefs::add(ctx, library);
    true
}

// ── Cleanup groups ──

fn create_group(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let Some((at, done)) = new_block(ctx, memory) else { return 0 };
    ctx.shared.borrow_mut().timer_queues.pools.groups.insert(at, Group { done, closing: None });
    at
}

/// A callback of one of the group's members is done.
pub(super) fn signal(ctx: &ApiContext, memory: &mut dyn GuestMemory, group: u32) {
    let done = ctx.shared.borrow().timer_queues.pools.groups.get(&group).map(|group| group.done);
    if let Some(done) = done {
        win32(ctx, memory, "SetEvent", &[done]);
    }
}

/// Whether a callback of the group's is still to be waited for.
fn is_busy(ctx: &ApiContext, group: u32) -> bool {
    let shared = ctx.shared.borrow();
    let pool = &shared.timer_queues.pool;
    let let_go = |call: &Call| pool.instances.get(&call.instance).is_some_and(|instance| instance.disassociated);
    pool.objects.values().any(|object| object.env.group == group && object.outstanding != 0)
        || pool.calls.values().any(|call| call.object == 0 && call.env.group == group && !let_go(call))
}

/// The group's members closed, and what their environments want called once
/// their callbacks are done.
fn begin_closing(ctx: &ApiContext, memory: &mut dyn GuestMemory, group: u32, cancel: bool) -> VecDeque<(u64, u64)> {
    let mut members: Vec<(u32, u32, bool, bool, u64, u64)> = {
        let shared = ctx.shared.borrow();
        let objects = shared.timer_queues.pool.objects.iter().filter(|(_, object)| object.env.group == group);
        objects.map(|(&at, object)| (object.made, at, object.work, object.closed, object.env.cancel, object.context)).collect()
    };
    members.sort_unstable();
    if cancel {
        cancel_calls(ctx, memory, |call| call.env.group == group);
    }
    let mut cancels = VecDeque::new();
    for (_, at, work, closed, callback, context) in members {
        if closed {
            continue;
        }
        if cancel {
            pool_io::take_back(ctx, memory, at, true);
        }
        if !work {
            crate::win32::waits::unregister(ctx, memory, at, 0);
            cancel_calls(ctx, memory, |call| call.object == at);
        }
        close(ctx, memory, at);
        if callback != 0 {
            cancels.push_back((callback, context));
        }
    }
    cancels
}

/// CloseThreadpoolCleanupGroupMembers. (Made again each time the caller
/// comes off the CPU waiting for a callback: `Closing` is how far it got.)
fn close_members(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, cancel: bool, cleanup: u64) {
    fn with<R>(ctx: &ApiContext, at: u32, change: impl FnOnce(&mut Group) -> R) -> Option<R> {
        ctx.shared.borrow_mut().timer_queues.pools.groups.get_mut(&at).map(change)
    }
    let Some(started) = with(ctx, at, |group| group.closing.is_some()) else { return };
    if !started {
        let cancels = begin_closing(ctx, memory, at, cancel);
        with(ctx, at, |group| group.closing = Some(Closing { waiting: false, cancels }));
    }
    // (As the process ends nothing is waited for: `wait_idle`.)
    while crate::win32::dll_notices::shutting_down(ctx).is_none() {
        let Some((done, waiting)) = with(ctx, at, |group| (group.done, group.closing.as_ref().is_some_and(|closing| closing.waiting))) else { return };
        if !waiting {
            if !is_busy(ctx, at) {
                break;
            }
            win32(ctx, memory, "ResetEvent", &[done]);
        }
        let set = |waiting| with(ctx, at, |group| group.closing.as_mut().map(|closing| closing.waiting = waiting));
        set(true);
        let result = win32(ctx, memory, "WaitForSingleObject", &[done, INFINITE]);
        if ctx.shared.borrow().sync.waits_for_thread(memory.current_thread()) {
            return;
        }
        set(false);
        if result != 0 {
            break;
        }
    }
    while let Some((callback, context)) = with(ctx, at, |group| group.closing.as_mut().and_then(|closing| closing.cancels.pop_front())).flatten() {
        call_back(memory, callback, &[context, cleanup]);
    }
    with(ctx, at, |group| group.closing = None);
}
