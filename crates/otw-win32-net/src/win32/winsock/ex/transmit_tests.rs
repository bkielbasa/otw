//! TransmitFile and TransmitPackets (#1547): `bind1246.c tf1547` replayed
//! in a 32-bit and a 64-bit process, the listener and the peers host
//! sockets on loopback, the file on the test's drive C:, line for line
//! against what Windows printed (`testdata/tf1547-windows.txt`: the 64-bit
//! run's lines, then the 32-bit run's that differ, `x86:` before them).
//!
//! Not replayed: the probe's ConnectEx of the reused socket to the same
//! peer from the same port, which Windows refused (STATUS_ADDRESS_ALREADY_
//! EXISTS: that connection is in TIME_WAIT on its side) and a host may
//! allow (Linux reuses such a pair on loopback), nor the two lines after it
//! that depend on it; a synchronous TF_REUSE_SOCKET is pinned on a socket
//! of its own instead.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Write};
use std::net::{SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

use super::tests::{outbound_sockets_permitted, P, ADDRESS, DEAD, N, TEXT, VALUE};
use crate::win32::crt::TestDir;
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("../testdata/tf1547-windows.txt");

const PATH: u32 = 0x6C00;
const TB: u32 = 0x6800;
const HEAD: u32 = 0x6840;
const TAIL: u32 = 0x6848;
const ELS: u32 = 0x6900;
const STRINGS: u32 = 0x6A00;
const HIGH: u32 = 0x6B00;

const TF_DISCONNECT: u64 = 1;
const TF_REUSE_SOCKET: u64 = 2;
const TF_WRITE_BEHIND: u64 = 4;
const TF_USE_SYSTEM_THREAD: u64 = 0x10;
const TF_USE_KERNEL_APC: u64 = 0x20;
const MEMORY: u32 = 1;
const FILE: u32 = 2;
const EOP: u32 = 4;
const GENERIC_READ: u64 = 0x8000_0000;
const GENERIC_WRITE: u64 = 0x4000_0000;
const FILE_FLAG_OVERLAPPED: u64 = 0x4000_0000;
const BIG: usize = 3 * 1024 * 1024 + 123;

/// What Windows printed for `label` (the line that starts `tf-LABEL ` or
/// is `tf-LABEL`), in a process of this size.
fn windows(label: &str, x64: bool) -> &'static str {
    let ours = |line: &&str| line.strip_prefix(label).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
    let x86 = (!x64).then(|| WINDOWS.lines().filter_map(|line| line.strip_prefix("x86:")).find(ours)).flatten();
    x86.or_else(|| WINDOWS.lines().find(ours)).unwrap_or_else(|| panic!("{label}"))
}

/// The probe's process, its listener, file handles and the pattern file.
struct T {
    p: P,
    l: TcpListener,
    lsa: SocketAddrV4,
    f: u32,
    _drive: TestDir,
}

impl T {
    fn new(x64: bool) -> Self {
        let drive = TestDir::drive(&format!("tf1547-{x64}"));
        let pattern: Vec<u8> = (0..100u8).map(|i| b'A' + i % 26).collect();
        std::fs::write(drive.join("tf1547.bin"), &pattern).unwrap();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let lsa = match l.local_addr().unwrap() {
            std::net::SocketAddr::V4(a) => a,
            _ => unreachable!(),
        };
        let mut t = T { p: P::new(x64), l, lsa, f: 0, _drive: drive };
        t.p.m.write_bytes(HEAD, b"HEAD").unwrap();
        t.p.m.write_bytes(TAIL, b"TAIL").unwrap();
        t.p.m.write_bytes(STRINGS, b"ab\0\0cd\0\0!\0\0\0ov\0\0zz\0\0tp\0\0").unwrap();
        t
    }

    fn open(&mut self, name: &str, access: u64, flags: u64) -> u32 {
        self.p.m.write_bytes(PATH, format!("C:\\{name}\0").as_bytes()).unwrap();
        let h = self.p.k32("CreateFileA", &[u64::from(PATH), access, 3, 0, 3, flags, 0]);
        assert_ne!(h, u32::MAX, "{name}");
        h
    }

