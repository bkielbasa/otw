//! AF_UNIX sockets (#2175) against what `afunix2175.c` printed on Windows
//! (`testdata/afunix2175-windows.txt`, `afunix2175-st-windows.txt`),
//! line for line, in a 32-bit and a 64-bit process: one process, and two
//! (a client in a process of its own connecting to its parent's
//! listener), their calls made in turn on the test's thread. The socket
//! files are on the test's own drive C:; no host socket is opened, and
//! nothing waits with nobody to answer (a blocking call is made only
//! with what it waits for there).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, ApiContext, GuestMemory, ImportName};

const ROUND1: &str = include_str!("testdata/afunix2175-windows.txt");
const ROUND2: &str = include_str!("testdata/afunix2175-st-windows.txt");

const ADDR: u32 = 0x6000;
const LEN: u32 = 0x6100;
const OUT: u32 = 0x6200;
const OUT_LEN: u32 = 0x6280;
const TEXT: u32 = 0x6300;
const BUF: u32 = 0x6400;
const NE: u32 = 0x6600;
const READ_SET: u32 = 0x8000;
const WRITE_SET: u32 = 0x8400;
const EXCEPT_SET: u32 = 0x8800;
const TIMEVAL: u32 = 0x8C00;
const POLLFD: u32 = 0x8D00;
const STRING: u32 = 0x8E00;
const BIG: u32 = 0x1_0000;

const SOL_SOCKET: u32 = 0xFFFF;
const FIONBIO: u32 = 0x8004_667E;
const FIONREAD: u32 = 0x4004_667F;
const SO_RCVBUF: u32 = 0x1002;
const SO_SNDBUF: u32 = 0x1001;
const SO_LINGER: u32 = 0x0080;
const MSG_PEEK: u32 = 2;
const MSG_OOB: u32 = 1;
const MSG_WAITALL: u32 = 8;
const MSG_DONTROUTE: u32 = 4;

/// What Windows printed for the line that starts `label` (a space after).
fn windows(label: &str) -> &'static str {
    let prefix = format!("{label} ");
    ROUND1.lines().chain(ROUND2.lines()).find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"))
}

