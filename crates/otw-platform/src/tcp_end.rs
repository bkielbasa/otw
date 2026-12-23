//! How a TCP connection ends, beyond what the standard library says
//! (#1618): whether the peer's FIN has come while data before it is
//! still unread (a read says so only once that data is read). On a Unix
//! host it is asked of the system's own socket calls (Linux: `poll` with
//! POLLRDHUP; macOS: the connection's TCP state), on bare metal of the
//! kernel's stack.

use crate::net::TcpStream;

/// Whether the peer has closed its end (its FIN came), whatever is left
/// to read before that end. False where the system cannot say.
pub fn peer_closed(stream: &TcpStream) -> bool {
    #[cfg(not(feature = "std"))]
    return stream.peer_closed();
    #[cfg(all(feature = "std", unix))]
    return host::peer_closed(stream);
    #[cfg(all(feature = "std", not(unix)))]
    {
        let _ = stream;
        false
    }
}

#[cfg(all(feature = "std", unix))]
mod host {
    use std::net::TcpStream;
    use std::os::fd::AsRawFd;

    pub fn peer_closed(stream: &TcpStream) -> bool {
        let fd = stream.as_raw_fd();
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let mut poll = libc::pollfd { fd, events: libc::POLLRDHUP, revents: 0 };
            // SAFETY: one pollfd of the stream's socket, no waiting.
            let ready = unsafe { libc::poll(&mut poll, 1, 0) };
            ready > 0 && poll.revents & (libc::POLLRDHUP | libc::POLLHUP) != 0
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            // SAFETY: tcp_connection_info is plain data; all zero is valid.
            let mut info: libc::tcp_connection_info = unsafe { core::mem::zeroed() };
            let mut length = core::mem::size_of::<libc::tcp_connection_info>() as libc::socklen_t;
            // SAFETY: the option's structure and its length, of the
            // stream's socket.
            let asked = unsafe { libc::getsockopt(fd, libc::IPPROTO_TCP, libc::TCP_CONNECTION_INFO, &mut info as *mut _ as *mut libc::c_void, &mut length) };
            // CLOSE_WAIT, CLOSING, LAST_ACK, TIME_WAIT: the FIN came.
            asked == 0 && matches!(info.tcpi_state, 5 | 7 | 8 | 10)
        }
        #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))]
        {
            let _ = fd;
            false
        }
    }
}

#[cfg(test)]
#[path = "tcp_end_tests.rs"]
mod tests;
