//! Sockets handed to another process (#1551): `bind1246.c share1551` and
//! `sock1529`'s children replayed with a 32-bit and a 64-bit parent and
//! child over real loopback, line for line against what Windows printed
//! (the `share-` and child lines of `bind1246-windows.txt`). The child is
//! a process of its own (`spawn::prepare`), its calls made in turn with its
//! parent's on the test's thread.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use super::super::tests::outbound_sockets_permitted;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, ApiContext, GuestMemory, ImportName, LaunchOptions};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/bind1246-windows.txt");

const WSADATA: u32 = 0x5000;
const OV: u32 = 0x6000;
const N: u32 = 0x6200;
const OUT: u32 = 0x6300;
const ADDRESS: u32 = 0x6400;
const WSABUF: u32 = 0x6500;
const BUF: u32 = 0x7000;
const TEXT: u32 = 0x7200;
const INFO: u32 = 0x8000;
const INFO_W: u32 = 0x8400;
const FROM_PROTOCOL_INFO: u32 = u32::MAX;
const FIONBIO: u32 = 0x8004_667E;
const SO_RCVTIMEO: u32 = 0x1006;
const SO_TYPE: u32 = 0x1008;
const SOL_SOCKET: u32 = 0xFFFF;
const DUPLICATE_CLOSE_SOURCE: u64 = 1;
const DUPLICATE_SAME_ACCESS: u64 = 2;

/// What Windows printed for the line that starts `label` (a space after).
fn windows(label: &str) -> &'static str {
    let prefix = format!("{label} ");
    WINDOWS.lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"))
}

/// A process: its state and memory.
struct Proc {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Proc {
    fn parent(x64: bool) -> Self {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = pid;
        }
        Self::started(ctx, x64)
    }

