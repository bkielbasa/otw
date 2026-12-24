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
