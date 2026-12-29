//! AF_UNIX sockets' overlapped I/O (#2199) against what `afunix2199.c`
//! printed on Windows (`testdata/afunix2199-windows.txt`, a 64-bit
//! process's, and `afunix2199-x86-windows.txt`), line for line, in a
//! 32-bit and a 64-bit process: both ends in one process, and in two
//! (their calls made in turn on the test's thread, or the peer's on a
//! thread of its own that is started before the wait it ends). No host
//! socket is opened; no call waits with nobody to answer: every packet
//! is asked for without waiting (the probe's 300 ms), after the leaf's
//! poll, as a wait of the process makes it.
//!
//! Not replayed, since OTW differs or has it not: `ax-cli-file` (the
//! socket file's reparse point) and `ax-after-update-peername` (family 0
//! for a client not bound, `unix::transport`'s "Unexplained"). The
//! `afd-*` lines are replayed by `afd_tests.rs` (#2289).
//!
//! `closes` replays `afunix2290.c` (#2290).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::crt::TestDir;
use crate::win32::own_code::testing::Noting;
use crate::win32::{kobj, ApiContext, GuestMemory, ImportName};

const X64: &str = include_str!("../testdata/afunix2199-windows.txt");
const X86: &str = include_str!("../testdata/afunix2199-x86-windows.txt");

const ADDR: u32 = 0x6000;
const LEN: u32 = 0x6100;
const OUT: u32 = 0x6200;
const WSABUF: u32 = 0x6280;
const N: u32 = 0x62C0;
const FLAGS: u32 = 0x62C8;
const KEY: u32 = 0x62D0;
const DONE: u32 = 0x62E0;
const TEXT: u32 = 0x6300;
const BUF: u32 = 0x6400;
const OVS: u32 = 0x6500;
const GUID: u32 = 0x6700;
const AB: u32 = 0x7000;
const BIG: u32 = 0x1_0000;
const DEAD: u32 = 0xdead;
const ROUTINE: u32 = 0x0040_1000;
const SOL_SOCKET: u32 = 0xFFFF;
const ROOM: u32 = 126;
const NAMES: [&str; 6] = ["A", "B", "C", "D", "E", "F"];

/// The probe's `show_bytes`.
fn show(bytes: &[u8]) -> String {
    let mut text = String::from("\"");
    for &b in bytes {
        match b {
            0 => text.push_str("\\0"),
            b'"' | b'\\' => text.push_str(&format!("\\x{b:02x}")),
            32..=126 => text.push(b as char),
            _ => text.push_str(&format!("\\x{b:02x}")),
        }
    }
    text.push('"');
    text
}

/// The probe's `show_addr` of the SOCKADDR_UN `bytes`, `len` long: the
/// trailing bytes that repeat counted.
fn show_addr(bytes: &[u8], len: u32) -> String {
    let mut text = format!(" len={len}");
    if len >= 2 {
        text.push_str(&format!(" fam={}", u16::from_le_bytes([bytes[0], bytes[1]])));
    }
    if len > 2 {
        let path = &bytes[2..(len as usize).min(110)];
        let n = path.len();
        let mut keep = n;
        while keep > 1 && path[keep - 1] == path[n - 1] {
            keep -= 1;
        }
        if n - keep < 4 {
            keep = n;
        }
        text.push_str(&format!(" path={}", show(&path[..keep])));
        if keep < n {
            text.push_str(&format!(" +{}x{:02x}", n - keep, path[n - 1]));
        }
    }
    text
}

/// A process.
struct P {
    ctx: ApiContext,
    m: Noting,
    x64: bool,
    /// How many lines of each repeated label were checked.
    seen: std::collections::HashMap<String, usize>,
}

