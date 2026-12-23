//! The extension functions (#1531): `bind1246.c ex1531` replayed in a
//! 32-bit and a 64-bit process, the peers host sockets on loopback, line
//! for line against what Windows printed (`testdata/ex1531-windows.txt`:
//! the 64-bit run's lines, then the 32-bit run's that differ, `x86:`
//! before them). This file: the probe's helpers and the lookup.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

pub(super) use crate::win32::winsock::tests::outbound_sockets_permitted;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::nt6::testing::{call32, x64 as process64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/ex1531-windows.txt");

/// Where the probe keeps things in the process's memory.
pub(super) const BUF: u32 = 0x7000;
pub(super) const TEXT: u32 = 0x7400;
pub(super) const ADDRESS: u32 = 0x6400;
pub(super) const FROM: u32 = 0x6440;
pub(super) const LEN: u32 = 0x6480;
pub(super) const N: u32 = 0x6484;
pub(super) const FLAGS: u32 = 0x6488;
pub(super) const VALUE: u32 = 0x6490;
pub(super) const WSABUF: u32 = 0x6500;
pub(super) const MSG: u32 = 0x6580;
const OUT: u32 = 0x6600;
const OVS: u32 = 0x8000;
pub(super) const DEAD: u32 = 0xdead;
const THUNKS: u32 = 0x7F00_0000;

/// What Windows printed for `label` (`ex-` and the label, then a space or
/// `=`), in a process of this size.
pub(super) fn windows(label: &str, x64: bool) -> &'static str {
    windows_nth(label, x64, 0)
}

/// The `nth` line Windows printed for `label` (`windows`).
pub(super) fn windows_nth(label: &str, x64: bool, nth: usize) -> &'static str {
    let ours = |line: &&str| line.strip_prefix("ex-").and_then(|rest| rest.strip_prefix(label)).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '=']));
    let x86 = (!x64).then(|| WINDOWS.lines().filter_map(|line| line.strip_prefix("x86:")).filter(ours).nth(nth)).flatten();
    x86.or_else(|| WINDOWS.lines().filter(ours).nth(nth)).unwrap_or_else(|| panic!("{label}"))
}

/// The probe's process.
pub(super) struct P {
    pub ctx: ApiContext,
    pub m: Sparse,
    pub x64: bool,
    pub port: u32,
    pub line: String,
    pub ret: i32,
    pub gle: u32,
    next: u32,
}