/// Bytes as the probe prints them: a NUL as \0, others outside the
/// printable range (and `"`, `\`) as \xNN; drive C:'s root (the test's
/// folder) as <T>.
fn show(bytes: &[u8]) -> String {
    let (mut text, rest) = match bytes.strip_prefix(b"C:\\") {
        Some(rest) => ("\"<T>".to_string(), rest),
        None => ("\"".to_string(), bytes),
    };
    for &b in rest {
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

/// A process: its state, memory and an event of its own.
struct P {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    ev: u32,
}

impl P {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = pid;
        }
        let mut p = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, ev: 0 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x5000]), 0);
        p.ev = p.ws2("WSACreateEvent", &[]);
        p
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().ext.get::<super::WinSockState>().last_error
    }

    /// The call's value as an int and its error (0 when it did not fail).
    fn ret(&mut self, name: &str, args: &[u32]) -> (i32, u32) {
        let r = self.ws2(name, args) as i32;
        (r, if r == -1 { self.error() } else { 0 })
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    /// The leaf's poll, as a wait of the process makes it.
    fn settle(&mut self) {
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
    }

    fn check(&self, line: String) {
        let label = line.split(' ').next().unwrap();
        let label = if label == "st" { line.splitn(3, ' ').take(2).collect::<Vec<_>>().join(" ") } else { label.to_string() };
        assert_eq!(line, windows(&label), "{}", if self.x64 { "x64" } else { "x86" });
    }

    fn say(&mut self, label: &str, (r, e): (i32, u32)) {
        self.check(format!("{label} ret={r} err={e}"));
    }

    fn socket(&mut self) -> u32 {
        let s = self.ws2("socket", &[1, 1, 0]);
        assert_ne!(s, u32::MAX);
        s
    }

    fn made(&mut self, label: &str, name: &str, args: &[u32]) {
        let s = self.ws2(name, args);
        let line = if s == u32::MAX { format!("{label} ok=0 err={}", self.error()) } else { format!("{label} ok=1 err=0") };
        if s != u32::MAX {
            self.ws2("closesocket", &[s]);
        }
        self.check(line);
    }

    /// A SOCKADDR_UN of `path` at ADDR: its length (110).
    fn addr(&mut self, path: &[u8]) -> u32 {
        let mut bytes = vec![1, 0];
        bytes.extend_from_slice(&path[..path.len().min(108)]);
        bytes.resize(110, 0);
        self.m.write_bytes(ADDR, &bytes).unwrap();
        110
    }

    fn bind(&mut self, s: u32, path: &[u8], len: u32) -> (i32, u32) {
        self.addr(path);
        self.ret("bind", &[s, ADDR, len])
    }

    fn connect(&mut self, s: u32, path: &[u8]) -> (i32, u32) {
        let len = self.addr(path);
        self.ret("connect", &[s, ADDR, len])
    }

    fn address_text(&mut self, len: u32) -> String {
        let mut text = format!(" len={len}");
        let bytes = self.m.read_bytes(ADDR, 110).unwrap();
        if len >= 2 {
            text.push_str(&format!(" fam={}", u16::from_le_bytes([bytes[0], bytes[1]])));
        }
        if len > 2 {
            text.push_str(&format!(" path={}", show(&bytes[2..(len as usize).min(110)])));
        }
        text
    }

    /// getsockname or getpeername into ADDR (0xCC first), `len` the room.
    fn name_of(&mut self, label: &str, s: u32, peer: bool, len: u32) -> String {
        self.m.write_bytes(ADDR, &[0xCC; 110]).unwrap();
        self.m.write_u32(LEN, len).unwrap();
        let (r, e) = self.ret(if peer { "getpeername" } else { "getsockname" }, &[s, ADDR, LEN]);
        let len = self.m.read_u32(LEN).unwrap();
        let line = format!("{label} ret={r} err={e}");
        if r == 0 { line + &self.address_text(len) } else { line + &format!(" len={len}") }
    }

    fn names(&mut self, label: &str, s: u32) {
        let line = self.name_of(&format!("{label}-sockname"), s, false, 110);
        self.check(line);
        let line = self.name_of(&format!("{label}-peername"), s, true, 110);
        self.check(line);
    }

    fn get_opt(&mut self, s: u32, label: &str, level: u32, name: u32) {
        self.m.write_u32(OUT, 0x5A5A_5A5A).unwrap();
        self.m.write_u32(OUT_LEN, 4).unwrap();
        let (r, e) = self.ret("getsockopt", &[s, level, name, OUT, OUT_LEN]);
        let (len, val) = (self.m.read_u32(OUT_LEN).unwrap(), self.m.read_u32(OUT).unwrap() as i32);
        self.check(format!("getopt-{label} ret={r} err={e} len={len} val={val}"));
    }

    fn set_opt(&mut self, s: u32, label: &str, level: u32, name: u32, value: u32) {
        self.m.write_u32(OUT, value).unwrap();
        let r = self.ret("setsockopt", &[s, level, name, OUT, 4]);
        self.say(&format!("setopt-{label}"), r);
    }

    fn set(&mut self, s: u32, name: u32, value: u32) {
        self.m.write_u32(OUT, value).unwrap();
        assert_eq!(self.ws2("setsockopt", &[s, SOL_SOCKET, name, OUT, 4]), 0);
    }

    fn nonblocking(&mut self, s: u32, on: bool) {
        self.m.write_u32(OUT, u32::from(on)).unwrap();
        assert_eq!(self.ws2("ioctlsocket", &[s, FIONBIO, OUT]), 0);
    }

    fn fd_set(&mut self, at: u32, s: u32) {
        self.m.write_u32(at, 1).unwrap();
        let size = if self.x64 { 8 } else { 4 };
        self.m.write_bytes(at + size, &u64::from(s).to_le_bytes()[..size as usize]).unwrap();
    }

    fn in_set(&mut self, at: u32) -> u32 {
        u32::from(self.m.read_u32(at).unwrap() != 0)
    }

    /// select (timeout 0) with `s` in all three sets, then WSAPoll of
    /// POLLRDNORM | POLLWRNORM, as the probe's `ready`.
    fn ready_line(&mut self, label: &str, s: u32) -> String {
        for at in [READ_SET, WRITE_SET, EXCEPT_SET] {
            self.fd_set(at, s);
        }
        self.m.write_bytes(TIMEVAL, &[0; 8]).unwrap();
        let (n, e) = self.ret("select", &[0, READ_SET, WRITE_SET, EXCEPT_SET, TIMEVAL]);
        let (r, w, x) = (self.in_set(READ_SET), self.in_set(WRITE_SET), self.in_set(EXCEPT_SET));
        let size = if self.x64 { 8 } else { 4 };
        self.m.write_bytes(POLLFD, &u64::from(s).to_le_bytes()[..size as usize]).unwrap();
        self.m.write_bytes(POLLFD + size, &[0x10, 0x01, 0, 0]).unwrap();
        let (m, pe) = self.ret("WSAPoll", &[POLLFD, 1, 0]);
        let revents = u16::from_le_bytes(self.m.read_bytes(POLLFD + size + 2, 2).unwrap().try_into().unwrap());
        format!("{label} select={n} err={e} r={r} w={w} x={x} poll={m} err={pe} revents={revents:#x}")
    }

    fn ready(&mut self, label: &str, s: u32) {
        let line = self.ready_line(label, s);
        self.check(line);
    }

    fn fionread(&mut self, s: u32) -> (i32, u32, u32) {
        self.m.write_u32(OUT, 0xDEAD).unwrap();
        let (r, e) = self.ret("ioctlsocket", &[s, FIONREAD, OUT]);
        (r, e, self.m.read_u32(OUT).unwrap())
    }

    /// Round 2's `st_ready`: the ready line and FIONREAD's.
    fn st_ready(&mut self, label: &str, s: u32) {
        let (r, e, n) = self.fionread(s);
        let line = self.ready_line(&format!("st {label}"), s);
        self.check(line);
        self.check(format!("st {label}-fionread ret={r} err={e} n={n}"));
    }

    fn send(&mut self, s: u32, data: &[u8], flags: u32) -> (i32, u32) {
        self.m.write_bytes(TEXT, data).unwrap();
        self.ret("send", &[s, TEXT, data.len() as u32, flags])
    }

    fn recv(&mut self, s: u32, len: u32, flags: u32) -> (i32, u32, String) {
        self.m.write_bytes(BUF, &[0; 64]).unwrap();
        let (r, e) = self.ret("recv", &[s, BUF, len, flags]);
        let data = if r > 0 { String::from_utf8_lossy(&self.m.read_bytes(BUF, r as usize).unwrap()).into_owned() } else { String::new() };
        (r, e, data)
    }

    fn st_send(&mut self, label: &str, s: u32, data: &[u8], flags: u32) {
        let r = self.send(s, data, flags);
        self.say(&format!("st {label}"), r);
    }

    fn st_recv(&mut self, label: &str, s: u32, len: u32, flags: u32) {
        let (r, e, data) = self.recv(s, len, flags);
        self.check(format!("st {label} ret={r} err={e} data={data}"));
    }

    fn st_error(&mut self, label: &str, s: u32) {
        self.m.write_u32(OUT, 0x5A5A).unwrap();
        self.m.write_u32(OUT_LEN, 4).unwrap();
        let (r, _) = self.ret("getsockopt", &[s, SOL_SOCKET, 0x1007, OUT, OUT_LEN]);
        let v = self.m.read_u32(OUT).unwrap();
        self.check(format!("st {label}-so-error ret={r} val={v}"));
    }

    /// A listener at `path` (bound and listening).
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

    /// WaitForSingleObject(event, 0) and WSAEnumNetworkEvents, as the
    /// probe's `net_events` (its wait of 1 s: the leaf's poll first).
    fn net_events(&mut self, label: &str, s: u32, ev: u32) {
        self.settle();
        let wait = self.k32("WaitForSingleObject", &[u64::from(ev), 0]);
        self.m.write_bytes(NE, &[0; 44]).unwrap();
        let (r, e) = self.ret("WSAEnumNetworkEvents", &[s, ev, NE]);
        let events = self.m.read_u32(NE).unwrap();
        let mut line = format!("{label} wait={wait} ret={r} err={e} events={events:#x}");
        for i in 0..10 {
            if events & (1 << i) != 0 {
                line.push_str(&format!(" e{i}={}", self.m.read_u32(NE + 4 + 4 * i).unwrap()));
            }
        }
        self.check(line);
    }

    /// The host file a path on drive C: is.
    fn host(&self, path: &str) -> std::path::PathBuf {
        crate::win32::crt::host_path(format!("C:\\{path}").as_bytes()).unwrap()
    }

    fn delete(&mut self, path: &str) -> u64 {
        self.m.write_bytes(STRING, format!("{path}\0").as_bytes()).unwrap();
        self.k32("DeleteFileA", &[u64::from(STRING)])
    }
}

