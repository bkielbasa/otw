//! `sel2667.c`'s lines replayed step for step in a 32-bit and a 64-bit
//! process (#2667): on TCP and UDP sockets of the loopback, and on AF_UNIX
//! sockets, of which Windows printed the same (the probe's `uidle`,
//! `ulisten`, `udata` and `ufin`). Sends that would block are replayed on
//! the AF_UNIX ones alone: how much a host's TCP takes is its own affair.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::super::tests::outbound_sockets_permitted;
use super::super::ws2265_tests::{Probe, ADDRESS, BUF, LENGTH, NONE};
use super::super::{events, WinSockState};
use super::*;
use crate::win32::crt::TestDir;

const LINES: &str = include_str!("testdata/sel2667-windows.txt");
const FIONBIO: u32 = 0x8004_667E;
/// The windows, and the message before the first one's.
const WINDOWS: [u32; 3] = [0, 0x1_0040, 0x1_0042];
const MESSAGE: u32 = 0x400;

/// A line's sockets: the one selected, its peer (or a client waiting),
/// the listener.
struct Case {
    p: Probe,
    unix: bool,
    scenario: &'static str,
    s: u32,
    c: u32,
    l: u32,
    port: u16,
    events: [u32; 3],
    /// The last selection: whether WSAEventSelect's, and its event.
    recording: bool,
    event: u32,
}

/// Until `done`, five seconds at most: the host tells of what a peer did a
/// moment later.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(5), "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

impl Case {
    fn socket(&mut self) -> u32 {
        let family = if self.unix { 1 } else { 2 };
        self.p.ws2("socket", &[family, 1, 0])
    }

    /// The listener's name at ADDRESS: its length.
    fn name(&mut self, port: u16) -> u32 {
        if self.unix {
            let mut name = format!("\x01\0sel{port}-{}", u32::from(self.p.x64)).into_bytes();
            name.resize(110, 0);
            self.p.m.write_bytes(ADDRESS, &name);
            110
        } else {
            self.p.address(port);
            16
        }
    }

    fn client(&mut self) -> u32 {
        let c = self.socket();
        let length = self.name(self.port);
        assert_eq!(self.p.ws2("connect", &[c, ADDRESS, length]), 0);
        c
    }

    fn nonblocking(&mut self, s: u32) {
        self.p.m.write_u32(BUF, 1);
        assert_eq!(self.p.ws2("ioctlsocket", &[s, FIONBIO, BUF]), 0);
    }

    fn send(&mut self, s: u32, text: &[u8]) {
        self.p.m.write_bytes(BUF, text);
        assert_eq!(self.p.ws2("send", &[s, BUF, text.len() as u32, 0]), text.len() as u32);
    }

    /// What a host socket of the case is ready for.
    fn ready(&self, s: u32) -> events::Ready {
        let mut shared = self.p.ctx.shared.borrow_mut();
        events::ready(shared.ext.get_mut::<WinSockState>().sockets.get_mut(&s).unwrap(), "", true)
    }

    /// Until a host socket `is` as the step left it (an AF_UNIX one is at
    /// once).
    fn arrived(&self, s: u32, is: impl Fn(&events::Ready) -> bool) {
        if !self.unix {
            until(self.scenario, || is(&self.ready(s)));
        }
    }

    /// The probe's `make`; an AF_UNIX listener's file has the line's
    /// `number`.
    fn new(x64: bool, unix: bool, scenario: &'static str, number: u16) -> Self {
        let mut p = Probe::new(x64);
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        let events = [0, p.ws2("WSACreateEvent", &[]), p.ws2("WSACreateEvent", &[])];
        let mut case = Self { p, unix, scenario, s: 0, c: 0, l: 0, port: 0, events, recording: false, event: 0 };
        let l = case.socket();
        if unix {
            case.port = number;
        }
        let length = case.name(case.port);
        assert_eq!(case.p.ws2("bind", &[l, ADDRESS, length]), 0);
        assert_eq!(case.p.ws2("listen", &[l, 8]), 0);
        case.l = l;
        if !unix {
            case.port = case.p.name_of(l).1;
        }
        match scenario {
            "new" | "refused" => case.s = case.socket(),
            "accepted" => {}
            "listen" => {
                case.s = l;
                case.l = case.client();
                case.c = case.client();
                case.arrived(l, |r| r.pending == 2);
            }
            "udp" => {
                case.s = case.p.udp();
                case.p.bind(case.s);
                let port = case.p.name_of(case.s).1;
                case.c = case.p.udp();
                case.p.address(port);
                assert_eq!(case.p.ws2("connect", &[case.c, ADDRESS, 16]), 0);
                case.send(case.c, b"abcd");
                case.arrived(case.s, |r| r.read);
            }
            _ => {
                case.s = case.client();
                case.c = case.p.ws2("accept", &[l, 0, 0]);
                assert_ne!(case.c, NONE);
                if scenario == "taken" {
                    std::mem::swap(&mut case.s, &mut case.c);
                }
                if matches!(scenario, "data" | "datafin") {
                    case.send(case.c, b"abcd");
                }
                if scenario == "reset" {
                    case.p.m.write_bytes(BUF, &[1, 0, 0, 0]);
                    assert_eq!(case.p.ws2("setsockopt", &[case.c, 0xFFFF, 0x80, BUF, 4]), 0);
                }
                if matches!(scenario, "fin" | "datafin" | "reset") {
                    assert_eq!(case.p.ws2("closesocket", &[case.c]), 0);
                }
                if scenario == "blocked" {
                    case.fill();
                }
                case.arrived(case.s, |r| match scenario {
                    "data" => r.bytes == 4,
                    "fin" => r.hup,
                    "datafin" => r.bytes == 4 && r.hup,
                    "reset" => r.error,
                    _ => true,
                });
            }
        }
        case
    }

