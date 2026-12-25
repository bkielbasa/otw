//! The poll of `\Device\Afd` (#2289) against what Windows printed:
//! `scripts/windows-oracle/afdpoll2289.c` (Windows Server 2025 and 2022,
//! kept in `testdata/afdpoll2289-windows.txt`, the lines a 32-bit process
//! prints otherwise in `afdpoll2289-x86-windows.txt`), and the `afd-*`
//! lines of `afunix2199.c` for AF_UNIX sockets. The probe's calls are
//! made again in its order, as a 32-bit process, a 64-bit one, and a
//! 64-bit one whose blocks and buffers are above 4 GiB, each line built
//! as the probe prints it and compared with Windows'.
//!
//! No test reads a clock. The probe's 50 ms timeouts are 100 ns here
//! (what such a line says is that the timeout ran out, `waited=1`); where
//! Windows' line came after a `Sleep` for the loopback to deliver, a TCP
//! socket's data is waited for with a blocking call. Sockets are AF_UNIX
//! ones (what a peer does is there at once) and, for the same lines, the
//! host's loopback TCP.
//!
//! Not replayed: `tcp-nb-*` and `tcp-connecting` (a hosted connect is
//! made in the call), `tcp-oob` (AFD_POLL_RECEIVE_EXPEDITED is not said),
//! `tcp-reset*`, `p-reset` and `full-*` for TCP (whether a close resets
//! and how much a connection takes are the host's; AF_UNIX's are
//! replayed), and `p-ctx-other-cancel-packet` (see `afd`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::crt::TestDir;
use crate::win32::own_code::testing::Noting;
use crate::win32::{kobj, ApiContext, GuestMemory, GuestMemoryAt, ImportName};

const X64: &str = include_str!("testdata/afdpoll2289-windows.txt");
const X86: &str = include_str!("testdata/afdpoll2289-x86-windows.txt");
const UNIX64: &str = include_str!("testdata/afunix2199-windows.txt");
const UNIX86: &str = include_str!("testdata/afunix2199-x86-windows.txt");

const ADDR: u32 = 0x6000;
const LEN: u32 = 0x6100;
const OUT: u32 = 0x6200;
const N: u32 = 0x62C0;
const KEY: u32 = 0x62D0;
const DONE: u32 = 0x62E0;
const TEXT: u32 = 0x6300;
const BUF: u32 = 0x6400;
const OA: u32 = 0x6800;
const US: u32 = 0x6840;
const NAME: u32 = 0x6880;
const HANDLE: u32 = 0x6900;
const OPEN_IO: u32 = 0x6910;
const ENTRIES: u32 = 0x6A00;
const BIG: u32 = 0x1_0000;
/// The requests (the probe's `reqs`): each one's block, its AFD_POLL_INFO
/// 0x40 after it.
const REQS: u64 = 0x8000;
/// A poll that waits: its input, its output, its block; a cancel's block.
const IN: u64 = 0x9000;
const OUTB: u64 = 0x9100;
const IO: u64 = 0x9200;
const CIO: u64 = 0x9300;
const OTHER: u64 = 0x9400;
const ABOVE: u64 = 0x1_0000_0000;
const ROUTINE: u64 = 0x0040_1000;

const IOCTL_AFD_POLL: u64 = 0x0001_2024;
const ALL: u32 = 0x1ff;
const FOREVER: i64 = i64::MAX;
/// The probe's 50 ms, as 100 ns.
const SHORT: i64 = -1;
/// How long a wait for what must come may take before the test fails
/// (ms; never run out in a test that passes).
const LONG: u64 = 20_000;
const SYNC: u32 = 0x20; // FILE_SYNCHRONOUS_IO_NONALERT
const MIO: &str = "\\Device\\Afd\\Mio";
const OTW: &str = "\\Device\\Afd\\otw";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Unix,
    Tcp,
}

/// A process.
struct P {
    ctx: ApiContext,
    m: Noting,
    x64: bool,
    /// Where its polls' blocks and buffers are: 0, or above 4 GiB.
    base: u64,
    kind: Kind,
    /// The listener's address: what `connect` connects to.
    target: Vec<u8>,
    /// The handles each request named (the probe's `in`).
    asked: [Vec<u64>; 4],
    paths: u32,
}

