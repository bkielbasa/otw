//! Timer-queue and thread-pool timer scheduling, overlap and deletion (#3039),
//! as measured by `scripts/windows-oracle/timer3031.c` (run 52718177526):
//!
//! - Periodic timers (`CreateTimerQueueTimer` without `WT_EXECUTEINTIMERTHREAD`
//!   and default-pool `SetThreadpoolTimer`) whose callback outlasts the period
//!   dispatch subsequent periods on other worker threads while earlier
//!   callbacks still run, up to [`MAX_CONCURRENT`] (7) at once.
//! - `WT_EXECUTEINTIMERTHREAD` (`0x20`) runs all such timers' callbacks one
//!   after another on one dedicated timer thread of the process's.
//! - Timers due together call back in the reverse of the order they were made
//!   (`(due_at, Reverse(seq))`).
//! - `DeleteTimerQueueTimer` and `DeleteTimerQueueEx` / `DeleteTimerQueue`
//!   with `NULL` or an event answer `FALSE` (`0`) with `ERROR_IO_PENDING`
//!   (`997`) at once when a callback is under way (including from inside the
//!   callback), setting the event only once the last callback has returned;
//!   with `INVALID_HANDLE_VALUE` they wait for callbacks on other threads and
//!   answer `TRUE` (`1`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use super::{
    busy, create_block, create_own_block, done, forget_block, handle, is_over, kind_of, set_due,
    set_error, set_handle, win32, Block, Deleted, Kind, CALLBACK, CONTEXT, DUE_AT, ERROR_INVALID_HANDLE,
    ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY, FLAGS, IDLE, INFINITE, MM_ID, NEVER, PERIOD,
    STOP, THREAD, WAKE,
};
use crate::win32::{sync, ApiContext, GuestMemory, GuestMemoryAt};

/// `WT_EXECUTEINTIMERTHREAD`.
pub(super) const EXECUTE_IN_TIMER_THREAD: u64 = 0x20;
/// `ERROR_IO_PENDING`: a timer or queue deleted while a callback runs.
pub(super) const ERROR_IO_PENDING: u32 = 997;
/// Most callbacks of one periodic timer under way at once (`timer3031.c`
/// `late`: five to seven for timer-queue timers, seven for thread-pool timers).
const MAX_CONCURRENT: usize = 7;

#[derive(Clone, Copy, Debug)]
struct Meta {
    queue: u32,
    seq: u64,
    in_timer: bool,
}

#[derive(Clone, Copy, Debug)]
struct InTimerEntry {
    callback: u64,
    parameter: u64,
    period: u32,
    due_at: u64,
    seq: u64,
    fired: bool,
}

#[derive(Debug, Default)]
struct InTimer {
    set: HashMap<u32, InTimerEntry>,
    block: u32,
    thread: u32,
    calling: Option<u32>,
}

impl InTimer {
    fn due(&self) -> u64 {
        self.set.values().filter(|e| !e.fired).map(|e| e.due_at).min().unwrap_or(IDLE)
    }

    fn take_due(&mut self, now: u64) -> Option<(u32, InTimerEntry)> {
        let id = self
            .set
            .iter()
            .filter(|(_, e)| !e.fired && e.due_at <= now)
            .min_by_key(|(_, e)| (e.due_at, Reverse(e.seq)))
            .map(|(&id, _)| id)?;
        let entry = *self.set.get(&id)?;
        if let Some(kept) = self.set.get_mut(&id) {
            if entry.period == 0 {
                kept.fired = true;
            } else {
                let next = entry.due_at + u64::from(entry.period);
                kept.due_at = if next <= now { now + u64::from(entry.period) } else { next };
            }
        }
        Some((id, entry))
    }

    fn idle_thread(&self) -> Option<u32> {
        (self.block != 0 && self.calling.is_none() && self.set.values().all(|e| e.fired))
            .then_some(self.thread)
    }
}

/// Overlap state for one periodic `QueueTimer` or default-pool `PoolTimer`.
#[derive(Debug, Default)]
struct Watched {
    is_pool: bool,
    primary_busy: bool,
    /// Callbacks currently executing (`primary_busy` plus started `OverlapCall`s).
    active: usize,
    /// `OverlapCall` blocks created by the watcher that have not started yet.
    pending: Vec<u32>,
}

#[derive(Debug, Default)]
struct Overlap {
    watched: HashMap<u32, Watched>,
    block: u32,
    thread: u32,
}

impl Overlap {
    fn idle_thread(&self) -> Option<u32> {
        let any_busy = self.watched.values().any(|w| w.primary_busy || w.active != 0 || !w.pending.is_empty());
        (self.block != 0 && !any_busy).then_some(self.thread)
    }
}

/// Tracking for a timer-queue timer that has callbacks in flight or a
/// caller waiting in `DeleteTimerQueueTimer(..., INVALID_HANDLE_VALUE)`.
#[derive(Debug, Default)]
struct Running {
    queue: u32,
    in_timer_block: bool,
    deleted: bool,
    threads: Vec<u32>,
    completion: Option<u32>,
    wait_event: u32,
    waiters: HashSet<u32>,
    closing_queue: Option<u32>,
}

/// Tracking for a timer queue deleted while callbacks of its timers run.
#[derive(Debug, Default)]
struct ClosingQueue {
    timers: Vec<u32>,
    remaining_timers: usize,
    completion: Option<u32>,
    wait_event: u32,
    waiters: HashSet<u32>,
}

