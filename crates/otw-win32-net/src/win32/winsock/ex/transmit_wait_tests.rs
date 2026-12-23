//! A synchronous TransmitFile (#1646, #1576) against what `bind1246.c
//! tf1646` printed on Windows (`testdata/tf1646-windows.txt`, the 64-bit
//! Server 2025 run), in a 32-bit and a 64-bit process: the peer a guest
//! socket of the same process, read by another host thread, and a third
//! making calls meanwhile, each taking the process's lock for its call as
//! a program's threads do. Before #1646 the call wrote with the host
//! socket blocking inside the lock: neither could run, and the process
//! hung.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::tests::{outbound_sockets_permitted, P, ADDRESS};
use crate::kernel::lock::{BigLock, Hold};
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{call32, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/tf1646-windows.txt");
/// Round rd1618: what the socket and its peer do after the cancel (#1649).
const RD: &str = include_str!("../testdata/rd1618-windows.txt");
const FDS: u32 = 0x6D00;
const NE: u32 = 0x6E00;

const SIZE: usize = 32 << 20;
const PATH: u32 = 0x6C00;
const TB: u32 = 0x6800;
const HEAD: u32 = 0x6840;
const TAIL: u32 = 0x6848;
const ARG: u32 = 0x6B00;
const BUF: u32 = 0x10_0000;
const TF_DISCONNECT: u64 = 1;
const FIONBIO: u64 = 0x8004_667E;
const WSAEWOULDBLOCK: u32 = 10035;

/// The field `key` of Windows' last line `tf6-LABEL ...` that has it (the
/// probe prints a case's calls before it reads and again at its end).
fn windows(label: &str, key: &str) -> String {
    let prefix = format!("tf6-{label} ");
    let field = |line: &str| line.split(' ').find_map(|part| part.strip_prefix(&format!("{key}=")).map(str::to_owned));
    WINDOWS.lines().rev().filter(|line| line.starts_with(&prefix)).find_map(field).unwrap_or_else(|| panic!("{label} {key}"))
}

/// The probe's sd_byte: the file's byte at `pos`.
fn byte(pos: u64) -> u8 {
    (pos.wrapping_mul(131).wrapping_add((pos >> 9).wrapping_mul(7)).wrapping_add(pos >> 17)) as u8
}

/// The process's context for the other threads: they touch it only
/// holding its lock, as a program's threads do.
#[derive(Clone, Copy)]
struct Process(*const ApiContext);
unsafe impl Send for Process {}

/// Another thread of the process: its own stack (memory), each call made
/// holding the process's lock.
struct Thread {
    ctx: Process,
    lock: Arc<BigLock>,
    m: Sparse,
    x64: bool,
}

impl Thread {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        let _hold = Hold::new(&self.lock);
        // (The test's process outlives its threads: they are joined first.)
        let ctx = unsafe { &*self.ctx.0 };
        if self.x64 {
            let outcome = crate::win32::x64::call(ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap();
            outcome.wide.map_or(outcome.value, |wide| wide as u32)
        } else {
            call32(ctx, &mut self.m, dll, name, &args.iter().map(|&a| a as u32).collect::<Vec<_>>()) as u32
        }
    }

    fn ws2(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("ws2_32.dll", name, args)
    }

    /// recv of up to 64 KB: the bytes, Ok(empty) at the end, Err(None)
    /// for nothing there yet, Err(error) else.
    fn recv(&mut self, a: u32) -> Result<Vec<u8>, Option<u32>> {
        let _hold = Hold::new(&self.lock);
        let n = self.ws2("recv", &[u64::from(a), u64::from(BUF), 65536, 0]);
        if n == u32::MAX {
            let error = self.ws2("WSAGetLastError", &[]);
            return Err((error != WSAEWOULDBLOCK).then_some(error));
        }
        Ok(self.m.read_bytes(BUF, n as usize).unwrap())
    }
}

/// The process, its lock (held by the test's thread), a guest pair `s`
/// (to send on) and `a` (its peer, non-blocking), and the 32 MB file.
struct Case {
    p: P,
    lock: Arc<BigLock>,
    hold: Option<Hold>,
    s: u32,
    a: u32,
    f: u32,
    _drive: TestDir,
}

impl Case {
    fn new(x64: bool, name: &str) -> Self {
        let drive = TestDir::drive(&format!("tf1646-{name}-{x64}"));
        let data: Vec<u8> = (0..SIZE as u64).map(byte).collect();
        std::fs::write(drive.join("tf1646.bin"), &data).unwrap();
        let lock = BigLock::new();
        let hold = Some(Hold::new(&lock));
        let mut p = P::new(x64);
        let (l, address) = p.listener(0);
        let s = p.socket(1, 0);
        p.put_address(ADDRESS, address);
        assert_eq!(p.ws2("connect", &[u64::from(s), u64::from(ADDRESS), 16]), 0);
        let a = p.ws2("accept", &[u64::from(l), 0, 0]);
        assert_ne!(a, u32::MAX);
        p.m.write_u32(ARG, 1).unwrap();
        assert_eq!(p.ws2("ioctlsocket", &[u64::from(a), FIONBIO, u64::from(ARG)]), 0);
        p.m.write_bytes(PATH, b"C:\\tf1646.bin\0").unwrap();
        let f = p.k32("CreateFileA", &[u64::from(PATH), 0x8000_0000, 1, 0, 3, 0, 0]);
        assert_ne!(f, u32::MAX);
        p.m.write_bytes(HEAD, b"HEAD").unwrap();
        p.m.write_bytes(TAIL, b"TAIL").unwrap();
        Case { p, lock, hold, s, a, f, _drive: drive }
    }

    fn thread(&self) -> Thread {
        Thread { ctx: Process(&self.p.ctx), lock: self.lock.clone(), m: Sparse::new(self.p.ptr()), x64: self.p.x64 }
    }

    /// TRANSMIT_FILE_BUFFERS of "HEAD" and "TAIL" at TB.
    fn buffers(&mut self) -> u64 {
        let size = self.p.ptr();
        self.p.m.write_ptr(TB, u64::from(HEAD)).unwrap();
        self.p.m.write_u32(TB + size, 4).unwrap();
        self.p.m.write_ptr(TB + 2 * size, u64::from(TAIL)).unwrap();
        self.p.m.write_u32(TB + 3 * size, 4).unwrap();
        u64::from(TB)
    }

    /// TransmitFile(s, f, 0, 0, NULL, tb, flags): ret and gle.
    fn transmit(&mut self, tb: u64, flags: u64) -> (u32, u32) {
        let ret = self.p.ms("TransmitFile", &[u64::from(self.s), u64::from(self.f), 0, 0, 0, tb, flags]);
        (ret, if ret != 0 { 0 } else { self.p.ws2("WSAGetLastError", &[]) })
    }

    /// The process's lock given up by the test's thread (it waits for the
    /// others then).
    fn let_go(&mut self) {
        self.hold = None;
    }

    /// `name`'s ret and gle, holding the process's lock.
    fn ret_gle(&mut self, name: &str, args: &[u64]) -> String {
        let _hold = Hold::new(&self.lock);
        let r = self.p.ws2(name, args) as i32;
        let gle = if r < 0 { self.p.ws2("WSAGetLastError", &[]) } else { 0 };
        format!("ret={r} gle={gle}")
    }

    /// WSAPoll of `s` for POLLRDNORM | POLLWRNORM, no wait: its line.
    fn poll(&mut self, s: u32) -> String {
        let _hold = Hold::new(&self.lock);
        let size = self.p.ptr();
        self.p.m.write_ptr(FDS, u64::from(s)).unwrap();
        self.p.m.write_bytes(FDS + size, &0x0110u16.to_le_bytes()).unwrap();
        let r = self.p.ws2("WSAPoll", &[u64::from(FDS), 1, 0]);
        let revents = self.p.m.read_bytes(FDS + size + 2, 2).unwrap();
        format!("ret={r} gle=0 revents={:#x} waited=0", u16::from_le_bytes([revents[0], revents[1]]))
    }

    fn send_one(&mut self) -> String {
        let _hold = Hold::new(&self.lock);
        self.p.m.write_bytes(ARG, b"x").unwrap();
        let r = self.p.ws2("send", &[u64::from(self.s), u64::from(ARG), 1, 0]) as i32;
        let gle = if r < 0 { self.p.ws2("WSAGetLastError", &[]) } else { 0 };
        format!("ret={r} gle={gle}")
    }
}

/// A peer thread: reads `a` slowly from `after` on (a millisecond's pause
/// each MB) until the end, an error or `want` bytes; what it read, and
/// whether it saw the end.
fn reader(case: &Case, after: Duration, want: usize, began: Arc<AtomicBool>) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    let mut t = case.thread();
    let a = case.a;
    std::thread::spawn(move || {
        std::thread::sleep(after);
        began.store(true, Ordering::SeqCst);
        let (mut got, started) = (Vec::with_capacity(want), Instant::now());
        while got.len() < want && started.elapsed() < Duration::from_secs(60) {
            match t.recv(a) {
                Ok(bytes) if bytes.is_empty() => return (got, true),
                Ok(bytes) => {
                    let before = got.len() >> 20;
                    got.extend_from_slice(&bytes);
                    if got.len() >> 20 != before {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                Err(None) => std::thread::sleep(Duration::from_millis(1)),
                Err(Some(_)) => break,
            }
        }
        // (The end, if it follows.)
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            match t.recv(a) {
                Ok(bytes) if bytes.is_empty() => return (got, true),
                Ok(bytes) => got.extend_from_slice(&bytes),
                Err(None) => std::thread::sleep(Duration::from_millis(1)),
                Err(Some(_)) => break,
            }
        }
        (got, false)
    })
}

/// A third thread making calls (getsockname of `s`) until told to stop:
/// how many it made.
fn caller(case: &Case, stop: Arc<AtomicBool>, made: Arc<AtomicU32>) -> std::thread::JoinHandle<()> {
    let mut t = case.thread();
    let s = case.s;
    std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            t.m.write_u32(ARG + 0x40, 16).unwrap();
            assert_eq!(t.ws2("getsockname", &[u64::from(s), u64::from(ARG + 0x20), u64::from(ARG + 0x40)]), 0);
            made.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(2));
        }
    })
}

