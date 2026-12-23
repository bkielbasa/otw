//! A UDP socket's reports of datagrams it sent that found no one (an ICMP
//! port unreachable, #1697), beyond what the standard library says (a
//! connected socket's ECONNREFUSED, with no address): where each datagram
//! went, one report each, for a socket connected or not.
//!
//! - Linux host: the socket has IP_RECVERR; each ICMP error the system
//!   gets for it is queued on the socket's error queue (read with
//!   MSG_ERRQUEUE, the datagram's destination as its name) and the next
//!   receive (or send) fails once with the error's errno. A receive's
//!   error is only the sign that the queue has some: the queue holds the
//!   reports (an errno left over once the queue is read is none).
//! - macOS host: BSD tells only a connected socket (ECONNREFUSED, no
//!   queue), never an unconnected one; there is nothing more to ask.
//! - bare metal: the kernel's stack keeps each UDP socket's reports in
//!   order with its datagrams; a receive at one fails with
//!   ECONNREFUSED and hands it over.

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

use crate::io;
use crate::net::{SocketAddr, UdpSocket};

/// Have the system keep `socket`'s reports (Linux: IP_RECVERR); nothing
/// where it keeps them anyway or never does.
pub fn watch(socket: &UdpSocket) {
    #[cfg(all(feature = "std", target_os = "linux"))]
    host::watch(socket);
    let _ = socket;
}

/// The reports the system has for `socket` now, oldest first (taken).
/// None where it keeps none (macOS, or a Linux socket not watched): a
/// connected socket's error is then the one report, of its peer.
pub fn take(socket: &UdpSocket) -> Option<Vec<SocketAddr>> {
    #[cfg(not(feature = "std"))]
    return Some(socket.take_reports());
    #[cfg(all(feature = "std", target_os = "linux"))]
    return host::take(socket);
    #[cfg(all(feature = "std", not(target_os = "linux")))]
    {
        let _ = socket;
        None
    }
}

/// Whether a UDP socket's receive or send failed with an error the system
/// sets from an ICMP error it got for the socket (a sign of reports to
/// [`take`]): ECONNREFUSED anywhere; on Linux, with IP_RECVERR, the other
/// ICMP errors' errnos too (their entries are no reports, `take` drops
/// them).
pub fn is_icmp_error(error: &io::Error) -> bool {
    if error.kind() == io::ErrorKind::ConnectionRefused {
        return true;
    }
    #[cfg(all(feature = "std", target_os = "linux"))]
    return error.raw_os_error().is_some_and(host::is_icmp_errno);
    #[cfg(not(all(feature = "std", target_os = "linux")))]
    false
}

/// SO_EE_ORIGIN_ICMP: an error queue entry made from an ICMP message.
#[cfg_attr(not(all(feature = "std", target_os = "linux")), allow(dead_code))]
pub(crate) const ORIGIN_ICMP: u8 = 2;

/// An error queue entry's report: the address its datagram went to when
/// it is an ICMP port unreachable (type 3, code 3); None for any other
/// (another code, a local error, a time exceeded).
#[cfg_attr(not(all(feature = "std", target_os = "linux")), allow(dead_code))]
pub(crate) fn report(origin: u8, kind: u8, code: u8, to: SocketAddr) -> Option<SocketAddr> {
    (origin == ORIGIN_ICMP && kind == 3 && code == 3).then_some(to)
}

#[cfg(all(feature = "std", target_os = "linux"))]
mod host {
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
    use std::os::fd::AsRawFd;

    /// `struct sock_extended_err` (linux/errqueue.h).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ExtendedError {
        errno: u32,
        origin: u8,
        kind: u8,
        code: u8,
        pad: u8,
        info: u32,
        data: u32,
    }

    fn option(fd: libc::c_int) -> bool {
        let mut on: libc::c_int = 0;
        let mut length = core::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: a c_int option of the socket, into a c_int of its length.
        let r = unsafe { libc::getsockopt(fd, libc::IPPROTO_IP, libc::IP_RECVERR, &mut on as *mut libc::c_int as *mut libc::c_void, &mut length) };
        r == 0 && on != 0
    }

    pub fn watch(socket: &UdpSocket) {
        let one: libc::c_int = 1;
        // SAFETY: a c_int option of the socket. (Refused: the socket keeps
        // no queue, `take` says so.)
        unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::IPPROTO_IP,
                libc::IP_RECVERR,
                &one as *const libc::c_int as *const libc::c_void,
                core::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
    }

    /// The errnos ICMP errors set (`icmp_err_convert`, a time exceeded,
    /// a parameter problem) but EMSGSIZE, a send's own error too.
    pub fn is_icmp_errno(errno: i32) -> bool {
        [libc::ENETUNREACH, libc::EHOSTUNREACH, libc::ENOPROTOOPT, libc::EHOSTDOWN, libc::ENONET, libc::EPROTO, libc::EOPNOTSUPP].contains(&errno)
    }

    pub fn take(socket: &UdpSocket) -> Option<Vec<SocketAddr>> {
        let fd = socket.as_raw_fd();
        if !option(fd) {
            return None;
        }
        let mut reports = Vec::new();
        loop {
            // SAFETY: plain data; all zero is a valid value of each.
            let mut name: libc::sockaddr_in = unsafe { core::mem::zeroed() };
            let mut data = [0u8; 64];
            let mut control = [0u64; 32];
            let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
            // SAFETY: as above.
            let mut message: libc::msghdr = unsafe { core::mem::zeroed() };
            message.msg_name = (&mut name as *mut libc::sockaddr_in).cast();
            message.msg_namelen = core::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
            message.msg_iov = &mut iov;
            message.msg_iovlen = 1;
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = core::mem::size_of_val(&control) as _;
            // SAFETY: a message whose buffers live through the call.
            if unsafe { libc::recvmsg(fd, &mut message, libc::MSG_ERRQUEUE | libc::MSG_DONTWAIT) } < 0 {
                // EAGAIN: the queue is empty.
                break;
            }
            let to = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::from(name.sin_addr.s_addr.to_ne_bytes()), u16::from_be(name.sin_port)));
            // SAFETY: the control messages recvmsg wrote, walked with the
            // system's macros within msg_controllen.
            let mut header = unsafe { libc::CMSG_FIRSTHDR(&message) };
            while !header.is_null() {
                // SAFETY: a header CMSG_FIRSTHDR or CMSG_NXTHDR gave.
                let (level, kind) = unsafe { ((*header).cmsg_level, (*header).cmsg_type) };
                if level == libc::IPPROTO_IP && kind == libc::IP_RECVERR {
                    // SAFETY: IP_RECVERR's data is a sock_extended_err.
                    let error: ExtendedError = unsafe { core::ptr::read_unaligned(libc::CMSG_DATA(header).cast()) };
                    let _ = (error.errno, error.pad, error.info, error.data);
                    reports.extend(super::report(error.origin, error.kind, error.code, to));
                }
                // SAFETY: as above.
                header = unsafe { libc::CMSG_NXTHDR(&message, header) };
            }
        }
        Some(reports)
    }
}

#[cfg(test)]
#[path = "udp_reports_tests.rs"]
mod tests;
