//! A pipe handle as a wait object (#2490): WaitForSingleObject of it waits
//! on its open end's own event (the file object's, the same through every
//! duplicate), a manual-reset one no wait takes. As measured on Windows
//! (`pipe2490.c wait`, Server 2025 and 2022, x64 and x86 alike):
//!
//! - An end opened without FILE_FLAG_OVERLAPPED (an anonymous pipe's too)
//!   starts set, one opened with it unset.
//! - ReadFile, WriteFile, TransactNamedPipe, ConnectNamedPipe,
//!   PeekNamedPipe, FlushFileBuffers, DisconnectNamedPipe and
//!   NtFsControlFile unset it as they start. One that fails at once (a
//!   broken pipe, ERROR_PIPE_CONNECTED) leaves it unset.
//! - It is set as an operation ends that was done at once or waited,
//!   however it ended (its data, a cancel, the other end closing, a
//!   disconnect): of a synchronous end always; of an overlapped one when
//!   the call gave no event (one that did has its event set and leaves
//!   the end's alone), save an end bound to a completion port, whose I/O
//!   sets it only where no packet comes
//!   (FILE_SKIP_COMPLETION_PORT_ON_SUCCESS), and never with
//!   FILE_SKIP_SET_EVENT_ON_HANDLE. Any one of two operations under way
//!   sets it.
//! - PeekNamedPipe, FlushFileBuffers and DisconnectNamedPipe wait on an
//!   event of their own: an overlapped end is left unset.
//! - GetNamedPipeInfo, GetNamedPipeHandleState, SetNamedPipeHandleState
//!   and NtQueryInformationFile leave it set, whatever is under way.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// An overlapped operation starts: as on Windows, its event is unset
/// first. Qt's pipe reader reads at once what is there (the event set),
/// then starts a read that waits; left set, the event woke the reader's
/// thread-pool wait at once, GetOverlappedResult said ERROR_IO_INCOMPLETE,
/// and Qt took the pipe for broken: NotepadNext's single-instance server
/// hung up on the second copy after its first frame (#35).
pub(super) fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u64) {
    if overlapped == 0 {
        return;
    }
    let (internal, _, event_at) = overlapped_fields(memory, overlapped);
    // Its status is STATUS_PENDING from the start: a call that fails at
    // once (a broken pipe, ERROR_PIPE_CONNECTED) leaves it so
    // (`eof1191.c share1258`, #1258).
    let _ = memory.write_ptr_at(internal, STATUS_PENDING);
    let event = memory.read_ptr_at(event_at).unwrap_or(0) as u32 & !1;
    if event != 0 {
        sync::reset_event(&mut ctx.shared.borrow_mut().sync, event);
    }
}

/// Finish an overlapped operation: its status and byte count, its event
/// (or its end's own), and a packet for the handle's completion port.
/// On an end bound to an open port of this process, the OVERLAPPED of an
/// operation that pended and has no event stays STATUS_PENDING until its
/// packet is taken (`pipe2495.c port`, #2611).
pub(super) fn complete(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: u64, status: u64, bytes: u32, at_once: bool) {
    if overlapped == 0 {
        return;
    }
    let (internal, high, event_at) = overlapped_fields(memory, overlapped);
    let event = memory.read_ptr_at(event_at).unwrap_or(0);
    // The open end's port, whichever handle did it (a duplicate, one a
    // child inherited: `eof1191.c share1258`, #1258); none for an event
    // handle with its low bit set, nor with
    // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS for one done in the call.
    let me = pid(ctx);
    let binding = (event & 1 == 0)
        .then(|| kobj::with(|k| k.binding(me, handle)))
        .flatten()
        .filter(|&(_, skip)| !(at_once && status == STATUS_SUCCESS && skip));
    let defer = !at_once
        && event == 0
        && binding.is_some_and(|((owner, port, _), _)| owner == me && crate::win32::kernel32::is_open_port(ctx, port));
    if !defer {
        let _ = memory.write_ptr_at(internal, status);
        let _ = memory.write_ptr_at(high, bytes as u64);
    }
    let has_event = (event as u32) & !1 != 0;
    ended(ctx, handle, has_event, at_once && status == STATUS_SUCCESS);
    if has_event {
        sync::signal(ctx, (event as u32) & !1);
    }
    let Some(((owner, port, key), _)) = binding else {
        return;
    };
    if at_once {
        poll(ctx, memory);
    }
    if owner == me {
        crate::win32::kernel32::post_pipe_packet(ctx, memory, port, bytes, key, overlapped, defer.then_some((status, bytes)));
    } else {
        kobj::with(|k| k.post_packet(owner, (port, bytes, key, overlapped)));
    }
}

