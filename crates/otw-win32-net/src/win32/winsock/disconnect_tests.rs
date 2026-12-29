//! WSASendDisconnect and WSARecvDisconnect (#2265): `ws2265.c sd-*` and
//! `rd-*` replayed against what Windows printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::overlapped::arrival;
use super::super::ws2265_tests::{both, windows, Probe, ADDRESS, BUF, NONE, TEXT};
use crate::win32::GuestMemory;

impl Probe {
    /// `name` of `args`, its line as the probe's `say`.
    pub(in super::super) fn say(&mut self, label: &str, name: &str, args: &[u32]) {
        self.ws2("WSASetLastError", &[0]);
        let ret = self.ws2(name, args) as i32;
        let error = self.error();
        assert_eq!(format!("{label} ret={ret} wsa={error}"), windows(label, self.x64));
    }

    /// A connected client and the socket accepted for it.
    fn pair(&mut self) -> (u32, u32) {
        let a = self.tcp();
        self.connect(a);
        let b = self.ws2("accept", &[self.listener, 0, 0]);
        assert_ne!(b, NONE);
        (a, b)
    }

    fn reads(&mut self, label: &str, s: u32) {
        let n = self.ws2("recv", &[s, BUF, 16, 0]) as i32;
        let error = if n < 0 { self.error() } else { 0 };
        let bytes = if n > 0 { String::from_utf8(self.m.read_bytes(BUF, n as usize).unwrap()).unwrap() } else { "-".into() };
        assert_eq!(format!("{label} recv={n} wsa={error} bytes={bytes}"), windows(label, self.x64));
    }

    fn sends(&mut self, s: u32, text: &str) {
        self.m.write_bytes(BUF, text.as_bytes());
        assert_eq!(self.ws2("send", &[s, BUF, text.len() as u32, 0]), text.len() as u32);
    }
}

#[test]
fn wsasenddisconnect_ends_what_the_socket_sends() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let (a, b) = p.pair();
        p.say("sd-plain", "WSASendDisconnect", &[a, 0]);
        p.reads("sd-plain-peer", b);
        p.say("sd-plain-send", "send", &[a, BUF, 1, 0]);
        p.sends(b, "back");
        p.reads("sd-plain-own", a);
        p.say("sd-plain-again", "WSASendDisconnect", &[a, 0]);

        // Data given is never sent.
        let (a, b) = p.pair();
        p.m.write_bytes(BUF, b"bye");
        p.m.write_u32(TEXT, 3);
        let size = p.ptr();
        p.m.write_ptr(TEXT + size, u64::from(BUF));
        p.say("sd-data", "WSASendDisconnect", &[a, TEXT]);
        p.reads("sd-data-peer", b);
    });
}

#[test]
fn wsarecvdisconnect_ends_what_the_socket_reads() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let (a, b) = p.pair();
        p.say("rd-plain", "WSARecvDisconnect", &[a, 0]);
        p.reads("rd-plain-own", a);
        p.m.write_bytes(BUF, b"on");
        p.say("rd-plain-send", "send", &[a, BUF, 2, 0]);
        p.reads("rd-plain-peer", b);
        p.say("rd-plain-again", "WSARecvDisconnect", &[a, 0]);

        // With data there: neither it nor the buffer is touched.
        let (a, b) = p.pair();
        p.sends(b, "data");
        arrival::landed(&p.ctx, a, 4);
        p.m.write_bytes(BUF, &[0x55; 8]);
        p.m.write_u32(TEXT, 8);
        let size = p.ptr();
        p.m.write_ptr(TEXT + size, u64::from(BUF));
        p.say("rd-waiting", "WSARecvDisconnect", &[a, TEXT]);
        assert_eq!((p.m.read_u32(TEXT), p.m.read_bytes(BUF, 8)), (Some(8), Some(vec![0x55; 8])));
        p.reads("rd-waiting-own", a);
    });
}

#[test]
fn the_disconnects_of_other_sockets() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let (fresh, udp) = (p.tcp(), p.udp());
        for (label, s) in [("fresh", fresh), ("listener", p.listener), ("nosocket", NONE), ("udp-fresh", udp)] {
            p.say(&format!("sd-{label}"), "WSASendDisconnect", &[s, 0]);
            p.say(&format!("rd-{label}"), "WSARecvDisconnect", &[s, 0]);
        }
        let udp = p.udp();
        p.address(p.port);
        assert_eq!(p.ws2("connect", &[udp, ADDRESS, 16]), 0);
        p.say("sd-udp", "WSASendDisconnect", &[udp, 0]);
        p.say("sd-udp-send", "send", &[udp, BUF, 1, 0]);
        p.say("rd-udp", "WSARecvDisconnect", &[udp, 0]);

        let mut p = Probe::new(x64);
        p.say("no-senddisconnect", "WSASendDisconnect", &[NONE, 0]);
        p.say("no-recvdisconnect", "WSARecvDisconnect", &[NONE, 0]);
    });
}

/// Repeated shutdown(SD_SEND) / shutdown(SD_BOTH) and WSASendDisconnect
/// after the peer closed its end succeed with 0 (macOS's host shutdown
/// returns ENOTCONN once shut or disconnected, #2639), and sends after
/// fail with WSAESHUTDOWN (0-byte sends and sendto too).
#[test]
fn shutdown_and_disconnect_succeed_again_and_after_peer_end() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let (a, b) = p.pair();
        for how in [1, 1, 2, 2] {
            assert_eq!(p.ws2("shutdown", &[a, how]), 0);
            assert_eq!(p.error(), 0);
        }
        assert_eq!((p.ws2("send", &[a, BUF, 0, 0]), p.error()), (NONE, 10058));
        assert_eq!((p.ws2("sendto", &[a, BUF, 1, 0, 0, 0]), p.error()), (NONE, 10058));
        assert_eq!((p.ws2("shutdown", &[a, 3]), p.error()), (NONE, 10022));
        p.ws2("closesocket", &[a]);
        p.ws2("closesocket", &[b]);

        // Peer closes first (FIN read): local WSASendDisconnect and
        // shutdown(SD_SEND) still succeed with 0, and send is WSAESHUTDOWN.
        let (a, b) = p.pair();
        assert_eq!(p.ws2("closesocket", &[b]), 0);
        assert_eq!(p.ws2("recv", &[a, BUF, 16, 0]), 0);
        assert_eq!((p.ws2("WSASendDisconnect", &[a, 0]), p.error()), (0, 0));
        assert_eq!((p.ws2("shutdown", &[a, 1]), p.error()), (0, 0));
        assert_eq!((p.ws2("send", &[a, BUF, 1, 0]), p.error()), (NONE, 10058));
        p.ws2("closesocket", &[a]);

        let udp = p.udp();
        p.address(p.port);
        assert_eq!(p.ws2("connect", &[udp, ADDRESS, 16]), 0);
        assert_eq!((p.ws2("shutdown", &[udp, 3]), p.error()), (NONE, 10022));
    });
}