impl P {
    fn new(x64: bool) -> Self {
        let mut ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = pid;
        }
        // (Where SIO_GET_EXTENSION_FUNCTION_POINTER's thunks go.)
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7F00_0000)].into_iter().collect());
        let mut p = Self { ctx, m: Noting::new(x64), x64, seen: Default::default() };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x5000]), 0);
        p
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().ext.get::<super::super::super::WinSockState>().last_error
    }

    fn ret(&mut self, name: &str, args: &[u32]) -> (i32, u32) {
        let r = self.ws2(name, args) as i32;
        (r, if r == -1 { self.error() } else { 0 })
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    /// KERNEL32's BOOL and GetLastError after it (0 when it did not fail).
    fn ok(&mut self, name: &str, args: &[u64]) -> (u32, u32) {
        let ok = self.k32(name, args) as u32;
        (ok, if ok != 0 { 0 } else { self.ctx.shared.borrow().last_error })
    }

    /// The leaf's poll and the routines' look, as a wait of the process
    /// makes them.
    fn settle(&mut self) {
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
        crate::win32::io_routines::look(&self.ctx, &mut self.m);
    }

    /// `line` is what Windows printed for its label (the next of the
    /// lines with that label, where the probe printed several).
    fn check(&mut self, line: String) {
        let label = line.split(' ').next().unwrap().to_string();
        let prefix = format!("{label} ");
        let nth = {
            let seen = self.seen.entry(label.clone()).or_insert(0);
            *seen += 1;
            *seen - 1
        };
        let lines: Vec<&str> = if self.x64 { X64 } else { X86 }.lines().filter(|l| *l == label || l.starts_with(&prefix)).collect();
        let windows = lines.get(nth.min(lines.len().saturating_sub(1))).unwrap_or_else(|| panic!("{label}"));
        assert_eq!(&line, windows, "{}", if self.x64 { "x64" } else { "x86" });
    }

    fn say(&mut self, label: &str, (r, e): (i32, u32)) {
        self.check(format!("{label} ret={r} err={e}"));
    }

    fn said(&mut self, label: &str, (ok, e): (u32, u32)) {
        self.check(format!("{label} ok={ok} err={e}"));
    }

    fn socket(&mut self) -> u32 {
        let s = self.ws2("socket", &[1, 1, 0]);
        assert_ne!(s, u32::MAX);
        s
    }

    /// A SOCKADDR_UN of `path` at ADDR.
    fn addr(&mut self, path: &[u8]) {
        let mut bytes = vec![1, 0];
        bytes.extend_from_slice(path);
        bytes.resize(110, 0);
        self.m.write_bytes(ADDR, &bytes).unwrap();
    }

    fn bind(&mut self, s: u32, path: &[u8], len: u32) -> (i32, u32) {
        self.addr(path);
        self.ret("bind", &[s, ADDR, len])
    }

    fn connect(&mut self, s: u32, path: &[u8]) -> (i32, u32) {
        self.addr(path);
        self.ret("connect", &[s, ADDR, 110])
    }

    fn listener(&mut self, path: &[u8]) -> u32 {
        let l = self.socket();
        assert_eq!(self.bind(l, path, 110), (0, 0));
        assert_eq!(self.ret("listen", &[l, 5]), (0, 0));
        l
    }

    fn accept(&mut self, l: u32) -> u32 {
        let a = self.ws2("accept", &[l, 0, 0]);
        assert_ne!(a, u32::MAX, "accept {}", self.error());
        a
    }

    /// A connected pair through listener `l` at `path`: the client, the
    /// accepted socket.
    fn pair(&mut self, l: u32, path: &[u8]) -> (u32, u32) {
        let c = self.socket();
        assert_eq!(self.connect(c, path), (0, 0));
        (c, self.accept(l))
    }

    fn close(&mut self, s: u32) {
        assert_eq!(self.ws2("closesocket", &[s]), 0);
    }

    fn send(&mut self, s: u32, data: &[u8]) -> (i32, u32) {
        self.m.write_bytes(TEXT, data).unwrap();
        self.ret("send", &[s, TEXT, data.len() as u32, 0])
    }

    fn recv(&mut self, s: u32, len: u32) -> (i32, u32, String) {
        let (r, e) = self.ret("recv", &[s, BUF + 0x80, len, 0]);
        let data = if r > 0 { String::from_utf8_lossy(&self.m.read_bytes(BUF + 0x80, r as usize).unwrap()).into_owned() } else { String::new() };
        (r, e, data)
    }

    fn nonblocking(&mut self, s: u32) {
        self.m.write_u32(OUT, 1).unwrap();
        assert_eq!(self.ws2("ioctlsocket", &[s, 0x8004_667E, OUT]), 0);
    }

    /// The probe's `names`: getsockname's and getpeername's lines.
    fn names(&mut self, label: &str, s: u32, peer_too: bool) {
        for peer in [false, true] {
            self.m.write_bytes(ADDR, &[0xCC; 110]).unwrap();
            self.m.write_u32(LEN, 110).unwrap();
            let (r, e) = self.ret(if peer { "getpeername" } else { "getsockname" }, &[s, ADDR, LEN]);
            let mut line = format!("{label}-{} ret={r} err={e}", if peer { "peername" } else { "sockname" });
            if r == 0 {
                let len = self.m.read_u32(LEN).unwrap();
                line += &show_addr(&self.m.read_bytes(ADDR, 110).unwrap(), len);
            }
            if !peer || peer_too {
                self.check(line);
            }
        }
    }

    /// The probe's `fresh`: OVERLAPPED `i` zeroed, with an event of its
    /// own if asked.
    fn fresh(&mut self, i: usize, event: bool) -> u32 {
        let ov = OVS + 0x40 * i as u32;
        self.m.write_bytes(ov, &[0; 0x40]).unwrap();
        if event {
            let handle = self.ws2("WSACreateEvent", &[]);
            let at = ov + 2 * self.ptr() + 8;
            self.m.write_ptr(at, u64::from(handle)).unwrap();
        }
        ov
    }

    fn event_of(&mut self, ov: u32) -> u64 {
        let at = ov + 2 * self.ptr() + 8;
        self.m.read_ptr(at).unwrap()
    }

    /// An OVERLAPPED's Internal (as the probe prints it: 32 bits) and
    /// InternalHigh.
    fn st(&mut self, ov: u32) -> String {
        let internal = self.m.read_ptr(ov).unwrap() as u32;
        let at = ov + self.ptr();
        let high = self.m.read_ptr(at).unwrap();
        format!("st={internal:#x} n={high}")
    }

    fn state(&mut self, label: &str, ov: u32) {
        let st = self.st(ov);
        self.check(format!("{label} {st}"));
    }

    fn port(&mut self, s: u32, port: u64, key: u64) -> u64 {
        let invalid = if self.x64 { u64::MAX } else { u64::from(u32::MAX) };
        self.k32("CreateIoCompletionPort", &[if s == 0 { invalid } else { u64::from(s) }, port, key, 0])
    }

    /// The probe's `packet`, asked for without waiting.
    fn packet(&mut self, label: &str, port: u64) {
        self.settle();
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_ptr(KEY, u64::from(DEAD)).unwrap();
        self.m.write_ptr(DONE, 0).unwrap();
        let (ok, e) = self.ok("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), 0]);
        let (got, key, done) = (self.m.read_u32(N).unwrap(), self.m.read_ptr(KEY).unwrap(), self.m.read_ptr(DONE).unwrap());
        let which = match done {
            0 => "none",
            done => (0..6).find(|&i| u64::from(OVS) + 0x40 * i as u64 == done).map_or("other", |i| NAMES[i]),
        };
        self.check(format!("{label} ok={ok} gle={e} got={got} key={key} ov={which}"));
    }

    /// The probe's `result`: WSAGetOverlappedResult without waiting.
    fn result(&mut self, label: &str, s: u32, ov: u32) {
        self.settle();
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_u32(FLAGS, DEAD).unwrap();
        let ok = self.ws2("WSAGetOverlappedResult", &[s, ov, N, 0, FLAGS]);
        let e = if ok != 0 { 0 } else { self.error() };
        let (got, flags, st) = (self.m.read_u32(N).unwrap(), self.m.read_u32(FLAGS).unwrap(), self.st(ov));
        self.check(format!("{label} ok={ok} err={e} got={got} flags={flags:#x} {st}"));
    }

    /// A WSABUF of `len` bytes at `buffer`, at WSABUF.
    fn wsabuf(&mut self, buffer: u32, len: u32) {
        self.m.write_u32(WSABUF, len).unwrap();
        let at = WSABUF + self.ptr();
        self.m.write_ptr(at, u64::from(buffer)).unwrap();
    }

    fn wsarecv(&mut self, s: u32, buffer: u32, len: u32, ov: u32, routine: u32) -> (i32, u32) {
        self.wsabuf(buffer, len);
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_u32(FLAGS, 0).unwrap();
        self.ret("WSARecv", &[s, WSABUF, 1, if routine != 0 { 0 } else { N }, FLAGS, ov, routine])
    }

    fn wsasend(&mut self, s: u32, buffer: u32, len: u32, ov: u32, routine: u32) -> (i32, u32) {
        self.wsabuf(buffer, len);
        self.m.write_u32(N, DEAD).unwrap();
        self.ret("WSASend", &[s, WSABUF, 1, if routine != 0 { 0 } else { N }, 0, ov, routine])
    }

    fn io_line(&mut self, label: &str, (r, e): (i32, u32), ov: u32) {
        let (got, st) = (self.m.read_u32(N).unwrap(), self.st(ov));
        self.check(format!("{label} ret={r} err={e} got={got} {st}"));
    }

    /// The probe's `recv_line`: an overlapped WSARecv of `len` bytes into
    /// BUF + `at`.
    fn recv_line(&mut self, label: &str, s: u32, at: u32, len: u32, ov: u32) {
        let r = self.wsarecv(s, BUF + at, len, ov, 0);
        self.io_line(label, r, ov);
    }

    /// The probe's `send_line`.
    fn send_line(&mut self, label: &str, s: u32, data: &[u8], ov: u32) {
        self.m.write_bytes(TEXT, data).unwrap();
        let r = self.wsasend(s, TEXT, data.len() as u32, ov, 0);
        self.io_line(label, r, ov);
    }

    /// The probe's `waited`: its OVERLAPPED's event, without waiting.
    fn waited(&mut self, label: &str, ov: u32) {
        self.settle();
        let event = self.event_of(ov);
        let wait = self.k32("WaitForSingleObject", &[event, 0]);
        let st = self.st(ov);
        self.check(format!("{label} wait={wait} {st}"));
    }

    /// AcceptEx(l, accept, AB + `at`, data, local, remote, &N, ov): TRUE
    /// or FALSE, and WSAGetLastError.
    fn accept_ex(&mut self, l: u32, accept: u32, at: u32, data: u32, room: u32, ov: u32) -> (u32, u32) {
        self.m.write_bytes(AB + at, &[0xCC; 0x140]).unwrap();
        self.m.write_u32(N, DEAD).unwrap();
        let ok = self.ws2("AcceptEx", &[l, accept, AB + at, data, room, room, N, ov]);
        (ok, if ok != 0 { 0 } else { self.error() })
    }

    /// The probe's `blocks`: what GetAcceptExSockaddrs reads back of the
    /// buffer at AB, and the blocks' bytes as they lie.
    fn blocks(&mut self, label: &str, data: u32) {
        let (la, ll, ra, rl) = (OUT, OUT + 8, OUT + 16, OUT + 24);
        for at in [la, ra] {
            self.m.write_ptr(at, 0).unwrap();
        }
        self.ws2("GetAcceptExSockaddrs", &[AB, data, ROOM, ROOM, la, ll, ra, rl]);
        for (name, pointer, length) in [("local", la, ll), ("remote", ra, rl)] {
            let (at, len) = (self.m.read_ptr(pointer).unwrap() as u32, self.m.read_u32(length).unwrap());
            let bytes = self.m.read_bytes(at, 110).unwrap();
            self.check(format!("{label}-{name} at={}{}", at - AB, show_addr(&bytes, len)));
        }
        for (name, at) in [("local", AB + data), ("remote", AB + data + ROOM)] {
            let block = self.m.read_bytes(at, ROOM as usize).unwrap();
            let hex = |bytes: &[u8]| bytes.iter().map(|b| format!(" {b:02x}")).collect::<String>();
            self.check(format!("{label}-raw-{name}{} ..{}", hex(&block[..12]), hex(&block[ROOM as usize - 4..])));
        }
    }

    /// setsockopt(s, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, &listener, len).
    fn update(&mut self, s: u32, l: u32, len: u32) -> (i32, u32) {
        self.m.write_ptr(OUT, u64::from(l)).unwrap();
        self.ret("setsockopt", &[s, SOL_SOCKET, 0x700B, if len == 0 { 0 } else { OUT }, len])
    }

    /// ConnectEx(s, the SOCKADDR_UN of `path`, 110, `data`, &N, ov).
    fn connect_ex(&mut self, s: u32, path: &[u8], data: &[u8], ov: u32) -> (u32, u32) {
        self.addr(path);
        self.m.write_bytes(TEXT, data).unwrap();
        self.m.write_u32(N, DEAD).unwrap();
        let ok = self.ws2("ConnectEx", &[s, ADDR, 110, if data.is_empty() { 0 } else { TEXT }, data.len() as u32, N, ov]);
        (ok, if ok != 0 { 0 } else { self.error() })
    }

    /// The routines called since, as the probe's prints itself; how many.
    fn routines(&mut self) -> usize {
        let made = std::mem::take(&mut self.m.calls);
        for (routine, args) in &made {
            assert_eq!(*routine, ROUTINE);
            let st = self.m.read_ptr(args[2] as u32).unwrap() as u32;
            self.check(format!("routine error={} bytes={} flags={:#x} st={st:#x}", args[0], args[1], args[3]));
        }
        made.len()
    }

    /// SleepEx(0, TRUE) after the leaf's poll: the routines due run.
    fn alertable(&mut self, label: &str, calls: &mut usize) {
        self.settle();
        let r = self.k32("SleepEx", &[0, 1]);
        *calls += self.routines();
        self.check(format!("{label} ret={r} calls={calls}"));
    }

    /// ReadFile or WriteFile(s, BUF or TEXT, len, &N, ov): "ok=.. gle=..
    /// n=..".
    fn file_io(&mut self, read: bool, s: u32, len: u32, ov: u32) -> String {
        self.m.write_u32(N, DEAD).unwrap();
        let buffer = if read { BUF } else { TEXT };
        let (ok, e) = self.ok(if read { "ReadFile" } else { "WriteFile" }, &[u64::from(s), u64::from(buffer), u64::from(len), u64::from(N), u64::from(ov)]);
        format!("ok={ok} gle={e} n={}", self.m.read_u32(N).unwrap())
    }

    fn write_file(&mut self, s: u32, data: &[u8], ov: u32) -> String {
        self.m.write_bytes(TEXT, data).unwrap();
        self.file_io(false, s, data.len() as u32, ov)
    }

    /// GetOverlappedResult(s, ov, &N, FALSE): "ok=.. gle=.. n=..".
    fn file_result(&mut self, s: u32, ov: u32) -> String {
        self.settle();
        self.m.write_u32(N, DEAD).unwrap();
        let (ok, e) = self.ok("GetOverlappedResult", &[u64::from(s), u64::from(ov), u64::from(N), 0]);
        format!("ok={ok} gle={e} n={}", self.m.read_u32(N).unwrap())
    }

    fn internal(&mut self, ov: u32) -> u32 {
        self.m.read_ptr(ov).unwrap() as u32
    }

    fn high(&mut self, ov: u32) -> u64 {
        let at = ov + self.ptr();
        self.m.read_ptr(at).unwrap()
    }
}

/// The GUIDs of the extension functions, in the probe's order.
const EXTENSIONS: [(&str, u32, u16, u16, [u8; 8]); 8] = [
    ("acceptex", 0xb536_7df1, 0xcbac, 0x11cf, [0x95, 0xca, 0x00, 0x80, 0x5f, 0x48, 0xa1, 0x92]),
    ("getacceptexsockaddrs", 0xb536_7df2, 0xcbac, 0x11cf, [0x95, 0xca, 0x00, 0x80, 0x5f, 0x48, 0xa1, 0x92]),
    ("connectex", 0x25a2_07b9, 0xddf3, 0x4660, [0x8e, 0xe9, 0x76, 0xe5, 0x8c, 0x74, 0x06, 0x3e]),
    ("disconnectex", 0x7fda_2e11, 0x8630, 0x436f, [0xa0, 0x31, 0xf5, 0x36, 0xa6, 0xee, 0xc1, 0x57]),
    ("transmitfile", 0xb536_7df0, 0xcbac, 0x11cf, [0x95, 0xca, 0x00, 0x80, 0x5f, 0x48, 0xa1, 0x92]),
    ("wsarecvmsg", 0xf689_d7c8, 0x6f1f, 0x436b, [0x8a, 0x53, 0xe5, 0x4f, 0xe3, 0x51, 0xc3, 0x22]),
    ("wsasendmsg", 0xa441_e712, 0x754f, 0x43ca, [0x84, 0xa7, 0x0d, 0xee, 0x44, 0xcf, 0x60, 0x6d]),
    ("transmitpackets", 0xd968_9da0, 0x1f90, 0x11d3, [0x99, 0x71, 0x00, 0xc0, 0x4f, 0x68, 0xc8, 0x76]),
];

#[test]
fn the_extension_functions_are_handed_out_for_an_af_unix_socket() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-ext-x64" } else { "afunix2199-ext-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"ax");
        for (at, &(name, d1, d2, d3, d4)) in EXTENSIONS.iter().enumerate() {
            let guid = [&d1.to_le_bytes()[..], &d2.to_le_bytes(), &d3.to_le_bytes(), &d4].concat();
            p.m.write_bytes(GUID, &guid).unwrap();
            p.m.write_u32(N, DEAD).unwrap();
            p.m.write_ptr(OUT, 0).unwrap();
            let size = p.ptr();
            let (r, e) = p.ret("WSAIoctl", &[l, 0xC800_0006, GUID, 16, OUT, size, N, 0, 0]);
            assert_ne!(p.m.read_ptr(OUT).unwrap(), 0, "{name}");
            let got = p.m.read_u32(N).unwrap();
            p.check(if at == 0 { format!("ext-{name} ret={r} err={e} got={got}") } else { format!("ext-{name} ret={r} err={e}") });
        }
        p.close(l);
    }
}