#[derive(Debug, Default)]
pub(super) struct State {
    next_seq: u64,
    meta: HashMap<u32, Meta>,
    /// Worker thread's `stop` event -> the `QueueTimer` block it currently owns.
    seat_block: HashMap<u32, u32>,
    /// Newly spawned thread's entry `param` -> its `stop` event.
    spawned_stop: HashMap<u32, u32>,
    running: HashMap<u32, Running>,
    closing_queues: HashMap<u32, ClosingQueue>,
    ended_threads: HashSet<u32>,
    in_timer: InTimer,
    overlap: Overlap,
}

impl State {
    fn bump_seq(&mut self) -> u64 {
        self.next_seq += 1;
        self.next_seq
    }

    pub(super) fn ended(&mut self, id: u32) {
        self.ended_threads.insert(id);
        if self.in_timer.thread == id {
            self.in_timer.thread = 0;
            self.in_timer.block = 0;
            self.in_timer.calling = None;
        }
        if self.overlap.thread == id {
            self.overlap.thread = 0;
            self.overlap.block = 0;
        }
    }

    pub(super) fn in_timer_callbacks(&self) -> impl Iterator<Item = u64> + '_ {
        self.in_timer.set.values().map(|e| e.callback)
    }

    pub(super) fn holds_block(&self, block: u32) -> bool {
        self.running.contains_key(&block)
            || self.overlap.watched.get(&block).is_some_and(|w| w.active != 0 || !w.pending.is_empty())
    }

    pub(super) fn idle_threads(&self) -> impl Iterator<Item = u32> {
        self.in_timer.idle_thread().into_iter().chain(self.overlap.idle_thread())
    }
}

fn preserve_error<R>(ctx: &ApiContext, f: impl FnOnce() -> R) -> R {
    let before = ctx.shared.borrow().last_error;
    let out = f();
    set_error(ctx, before);
    out
}

fn thread_id_of_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> u32 {
    let handle = memory.read_u64(block + THREAD).unwrap_or(0) as u32;
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(sync::Object::Thread { id, .. }) => *id,
        _ => 0,
    }
}

/// Note a block's thread `stop` event (and initial entry `param` if newly spawned).
pub(super) fn note_seat(ctx: &ApiContext, block: u32, stop: u32, newly_spawned: bool) {
    let mut shared = ctx.shared.borrow_mut();
    let tq = &mut shared.timer_queues.tq;
    if stop != 0 {
        tq.seat_block.insert(stop, block);
        if newly_spawned {
            tq.spawned_stop.insert(block, stop);
        }
    }
}

pub(super) fn clear_seat(ctx: &ApiContext, stop: u32) {
    if stop != 0 {
        ctx.shared.borrow_mut().timer_queues.tq.seat_block.remove(&stop);
    }
}

/// Resolve `(stop, block)` when a thread enters `timer_thread` for the first time.
pub(super) fn resolve_initial(ctx: &ApiContext, memory: &mut dyn GuestMemory, param: u32) -> (u32, u32) {
    let stop = {
        let mut shared = ctx.shared.borrow_mut();
        shared.timer_queues.tq.spawned_stop.remove(&param)
    }
    .unwrap_or_else(|| memory.read_u32(param + STOP).unwrap_or(0));
    let block = resolve_seat(ctx, stop, param);
    (stop, block)
}

/// Resolve the current block assigned to the worker thread whose stop event is `stop`.
pub(super) fn resolve_seat(ctx: &ApiContext, stop: u32, fallback: u32) -> u32 {
    if stop == 0 {
        return fallback;
    }
    ctx.shared.borrow().timer_queues.tq.seat_block.get(&stop).copied().unwrap_or(fallback)
}

/// Reset per-callback thread state that Windows clears between callbacks
/// (`timer3031.md`: last error is 0 and impersonation is over).
pub(super) fn reset_callback_thread(ctx: &ApiContext, thread: u32) {
    let pid = ctx.shared.borrow().pid;
    crate::win32::security::handles::set_thread_token(pid, thread, None);
    set_error(ctx, 0);
}

// ── LIFO order among due non-`InTimer` `QueueTimer`s ──