    /// The probe's tf_pair: a socket bound to the port (key 0x61),
    /// connected to the listener, and the host's end.
    fn pair(&mut self) -> (u32, TcpStream) {
        let s = self.p.socket(1, 0x61);
        self.p.put_address(ADDRESS, self.lsa);
        assert_eq!(self.p.ws2("connect", &[u64::from(s), u64::from(ADDRESS), 16]), 0);
        let c = self.l.accept().unwrap().0;
        c.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        (s, c)
    }

    fn pos(&mut self, f: u32) -> i64 {
        if f == 0 {
            return -1;
        }
        self.p.k32("SetFilePointer", &[u64::from(f), 0, 0, 1]) as i32 as i64
    }

    fn seek(&mut self, f: u32, at: u64) {
        self.p.m.write_u32(HIGH, 0).unwrap();
        self.p.k32("SetFilePointer", &[u64::from(f), at, u64::from(HIGH), 0]);
    }

    /// The probe's tf_line.
    fn line(&mut self, label: &str, ret: u32, f: u32) {
        let gle = if ret != 0 { 0 } else { self.p.ws2("WSAGetLastError", &[]) };
        let pos = self.pos(f);
        self.p.line = format!("tf-{label} ret={ret} gle={gle} pos={pos} ");
    }

    fn check(&mut self, label: &str) {
        let line = std::mem::take(&mut self.p.line);
        assert_eq!(line.trim_end(), windows(label, self.p.x64), "{label}, {} bits", self.p.ptr() * 8);
    }

    /// The probe's tf_peer, checked.
    fn peer(&mut self, label: &str, c: Option<&mut TcpStream>) {
        let (mut got, mut eof, mut err) = (Vec::new(), 0, 0);
        if let Some(c) = c {
            let mut buffer = [0; 4096];
            loop {
                // (The guest's sends in the leaf's poll go on meanwhile.)
                crate::win32::dlls::registry::poll(&self.p.ctx, &mut self.p.m);
                match c.read(&mut buffer) {
                    Ok(0) => {
                        eof = 1;
                        break;
                    }
                    Ok(n) => got.extend_from_slice(&buffer[..n]),
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
                    Err(_) => {
                        err = 1;
                        break;
                    }
                }
            }
        }
        let text = String::from_utf8_lossy(&got[..got.len().min(127)]).into_owned();
        self.p.line = format!("tf-{label}-peer got={} text={text} eof={eof} err={err}", got.len());
        self.check(&format!("tf-{label}-peer"));
    }

    /// TRANSMIT_FILE_BUFFERS at TB: head and tail, the head alone, or none
    /// (0).
    fn buffers(&mut self, head: bool, tail: bool) -> u32 {
        let size = self.p.ptr();
        self.p.m.write_bytes(TB, &[0; 32]).unwrap();
        if head {
            self.p.m.write_ptr(TB, u64::from(HEAD)).unwrap();
            self.p.m.write_u32(TB + size, 4).unwrap();
        }
        if tail {
            self.p.m.write_ptr(TB + 2 * size, u64::from(TAIL)).unwrap();
            self.p.m.write_u32(TB + 3 * size, 4).unwrap();
        }
        if head || tail { TB } else { 0 }
    }

    fn tf(&mut self, s: u32, f: u32, count: u64, per_send: u64, ov: u32, tb: u32, flags: u64) -> u32 {
        self.p.ms("TransmitFile", &[u64::from(s), u64::from(f), count, per_send, u64::from(ov), u64::from(tb), flags])
    }

    /// The probe's tf_sync (`pos` None: where the file is).
    #[allow(clippy::too_many_arguments)]
    fn sync(&mut self, label: &str, s: u32, c: Option<&mut TcpStream>, f: u32, pos: Option<u64>, count: u64, per_send: u64, tb: u32, flags: u64) {
        if let Some(pos) = pos {
            self.seek(f, pos);
        }
        let ret = self.tf(s, f, count, per_send, 0, tb, flags);
        self.line(label, ret, f);
        self.check(&format!("tf-{label}"));
        self.peer(label, c);
    }

    /// The probe's tf_ov.
    #[allow(clippy::too_many_arguments)]
    fn ov(&mut self, label: &str, s: u32, c: &mut TcpStream, f: u32, pos: Option<u64>, offset: u32, count: u64, tb: u32, flags: u64) {
        let ov = self.p.fresh(0);
        if let Some(pos) = pos {
            self.seek(f, pos);
        }
        self.p.m.write_u32(ov + 2 * self.p.ptr(), offset).unwrap();
        let ret = self.tf(s, f, count, 0, ov, tb, flags);
        self.line(label, ret, f);
        let internal = self.p.internal(ov);
        self.p.say(&format!("internal={internal:#x} "));
        self.p.pkt(ov, 300, false);
        self.check(&format!("tf-{label}"));
        let pos = self.pos(f);
        self.p.line = format!("tf-{label}-after pos={pos}");
        self.check(&format!("tf-{label}-after"));
        self.peer(label, Some(c));
    }

