//! `getsockopt` and `setsockopt` (#2610) replayed against what
//! `scripts/windows-oracle/sockopt2610.c` printed on Windows Server 2025
//! and 2022 (`testdata/sockopt2610-windows.txt`), in both 32-bit and
//! 64-bit processes, and with 64-bit buffers above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::SocketAddrV4;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{kobj, ApiContext, GuestMemory, GuestMemoryAt, ImportName};

use super::tests::outbound_sockets_permitted;
use super::{WinSockState, INVALID_SOCKET, SOCKET_ERROR};

const WINDOWS: &str = include_str!("testdata/sockopt2610-windows.txt");

const SOL_SOCKET: u32 = 0xFFFF;
const IPPROTO_IP: u32 = 0;
const IPPROTO_TCP: u32 = 6;
const IPPROTO_UDP: u32 = 17;
const IPPROTO_IPV6: u32 = 41;

const SO_ACCEPTCONN: u32 = 0x0002;
const SO_KEEPALIVE: u32 = 0x0008;
const SO_DONTROUTE: u32 = 0x0010;
const SO_BROADCAST: u32 = 0x0020;
const SO_LINGER: u32 = 0x0080;
const SO_OOBINLINE: u32 = 0x0100;
const SO_DONTLINGER: u32 = !0x0080;
const SO_SNDBUF: u32 = 0x1001;
const SO_RCVBUF: u32 = 0x1002;
const SO_SNDTIMEO: u32 = 0x1005;
const SO_RCVTIMEO: u32 = 0x1006;
const SO_ERROR: u32 = 0x1007;
const SO_TYPE: u32 = 0x1008;
const SO_BSP_STATE: u32 = 0x1009;
const SO_MAX_MSG_SIZE: u32 = 0x2003;
const SO_PROTOCOL_INFOA: u32 = 0x2004;
const SO_PROTOCOL_INFOW: u32 = 0x2005;
const SO_CONDITIONAL_ACCEPT: u32 = 0x3002;
const SO_CONNECT_TIME: u32 = 0x700C;

const BUF: u32 = 0x6000;
const LEN: u32 = 0x6100;
const ADDR: u32 = 0x6200;
const INFO: u32 = 0x7000;

fn windows(label: &str) -> &'static str {
    let prefix = format!("{label} ");
    WINDOWS.lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("missing oracle line: {label}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct P {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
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
        let mut p = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x5000]), 0);
        p
    }

    fn ws2(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = if self.x64 {
            crate::win32::x64::call(&self.ctx, &mut self.m, "ws2_32.dll", &import, &Args::new(args.to_vec(), true), 0)
        } else {
            SystemCalls::call(&self.ctx, &mut self.m, "ws2_32.dll", &import, &Args::from_wide(args, false), 0)
        }
        .unwrap_or_else(|| panic!("{name}"));
        if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().ext.get::<WinSockState>().last_error
    }

    fn call_status(&mut self, name: &str, args: &[u64]) -> (i32, u32) {
        self.ws2("WSASetLastError", &[0]);
        let r = self.ws2(name, args) as u32 as i32;
        let wsa = if r == 0 { 0 } else { self.error() };
        self.ws2("WSASetLastError", &[0]);
        (r, wsa)
    }

    fn tcp4(&mut self) -> u32 {
        let s = self.ws2("WSASocketW", &[2, 1, 6, 0, 0, 1]) as u32;
        assert_ne!(s, INVALID_SOCKET);
        s
    }

    fn udp4(&mut self) -> u32 {
        let s = self.ws2("WSASocketW", &[2, 2, 17, 0, 0, 1]) as u32;
        assert_ne!(s, INVALID_SOCKET);
        s
    }

    fn unix(&mut self) -> u32 {
        let s = self.ws2("WSASocketW", &[1, 1, 0, 0, 0, 1]) as u32;
        assert_ne!(s, INVALID_SOCKET);
        s
    }

    fn close(&mut self, s: u32) {
        assert_eq!(self.ws2("closesocket", &[u64::from(s)]) as u32, 0);
    }

    fn probe_get_raw(&mut self, tag: &str, s: u64, level: u32, opt: u32, use_buf: bool, use_len: bool, init_len: i32) {
        self.m.write_bytes(BUF, &[0xCC; 8]).unwrap();
        self.m.write_u32(LEN, init_len as u32).unwrap();
        let buf_arg = if use_buf { u64::from(BUF) } else { 0 };
        let len_arg = if use_len { u64::from(LEN) } else { 0 };
        let (ret, wsa) = self.call_status("getsockopt", &[s, u64::from(level), u64::from(opt), buf_arg, len_arg]);
        let out_len = if use_len { self.m.read_u32(LEN).unwrap() as i32 } else { init_len };
        let raw = self.m.read_bytes(BUF, 8).unwrap();
        let line = format!("{tag} ret={ret} wsa={wsa} seh=0x0 len={out_len} raw={}", hex(&raw));
        assert_eq!(line, windows(tag), "x64={}", self.x64);
    }

    /// Compare `ret`, `wsa`, `len`, and the `len` returned bytes of `optval`
    /// (on failure without `WSAEFAULT`, all 8 bytes stay untouched `0xCC`).
    fn probe_get_value(&mut self, tag: &str, s: u32, level: u32, opt: u32, init_len: i32) {
        self.m.write_bytes(BUF, &[0xCC; 8]).unwrap();
        self.m.write_u32(LEN, init_len as u32).unwrap();
        let (ret, wsa) = self.call_status("getsockopt", &[u64::from(s), u64::from(level), u64::from(opt), u64::from(BUF), u64::from(LEN)]);
        let out_len = self.m.read_u32(LEN).unwrap() as i32;
        let raw = self.m.read_bytes(BUF, 8).unwrap();
        let want = windows(tag);
        let (want_head, want_raw) = want.split_once(" raw=").unwrap_or_else(|| panic!("{want}"));
        let head = format!("{tag} ret={ret} wsa={wsa} seh=0x0 len={out_len}");
        assert_eq!(head, want_head, "x64={}", self.x64);
        if ret == 0 {
            let n = (out_len.max(0) as usize).min(8);
            assert_eq!(&hex(&raw)[..2 * n], &want_raw[..2 * n], "{tag} x64={}", self.x64);
        } else if wsa != 10014 {
            assert_eq!(hex(&raw), want_raw, "{tag} x64={}", self.x64);
        }
    }

    fn probe_set_raw(&mut self, tag: &str, s: u64, level: u32, opt: u32, bytes: Option<&[u8]>, optlen: i32) {
        let buf_arg = match bytes {
            Some(data) => {
                self.m.write_bytes(BUF, data).unwrap();
                u64::from(BUF)
            }
            None => 0,
        };
        let (ret, wsa) = self.call_status("setsockopt", &[s, u64::from(level), u64::from(opt), buf_arg, u64::from(optlen as u32)]);
        let line = format!("{tag} ret={ret} wsa={wsa} seh=0x0");
        assert_eq!(line, windows(tag), "x64={}", self.x64);
    }

    fn read_u32_opt(&mut self, tag: &str, s: u32, level: u32, opt: u32) {
        self.m.write_u32(BUF, 0xCCCC_CCCC).unwrap();
        self.m.write_u32(LEN, 4).unwrap();
        let (ret, wsa) = self.call_status("getsockopt", &[u64::from(s), u64::from(level), u64::from(opt), u64::from(BUF), u64::from(LEN)]);
        let len = self.m.read_u32(LEN).unwrap() as i32;
        let val = self.m.read_u32(BUF).unwrap();
        let line = format!("{tag} ret={ret} wsa={wsa} len={len} val=0x{val:x}({val})");
        assert_eq!(line, windows(tag), "x64={}", self.x64);
    }
}

