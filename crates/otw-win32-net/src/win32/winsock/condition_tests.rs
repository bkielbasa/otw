//! WSAAccept's condition callback (#2265): `ws2265.c acc-*` replayed
//! against what Windows printed. The callback itself is not run (`Calls`):
//! what it was called with is looked at, and its answer given.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::ws2265_tests::{both, windows, Probe, ADDRESS, BUF, LENGTH, NONE};
use crate::win32::GuestMemory;

const CONDITION: u32 = 0x40_1000;
const FIONBIO: u32 = 0x8004_667E;
const FD_ACCEPT: u32 = 8;

impl Probe {
    fn client(&mut self) -> u32 {
        let s = self.tcp();
        let port = self.port;
        self.connect(s);
        assert_ne!(port, 0);
        s
    }

    /// The probe's `waccept`.
    fn waccept(&mut self, label: &str, answer: i32) -> u32 {
        self.m.write_bytes(ADDRESS, &[0x55; 16]);
        self.m.write_u32(LENGTH, 16);
        self.m.calls.clear();
        self.m.result = u64::from(answer as u32);
        self.ws2("WSASetLastError", &[0]);
        let s = self.ws2("WSAAccept", &[self.listener, ADDRESS, LENGTH, CONDITION, 0x1234]);
        // (A success's last error is what the program left on Windows.)
        let error = if s == NONE { self.error() } else { 0 };
        let family = self.m.read_bytes(ADDRESS, 2).unwrap();
        let line = format!(
            "{label} socket={} wsa={error} calls={} length={} family={:x}",
            u32::from(s != NONE),
            self.m.calls.len(),
            self.m.read_u32(LENGTH).unwrap(),
            u16::from_le_bytes([family[0], family[1]])
        );
        assert_eq!(line, windows(label, self.x64));
        s
    }

    /// The probe's `received` (the socket not waiting).
    fn received(&mut self, label: &str, s: u32) {
        let line = self.got(s);
        assert_eq!(format!("{label} {line}"), windows(label, self.x64));
    }

    pub(super) fn got(&mut self, s: u32) -> String {
        let n = self.ws2("recv", &[s, BUF, 16, 0]) as i32;
        let error = if n < 0 { self.error() } else { 0 };
        let bytes = if n > 0 { String::from_utf8(self.m.read_bytes(BUF, n as usize).unwrap()).unwrap() } else { "-".into() };
        format!("recv={n} wsa={error} bytes={bytes}")
    }

    fn send(&mut self, s: u32, text: &str) {
        self.m.write_bytes(BUF, text.as_bytes());
        assert_eq!(self.ws2("send", &[s, BUF, text.len() as u32, 0]), text.len() as u32);
    }

    fn nonblocking(&mut self, s: u32) {
        self.m.write_u32(BUF, 1);
        assert_eq!(self.ws2("ioctlsocket", &[s, FIONBIO, BUF]), 0);
    }

    /// A call that gives a socket, its line as the probe's `say`.
    fn says(&mut self, label: &str, s: u32) {
        let error = if s == NONE { self.error() } else { 0 };
        assert_eq!(format!("{label} ret={} wsa={error}", u32::from(s != NONE)), windows(label, self.x64));
    }
}

#[test]
fn the_condition_accepts_a_connection() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let a = p.client();
        let from = p.name_of(a).1;
        let s = p.waccept("acc-accept", 0);
        let (function, args) = p.m.calls[0].clone();
        assert_eq!(function, u64::from(CONDITION));
        // (caller id, caller data, QoS, group QoS, callee id, callee data,
        // the group, the program's value.)
        assert_eq!((args.len(), [args[1], args[2], args[3], args[5]], args[7]), (8, [0; 4], 0x1234));
        assert_eq!(p.m.read_u32(args[6] as u32), Some(0), "no group");
        for (id, port) in [(args[0] as u32, from), (args[4] as u32, p.port)] {
            assert_eq!(p.m.read_u32(id), Some(16));
            let size = p.ptr();
            let name = p.m.read_ptr(id + size).unwrap() as u32;
            let mut wanted = vec![2, 0];
            wanted.extend(port.to_be_bytes());
            wanted.extend([127, 0, 0, 1]);
            assert_eq!(p.m.read_bytes(name, 8).unwrap(), wanted);
        }
        p.send(s, "hi");
        p.received("acc-accept-client", a);
        p.client();
        let s = p.ws2("WSAAccept", &[p.listener, 0, 0, 0, 0]);
        p.says("acc-nocondition", s);
    });
}

#[test]
fn the_condition_rejects_a_connection() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let (a, b) = (p.client(), p.client());
        p.waccept("acc-reject", 1);
        p.received("acc-reject-client", a);
        let s = p.waccept("acc-after-reject", 0);
        p.send(s, "b");
        p.received("acc-after-reject-second", b);
    });
}

