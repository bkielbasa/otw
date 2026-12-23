//! A TCP connection made from a chosen local address (#1548): a socket
//! bound (bind, then connect) connects from the port it was bound to, as
//! on Windows. The standard library has no such call (`TcpStream::connect`
//! always lets the system pick the port); on a Unix host it is made with
//! the system's own socket calls, on bare metal by the kernel's stack.

use core::time::Duration;

use crate::io;
use crate::net::{SocketAddr, TcpStream};

/// Connect from `from` to `to`. The second value: the connection is still
/// being made (bare metal: started, `TcpStream::connected` says when it
/// is made); with std it is made, within `timeout`, before this returns.
pub fn connect(from: SocketAddr, to: SocketAddr, timeout: Duration) -> io::Result<(TcpStream, bool)> {
    #[cfg(not(feature = "std"))]
    {
        let _ = timeout;
        TcpStream::connect_started_from(&from, &to).map(|stream| (stream, true))
    }
    #[cfg(all(feature = "std", unix))]
    return host::connect(from, to, timeout).map(|stream| (stream, false));
    #[cfg(all(feature = "std", not(unix)))]
    {
        let _ = from;
        TcpStream::connect_timeout(&to, timeout).map(|stream| (stream, false))
    }
}

#[cfg(all(feature = "std", unix))]
mod host {
    use std::io;
    use std::net::{SocketAddr, SocketAddrV4, TcpStream};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::time::{Duration, Instant};

    fn check(result: libc::c_int) -> io::Result<()> {
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn sockaddr(address: SocketAddrV4) -> libc::sockaddr_in {
        // SAFETY: sockaddr_in is plain data; all zero is a valid value.
        let mut sa: libc::sockaddr_in = unsafe { core::mem::zeroed() };
        sa.sin_family = libc::AF_INET as libc::sa_family_t;
        sa.sin_port = address.port().to_be();
        sa.sin_addr.s_addr = u32::from_ne_bytes(address.ip().octets());
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        {
            sa.sin_len = core::mem::size_of::<libc::sockaddr_in>() as u8;
        }
        sa
    }

    const LENGTH: libc::socklen_t = core::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;

    fn set(fd: libc::c_int, option: libc::c_int) -> io::Result<()> {
        let one: libc::c_int = 1;
        // SAFETY: a c_int option of a socket this function's caller owns.
        check(unsafe {
            libc::setsockopt(fd, libc::SOL_SOCKET, option, &one as *const libc::c_int as *const libc::c_void, core::mem::size_of::<libc::c_int>() as libc::socklen_t)
        })
    }

    pub fn connect(from: SocketAddr, to: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
        let (SocketAddr::V4(from), SocketAddr::V4(to)) = (from, to) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        // SAFETY: a new socket, owned by the stream at once (closed on
        // every error below).
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
        check(fd)?;
        let stream = unsafe { TcpStream::from_raw_fd(fd) };
        // SAFETY: fcntl of the socket just made.
        check(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) })?;
        // As std's own sockets: a write to a closed connection is an
        // error, not SIGPIPE (Linux: std sends with MSG_NOSIGNAL).
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        set(fd, libc::SO_NOSIGPIPE)?;
        // The port may have a connection of a socket bound to it before in
        // TIME_WAIT (POSIX SO_REUSEADDR: no more than that), or be bound
        // by a socket Windows' rules let have it too (SO_REUSEPORT: a
        // listener of the port's, `shared_port`, #1575).
        set(fd, libc::SO_REUSEADDR)?;
        set(fd, libc::SO_REUSEPORT)?;
        let local = sockaddr(from);
        // SAFETY: binding the socket to a sockaddr_in of the right length.
        check(unsafe { libc::bind(fd, &local as *const libc::sockaddr_in as *const libc::sockaddr, LENGTH) })?;
        stream.set_nonblocking(true)?;
        let remote = sockaddr(to);
        // SAFETY: as bind.
        if let Err(error) = check(unsafe { libc::connect(fd, &remote as *const libc::sockaddr_in as *const libc::sockaddr, LENGTH) }) {
            if error.raw_os_error() != Some(libc::EINPROGRESS) {
                return Err(error);
            }
            let deadline = Instant::now() + timeout;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                let mut poll = libc::pollfd { fd: stream.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
                // SAFETY: one pollfd of the socket.
                let ready = unsafe { libc::poll(&mut poll, 1, left.as_millis().clamp(1, i32::MAX as u128) as libc::c_int) };
                if ready < 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(error);
                }
                if ready > 0 {
                    break;
                }
            }
            if let Some(error) = stream.take_error()? {
                return Err(error);
            }
        }
        stream.set_nonblocking(false)?;
        Ok(stream)
    }
}
