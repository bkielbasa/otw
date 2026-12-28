//! FlushFileBuffers and NtFlushBuffersFile of a pipe end wait until the
//! other end has read all that was written from this one before the call
//! (#2492). As measured on Windows (`pipe2490.c flush`, Server 2025 and
//! 2022, x64 and x86 alike), of a synchronous end and an overlapped one,
//! in wait mode and PIPE_NOWAIT, named pipes and an anonymous one's write
//! end:
//!
//! - The bytes written before it, those of an overlapped write that waits
//!   for room with them, and the empty messages of a message pipe; not
//!   what is written after it (two flushes with a write between end one
//!   after the other). What a write gave to a read that waits is read.
//!   With nothing of its own unread it is TRUE at once, whatever waits for
//!   this end; a cancelled write it waited for ends it, TRUE.
//! - The other end closed already, with or without bytes unread, a server
//!   end listening or disconnected: TRUE at once. A client that was
//!   disconnected: ERROR_PIPE_NOT_CONNECTED.
//! - As it waits, the other end closing ends it with ERROR_BROKEN_PIPE,
//!   DisconnectNamedPipe with ERROR_PIPE_NOT_CONNECTED, CancelSynchronousIo
//!   of its thread (of an overlapped end too) and CancelIoEx(handle, NULL)
//!   with ERROR_OPERATION_ABORTED; the bytes stay.
//! - An end that may not write (a client opened to read, an anonymous
//!   pipe's read end): ERROR_ACCESS_DENIED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj::{Flush, Pipe};
use crate::win32::ntfile::query;
use quota::Outcome;

impl Pipe {
    /// The empty messages of side `to` read so far, those given to reads
    /// that wait with them.
    fn empties_read(&self, to: usize) -> u64 {
        self.empties[to] + self.readers[to].iter().filter(|r| r.nothing).count() as u64
    }

    fn flush_done(&self, to: usize, f: &Flush) -> bool {
        f.ahead <= self.handed[to] && f.empties <= self.empties_read(to)
    }

    /// A flush of all written into `to` so far: None when it is done at
    /// once; else what to ask after it by.
    fn flush(&mut self, to: usize, mut flush: Flush) -> Option<u64> {
        flush.ahead = self.inbound[to].len();
        flush.empties = self.empties[to] + self.messages[to].iter().filter(|&&len| len == 0).count() as u64;
        if self.closed[to] || self.disconnected || quota::listening(self, 1 - to) || self.flush_done(to, &flush) {
            return None;
        }
        let id = flush.id;
        self.flushes[to].push(flush);
        Some(id)
    }

    /// `n` bytes were read from `side`, or empty messages: the flushes
    /// that waited for them are done, their threads woken.
    pub fn flushed(&mut self, side: usize, n: usize) {
        for at in 0..self.flushes[side].len() {
            self.flushes[side][at].ahead = self.flushes[side][at].ahead.saturating_sub(n);
            let f = &self.flushes[side][at];
            if self.flush_done(side, f) && !self.wake.contains(&f.pid) {
                self.wake.push(f.pid);
            }
        }
    }

    /// The last `n` of the `end` bytes waiting for `to` were taken back (a
    /// cancelled write's): the flushes after them wait for the rest.
    pub fn flush_taken_back(&mut self, to: usize, end: usize, n: usize) {
        for f in self.flushes[to].iter_mut().filter(|f| f.ahead >= end) {
            f.ahead -= n;
        }
    }

    /// The waiting flushes of side `to` that `which` picks are cancelled.
    /// Whether any was.
    pub fn cancel_flushes(&mut self, to: usize, which: impl Fn(&Flush) -> bool) -> bool {
        let mut any = false;
        for at in 0..self.flushes[to].len() {
            let f = &self.flushes[to][at];
            if !f.cancelled && !self.flush_done(to, f) && which(f) {
                self.flushes[to][at].cancelled = true;
                any = true;
            }
        }
        any
    }

    /// How flush `id` of side `to` stands; None: it waits.
    fn flush_outcome(&self, to: usize, id: u64) -> Option<Outcome> {
        let Some(f) = self.flushes[to].iter().find(|f| f.id == id) else { return Some(Outcome::Broken) };
        if f.cancelled {
            Some(Outcome::Cancelled)
        } else if self.flush_done(to, f) {
            Some(Outcome::Done)
        } else {
            self.closed[to].then_some(Outcome::Broken)
        }
    }