#[test]
fn bad_handles_fail_with_wsaenotsock_before_checking_buffers_or_options() {
    for x64 in [false, true] {
        let mut p = P::new(x64);
        let inv = if x64 { u64::MAX } else { u64::from(INVALID_SOCKET) };
        p.probe_get_raw("bad-inv-known", inv, SOL_SOCKET, SO_TYPE, true, true, 4);
        p.probe_get_raw("bad-inv-unk-opt", inv, SOL_SOCKET, 0x7FFF, true, true, 4);
        p.probe_get_raw("bad-inv-unk-lvl", inv, 0x7FFF, 0x7FFF, true, true, 4);
        p.probe_get_raw("bad-inv-nulls", inv, 0x7FFF, 0x7FFF, false, false, 0);
        p.probe_get_raw("bad-dead-known", 0xDEAD, SOL_SOCKET, SO_TYPE, true, true, 4);
        p.probe_get_raw("bad-dead-nulls", 0xDEAD, 0x7FFF, 0x7FFF, false, false, 0);
        p.probe_set_raw("bad-set-inv-null", inv, 0x7FFF, 0x7FFF, None, 0);
        p.probe_set_raw("bad-set-dead-null", 0xDEAD, 0x7FFF, 0x7FFF, None, 0);
    }
}