/// An operation on the pipe end `handle` ended, which gave an event
/// (`event`) or not; `at_once`: done in the call, with success. (No pipe
/// end's handle, one closed meanwhile: nothing.)
pub(super) fn ended(ctx: &ApiContext, handle: u32, event: bool, at_once: bool) {
    let me = pid(ctx);
    kobj::with(|k| {
        let Some(skipped) = k.pipe_event(me, handle).map(|e| e.skipped) else { return };
        let packet = k.binding(me, handle).is_some_and(|(_, skip)| !(skip && at_once));
        if k.is_synchronous(me, handle) || !(event || skipped || packet) {
            k.set_pipe_event(me, handle, true);
        }
    });
}

/// The calling thread's blocking call on `handle` is over after it waited.
pub(super) fn waited(ctx: &ApiContext, handle: u32) {
    ended(ctx, handle, false, false);
}

/// The end of `handle` was asked about, or its state set: its event is set.
pub fn asked(ctx: &ApiContext, handle: u32) {
    let me = pid(ctx);
    kobj::with(|k| k.set_pipe_event(me, handle, true));
}

/// FILE_SKIP_SET_EVENT_ON_HANDLE for the open end of `handle`.
pub(super) fn skip_set(ctx: &ApiContext, handle: u32) {
    let me = pid(ctx);
    kobj::with(|k| {
        if let Some(event) = k.pipe_event(me, handle) {
            event.skipped = true;
        }
    });
}

/// Whether the calling thread's blocking call on `handle` came off the CPU
/// to wait: it is made again.
fn under_way(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> bool {
    let thread = memory.current_thread();
    ctx.shared.borrow().ipc.writing.contains_key(&(thread, handle)) || cancel::is_noted(pid(ctx), thread)
}

/// Before call `name` of `handle`: the end's event is unset, if the call
/// is an I/O that starts now.
pub(super) fn begin(ctx: &ApiContext, memory: &dyn GuestMemory, name: &str, handle: u32) {
    let io = matches!(name, "ReadFile" | "WriteFile" | "TransactNamedPipe" | "ConnectNamedPipe" | "PeekNamedPipe" | "FlushFileBuffers" | "DisconnectNamedPipe");
    if io && !under_way(ctx, memory, handle) {
        let me = pid(ctx);
        kobj::with(|k| k.set_pipe_event(me, handle, false));
    }
}

/// After call `name` with arguments `a`, answered with `outcome`: the
/// end's event is set, if the call was done at once (one that waited:
/// [`waited`]; one with an OVERLAPPED: [`complete`]).
pub(super) fn end(ctx: &ApiContext, memory: &dyn GuestMemory, name: &str, a: &[u64], outcome: &Option<ApiOutcome>) {
    let Some(outcome) = outcome else { return };
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let handle = arg(0) as u32;
    let succeeded = outcome.wide.unwrap_or(u64::from(outcome.value)) != 0;
    let overlapped = match name {
        "ConnectNamedPipe" => arg(1),
        "ReadFile" | "WriteFile" => arg(4),
        "TransactNamedPipe" => arg(6),
        // (Whose own event is waited on: only a synchronous end's is set.)
        "PeekNamedPipe" => return ended(ctx, handle, true, succeeded),
        "FlushFileBuffers" | "DisconnectNamedPipe" if succeeded => return ended(ctx, handle, true, true),
        "GetNamedPipeInfo" | "GetNamedPipeHandleStateW" | "GetNamedPipeHandleStateA" if succeeded => return asked(ctx, handle),
        "SetNamedPipeHandleState" if succeeded && arg(1) != 0 => return asked(ctx, handle),
        _ => return,
    };
    if overlapped != 0 || under_way(ctx, memory, handle) {
        return;
    }
    // (A message longer than the buffer was read.)
    if succeeded || (matches!(name, "ReadFile" | "TransactNamedPipe") && ctx.shared.borrow().last_error == ERROR_MORE_DATA) {
        ended(ctx, handle, false, succeeded);
    }
}

#[cfg(test)]
#[path = "pipe2490_tests.rs"]
pub(super) mod tests;
