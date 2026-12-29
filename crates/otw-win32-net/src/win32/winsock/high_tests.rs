//! A 64-bit program's sockets with their OVERLAPPEDs, WSABUF arrays,
//! buffers, counts, flags and names above 4 GiB (#1979): the 64-bit MSYS2
//! runtime's heap is at 0x8_0000_0000, whose low half is 0. Each is read
//! and written at its whole address, the OVERLAPPED a completion packet,
//! WSAGetOverlappedResult and CancelIoEx name is the whole one, a 64-bit
//! WSABUF is 16 bytes (the length, padding, the pointer), and nothing of
//! the calls is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Write};
use std::net::{SocketAddrV4, TcpListener, UdpSocket};

use super::tests::outbound_sockets_permitted;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// The program's heap above 4 GiB, its first OVERLAPPED at its start (a
/// low half of 0).
const H: u64 = 0x8_0000_0000;
const OV: u64 = H;
const OV2: u64 = H + 0x40;
const OV3: u64 = H + 0x80;
const NAME: u64 = H + 0x100;
const GUID: u64 = H + 0x200;
const OUT: u64 = H + 0x220;
const RETURNED: u64 = H + 0x230;
const WSABUF: u64 = H + 0x300;
const TEXT: u64 = H + 0x400;
const N: u64 = H + 0x500;
const FLAGS: u64 = H + 0x510;
const PACKET: u64 = H + 0x600;
const FROM: u64 = H + 0x680;
const FROM_LENGTH: u64 = H + 0x6A0;
const MSG: u64 = H + 0x700;
const BUF: u64 = H + 0x800;
/// The fd_sets and the timeval of a select.
const READ_SET: u64 = H + 0x900;
const WRITE_SET: u64 = H + 0xA00;
const TIMEVAL: u64 = H + 0xB00;
/// A WSAPoll's WSAPOLLFD (what is not the calls' subject stays low).
const POLLFD: u64 = 0x2_0800;
/// What is not the calls' subject stays low, above the first 64 KiB.
const WSADATA: u64 = 0x2_0000;
const LOW_NAME: u64 = 0x2_0400;
const LOW_LENGTH: u64 = 0x2_0420;
const THUNKS: u32 = 0x7F00_0000;
const SOCKET_ERROR: u64 = 0xFFFF_FFFF;
const ROUTINE: u64 = 0x0040_1100;
/// ConnectEx's GUID (WSAID_CONNECTEX) as it is in memory.
const CONNECTEX: [u8; 16] = [0xb9, 0x07, 0xa2, 0x25, 0xf3, 0xdd, 0x60, 0x46, 0x8e, 0xe9, 0x76, 0xe5, 0x8c, 0x74, 0x06, 0x3e];

struct P {
    ctx: ApiContext,
    m: High,
}

impl P {
    fn new() -> Self {
        let mut ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), THUNKS)].into_iter().collect());
        let mut p = Self { ctx, m: High::new() };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, WSADATA]), 0);
        p
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let outcome = crate::win32::x64::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// (Its int answers' low half: SOCKET_ERROR is 0xFFFFFFFF.)
    fn ws2(&mut self, name: &str, args: &[u64]) -> u64 {
        u64::from(self.call("ws2_32.dll", name, args) as u32)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("KERNEL32.dll", name, args)
    }

    fn error(&mut self) -> u64 {
        self.ws2("WSAGetLastError", &[])
    }

    fn put(&mut self, at: u64, bytes: &[u8]) {
        self.m.write_bytes_at(at, bytes).unwrap();
    }

    fn u32_at(&mut self, at: u64) -> u32 {
        self.m.read_u32_at(at).unwrap()
    }

    fn u64_at(&mut self, at: u64) -> u64 {
        self.m.read_u64_at(at).unwrap()
    }

    /// A 64-bit WSABUF at `at`: the length, 4 bytes of padding, the pointer.
    fn wsabuf(&mut self, at: u64, length: u32, buffer: u64) {
        self.put(at, &length.to_le_bytes());
        self.put(at + 4, &[0xEE; 4]);
        self.put(at + 8, &buffer.to_le_bytes());
    }

    /// An OVERLAPPED at `at`, no event.
    fn overlapped(&mut self, at: u64) {
        self.put(at, &[0; 32]);
    }

    fn sockaddr(&mut self, at: u64, address: SocketAddrV4) {
        let mut bytes = vec![2, 0];
        bytes.extend(address.port().to_be_bytes());
        bytes.extend(address.ip().octets());
        bytes.extend([0; 8]);
        self.put(at, &bytes);
    }

    fn read_sockaddr(&mut self, at: u64) -> SocketAddrV4 {
        let b = self.m.read_bytes_at(at, 8).unwrap();
        SocketAddrV4::new([b[4], b[5], b[6], b[7]].into(), u16::from_be_bytes([b[2], b[3]]))
    }

    /// A socket (WSA_FLAG_OVERLAPPED) of `kind` (1 stream, 2 datagram).
    fn socket(&mut self, kind: u64) -> u64 {
        let s = self.ws2("WSASocketA", &[2, kind, if kind == 1 { 6 } else { 17 }, 0, 0, 1]);
        assert_ne!(s as u32, u32::MAX);
        s
    }

    /// `s` bound to 127.0.0.1 (its name low): the address it got.
    fn bind(&mut self, s: u64) -> SocketAddrV4 {
        self.sockaddr(LOW_NAME, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
        assert_eq!(self.ws2("bind", &[s, LOW_NAME, 16]), 0);
        self.m.write_u32_at(LOW_LENGTH, 16).unwrap();
        assert_eq!(self.ws2("getsockname", &[s, LOW_NAME, LOW_LENGTH]), 0);
        self.read_sockaddr(LOW_NAME)
    }

    /// An fd_set at `at` holding `sockets` (64-bit: the count, padding,
    /// the SOCKETs).
    fn fd_set(&mut self, at: u64, sockets: &[u64]) {
        self.put(at, &(sockets.len() as u32).to_le_bytes());
        for (i, socket) in sockets.iter().enumerate() {
            self.put(at + 8 + 8 * i as u64, &socket.to_le_bytes());
        }
    }

    /// The sockets of the fd_set at `at`.
    fn fd_set_sockets(&mut self, at: u64) -> Vec<u64> {
        let count = u64::from(self.u32_at(at));
        (0..count).map(|i| self.u64_at(at + 8 + 8 * i)).collect()
    }

    /// Wait (WSAPoll, a deadline of 5 s) until `s` has something to read.
    fn readable(&mut self, s: u64) {
        self.put(POLLFD, &s.to_le_bytes());
        self.put(POLLFD + 8, &[0, 1, 0, 0]);
        assert_eq!(self.ws2("WSAPoll", &[POLLFD, 1, 5000]), 1);
    }

    /// The text (a C string) at `at`.
    fn cstr(&mut self, at: u64) -> String {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(&mut self.m, at)).into_owned()
    }

    /// The text of `s` as UTF-16 with its end, at `at`.
    fn put_wide(&mut self, at: u64, s: &str) {
        let units: Vec<u8> = format!("{s}\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.put(at, &units);
    }

    /// The UTF-16 text at `at`.
    fn wide(&mut self, at: u64) -> String {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut self.m, at))
    }

    /// The low 64 KiB written to.
    fn written_low(&self) -> Vec<u32> {
        (0..0x1_0000u32).filter(|a| self.m.low.memory.0.contains_key(a)).take(4).collect()
    }
}

