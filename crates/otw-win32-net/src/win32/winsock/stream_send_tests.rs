//! A stream socket's sends with a peer that does not read (#1620), in a
//! 32-bit and a 64-bit process, against what `bind1246.c sd1620` printed
//! on Windows (`testdata/sd1620-windows.txt`): all or nothing, never a
//! short count, the bytes the peer reads in order with none twice and
//! none missing. The peer is a host socket of a loopback pair; the
//! leaf's poll runs as a program's calls and waits run it. How much the
//! buffers hold is the host's (and differed between Windows' runs too),
//! so the counts are not compared, only what they show.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::super::tests::outbound_sockets_permitted;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("testdata/sd1620-windows.txt");

const ADDRESS: u32 = 0x6500;
const ARG: u32 = 0x6600;
const WSABUFS: u32 = 0x6700;
const NE: u32 = 0x6800;
const BUF: u32 = 0x100_0000;
const FIONBIO: u32 = 0x8004_667E;
const FD_WRITE: u32 = 0x02;
const WSAEWOULDBLOCK: i32 = 10035;

/// The field `key` of Windows' line `label`.
fn windows(label: &str, key: &str) -> String {
    let prefix = format!("{label} ");
    let line = WINDOWS.lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"));
    field(line, key).unwrap_or_else(|| panic!("{label} {key}"))
}

fn field(line: &str, key: &str) -> Option<String> {
    line.split(' ').find_map(|part| part.strip_prefix(&format!("{key}=")).map(str::to_owned))
}

/// The byte at `pos` of what the probe sends.
fn byte(pos: u64) -> u8 {
    (pos.wrapping_mul(131).wrapping_add((pos >> 9).wrapping_mul(7)).wrapping_add(pos >> 17)) as u8
}

fn pattern(from: u64, n: usize) -> Vec<u8> {
    (0..n as u64).map(|i| byte(from + i)).collect()
}

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    listener: TcpListener,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), listener: TcpListener::bind("127.0.0.1:0").unwrap() };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn wsa_error(&self) -> u32 {
        self.ctx.shared.borrow().ext.get::<super::WinSockState>().last_error
    }

    /// ret and gle as the probe prints them.
    fn ret_gle(&mut self, name: &str, args: &[u32]) -> (i32, i32) {
        let r = self.ws2(name, args) as i32;
        (r, if r < 0 { self.wsa_error() as i32 } else { 0 })
    }

    fn poll(&mut self) {
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
    }

    /// A guest socket connected to the listener, and its peer.
    fn pair(&mut self) -> (u32, TcpStream) {
        let s = self.ws2("socket", &[2, 1, 6]);
        let mut address = vec![2, 0];
        address.extend(self.listener.local_addr().unwrap().port().to_be_bytes());
        address.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &address).unwrap();
        assert_eq!(self.ws2("connect", &[s, ADDRESS, 16]), 0);
        let (peer, _) = self.listener.accept().unwrap();
        (s, peer)
    }

    fn nonblocking(&mut self, s: u32) {
        self.m.write_u32(ARG, 1).unwrap();
        assert_eq!(self.ws2("ioctlsocket", &[s, FIONBIO, ARG]), 0);
    }

    /// Non-blocking sends of `chunk` (the pattern from `*total`) until
    /// one fails or `cap` calls: the line's fields as the probe prints
    /// them (but the counts).
    fn run(&mut self, s: u32, chunk: usize, cap: usize, total: &mut u64) -> (usize, usize, i32) {
        let (mut full, mut short, mut gle) = (0, 0, 0);
        for _ in 0..cap {
            self.m.write_bytes(BUF, &pattern(*total, chunk)).unwrap();
            let (r, error) = self.ret_gle("send", &[s, BUF, chunk as u32, 0]);
            if r < 0 {
                gle = error;
                break;
            }
            *total += r as u64;
            if r as usize == chunk {
                full += 1;
            } else {
                short += 1;
            }
        }
        (full, short, gle)
    }

    /// Whether `s` keeps bytes its host socket has not taken.
    fn kept(&self, s: u32) -> bool {
        self.ctx.shared.borrow().ext.get::<super::WinSockState>().sockets.get(&s).is_some_and(|entry| entry.unsent.waiting())
    }

    /// `run` until a send would block and what was taken stays kept a
    /// quiet moment later (a host's buffers may grow meanwhile: Linux' and
    /// macOS' loopback); a room that came meanwhile is enumerated away.
    fn fill(&mut self, s: u32, chunk: usize, cap: usize, total: &mut u64) -> (usize, usize, i32) {
        let (mut full, mut short, mut gle) = (0, 0, 0);
        for _ in 0..64 {
            let (f, sh, g) = self.run(s, chunk, cap, total);
            (full, short, gle) = (full + f, short + sh, g);
            std::thread::sleep(Duration::from_millis(30));
            self.poll();
            std::thread::sleep(Duration::from_millis(200));
            self.poll();
            if g != 0 && self.kept(s) {
                break;
            }
            self.ws2("WSAEnumNetworkEvents", &[s, 0, NE]);
        }
        (full, short, gle)
    }

    /// The peer reads `want` bytes on a thread of its own while the
    /// process's polls go on: how many it got and how many were out of
    /// place.
    fn drain(&mut self, peer: TcpStream, want: u64) -> (u64, u64) {
        let (done, finished) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut peer = peer;
            peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let (mut got, mut bad, mut buffer) = (0u64, 0u64, vec![0; 65536]);
            while got < want {
                match peer.read(&mut buffer) {
                    Ok(n) if n > 0 => {
                        bad += buffer[..n].iter().enumerate().filter(|&(i, &b)| b != byte(got + i as u64)).count() as u64;
                        got += n as u64;
                    }
                    _ => break,
                }
            }
            let _ = done.send(());
            (got, bad, peer)
        });
        let started = Instant::now();
        while finished.try_recv().is_err() && started.elapsed() < Duration::from_secs(20) {
            self.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        let (got, bad, _) = reader.join().unwrap();
        (got, bad)
    }

    fn events(&mut self, s: u32, event: u32) -> u32 {
        assert_eq!(self.ws2("WSAEnumNetworkEvents", &[s, event, NE]), 0);
        self.m.read_u32(NE).unwrap()
    }
}

