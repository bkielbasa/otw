//! Writes larger than the room in their reader's buffer (#1542). As
//! measured on Windows (`scripts/windows-oracle/pipe1518.c`, round q1542),
//! named and anonymous pipes alike, in wait mode:
//!
//! - A write goes into the pipe whole at once (a peek counts all of it, a
//!   read takes all of it in one piece, 100000 bytes of a 4096-byte
//!   pipe); it is done, and WriteFile returns, once no more of what waits
//!   for the reader up to its end is unread than the reader's buffer
//!   holds: CreatePipe(0)'s 4096 bytes take a write of 4096 at once and
//!   hold one of 4097 until a byte of it was read; one of 200 after 4000
//!   that were read of nothing waits for 104 to be read; a pipe of size 0
//!   holds every write but an empty one until all of it was read.
//! - A blocking write made while such a one waits is not in the pipe
//!   until the one before it is done: it waits behind it to go in. An
//!   overlapped one is in the pipe at once, however many wait
//!   (`pipe2436.c ww20-1`, #2436).
//! - What a write gives to reads that wait for it (`handed`) is theirs
//!   and takes no room (`pipe2436.c`, #2436): a write to a pipe of 0
//!   bytes whose read waits is done at once, with all its bytes, when the
//!   reads asked for all of it (a blocking ReadFile on another thread and
//!   an overlapped one alike); when they asked for less (4 of 10), it
//!   waits for the rest to be read, unless the rest fits (a pipe of 16).
//! - PIPE_NOWAIT: a write that does not fit writes nothing (TRUE, 0
//!   bytes); with reads waiting, a byte pipe's writes what they asked for
//!   and, if it fits, the rest (4 of 10 into a pipe of 0, all 10 into
//!   one of 16, 4 of 30); a message goes whole or not at all.
//! - Cancelled (CancelIoEx, CancelSynchronousIo, its thread or process
//!   ending) before it was done, what of it is unread goes and WriteFile
//!   says ERROR_OPERATION_ABORTED and 0 bytes, however much was read.
//! - The reader closing ends it: ERROR_BROKEN_PIPE and 0 bytes (its
//!   OVERLAPPED's status STATUS_PIPE_BROKEN). The writer's own handle
//!   closing does not: its bytes are still read.
//! - Overlapped: ERROR_IO_PENDING (its count 0, its status STATUS_PENDING),
//!   then done as above with all its bytes counted, its event set and a
//!   packet for its port; cancelled, STATUS_CANCELLED and a packet of 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj::{Pipe, Stalled};

pub(super) const ERROR_PIPE_LISTENING: u32 = 536;

/// How a waiting write stands.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Outcome {
    Done,
    Cancelled,
    /// Its reader closed (or the pipe is gone).
    Broken,
}