#[test]
fn a_deferred_connection_is_the_next_accepts() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let (a, b) = (p.client(), p.client());
        p.waccept("acc-defer", 2);
        p.waccept("acc-defer-again", 2);
        let s = p.ws2("accept", &[p.listener, 0, 0]);
        p.says("acc-after-defer", s);
        p.send(s, "a");
        p.received("acc-after-defer-first", a);
        let s = p.waccept("acc-after-defer-next", 0);
        p.send(s, "b");
        p.received("acc-after-defer-second", b);
    });
}

#[test]
fn another_answer_loses_the_connection() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        p.nonblocking(p.listener);
        p.waccept("acc-none", 0);
        for answer in [3, 7, -1] {
            let a = p.client();
            p.waccept(&format!("acc-answer{answer}"), answer);
            p.waccept(&format!("acc-answer{answer}-next"), 0);
            // (Told nothing: the probe's recv ends with its two seconds.)
            p.nonblocking(a);
            assert_eq!(p.got(a), "recv=-1 wsa=10035 bytes=-");
        }
    });
}

#[test]
fn wsaaccept_refuses_before_it_asks() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        p.client();
        p.m.write_u32(LENGTH, 8);
        let s = p.ws2("WSAAccept", &[p.listener, ADDRESS, LENGTH, CONDITION, 0]);
        p.says("acc-short", s);
        assert!(p.m.calls.is_empty());
        let s = p.ws2("accept", &[p.listener, 0, 0]);
        p.says("acc-short-next", s);
        p.client();
        let s = p.ws2("WSAAccept", &[p.listener, ADDRESS, 0, CONDITION, 0]);
        p.says("acc-nolength", s);
        p.client();
        p.m.write_u32(LENGTH, 16);
        let s = p.ws2("WSAAccept", &[p.listener, 0, LENGTH, CONDITION, 0]);
        p.says("acc-noname", s);

        p.m.calls.clear();
        let (fresh, bound, udp) = (p.tcp(), p.bound(), p.udp());
        for (label, socket) in [("nosocket", NONE), ("fresh", fresh), ("bound", bound), ("udp", udp)] {
            let s = p.ws2("WSAAccept", &[socket, 0, 0, CONDITION, 0]);
            p.says(&format!("acc-{label}"), s);
        }
        assert!(p.m.calls.is_empty());

        let mut p = Probe::new(x64);
        let s = p.ws2("WSAAccept", &[NONE, 0, 0, 0, 0]);
        p.says("no-accept", s);
    });
}

#[test]
fn fd_accept_after_each_answer() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let event = p.ws2("WSACreateEvent", &[]);
        assert_eq!(p.ws2("WSAEventSelect", &[p.listener, event, FD_ACCEPT]), 0);
        let events = |p: &mut Probe, label: &str| {
            let signaled = u32::from(p.call("KERNEL32.dll", "WaitForSingleObject", &[event, 0]) == 0);
            p.m.write_bytes(BUF, &[0; 44]);
            p.ws2("WSAEnumNetworkEvents", &[p.listener, event, BUF]);
            let line = format!("{label} signaled={signaled} events={:x}", p.m.read_u32(BUF).unwrap());
            assert_eq!(line, windows(label, x64));
        };
        p.client();
        events(&mut p, "acc-event-one");
        p.waccept("acc-event-defer", 2);
        events(&mut p, "acc-event-after-defer");
        p.client();
        p.waccept("acc-event-reject", 1);
        events(&mut p, "acc-event-after-reject");
        p.waccept("acc-event-accept", 0);
        events(&mut p, "acc-event-after-accept");
    });
}

/// A blocking connect to a loopback listener of the same process leaves
/// the connection at the listener when `connect` returns (#2639): a
/// 0-timeout WSAPoll, `select` and non-blocking `accept` see it at once.
#[test]
fn loopback_connect_is_ready_for_nonblocking_accept_and_poll_at_once() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        p.nonblocking(p.listener);
        let size = p.ptr();
        for _ in 0..8 {
            let client = p.client();
            p.m.write_ptr(BUF, u64::from(p.listener));
            p.m.write_bytes(BUF + size, &0x0100u16.to_le_bytes());
            assert_eq!(p.ws2("WSAPoll", &[BUF, 1, 0]), 1);

            p.m.write_u32(BUF, 1);
            p.m.write_ptr(BUF + size, u64::from(p.listener));
            p.m.write_u32(BUF + 0x100, 0);
            p.m.write_u32(BUF + 0x104, 0);
            assert_eq!(p.ws2("select", &[0, BUF, 0, 0, BUF + 0x100]), 1);

            let accepted = p.ws2("accept", &[p.listener, 0, 0]);
            assert_ne!(accepted, NONE);
            p.ws2("closesocket", &[accepted]);
            p.ws2("closesocket", &[client]);
        }
    });
}