#[test]
fn a_stream_sockets_overlapped_io_above_4_gib_is_whole() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = match listener.local_addr().unwrap() {
        std::net::SocketAddr::V4(to) => to,
        _ => unreachable!(),
    };
    // connect(s, name above 4 GiB, 16).
    let s = p.socket(1);
    p.sockaddr(NAME, to);
    assert_eq!(p.ws2("connect", &[s, NAME, 16]), 0);
    let (mut peer, _) = listener.accept().unwrap();
    let port = p.k32("CreateIoCompletionPort", &[u64::MAX, 0, 0, 0]);
    assert_eq!(p.k32("CreateIoCompletionPort", &[s, port, 0x77, 0]), port);

    // WSAIoctl(SIO_GET_EXTENSION_FUNCTION_POINTER): the GUID, the pointer
    // and the count above 4 GiB.
    p.put(GUID, &CONNECTEX);
    p.put(OUT, &[0xAA; 8]);
    assert_eq!(p.ws2("WSAIoctl", &[s, 0xC800_0006, GUID, 16, OUT, 8, RETURNED, 0, 0]), 0);
    assert!(p.u64_at(OUT) >> 32 == 0 && p.u64_at(OUT) as u32 >= THUNKS, "ConnectEx's pointer, all 8 bytes: {:#x}", p.u64_at(OUT));
    assert_eq!(p.u32_at(RETURNED), 8);
    // FIONBIO through WSAIoctl: its input above 4 GiB (1: non-blocking),
    // then blocking again.
    p.put(BUF, &1u32.to_le_bytes());
    assert_eq!(p.ws2("WSAIoctl", &[s, 0x8004_667E, BUF, 4, 0, 0, RETURNED, 0, 0]), 0);
    assert_eq!(p.u32_at(RETURNED), 0);
    assert_eq!(p.ws2("recv", &[s, LOW_NAME, 4, 0]), SOCKET_ERROR);
    assert_eq!(p.error(), 10035, "WSAEWOULDBLOCK: the input was read whole");
    p.put(BUF, &0u32.to_le_bytes());
    assert_eq!(p.ws2("WSAIoctl", &[s, 0x8004_667E, BUF, 4, 0, 0, RETURNED, 0, 0]), 0);

    // WSASend of a WSABUF above 4 GiB, the OVERLAPPED's low half 0: done
    // in the call, the count and the OVERLAPPED written there, the packet
    // naming it whole.
    p.put(TEXT, b"hello");
    p.wsabuf(WSABUF, 5, TEXT);
    p.overlapped(OV);
    assert_eq!(p.ws2("WSASend", &[s, WSABUF, 1, N, 0, OV, 0]), 0);
    assert_eq!(p.u32_at(N), 5);
    assert_eq!((p.u64_at(OV), p.u64_at(OV + 8)), (0, 5), "Internal, InternalHigh");
    let mut got = [0; 5];
    peer.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"hello");
    assert_eq!(p.k32("GetQueuedCompletionStatus", &[port, PACKET, PACKET + 8, PACKET + 16, 1000]), 1);
    assert_eq!((p.u32_at(PACKET), p.u64_at(PACKET + 8), p.u64_at(PACKET + 16)), (5, 0x77, OV), "the packet's OVERLAPPED whole");

    // WSARecv with nothing there pends; the data that comes ends it in
    // the buffer above 4 GiB, its packet the whole OVERLAPPED, then
    // WSAGetOverlappedResult's count and flags there too.
    p.wsabuf(WSABUF, 64, BUF);
    p.put(FLAGS, &[0; 4]);
    p.overlapped(OV2);
    assert_eq!(p.ws2("WSARecv", &[s, WSABUF, 1, N, FLAGS, OV2, 0]), SOCKET_ERROR);
    assert_eq!(p.error(), 997, "WSA_IO_PENDING");
    assert_eq!(p.k32("CancelIoEx", &[s, OV3]), 0, "no I/O under OV3");
    peer.write_all(b"world").unwrap();
    assert_eq!(p.k32("GetQueuedCompletionStatus", &[port, PACKET, PACKET + 8, PACKET + 16, 5000]), 1);
    assert_eq!((p.u32_at(PACKET), p.u64_at(PACKET + 16)), (5, OV2));
    assert_eq!(p.m.read_bytes_at(BUF, 5).unwrap(), b"world");
    p.put(N + 8, &[0xAA; 8]);
    assert_eq!(p.ws2("WSAGetOverlappedResult", &[s, OV2, N + 8, 0, N + 12]), 1);
    assert_eq!((p.u32_at(N + 8), p.u32_at(N + 12)), (5, 0), "the count and the flags");

    // One more that pends, cancelled by its whole OVERLAPPED.
    p.overlapped(OV3);
    assert_eq!(p.ws2("WSARecv", &[s, WSABUF, 1, N, FLAGS, OV3, 0]), SOCKET_ERROR);
    assert_eq!(p.k32("CancelIoEx", &[s, OV3]), 1);
    assert_eq!(p.k32("GetQueuedCompletionStatus", &[port, PACKET, PACKET + 8, PACKET + 16, 1000]), 0);
    assert_eq!(p.u64_at(PACKET + 16), OV3);
    assert_eq!(p.ws2("WSAGetOverlappedResult", &[s, OV3, N + 8, 0, N + 12]), 0);
    assert_eq!(p.error(), 995, "WSA_OPERATION_ABORTED");

    assert_eq!(p.ws2("closesocket", &[s]), 0);
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

