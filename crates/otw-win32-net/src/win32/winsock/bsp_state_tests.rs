//! SO_BSP_STATE (#2265): `ws2265.c bsp-*` replayed, a socket in each
//! state, against what Windows printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::ws2265_tests::{both, windows, Probe, ADDRESS, BUF, LENGTH, NONE};
use crate::win32::GuestMemory;

impl Probe {
    /// The probe's `state_room`.
    fn state(&mut self, label: &str, s: u32, room: u32) {
        self.m.write_bytes(BUF, &[0x55; 256]);
        self.m.write_u32(LENGTH, room);
        self.ws2("WSASetLastError", &[0]);
        let ret = self.ws2("getsockopt", &[s, 0xFFFF, 0x1009, BUF, LENGTH]) as i32;
        let mut line = format!("{label} ret={ret} wsa={} length={}", self.error(), self.m.read_u32(LENGTH).unwrap());
        let size = self.ptr();
        if ret == 0 {
            for (index, name) in ["local", "remote"].into_iter().enumerate() {
                line += &format!(" {name}={}", self.named(BUF + index as u32 * 2 * size));
            }
            let (kind, protocol) = (self.m.read_u32(BUF + 4 * size).unwrap(), self.m.read_u32(BUF + 4 * size + 4).unwrap());
            line += &format!(" type={kind} protocol={protocol}");
        } else {
            line += &format!(" touched={}", u32::from(self.m.read_bytes(BUF, 1).unwrap() != [0x55]));
        }
        assert_eq!(line, windows(label, self.x64));
    }

    /// The probe's `address_of`: the SOCKET_ADDRESS at `at`.
    fn named(&mut self, at: u32) -> String {
        let place = self.m.read_ptr(at).unwrap() as u32;
        let length = self.m.read_u32(at + self.ptr()).unwrap();
        if place == 0 {
            return format!("null/{length}");
        }
        let name = self.m.read_bytes(place, 8).unwrap();
        let address = match name[4..8] {
            [127, 0, 0, 1] => "loopback",
            [0, 0, 0, 0] => "any",
            _ => "other",
        };
        let port = match u16::from_be_bytes([name[2], name[3]]) {
            0 => "0",
            port if port == self.port => "listener",
            _ => "other",
        };
        format!("{}/{length}/{}/{address}/{port}", place - BUF, u16::from_le_bytes([name[0], name[1]]))
    }
}

/// The local port CSADDR_INFO names (the probe prints no port).
fn local_port(p: &mut Probe) -> u16 {
    let place = p.m.read_ptr(BUF).unwrap() as u32;
    let port = p.m.read_bytes(place + 2, 2).unwrap();
    u16::from_be_bytes([port[0], port[1]])
}

#[test]
fn so_bsp_state_names_a_stream_sockets_two_ends() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let s = p.tcp();
        p.state("bsp-fresh", s, 256);
        p.bind(s);
        p.state("bsp-bound", s, 256);
        p.state("bsp-listener", p.listener, 256);
        let client = p.tcp();
        p.connect(client);
        let accepted = p.ws2("accept", &[p.listener, 0, 0]);
        assert_ne!(accepted, NONE);
        p.state("bsp-connected", client, 256);
        let named = local_port(&mut p);
        assert_eq!(named, p.name_of(client).1, "getsockname's port");
        p.state("bsp-accepted", accepted, 256);
    });
}

#[test]
fn so_bsp_state_wants_room_for_both_names() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let client = p.tcp();
        p.connect(client);
        let size = if x64 { 40 } else { 24 };
        for (label, room) in [("0", 0), ("4", 4), ("99", size - 1), ("100", size), ("116", size + 16), ("131", size + 31), ("132", size + 32)] {
            p.state(&format!("bsp-room{label}"), client, room);
        }
        p.m.write_u32(LENGTH, 256);
        assert_eq!(p.ws2("getsockopt", &[NONE, 0xFFFF, 0x1009, BUF, LENGTH]), NONE);
        assert_eq!(p.error(), 10038, "WSAENOTSOCK");
    });
}

#[test]
fn so_bsp_state_names_a_datagram_sockets_two_ends() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let s = p.udp();
        p.state("bsp-udp-fresh", s, 256);
        p.bind(s);
        p.state("bsp-udp-bound", s, 256);
        p.address(p.port);
        assert_eq!(p.ws2("connect", &[s, ADDRESS, 16]), 0);
        p.state("bsp-udp-connected", s, 256);
    });
}