    fn started(ctx: ApiContext, x64: bool) -> Self {
        let mut p = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, WSADATA]), 0);
        p
    }

    /// A child it starts with `options` (its CreateProcess).
    fn child(&self, options: LaunchOptions) -> Self {
        let mut started = crate::win32::spawn::prepare(&self.ctx, b"C:\\BIND1246.EXE", b"bind1246 share-child", b"", options, true);
        let ctx = ApiContext { shared: started.state(), ..Default::default() };
        ctx.shared.borrow_mut().x64 = self.x64;
        Self::started(ctx, self.x64)
    }

    /// It ends: what it had goes.
    fn end(self) {
        crate::win32::spawn::ended(&self.ctx.shared, 0);
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// A handle of its own to process `pid`.
    fn process(&self, pid: u32) -> u64 {
        u64::from(kobj::with(|k| k.process_handle(self.pid(), pid)).unwrap())
    }

    fn me(&self) -> u64 {
        if self.x64 { u64::MAX } else { u64::from(u32::MAX) }
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn wsa_error(&self) -> u32 {
        self.ctx.shared.borrow().ext.get::<super::WinSockState>().last_error
    }

    /// `name` of `dll`: its value and the last error after.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0).unwrap();
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        let error = if self.x64 { self.m.read_u32(teb + crate::win32::native::TEB_LAST_ERROR).unwrap() } else { self.ctx.shared.borrow().last_error };
        (value, error)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("KERNEL32.dll", name, args)
    }

    /// A guest socket (WSASocket's `flags`) connected to `listener`, and
    /// its host peer.
    fn connected(&mut self, listener: &TcpListener, flags: u32) -> (u32, TcpStream) {
        let s = self.ws2("WSASocketA", &[2, 1, 6, 0, 0, flags]);
        self.address(listener.local_addr().unwrap().port());
        assert_eq!(self.ws2("connect", &[s, ADDRESS, 16]), 0);
        let (c, _) = listener.accept().unwrap();
        (s, c)
    }

    fn address(&mut self, port: u16) {
        let mut address = vec![2, 0];
        address.extend(port.to_be_bytes());
        address.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &address).unwrap();
    }

    fn send(&mut self, s: u32, text: &str) -> i32 {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        self.ws2("send", &[s, TEXT, text.len() as u32, 0]) as i32
    }

    /// recv into BUF: its value, its error, what came.
    fn recv(&mut self, s: u32) -> (i32, u32, String) {
        self.m.write_bytes(BUF, &[0; 16]).unwrap();
        let r = self.ws2("recv", &[s, BUF, 15, 0]) as i32;
        (r, if r < 0 { self.wsa_error() } else { 0 }, if r > 0 { self.text(BUF) } else { String::new() })
    }

    fn text(&mut self, at: u32) -> String {
        let bytes = self.m.read_bytes(at, 64).unwrap();
        String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(64)]).into_owned()
    }

    fn set_option(&mut self, s: u32, option: u32, value: u32) {
        self.m.write_u32(OUT, value).unwrap();
        assert_eq!(self.ws2("setsockopt", &[s, SOL_SOCKET, option, OUT, 4]), 0);
    }

    fn option(&mut self, s: u32, option: u32) -> (u32, u32) {
        self.m.write_u32(OUT, 0).unwrap();
        self.m.write_u32(OUT + 4, 4).unwrap();
        let r = self.ws2("getsockopt", &[s, SOL_SOCKET, option, OUT, OUT + 4]);
        (r, self.m.read_u32(OUT).unwrap())
    }

    fn nonblocking(&mut self, s: u32, on: bool) {
        self.m.write_u32(OUT, u32::from(on)).unwrap();
        assert_eq!(self.ws2("ioctlsocket", &[s, FIONBIO, OUT]), 0);
    }

    /// GetHandleInformation's flags.
    fn flags(&mut self, handle: u64) -> u32 {
        self.m.write_u32(OUT, 0xdead).unwrap();
        self.k32("GetHandleInformation", &[handle, u64::from(OUT)]);
        self.m.read_u32(OUT).unwrap()
    }

    /// DuplicateHandle(this process, `s`, `process`, &new, 0, `inherit`,
    /// `options`): its value and the copy.
    fn duplicate_into(&mut self, s: u32, process: u64, inherit: bool, options: u64) -> (u64, u32) {
        let _ = self.m.write_ptr(OUT + 8, 0);
        let (ret, _) = self.k32("DuplicateHandle", &[self.me(), u64::from(s), process, u64::from(OUT + 8), 0, u64::from(inherit), options]);
        (ret, self.m.read_ptr(OUT + 8).unwrap() as u32)
    }

    /// The probe's `share_state` of `s` in this process (the child).
    fn share_state(&mut self, label: &str, s: u32) {
        let (r, kind) = self.option(s, SO_TYPE);
        let (_, ms) = self.option(s, SO_RCVTIMEO);
        self.m.write_u32(OUT + 8, 16).unwrap();
        let name = self.ws2("getsockname", &[s, ADDRESS, OUT + 8]) as i32;
        let port = u16::from_be_bytes(self.m.read_bytes(ADDRESS + 2, 2).unwrap().try_into().unwrap());
        self.m.write_u32(OUT + 8, 16).unwrap();
        let peer = self.ws2("getpeername", &[s, ADDRESS, OUT + 8]) as i32;
        assert_eq!(
            format!("share-{label}-opts ret={r} type={kind} rcvtimeo={ms} name={name} port={} peer={peer}", u8::from(port != 0)),
            windows(&format!("share-{label}-opts"))
        );
        settle();
        let (r, gle, got) = self.recv(s);
        assert_eq!(format!("share-{label}-recv ret={r} gle={gle} got={got}"), windows(&format!("share-{label}-recv")));
        let started = Instant::now();
        let (r, gle, _) = self.recv(s);
        let t = started.elapsed().as_millis();
        let waited = if t < 150 { "0" } else if t < 450 { "300" } else if t < 900 { "555" } else { "long" };
        assert_eq!(format!("share-{label}-recv-empty ret={r} gle={gle} waited={waited}"), windows(&format!("share-{label}-recv-empty")));
    }
}

fn inheriting(std_handles: Option<[u32; 3]>) -> LaunchOptions {
    LaunchOptions { inherit: true, std_handles, ..Default::default() }
}

/// What a moment takes on the host's loopback.
fn settle() {
    std::thread::sleep(Duration::from_millis(30));
}