    /// TRANSMIT_PACKETS_ELEMENT `i`: flags, length, the buffer or the
    /// offset and the file.
    fn element(&mut self, i: u32, flags: u32, length: u32, buffer: u32, offset: i64, file: u32) {
        let at = ELS + i * 24;
        self.p.m.write_bytes(at, &[0; 24]).unwrap();
        self.p.m.write_u32(at, flags).unwrap();
        self.p.m.write_u32(at + 4, length).unwrap();
        if flags & FILE != 0 && flags & MEMORY == 0 {
            self.p.m.write_bytes(at + 8, &offset.to_le_bytes()).unwrap();
            self.p.m.write_ptr(at + 16, u64::from(file)).unwrap();
        } else {
            self.p.m.write_ptr(at + 8, u64::from(buffer)).unwrap();
        }
    }

    /// The probe's tp_call.
    #[allow(clippy::too_many_arguments)]
    fn tp(&mut self, label: &str, s: u32, c: Option<&mut TcpStream>, f: u32, n: u64, flags: u64, overlapped: bool) {
        let ov = if overlapped { self.p.fresh(0) } else { 0 };
        let elements = if n == 0 { 0 } else { ELS };
        let ret = self.p.ms("TransmitPackets", &[u64::from(s), u64::from(elements), n, 0, u64::from(ov), flags]);
        self.line(label, ret, f);
        if overlapped {
            let internal = self.p.internal(ov);
            self.p.say(&format!("internal={internal:#x} "));
            self.p.pkt(ov, 300, false);
        }
        self.check(&format!("tf-{label}"));
        if c.is_some() {
            self.peer(label, c);
        }
    }

    /// The probe's tf_after: a send and the names.
    fn after(&mut self, label: &str, s: u32) {
        self.p.m.write_bytes(0x6B40, b"x").unwrap();
        let r = self.p.ws2("send", &[u64::from(s), 0x6B40, 1, 0]) as i32;
        let error = if r < 0 { self.p.ws2("WSAGetLastError", &[]) } else { 0 };
        self.p.line = format!("tf-{label} send={r}/{error} ");
        self.p.names("names", s, 0, 0);
        self.check(&format!("tf-{label}"));
    }

    fn close(&mut self, s: u32) {
        self.p.ws2("closesocket", &[u64::from(s)]);
    }
}