#[test]
fn sockets_are_made_as_on_windows_and_ws2_32_has_no_socketpair() {
    let _drive = TestDir::drive("afunix2175-make");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        p.made("socket-stream-0", "socket", &[1, 1, 0]);
        p.made("socket-stream-6", "socket", &[1, 1, 6]);
        p.made("socket-stream-1", "socket", &[1, 1, 1]);
        p.made("socket-dgram-0", "socket", &[1, 2, 0]);
        p.made("socket-dgram-17", "socket", &[1, 2, 17]);
        p.made("socket-raw-0", "socket", &[1, 3, 0]);
        p.made("socket-seqpacket-0", "socket", &[1, 5, 0]);
        p.made("socket-type0-0", "socket", &[1, 0, 0]);
        p.made("wsasocket-overlapped", "WSASocketW", &[1, 1, 0, 0, 0, 1]);
        p.made("wsasocket-plain", "WSASocketW", &[1, 1, 0, 0, 0, 0]);
        p.made("wsasocket-dgram", "WSASocketW", &[1, 2, 0, 0, 0, 0]);
        assert_eq!(windows("socketpair-export"), "socketpair-export present=0");
        assert!(super::super::arg_count("socketpair").is_none());
    }
}

#[test]
fn the_catalogue_has_windows_af_unix_entry() {
    let _drive = TestDir::drive("afunix2175-catalogue");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        p.m.write_u32(OUT_LEN, 0x2000).unwrap();
        let n = p.ws2("WSAEnumProtocolsW", &[0, BIG, OUT_LEN]);
        let infos: Vec<Vec<u8>> = (0..n).map(|i| p.m.read_bytes(BIG + 628 * i, 628).unwrap()).collect();
        let unix: Vec<(usize, &Vec<u8>)> = infos.iter().enumerate().filter(|(_, info)| info[76] == 1).collect();
        assert_eq!(windows("proto-count"), format!("proto-count unix={}", unix.len()));
        let (index, info) = unix[0];
        let int = |at: usize| u32::from_le_bytes(info[at..at + 4].try_into().unwrap());
        let g = &info[20..36];
        let guid = format!(
            "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
            int(20),
            u16::from_le_bytes([g[4], g[5]]),
            u16::from_le_bytes([g[6], g[7]]),
            g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
        );
        let name: String = info[116..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).map(|u| char::from(u as u8)).collect();
        let line = format!(
            "proto index={index} fam={} type={} proto={} maxsock={} minsock={} flags1={:#x} flags2={:#x} flags3={:#x} flags4={:#x} pflags={:#x} ver={} protmax={} offset={} order={} sec={} msg={} reserved={} chain={} guid={guid} name=\"{name}\"",
            int(76), int(88), int(92), int(80), int(84), int(0), int(4), int(8), int(12), int(16), int(72), int(96), int(100), int(104), int(104), int(108), int(112), int(40)
        );
        p.check(line);
        // SO_PROTOCOL_INFOW of a socket is the same entry.
        let s = p.socket();
        p.m.write_u32(OUT_LEN, 628).unwrap();
        let (r, e) = p.ret("getsockopt", &[s, SOL_SOCKET, 0x2005, BIG, OUT_LEN]);
        assert_eq!((r, e, p.m.read_u32(OUT_LEN).unwrap()), (0, 0, 628));
        assert_eq!(p.m.read_bytes(BIG, 628).unwrap(), *info);
        assert!(windows("getopt-protocol-info").starts_with("getopt-protocol-info ret=0 err=0 len=628 fam=1 type=1 proto=0 maxsock=110 minsock=2 flags1=0x20026"));
    }
}