/// The probe's `share_peer` (and `child_line`): what the host peer
/// received until a '|' or a moment went by.
fn peer(c: &mut TcpStream) -> String {
    c.set_read_timeout(Some(Duration::from_millis(250))).unwrap();
    let mut got = Vec::new();
    let mut buffer = [0; 256];
    let mut ret = None;
    while !got.contains(&b'|') {
        match c.read(&mut buffer) {
            Ok(n) => {
                ret.get_or_insert(n);
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buffer[..n]);
            }
            Err(_) => break,
        }
    }
    match ret {
        Some(n) => format!("ret={n} gle=0 got={}", String::from_utf8_lossy(&got)),
        None => "ret=-1 gle=10060 got=".to_owned(),
    }
}

/// Whether the host peer sees the connection's end (not: it stays open).
fn ended(c: &mut TcpStream) -> bool {
    c.set_read_timeout(Some(Duration::from_millis(150))).unwrap();
    c.read(&mut [0; 16]).is_ok_and(|n| n == 0)
}

fn send(c: &mut TcpStream, text: &str) {
    c.write_all(text.as_bytes()).unwrap();
    settle();
}

/// The probe's `sock_child`: its standard input and output are its
/// parent's socket; it says what it saw on it.
fn sock_child(child: &mut Proc) {
    let input = child.k32("GetStdHandle", &[(-10i64) as u64]).0 & 0xFFFF_FFFF;
    let output = child.k32("GetStdHandle", &[(-11i64) as u64]).0 & 0xFFFF_FFFF;
    let kind = child.k32("GetFileType", &[input]).0;
    let flags = child.flags(input);
    child.m.write_bytes(BUF, &[0; 16]).unwrap();
    let read = child.k32("ReadFile", &[input, u64::from(BUF), 2, u64::from(N), 0]).0;
    let buf = if read != 0 { child.text(BUF) } else { String::new() };
    let sent = child.send(input as u32, "sd");
    let gle = if sent < 0 { child.wsa_error() } else { 0 };
    let line = format!("type={kind} flags={flags} read={read}:{buf} send={sent} gle={gle} same={}|", u8::from(input == output));
    child.m.write_bytes(TEXT, line.as_bytes()).unwrap();
    child.k32("WriteFile", &[output, u64::from(TEXT), line.len() as u64, u64::from(N), 0]);
}

/// A child given an overlapped socket and one made without overlapped I/O
/// as its standard input and output with bInheritHandles: ReadFile and
/// WriteFile fail on the first (its `send` works), work on the second, as
/// on Windows (`sock-child`, `sock-sync-child`).
#[test]
fn a_child_given_a_socket_as_its_standard_handles_answers_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    for x64 in [false, true] {
        let mut parent = Proc::parent(x64);
        for (label, flags) in [("sock-child", 1), ("sock-sync-child", 0)] {
            let (s, mut c) = parent.connected(&listener, flags);
            send(&mut c, "in");
            let mut child = parent.child(inheriting(Some([s, s, 0])));
            sock_child(&mut child);
            child.end();
            assert_eq!(format!("{label} ret=1 {}", peer(&mut c).split_once(' ').unwrap().1.split_once(' ').unwrap().1), windows(label), "{x64}");
            parent.ws2("closesocket", &[s]);
        }
    }
}

/// The C runtime's low-level I/O of a child whose standard input and output
/// are a socket made without overlapped I/O: `_read` of descriptor 0 waits
/// for the parent's peer, `_write` of 1 reaches it (they are ReadFile's and
/// WriteFile's, `sock-sync-child`).
#[test]
fn a_childs_c_runtime_reads_and_writes_a_socket_given_as_its_standard_handles() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    for x64 in [false, true] {
        let mut parent = Proc::parent(x64);
        let (s, mut c) = parent.connected(&listener, 0);
        let mut child = parent.child(inheriting(Some([s, s, 0])));
        send(&mut c, "hello");
        let (n, _) = child.call("ucrtbase.dll", "_read", &[0, u64::from(BUF), 5]);
        assert_eq!((n, child.m.read_bytes(BUF, 5).unwrap()), (5, b"hello".to_vec()), "{x64}");
        child.m.write_bytes(TEXT, b"world|").unwrap();
        assert_eq!(child.call("ucrtbase.dll", "_write", &[1, u64::from(TEXT), 6]).0, 6, "{x64}");
        assert_eq!(peer(&mut c), "ret=6 gle=0 got=world|", "{x64}");
        child.end();
    }
}

