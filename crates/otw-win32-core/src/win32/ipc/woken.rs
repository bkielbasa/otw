//! A blocking pipe call that cannot finish yet waits off the CPU until
//! what it waits for comes, as on Windows, where the thread sleeps in the
//! kernel (#2231). It used to come back every 5 ms to look (a nap with a
//! deadline): crashpad_handler's two threads in a blocking
//! ConnectNamedPipe with no client made the call about 80 times a second
//! each, for the whole run, and so does every Chromium, Electron and Qt
//! program's waiting pipe server.
//!
//! The waiting thread is noted here with what ends its wait (`Until`),
//! and `over` is the scheduler's look at it (`ipc::wait_over`, for a wait
//! `sync::off_cpu_for_pipe` filed): the call is made again only once that
//! holds. Each waits for its own object's state: a connect for a client
//! (or its pipe gone, or the call cancelled), a read for something to
//! read, a GetOverlappedResult for its operation (or its event the
//! program set itself), a mailslot read for a message; a write waiting
//! for room for any change of the objects processes share since it
//! looked (`kobj::generation`: a read, a disconnect, a close and a
//! cancel each `kobj::notify`). The waits but the connect's look again
//! after `FALLBACK_MS` in case what they wait for came some way this
//! does not see. Either way
//! the host thread waiting meanwhile sleeps on the shared objects'
//! changes (`ipc::has_pending`), on the hosted runner and on the
//! bare-metal kernel alike (the same `kobj` parkers). A thread that
//! cannot come off the CPU waits where it is on the same changes
//! (`wait_here`, `turn::wait_in_place`), never napping in Sleep(1).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What ends a blocking pipe call's wait.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Until {
    /// A client connected to the server end of this pipe, the pipe went,
    /// or the call was cancelled (`cancel`).
    Connected(u64),
    /// Something to read at `side` of `pipe` (bytes, or a message, empty
    /// or not), the pipe disconnected, an end closed, the end no longer
    /// in wait mode, the pipe gone, or the call cancelled: each ends the
    /// read when it is made again (`ipc::take`).
    Readable { pipe: u64, side: usize },
    /// The process's overlapped operation `overlapped` on `handle` done or
    /// cancelled (`ipc::poll` finishes it as the scheduler looks), or
    /// `event` (none: 0) set.
    Completed { handle: u32, overlapped: u64, event: u32 },
    /// A leaf's overlapped operation `overlapped` on `handle` (a socket's
    /// receive) done or cancelled (the leaf's poll finishes it, run by
    /// the thread that sleeps meanwhile when there is socket activity),
    /// or `event` set (#2250).
    Leaf { handle: u32, overlapped: u64, event: u32 },
    /// A folder's ReadDirectoryChangesW `overlapped` on `handle` done or
    /// cancelled (`dirwatch::poll`, which `ipc::poll` runs), or `event`
    /// set (#2250).
    Watch { handle: u32, overlapped: u64, event: u32 },
    /// A message in mailslot `slot`, or the slot gone.
    Mail(u64),
    /// Any change of the shared objects since `kobj::generation` read
    /// `since`.
    Change { since: u64 },
}

/// At most this long between looks of a wait for a change, in case one
/// came without a `kobj::notify` (milliseconds).
pub(super) const FALLBACK_MS: u32 = 1000;

#[derive(Debug)]
struct Parked {
    pid: u32,
    thread: u32,
    /// Whether `tid` knows the thread (so that its end tells it is gone).
    known: bool,
    until: Until,
}

static PARKED: std::sync::Mutex<Vec<Parked>> = std::sync::Mutex::new(Vec::new());

fn parked() -> std::sync::MutexGuard<'static, Vec<Parked>> {
    PARKED.lock().unwrap_or_else(|p| p.into_inner())
}

/// The calling thread's blocking call comes off the CPU until `until`, or
/// for `ms` at most (u32::MAX: no limit). True when it came off (the call
/// is made again when it next runs); false when it cannot.
pub(super) fn off_cpu(ctx: &ApiContext, memory: &mut dyn GuestMemory, until: Until, ms: u32) -> bool {
    off_cpu_as(ctx, memory, until, ms, false)
}