#[test]
fn accept_ex_pends_and_a_connection_ends_it_with_the_names_in_its_blocks() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-ax-x64" } else { "afunix2199-ax-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"ax");
        let port = p.port(l, 0, 11);
        p.check(format!("ax-port-listener ok={} err=0", u32::from(port != 0)));

        // Nothing waiting: it pends; a connection ends it.
        let accepted = p.socket();
        let ov = p.fresh(0, false);
        let (ok, e) = p.accept_ex(l, accepted, 0, 0, ROOM, ov);
        let (got, st) = (p.m.read_u32(N).unwrap(), p.internal(ov));
        p.check(format!("ax-empty ok={ok} err={e} got={got} st={st:#x}"));
        p.packet("ax-empty-packet-before", port);
        p.names("ax-before-connect", accepted, true);
        let c = p.socket();
        let r = p.connect(c, b"ax");
        p.say("ax-connect", r);
        p.packet("ax-empty-packet", port);
        p.result("ax-empty-result", l, ov);
        p.blocks("ax-empty", 0);
        p.names("ax-before-update", accepted, true);
        let r = p.send(c, b"one");
        p.say("ax-send-before-update", r);
        let (r, e, _) = p.recv(accepted, 8);
        p.check(format!("ax-recv-before-update ret={r} err={e}"));
        let size = p.ptr();
        let r = p.update(accepted, l, size);
        p.say("ax-update", r);
        p.names("ax-after-update", accepted, false);
        let r = p.update(accepted, l, 2);
        p.say("ax-update-short", r);
        let r = p.update(accepted, l, 0);
        p.say("ax-update-null", r);
        p.m.write_u32(OUT, 0).unwrap();
        let (r, e) = p.ret("WSAIoctl", &[accepted, 0x5800_0100, 0, 0, OUT, 4, N, 0, 0]);
        let same = u32::from(p.m.read_u32(OUT).unwrap() == p.pid());
        p.check(format!("ax-peerpid ret={r} err={e} same={same}"));
        let bound = p.port(accepted, port, 12);
        p.check(format!("ax-port-accepted ok={} err=0", u32::from(bound != 0)));
        p.close(accepted);
        p.close(c);

        // A connection waiting already: the call pends all the same, and
        // has ended.
        let c = p.socket();
        p.connect(c, b"ax");
        let accepted = p.socket();
        let ov = p.fresh(1, true);
        let (ok, e) = p.accept_ex(l, accepted, 0, 0, ROOM, ov);
        let (got, st) = (p.m.read_u32(N).unwrap(), p.internal(ov));
        p.check(format!("ax-waiting ok={ok} err={e} got={got} st={st:#x}"));
        p.waited("ax-waiting-event", ov);
        p.packet("ax-waiting-packet", port);
        p.close(accepted);
        p.close(c);

        // A client bound to a path, and one to a name that starts with a
        // NUL: the remote address.
        let c = p.socket();
        assert_eq!(p.bind(c, b"ax-cli", 110), (0, 0));
        p.connect(c, b"ax");
        let accepted = p.socket();
        let ov = p.fresh(0, false);
        p.accept_ex(l, accepted, 0, 0, ROOM, ov);
        p.packet("ax-named-packet", port);
        p.blocks("ax-named", 0);
        let size = p.ptr();
        p.update(accepted, l, size);
        p.names("ax-named", accepted, true);
        p.close(accepted);
        p.close(c);
        let c = p.socket();
        let r = p.bind(c, b"\0abs", 110);
        p.say("ax-abstract-bind", r);
        p.connect(c, b"ax");
        let accepted = p.socket();
        let ov = p.fresh(0, false);
        p.accept_ex(l, accepted, 0, 0, ROOM, ov);
        p.packet("ax-abstract-packet", port);
        p.blocks("ax-abstract", 0);
        p.close(accepted);
        p.close(c);
        p.close(l);
    }
}

