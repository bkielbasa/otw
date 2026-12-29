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
            // (The second asked first: the first's are not its.)
            let (second, first) = (p.accepts(b), p.accepts(a));
            assert_eq!(format!("share-two-{label} made={} first={first} second={second}", came.len()), windows(&format!("share-two-{label}"), x64));

            // The first closed, a third bound that does not listen.
            p.ws2("closesocket", &[a]);
            let c = p.sharing(port);
            let came = clients(port);
            assert_eq!(format!("share-after-close-{order} made={} second={}", came.len(), p.accepts(b)), windows(&format!("share-after-close-{order}"), x64));
            p.listen(c);
            let came = clients(port);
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
            // (The connection is there when the host's word of it has come:
            // at once on a quiet host, a moment later on a busy one.)
            let started = std::time::Instant::now();
            let mut signaled = [258; 2];
            while signaled == [258; 2] && started.elapsed() < std::time::Duration::from_secs(5) {
                signaled = events.map(|event| p.call("KERNEL32.dll", "WaitForSingleObject", &[event, 0]));
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert_eq!(signaled, [0, 258]);
            let accepted = p.ws2("accept", &[a, 0, 0]);
            assert_ne!(accepted, NONE);
            p.m.write_bytes(BUF, &[0; 44]);
            p.ws2("WSAEnumNetworkEvents", &[a, events[0], BUF]);
        }
    });
}