/// `off_cpu`; an `alertable` wait ends for the thread's APCs too (#2493).
pub(super) fn off_cpu_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, until: Until, ms: u32, alertable: bool) -> bool {
    let (pid, thread) = (pid(ctx), memory.current_thread());
    {
        let mut p = parked();
        p.retain(|x| (x.pid, x.thread) != (pid, thread) && (!x.known || crate::win32::tid::alive(x.thread)));
        p.push(Parked { pid, thread, known: crate::win32::tid::alive(thread), until });
    }
    if sync::off_cpu_for_pipe_as(ctx, memory, ms, alertable) {
        #[cfg(test)]
        OFF.with(|o| o.set(o.get() + 1));
        return true;
    }
    forget(ctx, memory);
    false
}

/// Whether a read of pipe end `handle` would wait: nothing in it, and a
/// writer still there. (False for a handle that is not a pipe end, and for
/// an end whose read of nothing answers at once: one in PIPE_NOWAIT, or a
/// server's that no client came to, `ipc::take`. A look says "nothing yet"
/// of those too, and a thread that came off the CPU for one was put back
/// at once, for ever, #2678.)
pub fn pipe_read_waits(ctx: &ApiContext, handle: u32) -> bool {
    let Some((pipe, side)) = pipe_end(ctx, handle) else { return false };
    kobj::with(|k| {
        let nothing = take_locked(k, pipe, side, 1, true, &mut Vec::new()).is_none();
        nothing && k.pipes.get(&pipe).is_some_and(|p| p.mode[side] & message::PIPE_NOWAIT == 0 && !quota::listening(p, side))
    })
}

/// Whether pipe end `handle` has `count` bytes to read now.
pub fn pipe_holds(ctx: &ApiContext, handle: u32, count: u32) -> bool {
    pipe_end(ctx, handle).is_some_and(|(pipe, side)| matches!(take(pipe, side, count, true), Some(Ok(taken)) if taken.bytes.len() >= count as usize))
}

/// The calling thread's read of pipe end `handle` (the C library's
/// `_read`), which found nothing in it, comes off the CPU until there is
/// something to read; true when it came off (the call is made again).
pub fn off_cpu_for_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> bool {
    let Some((pipe, side)) = pipe_end(ctx, handle) else { return false };
    off_cpu(ctx, memory, Until::Readable { pipe, side }, FALLBACK_MS)
}

/// The calling thread's call, which found nothing to do (a console's
/// host program reading its next request, #2307), waits for a change of
/// the shared objects after `since`: Some(true) when it came off the CPU
/// (the call is made again), Some(false) when it waited where it is (the
/// call looks again), None when its process ends.
pub fn until_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, since: u64) -> Option<bool> {
    let until = Until::Change { since };
    if off_cpu(ctx, memory, until, FALLBACK_MS) {
        return Some(true);
    }
    wait_here(ctx, memory, until, u32::MAX).then_some(false)
}

/// The calling thread's call looks again (made again, or about to wait
/// once more): its note goes.
pub(super) fn forget(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let (pid, thread) = (pid(ctx), memory.current_thread());
    parked().retain(|x| (x.pid, x.thread) != (pid, thread));
}

/// Whether what `until` waits for has come, for thread `thread` of the
/// process of `ctx`.
fn came(ctx: &ApiContext, thread: u32, until: Until) -> bool {
    match until {
        Until::Connected(pipe) => cancel::is_cancelled_blocked(pid(ctx), thread) || kobj::with(|k| k.pipes.get(&pipe).is_none_or(|p| p.connected)),
        Until::Readable { pipe, side } => {
            cancel::is_cancelled_blocked(pid(ctx), thread)
                || kobj::with(|k| {
                    k.pipes.get(&pipe).is_none_or(|p| {
                        let done = p.waiting(side) || handed::is_done(p, side, (pid(ctx), thread));
                        done || p.disconnected || p.closed[0] || p.closed[1] || p.mode[side] & message::PIPE_NOWAIT != 0
                    })
                })
        }
        Until::Completed { handle, overlapped, event } => {
            let shared = ctx.shared.borrow();
            !shared.ipc.pending.iter().any(|p| p.handle == handle && p.overlapped == overlapped) || (event != 0 && sync::event_is_set(&shared.sync, event))
        }
        Until::Leaf { handle, overlapped, event } => {
            !crate::win32::dlls::registry::io_pending(ctx, handle, overlapped) || (event != 0 && sync::event_is_set(&ctx.shared.borrow().sync, event))
        }
        Until::Watch { handle, overlapped, event } => {
            !crate::win32::dirwatch::is_pending(ctx, handle, overlapped) || (event != 0 && sync::event_is_set(&ctx.shared.borrow().sync, event))
        }
        Until::Mail(slot) => kobj::with(|k| k.mailslots.get(&slot).is_none_or(|s| !s.messages.is_empty())),
        Until::Change { since } => kobj::generation() != since,
    }
}