/// How long a blocking write of a thread that cannot come off the CPU
/// waits for a change before it looks again on its own: what a pipe read
/// waits (`pipe_read`). The read that makes room moves the change count
/// at once; in the tests the fallback is long, so that a write found by
/// it rather than woken fails them.
pub(super) const FALLBACK: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 10_000 } else { 50 });

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The next waiting write's (or flush's, `flush`) id.
pub(super) fn next_id() -> u64 {
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Pipe {
    /// What side `to`'s buffer holds: the server's in size for the
    /// server's side, its out size for the client's.
    fn quota(&self, to: usize) -> usize {
        self.sizes[1 - to] as usize
    }

    /// Whether the `ahead` bytes waiting for `to` up to a write's end are
    /// no more than its buffer holds.
    fn held(&self, to: usize, ahead: usize) -> bool {
        ahead <= self.quota(to)
    }

    /// Whether a write into `to` that is in the pipe is done.
    pub fn stall_done(&self, to: usize, s: &Stalled) -> bool {
        s.queued.is_none() && !s.cancelled && self.held(to, s.ahead)
    }

    /// Whether write `id` into `to` waits no more (done, cancelled, its
    /// reader gone): a look that leaves it for `outcome`.
    pub fn settled(&self, to: usize, id: u64) -> bool {
        self.closed[to] || self.stalled[to].iter().find(|s| s.id == id).is_none_or(|s| s.cancelled || self.stall_done(to, s))
    }

    /// A write into `to`: in the pipe, unless a blocking one waits before
    /// a blocking one (overlapped writes all go in at once, `pipe2436.c
    /// ww20-1`: 21 bytes to peek at of a pipe of 16). None when it is done
    /// at once; else what to ask after it by.
    pub fn write_into(&mut self, to: usize, bytes: &[u8], mut stalled: Stalled) -> Option<u64> {
        let behind = stalled.blocking && self.stalled[to].iter().any(|s| s.blocking && !s.cancelled && !self.stall_done(to, s));
        stalled.len = bytes.len();
        if behind {
            stalled.queued = Some(bytes.to_vec());
        } else {
            self.push(to, bytes);
            stalled.ahead = self.inbound[to].len();
            // (A write of no bytes is done at once, behind writes that
            // wait too: `pipe2436.c wz20-0`.)
            if self.held(to, stalled.ahead) || bytes.is_empty() {
                return None;
            }
        }
        stalled.id = next_id();
        let id = stalled.id;
        self.stalled[to].push_back(stalled);
        Some(id)
    }

    /// `n` bytes were read from side `side`: the waiting writes are
    /// nearer their end, and those behind one now done go in.
    pub fn consumed(&mut self, side: usize, n: usize) {
        if self.stalled[side].is_empty() {
            return;
        }
        for s in self.stalled[side].iter_mut().filter(|s| s.queued.is_none()) {
            s.ahead = s.ahead.saturating_sub(n);
        }
        self.admit(side);
        // The writers of those now done are woken by this read, not found
        // by a nap of theirs.
        let room = self.quota(side);
        for s in self.stalled[side].iter_mut() {
            if !s.woken && !s.cancelled && s.queued.is_none() && s.ahead <= room {
                s.woken = true;
                if !self.wake.contains(&s.pid) {
                    self.wake.push(s.pid);
                }
            }
        }
    }

    /// The writes waiting to go into `to` whose turn it is.
    fn admit(&mut self, to: usize) {
        loop {
            let Some(at) = self.stalled[to].iter().position(|s| s.queued.is_some() && !s.cancelled) else { return };
            if self.stalled[to].iter().take(at).any(|s| !s.cancelled && !self.stall_done(to, s)) {
                return;
            }
            let bytes = self.stalled[to][at].queued.take().unwrap_or_default();
            self.push(to, &bytes);
            self.stalled[to][at].ahead = self.inbound[to].len();
        }
    }

    /// How write `id` into `to` stands; once it is no longer waiting, it
    /// is forgotten.
    pub fn outcome(&mut self, to: usize, id: u64) -> Option<Outcome> {
        let Some(at) = self.stalled[to].iter().position(|s| s.id == id) else {
            return Some(Outcome::Broken);
        };
        let outcome = if self.stalled[to][at].cancelled {
            Outcome::Cancelled
        } else if self.stall_done(to, &self.stalled[to][at]) {
            Outcome::Done
        } else if self.closed[to] {
            Outcome::Broken
        } else {
            return None;
        };
        self.stalled[to].remove(at);
        Some(outcome)
    }

    /// Cancel the waiting writes into `to` that `which` picks: what of
    /// each is unread goes. Whether any was.
    pub fn cancel_writes(&mut self, to: usize, which: impl Fn(&Stalled) -> bool) -> bool {
        let mut any = false;
        let mut at = 0;
        while at < self.stalled[to].len() {
            let s = &self.stalled[to][at];
            if !s.cancelled && !self.stall_done(to, s) && which(s) {
                self.take_back(to, at);
                self.stalled[to][at].cancelled = true;
                any = true;
            }
            at += 1;
        }
        if any {
            self.admit(to);
        }
        any
    }

    /// Process `pid` ended: its writes waiting are cancelled and forgotten,
    /// its reads too (what is written later is another reader's).
    pub fn process_gone(&mut self, pid: u32) {
        for to in 0..2 {
            self.flushes[to].retain(|f| f.pid != pid);
            self.readers[to].retain(|r| r.pid != pid);
            if self.stalled[to].iter().any(|s| s.pid == pid) {
                self.cancel_writes(to, |s| s.pid == pid);
                self.stalled[to].retain(|s| s.pid != pid);
                self.admit(to);
            }
        }
    }

    /// Take the unread bytes of waiting write `at` into `to` out of the
    /// pipe (and its message, of a message pipe); those after it are
    /// nearer the reader.
    fn take_back(&mut self, to: usize, at: usize) {
        let s = &self.stalled[to][at];
        if s.queued.is_some() {
            self.stalled[to][at].queued = None;
            return;
        }
        let (end, unread) = (s.ahead, s.len.min(s.ahead));
        let start = end - unread;
        self.inbound[to].drain(start..end);
        if self.message {
            let mut sum = 0;
            let mut found = None;
            for (i, &len) in self.messages[to].iter().enumerate() {
                sum += len;
                if sum == end && len == unread {
                    found = Some(i);
                }
            }
            if let Some(i) = found {
                self.messages[to].remove(i);
            }
        }
        self.flush_taken_back(to, end, unread); // (#2492)
        for later in self.stalled[to].iter_mut().skip(at + 1).filter(|s| s.queued.is_none()) {
            later.ahead = later.ahead.saturating_sub(unread);
        }
    }
}

/// What a write into a pipe did at once ([`put`]).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Put {
    /// Done: its bytes (0: a PIPE_NOWAIT one with no room).
    Done(usize),
    /// In the pipe (or waiting to go in), not yet done: what to ask after
    /// it by ([`look`]).
    Waits(u64),
}

