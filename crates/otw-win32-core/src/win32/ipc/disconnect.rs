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
        let mut ended: Vec<u64> = p.stalled.iter().flatten().map(|s| s.id).collect();
        // (What writes handed the client's waiting reads stays theirs,
        // `handed`, #1905.)
        let (bytes, messages, readers, handed) = super::handed::carried(p, 1);
        let remnant = client_open.then(|| Pipe {
            inbound: [std::collections::VecDeque::new(), bytes],
            messages: [std::collections::VecDeque::new(), messages],
            readers: [Vec::new(), readers],
            handed: [0, handed],
            name: p.name.clone(),
            handles: [0, p.handles[1]],
            connected: true,
            closed: [true, false],
            ports: [None, p.ports[1]],
            message: p.message,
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
        for side in 0..2 {
            p.readers[side].clear();
            p.handed[side] = 0;
            p.inbound[side].clear();
            p.messages[side].clear();
            p.stalled[side].clear();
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
/// (GetNamedPipeHandleState, GetNamedPipeInfo, PeekNamedPipe,
/// FlushFileBuffers) fails with: a disconnected client's 233, a
/// disconnected server end's peek 230.
pub(super) fn query_error(pipe: u64, side: usize, peek: bool) -> Option<u32> {
    kobj::with(|k| {
        let p = k.pipes.get(&pipe)?;
        if !p.disconnected {
            return None;
        }
        match (side, peek) {
            (1, _) => Some(ERROR_PIPE_NOT_CONNECTED),
            (_, true) => Some(ERROR_BAD_PIPE),
            _ => None,
        }
    })
}

/// FlushFileBuffers of `handle`: 233 for a disconnected client's end.
pub fn flush_error(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let (pipe, side) = pipe_end(ctx, handle)?;
    query_error(pipe, side, false)
}

#[cfg(test)]
#[path = "disconnect_tests.rs"]
mod tests;
