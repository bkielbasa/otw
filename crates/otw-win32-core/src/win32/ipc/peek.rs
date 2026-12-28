//! PeekNamedPipe and what it asks of NTDLL, NtFsControlFile's
//! FSCTL_PIPE_PEEK (#2491). As measured on Windows (`pipe2490.c peek`,
//! Server 2025 and 2022, x64 and x86 alike), the output buffer is a
//! FILE_PIPE_PEEK_BUFFER: NamedPipeState (3 connected, 4 the other end
//! closed), ReadDataAvailable (all the unread bytes), NumberOfMessages
//! (of a message pipe, its empty ones too, however it is read; a byte
//! pipe's 0), MessageLength (what is left of the first message; a byte
//! pipe's 0), then the data: of a message pipe the first message's, of a
//! byte pipe all there is, as far as it fits.
//!
//! - Refused, first to last: no handle STATUS_INVALID_HANDLE, a file's
//!   STATUS_INVALID_DEVICE_REQUEST, another object's
//!   STATUS_OBJECT_TYPE_MISMATCH, an end without FILE_READ_DATA (a client
//!   that only writes, an anonymous pipe's write end)
//!   STATUS_ACCESS_DENIED: these leave the status block alone. Then, the
//!   status block written and the buffer left alone: a client that was
//!   disconnected STATUS_PIPE_DISCONNECTED; a buffer under 16 bytes, or
//!   none, STATUS_INVALID_PARAMETER; a server end listening or
//!   disconnected STATUS_INVALID_PIPE_STATE; the other end closed and
//!   nothing left to read STATUS_PIPE_BROKEN.
//! - STATUS_BUFFER_OVERFLOW, all written as with success: a buffer of 16
//!   bytes with bytes unread, or a first message that did not fit whole.
//!   A byte pipe's data cut short is STATUS_SUCCESS.
//! - Of an overlapped end the call says STATUS_PENDING, the status block
//!   what came of it, at once; of a synchronous one the status itself.
//! - The event given is set; without one the end's own is, also as it
//!   fails (`file_event`).
//! - What a write gave to a read that waits is not there to peek at.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj::Pipe;
use crate::win32::ntfile::query::{handle_arg, kind_of, may_read_pipe, write_io_status_at, Kind};

const FSCTL_PIPE_PEEK: u32 = 0x0011_400C;
const FILE_PIPE_CONNECTED_STATE: u32 = 3;
const FILE_PIPE_CLOSING_STATE: u32 = 4;
/// The fields before the data.
const FIXED: usize = 16;

const PENDING: u32 = 0x103;
const BUFFER_OVERFLOW: u32 = 0x8000_0005;
const INVALID_PARAMETER: u32 = 0xC000_000D;
const INVALID_DEVICE_REQUEST: u32 = 0xC000_0010;
const ACCESS_DENIED: u32 = 0xC000_0022;
const INVALID_PIPE_STATE: u32 = 0xC000_00AD;
const DISCONNECTED: u32 = 0xC000_00B0;
const BROKEN: u32 = 0xC000_014B;
const INVALID_HANDLE: u32 = 0xC000_0008;

/// What waits at one side of a pipe.
#[derive(Debug, Default, PartialEq, Eq)]
struct Unread {
    /// The other end closed.
    closing: bool,
    available: usize,
    messages: usize,
    /// What is left of the first message.
    first: usize,
    data: Vec<u8>,
}

impl Pipe {
    /// What waits for `side` that no waiting read has been given, with at
    /// most `room` bytes of it; Err: the status a peek fails with.
    fn unread(&mut self, side: usize, room: usize) -> Result<Unread, u32> {
        if self.disconnected {
            return Err(if side == 1 { DISCONNECTED } else { INVALID_PIPE_STATE });
        }
        if quota::listening(self, side) {
            return Err(INVALID_PIPE_STATE);
        }
        let messages = handed::unclaimed_messages(self, side);
        let available = handed::unclaimed(self, side) as usize;
        let closing = self.closed[1 - side];
        if closing && available == 0 && messages.is_empty() {
            return Err(BROKEN);
        }
        let first = messages.front().copied().unwrap_or(0);
        let most = if self.message { first } else { available };
        let start = self.inbound[side].len() - available;
        let data = self.inbound[side].iter().skip(start).take(most.min(room)).copied().collect();
        if available > 0 || !messages.is_empty() {
            impersonate::read(self, side); // (#2210)
        }
        Ok(Unread { closing, available, messages: messages.len(), first, data })
    }
}

/// A client's end opened with `desired`: one that may not both read and
/// write keeps what it may (no note: both), so that a peek of one that
/// only writes, and a read, are ERROR_ACCESS_DENIED.
pub(super) fn keep_access(k: &mut kobj::Kernel, (pid, handle): (u32, u32), desired: u32) {
    use crate::win32::sync::access;
    let granted = access::on_open_file(desired);
    let both = access::FILE_READ_DATA | access::FILE_WRITE_DATA;
    if granted & both != both {
        k.set_file_access(pid, handle, Some(granted));
    }
}