#[test]
fn accept_ex_waits_for_first_data_and_ends_short_of_room() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-ax-data-x64" } else { "afunix2199-ax-data-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"ax");
        let port = p.port(l, 0, 11);
        // First data asked for: it waits for it.
        let accepted = p.socket();
        let ov = p.fresh(0, false);
        let (ok, e) = p.accept_ex(l, accepted, 0, 16, ROOM, ov);
        p.check(format!("ax-data ok={ok} err={e}"));
        let c = p.socket();
        p.connect(c, b"ax");
        p.packet("ax-data-packet-connected", port);
        p.send(c, b"hello");
        p.packet("ax-data-packet", port);
        let bytes = p.m.read_bytes(AB, 8).unwrap();
        p.check(format!("ax-data-bytes {}", show(&bytes)));
        p.blocks("ax-data", 16);
        p.close(accepted);
        p.close(c);
        // The client closes without sending: no bytes.
        let accepted = p.socket();
        let ov = p.fresh(0, false);
        p.accept_ex(l, accepted, 0, 16, ROOM, ov);
        let c = p.socket();
        p.connect(c, b"ax");
        p.close(c);
        p.packet("ax-data-closed-packet", port);
        p.state("ax-data-closed", ov);
        p.close(accepted);
        // Room for the addresses short: it pends, and the connection
        // that comes ends it and waits for the next accept.
        let accepted = p.socket();
        let ov = p.fresh(0, false);
        let (ok, e) = p.accept_ex(l, accepted, 0, 0, 32, ov);
        p.check(format!("ax-room32 ok={ok} err={e}"));
        let c = p.socket();
        let r = p.connect(c, b"ax");
        p.say("ax-room32-connect", r);
        p.packet("ax-room32-packet", port);
        p.state("ax-room32", ov);
        p.close(accepted);
        let accepted = p.socket();
        let ov = p.fresh(0, false);
        let (ok, e) = p.accept_ex(l, accepted, 0, 0, 110, ov);
        p.check(format!("ax-room110 ok={ok} err={e}"));
        p.packet("ax-room110-packet", port);
        p.state("ax-room110", ov);
        p.close(accepted);
        let waiting = p.accept(l);
        p.close(waiting);
        p.close(c);
        p.close(l);
    }
}