/// What a blocking wait for `overlapped` on `handle` (its event `event`)
/// ends at: its operation done, if the process has it under way; else
/// any change after `since`.
pub(super) fn completed(ctx: &ApiContext, handle: u32, overlapped: u64, event: u32, since: u64) -> Until {
    let under_way = ctx.shared.borrow().ipc.pending.iter().any(|p| p.handle == handle && p.overlapped == overlapped);
    if under_way { Until::Completed { handle, overlapped, event } } else { Until::Change { since } }
}

/// Whether thread `thread` of the process of `ctx`, off the CPU in a
/// blocking pipe call noted here, may go on; if so, its note goes (it runs
/// now, and makes its call again).
pub(super) fn over(ctx: &ApiContext, thread: u32) -> bool {
    let pid = pid(ctx);
    if !would_end(ctx, thread) {
        return false;
    }
    parked().retain(|x| (x.pid, x.thread) != (pid, thread));
    true
}

/// `over`, the note kept: a look that does not run the thread.
fn would_end(ctx: &ApiContext, thread: u32) -> bool {
    let pid = pid(ctx);
    let Some(until) = parked().iter().find(|x| (x.pid, x.thread) == (pid, thread)).map(|x| x.until) else { return false };
    came(ctx, thread, until)
}

/// Whether thread `thread`, off the CPU in a pipe call that waits for an
/// instance to listen or for its handle's turn, may go on (#1577, #1578),
/// or in a ReadDirectoryChangesW for a change (#1831), or in a blocking
/// connect, read or write for what ends it (#2231): the scheduler's look
/// before it runs the thread.
pub fn wait_over(ctx: &ApiContext, thread: u32) -> bool {
    over(ctx, thread) || others_over(ctx, thread)
}

/// `wait_over` for a look that does not run the thread (a thread about
/// to sleep asks whether one it runs can go on, #2251).
pub fn wait_would_end(ctx: &ApiContext, thread: u32) -> bool {
    would_end(ctx, thread) || others_over(ctx, thread)
}

fn others_over(ctx: &ApiContext, thread: u32) -> bool {
    turn::over(pid(ctx), thread) || wait_named::over(pid(ctx), thread) || crate::win32::dirwatch::over(pid(ctx), thread)
}

/// Whether a thread of process `pid` waits off the CPU in a blocking pipe
/// call noted here (the waiting host thread then sleeps on the shared
/// objects' changes, `ipc::has_pending`).
pub(super) fn waiting(pid: u32) -> bool {
    let mut p = parked();
    p.retain(|x| !x.known || crate::win32::tid::alive(x.thread));
    p.iter().any(|x| x.pid == pid)
}

/// One sleep where it stands of a thread that cannot come off the CPU, in
/// a loop that looks again each time (GetOverlappedResult's wait for a
/// socket's receive or a folder watch, a blocking ReadDirectoryChangesW,
/// #2250): the other threads of its process run; with none to run it
/// sleeps until a wake of one of `keys`, a change of the shared objects
/// after `since`, or socket activity after `sockets`
/// (`kobj::socket_generation`), each read before the loop's look. It
/// napped in Sleep(1). False when its process ends.
pub(crate) fn sleep_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, keys: &[u64], since: u64, sockets: Option<u64>) -> bool {
    if sync::ending(ctx, memory) {
        return false;
    }
    #[cfg(test)]
    HERE.with(|h| h.set(h.get() + 1));
    if !sync::run_ready_threads(ctx, memory) {
        sync::wait_in_place(ctx, memory, keys, Some(since), sockets, None);
    }
    !sync::ending(ctx, memory)
}

/// A thread that cannot come off the CPU waits where it is until `until`,
/// the next change of the shared objects (its call then looks again, as
/// one woken off the CPU would) or for `ms` at most (u32::MAX: no limit):
/// the other threads of its process run meanwhile. False when its process
/// ends.
pub(super) fn wait_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, until: Until, ms: u32) -> bool {
    let thread = memory.current_thread();
    let deadline = (ms != u32::MAX).then(|| std::time::Instant::now() + std::time::Duration::from_millis(u64::from(ms)));
    #[cfg(test)]
    HERE.with(|h| h.set(h.get() + 1));
    let start = kobj::generation();
    turn::wait_in_place(ctx, memory, deadline, || came(ctx, thread, until) || kobj::generation() != start).is_some()
}