fn stop_signaled(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> bool {
    let stop = memory.read_u32(block + STOP).unwrap_or(0);
    matches!(ctx.shared.borrow().sync.objects.get(&stop), Some(sync::Object::Event { signaled: true, .. }))
}

/// When a `QueueTimer`'s wait times out, swap with an earlier-priority due
/// waiting `QueueTimer` (`(due_at, Reverse(seq))`) so timers due together
/// fire in reverse creation order (`76543210`).
pub(super) fn claim_due_queue_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> u32 {
    let now = ctx.shared.borrow().ticks();
    let Some(my_meta) = ctx.shared.borrow().timer_queues.tq.meta.get(&block).copied() else {
        return block;
    };
    if my_meta.in_timer {
        return block;
    }
    if ctx.shared.borrow().timer_queues.tq.running.get(&block).is_some_and(|r| !r.threads.is_empty()) {
        return block;
    }
    let my_due = memory.read_u64(block + DUE_AT).unwrap_or(NEVER);
    let candidates: Vec<(u32, u64)> = {
        let shared = ctx.shared.borrow();
        let tq = &shared.timer_queues.tq;
        tq.meta
            .iter()
            .filter(|(&other, m)| {
                other != block
                    && !m.in_timer
                    && !tq.running.get(&other).is_some_and(|r| !r.threads.is_empty())
            })
            .map(|(&other, m)| (other, m.seq))
            .collect()
    };
    let mut best: Option<((u64, Reverse<u64>), u32)> = None;
    let my_key = (my_due, Reverse(my_meta.seq));
    for (other, seq) in candidates {
        if is_over(memory, other) || stop_signaled(ctx, memory, other) {
            continue;
        }
        let Some(due) = memory.read_u64(other + DUE_AT) else { continue };
        if due >= IDLE || due > now {
            continue;
        }
        let key = (due, Reverse(seq));
        if key < my_key && best.is_none_or(|(b_key, _)| key < b_key) {
            best = Some((key, other));
        }
    }
    let Some((_, best_block)) = best else {
        return block;
    };
    swap_seats(ctx, memory, block, best_block);
    best_block
}

fn swap_seats(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: u32, b: u32) {
    let read_seat = |m: &mut dyn GuestMemory, blk: u32| {
        (
            m.read_u64(blk + STOP).unwrap_or(0),
            m.read_u64(blk + THREAD).unwrap_or(0),
            m.read_u32(blk + WAKE).unwrap_or(0),
            handle(m, blk, 0),
            handle(m, blk, 1),
        )
    };
    let write_seat = |m: &mut dyn GuestMemory, blk: u32, seat: (u64, u64, u32, u32, u32)| {
        let _ = m.write_u64(blk + STOP, seat.0);
        let _ = m.write_u64(blk + THREAD, seat.1);
        let _ = m.write_u32(blk + WAKE, seat.2);
        set_handle(m, blk, 0, seat.3);
        set_handle(m, blk, 1, seat.4);
    };
    let seat_a = read_seat(memory, a);
    let seat_b = read_seat(memory, b);
    write_seat(memory, a, seat_b);
    write_seat(memory, b, seat_a);
    let mut shared = ctx.shared.borrow_mut();
    let tq = &mut shared.timer_queues.tq;
    if seat_a.0 as u32 != 0 {
        tq.seat_block.insert(seat_a.0 as u32, b);
    }
    if seat_b.0 as u32 != 0 {
        tq.seat_block.insert(seat_b.0 as u32, a);
    }
}

// ── `CreateTimerQueueTimer`, `ChangeTimerQueueTimer` ──

fn in_timer_block(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    let existing = ctx.shared.borrow().timer_queues.tq.in_timer.block;
    if existing != 0 {
        return Some(existing);
    }
    let block = preserve_error(ctx, || create_own_block(ctx, memory, Block::new(Kind::InTimer, 0, 0, IDLE)))?;
    let thread = thread_id_of_block(ctx, memory, block);
    let mut shared = ctx.shared.borrow_mut();
    let it = &mut shared.timer_queues.tq.in_timer;
    it.block = block;
    it.thread = thread;
    Some(block)
}

pub(super) fn create_queue_timer(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    out_at: u64,
    queue: u32,
    callback: u64,
    parameter: u64,
    due: u32,
    period: u32,
    flags: u64,
) -> Result<(), u32> {
    if out_at == 0 || callback == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if queue != 0 && !ctx.shared.borrow().timer_queues.queues.contains(&queue) {
        return Err(ERROR_INVALID_HANDLE);
    }
    let due_at = ctx.shared.borrow().ticks() + u64::from(due);
    let in_timer = flags & EXECUTE_IN_TIMER_THREAD != 0;
    let timer = if in_timer {
        let Some(thread_blk) = in_timer_block(ctx, memory) else {
            return Err(ERROR_NOT_ENOUGH_MEMORY);
        };
        let Some(timer) = ctx.shared.borrow_mut().heap.alloc(16) else {
            return Err(ERROR_NOT_ENOUGH_MEMORY);
        };
        let _ = memory.write_bytes(timer, &[0; 16]);
        let earliest = {
            let mut shared = ctx.shared.borrow_mut();
            let queues = &mut shared.timer_queues;
            let seq = queues.tq.bump_seq();
            queues.timers.insert(timer, queue);
            queues.tq.meta.insert(timer, Meta { queue, seq, in_timer: true });
            queues.tq.in_timer.set.insert(
                timer,
                InTimerEntry { callback, parameter, period, due_at, seq, fired: false },
            );
            queues.tq.in_timer.due()
        };
        if memory.read_u64(thread_blk + DUE_AT) != Some(earliest) {
            preserve_error(ctx, || set_due(ctx, memory, thread_blk, earliest, 0));
        }
        timer
    } else {
        let spec = Block { period, ..Block::new(Kind::QueueTimer, callback, parameter, due_at) };
        let Some(timer) = preserve_error(ctx, || create_block(ctx, memory, spec)) else {
            return Err(ERROR_NOT_ENOUGH_MEMORY);
        };
        let mut shared = ctx.shared.borrow_mut();
        let queues = &mut shared.timer_queues;
        let seq = queues.tq.bump_seq();
        queues.timers.insert(timer, queue);
        queues.tq.meta.insert(timer, Meta { queue, seq, in_timer: false });
        timer
    };
    let _ = memory.write_ptr_at(out_at, u64::from(timer));
    Ok(())
}

pub(super) fn change_queue_timer(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    timer: u32,
    due: u32,
    period: u32,
) -> Result<(), u32> {
    let Some(meta) = ctx.shared.borrow().timer_queues.tq.meta.get(&timer).copied() else {
        return Err(ERROR_INVALID_PARAMETER);
    };
    let now = ctx.shared.borrow().ticks();
    let due_at = now + u64::from(due);
    if meta.in_timer {
        let update = {
            let mut shared = ctx.shared.borrow_mut();
            let tq = &mut shared.timer_queues.tq;
            let seq = tq.bump_seq();
            if let Some(entry) = tq.in_timer.set.get_mut(&timer) {
                if !entry.fired {
                    entry.due_at = due_at;
                    entry.period = period;
                    entry.seq = seq;
                    Some((tq.in_timer.block, tq.in_timer.due()))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((blk, earliest)) = update.filter(|&(blk, _)| blk != 0) {
            preserve_error(ctx, || set_due(ctx, memory, blk, earliest, 0));
        }
        return Ok(());
    }
    if !ctx.shared.borrow().waits.contains(&timer) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if memory.read_u64(timer + DUE_AT) != Some(NEVER) {
        {
            let mut shared = ctx.shared.borrow_mut();
            let tq = &mut shared.timer_queues.tq;
            let seq = tq.bump_seq();
            if let Some(m) = tq.meta.get_mut(&timer) {
                m.seq = seq;
            }
        }
        preserve_error(ctx, || set_due(ctx, memory, timer, due_at, period));
        refresh_overlap(ctx, memory);
    }
    Ok(())
}

// ── `WT_EXECUTEINTIMERTHREAD` thread step ──

pub(super) fn take_in_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> bool {
    let thread = memory.current_thread();
    let (taken, due) = {
        let mut shared = ctx.shared.borrow_mut();
        let now = shared.ticks();
        let tq = &mut shared.timer_queues.tq;
        let taken = tq.in_timer.take_due(now);
        let due = tq.in_timer.due();
        if let Some((timer, _)) = taken {
            let queue = tq.meta.get(&timer).map_or(0, |m| m.queue);
            tq.in_timer.calling = Some(timer);
            let r = tq.running.entry(timer).or_default();
            r.queue = queue;
            r.in_timer_block = true;
            r.threads.push(thread);
        }
        (taken, due)
    };
    let _ = memory.write_u64(block + DUE_AT, due);
    let Some((_, entry)) = taken else { return false };
    let _ = memory.write_u64(block + CALLBACK, entry.callback);
    let _ = memory.write_u64(block + CONTEXT, entry.parameter);
    reset_callback_thread(ctx, thread);
    true
}

// ── Periodic overlap watcher & `OverlapCall` ──

fn watched_earliest_due(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let candidates: Vec<(u32, bool)> = {
        let shared = ctx.shared.borrow();
        let queues = &shared.timer_queues;
        queues
            .tq
            .overlap
            .watched
            .iter()
            .filter(|(&timer, w)| {
                let alive = if w.is_pool {
                    queues.pool.objects.get(&timer).is_some_and(|o| !o.closed)
                } else {
                    queues.timers.contains_key(&timer)
                };
                alive && w.primary_busy && w.active + w.pending.len() < MAX_CONCURRENT
            })
            .map(|(&timer, w)| (timer, w.is_pool))
            .collect()
    };
    let mut earliest = IDLE;
    for (timer, _) in candidates {
        if let Some(due) = memory.read_u64(timer + DUE_AT) {
            if due < earliest {
                earliest = due;
            }
        }
    }
    earliest
}

pub(super) fn refresh_overlap(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let earliest = watched_earliest_due(ctx, memory);
    let existing = ctx.shared.borrow().timer_queues.tq.overlap.block;
    if existing == 0 {
        if earliest == IDLE {
            return;
        }
        let Some(blk) = preserve_error(ctx, || {
            create_own_block(ctx, memory, Block::new(Kind::OverlapWatcher, 0, 0, earliest))
        }) else {
            return;
        };
        let thread = thread_id_of_block(ctx, memory, blk);
        let mut shared = ctx.shared.borrow_mut();
        let ov = &mut shared.timer_queues.tq.overlap;
        ov.block = blk;
        ov.thread = thread;
        return;
    }
    if memory.read_u64(existing + DUE_AT) != Some(earliest) {
        preserve_error(ctx, || set_due(ctx, memory, existing, earliest, 0));
    }
}

/// Primary thread of `block` (`QueueTimer` or default-pool `PoolTimer`) is
/// entering a callback.
pub(super) fn primary_enters(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, thread: u32) {
    let kind = kind_of(memory, block);
    if !matches!(kind, Kind::QueueTimer | Kind::PoolTimer) {
        return;
    }
    let is_pool = kind == Kind::PoolTimer;
    {
        let mut shared = ctx.shared.borrow_mut();
        let tq = &mut shared.timer_queues.tq;
        if !is_pool {
            let queue = tq.meta.get(&block).map_or(0, |m| m.queue);
            let r = tq.running.entry(block).or_default();
            r.queue = queue;
            r.threads.push(thread);
        }
        let w = tq.overlap.watched.entry(block).or_default();
        w.is_pool = is_pool;
        w.primary_busy = true;
        w.active += 1;
    }
    reset_callback_thread(ctx, thread);
    if memory.read_u64(block + DUE_AT).is_some_and(|d| d < IDLE) {
        refresh_overlap(ctx, memory);
    }
}

/// The `OverlapWatcher` thread woke up: dispatch one-shot `OverlapCall`
/// blocks for any watched periodic timer whose next period has arrived.
pub(super) fn step_overlap(ctx: &ApiContext, memory: &mut dyn GuestMemory, watcher_block: u32) {
    let now = ctx.shared.borrow().ticks();
    let timers: Vec<(u32, bool)> = {
        let shared = ctx.shared.borrow();
        let queues = &shared.timer_queues;
        queues
            .tq
            .overlap
            .watched
            .iter()
            .filter(|(&timer, w)| {
                let alive = if w.is_pool {
                    queues.pool.objects.get(&timer).is_some_and(|o| !o.closed)
                } else {
                    queues.timers.contains_key(&timer)
                };
                alive && w.primary_busy
            })
            .map(|(&timer, w)| (timer, w.is_pool))
            .collect()
    };
    for (timer, is_pool) in timers {
        let Some(due_at) = memory.read_u64(timer + DUE_AT) else { continue };
        if due_at >= IDLE || due_at > now {
            continue;
        }
        let period = u64::from(memory.read_u32(timer + PERIOD).unwrap_or(0));
        if period == 0 {
            let _ = memory.write_u64(timer + DUE_AT, if is_pool { IDLE } else { NEVER });
            continue;
        }
        let next = due_at + period;
        let next = if next <= now { now + period } else { next };
        let _ = memory.write_u64(timer + DUE_AT, next);

        let room = {
            let shared = ctx.shared.borrow();
            shared
                .timer_queues
                .tq
                .overlap
                .watched
                .get(&timer)
                .is_some_and(|w| w.active + w.pending.len() < MAX_CONCURRENT)
        };
        if !room {
            continue;
        }
        let callback = memory.read_u64(timer + CALLBACK).unwrap_or(0);
        let context = memory.read_u64(timer + CONTEXT).unwrap_or(0);
        let spec = Block {
            flags: u32::from(is_pool),
            ..Block::new(Kind::OverlapCall, callback, context, 0)
        };
        let Some(call_blk) = preserve_error(ctx, || create_block(ctx, memory, spec)) else {
            continue;
        };
        let _ = memory.write_u32(call_blk + MM_ID, timer);
        {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(w) = shared.timer_queues.tq.overlap.watched.get_mut(&timer) {
                w.pending.push(call_blk);
            }
        }
        if is_pool {
            busy(ctx, memory, timer);
        }
    }
    let earliest = watched_earliest_due(ctx, memory);
    let _ = memory.write_u64(watcher_block + DUE_AT, earliest);
}

/// An `OverlapCall` block `call_blk` is about to call back: returns
/// `Some((parent_timer, is_pool, library))` if still valid, or `None` if cancelled.
pub(super) fn begin_overlap_call(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    call_blk: u32,
    thread: u32,
) -> Option<(u32, bool, u32)> {
    let parent = memory.read_u32(call_blk + MM_ID).unwrap_or(0);
    let is_pool = memory.read_u32(call_blk + FLAGS).unwrap_or(0) != 0;
    let started = {
        let mut shared = ctx.shared.borrow_mut();
        let queues = &mut shared.timer_queues;
        let took = queues
            .tq
            .overlap
            .watched
            .get_mut(&parent)
            .and_then(|w| {
                let pos = w.pending.iter().position(|&b| b == call_blk)?;
                w.pending.swap_remove(pos);
                w.active += 1;
                Some(())
            })
            .is_some();
        if took && !is_pool {
            let queue = queues.tq.meta.get(&parent).map_or(0, |m| m.queue);
            let r = queues.tq.running.entry(parent).or_default();
            r.queue = queue;
            r.threads.push(thread);
        }
        took
    };
    if !started {
        return None;
    }
    let library = if is_pool {
        ctx.shared.borrow().timer_queues.pool.objects.get(&parent).map_or(0, |o| o.env.library)
    } else {
        0
    };
    if !super::pools::take_library(ctx, library) {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(w) = shared.timer_queues.tq.overlap.watched.get_mut(&parent) {
            w.active = w.active.saturating_sub(1);
        }
        if is_pool {
            done(ctx, memory, parent);
        } else {
            finish_running(ctx, memory, parent, thread);
        }
        return None;
    }
    reset_callback_thread(ctx, thread);
    Some((parent, is_pool, library))
}

/// Drop any unstarted `OverlapCall` blocks queued for `timer`. Returns whether
/// any was cancelled.
pub(super) fn cancel_overlap_pending(ctx: &ApiContext, memory: &mut dyn GuestMemory, timer: u32) -> bool {
    let (drained, is_pool) = {
        let mut shared = ctx.shared.borrow_mut();
        match shared.timer_queues.tq.overlap.watched.get_mut(&timer) {
            Some(w) => (std::mem::take(&mut w.pending), w.is_pool),
            None => (Vec::new(), false),
        }
    };
    if drained.is_empty() {
        return false;
    }
    for call_blk in &drained {
        ctx.shared.borrow_mut().waits.remove(call_blk);
        if !is_over(memory, *call_blk) {
            let stop = memory.read_u64(*call_blk + STOP).unwrap_or(0) as u32;
            preserve_error(ctx, || win32(ctx, memory, "SetEvent", &[stop]));
        }
        forget_block(ctx, memory, *call_blk);
        if is_pool {
            done(ctx, memory, timer);
        }
    }
    refresh_overlap(ctx, memory);
    true
}

/// Called from `returned()` when a callback on `block` finishes.
pub(super) fn callback_returned(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    block: u32,
    thread: u32,
    instance: u32,
) {
    match kind_of(memory, block) {
        Kind::InTimer => {
            let timer = ctx.shared.borrow_mut().timer_queues.tq.in_timer.calling.take();
            if let Some(timer) = timer {
                finish_running(ctx, memory, timer, thread);
            }
        }
        Kind::OverlapCall => {
            let parent = memory.read_u32(block + MM_ID).unwrap_or(0);
            let is_pool = memory.read_u32(block + FLAGS).unwrap_or(0) != 0;
            {
                let mut shared = ctx.shared.borrow_mut();
                let ov = &mut shared.timer_queues.tq.overlap;
                if let Some(w) = ov.watched.get_mut(&parent) {
                    w.active = w.active.saturating_sub(1);
                    if !w.primary_busy && w.active == 0 && w.pending.is_empty() {
                        ov.watched.remove(&parent);
                    }
                }
            }
            if is_pool {
                if instance <= 1 || super::end_instance(ctx, memory, instance) {
                    done(ctx, memory, parent);
                }
            } else {
                finish_running(ctx, memory, parent, thread);
            }
            refresh_overlap(ctx, memory);
        }
        Kind::QueueTimer => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let ov = &mut shared.timer_queues.tq.overlap;
                if let Some(w) = ov.watched.get_mut(&block) {
                    w.primary_busy = false;
                    w.active = w.active.saturating_sub(1);
                    if w.active == 0 && w.pending.is_empty() {
                        ov.watched.remove(&block);
                    }
                }
            }
            finish_running(ctx, memory, block, thread);
            refresh_overlap(ctx, memory);
        }
        Kind::PoolTimer => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let ov = &mut shared.timer_queues.tq.overlap;
                if let Some(w) = ov.watched.get_mut(&block) {
                    w.primary_busy = false;
                    w.active = w.active.saturating_sub(1);
                    if w.active == 0 && w.pending.is_empty() {
                        ov.watched.remove(&block);
                    }
                }
            }
            if instance <= 1 || super::end_instance(ctx, memory, instance) {
                done(ctx, memory, block);
            }
            refresh_overlap(ctx, memory);
        }
        _ => {}
    }
}

