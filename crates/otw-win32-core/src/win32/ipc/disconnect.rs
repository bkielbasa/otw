//! DisconnectNamedPipe (#1571). As measured on Windows (`pipe1518.c`
//! round d1571, Server 2025 and 2022, x64 and x86 alike):
//!
//! - Of a server end with its client still open: TRUE. What either side
//!   had not read goes. The client's handle is dead for good: ReadFile,
//!   WriteFile, PeekNamedPipe, FlushFileBuffers, GetNamedPipeHandleState
//!   and GetNamedPipeInfo of it ERROR_PIPE_NOT_CONNECTED (233), also after
//!   a new client connected; a client blocked in a read or a write is woken
//!   with 233 and 0 bytes; its pending overlapped reads and writes end with
//!   STATUS_PIPE_DISCONNECTED (GetOverlappedResult 233). Closing it is
//!   TRUE and leaves the new connection alone.
//! - The server end is then disconnected, not listening: its ReadFile and
//!   WriteFile 233, PeekNamedPipe ERROR_BAD_PIPE (230), FlushFileBuffers
//!   TRUE, DisconnectNamedPipe again 233; its pending overlapped read and
//!   ConnectNamedPipe end with STATUS_PIPE_DISCONNECTED; a client's
//!   CreateFile is ERROR_PIPE_BUSY (231) until ConnectNamedPipe, which
//!   listens (and waits) again; the next client starts with nothing.
//! - Of a server end no client came to: TRUE, and it is disconnected so.
//!   Of an anonymous pipe's read end: TRUE (its write end 233 after it).
//!
//! The client's handles are moved to a pipe of their own (`kobj`'s
//! `move_pipe_end`), marked disconnected, so that the instance takes its
//! next client while the old handles stay dead. What writes handed the
//! client's reads that were waiting goes with them (`handed`, #1905).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj::Pipe;

pub(super) const ERROR_PIPE_NOT_CONNECTED: u32 = 233;
const ERROR_INVALID_FUNCTION: u32 = 1;
pub(super) const STATUS_PIPE_DISCONNECTED: u64 = 0xC000_00B0;

/// The writes waiting for room that a disconnect ended (`quota`): their
/// writers see 233 rather than a broken pipe.
static ENDED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// Whether waiting write `id` was ended by a disconnect (asked once).
pub(super) fn ended(id: u64) -> bool {
    let mut ended = ENDED.lock().unwrap_or_else(|p| p.into_inner());
    let Some(at) = ended.iter().position(|&e| e == id) else { return false };
    ended.swap_remove(at);
    true
}

/// DisconnectNamedPipe of end `side` of `pipe`: Err with the error.
pub(super) fn disconnect(ctx: &ApiContext, memory: &mut dyn GuestMemory, (pipe, side): (u64, usize)) -> Result<(), u32> {
    // (What was done before it ends as it was, #2495.)
    poll(ctx, memory);
    let done = kobj::with(|k| {
        let p = k.pipes.get_mut(&pipe).ok_or(ERROR_INVALID_HANDLE)?;
        if p.disconnected {
            return Err(ERROR_PIPE_NOT_CONNECTED);
        }
        // A client end still connected, of a named pipe or an anonymous
        // one's write end: ERROR_INVALID_FUNCTION, nothing changes
        // (`pipe1582.c` `byte-client-disconnect`, `anon-write-end-first-
        // disconnect`, #1582; once the server end disconnected, 233 above).
        if side != 0 {
            return Err(ERROR_INVALID_FUNCTION);
        }
        let client_open = !p.closed[1] && p.handles[1] > 0;
        // (Writes and flushes that wait, #2492.)
        let mut ended: Vec<u64> = p.stalled.iter().flatten().map(|s| s.id).chain(p.flushes.iter().flatten().map(|f| f.id)).collect();
        // (What writes gave to reads that waited stays theirs, `handed`,
        // #1905: the client's go with its handles, the server's stay.)
        let readers = super::handed::done(p, 1);
        let remnant = client_open.then(|| Pipe {
            readers: [Vec::new(), readers],
            name: p.name.clone(),
            handles: [0, p.handles[1]],
            connected: true,
            closed: [true, false],
            ports: [None, p.ports[1]],
            message: p.message,
            reject_remote: p.reject_remote,
            mode: [0, p.mode[1]],
            sizes: p.sizes,
            max_instances: p.max_instances,
            disconnected: true,
            shown: p.shown.clone(),
            pids: p.pids,
            event: [Default::default(), p.event[1]],
            ..Pipe::default()
        });
        p.connected = false;
        p.disconnected = true;
        // No client from now on (`api1884.c` `npid-cpid
        // server-disconnected`: ERROR_NOT_FOUND).
        p.pids[1] = 0;
        p.client = Default::default(); // (`impersonate`, #2210)
        p.handles[1] = 0;
        p.closed[1] = false;
        p.mode[1] = 0;
        p.ports[1] = None;
        p.readers[0] = super::handed::done(p, 0);
        for side in 0..2 {
            p.inbound[side].clear();
            p.messages[side].clear();
            p.stalled[side].clear();
            p.flushes[side].clear();
            p.written[side] = None;
        }
        if let Some(remnant) = remnant {
            let name = remnant.name.clone();
            let id = k.new_pipe(&name);
            k.pipes.insert(id, remnant);
            k.move_pipe_end(pipe, 1, id);
        }
        ENDED.lock().unwrap_or_else(|p| p.into_inner()).append(&mut ended);
        Ok(true)
    })?;
    if done {
        // This process's own reads and connects under way on the server
        // end end now (a client's, wherever it is, when its process looks).
        finish_pending(ctx, memory, pipe);
        kobj::notify();
    }
    Ok(())
}