#[test]
fn accept_ex_is_cancelled_through_its_listener_and_refuses_the_wrong_sockets() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-ax-cancel-x64" } else { "afunix2199-ax-cancel-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"ax");
        let port = p.port(l, 0, 11);
        let accepted = p.socket();
        let ov = p.fresh(0, false);
        p.accept_ex(l, accepted, 0, 0, ROOM, ov);
        let r = p.ok("CancelIoEx", &[u64::from(l), u64::from(ov)]);
        p.said("ax-cancel", r);
        p.packet("ax-cancel-packet", port);
        p.result("ax-cancel-result", l, ov);
        let r = p.ok("CancelIoEx", &[u64::from(l), u64::from(ov)]);
        p.said("ax-cancel-again", r);
        let ov = p.fresh(0, false);
        let (ok, e) = p.accept_ex(l, accepted, 0, 0, ROOM, ov);
        p.check(format!("ax-again ok={ok} err={e}"));
        let r = p.ok("CancelIoEx", &[u64::from(accepted), 0]);
        p.said("ax-cancel-accept-socket", r);
        p.packet("ax-cancel-accept-socket-packet", port);
        p.close(accepted);
        p.packet("ax-accept-closed-packet", port);
        p.state("ax-accept-closed", ov);

        let accepted = p.socket();
        assert_eq!(p.bind(accepted, b"ax-b", 110), (0, 0));
        let ov = p.fresh(0, false);
        let (ok, e) = p.accept_ex(l, accepted, 0, 0, ROOM, ov);
        let st = p.internal(ov);
        p.check(format!("ax-bound-accept-socket ok={ok} err={e} st={st:#x}"));
        p.close(accepted);
        let (idle, accepted) = (p.socket(), p.socket());
        let ov = p.fresh(0, false);
        let (ok, e) = p.accept_ex(idle, accepted, 0, 0, ROOM, ov);
        p.check(format!("ax-not-listening ok={ok} err={e}"));
        let tcp = p.ws2("socket", &[2, 1, 0]);
        let ov = p.fresh(1, false);
        let (ok, e) = p.accept_ex(l, tcp, 0, 0, ROOM, ov);
        p.check(format!("ax-tcp-accept-socket ok={ok} err={e}"));
        // Two under way, the second short of room: it tries the
        // connection first, and the first takes it.
        let (first, second) = (p.socket(), p.socket());
        let ov = p.fresh(0, false);
        p.accept_ex(l, first, 0, 0, ROOM, ov);
        let short = p.fresh(1, false);
        p.accept_ex(l, second, 300, 0, 16, short);
        let c = p.socket();
        assert_eq!(p.connect(c, b"ax"), (0, 0));
        p.packet("ax-two-first", port);
        p.close(c);
        p.close(l);
        p.packet("ax-listener-closed-packet", port);
        p.state("ax-listener-closed", short);
        for s in [first, second, tcp, idle, accepted] {
            p.close(s);
        }
    }
}

#[test]
fn connect_ex_connects_a_bound_socket_and_disconnect_ex_shuts_its_sends() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-cx-x64" } else { "afunix2199-cx-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"cx");
        p.nonblocking(l);
        let port = p.port(0, 0, 0);
        // Not bound.
        let c = p.socket();
        let ov = p.fresh(0, false);
        let (ok, e) = p.connect_ex(c, b"cx", b"", ov);
        let st = p.internal(ov);
        p.check(format!("cx-unbound ok={ok} err={e} st={st:#x}"));
        p.close(c);
        // Bound to a path.
        let c = p.socket();
        let r = p.bind(c, b"cx-cli", 110);
        p.say("cx-bind", r);
        p.port(c, port, 21);
        let ov = p.fresh(0, false);
        let (ok, e) = p.connect_ex(c, b"cx", b"", ov);
        let (got, st) = (p.m.read_u32(N).unwrap(), p.internal(ov));
        p.check(format!("cx-bound ok={ok} err={e} got={got} st={st:#x}"));
        p.packet("cx-bound-packet", port);
        p.result("cx-bound-result", c, ov);
        p.names("cx-before-update", c, true);
        let r = p.send(c, b"abc");
        p.say("cx-send-before-update", r);
        let r = p.ret("setsockopt", &[c, SOL_SOCKET, 0x7010, 0, 0]);
        p.say("cx-update", r);
        p.names("cx-after-update", c, true);
        p.m.write_bytes(ADDR, &[0xCC; 110]).unwrap();
        p.m.write_u32(LEN, 110).unwrap();
        let a = p.ws2("accept", &[l, ADDR, LEN]);
        let (len, bytes) = (p.m.read_u32(LEN).unwrap(), p.m.read_bytes(ADDR, 110).unwrap());
        p.check(format!("cx-accepted ok={}{}", u32::from(a != u32::MAX), show_addr(&bytes, len)));
        let ov = p.fresh(1, false);
        let (ok, e) = p.connect_ex(c, b"cx", b"", ov);
        p.check(format!("cx-connected-again ok={ok} err={e}"));
        p.close(a);
        p.close(c);
        // Bound to no name (the family alone), with data to send first.
        let c = p.socket();
        let r = p.bind(c, b"", 2);
        p.say("cx-bind-unnamed", r);
        p.port(c, port, 22);
        let ov = p.fresh(0, false);
        let (ok, e) = p.connect_ex(c, b"cx", b"first", ov);
        let st = p.internal(ov);
        p.check(format!("cx-unnamed ok={ok} err={e} st={st:#x}"));
        p.packet("cx-unnamed-packet", port);
        let a = p.accept(l);
        let (r, e, data) = p.recv(a, 32);
        p.check(format!("cx-first-data ret={r} err={e} data={data}"));
        p.close(a);
        p.close(c);
        // To a path nobody listens on: refused in the call; then to the
        // listener.
        let c = p.socket();
        p.bind(c, b"", 2);
        p.port(c, port, 23);
        let ov = p.fresh(0, false);
        let (ok, e) = p.connect_ex(c, b"cx-missing", b"", ov);
        let st = p.internal(ov);
        p.check(format!("cx-missing ok={ok} err={e} st={st:#x}"));
        p.packet("cx-missing-packet", port);
        p.result("cx-missing-result", c, ov);
        let ov = p.fresh(0, false);
        let (ok, e) = p.connect_ex(c, b"cx", b"", ov);
        p.check(format!("cx-after-missing ok={ok} err={e}"));
        p.packet("cx-after-missing-packet", port);
        p.close(c);
        let waiting = p.accept(l);
        p.close(waiting);
        // DisconnectEx.
        let c = p.socket();
        p.connect(c, b"cx");
        let a = p.accept(l);
        let ov = p.fresh(0, true);
        let ok = p.ws2("DisconnectEx", &[c, ov, 0, 0]);
        let (e, st) = (p.error(), p.internal(ov));
        p.check(format!("dx ok={ok} err={e} st={st:#x}"));
        p.waited("dx-event", ov);
        let (r, e, _) = p.recv(a, 32);
        p.say("dx-peer-recv", (r, e));
        let r = p.send(c, b"x");
        p.say("dx-send-after", r);
        for s in [a, c, l] {
            p.close(s);
        }
    }
}