fn check_timeouts_on(p: &mut P, kind: &str, s: u32) {
    let vals: [u32; 5] = [0, 1, 250, 5000, u32::MAX];
    let set_lens: [i32; 6] = [-1, 0, 1, 3, 4, 8];
    let get_lens: [i32; 6] = [-1, 0, 1, 3, 4, 8];
    let setbuf: [u8; 8] = [0xFA, 0x00, 0x00, 0x00, 0xEF, 0xBE, 0xAD, 0xDE];

    for (oname, opt, pattern) in [("sndtimeo", SO_SNDTIMEO, 0x0102_0304u32), ("rcvtimeo", SO_RCVTIMEO, 0x0506_0708u32)] {
        p.read_u32_opt(&format!("timeo-{kind}-{oname}-init"), s, SOL_SOCKET, opt);

        for (i, &v) in vals.iter().enumerate() {
            p.probe_set_raw(&format!("timeo-{kind}-{oname}-set-{i}"), u64::from(s), SOL_SOCKET, opt, Some(&v.to_le_bytes()), 4);
            p.read_u32_opt(&format!("timeo-{kind}-{oname}-get-{i}"), s, SOL_SOCKET, opt);
        }

        let set_777 = |p: &mut P| {
            p.m.write_u32(BUF, 777).unwrap();
            assert_eq!(p.ws2("setsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(opt), u64::from(BUF), 4]) as u32, 0);
        };

        set_777(p);
        p.probe_set_raw(&format!("timeo-{kind}-{oname}-set-null4"), u64::from(s), SOL_SOCKET, opt, None, 4);
        p.read_u32_opt(&format!("timeo-{kind}-{oname}-after-null4"), s, SOL_SOCKET, opt);

        p.probe_set_raw(&format!("timeo-{kind}-{oname}-set-null0"), u64::from(s), SOL_SOCKET, opt, None, 0);
        p.read_u32_opt(&format!("timeo-{kind}-{oname}-after-null0"), s, SOL_SOCKET, opt);

        for &sl in &set_lens {
            set_777(p);
            p.probe_set_raw(&format!("timeo-{kind}-{oname}-set-len{sl}"), u64::from(s), SOL_SOCKET, opt, Some(&setbuf), sl);
            p.read_u32_opt(&format!("timeo-{kind}-{oname}-after-len{sl}"), s, SOL_SOCKET, opt);
        }

        p.m.write_u32(BUF, pattern).unwrap();
        assert_eq!(p.ws2("setsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(opt), u64::from(BUF), 4]) as u32, 0);

        p.probe_get_raw(&format!("timeo-{kind}-{oname}-get-null-null"), u64::from(s), SOL_SOCKET, opt, false, false, 0);
        p.probe_get_raw(&format!("timeo-{kind}-{oname}-get-buf-null"), u64::from(s), SOL_SOCKET, opt, true, false, 0);
        p.probe_get_raw(&format!("timeo-{kind}-{oname}-get-null-len4"), u64::from(s), SOL_SOCKET, opt, false, true, 4);
        p.probe_get_raw(&format!("timeo-{kind}-{oname}-get-null-len0"), u64::from(s), SOL_SOCKET, opt, false, true, 0);

        for &gl in &get_lens {
            p.probe_get_raw(&format!("timeo-{kind}-{oname}-get-len{gl}"), u64::from(s), SOL_SOCKET, opt, true, true, gl);
        }

        p.m.write_u32(BUF, 0).unwrap();
        assert_eq!(p.ws2("setsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(opt), u64::from(BUF), 4]) as u32, 0);
    }
}

#[test]
fn so_sndtimeo_and_so_rcvtimeo_read_back_what_was_set_and_check_lengths() {
    let _drive = TestDir::drive("sockopt2610-timeo");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        let t4 = p.tcp4();
        let u4 = p.udp4();
        let ux = p.unix();
        check_timeouts_on(&mut p, "tcp4", t4);
        check_timeouts_on(&mut p, "udp4", u4);
        check_timeouts_on(&mut p, "unix", ux);
        p.close(t4);
        p.close(u4);
        p.close(ux);

        // WSADuplicateSocketW copies both timeouts at hand-over.
        let s = p.tcp4();
        p.m.write_u32(BUF, 444).unwrap();
        assert_eq!(p.ws2("setsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(SO_SNDTIMEO), u64::from(BUF), 4]) as u32, 0);
        p.m.write_u32(BUF, 555).unwrap();
        assert_eq!(p.ws2("setsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(SO_RCVTIMEO), u64::from(BUF), 4]) as u32, 0);
        let pid = p.ctx.shared.borrow().pid;
        assert_eq!(p.ws2("WSADuplicateSocketW", &[u64::from(s), u64::from(pid), u64::from(INFO)]) as u32, 0);
        let from_info = u64::from(u32::MAX);
        let dup = p.ws2("WSASocketW", &[from_info, from_info, from_info, u64::from(INFO), 0, 1]) as u32;
        assert_ne!(dup, INVALID_SOCKET);
        p.read_u32_opt("timeo-dup-snd-init", dup, SOL_SOCKET, SO_SNDTIMEO);
        p.read_u32_opt("timeo-dup-rcv-init", dup, SOL_SOCKET, SO_RCVTIMEO);
        p.m.write_u32(BUF, 222).unwrap();
        assert_eq!(p.ws2("setsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(SO_SNDTIMEO), u64::from(BUF), 4]) as u32, 0);
        p.m.write_u32(BUF, 333).unwrap();
        assert_eq!(p.ws2("setsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(SO_RCVTIMEO), u64::from(BUF), 4]) as u32, 0);
        p.read_u32_opt("timeo-dup-orig-snd-after", s, SOL_SOCKET, SO_SNDTIMEO);
        p.read_u32_opt("timeo-dup-copy-snd-after", dup, SOL_SOCKET, SO_SNDTIMEO);
        p.read_u32_opt("timeo-dup-copy-rcv-after", dup, SOL_SOCKET, SO_RCVTIMEO);
        p.close(dup);
        p.close(s);
    }
}

fn check_unknowns_on(p: &mut P, kind: &str, s: u32) {
    let levels: [(&str, u32); 9] = [
        ("sol", SOL_SOCKET),
        ("ip", IPPROTO_IP),
        ("icmp", 1),
        ("tcp", IPPROTO_TCP),
        ("udp", IPPROTO_UDP),
        ("ipv6", IPPROTO_IPV6),
        ("lvl999", 999),
        ("lvl7fff", 0x7FFF),
        ("lvlm1", u32::MAX),
    ];
    let opts: [(&str, u32); 7] = [
        ("0", 0),
        ("7fff", 0x7FFF),
        ("1999", 0x1999),
        ("2999", 0x2999),
        ("3999", 0x3999),
        ("dead", 0xDEAD),
        ("m1", u32::MAX),
    ];
    let one = 1u32.to_le_bytes();
    for &(lname, lval) in &levels {
        for &(oname, oval) in &opts {
            p.probe_get_raw(&format!("unk-get-{kind}-{lname}-{oname}"), u64::from(s), lval, oval, true, true, 4);
            p.probe_set_raw(&format!("unk-set-{kind}-{lname}-{oname}"), u64::from(s), lval, oval, Some(&one), 4);
        }
    }
    let s64 = u64::from(s);
    p.probe_get_raw(&format!("unk-edge-{kind}-sol-null-null"), s64, SOL_SOCKET, 0x7FFF, false, false, 0);
    p.probe_get_raw(&format!("unk-edge-{kind}-sol-null-len4"), s64, SOL_SOCKET, 0x7FFF, false, true, 4);
    p.probe_get_raw(&format!("unk-edge-{kind}-sol-buf-len0"), s64, SOL_SOCKET, 0x7FFF, true, true, 0);
    p.probe_get_raw(&format!("unk-edge-{kind}-sol-buf-len1"), s64, SOL_SOCKET, 0x7FFF, true, true, 1);
    p.probe_get_raw(&format!("unk-edge-{kind}-lvl7fff-null-len4"), s64, 0x7FFF, 0x7FFF, false, true, 4);
    p.probe_get_raw(&format!("unk-edge-{kind}-lvl7fff-buf-len0"), s64, 0x7FFF, 0x7FFF, true, true, 0);
    p.probe_set_raw(&format!("unk-edge-{kind}-set-sol-null4"), s64, SOL_SOCKET, 0x7FFF, None, 4);
    p.probe_set_raw(&format!("unk-edge-{kind}-set-sol-len0"), s64, SOL_SOCKET, 0x7FFF, Some(&one), 0);
    p.probe_set_raw(&format!("unk-edge-{kind}-set-lvl7fff-null4"), s64, 0x7FFF, 0x7FFF, None, 4);
}

#[test]
fn unknown_options_and_levels_fail_as_measured_on_windows() {
    let _drive = TestDir::drive("sockopt2610-unk");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        let t4 = p.tcp4();
        let u4 = p.udp4();
        let ux = p.unix();
        check_unknowns_on(&mut p, "tcp4", t4);
        check_unknowns_on(&mut p, "udp4", u4);
        check_unknowns_on(&mut p, "unix", ux);
        p.close(t4);
        p.close(u4);
        p.close(ux);
    }
}

const SWEEP: &[(&str, u32, &str, u32)] = &[
    ("sol", SOL_SOCKET, "SO_DEBUG", 0x0001),
    ("sol", SOL_SOCKET, "SO_ACCEPTCONN", 0x0002),
    ("sol", SOL_SOCKET, "SO_REUSEADDR", 0x0004),
    ("sol", SOL_SOCKET, "SO_KEEPALIVE", 0x0008),
    ("sol", SOL_SOCKET, "SO_DONTROUTE", 0x0010),
    ("sol", SOL_SOCKET, "SO_BROADCAST", 0x0020),
    ("sol", SOL_SOCKET, "SO_USELOOPBACK", 0x0040),
    ("sol", SOL_SOCKET, "SO_LINGER", 0x0080),
    ("sol", SOL_SOCKET, "SO_OOBINLINE", 0x0100),
    ("sol", SOL_SOCKET, "SO_DONTLINGER", !0x0080),
    ("sol", SOL_SOCKET, "SO_EXCLUSIVEADDRUSE", !0x0004),
    ("sol", SOL_SOCKET, "SO_SNDBUF", 0x1001),
    ("sol", SOL_SOCKET, "SO_RCVBUF", 0x1002),
    ("sol", SOL_SOCKET, "SO_SNDLOWAT", 0x1003),
    ("sol", SOL_SOCKET, "SO_RCVLOWAT", 0x1004),
    ("sol", SOL_SOCKET, "SO_SNDTIMEO", 0x1005),
    ("sol", SOL_SOCKET, "SO_RCVTIMEO", 0x1006),
    ("sol", SOL_SOCKET, "SO_ERROR", 0x1007),
    ("sol", SOL_SOCKET, "SO_TYPE", 0x1008),
    ("sol", SOL_SOCKET, "SO_GROUP_ID", 0x2001),
    ("sol", SOL_SOCKET, "SO_GROUP_PRIORITY", 0x2002),
    ("sol", SOL_SOCKET, "SO_MAX_MSG_SIZE", 0x2003),
    ("sol", SOL_SOCKET, "PVD_CONFIG", 0x3001),
    ("sol", SOL_SOCKET, "SO_CONDITIONAL_ACCEPT", 0x3002),
    ("sol", SOL_SOCKET, "SO_PAUSE_ACCEPT", 0x3003),
    ("sol", SOL_SOCKET, "SO_RANDOMIZE_PORT", 0x3005),
    ("sol", SOL_SOCKET, "SO_PORT_SCALABILITY", 0x3006),
    ("sol", SOL_SOCKET, "SO_REUSE_UNICASTPORT", 0x3007),
    ("sol", SOL_SOCKET, "SO_REUSE_MULTICASTPORT", 0x3008),
    ("sol", SOL_SOCKET, "SO_ORIGINAL_DST", 0x300F),
    ("sol", SOL_SOCKET, "SO_UPDATE_ACCEPT_CONTEXT", 0x700B),
    ("sol", SOL_SOCKET, "SO_CONNECT_TIME", 0x700C),
    ("sol", SOL_SOCKET, "SO_UPDATE_CONNECT_CONTEXT", 0x7010),
    ("tcp", IPPROTO_TCP, "TCP_NODELAY", 1),
    ("tcp", IPPROTO_TCP, "TCP_EXPEDITED_1122", 2),
    ("tcp", IPPROTO_TCP, "TCP_KEEPIDLE", 3),
    ("tcp", IPPROTO_TCP, "TCP_MAXSEG", 4),
    ("tcp", IPPROTO_TCP, "TCP_MAXRT", 5),
    ("tcp", IPPROTO_TCP, "TCP_STDURG", 6),
    ("tcp", IPPROTO_TCP, "TCP_NOURG", 7),
    ("tcp", IPPROTO_TCP, "TCP_ATMARK", 8),
    ("tcp", IPPROTO_TCP, "TCP_NOSYNRETRIES", 9),
    ("tcp", IPPROTO_TCP, "TCP_TIMESTAMPS", 10),
    ("tcp", IPPROTO_TCP, "TCP_OFFLOAD_PREFERENCE", 11),
    ("tcp", IPPROTO_TCP, "TCP_CONGESTION_ALGORITHM", 12),
    ("tcp", IPPROTO_TCP, "TCP_DELAY_FIN_ACK", 13),
    ("tcp", IPPROTO_TCP, "TCP_MAXRTMS", 14),
    ("tcp", IPPROTO_TCP, "TCP_FASTOPEN", 15),
    ("tcp", IPPROTO_TCP, "TCP_KEEPCNT", 16),
    ("tcp", IPPROTO_TCP, "TCP_KEEPINTVL", 17),
    ("tcp", IPPROTO_TCP, "TCP_FAIL_CONNECT_ON_ICMP_ERROR", 18),
    ("tcp", IPPROTO_TCP, "TCP_ICMP_ERROR_INFO", 19),
    ("tcp", IPPROTO_TCP, "TCP_BSDURGENT", 0x7000),
    ("ip", IPPROTO_IP, "IP_OPTIONS", 1),
    ("ip", IPPROTO_IP, "IP_HDRINCL", 2),
    ("ip", IPPROTO_IP, "IP_TOS", 3),
    ("ip", IPPROTO_IP, "IP_TTL", 4),
    ("ip", IPPROTO_IP, "IP_MULTICAST_IF", 9),
    ("ip", IPPROTO_IP, "IP_MULTICAST_TTL", 10),
    ("ip", IPPROTO_IP, "IP_MULTICAST_LOOP", 11),
    ("ip", IPPROTO_IP, "IP_ADD_MEMBERSHIP", 12),
    ("ip", IPPROTO_IP, "IP_DROP_MEMBERSHIP", 13),
    ("ip", IPPROTO_IP, "IP_DONTFRAGMENT", 14),
    ("ip", IPPROTO_IP, "IP_PKTINFO", 19),
    ("ip", IPPROTO_IP, "IP_HOPLIMIT", 21),
    ("ip", IPPROTO_IP, "IP_PROTECTION_LEVEL", 23),
    ("ip", IPPROTO_IP, "IP_UNICAST_IF", 31),
    ("ip", IPPROTO_IP, "IP_RECVTOS", 40),
    ("ip", IPPROTO_IP, "IP_ORIGINAL_ARRIVAL_IF", 47),
    ("ip", IPPROTO_IP, "IP_ECN", 50),
    ("ip", IPPROTO_IP, "IP_PKTINFO_EX", 51),
    ("ip", IPPROTO_IP, "IP_MTU_DISCOVER", 71),
    ("ip", IPPROTO_IP, "IP_MTU", 73),
    ("ip", IPPROTO_IP, "IP_NRT_INTERFACE", 74),
    ("ip", IPPROTO_IP, "IP_RECVERR", 75),
    ("ip", IPPROTO_IP, "IP_USER_MTU", 76),
    ("ipv6", IPPROTO_IPV6, "IPV6_HOPOPTS", 1),
    ("ipv6", IPPROTO_IPV6, "IPV6_HDRINCL", 2),
    ("ipv6", IPPROTO_IPV6, "IPV6_UNICAST_HOPS", 4),
    ("ipv6", IPPROTO_IPV6, "IPV6_MULTICAST_IF", 9),
    ("ipv6", IPPROTO_IPV6, "IPV6_MULTICAST_HOPS", 10),
    ("ipv6", IPPROTO_IPV6, "IPV6_MULTICAST_LOOP", 11),
    ("ipv6", IPPROTO_IPV6, "IPV6_ADD_MEMBERSHIP", 12),
    ("ipv6", IPPROTO_IPV6, "IPV6_DROP_MEMBERSHIP", 13),
    ("ipv6", IPPROTO_IPV6, "IPV6_DONTFRAG", 14),
    ("ipv6", IPPROTO_IPV6, "IPV6_PKTINFO", 19),
    ("ipv6", IPPROTO_IPV6, "IPV6_HOPLIMIT", 21),
    ("ipv6", IPPROTO_IPV6, "IPV6_PROTECTION_LEVEL", 23),
    ("ipv6", IPPROTO_IPV6, "IPV6_V6ONLY", 27),
    ("ipv6", IPPROTO_IPV6, "IPV6_UNICAST_IF", 31),
    ("ipv6", IPPROTO_IPV6, "IPV6_TCLASS", 39),
    ("ipv6", IPPROTO_IPV6, "IPV6_RECVTCLASS", 40),
    ("ipv6", IPPROTO_IPV6, "IPV6_MTU_DISCOVER", 71),
    ("ipv6", IPPROTO_IPV6, "IPV6_MTU", 72),
    ("ipv6", IPPROTO_IPV6, "IPV6_NRT_INTERFACE", 74),
    ("ipv6", IPPROTO_IPV6, "IPV6_RECVERR", 75),
    ("ipv6", IPPROTO_IPV6, "IPV6_USER_MTU", 76),
    ("udp", IPPROTO_UDP, "UDP_NOCHECKSUM", 1),
    ("udp", IPPROTO_UDP, "UDP_SEND_MSG_SIZE", 2),
    ("udp", IPPROTO_UDP, "UDP_RECV_MAX_COALESCED_SIZE", 3),
    ("udp", IPPROTO_UDP, "UDP_CHECKSUM_COVERAGE", 20),
];

fn roundtrip(p: &mut P, tag: &str, s: u32, level: u32, opt: u32, val: u32) {
    p.probe_set_raw(&format!("rt-{tag}-set"), u64::from(s), level, opt, Some(&val.to_le_bytes()), 4);
    p.probe_get_value(&format!("rt-{tag}-get4"), s, level, opt, 4);
    p.probe_get_value(&format!("rt-{tag}-get1"), s, level, opt, 1);
    p.probe_get_value(&format!("rt-{tag}-get8"), s, level, opt, 8);
}

#[test]
fn standard_options_read_and_round_trip_as_on_windows() {
    let _drive = TestDir::drive("sockopt2610-std");
    for x64 in [false, true] {
        let mut p = P::new(x64);
        let t4 = p.tcp4();
        let u4 = p.udp4();
        let ux = p.unix();
        for &(lname, level, oname, opt) in SWEEP {
            for (kind, s) in [("tcp4", t4), ("udp4", u4), ("unix", ux)] {
                p.probe_get_value(&format!("get4-{kind}-{lname}-{oname}"), s, level, opt, 4);
                p.probe_get_value(&format!("get1-{kind}-{lname}-{oname}"), s, level, opt, 1);
            }
        }
        p.close(t4);
        p.close(u4);
        p.close(ux);

        let t4 = p.tcp4();
        let u4 = p.udp4();
        roundtrip(&mut p, "tcp4-keepalive-5", t4, SOL_SOCKET, SO_KEEPALIVE, 5);
        roundtrip(&mut p, "tcp4-keepalive-0", t4, SOL_SOCKET, SO_KEEPALIVE, 0);
        roundtrip(&mut p, "tcp4-dontroute-5", t4, SOL_SOCKET, SO_DONTROUTE, 5);
        roundtrip(&mut p, "tcp4-oobinline-5", t4, SOL_SOCKET, SO_OOBINLINE, 5);
        roundtrip(&mut p, "tcp4-broadcast-1", t4, SOL_SOCKET, SO_BROADCAST, 1);
        roundtrip(&mut p, "tcp4-sndbuf-32768", t4, SOL_SOCKET, SO_SNDBUF, 32768);
        roundtrip(&mut p, "tcp4-rcvbuf-32768", t4, SOL_SOCKET, SO_RCVBUF, 32768);
        roundtrip(&mut p, "tcp4-condaccept-5", t4, SOL_SOCKET, SO_CONDITIONAL_ACCEPT, 5);
        roundtrip(&mut p, "tcp4-nodelay-5", t4, IPPROTO_TCP, 1, 5);
        roundtrip(&mut p, "tcp4-nodelay-0", t4, IPPROTO_TCP, 1, 0);
        roundtrip(&mut p, "tcp4-keepidle-30", t4, IPPROTO_TCP, 3, 30);
        roundtrip(&mut p, "tcp4-keepcnt-5", t4, IPPROTO_TCP, 16, 5);
        roundtrip(&mut p, "tcp4-keepintvl-2", t4, IPPROTO_TCP, 17, 2);
        roundtrip(&mut p, "tcp4-ttl-64", t4, IPPROTO_IP, 4, 64);
        roundtrip(&mut p, "tcp4-ttl-300", t4, IPPROTO_IP, 4, 300);
        roundtrip(&mut p, "tcp4-tos-40", t4, IPPROTO_IP, 3, 0x28);
        roundtrip(&mut p, "tcp4-df-5", t4, IPPROTO_IP, 14, 5);
        roundtrip(&mut p, "tcp4-v6only-0", t4, IPPROTO_IPV6, 27, 0);

        p.probe_set_raw("rt-tcp4-nodelay-set1", u64::from(t4), IPPROTO_TCP, 1, Some(&[1]), 1);
        p.probe_get_raw("rt-tcp4-nodelay-after-set1", u64::from(t4), IPPROTO_TCP, 1, true, true, 4);
        p.probe_set_raw("rt-tcp4-keepalive-set1", u64::from(t4), SOL_SOCKET, SO_KEEPALIVE, Some(&[1]), 1);
        p.probe_get_raw("rt-tcp4-keepalive-after-set1", u64::from(t4), SOL_SOCKET, SO_KEEPALIVE, true, true, 4);

        roundtrip(&mut p, "udp4-broadcast-5", u4, SOL_SOCKET, SO_BROADCAST, 5);
        roundtrip(&mut p, "udp4-broadcast-0", u4, SOL_SOCKET, SO_BROADCAST, 0);
        roundtrip(&mut p, "udp4-dontroute-5", u4, SOL_SOCKET, SO_DONTROUTE, 5);
        roundtrip(&mut p, "udp4-keepalive-1", u4, SOL_SOCKET, SO_KEEPALIVE, 1);
        roundtrip(&mut p, "udp4-linger", u4, SOL_SOCKET, SO_LINGER, 0x0005_0001);
        roundtrip(&mut p, "udp4-dontlinger", u4, SOL_SOCKET, SO_DONTLINGER, 0);
        roundtrip(&mut p, "udp4-oobinline-1", u4, SOL_SOCKET, SO_OOBINLINE, 1);
        roundtrip(&mut p, "udp4-sndbuf-32768", u4, SOL_SOCKET, SO_SNDBUF, 32768);
        roundtrip(&mut p, "udp4-rcvbuf-32768", u4, SOL_SOCKET, SO_RCVBUF, 32768);
        roundtrip(&mut p, "udp4-nodelay-1", u4, IPPROTO_TCP, 1, 1);
        roundtrip(&mut p, "udp4-ttl-64", u4, IPPROTO_IP, 4, 64);
        roundtrip(&mut p, "udp4-mcast-ttl-4", u4, IPPROTO_IP, 10, 4);
        roundtrip(&mut p, "udp4-mcast-loop-0", u4, IPPROTO_IP, 11, 0);
        roundtrip(&mut p, "udp4-df-5", u4, IPPROTO_IP, 14, 5);
        roundtrip(&mut p, "udp4-nochecksum-5", u4, IPPROTO_UDP, 1, 5);

        p.close(t4);
        p.close(u4);

        // State-dependent options and SO_PROTOCOL_INFOA/W.
        let l = p.tcp4();
        let u = p.udp4();
        p.read_u32_opt("state-tcp-fresh-acceptconn", l, SOL_SOCKET, SO_ACCEPTCONN);
        p.read_u32_opt("state-tcp-fresh-maxmsg", l, SOL_SOCKET, SO_MAX_MSG_SIZE);
        p.read_u32_opt("state-udp-fresh-acceptconn", u, SOL_SOCKET, SO_ACCEPTCONN);
        p.read_u32_opt("state-udp-fresh-maxmsg", u, SOL_SOCKET, SO_MAX_MSG_SIZE);
        p.probe_get_raw("state-udp-connect-time", u64::from(u), SOL_SOCKET, SO_CONNECT_TIME, true, true, 4);

        p.probe_get_raw("protoinfo-tcp4-a-short", u64::from(l), SOL_SOCKET, SO_PROTOCOL_INFOA, true, true, 4);
        p.probe_get_raw("protoinfo-tcp4-w-short", u64::from(l), SOL_SOCKET, SO_PROTOCOL_INFOW, true, true, 4);
        for (tag, sock, opt, size) in [
            ("protoinfo-tcp4-a", l, SO_PROTOCOL_INFOA, 372u32),
            ("protoinfo-tcp4-w", l, SO_PROTOCOL_INFOW, 628u32),
            ("protoinfo-udp4-w", u, SO_PROTOCOL_INFOW, 628u32),
        ] {
            p.m.write_bytes(INFO, &[0; 640]).unwrap();
            p.m.write_u32(LEN, size).unwrap();
            let (ret, wsa) = p.call_status("getsockopt", &[u64::from(sock), u64::from(SOL_SOCKET), u64::from(opt), u64::from(INFO), u64::from(LEN)]);
            let got_len = p.m.read_u32(LEN).unwrap();
            let bytes = p.m.read_bytes(INFO, size as usize).unwrap();
            let int = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            let line = format!(
                "{tag} ret={ret} wsa={wsa} len={got_len} sizeof={size} fam={} type={} proto={} maxsock={} minsock={} flags1={:#x} msg={}",
                int(76), int(88), int(92), int(80), int(84), int(0), int(108)
            );
            assert_eq!(line, windows(tag), "x64={x64}");
        }

        let zero = 0u32.to_le_bytes();
        p.probe_set_raw("ro-set-type", u64::from(l), SOL_SOCKET, SO_TYPE, Some(&zero), 4);
        p.probe_set_raw("ro-set-acceptconn", u64::from(l), SOL_SOCKET, SO_ACCEPTCONN, Some(&zero), 4);
        p.probe_set_raw("ro-set-error", u64::from(l), SOL_SOCKET, SO_ERROR, Some(&zero), 4);
        p.probe_set_raw("ro-set-maxmsg", u64::from(u), SOL_SOCKET, SO_MAX_MSG_SIZE, Some(&zero), 4);
        p.probe_set_raw("ro-set-connect-time", u64::from(l), SOL_SOCKET, SO_CONNECT_TIME, Some(&zero), 4);
        p.probe_set_raw("ro-set-bsp-state", u64::from(l), SOL_SOCKET, SO_BSP_STATE, Some(&zero), 4);

        if outbound_sockets_permitted() {
            let mut sa = [0u8; 16];
            sa[0..2].copy_from_slice(&2u16.to_le_bytes());
            sa[4..8].copy_from_slice(&[127, 0, 0, 1]);
            p.m.write_bytes(ADDR, &sa).unwrap();
            assert_eq!(p.ws2("bind", &[u64::from(l), u64::from(ADDR), 16]) as u32, 0);
            p.m.write_u32(LEN, 16).unwrap();
            assert_eq!(p.ws2("getsockname", &[u64::from(l), u64::from(ADDR), u64::from(LEN)]) as u32, 0);
            p.read_u32_opt("state-tcp-bound-acceptconn", l, SOL_SOCKET, SO_ACCEPTCONN);
            assert_eq!(p.ws2("listen", &[u64::from(l), 5]) as u32, 0);
            p.read_u32_opt("state-tcp-listen-acceptconn", l, SOL_SOCKET, SO_ACCEPTCONN);
            let c = p.tcp4();
            assert_eq!(p.ws2("connect", &[u64::from(c), u64::from(ADDR), 16]) as u32, 0);
            let a = p.ws2("accept", &[u64::from(l), 0, 0]) as u32;
            assert_ne!(a, INVALID_SOCKET);
            p.read_u32_opt("state-tcp-client-acceptconn", c, SOL_SOCKET, SO_ACCEPTCONN);
            p.read_u32_opt("state-tcp-accepted-acceptconn", a, SOL_SOCKET, SO_ACCEPTCONN);
            p.read_u32_opt("state-tcp-connected-maxmsg", c, SOL_SOCKET, SO_MAX_MSG_SIZE);
            let _ = SocketAddrV4::new([127, 0, 0, 1].into(), 0);
            p.close(a);
            p.close(c);
        }
        p.close(l);
        p.close(u);
    }
}

#[test]
fn high_pointers_above_4_gib_work_for_sndtimeo_and_unknown_options() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let call = |m: &mut High, name: &str, args: &[u64]| -> u32 {
        let outcome = crate::win32::x64::call(&ctx, m, "ws2_32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0)
            .unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value)) as u32
    };
    assert_eq!(call(&mut m, "WSAStartup", &[0x0202, 0x2_0000]), 0);
    let s = call(&mut m, "WSASocketW", &[2, 1, 6, 0, 0, 1]);
    assert_ne!(s, INVALID_SOCKET);

    // High addresses whose low 32-bit halves are in the first 64 KiB (including 0).
    const HIGH_VAL: u64 = 0x8_0000_0000;
    const HIGH_LEN: u64 = 0x8_0000_0040;
    const HIGH_INFO: u64 = 0x8_0000_0100;

    m.write_u32_at(HIGH_VAL, 250).unwrap();
    assert_eq!(call(&mut m, "setsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(SO_SNDTIMEO), HIGH_VAL, 4]), 0);

    m.write_bytes_at(HIGH_VAL, &[0xCC; 8]).unwrap();
    m.write_u32_at(HIGH_LEN, 8).unwrap();
    assert_eq!(call(&mut m, "getsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(SO_SNDTIMEO), HIGH_VAL, HIGH_LEN]), 0);
    assert_eq!(m.read_u32_at(HIGH_VAL), Some(250));
    assert_eq!(m.read_u32_at(HIGH_VAL + 4), Some(0xCCCC_CCCC));
    assert_eq!(m.read_u32_at(HIGH_LEN), Some(4));

    // Unknown option writes *optlen = 0 at HIGH_LEN and leaves HIGH_VAL untouched.
    m.write_bytes_at(HIGH_VAL, &[0xCC; 8]).unwrap();
    m.write_u32_at(HIGH_LEN, 4).unwrap();
    assert_eq!(call(&mut m, "getsockopt", &[u64::from(s), u64::from(SOL_SOCKET), 0x7FFF, HIGH_VAL, HIGH_LEN]), SOCKET_ERROR);
    assert_eq!(call(&mut m, "WSAGetLastError", &[]), 10042);
    assert_eq!(m.read_u32_at(HIGH_LEN), Some(0));
    assert_eq!(m.read_bytes_at(HIGH_VAL, 8).unwrap(), [0xCC; 8]);

    // SO_PROTOCOL_INFOW writes 628 bytes above 4 GiB.
    m.write_u32_at(HIGH_LEN, 628).unwrap();
    assert_eq!(call(&mut m, "getsockopt", &[u64::from(s), u64::from(SOL_SOCKET), u64::from(SO_PROTOCOL_INFOW), HIGH_INFO, HIGH_LEN]), 0);
    assert_eq!(m.read_u32_at(HIGH_LEN), Some(628));
    assert_eq!(m.read_u32_at(HIGH_INFO + 76), Some(2));

    assert_eq!(call(&mut m, "closesocket", &[u64::from(s)]), 0);
    let written_low: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert_eq!(written_low, Vec::<u32>::new(), "nothing written in the low 64 KiB");
}
