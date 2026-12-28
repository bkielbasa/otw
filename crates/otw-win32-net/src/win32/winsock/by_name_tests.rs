//! WSAConnectByNameA (#2265): `ws2265.c cbn-*` replayed against what
//! Windows printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::names::set_test_servers;
use super::super::ws2265_tests::{both, windows, Probe, BUF, LENGTH, NONE, TEXT};
use crate::win32::netcfg::resolver::Asked;
use crate::win32::GuestMemory;

const CONNECT: &str = "WSAConnectByNameA";
const LOCAL: u32 = 0x6200;
const REMOTE: u32 = 0x6300;
const TIMEOUT: u32 = 0x6180;
const ROOM: u32 = 128;
const SO_UPDATE_CONNECT_CONTEXT: u32 = 0x7010;

/// A call's node, service, buffers' length, timeout or none, and reserved
/// argument.
struct Call<'a> {
    node: Option<&'a str>,
    service: Option<&'a str>,
    room: u32,
    timed: bool,
    reserved: u32,
}

fn to<'a>(node: &'a str, service: &'a str) -> Call<'a> {
    Call { node: Some(node), service: Some(service), room: ROOM, timed: true, reserved: 0 }
}

impl Probe {
    fn name_at(&mut self, at: u32) -> (u16, u16, [u8; 4]) {
        let name = self.m.read_bytes(at, 8).unwrap();
        (u16::from_le_bytes([name[0], name[1]]), u16::from_be_bytes([name[2], name[3]]), [name[4], name[5], name[6], name[7]])
    }

    fn peer(&mut self, s: u32) -> bool {
        self.m.write_u32(LENGTH, 16);
        self.ws2("getpeername", &[s, BUF, LENGTH]) == 0
    }

    /// The probe's `by_name`.
    fn by_name(&mut self, label: &str, s: u32, call: &Call) {
        let mut text = |at: u32, text: Option<&str>| match text {
            Some(text) => {
                self.m.write_bytes(at, &[text.as_bytes(), &[0]].concat());
                at
            }
            None => 0,
        };
        let (node, service) = (text(TEXT, call.node), text(TEXT + 0x80, call.service));
        for at in [LOCAL, REMOTE] {
            self.m.write_bytes(at, &[0x55; ROOM as usize]);
            self.m.write_u32(at - 8, call.room);
        }
        // (A timeval's five seconds.)
        self.m.write_u32(TIMEOUT, 5);
        self.m.write_u32(TIMEOUT + 4, 0);
        self.ws2("WSASetLastError", &[77]);
        let timeout = if call.timed { TIMEOUT } else { 0 };
        let ok = self.ws2(CONNECT, &[s, node, service, LOCAL - 8, LOCAL, REMOTE - 8, REMOTE, timeout, call.reserved]);
        let error = self.error();
        let connected = u32::from(s != NONE && self.peer(s));
        let (local, remote) = (self.name_at(LOCAL), self.name_at(REMOTE));
        let line = format!(
            "{label} ok={ok} wsa={error} local={}/{:x}/other remote={}/{:x}/{} connected={connected}",
            self.m.read_u32(LOCAL - 8).unwrap(),
            local.0,
            self.m.read_u32(REMOTE - 8).unwrap(),
            remote.0,
            if (remote.1, remote.2) == (self.port, [127, 0, 0, 1]) { "listener" } else { "other" }
        );
        assert_eq!(line, windows(label, self.x64));
        if ok != 0 {
            // (`cbn-localhost-names0`: the loopback, the port 0.)
            assert_eq!((local.1, local.2), (0, [127, 0, 0, 1]));
        }
    }
}

#[test]
fn a_node_and_a_service_are_connected_to() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let port = p.port.to_string();
        let s = p.tcp();
        p.by_name("cbn-localhost", s, &to("localhost", &port));
        let (address, own) = p.name_of(s);
        assert!(address == [127, 0, 0, 1] && own != 0);
        // The peer has a name once the socket's context is updated.
        assert!(!p.peer(s));
        assert_eq!(p.error(), 10057);
        assert_eq!(p.ws2("setsockopt", &[s, 0xFFFF, SO_UPDATE_CONNECT_CONTEXT, 0, 0]), 0);
        assert!(p.peer(s));
        p.m.write_bytes(BUF, b"x");
        assert_eq!(p.ws2("send", &[s, BUF, 1, 0]), 1);
        let peer = p.ws2("accept", &[p.listener, 0, 0]);
        assert_eq!((p.ws2("recv", &[peer, BUF, 16, 0]), p.m.read_bytes(BUF, 1)), (1, Some(b"x".to_vec())));
        p.by_name("cbn-again", s, &to("localhost", &port));

        let s = p.tcp();
        p.by_name("cbn-address", s, &Call { timed: false, ..to("127.0.0.1", &port) });
        let s = p.tcp();
        p.by_name("cbn-room16", s, &Call { room: 16, timed: false, ..to("127.0.0.1", &port) });
        // A socket that does not wait waits for this call, and is as it
        // was after it.
        let s = p.tcp();
        p.m.write_u32(BUF, 1);
        assert_eq!(p.ws2("ioctlsocket", &[s, 0x8004_667E, BUF]), 0);
        p.by_name("cbn-nonblocking", s, &to("127.0.0.1", &port));
        assert_eq!(p.ws2("recv", &[s, BUF, 16, 0]), NONE);
        assert_eq!(p.error(), 10035);

        let s = p.tcp();
        p.m.write_bytes(TEXT, b"127.0.0.1\0");
        p.m.write_bytes(TEXT + 0x80, format!("{port}\0").as_bytes());
        p.say("cbn-nonames", CONNECT, &[s, TEXT, TEXT + 0x80, 0, 0, 0, 0, 0, 0]);
    });
}

#[test]
fn what_wsaconnectbyname_refuses() {
    both(|x64| {
        // (No name server is asked in a unit test: none has the name.)
        set_test_servers(Some(std::rc::Rc::new(|_: &str| Asked { addresses: Vec::new(), ttl: Some(0), failed: false })));
        let mut p = Probe::listening(x64);
        let port = p.port.to_string();
        let bound = p.bound();
        let closed = p.name_of(bound).1.to_string();
        // (Closed: a host socket listens from its bind on, where the
        // probe's was only bound.)
        assert_eq!(p.ws2("closesocket", &[bound]), 0);
        let node = "127.0.0.1";
        for (label, call) in [
            ("room8", Call { room: 8, ..to(node, &port) }),
            ("nonode", Call { node: None, ..to(node, &port) }),
            ("noservice", Call { service: None, ..to(node, &port) }),
            ("badservice", to(node, "nosuchservice")),
            ("badnode", to("300.300.300.300", &port)),
            ("reserved", Call { reserved: BUF, ..to(node, &port) }),
            ("refused", to(node, &closed)),
        ] {
            let s = p.tcp();
            p.by_name(&format!("cbn-{label}"), s, &call);
        }
        let udp = p.udp();
        p.by_name("cbn-udp", udp, &to(node, &port));
        p.by_name("cbn-nosocket", NONE, &to(node, &port));
        set_test_servers(None);

        let mut p = Probe::new(x64);
        p.say("no-connectbyname", CONNECT, &[NONE, 0, 0, 0, 0, 0, 0, 0, 0]);
    });
}