/// GetOverlappedResultEx's timed waits under way: (process, thread,
/// OVERLAPPED) and when each ends. Its call is made again as its thread
/// comes back to the CPU, and its time runs from the first.
type ResultWait = ((u32, u32, u64), std::time::Instant);
static RESULT_WAITS: std::sync::Mutex<Vec<ResultWait>> = std::sync::Mutex::new(Vec::new());

fn result_waits() -> std::sync::MutexGuard<'static, Vec<ResultWait>> {
    RESULT_WAITS.lock().unwrap_or_else(|p| p.into_inner())
}

const WAIT_TIMEOUT: u32 = 258;

/// GetOverlappedResult (`wait`: bWait) or GetOverlappedResultEx (`wait`:
/// its milliseconds) of an operation still under way. As measured
/// (`pipe2436.c more`, #2436): no wait asked for, ERROR_IO_INCOMPLETE;
/// GetOverlappedResultEx's time over, WAIT_TIMEOUT as the last error
/// (alertable or not, with no APC queued). Ok: it waits, for so many
/// milliseconds at most (u32::MAX: no limit).
pub(super) fn result_wait(ctx: &ApiContext, memory: &dyn GuestMemory, name: &str, wait: u32, overlapped: u64) -> Result<u32, u32> {
    if wait == 0 {
        return Err(ERROR_IO_INCOMPLETE);
    }
    if name == "GetOverlappedResult" || wait == u32::MAX {
        return Ok(u32::MAX);
    }
    let key = (pid(ctx), memory.current_thread(), overlapped);
    let now = std::time::Instant::now();
    let mut waits = result_waits();
    let end = match waits.iter().find(|(k, _)| *k == key) {
        Some(&(_, end)) => end,
        None => {
            let end = now + std::time::Duration::from_millis(u64::from(wait));
            waits.push((key, end));
            end
        }
    };
    if now >= end {
        waits.retain(|(k, _)| *k != key);
        return Err(WAIT_TIMEOUT);
    }
    Ok((end - now).as_millis() as u32 + 1)
}

/// The operation at `overlapped` is over (or its event set): its timed
/// wait is forgotten. Its count, read at `high`.
pub(super) fn result_done(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u64, high: u64) -> u32 {
    result_over(ctx, memory, overlapped);
    memory.read_ptr_at(high).unwrap_or(0) as u32
}

/// The calling thread's timed wait for `overlapped` is over: forgotten.
pub(super) fn result_over(ctx: &ApiContext, memory: &dyn GuestMemory, overlapped: u64) {
    let key = (pid(ctx), memory.current_thread(), overlapped);
    result_waits().retain(|(k, _)| *k != key);
}

#[cfg(test)]
::std::thread_local! {
    /// How many times this host thread's blocking pipe calls came off the
    /// CPU (a test counts the calls a wait makes, without a clock).
    static OFF: ::std::cell::Cell<u32> = const { ::std::cell::Cell::new(0) };
    /// How many times they began to wait where they are.
    static HERE: ::std::cell::Cell<u32> = const { ::std::cell::Cell::new(0) };
}

/// How many times this host thread's blocking pipe calls came off the CPU
/// so far (a test's look).
#[cfg(test)]
pub(super) fn offs() -> u32 {
    OFF.with(|o| o.get())
}

/// How many times they began to wait in place so far (a test's look).
#[cfg(test)]
pub(super) fn heres() -> u32 {
    HERE.with(|h| h.get())
}

/// The time of every GetOverlappedResultEx of this process is over (for a
/// test, which waits for no clock).
#[cfg(test)]
pub(super) fn time_over(ctx: &ApiContext) {
    let (pid, now) = (pid(ctx), std::time::Instant::now());
    result_waits().iter_mut().filter(|(key, _)| key.0 == pid).for_each(|(_, end)| *end = now);
}

/// How many timed GetOverlappedResultEx waits this process has under way
/// (a test's look).
#[cfg(test)]
pub(super) fn timed(ctx: &ApiContext) -> usize {
    let pid = pid(ctx);
    result_waits().iter().filter(|(key, _)| key.0 == pid).count()
}

/// Whether thread `thread` of `pid` is noted as waiting off the CPU (a
/// test's look).
#[cfg(test)]
pub(super) fn is_parked(pid: u32, thread: u32) -> bool {
    parked().iter().any(|x| (x.pid, x.thread) == (pid, thread))
}

#[cfg(test)]
#[path = "woken_tests.rs"]
mod tests;
