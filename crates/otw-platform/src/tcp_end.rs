//! How a TCP connection ends, beyond what the standard library says
//! (#1618, #1649): whether the peer's FIN has come while data before it is
//! still unread (a read says so only once that data is read), and an
//! abortive close, which resets the connection (RST) instead of ending it
//! (FIN), and whether a reset came behind data. On a Unix host it is asked of the system's own socket calls
//! (Linux: `poll` with POLLRDHUP; macOS: the connection's TCP state;
//! SO_LINGER 0 for the reset), on bare metal of the kernel's stack.

use crate::io;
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

/// From now on, closing `stream` (its last handle) resets the connection:
/// what was not sent yet is dropped, the peer's next read fails with a
/// reset.
pub fn reset_on_close(stream: &TcpStream) -> io::Result<()> {
    #[cfg(not(feature = "std"))]
    {
        stream.reset_on_close();
        Ok(())
    }
    #[cfg(all(feature = "std", unix))]
    return host::reset_on_close(stream);
    #[cfg(all(feature = "std", not(unix)))]
    {
        let _ = stream;
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Whether the system says the connection was reset (the peer's RST came),
/// though data from before it is still there to read: once said, it is
/// not said again (the system's pending error is taken).
pub fn reset_seen(stream: &TcpStream) -> bool {
    #[cfg(not(feature = "std"))]
    {
        let _ = stream;
        false
    }
    #[cfg(feature = "std")]
    return stream.take_error().ok().flatten().is_some_and(|error| error.kind() == io::ErrorKind::ConnectionReset);
}

#[cfg(all(feature = "std", unix))]
mod host {
    use std::io;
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

    pub fn reset_on_close(stream: &TcpStream) -> io::Result<()> {
        let linger = libc::linger { l_onoff: 1, l_linger: 0 };
        // SAFETY: a linger structure and its length, of the stream's socket.
        let set = unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_LINGER,
                &linger as *const libc::linger as *const libc::c_void,
                core::mem::size_of::<libc::linger>() as libc::socklen_t,
            )
        };
        if set < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "tcp_end_tests.rs"]
mod tests;