/// Head, 32 MB of file and tail with TF_DISCONNECT, to a peer of the same
/// process that reads slowly from 300 ms on, while a third thread makes
/// calls: TRUE once the peer has been reading, every byte in order, then
/// the end; a send after it WSAESHUTDOWN.
#[test]
fn a_synchronous_transmitfile_waits_for_a_peer_of_the_same_process_without_the_lock() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut case = Case::new(x64, "ht");
        let began = Arc::new(AtomicBool::new(false));
        let (stop, made) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let peer = reader(&case, Duration::from_millis(300), SIZE + 8, began.clone());
        let third = caller(&case, stop.clone(), made.clone());
        let tb = case.buffers();
        let started = Instant::now();
        let (ret, gle) = case.transmit(tb, TF_DISCONNECT);
        let late = began.load(Ordering::SeqCst);
        let calls = made.load(Ordering::SeqCst);
        assert_eq!(format!("ret={ret} gle={gle} when={}", if late { "late" } else { "early" }), format!("ret={} gle={} when={}", windows("ht-disc-call", "ret"), windows("ht-disc-call", "gle"), windows("ht-disc-call", "when")));
        // (The third thread made its calls all along: 2 ms apart.)
        assert!(calls as u128 >= started.elapsed().as_millis() / 20, "{calls} calls in {:?}", started.elapsed());
        case.let_go();
        stop.store(true, Ordering::SeqCst);
        third.join().unwrap();
        let (got, eof) = peer.join().unwrap();
        assert_eq!(got.len(), SIZE + 8, "x64={x64}");
        assert_eq!(&got[..4], windows("ht-disc-head", "text").as_bytes());
        assert!(got[4..SIZE + 4].iter().enumerate().all(|(i, &b)| b == byte(i as u64)), "the file in order");
        assert_eq!(&got[SIZE + 4..], windows("ht-disc-tail", "text").as_bytes());
        assert_eq!(u8::from(eof).to_string(), windows("ht-disc-read", "eof"));
        assert_eq!(case.send_one(), format!("ret={} gle={}", windows("ht-disc-send", "ret"), windows("ht-disc-send", "gle")));
    }
}