// ── Completion & deletion (`DeleteTimerQueueTimer`, `DeleteTimerQueueEx`) ──

fn finish_running(ctx: &ApiContext, memory: &mut dyn GuestMemory, timer: u32, thread: u32) {
    let mut to_signal = Vec::new();
    let mut free_in_timer = false;
    let mut forget_normal = false;
    {
        let mut shared = ctx.shared.borrow_mut();
        let tq = &mut shared.timer_queues.tq;
        let Some(r) = tq.running.get_mut(&timer) else { return };
        if let Some(pos) = r.threads.iter().position(|&t| t == thread) {
            r.threads.swap_remove(pos);
        }
        if !r.threads.is_empty() {
            // Still other callbacks of `timer` running; wake `wait_event` only
            // if a waiter was waiting for all *other* threads and only itself remains.
            if r.wait_event != 0 && r.threads.len() == 1 && r.waiters.contains(&r.threads[0]) {
                to_signal.push(r.wait_event);
            }
            return;
        }
        if !r.deleted {
            if r.waiters.is_empty() {
                tq.running.remove(&timer);
            }
            return;
        }
        if let Some(ev) = r.completion.take() {
            to_signal.push(ev);
        }
        if r.wait_event != 0 {
            to_signal.push(r.wait_event);
        }
        let closing_q = r.closing_queue.take();
        if r.waiters.is_empty() {
            free_in_timer = r.in_timer_block;
            forget_normal = !r.in_timer_block;
            tq.running.remove(&timer);
        }
        if let Some(q) = closing_q {
            if let Some(cq) = tq.closing_queues.get_mut(&q) {
                cq.remaining_timers = cq.remaining_timers.saturating_sub(1);
                if cq.remaining_timers == 0 {
                    if let Some(ev) = cq.completion.take() {
                        to_signal.push(ev);
                    }
                    if cq.wait_event != 0 {
                        to_signal.push(cq.wait_event);
                    }
                    if cq.waiters.is_empty() {
                        tq.closing_queues.remove(&q);
                    }
                }
            }
        }
    }
    for ev in to_signal {
        if ev != 0 {
            preserve_error(ctx, || win32(ctx, memory, "SetEvent", &[ev]));
        }
    }
    if free_in_timer {
        ctx.shared.borrow_mut().heap.free(timer);
    } else if forget_normal {
        forget_block(ctx, memory, timer);
    }
}