#[test]
fn a_datagram_sockets_receives_sends_and_routine_above_4_gib_are_whole() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let host = UdpSocket::bind("127.0.0.1:0").unwrap();
    let host_address = match host.local_addr().unwrap() {
        std::net::SocketAddr::V4(at) => at,
        _ => unreachable!(),
    };
    let u = p.socket(2);
    let address = p.bind(u);

    // WSARecvFrom with nothing there pends; the datagram ends it, its
    // bytes, sender and the sender's length above 4 GiB.
    p.wsabuf(WSABUF, 64, BUF);
    p.put(FLAGS, &[0; 4]);
    p.m.write_u32_at(FROM_LENGTH, 16).unwrap();
    p.overlapped(OV);
    assert_eq!(p.ws2("WSARecvFrom", &[u, WSABUF, 1, N, FLAGS, FROM, FROM_LENGTH, OV, 0]), SOCKET_ERROR);
    assert_eq!(p.error(), 997);
    host.send_to(b"ping", address).unwrap();
    assert_eq!(p.ws2("WSAGetOverlappedResult", &[u, OV, N, 1, FLAGS]), 1);
    assert_eq!(p.u32_at(N), 4);
    assert_eq!(p.m.read_bytes_at(BUF, 4).unwrap(), b"ping");
    assert_eq!((p.read_sockaddr(FROM), p.u32_at(FROM_LENGTH)), (host_address, 16));
    assert_eq!(p.u64_at(OV + 8), 4, "InternalHigh");

    // WSASendTo of a WSABUF, a destination and a count above 4 GiB.
    p.put(TEXT, b"pong");
    p.wsabuf(WSABUF, 4, TEXT);
    p.sockaddr(NAME, host_address);
    p.overlapped(OV2);
    assert_eq!(p.ws2("WSASendTo", &[u, WSABUF, 1, N, 0, NAME, 16, OV2, 0]), 0);
    assert_eq!(p.u32_at(N), 4);
    let mut got = [0; 16];
    let (n, _) = host.recv_from(&mut got).unwrap();
    assert_eq!(&got[..n], b"pong");

    // WSARecvFrom without an OVERLAPPED: its buffer, sender and count
    // above 4 GiB all the same.
    host.send_to(b"sync", address).unwrap();
    p.wsabuf(WSABUF, 64, BUF + 0x40);
    p.put(FROM, &[0; 16]);
    assert_eq!(p.ws2("WSARecvFrom", &[u, WSABUF, 1, N, FLAGS, FROM, FROM_LENGTH, 0, 0]), 0);
    assert_eq!(p.u32_at(N), 4);
    assert_eq!(p.m.read_bytes_at(BUF + 0x40, 4).unwrap(), b"sync");
    assert_eq!(p.read_sockaddr(FROM), host_address);

    // WSARecvMsg of a WSAMSG above 4 GiB (name, its length, the WSABUFs,
    // their count, no control data, the flags).
    host.send_to(b"msg!", address).unwrap();
    p.wsabuf(WSABUF, 64, BUF + 0x80);
    p.put(MSG, &[0; 56]);
    p.put(MSG, &FROM.to_le_bytes());
    p.put(MSG + 8, &16u32.to_le_bytes());
    p.put(MSG + 16, &WSABUF.to_le_bytes());
    p.put(MSG + 24, &1u32.to_le_bytes());
    p.put(MSG + 48, &[0xAA; 4]);
    p.overlapped(OV3);
    let ret = p.ws2("WSARecvMsg", &[u, MSG, N, OV3, 0]);
    if ret == SOCKET_ERROR {
        assert_eq!(p.error(), 997);
    }
    assert_eq!(p.ws2("WSAGetOverlappedResult", &[u, OV3, N, 1, FLAGS]), 1);
    assert_eq!(p.u32_at(N), 4);
    assert_eq!(p.m.read_bytes_at(BUF + 0x80, 4).unwrap(), b"msg!");
    assert_eq!((p.u32_at(MSG + 8), p.u32_at(MSG + 48)), (16, 0), "the name's length and the flags");

    // WSASendTo with a completion routine: queued with the whole
    // OVERLAPPED, run by an alertable wait.
    p.wsabuf(WSABUF, 4, TEXT);
    p.overlapped(OV2);
    assert_eq!(p.ws2("WSASendTo", &[u, WSABUF, 1, N, 0, NAME, 16, OV2, ROUTINE]), SOCKET_ERROR);
    assert_eq!(p.error(), 997);
    let _ = host.recv_from(&mut got).unwrap();
    p.m.take_calls();
    crate::win32::io_routines::look(&p.ctx, &mut p.m);
    assert_eq!(p.k32("SleepEx", &[100, 1]) as u32, 0xC0, "WAIT_IO_COMPLETION");
    let routines: Vec<(u64, Vec<u64>)> = p.m.take_calls().into_iter().filter(|(at, _)| *at == ROUTINE).collect();
    assert_eq!(routines.len(), 1, "{routines:x?}");
    assert_eq!(&routines[0].1[..3], &[0, 4, OV2], "the routine's error, bytes and whole OVERLAPPED");

    assert_eq!(p.ws2("closesocket", &[u]), 0);
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