/// An inherited listener: the child accepts the first connection, its
/// parent the second; each is the one acceptor's (`share-accept-`).
#[test]
fn an_inherited_listener_is_accepted_on_in_both_processes_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut parent = Proc::parent(x64);
        let l = parent.ws2("socket", &[2, 1, 6]);
        parent.address(0);
        assert_eq!(parent.ws2("bind", &[l, ADDRESS, 16]), 0);
        assert_eq!(parent.ws2("listen", &[l, 8]), 0);
        parent.m.write_u32(OUT, 16).unwrap();
        parent.ws2("getsockname", &[l, ADDRESS, OUT]);
        let port = u16::from_be_bytes(parent.m.read_bytes(ADDRESS + 2, 2).unwrap().try_into().unwrap());
        let mut child = parent.child(inheriting(None));
        let mut c1 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        assert_eq!("share-accept-connect1 ret=0", windows("share-accept-connect1"));
        let x = child.ws2("accept", &[l, 0, 0]);
        let sent = if x == u32::MAX { -1 } else { child.send(x, "ac") };
        assert_eq!(format!("share-accept-child valid={} send={sent}", u8::from(x != u32::MAX)), windows("share-accept-child"), "{x64}");
        child.ws2("closesocket", &[x]);
        child.end();
        let c2 = TcpStream::connect(("127.0.0.1", port));
        let y = parent.ws2("accept", &[l, 0, 0]);
        assert_eq!(format!("share-accept-parent connect={} valid={}", if c2.is_ok() { 0 } else { -1 }, u8::from(y != u32::MAX)), windows("share-accept-parent"));
        assert_eq!(format!("share-accept-peer1 {}", peer(&mut c1)), windows("share-accept-peer1"), "{x64}");
        assert_eq!(format!("share-accept-peer1-after {}", peer(&mut c1)), windows("share-accept-peer1-after"), "{x64}");
        parent.ws2("closesocket", &[y]);
        parent.ws2("closesocket", &[l]);
    }
}

/// An inherited socket: FILE_TYPE_PIPE, inherited itself; its
/// non-blocking mode is its parent's too, also when the parent changes it
/// later, its SO_RCVTIMEO the one it had then (`share-inherit-`).
#[test]
fn an_inherited_sockets_mode_is_shared_and_its_timeout_kept_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    for x64 in [false, true] {
        let mut parent = Proc::parent(x64);
        let (a, mut c) = parent.connected(&listener, 1);
        parent.nonblocking(a, true);
        parent.set_option(a, SO_RCVTIMEO, 555);
        send(&mut c, "pw");
        let mut child = parent.child(inheriting(None));
        let flags = child.flags(u64::from(a));
        let kind = child.k32("GetFileType", &[u64::from(a)]).0;
        assert_eq!(format!("share-inherit-flags flags={flags} type={kind}"), windows("share-inherit-flags"), "{x64}");
        child.share_state("inherit", a);
        parent.nonblocking(a, false);
        parent.set_option(a, SO_RCVTIMEO, 300);
        child.share_state("inherit-changed", a);
        assert_eq!(format!("share-inherit-send ret={}", child.send(a, "id")), windows("share-inherit-send"));
        child.end();
        assert_eq!(format!("share-inherit-peer {}", peer(&mut c)), windows("share-inherit-peer"), "{x64}");
        parent.ws2("closesocket", &[a]);
    }
}