    fn fill(&mut self) {
        assert!(self.unix);
        self.nonblocking(self.s);
        while self.p.ws2("send", &[self.s, BUF, 0x8000, 0]) != NONE {}
        assert_eq!(self.p.error(), WSAEWOULDBLOCK);
    }

    fn drain(&mut self) {
        self.nonblocking(self.c);
        while self.p.ws2("recv", &[self.c, BUF, 0x8000, 0]) != NONE {}
        assert_eq!(self.p.error(), WSAEWOULDBLOCK);
    }

    /// E1.3f, A12.3f, A10.0 of `s`.
    fn select(&mut self, s: u32, step: &str) {
        let (what, events) = step.split_once('.').unwrap();
        let events = u32::from_str_radix(events, 16).unwrap();
        let digit = |at: usize| (what.as_bytes()[at] - b'0') as usize;
        self.recording = what.starts_with('E');
        let result = if self.recording {
            self.event = self.events[digit(1)];
            self.p.ws2("WSAEventSelect", &[s, self.event, events])
        } else {
            let message = if digit(2) == 0 { 0 } else { MESSAGE + digit(2) as u32 };
            self.p.ws2("WSAAsyncSelect", &[s, WINDOWS[digit(1)], message, events])
        };
        assert_eq!(result, 0, "{step}");
    }

    fn connect(&mut self, port: u16) -> String {
        let length = self.name(port);
        let result = self.p.ws2("connect", &[self.s, ADDRESS, length]) as i32;
        format!("(ret={result} wsa={}) ", if result == 0 { 0 } else { self.p.error() })
    }

    /// A step: what the probe prints of the call itself.
    fn step(&mut self, step: &str) -> String {
        match step {
            "recv1" | "recv4" => {
                self.p.ws2("recv", &[self.s, BUF, u32::from(step.as_bytes()[4] - b'0'), 0]);
            }
            "send1" => self.send(self.s, b"x"),
            "data" => {
                let before = if self.unix { 0 } else { self.ready(self.s).bytes };
                self.send(self.c, b"efgh");
                self.arrived(self.s, |r| r.bytes > before);
            }
            "accept" => {
                let accepted = self.p.ws2("accept", &[self.s, 0, 0]);
                if accepted != NONE {
                    self.p.ws2("closesocket", &[accepted]);
                }
            }
            "fill" => self.fill(),
            "drain" => self.drain(),
            "conn" => return self.connect(self.port),
            "bad" => {
                let free = self.p.bound();
                let port = self.p.name_of(free).1;
                self.p.ws2("closesocket", &[free]);
                return self.connect(port);
            }
            // (What the probe waits for is there already.)
            "wait" => {}
            _ if self.scenario == "accepted" && self.s == 0 => {
                // The listener is selected, what it accepts inherits it.
                self.select(self.l, step);
                self.c = self.client();
                self.arrived(self.l, |r| r.pending == 1);
                self.poll();
                self.messages();
                if self.recording {
                    self.p.ws2("WSAEnumNetworkEvents", &[self.l, self.event, LENGTH]);
                }
                self.s = self.p.ws2("accept", &[self.l, 0, 0]);
                assert_ne!(self.s, NONE);
            }
            _ => self.select(self.s, step),
        }
        String::new()
    }