/// A write of `bytes` from pipe end `side` of `pipe` into the other side,
/// as WriteFile and NtWriteFile make it (`stalled`: who makes it). The
/// reader is woken. Every write OTW makes into a pipe goes through here:
/// WriteFile's, the C runtime's and a pseudo console's (#1581).
pub(super) fn put((pipe, side): (u64, usize), bytes: &[u8], stalled: Stalled) -> Result<Put, u32> {
    let to = 1 - side;
    let put = kobj::with(|k| {
        let Some(p) = k.pipes.get_mut(&pipe) else { return Err(ERROR_NO_DATA) };
        if p.disconnected {
            return Err(disconnect::ERROR_PIPE_NOT_CONNECTED);
        }
        if p.closed[to] {
            return Err(ERROR_NO_DATA);
        }
        // A server end no client has come to: ERROR_PIPE_LISTENING
        // (`pipe1518.c cn-nowait-none-write`, #1543), in wait mode too:
        // nothing is kept for a client to come (`hang2300.c`, #2300).
        if listening(p, side) {
            return Err(ERROR_PIPE_LISTENING);
        }
        // PIPE_NOWAIT: the reads that wait have what they asked for of
        // it; the rest goes in whole if it fits and is dropped if not,
        // WriteFile counting what went (`pipe2436.c nowait`: 10 bytes to
        // a waiting read of 4, 4 written of a pipe of 0, 10 of one of 16);
        // a message goes whole or not at all (0 written, the read waits on).
        let mut bytes = bytes;
        if p.mode[side] & message::PIPE_NOWAIT != 0 {
            let wanted = handed::wanted(p, to, bytes.len());
            if !p.fits(to, bytes.len() - wanted) {
                if wanted == 0 || p.message {
                    // (Reads of no bytes that wait are done all the same.)
                    if !p.message {
                        handed::hand_none(p, to);
                    }
                    return Ok(Put::Done(0));
                }
                bytes = &bytes[..wanted];
            }
        }
        if !p.waiting(to) {
            p.written[to] = Some(std::time::Instant::now());
        }
        let put = p.write_into(to, bytes, stalled).map_or(Put::Done(bytes.len()), Put::Waits);
        if !p.waiting(to) {
            p.written[to] = None; // (All of it a waiting read's already.)
        }
        Ok(put)
    })?;
    kobj::notify_pipe(pipe, to);
    // (A pseudoconsole reads its input as it comes, #2230.)
    crate::win32::dlls::registry::console().pipe_written(pipe, to);
    Ok(put)
}

/// How write `id` into side `to` of `pipe` stands: None while it waits;
/// then done, or its error.
pub(super) fn look(pipe: u64, to: usize, id: u64) -> Option<Result<(), u32>> {
    let outcome = kobj::with(|k| k.pipes.get_mut(&pipe).map_or(Some(Outcome::Broken), |p| p.outcome(to, id)))?;
    Some(match outcome {
        Outcome::Done => Ok(()),
        Outcome::Cancelled => Err(ERROR_OPERATION_ABORTED),
        // (Ended by a DisconnectNamedPipe, #1571.)
        Outcome::Broken if disconnect::ended(id) => Err(disconnect::ERROR_PIPE_NOT_CONNECTED),
        Outcome::Broken => Err(ERROR_BROKEN_PIPE),
    })
}