/// WSADuplicateSocketA/W: refusals; one into this process taken by
/// WSASocket (another value, the copy closed leaving the socket); one into
/// a child, which takes it with WSASocket (the value in dwProviderReserved,
/// the same again), the mode shared and SO_RCVTIMEO kept; the W one never
/// taken in keeps the socket open after its last WinSock handle closed
/// (`share-dup-`, `share-wsa-`).
#[test]
fn wsaduplicatesocket_hands_a_socket_over_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    for x64 in [false, true] {
        let mut parent = Proc::parent(x64);
        let (a, mut c) = parent.connected(&listener, 1);
        let me = parent.pid();
        let dup = |p: &mut Proc, s: u32, pid: u32, info: u32, wide: bool| {
            let r = p.ws2(if wide { "WSADuplicateSocketW" } else { "WSADuplicateSocketA" }, &[s, pid, info]) as i32;
            format!("ret={r} gle={}", if r != 0 { p.wsa_error() } else { 0 })
        };
        assert_eq!(format!("share-dup-notsock {}", dup(&mut parent, 0x1235, me, INFO, false)), windows("share-dup-notsock"));
        assert_eq!(format!("share-dup-null {}", dup(&mut parent, a, me, 0, false)), windows("share-dup-null"));
        assert_eq!(format!("share-dup-pid0 {}", dup(&mut parent, a, 0, INFO, false)), windows("share-dup-pid0"));
        assert_eq!(format!("share-dup-badpid {}", dup(&mut parent, a, 0xFFFF_FFF0, INFO, false)), windows("share-dup-badpid"));
        let line = dup(&mut parent, a, me, INFO_W, true);
        let int = |p: &mut Proc, at: u32| p.m.read_u32(at).unwrap();
        let units = parent.m.read_bytes(INFO_W + 116, 128).unwrap();
        let name: Vec<u16> = units.chunks(2).map(|u| u16::from_le_bytes([u[0], u[1]])).take_while(|&u| u != 0).collect();
        let reserved = if int(&mut parent, INFO_W + 112) != 0 { "set" } else { "0" };
        assert_eq!(
            format!(
                "share-dupw-self {line} af={} type={} proto={} reserved={reserved} protocol={}",
                int(&mut parent, INFO_W + 76),
                int(&mut parent, INFO_W + 88),
                int(&mut parent, INFO_W + 92),
                String::from_utf16_lossy(&name)
            ),
            windows("share-dupw-self")
        );
        // Into this process.
        let r = parent.ws2("WSADuplicateSocketA", &[a, me, INFO]);
        let s = parent.ws2("WSASocketA", &[FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, INFO, 0, 1]);
        let same = u8::from(s == int(&mut parent, INFO + 112));
        let sent = parent.send(s, "sf");
        let close = parent.ws2("closesocket", &[s]);
        assert_eq!(
            format!("share-dup-self ret={r} valid={} same={same} other={} send={sent} close={close}", u8::from(s != u32::MAX), u8::from(s != a)),
            windows("share-dup-self")
        );
        assert_eq!(format!("share-dup-self-peer {}", peer(&mut c)), windows("share-dup-self-peer"));
        assert_eq!(format!("share-dup-self-after ret={}", parent.send(a, "so")), windows("share-dup-self-after"));
        assert_eq!(format!("share-dup-self-after-peer {}", peer(&mut c)), windows("share-dup-self-after-peer"));
        // Into a child.
        parent.nonblocking(a, true);
        parent.set_option(a, SO_RCVTIMEO, 555);
        send(&mut c, "pw");
        let mut child = parent.child(LaunchOptions::default());
        assert_eq!(format!("share-dup-child {}", dup(&mut parent, a, child.pid(), INFO, false)), windows("share-dup-child"));
        let info = parent.m.read_bytes(INFO, 372).unwrap();
        child.m.write_bytes(INFO, &info).unwrap();
        let name = child.text(INFO + 116);
        let i = |at: u32| u32::from_le_bytes(info[at as usize..at as usize + 4].try_into().unwrap());
        assert_eq!(
            format!(
                "share-wsa-info af={} type={} proto={} version={} reserved={} flags1={:#x} catalog={} maxaddr={} minaddr={} protocol={name}",
                i(76),
                i(88),
                i(92),
                i(72),
                if i(112) != 0 { "set" } else { "0" },
                i(0),
                if i(36) != 0 { "set" } else { "0" },
                i(80),
                i(84)
            ),
            windows("share-wsa-info")
        );
        let s = child.ws2("WSASocketA", &[FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, INFO, 0, 1]);
        let flags = child.flags(u64::from(s));
        assert_eq!(format!("share-wsa-socket valid={} gle=0 same={} flags={flags}", u8::from(s != u32::MAX), u8::from(s == i(112))), windows("share-wsa-socket"));
        let again = child.ws2("WSASocketA", &[FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, INFO, 0, 1]);
        assert_eq!(format!("share-wsa-again valid={} gle=0 same={}", u8::from(again != u32::MAX), u8::from(again == s)), windows("share-wsa-again"));
        child.share_state("wsa", s);
        let sent = child.send(s, "wd");
        let close = child.ws2("closesocket", &[s]);
        assert_eq!(format!("share-wsa-send ret={sent} gle=0 close={close}"), windows("share-wsa-send"));
        child.end();
        assert_eq!(format!("share-wsa-peer {}", peer(&mut c)), windows("share-wsa-peer"), "{x64}");
        assert_eq!(format!("share-wsa-parent-send ret={}", parent.send(a, "pa")), windows("share-wsa-parent-send"));
        assert_eq!(format!("share-wsa-parent-peer {}", peer(&mut c)), windows("share-wsa-parent-peer"));
        parent.ws2("closesocket", &[a]);
        // (WSADuplicateSocketW's handle, never taken in, holds it.)
        assert_eq!(format!("share-wsa-closed-peer {}", peer(&mut c)), windows("share-wsa-closed-peer"), "{x64}");
        let given = parent.m.read_u32(INFO_W + 112).unwrap();
        kobj::with(|k| k.close(me, given));
        assert!(ended(&mut c), "{x64}: closed with the last handle");
    }
}