#[test]
fn options_answer_as_on_windows() {
    let _drive = TestDir::drive("afunix2175-options");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        let s = p.socket();
        for (label, level, name) in [
            ("type", SOL_SOCKET, 0x1008),
            ("acceptconn", SOL_SOCKET, 0x2),
            ("rcvbuf", SOL_SOCKET, SO_RCVBUF),
            ("sndbuf", SOL_SOCKET, SO_SNDBUF),
            ("reuseaddr", SOL_SOCKET, 0x4),
            ("exclusiveaddruse", SOL_SOCKET, !0x4),
            ("keepalive", SOL_SOCKET, 0x8),
            ("broadcast", SOL_SOCKET, 0x20),
            ("oobinline", SOL_SOCKET, 0x100),
            ("dontlinger", SOL_SOCKET, !0x80),
            ("error", SOL_SOCKET, 0x1007),
            ("rcvtimeo", SOL_SOCKET, 0x1006),
            ("sndtimeo", SOL_SOCKET, 0x1005),
            ("nodelay", 6, 1),
        ] {
            p.get_opt(s, label, level, name);
        }
        p.m.write_bytes(OUT, &[0x5A; 4]).unwrap();
        p.m.write_u32(OUT_LEN, 4).unwrap();
        let (r, e) = p.ret("getsockopt", &[s, SOL_SOCKET, SO_LINGER, OUT, OUT_LEN]);
        let b = p.m.read_bytes(OUT, 4).unwrap();
        let line = format!("getopt-linger ret={r} err={e} len={} onoff={} linger={}", p.m.read_u32(OUT_LEN).unwrap(), u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
        p.check(line);
        p.set_opt(s, "rcvbuf", SOL_SOCKET, SO_RCVBUF, 4096);
        p.get_opt(s, "rcvbuf-after", SOL_SOCKET, SO_RCVBUF);
        p.set_opt(s, "sndbuf", SOL_SOCKET, SO_SNDBUF, 4096);
        p.get_opt(s, "sndbuf-after", SOL_SOCKET, SO_SNDBUF);
        p.set_opt(s, "reuseaddr", SOL_SOCKET, 0x4, 1);
        p.get_opt(s, "reuseaddr-after", SOL_SOCKET, 0x4);
        p.set_opt(s, "exclusiveaddruse", SOL_SOCKET, !0x4, 1);
        p.set_opt(s, "keepalive", SOL_SOCKET, 0x8, 1);
        p.get_opt(s, "keepalive-after", SOL_SOCKET, 0x8);
        p.set_opt(s, "broadcast", SOL_SOCKET, 0x20, 1);
        p.set_opt(s, "oobinline", SOL_SOCKET, 0x100, 1);
        p.set_opt(s, "rcvtimeo", SOL_SOCKET, 0x1006, 1500);
        p.get_opt(s, "rcvtimeo-after", SOL_SOCKET, 0x1006);
        p.set_opt(s, "sndtimeo", SOL_SOCKET, 0x1005, 1500);
        p.set_opt(s, "nodelay", 6, 1, 1);
        p.set_opt(s, "linger", SOL_SOCKET, SO_LINGER, 1);
        p.close(s);
        let l = p.listener(b"opt-srv");
        let (c, a) = p.pair(l, b"opt-srv");
        p.get_opt(l, "listener-acceptconn", SOL_SOCKET, 0x2);
        p.get_opt(c, "client-acceptconn", SOL_SOCKET, 0x2);
        p.get_opt(c, "client-rcvbuf", SOL_SOCKET, SO_RCVBUF);
        p.get_opt(a, "accepted-sndbuf", SOL_SOCKET, SO_SNDBUF);
        p.get_opt(a, "accepted-type", SOL_SOCKET, 0x1008);
        p.set_opt(c, "client-nodelay", 6, 1, 1);
        p.set_opt(c, "client-keepalive", SOL_SOCKET, 0x8, 1);
        for s in [c, a, l] {
            p.close(s);
        }
        assert_eq!(p.delete("opt-srv"), 1);
    }
}

#[test]
fn binds_name_sockets_and_make_their_files_as_on_windows() {
    let _drive = TestDir::drive("afunix2175-binds");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        std::fs::create_dir_all(p.host("sub")).unwrap();
        std::fs::write(p.host("plain.txt"), b"").unwrap();
        let s = p.socket();
        p.names("unbound", s);
        for len in [0, 1, 2] {
            let line = p.name_of(&format!("unbound-sockname-len{len}"), s, false, len);
            p.check(line);
        }
        let r = p.bind(s, b"sock-a", 110);
        p.say("bind-full", r);
        p.names("bound", s);
        for len in [4, 8, 2] {
            let line = p.name_of(&format!("bound-sockname-len{len}"), s, false, len);
            p.check(line);
        }
        // The socket file (OTW's is a plain empty file, #2175's follow-up).
        assert_eq!(std::fs::metadata(p.host("sock-a")).map(|m| m.len()).ok(), Some(0));
        let r = p.bind(s, b"sock-a2", 110);
        p.say("bind-again", r);
        let r = p.ret("listen", &[s, 1]);
        p.say("listen-bound", r);
        let s2 = p.socket();
        let r = p.bind(s2, b"sock-a", 110);
        p.say("bind-taken-open", r);
        p.close(s2);
        let r = p.ret("closesocket", &[s]);
        p.say("close-bound", r);
        assert!(p.host("sock-a").exists(), "the file stays");
        let s2 = p.socket();
        let r = p.bind(s2, b"sock-a", 110);
        p.say("bind-taken-closed", r);
        p.close(s2);
        let s = p.socket();
        let r = p.connect(s, b"sock-a");
        p.say("connect-closed-file", r);
        p.close(s);
        assert!(windows("delete-closed").starts_with("delete-closed ret=1"));
        assert_eq!(p.delete("sock-a"), 1);
        assert!(!p.host("sock-a").exists());
        let s2 = p.socket();
        let r = p.bind(s2, b"sock-a", 110);
        p.say("bind-after-delete", r);
        assert_eq!(p.delete("sock-a"), 1);
        p.names("deleted-bound", s2);
        p.close(s2);

        for (label, path, len, file) in [("len-nul", &b"sock-b"[..], 9, "sock-b"), ("len-nonul", b"sock-c", 8, "sock-c"), ("len-short", b"sock-d", 5, "soc")] {
            let s = p.socket();
            let r = p.bind(s, path, len);
            p.say(&format!("bind-{label}"), r);
            p.names(label, s);
            assert!(p.host(file).exists(), "{file}");
            p.close(s);
            assert_eq!(p.delete(file), 1);
        }
        for (label, names, path, len) in [("len2", "len2", &b""[..], 2), ("empty-full", "empty-full", b"", 110)] {
            let s = p.socket();
            let r = p.bind(s, path, len);
            p.say(&format!("bind-{label}"), r);
            p.names(names, s);
            p.close(s);
        }
        for (label, len) in [("len1", 1), ("len0", 0)] {
            let s = p.socket();
            let r = p.bind(s, b"x", len);
            p.say(&format!("bind-{label}"), r);
            p.close(s);
        }
        for (label, len) in [("len111", 111), ("len118", 118)] {
            let s = p.socket();
            let r = p.bind(s, b"sock-e", len);
            p.say(&format!("bind-{label}"), r);
            p.close(s);
            assert_eq!(p.delete("sock-e"), 1);
        }
        let long = [b'p'; 108];
        for (label, names, n) in [("108-nonul", "p108", 108), ("107", "p107", 107)] {
            let s = p.socket();
            let r = p.bind(s, &long[..n], 110);
            p.say(&format!("bind-{label}"), r);
            p.names(names, s);
            p.close(s);
            assert_eq!(p.delete(std::str::from_utf8(&long[..n]).unwrap()), 1);
        }
        let s = p.socket();
        let r = p.bind(s, b"\0abs2175", 2 + 1 + 7);
        p.say("bind-abstract", r);
        p.names("abstract", s);
        p.close(s);
        let s = p.socket();
        let r = p.bind(s, b"\0abs2175", 110);
        p.say("bind-abstract-full", r);
        p.close(s);
        for (label, path) in [("missing-dir", &b"nodir\\sock"[..]), ("plain-file", b"plain.txt"), ("folder", b"sub")] {
            let s = p.socket();
            let r = p.bind(s, path, 110);
            p.say(&format!("bind-{label}"), r);
            p.close(s);
        }
        // An absolute path: its name as given (Windows' folder was longer).
        let s = p.socket();
        let r = p.bind(s, b"C:\\sock-abs", 110);
        p.say("bind-absolute", r);
        let line = p.name_of("absolute-sockname", s, false, 110);
        assert_eq!(line, windows("absolute-sockname").replace("len=52", "len=14"));
        p.close(s);
        assert_eq!(p.delete("sock-abs"), 1);
        let s = p.socket();
        let r = p.bind(s, b"sub/sock-f", 110);
        p.say("bind-slash", r);
        p.names("slash", s);
        assert!(p.host("sub\\sock-f").exists());
        p.close(s);
        assert_eq!(p.delete("sub\\sock-f"), 1);
        // UTF-8: `u-é`.
        let s = p.socket();
        let r = p.bind(s, "u-\u{e9}".as_bytes(), 110);
        p.say("bind-utf8", r);
        assert_eq!(windows("utf8-name"), "utf8-name 0075 002d 00e9");
        assert!(p.host("u-\u{e9}").exists());
        p.close(s);
        std::fs::remove_file(p.host("u-\u{e9}")).unwrap();
        let s = p.socket();
        p.addr(b"sock-g");
        p.m.write_bytes(ADDR, &[2, 0]).unwrap();
        let r = p.ret("bind", &[s, ADDR, 110]);
        p.say("bind-wrong-family", r);
        let r = p.ret("bind", &[s, 0, 110]);
        p.say("bind-null", r);
        p.close(s);
        let s = p.socket();
        let r = p.ret("listen", &[s, 1]);
        p.say("listen-unbound", r);
        p.close(s);
        std::fs::remove_file(p.host("plain.txt")).unwrap();
        std::fs::remove_dir(p.host("sub")).unwrap();
    }
}

