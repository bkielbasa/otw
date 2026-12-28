//! WSASendDisconnect and WSARecvDisconnect (#2265), as `ws2265.c sd-*`
//! and `rd-*` saw them on Windows Server 2025 and 2022, 32-bit and 64-bit
//! alike: shutdown(SD_SEND) and shutdown(SD_RECEIVE) with room for
//! disconnect data, which TCP has none of.
//!
//! - WSASendDisconnect: 0, the peer reads the end, what it sends still
//!   comes, a send of the socket's own is WSAESHUTDOWN; again 0. Data
//!   given is taken and never sent.
//! - WSARecvDisconnect: 0, whether data waits, the peer ended or neither;
//!   the buffer and its length are left as they were. A recv after is
//!   WSAESHUTDOWN, or WSAECONNABORTED with data there (`stream_end`);
//!   sends still go.
//! - A stream socket not connected (fresh, listening) is WSAENOTCONN, no
//!   socket WSAENOTSOCK. A datagram socket is 0, connected or not, and a
//!   connected one's send after WSASendDisconnect is WSAESHUTDOWN.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const SD_RECEIVE: u32 = 0;
const SD_SEND: u32 = 1;

/// WSASendDisconnect(socket, data) or WSARecvDisconnect(socket, buffer);
/// `None` for another call.
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    let how = match name {
        "WSASendDisconnect" => SD_SEND,
        "WSARecvDisconnect" => SD_RECEIVE,
        _ => return None,
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<WinSockState>();
        if !state.started {
            return Some(fail(state, WSANOTINITIALISED, count));
        }
        if let Some(entry) = state.sockets.get_mut(&args[0]) {
            let datagram = matches!(entry.kind, GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. });
            if datagram && entry.remote_addr.is_none() {
                return Some(ok(state, 0, count));
            }
        }
    }
    dispatch_once(ctx, memory, &"shutdown".to_owned(), &[args[0], how], count)
}

#[cfg(test)]
#[path = "disconnect_tests.rs"]
mod tests;