/// A socket its parent bound to a completion port: the child cannot bind
/// it again (ERROR_INVALID_PARAMETER); its overlapped WSASend and WSARecv
/// with an event are done in the child (`share-iocp-`), and their packets
/// go to the parent's port with its key (`share-iocp-packet0`, #1574).
#[test]
fn a_shared_sockets_port_is_the_one_it_was_bound_to_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    for x64 in [false, true] {
        let mut parent = Proc::parent(x64);
        let (a, mut c) = parent.connected(&listener, 1);
        let invalid = if x64 { u64::MAX } else { u64::from(u32::MAX) };
        let port = parent.k32("CreateIoCompletionPort", &[invalid, 0, 0, 0]).0;
        assert_ne!(parent.k32("CreateIoCompletionPort", &[u64::from(a), port, 77, 0]).0, 0);
        send(&mut c, "pr");
        let mut child = parent.child(inheriting(None));
        let (bound, gle) = child.k32("CreateIoCompletionPort", &[u64::from(a), 0, 5, 0]);
        assert_eq!(format!("share-iocp-bind ret={} gle={gle}", u8::from(bound != 0)), windows("share-iocp-bind"), "{x64}");
        let size = if x64 { 8 } else { 4 };
        for (label, name) in [("share-iocp-send", "WSASend"), ("share-iocp-recv", "WSARecv")] {
            let event = child.k32("CreateEventA", &[0, 1, 0, 0]).0;
            child.m.write_bytes(OV, &[0; 32]).unwrap();
            let _ = child.m.write_ptr(OV + if x64 { 24 } else { 16 }, event);
            child.m.write_bytes(BUF, &[0; 16]).unwrap();
            child.m.write_bytes(TEXT, b"io").unwrap();
            child.m.write_u32(WSABUF, if name == "WSASend" { 2 } else { 15 }).unwrap();
            let _ = child.m.write_ptr(WSABUF + size, u64::from(if name == "WSASend" { TEXT } else { BUF }));
            child.m.write_u32(OUT, 0).unwrap();
            let r = child.ws2(name, &[a, WSABUF, 1, N, OUT, OV, 0]) as i32;
            let gle = if r != 0 { child.wsa_error() } else { 0 };
            let waited = child.k32("WaitForSingleObject", &[event, 1000]).0;
            let result = child.ws2("WSAGetOverlappedResult", &[a, OV, N, 0, OUT]);
            let bytes = if result != 0 { child.m.read_u32(N).unwrap() } else { 0 };
            let got = if name == "WSARecv" { format!(" got={}", child.text(BUF)) } else { String::new() };
            assert_eq!(format!("{label} ret={r} gle={gle} event={waited} result={result} bytes={bytes}{got}"), windows(label), "{x64}");
        }
        child.end();
        // The child's two packets, in the parent's port, with its key and
        // the child's OVERLAPPED; then none.
        for i in 0..3 {
            parent.m.write_u32(N, 0xdead).unwrap();
            let _ = parent.m.write_ptr(OUT, 0xdead);
            let _ = parent.m.write_ptr(OUT + 8, 0);
            let (taken, gle) = parent.k32("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(OUT), u64::from(OUT + 8), 0]);
            let (bytes, key, ov) = (parent.m.read_u32(N).unwrap(), parent.m.read_ptr(OUT).unwrap(), parent.m.read_ptr(OUT + 8).unwrap());
            if taken != 0 {
                assert_eq!(ov, u64::from(OV), "{x64}: the child's OVERLAPPED");
            }
            let ov = if ov != 0 { "set" } else { "null" };
            let label = format!("share-iocp-packet{i}");
            assert_eq!(format!("{label} ret={taken} gle={gle} bytes={bytes} key={key} ov={ov}"), windows(&label), "{x64}");
        }
        assert_eq!(format!("share-iocp-peer {}", peer(&mut c)), windows("share-iocp-peer"), "{x64}");
        parent.ws2("closesocket", &[a]);
    }
}