fn transmits(x64: bool) {
    let mut t = T::new(x64);
    let (s, mut c) = t.pair();
    // The pointers the lookup hands out.
    for (label, guid) in [("transmitfile", super::FUNCTIONS[4].0), ("transmitpackets", super::FUNCTIONS[5].0), ("connectex", super::FUNCTIONS[1].0)] {
        // (The probe's x_ptr.)
        t.p.m.write_bytes(TEXT, &guid).unwrap();
        t.p.m.write_ptr(VALUE, 0).unwrap();
        t.p.m.write_u32(N, DEAD).unwrap();
        let room = u64::from(t.p.ptr());
        let r = t.p.ws2("WSAIoctl", &[u64::from(s), 0xC800_0006, u64::from(TEXT), 16, u64::from(VALUE), room, u64::from(N), 0, 0]);
        let error = if r != 0 { t.p.ws2("WSAGetLastError", &[]) } else { 0 };
        let (got, pointer) = (t.p.m.read_u32(N).unwrap(), t.p.m.read_ptr(VALUE).unwrap());
        t.p.line = format!("ex-ptr-tf-{label} ret={} gle={error} got={got} null={}", r as i32, u8::from(pointer == 0));
        t.check(&format!("ex-ptr-tf-{label}"));
    }
    let f = t.open("tf1547.bin", GENERIC_READ, 0);
    t.f = f;
    let both = t.buffers(true, true);

    // Synchronous.
    t.sync("sync-whole", s, Some(&mut c), f, Some(0), 0, 0, 0, 0);
    t.sync("sync-again", s, Some(&mut c), f, None, 0, 0, 0, 0);
    t.sync("sync-from-30", s, Some(&mut c), f, Some(30), 0, 0, 0, 0);
    t.sync("sync-count", s, Some(&mut c), f, Some(10), 20, 0, 0, 0);
    t.sync("sync-past-end", s, Some(&mut c), f, Some(90), 1000, 0, 0, 0);
    t.sync("sync-at-end", s, Some(&mut c), f, Some(100), 0, 0, 0, 0);
    t.sync("sync-buffers", s, Some(&mut c), f, Some(0), 5, 0, both, 0);
    t.sync("sync-no-file", s, Some(&mut c), 0, None, 0, 0, both, 0);
    t.sync("sync-no-file-count", s, Some(&mut c), 0, None, 7, 0, both, 0);
    t.sync("sync-nothing", s, Some(&mut c), 0, None, 0, 0, 0, 0);
    t.sync("sync-per-send", s, Some(&mut c), f, Some(0), 30, 7, 0, 0);
    t.sync("sync-write-behind", s, Some(&mut c), f, Some(0), 3, 0, 0, TF_WRITE_BEHIND);
    t.sync("sync-system-thread", s, Some(&mut c), f, Some(0), 3, 0, 0, TF_USE_SYSTEM_THREAD);
    t.sync("sync-kernel-apc", s, Some(&mut c), f, Some(0), 3, 0, 0, TF_USE_KERNEL_APC);
    t.sync("sync-bad-flags", s, Some(&mut c), f, Some(0), 3, 0, 0, 0x1000);
    let head = t.buffers(true, false);
    t.sync("sync-bad-handle", s, Some(&mut c), 0x1234, None, 0, 0, head, 0);
    let fw = t.open("tf1547.bin", GENERIC_WRITE, 0);
    t.sync("sync-write-only", s, Some(&mut c), fw, Some(0), 0, 0, head, 0);
    t.p.k32("CloseHandle", &[u64::from(fw)]);
    let fo = t.open("tf1547.bin", GENERIC_READ, FILE_FLAG_OVERLAPPED);
    t.sync("sync-ov-file", s, Some(&mut c), fo, None, 0, 0, 0, 0);

    // Overlapped.
    let both = t.buffers(true, true);
    t.ov("ov-offset", s, &mut c, f, Some(7), 40, 0, 0, 0);
    t.ov("ov-zero", s, &mut c, f, Some(30), 0, 0, 0, 0);
    t.ov("ov-count", s, &mut c, f, Some(0), 10, 5, both, 0);
    t.ov("ov-file", s, &mut c, fo, None, 50, 0, 0, 0);
    t.ov("ov-file-count", s, &mut c, fo, None, 95, 20, 0, 0);
    t.ov("ov-no-file", s, &mut c, 0, None, 0, 0, both, 0);
    t.ov("ov-bad-flags", s, &mut c, f, Some(0), 0, 3, 0, 0x1000);
    t.ov("ov-past-end", s, &mut c, f, Some(0), 90, 1000, 0, 0);
    t.sync("sync-ov-file-past-end", s, Some(&mut c), fo, None, 1000, 0, 0, 0);

    // TransmitPackets.
    t.element(0, MEMORY, 2, STRINGS, 0, 0);
    t.element(1, MEMORY, 2, STRINGS + 4, 0, 0);
    t.tp("tp-mem", s, Some(&mut c), f, 2, 0, false);
    t.seek(f, 3);
    t.element(0, FILE, 5, 0, 10, f);
    t.element(1, MEMORY, 1, STRINGS + 8, 0, 0);
    t.tp("tp-file", s, Some(&mut c), f, 2, 0, false);
    t.element(0, FILE, 0, 0, 0, f);
    t.tp("tp-file-whole", s, Some(&mut c), f, 1, 0, false);
    t.seek(f, 20);
    t.element(0, FILE, 10, 0, -1, f);
    t.tp("tp-file-current", s, Some(&mut c), f, 1, 0, false);
    t.element(0, FILE, 0, 0, -1, f);
    t.tp("tp-file-current-whole", s, Some(&mut c), f, 1, 0, false);
    t.element(0, FILE, 5, 0, 200, f);
    t.tp("tp-file-past-end", s, Some(&mut c), f, 1, 0, false);
    t.element(0, FILE, 3, 0, 0, f);
    t.element(1, MEMORY | EOP, 2, STRINGS + 12, 0, 0);
    t.tp("tp-ov", s, Some(&mut c), f, 2, 0, true);
    t.element(0, FILE, 3, 0, 60, fo);
    t.tp("tp-ov-file", s, Some(&mut c), fo, 1, 0, true);
    t.element(0, FILE, 5, 0, 200, f);
    t.tp("tp-ov-past-end", s, Some(&mut c), f, 1, 0, true);
    t.element(0, 0, 5, 0, 0, f);
    t.tp("tp-no-kind", s, Some(&mut c), f, 1, 0, false);
    t.element(0, MEMORY | FILE, 2, STRINGS + 16, 0, 0);
    t.tp("tp-both-kinds", s, Some(&mut c), f, 1, 0, false);
    t.element(0, MEMORY, 0, STRINGS + 16, 0, 0);
    t.tp("tp-mem-empty", s, Some(&mut c), f, 1, 0, false);
    t.tp("tp-none", s, Some(&mut c), f, 0, 0, false);
    t.element(0, MEMORY, 2, STRINGS + 16, 0, 0);
    t.tp("tp-bad-flags", s, Some(&mut c), f, 1, 0x1000, false);
    t.element(0, FILE, 2, 0, 0, 0x1234);
    t.tp("tp-bad-handle", s, Some(&mut c), f, 1, 0, false);

    // A large file, overlapped, read by the peer as it comes.
    big(&mut t, s, &mut c);

    // TF_DISCONNECT, TF_REUSE_SOCKET, TP_DISCONNECT.
    t.sync("disconnect", s, Some(&mut c), f, Some(0), 4, 0, 0, TF_DISCONNECT);
    t.after("disconnect-after", s);
    t.sync("disconnect-again", s, Some(&mut c), f, Some(0), 4, 0, 0, 0);
    t.close(s);
    drop(c);
    let (s, mut c) = t.pair();
    let ov = t.p.fresh(0);
    t.seek(f, 0);
    let both = t.buffers(true, true);
    let ret = t.tf(s, f, 4, 0, ov, both, TF_DISCONNECT | TF_REUSE_SOCKET);
    t.line("reuse", ret, f);
    t.p.pkt(ov, 100, false);
    t.check("tf-reuse");
    t.peer("reuse", Some(&mut c));
    t.after("reuse-open", s);
    drop(c);
    t.p.line = "tf-reuse-closed ".into();
    t.p.pkt(ov, 3000, false);
    t.check("tf-reuse-closed");
    t.after("reuse-after", s);
    t.close(s);
    let (s, mut c) = t.pair();
    t.element(0, MEMORY, 2, STRINGS + 20, 0, 0);
    t.tp("tp-disconnect", s, Some(&mut c), f, 1, TF_DISCONNECT, false);
    t.after("tp-disconnect-after", s);
    t.close(s);
    drop(c);
    for (label, tp, flags) in [("tp-reuse", true, TF_DISCONNECT | TF_REUSE_SOCKET), ("reuse-alone", false, TF_REUSE_SOCKET), ("tp-reuse-alone", true, TF_REUSE_SOCKET)] {
        let (s, mut c) = t.pair();
        let ov = t.p.fresh(0);
        let ret = if tp {
            t.p.ms("TransmitPackets", &[u64::from(s), u64::from(ELS), 1, 0, u64::from(ov), flags])
        } else {
            t.seek(f, 0);
            t.tf(s, f, 3, 0, ov, 0, flags)
        };
        t.line(label, ret, f);
        t.p.pkt(ov, 100, false);
        t.check(&format!("tf-{label}"));
        t.peer(label, Some(&mut c));
        drop(c);
        t.p.line = format!("tf-{label}-closed ");
        t.p.pkt(ov, 3000, false);
        t.check(&format!("tf-{label}-closed"));
        t.after(&format!("{label}-after"), s);
        t.close(s);
    }

    // Sockets not connected.
    let s = t.p.socket(1, 0);
    t.sync("unconnected", s, None, f, Some(0), 4, 0, 0, 0);
    t.tp("tp-unconnected", s, None, f, 1, 0, false);
    t.p.bind(s, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    t.sync("bound", s, None, f, Some(0), 4, 0, 0, 0);
    t.close(s);
    udp(&mut t);
}

/// The probe's big case: 3 MB and some, overlapped; the peer reads it all
/// as it comes.
fn big(t: &mut T, s: u32, c: &mut TcpStream) {
    let data: Vec<u8> = (0..BIG as u32).map(|i| (i.wrapping_mul(7).wrapping_add(i / 251)) as u8).collect();
    std::fs::write(t._drive.join("tf1547big.bin"), &data).unwrap();
    let big = t.open("tf1547big.bin", GENERIC_READ, 0);
    let ov = t.p.fresh(0);
    let ret = t.tf(s, big, 0, 0, ov, 0, 0);
    t.line("big", ret, big);
    let mut reader = c.try_clone().unwrap();
    reader.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let peer = std::thread::spawn(move || {
        let mut got = Vec::with_capacity(BIG);
        let mut buffer = vec![0; 64 * 1024];
        while got.len() < BIG {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => got.extend_from_slice(&buffer[..n]),
            }
        }
        got
    });
    while !peer.is_finished() {
        t.p.run_for(5);
    }
    let got = peer.join().unwrap();
    t.p.say(&format!("got={} same={} ", got.len(), u8::from(got == data)));
    t.p.pkt(ov, 3000, false);
    t.check("tf-big");
    let pos = t.pos(big);
    t.p.line = format!("tf-big-after pos={pos}");
    t.check("tf-big-after");
    t.p.k32("CloseHandle", &[u64::from(big)]);
}