#[test]
fn the_extension_functions_take_their_buffers_and_overlappeds_above_4_gib_whole() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    // AcceptEx on a listener: its buffer and OVERLAPPED above 4 GiB.
    let l = p.socket(1);
    let address = p.bind(l);
    assert_eq!(p.ws2("listen", &[l, 8]), 0);
    let a = p.socket(1);
    p.put(BUF, &[0xAA; 64]);
    p.overlapped(OV);
    assert_eq!(p.call("mswsock.dll", "AcceptEx", &[l, a, BUF, 0, 32, 32, N, OV]), 0);
    assert_eq!(p.error(), 997);
    let mut client = std::net::TcpStream::connect(address).unwrap();
    assert_eq!(p.ws2("WSAGetOverlappedResult", &[l, OV, N, 1, FLAGS]), 1);
    // GetAcceptExSockaddrs: the pointers it gives are into the buffer
    // above 4 GiB, its outs there too.
    p.put(OUT, &[0xAA; 32]);
    p.call("mswsock.dll", "GetAcceptExSockaddrs", &[BUF, 0, 32, 32, OUT, OUT + 8, OUT + 16, OUT + 24]);
    assert_eq!((p.u64_at(OUT), p.u32_at(OUT + 8)), (BUF, 16), "the local address and its length");
    assert_eq!((p.u64_at(OUT + 16), p.u32_at(OUT + 24)), (BUF + 32, 16));
    let local = p.read_sockaddr(BUF);
    assert_eq!(local.port(), address.port());

    // TransmitFile with no file: its TRANSMIT_FILE_BUFFERS, head and tail
    // above 4 GiB.
    p.put(TEXT, b"head");
    p.put(TEXT + 0x10, b"tail");
    p.put(NAME, &TEXT.to_le_bytes());
    p.put(NAME + 8, &4u64.to_le_bytes());
    p.put(NAME + 16, &(TEXT + 0x10).to_le_bytes());
    p.put(NAME + 24, &4u64.to_le_bytes());
    p.overlapped(OV2);
    assert_eq!(p.call("mswsock.dll", "TransmitFile", &[a, 0, 0, 0, OV2, NAME, 0]), 0);
    assert_eq!(p.error(), 997);
    assert_eq!(p.ws2("WSAGetOverlappedResult", &[a, OV2, N, 1, FLAGS]), 1);
    assert_eq!(p.u32_at(N), 8);
    let mut got = [0; 8];
    client.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"headtail");
    // DisconnectEx(socket, OVERLAPPED above 4 GiB).
    p.overlapped(OV3);
    assert_eq!(p.call("mswsock.dll", "DisconnectEx", &[a, OV3, 0, 0]), 0);
    assert_eq!(p.ws2("WSAGetOverlappedResult", &[a, OV3, N, 1, FLAGS]), 1);

    // ConnectEx of a bound socket: the name, the data, the count and the
    // OVERLAPPED above 4 GiB.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = match listener.local_addr().unwrap() {
        std::net::SocketAddr::V4(to) => to,
        _ => unreachable!(),
    };
    let c = p.socket(1);
    p.bind(c);
    p.sockaddr(NAME, to);
    p.put(TEXT, b"hi");
    p.overlapped(OV);
    assert_eq!(p.call("mswsock.dll", "ConnectEx", &[c, NAME, 16, TEXT, 2, N, OV]), 0);
    assert_eq!(p.error(), 997);
    let (mut peer, _) = listener.accept().unwrap();
    assert_eq!(p.ws2("WSAGetOverlappedResult", &[c, OV, N, 1, FLAGS]), 1);
    assert_eq!(p.u32_at(N), 2);
    let mut got = [0; 2];
    peer.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"hi");

    for s in [l, a, c] {
        p.ws2("closesocket", &[s]);
    }
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// WSAConnect (#2246): its name and its callee data's WSABUF.
#[test]
fn wsa_connect_takes_its_name_and_callee_data_above_4_gib_whole() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let std::net::SocketAddr::V4(address) = listener.local_addr().unwrap() else { panic!("IPv4") };
    p.sockaddr(NAME, address);
    p.wsabuf(WSABUF, 16, TEXT);
    let s = p.socket(1);
    assert_eq!(p.ws2("WSAConnect", &[s, NAME, 16, 0, WSABUF, 0, 0]), 0);
    let _ = listener.accept().unwrap();
    assert_eq!(p.u32_at(WSABUF), 0, "no callee data on TCP");
    p.ws2("closesocket", &[s]);
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// bind, getsockname, getsockopt, setsockopt, accept, getpeername, send,
/// recv and select of a stream socket, every name, value, length, buffer
/// and fd_set above 4 GiB (#2021).
#[test]
fn the_plain_stream_calls_take_their_places_above_4_gib_whole() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let l = p.socket(1);
    // bind(NAME above 4 GiB), then getsockname(FROM, FROM_LENGTH).
    p.sockaddr(NAME, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    assert_eq!(p.ws2("bind", &[l, NAME, 16]), 0);
    p.put(FROM_LENGTH, &16u32.to_le_bytes());
    assert_eq!(p.ws2("getsockname", &[l, FROM, FROM_LENGTH]), 0);
    let address = p.read_sockaddr(FROM);
    assert_eq!((*address.ip(), p.u32_at(FROM_LENGTH)), ([127, 0, 0, 1].into(), 16));
    assert_ne!(address.port(), 0, "the port the host gave");
    // setsockopt / getsockopt: the value's and the length's places.
    p.put(BUF, &1u32.to_le_bytes());
    assert_eq!(p.ws2("setsockopt", &[l, 0xFFFF, 4, BUF, 4]), 0, "SO_REUSEADDR");
    p.put(OUT, &[0xAA; 8]);
    p.put(RETURNED, &4u32.to_le_bytes());
    assert_eq!(p.ws2("getsockopt", &[l, 0xFFFF, 4, OUT, RETURNED]), 0);
    assert_eq!((p.u32_at(OUT), p.u32_at(RETURNED)), (1, 4), "SO_REUSEADDR: the value, its length");
    p.put(BUF, &[1, 0, 5, 0]);
    assert_eq!(p.ws2("setsockopt", &[l, 0xFFFF, 0x80, BUF, 4]), 0, "SO_LINGER");
    assert_eq!(p.ws2("getsockopt", &[l, 0xFFFF, 0x80, OUT, RETURNED]), 0);
    assert_eq!(p.u32_at(OUT), 0x0005_0001, "SO_LINGER: on, 5 s");
    p.put(BUF, &50u32.to_le_bytes());
    assert_eq!(p.ws2("setsockopt", &[l, 0xFFFF, 0x1006, BUF, 4]), 0, "SO_RCVTIMEO");
    assert_eq!(p.ws2("getsockopt", &[l, 0xFFFF, 0x1006, OUT, RETURNED]), 0);
    assert_eq!(p.u32_at(OUT), 50);
    assert_eq!(p.ws2("getsockopt", &[l, 0xFFFF, 0x1008, OUT, RETURNED]), 0);
    assert_eq!(p.u32_at(OUT), 1, "SO_TYPE: SOCK_STREAM");

    // accept(FROM, FROM_LENGTH) and getpeername.
    assert_eq!(p.ws2("listen", &[l, 4]), 0);
    let mut client = std::net::TcpStream::connect(address).unwrap();
    let from = client.local_addr().unwrap();
    p.put(FROM, &[0xEE; 16]);
    p.put(FROM_LENGTH, &16u32.to_le_bytes());
    let c = p.ws2("accept", &[l, FROM, FROM_LENGTH]);
    assert_ne!(c as u32, u32::MAX, "accepted, error {}", p.error());
    assert_eq!((std::net::SocketAddr::V4(p.read_sockaddr(FROM)), p.u32_at(FROM_LENGTH)), (from, 16));
    p.put(FROM, &[0xEE; 16]);
    assert_eq!(p.ws2("getpeername", &[c, FROM, FROM_LENGTH]), 0);
    assert_eq!(std::net::SocketAddr::V4(p.read_sockaddr(FROM)), from);

    // recv and send: buffers above 4 GiB.
    client.write_all(b"ping").unwrap();
    p.readable(c);
    p.put(BUF, &[0xAA; 16]);
    assert_eq!(p.ws2("recv", &[c, BUF, 16, 0]), 4);
    assert_eq!(p.m.read_bytes_at(BUF, 4).unwrap(), b"ping");
    p.put(TEXT, b"pong!");
    assert_eq!(p.ws2("send", &[c, TEXT, 5, 0]), 5);
    let mut got = [0; 5];
    client.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"pong!");

    // select: the sets and the timeout above 4 GiB (a timeout of 0: no
    // clock is read).
    client.write_all(b"x").unwrap();
    p.readable(c);
    p.fd_set(READ_SET, &[c]);
    p.fd_set(WRITE_SET, &[c]);
    p.put(TIMEVAL, &[0; 8]);
    assert_eq!(p.ws2("select", &[0, READ_SET, WRITE_SET, 0, TIMEVAL]), 2, "readable and writable");
    assert_eq!((p.fd_set_sockets(READ_SET), p.fd_set_sockets(WRITE_SET)), (vec![c], vec![c]));
    assert_eq!(p.ws2("__WSAFDIsSet", &[c, READ_SET]), 1);
    assert_eq!(p.ws2("__WSAFDIsSet", &[c + 4, READ_SET]), 0);
    assert_eq!(p.ws2("recv", &[c, BUF, 16, 0]), 1);
    p.fd_set(READ_SET, &[c]);
    assert_eq!(p.ws2("select", &[0, READ_SET, 0, 0, TIMEVAL]), 0, "nothing to read");
    assert_eq!(p.fd_set_sockets(READ_SET), Vec::<u64>::new(), "the set emptied above 4 GiB");

    for s in [c, l] {
        p.ws2("closesocket", &[s]);
    }
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// GetAddrInfoExW with every pointer above 4 GiB and the OVERLAPPED's low
/// half 0: the name, the hints, the result and the handle out, the
/// OVERLAPPED's status and event, and GetAddrInfoExOverlappedResult
/// (#2024).
#[test]
fn getaddrinfoex_with_an_overlapped_above_4_gib_is_whole() {
    let mut p = P::new();
    let event = p.k32("CreateEventW", &[0, 1, 0, 0]);
    let text: Vec<u8> = "localhost\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    p.put(NAME, &text);
    // The hints: ADDRINFOEX, 72 bytes in a 64-bit process (AF_INET,
    // SOCK_STREAM).
    p.put(BUF, &[0; 72]);
    p.put(BUF + 4, &2u32.to_le_bytes());
    p.put(BUF + 8, &1u32.to_le_bytes());
    p.overlapped(OV);
    p.put(OV + 24, &event.to_le_bytes());
    p.put(OUT, &[0xAA; 8]);
    p.put(RETURNED, &[0xAA; 8]);
    assert_eq!(p.ws2("GetAddrInfoExW", &[NAME, 0, 0, 0, BUF, OUT, 0, OV, 0, RETURNED]), 997, "WSA_IO_PENDING");
    assert_ne!(p.u64_at(RETURNED), 0xAAAA_AAAA_AAAA_AAAA, "the handle");
    assert_ne!(p.u64_at(RETURNED), 0);
    assert_eq!((p.u64_at(OV), p.u64_at(OV + 8)), (0, 0), "Internal (the lookup's error), InternalHigh");
    assert_eq!(p.k32("WaitForSingleObject", &[event, 0]), 0, "the event of the whole OVERLAPPED set");
    // The chain: its first entry's sockaddr is 127.0.0.1.
    let first = p.u64_at(OUT);
    assert_ne!(first, 0);
    let addr = p.u64_at(first + 32);
    assert_eq!(p.read_sockaddr(addr).ip().octets(), [127, 0, 0, 1]);
    // GetAddrInfoExOverlappedResult: Internal as it is.
    p.put(OV, &0x1234u64.to_le_bytes());
    assert_eq!(p.ws2("GetAddrInfoExOverlappedResult", &[OV]), 0x1234);
    assert_eq!(p.ws2("FreeAddrInfoExW", &[first]), 0);
    // An address as text answers in the call, the status left as it was
    // set (WSAEINPROGRESS), no handle.
    let numeric: Vec<u8> = "127.0.0.1\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    p.put(NAME, &numeric);
    p.put(OV, &[0; 32]);
    p.put(OV + 24, &[0; 8]);
    assert_eq!(p.ws2("GetAddrInfoExW", &[NAME, 0, 0, 0, BUF, OUT, 0, OV, 0x40_1100, 0]), 0, "an address, a routine");
    assert_eq!(p.u64_at(OV), 10036, "WSAEINPROGRESS written at the whole OVERLAPPED");
}

