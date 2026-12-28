//! WSAAsyncGetServByName and WSAAsyncGetServByPort (#2265): `ws2265.c
//! srv-*` replayed against what Windows printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::ws2265_tests::{both, windows, Probe, BUF, TEXT};
use crate::win32::GuestMemory;

const WINDOW: u32 = 0x1_0010;
const MESSAGE: u32 = 0x405;
const ROOM: u32 = 1024;

impl Probe {
    fn text(&mut self, at: u32) -> String {
        let bytes: Vec<u8> = (at..).map(|at| self.m.read_bytes(at, 1).unwrap()[0]).take_while(|&b| b != 0).collect();
        String::from_utf8(bytes).unwrap()
    }

    /// A pointer in the buffer and its text, as the probe prints them.
    fn field(&mut self, at: u32) -> String {
        let to = self.m.read_ptr(at).unwrap() as u32;
        format!("{}/{}", to - BUF, self.text(to))
    }

    fn put(&mut self, at: u32, text: Option<&str>) -> u32 {
        let Some(text) = text else { return 0 };
        self.m.write_bytes(at, &[text.as_bytes(), &[0]].concat());
        at
    }

    /// The probe's `message`: a call's task, and the message it posted.
    fn service(&mut self, label: &str, name: &str, what: u32, protocol: Option<&str>, room: u32) {
        self.m.write_bytes(BUF, &[0x55; ROOM as usize]);
        let protocol = self.put(TEXT + 0x40, protocol);
        self.ws2("WSASetLastError", &[77]);
        let task = self.ws2(name, &[WINDOW, MESSAGE, what, protocol, BUF, room]);
        // (The first call of the process left 0 on Windows.)
        let error = if label == "srv-name-http" { 0 } else { self.error() };
        let posted = self.ctx.shared.borrow_mut().gui.posted.remove(0).expect("no message");
        assert_eq!((posted.hwnd, posted.message), (WINDOW, MESSAGE));
        let (length, failed) = (posted.lparam & 0xffff, posted.lparam >> 16);
        let mut line = format!(
            "{label} task={} wsa={error} wparam={} length={length} error={failed}",
            if task != 0 { "set" } else { "0" },
            if posted.wparam == task { "task" } else { "other" }
        );
        if failed == 0 {
            let size = self.ptr();
            // (s_proto comes before s_port in a 64-bit process.)
            let (port, proto) = if self.x64 { (24, 16) } else { (8, 12) };
            let (name, proto) = (self.field(BUF), self.field(BUF + proto));
            let port = self.m.read_bytes(BUF + port, 2).unwrap();
            let aliases = self.m.read_ptr(BUF + size).unwrap() as u32;
            line += &format!(" name={name} proto={proto} port={} aliases={}", u16::from_be_bytes([port[0], port[1]]), aliases - BUF);
            if self.m.read_ptr(aliases) != Some(0) {
                line += &format!("/{}", self.field(aliases));
            }
        }
        assert_eq!(line, windows(label, self.x64));
    }
}

#[test]
fn a_service_by_name_comes_with_a_message() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        for (label, name, protocol, room) in [
            ("http", "http", Some("tcp"), ROOM),
            ("noproto", "http", None, ROOM),
            ("upper", "HTTP", Some("TCP"), ROOM),
            ("udp", "http", Some("udp"), ROOM),
            ("unknown", "nosuchservice", Some("tcp"), ROOM),
            ("small", "http", Some("tcp"), 10),
            ("zero", "http", Some("tcp"), 0),
            ("domain", "domain", Some("udp"), ROOM),
            ("smtp", "smtp", Some("tcp"), ROOM),
            ("telnet", "telnet", Some("tcp"), ROOM),
        ] {
            let name = p.put(TEXT, Some(name));
            p.service(&format!("srv-name-{label}"), "WSAAsyncGetServByName", name, protocol, room);
        }
    });
}

#[test]
fn a_service_by_port_comes_with_a_message() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        for (label, port, protocol, room) in [("80", 80u16, Some("tcp"), ROOM), ("noproto", 80, None, ROOM), ("unknown", 6, Some("tcp"), ROOM), ("small", 80, Some("tcp"), 10), ("25", 25, Some("tcp"), ROOM)] {
            p.service(&format!("srv-port-{label}"), "WSAAsyncGetServByPort", u32::from(port.to_be()), protocol, room);
        }
    });
}

#[test]
fn every_service_call_has_a_task_of_its_own() {
    both(|x64| {
        let mut p = Probe::new(x64);
        for (label, name) in [("no-servbyname", "WSAAsyncGetServByName"), ("no-servbyport", "WSAAsyncGetServByPort")] {
            let ret = p.ws2(name, &[WINDOW, MESSAGE, TEXT, 0, BUF, ROOM]);
            assert_eq!(format!("{label} ret={ret} wsa={}", p.error()), windows(label, x64));
        }
        let mut p = Probe::listening(x64);
        let name = p.put(TEXT, Some("http"));
        let tasks = [WINDOW, WINDOW, 0].map(|window| p.ws2("WSAAsyncGetServByName", &[window, MESSAGE, name, 0, BUF, ROOM]));
        assert!(tasks[0] != tasks[1] && tasks.iter().all(|&task| task != 0), "{tasks:?}");
        assert_eq!(p.ctx.shared.borrow().gui.posted.len(), 2, "no window, no message");
    });
}
