//! How an overlapped operation on a pipe ends, and on whose account
//! (#2495). As measured on Windows (`scripts/windows-oracle/pipe2495.c
//! port` and `rw`, Server 2025 and 2022, x64 and x86 alike;
//! `testdata/pipe2495-port-windows.txt`):
//!
//! - An operation is its open end's, not its handle's: with a duplicate of
//!   the handle still open, closing the one the read, write or connect was
//!   started with changes nothing, and it ends as ever; CancelIo and
//!   CancelIoEx through the duplicate cancel it.
//! - Closing the last one ends a read and a connect with ERROR_BROKEN_PIPE.
//!   A write that waits for room goes on, its bytes there to read
//!   (`pipe1518.c q-ovw-*`, #1542), but not on an end bound to a port: that
//!   one is cancelled, and what of it was unread goes.
//! - Its packet gives the error of its status: ERROR_PIPE_NOT_CONNECTED for
//!   one a disconnect ended, not ERROR_BROKEN_PIPE.
//! - An overlapped TransactNamedPipe that cannot be (ERROR_PIPE_BUSY with
//!   something unread, an empty message too; ERROR_BAD_PIPE once the other
//!   end closed) answers ERROR_IO_PENDING; the error is its
//!   OVERLAPPED's, and its packet's ([`refused`]).
//!
//! Not as on Windows: there the OVERLAPPED of an operation that pended on
//! an end bound to a port, and that has no event, stays as it was
//! (STATUS_PENDING) until its packet is taken; here it is written as the
//! operation ends.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const STATUS_PIPE_BUSY: u64 = 0xC000_00AE;
const STATUS_INVALID_PIPE_STATE: u64 = 0xC000_00AD;

/// The error of an operation on a pipe that ended with `status`.
pub(super) fn error_of(status: u64) -> u32 {
    match status {
        disconnect::STATUS_PIPE_DISCONNECTED => disconnect::ERROR_PIPE_NOT_CONNECTED,
        STATUS_PIPE_BUSY => ERROR_PIPE_BUSY,
        STATUS_INVALID_PIPE_STATE => ERROR_BAD_PIPE,
        _ => ERROR_BROKEN_PIPE,
    }
}

/// Why a TransactNamedPipe on end `side` of `p` cannot be: disconnected
/// under a client, not read as messages, the other end closed, or
/// something of it unread.
pub(super) fn no_transaction(p: Option<&kobj::Pipe>, side: usize) -> Option<u32> {
    let Some(p) = p else { return Some(ERROR_BAD_PIPE) };
    if p.disconnected && side == 1 {
        return Some(disconnect::ERROR_PIPE_NOT_CONNECTED);
    }
    let messages = p.message && p.mode[side] & message::PIPE_READMODE_MESSAGE != 0;
    if !messages || p.disconnected || p.closed[1 - side] {
        return Some(ERROR_BAD_PIPE);
    }
    p.waiting(side).then_some(ERROR_PIPE_BUSY)
}

/// A TransactNamedPipe on `handle` that cannot be, for `code`.
pub(super) fn refused(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: u64, code: u32) -> Read {
    if overlapped == 0 {
        return Read::Failed(code);
    }
    start(ctx, memory, overlapped);
    let status = match code {
        ERROR_PIPE_BUSY => STATUS_PIPE_BUSY,
        disconnect::ERROR_PIPE_NOT_CONNECTED => disconnect::STATUS_PIPE_DISCONNECTED,
        _ => STATUS_INVALID_PIPE_STATE,
    };
    complete(ctx, memory, handle, overlapped, status, 0, false);
    Read::Failed(ERROR_IO_PENDING)
}

/// Whether `a` and `b` are handles of one open pipe end.
pub(super) fn same(ctx: &ApiContext, a: u32, b: u32) -> bool {
    a == b || pipe_end(ctx, a).is_some_and(|end| pipe_end(ctx, b) == Some(end))
}

/// `handle` is being closed: the operations started with it are another
/// handle's of the same end, if this process has one (whether it has).
pub(super) fn passed_on(ctx: &ApiContext, handle: u32) -> bool {
    let Some(end) = pipe_end(ctx, handle) else { return false };
    let me = pid(ctx);
    let other = kobj::with(|k| {
        let ours = |&h: &u32| h != handle && matches!(k.get(me, h), Some(Object::PipeEnd { pipe, side }) if (*pipe, *side) == end);
        k.handles_of(me).into_iter().find(ours)
    });
    let Some(other) = other else { return false };
    for op in ctx.shared.borrow_mut().ipc.pending.iter_mut().filter(|op| op.handle == handle) {
        op.handle = other;
    }
    true
}

/// Whether the write `op` goes on though the last handle of its end is
/// being closed.
pub(super) fn outlives(ctx: &ApiContext, op: &Op, handle: u32) -> bool {
    matches!(op, Op::Write { .. }) && kobj::with(|k| k.binding(pid(ctx), handle)).is_none()
}