/// Non-blocking sends of more than the buffers hold: each takes all or
/// fails with WSAEWOULDBLOCK (a second later too, the peer not reading),
/// and the peer reads exactly what they took.
#[test]
fn a_non_blocking_send_takes_all_or_nothing_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        for (label, chunk, cap) in [("sd-nb-32m", 32 << 20, 8), ("sd-nb-1m", 1 << 20, 64), ("sd-nb-64k", 65536, 1024), ("sd-nb-1000", 1000, 65536)] {
            let mut p = Probe::new(x64);
            let (s, peer) = p.pair();
            p.nonblocking(s);
            let mut total = 0;
            let (full, short, gle) = p.fill(s, chunk, cap, &mut total);
            assert!(full >= 1, "{label}: the first send takes all");
            assert_eq!(short.to_string(), windows(label, "short"), "{label}");
            assert_eq!(gle.to_string(), windows(label, "gle"), "{label} ({x64})");
            std::thread::sleep(Duration::from_millis(100));
            p.poll();
            // (Unless the host's buffers grew meanwhile and took what was
            // kept: then the send takes all.)
            let kept = p.kept(s);
            let (_, short, gle) = p.run(s, chunk, 1, &mut total);
            let later = format!("{label}-later");
            assert_eq!(short.to_string(), windows(&later, "short"), "{later}");
            if kept {
                assert_eq!(gle.to_string(), windows(&later, "gle"), "{later}");
            } else {
                assert_eq!(gle, 0, "{later}");
            }
            let (got, bad) = p.drain(peer, total);
            assert_eq!(format!("got={} bad={bad}", if got == total { "want" } else { "less" }), format!("got={} bad={}", windows(&format!("{label}-read"), "got"), windows(&format!("{label}-read"), "bad")), "{label}");
        }
    }
}