    /// The leaf's poll, as a program's next call or wait makes it.
    fn poll(&mut self) {
        if let Some(selections) = self.p.ctx.shared.borrow_mut().ext.find_mut::<events::Selections>() {
            selections.looked = None;
        }
        crate::win32::dlls::registry::poll(&self.p.ctx, &mut self.p.m);
    }

    /// The socket's messages posted, as the probe prints them.
    fn messages(&mut self) -> String {
        let posted: Vec<_> = self.p.ctx.shared.borrow_mut().gui.posted.drain(..).filter(|m| m.wparam == self.s).collect();
        let shown = posted.iter().map(|m| {
            let error = if m.lparam >> 16 != 0 { format!("!{}", m.lparam >> 16) } else { String::new() };
            format!("{}{}.{:x}{error}", WINDOWS.iter().position(|&w| w == m.hwnd).unwrap(), m.message - MESSAGE, m.lparam & 0xffff)
        });
        shown.collect::<Vec<_>>().join(",")
    }

    /// The probe's `look`.
    fn look(&mut self) -> String {
        self.poll();
        let signaled = [self.events[1], self.events[2]].map(|event| u32::from(self.p.call("KERNEL32.dll", "WaitForSingleObject", &[event, 0]) == 0));
        let mut told = String::from("-");
        if self.recording {
            assert_eq!(self.p.ws2("WSAEnumNetworkEvents", &[self.s, self.event, LENGTH]), 0);
            let events = self.p.m.read_u32(LENGTH).unwrap();
            told = format!("{events:02x}");
            let mut before = '/';
            for at in (0..10).filter(|at| events & (1 << at) != 0) {
                let error = self.p.m.read_u32(LENGTH + 4 + 4 * at).unwrap();
                if error != 0 {
                    told += &format!("{before}{:x}!{error}", 1 << at);
                    before = ',';
                }
            }
        }
        format!("{}{}:{told}:{}", signaled[0], signaled[1], self.messages())
    }
}

/// Every line `wanted` replayed.
fn replay(x64: bool, unix: bool, wanted: impl Fn(&str, &str) -> bool) -> usize {
    let mut replayed = 0;
    for line in LINES.lines().filter(|line| !line.starts_with('#')) {
        let (scenario, steps) = line.split_once(" | ").unwrap();
        if !wanted(scenario, steps) {
            continue;
        }
        let mut case = Case::new(x64, unix, scenario, replayed as u16);
        let mut got = scenario.to_string();
        for step in steps.split(" | ") {
            let step = step.split(' ').next().unwrap();
            let (name, looked) = step.strip_suffix('~').map_or((step, true), |name| (name, false));
            let said = case.step(name);
            got += &if looked { format!(" | {step} > {said}{}", case.look()) } else { format!(" | {step} {said}") };
        }
        assert_eq!(got.trim_end(), line.trim_end(), "x64 {x64} AF_UNIX {unix}");
        for s in [case.s, case.c, case.l] {
            case.p.ws2("closesocket", &[s]);
        }
        replayed += 1;
    }
    replayed
}

/// Whether sends of the line's would block.
fn fills(scenario: &str, steps: &str) -> bool {
    scenario == "blocked" || steps.contains("fill")
}

#[test]
fn a_host_socket_selected_again_is_told_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        assert!(replay(x64, false, |scenario, steps| !fills(scenario, steps)) > 100);
    }
}

#[test]
fn an_af_unix_socket_selected_again_is_told_as_on_windows() {
    let _drive = TestDir::drive("sel2667");
    for x64 in [false, true] {
        assert!(replay(x64, true, |scenario, _| matches!(scenario, "idle" | "listen" | "data" | "fin" | "blocked")) > 80);
    }
}

/// What Qt 6 does before its TLS hello (the trace of #2667): the FD_WRITE
/// it waits for comes, once.
#[test]
fn fd_write_comes_after_the_socket_was_selected_off_and_on() {
    let mut sel = Selection::new();
    let notify = Some(Notify::Message { window: WINDOWS[1], message: MESSAGE });
    let events = |notices: Vec<Notice>| notices.iter().map(|n| n.event).collect::<Vec<_>>();
    sel.select(notify, 0x12, 4, false);
    sel.connect_started();
    assert!(sel.look(&Now::default()).is_empty());
    let connected = Now { write: true, connect: Some(0), ..Now::default() };
    assert_eq!(events(sel.look(&connected)), [0x10, 0x02]);
    sel.select(notify, 0, 4, false);
    assert!(sel.look(&connected).is_empty());
    sel.select(notify, 0x3b, 4, false);
    assert_eq!(events(sel.look(&connected)), [0x02]);
    assert!(sel.look(&connected).is_empty());
}