impl P {
    fn new(x64: bool, high: bool, kind: Kind) -> Self {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = pid;
        }
        let mut p = Self { ctx, m: Noting::new(x64), x64, base: if high { ABOVE } else { 0 }, kind, target: Vec::new(), asked: Default::default(), paths: 0 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x5000]), 0);
        p
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn ptr(&self) -> u64 {
        if self.x64 { 8 } else { 4 }
    }

    fn tag(&self) -> String {
        format!("{}{} {:?}", if self.x64 { "x64" } else { "x86" }, if self.base != 0 { " above 4 GiB" } else { "" }, self.kind)
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn ret(&mut self, name: &str, args: &[u32]) -> (i32, u32) {
        let r = self.ws2(name, args) as i32;
        (r, if r == -1 { self.ctx.shared.borrow().ext.get::<crate::win32::winsock::WinSockState>().last_error } else { 0 })
    }

    fn sys(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.sys("KERNEL32.dll", name, args)
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        self.sys("ntdll.dll", name, args) as u32
    }

    /// KERNEL32's BOOL after SetLastError(0), as the probe prints it.
    fn boolean(&mut self, name: &str, args: &[u64]) -> String {
        self.k32("SetLastError", &[0]);
        let ok = self.k32(name, args) as u32;
        let gle = if ok != 0 { 0 } else { self.k32("GetLastError", &[]) as u32 };
        format!("ok={ok} gle={gle}")
    }

    /// The leaf's poll and the routines' look, as a wait of the process
    /// makes them.
    fn settle(&mut self) {
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
        crate::win32::io_routines::look(&self.ctx, &mut self.m);
    }

    /// Windows' line with `label`, if it printed one.
    fn windows(&self, label: &str) -> Option<&'static str> {
        let find = |text: &'static str| text.lines().find(|l| l.split(' ').next() == Some(label));
        let (own, both) = if label.starts_with("afd-") { (UNIX86, UNIX64) } else { (X86, X64) };
        (if self.x64 { None } else { find(own) }).or_else(|| find(both))
    }

    /// `line` is what Windows printed for its label.
    fn check(&mut self, line: String) {
        let label = line.split(' ').next().unwrap();
        let windows = self.windows(label).unwrap_or_else(|| panic!("Windows printed no {label}: {line}"));
        assert_eq!(line, windows, "{}", self.tag());
    }

    // ── Sockets ──

    fn stream(&mut self) -> u32 {
        let s = match self.kind {
            Kind::Unix => self.ws2("socket", &[1, 1, 0]),
            Kind::Tcp => self.ws2("socket", &[2, 1, 6]),
        };
        assert_ne!(s, u32::MAX);
        s
    }

    fn udp(&mut self) -> u32 {
        let s = self.ws2("socket", &[2, 2, 17]);
        assert_ne!(s, u32::MAX);
        s
    }

    /// `s` bound to a loopback port of the host's choice: its address.
    fn bind_loopback(&mut self, s: u32) -> Vec<u8> {
        self.m.write_bytes(ADDR, &[2, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(self.ret("bind", &[s, ADDR, 16]), (0, 0));
        self.m.write_u32(LEN, 16).unwrap();
        assert_eq!(self.ret("getsockname", &[s, ADDR, LEN]), (0, 0));
        self.m.read_bytes(ADDR, 16).unwrap()
    }

    /// A listener and its address.
    fn listener(&mut self) -> (u32, Vec<u8>) {
        let l = self.stream();
        let address = match self.kind {
            Kind::Unix => {
                self.paths += 1;
                let mut address = vec![1, 0];
                address.extend_from_slice(format!("afd{}", self.paths).as_bytes());
                address.resize(110, 0);
                self.m.write_bytes(ADDR, &address).unwrap();
                assert_eq!(self.ret("bind", &[l, ADDR, 110]), (0, 0));
                address
            }
            Kind::Tcp => self.bind_loopback(l),
        };
        assert_eq!(self.ret("listen", &[l, 16]), (0, 0));
        (l, address)
    }

    /// The probe's listener: what `connect` and `pair` connect to.
    fn first_listener(&mut self) -> u32 {
        let (l, address) = self.listener();
        self.target = address;
        l
    }

    /// An address nothing listens at.
    fn dead(&mut self) -> Vec<u8> {
        match self.kind {
            Kind::Unix => {
                let mut address = vec![1, 0];
                address.extend_from_slice(b"afd-missing");
                address.resize(110, 0);
                address
            }
            Kind::Tcp => {
                let s = self.stream();
                let address = self.bind_loopback(s);
                self.close(s);
                address
            }
        }
    }

    fn connect_to(&mut self, s: u32, address: &[u8]) -> (i32, u32) {
        self.m.write_bytes(ADDR, address).unwrap();
        self.ret("connect", &[s, ADDR, address.len() as u32])
    }

    fn connect(&mut self, s: u32) -> (i32, u32) {
        let target = self.target.clone();
        self.connect_to(s, &target)
    }

    fn accept(&mut self, l: u32) -> u32 {
        let a = self.ws2("accept", &[l, 0, 0]);
        assert_ne!(a, u32::MAX);
        a
    }

    /// The probe's `pair`: the client, the accepted socket.
    fn pair(&mut self, l: u32) -> (u32, u32) {
        let c = self.stream();
        assert_eq!(self.connect(c), (0, 0));
        (c, self.accept(l))
    }

    fn close(&mut self, s: u32) {
        assert_eq!(self.ws2("closesocket", &[s]), 0);
    }

    fn send(&mut self, s: u32, data: &[u8]) {
        self.m.write_bytes(TEXT, data).unwrap();
        assert_eq!(self.ret("send", &[s, TEXT, data.len() as u32, 0]), (data.len() as i32, 0));
    }

    fn recv(&mut self, s: u32) -> i32 {
        self.ws2("recv", &[s, BUF, 64, 0]) as i32
    }

    fn shut(&mut self, s: u32) {
        assert_eq!(self.ret("shutdown", &[s, 1]), (0, 0));
    }

    fn nonblocking(&mut self, s: u32) {
        self.m.write_u32(OUT, 1).unwrap();
        assert_eq!(self.ws2("ioctlsocket", &[s, 0x8004_667E, OUT]), 0);
    }

    /// What its peer sent `s` (data, or its FIN) is there: the probe's
    /// `Sleep` after a send, as a blocking look (the host's loopback
    /// delivers when it does; an AF_UNIX socket has it at once).
    fn landed(&mut self, s: u32) {
        if self.kind == Kind::Tcp {
            assert!(self.ws2("recv", &[s, BUF, 1, 2]) as i32 >= 0);
        }
    }

    /// How long a packet that must come is waited for.
    fn soon(&self) -> u64 {
        if self.kind == Kind::Tcp { LONG } else { 0 }
    }

    // ── The device ──

    /// NtCreateFile or NtOpenFile of `name`: the status, the handle.
    fn open_as(&mut self, call: &str, name: &str, attributes: u32, disposition: u64, options: u32) -> (u32, u64) {
        let p = self.ptr() as u32;
        let wide: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(NAME, &wide).unwrap();
        self.m.write_bytes(NAME + wide.len() as u32, &[0, 0]).unwrap();
        self.m.write_bytes(US, &[0; 16]).unwrap();
        self.m.write_bytes(US, &(wide.len() as u16).to_le_bytes()).unwrap();
        self.m.write_bytes(US + 2, &(wide.len() as u16 + 2).to_le_bytes()).unwrap();
        self.m.write_ptr(US + p, u64::from(NAME)).unwrap();
        self.m.write_bytes(OA, &[0; 48]).unwrap();
        self.m.write_u32(OA, 6 * p).unwrap();
        self.m.write_ptr(OA + 2 * p, u64::from(US)).unwrap();
        self.m.write_u32(OA + 3 * p, attributes).unwrap();
        self.m.write_ptr(HANDLE, 0).unwrap();
        self.m.write_bytes(OPEN_IO, &[0xCC; 16]).unwrap();
        let (handle, oa, io) = (u64::from(HANDLE), u64::from(OA), u64::from(OPEN_IO));
        // (SYNCHRONIZE; FILE_SHARE_READ | FILE_SHARE_WRITE.)
        let st = if call == "NtOpenFile" {
            self.nt(call, &[handle, 0x0010_0000, oa, io, 3, u64::from(options)])
        } else {
            self.nt(call, &[handle, 0x0010_0000, oa, io, 0, 0, 3, disposition, u64::from(options), 0, 0])
        };
        (st, self.m.read_ptr(HANDLE).unwrap())
    }

    /// The device opened as mio does (`sync`: with FILE_SYNCHRONOUS_IO_NONALERT).
    fn open(&mut self, sync: bool) -> u64 {
        let (st, handle) = self.open_as("NtCreateFile", if sync { OTW } else { MIO }, 0, 1, if sync { SYNC } else { 0 });
        assert_eq!(st, 0);
        handle
    }

    /// A block as the probe prints it: `None` untouched.
    fn block(&mut self, at: u64) -> Option<(u32, u64)> {
        let status = self.m.read_ptr_at(at).unwrap() as u32;
        let information = self.m.read_ptr_at(at + self.ptr()).unwrap();
        (status != 0xCCCC_CCCC).then_some((status, information))
    }

    /// The probe's `show_open`.
    fn show_open(&mut self, label: &str, name: &str, attributes: u32, disposition: u64, options: u32, keep: bool) -> u64 {
        let (st, handle) = self.open_as("NtCreateFile", name, attributes, disposition, options);
        let mut line = format!("{label} st={st:#x}");
        line += &match self.block(u64::from(OPEN_IO)) {
            None => " io=untouched".to_string(),
            Some((status, information)) => format!(" io={status:#x} info={information}"),
        };
        if st == 0 {
            self.k32("SetLastError", &[0]);
            let kind = self.k32("GetFileType", &[handle]);
            let gle = self.k32("GetLastError", &[]);
            self.m.write_u32(OUT, 0xCC).unwrap();
            let ok = self.k32("GetHandleInformation", &[handle, u64::from(OUT)]) as u32;
            line += &format!(" type={kind} gle={gle} info-ok={ok} flags={:#x}", self.m.read_u32(OUT).unwrap());
            if !keep {
                assert_eq!(self.k32("CloseHandle", &[handle]) as u32, 1);
            }
        }
        self.check(line);
        if st == 0 { handle } else { 0 }
    }

    fn port(&mut self) -> u64 {
        let invalid = if self.x64 { u64::MAX } else { u64::from(u32::MAX) };
        let port = self.k32("CreateIoCompletionPort", &[invalid, 0, 0, 0]);
        assert_ne!(port, 0);
        port
    }

    fn bind(&mut self, handle: u64, port: u64, key: u64) {
        assert_eq!(self.k32("CreateIoCompletionPort", &[handle, port, key, 0]), port);
    }

    // ── Polls ──

    fn entry(&self) -> u64 {
        8 + self.ptr()
    }

    /// The probe's `INSIZE`.
    fn insize(&self, n: usize) -> u64 {
        16 + n as u64 * self.entry()
    }

    /// An AFD_POLL_INFO at `at` that says it names `n` handles.
    fn write_info(&mut self, at: u64, handles: &[u64], n: usize, events: u32, timeout: i64, exclusive: u32) {
        self.m.write_bytes_at(at, &[0; 0x60]).unwrap();
        self.m.write_bytes_at(at, &timeout.to_le_bytes()).unwrap();
        self.m.write_u32_at(at + 8, n as u32).unwrap();
        self.m.write_u32_at(at + 12, exclusive).unwrap();
        for (i, &handle) in handles.iter().take(n).enumerate() {
            let entry = at + 16 + i as u64 * self.entry();
            self.m.write_ptr_at(entry, handle).unwrap();
            self.m.write_u32_at(entry + self.ptr(), events).unwrap();
        }
    }

    /// The probe's `show_io` of the block at `io` and the output at `out`.
    fn show_io(&mut self, io: u64, asked: &[u64], out: u64) -> String {
        let Some((status, information)) = self.block(io) else {
            return " io=untouched".to_string();
        };
        let mut text = format!(" io={status:#x} info={information}");
        if status != 0x103 && information >= 16 {
            let n = self.m.read_u32_at(out + 8).unwrap();
            text += &format!(" handles={n}");
            for i in 0..u64::from(n.min(4)) {
                let entry = out + 16 + i * self.entry();
                let handle = self.m.read_ptr_at(entry).unwrap();
                let events = self.m.read_u32_at(entry + self.ptr()).unwrap();
                let status = self.m.read_u32_at(entry + self.ptr() + 4).unwrap();
                let which = asked.iter().position(|&h| h == handle).map_or(-1, |j| j as i32);
                text += &format!(" [which={which} events={events:#x} status={status:#x}]");
            }
        }
        text
    }

    /// A poll through a handle that waits: its status, and what the
    /// probe's `spollx` prints after it.
    #[allow(clippy::too_many_arguments)]
    fn waited(&mut self, afd: u64, handles: &[u64], n: usize, events: u32, timeout: i64, exclusive: u32, sizes: Option<(u64, u64)>) -> (u32, String) {
        let (input, output, io) = (self.base + IN, self.base + OUTB, self.base + IO);
        self.write_info(input, handles, n, events, timeout, exclusive);
        self.m.write_bytes_at(output, &[0xCC; 0x60]).unwrap();
        self.m.write_bytes_at(io, &[0xCC; 16]).unwrap();
        let (insize, outsize) = sizes.unwrap_or((self.insize(n), self.insize(n)));
        let st = self.nt("NtDeviceIoControlFile", &[afd, 0, 0, 0, io, IOCTL_AFD_POLL, input, insize, output, outsize]);
        let asked: Vec<u64> = handles.iter().copied().take(n).collect();
        (st, self.show_io(io, &asked, output))
    }

    /// The probe's `spollx`. (`waited=`: whether its timeout ran out.)
    #[allow(clippy::too_many_arguments)]
    fn spollx(&mut self, label: &str, afd: u64, handles: &[u64], n: usize, events: u32, timeout: i64, exclusive: u32, sizes: Option<(u64, u64)>) {
        let (st, shown) = self.waited(afd, handles, n, events, timeout, exclusive, sizes);
        self.check(format!("{label} st={st:#x}{shown} waited={}", u32::from(st == 0x102)));
    }

    /// The probe's `spoll`.
    fn spoll(&mut self, label: &str, afd: u64, s: u32, events: u32) {
        self.spollx(label, afd, &[u64::from(s)], 1, events, SHORT, 0, None);
    }

    /// One of `events` has come to `s`: waited for in a poll (the probe's
    /// `Sleep`).
    fn arrive(&mut self, afd: u64, s: u32, events: u32) {
        if self.kind == Kind::Tcp {
            let (st, shown) = self.waited(afd, &[u64::from(s)], 1, events, -(LONG as i64) * 10_000, 0, None);
            assert_eq!(st, 0, "{shown}");
        }
    }

    /// A line of `afunix2199.c`'s `afd_poll`.
    fn unix_line(&mut self, label: &str, afd: u64, s: u32) {
        self.m.write_bytes(OUT, &[0xCC; 8]).unwrap();
        // (SIO_BASE_HANDLE.)
        assert_eq!(self.ret("WSAIoctl", &[s, 0x4800_0022, 0, 0, OUT, self.ptr() as u32, N, 0, 0]), (0, 0));
        let same = u32::from(self.m.read_ptr(OUT).unwrap() == u64::from(s));
        let (st, _) = self.waited(afd, &[u64::from(s)], 1, ALL, SHORT, 0, None);
        let (status, information) = self.block(self.base + IO).unwrap();
        let mut line = format!("{label} base-same={same} st={st:#x} io={status:#x} info={information}");
        if st == 0 {
            let entry = self.base + OUTB + 16;
            let events = self.m.read_u32_at(entry + self.ptr()).unwrap();
            let status = self.m.read_u32_at(entry + self.ptr() + 4).unwrap();
            line += &format!(" handles={} events={events:#x} status={status:#x}", self.m.read_u32_at(self.base + OUTB + 8).unwrap());
        }
        self.check(line);
    }

    /// Request `r`'s block.
    fn req(&self, r: usize) -> u64 {
        self.base + REQS + 0x100 * r as u64
    }

    fn req_of(&self, at: u64) -> Option<usize> {
        (0..4).find(|&r| self.req(r) == at)
    }

    /// The probe's `show_req`.
    fn show_req(&mut self, r: usize) -> String {
        let asked = self.asked[r].clone();
        self.show_io(self.req(r), &asked, self.req(r) + 0x40)
    }

    /// The probe's `start`: a poll that may pend, its line checked.
    #[allow(clippy::too_many_arguments)]
    fn start(&mut self, label: &str, r: usize, device: u64, event: u64, routine: u64, context: u64, handles: &[u64], events: u32, timeout: i64, exclusive: u32) -> u32 {
        let (block, info) = (self.req(r), self.req(r) + 0x40);
        self.m.write_bytes_at(block, &[0xCC; 0x20]).unwrap();
        self.m.write_ptr_at(block + 2 * self.ptr() + 8, 0).unwrap();
        self.write_info(info, handles, handles.len(), events, timeout, exclusive);
        self.asked[r] = handles.to_vec();
        let size = self.insize(handles.len());
        let st = self.nt("NtDeviceIoControlFile", &[device, event, routine, context, block, IOCTL_AFD_POLL, info, size, info, size]);
        let shown = self.show_req(r);
        self.check(format!("{label} st={st:#x}{shown}"));
        st
    }

    /// The probe's `start1`.
    fn start1(&mut self, label: &str, r: usize, device: u64, s: u32, events: u32, timeout: i64, exclusive: u32) -> u32 {
        self.start(label, r, device, 0, 0, self.req(r), &[u64::from(s)], events, timeout, exclusive)
    }

    /// The probe's `show_which`.
    fn which(&self, at: u64) -> String {
        match (self.req_of(at), at) {
            (Some(r), _) => format!(" ov=r{r}"),
            (None, 0) => " ov=none".to_string(),
            (None, at) => format!(" ov={at:#x}"),
        }
    }

    /// GetQueuedCompletionStatus, waited `wait` ms for: whether there was
    /// a packet, and what the probe prints after the label.
    fn take(&mut self, port: u64, wait: u64) -> (bool, String) {
        self.settle();
        self.m.write_u32(N, 0xCCCC).unwrap();
        self.m.write_ptr(KEY, 0xCCCC).unwrap();
        self.m.write_ptr(DONE, 0).unwrap();
        let mut line = self.boolean("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), wait]);
        let done = self.m.read_ptr(DONE).unwrap();
        let any = line.starts_with("ok=1") || done != 0;
        if any {
            line += &format!(" got={} key={:#x}{}", self.m.read_u32(N).unwrap(), self.m.read_ptr(KEY).unwrap(), self.which(done));
            if let Some(r) = self.req_of(done) {
                line += &self.show_req(r);
            }
        }
        (any, line)
    }

    /// The probe's `packet`.
    fn packet(&mut self, label: &str, port: u64, wait: u64) {
        let (_, line) = self.take(port, wait);
        self.check(format!("{label} {line}"));
    }

    /// The probe's `packet_ex`.
    fn packet_ex(&mut self, label: &str, port: u64, wait: u64) {
        self.settle();
        self.m.write_bytes(ENTRIES, &[0xCC; 0x80]).unwrap();
        self.m.write_u32(N, 0).unwrap();
        let mut line = self.boolean("GetQueuedCompletionStatusEx", &[port, u64::from(ENTRIES), 4, u64::from(N), wait, 0]);
        let n = if line.starts_with("ok=1") { self.m.read_u32(N).unwrap() } else { 0 };
        line += &format!(" n={n}");
        let p = self.ptr() as u32;
        for i in 0..n {
            let at = ENTRIES + i * 4 * p;
            let (key, done, internal) = (self.m.read_ptr(at).unwrap(), self.m.read_ptr(at + p).unwrap(), self.m.read_ptr(at + 2 * p).unwrap() as u32);
            line += &format!(" [key={key:#x}{} internal={internal:#x} got={}]", self.which(done), self.m.read_u32(at + 3 * p).unwrap());
        }
        self.check(format!("{label} {line}"));
    }

    /// The probe's `drain`: the packets left, each as Windows had it, and
    /// no more of them than Windows had.
    fn drain(&mut self, label: &str, port: u64) {
        let mut left = 0;
        loop {
            let (any, line) = self.take(port, 0);
            if !any {
                break;
            }
            self.check(format!("{label}-left{left} {line}"));
            left += 1;
        }
        assert!(self.windows(&format!("{label}-left{left}")).is_none(), "{label}: {left} left, Windows had more ({})", self.tag());
    }

    /// The probe's `cancel`: NtCancelIoFileEx(device, the block at
    /// `which` or NULL, its own block).
    fn cancel(&mut self, label: &str, device: u64, which: u64) {
        let cio = self.base + CIO;
        self.m.write_bytes_at(cio, &[0xCC; 16]).unwrap();
        let st = self.nt("NtCancelIoFileEx", &[device, which, cio]);
        let shown = match self.block(cio) {
            None => " cio=untouched".to_string(),
            Some((status, information)) => format!(" cio={status:#x} cinfo={information}"),
        };
        self.check(format!("{label} st={st:#x}{shown}"));
    }

    /// WaitForSingleObject(handle, wait) after the leaf's look.
    fn wait(&mut self, handle: u64, wait: u64) -> u64 {
        self.settle();
        self.k32("WaitForSingleObject", &[handle, wait])
    }

    /// The probe's SleepEx(.., TRUE) and `show_apc` of request `r`.
    fn apc(&mut self, label: &str, r: usize, wait: u64) {
        self.settle();
        let slept = self.k32("SleepEx", &[wait, 1]);
        let made = std::mem::take(&mut self.m.calls);
        let mut line = format!("{label} slept={slept} calls={}", made.len());
        if let Some((routine, args)) = made.last() {
            assert_eq!(u64::from(*routine), ROUTINE);
            line += &format!(" ctx={:#x} io-same={} reserved={}", args[0], u32::from(args[1] == self.req(r)), args[2]);
        }
        line += &self.show_req(r);
        self.check(line);
    }

    fn event(&mut self) -> u64 {
        let event = self.k32("CreateEventA", &[0, 1, 0, 0]);
        assert_ne!(event, 0);
        event
    }
}

/// `run` as a 32-bit process, a 64-bit one, and a 64-bit one whose blocks
/// and buffers are above 4 GiB, each on a drive of its own.
fn each(tag: &str, kind: Kind, run: impl Fn(&mut P)) {
    for (x64, high) in [(false, false), (true, false), (true, true)] {
        let _drive = TestDir::drive(&format!("afdpoll2289-{tag}-{kind:?}-{x64}-{high}"));
        run(&mut P::new(x64, high, kind));
    }
}

#[test]
fn the_device_opens_under_any_name_after_it_and_binds_to_a_port_once() {
    each("opens", Kind::Unix, |p| {
        let sync = p.show_open("open-sync", OTW, 0, 1, SYNC, true);
        let h = p.show_open("open-async", MIO, 0, 1, 0, true);
        p.show_open("open-wepoll", "\\Device\\Afd\\Wepoll", 0, 1, 0, false);
        p.show_open("open-bare", "\\Device\\Afd", 0, 1, 0, false);
        p.show_open("open-slash", "\\Device\\Afd\\", 0, 1, 0, false);
        p.show_open("open-deep", "\\Device\\Afd\\a\\b", 0, 1, 0, false);
        p.show_open("open-lower", "\\device\\afd\\x", 0, 1, 0, false);
        p.show_open("open-lower-insensitive", "\\device\\afd\\x", 0x40, 1, 0, false);
        p.show_open("open-other", "\\Device\\Afdx", 0, 1, 0, false);
        p.show_open("open-create", OTW, 0, 2, 0, false);
        p.show_open("open-open-if", OTW, 0, 3, 0, false);
        p.show_open("open-alert", OTW, 0, 1, 0x10, false);
        let (st, opened) = p.open_as("NtOpenFile", OTW, 0, 0, 0);
        let (status, information) = p.block(u64::from(OPEN_IO)).unwrap();
        p.check(format!("open-ntopenfile st={st:#x} io={status:#x} info={information}"));
        assert_ne!(opened, 0);

        let port = p.port();
        for (label, handle, key) in [("bind-async", h, 0x77), ("bind-again", h, 0x78)] {
            p.k32("SetLastError", &[0]);
            let ok = u32::from(p.k32("CreateIoCompletionPort", &[handle, port, key, 0]) != 0);
            let gle = if ok != 0 { 0 } else { p.k32("GetLastError", &[]) };
            p.check(format!("{label} ok={ok} gle={gle}"));
        }
        let line = p.boolean("SetFileCompletionNotificationModes", &[h, 2]);
        p.check(format!("modes-async {line}"));
        let line = p.boolean("CloseHandle", &[h]);
        p.check(format!("close-async {line}"));
        // Closed, it is no handle: nothing of it is the device's any more.
        assert_eq!(p.k32("GetFileType", &[h]), 0);
        p.k32("SetLastError", &[0]);
        let ok = u32::from(p.k32("CreateIoCompletionPort", &[sync, port, 0x79, 0]) != 0);
        let gle = if ok != 0 { 0 } else { p.k32("GetLastError", &[]) };
        p.check(format!("bind-sync ok={ok} gle={gle}"));
        let line = p.boolean("SetFileCompletionNotificationModes", &[sync, 2]);
        p.check(format!("modes-sync {line}"));
        assert_eq!(p.k32("CloseHandle", &[sync]) as u32, 1);
    });
}

#[test]
fn the_base_handle_ioctls_answer_the_socket_itself() {
    each("bases", Kind::Tcp, |p| {
        let l = p.first_listener();
        let (t, u) = (p.stream(), p.udp());
        let base = |p: &mut P, label: &str, s: u32, code: u32, outsize: i32| {
            p.m.write_bytes(OUT, &[0xCC; 8]).unwrap();
            p.m.write_u32(N, 0xCCCC).unwrap();
            let (out, size) = if outsize < 0 { (0, 0) } else { (OUT, outsize as u32) };
            let (r, gle) = p.ret("WSAIoctl", &[s, code, 0, 0, out, size, N, 0, 0]);
            let n = match p.m.read_u32(N).unwrap() {
                0xCCCC => "untouched".to_string(),
                n => n.to_string(),
            };
            let same = u32::from(p.m.read_ptr(OUT).unwrap() == u64::from(s));
            p.check(format!("{label} ret={r} gle={gle} n={n} same={same}"));
        };
        let size = p.ptr() as i32;
        base(p, "base-tcp", t, 0x4800_0022, size);
        base(p, "base-listener", l, 0x4800_0022, size);
        base(p, "base-udp", u, 0x4800_0022, size);
        base(p, "bsp-tcp", t, 0x4800_001B, size);
        base(p, "bsp-select-tcp", t, 0x4800_001C, size);
        base(p, "bsp-poll-tcp", t, 0x4800_001D, size);
        base(p, "bsp-poll-udp", u, 0x4800_001D, size);
        base(p, "base-tcp-null", t, 0x4800_0022, -1);
        base(p, "base-tcp-short", t, 0x4800_0022, 2);
        base(p, "bsp-poll-tcp-null", t, 0x4800_001D, -1);
        base(p, "bsp-poll-tcp-short", t, 0x4800_001D, 2);
        p.close(t);
        base(p, "base-closed", t, 0x4800_0022, size);
        p.close(u);
        p.close(l);
    });
}

/// The probe's `states` from its several sockets on: `idle` has nothing
/// of 0x81 (the probe's bound UDP socket).
fn several(p: &mut P, afd: u64, l: u32, idle: u32) {
    let (c, a) = p.pair(l);
    let h = u64::from;
    let sizes = Some((p.insize(2), p.insize(2)));
    p.spollx("two-second-ready", afd, &[h(l), h(a)], 2, ALL, SHORT, 0, sizes);
    p.spollx("two-both-ready", afd, &[h(a), h(c)], 2, ALL, SHORT, 0, sizes);
    p.spollx("two-none-ready", afd, &[h(l), h(idle)], 2, 0x81, SHORT, 0, sizes);
    p.spollx("two-same", afd, &[h(a), h(a)], 2, ALL, SHORT, 0, sizes);
    let (one, two) = (p.insize(1), p.insize(2));
    p.spollx("two-out-for-one", afd, &[h(a), h(c)], 2, ALL, SHORT, 0, Some((two, one)));
    p.spollx("two-in-for-one", afd, &[h(a), h(c)], 2, ALL, SHORT, 0, Some((one, two)));
    // What it refuses.
    p.spollx("bad-no-handles", afd, &[h(a)], 0, ALL, SHORT, 0, Some((16, 16)));
    p.spollx("bad-no-handles-room", afd, &[h(a)], 0, ALL, SHORT, 0, Some((one, one)));
    p.spollx("bad-short-in", afd, &[h(a)], 1, ALL, SHORT, 0, Some((8, one)));
    p.spollx("bad-short-out", afd, &[h(a)], 1, ALL, SHORT, 0, Some((one, 8)));
    p.spollx("bad-no-out", afd, &[h(a)], 1, ALL, SHORT, 0, Some((one, 0)));
    p.spollx("bad-out-header", afd, &[h(a)], 1, ALL, SHORT, 0, Some((one, 16)));
    let event = p.event();
    p.spollx("bad-event-handle", afd, &[event], 1, ALL, SHORT, 0, None);
    p.spollx("bad-no-handle", afd, &[0x12344], 1, ALL, SHORT, 0, None);
    p.spollx("bad-null-handle", afd, &[0], 1, ALL, SHORT, 0, None);
    p.spollx("bad-afd-handle", afd, &[afd], 1, ALL, SHORT, 0, None);
    p.spollx("bad-second-handle", afd, &[h(a), event], 2, ALL, SHORT, 0, sizes);
    p.spollx("exclusive-sync", afd, &[h(a)], 1, ALL, SHORT, 1, None);
    assert_eq!(p.k32("CloseHandle", &[event]) as u32, 1);
    p.close(c);
    p.close(a);
}

#[test]
fn a_poll_says_what_a_tcp_and_a_udp_socket_have() {
    each("states", Kind::Tcp, |p| {
        let afd = p.show_open("states-open", OTW, 0, 1, SYNC, true);
        let l = p.first_listener();
        p.spoll("tcp-listener-idle", afd, l, ALL);
        p.spollx("tcp-timeout-zero", afd, &[u64::from(l)], 1, ALL, 0, 0, None);
        let t = p.stream();
        p.spoll("tcp-fresh", afd, t, ALL);
        p.bind_loopback(t);
        p.spoll("tcp-bound", afd, t, ALL);
        assert_eq!(p.connect(t), (0, 0));
        p.arrive(afd, l, 0x80);
        p.spoll("tcp-listener-pending", afd, l, ALL);
        p.spoll("tcp-listener-pending-again", afd, l, ALL);
        let a = p.accept(l);
        p.spoll("tcp-listener-accepted", afd, l, ALL);
        p.spoll("tcp-nb-connected", afd, t, ALL);
        p.spoll("tcp-accepted", afd, a, ALL);
        p.spoll("mask-recv-idle", afd, a, 0x01);
        p.spoll("mask-zero", afd, a, 0);
        p.spoll("mask-connect", afd, a, 0x40);
        p.send(t, b"d");
        p.arrive(afd, a, 0x01);
        p.spoll("tcp-data", afd, a, ALL);
        p.spoll("tcp-data-again", afd, a, ALL);
        p.spoll("mask-recv", afd, a, 0x01);
        p.spoll("mask-send", afd, a, 0x04);
        p.spoll("mask-accept", afd, a, 0x80);
        assert_eq!(p.recv(a), 1);
        p.spoll("tcp-data-read", afd, a, ALL);
        p.shut(t);
        p.arrive(afd, a, 0x08);
        p.spoll("tcp-peer-fin", afd, a, ALL);
        p.spoll("tcp-local-shut", afd, t, ALL);
        let r = p.recv(a);
        p.check(format!("tcp-fin-recv ret={r}"));
        p.spoll("tcp-peer-fin-read", afd, a, ALL);
        p.spoll("mask-recv-fin", afd, a, 0x01);
        p.close(t);
        p.spoll("tcp-peer-closed", afd, a, ALL);
        p.close(a);
        p.spoll("tcp-closed", afd, a, ALL);

        let (c, a) = p.pair(l);
        p.send(c, b"z");
        p.shut(c);
        p.arrive(afd, a, 0x08);
        p.spoll("tcp-fin-data", afd, a, ALL);
        p.close(c);
        p.close(a);

        let dead = p.dead();
        let t = p.stream();
        let (r, gle) = p.connect_to(t, &dead);
        p.check(format!("tcp-connect-dead ret={r} gle={gle}"));
        p.spoll("tcp-connect-failed", afd, t, ALL);
        // (Windows' line is of a connect made without blocking: what the
        // socket has after it is the same.)
        p.spoll("tcp-nb-connect-failed-again", afd, t, ALL);
        p.spoll("mask-send-failed", afd, t, 0x04);
        p.close(t);

        let u = p.udp();
        p.spoll("udp-fresh", afd, u, ALL);
        let address = p.bind_loopback(u);
        p.spoll("udp-bound", afd, u, ALL);
        let u2 = p.udp();
        p.m.write_bytes(TEXT, b"dg").unwrap();
        p.m.write_bytes(ADDR, &address).unwrap();
        assert_eq!(p.ret("sendto", &[u2, TEXT, 2, 0, ADDR, 16]), (2, 0));
        p.arrive(afd, u, 0x01);
        p.spoll("udp-data", afd, u, ALL);
        p.spoll("udp-sender", afd, u2, ALL);
        assert_eq!(p.recv(u), 2);
        p.spoll("udp-data-read", afd, u, ALL);
        assert_eq!(p.connect_to(u2, &address), (0, 0));
        p.spoll("udp-connected", afd, u2, ALL);

        several(p, afd, l, u);
        p.close(u);
        p.close(u2);
        p.close(l);
        assert_eq!(p.k32("CloseHandle", &[afd]) as u32, 1);
    });
}

#[test]
fn a_poll_says_what_an_af_unix_socket_has() {
    each("unix", Kind::Unix, |p| {
        let afd = p.open(true);
        let l = p.first_listener();
        p.unix_line("afd-listener-idle", afd, l);
        let c = p.stream();
        p.unix_line("afd-fresh", afd, c);
        assert_eq!(p.connect(c), (0, 0));
        p.unix_line("afd-listener-pending", afd, l);
        let a = p.accept(l);
        p.unix_line("afd-connected", afd, c);
        p.unix_line("afd-accepted", afd, a);
        p.send(c, b"d");
        p.unix_line("afd-data", afd, a);
        assert_eq!(p.recv(a), 1);
        p.shut(c);
        p.unix_line("afd-peer-fin", afd, a);
        p.close(c);
        p.unix_line("afd-peer-closed", afd, a);
        p.close(a);
        let (c, a) = p.pair(l);
        p.send(c, b"unread");
        p.close(a);
        p.unix_line("afd-reset", afd, c);
        p.close(c);
        let c = p.stream();
        let dead = p.dead();
        assert_eq!(p.connect_to(c, &dead).0, -1);
        p.unix_line("afd-connect-failed", afd, c);
        // The lines of TCP sockets that say the same of these: masks, and
        // a zero timeout.
        p.spoll("mask-send-failed", afd, c, 0x04);
        p.close(c);
        p.spollx("tcp-timeout-zero", afd, &[u64::from(l)], 1, ALL, 0, 0, None);
        let (c, a) = p.pair(l);
        p.spoll("mask-recv-idle", afd, a, 0x01);
        p.spoll("mask-zero", afd, a, 0);
        p.spoll("mask-connect", afd, a, 0x40);
        p.send(c, b"z");
        p.spoll("mask-recv", afd, a, 0x01);
        p.spoll("mask-send", afd, a, 0x04);
        p.spoll("mask-accept", afd, a, 0x80);
        p.shut(c);
        p.spoll("tcp-fin-data", afd, a, ALL);
        assert_eq!(p.recv(a), 1);
        p.spoll("mask-recv-fin", afd, a, 0x01);
        p.spoll("tcp-local-shut", afd, c, ALL);
        p.close(a);
        p.spoll("tcp-closed", afd, a, ALL);
        p.close(c);
        let idle = p.stream();
        several(p, afd, l, idle);
        p.close(idle);
        p.close(l);
        assert_eq!(p.k32("CloseHandle", &[afd]) as u32, 1);
    });
}

/// The probe's `full`: a send buffer with no room, and room again.
fn full(p: &mut P, sync: u64, afd: u64, port: u64, l: u32) {
    let (c, a) = p.pair(l);
    p.nonblocking(c);
    p.m.write_bytes(BIG, &vec![b'f'; 65536]).unwrap();
    let (mut sent, mut last) = (0u64, (0, 0));
    for _ in 0..1024 {
        last = p.ret("send", &[c, BIG, 65536, 0]);
        if last.0 <= 0 {
            break;
        }
        sent += last.0 as u64;
    }
    p.check(format!("full-filled blocked={} gle={}", u32::from(last.0 < 0), last.1));
    p.spoll("full-poll", sync, c, ALL);
    p.spoll("full-poll-send", sync, c, 0x04);
    p.start1("full-start", 0, afd, c, 0x04, FOREVER, 0);
    p.packet("full-none", port, 0);
    let mut got = 0u64;
    while got < sent {
        let r = p.ws2("recv", &[a, BIG, 65536, 0]) as i32;
        assert!(r > 0, "{r} after {got} of {sent}");
        got += r as u64;
    }
    p.check(format!("full-drained all={}", u32::from(got == sent)));
    p.packet("full-room", port, LONG);
    p.close(c);
    p.close(a);
}

/// The probe's `ports`: polls that pend and end through a completion port.
fn ports(p: &mut P) {
    let sync = p.open(true);
    let l = p.first_listener();
    let port = p.port();
    let afd = p.show_open("p-open", MIO, 0, 1, 0, true);
    p.bind(afd, port, 0x77);
    let soon = p.soon();

    let (c, a) = p.pair(l);
    p.start1("p-ready", 0, afd, c, ALL, FOREVER, 0);
    p.packet("p-ready-packet", port, 0);
    p.packet("p-ready-second", port, 0);
    p.close(c);
    p.close(a);

    p.start1("p-accept", 0, afd, l, ALL, FOREVER, 0);
    p.packet("p-accept-none", port, 0);
    let c2 = p.stream();
    assert_eq!(p.connect(c2), (0, 0));
    p.packet("p-accept-packet", port, soon);
    let a2 = p.accept(l);

    p.start1("p-data", 0, afd, a2, 0x19, FOREVER, 0);
    p.send(c2, b"x");
    p.packet("p-data-packet", port, soon);
    p.start1("p-data-still", 1, afd, a2, 0x19, FOREVER, 0);
    p.packet("p-data-still-packet", port, 0);
    assert_eq!(p.recv(a2), 1);

    p.start1("p-fin", 0, afd, a2, 0x19, FOREVER, 0);
    p.shut(c2);
    p.packet("p-fin-packet", port, soon);

    p.start1("p-local-close", 0, afd, c2, 0x31, FOREVER, 0);
    p.packet("p-local-close-none", port, 0);
    p.close(c2);
    p.packet("p-local-close-packet", port, 0);
    p.start1("p-peer-closed", 1, afd, a2, 0x19, FOREVER, 0);
    p.packet("p-peer-closed-packet", port, 0);
    p.close(a2);
    p.drain("p-local-close", port);

    if p.kind == Kind::Unix {
        // (Reset as an AF_UNIX connection is: closed with data unread.)
        let (c, a) = p.pair(l);
        p.send(c, b"unread");
        p.start1("p-reset", 0, afd, c, 0x19, FOREVER, 0);
        p.close(a);
        p.packet("p-reset-packet", port, 0);
        p.close(c);
    }

    // A connect made while the poll waits, as mio registers a socket.
    let t = p.stream();
    p.nonblocking(t);
    p.start1("p-connect", 0, afd, t, 0x104, FOREVER, 0);
    p.packet("p-connect-none", port, 0);
    p.connect(t);
    p.packet("p-connect-packet", port, soon);
    let a = p.accept(l);
    p.close(t);
    p.close(a);
    let dead = p.dead();
    let t = p.stream();
    p.nonblocking(t);
    p.start1("p-connect-dead", 0, afd, t, 0x104, FOREVER, 0);
    p.connect_to(t, &dead);
    p.packet("p-connect-dead-packet", port, soon);
    p.close(t);
    p.drain("p-connect", port);

    // The timeout.
    p.start1("p-timeout", 0, afd, l, ALL, SHORT, 0);
    p.packet("p-timeout-packet", port, LONG);
    p.start1("p-timeout-zero", 0, afd, l, ALL, 0, 0);
    p.packet("p-timeout-zero-packet", port, 0);
    p.start1("p-timeout-ex", 0, afd, l, ALL, SHORT, 0);
    p.packet_ex("p-timeout-ex-packet", port, LONG);

    // Cancelling.
    let (r0, other) = (p.req(0), p.base + OTHER);
    p.start1("p-cancel", 0, afd, l, ALL, FOREVER, 0);
    p.cancel("p-cancel-call", afd, r0);
    p.packet("p-cancel-packet", port, 0);
    p.cancel("p-cancel-again", afd, r0);
    p.cancel("p-cancel-null-nothing", afd, 0);
    p.m.write_bytes_at(other, &[0; 16]).unwrap();
    p.start1("p-cancel-other", 0, afd, l, ALL, FOREVER, 0);
    p.cancel("p-cancel-other-call", afd, other);
    p.packet("p-cancel-other-none", port, 0);
    p.start1("p-cancel-all-second", 1, afd, l, ALL, FOREVER, 0);
    p.cancel("p-cancel-all-call", afd, 0);
    p.packet("p-cancel-all-packet1", port, 0);
    p.packet("p-cancel-all-packet2", port, 0);
    p.packet("p-cancel-all-none", port, 0);
    p.start1("p-cancel-ex", 0, afd, l, ALL, FOREVER, 0);
    p.cancel("p-cancel-ex-call", afd, r0);
    p.packet_ex("p-cancel-ex-packet", port, 0);
    p.start1("p-cancelioex", 0, afd, l, ALL, FOREVER, 0);
    let line = p.boolean("CancelIoEx", &[afd, r0]);
    p.check(format!("p-cancelioex-call {line}"));
    p.packet("p-cancelioex-packet", port, 0);
    let line = p.boolean("CancelIoEx", &[afd, r0]);
    p.check(format!("p-cancelioex-nothing {line}"));
    p.start1("p-cancelio", 0, afd, l, ALL, FOREVER, 0);
    let line = p.boolean("CancelIo", &[afd]);
    p.check(format!("p-cancelio-call {line}"));
    p.packet("p-cancelio-packet", port, 0);

    // Two polls of one socket, and the Exclusive flag.
    p.start1("p-two-first", 0, afd, l, ALL, FOREVER, 0);
    p.start1("p-two-second", 1, afd, l, ALL, FOREVER, 0);
    p.packet("p-two-none", port, 0);
    let c = p.stream();
    assert_eq!(p.connect(c), (0, 0));
    p.packet("p-two-packet1", port, soon);
    p.packet("p-two-packet2", port, 0);
    let a = p.accept(l);
    p.close(c);
    p.close(a);
    p.cancel("p-two-cancel", afd, 0);
    p.drain("p-two", port);

    p.start1("p-excl-first", 0, afd, l, ALL, FOREVER, 1);
    p.start1("p-excl-second", 1, afd, l, ALL, FOREVER, 1);
    p.packet("p-excl-packet", port, 0);
    p.packet("p-excl-none", port, 0);
    p.cancel("p-excl-cancel", afd, 0);
    p.drain("p-excl", port);

    p.start1("p-excl-after-plain-first", 0, afd, l, ALL, FOREVER, 0);
    p.start1("p-excl-after-plain-second", 1, afd, l, ALL, FOREVER, 1);
    p.packet("p-excl-after-plain-packet", port, 0);
    p.cancel("p-excl-after-plain-cancel", afd, 0);
    p.drain("p-excl-after-plain", port);

    p.start1("p-plain-after-excl-first", 0, afd, l, ALL, FOREVER, 1);
    p.start1("p-plain-after-excl-second", 1, afd, l, ALL, FOREVER, 0);
    p.packet("p-plain-after-excl-packet", port, 0);
    p.cancel("p-plain-after-excl-cancel", afd, 0);
    p.drain("p-plain-after-excl", port);

    let (l2, _) = p.listener();
    p.start1("p-excl-other-socket-first", 0, afd, l, ALL, FOREVER, 1);
    p.start1("p-excl-other-socket-second", 1, afd, l2, ALL, FOREVER, 1);
    p.packet("p-excl-other-socket-packet", port, 0);
    p.cancel("p-excl-other-socket-cancel", afd, 0);
    p.drain("p-excl-other-socket", port);

    let afd2 = p.show_open("p-open2", MIO, 0, 1, 0, true);
    p.bind(afd2, port, 0x78);
    p.start1("p-excl-other-afd-first", 0, afd, l, ALL, FOREVER, 1);
    p.start1("p-excl-other-afd-second", 1, afd2, l, ALL, FOREVER, 1);
    p.packet("p-excl-other-afd-packet", port, 0);
    p.cancel("p-excl-other-afd-cancel", afd, 0);
    p.cancel("p-excl-other-afd-cancel2", afd2, 0);
    p.drain("p-excl-other-afd", port);

    p.start1("p-excl-events-first", 0, afd, l, 0x80, FOREVER, 1);
    p.start1("p-excl-events-second", 1, afd, l, 0x01, FOREVER, 1);
    p.packet("p-excl-events-packet", port, 0);
    p.cancel("p-excl-events-cancel", afd, 0);
    p.drain("p-excl-events", port);

    // Several sockets in a poll that pends.
    let (c, a) = p.pair(l);
    p.start("p-several", 0, afd, 0, 0, r0, &[u64::from(l), u64::from(a)], 0x81, FOREVER, 0);
    p.send(c, b"s");
    p.packet("p-several-packet", port, soon);
    assert_eq!(p.recv(a), 1);

    // The ApcContext: none, and a value that is no pointer.
    let one = [u64::from(a)];
    p.start("p-ctx-null", 0, afd, 0, 0, 0, &one, 0x01, FOREVER, 0);
    p.send(c, b"n");
    p.landed(a);
    p.packet("p-ctx-null-none", port, 0);
    let shown = p.show_req(0);
    p.check(format!("p-ctx-null-after{shown}"));
    assert_eq!(p.recv(a), 1);
    p.start("p-ctx-other", 0, afd, 0, 0, 0x12345, &one, 0x01, FOREVER, 0);
    p.send(c, b"o");
    p.packet_ex("p-ctx-other-packet", port, soon);
    let shown = p.show_req(0);
    p.check(format!("p-ctx-other-after{shown}"));
    assert_eq!(p.recv(a), 1);
    p.start("p-ctx-other-cancel", 0, afd, 0, 0, 0x12345, &one, 0x01, FOREVER, 0);
    p.cancel("p-ctx-other-cancel-call", afd, r0);
    // (Windows' packet says ERROR_OPERATION_ABORTED; OTW's the context
    // and the key only, the block the status: see `afd`.)
    let (any, line) = p.take(port, 0);
    assert!(any && line.ends_with("got=16 key=0x77 ov=0x12345"), "{line}");
    assert_eq!(p.block(r0), Some((0xC000_0120, 16)));
    p.start1("p-ex", 0, afd, a, 0x01, FOREVER, 0);
    p.send(c, b"e");
    p.packet_ex("p-ex-packet", port, soon);
    assert_eq!(p.recv(a), 1);

    // An event beside the port.
    let event = p.event();
    p.start("p-event", 0, afd, event, 0, r0, &one, 0x01, FOREVER, 0);
    let w = p.wait(event, 0);
    p.check(format!("p-event-before wait={w}"));
    p.send(c, b"v");
    p.packet("p-event-packet", port, soon);
    let w = p.wait(event, 0);
    p.check(format!("p-event-after wait={w}"));
    assert_eq!(p.recv(a), 1);
    assert_eq!(p.k32("CloseHandle", &[event]) as u32, 1);

    // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS.
    let line = p.boolean("SetFileCompletionNotificationModes", &[afd, 3]);
    p.check(format!("p-skip-modes {line}"));
    p.start1("p-skip-ready", 0, afd, c, ALL, FOREVER, 0);
    p.packet("p-skip-ready-packet", port, 0);
    p.start1("p-skip-pend", 0, afd, a, 0x01, FOREVER, 0);
    p.send(c, b"k");
    p.packet("p-skip-pend-packet", port, soon);
    assert_eq!(p.recv(a), 1);

    // The device closed, and the socket closed, under a poll.
    let afd3 = p.show_open("p-open3", MIO, 0, 1, 0, true);
    p.bind(afd3, port, 0x79);
    p.start1("p-close-afd", 0, afd3, a, 0x01, FOREVER, 0);
    let line = p.boolean("CloseHandle", &[afd3]);
    p.check(format!("p-close-afd-call {line}"));
    p.packet("p-close-afd-packet", port, 0);
    let shown = p.show_req(0);
    p.check(format!("p-close-afd-after{shown}"));
    p.start1("p-close-socket", 0, afd, a, 0x01, FOREVER, 0);
    p.close(a);
    p.packet("p-close-socket-packet", port, 0);
    p.landed(c);
    p.start1("p-closed-peer", 1, afd, c, 0x19, FOREVER, 0);
    p.packet("p-closed-peer-packet", port, 0);
    p.close(c);
    p.drain("p-close", port);

    // (How much a TCP connection takes before a send would block is the
    // host's, and its peer here is on the same thread.)
    if p.kind == Kind::Unix {
        full(p, sync, afd, port, l);
    }
    p.close(l2);
    p.close(l);
    for handle in [afd2, afd, port, sync] {
        assert_eq!(p.k32("CloseHandle", &[handle]) as u32, 1);
    }
}

#[test]
fn polls_of_af_unix_sockets_pend_and_end_through_a_completion_port() {
    each("ports", Kind::Unix, ports);
}

#[test]
fn polls_of_tcp_sockets_pend_and_end_through_a_completion_port() {
    each("ports", Kind::Tcp, ports);
}

/// The probe's `events`: polls that pend on a handle bound to no port.
fn events(p: &mut P) {
    let l = p.first_listener();
    let afd = p.show_open("e-open", MIO, 0, 1, 0, true);
    let event = p.event();
    let (c, a) = p.pair(l);
    let one = [u64::from(a)];
    let r0 = p.req(0);
    let soon = p.soon();

    p.start("e-event", 0, afd, event, 0, 0, &one, 0x01, FOREVER, 0);
    let w = p.wait(event, 0);
    p.check(format!("e-event-before wait={w}"));
    p.send(c, b"1");
    let w = p.wait(event, soon);
    let shown = p.show_req(0);
    p.check(format!("e-event-after wait={w}{shown}"));
    p.start("e-event-ready", 0, afd, event, 0, 0, &one, 0x01, FOREVER, 0);
    let w = p.wait(event, 0);
    p.check(format!("e-event-ready-after wait={w}"));
    assert_eq!(p.recv(a), 1);
    p.start("e-event-reset", 0, afd, event, 0, 0, &one, 0x01, FOREVER, 0);
    let w = p.wait(event, 0);
    p.check(format!("e-event-reset-after wait={w}"));
    p.cancel("e-cancel-call", afd, r0);
    let w = p.wait(event, 0);
    let shown = p.show_req(0);
    p.check(format!("e-cancel-after wait={w}{shown}"));
    p.start("e-timeout", 0, afd, event, 0, 0, &one, 0x01, SHORT, 0);
    let w = p.wait(event, LONG);
    let shown = p.show_req(0);
    p.check(format!("e-timeout-after wait={w}{shown}"));

    // No event: the handle's own.
    p.start("e-plain", 0, afd, 0, 0, 0, &one, 0x01, FOREVER, 0);
    let w = p.wait(afd, 0);
    p.check(format!("e-plain-before wait={w}"));
    p.send(c, b"2");
    let w = p.wait(afd, soon);
    let shown = p.show_req(0);
    p.check(format!("e-plain-after wait={w}{shown}"));
    assert_eq!(p.recv(a), 1);

    // A routine.
    p.start("e-apc", 0, afd, 0, ROUTINE, 0x4242, &one, 0x01, FOREVER, 0);
    p.apc("e-apc-before", 0, 0);
    p.send(c, b"3");
    p.landed(a);
    p.apc("e-apc-after", 0, 0);
    p.start("e-apc-ready", 0, afd, 0, ROUTINE, 0x4343, &one, 0x01, FOREVER, 0);
    p.apc("e-apc-ready-after", 0, 0);
    assert_eq!(p.recv(a), 1);
    p.start("e-apc-cancel", 0, afd, 0, ROUTINE, 0x4444, &one, 0x01, FOREVER, 0);
    p.cancel("e-apc-cancel-call", afd, r0);
    p.apc("e-apc-cancel-after", 0, 0);
    p.start("e-apc-event", 0, afd, event, ROUTINE, 0x4545, &one, 0x01, SHORT, 0);
    p.apc("e-apc-event-after", 0, LONG);
    let w = p.wait(event, 0);
    p.check(format!("e-apc-event-wait wait={w}"));

    p.close(c);
    p.close(a);
    p.close(l);
    for handle in [event, afd] {
        assert_eq!(p.k32("CloseHandle", &[handle]) as u32, 1);
    }
}

#[test]
fn a_poll_of_an_af_unix_socket_ends_through_its_event_the_handle_or_a_routine() {
    each("events", Kind::Unix, events);
}

#[test]
fn a_poll_of_a_tcp_socket_ends_through_its_event_the_handle_or_a_routine() {
    each("events", Kind::Tcp, events);
}

/// The probe's `sockets`: a socket as the device, as libuv polls.
fn sockets(p: &mut P) {
    let l = p.first_listener();
    let port = p.port();
    let soon = p.soon();
    // (WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED).)
    let peer = p.ws2("WSASocketW", &[2, 1, 6, 0, 0, 1]);
    let device = u64::from(peer);
    p.bind(device, port, 0x55);
    let (c, a) = p.pair(l);

    p.start1("s-ready", 0, device, c, ALL, FOREVER, 1);
    p.packet("s-ready-packet", port, 0);
    p.start1("s-pend", 0, device, a, 0x19, FOREVER, 1);
    p.packet("s-pend-none", port, 0);
    p.send(c, b"p");
    p.packet("s-pend-packet", port, soon);
    assert_eq!(p.recv(a), 1);

    // libuv's two requests: the second, exclusive too, ends the first.
    p.start1("s-excl-first", 0, device, a, 0x19, FOREVER, 1);
    p.start1("s-excl-second", 1, device, a, 0x104, FOREVER, 1);
    p.packet("s-excl-packet1", port, 0);
    p.packet("s-excl-packet2", port, 0);
    p.drain("s-excl", port);
    p.start1("s-excl-idle-first", 0, device, a, 0x19, FOREVER, 1);
    p.start1("s-excl-idle-second", 1, device, a, 0x18, FOREVER, 1);
    p.packet("s-excl-idle-packet", port, 0);
    let (r0, r1) = (p.req(0), p.req(1));
    let line = p.boolean("CancelIoEx", &[device, r1]);
    p.check(format!("s-cancelioex-call {line}"));
    p.packet("s-cancelioex-packet", port, 0);
    let line = p.boolean("CancelIoEx", &[device, r0]);
    p.check(format!("s-cancelioex-first {line}"));
    p.drain("s-cancelioex", port);

    // Another kind of socket through it, and a socket polling itself.
    let u = p.udp();
    p.bind_loopback(u);
    p.start1("s-udp", 0, device, u, ALL, FOREVER, 1);
    p.packet("s-udp-packet", port, 0);
    p.close(u);
    p.bind(u64::from(a), port, 0x56);
    p.start1("s-self", 0, u64::from(a), a, 0x19, FOREVER, 1);
    p.send(c, b"q");
    p.packet("s-self-packet", port, soon);
    assert_eq!(p.recv(a), 1);

    // The target closed under a poll made through another socket.
    p.start1("s-target-closed", 0, device, a, 0x19, FOREVER, 1);
    p.close(a);
    p.packet("s-target-closed-packet", port, 0);
    p.close(c);
    p.drain("s-target-closed", port);

    // Through the device: a socket made without overlapped I/O polled.
    let afd = p.show_open("s-open", OTW, 0, 1, SYNC, true);
    let plain = p.ws2("WSASocketW", &[2, 1, 6, 0, 0, 0]);
    p.spoll("s-plain-fresh", afd, plain, ALL);
    p.close(plain);
    p.close(peer);
    p.close(l);
    for handle in [afd, port] {
        assert_eq!(p.k32("CloseHandle", &[handle]) as u32, 1);
    }
}

#[test]
fn a_socket_is_a_device_to_poll_af_unix_sockets_through() {
    each("sockets", Kind::Unix, sockets);
}

#[test]
fn a_socket_is_a_device_to_poll_tcp_sockets_through() {
    each("sockets", Kind::Tcp, sockets);
}

/// The probe's `twos` and `orders`: several polls of one socket under
/// way, none exclusive, and which of them an event ends.
fn orders(p: &mut P) {
    let l = p.first_listener();
    let port = p.port();
    let soon = p.soon();
    let afd = p.show_open("t-open", MIO, 0, 1, 0, true);
    let afd2 = p.show_open("t-open2", MIO, 0, 1, 0, true);
    p.bind(afd, port, 0x77);
    p.bind(afd2, port, 0x78);
    let (c, a) = p.pair(l);

    p.start1("t-data-first", 0, afd, a, 0x01, FOREVER, 0);
    p.start1("t-data-second", 1, afd, a, 0x01, FOREVER, 0);
    p.send(c, b"1");
    p.packet("t-data-packet1", port, soon);
    p.packet("t-data-packet2", port, 0);
    p.send(c, b"2");
    p.packet("t-data-more", port, 0);
    p.start1("t-data-third", 2, afd, a, 0x01, FOREVER, 0);
    p.packet("t-data-third-packet1", port, 0);
    p.packet("t-data-third-packet2", port, 0);
    p.landed(a);
    let mut read = p.recv(a);
    if read == 1 {
        read += p.recv(a);
    }
    assert_eq!(read, 2);
    p.cancel("t-data-cancel", afd, 0);
    p.drain("t-data", port);

    p.start1("t-masks-first", 0, afd, a, 0x08, FOREVER, 0);
    p.start1("t-masks-second", 1, afd, a, 0x01, FOREVER, 0);
    p.start1("t-masks-third", 2, afd, a, 0x09, FOREVER, 0);
    p.send(c, b"3");
    p.packet("t-masks-packet1", port, soon);
    p.packet("t-masks-packet2", port, 0);
    p.shut(c);
    assert_eq!(p.recv(a), 1);
    p.landed(a);
    p.packet("t-masks-fin1", port, 0);
    p.packet("t-masks-fin2", port, 0);
    p.cancel("t-masks-cancel", afd, 0);
    p.drain("t-masks", port);
    p.close(c);
    p.close(a);

    p.start1("t-afds-first", 0, afd, l, 0x80, FOREVER, 0);
    p.start1("t-afds-second", 1, afd2, l, 0x80, FOREVER, 0);
    let c = p.stream();
    assert_eq!(p.connect(c), (0, 0));
    p.packet("t-afds-packet1", port, soon);
    p.packet("t-afds-packet2", port, 0);
    let c2 = p.stream();
    assert_eq!(p.connect(c2), (0, 0));
    p.packet("t-afds-more", port, 0);
    let a = p.accept(l);
    let a2 = p.accept(l);
    p.cancel("t-afds-cancel", afd, 0);
    p.cancel("t-afds-cancel2", afd2, 0);
    p.drain("t-afds", port);

    p.start1("t-three-first", 0, afd, a, 0x01, FOREVER, 0);
    p.start1("t-three-second", 1, afd, a, 0x01, FOREVER, 0);
    p.start1("t-three-third", 2, afd, a, 0x01, FOREVER, 0);
    p.send(c, b"4");
    p.packet("t-three-packet1", port, soon);
    p.packet("t-three-packet2", port, 0);
    p.packet("t-three-packet3", port, 0);
    assert_eq!(p.recv(a), 1);
    p.cancel("t-three-cancel", afd, 0);
    p.drain("t-three", port);

    // A routine on a handle bound to a port.
    p.start("t-apc-port", 0, afd, 0, ROUTINE, 0x4646, &[u64::from(a)], 0x01, FOREVER, 0);
    p.send(c, b"5");
    p.landed(a);
    p.apc("t-apc-port-after", 0, 0);
    p.drain("t-apc-port", port);
    assert_eq!(p.recv(a), 1);
    p.cancel("t-apc-port-cancel", afd, 0);
    p.drain("t-apc-port-cancel", port);
    for s in [c2, a2] {
        p.close(s);
    }
    for handle in [afd, afd2] {
        assert_eq!(p.k32("CloseHandle", &[handle]) as u32, 1);
    }

    let afd = p.show_open("o-open", MIO, 0, 1, 0, true);
    let afd2 = p.show_open("o-open2", MIO, 0, 1, 0, true);
    p.bind(afd, port, 0x77);
    p.bind(afd2, port, 0x78);
    let (c2, a2) = p.pair(l);

    // One poll, the event outside its mask.
    p.start1("o-one", 0, afd, a, 0x08, FOREVER, 0);
    p.send(c, b"1");
    p.landed(a);
    p.packet("o-one-data", port, 0);
    assert_eq!(p.recv(a), 1);
    p.send(c, b"2");
    p.landed(a);
    p.packet("o-one-data-again", port, 0);
    p.cancel("o-one-cancel", afd, 0);
    p.drain("o-one", port);
    assert_eq!(p.recv(a), 1);

    // The older one's mask does not have the event, the newer one's does.
    p.start1("o-newer-first", 0, afd, a, 0x08, FOREVER, 0);
    p.start1("o-newer-second", 1, afd, a, 0x01, FOREVER, 0);
    p.send(c, b"3");
    p.packet("o-newer-packet1", port, soon);
    p.packet("o-newer-packet2", port, 0);
    assert_eq!(p.recv(a), 1);
    p.cancel("o-newer-cancel", afd, 0);
    p.drain("o-newer", port);

    // The older one ended by data: the newer one not by the next.
    p.start1("o-next-first", 0, afd, a, 0x01, FOREVER, 0);
    p.start1("o-next-second", 1, afd, a, 0x01, FOREVER, 0);
    p.send(c, b"4");
    p.packet("o-next-packet1", port, soon);
    p.packet("o-next-packet2", port, 0);
    assert_eq!(p.recv(a), 1);
    p.send(c, b"5");
    p.landed(a);
    p.packet("o-next-again1", port, 0);
    p.packet("o-next-again2", port, 0);
    assert_eq!(p.recv(a), 1);
    p.cancel("o-next-cancel", afd, 0);
    p.drain("o-next", port);

    // Two sockets, a poll each.
    p.start1("o-sockets-first", 0, afd, a, 0x01, FOREVER, 0);
    p.start1("o-sockets-second", 1, afd, a2, 0x01, FOREVER, 0);
    p.send(c2, b"6");
    p.packet("o-sockets-packet1", port, soon);
    p.packet("o-sockets-none", port, 0);
    p.send(c, b"7");
    p.packet("o-sockets-packet2", port, soon);
    assert_eq!(p.recv(a) + p.recv(a2), 2);
    p.drain("o-sockets", port);

    // Through two handles of the device.
    p.start1("o-afds-first", 0, afd, a, 0x01, FOREVER, 0);
    p.start1("o-afds-second", 1, afd2, a, 0x01, FOREVER, 0);
    p.send(c, b"8");
    p.packet("o-afds-packet1", port, soon);
    p.packet("o-afds-packet2", port, 0);
    assert_eq!(p.recv(a), 1);
    p.send(c, b"9");
    p.landed(a);
    p.packet("o-afds-again1", port, 0);
    p.packet("o-afds-again2", port, 0);
    assert_eq!(p.recv(a), 1);
    p.cancel("o-afds-cancel", afd, 0);
    p.cancel("o-afds-cancel2", afd2, 0);
    p.drain("o-afds", port);

    // The peer's FIN, with the data before it read and unread.
    p.start1("o-fin-first", 0, afd, a, 0x01, FOREVER, 0);
    p.start1("o-fin-second", 1, afd, a, 0x08, FOREVER, 0);
    p.shut(c);
    p.packet("o-fin-packet1", port, soon);
    p.packet("o-fin-packet2", port, 0);
    p.cancel("o-fin-cancel", afd, 0);
    p.drain("o-fin", port);
    p.start1("o-fin-unread", 0, afd, a2, 0x08, FOREVER, 0);
    p.send(c2, b"u");
    p.landed(a2);
    p.packet("o-fin-unread-data", port, 0);
    p.shut(c2);
    p.packet("o-fin-unread-packet", port, soon);
    p.cancel("o-fin-unread-cancel", afd, 0);
    p.drain("o-fin-unread", port);

    for s in [c, a, c2, a2, l] {
        p.close(s);
    }
    for handle in [afd, afd2, port] {
        assert_eq!(p.k32("CloseHandle", &[handle]) as u32, 1);
    }
}

#[test]
fn an_event_ends_the_oldest_of_the_polls_of_an_af_unix_socket() {
    each("orders", Kind::Unix, orders);
}

#[test]
fn an_event_ends_the_oldest_of_the_polls_of_a_tcp_socket() {
    each("orders", Kind::Tcp, orders);
}

#[test]
fn a_poll_that_waits_comes_off_the_cpu_and_ends_when_made_again() {
    // The runner's threads share one CPU: a thread whose poll waits comes
    // off it, and makes the call again when it next runs.
    let _drive = TestDir::drive("afdpoll2289-again");
    let mut p = P::new(true, true, Kind::Unix);
    let afd = p.open(true);
    let l = p.first_listener();
    let (c, a) = p.pair(l);
    p.m.suspends = true;
    let (st, shown) = p.waited(afd, &[u64::from(a)], 1, 0x01, FOREVER, 0, None);
    assert!(p.m.suspended, "off the CPU: {st:#x}");
    assert_eq!(shown, " io=untouched");
    p.m.suspended = false;
    p.send(c, b"x");
    p.settle();
    let (input, output, io) = (p.base + IN, p.base + OUTB, p.base + IO);
    let size = p.insize(1);
    assert_eq!(p.nt("NtDeviceIoControlFile", &[afd, 0, 0, 0, io, IOCTL_AFD_POLL, input, size, output, size]), 0);
    assert!(!p.m.suspended);
    assert_eq!(p.show_io(io, &[u64::from(a)], output), " io=0x0 info=32 handles=1 [which=0 events=0x1 status=0x0]");
    // Its next poll is a new one.
    let (st, shown) = p.waited(afd, &[u64::from(a)], 1, 0x08, 0, 0, None);
    assert_eq!((st, shown.as_str()), (0, " io=0x0 info=16 handles=0"));
}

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
fn what_a_peer_in_another_process_does_wakes_the_process_whose_poll_it_ends() {
    let _drive = TestDir::drive("afdpoll2289-wake");
    let (mut server, mut client) = (P::new(true, false, Kind::Unix), P::new(false, false, Kind::Unix));
    let l = server.first_listener();
    client.target = server.target.clone();
    let port = server.port();
    let afd = server.open(false);
    server.bind(afd, port, 0x77);
    // No poll under way: a connect wakes nobody.
    let idle = client.stream();
    assert!(!woken(server.pid(), || assert_eq!(client.connect(idle), (0, 0))));
    let first = server.accept(l);
    // A poll of the listener: the connect that ends it wakes its process,
    // whose look posts the packet; no thread comes back on a timer for it.
    assert_eq!(server.start1("p-accept", 0, afd, l, ALL, FOREVER, 0), 0x103);
    assert!(!crate::win32::dlls::registry::busy(&server.ctx));
    let c = client.stream();
    assert!(woken(server.pid(), || assert_eq!(client.connect(c), (0, 0))));
    server.packet("p-accept-packet", port, 0);
    let a = server.accept(l);
    // A socket no poll names is not woken for.
    assert!(!woken(server.pid(), || client.send(idle, b"quiet")));
    // Data, then the peer's close.
    assert_eq!(server.start1("p-data", 0, afd, a, 0x19, FOREVER, 0), 0x103);
    assert!(woken(server.pid(), || client.send(c, b"x")));
    server.packet("p-data-packet", port, 0);
    assert_eq!(server.recv(a), 1);
    assert_eq!(server.start1("p-fin", 0, afd, a, 0x19, FOREVER, 0), 0x103);
    assert!(woken(server.pid(), || client.close(c)));
    server.packet("p-fin-packet", port, 0);
    // A poll with a timeout does bring a waiting thread back.
    assert_eq!(server.start1("p-cancel", 0, afd, l, ALL, -(LONG as i64) * 10_000, 0), 0x103);
    assert!(crate::win32::dlls::registry::busy(&server.ctx));
    server.cancel("p-cancel-call", afd, server.req(0));
    assert!(!crate::win32::dlls::registry::busy(&server.ctx));
    for s in [first, a, l] {
        server.close(s);
    }
    client.close(idle);
}

#[test]
fn an_endless_wait_on_the_port_ends_when_a_peer_on_another_thread_sends() {
    let _drive = TestDir::drive("afdpoll2289-threads");
    let mut server = P::new(true, true, Kind::Unix);
    let l = server.first_listener();
    let port = server.port();
    let afd = server.open(false);
    server.bind(afd, port, 0x77);
    // The peer's process, on a thread of its own: it connects, then sends
    // and closes when told to, each after the poll it ends was started.
    let (tell, told) = std::sync::mpsc::channel::<()>();
    let (drive, target) = (_drive.to_path_buf(), server.target.clone());
    let peer = std::thread::spawn(move || {
        // (The test's drive is its thread's: this one's too.)
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(drive));
        let mut client = P::new(true, false, Kind::Unix);
        client.target = target;
        let c = client.stream();
        assert_eq!(client.connect(c), (0, 0));
        told.recv().unwrap();
        client.send(c, b"across");
        told.recv().unwrap();
        client.close(c);
    });
    // (Its connection, accepted when it has come: a blocking accept.)
    let a = server.accept(l);
    let endless = u64::from(u32::MAX);
    // As mio polls: an ApcContext of its own, the block apart.
    let context = server.base + OTHER;
    assert_eq!(server.start("p-data", 0, afd, 0, 0, context, &[u64::from(a)], 0x19, FOREVER, 0), 0x103);
    assert!(!crate::win32::dlls::registry::busy(&server.ctx), "no thread comes back on a timer for it");
    tell.send(()).unwrap();
    let (any, line) = server.take(port, endless);
    assert!(any, "{line}");
    assert_eq!(line, format!("ok=1 gle=0 got=32 key=0x77 ov={context:#x}"));
    assert_eq!(server.show_req(0), " io=0x0 info=32 handles=1 [which=0 events=0x1 status=0x0]");
    assert_eq!(server.ws2("recv", &[a, BUF, 64, 0]), 6);
    // The peer's close ends the next poll, waited for the same way.
    assert_eq!(server.start1("p-fin", 0, afd, a, 0x19, FOREVER, 0), 0x103);
    tell.send(()).unwrap();
    let (any, line) = server.take(port, endless);
    assert!(any, "{line}");
    assert_eq!(line, "ok=1 gle=0 got=32 key=0x77 ov=r0 io=0x0 info=32 handles=1 [which=0 events=0x8 status=0x0]");
    peer.join().unwrap();
    server.close(a);
    server.close(l);
}

/// Until a thread of process `pid` sleeps waiting for `key`: looked for
/// a bounded number of times (the bound of a test that fails; no clock
/// is read).
fn asleep(pid: u32, key: u64) {
    for _ in 0..20_000 {
        if kobj::waited_for(pid, key) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the thread sleeps");
}

const BOUND: std::time::Duration = std::time::Duration::from_secs(10);

#[test]
fn an_endless_wait_on_the_port_for_a_poll_of_a_tcp_socket_sleeps_until_socket_activity() {
    // (#2313: a poll of a host socket under way made every waiting thread
    // of its process look every 3 ms.)
    let drive = TestDir::drive("afdpoll2313-host");
    let path = drive.to_path_buf();
    let (tell, told) = std::sync::mpsc::channel();
    let (say, said) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(path));
        // (A wake that is missing leaves it asleep.)
        crate::win32::sync::idle::no_slow_look_on_this_thread();
        let mut p = P::new(true, false, Kind::Tcp);
        let l = p.first_listener();
        let port = p.port();
        let afd = p.open(false);
        p.bind(afd, port, 0x77);
        let idle = (crate::win32::dlls::registry::socket_waits(&p.ctx), crate::win32::dlls::registry::busy(&p.ctx));
        assert_eq!(p.start1("p-accept", 0, afd, l, ALL, FOREVER, 0), 0x103);
        let polling = (crate::win32::dlls::registry::socket_waits(&p.ctx), crate::win32::dlls::registry::busy(&p.ctx));
        tell.send((p.pid(), p.target.clone())).unwrap();
        let before = kobj::parks_of_this_thread();
        let (any, line) = p.take(port, u64::from(u32::MAX));
        let ran_out = kobj::parks_of_this_thread().1 - before.1;
        assert!(any, "{line}");
        p.check(format!("p-accept-packet {line}"));
        say.send((idle, polling, ran_out)).unwrap();
    });
    let (pid, target) = told.recv_timeout(BOUND).expect("the listener's address");
    asleep(pid, kobj::KEY_SOCKET);
    let _peer = ::std::net::TcpStream::connect(("127.0.0.1", u16::from_be_bytes([target[2], target[3]]))).unwrap();
    let (idle, polling, ran_out) = said.recv_timeout(BOUND).expect("the connection ends the poll, and the wait on the port");
    let told = std::net_watch::told();
    assert_eq!(idle, (false, false), "nothing under way");
    // Socket activity wakes one waiting thread for it; none comes back on
    // a timer where the host tells of its sockets.
    assert_eq!(polling, (true, !told));
    if told {
        assert_eq!(ran_out, 0, "no sleep of the wait ended by time");
    }
    server.join().unwrap();
}