impl P {
    pub fn new(x64: bool) -> Self {
        let (mut ctx, m) = if x64 { process64() } else { x86() };
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), THUNKS)].into_iter().collect());
        let mut p = Self { ctx, m, x64, port: 0, line: String::new(), ret: 0, gle: 0, next: 0 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p.port = p.k32("CreateIoCompletionPort", &[u64::MAX, 0, 0, 0]);
        p
    }

    pub fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    /// A call as the program's import makes it.
    pub fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        if self.x64 {
            let args = Args::new(args.to_vec(), true);
            let outcome = crate::win32::x64::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
            outcome.wide.map_or(outcome.value, |wide| wide as u32)
        } else {
            let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            call32(&self.ctx, &mut self.m, dll, name, &args) as u32
        }
    }

    pub fn ws2(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("ws2_32.dll", name, args)
    }

    pub fn k32(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("KERNEL32.dll", name, args)
    }

    pub fn ms(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("mswsock.dll", name, args)
    }

    /// An OVERLAPPED no case used before (`event` its hEvent).
    pub fn fresh(&mut self, event: u32) -> u32 {
        let ov = OVS + self.next * 32;
        self.next += 1;
        self.m.write_bytes(ov, &[0; 32]).unwrap();
        self.m.write_ptr(ov + 2 * self.ptr() + 8, u64::from(event)).unwrap();
        ov
    }

    pub fn internal(&mut self, ov: u32) -> u64 {
        self.m.read_ptr(ov).unwrap()
    }

    pub fn high(&mut self, ov: u32) -> u64 {
        let at = ov + self.ptr();
        self.m.read_ptr(at).unwrap()
    }

    /// The probe's x_bool and x_int: the result and WSAGetLastError.
    pub fn x_bool(&mut self, ret: u32) {
        self.ret = ret as i32;
        self.gle = if ret != 0 { 0 } else { self.ws2("WSAGetLastError", &[]) };
    }

    pub fn x_int(&mut self, ret: u32) {
        self.ret = ret as i32;
        self.gle = if ret != 0 { self.ws2("WSAGetLastError", &[]) } else { 0 };
    }

    /// The probe's x_line.
    pub fn x_line(&mut self, label: &str, ov: u32) {
        let (n, internal) = (self.m.read_u32(N).unwrap(), self.internal(ov));
        self.line = format!("ex-{label} ret={} gle={} n={n} internal={internal:#x} ", self.ret, self.gle);
    }

    pub fn say(&mut self, text: &str) {
        self.line.push_str(text);
    }

    pub fn check(&mut self, label: &str) {
        assert_eq!(self.line.trim_end(), windows(label, self.x64), "{label}, {} bits", self.ptr() * 8);
        self.line.clear();
    }

    /// The leaves' poll, as the process's waits make it, for `ms`.
    pub fn run_for(&mut self, ms: u64) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(ms) {
            crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The probe's x_pkt: `ov`'s packet within `ms` (after 100 ms and
    /// "before=" if `before`).
    pub fn pkt(&mut self, ov: u32, ms: u64, before: bool) {
        if before {
            self.run_for(60);
            let internal = self.internal(ov);
            self.say(&format!("before={internal:#x} "));
        }
        let started = Instant::now();
        loop {
            crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
            self.m.write_u32(OUT, DEAD).unwrap();
            self.m.write_ptr(OUT + 8, 0).unwrap();
            self.m.write_ptr(OUT + 16, 0).unwrap();
            let ok = self.k32("GetQueuedCompletionStatus", &[u64::from(self.port), u64::from(OUT), u64::from(OUT + 8), u64::from(OUT + 16), 0]);
            let error = self.ctx.shared.borrow().last_error;
            let got = self.m.read_ptr(OUT + 16).unwrap() as u32;
            if ok == 0 && got == 0 {
                if started.elapsed() > Duration::from_millis(ms.min(1000)) {
                    self.say("pkt none");
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let (bytes, key) = (self.m.read_u32(OUT).unwrap(), self.m.read_ptr(OUT + 8).unwrap());
            if got != ov {
                self.say(&format!("stray(case={} ok={ok} gle={error} bytes={bytes} key={key:#x}) ", (got - OVS) / 32));
                continue;
            }
            let (internal, high) = (self.internal(ov), self.high(ov));
            let error = if ok != 0 { 0 } else { error };
            self.say(&format!("pkt ok={ok} gle={error} bytes={bytes} key={key:#x} ov=same internal={internal:#x} high={high}"));
            return;
        }
    }

    /// A socket of overlapped I/O (SOCK_STREAM 1, SOCK_DGRAM 2), bound to
    /// the port with `key` (0: not bound).
    pub fn socket(&mut self, kind: u64, key: u64) -> u32 {
        let s = self.ws2("WSASocketA", &[2, kind, if kind == 1 { 6 } else { 17 }, 0, 0, 1]);
        if key != 0 {
            assert_eq!(self.k32("CreateIoCompletionPort", &[u64::from(s), u64::from(self.port), key, 0]), self.port);
        }
        s
    }

    pub fn put_address(&mut self, at: u32, address: SocketAddrV4) {
        let mut bytes = vec![2, 0];
        bytes.extend(address.port().to_be_bytes());
        bytes.extend(address.ip().octets());
        bytes.extend([0; 8]);
        self.m.write_bytes(at, &bytes).unwrap();
    }

    pub fn bind(&mut self, s: u32, address: SocketAddrV4) {
        self.put_address(ADDRESS, address);
        assert_eq!(self.ws2("bind", &[u64::from(s), u64::from(ADDRESS), 16]), 0);
    }

    /// A socket's name or its peer's.
    pub fn name(&mut self, s: u32, peer: bool) -> Option<SocketAddrV4> {
        self.m.write_u32(LEN, 16).unwrap();
        let ret = self.ws2(if peer { "getpeername" } else { "getsockname" }, &[u64::from(s), u64::from(FROM), u64::from(LEN)]);
        (ret == 0).then(|| {
            let b = self.m.read_bytes(FROM, 8).unwrap();
            SocketAddrV4::new([b[4], b[5], b[6], b[7]].into(), u16::from_be_bytes([b[2], b[3]]))
        })
    }

    /// The probe's x_listener: listening on 127.0.0.1, bound to the port.
    pub fn listener(&mut self, key: u64) -> (u32, SocketAddrV4) {
        let l = self.socket(1, key);
        self.bind(l, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
        assert_eq!(self.ws2("listen", &[u64::from(l), 8]), 0);
        let address = self.name(l, false).unwrap();
        (l, address)
    }

    /// The probe's names: "R/G" of getpeername and getsockname, and
    /// whether the port is the one wanted (`own` 0: any).
    pub fn names(&mut self, label: &str, s: u32, peer: u16, own: u16) {
        let mut text = String::new();
        for (which, want) in [("peer", Some(peer)), ("name", (own != 0).then_some(own))] {
            let got = self.name(s, which == "peer");
            let error = if got.is_some() { 0 } else { self.ws2("WSAGetLastError", &[]) };
            text.push_str(&format!("{}{label}-{which}={}/{error}", if which == "name" { " " } else { "" }, if got.is_some() { 0 } else { -1 }));
            if let Some(got) = got {
                text.push_str(&format!("/{}", u8::from(want.is_none_or(|w| w == got.port()))));
            }
        }
        self.say(&format!("{text} "));
    }

    /// The probe's connect_time.
    pub fn connect_time(&mut self, label: &str, s: u32) {
        self.m.write_u32(VALUE, DEAD).unwrap();
        self.m.write_u32(LEN, 4).unwrap();
        let r = self.ws2("getsockopt", &[u64::from(s), 0xFFFF, 0x700C, u64::from(VALUE), u64::from(LEN)]);
        let error = if r != 0 { self.ws2("WSAGetLastError", &[]) } else { 0 };
        let (value, length) = (self.m.read_u32(VALUE).unwrap(), self.m.read_u32(LEN).unwrap());
        self.say(&format!("{label}={}/{error}/{value:#x}/{length} ", r as i32));
    }

    /// WSAIoctl(SIO_GET_EXTENSION_FUNCTION_POINTER) of `guid`: the pointer.
    pub fn lookup(&mut self, label: &str, s: u32, guid: Option<[u8; 16]>, room: u32) -> u64 {
        if let Some(guid) = guid {
            self.m.write_bytes(TEXT, &guid).unwrap();
        }
        self.m.write_ptr(VALUE, 0).unwrap();
        self.m.write_u32(N, DEAD).unwrap();
        let input = if guid.is_some() { u64::from(TEXT) } else { 0 };
        let r = self.ws2("WSAIoctl", &[u64::from(s), 0xC800_0006, input, if guid.is_some() { 16 } else { 0 }, u64::from(VALUE), u64::from(room), u64::from(N), 0, 0]);
        let error = if r != 0 { self.ws2("WSAGetLastError", &[]) } else { 0 };
        let (got, pointer) = (self.m.read_u32(N).unwrap(), self.m.read_ptr(VALUE).unwrap());
        self.line = format!("ex-ptr-{label} ret={} gle={error} got={got}", r as i32);
        if guid.is_some() {
            self.say(&format!(" null={}", u8::from(pointer == 0)));
        }
        self.check(&format!("ptr-{label}"));
        pointer
    }

    /// A dump as the probe's: the listener's port as LLLL, the peer's as
    /// RRRR.
    pub fn dump(&mut self, label: &str, at: u32, length: u32, local: u16, remote: u16) {
        let bytes = self.m.read_bytes(at, length as usize).unwrap();
        let mut text = format!("{label}=");
        let mut i = 0;
        while i < bytes.len() {
            let two = (i + 1 < bytes.len()).then(|| u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            if local != 0 && two == Some(local) {
                text.push_str("LLLL");
                i += 2;
            } else if remote != 0 && two == Some(remote) {
                text.push_str("RRRR");
                i += 2;
            } else {
                text.push_str(&format!("{:02x}", bytes[i]));
                i += 1;
            }
        }
        self.say(&format!("{text} "));
    }
}

/// A host client connected to the guest's listener, and its port.
pub(super) fn client(to: SocketAddrV4) -> (TcpStream, u16) {
    let c = TcpStream::connect(to).unwrap();
    let port = c.local_addr().unwrap().port();
    (c, port)
}

/// A host UDP socket on loopback.
pub(super) fn udp() -> (UdpSocket, SocketAddrV4) {
    let v = UdpSocket::bind("127.0.0.1:0").unwrap();
    let std::net::SocketAddr::V4(address) = v.local_addr().unwrap() else { unreachable!() };
    (v, address)
}

/// A host listener on loopback.
pub(super) fn host_listener() -> (TcpListener, SocketAddrV4) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let std::net::SocketAddr::V4(address) = l.local_addr().unwrap() else { unreachable!() };
    (l, address)
}

/// The GUIDs OTW knows are the SDK's, as Windows printed them.
#[test]
fn the_extension_guids_are_the_sdks() {
    for (guid, _, function) in super::FUNCTIONS {
        let label = format!("guid-{}", function.to_ascii_lowercase());
        let hex: String = guid.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(format!("ex-{label} bytes={hex}"), windows(&label, true));
    }
}

fn lookups(x64: bool) {
    let mut p = P::new(x64);
    let (t, u) = (p.socket(1, 0), p.socket(2, 0));
    let ptr = p.ptr();
    for (guid, _, function) in super::FUNCTIONS {
        let pointer = p.lookup(&function.to_ascii_lowercase(), t, Some(guid), ptr);
        // The pointer calls the function: a thunk of it.
        let index = ((pointer as u32 - THUNKS) / crate::kernel::iat::THUNK_STRIDE) as usize;
        let target = p.ctx.shared.borrow().dynamic_imports[index].1.clone();
        assert_eq!(target, function);
    }
    let unknown = [0x78, 0x56, 0x34, 0x12, 1, 0, 2, 0, 3, 4, 5, 6, 7, 8, 9, 10];
    p.lookup("unknown", t, Some(unknown), ptr);
    p.lookup("short", t, Some(super::FUNCTIONS[0].0), 2);
    p.lookup("udp-acceptex", u, Some(super::FUNCTIONS[0].0), ptr);
    p.lookup("udp-connectex", u, Some(super::FUNCTIONS[1].0), ptr);
    p.lookup("udp-wsarecvmsg", u, Some(super::FUNCTIONS[6].0), ptr);
    p.lookup("no-guid", t, None, ptr);
    p.connect_time("ex-time-fresh", t);
    p.check("time-fresh");
}

#[test]
fn the_lookup_hands_out_each_function_as_windows_does_32() {
    lookups(false);
}

#[test]
fn the_lookup_hands_out_each_function_as_windows_does_64() {
    lookups(true);
}
