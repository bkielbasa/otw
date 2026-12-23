//! A synchronous TransmitFile or TransmitPackets (#1646, #1576), as
//! `bind1246.c tf1646` saw it on Windows Server 2025 and 2022, 32-bit and
//! 64-bit alike (runs 51320376880), a loopback peer not reading for 1.5 s:
//!
//! - It returns once all is sent: of a 32 MB file, only after the peer
//!   began to read (a send takes 32 MB at once, #1620; TransmitFile does
//!   not). Head, file and tail come in order, TF_DISCONNECT's end after
//!   the tail (a send after it WSAESHUTDOWN).
//! - SO_SNDTIMEO does not end it (three calls of 32 MB with 300 ms, the
//!   peer not reading for 4.5 s: all TRUE once it read).
//! - closesocket of the socket by another thread: closesocket 0, the call
//!   FALSE with WSAEINTR at once; the peer got a reset (Server 2025) or
//!   what the buffers held, then the end (2022).
//! - CancelIoEx(socket, NULL) by another thread: TRUE, the call FALSE with
//!   WSAEINTR at once, the connection reset (the peer's recv
//!   WSAECONNRESET), a send after it WSAECONNABORTED.
//! - CancelSynchronousIo of its thread: FALSE, ERROR_NOT_FOUND; it goes on.
//!
//! Here the call sends what the host's socket takes now (`pump`), then
//! waits for room without the process's lock, as a blocking send does
//! (`stream_send::wait_room`): the process's other threads go on, a peer
//! in the same process among them. (OTW resets no connection: a cancelled
//! call shuts it both ways instead, so the peer reads its end.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The synchronous calls under way: their socket, and whether CancelIoEx
/// ended them.
#[derive(Default)]
struct Synchronous {
    next: u64,
    calls: Vec<(u64, u32, bool)>,
}

/// Send all of `transmit` on `socket`, waiting without the process's lock
/// while the connection takes nothing: Err with the WinSock error that
/// ended it (WSAEINTR: the socket closed or the call cancelled meanwhile,
/// or the process stopping).
pub(super) fn send_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, transmit: &mut Transmit) -> Result<(), u32> {
    let id = {
        let mut shared = ctx.shared.borrow_mut();
        let synchronous = shared.ext.get_mut::<Synchronous>();
        synchronous.next += 1;
        let id = synchronous.next;
        synchronous.calls.push((id, socket, false));
        id
    };
    let result = waiting(ctx, memory, socket, transmit, id);
    ctx.shared.borrow_mut().ext.get_mut::<Synchronous>().calls.retain(|&(i, _, _)| i != id);
    result
}

fn waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, transmit: &mut Transmit, id: u64) -> Result<(), u32> {
    loop {
        if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket) {
            return Err(WSAEINTR);
        }
        if cancelled(ctx, id) {
            abort(ctx, socket);
            return Err(WSAEINTR);
        }
        match pump(ctx, memory, socket, transmit) {
            Pumped::Done => return Ok(()),
            Pumped::Failed(_, code) => return Err(code),
            Pumped::Waits => {}
        }
        if memory.stopping() {
            return Err(WSAEINTR);
        }
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(1)));
    }
}

fn cancelled(ctx: &ApiContext, id: u64) -> bool {
    ctx.shared.borrow().ext.find::<Synchronous>().is_some_and(|s| s.calls.iter().any(|&(i, _, cancelled)| i == id && cancelled))
}

/// CancelIoEx of `socket` with no OVERLAPPED: its synchronous calls end
/// (WSAEINTR); whether there were any.
pub(in super::super) fn cancel(ctx: &ApiContext, socket: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let Some(synchronous) = shared.ext.find_mut::<Synchronous>() else {
        return false;
    };
    let mut any = false;
    for call in synchronous.calls.iter_mut().filter(|call| call.1 == socket) {
        call.2 = true;
        any = true;
    }
    any
}

/// A cancelled call's connection: shut both ways, the next send
/// WSAECONNABORTED.
fn abort(ctx: &ApiContext, socket: u32) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) {
        if let GuestSocket::TcpStream(stream) = &entry.kind {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        super::super::super::stream_send::abort(entry);
    }
}

#[cfg(test)]
#[path = "transmit_wait_tests.rs"]
mod tests;