#[test]
fn connects_accepts_and_their_names_are_as_on_windows() {
    let _drive = TestDir::drive("afunix2175-connects");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        std::fs::create_dir_all(p.host("sub")).unwrap();
        std::fs::write(p.host("plain.txt"), b"").unwrap();
        let l = p.socket();
        p.bind(l, b"srv1", 110);
        let r = p.ret("listen", &[l, 5]);
        p.say("listen", r);
        let r = p.ret("listen", &[l, 10]);
        p.say("listen-again", r);
        p.names("listener", l);
        p.ready("ready-listener-empty", l);
        let s = p.socket();
        let r = p.connect(s, b"missing");
        p.say("connect-missing", r);
        p.ready("ready-after-failed", s);
        p.close(s);
        for (label, path) in [("missing-dir", &b"nodir\\missing"[..]), ("plain-file", b"plain.txt"), ("folder", b"sub")] {
            let s = p.socket();
            let r = p.connect(s, path);
            p.say(&format!("connect-{label}"), r);
            p.close(s);
        }
        let s = p.socket();
        p.addr(b"");
        let r = p.ret("connect", &[s, ADDR, 2]);
        p.say("connect-len2", r);
        let r = p.ret("connect", &[s, ADDR, 110]);
        p.say("connect-empty", r);
        p.addr(b"\0abs2175");
        let r = p.ret("connect", &[s, ADDR, 10]);
        p.say("connect-abstract", r);
        p.close(s);
        let nl = p.socket();
        p.bind(nl, b"srv-nl", 110);
        let s = p.socket();
        let r = p.connect(s, b"srv-nl");
        p.say("connect-not-listening", r);
        p.close(s);
        p.close(nl);
        p.delete("srv-nl");
        let r = p.connect(l, b"srv1");
        p.say("connect-listener", r);

        let c = p.socket();
        p.ready("ready-client-unconnected", c);
        let r = p.connect(c, b"srv1");
        p.say("connect", r);
        p.names("client", c);
        p.ready("ready-listener-pending", l);
        p.ready("ready-client-connected", c);
        let r = p.connect(c, b"srv1");
        p.say("connect-again", r);
        p.m.write_bytes(ADDR, &[0xCC; 110]).unwrap();
        p.m.write_u32(LEN, 110).unwrap();
        let a = p.ws2("accept", &[l, ADDR, LEN]);
        let len = p.m.read_u32(LEN).unwrap();
        let line = format!("accept ok={} err=0", u32::from(a != u32::MAX)) + &p.address_text(len);
        p.check(line);
        p.names("accepted", a);
        p.ready("ready-accepted-empty", a);
        let line = p.name_of("listener-peername", l, true, 110);
        p.check(line);
        let c3 = p.socket();
        p.connect(c3, b"srv1");
        p.m.write_u32(LEN, 4).unwrap();
        let a3 = p.ws2("accept", &[l, ADDR, LEN]);
        let line = format!("accept-len4 ok={} err=0 len={}", u32::from(a3 != u32::MAX), p.m.read_u32(LEN).unwrap());
        p.check(line);
        p.close(a3);
        p.close(c3);
        let u = p.socket();
        let x = p.ws2("accept", &[u, 0, 0]);
        let line = format!("accept-unlistening ok={} err={}", u32::from(x != u32::MAX), p.error());
        p.check(line);
        p.close(u);

        let r = p.send(c, b"hello", 0);
        p.say("send", r);
        p.ready("ready-accepted-data", a);
        let (r, e, n) = p.fionread(a);
        p.check(format!("fionread ret={r} err={e} n={n}"));
        for (label, len, flags) in [("recv-peek", 2, MSG_PEEK), ("recv-part", 3, 0), ("recv-rest", 64, 0)] {
            let (r, e, data) = p.recv(a, len, flags);
            p.check(format!("{label} ret={r} err={e} data={data}"));
        }
        // The peer's process: this one.
        for (label, s) in [("peerpid-client", c), ("peerpid-accepted", a)] {
            p.m.write_u32(OUT, 0).unwrap();
            p.m.write_u32(OUT_LEN, 0xEE).unwrap();
            let (r, e) = p.ret("WSAIoctl", &[s, 0x5800_0100, 0, 0, OUT, 4, OUT_LEN, 0, 0]);
            let line = format!("{label} ret={r} err={e} got={} self={}", p.m.read_u32(OUT_LEN).unwrap(), u32::from(p.m.read_u32(OUT).unwrap() == p.pid()));
            p.check(line);
        }
        let (r, e) = p.ret("WSAIoctl", &[l, 0x5800_0100, 0, 0, OUT, 4, OUT_LEN, 0, 0]);
        p.check(format!("peerpid-listener ret={r} err={e}"));
        p.close(c);
        p.close(a);

        // A listener closed with a connection it did not accept.
        let ql = p.listener(b"srv-q");
        let qc = p.socket();
        p.connect(qc, b"srv-q");
        p.close(ql);
        p.ready("ready-listener-gone", qc);
        let (r, e, _) = p.recv(qc, 64, 0);
        p.say("recv-listener-gone", (r, e));
        let r = p.send(qc, b"x", 0);
        p.say("send-listener-gone", r);
        p.close(qc);
        assert!(p.host("srv-q").exists());
        let s = p.socket();
        let r = p.connect(s, b"srv-q");
        p.say("connect-listener-gone", r);
        p.close(s);
        p.delete("srv-q");
        // The file deleted while its socket listens.
        let dl = p.listener(b"srv-del");
        assert_eq!(p.delete("srv-del"), 1);
        let s = p.socket();
        let r = p.connect(s, b"srv-del");
        p.say("connect-deleted", r);
        p.close(s);
        p.close(dl);
        // A non-blocking connect: made, WSAEWOULDBLOCK, writable at once.
        let c = p.socket();
        p.nonblocking(c, true);
        let r = p.connect(c, b"srv1");
        p.say("connect-nonblocking", r);
        p.ready("ready-nonblocking-connect", c);
        p.get_opt(c, "error-nonblocking-connect", SOL_SOCKET, 0x1007);
        let a = p.accept(l);
        p.close(a);
        p.close(c);
        let c = p.socket();
        p.nonblocking(c, true);
        let r = p.connect(c, b"missing");
        p.say("connect-nonblocking-missing", r);
        p.ready("ready-nonblocking-missing", c);
        p.get_opt(c, "error-nonblocking-missing", SOL_SOCKET, 0x1007);
        p.close(c);
        // The backlog refuses nobody.
        let bl = p.socket();
        p.bind(bl, b"srv-bl", 110);
        p.ret("listen", &[bl, 1]);
        let mut clients = Vec::new();
        for i in 0..4 {
            let cs = p.socket();
            p.nonblocking(cs, true);
            let r = p.connect(cs, b"srv-bl");
            p.say(&format!("connect-backlog1-{i}"), r);
            clients.push(cs);
        }
        for cs in clients {
            p.close(cs);
        }
        p.close(bl);
        p.delete("srv-bl");
        let r = p.ret("closesocket", &[l]);
        p.say("close-listener", r);
        assert!(p.host("srv1").exists(), "the file stays");
        assert_eq!(p.delete("srv1"), 1);
        std::fs::remove_file(p.host("plain.txt")).unwrap();
        std::fs::remove_dir(p.host("sub")).unwrap();
    }
}