/// UDP: TransmitFile refuses it; TransmitPackets sends the elements up to
/// each TP_ELEMENT_EOP as one datagram.
fn udp(t: &mut T) {
    let v = UdpSocket::bind("127.0.0.1:0").unwrap();
    v.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let to = match v.local_addr().unwrap() {
        std::net::SocketAddr::V4(a) => a,
        _ => unreachable!(),
    };
    let u = t.p.socket(2, 0);
    t.p.put_address(ADDRESS, to);
    assert_eq!(t.p.ws2("connect", &[u64::from(u), u64::from(ADDRESS), 16]), 0);
    let f = t.f;
    t.sync("udp", u, None, f, Some(0), 4, 0, 0, 0);
    t.element(0, MEMORY, 2, STRINGS, 0, 0);
    t.element(1, MEMORY | EOP, 2, STRINGS + 4, 0, 0);
    t.element(2, FILE, 3, 0, 1, f);
    t.tp("tp-udp", u, None, f, 3, 0, false);
    let mut line = "tf-tp-udp-peer".to_owned();
    let mut buffer = [0; 64];
    while let Ok(n) = v.recv(&mut buffer) {
        line.push_str(&format!(" {}", String::from_utf8_lossy(&buffer[..n])));
    }
    t.p.line = line;
    t.check("tf-tp-udp-peer");
    t.close(u);
}

