//! Listeners of one address and port (#2265): `ws2265.c share-*`
//! replayed, eight host clients a time, against what Windows printed.
//! (Before, the host spread them over the sockets, those that did not
//! listen too: eight all to the right one by chance once in 256.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::TcpStream;

use super::super::ws2265_tests::{both, windows, Probe, ADDRESS, BUF, NONE};
use super::super::{GuestSocket, WinSockState};
use crate::win32::GuestMemory;

const FIONBIO: u32 = 0x8004_667E;

impl Probe {
    /// A non-blocking socket with SO_REUSEADDR bound to `port` (0: a free
    /// one) of the loopback.
    fn sharing(&mut self, port: u16) -> u32 {
        let s = self.tcp();
        self.m.write_u32(BUF, 1);
        assert_eq!(self.ws2("setsockopt", &[s, 0xFFFF, 4, BUF, 4]), 0);
        self.address(port);
        assert_eq!(self.ws2("bind", &[s, ADDRESS, 16]), 0);
        assert_eq!(self.ws2("ioctlsocket", &[s, FIONBIO, BUF]), 0);
        s
    }

    fn listen(&mut self, s: u32) {
        assert_eq!(self.ws2("listen", &[s, 10]), 0);
    }

    /// The connections `s` has.
    fn accepts(&mut self, s: u32) -> usize {
        let mut n = 0;
        loop {
            let accepted = self.ws2("accept", &[s, 0, 0]);
            if accepted == NONE {
                assert_eq!(self.error(), 10035, "WSAEWOULDBLOCK");
                return n;
            }
            self.ws2("closesocket", &[accepted]);
            n += 1;
        }
    }
}

/// Eight clients of `port`.
fn clients(port: u16) -> Vec<TcpStream> {
    (0..8).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect()
}

/// Wait until the host's loopback has delivered `wanted` connections across
/// `sockets`, each left in the queue of the socket the host gave it to so
/// the call under test still has to gather them (#2344, #2639).
fn arrived(p: &Probe, sockets: &[u32], wanted: usize) {
    let started = std::time::Instant::now();
    loop {
        let mut total = 0;
        {
            let mut shared = p.ctx.shared.borrow_mut();
            let state = shared.ext.get_mut::<WinSockState>();
            let program = state.program.clone();
            for &socket in sockets {
                let Some(entry) = state.sockets.get_mut(&socket) else { continue };
                let nonblocking = entry.nonblocking;
                let GuestSocket::TcpListener { listener, pending } = &mut entry.kind else { continue };
                let _ = listener.set_nonblocking(true);
                while let Ok(connection) = super::super::accept_allowed(listener, &program) {
                    pending.push_back(connection);
                }
                let _ = listener.set_nonblocking(nonblocking);
                total += pending.len();
            }
        }
        if total >= wanted {
            crate::win32::kobj::socket_activity();
            return;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "only {total} of {wanted} connections came");
        std::thread::yield_now();
    }
}

#[test]
fn the_first_bound_that_listens_gets_every_connection() {
    both(|x64| {
        for (order, label) in ["first-listens-first", "second-listens-first"].into_iter().enumerate() {
            let mut p = Probe::listening(x64);
            let a = p.sharing(0);
            let port = p.name_of(a).1;
            let b = p.sharing(port);
            for s in if order == 0 { [a, b] } else { [b, a] } {
                p.listen(s);
            }
            let came = clients(port);
            arrived(&p, &[a, b], came.len());
            // (The second asked first: the first's are not its.)
            let (second, first) = (p.accepts(b), p.accepts(a));
            assert_eq!(format!("share-two-{label} made={} first={first} second={second}", came.len()), windows(&format!("share-two-{label}"), x64));

            // The first closed, a third bound that does not listen.
            p.ws2("closesocket", &[a]);
            let c = p.sharing(port);
            let came = clients(port);
            arrived(&p, &[b, c], came.len());
            assert_eq!(format!("share-after-close-{order} made={} second={}", came.len(), p.accepts(b)), windows(&format!("share-after-close-{order}"), x64));
            p.listen(c);
            let came = clients(port);
            arrived(&p, &[b, c], came.len());
            let (third, second) = (p.accepts(c), p.accepts(b));
            assert_eq!(format!("share-third-{order} made={} second={second} third={third}", came.len()), windows(&format!("share-third-{order}"), x64));
        }
    });
}