    /// Whether thread `thread` of `pid` waits in a flush of side `to`.
    #[cfg(test)]
    pub fn flushing(&self, to: usize, pid: u32, thread: u32) -> bool {
        self.flushes[to].iter().any(|f| (f.pid, f.thread) == (pid, thread) && self.flush_outcome(to, f.id).is_none())
    }
}

/// Whether `handle` is a pipe end that may not be flushed.
pub fn denied(ctx: &ApiContext, handle: u32) -> bool {
    pipe_end(ctx, handle).is_some() && !query::may_write_pipe(ctx, handle)
}

/// FlushFileBuffers of pipe end `handle` (`end`). One that comes off the
/// CPU to wait is made again, and finds its note (`State::writing`).
pub(super) fn flush(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, (pipe, side): (u64, usize)) -> Read {
    let to = 1 - side;
    let thread = memory.current_thread();
    let again = ctx.shared.borrow().ipc.writing.get(&(thread, handle)).copied();
    let id = match again {
        Some(id) => id,
        None => {
            // (A disconnected client's end, #1571.)
            if let Some(code) = disconnect::query_error(pipe, side) {
                return Read::Failed(code);
            }
            let flush = Flush { id: quota::next_id(), pid: pid(ctx), thread, handle, ..Flush::default() };
            let Some(id) = kobj::with(|k| k.pipes.get_mut(&pipe).and_then(|p| p.flush(to, flush))) else { return Read::Done };
            ctx.shared.borrow_mut().ipc.writing.insert((thread, handle), id);
            turn::hold(ctx, memory, handle, false); // (#1578)
            id
        }
    };
    let look = || kobj::with(|k| k.pipes.get(&pipe).map_or(Some(Outcome::Broken), |p| p.flush_outcome(to, id)));
    let outcome = loop {
        // (Taken before the look, as a waiting write's.)
        let generation = kobj::generation();
        if let Some(outcome) = look() {
            break outcome;
        }
        if woken::off_cpu(ctx, memory, woken::Until::Change { since: generation }, woken::FALLBACK_MS) {
            return Read::Again;
        }
        if turn::wait_in_place(ctx, memory, None, || look().is_some()).is_none() {
            break Outcome::Cancelled; // (Its process ends.)
        }
    };
    kobj::with(|k| {
        if let Some(p) = k.pipes.get_mut(&pipe) {
            p.flushes[to].retain(|f| f.id != id);
        }
    });
    ctx.shared.borrow_mut().ipc.writing.remove(&(thread, handle));
    // (Its own event was waited on: an overlapped end's stays unset.)
    file_event::ended(ctx, handle, true, false);
    turn::release(ctx, memory);
    match outcome {
        Outcome::Done => Read::Done,
        Outcome::Cancelled => Read::Failed(ERROR_OPERATION_ABORTED),
        Outcome::Broken if disconnect::ended(id) => Read::Failed(disconnect::ERROR_PIPE_NOT_CONNECTED),
        Outcome::Broken => Read::Failed(ERROR_BROKEN_PIPE),
    }
}

/// NtFlushBuffersFile of pipe end `handle`: its status, and the one its
/// status block has (None: left alone). A disconnected client's, refused
/// at once, has none of it: a synchronous end's block is left alone, an
/// overlapped one's cleared (`Nc=c00000b0,55,55` and `c00000b0,0,0`), as
/// one's is whose thread came off the CPU: the call is made again.
pub fn native(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> (u32, Option<u32>) {
    let me = pid(ctx);
    let refused = pipe_end(ctx, handle).is_some_and(|(pipe, side)| disconnect::query_error(pipe, side).is_some());
    let flushed = call(ctx, memory, "FlushFileBuffers", &[u64::from(handle)]);
    if flushed.is_some_and(|f| f.wide.unwrap_or(u64::from(f.value)) != 0) {
        return (0, Some(0));
    }
    let thread = memory.current_thread();
    if ctx.shared.borrow().ipc.writing.contains_key(&(thread, handle)) || turn::is_queued(me, thread) {
        return (0, None);
    }
    let status = match ctx.shared.borrow().last_error {
        ERROR_OPERATION_ABORTED => STATUS_CANCELLED as u32,
        ERROR_BROKEN_PIPE => STATUS_PIPE_BROKEN as u32,
        disconnect::ERROR_PIPE_NOT_CONNECTED => disconnect::STATUS_PIPE_DISCONNECTED as u32,
        code => crate::win32::ntfile::status_of(code),
    };
    let written = match refused {
        true => (!kobj::with(|k| k.is_synchronous(me, handle))).then_some(0),
        false => Some(status),
    };
    (status, written)
}

#[cfg(test)]
#[path = "flush_tests.rs"]
mod tests;
