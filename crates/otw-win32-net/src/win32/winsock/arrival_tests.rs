//! The tests' waits for what a socket's peer did (#2344): for the thing
//! itself, never for a time. The host's loopback delivers when it does, so
//! a test that gave it a while failed on a loaded host.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::winsock::{GuestSocket, WinSockState};
use crate::win32::{ApiContext, GuestMemory};

/// Until `done` says so: it looks without waiting, so the thread yields
/// between looks. (The deadline only keeps a broken delivery from hanging
/// the run.)
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = ::std::time::Instant::now();
    while !done() {
        assert!(started.elapsed() < ::std::time::Duration::from_secs(60), "{what} never came");
        ::std::thread::yield_now();
    }
}

/// What `look` says of the host stream of the guest's socket.
fn host_stream<R>(ctx: &ApiContext, socket: u32, look: impl FnOnce(&crate::platform::net::TcpStream) -> R) -> R {
    let shared = ctx.shared.borrow();
    let entry = &shared.ext.find::<WinSockState>().expect("WinSock").sockets[&socket];
    let GuestSocket::TcpStream(stream) = &entry.kind else { panic!("socket {socket:#x} is no stream") };
    look(stream)
}

/// At least `unread` bytes from the peer are there for the guest's socket
/// (a look that takes none of them).
pub(in crate::win32::winsock) fn landed(ctx: &ApiContext, socket: u32, unread: usize) {
    let mut look = [0u8; 256];
    until("the peer's data", || host_stream(ctx, socket, |stream| stream.peek(&mut look).expect("data") >= unread));
}

/// Every operation under way has ended, what ends it being on its way (a
/// FIN, a reset, a datagram): the leaves' poll until then, as the
/// program's waits make it.
pub(in crate::win32::winsock) fn all_ended(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    until("the operations' end", || {
        crate::win32::dlls::registry::poll(ctx, memory);
        !(super::receiving(ctx) || crate::win32::winsock::ex::busy(ctx))
    });
}