#[test]
fn overlapped_receives_end_with_data_in_the_order_made_and_are_cancelled() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-rv-x64" } else { "afunix2199-rv-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"st");
        let (c, a) = p.pair(l, b"st");
        let port = p.port(a, 0, 31);
        let (o, o2) = (p.fresh(0, false), p.fresh(1, false));
        p.recv_line("rv-pend", a, 0, 4, o);
        p.recv_line("rv-pend-second", a, 8, 4, o2);
        p.result("rv-pend-result", a, o);
        p.send(c, b"abcdefgh");
        p.packet("rv-first-packet", port);
        p.packet("rv-second-packet", port);
        let (first, second) = (p.m.read_bytes(BUF, 4).unwrap(), p.m.read_bytes(BUF + 8, 4).unwrap());
        p.check(format!("rv-order first={} second={}", String::from_utf8_lossy(&first), String::from_utf8_lossy(&second)));
        p.result("rv-done-result", a, o);
        // Done in the call: its packet all the same.
        p.send(c, b"ready");
        let o = p.fresh(0, false);
        p.recv_line("rv-ready", a, 0, 64, o);
        p.packet("rv-ready-packet", port);
        p.state("rv-ready-after-packet", o);
        // No bytes asked for: it ends when data comes, which stays.
        let o = p.fresh(0, false);
        p.recv_line("rv-zero-pend", a, 0, 0, o);
        p.packet("rv-zero-packet-before", port);
        p.send(c, b"zz");
        p.packet("rv-zero-packet", port);
        let o = p.fresh(0, false);
        p.recv_line("rv-zero-ready", a, 0, 0, o);
        p.packet("rv-zero-ready-packet", port);
        let o = p.fresh(0, false);
        p.recv_line("rv-after-zero", a, 0, 64, o);
        p.packet("rv-after-zero-packet", port);
        // Cancelled.
        let o = p.fresh(0, false);
        p.recv_line("rv-cancel-pend", a, 0, 64, o);
        let r = p.ok("CancelIoEx", &[u64::from(a), u64::from(o)]);
        p.said("rv-cancel", r);
        p.packet("rv-cancel-packet", port);
        p.result("rv-cancel-result", a, o);
        let r = p.ok("CancelIoEx", &[u64::from(a), 0]);
        p.said("rv-cancel-nothing", r);
        let o = p.fresh(0, false);
        p.recv_line("rv-cancelio-pend", a, 0, 64, o);
        let r = p.ok("CancelIo", &[u64::from(a)]);
        p.said("rv-cancelio", r);
        p.packet("rv-cancelio-packet", port);
        // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS.
        let r = p.ok("SetFileCompletionNotificationModes", &[u64::from(a), 3]);
        p.said("skip-set", r);
        let o = p.fresh(0, false);
        p.send_line("skip-send", a, b"s", o);
        p.packet("skip-send-packet", port);
        p.send(c, b"q");
        let o = p.fresh(0, false);
        p.recv_line("skip-recv-ready", a, 0, 64, o);
        p.packet("skip-recv-ready-packet", port);
        let o = p.fresh(0, false);
        p.recv_line("skip-recv-pend", a, 0, 64, o);
        p.send(c, b"q");
        p.packet("skip-recv-pend-packet", port);
        assert_eq!(p.recv(c, 64), (1, 0, "s".into()));
        // The peer shuts its sending side under a receive, and before one.
        let o = p.fresh(0, false);
        p.recv_line("fin-pend", a, 0, 64, o);
        assert_eq!(p.ret("shutdown", &[c, 1]), (0, 0));
        p.packet("fin-packet", port);
        p.result("fin-result", a, o);
        let o = p.fresh(0, false);
        p.recv_line("fin-after", a, 0, 64, o);
        p.packet("fin-after-packet", port);
        let o = p.fresh(0, false);
        p.recv_line("fin-after-zero", a, 0, 0, o);
        p.packet("fin-after-zero-packet", port);
        let o = p.fresh(0, false);
        p.send_line("fin-send-to-shut-peer", a, b"ok", o);
        p.packet("fin-send-packet", port);
        for s in [a, c, l] {
            p.close(s);
        }
        p.packet("closed-idle-packet", port);
    }
}

#[test]
fn a_receive_under_way_ends_with_the_connection_and_stays_after_its_own_shutdown() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-ends-x64" } else { "afunix2199-ends-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"st");
        // A reset: the peer closed with bytes unread.
        let (c, a) = p.pair(l, b"st");
        let port = p.port(a, 0, 32);
        p.send(a, b"unread");
        let o = p.fresh(0, false);
        p.recv_line("reset-pend", a, 0, 64, o);
        p.close(c);
        p.packet("reset-packet", port);
        p.result("reset-result", a, o);
        let o = p.fresh(0, false);
        p.recv_line("reset-recv-after", a, 0, 64, o);
        p.packet("reset-recv-after-packet", port);
        let o = p.fresh(0, false);
        p.send_line("reset-send-after", a, b"x", o);
        p.packet("reset-send-after-packet", port);
        p.close(a);
        // The peer closes gracefully; a send to it after is taken once.
        let (c, a) = p.pair(l, b"st");
        let port = p.port(a, 0, 33);
        let o = p.fresh(0, false);
        p.recv_line("close-pend", a, 0, 64, o);
        p.close(c);
        p.packet("close-packet", port);
        let o = p.fresh(0, false);
        p.send_line("close-send-after", a, b"x", o);
        p.packet("close-send-after-packet", port);
        let o = p.fresh(0, false);
        p.send_line("close-send-again", a, b"x", o);
        p.packet("close-send-again-packet", port);
        let o = p.fresh(0, false);
        p.recv_line("close-recv-after-send", a, 0, 64, o);
        p.packet("close-recv-after-send-packet", port);
        p.close(a);
        // Its own closesocket under a receive.
        let (c, a) = p.pair(l, b"st");
        let port = p.port(a, 0, 34);
        let o = p.fresh(0, false);
        p.recv_line("own-close-pend", a, 0, 64, o);
        p.close(a);
        p.packet("own-close-packet", port);
        p.state("own-close", o);
        p.close(c);
        // Its own shutdown: the receive under way stays, the calls after
        // fail, and closesocket ends the one under way cancelled.
        let (c, a) = p.pair(l, b"st");
        let port = p.port(a, 0, 35);
        let o = p.fresh(0, false);
        p.recv_line("shut-recv-pend", a, 0, 64, o);
        let r = p.ret("shutdown", &[a, 0]);
        p.say("shut-receive", r);
        p.packet("shut-recv-packet", port);
        p.state("shut-recv", o);
        let o2 = p.fresh(1, false);
        p.recv_line("shut-recv-after", a, 0, 64, o2);
        p.packet("shut-recv-after-packet", port);
        let r = p.ret("shutdown", &[a, 1]);
        p.say("shut-send", r);
        let o2 = p.fresh(1, false);
        p.send_line("shut-send-after", a, b"x", o2);
        p.packet("shut-send-after-packet", port);
        for s in [a, c, l] {
            p.close(s);
        }
        p.packet("shut-closed-packet", port);
    }
}

#[test]
fn overlapped_sends_pend_while_the_peer_has_no_room_and_end_once_it_has_read() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-fill-x64" } else { "afunix2199-fill-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"st");
        let (c, a) = p.pair(l, b"st");
        let port = p.port(a, 0, 36);
        p.m.write_bytes(BIG, &vec![b'x'; 65536]).unwrap();
        for i in 0..4 {
            let o = p.fresh(i, false);
            let r = p.wsasend(a, BIG, 65536, o, 0);
            p.io_line(&format!("fill-send-{i}"), r, o);
        }
        // (With sends under way, no thread of the process comes back on a
        // timer: the peer's reads wake it.)
        assert!(!crate::win32::dlls::registry::busy(&p.ctx));
        for _ in 0..4 {
            p.packet("fill-packet-before", port);
        }
        p.nonblocking(c);
        let mut total = 0;
        while total < 4 * 65536 {
            let r = p.ws2("recv", &[c, BIG + 0x1_0000, 65536, 0]) as i32;
            assert!(r > 0, "{total}: {}", p.error());
            total += r;
            p.settle();
        }
        p.check(format!("fill-read total={total}"));
        for _ in 0..4 {
            p.packet("fill-packet-after", port);
        }
        // One under way cancelled; the other ends with the socket.
        for i in 0..4 {
            let o = p.fresh(i, false);
            p.wsasend(a, BIG, 65536, o, 0);
        }
        p.state("fill-third", OVS + 0x80);
        let r = p.ok("CancelIoEx", &[u64::from(a), u64::from(OVS + 0xC0)]);
        p.said("fill-cancel", r);
        for _ in 0..4 {
            p.packet("fill-cancel-packet", port);
        }
        p.close(a);
        for _ in 0..4 {
            p.packet("fill-closed-packet", port);
        }
        p.close(c);
        p.close(l);
    }
}