/// Sends that fail with WSAEWOULDBLOCK then take all once the peer read,
/// and the stream stays whole across them.
#[test]
fn sends_go_on_in_order_after_the_peer_reads() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (s, peer) = p.pair();
        p.nonblocking(s);
        let mut total = 0;
        let (_, _, gle) = p.run(s, 65536, 1024, &mut total);
        assert_eq!(gle, WSAEWOULDBLOCK);
        // The peer reads on a thread while more is sent as there is room.
        let (done, finished) = mpsc::channel();
        let want = total + (4 << 20);
        let reader = std::thread::spawn(move || {
            let mut peer = peer;
            peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let (mut got, mut bad, mut buffer) = (0u64, 0u64, vec![0; 4096]);
            while got < want {
                match peer.read(&mut buffer) {
                    Ok(n) if n > 0 => {
                        bad += buffer[..n].iter().enumerate().filter(|&(i, &b)| b != byte(got + i as u64)).count() as u64;
                        got += n as u64;
                    }
                    _ => break,
                }
            }
            let _ = done.send(());
            (got, bad)
        });
        let started = Instant::now();
        while total < want && started.elapsed() < Duration::from_secs(20) {
            let chunk = (want - total).min(100_000) as usize;
            let (_, short, gle) = p.run(s, chunk, 1, &mut total);
            assert_eq!(short, 0);
            assert!(gle == 0 || gle == WSAEWOULDBLOCK, "{gle}");
            p.poll();
        }
        while finished.try_recv().is_err() && started.elapsed() < Duration::from_secs(20) {
            p.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(reader.join().unwrap(), (want, 0), "x64={x64}");
    }
}

/// A blocking send of 32 MB with room answers the count at once, the
/// peer not reading yet; WSASend of 16 buffers of a
/// non-blocking socket takes them all.
#[test]
fn a_blocking_send_and_a_gathered_one_take_all_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (s, peer) = p.pair();
        let size = 32usize << 20;
        p.m.write_bytes(BUF, &pattern(0, size)).unwrap();
        let (r, gle) = p.ret_gle("send", &[s, BUF, size as u32, 0]);
        let ret = if r as usize == size { "all" } else { "less" };
        assert_eq!(format!("ret={ret} gle={gle}"), format!("ret={} gle={}", windows("sd-blocking", "ret"), windows("sd-blocking", "gle")));
        // (It answered at once: the peer had read nothing yet.)
        let (got, bad) = p.drain(peer, size as u64);
        assert_eq!(format!("got={} bad={bad}", if got == size as u64 { "want" } else { "less" }), format!("got={} bad={}", windows("sd-blocking-read", "got"), windows("sd-blocking-read", "bad")));

        // WSASend of 16 buffers of 1 MB, non-blocking, twice.
        let (s, peer) = p.pair();
        p.nonblocking(s);
        let stride = if x64 { 16 } else { 8 };
        let mut total = 0u64;
        let mut lines = Vec::new();
        for label in ["sd-gather", "sd-gather-again"] {
            p.m.write_bytes(BUF, &pattern(total, 16 << 20)).unwrap();
            for i in 0..16u32 {
                p.m.write_u32(WSABUFS + i * stride, 1 << 20).unwrap();
                p.m.write_ptr(WSABUFS + i * stride + if x64 { 8 } else { 4 }, u64::from(BUF + (i << 20))).unwrap();
            }
            p.m.write_u32(ARG, 0xdead).unwrap();
            let (r, gle) = p.ret_gle("WSASend", &[s, WSABUFS, 16, ARG, 0, 0, 0]);
            let n = p.m.read_u32(ARG).unwrap();
            if r == 0 {
                total += u64::from(n);
            }
            let n = if n == 0xdead { "left" } else if n == 16 << 20 { "all" } else { "other" };
            lines.push((label, format!("ret={r} gle={gle} n={n}")));
        }
        // Windows took the second 16 MB too (as it took two sends of
        // 32 MB, a count of its buffers' own); OTW takes one send beyond
        // what its host socket takes.
        let windows_line = |label: &str| format!("ret={} gle={} n={}", windows(label, "ret"), windows(label, "gle"), windows(label, "n"));
        assert_eq!(lines[0].1, windows_line(lines[0].0), "sd-gather");
        assert_eq!(windows_line(lines[1].0), "ret=0 gle=0 n=all", "sd-gather-again: Windows'");
        assert!(lines[1].1 == "ret=0 gle=0 n=all" || lines[1].1 == "ret=-1 gle=10035 n=left", "sd-gather-again: {}", lines[1].1);
        let (got, bad) = p.drain(peer, total);
        assert_eq!((got, bad), (total, 0));
    }
}