#[test]
fn a_stream_sends_receives_and_ends_as_on_windows() {
    let _drive = TestDir::drive("afunix2175-streams");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        let l = p.listener(b"srv-st");
        let path = &b"srv-st"[..];

        let (c, a) = p.pair(l, path);
        p.st_ready("empty", a);
        p.nonblocking(a, true);
        p.st_recv("recv-nonblocking-empty", a, 64, 0);
        p.st_recv("recv-zero-len-empty", a, 0, 0);
        p.st_recv("recv-peek-empty", a, 64, MSG_PEEK);
        p.st_send("send-empty", c, b"", 0);
        p.st_ready("after-send-empty", a);
        p.st_recv("recv-after-send-empty", a, 64, 0);
        p.close(c);
        p.close(a);

        let (c, a) = p.pair(l, path);
        p.st_send("send-hello", c, b"hello world", 0);
        p.st_ready("data", a);
        p.st_recv("recv-zero-len-data", a, 0, 0);
        p.st_recv("recv-peek", a, 5, MSG_PEEK);
        p.st_recv("recv-waitall-part", a, 6, MSG_WAITALL);
        p.st_recv("recv-rest", a, 64, 0);
        p.st_send("send-two-a", c, b"ab", 0);
        p.st_send("send-two-b", c, b"cd", 0);
        p.st_recv("recv-two", a, 64, 0);
        p.close(c);
        p.close(a);

        // A non-blocking sender fills the connection.
        let (c, a) = p.pair(l, path);
        p.nonblocking(c, true);
        let mut total = 0;
        let last = loop {
            let r = p.ret("send", &[c, BIG, 0x1_0000, 0]);
            if r.0 == -1 {
                break r;
            }
            total += r.0;
        };
        p.check(format!("st send-fill total={total} last={} err={}", last.0, last.1));
        let r = p.ret("send", &[c, BIG, 1, 0]);
        p.say("st send-fill-one", r);
        p.st_ready("full-sender", c);
        p.st_ready("full-receiver", a);
        let r = p.ws2("recv", &[a, BIG, 1000, 0]) as i32;
        p.check(format!("st recv-from-full ret={r}"));
        p.st_ready("full-sender-after-1000", c);
        p.nonblocking(a, true);
        let mut got = 0;
        let last = loop {
            let r = p.ret("recv", &[a, BIG, 0x1_0000, 0]);
            if r.0 <= 0 {
                break r;
            }
            got += r.0;
        };
        p.check(format!("st recv-drain got={got} last={} err={}", last.0, last.1));
        p.st_ready("drained-sender", c);
        p.close(c);
        p.close(a);

        // SO_SNDBUF and SO_RCVBUF of 4096.
        let (c, a) = p.pair(l, path);
        p.set(c, SO_SNDBUF, 4096);
        p.set(a, SO_RCVBUF, 4096);
        p.nonblocking(c, true);
        let mut total = 0;
        let err = loop {
            let r = p.ret("send", &[c, BIG, 1000, 0]);
            if r.0 == -1 {
                break r.1;
            }
            total += r.0;
        };
        p.check(format!("st send-fill-small total={total} err={err}"));
        p.close(c);
        p.close(a);

        // The client shuts its sending side.
        let (c, a) = p.pair(l, path);
        p.st_send("send-before-shut", c, b"tail", 0);
        let r = p.ret("shutdown", &[c, 1]);
        p.say("st shutdown-send", r);
        p.st_ready("peer-shut-unread", a);
        p.st_recv("recv-peer-shut-data", a, 64, 0);
        p.st_ready("peer-shut-read", a);
        p.st_recv("recv-peer-shut", a, 64, 0);
        p.st_recv("recv-peer-shut-2", a, 64, 0);
        p.st_send("send-after-shut", c, b"late", 0);
        p.st_ready("shut-self", c);
        p.st_send("send-to-shut", a, b"back", 0);
        p.st_recv("recv-shut-self", c, 64, 0);
        let r = p.ret("shutdown", &[c, 1]);
        p.say("st shutdown-send-again", r);
        let r = p.ret("shutdown", &[a, 1]);
        p.say("st shutdown-send-both", r);
        p.st_ready("both-shut", c);
        p.st_recv("recv-both-shut", c, 64, 0);
        p.st_error("both-shut", c);
        p.close(c);
        p.close(a);

        // SD_BOTH.
        let (c, a) = p.pair(l, path);
        let r = p.ret("shutdown", &[c, 2]);
        p.say("st shutdown-both", r);
        p.st_ready("shut-both-self", c);
        p.st_recv("recv-shut-both-self", c, 64, 0);
        p.st_send("send-shut-both-self", c, b"x", 0);
        p.st_ready("shut-both-peer", a);
        p.st_recv("recv-shut-both-peer", a, 64, 0);
        p.st_send("send-to-shut-both", a, b"y", 0);
        p.st_send("send-to-shut-both-2", a, b"y", 0);
        p.close(c);
        p.close(a);

        // SD_RECEIVE.
        let (c, a) = p.pair(l, path);
        let r = p.ret("shutdown", &[a, 0]);
        p.say("st shutdown-receive", r);
        p.st_ready("receive-shut", a);
        p.st_recv("recv-receive-shut-empty", a, 64, 0);
        p.st_send("send-from-receive-shut", a, b"out", 0);
        p.st_recv("recv-from-receive-shut", c, 64, 0);
        p.close(c);
        p.close(a);

        // The client closes with data its peer has not read.
        let (c, a) = p.pair(l, path);
        p.st_send("send-then-close", c, b"bye", 0);
        p.close(c);
        p.st_ready("peer-closed-unread", a);
        p.st_recv("recv-peer-closed-data", a, 64, 0);
        p.st_ready("peer-closed-read", a);
        p.st_recv("recv-peer-closed", a, 64, 0);
        p.st_send("send-to-closed", a, b"x", 0);
        p.st_ready("after-send-to-closed", a);
        p.st_send("send-to-closed-2", a, b"x", 0);
        p.st_recv("recv-after-send-to-closed", a, 64, 0);
        p.st_error("closed", a);
        p.close(a);

        // Closed with data unread: the peer is reset.
        let (c, a) = p.pair(l, path);
        p.st_send("send-unread", c, b"unread", 0);
        p.close(a);
        p.st_ready("reset", c);
        p.st_error("reset", c);
        p.st_recv("recv-reset", c, 64, 0);
        p.st_recv("recv-reset-2", c, 64, 0);
        p.st_send("send-reset", c, b"x", 0);
        p.st_ready("reset-after", c);
        p.close(c);

        // SO_LINGER {1, 0}.
        let (c, a) = p.pair(l, path);
        p.set(a, SO_LINGER, 1);
        p.close(a);
        p.st_ready("linger0", c);
        p.st_recv("recv-linger0", c, 64, 0);
        p.close(c);

        // MSG_OOB aborts the connection.
        let (c, a) = p.pair(l, path);
        p.st_send("send-oob", c, b"x", MSG_OOB);
        p.st_ready("oob-sender", c);
        p.st_ready("oob-receiver", a);
        p.st_error("oob-sender", c);
        p.st_recv("recv-after-oob", a, 64, 0);
        p.st_send("send-after-oob", c, b"y", 0);
        p.close(c);
        p.close(a);
        let (c, a) = p.pair(l, path);
        p.st_send("send-dontroute", c, b"d", MSG_DONTROUTE);
        p.st_send("send-bad-flag", c, b"d", 0x400);
        p.st_recv("recv-after-flags", a, 64, 0);
        p.close(c);
        p.close(a);

        // A non-blocking listener, and calls of sockets not connected.
        p.nonblocking(l, true);
        let x = p.ws2("accept", &[l, 0, 0]);
        let line = format!("st accept-nonblocking-none ok={} err={}", u32::from(x != u32::MAX), p.error());
        p.check(line);
        p.st_ready("listener", l);
        p.st_recv("recv-listener", l, 64, 0);
        p.st_send("send-listener", l, b"x", 0);
        let u = p.socket();
        p.st_recv("recv-unconnected", u, 64, 0);
        p.st_send("send-unconnected", u, b"x", 0);
        p.close(u);
        let c = p.socket();
        p.connect(c, path);
        let a = p.accept(l);
        p.st_recv("recv-accepted-of-nonblocking", a, 64, 0);
        p.close(c);
        p.close(a);
        p.close(l);
        assert_eq!(p.delete("srv-st"), 1);
    }
}