/// Blocking write `id` into side `to` of `pipe` waits in its call, its
/// thread not off the CPU: for the change the read that makes room makes
/// (after `generation`), what other processes ask of this one served
/// first (#1528). False when its process ends, or the call gives way:
/// what of it is unread goes.
pub(super) fn wait_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, (pipe, to): (u64, usize), id: u64, generation: u64, timeout: std::time::Duration) -> bool {
    if !sync::ending(ctx, memory) {
        crate::win32::remote::serve(ctx, memory);
        crate::kernel::lock::unlocked(|| kobj::wait_change(generation, timeout));
        if !sync::ending(ctx, memory) {
            return true;
        }
    }
    cancel_write(pipe, to, id);
    false
}

/// WriteFile of pipe end `handle` (`end`) from `buffer` (address, size),
/// its count at `done`, its OVERLAPPED at `overlapped`. A blocking one
/// that comes off the CPU to wait is made again: its bytes are not
/// written twice (`State::writing`).
/// `buffer` and `done` are whole addresses (#1919), and so is
/// `overlapped` (#1961).
pub(super) fn write_end(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, (pipe, side): (u64, usize), (buffer, len): (u64, u32), done: u64, overlapped: u64) -> Read {
    let to = 1 - side;
    let thread = memory.current_thread();
    let again = if overlapped == 0 { ctx.shared.borrow().ipc.writing.get(&(thread, handle)).copied() } else { None };
    let id = match again {
        Some(id) => id,
        None => {
            let bytes = memory.read_bytes_at(buffer, len as usize).unwrap_or_default();
            let me = pid(ctx);
            let stalled = Stalled { pid: me, thread, handle, blocking: overlapped == 0, ..Stalled::default() };
            match put((pipe, side), &bytes, stalled) {
                Err(code) => return Read::Failed(code),
                Ok(Put::Done(written)) => {
                    if done != 0 {
                        let _ = memory.write_u32_at(done, written as u32);
                    }
                    complete(ctx, memory, handle, overlapped, STATUS_SUCCESS, written as u32, true);
                    return Read::Done;
                }
                Ok(Put::Waits(id)) => {
                    if overlapped != 0 {
                        let (internal, _, _) = overlapped_fields(memory, overlapped);
                        let _ = memory.write_ptr_at(internal, STATUS_PENDING);
                        ctx.shared.borrow_mut().ipc.pending.push(Pending { handle, overlapped, op: Op::Write { pipe, to, id, len } });
                        return Read::Failed(ERROR_IO_PENDING);
                    }
                    ctx.shared.borrow_mut().ipc.writing.insert((thread, handle), id);
                    turn::hold(ctx, memory, handle, true); // (#1578)
                    id
                }
            }
        }
    };
    loop {
        // (Taken before the look: a read after it moves it, and the wait
        // below ends at once.)
        let generation = kobj::generation();
        let failed = match look(pipe, to, id) {
            Some(outcome) => outcome.err(),
            None => {
                // Off the CPU until the read that makes room wakes the
                // process (`kobj::wake_writers`, a change), not every
                // 5 ms (#2231); `woken::FALLBACK_MS` at most if that wake
                // is missed, as a pipe read's.
                if woken::off_cpu(ctx, memory, woken::Until::Change { since: generation }, woken::FALLBACK_MS) {
                    return Read::Again;
                }
                // (A thread that cannot come off: it waits in the call,
                // the other threads of its process running meanwhile:
                // the read it waits for may be one of theirs, #2436.)
                let settled = || kobj::with(|k| k.pipes.get(&pipe).is_none_or(|p| p.settled(to, id)));
                if turn::wait_in_place(ctx, memory, None, settled).is_some() {
                    continue;
                }
                cancel_write(pipe, to, id);
                Some(ERROR_OPERATION_ABORTED)
            }
        };
        if ctx.shared.borrow_mut().ipc.writing.remove(&(thread, handle)).is_some() {
            file_event::waited(ctx, handle); // (#2490)
            turn::release(ctx, memory);
        }
        return match failed {
            None => {
                if done != 0 {
                    let _ = memory.write_u32_at(done, len);
                }
                Read::Done
            }
            Some(code) => Read::Failed(code),
        };
    }
}

/// How an overlapped write waiting stands (`poll`): its status, once it
/// is no longer waiting.
pub(super) fn written(pipe: u64, to: usize, id: u64) -> Option<u64> {
    let outcome = kobj::with(|k| k.pipes.get_mut(&pipe).map_or(Some(Outcome::Broken), |p| p.outcome(to, id)))?;
    Some(match outcome {
        Outcome::Done => STATUS_SUCCESS,
        Outcome::Cancelled => STATUS_CANCELLED,
        Outcome::Broken if disconnect::ended(id) => disconnect::STATUS_PIPE_DISCONNECTED,
        Outcome::Broken => STATUS_PIPE_BROKEN,
    })
}