/// getaddrinfo, GetAddrInfoW, freeaddrinfo, getnameinfo and GetNameInfoW
/// with the names, the hints, the result's place and the buffers above 4
/// GiB (#2055), and the ADDRINFO chain in its 64-bit layout: 48 bytes,
/// ai_addrlen a size_t at 16, ai_canonname at 24, ai_addr at 32, ai_next
/// at 40.
#[test]
fn the_lookups_take_their_places_above_4_gib_whole() {
    let mut p = P::new();
    // The hints (AF_INET, SOCK_STREAM, IPPROTO_TCP), the service "80".
    p.put(BUF, &[0; 48]);
    p.put(BUF + 4, &2u32.to_le_bytes());
    p.put(BUF + 8, &1u32.to_le_bytes());
    p.put(BUF + 12, &6u32.to_le_bytes());
    p.put(NAME, b"localhost\0");
    p.put(TEXT, b"80\0");
    p.put(OUT, &[0xAA; 8]);
    assert_eq!(p.ws2("getaddrinfo", &[NAME, TEXT, BUF, OUT]), 0);
    let first = p.u64_at(OUT);
    assert!(first != 0 && first != 0xAAAA_AAAA_AAAA_AAAA, "the chain's head, all 8 bytes: {first:#x}");
    let check_chain = |p: &mut P, first: u64| {
        let (mut info, mut seen) = (first, 0);
        while info != 0 {
            assert_eq!((p.u32_at(info + 4), p.u32_at(info + 8), p.u32_at(info + 12)), (2, 1, 6), "family, type, protocol");
            assert_eq!(p.u64_at(info + 16), 16, "ai_addrlen, a size_t");
            assert_eq!(p.u64_at(info + 24), 0, "ai_canonname");
            let addr = p.u64_at(info + 32);
            assert_ne!(addr, 0, "ai_addr");
            assert_eq!(p.read_sockaddr(addr), SocketAddrV4::new([127, 0, 0, 1].into(), 80));
            info = p.u64_at(info + 40);
            seen += 1;
        }
        assert!(seen >= 1);
    };
    check_chain(&mut p, first);
    assert_eq!(p.ws2("freeaddrinfo", &[first]), 0);

    // GetAddrInfoW, its names in UTF-16 above 4 GiB.
    p.put_wide(NAME, "localhost");
    p.put_wide(TEXT, "80");
    p.put(OUT, &[0xAA; 8]);
    assert_eq!(p.ws2("GetAddrInfoW", &[NAME, TEXT, BUF, OUT]), 0);
    let first = p.u64_at(OUT);
    check_chain(&mut p, first);
    assert_eq!(p.ws2("FreeAddrInfoW", &[first]), 0);
    // No hints and no service: port 0, the socket type 0.
    p.put(OUT, &[0xAA; 8]);
    assert_eq!(p.ws2("GetAddrInfoW", &[NAME, 0, 0, OUT]), 0);
    let first = p.u64_at(OUT);
    let addr = p.u64_at(first + 32);
    assert_eq!((p.u32_at(first + 8), p.read_sockaddr(addr).port()), (0, 0));
    assert_eq!(p.ws2("FreeAddrInfoW", &[first]), 0);

    // getnameinfo: the address at NAME, the host and the service into
    // buffers above 4 GiB (NI_NUMERICHOST | NI_NUMERICSERV).
    p.sockaddr(NAME, SocketAddrV4::new([127, 0, 0, 1].into(), 80));
    p.put(BUF, &[0xEE; 64]);
    p.put(TEXT, &[0xEE; 16]);
    assert_eq!(p.ws2("getnameinfo", &[NAME, 16, BUF, 64, TEXT, 16, 0x2 | 0x8]), 0);
    assert_eq!((p.cstr(BUF), p.cstr(TEXT)), ("127.0.0.1".to_owned(), "80".to_owned()));
    p.put(BUF, &[0xEE; 64]);
    assert_eq!(p.ws2("GetNameInfoW", &[NAME, 16, BUF, 32, 0, 0, 0x2]), 0);
    assert_eq!(p.wide(BUF), "127.0.0.1");
    p.put(BUF, &[0xEE; 64]);
    p.put(TEXT, &[0xEE; 16]);
    assert_eq!(p.ws2("getnameinfo", &[NAME, 16, BUF, 64, TEXT, 16, 0x2]), 0);
    assert_eq!(p.cstr(TEXT), "http", "the service's name");
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// getaddrinfo's and GetAddrInfoW's name at the heap's start (a low half
/// of 0) is a name, not NULL (#2123): looked up without the process's
/// lock, as a name anywhere else is (#90).
#[test]
fn a_name_whose_low_half_is_0_is_looked_up_without_the_lock() {
    let mut p = P::new();
    for (call, wide) in [("getaddrinfo", false), ("GetAddrInfoW", true)] {
        if wide {
            p.put_wide(H, "localhost");
        } else {
            p.put(H, b"localhost\0");
        }
        p.put(OUT, &[0xAA; 8]);
        let _ = crate::win32::slow::take_released();
        let (_hold, _scope) = crate::win32::slow::testing::enter(&p.ctx, call);
        assert_eq!(p.ws2(call, &[H, 0, 0, OUT]), 0, "{call}");
        assert_eq!(crate::win32::slow::take_released(), [true], "{call}: asked without the lock");
        let first = p.u64_at(OUT);
        assert!(first != 0 && first != 0xAAAA_AAAA_AAAA_AAAA, "{call}: the chain's head {first:#x}");
    }
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// The HOSTENT (and PROTOENT, SERVENT) family with the names, addresses and
/// buffers above 4 GiB (#2055), the structures in their 64-bit layouts:
/// HOSTENT h_name 0, h_aliases 8, h_addrtype 16, h_length 18, h_addr_list
/// 24; PROTOENT p_proto at 16; SERVENT s_proto at 16 and s_port at 24.
#[test]
fn the_hostent_family_takes_its_places_above_4_gib_whole() {
    let mut p = P::new();
    // A HOSTENT at `at`: the name, the type and length, the addresses.
    let hostent = |p: &mut P, at: u64, name: &str| {
        let name_at = p.u64_at(at);
        assert_eq!(p.cstr(name_at), name, "h_name");
        let aliases = p.u64_at(at + 8);
        assert_eq!(p.u64_at(aliases), 0, "an empty list of aliases, 8 bytes");
        assert_eq!((p.m.read_u16_at(at + 16).unwrap(), p.m.read_u16_at(at + 18).unwrap()), (2, 4), "h_addrtype, h_length");
        let list = p.u64_at(at + 24);
        let first = p.u64_at(list);
        assert_eq!(p.m.read_bytes_at(first, 4).unwrap(), [127, 0, 0, 1]);
        assert_eq!(p.u64_at(list + 8), 0, "the list's end, 8 bytes");
    };
    p.put(NAME, b"localhost\0");
    let at = p.ws2("gethostbyname", &[NAME]);
    assert_ne!(at, 0);
    hostent(&mut p, at, "localhost");
    p.put(BUF, &[127, 0, 0, 1]);
    let at = p.ws2("gethostbyaddr", &[BUF, 4, 2]);
    assert_ne!(at, 0);
    hostent(&mut p, at, "127.0.0.1");

    // WSAAsyncGetHostByName and ...ByAddr: the HOSTENT in the program's
    // buffer, its pointers into the buffer, whole.
    let buffer = H + 0xC00;
    p.put(buffer, &[0xEE; 1024]);
    assert_eq!(p.ws2("WSAAsyncGetHostByName", &[0, 0, NAME, buffer, 1024]), 1);
    assert_eq!(p.u64_at(buffer), buffer + 32, "h_name follows the 32-byte HOSTENT");
    hostent(&mut p, buffer, "localhost");
    let list = p.u64_at(buffer + 24);
    for pointer in [p.u64_at(buffer + 8), list, p.u64_at(list)] {
        assert!((buffer..buffer + 1024).contains(&pointer), "inside the buffer: {pointer:#x}");
    }
    p.put(buffer, &[0xEE; 1024]);
    assert_eq!(p.ws2("WSAAsyncGetHostByAddr", &[0, 0, BUF, 4, 2, buffer, 1024]), 1);
    hostent(&mut p, buffer, "127.0.0.1");
    assert_eq!(p.ws2("WSAAsyncGetHostByName", &[0, 0, NAME, buffer, 40]), 0, "no room");

    // getprotobyname: PROTOENT (p_name, p_aliases, p_proto).
    p.put(NAME, b"tcp\0");
    let at = p.ws2("getprotobyname", &[NAME]);
    assert_ne!(at, 0);
    let name_at = p.u64_at(at);
    assert_eq!((p.cstr(name_at), p.m.read_u16_at(at + 16).unwrap()), ("tcp".to_owned(), 6));
    // getservbyname("http", "tcp") and getservbyport(80, "tcp"): SERVENT
    // (s_name, s_aliases, s_proto, s_port in network order).
    p.put(NAME, b"http\0");
    p.put(TEXT, b"tcp\0");
    for at in [p.ws2("getservbyname", &[NAME, TEXT]), p.ws2("getservbyport", &[0x5000, TEXT])] {
        assert_ne!(at, 0);
        let (name_at, proto_at) = (p.u64_at(at), p.u64_at(at + 16));
        assert_eq!((p.cstr(name_at), p.cstr(proto_at)), ("http".to_owned(), "tcp".to_owned()));
        assert_eq!(p.m.read_bytes_at(at + 24, 2).unwrap(), 80u16.to_be_bytes(), "s_port");
    }
    // gethostname into a buffer above 4 GiB; inet_addr of a name above 4 GiB.
    p.put(BUF, &[0xEE; 64]);
    assert_eq!(p.ws2("gethostname", &[BUF, 64]), 0);
    let host = p.cstr(BUF);
    assert_eq!(host, crate::win32::netcfg::host_name());
    p.put(NAME, b"127.0.0.1\0");
    assert_eq!(p.ws2("inet_addr", &[NAME]), 0x0100_007F);
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// WSAPoll's WSAPOLLFD array, WSAEventSelect's event, WSAWaitForMultipleEvents'
/// array and WSAEnumNetworkEvents' out above 4 GiB (#2055). A 64-bit
/// WSAPOLLFD is 16 bytes: the 8-byte SOCKET, events at 8, revents at 10.
#[test]
fn the_polls_and_events_take_their_places_above_4_gib_whole() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let (a, b) = (p.socket(2), p.socket(2));
    let (address_b, _) = (p.bind(b), p.bind(a));
    let (fds, events, network) = (H + 0xD00, H + 0xE00, H + 0xF00);
    // WSAEventSelect(b, event, FD_READ), the event's handle in an array.
    let event = p.call("ws2_32.dll", "WSACreateEvent", &[]);
    assert_ne!(event, 0);
    assert_eq!(p.ws2("WSAEventSelect", &[b, event, 1]), 0);
    p.put(events, &event.to_le_bytes());
    assert_eq!(p.ws2("WSAWaitForMultipleEvents", &[1, events, 0, 0, 0]), 258, "WSA_WAIT_TIMEOUT: nothing yet");
    p.sockaddr(NAME, address_b);
    p.put(TEXT, b"hello");
    assert_eq!(p.ws2("sendto", &[a, TEXT, 5, 0, NAME, 16]), 5);
    // (The datagram's arrival is the host's: WSAPoll waits for it.)
    p.put(fds, &[0xEE; 32]);
    p.put(fds, &b.to_le_bytes());
    p.put(fds + 8, &[0, 1, 0xEE, 0xEE]); // POLLRDNORM
    p.put(fds + 16, &a.to_le_bytes());
    p.put(fds + 24, &[0x10, 0, 0xEE, 0xEE]); // POLLWRNORM
    assert_eq!(p.ws2("WSAPoll", &[fds, 2, 5000]), 2);
    assert_eq!(p.m.read_u16_at(fds + 10).unwrap(), 0x0100, "b's revents: POLLRDNORM");
    assert_eq!(p.m.read_u16_at(fds + 26).unwrap(), 0x0010, "a's revents: POLLWRNORM");
    assert_eq!(p.m.read_bytes_at(fds + 12, 4).unwrap(), [0xEE; 4], "the padding is left");
    // The event is set (WSA_WAIT_EVENT_0), the events as FD_READ with no error.
    assert_eq!(p.ws2("WSAWaitForMultipleEvents", &[1, events, 0, 5000, 0]), 0);
    p.put(network, &[0xEE; 44]);
    assert_eq!(p.ws2("WSAEnumNetworkEvents", &[b, event, network]), 0);
    assert_eq!((p.u32_at(network), p.u32_at(network + 4)), (1, 0), "lNetworkEvents FD_READ, iErrorCode[FD_READ_BIT]");
    assert_eq!(p.u32_at(network + 8), 0xEEEE_EEEE, "the other codes are left");
    assert_eq!(p.ws2("WSAWaitForMultipleEvents", &[1, events, 0, 0, 0]), 258, "the event is reset");
    assert_eq!(p.ws2("WSACloseEvent", &[event]), 1);
    for s in [a, b] {
        p.ws2("closesocket", &[s]);
    }
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// The address text calls and WSAStartup with every place above 4 GiB
/// (#2055), and a 64-bit WSADATA in its layout: iMaxSockets at 4,
/// iMaxUdpDg at 6, lpVendorInfo at 8, szDescription at 16, szSystemStatus at
/// 273, 408 bytes.
#[test]
fn the_address_text_calls_take_their_places_above_4_gib_whole() {
    let mut p = P::new();
    let data = H + 0x1000;
    p.put(data, &[0xEE; 416]);
    assert_eq!(p.ws2("WSAStartup", &[0x0202, data]), 0);
    assert_eq!((p.m.read_u16_at(data).unwrap(), p.m.read_u16_at(data + 2).unwrap()), (0x0202, 0x0202));
    assert_eq!((p.m.read_u16_at(data + 4).unwrap(), p.m.read_u16_at(data + 6).unwrap()), (256, 8192), "iMaxSockets, iMaxUdpDg");
    assert_eq!(p.u64_at(data + 8), 0, "lpVendorInfo");
    assert_eq!((p.cstr(data + 16), p.cstr(data + 273)), ("WinSock 1.1".to_owned(), "Running".to_owned()));
    assert_eq!(p.m.read_bytes_at(data + 408, 8).unwrap(), [0xEE; 8], "nothing past the 408 bytes");

    // inet_ntop and InetNtopW give the buffer back whole.
    p.put(BUF, &[10, 1, 2, 3]);
    assert_eq!(p.call("ws2_32.dll", "inet_ntop", &[2, BUF, TEXT, 46]), TEXT);
    assert_eq!(p.cstr(TEXT), "10.1.2.3");
    let mut v6 = [0u8; 16];
    v6[15] = 1;
    p.put(BUF, &v6);
    assert_eq!(p.call("ws2_32.dll", "InetNtopW", &[23, BUF, TEXT, 46]), TEXT);
    assert_eq!(p.wide(TEXT), "::1");
    // inet_pton and InetPtonW (3 arguments: a 32-bit caller's stack is
    // cleaned by the count).
    assert_eq!((crate::win32::ws2::arg_count("inet_pton"), crate::win32::ws2::arg_count("InetPtonW")), (Some(3), Some(3)));
    p.put(NAME, b"192.168.1.9\0");
    p.put(BUF, &[0xEE; 16]);
    assert_eq!(p.ws2("inet_pton", &[2, NAME, BUF]), 1);
    assert_eq!(p.m.read_bytes_at(BUF, 5).unwrap(), [192, 168, 1, 9, 0xEE]);
    p.put_wide(NAME, "fe80::1");
    p.put(BUF, &[0xEE; 17]);
    assert_eq!(p.ws2("InetPtonW", &[23, NAME, BUF]), 1);
    let mut want = [0u8; 16];
    want[0] = 0xfe;
    want[1] = 0x80;
    want[15] = 1;
    assert_eq!(p.m.read_bytes_at(BUF, 16).unwrap(), want);
    assert_eq!(p.m.read_bytes_at(BUF + 16, 1).unwrap(), [0xEE]);

    // WSAStringToAddressA and W, WSAAddressToStringA and W.
    p.put(FROM_LENGTH, &16u32.to_le_bytes());
    p.put(NAME, b"1.2.3.4:80\0");
    assert_eq!(p.ws2("WSAStringToAddressA", &[NAME, 2, 0, FROM, FROM_LENGTH]), 0);
    assert_eq!(p.read_sockaddr(FROM), SocketAddrV4::new([1, 2, 3, 4].into(), 80));
    p.put_wide(NAME, "5.6.7.8:81");
    assert_eq!(p.ws2("WSAStringToAddressW", &[NAME, 2, 0, FROM + 0x20, FROM_LENGTH]), 0);
    assert_eq!(p.read_sockaddr(FROM + 0x20), SocketAddrV4::new([5, 6, 7, 8].into(), 81));
    p.put(N, &64u32.to_le_bytes());
    assert_eq!(p.ws2("WSAAddressToStringA", &[FROM, 16, 0, TEXT, N]), 0);
    assert_eq!((p.cstr(TEXT), p.u32_at(N)), ("1.2.3.4:80".to_owned(), 11));
    p.put(N, &64u32.to_le_bytes());
    assert_eq!(p.ws2("WSAAddressToStringW", &[FROM + 0x20, 16, 0, TEXT, N]), 0);
    assert_eq!((p.wide(TEXT), p.u32_at(N)), ("5.6.7.8:81".to_owned(), 11));

    // WSAHtonl and WSAHtons write their result above 4 GiB.
    if outbound_sockets_permitted() {
        let s = p.socket(1);
        p.put(BUF, &[0xEE; 8]);
        assert_eq!(p.ws2("WSAHtonl", &[s, 0x0102_0304, BUF]), 0);
        assert_eq!(p.m.read_bytes_at(BUF, 5).unwrap(), [1, 2, 3, 4, 0xEE]);
        assert_eq!(p.ws2("WSAHtons", &[s, 0x1234, BUF]), 0);
        assert_eq!(p.m.read_bytes_at(BUF, 3).unwrap(), [0x12, 0x34, 3]);
        p.ws2("closesocket", &[s]);
    }
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// sendto and recvfrom of datagram sockets, the name, its length and the
/// buffers above 4 GiB (#2021).
#[test]
fn the_plain_datagram_calls_take_their_places_above_4_gib_whole() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let (a, b) = (p.socket(2), p.socket(2));
    let (address_b, address_a) = (p.bind(b), p.bind(a));
    p.sockaddr(NAME, address_b);
    p.put(TEXT, b"hello");
    assert_eq!(p.ws2("sendto", &[a, TEXT, 5, 0, NAME, 16]), 5);
    p.readable(b);
    p.put(FROM, &[0xEE; 16]);
    p.put(FROM_LENGTH, &16u32.to_le_bytes());
    p.put(BUF, &[0xAA; 16]);
    assert_eq!(p.ws2("recvfrom", &[b, BUF, 64, 0, FROM, FROM_LENGTH]), 5);
    assert_eq!(p.m.read_bytes_at(BUF, 5).unwrap(), b"hello");
    assert_eq!((p.read_sockaddr(FROM), p.u32_at(FROM_LENGTH)), (address_a, 16), "the sender's name and its length");
    for s in [a, b] {
        p.ws2("closesocket", &[s]);
    }
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// A socket's information calls with their IO_STATUS_BLOCKs, buffers and
/// outs above 4 GiB (#2084), each at an address whose low half is 0 in
/// turn (which was NULL: refused): NtQueryInformationFile's mode,
/// NtSetInformationFile's priority read back, NtFlushBuffersFile's block
/// zeroed (a socket with overlapped I/O), GetFileInformationByHandleEx's
/// alignment, SetFileInformationByHandle's priority, and NtQueryObject's
/// name, its UNICODE_STRING's buffer pointer whole.
#[test]
fn a_sockets_information_calls_take_their_places_above_4_gib_whole() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let s = p.socket(1);
    let io = H + 0x1_0000;
    let nt = |p: &mut P, name: &str, args: &[u64]| p.call("ntdll.dll", name, args) as u32;
    // (KERNEL32's and NtQueryObject through the calls' table, as
    // `file_info_tests` and `file_object` tests make them.)
    let table = |p: &mut P, dll: &str, name: &str, args: &[u64]| {
        let import = ImportName::ByName(name.into());
        let outcome = crate::kernel::syscall::SystemCalls::call(&p.ctx, &mut p.m, dll, &import, &Args::new(args.to_vec(), true), 0).unwrap();
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let k32 = |p: &mut P, name: &str, args: &[u64]| table(p, "KERNEL32.dll", name, args);
    // FileModeInformation (16): 0 for a socket with overlapped I/O.
    p.put(H, &[0xEE; 8]);
    p.put(io, &[0xEE; 16]);
    assert_eq!(nt(&mut p, "NtQueryInformationFile", &[s, io, H, 4, 16]), 0);
    assert_eq!((p.u32_at(H), p.u64_at(io), p.u64_at(io + 8)), (0, 0, 4));
    // FileIoPriorityHintInformation (43): set to 1, read back.
    p.put(H, &1u32.to_le_bytes());
    assert_eq!(nt(&mut p, "NtSetInformationFile", &[s, io, H, 4, 43]), 0);
    p.put(BUF, &[0xEE; 4]);
    assert_eq!(nt(&mut p, "NtQueryInformationFile", &[s, H, BUF, 4, 43]), 0);
    assert_eq!((p.u32_at(BUF), p.u64_at(H + 8)), (1, 4));
    p.put(H, &[0xEE; 16]);
    assert_eq!(nt(&mut p, "NtFlushBuffersFile", &[s, H]), 0xC000_0002);
    assert_eq!((p.u64_at(H), p.u64_at(H + 8)), (0, 0));
    // FileAlignmentInfo (17): FILE_BYTE_ALIGNMENT; FileIoPriorityHintInfo
    // (12) set to 3.
    p.put(H, &[0xEE; 4]);
    assert_eq!(k32(&mut p, "GetFileInformationByHandleEx", &[s, 17, H, 4]), 1);
    assert_eq!(p.u32_at(H), 0);
    p.put(H, &3u32.to_le_bytes());
    assert_eq!(k32(&mut p, "SetFileInformationByHandle", &[s, 12, H, 4]), 1);
    assert_eq!(nt(&mut p, "NtQueryInformationFile", &[s, io, BUF, 4, 43]), 0);
    assert_eq!(p.u32_at(BUF), 3);
    // ObjectNameInformation (1): `\Device\Afd`, its text after the
    // 16-byte UNICODE_STRING.
    let returned = H + 0x2_0000;
    assert_eq!(table(&mut p, "ntdll.dll", "NtQueryObject", &[s, 1, H, 0x100, returned]), 0);
    assert_eq!(p.u32_at(returned), 16 + 2 * 12);
    assert_eq!(p.u64_at(H + 8), H + 16);
    assert_eq!(p.wide(H + 16), "\\Device\\Afd");
    // GetHandleInformation: HANDLE_FLAG_INHERIT at the out's whole
    // address (it was written at the low half, 0, #2028).
    p.put(H, &[0xEE; 4]);
    assert_eq!(k32(&mut p, "GetHandleInformation", &[s, H]), 1);
    assert_eq!(p.u32_at(H), 1);
    // DuplicateHandle in the process: the copy at its out's whole address
    // (it was written at the low half, Round 19 of #2028).
    let copy_at = H + 0x3000;
    p.put(copy_at, &[0xEE; 8]);
    assert_eq!(k32(&mut p, "DuplicateHandle", &[u64::MAX, s, u64::MAX, copy_at, 0, 0, 2]), 1);
    let copy = p.u64_at(copy_at);
    assert!(copy != 0 && copy != 0xEEEE_EEEE_EEEE_EEEE && copy != s, "the copy: {copy:x}");
    assert_eq!(k32(&mut p, "CloseHandle", &[copy]), 1);
    p.ws2("closesocket", &[s]);
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}

/// getsockopt(SO_CONNECT_TIME) with its value and length above 4 GiB
/// (#2375): its handler is given the call's whole list, and wrote both at
/// their low halves. A socket not connected says 0xFFFFFFFF seconds, in
/// 4 bytes, where the program said.
#[test]
fn the_connect_time_is_written_above_4_gib() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let s = p.socket(1);
    p.put(N, &[0xAA; 8]);
    p.put(FLAGS, &8u32.to_le_bytes());
    // (SOL_SOCKET, SO_CONNECT_TIME.)
    assert_eq!(p.ws2("getsockopt", &[s, 0xFFFF, 0x700C, N, FLAGS]), 0);
    assert_eq!((p.u32_at(N), p.u32_at(N + 4), p.u32_at(FLAGS)), (u32::MAX, 0xAAAA_AAAA, 4));
    p.ws2("closesocket", &[s]);
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the call in the low 64 KiB");
}

/// The rarer calls' structures above 4 GiB (#2265): WSAAccept's address
/// and length, WSAConnectByNameA's texts and buffers, the service calls'
/// SERVENT, the name spaces, WSAProviderConfigChange's handle and
/// OVERLAPPED, SO_BSP_STATE's CSADDR_INFO and the pointers in it.
#[test]
fn the_rarer_calls_read_and_write_above_4_gib() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new();
    let listener = p.socket(1);
    let at = p.bind(listener);
    assert_eq!(p.ws2("listen", &[listener, 5]), 0);

    // (node, service, &local length, local, &remote length, remote.)
    let s = p.socket(1);
    p.put(NAME, b"127.0.0.1\0");
    p.put(TEXT, format!("{}\0", at.port()).as_bytes());
    p.put(N, &16u32.to_le_bytes());
    p.put(FLAGS, &16u32.to_le_bytes());
    assert_eq!(p.ws2("WSAConnectByNameA", &[s, NAME, TEXT, N, FROM, FLAGS, PACKET, 0, 0]), 1);
    assert_eq!(p.read_sockaddr(PACKET), at);
    assert_eq!(p.read_sockaddr(FROM), SocketAddrV4::new([127, 0, 0, 1].into(), 0));

    p.put(BUF, &[0xEE; 72]);
    p.put(FLAGS, &72u32.to_le_bytes());
    assert_eq!(p.ws2("getsockopt", &[s, 0xFFFF, 0x1009, BUF, FLAGS]), 0);
    assert_eq!((p.u64_at(BUF), p.u64_at(BUF + 16)), (BUF + 40, BUF + 56));
    assert_eq!(p.read_sockaddr(BUF + 56), at);

    // (address, &length, condition, its value.)
    p.put(FROM_LENGTH, &16u32.to_le_bytes());
    p.put(FROM, &[0; 16]);
    let accepted = p.ws2("WSAAccept", &[listener, FROM, FROM_LENGTH, 0, 0]);
    assert_ne!(accepted, SOCKET_ERROR);
    assert_eq!(p.read_sockaddr(FROM).ip().octets(), [127, 0, 0, 1]);

    p.put(NAME, b"http\0");
    p.put(TEXT, b"tcp\0");
    assert_ne!(p.ws2("WSAAsyncGetServByName", &[0, 0, NAME, TEXT, BUF, 256]), 0);
    assert_eq!((p.u64_at(BUF), p.u64_at(BUF + 8)), (BUF + 56, BUF + 32));
    p.put(BUF, &[0xEE; 64]);
    assert_ne!(p.ws2("WSAAsyncGetServByPort", &[0, 0, u64::from(80u16.to_be()), TEXT, BUF, 256]), 0);
    assert_eq!(p.u64_at(BUF + 16), BUF + 61, "s_proto");

    for name in ["WSAEnumNameSpaceProvidersA", "WSAEnumNameSpaceProvidersW"] {
        p.put(N, &256u32.to_le_bytes());
        assert_eq!(p.ws2(name, &[N, BUF]), 2);
        assert_eq!(p.u64_at(BUF + 32), BUF + 80, "the first name");
    }

    p.put(OUT, &[0; 8]);
    p.overlapped(OV);
    assert_eq!(p.ws2("WSAProviderConfigChange", &[OUT, 0, 0]), 0);
    assert_eq!(p.ws2("WSAProviderConfigChange", &[OUT, OV, 0]), SOCKET_ERROR);
    assert_eq!((p.error(), p.u64_at(OV)), (997, 0x103));
    let handle = p.u64_at(OUT);
    // (KERNEL32's through the calls' table.)
    let close = ImportName::ByName("CloseHandle".into());
    let closed = crate::kernel::syscall::SystemCalls::call(&p.ctx, &mut p.m, "KERNEL32.dll", &close, &Args::new(vec![handle], true), 0);
    assert!(closed.is_some());
    assert_eq!(p.u64_at(OV), 0xC000_014B);

    // WSASendDisconnect's data is not read, wherever it is.
    p.wsabuf(WSABUF, 3, TEXT);
    assert_eq!(p.ws2("WSASendDisconnect", &[s, WSABUF]), 0);
    assert_eq!(p.ws2("WSARecvDisconnect", &[s, WSABUF]), 0);
    for s in [s, accepted, listener] {
        p.ws2("closesocket", &[s]);
    }
    assert_eq!(p.written_low(), Vec::<u32>::new(), "nothing of the calls in the low 64 KiB");
}