#[test]
fn completion_routines_events_and_sockets_without_overlapped_io() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-routine-x64" } else { "afunix2199-routine-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"st");
        let (c, a) = p.pair(l, b"st");
        let mut calls = 0;
        let o = p.fresh(0, false);
        let r = p.wsarecv(a, BUF, 64, o, ROUTINE);
        p.say("routine-recv-pend", r);
        p.alertable("routine-sleep-before", &mut calls);
        p.send(c, b"apc");
        p.alertable("routine-sleep", &mut calls);
        p.m.write_bytes(TEXT, b"w").unwrap();
        let o = p.fresh(0, false);
        let r = p.wsasend(a, TEXT, 1, o, ROUTINE);
        p.say("routine-send", r);
        p.alertable("routine-send-sleep", &mut calls);
        let o = p.fresh(0, false);
        let r = p.wsarecv(a, BUF, 64, o, ROUTINE);
        p.say("routine-recv-close-pend", r);
        p.close(c);
        p.alertable("routine-close-sleep", &mut calls);
        p.close(a);

        // An event, no port: GetOverlappedResult.
        let (c, a) = p.pair(l, b"st");
        let o = p.fresh(0, true);
        p.recv_line("ev-pend", a, 0, 64, o);
        p.send(c, b"evt");
        let line = p.file_result(a, o);
        p.check(format!("ev-result {line}"));
        let wait = p.k32("WaitForSingleObject", &[u64::from(a), 0]);
        p.check(format!("ev-wait-handle wait={wait}"));
        p.close(a);
        p.close(c);
        // A socket without overlapped I/O with an OVERLAPPED: done in
        // the call; no port takes it.
        let c = p.ws2("WSASocketW", &[1, 1, 0, 0, 0, 0]);
        p.check(format!("sync-socket ok={}", u32::from(c != u32::MAX)));
        p.connect(c, b"st");
        let a = p.accept(l);
        p.send(a, b"sy");
        let o = p.fresh(0, true);
        p.recv_line("sync-wsarecv-ov", c, 0, 64, o);
        let bound = p.port(c, 0, 1);
        let e = p.ctx.shared.borrow().last_error;
        p.check(format!("sync-port ok={} err={e}", u32::from(bound != 0)));
        for s in [a, c, l] {
            p.close(s);
        }
    }
}