#[test]
fn a_socket_only_bound_gets_no_connection() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let a = p.sharing(0);
        let port = p.name_of(a).1;
        let b = p.sharing(port);
        p.listen(b);
        let came = clients(port);
        arrived(&p, &[a, b], came.len());
        assert_eq!(format!("share-first-bound-only made={} second={}", came.len(), p.accepts(b)), windows("share-first-bound-only", x64));
    });
}

/// A selection sees the connection the host gave the other socket.
#[test]
fn fd_accept_is_the_first_listeners() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let a = p.sharing(0);
        let port = p.name_of(a).1;
        let b = p.sharing(port);
        let events = [a, b].map(|s| {
            p.listen(s);
            let event = p.ws2("WSACreateEvent", &[]);
            assert_eq!(p.ws2("WSAEventSelect", &[s, event, 8]), 0);
            event
        });
        for _ in 0..8 {
            let _client = TcpStream::connect(("127.0.0.1", port)).unwrap();
            arrived(&p, &[a, b], 1);
            let signaled = events.map(|event| p.call("KERNEL32.dll", "WaitForSingleObject", &[event, 0]));
            assert_eq!(signaled, [0, 258]);
            let accepted = p.ws2("accept", &[a, 0, 0]);
            assert_ne!(accepted, NONE);
            p.m.write_bytes(BUF, &[0; 44]);
            p.ws2("WSAEnumNetworkEvents", &[a, events[0], BUF]);
        }
    });
}

/// WSAPoll, `select` and WSAAccept report only the first bound listener
/// that listens, never a later one or one only bound (#2639).
#[test]
fn select_and_wsapoll_report_only_the_first_listening_socket() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let bound_only = p.sharing(0);
        let port = p.name_of(bound_only).1;
        let first = p.sharing(port);
        let second = p.sharing(port);
        p.listen(first);
        p.listen(second);
        let size = p.ptr();

        for _ in 0..8 {
            let _client = TcpStream::connect(("127.0.0.1", port)).unwrap();
            arrived(&p, &[bound_only, first, second], 1);

            for (i, s) in [bound_only, second, first].into_iter().enumerate() {
                let at = BUF + (i as u32) * 2 * size;
                p.m.write_ptr(at, u64::from(s));
                p.m.write_bytes(at + size, &0x0100u16.to_le_bytes());
            }
            assert_eq!(p.ws2("WSAPoll", &[BUF, 3, 0]), 1);
            let revents: [u16; 3] = [0, 1, 2].map(|i| {
                let b = p.m.read_bytes(BUF + i * 2 * size + size + 2, 2).unwrap();
                u16::from_le_bytes([b[0], b[1]])
            });
            assert_eq!(revents, [0, 0, 0x0100]);

            p.m.write_u32(BUF + 0x100, 3);
            for (i, s) in [bound_only, second, first].into_iter().enumerate() {
                p.m.write_ptr(BUF + 0x100 + size + (i as u32) * size, u64::from(s));
            }
            p.m.write_u32(BUF + 0x200, 0);
            p.m.write_u32(BUF + 0x204, 0);
            assert_eq!(p.ws2("select", &[0, BUF + 0x100, 0, 0, BUF + 0x200]), 1);
            assert_eq!(p.m.read_u32(BUF + 0x100), Some(1));
            assert_eq!(p.m.read_ptr(BUF + 0x100 + size), Some(u64::from(first)));

            assert_eq!((p.ws2("WSAAccept", &[second, 0, 0, 0, 0]), p.error()), (NONE, 10035));
            let accepted = p.ws2("WSAAccept", &[first, 0, 0, 0, 0]);
            assert_ne!(accepted, NONE);
            p.ws2("closesocket", &[accepted]);
        }
    });
}