fn stop_timer_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, timer: u32) {
    let removed = ctx.shared.borrow_mut().waits.remove(&timer);
    if removed {
        super::pin_wait(ctx, timer, 0);
        if !is_over(memory, timer) {
            let stop = memory.read_u64(timer + STOP).unwrap_or(0) as u32;
            preserve_error(ctx, || win32(ctx, memory, "SetEvent", &[stop]));
        }
    }
    cancel_overlap_pending(ctx, memory, timer);
}

fn cleanup_finished_running(ctx: &ApiContext, memory: &mut dyn GuestMemory, timer: u32) {
    let cleanup = {
        let mut shared = ctx.shared.borrow_mut();
        let tq = &mut shared.timer_queues.tq;
        let done_all = tq.running.get(&timer).is_some_and(|r| r.threads.is_empty() && r.waiters.is_empty());
        done_all.then(|| tq.running.remove(&timer)).flatten()
    };
    if let Some(r) = cleanup {
        if r.wait_event != 0 {
            preserve_error(ctx, || win32(ctx, memory, "CloseHandle", &[r.wait_event]));
        }
        if r.in_timer_block {
            ctx.shared.borrow_mut().heap.free(timer);
        } else {
            forget_block(ctx, memory, timer);
        }
    }
}

fn wait_for_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, timer: u32, me: u32) -> Deleted {
    loop {
        let wait_event = {
            let mut shared = ctx.shared.borrow_mut();
            let tq = &mut shared.timer_queues.tq;
            let ended = &tq.ended_threads;
            let Some(r) = tq.running.get_mut(&timer) else {
                return Deleted::Done;
            };
            let others_busy = r.threads.iter().any(|&t| t != me && !ended.contains(&t));
            if !others_busy {
                r.waiters.remove(&me);
                None
            } else {
                r.waiters.insert(me);
                Some(r.wait_event)
            }
        };
        let Some(mut ev) = wait_event else {
            cleanup_finished_running(ctx, memory, timer);
            return Deleted::Done;
        };
        if ev == 0 {
            ev = preserve_error(ctx, || win32(ctx, memory, "CreateEventW", &[0, 1, 0, 0]));
            ctx.shared.borrow_mut().timer_queues.tq.running.entry(timer).or_default().wait_event = ev;
        }
        preserve_error(ctx, || win32(ctx, memory, "WaitForSingleObject", &[ev, INFINITE]));
        if ctx.shared.borrow().sync.waits_for_thread(me) {
            return Deleted::OffCpu;
        }
    }
}