#[test]
fn the_socket_is_a_file_handle_for_readfile_writefile_and_the_handle_calls() {
    for x64 in [false, true] {
        // (A drive of its own each: the socket files stay.)
        let _drive = TestDir::drive(if x64 { "afunix2199-files-x64" } else { "afunix2199-files-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"fh");
        let (c, a) = p.pair(l, b"fh");
        // Sockets with overlapped I/O: without an OVERLAPPED too.
        let line = p.write_file(c, b"w", 0);
        p.check(format!("ov-writefile-none {line}"));
        let line = p.file_io(true, a, 32, 0);
        p.check(format!("ov-readfile-none {line}"));
        let fo = p.fresh(0, true);
        let line = p.write_file(c, b"file", fo);
        let (st, high) = (p.internal(fo), p.high(fo));
        p.check(format!("ov-writefile {line} st={st:#x} high={high}"));
        let line = p.file_io(true, a, 32, fo);
        let (st, high) = (p.internal(fo), p.high(fo));
        p.check(format!("ov-readfile-ready {line} st={st:#x} high={high}"));
        let fo = p.fresh(0, true);
        let line = p.file_io(true, a, 32, fo);
        let st = p.internal(fo);
        p.check(format!("ov-readfile-pend {line} st={st:#x}"));
        let line = p.file_result(a, fo);
        p.check(format!("ov-readfile-incomplete {line}"));
        assert_eq!(p.ret("shutdown", &[c, 1]), (0, 0));
        p.settle();
        let event = p.event_of(fo);
        let wait = p.k32("WaitForSingleObject", &[event, 0]);
        let line = p.file_result(a, fo);
        let st = p.internal(fo);
        p.check(format!("ov-readfile-eof wait={wait} {line} st={st:#x}"));
        let fo = p.fresh(0, true);
        let line = p.file_io(true, a, 32, fo);
        let st = p.internal(fo);
        p.check(format!("ov-readfile-after-eof {line} st={st:#x}"));
        let kind = p.k32("GetFileType", &[u64::from(a)]);
        p.check(format!("filetype={kind}"));
        p.ctx.shared.borrow_mut().last_error = 0;
        let size = p.k32("GetFileSize", &[u64::from(a), 0]) as u32;
        let e = p.ctx.shared.borrow().last_error;
        p.check(format!("filesize={size} gle={e}"));
        let r = p.ok("FlushFileBuffers", &[u64::from(a)]);
        p.said("flush", r);
        let me = if x64 { u64::MAX } else { u64::from(u32::MAX) };
        p.m.write_ptr(OUT, 0).unwrap();
        let r = p.ok("DuplicateHandle", &[me, u64::from(a), me, u64::from(OUT), 0, 0, 2]);
        p.said("duplicate", r);
        let copy = p.m.read_ptr(OUT).unwrap() as u32;
        let r = p.send(copy, b"d");
        p.say("duplicate-send", r);
        let r = p.ok("CloseHandle", &[u64::from(copy)]);
        p.said("duplicate-close", r);
        let r = p.send(a, b"e");
        p.say("send-after-duplicate-closed", r);
        let r = p.ok("CloseHandle", &[u64::from(a)]);
        p.said("closehandle", r);
        let r = p.send(a, b"e");
        p.say("send-after-closehandle", r);
        let r = p.ret("closesocket", &[a]);
        p.say("closesocket-after-closehandle", r);
        p.close(c);

        // A reset under ReadFile.
        let (c, a) = p.pair(l, b"fh");
        p.send(a, b"unread");
        let fo = p.fresh(0, true);
        p.file_io(true, a, 32, fo);
        p.close(c);
        p.settle();
        let event = p.event_of(fo);
        let wait = p.k32("WaitForSingleObject", &[event, 0]);
        let line = p.file_result(a, fo);
        let st = p.internal(fo);
        p.check(format!("ov-readfile-reset wait={wait} {line} st={st:#x}"));
        let fo = p.fresh(0, true);
        let line = p.file_io(true, a, 32, fo);
        p.check(format!("ov-readfile-after-reset {line}"));
        let fo = p.fresh(0, true);
        let line = p.write_file(a, b"x", fo);
        p.check(format!("ov-writefile-after-reset {line}"));
        p.close(a);

        // Sockets without overlapped I/O.
        let c = p.ws2("WSASocketW", &[1, 1, 0, 0, 0, 0]);
        p.connect(c, b"fh");
        let a = p.accept(l);
        let line = p.write_file(c, b"sync", 0);
        p.check(format!("sync-writefile {line}"));
        p.send(a, b"back");
        let line = p.file_io(true, c, 32, 0);
        let data = String::from_utf8_lossy(&p.m.read_bytes(BUF, 4).unwrap()).into_owned();
        p.check(format!("sync-readfile {line} data={data}"));
        p.send(a, b"more");
        let fo = p.fresh(0, true);
        let line = p.file_io(true, c, 32, fo);
        let (st, high, event) = (p.internal(fo), p.high(fo), p.event_of(fo));
        let set = p.k32("WaitForSingleObject", &[event, 0]);
        p.check(format!("sync-readfile-ov {line} st={st:#x} high={high} event={set}"));
        assert_eq!(p.ret("shutdown", &[a, 1]), (0, 0));
        let line = p.file_io(true, c, 32, 0);
        p.check(format!("sync-readfile-eof {line}"));
        let kind = p.k32("GetFileType", &[u64::from(c)]);
        p.check(format!("sync-filetype={kind}"));
        // The accepted side closes with "sync" and more of the client's
        // unread: a reset (not its shutdown before, #2290).
        p.close(a);
        let line = p.write_file(c, b"gone", 0);
        p.check(format!("sync-writefile-closed-peer {line}"));
        let line = p.write_file(c, b"gone", 0);
        p.check(format!("sync-writefile-reset {line}"));
        let line = p.file_io(true, c, 32, 0);
        p.check(format!("sync-readfile-reset {line}"));
        for s in [c, l] {
            p.close(s);
        }
    }
}

#[path = "close_tests.rs"]
mod closes;

/// Whether the test's thread, waiting for `key` of process `pid`, is
/// woken by `act` (its park not waited for: no clock).
fn woken(pid: u32, act: impl FnOnce()) -> bool {
    let keys = [kobj::KEY_HANDLE | 0x7777];
    let _interest = kobj::interest(pid, &keys);
    // (Wakes of before are used up.)
    kobj::park(std::time::Duration::ZERO);
    act();
    kobj::park(std::time::Duration::ZERO)
}

#[test]
fn what_a_peer_in_another_process_does_wakes_the_process_whose_io_it_ends() {
    let _drive = TestDir::drive("afunix2199-wake");
    let (mut server, mut client) = (P::new(true), P::new(false));
    let l = server.listener(b"wk");
    let port = server.port(l, 0, 1);
    // Nothing under way: a connect wakes nobody.
    let idle = client.socket();
    assert!(!woken(server.pid(), || assert_eq!(client.connect(idle, b"wk"), (0, 0))));
    let first = server.accept(l);
    // An AcceptEx under way: the connect that ends it wakes the listener's
    // process, whose look posts its packet.
    let accepted = server.socket();
    let ov = server.fresh(0, false);
    assert_eq!(server.accept_ex(l, accepted, 0, 0, ROOM, ov), (0, 997));
    let c = client.socket();
    assert!(woken(server.pid(), || assert_eq!(client.connect(c, b"wk"), (0, 0))));
    server.settle();
    assert_eq!(server.ok("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), 0]), (1, 0));
    // A socket with nothing under way is not woken by what is sent to it.
    assert!(!woken(server.pid(), || assert_eq!(client.send(idle, b"quiet"), (5, 0))));
    // A receive under way: data, then the peer's close, wake its process.
    server.port(accepted, port, 2);
    let ov = server.fresh(0, false);
    assert_eq!(server.wsarecv(accepted, BUF, 64, ov, 0), (-1, 997));
    assert!(!crate::win32::dlls::registry::busy(&server.ctx), "no thread comes back on a timer for it");
    assert!(woken(server.pid(), || assert_eq!(client.send(c, b"data"), (4, 0))));
    server.settle();
    assert_eq!(server.ok("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), 0]), (1, 0));
    assert_eq!((server.m.read_u32(N).unwrap(), server.m.read_ptr(KEY).unwrap(), server.m.read_bytes(BUF, 4).unwrap()), (4, 2, b"data".to_vec()));
    let ov = server.fresh(0, false);
    assert_eq!(server.wsarecv(accepted, BUF, 64, ov, 0), (-1, 997));
    assert!(woken(server.pid(), || client.close(c)));
    server.settle();
    assert_eq!(server.ok("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), 0]), (1, 0));
    assert_eq!(server.m.read_u32(N).unwrap(), 0);
    // A send under way: the peer's last read wakes the sender's process.
    let c = client.socket();
    assert_eq!(client.connect(c, b"wk"), (0, 0));
    let a = server.accept(l);
    server.port(a, port, 3);
    server.m.write_bytes(BIG, &vec![b'y'; 65536]).unwrap();
    for i in 0..3 {
        let o = server.fresh(i, false);
        server.wsasend(a, BIG, 65536, o, 0);
    }
    assert_eq!(server.error(), 997);
    assert!(!woken(server.pid(), || assert_eq!(client.ws2("recv", &[c, BIG, 65536, 0]), 65536)), "the peer has not read everything yet");
    assert!(woken(server.pid(), || assert_eq!(client.ws2("recv", &[c, BIG, 65536, 0]), 65536)));
    server.settle();
    assert_eq!(server.internal(OVS + 0x80), 0x103, "kept until its packet is taken");
    for _ in 0..3 {
        assert_eq!(server.ok("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), 0]), (1, 0));
    }
    assert_eq!((server.internal(OVS + 0x80), server.high(OVS + 0x80)), (0, 65536));
    // A selection: what the peer sends wakes the process, whose look
    // sets the event.
    let event = server.ws2("WSACreateEvent", &[]);
    assert_eq!(server.ret("WSAEventSelect", &[first, event, 0x01 | 0x20]), (0, 0));
    assert!(!crate::win32::dlls::registry::busy(&server.ctx), "no thread comes back on a timer for a selection");
    assert!(woken(server.pid(), || assert_eq!(client.send(idle, b"more"), (4, 0))));
    server.settle();
    assert_eq!(server.k32("WaitForSingleObject", &[u64::from(event), 0]), 0);
    for s in [first, accepted, a, l] {
        server.close(s);
    }
    client.close(c);
    client.close(idle);
}

#[test]
fn a_wait_on_a_completion_port_ends_when_a_peer_on_another_thread_sends() {
    let _drive = TestDir::drive("afunix2199-threads");
    let mut server = P::new(true);
    let l = server.listener(b"th");
    // The peer's process, on a thread of its own, started before the
    // wait it ends: it connects and sends, then waits to be let go.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let drive = _drive.to_path_buf();
    let peer = std::thread::spawn(move || {
        // (The test's drive is its thread's: this one's too.)
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(drive));
        let mut client = P::new(true);
        let c = client.socket();
        assert_eq!(client.connect(c, b"th"), (0, 0));
        assert_eq!(client.send(c, b"across"), (6, 0));
        let _ = wait.recv();
        client.close(c);
    });
    // (Its connection, accepted when it has come: a blocking accept with
    // the peer there to answer.)
    let a = server.accept(l);
    let port = server.port(a, 0, 9);
    let ov = server.fresh(0, false);
    let r = server.wsarecv(a, BUF, 64, ov, 0);
    assert!(r == (-1, 997) || r == (0, 0), "{r:?}");
    assert_eq!(server.ok("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), u64::from(u32::MAX)]), (1, 0));
    assert_eq!((server.m.read_u32(N).unwrap(), server.m.read_ptr(KEY).unwrap(), server.m.read_bytes(BUF, 6).unwrap()), (6, 9, b"across".to_vec()));
    // The peer's close ends the next receive, waited for on the port.
    let ov = server.fresh(0, false);
    assert_eq!(server.wsarecv(a, BUF, 64, ov, 0), (-1, 997));
    go.send(()).unwrap();
    assert_eq!(server.ok("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), u64::from(u32::MAX)]), (1, 0));
    assert_eq!(server.m.read_u32(N).unwrap(), 0);
    peer.join().unwrap();
    server.close(a);
    server.close(l);
}