#[test]
fn a_blocking_accept_and_recv_of_an_af_unix_socket_sleep_until_the_peer_acts() {
    // (#2320: each looked every millisecond.)
    let drive = TestDir::drive("afunix2320-asleep");
    let path = drive.to_path_buf();
    let (tell, told) = std::sync::mpsc::channel();
    let (step, stepped) = std::sync::mpsc::channel();
    let (say, said) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(path));
        // (A wake that is missing leaves it asleep.)
        crate::win32::sync::idle::no_slow_look_on_this_thread();
        let mut p = P::new(true, false, Kind::Unix);
        let l = p.first_listener();
        tell.send((p.pid(), p.target.clone())).unwrap();
        let before = kobj::parks_of_this_thread();
        let a = p.accept(l);
        step.send(()).unwrap();
        let first = p.recv(a);
        step.send(()).unwrap();
        // (The peer's close: a receive of nothing.)
        let last = p.recv(a);
        let ran_out = kobj::parks_of_this_thread().1 - before.1;
        say.send((first, p.m.read_bytes(BUF, 6).unwrap(), last, ran_out)).unwrap();
    });
    let (pid, target) = told.recv_timeout(BOUND).expect("the listener's address");
    let mut client = P::new(true, false, Kind::Unix);
    client.target = target;
    let c = client.stream();
    asleep(pid, kobj::KEY_SOCKET_WAIT);
    assert_eq!(client.connect(c), (0, 0));
    stepped.recv_timeout(BOUND).expect("the connection ends the accept");
    asleep(pid, kobj::KEY_SOCKET_WAIT);
    client.send(c, b"across");
    stepped.recv_timeout(BOUND).expect("the data ends the receive");
    asleep(pid, kobj::KEY_SOCKET_WAIT);
    client.close(c);
    let (first, bytes, last, ran_out) = said.recv_timeout(BOUND).expect("the close ends the receive");
    assert_eq!((first, &bytes[..], last), (6, &b"across"[..], 0));
    assert_eq!(ran_out, 0, "no sleep of the calls ended by time");
    server.join().unwrap();
}