pub(super) fn delete_queue_timer(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    timer: u32,
    completion: u32,
) -> Result<Deleted, u32> {
    let me = memory.current_thread();
    // Resuming an `OffCpu` `INVALID_HANDLE_VALUE` wait.
    let resuming = ctx
        .shared
        .borrow()
        .timer_queues
        .tq
        .running
        .get(&timer)
        .is_some_and(|r| r.waiters.contains(&me));
    if resuming {
        return Ok(wait_for_timer(ctx, memory, timer, me));
    }

    let meta = {
        let mut shared = ctx.shared.borrow_mut();
        let queues = &mut shared.timer_queues;
        queues.timers.remove(&timer);
        queues.tq.meta.remove(&timer)
    };
    let Some(meta) = meta else {
        return Err(ERROR_INVALID_PARAMETER);
    };

    if meta.in_timer {
        let update = {
            let mut shared = ctx.shared.borrow_mut();
            let it = &mut shared.timer_queues.tq.in_timer;
            it.set.remove(&timer);
            (it.block != 0).then_some((it.block, it.due()))
        };
        if let Some((blk, due)) = update {
            preserve_error(ctx, || set_due(ctx, memory, blk, due, 0));
        }
    } else {
        stop_timer_block(ctx, memory, timer);
    }

    // Prune any dead threads from `running` (e.g. terminated at process shutdown).
    let has_running = {
        let mut shared = ctx.shared.borrow_mut();
        let tq = &mut shared.timer_queues.tq;
        let ended = &tq.ended_threads;
        if let Some(r) = tq.running.get_mut(&timer) {
            r.threads.retain(|t| !ended.contains(t));
            !r.threads.is_empty()
        } else {
            false
        }
    };

    if !has_running {
        ctx.shared.borrow_mut().timer_queues.tq.running.remove(&timer);
        if meta.in_timer {
            ctx.shared.borrow_mut().heap.free(timer);
        } else {
            forget_block(ctx, memory, timer);
        }
        if completion != 0 && completion != u32::MAX {
            preserve_error(ctx, || win32(ctx, memory, "SetEvent", &[completion]));
        }
        return Ok(Deleted::Done);
    }

    {
        let mut shared = ctx.shared.borrow_mut();
        let r = shared.timer_queues.tq.running.entry(timer).or_default();
        r.deleted = true;
        r.in_timer_block = meta.in_timer;
        r.queue = meta.queue;
        if completion != 0 && completion != u32::MAX {
            r.completion = Some(completion);
        }
    }

    if completion == u32::MAX {
        return Ok(wait_for_timer(ctx, memory, timer, me));
    }

    Err(ERROR_IO_PENDING)
}

