//! A port bound by more than one socket (#1575). Windows lets a second
//! socket bind a port another has (SO_REUSEADDR; a wildcard and a specific
//! address side by side) and refuses others, after its own table: OTW
//! keeps that table itself (`otw-win32-net`'s `winsock::binds`) and asks
//! the system only to let the binds it allows through. On a Unix host
//! that is SO_REUSEADDR (a port with a connection in TIME_WAIT) and
//! SO_REUSEPORT (a port another socket has bound: every socket of the
//! port must have it); on bare metal the kernel's stack lets a shared
//! port's binds through and gives each datagram and connection to the
//! socket Windows would (`net_demux::receiver`, #1699).

use crate::io;
use crate::net::{SocketAddr, TcpListener, UdpSocket};

/// A TCP socket bound to `address` (and listening, as `TcpListener::bind`
/// makes it); `share`: other sockets may bind the port too.
pub fn tcp_listener(address: SocketAddr, share: bool) -> io::Result<TcpListener> {
    #[cfg(all(feature = "std", unix))]
    if share {
        return host::bind(address, libc::SOCK_STREAM).map(|fd| {
            use std::os::fd::FromRawFd;
            // SAFETY: a socket just made, bound and listening, owned by
            // the listener from here.
            unsafe { TcpListener::from_raw_fd(fd) }
        });
    }
    #[cfg(not(feature = "std"))]
    return TcpListener::bind_shared(address, share);
    #[cfg(feature = "std")]
    {
        let _ = share;
        TcpListener::bind(address)
    }
}

/// A UDP socket bound to `address`; `share` as for [`tcp_listener`].
pub fn udp(address: SocketAddr, share: bool) -> io::Result<UdpSocket> {
    #[cfg(all(feature = "std", unix))]
    if share {
        return host::bind(address, libc::SOCK_DGRAM).map(|fd| {
            use std::os::fd::FromRawFd;
            // SAFETY: a socket just made and bound, owned by the socket
            // from here.
            unsafe { UdpSocket::from_raw_fd(fd) }
        });
    }
    #[cfg(not(feature = "std"))]
    return UdpSocket::bind_shared(address, share);
    #[cfg(feature = "std")]
    {
        let _ = share;
        UdpSocket::bind(address)
    }
}

#[cfg(all(feature = "std", unix))]
mod host {
    use std::io;
    use std::net::SocketAddr;

    fn check(result: libc::c_int) -> io::Result<()> {
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn set(fd: libc::c_int, option: libc::c_int) -> io::Result<()> {
        let one: libc::c_int = 1;
        // SAFETY: a c_int option of the socket `bind` made.
        check(unsafe {
            libc::setsockopt(fd, libc::SOL_SOCKET, option, &one as *const libc::c_int as *const libc::c_void, core::mem::size_of::<libc::c_int>() as libc::socklen_t)
        })
    }

    /// A socket of `kind` bound to `address` with SO_REUSEADDR and
    /// SO_REUSEPORT (a stream one listening): its descriptor.
    pub fn bind(address: SocketAddr, kind: libc::c_int) -> io::Result<libc::c_int> {
        let SocketAddr::V4(address) = address else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        // SAFETY: a new socket, closed on every error below.
        let fd = unsafe { libc::socket(libc::AF_INET, kind, 0) };
        check(fd)?;
        let made = (|| {
            // SAFETY: fcntl of the socket just made.
            check(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) })?;
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
            if kind == libc::SOCK_STREAM {
                set(fd, libc::SO_NOSIGPIPE)?;
            }
            set(fd, libc::SO_REUSEADDR)?;
            set(fd, libc::SO_REUSEPORT)?;
            // SAFETY: sockaddr_in is plain data; all zero is a valid value.
            let mut sa: libc::sockaddr_in = unsafe { core::mem::zeroed() };
            sa.sin_family = libc::AF_INET as libc::sa_family_t;
            sa.sin_port = address.port().to_be();
            sa.sin_addr.s_addr = u32::from_ne_bytes(address.ip().octets());
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
            {
                sa.sin_len = core::mem::size_of::<libc::sockaddr_in>() as u8;
            }
            let length = core::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
            // SAFETY: binding the socket to a sockaddr_in of its length.
            check(unsafe { libc::bind(fd, &sa as *const libc::sockaddr_in as *const libc::sockaddr, length) })?;
            if kind == libc::SOCK_STREAM {
                // SAFETY: listen of the socket just bound (std's backlog).
                check(unsafe { libc::listen(fd, 128) })?;
            }
            Ok(())
        })();
        if let Err(error) = made {
            // SAFETY: the socket made above, not handed out.
            unsafe { libc::close(fd) };
            return Err(error);
        }
        Ok(fd)
    }
}
