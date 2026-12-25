//! A 64-bit program's AF_UNIX sockets (#2175) whose SOCKADDR_UNs,
//! lengths, buffers, WSABUFs, counts, flags, options, outs, fd_sets and
//! WSAPOLLFDs are above 4 GiB with a low half of 0 (the 64-bit MSYS2
//! runtime's heap): each read and written at its whole address, nothing
//! of the calls written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::High;
use crate::win32::{kobj, ApiContext, GuestMemory, GuestMemoryAt, ImportName};

const H: u64 = 0x8_0000_0000;
const ADDR: u64 = H;
const PEER: u64 = H + 0x100;
const LEN: u64 = H + 0x200;
const TEXT: u64 = H + 0x300;
const BUF: u64 = H + 0x400;
const WSABUF: u64 = H + 0x500;
const COUNT: u64 = H + 0x540;
const FLAGS: u64 = H + 0x548;
const OUT: u64 = H + 0x600;
const OUT_LEN: u64 = H + 0x608;
const NE: u64 = H + 0x700;
const READ_SET: u64 = H + 0x800;
const WRITE_SET: u64 = H + 0xA80;
const TIMEVAL: u64 = H + 0xD00;
const POLLFD: u64 = H + 0xD80;
/// What is not the calls' subject stays low, above the first 64 KiB.
const WSADATA: u64 = 0x2_0000;

struct P {
    ctx: ApiContext,
    m: High,
}