/// DuplicateHandle of a socket into another process, from the parent into
/// its child and from the child into its parent (closing its own,
/// DUPLICATE_CLOSE_SOURCE): the target's handle is the same socket
/// (FILE_TYPE_PIPE, inherited as asked), which stays open until the last
/// handle in either process closes.
#[test]
fn duplicatehandle_hands_a_socket_to_another_process_both_ways() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    for x64 in [false, true] {
        let mut parent = Proc::parent(x64);
        let (a, mut c) = parent.connected(&listener, 1);
        let mut child = parent.child(LaunchOptions::default());
        let into_child = parent.process(child.pid());
        let (ret, given) = parent.duplicate_into(a, into_child, false, DUPLICATE_SAME_ACCESS);
        assert_eq!(ret, 1, "{x64}");
        assert_eq!(child.k32("GetFileType", &[u64::from(given)]).0, 3, "{x64}");
        assert_eq!(child.flags(u64::from(given)), 0, "{x64}");
        assert_eq!(child.send(given, "cd"), 2, "{x64}");
        assert_eq!(peer(&mut c), "ret=2 gle=0 got=cd", "{x64}");
        assert_eq!(parent.ws2("closesocket", &[a]), 0);
        assert!(!ended(&mut c), "{x64}: the child's handle holds it");
        send(&mut c, "dc");
        assert_eq!(child.recv(given), (2, 0, "dc".to_owned()), "{x64}");
        assert_eq!(child.k32("CloseHandle", &[u64::from(given)]).0, 1, "{x64}");
        assert!(ended(&mut c), "{x64}: the last handle closed");
        // The other way, the child's own closed.
        let (s, mut d) = child.connected(&listener, 0);
        let into_parent = child.process(parent.pid());
        let (ret, back) = child.duplicate_into(s, into_parent, true, DUPLICATE_SAME_ACCESS | DUPLICATE_CLOSE_SOURCE);
        assert_eq!(ret, 1, "{x64}");
        assert_eq!(child.send(s, "no") as u32, u32::MAX, "{x64}: its own is closed");
        assert_eq!(parent.flags(u64::from(back)), 1, "{x64}");
        parent.m.write_bytes(TEXT, b"pc").unwrap();
        assert_eq!(parent.k32("WriteFile", &[u64::from(back), u64::from(TEXT), 2, u64::from(N), 0]).0, 1, "{x64}: made without overlapped I/O");
        assert_eq!(peer(&mut d), "ret=2 gle=0 got=pc", "{x64}");
        child.end();
        assert!(!ended(&mut d), "{x64}: the parent's handle holds it");
        assert_eq!(parent.ws2("closesocket", &[back]), 0, "{x64}");
        assert!(ended(&mut d), "{x64}");
    }
}

/// A child that inherited a socket and ends lets go of it: the socket
/// stays open while either process has it, and closes with the last.
#[test]
fn a_process_that_ends_lets_go_of_the_sockets_it_was_given() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    for x64 in [false, true] {
        let mut parent = Proc::parent(x64);
        let (a, mut c) = parent.connected(&listener, 0);
        let child = parent.child(inheriting(None));
        assert_eq!(parent.k32("CloseHandle", &[u64::from(a)]).0, 1, "{x64}");
        assert!(!ended(&mut c), "{x64}: the child has it");
        child.end();
        assert!(ended(&mut c), "{x64}: gone with the child");
        // One not inheritable stays its parent's.
        let (b, mut e) = parent.connected(&listener, 0x80);
        let mut child = parent.child(inheriting(None));
        assert_eq!(child.send(b, "x") as u32, u32::MAX, "{x64}");
        child.end();
        assert!(!ended(&mut e), "{x64}");
        parent.ws2("closesocket", &[b]);
    }
}