#[test]
fn transmitfile_and_transmitpackets_send_as_on_windows_32() {
    if outbound_sockets_permitted() {
        transmits(false);
    }
}

#[test]
fn transmitfile_and_transmitpackets_send_as_on_windows_64() {
    if outbound_sockets_permitted() {
        transmits(true);
    }
}

/// A synchronous TransmitFile with TF_DISCONNECT | TF_REUSE_SOCKET returns
/// once the peer closed (as the overlapped one ends then, on Windows), and
/// the socket has its name again, not connected.
#[test]
fn a_synchronous_reuse_returns_once_the_peer_closed() {
    if outbound_sockets_permitted() {
        synchronous_reuse(false);
    }
}

/// The same of a socket shared with another process (#1551): its host
/// socket non-blocking, the call waits for the peer all the same.
#[test]
fn a_synchronous_reuse_of_a_shared_socket_returns_once_the_peer_closed() {
    if outbound_sockets_permitted() {
        synchronous_reuse(true);
    }
}

/// After a TransmitFile with TF_REUSE_SOCKET the next connection starts
/// anew: the end the socket had asked for the old one goes, its SO_LINGER
/// stays (#2639).
#[test]
fn a_reuse_forgets_how_the_old_connection_was_shut() {
    use super::super::{stream_end::End, WinSockState};
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut t = T::new(x64);
        let (s, mut c) = t.pair();
        assert_eq!(t.p.ws2("shutdown", &[u64::from(s), 0]), 0);
        {
            let mut shared = t.p.ctx.shared.borrow_mut();
            let entry = shared.ext.get_mut::<WinSockState>().entry(s).unwrap();
            assert!(entry.end.shut_receiving);
            entry.end.linger = 7;
        }
        let f = t.open("tf1547.bin", GENERIC_READ, 0);
        let peer = std::thread::spawn(move || {
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let _ = c.read_to_end(&mut Vec::new());
        });
        assert_eq!(t.tf(s, f, 4, 0, 0, 0, TF_DISCONNECT | TF_REUSE_SOCKET), 1);
        peer.join().unwrap();
        let end = t.p.ctx.shared.borrow().ext.get::<WinSockState>().sockets[&s].end;
        let End { linger_on, linger, shut_sending, shut_receiving, aborted } = end;
        assert_eq!((linger_on, linger), (false, 7));
        assert!(!shut_sending && !shut_receiving && !aborted, "64-bit {x64}");
        t.close(s);
    }
}