/// SO_SNDTIMEO 300 ms does not end it: the peer reads from 800 ms on, the
/// call is TRUE and all comes.
#[test]
fn a_synchronous_transmitfile_ignores_so_sndtimeo() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut case = Case::new(x64, "timeo");
        case.p.m.write_u32(ARG, 300).unwrap();
        assert_eq!(case.p.ws2("setsockopt", &[u64::from(case.s), 0xFFFF, 0x1005, u64::from(ARG), 4]), 0);
        let began = Arc::new(AtomicBool::new(false));
        let peer = reader(&case, Duration::from_millis(800), SIZE, began.clone());
        let (ret, gle) = case.transmit(0, 0);
        let when = if began.load(Ordering::SeqCst) { "late" } else { "early" };
        assert_eq!(format!("ret={ret} gle={gle} when={when}"), format!("ret={} gle={} when={}", windows("timeo-call", "ret"), windows("timeo-call", "gle"), windows("timeo-call", "when")));
        case.let_go();
        let (got, _) = peer.join().unwrap();
        assert_eq!(got.len(), SIZE);
        assert_eq!(case.send_one(), format!("ret={} gle={}", windows("timeo-send", "ret"), windows("timeo-send", "gle")));
    }
}

/// Another thread closes the socket, or CancelIoEx(s, NULL) of it, while
/// the call waits (the peer not reading): the call ends FALSE with
/// WSAEINTR; after the cancel the connection is reset (`after_the_cancel`).
#[test]
fn closesocket_and_cancelioex_end_a_synchronous_transmitfile_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        for label in ["close", "cancelex"] {
            let mut case = Case::new(x64, label);
            let mut t = case.thread();
            let s = case.s;
            let other = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                if label == "close" {
                    let r = t.ws2("closesocket", &[u64::from(s)]);
                    format!("ret={r} gle=0")
                } else {
                    let r = t.call("KERNEL32.dll", "CancelIoEx", &[u64::from(s), 0]);
                    format!("ret={r} gle=0")
                }
            });
            let (ret, gle) = case.transmit(0, 0);
            assert_eq!(format!("ret={ret} gle={gle}"), format!("ret={} gle={}", windows(&format!("{label}-call"), "ret"), windows(&format!("{label}-call"), "gle")), "{label} x64={x64}");
            case.let_go();
            let said = other.join().unwrap();
            let what = if label == "close" { "close" } else { "cancelex" };
            assert_eq!(said, format!("ret={} gle={}", windows(&format!("{label}-{what}"), "ret"), windows(&format!("{label}-{what}"), "gle")), "{label}");
            if label == "cancelex" {
                assert_eq!(case.send_one(), format!("ret={} gle={}", windows("cancelex-send", "ret"), windows("cancelex-send", "gle")));
                after_the_cancel(&mut case);
            }
        }
    }
}