/// Cancel overlapped write `id` into `to` (CancelIo, CancelIoEx): what of
/// it is unread goes.
pub(super) fn cancel_write(pipe: u64, to: usize, id: u64) {
    let flushing = kobj::with(|k| {
        k.pipes.get_mut(&pipe).is_some_and(|p| {
            p.cancel_writes(to, |s| s.id == id);
            p.outcome(to, id);
            !p.flushes[to].is_empty()
        })
    });
    // (A flush that waited for it looks again, #2492.)
    if flushing {
        kobj::notify();
    }
}

/// Cancel this process's blocking writes waiting, on `handle`
/// (CancelIoEx with no OVERLAPPED, as measured: `pipe1518.c
/// q-anon-cancelioex`) or of `thread` (CancelSynchronousIo,
/// `q-anon-cancel`): their threads see ERROR_OPERATION_ABORTED. Whether
/// any was.
pub fn cancel_blocking(ctx: &ApiContext, handle: Option<u32>, thread: Option<u32>) -> bool {
    let me = pid(ctx);
    // (CancelIoEx through any handle to the end the write was made at,
    // #1604: its writes wait in the other side's.)
    let end = handle.and_then(|h| pipe_end(ctx, h));
    // (CancelSynchronousIo leaves a write still behind another, out of
    // the pipe: it waits for its turn, in no I/O yet, `k-write-write-csi`.)
    let any = kobj::with(|k| {
        // (Nor one through a handle opened with FILE_FLAG_OVERLAPPED:
        // `cancel`'s `overlapped`, #2490.)
        let in_io: Vec<u32> = match thread {
            Some(thread) => k.pipes.values().flat_map(|p| p.stalled.iter().flatten()).filter(|s| s.pid == me && s.thread == thread && k.is_synchronous(me, s.handle)).map(|s| s.handle).collect(),
            None => Vec::new(),
        };
        let which = |s: &Stalled| s.blocking && s.pid == me && thread.is_none_or(|t| t == s.thread && s.queued.is_none() && in_io.contains(&s.handle));
        k.pipes.iter_mut().fold(false, |any, (&id, p)| {
            let which = &which;
            let at = |to: usize| move |s: &Stalled| which(s) && handle.is_none_or(|h| h == s.handle || end == Some((id, 1 - to)));
            let any = p.cancel_writes(0, at(0)) | p.cancel_writes(1, at(1)) | any;
            // (A flush that waits, of an overlapped handle by thread too,
            // #2492.)
            (0..2).fold(any, |any, to| {
                p.cancel_flushes(to, |f| f.pid == me && thread.is_none_or(|t| t == f.thread) && handle.is_none_or(|h| h == f.handle || end == Some((id, 1 - to)))) | any
            })
        })
    });
    if any {
        kobj::notify();
    }
    any
}

/// Whether `side` of `p` is a named pipe's server end no client has come
/// to (ConnectNamedPipe, a PIPE_NOWAIT read or write: ERROR_PIPE_LISTENING).
pub fn listening(p: &Pipe, side: usize) -> bool {
    side == 0 && !p.name.is_empty() && !p.connected && !p.disconnected
}

/// ConnectNamedPipe's answer before it waits, as measured (`pipe1518.c
/// cn-*`, #1543): a client there, ERROR_PIPE_CONNECTED; one that came and
/// closed, ERROR_NO_DATA until DisconnectNamedPipe (wait mode too); none,
/// in PIPE_NOWAIT, ERROR_PIPE_LISTENING at once (overlapped too, its
/// status left pending, its event unset). None: it waits.
pub fn connect_now(pipe: u64, side: usize) -> Option<u32> {
    kobj::with(|k| {
        let p = k.pipes.get(&pipe)?;
        if p.connected {
            return Some(if p.closed[1] { ERROR_NO_DATA } else { ERROR_PIPE_CONNECTED });
        }
        (p.mode[side] & message::PIPE_NOWAIT != 0).then_some(ERROR_PIPE_LISTENING)
    })
}

#[cfg(test)]
#[path = "quota_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "quota2436_tests.rs"]
mod tests2436;