/// `s` handed out as to another process: the object that holds its host
/// socket meanwhile.
fn share(t: &T, s: u32) -> crate::win32::kobj::LeafObject {
    super::super::share::share(&t.p.ctx, s).expect("a socket").1
}

/// Whether the host socket of `s` is non-blocking: a read with nothing
/// there gives up at once, not after its 300 ms receive timeout.
fn host_nonblocking(t: &T, s: u32) -> bool {
    let shared = t.p.ctx.shared.borrow();
    let super::super::GuestSocket::TcpStream(stream) = &shared.ext.get::<super::super::WinSockState>().sockets[&s].kind else {
        panic!("not connected");
    };
    let stream: &TcpStream = stream;
    stream.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let started = std::time::Instant::now();
    let _ = (&*stream).peek(&mut [0; 1]);
    stream.set_read_timeout(None).unwrap();
    started.elapsed() < Duration::from_millis(150)
}

/// A blocking socket shared with another process: a synchronous
/// TransmitFile of more than the connection holds at once sends it all
/// (Host's write waits), and leaves the host socket non-blocking for the
/// other process.
#[test]
fn a_synchronous_transmitfile_on_a_shared_socket_sends_it_all() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut t = T::new(true);
    let (s, mut c) = t.pair();
    let _given = share(&t, s);
    assert!(host_nonblocking(&t, s));
    let data: Vec<u8> = (0..BIG as u32).map(|i| (i.wrapping_mul(13) ^ (i >> 9)) as u8).collect();
    std::fs::write(t._drive.join("tf1547shared.bin"), &data).unwrap();
    let f = t.open("tf1547shared.bin", GENERIC_READ, 0);
    let peer = std::thread::spawn(move || {
        let mut got = Vec::with_capacity(BIG + 8);
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut buffer = vec![0; 64 * 1024];
        while got.len() < BIG + 8 {
            match c.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => got.extend_from_slice(&buffer[..n]),
            }
        }
        got
    });
    let tb = t.buffers(true, true);
    assert_eq!(t.tf(s, f, 0, 0, 0, tb, 0), 1);
    let got = peer.join().unwrap();
    assert_eq!(got.len(), BIG + 8);
    assert!(got[..4] == *b"HEAD" && got[4..BIG + 4] == data[..] && got[BIG + 4..] == *b"TAIL");
    assert!(host_nonblocking(&t, s), "the other process's host socket stays non-blocking");
}

fn synchronous_reuse(shared: bool) {
    let mut t = T::new(false);
    let (s, mut c) = t.pair();
    let _given = shared.then(|| share(&t, s));
    let own = t.p.name(s, false).unwrap().port();
    let f = t.open("tf1547.bin", GENERIC_READ, 0);
    let peer = std::thread::spawn(move || {
        let mut got = Vec::new();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = c.read_to_end(&mut got);
        c.write_all(b"").unwrap();
        drop(c);
        got
    });
    assert_eq!(t.tf(s, f, 4, 0, 0, 0, TF_DISCONNECT | TF_REUSE_SOCKET), 1);
    assert_eq!(peer.join().unwrap(), b"ABCD");
    assert_eq!(t.p.name(s, false).unwrap().port(), own);
    assert_eq!(t.p.name(s, true), Some(SocketAddrV4::new([127, 0, 0, 1].into(), t.lsa.port())));
    t.p.m.write_bytes(0x6B40, b"x").unwrap();
    assert_eq!(t.p.ws2("send", &[u64::from(s), 0x6B40, 1, 0]), u32::MAX);
    assert_eq!(t.p.ws2("WSAGetLastError", &[]), 10057);
}