/// FD_WRITE: not recorded while what the sends took is kept, recorded
/// once the peer has read it all after a send that would block, as on
/// Windows.
#[test]
fn fd_write_comes_once_the_peer_has_read_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        // (`fdw-big`: one send of 32 MB that took all; `fdw-blocked`: sends
        // of 1 MB until one would block.)
        for label in ["fdw-big", "fdw-blocked"] {
            let mut p = Probe::new(x64);
            let event = p.ws2("WSACreateEvent", &[]);
            let (s, peer) = p.pair();
            assert_eq!(p.ws2("WSAEventSelect", &[s, event, FD_WRITE]), 0);
            assert_eq!(format!("{:#x}", p.events(s, event)), windows(&format!("ev-{label}-start"), "events"));
            let mut total = 0;
            let (chunk, cap) = if label == "fdw-big" { (32 << 20, 1) } else { (1 << 20, 512) };
            let (_, _, gle) = if label == "fdw-big" { p.run(s, chunk, cap, &mut total) } else { p.fill(s, chunk, cap, &mut total) };
            assert_eq!(gle.to_string(), windows(&format!("sd-{label}-send"), "gle"), "{label}");
            std::thread::sleep(Duration::from_millis(30));
            p.poll();
            assert_eq!(format!("{:#x}", p.events(s, event)), windows(&format!("ev-{label}-full-enum"), "events"), "{label}");
            let (got, bad) = p.drain(peer, total);
            assert_eq!((got, bad), (total, 0));
            std::thread::sleep(Duration::from_millis(30));
            p.poll();
            assert_eq!(format!("{:#x}", p.events(s, event)), windows(&format!("ev-{label}-drained-enum"), "events"), "{label} x64={x64}");
            p.m.write_bytes(BUF, &pattern(total, 1000)).unwrap();
            assert_eq!(p.ret_gle("send", &[s, BUF, 1000, 0]).0.to_string(), windows(&format!("sd-{label}-after"), "ret"));
        }
    }
}

/// SO_SNDTIMEO: a blocking send with room takes all at once; the next
/// fails with WSAETIMEDOUT after the time-out, and its bytes still go.
#[test]
fn a_send_timed_out_still_sends_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (s, peer) = p.pair();
        p.m.write_u32(ARG, 300).unwrap();
        assert_eq!(p.ws2("setsockopt", &[s, 0xFFFF, 0x1005, ARG, 4]), 0);
        let size = 32usize << 20;
        p.m.write_bytes(BUF, &pattern(0, size)).unwrap();
        let (r, gle) = p.ret_gle("send", &[s, BUF, size as u32, 0]);
        let ret = if r as usize == size { "all" } else { "less" };
        assert_eq!(format!("ret={ret} gle={gle}"), format!("ret={} gle={}", windows("sd-sndtimeo", "ret"), windows("sd-sndtimeo", "gle")));
        p.m.write_bytes(BUF, &pattern(size as u64, 1)).unwrap();
        let started = Instant::now();
        let (r, gle) = p.ret_gle("send", &[s, BUF, 1, 0]);
        assert_eq!(format!("ret={r} gle={gle}"), format!("ret={} gle={}", windows("sd-sndtimeo-next", "ret"), windows("sd-sndtimeo-next", "gle")));
        assert!(started.elapsed() >= Duration::from_millis(290));
        let (got, bad) = p.drain(peer, size as u64 + 1);
        assert_eq!(format!("got={got} bad={bad}"), format!("got={} bad={}", windows("sd-sndtimeo-read", "got"), windows("sd-sndtimeo-read", "bad")));
    }
}