/// What Windows printed for `label` in round rd1618.
fn rd(label: &str) -> &'static str {
    RD.lines().find(|line| line.split(' ').next() == Some(label)).unwrap_or_else(|| panic!("{label}"))
}

/// `bind1246.c rd1618`'s `rd_cancelled` after the cancel (#1649): every
/// send and recv of `s` WSAECONNABORTED, WSAPoll POLLHUP|POLLERR|POLLWRNORM,
/// getpeername and shutdown 0, FD_WRITE and FD_CLOSE (WSAECONNABORTED)
/// recorded; the peer reset (its recv WSAECONNRESET); closesocket 0.
fn after_the_cancel(case: &mut Case) {
    let (s, a) = (u64::from(case.s), u64::from(case.a));
    assert_eq!(format!("ev-rd-cancel-send2 {}", case.send_one()), rd("ev-rd-cancel-send2"));
    let line = format!("ev-rd-cancel-recv {}", case.ret_gle("recv", &[s, u64::from(BUF), 64, 0]));
    assert_eq!(line, rd("ev-rd-cancel-recv"));
    assert_eq!(format!("ev-rd-cancel-poll {}", case.poll(case.s)), rd("ev-rd-cancel-poll"));
    case.p.m.write_u32(ARG + 0x40, 16).unwrap();
    let line = format!("ev-rd-cancel-peername {}", case.ret_gle("getpeername", &[s, u64::from(ARG + 0x20), u64::from(ARG + 0x40)]));
    assert_eq!(line, rd("ev-rd-cancel-peername"));
    assert_eq!(format!("ev-rd-cancel-shutdown {}", case.ret_gle("shutdown", &[s, 1])), rd("ev-rd-cancel-shutdown"));
    assert_eq!(format!("ev-rd-cancel-send3 {}", case.send_one()), rd("ev-rd-cancel-send3"));
    {
        let _hold = Hold::new(&case.lock);
        let ev = case.p.ws2("WSACreateEvent", &[]);
        assert_eq!(case.p.ws2("WSAEventSelect", &[s, u64::from(ev), 0x23]), 0);
        case.p.m.write_bytes(NE, &[0xcc; 44]).unwrap();
        assert_eq!(case.p.ws2("WSAEnumNetworkEvents", &[s, u64::from(ev), u64::from(NE)]), 0);
        let events = case.p.m.read_u32(NE).unwrap();
        let errs = format!("1:{},5:{}", case.p.m.read_u32(NE + 8).unwrap(), case.p.m.read_u32(NE + 24).unwrap());
        let windows = rd("ev-rd-cancel-enum");
        assert!(windows.contains(&format!("events={events:#x} errs={errs} ")), "{windows}: events={events:#x} errs={errs}");
        case.p.ws2("WSAEventSelect", &[s, 0, 0]);
    }
    // The peer: reset once its loopback has carried the RST.
    let started = Instant::now();
    while !case.poll(case.a).contains("revents=0x13") {
        assert!(started.elapsed() < Duration::from_secs(5), "the peer's reset");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(format!("ev-rd-cancel-peer-poll {}", case.poll(case.a)), rd("ev-rd-cancel-peer-poll"));
    let read = case.ret_gle("recv", &[a, u64::from(BUF), 256, 0]).replace("ret=", "").replace(" gle=", ":");
    assert_eq!(format!("ev-rd-cancel-peer reads={read}"), rd("ev-rd-cancel-peer"));
    assert_eq!(format!("ev-rd-cancel-close {}", case.ret_gle("closesocket", &[s])), rd("ev-rd-cancel-close"));
}