#[test]
fn event_selections_record_as_on_windows() {
    let _drive = TestDir::drive("afunix2175-events");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        // (An event for each, as the probe's.)
        let (el, ec, ea) = (p.ev, p.ws2("WSACreateEvent", &[]), p.ws2("WSACreateEvent", &[]));
        let l = p.socket();
        p.ready("ready-unbound", l);
        p.bind(l, b"srv-ev", 110);
        p.ready("ready-bound", l);
        p.ret("listen", &[l, 5]);
        let r = p.ret("WSAEventSelect", &[l, el, 0x08 | 0x20]);
        p.say("eventselect-listener", r);
        let c = p.socket();
        let r = p.ret("WSAEventSelect", &[c, ec, 0x10 | 0x01 | 0x02 | 0x20]);
        p.say("eventselect-client", r);
        let r = p.connect(c, b"srv-ev");
        p.say("connect-eventselect", r);
        p.net_events("events-listener-pending", l, el);
        p.net_events("events-client-connected", c, ec);
        let a = p.accept(l);
        p.net_events("events-listener-accepted", l, el);
        let r = p.ret("WSAEventSelect", &[a, ea, 0x01 | 0x02 | 0x20]);
        p.say("eventselect-accepted", r);
        p.net_events("events-accepted-new", a, ea);
        p.send(c, b"abc", 0);
        p.net_events("events-accepted-data", a, ea);
        p.net_events("events-accepted-data-again", a, ea);
        p.recv(a, 1, 0);
        p.net_events("events-accepted-after-part", a, ea);
        p.recv(a, 64, 0);
        p.send(a, b"xyz", 0);
        p.net_events("events-client-data", c, ec);
        p.recv(c, 64, 0);
        p.ret("shutdown", &[c, 1]);
        p.net_events("events-accepted-peer-shut", a, ea);
        p.close(c);
        p.net_events("events-accepted-peer-closed", a, ea);
        p.close(a);
        let c = p.socket();
        p.ret("WSAEventSelect", &[c, ec, 0x10 | 0x20]);
        let r = p.connect(c, b"missing");
        p.say("connect-eventselect-missing", r);
        p.net_events("events-client-missing", c, ec);
        p.close(c);
        let c = p.socket();
        p.connect(c, b"srv-ev");
        let a = p.accept(l);
        p.ret("WSAEventSelect", &[c, ec, 0x01 | 0x20]);
        p.send(a, b"unread", 0);
        p.net_events("events-client-unread", c, ec);
        p.close(a);
        p.net_events("events-client-peer-gone-unread", c, ec);
        p.close(c);
        p.close(l);
        assert_eq!(p.delete("srv-ev"), 1);
    }
}