fn wait_for_queue(ctx: &ApiContext, memory: &mut dyn GuestMemory, queue: u32, me: u32) -> Deleted {
    loop {
        let wait_event = {
            let mut shared = ctx.shared.borrow_mut();
            let tq = &mut shared.timer_queues.tq;
            let Some(timers) = tq.closing_queues.get(&queue).map(|cq| cq.timers.clone()) else {
                return Deleted::Done;
            };
            let others_busy = timers.iter().any(|t| {
                tq.running
                    .get(t)
                    .is_some_and(|r| r.threads.iter().any(|&id| id != me && !tq.ended_threads.contains(&id)))
            });
            let cq = tq.closing_queues.get_mut(&queue).unwrap();
            if !others_busy {
                cq.waiters.remove(&me);
                None
            } else {
                cq.waiters.insert(me);
                Some(cq.wait_event)
            }
        };
        let Some(mut ev) = wait_event else {
            let close_ev = {
                let mut shared = ctx.shared.borrow_mut();
                let tq = &mut shared.timer_queues.tq;
                let can_drop = tq
                    .closing_queues
                    .get(&queue)
                    .is_some_and(|cq| cq.remaining_timers == 0 && cq.waiters.is_empty());
                can_drop.then(|| tq.closing_queues.remove(&queue)).flatten().map_or(0, |cq| cq.wait_event)
            };
            if close_ev != 0 {
                preserve_error(ctx, || win32(ctx, memory, "CloseHandle", &[close_ev]));
            }
            return Deleted::Done;
        };
        if ev == 0 {
            ev = preserve_error(ctx, || win32(ctx, memory, "CreateEventW", &[0, 1, 0, 0]));
            if let Some(cq) = ctx.shared.borrow_mut().timer_queues.tq.closing_queues.get_mut(&queue) {
                cq.wait_event = ev;
            }
        }
        preserve_error(ctx, || win32(ctx, memory, "WaitForSingleObject", &[ev, INFINITE]));
        if ctx.shared.borrow().sync.waits_for_thread(me) {
            return Deleted::OffCpu;
        }
    }
}