/// Overlapped WSASend of 32 MB, then of 1 MB: the first done in the call,
/// the second pending until the peer has read, then whole; of a
/// non-blocking socket both done in the call.
#[test]
fn an_overlapped_send_pends_behind_what_was_taken_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    const OV1: u32 = 0x6900;
    const OV2: u32 = 0x6980;
    const N1: u32 = 0x6a00;
    const N2: u32 = 0x6a04;
    for x64 in [false, true] {
        for label in ["sd-ov", "sd-ov-nb"] {
            let mut p = Probe::new(x64);
            let size = if x64 { 8 } else { 4 };
            let stride = 2 * size;
            let (s, peer) = p.pair();
            if label == "sd-ov-nb" {
                p.nonblocking(s);
            }
            let big = 32u32 << 20;
            p.m.write_bytes(BUF, &pattern(0, big as usize + (1 << 20))).unwrap();
            // Two WSABUFs: 32 MB, and the 1 MB after it.
            p.m.write_u32(WSABUFS, big).unwrap();
            p.m.write_ptr(WSABUFS + size, u64::from(BUF)).unwrap();
            p.m.write_u32(WSABUFS + stride, 1 << 20).unwrap();
            p.m.write_ptr(WSABUFS + stride + size, u64::from(BUF + big)).unwrap();
            for ov in [OV1, OV2] {
                p.m.write_bytes(ov, &[0; 32]).unwrap();
            }
            p.m.write_u32(N1, 0xdead).unwrap();
            p.m.write_u32(N2, 0xdead).unwrap();
            let (r1, g1) = p.ret_gle("WSASend", &[s, WSABUFS, 1, N1, 0, OV1, 0]);
            let (r2, g2) = p.ret_gle("WSASend", &[s, WSABUFS + stride, 1, N2, 0, OV2, 0]);
            let n = |p: &mut Probe, at: u32, all: u32| match p.m.read_u32(at).unwrap() {
                0xdead => "left",
                n if n == all => "all",
                _ => "other",
            };
            let (n1, n2) = (n(&mut p, N1, big), n(&mut p, N2, 1 << 20));
            assert_eq!(format!("{label} ret={r1} gle={g1} n={n1} ret2={r2} gle2={g2} n2={n2}"), WINDOWS.lines().find(|l| l.starts_with(&format!("{label} "))).unwrap(), "x64={x64}");
            std::thread::sleep(Duration::from_millis(50));
            p.poll();
            let internal2 = p.m.read_ptr(OV2).unwrap();
            assert_eq!(format!("{internal2:#x}"), windows(&format!("{label}-later"), "internal2"));
            let (got, bad) = p.drain(peer, u64::from(big) + (1 << 20));
            assert_eq!((got, bad), (u64::from(big) + (1 << 20), 0), "{label}");
            p.poll();
            for (ov, all) in [(OV1, big), (OV2, 1 << 20)] {
                assert_eq!(p.m.read_ptr(ov).unwrap(), 0, "{label}");
                assert_eq!(p.m.read_ptr(ov + size).unwrap(), u64::from(all), "{label}");
                assert_eq!(p.ws2("WSAGetOverlappedResult", &[s, ov, ARG, 0, NE]), 1);
                assert_eq!(p.m.read_u32(ARG).unwrap(), all);
            }
        }
    }
}

/// A shutdown and a close with bytes still kept: the peer gets them all,
/// then the end of the stream.
#[test]
fn what_was_taken_goes_before_a_shutdown_and_after_a_close() {
    if !outbound_sockets_permitted() {
        return;
    }
    for close in [false, true] {
        let mut p = Probe::new(true);
        let (s, peer) = p.pair();
        p.nonblocking(s);
        let mut total = 0;
        let (_, _, gle) = p.run(s, 1 << 20, 64, &mut total);
        assert_eq!(gle, WSAEWOULDBLOCK);
        assert!(super::super::stream_send::busy(&p.ctx));
        if close {
            assert_eq!(p.ws2("closesocket", &[s]), 0);
        } else {
            assert_eq!(p.ws2("shutdown", &[s, 1]), 0);
        }
        let (got, bad) = p.drain(peer.try_clone().unwrap(), total);
        assert_eq!((got, bad), (total, 0), "close={close}");
        // Then the end of the stream.
        let mut peer = peer;
        peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let started = Instant::now();
        let mut end = None;
        while end.is_none() && started.elapsed() < Duration::from_secs(5) {
            p.poll();
            peer.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            match peer.read(&mut [0; 16]) {
                Ok(n) => end = Some(n),
                Err(_) => {}
            }
        }
        assert_eq!(end, Some(0), "close={close}");
        assert!(!super::super::stream_send::busy(&p.ctx));
    }
}