#[test]
fn two_processes_talk_through_the_socket_file() {
    let _drive = TestDir::drive("afunix2175-two");
    for x64 in [false, true] {
        let mut parent = P::new(x64);
        let mut child = P::new(x64);
        let l = parent.listener(b"srv-2p");
        // The child connects; the parent accepts.
        let c = child.socket();
        let r = child.connect(c, b"srv-2p");
        child.say("child-connect", r);
        child.names("child", c);
        parent.m.write_bytes(ADDR, &[0xCC; 110]).unwrap();
        parent.m.write_u32(LEN, 110).unwrap();
        let a = parent.ws2("accept", &[l, ADDR, LEN]);
        let len = parent.m.read_u32(LEN).unwrap();
        let accept_addr = "two-accept-addr".to_string() + &parent.address_text(len);
        parent.check(format!("two-accept ok={}", u32::from(a != u32::MAX)));
        // Each one's peer is the other's process.
        child.m.write_u32(OUT, 0).unwrap();
        let (r, _) = child.ret("WSAIoctl", &[c, 0x5800_0100, 0, 0, OUT, 4, OUT_LEN, 0, 0]);
        let line = format!("child-peerpid ret={r} parent={}", u32::from(child.m.read_u32(OUT).unwrap() == parent.pid()));
        child.check(line);
        parent.m.write_u32(OUT, 0).unwrap();
        let (r, _) = parent.ret("WSAIoctl", &[a, 0x5800_0100, 0, 0, OUT, 4, OUT_LEN, 0, 0]);
        let line = format!("two-peerpid ret={r} child={}", u32::from(parent.m.read_u32(OUT).unwrap() == child.pid()));
        parent.check(line);
        // The child sends; the parent reads and answers.
        let r = child.send(c, b"from child", 0);
        child.say("child-send", r);
        let (r, _, data) = parent.recv(a, 64, 0);
        parent.check(format!("two-recv ret={r} data={data}"));
        let (r, _) = parent.send(a, b"from parent", 0);
        parent.check(format!("two-send ret={r}"));
        let (r, e, data) = child.recv(c, 64, 0);
        child.check(format!("child-recv ret={r} err={e} data={data}"));
        let r = child.ret("closesocket", &[c]);
        child.say("child-close", r);
        let (r, e, _) = parent.recv(a, 64, 0);
        parent.check(format!("two-recv-end ret={r} err={e}"));
        parent.check(accept_addr);
        parent.names("two-accepted", a);
        parent.close(a);
        parent.close(l);
        assert!(parent.host("srv-2p").exists(), "the file stays");
        assert_eq!(parent.delete("srv-2p"), 1);
    }
}

#[test]
fn a_process_that_ends_ends_its_connections() {
    let _drive = TestDir::drive("afunix2175-end");
    let mut parent = P::new(false);
    let mut child = P::new(false);
    let l = parent.listener(b"srv-end");
    let c = child.socket();
    assert_eq!(child.connect(c, b"srv-end"), (0, 0));
    let a = parent.accept(l);
    // The child's process ends without a closesocket: its peer reads 0.
    crate::win32::dlls::registry::reset_for_process(&mut child.ctx.shared.borrow_mut());
    assert_eq!(parent.recv(a, 64, 0), (0, 0, String::new()));
    // And a listener's process that ends stops it: nobody connects.
    crate::win32::dlls::registry::reset_for_process(&mut parent.ctx.shared.borrow_mut());
    let mut other = P::new(false);
    let s = other.socket();
    assert_eq!(other.connect(s, b"srv-end"), (-1, 10061));
    assert_eq!(other.delete("srv-end"), 1);
}