pub(super) fn delete_timer_queue(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    queue: u32,
    completion: u32,
) -> Result<Deleted, u32> {
    let me = memory.current_thread();
    let resuming = ctx
        .shared
        .borrow()
        .timer_queues
        .tq
        .closing_queues
        .get(&queue)
        .is_some_and(|cq| cq.waiters.contains(&me));
    if resuming {
        return Ok(wait_for_queue(ctx, memory, queue, me));
    }

    if !ctx.shared.borrow_mut().timer_queues.queues.remove(&queue) {
        return Err(ERROR_INVALID_HANDLE);
    }

    let timers: Vec<(u32, Meta)> = {
        let mut shared = ctx.shared.borrow_mut();
        let queues = &mut shared.timer_queues;
        let ids: Vec<u32> = queues.timers.iter().filter(|&(_, &q)| q == queue).map(|(&t, _)| t).collect();
        ids.into_iter()
            .filter_map(|t| {
                queues.timers.remove(&t);
                queues.tq.meta.remove(&t).map(|m| (t, m))
            })
            .collect()
    };

    let mut in_timer_changed = false;
    for &(t, meta) in &timers {
        if meta.in_timer {
            ctx.shared.borrow_mut().timer_queues.tq.in_timer.set.remove(&t);
            in_timer_changed = true;
        } else {
            stop_timer_block(ctx, memory, t);
        }
    }
    if in_timer_changed {
        let update = {
            let shared = ctx.shared.borrow();
            let it = &shared.timer_queues.tq.in_timer;
            (it.block != 0).then_some((it.block, it.due()))
        };
        if let Some((blk, due)) = update {
            preserve_error(ctx, || set_due(ctx, memory, blk, due, 0));
        }
    }

    let mut busy_timers = Vec::new();
    for (t, meta) in timers {
        let is_busy = {
            let mut shared = ctx.shared.borrow_mut();
            let tq = &mut shared.timer_queues.tq;
            let ended = &tq.ended_threads;
            if let Some(r) = tq.running.get_mut(&t) {
                r.threads.retain(|id| !ended.contains(id));
                if !r.threads.is_empty() {
                    r.deleted = true;
                    r.in_timer_block = meta.in_timer;
                    r.closing_queue = Some(queue);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if is_busy {
            busy_timers.push(t);
        } else {
            ctx.shared.borrow_mut().timer_queues.tq.running.remove(&t);
            if meta.in_timer {
                ctx.shared.borrow_mut().heap.free(t);
            } else {
                forget_block(ctx, memory, t);
            }
        }
    }

    // Include any timer of `queue` that was deleted earlier (e.g. with NULL)
    // whose callback is still running right now.
    {
        let mut shared = ctx.shared.borrow_mut();
        let tq = &mut shared.timer_queues.tq;
        let ended = &tq.ended_threads;
        for (&t, r) in &mut tq.running {
            r.threads.retain(|id| !ended.contains(id));
            if r.queue == queue && r.deleted && r.closing_queue.is_none() && !r.threads.is_empty() {
                r.closing_queue = Some(queue);
                busy_timers.push(t);
            }
        }
    }

    if busy_timers.is_empty() {
        if completion != 0 && completion != u32::MAX {
            preserve_error(ctx, || win32(ctx, memory, "SetEvent", &[completion]));
        }
        return Ok(Deleted::Done);
    }

    let ev_opt = (completion != 0 && completion != u32::MAX).then_some(completion);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.timer_queues.tq.closing_queues.insert(
            queue,
            ClosingQueue {
                remaining_timers: busy_timers.len(),
                timers: busy_timers,
                completion: ev_opt,
                wait_event: 0,
                waiters: HashSet::new(),
            },
        );
    }

    if completion == u32::MAX {
        return Ok(wait_for_queue(ctx, memory, queue, me));
    }

    Err(ERROR_IO_PENDING)
}

/// Dismiss idle internal helper threads (`InTimer`, `OverlapWatcher`) as the
/// process's last non-pool thread ends (`kept::dismiss`).
pub(super) fn let_go_idle(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let (in_blk, ov_blk) = {
        let mut shared = ctx.shared.borrow_mut();
        let tq = &mut shared.timer_queues.tq;
        let in_blk = if tq.in_timer.idle_thread().is_some() {
            tq.in_timer.thread = 0;
            std::mem::take(&mut tq.in_timer.block)
        } else {
            0
        };
        let ov_blk = if tq.overlap.idle_thread().is_some() {
            tq.overlap.thread = 0;
            std::mem::take(&mut tq.overlap.block)
        } else {
            0
        };
        (in_blk, ov_blk)
    };
    for blk in [in_blk, ov_blk] {
        if blk != 0 {
            crate::win32::waits::unregister(ctx, memory, blk, 0);
        }
    }
}