impl P {
    fn new() -> Self {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.pid = pid;
        }
        let mut p = Self { ctx, m: High::new() };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, WSADATA]), 0);
        p
    }

    /// (Its int answers' low half: SOCKET_ERROR is 0xFFFFFFFF.)
    fn ws2(&mut self, name: &str, args: &[u64]) -> u32 {
        let import = ImportName::ByName(name.into());
        SystemCalls::call(&self.ctx, &mut self.m, "WS2_32.dll", &import, &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn error(&mut self) -> u32 {
        self.ws2("WSAGetLastError", &[])
    }

    fn put(&mut self, at: u64, bytes: &[u8]) {
        self.m.write_bytes_at(at, bytes).unwrap();
    }

    fn u32_at(&mut self, at: u64) -> u32 {
        self.m.read_u32_at(at).unwrap()
    }

    fn name(&mut self, at: u64, path: &[u8]) {
        let mut bytes = vec![1, 0];
        bytes.extend_from_slice(path);
        bytes.resize(110, 0);
        self.put(at, &bytes);
    }

    fn socket(&mut self) -> u64 {
        let s = self.ws2("socket", &[1, 1, 0]);
        assert_ne!(s, u32::MAX);
        u64::from(s)
    }

    fn low_half_untouched(&self) {
        let written: Vec<u32> = (0..0x1_0000u32).filter(|a| self.m.low.memory.0.contains_key(a)).take(4).collect();
        assert!(written.is_empty(), "written at the low halves: {written:x?}");
    }
}

#[test]
fn a_64_bit_programs_af_unix_calls_take_their_places_above_4_gib_whole() {
    let _drive = TestDir::drive("afunix2175-high");
    let mut p = P::new();
    // bind, listen, connect: the names above 4 GiB.
    let l = p.socket();
    p.name(ADDR, b"srv-high");
    assert_eq!(p.ws2("bind", &[l, ADDR, 110]), 0);
    assert_eq!(p.ws2("listen", &[l, 5]), 0);
    let c = p.socket();
    assert_eq!(p.ws2("connect", &[c, ADDR, 110]), 0);
    // accept's name and length.
    p.put(PEER, &[0xCC; 110]);
    p.put(LEN, &110u32.to_le_bytes());
    let a = p.ws2("accept", &[l, PEER, LEN]);
    assert_ne!(a, u32::MAX);
    let a = u64::from(a);
    assert_eq!(p.u32_at(LEN), 110);
    assert_eq!(p.m.read_bytes_at(PEER, 110).unwrap(), [vec![1, 0], vec![0; 108]].concat());
    // getsockname and getpeername.
    p.put(LEN, &110u32.to_le_bytes());
    assert_eq!(p.ws2("getsockname", &[a, PEER, LEN]), 0);
    assert_eq!((p.u32_at(LEN), p.m.read_bytes_at(PEER + 2, 9).unwrap()), (11, b"srv-high\0".to_vec()));
    p.put(LEN, &110u32.to_le_bytes());
    assert_eq!(p.ws2("getpeername", &[c, PEER, LEN]), 0);
    assert_eq!((p.u32_at(LEN), p.m.read_bytes_at(PEER + 2, 8).unwrap()), (110, b"srv-high".to_vec()));
    // send, and WSARecv of a 16-byte WSABUF, its count and flags.
    p.put(TEXT, b"high");
    assert_eq!(p.ws2("send", &[c, TEXT, 4, 0]), 4);
    p.put(WSABUF, &64u32.to_le_bytes());
    p.put(WSABUF + 4, &[0xEE; 4]);
    p.put(WSABUF + 8, &BUF.to_le_bytes());
    p.put(FLAGS, &0u32.to_le_bytes());
    p.put(COUNT, &0xEEEEu32.to_le_bytes());
    assert_eq!(p.ws2("WSARecv", &[a, WSABUF, 1, COUNT, FLAGS, 0, 0]), 0);
    assert_eq!((p.u32_at(COUNT), p.m.read_bytes_at(BUF, 4).unwrap()), (4, b"high".to_vec()));
    // WSASend of it, recv into the high buffer.
    p.put(WSABUF, &4u32.to_le_bytes());
    p.put(WSABUF + 8, &TEXT.to_le_bytes());
    assert_eq!(p.ws2("WSASend", &[a, WSABUF, 1, COUNT, 0, 0, 0]), 0);
    assert_eq!(p.u32_at(COUNT), 4);
    assert_eq!(p.ws2("recv", &[c, BUF + 0x10, 64, 0]), 4);
    assert_eq!(p.m.read_bytes_at(BUF + 0x10, 4).unwrap(), b"high");
    // getsockopt's value and length; setsockopt's value.
    p.put(OUT, &4096u32.to_le_bytes());
    assert_eq!(p.ws2("setsockopt", &[c, 0xFFFF, 0x1002, OUT, 4]), 0);
    p.put(OUT_LEN, &4u32.to_le_bytes());
    assert_eq!(p.ws2("getsockopt", &[c, 0xFFFF, 0x1002, OUT, OUT_LEN]), 0);
    assert_eq!((p.u32_at(OUT), p.u32_at(OUT_LEN)), (4096, 4));
    // ioctlsocket's FIONREAD and WSAIoctl's SIO_AF_UNIX_GETPEERPID out.
    p.put(TEXT, b"xy");
    assert_eq!(p.ws2("send", &[c, TEXT, 2, 0]), 2);
    assert_eq!(p.ws2("ioctlsocket", &[a, 0x4004_667F, OUT]), 0);
    assert_eq!(p.u32_at(OUT), 2);
    p.put(OUT_LEN, &0xEEu32.to_le_bytes());
    assert_eq!(p.ws2("WSAIoctl", &[a, 0x5800_0100, 0, 0, OUT, 4, OUT_LEN, 0, 0]), 0);
    let pid = p.ctx.shared.borrow().pid;
    assert_eq!((p.u32_at(OUT), p.u32_at(OUT_LEN)), (pid, 0));
    // select's fd_sets and timeout; WSAPoll's WSAPOLLFD.
    p.put(READ_SET, &1u32.to_le_bytes());
    p.put(READ_SET + 8, &a.to_le_bytes());
    p.put(WRITE_SET, &1u32.to_le_bytes());
    p.put(WRITE_SET + 8, &c.to_le_bytes());
    p.put(TIMEVAL, &[0; 8]);
    assert_eq!(p.ws2("select", &[0, READ_SET, WRITE_SET, 0, TIMEVAL]), 2);
    p.put(POLLFD, &a.to_le_bytes());
    p.put(POLLFD + 8, &[0x10, 0x01, 0xEE, 0xEE]);
    assert_eq!(p.ws2("WSAPoll", &[POLLFD, 1, 0]), 1);
    assert_eq!(p.m.read_bytes_at(POLLFD + 10, 2).unwrap(), [0x10, 0x01]);
    // WSAEventSelect and WSAEnumNetworkEvents' WSANETWORKEVENTS.
    let ev = u64::from(p.ws2("WSACreateEvent", &[]));
    assert_eq!(p.ws2("WSAEventSelect", &[a, ev, 0x01]), 0);
    p.put(NE, &[0xEE; 44]);
    assert_eq!(p.ws2("WSAEnumNetworkEvents", &[a, ev, NE]), 0);
    assert_eq!((p.u32_at(NE), p.u32_at(NE + 4)), (1, 0));
    for s in [c, a, l] {
        assert_eq!(p.ws2("closesocket", &[s]), 0, "{}", p.error());
    }
    p.low_half_untouched();
    std::fs::remove_file(crate::win32::crt::host_path(b"C:\\srv-high").unwrap()).unwrap();
}