/// The overlapped reads and connects of this process on server end
/// `pipe` end with STATUS_PIPE_DISCONNECTED.
fn finish_pending(ctx: &ApiContext, memory: &mut dyn GuestMemory, pipe: u64) {
    let pending = std::mem::take(&mut ctx.shared.borrow_mut().ipc.pending);
    let (ended, mut keep): (Vec<Pending>, Vec<Pending>) =
        pending.into_iter().partition(|op| !matches!(op.op, Op::Write { .. }) && pipe_end(ctx, op.handle).is_some_and(|(p, side)| p == pipe && side == 0));
    {
        // (Operations begun meanwhile come after, as in `poll`.)
        let mut shared = ctx.shared.borrow_mut();
        keep.append(&mut shared.ipc.pending);
        shared.ipc.pending = keep;
    }
    for op in ended {
        complete(ctx, memory, op.handle, op.overlapped, STATUS_PIPE_DISCONNECTED, 0, false);
    }
}

/// ConnectNamedPipe of a disconnected server end: it listens again.
pub(super) fn listen(pipe: u64) {
    let listens = kobj::with(|k| k.pipes.get_mut(&pipe).is_some_and(|p| std::mem::replace(&mut p.disconnected, false)));
    if listens {
        // (A WaitNamedPipe of its name ends, #1577.)
        kobj::notify();
    }
}

/// What a call of end `side` of `pipe` that only asks about it
/// (GetNamedPipeHandleState, GetNamedPipeInfo, FlushFileBuffers) fails
/// with: a disconnected client's 233 (a peek's: `peek`).
pub(super) fn query_error(pipe: u64, side: usize) -> Option<u32> {
    let dead = side == 1 && kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.disconnected));
    dead.then_some(ERROR_PIPE_NOT_CONNECTED)
}

/// SetNamedPipeHandleState's `mode` for end `side` of `pipe`, or its
/// error: a mode the pipe cannot have, a disconnected client's end, and
/// PIPE_NOWAIT while a read of the end waits (`pipe2495.c err`, #2495).
pub(super) fn set_mode(pipe: u64, side: usize, mode: u32) -> Result<(), u32> {
    let dead = query_error(pipe, side);
    kobj::with(|k| {
        let Some(p) = k.pipes.get_mut(&pipe) else { return Ok(()) };
        if mode & !(message::PIPE_NOWAIT | message::PIPE_READMODE_MESSAGE) != 0 || (!p.message && mode & message::PIPE_READMODE_MESSAGE != 0) {
            return Err(ERROR_INVALID_PARAMETER);
        }
        if let Some(code) = dead {
            return Err(code);
        }
        if mode & message::PIPE_NOWAIT != 0 && p.readers[side].iter().any(|r| r.got.is_none()) {
            return Err(ERROR_PIPE_BUSY);
        }
        p.mode[side] = mode;
        Ok(())
    })
}

#[cfg(test)]
#[path = "disconnect_tests.rs"]
mod tests;