/// PeekNamedPipe(pipe, buffer, size, &read, &available, &left): what is
/// left of a message pipe's first message past what was copied (#1518).
/// The error; no pipe: `not_pipe`'s, the outputs untouched (#1851).
pub(super) fn named(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Result<(), u32> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let handle = arg(0) as u32;
    let Some((pipe, side)) = pipe_end(ctx, handle) else { return Err(not_pipe::error_of(ctx, handle, not_pipe::Ask::Control)) };
    if !may_read_pipe(ctx, handle) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    let peeked = kobj::with(|k| k.pipes.get_mut(&pipe).map_or(Err(BROKEN), |p| Ok((p.message, p.unread(side, arg(2) as u32 as usize)?))));
    // (A server end no client came to, or disconnected: ERROR_BAD_PIPE, its
    // outputs untouched, `pipe1518.c cn-nowait-none-peek`; any mode, #2300.)
    let (message, unread) = peeked.map_err(|status| match status {
        INVALID_PIPE_STATE => ERROR_BAD_PIPE,
        DISCONNECTED => disconnect::ERROR_PIPE_NOT_CONNECTED,
        _ => ERROR_BROKEN_PIPE,
    })?;
    let taken = message::Taken { left: unread.first.saturating_sub(unread.data.len()), bytes: unread.data };
    if arg(1) != 0 {
        let _ = memory.write_bytes_at(arg(1), &taken.bytes);
    }
    let left = message::peek_left(message, &taken);
    for (i, value) in [(3, taken.bytes.len() as u32), (4, unread.available as u32), (5, left)] {
        if arg(i) != 0 {
            let _ = memory.write_u32_at(arg(i), value);
        }
    }
    Ok(())
}

/// NtFsControlFile's FSCTL_PIPE_PEEK (`a`: its ten arguments): its status;
/// None when it is another request.
pub fn fs_control(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<u32> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if arg(5) as u32 != FSCTL_PIPE_PEEK {
        return None;
    }
    let Some(handle) = handle_arg(ctx, arg(0)) else { return Some(INVALID_HANDLE) };
    let (pipe, side) = match kind_of(ctx, handle) {
        Ok(Kind::Pipe { pipe, side, .. }) => (pipe, side),
        Ok(_) => return Some(INVALID_DEVICE_REQUEST),
        Err(status) => return Some(status),
    };
    if !may_read_pipe(ctx, handle) {
        return Some(ACCESS_DENIED);
    }
    // (It waits for a call under way on a synchronous end, as
    // PeekNamedPipe, whose request it is; off the CPU meanwhile it is made
    // again.)
    if turn::gate(ctx, memory, "PeekNamedPipe", handle).is_some() {
        return Some(PENDING);
    }
    let (me, event) = (pid(ctx), arg(1));
    if event != 0 {
        sync::reset_event(&mut ctx.shared.borrow_mut().sync, event as u32);
    }
    let size = arg(9) as u32 as usize;
    let room = size.checked_sub(FIXED).filter(|_| arg(8) != 0);
    let peeked = kobj::with(|k| k.pipes.get_mut(&pipe).map_or(Err(BROKEN), |p| match room {
        None if p.disconnected && side == 1 => Err(DISCONNECTED),
        None => Err(INVALID_PARAMETER),
        Some(room) => Ok((p.message, p.unread(side, room)?)),
    }));
    let (status, written) = match peeked {
        Err(status) => (status, 0),
        Ok((message, unread)) => {
            let count = unread.data.len();
            let state = if unread.closing { FILE_PIPE_CLOSING_STATE } else { FILE_PIPE_CONNECTED_STATE };
            let mut answer: Vec<u8> = [state, unread.available as u32, unread.messages as u32, unread.first as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
            answer.extend(unread.data);
            let _ = memory.write_bytes_at(arg(8), &answer);
            let cut = (room == Some(0) && unread.available > 0) || (message && count < unread.first);
            (if cut { BUFFER_OVERFLOW } else { 0 }, answer.len() as u64)
        }
    };
    write_io_status_at(memory, arg(4), status, written);
    let synchronous = kobj::with(|k| {
        let synchronous = k.is_synchronous(me, handle);
        let skipped = k.pipe_event(me, handle).is_some_and(|e| e.skipped);
        k.set_pipe_event(me, handle, synchronous || (event == 0 && !skipped));
        synchronous
    });
    if event != 0 {
        sync::signal(ctx, event as u32);
    }
    Some(if synchronous { status } else { PENDING })
}

#[cfg(test)]
#[path = "peek_tests.rs"]
mod tests;
